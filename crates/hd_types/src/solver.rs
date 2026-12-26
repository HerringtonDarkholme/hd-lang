//! The trait solver's types and entry points (`crates/hd_check/DESIGN.md` (trait solver) §1.3, §2,
//! §3, §6, §7, §8, §10, §12). The goal, candidate, memo, evidence and
//! failure records are real definitions; `select` is the
//! table solver: impl heads matched with their bound plans, over canonical
//! goals memoized per body and per run (§7: heights, cycles, fuel charged
//! per proof node). The collector (`hd_mono`) and the ownership driver ask
//! it about concrete types; checking, with its inference variables, runs in
//! hd (`selfhost/src/check`).

use crate::ANON_SUM;
use crate::AdtId;
use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::{AppendVec, DefId, Fuel, InferVar, ModuleId, NotImplemented, Stage, StageResult};

pub use crate::lookup::{Impls, OWN_TABLE, OwnerMap, UnitImpls, UniverseImpls, unit_table};
pub(crate) use crate::lookup::{UniverseReads, open_arg};
use crate::pool::{Inputs, ParamRef, Prim, Ty, TyData, TyList, Types};
pub(crate) use crate::sealed::CopyDecl;
pub use crate::sealed::Declarations;
use crate::sealed::Row;
pub use crate::sealed::{SealedTraits, TypeDecl};

/// Deferred static requirements of a successful proof. Impl edges retain
/// positions through their selected row and plan step, not type equality.
#[derive(Clone, Default)]
pub(crate) struct RegionObligations(Option<std::sync::Arc<RegionProof>>);

struct RegionProof {
    row: Option<ImplRef>,
    args: TyList,
    steps: Vec<(u16, RegionObligations)>,
    flags: u8,
}

impl RegionObligations {
    #[must_use]
    pub(crate) fn key(&self) -> usize {
        self.0
            .as_ref()
            .map_or(0, |p| std::sync::Arc::as_ptr(p) as usize)
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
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

/// A canonical goal (§2.2): variables numbered as placeholders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CanonGoal {
    pub n_vars: u32,
    pub trait_: DefId,
    pub self_ty: Ty,
    pub args: TyList,
}

/// Maps placeholders back to the asking body's variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CanonVars {
    pub map: Vec<InferVar>,
}

/// An interned elaborated environment (§2.3); `EMPTY` names no parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct EnvKey(pub u32);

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
    /// The projections whose bounds are elaborated, in order, each with
    /// the clause count once it was: truncating below that count drops
    /// the record with the clauses.
    elaborated: Vec<(Ty, u32)>,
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
    /// How many clauses the environment holds.
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.clause_self.len()
    }

    /// The environment's key, if every clause is keyed: `None` after a
    /// change until [`Self::renew_key`].
    #[must_use]
    pub(crate) fn key(&self) -> Option<EnvKey> {
        (self.keys.len() == self.len()).then(|| self.keys.last().copied().unwrap_or(EnvKey::EMPTY))
    }

    /// The indices of the clauses on `self_ty`, in order.
    #[must_use]
    pub(crate) fn clauses_of(&self, self_ty: Ty) -> &[u32] {
        self.by_self.get(&self_ty).map_or(&[], Vec::as_slice)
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
    pub(crate) fn code(self) -> u64 {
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
pub(crate) const MEMBER_PARAM: u16 = u16::MAX;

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
pub(crate) fn positional_goals(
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
pub(crate) fn apply_binds(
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
    }

    /// Whether the table has a row a goal of a head key with `codes` may
    /// take ([`key_codes`]): one probe per key code.
    #[must_use]
    pub fn has_rows_at(&self, codes: [Option<u64>; 3]) -> bool {
        has_rows_at(&self.traits_by_key, codes)
    }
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
    pub(crate) fn candidates(&self, trait_: DefId, key: HeadKey) -> Rows<'_> {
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
pub(crate) enum Rows<'a> {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum MemoKind {
    Holds,
    Fails,
    Stalled,
    Overflow,
    AtLeast,
}

/// A memo entry (§7.1), 8 bytes; child slots live in its `MemoRecord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct MemoEntry {
    pub answer: u32,
    pub height: u8,
    pub kind: MemoKind,
    pub heads: u16,
}
const _: () = assert!(core::mem::size_of::<MemoEntry>() == 8);

/// The memo key: the canonical goal plus what its scope adds (§7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MemoKey {
    pub goal: CanonGoal,
    pub env: EnvKey,
    pub universe: Option<ImplUniverseId>,
}

