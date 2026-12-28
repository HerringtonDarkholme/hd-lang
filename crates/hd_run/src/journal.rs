//! The execution journal and replay boundary of a REPL session
//! (`docs/compiler/live-execution.md` §4 and §5). Framing, CRC-32, decoding,
//! replay matching, divergence messages and archived-chunk joining live in
//! `selfhost/src/durable/session.hd` (jobs 19–30 of the `durable` stage).
//!
//! Here sit only the shared types, the single-method [`Stage`] bridge, a
//! buffered [`Recorder`] that appends raw events in memory with zero stage
//! hops per live host call and flushes once per input (or at the cap), and a
//! thin [`Replay`] cursor.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, leb};

/// A CLI REPL session's journal cap (§4.6): past it, recording stops.
pub const SESSION_CAP: usize = 64 << 20;

const JOB_START: u8 = 19;
const JOB_FLUSH: u8 = 20;
const JOB_JOIN: u8 = 21;
const JOB_LOAD_RECORD: u8 = 22;
const JOB_REPLAY_START: u8 = 23;
const JOB_REPLAY_CALL: u8 = 24;
const JOB_REPLAY_FINISH: u8 = 25;
const JOB_REPLAY_BLOCK: u8 = 26;
const JOB_REPLAY_ABORT: u8 = 27;
const JOB_REPLAY_WAKE: u8 = 28;
const JOB_REPLAY_END: u8 = 29;

/// A host import's scalar result, as the import returned it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Void,
    Int(i64),
    /// The IEEE 754 bits of an `f64`.
    F64(u64),
    /// Status and value: `(1, handle)` is pending on an operation, `(0,
    /// length)` ready with that many result bytes.
    Pair(i32, i32),
}

/// How an input ended, in its `End` row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It ended with this status: 0, or the program's own.
    Exit(u8),
    /// It panicked or trapped (status 3).
    Trapped,
    /// A stop interrupted it while Wasm ran (`cli.repl.stop`).
    Stopped,
    /// A stop cancelled it while it waited on the host (`cli.repl.cancel`).
    Cancelled,
    /// The engine could not run it to its end: an internal error.
    Failed,
}

/// A host call's served reply: its value and the result bytes it writes.
pub type Reply = (Value, Option<Vec<u8>>);

/// One input's header as a journal recorded it, for rebuild and restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputMeta {
    /// Its index inside the loaded record in [`Stage`].
    pub index: u32,
    pub number: u32,
    /// The hash of its source text.
    pub source: u128,
    /// The hash of its module.
    pub module: u128,
    /// How it ended; `None` when the journal ends inside it.
    pub end: Option<End>,
}

impl InputMeta {
    /// Whether `source` is the text this input ran, by its hash.
    #[must_use]
    pub fn ran(&self, source: &str) -> bool {
        hd_base::hash128(source.as_bytes()).0 == self.source
    }
}

/// Summary of a loaded session journal: its execution id and its inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSummary {
    pub execution: u128,
    pub inputs: Vec<InputMeta>,
}

/// Appends an integer parameter to a call's arguments: the uleb of its
/// two's complement bits.
pub fn put_int_arg(args: &mut Vec<u8>, v: i64) {
    leb::put(args, u64::from_le_bytes(v.to_le_bytes()));
}

/// Appends a float parameter to a call's arguments: its IEEE 754 bits.
pub fn put_float_arg(args: &mut Vec<u8>, bits: u64) {
    args.extend_from_slice(&bits.to_le_bytes());
}

/// A 64-bit digest of a request's argument bytes (§4.2).
#[must_use]
pub fn request_digest(args: &[u8]) -> u64 {
    let mut h = hd_base::StableHasher::new("req");
    h.bytes(args);
    u64::try_from(h.finish().0 & u128::from(u64::MAX)).expect("low half")
}

/// One instance of the `durable` stage answering session jobs (`jobs.hd`).
pub trait Stage: Send {
    fn ask(&mut self, job: Vec<u8>) -> Result<Vec<u8>, String>;
}

pub type SharedStage = Arc<Mutex<dyn Stage>>;

