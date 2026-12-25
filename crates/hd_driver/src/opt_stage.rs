//! The optimizer's stage (#3384): the ported inliner, and the ported cleanup
//! of inlined copies and instances, run in place of `hd_opt`'s when
//! `HD_SELFHOST` names `opt` (`selfhost/src/program/job.hd` is the other
//! side, and `opt_answers.rs` what it asks).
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
use hd_opt::cleanup::{Cleanup, CleanupEnv};
use hd_opt::inline::{CopyReads, OptEnv};
use hd_tir::ir::Body;
use hd_types::{Ty, TyList};

use super::Env;
use super::selfhost::{self, Front, Given};

/// What a job asks for (`pkg.program.job`).
const CLEAN: u8 = 0;
const INLINE_CALLS: u8 = 1;
pub(super) const OWN: u8 = 2;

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
enum Made<T> {
    /// The body, its hash, and what the result says after it.
    Body(Box<Body>, Hash128, T),
    Declined(String),
    /// A pass refused the body, as a Rust pass may.
    Refused(String),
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

impl Env<'_> {
    /// `simplify_inlined` through the ported stage when it is selected and
    /// takes the body, else through the Rust passes.
    ///
    /// # Errors
    /// The cleanup's own refusal of a body, from either; or a compiler bug
    /// that no Rust pass may hide: the stage failed, or gave a body that
    /// breaks an invariant its input held.
    pub(super) fn clean(
        &self,
        body: &mut Body,
        cleanup: Cleanup,
        hash: Hash128,
    ) -> StageResult<Hash128> {
        let (instance, inlined, decided, clone_read) = match cleanup {
            Cleanup::Instance {
                inlined,
                decided,
                clone_read,
            } => (true, inlined, decided, clone_read),
            Cleanup::Copy { inlined } => (false, inlined, false, false),
        };
        let job = |w: &mut Writer, input: &[u8]| {
            w.u8(CLEAN);
            for on in [instance, inlined, decided, clone_read] {
                w.u8(u8::from(on));
            }
            w.hash(hash);
            w.blob(input);
            Some(())
        };
        if let Some((hash, ())) = self.stage(body, job, |_| Some(()))? {
            return Ok(hash);
        }
        self.simplify_inlined(body, cleanup, hash, &self.run.gates)
    }

    /// `hd_opt::inline::inline_calls` through the ported stage when it is
    /// selected and takes the body, else in Rust: each call of a small
    /// function in `body`, `args`' instance, copied into it.
    ///
    /// # Errors
    /// [`Self::clean`]'s.
    pub(super) fn inline(
        &self,
        body: &mut Body,
        args: TyList,
        hash: Hash128,
    ) -> StageResult<Hash128> {
        let job = |w: &mut Writer, input: &[u8]| {
            w.u8(INLINE_CALLS);
            w.hash(hash);
            w.blob(input);
            self.write_list(args, w)
        };
        Ok(match self.stage(body, job, |_| Some(()))? {
            Some((hash, ())) => hash,
            None => hd_opt::inline::inline_calls(self, body, args, hash),
        })
    }

