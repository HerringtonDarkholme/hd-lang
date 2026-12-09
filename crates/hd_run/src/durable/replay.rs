//! Tier 1's resume (`docs/future-work/DURABLE_EXECUTION.md`, "Resume"):
//! replay every row silently, then repair the operations that were in
//! flight, and go on live in the same journal.
//!
//! Replay is the same for every call. The rows are in the order the
//! program met them: a call's `Intent`, then its `Result`, or its
//! `Pending` handle; a `.finish`'s `Result` or an `Abort` where the
//! program finished or abandoned the call; a `Wake` where it waited, or
//! a `Cancel` where the host cancelled the root, which the host takes
//! again there before the run goes on through its cleanup. So
//! [`Replay`] is a cursor. Each request the program makes must be the
//! next row's, byte for byte, or the resume stops with "diverged at row
//! N", naming the import and both requests, and the run ends with status
//! 1 and no more rows. No call the program makes is dispatched until the
//! cursor reaches the end, the resume boundary.
//!
//! The repair ([`Repairs`]) is made before the program starts again. A
//! call pending on a handle with no result gets tier 1's
//! [`decide`](super::decide). On a resend its `.start` goes out again
//! under its op and adopts its old handle, and a sleep is set for what
//! remains of its deadline. A delivered or failed call, or a lost one
//! whose result has a domain error, is answered at its `.finish`, where
//! its `Result` row goes. A call with no handle and no reply can only be
//! the last row: the program makes that call again at the boundary, by
//! determinism, and it is decided there.
//!
//! A host handle a completed call made (a file, a socket, a child) has
//! nothing behind it in the resumed process, though the program may hold
//! it. [`Repairs::lost`] lists each one from the rows, and the host closes
//! them before any resend: the next use returns the domain's closed error
//! (`IoError.Closed`, `NetError.Closed`; a child's wait fails), never a
//! host contract failure, and no new handle takes a lost one's number.
//!
//! References: Temporal's replay runs the workflow code against its event
//! history and fails a command that does not match its recorded event
//! with a non-determinism error. Restate's resume replays the journal
//! entries the handler re-reaches, and goes on live at the first entry
//! it has no completion for.
//!
//! Cost: the replay serves each row once, O(rows); the plan is one pass
//! over the rows, plus one `decide` per call in flight; the lost handles
//! are another, O(rows).

use std::fmt::Write as _;

use hd_base::{HashMap, HashSet, leb};

use super::{Event, Journal, Op, Scope};

/// A program's request where the journal has another: the stop of a
/// resume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diverged(pub String);

/// The journal rows a resume serves, as a cursor.
#[derive(Debug)]
pub(super) struct Replay {
    events: Vec<Event>,
    imports: Vec<(String, String)>,
    /// The next row to serve.
    at: usize,
}

/// What the cursor served a call.
pub(super) enum Served {
    /// The call's reply.
    Reply(Vec<u8>),
    /// A `.start` that went pending on this handle.
    Pending(Op, u32),
    /// The call's intent is the last row: it has no reply, and the
    /// resume decides it here.
    Unfinished(Op),
}

/// The handles a wake batch carries, as `hd:rt` `block` replies them:
/// their count, then each in 4 little-endian bytes.
pub(super) fn batch(handles: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 4 * handles.len());
    leb::put(&mut out, handles.len() as u64);
    for h in handles {
        out.extend_from_slice(&h.to_le_bytes());
    }
    out
}

/// A pending `.start`'s reply: status 1 and the handle, in the
/// boundary's encoding.
pub(super) fn pending_reply(handle: u32) -> Vec<u8> {
    let mut out = Vec::new();
    leb::put(&mut out, 1);
    leb::put(&mut out, u64::from(handle));
    out
}

/// Up to this many bytes of each request a divergence message shows.
const SHOWN: usize = 48;

/// `bytes` as a divergence message shows them: their length, and their
/// first [`SHOWN`] bytes, as text when they are text, else in hex.
fn shown(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(SHOWN)];
    let more = if bytes.len() > SHOWN { "…" } else { "" };
    match std::str::from_utf8(head) {
        Ok(text) if text.chars().all(|c| !c.is_control()) => {
            format!("{} bytes {text:?}{more}", bytes.len())
        }
        _ => {
            let mut hex = String::new();
            for b in head {
                let _ = write!(hex, "{b:02x}");
            }
            format!("{} bytes 0x{hex}{more}", bytes.len())
        }
    }
}

impl Replay {
    /// The rows of `journal` after its header.
    pub(super) fn new(journal: &Journal) -> Replay {
        let imports = (0u32..)
            .map_while(|i| journal.import(i))
            .map(|(m, n)| (m.to_owned(), n.to_owned()))
            .collect();
        Replay {
            events: journal.events().to_vec(),
            imports,
            at: 1,
        }
    }

