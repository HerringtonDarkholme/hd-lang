//! What one run of a test's body tells and asks the program `hd`, which has
//! the state of every case (`selfhost/src/command/test_bodies.hd` says what
//! each message holds): its rows, its attempts and its files.

use std::cell::{RefCell, RefMut};
use std::rc::Rc;
use std::time::{Duration, Instant};

use hd_base::wire::{Reader, Writer};

use crate::abi::CaseRequest;

/// What a message of a worker is, its first byte. Those of a run of cases that
/// are of no worker are `hd_command`'s (`test_run.rs`).
const ENDED: u8 = 1;
const ASKED_CASE: u8 = 5;
const ASKED_SNAPSHOT: u8 = 6;
const ASKED_DIRECTORY: u8 = 7;

/// What an answer is.
const ANSWER: u8 = 0;
const FAILED: u8 = 1;

/// What a worker does next, its answer after a body that waits.
const OVER: u8 = 0;
const ROWS: u8 = 1;

/// The program `hd`, as one worker talks to it.
pub trait Talk {
    fn tell(&mut self, message: Vec<u8>);
    /// Waits for the answer to `message`.
    fn ask(&mut self, message: Vec<u8>) -> Result<Vec<u8>, String>;
}

/// A case as an instance runs it: by the numbers that it passes to the exports
/// `hd.test(test, ctx)` and `hd.test.init(init)`.
#[derive(Clone, Copy, Debug, Default)]
pub struct TestCase {
    /// The worker that runs it, and its place in the run.
    pub worker: u32,
    pub place: u32,
    pub test: u32,
    pub init: u32,
    /// Whether it is an `it_each` case, which alone has rows.
    pub table: bool,
    /// Whether a failing `snapshot` call is recorded, and the case goes on
    /// (`cli.test.snapshot.update`).
    pub records: bool,
}

/// What a body did, as its instance told it.
#[derive(Default)]
struct Body {
    row: u32,
    /// The case of a property that it runs, until it asks for it.
    plan: Option<CaseRequest>,
    /// How many rows its table has.
    rows: Option<u32>,
    /// Whether it asked for a property's case, and whether there was none.
    asked: bool,
    ended: bool,
    skipped: Option<String>,
    /// The address of its draw buffer in the heap, and the bytes there, header
    /// first, once they are read: at `show`, or after a trap.
    buffer: Option<usize>,
    read: bool,
    bytes: Option<Vec<u8>>,
    shown: Option<String>,
    /// The snapshots that it checked and recorded, and its directory.
    checks: u32,
    snapshots: Vec<String>,
    directory: Option<String>,
}

/// How a body ended, as its engine saw it.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub(crate) status: i64,
    pub(crate) trapped: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) panic: Option<(String, String)>,
    /// A trap's frames, innermost first: function index and module byte offset
    /// (`docs/compiler/wasm.md` §15.9).
    pub(crate) frames: Vec<(u32, u32)>,
}

/// What a worker runs next.
pub(crate) enum Next {
    Over,
    /// The rows from this one on, so many.
    Rows(u32, u32),
    Cases(Cases),
}

/// The cases of a property that run in turn until one does not pass, each with
/// a seed and a size one more than those before.
pub(crate) struct Cases {
    /// Whether the first may run in the instance before.
    pub(crate) reuse: bool,
    pub(crate) first: CaseRequest,
    pub(crate) count: u32,
}

/// One worker's case. Its stores own clones, on the worker's one thread.
#[derive(Clone)]
pub struct State(Rc<RefCell<Inner>>);

struct Inner {
    case: TestCase,
    talk: Box<dyn Talk>,
    body: Body,
    /// How long the case waited for answers, which its time limit does not count.
    waited: Duration,
}

impl Inner {
    fn message(&self, kind: u8) -> Writer {
        let mut w = Writer::default();
        w.u8(kind);
        w.u32(self.case.worker);
        w.u32(self.case.place);
        w
    }

    fn ask(&mut self, message: Writer) -> Result<Vec<u8>, String> {
        let asked = Instant::now();
        let mut said = self.talk.ask(message.bytes)?;
        self.waited += asked.elapsed();
        match said.first() {
            Some(&ANSWER) => Ok(said.split_off(1)),
            Some(&FAILED) => Err(String::from_utf8_lossy(&said[1..]).into_owned()),
            _ => Err(unreadable()),
        }
    }
}