    /// Runs the job `write` makes of `body`'s wire form when the stage is
    /// selected, and leaves its result in `body`: the result's hash and what
    /// `read` makes of the words after it, or `None` where the Rust passes
    /// run.
    pub(super) fn stage<T>(
        &self,
        body: &mut Body,
        write: impl FnOnce(&mut Writer, &[u8]) -> Option<()>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<Option<(Hash128, T)>> {
        let Some(runner) = selfhost::opt() else {
            return Ok(None);
        };
        let made = self.staged(runner, body, write, read).map_err(|why| {
            let item = self.run.names().path(body.item);
            let what = format!("the ported `opt` stage failed on {item}: {why}");
            NotImplemented::bug(Stage::Collect, what)
        })?;
        match made {
            Made::Body(made, hash, told) => {
                *body = *made;
                Ok(Some((hash, told)))
            }
            Made::Refused(why) => Err(NotImplemented::bug(Stage::Collect, why)),
            Made::Declined(why) => {
                hd_base::work::add(Counter::StageDeclined, 1);
                let mut all = DECLINED.lock().unwrap_or_else(PoisonError::into_inner);
                *all.entry(why).or_default() += 1;
                Ok(None)
            }
        }
    }

    /// The settings an instance starts with; `None` when a type the stage
    /// must know has no wire form.
    fn opt_settings(&self) -> Option<Vec<u8>> {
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
        self.known_names(&mut w)?;
        Some(w.bytes)
    }

    /// Runs one job. Cost: the body's wire form written and read once each
    /// way, the stage's passes, and the answers it has not had yet.
    fn staged<T>(
        &self,
        runner: &dyn selfhost::StageRunner,
        body: &Body,
        write: impl FnOnce(&mut Writer, &[u8]) -> Option<()>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> Result<Made<T>, String> {
        if RUNNING.get() {
            return Err("an answer to the stage started another job".to_owned());
        }
        let (pool, paths, syms) = self.tables();
        let mut job = Writer::default();
        let input = match hd_tir::wire::write_body(body, pool, paths, syms) {
            Ok(input) => input,
            Err(why) => return Ok(Made::Declined(format!("a body with no wire form: {why}"))),
        };
        if write(&mut job, &input).is_none() {
            return Ok(Made::Declined("a job with no wire form".to_owned()));
        }
        let idle = || (self.run.opt.idle.lock()).unwrap_or_else(PoisonError::into_inner);
        let taken = idle().pop();
        let Instance {
            mut stage,
            mut notes,
        } = match taken {
            Some(instance) => instance,
            None => Instance {
                stage: runner.opt(
                    self.opt_settings()
                        .ok_or("its settings have no wire form")?,
                )?,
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
        let told = read(&mut r).ok_or("its result does not read")?;
        if !r.ok() || !r.at_end() {
            return Err("its result does not read".to_owned());
        }
        let mut made =
            hd_tir::wire::read_body(bytes, pool, paths, syms).ok_or("its body does not read")?;
        // The ownership passes' output is held to its own rules after them.
        let checked = made.phase == hd_tir::ir::Phase::Checked;
        if checked && let Some((invariant, what)) = broken(&mut made) {
            // A body that came in broken is not the stage's doing.
            let before = broken(&mut body.clone()).is_some_and(|(first, _)| first == invariant);
            if !before {
                return Err(format!("invariant {invariant}: {what}"));
            }
        }
        // A type the inliner missed to substitute has no layout, so it would
        // fail far from here. One pass over each body, in a debug build.
        if cfg!(debug_assertions)
            && let Some(ty) = self.open_type(&made)
            && self.open_type(body).is_none()
        {
            let ty = hd_mono::shown_type(pool, self, ty);
            return Err(format!("it left the open type {ty} in a closed body"));
        }
        Ok(Made::Body(Box::new(made), hash, told))
    }

    /// The first open type `body` records, in its columns, then its records.
    fn open_type(&self, body: &Body) -> Option<Ty> {
        use hd_tir::ir::TypeWord;
        let columns = body.ty.iter().chain(&body.local_ty).copied();
        let mut all = columns.chain(body.consts.iter().map(|&(ty, _)| ty));
        let mut open = all.find(|&t| self.is_open(t));
        hd_tir::ir::record_type_words(body, &mut |at, word| {
            open = open.or_else(|| match word {
                TypeWord::Ty => Some(Ty(body.extra[at])).filter(|&t| self.is_open(t)),
                TypeWord::List => {
                    let list = self.run.pool.list_items(TyList(body.extra[at]));
                    list.iter().copied().find(|&t| self.is_open(t))
                }
            });
        });
        open
    }

    /// [`Self::opt_answer`] after the number of its note, or
    /// [`hd_tir::ir::NONE`] when it read nothing a later build must check.
    /// The questions are of the program or of declarations, never of a
    /// summary that depends on the component being built, so what one body's
    /// answer read is what the next body's would.
    fn noted_answer(&self, request: &str, notes: &mut Vec<CopyReads>) -> Vec<u8> {
        self.reads_open();
        // A kept answer is the ownership view's, never a link's.
        let answer = self.owning(|| self.opt_answer(request));
        let reads = self.reads_close();
        // One that holds for its job alone needs no note: the job's own
        // frame took its reads in.
        let once = [
            "own_item",
            "own_param",
            "own_cold",
            "own_binding",
            "own_call",
        ]
        .iter()
        .chain(&["own_argument", "own_fields", "own_receiver"])
        .any(|&kind| request.split_once(' ').is_some_and(|(k, _)| k == kind));
        let none = once || (reads.as_deref()).is_some_and(|r| Reader::new(r).count() == 0);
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
}
