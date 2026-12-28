//! Collection in the optimizer's stage (#3384): the instances a program
//! reaches, found in hd (`selfhost/src/mono/collect.hd`). This is the
//! driver's side: the job, the answers `pkg.mono.asked` reads, and the
//! program they give (`collected`).
//!
//! An answer that names a body gives its number in the job's list with the
//! body, so the result names it back. An answer may own a body, which runs
//! jobs of its own in other instances: this job's instance waits, as one of
//! rustc's queries waits for another.
//!
//! Cost: one answer per distinct question of the job.

use std::cell::RefCell;
use std::sync::Arc;

use crate::opt::steps::{Input, Step};
use crate::tables::{TableWriter, Tables, Told};
use crate::tir::{NONE, SourceAt, u32_of};
use hd_base::wire::{Reader, Writer};
use hd_base::{
    DefId, Hash128, HashMap, HashSet, Limit, NotImplemented, StableHasher, Stage, StageResult,
};
use hd_cache::EntryKind;

use super::collected::Collected;
use super::opt_answers::{Question, opt};
use super::opt_stage::{COLLECT, Made, Message};
use super::own::Node;
use super::own::entries::{Place, hash_asks};
use super::own::kept::KeptBody;
use super::own::reads::Kind;
use super::own::recorded::Fact;
use super::recollect::Log;
use super::starts::Starts;
use super::{Env, lock};

/// What one collection's answers gave: the bodies and the errors its result
/// names by number, and the places of the owned forms it makes.
#[derive(Default)]
pub(super) struct Given {
    held: Vec<Arc<KeptBody>>,
    /// The numbers of those, by where each one is: two answers may give one.
    at: HashMap<usize, u32>,
    errors: Vec<NotImplemented>,
    /// Each with the question that gave it.
    places: Vec<(Place, Vec<u8>)>,
    /// The instances whose bodies it asked for.
    nodes: Vec<Node>,
    /// What the last answer was, where that is not its words.
    pub(super) noted: Noted,
    /// Whether an earlier collection's questions are asked again
    /// (`recollect.rs`), and nothing reads the words of the answers.
    again: bool,
}

/// What an answer was, as the next build of the program compares it.
#[derive(Default)]
pub(super) enum Noted {
    /// Its words.
    #[default]
    Words,
    /// Something of this hash.
    As(Hash128),
    /// What [`Noted::Instead`] says of the next question about the place that
    /// it gave.
    Later,
    /// The answer that this question for the owned form of a body has once the
    /// store has the form.
    Instead(Vec<u8>, Hash128),
    /// Nothing that another build could compare.
    Unknown,
}

impl Given {
    pub(super) fn again() -> Self {
        Given {
            again: true,
            ..Given::default()
        }
    }

    /// The number of `body` in the job's list.
    fn hold(&mut self, body: Arc<KeptBody>) -> u32 {
        *(self.at.entry(Arc::as_ptr(&body).addr())).or_insert_with(|| {
            self.held.push(body);
            u32_of(self.held.len() - 1)
        })
    }
}

/// What a result says after its status of a program or an owned body
/// (`pkg.program.job`).
pub(super) const DONE: u8 = 0;
const BUG: u8 = 1;
const TOO_DEEP: u8 = 2;
const BITCAST_SIZE: u8 = 3;
const UNWRITTEN: u8 = 5;
const VALUE_SIZE: u8 = 6;
const NO_ENTRY: u8 = 7;
const LANE_COUNT: u8 = 8;

/// Why there is no program to collect, for the user.
pub(super) enum Stop {
    /// `instantiation-too-deep` (`docs/compiler/back-half.md` §13.4), at the
    /// call that would exceed the limit: its syntax node, in the source of the
    /// body that holds it; `None` when the request has no instruction (a root,
    /// an adapter).
    TooDeep(Option<SourceAt>, String),
    /// The host has nothing to run.
    NoEntry,
}

/// Why there is no program or no owned body, and the instruction at fault.
pub(super) struct Stopped {
    pub(super) error: NotImplemented,
    at: Option<SourceAt>,
}

