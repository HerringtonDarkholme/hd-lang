//! Collection in the optimizer's stage (#3384): the instances a program
//! reaches, found in hd (`selfhost/src/mono/collect.hd`). This is the
//! driver's side: the job, the answers `pkg.mono.asked` reads, and the
//! program they give (`hd_mono::told`).
//!
//! An answer that names a body gives its number in the job's list with the
//! body, so the result names it back. An answer may own a body, which runs
//! jobs of its own in other instances: this job's instance waits, as one of
//! rustc's queries waits for another.
//!
//! Cost: one answer per distinct question of the job.

use std::cell::RefCell;
use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, HashMap, HashSet, Limit, NotImplemented, SliceSort as _, Stage, StageResult};
use hd_iface::{ImplKind, ItemData};
use hd_mono::Collected;
use hd_opt::steps::{Input, Step};
use hd_tir::{Body, NONE, SourceAt, u32_of};
use hd_types::impl_wire::{ImplRow, write_plan};
use hd_types::impls::{ImplTable, MemberStep};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{Ty, TyList};

use super::opt_answers::{opt, unhex};
use super::opt_stage::{COLLECT, Made, Message};
use super::own::Node;
use super::own::entries::Place;
use super::own::reads::Reads;
use super::own::scans::Scans;
use super::starts::Starts;
use super::{Env, lock};

/// What one collection's answers gave: the bodies and the errors its result
/// names by number, and the places of the owned forms it makes.
#[derive(Default)]
pub(super) struct Given {
    held: Vec<Arc<Body>>,
    errors: Vec<NotImplemented>,
    places: Vec<Place>,
}

