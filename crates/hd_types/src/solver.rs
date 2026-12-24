//! The trait solver's types and entry points (`crates/hd_check/DESIGN.md` (trait solver) §1.3, §2,
//! §3, §6, §7, §8, §10, §12). The goal, candidate, memo, evidence and
//! failure records are real definitions; `solve` and `select` are the
//! table solver: impl heads matched with their bound plans, and the
//! `Instantiations` and `Methods` goals' candidate schemes (§6.5), over
//! canonical goals memoized per body and per run (§7: heights, cycles,
//! fuel charged per proof node); the projection goal is still not
//! implemented (the checker normalizes).

use crate::ANON_SUM;
use crate::AdtId;
use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::{
    AppendVec, DefId, Fuel, InferVar, ModuleId, NotImplemented, Stage, StageResult, Symbol,
};

pub use crate::lookup::{
    ImplView, Impls, OWN_TABLE, OwnerMap, RefTable, TableAt, UnitImpls, UniverseImpls,
    UniverseReads, open_arg, unit_table,
};
use crate::pool::{Inputs, ParamRef, Prim, Ty, TyData, TyList, Types};
use crate::sealed::Row;
pub use crate::sealed::{CopyDecl, Declarations, SealedTraits, TypeDecl};

/// Deferred static requirements of a successful proof. Impl edges retain
/// positions through their selected row and plan step, not type equality.
#[derive(Clone, Default)]
pub struct RegionObligations(Option<std::sync::Arc<RegionProof>>);

pub type RegionParts<'a> = (Option<ImplRef>, TyList, &'a [(u16, RegionObligations)]);

struct RegionProof {
    row: Option<ImplRef>,
    args: TyList,
    steps: Vec<(u16, RegionObligations)>,
    flags: u8,
}

impl RegionObligations {
    #[must_use]
    pub fn key(&self) -> usize {
        self.0
            .as_ref()
            .map_or(0, |p| std::sync::Arc::as_ptr(p) as usize)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// None is the static leaf; Some supplies the selected impl inputs.
    #[must_use]
    pub fn parts(&self) -> Option<RegionParts<'_>> {
        self.0.as_ref().map(|p| (p.row, p.args, p.steps.as_slice()))
    }

    fn new(pool: Types<'_>, row: Option<ImplRef>, args: TyList, steps: Vec<(u16, Self)>) -> Self {
        let flags = u8::from(pool.list_has_infer(args))
            | (u8::from(pool.list_has_canon(args)) << 1)
            | (u8::from(pool.list_has_param(args)) << 2)
            | steps.iter().fold(0, |f, (_, p)| f | p.flags());
        Self(Some(std::sync::Arc::new(RegionProof {
            row,
            args,
            steps,
            flags,
        })))
    }

    fn flags(&self) -> u8 {
        self.0.as_ref().map_or(0, |p| p.flags)
    }

    /// Instantiate a retained candidate proof once it is selected.
    #[must_use]
    pub fn subst(&self, pool: Types<'_>, owner: DefId, args: &[Ty]) -> Self {
        let mapped = self.try_map(pool, 4, |list| {
            let values: Vec<_> = pool
                .list_items(list)
                .iter()
                .map(|&t| pool.subst_owner(t, owner, args))
                .collect();
            Ok::<_, std::convert::Infallible>(pool.list(&values))
        });
        match mapped {
            Ok(p) => p,
            Err(never) => match never {},
        }
    }

    /// Each distinct node is mapped once. Closed memo replay is O(1).
    fn try_map<E>(
        &self,
        pool: Types<'_>,
        flag: u8,
        mut map: impl FnMut(TyList) -> Result<TyList, E>,
    ) -> Result<Self, E> {
        if self.flags() & flag == 0 {
            return Ok(self.clone());
        }
        let mut done = HashMap::<usize, Self>::default();
        let mut work = vec![(self, false)];
        while let Some((p, exit)) = work.pop() {
            if done.contains_key(&p.key()) {
                continue;
            }
            if p.flags() & flag == 0 {
                done.insert(p.key(), p.clone());
                continue;
            }
            let Some(node) = &p.0 else { continue };
            if exit {
                let steps = node
                    .steps
                    .iter()
                    .map(|(s, p)| (*s, done[&p.key()].clone()))
                    .collect();
                done.insert(p.key(), Self::new(pool, node.row, map(node.args)?, steps));
            } else {
                work.push((p, true));
                work.extend(node.steps.iter().map(|(_, p)| (p, false)));
            }
        }
        Ok(done[&self.key()].clone())
    }
}

impl PartialEq for RegionObligations {
    fn eq(&self, other: &Self) -> bool {
        // A retained proof is an opaque query-result handle. Equality
        // identifies that result, not independently equivalent derivations.
        self.key() == other.key()
    }
}
impl Eq for RegionObligations {}
impl std::fmt::Debug for RegionObligations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_empty() {
            "NoOutlivesRequirement"
        } else {
            "DeferredOutlivesRequirement"
        })
    }
}
impl Drop for RegionObligations {
    fn drop(&mut self) {
        let Some(root) = self.0.take() else { return };
        // Follow std Arc::into_inner's linked-list destructor, including
        // concurrent last owners; native stack depth never follows input.
        let Some(root) = std::sync::Arc::into_inner(root) else {
            return;
        };
        let mut pending = vec![root];
        while let Some(mut node) = pending.pop() {
            for (_, p) in &mut node.steps {
                if let Some(child) = p.0.take().and_then(std::sync::Arc::into_inner) {
                    pending.push(child);
                }
            }
        }
    }
}

/// A trait reference: `self_ty: trait_[args]` (§2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TraitRef {
    pub trait_: DefId,
    pub self_ty: Ty,
    pub args: TyList,
}

/// A trait reference with no variable and no parameter: codegen's input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConcreteTraitRef(pub TraitRef);

/// The three goals (§1.2). A projection is no goal: the checker
/// normalizes it (`Ck::normalize`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Goal {
    Implements {
        tref: TraitRef,
        bindings: Vec<(DefId, Ty)>,
    },
    Instantiations {
        self_ty: Ty,
        trait_: DefId,
    },
    /// The trait part of method lookup (§6.5): `traits` are the
    /// available traits that declare `name`, from the asking module's
    /// method index (what the memo key's availability part stands for),
    /// in content order. Inherent methods are the checker's.
    Methods {
        receiver: Ty,
        name: Symbol,
        traits: Vec<DefId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum GoalKind {
    Implements,
    Instantiations,
}

/// A canonical goal (§2.2): variables numbered as placeholders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CanonGoal {
    pub kind: GoalKind,
    pub n_vars: u32,
    pub trait_: DefId,
    pub self_ty: Ty,
    pub args: TyList,
}

/// Maps placeholders back to the asking body's variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CanonVars {
    pub map: Vec<InferVar>,
}

/// An interned elaborated environment (§2.3); `EMPTY` names no parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EnvKey(pub u32);

impl EnvKey {
    pub const EMPTY: EnvKey = EnvKey(0);
}

/// The elaborated parameter environment, as columns (§2.3). Clauses are
/// added only through [`ParamEnv::push`], which keeps two indexes: the
/// clauses on each self type, and the clause of each (self, trait,
/// arguments) triple present. A lookup and a duplicate check are each one
/// hash probe.
///
/// The clauses an associated type's bounds give a projection
/// (`trait.assoc.bound-use`) are added on demand, once per projection a
/// body or header names; [`ParamEnv::elaborated`] records which.
///
/// Its key ([`Self::key`]) is never stale: a change drops the keys of
/// the prefixes it touched, and [`Self::renew_key`] links only the
/// clauses after the longest prefix still keyed.
#[derive(Clone, Debug, Default)]
pub struct ParamEnv {
    /// The key of each clause prefix the last renewal covered: entry `i`
    /// names clauses `0..=i`.
    keys: Vec<EnvKey>,
    clause_self: Vec<Ty>,
    clause_trait: Vec<DefId>,
    clause_args: Vec<TyList>,
    clause_bindings: Vec<Vec<(DefId, Ty)>>,
    by_self: HashMap<Ty, Vec<u32>>,
    first_trait: HashMap<(Ty, DefId), u32>,
    present: HashMap<(Ty, DefId, TyList), u32>,
    /// The projections whose bounds are elaborated, in order, each with
    /// the clause count once it was: truncating below that count drops
    /// the record with the clauses.
    elaborated: Vec<(Ty, u32)>,
    elaborated_set: HashSet<Ty>,
    projection_walk: crate::walk_memo::WalkMemo<Ty, (Ty, DefId, Option<TyList>)>,
    projection_waits: HashMap<Ty, (Ty, DefId, Option<TyList>)>,
    /// How many truncations dropped clauses: an index over the clauses
    /// made at one count stays valid while this does, and needs only the
    /// clauses pushed since ([`Self::epoch`]).
    truncations: u64,
    /// How many pushes gave a present clause bindings it lacked: with
    /// [`Self::len`], whether the environment changed ([`Self::changes`]).
    merges: usize,
}

/// Two environments are equal when they hold the same clauses and have
/// elaborated the same projections; the keys, the walk memo and the
/// counters are derived from those, and a truncation renews them.
impl PartialEq for ParamEnv {
    fn eq(&self, other: &Self) -> bool {
        self.clause_self == other.clause_self
            && self.clause_trait == other.clause_trait
            && self.clause_args == other.clause_args
            && self.clause_bindings == other.clause_bindings
            && self.elaborated == other.elaborated
    }
}

impl ParamEnv {
    /// The number of truncations that dropped clauses so far: a reader's
    /// index of the clauses is valid while it is unchanged, and covers a
    /// prefix of each self type's list.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.truncations
    }

    /// A count that grows with every change [`Self::push`] makes: a
    /// clause appended or a binding merged.
    #[must_use]
    pub fn changes(&self) -> usize {
        self.clause_self.len() + self.merges
    }

    /// How many clauses the environment holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.clause_self.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clause_self.is_empty()
    }

    /// Appends a clause unless the same self type, trait and arguments
    /// are already present: whether the environment changed. A present
    /// clause takes the bindings it lacks
    /// (`trait.binding.meaning`): `IndexMut[K]` elaborates `Index[K]`
    /// with none, and a written `Index[K, Out = i32]` beside it still
    /// fixes `Out`, as rustc keeps a projection predicate beside its trait
    /// predicate. A binding already present wins. Cost: one hash probe,
    /// and a merge linear in the two binding lists.
    pub fn push(
        &mut self,
        self_ty: Ty,
        trait_: DefId,
        args: TyList,
        bindings: Vec<(DefId, Ty)>,
    ) -> bool {
        let i = self.clause_self.len();
        let at = u32::try_from(i).unwrap_or(u32::MAX);
        if let Some(&c) = self.present.get(&(self_ty, trait_, args)) {
            let have = &mut self.clause_bindings[c as usize];
            let before = have.len();
            if have.is_empty() {
                *have = bindings;
            } else if !bindings.is_empty() {
                let known: HashSet<DefId> = have.iter().map(|&(a, _)| a).collect();
                have.extend(bindings.into_iter().filter(|(a, _)| !known.contains(a)));
            }
            let merged = have.len() != before;
            self.merges += usize::from(merged);
            if merged {
                self.keys.truncate(c as usize);
            }
            return merged;
        }
        self.present.insert((self_ty, trait_, args), at);
        self.by_self.entry(self_ty).or_default().push(at);
        self.first_trait.entry((self_ty, trait_)).or_insert(at);
        self.clause_self.push(self_ty);
        self.clause_trait.push(trait_);
        self.clause_args.push(args);
        self.clause_bindings.push(bindings);
        self.projection_walk.changed((self_ty, trait_, Some(args)));
        self.projection_walk.changed((self_ty, trait_, None));
        true
    }

    /// The environment's key, if every clause is keyed: `None` after a
    /// change until [`Self::renew_key`].
    #[must_use]
    pub fn key(&self) -> Option<EnvKey> {
        (self.keys.len() == self.len()).then(|| self.keys.last().copied().unwrap_or(EnvKey::EMPTY))
    }

    /// Keys the clauses added since the longest prefix still keyed, one
    /// interning each under one lock: an unchanged environment costs one
    /// comparison, and `n` added bounds cost `n` links, never a pass over
    /// the earlier clauses.
    pub fn renew_key(&mut self, global: &GlobalMemo) -> EnvKey {
        if let Some(k) = self.key() {
            return k;
        }
        let mut m = global.envs.lock().unwrap_or_else(PoisonError::into_inner);
        crate::work::env_links(self.len() - self.keys.len());
        for i in self.keys.len()..self.len() {
            let parent = self.keys.last().copied().unwrap_or(EnvKey::EMPTY);
            self.keys.push(env_link(&mut m, parent, self, i));
        }
        self.keys.last().copied().unwrap_or(EnvKey::EMPTY)
    }

    /// The clauses, in order: self type, trait, arguments and bindings.
    #[cfg(feature = "testing")]
    pub(crate) fn clauses(&self) -> impl Iterator<Item = (Ty, DefId, TyList, &[(DefId, Ty)])> {
        (0..self.len()).map(|i| {
            (
                self.clause_self[i],
                self.clause_trait[i],
                self.clause_args[i],
                self.clause_bindings[i].as_slice(),
            )
        })
    }

    /// Whether a clause on `self_ty`, `trait_` and `args` is present.
    #[must_use]
    pub fn contains(&self, self_ty: Ty, trait_: DefId, args: TyList) -> bool {
        self.present.contains_key(&(self_ty, trait_, args))
    }

    /// The indices of the clauses on `self_ty`, in order.
    #[must_use]
    pub fn clauses_of(&self, self_ty: Ty) -> &[u32] {
        self.by_self.get(&self_ty).map_or(&[], Vec::as_slice)
    }

    /// The first clause on this self type and trait, regardless of arguments.
    /// One index probe; insertion and truncation retain declared order.
    #[must_use]
    pub fn first_clause(&self, self_ty: Ty, trait_: DefId) -> Option<u32> {
        self.first_trait.get(&(self_ty, trait_)).copied()
    }

    /// Drops the clauses from index `n` on, and the record of each
    /// projection elaborated into them. A self type's clause indices
    /// ascend, so the dropped ones are the tail of its list.
    pub fn truncate(&mut self, n: usize) {
        if n < self.clause_self.len() {
            self.truncations += 1;
        }
        let dropped = self
            .clause_self
            .drain(n..)
            .zip(self.clause_trait.drain(n..))
            .zip(self.clause_args.drain(n..));
        for ((s, t), a) in dropped {
            self.projection_walk.changed((s, t, Some(a)));
            self.projection_walk.changed((s, t, None));
            self.present.remove(&(s, t, a));
            if self
                .first_trait
                .get(&(s, t))
                .is_some_and(|&i| i as usize >= n)
            {
                self.first_trait.remove(&(s, t));
            }
            // Every clause's self type has its list (`push`).
            let list = self.by_self.entry(s).or_default();
            list.pop();
            if list.is_empty() {
                self.by_self.remove(&s);
            }
        }
        self.clause_bindings.truncate(n);
        self.keys.truncate(n);
        while let Some(&(p, end)) = self.elaborated.last()
            && end as usize > n
        {
            self.elaborated.pop();
            self.elaborated_set.remove(&p);
            self.projection_walk.forget(p);
        }
    }

    /// Whether the bounds of projection `p` are already elaborated.
    #[must_use]
    pub fn elaborated(&self, p: Ty) -> bool {
        self.elaborated_set.contains(&p)
    }

    /// Records that the bounds of projection `p` are now elaborated.
    pub fn mark_elaborated(&mut self, p: Ty) {
        if let Some(base) = self.projection_waits.remove(&p) {
            self.projection_walk.unwatch(base, p);
        }
        if self.elaborated_set.insert(p) {
            let end = u32::try_from(self.clause_self.len()).unwrap_or(u32::MAX);
            self.elaborated.push((p, end));
        }
    }

    /// Start a bounds walk only when its previous traversal is not valid.
    pub fn projection_scan_enter(&mut self, ty: Ty) -> bool {
        self.projection_walk.enter(ty)
    }
    /// A subtype's bounds walk is a dependency of its containing type's.
    pub fn projection_scan_child(&mut self, child: Ty, parent: Ty) {
        self.projection_walk.link(child, parent);
    }
    /// Complete a bounds traversal unless a child became stale during it.
    pub fn projection_scan_done(&mut self, ty: Ty) {
        self.projection_walk.finish(ty);
    }
    /// A missing clause on `base` must wake this projection's bounds walk.
    pub fn projection_scan_wait(&mut self, ty: Ty, base: Ty, trait_: DefId, args: Option<TyList>) {
        let key = (base, trait_, args);
        self.projection_waits.insert(ty, key);
        self.projection_walk.watch(key, ty);
    }

    #[must_use]
    pub fn clause_self(&self) -> &[Ty] {
        &self.clause_self
    }

    #[must_use]
    pub fn clause_trait(&self) -> &[DefId] {
        &self.clause_trait
    }

    #[must_use]
    pub fn clause_args(&self) -> &[TyList] {
        &self.clause_args
    }

    #[must_use]
    pub fn clause_bindings(&self) -> &[Vec<(DefId, Ty)>] {
        &self.clause_bindings
    }
}

/// The impl universe of a solving context (§3.2; `crates/hd_sched/DESIGN.md` §6.1): the
/// sorted units of its closure whose `arg_impls` section is not empty.
/// A run ID: it keys the memo, never a cache key or output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImplUniverseId(pub u32);

#[cfg(test)]
#[path = "../tests/support/universes.rs"]
mod universe_fixtures;
#[cfg(test)]
use universe_fixtures::ImplUniverses;

/// An impl head's index key (§3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeadKey {
    Ctor(DefId),
    Prim(Prim),
    Tuple(u32),
    TupleAny,
    UnionAny,
    Fn,
    SuspendFn,
    /// A reference by its kind, `mutable | counted << 1`: an impl for
    /// `&mut I` is a candidate only for a `&mut` receiver, as rustc's
    /// `SimplifiedType::Ref` and `Ptr` key it (`ref.read.auto.by-value`
    /// probes a reference's own impls on every call through one).
    Ref(u8),
    Param,
    Any,
}

impl HeadKey {
    /// The head key of a type: what a candidate lookup indexes by.
    #[must_use]
    pub fn of(pool: Types<'_>, t: Ty) -> HeadKey {
        match pool.get(t) {
            TyData::Adt(ANON_SUM, _) => HeadKey::UnionAny,
            TyData::Adt(AdtId::Product { rest: true }, _) => HeadKey::TupleAny,
            TyData::Adt(AdtId::Product { rest: false }, args) => {
                // ruled out: the interned list stores its member count as u32.
                HeadKey::Tuple(u32::try_from(pool.list_items(args).len()).expect("list length"))
            }
            TyData::Adt(AdtId::Declared(def), _) | TyData::TraitValue { def, .. } => {
                HeadKey::Ctor(def)
            }
            TyData::Prim(p) => HeadKey::Prim(p),

            TyData::Fn { suspends: true, .. } => HeadKey::SuspendFn,
            TyData::Fn { .. } => HeadKey::Fn,
            TyData::Ref {
                mutable, counted, ..
            } => HeadKey::Ref(u8::from(mutable) | u8::from(counted) << 1),
            TyData::Param(_) | TyData::Opaque { .. } => HeadKey::Param,
            _ => HeadKey::Any,
        }
    }

    /// A bucket code: rows of one trait are grouped by it (§3.3). It
    /// orders buckets inside a table only; candidates still come out in
    /// row order, so no raw id reaches an answer.
    #[must_use]
    pub fn code(self) -> u64 {
        let (tag, payload) = match self {
            HeadKey::Ctor(d) => (1, d.raw()),
            HeadKey::Prim(p) => (2, u32::from(p as u8)),
            HeadKey::Tuple(n) => (3, n),
            HeadKey::TupleAny => (4, 0),
            HeadKey::UnionAny => (5, 0),
            HeadKey::Fn => (6, 0),
            HeadKey::SuspendFn => (7, 0),
            HeadKey::Param => (8, 0),
            HeadKey::Any => (9, 0),
            HeadKey::Ref(kind) => (10, u32::from(kind)),
        };
        (tag << 32) | u64::from(payload)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImplOrigin {
    Written,
    Derived { template: DefId },
    Delegated { field: u16 },
    Error,
    NumericFamily,
    TupleTemplate,
    UnionTemplate,
}

/// A row of an impl table: module and row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImplRef {
    pub module: ModuleId,
    pub row: u32,
}

/// One step of an impl's bound plan (§3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanStep {
    Bound {
        param: u8,
        trait_: DefId,
        args: TyList,
    },
    /// `P < Tr[A, Name = Q]` with `Q` a bare impl parameter: `Q` is the
    /// normal form of `<P as Tr[A]>::Name` (`trait.overlap.constrained-binding`).
    Bind {
        param: u8,
        trait_: DefId,
        args: TyList,
        assoc: DefId,
        target: u8,
    },
    /// `P < Fn[I, O, $R]` or `FnMut`: a concrete `P`'s one callable
    /// instantiation fixes the impl parameters `I`, `O` and `R` name
    /// (`trait.overlap.constrained-binding`). `suspend` is `Suspend`, a
    /// suspending callable's constructor output.
    Call {
        param: u8,
        args: TyList,
        suspend: DefId,
    },
}

/// The member placeholder of a tuple template's member steps: the
/// parameter of the template at this index stands for the member that a
/// step asks about. The template's `T`, its parameter 0, stands for the
/// tuple.
pub const MEMBER_PARAM: u16 = u16::MAX;

/// Which members of a tuple a member step asks about
/// (`annot.walker.obligation`, `annot.walker.obligation.rest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberOn {
    /// Every element before a rest element.
    Elements,
    /// A rest element `List[I]...`, through its item type `I`: the walker
    /// implements `rest`, and the bound is `rest`'s.
    RestItem,
    /// A rest element `List[I]...`, as its `List[I]` member: the walker,
    /// describer or source does not implement `rest`, and the bound is
    /// `member`'s.
    RestList,
}

/// One member step of a tuple template's bound plan (§3.9): the
/// strengthened bound of the walker, describer or source the template
/// passes, over the template's `T` and [`MEMBER_PARAM`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MemberStep {
    pub on: MemberOn,
    pub trait_: DefId,
    pub args: TyList,
}

/// The member steps of tuple templates, computed once per template from
/// its body and the walker bounds it names (`annot.limit.interfaces`).
/// `None` when a context has no plan for the template: its member steps
/// are then not asked.
pub trait TuplePlans: Sync {
    fn tuple_plan(&self, template: DefId) -> Option<Arc<[MemberStep]>>;
}

fn member_goal(
    pool: Types<'_>,
    template: DefId,
    step: &MemberStep,
    target: Ty,
    member: Ty,
) -> TraitRef {
    let args = pool.list(
        &pool
            .list_items(step.args)
            .iter()
            .map(|a| {
                pool.subst(*a, &|p: ParamRef| match (p.owner == template, p.index) {
                    (true, MEMBER_PARAM) => Some(member),
                    (true, 0) => Some(target),
                    _ => None,
                })
            })
            .collect::<Vec<_>>(),
    );
    TraitRef {
        trait_: step.trait_,
        self_ty: member,
        args,
    }
}

/// The member goals of a positional template's plan at `target`, each
/// with its step index, numbered from `first` in the order the steps and
/// the members come (§3.9). Other target shapes ask none.
#[must_use]
pub fn positional_goals(
    pool: Types<'_>,
    template: DefId,
    steps: &[MemberStep],
    target: Ty,
    first: u16,
) -> Vec<(u16, TraitRef)> {
    let parts = match pool.get(target) {
        TyData::Adt(ANON_SUM, args) => Some((pool.list_items(args), None)),
        _ => pool.product_parts(target),
    };
    let Some((elems, rest)) = parts else {
        return Vec::new();
    };
    // The item type of a rest element `List[I]`.
    let item = rest
        .and_then(|r| pool.adt(r))
        .and_then(|(_, args)| match pool.list_items(args) {
            [i] => Some(*i),
            _ => None,
        });
    let mut out = Vec::new();
    let ask = |member: Ty, step: &MemberStep, out: &mut Vec<(u16, TraitRef)>| {
        let at = first.saturating_add(u16::try_from(out.len()).unwrap_or(u16::MAX));
        out.push((at, member_goal(pool, template, step, target, member)));
    };
    for step in steps {
        match step.on {
            MemberOn::Elements => {
                for e in elems {
                    ask(*e, step, &mut out);
                }
            }
            MemberOn::RestItem => {
                if let Some(i) = item {
                    ask(i, step, &mut out);
                }
            }
            MemberOn::RestList => {
                if let Some(r) = rest {
                    ask(r, step, &mut out);
                }
            }
        }
    }
    out
}

/// Fills the impl parameters that `Bind` steps fix from the projections
/// of parameters the head fixed; a projection that is not concrete yet
/// leaves its target as it was.
pub fn apply_binds(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: &ImplTable,
    row: usize,
    args: &mut [Option<Ty>],
) {
    apply_binds_in(pool, impls, t, row, args, &mut Reads::default());
}

/// Binds the parameters of impl `owner` in head patterns `pats` to the
/// parts of `goals` they stand for, with selection's own head match
/// (§3.4); a part that does not match binds nothing more. For callers
/// that already know the impl: the checker's instantiation graph, and a
/// choice the checker recorded. Cost: one visit per distinct pair of
/// pattern and goal nodes, shared by all of `pats`.
pub fn bind_head(
    pool: Types<'_>,
    owner: DefId,
    pats: &[Ty],
    goals: &[Ty],
    binds: &mut Vec<Option<Ty>>,
) {
    let node = MatchNode::List(pool.list(pats), pool.list(goals));
    match_nodes(pool, owner, node, binds, None);
}

/// The arguments of impl `row` of `t` at a goal it answers, as
/// [`Solver::select`] returns them in [`Selection::Impl`]: the head
/// bound from `self_ty` and the trait arguments, then the parameters its
/// `Bind` steps fix. `None` while one stays unfixed. The goal's function
/// types carry no dependencies (erased before monomorphization), so the
/// head is erased to match them.
#[must_use]
pub fn impl_args(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: &ImplTable,
    row: usize,
    self_ty: Ty,
    trait_args: &[Ty],
) -> Option<Vec<Ty>> {
    let head = pool.erase_fn_deps_list(t.head_args[row]);
    let pats = [
        &[pool.erase_fn_deps(t.head_self[row])],
        pool.list_items(head),
    ]
    .concat();
    let goals = [&[self_ty], trait_args].concat();
    let mut binds = Vec::new();
    bind_head(pool, t.def[row], &pats, &goals, &mut binds);
    binds.resize(usize::from(t.n_params[row]).max(binds.len()), None);
    apply_binds(pool, impls, t, row, &mut binds);
    binds.into_iter().collect()
}

/// The trait arguments that the impls of `trait_` for `self_ty` fix from
/// the self type alone, as a host boundary reads a collection's element
/// type from its `AsSpan[T]` (`module.boundary.sequence`). `None` when no
/// impl's head is `self_ty`, a parameter stays unfixed, or two impls fix
/// different arguments. The caller then proves the bound at the arguments,
/// which checks the impl's where-clauses. Cost: one head match per
/// candidate row of the head index.
#[must_use]
pub fn self_fixed_args(
    pool: Types<'_>,
    impls: Impls<'_>,
    trait_: DefId,
    self_ty: Ty,
) -> Option<TyList> {
    let mut reads = UniverseReads::default();
    let mut found = None;
    for (r, t) in impls.candidates(pool, trait_, self_ty, &[], true, &mut reads) {
        let row = r.row as usize;
        let owner = t.def[row];
        let head = pool.erase_fn_deps(t.head_self[row]);
        let mut binds = Vec::new();
        bind_head(pool, owner, &[head], &[self_ty], &mut binds);
        binds.resize(usize::from(t.n_params[row]).max(binds.len()), None);
        apply_binds(pool, impls, t, row, &mut binds);
        let Some(args) = binds.into_iter().collect::<Option<Vec<Ty>>>() else {
            continue;
        };
        if pool.subst_owner(head, owner, &args) != self_ty {
            continue;
        }
        let fixed: Vec<Ty> = pool
            .list_items(pool.erase_fn_deps_list(t.head_args[row]))
            .iter()
            .map(|&a| pool.subst_owner(a, owner, &args))
            .collect();
        let fixed = pool.list(&fixed);
        match found {
            None => found = Some(fixed),
            Some(f) if f == fixed => {}
            Some(_) => return None,
        }
    }
    found
}

