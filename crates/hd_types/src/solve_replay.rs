//! A recorder of one body's trait-solver goals and their answers: the
//! self-hosted solver's equivalence check (#3384, the `solve` view of
//! `crates/hd_driver/tests/selfhost.rs`), beside the unifier's
//! ([`crate::replay`]).
//!
//! A recording body's memos ([`crate::solver::BodyMemo::recording`]) carry
//! the recorder, and each `solve` call on one adds an event: the memo, the
//! environment, the goal, the fuel it had, its answer and the fuel left.
//! The recording also holds what a solver must read to answer those goals:
//! the impl rows each probe returned with where it found them, the units
//! that own what the probes named, and the declarations the
//! compiler-supplied rows asked for. The real solve cannot say, since the
//! run's memo answers a goal another body asked first, so the recorder
//! solves each goal a second time on memos of its own, which start empty
//! with the body, and logs what that solve reads.
//!
//! `selfhost/src/types/solve_replay.hd` rebuilds the tables, solves the
//! goals in order on fresh memos, and prints each answer and fuel balance
//! that differs from the recorded one. By rule TS-5 neither depends on
//! what a memo already held, so the replay also checks that rule on every
//! body.
//!
//! The module is compiled only with the `testing` feature. There, a solve
//! on a memo with no recorder pays one branch, and a candidate probe one
//! thread-local read.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::wire::Writer;
use hd_base::{DefId, Fuel, HashMap, UnitId};
use hd_intern::{PathTable, ShardedInterner};

use crate::lookup::{ImplView, OWN_TABLE};
use crate::pool::{Ty, TyList, Types};
use crate::sealed::{CopyDecl, Declarations, SealedTraits, TypeDecl};
use crate::solver::{
    Answer, BodyMemo, CanonGoal, Evidence, FailReason, GlobalMemo, Goal, GoalKind, ImplOrigin,
    ImplRef, MemberOn, MemberStep, ParamEnv, PlanStep, RegionObligations, SolveCx,
};
use crate::wire::TableWriter;

const NONE: u32 = u32::MAX;

/// The row was found through the universe's unowned rows.
const UNOWNED: u8 = 1;
/// The row was found through the candidate directory.
const DIRECTORY: u8 = 2;

/// One impl row a probe returned.
#[derive(Debug)]
struct RowRec {
    found: u8,
    trait_: DefId,
    def: DefId,
    n_params: u8,
    head_self: Ty,
    head_args: TyList,
    head_outlives: bool,
    self_head_params: bool,
    plan: Vec<PlanStep>,
    assoc: Vec<(DefId, Ty)>,
    origin: ImplOrigin,
    /// A block-local impl's extent.
    extent: Option<(u32, u32)>,
}

/// What the recorder's own solves read, by content.
#[derive(Debug, Default)]
struct Reads {
    rows: BTreeMap<(u32, u32), RowRec>,
    owners: BTreeMap<u32, u32>,
    arity: BTreeMap<u32, usize>,
    plans: BTreeMap<u32, Option<Arc<[MemberStep]>>>,
    type_decl: BTreeMap<u32, TypeDecl>,
    supers: BTreeMap<u32, Vec<Ty>>,
    copy_decl: BTreeMap<u32, CopyDecl>,
    /// The yes-or-no questions, by question, definition and operand.
    facts: BTreeMap<(u8, u32, u32), bool>,
}

/// The questions of [`Reads::facts`].
mod fact {
    pub const UNAVAILABLE: u8 = 0;
    pub const UNAVAILABLE_REF: u8 = 1;
    pub const LOCAL: u8 = 2;
    pub const CONST_SLOT: u8 = 3;
    pub const NO_AUTO_CLONE: u8 = 4;
    pub const NEEDS_COPY: u8 = 5;
}

thread_local! {
    /// The log of the recorder's solve in progress on this thread.
    static LOG: RefCell<Option<Reads>> = const { RefCell::new(None) };
}

fn log(f: impl FnOnce(&mut Reads)) {
    LOG.with_borrow_mut(|l| {
        if let Some(l) = l {
            f(l);
        }
    });
}

