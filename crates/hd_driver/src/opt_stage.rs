//! The optimizer's stage (#3384): the ported cleanup of inlined copies and
//! instances, run in place of `hd_opt::cleanup` when `HD_SELFHOST` names
//! `opt` (`selfhost/src/program/job.hd` is the other side).
//!
//! A job is one body in the TIR wire form; its result is the body the passes
//! made of it. The stage asks what only the build knows, once per distinct
//! type, place part, item and callee in an instance's life, as rustc's
//! queries are asked. Every answer is a pure query of this run's tables, so
//! a job gives the same body whichever instance takes it, and in any order.
//!
//! An answer never starts a job: a checked callee's guards are one scan of
//! its body and the rest are declarations and layouts. So jobs do not nest,
//! and no chain of calls in the input adds an instance or native stack. What
//! would need another body's result declines the job instead.
//!
//! What an answer read of the program is recorded for the body being built
//! (`own::reuse`), so that a later build knows when to build it again. An
//! instance keeps the answer, so it also keeps the answer's note, and names
//! the notes a job used: their reads are recorded again for that job's body,
//! as rustc's queries replay a cached answer's edges.
//!
//! Every body the stage makes is verified before a Rust pass reads it.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{Hash128, NotImplemented, Stage, StageResult, WasmTarget};
use hd_mono::ProgramEnv;
use hd_opt::cleanup::{Cleanup, CleanupEnv};
use hd_opt::inline::{CopyReads, OptEnv};
use hd_tir::ir::{Body, Callee, ChoiceKind};
use hd_tir::own::{CallMemory, OwnCx, Tri};
use hd_types::Ty;
use hd_types::wire::{TableWriter, Tables};

use super::Env;
use super::selfhost::{self, Front, Given};

/// The instances of one run, each kept between jobs with what it was told.
/// One is taken per running job, so there are as many as threads that
/// cleaned a body at once.
#[derive(Default)]
pub(crate) struct Instances {
    idle: Mutex<Vec<Instance>>,
}

struct Instance {
    stage: Box<dyn Front>,
    /// What each noted answer read, by its number.
    notes: Vec<CopyReads>,
}

thread_local! {
    /// Whether this thread runs a job, whose answers may start no other.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

/// The jobs declined in this process, by reason, while work is counted.
static DECLINED: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// The declined jobs so far, by reason.
#[must_use]
pub fn declined() -> BTreeMap<String, u64> {
    (DECLINED.lock().unwrap_or_else(PoisonError::into_inner)).clone()
}

/// What the stage made of a body.
enum Made {
    Body(Box<Body>, Hash128),
    Declined(String),
    /// A pass refused the body, as a Rust pass may.
    Refused(String),
}

fn flags(bits: &[bool]) -> u32 {
    (bits.iter().enumerate()).fold(0, |all, (k, &on)| all | (u32::from(on) << k))
}

/// The first invariant a body between the inliner and the ownership passes
/// breaks. Its anchors, which an inlined copy has and a checked body does
/// not, are one per instruction, and stand aside for the verifier, whose
/// rule is a checked body's.
fn broken(body: &mut Body) -> Option<(u8, String)> {
    if !body.anchors.is_empty() && body.anchors.len() != body.len() {
        return Some((22, "its anchors are not one per instruction".to_owned()));
    }
    let anchors = std::mem::take(&mut body.anchors);
    let first = hd_tir::ir::verify(body).into_iter().next();
    body.anchors = anchors;
    first.map(|e| (e.invariant, e.what))
}

/// The bytes a request's hexadecimal digits spell.
fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return None;
    };
    (pairs.iter())
        .map(|&[high, low]| Some(digit(high)? * 16 + digit(low)?))
        .collect()
}

