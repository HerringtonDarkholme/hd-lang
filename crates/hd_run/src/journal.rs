//! The execution journal and replay boundary of a REPL session
//! (`docs/compiler/live-execution.md` §4 and §5). Framing, CRC-32, decoding,
//! replay matching, divergence messages and archived-chunk joining live in
//! `selfhost/src/durable/session.hd` (jobs 19–30 of the `durable` stage).
//!
//! Here sit only the shared wire tags, a buffered [`Recorder`] that appends raw
//! events in memory with zero stage hops per live host call and flushes once
//! per input (or at the cap), and a thin [`Replay`] cursor over
//! [`crate::durable::Stage`].

use std::sync::{Arc, Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, leb};

use crate::durable::{NoHost, Stage, op};

/// A CLI REPL session's journal cap (§4.6): past it, recording stops.
pub const SESSION_CAP: usize = 64 << 20;

/// One instance of the `durable` stage answering session jobs (`jobs.hd`).
pub type SharedStage = Arc<Mutex<dyn Stage>>;

/// Named wire tags shared with `selfhost/src/durable/session.hd`.
pub mod tag {
    pub const VAL_VOID: u8 = 0;
    pub const VAL_INT: u8 = 1;
    pub const VAL_F64: u8 = 2;
    pub const VAL_PAIR: u8 = 3;
    pub const END_EXIT: u8 = 0;
    pub const END_TRAPPED: u8 = 1;
    pub const END_STOPPED: u8 = 2;
    pub const END_CANCELLED: u8 = 3;
    pub const END_FAILED: u8 = 4;
    pub const EV_INPUT: u8 = 1;
    pub const EV_CALL: u8 = 2;
    pub const EV_FINISH: u8 = 3;
    pub const EV_BLOCK: u8 = 4;
    pub const EV_ABORT: u8 = 5;
    pub const EV_WAKE: u8 = 6;
    pub const EV_CANCEL: u8 = 7;
    pub const EV_END: u8 = 8;
}

/// How an input ended, in its `End` row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Exit(u8),
    Trapped,
    Stopped,
    Cancelled,
    Failed,
}

impl End {
    pub fn put(self, w: &mut Writer) {
        match self {
            Self::Exit(status) => {
                w.u8(tag::END_EXIT);
                w.u8(status);
            }
            Self::Trapped => w.u8(tag::END_TRAPPED),
            Self::Stopped => w.u8(tag::END_STOPPED),
            Self::Cancelled => w.u8(tag::END_CANCELLED),
            Self::Failed => w.u8(tag::END_FAILED),
        }
    }

    /// # Errors
    /// The reply carried an unknown end tag.
    pub fn read(r: &mut Reader<'_>) -> Result<Self, String> {
        match r.u8() {
            tag::END_EXIT => Ok(Self::Exit(r.u8())),
            tag::END_TRAPPED => Ok(Self::Trapped),
            tag::END_STOPPED => Ok(Self::Stopped),
            tag::END_CANCELLED => Ok(Self::Cancelled),
            tag::END_FAILED => Ok(Self::Failed),
            other => Err(format!("the `durable` stage: unknown end tag {other}")),
        }
    }
}

/// One input's header as a journal recorded it, for rebuild and restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputMeta {
    pub index: u32,
    pub number: u32,
    pub source: u128,
    pub module: u128,
    pub end: Option<End>,
}

impl InputMeta {
    #[must_use]
    pub fn ran(&self, source: &str) -> bool {
        hd_base::hash128(source.as_bytes()).0 == self.source
    }
}

pub fn put_int_arg(args: &mut Vec<u8>, v: i64) {
    leb::put(args, u64::from_le_bytes(v.to_le_bytes()));
}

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

