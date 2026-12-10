//! A durable run's journal (`docs/future-work/DURABLE_EXECUTION.md`,
//! "Recording" and "Resume"). It has three parts: the rows, a [`Writer`]
//! that makes each row durable before it returns, and a strict [`read`]
//! that tells a torn tail from interior corruption.
//!
//! Replay is uniform: a resume serves the recorded results in order and
//! checks each request against its row. Recovery happens only at the
//! resume boundary, for the operations [`Journal::unfinished`] lists: the
//! durable engine's [`decide`] reads each one's request and its own
//! probes (`decide.rs`). The engine sits on the import boundary
//! (`engine.rs`: [`Engine`] and tier 1's [`Tier1`]), so the journal knows
//! no host: a row names an import and holds bytes, and no recovery class.
//!
//! The REPL's journal (`crate::journal`) keeps its own format. This one
//! is separate, so neither reinterprets the other's bytes.
//!
//! # Frames
//!
//! `journal = Header Row*`. Each row is one frame:
//!
//! | Field | Bytes |
//! | --- | --- |
//! | magic `hJ` | 2 |
//! | kind | 1 |
//! | index | 8, little-endian |
//! | payload length | 4, little-endian |
//! | header check | 4: CRC-32 of the fields above |
//! | payload | the length |
//! | row check | 4: the CRC-32 continued over the header check and payload |
//!
//! The `Header` row's checks start from the plain CRC-32 register. Every
//! later row's start from the register after the run id (the run's
//! seed), so a frame copied from another run never passes. The index is
//! the row's position. An operation's identity ([`Op`]) is the run id and
//! the index of the row that started it, and rows never move. A payload
//! is guest bytes, which a 32-bit memory bounds, so its length takes 4
//! bytes.
//!
//! # Payloads
//!
//! A uleb is unsigned LEB128. "Bytes" are a uleb length, then the bytes;
//! a text is bytes of UTF-8.
//!
//! | Row | Payload |
//! | --- | --- |
//! | `Header` | format: uleb, run id: 16 bytes |
//! | `Intent` | scope, import: uleb, [module and name: text, when the import is new], request: bytes, probes: 0, or 1 then bytes |
//! | `Result` | op: uleb, reply: bytes |
//! | `Pending` | op: uleb, handle: uleb |
//! | `Abort` | op: uleb |
//! | `Wake` | scope, poll count: uleb, handle count: uleb, handles: uleb each |
//! | `Cancel` | scope, poll count: uleb |
//! | `StepBegin` | attempt: uleb, then the name (text) for attempt 0, else the step's op (uleb); captures: bytes |
//! | `StepEnd` | step: uleb, attempt: uleb, 0 then the value: bytes, or 1 then a panic |
//! | `End` | 0 then the exit status: 1 byte, or 1 then a panic |
//!
//! A `.start` that does not finish at once is pending on a handle, which
//! its `Pending` row records before the guest sees the handle. A later
//! `Wake` names that handle, and its op's `Result` or `Abort` ends it.
//! While its op is live, a handle names it alone: so the reader maps each
//! handle to its op, and a resume knows which call every handle it holds
//! names.
//!
//! A scope is uleb 0 for the main instance, or the step's op plus 1, then
//! its attempt (uleb). A panic is its category, then its message (texts).
//! An import is numbered by the first `Intent` that names it, as the
//! REPL's journal numbers its methods. Request, reply, probes, captures and
//! a step's value are the engine's bytes, in the boundary's own encoding:
//! the journal stores them whole and never decodes them.
//!
//! # Durability
//!
//! [`Writer`] writes one frame and syncs it before it returns, and writes
//! nothing more after a failed write or sync. So at most one row is ever
//! not yet durable, and it is the last one. An intent is durable before
//! its call is dispatched, a result before the guest sees it, and an
//! abort before the provider is told to stop, because the caller waits
//! for each append.
//!
//! # Reading
//!
//! [`read`] takes whole rows in order. At the first bad frame, it looks
//! at every later position for a frame header that passes its check.
//! None: the bad bytes are a torn tail, reported as [`Journal::torn`],
//! for the caller to cut. One: a durable row was damaged, and the read
//! fails with [`Corrupt`]. It discards no row and changes nothing. A
//! header that passes is taken as a valid row, so the scan costs a
//! constant per position. A run's seed makes a false one about 2^-48 per
//! position. A frame that passes its checks but breaks the row order, or
//! does not decode, is corruption as well.
//!
//! References. SQLite's WAL copies its header's salt into every frame,
//! so frames left from an earlier log fail; the run's seed does that
//! here. SQLite's checksums are cumulative and its reader stops at the
//! first bad frame, so it cannot tell corruption from a torn tail. These
//! checks are per frame and the header has its own, so the reader can
//! look past a bad frame. The `RocksDB` log's recovery modes draw the
//! same line: `kTolerateCorruptedTailRecords` accepts a damaged tail and
//! fails on damage before it. The rows follow Restate's journal: one
//! entry per call with its full request, and its completion as a later
//! entry that names it.
//!
//! # Cost
//!
//! An append costs its row's bytes: one encode, one write and one sync.
//! It never rewrites or rereads the file. [`read`] is one pass:
//! each byte is checked once as part of a row, and a scan position after
//! a bad frame costs at most a 15-byte check.

