//! The optimizer's stage (#3384): warm worker pool (`Instances`), parallel
//! worker dispatch (`par_opt_batch`), and the long-lived coordinator instance
//! (`run_coordinator`) that orchestrates collection, bottom-up walks, and
//! red-green verification in `selfhost/src/program/`.
//!
//! Precedent: hd's `front/board.rs` coordinator-and-workers pattern. Rust
//! holds only warm stage instances and answers opaque byte/cache queries; all
//! walk scheduling, red-green verification, and recollection live in hd.

use std::sync::{Mutex, PoisonError};

use crate::tir::{Body, u32_of};
use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{Hash128, NotImplemented, StableHasher, Stage, StageResult, WasmTarget};

use super::Env;
use super::opt_answers::Question;
use super::selfhost::{self, Front};

/// What a job asks for (`pkg.program.job`).
#[cfg(feature = "testing")]
pub(super) const PRICE: u8 = 4;
const SITES: u8 = 9;
#[cfg(feature = "fixtures")]
pub(super) const LAYOUTS: u8 = 12;
const FINGERPRINTS: u8 = 15;
const DEEP: u8 = 16;
pub(super) const COORDINATOR_COLLECT: u8 = 20;
pub(super) const COORDINATOR_OWN_ROOTS: u8 = 21;

/// Warm instances of the `opt` stage for one run: parallel workers in `idle`,
/// plus the single long-lived `coordinator` instance that holds walk/owned
/// state across `collect` and split test chunks.
#[derive(Default)]
pub(crate) struct Instances {
    idle: Mutex<Vec<Box<dyn Front>>>,
    coordinator: Mutex<Option<Box<dyn Front>>>,
}

impl Instances {
    /// Ends all warm stage instances once collection finishes.
    pub(super) fn end(&self) {
        drop(std::mem::take(&mut *super::lock(&self.idle)));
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
    /// Each argument a call of finished `body` may keep past it, as (call,
    /// argument value) (`pkg.program.sites`).
    pub(super) fn kept_args(&self, body: &Body) -> StageResult<Vec<(u32, u32)>> {
        plain(
            "the calls of a body",
            self.run_job(
                |w| {
                    w.u8(SITES);
                    w.u32(0);
                    w.blob(body.bytes());
                },
                |r| Some((0..r.count()).map(|_| (r.u32(), r.u32())).collect()),
            ),
        )
    }

    /// What each item of some modules names and is, for [`Env::deep_hashes`].
    pub(super) fn fingerprints(&self, part: &[(bool, &[u8])]) -> StageResult<Vec<u8>> {
        self.silent_job(
            "a program's items",
            |w| {
                w.u8(FINGERPRINTS);
                w.len_of(part);
                for (replaces, items) in part {
                    w.u8(u8::from(*replaces));
                    w.blob(items);
                }
            },
            |r| Some(r.blob().to_vec()),
        )
    }

    /// The program's deep hashes, from what [`Env::fingerprints`] gave.
    pub(super) fn deep_hashes(&self, read: &[Vec<u8>]) -> StageResult<(usize, Vec<u8>)> {
        self.silent_job(
            "a program's declarations",
            |w| {
                w.u8(DEEP);
                w.len_of(read);
                for part in read {
                    w.bytes.extend_from_slice(part);
                }
            },
            |r| Some((r.u32() as usize, r.blob().to_vec())),
        )
    }

    fn silent_job<T>(
        &self,
        what: &str,
        write: impl FnOnce(&mut Writer),
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<T> {
        plain(what, self.talk(write, &mut |_| Vec::new(), read))
    }

    /// The settings an instance starts with (`selfhost/src/program/settings.hd`).
    pub(super) fn link_settings(&self) -> Vec<u8> {
        self.settings(self.run.gates.wasmtime, false, false)
    }

    fn settings(&self, wasmtime: bool, shares: bool, verify_hits: bool) -> Vec<u8> {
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
        base.u8(u8::from(gates.wasmtime_steps));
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
        w.u8(u8::from(wasmtime));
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
            self.run.gates.wasmtime_steps,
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
        let given = stage.run(job, &mut |request| {
            Question::read(request).map_or_default(|asked| self.worker_answer(asked))
        });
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

    /// Runs a coordinator job (`COORDINATOR_COLLECT` or `COORDINATOR_OWN_ROOTS`)
    /// on the run's single long-lived coordinator instance.
    pub(super) fn run_coordinator(&self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        let mut stage = (self.run.opt.coordinator.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .map_or_else(|| self.new_instance(), Ok)?;
        let given = stage.run(job, &mut |request| {
            Question::read(request).map_or_default(|asked| self.coordinator_answer(asked))
        });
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
        self.talk(write, &mut |asked| self.worker_answer(asked), read)
    }

    /// Runs a one-shot job on a warm worker instance with custom `answer`.
    pub(super) fn talk<T>(
        &self,
        write: impl FnOnce(&mut Writer),
        answer: &mut dyn FnMut(Question<'_>) -> Vec<u8>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> Result<Made<T>, String> {
        let mut stage = (self.run.opt.idle.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
            .map_or_else(|| self.new_instance(), Ok)?;
        let mut w = Writer::default();
        write(&mut w);
        let given = stage.run(w.bytes, &mut |request| {
            Question::read(request).map_or_default(&mut *answer)
        });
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
}