impl MemoKey {
    /// The universe part of a goal's key (§2.2, §3.2): a goal with an open
    /// trait argument or a projection to normalize may read the candidate
    /// directory, so its answer depends on the asking context's universe.
    /// Other goals key without it.
    #[must_use]
    pub(crate) fn universe_for(
        pool: Types<'_>,
        args: TyList,
        universe: ImplUniverseId,
    ) -> Option<ImplUniverseId> {
        let reads =
            (pool.list_items(args).iter()).any(|a| open_arg(pool, *a) || pool.has_assoc(*a));
        reads.then_some(universe)
    }

    /// A canonical goal's key in a context (§7.1).
    #[must_use]
    pub fn new(pool: Types<'_>, goal: CanonGoal, env: EnvKey, universe: ImplUniverseId) -> MemoKey {
        MemoKey {
            goal,
            env,
            universe: Self::universe_for(pool, goal.args, universe),
        }
    }
}

/// A memo slot: a global entry index, or a body entry index with this bit
/// set (§7.1 "Children are entry indices").
pub(crate) const BODY_ENTRY: u32 = 1 << 31;

/// Levels a goal asked at depth 1 may use: depths 1 to 64 (§7.2, §7.3).
const LEVELS: u32 = 65;

/// The height of a cycle: no depth suffices (§7.3 point 4).
const CYCLE: u8 = u8::MAX;

/// An answer over placeholders and global types (§7.1 "Remapping"): what
/// a memo entry stores. It names no body-local type or variable, so a
/// trial's rollback cannot leave it dangling. `OutOfFuel` is never stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CanonAnswer {
    Holds {
        obligations: RegionObligations,
        evidence: Evidence,
        learned: Vec<(u32, Ty)>,
    },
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
pub(crate) struct MemoRecord {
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
    pub(crate) fn global_key(&self, universe: ImplUniverseId) -> MemoKey {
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
    hits: AtomicU64,
    misses: AtomicU64,
}

impl GlobalMemo {
    fn shard(&self, k: &MemoKey) -> &Mutex<HashMap<MemoKey, u32>> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        k.hash(&mut h);
        &self.shards[usize::from(h.finish().to_le_bytes()[0] & 0x0F)]
    }

    /// The entry published for `k`.
    #[must_use]
    pub(crate) fn lookup(&self, k: &MemoKey) -> Option<u32> {
        self.shard(k)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(k)
            .copied()
    }

    #[must_use]
    pub(crate) fn entry(&self, i: u32) -> MemoEntry {
        *self.entries.get(i).expect("memo entry")
    }

    #[must_use]
    pub(crate) fn record(&self, i: u32) -> &MemoRecord {
        self.records.get(self.entry(i).answer).expect("memo record")
    }

