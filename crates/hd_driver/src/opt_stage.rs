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
//! An answer starts with what it read of the program (`own::reads`), so that a
//! later build knows when to build again what used it. An instance keeps the
//! answer and those reads with it, and a job's result starts with the reads of
//! all the answers it used, new and kept, as rustc's queries replay a cached
//! answer's edges.
//!
//! An instance and its driver name each type they told each other by its
//! place from then on (`hd_types::wire::Told`): a type nested `n` deep is
//! told once, where writing it in every message that names a part of it would
//! be quadratic in a nest.
//!
//! Every body the stage makes is verified before a Rust pass reads it.

use std::cell::Cell;
use std::sync::{Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{DefId, Hash128, NotImplemented, Stage, StageResult, WasmTarget};
use hd_tir::Body;
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{Ty, TyList};

use super::Env;
use super::own::reads::Reads;
use super::own::walk;
use super::own::{Expanded, Node};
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
pub(super) const WALK: u8 = 7;
const SITES: u8 = 9;
/// What a [`SITES`] job asks of the calls: which arguments they keep, or what
/// a receiver that stays open takes with a count.
const KEEPS: u8 = 0;
const OPEN: u8 = 1;
#[cfg(feature = "testing")]
pub(super) const CALLS: u8 = 8;
pub(super) const TABLES: u8 = 10;
pub(super) const WRITE: u8 = 11;
#[cfg(feature = "fixtures")]
pub(super) const LAYOUTS: u8 = 12;
const KEYS: u8 = 13;
const RUNTIME: u8 = 14;
const FINGERPRINTS: u8 = 15;
const DEEP: u8 = 16;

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
    /// Those that run walks, one for each at once. A walk waits while the
    /// bodies it names are worked, and reads nothing of the program: one of
    /// `idle` would keep what it was told of it from those bodies' jobs.
    pub(super) walkers: Mutex<Vec<Instance>>,
}

pub(super) struct Instance {
    stage: Box<dyn Front>,
    /// The types it was told or told of, as `Build.told` keeps them.
    told: Told,
}

/// One message to an instance: its words, and the types it names, which the
/// instance has once it read them.
pub(super) struct Message<'t> {
    words: Writer,
    told: &'t mut Told,
    /// What the answer that it is read of the program.
    pub(super) reads: Reads,
}

impl<'t> Message<'t> {
    pub(super) fn new(told: &'t mut Told) -> Self {
        Message {
            words: Writer::default(),
            told,
            reads: Reads::default(),
        }
    }

    /// Writes the tables [`Env::blank`] began for this message.
    pub(super) fn tell(&mut self, (tables, made): (Vec<u8>, Vec<Ty>)) {
        self.words.bytes.extend(tables);
        self.told.learn(&made);
    }

    /// Its bytes, for a job, which reads nothing.
    pub(super) fn finish(self) -> Vec<u8> {
        self.words.bytes
    }

    /// Its bytes, for an answer: what it read, then its words
    /// (`pkg.program.reads`).
    pub(super) fn stated(self) -> Vec<u8> {
        let mut w = Writer::default();
        w.blob(self.reads.rows());
        w.bytes.extend(self.words.bytes);
        w.bytes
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

/// What answers a job's question, with the types its instance keeps.
type Answer<'a> = dyn FnMut(&str, &mut Told) -> Vec<u8> + 'a;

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
    /// an item's own body and for one instance's (`Env::instance_body`)
    /// alike, in the order `pkg.opt.stage` gives. The stage makes the
    /// instance too, from `start`.
    /// The result's hash: the fold is a function of the bodies it reads, whose
    /// hashes go into it, and of the pipeline, whose hash every code key
    /// carries. With it, what the walk reads of the result.
    ///
    /// # Errors
    /// A pass refused the body, or the stage failed: each is a compiler bug.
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
        let read = |r: &mut Reader<'_>, told: &mut Told, reads| {
            let (pool, paths, syms) = self.tables();
            let hash = r.hash();
            let body = Body::read_told(r, (pool, paths, syms), told)?;
            let lifted: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
            let mut n = || usize::try_from(r.u64()).ok();
            let work = super::InlineWork {
                preparations: n()?,
                simplified: n()?,
                rows: n()?,
                depth: n()?,
            };
            let t = self.read_told(r, told)?;
            let facts = walk::Facts::read(r, &t)?;
            let made = Expanded {
                body,
                hash,
                facts,
                reads,
            };
            Some((made, lifted, work))
        };
        let (made, lifted, work) = match self.staged(start.body, job, read)? {
            Made::Done(done) => done,
            Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
        };
        hd_base::stage_log::made(1);
        if !lifted.is_empty() && !self.run.host.render_tir.is_empty() {
            super::lock(&self.run.lifted).insert((def, args), lifted);
        }
        let mut counters = (self.run.counters.lock()).unwrap_or_else(PoisonError::into_inner);
        let total = &mut counters.inline_work;
        total.preparations += work.preparations;
        total.simplified += work.simplified;
        total.rows += work.rows;
        total.depth = total.depth.max(work.depth);
        Ok(made)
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