/// Logs a candidate probe: `refs` holds the owner tables' rows up to
/// `owned`, then the unowned ones up to `unowned`, then the directory's.
pub(crate) fn probed(
    v: &ImplView<'_>,
    pool: Types<'_>,
    (trait_, self_ty, args): (DefId, Ty, &[Ty]),
    refs: &[ImplRef],
    (owned, unowned): (usize, usize),
) {
    log(|l| {
        let mut own = |d: DefId, u: Option<UnitId>| {
            if let Some(u) = u {
                l.owners.insert(d.raw(), u.raw());
            }
        };
        own(trait_, v.owners.owner(v.paths, trait_));
        for &t in std::iter::once(&self_ty).chain(args) {
            if let crate::solver::HeadKey::Ctor(d) = crate::solver::HeadKey::of(pool, t) {
                own(d, v.owners.owner(v.paths, d));
            }
        }
        for (k, r) in refs.iter().enumerate() {
            let table = if r.module == OWN_TABLE {
                v.own
            } else {
                v.units.get(r.module.raw() as usize).map(|u| &u.table)
            };
            let Some(t) = table else { continue };
            let i = r.row as usize;
            let rec = l
                .rows
                .entry((r.module.raw(), r.row))
                .or_insert_with(|| RowRec {
                    found: 0,
                    trait_: t.trait_[i],
                    def: t.def[i],
                    n_params: t.n_params[i],
                    head_self: t.head_self[i],
                    head_args: t.head_args[i],
                    head_outlives: t.head_outlives.get(i).copied().unwrap_or(false),
                    self_head_params: t.self_head_params.get(i).copied().unwrap_or(false),
                    plan: t.plan[i].clone(),
                    assoc: t.assoc[i].clone(),
                    origin: t.origin[i],
                    extent: v.hidden.extents.and_then(|e| e.get(&t.def[i])).copied(),
                });
            if k >= unowned {
                rec.found |= DIRECTORY;
            } else if k >= owned {
                rec.found |= UNOWNED;
            }
        }
    });
}

/// Logs a trait's number of arguments.
pub(crate) fn arity(trait_: DefId, n: usize) {
    log(|l| {
        l.arity.insert(trait_.raw(), n);
    });
}

/// Logs a tuple template's member steps.
pub(crate) fn tuple_plan(template: DefId, steps: Option<&Arc<[MemberStep]>>) {
    log(|l| {
        l.plans.insert(template.raw(), steps.cloned());
    });
}

/// The declarations of a context, each answer logged.
struct Logged<'a>(&'a dyn Declarations);

impl Logged<'_> {
    fn fact(question: u8, def: DefId, operand: u32, yes: bool) -> bool {
        log(|l| {
            l.facts.insert((question, def.raw(), operand), yes);
        });
        yes
    }
}

impl Declarations for Logged<'_> {
    fn sealed(&self) -> &SealedTraits {
        self.0.sealed()
    }
    fn type_decl(&self, def: DefId) -> TypeDecl {
        let d = self.0.type_decl(def);
        log(|l| {
            l.type_decl.insert(def.raw(), d);
        });
        d
    }
    fn supertraits(&self, trait_: DefId) -> &[Ty] {
        let s = self.0.supertraits(trait_);
        log(|l| {
            l.supers.entry(trait_.raw()).or_insert_with(|| s.to_vec());
        });
        s
    }
    fn has_unavailable_member(&self, t: DefId) -> bool {
        Self::fact(fact::UNAVAILABLE, t, 0, self.0.has_unavailable_member(t))
    }
    fn has_unavailable_reference_member(&self, t: DefId, mutable: bool) -> bool {
        let yes = self.0.has_unavailable_reference_member(t, mutable);
        Self::fact(fact::UNAVAILABLE_REF, t, u32::from(mutable), yes)
    }
    fn is_local(&self, def: DefId) -> bool {
        Self::fact(fact::LOCAL, def, 0, self.0.is_local(def))
    }
    fn is_const_slot(&self, def: DefId, index: usize) -> bool {
        let yes = self.0.is_const_slot(def, index);
        Self::fact(fact::CONST_SLOT, def, crate::word(index), yes)
    }
    fn copy_decl(&self, def: DefId) -> CopyDecl {
        let d = self.0.copy_decl(def);
        log(|l| {
            l.copy_decl.insert(def.raw(), d.clone());
        });
        d
    }
    fn excludes_auto_clone(&self, def: DefId) -> bool {
        let yes = self.0.excludes_auto_clone(def);
        Self::fact(fact::NO_AUTO_CLONE, def, 0, yes)
    }
    fn trait_requires_copy(&self, t: DefId) -> bool {
        Self::fact(fact::NEEDS_COPY, t, 0, self.0.trait_requires_copy(t))
    }
}