impl State {
    #[must_use]
    pub fn new(case: TestCase, talk: Box<dyn Talk>) -> Self {
        Self(Rc::new(RefCell::new(Inner {
            case,
            talk,
            body: Body::default(),
            waited: Duration::ZERO,
        })))
    }

    fn lock(&self) -> RefMut<'_, Inner> {
        self.0.borrow_mut()
    }

    pub(crate) fn begin(&self, row: u32, plan: Option<CaseRequest>) {
        self.lock().body = Body {
            row,
            plan,
            ..Body::default()
        };
    }

    /// How long the case waited for answers since the last call.
    pub(crate) fn take_waited(&self) -> Duration {
        std::mem::take(&mut self.lock().waited)
    }

    /// Whether the body ended early: it has no case to run, or it skipped.
    pub(crate) fn ended(&self) -> bool {
        let state = self.lock();
        state.body.ended || state.body.skipped.is_some()
    }

    pub(crate) fn skipped(&self) -> bool {
        self.lock().body.skipped.is_some()
    }

    /// `TestRunner.row`.
    pub(crate) fn row(&self, count: u32) -> u32 {
        let mut state = self.lock();
        if state.case.table && state.body.rows.is_none() {
            state.body.rows = Some(count);
        }
        state.body.row
    }

    /// `TestRunner.skip`.
    pub(crate) fn skip(&self, reason: String) {
        self.lock().body.skipped = Some(reason);
    }

    /// `std.testing.snapshot`'s hook: whether the failing call `text` is
    /// recorded.
    pub(crate) fn record_snapshot(&self, text: String) -> bool {
        let mut state = self.lock();
        let records = state.case.records;
        if records {
            state.body.snapshots.push(text);
        }
        records
    }

    /// `TestRunner.snapshot_check`: what is wrong with `text`, or nothing.
    pub(crate) fn snapshot_check(&self, text: &str) -> Result<String, String> {
        let mut state = self.lock();
        state.body.checks += 1;
        let mut w = state.message(ASKED_SNAPSHOT);
        // A row's files have its number in their names.
        w.u8(state.body.rows.is_some().into());
        if state.body.rows.is_some() {
            w.u32(state.body.row);
        }
        w.u32(state.body.checks);
        w.str(text);
        said(&state.ask(w)?)
    }

    /// `TestRunner.temp_dir`, which the body's first call makes.
    pub(crate) fn temp_dir(&self) -> Result<String, String> {
        let mut state = self.lock();
        if state.body.directory.is_none() {
            let w = state.message(ASKED_DIRECTORY);
            let path = said(&state.ask(w)?)?;
            state.body.directory = Some(path);
        }
        Ok(state.body.directory.clone().unwrap_or_default())
    }

    /// `TestExecution.request`: the case that the body runs. The first body of a
    /// property asks for it with the property's own numbers; none when nothing is
    /// left to run.
    pub(crate) fn request(&self, numbers: [u32; 3]) -> Result<Option<CaseRequest>, String> {
        let mut state = self.lock();
        let first = !state.body.asked;
        state.body.asked = true;
        let mut plan = state.body.plan.take();
        if plan.is_none() && first {
            let mut w = state.message(ASKED_CASE);
            for number in numbers {
                w.u32(number);
            }
            let said = state.ask(w)?;
            let mut r = Reader::new(&said);
            plan = (r.u8() == 1).then(|| request(&mut r));
            read(&r)?;
        }
        state.body.ended = plan.is_none();
        Ok(plan)
    }

    /// `TestExecution.buffer`.
    pub(crate) fn set_buffer(&self, address: usize) {
        self.lock().body.buffer = Some(address);
    }

    /// `TestExecution.show`.
    pub(crate) fn show(&self, text: String) {
        self.lock().body.shown.get_or_insert(text);
    }

    /// Reads the body's draw buffer, if it named one that is not read yet,
    /// through `read(address, length)`, the heap's bytes there
    /// (`std-testing.runner.buffer`): its 16-byte header, whose third word is its
    /// entries' length, and those entries. With no readable heap it has none.
    pub(crate) fn read_buffer(&self, read: impl Fn(usize, usize) -> Option<Vec<u8>>) {
        let unread = |body: &Body| body.buffer.filter(|_| !body.read);
        let Some(address) = unread(&self.lock().body) else {
            return;
        };
        let bytes = read(address, 16).and_then(|header| {
            let length = u32::from_le_bytes(header[8..12].try_into().ok()?);
            read(address, usize::try_from(length).ok()?.checked_add(16)?)
        });
        let body = &mut self.lock().body;
        (body.read, body.bytes) = (true, bytes);
    }

    /// Whether the next case of a batch may run after a body that ended as `o`:
    /// no failure, no end, and no status in its draw buffer's header.
    pub(crate) fn passes(&self, o: &Outcome) -> bool {
        let state = self.lock();
        let status = state.body.bytes.as_ref().and_then(|b| b.get(4..8));
        !o.trapped
            && o.status == 0
            && !state.body.ended
            && state.body.skipped.is_none()
            && status.is_none_or(|status| status == [0; 4])
    }

    /// Whether the program says what comes after this body, the case's first.
    pub(crate) fn goes_on(&self) -> bool {
        let body = &self.lock().body;
        body.asked || body.rows.is_some_and(|rows| rows > 1)
    }

    /// Tells how the body ended, the last of `passed` more, and asks what is next
    /// if it `waits`.
    pub(crate) fn said(&self, o: &Outcome, passed: u32, waits: bool) -> Result<Next, String> {
        let mut state = self.lock();
        let mut w = state.message(ENDED);
        put_body(&mut w, &state.body, o, passed, waits);
        if !waits {
            state.talk.tell(w.bytes);
            return Ok(Next::Over);
        }
        let said = state.ask(w)?;
        let mut r = Reader::new(&said);
        let next = match r.u8() {
            OVER => Next::Over,
            ROWS => Next::Rows(r.u32(), r.u32()),
            _ => Next::Cases(Cases {
                reuse: r.u8() == 1,
                count: r.u32(),
                first: request(&mut r),
            }),
        };
        read(&r).map(|()| next)
    }
}