use std::fmt;
use std::io;

use hd_base::{HashMap, leb};

use crate::journal::crc32_update;

mod decide;
mod engine;
mod replay;
mod time;
pub use decide::{
    Decision, Probe, TEMP_NAME, Unsettled, decide, idempotent, lost_reply, made_handle, probes,
    sleep_remaining,
};
pub use engine::{Before, Call, Engine, InStep, Part, StepRow, Ticket, Tier1};
pub use replay::{Diverged, Repair, Repairs, Waited};
pub use time::{Clocks, SystemClocks};

/// The format number of a `Header` row.
pub const FORMAT: u64 = 1;

const MAGIC: [u8; 2] = *b"hJ";
/// Magic, kind, index and payload length.
const FIELDS: usize = 2 + 1 + 8 + 4;
/// The fields and the header check.
const HEAD: usize = FIELDS + 4;
/// The row check after the payload.
const CHECK: usize = 4;

/// Row kinds, as the frame's kind byte holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Header,
    Intent,
    Result,
    Abort,
    Wake,
    Cancel,
    StepBegin,
    StepEnd,
    End,
    Pending,
}

impl Kind {
    const ALL: [Kind; 10] = [
        Kind::Header,
        Kind::Intent,
        Kind::Result,
        Kind::Abort,
        Kind::Wake,
        Kind::Cancel,
        Kind::StepBegin,
        Kind::StepEnd,
        Kind::End,
        Kind::Pending,
    ];
}

/// An operation: the index of the row that started it, an `Intent` or a
/// step's first `StepBegin`. With the run id, it is the operation's
/// identity, which a resume keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Op(pub u64);

/// The instance that wrote a row: the run's main instance, or an attempt
/// of a step, which runs in its own instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Main,
    Step { step: Op, attempt: u32 },
}

/// A panic, as an `End` or `StepEnd` row records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panic {
    pub category: String,
    pub message: String,
}

/// How the main instance ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Exit(u8),
    Panic(Panic),
}

/// How a step attempt ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    /// The step's value, framed by the engine.
    Returned(Vec<u8>),
    Panic(Panic),
}

/// One decoded row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Header {
        format: u64,
        run: u128,
    },
    /// A host call, before it is dispatched: its import ([`Journal::import`]),
    /// its whole request, and the engine's own data for the call: what
    /// its probes answered, such as a file's state before an append, or a
    /// sleep's deadline. Replay never serves the probes to the guest.
    Intent {
        scope: Scope,
        import: u32,
        request: Vec<u8>,
        probes: Option<Vec<u8>>,
    },
    /// The reply of the call `op` started, before the guest sees it.
    Result {
        op: Op,
        reply: Vec<u8>,
    },
    /// The `.start` of `op` is pending on `handle`, before the guest sees
    /// the handle. Its `.finish`'s reply is the op's `Result`.
    Pending {
        op: Op,
        handle: u32,
    },
    /// The program aborted `op`, before its provider was told to stop.
    /// The operation gets no later row.
    Abort {
        op: Op,
    },
    /// A wake of `scope` with `handles`, after `poll` polls.
    Wake {
        scope: Scope,
        poll: u64,
        handles: Vec<u32>,
    },
    /// The host cancelled `scope`'s root, after `poll` polls.
    Cancel {
        scope: Scope,
        poll: u64,
    },
    /// An attempt of the step `step` starts. Attempt 0's row is the
    /// step's op and carries its name; a later attempt keeps the op.
    StepBegin {
        step: Op,
        attempt: u32,
        name: Option<String>,
        captures: Vec<u8>,
    },
    StepEnd {
        step: Op,
        attempt: u32,
        outcome: StepOutcome,
    },
    End(End),
}

/// An operation a resume must settle at its boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unfinished {
    /// A main-instance intent with no result and no abort. The durable
    /// engine's `decide` settles it, from its request and probes.
    Intent(Op),
    /// A step whose latest attempt has no `StepEnd` and no abort. It
    /// starts attempt `attempt + 1`.
    Step { step: Op, attempt: u32 },
}

/// Where a read stopped on a damaged row: the row's byte offset and
/// index, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Corrupt {
    pub offset: usize,
    pub row: u64,
    pub why: &'static str,
}

impl fmt::Display for Corrupt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the journal is corrupt at row {} (byte {}): {}",
            self.row, self.offset, self.why
        )
    }
}

impl std::error::Error for Corrupt {}