    /// Whether every row was served: the resume boundary.
    pub(super) fn done(&self) -> bool {
        self.at >= self.events.len()
    }

    /// The next row, by its index, and what the program did there.
    fn next(&self) -> Option<&Event> {
        self.events.get(self.at)
    }

    fn row_name(&self) -> String {
        match self.next() {
            None => "the journal's end".into(),
            Some(Event::Intent { import, .. }) => {
                let (m, n) = self.names(*import);
                format!("a call of `{m}` `{n}`")
            }
            Some(Event::Result { op, .. }) => format!("the result of op {}", op.0),
            Some(Event::Pending { op, .. }) => format!("the pending handle of op {}", op.0),
            Some(Event::Abort { op }) => format!("the abort of op {}", op.0),
            Some(Event::Wake { poll, .. }) => format!("a wake after {poll} polls"),
            Some(Event::Cancel { poll, .. }) => format!("a cancel after {poll} polls"),
            Some(Event::StepBegin { .. } | Event::StepEnd { .. }) => "a step".into(),
            Some(Event::Header { .. }) => "a header".into(),
            Some(Event::End(_)) => "the run's end".into(),
        }
    }

    fn names(&self, import: u32) -> (&str, &str) {
        self.imports
            .get(import as usize)
            .map_or(("?", "?"), |(m, n)| (m.as_str(), n.as_str()))
    }

    /// The divergence of the program's `asked` where the next row is
    /// something else.
    pub(super) fn unexpected(&self, asked: &str) -> Diverged {
        Diverged(format!(
            "diverged at row {}: the program {asked}, but the journal has {}",
            self.at,
            self.row_name()
        ))
    }

    /// A call of `module` `name` with `request`: the next row must be its
    /// intent, with the same request.
    pub(super) fn call(
        &mut self,
        module: &str,
        name: &str,
        request: &[u8],
    ) -> Result<Served, Diverged> {
        let asked = || format!("called `{module}` `{name}` with {}", shown(request));
        let Some(Event::Intent {
            scope: Scope::Main,
            import,
            request: recorded,
            ..
        }) = self.next()
        else {
            return Err(self.unexpected(&asked()));
        };
        let (m, n) = self.names(*import);
        if (m, n) != (module, name) || recorded != request {
            let differ = request
                .iter()
                .zip(recorded)
                .position(|(a, b)| a != b)
                .unwrap_or(request.len().min(recorded.len()));
            return Err(Diverged(format!(
                "diverged at row {}: the program called `{module}` `{name}` with {}, \
                 but the journal has a call of `{m}` `{n}` with {}; the requests first \
                 differ at byte {differ}",
                self.at,
                shown(request),
                shown(recorded)
            )));
        }
        let op = Op(self.at as u64);
        self.at += 1;
        Ok(match self.next() {
            None => Served::Unfinished(op),
            Some(Event::Result { op: o, reply }) if *o == op => {
                let reply = reply.clone();
                self.at += 1;
                Served::Reply(reply)
            }
            Some(&Event::Pending { op: o, handle }) if o == op => {
                self.at += 1;
                Served::Pending(op, handle)
            }
            Some(_) => {
                return Err(Diverged(format!(
                    "diverged at row {}: the journal has {} where the call of op {} has its reply",
                    self.at,
                    self.row_name(),
                    op.0
                )));
            }
        })
    }

    /// The `.finish` of `op`: the next row must be its result.
    pub(super) fn finish(&mut self, op: Op, handle: u32) -> Result<Vec<u8>, Diverged> {
        match self.next() {
            Some(Event::Result { op: o, reply }) if *o == op => {
                let reply = reply.clone();
                self.at += 1;
                Ok(reply)
            }
            _ => Err(self.unexpected(&format!("finished the call on handle {handle}"))),
        }
    }

    /// The abort of `op`: the next row must be it.
    pub(super) fn abort(&mut self, op: Op, handle: u32) -> Result<(), Diverged> {
        match self.next() {
            Some(Event::Abort { op: o }) if *o == op => {
                self.at += 1;
                Ok(())
            }
            _ => Err(self.unexpected(&format!("aborted the call on handle {handle}"))),
        }
    }