fn apply_binds_in(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: &ImplTable,
    row: usize,
    args: &mut [Option<Ty>],
    reads: &mut Reads,
) {
    let owner = t.def[row];
    for _ in 0..t.plan[row].len() {
        let mut changed = false;
        for step in &t.plan[row] {
            if let PlanStep::Call {
                param,
                args: targs,
                suspend,
            } = step
            {
                // Each parameter it names and nothing fixed yet takes its
                // part of the instantiation; a fixed one must agree.
                let Some(Some(base)) = args.get(*param as usize) else {
                    continue;
                };
                let mut binds = args.to_vec();
                if let Some(inst) = callable_args(pool, *base, *suspend)
                    && match_list(pool, owner, *targs, inst, &mut binds) == M::Yes
                {
                    for (a, b) in args.iter_mut().zip(binds) {
                        changed |= a.is_none() && b.is_some();
                        *a = a.or(b);
                    }
                }
                continue;
            }
            let PlanStep::Bind {
                param,
                trait_,
                args: targs,
                assoc,
                target,
            } = step
            else {
                continue;
            };
            let (Some(Some(base)), Some(None)) =
                (args.get(*param as usize), args.get(*target as usize))
            else {
                continue;
            };
            let known: Vec<Ty> = args.iter().map(|a| a.unwrap_or(Ty::POISON)).collect();
            let ta = pool.list(
                &pool
                    .list_items(*targs)
                    .iter()
                    .copied()
                    .map(|x| pool.subst_owner(x, owner, &known))
                    .collect::<Vec<_>>(),
            );
            // A binding chain past the limit fixes nothing: the target
            // stays open, so the impl does not match, as for a projection
            // that is not concrete yet.
            if let Some(x) = project_concrete(pool, impls, *assoc, *trait_, *base, ta, reads)
                && let Ok(x) = norm_concrete(pool, impls, x, 0, reads)
            {
                args[*target as usize] = Some(x);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// The solver's per-module impl table (§3.3), rows sorted by content rank.
#[derive(Clone, Debug, Default)]
pub struct ImplTable {
    pub trait_: Vec<DefId>,
    pub def: Vec<DefId>,
    pub head_key: Vec<HeadKey>,
    pub n_params: Vec<u8>,
    pub head_self: Vec<Ty>,
    pub head_args: Vec<TyList>,
    /// Written head slots require positional outlives checking. Derived
    /// once from declaration metadata when the table is constructed.
    pub head_outlives: Vec<bool>,
    /// Validated declaration fact: all parameters occur in the self head.
    /// Missing rows (synthetic/builtin tables) conservatively mean false.
    pub self_head_params: Vec<bool>,
    pub plan: Vec<Vec<PlanStep>>,
    pub assoc: Vec<Vec<(DefId, Ty)>>,
    pub origin: Vec<ImplOrigin>,
    pub rank: Vec<u64>,
    pub by_trait: BTreeMap<u32, (u32, u32)>,
    /// The head index (§3.3): within each trait's row range, the rows
    /// sorted by `(head key code, row)`. Built by `index`.
    pub by_key: Vec<u32>,
    /// The inverse of the head index: each head key code's traits, each
    /// once, so a receiver of a known head finds the traits that may
    /// answer it without asking every trait. Built by `index`.
    pub traits_by_key: HashMap<u64, Vec<DefId>>,
    /// `traits_by_key` by method name, made on the first ask
    /// ([`Self::traits_named`]).
    pub names: std::sync::OnceLock<NameIndex>,
}

/// Names a trait's methods: calls the second argument with each, and
/// returns false, naming none, for a trait it does not know.
pub type TraitNames<'n> = dyn Fn(DefId, &mut dyn FnMut(Symbol)) -> bool + 'n;

/// A table's traits by head key code and method name: those of
/// `traits_by_key` that declare the name, and those whose names were not
/// known when it was made, which a caller asks itself. Made once per
/// table, so a unit's table, which the run shares, is indexed once per
/// run: one step per (code, trait) entry and per method each declares.
#[derive(Clone, Debug, Default)]
pub struct NameIndex {
    by_name: HashMap<(u64, Symbol), Vec<DefId>>,
    unnamed: HashMap<u64, Vec<DefId>>,
}

impl NameIndex {
    #[must_use]
    pub fn new(traits_by_key: &HashMap<u64, Vec<DefId>>, names: &TraitNames<'_>) -> Self {
        let mut ix = NameIndex::default();
        for (&code, traits) in traits_by_key {
            for &tr in traits {
                let known = names(tr, &mut |n| {
                    ix.by_name.entry((code, n)).or_default().push(tr);
                });
                if !known {
                    ix.unnamed.entry(code).or_default().push(tr);
                }
            }
        }
        ix
    }

    /// Appends the traits at `code` that declare `sym`, and the unnamed
    /// ones: one probe each.
    pub fn at(&self, code: u64, sym: Symbol, out: &mut Vec<DefId>) {
        out.extend(self.by_name.get(&(code, sym)).into_iter().flatten());
        out.extend(self.unnamed.get(&code).into_iter().flatten());
    }
}

impl ImplTable {
    /// Builds the head index once the rows are in place.
    pub fn index(&mut self) {
        let mut perm: Vec<u32> = (0..crate::word(self.def.len())).collect();
        let mut traits_by_key: HashMap<u64, Vec<DefId>> = HashMap::default();
        for &(s, e) in self.by_trait.values() {
            let rows = &mut perm[s as usize..e as usize];
            rows.sort_stable_by_key(|&r| (self.head_key[r as usize].code(), r));
            let mut last = None;
            for &r in rows.iter() {
                let code = self.head_key[r as usize].code();
                if last != Some(code) {
                    last = Some(code);
                    traits_by_key
                        .entry(code)
                        .or_default()
                        .push(self.trait_[r as usize]);
                }
            }
        }
        self.by_key = perm;
        self.traits_by_key = traits_by_key;
        self.names = std::sync::OnceLock::new();
    }

    /// Whether the table has a row a goal of a head key with `codes` may
    /// take ([`key_codes`]): one probe per key code.
    #[must_use]
    pub fn has_rows_at(&self, codes: [Option<u64>; 3]) -> bool {
        has_rows_at(&self.traits_by_key, codes)
    }

    /// Appends the traits with a row at `codes` ([`key_codes`]): one probe
    /// per key code.
    pub fn traits_at(&self, codes: [Option<u64>; 3], out: &mut Vec<DefId>) {
        for code in codes.into_iter().flatten() {
            out.extend(self.traits_by_key.get(&code).into_iter().flatten());
        }
    }

    /// Appends the traits with a row at `codes` ([`key_codes`]) that declare
    /// a method `sym`, and those `names` did not know, from the table's
    /// [`NameIndex`], made on the first ask: one probe per key code.
    pub fn traits_named(
        &self,
        codes: [Option<u64>; 3],
        sym: Symbol,
        names: &TraitNames<'_>,
        out: &mut Vec<DefId>,
    ) {
        let ix = self
            .names
            .get_or_init(|| NameIndex::new(&self.traits_by_key, names));
        for code in codes.into_iter().flatten() {
            ix.at(code, sym, out);
        }
    }
}

/// The head key codes whose rows a goal of head key `key` may take
/// ([`ImplTable::candidates`]): `key`'s, `Param`'s and, for a tuple,
/// `TupleAny`'s. `None` for `Any` and `Param`, which take every code.
#[must_use]
pub fn key_codes(key: HeadKey) -> Option<[Option<u64>; 3]> {
    if matches!(key, HeadKey::Any | HeadKey::Param) {
        return None;
    }
    let tuple = matches!(key, HeadKey::Tuple(_)).then(|| HeadKey::TupleAny.code());
    Some([Some(key.code()), Some(HeadKey::Param.code()), tuple])
}

impl ImplTable {
    /// The rows in `[s, e)` with one head key code, in row order.
    fn bucket(&self, s: u32, e: u32, code: u64) -> &[u32] {
        let rows = &self.by_key[s as usize..e as usize];
        let lo = rows.partition_point(|&r| self.head_key[r as usize].code() < code);
        let hi = rows.partition_point(|&r| self.head_key[r as usize].code() <= code);
        &rows[lo..hi]
    }

    /// Rows of one trait whose head key can match `key`, in row order: the
    /// exact bucket, the `Param` rows and, for a tuple, the `TupleAny`
    /// rows. A goal whose key is `Any` sees every row of the trait.
    #[must_use]
    pub fn candidates(&self, trait_: DefId, key: HeadKey) -> Rows<'_> {
        debug_assert_eq!(self.by_key.len(), self.def.len(), "ImplTable::index");
        let Some(&(s, e)) = self.by_trait.get(&trait_.raw()) else {
            return Rows::All(0..0);
        };
        if key == HeadKey::Any {
            return Rows::All(s..e);
        }
        let param = if key == HeadKey::Param {
            &[][..]
        } else {
            self.bucket(s, e, HeadKey::Param.code())
        };
        let tuple = if matches!(key, HeadKey::Tuple(_)) {
            self.bucket(s, e, HeadKey::TupleAny.code())
        } else {
            &[][..]
        };
        Rows::Buckets([self.bucket(s, e, key.code()), param, tuple])
    }
}

/// The rows a head-index probe returns, in row order (§3.3).
pub enum Rows<'a> {
    All(std::ops::Range<u32>),
    /// Up to three buckets, each in row order, merged.
    Buckets([&'a [u32]; 3]),
}

impl Iterator for Rows<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        match self {
            Rows::All(r) => r.next(),
            Rows::Buckets(b) => {
                let mut best: Option<usize> = None;
                for i in 0..3 {
                    if let Some(&x) = b[i].first()
                        && best.is_none_or(|j| x < b[j][0])
                    {
                        best = Some(i);
                    }
                }
                let i = best?;
                let x = b[i][0];
                b[i] = &b[i][1..];
                Some(x)
            }
        }
    }
}

/// A candidate of an `Instantiations` goal (§6.5): a scheme over the
/// impl's parameters. `impl_args` holds each impl parameter: the type the
/// target fixed, or the parameter itself when it is fresh (`n_fresh` of
/// them). `args` is the trait arguments over the same. `residual` lists
/// the plan steps the solver did not decide: those that read a fresh
/// parameter, and those that stalled on a variable of the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub obligations: RegionObligations,
    pub row: ImplRef,
    pub n_fresh: u8,
    pub impl_args: TyList,
    pub args: TyList,
    pub residual: Vec<u16>,
}

/// The impl candidates of one trait for one receiver (an `Instantiations`
/// answer, in content order), indexed by the head of each of their first
/// two trait arguments, as the asker's `head` names it: `heads[j]` maps a
/// head to the candidates whose argument `j` has it, `open[j]` lists those
/// whose argument `j` has none. Each list is in candidate order. Built in
/// one pass, O(candidates); a caller that knows an argument's head finds
/// its candidates by one probe.
#[derive(Debug, Default)]
pub struct Instantiations {
    pub cands: Vec<Candidate>,
    pub heads: [HashMap<u64, Vec<u32>>; 2],
    pub open: [Vec<u32>; 2],
}

impl Instantiations {
    pub fn new(pool: Types<'_>, cands: Vec<Candidate>, head: impl Fn(Ty) -> Option<u64>) -> Self {
        let mut out = Instantiations {
            cands,
            ..Instantiations::default()
        };
        for (i, c) in (0u32..).zip(&out.cands) {
            let args = pool.list_items(c.args);
            for j in 0..2 {
                match args.get(j).and_then(|&a| head(a)) {
                    Some(h) => out.heads[j].entry(h).or_default().push(i),
                    None => out.open[j].push(i),
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MemoKind {
    Holds,
    Fails,
    Stalled,
    Overflow,
    AtLeast,
}

/// A memo entry (§7.1), 8 bytes; child slots live in its `MemoRecord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MemoEntry {
    pub answer: u32,
    pub height: u8,
    pub kind: MemoKind,
    pub heads: u16,
}
const _: () = assert!(core::mem::size_of::<MemoEntry>() == 8);

/// The memo key: the canonical goal plus what its scope adds (§7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MemoKey {
    pub goal: CanonGoal,
    pub env: EnvKey,
    pub universe: Option<ImplUniverseId>,
}

impl MemoKey {
    /// The universe part of a goal's key (§2.2, §3.2): every
    /// `Instantiations` goal, and every goal with an open
    /// trait argument or a projection to normalize, may read the candidate
    /// directory, so its answer depends on the asking context's universe.
    /// Other goals key without it.
    #[must_use]
    pub fn universe_for(
        pool: Types<'_>,
        kind: GoalKind,
        args: TyList,
        universe: ImplUniverseId,
    ) -> Option<ImplUniverseId> {
        let reads = match kind {
            GoalKind::Instantiations => true,
            GoalKind::Implements => pool
                .list_items(args)
                .iter()
                .any(|a| open_arg(pool, *a) || pool.has_assoc(*a)),
        };
        reads.then_some(universe)
    }

    /// A canonical goal's key in a context (§7.1).
    #[must_use]
    pub fn new(pool: Types<'_>, goal: CanonGoal, env: EnvKey, universe: ImplUniverseId) -> MemoKey {
        MemoKey {
            goal,
            env,
            universe: Self::universe_for(pool, goal.kind, goal.args, universe),
        }
    }
}

/// A memo slot: a global entry index, or a body entry index with this bit
/// set (§7.1 "Children are entry indices").
pub const BODY_ENTRY: u32 = 1 << 31;

/// Levels a goal asked at depth 1 may use: depths 1 to 64 (§7.2, §7.3).
const LEVELS: u32 = 65;

/// The height of a cycle: no depth suffices (§7.3 point 4).
const CYCLE: u8 = u8::MAX;

/// An answer over placeholders and global types (§7.1 "Remapping"): what
/// a memo entry stores. It names no body-local type or variable, so a
/// trial's rollback cannot leave it dangling. `OutOfFuel` is never stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanonAnswer {
    Holds {
        obligations: RegionObligations,
        evidence: Evidence,
        learned: Vec<(u32, Ty)>,
    },
    Candidates(Vec<Candidate>),
    Fails(Box<FailInfo<u32>>),
    Stalled {
        on: Vec<u32>,
        learned: Vec<(u32, Ty)>,
    },
    Overflow,
}

/// The cold part of a memo entry: its goal, answer and proof-DAG children
/// (memo slots, in plan order, repeats removed; §7.4), and the impl
/// probes of its subtree.
#[derive(Debug)]
pub struct MemoRecord {
    /// The goal's key as its context asked it. A global entry whose
    /// subtree is `scoped` is published under this key with the
    /// context's universe filled in.
    pub key: MemoKey,
    pub answer: CanonAnswer,
    pub children: Box<[u32]>,
    /// The goals of the coinductive cycle the goal closed: they have no
    /// entry, so a reuse charges them from here (rule TS-5), each one plus
    /// the heads its probe matched.
    pub members: Box<[(MemoKey, u16)]>,
    /// The `(trait, head key)` probes of the goal's whole subtree, as a
    /// set. A module whose own table has rows for one of them lists those
    /// rows first and names them by its own table (lookup.rs
    /// `OWN_TABLE`), so the entry is not that module's answer.
    pub reads: Box<[(DefId, HeadKey)]>,
    /// Some frame of the subtree read rows the impl universe decides: the
    /// candidate directory, or unowned rows (§3.2). The answer then holds
    /// for its universe only.
    pub scoped: bool,
}

impl MemoRecord {
    /// The key a global entry computed in `universe` is published under
    /// (§3.2, §7.1): a scoped answer's key names the universe that
    /// decided it, even for a goal whose own key leaves it out. Any other
    /// answer is the same in every universe whose own and unowned rows
    /// add nothing to its probes, and keeps the asked key.
    #[must_use]
    pub fn global_key(&self, universe: ImplUniverseId) -> MemoKey {
        if self.scoped {
            MemoKey {
                universe: Some(universe),
                ..self.key
            }
        } else {
            self.key
        }
    }
}

/// Memo hits and misses of a run, over every eligible goal asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoStats {
    pub hits: u64,
    pub misses: u64,
}

/// An environment's last clause and the key of the clauses before it:
/// what `EnvKey` interns. A clause's origin is its index, the length of
/// the chain, so equal clause lists get equal keys.
type EnvLink = (EnvKey, Ty, DefId, TyList, Vec<(DefId, Ty)>);

/// The key of `env`'s clauses `0..=i`, given the key of those before.
fn env_link(m: &mut HashMap<EnvLink, EnvKey>, parent: EnvKey, env: &ParamEnv, i: usize) -> EnvKey {
    let link = (
        parent,
        env.clause_self[i],
        env.clause_trait[i],
        env.clause_args[i],
        env.clause_bindings[i].clone(),
    );
    let next = EnvKey(crate::word(m.len() + 1));
    *m.entry(link).or_insert(next)
}

/// What a value of one declaration holds inline, as the checker's value
/// rule decides it (`data.struct.contains`): rustc's `params_in_repr` and
/// `representability`, decided for each declaration a value can hold, not
/// for each instance.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineDecl {
    /// Whether a value holds a value of each parameter inline, by index:
    /// `struct Box[T]: v: T` holds its `T`, `List[T]` does not.
    pub repr: Box<[bool]>,
    /// The declarations that hold one another inline, this one among them:
    /// the strongly connected component of the graph whose edges are the
    /// declarations a field holds. One slice per component, shared by its
    /// members; its first member names it.
    pub group: Arc<[DefId]>,
    /// Whether a value holds a value of the declaration itself: its group
    /// has another member, or a field holds the declaration directly.
    pub cyclic: bool,
}

/// [`InlineDecl`] by declaration.
pub type InlineDecls = HashMap<DefId, InlineDecl>;

/// Requirement superkeys grouped by whole trait arguments, shared per key.
pub type SupertraitKeyIndex = HashMap<(DefId, TyList), Vec<Ty>>;
type SharedKeyIndex = Arc<std::sync::OnceLock<Arc<SupertraitKeyIndex>>>;
type KeySuppliers = Arc<Mutex<Vec<(Ty, Ty)>>>;
type SharedKeySuppliers = Arc<std::sync::OnceLock<KeySuppliers>>;
type BoundTraitInstance = ((DefId, TyList), (DefId, Ty));

/// The run's global memo: completed, context-free answers only (rule
/// TS-4), shared by every body and thread. Entries and records are
/// append-only, so a published entry never changes and a reader holds it
/// without a lock; the shards map keys to entries, first writer wins.
#[derive(Default)]
pub struct GlobalMemo {
    shards: [Mutex<HashMap<MemoKey, u32>>; 16],
    entries: AppendVec<MemoEntry>,
    records: AppendVec<MemoRecord>,
    envs: Mutex<HashMap<EnvLink, EnvKey>>,
    /// The part of each closed type that keeps its values from being
    /// copied, or `None` when they copy (the checker's `ref.move.holds`
    /// walk): a type with no parameter, inference variable, projection or
    /// body-local part answers the same in every body.
    copy_blockers: Mutex<HashMap<Ty, Option<Ty>>>,
    /// Each struct's fields by name, as indices in declaration order: the
    /// checker's literals and field reads probe it once per name.
    field_indices: Mutex<HashMap<DefId, Arc<HashMap<Symbol, u32>>>>,
    /// Which generic slots occur in a callable's immutable input types.
    /// Body-local functions keep this summary in their own local metadata.
    const_input_slots: Mutex<HashMap<DefId, Arc<[bool]>>>,
    /// Each requirement key's strict supertrait keys, the keys it supplies
    /// beside itself (`req.row.entail.super`): a function of the key and
    /// the run's trait declarations, so every body shares one walk per key.
    supertrait_keys: Mutex<HashMap<Ty, Arc<[Ty]>>>,
    supertrait_key_indexes: Mutex<HashMap<Ty, SharedKeyIndex>>,
    supertrait_key_suppliers: Mutex<HashMap<(DefId, TyList), KeySuppliers>>,
    supertrait_instance_suppliers: Mutex<HashMap<Ty, SharedKeySuppliers>>,
    supertrait_binding_suppliers: Mutex<HashMap<BoundTraitInstance, Vec<KeySuppliers>>>,
    trait_mutability: Mutex<HashMap<DefId, bool>>,
    /// The closed types whose containment walk (the checker's
    /// `ProjectionCycles`) found no projection cycle and no projection
    /// past the depth limit, by the impl universe it normalized in: a
    /// later walk in that universe stops at them.
    contained: Mutex<HashSet<(ImplUniverseId, Ty)>>,
    /// What the checker's value rule decided about each declaration a
    /// value can hold (`data.struct.contains`, [`InlineDecl`]): a function
    /// of the declarations alone, so every body and header of the run
    /// shares one decision per declaration.
    inline_decls: Mutex<InlineDecls>,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl GlobalMemo {
    /// Input-parameter occurrences for a resolved callable declaration.
    #[must_use]
    pub fn const_input_slots(&self, def: DefId) -> Option<Arc<[bool]>> {
        self.const_input_slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&def)
            .cloned()
    }

    /// Publish a stable declaration summary; concurrent readers share the
    /// first writer's result, as the other run-local declaration queries do.
    pub fn remember_const_input_slots(&self, def: DefId, slots: Arc<[bool]>) -> Arc<[bool]> {
        Arc::clone(
            self.const_input_slots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(def)
                .or_insert(slots),
        )
    }

    fn shard(&self, k: &MemoKey) -> &Mutex<HashMap<MemoKey, u32>> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        k.hash(&mut h);
        &self.shards[usize::from(h.finish().to_le_bytes()[0] & 0x0F)]
    }

    /// The entry published for `k`.
    #[must_use]
    pub fn lookup(&self, k: &MemoKey) -> Option<u32> {
        self.shard(k)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(k)
            .copied()
    }

    #[must_use]
    pub fn get(&self, k: &MemoKey) -> Option<MemoEntry> {
        self.lookup(k).map(|i| self.entry(i))
    }

    #[must_use]
    pub fn entry(&self, i: u32) -> MemoEntry {
        *self.entries.get(i).expect("memo entry")
    }

    #[must_use]
    pub fn record(&self, i: u32) -> &MemoRecord {
        self.records.get(self.entry(i).answer).expect("memo record")
    }

    /// Publishes an entry computed in `universe` under its global key and
    /// returns the index that holds that key: the first writer wins. Two
    /// writers of one key computed one answer (rule TS-1); debug builds
    /// check it.
    pub fn publish(&self, rec: MemoRecord, mut e: MemoEntry, universe: ImplUniverseId) -> u32 {
        let key = rec.global_key(universe);
        let mut shard = self
            .shard(&key)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(&i) = shard.get(&key) {
            debug_assert!(
                {
                    let (w, wr) = (self.entry(i), self.record(i));
                    (w.kind, w.height, w.heads, &wr.answer)
                        == (e.kind, e.height, e.heads, &rec.answer)
                },
                "rule TS-1: two writers of one memo key disagree: {key:?}"
            );
            return i;
        }
        e.answer = self.records.push(rec);
        let i = self.entries.push(e);
        assert!(i < BODY_ENTRY, "global memo over capacity");
        shard.insert(key, i);
        i
    }

    /// The interned key of an environment (§2.3), linked from no clause
    /// on: equal clause lists get equal keys; no clause is
    /// `EnvKey::EMPTY`. A run ID: it keys the memo, never a cache key or
    /// output. [`ParamEnv::renew_key`] keeps it without this pass.
    pub fn env_key(&self, env: &ParamEnv) -> EnvKey {
        let mut m = self.envs.lock().unwrap_or_else(PoisonError::into_inner);
        (0..env.len()).fold(EnvKey::EMPTY, |parent, i| env_link(&mut m, parent, env, i))
    }

    /// The copy blocker published for the closed type `t`, if any
    /// ([`Self::publish_copy_blockers`]).
    #[must_use]
    pub fn copy_blocker(&self, t: Ty) -> Option<Option<Ty>> {
        self.copy_blockers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&t)
            .copied()
    }

    /// Publishes the copy blocker of each closed type of `answers`, under
    /// one lock: the first writer wins, and every writer computed the same
    /// answer.
    pub fn publish_copy_blockers(&self, answers: impl IntoIterator<Item = (Ty, Option<Ty>)>) {
        let mut m = self
            .copy_blockers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (t, blocker) in answers {
            m.entry(t).or_insert(blocker);
        }
    }

    /// Whether the closed type `t` was published as clean in `universe`
    /// ([`Self::publish_contained`]).
    #[must_use]
    pub fn contained(&self, universe: ImplUniverseId, t: Ty) -> bool {
        self.contained
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&(universe, t))
    }

    /// Publishes closed types whose containment walk in `universe` was
    /// clean: every walk of them there gives the same answer.
    pub fn publish_contained(&self, universe: ImplUniverseId, tys: &[Ty]) {
        self.contained
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(tys.iter().map(|&t| (universe, t)));
    }

    /// Runs `f` on the run's [`InlineDecls`], with the lock held, so each
    /// declaration is decided once.
    pub fn inline_decls<R>(&self, f: impl FnOnce(&mut InlineDecls) -> R) -> R {
        f(&mut self
            .inline_decls
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
    }

    /// The strict supertrait keys of requirement key `key`, made by `make`
    /// on the first ask and then shared by every body of the run.
    pub fn supertrait_keys(&self, key: Ty, make: impl FnOnce() -> Vec<Ty>) -> Arc<[Ty]> {
        if let Some(keys) = self
            .supertrait_keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Arc::clone(keys);
        }
        let keys: Arc<[Ty]> = make().into();
        Arc::clone(
            self.supertrait_keys
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(keys),
        )
    }

    /// Index a whole key once, publishing its inverse buckets for lexical
    /// evidence selection. No body copies or rewalks the key's graph.
    pub fn supertrait_key_index(
        &self,
        key: Ty,
        pool: Types<'_>,
        make: impl FnOnce() -> SupertraitKeyIndex,
    ) -> Arc<SupertraitKeyIndex> {
        let entry = Arc::clone(
            self.supertrait_key_indexes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_default(),
        );
        Arc::clone(entry.get_or_init(|| {
            let index = make();
            for (&instance, values) in &index {
                let bucket = Arc::clone(
                    self.supertrait_key_suppliers
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .entry(instance)
                        .or_default(),
                );
                bucket
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(values.iter().map(|&instance| (key, instance)));
                for &value in values {
                    let entry = Arc::clone(
                        self.supertrait_instance_suppliers
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .entry(value)
                            .or_default(),
                    );
                    let bucket = entry.get_or_init(|| {
                        let bucket = KeySuppliers::default();
                        // Register each canonical superkey's bindings once, even
                        // when many suppliers share that whole superkey.
                        if let Some(bindings) = pool.trait_value_bindings(value) {
                            for binding in bindings {
                                self.supertrait_binding_suppliers
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .entry((instance, binding))
                                    .or_default()
                                    .push(Arc::clone(&bucket));
                            }
                        }
                        bucket
                    });
                    bucket
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((key, value));
                }
            }
            Arc::new(index)
        }))
    }

    /// Borrow the narrowest binding bucket without cloning all its groups.
    /// The callback holds at most one supplier bucket lock at a time and must
    /// not publish another key index. Writers never hold a supplier bucket
    /// while taking the binding index lock, so this ordering has no cycle.
    pub fn with_supertrait_key_suppliers<R>(
        &self,
        instance: (DefId, TyList),
        bindings: &[(DefId, Ty)],
        read: impl FnOnce(&[KeySuppliers]) -> R,
    ) -> R {
        if bindings.is_empty() {
            let buckets = self
                .supertrait_key_suppliers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            return read(buckets.get(&instance).map_or(&[], std::slice::from_ref));
        }
        let buckets = self
            .supertrait_binding_suppliers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut best: Option<&Vec<KeySuppliers>> = None;
        for &binding in bindings {
            let Some(bucket) = buckets.get(&(instance, binding)) else {
                return read(&[]);
            };
            if best.is_none_or(|old| bucket.len() < old.len()) {
                best = Some(bucket);
            }
        }
        read(best.map_or(&[], Vec::as_slice))
    }

    /// Receiver permission depends only on immutable trait declarations.
    pub fn trait_mutability(&self, def: DefId, make: impl FnOnce() -> bool) -> bool {
        if let Some(&value) = self
            .trait_mutability
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&def)
        {
            return value;
        }
        let value = make();
        *self
            .trait_mutability
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(def)
            .or_insert(value)
    }

    /// The fields of struct `def` by name, as `names` lists them in
    /// declaration order: made from `names` on the first ask, then shared
    /// by every body of the run. A name given twice keeps its first index.
    pub fn field_index(
        &self,
        def: DefId,
        names: impl FnOnce() -> Vec<Symbol>,
    ) -> Arc<HashMap<Symbol, u32>> {
        if let Some(index) = self
            .field_indices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&def)
        {
            return Arc::clone(index);
        }
        let mut index = HashMap::default();
        for (name, i) in names().into_iter().zip(0u32..) {
            index.entry(name).or_insert(i);
        }
        let index = Arc::new(index);
        Arc::clone(
            self.field_indices
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(def)
                .or_insert(index),
        )
    }

    fn count(&self, hit: bool) {
        let c = if hit { &self.hits } else { &self.misses };
        c.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn stats(&self) -> MemoStats {
        MemoStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }
}

/// A body's own memo (§7.1): goals with placeholders, and the goals
/// whose answer is the body's alone (they met the depth cut, or read its
/// module's own impl rows). It also remembers the global entries the body
/// used, so a repeat takes no lock, and the proof nodes the body has been
/// charged for (`met`, rule TS-5). No goal entry names a body-local type
/// or variable, so a trial's rollback leaves every entry valid (§2.2).
/// The type-keyed memos below may name them: each keeps a function of a
/// type's interned content alone, and the body's pool only grows, so a
/// rollback leaves those valid too.
#[derive(Default, Debug)]
pub struct BodyMemo {
    table: HashMap<MemoKey, u32>,
    entries: Vec<MemoEntry>,
    records: Vec<MemoRecord>,
    met: HashSet<MemoKey>,
    /// The `Copy` row's earlier walks (`sealed::copy_parts`).
    copies: crate::sealed::CopyMemo,
    /// The canonical folds of types canonicalized with no variable
    /// numbered yet ([`canonicalize`]).
    canon: CanonMemo,
    /// The memo's place in its body's goal recorder
    /// ([`crate::solve_replay`]).
    #[cfg(feature = "testing")]
    replay: Option<crate::solve_replay::Memo>,
}

impl BodyMemo {
    /// A memo whose goals `rec` records.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn recording(rec: &Arc<Mutex<crate::solve_replay::Recorder>>) -> Self {
        BodyMemo {
            replay: Some(crate::solve_replay::Memo::new(rec)),
            ..BodyMemo::default()
        }
    }

    /// Forgets every answer: the body's context changed.
    pub fn reset(&mut self) {
        #[cfg(feature = "testing")]
        let replay = (self.replay.as_ref()).map(crate::solve_replay::Memo::renewed);
        *self = BodyMemo {
            #[cfg(feature = "testing")]
            replay,
            ..BodyMemo::default()
        };
    }

    /// The body's own entries (not the global ones it used).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
    /// The body's own records.
    pub fn records(&self) -> impl Iterator<Item = &MemoRecord> {
        self.records.iter()
    }
}

/// A memo slot's entry and record.
fn slot_of<'x>(
    entries: &'x [MemoEntry],
    records: &'x [MemoRecord],
    global: &'x GlobalMemo,
    slot: u32,
) -> (MemoEntry, &'x MemoRecord) {
    if slot & BODY_ENTRY == 0 {
        (global.entry(slot), global.record(slot))
    } else {
        let e = entries[(slot & !BODY_ENTRY) as usize];
        (e, &records[e.answer as usize])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BuiltinImpl {
    Any,
    AnyVal,
    AnyRef,
    Inspectable,
    Tuple,
    Union,
    Num,
    Integer,
    Float,
    Suspend,
    /// A concrete tuple type's `Structure` (`crates/hd_mono/DESIGN.md` §13.6), whose
    /// methods collection generates per tuple type.
    Structure,
    /// `'static` (`ref.generic.static`), from the type's parts.
    Static,
    /// A plain function type's `Fn[I, O, $R]` implementation.
    Fn,
    /// A plain function type's `FnMut[I, O, $R]` implementation.
    FnMut,
    /// `Copy` (`ref.copy.structure`), from the type's parts.
    Copy,
    /// A marker (`module.marker.structural`), from the type's parts.
    Marker,
    /// `Clone` of a `Copy` type that no impl head matches
    /// (`ref.clone.copy`): `std.core.copy_clone` is its `clone`.
    Clone,
    /// Member-wise clone through the standard Structure template.
    StructuralClone,
}

/// What a `Holds` answer carries (§8.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    Impl { row: ImplRef, args: TyList },
    Bound { param: ParamRef, index: u16 },
    TraitValue { trait_: DefId },
    Builtin(BuiltinImpl),
    Poison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainStep {
    pub impl_row: ImplRef,
    pub step: u16,
    pub origin: ImplOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailReason {
    NoImpl,
    NotInspectable {
        arg: Ty,
    },
    WrongCategory,
    /// A marker's part grows past `TYPE_DEPTH` through a generic
    /// recursion (`types.limit.type-size.error`, `sealed::declared`).
    TypeTooLarge,
}

/// Why a goal failed: the root cause and the committed path (§10.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailInfo<V = InferVar> {
    pub leaf: CanonGoal,
    pub chain: Vec<ChainStep>,
    pub reason: FailReason,
    /// Values fixed by a uniquely committed head, independent of its bounds.
    pub learned: Vec<(V, Ty)>,
}

/// A solver answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Holds {
        obligations: RegionObligations,
        evidence: Evidence,
        learned: Vec<(InferVar, Ty)>,
    },
    Candidates(Vec<Candidate>),
    Fails(Box<FailInfo>),
    Stalled {
        on: Vec<InferVar>,
        /// Equations from a uniquely selected head whose bound still waits.
        learned: Vec<(InferVar, Ty)>,
    },
    Overflow,
    OutOfFuel,
}

/// What codegen's `select` returns (§8.3): the impl and every impl
/// argument, or the compiler-supplied impl of a sealed trait (§3.9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    Impl { impl_row: ImplRef, args: TyList },
    Builtin(BuiltinImpl),
}

/// The solving context of one body, header check or derive instance.
pub struct SolveCx<'a> {
    pub pool: Types<'a>,
    pub env: &'a ParamEnv,
    /// The context's impl universe (§3.2): part of the key of every goal
    /// that may read the candidate directory.
    pub universe: ImplUniverseId,
    pub impls: Impls<'a>,
    /// The declarations the compiler-supplied rows (§3.9) and the
    /// trait-value rows (§9.3) read.
    pub decls: &'a dyn Declarations,
    pub body_memo: &'a mut BodyMemo,
    pub global: &'a GlobalMemo,
}

/// The solver's entry points (§1.3).
pub trait Solver: Sync {
    fn solve(&self, cx: &mut SolveCx<'_>, goal: &Goal, fuel: &mut Fuel) -> StageResult<Answer>;
    /// Codegen's entry (§8.3): the impl of a concrete trait reference,
    /// asked through the build's context, whose impls, universe and memos
    /// live as long as the build.
    fn select(&self, cx: &mut SolveCx<'_>, tref: ConcreteTraitRef) -> StageResult<Selection>;
}

/// Canonicalizes a goal's self type and arguments (§2.2 steps 1 and 3):
/// variables become `Canon(i)` in first-occurrence order, each distinct
/// variable its own placeholder. With `shared`, a body's memo, the fold
/// keeps and reuses each type folded before any variable was numbered
/// ([`CanonMemo`]). `None` for a goal with more distinct variables than
/// placeholders below the markers ([`crate::CANON_MARKERS`]), which no pool
/// of `u32` type indexes holds: each variable and its placeholder are
/// distinct types.
#[must_use]
pub fn canonicalize(
    pool: Types<'_>,
    kind: GoalKind,
    tref: TraitRef,
    shared: Option<&mut CanonMemo>,
) -> Option<(CanonGoal, CanonVars)> {
    let mut vars = CanonVars::default();
    let mut leaves = Leaves {
        kind: LeafKind::Number(&mut vars, shared),
        memo: HashMap::default(),
    };
    let Ok::<_, std::convert::Infallible>(self_ty) = fold_vars(pool, tref.self_ty, &mut leaves);
    let Ok(args) = fold_list(pool, tref.args, &mut leaves);
    drop(leaves);
    // Past the markers, a variable kept its own form ([`fold_node`]).
    let n_vars = u32::try_from(vars.map.len())
        .ok()
        .filter(|&n| n <= crate::CANON_MARKERS)?;
    let goal = CanonGoal {
        kind,
        n_vars,
        trait_: tref.trait_,
        self_ty,
        args,
    };
    Some((goal, vars))
}

/// The canonical folds of the types a body's goals folded before any
/// variable was numbered: the folded type and its variables in
/// first-occurrence order, which are then numbered `0..`. A fold is a
/// function of the type's interned content, so an entry holds for the
/// body's whole run. Every such fold is kept, whatever its variables.
///
/// Each level of `wrap(wrap(...))` asks a goal on `W^i[?int]`, whose
/// part `W^(i-1)[?int]` the level below folded first in its own goal; a
/// goal then folds one new node, not the `i` below it (#1912). Cost: a
/// hash probe per node folded with no variable numbered (the leftmost
/// path of the goal's types); an entry, and a hit's copy of it, costs
/// its variables, which the fold that made the entry already walked and
/// the fold a hit saves would walk again.
pub type CanonMemo = HashMap<Ty, (Ty, Box<[InferVar]>)>;

/// The leaves a fold replaces, each with its replacement: the inference
/// variables, or the placeholders (`Canon(i)`, given with their type).
/// The replacement is a function of the leaf alone, so each folded type
/// is kept by id: a type that shares its parts is folded once per
/// distinct node, however often the fold meets it.
struct Leaves<'f, E> {
    kind: LeafKind<'f, E>,
    memo: HashMap<Ty, Ty>,
}

enum LeafKind<'f, E> {
    Infer(&'f mut dyn FnMut(InferVar) -> Result<Ty, E>),
    Canon(&'f mut dyn FnMut(Ty, u32) -> Result<Ty, E>),
    /// Canonicalizing: each variable becomes `Canon(i)`, `i` its first
    /// occurrence's place in the map, with the body's shared memo.
    Number(&'f mut CanonVars, Option<&'f mut CanonMemo>),
}

impl<'f, E> Leaves<'f, E> {
    fn infer(f: &'f mut dyn FnMut(InferVar) -> Result<Ty, E>) -> Self {
        Leaves {
            kind: LeafKind::Infer(f),
            memo: HashMap::default(),
        }
    }

    fn canon(f: &'f mut dyn FnMut(Ty, u32) -> Result<Ty, E>) -> Self {
        Leaves {
            kind: LeafKind::Canon(f),
            memo: HashMap::default(),
        }
    }

    /// The shared canonical memo, when one is given and no variable is
    /// numbered yet: a node folded now folds as it would alone.
    fn fresh(&mut self) -> Option<(&mut CanonVars, &mut CanonMemo)> {
        match &mut self.kind {
            LeafKind::Number(vars, Some(shared)) if vars.map.is_empty() => {
                Some((&mut **vars, &mut **shared))
            }
            _ => None,
        }
    }

    /// Whether `t` holds a leaf this fold replaces.
    fn in_ty(&self, pool: Types<'_>, t: Ty) -> bool {
        match self.kind {
            LeafKind::Infer(_) | LeafKind::Number(..) => pool.has_infer(t),
            LeafKind::Canon(_) => pool.has_canon(t),
        }
    }
}

/// Rebuilds `t` with every leaf of `leaves` replaced, in a fixed
/// pre-order walk over every type form; the first error a replacement
/// gives stops it.
fn fold_vars<E>(pool: Types<'_>, t: Ty, leaves: &mut Leaves<'_, E>) -> Result<Ty, E> {
    if !leaves.in_ty(pool, t) {
        return Ok(t);
    }
    if let Some(&r) = leaves.memo.get(&t) {
        return Ok(r);
    }
    let fresh = match leaves.fresh() {
        Some((vars, shared)) => {
            if let Some((r, vs)) = shared.get(&t) {
                vars.map.extend_from_slice(vs);
                return Ok(*r);
            }
            true
        }
        None => false,
    };
    let r = fold_node(pool, t, leaves)?;
    if fresh && let LeafKind::Number(vars, Some(shared)) = &mut leaves.kind {
        shared.insert(t, (r, vars.map.as_slice().into()));
    }
    Ok(r)
}

/// [`fold_vars`] of one node no memo answered.
fn fold_node<E>(pool: Types<'_>, t: Ty, leaves: &mut Leaves<'_, E>) -> Result<Ty, E> {
    crate::work::type_node();
    let leaf = match (pool.get(t), &mut leaves.kind) {
        (TyData::Infer(v), LeafKind::Infer(f)) => Some(f(v)),
        (TyData::Infer(v), LeafKind::Number(vars, _)) => {
            let i = vars.map.iter().position(|w| *w == v).unwrap_or_else(|| {
                vars.map.push(v);
                vars.map.len() - 1
            });
            match u32::try_from(i).ok().filter(|&i| i < crate::CANON_MARKERS) {
                Some(i) => Some(Ok(pool.intern_ty(&TyData::Canon(i)))),
                // Never a shared placeholder: [`canonicalize`] refuses
                // the goal.
                None => Some(Ok(t)),
            }
        }
        (TyData::Canon(i), LeafKind::Canon(f)) => Some(f(t, i)),
        // Any other node is rebuilt from its folded children.
        (_, LeafKind::Infer(_) | LeafKind::Number(..) | LeafKind::Canon(_)) => None,
    };
    if let Some(replaced) = leaf {
        return replaced;
    }
    let mut fold = Fold {
        pool,
        leaves,
        err: None,
    };
    let r = pool.map_children(t, &mut fold);
    if let Some(e) = fold.err {
        return Err(e);
    }
    leaves.memo.insert(t, r);
    Ok(r)
}

/// [`fold_vars`] over a node's children, as a [`crate::TyMap`]: the first
/// error a replacement gives stops it, and a function type keeps its
/// dependency map.
struct Fold<'l, 'f, 'p, E> {
    pool: Types<'p>,
    leaves: &'l mut Leaves<'f, E>,
    err: Option<E>,
}

impl<E> crate::TyMap for Fold<'_, '_, '_, E> {
    fn ty(&mut self, t: Ty) -> Ty {
        if self.err.is_some() {
            return t;
        }
        fold_vars(self.pool, t, self.leaves).unwrap_or_else(|e| {
            self.err = Some(e);
            t
        })
    }

    fn row(&mut self, r: crate::pool::RowId) -> crate::pool::RowId {
        if self.err.is_some() {
            return r;
        }
        fold_row(self.pool, r, self.leaves).unwrap_or_else(|e| {
            self.err = Some(e);
            r
        })
    }

    fn keeps_deps(&self) -> bool {
        true
    }

    fn failed(&self) -> bool {
        self.err.is_some()
    }
}

fn fold_list<E>(pool: Types<'_>, l: TyList, leaves: &mut Leaves<'_, E>) -> Result<TyList, E> {
    let items = pool.list_items(l);
    if !items.iter().any(|t| leaves.in_ty(pool, *t)) {
        return Ok(l);
    }
    let mut out = Vec::with_capacity(items.len());
    for t in items {
        out.push(fold_vars(pool, *t, leaves)?);
    }
    Ok(pool.list(&out))
}

fn fold_row<E>(
    pool: Types<'_>,
    r: crate::pool::RowId,
    leaves: &mut Leaves<'_, E>,
) -> Result<crate::pool::RowId, E> {
    let mut d = pool.row_data(r);
    if !d.keys.iter().any(|t| leaves.in_ty(pool, *t)) {
        return Ok(r);
    }
    for k in &mut d.keys {
        *k = fold_vars(pool, *k, leaves)?;
    }
    Ok(pool.row(&d))
}

/// An answer's types over the goal's placeholders (§7.1 "Remapping");
/// `None` when it names a variable the goal does not, which no answer
/// does (the solver makes no variable).
fn canon_answer(pool: Types<'_>, a: &Answer, vars: &CanonVars) -> Option<CanonAnswer> {
    let indices: HashMap<_, _> = vars
        .map
        .iter()
        .copied()
        .enumerate()
        .map(|(i, v)| (v, u32::try_from(i).ok()))
        .collect();
    let index = |v: InferVar| indices.get(&v).copied().flatten();
    let mut place = |v: InferVar| {
        index(v)
            .map(|i| pool.intern_ty(&TyData::Canon(i)))
            .ok_or(())
    };
    let mut place = Leaves::infer(&mut place);
    Some(match a {
        Answer::Holds {
            evidence,
            learned,
            obligations,
        } => CanonAnswer::Holds {
            obligations: obligations
                .try_map(pool, 1, |args| fold_list(pool, args, &mut place))
                .ok()?,
            evidence: match evidence {
                Evidence::Impl { row, args } => Evidence::Impl {
                    row: *row,
                    args: fold_list(pool, *args, &mut place).ok()?,
                },
                other => other.clone(),
            },
            learned: learned
                .iter()
                .map(|(v, t)| Some((index(*v)?, fold_vars(pool, *t, &mut place).ok()?)))
                .collect::<Option<_>>()?,
        },
        Answer::Candidates(cands) => CanonAnswer::Candidates(
            cands
                .iter()
                .map(|c| {
                    Some(Candidate {
                        obligations: c
                            .obligations
                            .try_map(pool, 1, |args| fold_list(pool, args, &mut place))
                            .ok()?,
                        impl_args: fold_list(pool, c.impl_args, &mut place).ok()?,
                        args: fold_list(pool, c.args, &mut place).ok()?,
                        ..c.clone()
                    })
                })
                .collect::<Option<_>>()?,
        ),
        Answer::Fails(info) => {
            // The leaf is canonical already; a reason's type is global.
            let global = match &info.reason {
                FailReason::NotInspectable { arg: t } => !pool.has_infer(*t),
                _ => true,
            };
            if !global {
                return None;
            }
            CanonAnswer::Fails(Box::new(FailInfo {
                leaf: info.leaf,
                chain: info.chain.clone(),
                reason: info.reason.clone(),
                learned: info
                    .learned
                    .iter()
                    .map(|(v, t)| Some((index(*v)?, fold_vars(pool, *t, &mut place).ok()?)))
                    .collect::<Option<_>>()?,
            }))
        }
        Answer::Stalled { on, learned } => CanonAnswer::Stalled {
            on: on.iter().map(|v| index(*v)).collect::<Option<_>>()?,
            learned: learned
                .iter()
                .map(|(v, t)| Some((index(*v)?, fold_vars(pool, *t, &mut place).ok()?)))
                .collect::<Option<_>>()?,
        },
        Answer::Overflow => CanonAnswer::Overflow,
        Answer::OutOfFuel => return None,
    })
}

/// A stored answer in the asking goal's variables.
fn decanon_answer(pool: Types<'_>, a: &CanonAnswer, vars: &CanonVars) -> Answer {
    let var = |i: u32| vars.map[i as usize];
    // A placeholder the goal did not number (`hd_mono`'s open row) stays.
    let mut back = |t: Ty, i: u32| -> Result<Ty, std::convert::Infallible> {
        Ok(match vars.map.get(i as usize) {
            Some(&v) => pool.intern_ty(&TyData::Infer(v)),
            None => t,
        })
    };
    let mut back = Leaves::canon(&mut back);
    let list = |l: TyList, leaves: &mut Leaves<'_, std::convert::Infallible>| {
        let Ok(l) = fold_list(pool, l, leaves);
        l
    };
    match a {
        CanonAnswer::Holds {
            evidence,
            learned,
            obligations,
        } => Answer::Holds {
            obligations: match obligations.try_map(pool, 2, |args| {
                Ok::<_, std::convert::Infallible>(list(args, &mut back))
            }) {
                Ok(p) => p,
                Err(never) => match never {},
            },
            evidence: match evidence {
                Evidence::Impl { row, args } => Evidence::Impl {
                    row: *row,
                    args: list(*args, &mut back),
                },
                other => other.clone(),
            },
            learned: learned
                .iter()
                .map(|(i, t)| {
                    let Ok(t) = fold_vars(pool, *t, &mut back);
                    (var(*i), t)
                })
                .collect(),
        },
        CanonAnswer::Candidates(cands) => Answer::Candidates(
            cands
                .iter()
                .map(|c| Candidate {
                    obligations: match c.obligations.try_map(pool, 2, |args| {
                        Ok::<_, std::convert::Infallible>(list(args, &mut back))
                    }) {
                        Ok(p) => p,
                        Err(never) => match never {},
                    },
                    impl_args: list(c.impl_args, &mut back),
                    args: list(c.args, &mut back),
                    ..c.clone()
                })
                .collect(),
        ),
        CanonAnswer::Fails(info) => Answer::Fails(Box::new(FailInfo {
            leaf: info.leaf,
            chain: info.chain.clone(),
            reason: info.reason.clone(),
            learned: info
                .learned
                .iter()
                .map(|(i, t)| {
                    let Ok(t) = fold_vars(pool, *t, &mut back);
                    (var(*i), t)
                })
                .collect(),
        })),
        CanonAnswer::Stalled { on, learned } => Answer::Stalled {
            on: on.iter().map(|i| var(*i)).collect(),
            learned: learned
                .iter()
                .map(|(i, t)| {
                    let Ok(t) = fold_vars(pool, *t, &mut back);
                    (var(*i), t)
                })
                .collect(),
        },
        CanonAnswer::Overflow => Answer::Overflow,
    }
}

