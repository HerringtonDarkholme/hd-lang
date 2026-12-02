use std::cell::{RefCell, RefMut};
use std::rc::Rc;

use super::case::{Recorded, TestCase};
use super::engine::PropertyEngine;
use crate::abi::{BatchResult, CaseOutcome, CaseRequest, EngineInput, EngineStep, PropertySpec};
use crate::testing::files::{Files, load_regression};

/// The format version of a property case's draw buffer, which its header
/// carries (`draw_format` in `lib/std/testing.hd`).
const DRAW_FORMAT: u32 = 1;

#[derive(Clone, Default)]
pub(crate) struct BodyState {
    /// The keys of the case's nodes, read from its draw buffer.
    pub(crate) draws: Vec<i64>,
    /// Its nodes as an exact replay reads them: each node's entry tag and
    /// value bits.
    pub(crate) nodes: Vec<i64>,
    /// The address of the case's draw buffer in the heap, once it names one.
    pub(crate) buffer: Option<u32>,
    /// Whether the buffer was read: at `show`, or after a trap.
    pub(crate) read: bool,
    /// Whether the heap could not be read, so the case has no nodes.
    pub(crate) unavailable: bool,
    /// The status in the buffer's header: 0 drawing, 1 discarded, 2 draw
    /// limit exceeded, 3 invalid replay.
    pub(crate) status: u32,
    pub(crate) shown: Option<String>,
    pub(crate) plan: Option<CaseRequest>,
    /// The snapshots an update run recorded in this body.
    pub(crate) snapshots: Vec<Recorded>,
}

/// A property's host side: what the engine planned last, and a case the
/// host runs ahead of it, a replay or a shrink attempt.
pub(crate) struct Property {
    planned: Option<Planned>,
    pending: Option<CaseRequest>,
}

/// One case, or a batch of generated cases and how many of them ran.
enum Planned {
    One(CaseRequest),
    Batch {
        first: CaseRequest,
        count: usize,
        at: usize,
    },
}

impl Property {
    /// Runs `request` next, ahead of the engine's plan.
    pub(crate) fn retry(&mut self, request: CaseRequest) {
        self.pending = Some(request);
    }

    /// Keeps the engine's answer when it names cases to run; else returns it.
    pub(crate) fn plan(&mut self, step: EngineStep) -> Option<EngineStep> {
        self.planned = match step {
            EngineStep::Run { request } => Some(Planned::One(request)),
            EngineStep::Batch { request, count } => Some(Planned::Batch {
                first: request,
                count,
                at: 0,
            }),
            other => return Some(other),
        };
        None
    }

    /// The case to run next: a batch's `at`th case has its seed and size
    /// `at` more than the first's.
    fn next(&mut self) -> Option<CaseRequest> {
        if let Some(request) = self.pending.take() {
            return Some(request);
        }
        match self.planned.as_ref()? {
            Planned::One(_) => match self.planned.take() {
                Some(Planned::One(request)) => Some(request),
                _ => None,
            },
            Planned::Batch { first, at, .. } => Some(CaseRequest {
                seed: first
                    .seed
                    .wrapping_add(i64::try_from(*at).unwrap_or(i64::MAX)),
                size: first
                    .size
                    .saturating_add(i32::try_from(*at).unwrap_or(i32::MAX)),
                ..first.clone()
            }),
        }
    }

    /// What the engine hears after a planned case: its outcome, a batch's
    /// end, or nothing while a batch goes on.
    pub(crate) fn after(&mut self, outcome: CaseOutcome) -> Option<EngineInput> {
        match self.planned.take() {
            Some(Planned::Batch { first, count, at }) => {
                let passed = outcome == CaseOutcome::Passed;
                if passed && at + 1 < count {
                    self.planned = Some(Planned::Batch {
                        first,
                        count,
                        at: at + 1,
                    });
                    return None;
                }
                Some(EngineInput::Batched {
                    result: BatchResult {
                        passed: at + usize::from(passed),
                        stopped: (!passed).then_some(outcome),
                    },
                })
            }
            _ => Some(EngineInput::Outcome { outcome }),
        }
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
    /// The notice of a regression file in another format, for the
    /// property's record.
    pub(crate) notice: Option<&'static str>,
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
            notice: None,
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
            let (saved, notice) =
                load_regression(state.case.regression.as_deref(), state.files.deadline)?;
            state.notice = notice;
            state.property = Some(Property {
                planned: None,
                pending: None,
            });
            let spec = PropertySpec {
                cases: usize::try_from(cases).unwrap_or(usize::MAX),
                shrink: usize::try_from(shrink).unwrap_or(usize::MAX),
                examples: usize::try_from(examples).unwrap_or(usize::MAX),
                seed: state.case.seed.unwrap_or(0),
                saved: saved.into_iter().next(),
                expect_panic: state.case.expect_panic.clone(),
            };
            let step = state.step(EngineInput::Start { spec })?;
            let property = state.property.as_mut().expect("property");
            match property.plan(step) {
                None => property.next(),
                Some(_) => None,
            }
        };
        state.ended = request.is_none();
        state.body.plan.clone_from(&request);
        Ok(request)
    }

    pub fn set_buffer(&self, address: u32) {
        self.lock().body.buffer = Some(address);
    }

    /// The case's draw buffer, if it names one not read yet.
    #[must_use]
    pub fn unread_buffer(&self) -> Option<u32> {
        let state = self.lock();
        state.body.buffer.filter(|_| !state.body.read)
    }

    /// Reads the case's draw buffer through `read(address, length)`, the
    /// heap's bytes there (`std-testing.runner.buffer`): its header, then
    /// its entries, each node's keys in order. A span is skipped; one a trap
    /// left open ends at the buffer's end. With no readable heap the case
    /// has no nodes, and its failure is not shrunk.
    pub fn read_buffer(&self, read: impl Fn(u32, u32) -> Option<Vec<u8>>) -> Result<(), String> {
        let Some(address) = self.unread_buffer() else {
            return Ok(());
        };
        let word = |bytes: &[u8], at: usize| -> u32 {
            u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
        };
        let header = read(address, 16);
        let entries = header.as_ref().and_then(|header| {
            let version = word(header, 0);
            (version == DRAW_FORMAT).then_some(())?;
            Some((word(header, 4), read(address + 16, word(header, 8))?))
        });
        let mut state = self.lock();
        state.body.read = true;
        if let Some(header) = &header
            && word(header, 0) != DRAW_FORMAT
        {
            return Err(format!(
                "the draw buffer has format {}, and this runner reads format {DRAW_FORMAT}",
                word(header, 0)
            ));
        }
        let Some((status, entries)) = entries else {
            state.body.unavailable = true;
            return Ok(());
        };
        state.body.status = status;
        let words: Vec<i64> = entries
            .chunks_exact(8)
            .map(|chunk| i64::from_le_bytes(chunk.try_into().expect("8 bytes")))
            .collect();
        let mut at = 0;
        while at < words.len() {
            let (keys, width) = match words[at] & 0xff {
                1 => (1, 3),
                2 => (2, 4),
                3 => (0, 2),
                4 => (0, 1),
                tag => return Err(format!("the draw buffer has an entry of kind {tag}")),
            };
            if keys > 0 && at + width <= words.len() {
                state
                    .body
                    .draws
                    .extend_from_slice(&words[at + 1..=at + keys]);
                state.body.nodes.extend([words[at], words[at + width - 1]]);
            }
            at += width;
        }
        Ok(())
    }
    pub fn show(&self, text: &str) {
        let mut state = self.lock();
        if state.body.shown.is_none() {
            state.body.shown = Some(text.into());
        }
    }
}
