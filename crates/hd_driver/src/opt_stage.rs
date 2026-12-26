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
//! An answer to a body's job never starts another: a checked callee's guards are one scan of
//! its body and the rest are declarations and layouts. So jobs do not nest,
//! and no chain of calls in the input adds an instance or native stack. The
//! one job whose answers own bodies is a collection's (`collect_stage.rs`).
//!
//! What an answer read of the program is recorded for the body being built
//! (`own::reuse`), so that a later build knows when to build it again. An
//! instance keeps the answer, so it also keeps the answer's note, and names
//! the notes a job used: their reads are recorded again for that job's body,
//! as rustc's queries replay a cached answer's edges.
//!
//! An instance and its driver name each type they told each other by its
//! place from then on (`hd_types::wire::Told`): a type nested `n` deep is
//! told once, where writing it in every message that names a part of it would
//! be quadratic in a nest.
//!
//! Every body the stage makes is verified before a Rust pass reads it.

use std::cell::Cell;
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{DefId, Hash128, NotImplemented, SliceSort as _, Stage, StageResult, WasmTarget};
use hd_opt::inline::CopyReads;
use hd_tir::ir::Body;
use hd_tir::own::Writes;
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{Ty, TyList};

use super::Env;
use super::own::walk::{self, Order};
use super::own::{Expanded, Node, note_reads, reuse};
use super::selfhost::{self, Front, Given};

/// What a job asks for (`pkg.program.job`).
const INSTANCE: u8 = 0;
pub(super) const OWN: u8 = 1;
const CALLEES: u8 = 2;
pub(super) const VERIFY: u8 = 3;
#[cfg(feature = "testing")]
pub(super) const PRICE: u8 = 4;
pub(super) const COLLECT: u8 = 5;
const EFFECTS: u8 = 6;
const WALK: u8 = 7;
const SITES: u8 = 9;
#[cfg(feature = "testing")]
pub(super) const CALLS: u8 = 8;
pub(super) const TABLES: u8 = 10;
pub(super) const WRITE: u8 = 11;
pub(super) const LAYOUTS: u8 = 12;
const TYPES: u8 = 13;

/// Of each declaration asked about, the keys that its row requires; and each
/// type asked about, closed ([`Env::told_types`]).
type TypeAnswers = (Vec<Vec<Ty>>, Vec<Option<Ty>>);

/// Which traversal every caller of an instance shares, whose hooks the stage
/// copies into it first.
#[derive(Clone, Copy)]
pub(super) enum Shared {
    None = 0,
    Walk = 1,
    Build = 2,
}

/// What an instance's job starts from.
pub(super) struct Start<'a> {
    /// The body as checked or generated, over its item's own parameters, and
    /// its hash.
    pub(super) body: &'a Body,
    pub(super) hash: Hash128,
    /// Whether the job holds the body. Else the stage asks for its item's
    /// once, and keeps it for the item's other instances.
    pub(super) given: bool,
    /// Whether the generator made the body, so its places are not rooted at
    /// their locals yet.
    pub(super) rooted: bool,
    /// Whether its own calls of `Structure` are the compiler's walk.
    pub(super) walks: bool,
    pub(super) shared: Shared,
}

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
    notes: Vec<Arc<Note>>,
    /// The types it was told or told of, as `Build.told` keeps them.
    told: Told,
}

/// One message to an instance: its words, and the types it names, which the
/// instance has once it read them.
pub(super) struct Message<'t> {
    words: Writer,
    told: &'t mut Told,
}

impl<'t> Message<'t> {
    pub(super) fn new(told: &'t mut Told) -> Self {
        Message {
            words: Writer::default(),
            told,
        }
    }

    /// Writes the tables [`Env::blank`] began for this message.
    pub(super) fn tell(&mut self, (tables, made): (Vec<u8>, Vec<Ty>)) {
        self.words.bytes.extend(tables);
        self.told.learn(&made);
    }

    /// Its bytes.
    pub(super) fn finish(self) -> Vec<u8> {
        self.words.bytes
    }
}

impl std::ops::Deref for Message<'_> {
    type Target = Writer;

    fn deref(&self) -> &Writer {
        &self.words
    }
}