    /// What the calls of finished `bodies` do with their arguments
    /// (`pkg.program.sites`), each a word and an argument.
    fn call_args(
        &self,
        ask: u8,
        bodies: &[&Body],
        what: impl Fn(&Tables, u32) -> Option<u32>,
    ) -> StageResult<Vec<(u32, u32)>> {
        if bodies.is_empty() {
            return Ok(Vec::new());
        }
        let write = |w: &mut Message<'_>| {
            w.u8(SITES);
            w.u8(ask);
            w.len_of(bodies);
            (bodies.iter()).try_for_each(|body| self.tell_body(body, w))
        };
        self.told_job("the calls of a body", write, |r, told| {
            let t = self.read_told(r, told)?;
            (0..r.count())
                .map(|_| Some((what(&t, r.u32())?, r.u32())))
                .collect()
        })
    }

    /// Each argument a call of `body` may keep past it, as (call, argument
    /// value): stored, captured or returned by the callee. Any of a function
    /// value's call, whose callee is unknown. A constant argument is no
    /// value.
    pub(super) fn kept_args(&self, body: &Body) -> StageResult<Vec<(u32, u32)>> {
        self.call_args(KEEPS, &[body], |_, call| Some(call))
    }

    /// Each trait method and argument that generated `bodies` pass with a
    /// count at a receiver that stays open.
    pub(super) fn open_owned(&self, bodies: &[&Body]) -> StageResult<Vec<(DefId, u32)>> {
        let found = self.call_args(OPEN, bodies, |t, method| Some(t.def(method)?.raw()))?;
        Ok((found.into_iter())
            .map(|(method, k)| (DefId::from_raw(method), k))
            .collect())
    }

    /// The runtime's functions that a program of this build holds, each with
    /// its module.
    pub(super) fn told_runtime(&self) -> StageResult<Vec<(String, String)>> {
        let ask = |w: &mut Message<'_>| {
            w.u8(RUNTIME);
            w.u8(u8::from(self.run.checked()));
            w.u8(u8::from(self.run.report()));
            Ok(())
        };
        self.plain_job("the functions of the runtime", ask, |r| {
            let functions = 0..r.count();
            Some(
                functions
                    .map(|_| (r.str().to_owned(), r.str().to_owned()))
                    .collect(),
            )
        })
    }

    /// The keys that each of `defs`' rows requires
    /// (`pkg.program.job.Stage.required`).
    pub(super) fn told_keys(&self, defs: &[DefId]) -> StageResult<Vec<Vec<Ty>>> {
        let ask = |w: &mut Message<'_>| {
            w.u8(KEYS);
            let named = self.rows(w, |rows| {
                rows.count(defs.len());
                for &def in defs {
                    rows.def(def);
                }
                Some(())
            });
            named.ok_or_else(|| "an item has no wire form".to_owned())
        };
        self.told_job("the keys of an item", ask, |r, told| {
            let t = self.read_told(r, told)?;
            defs.iter()
                .map(|_| (0..r.u32()).map(|_| t.ty(r.u32())).collect())
                .collect()
        })
    }

    /// What each item of some modules names and is, for
    /// [`Env::deep_hashes`]: `part` is each module's items, and whether
    /// they replace an earlier one's.
    pub(super) fn fingerprints(&self, part: &[(bool, &[u8])]) -> StageResult<Vec<u8>> {
        let ask = |w: &mut Message<'_>| {
            w.u8(FINGERPRINTS);
            w.len_of(part);
            for (replaces, items) in part {
                w.u8(u8::from(*replaces));
                w.blob(items);
            }
        };
        self.silent_job("a program's items", ask, |r| Some(r.blob().to_vec()))
    }

    /// The program's deep hashes, from what [`Env::fingerprints`] gave of
    /// its modules, in their order; before them, how many type rows that
    /// holds.
    pub(super) fn deep_hashes(&self, read: &[Vec<u8>]) -> StageResult<(usize, Vec<u8>)> {
        let ask = |w: &mut Message<'_>| {
            w.u8(DEEP);
            w.len_of(read);
            for part in read {
                w.bytes.extend_from_slice(part);
            }
        };
        self.silent_job("a program's declarations", ask, |r| {
            Some((r.u32() as usize, r.blob().to_vec()))
        })
    }

    /// Runs a job of bytes alone, which asks nothing. So an answer to
    /// another job may wait for it.
    fn silent_job<T>(
        &self,
        what: &str,
        write: impl FnOnce(&mut Message<'_>),
        read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<T> {
        let write = |w: &mut Message<'_>| {
            write(w);
            Ok(())
        };
        plain(
            what,
            self.talk(write, &mut |_, _| Vec::new(), |r, _, _| read(r)),
        )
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
        plain(what, self.run_job(write, |r, told, _| read(r, told)))
    }

    /// Writes `body` into a message.
    pub(super) fn tell_body(&self, body: &Body, w: &mut Message<'_>) -> Result<(), String> {
        body.tell(self.tables(), w.told, &mut w.words)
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
        read: impl FnOnce(&mut Reader<'_>, &mut Told, Reads) -> Option<T>,
    ) -> StageResult<Made<T>> {
        self.run_job(|w| write(body, w), read)
            .map_err(|why| self.failed(body, &why))
    }

    fn run_job<T>(
        &self,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        read: impl FnOnce(&mut Reader<'_>, &mut Told, Reads) -> Option<T>,
    ) -> Result<Made<T>, String> {
        if RUNNING.get() {
            return Err("an answer to the stage started another job".to_owned());
        }
        RUNNING.set(true);
        let made = self.talk(
            write,
            &mut |request, told| self.stated_answer(request, told),
            read,
        );
        RUNNING.set(false);
        made
    }

    /// Runs the job `write` writes, whose questions `answer` answers, and
    /// gives what `read` makes of its result and of what the answers it used
    /// read.
    ///
    /// An instance that does not finish a job is not used again: it may have
    /// stopped before it read all it was told.
    pub(super) fn talk<T>(
        &self,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        answer: &mut Answer<'_>,
        read: impl FnOnce(&mut Reader<'_>, &mut Told, Reads) -> Option<T>,
    ) -> Result<Made<T>, String> {
        self.talk_among(&self.run.opt.idle, write, answer, read)
    }

    /// [`Env::talk`] with one of the instances `among`.
    pub(super) fn talk_among<T>(
        &self,
        among: &Mutex<Vec<Instance>>,
        write: impl FnOnce(&mut Message<'_>) -> Result<(), String>,
        answer: &mut Answer<'_>,
        read: impl FnOnce(&mut Reader<'_>, &mut Told, Reads) -> Option<T>,
    ) -> Result<Made<T>, String> {
        let runner = selfhost::opt()?;
        let idle = || (among.lock()).unwrap_or_else(PoisonError::into_inner);
        let taken = idle().pop();
        let mut instance = if let Some(instance) = taken {
            instance
        } else {
            let (settings, told) = (self.opt_settings()).ok_or("its settings have no wire form")?;
            Instance {
                stage: runner.opt(settings)?,
                told,
            }
        };
        let Instance { stage, told } = &mut instance;
        let mut job = Message::new(told);
        write(&mut job)?;
        let words = job.finish();
        let given = stage.run(words, Given::Unit(Box::default()), &mut |request| {
            answer(&String::from_utf8_lossy(request), told)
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
        let reads = Reads::read(&mut r);
        match r.u8() {
            // What an answer did not say, which no pass can go on without.
            0 => return Err(format!("it has no answer for {}", r.str())),
            1 => {}
            _ => return Ok(Made::Refused(r.str().to_owned())),
        }
        let done = read(&mut r, told, reads).ok_or("its result does not read")?;
        if !r.ok() || !r.at_end() {
            return Err("its result does not read".to_owned());
        }
        idle().push(instance);
        Ok(Made::Done(done))
    }

    /// The answer to `request`, after what it read. One question may be about
    /// several items or callees, whose answers each state their own.
    pub(super) fn stated_answer(&self, request: &str, told: &mut Told) -> Vec<u8> {
        crate::work::stage_ask();
        let made = if let Some(words) = request.strip_prefix("own_summaries ") {
            self.summaries_answer(words, told)
        } else if let Some(words) = request.strip_prefix("item ") {
            self.items_answer(words, told)
        } else {
            self.opt_answer(request, told)
        };
        // One with no words does not read, which the stage says.
        made.unwrap_or_else(|| Message::new(told).stated())
    }
}
