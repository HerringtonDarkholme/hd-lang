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
use hd_base::{DefId, HashMap, NotImplemented, SliceSort as _, Stage, StageResult};
use hd_mono::layout::LayoutEnv as _;
use hd_mono::{Collected, ProgramEnv, TooDeep};
use hd_opt::steps::Step;
use hd_tir::ir::{Body, NONE, SourceAt, u32_of};
use hd_types::solver::{
    BodyMemo, ConcreteTraitRef, Declarations as _, ParamEnv, Selection, SolveCx, Solver as _,
    TableSolver, TraitRef,
};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{Ty, TyData, TyList};

use super::opt_answers::{flags, opt, unhex};
use super::opt_stage::{COLLECT, Made, Message};
use super::own::scans::Scans;
use super::own::{Node, Settling};
use super::{Env, lock};

/// What a collection starts from (`pkg.mono.collect.Roots`).
#[derive(Clone, Copy)]
pub(super) struct Roots<'a> {
    /// The entry; `None` for development fixtures, which have no host
    /// boundary.
    pub(super) entry: Option<DefId>,
    pub(super) inits: &'a [DefId],
    pub(super) extra: &'a [(DefId, TyList)],
    /// Whether each init body is a root of the host boundary too.
    pub(super) joined_inputs: bool,
    /// Whether every table keeps every slot.
    pub(super) open_world: bool,
}

/// What one collection's answers gave: the bodies and the errors its result
/// names by number, and the solver's memo.
#[derive(Default)]
pub(super) struct Given {
    held: Vec<Arc<Body>>,
    errors: Vec<NotImplemented>,
    memo: BodyMemo,
}

impl Given {
    /// The number of `body` in the job's list.
    fn hold(&mut self, body: Arc<Body>) -> u32 {
        self.held.push(body);
        u32_of(self.held.len() - 1)
    }
}

/// What a collection's result says after its status (`pkg.program.job`).
const COLLECTED: u8 = 0;
const BUG: u8 = 1;
const TOO_DEEP: u8 = 2;
const BITCAST_SIZE: u8 = 3;

/// An impl and its arguments, or what the compiler supplies.
enum Picked {
    Impl(DefId, TyList),
    StructuralClone,
    Builtin,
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

    fn maybe_ty(&mut self, ty: Option<Ty>) -> Option<()> {
        if let Some(ty) = ty {
            return self.ty(ty);
        }
        self.words.u32(NONE);
        Some(())
    }