/// An environment's last clause and the environment before it.
type Link = (u32, Ty, DefId, TyList, Vec<(DefId, Ty)>);

#[derive(Debug)]
struct Event {
    memo: u32,
    env: u32,
    /// The byte the context stands at, which decides the local impls seen.
    at: u32,
    goal: Goal,
    before: u64,
    answer: Answer,
    after: u64,
}

/// One body's recorded goals.
#[derive(Default)]
pub struct Recorder {
    events: Vec<Event>,
    sealed: SealedTraits,
    reads: Reads,
    links: HashMap<Link, u32>,
    chain: Vec<Link>,
    /// The recorder's own run and body memos.
    global: GlobalMemo,
    memos: Vec<BodyMemo>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Recorder({} goals)", self.events.len())
    }
}

/// A body memo's place in its body's recorder.
#[derive(Clone, Debug)]
pub struct Memo {
    rec: Arc<Mutex<Recorder>>,
    id: u32,
}

impl Memo {
    /// A new memo's place in `rec`.
    #[must_use]
    pub fn new(rec: &Arc<Mutex<Recorder>>) -> Self {
        let mut r = rec.lock().unwrap_or_else(PoisonError::into_inner);
        r.memos.push(BodyMemo::default());
        Memo {
            rec: Arc::clone(rec),
            id: crate::word(r.memos.len() - 1),
        }
    }

    /// The place of a memo that takes this one's.
    #[must_use]
    pub fn renewed(&self) -> Self {
        Memo::new(&self.rec)
    }

    /// Records one answered goal of this memo's body.
    pub(crate) fn record(&self, cx: &SolveCx<'_>, goal: &Goal, fuel: (u64, u64), answer: &Answer) {
        let mut r = self.rec.lock().unwrap_or_else(PoisonError::into_inner);
        r.record(self.id, cx, goal, fuel, answer);
    }
}

impl Recorder {
    fn record(
        &mut self,
        memo: u32,
        cx: &SolveCx<'_>,
        goal: &Goal,
        (before, after): (u64, u64),
        answer: &Answer,
    ) {
        let crate::lookup::Impls::Owned(view) = cx.impls;
        let mut env = 0;
        let mut own = ParamEnv::default();
        for (self_ty, trait_, args, bindings) in cx.env.clauses() {
            own.push(self_ty, trait_, args, bindings.to_vec());
            let link = (env, self_ty, trait_, args, bindings.to_vec());
            let next = crate::word(self.links.len() + 1);
            env = *self.links.entry(link).or_insert_with_key(|link| {
                self.chain.push(link.clone());
                next
            });
        }
        own.renew_key(&self.global);
        self.sealed = *cx.decls.sealed();
        LOG.set(Some(std::mem::take(&mut self.reads)));
        let mut fuel = Fuel::new(before);
        // Its answer is checked below; the real one is the recorded one.
        let cold = crate::solver::solve_unrecorded(
            &mut SolveCx {
                pool: cx.pool,
                env: &own,
                universe: cx.universe,
                impls: cx.impls,
                decls: &Logged(cx.decls),
                body_memo: &mut self.memos[memo as usize],
                global: &self.global,
            },
            goal,
            &mut fuel,
        );
        self.reads = LOG.take().unwrap_or_default();
        // Rule TS-5: neither the answer nor its cost depends on what the
        // memos held.
        assert_eq!(
            fuel.left(),
            after,
            "rule TS-5: {goal:?} costs more or less on a cold memo"
        );
        let same = |a: &Answer| std::mem::discriminant(a) == std::mem::discriminant(answer);
        assert!(
            cold.is_ok_and(|a| same(&a)),
            "rule TS-5: {goal:?} answers differently on a cold memo"
        );
        self.events.push(Event {
            memo,
            env,
            at: view.hidden.at,
            goal: goal.clone(),
            before,
            answer: answer.clone(),
            after,
        });
    }

    /// The recording's bytes: the tables of every type and path it names,
    /// then the sealed traits, the logged reads, the environments, the
    /// deferred static proofs, and the events. `None` when a type cannot
    /// be written. Cost: one visit per distinct type and proof node, one
    /// row per word.
    pub fn encode(
        &self,
        types: Types<'_>,
        paths: &PathTable,
        syms: &ShardedInterner,
    ) -> Option<Vec<u8>> {
        let mut e = Encoder {
            tw: TableWriter::with_variables(types, paths, syms),
            w: Writer::default(),
            rows: (self.reads.rows.keys().zip(0u32..))
                .map(|(&k, i)| (k, i))
                .collect(),
            proofs: HashMap::default(),
        };
        if !self.events.is_empty() {
            self.encode_all(&mut e)?;
        }
        let mut w = Writer::default();
        e.tw.write(&mut w);
        w.len_of(&self.events);
        w.bytes.extend_from_slice(&e.w.bytes);
        Some(w.bytes)
    }

