//! The optimizer's stage (#3384): warm worker pool (`Instances`), parallel
//! worker dispatch (`par_opt_batch`), and the long-lived coordinator instance
//! (`run_coordinator`) that orchestrates collection, bottom-up walks,
//! declaration deep hashing, fixture discovery, link job packaging, and
//! red-green verification in `selfhost/src/program/`.
//!
//! Precedent: hd's `front/board.rs` coordinator-and-workers pattern. Rust
//! holds only warm stage instances and answers opaque byte/cache queries; all
//! walk scheduling, red-green verification, recollection, and link packaging
//! live in hd.

use std::sync::{Mutex, PoisonError};

use crate::tir::u32_of;
use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{Hash128, NotImplemented, StableHasher, Stage, StageResult, WasmTarget};

use super::Env;
use super::opt_answers::{Question, back_op};
use super::selfhost::{self, Front};

/// Warm instances of the `opt` stage for one run: parallel workers in `idle`,
/// plus the single long-lived `coordinator` instance that holds walk/owned
/// state across collection, split test chunks, and link preparation.
#[derive(Default)]
pub(crate) struct Instances {
    idle: Mutex<Vec<Box<dyn Front>>>,
    coordinator: Mutex<Option<Box<dyn Front>>>,
}

impl Instances {
    /// Drops idle worker instances before `code_stage` runs so linking has
    /// their memory while keeping the coordinator alive for span resolution.
    pub(super) fn end_idle(&self) {
        drop(std::mem::take(&mut *super::lock(&self.idle)));
    }

    /// Ends all warm stage instances once the back half finishes.
    pub(super) fn end(&self) {
        self.end_idle();
        drop(super::lock(&self.coordinator).take());
    }
}

/// What the stage made of a job.
pub(super) enum Made<T> {
    Done(T),
    /// A pass refused the body.
    Refused(String),
}

fn plain<T>(what: &str, made: Result<Made<T>, String>) -> StageResult<T> {
    match made {
        Ok(Made::Done(done)) => Ok(done),
        Ok(Made::Refused(why)) | Err(why) => Err(NotImplemented::bug(
            Stage::Collect,
            format!("the `opt` stage failed on {what}: {why}"),
        )),
    }
}