/// Each row's place in an operation's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    /// Not an operation.
    Row,
    /// An intent with no result yet; `step` when a step attempt made it.
    Started {
        step: bool,
    },
    /// A `.start` pending on `handle`, with no result yet.
    Pending {
        step: bool,
        handle: u32,
    },
    Done,
    Aborted,
    /// A step whose attempt `attempt` runs or ran with no end, and the
    /// handle its `.start` is pending on in the main instance, once its
    /// `Pending` row is written.
    Step {
        attempt: u32,
        handle: Option<u32>,
    },
    StepEnded,
}

/// What a row claims, without its bytes: what [`State::plan`] checks.
enum Shape<'a> {
    Header,
    Intent {
        scope: Scope,
        import: u32,
        names: Option<(&'a str, &'a str)>,
    },
    Result(Op),
    Pending(Op, u32),
    Abort(Op),
    Wake(Scope),
    Cancel(Scope),
    StepBegin {
        step: Op,
        attempt: u32,
    },
    StepEnd {
        step: Op,
        attempt: u32,
    },
    End,
}

/// The changes one row makes, applied once it is durable or read.
struct Plan {
    row: Status,
    target: Option<(usize, Status)>,
    import: Option<(String, String)>,
    /// A handle now names an op, or, `None`, no longer does.
    handle: Option<(u32, Option<Op>)>,
    end: bool,
}

/// The row rules both sides enforce: the writer before it writes a row,
/// the reader for every row it takes. Each check is O(1).
#[derive(Clone, Debug, Default)]
struct State {
    /// By row index.
    status: Vec<Status>,
    imports: Vec<(String, String)>,
    /// The op each live pending handle names.
    handles: HashMap<u32, Op>,
    /// One past the largest handle any `Pending` row named.
    handle_end: u32,
    ended: bool,
}

impl State {
    fn next(&self) -> u64 {
        self.status.len() as u64
    }

    fn slot(&self, op: Op) -> Option<(usize, Status)> {
        let i = usize::try_from(op.0).ok()?;
        Some((i, *self.status.get(i)?))
    }

    fn scope(&self, scope: Scope) -> Result<bool, &'static str> {
        match scope {
            Scope::Main => Ok(false),
            Scope::Step { step, attempt } => match self.slot(step) {
                Some((_, Status::Step { attempt: a, .. })) if a == attempt => Ok(true),
                _ => Err("it names a step attempt that is not running"),
            },
        }
    }

    fn plan(&self, shape: &Shape<'_>) -> Result<Plan, &'static str> {
        if self.ended {
            return Err("it follows the run's `End` row");
        }
        match (self.status.is_empty(), matches!(shape, Shape::Header)) {
            (true, false) => return Err("the journal does not start with its `Header` row"),
            (false, true) => return Err("it is a second `Header` row"),
            _ => {}
        }
        let mut plan = Plan {
            row: Status::Row,
            target: None,
            import: None,
            handle: None,
            end: false,
        };
        match *shape {
            Shape::Header | Shape::Cancel(Scope::Main) => {}
            Shape::Cancel(scope) => {
                self.scope(scope)?;
            }
            Shape::Wake(scope) => {
                self.scope(scope)?;
            }
            Shape::Intent {
                scope,
                import,
                names,
            } => {
                let step = self.scope(scope)?;
                let known = self.imports.len();
                match (usize::try_from(import).ok(), names) {
                    (Some(i), None) if i < known => {}
                    (Some(i), Some((module, name))) if i == known => {
                        plan.import = Some((module.to_owned(), name.to_owned()));
                    }
                    _ => return Err("it names its import out of order"),
                }
                plan.row = Status::Started { step };
            }
            // A step instance's handles are its own: only the main
            // instance's name an op in `handles`.
            Shape::Result(op) => match self.slot(op) {
                Some((i, Status::Started { .. })) => plan.target = Some((i, Status::Done)),
                Some((i, Status::Pending { handle, step })) => {
                    plan.target = Some((i, Status::Done));
                    plan.handle = (!step).then_some((handle, None));
                }
                _ => return Err("it answers no call that waits for its result"),
            },
            Shape::Pending(op, handle) => match self.slot(op) {
                Some((i, Status::Started { step: true })) => {
                    plan.target = Some((i, Status::Pending { step: true, handle }));
                }
                _ if self.handles.contains_key(&handle) => {
                    return Err("its handle is another live call's");
                }
                Some((i, Status::Started { step: false })) => {
                    plan.target = Some((
                        i,
                        Status::Pending {
                            step: false,
                            handle,
                        },
                    ));
                    plan.handle = Some((handle, Some(op)));
                }
                // A step's `.start`, pending in the main instance.
                Some((
                    i,
                    Status::Step {
                        attempt,
                        handle: None,
                    },
                )) => {
                    let handle = Some(handle);
                    plan.target = Some((i, Status::Step { attempt, handle }));
                    plan.handle = handle.map(|h| (h, Some(op)));
                }
                _ => return Err("it is the pending reply of no started call"),
            },
            Shape::Abort(op) => match self.slot(op) {
                Some((i, Status::Started { .. } | Status::Done)) => {
                    plan.target = Some((i, Status::Aborted));
                }
                Some((i, Status::Pending { handle, step })) => {
                    plan.target = Some((i, Status::Aborted));
                    plan.handle = (!step).then_some((handle, None));
                }
                Some((i, Status::Step { handle, .. })) => {
                    plan.target = Some((i, Status::Aborted));
                    plan.handle = handle.map(|h| (h, None));
                }
                _ => return Err("it aborts no live operation"),
            },
            Shape::StepBegin { step, attempt: 0 } => {
                if step.0 != self.next() {
                    return Err("a first attempt is not its own step");
                }
                plan.row = Status::Step {
                    attempt: 0,
                    handle: None,
                };
            }
            Shape::StepBegin { step, attempt } => match self.slot(step) {
                Some((i, Status::Step { attempt: a, handle }))
                    if a.checked_add(1) == Some(attempt) =>
                {
                    plan.target = Some((i, Status::Step { attempt, handle }));
                }
                _ => return Err("it retries no unfinished step, or skips an attempt"),
            },
            Shape::StepEnd { step, attempt } => match self.slot(step) {
                Some((i, Status::Step { attempt: a, handle })) if a == attempt => {
                    plan.target = Some((i, Status::StepEnded));
                    plan.handle = handle.map(|h| (h, None));
                }
                _ => return Err("it ends no running step attempt"),
            },
            Shape::End => plan.end = true,
        }
        Ok(plan)
    }

    fn commit(&mut self, plan: Plan) {
        if let Some((i, status)) = plan.target {
            self.status[i] = status;
        }
        self.imports.extend(plan.import);
        match plan.handle {
            Some((handle, Some(op))) => {
                self.handles.insert(handle, op);
                self.handle_end = self.handle_end.max(handle.saturating_add(1));
            }
            Some((handle, None)) => {
                self.handles.remove(&handle);
            }
            None => {}
        }
        self.status.push(plan.row);
        self.ended |= plan.end;
    }
}