    /// The program waits after `polls` polls: the next row must be a wake
    /// then, or, for the driver (`cancel`), a cancel.
    pub(super) fn wait(&mut self, polls: u64, cancel: bool) -> Result<Waited, Diverged> {
        let waited = match self.next() {
            Some(Event::Wake {
                scope: Scope::Main,
                poll,
                handles,
            }) if *poll == polls => Waited::Wake(handles.clone()),
            Some(Event::Cancel {
                scope: Scope::Main,
                poll,
            }) if cancel && *poll == polls => Waited::Cancel,
            _ => return Err(self.unexpected(&format!("waited after {polls} polls"))),
        };
        self.at += 1;
        Ok(waited)
    }
}

/// What the driver's wait replays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waited {
    Wake(Vec<u32>),
    Cancel,
}

/// A repair of a call in flight, for the host to make before the program
/// starts again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repair {
    /// Call the `.start` import `module` `name`, adopting `handle`: the
    /// handle the program holds. The engine sends it again under its op
    /// with its request ([`Before::Resend`](super::Before::Resend)).
    /// `woken`: the program was woken for it already, so its completion
    /// wakes no one, and its `.finish` waits for it.
    Resend {
        module: String,
        name: String,
        handle: u32,
        woken: bool,
    },
    /// The call on `handle` is settled: hold it completed, ready for its
    /// `.finish`, which the engine answers. `woken` as for `Resend`.
    Settled { handle: u32, woken: bool },
}

/// The plan of a resume: where new handles start, each repair, and the
/// resources the resumed run lost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repairs {
    /// One past the largest handle the journal names.
    pub handle_end: u32,
    pub repairs: Vec<Repair>,
    /// Each host handle a completed call made, by its std type and
    /// number: the program may hold it, and nothing backs it now. Its
    /// next use returns its domain's closed error, and its number is
    /// never issued again.
    pub lost: Vec<(&'static str, u64)>,
}

/// The host handles the completed calls of `journal` made, by std type
/// and number, in row order ([`Repairs::lost`]). One disposed before the
/// crash is listed too: a closed handle answers as a lost one does.
pub(super) fn made(journal: &Journal) -> Vec<(&'static str, u64)> {
    let mut pending: HashSet<Op> = HashSet::default();
    let mut made = Vec::new();
    for event in journal.events() {
        let (op, reply) = match event {
            Event::Pending { op, .. } => {
                pending.insert(*op);
                continue;
            }
            Event::Result { op, reply } => (*op, reply),
            _ => continue,
        };
        let Some(Event::Intent { import, .. }) = journal.event(op) else {
            continue;
        };
        let Some((module, name)) = journal.import(*import) else {
            continue;
        };
        // A ready `.start`'s reply has its status first; a call's, or a
        // pending call's `.finish`'s, starts with the length.
        let payload = || {
            let mut at = 0;
            if name
                .rsplit_once('.')
                .is_some_and(|(_, part)| part == "start")
                && !pending.contains(&op)
            {
                leb::get(reply, &mut at, 64)?;
            }
            let len = usize::try_from(leb::get(reply, &mut at, 64)?).ok()?;
            reply.get(at..at.checked_add(len)?)
        };
        made.extend(payload().and_then(|p| super::made_handle(module, name, p)));
    }
    made
}

/// Each op pending on a handle, with whether a wake named it; and an
/// intent with no reply.
pub(super) type InFlight = (Vec<(Op, u32, bool)>, Option<Op>);

/// The calls in flight in `journal`: each op pending on a handle with no
/// result or abort, with whether a wake named it; and the op of an
/// intent with no reply at all, which must be the last row. A main
/// scope's step rows are refused: steps are not built yet.
pub(super) fn in_flight(journal: &Journal) -> Result<InFlight, String> {
    let mut woken: HashSet<Op> = HashSet::default();
    let mut live: HashMap<u32, Op> = HashMap::default();
    for event in journal.events() {
        match event {
            Event::Pending { op, handle } => {
                live.insert(*handle, *op);
            }
            Event::Wake {
                scope: Scope::Main,
                handles,
                ..
            } => woken.extend(handles.iter().filter_map(|h| live.get(h))),
            Event::StepBegin { .. } | Event::StepEnd { .. } => {
                return Err("the run has steps, which this hd cannot resume yet".into());
            }
            _ => {}
        }
    }
    let mut pending = Vec::new();
    let mut inline = None;
    for unfinished in journal.unfinished() {
        let super::Unfinished::Intent(op) = unfinished else {
            return Err("the run has steps, which this hd cannot resume yet".into());
        };
        match journal.pending_handle(op) {
            Some(h) => pending.push((op, h, woken.contains(&op))),
            None if op.0 + 1 == journal.events().len() as u64 => inline = Some(op),
            None => {
                return Err(format!(
                    "row {} is a call with no reply, and rows follow it",
                    op.0
                ));
            }
        }
    }
    Ok((pending, inline))
}