/// Words that follow their tables, whose rows they hold.
pub(super) struct Rows<'a> {
    tables: TableWriter<'a>,
    pub(super) words: Writer,
}

impl Rows<'_> {
    pub(super) fn def(&mut self, def: DefId) {
        let row = if def == DefId::NONE {
            NONE
        } else {
            self.tables.def(def)
        };
        self.words.u32(row);
    }

    pub(super) fn defs(&mut self, defs: &[DefId]) {
        self.words.len_of(defs);
        for &def in defs {
            self.def(def);
        }
    }

    pub(super) fn count(&mut self, n: usize) {
        self.words.u32(u32_of(n));
    }

    pub(super) fn column(&mut self, words: &[u32]) {
        self.words.len_of(words);
        for &word in words {
            self.words.u32(word);
        }
    }
}

/// What the scans of one instance start with: its place in the question, the
/// numbers of its body and of its exclusive copy, or [`NONE`], and what the
/// scans ask for.
struct Begun<'s> {
    at: usize,
    bodies: [u32; 2],
    scans: &'s [u8],
}

/// The owned form `body` of one that the stage wrote, whose number is
/// `number`, and what its `scans` ask for.
fn written_hash(number: u32, body: &KeptBody, scans: Option<&[u8]>) -> Noted {
    let Some(named) = body.as_named() else {
        return Noted::Unknown;
    };
    let mut h = StableHasher::new("collected-written-v1");
    h.u32(number);
    h.hash(named.hash);
    hash_asks(&mut h, scans.unwrap_or_default());
    Noted::As(h.finish())
}