#[cfg(test)]
thread_local! {
    /// The bytes the checks of this thread have read: what the tests
    /// bound the reader's work by.
    pub(crate) static CHECKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn crc(register: u32, bytes: &[u8]) -> u32 {
    #[cfg(test)]
    CHECKED.with(|c| c.set(c.get() + bytes.len()));
    crc32_update(register, bytes)
}

/// The register a run's rows after its `Header` start their checks from.
fn seed(run: u128) -> u32 {
    crc(!0, &run.to_le_bytes())
}

/// The register row `index` starts its checks from.
fn start(index: u64, seed: u32) -> u32 {
    if index == 0 { !0 } else { seed }
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(word)
}

/// A frame header at `at` that passes its check from `register`: its kind
/// byte, index, payload length and the register after the fields.
fn header(b: &[u8], at: usize, register: u32) -> Option<(u8, u64, usize, u32)> {
    let fields = b.get(at..at.checked_add(HEAD)?)?;
    if fields[..2] != MAGIC {
        return None;
    }
    let h = crc(register, &fields[..FIELDS]);
    if !h != le_u32(fields, FIELDS) {
        return None;
    }
    let mut index = [0; 8];
    index.copy_from_slice(&fields[3..11]);
    let len = usize::try_from(le_u32(fields, 11)).ok()?;
    Some((fields[2], u64::from_le_bytes(index), len, h))
}

/// Fills the header and check of the frame `buf` holds: `HEAD` reserved
/// bytes, then the payload.
fn seal(buf: &mut Vec<u8>, register: u32, kind: Kind, index: u64) -> io::Result<()> {
    let len = u32::try_from(buf.len() - HEAD).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "a row's payload is larger than a 32-bit memory",
        )
    })?;
    buf[..2].copy_from_slice(&MAGIC);
    buf[2] = kind as u8;
    buf[3..11].copy_from_slice(&index.to_le_bytes());
    buf[11..FIELDS].copy_from_slice(&len.to_le_bytes());
    let h = crc(register, &buf[..FIELDS]);
    buf[FIELDS..HEAD].copy_from_slice(&(!h).to_le_bytes());
    let check = !crc(h, &buf[FIELDS..]);
    buf.extend_from_slice(&check.to_le_bytes());
    Ok(())
}

/// A journal read by [`read`]: its rows, decoded, and where its valid
/// bytes end.
#[derive(Debug)]
pub struct Journal {
    events: Vec<Event>,
    state: State,
    valid: usize,
    torn: usize,
}

impl Journal {
    /// The rows, in order: `events()[i]` is row `i`, and `Op(i)` names it.
    #[must_use]
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// The row that started `op`.
    #[must_use]
    pub fn event(&self, op: Op) -> Option<&Event> {
        self.events.get(usize::try_from(op.0).ok()?)
    }

    /// The module and name of import `id`.
    #[must_use]
    pub fn import(&self, id: u32) -> Option<(&str, &str)> {
        let (module, name) = self.state.imports.get(usize::try_from(id).ok()?)?;
        Some((module, name))
    }