impl std::ops::DerefMut for Message<'_> {
    fn deref_mut(&mut self) -> &mut Writer {
        &mut self.words
    }
}

/// What answers a job's question, with the notes and the types its
/// instance keeps.
type Answer<'a> = dyn FnMut(&str, &mut Vec<Arc<Note>>, &mut Told) -> Vec<u8> + 'a;

/// What an answer read of the program. A job that uses a kept answer reads
/// it all again, as the one that asked did.
pub(super) struct Note {
    /// The queries, each with its answer (`own::reuse`).
    asks: CopyReads,
    /// The items outside std whose bodies it looked up, which a dev build
    /// records by themselves (`super::own::reading`).
    bodies: Vec<hd_base::DefId>,
}

impl Note {
    /// Has the recording that runs on this thread read what the answer did.
    pub(super) fn read(&self) {
        reuse::absorb(self.asks.as_deref());
        note_reads(&self.bodies);
    }
}

/// Which answers a job notes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Notes {
    /// Those a later job may use. The frame around the job reads the others.
    Kept,
    /// All, since the job's result tells what each part of it read.
    All,
}

thread_local! {
    /// Whether this thread runs a body's job, whose answers may start no
    /// other.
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

/// What job `made` gave, which asked about `what` and no one body.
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
    /// The folds and inlining a body takes before the ownership passes, for
    /// an item's own body and for one instance's (`ProgramEnv::instance_body`)
    /// alike, in the order `pkg.opt.stage` gives. The stage makes the
    /// instance too, from `start`.
    /// The result's hash: the fold is a function of the bodies it reads, whose
    /// hashes go into it, and of the pipeline, whose hash every code key
    /// carries. With it, what the walk reads of the result.
    ///
    /// # Errors
    /// A pass refused the body, the stage failed, or it gave a body that
    /// breaks an invariant its input held: each is a compiler bug.
    pub(super) fn fold_and_inline(
        &self,
        (def, args): Node,
        start: &Start<'_>,
    ) -> StageResult<Expanded> {
        let job = |body: &Body, w: &mut Message<'_>| {
            let bit = |on: bool, bit: u8| if on { bit } else { 0 };
            w.u8(INSTANCE);
            w.u8(bit(args != TyList::EMPTY, 1)
                | bit(start.given, 2)
                | bit(start.rooted, 4)
                | bit(start.walks, 8));
            w.u8(start.shared as u8);
            if start.given {
                w.hash(start.hash);
                self.tell_body(body, w)?;
            }
            (self.write_node((def, args), w))
                .ok_or_else(|| "its arguments have no wire form".to_owned())
        };
        let read = |r: &mut Reader<'_>, told: &mut Told| {
            let (pool, paths, syms) = self.tables();
            let hash = r.hash();
            let made = hd_tir::wire::read_told_body(r, pool, paths, syms, told)?;
            let lifted: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
            let mut n = || usize::try_from(r.u64()).ok();
            let work = super::InlineWork {
                preparations: n()?,
                simplified: n()?,
                rows: n()?,
                depth: n()?,
            };
            let t = self.read_told(r, told)?;
            Some((hash, made, lifted, work, walk::Facts::read(r, &t)?))
        };
        let (hash, made, lifted, work, facts) = match self.staged(start.body, job, read)? {
            Made::Done(done) => done,
            Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
        };
        let body =
            (self.checked_made(start.body, made)).map_err(|e| self.failed(start.body, &e))?;
        hd_base::stage_log::made();
        if !lifted.is_empty() && !self.run.host.render_tir.is_empty() {
            super::lock(&self.run.lifted).insert((def, args), lifted);
        }
        let mut counters = (self.run.counters.lock()).unwrap_or_else(PoisonError::into_inner);
        let total = &mut counters.inline_work;
        total.preparations += work.preparations;
        total.simplified += work.simplified;
        total.rows += work.rows;
        total.depth = total.depth.max(work.depth);
        Ok(Expanded { body, hash, facts })
    }

    /// The digest of what every call below `node` does, which the inliner
    /// reads of its callees (`pkg.program.effects`): a function of the
    /// program, as a query of rustc's is, never of the walk's timing.
    /// Cost: a lookup, but for the first instance to reach a callee, whose
    /// job reads each body below it that none has read yet.
    pub(super) fn effects_digest(&self, node: Node) -> StageResult<Hash128> {
        if let Some(found) = (self.run.summaries.as_ref()).and_then(|all| all.effects_of(node)) {
            return Ok(super::own::effects_digest(&found));
        }
        let ask = |w: &mut Message<'_>| {
            w.u8(EFFECTS);
            (self.write_node(node, w)).ok_or_else(|| "an instance has no wire form".to_owned())
        };
        self.plain_job("the effects", ask, |r| Some(r.hash()))
    }

    /// What each body of a release walk writes, and the order to own them
    /// in. A body is named by its place in `walked`; one there with no body
    /// may write anything, and calls nothing. A callee that is not there was
    /// owned before. Cost: linear in the calls (`pkg.program.walk`).
    pub(super) fn ordered(&self, walked: &[(Node, super::own::Walked)]) -> StageResult<Order> {
        let place: hd_base::HashMap<Node, u32> =
            (0..).zip(walked).map(|(k, (n, _))| (*n, k)).collect();
        let facts = || {
            (walked.iter()).map(|(_, made)| match made {
                Ok(Some((.., facts))) => Some(facts),
                _ => None,
            })
        };
        let ask = |w: &mut Message<'_>| {
            w.u8(WALK);
            w.len_of(walked);
            for facts in facts() {
                let Some(equation) = facts.and_then(|facts| facts.equation.as_ref()) else {
                    walk::put_writes(w, Writes::EXTERNAL);
                    w.u32(0);
                    continue;
                };
                walk::put_writes(w, equation.direct);
                w.len_of(&equation.calls);
                for (callee, transfer) in &equation.calls {
                    let known = place.get(callee).copied();
                    w.u32(known.unwrap_or(hd_tir::ir::NONE));
                    if known.is_none() {
                        walk::put_writes(w, self.memory_of(*callee));
                    }
                    w.len_of(transfer);
                    for &word in transfer {
                        w.u32(word);
                    }
                }
            }
            for facts in facts() {
                let callees = facts.map_or(&[][..], |facts| &facts.callees);
                let among: Vec<u32> = callees
                    .iter()
                    .filter_map(|n| place.get(n).copied())
                    .collect();
                w.len_of(&among);
                for k in among {
                    w.u32(k);
                }
            }
            Ok(())
        };
        self.plain_job("the order of a walk", ask, |r| Order::read(r, walked.len()))
    }

    /// The instances whose bodies the calls of `bodies` run.
    pub(super) fn callees_of(&self, bodies: &[Body]) -> StageResult<Vec<Node>> {
        let ask = |w: &mut Message<'_>| {
            w.u8(CALLEES);
            w.len_of(bodies);
            (bodies.iter()).try_for_each(|body| self.tell_body(body, w))
        };
        let facts = self.told_job("the callees of a body", ask, |r, told| {
            let t = self.read_told(r, told)?;
            walk::Facts::read(r, &t)
        })?;
        Ok(facts.callees)
    }

    /// What each callee of some bodies does (`super::own::sites`). `read` has
    /// the notes that the result names, since no frame reads them for it.
    pub(super) fn sites_job<T>(
        &self,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        read: impl FnOnce(&mut Reader<'_>, &[Arc<Note>]) -> Option<T>,
    ) -> StageResult<T> {
        let ask = |w: &mut Message<'_>| {
            w.u8(SITES);
            write(w)
        };
        let made = self.run_job(ask, Notes::All, |r, _, notes| read(r, notes));
        plain("the calls of a body", made)
    }

    /// The keys that `defs`' rows require, and each of `types` with its
    /// projections and hidden types replaced; `None` for one the program does
    /// not settle (`pkg.program.job.Stage.type_answers`).
    pub(super) fn told_types(&self, defs: &[DefId], types: &[Ty]) -> StageResult<TypeAnswers> {
        let ask = |w: &mut Message<'_>| {
            w.u8(TYPES);
            let named = self.rows(w, |rows| {
                rows.count(defs.len());
                for &def in defs {
                    rows.def(def);
                }
                rows.count(types.len());
                types.iter().try_for_each(|&t| rows.ty(t))
            });
            named.ok_or_else(|| "a type has no wire form".to_owned())
        };
        self.told_job("the types of a program", ask, |r, told| {
            let t = self.read_told(r, told)?;
            let keys = defs
                .iter()
                .map(|_| (0..r.u32()).map(|_| t.ty(r.u32())).collect())
                .collect::<Option<_>>()?;
            Some((keys, types.iter().map(|_| t.ty(r.u32())).collect()))
        })
    }

    /// Runs a job that is about no one body, whose result names no type.
    fn plain_job<T>(
        &self,
        what: &str,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<T> {
        self.told_job(what, write, |r, _| read(r))
    }

    /// Runs a job that is about no one body.
    fn told_job<T>(
        &self,
        what: &str,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        read: impl FnOnce(&mut Reader<'_>, &mut Told) -> Option<T>,
    ) -> StageResult<T> {
        plain(
            what,
            self.run_job(write, Notes::Kept, |r, told, _| read(r, told)),
        )
    }

    /// Writes `body` into a message.
    pub(super) fn tell_body(&self, body: &Body, w: &mut Message<'_>) -> Result<(), String> {
        let (pool, paths, syms) = self.tables();
        hd_tir::wire::tell_body(body, pool, paths, syms, w.told, &mut w.words)
            .map_err(|why| format!("its body has no wire form: {why}"))
    }

    /// Reads the tables of a message from the stage.
    pub(super) fn read_told(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Tables> {
        let (pool, paths, syms) = self.tables();
        Tables::read_told(r, pool, paths, syms, told)
    }

    /// Tables for `w`, which [`Message::tell`] writes into it.
    pub(super) fn blank<'a>(&'a self, w: &'a Message<'_>) -> TableWriter<'a> {
        let (pool, paths, syms) = self.tables();
        TableWriter::new(pool, paths, syms).telling(w.told)
    }

    /// The build's internal error for a stage that failed on `body`.
    pub(super) fn failed(&self, body: &Body, why: &str) -> NotImplemented {
        let item = self.run.names().path(body.item);
        NotImplemented::bug(
            Stage::Collect,
            format!("the `opt` stage failed on {item}: {why}"),
        )
    }

    /// The settings an instance starts with, and the types they tell; `None` when a type the stage
    /// must know has no wire form.
    pub(super) fn opt_settings(&self) -> Option<(Vec<u8>, Told)> {
        let gates = &self.run.gates;
        let knobs = self.run.planner.knobs;
        let mut told = Told::default();
        let mut w = Message::new(&mut told);
        w.u8(u8::from(self.run.pool.target() == WasmTarget::Wasm64));
        w.u8(u8::from(self.run.summarizes()));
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
        let words = w.finish();
        Some((words, told))
    }

    /// Runs the job `write` makes of `body`, and gives what `read` makes of
    /// its result. Cost: the wire form written and read once each way, the
    /// stage's passes, and the answers it has not had yet.
    pub(super) fn staged<T>(
        &self,
        body: &Body,
        write: impl FnOnce(&Body, &mut Message<'_>) -> Result<(), String>,
        read: impl FnOnce(&mut Reader<'_>, &mut Told) -> Option<T>,
    ) -> StageResult<Made<T>> {
        self.run_job(|w| write(body, w), Notes::Kept, |r, told, _| read(r, told))
            .map_err(|why| self.failed(body, &why))
    }

    fn run_job<T>(
        &self,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        which: Notes,
        read: impl FnOnce(&mut Reader<'_>, &mut Told, &[Arc<Note>]) -> Option<T>,
    ) -> Result<Made<T>, String> {
        if RUNNING.get() {
            return Err("an answer to the stage started another job".to_owned());
        }
        RUNNING.set(true);
        let made = self.talk(
            write,
            &mut |request, notes, told| self.noted_answer(request, which, notes, told),
            read,
        );
        RUNNING.set(false);
        made
    }

    /// Runs the job `write` writes, whose questions `answer` answers with
    /// the notes its instance keeps, and gives what `read` makes of its
    /// result.
    ///
    /// An instance that does not finish a job is not used again: it may have
    /// stopped before it read all it was told.
    pub(super) fn talk<T>(
        &self,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        answer: &mut Answer<'_>,
        read: impl FnOnce(&mut Reader<'_>, &mut Told, &[Arc<Note>]) -> Option<T>,
    ) -> Result<Made<T>, String> {
        let runner = selfhost::opt()?;
        let idle = || (self.run.opt.idle.lock()).unwrap_or_else(PoisonError::into_inner);
        let taken = idle().pop();
        let mut instance = if let Some(instance) = taken {
            instance
        } else {
            let (settings, told) = (self.opt_settings()).ok_or("its settings have no wire form")?;
            Instance {
                stage: runner.opt(settings)?,
                notes: Vec::new(),
                told,
            }
        };
        let Instance { stage, notes, told } = &mut instance;
        let mut job = Message::new(told);
        write(&mut job)?;
        let words = job.finish();
        let given = stage.run(words, Given::Unit(Box::default()), &mut |request| {
            answer(&String::from_utf8_lossy(request), notes, told)
        });
        let Given::Unit(columns) = given? else {
            // ruled out: a job's columns stay the kind it was given.
            return Err("a body's job gave a file".to_owned());
        };
        hd_base::work::add(Counter::StageCalls, 1);
        hd_base::work::add(Counter::StageOptJobs, 1);
        let [result, ..] = *columns;
        let result = result.ok_or("the stage gave no column 1")?;
        let mut r = Reader::new(&result);
        // The notes of the answers this job read, new and kept.
        for _ in 0..r.count() {
            let note = (notes.get(r.u32() as usize)).ok_or("it names a note no answer had")?;
            note.read();
        }
        match r.u8() {
            // What an answer did not say, which no pass can go on without.
            0 => return Err(format!("it has no answer for {}", r.str())),
            1 => {}
            _ => return Ok(Made::Refused(r.str().to_owned())),
        }
        let done = read(&mut r, told, notes).ok_or("its result does not read")?;
        if !r.ok() || !r.at_end() {
            return Err("its result does not read".to_owned());
        }
        idle().push(instance);
        Ok(Made::Done(done))
    }

    /// `made`, which a job made of `body`, once it holds as a body.
    pub(super) fn checked_made(&self, body: &Body, mut made: Body) -> Result<Body, String> {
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
            let ty = hd_mono::shown_type(&self.run.pool, self, ty);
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

    /// [`Self::opt_answer`] after its note ([`Self::noted`]). The questions
    /// are of the program and of declarations, so what one body's answer read
    /// is what the next body's would. Several summaries have a note each
    /// ([`Self::summaries_answer`]).
    pub(super) fn noted_answer(
        &self,
        request: &str,
        which: Notes,
        notes: &mut Vec<Arc<Note>>,
        told: &mut Told,
    ) -> Vec<u8> {
        crate::work::stage_ask();
        if let Some(words) = request.strip_prefix("own_summaries ") {
            let mut w = Writer::default();
            w.u32(hd_tir::ir::NONE);
            let answer = self.summaries_answer(words, which, notes, told);
            w.bytes.extend(answer.unwrap_or_default());
            return w.bytes;
        }
        self.noted(notes, || {
            let answer = self.opt_answer(request, told);
            (answer.unwrap_or_default(), true)
        })
    }

    /// The answer `make` gives after the number of its note, or
    /// [`hd_tir::ir::NONE`] when it read nothing a later build must check, or
    /// when `make` says that the stage does not keep it.
    pub(super) fn noted(
        &self,
        notes: &mut Vec<Arc<Note>>,
        make: impl FnOnce() -> (Vec<u8>, bool),
    ) -> Vec<u8> {
        reuse::open_frame();
        let (answer, kept) = make();
        let mut bodies = super::own::peek_reads();
        bodies.retain(|&def| !self.run.is_std_def(def));
        bodies.sort_stable_by_key(|def| def.raw());
        bodies.dedup();
        let asks = self.run.close_frame(self.p).map(Into::into);
        let read = || {
            let asked = |r: &[u8]| Reader::new(r).count() != 0;
            !bodies.is_empty() || asks.as_deref().is_none_or(asked)
        };
        let mut w = Writer::default();
        if kept && read() {
            w.u32(hd_tir::ir::u32_of(notes.len()));
            notes.push(Arc::new(Note { asks, bodies }));
        } else {
            w.u32(hd_tir::ir::NONE);
        }
        w.bytes.extend(answer);
        w.bytes
    }
}