    fn list(&mut self, list: TyList) -> Option<()> {
        let row = self.tables.list(list).ok()?;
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

    fn maybe_types(&mut self, types: Option<&[Ty]>) -> Option<()> {
        opt(types, &mut self.words).map_or(Some(()), |types| self.types(types))
    }

    fn flags(&mut self, flags: &[bool]) {
        self.words.len_of(flags);
        for &on in flags {
            self.words.u8(u8::from(on));
        }
    }

    pub(super) fn count(&mut self, n: usize) {
        self.words.u32(u32_of(n));
    }
}

fn defs(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<DefId>> {
    let mut out = Vec::new();
    while !r.at_end() {
        out.push(t.def(r.u32())?);
    }
    r.ok().then_some(out)
}

/// A dispatcher's arms: a type each, or none for a number with no code.
fn arms(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<Option<Ty>>> {
    let mut out = Vec::new();
    while !r.at_end() {
        out.push(match r.u32() {
            NONE => None,
            row => Some(t.ty(row)?),
        });
    }
    r.ok().then_some(out)
}

impl Env<'_> {
    /// Every instance `roots` reaches, or the stop at an instantiation
    /// limit.
    ///
    /// # Errors
    /// A failed internal check, or an answer that could not be built.
    pub(super) fn collect(&self, roots: Roots<'_>) -> StageResult<Result<Collected, TooDeep>> {
        let given = RefCell::new(Given::default());
        let write = |w: &mut Message<'_>| {
            w.u8(COLLECT);
            let words = self.rows(w, |rows| {
                match roots.entry {
                    Some(entry) => rows.def(entry),
                    None => rows.words.u32(NONE),
                }
                rows.defs(roots.inits);
                rows.count(roots.extra.len());
                for &(def, args) in roots.extra {
                    rows.def(def);
                    rows.list(args)?;
                }
                Some(())
            });
            words.ok_or("its roots have no wire form")?;
            w.u8(u8::from(roots.joined_inputs));
            w.u8(u8::from(roots.open_world));
            Ok(())
        };
        let made = self.talk(
            write,
            &mut |request, notes, told| {
                if !request.starts_with("c_") {
                    return self.noted_answer(request, notes, told);
                }
                crate::work::stage_ask();
                let mut w = Writer::default();
                // What it read is its own body's to record.
                w.u32(NONE);
                let answer = self.collect_answer(request, told, &mut given.borrow_mut());
                w.bytes.extend(answer.unwrap_or_default());
                w.bytes
            },
            |r, told| self.read_program(r, told, &given.borrow(), roots.open_world),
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
        open_world: bool,
    ) -> Option<StageResult<Result<Collected, TooDeep>>> {
        let (pool, paths, syms) = self.tables();
        let status = r.u8();
        if status == COLLECTED {
            let stores = hd_mono::told::Stores { pool, paths, syms };
            let hd_mono::told::Given {
                program,
                made,
                traces,
            } = hd_mono::told::read_collected(r, stores, told, &given.held, open_world)?;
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
        let message = match status {
            BUG | TOO_DEEP => r.str().to_owned(),
            _ => String::new(),
        };
        let error = match status {
            BUG => NotImplemented::bug(Stage::Collect, message.clone()),
            TOO_DEEP => NotImplemented::new(Stage::Collect, message.clone()),
            BITCAST_SIZE => NotImplemented::limit(
                Stage::Collect,
                hd_base::Limit::BitcastSize,
                "a `bitcast` keeps the vector's size, but this one changes it",
            ),
            _ => given.errors.get(r.u32() as usize)?.clone(),
        };
        let t = self.read_told(r, told)?;
        let at = t.def(r.u32()).map(|item| SourceAt {
            item,
            derived: r.u8() != 0,
            node: hd_base::NodeIdx::from_raw(r.u32()),
        });
        if status == TOO_DEEP {
            return Some(Ok(Err(TooDeep { at, message })));
        }
        let span = at
            .filter(|_| error.span.is_none())
            .and_then(|at| self.source_span(at));
        Some(Err(match span {
            Some(span) => error.at(span),
            None => error,
        }))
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
        if kind == "c_owned" {
            let (pool, paths, syms) = self.tables();
            let body = hd_tir::wire::read_told_body(r, pool, paths, syms, told)?;
            let mut w = Message::new(told);
            match self.own_generated(body) {
                Ok(body) => {
                    w.u8(1);
                    w.u32(given.hold(Arc::new(body)));
                }
                Err(error) => Self::give_error(error, given, &mut w),
            }
            return Some(w.finish());
        }
        let t = self.read_told(r, told)?;
        let had = told.types().len();
        let mut w = Message::new(told);
        if self.answer_collection(kind, r, &t, given, &mut w).is_none() || !r.ok() {
            told.forget(had);
            return None;
        }
        Some(w.finish())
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
            "c_start" => self.start(w),
            "c_declared" => {
                let defs = defs(r, t)?;
                self.rows(w, |rows| {
                    defs.iter().try_for_each(|&def| self.declared(def, rows))
                })
            }
            "c_nodes" => {
                let scanned = r.u32() != 0;
                let bodies = r.count();
                let mut asked = Vec::new();
                for _ in 0..r.count() {
                    asked.push((t.def(r.u32())?, t.list(r.u32())?));
                }
                let items = defs(r, t)?;
                let next = asked.get(..bodies)?;
                let mut left: Vec<Node> = next.to_vec();
                if scanned {
                    self.own_together(&asked);
                    let kept = self.kept_scans(next);
                    self.give_begun(&asked, &items, &kept, given, w)?;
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
            "c_select" => {
                let (trait_, self_ty) = (t.def(r.u32())?, t.ty(r.u32())?);
                let (args, choice) = (t.list(r.u32())?, t.def(r.u32()));
                let picked = self.pick(trait_, self_ty, args, choice, &mut given.memo);
                self.give_choice(picked.as_ref(), w)
            }
            "c_exclusive" | "c_promoted" | "c_relies" | "c_loan" => {
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                self.answer_instance(kind, node, r, given, w)
            }
            "c_supplied" | "c_written" | "c_crossing" | "c_step" => {
                self.answer_generated(kind, r, t, given, w)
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
            "c_settling" => {
                // The body's own instance, then those its calls run.
                let nodes = (0..r.u32()).map(|_| Some((t.def(r.u32())?, t.list(r.u32())?)));
                let nodes: Vec<Node> = nodes.collect::<Option<_>>()?;
                let (&(item, args), callees) = nodes.split_first()?;
                let (fact, declared) = (r.u32() != 0, r.u32() != 0);
                self.own_callees(callees);
                let settling = Settling {
                    marking: self.marking(item, fact, args),
                    lent: declared && self.return_loan_layout(item, args).is_some(),
                    silent: false,
                };
                self.own_words(item, settling, w);
                Some(())
            }
            "c_fact_names" => self.rows(w, |rows| {
                let known = &self.run.known;
                for def in [known.list, known.index, known.option] {
                    rows.def(def);
                }
                rows.defs(&[known.fact_find, known.fact_find_ref]);
                Some(())
            }),
            _ => self.answer_declared(kind, r, t, w),
        }
    }

    /// Answers of one declaration or type.
    fn answer_declared(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "c_closure" => {
                if let Some(repr) = opt(self.closure_repr(t.ty(r.u32())?), w) {
                    self.write_ty(repr, w)?;
                }
            }
            "c_names" => {
                let def = t.def(r.u32())?;
                w.str(&self.type_name(def));
                w.str(&self.printed_name(def));
                w.str(&self.describe(def));
            }
            "c_methods" => {
                let mut asked = Vec::new();
                while !r.at_end() {
                    asked.push((t.def(r.u32())?, t.def(r.u32())?));
                }
                self.rows(w, |rows| {
                    for (impl_, method) in asked {
                        let found = self.impl_method(impl_, method);
                        rows.def(found.unwrap_or(DefId::NONE));
                    }
                    Some(())
                })?;
            }
            "c_stub" => {
                w.u8(u8::from(Env::stub_answers(
                    self,
                    t.def(r.u32())?,
                    t.ty(r.u32())?,
                )));
            }
            "c_bridge" => {
                if let Some(bridge) = opt(self.host_bridge(t.ty(r.u32())?), w) {
                    self.rows(w, |rows| {
                        rows.ty(bridge.wire)?;
                        rows.def(bridge.adapter);
                        Some(())
                    })?;
                }
            }
            "c_boundary" => {
                let def = t.def(r.u32())?;
                w.u8(match self.host_boundary(def, r.u32() != 0) {
                    hd_mono::HostBoundary::Abi => 0,
                    hd_mono::HostBoundary::Profile => 1,
                    hd_mono::HostBoundary::Package => 2,
                });
            }
            "c_fixed" => {
                let (trait_, ty) = (t.def(r.u32())?, t.ty(r.u32())?);
                let types = self.run.pool.types();
                let fixed = hd_types::solver::self_fixed_args(types, self.impls, trait_, ty);
                if let Some(args) = opt(fixed, w) {
                    self.write_list(args, w)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Answers of an instance's copies and its result's loan.
    fn answer_instance(
        &self,
        kind: &str,
        (def, args): (DefId, TyList),
        r: &mut Reader<'_>,
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "c_relies" => {
                if let Some((relies, _)) = opt(self.exclusive_body(def, args), w) {
                    w.u64(relies);
                }
                Some(())
            }
            "c_loan" => {
                if let Some(param) = opt(self.return_loan_parameter(def, args), w) {
                    w.u8(param);
                }
                Some(())
            }
            "c_exclusive" => {
                let made = self.exclusive_body(def, args);
                match opt(made, w) {
                    Some((_, body)) => {
                        w.u32(1);
                        self.give_body(Some(&body), &body, given, w)
                    }
                    None => Some(()),
                }
            }
            _ => {
                let exclusive = r.u32() != 0;
                let mut mask = || u64::from(r.u32()) | u64::from(r.u32()) << 32;
                let want = (mask(), mask());
                match opt(self.promoted_body(def, args, exclusive, want), w) {
                    Some((by_value, body)) => {
                        w.u64(by_value);
                        self.give_body(Some(&body), &body, given, w)
                    }
                    None => Some(()),
                }
            }
        }
    }

    /// Answers of bodies the compiler writes.
    fn answer_generated(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        given: &mut Given,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let item = t.def(r.u32())?;
        let made = match kind {
            "c_supplied" => match self.supplied_family(item, t.ty(r.u32())?) {
                Ok(Some(family)) => {
                    w.u8(1);
                    return self.rows(w, |rows| {
                        rows.defs(&family);
                        Some(())
                    });
                }
                Ok(None) => Ok(None),
                Err(error) => Err(error),
            },
            "c_written" => {
                let (ty, holds) = (t.ty(r.u32())?, r.u32() != 0);
                let key = ProgramEnv::intrinsic(self, item)?;
                let made = self.dbg_body(item, &key, ty, holds);
                let n = self.node(item, self.run.pool.list(&[ty]));
                // Its number alone where an earlier build's scan of it
                // stands.
                match made {
                    Ok(body) if !self.kept_scans(&[n]).is_empty() => {
                        w.u8(3);
                        w.u32(given.hold(Arc::new(body)));
                        return Some(());
                    }
                    made => made.map(|body| Some(vec![body])),
                }
            }
            "c_crossing" => {
                (self.crossing_run_body(item, &arms(r, t)?)).map(|body| Some(vec![body]))
            }
            _ => (self.step_pick_body(item, &arms(r, t)?)).map(|body| Some(vec![body])),
        };
        match made {
            Err(error) => Self::give_error(error, given, w),
            Ok(None) => w.u8(0),
            Ok(Some(bodies)) => {
                w.u8(1);
                w.len_of(&bodies);
                for body in bodies {
                    let body = Arc::new(body);
                    self.give_body(Some(&body), &body, given, w)?;
                }
            }
        }
        Some(())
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
        let mut seen = hd_base::HashSet::default();
        let all = body.ty.iter().chain(&body.local_ty).copied();
        all.filter(|&ty| seen.insert(ty) && !self.run.pool.has_param(ty))
            .collect()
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
        let mut scanned = hd_base::HashSet::default();
        let mut whole = Vec::new();
        for (k, &(def, args)) in nodes.iter().enumerate() {
            match kept
                .get(&self.node(def, args))
                .and_then(|s| s.kept.as_ref())
            {
                Some(scans) => whole.push((k, scans)),
                None => {
                    scanned.insert(def);
                }
            }
        }
        self.rows(w, |rows| {
            for &(def, args) in nodes {
                let loan = self.return_loan_parameter(def, args);
                rows.words.u8(loan.unwrap_or(u8::MAX));
            }
            for &def in items {
                if opt(scanned.contains(&def).then_some(()), &mut rows.words).is_some() {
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
        self.own_together(nodes);
        for &(def, args) in nodes {
            if args == TyList::EMPTY {
                if let Some(body) = opt(ProgramEnv::body(self, def), w) {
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

    /// The impl of `trait_[args]` for the concrete `self_ty`
    /// (`crates/hd_mono/DESIGN.md` §13.2), or `choice`'s arguments: an impl
    /// the checker chose binds its head from the goal as selection does.
    /// `None` when nothing is selected, or an impl's parameter stays open.
    fn pick(
        &self,
        trait_: DefId,
        self_ty: Ty,
        args: TyList,
        choice: Option<DefId>,
        memo: &mut BodyMemo,
    ) -> Option<Picked> {
        let types = self.run.pool.types();
        if let Some(choice) = choice {
            let at = self.impl_row(choice)?;
            let t = self.impls.table(at.module)?;
            let row = at.row as usize;
            let goal = types.list_items(args);
            let own = hd_types::solver::impl_args(types, self.impls, t, row, self_ty, goal)?;
            return Some(Picked::Impl(t.def[row], self.run.pool.list(&own)));
        }
        let (universe, global) = self.solving();
        let mut cx = SolveCx {
            pool: types,
            env: &ParamEnv::default(),
            universe,
            impls: self.impls,
            decls: self,
            body_memo: memo,
            global,
        };
        let goal = ConcreteTraitRef(TraitRef {
            trait_,
            self_ty,
            args,
        });
        Some(match TableSolver.select(&mut cx, goal).ok()? {
            Selection::Impl { impl_row, args } => {
                if types.list_items(args).contains(&Ty::POISON) {
                    return None;
                }
                let t = self.impls.table(impl_row.module)?;
                Picked::Impl(t.def[impl_row.row as usize], args)
            }
            Selection::Builtin(hd_types::solver::BuiltinImpl::StructuralClone) => {
                Picked::StructuralClone
            }
            Selection::Builtin(_) => Picked::Builtin,
        })
    }

    fn give_choice(&self, picked: Option<&Picked>, w: &mut Message<'_>) -> Option<()> {
        match picked {
            None => w.u8(0),
            Some(&Picked::Impl(impl_, args)) => {
                w.u8(1);
                self.write_node((impl_, args), w)?;
            }
            Some(Picked::StructuralClone) => w.u8(2),
            Some(Picked::Builtin) => w.u8(3),
        }
        Some(())
    }

    /// What the build says once (`pkg.mono.asked.Start`).
    fn start(&self, w: &mut Message<'_>) -> Option<()> {
        let known = &self.run.known;
        let (drop_trait, drop_method) = (known.drop_trait, known.drop_method);
        let sealed = self.sealed();
        let host = self.host_items();
        let b = &host.boundary;
        let (templates, structure) = self.private_templates();
        self.rows(w, |rows| {
            for def in [
                known.option,
                known.suspend,
                drop_trait,
                drop_method,
                known.copy_clone,
                known.debug,
                sealed.any,
                sealed.any_val,
                sealed.any_ref,
                sealed.inspectable,
                sealed.tuple,
                sealed.fn_trait,
                sealed.fn_mut_trait,
                sealed.structure,
                sealed.union_type,
                sealed.static_bound,
                sealed.copy,
                sealed.clone,
                sealed.list,
                sealed.map,
                sealed.suspend,
                sealed.marker,
                sealed.send,
                sealed.sync,
                sealed.wire,
                sealed.remote,
                sealed.ptr,
                host.encode,
                host.decode,
                host.package_encode,
                host.package_decode,
                host.host_provider,
                b.as_span,
                b.span_base,
                b.span_len,
                b.room,
                b.run_of_room,
                b.from_list,
                b.list_with_capacity,
                b.extend_run,
                b.from_map,
                b.map_with_capacity,
                b.insert,
                b.iterable,
                b.into_iter,
                b.iterator,
                b.next,
                b.exact,
                b.len,
            ] {
                rows.def(def);
            }
            if let Some((number, run, serve, wire)) = opt(self.crossing_items(), &mut rows.words) {
                for def in [number, run, serve, wire] {
                    rows.def(def);
                }
            }
            if let Some((pick, serve)) = opt(self.step_items(), &mut rows.words) {
                rows.def(pick);
                rows.def(serve);
            }
            rows.def(structure);
            rows.def(self.run.known.stub);
            let names = self.run.names();
            for name in [
                hd_wasm::FLOAT_POW_F32,
                hd_wasm::FLOAT_POW_F64,
                hd_wasm::FLOAT_REM_F64,
            ] {
                rows.def(names.item(hd_wasm::FLOAT_MODULE, name));
            }
            rows.count(templates.len());
            for &(own, method, trait_) in templates {
                for def in [own, method, trait_] {
                    rows.def(def);
                }
            }
            rows.words
                .u8(u8::from(self.run.gates.runs(Step::FactProofs)));
            rows.words.u8(u8::from(self.run.summaries.is_some()));
            Some(())
        })
    }

    /// The record of `def` (`pkg.mono.asked.Declared`).
    fn declared(&self, def: DefId, rows: &mut Rows<'_>) -> Option<()> {
        let intrinsic = ProgramEnv::intrinsic(self, def);
        let template = self.template_method(def).unwrap_or(def);
        rows.words.u32(flags(&[
            self.has_body(def),
            ProgramEnv::suspends(self, def),
            self.is_derived_newtype_impl(def),
            self.has_private_field(def),
            self.is_fact_find(def),
            self.run.is_std_def(def),
            self.run.is_std_def(template),
            self.where_bounded(def),
            self.raw_buffer(def),
            self.vector(def).is_some(),
            self.has_drop(def),
            self.cold_transfer_adapter(def),
            (intrinsic.as_deref()).is_some_and(hd_iface::intrinsics::crosses_host),
        ]));
        rows.def(self.generics_owner(def));
        if let Some((owner, n)) = opt(self.parent(def), &mut rows.words) {
            rows.def(owner);
            rows.count(n);
        }
        if let Some((self_ty, args, n)) = opt(self.impl_head(def), &mut rows.words) {
            rows.ty(self_ty)?;
            rows.list(args)?;
            rows.count(n);
        }
        rows.count(self.trait_arity(def));
        rows.flags(&self.generic_rows(def));
        if let Some(bounded) = opt(self.bounded(def), &mut rows.words) {
            rows.flags(&bounded);
        }
        rows.defs(&self.trait_methods(def));
        rows.types(self.supertraits(def))?;
        rows.defs(&self.trait_assocs(def));
        rows.maybe_types(self.params(def).as_deref())?;
        rows.maybe_ty(self.ret(def))?;
        let row = self
            .sig(def)
            .map(|s| self.run.pool.intern_ty(&TyData::Row(s.row)));
        rows.maybe_ty(row)?;
        // An init's keys are its checked body's.
        rows.types(&if row.is_none() {
            self.init_keys(def)
        } else {
            Vec::new()
        })?;
        rows.maybe_types(self.data_fields(def).as_deref())?;
        if let Some(variants) = opt(self.enum_declared(def), &mut rows.words) {
            rows.count(variants.len());
            (variants.iter()).try_for_each(|payload| rows.types(payload))?;
        }
        rows.maybe_ty(self.newtype_base(def))?;
        if let Some(key) = opt(intrinsic, &mut rows.words) {
            rows.words.str(&key);
        }
        rows.words
            .u32(self.builtin(def).map_or(NONE, |op| op as u32));
        rows.def(self.drop_impl(def).unwrap_or(DefId::NONE));
        Some(())
    }
}