impl CanonAnswer {
    fn kind(&self) -> MemoKind {
        match self {
            CanonAnswer::Holds { .. } | CanonAnswer::Candidates(_) => MemoKind::Holds,
            CanonAnswer::Fails(_) => MemoKind::Fails,
            CanonAnswer::Stalled { .. } => MemoKind::Stalled,
            CanonAnswer::Overflow => MemoKind::Overflow,
        }
    }
}

/// The outcome of matching one impl head against a goal's type (§3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum M {
    Yes,
    Maybe,
    No,
}

fn both(a: M, b: M) -> M {
    match (a, b) {
        (M::No, _) | (_, M::No) => M::No,
        (M::Maybe, _) | (_, M::Maybe) => M::Maybe,
        _ => M::Yes,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MatchNode {
    Ty(Ty, Ty),
    List(TyList, TyList),
    Row(crate::RowId, crate::RowId),
    Answer(M),
}

enum MatchWork {
    Enter(MatchNode),
    Save(MatchNode),
    Fold(std::vec::IntoIter<MatchNode>, M, bool),
}

fn match_parts(
    parts: impl IntoIterator<Item = MatchNode>,
    stop: bool,
    stack: &mut Vec<MatchWork>,
) -> M {
    stack.push(MatchWork::Fold(
        parts.into_iter().collect::<Vec<_>>().into_iter(),
        M::Yes,
        stop,
    ));
    M::Yes
}

// Completed pairs can be reused: a binding is filled once, with one possible
// confirmation from a bare goal variable to a closed type. Its emitted equation
// retains that variable's obligation; structured open bindings are not revised.
// The continuation preserves local short circuits, including
// the function's eager result/row checks after a failed inputs match.
fn match_nodes(
    pool: Types<'_>,
    owner: DefId,
    first: MatchNode,
    binds: &mut Vec<Option<Ty>>,
    mut learned: Option<&mut Vec<(InferVar, Ty)>>,
) -> M {
    let mut memo = HashMap::default();
    let mut out = M::Yes;
    hd_base::stack::all(MatchWork::Enter(first), |work, stack| {
        match work {
            MatchWork::Enter(node) => {
                if let Some(&answer) = memo.get(&node) {
                    out = answer;
                    return true;
                }
                crate::work::type_node();
                stack.push(MatchWork::Save(node));
                out = match node {
                    MatchNode::Ty(p, t) => {
                        match_head(pool, owner, p, t, binds, learned.as_deref_mut(), stack)
                    }
                    MatchNode::List(a, b) => {
                        let (x, y) = (pool.list_items(a), pool.list_items(b));
                        if x.len() == y.len() {
                            match_parts(
                                x.iter().zip(y).map(|(&p, &t)| MatchNode::Ty(p, t)),
                                true,
                                stack,
                            )
                        } else {
                            M::No
                        }
                    }
                    MatchNode::Row(a, b) => match_row_parts(pool, owner, a, b, stack),
                    MatchNode::Answer(answer) => answer,
                };
            }
            MatchWork::Save(node) => {
                memo.insert(node, out);
            }
            MatchWork::Fold(mut parts, acc, stop) => {
                out = both(acc, out);
                if (!stop || out != M::No)
                    && let Some(next) = parts.next()
                {
                    stack.push(MatchWork::Fold(parts, out, stop));
                    stack.push(MatchWork::Enter(next));
                    out = M::Yes;
                }
            }
        }
        true
    });
    out
}

fn match_ty(pool: Types<'_>, owner: DefId, pat: Ty, t: Ty, binds: &mut Vec<Option<Ty>>) -> M {
    match_nodes(pool, owner, MatchNode::Ty(pat, t), binds, None)
}

/// The arguments `[I, O, $R]` of the one `Fn` instantiation of the
/// callable type `t`: a function type's, or a closure's signature's. A
/// suspending one's output is its constructor's, `suspend[O]`
/// (`fn.trait.suspend-weaken`). `None` for any other type.
fn callable_args(pool: Types<'_>, t: Ty, suspend: DefId) -> Option<TyList> {
    let t = match pool.get(t) {
        TyData::Closure { sig, .. } => sig,
        _ => t,
    };
    let TyData::Fn {
        params,
        result,
        row,
        suspends,
        inputs,
        ..
    } = pool.get(t)
    else {
        return None;
    };
    let output = if suspends {
        pool.intern_ty(&TyData::Adt(AdtId::Declared(suspend), pool.list(&[result])))
    } else {
        result
    };
    let row = pool.intern_ty(&TyData::Row(row));
    Some(pool.list(&[pool.inputs_tuple(params, inputs), output, row]))
}

/// Matches an impl head pattern (its parameters owned by `owner`) against
/// a goal type, binding the parameters. A variable in the goal where the
/// pattern has structure is a "maybe": the goal stalls on it.
fn match_head(
    pool: Types<'_>,
    owner: DefId,
    pat: Ty,
    t: Ty,
    binds: &mut Vec<Option<Ty>>,
    learned: Option<&mut Vec<(InferVar, Ty)>>,
    stack: &mut Vec<MatchWork>,
) -> M {
    if let TyData::Param(p) = pool.get(pat)
        && p.owner == owner
    {
        let i = p.index as usize;
        if binds.len() <= i {
            binds.resize(i + 1, None);
        }
        return match binds[i] {
            None => {
                binds[i] = Some(t);
                M::Yes
            }
            Some(b) if b == t => M::Yes,
            // A bare goal variable learns the bound argument.
            Some(_) if matches!(pool.get(t), TyData::Infer(_)) => {
                if let (Some(learned), TyData::Infer(v)) = (learned, pool.get(t)) {
                    learned.push((v, pat));
                }
                M::Yes
            }
            Some(b) => {
                // A typed goal argument confirms the goal variable which
                // an earlier occurrence bound to this impl parameter. The
                // collector retains that equation for ordinary caller-side
                // literal-class and occurs checks. Pattern-only users do
                // not confirm goal variables without such a collector.
                if let Some(learned) = learned
                    && let TyData::Infer(v) = pool.get(b)
                    && !pool.has_infer(t)
                {
                    learned.push((v, t));
                    binds[i] = Some(t);
                    M::Yes
                } else if pool.has_infer(b) || pool.has_infer(t) {
                    M::Maybe
                } else {
                    M::No
                }
            }
        };
    }
    // A pattern that mentions parameters is matched structurally even
    // against itself, so each parameter is bound: a goal inside the
    // impl's own body names the impl's parameters, and the head is
    // identical to it.
    if pat == t && !pool.has_param(pat) {
        return M::Yes;
    }
    match (pool.get(pat), pool.get(t)) {
        (_, TyData::Poison) => M::Yes,
        (_, TyData::Infer(_)) => M::Maybe,
        (TyData::Adt(d1, a1), TyData::Adt(d2, a2)) if d1 == d2 => {
            match_parts([MatchNode::List(a1, a2)], true, stack)
        }
        // An impl for a reference covers only its own kind
        // (`ref.type.kind-impl`).
        (
            TyData::Ref {
                inner: p,
                mutable: m1,
                counted: c1,
            },
            TyData::Ref {
                inner: x,
                mutable: m2,
                counted: c2,
            },
        ) if m1 == m2 && c1 == c2 => match_parts([MatchNode::Ty(p, x)], true, stack),

        (
            TyData::Fn {
                params: p1,
                result: r1,
                suspends: s1,
                inputs: i1,
                row: w1,
                deps: d1,
            },
            TyData::Fn {
                params: p2,
                result: r2,
                suspends: s2,
                inputs: i2,
                row: w2,
                deps: d2,
            },
        ) if s1 == s2 && d1 == d2 && (i1 == i2 || i1 == Inputs::Tuple || i2 == Inputs::Tuple) => {
            let inputs = if i1 == i2 {
                MatchNode::List(p1, p2)
            } else {
                // An inputs tuple of unknown arity matches the other
                // side's whole inputs (`fn.type.ctor.inputs`).
                let (t1, t2) = (pool.inputs_tuple(p1, i1), pool.inputs_tuple(p2, i2));
                MatchNode::Ty(t1, t2)
            };
            match_parts(
                [inputs, MatchNode::Ty(r1, r2), MatchNode::Row(w1, w2)],
                false,
                stack,
            )
        }
        // A data type's row argument keeps the row parameter as a
        // `RowParamRef`. Match that bare parameter to the goal's whole row,
        // as a function-head row parameter above does
        // (`req.row.param.data-substitute`). Row extensions in an impl head
        // are rejected before solver tables are built.
        (TyData::Row(w1), TyData::Row(w2)) => match_parts([MatchNode::Row(w1, w2)], true, stack),
        (
            TyData::TraitValue {
                def: d1, args: a1, ..
            },
            TyData::TraitValue {
                def: d2, args: a2, ..
            },
        ) if d1 == d2 => match_parts([MatchNode::List(a1, a2)], true, stack),
        _ if pat == t => M::Yes,
        // A context's row holding a variable may equal the head's once
        // the variable is decided (`req.context.row`).
        (TyData::Context(_), TyData::Context(_)) if pool.has_infer(t) => M::Maybe,
        _ => M::No,
    }
}

/// A head's row `w1` against a goal's row `w2`. A head row that is its
/// own row parameters takes the goal's whole row, as the `TyData::Row`
/// that `Types::subst_row` reads (`trait.target.row-argument`,
/// `req.row.param.data-substitute`); row extensions in an impl head are
/// rejected before solver tables are built. Otherwise the rows are one
/// key set (`req.row.set.order`): each head key matches the goal's key of the
/// same trait, and a goal row holding a variable may match once it is
/// decided (`req.context.row`). Cost: none for two closed rows, which
/// interning makes equal only when they are one id; otherwise one hash
/// probe per key of each row.
fn match_row_parts(
    pool: Types<'_>,
    owner: DefId,
    w1: crate::RowId,
    w2: crate::RowId,
    stack: &mut Vec<MatchWork>,
) -> M {
    if w1 == w2 {
        return M::Yes;
    }
    let (d1, d2) = (pool.row_data(w1), pool.row_data(w2));
    if !d1.params.is_empty() && d1.params.iter().all(|p| p.owner == owner) {
        let row = pool.intern_ty(&TyData::Row(w2));
        return match_parts(
            d1.params.iter().map(|p| {
                let param = pool.intern_ty(&TyData::Param(ParamRef {
                    owner,
                    index: p.index,
                }));
                MatchNode::Ty(param, row)
            }),
            false,
            stack,
        );
    }
    let open = pool.has_infer(pool.intern_ty(&TyData::Row(w2)));
    // Rows are interned as sorted key sets, so two closed rows are one
    // set only when they are one row: no pairing is needed.
    if !open && !pool.has_param(pool.intern_ty(&TyData::Row(w1))) {
        return M::No;
    }
    let miss = if open { M::Maybe } else { M::No };
    if d1.keys.len() != d2.keys.len() || d1.params != d2.params {
        return miss;
    }
    // The goal's keys by trait, `None` for a trait named twice.
    let mut by: HashMap<DefId, Option<Ty>> = HashMap::default();
    for &k in &d2.keys {
        if let TyData::TraitValue { def, .. } = pool.get(k) {
            by.entry(def).and_modify(|e| *e = None).or_insert(Some(k));
        }
    }
    match_parts(
        d1.keys.iter().map(|&k1| match pool.get(k1) {
            TyData::TraitValue { def, .. } => match by.get(&def) {
                Some(Some(k2)) => MatchNode::Ty(k1, *k2),
                _ => MatchNode::Answer(miss),
            },
            _ => MatchNode::Answer(miss),
        }),
        true,
        stack,
    )
}

fn match_list(
    pool: Types<'_>,
    owner: DefId,
    l1: TyList,
    l2: TyList,
    binds: &mut Vec<Option<Ty>>,
) -> M {
    match_nodes(pool, owner, MatchNode::List(l1, l2), binds, None)
}

/// Whether a sealed blanket head can match `self_ty` (§3.9). A target
/// that is a bare impl parameter, as in `impl[N < Num] Add for N`,
/// stands for one impl per type its bound's trait lists
/// (`trait.target.numeric-family.each`, `trait.target.sealed-blanket`),
/// so it matches only those types: those a head of the bound's trait
/// matches. The bound is the parameter's first, as written. A
/// callable bound (its plan has a `Call` step) stands for function types,
/// so it matches a function type or a closure, whose signature the plan
/// then checks. A parameter of the asking item matches, and the bound
/// step asks its environment. Every other head is decided by `match_ty`
/// alone. One call is one membership test: a trait with no such head
/// pays none ([`crate::work::count_blanket_tests`]).
fn family_excludes(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: &ImplTable,
    r: usize,
    self_ty: Ty,
    reads: &mut Reads,
) -> bool {
    let TyData::Param(p) = pool.get(t.head_self[r]) else {
        return false;
    };
    if p.owner != t.def[r] || matches!(pool.get(self_ty), TyData::Param(_)) {
        return false;
    }
    crate::work::blanket_test();
    if t.plan[r]
        .iter()
        .any(|step| matches!(step, PlanStep::Call { param, .. } if u16::from(*param) == p.index))
    {
        let sig = match pool.get(self_ty) {
            TyData::Closure { sig, .. } => sig,
            _ => self_ty,
        };
        return !matches!(pool.get(sig), TyData::Fn { .. });
    }
    let first = t.plan[r].iter().find_map(|step| match step {
        PlanStep::Bound { param, trait_, .. } if u16::from(*param) == p.index => Some(*trait_),
        _ => None,
    });
    first.is_some_and(|trait_| {
        !reads
            .candidates(impls, pool, trait_, self_ty, &[], false)
            .into_iter()
            .any(|(at, bt)| {
                let br = at.row as usize;
                match_ty(pool, bt.def[br], bt.head_self[br], self_ty, &mut Vec::new()) == M::Yes
            })
    })
}

/// The table solver: poison holds; a parameter's bound is found in the
/// elaborated environment; otherwise impl heads are matched (§3.4) with
/// their bound plans (§3.6) solved recursively. A goal whose type is still
/// open where a head needs structure stalls. `Instantiations` and
/// `Methods` answer candidate schemes (§6.5); the projection goal is not
/// implemented.
#[derive(Default)]
pub struct TableSolver;

/// The impl arguments a head match bound, then the plan's bound steps
/// substituted with them, each with its step index in the plan.
#[must_use]
pub fn plan_goals(pool: Types<'_>, t: &ImplTable, row: usize, args: &[Ty]) -> Vec<(u16, TraitRef)> {
    let owner = t.def[row];
    let s = |x: Ty| pool.subst_owner(x, owner, args);
    (0u16..)
        .zip(&t.plan[row])
        .filter_map(|(i, step)| match step {
            PlanStep::Bound {
                param,
                trait_,
                args: targs,
                ..
            } => Some((
                i,
                TraitRef {
                    trait_: *trait_,
                    self_ty: args.get(*param as usize).copied()?,
                    args: pool.list(
                        &pool
                            .list_items(*targs)
                            .iter()
                            .copied()
                            .map(s)
                            .collect::<Vec<_>>(),
                    ),
                },
            )),
            PlanStep::Bind { .. } | PlanStep::Call { .. } => None,
        })
        .collect()
}

/// A committed row's goals in plan order (§3.6): the bound plan's, then
/// for a tuple template, whose one argument is the tuple, its member
/// steps' (§3.9), when the context has the template's plan. Step indices
/// go on after the bound plan's.
#[must_use]
pub fn row_goals(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: &ImplTable,
    row: usize,
    args: &[Ty],
) -> Vec<(u16, TraitRef)> {
    let mut goals = plan_goals(pool, t, row, args);
    // A template's member goals: one per element or union member.
    if matches!(
        t.origin[row],
        ImplOrigin::TupleTemplate | ImplOrigin::UnionTemplate
    ) && let Some(&target) = args.first()
        && let Some(steps) = impls.tuple_plan(t.def[row])
    {
        let first = u16::try_from(t.plan[row].len()).unwrap_or(u16::MAX);
        goals.extend(positional_goals(pool, t.def[row], &steps, target, first));
    }
    goals
}

/// The impl probes of one frame (§3.2, §7.1): whether it read the
/// candidate directory or unowned rows, and which `(trait, head key)`
/// buckets it probed.
#[derive(Default)]
struct Reads {
    seen: UniverseReads,
    keys: Vec<(DefId, HeadKey)>,
    /// [`norm_concrete`]'s answers by (type, binding depth), under the
    /// one impl view a `Reads` serves: a part the pool shares, as
    /// `(A[S], A[S])` through a chain of aliases, is normalized once, not
    /// once per path to it.
    norm: HashMap<(Ty, u32), Result<Ty, ProjectionTooDeep>>,
}

impl Reads {
    fn candidates<'a>(
        &mut self,
        impls: Impls<'a>,
        pool: Types<'_>,
        trait_: DefId,
        self_ty: Ty,
        args: &[Ty],
        open: bool,
    ) -> Vec<(ImplRef, &'a ImplTable)> {
        self.keys.push((trait_, HeadKey::of(pool, self_ty)));
        impls.candidates(pool, trait_, self_ty, args, open, &mut self.seen)
    }
}

/// The goals the search memoizes.
#[derive(Clone, Copy)]
enum Ask {
    Implements(TraitRef),
    /// The self type and the trait.
    Instantiations(Ty, DefId),
}

/// A goal's outcome at one depth (§7.3).
struct Outcome {
    answer: Answer,
    /// Levels used, the goal itself included; `CYCLE` for a cycle.
    height: u8,
    /// The answer met the depth cut: an `Overflow` that more levels could
    /// change, so it is the body's alone (rule TS-4).
    cut: bool,
}

impl Outcome {
    fn leaf(answer: Answer) -> Self {
        Outcome {
            answer,
            height: 1,
            cut: false,
        }
    }
}

/// A parent's height from a child's (§7.3).
fn above(h: u8) -> u8 {
    if h == CYCLE {
        CYCLE
    } else {
        h.saturating_add(1).min(CYCLE - 1)
    }
}

/// One `solve` call (§6, §7): the goals in progress, for cycles (§6.3),
/// and the scratch lists of the children and probes of the frames on the
/// stack, each frame's at the end.
struct Search<'s, 'a> {
    cx: &'s mut SolveCx<'a>,
    fuel: &'s mut Fuel,
    env: EnvKey,
    stack: Vec<MemoKey>,
    /// Frames currently proving the members of a nominal Clone. The
    /// proof stack has at most LEVELS entries.
    structural: Vec<usize>,
    /// As in rustc's next solver, provisional answers must never escape
    /// the cycle that justified them. Store only closed positive answers.
    provisional: Option<Box<CloneCycle>>,
    children: Vec<u32>,
    reads: Vec<(DefId, HeadKey)>,
    /// How many frames so far read rows the impl universe decides, or
    /// reused an entry that did: a goal whose subtree changed it is
    /// `scoped`.
    scoped: u32,
    walk: Vec<u32>,
}

struct CloneCycle {
    root: usize,
    answers: HashMap<MemoKey, (Answer, u8)>,
    /// The goals answered inside the cycle, which get no entry of their
    /// own, each with the heads its probe matched.
    members: Vec<(MemoKey, u16)>,
}

impl<'s, 'a> Search<'s, 'a> {
    fn new(cx: &'s mut SolveCx<'a>, fuel: &'s mut Fuel) -> Self {
        let env = match cx.env.key() {
            Some(k) => {
                debug_assert_eq!(k, cx.global.env_key(cx.env), "a stale EnvKey");
                k
            }
            None => cx.global.env_key(cx.env),
        };
        Search {
            cx,
            fuel,
            env,
            stack: Vec::new(),
            structural: Vec::new(),
            provisional: None,
            children: Vec::new(),
            reads: Vec::new(),
            scoped: 0,
            walk: Vec::new(),
        }
    }

    /// Adds a frame's probes to its goal's subtree.
    fn read(&mut self, reads: &Reads) {
        self.reads.extend_from_slice(&reads.keys);
        if reads.seen.dir || reads.seen.unowned {
            self.scoped += 1;
        }
    }

    /// Asks one goal at `depth` (1 at the use): the memo first, else the
    /// goal is computed and its entry published (rule TS-4). `memo` false
    /// asks without a lookup or an entry.
    fn goal(&mut self, ask: Ask, depth: u32, root: bool, memo: bool) -> StageResult<Outcome> {
        let pool = self.cx.pool;
        let (kind, tref) = match ask {
            Ask::Implements(t) => (GoalKind::Implements, t),
            Ask::Instantiations(s, tr) => (
                GoalKind::Instantiations,
                TraitRef {
                    trait_: tr,
                    self_ty: s,
                    args: TyList::EMPTY,
                },
            ),
        };
        // A goal past the placeholders, which no pool holds, answers as one
        // past the depth cut.
        let Some((cg, vars)) = canonicalize(pool, kind, tref, Some(&mut self.cx.body_memo.canon))
        else {
            return Ok(Outcome {
                answer: Answer::Overflow,
                height: 1,
                cut: true,
            });
        };
        // §2.2's scopes: a goal with no placeholder is `Global`, or `Env`
        // when it names a parameter; only those may go global.
        let params = pool.has_param(cg.self_ty)
            || pool.list_items(cg.args).iter().any(|a| pool.has_param(*a));
        let env = if params { self.env } else { EnvKey::EMPTY };
        let key = MemoKey::new(pool, cg, env, self.cx.universe);
        let global = cg.n_vars == 0;
        // Only an identical Clone goal reached through an automatic
        // structural edge closes coinductively. An unrelated user-bound
        // cycle below that edge still overflows (TS-7).
        if let Some(start) = self.stack.iter().position(|k| *k == key) {
            if global
                && cg.kind == GoalKind::Implements
                && cg.trait_ == self.cx.decls.sealed().clone
                && self.structural.last().is_some_and(|&i| i >= start)
                && self.stack[start..]
                    .iter()
                    .all(|k| k.goal.trait_ == cg.trait_ && k.goal.kind == GoalKind::Implements)
            {
                let cycle = self.provisional.get_or_insert_with(|| {
                    Box::new(CloneCycle {
                        root: start,
                        answers: HashMap::default(),
                        members: Vec::new(),
                    })
                });
                cycle.root = cycle.root.min(start);
                return Ok(Outcome::leaf(Answer::Holds {
                    obligations: RegionObligations::default(),
                    evidence: Evidence::Builtin(BuiltinImpl::StructuralClone),
                    learned: vec![],
                }));
            }
            return Ok(Outcome {
                answer: Answer::Overflow,
                height: CYCLE,
                cut: false,
            });
        }
        if depth >= LEVELS {
            return Ok(Outcome {
                answer: Answer::Overflow,
                height: 1,
                cut: true,
            });
        }
        if let Some((answer, height)) = self.provisional.as_ref().and_then(|c| c.answers.get(&key))
            && depth + u32::from(*height) <= LEVELS
        {
            return Ok(Outcome {
                answer: answer.clone(),
                height: *height,
                cut: false,
            });
        }
        if memo {
            if let Some(slot) = self.find(&key, global)
                && let Some(out) = self.reuse(slot, &vars, depth, root)
            {
                self.cx.global.count(true);
                return Ok(out);
            }
            self.cx.global.count(false);
        }
        let (cstart, rstart, sstart) = (self.children.len(), self.reads.len(), self.scoped);
        self.stack.push(key);
        let r = match ask {
            Ask::Implements(t) => self.implements(&key, cg, t, depth, root),
            Ask::Instantiations(s, tr) => self.instantiations(&key, s, tr, depth, root),
        };
        self.stack.pop();
        let (out, heads) = r?;
        let mut members = Vec::new();
        if let Some(cycle) = self.provisional.as_mut() {
            if self.stack.len() > cycle.root {
                cycle.members.push((key, heads));
                // Leave child slots and dependency probes on the owner's
                // scratch lists. It alone publishes the complete proof.
                if global
                    && matches!(&out.answer, Answer::Holds {learned, ..} if learned.is_empty())
                {
                    cycle.answers.insert(key, (out.answer.clone(), out.height));
                }
                return Ok(out);
            }
            members = std::mem::take(&mut cycle.members);
            let mut seen = HashSet::default();
            members.retain(|&(k, _)| seen.insert(k));
            self.provisional = None;
        }
        // A coinductive root inherits all of its provisional children's
        // dependencies. Keep first-visit order without a growing linear
        // search for every distinct member of a wide record.
        let mut children = self.children.split_off(cstart);
        if children.len() <= 8 {
            let mut kept = 0;
            for i in 0..children.len() {
                if !children[..kept].contains(&children[i]) {
                    children[kept] = children[i];
                    kept += 1;
                }
            }
            children.truncate(kept);
        } else {
            let mut seen = HashSet::default();
            children.retain(|&slot| seen.insert(slot));
        }
        let mut reads = self.reads.split_off(rstart);
        reads.sort_stable_by_key(|(t, k)| (t.raw(), k.code()));
        reads.dedup();
        self.reads.extend_from_slice(&reads);
        if !memo || matches!(out.answer, Answer::OutOfFuel) {
            return Ok(out);
        }
        let Some(answer) = canon_answer(pool, &out.answer, &vars) else {
            return Ok(out);
        };
        // §7.3: a goal that met the cut stores how many levels did not
        // suffice; any other stores its answer and height.
        let (kind, height) = if out.cut {
            let left = u8::try_from(LEVELS - depth).expect("levels");
            (MemoKind::AtLeast, left)
        } else {
            (answer.kind(), out.height)
        };
        let entry = MemoEntry {
            answer: 0,
            height,
            kind,
            heads,
        };
        let to_global = global && !out.cut && self.own_free(&reads);
        let rec = MemoRecord {
            key,
            answer,
            children: children.into(),
            members: members.into(),
            reads: reads.into(),
            scoped: self.scoped != sstart,
        };
        let slot = if to_global {
            self.cx.global.publish(rec, entry, self.cx.universe)
        } else {
            let bm = &mut *self.cx.body_memo;
            bm.entries.push(MemoEntry {
                answer: crate::word(bm.records.len()),
                ..entry
            });
            bm.records.push(rec);
            crate::word(bm.entries.len() - 1) | BODY_ENTRY
        };
        self.cx.body_memo.table.insert(key, slot);
        self.children.push(slot);
        Ok(out)
    }

    /// The slot that answers `key` here: the body's table, then, for a goal
    /// with no placeholder, the global memo, whose entry serves only when
    /// this module's own table has no row for its probes. A key without a
    /// universe finds an unscoped entry, which serves only when this
    /// universe's unowned rows have none for its probes either (an answer
    /// that read none is the same in every such universe), else the entry
    /// scoped to this universe (`MemoRecord::global_key`).
    fn find(&mut self, key: &MemoKey, global: bool) -> Option<u32> {
        if let Some(s) = self.cx.body_memo.table.get(key) {
            return Some(*s);
        }
        if !global {
            return None;
        }
        let memo = self.cx.global;
        let unscoped = key.universe.is_none();
        let serves = |i: u32| {
            let rec = memo.record(i);
            debug_assert!(!unscoped || !rec.scoped, "a scoped entry under {key:?}");
            self.own_free(&rec.reads) && (!unscoped || self.unowned_free(&rec.reads))
        };
        let i = match memo.lookup(key) {
            Some(i) if serves(i) => i,
            _ if unscoped => {
                let scoped = MemoKey {
                    universe: Some(self.cx.universe),
                    ..*key
                };
                memo.lookup(&scoped)
                    .filter(|i| self.own_free(&memo.record(*i).reads))?
            }
            _ => return None,
        };
        self.cx.body_memo.table.insert(*key, i);
        Some(i)
    }

    /// Whether this universe's unowned rows have none for any of `reads`.
    fn unowned_free(&self, reads: &[(DefId, HeadKey)]) -> bool {
        reads.iter().all(|(t, k)| !self.cx.impls.unowned_at(*t, *k))
    }

    /// Whether this module's own table has no row for any of `reads`: then
    /// an entry with those probes is its answer too (lookup.rs `OWN_TABLE`).
    fn own_free(&self, reads: &[(DefId, HeadKey)]) -> bool {
        let Impls::Owned(v) = self.cx.impls;
        let Some(own) = v.own.filter(|o| !o.def.is_empty()) else {
            return true;
        };
        reads
            .iter()
            .all(|(t, k)| own.candidates(*t, *k).next().is_none())
    }

    /// An entry's outcome at `depth` (§7.3), its proof DAG charged (rule
    /// TS-5). `None` when the entry met the cut with fewer levels than this
    /// use has: the goal is computed again.
    fn reuse(&mut self, slot: u32, vars: &CanonVars, depth: u32, root: bool) -> Option<Outcome> {
        let pool = self.cx.pool;
        let global = self.cx.global;
        let bm = &*self.cx.body_memo;
        let (e, rec) = slot_of(&bm.entries, &bm.records, global, slot);
        let left = LEVELS - depth;
        let overflow = |height, cut| Outcome {
            answer: Answer::Overflow,
            height,
            cut,
        };
        let out = match e.kind {
            MemoKind::AtLeast if left > u32::from(e.height) => return None,
            MemoKind::AtLeast => overflow(1, true),
            _ if e.height == CYCLE => overflow(CYCLE, false),
            _ if depth + u32::from(e.height) > LEVELS => overflow(e.height, true),
            _ => Outcome {
                answer: decanon_answer(pool, &rec.answer, vars),
                height: e.height,
                cut: false,
            },
        };
        self.reads.extend_from_slice(&rec.reads);
        if rec.scoped {
            self.scoped += 1;
        }
        self.children.push(slot);
        if !self.charge_dag(slot, root) {
            return Some(Outcome::leaf(Answer::OutOfFuel));
        }
        Some(out)
    }

    /// Rule TS-5: charges the proof DAG under `slot`, depth first in plan
    /// order. A node the body has not paid for costs one plus the heads its
    /// probe matched, and joins `met` before its children are walked; a
    /// node already met costs nothing and is not entered, except that the
    /// asked goal costs one. False when the fuel runs out.
    fn charge_dag(&mut self, slot: u32, root: bool) -> bool {
        let global = self.cx.global;
        let bm = &mut *self.cx.body_memo;
        self.walk.clear();
        self.walk.push(slot);
        let mut first = root;
        while let Some(s) = self.walk.pop() {
            let (e, rec) = slot_of(&bm.entries, &bm.records, global, s);
            let cost = if bm.met.insert(rec.key) {
                self.walk.extend(rec.children.iter().rev());
                let inside: u64 = (rec.members.iter())
                    .filter(|(k, _)| bm.met.insert(*k))
                    .map(|(_, heads)| 1 + u64::from(*heads))
                    .sum();
                1 + u64::from(e.heads) + inside
            } else {
                u64::from(first)
            };
            first = false;
            if cost > 0 && !self.fuel.charge(cost) {
                return false;
            }
        }
        true
    }

    /// Rule TS-5 for a goal computed now: the walk's charge, made when its
    /// probe is done and before its children are asked.
    fn charge(&mut self, key: &MemoKey, heads: u16, root: bool) -> bool {
        let cost = if self.cx.body_memo.met.insert(*key) {
            1 + u64::from(heads)
        } else {
            u64::from(root)
        };
        cost == 0 || self.fuel.charge(cost)
    }

    /// A goal answered before any impl probe.
    fn leaf(&mut self, key: &MemoKey, root: bool, answer: Answer) -> (Outcome, u16) {
        let answer = if self.charge(key, 0, root) {
            answer
        } else {
            Answer::OutOfFuel
        };
        (Outcome::leaf(answer), 0)
    }

    /// `Implements` (§3): poison holds; a parameter's bound is found in the
    /// elaborated environment; otherwise impl heads are matched (§3.4) and
    /// the one committed head's bound plan is asked (§3.6). Returns the
    /// outcome and the heads the probe matched.
    fn implements(
        &mut self,
        key: &MemoKey,
        cg: CanonGoal,
        tref: TraitRef,
        depth: u32,
        root: bool,
    ) -> StageResult<(Outcome, u16)> {
        let pool = self.cx.pool;
        let impls = self.cx.impls;
        if pool.has_poison(tref.self_ty) {
            let holds = Answer::Holds {
                obligations: RegionObligations::default(),
                evidence: Evidence::Poison,
                learned: vec![],
            };
            return Ok(self.leaf(key, root, holds));
        }
        let self_ty = tref.self_ty;
        // The environment: a clause on the same parameter and trait, or
        // on the same rigid projection of a parameter, whose trait bounds
        // its associated type.
        if let Some(param) = clause_param(pool, self_ty) {
            let env = self.cx.env;
            for i in env.clauses_of(self_ty).iter().map(|&i| i as usize) {
                // A bound that names no trait, already reported, holds
                // every trait for its parameter.
                if env.clause_self[i] == self_ty && env.clause_trait[i] == DefId::NONE {
                    let holds = Answer::Holds {
                        obligations: RegionObligations::default(),
                        evidence: Evidence::Poison,
                        learned: vec![],
                    };
                    return Ok(self.leaf(key, root, holds));
                }
                if env.clause_self[i] == self_ty && env.clause_trait[i] == tref.trait_ {
                    let mut binds = Vec::new();
                    let m =
                        match_list(pool, DefId::NONE, env.clause_args[i], tref.args, &mut binds);
                    if m == M::No {
                        continue;
                    }
                    let learned = learned_from(pool, env.clause_args[i], tref.args);
                    let index = u16::try_from(i).unwrap_or(u16::MAX);
                    let holds = Answer::Holds {
                        obligations: RegionObligations::default(),
                        evidence: Evidence::Bound { param, index },
                        learned,
                    };
                    return Ok(self.leaf(key, root, holds));
                }
            }
        }
        // A trait value as self (§9.3): its trait and supertraits.
        let value_ty = match pool.get(self_ty) {
            TyData::Ref { inner, .. } => inner,
            _ => self_ty,
        };
        // A `&mut dyn` value is not `Copy`, so it meets no bound on a trait
        // whose `Self` is (`ref.copy.trait.explicit`).
        let copies = !matches!(
            pool.get(self_ty),
            TyData::Ref {
                mutable: true,
                counted: false,
                ..
            }
        ) || !self.cx.decls.trait_requires_copy(tref.trait_);
        if let TyData::TraitValue { def, args, .. } = pool.get(value_ty)
            && copies
            && let Some(learned) =
                trait_value_holds(pool, self.cx.decls, (def, args), self_ty, tref)
        {
            let holds = Answer::Holds {
                obligations: RegionObligations::default(),
                evidence: Evidence::TraitValue { trait_: def },
                learned,
            };
            return Ok(self.leaf(key, root, holds));
        }
        // Every plain function type implements the sealed
        // `Fn[Inputs, Output, $Row]` trait with exactly the parts of its
        // function type. A parameter's written `Fn` bound was answered by
        // the environment above; this row supplies concrete function
        // values and teaches fresh trait-argument variables their parts.
        let sealed = self.cx.decls.sealed();
        if tref.trait_ == sealed.fn_trait || tref.trait_ == sealed.fn_mut_trait {
            return Ok(self.supplied_fn(key, cg, tref, self_ty, root));
        }
        // Compiler-supplied impls (§3.9).
        let cx = &mut *self.cx;
        if let Some(row) = crate::sealed::row(
            pool,
            cx.decls,
            tref.trait_,
            self_ty,
            &mut cx.body_memo.copies,
        ) {
            return self.supplied(key, cg, tref.trait_, row, depth, root);
        }
        if let TyData::Infer(v) = pool.get(self_ty) {
            return Ok(self.leaf(
                key,
                root,
                Answer::Stalled {
                    on: vec![v],
                    learned: vec![],
                },
            ));
        }
        // The frame's probes and its "read the directory" bit (§3.2).
        let mut reads = Reads::default();
        // A projection on a concrete base among the arguments, as a bound
        // plan's `O < Layer[I::Output]` gives, matches as its normal form.
        // One with no normal form within `PROJECTION_DEPTH` bindings
        // overflows, as a proof past its depth does
        // (`trait.assoc.projection.depth`).
        let Ok(args) = norm_list(pool, impls, tref.args, 0, &mut reads) else {
            return Ok(self.leaf(key, root, Answer::Overflow));
        };
        let tref = TraitRef { args, ..tref };
        let goal_args = pool.list_items(tref.args);
        let open = goal_args.iter().any(|a| open_arg(pool, *a));
        let mut yes = Vec::new();
        let mut maybes = 0usize;
        let cands = reads.candidates(impls, pool, tref.trait_, self_ty, goal_args, open);
        let heads = u16::try_from(cands.len()).unwrap_or(u16::MAX);
        for (at, t) in cands {
            let r = at.row as usize;
            // An anonymous-shape template's head is every value of that shape;
            // its `T` is the concrete tuple or union.
            if matches!(
                t.origin[r],
                ImplOrigin::TupleTemplate | ImplOrigin::UnionTemplate
            ) {
                let fits = matches!(
                    (t.origin[r], pool.get(self_ty)),
                    (
                        ImplOrigin::TupleTemplate,
                        TyData::Adt(AdtId::Product { .. }, _)
                    ) | (ImplOrigin::UnionTemplate, TyData::Adt(ANON_SUM, _))
                );
                if fits {
                    yes.push((at, vec![self_ty], t, Vec::new()));
                }
                continue;
            }
            if family_excludes(pool, impls, t, r, self_ty, &mut reads) {
                continue;
            }
            let owner = t.def[r];
            let mut binds = Vec::new();
            let mut learned = Vec::new();
            let a = match_nodes(
                pool,
                owner,
                MatchNode::Ty(t.head_self[r], self_ty),
                &mut binds,
                Some(&mut learned),
            );
            // A bare variable among the goal's arguments learns the head's.
            let hs = pool.list_items(t.head_args[r]);
            // Resolution fills a bound's default arguments and rejects a
            // wrong count, so a goal and a head of one trait have its arity.
            debug_assert_eq!(hs.len(), goal_args.len(), "a trait's arity");
            let b = hs.iter().zip(goal_args).fold(M::Yes, |acc, (h, g)| {
                if let TyData::Infer(v) = pool.get(*g) {
                    learned.push((v, *h));
                    acc
                } else {
                    both(
                        acc,
                        match_nodes(
                            pool,
                            owner,
                            MatchNode::Ty(*h, *g),
                            &mut binds,
                            Some(&mut learned),
                        ),
                    )
                }
            });
            match both(a, b) {
                M::Yes => {
                    let n = usize::from(t.n_params[r]).max(binds.len());
                    let mut fixed: Vec<Option<Ty>> =
                        (0..n).map(|i| binds.get(i).copied().flatten()).collect();
                    apply_binds_in(pool, impls, t, r, &mut fixed, &mut reads);
                    // A bare variable learns the head's argument only once
                    // the match fixed every parameter it reads; until then
                    // the goal waits for the variable, as on a `Maybe`.
                    if fixed.iter().any(Option::is_none)
                        && hs.iter().zip(goal_args).any(|(h, g)| {
                            matches!(pool.get(*g), TyData::Infer(_))
                                && reads_fresh(pool, owner, *h, &fixed)
                        })
                    {
                        maybes += 1;
                        continue;
                    }
                    let args: Vec<Ty> =
                        fixed.into_iter().map(|a| a.unwrap_or(Ty::POISON)).collect();
                    yes.push((at, args, t, learned));
                }
                M::Maybe => maybes += 1,
                M::No => {}
            }
        }
        if reads.seen.dir && key.universe.is_none() {
            return Err(NotImplemented::bug(
                Stage::Body,
                "a solver frame read the candidate directory, but its memo key has no impl universe",
            ));
        }
        self.read(&reads);
        if !self.charge(key, heads, root) {
            return Ok((Outcome::leaf(Answer::OutOfFuel), heads));
        }
        // Committing (§3.5, rule TS-2): the heads alone pick the impl,
        // before any bound is solved. A goal with open variables that
        // more than one head could still answer stalls, so inference can
        // learn more; it never tries each head's bounds. Two heads that
        // match a goal with no open variable exist only beside an overlap
        // error (§5.4): the first in content order is taken.
        let open_goal = pool.has_infer(self_ty) || goal_args.iter().any(|a| pool.has_infer(*a));
        // A marker with no explicit impl for this head answers from the
        // type's parts (`module.marker.structural`); a part with an
        // explicit impl is left to it (`module.marker.explicit.only`).
        let sealed = *self.cx.decls.sealed();
        let walk = sealed.walk_of(tref.trait_);
        if yes.is_empty()
            && maybes == 0
            && goal_args.is_empty()
            && sealed.is_marker(self.cx.decls, pool, tref.trait_)
            && !matches!(pool.get(self_ty), TyData::Param(_) | TyData::Infer(_))
            // A std marker judges an opaque or projected type by its leaf
            // rule; a library marker has no answer for one.
            && (!matches!(walk, crate::sealed::Walk::Library(_))
                || !matches!(pool.get(self_ty), TyData::Opaque { .. } | TyData::Assoc { .. }))
        {
            let reads = std::cell::RefCell::new(Reads::default());
            let explicit = |w: crate::sealed::Walk, t: Ty| {
                crate::sealed::explicit_answer(&sealed, w, t, &mut |m, t| {
                    !reads
                        .borrow_mut()
                        .candidates(impls, pool, m, t, &[], false)
                        .is_empty()
                })
            };
            let cx = &mut *self.cx;
            let row = crate::sealed::marker_row(
                pool,
                cx.decls,
                walk,
                self_ty,
                &mut cx.body_memo.copies,
                &explicit,
            );
            let reads = reads.into_inner();
            if reads.seen.dir && key.universe.is_none() {
                return Err(NotImplemented::bug(
                    Stage::Body,
                    "a marker walk read the candidate directory, but its memo key has no impl universe",
                ));
            }
            self.read(&reads);
            // The probe's charge above paid for the goal, so the row
            // charges nothing: a reuse pays once too (rule TS-5).
            let (o, h) = self.supplied(key, cg, tref.trait_, row, depth, false)?;
            return Ok((o, h.saturating_add(heads)));
        }
        // `Clone` of a type that no impl head matches holds when the type
        // is `Copy` (`ref.clone.copy`), as rustc's builtin `Clone`
        // candidates answer the types no impl can name. The one sub-goal
        // is `Copy` itself, so a parameter's environment answers it. A
        // known head with variables inside, `List[{integer}]`, takes the
        // candidate too: its `Copy` sub-goal waits for the variables, as
        // rustc selects `Clone` for `vec![1, 2]` before the literal's
        // type is known. Only a bare variable has no candidate yet.
        if yes.is_empty()
            && maybes == 0
            && tref.trait_ == sealed.clone
            && sealed.clone != DefId::NONE
            && !matches!(pool.get(self_ty), TyData::Infer(_))
        {
            let row = Row::Holds(BuiltinImpl::Clone, vec![self_ty]);
            // As for a marker, the probe's charge paid for the goal.
            let (copy, h) = self.supplied(key, cg, sealed.copy, row, depth, false)?;
            // A successful copy uses *self, even when a field has its own
            // clone method. Preserve inference stalls and fuel limits.
            if matches!(copy.answer, Answer::Fails(_))
                && let TyData::Adt(AdtId::Declared(def), args) = pool.get(self_ty)
                && !self.cx.decls.excludes_auto_clone(def)
                && let CopyDecl::Members(mut members) | CopyDecl::NotCopy(mut members) =
                    self.cx.decls.copy_decl(def)
            {
                let args = pool.list_items(args);
                for ty in &mut members {
                    *ty = pool.subst_owner(*ty, def, args);
                }
                self.structural.push(self.stack.len() - 1);
                let result = self.supplied(
                    key,
                    cg,
                    sealed.clone,
                    Row::Holds(BuiltinImpl::StructuralClone, members),
                    depth,
                    false,
                );
                self.structural.pop();
                let (out, more) = result?;
                return Ok((out, heads.saturating_add(h).saturating_add(more)));
            }
            return Ok((copy, h.saturating_add(heads)));
        }
        // No head matches, and none can: a declared or primitive self type
        // keeps its head whatever its variables become, so `Range[{integer}]:
        // Unsigned` fails now, as rustc rejects a goal no impl's head unifies
        // with. A bare variable, a tuple or a projection still waits.
        let rigid = matches!(pool.get(self_ty), TyData::Adt(..) | TyData::Prim(_));
        if yes.is_empty() && maybes == 0 && (rigid || !pool.has_infer(self_ty)) {
            let fails = Answer::Fails(Box::new(FailInfo {
                learned: vec![],
                leaf: cg,
                chain: vec![],
                reason: FailReason::NoImpl,
            }));
            return Ok((Outcome::leaf(fails), heads));
        }
        let several = yes.len() + maybes > 1;
        match yes.into_iter().next() {
            Some(head) if maybes == 0 && !(open_goal && several) => {
                Ok((self.commit(head, depth)?, heads))
            }
            _ => {
                // The goal's variables, in first-occurrence order (§3.4).
                let mut on = Vec::new();
                let mut seen = HashSet::default();
                collect_vars(pool, self_ty, &mut on, &mut seen);
                for a in goal_args {
                    collect_vars(pool, *a, &mut on, &mut seen);
                }
                Ok((
                    Outcome::leaf(Answer::Stalled {
                        on,
                        learned: vec![],
                    }),
                    heads,
                ))
            }
        }
    }

    /// The compiler-supplied `Fn` implementation. Unlike the category
    /// rows in `sealed`, this one also matches the goal's trait arguments,
    /// so it lives beside the solver's ordinary head matching.
    fn supplied_fn(
        &mut self,
        key: &MemoKey,
        cg: CanonGoal,
        tref: TraitRef,
        self_ty: Ty,
        root: bool,
    ) -> (Outcome, u16) {
        let pool = self.cx.pool;
        // A closure type implements the traits of its signature, and only
        // `FnMut` when it changes a capture (`fn.trait.read-only`).
        let self_ty = match pool.get(self_ty) {
            TyData::Closure { writes, .. }
                if writes && tref.trait_ == self.cx.decls.sealed().fn_trait =>
            {
                let fails = Answer::Fails(Box::new(FailInfo {
                    learned: vec![],
                    leaf: cg,
                    chain: vec![],
                    reason: FailReason::NoImpl,
                }));
                return self.leaf(key, root, fails);
            }
            TyData::Closure { sig, .. } => sig,
            _ => self_ty,
        };
        let answer = match pool.get(self_ty) {
            TyData::Infer(v) => Answer::Stalled {
                on: vec![v],
                learned: vec![],
            },
            TyData::Fn { .. } => {
                let suspend = self.cx.decls.sealed().suspend;
                let expected = callable_args(pool, self_ty, suspend).unwrap_or(TyList::EMPTY);
                match match_list(pool, DefId::NONE, expected, tref.args, &mut Vec::new()) {
                    M::Yes => Answer::Holds {
                        obligations: RegionObligations::default(),
                        evidence: Evidence::Builtin(
                            if tref.trait_ == self.cx.decls.sealed().fn_mut_trait {
                                BuiltinImpl::FnMut
                            } else {
                                BuiltinImpl::Fn
                            },
                        ),
                        learned: learned_from(pool, expected, tref.args),
                    },
                    M::Maybe => {
                        let mut on = Vec::new();
                        let mut seen = HashSet::default();
                        for t in [self_ty]
                            .into_iter()
                            .chain(pool.list_items(tref.args).iter().copied())
                        {
                            collect_vars(pool, t, &mut on, &mut seen);
                        }
                        Answer::Stalled {
                            on,
                            learned: vec![],
                        }
                    }
                    M::No => Answer::Fails(Box::new(FailInfo {
                        learned: vec![],
                        leaf: cg,
                        chain: vec![],
                        reason: FailReason::NoImpl,
                    })),
                }
            }
            _ => Answer::Fails(Box::new(FailInfo {
                learned: vec![],
                leaf: cg,
                chain: vec![],
                reason: FailReason::NoImpl,
            })),
        };
        self.leaf(key, root, answer)
    }

    /// A compiler-supplied row's answer (§3.9): its subgoals, each on the
    /// same trait one level deeper, then a `Send` row's on `Sync`, in
    /// order; the first that does not hold decides, as a committed impl's
    /// bound plan does (§3.6).
    fn supplied(
        &mut self,
        key: &MemoKey,
        cg: CanonGoal,
        trait_: DefId,
        row: Row,
        depth: u32,
        root: bool,
    ) -> StageResult<(Outcome, u16)> {
        let (b, subs) = match row {
            Row::Stalled(v) => {
                return Ok(self.leaf(
                    key,
                    root,
                    Answer::Stalled {
                        on: vec![v],
                        learned: vec![],
                    },
                ));
            }
            Row::Fails(reason) => {
                let fails = Answer::Fails(Box::new(FailInfo {
                    learned: vec![],
                    leaf: cg,
                    chain: vec![],
                    reason,
                }));
                return Ok(self.leaf(key, root, fails));
            }
            Row::Holds(b, subs) => (b, subs.into_iter().map(|t| (trait_, t)).collect::<Vec<_>>()),
            Row::HoldsWithSync(b, subs, syncs) => {
                let sync = self.cx.decls.sealed().sync;
                let subs = subs.into_iter().map(|t| (trait_, t));
                (
                    b,
                    subs.chain(syncs.into_iter().map(|t| (sync, t))).collect(),
                )
            }
        };
        if !self.charge(key, 0, root) {
            return Ok((Outcome::leaf(Answer::OutOfFuel), 0));
        }
        let mut height = 1;
        for (trait_, self_ty) in subs {
            let sub = TraitRef {
                trait_,
                self_ty,
                args: TyList::EMPTY,
            };
            let o = self.goal(Ask::Implements(sub), depth + 1, false, true)?;
            height = height.max(above(o.height));
            match o.answer {
                Answer::Holds { .. } => {}
                Answer::Fails(info) => {
                    let out = Outcome {
                        answer: Answer::Fails(info),
                        height,
                        cut: false,
                    };
                    return Ok((out, 0));
                }
                other => {
                    let out = Outcome {
                        answer: other,
                        height,
                        cut: o.cut,
                    };
                    return Ok((out, 0));
                }
            }
        }
        let holds = Outcome {
            answer: Answer::Holds {
                obligations: if b == BuiltinImpl::Static
                    && !matches!(
                        self.cx.pool.get(cg.self_ty),
                        TyData::Prim(_)
                            | TyData::Never
                            | TyData::Poison
                            | TyData::Const(_)
                            | TyData::Row(_)
                            | TyData::Context(_)
                    ) {
                    RegionObligations::new(self.cx.pool, None, TyList::EMPTY, Vec::new())
                } else {
                    RegionObligations::default()
                },
                evidence: Evidence::Builtin(b),
                learned: vec![],
            },
            height,
            cut: false,
        };
        Ok((holds, 0))
    }

    /// Solves the bound plan of the one impl a goal committed to (§3.6).
    /// The first step that does not hold decides; a failing step fails
    /// the goal, with this impl added to the front of its chain (§10.1).
    fn commit(
        &mut self,
        (row, args, t, head_learning): (ImplRef, Vec<Ty>, &ImplTable, Vec<(InferVar, Ty)>),
        depth: u32,
    ) -> StageResult<Outcome> {
        let pool = self.cx.pool;
        let r = row.row as usize;
        let mut height = 1;
        let mut step_args = args.clone();
        let mut goals = row_goals(pool, self.cx.impls, t, r, &step_args);
        let mut requirements = Vec::new();
        let mut prior_learning = Vec::new();
        let mut k = 0;
        while let Some(&(step, sub)) = goals.get(k) {
            k += 1;
            let o = self.goal(Ask::Implements(sub), depth + 1, false, true)?;
            height = height.max(above(o.height));
            // A `Copy` bound on an argument still open waits for the
            // construction that fixes it, which checks it there
            // (`ref.copy.generic.explicit`), so it does not stall the impl.
            if sub.trait_ == self.cx.decls.sealed().copy
                && matches!(pool.get(sub.self_ty), TyData::Infer(_))
                && matches!(o.answer, Answer::Stalled { .. })
            {
                continue;
            }
            match o.answer {
                Answer::Holds {
                    learned,
                    obligations,
                    ..
                } => {
                    if !obligations.is_empty() {
                        requirements.push((step, obligations));
                    }
                    // A bare variable that a step learned fixes the impl
                    // argument for the later steps, as a `Copy` bound
                    // after `I < Iterator[T]` (`ref.copy.generic.explicit`).
                    let mut fixed = false;
                    for a in &mut step_args {
                        if let TyData::Infer(v) = pool.get(*a)
                            && let Some(&(_, x)) = learned.iter().find(|(w, _)| *w == v)
                        {
                            *a = x;
                            fixed = true;
                        }
                    }
                    if fixed {
                        goals = row_goals(pool, self.cx.impls, t, r, &step_args);
                    }
                    if !learned.is_empty() {
                        prior_learning.push(learned);
                    }
                }
                Answer::Fails(mut info) => {
                    info.learned.extend(prior_learning.into_iter().flatten());
                    info.learned
                        .extend(head_var_values(pool, t.def[r], &step_args, head_learning));
                    info.chain.insert(
                        0,
                        ChainStep {
                            impl_row: row,
                            step,
                            origin: t.origin[r],
                        },
                    );
                    return Ok(Outcome {
                        answer: Answer::Fails(info),
                        height,
                        cut: false,
                    });
                }
                Answer::Stalled { on, mut learned } => {
                    // TS-2 selected this head before any bound was asked.
                    // Keep its equations even though the nested proof waits:
                    // like rustc's Maybe response, uncertainty is not loss of
                    // the selected head's canonical variable values.
                    learned.extend(prior_learning.into_iter().flatten());
                    learned.extend(head_var_values(pool, t.def[r], &step_args, head_learning));
                    return Ok(Outcome {
                        answer: Answer::Stalled { on, learned },
                        height,
                        cut: o.cut,
                    });
                }
                other => {
                    return Ok(Outcome {
                        answer: other,
                        height,
                        cut: o.cut,
                    });
                }
            }
        }
        let mut learned: Vec<_> = prior_learning.into_iter().flatten().collect();
        learned.extend(head_var_values(pool, t.def[r], &step_args, head_learning));
        Ok(Outcome {
            answer: Answer::Holds {
                obligations: if requirements.is_empty()
                    && !t.head_outlives.get(r).copied().unwrap_or(false)
                {
                    RegionObligations::default()
                } else {
                    RegionObligations::new(pool, Some(row), pool.list(&step_args), requirements)
                },
                evidence: Evidence::Impl {
                    row,
                    args: pool.list(&args),
                },
                learned,
            },
            height,
            cut: false,
        })
    }
}

/// The same committed-head variable values for Holds, Stalled and Fails.
/// A single substitution memo spans the whole right-hand-side forest.
fn head_var_values(
    pool: Types<'_>,
    owner: DefId,
    args: &[Ty],
    mut values: Vec<(InferVar, Ty)>,
) -> Vec<(InferVar, Ty)> {
    pool.subst_many(values.iter_mut().map(|(_, t)| t), &|p| {
        (p.owner == owner)
            .then(|| args.get(usize::from(p.index)).copied())
            .flatten()
    });
    values
}

/// The variables of `t` in first-occurrence order, each distinct node
/// walked once (`seen`), so each variable is pushed once.
fn collect_vars(pool: Types<'_>, t: Ty, out: &mut Vec<InferVar>, seen: &mut HashSet<Ty>) {
    if !pool.has_infer(t) {
        return;
    }
    hd_base::stack::all(t, |t, stack| {
        if !pool.has_infer(t) || !seen.insert(t) {
            return true;
        }
        crate::work::type_node();
        let start = stack.len();
        match pool.get(t) {
            TyData::Infer(v) => out.push(v),
            TyData::Adt(_, args) | TyData::TraitValue { args, .. } => {
                stack.extend_from_slice(pool.list_items(args));
            }

            TyData::Ref { inner, .. } => stack.push(inner),
            TyData::Fn { params, result, .. } => {
                stack.extend_from_slice(pool.list_items(params));
                stack.push(result);
            }
            TyData::Closure { sig, captures, .. } => {
                stack.push(sig);
                stack.extend_from_slice(pool.list_items(captures));
            }
            // A stall names the variables of the goal's own structure; one
            // inside a projection, an opaque type or a row waits with it.
            TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Opaque { .. }
            | TyData::Param(_)
            | TyData::Const(_)
            | TyData::Assoc { .. }
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => {}
        }
        stack[start..].reverse();
        true
    });
}

/// Goal arguments that are bare variables learn the matching head
/// argument (§8.1 `learned`).
fn learned_from(pool: Types<'_>, head: TyList, goal: TyList) -> Vec<(InferVar, Ty)> {
    pool.list_items(goal)
        .iter()
        .copied()
        .zip(pool.list_items(head).iter().copied())
        .filter_map(|(g, h)| match pool.get(g) {
            TyData::Infer(v) => Some((v, h)),
            _ => None,
        })
        .collect()
}

/// §9.3's rows: a trait value `self_ty` of `value` satisfies a goal on its
/// own trait with equal arguments (`trait.dyn.bound.reference-binding`) and on
/// each supertrait, whose arguments are the elaborated ones
/// (`trait.dyn.bound.reference`). Returns what the goal's bare variables learn, or
/// `None` when no row holds. Supertraits are walked depth first in
/// declared order, as an environment is elaborated (§4.2).
fn trait_value_holds(
    pool: Types<'_>,
    decls: &dyn Declarations,
    value: (DefId, TyList),
    self_ty: Ty,
    goal: TraitRef,
) -> Option<Vec<(InferVar, Ty)>> {
    // The supertrait graph is acyclic (`trait.super.acyclic`: the resolver
    // cuts a reported cycle), so the walk ends without a depth limit; a
    // trait reached again at the same arguments is skipped.
    let mut stack = vec![value];
    let mut seen: HashSet<(DefId, TyList)> = HashSet::default();
    while let Some((def, args)) = stack.pop() {
        if !seen.insert((def, args)) {
            continue;
        }
        if def == goal.trait_ {
            let m = match_list(pool, DefId::NONE, args, goal.args, &mut Vec::new());
            if m != M::No {
                // The bound holds only when every member of its trait and
                // supertraits works through the value (trait.dyn.bound.reference).
                if !all_members_available(
                    pool,
                    decls,
                    goal.trait_,
                    match pool.get(self_ty) {
                        TyData::Ref { mutable, .. } => Some(mutable),
                        _ => None,
                    },
                ) {
                    return None;
                }
                return Some(learned_from(pool, args, goal.args));
            }
        }
        let argv = pool.list_items(args);
        let supers = decls.supertraits(def);
        for s in supers.iter().rev() {
            let s = pool.subst(*s, &|p: ParamRef| {
                if p.owner != def {
                    return None;
                }
                match p.index {
                    0 => Some(self_ty),
                    i => argv.get(usize::from(i) - 1).copied(),
                }
            });
            if let TyData::TraitValue {
                def: d, args: a, ..
            } = pool.get(s)
            {
                stack.push((d, a));
            }
        }
    }
    None
}

/// Whether no member of `trait_` or of its supertraits is unavailable on a
/// `dyn` value (trait.dyn.bound.reference).
fn all_members_available(
    pool: Types<'_>,
    decls: &dyn Declarations,
    trait_: DefId,
    reference: Option<bool>,
) -> bool {
    let mut seen = vec![trait_];
    let mut todo = vec![trait_];
    while let Some(t) = todo.pop() {
        if reference.map_or_else(
            || decls.has_unavailable_member(t),
            |mutable| decls.has_unavailable_reference_member(t, mutable),
        ) {
            return false;
        }
        for s in decls.supertraits(t) {
            if let TyData::TraitValue { def, .. } = pool.get(*s)
                && !seen.contains(&def)
            {
                seen.push(def);
                todo.push(def);
            }
        }
    }
    true
}

/// Whether `t` names an impl parameter of `owner` that `fixed` leaves open.
fn reads_fresh(pool: Types<'_>, owner: DefId, t: Ty, fixed: &[Option<Ty>]) -> bool {
    let hit = std::cell::Cell::new(false);
    let _ = pool.subst(t, &|p: ParamRef| {
        if p.owner == owner && fixed.get(p.index as usize).copied().flatten().is_none() {
            hit.set(true);
        }
        None
    });
    hit.get()
}

impl Search<'_, '_> {
    /// `Instantiations { S, Tr }` (§6.5): every impl head of `Tr` that
    /// matches `S` with all trait arguments open, as schemes in content
    /// order. The target fixes some impl parameters; the plan steps over
    /// those alone are solved here, and a candidate whose step fails is
    /// dropped. Steps that read a fresh parameter, or that stall on a
    /// variable of `S`, are the candidate's residual obligations.
    fn instantiations(
        &mut self,
        key: &MemoKey,
        self_ty: Ty,
        trait_: DefId,
        depth: u32,
        root: bool,
    ) -> StageResult<(Outcome, u16)> {
        let pool = self.cx.pool;
        let impls = self.cx.impls;
        match pool.get(self_ty) {
            TyData::Poison => {
                let holds = Answer::Holds {
                    obligations: RegionObligations::default(),
                    evidence: Evidence::Poison,
                    learned: vec![],
                };
                return Ok(self.leaf(key, root, holds));
            }
            TyData::Infer(v) => {
                return Ok(self.leaf(
                    key,
                    root,
                    Answer::Stalled {
                        on: vec![v],
                        learned: vec![],
                    },
                ));
            }
            // Bounds, not impl rows, answer these: the checker reads a
            // parameter's or an opaque result's clauses and a trait value's
            // own arguments before it asks (`instantiation_args`).
            TyData::Param(_) | TyData::Opaque { .. } | TyData::TraitValue { .. } => {
                return Err(NotImplemented::bug(
                    Stage::Body,
                    "an Instantiations goal on a parameter, opaque result or trait value, whose bounds the checker reads",
                ));
            }
            // Impl heads match the rest below.
            TyData::Prim(_)
            | TyData::Never
            | TyData::Adt(..)
            | TyData::Fn { .. }
            | TyData::Closure { .. }
            | TyData::Const(_)
            | TyData::Assoc { .. }
            | TyData::Ref { .. }
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => {}
        }
        let mut reads = Reads::default();
        let mut out = Vec::new();
        let mut maybe = false;
        let cands = reads.candidates(impls, pool, trait_, self_ty, &[], true);
        let heads = u16::try_from(cands.len()).unwrap_or(u16::MAX);
        // The rows that match, with their impl arguments, before any step
        // is asked: the probe is charged first (rule TS-5).
        let mut matched = Vec::new();
        for (at, t) in cands {
            let r = at.row as usize;
            if matches!(
                t.origin[r],
                ImplOrigin::TupleTemplate | ImplOrigin::UnionTemplate
            ) {
                let fits = matches!(
                    (t.origin[r], pool.get(self_ty)),
                    (
                        ImplOrigin::TupleTemplate,
                        TyData::Adt(AdtId::Product { .. }, _)
                    ) | (ImplOrigin::UnionTemplate, TyData::Adt(ANON_SUM, _))
                );
                if fits {
                    matched.push((at, t, None));
                }
                continue;
            }
            if family_excludes(pool, impls, t, r, self_ty, &mut reads) {
                continue;
            }
            let owner = t.def[r];
            let mut binds = Vec::new();
            match match_ty(pool, owner, t.head_self[r], self_ty, &mut binds) {
                M::No => continue,
                M::Maybe => {
                    maybe = true;
                    continue;
                }
                M::Yes => {}
            }
            let n = usize::from(t.n_params[r]).max(binds.len());
            let mut fixed: Vec<Option<Ty>> =
                (0..n).map(|i| binds.get(i).copied().flatten()).collect();
            apply_binds_in(pool, impls, t, r, &mut fixed, &mut reads);
            matched.push((at, t, Some(fixed)));
        }
        if reads.seen.dir && key.universe.is_none() {
            return Err(NotImplemented::bug(
                Stage::Body,
                "an Instantiations frame read the directory without a universe",
            ));
        }
        self.read(&reads);
        if !self.charge(key, heads, root) {
            return Ok((Outcome::leaf(Answer::OutOfFuel), heads));
        }
        let mut height = 1;
        for (at, t, fixed) in matched {
            let r = at.row as usize;
            let Some(fixed) = fixed else {
                // An anonymous-shape template's member steps decide, as a
                // fixed parameter's plan steps do below.
                let first = u16::try_from(t.plan[r].len()).unwrap_or(u16::MAX);
                let goals = impls
                    .tuple_plan(t.def[r])
                    .map_or_default(|steps| match t.origin[r] {
                        ImplOrigin::TupleTemplate | ImplOrigin::UnionTemplate => {
                            positional_goals(pool, t.def[r], &steps, self_ty, first)
                        }
                        _ => Vec::new(),
                    });
                let mut residual = Vec::new();
                let mut dropped = false;
                for (i, sub) in goals {
                    let o = self.goal(Ask::Implements(sub), depth + 1, false, true)?;
                    height = height.max(above(o.height));
                    match o.answer {
                        Answer::Holds { .. } => {}
                        Answer::Fails(_) => {
                            dropped = true;
                            break;
                        }
                        Answer::Stalled { .. } => residual.push(i),
                        other => {
                            let o = Outcome {
                                answer: other,
                                height,
                                cut: o.cut,
                            };
                            return Ok((o, heads));
                        }
                    }
                }
                if !dropped {
                    out.push(Candidate {
                        obligations: RegionObligations::default(),
                        row: at,
                        n_fresh: 0,
                        impl_args: TyList::EMPTY,
                        args: t.head_args[r],
                        residual,
                    });
                }
                continue;
            };
            let owner = t.def[r];
            let impl_args: Vec<Ty> = (0u16..)
                .zip(&fixed)
                .map(|(index, a)| {
                    a.unwrap_or_else(|| pool.intern_ty(&TyData::Param(ParamRef { owner, index })))
                })
                .collect();
            let goals = plan_goals(pool, t, r, &impl_args);
            let mut residual = Vec::new();
            let mut requirements = Vec::new();
            let mut dropped = false;
            for (i, step) in (0u16..).zip(&t.plan[r]) {
                let PlanStep::Bound {
                    param, args: sargs, ..
                } = step
                else {
                    continue;
                };
                let open = fixed.get(usize::from(*param)).copied().flatten().is_none()
                    || pool
                        .list_items(*sargs)
                        .iter()
                        .any(|a| reads_fresh(pool, owner, *a, &fixed));
                if open {
                    residual.push(i);
                    continue;
                }
                let Some(&(_, sub)) = goals.iter().find(|(k, _)| *k == i) else {
                    continue;
                };
                let o = self.goal(Ask::Implements(sub), depth + 1, false, true)?;
                height = height.max(above(o.height));
                match o.answer {
                    Answer::Holds { obligations, .. } => {
                        if !obligations.is_empty() {
                            requirements.push((i, obligations));
                        }
                    }
                    Answer::Fails(_) => {
                        dropped = true;
                        break;
                    }
                    Answer::Stalled { .. } => residual.push(i),
                    other => {
                        let o = Outcome {
                            answer: other,
                            height,
                            cut: o.cut,
                        };
                        return Ok((o, heads));
                    }
                }
            }
            if dropped {
                continue;
            }
            let args: Vec<Ty> = pool
                .list_items(t.head_args[r])
                .iter()
                .map(|a| pool.subst_owner(*a, owner, &impl_args))
                .collect();
            out.push(Candidate {
                obligations: if requirements.is_empty()
                    && !t.head_outlives.get(r).copied().unwrap_or(false)
                {
                    RegionObligations::default()
                } else {
                    RegionObligations::new(pool, Some(at), pool.list(&impl_args), requirements)
                },
                row: at,
                n_fresh: u8::try_from(fixed.iter().filter(|a| a.is_none()).count())
                    .unwrap_or(u8::MAX),
                impl_args: pool.list(&impl_args),
                args: pool.list(&args),
                residual,
            });
        }
        let done = |answer| {
            let o = Outcome {
                answer,
                height,
                cut: false,
            };
            Ok((o, heads))
        };
        if maybe {
            let mut on = Vec::new();
            collect_vars(pool, self_ty, &mut on, &mut HashSet::default());
            return done(Answer::Stalled {
                on,
                learned: vec![],
            });
        }
        if out.is_empty() {
            let tref = TraitRef {
                trait_,
                self_ty,
                args: TyList::EMPTY,
            };
            let Some((leaf, _)) = canonicalize(pool, GoalKind::Instantiations, tref, None) else {
                return done(Answer::Overflow);
            };
            return done(Answer::Fails(Box::new(FailInfo {
                learned: vec![],
                leaf,
                chain: vec![],
                reason: FailReason::NoImpl,
            })));
        }
        done(Answer::Candidates(out))
    }

    /// The trait part of `Methods` (§6.5 step 3): one `Instantiations`
    /// goal per trait, in the given order; a trait the receiver does not
    /// implement adds nothing. The answer lists every candidate (its
    /// row's trait tells them apart); none at all is an empty list. The
    /// `Methods` goal itself is not memoized: its key would need the
    /// module's availability, and its `Instantiations` goals are.
    fn methods(&mut self, receiver: Ty, traits: &[DefId]) -> StageResult<Answer> {
        let s = receiver;
        let mut all = Vec::new();
        for tr in traits {
            match self
                .goal(Ask::Instantiations(s, *tr), 0, true, true)?
                .answer
            {
                Answer::Candidates(c) => all.extend(c),
                Answer::Fails(_) => {}
                other => return Ok(other),
            }
        }
        Ok(Answer::Candidates(all))
    }
}

/// The parameter a clause on `t` is about: `t` itself, or the parameter
/// a rigid projection such as `I::IntoIter` projects from.
fn clause_param(pool: Types<'_>, t: Ty) -> Option<ParamRef> {
    let mut leaf = t;
    hd_base::stack::all(t, |t, stack| {
        if let TyData::Assoc { self_ty, .. } = pool.get(t) {
            stack.push(self_ty);
            true
        } else {
            leaf = t;
            false
        }
    });
    match pool.get(leaf) {
        TyData::Param(p) => Some(p),
        TyData::Opaque { owner, .. } => Some(ParamRef {
            owner,
            index: u16::MAX,
        }),
        _ => None,
    }
}

/// Answers one goal: [`Solver::solve`] without its recording hook.
pub(crate) fn solve_unrecorded(
    cx: &mut SolveCx<'_>,
    goal: &Goal,
    fuel: &mut Fuel,
) -> StageResult<Answer> {
    let mut s = Search::new(cx, fuel);
    match goal {
        // Bindings do not reach the answer yet, so a goal that has
        // some is asked without the memo, whose key leaves them out.
        Goal::Implements { tref, bindings } => Ok(s
            .goal(Ask::Implements(*tref), 1, true, bindings.is_empty())?
            .answer),
        Goal::Instantiations { self_ty, trait_ } => {
            let ask = Ask::Instantiations(*self_ty, *trait_);
            Ok(s.goal(ask, 1, true, true)?.answer)
        }
        Goal::Methods {
            receiver, traits, ..
        } => s.methods(*receiver, traits),
    }
}

impl Solver for TableSolver {
    fn solve(&self, cx: &mut SolveCx<'_>, goal: &Goal, fuel: &mut Fuel) -> StageResult<Answer> {
        #[cfg(feature = "testing")]
        if let Some(memo) = cx.body_memo.replay.clone() {
            let before = fuel.left();
            let answer = solve_unrecorded(cx, goal, fuel)?;
            memo.record(cx, goal, (before, fuel.left()), &answer);
            return Ok(answer);
        }
        solve_unrecorded(cx, goal, fuel)
    }

    fn select(&self, cx: &mut SolveCx<'_>, tref: ConcreteTraitRef) -> StageResult<Selection> {
        let mut fuel = Fuel::new(Fuel::BODY_DEFAULT);
        let mut s = Search::new(cx, &mut fuel);
        match s.goal(Ask::Implements(tref.0), 0, true, true)?.answer {
            Answer::Holds {
                evidence: Evidence::Impl { row, args },
                ..
            } => Ok(Selection::Impl {
                impl_row: row,
                args,
            }),
            Answer::Holds {
                evidence: Evidence::Builtin(b),
                ..
            } => Ok(Selection::Builtin(b)),
            _ => Err(NotImplemented::bug(
                Stage::Collect,
                "trait selection failed after type checking; the checker should have reported an unsatisfied or ambiguous bound",
            )),
        }
    }
}

/// A projection whose normal form needs more associated-type bindings,
/// one after another, than `hd_base::limits::PROJECTION_DEPTH`
/// (`trait.assoc.projection.depth`), or one whose bindings come back to
/// it (`trait.assoc.projection.cycle`): `trait-resolution-depth`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectionTooDeep {
    /// The projection of the type asked about that the chain starts at,
    /// its base normalized.
    pub head: Ty,
}