impl Given {
    /// The number of `body` in the job's list.
    fn hold(&mut self, body: Arc<Body>) -> u32 {
        self.held.push(body);
        u32_of(self.held.len() - 1)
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
    /// `instantiation-too-deep` (`crates/hd_mono/DESIGN.md` §13.4), at the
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

    pub(super) fn ty(&mut self, ty: Ty) -> Option<()> {
        let row = self.tables.ty(ty).ok()?;
        self.words.u32(row);
        Some(())
    }

    pub(super) fn list(&mut self, types: TyList) -> Option<()> {
        let row = self.tables.list(types).ok()?;
        self.words.u32(row);
        Some(())
    }

    pub(super) fn defs(&mut self, defs: &[DefId]) {
        self.words.len_of(defs);
        for &def in defs {
            self.def(def);
        }
    }

    fn types(&mut self, types: &[Ty]) -> Option<()> {
        self.words.len_of(types);
        types.iter().try_for_each(|&ty| self.ty(ty))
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

    /// The rows of `table`, each after the byte `how` gives for it.
    pub(super) fn impls(&mut self, table: &ImplTable, how: impl Fn(u32) -> u8) -> Option<()> {
        self.count(table.def.len());
        (0..table.def.len()).try_for_each(|i| {
            self.words.u8(how(u32_of(i)));
            ImplRow::of(table, i).write(&mut self.tables, &mut self.words)
        })
    }

    pub(super) fn plan(&mut self, steps: Option<&[MemberStep]>) -> Option<()> {
        write_plan(steps, &mut self.tables, &mut self.words)
    }
}

fn defs(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<DefId>> {
    let mut out = Vec::new();
    while !r.at_end() {
        out.push(t.def(r.u32())?);
    }
    r.ok().then_some(out)
}

impl Env<'_> {
    /// Every instance that `starts` reaches, or why there is no program.
    ///
    /// # Errors
    /// A failed internal check, or an answer that could not be built.
    pub(super) fn collect(&self, starts: &Starts) -> StageResult<Result<Collected, Stop>> {
        let given = RefCell::new(Given::default());
        let write = |w: &mut Message<'_>| {
            w.u8(COLLECT);
            let words = self.rows(w, |rows| {
                self.run.write_starts(self.p, starts, rows);
                Some(())
            });
            words.ok_or("its roots have no wire form")?;
            // Which types a program writes is asked where the link reads it.
            let gates = &self.run.gates;
            let optimized = Input::Flag(hd_opt::passes::flags::EMIT_OPTIMIZED);
            let closed = !self.run.open_world()
                && gates.reads(Step::Emit, Input::Release)
                && gates.reads(Step::Emit, optimized);
            w.u8(u8::from(closed));
            Ok(())
        };
        let made = self.talk(
            write,
            &mut |request, told| {
                if !request.starts_with("c_") {
                    return self.stated_answer(request, told);
                }
                crate::work::stage_ask();
                let answer = self.collect_answer(request, told, &mut given.borrow_mut());
                answer.unwrap_or_default()
            },
            |r, told, _| {
                let mut made = self.read_program(r, told, &given.borrow())?;
                if let (Some(_), Ok(Ok(program))) = (&starts.price, &mut made) {
                    program.cuts = (0..r.count()).map(|_| r.u32()).collect();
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

    /// The program a job's result holds, or why there is none.
    fn read_program(
        &self,
        r: &mut Reader<'_>,
        told: &mut Told,
        given: &Given,
    ) -> Option<StageResult<Result<Collected, Stop>>> {
        let (pool, paths, syms) = self.tables();
        let status = r.u8();
        if status == DONE {
            let stores = hd_mono::told::Stores { pool, paths, syms };
            let hd_mono::told::Given {
                program,
                made,
                traces,
            } = hd_mono::told::read_collected(r, stores, told, &given.held)?;
            self.run.keep_scans(self.p, &program.table, traces);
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
            self.read_told(r, told)?;
            r.u32();
            return Some(Ok(Err(Stop::NoEntry)));
        }
        let Stopped { error, at } = self.read_stop(status, r, told, &given.errors)?;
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
        told: &mut Told,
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
        let t = self.read_told(r, told)?;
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

    /// Writes tables, then the words `write` gives with their rows; `None`
    /// for a type with no wire form.
    pub(super) fn rows<T>(
        &self,
        w: &mut Message<'_>,
        write: impl FnOnce(&mut Rows<'_>) -> Option<T>,
    ) -> Option<T> {
        let mut rows = Rows {
            tables: self.blank(w),
            words: Writer::default(),
        };
        let out = write(&mut rows)?;
        let Rows { tables, words } = rows;
        w.tell(tables.finish());
        w.bytes.extend(words.bytes);
        Some(out)
    }

    /// The answer to `request`, a question of `pkg.mono.asked`; `None` for
    /// one that does not read.
    pub(super) fn collect_answer(
        &self,
        request: &str,
        told: &mut Told,
        given: &mut Given,
    ) -> Option<Vec<u8>> {
        let (kind, words) = request.split_once(' ')?;
        let bytes = unhex(words)?;
        let r = &mut Reader::new(&bytes);
        let t = self.read_told(r, told)?;
        let had = told.types().len();
        let mut w = Message::new(told);
        if self.answer_collection(kind, r, &t, given, &mut w).is_none() || !r.ok() {
            told.forget(had);
            return None;
        }
        Some(w.stated())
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
            "c_start" => self.rows(w, |rows| {
                self.start(rows);
                Some(())
            }),
            "c_nodes" => {
                let scanned = r.u32() != 0;
                let near = r.u32() as usize;
                let mut left = Vec::new();
                for _ in 0..r.count() {
                    left.push((t.def(r.u32())?, t.list(r.u32())?));
                }
                let items = defs(r, t)?;
                self.own_together(left.get(..near)?);
                if scanned {
                    let kept = self.kept_scans(&left);
                    self.give_begun(&left, &items, &kept, given, w)?;
                    left.retain(|&(def, args)| !kept.contains_key(&self.node(def, args)));
                }
                self.give_nodes(&left, given, w)
            }
            "c_sent" => {
                let body = given.held.get(r.u32() as usize)?.clone();
                w.u8(1);
                w.u32(1);
                self.give_body(Some(&body), &body, given, w)
            }
            "c_shape" => {
                let body = self.shape_body(t.def(r.u32())?);
                match opt(body, w) {
                    Some(body) => self.give_body(None, body, given, w),
                    None => Some(()),
                }
            }
            "c_closed" => {
                let types = self.closed_types(t.def(r.u32())?);
                self.rows(w, |rows| rows.types(&types))
            }
            "c_exclusive" | "c_relies" => {
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                self.answer_instance(kind, node, given, w)
            }
            "c_lent" => {
                while !r.at_end() {
                    let node = self.node(t.def(r.u32())?, t.list(r.u32())?);
                    w.u64(self.lent(node));
                }
                Some(())
            }
            "c_build" => {
                w.u64(self.build_id());
                Some(())
            }
            // The traits of the implementations that the program writes.
            "c_implemented" => {
                let written =
                    |kind: ImplKind, inherent: bool| kind == ImplKind::Written && !inherent;
                let mut seen = HashSet::default();
                let traits: Vec<DefId> = (self.p.items.impls(written))
                    .filter_map(|item| match item.data {
                        ItemData::Impl { trait_, .. } => Some(trait_),
                        _ => None,
                    })
                    .filter(|&trait_| seen.insert(trait_))
                    .collect();
                self.rows(w, |rows| {
                    rows.defs(&traits);
                    Some(())
                })
            }
            "c_inlined" => {
                match self.inlined_instance((t.def(r.u32())?, t.list(r.u32())?)) {
                    Ok(expanded) => {
                        if let Some(expanded) = opt(expanded, w) {
                            self.tell_body(&expanded.body, w).ok()?;
                        }
                    }
                    Err(error) => Self::give_error(error, given, w),
                }
                Some(())
            }
            "c_settle" => {
                let nodes = (0..r.u32()).map(|_| Some((t.def(r.u32())?, t.list(r.u32())?)));
                let nodes: Vec<Node> = nodes.collect::<Option<_>>()?;
                self.run.owned_bottom_up(self.p, &nodes);
                Some(())
            }
            "c_written" => {
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                let (reader, wire) = (r.u8(), r.blob());
                self.give_written(node, reader, wire, given, w)
            }
            "c_store" => {
                let place = given.places.get(r.u32() as usize)?;
                let (reads, wire) = (Reads::of(r.blob()), r.blob());
                let body = self.store_written(place, reads, wire)?;
                w.u32(given.hold(Arc::new(body)));
                Some(())
            }
            "c_closure" => {
                if let Some(repr) = opt(self.closure_tuple(t.ty(r.u32())?), w) {
                    self.write_ty(repr, w)?;
                }
                Some(())
            }
            _ => None,
        }
    }

    /// Answers of an instance's exclusive copy.
    fn answer_instance(
        &self,
        kind: &str,
        (def, args): (DefId, TyList),
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let made = self.exclusive_body(def, args);
        if kind == "c_relies" {
            if let Some((relies, _)) = opt(made, w) {
                w.u64(relies);
            }
        } else if let Some((_, body)) = opt(made, w) {
            w.u32(1);
            self.give_body(Some(&body), &body, given, w)?;
        }
        Some(())
    }

    /// The number of the owned form that an earlier build kept of a body the
    /// stage wrote, after 1 where `reader` (`pkg.mono.env.Reads`) needs no
    /// more: a call's body (0) is for the link, and so is that of an instance
    /// (1) whose scan by an earlier build stands. After 2, its form follows.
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
                given.places.push(place);
                w.u8(0);
                w.u32(u32_of(given.places.len() - 1));
                return Some(());
            }
        };
        let scanned = || !self.kept_scans(&[self.node(node.0, node.1)]).is_empty();
        let known = reader == 0 || reader == 1 && scanned();
        w.u8(if known { 1 } else { 2 });
        w.u32(given.hold(Arc::clone(&body)));
        if known {
            return Some(());
        }
        self.tell_body(&body, w).ok()
    }

    /// A byte that is 2, then the error's number.
    fn give_error(error: NotImplemented, given: &mut Given, w: &mut Message<'_>) {
        w.u8(2);
        w.u32(u32_of(given.errors.len()));
        given.errors.push(error);
    }

    /// The body's number, or [`NONE`] for one the result does not name, and
    /// its wire form.
    fn give_body(
        &self,
        held: Option<&Arc<Body>>,
        body: &Body,
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        lock(&self.run.counters).collected_bodies += 1;
        w.u32(held.map_or(NONE, |held| given.hold(held.clone())));
        self.tell_body(body, w).ok()
    }

    /// The distinct types of no parameter that `def`'s source body writes.
    fn closed_types(&self, def: DefId) -> Vec<Ty> {
        let Some(body) = self.shape_body(def) else {
            return Vec::new();
        };
        let all = body.values().iter().copied();
        all.filter(|&ty| !self.run.pool.has_param(ty)).collect()
    }

    /// Owns `nodes` all at once, so that independent ones are owned on every
    /// thread.
    fn own_together(&self, nodes: &[(DefId, TyList)]) {
        let roots: Vec<_> = nodes
            .iter()
            .map(|&(def, args)| self.node(def, args))
            .collect();
        self.run.owned_bottom_up(self.p, &roots);
    }

    /// The scans an earlier build kept of each of the owned `nodes`, while
    /// what they read is as it was. A build that rechecks what it reuses
    /// scans each again.
    fn kept_scans(&self, nodes: &[Node]) -> HashMap<Node, Arc<Scans>> {
        let mut out = HashMap::default();
        if self.run.verifies_cache_hits() {
            return out;
        }
        for &(def, args) in nodes {
            let n = self.node(def, args);
            let scans = lock(&self.p.scans).get(&n).cloned();
            out.extend(scans.filter(|s| s.kept.is_some()).map(|s| (n, s)));
        }
        let kept = || out.values().filter_map(|s| s.kept.as_ref());
        let mut reads: Vec<Node> = kept()
            .flat_map(|kept| kept.reads.iter().map(|&(def, _)| (def, TyList::EMPTY)))
            .collect();
        reads.sort_stable_by_key(|n| n.0.raw());
        reads.dedup();
        self.own_together(&reads);
        out.retain(|_, s| (s.kept.as_ref()).is_some_and(|kept| self.run.unread(self.p, kept)));
        out
    }

    /// What the scans of `nodes` start with: the parameter whose loan each
    /// one's result carries, 255 for none, and the types that the source
    /// body of each of `items` writes; then for those whose scans are
    /// `kept`, their place in `nodes`, their body's number, and what each
    /// scan asked for.
    fn give_begun(
        &self,
        nodes: &[Node],
        items: &[DefId],
        kept: &HashMap<Node, Arc<Scans>>,
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        // An item all of whose instances here came with their scans needs no
        // types; the stage asks alone for one it wants after all.
        let (mut scanned, mut spared) = (hd_base::HashSet::default(), hd_base::HashSet::default());
        let mut whole = Vec::new();
        for (k, &(def, args)) in nodes.iter().enumerate() {
            match kept
                .get(&self.node(def, args))
                .and_then(|s| s.kept.as_ref())
            {
                Some(scans) => {
                    spared.insert(def);
                    whole.push((k, scans));
                }
                None => {
                    scanned.insert(def);
                }
            }
        }
        self.rows(w, |rows| {
            for &def in items {
                if opt(
                    (scanned.contains(&def) || !spared.contains(&def)).then_some(()),
                    &mut rows.words,
                )
                .is_some()
                {
                    rows.types(&self.closed_types(def))?;
                }
            }
            rows.count(whole.len());
            for (k, scans) in whole {
                let (def, args) = nodes[k];
                // An item's own body is named by the item.
                let body = match args {
                    TyList::EMPTY => None,
                    args => self.instance_body(def, args).ok()?,
                };
                rows.count(k);
                rows.words.u32(body.map_or(NONE, |body| given.hold(body)));
                rows.count(scans.subs.len());
                for (&sub, trace) in &scans.subs {
                    rows.words.u32(sub);
                    trace.write(&mut rows.tables, &mut rows.words)?;
                }
            }
            Some(())
        })
    }

    /// For each instance, 0 when its item's own body serves it, and that
    /// body when it has no arguments; 1 and its body; or its error.
    fn give_nodes(
        &self,
        nodes: &[(DefId, TyList)],
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        for &(def, args) in nodes {
            if args == TyList::EMPTY {
                if let Some(body) = opt(self.body(def), w) {
                    self.give_body(None, body, given, w)?;
                }
                continue;
            }
            match self.instance_body(def, args) {
                Ok(body) => {
                    if let Some(body) = opt(body, w) {
                        self.give_body(Some(&body), &body, given, w)?;
                    }
                }
                Err(error) => Self::give_error(error, given, w),
            }
        }
        Some(())
    }

    /// What the build says once (`pkg.mono.asked.read_start`).
    fn start(&self, rows: &mut Rows<'_>) {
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
        let mut hosts: Vec<String> = (run.host_index.iter())
            .filter(|((_, path), at)| run.host_packages[**at].trait_identity(path).is_some())
            .map(|((package, path), _)| {
                format!("{}.{path}", run.table.roots[usize::from(*package)])
            })
            .collect();
        hosts.sort_stable();
        w.len_of(&hosts);
        for host in &hosts {
            w.str(host);
        }
    }
}
