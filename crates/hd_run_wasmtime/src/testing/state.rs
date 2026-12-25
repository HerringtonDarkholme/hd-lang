use std::cell::{RefCell, RefMut};
use std::rc::Rc;

use super::engine::PropertyEngine;
use crate::abi::{BatchResult, CaseRecord, CaseRequest, EngineInput, EngineStep, PropertySpec};
use crate::testing::files::{Files, read_regression};
use hd_run::case::{Recorded, TestCase};

#[derive(Clone, Default)]
pub(crate) struct BodyState {
    /// The address of the case's draw buffer in the heap, once it names one.
    pub(crate) buffer: Option<usize>,
    /// Whether the buffer was read: at `show`, or after a trap.
    pub(crate) read: bool,
    /// The buffer's bytes, header first, which the engine reads; `None`
    /// when the heap could not be read.
    pub(crate) bytes: Option<Vec<u8>>,
    pub(crate) skipped: Option<String>,
    pub(crate) shown: Option<String>,
    pub(crate) plan: Option<CaseRequest>,
    /// The snapshots an update run recorded in this body.
    pub(crate) snapshots: Vec<Recorded>,
}

/// A property's host side: a case the engine asked for, and a batch of
/// generated cases with how many of them ran.
pub(crate) struct Property {
    pending: Option<CaseRequest>,
    batch: Option<(CaseRequest, usize, usize)>,
}

impl Property {
    /// Runs `request` next.
    pub(crate) fn retry(&mut self, request: CaseRequest) {
        self.pending = Some(request);
    }

    /// Runs up to `count` generated cases from `first`.
    pub(crate) fn batch(&mut self, first: CaseRequest, count: usize) {
        self.batch = Some((first, count, 0));
    }

    /// The case to run next: a batch's `at`th case has its seed and size
    /// `at` more than the first's.
    fn next(&mut self) -> Option<CaseRequest> {
        if let Some(request) = self.pending.take() {
            return Some(request);
        }
        let (first, _, at) = self.batch.as_ref()?;
        Some(CaseRequest {
            seed: first
                .seed
                .wrapping_add(i64::try_from(*at).unwrap_or(i64::MAX)),
            size: first
                .size
                .saturating_add(i32::try_from(*at).unwrap_or(i32::MAX)),
            ..first.clone()
        })
    }

    /// What the engine hears after a run: the run, a batch's end, or
    /// nothing while a batch goes on.
    pub(crate) fn after(
        &mut self,
        passed: bool,
        record: impl FnOnce() -> CaseRecord,
    ) -> Option<EngineInput> {
        let Some((first, count, at)) = self.batch.take() else {
            return Some(EngineInput::Ran { record: record() });
        };
        if passed && at + 1 < count {
            self.batch = Some((first, count, at + 1));
            return None;
        }
        Some(EngineInput::Batched {
            result: BatchResult {
                passed: at + usize::from(passed),
                stopped: (!passed).then(record),
            },
        })
    }
}

pub(crate) struct Inner {
    case: TestCase,
    row: u32,
    pub(crate) rows: Option<u32>,
    pub(crate) property: Option<Property>,
    engine: Option<Rc<RefCell<PropertyEngine>>>,
    pub(crate) body: BodyState,
    timeout: Option<i64>,
    ended: bool,
    files: Files,
}

/// Shared by replacement stores, but exclusively run by one property
/// worker on one thread, as its stores are. A store owns a clone, not a
/// second property controller.
#[derive(Clone)]
pub struct State(Rc<RefCell<Inner>>);

impl Inner {
    /// One step of the property engine.
    pub(crate) fn step(&mut self, input: EngineInput) -> Result<EngineStep, String> {
        self.engine
            .as_ref()
            .ok_or("no property engine runs this test")?
            .borrow_mut()
            .step(input)
    }
}

impl State {
    #[must_use]
    pub fn new(case: TestCase) -> Self {
        Self::with_engine(case, None)
    }

    /// A case's state whose property cases `engine` plans.
    #[must_use]
    pub fn with_engine(case: TestCase, engine: Option<Rc<RefCell<PropertyEngine>>>) -> Self {
        let files = Files::new(&case);
        Self(Rc::new(RefCell::new(Inner {
            case,
            row: 0,
            rows: None,
            property: None,
            engine,
            body: BodyState::default(),
            timeout: None,
            ended: false,
            files,
        })))
    }