    fn encode_all(&self, e: &mut Encoder<'_>) -> Option<()> {
        let s = &self.sealed;
        for d in [
            s.any,
            s.any_val,
            s.any_ref,
            s.inspectable,
            s.tuple,
            s.fn_trait,
            s.fn_mut_trait,
            s.structure,
            s.union_type,
            s.static_bound,
            s.copy,
            s.clone,
            s.list,
            s.map,
            s.suspend,
            s.marker,
            s.send,
            s.sync,
            s.wire,
            s.remote,
            s.ptr,
        ] {
            e.def(d);
        }
        self.reads.encode(e)?;
        e.w.len_of(&self.chain);
        for (parent, self_ty, trait_, args, bindings) in &self.chain {
            e.w.u32(*parent);
            e.ty(*self_ty)?;
            e.def(*trait_);
            e.list(*args)?;
            e.bindings(bindings)?;
        }
        let mut proofs = Vec::new();
        for ev in &self.events {
            match &ev.answer {
                Answer::Holds { obligations, .. } => e.number(obligations, &mut proofs),
                Answer::Candidates(cands) => {
                    for c in cands {
                        e.number(&c.obligations, &mut proofs);
                    }
                }
                Answer::Fails(_)
                | Answer::Stalled { .. }
                | Answer::Overflow
                | Answer::OutOfFuel => {}
            }
        }
        e.w.len_of(&proofs);
        for p in &proofs {
            let (row, args, steps) = p.parts()?;
            match row {
                Some(r) => e.impl_ref(r)?,
                None => e.w.u32(NONE),
            }
            e.list(args)?;
            e.w.len_of(steps);
            for (step, p) in steps {
                e.w.u32(u32::from(*step));
                e.w.u32(e.proofs[&p.key()]);
            }
        }
        for ev in &self.events {
            e.w.u32(ev.memo);
            e.w.u32(ev.env);
            e.w.u32(ev.at);
            e.goal(&ev.goal)?;
            e.w.u64(ev.before);
            e.w.u64(ev.after);
            e.answer(&ev.answer)?;
        }
        Some(())
    }
}

impl Reads {
    fn encode(&self, e: &mut Encoder<'_>) -> Option<()> {
        e.count(self.rows.len());
        for (&(module, _), r) in &self.rows {
            e.w.u32(module);
            e.w.u8(r.found);
            e.def(r.trait_);
            e.def(r.def);
            e.w.u8(r.n_params);
            e.ty(r.head_self)?;
            e.list(r.head_args)?;
            e.w.u8(u8::from(r.head_outlives));
            e.w.u8(u8::from(r.self_head_params));
            e.w.len_of(&r.plan);
            for step in &r.plan {
                e.step(step)?;
            }
            e.bindings(&r.assoc)?;
            e.origin(r.origin);
            // An impl that is not block-local is seen everywhere.
            let (lo, hi) = r.extent.unwrap_or((0, NONE));
            e.w.u32(lo);
            e.w.u32(hi);
        }
        e.count(self.owners.len());
        for (&d, &u) in &self.owners {
            e.def(DefId::from_raw(d));
            e.w.u32(u);
        }
        e.count(self.arity.len());
        for (&d, &n) in &self.arity {
            e.def(DefId::from_raw(d));
            e.w.u32(crate::word(n));
        }
        e.count(self.plans.len());
        for (&d, steps) in &self.plans {
            e.def(DefId::from_raw(d));
            e.w.u8(u8::from(steps.is_some()));
            let steps = steps.as_deref().unwrap_or(&[]);
            e.w.len_of(steps);
            for s in steps {
                e.w.u8(match s.on {
                    MemberOn::Elements => 0,
                    MemberOn::RestItem => 1,
                    MemberOn::RestList => 2,
                });
                e.def(s.trait_);
                e.list(s.args)?;
            }
        }
        e.count(self.type_decl.len());
        for (&d, decl) in &self.type_decl {
            e.def(DefId::from_raw(d));
            match decl {
                TypeDecl::Builtin => e.w.u8(0),
                TypeDecl::Struct => e.w.u8(1),
                TypeDecl::Enum => e.w.u8(2),
                TypeDecl::Newtype(base) => {
                    e.w.u8(3);
                    e.ty(*base)?;
                }
            }
        }
        e.count(self.supers.len());
        for (&d, supers) in &self.supers {
            e.def(DefId::from_raw(d));
            e.tys(supers)?;
        }
        e.count(self.copy_decl.len());
        for (&d, decl) in &self.copy_decl {
            e.def(DefId::from_raw(d));
            match decl {
                CopyDecl::Copies => e.w.u8(0),
                CopyDecl::NotCopy(ms) => {
                    e.w.u8(1);
                    e.tys(ms)?;
                }
                CopyDecl::Members(ms) => {
                    e.w.u8(2);
                    e.tys(ms)?;
                }
            }
        }
        e.count(self.facts.len());
        for (&(question, d, operand), &yes) in &self.facts {
            e.w.u8(question);
            e.def(DefId::from_raw(d));
            e.w.u32(operand);
            e.w.u8(u8::from(yes));
        }
        Some(())
    }
}