    /// The bytes of the whole rows. A writer that resumes appends here,
    /// after the caller cuts the torn tail and syncs the cut.
    #[must_use]
    pub fn valid_len(&self) -> usize {
        self.valid
    }

    /// The bytes of the torn tail after the valid rows: a row whose write
    /// or sync the crash interrupted.
    #[must_use]
    pub fn torn(&self) -> usize {
        self.torn
    }

    /// The handle `op`'s `.start` is pending on, while it is unfinished.
    #[must_use]
    pub fn pending_handle(&self, op: Op) -> Option<u32> {
        match self.state.slot(op)?.1 {
            Status::Pending { handle, .. }
            | Status::Step {
                handle: Some(handle),
                ..
            } => Some(handle),
            _ => None,
        }
    }

    /// One past the largest handle the journal names: a resumed host
    /// starts its new handles here, so no new handle is an old one.
    #[must_use]
    pub fn handle_end(&self) -> u32 {
        self.state.handle_end
    }

    /// Whether the run's `End` row is written: a resume refuses the run.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.state.ended
    }

    /// The operations a resume settles at its boundary, in row order. An
    /// intent a step attempt made is not one: its step starts again.
    pub fn unfinished(&self) -> impl Iterator<Item = Unfinished> + '_ {
        self.state
            .status
            .iter()
            .enumerate()
            .filter_map(|(i, status)| {
                let op = Op(i as u64);
                match *status {
                    Status::Started { step: false } | Status::Pending { step: false, .. } => {
                        Some(Unfinished::Intent(op))
                    }
                    Status::Step { attempt, .. } => Some(Unfinished::Step { step: op, attempt }),
                    _ => None,
                }
            })
    }
}

/// Reads the journal `b` of the run `run` in one pass. A torn tail is
/// left out and reported ([`Journal::torn`]); a damaged row with any valid
/// row after it, a row that breaks the order or does not decode, and
/// another run's journal are [`Corrupt`]. Nothing is discarded silently.
pub fn read(b: &[u8], run: u128) -> Result<Journal, Corrupt> {
    let seed = seed(run);
    let mut state = State::default();
    let mut events = Vec::new();
    let mut at = 0;
    while at < b.len() {
        let index = state.next();
        let fail = |why| Corrupt {
            offset: at,
            row: index,
            why,
        };
        let Some((kind, claimed, len, h)) = header(b, at, start(index, seed)) else {
            return cut(b, at, at + 1, seed, events, state);
        };
        if claimed != index {
            return Err(fail("its index breaks the row order"));
        }
        let end = at
            .checked_add(HEAD + len + CHECK)
            .ok_or(fail("its length overflows"))?;
        if end > b.len() {
            // Its header was written and its payload was not.
            return cut(b, at, b.len(), seed, events, state);
        }
        if !crc(h, &b[at + FIELDS..end - CHECK]) != le_u32(b, end - CHECK) {
            return cut(b, at, end, seed, events, state);
        }
        let kind = *Kind::ALL
            .get(usize::from(kind))
            .ok_or(fail("its kind is unknown"))?;
        let (event, names) = decode(kind, &b[at + HEAD..end - CHECK], &state, index, run)
            .ok_or(fail("its payload does not decode"))?;
        let plan = state.plan(&event.shape(names.as_ref())).map_err(fail)?;
        state.commit(plan);
        events.push(event);
        at = end;
    }
    Ok(Journal {
        events,
        state,
        valid: at,
        torn: 0,
    })
}

/// The read's end at the bad frame at `bad`: a torn tail when no frame
/// header from `scan` on passes its check, else corruption.
fn cut(
    b: &[u8],
    bad: usize,
    scan: usize,
    seed: u32,
    events: Vec<Event>,
    state: State,
) -> Result<Journal, Corrupt> {
    if (scan..b.len()).any(|p| header(b, p, seed).is_some()) {
        return Err(Corrupt {
            offset: bad,
            row: state.next(),
            why: "it is damaged, and valid rows follow it",
        });
    }
    Ok(Journal {
        events,
        state,
        valid: bad,
        torn: b.len() - bad,
    })
}

impl Event {
    fn shape<'a>(&self, names: Option<&'a (String, String)>) -> Shape<'a> {
        match *self {
            Event::Header { .. } => Shape::Header,
            Event::Intent { scope, import, .. } => Shape::Intent {
                scope,
                import,
                names: names.map(|(m, n)| (m.as_str(), n.as_str())),
            },
            Event::Result { op, .. } => Shape::Result(op),
            Event::Pending { op, handle } => Shape::Pending(op, handle),
            Event::Abort { op } => Shape::Abort(op),
            Event::Wake { scope, .. } => Shape::Wake(scope),
            Event::Cancel { scope, .. } => Shape::Cancel(scope),
            Event::StepBegin { step, attempt, .. } => Shape::StepBegin { step, attempt },
            Event::StepEnd { step, attempt, .. } => Shape::StepEnd { step, attempt },
            Event::End(_) => Shape::End,
        }
    }
}