    pub(crate) fn lock(&self) -> RefMut<'_, Inner> {
        self.0.borrow_mut()
    }

    pub fn begin_body(&self, row: u32, ordinal: u64) {
        let mut state = self.lock();
        state.row = row;
        state.body = BodyState::default();
        state.timeout = None;
        state.ended = false;
        let row = state.rows.map(|_| row);
        state.files.begin(ordinal, row);
    }

    #[must_use]
    pub fn row(&self, count: u32) -> u32 {
        let mut state = self.lock();
        if state.rows.is_none() && state.property.is_none() && state.case.kind == "it_each" {
            state.rows = Some(count);
            let row = state.row;
            state.files.set_row(row);
        }
        state.row
    }

    pub fn skip(&self, reason: String) {
        let mut state = self.lock();
        state.body.skipped = Some(reason);
        state.ended = true;
    }
    #[must_use]
    pub fn skipped(&self) -> Option<String> {
        self.lock().body.skipped.clone()
    }

    pub fn report_timeout(&self, millis: i64) {
        self.lock().timeout = Some(millis);
    }
    #[must_use]
    pub fn current_row(&self) -> u32 {
        self.lock().row
    }

    #[must_use]
    pub fn ended(&self) -> bool {
        self.lock().ended
    }
    pub fn snapshot_check(&self, actual: &str) -> Result<String, String> {
        self.lock().files.snapshot_check(actual)
    }
    /// `std.testing.snapshot`'s hook (`cli.test.snapshot.update`): in an
    /// update run of an `it` case it records the failing call and answers
    /// true, so the case goes on; otherwise it answers false.
    #[must_use]
    pub fn record_snapshot(&self, text: String) -> bool {
        let mut state = self.lock();
        let on = state.case.kind == "it" && state.case.snapshot.as_ref().is_some_and(|s| s.update);
        if on {
            state.body.snapshots.push(Recorded { text });
        }
        on
    }
    pub(crate) fn set_io_deadline(&self, deadline: Option<std::time::Instant>) {
        self.lock().files.deadline = deadline;
    }
    pub fn temp_dir(&self) -> Result<String, String> {
        self.lock().files.temp_dir()
    }
    pub fn cleanup_body(&self) {
        self.lock().files.cleanup();
    }

    /// The case an execution instance runs (`TestExecution.request`): the
    /// host's own replay or shrink attempt, else the engine's answer. The
    /// first call starts the property in the engine with the caps the
    /// execution reports, its seed and its saved failure; `None` when the
    /// engine has nothing left to run.
    pub fn start(
        &self,
        cases: u32,
        shrink: u32,
        examples: u32,
    ) -> Result<Option<CaseRequest>, String> {
        let mut state = self.lock();
        let request = if let Some(property) = state.property.as_mut() {
            property.next()
        } else {
            let saved = read_regression(
                state
                    .case
                    .regression()
                    .as_ref()
                    .map(|(file, _)| file.as_path()),
                state.files.deadline,
            )?;
            state.property = Some(Property {
                pending: None,
                batch: None,
            });
            let spec = PropertySpec {
                cases: usize::try_from(cases).unwrap_or(usize::MAX),
                shrink: usize::try_from(shrink).unwrap_or(usize::MAX),
                examples: usize::try_from(examples).unwrap_or(usize::MAX),
                seed: state.case.seed.unwrap_or(0),
                saved,
                expect_panic: state.case.expect_panic.clone(),
                classes: state.case.frames.to_string(),
                strict: state.case.shrink_fresh,
            };
            let step = state.step(EngineInput::Start { spec })?;
            let property = state.property.as_mut().expect("property");
            match step {
                EngineStep::Run { run } => Some(run.request),
                EngineStep::Batch { request, count } => {
                    property.batch(request, count);
                    property.next()
                }
                EngineStep::Report { .. } => None,
            }
        };
        state.ended = request.is_none();
        state.body.plan.clone_from(&request);
        Ok(request)
    }

    pub fn set_buffer(&self, address: usize) {
        self.lock().body.buffer = Some(address);
    }

    /// The case's draw buffer, if it names one not read yet.
    #[must_use]
    pub fn unread_buffer(&self) -> Option<usize> {
        let state = self.lock();
        state.body.buffer.filter(|_| !state.body.read)
    }

    /// Reads the case's draw buffer through `read(address, length)`, the
    /// heap's bytes there (`std-testing.runner.buffer`): its 16-byte header,
    /// whose third word is its entries' length, and those entries. The
    /// engine reads them; with no readable heap the case has none.
    pub fn read_buffer(
        &self,
        read: impl Fn(usize, usize) -> Option<Vec<u8>>,
    ) -> Result<(), String> {
        let Some(address) = self.unread_buffer() else {
            return Ok(());
        };
        let bytes = read(address, 16).and_then(|header| {
            let length = u32::from_le_bytes(header[8..12].try_into().ok()?);
            read(address, usize::try_from(length).ok()?.checked_add(16)?)
        });
        let mut state = self.lock();
        state.body.read = true;
        state.body.bytes = bytes;
        Ok(())
    }
    pub fn show(&self, text: &str) {
        let mut state = self.lock();
        if state.body.shown.is_none() {
            state.body.shown = Some(text.into());
        }
    }
}