fn put_body(w: &mut Writer, body: &Body, o: &Outcome, passed: u32, waits: bool) {
    let maybe = |w: &mut Writer, bytes: Option<&[u8]>| {
        w.u8(bytes.is_some().into());
        if let Some(bytes) = bytes {
            w.blob(bytes);
        }
    };
    w.u8(waits.into());
    w.u32(passed);
    w.u8(body.asked.into());
    w.u8((body.ended || body.skipped.is_some()).into());
    maybe(w, body.bytes.as_deref());
    maybe(w, body.shown.as_deref().map(str::as_bytes));
    w.u8(body.rows.is_some().into());
    if let Some(rows) = body.rows {
        w.u32(body.row);
        w.u32(rows);
    }
    w.u64(o.status.cast_unsigned());
    w.u8(o.trapped.into());
    w.str(&o.stdout);
    w.str(&o.stderr);
    maybe(w, body.skipped.as_deref().map(str::as_bytes));
    w.u8(o.panic.is_some().into());
    if let Some((category, message)) = &o.panic {
        w.str(category);
        w.str(message);
    }
    w.len_of(&o.frames);
    for &(function, offset) in &o.frames {
        w.u32(function);
        w.u32(offset);
    }
    w.len_of(&body.snapshots);
    for text in &body.snapshots {
        w.str(text);
    }
}

fn request(r: &mut Reader<'_>) -> CaseRequest {
    let (example, at) = (r.u8() == 1, r.u32());
    CaseRequest {
        example: example.then_some(at as usize),
        seed: r.u64().cast_signed(),
        size: r.u32().cast_signed(),
        mode: r.u32().cast_signed(),
        replay: (0..r.count()).map(|_| r.u64().cast_signed()).collect(),
    }
}

/// The text that an answer is.
fn said(answer: &[u8]) -> Result<String, String> {
    let mut r = Reader::new(answer);
    let text = r.str().to_owned();
    read(&r).map(|()| text)
}

fn read(r: &Reader<'_>) -> Result<(), String> {
    (r.ok() && r.at_end()).then_some(()).ok_or_else(unreadable)
}

fn unreadable() -> String {
    "internal: the program `hd` gave a malformed answer".to_owned()
}