type Decoded = (Event, Option<(String, String)>);

/// Decodes a row's payload; for an intent that names a new import, also
/// the import's module and name.
fn decode(kind: Kind, b: &[u8], state: &State, index: u64, run: u128) -> Option<Decoded> {
    let at = &mut 0;
    let mut names = None;
    let event = match kind {
        Kind::Header => {
            let format = leb::get(b, at, 64)?;
            let mut id = [0; 16];
            id.copy_from_slice(take(b, at, 16)?);
            let id = u128::from_le_bytes(id);
            if format != FORMAT || id != run {
                return None;
            }
            Event::Header { format, run: id }
        }
        Kind::Intent => {
            let scope = get_scope(b, at)?;
            let import = u32::try_from(leb::get(b, at, 32)?).ok()?;
            if usize::try_from(import).ok()? == state.imports.len() {
                names = Some((get_text(b, at)?, get_text(b, at)?));
            }
            let request = get_bytes(b, at)?;
            let probes = match take(b, at, 1)?[0] {
                0 => None,
                1 => Some(get_bytes(b, at)?),
                _ => return None,
            };
            Event::Intent {
                scope,
                import,
                request,
                probes,
            }
        }
        Kind::Result => Event::Result {
            op: Op(leb::get(b, at, 64)?),
            reply: get_bytes(b, at)?,
        },
        Kind::Abort => Event::Abort {
            op: Op(leb::get(b, at, 64)?),
        },
        Kind::Pending => Event::Pending {
            op: Op(leb::get(b, at, 64)?),
            handle: u32::try_from(leb::get(b, at, 32)?).ok()?,
        },
        Kind::Wake => {
            let scope = get_scope(b, at)?;
            let poll = leb::get(b, at, 64)?;
            let n = leb::get(b, at, 64)?;
            let handles = (0..n)
                .map(|_| u32::try_from(leb::get(b, at, 32)?).ok())
                .collect::<Option<_>>()?;
            Event::Wake {
                scope,
                poll,
                handles,
            }
        }
        Kind::Cancel => Event::Cancel {
            scope: get_scope(b, at)?,
            poll: leb::get(b, at, 64)?,
        },
        Kind::StepBegin => {
            let attempt = u32::try_from(leb::get(b, at, 32)?).ok()?;
            let (step, name) = if attempt == 0 {
                (Op(index), Some(get_text(b, at)?))
            } else {
                (Op(leb::get(b, at, 64)?), None)
            };
            Event::StepBegin {
                step,
                attempt,
                name,
                captures: get_bytes(b, at)?,
            }
        }
        Kind::StepEnd => Event::StepEnd {
            step: Op(leb::get(b, at, 64)?),
            attempt: u32::try_from(leb::get(b, at, 32)?).ok()?,
            outcome: match take(b, at, 1)?[0] {
                0 => StepOutcome::Returned(get_bytes(b, at)?),
                1 => StepOutcome::Panic(get_panic(b, at)?),
                _ => return None,
            },
        },
        Kind::End => Event::End(match take(b, at, 1)?[0] {
            0 => End::Exit(take(b, at, 1)?[0]),
            1 => End::Panic(get_panic(b, at)?),
            _ => return None,
        }),
    };
    (*at == b.len()).then_some((event, names))
}

fn take<'b>(b: &'b [u8], at: &mut usize, len: usize) -> Option<&'b [u8]> {
    let bytes = b.get(*at..at.checked_add(len)?)?;
    *at += len;
    Some(bytes)
}

fn get_bytes(b: &[u8], at: &mut usize) -> Option<Vec<u8>> {
    let len = usize::try_from(leb::get(b, at, 64)?).ok()?;
    Some(take(b, at, len)?.to_vec())
}

fn get_text(b: &[u8], at: &mut usize) -> Option<String> {
    String::from_utf8(get_bytes(b, at)?).ok()
}

fn get_scope(b: &[u8], at: &mut usize) -> Option<Scope> {
    Some(match leb::get(b, at, 64)? {
        0 => Scope::Main,
        n => Scope::Step {
            step: Op(n - 1),
            attempt: u32::try_from(leb::get(b, at, 32)?).ok()?,
        },
    })
}

