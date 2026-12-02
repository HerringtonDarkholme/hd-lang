use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::case::{Recorded, TestCase};
use crate::abi::PropertyCase;
use crate::testing::files::{Files, load_regression};
use crate::testing::property::{Plan, Property};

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
    pub(crate) skipped: Option<String>,
    pub(crate) shown: Option<String>,
    pub(crate) plan: Option<Plan>,
    /// The snapshots an update run recorded in this body.
    pub(crate) snapshots: Vec<Recorded>,
}

pub(crate) struct Inner {
    case: TestCase,
    row: u32,
    pub(crate) rows: Option<u32>,
    pub(crate) property: Option<Property>,
    pub(crate) body: BodyState,
    timeout: Option<i64>,
    ended: bool,
    /// The notice of a regression file in another format, for the
    /// property's record.
    pub(crate) notice: Option<&'static str>,
    files: Files,
}

/// Shared by replacement stores, but exclusively run by one property
/// worker. A store owns a clone, not a second property controller.
#[derive(Clone)]
pub struct State(Arc<Mutex<Inner>>);

impl State {
    #[must_use]
    pub fn new(case: TestCase) -> Self {
        let files = Files::new(&case);
        Self(Arc::new(Mutex::new(Inner {
            case,
            row: 0,
            rows: None,
            property: None,
            body: BodyState::default(),
            timeout: None,
            ended: false,
            notice: None,
            files,
        })))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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

    pub fn start(
        &self,
        cases: u32,
        shrink: u32,
        examples: u32,
    ) -> Result<Option<PropertyCase>, String> {
        let mut state = self.lock();
        if state.property.is_none() {
            let (replays, notice) =
                load_regression(state.case.regression.as_deref(), state.files.deadline)?;
            state.notice = notice;
            state.property = Some(Property::new(
                cases,
                shrink,
                examples,
                state.case.seed.unwrap_or(0),
                replays,
            ));
        }
        let plan = state
            .property
            .as_mut()
            .expect("property initialized")
            .next()?;
        state.ended = plan.is_none();
        let case = plan.as_ref().map(Plan::case);
        state.body.plan = plan;
        Ok(case)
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