/// Replaces every projection in `t` whose base is concrete by the binding
/// of the impl whose head matches it (§4.3, codegen's mode): the checker
/// has proven the goal, so a head match is enough. A projection on a
/// parameter or a variable, or one no impl binds, is kept. A chain past
/// `PROJECTION_DEPTH` bindings is an error, not an answer.
///
/// Cost: one head match per binding followed, at most `PROJECTION_DEPTH`
/// per distinct projection in `t`; each distinct part is walked once per
/// binding depth it is reached at.
pub fn normalize_concrete(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: Ty,
) -> Result<Ty, ProjectionTooDeep> {
    ConcreteNorm::default().normalize(pool, impls, t)
}

/// [`normalize_concrete`] over many types under one impl view, keeping
/// each distinct part's normal form across them: a walk that normalizes
/// each part of a type it visits does linear work, not work per path.
#[derive(Default)]
pub struct ConcreteNorm(Reads);

impl ConcreteNorm {
    /// `t` normalized as [`normalize_concrete`] does; `impls` is the same
    /// view at every call.
    pub fn normalize(
        &mut self,
        pool: Types<'_>,
        impls: Impls<'_>,
        t: Ty,
    ) -> Result<Ty, ProjectionTooDeep> {
        norm_concrete(pool, impls, t, 0, &mut self.0)
    }
}

fn norm_list(
    pool: Types<'_>,
    impls: Impls<'_>,
    l: TyList,
    depth: u32,
    reads: &mut Reads,
) -> Result<TyList, ProjectionTooDeep> {
    let mut out = Vec::with_capacity(pool.list_items(l).len());
    for x in pool.list_items(l).iter().copied() {
        out.push(norm_concrete(pool, impls, x, depth, reads)?);
    }
    Ok(pool.list(&out))
}

/// `t` normalized, `depth` bindings into the chain that reached it. Its
/// parts are normalized at the same depth; a binding followed is one
/// deeper, and the binding past `PROJECTION_DEPTH` is the error.
fn norm_concrete(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: Ty,
    depth: u32,
    reads: &mut Reads,
) -> Result<Ty, ProjectionTooDeep> {
    if !pool.has_assoc(t) {
        return Ok(t);
    }
    if let Some(&r) = reads.norm.get(&(t, depth)) {
        return r;
    }
    crate::work::type_node();
    let r = norm_node(pool, impls, t, depth, reads);
    reads.norm.insert((t, depth), r);
    r
}

/// [`norm_concrete`] of a type holding a projection, not yet memoized.
fn norm_node(
    pool: Types<'_>,
    impls: Impls<'_>,
    t: Ty,
    depth: u32,
    reads: &mut Reads,
) -> Result<Ty, ProjectionTooDeep> {
    let d = match pool.get(t) {
        TyData::Assoc {
            assoc,
            trait_,
            self_ty,
            args,
        } => {
            let s = norm_concrete(pool, impls, self_ty, depth, reads)?;
            let a = norm_list(pool, impls, args, depth, reads)?;
            if let Some(x) = project_concrete(pool, impls, assoc, trait_, s, a, reads) {
                let head = || {
                    pool.intern_ty(&TyData::Assoc {
                        assoc,
                        trait_,
                        self_ty: s,
                        args: a,
                    })
                };
                if depth >= hd_base::limits::PROJECTION_DEPTH {
                    return Err(ProjectionTooDeep { head: head() });
                }
                // The chain is named by the projection of `t` it starts
                // at, which a message can point to, not by its 65th step.
                return norm_concrete(pool, impls, x, depth + 1, reads).map_err(|e| {
                    if depth == 0 {
                        ProjectionTooDeep { head: head() }
                    } else {
                        e
                    }
                });
            }
            TyData::Assoc {
                assoc,
                trait_,
                self_ty: s,
                args: a,
            }
        }
        // An opaque type and a row keep their projections, and so does a
        // function type's row.
        TyData::Opaque { .. } | TyData::Row(_) | TyData::Context(_) => return Ok(t),
        _ => {
            let mut map = NormConcrete {
                pool,
                impls,
                depth,
                reads,
                failed: None,
            };
            let r = pool.map_children(t, &mut map);
            return map.failed.map_or(Ok(r), Err);
        }
    };
    Ok(pool.intern_ty(&d))
}

/// [`norm_concrete`] applied to each child of a type; rows are left as
/// they are. The first child past the limit is kept in `failed`, and the
/// rest are left as they are.
struct NormConcrete<'p, 'i, 'r> {
    pool: Types<'p>,
    impls: Impls<'i>,
    depth: u32,
    reads: &'r mut Reads,
    failed: Option<ProjectionTooDeep>,
}