/// The recording being written: its tables, its words, and the numbers of
/// its impl rows and proof nodes.
struct Encoder<'a> {
    tw: TableWriter<'a>,
    w: Writer,
    rows: HashMap<(u32, u32), u32>,
    /// Each proof node's number from 1, by [`RegionObligations::key`].
    proofs: HashMap<usize, u32>,
}

impl Encoder<'_> {
    fn count(&mut self, n: usize) {
        self.w.u32(crate::word(n));
    }

    fn def(&mut self, d: DefId) {
        let row = self.tw.def(d);
        self.w.u32(row);
    }

    fn ty(&mut self, t: Ty) -> Option<()> {
        let row = self.tw.ty(t).ok()?;
        self.w.u32(row);
        Some(())
    }

    fn list(&mut self, l: TyList) -> Option<()> {
        let row = self.tw.list(l).ok()?;
        self.w.u32(row);
        Some(())
    }

    fn tys(&mut self, ts: &[Ty]) -> Option<()> {
        self.w.len_of(ts);
        ts.iter().try_for_each(|&t| self.ty(t))
    }

    fn bindings(&mut self, bs: &[(DefId, Ty)]) -> Option<()> {
        self.w.len_of(bs);
        bs.iter().try_for_each(|&(d, t)| {
            self.def(d);
            self.ty(t)
        })
    }

    /// A row a goal's answer names, by its place among the logged rows: a
    /// row no probe returned is a recorder bug, and leaves no recording.
    fn impl_ref(&mut self, r: ImplRef) -> Option<()> {
        let i = *self.rows.get(&(r.module.raw(), r.row))?;
        self.w.u32(i);
        Some(())
    }

    fn step(&mut self, s: &PlanStep) -> Option<()> {
        match *s {
            PlanStep::Bound {
                param,
                trait_,
                args,
            } => {
                self.w.u8(0);
                self.w.u8(param);
                self.def(trait_);
                self.list(args)
            }
            PlanStep::Bind {
                param,
                trait_,
                args,
                assoc,
                target,
            } => {
                self.w.u8(1);
                self.w.u8(param);
                self.def(trait_);
                self.list(args)?;
                self.def(assoc);
                self.w.u8(target);
                Some(())
            }
            PlanStep::Call {
                param,
                args,
                suspend,
            } => {
                self.w.u8(2);
                self.w.u8(param);
                self.def(suspend);
                self.list(args)
            }
        }
    }

    fn origin(&mut self, o: ImplOrigin) {
        match o {
            ImplOrigin::Written => self.w.u8(0),
            ImplOrigin::Derived { template } => {
                self.w.u8(1);
                self.def(template);
            }
            ImplOrigin::Delegated { field } => {
                self.w.u8(2);
                self.w.u32(u32::from(field));
            }
            ImplOrigin::Error => self.w.u8(3),
            ImplOrigin::NumericFamily => self.w.u8(4),
            ImplOrigin::TupleTemplate => self.w.u8(5),
            ImplOrigin::UnionTemplate => self.w.u8(6),
        }
    }

    /// Numbers the nodes of `root` not numbered yet, each after the ones
    /// its steps name.
    fn number(&mut self, root: &RegionObligations, out: &mut Vec<RegionObligations>) {
        self.proofs.entry(0).or_insert(0);
        let mut work = vec![(root.clone(), false)];
        while let Some((p, exit)) = work.pop() {
            if self.proofs.contains_key(&p.key()) {
                continue;
            }
            if exit {
                self.proofs.insert(p.key(), crate::word(out.len() + 1));
                out.push(p);
                continue;
            }
            let below: Vec<_> = (p.parts().into_iter())
                .flat_map(|(_, _, steps)| steps)
                .map(|(_, s)| (s.clone(), false))
                .collect();
            work.push((p, true));
            work.extend(below);
        }
    }

    fn goal(&mut self, g: &Goal) -> Option<()> {
        match g {
            Goal::Implements { tref, bindings } => {
                self.w.u8(0);
                self.def(tref.trait_);
                self.ty(tref.self_ty)?;
                self.list(tref.args)?;
                self.w.u8(u8::from(bindings.is_empty()));
            }
            Goal::Instantiations { self_ty, trait_ } => {
                self.w.u8(1);
                self.def(*trait_);
                self.ty(*self_ty)?;
            }
            Goal::Methods {
                receiver, traits, ..
            } => {
                self.w.u8(2);
                self.ty(*receiver)?;
                self.w.len_of(traits);
                for &t in traits {
                    self.def(t);
                }
            }
        }
        Some(())
    }

    fn learned(&mut self, learned: &[(hd_base::InferVar, Ty)]) -> Option<()> {
        self.w.len_of(learned);
        learned.iter().try_for_each(|&(v, t)| {
            self.w.u32(v.raw());
            self.ty(t)
        })
    }

    fn answer(&mut self, a: &Answer) -> Option<()> {
        match a {
            Answer::Holds {
                obligations,
                evidence,
                learned,
            } => {
                self.w.u8(0);
                self.w.u32(self.proofs[&obligations.key()]);
                self.evidence(evidence)?;
                self.learned(learned)
            }
            Answer::Candidates(cands) => {
                self.w.u8(1);
                self.w.len_of(cands);
                cands.iter().try_for_each(|c| {
                    self.w.u32(self.proofs[&c.obligations.key()]);
                    self.impl_ref(c.row)?;
                    self.w.u8(c.n_fresh);
                    self.list(c.impl_args)?;
                    self.list(c.args)?;
                    self.w.len_of(&c.residual);
                    for &s in &c.residual {
                        self.w.u32(u32::from(s));
                    }
                    Some(())
                })
            }
            Answer::Fails(info) => {
                self.w.u8(2);
                self.leaf(&info.leaf)?;
                self.w.len_of(&info.chain);
                for s in &info.chain {
                    self.impl_ref(s.impl_row)?;
                    self.w.u32(u32::from(s.step));
                    self.origin(s.origin);
                }
                match info.reason {
                    FailReason::NoImpl => self.w.u8(0),
                    FailReason::NotInspectable { arg } => {
                        self.w.u8(1);
                        self.ty(arg)?;
                    }
                    FailReason::WrongCategory => self.w.u8(2),
                    FailReason::TypeTooLarge => self.w.u8(3),
                }
                self.learned(&info.learned)
            }
            Answer::Stalled { on, learned } => {
                self.w.u8(3);
                self.w.len_of(on);
                for v in on {
                    self.w.u32(v.raw());
                }
                self.learned(learned)
            }
            Answer::Overflow => {
                self.w.u8(4);
                Some(())
            }
            Answer::OutOfFuel => {
                self.w.u8(5);
                Some(())
            }
        }
    }

    fn evidence(&mut self, e: &Evidence) -> Option<()> {
        match e {
            Evidence::Impl { row, args } => {
                self.w.u8(0);
                self.impl_ref(*row)?;
                self.list(*args)?;
            }
            Evidence::Bound { param, index } => {
                self.w.u8(1);
                self.def(param.owner);
                self.w.u32(u32::from(param.index));
                self.w.u32(u32::from(*index));
            }
            Evidence::TraitValue { trait_ } => {
                self.w.u8(2);
                self.def(*trait_);
            }
            Evidence::Builtin(b) => {
                self.w.u8(3);
                self.w.u8(*b as u8);
            }
            Evidence::Poison => self.w.u8(4),
        }
        Some(())
    }

    fn leaf(&mut self, g: &CanonGoal) -> Option<()> {
        self.w.u8(match g.kind {
            GoalKind::Implements => 0,
            GoalKind::Instantiations => 1,
        });
        self.w.u32(g.n_vars);
        self.def(g.trait_);
        self.ty(g.self_ty)?;
        self.list(g.args)
    }
}
