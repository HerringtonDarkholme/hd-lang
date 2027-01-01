//! A durable run on the import boundary (`docs/compiler/durable-runs.md`,
//! "The Engine Is Orthogonal To The Host"). A host gives every import call to
//! its [`Pipe`] before and after dispatch, in the boundary's raw-bytes
//! encoding, and the `durable` stage (`selfhost/src/durable`) decides what a
//! journal holds, what a run records, what a resume replays, sends again or
//! refuses, and what the directory of a run is. Hosts and providers know
//! nothing of it, and a run with no pipe pays one check per call.
//!
//! The boundary's encoding, which the host builds and the stage stores whole:
//! - a request is each scalar parameter in order, an integer as the uleb
//!   of its two's complement bits and a float as its 8 IEEE 754 bytes
//!   (little-endian, an `f32` widened bit for bit), then the bytes the
//!   call reads: the exchange buffer's argument bytes, whose length is
//!   not a parameter here, or the bytes of each reference argument of a
//!   C call;
//! - a reply is each scalar result in the same encoding, then the bytes
//!   the call wrote: its exchange buffer result, or the bytes each
//!   mutable reference argument of a C call holds after it.
//!
//! Reference: Restate's SDKs sit between the handler and its context
//! calls in the same way. Each call is an entry with its full request,
//! and the runtime, not the service, decides what a retry resends.
//!
//! cost: one raw-bytes copy into the stage and one out per recorded call, with
//! zero intermediate mirror structs; non-recorded imports pay one cached
//! site-table lookup after their first call.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::wire::{Reader, Writer};

#[cfg(feature = "durable-files")]
pub mod files;

/// Runtime probe name for `create_temp_dir!` ("The File Check"), in `hd:FsWrite`.
pub const TEMP_NAME: &str = "create_temp_dir.name";

/// Runtime probe name for an append's check, in `hd:FsRead`.
pub const READ_PART: &str = "read_bytes.part";

/// Named job opcodes of the `durable` stage (`selfhost/src/durable/jobs.hd`).
pub mod op {
    pub const START: u8 = 1;
    pub const RESUME: u8 = 5;
    pub const REPAIRS: u8 = 7;
    pub const SITE: u8 = 8;
    pub const BEFORE: u8 = 9;
    pub const AFTER: u8 = 10;
    pub const PANICKED: u8 = 11;
    pub const WAKE: u8 = 12;
    pub const CANCELLED: u8 = 13;
    pub const END: u8 = 14;
    pub const WAITED: u8 = 15;
    pub const ENDED_EARLY: u8 = 16;
    pub const STEP: u8 = 17;
    pub const ROWS: u8 = 18;
    pub const SESSION_START: u8 = 19;
    pub const SESSION_FLUSH: u8 = 20;
    pub const SESSION_JOIN: u8 = 21;
    pub const SESSION_LOAD: u8 = 22;
    pub const SESSION_REPLAY_START: u8 = 23;
    pub const SESSION_REPLAY_CALL: u8 = 24;
    pub const SESSION_REPLAY_FINISH: u8 = 25;
    pub const SESSION_REPLAY_BLOCK: u8 = 26;
    pub const SESSION_REPLAY_ABORT: u8 = 27;
    pub const SESSION_REPLAY_WAKE: u8 = 28;
    pub const SESSION_REPLAY_END: u8 = 29;
    pub const SESSION_DECODE: u8 = 30;
}

/// Named wire tags shared by the host and `selfhost/src/durable/jobs.hd`.
pub mod tag {
    pub const REFUSAL_OK: u8 = 0;
    pub const REFUSAL_MISSING: u8 = 1;
    pub const REFUSAL_BECAUSE: u8 = 2;
    pub const PART_CALL: u8 = 0;
    pub const PART_START: u8 = 1;
    pub const PART_FINISH: u8 = 2;
    pub const PART_ABORT: u8 = 3;
    pub const PART_WAIT: u8 = 4;
    pub const PART_RELEASE: u8 = 5;
    pub const BEFORE_PASS: u8 = 0;
    pub const BEFORE_DISPATCH: u8 = 1;
    pub const BEFORE_SERVE: u8 = 2;
    pub const BEFORE_REFUSE: u8 = 3;
    pub const BEFORE_RESEND: u8 = 4;
    pub const BEFORE_DIVERGED: u8 = 5;
    pub const BEFORE_PANICKED: u8 = 6;
    pub const REPAIR_RESEND: u8 = 0;
    pub const REPAIR_SETTLED: u8 = 1;
    pub const WAITED_WAKE: u8 = 0;
    pub const WAITED_CANCEL: u8 = 1;
    pub const WAITED_DIVERGED: u8 = 2;
    pub const END_EXIT: u8 = 0;
    pub const END_PANIC: u8 = 1;
    pub const ARTIFACT_WASM: u8 = 0;
    pub const ARTIFACT_NATIVE: u8 = 1;
}