impl crate::TyMap for NormConcrete<'_, '_, '_> {
    fn ty(&mut self, t: Ty) -> Ty {
        if self.failed.is_some() {
            return t;
        }
        norm_concrete(self.pool, self.impls, t, self.depth, self.reads).unwrap_or_else(|e| {
            self.failed = Some(e);
            t
        })
    }
    fn row(&mut self, r: crate::RowId) -> crate::RowId {
        r
    }
}

/// One projection step on a concrete base: a trait value's binding, or
/// the binding of the impl whose head matches. Trait arguments left
/// implicit (`Self::Out`) are open, so the directory is read.
fn project_concrete(
    pool: Types<'_>,
    impls: Impls<'_>,
    assoc: DefId,
    trait_: DefId,
    self_ty: Ty,
    args: TyList,
    reads: &mut Reads,
) -> Option<Ty> {
    let base = self_ty;
    if pool.has_param(base) || pool.has_infer(base) || pool.has_assoc(base) {
        return None;
    }
    let value_ty = match pool.get(base) {
        TyData::Ref { inner, .. } => inner,
        _ => base,
    };
    if let TyData::TraitValue { bindings, .. } = pool.get(value_ty) {
        return bindings.iter().find(|(k, _)| *k == assoc).map(|(_, b)| *b);
    }
    let goal_args = pool.list_items(args);
    let open = goal_args.iter().any(|a| open_arg(pool, *a))
        || (goal_args.is_empty() && impls.implicit_args(trait_, 0));
    let cands = reads.candidates(impls, pool, trait_, base, goal_args, open);
    for (at, t) in cands {
        let r = at.row as usize;
        let Some((_, b)) = t.assoc[r].iter().find(|(k, _)| *k == assoc) else {
            continue;
        };
        if family_excludes(pool, impls, t, r, base, reads) {
            continue;
        }
        let owner = t.def[r];
        let mut binds = Vec::new();
        if match_ty(pool, owner, t.head_self[r], base, &mut binds) != M::Yes {
            continue;
        }
        // `Self::Out` may leave the trait's arguments implicit.
        let head_args = pool.list_items(t.head_args[r]);
        if !goal_args.is_empty()
            && (goal_args.len() != head_args.len()
                || head_args
                    .iter()
                    .zip(goal_args)
                    .any(|(h, g)| match_ty(pool, owner, *h, *g, &mut binds) != M::Yes))
        {
            continue;
        }
        // A parameter only a binding or a callable bound fixes.
        binds.resize(usize::from(t.n_params[r]).max(binds.len()), None);
        apply_binds_in(pool, impls, t, r, &mut binds, reads);
        return Some(pool.subst(*b, &|p: ParamRef| {
            (p.owner == owner)
                .then(|| binds.get(p.index as usize).copied().flatten())
                .flatten()
        }));
    }
    None
}

/// One probe per present key code, shared by owned and unit-backed tables.
pub(crate) fn has_rows_at(rows: &HashMap<u64, Vec<DefId>>, codes: [Option<u64>; 3]) -> bool {
    codes.into_iter().flatten().any(|c| rows.contains_key(&c))
}

#[cfg(test)]
mod tests {
    use crate::AdtId;
    #[test]
    fn tuple_head_keys_keep_arities_above_u16_distinct() {
        let pool = InternPool::new();
        for count in [65_535u32, 65_536, 65_537] {
            let ty = pool.product(pool.list(&vec![Ty::I32; count as usize]), None);
            assert_eq!(
                super::HeadKey::of(pool.types(), ty),
                super::HeadKey::Tuple(count)
            );
        }
    }

