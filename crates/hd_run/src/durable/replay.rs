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
//! A step's rows are the main instance's `StepBegin`, `Pending` and
//! `StepEnd`, which the cursor serves as a call's. The rows a step's
//! instance wrote, and a later attempt's `StepBegin`, interleave with
//! them, and are never served: the cursor passes over them. A finished
//! step's instance never starts again.
//!
//! Cost: the replay serves each row once, O(rows); the plan is one pass
//! over the rows, plus one `decide` per call in flight; the lost handles
//! are another, O(rows).

use std::fmt::Write as _;

use hd_base::{HashMap, HashSet, leb};

use super::{Event, Journal, Op, Panic, Scope, StepOutcome};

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
    /// The ops of the calls a step's instance made, which the cursor
    /// passes over.
    in_steps: HashSet<Op>,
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
        let mut replay = Replay {
            events: journal.events().to_vec(),
            imports,
            at: 1,
            in_steps: HashSet::default(),
        };
        replay.pass();
        replay
    }

    /// Moves past the next row, and the rows after it that no call of
    /// the main instance is served.
    fn advance(&mut self) {
        self.at += 1;
        self.pass();
    }

    /// Passes over the rows a step's instance wrote and a step's retries.
    fn pass(&mut self) {
        while let Some(event) = self.events.get(self.at) {
            let theirs = match event {
                Event::Intent {
                    scope: Scope::Step { .. },
                    ..
                } => {
                    self.in_steps.insert(Op(self.at as u64));
                    true
                }
                Event::Result { op, .. } | Event::Pending { op, .. } | Event::Abort { op } => {
                    self.in_steps.contains(op)
                }
                Event::Wake {
                    scope: Scope::Step { .. },
                    ..
                }
                | Event::Cancel {
                    scope: Scope::Step { .. },
                    ..
                } => true,
                Event::StepBegin { attempt, .. } => *attempt > 0,
                _ => false,
            };
            if !theirs {
                return;
            }
            self.at += 1;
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
        self.advance();
        self.served(op, true)
    }

    /// What follows the row of `op`, a call's or a step's: its reply,
    /// when `reply` allows one, or its pending handle; none at the end.
    fn served(&mut self, op: Op, reply: bool) -> Result<Served, Diverged> {
        Ok(match self.next() {
            None => Served::Unfinished(op),
            Some(Event::Result { op: o, reply: r }) if reply && *o == op => {
                let r = r.clone();
                self.advance();
                Served::Reply(r)
            }
            Some(&Event::Pending { op: o, handle }) if o == op => {
                self.advance();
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

    /// A step named `name` with `captures`: the next row must be its
    /// first `StepBegin`, with the same name and captures. Its `.start`
    /// is pending, or, at the journal's end, the resume starts it again.
    pub(super) fn step(&mut self, name: &str, captures: &[u8]) -> Result<Served, Diverged> {
        let Some(Event::StepBegin {
            step,
            attempt: 0,
            name: Some(recorded),
            captures: sent,
        }) = self.next()
        else {
            return Err(self.unexpected(&format!("started the step `{name}`")));
        };
        if recorded != name || sent != captures {
            return Err(Diverged(format!(
                "diverged at row {}: the program started the step `{name}` with {}, but the \
                 journal has the step `{recorded}` with {}",
                self.at,
                shown(captures),
                shown(sent)
            )));
        }
        let op = *step;
        self.advance();
        self.served(op, false)
    }

    /// The `.finish` of `op`: the next row must be its result, or, for a
    /// step, its `StepEnd`, which holds its value or its panic.
    pub(super) fn finish(
        &mut self,
        op: Op,
        handle: u32,
    ) -> Result<Result<Vec<u8>, Panic>, Diverged> {
        let served = match self.next() {
            Some(Event::Result { op: o, reply }) if *o == op => Ok(reply.clone()),
            Some(Event::StepEnd { step, outcome, .. }) if *step == op => match outcome {
                StepOutcome::Returned(value) => Ok(value.clone()),
                StepOutcome::Panic(panic) => Err(panic.clone()),
            },
            _ => return Err(self.unexpected(&format!("finished the call on handle {handle}"))),
        };
        self.advance();
        Ok(served)
    }

    /// The abort of `op`: the next row must be it.
    pub(super) fn abort(&mut self, op: Op, handle: u32) -> Result<(), Diverged> {
        match self.next() {
            Some(Event::Abort { op: o }) if *o == op => {
                self.advance();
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
        self.advance();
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
        // A step instance's handles are not the main instance's.
        let Some(Event::Intent {
            scope: Scope::Main,
            import,
            ..
        }) = journal.event(op)
        else {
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

/// A main-instance call or step in flight at a resume: its op, the
/// handle its `.start` is pending on, with whether a wake named it, and,
/// for a step, its latest attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Flying {
    pub op: Op,
    pub handle: Option<u32>,
    pub woken: bool,
    pub step: Option<u32>,
}

/// The calls and steps in flight in `journal`, in row order: each op
/// pending on a handle with no result, abort or `StepEnd`, with whether a
/// wake named it. With no handle, a call is the main instance's last
/// row, which the program makes again at the boundary, and a step's
/// `.start` was not answered, so the program starts it again there. Rows
/// a step's instance wrote may follow either.
pub(super) fn in_flight(journal: &Journal) -> Result<Vec<Flying>, String> {
    let mut woken: HashSet<Op> = HashSet::default();
    let mut live: HashMap<u32, Op> = HashMap::default();
    let main = |op: &Op| {
        matches!(
            journal.event(*op),
            Some(
                Event::Intent {
                    scope: Scope::Main,
                    ..
                } | Event::StepBegin { .. }
            )
        )
    };
    // The main instance's last row, past the rows of steps' instances.
    let mut last = None;
    for (i, event) in journal.events().iter().enumerate() {
        let op = Op(i as u64);
        match event {
            Event::Pending { op, handle } if main(op) => {
                live.insert(*handle, *op);
            }
            Event::Wake {
                scope: Scope::Main,
                handles,
                ..
            } => woken.extend(handles.iter().filter_map(|h| live.get(h))),
            _ => {}
        }
        let theirs = match event {
            Event::Intent { scope, .. }
            | Event::Wake { scope, .. }
            | Event::Cancel { scope, .. } => *scope != Scope::Main,
            Event::Result { op, .. } | Event::Pending { op, .. } | Event::Abort { op } => !main(op),
            Event::StepBegin { attempt, .. } => *attempt > 0,
            _ => false,
        };
        if !theirs {
            last = Some(op);
        }
    }
    let mut flying = Vec::new();
    for unfinished in journal.unfinished() {
        let (op, step) = match unfinished {
            super::Unfinished::Intent(op) => (op, None),
            super::Unfinished::Step { step, attempt } => (step, Some(attempt)),
        };
        let handle = journal.pending_handle(op);
        if handle.is_none() && step.is_none() && last != Some(op) {
            return Err(format!(
                "row {} is a call with no reply, and rows follow it",
                op.0
            ));
        }
        flying.push(Flying {
            op,
            handle,
            woken: woken.contains(&op),
            step,
        });
    }
    Ok(flying)
}