/// Which pinned program artifact a durable run stores in its directory
/// (`.hd/runs/<id>/program.wasm` or `.hd/runs/<id>/program.native`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProgramArtifact {
    /// A Wasm module (`program.wasm`), for Wasm / Node durable runs.
    #[default]
    Wasm,
    /// A direct 64-bit native OS-memory artifact (`program.native`).
    Native,
}

impl ProgramArtifact {
    /// The pinned artifact filename inside a durable run directory.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Wasm => "program.wasm",
            Self::Native => "program.native",
        }
    }

    /// Parses a pinned artifact filename (`"program.wasm"` or `"program.native"`).
    #[must_use]
    pub fn from_file_name(name: &str) -> Option<Self> {
        match name {
            "program.wasm" => Some(Self::Wasm),
            "program.native" => Some(Self::Native),
            _ => None,
        }
    }

    /// Wire tag shared with `selfhost/src/durable/jobs.hd` (`ARTIFACT_*`).
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Wasm => tag::ARTIFACT_WASM,
            Self::Native => tag::ARTIFACT_NATIVE,
        }
    }

    /// Decodes a wire tag (`tag::ARTIFACT_WASM` or `tag::ARTIFACT_NATIVE`).
    ///
    /// # Errors
    /// Returns [`unknown_tag`] when `byte` is not a known artifact tag.
    pub fn from_tag(byte: u8) -> io::Result<Self> {
        match byte {
            tag::ARTIFACT_WASM => Ok(Self::Wasm),
            tag::ARTIFACT_NATIVE => Ok(Self::Native),
            other => Err(unknown_tag("artifact", other)),
        }
    }
}

/// Why `op::START` or `op::RESUME` refused a durable run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunRefusal {
    /// No run has this id (`tag::REFUSAL_MISSING`).
    Missing,
    /// Refused for the given reason (`tag::REFUSAL_BECAUSE`).
    Because(String),
}

/// Wall (since Unix epoch) and monotonic clocks, in nanoseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub wall: u64,
    pub monotonic: u64,
}

pub type Clocks = Box<dyn FnMut() -> Now + Send>;

pub fn system_clocks() -> Clocks {
    let nanos = |d: std::time::Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
    let start = std::time::Instant::now();
    Box::new(move || Now {
        wall: nanos(std::time::UNIX_EPOCH.elapsed().unwrap_or_default()),
        monotonic: nanos(start.elapsed()),
    })
}

/// The host's ordinary imports, as the durable stage reaches them.
pub trait Probe {
    /// # Errors
    /// The host offers no such probe, or the call failed.
    fn probe(&mut self, module: &str, name: &str, args: &[u8]) -> io::Result<Vec<u8>>;
}

/// The host of a job that reaches none.
pub struct NoHost;

impl Probe for NoHost {
    fn probe(&mut self, module: &str, name: &str, _args: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::Error::other(format!("no host has `{module}` `{name}`")))
    }
}

/// One instance of the `durable` stage answering raw-bytes jobs (`jobs.hd`).
pub trait Stage: Send {
    /// # Errors
    /// The stage failed or could not serve the job.
    fn ask(&mut self, job: Vec<u8>, probe: &mut dyn Probe) -> io::Result<Vec<u8>>;
    fn program(&mut self) -> &mut Vec<u8> {
        unreachable!("this stage holds no program")
    }
}

struct State {
    stage: Box<dyn Stage>,
    clocks: Clocks,
}

/// One repair action planned before a resume: `(resend_import, handle, woken)`.
pub type RepairPlan = (Option<(String, String)>, u32, bool);

/// What a resume repairs before guest start: `(handle_end, plans, lost_handles)`.
pub type ResumePlan = (u32, Vec<RepairPlan>, Vec<(String, u64)>);

/// The thin raw-bytes pipe of one instance of a durable run (main or step),
/// as a host holds it.
pub type Shared = Arc<Mutex<Pipe>>;