fn lock<'a>(stage: &'a Mutex<dyn Stage + 'static>) -> MutexGuard<'a, dyn Stage + 'static> {
    stage.lock().unwrap_or_else(PoisonError::into_inner)
}

fn job(kind: u8) -> Writer {
    Writer { bytes: vec![kind] }
}

fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

fn told<T>(
    stage: &SharedStage,
    job: Writer,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> Result<T, String> {
    let bytes = lock(stage).ask(job.bytes)?;
    let mut r = Reader::new(&bytes);
    let out = read(&mut r);
    (r.ok() && r.at_end())
        .then_some(out)
        .ok_or_else(|| "the `durable` stage: its session answer does not read".to_owned())
}

fn put_value(w: &mut Writer, value: Value) {
    match value {
        Value::Void => w.u8(0),
        Value::Int(v) => {
            w.u8(1);
            w.u64(v.cast_unsigned());
        }
        Value::F64(bits) => {
            w.u8(2);
            w.u64(bits);
        }
        Value::Pair(status, v) => {
            w.u8(3);
            w.u32(status.cast_unsigned());
            w.u32(v.cast_unsigned());
        }
    }
}

fn read_value(r: &mut Reader<'_>) -> Value {
    match r.u8() {
        0 => Value::Void,
        1 => Value::Int(r.u64().cast_signed()),
        2 => Value::F64(r.u64()),
        _ => Value::Pair(r.u32().cast_signed(), r.u32().cast_signed()),
    }
}

fn put_reply(w: &mut Writer, value: Value, result: Option<&[u8]>) {
    put_value(w, value);
    w.u8(u8::from(result.is_some()));
    if let Some(bytes) = result {
        w.blob(bytes);
    }
}

fn read_reply(r: &mut Reader<'_>) -> Reply {
    let value = read_value(r);
    let result = flag(r).then(|| r.blob().to_vec());
    (value, result)
}

fn put_end(w: &mut Writer, end: End) {
    match end {
        End::Exit(status) => {
            w.u8(0);
            w.u8(status);
        }
        End::Trapped => w.u8(1),
        End::Stopped => w.u8(2),
        End::Cancelled => w.u8(3),
        End::Failed => w.u8(4),
    }
}

fn read_end(r: &mut Reader<'_>) -> End {
    match r.u8() {
        0 => End::Exit(r.u8()),
        1 => End::Trapped,
        2 => End::Stopped,
        3 => End::Cancelled,
        _ => End::Failed,
    }
}

fn put_handles(w: &mut Writer, handles: &[u32]) {
    w.len_of(handles);
    for &h in handles {
        w.u32(h);
    }
}

fn read_handles(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

/// Reindexes archived journal chunks into one continuous journal through `stage`.
pub fn join_chunks(stage: &SharedStage, chunks: &[&[u8]]) -> Result<Vec<u8>, String> {
    let mut w = job(JOB_JOIN);
    w.len_of(chunks);
    for chunk in chunks {
        w.blob(chunk);
    }
    told(stage, w, |r| {
        if flag(r) {
            Ok(r.rest().to_vec())
        } else {
            Err(r.str().to_owned())
        }
    })?
}

/// Loads `bytes` into `stage` for replay and returns its execution id and input summaries.
pub fn load_record(stage: &SharedStage, bytes: &[u8]) -> Result<RecordSummary, String> {
    let mut w = job(JOB_LOAD_RECORD);
    w.bytes.extend_from_slice(bytes);
    told(stage, w, |r| {
        if !flag(r) {
            return Err(r.str().to_owned());
        }
        let execution = r.hash().0;
        let count = r.count();
        let mut inputs = Vec::with_capacity(count);
        for index in 0..count {
            inputs.push(InputMeta {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                number: r.u32(),
                source: r.hash().0,
                module: r.hash().0,
                end: flag(r).then(|| read_end(r)),
            });
        }
        Ok(RecordSummary { execution, inputs })
    })?
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    On,
    Off { told: bool },
}

/// Buffers one REPL session's live host events in memory with zero stage hops
/// per host call, flushing to [`Stage`] once per input end (or at `cap`).
pub struct Recorder {
    stage: SharedStage,
    bytes: Vec<u8>,
    pending: Writer,
    cap: usize,
    sites: Vec<bool>,
    polls: u64,
    state: State,
}

impl Recorder {
    /// A journal of at most `cap` bytes starting with its `Header` row.
    pub fn new(stage: SharedStage, cap: usize, execution: u128) -> Result<Recorder, String> {
        let mut w = job(JOB_START);
        w.u64(cap as u64);
        w.hash(Hash128(execution));
        let header = told(&stage, w, |r| flag(r).then(|| r.rest().to_vec()))?;
        let (bytes, mode) = match header {
            Some(bytes) => (bytes, State::On),
            None => (Vec::new(), State::Off { told: false }),
        };
        Ok(Recorder {
            stage,
            bytes,
            pending: Writer::default(),
            cap,
            sites: Vec::new(),
            polls: 0,
            state: mode,
        })
    }

    #[must_use]
    pub fn journal(&self) -> Option<&[u8]> {
        (self.state == State::On).then_some(&self.bytes)
    }

    #[must_use]
    pub fn cap(&self) -> usize {
        self.cap
    }

    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
    }

    pub fn take_notice(&mut self) -> bool {
        if self.state == (State::Off { told: false }) {
            self.state = State::Off { told: true };
            true
        } else {
            false
        }
    }

    fn stop(&mut self) {
        self.state = State::Off { told: false };
        self.bytes = Vec::new();
        self.pending.bytes = Vec::new();
        self.sites = Vec::new();
    }

    /// Flushes any buffered events through the hd stage.
    pub fn flush(&mut self) -> Result<(), String> {
        if self.state != State::On || self.pending.bytes.is_empty() {
            return Ok(());
        }
        let mut w = job(JOB_FLUSH);
        w.u64(self.cap as u64);
        w.bytes.extend_from_slice(&self.pending.bytes);
        self.pending.bytes.clear();
        match told(&self.stage, w, |r| flag(r).then(|| r.rest().to_vec()))? {
            Some(framed) => self.bytes.extend_from_slice(&framed),
            None => self.stop(),
        }
        Ok(())
    }

    /// Keeps pending memory bounded by `cap` even inside a single long input.
    fn bound(&mut self) {
        if self.bytes.len().saturating_add(self.pending.bytes.len()) > self.cap
            && self.flush().is_err()
        {
            self.stop();
        }
    }

    pub fn input(&mut self, number: u32, source: &[u8], module: Hash128) {
        self.polls = 0;
        if self.state != State::On {
            return;
        }
        self.pending.u8(1);
        self.pending.u32(number);
        self.pending.hash(hd_base::hash128(source));
        self.pending.hash(module);
        self.bound();
    }

    pub fn call(
        &mut self,
        site: usize,
        module: &str,
        name: &str,
        request: &[u8],
        value: Value,
        result: Option<&[u8]>,
    ) {
        if self.state != State::On {
            return;
        }
        if self.sites.len() <= site {
            self.sites.resize(site + 1, false);
        }
        self.pending.u8(2);
        self.pending.u32(u32::try_from(site).unwrap_or(u32::MAX));
        if self.sites[site] {
            self.pending.u8(0);
        } else {
            self.sites[site] = true;
            self.pending.u8(1);
            self.pending.str(module);
            self.pending.str(name);
        }
        if request.len() <= 8 {
            self.pending.u8(0);
            self.pending.blob(request);
        } else {
            self.pending.u8(1);
            self.pending.u64(request.len() as u64);
            self.pending.u64(request_digest(request));
        }
        put_reply(&mut self.pending, value, result);
        self.bound();
    }

    pub fn finish(&mut self, handle: u32, value: Value, result: Option<&[u8]>) {
        if self.state != State::On {
            return;
        }
        self.pending.u8(3);
        self.pending.u32(handle);
        put_reply(&mut self.pending, value, result);
        self.bound();
    }

    pub fn block(&mut self, handles: &[u32]) {
        if self.state != State::On {
            return;
        }
        self.pending.u8(4);
        put_handles(&mut self.pending, handles);
        self.bound();
    }

    pub fn abort(&mut self, handle: u32) {
        if self.state != State::On {
            return;
        }
        self.pending.u8(5);
        self.pending.u32(handle);
        self.bound();
    }

    pub fn poll(&mut self) {
        self.polls += 1;
    }

    pub fn wake(&mut self, handles: &[u32]) {
        if self.state != State::On {
            return;
        }
        self.pending.u8(6);
        self.pending.u64(self.polls);
        put_handles(&mut self.pending, handles);
        self.bound();
    }

    pub fn cancel(&mut self) {
        if self.state != State::On {
            return;
        }
        self.pending.u8(7);
        self.pending.u64(self.polls);
        self.bound();
    }

    pub fn end(&mut self, end: End) -> Result<(), String> {
        if self.state != State::On {
            return Ok(());
        }
        self.pending.u8(8);
        put_end(&mut self.pending, end);
        self.flush()
    }
}

/// Thin replay cursor over a recorded input held in [`Stage`].
/// `poll`, `wake_next`, and `diverged` are O(1) local checks with zero stage hops.
pub struct Replay {
    stage: SharedStage,
    polls: u64,
    wake_next: bool,
    diverged: Option<String>,
}

impl Replay {
    pub fn new(stage: SharedStage, input_index: u32) -> Result<Replay, String> {
        let mut w = job(JOB_REPLAY_START);
        w.u32(input_index);
        let wake_next = told(&stage, w, flag)?;
        Ok(Replay {
            stage,
            polls: 0,
            wake_next,
            diverged: None,
        })
    }

    #[must_use]
    pub fn diverged(&self) -> Option<&str> {
        self.diverged.as_deref()
    }

    pub fn poll(&mut self) {
        self.polls += 1;
    }

    #[must_use]
    pub fn wake_next(&self) -> bool {
        self.wake_next
    }

    fn step<T>(&mut self, w: Writer, read: impl FnOnce(&mut Reader<'_>) -> T) -> Result<T, String> {
        let reply = told(&self.stage, w, |r| {
            let wake_next = flag(r);
            let out = if flag(r) {
                Ok(read(r))
            } else {
                Err(r.str().to_owned())
            };
            (wake_next, out)
        });
        let (wake_next, result) = match reply {
            Ok(pair) => pair,
            Err(why) => return Err(self.diverged.get_or_insert(why).clone()),
        };
        self.wake_next = wake_next;
        result.map_err(|why| self.diverged.get_or_insert(why).clone())
    }

    pub fn call(&mut self, module: &str, name: &str, args: &[u8]) -> Result<Reply, String> {
        let mut w = job(JOB_REPLAY_CALL);
        w.str(module);
        w.str(name);
        w.bytes.extend_from_slice(args);
        self.step(w, read_reply)
    }

    pub fn finish(&mut self, handle: u32) -> Result<Reply, String> {
        let mut w = job(JOB_REPLAY_FINISH);
        w.u32(handle);
        self.step(w, read_reply)
    }

    pub fn block(&mut self) -> Result<Option<Vec<u32>>, String> {
        self.step(job(JOB_REPLAY_BLOCK), |r| flag(r).then(|| read_handles(r)))
    }

    pub fn abort(&mut self, handle: u32) -> Result<(), String> {
        let mut w = job(JOB_REPLAY_ABORT);
        w.u32(handle);
        self.step(w, |_| ())
    }

    pub fn wake(&mut self) -> Result<Vec<u32>, String> {
        let mut w = job(JOB_REPLAY_WAKE);
        w.u64(self.polls);
        self.step(w, read_handles)
    }

    pub fn end(&mut self, end: End) -> Result<(), String> {
        if let Some(why) = &self.diverged {
            return Err(why.clone());
        }
        let mut w = job(JOB_REPLAY_END);
        put_end(&mut w, end);
        match told(&self.stage, w, |r| {
            if flag(r) {
                Ok(())
            } else {
                Err(r.str().to_owned())
            }
        }) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(why)) | Err(why) => Err(self.diverged.get_or_insert(why).clone()),
        }
    }
}