pub fn read_handles(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

fn put_handles(w: &mut Writer, handles: &[u32]) {
    w.len_of(handles);
    for &h in handles {
        w.u32(h);
    }
}

fn told<T>(
    stage: &SharedStage,
    op: u8,
    fill: impl FnOnce(&mut Writer),
    read: impl FnOnce(&mut Reader<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let mut w = Writer { bytes: vec![op] };
    fill(&mut w);
    let bytes = stage
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .ask(w.bytes, &mut NoHost)
        .map_err(|e| e.to_string())?;
    let mut r = Reader::new(&bytes);
    let out = read(&mut r)?;
    (r.ok() && r.at_end())
        .then_some(out)
        .ok_or_else(|| "the `durable` stage: its session answer does not read".to_owned())
}

/// Reindexes archived journal chunks into one continuous journal through `stage`.
///
/// # Errors
/// The stage failed or rejected the chunks.
pub fn join_chunks(stage: &SharedStage, chunks: &[&[u8]]) -> Result<Vec<u8>, String> {
    told(
        stage,
        op::SESSION_JOIN,
        |w| {
            w.len_of(chunks);
            for chunk in chunks {
                w.blob(chunk);
            }
        },
        |r| {
            if r.u8() == 1 {
                Ok(r.rest().to_vec())
            } else {
                Err(r.str().to_owned())
            }
        },
    )
}

/// Loads `bytes` into `stage` for replay and returns `(execution, inputs)`.
///
/// # Errors
/// The stage failed or rejected the journal bytes.
pub fn load_record(stage: &SharedStage, bytes: &[u8]) -> Result<(u128, Vec<InputMeta>), String> {
    told(
        stage,
        op::SESSION_LOAD,
        |w| w.bytes.extend_from_slice(bytes),
        |r| {
            if r.u8() != 1 {
                return Err(r.str().to_owned());
            }
            let (execution, count) = (r.hash().0, r.count());
            let mut inputs = Vec::with_capacity(count);
            for index in 0..count {
                inputs.push(InputMeta {
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                    number: r.u32(),
                    source: r.hash().0,
                    module: r.hash().0,
                    end: (r.u8() == 1).then(|| End::read(r)).transpose()?,
                });
            }
            Ok((execution, inputs))
        },
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    On,
    Off { told: bool },
    Failed(String),
}

/// Buffers one REPL session's live host events in memory with zero stage hops
/// per host call, flushing to [`Stage`] once per input end (or at `cap`).
pub struct Recorder {
    stage: SharedStage,
    pub execution: u128,
    pub cap: usize,
    started: bool,
    bytes: Vec<u8>,
    pending: Writer,
    sites: Vec<bool>,
    polls: u64,
    mode: State,
}

impl Recorder {
    #[must_use]
    pub fn new(stage: SharedStage, cap: usize, execution: u128) -> Self {
        Self {
            stage,
            execution,
            cap,
            started: false,
            bytes: Vec::new(),
            pending: Writer::default(),
            sites: Vec::new(),
            polls: 0,
            mode: State::On,
        }
    }

    #[must_use]
    pub fn journal(&self) -> Option<&[u8]> {
        (self.mode == State::On).then_some(&self.bytes)
    }

    pub fn take_notice(&mut self) -> bool {
        if self.mode == (State::Off { told: false }) {
            self.mode = State::Off { told: true };
            true
        } else {
            false
        }
    }

    fn send(&mut self, op: u8, fill: impl FnOnce(&mut Writer)) -> Result<bool, String> {
        let mut clear = |mode| {
            self.mode = mode;
            self.bytes = Vec::new();
            self.pending.bytes = Vec::new();
            self.sites = Vec::new();
        };
        match told(&self.stage, op, fill, |r| {
            Ok((r.u8() == 1).then(|| r.rest().to_vec()))
        }) {
            Ok(Some(framed)) => {
                self.bytes.extend_from_slice(&framed);
                Ok(true)
            }
            Ok(None) => {
                clear(State::Off { told: false });
                Ok(false)
            }
            Err(why) => {
                clear(State::Failed(why.clone()));
                Err(why)
            }
        }
    }

    /// # Errors
    /// The stage failed while framing the buffered batch.
    pub fn flush(&mut self) -> Result<(), String> {
        match &self.mode {
            State::On => {}
            State::Off { .. } => return Ok(()),
            State::Failed(why) => return Err(why.clone()),
        }
        let cap = self.cap as u64;
        if !self.started {
            let execution = Hash128(self.execution);
            self.started = true;
            if !self.send(op::SESSION_START, |w| {
                w.u64(cap);
                w.hash(execution);
            })? {
                return Ok(());
            }
        }
        if !self.pending.bytes.is_empty() {
            let batch = std::mem::take(&mut self.pending.bytes);
            self.send(op::SESSION_FLUSH, |w| {
                w.u64(cap);
                w.bytes.extend_from_slice(&batch);
            })?;
        }
        Ok(())
    }

    fn emit(&mut self, event: u8, write: impl FnOnce(&mut Writer)) {
        if self.mode != State::On {
            return;
        }
        self.pending.u8(event);
        write(&mut self.pending);
        if self.bytes.len().saturating_add(self.pending.bytes.len()) > self.cap {
            let _ = self.flush();
        }
    }

    pub fn input(&mut self, number: u32, source: &[u8], module: Hash128) {
        self.polls = 0;
        self.emit(tag::EV_INPUT, |w| {
            w.u32(number);
            w.hash(hd_base::hash128(source));
            w.hash(module);
        });
    }

    pub fn call(
        &mut self,
        site: usize,
        module: &str,
        name: &str,
        request: &[u8],
        write_reply: impl FnOnce(&mut Writer),
    ) {
        if self.mode != State::On {
            return;
        }
        if self.sites.len() <= site {
            self.sites.resize(site + 1, false);
        }
        let seen = std::mem::replace(&mut self.sites[site], true);
        self.emit(tag::EV_CALL, |w| {
            w.u32(u32::try_from(site).unwrap_or(u32::MAX));
            w.u8(u8::from(!seen));
            if !seen {
                w.str(module);
                w.str(name);
            }
            if request.len() <= 8 {
                w.u8(0);
                w.blob(request);
            } else {
                w.u8(1);
                w.u64(request.len() as u64);
                w.u64(request_digest(request));
            }
            write_reply(w);
        });
    }

    pub fn finish(&mut self, handle: u32, write_reply: impl FnOnce(&mut Writer)) {
        self.emit(tag::EV_FINISH, |w| {
            w.u32(handle);
            write_reply(w);
        });
    }

    pub fn block(&mut self, handles: &[u32]) {
        self.emit(tag::EV_BLOCK, |w| put_handles(w, handles));
    }

    pub fn abort(&mut self, handle: u32) {
        self.emit(tag::EV_ABORT, |w| w.u32(handle));
    }

    pub fn poll(&mut self) {
        self.polls += 1;
    }

    pub fn wake(&mut self, handles: &[u32]) {
        let polls = self.polls;
        self.emit(tag::EV_WAKE, |w| {
            w.u64(polls);
            put_handles(w, handles);
        });
    }

    pub fn cancel(&mut self) {
        let polls = self.polls;
        self.emit(tag::EV_CANCEL, |w| w.u64(polls));
    }

    /// # Errors
    /// A stage failure occurred while flushing this input.
    pub fn end(&mut self, end: End) -> Result<(), String> {
        match &self.mode {
            State::On => {
                self.pending.u8(tag::EV_END);
                end.put(&mut self.pending);
                self.flush()
            }
            State::Off { .. } => Ok(()),
            State::Failed(why) => Err(why.clone()),
        }
    }
}

/// Thin replay cursor over a recorded input held in [`Stage`].
/// `poll` and `wake_next` are O(1) local checks with zero stage hops.
pub struct Replay {
    stage: SharedStage,
    polls: u64,
    wake_next: bool,
    diverged: Option<String>,
}

impl Replay {
    /// # Errors
    /// The stage failed to position the replay cursor.
    pub fn new(stage: SharedStage, input_index: u32) -> Result<Self, String> {
        let wake_next = told(
            &stage,
            op::SESSION_REPLAY_START,
            |w| w.u32(input_index),
            |r| Ok(r.u8() == 1),
        )?;
        Ok(Self {
            stage,
            polls: 0,
            wake_next,
            diverged: None,
        })
    }

    pub fn poll(&mut self) {
        self.polls += 1;
    }

    #[must_use]
    pub fn wake_next(&self) -> bool {
        self.wake_next
    }

    /// # Errors
    /// The replay diverged or the stage failed.
    pub fn step<T>(
        &mut self,
        op: u8,
        fill: impl FnOnce(&mut Writer),
        read: impl FnOnce(&mut Reader<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let reply = told(&self.stage, op, fill, |r| {
            let wake_next = r.u8() == 1;
            let out = if r.u8() == 1 {
                Ok(read(r)?)
            } else {
                Err(r.str().to_owned())
            };
            Ok((wake_next, out))
        });
        let (wake_next, result) = match reply {
            Ok(pair) => pair,
            Err(why) => return Err(self.diverged.get_or_insert(why).clone()),
        };
        self.wake_next = wake_next;
        result.map_err(|why| self.diverged.get_or_insert(why).clone())
    }

    /// # Errors
    /// The replay diverged or the stage failed.
    pub fn wake(&mut self) -> Result<Vec<u32>, String> {
        let polls = self.polls;
        self.step(
            op::SESSION_REPLAY_WAKE,
            |w| w.u64(polls),
            |r| Ok(read_handles(r)),
        )
    }

    /// # Errors
    /// The replay diverged or the stage failed.
    pub fn end(&mut self, end: End) -> Result<(), String> {
        if let Some(why) = &self.diverged {
            return Err(why.clone());
        }
        told(
            &self.stage,
            op::SESSION_REPLAY_END,
            |w| end.put(w),
            |r| {
                if r.u8() == 1 {
                    Ok(())
                } else {
                    Err(r.str().to_owned())
                }
            },
        )
        .map_err(|why| self.diverged.get_or_insert(why).clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::durable::Probe;

    struct FakeStage {
        flushes: usize,
        fail: Option<&'static str>,
        committed: usize,
    }

    impl Stage for FakeStage {
        fn ask(&mut self, job: Vec<u8>, _: &mut dyn Probe) -> std::io::Result<Vec<u8>> {
            if let Some(why) = self.fail {
                return Err(std::io::Error::other(why));
            }
            let mut r = Reader::new(&job);
            match r.u8() {
                op::SESSION_START => {
                    let cap = usize::try_from(r.u64()).unwrap_or(usize::MAX);
                    if 25 > cap {
                        return Ok(vec![0]);
                    }
                    self.committed = 25;
                    let mut out = vec![1];
                    out.extend([0u8; 25]);
                    Ok(out)
                }
                op::SESSION_FLUSH => {
                    self.flushes += 1;
                    let cap = usize::try_from(r.u64()).unwrap_or(usize::MAX);
                    let batch = r.rest();
                    if self.committed + batch.len() > cap {
                        return Ok(vec![0]);
                    }
                    self.committed += batch.len();
                    let mut out = vec![1];
                    out.extend_from_slice(batch);
                    Ok(out)
                }
                other => Err(std::io::Error::other(format!("unexpected job {other}"))),
            }
        }
    }

    fn int_reply(w: &mut Writer) {
        w.u8(tag::VAL_INT);
        w.u64(1);
        w.u8(0);
    }

    #[test]
    fn past_the_cap_recording_stops_with_one_notice() {
        let fake = Arc::new(Mutex::new(FakeStage {
            flushes: 0,
            fail: None,
            committed: 0,
        }));
        let mut r = Recorder::new(fake.clone(), 80, 0);
        assert!(!r.take_notice());
        for _ in 0..10 {
            r.call(0, "hd:Clock", "now", &[], int_reply);
        }
        assert!(fake.lock().unwrap().flushes >= 1);
        assert_eq!(r.journal(), None);
        assert!(r.take_notice());
        assert!(!r.take_notice());
        assert_eq!(r.end(End::Exit(0)), Ok(()));
        assert_eq!(r.journal(), None);
        assert!(!r.take_notice());
    }

    #[test]
    fn stage_failure_returns_error_from_end_without_cap_notice() {
        let stage: SharedStage = Arc::new(Mutex::new(FakeStage {
            flushes: 0,
            fail: Some("stage crashed"),
            committed: 0,
        }));
        let mut r = Recorder::new(stage, 40, 0);
        for _ in 0..5 {
            r.call(0, "hd:Clock", "now", &[], int_reply);
        }
        assert_eq!(r.journal(), None);
        assert!(!r.take_notice());
        assert_eq!(r.end(End::Exit(0)), Err("stage crashed".into()));
        assert!(!r.take_notice());
    }

    #[test]
    fn unknown_end_tag_is_rejected() {
        let mut r = Reader::new(&[99]);
        assert!(End::read(&mut r).is_err());
    }

    #[test]
    fn wire_tags_match_selfhost_session_hd() {
        let mut hd_consts = std::collections::BTreeMap::new();
        for line in include_str!("../../../selfhost/src/durable/session.hd").lines() {
            let trimmed = line.trim();
            let rest = trimmed
                .strip_prefix("pub let ")
                .or_else(|| trimmed.strip_prefix("let "));
            if let Some(rest) = rest
                && let Some((name, val)) = rest.split_once(": u8 = ")
                && (name.starts_with("VAL_") || name.starts_with("END_") || name.starts_with("EV_"))
            {
                let value: u8 = val.trim().parse().expect("u8 constant");
                assert!(
                    hd_consts.insert(name.to_owned(), value).is_none(),
                    "duplicate hd constant {name}"
                );
            }
        }
        let rust_consts: &[(&str, u8)] = &[
            ("VAL_VOID", tag::VAL_VOID),
            ("VAL_INT", tag::VAL_INT),
            ("VAL_F64", tag::VAL_F64),
            ("VAL_PAIR", tag::VAL_PAIR),
            ("END_EXIT", tag::END_EXIT),
            ("END_TRAPPED", tag::END_TRAPPED),
            ("END_STOPPED", tag::END_STOPPED),
            ("END_CANCELLED", tag::END_CANCELLED),
            ("END_FAILED", tag::END_FAILED),
            ("EV_INPUT", tag::EV_INPUT),
            ("EV_CALL", tag::EV_CALL),
            ("EV_FINISH", tag::EV_FINISH),
            ("EV_BLOCK", tag::EV_BLOCK),
            ("EV_ABORT", tag::EV_ABORT),
            ("EV_WAKE", tag::EV_WAKE),
            ("EV_CANCEL", tag::EV_CANCEL),
            ("EV_END", tag::EV_END),
        ];
        let expected: std::collections::BTreeMap<String, u8> = rust_consts
            .iter()
            .map(|(k, v)| ((*k).to_owned(), *v))
            .collect();
        assert_eq!(hd_consts, expected);
    }
}