const MAIN: (u64, u32) = (0, 0);

/// Thin raw-bytes framing cursor for one instance of a durable run. Dropping
/// the last handle releases the run's lock.
pub struct Pipe {
    state: Arc<Mutex<State>>,
    scope: (u64, u32),
    pub polls: u64,
    sites: Vec<Option<(u32, bool)>>,
    replaying: bool,
    artifact: ProgramArtifact,
    pub diverged: Option<String>,
}

#[must_use]
pub fn unreadable() -> io::Error {
    io::Error::other("the `durable` stage: its answer does not read")
}

/// An unknown wire tag error: stops the run as a stage bug instead of falling through.
#[must_use]
pub fn unknown_tag(what: &str, tag: u8) -> io::Error {
    io::Error::other(format!("the `durable` stage: unknown {what} tag {tag}"))
}

/// Reads `bytes` whole through `read`, returning [`unreadable`] on truncation or trailing bytes.
///
/// # Errors
/// The closure failed or `bytes` was not consumed completely.
pub fn read_exact<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut Reader<'_>) -> io::Result<T>,
) -> io::Result<T> {
    let mut r = Reader::new(bytes);
    let out = read(&mut r)?;
    (r.ok() && r.at_end()).then_some(out).ok_or_else(unreadable)
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pipe {
    #[must_use]
    pub fn new(stage: Box<dyn Stage>) -> Self {
        Self::timed(stage, system_clocks())
    }

    #[must_use]
    pub fn timed(stage: Box<dyn Stage>, clocks: Clocks) -> Self {
        Self::scoped(Arc::new(Mutex::new(State { stage, clocks })), MAIN)
    }

    fn scoped(state: Arc<Mutex<State>>, scope: (u64, u32)) -> Self {
        Self {
            state,
            scope,
            polls: 0,
            sites: Vec::new(),
            replaying: false,
            artifact: ProgramArtifact::Wasm,
            diverged: None,
        }
    }

    #[must_use]
    pub fn into_shared(self) -> Shared {
        Arc::new(Mutex::new(self))
    }

    #[must_use]
    pub fn is_main(&self) -> bool {
        self.scope == MAIN
    }

    #[must_use]
    pub fn replaying(&self) -> bool {
        self.replaying
    }

    /// Which pinned program artifact (`program.wasm` or `program.native`) this
    /// run started or resumed with.
    #[must_use]
    pub fn artifact(&self) -> ProgramArtifact {
        self.artifact
    }

    pub fn set_replaying(&mut self, replaying: bool) {
        self.replaying = replaying && self.scope == MAIN;
    }

    /// Publishes a durable run under `root` pinning `program` as `artifact`
    /// (`program.wasm` or `program.native`), using pre-encoded `config_bytes`
    /// (from `providers` through `entry` in `op::START`).
    ///
    /// Clears the stage's program buffer after publication and returns the new
    /// run's 32-hex-digit id or why it was refused.
    ///
    /// # Errors
    /// The stage failed or returned a malformed reply.
    pub fn start_run(
        &mut self,
        root: &str,
        pid: u32,
        program: Vec<u8>,
        config_bytes: &[u8],
        artifact: ProgramArtifact,
    ) -> io::Result<Result<String, RunRefusal>> {
        let hash = hd_base::hash128(&program);
        self.set_program(program);
        let answer = self.ask_timed(
            op::START,
            |w| {
                w.str(root);
                w.u32(pid);
                w.hash(hash);
                w.bytes.extend_from_slice(config_bytes);
                w.u8(artifact.tag());
            },
            &mut NoHost,
        );
        self.set_program(Vec::new());
        let answer = answer?;
        let outcome = read_exact(&answer, |r| match r.u8() {
            tag::REFUSAL_OK => Ok(Ok(r.str().to_owned())),
            tag::REFUSAL_MISSING => Ok(Err(RunRefusal::Missing)),
            tag::REFUSAL_BECAUSE => Ok(Err(RunRefusal::Because(r.str().to_owned()))),
            other => Err(unknown_tag("refusal", other)),
        })?;
        if outcome.is_ok() {
            self.artifact = artifact;
        }
        Ok(outcome)
    }

    /// Opens a stopped durable run `id` under `root` for `artifact`
    /// (`program.wasm` or `program.native`), verifying its pinned hash, ABI,
    /// engine, and `providers`.
    ///
    /// On success, updates [`Self::replaying`] and [`Self::artifact`], leaves
    /// the verified pinned program bytes available via [`Self::take_program`],
    /// and returns whether the run begins in replay mode.
    ///
    /// # Errors
    /// The stage failed or returned a malformed reply.
    pub fn resume_run(
        &mut self,
        root: &str,
        id: &str,
        has_native: bool,
        providers: Result<&[String], &str>,
        artifact: ProgramArtifact,
    ) -> io::Result<Result<bool, RunRefusal>> {
        let answer = self.ask_timed(
            op::RESUME,
            |w| {
                w.str(root);
                w.str(id);
                w.u8(u8::from(has_native));
                match providers {
                    Ok(names) => {
                        w.u8(0);
                        w.len_of(names);
                        for name in names {
                            w.str(name);
                        }
                    }
                    Err(why) => {
                        w.u8(1);
                        w.str(why);
                    }
                }
                w.u8(artifact.tag());
            },
            &mut NoHost,
        )?;
        let outcome = read_exact(&answer, |r| match r.u8() {
            tag::REFUSAL_OK => Ok(Ok(r.u8() == 1)),
            tag::REFUSAL_MISSING => Ok(Err(RunRefusal::Missing)),
            tag::REFUSAL_BECAUSE => Ok(Err(RunRefusal::Because(r.str().to_owned()))),
            other => Err(unknown_tag("refusal", other)),
        })?;
        if let Ok(replaying) = outcome {
            self.artifact = artifact;
            self.set_replaying(replaying);
        }
        Ok(outcome)
    }

    pub fn stop(&mut self, why: String) -> String {
        self.replaying = false;
        self.diverged.get_or_insert(why).clone()
    }

    pub fn set_program(&self, bytes: Vec<u8>) {
        *lock(&self.state).stage.program() = bytes;
    }

    #[must_use]
    pub fn take_program(&self) -> Vec<u8> {
        std::mem::take(lock(&self.state).stage.program())
    }

    pub fn put_call(&self, w: &mut Writer, site: u32, part: u8, handle: Option<u32>) {
        w.u64(self.scope.0);
        w.u32(self.scope.1);
        w.u64(self.polls);
        w.u32(site);
        w.u8(part);
        if let Some(handle) = handle {
            w.u32(handle);
        }
    }

    fn send(
        &self,
        op: u8,
        timed: bool,
        fill: impl FnOnce(&mut Writer),
        probe: &mut dyn Probe,
    ) -> io::Result<Vec<u8>> {
        let mut state = lock(&self.state);
        let mut w = Writer { bytes: vec![op] };
        if timed {
            let now = (state.clocks)();
            w.u64(now.wall);
            w.u64(now.monotonic);
        }
        fill(&mut w);
        state.stage.ask(w.bytes, probe)
    }

    /// # Errors
    /// The stage failed.
    pub fn ask_op(
        &self,
        op: u8,
        fill: impl FnOnce(&mut Writer),
        probe: &mut dyn Probe,
    ) -> io::Result<Vec<u8>> {
        self.send(op, false, fill, probe)
    }

    /// # Errors
    /// The stage failed.
    pub fn ask_timed(
        &self,
        op: u8,
        fill: impl FnOnce(&mut Writer),
        probe: &mut dyn Probe,
    ) -> io::Result<Vec<u8>> {
        self.send(op, true, fill, probe)
    }

    /// # Errors
    /// The stage failed or returned unexpected bytes.
    pub fn tell_op(&self, op: u8, fill: impl FnOnce(&mut Writer)) -> io::Result<()> {
        read_exact(&self.send(op, false, fill, &mut NoHost)?, |_| Ok(()))
    }

    /// # Errors
    /// The stage failed or returned unexpected bytes.
    pub fn tell_scope(&self, op: u8, fill: impl FnOnce(&mut Writer)) -> io::Result<()> {
        self.tell_op(op, |w| {
            w.u64(self.scope.0);
            w.u32(self.scope.1);
            w.u64(self.polls);
            fill(w);
        })
    }

    /// Resolves `(site_number, passes)` for `import`, caching after the first call.
    ///
    /// cost: one job for each import that the program calls; else one lookup.
    ///
    /// # Errors
    /// The stage failed or answered a malformed site reply.
    pub fn site(&mut self, import: usize, module: &str, name: &str) -> io::Result<(u32, bool)> {
        if self.sites.len() <= import {
            self.sites.resize(import + 1, None);
        }
        if let Some(site) = self.sites[import] {
            return Ok(site);
        }
        let reply = self.ask_op(
            op::SITE,
            |w| {
                w.u8(u8::from(self.scope != MAIN));
                w.str(module);
                w.str(name);
            },
            &mut NoHost,
        )?;
        let site = read_exact(&reply, |r| Ok((r.u32(), r.u8() == 1)))?;
        self.sites[import] = Some(site);
        Ok(site)
    }

    /// # Errors
    /// The stage failed or answered a malformed site reply.
    #[allow(clippy::too_many_arguments)]
    pub fn before(
        &mut self,
        import: usize,
        module: &str,
        name: &str,
        part: u8,
        handle: Option<u32>,
        request: &[u8],
        probe: &mut dyn Probe,
    ) -> io::Result<Option<(u32, Vec<u8>)>> {
        let (site, passes) = self.site(import, module, name)?;
        if passes {
            return Ok(None);
        }
        let reply = self.ask_timed(
            op::BEFORE,
            |w| {
                self.put_call(w, site, part, handle);
                w.bytes.extend_from_slice(request);
            },
            probe,
        )?;
        self.set_replaying(reply.first().copied() == Some(1));
        Ok(Some((site, reply)))
    }

    /// # Errors
    /// The stage failed or answered a malformed repairs reply.
    pub fn resume(&mut self, probe: &mut dyn Probe) -> io::Result<ResumePlan> {
        if !self.is_main() {
            return Ok((0, Vec::new(), Vec::new()));
        }
        let reply = self.ask_timed(op::REPAIRS, |_| {}, probe)?;
        let (replaying, out) = read_exact(&reply, |r| {
            let (replaying, handle_end) = (r.u8() == 1, r.u32());
            let count = r.count();
            let mut plans = Vec::with_capacity(count);
            for _ in 0..count {
                plans.push(match r.u8() {
                    tag::REPAIR_RESEND => (
                        Some((r.str().to_owned(), r.str().to_owned())),
                        r.u32(),
                        r.u8() == 1,
                    ),
                    tag::REPAIR_SETTLED => (None, r.u32(), r.u8() == 1),
                    other => return Err(unknown_tag("repair", other)),
                });
            }
            let lost = (0..r.count())
                .map(|_| (r.str().to_owned(), r.u64()))
                .collect();
            Ok((replaying, (handle_end, plans, lost)))
        })?;
        self.set_replaying(replaying);
        Ok(out)
    }

    /// # Errors
    /// The replay diverged or the stage failed.
    pub fn waited(&mut self) -> Result<Option<Vec<u32>>, String> {
        let reply = self
            .ask_op(op::WAITED, |w| w.u64(self.polls), &mut NoHost)
            .map_err(|e| e.to_string())?;
        let (replaying, waited) = read_exact(&reply, |r| {
            let replaying = r.u8() == 1;
            let waited = match r.u8() {
                tag::WAITED_WAKE => {
                    let mut h = Vec::new();
                    while r.ok() && !r.at_end() {
                        h.push(r.u32());
                    }
                    Ok(Some(h))
                }
                tag::WAITED_CANCEL => Ok(None),
                tag::WAITED_DIVERGED => Err(r.str().to_owned()),
                other => return Err(unknown_tag("waited", other)),
            };
            Ok((replaying, waited))
        })
        .map_err(|e| e.to_string())?;
        self.set_replaying(replaying);
        waited.map_err(|why| self.stop(why))
    }

    /// # Errors
    /// The stage failed or answered a malformed reply.
    pub fn check_end(
        &mut self,
        op: u8,
        fill: impl FnOnce(&mut Writer),
    ) -> io::Result<Option<String>> {
        let reply = self.ask_op(op, fill, &mut NoHost)?;
        let early = read_exact(&reply, |r| Ok((r.u8() == 1).then(|| r.str().to_owned())))?;
        Ok(early.map(|why| self.stop(why)))
    }

    /// # Errors
    /// The stage failed or answered a malformed reply.
    pub fn step(&self, ticket: u64) -> io::Result<Option<(String, Shared)>> {
        if !self.is_main() {
            return Ok(None);
        }
        let reply = self.ask_op(op::STEP, |w| w.u64(ticket), &mut NoHost)?;
        read_exact(&reply, |r| {
            Ok((r.u8() == 1).then(|| {
                let (attempt, key) = (r.u32(), r.str().to_owned());
                (
                    key,
                    Pipe::scoped(Arc::clone(&self.state), (ticket + 1, attempt)).into_shared(),
                )
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SiteStage(usize);

    impl Stage for SiteStage {
        fn ask(&mut self, job: Vec<u8>, _: &mut dyn Probe) -> io::Result<Vec<u8>> {
            self.0 += 1;
            match job.first().copied() {
                Some(op::SITE) => {
                    let mut w = Writer::default();
                    w.u32(7);
                    w.u8(1);
                    Ok(w.bytes)
                }
                other => Err(io::Error::other(format!("unknown opcode {other:?}"))),
            }
        }
    }

    #[test]
    fn site_lookup_is_cached_and_wire_errors_reject_unknown_tags() {
        let pipe = Pipe::new(Box::new(SiteStage(0))).into_shared();
        let mut guard = pipe.lock().unwrap();
        assert_eq!(guard.site(3, "hd:Clock", "now").unwrap(), (7, true));
        assert_eq!(guard.site(3, "hd:Clock", "now").unwrap(), (7, true));
        assert!(read_exact(&[0, 1], |r| Ok(r.u8())).is_err());
        assert!(unknown_tag("before", 99).to_string().contains("99"));
        assert!(guard.ask_op(255, |_| {}, &mut NoHost).is_err());
    }

    #[test]
    fn opcodes_and_tags_match_selfhost_jobs_hd() {
        let mut hd_consts = std::collections::BTreeMap::new();
        for line in include_str!("../../../selfhost/src/durable/jobs.hd").lines() {
            let trimmed = line.trim();
            let rest = trimmed
                .strip_prefix("pub let ")
                .or_else(|| trimmed.strip_prefix("let "));
            if let Some(rest) = rest
                && let Some((name, val)) = rest.split_once(": u8 = ")
            {
                let value: u8 = val.trim().parse().expect("u8 constant");
                assert!(
                    hd_consts.insert(name.to_owned(), value).is_none(),
                    "duplicate hd constant {name}"
                );
            }
        }
        let rust_consts: &[(&str, u8)] = &[
            ("OP_START", op::START),
            ("OP_RESUME", op::RESUME),
            ("OP_REPAIRS", op::REPAIRS),
            ("OP_SITE", op::SITE),
            ("OP_BEFORE", op::BEFORE),
            ("OP_AFTER", op::AFTER),
            ("OP_PANICKED", op::PANICKED),
            ("OP_WAKE", op::WAKE),
            ("OP_CANCELLED", op::CANCELLED),
            ("OP_END", op::END),
            ("OP_WAITED", op::WAITED),
            ("OP_ENDED_EARLY", op::ENDED_EARLY),
            ("OP_STEP", op::STEP),
            ("OP_ROWS", op::ROWS),
            ("OP_SESSION_START", op::SESSION_START),
            ("OP_SESSION_FLUSH", op::SESSION_FLUSH),
            ("OP_SESSION_JOIN", op::SESSION_JOIN),
            ("OP_SESSION_LOAD", op::SESSION_LOAD),
            ("OP_SESSION_REPLAY_START", op::SESSION_REPLAY_START),
            ("OP_SESSION_REPLAY_CALL", op::SESSION_REPLAY_CALL),
            ("OP_SESSION_REPLAY_FINISH", op::SESSION_REPLAY_FINISH),
            ("OP_SESSION_REPLAY_BLOCK", op::SESSION_REPLAY_BLOCK),
            ("OP_SESSION_REPLAY_ABORT", op::SESSION_REPLAY_ABORT),
            ("OP_SESSION_REPLAY_WAKE", op::SESSION_REPLAY_WAKE),
            ("OP_SESSION_REPLAY_END", op::SESSION_REPLAY_END),
            ("OP_SESSION_DECODE", op::SESSION_DECODE),
            ("REFUSAL_OK", tag::REFUSAL_OK),
            ("REFUSAL_MISSING", tag::REFUSAL_MISSING),
            ("REFUSAL_BECAUSE", tag::REFUSAL_BECAUSE),
            ("PART_CALL", tag::PART_CALL),
            ("PART_START", tag::PART_START),
            ("PART_FINISH", tag::PART_FINISH),
            ("PART_ABORT", tag::PART_ABORT),
            ("PART_WAIT", tag::PART_WAIT),
            ("PART_RELEASE", tag::PART_RELEASE),
            ("BEFORE_PASS", tag::BEFORE_PASS),
            ("BEFORE_DISPATCH", tag::BEFORE_DISPATCH),
            ("BEFORE_SERVE", tag::BEFORE_SERVE),
            ("BEFORE_REFUSE", tag::BEFORE_REFUSE),
            ("BEFORE_RESEND", tag::BEFORE_RESEND),
            ("BEFORE_DIVERGED", tag::BEFORE_DIVERGED),
            ("BEFORE_PANICKED", tag::BEFORE_PANICKED),
            ("REPAIR_RESEND", tag::REPAIR_RESEND),
            ("REPAIR_SETTLED", tag::REPAIR_SETTLED),
            ("WAITED_WAKE", tag::WAITED_WAKE),
            ("WAITED_CANCEL", tag::WAITED_CANCEL),
            ("WAITED_DIVERGED", tag::WAITED_DIVERGED),
            ("END_EXIT", tag::END_EXIT),
            ("END_PANIC", tag::END_PANIC),
            ("ARTIFACT_WASM", tag::ARTIFACT_WASM),
            ("ARTIFACT_NATIVE", tag::ARTIFACT_NATIVE),
        ];
        let expected: std::collections::BTreeMap<String, u8> = rust_consts
            .iter()
            .map(|(k, v)| ((*k).to_owned(), *v))
            .collect();
        assert_eq!(hd_consts, expected);
    }

    #[test]
    fn program_artifact_conversions_cover_wasm_and_native() {
        assert_eq!(ProgramArtifact::default(), ProgramArtifact::Wasm);
        assert_eq!(ProgramArtifact::Wasm.file_name(), "program.wasm");
        assert_eq!(ProgramArtifact::Native.file_name(), "program.native");
        assert_eq!(
            ProgramArtifact::from_file_name("program.wasm"),
            Some(ProgramArtifact::Wasm)
        );
        assert_eq!(
            ProgramArtifact::from_file_name("program.native"),
            Some(ProgramArtifact::Native)
        );
        assert_eq!(ProgramArtifact::from_file_name("../escape"), None);
        assert_eq!(
            ProgramArtifact::from_tag(ProgramArtifact::Wasm.tag()).unwrap(),
            ProgramArtifact::Wasm
        );
        assert_eq!(
            ProgramArtifact::from_tag(ProgramArtifact::Native.tag()).unwrap(),
            ProgramArtifact::Native
        );
        assert!(ProgramArtifact::from_tag(99).is_err());
    }

    #[cfg(feature = "durable-files")]
    #[test]
    fn pipe_round_trips_program_native_with_hash_and_abi_checks() -> io::Result<()> {
        use std::path::PathBuf;

        use files::{Files, Machine as _};
        use hd_base::HashMap;

        struct Pinned {
            artifact: ProgramArtifact,
            hash: hd_base::Hash128,
            dir: PathBuf,
        }

        struct NativeStage {
            files: Files,
            runs: HashMap<String, Pinned>,
            next_id: u128,
        }

        impl NativeStage {
            fn new() -> Self {
                Self {
                    files: Files::default(),
                    runs: HashMap::default(),
                    next_id: 1,
                }
            }

            fn serve_ok(&mut self, op: u8, path: &std::path::Path) -> io::Result<Vec<u8>> {
                let mut w = Writer { bytes: vec![op] };
                w.str(&path.to_string_lossy());
                let ans = self.files.serve(&w.bytes);
                if ans.is_empty() {
                    Ok(Vec::new())
                } else if ans[0] == 0 {
                    Ok(ans[1..].to_vec())
                } else {
                    Err(io::Error::other(String::from_utf8_lossy(&ans[1..])))
                }
            }
        }

        impl Stage for NativeStage {
            fn ask(&mut self, job: Vec<u8>, _: &mut dyn Probe) -> io::Result<Vec<u8>> {
                let mut r = Reader::new(&job);
                match r.u8() {
                    op::START => {
                        let (_wall, _mono) = (r.u64(), r.u64());
                        let root = r.str().to_owned();
                        let _pid = r.u32();
                        let hash = r.hash();
                        let rest = r.rest();
                        let artifact =
                            ProgramArtifact::from_tag(*rest.last().ok_or_else(unreadable)?)?;
                        let id = format!("{:032x}", self.next_id);
                        self.next_id += 1;
                        let dir = PathBuf::from(root).join(".hd").join("runs").join(&id);
                        std::fs::create_dir_all(&dir)?;
                        let file = dir.join(artifact.file_name());
                        self.serve_ok(files::WRITE_PROGRAM, &file)?;
                        self.runs.insert(
                            id.clone(),
                            Pinned {
                                artifact,
                                hash,
                                dir,
                            },
                        );
                        let mut w = Writer {
                            bytes: vec![tag::REFUSAL_OK],
                        };
                        w.str(&id);
                        Ok(w.bytes)
                    }
                    op::RESUME => {
                        let (_wall, _mono) = (r.u64(), r.u64());
                        let _root = r.str();
                        let id = r.str().to_owned();
                        let _has_native = r.u8();
                        if r.u8() == 0 {
                            let n = r.count();
                            for _ in 0..n {
                                let _ = r.str();
                            }
                        } else {
                            let _ = r.str();
                        }
                        let expected = if r.at_end() {
                            ProgramArtifact::Wasm
                        } else {
                            ProgramArtifact::from_tag(r.u8())?
                        };
                        let Some(pinned) = self.runs.get(&id) else {
                            return Ok(vec![tag::REFUSAL_MISSING]);
                        };
                        if pinned.artifact != expected {
                            let mut w = Writer {
                                bytes: vec![tag::REFUSAL_BECAUSE],
                            };
                            w.str(&format!(
                                "the run pins `{}`; this resume serves `{}`",
                                pinned.artifact.file_name(),
                                expected.file_name()
                            ));
                            return Ok(w.bytes);
                        }
                        let file = pinned.dir.join(pinned.artifact.file_name());
                        let expected_hash = pinned.hash;
                        let raw = self.serve_ok(files::READ_PROGRAM, &file)?;
                        let got = read_exact(&raw, |hr| Ok(hr.hash()))?;
                        if got != expected_hash {
                            let mut w = Writer {
                                bytes: vec![tag::REFUSAL_BECAUSE],
                            };
                            w.str(&format!(
                                "`{}` is not the program `run.json` pins",
                                expected.file_name()
                            ));
                            return Ok(w.bytes);
                        }
                        Ok(vec![tag::REFUSAL_OK, 1])
                    }
                    other => Err(io::Error::other(format!("unexpected op {other}"))),
                }
            }

            fn program(&mut self) -> &mut Vec<u8> {
                self.files.program()
            }
        }

        let dir = tempfile::tempdir()?;
        let root = dir.path().to_string_lossy().into_owned();
        let native_bytes = b"HDNATIV2 direct 64-bit native program".to_vec();
        let mut pipe = Pipe::new(Box::new(NativeStage::new()));
        let id = pipe
            .start_run(
                &root,
                std::process::id(),
                native_bytes.clone(),
                b"cfg",
                ProgramArtifact::Native,
            )?
            .expect("start_run native");
        assert_eq!(pipe.artifact(), ProgramArtifact::Native);
        assert!(pipe.take_program().is_empty());
        let artifact_path = dir
            .path()
            .join(".hd")
            .join("runs")
            .join(&id)
            .join("program.native");
        assert_eq!(std::fs::read(&artifact_path)?, native_bytes);

        // Resuming as Wasm is refused cleanly.
        let refused = pipe.resume_run(&root, &id, true, Ok(&[]), ProgramArtifact::Wasm)?;
        assert!(
            matches!(refused, Err(RunRefusal::Because(ref msg)) if msg.contains("program.native"))
        );

        // Resuming as Native succeeds, enters replay, and returns the exact bytes.
        let replaying = pipe
            .resume_run(&root, &id, true, Ok(&[]), ProgramArtifact::Native)?
            .expect("resume_run native");
        assert!(replaying);
        assert!(pipe.replaying());
        assert_eq!(pipe.artifact(), ProgramArtifact::Native);
        assert_eq!(pipe.take_program(), native_bytes);

        // Tampering `program.native` on disk fails hash verification.
        std::fs::write(&artifact_path, b"HDNATIV2 tampered")?;
        let tampered = pipe.resume_run(&root, &id, true, Ok(&[]), ProgramArtifact::Native)?;
        assert!(matches!(
            tampered,
            Err(RunRefusal::Because(ref msg)) if msg.contains("`program.native` is not the program")
        ));
        Ok(())
    }
}