impl Env<'_> {
    /// Each argument a call of finished wire body `wire` may keep past it, as
    /// (call, argument value) (`pkg.program.sites`).
    pub(super) fn kept_args(&self, wire: &[u8]) -> StageResult<Vec<(u32, u32)>> {
        plain(
            "the calls of a body",
            self.run_job(
                |w| {
                    w.u8(back_op::JOB_SITES);
                    w.u32(0);
                    w.blob(wire);
                },
                |r| Some((0..r.count()).map(|_| (r.u32(), r.u32())).collect()),
            ),
        )
    }

    /// The settings an instance starts with (`selfhost/src/program/settings.hd`).
    pub(super) fn link_settings(&self) -> Vec<u8> {
        self.settings(self.run.gates.native, false, false)
    }

    fn settings(&self, native: bool, shares: bool, verify_hits: bool) -> Vec<u8> {
        let gates = &self.run.gates;
        let mut program = StableHasher::new("stored-settings-v1");
        self.run.hash_run_settings(&mut program);
        let program_hash = program.finish();

        let mut tc_hash = StableHasher::new("stored-toolchain-v1");
        tc_hash.hash(self.run.toolchain);
        tc_hash.hash(gates.steps);
        let shared_toolchain = tc_hash.finish();

        #[cfg(feature = "testing")]
        let (verify_stored, forget_reads) = (
            super::own::test_hooks::verifies_stored(self.run),
            super::own::test_hooks::forget_bits(self.run),
        );
        #[cfg(not(feature = "testing"))]
        let (verify_stored, forget_reads) = (false, 0u16);

        let mut base = StableHasher::new("collection-base-v1");
        self.run.hash_run_settings(&mut base);
        base.u8(u8::from(self.run.target == WasmTarget::Wasm64));
        base.u8(u8::from(gates.release));
        base.u8(u8::from(gates.checked));
        base.u8(u8::from(self.run.report()));
        base.u8(u8::from(gates.verify));
        base.u8(u8::from(gates.native_steps));
        base.u8(u8::from(gates.optimized));
        base.str(&self.run.package);
        base.str(&format!("{:?}", self.run.goal));
        let collection_base: Hash128 = base.finish();

        let mut w = Writer::default();
        w.u8(u8::from(self.run.target == WasmTarget::Wasm64));
        w.u8(u8::from(gates.release));
        w.u8(u8::from(gates.checked));
        w.u8(u8::from(self.run.report()));
        w.u8(u8::from(gates.verify));
        w.u8(u8::from(native));
        w.u8(u8::from(gates.optimized));
        w.u8(u8::from(shares));
        w.hash(program_hash);
        w.u8(u8::from(verify_hits));
        w.u8(u8::from(verify_stored));
        w.u32(u32::from(forget_reads));
        w.u8(u8::from(!self.run.host.render_tir.is_empty()));
        w.u32(u32_of(crate::sched::map_width()));
        w.u8(u8::from(self.run.keeps_collections()));
        w.u8(u8::from(self.run.package == "std"));
        w.hash(shared_toolchain);
        w.hash(collection_base);
        w.bytes
    }

    fn new_instance(&self) -> Result<Box<dyn Front>, String> {
        let settings = self.settings(
            self.run.gates.native_steps,
            self.p.back.copies.shared,
            self.run.verifies_cache_hits(),
        );
        selfhost::opt()?.opt(settings)
    }

    /// Runs `job` on a warm worker instance, returning raw column 1 bytes
    /// (with the leading job-reads blob intact for `Coordinator`).
    pub(super) fn run_raw_worker(&self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        let mut stage = (self.run.opt.idle.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
            .map_or_else(|| self.new_instance(), Ok)?;
        let given = stage.run(job, &mut |request| self.answer_raw(request, false));
        let [result, ..] = given?;
        hd_base::work::add(Counter::StageCalls, 1);
        hd_base::work::add(Counter::StageOptJobs, 1);
        let result = result.ok_or("the stage gave no column 1")?;
        (self.run.opt.idle.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .push(stage);
        Ok(result)
    }

    /// Runs `jobs` in parallel across all pool threads, each using a warm
    /// worker instance from `Run::opt.idle`.
    pub(super) fn par_opt_batch(&self, jobs: &[&[u8]]) -> Vec<Vec<u8>> {
        crate::sched::par_map(jobs, |&job| {
            self.run_raw_worker(job.to_vec()).unwrap_or_else(|why| {
                let mut w = Writer::default();
                w.u32(0);
                w.u8(2);
                w.str(&why);
                w.bytes
            })
        })
    }

    /// Runs the unified back-half coordinator job (`JOB_COORDINATOR_BUILD`) on
    /// the run's single long-lived coordinator instance.
    pub(super) fn run_coordinator(&self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        let mut stage = (self.run.opt.coordinator.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .map_or_else(|| self.new_instance(), Ok)?;
        let given = stage.run(job, &mut |request| self.answer_raw(request, true));
        let [result, ..] = given?;
        hd_base::work::add(Counter::StageCalls, 1);
        hd_base::work::add(Counter::StageOptJobs, 1);
        let result = result.ok_or("the stage gave no column 1")?;
        let mut r = Reader::new(&result);
        r.blob();
        match r.u8() {
            0 => return Err(format!("it has no answer for {}", r.str())),
            1 => {}
            _ => return Err(r.str().to_owned()),
        }
        let payload = r.rest().to_vec();
        *(self.run.opt.coordinator.lock()).unwrap_or_else(PoisonError::into_inner) = Some(stage);
        Ok(payload)
    }

    pub(super) fn run_job<T>(
        &self,
        write: impl FnOnce(&mut Writer),
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> Result<Made<T>, String> {
        let mut stage = (self.run.opt.idle.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
            .map_or_else(|| self.new_instance(), Ok)?;
        let mut w = Writer::default();
        write(&mut w);
        let given = stage.run(w.bytes, &mut |request| self.answer_raw(request, false));
        let [result, ..] = given?;
        hd_base::work::add(Counter::StageCalls, 1);
        hd_base::work::add(Counter::StageOptJobs, 1);
        let result = result.ok_or("the stage gave no column 1")?;
        let mut r = Reader::new(&result);
        r.blob();
        match r.u8() {
            0 => return Err(format!("it has no answer for {}", r.str())),
            1 => {}
            _ => return Ok(Made::Refused(r.str().to_owned())),
        }
        let done = read(&mut r).ok_or("its result does not read")?;
        if !r.ok() || !r.at_end() {
            return Err("its result does not read".to_owned());
        }
        (self.run.opt.idle.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .push(stage);
        Ok(Made::Done(done))
    }

    /// Parses and dispatches a raw stage request, recording a stage bug on any
    /// unreadable or unknown request rather than silently answering empty.
    fn answer_raw(&self, request: &[u8], is_coordinator: bool) -> Vec<u8> {
        let Some(asked) = Question::read(request) else {
            self.p
                .note_own_error("the back-half stage sent an unreadable host request".to_owned());
            return Vec::new();
        };
        if is_coordinator {
            self.coordinator_answer(asked)
        } else {
            self.worker_answer(asked)
        }
    }
}