impl Env<'_> {
    /// `simplify_inlined` through the ported stage when it is selected and
    /// takes the body, else through the Rust passes.
    ///
    /// # Errors
    /// The cleanup's own refusal of a body, from either.
    ///
    /// # Panics
    /// When the stage fails, or gives a body that breaks an invariant its
    /// input held: a compiler bug that no Rust pass may hide.
    pub(super) fn clean(
        &self,
        body: &mut Body,
        cleanup: Cleanup,
        hash: Hash128,
    ) -> StageResult<Hash128> {
        if let Some(runner) = selfhost::opt() {
            let made = self
                .cleaned(runner, body, cleanup, hash)
                .unwrap_or_else(|why| {
                    let item = self.run.names().path(body.item);
                    panic!("the ported `opt` stage failed on {item}: {why}")
                });
            match made {
                Made::Body(made, hash) => {
                    *body = *made;
                    return Ok(hash);
                }
                Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
                Made::Declined(why) => {
                    hd_base::work::add(Counter::StageDeclined, 1);
                    let mut all = DECLINED.lock().unwrap_or_else(PoisonError::into_inner);
                    *all.entry(why).or_default() += 1;
                }
            }
        }
        self.simplify_inlined(body, cleanup, hash, &self.run.gates)
    }

    /// The settings an instance starts with.
    fn opt_settings(&self) -> Vec<u8> {
        let gates = &self.run.gates;
        let knobs = self.run.planner.knobs;
        let mut w = Writer::default();
        w.u8(u8::from(self.run.pool.target() == WasmTarget::Wasm64));
        w.u8(u8::from(
            self.run.build_profile == hd_base::BuildProfile::Release,
        ));
        w.u8(u8::from(gates.checked()));
        w.u8(u8::from(gates.verifies()));
        w.u32(self.run.planner.flags);
        w.u32(knobs.max_insts);
        w.u32(knobs.max_depth);
        w.u32(knobs.cold_spill as u32);
        w.bytes
    }

    /// Runs one job. Cost: the body's wire form written and read once each
    /// way, the stage's passes, and the answers it has not had yet.
    fn cleaned(
        &self,
        runner: &dyn selfhost::StageRunner,
        body: &Body,
        cleanup: Cleanup,
        hash: Hash128,
    ) -> Result<Made, String> {
        if RUNNING.get() {
            return Err("an answer to the stage started another job".to_owned());
        }
        let (pool, paths, syms) = self.tables();
        let Ok(input) = hd_tir::wire::write_body(body, pool, paths, syms) else {
            return Ok(Made::Declined("a body with no wire form".to_owned()));
        };
        let (instance, inlined, decided, clone_read) = match cleanup {
            Cleanup::Instance {
                inlined,
                decided,
                clone_read,
            } => (true, inlined, decided, clone_read),
            Cleanup::Copy { inlined } => (false, inlined, false, false),
        };
        let mut job = Writer::default();
        for on in [instance, inlined, decided, clone_read] {
            job.u8(u8::from(on));
        }
        job.hash(hash);
        job.blob(&input);
        let idle = || (self.run.opt.idle.lock()).unwrap_or_else(PoisonError::into_inner);
        let taken = idle().pop();
        let Instance {
            mut stage,
            mut notes,
        } = match taken {
            Some(instance) => instance,
            None => Instance {
                stage: runner.opt(self.opt_settings())?,
                notes: Vec::new(),
            },
        };
        RUNNING.set(true);
        let given = stage.run(job.bytes, Given::Unit(Box::default()), &mut |request| {
            self.noted_answer(request, &mut notes)
        });
        RUNNING.set(false);
        let Given::Unit(columns) = given? else {
            // ruled out: a job's columns stay the kind it was given.
            return Err("a body's job gave a file".to_owned());
        };
        hd_base::work::add(Counter::StageCalls, 1);
        let [result, ..] = *columns;
        let result = result.ok_or("the stage gave no column 1")?;
        let mut r = Reader::new(&result);
        // The notes of the answers this job read, new and kept.
        for _ in 0..r.count() {
            let reads = (notes.get(r.u32() as usize)).ok_or("it names a note no answer had")?;
            self.reads_note(reads);
        }
        idle().push(Instance { stage, notes });
        match r.u8() {
            0 => return Ok(Made::Declined(r.str().to_owned())),
            1 => {}
            _ => return Ok(Made::Refused(r.str().to_owned())),
        }
        let hash = r.hash();
        let bytes = r.blob();
        if !r.ok() || !r.at_end() {
            return Err("its result does not read".to_owned());
        }
        let mut made =
            hd_tir::wire::read_body(bytes, pool, paths, syms).ok_or("its body does not read")?;
        if let Some((invariant, what)) = broken(&mut made) {
            // A body that came in broken is not the stage's doing.
            let before = broken(&mut body.clone()).is_some_and(|(first, _)| first == invariant);
            if !before {
                return Err(format!("invariant {invariant}: {what}"));
            }
        }
        Ok(Made::Body(Box::new(made), hash))
    }

    /// [`Self::opt_answer`] after the number of its note, or
    /// [`hd_tir::ir::NONE`] when it read nothing a later build must check.
    /// The questions are of the program or of declarations, never of a
    /// summary that depends on the component being built, so what one body's
    /// answer read is what the next body's would.
    fn noted_answer(&self, request: &str, notes: &mut Vec<CopyReads>) -> Vec<u8> {
        self.reads_open();
        let answer = self.opt_answer(request);
        let reads = self.reads_close();
        let none = (reads.as_deref()).is_some_and(|r| Reader::new(r).count() == 0);
        let mut w = Writer::default();
        w.u32(if none {
            hd_tir::ir::NONE
        } else {
            hd_tir::ir::u32_of(notes.len())
        });
        if !none {
            notes.push(reads);
        }
        w.bytes.extend(answer.unwrap_or_default());
        w.bytes
    }

    /// The answer to a request of the stage, a kind and the hexadecimal of
    /// its tables and words; `None` for one that does not read, which the
    /// stage takes as an answer that does not.
    fn opt_answer(&self, request: &str) -> Option<Vec<u8>> {
        let (kind, words) = request.split_once(' ')?;
        let bytes = unhex(words)?;
        let (pool, paths, syms) = self.tables();
        let r = &mut Reader::new(&bytes);
        let t = Tables::read(r, pool, paths, syms)?;
        let mut w = Writer::default();
        match kind {
            "type" => self.type_facts(t.ty(r.u32())?, &mut w),
            "part" => {
                let ty = t.ty(r.u32())?;
                let variant = Some(r.u32()).filter(|&v| v != hd_tir::ir::NONE);
                let found = self.field_part(ty, variant, r.u32());
                w.u8(u8::from(found.is_some()));
                if let Some(ty) = found {
                    let mut tables = TableWriter::new(pool, paths, syms);
                    let row = tables.ty(ty).ok()?;
                    tables.write(&mut w);
                    w.u32(row);
                }
            }
            "item" => self.item_facts(t.def(r.u32())?, &mut w),
            "call" => self.call_facts(&read_callee(r, &t)?, &mut w)?,
            "buffer" => {
                let mut tables = TableWriter::new(pool, paths, syms);
                let row = tables.def(self.run.known.buffer);
                tables.write(&mut w);
                w.u32(row);
            }
            _ => return None,
        }
        r.ok().then_some(w.bytes)
    }

    fn type_facts(&self, ty: Ty, w: &mut Writer) {
        w.u32(flags(&[
            self.holds_drop(ty) != Tri::No,
            OwnCx::counted(self, ty),
            OwnCx::copies(self, ty) == Tri::Yes,
            self.is_open(ty),
            OwnCx::tracked(self, ty),
            !self.is_open(ty) && self.own_drop(ty) != Tri::No,
        ]));
        let variants = OptEnv::logical_variants(self, ty).and_then(|n| u32::try_from(n).ok());
        w.u8(u8::from(variants.is_some()));
        if let Some(n) = variants {
            w.u32(n);
        }
        let shape = self.lane_shape(ty);
        w.u8(u8::from(shape.is_some()));
        if let Some(s) = shape {
            w.u8(s.lane as u8);
            w.u32(s.lanes);
            w.u8(u8::from(s.mask));
        }
    }

    fn item_facts(&self, def: hd_base::DefId, w: &mut Writer) {
        w.u32(flags(&[
            self.returns_guard(def),
            self.facts_factory(def),
            self.reads_fact(def),
            self.frees(def),
            self.generated_structure_handle(def).is_some(),
        ]));
        let name = ProgramEnv::intrinsic(self, def);
        w.u8(u8::from(name.is_some()));
        if let Some(name) = name {
            w.str(&name);
        }
    }

    fn call_facts(&self, callee: &Callee, w: &mut Writer) -> Option<()> {
        w.u8(u8::from(self.declared_write(callee)));
        let (kind, k) = match self.call_memory(callee) {
            CallMemory::None => (0, 0),
            CallMemory::Allocate => (1, 0),
            CallMemory::Derive(k) => (2, k),
            CallMemory::Write(k) => (3, k),
            CallMemory::Load(k) => (4, k),
            CallMemory::Address(k) => (5, k),
        };
        w.u8(kind);
        w.u8(k);
        let target = OptEnv::impl_target(self, callee);
        w.u8(u8::from(target.is_some()));
        if let Some((def, args)) = target {
            let (pool, paths, syms) = self.tables();
            let mut tables = TableWriter::new(pool, paths, syms);
            let row = tables.def(def);
            let list = tables.list(args).ok()?;
            tables.write(w);
            w.u32(row);
            w.u32(list);
        }
        Some(())
    }
}

/// A callee, as `Build.callee_words` writes one.
fn read_callee(r: &mut Reader<'_>, t: &Tables) -> Option<Callee> {
    if r.u32() == 0 {
        return Some(Callee::Item {
            def: t.def(r.u32())?,
            targs: t.list(r.u32())?,
        });
    }
    let trait_ = t.def(r.u32())?;
    let method = t.def(r.u32())?;
    let self_ty = t.ty(r.u32())?;
    let targs = t.list(r.u32())?;
    let kind = match r.u32() {
        0 => ChoiceKind::Impl,
        1 => ChoiceKind::Bound,
        2 => ChoiceKind::TraitValue,
        3 => ChoiceKind::Builtin,
        _ => return None,
    };
    let value = r.u32();
    let value = if matches!(kind, ChoiceKind::Impl | ChoiceKind::TraitValue) {
        t.def_or_none(value)?.raw()
    } else {
        value
    };
    Some(Callee::TraitMethod {
        trait_,
        method,
        self_ty,
        targs,
        choice: (kind, value),
    })
}