fn get_panic(b: &[u8], at: &mut usize) -> Option<Panic> {
    Some(Panic {
        category: get_text(b, at)?,
        message: get_text(b, at)?,
    })
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    leb::put(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn put_scope(out: &mut Vec<u8>, scope: Scope) {
    match scope {
        Scope::Main => leb::put(out, 0),
        Scope::Step { step, attempt } => {
            leb::put(out, step.0 + 1);
            leb::put(out, u64::from(attempt));
        }
    }
}

fn put_panic(out: &mut Vec<u8>, panic: &Panic) {
    put_bytes(out, panic.category.as_bytes());
    put_bytes(out, panic.message.as_bytes());
}

/// Where a [`Writer`] appends: a run's `journal` file, or memory in tests.
pub trait Sink {
    /// Appends `bytes` at the end.
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Returns once every appended byte is durable.
    fn sync(&mut self) -> io::Result<()>;
}

/// Memory, whose sync does nothing: a journal no crash outlives.
impl Sink for Vec<u8> {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Sink for std::fs::File {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        io::Write::write_all(self, bytes)
    }

    /// `fdatasync`, which on Apple platforms is `F_FULLFSYNC`.
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

/// Appends a durable run's rows, each durable when its call returns `Ok`.
///
/// A call the row rules refuse (a result for an operation that is not
/// waiting, a row after `End`) fails with `InvalidInput` and writes
/// nothing. A failed write or sync fails this call and every later one,
/// so a partly written row stays the last bytes: a torn tail, which the
/// next [`read`] cuts. The run stops and stays resumable.
#[derive(Debug)]
pub struct Writer<S: Sink> {
    sink: S,
    run: u128,
    seed: u32,
    state: State,
    /// Per call site of the engine, its import number plus one; 0 until
    /// it is looked up.
    sites: Vec<u32>,
    /// The import numbers by module and name, for a site's first call.
    numbers: HashMap<(String, String), u32>,
    /// The frame being written.
    buf: Vec<u8>,
    failed: bool,
}

impl<S: Sink> Writer<S> {
    /// Starts the journal of the run `run` in the empty `sink`: its
    /// `Header` row.
    pub fn create(sink: S, run: u128) -> io::Result<Writer<S>> {
        let mut writer = Writer::with(sink, run, State::default());
        writer.append(Kind::Header, &Shape::Header, |out| {
            leb::put(out, FORMAT);
            out.extend_from_slice(&run.to_le_bytes());
        })?;
        Ok(writer)
    }

    /// Continues `journal`, which [`read`] read for the run `run`, in
    /// `sink`, which holds exactly its [`Journal::valid_len`] bytes. A
    /// journal with no `Header` row, or that ended, is refused. It copies
    /// the journal's row states, once: O(rows).
    pub fn resume(sink: S, run: u128, journal: &Journal) -> io::Result<Writer<S>> {
        if journal.state.status.is_empty() || journal.state.ended {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a journal with no rows, or whose run ended, takes no more rows",
            ));
        }
        let mut writer = Writer::with(sink, run, journal.state.clone());
        writer.numbers = (0u32..)
            .zip(&writer.state.imports)
            .map(|(i, names)| (names.clone(), i))
            .collect();
        Ok(writer)
    }

    fn with(sink: S, run: u128, state: State) -> Writer<S> {
        Writer {
            sink,
            run,
            seed: seed(run),
            state,
            sites: Vec::new(),
            numbers: HashMap::default(),
            buf: Vec::new(),
            failed: false,
        }
    }

    /// The sink, as written so far.
    pub fn sink(&self) -> &S {
        &self.sink
    }

    /// The run's id.
    #[must_use]
    pub fn run(&self) -> u128 {
        self.run
    }

    /// Whether `scope` may write a row: the main instance, or a step
    /// attempt that is still running. A step's instance that goes on
    /// after its step was aborted writes nothing more.
    #[must_use]
    pub fn running(&self, scope: Scope) -> bool {
        self.state.scope(scope).is_ok()
    }

    /// One past the largest handle a `Pending` row named.
    #[must_use]
    pub fn handle_end(&self) -> u32 {
        self.state.handle_end
    }

    /// Writes `kind`'s row, which `shape` describes and `payload` encodes,
    /// and syncs it; the row's index.
    fn append(
        &mut self,
        kind: Kind,
        shape: &Shape<'_>,
        payload: impl FnOnce(&mut Vec<u8>),
    ) -> io::Result<Op> {
        if self.failed {
            return Err(io::Error::other(
                "an earlier journal write failed; the journal takes no more rows",
            ));
        }
        let plan = self
            .state
            .plan(shape)
            .map_err(|why| io::Error::new(io::ErrorKind::InvalidInput, why))?;
        let index = self.state.next();
        self.buf.clear();
        self.buf.resize(HEAD, 0);
        payload(&mut self.buf);
        seal(&mut self.buf, start(index, self.seed), kind, index)?;
        if let Err(error) = self.sink.append(&self.buf).and_then(|()| self.sink.sync()) {
            self.failed = true;
            return Err(error);
        }
        self.state.commit(plan);
        Ok(Op(index))
    }

    /// The intent of a call through the engine's call site `site` of the
    /// import `module` `name`, with its whole `request` and the engine's
    /// `probes`: the call's op. Dispatch the call only once this returns.
    pub fn intent(
        &mut self,
        site: usize,
        (module, name): (&str, &str),
        scope: Scope,
        request: &[u8],
        probes: Option<&[u8]>,
    ) -> io::Result<Op> {
        let known = match self.sites.get(site) {
            Some(&n) if n > 0 => Some(n - 1),
            _ => self
                .numbers
                .get(&(module.to_owned(), name.to_owned()))
                .copied(),
        };
        let import = match known {
            Some(i) => i,
            None => u32::try_from(self.state.imports.len())
                .map_err(|_| io::Error::other("more imports than a module holds"))?,
        };
        let names = known.is_none().then_some((module, name));
        let shape = Shape::Intent {
            scope,
            import,
            names,
        };
        let op = self.append(Kind::Intent, &shape, |out| {
            put_scope(out, scope);
            leb::put(out, u64::from(import));
            if let Some((module, name)) = names {
                put_bytes(out, module.as_bytes());
                put_bytes(out, name.as_bytes());
            }
            put_bytes(out, request);
            match probes {
                None => out.push(0),
                Some(probes) => {
                    out.push(1);
                    put_bytes(out, probes);
                }
            }
        })?;
        if names.is_some() {
            self.numbers
                .insert((module.to_owned(), name.to_owned()), import);
        }
        if self.sites.len() <= site {
            self.sites.resize(site + 1, 0);
        }
        self.sites[site] = import + 1;
        Ok(op)
    }

    /// The reply of the call `op`. Deliver it to the guest only once this
    /// returns.
    pub fn result(&mut self, op: Op, reply: &[u8]) -> io::Result<()> {
        self.append(Kind::Result, &Shape::Result(op), |out| {
            leb::put(out, op.0);
            put_bytes(out, reply);
        })
        .map(drop)
    }

    /// The `.start` of `op` is pending on `handle`. Give the guest the
    /// handle only once this returns.
    pub fn pending(&mut self, op: Op, handle: u32) -> io::Result<()> {
        self.append(Kind::Pending, &Shape::Pending(op, handle), |out| {
            leb::put(out, op.0);
            leb::put(out, u64::from(handle));
        })
        .map(drop)
    }

    /// The program aborts `op`. Tell its provider to stop only once this
    /// returns.
    pub fn abort(&mut self, op: Op) -> io::Result<()> {
        self.append(Kind::Abort, &Shape::Abort(op), |out| leb::put(out, op.0))
            .map(drop)
    }

    /// A wake of `scope` with `handles`, after `poll` polls.
    pub fn wake(&mut self, scope: Scope, poll: u64, handles: &[u32]) -> io::Result<()> {
        self.append(Kind::Wake, &Shape::Wake(scope), |out| {
            put_scope(out, scope);
            leb::put(out, poll);
            leb::put(out, handles.len() as u64);
            for &h in handles {
                leb::put(out, u64::from(h));
            }
        })
        .map(drop)
    }

    /// The host cancels `scope`'s root, after `poll` polls.
    pub fn cancel(&mut self, scope: Scope, poll: u64) -> io::Result<()> {
        self.append(Kind::Cancel, &Shape::Cancel(scope), |out| {
            put_scope(out, scope);
            leb::put(out, poll);
        })
        .map(drop)
    }

    /// The first attempt of a step named `name`, with its `captures`: the
    /// step's op. Start its instance only once this returns.
    pub fn step_begin(&mut self, name: &str, captures: &[u8]) -> io::Result<Op> {
        let step = Op(self.state.next());
        let shape = Shape::StepBegin { step, attempt: 0 };
        self.append(Kind::StepBegin, &shape, |out| {
            leb::put(out, 0);
            put_bytes(out, name.as_bytes());
            put_bytes(out, captures);
        })
    }

    /// Attempt `attempt` of the unfinished step `step`, with its
    /// `captures`: one past its latest.
    pub fn step_retry(&mut self, step: Op, attempt: u32, captures: &[u8]) -> io::Result<()> {
        let shape = Shape::StepBegin { step, attempt };
        self.append(Kind::StepBegin, &shape, |out| {
            leb::put(out, u64::from(attempt));
            leb::put(out, step.0);
            put_bytes(out, captures);
        })
        .map(drop)
    }

    /// Attempt `attempt` of `step` ended with `outcome`.
    pub fn step_end(&mut self, step: Op, attempt: u32, outcome: &StepOutcome) -> io::Result<()> {
        self.append(Kind::StepEnd, &Shape::StepEnd { step, attempt }, |out| {
            leb::put(out, step.0);
            leb::put(out, u64::from(attempt));
            match outcome {
                StepOutcome::Returned(value) => {
                    out.push(0);
                    put_bytes(out, value);
                }
                StepOutcome::Panic(panic) => {
                    out.push(1);
                    put_panic(out, panic);
                }
            }
        })
        .map(drop)
    }

    /// The main instance ended: the run's last row.
    pub fn end(&mut self, end: &End) -> io::Result<()> {
        self.append(Kind::End, &Shape::End, |out| match end {
            End::Exit(status) => out.extend_from_slice(&[0, *status]),
            End::Panic(panic) => {
                out.push(1);
                put_panic(out, panic);
            }
        })
        .map(drop)
    }
}

#[cfg(test)]
#[path = "durable_tests.rs"]
mod tests;
