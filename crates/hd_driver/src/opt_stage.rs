//! The optimizer's stage (#3384): the inliner, the cleanup of inlined copies
//! and instances, and the ownership passes, all written in hd
//! (`selfhost/src/program/job.hd` is the other side, and `opt_answers.rs`
//! what it asks).
//!
//! A job is one body in the TIR wire form; its result is the body the passes
//! made of it. The stage asks what only the build knows, once per distinct
//! type, place part, item and callee in an instance's life, as rustc's
//! queries are asked. Every answer is a pure query of this run's tables, so
//! a job gives the same body whichever instance takes it, and in any order.
//!
//! An answer never starts a job: a checked callee's guards are one scan of
//! its body and the rest are declarations and layouts. So jobs do not nest,
//! and no chain of calls in the input adds an instance or native stack.
//!
//! What an answer read of the program is recorded for the body being built
//! (`own::reuse`), so that a later build knows when to build it again. An
//! instance keeps the answer, so it also keeps the answer's note, and names
//! the notes a job used: their reads are recorded again for that job's body,
//! as rustc's queries replay a cached answer's edges.
//!
//! Every body the stage makes is verified before a Rust pass reads it.

use std::cell::Cell;
use std::sync::{Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{Hash128, NotImplemented, SliceSort as _, Stage, StageResult, WasmTarget};
use hd_opt::cleanup::Cleanup;
use hd_opt::inline::{CopyReads, OptEnv};
use hd_tir::ir::Body;
use hd_types::{Ty, TyList};

use super::Env;
use super::selfhost::{self, Front, Given};

/// What a job asks for (`pkg.program.job`).
const CLEAN: u8 = 0;
const INLINE_CALLS: u8 = 1;
pub(super) const OWN: u8 = 2;
pub(super) const KEPT: u8 = 3;
pub(super) const VERIFY: u8 = 4;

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
    notes: Vec<Note>,
}

/// What an answer read of the program. A job that uses a kept answer reads
/// it all again, as the one that asked did.
struct Note {
    /// The queries, each with its answer (`own::reuse`).
    asks: CopyReads,
    /// The items outside std whose bodies it looked up, which a dev build
    /// records by themselves (`super::own::reading`).
    bodies: Vec<hd_base::DefId>,
}

thread_local! {
    /// Whether this thread runs a job, whose answers may start no other.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

/// What the stage made of a job.
pub(super) enum Made<T> {
    Done(T),
    /// A pass refused the body.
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
    /// Cleans an inlined copy or an instance.
    ///
    /// # Errors
    /// The cleanup refused the body, the stage failed, or it gave a body
    /// that breaks an invariant its input held: each is a compiler bug.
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
        Ok(self.stage(body, job, |_| Some(()))?.0)
    }

    /// Copies each call of a small function in `body`, `args`' instance,
    /// into it.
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
        let told = |r: &mut Reader<'_>| {
            let mut n = || usize::try_from(r.u64()).ok();
            Some(super::InlineWork {
                preparations: n()?,
                simplified: n()?,
                rows: n()?,
                depth: n()?,
            })
        };
        let (hash, work) = self.stage(body, job, told)?;
        let mut counters = (self.run.counters.lock()).unwrap_or_else(PoisonError::into_inner);
        let total = &mut counters.inline_work;
        total.preparations += work.preparations;
        total.simplified += work.simplified;
        total.rows += work.rows;
        total.depth = total.depth.max(work.depth);
        Ok(hash)
    }

    /// Runs the job `write` makes of `body`'s wire form, and leaves its
    /// result in `body`: gives the result's hash and what `read` makes of
    /// the words after it.
    pub(super) fn stage<T>(
        &self,
        body: &mut Body,
        write: impl FnOnce(&mut Writer, &[u8]) -> Option<()>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<(Hash128, T)> {
        let (hash, made, told) = match self.staged(body, write, |r| {
            let (hash, bytes) = (r.hash(), r.blob());
            Some((hash, bytes.to_vec(), read(r)?))
        })? {
            Made::Done(done) => done,
            Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
        };
        *body = self
            .read_made(body, &made)
            .map_err(|e| self.failed(body, &e))?;
        Ok((hash, told))
    }

    /// The build's internal error for a stage that failed on `body`.
    fn failed(&self, body: &Body, why: &str) -> NotImplemented {
        let item = self.run.names().path(body.item);
        NotImplemented::bug(
            Stage::Collect,
            format!("the `opt` stage failed on {item}: {why}"),
        )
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

    /// Runs the job `write` makes of `body`'s wire form, and gives what
    /// `read` makes of its result. Cost: the wire form written and read once
    /// each way, the stage's passes, and the answers it has not had yet.
    pub(super) fn staged<T>(
        &self,
        body: &Body,
        write: impl FnOnce(&mut Writer, &[u8]) -> Option<()>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<Made<T>> {
        self.run_job(body, write, read)
            .map_err(|why| self.failed(body, &why))
    }

    fn run_job<T>(
        &self,
        body: &Body,
        write: impl FnOnce(&mut Writer, &[u8]) -> Option<()>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> Result<Made<T>, String> {
        let runner = selfhost::opt()?;
        if RUNNING.get() {
            return Err("an answer to the stage started another job".to_owned());
        }
        let (pool, paths, syms) = self.tables();
        let mut job = Writer::default();
        let input = hd_tir::wire::write_body(body, pool, paths, syms)
            .map_err(|why| format!("its body has no wire form: {why}"))?;
        write(&mut job, &input).ok_or("its job has no wire form")?;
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
            let note = (notes.get(r.u32() as usize)).ok_or("it names a note no answer had")?;
            self.reads_note(&note.asks);
            self.reads_bodies(&note.bodies);
        }
        idle().push(Instance { stage, notes });
        match r.u8() {
            // What an answer did not say, which no pass can go on without.
            0 => return Err(format!("it has no answer for {}", r.str())),
            1 => {}
            _ => return Ok(Made::Refused(r.str().to_owned())),
        }
        let done = read(&mut r).ok_or("its result does not read")?;
        if !r.ok() || !r.at_end() {
            return Err("its result does not read".to_owned());
        }
        Ok(Made::Done(done))
    }

    /// The body `bytes` hold, which a job made of `body`.
    fn read_made(&self, body: &Body, bytes: &[u8]) -> Result<Body, String> {
        let (pool, paths, syms) = self.tables();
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
        Ok(made)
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
    fn noted_answer(&self, request: &str, notes: &mut Vec<Note>) -> Vec<u8> {
        crate::work::stage_ask();
        self.reads_open();
        // A kept answer is the ownership view's, never a link's.
        let answer = self.owning(|| self.opt_answer(request));
        let mut bodies = super::own::peek_reads();
        bodies.retain(|&def| !self.run.is_std_def(def));
        bodies.sort_stable_by_key(|def| def.raw());
        bodies.dedup();
        let asks = self.reads_close();
        // What a summary decides holds for its job alone, so it needs no
        // note: the job's own frame took its reads in.
        let kind = request.split_once(' ').map_or(request, |(kind, _)| kind);
        let once =
            self.run.summarizes() && matches!(kind, "own_call" | "own_argument" | "own_fields");
        let none = once
            || (bodies.is_empty()
                && (asks.as_deref()).is_some_and(|r| Reader::new(r).count() == 0));
        let mut w = Writer::default();
        w.u32(if none {
            hd_tir::ir::NONE
        } else {
            hd_tir::ir::u32_of(notes.len())
        });
        if !none {
            notes.push(Note { asks, bodies });
        }
        w.bytes.extend(answer.unwrap_or_default());
        w.bytes
    }
}