    /// Publishes an entry computed in `universe` under its global key and
    /// returns the index that holds that key: the first writer wins. Two
    /// writers of one key computed one answer (rule TS-1); debug builds
    /// check it.
    pub(crate) fn publish(
        &self,
        rec: MemoRecord,
        mut e: MemoEntry,
        universe: ImplUniverseId,
    ) -> u32 {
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
    pub(crate) fn env_key(&self, env: &ParamEnv) -> EnvKey {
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
}

impl BodyMemo {
    /// The body's own entries (not the global ones it used).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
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
pub(crate) enum Evidence {
    Impl { row: ImplRef, args: TyList },
    Bound { param: ParamRef, index: u16 },
    TraitValue { trait_: DefId },
    Builtin(BuiltinImpl),
    Poison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChainStep {
    pub impl_row: ImplRef,
    pub step: u16,
    pub origin: ImplOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FailReason {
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
pub(crate) struct FailInfo<V = InferVar> {
    pub leaf: CanonGoal,
    pub chain: Vec<ChainStep>,
    pub reason: FailReason,
    /// Values fixed by a uniquely committed head, independent of its bounds.
    pub learned: Vec<(V, Ty)>,
}

/// A solver answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Holds {
        obligations: RegionObligations,
        evidence: Evidence,
        learned: Vec<(InferVar, Ty)>,
    },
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
pub(crate) fn canonicalize(
    pool: Types<'_>,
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
pub(crate) type CanonMemo = HashMap<Ty, (Ty, Box<[InferVar]>)>;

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
            CanonAnswer::Holds { .. } => MemoKind::Holds,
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
/// alone.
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
/// open where a head needs structure stalls.
#[derive(Default)]
pub struct TableSolver;

/// The impl arguments a head match bound, then the plan's bound steps
/// substituted with them, each with its step index in the plan.
#[must_use]
pub(crate) fn plan_goals(
    pool: Types<'_>,
    t: &ImplTable,
    row: usize,
    args: &[Ty],
) -> Vec<(u16, TraitRef)> {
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
pub(crate) fn row_goals(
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
    fn goal(&mut self, tref: TraitRef, depth: u32, root: bool, memo: bool) -> StageResult<Outcome> {
        let pool = self.cx.pool;
        // A goal past the placeholders, which no pool holds, answers as one
        // past the depth cut.
        let Some((cg, vars)) = canonicalize(pool, tref, Some(&mut self.cx.body_memo.canon)) else {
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
                && cg.trait_ == self.cx.decls.sealed().clone
                && self.structural.last().is_some_and(|&i| i >= start)
                && self.stack[start..]
                    .iter()
                    .all(|k| k.goal.trait_ == cg.trait_)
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
        let r = self.implements(&key, cg, tref, depth, root);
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
            let o = self.goal(sub, depth + 1, false, true)?;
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
            let o = self.goal(sub, depth + 1, false, true)?;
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

impl Solver for TableSolver {
    fn select(&self, cx: &mut SolveCx<'_>, tref: ConcreteTraitRef) -> StageResult<Selection> {
        let mut fuel = Fuel::new(Fuel::BODY_DEFAULT);
        let mut s = Search::new(cx, &mut fuel);
        match s.goal(tref.0, 0, true, true)?.answer {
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
#[must_use]
pub fn has_rows_at(rows: &HashMap<u64, Vec<DefId>>, codes: [Option<u64>; 3]) -> bool {
    codes.into_iter().flatten().any(|c| rows.contains_key(&c))
}

#[cfg(test)]
mod tests {
    use crate::AdtId;

    /// The answer to whether `tref` holds, as [`Solver::select`] asks it.
    fn solve(
        cx: &mut SolveCx<'_>,
        tref: TraitRef,
        fuel: &mut Fuel,
    ) -> hd_base::StageResult<super::Answer> {
        Ok(super::Search::new(cx, fuel)
            .goal(tref, 1, true, true)?
            .answer)
    }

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

    use super::{
        BodyMemo, ConcreteTraitRef, GlobalMemo, HeadKey, ImplOrigin, ImplTable, ImplUniverses, M,
        MemoKey, MemoKind, ParamEnv, SolveCx, Solver, TableSolver, TraitRef, canonicalize,
        match_ty,
    };

    use crate::pool::{InternPool, Prim, RowData, Ty, TyData, TyList, Types};
    use hd_base::{DefId, Fuel, ModuleId, UnitId};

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

        fn view<'a>(
            &'a self,
            units: &'a dyn crate::lookup::UnitContext,
        ) -> crate::lookup::ImplView<'a> {
            crate::lookup::ImplView {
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
        let goal = tref;
        let a = solve(&mut cx, goal, &mut Fuel::new(10)).expect("holds");
        assert!(matches!(a, super::Answer::Holds { .. }));
        assert!(TableSolver.select(&mut cx, ConcreteTraitRef(tref)).is_ok());
        let (cg, _) = canonicalize(p, tref, None).expect("within the placeholders");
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
        let goal = tref;
        solve(&mut cx, goal, &mut Fuel::new(100)).expect("solves")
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
            canonicalize(p, leaf, None)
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

    /// One body of a memo test over the module's own table: its pool, memo
    /// and fuel, and the run's shared global memo.
    fn solve_body(
        p: Types<'_>,
        t: &ImplTable,
        env: &ParamEnv,
        (global, body, fuel): (&GlobalMemo, &mut BodyMemo, &mut Fuel),
        goal: TraitRef,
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
        solve(&mut cx, goal, fuel).expect("solves")
    }

    fn implements(tref: TraitRef) -> TraitRef {
        tref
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

    /// One body asking ground goals, each answer checked against a fresh
    /// solve; returns the fuel it spent.
    fn memo_body(gp: &InternPool, t: &ImplTable, global: &GlobalMemo) -> u64 {
        let [show, pick, boxed, money] = [20, 21, 22, 23].map(DefId::from_raw);
        let p = gp.types();
        let show_of = |self_ty| TraitRef {
            trait_: show,
            self_ty,
            args: TyList::EMPTY,
        };
        let goals = [
            show_of(boxes(p, boxed, 2)),
            show_of(boxes(p, boxed, 1)),
            show_of(adt(p, boxed, &[Ty::STRING])),
            TraitRef {
                trait_: pick,
                self_ty: adt(p, money, &[]),
                args: p.list(&[Ty::I32]),
            },
            show_of(boxes(p, boxed, 2)),
        ];
        let env = ParamEnv::default();
        let mut body = BodyMemo::default();
        let mut fuel = Fuel::new(1000);
        for g in goals {
            let cx = (global, &mut body, &mut fuel);
            let a = solve_body(p, t, &env, cx, implements(g));
            assert_eq!(a, solve_in(p, t, g), "{g:?}");
        }
        fuel.spent()
    }

    /// §14.2 memo invariance: a hit, from the body's memo or from another
    /// body's global entry, answers as a fresh solve. Goals are shared across bodies
    /// and threads; a warm memo charges a body the fuel a cold one does
    /// (rule TS-5).
    #[test]
    fn a_memo_hit_answers_as_a_fresh_solve() {
        let gp = InternPool::new();
        let (t, _) = show_table(gp.types());
        let global = GlobalMemo::default();
        let cold = memo_body(&gp, &t, &global);
        let stats = |hits, misses| super::MemoStats { hits, misses };
        assert_eq!(global.stats(), stats(2, 6));
        assert_eq!(
            memo_body(&gp, &t, &global),
            cold,
            "fuel does not see the memo"
        );
        // The second body found every goal in the global memo and computed
        // none again.
        assert_eq!(global.stats(), stats(7, 6));
        let shared = GlobalMemo::default();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| assert_eq!(memo_body(&gp, &t, &shared), cold));
            }
        });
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
        let answer = solve(&mut cx, implements(tref), &mut fuel).expect("solves");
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
            let (cg, _) = canonicalize(p, on(2, t), None).expect("within the placeholders");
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
        goal: TraitRef,
    ) -> super::Answer {
        use super::{Impls, MemberOn, MemberStep, UnitImpls, UniverseImpls};
        use crate::lookup::ImplView;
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
        solve(&mut cx, goal, &mut Fuel::new(100)).expect("solves")
    }

    fn tuple(p: Types<'_>, elems: &[Ty], rest: Option<Ty>) -> Ty {
        p.product(p.list(elems), rest)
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

    /// §3.2's debug check: a goal whose arguments are all known keys
    /// without a universe, so a frame of it that reads the directory (here
    /// through a `Bind` step whose projection leaves the trait's argument
    /// implicit) is an internal error, not a silently shared answer.
    #[test]
    fn a_directory_read_under_a_key_without_a_universe_is_an_internal_error() {
        use super::{Impls, MemoKey, OwnerMap, PlanStep, UnitImpls, UniverseImpls};
        use crate::lookup::ImplView;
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
            MemoKey::universe_for(g, tref.args, universe),
            None,
            "known arguments key without a universe"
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
        let goal = tref;
        let err = solve(&mut cx, goal, &mut Fuel::new(100)).expect_err("internal error");
        assert!(err.bug, "{}", err.what);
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
        let a = solve_body(g, &t, &env, (&global, &mut body, &mut fuel), first);
        assert_eq!(a, Answer::Overflow);
        assert_eq!(
            fuel.spent(),
            4,
            "two goals of one head each; the repeat is met"
        );
        let (universe, _) = ImplUniverses::default().intern(&[]);
        for (s, x) in [(Ty::I32, Ty::BOOL), (Ty::BOOL, Ty::I32)] {
            let (cg, _) = canonicalize(g, goal(s, x), None).expect("within the placeholders");
            let key = MemoKey::new(g, cg, EnvKey::EMPTY, universe);
            let e = global.entry(global.lookup(&key).expect("memoized"));
            assert_eq!((e.kind, e.height), (MemoKind::Overflow, u8::MAX));
        }
        let mut other = BodyMemo::default();
        let hits = global.stats().hits;
        let second = implements(goal(Ty::BOOL, Ty::I32));
        let b = solve_body(g, &t, &env, (&global, &mut other, &mut fuel), second);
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
                solve_body(g, &t, &env, cx, implements(show_of(n)))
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
                assert_eq!(solve_body(g, &t, &env, cx, goal), fresh[n], "n = {n}");
                let mut own = BodyMemo::default();
                let cx = (&global, &mut own, &mut fuel);
                let b = solve_body(g, &t, &env, cx, goal);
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
            let a = solve_body(g, &t, &env, (&global, &mut body, &mut fuel), goal);
            assert!(matches!(a, Answer::Holds { .. }), "{a:?}");
            assert_eq!(fuel.spent(), 42);
            let _ = solve_body(g, &t, &env, (&global, &mut body, &mut fuel), goal);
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
            Answer, Evidence, ImplRef, Impls, OWN_TABLE, OwnerMap, UnitImpls, UniverseImpls,
            unit_table,
        };
        use crate::lookup::ImplView;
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
            let a = solve(&mut cx, goal, &mut Fuel::new(100)).expect("solves");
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

    /// §9.3: a trait value satisfies its own trait with equal arguments
    /// and each supertrait, with trait-value evidence; no other trait.
    #[test]
    fn a_trait_value_satisfies_its_trait_and_supertraits() {
        use super::Answer;
        let gp = InternPool::new();
        let p = gp.types();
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
    }

    #[test]
    fn an_ordinary_impl_row_does_not_query_template_plans() {
        use super::{Impls, OwnerMap, UniverseImpls};
        use crate::lookup::ImplView;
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
            tuple_ask(p, &w, (true, true), &env, goal)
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
            tuple_ask(p, &w, (walks_rest, true), &env, goal)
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
                goal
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
                goal,
            );
            let b = solve_body(
                p,
                &table,
                &env,
                (&warm, &mut warm_body, &mut warm_fuel),
                goal,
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
                let ask = |cx: &mut SolveCx<'_>, args: &[Ty]| {
                    solve(
                        cx,
                        implements(TraitRef {
                            trait_,
                            self_ty,
                            args: p.list(args),
                        }),
                        &mut Fuel::new(100),
                    )
                    .expect("function trait query")
                };
                let answer = ask(&mut cx, &[input, Ty::BOOL, empty_row]);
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
                        matches!(ask(&mut cx, &args), Answer::Fails(ref info) if info.reason == FailReason::NoImpl)
                    );
                }
            }
        }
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
        super::bind_head(p, owner, &[union], &[goal], &mut binds);
        assert_eq!(binds, [Some(Ty::STRING), Some(Ty::I32)], "member positions");
        let tuple = |rest| p.product(p.list(&[Ty::I32]), Some(rest));
        binds.clear();
        super::bind_head(p, owner, &[tuple(param(0))], &[tuple(Ty::BOOL)], &mut binds);
        assert_eq!(binds, [Some(Ty::BOOL)], "a rest with no fixed occurrence");
        // A receiver and a trait argument that share a deep head: the one
        // walk visits each distinct pair once.
        let (mut a, mut b) = (param(0), Ty::I32);
        for _ in 0..1000 {
            a = p.product(p.list(&[a, a]), None);
            b = p.product(p.list(&[b, b]), None);
        }
        binds.clear();
        let ((), work) = crate::work::count_type_nodes(|| {
            super::bind_head(p, owner, &[a, a], &[b, b], &mut binds);
        });
        assert_eq!(binds, [Some(Ty::I32)]);
        assert_eq!(
            work,
            2 * 1000 + 2,
            "the root list, then one depth-1000 walk"
        );
    }
}

#[cfg(test)]
#[path = "../tests/support/region_transport.rs"]
mod region_transport_tests;