    #[test]
    fn whole_key_indexes_are_shared_and_unrelated_state_does_not_rebuild_them() {
        let memo = super::GlobalMemo::default();
        let builds = std::sync::atomic::AtomicUsize::new(0);
        let key = crate::Ty(10);
        let gp = InternPool::new();
        let instance = (hd_base::DefId::from_raw(20), crate::TyList::EMPTY);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                // cost: four fixed workers contend on one memoized key.
                scope.spawn(|| {
                    let index = memo.supertrait_key_index(key, Types::of(&gp), || {
                        builds.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        [(instance, vec![crate::Ty::I32])].into_iter().collect()
                    });
                    assert_eq!(index[&instance], [crate::Ty::I32]);
                });
            }
        });
        for i in 0..10_000 {
            memo.supertrait_key_index(crate::Ty(1000 + i), Types::of(&gp), || {
                [(
                    (hd_base::DefId::from_raw(1000 + i), crate::TyList::EMPTY),
                    vec![crate::Ty::I32],
                )]
                .into_iter()
                .collect()
            });
        }
        memo.supertrait_key_index(key, Types::of(&gp), || panic!("cached key rebuilt"));
        assert_eq!(builds.load(std::sync::atomic::Ordering::Relaxed), 1);
        memo.with_supertrait_key_suppliers(instance, &[], |suppliers| {
            assert_eq!(*suppliers[0].lock().unwrap(), [(key, crate::Ty::I32)]);
        });
    }

    #[test]
    fn shared_superkey_binding_facts_grow_once_not_per_supplier() {
        for n in [100u32, 1000] {
            let pool = InternPool::new();
            let memo = GlobalMemo::default();
            let instance = (hd_base::DefId::from_raw(20), TyList::EMPTY);
            let key = pool.intern_ty(&TyData::TraitValue {
                def: instance.0,
                args: instance.1,
                bindings: (0..n)
                    .map(|i| (hd_base::DefId::from_raw(100 + i), Ty::I32))
                    .collect(),
            });
            for i in 0..n {
                memo.supertrait_key_index(Ty(20000 + i), pool.types(), || {
                    [(instance, vec![key])].into_iter().collect()
                });
            }
            let bindings = memo.supertrait_binding_suppliers.lock().unwrap();
            assert_eq!(bindings.len(), n as usize);
            assert_eq!(bindings.values().map(Vec::len).sum::<usize>(), n as usize);
            drop(bindings);
            memo.with_supertrait_key_suppliers(
                instance,
                &[(hd_base::DefId::from_raw(100), Ty::I32)],
                |groups| {
                    assert_eq!(groups.len(), 1);
                    assert_eq!(groups[0].lock().unwrap().len(), n as usize);
                },
            );
        }
    }

    #[test]
    fn supplier_queries_borrow_groups_without_copying_the_candidate_set() {
        for n in [100, 1000] {
            let memo = GlobalMemo::default();
            let instance = (hd_base::DefId::from_raw(20), TyList::EMPTY);
            let binding = (hd_base::DefId::from_raw(21), Ty::I32);
            let groups: Vec<_> = (0..n)
                .map(|_| std::sync::Arc::new(std::sync::Mutex::new(vec![(Ty::I32, Ty::I32)])))
                .collect();
            let address = groups.as_ptr();
            memo.supertrait_binding_suppliers
                .lock()
                .unwrap()
                .insert((instance, binding), groups);
            for _ in 0..n {
                memo.with_supertrait_key_suppliers(instance, &[binding], |buckets| {
                    assert_eq!(buckets.as_ptr(), address);
                    assert_eq!(buckets.len(), n);
                    assert_eq!(buckets[0].lock().unwrap().len(), 1);
                });
            }
        }
    }

    use super::{
        BodyMemo, ConcreteTraitRef, GlobalMemo, Goal, GoalKind, HeadKey, ImplOrigin, ImplTable,
        ImplUniverses, M, MemoKey, MemoKind, ParamEnv, SolveCx, Solver, TableSolver, TraitRef,
        canonicalize, match_ty,
    };
    use super::{RegionObligations, bind_head};
    use crate::pool::{
        InternPool, LocalPool, Prim, RowData, RowParamRef, Ty, TyData, TyList, Types,
    };
    use crate::unify::{InferTable, VarKind};
    use hd_base::{DefId, Fuel, ModuleId, UnitId};

    #[test]
    fn variable_collection_at_depth_1000_fits_a_small_stack() {
        std::thread::Builder::new()
            // cost: one 96 KiB thread for this test.
            .stack_size(96 << 10)
            .spawn(|| {
                let global = InternPool::new();
                let local = LocalPool::new();
                let pool = Types::with_local(&global, &local);
                let mut infer = InferTable::default();
                let vars: Vec<_> = (0..4)
                    .map(|_| infer.fresh(pool, VarKind::General))
                    .collect();
                let ids: Vec<_> = vars
                    .iter()
                    .map(|&t| match pool.get(t) {
                        TyData::Infer(v) => v,
                        _ => unreachable!("fresh variable"),
                    })
                    .collect();
                for depth in [100, 1_000] {
                    let mut t = pool.product(pool.list(&[vars[1], vars[0], vars[1]]), None);
                    for _ in 0..depth {
                        t = pool.product(pool.list(&[t, t]), None);
                    }
                    let root = pool.intern_ty(&TyData::Fn {
                        params: pool.list(&[t]),
                        result: vars[2],
                        row: pool.row(&RowData {
                            keys: vec![vars[3]],
                            params: vec![],
                        }),
                        suspends: false,
                        inputs: crate::Inputs::Fixed,
                        deps: crate::FnDeps::NONE,
                    });
                    let mut out = Vec::new();
                    let mut seen = hd_base::HashSet::default();
                    let ((), work) = crate::work::count_type_nodes(|| {
                        super::collect_vars(pool, root, &mut out, &mut seen);
                    });
                    assert_eq!(
                        out,
                        [ids[1], ids[0], ids[2]],
                        "first occurrence order; row variables stay hidden"
                    );
                    assert_eq!(work, depth + 5);
                    let ((), repeat) = crate::work::count_type_nodes(|| {
                        super::collect_vars(pool, root, &mut out, &mut seen);
                    });
                    assert_eq!(repeat, 0);
                    assert_eq!(out.len(), 3);
                }
            })
            .expect("thread")
            .join()
            .expect("no stack overflow");
    }

    #[test]
    fn clause_parameters_at_depth_1000_fit_a_small_stack() {
        std::thread::Builder::new()
            // cost: one 96 KiB thread for this test.
            .stack_size(96 << 10)
            .spawn(|| {
                let pool = InternPool::new();
                let types = pool.types();
                let owner = DefId::from_raw(1);
                let param = crate::ParamRef { owner, index: 0 };
                let p = pool.intern_ty(&TyData::Param(param));
                let opaque = pool.intern_ty(&TyData::Opaque {
                    owner,
                    site: 0,
                    args: TyList::EMPTY,
                    bound: Ty::I32,
                    borrows: false,
                });
                for (mut t, expected) in [
                    (p, Some(param)),
                    (
                        opaque,
                        Some(crate::ParamRef {
                            owner,
                            index: u16::MAX,
                        }),
                    ),
                    (Ty::I32, None),
                ] {
                    for _ in 0..1_000 {
                        t = pool.intern_ty(&TyData::Assoc {
                            assoc: DefId::from_raw(2),
                            trait_: owner,
                            self_ty: t,
                            args: pool.list(&[p]),
                        });
                    }
                    assert_eq!(super::clause_param(types, t), expected);
                }
            })
            .expect("thread")
            .join()
            .expect("no stack overflow");
    }

    /// Unit 0 holding a test's impl rows, and owning every test id: the
    /// impls a module of that unit solves with, read by owner lookup.
    struct TestUnit {
        paths: hd_intern::PathTable,
        owners: super::OwnerMap,
        extra: super::UniverseImpls,
        impls: super::UnitImpls,
    }

    fn no_arity(_: DefId) -> usize {
        0
    }

    impl TestUnit {
        fn new(p: Types<'_>, t: Option<&ImplTable>) -> Self {
            // The test ids name top-level items, whose module is the root.
            let paths = hd_intern::PathTable::new();
            for i in 0..128 {
                paths.intern(
                    hd_base::PathId::NONE,
                    hd_intern::PathKind::Item,
                    &format!("t{i}"),
                );
            }
            let mut owners = super::OwnerMap::default();
            owners.insert(hd_base::PathId::NONE, UnitId::from_raw(0));
            let table = t.cloned().unwrap_or_default();
            let impls = super::UnitImpls::new(UnitId::from_raw(0), table, p, &paths, &owners);
            TestUnit {
                paths,
                owners,
                extra: super::UniverseImpls::default(),
                impls,
            }
        }

        fn view<'a>(&'a self, units: &'a dyn crate::lookup::UnitContext) -> super::ImplView<'a> {
            super::ImplView {
                paths: &self.paths,
                owners: &self.owners,
                own: None,
                units,
                universe: ImplUniverses::default().intern(&[]).0,
                extra: &self.extra,
                arity: &no_arity,
                hidden: crate::lookup::Unseen::default(),
                plans: None,
            }
        }
    }

    /// The declarations a test's rows read: the sealed traits (none by
    /// default), declaration kinds (data by default) and supertraits.
    #[derive(Default)]
    struct TestDecls {
        parts: hd_base::HashMap<DefId, Vec<Ty>>,
        reads: std::cell::Cell<usize>,
        sealed: super::SealedTraits,
        kinds: Vec<(DefId, super::TypeDecl)>,
        supers: Vec<(DefId, Vec<Ty>)>,
    }

    impl super::Declarations for TestDecls {
        fn sealed(&self) -> &super::SealedTraits {
            &self.sealed
        }
        fn type_decl(&self, def: DefId) -> super::TypeDecl {
            self.kinds
                .iter()
                .find(|(d, _)| *d == def)
                .map_or(super::TypeDecl::Builtin, |(_, k)| *k)
        }
        fn supertraits(&self, trait_: DefId) -> &[Ty] {
            self.supers
                .iter()
                .find(|(d, _)| *d == trait_)
                .map_or(&[], |(_, s)| s.as_slice())
        }
        fn has_unavailable_member(&self, _: DefId) -> bool {
            false
        }
        fn is_local(&self, _: DefId) -> bool {
            false
        }
        fn copy_decl(&self, def: DefId) -> super::CopyDecl {
            self.reads.set(self.reads.get() + 1);
            self.parts.get(&def).map_or(super::CopyDecl::Copies, |v| {
                super::CopyDecl::NotCopy(v.clone())
            })
        }
        fn trait_requires_copy(&self, _: DefId) -> bool {
            false
        }
    }

    #[test]
    fn universes_dedup_sorted_lists() {
        let u = ImplUniverses::default();
        let f = UnitId::from_raw;
        let x = super::UnitImpls::default();
        let a = u.intern(&[(f(2), &x), (f(1), &x)]).0;
        assert_eq!(a, u.intern(&[(f(1), &x), (f(2), &x), (f(2), &x)]).0);
        assert_ne!(a, u.intern(&[(f(1), &x)]).0);
        assert_eq!(u.len(), 2);
    }

    #[test]
    fn solver_matching_at_depth_1000_fits_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(96 << 10)
            // cost: one 96 KiB thread for this generated depth test.
            .spawn(|| {
                let gp = InternPool::new();
                let lp = LocalPool::new();
                let p = Types::with_local(&gp, &lp);
                let owner = DefId::from_raw(1);
                let param = p.intern_ty(&TyData::Param(crate::ParamRef { owner, index: 0 }));
                let var = InferTable::default().fresh(p, VarKind::General);
                let tuple = |x, n| p.product(p.list(&vec![x; n]), None);
                for depth in [100, 1000] {
                    for (leaf, goal, answer) in [
                        (param, Ty::BOOL, M::Yes),
                        (Ty::I32, var, M::Maybe),
                        (Ty::I32, Ty::BOOL, M::No),
                    ] {
                        let (mut a, mut b) = (leaf, goal);
                        for _ in 0..depth {
                            a = tuple(a, 2);
                            b = tuple(b, 2);
                        }
                        let mut binds = Vec::new();
                        let (got, work) =
                            crate::work::count_type_nodes(|| match_ty(p, owner, a, b, &mut binds));
                        assert_eq!(got, answer);
                        assert_eq!(work, 2 * depth + 1);
                        if answer == M::Yes {
                            assert_eq!(binds, [Some(goal)]);
                        }
                    }
                }
                let (mut a, mut b) = (param, Ty::BOOL);
                for _ in 0..20 {
                    a = tuple(a, 2);
                    b = tuple(b, 2);
                }
                for width in [100, 1000] {
                    let mut binds = Vec::new();
                    let (got, work) = crate::work::count_type_nodes(|| {
                        match_ty(p, owner, tuple(a, width), tuple(b, width), &mut binds)
                    });
                    assert_eq!(got, M::Yes);
                    assert_eq!(binds, [Some(Ty::BOOL)]);
                    assert_eq!(work, 43);
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn solver_matching_nested_holders_and_row_keys_fit_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(96 << 10)
            // cost: one 96 KiB thread for this generated depth test.
            .spawn(|| {
                let gp = InternPool::new();
                let p = gp.types();
                let owner = DefId::from_raw(1);
                let param = p.intern_ty(&TyData::Param(crate::ParamRef { owner, index: 0 }));
                let empty = p.row(&RowData::default());
                let key = |t| {
                    p.intern_ty(&TyData::TraitValue {
                        def: DefId::from_raw(3),
                        args: p.list(&[t]),
                        bindings: Vec::new(),
                    })
                };
                let wrap = |t, i| {
                    p.intern_ty(&match i % 7 {
                        0 => TyData::Ref {
                            inner: t,
                            mutable: false,
                            counted: true,
                        },
                        1 => TyData::Adt(AdtId::Declared(DefId::from_raw(2)), p.list(&[t])),
                        2 => TyData::sum(p.list(&[t, Ty::BOOL])),
                        3 => TyData::Adt(
                            AdtId::Product { rest: true },
                            p.list(
                                &p.list_items(p.list(&[Ty::BOOL]))
                                    .iter()
                                    .copied()
                                    .chain([t])
                                    .collect::<Vec<_>>(),
                            ),
                        ),
                        4 => TyData::Fn {
                            params: p.list(&[t]),
                            result: Ty::BOOL,
                            inputs: crate::Inputs::Fixed,
                            row: empty,
                            suspends: false,
                            deps: crate::FnDeps::NONE,
                        },
                        5 => TyData::Row(p.row(&RowData {
                            keys: vec![key(t)],
                            params: Vec::new(),
                        })),
                        _ => return key(t),
                    })
                };
                let (mut a, mut b) = (param, Ty::I32);
                for i in 0..1000 {
                    a = wrap(a, i);
                    b = wrap(b, i);
                }
                let mut binds = Vec::new();
                assert_eq!(match_ty(p, owner, a, b, &mut binds), M::Yes);
                assert_eq!(binds, [Some(Ty::I32)]);
                // Rows match keys by trait, rather than their sorted type IDs.
                let extra = p.bare_trait(DefId::from_raw(4));
                let row = |keys| {
                    p.intern_ty(&TyData::Row(p.row(&RowData {
                        keys,
                        params: Vec::new(),
                    })))
                };
                binds.clear();
                assert_eq!(
                    match_ty(
                        p,
                        owner,
                        row(vec![extra, key(param)]),
                        row(vec![key(Ty::I32), extra]),
                        &mut binds
                    ),
                    M::Yes
                );
                assert_eq!(binds, [Some(Ty::I32)]);
                assert_eq!(
                    match_ty(
                        p,
                        owner,
                        row(vec![key(param)]),
                        row(vec![extra]),
                        &mut Vec::new()
                    ),
                    M::No
                );
                // Duplicate traits have no unique partner.
                assert_eq!(
                    match_ty(
                        p,
                        owner,
                        row(vec![key(param), extra]),
                        row(vec![key(Ty::I32), key(Ty::BOOL)]),
                        &mut Vec::new()
                    ),
                    M::No
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn solver_matching_keeps_binding_and_failure_order() {
        let gp = InternPool::new();
        let lp = LocalPool::new();
        let p = Types::with_local(&gp, &lp);
        let owner = DefId::from_raw(1);
        let param = |index| p.intern_ty(&TyData::Param(crate::ParamRef { owner, index }));
        let tuple = |xs: &[Ty], rest| p.product(p.list(xs), rest);
        let row = |params| {
            p.row(&RowData {
                keys: Vec::new(),
                params,
            })
        };
        let fn_ty = |params: &[Ty], result, inputs, row| {
            p.intern_ty(&TyData::Fn {
                params: p.list(params),
                result,
                inputs,
                row,
                suspends: false,
                deps: crate::FnDeps::NONE,
            })
        };
        let empty = row(Vec::new());
        let row_param = row(vec![RowParamRef { owner, index: 2 }]);
        let mut binds = Vec::new();
        // A failed input list skips its later slot, but a function still
        // visits its result and row, in that order.
        let a = fn_ty(
            &[Ty::I32, param(0)],
            param(1),
            crate::Inputs::Fixed,
            row_param,
        );
        let b = fn_ty(&[Ty::BOOL, Ty::I32], Ty::BOOL, crate::Inputs::Fixed, empty);
        assert_eq!(match_ty(p, owner, a, b, &mut binds), M::No);
        assert_eq!(
            binds,
            [None, Some(Ty::BOOL), Some(p.intern_ty(&TyData::Row(empty)))]
        );
        // Tuple rests are skipped on a failed elements list.
        binds.clear();
        assert_eq!(
            match_ty(
                p,
                owner,
                tuple(&[Ty::I32], Some(param(0))),
                tuple(&[Ty::BOOL], Some(Ty::I32)),
                &mut binds
            ),
            M::No
        );
        assert!(binds.is_empty());
        // Reusing a completed pair cannot turn a conflict into success.
        let shared = tuple(&[param(0)], None);
        for (goals, want) in [
            ([Ty::I32, Ty::BOOL, Ty::I32], M::No),
            ([Ty::I32; 3], M::Yes),
        ] {
            binds.clear();
            let got = goals.map(|x| tuple(&[x], None));
            assert_eq!(
                match_ty(
                    p,
                    owner,
                    tuple(&[shared; 3], None),
                    tuple(&got, None),
                    &mut binds
                ),
                want
            );
            assert_eq!(binds, [Some(Ty::I32)]);
        }
        // An unknown-arity inputs tuple binds the whole input product.
        binds.clear();
        let a = fn_ty(&[param(0)], Ty::I32, crate::Inputs::Tuple, empty);
        let b = fn_ty(&[Ty::I32, Ty::BOOL], Ty::I32, crate::Inputs::Fixed, empty);
        assert_eq!(match_ty(p, owner, a, b, &mut binds), M::Yes);
        assert_eq!(binds, [Some(tuple(&[Ty::I32, Ty::BOOL], None))]);
        // Identical open heads still bind their parameters.
        binds.clear();
        assert_eq!(match_ty(p, owner, shared, shared, &mut binds), M::Yes);
        assert_eq!(binds, [Some(param(0))]);
    }

    #[test]
    fn bind_head_binds_members_and_rests_and_walks_shared_roots_once() {
        let gp = InternPool::new();
        let p = gp.types();
        let owner = DefId::from_raw(1);
        let param = |index| p.intern_ty(&TyData::Param(crate::ParamRef { owner, index }));
        let union = p.intern_ty(&TyData::sum(p.list(&[param(0), param(1)])));
        let goal = p.intern_ty(&TyData::sum(p.list(&[Ty::STRING, Ty::I32])));
        let mut binds = Vec::new();
        bind_head(p, owner, &[union], &[goal], &mut binds);
        assert_eq!(binds, [Some(Ty::STRING), Some(Ty::I32)], "member positions");
        let tuple = |rest| p.product(p.list(&[Ty::I32]), Some(rest));
        binds.clear();
        bind_head(p, owner, &[tuple(param(0))], &[tuple(Ty::BOOL)], &mut binds);
        assert_eq!(binds, [Some(Ty::BOOL)], "a rest with no fixed occurrence");
        // A receiver and a trait argument that share a deep head: the one
        // walk visits each distinct pair once.
        let (mut a, mut b) = (param(0), Ty::I32);
        for _ in 0..1000 {
            a = p.product(p.list(&[a, a]), None);
            b = p.product(p.list(&[b, b]), None);
        }
        binds.clear();
        let ((), work) =
            crate::work::count_type_nodes(|| bind_head(p, owner, &[a, a], &[b, b], &mut binds));
        assert_eq!(binds, [Some(Ty::I32)]);
        assert_eq!(
            work,
            2 * 1000 + 2,
            "the root list, then one depth-1000 walk"
        );
    }

    #[test]
    fn data_row_parameter_matches_a_concrete_row() {
        let gp = InternPool::new();
        let p = gp.types();
        let owner = DefId::from_raw(1);
        let pattern = p.generic_param(owner, 0, true);
        let concrete = p.intern_ty(&TyData::Row(p.row(&RowData {
            keys: vec![Ty::I32],
            params: Vec::new(),
        })));
        let mut binds = Vec::new();
        assert_eq!(match_ty(p, owner, pattern, concrete, &mut binds), M::Yes);
        assert_eq!(binds, vec![Some(concrete)]);
    }

    #[test]
    fn head_index_returns_matching_rows_in_row_order() {
        let tr = DefId::from_raw(5);
        let mut t = ImplTable::default();
        let keys = [
            HeadKey::Prim(Prim::I32),
            HeadKey::Param,
            HeadKey::Tuple(2),
            HeadKey::Prim(Prim::Bool),
            HeadKey::TupleAny,
            HeadKey::Prim(Prim::I32),
        ];
        for k in keys {
            t.trait_.push(tr);
            t.head_key.push(k);
            t.def.push(DefId::from_raw(6));
        }
        t.by_trait.insert(tr.raw(), (0, 6));
        t.index();
        let rows = |k| t.candidates(tr, k).collect::<Vec<_>>();
        assert_eq!(rows(HeadKey::Prim(Prim::I32)), [0, 1, 5]);
        assert_eq!(rows(HeadKey::Tuple(2)), [1, 2, 4]);
        assert_eq!(rows(HeadKey::Param), [1]);
        assert_eq!(rows(HeadKey::Any), [0, 1, 2, 3, 4, 5]);
        assert!(
            t.candidates(DefId::from_raw(9), HeadKey::Any)
                .next()
                .is_none()
        );
    }

    #[test]
    fn canonical_goals_share_keys_across_bodies() {
        let gp = InternPool::new();
        // Two bodies, each with its own local pool.
        let (l1, l2) = (LocalPool::new(), LocalPool::new());
        let (p1, p2) = (Types::with_local(&gp, &l1), Types::with_local(&gp, &l2));
        let list = DefId::from_raw(1);
        let eq = DefId::from_raw(2);
        let mut t1 = InferTable::default();
        let _ = t1.fresh(p1, VarKind::General);
        let v3 = t1.fresh(p1, VarKind::General);
        let mut t2 = InferTable::default();
        let v0 = t2.fresh(p2, VarKind::General);
        let g = |p: Types<'_>, v| TraitRef {
            trait_: eq,
            self_ty: p.intern_ty(&TyData::Adt(AdtId::Declared(list), p.list(&[v]))),
            args: TyList::EMPTY,
        };
        let (a, _) = canonicalize(p1, GoalKind::Implements, g(p1, v3), None)
            .expect("within the placeholders");
        let (b, vars) = canonicalize(p2, GoalKind::Implements, g(p2, v0), None)
            .expect("within the placeholders");
        assert!(!a.self_ty.is_local(), "canonical goals are global");
        assert_eq!(a, b);
        assert_eq!(vars.map.len(), 1);
    }

    // #1912: a body's canonical-fold memo answers a type folded before
    // any variable was numbered with the fold and the variables in order;
    // a goal that holds it as its leftmost part reuses it, and every goal
    // canonicalizes as it does with no memo. #1991: a type with nine
    // variables is kept too.
    #[test]
    fn canonical_fold_memo_reuses_a_leading_part_and_changes_no_goal() {
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let mut table = InferTable::default();
        let (w, show) = (DefId::from_raw(1), DefId::from_raw(2));
        let vars: Vec<Ty> = (0..9).map(|_| table.fresh(p, VarKind::General)).collect();
        let adt = |args: &[Ty]| p.intern_ty(&TyData::Adt(AdtId::Declared(w), p.list(args)));
        let goal = |self_ty: Ty, args: &[Ty]| TraitRef {
            trait_: show,
            self_ty,
            args: p.list(args),
        };
        let inner = adt(&[vars[1], vars[0]]);
        let outer = adt(&[inner, vars[2], vars[1]]);
        let wide = adt(&vars);
        let goals = [
            goal(inner, &[]),
            goal(outer, &[]),
            goal(outer, &[vars[3], inner]),
            goal(wide, &[]),
            goal(adt(&[wide, vars[0]]), &[]),
            goal(Ty::I32, &[inner]),
        ];
        let mut memo = super::CanonMemo::default();
        for g in goals {
            let plain = canonicalize(p, GoalKind::Implements, g, None);
            let shared = canonicalize(p, GoalKind::Implements, g, Some(&mut memo));
            assert_eq!(plain, shared, "{g:?}");
        }
        assert_eq!(memo.get(&inner).map(|(_, vs)| vs.len()), Some(2));
        assert_eq!(memo.get(&outer).map(|(_, vs)| vs.len()), Some(3));
        assert_eq!(memo.get(&wide).map(|(_, vs)| vs.len()), Some(9));
    }

    #[test]
    fn skeleton_solver_finds_one_exact_head_and_memo_publishes_once() {
        let gp = InternPool::new();
        let p = gp.types();
        let tr = DefId::from_raw(5);
        let mut t = ImplTable::default();
        t.trait_.push(tr);
        t.def.push(DefId::from_raw(6));
        t.head_key.push(HeadKey::Prim(Prim::I32));
        t.n_params.push(0);
        t.head_self.push(Ty::I32);
        t.head_args.push(TyList::EMPTY);
        t.plan.push(vec![]);
        t.assoc.push(vec![]);
        t.origin.push(ImplOrigin::Written);
        t.rank.push(0);
        t.by_trait.insert(tr.raw(), (0, 1));
        t.index();
        let unit = TestUnit::new(p, Some(&t));
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let mut body = BodyMemo::default();
        let mut cx = SolveCx {
            pool: p,
            env: &env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls: &TestDecls::default(),
            body_memo: &mut body,
            global: &global,
        };
        let tref = TraitRef {
            trait_: tr,
            self_ty: Ty::I32,
            args: TyList::EMPTY,
        };
        let goal = Goal::Implements {
            tref,
            bindings: vec![],
        };
        let a = TableSolver
            .solve(&mut cx, &goal, &mut Fuel::new(10))
            .expect("holds");
        assert!(matches!(a, super::Answer::Holds { .. }));
        assert!(TableSolver.select(&mut cx, ConcreteTraitRef(tref)).is_ok());
        let (cg, _) =
            canonicalize(p, GoalKind::Implements, tref, None).expect("within the placeholders");
        let key = MemoKey {
            goal: cg,
            env: super::EnvKey::EMPTY,
            universe: None,
        };
        // The solve published its completed, context-free answer.
        let i = global.lookup(&key).expect("published");
        let e = global.entry(i);
        assert_eq!((e.kind, e.height, e.heads), (MemoKind::Holds, 1, 1));
        let again = super::MemoRecord {
            key,
            answer: global.record(i).answer.clone(),
            members: Box::default(),
            children: Box::new([]),
            reads: Box::new([]),
            scoped: false,
        };
        let before = (global.records.len(), global.entries.len());
        assert_eq!(
            global.publish(again, e, view.universe),
            i,
            "first writer wins"
        );
        assert_eq!((global.records.len(), global.entries.len()), before);
    }

    /// Appends one impl row of `trait_` (rows of one trait stay together).
    fn push_row(
        t: &mut ImplTable,
        pool: Types<'_>,
        (trait_, def): (DefId, DefId),
        self_ty: Ty,
        args: TyList,
        (n_params, plan): (u8, Vec<super::PlanStep>),
    ) {
        let n = u32::try_from(t.def.len()).expect("rows");
        t.by_trait
            .entry(trait_.raw())
            .and_modify(|e| e.1 = n + 1)
            .or_insert((n, n + 1));
        t.trait_.push(trait_);
        t.def.push(def);
        t.head_key.push(HeadKey::of(pool, self_ty));
        t.n_params.push(n_params);
        t.head_self.push(self_ty);
        t.head_args.push(args);
        t.plan.push(plan);
        t.assoc.push(vec![]);
        t.origin.push(ImplOrigin::Written);
        t.rank.push(u64::from(n));
    }

    /// §14.2 memo invariance, §3.2's A/B pair: modules `a` and `b` see the
    /// same traits but different closures, and ask one open goal,
    /// `Receiver: Pick[?0]`. Only `a`'s closure holds the argument-owned
    /// `impl Pick[Product] for Receiver`. Each gets its own answer in both
    /// orders and on several threads, and their keys differ by universe.
    #[test]
    fn two_closures_asking_one_open_goal_keep_their_own_answers() {
        use super::{
            Answer, EnvKey, Evidence, ImplRef, ImplView, Impls, OwnerMap, UnitImpls, unit_table,
        };
        use hd_base::PathId;
        use hd_intern::{PathKind, PathTable};

        let gp = InternPool::new();
        let g = gp.types();
        let paths = PathTable::new();
        let pkg = paths.intern(PathId::NONE, PathKind::Package, "pkg");
        let mods = ["base", "prod", "a", "b"].map(|m| paths.intern(pkg, PathKind::Module, m));
        let item =
            |m: PathId, name: &str| DefId::from_raw(paths.intern(m, PathKind::Item, name).raw());
        let (pick, receiver, product) = (
            item(mods[0], "Pick"),
            item(mods[0], "Receiver"),
            item(mods[1], "Product"),
        );
        let f = UnitId::from_raw;
        let mut owners = OwnerMap::default();
        for (i, m) in (0u32..).zip(mods) {
            owners.insert(m, f(i));
        }
        let adt = |def| g.intern_ty(&TyData::Adt(AdtId::Declared(def), TyList::EMPTY));
        let (recv_ty, prod_ty) = (adt(receiver), adt(product));
        let mut t = ImplTable::default();
        let def = DefId::from_raw(paths.intern(mods[1], PathKind::Impl, "Pick").raw());
        push_row(
            &mut t,
            g,
            (pick, def),
            recv_ty,
            g.list(&[prod_ty]),
            (0, vec![]),
        );
        t.index();
        let prod = UnitImpls::new(f(1), t, g, &paths, &owners);
        assert_eq!(prod.arg_impls, [0], "owned only through `Product`");
        assert!(prod.unowned.is_empty());
        let empty = UnitImpls::default();
        let universes = ImplUniverses::default();
        // Probe the reference directory itself, including head kinds that
        // the concrete receiver in the solver queries below does not use.
        let blanket = item(mods[0], "Blanket");
        let tuple_pick = item(mods[0], "TuplePick");
        let blanket_impl = DefId::from_raw(paths.intern(mods[1], PathKind::Impl, "Blanket").raw());
        let tuple_impl = DefId::from_raw(paths.intern(mods[1], PathKind::Impl, "TuplePick").raw());
        let mut probes = prod.table.clone();
        push_row(
            &mut probes,
            g,
            (blanket, blanket_impl),
            param(g, blanket_impl, 0),
            g.list(&[prod_ty]),
            (1, vec![]),
        );
        let tuple = g.product(TyList::EMPTY, Some(param(g, tuple_impl, 0)));
        push_row(
            &mut probes,
            g,
            (tuple_pick, tuple_impl),
            tuple,
            g.list(&[prod_ty]),
            (1, vec![]),
        );
        probes.index();
        let probes = UnitImpls::new(f(1), probes, g, &paths, &owners);
        assert_eq!(probes.arg_impls, [0, 1, 2]);
        let (universe, extra) = universes.intern(&[(f(1), &probes)]);
        let all_slots = [(0, &empty), (1, &probes)];
        let arity = |_: DefId| 1;
        let view = ImplView {
            paths: &paths,
            owners: &owners,
            own: None,
            units: &all_slots,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: crate::lookup::Unseen::default(),
            plans: None,
        };
        let indexed = Impls::Owned(&view);
        for (key, expected) in [
            (HeadKey::Any, true),
            (HeadKey::Param, false),
            (HeadKey::Tuple(2), false),
            (HeadKey::of(g, recv_ty), true),
        ] {
            assert_eq!(
                indexed.has_rows(crate::lookup::TableAt::Directory, pick, key),
                expected
            );
        }
        let mut rows = Vec::new();
        extra
            .directory
            .candidates(blanket, HeadKey::Param, &mut rows);
        assert_eq!(
            rows,
            [ImplRef {
                module: unit_table(f(1)),
                row: 1
            }],
            "the parameter bucket is appended once"
        );
        rows.clear();
        extra
            .directory
            .candidates(tuple_pick, HeadKey::Tuple(2), &mut rows);
        assert_eq!(
            rows,
            [ImplRef {
                module: unit_table(f(1)),
                row: 2
            }],
            "a fixed tuple reaches the variadic tuple head"
        );
        rows.clear();
        extra
            .directory
            .candidates(tuple_pick, HeadKey::Any, &mut rows);
        assert_eq!(
            rows,
            [ImplRef {
                module: unit_table(f(1)),
                row: 2
            }]
        );
        let mut full_reads = crate::lookup::UniverseReads::default();
        let full: Vec<_> = indexed
            .candidates(g, pick, recv_ty, &[prod_ty], false, &mut full_reads)
            .into_iter()
            .map(|(row, _)| row)
            .collect();
        assert_eq!(
            full,
            [ImplRef {
                module: unit_table(f(1)),
                row: 0
            }]
        );
        // The owner map still knows unit 0, but omitting its empty impl
        // table must not discard the row owned through Product in unit 1.
        let sparse_slots = [(1, &probes)];
        let sparse = ImplView {
            units: &sparse_slots,
            ..view
        };
        let mut sparse_reads = crate::lookup::UniverseReads::default();
        let found: Vec<_> = Impls::Owned(&sparse)
            .candidates(g, pick, recv_ty, &[prod_ty], false, &mut sparse_reads)
            .into_iter()
            .map(|(row, _)| row)
            .collect();
        assert_eq!(found, full);
        assert!(!sparse_reads.dir && !sparse_reads.unowned);
        let global = GlobalMemo::default();

        // One context: its closure's units, one open goal.
        let ask = |closure: &[u32]| -> (Answer, MemoKey) {
            let mut units: Vec<(u32, &UnitImpls)> = Vec::new();
            let mut members = Vec::new();
            for &c in closure {
                let fi = if c == 1 { &prod } else { &empty };
                units.push((c, fi));
                if fi.in_universe() {
                    members.push((f(c), fi));
                }
            }
            let (universe, extra) = universes.intern(&members);
            let arity = |_: DefId| 1;
            let view = ImplView {
                paths: &paths,
                owners: &owners,
                own: None,
                units: &units,
                universe,
                extra: &extra,
                arity: &arity,
                hidden: crate::lookup::Unseen::default(),
                plans: None,
            };
            let local = LocalPool::new();
            let p = Types::with_local(&gp, &local);
            let v = InferTable::default().fresh(p, VarKind::General);
            let tref = TraitRef {
                trait_: pick,
                self_ty: recv_ty,
                args: p.list(&[v]),
            };
            let env = ParamEnv::default();
            let mut body = BodyMemo::default();
            let mut cx = SolveCx {
                pool: p,
                env: &env,
                universe,
                impls: Impls::Owned(&view),
                decls: &TestDecls::default(),
                body_memo: &mut body,
                global: &global,
            };
            let goal = Goal::Implements {
                tref,
                bindings: vec![],
            };
            let answer = TableSolver
                .solve(&mut cx, &goal, &mut Fuel::new(100))
                .expect("solves");
            let (cg, _) =
                canonicalize(p, GoalKind::Implements, tref, None).expect("within the placeholders");
            (answer, MemoKey::new(p, cg, EnvKey::EMPTY, universe))
        };
        let a = || match ask(&[0, 1, 2]) {
            (
                Answer::Holds {
                    evidence: Evidence::Impl { row, .. },
                    learned,
                    ..
                },
                key,
            ) => {
                let at = ImplRef {
                    module: unit_table(f(1)),
                    row: 0,
                };
                assert_eq!(row, at);
                assert_eq!(learned.iter().map(|l| l.1).collect::<Vec<_>>(), [prod_ty]);
                key
            }
            other => panic!("`a` sees the impl: {other:?}"),
        };
        let b = || match ask(&[0, 3]) {
            (Answer::Fails(_), key) => key,
            other => panic!("`b` does not: {other:?}"),
        };
        let (ka, kb) = (a(), b());
        assert_eq!((b(), a()), (kb, ka), "the other order");
        assert!(ka.universe.is_some() && kb.universe.is_some());
        assert_ne!(ka, kb, "the universe keeps the two answers apart");
        assert_eq!(ka.goal, kb.goal);
        // Equal arg-impl units share one universe: `a` without its own
        // (empty) unit keys the same.
        assert_eq!(ask(&[0, 1]).1, ka);
        std::thread::scope(|s| {
            for i in 0..8 {
                let (a, b) = (&a, &b);
                s.spawn(move || {
                    let keys = if i % 2 == 0 {
                        (a(), b())
                    } else {
                        let kb = b();
                        (a(), kb)
                    };
                    assert_eq!(keys, (ka, kb));
                });
            }
        });
    }

    /// A goal with known arguments keys without the universe, but its
    /// proof may read unowned rows: here the misplaced `impl Tag for i32`
    /// in `prod`, visible only where the closure holds `prod`. `with` and
    /// `without` each get their own answer in both orders and on several
    /// threads; `with`'s is published under its universe. A goal whose
    /// probes meet no unowned row (`Thing: Tag`, owned by `lib`) keeps
    /// one entry for every universe.
    #[test]
    fn a_known_goal_that_read_unowned_rows_is_scoped_to_its_universe() {
        use super::{Answer, EnvKey, ImplView, Impls, OwnerMap, UnitImpls};
        use hd_base::PathId;
        use hd_intern::{PathKind, PathTable};

        let gp = InternPool::new();
        let g = gp.types();
        let paths = PathTable::new();
        let pkg = paths.intern(PathId::NONE, PathKind::Package, "pkg");
        let mods =
            ["lib", "prod", "with", "without"].map(|m| paths.intern(pkg, PathKind::Module, m));
        let item =
            |m: PathId, name: &str| DefId::from_raw(paths.intern(m, PathKind::Item, name).raw());
        let (tag, thing) = (item(mods[0], "Tag"), item(mods[0], "Thing"));
        let f = UnitId::from_raw;
        let mut owners = OwnerMap::default();
        for (i, m) in (0u32..).zip(mods) {
            owners.insert(m, f(i));
        }
        let thing_ty = g.intern_ty(&TyData::Adt(AdtId::Declared(thing), TyList::EMPTY));
        let row = |m: PathId, self_ty: Ty| {
            let mut t = ImplTable::default();
            let def = DefId::from_raw(paths.intern(m, PathKind::Impl, "Tag").raw());
            push_row(&mut t, g, (tag, def), self_ty, TyList::EMPTY, (0, vec![]));
            t.index();
            t
        };
        let lib = UnitImpls::new(f(0), row(mods[0], thing_ty), g, &paths, &owners);
        assert!(!lib.in_universe(), "`lib` owns `impl Tag for Thing`");
        let prod = UnitImpls::new(f(1), row(mods[1], Ty::I32), g, &paths, &owners);
        assert_eq!(prod.unowned, [0], "`prod` owns neither `Tag` nor `i32`");
        let empty = UnitImpls::default();
        let universes = ImplUniverses::default();
        // Unowned rows are visible through the same indexed query APIs
        // as owned tables, without requiring a full solve to enumerate them.
        let (universe, extra) = universes.intern(&[(f(1), &prod)]);
        let slots = [(0, &lib), (1, &prod)];
        let view = ImplView {
            paths: &paths,
            owners: &owners,
            own: None,
            units: &slots,
            universe,
            extra: &extra,
            arity: &no_arity,
            hidden: crate::lookup::Unseen::default(),
            plans: None,
        };
        let indexed = Impls::Owned(&view);
        let integer = HeadKey::Prim(Prim::I32);
        assert!(indexed.has_rows(crate::lookup::TableAt::Unowned, tag, integer));
        assert!(!indexed.has_rows(
            crate::lookup::TableAt::Unowned,
            tag,
            HeadKey::Prim(Prim::Bool)
        ));
        let mut traits = Vec::new();
        indexed.traits_at(
            crate::lookup::TableAt::Unowned,
            [Some(integer.code()), None, None],
            &mut traits,
        );
        assert_eq!(traits, [tag]);
        let global = GlobalMemo::default();

        let ask = |closure: &[u32], self_ty: Ty| -> (Answer, MemoKey, super::ImplUniverseId) {
            let mut units: Vec<(u32, &UnitImpls)> = Vec::new();
            let mut members = Vec::new();
            for &c in closure {
                let fi = match c {
                    0 => &lib,
                    1 => &prod,
                    _ => &empty,
                };
                units.push((c, fi));
                if fi.in_universe() {
                    members.push((f(c), fi));
                }
            }
            let (universe, extra) = universes.intern(&members);
            let arity = |_: DefId| 0;
            let view = ImplView {
                paths: &paths,
                owners: &owners,
                own: None,
                units: &units,
                universe,
                extra: &extra,
                arity: &arity,
                hidden: crate::lookup::Unseen::default(),
                plans: None,
            };
            let local = LocalPool::new();
            let p = Types::with_local(&gp, &local);
            let tref = TraitRef {
                trait_: tag,
                self_ty,
                args: TyList::EMPTY,
            };
            let env = ParamEnv::default();
            let mut body = BodyMemo::default();
            let mut cx = SolveCx {
                pool: p,
                env: &env,
                universe,
                impls: Impls::Owned(&view),
                decls: &TestDecls::default(),
                body_memo: &mut body,
                global: &global,
            };
            let goal = Goal::Implements {
                tref,
                bindings: vec![],
            };
            let answer = TableSolver
                .solve(&mut cx, &goal, &mut Fuel::new(100))
                .expect("solves");
            let (cg, _) =
                canonicalize(p, GoalKind::Implements, tref, None).expect("within the placeholders");
            (
                answer,
                MemoKey::new(p, cg, EnvKey::EMPTY, universe),
                universe,
            )
        };
        let with = || match ask(&[0, 1, 2], Ty::I32) {
            (Answer::Holds { .. }, key, u) => (key, u),
            other => panic!("`with` sees the misplaced impl: {other:?}"),
        };
        let without = || match ask(&[0, 3], Ty::I32) {
            (Answer::Fails(_), key, u) => (key, u),
            other => panic!("`without` does not: {other:?}"),
        };
        let (kw, ko) = (without(), with());
        assert_eq!((with(), without()), (ko, kw), "the other order");
        let (key, uw, uo) = (kw.0, kw.1, ko.1);
        assert_eq!(
            (key, key.universe),
            (ko.0, None),
            "the asked key has no universe"
        );
        assert_ne!(uw, uo);
        // `without` read no unowned row: its answer is every such
        // universe's, under the asked key. `with` read one: its answer is
        // scoped to its universe.
        let scoped = |u| MemoKey {
            universe: Some(u),
            ..key
        };
        let i = global.lookup(&key).expect("the unscoped entry");
        assert!(!global.record(i).scoped);
        assert_eq!(global.entry(i).kind, MemoKind::Fails);
        assert!(global.lookup(&scoped(uw)).is_none());
        let i = global.lookup(&scoped(uo)).expect("the scoped entry");
        assert!(global.record(i).scoped);
        assert_eq!(global.entry(i).kind, MemoKind::Holds);
        std::thread::scope(|s| {
            for i in 0..8 {
                let (with, without) = (&with, &without);
                s.spawn(move || {
                    if i % 2 == 0 {
                        assert_eq!((with(), without()), (ko, kw));
                    } else {
                        let o = without();
                        assert_eq!((with(), o), (ko, kw));
                    }
                });
            }
        });
        // Sharing is kept for a goal that read no unowned row.
        let (a, ka, _) = ask(&[0, 3], thing_ty);
        let (b, kb, _) = ask(&[0, 1, 2], thing_ty);
        assert!(matches!(
            (&a, &b),
            (Answer::Holds { .. }, Answer::Holds { .. })
        ));
        assert_eq!((ka, ka.universe), (kb, None));
        let i = global.lookup(&ka).expect("one unscoped entry");
        assert!(!global.record(i).scoped);
    }

    /// §3.2's debug check: a goal whose arguments are all known keys
    /// without a universe, so a frame of it that reads the directory (here
    /// through a `Bind` step whose projection leaves the trait's argument
    /// implicit) is an internal error, not a silently shared answer.
    #[test]
    fn a_directory_read_under_a_key_without_a_universe_is_an_internal_error() {
        use super::{ImplView, Impls, MemoKey, OwnerMap, PlanStep, UnitImpls, UniverseImpls};
        use crate::pool::ParamRef;
        use hd_base::PathId;
        use hd_intern::{PathKind, PathTable};

        let gp = InternPool::new();
        let g = gp.types();
        let paths = PathTable::new();
        let pkg = paths.intern(PathId::NONE, PathKind::Package, "pkg");
        let base = paths.intern(pkg, PathKind::Module, "base");
        let item = |name: &str| DefId::from_raw(paths.intern(base, PathKind::Item, name).raw());
        let (pick, sup, item_ty, receiver, product, wrap, imp) = (
            item("Pick"),
            item("Sup"),
            item("Sup.Item"),
            item("Receiver"),
            item("Product"),
            item("Wrap"),
            item("impl"),
        );
        let mut owners = OwnerMap::default();
        owners.insert(base, UnitId::from_raw(0));
        let adt = |def, args: &[Ty]| g.intern_ty(&TyData::Adt(AdtId::Declared(def), g.list(args)));
        let param = g.intern_ty(&TyData::Param(ParamRef {
            owner: imp,
            index: 0,
        }));
        // `impl[I, Q] Pick[Product] for Wrap[I]` where `I < Sup[Item = Q]`,
        // the bound leaving `Sup`'s argument implicit.
        let mut t = ImplTable::default();
        let bind = PlanStep::Bind {
            param: 0,
            trait_: sup,
            args: TyList::EMPTY,
            assoc: item_ty,
            target: 1,
        };
        push_row(
            &mut t,
            g,
            (pick, imp),
            adt(wrap, &[param]),
            g.list(&[adt(product, &[])]),
            (2, vec![bind]),
        );
        t.index();
        let fi = UnitImpls::new(UnitId::from_raw(0), t, g, &paths, &owners);
        let units = [(0, &fi)];
        let extra = UniverseImpls::default();
        let arity = |d: DefId| usize::from(d == sup || d == pick);
        let (universe, _) = ImplUniverses::default().intern(&[]);
        let view = ImplView {
            paths: &paths,
            owners: &owners,
            own: None,
            units: &units,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: crate::lookup::Unseen::default(),
            plans: None,
        };
        let tref = TraitRef {
            trait_: pick,
            self_ty: adt(wrap, &[adt(receiver, &[])]),
            args: g.list(&[adt(product, &[])]),
        };
        assert_eq!(
            MemoKey::universe_for(g, GoalKind::Implements, tref.args, universe),
            None,
            "known arguments key without a universe"
        );
        assert_eq!(
            MemoKey::universe_for(g, GoalKind::Instantiations, TyList::EMPTY, universe),
            Some(universe)
        );
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let mut body = BodyMemo::default();
        let mut cx = SolveCx {
            pool: g,
            env: &env,
            universe,
            impls: Impls::Owned(&view),
            decls: &TestDecls::default(),
            body_memo: &mut body,
            global: &global,
        };
        let goal = Goal::Implements {
            tref,
            bindings: vec![],
        };
        let err = TableSolver
            .solve(&mut cx, &goal, &mut Fuel::new(100))
            .expect_err("internal error");
        assert!(err.bug, "{}", err.what);
    }

    /// Solves `tref` over the asking module's own table, with no
    /// environment.
    fn solve_in(p: Types<'_>, t: &ImplTable, tref: TraitRef) -> super::Answer {
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let mut body = BodyMemo::default();
        let unit = TestUnit::new(p, Some(t));
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let mut cx = SolveCx {
            pool: p,
            env: &env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls: &TestDecls::default(),
            body_memo: &mut body,
            global: &global,
        };
        let goal = Goal::Implements {
            tref,
            bindings: vec![],
        };
        TableSolver
            .solve(&mut cx, &goal, &mut Fuel::new(100))
            .expect("solves")
    }

    fn adt(p: Types<'_>, def: DefId, args: &[Ty]) -> Ty {
        p.intern_ty(&TyData::Adt(AdtId::Declared(def), p.list(args)))
    }

    fn param(p: Types<'_>, owner: DefId, index: u16) -> Ty {
        p.intern_ty(&TyData::Param(crate::pool::ParamRef { owner, index }))
    }

    /// `param < trait_` as plan step 0.
    fn bound(param: u8, trait_: DefId) -> Vec<super::PlanStep> {
        vec![super::PlanStep::Bound {
            param,
            trait_,
            args: TyList::EMPTY,
        }]
    }

    fn row_of(a: &super::Answer) -> Option<u32> {
        match a {
            super::Answer::Holds {
                evidence: super::Evidence::Impl { row, .. },
                ..
            } => Some(row.row),
            _ => None,
        }
    }

    /// Rule TS-2 (a): the one matching head is committed to; its failing
    /// bound fails the goal, and the failure names the bound's goal as the
    /// leaf and the committed impl and step as the chain (§10.1).
    #[test]
    fn a_failing_bound_of_the_committed_head_fails_the_goal_with_its_chain() {
        use super::{Answer, ChainStep, FailReason, ImplRef};
        let gp = InternPool::new();
        let p = gp.types();
        let [show, missing, boxed, imp] = [5, 6, 7, 8].map(DefId::from_raw);
        // impl[T < Missing] Show for Box[T]
        let mut t = ImplTable::default();
        let target = adt(p, boxed, &[param(p, imp, 0)]);
        push_row(
            &mut t,
            p,
            (show, imp),
            target,
            TyList::EMPTY,
            (1, bound(0, missing)),
        );
        t.index();
        let tref = TraitRef {
            trait_: show,
            self_ty: adt(p, boxed, &[Ty::I32]),
            args: TyList::EMPTY,
        };
        let Answer::Fails(info) = solve_in(p, &t, tref) else {
            panic!("the bound fails the goal");
        };
        let leaf = TraitRef {
            trait_: missing,
            self_ty: Ty::I32,
            args: TyList::EMPTY,
        };
        assert_eq!(
            info.leaf,
            canonicalize(p, GoalKind::Implements, leaf, None)
                .expect("within the placeholders")
                .0
        );
        assert_eq!(info.reason, FailReason::NoImpl);
        let at = ImplRef {
            module: ModuleId::from_raw(0),
            row: 0,
        };
        assert_eq!(
            info.chain,
            [ChainStep {
                impl_row: at,
                step: 0,
                origin: ImplOrigin::Written
            }]
        );
    }

    /// Rule TS-2 (b): two heads that an open goal could still pick
    /// between stall it on its variables; neither is tried. One head
    /// alone commits.
    #[test]
    fn several_possible_heads_stall_an_open_goal() {
        use super::Answer;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [pick, money, boxed, d1, d2] = [5, 6, 7, 8, 9].map(DefId::from_raw);
        let mut infer = InferTable::default();
        let v = infer.fresh(p, VarKind::General);
        let TyData::Infer(var) = p.get(v) else {
            panic!("a variable");
        };
        let money_ty = adt(p, money, &[]);
        // impl Pick[i32] for Money; impl Pick[string] for Money
        let mut t = ImplTable::default();
        push_row(
            &mut t,
            p,
            (pick, d1),
            money_ty,
            p.list(&[Ty::I32]),
            (0, vec![]),
        );
        push_row(
            &mut t,
            p,
            (pick, d2),
            money_ty,
            p.list(&[Ty::STRING]),
            (0, vec![]),
        );
        t.index();
        let open = TraitRef {
            trait_: pick,
            self_ty: money_ty,
            args: p.list(&[v]),
        };
        assert_eq!(
            solve_in(p, &t, open),
            Answer::Stalled {
                on: vec![var],
                learned: vec![]
            }
        );
        // impl Pick for Box[i32]; impl Pick for Box[string]: two `Maybe`s.
        let mut t2 = ImplTable::default();
        let (b_i32, b_str) = (adt(p, boxed, &[Ty::I32]), adt(p, boxed, &[Ty::STRING]));
        push_row(&mut t2, p, (pick, d1), b_i32, TyList::EMPTY, (0, vec![]));
        push_row(&mut t2, p, (pick, d2), b_str, TyList::EMPTY, (0, vec![]));
        t2.index();
        let open_self = TraitRef {
            trait_: pick,
            self_ty: adt(p, boxed, &[v]),
            args: TyList::EMPTY,
        };
        assert_eq!(
            solve_in(p, &t2, open_self),
            Answer::Stalled {
                on: vec![var],
                learned: vec![]
            }
        );
        // With one head, the open argument commits to it.
        let mut one = ImplTable::default();
        push_row(
            &mut one,
            p,
            (pick, d1),
            money_ty,
            p.list(&[Ty::I32]),
            (0, vec![]),
        );
        one.index();
        assert_eq!(row_of(&solve_in(p, &one, open)), Some(0));
    }

    /// Rule TS-2 (c): a head that matches by binding its parameters to
    /// the goal's variables, beside a head the variables could still
    /// become, stalls too. Once the goal is known, only one head matches.
    #[test]
    fn a_yes_head_beside_a_maybe_head_stalls_until_the_goal_is_known() {
        use super::Answer;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [conv, boxed, d1, d2] = [5, 6, 7, 8].map(DefId::from_raw);
        let mut infer = InferTable::default();
        let (v0, v1) = (
            infer.fresh(p, VarKind::General),
            infer.fresh(p, VarKind::General),
        );
        let var = |t: Ty| match p.get(t) {
            TyData::Infer(x) => x,
            _ => panic!("a variable"),
        };
        // impl[T] Convert[T] for Box[T]; impl Convert[i32] for Box[string]
        let mut t = ImplTable::default();
        let tp = param(p, d1, 0);
        push_row(
            &mut t,
            p,
            (conv, d1),
            adt(p, boxed, &[tp]),
            p.list(&[tp]),
            (1, vec![]),
        );
        let b_str = adt(p, boxed, &[Ty::STRING]);
        push_row(
            &mut t,
            p,
            (conv, d2),
            b_str,
            p.list(&[Ty::I32]),
            (0, vec![]),
        );
        t.index();
        let goal = |self_ty, arg| TraitRef {
            trait_: conv,
            self_ty,
            args: p.list(&[arg]),
        };
        assert_eq!(
            solve_in(p, &t, goal(adt(p, boxed, &[v1]), v0)),
            Answer::Stalled {
                on: vec![var(v1), var(v0)],
                learned: vec![]
            }
        );
        assert_eq!(
            solve_in(p, &t, goal(b_str, v0)),
            Answer::Stalled {
                on: vec![var(v0)],
                learned: vec![]
            }
        );
        assert_eq!(row_of(&solve_in(p, &t, goal(b_str, Ty::I32))), Some(1));
        assert_eq!(row_of(&solve_in(p, &t, goal(b_str, Ty::STRING))), Some(0));
    }

    /// Rule TS-2 (d), §5.4: two heads match a known goal only beside an
    /// overlap error. The first in content order is committed to, even
    /// when its bound fails, on every ask and every thread.
    #[test]
    fn overlapping_heads_commit_to_the_first_in_content_order() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let [show, missing, boxed, generic, plain] = [5, 6, 7, 8, 9].map(DefId::from_raw);
        let b_i32 = adt(p, boxed, &[Ty::I32]);
        let generic_row = |t: &mut ImplTable| {
            let target = adt(p, boxed, &[param(p, generic, 0)]);
            push_row(
                t,
                p,
                (show, generic),
                target,
                TyList::EMPTY,
                (1, bound(0, missing)),
            );
        };
        let plain_row =
            |t: &mut ImplTable| push_row(t, p, (show, plain), b_i32, TyList::EMPTY, (0, vec![]));
        // impl[T < Missing] Show for Box[T], then impl Show for Box[i32]
        let mut first_generic = ImplTable::default();
        generic_row(&mut first_generic);
        plain_row(&mut first_generic);
        first_generic.index();
        // The same two in the other content order.
        let mut first_plain = ImplTable::default();
        plain_row(&mut first_plain);
        generic_row(&mut first_plain);
        first_plain.index();
        let tref = TraitRef {
            trait_: show,
            self_ty: b_i32,
            args: TyList::EMPTY,
        };
        let a = solve_in(p, &first_generic, tref);
        let Answer::Fails(info) = &a else {
            panic!("no backtracking to the second head: {a:?}");
        };
        assert_eq!(info.chain[0].impl_row.row, 0);
        let b = solve_in(p, &first_plain, tref);
        assert_eq!(row_of(&b), Some(0));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let p = gp.types();
                    assert_eq!(solve_in(p, &first_generic, tref), a);
                    assert_eq!(solve_in(p, &first_plain, tref), b);
                });
            }
        });
    }

    /// §3.9, `trait.target.numeric-family.each`: a numeric-family head
    /// stands for the types its bound lists, so it matches only those and
    /// never takes a goal from another head.
    #[test]
    fn a_numeric_family_head_matches_only_its_members() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let [eq, num, family, for_char, for_i32] = [5, 6, 7, 8, 9].map(DefId::from_raw);
        let char_ty = Ty::prim(Prim::Char);
        let mut t = ImplTable::default();
        // impl[N < Num] Eq for N; impl Eq for char; impl Num for i32
        let n = param(p, family, 0);
        push_row(
            &mut t,
            p,
            (eq, family),
            n,
            TyList::EMPTY,
            (1, bound(0, num)),
        );
        push_row(
            &mut t,
            p,
            (eq, for_char),
            char_ty,
            TyList::EMPTY,
            (0, vec![]),
        );
        push_row(
            &mut t,
            p,
            (num, for_i32),
            Ty::I32,
            TyList::EMPTY,
            (0, vec![]),
        );
        t.index();
        let goal = |self_ty| TraitRef {
            trait_: eq,
            self_ty,
            args: TyList::EMPTY,
        };
        assert_eq!(row_of(&solve_in(p, &t, goal(char_ty))), Some(1));
        assert_eq!(row_of(&solve_in(p, &t, goal(Ty::I32))), Some(0));
        let Answer::Fails(info) = solve_in(p, &t, goal(Ty::BOOL)) else {
            panic!("bool is no member");
        };
        assert!(info.chain.is_empty(), "no head matched: {info:?}");
    }

    fn ask(p: Types<'_>, t: &ImplTable, goal: &Goal) -> super::Answer {
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let mut body = BodyMemo::default();
        let unit = TestUnit::new(p, Some(t));
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let mut cx = SolveCx {
            pool: p,
            env: &env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls: &TestDecls::default(),
            body_memo: &mut body,
            global: &global,
        };
        TableSolver
            .solve(&mut cx, goal, &mut Fuel::new(100))
            .expect("solves")
    }

    /// `Pick` over `Family` and `Box`, and `Show` over `Family`:
    /// row 0 `impl Pick[i32] for Family`, row 1 `impl[U < Show] Pick[U]
    /// for Family`, row 2 `impl[T < Missing] Pick[T] for Box[T]`, row 3
    /// `impl Show for Family`.
    fn pick_table(p: Types<'_>) -> (ImplTable, [DefId; 7]) {
        let ids = [10, 11, 12, 13, 14, 15, 16].map(DefId::from_raw);
        let [pick, show, missing, family, boxed, imp1, imp2] = ids;
        let fam = adt(p, family, &[]);
        let mut t = ImplTable::default();
        push_row(
            &mut t,
            p,
            (pick, DefId::from_raw(17)),
            fam,
            p.list(&[Ty::I32]),
            (0, vec![]),
        );
        push_row(
            &mut t,
            p,
            (pick, imp1),
            fam,
            p.list(&[param(p, imp1, 0)]),
            (1, bound(0, show)),
        );
        push_row(
            &mut t,
            p,
            (pick, imp2),
            adt(p, boxed, &[param(p, imp2, 0)]),
            p.list(&[param(p, imp2, 0)]),
            (1, bound(0, missing)),
        );
        push_row(
            &mut t,
            p,
            (show, DefId::from_raw(18)),
            fam,
            TyList::EMPTY,
            (0, vec![]),
        );
        t.index();
        (t, ids)
    }

    /// §6.5: the candidates are schemes in content order. A parameter the
    /// target does not fix stays fresh and its bound is a residual step;
    /// a step over fixed parameters runs, and one that fails drops its
    /// candidate; one that stalls on the target's variable is residual.
    #[test]
    fn instantiations_are_schemes_with_residual_bounds_in_content_order() {
        use super::{Answer, Candidate};
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let (t, [pick, _, _, family, boxed, imp1, _]) = pick_table(p);
        let inst = |self_ty| Goal::Instantiations {
            self_ty,
            trait_: pick,
        };
        let Answer::Candidates(c) = ask(p, &t, &inst(adt(p, family, &[]))) else {
            panic!("Family has two instantiations");
        };
        let u = param(p, imp1, 0);
        assert_eq!(
            c.iter()
                .map(|c: &Candidate| (c.row.row, c.n_fresh, c.args, c.residual.clone()))
                .collect::<Vec<_>>(),
            [
                (0, 0, p.list(&[Ty::I32]), vec![]),
                (1, 1, p.list(&[u]), vec![0]),
            ]
        );
        assert_eq!(c[1].impl_args, p.list(&[u]), "U is fresh");
        // `Box[Family]`: T is fixed, `Family: Missing` fails.
        let plain = adt(p, boxed, &[adt(p, family, &[])]);
        assert!(matches!(ask(p, &t, &inst(plain)), Answer::Fails(_)));
        // `Box[?0]`: T is `?0`, and `?0: Missing` waits.
        let mut infer = InferTable::default();
        let v = infer.fresh(p, VarKind::General);
        let Answer::Candidates(c) = ask(p, &t, &inst(adt(p, boxed, &[v]))) else {
            panic!("one candidate with a residual");
        };
        assert_eq!((c.len(), c[0].residual.clone()), (1, vec![0]));
        assert_eq!(c[0].args, p.list(&[v]));
        // A variable self type stalls.
        assert!(matches!(ask(p, &t, &inst(v)), Answer::Stalled { .. }));
    }

    /// §6.5 `Methods`, trait part: each trait's candidates in the given
    /// order; a trait the receiver does not implement adds none.
    #[test]
    fn methods_lists_the_candidates_of_each_trait() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let (t, [pick, show, missing, family, ..]) = pick_table(p);
        let goal = Goal::Methods {
            receiver: adt(p, family, &[]),
            name: hd_base::Symbol::from_raw(0),
            traits: vec![show, missing, pick],
        };
        let Answer::Candidates(c) = ask(p, &t, &goal) else {
            panic!("candidates");
        };
        assert_eq!(c.iter().map(|c| c.row.row).collect::<Vec<_>>(), [3, 0, 1]);
    }

    /// One body of a memo test over the module's own table: its pool, memo
    /// and fuel, and the run's shared global memo.
    fn solve_body(
        p: Types<'_>,
        t: &ImplTable,
        env: &ParamEnv,
        (global, body, fuel): (&GlobalMemo, &mut BodyMemo, &mut Fuel),
        goal: &Goal,
    ) -> super::Answer {
        let unit = TestUnit::new(p, Some(t));
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let mut cx = SolveCx {
            pool: p,
            env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls: &TestDecls::default(),
            body_memo: body,
            global,
        };
        TableSolver.solve(&mut cx, goal, fuel).expect("solves")
    }

    fn implements(tref: TraitRef) -> Goal {
        Goal::Implements {
            tref,
            bindings: vec![],
        }
    }

    /// Row 0 `impl Show for i32`, row 1 `impl[T < Show] Show for Box[T]`,
    /// row 2 `impl Pick[i32] for Money`.
    fn show_table(p: Types<'_>) -> (ImplTable, [DefId; 4]) {
        let ids = [20, 21, 22, 23].map(DefId::from_raw);
        let [show, pick, boxed, money] = ids;
        let mut t = ImplTable::default();
        let no_plan = (0, vec![]);
        push_row(
            &mut t,
            p,
            (show, DefId::from_raw(30)),
            Ty::I32,
            TyList::EMPTY,
            no_plan,
        );
        let imp = DefId::from_raw(31);
        let target = adt(p, boxed, &[param(p, imp, 0)]);
        push_row(
            &mut t,
            p,
            (show, imp),
            target,
            TyList::EMPTY,
            (1, bound(0, show)),
        );
        let m = adt(p, money, &[]);
        let row = (pick, DefId::from_raw(32));
        push_row(&mut t, p, row, m, p.list(&[Ty::I32]), (0, vec![]));
        t.index();
        (t, ids)
    }

    /// `trait.assoc.projection.depth` in codegen's normalizer: `impl Walk
    /// for i32: type Out = string` and `impl[T < Walk] Walk for Box[T]:
    /// type Out = T::Out`, so `Box^n[i32]::Out` follows `n + 1` bindings.
    /// `PROJECTION_DEPTH` of them normalize; one more is the error, at the
    /// chain's head, and so is a binding that needs itself again.
    #[test]
    fn concrete_normalization_follows_the_depth_limit_and_reports_past_it() {
        use super::normalize_concrete;
        use hd_base::limits::PROJECTION_DEPTH;
        let gp = InternPool::new();
        let p = gp.types();
        let (walk, out, boxed, looped) = (
            DefId::from_raw(20),
            DefId::from_raw(50),
            DefId::from_raw(22),
            DefId::from_raw(23),
        );
        let mut t = ImplTable::default();
        push_row(
            &mut t,
            p,
            (walk, DefId::from_raw(30)),
            Ty::I32,
            TyList::EMPTY,
            (0, vec![]),
        );
        t.assoc[0].push((out, Ty::STRING));
        let imp = DefId::from_raw(31);
        let tp = param(p, imp, 0);
        let proj = |self_ty| {
            p.intern_ty(&TyData::Assoc {
                assoc: out,
                trait_: walk,
                self_ty,
                args: TyList::EMPTY,
            })
        };
        push_row(
            &mut t,
            p,
            (walk, imp),
            adt(p, boxed, &[tp]),
            TyList::EMPTY,
            (1, bound(0, walk)),
        );
        t.assoc[1].push((out, proj(tp)));
        // `impl Walk for Loop: type Out = Loop::Out`.
        let lp = adt(p, looped, &[]);
        push_row(
            &mut t,
            p,
            (walk, DefId::from_raw(32)),
            lp,
            TyList::EMPTY,
            (0, vec![]),
        );
        t.assoc[2].push((out, proj(lp)));
        t.index();
        let unit = TestUnit::new(p, Some(&t));
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let impls = super::Impls::Owned(&view);
        let at_limit = proj(boxes(p, boxed, PROJECTION_DEPTH as usize - 1));
        assert_eq!(normalize_concrete(p, impls, at_limit), Ok(Ty::STRING));
        let list = adt(p, DefId::from_raw(24), &[at_limit]);
        assert_eq!(
            normalize_concrete(p, impls, list),
            Ok(adt(p, DefId::from_raw(24), &[Ty::STRING]))
        );
        // The error names the projection the chain starts at.
        let past = proj(boxes(p, boxed, PROJECTION_DEPTH as usize));
        let named = |head| Err(super::ProjectionTooDeep { head });
        assert_eq!(normalize_concrete(p, impls, past), named(past));
        let past_inside = adt(p, DefId::from_raw(24), &[past]);
        assert_eq!(normalize_concrete(p, impls, past_inside), named(past));
        // The first child past the limit is the error; a later one is not
        // walked.
        let two_past = adt(p, DefId::from_raw(25), &[past, proj(lp)]);
        assert_eq!(
            normalize_concrete(p, impls, two_past).map_err(|e| e.head == proj(lp)),
            Err(false)
        );
        // An opaque type keeps its projections, even one past the limit.
        let opaque = p.intern_ty(&TyData::Opaque {
            owner: DefId::from_raw(26),
            site: 0,
            borrows: false,
            args: p.list(&[past]),
            bound: Ty::I32,
        });
        assert_eq!(normalize_concrete(p, impls, opaque), Ok(opaque));
        assert_eq!(
            normalize_concrete(p, impls, proj(lp)),
            Err(super::ProjectionTooDeep { head: proj(lp) })
        );
    }

    /// `Box` nested `n` deep over `i32`.
    fn boxes(p: Types<'_>, boxed: DefId, n: usize) -> Ty {
        (0..n).fold(Ty::I32, |t, _| adt(p, boxed, &[t]))
    }

    /// One body asking ground goals and goals with variables, each answer
    /// checked against a fresh solve; returns the fuel it spent.
    fn memo_body(gp: &InternPool, t: &ImplTable, global: &GlobalMemo) -> u64 {
        let [show, pick, boxed, money] = [20, 21, 22, 23].map(DefId::from_raw);
        let local = LocalPool::new();
        let p = Types::with_local(gp, &local);
        let mut infer = InferTable::default();
        let v = infer.fresh(p, VarKind::General);
        let w = infer.fresh(p, VarKind::General);
        let show_of = |self_ty| TraitRef {
            trait_: show,
            self_ty,
            args: TyList::EMPTY,
        };
        let goals = [
            show_of(boxes(p, boxed, 2)),
            show_of(boxes(p, boxed, 1)),
            show_of(adt(p, boxed, &[Ty::STRING])),
            show_of(adt(p, boxed, &[v])),
            TraitRef {
                trait_: pick,
                self_ty: adt(p, money, &[]),
                args: p.list(&[w]),
            },
            show_of(boxes(p, boxed, 2)),
        ];
        let env = ParamEnv::default();
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(1000);
        for g in goals {
            let cx = (global, &mut body, &mut fuel);
            let a = solve_body(p, t, &env, cx, &implements(g));
            assert_eq!(a, solve_in(p, t, g), "{g:?}");
        }
        fuel.spent()
    }

    /// §14.2 memo invariance: a hit, from the body's memo or from another
    /// body's global entry, answers as a fresh solve, in the asking body's
    /// own variables. Ground goals are shared across bodies and threads;
    /// a warm memo charges a body the fuel a cold one does (rule TS-5).
    #[test]
    fn a_memo_hit_answers_as_a_fresh_solve() {
        let gp = InternPool::new();
        let (t, _) = show_table(gp.types());
        let global = GlobalMemo::default();
        let cold = memo_body(&gp, &t, &global);
        let stats = |hits, misses| super::MemoStats { hits, misses };
        assert_eq!(global.stats(), stats(2, 8));
        assert_eq!(
            memo_body(&gp, &t, &global),
            cold,
            "fuel does not see the memo"
        );
        // The second body found its three ground goals in the global memo
        // and computed again the two with variables (and a subgoal).
        assert_eq!(global.stats(), stats(6, 11));
        let shared = GlobalMemo::default();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| assert_eq!(memo_body(&gp, &t, &shared), cold));
            }
        });
    }

    /// §14.2 memo invariance: contexts that differ only by their
    /// environment key a goal on a parameter apart, in both orders and on
    /// several threads; a goal that names no parameter has one entry.
    #[test]
    fn contexts_that_differ_only_by_environment_get_their_own_entries() {
        use super::{Answer, EnvKey};
        let gp = InternPool::new();
        let g = gp.types();
        let (t, [show, _, boxed, _]) = show_table(g);
        let tp = param(g, DefId::from_raw(40), 0);
        let mut bounded = ParamEnv::default();
        bounded.push(tp, show, TyList::EMPTY, vec![]);
        let plain = ParamEnv::default();
        let show_of = |self_ty| TraitRef {
            trait_: show,
            self_ty,
            args: TyList::EMPTY,
        };
        // `Box[T]: Show` asks `T: Show`, which only the bound answers.
        let on_param = show_of(adt(g, boxed, &[tp]));
        let ground = show_of(boxes(g, boxed, 1));
        let gp = &gp;
        let ask = |global: &GlobalMemo, env: &ParamEnv| {
            let mut body = BodyMemo::default();
            let mut fuel = Fuel::new(100);
            let mut one = |tref| {
                let cx = (global, &mut body, &mut fuel);
                solve_body(gp.types(), &t, env, cx, &implements(tref))
            };
            (one(on_param), one(ground))
        };
        let yes = ask(&GlobalMemo::default(), &bounded);
        let no = ask(&GlobalMemo::default(), &plain);
        assert!(matches!(yes.0, Answer::Holds { .. }), "{yes:?}");
        assert!(matches!(no.0, Answer::Fails(_)), "{no:?}");
        assert_eq!(yes.1, no.1);
        let (universe, _) = ImplUniverses::default().intern(&[]);
        let key = |tref, env| {
            let (cg, _) =
                canonicalize(g, GoalKind::Implements, tref, None).expect("within the placeholders");
            MemoKey::new(g, cg, env, universe)
        };
        for bounded_first in [true, false] {
            let global = GlobalMemo::default();
            let order = if bounded_first {
                [(&bounded, &yes), (&plain, &no)]
            } else {
                [(&plain, &no), (&bounded, &yes)]
            };
            for (env, want) in order {
                assert_eq!(&ask(&global, env), want);
            }
            let with_bound = global.get(&key(on_param, global.env_key(&bounded)));
            let without = global.get(&key(on_param, EnvKey::EMPTY));
            assert_eq!(with_bound.map(|e| e.kind), Some(MemoKind::Holds));
            assert_eq!(without.map(|e| e.kind), Some(MemoKind::Fails));
            assert!(global.get(&key(ground, EnvKey::EMPTY)).is_some());
            assert!(global.get(&key(ground, global.env_key(&bounded))).is_none());
        }
        let global = GlobalMemo::default();
        let envs = [(&bounded, &yes), (&plain, &no)];
        std::thread::scope(|s| {
            for i in 0..8 {
                let (global, ask) = (&global, &ask);
                s.spawn(move || {
                    for k in 0..2 {
                        let (env, want) = envs[(i + k) % 2];
                        assert_eq!(&ask(global, env), want);
                    }
                });
            }
        });
    }

    /// A rolled-back trial (`hd_check`'s `Ck::rollback`) truncates the
    /// environment to its mark: the clauses it added go, with the record of
    /// each projection it elaborated, so the body adds that projection's
    /// bounds again when it next names it. What came before the mark
    /// stays, and the environment keys as one that never held the rest.
    #[test]
    fn truncating_forgets_projections_elaborated_past_the_mark() {
        use super::EnvKey;
        let gp = InternPool::new();
        let g = gp.types();
        let (_, [show, pick, boxed, _]) = show_table(g);
        let tp = param(g, DefId::from_raw(40), 0);
        let projection = |self_ty| {
            g.intern_ty(&TyData::Assoc {
                assoc: DefId::from_raw(50),
                trait_: show,
                self_ty,
                args: TyList::EMPTY,
            })
        };
        let (outer, inner) = (projection(tp), projection(adt(g, boxed, &[tp])));
        let mut env = ParamEnv::default();
        assert!(env.is_empty());
        let global = GlobalMemo::default();
        assert_eq!(global.env_key(&env), EnvKey::EMPTY);
        assert!(env.push(tp, show, TyList::EMPTY, vec![]));
        assert!(env.push(outer, show, TyList::EMPTY, vec![]));
        env.mark_elaborated(outer);
        let before = env.clone();
        let mark = env.len();
        // The trial: a clause on a self type the mark already has, and a
        // projection's bounds.
        assert!(env.push(tp, pick, TyList::EMPTY, vec![]));
        assert!(env.push(inner, show, TyList::EMPTY, vec![]));
        env.mark_elaborated(inner);
        assert!(env.elaborated(inner));
        env.truncate(mark);
        assert_eq!(env.len(), mark);
        assert!(env.elaborated(outer));
        assert!(!env.elaborated(inner));
        assert_eq!(env.clauses_of(tp), [0]);
        assert_eq!(env.clauses_of(inner), [] as [u32; 0]);
        assert!(env.contains(tp, show, TyList::EMPTY));
        assert!(!env.contains(tp, pick, TyList::EMPTY));
        assert!(!env.contains(inner, show, TyList::EMPTY));
        assert_eq!(global.env_key(&env), global.env_key(&before));
        // The next time the body names it, its bounds go in again.
        assert!(env.push(inner, show, TyList::EMPTY, vec![]));
        env.mark_elaborated(inner);
        assert!(env.elaborated(inner));
        assert_eq!(env.clauses_of(inner), [2]);
        // A present clause takes the bindings it lacks, once, and keeps
        // its own (`trait.binding.meaning`): no second clause.
        let (out, other) = (DefId::from_raw(50), DefId::from_raw(51));
        let changes = env.changes();
        assert!(env.push(tp, show, TyList::EMPTY, vec![(out, Ty::I32)]));
        assert!(!env.push(tp, show, TyList::EMPTY, vec![(out, Ty::BOOL)]));
        assert!(env.push(tp, show, TyList::EMPTY, vec![(other, Ty::STRING)]));
        assert!(!env.push(tp, show, TyList::EMPTY, vec![]));
        assert_eq!(env.changes(), changes + 2);
        assert_eq!(env.clauses_of(tp), [0]);
        assert_eq!(
            env.clause_bindings()[0],
            [(out, Ty::I32), (other, Ty::STRING)]
        );
    }

    /// #2257: every change drops the key of the prefixes it touched, and
    /// a renewal links only the clauses after them; the renewed key is the
    /// one a whole pass gives, so a query never reads a stale key.
    #[test]
    fn a_changed_environment_renews_its_key_from_the_changed_clause() {
        use super::EnvKey;
        let gp = InternPool::new();
        let g = gp.types();
        let (_, [show, pick, _, _]) = show_table(g);
        let (a, b) = (
            param(g, DefId::from_raw(40), 0),
            param(g, DefId::from_raw(40), 1),
        );
        let global = GlobalMemo::default();
        let mut env = ParamEnv::default();
        assert_eq!(env.key(), Some(EnvKey::EMPTY));
        assert!(env.push(a, show, TyList::EMPTY, vec![]));
        assert_eq!(env.key(), None);
        let one = env.renew_key(&global);
        assert!(env.push(b, pick, TyList::EMPTY, vec![]));
        let ((), linked) = crate::work::count_env_links(|| {
            env.renew_key(&global);
        });
        assert_eq!(linked, 1, "only the new clause is linked");
        let two = env.key().expect("renewed");
        assert_eq!(two, global.env_key(&env));
        // An unchanged environment keeps its key without linking.
        let ((), linked) = crate::work::count_env_links(|| {
            assert!(!env.push(b, pick, TyList::EMPTY, vec![]));
            assert_eq!(env.renew_key(&global), two);
        });
        assert_eq!(linked, 0);
        // A binding merged into the first clause re-keys both.
        assert!(env.push(a, show, TyList::EMPTY, vec![(DefId::from_raw(50), Ty::I32)],));
        assert_eq!(env.key(), None);
        let merged = env.renew_key(&global);
        assert_ne!(merged, two);
        assert_eq!(merged, global.env_key(&env));
        // Truncating keeps the prefix keyed: the merged first clause alone.
        env.truncate(1);
        assert_ne!(env.key(), Some(one));
        assert_eq!(env.key(), Some(global.env_key(&env)));
        env.truncate(0);
        assert_eq!(env.key(), Some(EnvKey::EMPTY));
    }

    #[test]
    fn stalled_learning_substitutes_one_shared_forest_once() {
        use super::Answer;
        let measure = |width: u32| {
            let gp = InternPool::new();
            let local = LocalPool::new();
            let p = Types::with_local(&gp, &local);
            let [pick, wait, boxed, wrap, forest, imp] =
                [40, 41, 42, 43, 44, 45].map(DefId::from_raw);
            let mut infer = InferTable::default();
            let root = infer.fresh(p, VarKind::General);
            let tp = param(p, imp, 0);
            let mut shared = tp;
            for _ in 0..20 {
                shared = adt(p, wrap, &[shared]);
            }
            let branches: Vec<_> = (0..width)
                .map(|i| adt(p, DefId::from_raw(1_000 + i), &[shared]))
                .collect();
            let pattern = adt(p, forest, &branches);
            let args: Vec<_> = (0..width)
                .map(|_| infer.fresh(p, VarKind::General))
                .collect();
            let mut table = ImplTable::default();
            push_row(
                &mut table,
                p,
                (pick, imp),
                adt(p, boxed, &[tp]),
                p.list(&vec![pattern; width as usize]),
                (1, bound(0, wait)),
            );
            table.index();
            let goal = TraitRef {
                trait_: pick,
                self_ty: adt(p, boxed, &[root]),
                args: p.list(&args),
            };
            let (answer, work) = crate::work::count_type_nodes(|| solve_in(p, &table, goal));
            let Answer::Stalled { learned, .. } = answer else {
                panic!("selected head waits");
            };
            let expected = p.subst_owner(pattern, imp, &[root]);
            assert_eq!(learned.len(), width as usize);
            assert!(learned.iter().all(|&(_, t)| t == expected));
            assert!(
                work <= u64::from(width) * 50 + 1_000,
                "shared forest work: {work}"
            );
            work
        };
        let small = measure(100);
        let large = measure(1_000);
        assert!(
            large <= small * 11,
            "tenfold width AND shared DAG: {small} -> {large}"
        );
    }

    #[test]
    fn selected_self_equations_are_symmetric_and_preserve_literal_classes() {
        use super::Answer;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [pick, wait, triple, imp] = [40, 41, 42, 43].map(DefId::from_raw);
        let mut table = ImplTable::default();
        let (tp, up) = (param(p, imp, 0), param(p, imp, 1));
        push_row(
            &mut table,
            p,
            (pick, imp),
            adt(p, triple, &[tp, tp, up]),
            TyList::EMPTY,
            (2, bound(1, wait)),
        );
        table.index();
        let mut infer = InferTable::default();
        let x = infer.fresh(p, VarKind::General);
        let y = infer.fresh(p, VarKind::General);
        let goal = |args: &[Ty]| TraitRef {
            trait_: pick,
            self_ty: adt(p, triple, args),
            args: TyList::EMPTY,
        };
        let Answer::Stalled { learned, .. } = solve_in(p, &table, goal(&[Ty::I32, x, y])) else {
            panic!("nested bound waits");
        };
        let TyData::Infer(v) = p.get(x) else {
            panic!("a variable");
        };
        assert_eq!(learned, [(v, Ty::I32)]);
        let Answer::Stalled { learned, .. } = solve_in(p, &table, goal(&[x, Ty::I32, y])) else {
            panic!("the same parameter equality is independent of field order");
        };
        assert_eq!(learned, [(v, Ty::I32)]);
        // A memo's canonical values are caller-independent, not permission
        // to bypass the new caller's numeric literal class.
        let global = GlobalMemo::default();
        let env = ParamEnv::default();
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(100);
        let first = implements(goal(&[Ty::I32, x, y]));
        let _ = solve_body(p, &table, &env, (&global, &mut body, &mut fuel), &first);
        let float = infer.fresh(p, VarKind::FloatLit);
        let other = infer.fresh(p, VarKind::General);
        let hits = global.stats().hits;
        let answer = solve_body(
            p,
            &table,
            &env,
            (&global, &mut body, &mut fuel),
            &implements(goal(&[Ty::I32, float, other])),
        );
        assert_eq!(global.stats().hits, hits + 1);
        let Answer::Stalled { learned, .. } = answer else {
            panic!("memo preserves the stall");
        };
        assert_eq!(learned.len(), 1);
        let (v, rhs) = learned[0];
        let lhs = p.intern_ty(&TyData::Infer(v));
        assert!(matches!(
            infer.unify(p, lhs, rhs),
            Err(crate::UnifyError::Kind { .. })
        ));
    }

    #[test]
    fn typed_arguments_confirm_only_bare_variables_and_keep_selection_boundaries() {
        use super::Answer;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [pick, missing, boxed, imp] = [40, 41, 42, 43].map(DefId::from_raw);
        let tp = param(p, imp, 0);
        let mut table = ImplTable::default();
        push_row(
            &mut table,
            p,
            (pick, imp),
            adt(p, boxed, &[tp]),
            p.list(&[tp, tp]),
            (1, bound(0, missing)),
        );
        table.index();
        let mut infer = InferTable::default();
        let value = infer.fresh(p, VarKind::General);
        let TyData::Infer(var) = p.get(value) else {
            panic!("variable");
        };
        let goal = |self_ty, args: &[Ty]| TraitRef {
            trait_: pick,
            self_ty,
            args: p.list(args),
        };
        let Answer::Fails(info) = solve_in(
            p,
            &table,
            goal(adt(p, boxed, &[value]), &[Ty::I32, Ty::I32]),
        ) else {
            panic!("the head confirms i32 before its missing bound fails");
        };
        assert_eq!(info.learned, [(var, Ty::I32)]);
        let Answer::Fails(info) = solve_in(
            p,
            &table,
            goal(adt(p, boxed, &[value]), &[Ty::I32, Ty::STRING]),
        ) else {
            panic!("conflicting repeated arguments reject the whole head");
        };
        assert!(info.learned.is_empty());
        let float = infer.fresh(p, VarKind::FloatLit);
        let Answer::Fails(info) = solve_in(
            p,
            &table,
            goal(adt(p, boxed, &[float]), &[Ty::I32, Ty::I32]),
        ) else {
            panic!("the caller still has to validate the float class");
        };
        assert!(matches!(
            infer.unify_batch(p, &info.learned),
            Err(crate::UnifyError::Kind { .. })
        ));
        let structured = adt(p, boxed, &[value]);
        let Answer::Stalled { learned, .. } = solve_in(
            p,
            &table,
            goal(adt(p, boxed, &[structured]), &[Ty::I32, Ty::I32]),
        ) else {
            panic!("structured open previous bindings remain maybe");
        };
        assert!(learned.is_empty());
        let Answer::Stalled { learned, .. } = solve_in(p, &table, goal(value, &[Ty::I32, Ty::I32]))
        else {
            panic!("a trait name does not choose a bare unknown receiver");
        };
        assert!(learned.is_empty());
        // A specialized concrete head still cannot choose an unknown
        // component, even when the bucket has only this one impl.
        let mut specialized = ImplTable::default();
        push_row(
            &mut specialized,
            p,
            (pick, imp),
            adt(p, boxed, &[Ty::I32]),
            p.list(&[Ty::I32]),
            (0, vec![]),
        );
        specialized.index();
        let Answer::Stalled { learned, .. } =
            solve_in(p, &specialized, goal(adt(p, boxed, &[value]), &[Ty::I32]))
        else {
            panic!("specialized receiver matching stays maybe");
        };
        assert!(learned.is_empty());
    }

    #[test]
    fn typed_argument_confirmation_counts_width_one_thousand_depth_twenty() {
        use super::Answer;
        let measure = |width: usize| {
            let gp = InternPool::new();
            let local = LocalPool::new();
            let p = Types::with_local(&gp, &local);
            let [pick, missing, boxed, wrap, imp] = [40, 41, 42, 43, 44].map(DefId::from_raw);
            let mut pattern = param(p, imp, 0);
            let mut actual = Ty::I32;
            for _ in 0..20 {
                pattern = adt(p, wrap, &[pattern]);
                actual = adt(p, wrap, &[actual]);
            }
            let mut table = ImplTable::default();
            push_row(
                &mut table,
                p,
                (pick, imp),
                adt(p, boxed, &[param(p, imp, 0)]),
                p.list(&vec![pattern; width]),
                (1, bound(0, missing)),
            );
            table.index();
            let mut infer = InferTable::default();
            let value = infer.fresh(p, VarKind::General);
            let goal = TraitRef {
                trait_: pick,
                self_ty: adt(p, boxed, &[value]),
                args: p.list(&vec![actual; width]),
            };
            let (answer, work) = crate::work::count_type_nodes(|| solve_in(p, &table, goal));
            let Answer::Fails(info) = answer else {
                panic!("confirmed head reaches its failing bound");
            };
            assert_eq!(info.learned.len(), 1);
            assert_eq!(info.learned[0].1, Ty::I32);
            assert!(
                work <= u64::try_from(width).unwrap() * 100 + 1_000,
                "work {work}"
            );
            work
        };
        let small = measure(100);
        let large = measure(1_000);
        assert!(large <= small * 11, "tenfold width: {small} -> {large}");
    }

    #[test]
    fn a_failed_selected_head_keeps_values_and_remaps_cached_variable_ids() {
        use super::{Answer, CanonAnswer};
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [pick, missing, boxed, imp] = [40, 41, 42, 43].map(DefId::from_raw);
        let tp = param(p, imp, 0);
        let mut table = ImplTable::default();
        push_row(
            &mut table,
            p,
            (pick, imp),
            adt(p, boxed, &[tp]),
            p.list(&[tp]),
            (1, bound(0, missing)),
        );
        table.index();
        let mut infer = InferTable::default();
        let global = GlobalMemo::default();
        let env = ParamEnv::default();
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(100);
        for shift in [0, 3] {
            for _ in 0..shift {
                let _ = infer.fresh(p, VarKind::General);
            }
            let value = infer.fresh(p, VarKind::FloatLit);
            let TyData::Infer(var) = p.get(value) else {
                panic!("fresh variable");
            };
            let goal = implements(TraitRef {
                trait_: pick,
                self_ty: adt(p, boxed, &[Ty::STRING]),
                args: p.list(&[value]),
            });
            let hits = global.stats().hits;
            let Answer::Fails(info) =
                solve_body(p, &table, &env, (&global, &mut body, &mut fuel), &goal)
            else {
                panic!("the chosen head has an unsatisfied nested bound");
            };
            if shift != 0 {
                assert_eq!(global.stats().hits, hits + 1);
            }
            assert_eq!(info.learned, [(var, Ty::STRING)]);
            assert_eq!(info.chain.len(), 1);
            assert_eq!(info.leaf.self_ty, Ty::STRING);
            assert!(infer.unify_batch(p, &info.learned).is_err());
        }
        for record in body.records() {
            if let CanonAnswer::Fails(info) = &record.answer {
                assert!(info.learned.iter().all(|(_, t)| !t.is_local()));
            }
        }
        let Answer::Fails(info) = solve_in(
            p,
            &table,
            TraitRef {
                trait_: missing,
                self_ty: Ty::STRING,
                args: TyList::EMPTY,
            },
        ) else {
            panic!("a missing head fails");
        };
        assert!(info.learned.is_empty());
    }

    #[test]
    fn stalled_answer_retains_learning_from_earlier_successful_bounds() {
        use super::{Answer, PlanStep};
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [pick, iter, wait, triple, reader, imp, reader_imp] =
            [40, 41, 42, 43, 44, 45, 46].map(DefId::from_raw);
        let (ap, bp, cp) = (param(p, imp, 0), param(p, imp, 1), param(p, imp, 2));
        let mut table = ImplTable::default();
        let mut plan = vec![PlanStep::Bound {
            param: 0,
            trait_: iter,
            args: p.list(&[bp]),
        }];
        plan.extend(bound(2, wait));
        push_row(
            &mut table,
            p,
            (pick, imp),
            adt(p, triple, &[ap, bp, cp]),
            p.list(&[bp]),
            (3, plan),
        );
        let reader = adt(p, reader, &[]);
        push_row(
            &mut table,
            p,
            (iter, reader_imp),
            reader,
            p.list(&[Ty::I32]),
            (0, vec![]),
        );
        table.index();
        let mut infer = InferTable::default();
        let b = infer.fresh(p, VarKind::General);
        let c = infer.fresh(p, VarKind::General);
        let z = infer.fresh(p, VarKind::General);
        let Answer::Stalled { learned, .. } = solve_in(
            p,
            &table,
            TraitRef {
                trait_: pick,
                self_ty: adt(p, triple, &[reader, b, c]),
                args: p.list(&[z]),
            },
        ) else {
            panic!("last bound waits");
        };
        let var = |t| match p.get(t) {
            TyData::Infer(v) => v,
            _ => panic!("a variable"),
        };
        assert_eq!(learned, [(var(b), Ty::I32), (var(z), Ty::I32)]);
        let b = infer.fresh(p, VarKind::General);
        let z = infer.fresh(p, VarKind::General);
        let Answer::Fails(info) = solve_in(
            p,
            &table,
            TraitRef {
                trait_: pick,
                self_ty: adt(p, triple, &[reader, b, Ty::STRING]),
                args: p.list(&[z]),
            },
        ) else {
            panic!("the last closed bound fails");
        };
        assert_eq!(info.learned, [(var(b), Ty::I32), (var(z), Ty::I32)]);
    }

    #[test]
    fn a_selected_head_keeps_stalled_equations_and_remaps_memo_hits() {
        use super::{Answer, CanonAnswer};
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let [pick, wait, boxed, imp] = [40, 41, 42, 43].map(DefId::from_raw);
        let tp = param(p, imp, 0);
        let mut table = ImplTable::default();
        push_row(
            &mut table,
            p,
            (pick, imp),
            adt(p, boxed, &[tp]),
            p.list(&[tp]),
            (1, bound(0, wait)),
        );
        table.index();
        let global = GlobalMemo::default();
        let env = ParamEnv::default();
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(100);
        let mut infer = InferTable::default();
        let variable = |t| match p.get(t) {
            TyData::Infer(v) => v,
            _ => panic!("a variable"),
        };
        let goal = |a, b| {
            implements(TraitRef {
                trait_: pick,
                self_ty: adt(p, boxed, &[a]),
                args: p.list(&[b]),
            })
        };
        let mark = infer.trial_mark();
        let a = infer.fresh(p, VarKind::General);
        let b = infer.fresh(p, VarKind::General);
        let first = solve_body(
            p,
            &table,
            &env,
            (&global, &mut body, &mut fuel),
            &goal(a, b),
        );
        assert_eq!(
            first,
            Answer::Stalled {
                on: vec![variable(a)],
                learned: vec![(variable(b), a)]
            }
        );
        infer.rollback_trial(mark);
        let _reused = infer.fresh(p, VarKind::General);
        let c = infer.fresh(p, VarKind::General);
        let d = infer.fresh(p, VarKind::General);
        let hits = global.stats().hits;
        let second = solve_body(
            p,
            &table,
            &env,
            (&global, &mut body, &mut fuel),
            &goal(c, d),
        );
        assert_eq!(
            second,
            Answer::Stalled {
                on: vec![variable(c)],
                learned: vec![(variable(d), c)]
            }
        );
        assert_eq!(global.stats().hits, hits + 1);
        assert_eq!(
            body.len(),
            2,
            "outer goal plus its one nested bound, no replay"
        );
        for record in body.records() {
            if let CanonAnswer::Stalled { learned, .. } = &record.answer {
                assert!(learned.iter().all(|(_, t)| !t.is_local()));
            }
        }
    }

    #[test]
    fn stalled_head_equations_scale_linearly_at_width_one_thousand_depth_twenty() {
        use super::Answer;
        let measure = |width: usize| {
            let gp = InternPool::new();
            let local = LocalPool::new();
            let p = Types::with_local(&gp, &local);
            let [pick, wait, boxed, wrap, imp] = [40, 41, 42, 43, 44].map(DefId::from_raw);
            let mut infer = InferTable::default();
            let root = infer.fresh(p, VarKind::General);
            let mut pattern = param(p, imp, 0);
            for _ in 0..20 {
                pattern = adt(p, wrap, &[pattern]);
            }
            let mut args = Vec::new();
            let mut variables = Vec::new();
            for _ in 0..width {
                let mut arg = infer.fresh(p, VarKind::General);
                let TyData::Infer(v) = p.get(arg) else {
                    panic!("a variable");
                };
                variables.push(v);
                for _ in 0..20 {
                    arg = adt(p, wrap, &[arg]);
                }
                args.push(arg);
            }
            let mut table = ImplTable::default();
            push_row(
                &mut table,
                p,
                (pick, imp),
                adt(p, boxed, &[param(p, imp, 0)]),
                p.list(&vec![pattern; width]),
                (1, bound(0, wait)),
            );
            table.index();
            let goal = TraitRef {
                trait_: pick,
                self_ty: adt(p, boxed, &[root]),
                args: p.list(&args),
            };
            let (answer, work) = crate::work::count_type_nodes(|| solve_in(p, &table, goal));
            let Answer::Stalled { learned, .. } = answer else {
                panic!("selected head must wait");
            };
            assert_eq!(
                learned,
                variables.into_iter().map(|v| (v, root)).collect::<Vec<_>>()
            );
            assert!(
                work < u64::try_from(width).unwrap() * 200,
                "node budget: {work}"
            );
            work
        };
        let small = measure(100);
        let large = measure(1_000);
        assert!(small > 0);
        assert!(large <= small * 11, "tenfold width: {small} -> {large}");
    }

    /// §2.2: body memo entries are canonical, so a trial that cached one
    /// and rolled back, dropping its variables (whose numbers come back),
    /// leaves no stale entry: a later variable reuses the entry under its
    /// own name, and no entry names a body-local type.
    #[test]
    fn a_rolled_back_trial_leaves_no_stale_body_entry() {
        use super::{Answer, CanonAnswer};
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let (t, [_, pick, _, money]) = show_table(gp.types());
        let (global, env) = (GlobalMemo::default(), ParamEnv::default());
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(100);
        let mut infer = InferTable::default();
        let pick_of = |v| {
            implements(TraitRef {
                trait_: pick,
                self_ty: adt(p, money, &[]),
                args: p.list(&[v]),
            })
        };
        let var = |t: Ty| match p.get(t) {
            TyData::Infer(x) => x,
            _ => panic!("a variable"),
        };
        let learned = |a: Answer| match a {
            Answer::Holds { learned, .. } => learned,
            other => panic!("holds: {other:?}"),
        };
        let mark = infer.trial_mark();
        let v = infer.fresh(p, VarKind::General);
        let a = solve_body(p, &t, &env, (&global, &mut body, &mut fuel), &pick_of(v));
        assert_eq!(learned(a), [(var(v), Ty::I32)]);
        assert_eq!(body.len(), 1, "a goal with a variable is the body's");
        infer.rollback_trial(mark);
        let reused = infer.fresh(p, VarKind::General);
        assert_eq!(
            var(reused),
            var(v),
            "the trial's variable number comes back"
        );
        let w = infer.fresh(p, VarKind::General);
        let hits = global.stats().hits;
        let b = solve_body(p, &t, &env, (&global, &mut body, &mut fuel), &pick_of(w));
        assert_eq!(global.stats().hits, hits + 1);
        assert_eq!(learned(b), [(var(w), Ty::I32)]);
        assert_eq!(body.len(), 1);
        for r in body.records() {
            let g = r.key.goal;
            assert!(!g.self_ty.is_local());
            assert!(p.list_items(g.args).iter().all(|a| !a.is_local()));
            if let CanonAnswer::Holds { learned, .. } = &r.answer {
                assert!(learned.iter().all(|(_, t)| !t.is_local()));
            }
        }
    }

    /// #2846: a goal of 300 distinct variables numbers each with its own
    /// placeholder, all below the monomorphization markers, so the impl
    /// `impl Wide[T0, ..., T299] for i32` teaches each variable its own
    /// type, from a fresh solve and from the memo entry a second asks.
    #[test]
    fn a_goal_of_three_hundred_variables_keeps_each_its_own_placeholder() {
        const N: u32 = 300;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let wide = DefId::from_raw(40);
        let heads: Vec<Ty> = (0..N)
            .map(|i| adt(gp.types(), DefId::from_raw(1_000 + i), &[]))
            .collect();
        let mut t = ImplTable::default();
        let head = gp.types().list(&heads);
        push_row(
            &mut t,
            gp.types(),
            (wide, DefId::from_raw(41)),
            Ty::I32,
            head,
            (0, vec![]),
        );
        t.index();
        let (global, env) = (GlobalMemo::default(), ParamEnv::default());
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(100);
        let mut infer = InferTable::default();
        let mut ask = |body: &mut BodyMemo, fuel: &mut Fuel| {
            let vars: Vec<Ty> = (0..N).map(|_| infer.fresh(p, VarKind::General)).collect();
            let tref = TraitRef {
                trait_: wide,
                self_ty: Ty::I32,
                args: p.list(&vars),
            };
            let (cg, _) =
                canonicalize(p, GoalKind::Implements, tref, None).expect("within the placeholders");
            assert_eq!(cg.n_vars, N);
            let numbers: Vec<TyData> = p.list_items(cg.args).iter().map(|&a| p.get(a)).collect();
            assert_eq!(numbers, (0..N).map(TyData::Canon).collect::<Vec<_>>());
            let a = solve_body(p, &t, &env, (&global, body, fuel), &implements(tref));
            let super::Answer::Holds { learned, .. } = a else {
                panic!("holds: {a:?}");
            };
            let want: Vec<(super::InferVar, Ty)> = vars
                .iter()
                .zip(&heads)
                .filter_map(|(&v, &h)| match p.get(v) {
                    TyData::Infer(v) => Some((v, h)),
                    _ => None,
                })
                .collect();
            assert_eq!(want.len(), heads.len());
            assert_eq!(learned, want);
        };
        ask(&mut body, &mut fuel);
        let hits = global.stats().hits;
        ask(&mut body, &mut fuel);
        assert_eq!(global.stats().hits, hits + 1, "the second reuses the entry");
    }

    /// Rule TS-7, §7.3: a goal that meets itself answers `Overflow` at once,
    /// not 64 levels down, and every goal of the cycle stores `Overflow`
    /// with the cycle height, which a later use in any body reuses.
    #[test]
    fn a_cycle_overflows_at_once_and_is_memoized() {
        use super::{Answer, EnvKey, PlanStep};
        let gp = InternPool::new();
        let g = gp.types();
        let [pair, imp] = [50, 51].map(DefId::from_raw);
        // impl[T, U < Pair[T]] Pair[U] for T
        let step = PlanStep::Bound {
            param: 1,
            trait_: pair,
            args: g.list(&[param(g, imp, 0)]),
        };
        let mut t = ImplTable::default();
        let (target, args) = (param(g, imp, 0), g.list(&[param(g, imp, 1)]));
        push_row(&mut t, g, (pair, imp), target, args, (2, vec![step]));
        t.index();
        let goal = |self_ty, a| TraitRef {
            trait_: pair,
            self_ty,
            args: g.list(&[a]),
        };
        let (global, env) = (GlobalMemo::default(), ParamEnv::default());
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(1000);
        let first = implements(goal(Ty::I32, Ty::BOOL));
        let a = solve_body(g, &t, &env, (&global, &mut body, &mut fuel), &first);
        assert_eq!(a, Answer::Overflow);
        assert_eq!(
            fuel.spent(),
            4,
            "two goals of one head each; the repeat is met"
        );
        let (universe, _) = ImplUniverses::default().intern(&[]);
        for (s, x) in [(Ty::I32, Ty::BOOL), (Ty::BOOL, Ty::I32)] {
            let (cg, _) = canonicalize(g, GoalKind::Implements, goal(s, x), None)
                .expect("within the placeholders");
            let key = MemoKey::new(g, cg, EnvKey::EMPTY, universe);
            let e = global.get(&key).expect("memoized");
            assert_eq!((e.kind, e.height), (MemoKind::Overflow, u8::MAX));
        }
        let mut other = BodyMemo::default();
        let hits = global.stats().hits;
        let second = implements(goal(Ty::BOOL, Ty::I32));
        let b = solve_body(g, &t, &env, (&global, &mut other, &mut fuel), &second);
        assert_eq!((b, global.stats().hits), (Answer::Overflow, hits + 1));
        let fresh = solve_in(g, &t, goal(Ty::BOOL, Ty::I32));
        assert_eq!(fresh, Answer::Overflow);
    }

    /// §7.3: whether a goal overflows depends on the goal and the depth of
    /// its use, never on which ask computed it first: `Box` nested `n` deep
    /// over `i32` holds up to 63 and overflows from 64, in any order, in
    /// one body (whose `AtLeast` entries are reused or improved) or across
    /// bodies.
    #[test]
    fn heights_keep_overflow_independent_of_the_first_asker() {
        use super::Answer;
        let gp = InternPool::new();
        let g = gp.types();
        let (t, [show, _, boxed, _]) = show_table(g);
        let show_of = |n| TraitRef {
            trait_: show,
            self_ty: boxes(g, boxed, n),
            args: TyList::EMPTY,
        };
        let env = ParamEnv::default();
        let fresh: Vec<Answer> = (0..=70)
            .map(|n| {
                let (global, mut body) = (GlobalMemo::default(), BodyMemo::default());
                let cx = (&global, &mut body, &mut Fuel::new(10_000));
                solve_body(g, &t, &env, cx, &implements(show_of(n)))
            })
            .collect();
        assert!(matches!(fresh[63], Answer::Holds { .. }), "{:?}", fresh[63]);
        assert_eq!(fresh[64], Answer::Overflow);
        let orders = [
            [10, 70, 64, 65, 66, 63, 70, 1],
            [70, 66, 65, 64, 10, 63, 1, 70],
        ];
        for order in orders {
            let global = GlobalMemo::default();
            let mut shared = BodyMemo::default();
            for n in order {
                let mut fuel = Fuel::new(10_000);
                let goal = implements(show_of(n));
                let cx = (&global, &mut shared, &mut fuel);
                assert_eq!(solve_body(g, &t, &env, cx, &goal), fresh[n], "n = {n}");
                let mut own = BodyMemo::default();
                let cx = (&global, &mut own, &mut fuel);
                let b = solve_body(g, &t, &env, cx, &goal);
                assert_eq!(b, fresh[n], "a new body, n = {n}");
            }
        }
    }

    /// Rule TS-5, §7.4: a shared subgoal is charged once per body, so the
    /// DAG `P(k) = Pair[P(k-1), P(k-1)]` of 21 goals costs 42 steps, not
    /// two million, cold or warm; a repeat of the asked goal costs one.
    #[test]
    fn a_shared_subgoal_is_charged_once_per_body() {
        use super::{Answer, PlanStep};
        let gp = InternPool::new();
        let g = gp.types();
        let [eq, pair, imp, for_i32] = [60, 61, 62, 63].map(DefId::from_raw);
        let step = |param| PlanStep::Bound {
            param,
            trait_: eq,
            args: TyList::EMPTY,
        };
        // impl Eq for i32; impl[A < Eq, B < Eq] Eq for Pair[A, B]
        let mut t = ImplTable::default();
        push_row(
            &mut t,
            g,
            (eq, for_i32),
            Ty::I32,
            TyList::EMPTY,
            (0, vec![]),
        );
        let target = adt(g, pair, &[param(g, imp, 0), param(g, imp, 1)]);
        let plan = (2, vec![step(0), step(1)]);
        push_row(&mut t, g, (eq, imp), target, TyList::EMPTY, plan);
        t.index();
        let deep = (0..20).fold(Ty::I32, |x, _| adt(g, pair, &[x, x]));
        let goal = implements(TraitRef {
            trait_: eq,
            self_ty: deep,
            args: TyList::EMPTY,
        });
        let (global, env) = (GlobalMemo::default(), ParamEnv::default());
        for _ in 0..2 {
            let mut body = BodyMemo::default();
            let mut fuel = Fuel::new(1000);
            let a = solve_body(g, &t, &env, (&global, &mut body, &mut fuel), &goal);
            assert!(matches!(a, Answer::Holds { .. }), "{a:?}");
            assert_eq!(fuel.spent(), 42);
            let _ = solve_body(g, &t, &env, (&global, &mut body, &mut fuel), &goal);
            assert_eq!(fuel.spent(), 43);
        }
    }

    /// lookup.rs `OWN_TABLE`: a module answers with its own impl rows
    /// first, so an entry that probed a bucket where the asking module
    /// has own rows is that module's alone, in either order; a goal whose
    /// probes miss its own table uses the global entry.
    #[test]
    fn a_module_with_its_own_rows_keeps_its_own_answer() {
        use super::{
            Answer, Evidence, ImplRef, ImplView, Impls, OWN_TABLE, OwnerMap, UnitImpls,
            UniverseImpls, unit_table,
        };
        use hd_base::PathId;
        use hd_intern::{PathKind, PathTable};

        let gp = InternPool::new();
        let g = gp.types();
        let paths = PathTable::new();
        let pkg = paths.intern(PathId::NONE, PathKind::Package, "pkg");
        let base = paths.intern(pkg, PathKind::Module, "base");
        let user = paths.intern(pkg, PathKind::Module, "user");
        let item = |name: &str| DefId::from_raw(paths.intern(base, PathKind::Item, name).raw());
        let imp = |name: &str| DefId::from_raw(paths.intern(base, PathKind::Impl, name).raw());
        let (show, foo, bar) = (item("Show"), item("Foo"), item("Bar"));
        let f0 = UnitId::from_raw(0);
        let mut owners = OwnerMap::default();
        owners.insert(base, f0);
        owners.insert(user, UnitId::from_raw(1));
        let (foo_ty, bar_ty) = (adt(g, foo, &[]), adt(g, bar, &[]));
        let row = |t: &mut ImplTable, d, s| {
            push_row(t, g, (show, d), s, TyList::EMPTY, (0, vec![]));
        };
        // `base` declares both impls; its own table holds only the first
        // here, so the probe for `Bar` misses it.
        let mut unit = ImplTable::default();
        row(&mut unit, imp("Foo"), foo_ty);
        row(&mut unit, imp("Bar"), bar_ty);
        unit.index();
        let fi = UnitImpls::new(f0, unit, g, &paths, &owners);
        let mut own = ImplTable::default();
        row(&mut own, imp("Foo"), foo_ty);
        own.index();
        let empty = UnitImpls::default();
        let units = [(0, &fi), (1, &empty)];
        let extra = UniverseImpls::default();
        let arity = |_: DefId| 0;
        let (universe, _) = ImplUniverses::default().intern(&[]);
        let view = |own| ImplView {
            paths: &paths,
            owners: &owners,
            own,
            units: &units,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: crate::lookup::Unseen::default(),
            plans: None,
        };
        let (in_base, in_user) = (view(Some(&own)), view(None));
        let ask = |global: &GlobalMemo, v: &ImplView<'_>, self_ty| {
            let env = ParamEnv::default();
            let mut body = BodyMemo::default();
            let mut cx = SolveCx {
                pool: g,
                env: &env,
                universe,
                impls: Impls::Owned(v),
                decls: &TestDecls::default(),
                body_memo: &mut body,
                global,
            };
            let goal = implements(TraitRef {
                trait_: show,
                self_ty,
                args: TyList::EMPTY,
            });
            let a = TableSolver
                .solve(&mut cx, &goal, &mut Fuel::new(100))
                .expect("solves");
            let row = match a {
                Answer::Holds {
                    evidence: Evidence::Impl { row, .. },
                    ..
                } => row,
                other => panic!("holds: {other:?}"),
            };
            (row, body.len())
        };
        let mine = ImplRef {
            module: OWN_TABLE,
            row: 0,
        };
        let unit_row = |row| ImplRef {
            module: unit_table(f0),
            row,
        };
        for base_first in [true, false] {
            let global = GlobalMemo::default();
            let asks = if base_first {
                [(&in_base, (mine, 1)), (&in_user, (unit_row(0), 0))]
            } else {
                [(&in_user, (unit_row(0), 0)), (&in_base, (mine, 1))]
            };
            for (v, want) in asks {
                assert_eq!(ask(&global, v, foo_ty), want);
            }
            assert_eq!(ask(&global, &in_user, bar_ty), (unit_row(1), 0));
            let hits = global.stats().hits;
            assert_eq!(ask(&global, &in_base, bar_ty), (unit_row(1), 0));
            assert_eq!(global.stats().hits, hits + 1, "`base` shares `Bar`'s entry");
        }
    }

    // ------------------------------------------- compiler-supplied rows

    /// The sealed traits and declarations of the §3.9 row tests:
    /// `Any`..`Structure` are ids 1..6, `Point` (data) 20, `Color` (enum)
    /// 21, `Mile` a newtype over `i32` 22, `Owner` a newtype over `Point`
    /// 23, `Show` 30, `Fancy < Show` 31.
    fn sealed_decls(p: Types<'_>) -> TestDecls {
        let id = DefId::from_raw;
        let point = adt(p, id(20), &[]);
        let fancy_super = p.bare_trait(id(30));
        TestDecls {
            sealed: super::SealedTraits {
                any: id(1),
                any_val: id(2),
                any_ref: id(3),
                inspectable: id(4),
                tuple: id(5),
                fn_trait: DefId::NONE,
                fn_mut_trait: DefId::NONE,
                structure: id(6),
                union_type: DefId::NONE,
                static_bound: DefId::NONE,
                copy: DefId::NONE,
                list: DefId::NONE,
                map: DefId::NONE,
                suspend: id(24),
                ..Default::default()
            },
            kinds: vec![
                (id(21), super::TypeDecl::Enum),
                (id(22), super::TypeDecl::Newtype(Ty::I32)),
                (id(23), super::TypeDecl::Newtype(point)),
                (id(24), super::TypeDecl::Struct),
            ],
            supers: vec![(id(31), vec![fancy_super])],
            ..Default::default()
        }
    }

    #[test]
    fn structural_clone_checks_recursive_siblings_and_shares_wide_proofs() {
        for width in [100, 1000] {
            for blocked in [false, true] {
                let pool = InternPool::new();
                let p = pool.types();
                let mut decls = TestDecls::default();
                decls.sealed.copy = DefId::from_raw(1);
                decls.sealed.clone = DefId::from_raw(2);
                let id = |n: u32| DefId::from_raw(100 + n);
                let node = |n| adt(p, id(n), &[]);
                // A cycle of twenty declaration questions, each asking
                // for the same child many times. A negative sibling at
                // the root must invalidate all provisional dependents.
                for n in 0..20 {
                    let mut fields = vec![node((n + 1) % 20); width];
                    if n == 0 && blocked {
                        fields.push(pool.reference(Ty::I32, true, false));
                    }
                    decls.parts.insert(id(n), fields);
                }
                let env = ParamEnv::default();
                let global = GlobalMemo::default();
                for n in [0, 1] {
                    decls.reads.set(0);
                    let answer = ask_row(p, &decls, &env, &global, on(2, node(n)));
                    if blocked {
                        assert!(matches!(answer, super::Answer::Fails(_)), "{answer:?}");
                    } else {
                        assert_eq!(
                            builtin_of(&answer),
                            Some(super::BuiltinImpl::StructuralClone)
                        );
                    }
                    assert!(
                        decls.reads.get() <= 4 * 20,
                        "{} declaration reads",
                        decls.reads.get()
                    );
                }
            }
        }
    }

    /// A `Clone` or marker goal that no impl head matches costs a body the
    /// same whether it is computed or an earlier body's answer serves it
    /// (rule TS-5): the probe and the row are one charge.
    #[test]
    fn a_goal_its_row_answers_after_a_probe_costs_the_same_warm() {
        let pool = InternPool::new();
        let p = pool.types();
        let mut decls = TestDecls::default();
        decls.sealed.copy = DefId::from_raw(1);
        decls.sealed.clone = DefId::from_raw(2);
        decls.sealed.marker = DefId::from_raw(3);
        decls.sealed.send = DefId::from_raw(4);
        let marker = p.intern_ty(&TyData::TraitValue {
            def: decls.sealed.marker,
            args: TyList::EMPTY,
            bindings: vec![],
        });
        decls.supers.push((decls.sealed.send, vec![marker]));
        let [plain, moved, ring] = [100, 101, 102].map(DefId::from_raw);
        let unique = pool.reference(Ty::I32, true, false);
        decls.parts.insert(plain, vec![Ty::I32, Ty::STRING]);
        decls.parts.insert(moved, vec![Ty::I32, unique]);
        let ring_ty = adt(p, ring, &[]);
        decls
            .parts
            .insert(ring, vec![ring_ty, adt(p, plain, &[]), Ty::BOOL]);
        let env = ParamEnv::default();
        for tref in [
            on(2, Ty::STRING),
            on(2, adt(p, plain, &[])),
            on(2, adt(p, moved, &[])),
            on(2, ring_ty),
            on(4, Ty::I32),
            on(4, unique),
        ] {
            let global = GlobalMemo::default();
            let (cold, paid) = ask_row_with(p, &decls, &env, &global, tref);
            let (warm, again) = ask_row_with(p, &decls, &env, &global, tref);
            assert_eq!(cold, warm, "{tref:?}");
            assert_eq!(paid, again, "{tref:?}: the memo changes the cost");
        }
    }

    /// Solves `tref` with no impl table, under `env`.
    fn ask_row(
        p: Types<'_>,
        decls: &TestDecls,
        env: &ParamEnv,
        global: &GlobalMemo,
        tref: TraitRef,
    ) -> super::Answer {
        ask_row_with(p, decls, env, global, tref).0
    }

    /// [`ask_row`] in a body of its own, with the fuel it spent.
    fn ask_row_with(
        p: Types<'_>,
        decls: &TestDecls,
        env: &ParamEnv,
        global: &GlobalMemo,
        tref: TraitRef,
    ) -> (super::Answer, u64) {
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(100);
        let unit = TestUnit::new(p, None);
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let mut cx = SolveCx {
            pool: p,
            env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls,
            body_memo: &mut body,
            global,
        };
        let answer = TableSolver
            .solve(&mut cx, &implements(tref), &mut fuel)
            .expect("solves");
        (answer, fuel.spent())
    }

    fn on(trait_: u32, self_ty: Ty) -> TraitRef {
        TraitRef {
            trait_: DefId::from_raw(trait_),
            self_ty,
            args: TyList::EMPTY,
        }
    }

    fn builtin_of(a: &super::Answer) -> Option<super::BuiltinImpl> {
        match a {
            super::Answer::Holds {
                evidence: super::Evidence::Builtin(b),
                ..
            } => Some(*b),
            _ => None,
        }
    }

    /// §3.9's `Any`, `AnyVal` and `AnyRef` rows: every value type and
    /// `never` are `Any`; each value type is in one category; a newtype
    /// has its base's (`types.sealed.newtype`); `never` is in neither
    /// (`types.sealed.never`); `mut` changes nothing.
    #[test]
    fn sealed_categories_answer_from_the_type_form() {
        use super::BuiltinImpl::{Any, AnyRef, AnyVal};
        let gp = InternPool::new();
        let p = gp.types();
        let decls = sealed_decls(p);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let id = DefId::from_raw;
        let ask = |tr, t| builtin_of(&ask_row(p, &decls, &env, &global, on(tr, t)));
        let pair = p.product(p.list(&[Ty::I32, Ty::STRING]), None);
        let point = adt(p, id(20), &[]);
        let color = adt(p, id(21), &[]);
        let mile = adt(p, id(22), &[]);
        let owner = adt(p, id(23), &[]);
        let dyn_show = p.bare_trait(id(30));
        for t in [Ty::I32, Ty::STRING, Ty::VOID, pair, color, mile] {
            assert_eq!(ask(2, t), Some(AnyVal), "{:?}", p.get(t));
            assert_eq!(ask(3, t), None, "{:?}", p.get(t));
        }
        // The seeded suspension is structurally declared but retains identity.
        let suspension = adt(p, id(24), &[]);
        for t in [point, owner, dyn_show, suspension] {
            assert_eq!(ask(3, t), Some(AnyRef), "{:?}", p.get(t));
            assert_eq!(ask(2, t), None, "{:?}", p.get(t));
        }
        for t in [Ty::NEVER, Ty::I32, point, dyn_show] {
            assert_eq!(ask(1, t), Some(Any), "{:?}", p.get(t));
        }
        for tr in [2, 3] {
            let a = ask_row(p, &decls, &env, &global, on(tr, Ty::NEVER));
            let super::Answer::Fails(info) = a else {
                panic!("never is in no category: {a:?}");
            };
            assert_eq!(info.reason, super::FailReason::WrongCategory);
        }
    }

    /// A newtype's row asks its base one level deeper: `Mile`'s `AnyVal`
    /// holds through `i32: AnyVal`. Both answers go to the global memo
    /// with no impl probe, so no universe or own table can change them.
    #[test]
    fn a_newtype_over_a_primitive_is_answered_through_its_base() {
        let gp = InternPool::new();
        let p = gp.types();
        let decls = sealed_decls(p);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let mile = adt(p, DefId::from_raw(22), &[]);
        let a = ask_row(p, &decls, &env, &global, on(2, mile));
        assert_eq!(builtin_of(&a), Some(super::BuiltinImpl::AnyVal));
        let (universe, _) = ImplUniverses::default().intern(&[]);
        let key = |t| {
            let (cg, _) = canonicalize(p, GoalKind::Implements, on(2, t), None)
                .expect("within the placeholders");
            MemoKey::new(p, cg, super::EnvKey::EMPTY, universe)
        };
        for t in [mile, Ty::I32] {
            let k = key(t);
            assert_eq!(k.universe, None, "a known goal keys no universe");
            let i = global.lookup(&k).expect("published globally");
            let rec = global.record(i);
            assert!(rec.reads.is_empty() && !rec.scoped, "{:?}", p.get(t));
        }
        let i = global.lookup(&key(mile)).expect("entry");
        assert_eq!(global.record(i).children.len(), 1, "the base is a child");
    }

    /// `types.sealed.type-parameter`: a parameter is in a category, a
    /// tuple or inspectable only through its environment; every type
    /// parameter is `Any`. An unknown type waits, except for `Any`.
    #[test]
    fn a_parameter_answers_only_from_its_environment() {
        use super::Answer;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let decls = sealed_decls(p);
        let global = GlobalMemo::default();
        let tp = param(p, DefId::from_raw(40), 0);
        let mut bounded = ParamEnv::default();
        bounded.push(tp, DefId::from_raw(3), TyList::EMPTY, vec![]);
        let plain = ParamEnv::default();
        let a = ask_row(p, &decls, &bounded, &global, on(3, tp));
        assert!(
            matches!(
                a,
                Answer::Holds {
                    evidence: super::Evidence::Bound { index: 0, .. },
                    ..
                }
            ),
            "{a:?}"
        );
        for tr in [2, 3, 4, 5, 6] {
            let a = ask_row(p, &decls, &plain, &global, on(tr, tp));
            assert!(matches!(a, Answer::Fails(_)), "trait {tr}: {a:?}");
        }
        let a = ask_row(p, &decls, &plain, &global, on(1, tp));
        assert_eq!(builtin_of(&a), Some(super::BuiltinImpl::Any));
        let v = InferTable::default().fresh(p, VarKind::General);
        let a = ask_row(p, &decls, &plain, &global, on(3, v));
        assert!(matches!(a, Answer::Stalled { .. }), "{a:?}");
        let a = ask_row(p, &decls, &plain, &global, on(1, v));
        assert_eq!(builtin_of(&a), Some(super::BuiltinImpl::Any));
    }

    /// The `Tuple` and `Structure` rows: every tuple is a `Tuple`; a tuple
    /// has the compiler's `Structure` (`annot.tuple.structure`, `crates/hd_mono/DESIGN.md`
    /// §13.6); no other concrete type has `Structure`, which only a
    /// template instance's environment gives (`annot.structure.generated`).
    #[test]
    fn tuple_holds_for_tuples_and_structure_for_tuples_or_through_the_environment() {
        let gp = InternPool::new();
        let p = gp.types();
        let decls = sealed_decls(p);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let unit = p.product(TyList::EMPTY, None);
        let a = ask_row(p, &decls, &env, &global, on(5, unit));
        assert_eq!(builtin_of(&a), Some(super::BuiltinImpl::Tuple));
        let a = ask_row(p, &decls, &env, &global, on(6, unit));
        assert_eq!(builtin_of(&a), Some(super::BuiltinImpl::Structure));
        for (tr, t) in [(5, Ty::I32), (6, Ty::I32)] {
            let a = ask_row(p, &decls, &env, &global, on(tr, t));
            assert!(matches!(a, super::Answer::Fails(_)), "{a:?}");
        }
    }

    /// The `Inspectable` row (`trait.inspectable.*`): primitives,
    /// declarations and collections with inspectable arguments, tuples of
    /// inspectable elements, counted references; trait values count as
    /// arguments only; function types, `never` and anything holding a local
    /// reference, a lifetime argument included, never. A failing argument
    /// fails with its own goal.
    #[test]
    fn inspectable_holds_per_argument_and_trait_values_only_as_arguments() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let decls = sealed_decls(p);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let id = DefId::from_raw;
        let list = |t| adt(p, id(50), &[t]);
        let dyn_show = p.bare_trait(id(30));
        let func = p.intern_ty(&TyData::Fn {
            params: TyList::EMPTY,
            result: Ty::I32,
            row: crate::pool::RowId::EMPTY,
            suspends: false,
            inputs: crate::pool::Inputs::Fixed,
            deps: crate::pool::FnDeps::NONE,
        });
        let tuple = |elems: &[Ty]| p.product(p.list(elems), None);
        let reference = |inner, counted| p.reference(inner, false, counted);
        // A struct or enum's lifetime argument is a local reference slot.
        let lifetime = reference(Ty::VOID, false);
        let view = adt(p, id(51), &[Ty::I32, lifetime]);
        let dyn_borrowing = p.intern_ty(&TyData::TraitValue {
            def: id(30),
            args: p.list(&[lifetime]),
            bindings: vec![],
        });
        let ask = |t| ask_row(p, &decls, &env, &global, on(4, t));
        for t in [
            Ty::I32,
            Ty::STRING,
            list(Ty::I32),
            list(dyn_show),
            tuple(&[Ty::I32, list(dyn_show)]),
            reference(Ty::STRING, true),
            reference(dyn_show, true),
        ] {
            assert_eq!(
                builtin_of(&ask(t)),
                Some(super::BuiltinImpl::Inspectable),
                "{:?}",
                p.get(t)
            );
        }
        for t in [
            dyn_show,
            func,
            Ty::NEVER,
            tuple(&[dyn_show]),
            list(Ty::NEVER),
            reference(Ty::STRING, false),
            reference(reference(Ty::STRING, false), true),
            tuple(&[Ty::I32, reference(Ty::I32, false)]),
            view,
            list(view),
            reference(dyn_borrowing, true),
        ] {
            assert!(matches!(ask(t), Answer::Fails(_)), "{:?}", p.get(t));
        }
        for (t, leaf) in [(list(list(func)), func), (list(view), lifetime)] {
            let Answer::Fails(info) = ask(t) else {
                panic!("{:?} is not inspectable", p.get(t));
            };
            assert_eq!(info.reason, super::FailReason::NotInspectable { arg: leaf });
            assert_eq!(info.leaf.self_ty, leaf, "the leaf is the failing argument");
        }
    }

    /// §9.3: a trait value satisfies its own trait with equal arguments
    /// and each supertrait, with trait-value evidence; no other trait.
    #[test]
    fn a_trait_value_satisfies_its_trait_and_supertraits() {
        use super::Answer;
        let gp = InternPool::new();
        let local = LocalPool::new();
        let p = Types::with_local(&gp, &local);
        let decls = sealed_decls(p);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let id = DefId::from_raw;
        let value = |def, args: &[Ty]| {
            p.intern_ty(&TyData::TraitValue {
                def,
                args: p.list(args),
                bindings: vec![],
            })
        };
        let fancy = value(id(31), &[]);
        for tr in [30, 31] {
            let a = ask_row(p, &decls, &env, &global, on(tr, fancy));
            assert!(
                matches!(
                    a,
                    Answer::Holds {
                        evidence: super::Evidence::TraitValue { trait_ },
                        ..
                    } if trait_ == id(31)
                ),
                "{a:?}"
            );
        }
        let a = ask_row(p, &decls, &env, &global, on(32, fancy));
        assert!(matches!(a, Answer::Fails(_)), "{a:?}");
        // `dyn Pick[i32]: Pick[i32]` holds, `Pick[bool]` does not, and a
        // bare variable learns the value's argument.
        let pick = |a: Ty| TraitRef {
            trait_: id(33),
            self_ty: value(id(33), &[Ty::I32]),
            args: p.list(&[a]),
        };
        let a = ask_row(p, &decls, &env, &global, pick(Ty::I32));
        assert!(matches!(a, Answer::Holds { .. }), "{a:?}");
        let a = ask_row(p, &decls, &env, &global, pick(Ty::BOOL));
        assert!(matches!(a, Answer::Fails(_)), "{a:?}");
        let v = InferTable::default().fresh(p, VarKind::General);
        let Answer::Holds { learned, .. } = ask_row(p, &decls, &env, &global, pick(v)) else {
            panic!("holds");
        };
        assert_eq!(learned.len(), 1);
        assert_eq!(learned[0].1, Ty::I32);
    }

    /// Codegen's `select` (§8.3) answers a sealed trait's goal with the
    /// compiler-supplied impl.
    #[test]
    fn select_returns_the_compiler_supplied_impl() {
        let gp = InternPool::new();
        let p = gp.types();
        let decls = sealed_decls(p);
        let env = ParamEnv::default();
        let global = GlobalMemo::default();
        let mut body = BodyMemo::default();
        let unit = TestUnit::new(p, None);
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let mut cx = SolveCx {
            pool: p,
            env: &env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls: &decls,
            body_memo: &mut body,
            global: &global,
        };
        let point = adt(p, DefId::from_raw(20), &[]);
        let s = TableSolver.select(&mut cx, ConcreteTraitRef(on(4, point)));
        assert_eq!(
            s.expect("selects"),
            super::Selection::Builtin(super::BuiltinImpl::Inspectable)
        );
        let error = TableSolver
            .select(&mut cx, ConcreteTraitRef(on(3, Ty::I32)))
            .expect_err("i32 is no AnyRef");
        assert!(error.bug, "a failed checked selection is a compiler bug");
        assert!(!error.out_of_fuel);
        assert_eq!(
            format!("{error}\n"),
            include_str!("../tests/baselines/missing-implementation.error")
        );
        assert!(!error.what.contains("CanonGoal"));
        assert!(!error.what.contains("FailInfo"));
    }

    /// A tuple template's member steps, for the tests below.
    struct TestPlans(DefId, std::sync::Arc<[super::MemberStep]>);

    impl super::TuplePlans for TestPlans {
        fn tuple_plan(&self, template: DefId) -> Option<std::sync::Arc<[super::MemberStep]>> {
            (template == self.0).then(|| std::sync::Arc::clone(&self.1))
        }
    }

    struct RejectPlans;

    impl super::TuplePlans for RejectPlans {
        fn tuple_plan(&self, _: DefId) -> Option<std::sync::Arc<[super::MemberStep]>> {
            panic!("ordinary impl rows must not query template plans")
        }
    }

    #[test]
    fn an_ordinary_impl_row_does_not_query_template_plans() {
        use super::{ImplView, Impls, OwnerMap, UniverseImpls};
        use hd_intern::PathTable;

        let gp = InternPool::new();
        let p = gp.types();
        let mut t = ImplTable::default();
        push_row(
            &mut t,
            p,
            (DefId::from_raw(1), DefId::from_raw(2)),
            Ty::I32,
            TyList::EMPTY,
            (0, vec![]),
        );
        let paths = PathTable::new();
        let owners = OwnerMap::default();
        let extra = UniverseImpls::default();
        let (universe, _) = ImplUniverses::default().intern(&[]);
        let arity = |_: DefId| 0;
        let provider = RejectPlans;
        let view = ImplView {
            paths: &paths,
            owners: &owners,
            own: None,
            units: &(),
            universe,
            extra: &extra,
            arity: &arity,
            hidden: crate::lookup::Unseen::default(),
            plans: Some(&provider),
        };

        assert!(super::row_goals(p, Impls::Owned(&view), &t, 0, &[Ty::I32]).is_empty());
    }

    /// The paths and owners of the tuple-template tests: `Hash`, `List`,
    /// the `List` impl and the tuple template, all in unit 0.
    struct TupleWorld {
        paths: hd_intern::PathTable,
        owners: super::OwnerMap,
        hash: DefId,
        list: DefId,
        list_impl: DefId,
        template: DefId,
    }

    fn tuple_world() -> TupleWorld {
        use hd_base::PathId;
        use hd_intern::{PathKind, PathTable};
        let paths = PathTable::new();
        let pkg = paths.intern(PathId::NONE, PathKind::Package, "pkg");
        let base = paths.intern(pkg, PathKind::Module, "base");
        let mut owners = super::OwnerMap::default();
        owners.insert(base, UnitId::from_raw(0));
        let item = |name: &str| DefId::from_raw(paths.intern(base, PathKind::Item, name).raw());
        let (hash, list, list_impl, template) = (
            item("Hash"),
            item("List"),
            item("impl List"),
            item("impl Tuple"),
        );
        TupleWorld {
            paths,
            owners,
            hash,
            list,
            list_impl,
            template,
        }
    }

    /// Over `w`: row 0 `impl Hash for i32`, row 1 `impl Hash for string`,
    /// row 2 `impl[T < Hash] Hash for List[T]` and row 3 the tuple
    /// template `impl[T < Tuple] Hash for T by Structure`, whose walker
    /// asks `F < Hash` of each element and, through `rest`, of a rest
    /// element's items (`walks_rest`) or else of its list. Solves `goal`
    /// under `env` through owner lookup, with the template's plan unless
    /// `plans` is false.
    fn tuple_ask(
        p: Types<'_>,
        w: &TupleWorld,
        (walks_rest, plans): (bool, bool),
        env: &ParamEnv,
        goal: &Goal,
    ) -> super::Answer {
        use super::{ImplView, Impls, MemberOn, MemberStep, UnitImpls, UniverseImpls};
        let mut t = ImplTable::default();
        for (i, self_ty) in [Ty::I32, Ty::STRING].into_iter().enumerate() {
            push_row(
                &mut t,
                p,
                (w.hash, DefId::from_raw(70 + u32::try_from(i).expect("row"))),
                self_ty,
                TyList::EMPTY,
                (0, vec![]),
            );
        }
        push_row(
            &mut t,
            p,
            (w.hash, w.list_impl),
            adt(p, w.list, &[param(p, w.list_impl, 0)]),
            TyList::EMPTY,
            (1, bound(0, w.hash)),
        );
        push_row(
            &mut t,
            p,
            (w.hash, w.template),
            param(p, w.template, 0),
            TyList::EMPTY,
            (1, vec![]),
        );
        t.head_key[3] = HeadKey::TupleAny;
        t.origin[3] = ImplOrigin::TupleTemplate;
        t.index();
        let fi = UnitImpls::new(UnitId::from_raw(0), t, p, &w.paths, &w.owners);
        let units = [(0, &fi)];
        let extra = UniverseImpls::default();
        let arity = |_: DefId| 0;
        let step = |on| MemberStep {
            on,
            trait_: w.hash,
            args: TyList::EMPTY,
        };
        let rest = if walks_rest {
            MemberOn::RestItem
        } else {
            MemberOn::RestList
        };
        let provider = TestPlans(
            w.template,
            std::sync::Arc::from(vec![step(MemberOn::Elements), step(rest)]),
        );
        let (universe, _) = ImplUniverses::default().intern(&[]);
        let view = ImplView {
            paths: &w.paths,
            owners: &w.owners,
            own: None,
            units: &units,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: crate::lookup::Unseen::default(),
            plans: plans.then_some(&provider as &dyn super::TuplePlans),
        };
        let global = GlobalMemo::default();
        let mut body = BodyMemo::default();
        let mut cx = SolveCx {
            pool: p,
            env,
            universe,
            impls: Impls::Owned(&view),
            decls: &TestDecls::default(),
            body_memo: &mut body,
            global: &global,
        };
        TableSolver
            .solve(&mut cx, goal, &mut Fuel::new(100))
            .expect("solves")
    }

    fn tuple(p: Types<'_>, elems: &[Ty], rest: Option<Ty>) -> Ty {
        p.product(p.list(elems), rest)
    }

    /// §3.9, `annot.template.tuple.implements` and `.unmet`: a tuple
    /// implements the trait through its tuple template exactly when every
    /// element meets the walker's bound, nested tuples through the same
    /// template; a failing element fails the goal, with the template in
    /// its chain, and is no error by itself.
    #[test]
    fn a_tuple_template_holds_exactly_when_every_element_meets_the_walker_bound() {
        use super::{Answer, Evidence, FailReason, ImplOrigin};
        let gp = InternPool::new();
        let p = gp.types();
        let w = tuple_world();
        let hash = w.hash;
        let f64_ty = p.intern_ty(&TyData::Prim(Prim::F64));
        let env = ParamEnv::default();
        let holds = |self_ty| {
            let goal = implements(TraitRef {
                trait_: hash,
                self_ty,
                args: TyList::EMPTY,
            });
            tuple_ask(p, &w, (true, true), &env, &goal)
        };
        let pair = tuple(p, &[Ty::I32, Ty::STRING], None);
        match holds(pair) {
            Answer::Holds {
                evidence: Evidence::Impl { row, args },
                ..
            } => {
                assert_eq!(row.row, 3, "the tuple template");
                assert_eq!(p.list_items(args), [pair], "its `T` is the tuple");
            }
            other => panic!("expected the template: {other:?}"),
        }
        let unhashable = tuple(p, &[Ty::I32, f64_ty], None);
        match holds(unhashable) {
            Answer::Fails(info) => {
                assert_eq!(info.reason, FailReason::NoImpl);
                assert_eq!(info.leaf.self_ty, f64_ty, "the element is the leaf");
                assert_eq!(info.chain.len(), 1);
                assert_eq!(info.chain[0].origin, ImplOrigin::TupleTemplate);
            }
            other => panic!("expected a failure: {other:?}"),
        }
        assert!(matches!(
            holds(tuple(p, &[pair, Ty::I32], None)),
            Answer::Holds { .. }
        ));
        match holds(tuple(p, &[Ty::I32, unhashable], None)) {
            Answer::Fails(info) => {
                assert_eq!(info.leaf.self_ty, f64_ty, "the nested element");
                assert_eq!(info.chain.len(), 2, "both tuples' templates");
            }
            other => panic!("expected a failure: {other:?}"),
        }
        assert!(matches!(holds(tuple(p, &[], None)), Answer::Holds { .. }));
    }

    /// `annot.walker.obligation.rest`: a walker that implements `rest`
    /// asks its bound of a rest element's items; one that does not asks
    /// `member`'s of the rest element's list.
    #[test]
    fn a_rest_element_meets_the_bound_through_its_items_or_its_list() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let w = tuple_world();
        let (hash, list) = (w.hash, w.list);
        let f64_ty = p.intern_ty(&TyData::Prim(Prim::F64));
        let env = ParamEnv::default();
        let ask = |walks_rest, self_ty| {
            let goal = implements(TraitRef {
                trait_: hash,
                self_ty,
                args: TyList::EMPTY,
            });
            tuple_ask(p, &w, (walks_rest, true), &env, &goal)
        };
        let ints = tuple(p, &[Ty::I32], Some(adt(p, list, &[Ty::I32])));
        let floats = tuple(p, &[Ty::I32], Some(adt(p, list, &[f64_ty])));
        for walks_rest in [true, false] {
            assert!(matches!(ask(walks_rest, ints), Answer::Holds { .. }));
            match ask(walks_rest, floats) {
                Answer::Fails(info) => {
                    // Through `rest` the item fails at once; through
                    // `member` the list's impl asks the item one level on.
                    let chain = if walks_rest { 1 } else { 2 };
                    assert_eq!(info.leaf.self_ty, f64_ty);
                    assert_eq!(info.chain.len(), chain);
                }
                other => panic!("expected a failure: {other:?}"),
            }
        }
    }

    /// A generic element is answered through the environment: `(T, i32)`
    /// holds under `T < Hash` and fails without it.
    #[test]
    fn a_generic_element_is_answered_through_the_environment() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let w = tuple_world();
        let hash = w.hash;
        let tp = param(p, DefId::from_raw(99), 0);
        let goal = implements(TraitRef {
            trait_: hash,
            self_ty: tuple(p, &[tp, Ty::I32], None),
            args: TyList::EMPTY,
        });
        let mut bounded = ParamEnv::default();
        bounded.push(tp, hash, TyList::EMPTY, vec![]);
        assert!(matches!(
            tuple_ask(p, &w, (true, true), &bounded, &goal),
            Answer::Holds { .. }
        ));
        assert!(matches!(
            tuple_ask(p, &w, (true, true), &ParamEnv::default(), &goal),
            Answer::Fails(_)
        ));
    }

    /// `Instantiations` (§6.5) keeps the tuple template as a candidate
    /// only for a tuple whose elements meet its member steps; a context
    /// with no plan for the template asks none.
    #[test]
    fn instantiations_drop_a_tuple_template_whose_elements_fail() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let w = tuple_world();
        let hash = w.hash;
        let f64_ty = p.intern_ty(&TyData::Prim(Prim::F64));
        let env = ParamEnv::default();
        let cands = |self_ty, plans| {
            let goal = Goal::Instantiations {
                self_ty,
                trait_: hash,
            };
            match tuple_ask(p, &w, (true, plans), &env, &goal) {
                Answer::Candidates(c) => c.len(),
                Answer::Fails(_) => 0,
                other => panic!("expected candidates: {other:?}"),
            }
        };
        assert_eq!(cands(tuple(p, &[Ty::I32, Ty::STRING], None), true), 1);
        assert_eq!(cands(tuple(p, &[Ty::I32, f64_ty], None), true), 0);
        assert_eq!(cands(tuple(p, &[Ty::I32, f64_ty], None), false), 1);
    }

    /// Template goals put the member for [`super::MEMBER_PARAM`] and the
    /// concrete tuple or union for `T` in the step arguments.
    #[test]
    fn member_steps_substitute_the_member_and_the_anonymous_target() {
        use super::{MEMBER_PARAM, MemberOn, MemberStep, positional_goals};
        let gp = InternPool::new();
        let p = gp.types();
        let (template, tr) = (DefId::from_raw(7), DefId::from_raw(8));
        let step = MemberStep {
            on: MemberOn::Elements,
            trait_: tr,
            args: p.list(&[param(p, template, MEMBER_PARAM), param(p, template, 0)]),
        };
        let pair = tuple(p, &[Ty::I32, Ty::STRING], None);
        let goals = positional_goals(p, template, std::slice::from_ref(&step), pair, 1);
        let got: Vec<(u16, Ty, Vec<Ty>)> = goals
            .iter()
            .map(|(i, g)| (*i, g.self_ty, p.list_items(g.args).to_vec()))
            .collect();
        assert_eq!(
            got,
            [
                (1, Ty::I32, vec![Ty::I32, pair]),
                (2, Ty::STRING, vec![Ty::STRING, pair])
            ]
        );
        assert!(positional_goals(p, template, &[], Ty::I32, 0).is_empty());
        let union = p.intern_ty(&TyData::sum(p.list(&[Ty::I32, Ty::STRING])));
        let goals = positional_goals(p, template, &[step], union, 3);
        assert_eq!(goals[0].0, 3);
        assert_eq!(goals[0].1.self_ty, Ty::I32);
        assert_eq!(p.list_items(goals[0].1.args), [Ty::I32, union]);
        assert_eq!(goals[1].1.self_ty, Ty::STRING);
    }

    #[test]
    fn answer_boundary_warm_proof_dags_obey_the_cold_fuel_cutoff() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let (table, [show, _, boxed, _]) = show_table(p);
        let goal = implements(TraitRef {
            trait_: show,
            self_ty: boxes(p, boxed, 2),
            args: TyList::EMPTY,
        });
        let env = ParamEnv::default();
        let warm = GlobalMemo::default();
        let mut seed_fuel = Fuel::new(100);
        let mut seed_body = BodyMemo::default();
        assert!(matches!(
            solve_body(
                p,
                &table,
                &env,
                (&warm, &mut seed_body, &mut seed_fuel),
                &goal
            ),
            Answer::Holds { .. }
        ));
        let needed = seed_fuel.spent();
        for budget in 0..=needed {
            let cold = GlobalMemo::default();
            let mut cold_body = BodyMemo::default();
            let mut warm_body = BodyMemo::default();
            let mut cold_fuel = Fuel::new(budget);
            let mut warm_fuel = Fuel::new(budget);
            let a = solve_body(
                p,
                &table,
                &env,
                (&cold, &mut cold_body, &mut cold_fuel),
                &goal,
            );
            let b = solve_body(
                p,
                &table,
                &env,
                (&warm, &mut warm_body, &mut warm_fuel),
                &goal,
            );
            assert_eq!(a, b, "budget {budget}: memoization changes no answer");
            assert_eq!(
                cold_fuel.spent(),
                warm_fuel.spent(),
                "budget {budget}: memoization changes no charge"
            );
            if budget < needed {
                assert_eq!(a, Answer::OutOfFuel);
            } else {
                assert!(matches!(a, Answer::Holds { .. }));
            }
        }
    }

    #[test]
    fn answer_boundary_exhausted_instantiations_do_not_poison_the_next_body() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
        let (table, [pick, _, _, family, ..]) = pick_table(p);
        let goal = Goal::Instantiations {
            self_ty: adt(p, family, &[]),
            trait_: pick,
        };
        let (global, env) = (GlobalMemo::default(), ParamEnv::default());
        let exhausted = solve_body(
            p,
            &table,
            &env,
            (&global, &mut BodyMemo::default(), &mut Fuel::new(0)),
            &goal,
        );
        assert_eq!(exhausted, Answer::OutOfFuel);
        let fresh = solve_body(
            p,
            &table,
            &env,
            (&global, &mut BodyMemo::default(), &mut Fuel::new(100)),
            &goal,
        );
        assert_eq!(fresh, ask(p, &table, &goal));
        assert!(matches!(fresh, Answer::Candidates(ref candidates) if candidates.len() == 2));
    }

    #[test]
    fn answer_boundary_poison_propagates_through_instantiations_and_methods() {
        use super::{Answer, Evidence};
        let gp = InternPool::new();
        let p = gp.types();
        let (table, [pick, show, ..]) = pick_table(p);
        let expected = Answer::Holds {
            obligations: RegionObligations::default(),
            evidence: Evidence::Poison,
            learned: vec![],
        };
        assert_eq!(
            ask(
                p,
                &table,
                &Goal::Instantiations {
                    self_ty: Ty::POISON,
                    trait_: pick,
                }
            ),
            expected
        );
        assert_eq!(
            ask(
                p,
                &table,
                &Goal::Methods {
                    receiver: Ty::POISON,
                    name: hd_base::Symbol::from_raw(0),
                    traits: vec![pick, show]
                }
            ),
            expected
        );
    }

    #[test]
    fn answer_boundary_methods_keep_the_receivers_stalled_variable() {
        use super::Answer;
        let (gp, local) = (InternPool::new(), LocalPool::new());
        let p = Types::with_local(&gp, &local);
        let (table, [pick, show, ..]) = pick_table(p);
        let variable = InferTable::default().fresh(p, VarKind::General);
        let direct = ask(
            p,
            &table,
            &Goal::Instantiations {
                self_ty: variable,
                trait_: pick,
            },
        );
        let methods = ask(
            p,
            &table,
            &Goal::Methods {
                receiver: variable,
                name: hd_base::Symbol::from_raw(0),
                traits: vec![pick, show],
            },
        );
        assert_eq!(methods, direct);
        assert!(matches!(methods, Answer::Stalled { ref on, .. } if on.len() == 1));
    }

    #[test]
    fn coverage_2441_function_and_closure_traits_reject_mismatched_input_result_and_row() {
        use super::{Answer, FailReason};
        let gp = InternPool::new();
        let p = gp.types();
        let f = p.intern_ty(&TyData::Fn {
            params: p.list(&[Ty::I32]),
            result: Ty::BOOL,
            row: crate::RowId::EMPTY,
            suspends: false,
            inputs: crate::Inputs::Fixed,
            deps: crate::FnDeps::NONE,
        });
        let input = tuple(p, &[Ty::I32], None);
        let empty_row = p.intern_ty(&TyData::Row(crate::RowId::EMPTY));
        let wrong_row = p.intern_ty(&TyData::Row(p.row(&RowData {
            keys: vec![p.bare_trait(DefId::from_raw(103))],
            params: vec![],
        })));
        let decls = TestDecls {
            sealed: super::SealedTraits {
                fn_trait: DefId::from_raw(101),
                fn_mut_trait: DefId::from_raw(102),
                ..Default::default()
            },
            ..Default::default()
        };
        let table = ImplTable::default();
        let unit = TestUnit::new(p, Some(&table));
        let units = [(0, &unit.impls)];
        let view = unit.view(&units);
        let (env, global, mut body) = (
            ParamEnv::default(),
            GlobalMemo::default(),
            BodyMemo::default(),
        );
        let mut cx = SolveCx {
            pool: p,
            env: &env,
            universe: view.universe,
            impls: super::Impls::Owned(&view),
            decls: &decls,
            body_memo: &mut body,
            global: &global,
        };
        let closure = |writes| {
            p.intern_ty(&TyData::Closure {
                item: DefId::from_raw(104),
                sub: 0,
                args: TyList::EMPTY,
                sig: f,
                captures: p.list(&[Ty::I32]),
                writes,
            })
        };
        for (self_ty, writes) in [(f, false), (closure(false), false), (closure(true), true)] {
            for trait_ in [decls.sealed.fn_trait, decls.sealed.fn_mut_trait] {
                let solve = |cx: &mut SolveCx<'_>, args: &[Ty]| {
                    TableSolver
                        .solve(
                            cx,
                            &implements(TraitRef {
                                trait_,
                                self_ty,
                                args: p.list(args),
                            }),
                            &mut Fuel::new(100),
                        )
                        .expect("function trait query")
                };
                let answer = solve(&mut cx, &[input, Ty::BOOL, empty_row]);
                if writes && trait_ == decls.sealed.fn_trait {
                    assert!(
                        matches!(answer, Answer::Fails(ref info) if info.reason == FailReason::NoImpl)
                    );
                } else {
                    assert!(matches!(answer, Answer::Holds { .. }));
                }
                for args in [
                    [tuple(p, &[Ty::STRING], None), Ty::BOOL, empty_row],
                    [input, Ty::STRING, empty_row],
                    [input, Ty::BOOL, wrong_row],
                ] {
                    assert!(
                        matches!(solve(&mut cx, &args), Answer::Fails(ref info) if info.reason == FailReason::NoImpl)
                    );
                }
            }
        }
    }

    #[test]
    fn answer_boundary_missing_supertrait_binding_returns_no_supplier_group() {
        let gp = InternPool::new();
        let p = gp.types();
        let global = GlobalMemo::default();
        let instance = (DefId::from_raw(200), TyList::EMPTY);
        let binding = (DefId::from_raw(201), Ty::I32);
        let missing = (DefId::from_raw(202), Ty::STRING);
        let key = p.intern_ty(&TyData::TraitValue {
            def: instance.0,
            args: instance.1,
            bindings: vec![binding],
        });
        global.supertrait_key_index(key, p, || [(instance, vec![key])].into_iter().collect());
        global.with_supertrait_key_suppliers(instance, &[binding], |groups| {
            assert_eq!(groups.len(), 1);
        });
        for bindings in [
            vec![missing],
            vec![binding, missing],
            vec![missing, binding],
        ] {
            global.with_supertrait_key_suppliers(instance, &bindings, |groups| {
                assert!(groups.is_empty());
            });
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/region_transport.rs"]
mod region_transport_tests;