impl Env<'_> {
    /// Every instance that `starts` reaches, or why there is no program.
    ///
    /// # Errors
    /// A failed internal check, or an answer that could not be built.
    pub(super) fn collect(&self, starts: &Starts) -> StageResult<Result<Collected, Stop>> {
        let job = self.collect_job(starts);
        let key = self
            .run
            .keeps_collections()
            .then(|| self.collection_key(&job));
        let kept = key.and_then(|key| self.recollect(key, starts));
        match kept {
            Some(program) if !self.run.verifies_cache_hits() => Ok(Ok(program)),
            kept => {
                let made = self.collect_anew(starts, job, key);
                if let (Some(kept), Ok(Ok(made))) = (&kept, &made) {
                    self.compare_collections(kept, made);
                }
                made
            }
        }
    }

    /// The words of the job that collects from `starts`.
    fn collect_job(&self, starts: &Starts) -> Vec<u8> {
        let mut told = Told::default();
        let mut w = Message::new(&mut told);
        w.u8(COLLECT);
        self.rows(&mut w, |rows| self.run.write_starts(self.p, starts, rows));
        // Which types a program writes is asked where the link reads it.
        let gates = &self.run.gates;
        let optimized = Input::Flag(crate::opt::passes::flags::EMIT_OPTIMIZED);
        let closed = !self.run.open_world()
            && gates.reads(Step::Emit, Input::Release)
            && gates.reads(Step::Emit, optimized);
        w.u8(u8::from(closed));
        w.finish()
    }

    /// The program whose instances begin at other code than those of an earlier
    /// build's (`Collected::moved`), collected again for where they begin.
    pub(super) fn collect_places(&self, starts: &Starts) -> Option<Collected> {
        let job = self.collect_job(starts);
        self.collect_anew(starts, job, None).ok()?.ok()
    }

    /// Runs `job`, and keeps what it asked and made at `key`.
    fn collect_anew(
        &self,
        starts: &Starts,
        job: Vec<u8>,
        key: Option<Hash128>,
    ) -> StageResult<Result<Collected, Stop>> {
        let given = RefCell::new(Given::default());
        let log = RefCell::new(key.map(|_| Log::default()));
        let made = self.talk_anew(
            |w| w.bytes = job,
            &mut |asked, told| {
                let mut log = log.borrow_mut();
                let given = &mut given.borrow_mut();
                let (kind, question) = (asked.kind, asked.bytes);
                let answer = if kind.starts_with("c_") {
                    crate::work::stage_ask();
                    self.collect_answer(asked, told, given).unwrap_or_default()
                } else {
                    self.stated_answer(asked, told)
                };
                let noted = std::mem::take(&mut given.noted);
                if log
                    .as_mut()
                    .is_some_and(|log| !log.note(kind, question, &answer, &noted))
                {
                    *log = None;
                }
                answer
            },
            |r, told, _| {
                let result = r.clone().rest();
                let made = self.read_result(r, told, &given.borrow(), starts)?;
                if let (Some(key), Some(log), Ok(Ok(_))) = (key, log.take(), &made) {
                    let mut nodes = Writer::default();
                    self.run.store_nodes(&given.borrow().nodes, &mut nodes);
                    let entry: [&[u8]; 3] = [&nodes.bytes, &log.bytes(), result];
                    self.run.put(EntryKind::Collected, key, &entry);
                }
                Some(made)
            },
        );
        match made {
            Ok(Made::Done(program)) => program,
            Ok(Made::Refused(why)) | Err(why) => Err(NotImplemented::bug(
                Stage::Collect,
                format!("the `opt` stage did not collect: {why}"),
            )),
        }
    }

    /// What a job that began with `starts` gave.
    pub(super) fn read_result(
        &self,
        r: &mut Reader<'_>,
        told: &mut Told,
        given: &Given,
        starts: &Starts,
    ) -> Option<StageResult<Result<Collected, Stop>>> {
        let mut made = self.read_program(r, told, given)?;
        if let (Some(_), Ok(Ok(program))) = (&starts.price, &mut made) {
            program.cuts = (0..r.count()).map(|_| r.u32()).collect();
        }
        Some(made)
    }

    /// The program a job's result holds, or why there is none.
    fn read_program(
        &self,
        r: &mut Reader<'_>,
        told: &mut Told,
        given: &Given,
    ) -> Option<StageResult<Result<Collected, Stop>>> {
        let status = r.u8();
        if status == DONE {
            let (program, made) = self.read_collected(r, told, &given.held)?;
            // The stage owned and verified these inside its own job.
            let mut counters = lock(&self.run.counters);
            counters.uncached_owned += made;
            if self.run.gates.runs(Step::VerifyElaborated) {
                counters.elaborated_verified += made;
            }
            drop(counters);
            return Some(Ok(Ok(program)));
        }
        if status == NO_ENTRY {
            self.run.tables(r)?;
            r.u32();
            return Some(Ok(Err(Stop::NoEntry)));
        }
        let Stopped { error, at } = self.read_stop(status, r, &given.errors)?;
        Some(if status == TOO_DEEP {
            Ok(Err(Stop::TooDeep(at, error.what)))
        } else {
            Err(error)
        })
    }

    /// Why there is no program or no owned body
    /// (`pkg.program.job.Stage.stopped`), at the instruction at fault;
    /// `errors` are those of the driver's own that the job's answers gave.
    pub(super) fn read_stop(
        &self,
        status: u8,
        r: &mut Reader<'_>,
        errors: &[NotImplemented],
    ) -> Option<Stopped> {
        let emit = |limit, why| NotImplemented::limit(Stage::Emit, limit, why);
        let error = match status {
            BUG => NotImplemented::bug(Stage::Collect, r.str()),
            TOO_DEEP | UNWRITTEN => NotImplemented::new(Stage::Collect, r.str()),
            VALUE_SIZE => emit(Limit::ValueSize, r.str()),
            LANE_COUNT => emit(Limit::LaneCount, r.str()),
            BITCAST_SIZE => NotImplemented::limit(
                Stage::Collect,
                Limit::BitcastSize,
                "a `bitcast` keeps the vector's size, but this one changes it",
            ),
            _ => errors.get(r.u32() as usize)?.clone(),
        };
        let t = self.run.tables(r)?;
        let at = t.def(r.u32()).map(|item| SourceAt {
            item,
            derived: r.u8() != 0,
            node: hd_base::NodeIdx::from_raw(r.u32()),
        });
        let span = at
            .filter(|_| error.span.is_none())
            .and_then(|at| self.source_span(at));
        let error = match span {
            Some(span) => error.at(span),
            None => error,
        };
        Some(Stopped { error, at })
    }

    /// Writes tables, then the words `write` gives with their rows.
    pub(super) fn rows<T>(&self, w: &mut Message<'_>, write: impl FnOnce(&mut Rows<'_>) -> T) -> T {
        let mut rows = Rows {
            tables: self.run.blank(),
            words: Writer::default(),
        };
        let out = write(&mut rows);
        let Rows { tables, words } = rows;
        tables.write(w);
        w.bytes.extend(words.bytes);
        out
    }

    /// The answer to `asked`, a question of `pkg.mono.asked`; `None` for
    /// one that does not read.
    pub(super) fn collect_answer(
        &self,
        asked: Question<'_>,
        told: &mut Told,
        given: &mut Given,
    ) -> Option<Vec<u8>> {
        let r = &mut Reader::new(asked.bytes);
        let t = self.run.tables(r)?;
        let mut w = Message::new(told);
        self.answer_collection(asked.kind, r, &t, given, &mut w)?;
        r.ok().then(|| w.stated())
    }

    fn answer_collection(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "c_hosts" => {
                w.blob(self.run.host_owners());
                Some(())
            }
            "c_nodes" => {
                let mut left = self.run.learn_nodes(r, w.told)?;
                let scanned = r.u32() != 0;
                let near = r.u32() as usize;
                self.own_together(left.get(..near)?);
                if !given.again {
                    given.nodes.extend(&left[..near]);
                }
                let mut noted = StableHasher::new("collected-nodes-v1");
                if scanned {
                    let scans: Vec<_> = left.iter().map(|&n| self.scans(n)).collect();
                    let begun = self.begun(&left, &scans, given, &mut noted)?;
                    if !given.again {
                        self.give_begun(&begun, w);
                    }
                    let mut scans = scans.iter();
                    left.retain(|_| scans.next().is_none_or(Option::is_none));
                }
                self.give_nodes(&left, given, &mut noted, w)?;
                given.noted = Noted::As(noted.finish());
                Some(())
            }
            "c_sent" => {
                let body = given.held.get(r.u32() as usize)?.clone();
                w.u8(1);
                w.u32(1);
                let mut noted = StableHasher::new("collected-body-v1");
                self.give_held(&body, given, &mut noted, w)?;
                given.noted = Noted::As(noted.finish());
                Some(())
            }
            "c_exclusive" => {
                let copy = self.exclusive_copy(self.run.learn_node(r, w.told)?);
                if let Some(copy) = opt(copy, w) {
                    w.u32(1);
                    let mut noted = StableHasher::new("collected-body-v1");
                    self.give_held(&copy, given, &mut noted, w)?;
                    given.noted = Noted::As(noted.finish());
                }
                Some(())
            }
            "c_copies" => {
                for node in self.run.learn_nodes(r, w.told)? {
                    w.blob(&self.fact(node, Fact::Read(Kind::Exclusive)));
                    w.blob(&self.fact(node, Fact::Takes));
                }
                Some(())
            }
            "c_lent" => {
                for node in self.run.learn_nodes(r, w.told)? {
                    w.blob(&self.fact(node, Fact::Read(Kind::Lent)));
                }
                Some(())
            }
            "c_build" => {
                w.u64(self.build_id());
                Some(())
            }
            // The traits of the implementations that the program writes.
            "c_implemented" => {
                let mut seen = HashSet::default();
                let written = self.p.items.rows().filter(|row| row.is_written());
                let traits: Vec<DefId> = (written.map(|row| row.of))
                    .filter(|&trait_| seen.insert(trait_))
                    .collect();
                self.rows(w, |rows| rows.defs(&traits));
                Some(())
            }
            "c_inlined" => {
                match self.inlined_instance(self.run.learn_node(r, w.told)?) {
                    Ok(expanded) => {
                        if let Some(expanded) = opt(expanded, w) {
                            w.body(self.run, &expanded.body);
                        }
                    }
                    Err(error) => Self::give_error(error, given, w),
                }
                Some(())
            }
            "c_settle" => {
                let nodes = self.run.learn_nodes(r, w.told)?;
                self.run.owned_bottom_up(self.p, &nodes);
                Some(())
            }
            "c_written" => {
                let node = self.run.learn_node(r, w.told)?;
                let reader = r.u8();
                self.run.learn_deep(r, w.told)?;
                let wire = r.blob();
                self.give_written(node, reader, wire, given, w)?;
                if let (Noted::Later, Some((_, asked))) = (&given.noted, given.places.last_mut()) {
                    *asked = r.whole().to_vec();
                }
                Some(())
            }
            "c_store" => {
                let at = r.u32() as usize;
                let (place, asked) = given.places.get_mut(at)?;
                let reads = self.p.copies.reads(r.blob());
                self.run.learn_deep(r, w.told)?;
                let (wire, scans) = (r.blob(), r.blob());
                let body = Arc::new(self.store_written(place, reads, wire, scans)?);
                let asked = std::mem::take(asked);
                let number = given.hold(Arc::clone(&body));
                given.noted = match written_hash(number, &body, Some(scans)) {
                    Noted::As(hash) => Noted::Instead(asked, hash),
                    noted => noted,
                };
                w.u32(number);
                Some(())
            }
            "c_owned" => {
                w.outline(self.run, self.owned_body(t.def(r.u32())?));
                Some(())
            }
            _ => None,
        }
    }

    /// The number of the owned form that an earlier build kept of a body the
    /// stage wrote, after 1 where `reader` (`pkg.mono.env.Reads`) needs no
    /// more: a call's body (0) is for the link, and so is that of an instance
    /// (1) that came with its scans. After 2, its form follows.
    /// After 0, the number is of the place to keep one at.
    fn give_written(
        &self,
        node: Node,
        reader: u8,
        wire: &[u8],
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let body = match self.kept_written(node, wire)? {
            Ok(body) => Arc::new(body),
            Err(place) => {
                if given.again {
                    // What a build that checks its store has of one.
                    let (body, scans) = place.kept_form()?;
                    let number = given.hold(Arc::new(body));
                    given.noted = written_hash(number, given.held.last()?, Some(&scans));
                    return Some(());
                }
                given.places.push((place, Vec::new()));
                given.noted = Noted::Later;
                w.u8(0);
                w.u32(u32_of(given.places.len() - 1));
                return Some(());
            }
        };
        let scans = self.scans(node);
        let known = reader == 0 || reader == 1 && scans.is_some();
        let number = given.hold(Arc::clone(&body));
        given.noted = written_hash(number, &body, scans.as_deref());
        w.u8(if known { 1 } else { 2 });
        w.u32(number);
        if known || given.again {
            return Some(());
        }
        w.body(self.run, self.run.kept_body(self.p, &body)?);
        Some(())
    }

    /// A byte that is 2, then the error's number.
    fn give_error(error: NotImplemented, given: &mut Given, w: &mut Message<'_>) {
        w.u8(2);
        w.u32(u32_of(given.errors.len()));
        given.errors.push(error);
    }

    /// The number of `held` and its wire form, as [`Self::give_body`].
    fn give_held(
        &self,
        held: &Arc<KeptBody>,
        given: &mut Given,
        noted: &mut StableHasher,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let number = given.hold(held.clone());
        self.give_body(number, held, given.again, noted, w)
    }

    /// A body's number, or [`NONE`] for one the result does not name, and its
    /// wire form, unless it is only asked `again`. Into `noted` goes what both
    /// are but for the syntax nodes.
    fn give_body(
        &self,
        number: u32,
        body: &KeptBody,
        again: bool,
        noted: &mut StableHasher,
        w: &mut Message<'_>,
    ) -> Option<()> {
        noted.u32(number);
        noted.hash(body.as_named()?.hash);
        if !again {
            lock(&self.run.counters).collected_bodies += 1;
            w.u32(number);
            w.body(self.run, self.run.kept_body(self.p, body)?);
        }
        Some(())
    }

    /// Owns `nodes` all at once, so that independent ones are owned on every
    /// thread.
    pub(super) fn own_together(&self, nodes: &[Node]) {
        self.run.owned_bottom_up(self.p, nodes);
    }

    /// What the scans of an owned instance's body ask for, where the job that
    /// made it found that.
    fn scans(&self, node: Node) -> Option<Arc<[u8]>> {
        lock(&self.p.scans).get(&node).cloned()
    }

    /// The exclusive copy of an owned instance's body, where it has one.
    fn exclusive_copy(&self, node: Node) -> Option<Arc<KeptBody>> {
        (self.run.summaries.as_ref())?.copy(node)
    }

    /// What the scans of `nodes` start with, for those that have their `scans`,
    /// and into `noted` all of it but the syntax nodes, which a body that only
    /// moved in its file has others of.
    fn begun<'s>(
        &self,
        nodes: &[Node],
        scans: &'s [Option<Arc<[u8]>>],
        given: &mut Given,
        noted: &mut StableHasher,
    ) -> Option<Vec<Begun<'s>>> {
        let mut out = Vec::new();
        for (k, scans) in scans.iter().enumerate() {
            let Some(scans) = scans else {
                continue;
            };
            // An item's own body is named by the item.
            let body = self.instance_body(nodes[k]).ok()?;
            let bodies = [body, self.exclusive_copy(nodes[k])]
                .map(|body| body.map_or(NONE, |body| given.hold(body)));
            noted.len(k);
            for number in bodies {
                noted.u32(number);
            }
            hash_asks(noted, scans);
            out.push(Begun {
                at: k,
                bodies,
                scans,
            });
        }
        Some(out)
    }

    fn give_begun(&self, begun: &[Begun<'_>], w: &mut Message<'_>) {
        self.rows(w, |rows| {
            rows.count(begun.len());
            for Begun { at, bodies, scans } in begun {
                rows.count(*at);
                for &number in bodies {
                    rows.words.u32(number);
                }
                rows.words.blob(scans);
            }
        });
    }

    /// For each instance, 0 when its item's own body serves it, and that
    /// body when it has no arguments; 1 and its body; or its error.
    fn give_nodes(
        &self,
        nodes: &[Node],
        given: &mut Given,
        noted: &mut StableHasher,
        w: &mut Message<'_>,
    ) -> Option<()> {
        for &node in nodes {
            if !node.generic {
                let body = opt(self.run.body_of(self.p, node.def), w);
                noted.u8(u8::from(body.is_some()));
                if let Some(body) = body {
                    self.give_body(NONE, body, given.again, noted, w)?;
                }
                continue;
            }
            match self.instance_body(node) {
                Ok(body) => {
                    noted.u8(u8::from(body.is_some()));
                    if let Some(body) = opt(body, w) {
                        self.give_held(&body, given, noted, w)?;
                    }
                }
                Err(error) => {
                    noted.u8(2);
                    noted.str(&error.to_string());
                    Self::give_error(error, given, w);
                }
            }
        }
        Some(())
    }

    /// What the build says once (`pkg.mono.asked.read_start`).
    /// Any job may ask: one that refuses a body names a type in its message.
    pub(super) fn start(&self, rows: &mut Rows<'_>) {
        let run = self.run;
        let names = run.prelude_names();
        rows.count(names.len());
        for (def, name) in names {
            rows.def(def);
            rows.words.str(name);
        }
        let w = &mut rows.words;
        w.u8(u8::from(run.checked()));
        w.u8(u8::from(run.report()));
        w.len_of(&run.table.roots);
        for (root, package) in run.table.roots.iter().zip(&run.table.packages) {
            w.str(root);
            w.str(&hd_project::package_ident(package));
        }
        w.u8(u8::from(run.single_file));
    }
}
