//! Names, calls and member lookup (`crates/hd_check/DESIGN.md` (type checking) §2.3, §5): local and
//! item names, variant constructors, generic calls, inherent, built-in and
//! trait methods, static members, conversions, function values, bang calls
//! and the row check of a callee's requirements.

use crate::join::Expectation;
use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::ANON_SUM;
use hd_types::AdtId;

use hd_base::{DefId, InferVar, StageResult, Symbol, TokenIdx};
use hd_diag::Code;
use hd_intern::PathKind;
use hd_resolve::{FnSig, HeadKind, Item, ItemData, Src};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{Callee, ChoiceKind, NONE, PrimOp, Providers, ReadMode, Ref, Tag, local_flags};
use hd_types::solver::{Answer, Evidence, Goal, PlanStep, TraitRef};
use hd_types::{Inputs, ParamRef, Prim, Ty, TyData, TyList, VarKind, holds, with_assoc_args};

use crate::body::{Ck, ExpectPosition, ProjectSite};
use crate::receiver::{Receiver, ReceiverPick};
use crate::ty::Named;
use crate::writable::{Unwritable, Use};

/// Own methods followed by shared immutable interface indexes. Every map
/// is a persistent integer trie: extending a dependency copies key paths,
/// never its method lists. Candidates retain (unit, local-order) positions.
#[derive(Clone, Default)]
pub struct MethodIndex {
    inherent: MethodMap,
    inherent_by_def: MethodMap,
    inherent_open: MethodMap,
    inherent_names: NameMap,
    open_names: Names,
    traits: MethodMap,
    of_trait: Map<(u128, DefId)>,
    names: Map<(u128, std::sync::Arc<[Symbol]>)>,
    seen: Map<u128>,
    shared: Vec<std::sync::Arc<Self>>,
}

type Map<V> = hd_types::context_map::Map<V>;
type Candidates = Map<(DefId, DefId)>;
type MethodMap = Map<Candidates>;
type Names = Map<(DefId, Symbol)>;
type NameMap = Map<Names>;

fn pair_key(a: Symbol, b: DefId) -> u128 {
    (u128::from(a.raw()) << 32) | u128::from(b.raw())
}
fn method_key(a: DefId, b: Symbol) -> u128 {
    (u128::from(a.raw()) << 32) | u128::from(b.raw())
}
fn add_candidate(map: &mut MethodMap, key: u128, order: u128, value: (DefId, DefId)) {
    let mut entries = map.get(key).cloned().unwrap_or_default();
    entries.insert(order, value);
    map.insert(key, entries);
}

impl MethodIndex {
    /// One interface's declarations, registered once in dependency order.
    #[must_use]
    pub fn unit(
        unit: hd_base::UnitId,
        iface: &hd_resolve::UnitIface,
        pool: hd_types::Types<'_>,
    ) -> Self {
        let mut ix = Self::default();
        ix.extend(
            u128::from(unit.raw()),
            pool,
            iface.items.impls().chain(iface.items.traits()),
        );
        ix
    }

    /// Union two interface contexts, sharing pointer-equal subtrees.
    /// Both inputs are interface indexes (unit/union), whose
    /// own overlay is absent; `with_contexts` is applied once at the body reader.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        Self {
            inherent: self.inherent.nested_union(&other.inherent),
            inherent_by_def: self.inherent_by_def.nested_union(&other.inherent_by_def),
            inherent_open: self.inherent_open.nested_union(&other.inherent_open),
            inherent_names: self.inherent_names.nested_union(&other.inherent_names),
            open_names: self.open_names.left_union(&other.open_names),
            traits: self.traits.nested_union(&other.traits),
            of_trait: self.of_trait.min_union(&other.of_trait, |v| v.0),
            names: self.names.min_union(&other.names, |v| v.0),
            seen: self.seen.min_union(&other.seen, |v| *v),
            shared: Vec::new(),
        }
    }

    /// A template body keeps the caller's context ahead of newly reached
    /// template interfaces. Layers are explicit scopes, never a chain of
    /// dependency parents; inherited maps within each scope remain flat.
    #[must_use]
    pub fn with_contexts(
        lookup: &hd_resolve::Lookup<'_>,
        pool: hd_types::Types<'_>,
        shared: &[std::sync::Arc<Self>],
    ) -> Self {
        let mut ix = Self::default();
        ix.extend(0, pool, lookup.own.iter());
        ix.shared = shared.to_vec();
        ix
    }

    fn layers(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(self.shared.iter().map(AsRef::as_ref))
    }
    fn shadowed(&self, layer: usize, def: DefId) -> bool {
        self.layers()
            .take(layer)
            .any(|ix| ix.seen.get(u128::from(def.raw())).is_some())
    }

    fn extend<'a>(
        &mut self,
        unit: u128,
        pool: hd_types::Types<'_>,
        items: impl Iterator<Item = &'a hd_resolve::Item>,
    ) {
        let mut serial = 0usize;
        for (slot, it) in items.enumerate() {
            crate::work::method_context_step();
            let def = u128::from(it.def.raw());
            if self.seen.get(def).is_some() {
                continue;
            }
            let rank = (unit << 64) | slot as u128;
            self.seen.insert(def, rank);
            match &it.data {
                ItemData::Impl {
                    trait_,
                    methods,
                    self_ty,
                    ..
                } if *trait_ == DefId::NONE => {
                    let head = match pool.get(*self_ty) {
                        TyData::Adt(AdtId::Declared(def), _) => Some(def),
                        _ => None,
                    };
                    for (name, method) in methods {
                        let order = (unit << 64) | serial as u128;
                        serial += 1;
                        add_candidate(
                            &mut self.inherent,
                            u128::from(name.raw()),
                            order,
                            (it.def, *method),
                        );
                        match head {
                            Some(d) => add_candidate(
                                &mut self.inherent_by_def,
                                pair_key(*name, d),
                                order,
                                (it.def, *method),
                            ),
                            None => add_candidate(
                                &mut self.inherent_open,
                                u128::from(name.raw()),
                                order,
                                (it.def, *method),
                            ),
                        }
                        if let Some(d) = head {
                            let mut names = self
                                .inherent_names
                                .get(u128::from(d.raw()))
                                .cloned()
                                .unwrap_or_default();
                            names.insert(order, (it.def, *name));
                            self.inherent_names.insert(u128::from(d.raw()), names);
                        } else {
                            self.open_names.insert(order, (it.def, *name));
                        }
                    }
                }
                ItemData::Trait(t) => {
                    for (name, method) in &t.methods {
                        let order = (unit << 64) | serial as u128;
                        serial += 1;
                        add_candidate(
                            &mut self.traits,
                            u128::from(name.raw()),
                            order,
                            (it.def, *method),
                        );
                        let key = method_key(it.def, *name);
                        if self.of_trait.get(key).is_none() {
                            self.of_trait.insert(key, (rank, *method));
                        }
                    }
                    self.names
                        .insert(def, (rank, t.methods.iter().map(|m| m.0).collect()));
                }
                ItemData::Impl { .. }
                | ItemData::Fn(..)
                | ItemData::Struct(..)
                | ItemData::Enum { .. }
                | ItemData::Method { .. }
                | ItemData::AssocType { .. }
                | ItemData::Alias { .. }
                | ItemData::Newtype(..)
                | ItemData::Binding(_)
                | ItemData::Builtin(_) => {}
            }
        }
    }

    fn map(&self, inherent: bool) -> &MethodMap {
        if inherent {
            &self.inherent
        } else {
            &self.traits
        }
    }
    fn first_unit(&self, order: u128, def: DefId) -> bool {
        self.seen
            .get(u128::from(def.raw()))
            .is_some_and(|rank| rank >> 64 == order >> 64)
    }
    fn candidates(&self, sym: Symbol, inherent: bool) -> Option<Vec<(DefId, DefId)>> {
        let mut out = Vec::new();
        for (layer, ix) in self.layers().enumerate() {
            if let Some(entries) = ix.map(inherent).get(u128::from(sym.raw())) {
                out.extend(
                    entries
                        .iter()
                        .filter(|(order, (d, _))| {
                            ix.first_unit(*order, *d) && !self.shadowed(layer, *d)
                        })
                        .map(|(_, &v)| v),
                );
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn inherent_for(&self, sym: Symbol, t: &TyData) -> Option<Vec<(DefId, DefId)>> {
        let TyData::Adt(AdtId::Declared(def), _) = *t else {
            let all = self.candidates(sym, true);
            crate::work::trait_lookup(all.as_ref().map_or(0, Vec::len));
            return all;
        };
        let mut out = Vec::new();
        for (layer, ix) in self.layers().enumerate() {
            let empty = Candidates::default();
            let keyed = ix.inherent_by_def.get(pair_key(sym, def)).unwrap_or(&empty);
            let open = ix
                .inherent_open
                .get(u128::from(sym.raw()))
                .unwrap_or(&empty);
            let (mut a, mut b) = (keyed.iter().peekable(), open.iter().peekable());
            while a.peek().is_some() || b.peek().is_some() {
                crate::work::trait_lookup(1);
                let found = if b.peek().is_none()
                    || a.peek()
                        .is_some_and(|x| b.peek().is_some_and(|y| x.0 < y.0))
                {
                    a.next()
                } else {
                    b.next()
                };
                if let Some((order, &(d, method))) = found
                    && ix.first_unit(order, d)
                    && !self.shadowed(layer, d)
                {
                    out.push((d, method));
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    pub(crate) fn rank(&self, tr: DefId) -> Option<(usize, u128)> {
        self.layers()
            .enumerate()
            .find_map(|(layer, ix)| ix.seen.get(u128::from(tr.raw())).map(|&rank| (layer, rank)))
    }
    pub(crate) fn method_of(&self, tr: DefId, sym: Symbol) -> Option<DefId> {
        let ix = self
            .layers()
            .find(|ix| ix.seen.get(u128::from(tr.raw())).is_some())?;
        let &(rank, method) = ix.of_trait.get(method_key(tr, sym))?;
        (ix.seen.get(u128::from(tr.raw())) == Some(&rank)).then_some(method)
    }
    pub(crate) fn names_of(&self, tr: DefId) -> &[Symbol] {
        self.layers()
            .find(|ix| ix.seen.get(u128::from(tr.raw())).is_some())
            .and_then(|ix| ix.names.get(u128::from(tr.raw())))
            .map_or(&[], |(_, names)| names)
    }
    fn inherent_names_for(&self, t: &TyData, out: &mut Vec<Symbol>) {
        for (layer, ix) in self.layers().enumerate() {
            if let TyData::Adt(AdtId::Declared(def), _) = *t
                && let Some(names) = ix.inherent_names.get(u128::from(def.raw()))
            {
                out.extend(
                    names
                        .iter()
                        .filter(|(order, (d, _))| {
                            ix.first_unit(*order, *d)
                                && !self
                                    .shared
                                    .iter()
                                    .take(layer.saturating_sub(1))
                                    .any(|prior| prior.seen.get(u128::from(d.raw())).is_some())
                        })
                        .map(|(_, &(_, name))| name),
                );
            }
            out.extend(
                ix.open_names
                    .iter()
                    .filter(|(order, (d, _))| {
                        ix.first_unit(*order, *d)
                            && !self
                                .shared
                                .iter()
                                .take(layer.saturating_sub(1))
                                .any(|prior| prior.seen.get(u128::from(d.raw())).is_some())
                    })
                    .map(|(_, &(_, name))| name),
            );
        }
    }
}

/// One bounded type's clauses by method name ([`Ck::bound_clause`]): for
/// each name a clause's trait declares, the first such clause, and the
/// later ones for a name two or more declare; how many of the type's
/// clauses are indexed, and at which environment epoch.
#[derive(Default)]
pub(crate) struct BoundMethods {
    epoch: u64,
    scanned: usize,
    by_name: HashMap<Symbol, u32>,
    more: HashMap<Symbol, Vec<u32>>,
}

/// The unique failed inherent candidate found by the existing diagnostic
/// lookup. It is used only after applicable method lookup is exhausted.
pub(crate) struct FailedInherent {
    message: String,
    failure: Box<hd_types::solver::FailInfo>,
    receiver: Ty,
    /// Immediate prerequisite, already resolved by the existing formatter.
    requirement: (Ty, Ty),
    pub(crate) method: DefId,
    impl_def: DefId,
    head: Ty,
    impl_args: Vec<Ty>,
}

/// A resolved method.
pub(crate) enum Hit {
    /// An inherent method with its impl's arguments.
    Inherent {
        method: DefId,
        impl_def: DefId,
        impl_args: Vec<Ty>,
    },
    /// A trait method: the trait's arguments and the evidence choice.
    Trait {
        trait_: DefId,
        method: DefId,
        args: Vec<Ty>,
        choice: (ChoiceKind, u32),
    },
    /// A method of one trait that the receiver implements through these
    /// impl candidates (an `Instantiations` answer, in content order,
    /// indexed by their trait arguments' heads).
    Choice {
        trait_: DefId,
        method: DefId,
        cands: std::sync::Arc<hd_types::solver::Instantiations>,
    },
    /// Methods of two or more traits (`trait.resolve.ambiguous`).
    Ambiguous(Vec<DefId>),
    /// Open receiver arguments decide which trait supplies the method.
    UnknownReceiver(Vec<InferVar>),
    /// A lookup among these traits whose proof needs more than 64 nested
    /// bounds (`trait.bound.depth.limit`).
    TooDeep(Vec<DefId>),
    /// A method of the one trait the receiver may implement, whose impl
    /// waits for inference to fix the receiver: the call is typed by the
    /// trait's signature and its impl is chosen once the receiver is known.
    Pending { trait_: DefId, method: DefId },
}

/// The choice of a trait method call whose impl waits for inference,
/// replaced when the body is finished.
pub(crate) const PENDING_CHOICE: (ChoiceKind, u32) = (ChoiceKind::Builtin, u32::MAX - 1);

/// A trait method with its `Self` and the trait's arguments.
pub(crate) struct TraitTarget {
    pub trait_: DefId,
    pub method: DefId,
    pub self_ty: Ty,
    pub args: Vec<Ty>,
}

/// Argument nodes of a call: positional values, then named ones, then a
/// trailing block (`fn.trailing.form`), which supplies the final parameter.
pub(crate) struct Args<'t> {
    pub positional: Vec<NodeRef<'t>>,
    /// The operand of a positional spread `x...`, which stands after every
    /// plain positional value (`expr.call.spread`).
    pub spread: Option<NodeRef<'t>>,
    /// Positional arguments written after the spread
    /// (`expr.call.spread.position`).
    pub after_spread: Vec<NodeRef<'t>>,
    pub named: Vec<(String, NodeRef<'t>)>,
    pub trailing: Option<NodeRef<'t>>,
}

/// Callback arguments may be call-scoped; constructor payloads are stored.
#[derive(Clone, Copy)]
pub(crate) enum ArgumentDestination {
    Call,
    Newtype(Ty),
    Payload,
}

impl ArgumentDestination {
    fn storage(self) -> Option<&'static str> {
        match self {
            Self::Call => None,
            Self::Newtype(_) => Some("in this newtype"),
            Self::Payload => Some("in this enum payload"),
        }
    }
}

/// The parameters a call's arguments are checked against.
pub(crate) struct Formals<'a> {
    /// Soft parameter contexts projected from a soft expected result.
    pub hints: &'a [Option<Ty>],
    pub destination: ArgumentDestination,
    pub params: &'a [(Symbol, Ty)],
    pub defaults: &'a [bool],
    /// Whether the final parameter is a vararg (`fn.vararg.form`).
    pub variadic: bool,
    /// Per parameter: the inferred type parameters it names, by generic
    /// index, so the inference join checks arguments that share one
    /// (`types.generic.infer.join.other-conflict`).
    pub inferred: &'a [Vec<usize>],
    /// A concrete function-type view of a bare generic parameter's one
    /// `Fn` or `FnMut` bound. It supplies closure parameter types without
    /// fixing the parameter to the dynamic `fn` representation.
    pub closure_wants: Option<&'a [Option<FnWant>]>,
    /// The callee's crossing parameters (`fn.crossing.parameter`), by
    /// index among `params`.
    pub crossing: &'a [hd_resolve::Crossing],
}

/// Whether a closure written for parameter `j` may capture local
/// references: one for a bare `F < Fn(..)` parameter
/// (`ref.generic.outlives.argument`), unless it is a crossing parameter
/// whose marker bound names no lifetime (`ref.frozen.no-lifetime`), and
/// one for a crossing parameter whose bound names a lifetime
/// (`ref.frozen.lifetime`). Any other `fn(..)` value holds no local
/// reference (`ref.local.fn-static`).
fn lends(formals: &Formals<'_>, j: usize, want: Option<FnWant>) -> bool {
    match formals.crossing.iter().find(|c| usize::from(c.param) == j) {
        Some(c) => c.lifetime != 0,
        None => want.is_some_and(|f| f.scoped),
    }
}

/// A bare generic parameter's function bound, as [`Formals`] reads it.
#[derive(Clone, Copy)]
pub(crate) struct FnWant {
    /// The bare type parameter named in a closure-identity diagnostic.
    pub generic: Symbol,
    /// The concrete function type of the bound's inputs, output and row.
    pub ty: Ty,
    /// The bound is `Fn`, so the value may not change its captures
    /// (`fn.trait.read-only`).
    pub read_only: bool,
    /// A closure written for the parameter may capture local references
    /// for the call (`ref.generic.outlives.argument`).
    pub scoped: bool,
}

/// Whether a pre-instantiation formal type is a bare occurrence of type
/// parameter `i` of `owner`, with at most an outer permission on it.
/// Wrapped occurrences (`Tree[T]`) unify through the parameter instead and
/// never join here.
fn bare_param(pool: hd_types::Types<'_>, t: Ty, owner: DefId, i: usize) -> bool {
    matches!(
        pool.get(t),
        TyData::Param(p) if p.owner == owner && p.index as usize == i
    )
}

/// Per-formal inferred generic indices for the join check: a formal joins
/// every group for a type parameter of `owner` it names bare, unless an
/// explicit argument was written for it. `sig` must align with `formals`;
/// any extra formal joins nothing. `_` placeholders count as explicit and
/// keep today's behavior.
fn inferred_formals(
    ck: &Ck,
    owner: DefId,
    sig: &FnSig,
    explicit: &[Ty],
    formals: &[(Symbol, Ty)],
) -> Vec<Vec<usize>> {
    let pool = ck.pool();
    formals
        .iter()
        .zip(sig.params.iter())
        .map(|(_, (_, s))| {
            (0..sig.generics.len())
                .filter(|&i| explicit.get(i).is_none() && bare_param(pool, *s, owner, i))
                .collect()
        })
        .chain(std::iter::repeat_with(Vec::new))
        .take(formals.len())
        .collect()
}

/// Per-formal expected function types supplied by a bare generic
/// parameter's `Fn` or `FnMut` bound. The argument still infers the
/// concrete `F`; this view only gives an unannotated closure its input
/// types, and marks an `Fn` bound read-only.
fn fn_bound_formals(
    ck: &Ck,
    owner: DefId,
    sig: &FnSig,
    formals: &[(Symbol, Ty)],
    inst: &dyn Fn(Ty) -> Ty,
) -> Vec<Option<FnWant>> {
    let pool = ck.pool();
    formals
        .iter()
        .zip(&sig.params)
        .map(|(_, (_, raw))| {
            let index = (0..sig.generics.len()).find(|&i| bare_param(pool, *raw, owner, i))?;
            let mut want = fn_bound_want(ck, &sig.generics[index], inst)?;
            want.scoped = crate::local_refs::scoped_fn_generic(
                pool,
                ck.cx.names.known.static_bound,
                owner,
                sig,
                index,
            );
            Some(want)
        })
        .collect()
}

fn fn_bound_want(
    ck: &Ck,
    generic: &hd_resolve::Generic,
    inst: &dyn Fn(Ty) -> Ty,
) -> Option<FnWant> {
    let pool = ck.pool();
    let Some(read_only) = ck.fn_bound_read_only(&generic.bounds) else {
        return blanket_fn_want(ck, generic);
    };
    let (bound, written) = generic
        .bounds
        .iter()
        .enumerate()
        .find_map(|(i, &bound)| match pool.get(bound) {
            TyData::TraitValue { def, args, .. }
                if ck.cx.names.known.fn_trait_name(def).is_some() =>
            {
                Some((
                    args,
                    generic
                        .bound_lifetimes
                        .get(i)
                        .map_or(&[][..], Vec::as_slice),
                ))
            }
            _ => None,
        })?;
    let [input, output, row] = pool.list_items(bound) else {
        return None;
    };
    let TyData::Row(row) = pool.get(*row) else {
        return None;
    };
    Some(FnWant {
        generic: generic.name,
        // Build the dependency map before substitution. The pool's ordinary
        // function substitution expands slots introduced by generic types.
        ty: inst(
            pool.fn_ty(pool.list(&[*input]), *output, row)
                .inputs(Inputs::Tuple)
                .deps(pool.fn_deps_written(&[*input], *output, written))
                .intern(),
        ),
        read_only,
        scoped: false,
    })
}

/// The function type a parameter bounded by trait `Tr` gives an
/// unannotated closure when `Tr`'s one impl that takes a function is a
/// callable sealed blanket, `impl[F < FnMut(I) -> O] Tr for F`
/// (`trait.target.sealed-blanket.closure`): that impl's bound, whose
/// inputs, output and row fix `F`'s (#2496). None when another impl may
/// take a function, as one for a function type or a second such blanket,
/// or when the signature names an impl parameter. One head-index probe
/// per bound, reading the trait's function and blanket buckets in its
/// owners' tables: a blanket's target has no owner, so it sits in its
/// trait's module (`trait.own.*`).
fn blanket_fn_want(ck: &Ck, generic: &hd_resolve::Generic) -> Option<FnWant> {
    let pool = ck.pool();
    let known = &ck.cx.names.known;
    let probe = pool
        .fn_ty(TyList::EMPTY, Ty::VOID, hd_types::RowId::EMPTY)
        .intern();
    generic.bounds.iter().find_map(|&b| {
        let (tr, _) = pool.trait_value(b)?;
        if tr == known.copy {
            return None;
        }
        let mut reads = hd_types::lookup::UniverseReads::default();
        let mut found = None;
        for (r, t) in hd_types::solver::Impls::Owned(ck.cx.impls).candidates(
            pool,
            tr,
            probe,
            &[],
            false,
            &mut reads,
        ) {
            let r = r.row as usize;
            let call = match pool.get(t.head_self[r]) {
                TyData::Param(p) if p.owner == t.def[r] => t.plan[r].iter().find_map(|s| match s {
                    PlanStep::Call { param, args, .. } if u16::from(*param) == p.index => {
                        Some((p.index, *args))
                    }
                    _ => None,
                }),
                _ => return None,
            };
            let Some((param, args)) = call else { continue };
            if found.is_some() {
                return None;
            }
            let read_only = t.plan[r].iter().any(|s| {
                matches!(s, PlanStep::Bound { param: q, trait_, .. }
                    if u16::from(*q) == param && *trait_ == known.fn_trait)
            });
            found = Some((args, read_only));
        }
        let (args, read_only) = found?;
        let [input, output, row] = *pool.list_items(args) else {
            return None;
        };
        let TyData::Row(row) = pool.get(row) else {
            return None;
        };
        let ty = pool
            .fn_ty(pool.list(&[input]), output, row)
            .inputs(Inputs::Tuple)
            .intern();
        (!pool.has_param(ty)).then_some(FnWant {
            generic: generic.name,
            ty,
            read_only,
            scoped: false,
        })
    })
}

/// The `argument-count` message for a callee of `count` parameters, as
/// English for every count.
pub(crate) fn takes_arguments(name: &str, count: usize) -> String {
    match count {
        0 => format!("`{name}` takes no arguments"),
        1 => format!("`{name}` takes 1 argument"),
        _ => format!("`{name}` takes {count} arguments"),
    }
}

/// Records this argument's type for each inferred generic its formal names
/// and reports whether it conflicts with an earlier one for the same
/// generic (`types.generic.infer.join.other-conflict`).
fn join_arg(
    ck: &mut Ck,
    groups: Option<&[usize]>,
    first: &mut HashMap<usize, Ty>,
    mark: hd_diag::DiagMark,
    t: Ty,
    e: NodeRef<'_>,
    what: &str,
) -> bool {
    // Literals take the solved type (`types.generic.infer.join.literal`,
    // and string injection): they never constrain the join either way.
    // Parentheses do not change the value.
    let mut bare = e;
    while bare.kind() == SyntaxKind::ParenExpr {
        let Some(inner) = bare.children().next() else {
            break;
        };
        bare = inner;
    }
    if matches!(
        bare.kind(),
        SyntaxKind::LiteralExpr | SyntaxKind::StringExpr | SyntaxKind::PlaceholderExpr
    ) {
        return false;
    }
    // One failed expression is one diagnostic: once this call has an error,
    // later arguments keep their own checking but join no further.
    if ck.diags.errors_since(mark) > 0 {
        return false;
    }
    let Some(gs) = groups else {
        return false;
    };
    for g in gs {
        if let Some(&prev) = first.get(g) {
            if ck.infer_other_conflict(prev, t, e, what) {
                return true;
            }
        } else {
            first.insert(*g, t);
        }
    }
    false
}

/// Where a positional spread stands among the parameters not yet given.
#[derive(Clone, Copy)]
struct SpreadAt<'a> {
    destination: ArgumentDestination,
    /// Whether the final of those parameters is a vararg.
    variadic: bool,
    /// How many plain positional arguments precede the spread.
    given: usize,
    /// The parameters a named argument supplies; the spread skips them.
    named: &'a [bool],
    /// The separate arguments a rest tuple vararg still holds, which the
    /// spread then ends (`fn.vararg.collect.tuple-expr`).
    items: &'a [(Ref, Ty)],
}

impl Args<'_> {
    pub(crate) fn empty() -> Self {
        Args {
            positional: Vec::new(),
            spread: None,
            after_spread: Vec::new(),
            named: Vec::new(),
            trailing: None,
        }
    }
}

/// What an unknown name is used as, which decides what it may misspell
/// ([`Ck::value_typo`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameUse {
    /// A value: a local, a top-level binding, a function, a fieldless struct.
    Value,
    /// A callee: a value or any constructor or conversion.
    Call,
    /// A local or top-level binding only: an assignment's target, `$name`.
    Binding,
}

impl Ck<'_, '_> {
    pub(crate) fn args_of<'t>(&mut self, al: Option<NodeRef<'t>>) -> Args<'t> {
        let mut a = Args::empty();
        for c in al.iter().flat_map(|l| l.children()) {
            match c.kind() {
                SyntaxKind::Argument => {
                    let Some(e) = c.children().next() else {
                        continue;
                    };
                    let operand = if e.kind() == SyntaxKind::SpreadExpr {
                        e.children().next()
                    } else {
                        None
                    };
                    match (operand, a.spread) {
                        (Some(o), None) => a.spread = Some(o),
                        (_, Some(_)) => a.after_spread.push(operand.unwrap_or(e)),
                        (None, None) => a.positional.push(e),
                    }
                }
                SyntaxKind::NamedArgument => {
                    let name = self.cx.src.text(self.cx.src.first(c)).to_owned();
                    let Some(e) = c.children().next() else {
                        continue;
                    };
                    a.named.push((name, e));
                }
                // ruled out: an argument list's children are `Argument` and `NamedArgument` nodes;
                // the match is over all syntax kinds, an open set.
                _ => {}
            }
        }
        a
    }

    fn method_index(&self) -> &crate::MethodIndex {
        &self.cx.methods
    }

    /// Whether the trait's name is bound at the call: declared in the
    /// module or in an enclosing block, introduced by a `use`, or supplied
    /// by the prelude (`trait.avail.module`, `trait.avail.scope`,
    /// `trait.avail.prelude`).
    fn trait_available(&self, tr: DefId) -> bool {
        self.cx.trait_bound_at(tr, self.at)
    }

    /// The traits declaring `sym` that are available to a dot call or a
    /// type-qualified call here. A trait that is not available is not a
    /// candidate (`trait.avail.not-candidate`). Asked of the module's
    /// index of traits by method and scope, not filtered from every trait
    /// declaring `sym` (#1930).
    fn available_traits(&self, sym: Symbol) -> Vec<(DefId, DefId)> {
        self.cx.traits_available(sym, self.at)
    }

    /// The traits among `of`, in that order, that declare a method `sym`,
    /// each once, with the method, in the method index's order.
    fn declaring_among(
        &self,
        of: impl IntoIterator<Item = DefId>,
        sym: Symbol,
    ) -> Vec<(DefId, DefId)> {
        let index = self.method_index();
        let mut seen = HashSet::default();
        let mut found: Vec<((usize, u128), DefId, DefId)> = of
            .into_iter()
            .filter(|&tr| seen.insert(tr))
            .filter_map(|tr| {
                crate::work::trait_lookup(1);
                Some((index.rank(tr)?, tr, index.method_of(tr, sym)?))
            })
            .collect();
        found.sort_stable_by_key(|&(rank, ..)| rank);
        found.into_iter().map(|(_, tr, m)| (tr, m)).collect()
    }

    // ------------------------------------------------------------ names

    pub(crate) fn import_hint(&self, name: &str) -> hd_resolve::iface::ImportHint {
        self.cx.lookup.import_hint(name)
    }

    /// `unknown-name` at `n` for `text`. Misplaced test registrations name
    /// the closed block first; other names keep their import hint and fix,
    /// else the value in scope they misspell for `role`.
    pub(crate) fn unknown_name(&mut self, text: &str, n: NodeRef<'_>, role: NameUse) {
        if matches!(text, "it" | "it_each" | "it_prop")
            && self.b.body().kind == hd_tir::ir::BodyKind::Fn
            && let Some(tests) = self.cx.tests
        {
            let at = self.cx.src.span(n).lo;
            // cost: binary search existing block/token offsets, then use
            // the parser's shared source-line index; no new source walk.
            let before = tests.blocks.partition_point(|block| block.hi <= at);
            let outside = tests.blocks.get(before).is_none_or(|block| at < block.lo);
            if outside && let Some(block) = before.checked_sub(1).and_then(|i| tests.blocks.get(i))
            {
                // The span ends at the last test expression; the first
                // following token is the module item that closes its scope.
                let starts = &self.cx.src.parse.tokens.start;
                let after = starts.partition_point(|&start| start < block.hi);
                let end = starts.get(after).copied().unwrap_or(block.hi);
                let (line, _) = self.cx.src.line_column(end);
                self.err(Code::UnknownName, n, &format!(
                    "`{text}` is not defined here; this line is outside the `tests:` block, which ended at line {line}"
                ));
                return;
            }
        }
        let hint = self.import_hint(text);
        let best = if hint.text.is_empty() {
            self.value_typo(text, role)
        } else {
            None
        };
        let did = hd_diag::suggest::did_you_mean(best.as_deref());
        self.err(
            Code::UnknownName,
            n,
            &format!("`{text}` is not defined{}{did}", hint.text),
        );
        hint.add_fix(&self.cx.src, self.diags);
        let first = self.cx.src.first(n);
        if self.cx.src.text(first) == text {
            let span = self.cx.src.token_span(first);
            self.diags.add_typo_fix(span, best.as_deref());
        }
    }

    /// The value a misspelt `name` most likely meant for `role`: a local, a
    /// top-level binding, or an item of the module's scope that
    /// [`Self::name_expr`] reads as a value, or a call calls. Cost: one pass
    /// over the names in scope, on an error only.
    pub(crate) fn value_typo(&mut self, name: &str, role: NameUse) -> Option<String> {
        let call = role == NameUse::Call;
        let cx = self.cx;
        let at = self.at;
        let names: Vec<&str> = self
            .scopes
            .iter_rev()
            .flat_map(|(_, frame)| frame.keys())
            .chain(&cx.scope_at(at).name)
            .chain(cx.init.borrow().globals.keys())
            .copied()
            .chain(
                cx.locals
                    .items()
                    .iter()
                    .filter(|l| l.covers(at))
                    .map(|l| l.name),
            )
            .map(|s| cx.names.text(s))
            .chain(Prim::ALL.iter().filter(|_| call).map(|p| p.name()))
            .collect();
        crate::work::scan_work(names.len());
        let best = hd_diag::suggest::best_match(name, names, |c| {
            let s = cx.names.syms.intern(c);
            if self.find_local(s).is_some() || cx.init.borrow().globals.contains_key(&s) {
                return true;
            }
            if role == NameUse::Binding {
                return false;
            }
            let item = match self.scope_name(c) {
                Some(Named::Item(d)) => cx.lookup.item(d).map(|i| &i.data),
                _ => None,
            };
            match item {
                Some(ItemData::Fn(..)) => true,
                Some(ItemData::Struct(fields, _)) => call || fields.is_empty(),
                Some(ItemData::Newtype(..)) => call,
                _ => call && Prim::ALL.iter().any(|p| p.name() == c),
            }
        });
        best.map(str::to_owned)
    }

    pub(crate) fn name_expr(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let s = self.sym_of(n);
        if let Some((l, d)) = self.find_local(s) {
            return Ok(self.read_local(l, d, n));
        }
        if let Some(v) = self.global_get(s, n) {
            return Ok(v);
        }
        let text = self.cx.names.text(s).to_owned();
        if self.is_poison_name(&text) {
            return Ok(self.poison_value(n));
        }
        if let Some(Named::Item(def)) = self.scope_name(&text) {
            return self.declaration_value(def, &text, want, n);
        }
        self.unknown_name(&text, n, NameUse::Value);
        Ok((Ref(NONE), Ty::POISON))
    }

    /// The declaration `def`, written as `name`, used as a value: a
    /// function, or a struct without fields. A type, alias or trait is
    /// an error (`names.type-as-value`).
    pub(crate) fn declaration_value(
        &mut self,
        def: DefId,
        name: &str,
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        self.note_use(def, &[], n);
        if let Some(item) = self.cx.lookup.item(def) {
            if let ItemData::Fn(sig, _) = &item.data {
                let sig = sig.clone();
                return self.item_value(def, &sig, &[], want, n);
            }
            if let ItemData::Binding(ty) = item.data {
                return Ok(self.binding_by_path(def, ty, name, n));
            }
            if let ItemData::Struct(fields, _) = &item.data
                && fields.is_empty()
            {
                let t = self.ctor(def, &[], n);
                let rec = self.b.refs_record(&[]);
                return Ok((self.b.emit(Tag::NewStruct, NONE, rec, t, n.index()), t));
            }
        }
        Ok(self.type_as_value(def, name, n))
    }

    /// `names.type-as-value`: a type, alias or trait `def`, written as
    /// `name`, used as a value.
    fn type_as_value(&mut self, def: DefId, name: &str, n: NodeRef<'_>) -> (Ref, Ty) {
        let what = match self.kind_of_item(def) {
            Some(HeadKind::Trait) => "a trait",
            Some(k) if k.is_type() => "a type",
            // ruled out: header scopes/exports bind functions, types and traits;
            // callers handle functions, and path_value handles member paths.
            _ => return self.poison_value(n),
        };
        let msg = format!("`{name}` is {what}, not a value");
        self.err(Code::TypeUsedAsValue, n, &msg);
        (Ref(NONE), Ty::POISON)
    }

    /// `f::[T]` as a value, or a member's `Owner::name::[T]`: `n` is
    /// `inner` with the type arguments `tl`.
    pub(crate) fn explicit_item_value(
        &mut self,
        n: NodeRef<'_>,
        inner: NodeRef<'_>,
        tl: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let explicit = self.callee_targs(inner, tl)?;
        if inner.kind() == SyntaxKind::PathExpr {
            return self.path_value(inner, want, &explicit);
        }
        if let Some(l) = self.local_generic_named(inner) {
            return Ok(self.local_generic_value(l, &explicit, n));
        }
        let segs = self.segments_expr(inner);
        if segs.first().is_some_and(|s| self.is_poison_name(s)) {
            return Ok(self.poison_value(n));
        }
        let Some(def) = self.resolve_path(&segs) else {
            // A local, or a field of a value (`f::[i32]`, `s.cb::[i32]`,
            // `make().cb::[i32]`): read as it is read without the list,
            // which reports a missing field; a value has no type
            // parameters (`argument-count`, as a function value's call).
            let local = segs
                .first()
                .is_some_and(|s| self.find_local(self.cx.names.syms.intern(s)).is_some());
            if !(segs.is_empty() || local) {
                return Ok(self.undefined_path(&segs, n));
            }
            let (v, t) = self.expr(inner, want)?;
            if t != Ty::POISON {
                self.err(Code::ArgumentCount, tl, "a value takes no type arguments");
            }
            return Ok((v, t));
        };
        self.note_use(def, &[], inner);
        if let Some(ItemData::Fn(sig, _)) = self.cx.lookup.item(def).map(|i| &i.data) {
            let sig = sig.clone();
            return self.item_value(def, &sig, &explicit, want, n);
        }
        Ok(self.type_as_value(def, &segs.join("."), n))
    }

    /// `names.module.other-module.value`: a path that names nothing.
    fn undefined_path(&mut self, segs: &[String], n: NodeRef<'_>) -> (Ref, Ty) {
        if let [name] = segs {
            self.unknown_name(name, n, NameUse::Value);
        } else {
            let msg = format!("`{}` is not defined", segs.join("."));
            self.err(Code::UnknownName, n, &msg);
        }
        (Ref(NONE), Ty::POISON)
    }

    /// The generic parameters of the function or type a type-argument
    /// callee names by path, for the kinds of its slots: a bare key in a
    /// row slot is a kind error (`fn.generic.explicit.row-dollar`,
    /// `req.row.slot.data`), and a const slot takes a const argument.
    /// Empty for any other callee.
    pub(crate) fn explicit_generics(&self, callee: NodeRef<'_>) -> Vec<hd_resolve::Generic> {
        self.path_generics(callee).unwrap_or_default()
    }

    /// The generics of the local function or item `callee` names by
    /// path; `None` when it names none: a member of a value, type or
    /// trait (`s.f`, `S.f`), whose generics only its call's member lookup
    /// finds.
    fn path_generics(&self, callee: NodeRef<'_>) -> Option<Vec<hd_resolve::Generic>> {
        let callee = self.named_function_callee(callee);
        if let Some(l) = self.local_generic_named(callee)
            && let Some(g) = self.local_generics.get(&l)
        {
            return Some(g.generics.clone());
        }
        self.resolve_path(&self.segments_expr(callee))
            .and_then(|d| self.cx.lookup.item(d))
            .map(|item| match item.sig() {
                Some(sig) => sig.generics.clone(),
                None => item.generics.clone(),
            })
    }

    /// The written list `tl` of `callee::[..]`. A callee a path names is
    /// checked against its generics now. A member (`s.f::[3]`,
    /// `S.f::[i32]`) is not known until its call's one member lookup, so
    /// each slot is a fresh variable recorded in `written_targs`, and
    /// `fresh_generics` parses it against that member's generics: a const
    /// slot takes a const argument (`types.generic.const`), a row slot a
    /// `$` row (`fn.generic.explicit.row-dollar`). One map entry per
    /// written slot; each is parsed once per instantiation of the member.
    pub(crate) fn callee_targs(
        &mut self,
        callee: NodeRef<'_>,
        tl: NodeRef<'_>,
    ) -> StageResult<Vec<Ty>> {
        if let Some(t) = self.remote_targ(callee, tl)? {
            return Ok(vec![t]);
        }
        let member = matches!(callee.kind(), SyntaxKind::FieldExpr | SyntaxKind::PathExpr);
        let gens = match self.path_generics(callee) {
            Some(gens) => gens,
            None if member => {
                let pool = self.pool();
                let written = tl
                    .children()
                    .filter(|c| c.kind().is_type() || c.kind() == SyntaxKind::ConstArgument)
                    .map(|arg| {
                        let slot = self.infer.fresh(pool, VarKind::General);
                        self.written_targs
                            .insert(slot, (callee.index(), arg.index()));
                        self.written_log.push(slot);
                        slot
                    })
                    .collect();
                return Ok(written);
            }
            None => Vec::new(),
        };
        self.explicit_targs(callee, tl, &gens)
    }

    /// Grouping a named declaration keeps its call metadata. A grouped
    /// stored-field read stays a value call (names.lookup.stored-fn), and
    /// grouping a type name does not make it a function value.
    fn named_function_callee<'t>(&self, n: NodeRef<'t>) -> NodeRef<'t> {
        if n.kind() != SyntaxKind::ParenExpr {
            return n;
        }
        let mut core = n;
        while core.kind() == SyntaxKind::ParenExpr {
            let Some(inner) = core.children().next() else {
                return n;
            };
            core = inner;
        }
        let mut head = core;
        while matches!(
            head.kind(),
            SyntaxKind::ParenExpr | SyntaxKind::SuspendExpr | SyntaxKind::TypeArgsExpr
        ) {
            let Some(inner) = head.children().next() else {
                return n;
            };
            head = inner;
        }
        let segments = self.segments_expr(head);
        let Some(first) = segments.first() else {
            return n;
        };
        let name = if head.kind() == SyntaxKind::NameExpr {
            self.sym_of(head)
        } else {
            self.cx.names.syms.intern(first)
        };
        if let Some((local, _)) = self.find_local(name) {
            return if head.kind() == SyntaxKind::NameExpr && self.local_forms.contains_key(&local) {
                core
            } else {
                n
            };
        }
        if self.cx.init.borrow().globals.contains_key(&name) {
            return n;
        }
        if self
            .resolve_path(&segments)
            .and_then(|def| self.cx.lookup.item(def))
            .is_some_and(|item| item.sig().is_some())
        {
            core
        } else {
            n
        }
    }

    /// The generic local function a name expression names, if it does.
    fn local_generic_named(&self, e: NodeRef<'_>) -> Option<hd_base::LocalId> {
        let e = self.named_function_callee(e);
        if e.kind() != SyntaxKind::NameExpr {
            return None;
        }
        let (l, _) = self.find_local(self.sym_of(e))?;
        self.local_generics.contains_key(&l).then_some(l)
    }

    /// The member's own type arguments: the written ones, the trailing
    /// slots fresh (`fn.generic.explicit.trailing`). A list longer than
    /// the member's parameters is an error at `n`
    /// (`fn.generic.explicit.too-long-count`).
    pub(crate) fn fresh_generics(
        &mut self,
        sig: &FnSig,
        explicit: &[Ty],
        n: NodeRef<'_>,
    ) -> StageResult<Vec<Ty>> {
        let pool = self.pool();
        let explicit = self.parse_written_targs(sig, explicit)?;
        let explicit = explicit.as_slice();
        let explicit_slots = sig.generics.iter().filter(|g| !g.anonymous).count();
        if explicit.len() > explicit_slots {
            let msg = format!(
                "{} type arguments are written, but the function takes {}",
                explicit.len(),
                explicit_slots
            );
            self.err(Code::ArgumentCount, n, &msg);
        }
        self.check_fn_targ_kinds(&sig.generics, explicit, n);
        let vars: Vec<Ty> = sig
            .generics
            .iter()
            .scan(explicit.iter(), |written, g| {
                Some(if g.anonymous {
                    self.infer.fresh(pool, VarKind::General)
                } else {
                    written
                        .next()
                        .copied()
                        .unwrap_or_else(|| self.infer.fresh(pool, VarKind::General))
                })
            })
            .collect();
        Ok(vars)
    }

    /// `explicit` with each slot `callee_targs` held for the member now
    /// parsed against `sig`'s written slots, in order; other slots as
    /// they are. One map lookup per slot.
    fn parse_written_targs(&mut self, sig: &FnSig, explicit: &[Ty]) -> StageResult<Vec<Ty>> {
        let mut slots = sig.generics.iter().filter(|g| !g.anonymous);
        let src = self.cx.src;
        let mut out = Vec::with_capacity(explicit.len());
        for (i, &t) in explicit.iter().enumerate() {
            let g = slots.next();
            out.push(match self.written_targs.get(&t) {
                Some(&(owner, arg)) => {
                    let tree = &src.parse.tree;
                    self.explicit_slot_arg(tree.node(owner), tree.node(arg), g, i)?
                }
                None => t,
            });
        }
        Ok(out)
    }

    pub(crate) fn check_fn_targ_kinds(
        &mut self,
        generics: &[hd_resolve::Generic],
        explicit: &[Ty],
        n: NodeRef<'_>,
    ) {
        let pool = self.pool();
        // `fn.generic.explicit.row-dollar`: the slot of a row parameter
        // takes a row type argument written after `$`. A bare key or row
        // alias there is a kind error; an inferred or poisoned slot stays
        // to inference or its own error.
        for (g, t) in generics.iter().filter(|g| !g.anonymous).zip(explicit) {
            if matches!(pool.get(*t), TyData::Infer(_) | TyData::Poison) {
                continue;
            }
            if matches!(pool.get(*t), TyData::Row(_)) != g.row {
                let msg = if g.row {
                    format!(
                        "the slot of row parameter `${}` takes a row type argument written after `$`, as in `::[$ ...]`",
                        self.cx.names.text(g.name)
                    )
                } else {
                    format!(
                        "the slot of type parameter `{}` takes a type, not a row",
                        self.cx.names.text(g.name)
                    )
                };
                self.err(Code::GenericKindMismatch, n, &msg);
            }
        }
    }

    /// A const parameter of a call that no explicit argument fills and no
    /// parameter type names: only argument types solve one, so neither a
    /// runtime value nor the expected result can
    /// (`types.generic.const.infer-unsolved`). Its variable becomes poison,
    /// so the call reports nothing more about it.
    pub(crate) fn unsolvable_consts(
        &mut self,
        sig: &FnSig,
        owner: DefId,
        explicit: usize,
        vars: &mut [Ty],
        n: NodeRef<'_>,
    ) {
        if !sig
            .generics
            .iter()
            .skip(explicit)
            .any(|g| g.const_type.is_some())
        {
            return;
        }
        crate::work::scan_work(1);
        let named = if let Some(named) = self.cx.global.const_input_slots(owner) {
            named
        } else {
            let (named, stable) = self.const_input_slots(
                sig.generics.len(),
                sig.params.iter().map(|(_, t)| *t),
                (owner, 0),
            );
            let named: std::sync::Arc<[bool]> = named.into();
            if stable {
                self.cx.global.remember_const_input_slots(owner, named)
            } else {
                named
            }
        };
        self.unsolvable_const_slots(&sig.generics, &named, explicit, vars, n);
    }

    /// Collect parameter identities through distinct input nodes. A local
    /// function caches this summary only when its input types are stable.
    pub(crate) fn const_input_slots(
        &self,
        count: usize,
        inputs: impl IntoIterator<Item = Ty>,
        (owner, first): (DefId, u16),
    ) -> (Vec<bool>, bool) {
        let pool = self.pool();
        crate::work::scan_work(count);
        let mut named = vec![false; count];
        let mut open: Vec<Ty> = inputs.into_iter().collect();
        let stable = open.iter().all(|&input| !pool.has_infer(input));
        let mut seen = hd_base::HashSet::default();
        while let Some(input) = open.pop() {
            crate::work::scan_work(1);
            let input = self.infer.resolve(pool, input);
            if (!pool.has_param(input) && !pool.has_infer(input)) || !seen.insert(input) {
                continue;
            }
            if let TyData::Param(p) = pool.get(input) {
                if p.owner == owner
                    && let Some(index) = p.index.checked_sub(first)
                    && let Some(present) = named.get_mut(usize::from(index))
                {
                    *present = true;
                }
            } else {
                pool.children(input, &mut open);
            }
        }
        (named, stable)
    }

    /// Only argument types may solve an omitted const slot. The expected
    /// result is deliberately absent from its input-mention summary.
    pub(crate) fn unsolvable_const_slots(
        &mut self,
        generics: &[hd_resolve::Generic],
        named: &[bool],
        explicit: usize,
        vars: &mut [Ty],
        n: NodeRef<'_>,
    ) {
        for (i, g) in generics.iter().enumerate().skip(explicit) {
            if g.const_type.is_some() && !named[i] {
                let name = self.cx.names.text(g.name);
                let msg = format!("write const argument `{name}` explicitly, as in `f::[4](...)`");
                self.err(Code::CannotInferType, n, &msg);
                if let Some(v) = vars.get_mut(i) {
                    *v = Ty::POISON;
                }
            }
        }
    }

    /// Records a call's type variables for the end of the body: one
    /// that is still unsolved then, with its default already filled in,
    /// is `cannot-infer-type` (`types.generic.default.unsolved`).
    /// A call with an argument that is already an error, or has type
    /// `never` because of one, reports nothing more: that error stands
    /// for the whole call.
    pub(crate) fn open_call_params(
        &mut self,
        owner: DefId,
        vars: &[Ty],
        refs: &[Ref],
        n: NodeRef<'_>,
    ) {
        let pool = self.pool();
        let poisoned = refs.iter().any(|r| {
            r.as_inst().is_none_or(|i| {
                let t = self.b.body_mut().ty[i.0 as usize];
                t == Ty::NEVER || pool.has_poison(t)
            })
        });
        if poisoned {
            return;
        }
        self.row_argument_vars(owner, vars, n);
        for &v in vars {
            self.call_params.push((v, n.index()));
        }
    }

    // ------------------------------------------------------------ calls

    pub(crate) fn call(
        &mut self,
        n: NodeRef<'_>,
        callee: NodeRef<'_>,
        al: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let args = self.args_of(Some(al));
        self.call_args(n, callee, &args, want)
    }

    /// `f[T](args)`, where `f` names a generic function and no value:
    /// type arguments written without `::` (#2749), which parse as an
    /// index of the function. One `cannot-infer-type` that says where they
    /// go, with the fix-it inserting `::`, in place of the unsolved
    /// argument, the missing `Index` and the type read as a value. The
    /// arguments are still checked. Cost: one scope probe per indexed call.
    fn bracket_type_args(
        &mut self,
        callee: NodeRef<'_>,
        args: &Args<'_>,
    ) -> StageResult<Option<(Ref, Ty)>> {
        let [base, _] = callee.parts();
        if base.kind() != SyntaxKind::NameExpr {
            return Ok(None);
        }
        let s = self.sym_of(base);
        if self.find_local(s).is_some() || self.cx.init.borrow().globals.contains_key(&s) {
            return Ok(None);
        }
        let name = self.cx.names.text(s).to_owned();
        let generic = match self.scope_name(&name) {
            Some(Named::Item(d)) => matches!(
                self.cx.lookup.item(d).map(|i| &i.data),
                Some(ItemData::Fn(sig, _)) if !sig.generics.is_empty()
            ),
            _ => false,
        };
        if !generic {
            return Ok(None);
        }
        let named = args.named.iter().map(|(_, e)| e);
        for e in args
            .positional
            .iter()
            .chain(&args.after_spread)
            .chain(named)
        {
            self.expr(*e, None)?;
        }
        let msg = format!(
            "`{name}[..]` indexes the generic function `{name}`; its type arguments go after `::`, as in `{name}::[..](..)`"
        );
        self.err(Code::CannotInferType, callee, &msg);
        let at = self.cx.src.span(base);
        let at = hd_base::Span { lo: at.hi, ..at };
        self.diags.add_fix(
            "insert `::` before the type arguments",
            hd_diag::FixSafety::Exact,
            &[(at, "::")],
        );
        Ok(Some(self.poison_value(callee)))
    }

    /// `f(a): block` and `f: block` (`fn.trailing.form`,
    /// `fn.trailing.empty-parentheses`): the call with one more final
    /// argument, the block, which `check_args` checks as a zero-argument
    /// closure typed by the callee's final parameter (`crates/hd_tir/DESIGN.md`,
    /// "What The Checker Desugars").
    pub(crate) fn trailing_call(
        &mut self,
        n: NodeRef<'_>,
        head: NodeRef<'_>,
        block: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let (call, callee, al) = if head.kind() == SyntaxKind::CallExpr {
            let [callee, al] = head.parts();
            (head, callee, Some(al))
        } else {
            (n, head, None)
        };
        let mut args = self.args_of(al);
        args.trailing = Some(block);
        self.trailing_heads.push(call.index());
        let r = self.call_args(call, callee, &args, want);
        self.trailing_heads.pop();
        r
    }

    /// A call of `callee` with `args`; `n` is the call node.
    pub(crate) fn call_args(
        &mut self,
        n: NodeRef<'_>,
        callee: NodeRef<'_>,
        args: &Args<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let callee = self.named_function_callee(callee);
        let (callee, bang) = bang_callee(callee, false);
        let callee = if bang {
            self.named_function_callee(callee)
        } else {
            callee
        };
        if callee.kind() == SyntaxKind::IndexExpr
            && let Some(v) = self.bracket_type_args(callee, args)?
        {
            return Ok(v);
        }
        match callee.kind() {
            SyntaxKind::VariantExpr => self.variant_value(callee, args, want, Some(n)),
            SyntaxKind::NameExpr => {
                let s = self.sym_of(callee);
                if let Some((l, d)) = self.find_local(s) {
                    let form = self.local_forms.get(&l).cloned();
                    if let Some(form) = form {
                        let vars = self.local_generic_vars(l, &[], callee, true);
                        let (f, ft) = match &vars {
                            Some(v) => self.local_generic_inst(l, v, callee),
                            None => self.read_local(l, d, callee),
                        };
                        return self.call_value_form(
                            f,
                            ft,
                            args,
                            n,
                            bang,
                            Some(crate::local::LocalCall {
                                local: l,
                                form: &form,
                                vars,
                                want,
                            }),
                        );
                    }
                    // A call of a crossing parameter is its one use
                    // (`fn.crossing.parameter.uses`).
                    self.crossing_uses.insert(callee.index());
                    let (f, ft) = self.read_local(l, d, callee);
                    return self.call_value(f, ft, args, n, bang);
                }
                // A top-level binding holding a function value
                // (`names.module.declarations`, `module.init.binding`).
                if let Some((f, ft)) = self.global_get(s, callee) {
                    return self.call_value(f, ft, args, n, bang);
                }
                let text = self.cx.names.text(s).to_owned();
                if let Some(p) = Prim::ALL.iter().find(|p| p.name() == text) {
                    return self.conversion(Ty::prim(*p), args, n);
                }
                // `types.cast.family`: the numeric bound establishes a cast
                // target; monomorphization supplies its concrete primitive.
                if let Some(to) = self.type_param(&text)
                    && matches!(self.pool().get(to), TyData::Param(_))
                    && self.cast_numeric(to)
                {
                    return self.conversion(to, args, n);
                }
                if let Some(Named::Item(def)) = self.scope_name(&text)
                    && let Some(item) = self.cx.lookup.item(def)
                {
                    self.note_use(def, &[], callee);
                    return self.call_item(item, &[], args, n, bang, want);
                }
                if self.is_poison_name(&text) {
                    return Ok(self.poison_value(n));
                }
                if text == "loop" && n.kind() == SyntaxKind::TrailingCallExpr {
                    let msg = "`loop` is not defined; write 'while true:' for an endless loop";
                    self.err(Code::UnknownName, callee, msg);
                } else {
                    self.unknown_name(&text, callee, NameUse::Call);
                }
                if text == "loop"
                    && !bang
                    && n.kind() == SyntaxKind::TrailingCallExpr
                    && self.cx.src.tkind(self.cx.src.first(callee)) == Some(TokenKind::Ident)
                {
                    self.diags.add_fix(
                        "replace `loop:` with `while true:`",
                        hd_diag::FixSafety::Exact,
                        &[(self.cx.src.span(callee), "while true")],
                    );
                }
                Ok((Ref(NONE), Ty::POISON))
            }
            SyntaxKind::TypeArgsExpr => {
                let [inner, tl] = callee.parts();
                // `f!::[T](..)`: the bang sits before the type arguments,
                // inside the type-argument node (`grammar.expr.bang-suffix`).
                let inner = self.named_function_callee(inner);
                let (inner, bang) = bang_callee(inner, bang);
                let inner = if bang {
                    self.named_function_callee(inner)
                } else {
                    inner
                };
                let explicit = self.callee_targs(inner, tl)?;
                // `f::[T](..)` of a generic local function.
                if let Some(l) = self.local_generic_named(inner) {
                    let vars = self.local_generic_vars(l, &explicit, callee, true);
                    let (f, ft) = match &vars {
                        Some(v) => self.local_generic_inst(l, v, callee),
                        None => (Ref(NONE), Ty::NEVER),
                    };
                    return match self.local_forms.get(&l).cloned() {
                        Some(form) => self.call_value_form(
                            f,
                            ft,
                            args,
                            n,
                            bang,
                            Some(crate::local::LocalCall {
                                local: l,
                                form: &form,
                                vars,
                                want,
                            }),
                        ),
                        None => self.call_value(f, ft, args, n, bang),
                    };
                }
                let segs = self.segments_expr(inner);
                if segs.first().is_some_and(|s| self.is_poison_name(s)) {
                    return Ok(self.poison_value(n));
                }
                match self
                    .resolve_path(&segs)
                    .and_then(|def| self.cx.lookup.item(def))
                {
                    Some(item)
                        if matches!(
                            &item.data,
                            ItemData::Fn(_, _)
                                | ItemData::Struct(_, _)
                                | ItemData::Builtin(_)
                                | ItemData::Enum { .. }
                                | ItemData::Newtype(..)
                                | ItemData::Alias { .. }
                        ) =>
                    {
                        self.note_use(item.def, &[], inner);
                        self.call_item(item, &explicit, args, n, bang, want)
                    }
                    _ if matches!(inner.kind(), SyntaxKind::FieldExpr | SyntaxKind::PathExpr) => {
                        self.member_call(n, inner, args, bang, want, explicit)
                    }
                    None if inner.kind() == SyntaxKind::NameExpr
                        && self.find_local(self.sym_of(inner)).is_none() =>
                    {
                        Ok(self.undefined_path(&segs, callee))
                    }
                    // An item that names no function or constructor, such as a
                    // trait: the call is of something that is not a function,
                    // as it is without the type arguments.
                    Some(_) => {
                        let msg = format!("`{}` is not a function", segs.join("."));
                        self.err(Code::NotCallable, callee, &msg);
                        Ok((Ref(NONE), Ty::POISON))
                    }
                    // A local value: a function value has no type parameters, so
                    // any type argument is one too many (`argument-count`). The
                    // call is still checked without them.
                    None => {
                        self.err(
                            Code::ArgumentCount,
                            tl,
                            "a function value takes no type arguments",
                        );
                        let (f, ft) = self.expr(inner, None)?;
                        self.call_value(f, ft, args, n, bang)
                    }
                }
            }
            SyntaxKind::FieldExpr | SyntaxKind::PathExpr => {
                self.member_call(n, callee, args, bang, want, vec![])
            }
            _ => {
                let (f, ft) = self.expr(callee, None)?;
                self.call_value(f, ft, args, n, bang)
            }
        }
    }

    /// The type a newtype value wraps, with the newtype's arguments
    /// applied; `None` for a value of any other type.
    fn newtype_base(&self, t: Ty) -> Option<Ty> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        let (def, args) = pool.adt(t)?;
        let Some(ItemData::Newtype(inner, _)) = self.cx.lookup.item(def).map(|i| &i.data) else {
            return None;
        };
        Some(pool.subst_owner(*inner, def, pool.list_items(args)))
    }

    /// The base type's constructor unwraps a newtype value `r` of type `t`
    /// (`types.newtype.construct`).
    fn unwrap_newtype(
        &mut self,
        r: Ref,
        t: Ty,
        to: Ty,
        arg: NodeRef<'_>,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let inner = self.newtype_base(t)?;
        if !self.can_unify(inner, to) {
            return None;
        }
        self.expect_ty(inner, to, arg, "conversion", ExpectPosition::General);
        Some((self.b.field(r, 0, ReadMode::Use, to, n.index()), to))
    }

    /// A call of the struct, enum or alias `name`, which expands to
    /// `to`. Only the unwrapping of a newtype is a call of a type name
    /// (`types.newtype.construct`); any other is a type used as a value
    /// (`names.type-as-value`).
    fn type_name_call(
        &mut self,
        name: &str,
        to: Ty,
        args: &Args<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        if let [e] = args.positional.as_slice()
            && args.named.is_empty()
            && args.spread.is_none()
            && args.trailing.is_none()
        {
            let (r, t) = self.expr(*e, None)?;
            if let Some(v) = self.unwrap_newtype(r, t, to, *e, n) {
                return Ok(v);
            }
            if matches!(self.infer.resolve(self.pool(), t), Ty::POISON | Ty::NEVER) {
                return Ok((Ref(NONE), self.infer.resolve(self.pool(), t)));
            }
        }
        let msg = format!("`{name}` is a type, not a value");
        self.err(Code::TypeUsedAsValue, n, &msg);
        Ok((Ref(NONE), Ty::POISON))
    }

    /// Whether `t` is a type the numeric cast table lists: an integer or
    /// floating-point type, a numeric literal, or a numeric type parameter.
    /// `char` and `bool` are not in the table.
    fn cast_numeric(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.infer.shallow(pool, t);
        match pool.get(t) {
            TyData::Prim(p) => p.is_integer() || p.is_float(),
            _ => self.numeric(t),
        }
    }

    /// The one positional argument of a conversion; any other count is
    /// the general `argument-count`
    /// error, after each argument is checked.
    fn one_argument<'t>(
        &mut self,
        args: &Args<'t>,
        name: &str,
        n: NodeRef<'_>,
    ) -> StageResult<Option<NodeRef<'t>>> {
        if let [e] = args.positional.as_slice() {
            return Ok(Some(*e));
        }
        for e in &args.positional {
            self.expr(*e, None)?;
        }
        let msg = format!("`{name}` takes 1 argument");
        self.err(Code::ArgumentCount, n, &msg);
        Ok(None)
    }

    /// A numeric cast `to(e)` whose argument has the nonnumeric type `t`:
    /// no cast, by `types.cast.nonnumeric`, and the message names the
    /// argument's type. A reference to a number is the usual case (a map
    /// loop's `&V`): a cast keeps an explicit `*` (`ref.read.auto.explicit`),
    /// so the fix inserts one.
    fn nonnumeric_cast_argument(&mut self, to: Ty, t: Ty, e: NodeRef<'_>, n: NodeRef<'_>) {
        if matches!(self.resolved(t), Ty::POISON | Ty::NEVER) {
            return;
        }
        let (target, arg) = (self.show(to), self.show(t));
        let Some((inner, _)) = self.ref_of(t).filter(|(i, _)| self.cast_numeric(*i)) else {
            let msg = format!("`{target}(...)` converts a number, and this argument is {arg}");
            self.err(Code::NotCallable, n, &msg);
            return;
        };
        let msg = format!(
            "`{target}(...)` converts a number, and this argument is {arg}; a cast does not read through a reference, so read the {} with `*`",
            self.show(inner)
        );
        self.err(Code::NotCallable, n, &msg);
        let lo = self.cx.src.span(e).lo;
        let at = hd_base::Span {
            file: self.cx.src.file,
            lo,
            hi: lo,
        };
        let title = format!("read the {} with `*`", self.show(inner));
        self.diags
            .add_fix(&title, hd_diag::FixSafety::Suggestion, &[(at, "*")]);
    }

    /// Check an unsuffixed integer literal against every primitive admitted
    /// by a numeric parameter. Inspect only its unary/parenthesis spine and
    /// digits: O(spine + literal bytes), without instance obligations.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn family_integer_literal(
        &mut self,
        to: Ty,
        e: NodeRef<'_>,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let to = self.resolved(to);
        if !matches!(self.pool().get(to), TyData::Param(_)) || !self.cast_numeric(to) {
            return None;
        }
        let mut core = e;
        let mut negative = false;
        loop {
            match core.kind() {
                SyntaxKind::ParenExpr => core = core.children().next()?,
                SyntaxKind::UnaryExpr => {
                    match self.cx.src.tkind(self.cx.src.first(core))? {
                        TokenKind::Plus => {}
                        TokenKind::Minus => negative = !negative,
                        _ => return None,
                    }
                    core = core.children().next()?;
                }
                _ => break,
            }
        }
        if core.kind() != SyntaxKind::LiteralExpr
            || self.cx.src.tkind(self.cx.src.first(core)) != Some(TokenKind::Number)
        {
            return None;
        }
        let text = self.cx.src.text(self.cx.src.first(core));
        let (digits, suffix) = crate::literals::split_suffix(text);
        if !suffix.is_empty() {
            return None;
        }
        let digits = digits.replace('_', "");
        let radix = crate::literals::radix_digits(&digits);
        if radix.is_none() && !crate::literals::decimal_digits(&digits) {
            return None;
        }
        let known = self.cx.names.known;
        let integer = self.env.first_clause(to, known.integer).is_some();
        let float = self.env.first_clause(to, known.float).is_some();
        let magnitude = match radix {
            Some((radix, digits)) => u128::from_str_radix(digits, radix).ok(),
            None => digits.parse::<u128>().ok(),
        };
        // Integer is the common interval of signed i8 and unsigned types.
        // Num admits those integers as well as both float widths.
        let fits = magnitude.is_some_and(|m| {
            if integer || !float {
                !negative && m <= i8::MAX as u128
            } else {
                // Every finite f32 integer fits u128 (f32::MAX < 2^128).
                // The finite guard excludes saturating-cast false positives.
                let value = m as f32;
                value.is_finite() && value as u128 == m
            }
        });
        if !fits {
            let reason = if integer || !float {
                "the signed i8 and unsigned integer types"
            } else {
                "f32 exactly and finitely"
            };
            let msg = format!(
                "integer literal must fit every type admitted by `{}`: it must fit {reason}",
                self.show(to)
            );
            self.err(Code::IntegerLiteralRange, e, &msg);
            return Some(self.poison(e));
        }
        let magnitude = magnitude?;
        let (source, bits) = if integer || !float {
            (Ty::prim(Prim::U64), u64::try_from(magnitude).ok()?)
        } else {
            let value = f64::from(magnitude as f32);
            (
                Ty::prim(Prim::F64),
                if negative { -value } else { value }.to_bits(),
            )
        };
        let value = self.b.const_value(source, bits);
        Some((
            self.b.prim(PrimOp::Conv as u32, &[value], to, n.index()),
            to,
        ))
    }

    /// `i64(x)`: a numeric conversion.
    fn conversion(&mut self, to: Ty, args: &Args<'_>, n: NodeRef<'_>) -> StageResult<(Ref, Ty)> {
        if let Some(spread) = args.spread {
            // `types.cast.argument`: a cast takes one written argument,
            // never an argument list expanded from a tuple.
            for e in args
                .positional
                .iter()
                .chain([&spread])
                .chain(&args.after_spread)
            {
                self.expr(*e, None)?;
            }
            let msg = format!("`{}` takes 1 argument without a spread", self.show(to));
            self.err(Code::ArgumentCount, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        // A numeric target is never a zero-argument function
        // (`grammar.call.trailing-block.eligible`).
        if let Some(block) = args.trailing {
            let w = self.trailing_param(None, &self.show(to), n);
            self.trailing_closure(block, w, false)?;
        }
        let Some(e) = self.one_argument(args, &self.show(to), n)? else {
            return Ok((Ref(NONE), Ty::POISON));
        };
        if let Some(value) = self.family_integer_literal(to, e, n) {
            return Ok(value);
        }
        let (r, t) = self.expr(e, None)?;
        // A newtype converts to the type it wraps (`string(path)`), and
        // to no other: `f64(m)` of a newtype over `i32` is no cast
        // (`types.cast.nonnumeric`).
        if let Some(v) = self.unwrap_newtype(r, t, to, e, n) {
            return Ok(v);
        }
        // Only a numeric-to-numeric call is a cast (`types.cast.nonnumeric`);
        // any other constructor-style call of a primitive type is a call of
        // something that is not a function.
        if !self.cast_numeric(to) {
            let msg = format!(
                "`{}` is not a function: only numeric types convert by a constructor-style call",
                self.show(to)
            );
            self.err(Code::NotCallable, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        if !self.cast_numeric(t) {
            self.nonnumeric_cast_argument(to, t, e, n);
            return Ok((Ref(NONE), Ty::POISON));
        }
        // A literal argument takes the target's type directly.
        if self.b.const_of(r).is_some()
            && matches!(
                self.infer.kind_of(self.pool(), t),
                Some(VarKind::IntLit | VarKind::SignedIntLit | VarKind::FloatLit)
            )
            && self.can_unify(t, to)
        {
            self.expect_ty(t, to, e, "conversion", ExpectPosition::General);
            return Ok((r, to));
        }
        Ok((self.b.prim(PrimOp::Conv as u32, &[r], to, n.index()), to))
    }

    /// A call of a function value.
    pub(crate) fn call_value(
        &mut self,
        f: Ref,
        ft: Ty,
        args: &Args<'_>,
        n: NodeRef<'_>,
        bang: bool,
    ) -> StageResult<(Ref, Ty)> {
        self.call_value_form(f, ft, args, n, bang, None)
    }

    /// Whether the bounds of a type parameter make it a read-only `Fn`
    /// value (`Some(true)`), an `FnMut` value only (`Some(false)`), or
    /// neither.
    /// `fn.trait.bound-closure`: a closure or concrete function value
    /// passed for a parameter bounded by `Fn` or `FnMut` has the bound's
    /// signature, its row included. A mismatch is the argument's
    /// `type-mismatch`; the argument then poisons the type parameter, so
    /// the bound and any method chained on the result report nothing more.
    /// A caller's own type parameter is left to the bound check.
    /// `open`: the parameter's type is still unsolved, so the closure
    /// solves it with its own type (`fn.closure.own-type`); a type an earlier
    /// argument or the expected result solved it to is checked as before.
    fn bounded_closure(
        &mut self,
        r: Ref,
        t: Ty,
        bounded: Option<FnWant>,
        e: NodeRef<'_>,
        open: bool,
    ) -> (Ref, Ty) {
        let Some(FnWant {
            ty: want,
            read_only,
            ..
        }) = bounded
        else {
            return (r, t);
        };
        let pool = self.pool();
        let concrete = matches!(
            pool.get(self.resolved(self.infer.resolve(pool, t))),
            TyData::Fn { .. }
        );
        if e.kind() != SyntaxKind::ClosureExpr && !concrete {
            return (r, t);
        }
        // A suspending closure keeps its own suspending type: its lowered
        // constructor meets the bound (`fn.trait.suspend-weaken`), as a
        // suspending function's does, so no `Coerce` adapts it.
        if open
            && e.kind() == SyntaxKind::ClosureExpr
            && let Some(lowered) = self.suspend_ctor(t, want)
            && self.can_unify(lowered, want)
        {
            let (a, b) = (self.norm_ty(lowered), self.norm_ty(want));
            let _ = self.infer.unify(pool, a, b);
            let sig = self.resolved(self.infer.resolve(pool, t));
            if let Some(own) = self.closure_type(r, sig, read_only) {
                return (r, own);
            }
        }
        // The bound's result may be a type parameter the closure, or the
        // trailing block, solves, as `R` of `F < Fn(T) -> R`: once it is
        // the closure's result, the bound's map is the one the closure
        // took from it (`fn.closure.lifetime.return.scoped`), so the two
        // types are one and the argument stays the closure literal.
        let want = match (
            pool.get(want),
            pool.get(self.resolved(self.infer.resolve(pool, t))),
        ) {
            (TyData::Fn { result, .. }, TyData::Fn { result: got, .. })
                if matches!(e.kind(), SyntaxKind::ClosureExpr | SyntaxKind::Block)
                    && !pool.has_ref(self.infer.resolve(pool, result))
                    && pool.has_ref(self.infer.resolve(pool, got)) =>
            {
                let snap = self.infer.snapshot();
                if self.infer.unify(pool, result, got).is_ok() {
                    self.infer.resolve(pool, want)
                } else {
                    self.infer.rollback(snap);
                    want
                }
            }
            _ => want,
        };
        let before = self.diags.len();
        let r = self.coerce(r, t, want, e, "argument", ExpectPosition::General);
        if self.diags.len() > before {
            (r, Ty::POISON)
        } else if open
            && e.kind() == SyntaxKind::ClosureExpr
            && let Some(own) = self.closure_type(r, want, read_only)
        {
            (r, own)
        } else {
            // The value takes the bound's signature, its row included: a
            // row the value does not need still fills the bound's
            // (`req.row.subsume`).
            (r, want)
        }
    }

    /// The own type of closure literal `r`, written for a bare type
    /// parameter whose bound gives it signature `sig` (`fn.closure.own-type`):
    /// the closure of its sub-body at the arguments of the instance that
    /// makes it ([`Self::closure_args`]), with its captures' types and
    /// whether it changes one (`fn.trait.read-only`). Every closure literal
    /// has one, in every body kind and through every signature. `None`
    /// keeps `sig` for a closure the bound's signature had to adapt (a
    /// `Coerce`), and one that changes a capture where `read_only` asks
    /// `Fn`, which `not-writable` reports.
    /// Cost: one pass over its captures and the item's generics.
    pub(crate) fn closure_type(&mut self, r: Ref, sig: Ty, read_only: bool) -> Option<Ty> {
        let i = r.as_inst()?.0 as usize;
        let body = self.b.body_mut();
        if body.tags[i] != Tag::Closure || body.is_instantiation(i) {
            return None;
        }
        let (item, sub, syn) = (body.item, body.data[i][0], body.syn[i]);
        self.cx
            .closure_sources
            .record(item, sub, self.cx.src.file, syn);
        let writes = self.closure_writes.contains_key(&syn);
        if writes && read_only {
            return None;
        }
        let rec = body.record(body.data[i][1]);
        let (start, n) = (rec[0] as usize, rec[1] as usize);
        let captures: Vec<Ty> = body.cap_local[start..start + n]
            .iter()
            .map(|l| body.local_ty[l.idx()])
            .collect();
        let pool = self.pool();
        let own = pool.intern_ty(&TyData::Closure {
            item,
            sub,
            args: self.closure_args(),
            sig,
            captures: pool.list(&captures),
            writes,
        });
        self.b.body_mut().ty[i] = own;
        Some(own)
    }

    /// The arguments of the instance whose code a closure literal checked
    /// here is, as collection keys it: the generics owner's parameters as
    /// its own instance's arguments (a default's owner, as
    /// `hd_mono::ProgramEnv::generics_owner` says), then, inside a generic
    /// local function, the owner's parameters through the innermost such
    /// function's own. Inner functions number their parameters after the
    /// outer ones', so the innermost one's last parameter ends the list.
    /// A sibling function's parameter, which the closure cannot name, is
    /// `void`: as rustc keys `walk::<&str>::{closure#0}` by its parent's
    /// arguments alone, the type names only the parameters in scope, so an
    /// instance's closure type is closed. Collection keys the instance by
    /// `hd_mono::lifted_args` of these arguments.
    /// Cost: O(the owner's generics and the local functions' parameters).
    fn closure_args(&self) -> TyList {
        let (pool, lookup, owner) = (self.pool(), self.cx.lookup, self.gen_owner);
        let param = |owner: DefId, index: usize| {
            let index = u16::try_from(index).unwrap_or(u16::MAX);
            pool.intern_ty(&TyData::Param(ParamRef { owner, index }))
        };
        let mut out = Vec::new();
        let it = lookup.item(owner);
        if let Some(ItemData::Method { owner: parent, .. }) = it.map(|it| &it.data)
            && let Some(o) = lookup.item(*parent)
        {
            // Match Names::record_params: a trait's Self precedes its
            // declared generics; every other owner's generics start at zero.
            let shift = usize::from(matches!(&o.data, ItemData::Trait(_)));
            out.extend((0..o.generics.len() + shift).map(|i| param(*parent, i)));
        }
        // A function's parameters are its signature's; a struct's, whose
        // field default makes the closure, its declaration's.
        let declared = it.map_or(0, |it| {
            it.sig().map_or(it.generics.len(), |s| s.generics.len())
        });
        let ranges = self.generic_sources.iter().map(|g| {
            let first = usize::from(g.first);
            first..first + g.params.len()
        });
        let local = ranges.clone().next_back().map_or(0, |r| r.end);
        out.extend((0..declared.max(local)).map(|i| {
            if i < declared || ranges.clone().any(|r| r.contains(&i)) {
                param(owner, i)
            } else {
                Ty::VOID
            }
        }));
        pool.list(&out)
    }

    /// Whether parameter type `w` is an inference variable nothing has
    /// solved yet.
    pub(crate) fn open_param(&self, w: Ty) -> bool {
        let pool = self.pool();
        matches!(pool.get(self.infer.shallow(pool, w)), TyData::Infer(_))
    }

    pub(crate) fn fn_bound_read_only(&self, bounds: &[Ty]) -> Option<bool> {
        let pool = self.pool();
        let known = &self.cx.names.known;
        let mut found = None;
        for &b in bounds {
            if let TyData::TraitValue { def, .. } = pool.get(b) {
                if def == known.fn_trait {
                    return Some(true);
                }
                if def == known.fn_mut_trait {
                    found = Some(false);
                }
            }
        }
        found
    }

    /// `fn.trait.read-only`: the value `r` of type `t`, passed or stored
    /// where a type parameter bounded by `Fn` is expected. A function
    /// item and a closure written there that changes no capture implement
    /// `Fn`; a closure that changes one, and any other `fn(...)` value,
    /// implement only `FnMut`. A value of a closure's own type, written
    /// anywhere, implements what its closure does (`fn.closure.type.call`).
    pub(crate) fn check_read_only_fn(&mut self, r: Ref, t: Ty, e: NodeRef<'_>) {
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, t));
        let own_writes = match pool.get(t) {
            TyData::Closure { writes, .. } => Some(writes),
            _ => None,
        };
        if own_writes == Some(false) {
            return;
        }
        let t = self.fn_view(t);
        if !matches!(
            pool.get(t),
            TyData::Fn {
                suspends: false,
                ..
            }
        ) {
            return;
        }
        let mut cur = r;
        let (tag, syn) = loop {
            let Some(i) = cur.as_inst() else {
                return;
            };
            let body = self.b.body_mut();
            let i = i.0 as usize;
            match body.tags[i] {
                Tag::Coerce => cur = Ref(body.data[i][0]),
                Tag::Closure if body.is_instantiation(i) => break (Tag::Read, body.syn[i]),
                tag => break (tag, body.syn[i]),
            }
        };
        match tag {
            Tag::ItemRef | Tag::Poison => {}
            Tag::Closure => {
                if let Some(&l) = self.closure_writes.get(&syn) {
                    let name = self.cx.names.text(self.b.body_mut().local_name[l.idx()]);
                    let what = if name == "$receiver" {
                        "this method reference changes its receiver".to_owned()
                    } else {
                        format!("this closure changes its capture `{name}`")
                    };
                    let msg = format!(
                        "{what}, but a value passed for an `Fn` bound only reads its captures; the parameter's bound must be `FnMut` to allow it"
                    );
                    self.err(Code::NotWritable, e, &msg);
                }
            }
            _ if own_writes.is_some() => {
                self.err(
                    Code::UnsatisfiedTraitBound,
                    e,
                    "this value's closure changes a capture, so its type implements only `FnMut`, but this parameter's bound is `Fn`; the bound must be `FnMut` to allow it",
                );
            }
            _ => {
                let msg = format!(
                    "a {} value implements only `FnMut`, since it may change its captures, but this parameter's bound is `Fn`; pass a function by name or write the closure here",
                    self.show(t)
                );
                self.err(Code::UnsatisfiedTraitBound, e, &msg);
            }
        }
    }

    /// `fn.trait.mut.call`: a call of a value whose bound is `FnMut` only
    /// changes the value, so the callee must be a writable place (a `let
    /// mut` binding, a `mut` parameter, a field reached through `&mut`) or
    /// a temporary. The place's binding counts as changed.
    fn fn_mut_callee(&mut self, f: Ref, n: NodeRef<'_>) {
        if self.is_fresh(f) || self.place_writable_quiet(f) {
            if let Some(l) = self.place_root_local(f) {
                self.note_capture_write_of(l);
                self.changed_locals.push(l);
            }
            return;
        }
        // A binding read whole, as a closure's own type held by `:=`
        // (`fn.closure.type.call`), is named, with the fix that makes it
        // writable.
        let direct = f
            .as_inst()
            .and_then(|i| self.b.body_mut().local_read(i.0 as usize))
            .filter(|l| !self.using_locals.contains(*l));
        let why = direct.map_or(Unwritable::NotAPlace, Unwritable::Local);
        self.why_unwritable(why, Use::FnMutCall, n);
    }

    /// The concrete function type exposed by a value's `Fn[I, O, $R]` or
    /// `FnMut[I, O, $R]` bound, and whether only `FnMut` holds. The solver
    /// teaches the three fresh arguments from either a parameter's
    /// environment clause or a concrete function type's compiler-supplied
    /// implementation.
    fn fn_bound_type(&mut self, self_ty: Ty) -> StageResult<Option<(Ty, bool)>> {
        let pool = self.pool();
        let mut args: Vec<Ty> = (0..3)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let mut only_mut = false;
        let mut answer = Answer::OutOfFuel;
        for trait_ in [
            self.cx.names.known.fn_trait,
            self.cx.names.known.fn_mut_trait,
        ] {
            let tref = TraitRef {
                trait_,
                self_ty,
                args: pool.list(&args),
            };
            answer = self.solve(tref)?;
            if matches!(answer, Answer::Holds { .. }) {
                break;
            }
            only_mut = true;
        }
        let Answer::Holds { learned, .. } = answer else {
            return Ok(None);
        };
        let _ = self.infer.unify_batch(pool, &learned);
        for t in &mut args {
            *t = self.infer.resolve(pool, *t);
        }
        let [input, output, row] = args.as_slice() else {
            return Ok(None);
        };
        let TyData::Row(row) = pool.get(*row) else {
            return Ok(None);
        };
        // The bound's map: the one its declaration writes, as a closure
        // written for the parameter takes it, else elision's
        // (`fn.type.lifetime.elide`). A result that borrows the elided
        // `&mut` input keeps that input borrowed, as for a named function
        // (`fn.type.lifetime.result.param`, #3094).
        let declared = match pool.get(self_ty) {
            TyData::Param(p) => self
                .cx
                .lookup
                .item(p.owner)
                .and_then(|item| item.generics.get(usize::from(p.index)).cloned())
                .and_then(|generic| fn_bound_want(self, &generic, &|t| t))
                .and_then(|want| match pool.get(want.ty) {
                    TyData::Fn {
                        params,
                        result,
                        deps,
                        ..
                    } if pool.list_items(params) == [*input] && result == *output => Some(deps),
                    _ => None,
                }),
            _ => None,
        };
        let deps = declared.unwrap_or_else(|| pool.fn_deps_written(&[*input], *output, &[]));
        let ft = pool
            .fn_ty(pool.list(&[*input]), *output, row)
            .inputs(Inputs::Tuple)
            .deps(deps)
            .intern();
        Ok(Some((ft, only_mut)))
    }

    /// A call of a function value, or of a local function by its name
    /// (`form`, with its type arguments if generic): the call then takes
    /// named arguments and omits parameters that have defaults.
    pub(crate) fn call_value_form(
        &mut self,
        f: Ref,
        ft: Ty,
        args: &Args<'_>,
        n: NodeRef<'_>,
        bang: bool,
        form: Option<crate::local::LocalCall<'_>>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        // A callee that already failed has been reported.
        if f.0 == NONE && ft == Ty::NEVER {
            return Ok((f, ft));
        }
        // A callee of a type that failed to resolve has been reported; its
        // arguments are still checked.
        if self.infer.resolve(pool, ft) == Ty::POISON {
            for e in &args.positional {
                self.expr(*e, Some(Ty::POISON))?;
            }
            return Ok((Ref(NONE), Ty::POISON));
        }
        // `expr.call.ref-read`: read a referenced function before checking
        // its call, just as an explicit `(*route)(args)` does. Other
        // referent types keep their existing callable checks.
        let (f, ft) = match self.ref_of(ft) {
            Some((inner, _))
                if matches!(
                    pool.get(self.resolved(self.infer.resolve(pool, inner))),
                    TyData::Fn { .. }
                ) =>
            {
                self.emit_deref(f, ft, n.index())
            }
            _ => (f, ft),
        };
        let full = ft;
        let mut ft = self.infer.resolve(pool, ft);
        // `s!()` on a stored suspension: a suspension point.
        let suspend = self.cx.names.known.suspend;
        if let TyData::Adt(AdtId::Declared(def), sa) = pool.get(ft)
            && def == suspend
            && bang
            && args.positional.is_empty()
            && args.trailing.is_none()
        {
            let t = pool.list_items(sa).first().copied().unwrap_or(Ty::POISON);
            self.check_bang(true, n);
            let empty = self.b.call_args_record(&[], hd_tir::ir::Providers::None);
            return Ok((self.b.emit(Tag::AwaitValue, f.0, empty, t, n.index()), t));
        }
        // A value of a closure's own type is called as its signature
        // (`fn.closure.own-type`), through `&mut` when it changes a capture.
        if let TyData::Closure { sig, writes, .. } = pool.get(ft) {
            if writes {
                self.fn_mut_callee(f, n);
            }
            ft = sig;
        }
        if !matches!(pool.get(ft), TyData::Fn { .. })
            && let Some((bound, only_mut)) = self.fn_bound_type(ft)?
        {
            if only_mut {
                self.fn_mut_callee(f, n);
            }
            self.fn_bounds.insert(ft, bound);
            ft = bound;
        }
        // A literal callee takes its class's default type
        // (`types.literal.local.default`), which is not callable.
        if let Some(d) = self
            .infer
            .kind_of(pool, ft)
            .and_then(VarKind::literal_default)
        {
            let _ = self.infer.unify(pool, ft, d);
            ft = d;
        }
        let TyData::Fn {
            params,
            result,
            row,
            suspends,
            inputs,
            deps: _,
        } = pool.get(ft)
        else {
            // The call does not infer its callee (`expr.call.callee-unknown`).
            if matches!(pool.get(ft), TyData::Infer(_)) {
                self.err(
                    Code::CannotInferType,
                    n,
                    "the type of this callee is not known here: annotate the value it comes from",
                );
                // Reported once, here: what left it open says nothing more.
                self.infer.rebind(pool, ft, Ty::POISON);
                for e in &args.positional {
                    self.expr(*e, Some(Ty::POISON))?;
                }
                return Ok((Ref(NONE), Ty::POISON));
            }
            if !bang && self.is_applicable(ft)? {
                return self.apply_call((f, full), args, n);
            }
            let msg = format!("{} is not a function", self.show(ft));
            self.err(Code::NotCallable, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        };
        if let Some(call) = &form
            && let Some(vars) = &call.vars
        {
            let explicit = n
                .children()
                .next()
                .filter(|callee| callee.kind() == SyntaxKind::TypeArgsExpr)
                .and_then(|callee| Src::child(callee, SyntaxKind::TypeArgumentList))
                .map_or(0, |list| {
                    list.children().filter(|arg| arg.kind().is_type()).count()
                });
            self.local_ref_call_targs
                .push((n.index(), vars.clone(), explicit));
        }
        let form = form.filter(|_| inputs == Inputs::Fixed);
        if !args.named.is_empty() && form.is_none() {
            // A function value has no parameter names (`fn.ref.value`), so
            // every named argument names no parameter (`fn.arg.unknown-name`).
            for (pname, e) in &args.named {
                let msg = format!(
                    "a function value has no parameter names, so `{pname}=` names none; pass it by position"
                );
                self.err(Code::UnknownNamedArgument, *e, &msg);
            }
            return Ok((Ref(NONE), Ty::POISON));
        }
        let ps = pool.list_items(params);
        let refs = if let Some(call) = &form {
            let form = call.form;
            let formals: Vec<(Symbol, Ty)> =
                form.names.iter().copied().zip(ps.iter().copied()).collect();
            let defaults: Vec<bool> = form.defaults.iter().map(Option::is_some).collect();
            // Local parameters use the instantiated function type.
            let inferred: Vec<Vec<usize>> = vec![Vec::new(); formals.len()];
            let parameter_hints = self.parameter_hints(result, &formals, call.want)?;
            let formals = Formals {
                hints: &parameter_hints,
                params: &formals,
                defaults: &defaults,
                variadic: false,
                inferred: &inferred,
                closure_wants: None,
                destination: ArgumentDestination::Call,
                crossing: &[],
            };
            self.local_defaults = Some(crate::local::LocalDefaults {
                defaults: form.defaults.clone(),
                vars: call.vars.clone(),
            });
            self.check_args(&formals, 0, args, n, &form.name)?
        } else if inputs == Inputs::Tuple {
            match self.tuple_inputs_args(ft, ps[0], args, n)? {
                Some(refs) => refs,
                None => return Ok((Ref(NONE), Ty::POISON)),
            }
        } else {
            // Inputs that end in a rest element are collected as a vararg
            // call collects them (`fn.type.rest-call`).
            let formals: Vec<(Symbol, Ty)> = ps
                .iter()
                .enumerate()
                .map(|(i, t)| (self.cx.names.syms.intern(&format!("${i}")), *t))
                .collect();
            let defaults = vec![false; ps.len()];
            // Function values keep today's behavior: without a declaration
            // there is no explicit/inferred split to read.
            let inferred: Vec<Vec<usize>> = vec![Vec::new(); formals.len()];
            let formals = Formals {
                hints: &[],
                params: &formals,
                defaults: &defaults,
                variadic: inputs == Inputs::Rest,
                inferred: &inferred,
                closure_wants: None,
                destination: ArgumentDestination::Call,
                crossing: &[],
            };
            self.check_args(&formals, 0, args, n, "the function value")?
        };
        if let Some(call) = &form
            && let Some(vars) = &call.vars
        {
            self.finish_result_hint(result, call.want);
            if let Some(want) = call.want.filter(|w| self.joins.hint(*w).is_none()) {
                let mark = self.infer.snapshot();
                if self.infer.unify(pool, result, want).is_err() {
                    self.infer.rollback(mark);
                } else {
                    self.solve_nested_rows(result, want, 1);
                }
            }
            self.local_call_defaults(call.local, vars);
        }
        self.check_row(row, n);
        if !suspends {
            if bang {
                self.check_bang(false, n);
            }
            return Ok((self.value_call(f, &refs, result, n.index()), result));
        }
        // A suspending function value: a plain call is cold, a bang call
        // awaits it.
        if !bang && self.bare_step {
            return Ok(self.suspending_pipe_step(n));
        }
        let st = pool.applied(suspend, result);
        let cold = self.value_call(f, &refs, st, n.index());
        if bang {
            self.check_bang(true, n);
            let empty = self.b.call_args_record(&[], hd_tir::ir::Providers::None);
            return Ok((
                self.b
                    .emit(Tag::AwaitValue, cold.0, empty, result, n.index()),
                result,
            ));
        }
        Ok((cold, st))
    }

    /// The arguments of a call through a function value whose inputs are
    /// the tuple `input`, of an arity not known here, as in
    /// `f: Fn[Args, O, $ R]`: one positional spread of that same type
    /// (`expr.call.spread.inputs`). Where its type then solves `input` as
    /// a tuple, the spread fills each parameter with one element; else
    /// the call passes the tuple, which instantiation spreads.
    fn tuple_inputs_args(
        &mut self,
        ft: Ty,
        input: Ty,
        args: &Args<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<Option<Vec<Ref>>> {
        let pool = self.pool();
        let spread = match args.spread {
            Some(s)
                if args.positional.is_empty()
                    && args.after_spread.is_empty()
                    && args.trailing.is_none() =>
            {
                s
            }
            _ => {
                let msg = format!(
                    "{} takes its inputs `{}` as one spread, as in `f(args...)`: their arity is not known here",
                    self.show(ft),
                    self.show(input)
                );
                self.err(Code::TypeMismatch, n, &msg);
                let given = args.positional.iter().chain(&args.spread);
                for e in given.chain(&args.after_spread) {
                    self.expr(*e, None)?;
                }
                return Ok(None);
            }
        };
        // A spread supplies its own type, even when the callee's inputs
        // are a tuple parameter (`expr.call.spread.unknown`).
        let (r, t) = self.arg_value(spread, None, false)?;
        let t = self.infer.resolve(pool, t);
        if self.infer.kind_of(pool, t) == Some(VarKind::General) {
            self.err(
                Code::CannotInferType,
                spread,
                "the type of this spread operand is not known here: annotate the value",
            );
            self.infer.rebind(pool, t, Ty::POISON);
            let input = self.infer.resolve(pool, input);
            self.infer.rebind(pool, input, Ty::POISON);
            return Ok(None);
        }
        let r = self.coerce(r, t, input, spread, "argument", ExpectPosition::General);
        let solved = self.infer.resolve(pool, input);
        match pool.get(solved) {
            TyData::Adt(AdtId::Product { .. }, args) => {
                let mut refs = Vec::new();
                for (k, et) in pool.list_items(args).iter().copied().enumerate() {
                    let idx = u32::try_from(k).unwrap_or(0);
                    refs.push(self.b.field(r, idx, ReadMode::Use, et, spread.index()));
                }
                Ok(Some(refs))
            }
            _ => Ok(Some(vec![r])),
        }
    }

    /// The final parameter a trailing block fills, when it is a
    /// zero-argument function type (`fn.trailing.form`,
    /// `grammar.call.trailing-block.eligible`).
    fn trailing_takes(&self, last: Option<Ty>) -> Option<Ty> {
        let pool = self.pool();
        let t = last?;
        let r = self.infer.resolve(pool, t);
        if let TyData::Fn { params, .. } = pool.get(self.resolved(r))
            && pool.list_items(params).is_empty()
        {
            Some(t)
        } else {
            None
        }
    }

    /// The `Fn` or `FnMut` view of the final parameter, when it is a bare
    /// type parameter with a zero-argument bound, which a trailing block
    /// fills (`fn.default.final-function`).
    fn trailing_want(&self, formals: &Formals<'_>, skip: usize, rest_len: usize) -> Option<FnWant> {
        let pool = self.pool();
        let f = formals
            .closure_wants?
            .get((skip + rest_len).checked_sub(1)?)
            .copied()
            .flatten()?;
        let TyData::Fn { params, .. } = pool.get(f.ty) else {
            return None;
        };
        pool.list_items(params).is_empty().then_some(f)
    }

    /// The type of the final parameter `last` that a trailing block fills
    /// (see [`Self::trailing_takes`]). Any other callee is
    /// `trailing-block-ineligible`, reported at the call; checking
    /// continues against the poison type.
    fn trailing_param(&mut self, last: Option<Ty>, name: &str, n: NodeRef<'_>) -> Ty {
        if let Some(t) = self.trailing_takes(last) {
            return t;
        }
        let msg = format!(
            "a trailing block for `{name}`, whose final parameter is not a zero-argument function"
        );
        self.err(Code::TrailingBlockIneligible, n, &msg);
        Ty::POISON
    }

    /// Each named argument that names a parameter of `rest`, with that
    /// parameter's type.
    fn named_params<'t>(
        &self,
        rest: &[(Symbol, Ty)],
        named: &[(String, NodeRef<'t>)],
    ) -> Vec<(NodeRef<'t>, Ty)> {
        named
            .iter()
            .filter_map(|(pname, e)| {
                rest.iter()
                    .find(|p| self.cx.names.text(p.0) == pname.as_str())
                    .map(|p| (*e, p.1))
            })
            .collect()
    }

    fn constructor_args(
        &mut self,
        (target, variant): (Ty, Option<u32>),
        params: &[(Symbol, Ty)],
        args: &Args<'_>,
        n: NodeRef<'_>,
        name: &str,
        destination: ArgumentDestination,
    ) -> StageResult<Vec<Ref>> {
        let pool = self.pool();
        let mut closure_wants = vec![None; params.len()];
        if let TyData::Adt(AdtId::Declared(def), targs) = pool.get(self.infer.shallow(pool, target))
            && let Some(item) = self.cx.lookup.item(def)
        {
            // Reuse the already selected variant index; no second variant search.
            let raw: Vec<_> = match &item.data {
                ItemData::Newtype(inner, _) => vec![*inner],
                ItemData::Enum { variants, .. } => variant
                    .and_then(|index| variants.get(index as usize))
                    .map_or_default(|v| v.fields.iter().map(|f| f.ty).collect()),
                _ => Vec::new(),
            };
            let type_args = pool.list_items(targs);
            for (want, raw) in closure_wants.iter_mut().zip(raw) {
                if let TyData::Param(p) = pool.get(raw)
                    && p.owner == def
                    && let Some(generic) = item.generics.get(p.index as usize)
                {
                    *want = fn_bound_want(self, generic, &|t| pool.subst_owner(t, def, type_args));
                }
            }
        }
        let formals = Formals {
            hints: &[],
            params,
            defaults: &[],
            variadic: false,
            inferred: &[],
            closure_wants: Some(&closure_wants),
            destination,
            crossing: &[],
        };
        self.check_args(&formals, 0, args, n, name)
    }

    fn placed_arg(
        &mut self,
        e: NodeRef<'_>,
        expectation: Expectation,
        scoped_capture: bool,
        destination: ArgumentDestination,
    ) -> StageResult<(Ref, Ty)> {
        let expectation = match (destination, expectation) {
            (ArgumentDestination::Newtype(_), Expectation::Required(Some(want))) => {
                Expectation::Hint(want)
            }
            _ => expectation,
        };
        self.with_expectation(expectation, |this, want| match destination {
            // Unwrapping stores nothing. Check storage after selecting
            // construction from the argument's actual type.
            ArgumentDestination::Newtype(_) => this.expr(e, want),
            _ => match destination.storage() {
                Some(place) => this.stored_expr(e, want, place),
                None => this.arg_value(e, want, scoped_capture),
            },
        })
    }

    /// Project a soft result hint onto open parameters without binding them.
    /// Cost: the existing unifier's signature walk, then one cached resolution
    /// per parameter; no expression is checked or retried here.
    fn parameter_hints(
        &mut self,
        ret: Ty,
        params: &[(Symbol, Ty)],
        want: Option<Ty>,
    ) -> StageResult<Vec<Option<Ty>>> {
        let Some(hint) = want.and_then(|w| self.joins.hint(w)) else {
            return Ok(Vec::new());
        };
        let ret = self.normalize_deep(ret)?;
        let pool = self.pool();
        let snap = self.infer.snapshot();
        self.match_result_hint(ret, hint);
        let hints = params
            .iter()
            .map(|p| {
                let context = self.infer.resolve(pool, p.1);
                (context != p.1).then_some(context)
            })
            .collect();
        self.infer.rollback(snap);
        Ok(hints)
    }

    /// Reuse the ordinary call's partial result context: `?` can convert
    /// an error independently of the success type (`expr.try.expected.result`).
    /// Cost: one signature relation, then its immediate ADT arguments on a
    /// mismatch; each uses the existing iterative, memoized type unifier.
    fn match_result_hint(&mut self, ret: Ty, hint: Ty) -> bool {
        let pool = self.pool();
        let snap = self.infer.snapshot();
        if self.infer.unify(pool, ret, hint).is_ok() {
            return true;
        }
        self.infer.rollback(snap);
        if let (TyData::Adt(a, args), TyData::Adt(b, hints)) = (pool.get(ret), pool.get(hint))
            && a == b
        {
            for (&arg, &hint) in pool.list_items(args).iter().zip(pool.list_items(hints)) {
                let snap = self.infer.snapshot();
                if self.infer.unify(pool, arg, hint).is_err() {
                    self.infer.rollback(snap);
                }
            }
        }
        false
    }

    fn argument_expectation(
        &mut self,
        formals: &Formals<'_>,
        index: usize,
        want: Option<Ty>,
    ) -> Expectation {
        // Earlier arguments may have solved the formal since projection.
        // Actual constraints win over an incompatible soft hint.
        match formals.hints.get(index).copied().flatten() {
            Some(hint) if want.is_none_or(|w| self.can_unify(w, hint)) => Expectation::Hint(hint),
            _ => Expectation::Required(want),
        }
    }

    /// A checked function value confirms its contextual `fn` representation
    /// (`fn.closure.type.fixed`). Keep distinct closures in that shared type,
    /// rather than turning them back into distinct own types at an open `F`.
    fn contextual_function_arg(
        &mut self,
        (r, got): (Ref, Ty),
        expectation: Expectation,
        n: NodeRef<'_>,
    ) -> (Ref, Ty, bool) {
        let pool = self.pool();
        if let Expectation::Hint(hint) = expectation
            && matches!(
                pool.get(self.resolved(self.infer.shallow(pool, hint))),
                TyData::Fn { .. }
            )
            && matches!(
                pool.get(self.resolved(self.infer.shallow(pool, got))),
                TyData::Fn { .. } | TyData::Closure { .. }
            )
        {
            let r = self.coerce(r, got, hint, n, "argument", ExpectPosition::General);
            return (r, hint, true);
        }
        (r, got, false)
    }

    pub(crate) fn finish_result_hint(&mut self, ret: Ty, want: Option<Ty>) {
        let Some(hint) = want.and_then(|w| self.joins.hint(w)) else {
            return;
        };
        let pool = self.pool();
        let ret = self.infer.resolve(pool, ret);
        if pool.has_infer(ret) {
            self.match_result_hint(ret, hint);
        }
    }

    fn argument_context(&mut self, formals: &Formals<'_>, index: usize) -> Option<Ty> {
        let want = formals.params.get(index).map(|p| p.1);
        match self.argument_expectation(formals, index, want) {
            Expectation::Required(want) => want,
            Expectation::Hint(hint) => Some(hint),
        }
    }

    /// Select unwrapping from the checked argument's type, before coercing
    /// it to a constructor's stored type (`types.newtype.construct`). The
    /// stored type remains the contextual hint for literals and closures.
    fn unwrap_constructor_arg(
        &mut self,
        r: Ref,
        got: Ty,
        destination: ArgumentDestination,
        n: NodeRef<'_>,
    ) -> StageResult<Option<Ref>> {
        let ArgumentDestination::Newtype(target) = destination else {
            return Ok(None);
        };
        if let Some((value, _)) = self.unwrap_newtype(r, got, target, n, n) {
            return Ok(Some(value));
        }
        if r.0 != NONE {
            self.check_stored_value(r, got, n, "in this newtype")?;
        }
        Ok(None)
    }

    /// Keep an opaque return occurrence's variable as the expectation,
    /// even once an earlier return solved it (`fn.opaque.occurrence-no-join`).
    fn argument_ty(&mut self, ty: Ty) -> StageResult<Ty> {
        if self.strict_opaque_return(ty) {
            Ok(ty)
        } else {
            self.normalize_deep(ty)
        }
    }

    /// The parameter type an argument meets: [`Self::argument_ty`], with
    /// each projection whose self type is still open replaced by a
    /// variable. The argument fixes the self type and the variable
    /// together; a goal checks the projection once its self type is
    /// known (`types.generic.infer.projection`). A closure keeps the
    /// projection, which a later argument may fix first (§2.4 step 4).
    fn argument_want(&mut self, ty: Ty, e: NodeRef<'_>) -> StageResult<Ty> {
        let w = self.argument_ty(ty)?;
        if e.kind() == SyntaxKind::ClosureExpr || self.strict_opaque_return(ty) {
            return Ok(w);
        }
        Ok(self.open_projections(w, ProjectSite::Argument, e))
    }

    /// The marker of crossing parameter `j` when `e` is its argument
    /// (`fn.crossing.literal`): a closure literal written at the call, or
    /// the caller's own crossing parameter of the same marker, passed on
    /// whole. Anything else is reported here.
    fn crossing_arg(
        &mut self,
        formals: &Formals<'_>,
        j: usize,
        e: NodeRef<'_>,
        trailing: bool,
    ) -> Option<DefId> {
        let c = formals
            .crossing
            .iter()
            .find(|c| usize::from(c.param) == j)?;
        let forwarded = e.kind() == SyntaxKind::NameExpr
            && self.find_local(self.sym_of(e)).is_some_and(|(l, _)| {
                self.crossing_params
                    .iter()
                    .any(|&(p, m)| p == l && m == c.marker)
            });
        let known = &self.cx.names.known;
        // A trailing block is a closure literal written at the call too
        // (`fn.trailing.closure`), so it is lifted or made unique as one.
        if [known.wire, known.send].contains(&c.marker)
            && (trailing || e.kind() == SyntaxKind::ClosureExpr)
        {
            self.crossing_literals.push((e.index(), c.marker));
        }
        if forwarded {
            self.crossing_uses.insert(e.index());
        } else if !trailing && e.kind() != SyntaxKind::ClosureExpr {
            // One report: the read below is this argument's.
            self.crossing_uses.insert(e.index());
            self.err(
                Code::CrossingClosureNotLiteral,
                e,
                "a crossing parameter takes a closure written at the call; a function value hides its captures",
            );
        }
        Some(c.marker)
    }

    /// `fn.crossing.captures`: each capture of the closure `r`, written
    /// for a crossing parameter, has its marker. Each is a bound goal on
    /// the capture's type, which waits for inference as a call's bounds do.
    fn crossing_captures(
        &mut self,
        marker: Option<DefId>,
        (r, t): (Ref, Ty),
        e: NodeRef<'_>,
    ) -> Ref {
        // A bound that names no trait was reported where it is written.
        let Some(marker) = marker.filter(|&m| m != DefId::NONE) else {
            return r;
        };
        let closure = r
            .as_inst()
            .is_some_and(|i| self.b.body().tags[i.0 as usize] == hd_tir::ir::Tag::Closure);
        if !closure {
            return r;
        }
        if let Some(i) = r.as_inst() {
            self.crossing_closures.push((i.0, marker));
        }
        // `fn.crossing.no-write`: the closure would change only its copy.
        if let Some(&l) = self.closure_writes.get(&e.index()) {
            let name = self
                .cx
                .names
                .text(self.b.body().local_name[l.idx()])
                .to_owned();
            self.err(
                Code::CrossingCaptureWritten,
                e,
                &format!("this crossing closure changes its capture `{name}`, which changes only its own copy; return the new value instead"),
            );
        }
        // A `Wire` literal is passed lifted (`fn.crossing.lift`): its
        // captures are the locals that hold them for its `code`.
        let (caps, passed) = if let Some(lifted) = self.wire_pass(r, t, e) {
            lifted
        } else {
            let caps = self.closure_caps(r);
            (caps.into_iter().map(|l| self.b.local_ty(l)).collect(), r)
        };
        // A step function's captures are its parameters, each checked at
        // its declaration (`annot.step.wire`).
        let caps = if self.step_block == Some(e.index()) {
            Vec::new()
        } else {
            caps
        };
        for self_ty in caps {
            let tref = TraitRef {
                trait_: marker,
                self_ty,
                args: TyList::EMPTY,
            };
            self.note_impl_use(marker, None);
            self.pending.push(crate::body::PendingGoal {
                operand: hd_tir::ir::Ref(hd_tir::ir::NONE),
                result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                report: None,
                region_source: None,
                tref,
                at: e.index(),
                kind: crate::body::Waiting::Bound {
                    code: Code::UnsatisfiedTraitBound,
                    method: hd_base::DefId::NONE,
                    context_bound: hd_types::Ty::VOID,
                },
            });
        }
        passed
    }

    /// Checks arguments against parameters (positional, then named by
    /// parameter name), skipping `skip` leading parameters already given.
    fn check_args(
        &mut self,
        formals: &Formals<'_>,
        skip: usize,
        args: &Args<'_>,
        n: NodeRef<'_>,
        name: &str,
    ) -> StageResult<Vec<Ref>> {
        let waiting = self.pending.len();
        // The callee's default bodies, taken before any argument is checked.
        let owner = self.default_owner.take();
        let local = self.local_defaults.take();
        let rest = formals.params.get(skip..).unwrap_or(&[]);
        let variadic = formals.variadic && !rest.is_empty();
        // A vararg is the final parameter; the fixed ones come before it.
        let nfixed = rest.len() - usize::from(variadic);
        let mut slots: Vec<Option<Ref>> = vec![None; rest.len()];
        // The first argument type seen for each inferred generic: later
        // arguments for the same generic must meet it by the join.
        let mut join_first: HashMap<usize, Ty> = HashMap::default();
        let join_mark = self.diags.mark();
        // A trailing block supplies the final parameter, so positional
        // arguments fill the ones before it (`fn.trailing.arguments`).
        // A block the callee cannot take fills nothing.
        let last_want = self.trailing_want(formals, skip, rest.len());
        let last_context = (skip + rest.len())
            .checked_sub(1)
            .and_then(|index| self.argument_context(formals, index));
        let takes = args.trailing.is_some()
            && !rest.is_empty()
            && (last_want.is_some() || self.trailing_takes(last_context).is_some());
        let room = rest.len() - usize::from(takes);
        if !variadic && args.positional.len() > room {
            let msg = takes_arguments(name, rest.len());
            self.err(Code::ArgumentCount, n, &msg);
        }
        // Bare variable parameters still open: several arguments solving
        // one join (types.generic.infer.join).
        let pool = self.pool();
        let open: Vec<bool> = rest
            .iter()
            .map(|p| {
                matches!(pool.get(p.1), TyData::Infer(_))
                    && matches!(pool.get(self.infer.shallow(pool, p.1)), TyData::Infer(_))
            })
            .collect();
        // The separate arguments a vararg collects, with the types each
        // contributes to a tuple (`fn.vararg.collect`).
        let mut items: Vec<(Ref, Ty)> = Vec::new();
        let mut item_wants = Vec::new();
        for (i, e) in args.positional.iter().enumerate() {
            if variadic && i >= nfixed {
                // Asked once the fixed arguments have solved what they can.
                if i == nfixed {
                    item_wants =
                        self.vararg_wants(rest[nfixed].1, args.positional.len() - nfixed)?;
                }
                let w = item_wants[i - nfixed];
                let (r, t) =
                    self.placed_arg(*e, Expectation::Required(w), false, formals.destination)?;
                let r = match w {
                    Some(w) => self.coerce(r, t, w, *e, "argument", ExpectPosition::General),
                    None => r,
                };
                items.push((r, w.unwrap_or(t)));
                continue;
            }
            let w = match rest.get(i) {
                Some(p) => Some(self.argument_want(p.1, *e)?),
                None => None,
            };
            // An earlier argument solved this bare parameter: the two join
            // (types.generic.infer.join).
            let rejoin = open.get(i).copied().unwrap_or(false)
                && w.is_some_and(|w| {
                    !matches!(pool.get(self.infer.shallow(pool, w)), TyData::Infer(_))
                });
            // A closure whose parameter types a later argument solves is
            // checked against them (§2.4 step 4).
            let fn_want = formals
                .closure_wants
                .and_then(|xs| xs.get(skip + i))
                .copied()
                .flatten();
            let expect = match w {
                Some(want) if e.kind() == SyntaxKind::ClosureExpr => {
                    let later: Vec<(NodeRef<'_>, Ty)> = args.positional[i + 1..]
                        .iter()
                        .zip(rest.get(i + 1..nfixed).unwrap_or(&[]))
                        .map(|(a, p)| (*a, p.1))
                        .chain(self.named_params(rest, &args.named))
                        .collect();
                    fn_want
                        .map(|f| f.ty)
                        .or_else(|| {
                            self.open_inputs(want)
                                .then(|| self.solved_by_later(want, &later))
                                .flatten()
                        })
                        .or(w)
                }
                _ => w,
            };
            let scoped_capture = (e.kind() == SyntaxKind::ClosureExpr || self.bound_local_ref(*e))
                && lends(formals, skip + i, fn_want);
            let crossing = self.crossing_arg(formals, skip + i, *e, false);
            let expectation = self.argument_expectation(formals, skip + i, expect);
            let (r, t) = self.placed_arg(*e, expectation, scoped_capture, formals.destination)?;
            let r = self.crossing_captures(crossing, (r, t), *e);
            let (r, t, fixed) = self.contextual_function_arg((r, t), expectation, *e);
            let open_w = !fixed && w.is_some_and(|w| self.open_param(w));
            let (r, t) = self.bounded_closure(r, t, fn_want, *e, open_w);
            if let Some(p) = rest.get(i)
                && open.get(i).copied().unwrap_or(false)
                && self.infer.resolve(pool, t) == Ty::NEVER
                && !self.diags.has_errors()
            {
                self.never_args.push(p.1);
            }
            let what = if rest
                .get(i)
                .is_some_and(|p| matches!(pool.get(p.1), TyData::Infer(_)))
            {
                "inferred argument"
            } else {
                "argument"
            };
            let r = match w {
                Some(w) if rejoin && self.infer_join_conflict(w, t, *e) => r,
                Some(w) => {
                    if (self.diags.errors_since(join_mark) == 0
                        && fn_want.is_some()
                        && self.closure_mismatch_error(w, t, *e, fn_want.map(|f| f.generic)))
                        || join_arg(
                            self,
                            formals.inferred.get(skip + i).map(Vec::as_slice),
                            &mut join_first,
                            join_mark,
                            t,
                            *e,
                            what,
                        )
                    {
                        r
                    } else {
                        self.unwrap_constructor_arg(r, t, formals.destination, *e)?
                            .unwrap_or_else(|| self.coerce_argument(r, t, w, *e, what))
                    }
                }
                None => r,
            };
            if fn_want.is_some_and(|f| f.read_only) {
                self.check_read_only_fn(r, t, *e);
            }
            if i < room
                && let Some(s) = slots.get_mut(i)
            {
                *s = Some(r);
            }
        }
        // A list spread that ends a rest tuple vararg's arguments is its
        // rest list, so the arguments wait for it.
        let tail_pending = args.spread.is_some()
            && variadic
            && !items.is_empty()
            && self.rest_of(rest[nfixed].1)?.is_some();
        if variadic && !items.is_empty() && !tail_pending {
            slots[nfixed] = Some(self.pack_vararg(&items, rest[nfixed].1, n)?);
        }
        if let Some(s) = args.spread {
            let tys: Vec<Ty> = rest.iter().map(|p| p.1).collect();
            let named: Vec<bool> = rest
                .iter()
                .map(|p| {
                    let text = self.cx.names.text(p.0);
                    args.named.iter().any(|(nm, _)| nm == text)
                })
                .collect();
            let at = SpreadAt {
                variadic,
                destination: formals.destination,
                given: args.positional.len(),
                named: &named,
                items: if tail_pending { &items } else { &[] },
            };
            self.spread_arg(s, &tys, at, &mut slots, args)?;
        }
        // A bad named argument already put the call in error, so a slot
        // it was meant to fill is not also an arity error.
        let mut named_bad = false;
        let mut read_only_named = Vec::new();
        for (k, (pname, e)) in args.named.iter().enumerate() {
            let Some(i) = rest
                .iter()
                .position(|p| self.cx.names.text(p.0) == pname.as_str())
            else {
                let (code, msg) = match formals.destination {
                    ArgumentDestination::Payload => (
                        Code::UnknownField,
                        format!("no field `{pname}` of variant `{name}`"),
                    ),
                    ArgumentDestination::Call | ArgumentDestination::Newtype(_) => (
                        Code::UnknownNamedArgument,
                        format!("`{name}` has no parameter `{pname}`"),
                    ),
                };
                self.err(code, *e, &msg);
                named_bad = true;
                continue;
            };
            if slots[i].is_some() {
                let msg = format!("`{pname}` is given twice");
                self.err(Code::DuplicateArgument, *e, &msg);
                named_bad = true;
                continue;
            }
            let w = self.argument_want(rest[i].1, *e)?;
            let rejoin =
                open[i] && !matches!(pool.get(self.infer.shallow(pool, w)), TyData::Infer(_));
            let fn_want = formals
                .closure_wants
                .and_then(|xs| xs.get(skip + i))
                .copied()
                .flatten();
            if fn_want.is_some_and(|f| f.read_only) {
                read_only_named.push((i, *e));
            }
            let expect = if e.kind() == SyntaxKind::ClosureExpr {
                let later = self.named_params(rest, &args.named[k + 1..]);
                fn_want
                    .map(|f| f.ty)
                    .or_else(|| {
                        self.open_inputs(w)
                            .then(|| self.solved_by_later(w, &later))
                            .flatten()
                    })
                    .unwrap_or(w)
            } else {
                w
            };
            let scoped_capture = (e.kind() == SyntaxKind::ClosureExpr || self.bound_local_ref(*e))
                && lends(formals, skip + i, fn_want);
            let crossing = self.crossing_arg(formals, skip + i, *e, false);
            let expectation = self.argument_expectation(formals, skip + i, Some(expect));
            let (r, t) = self.placed_arg(*e, expectation, scoped_capture, formals.destination)?;
            let r = self.crossing_captures(crossing, (r, t), *e);
            let (r, t, fixed) = self.contextual_function_arg((r, t), expectation, *e);
            let open_w = !fixed && self.open_param(w);
            let (r, t) = self.bounded_closure(r, t, fn_want, *e, open_w);
            if open[i] && self.infer.resolve(pool, t) == Ty::NEVER && !self.diags.has_errors() {
                self.never_args.push(rest[i].1);
            }
            if rejoin && self.infer_join_conflict(w, t, *e) {
                slots[i] = Some(r);
                continue;
            }
            let what2 = if matches!(pool.get(rest[i].1), TyData::Infer(_)) {
                "inferred argument"
            } else {
                "argument"
            };
            if (self.diags.errors_since(join_mark) == 0
                && fn_want.is_some()
                && self.closure_mismatch_error(w, t, *e, fn_want.map(|f| f.generic)))
                || join_arg(
                    self,
                    formals.inferred.get(skip + i).map(Vec::as_slice),
                    &mut join_first,
                    join_mark,
                    t,
                    *e,
                    what2,
                )
            {
                slots[i] = Some(r);
                continue;
            }
            slots[i] = Some(
                self.unwrap_constructor_arg(r, t, formals.destination, *e)?
                    .unwrap_or_else(|| self.coerce_argument(r, t, w, *e, what2)),
            );
        }
        for (i, e) in read_only_named {
            if let Some(r) = slots[i] {
                let t = self.b.ty_of(r);
                self.check_read_only_fn(r, t, e);
            }
        }
        if let Some(block) = args.trailing {
            // A block the callee cannot take is still checked, against
            // the poison type, but fills nothing (and cannot collide
            // with a positional argument).
            let context = (skip + rest.len())
                .checked_sub(1)
                .and_then(|index| self.argument_context(formals, index));
            let takes = last_want.is_some() || self.trailing_takes(context).is_some();
            if takes {
                let w = match rest.last() {
                    Some(p) => Some(self.argument_ty(p.1)?),
                    None => None,
                };
                let formal = w.unwrap_or(Ty::POISON);
                let w =
                    last_want.map_or_else(|| self.trailing_param(context, name, block), |f| f.ty);
                let last = rest.len() - 1;
                if slots[last].is_some() {
                    let pname = self.cx.names.text(rest[last].0).to_owned();
                    let msg = format!("`{pname}` is given twice");
                    self.err(Code::DuplicateArgument, block, &msg);
                } else {
                    let before = self.diags.mark();
                    let crossing = self.crossing_arg(formals, skip + last, block, true);
                    let (r, t) = self.trailing_closure(
                        block,
                        last_want.map_or(w, |f| f.ty),
                        formals.destination.storage().is_none()
                            && lends(formals, skip + last, last_want),
                    )?;
                    let r = self.crossing_captures(crossing, (r, t), block);
                    if let Some(place) = formals.destination.storage()
                        && self.diags.errors_since(before) == 0
                    {
                        self.check_stored_value(r, t, block, place)?;
                    }
                    let open_w = self.open_param(formal);
                    let (r, t) = self.bounded_closure(r, t, last_want, block, open_w);
                    let r = self.coerce(r, t, formal, block, "argument", ExpectPosition::General);
                    if last_want.is_some_and(|f| f.read_only) {
                        self.check_read_only_fn(r, t, block);
                    }
                    slots[last] = Some(r);
                }
            } else {
                let w = self.trailing_param(None, name, n);
                self.trailing_closure(block, w, false)?;
            }
        }
        // A vararg nothing supplied collects no arguments.
        if variadic && slots[nfixed].is_none() {
            slots[nfixed] = Some(self.pack_vararg(&[], rest[nfixed].1, n)?);
        }
        let mut out = Vec::new();
        for (i, s) in slots.into_iter().enumerate() {
            match s {
                Some(r) => out.push(r),
                // A local function's default is a closure of the earlier
                // values, declared before the function and so in scope
                // wherever it is, called after every argument.
                None if let Some(ld) = &local
                    && let Some(Some(hidden)) = ld.defaults.get(skip + i)
                    && let Some((l, d)) = self.find_local(*hidden) =>
                {
                    let (c, _) = match &ld.vars {
                        Some(v) => self.local_generic_inst(l, v, n),
                        None => self.read_local(l, d, n),
                    };
                    let t = self.normalize_deep(rest[i].1)?;
                    // It lends the earlier values its parameters view
                    // (`fn.default.earlier-borrows`).
                    let lends = self.default_lends_local.get(&l).copied().unwrap_or(0);
                    let earlier = self.b.lending_call_args_record(&out, lends);
                    out.push(self.b.emit(Tag::CallValue, c.0, earlier, t, n.index()));
                }
                // `DefaultCall` of the parameter's default body, after every
                // explicit argument, over the earlier values
                // (`crates/hd_tir/DESIGN.md` "Default calls").
                None if local.is_none()
                    && formals.defaults.get(skip + i).copied().unwrap_or(false)
                    && let Some((def, targs, prefix)) = &owner =>
                {
                    let pname = self.cx.names.text(rest[i].0).to_owned();
                    let body = self.cx.names.member(*def, PathKind::Hidden, &pname);
                    let a = self.b.refs_record(&[Ref(body.raw()), Ref(targs.0)]);
                    let mut earlier = prefix.clone();
                    earlier.extend(&out);
                    let bw = self.b.call_args_record(&earlier, Providers::None);
                    let t = self.normalize_deep(rest[i].1)?;
                    out.push(self.b.emit(Tag::DefaultCall, a, bw, t, n.index()));
                }
                None => {
                    if !named_bad {
                        // With a defaulted parameter the count is a range,
                        // so name the parameter the call leaves out.
                        let defaulted = formals.defaults.iter().skip(skip).any(|&d| d)
                            || local.as_ref().is_some_and(|ld| {
                                ld.defaults.iter().skip(skip).any(Option::is_some)
                            });
                        let msg = if defaulted {
                            format!(
                                "`{name}` needs an argument for `{}`",
                                self.cx.names.text(rest[i].0)
                            )
                        } else {
                            takes_arguments(name, rest.len())
                        };
                        self.err(Code::ArgumentCount, n, &msg);
                    }
                    break;
                }
            }
        }
        // Later arguments can fix the receiver of an earlier function
        // value. Learn its inputs, output and row before checking the
        // enclosing call's requirements.
        self.settle_waiting(waiting)?;
        Ok(out)
    }

    /// The rest list type of a vararg type that is a tuple with a rest
    /// element.
    fn rest_of(&mut self, lt: Ty) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let lt = self.normalize_deep(lt)?;
        Ok(pool
            .product_parts(self.resolved(lt))
            .and_then(|(_, rest)| rest))
    }

    /// The expected type of each of `count` separate arguments a vararg of
    /// type `lt` collects: the list's element, or the tuple's elements
    /// when the type is already a tuple of that many.
    fn vararg_wants(&mut self, lt: Ty, count: usize) -> StageResult<Vec<Option<Ty>>> {
        let pool = self.pool();
        let lt = self.normalize_deep(lt)?;
        let list = self.cx.names.known.list;
        Ok(match pool.get(self.resolved(lt)) {
            TyData::Adt(AdtId::Declared(def), args) if def == list => {
                let et = pool.list_items(args).first().copied().unwrap_or(Ty::POISON);
                vec![Some(et); count]
            }
            TyData::Adt(AdtId::Product { rest: false }, elems)
                if pool.list_items(elems).len() == count =>
            {
                pool.list_items(elems).iter().copied().map(Some).collect()
            }
            // The fixed elements one each, then the rest's item type
            // (`expr.tuple.rest.collect`).
            TyData::Adt(AdtId::Product { rest: true }, _)
                if let Some((elems, Some(rest))) = pool.product_parts(self.resolved(lt)) =>
            {
                let item = self.list_item(rest);
                let fixed = elems.iter().copied().map(Some);
                fixed.chain(std::iter::repeat(item)).take(count).collect()
            }
            _ => vec![None; count],
        })
    }

    /// The collected value of a vararg of type `lt` from separate
    /// arguments: a list, or the tuple expression of them
    /// (`fn.vararg.collect.list`, `fn.vararg.collect.tuple-expr`,
    /// `fn.vararg.tuple-param.infer`).
    fn pack_vararg(&mut self, items: &[(Ref, Ty)], lt: Ty, n: NodeRef<'_>) -> StageResult<Ref> {
        let pool = self.pool();
        let lt = self.normalize_deep(lt)?;
        let list = self.cx.names.known.list;
        let refs: Vec<Ref> = items.iter().map(|i| i.0).collect();
        let shape = pool.get(self.resolved(lt));
        if matches!(shape, TyData::Adt(AdtId::Declared(def), _) if def == list) {
            return self.list_of(&refs, lt, n);
        }
        if matches!(shape, TyData::Adt(AdtId::Product { rest: true }, _)) {
            let stripped = self.resolved(lt);
            let refs: Vec<Ref> = items.iter().map(|i| i.0).collect();
            return self.rest_tuple_value(stripped, &refs, None, n);
        }
        let tys: Vec<Ty> = items.iter().map(|i| i.1).collect();
        let tt = pool.product(pool.list(&tys), None);
        self.expect_ty(tt, lt, n, "argument", ExpectPosition::General);
        let rec = self.b.refs_record(&refs);
        Ok(self.b.emit(Tag::NewTuple, NONE, rec, tt, n.index()))
    }

    /// The positional spread `e...` of a call (`expr.call.spread.fills`).
    /// `tys` are the parameters not yet given, `at` where the spread
    /// stands; the spread fills `slots`.
    fn spread_arg(
        &mut self,
        e: NodeRef<'_>,
        tys: &[Ty],
        at: SpreadAt,
        slots: &mut [Option<Ref>],
        args: &Args<'_>,
    ) -> StageResult<()> {
        let pool = self.pool();
        let SpreadAt {
            variadic,
            destination,
            given,
            named,
            items,
        } = at;
        let nfixed = tys.len() - usize::from(variadic);
        // The parameters the spread fills: those after the given ones that
        // no named argument supplies (`expr.call.spread.fills`).
        let free: Vec<usize> = (given..tys.len())
            .filter(|&i| !named.get(i).copied().unwrap_or(false))
            .collect();
        let at_vararg = variadic && (given >= nfixed || free.first() == Some(&nfixed));
        // A positional after the spread is a second supply of a vararg, or
        // else the spread is not final (`expr.call.spread.position`,
        // `expr.call.spread.vararg-duplicate`).
        let mut failed = false;
        if let Some(late) = args.after_spread.first() {
            let (code, msg) = if at_vararg {
                (
                    Code::DuplicateArgument,
                    "the vararg is given by the spread and by a value",
                )
            } else {
                (
                    Code::NonfinalPositionalSpread,
                    "a positional spread must be the final positional argument",
                )
            };
            self.err(code, *late, msg);
            failed = true;
        }
        let lt = if at_vararg {
            Some(self.normalize_deep(tys[nfixed])?)
        } else {
            None
        };
        // After separate arguments, the spread is the rest list.
        let tail_ty = match lt {
            Some(lt) if !items.is_empty() => self.rest_of(lt)?,
            _ => None,
        };
        let before = self.diags.mark();
        let (r, t) =
            self.placed_arg(e, Expectation::Required(tail_ty.or(lt)), false, destination)?;
        let check_storage = self.diags.errors_since(before) == 0;
        let poison = |slots: &mut [Option<Ref>], free: &[usize]| {
            for &i in free {
                if let Some(s) = slots.get_mut(i) {
                    s.get_or_insert(Ref(NONE));
                }
            }
        };
        if failed {
            poison(slots, &free);
            return Ok(());
        }
        let t = self.infer.resolve(pool, t);
        if matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
            poison(slots, &free);
            return Ok(());
        }
        // At the vararg: the operand is its collected value
        // (`expr.call.spread.at-vararg`), passed through without a copy.
        if let Some(lt) = lt {
            if let Some(rest) = tail_ty {
                let tail = self.coerce(r, t, rest, e, "argument", ExpectPosition::General);
                let refs: Vec<Ref> = items.iter().map(|i| i.0).collect();
                let tuple = self.resolved(lt);
                slots[nfixed] = Some(self.rest_tuple_value(tuple, &refs, Some(tail), e)?);
                return Ok(());
            }
            if slots[nfixed].is_some() {
                // Separate arguments already supplied it.
                let list = self.cx.names.known.list;
                if matches!(pool.get(self.resolved(lt)), TyData::Adt(AdtId::Declared(def), _) if def == list)
                {
                    self.err(
                        Code::DuplicateArgument,
                        e,
                        "the vararg is given by separate values and by a spread",
                    );
                    return Ok(());
                }
                self.err(
                    Code::TypeMismatch,
                    e,
                    "in spread: the vararg's tuple type has no rest element for a list",
                );
                return Ok(());
            }
            slots[nfixed] = Some(self.coerce(r, t, lt, e, "argument", ExpectPosition::General));
            return Ok(());
        }
        // Before fixed parameters: a tuple of the remaining inputs
        // (`expr.call.spread.inputs`).
        let list = self.cx.names.known.list;
        match pool.get(self.resolved(t)) {
            TyData::Adt(AdtId::Product { .. }, _)
                if let Some((elems, rest)) = pool.product_parts(t) =>
            {
                // A rest element fills the vararg; a tuple without one
                // fills the remaining inputs exactly (`expr.call.spread.inputs`).
                let fits = if rest.is_some() {
                    variadic && elems.len() + 1 == free.len() && free.last() == Some(&nfixed)
                } else {
                    !variadic && elems.len() == free.len()
                };
                if !fits {
                    let msg = format!(
                        "in spread: the remaining inputs are {} values, found {}",
                        free.len(),
                        self.show(t)
                    );
                    self.err(Code::TypeMismatch, e, &msg);
                    poison(slots, &free);
                    return Ok(());
                }
                for (k, (&et, &i)) in elems.iter().zip(&free).enumerate() {
                    let idx = u32::try_from(k).unwrap_or(0);
                    let g = self.b.field(r, idx, ReadMode::Use, et, e.index());
                    if check_storage
                        && !matches!(destination, ArgumentDestination::Newtype(_))
                        && let Some(place) = destination.storage()
                    {
                        self.check_stored_value(g, et, e, place)?;
                    }
                    let w = self.argument_ty(tys[i])?;
                    slots[i] = Some(
                        self.unwrap_constructor_arg(g, et, destination, e)?
                            .unwrap_or_else(|| {
                                self.coerce(g, et, w, e, "argument", ExpectPosition::General)
                            }),
                    );
                }
                if let Some(rest) = rest {
                    let idx = u32::try_from(elems.len()).unwrap_or(0);
                    let g = self.b.field(r, idx, ReadMode::Use, rest, e.index());
                    let w = self.normalize_deep(tys[nfixed])?;
                    slots[nfixed] =
                        Some(self.coerce(g, rest, w, e, "argument", ExpectPosition::General));
                }
            }
            TyData::Adt(AdtId::Declared(def), _) if def == list => {
                self.err(
                    Code::PositionalSpreadNeedsVararg,
                    e,
                    "a list spreads only at a vararg parameter",
                );
                poison(slots, &free);
            }
            // The operand has no expected type, so the spread does not
            // infer it (`expr.call.spread.unknown`).
            TyData::Infer(_) if self.infer.kind_of(pool, t) == Some(VarKind::General) => {
                self.err(
                    Code::CannotInferType,
                    e,
                    "the type of this spread operand is not known here: annotate the value",
                );
                self.infer.rebind(pool, t, Ty::POISON);
                poison(slots, &free);
            }
            _ => {
                let msg = format!("in spread: expected a tuple, found {}", self.show(t));
                self.err(Code::TypeMismatch, e, &msg);
                poison(slots, &free);
            }
        }
        Ok(())
    }

    /// A call of a function item, generic or not.
    pub(crate) fn call_item(
        &mut self,
        item: &Item,
        explicit: &[Ty],
        args: &Args<'_>,
        n: NodeRef<'_>,
        bang: bool,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let def = item.def;
        if item.fn_attrs().is_some_and(|a| a.auto_closing)
            && self.auto_closing_statement != Some(n.index())
        {
            self.err(
                Code::UnregisteredAutoClosing,
                n,
                "an `@auto_closing` function is called only as a statement, where its result is registered for cleanup",
            );
        }
        let checked: Vec<Ty>;
        let explicit = if matches!(&item.data, ItemData::Fn(_, _)) {
            explicit
        } else {
            let generics = item.generics.clone();
            let mut written = explicit.to_vec();
            self.check_data_targ_kinds(def, &generics, &mut written, n);
            checked = written;
            &checked
        };
        self.note_call(def);
        if def == self.cx.names.known.dbg {
            self.note_dbg(n, true);
        }
        // `std-testing.hd-run.integration-only`: a call of `hd_run!`
        // outside an integration test module is an error, reported here
        // rather than as the requirement its row would need.
        if def == self.cx.names.known.hd_run && !self.in_integration_test() {
            self.err(
                Code::TestOnlyUse,
                n,
                "`hd_run!` runs a package executable, so only an integration test module may call it",
            );
            return Ok((Ref(NONE), Ty::POISON));
        }
        let name = self.cx.names.text(item.name).to_owned();
        self.check_forbidden_call(def, &name, n);
        // A registration function is called only by a test registration
        // call in test position (`module.testing.direct-call`).
        let registering = std::mem::take(&mut self.registering);
        let runner = crate::tests::case_runner(self.cx.names.known, def);
        if !registering && self.is_registration_fn(def) {
            let msg = format!("`{name}` is called only as a test registration in test position");
            self.err(Code::MisplacedTestCase, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        match &item.data {
            ItemData::Fn(sig, _) => {
                if item
                    .intrinsic()
                    .is_some_and(|k| self.cx.names.text(k) == "task_all")
                    && !explicit.is_empty()
                {
                    self.err(
                        Code::TypeMismatch,
                        n,
                        "`join` takes no type arguments; its result type is the tuple of its tasks, or the list of their results",
                    );
                    return Ok((Ref(NONE), Ty::POISON));
                }
                if def == self.cx.names.known.race && race_has_no_tasks(args) {
                    self.err(
                        Code::ArgumentCount,
                        n,
                        "`race` needs at least one task, and this call passes none",
                    );
                    return Ok((Ref(NONE), Ty::POISON));
                }
                let sig = self.with_result(def, sig.clone());
                let mut vars = self.fresh_generics(&sig, explicit, n)?;
                self.unsolvable_consts(&sig, def, explicit.len(), &mut vars, n);
                let inst = |t: Ty| pool.subst_owner(t, def, &vars);
                let params: Vec<(Symbol, Ty)> =
                    sig.params.iter().map(|(s, t)| (*s, inst(*t))).collect();
                if runner.is_some() {
                    self.registration_body_result(&params, args)?;
                }
                if item
                    .intrinsic()
                    .is_some_and(|k| self.cx.names.text(k) == "task_all")
                {
                    return self.await_join(args, n, bang);
                }
                if item
                    .intrinsic()
                    .is_some_and(|k| self.cx.names.text(k) == "facts_of")
                {
                    return self.facts_of_call(args, n);
                }
                // The result first, so an expected type guides literals.
                let ret = self.normalize_deep(inst(sig.ret))?;
                if let Some(w) = want.filter(|w| self.joins.hint(*w).is_none())
                    && !sig.suspends
                    && pool.has_infer(ret)
                    && w != Ty::VOID
                {
                    let snap = self.infer.snapshot();
                    if self.match_result_hint(ret, w)
                        && vars.iter().any(|&v| {
                            matches!(
                                pool.get(self.infer.resolve(pool, v)),
                                TyData::TraitValue { .. }
                            )
                        })
                    {
                        // A trait value is no type argument
                        // (types.trait.value.dyn-required.reference-values),
                        // so an expected `*mut dyn Tr` leaves `box(e)`'s `T`
                        // to its argument, and the result converts after the
                        // call (ref.box.weaken).
                        self.infer.rollback(snap);
                    }
                }
                self.default_owner = Some((def, pool.list(&vars), vec![]));
                let inferred = inferred_formals(self, def, &sig, explicit, &params);
                let inst = |x| pool.subst_owner(x, def, &vars);
                let closure_wants = fn_bound_formals(self, def, &sig, &params, &inst);
                let parameter_hints = self.parameter_hints(inst(sig.ret), &params, want)?;
                let formals = Formals {
                    hints: &parameter_hints,
                    params: &params,
                    defaults: &sig.defaults,
                    variadic: sig.variadic,
                    inferred: &inferred,
                    closure_wants: Some(&closure_wants),
                    destination: ArgumentDestination::Call,
                    crossing: &sig.crossing,
                };
                // `step_do!`'s body is a step's own code, a step
                // function's body among them (`annot.step.body`).
                let step = u32::from(def == self.cx.names.known.step_do);
                self.step_depth += step;
                let refs = self.check_args(&formals, 0, args, n, &name);
                self.step_depth -= step;
                let refs = refs?;
                self.finish_result_hint(ret, want);
                // A rejected argument makes the call an error value, so
                // its context reports nothing more.
                if refs.iter().any(|r| {
                    r.as_inst()
                        .is_some_and(|i| self.b.body_mut().tags[i.0 as usize] == Tag::Poison)
                }) {
                    return Ok(self.poison_value(n));
                }
                if def == self.cx.names.known.handle_call {
                    self.served_root(vars[0], n)?;
                }
                // Parameters named only in bounds, then defaults (§2.4
                // steps 7 and 8); a bound naming one still open waits.
                let open = self.infer_through_bounds(def, &sig, &vars, n)?;
                self.open_call_params(def, &vars, &refs, n);
                let waits = |b: Ty| {
                    open.iter()
                        .any(|&k| crate::trial::names_param(pool, b, def, k))
                };
                for (index, g) in (0u16..).zip(&sig.generics) {
                    let i = usize::from(index);
                    for (bound, b) in g.bounds.iter().enumerate() {
                        let waiting = waits(*b);
                        let b = inst(*b);
                        if let TyData::TraitValue {
                            def: tr, args: ta, ..
                        } = pool.get(b)
                        {
                            let tref = TraitRef {
                                trait_: tr,
                                self_ty: vars[i],
                                args: ta,
                            };
                            if waiting {
                                self.note_impl_use(tr, None);
                                self.pending.push(crate::body::PendingGoal {
                                    operand: hd_tir::ir::Ref(hd_tir::ir::NONE),
                                    result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                                    report: None,
                                    region_source: Some(crate::body::RegionSource::Bound(
                                        ParamRef { owner: def, index },
                                        bound,
                                    )),
                                    tref,
                                    at: n.index(),
                                    kind: crate::body::Waiting::Bound {
                                        code: Code::UnsatisfiedTraitBound,
                                        method: hd_base::DefId::NONE,
                                        context_bound: hd_types::Ty::VOID,
                                    },
                                });
                            } else {
                                self.require_param_bound(
                                    tref,
                                    n,
                                    ParamRef { owner: def, index },
                                    bound,
                                )?;
                            }
                        }
                    }
                }
                for (i, g) in sig.generics.iter().enumerate() {
                    for b in &g.bounds {
                        self.check_bindings(vars[i], inst(*b), n)?;
                    }
                }
                // The arguments fixed the parameters a projection waited on.
                let ret = self.norm_ty(ret);
                let row = self.call_row(def, &sig, &vars, 0);
                self.callee_row(def, row, vec![(def, vars.clone())], n);
                // A registration call's test case runs its std body with
                // the call's arguments, and returns the result of the
                // registration's body (`crates/hd_tir/DESIGN.md` §4.13.9).
                if let Some(body_fn) = runner {
                    if refs.len() != params.len() {
                        return Ok((Ref(NONE), Ty::POISON));
                    }
                    let last = match params.last() {
                        Some((_, t)) => self.normalize_deep(*t)?,
                        None => Ty::VOID,
                    };
                    let result = match pool.get(self.resolved(last)) {
                        TyData::Fn { result, .. } => self.norm_ty(result),
                        _ => Ty::VOID,
                    };
                    // A `timeout` is evaluated and reported before the body
                    // runs (`std-testing.option.timeout-at-run`).
                    if args.named.iter().any(|(name, _)| name == "timeout")
                        && let Some(r) = params
                            .iter()
                            .position(|p| self.cx.names.text(p.0) == "timeout")
                            .and_then(|i| refs.get(i))
                    {
                        self.report_timeout(*r, n);
                    }
                    let c = Callee::Item {
                        def: body_fn,
                        targs: pool.list(&vars),
                    };
                    return Ok(self.emit_call(&c, &refs, result, true, true, n));
                }
                let c = Callee::Item {
                    def,
                    targs: pool.list(&vars),
                };
                if let Some(lowered) = self.lowered_call(&c, &refs, ret, bang, n) {
                    return Ok(lowered);
                }
                Ok(self.emit_call(&c, &refs, ret, sig.suspends, bang, n))
            }
            ItemData::Newtype(inner, _) => {
                let inner = *inner;
                let name = self.cx.names.text(item.name).to_owned();
                let targs = self.ctor_args(item, explicit, n);
                let t = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&targs)));
                let it = pool.subst_owner(inner, def, &targs);
                let param = self.cx.names.syms.intern("$0");
                let refs = self.constructor_args(
                    (t, None),
                    &[(param, it)],
                    args,
                    n,
                    &name,
                    ArgumentDestination::Newtype(t),
                )?;
                if refs.len() != 1 {
                    return Ok((Ref(NONE), Ty::POISON));
                }
                self.check_construct_bounds(t, n)?;
                // Unwrapping already produced the target type. Construction
                // produces its distinct base (types.newtype.no-recursion).
                if self.b.ty_of(refs[0]) == t {
                    return Ok((refs[0], t));
                }
                let rec = self.b.refs_record(&refs);
                Ok((self.b.emit(Tag::NewStruct, NONE, rec, t, n.index()), t))
            }
            ItemData::Struct(_, _)
            | ItemData::Builtin(_)
            | ItemData::Enum { .. }
            | ItemData::Alias { .. } => {
                let to = self.ctor(def, explicit, n);
                // An alias calls the resolved item of the type it expands to.
                if let TyData::Adt(AdtId::Declared(base), a) = pool.get(to)
                    && base != def
                    && let Some(item) = self.cx.lookup.item(base)
                {
                    return self.call_item(item, pool.list_items(a), args, n, bang, want);
                }
                match pool.get(to) {
                    TyData::Prim(_) => self.conversion(to, args, n),
                    TyData::Param(_) if self.cast_numeric(to) => self.conversion(to, args, n),
                    _ => self.type_name_call(&name, to, args, n),
                }
            }
            _ => {
                let msg = format!("`{name}` is not a function");
                self.err(Code::NotCallable, n, &msg);
                Ok((Ref(NONE), Ty::POISON))
            }
        }
    }

    /// `req.drive.block-on.direct`: a call of `block_on` written directly
    /// in a default or fact expression, or a non-entry module's initialization.
    /// A closure or local function declared there is not direct.
    pub(crate) fn check_forbidden_call(&mut self, def: DefId, name: &str, n: NodeRef<'_>) {
        let known = self.cx.names.known;
        if def != known.block_on {
            return;
        }
        let context = if self.subs.is_empty()
            && let Some(c) = self.forbidden
        {
            c
        } else {
            return;
        };
        let msg = format!("`{name}` cannot be called directly in {context}");
        self.err(Code::SuspensionForbiddenContext, n, &msg);
    }

    /// When a cold suspension is expected, show the actual call with
    /// only its callee's bang removed, retaining bangs in its arguments.
    pub(crate) fn cold_call_hint(&self, want: Ty, n: NodeRef<'_>) -> String {
        self.cold_call(want, n).map_or_default(|cold| {
            format!("; pass the cold call `{cold}` without awaiting it first")
        })
    }

    /// The text of bang call `n` with its callee's bang removed, when `want`
    /// is a `Suspend` and `not-suspending` has not already reported `n`.
    fn cold_call(&self, want: Ty, n: NodeRef<'_>) -> Option<String> {
        let suspend = self.cx.names.known.suspend;
        if !matches!(self.pool().get(self.resolved(want)), TyData::Adt(AdtId::Declared(def), _) if def == suspend)
            || n.kind() != SyntaxKind::CallExpr
        {
            return None;
        }
        // A call's first child is its callee, `f!::[T]` holds `f!` first,
        // and a `SuspendExpr` holds its bang.
        let mut callee = n.children().next()?;
        if callee.kind() == SyntaxKind::TypeArgsExpr {
            callee = callee.children().next()?;
        }
        if callee.kind() != SyntaxKind::SuspendExpr {
            return None;
        }
        let bang = callee.direct_token(&self.cx.src.parse.tokens, TokenKind::Bang)?;
        let span = self.cx.src.span(n);
        if self
            .diags
            .code
            .iter()
            .zip(&self.diags.primary)
            .any(|(code, at)| *code == Code::NotSuspending && *at == span)
        {
            return None;
        }
        let bang = self.cx.src.token_span(bang);
        let text = self.cx.src.text;
        Some(format!(
            "{}{}",
            &text[span.lo as usize..bang.lo as usize],
            &text[bang.hi as usize..span.hi as usize]
        ))
    }

    /// A bang call needs a suspending callee (`not-suspending`) and a
    /// driver context (`req.bang.driver-forms`).
    pub(crate) fn check_bang(&mut self, callee_suspends: bool, n: NodeRef<'_>) {
        if !callee_suspends {
            self.err(
                Code::NotSuspending,
                n,
                "a bang call of a function that does not suspend",
            );
        }
        if !self.suspends.last().copied().unwrap_or(false) {
            if self.forbidden == Some("a default or fact expression")
                && self.suspends.len() == self.default_depth
            {
                self.err(
                    Code::SuspensionForbiddenContext,
                    n,
                    "a default cannot suspend",
                );
                return;
            }
            self.err(
                Code::BangCallOutsideSuspension,
                n,
                "a bang call needs a suspending function or closure",
            );
        }
    }

    /// `join!(a(), b())`: cold suspensions, then one `AwaitAll` whose
    /// value is the tuple of their results (`crates/hd_wasm/DESIGN.md` §14.5).
    fn await_join(
        &mut self,
        args: &Args<'_>,
        n: NodeRef<'_>,
        bang: bool,
    ) -> StageResult<(Ref, Ty)> {
        if let Some(s) = args.spread {
            return self.await_join_list(args, s, n, bang);
        }
        if let Some((_, e)) = args.named.first() {
            self.err(
                Code::TypeMismatch,
                *e,
                "`join` takes its tasks as positional arguments, not named ones",
            );
            return Ok((Ref(NONE), Ty::POISON));
        }
        if let Some(block) = args.trailing {
            let want = self.trailing_param(None, "join", n);
            self.trailing_closure(block, want, false)?;
        }
        // `req.combinator.join-arity`: only the tuple form has fixed arity.
        if let Some(child) = args.positional.get(31) {
            self.err(
                Code::ArgumentCount,
                *child,
                "`join!` takes at most 31 direct children; use its list form for a larger group",
            );
        }
        let pool = self.pool();
        if bang {
            self.check_bang(true, n);
        }
        let suspend = self.cx.names.known.suspend;
        let mut refs = Vec::new();
        let mut tys = Vec::new();
        let mut inputs = Vec::new();
        for e in &args.positional {
            let (r, t) = self.expr(*e, None)?;
            let st = self.resolved(t);
            let x = match pool.get(st) {
                TyData::Adt(AdtId::Declared(def), args) if def == suspend => {
                    pool.list_items(args).first().copied().unwrap_or(Ty::POISON)
                }
                _ => {
                    let msg = format!(
                        "in argument: expected a cold suspension, found {}",
                        self.show(t)
                    );
                    self.err(Code::TypeMismatch, *e, &msg);
                    Ty::POISON
                }
            };
            refs.push(r);
            tys.push(x);
            inputs.push(st);
        }
        let t = pool.product(pool.list(&tys), None);
        if !bang {
            if self.bare_step {
                return Ok(self.suspending_pipe_step(n));
            }
            return Ok(self.cold_join(&refs, &inputs, t, n));
        }
        let rec = self.b.refs_record(&refs);
        Ok((self.b.emit(Tag::AwaitAll, NONE, rec, t, n.index()), t))
    }

    /// A compiler-supplied suspending callable reuses ordinary cold-frame
    /// construction. Its parameters snapshot the already evaluated children.
    fn cold_join(
        &mut self,
        children: &[Ref],
        inputs: &[Ty],
        result: Ty,
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        let pool = self.pool();
        let syn = n.index();
        let params: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(i, &ty)| {
                let name = self.cx.names.syms.intern(&format!("$join{i}"));
                self.b.local(ty, name, local_flags::PARAM, syn)
            })
            .collect();
        let sub = self.b.open_sub(&params);
        let block = self.b.open_block();
        let values: Vec<_> = params
            .iter()
            .zip(inputs)
            .map(|(&local, &ty)| self.b.get(local, ReadMode::Use, ty, syn))
            .collect();
        let record = self.b.refs_record(&values);
        let joined = self.b.emit(Tag::AwaitAll, NONE, record, result, syn);
        let root = self.b.close_block(block, Some(joined), result, syn);
        let callable = self.join_fn_ty(inputs, result);
        let function = self.b.close_sub(sub, root, callable, syn);
        let suspension = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(self.cx.names.known.suspend),
            pool.list(&[result]),
        ));
        let args = self.b.call_args_record(children, Providers::None);
        (
            self.b
                .emit(Tag::CallValue, function.0, args, suspension, syn),
            suspension,
        )
    }

    /// The checked callable signature of either join engine. The children
    /// and result keep the same reference slots in child order.
    fn join_fn_ty(&self, inputs: &[Ty], result: Ty) -> Ty {
        let pool = self.pool();
        let slots: usize = inputs.iter().map(|&ty| pool.ref_slots(ty)).sum();
        let origins: Vec<_> = (1..=u32::MAX).take(slots).collect();
        let deps = pool.fn_deps(&origins, &origins);
        pool.fn_ty(pool.list(inputs), result, hd_types::RowId::EMPTY)
            .suspends(true)
            .deps(deps)
            .intern()
    }

    /// The list form takes one spread of `List[Suspend[T]]` and no other
    /// argument. A bang call awaits std's `all_list!` engine for `List[T]`;
    /// a plain call stores its cold frame as `Suspend[List[T]]`.
    fn await_join_list(
        &mut self,
        args: &Args<'_>,
        spread: NodeRef<'_>,
        n: NodeRef<'_>,
        bang: bool,
    ) -> StageResult<(Ref, Ty)> {
        if !args.positional.is_empty() || !args.after_spread.is_empty() || !args.named.is_empty() {
            self.err(
                Code::TypeMismatch,
                n,
                "`join` takes either its tasks as direct arguments or one spread of a list of tasks",
            );
            return Ok((Ref(NONE), Ty::POISON));
        }
        let pool = self.pool();
        let suspend = self.cx.names.known.suspend;
        let (r, t) = self.expr(spread, None)?;
        let item = self
            .list_item(self.infer.resolve(pool, t))
            .map(|i| self.resolved(i))
            .and_then(|i| match pool.get(i) {
                TyData::Adt(AdtId::Declared(def), args) if def == suspend => {
                    pool.list_items(args).first().copied()
                }
                _ => None,
            });
        let Some(x) = item else {
            let msg = format!(
                "in spread: expected a list of cold suspensions, found {}",
                self.show(t)
            );
            self.err(Code::TypeMismatch, spread, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        };
        let list = self.cx.names.known.list;
        let ret = pool.intern_ty(&TyData::Adt(AdtId::Declared(list), pool.list(&[x])));
        let c = Callee::Item {
            def: self.cx.names.known.all_list,
            targs: pool.list(&[x]),
        };
        if bang {
            return Ok(self.emit_call(&c, &[r], ret, true, true, n));
        }
        if self.bare_step {
            return Ok(self.suspending_pipe_step(n));
        }
        // The private engine is not a source-visible interface item. Carry
        // its instantiated signature on ItemRef so the ordinary function-
        // value call checks the captured argument's origins too.
        self.note_call(self.cx.names.known.all_list);
        let callable = self.join_fn_ty(&[self.resolved(t)], ret);
        let item = self.b.words_record(&[self.cx.names.known.all_list.raw()]);
        let targs = self.b.words_record(&[pool.list(&[x]).0]);
        let function = self.b.emit(Tag::ItemRef, item, targs, callable, n.index());
        let suspension = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(self.cx.names.known.suspend),
            pool.list(&[ret]),
        ));
        let args = self.b.call_args_record(&[r], Providers::None);
        Ok((
            self.b
                .emit(Tag::CallValue, function.0, args, suspension, n.index()),
            suspension,
        ))
    }

    /// `expr.pipe.bare.no-suspend`: a bare step would suspend with no `!`.
    fn suspending_pipe_step(&mut self, n: NodeRef<'_>) -> (Ref, Ty) {
        self.err(
            Code::SuspendingPipeStep,
            n,
            "a bare pipe step cannot suspend; write `_` and `!`",
        );
        // A named step `f` becomes the call `f!(_)`.
        if matches!(n.kind(), SyntaxKind::NameExpr | SyntaxKind::PathExpr) {
            let hi = self.cx.src.span(n).hi;
            self.insert_fix("call the step with `!(_)`", hi, "!(_)");
        }
        (Ref(NONE), Ty::POISON)
    }

    /// Whether checking lowers a call of `def` itself
    /// ([`Ck::lowered_call`]): the intrinsics with no body a later stage
    /// lowers.
    pub(crate) fn lowers_call(&self, def: DefId) -> bool {
        self.cx
            .lookup
            .item(def)
            .and_then(hd_resolve::Item::intrinsic)
            .is_some_and(|k| {
                let k = self.cx.names.text(k);
                matches!(
                    k,
                    "ref_identity"
                        | "box"
                        | "caller_location"
                        | "caller_args"
                        | "ptr_read"
                        | "ptr_write"
                        | "fn_call"
                        | "fn_mut_call"
                )
            })
    }

    /// A call of `c` that checking lowers itself rather than leaving a
    /// `Call` for a later stage: a direct call and the body of a function
    /// value of the same callee (`Ck::lowered_ref`, `fnref.rs`) both come
    /// here, so a value runs what a call runs (`names.category.value`).
    /// `None` for any other callee, which stays an ordinary `Call`.
    /// Cost: one intrinsic key read per call.
    pub(crate) fn lowered_call(
        &mut self,
        c: &Callee,
        refs: &[Ref],
        ret: Ty,
        bang: bool,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let pool = self.pool();
        let (def, targs) = match c {
            Callee::Item { def, targs } => (*def, *targs),
            Callee::TraitMethod { method, .. } => (*method, TyList::EMPTY),
        };
        let key = self
            .cx
            .lookup
            .item(def)
            .and_then(hd_resolve::Item::intrinsic)?;
        match (self.cx.names.text(key), refs) {
            // std's `identity_of(r)` (lib/std/cmp.hd): the identity
            // fields of the reference (`crate::refs`), as the result.
            ("ref_identity", [r]) => Some((self.ref_identity_value(*r, ret, n), ret)),
            // `Location::caller()` and `Location::caller_args()`
            // (`fn.caller.accessor.inside`): a decoder of the enclosing
            // `@track_caller` function's call-site record.
            (k @ ("caller_location" | "caller_args"), []) => {
                let k = k.to_owned();
                Some(self.caller_access(&k, ret, n))
            }
            // `box(e)` (ref.box.new): a new object holding the argument's
            // value, which the argument already copied (ref.box.copy). A
            // `T` that holds a local reference makes the result local
            // (ref.box.local).
            ("box", [v]) => {
                let &[t] = pool.list_items(targs) else {
                    return None;
                };
                let t = self.infer.resolve(pool, t);
                let (r, rt) = self.new_object_ref(*v, t, true, n);
                if self.boxes.insert(r.0) {
                    self.log_undo(crate::trial::BodyUndo::Boxed(r.0));
                }
                Some((r, rt))
            }
            // `Ptr[T]`'s `read` and `write`: `emit_call` makes them a read
            // and a store of the place at the pointer's target.
            ("ptr_read" | "ptr_write", _) => Some(self.emit_call(c, refs, ret, false, bang, n)),
            // `Fn.call` and `FnMut.call_mut` call the function value their
            // receiver refers to: only a plain function value implements
            // either (`fn.trait.function-values-read-only`,
            // `fn.trait.mut.function-values`; both are sealed).
            ("fn_call" | "fn_mut_call", [receiver, args @ ..]) => {
                let receiver_ty = self.b.ty_of(*receiver);
                // A receiver the call made, `&f` or `&mut f`, is the place
                // itself: the call reads it as `f(..)` does, so the read of
                // a value that is not copied borrows `f` for the call
                // (`expr.call.callee-place`), with no reference to outlive.
                let made = receiver.as_inst().map(|i| i.0 as usize).filter(|&i| {
                    let b = self.b.body();
                    b.tags[i] == Tag::Ref
                        && b.decode_place(b.data[i][0]).is_some_and(|p| {
                            matches!(
                                p.root,
                                hd_tir::ir::PlaceRoot::Local(..)
                                    | hd_tir::ir::PlaceRoot::Global(..)
                            )
                        })
                });
                let (function, _) = match made {
                    Some(i) => {
                        let word = self.b.body().data[i][0];
                        let t = self
                            .ref_of(receiver_ty)
                            .map_or(receiver_ty, |(inner, _)| self.deref_ty(inner));
                        let read = self
                            .b
                            .emit(Tag::Read, word, ReadMode::Use as u32, t, n.index());
                        (read, t)
                    }
                    None => self.emit_deref(*receiver, receiver_ty, n.index()),
                };
                let rec = self.b.call_args_record(args, Providers::None);
                if bang {
                    self.check_bang(false, n);
                }
                Some((
                    self.b.emit(Tag::CallValue, function.0, rec, ret, n.index()),
                    ret,
                ))
            }
            _ => None,
        }
    }

    /// Emits a `Call`, or an `Await` for a bang call of a suspending
    /// callee; a plain call of one is a cold `Suspend[T]`.
    pub(crate) fn emit_call(
        &mut self,
        c: &Callee,
        refs: &[Ref],
        ret: Ty,
        suspends: bool,
        bang: bool,
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        let pool = self.pool();
        // A call of a known item reaches its body: a method call, inherent
        // or associated, reads what that body reads
        // (`names.init.transitive`, `names.exec.methods`).
        // A call written by its callee's name uses the callee; an
        // operator's or a desugared call names none.
        if matches!(
            n.kind(),
            SyntaxKind::CallExpr | SyntaxKind::TrailingCallExpr
        ) {
            match c {
                Callee::Item { def, .. } => self.note_use(*def, &[], n),
                Callee::TraitMethod { method, .. } => self.note_use(*method, &[], n),
            }
        }
        if let Callee::Item { def, .. } = c {
            self.note_call(*def);
            if self.step_depth > 0 && self.cx.source_facts.is_some() && self.starts_step(*def) {
                self.tool_facts.nested_steps.push(n.index());
            }
            // `Ptr[T]`'s `read` and `write` (lib/std/rt/memory.hd) are a
            // read and a store of the place at the pointer's target.
            let key = self
                .cx
                .lookup
                .item(*def)
                .and_then(hd_resolve::Item::intrinsic);
            let key = key.map(|k| self.cx.names.text(k));
            if let (Some(k @ ("ptr_read" | "ptr_write")), [p, rest @ ..]) = (key, refs) {
                let root = hd_tir::ir::PlaceRoot::Ptr(*p);
                let word = self.b.place(&hd_tir::ir::Place { root, proj: vec![] });
                let (tag, w, ty) = match rest {
                    [v] if k == "ptr_write" => (Tag::Store, v.0, Ty::VOID),
                    _ => (Tag::Read, ReadMode::Use as u32, ret),
                };
                return (self.b.emit(tag, word, w, ty, n.index()), ty);
            }
            // A `std.simd` intrinsic is its one `Vector` operation, never
            // a call (docs/compiler/lowering-catalog.md, SIMD "TIR").
            if let Some(op) = key.and_then(hd_tir::ir::VecOp::from_key) {
                let ops = self.b.refs_record(refs);
                return (
                    self.b.emit(Tag::Vector, op as u32, ops, ret, n.index()),
                    ret,
                );
            }
            if let Some(op) = key.and_then(hd_tir::ir::PrimOp::from_simd_key) {
                return (self.b.prim(op as u32, refs, ret, n.index()), ret);
            }
        }
        // `fn.caller.site-argument`: a `@track_caller` callee takes the call
        // site's record after its written arguments.
        let with_site;
        let refs = match c {
            Callee::Item { def, .. } => match self.tracked_caller(*def) {
                Some(reads_args) => {
                    let mut v = refs.to_vec();
                    v.push(self.site_arg(reads_args, n));
                    with_site = v;
                    &with_site[..]
                }
                None => refs,
            },
            Callee::TraitMethod { .. } => refs,
        };
        let ret = self.open_projections(ret, ProjectSite::Result, n);
        if bang {
            self.check_bang(suspends, n);
        }
        if suspends && !bang && self.bare_step {
            return self.suspending_pipe_step(n);
        }
        if suspends && !bang {
            let suspend = self.cx.names.known.suspend;
            let st = pool.intern_ty(&TyData::Adt(AdtId::Declared(suspend), pool.list(&[ret])));
            return (self.b.call(c, refs, Providers::None, st, n.index()), st);
        }
        let r = self.b.call(c, refs, Providers::None, ret, n.index());
        if suspends && bang {
            self.b.body_mut().tags[r.0 as usize] = Tag::Await;
        }
        (r, ret)
    }

    /// `t` with each projection whose self type inference has not fixed
    /// replaced by a fresh variable: a pending goal fixes it once that
    /// type is known, so the rest of the statement can use the result,
    /// and an argument can fix the self type and the projection together.
    pub(crate) fn open_projections(&mut self, t: Ty, site: ProjectSite, n: NodeRef<'_>) -> Ty {
        enum Build {
            Adt(AdtId, Option<Ty>),
            Ref(bool, bool),
            Fn(hd_types::RowId, bool, hd_types::Inputs, hd_types::FnDeps),
        }
        enum Work {
            Open(Ty, usize),
            Done(Build, usize, usize),
        }
        let pool = self.pool();
        let mut values = vec![t];
        hd_base::stack::all(Work::Open(t, 0), |work, stack| {
            match work {
                Work::Done(build, start, out) => {
                    let data = match build {
                        Build::Adt(id, rest) => {
                            values.extend(rest);
                            TyData::Adt(id, pool.list(&values[start..]))
                        }

                        Build::Ref(mutable, counted) => TyData::Ref {
                            inner: values[start],
                            mutable,
                            counted,
                        },
                        Build::Fn(row, suspends, inputs, deps) => {
                            let last = values.len() - 1;
                            TyData::Fn {
                                params: pool.list(&values[start..last]),
                                result: values[last],
                                row,
                                suspends,
                                inputs,
                                deps,
                            }
                        }
                    };
                    values.truncate(start);
                    values[out] = pool.intern_ty(&data);
                }
                Work::Open(t, out) => {
                    let t = self.infer.resolve(pool, t);
                    values[out] = t;
                    if !pool.has_assoc(t) || !pool.has_infer(t) {
                        return true;
                    }
                    let start = values.len();
                    let build = match pool.get(t) {
                        TyData::Assoc {
                            assoc,
                            trait_,
                            self_ty,
                            args,
                        } => {
                            let self_ty = self.resolved(self_ty);
                            if !pool.has_infer(self_ty) {
                                return true;
                            }
                            let n_trait =
                                self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
                            let mut av = pool.list_items(args).to_vec();
                            while av.len() < n_trait {
                                av.push(self.infer.fresh(pool, VarKind::General));
                            }
                            let var = self.infer.fresh(pool, VarKind::General);
                            self.pending.push(crate::body::PendingGoal {
                                operand: hd_tir::ir::Ref(hd_tir::ir::NONE),
                                result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                                report: None,
                                region_source: None,
                                tref: TraitRef {
                                    trait_,
                                    self_ty,
                                    args: pool.list(&av),
                                },
                                at: n.index(),
                                kind: crate::body::Waiting::Project { assoc, var, site },
                            });
                            values[out] = var;
                            return true;
                        }
                        TyData::Adt(id, args) => {
                            // Tuple-rest projections retain their written identity.
                            let rest = if let Some((fixed, Some(rest))) = pool.product_parts(t) {
                                values.extend_from_slice(fixed);
                                Some(rest)
                            } else {
                                values.extend_from_slice(pool.list_items(args));
                                None
                            };
                            Build::Adt(id, rest)
                        }
                        TyData::Ref {
                            inner,
                            mutable,
                            counted,
                        } => {
                            values.push(inner);
                            Build::Ref(mutable, counted)
                        }
                        TyData::Fn {
                            params,
                            result,
                            row,
                            suspends,
                            inputs,
                            deps,
                        } => {
                            values.extend_from_slice(pool.list_items(params));
                            values.push(result);
                            Build::Fn(row, suspends, inputs, deps)
                        }
                        _ => return true,
                    };
                    stack.push(Work::Done(build, start, out));
                    stack.extend(
                        (start..values.len())
                            .rev()
                            .map(|i| Work::Open(values[i], i)),
                    );
                }
            }
            true
        });
        values[0]
    }

    // ------------------------------------------------------------ variants

    /// `.V`, `.V(args)`: a variant of the expected enum, `Option` or
    /// `Result`.
    pub(crate) fn variant_value(
        &mut self,
        v: NodeRef<'_>,
        args: &Args<'_>,
        want: Option<Ty>,
        call: Option<NodeRef<'_>>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let at = call.unwrap_or(v);
        let want = want.map(|w| self.joins.hint(w).unwrap_or(w));
        let name = self.cx.src.text(self.cx.src.last(v)).to_owned();
        let w = want.map(|w| self.infer.shallow(pool, w));
        let enum_ty = match w.map(|w| pool.get(w)) {
            Some(TyData::Adt(..)) => w.unwrap_or(Ty::POISON),
            // A poisoned expectation already reported its error.
            Some(TyData::Poison) => return Ok((Ref(NONE), Ty::POISON)),
            // An open expectation may still resolve to an optional or a
            // `Result` from the context around the call. A join site's own
            // variable is no expectation (`types.lct.contextual.error`).
            Some(TyData::Infer(_))
                if !want.is_some_and(|w| self.joins.is_site(w))
                    && matches!(name.as_str(), "Some" | "None" | "Ok" | "Err") =>
            {
                match name.as_str() {
                    "Some" | "None" => {
                        let t = self.infer.fresh(pool, VarKind::General);
                        self.row_argument_vars(self.cx.names.known.option, &[t], v);
                        self.optional(t)
                    }
                    _ => {
                        let a = self.infer.fresh(pool, VarKind::General);
                        let b = self.infer.fresh(pool, VarKind::General);
                        self.row_argument_vars(self.cx.names.known.result, &[a, b], v);
                        pool.intern_ty(&TyData::Adt(
                            AdtId::Declared(self.cx.names.known.result),
                            pool.list(&[a, b]),
                        ))
                    }
                }
            }
            _ => {
                let mut msg = format!("`.{name}` needs an expected enum type");
                if matches!(name.as_str(), "Some" | "None")
                    && want.is_some_and(|t| matches!(pool.get(t), TyData::Fn { .. }))
                {
                    msg.push_str("; an optional function is `(fn(...) -> T)?`, while `fn(...) -> T?` returns an optional value");
                }
                self.err(Code::MissingContextualEnumType, v, &msg);
                return Ok((Ref(NONE), Ty::POISON));
            }
        };
        // `expr.name.contextual.rules`: with no call, `.Variant` is what
        // `Enum.Variant` is, so a payload variant is a function value or,
        // with two or more fields, `unsaturated-enum-constructor`
        // (`data.enum.fn-value`).
        if call.is_none()
            && let Some(r) = self.variant_fn_value(enum_ty, &name, want, v)
        {
            return Ok(r);
        }
        self.variant_by_name(enum_ty, &name, args, at)
    }

    /// A variant's index and payload field types under the enum's
    /// arguments; `Option`'s are `None` 0 and `Some` 1.
    pub(crate) fn variant_fields(&self, enum_ty: Ty, name: &str) -> Option<(u32, Vec<Ty>)> {
        let pool = self.pool();
        let t = self.infer.shallow(pool, enum_ty);
        match pool.get(t) {
            TyData::Adt(ANON_SUM, args) => {
                let index = name.strip_prefix('_')?.parse::<usize>().ok()?;
                if name != format!("_{index}") {
                    return None;
                }
                let member = pool.list_items(args).get(index).copied()?;
                Some((u32::try_from(index).ok()?, vec![member]))
            }
            TyData::Adt(AdtId::Declared(def), args) => {
                let ItemData::Enum { variants, .. } = &self.cx.lookup.item(def)?.data else {
                    return None;
                };
                let sym = self.cx.names.syms.intern(name);
                let i = variants.iter().position(|v| v.name == sym)?;
                let type_items = pool.list_items(args);
                let fs = variants[i]
                    .fields
                    .iter()
                    .map(|f| pool.subst_owner(f.ty, def, type_items))
                    .collect();
                Some((u32::try_from(i).ok()?, fs))
            }
            _ => None,
        }
    }

    /// Whether `t` is an enum or a union, whose values are its variants.
    fn has_variants(&self, t: Ty) -> bool {
        let pool = self.pool();
        match pool.get(self.infer.shallow(pool, t)) {
            TyData::Adt(ANON_SUM, _) => true,
            TyData::Adt(AdtId::Declared(def), _) => self
                .cx
                .lookup
                .item(def)
                .is_some_and(|i| matches!(i.data, ItemData::Enum { .. })),
            _ => false,
        }
    }

    /// The anonymous union fixed by the expected result of `Union._k`.
    fn union_constructor_type(&mut self, want: Option<Ty>, n: NodeRef<'_>) -> Option<Ty> {
        let pool = self.pool();
        let Some(want) = want else {
            self.err(
                Code::CannotInferType,
                n,
                "`Union._k` needs an expected union result; add a type annotation",
            );
            return None;
        };
        let mut t = self.infer.shallow(pool, want);
        if let TyData::Fn { result, .. } = pool.get(self.resolved(t)) {
            t = self.infer.shallow(pool, result);
        }
        t = self.resolved(t);
        match pool.get(t) {
            TyData::Adt(ANON_SUM, _) => Some(t),
            TyData::Poison => Some(Ty::POISON),
            _ => {
                self.err(
                    Code::CannotInferType,
                    n,
                    "`Union._k` needs an expected union result; add a type annotation",
                );
                None
            }
        }
    }

    // ------------------------------------------------------------ members

    /// `Type.Variant`, `module.item` and other static member values, or
    /// `None` when `base` is a value.
    pub(crate) fn static_member_value(
        &mut self,
        base: NodeRef<'_>,
        name: &str,
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<Option<(Ref, Ty)>> {
        if base.kind() == SyntaxKind::NameExpr
            && self.cx.src.text(self.cx.src.first(base)) == "Union"
        {
            let Some(t) = self.union_constructor_type(want, n) else {
                return Ok(Some((Ref(NONE), Ty::POISON)));
            };
            if t == Ty::POISON {
                return Ok(Some((Ref(NONE), Ty::POISON)));
            }
            if let Some(v) = self.variant_fn_value(t, name, want, n) {
                return Ok(Some(v));
            }
            return Ok(Some(self.variant_by_name(t, name, &Args::empty(), n)?));
        }
        let named = if base.kind() == SyntaxKind::FieldExpr {
            self.module_item(base)
        } else {
            let text = self.cx.src.text(self.cx.src.first(base)).to_owned();
            // `Self.Variant` in an implementation for an enum names the
            // target's variant (`names.self-type.impl`).
            if text == "Self"
                && let Some(t) = self.self_ty
                && self.has_variants(t)
            {
                if let Some(v) = self.variant_fn_value(t, name, want, n) {
                    return Ok(Some(v));
                }
                return Ok(Some(self.variant_by_name(t, name, &Args::empty(), n)?));
            }
            self.scope_name(&text)
        };
        match named {
            Some(Named::Poison) => Ok(Some(self.poison_value(n))),
            Some(Named::Missing) => Ok(Some((Ref(NONE), Ty::POISON))),
            Some(Named::Module(m)) => {
                let Some(def) = self.export(m, name) else {
                    self.missing_export(m, name, n);
                    return Ok(Some((Ref(NONE), Ty::POISON)));
                };
                self.declaration_value(def, name, want, n).map(Some)
            }
            Some(Named::Item(def)) if self.is_enum_head(def) => {
                self.note_use(def, &[], base);
                let t = self.ctor(def, &[], n);
                // An alias of an enum names its variants as the enum does,
                // an unknown one included; an alias of any other type has
                // none (`types.alias.same`).
                if self.kind_of_item(def) == Some(HeadKind::Alias) && !self.has_variants(t) {
                    return Ok(None);
                }
                if let Some(v) = self.variant_fn_value(t, name, want, n) {
                    return Ok(Some(v));
                }
                Ok(Some(self.variant_by_name(t, name, &Args::empty(), n)?))
            }
            _ => Ok(None),
        }
    }

    /// `Enum.Variant` without an argument clause as a function value
    /// (`data.enum.fn-value`): a variant with one payload field is the
    /// closure that builds it, typed from the expected function type
    /// where there is one (`data.enum.fn-value.generic-argument`). One
    /// with two or more fields is `unsaturated-enum-constructor`. `None`
    /// for a payload-free variant, an enum value, and for an unknown one.
    fn variant_fn_value(
        &mut self,
        t: Ty,
        name: &str,
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let pool = self.pool();
        let (index, fields) = self.variant_fields(t, name)?;
        if !fields.is_empty() {
            self.note_member_use(t, &[name], n);
        }
        match fields.len() {
            0 => return None,
            1 => {}
            _ => {
                let msg = format!(
                    "`{name}` takes {} values, so it is not a function value; call it",
                    fields.len()
                );
                self.err(Code::UnsaturatedEnumConstructor, n, &msg);
                return Some((Ref(NONE), Ty::POISON));
            }
        }
        let payload = fields[0];
        // `ref.lifetime.enum.construct`: an enum with lifetimes takes them
        // from the payload, as an elided result would.
        let deps = if pool.ref_slots(t) > 0 {
            pool.fn_deps_written(&[payload], t, &[])
        } else {
            hd_types::FnDeps::NONE
        };
        let ft = pool
            .fn_ty(pool.list(&[payload]), t, hd_types::RowId::EMPTY)
            .deps(deps)
            .intern();
        self.fit_expected(ft, want);
        // The enum's own type arguments are decided like a reference's.
        let targs = match pool.get(self.infer.resolve(pool, t)) {
            TyData::Adt(_, args) => pool.list_items(args).to_vec(),
            _ => vec![],
        };
        for a in targs {
            self.ref_params.push((a, None, n.index()));
        }
        let syn = n.index();
        let sym = self.cx.names.syms.intern("$0");
        let param = self.b.local(payload, sym, local_flags::PARAM, syn);
        let mark = self.b.open_sub(&[param]);
        let blk = self.b.open_block();
        let value = self.b.get(param, ReadMode::Use, payload, syn);
        let rec = self.b.refs_record(&[value]);
        let made = self.b.emit(Tag::NewVariant, index, rec, t, syn);
        let root = self.b.close_block(blk, Some(made), t, syn);
        Some((self.b.close_sub(mark, root, ft, syn), ft))
    }

    /// Whether `def` names an enum, or an alias that may expand to one
    /// (`Option` is an alias of the built-in optional): `Name.Variant` can
    /// then name a variant.
    fn is_enum_head(&self, def: DefId) -> bool {
        matches!(
            self.kind_of_item(def),
            Some(HeadKind::Enum | HeadKind::Alias)
        )
    }

    /// A variant value of `t` from positional or named payload values.
    fn variant_by_name(
        &mut self,
        t: Ty,
        name: &str,
        args: &Args<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let Some((index, fields)) = self.variant_fields(t, name) else {
            let best = hd_diag::suggest::best_match(name, self.variant_names(t), |_| true)
                .map(str::to_owned);
            let did = hd_diag::suggest::did_you_mean(best.as_deref());
            let msg = format!("no variant `{name}` of {}{did}", self.show(t));
            self.err(Code::UnknownVariant, n, &msg);
            if let Some(span) = self.member_span(n, name) {
                self.diags.add_typo_fix(span, best.as_deref());
            }
            return Ok((Ref(NONE), Ty::POISON));
        };
        self.note_member_use(t, &[name], n);
        let names = self.variant_field_names(t, name);
        let params: Vec<_> = names
            .iter()
            .zip(&fields)
            .map(|(name, &ty)| (self.cx.names.syms.intern(name), ty))
            .collect();
        let refs = self.constructor_args(
            (t, Some(index)),
            &params,
            args,
            n,
            name,
            ArgumentDestination::Payload,
        )?;
        if refs.len() != fields.len() {
            return Ok((Ref(NONE), Ty::POISON));
        }
        // A payload field written by its label, `label: value`.
        for (label, value) in &args.named {
            let src = &self.cx.src;
            let token = src
                .first(*value)
                .raw()
                .checked_sub(2)
                .map(TokenIdx::from_raw);
            if let Some(token) = token.filter(|&t| src.text(t) == label) {
                let span = src.token_span(token);
                self.note_member_at(t, &[name, label], span);
            }
        }
        self.check_construct_bounds(t, n)?;
        let rec = self.b.refs_record(&refs);
        Ok((self.b.emit(Tag::NewVariant, index, rec, t, n.index()), t))
    }

    /// A variant's payload field names (`0`, `1`... when positional).
    pub(crate) fn variant_field_names(&self, t: Ty, name: &str) -> Vec<String> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        let Some((def, _)) = pool.adt(t) else {
            return vec!["0".into()];
        };
        let Some(ItemData::Enum { variants, .. }) = self.cx.lookup.item(def).map(|i| &i.data)
        else {
            return vec![];
        };
        let sym = self.cx.names.syms.intern(name);
        variants.iter().find(|v| v.name == sym).map_or_default(|v| {
            v.fields
                .iter()
                .map(|f| self.cx.names.text(f.name).to_owned())
                .collect()
        })
    }

    /// `base.name(args)` and `Base::name(args)`.
    fn member_call(
        &mut self,
        n: NodeRef<'_>,
        callee: NodeRef<'_>,
        args: &Args<'_>,
        bang: bool,
        want: Option<Ty>,
        method_targs: Vec<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let [base] = callee.parts();
        let name = self.cx.src.text(self.cx.src.last(callee)).to_owned();
        if base.kind() == SyntaxKind::NameExpr
            && self.cx.src.text(self.cx.src.first(base)) == "Union"
            && self.find_local(self.sym_of(base)).is_none()
        {
            let Some(t) = self.union_constructor_type(want, n) else {
                return Ok((Ref(NONE), Ty::POISON));
            };
            if t == Ty::POISON {
                return Ok((Ref(NONE), Ty::POISON));
            }
            return self.variant_by_name(t, &name, args, n);
        }
        // Static forms: a type, a type parameter, a trait or a module,
        // each also through a module (`text.StringBuilder::new()`).
        if matches!(base.kind(), SyntaxKind::NameExpr | SyntaxKind::TypeArgsExpr)
            && (base.kind() == SyntaxKind::TypeArgsExpr
                || self.find_local(self.sym_of(base)).is_none())
            || base.kind() == SyntaxKind::FieldExpr
        {
            let (bnode, explicit) = if base.kind() == SyntaxKind::TypeArgsExpr {
                let [inner, tl] = base.parts();
                let gens = self.explicit_generics(inner);
                (inner, self.explicit_targs(inner, tl, &gens)?)
            } else {
                (base, vec![])
            };
            let text = self.cx.src.text(self.cx.src.first(bnode)).to_owned();
            let named = if bnode.kind() == SyntaxKind::FieldExpr {
                self.module_item(bnode)
            } else {
                if let Some(p) = self.type_param(&text) {
                    // `Self` in an impl names its target, and resolves as
                    // the target's name does (`names.self-type.impl`):
                    // its variants and its inherent functions. Only a type
                    // parameter, a trait's `Self` included, resolves
                    // through its bounds.
                    let is_param = matches!(self.pool().get(p), TyData::Param(_));
                    if !is_param && self.variant_fields(p, &name).is_some() {
                        return self.variant_by_name(p, &name, args, n);
                    }
                    self.method_targs = method_targs;
                    return self.static_on_type(p, &name, args, (n, bang), is_param, want);
                }
                if let Some(p) = Prim::ALL.iter().find(|p| p.name() == text) {
                    self.method_targs = method_targs;
                    return self.static_on_type(Ty::prim(*p), &name, args, (n, bang), false, want);
                }
                self.scope_name(&text)
            };
            if let Some(Named::Item(def)) = named {
                self.note_use(def, &[], bnode);
            }
            match named {
                Some(Named::Poison) => return Ok(self.poison_value(n)),
                Some(Named::Missing) => return Ok((Ref(NONE), Ty::POISON)),
                Some(Named::Module(m)) => {
                    let Some(item) = self
                        .export(m, &name)
                        .and_then(|def| self.cx.lookup.item(def))
                    else {
                        self.missing_export(m, &name, callee);
                        return Ok((Ref(NONE), Ty::POISON));
                    };
                    self.note_use(item.def, &[], callee);
                    return self.call_item(item, &explicit, args, n, bang, want);
                }
                Some(Named::Item(def)) => match self.kind_of_item(def) {
                    Some(HeadKind::Enum | HeadKind::Alias)
                        if {
                            let et = self.ctor(def, &explicit, n);
                            self.variant_fields(et, &name).is_some()
                        } =>
                    {
                        // A variant has no type parameters of its own; the
                        // enum's go before the `.`
                        // (`fn.generic.explicit.too-long-count`).
                        if !method_targs.is_empty() {
                            let msg = format!(
                                "{} type arguments are written, but the variant `{name}` takes 0; write the enum's before the `.`, as in `{}::[..].{name}`",
                                method_targs.len(),
                                self.cx.names.display_name(def)
                            );
                            self.err(Code::ArgumentCount, n, &msg);
                        }
                        let t = self.ctor(def, &explicit, n);
                        let t = match want {
                            Some(w) if self.can_unify(w, t) => {
                                self.expect_ty(t, w, n, "variant", ExpectPosition::General);
                                t
                            }
                            _ => t,
                        };
                        return self.variant_by_name(t, &name, args, n);
                    }
                    Some(HeadKind::Trait) => {
                        self.method_targs = method_targs;
                        return self.trait_static(def, explicit, &name, args, n, bang);
                    }
                    Some(
                        HeadKind::Struct | HeadKind::Enum | HeadKind::Alias | HeadKind::Newtype,
                    ) => {
                        let t = self.ctor(def, &explicit, n);
                        self.method_targs = method_targs;
                        return self.static_on_type(t, &name, args, (n, bang), false, want);
                    }
                    // A function's, and a name with no item kind, is a
                    // value: its method call is checked below.
                    Some(HeadKind::Fn | HeadKind::Impl | HeadKind::Binding) | None => {}
                },
                None => {}
            }
        }
        let base = self.bound_name(base)?;
        // A `&self` or `&mut self` method on a place takes its address
        // (`fn.method.auto-address`).
        let (mut recv, mut rt, pick) = match self.auto_address_call(base, &name)? {
            Receiver::Addressed(recv, rt, pick) => {
                self.method_targs = method_targs;
                return self.method_on_picked(recv, rt, &name, args, (n, bang), want, pick);
            }
            Receiver::Value(recv, rt, pick) => (recv, rt, pick),
        };
        if matches!(pick, ReceiverPick::OwnValue(_)) {
            self.method_targs = method_targs;
            return self.method_on_picked(recv, rt, &name, args, (n, bang), want, pick);
        }
        if matches!(pick, ReceiverPick::Failed(_)) {
            // A failed declaration with a by-value receiver was already
            // picked on the referent. Preserve its ordinary value read;
            // no reference-kind lookup may probe that same failure again.
            let (recv, rt) = match self.ref_of(rt) {
                Some(_) => self.emit_deref(recv, rt, base.index()),
                None => (recv, rt),
            };
            self.method_targs = method_targs;
            return self.method_on_picked(recv, rt, &name, args, (n, bang), want, pick);
        }
        // `ref.read.auto`: through outer reference levels, as Rust's
        // auto-deref, down to the last reference or to one whose referent
        // has the method itself.
        while let Some((inner, _)) = self.ref_of(rt) {
            let vt = self.deref_ty(inner);
            if self.ref_of(vt).is_none() || self.resolve_method(vt, &name)?.is_some() {
                break;
            }
            (recv, rt) = self.emit_deref(recv, rt, base.index());
        }
        // `ref.read.auto.by-value`, Rust's order: a reference's own
        // method taking it by value comes before its referent's methods,
        // unless the referent's method takes exactly this reference.
        if let Some((inner, mutable)) = self.ref_of(rt) {
            let vt = self.deref_ty(inner);
            let counted = self.ref_counted(rt).unwrap_or(true);
            if self.ref_receiver_kind_named(vt, &name)? != Some((mutable, counted))
                && self.own_value_method(rt, &name)?
            {
                self.method_targs = method_targs;
                return self.method_on(recv, rt, &name, args, (n, bang), want);
            }
        }
        // A method call through a reference calls it on the referenced
        // value (`ref.read.auto`), unless the method takes a reference.
        if let Some(passed) = self.pass_reference_receiver(recv, rt, &name, base)? {
            self.method_targs = method_targs;
            return self.method_on_picked(passed.0, passed.1, &name, args, (n, bang), want, pick);
        }
        let via_dyn = self.dyn_ref_of(rt).map(|(_, m)| (m, base.index()));
        let (recv, rt) = match self.ref_of(rt) {
            Some(_) => self.emit_deref(recv, rt, base.index()),
            None => (recv, rt),
        };
        self.method_targs = method_targs;
        // Through a trait value reference, `&self` and `&mut self` methods
        // are available (`trait.dyn.ref.member`).
        self.dyn_recv = via_dyn;
        self.method_on_picked(recv, rt, &name, args, (n, bang), want, pick)
    }

    /// `T.name(args)` on a type: an inherent associated function, or a
    /// trait's static method through a bound of a parameter.
    fn static_on_type(
        &mut self,
        t: Ty,
        name: &str,
        args: &Args<'_>,
        (n, bang): (NodeRef<'_>, bool),
        is_param: bool,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        if !is_param && let Some((method, impl_def, impl_args)) = self.find_inherent(t, name) {
            let Some(sig) = self.sig_of(method) else {
                return Ok(self.poison_value(n));
            };
            let explicit = std::mem::take(&mut self.method_targs);
            let mut vars = self.fresh_generics(&sig, &explicit, n)?;
            self.unsolvable_consts(&sig, method, explicit.len(), &mut vars, n);
            let inst =
                |x: Ty| pool.subst_owner(pool.subst_owner(x, impl_def, &impl_args), method, &vars);
            let params: Vec<(Symbol, Ty)> =
                sig.params.iter().map(|(s, x)| (*s, inst(*x))).collect();
            let mut all = impl_args.clone();
            all.extend(&vars);
            self.default_owner = Some((method, pool.list(&all), vec![]));
            let inferred = inferred_formals(self, method, &sig, &explicit, &params);
            let closure_wants = fn_bound_formals(self, method, &sig, &params, &inst);
            let parameter_hints = self.parameter_hints(inst(sig.ret), &params, want)?;
            let formals = Formals {
                hints: &parameter_hints,
                params: &params,
                defaults: &sig.defaults,
                variadic: sig.variadic,
                inferred: &inferred,
                closure_wants: Some(&closure_wants),
                destination: ArgumentDestination::Call,
                crossing: &sig.crossing,
            };
            let refs = self.check_args(&formals, 0, args, n, name)?;
            self.finish_result_hint(inst(sig.ret), want);
            self.fill_method_defaults(&sig, &vars, &inst, want)?;
            self.row_argument_vars(impl_def, &impl_args, n);
            self.open_call_params(method, &vars, &refs, n);
            self.bounds_of(method, &sig, &vars, &inst, n)?;
            self.impl_bounds_of_root(impl_def, &impl_args, n, Some(t), None, Ref(NONE))?;
            self.inherent_row(method, &sig, (impl_def, &impl_args), &vars, n);
            let mut targs = impl_args.clone();
            targs.extend(&vars);
            let c = Callee::Item {
                def: method,
                targs: pool.list(&targs),
            };
            let ret = self.normalize_deep(inst(sig.ret))?;
            if let Some(lowered) = self.lowered_call(&c, &refs, ret, bang, n) {
                return Ok(lowered);
            }
            return Ok(self.emit_call(&c, &refs, ret, sig.suspends, bang, n));
        }
        // A trait method with no receiver through a bound (`N::zero()`).
        let sym = self.cx.names.syms.intern(name);
        // Through a type, the trait part of `Methods`
        // (`trait.assoc-call.type.traits`): `X::from(v)` chooses among
        // `X`'s instantiations of `From` like a dot call.
        if !is_param {
            match self.trait_part(t, &self.available_traits(sym))? {
                Some(Hit::UnknownReceiver(on)) => {
                    return Ok(self.unknown_method_receiver(&on, name, n));
                }
                Some(Hit::Ambiguous(found)) => {
                    let names: Vec<String> = self
                        .cx
                        .names
                        .display_names(&found)
                        .iter()
                        .map(|d| format!("`{d}`"))
                        .collect();
                    let msg = format!(
                        "`{}::{name}` is ambiguous: the traits {} each supply it; write `Trait::{name}(..)`",
                        self.show(t),
                        names.join(" and ")
                    );
                    self.err(Code::AmbiguousMethod, n, &msg);
                    return Ok((Ref(NONE), Ty::POISON));
                }
                Some(Hit::Choice {
                    trait_,
                    method,
                    cands,
                }) => {
                    return self.choose_method(
                        (trait_, method, t),
                        (&cands.cands, Some(&cands)),
                        None,
                        args,
                        (n, bang),
                        want,
                    );
                }
                Some(Hit::Trait {
                    trait_,
                    method,
                    args: targs,
                    ..
                }) => {
                    return self.trait_method_call(
                        TraitTarget {
                            trait_,
                            method,
                            self_ty: t,
                            args: targs,
                        },
                        None,
                        args,
                        n,
                        (bang, want),
                    );
                }
                _ => {
                    let msg = format!("no method `{name}` on {}", self.show(t));
                    if self.no_method(t, name, (n, want), &msg) && !bang {
                        if name == "new" {
                            self.empty_map_fix(t, args, n, want);
                        }
                        self.call_form_fix(t, name, (args, n), want);
                    }
                    return Ok((Ref(NONE), Ty::POISON));
                }
            }
        }
        // `T::f(args)`, where `T` is a type parameter, resolves `f`
        // through the bounds of `T`: exactly one trait among the bounds
        // and their supertraits may declare it
        // (`trait.assoc-call.parameter`, `trait.assoc-call.parameter.one`).
        // Every call through a type returned above, so `T` is a parameter.
        let bound_hits: Vec<(DefId, DefId)> = {
            let bounds = self.bound_traits(t, sym);
            self.declaring_among(bounds, sym)
        };
        match bound_hits.as_slice() {
            // Exactly one bound declares the method: statically
            // resolved through it (`trait.assoc-call.parameter`).
            [(tr, m)] => {
                let (tr, m) = (*tr, *m);
                return self.trait_method_call(
                    TraitTarget {
                        trait_: tr,
                        method: m,
                        self_ty: t,
                        args: vec![],
                    },
                    None,
                    args,
                    n,
                    (bang, want),
                );
            }
            // Two or more do: an error (`trait.assoc-call.parameter.one`).
            [_, _, ..] => {
                let names: Vec<String> = bound_hits
                    .iter()
                    .map(|(tr, _)| format!("`{}`", self.cx.names.display_name(*tr)))
                    .collect();
                let msg = format!(
                    "`{}::{name}` is ambiguous: the bounds {} each declare it; write one bound's trait explicitly",
                    self.show(t),
                    names.join(" and ")
                );
                self.err(Code::AmbiguousMethod, n, &msg);
                return Ok((Ref(NONE), Ty::POISON));
            }
            [] => {}
        }
        let msg = format!("no method `{name}` on {}", self.show(t));
        self.no_method(t, name, (n, want), &msg);
        Ok((Ref(NONE), Ty::POISON))
    }

    /// `Trait::method(args)`: the self type comes from the arguments; the
    /// trait's arguments are the written ones (`Combine::[i32]::combine`,
    /// `trait.qualified.trait-arguments`), the rest fresh.
    fn trait_static(
        &mut self,
        tr: DefId,
        trait_args: Vec<Ty>,
        name: &str,
        args: &Args<'_>,
        n: NodeRef<'_>,
        bang: bool,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let sym = self.cx.names.syms.intern(name);
        // The caller resolved `tr` as a trait.
        let found = match self.cx.lookup.item(tr).map(|i| &i.data) {
            Some(ItemData::Trait(td)) => td.methods.iter().find(|(s, _)| *s == sym),
            _ => None,
        };
        let Some(&(_, m)) = found else {
            let msg = format!(
                "no method `{name}` on trait {}",
                self.cx.names.display_name(tr)
            );
            self.err(Code::UnknownMethod, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        };
        // Inside a template, `Structure::f(..)` and `Trait::f(..)` of the
        // derived trait have the template's `T` as `Self`
        // (`annot.template.qualified-self`).
        let (self_ty, track_self) = match self.template_self(tr) {
            Some(t) => (t, false),
            None => (self.infer.fresh(pool, VarKind::General), true),
        };
        let out = self.trait_method_call(
            TraitTarget {
                trait_: tr,
                method: m,
                self_ty,
                args: trait_args,
            },
            None,
            args,
            n,
            (bang, None),
        );
        // A `Self` nothing determines reports at the end of the body,
        // once the arguments and the expected type had their chance
        // (`trait.assoc-call.trait.undetermined`).
        if track_self {
            self.assoc_self.push((self_ty, n.index()));
        }
        out
    }

    /// A declaration's signature without inferred result or row overlays.
    /// Reads of parameters and generics borrow this instead of cloning it.
    /// ruled out: `MethodIndex`, trait method tables and stdpack select function
    /// or method items. TIR analyses also query constructors, which have none.
    pub(crate) fn declared_sig(&self, d: DefId) -> Option<&FnSig> {
        self.cx.lookup.item(d).and_then(Item::sig)
    }

    pub(crate) fn sig_of(&self, d: DefId) -> Option<FnSig> {
        Some(self.with_result(d, self.declared_sig(d)?.clone()))
    }

    /// The bounds of a callee's own parameters, under its full
    /// instantiation (`Self` and the owner's parameters included).
    pub(crate) fn bounds_of(
        &mut self,
        owner: DefId,
        sig: &FnSig,
        vars: &[Ty],
        inst: &dyn Fn(Ty) -> Ty,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let pool = self.pool();
        for (index, g) in (0u16..).zip(&sig.generics) {
            let i = usize::from(index);
            for (bound, b) in g.bounds.iter().enumerate() {
                let b = inst(*b);
                if let TyData::TraitValue {
                    def: tr, args: ta, ..
                } = pool.get(b)
                {
                    let tref = TraitRef {
                        trait_: tr,
                        self_ty: vars[i],
                        args: ta,
                    };
                    self.require_param_bound(tref, n, ParamRef { owner, index }, bound)?;
                }
            }
        }
        for (i, g) in sig.generics.iter().enumerate() {
            for b in &g.bounds {
                self.check_bindings(vars[i], inst(*b), n)?;
            }
        }
        // `trait.where.call`: the method's bounds on its owner's parameters.
        for &(p, b) in &sig.wheres {
            if let Some((trait_, args)) = pool.trait_value(inst(b)) {
                let self_ty = inst(p);
                self.require_ref(
                    TraitRef {
                        trait_,
                        self_ty,
                        args,
                    },
                    n,
                )?;
            }
        }
        Ok(())
    }

    /// The bounds of the impl that supplies a selected inherent method,
    /// at the call `n` (`names.method-lookup.inherent.bounds`). Lookup
    /// may leave a bound open before the call's arguments settle its type.
    /// Require every selected impl bound after argument inference: a type
    /// resolved by those arguments was not necessarily proved by lookup.
    /// Goals still open wait for the end of the body, as in
    /// `[1.5, 0.5].sorted()` settling to `f64` against `impl[T < Ord] List[T]`.
    pub(crate) fn impl_bounds_of(
        &mut self,
        impl_def: DefId,
        impl_args: &[Ty],
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        self.impl_bounds_of_root(impl_def, impl_args, n, None, None, Ref(NONE))
    }

    /// Keep the already known receiver/type subject on prerequisites that
    /// may wait until inference settles. No diagnostic-only type walk.
    fn impl_bounds_of_root(
        &mut self,
        impl_def: DefId,
        impl_args: &[Ty],
        n: NodeRef<'_>,
        root: Option<Ty>,
        cause: Option<crate::report_origins::Cause>,
        operand: Ref,
    ) -> StageResult<()> {
        let pool = self.pool();
        let generics = self
            .cx
            .lookup
            .item(impl_def)
            .map_or(&[][..], |i| &i.generics[..]);
        for (g, &arg) in generics.iter().zip(impl_args) {
            if g.bounds.is_empty() {
                continue;
            }
            let arg = self.infer.resolve(pool, arg);
            let traits = g
                .bounds
                .iter()
                .filter_map(|b| pool.trait_value(pool.subst_owner(*b, impl_def, impl_args)));
            for (trait_, args) in traits {
                let tref = TraitRef {
                    trait_,
                    self_ty: arg,
                    args,
                };
                if let Some(root) = root {
                    self.require_reported_bound(
                        tref,
                        n,
                        Code::UnsatisfiedTraitBound,
                        crate::body::BoundReport {
                            root,
                            kind: crate::body::BoundReportKind::ImplPrerequisite,
                            cause,
                        },
                        operand,
                    )?;
                } else {
                    self.require_ref(tref, n)?;
                }
            }
        }
        Ok(())
    }

    /// An inherent method (`names.method-lookup.inherent`): method, impl and arguments.
    pub(crate) fn find_inherent(&mut self, t: Ty, name: &str) -> Option<(DefId, DefId, Vec<Ty>)> {
        self.inherent_where(t, name, true)
    }

    /// An inherent method of a type, whatever its visibility: what the
    /// compiler's own desugarings call.
    pub(crate) fn find_inherent_any(
        &mut self,
        t: Ty,
        name: &str,
    ) -> Option<(DefId, DefId, Vec<Ty>)> {
        self.inherent_where(t, name, false)
    }

    /// No member was selected for `t.name(..)`: `private-member` when `t`
    /// itself has an inherent method `name` that is not visible here
    /// (`names.method-lookup.private`), else `unknown-method` with `msg`
    /// (`names.method-lookup.unknown`).
    /// Returns true only for an unknown method with no hidden candidate.
    pub(crate) fn no_method(
        &mut self,
        t: Ty,
        name: &str,
        position: (NodeRef<'_>, Option<Ty>),
        msg: &str,
    ) -> bool {
        self.method_failure(t, name, position, msg).0
    }

    fn method_failure(
        &mut self,
        t: Ty,
        name: &str,
        (n, want): (NodeRef<'_>, Option<Ty>),
        msg: &str,
    ) -> (bool, Option<FailedInherent>) {
        self.method_failure_with(t, name, (n, want), msg, false, (None, Ref(NONE)))
    }

    fn method_failure_with(
        &mut self,
        t: Ty,
        name: &str,
        (n, want): (NodeRef<'_>, Option<Ty>),
        msg: &str,
        checked_absent: bool,
        (cause, operand): (Option<crate::report_origins::Cause>, Ref),
    ) -> (bool, Option<FailedInherent>) {
        // A parameter bound by a trait that does not exist has the methods
        // of that trait, whatever they are; the bound is the one error.
        let bare = self.resolved(t);
        if self
            .env
            .contains(bare, DefId::NONE, hd_types::TyList::EMPTY)
        {
            self.read_poison_name = true;
            return (false, None);
        }
        // An implementation of `t` that failed to resolve or to parse may
        // have declared it; that error is the answer.
        if self.has_poisoned_impl(t) {
            self.read_poison_name = true;
            return (false, None);
        }
        let snap = self.infer.snapshot();
        let private = self.find_inherent_any(t, name).is_some();
        self.infer.rollback(snap);
        if private {
            let msg = format!(
                "the method `{name}` of {} is private to its module",
                self.show(t)
            );
            self.err(Code::PrivateMember, n, &msg);
            (false, None)
        } else {
            let hidden = self.unavailable_traits_of(t, name);
            let unmet = if checked_absent {
                None
            } else {
                let snap = self.infer.snapshot();
                let unmet = self.unmet_inherent_bound(t, name);
                self.infer.rollback(snap);
                unmet
            };
            if let Some(unmet) = unmet {
                self.report_failed_inherent(&unmet, n, cause, operand);
                (false, Some(unmet))
            } else if hidden.is_empty() {
                let (hint, best) = self.method_hint(t, name, want);
                self.err(Code::UnknownMethod, n, &format!("{msg}{hint}"));
                if let Some(span) = self.member_span(n, name) {
                    self.diags.add_typo_fix(span, best.as_deref());
                }
                (true, None)
            } else {
                let names = self.cx.names.display_names(&hidden).join("`, `");
                // One std trait supplies it: the `use` that brings it in
                // (#2746), from the same std index as a missing name's.
                let import = match hidden.as_slice() {
                    [tr] => self.cx.lookup.import_hint_of(&self.cx.names, *tr, &names),
                    _ => hd_resolve::iface::ImportHint::default(),
                };
                let msg = match &import.path {
                    Some(path) => format!("{msg}; `{names}` supplies it; add `use {path}`"),
                    None => format!(
                        "{msg}; `{names}` supplies it but is not available here, add a `use` for it"
                    ),
                };
                self.err(Code::UnknownMethod, n, &msg);
                import.add_fix(&self.cx.src, self.diags);
                (false, None)
            }
        }
    }

    /// `expr.collection.empty.map-constructor-fix`: only a type-qualified
    /// failed constructor with a known expected map type can become `{}`.
    fn empty_map_fix(&mut self, ty: Ty, args: &Args<'_>, n: NodeRef<'_>, want: Option<Ty>) {
        let pool = self.pool();
        if n.kind() != SyntaxKind::CallExpr
            || !args.positional.is_empty()
            || args.spread.is_some()
            || !args.after_spread.is_empty()
            || !args.named.is_empty()
            || args.trailing.is_some()
            || !self.method_targs.is_empty()
            || !self
                .available_traits(self.cx.names.syms.intern("new"))
                .is_empty()
            || !matches!(pool.get(self.resolved(ty)), TyData::Adt(AdtId::Declared(def), _)
                if def == self.cx.names.known.map)
        {
            return;
        }
        let Some(want) = self.literal_want(want) else {
            return;
        };
        let want = self.infer.resolve(pool, want);
        if !matches!(pool.get(want), TyData::Adt(AdtId::Declared(def), _) if def == self.cx.names.known.map)
            || pool.has_infer(want)
            || pool.has_poison(want)
            || !self.can_unify(ty, want)
        {
            return;
        }
        let span = self.cx.src.span(n);
        // A whole-call edit must not discard a comment within the call.
        if self.cx.src.text[span.lo as usize..span.hi as usize].contains('#') {
            return;
        }
        self.diags.add_fix(
            "use `{}` for an empty map",
            hd_diag::FixSafety::Exact,
            &[(span, "{}")],
        );
    }

    /// The end of an `unknown-method` message and, for a misspelt name,
    /// the method it meant ([`hd_diag::suggest::best_match`]): one the
    /// receiver has and that applies to it.
    fn method_hint(&mut self, t: Ty, name: &str, want: Option<Ty>) -> (String, Option<String>) {
        if let Some((form, numeric)) = self.call_form(t, name, want) {
            let verb = if numeric { "converts to" } else { "constructs" };
            return (
                format!("; hd {verb} `{form}` with a call: `{form}(..)`"),
                None,
            );
        }
        let bare = self.resolved(self.infer.resolve(self.pool(), t));
        let data = self.pool().get(bare);
        if name == "new"
            && matches!(data, TyData::Adt(AdtId::Declared(def), _) if def == self.cx.names.known.map)
        {
            return ("; write `{}` for an empty map".to_owned(), None);
        }
        if name == "unwrap" && self.option_arg(bare).is_some() {
            return (
                "; use `expect(message)` or `unwrap_or(fallback)`".to_owned(),
                None,
            );
        }
        let names: Vec<String> = self
            .receiver_method_names(bare)
            .into_iter()
            .map(|s| self.cx.names.text(s).to_owned())
            .collect();
        crate::work::scan_work(names.len());
        let best = hd_diag::suggest::best_match(name, names.iter().map(String::as_str), |c| {
            self.method_applies(bare, c)
        })
        .map(str::to_owned);
        (hd_diag::suggest::did_you_mean(best.as_deref()), best)
    }

    /// The type a Rust-style `T::new(x)`, `T::from(x)` or `x.into()`
    /// (with `T` expected) builds, when hd builds it with a call instead
    /// (#2748): a numeric type, which a cast converts to
    /// (`types.cast.syntax`), or a newtype, which its constructor makes
    /// (`types.newtype.construct`). Its name as a call writes it, and
    /// whether it is numeric.
    fn call_form(&mut self, t: Ty, name: &str, want: Option<Ty>) -> Option<(String, bool)> {
        let target = match name {
            "new" | "from" => t,
            "into" => self.literal_want(want)?,
            _ => return None,
        };
        let pool = self.pool();
        let target = self.resolved(self.infer.resolve(pool, target));
        match pool.get(target) {
            TyData::Prim(p) if p.is_integer() || p.is_float() => Some((p.name().to_owned(), true)),
            TyData::Adt(AdtId::Declared(def), _) if self.newtype_base(target).is_some() => {
                Some((self.cx.names.display_name(def).to_owned(), false))
            }
            _ => None,
        }
    }

    /// The fix-it for [`Self::call_form`]'s hint, once `unknown-method`
    /// reported it: `T::new(x)` loses its `::new`, and `x.into()` becomes
    /// `T(x)`. Only a call with the one argument a cast or a constructor
    /// takes (`types.cast.argument`), and no comment in what it replaces.
    fn call_form_fix(
        &mut self,
        t: Ty,
        name: &str,
        (args, n): (&Args<'_>, NodeRef<'_>),
        want: Option<Ty>,
    ) {
        let Some((form, _)) = self.call_form(t, name, want) else {
            return;
        };
        let plain = args.spread.is_none()
            && args.after_spread.is_empty()
            && args.named.is_empty()
            && args.trailing.is_none()
            && self.method_targs.is_empty();
        let (Some(callee), true) = (
            n.children().next(),
            plain && n.kind() == SyntaxKind::CallExpr,
        ) else {
            return;
        };
        let src = &self.cx.src;
        let text = src.text;
        let (span, to) = match (name, args.positional.len()) {
            ("into", 0) => {
                let Some(recv) = callee.children().next() else {
                    return;
                };
                let r = src.span(recv);
                (
                    src.span(n),
                    format!("{form}({})", &text[r.lo as usize..r.hi as usize]),
                )
            }
            ("new" | "from", 1) => {
                let Some(m) = self.member_span(n, name) else {
                    return;
                };
                let lo = m.lo.saturating_sub(2);
                if &text[lo as usize..m.lo as usize] != "::" {
                    return;
                }
                (hd_base::Span { lo, ..m }, String::new())
            }
            _ => return,
        };
        if text[span.lo as usize..span.hi as usize].contains('#') {
            return;
        }
        let title = format!("write `{form}(..)`");
        self.diags
            .add_fix(&title, hd_diag::FixSafety::Suggestion, &[(span, &to)]);
    }

    /// Whether `bare` has a method `candidate` here, tried and rolled back.
    pub(crate) fn method_applies(&mut self, bare: Ty, candidate: &str) -> bool {
        self.applicable_method(bare, candidate).is_some()
    }

    /// The method a call of `candidate` on a receiver of type `bare`
    /// resolves to, as [`Self::method_applies`] tests it: the inherent
    /// method, else the declaration in the trait of the first impl or
    /// bound that offers it; [`DefId::NONE`] when it applies but names
    /// no one method (an ambiguous call). `None` when it does not apply.
    pub(crate) fn applicable_method(&mut self, bare: Ty, candidate: &str) -> Option<DefId> {
        let checkpoint = self.checkpoint();
        let memo = std::mem::take(&mut self.memo);
        let fuel = std::mem::replace(&mut self.fuel, hd_base::Fuel::new(4096));
        let inherent = self
            .find_inherent(bare, candidate)
            .map(|(method, _, _)| method);
        let sym = self.cx.names.syms.intern(candidate);
        let traits = self
            .available_traits(sym)
            .into_iter()
            .map(|(tr, _)| tr)
            .collect();
        // A parameter, an opaque type, a projection or a trait value
        // takes its methods from its bounds or its traits, not from
        // impl rows: the lookup itself answers it.
        let own_traits = matches!(
            self.pool().get(bare),
            TyData::Param(_)
                | TyData::Opaque { .. }
                | TyData::Assoc { .. }
                | TyData::TraitValue { .. }
        );
        let applicable = inherent.or_else(|| {
            if own_traits {
                // Every hit applies; an ambiguous one names no method.
                match self.resolve_method(bare, candidate) {
                    Ok(Some(
                        Hit::Inherent { method, .. }
                        | Hit::Trait { method, .. }
                        | Hit::Choice { method, .. },
                    )) => Some(method),
                    Ok(Some(_)) => Some(DefId::NONE),
                    _ => None,
                }
            } else {
                match self.solve_goal(&Goal::Methods {
                    receiver: bare,
                    name: sym,
                    traits,
                }) {
                    Ok(Answer::Candidates(c)) => c.first().map(|c| {
                        self.cx
                            .impl_table(c.row.module)
                            .map_or(DefId::NONE, |table| {
                                let owner = table.trait_[c.row.row as usize];
                                self.cx.names.member(owner, PathKind::Member, candidate)
                            })
                    }),
                    _ => None,
                }
            }
        });
        self.rollback(checkpoint);
        self.memo = memo;
        self.fuel = fuel;
        applicable
    }

    /// The span of the member name `name` that the access, call or path
    /// `n` writes: its callee's last token of that text.
    pub(crate) fn member_span(&self, n: NodeRef<'_>, name: &str) -> Option<hd_base::Span> {
        let callee = match n.kind() {
            SyntaxKind::CallExpr => n.children().next()?,
            _ => n,
        };
        let src = &self.cx.src;
        let t = src.tokens(callee).filter(|&t| src.text(t) == name).last()?;
        Some(src.token_span(t))
    }

    /// The field of `t` visible here that a misspelt `name` most likely
    /// meant: a struct's own field or an enum's shared one.
    pub(crate) fn field_typo(&self, t: Ty, name: &str) -> Option<String> {
        let (def, _) = self.pool().adt(self.resolved(t))?;
        let fields = match &self.cx.lookup.item(def)?.data {
            ItemData::Struct(fields, _) => fields,
            ItemData::Enum { shared, .. } => shared,
            _ => return None,
        };
        let visible = fields
            .iter()
            .filter(|f| self.member_visible(def, f.public || f.embedded))
            .map(|f| self.cx.names.text(f.name));
        hd_diag::suggest::best_match(name, visible, |_| true).map(str::to_owned)
    }

    /// `unknown-field` at `n`, which writes the member `name` of `t`, with
    /// the field it misspells and the fix-it that writes it. A `name` that
    /// is a method of `t` is said to be one instead
    /// (`expr.member.field-read.method`).
    pub(crate) fn unknown_field(&mut self, t: Ty, name: &str, n: NodeRef<'_>) {
        let method = self.method_named(t, name);
        self.unknown_member(t, name, n, method);
    }

    /// [`Self::unknown_field`], with what [`Self::method_named`] found.
    fn unknown_member(&mut self, t: Ty, name: &str, n: NodeRef<'_>, method: Option<bool>) {
        if method.is_some() {
            self.err(Code::UnknownField, n, &self.method_not_field(t, name));
            return;
        }
        let best = self.field_typo(t, name);
        let did = hd_diag::suggest::did_you_mean(best.as_deref());
        self.err(
            Code::UnknownField,
            n,
            &format!("no field `{name}` on {}{did}", self.show(t)),
        );
        if let Some(span) = self.member_span(n, name) {
            self.diags.add_typo_fix(span, best.as_deref());
        }
    }

    /// `unknown-field` for the read `n` of the member `name` of `t`, which
    /// writes no call. A method's name is said to be one, as rustc's E0615
    /// does, and a method that needs no argument takes the exact fix-it
    /// that calls it (`expr.member.field-read.method`).
    pub(crate) fn unknown_field_read(&mut self, t: Ty, name: &str, n: NodeRef<'_>) {
        let method = self.method_named(t, name);
        self.unknown_member(t, name, n, method);
        // The call follows the whole access, type arguments included:
        // `s.helper::[3]` becomes `s.helper::[3]()`.
        let src = &self.cx.src;
        let tree = &src.parse.tree;
        let access = tree
            .parent(n.index())
            .map(|p| tree.node(p))
            .filter(|p| p.kind() == SyntaxKind::TypeArgsExpr)
            .unwrap_or(n);
        if method == Some(true)
            && let Some(last) = src.tokens(access).last()
        {
            let span = src.token_span(last);
            let at = hd_base::Span {
                lo: span.hi,
                ..span
            };
            self.diags.add_fix(
                &format!("call `{name}()`"),
                hd_diag::FixSafety::Exact,
                &[(at, "()")],
            );
        }
    }

    /// The message of a field access that names the method `name` of `t`.
    fn method_not_field(&self, t: Ty, name: &str) -> String {
        format!(
            "no field `{name}` on {}; `{name}` is a method: call it as `{name}(…)`",
            self.show(t)
        )
    }

    /// Whether `t`, through its references, has a method `name` here, tried
    /// and rolled back: `Some` with whether a call of it needs no argument,
    /// or `None` when `t` has none, or `name` takes no receiver.
    fn method_named(&mut self, t: Ty, name: &str) -> Option<bool> {
        let mut bare = self.resolved(self.infer.resolve(self.pool(), t));
        while let Some((inner, _)) = self.ref_of(bare) {
            bare = self.resolved(self.infer.resolve(self.pool(), inner));
        }
        if matches!(bare, Ty::NEVER | Ty::POISON)
            || matches!(self.pool().get(bare), TyData::Infer(_))
        {
            return None;
        }
        let checkpoint = self.checkpoint();
        let memo = std::mem::take(&mut self.memo);
        let fuel = std::mem::replace(&mut self.fuel, hd_base::Fuel::new(4096));
        let method = match self.resolve_method(bare, name) {
            Ok(Some(
                Hit::Inherent { method, .. }
                | Hit::Trait { method, .. }
                | Hit::Choice { method, .. }
                | Hit::Pending { method, .. },
            )) => Some(method),
            _ => None,
        };
        self.rollback(checkpoint);
        self.memo = memo;
        self.fuel = fuel;
        let sig = self.declared_sig(method?)?;
        if !sig.receiver {
            return None;
        }
        let (_, rest) = sig.params.split_first()?;
        // A defaulted parameter, and a rest parameter, take no argument.
        let optional = sig.defaults.iter().skip(1).filter(|&&d| d).count();
        let required = rest
            .len()
            .saturating_sub(optional + usize::from(sig.variadic));
        Some(required == 0)
    }

    /// The variant names of `t`, when it is an enum.
    pub(crate) fn variant_names(&self, t: Ty) -> Vec<&str> {
        let pool = self.pool();
        match pool.get(self.strip(t)) {
            TyData::Adt(AdtId::Declared(def), _) if def.get().is_some() => {
                match self.cx.lookup.item(def).map(|i| &i.data) {
                    Some(ItemData::Enum { variants, .. }) => variants
                        .iter()
                        .map(|v| self.cx.names.text(v.name))
                        .collect(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// The method names a receiver of type `t` may have, for the "did you
    /// mean" hint: its inherent ones ([`MethodIndex::inherent_names_for`]),
    /// those of the traits with a row for its head key and of the
    /// compiler-supplied traits, or, for a parameter, an opaque type or a
    /// projection, those of its bounds, and for a trait value, those of
    /// its trait and supertraits: the only traits their lookup reads. A hint names only a method the receiver has, so a
    /// failing call costs the receiver's methods, not every method name of
    /// the program (#1933). Ruled out: another head that reads rows of
    /// every key, as in [`Self::unavailable_traits_of`].
    pub(crate) fn receiver_method_names(&mut self, t: Ty) -> Vec<Symbol> {
        let pool = self.pool();
        let mut names = Vec::new();
        self.method_index()
            .inherent_names_for(&pool.get(t), &mut names);
        let mut traits: Vec<DefId> = Vec::new();
        if matches!(
            pool.get(t),
            TyData::Param(_) | TyData::Opaque { .. } | TyData::Assoc { .. }
        ) {
            self.add_projection_clauses(t);
            let entry = self.bound_methods_of(t);
            names.extend(entry.by_name.keys().copied());
        } else if let TyData::TraitValue { def, args, .. } = pool.get(t) {
            // A trait value's methods are its trait's and supertraits'.
            crate::body::walk_supertraits(
                self.cx.lookup,
                pool,
                (def, args),
                crate::body::Fill::Args(Some(t)),
                |d, _, _| {
                    traits.push(d);
                    None::<()>
                },
            );
        } else if let Some((_, codes, tables)) = self.cx.head_tables(pool, t) {
            let impls = hd_types::solver::Impls::Owned(self.cx.impls);
            for &at in tables.iter() {
                impls.traits_at(at, codes, &mut traits);
            }
        }
        traits.extend(
            self.cx
                .names
                .known
                .sealed()
                .rowless()
                .filter(|d| *d != DefId::NONE),
        );
        let index = self.method_index();
        for tr in traits {
            names.extend(index.names_of(tr));
        }
        names
    }

    /// The traits with a method `name` that `t` implements and whose
    /// names are not bound here, for the `use` suggestion
    /// (`names.method-lookup.hint.use`).
    ///
    /// Asks only the traits with a row for the receiver's head key
    /// ([`Self::traits_of_head`]), as the method lookup itself does, so a
    /// failing call costs the traits its receiver may implement, not every
    /// trait declaring the name (#1933). A receiver whose head reads rows
    /// of every key gets no hint. A parameter, an opaque type or a
    /// projection finds its methods through its bounds alone, so a `use`
    /// adds none (a bare-parameter impl target is
    /// `bare-parameter-impl-target`). Ruled out: any other such head
    /// reaching here; a reference receiver is its referent's, a list of
    /// unknown elements is `List`'s, and an unknown or poisoned type
    /// reports no `unknown-method`.
    fn unavailable_traits_of(&mut self, t: Ty, name: &str) -> Vec<DefId> {
        let sym = self.cx.names.syms.intern(name);
        let bare = self.resolved(t);
        let Some(traits) = self.traits_of_head(bare, sym) else {
            return Vec::new();
        };
        crate::work::scan_work(traits.len());
        let asked: Vec<DefId> = traits
            .into_iter()
            .map(|(tr, _)| tr)
            .filter(|&tr| !self.trait_available(tr))
            .collect();
        if asked.is_empty() {
            return asked;
        }
        let snap = self.infer.snapshot();
        let goal = Goal::Methods {
            receiver: bare,
            name: sym,
            traits: asked,
        };
        let mut found: Vec<DefId> = Vec::new();
        if let Ok(Answer::Candidates(cands)) = self.solve_goal(&goal) {
            for c in cands {
                if let Some(table) = self.cx.impl_table(c.row.module) {
                    let tr = table.trait_[c.row.row as usize];
                    if !found.contains(&tr) {
                        found.push(tr);
                    }
                }
            }
        }
        self.infer.rollback(snap);
        found
    }

    /// The first bound of `impl_def`'s generics, at `vars`, that fails:
    /// the type it constrains and the bound.
    fn unmet_impl_bound(
        &mut self,
        impl_def: DefId,
        vars: &[Ty],
    ) -> Option<(Ty, Ty, Box<hd_types::solver::FailInfo>)> {
        let pool = self.pool();
        let item = self.cx.lookup.item(impl_def)?;
        for (i, g) in item.generics.iter().enumerate() {
            for b in &g.bounds {
                let b = pool.subst_owner(*b, impl_def, vars);
                if let TyData::TraitValue { def: tr, args, .. } = pool.get(b) {
                    let ty = self.infer.resolve(pool, vars[i]);
                    let tref = TraitRef {
                        trait_: tr,
                        self_ty: ty,
                        args,
                    };
                    if let Ok(hd_types::solver::Answer::Fails(info)) = self.solve(tref) {
                        return Some((ty, b, info));
                    }
                }
            }
        }
        None
    }

    /// Existing failed-inherent wording, shared by immediate and settled uses.
    pub(crate) fn failed_method_message(
        &mut self,
        name: &str,
        receiver: Ty,
        subject: Ty,
        bound: Ty,
    ) -> String {
        let mut message = format!(
            "the method `{name}` of {} needs {} to satisfy {}",
            self.show(receiver),
            self.show(subject),
            self.show(bound)
        );
        if let TyData::TraitValue { def, .. } = self.pool().get(bound) {
            message.push_str(&self.marker_part(def, subject));
        }
        message
    }

    fn report_failed_inherent(
        &mut self,
        failed: &FailedInherent,
        n: NodeRef<'_>,
        cause: Option<crate::report_origins::Cause>,
        operand: Ref,
    ) {
        self.receiver_cause_used |= cause.is_some()
            && cause == self.active_receiver_cause()
            && n.index() == self.receiver_call_site;
        let key = self.failed_bound_key(failed.receiver, &failed.failure, cause);
        if !key.is_some_and(|key| self.reported_bounds.contains(&key)) {
            if self.defer_failed_bound(
                &failed.failure,
                n,
                crate::body::BoundReport {
                    root: failed.receiver,
                    kind: crate::body::BoundReportKind::ImplPrerequisite,
                    cause,
                },
                Some((failed.method, failed.requirement.0, failed.requirement.1)),
                operand,
            ) {
                return;
            }
            self.err(Code::UnsatisfiedTraitBound, n, &failed.message);
        }
    }

    /// The one inherent method `name` whose impl matches `t` but whose
    /// bound fails, described for `unsatisfied-trait-bound`; `None` when
    /// there is no such method or several.
    pub(crate) fn unmet_inherent_bound(&mut self, t: Ty, name: &str) -> Option<FailedInherent> {
        let pool = self.pool();
        let sym = self.cx.names.syms.intern(name);
        let head = pool.get(self.infer.shallow(pool, t));
        let cands = self.method_index().inherent_for(sym, &head)?;
        let mut found = None;
        for (impl_def, method) in cands {
            if self.unseen().hides(impl_def) || !self.method_visible(method) {
                continue;
            }
            let item = self.cx.lookup.item(impl_def)?;
            let ItemData::Impl { self_ty, .. } = &item.data else {
                continue;
            };
            let self_ty = *self_ty;
            let n = item.generics.len();
            let vars: Vec<Ty> = (0..n)
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect();
            let head = pool.subst_owner(self_ty, impl_def, &vars);
            let snap = self.infer.snapshot();
            if self.infer.unify(pool, head, t).is_ok()
                && let Some((ty, bound, info)) = self.unmet_impl_bound(impl_def, &vars)
            {
                if found.is_some() {
                    self.infer.rollback(snap);
                    return None;
                }
                let msg = self.failed_method_message(name, t, ty, bound);
                // Retain the head arguments without another type walk.
                // Their variables stay live across this snapshot; replay
                // reconstructs the bindings only for the unique failed hit.
                let impl_args = vars
                    .iter()
                    .map(|&arg| self.infer.shallow_or_closed(pool, arg))
                    .collect();
                // The message already resolved this receiver. Keep that
                // closed subject across rollback for the literal's key,
                // without another type walk or candidate/proof search.
                let receiver = self.infer.shallow_or_closed(pool, t);
                found = Some(FailedInherent {
                    message: msg,
                    failure: info,
                    receiver,
                    requirement: (
                        self.infer.shallow_or_closed(pool, ty),
                        self.infer.shallow_or_closed(pool, bound),
                    ),
                    method,
                    impl_def,
                    head: self_ty,
                    impl_args,
                });
            }
            self.infer.rollback(snap);
        }
        found
    }

    /// The note naming the field of `ty` that lacks the thread marker
    /// `trait_` (`module.marker.unsatisfied.part`), or nothing.
    pub(crate) fn marker_part(&mut self, trait_: DefId, ty: Ty) -> String {
        let cx = self.cx;
        let ty = self.resolved(self.infer.resolve(self.pool(), ty));
        for (name, field) in
            crate::marker_part::fields(&cx.names, cx.lookup, self.pool(), trait_, ty)
        {
            let tref = TraitRef {
                trait_,
                self_ty: field,
                args: hd_types::TyList::EMPTY,
            };
            if matches!(self.solve(tref), Ok(Answer::Fails(_))) {
                let shown = self.show(field);
                return crate::marker_part::note(&cx.names, trait_, &name, &shown);
            }
        }
        String::new()
    }

    fn inherent_where(
        &mut self,
        t: Ty,
        name: &str,
        visible_only: bool,
    ) -> Option<(DefId, DefId, Vec<Ty>)> {
        let pool = self.pool();
        let sym = self.cx.names.syms.intern(name);
        let head = pool.get(self.infer.shallow(pool, t));
        let cands = self.method_index().inherent_for(sym, &head)?;
        for (impl_def, method) in cands {
            // A local impl's methods are found only in its extent
            // (`trait.impl.local.lookup`).
            if self.unseen().hides(impl_def) || (visible_only && !self.method_visible(method)) {
                continue;
            }
            let Some(item) = self.cx.lookup.item(impl_def) else {
                continue;
            };
            let ItemData::Impl { self_ty, .. } = &item.data else {
                continue;
            };
            let n = item.generics.len();
            let vars: Vec<Ty> = (0..n)
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect();
            let head = pool.subst_owner(*self_ty, impl_def, &vars);
            let snap = self.infer.snapshot();
            if self.infer.unify(pool, head, t).is_ok() {
                // The impl's bounds must hold (`impl[T < Eq] List[T]`).
                if self.unmet_impl_bound(impl_def, &vars).is_none() {
                    return Some((method, impl_def, vars));
                }
            }
            self.infer.rollback(snap);
        }
        None
    }

    /// A method call on an open literal class settles it at the call, to
    /// its default type, before any lookup: no inherent method chooses
    /// its width (`types.literal.local.method`). That type; `None` for a
    /// receiver `t` that is no open literal class.
    pub(crate) fn settle_literal_receiver(&mut self, t: Ty) -> Option<Ty> {
        let pool = self.pool();
        if !matches!(pool.get(t), TyData::Infer(_)) {
            return None;
        }
        let k @ (VarKind::IntLit | VarKind::SignedIntLit | VarKind::FloatLit) =
            self.infer.kind_of(pool, t)?
        else {
            return None;
        };
        let d = match k {
            VarKind::SignedIntLit => Ty::I32,
            VarKind::IntLit => Ty::prim(Prim::Usize),
            _ => Ty::prim(Prim::F64),
        };
        self.note_fallback(t, k);
        let _ = self.infer.unify(pool, t, d);
        Some(d)
    }

    pub(crate) fn resolve_method(&mut self, rt: Ty, name: &str) -> StageResult<Option<Hit>> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, rt);
        self.add_opaque_bounds(t);
        if matches!(pool.get(t), TyData::Infer(_)) && self.learn_waiting(t)? {
            return self.resolve_method(rt, name);
        }
        // `trait.resolve.lookup.unknown-receiver`: an inherent method name
        // does not choose an unknown receiver's type.
        if let TyData::Infer(v) = pool.get(t)
            && self.infer.kind_of(pool, t) == Some(VarKind::General)
        {
            return Ok(Some(Hit::UnknownReceiver(vec![v])));
        }
        if let Some(d) = self.settle_literal_receiver(t) {
            return self.resolve_method(d, name);
        }
        if let Some((method, impl_def, impl_args)) = self.find_inherent(t, name) {
            return Ok(Some(Hit::Inherent {
                method,
                impl_def,
                impl_args,
            }));
        }
        let sym = self.cx.names.syms.intern(name);
        // A parameter: its bounds, supertraits included. A rigid
        // projection such as `I::IntoIter` has the bounds its trait
        // declares on the associated type (`trait.assoc.bound-use`).
        if matches!(
            pool.get(t),
            TyData::Param(_) | TyData::Opaque { .. } | TyData::Assoc { .. }
        ) {
            self.add_projection_clauses(t);
            let Some(i) = self.bound_clause(t, sym) else {
                // A Copy parameter satisfies Clone without a separate
                // written clause. Preserve the proof as a copy, even
                // when a concrete instantiation writes its own method.
                let clone = self.cx.names.known.clone;
                if let Some(method) = self.method_index().method_of(clone, sym)
                    && let Some(ev) = self.supplied_holds(TraitRef {
                        trait_: clone,
                        self_ty: t,
                        args: TyList::EMPTY,
                    })?
                {
                    return Ok(Some(Hit::Trait {
                        trait_: clone,
                        method,
                        args: Vec::new(),
                        choice: self.choice_of(Some(&ev)),
                    }));
                }
                return self.blanket_method(t, sym);
            };
            let tr = self.env.clause_trait()[i];
            return Ok(self.method_index().method_of(tr, sym).map(|m| Hit::Trait {
                trait_: tr,
                method: m,
                args: pool.list_items(self.env.clause_args()[i]).to_vec(),
                choice: (ChoiceKind::Bound, u32::try_from(i).unwrap_or(0)),
            }));
        }
        // A trait value: its trait and supertraits, a supertrait at the
        // arguments the value's trait gives it (trait.dyn.value-methods).
        // One walk of the value's traits, each asked whether it declares
        // `sym`; the first in the method index's order wins.
        if let TyData::TraitValue { def, args, .. } = pool.get(t) {
            let index = self.method_index();
            let mut best: Option<((usize, u128), DefId, DefId, TyList)> = None;
            crate::body::walk_supertraits(
                self.cx.lookup,
                pool,
                (def, args),
                crate::body::Fill::Args(Some(t)),
                |d, a, _| {
                    crate::work::trait_lookup(1);
                    if let (Some(m), Some(rank)) = (index.method_of(d, sym), index.rank(d))
                        && best.as_ref().is_none_or(|b| rank < b.0)
                    {
                        best = Some((rank, d, m, a));
                    }
                    None::<()>
                },
            );
            return Ok(best.map(|(_, tr, m, a)| Hit::Trait {
                trait_: tr,
                method: m,
                args: pool.list_items(a).to_vec(),
                choice: (ChoiceKind::TraitValue, tr.raw()),
            }));
        }
        let traits = self
            .traits_with_rows(t, sym)
            .unwrap_or_else(|| self.available_traits(sym));
        // The traits `trait_part` asks, one goal each.
        crate::work::scan_work(traits.len());
        self.trait_part(t, &traits)
    }

    /// A parameter's method `sym` from a sealed blanket, when no bound of
    /// the parameter declares it: the parameter implements the blanket's
    /// trait when it meets the blanket's bound
    /// (`trait.target.sealed-blanket`), so each available trait with a
    /// blanket row declaring `sym` is asked whether the parameter
    /// implements it; two that hold are ambiguous.
    /// Cost: one probe of the tables with blanket rows, and one goal per
    /// trait found; a module with no blanket finds none.
    fn blanket_method(&mut self, t: Ty, sym: Symbol) -> StageResult<Option<Hit>> {
        if !matches!(self.pool().get(t), TyData::Param(_)) {
            return Ok(None);
        }
        let codes = [Some(hd_types::solver::HeadKey::Param.code()), None, None];
        let impls = hd_types::solver::Impls::Owned(self.cx.impls);
        let names = |tr: DefId, f: &mut dyn FnMut(Symbol)| self.cx.trait_names(tr, f);
        let mut found = Vec::new();
        for at in impls.tables_at(codes) {
            impls.traits_named(at, codes, sym, &names, &mut found);
        }
        if found.is_empty() {
            return Ok(None);
        }
        let mut traits = self.declaring_among(found, sym);
        traits.retain(|&(tr, _)| self.trait_available(tr));
        let pool = self.pool();
        let mut hits = Vec::new();
        for (tr, method) in traits {
            let n_args = self.cx.lookup.item(tr).map_or(0, |i| i.generics.len());
            let args: Vec<Ty> = (0..n_args)
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect();
            let tref = TraitRef {
                trait_: tr,
                self_ty: t,
                args: pool.list(&args),
            };
            if let Answer::Holds {
                evidence, learned, ..
            } = self.solve(tref)?
            {
                let _ = self.infer.unify_batch(pool, &learned);
                let choice = self.choice_of(Some(&evidence));
                hits.push(Hit::Trait {
                    trait_: tr,
                    method,
                    args,
                    choice,
                });
            }
        }
        Ok(match hits.len() {
            0 => None,
            1 => hits.pop(),
            _ => Some(Hit::Ambiguous(
                hits.iter()
                    .filter_map(|h| match h {
                        Hit::Trait { trait_, .. } => Some(*trait_),
                        _ => None,
                    })
                    .collect(),
            )),
        })
    }

    /// The available traits declaring `sym` that a receiver of type `t`
    /// may implement, in the method index's order: those with an impl row
    /// for `t`'s head key in a table the solver reads
    /// (`Impls::traits_named`), and the compiler-supplied ones. Each
    /// other available trait has no candidate and is no supplied
    /// implementation, so `trait_part` would find nothing for it. `None`
    /// when `t`'s head key reads rows of every key; the caller then asks
    /// every available trait.
    ///
    /// Cost: one probe of the module's tables with rows for the head
    /// ([`crate::body::BodyCx::head_tables`]), then one probe of each one's name index
    /// per key code, made once per table (a unit's once per run), then
    /// one probe of the method index and the scope per trait found. Asking
    /// every available trait declaring `sym` solved a goal per trait
    /// (#1925), and probing each trait of the head for `sym` cost every
    /// trait the head implements per call, or per module (#2029).
    fn traits_with_rows(&self, t: Ty, sym: Symbol) -> Option<Vec<(DefId, DefId)>> {
        let mut traits = self.traits_of_head(t, sym)?;
        traits.retain(|&(tr, _)| self.trait_available(tr));
        Some(traits)
    }

    /// The traits declaring `sym` with a row for `t`'s head key in a table
    /// the solver reads, and the compiler-supplied ones, in the method
    /// index's order, available here or not ([`Self::traits_with_rows`]).
    fn traits_of_head(&self, t: Ty, sym: Symbol) -> Option<Vec<(DefId, DefId)>> {
        let (_, codes, tables) = self.cx.head_tables(self.pool(), t)?;
        let impls = hd_types::solver::Impls::Owned(self.cx.impls);
        let names = |tr: DefId, f: &mut dyn FnMut(Symbol)| self.cx.trait_names(tr, f);
        let mut found = Vec::new();
        for &at in tables.iter() {
            impls.traits_named(at, codes, sym, &names, &mut found);
        }
        found.extend(
            self.cx
                .names
                .known
                .sealed()
                .rowless()
                .filter(|d| *d != DefId::NONE),
        );
        crate::work::scan_work(tables.len() + found.len());
        Some(self.declaring_among(found, sym))
    }

    /// Whether a goal `t: trait_` may take a row: false only when `t`'s
    /// head reads rows of one key, and no table of the view nor the
    /// compiler-supplied rows offer `trait_` one. A trait value answers
    /// its own trait without a row, so it is asked. Cost: one probe per
    /// table with rows for the head ([`crate::body::BodyCx::head_tables`]).
    pub(crate) fn may_have_rows(&self, trait_: DefId, t: Ty) -> bool {
        let pool = self.pool();
        if matches!(pool.get(t), TyData::TraitValue { .. }) {
            return true;
        }
        let Some((key, _, tables)) = self.cx.head_tables(pool, t) else {
            return true;
        };
        let impls = hd_types::solver::Impls::Owned(self.cx.impls);
        tables.iter().any(|&at| impls.has_rows(at, trait_, key))
            || self.cx.names.known.sealed().answers_without_rows(trait_)
    }

    /// `trait.bound.depth.limit`: the lookup of `name` needs a proof deeper
    /// than 64 bounds, whether or not a deeper proof would succeed.
    pub(crate) fn method_too_deep(&mut self, name: &str, traits: &[DefId], n: NodeRef<'_>) {
        let what = match traits {
            [one] => self.cx.names.display_name(*one).to_owned(),
            _ => format!("a trait with `{name}`"),
        };
        // The receiver's type is as deep as the proof, so the message names
        // the method, not the type.
        let msg = format!(
            "`{name}` needs a proof that its receiver implements {what}, and that proof needs more than 64 nested bounds"
        );
        self.depth_err(self.cx.src.span(n), &msg);
    }

    /// The trait methods named `sym` of a concrete type: the
    /// compiler-answered traits, then the trait part of `Methods`
    /// (`crates/hd_check/DESIGN.md` (trait solver) §6.5), each other trait with the method by the
    /// impl candidates the type has. Two traits are ambiguous.
    fn trait_part(&mut self, t: Ty, traits: &[(DefId, DefId)]) -> StageResult<Option<Hit>> {
        let pool = self.pool();
        let mut builtin = Vec::new();
        let mut supplied_choice = (ChoiceKind::Builtin, 0);
        let mut asked = Vec::new();
        for &(tr, m) in traits {
            let n_args = self.cx.lookup.item(tr).map_or(0, |i| i.generics.len());
            let fresh: Vec<Ty> = (0..n_args)
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect();
            let tref = TraitRef {
                trait_: tr,
                self_ty: t,
                args: pool.list(&fresh),
            };
            if let Some(ev) = self.supplied_holds(tref)? {
                // Only a single hit survives ambiguity checking below.
                // Clone has both ordinary and compiler-supplied proofs.
                if tr == self.cx.names.known.clone {
                    supplied_choice = self.choice_of(Some(&ev));
                }
                builtin.push((tr, m, fresh));
            } else {
                asked.push(tr);
            }
        }
        // The trait part of `Methods` (§6.5 step 3), one trait at a time
        // in the given order: each trait's candidates are its group.
        let mut groups: Vec<(DefId, std::sync::Arc<hd_types::solver::Instantiations>)> = Vec::new();
        for &tr in &asked {
            match self.instantiations(t, tr)? {
                Ok(found) if found.cands.is_empty() => {}
                Ok(found) => groups.push((tr, found)),
                Err(Answer::Fails(_)) => {}
                Err(Answer::Stalled { on, .. }) => {
                    return self.waiting_trait(t, &builtin, traits, on);
                }
                Err(Answer::Overflow) => return Ok(Some(Hit::TooDeep(asked))),
                // ruled out: an `Instantiations` goal answers candidates,
                // fails, stalls or overflows; solve_goal handles fuel.
                // Direct Holds is poison recovery.
                Err(_) => return Ok(None),
            }
        }
        if builtin.len() + groups.len() > 1 {
            let mut found: Vec<DefId> = builtin.iter().map(|b| b.0).collect();
            found.extend(groups.iter().map(|g| g.0));
            return Ok(Some(Hit::Ambiguous(found)));
        }
        if let Some((tr, m, args)) = builtin.pop() {
            return Ok(Some(Hit::Trait {
                trait_: tr,
                method: m,
                args,
                choice: supplied_choice,
            }));
        }
        Ok(groups.pop().and_then(|(tr, cands)| {
            let &(_, method) = traits.iter().find(|(x, _)| *x == tr)?;
            Some(Hit::Choice {
                trait_: tr,
                method,
                cands,
            })
        }))
    }

    /// The first clause on `t`, in the environment's order, whose trait
    /// declares the method `sym`: one probe of the
    /// body's index of `t`'s clauses by method name. The index covers the
    /// clauses up to the count it last saw, and takes the ones pushed
    /// since on the next ask; a truncation that dropped clauses
    /// ([`ParamEnv::epoch`]) rebuilds it. Each clause is indexed once per
    /// epoch, at one step per method of its trait, where every call walked
    /// the clauses in order.
    fn bound_clause(&mut self, t: Ty, sym: Symbol) -> Option<usize> {
        let entry = self.bound_methods_of(t);
        crate::work::trait_lookup(1);
        entry.by_name.get(&sym).map(|&i| i as usize)
    }

    /// The traits of every clause on `t` whose trait declares the method
    /// `sym`, in the environment's order, from the same index as
    /// [`Ck::bound_clause`]: one probe and one step per declaring clause.
    fn bound_traits(&mut self, t: Ty, sym: Symbol) -> Vec<DefId> {
        let entry = self.bound_methods_of(t);
        crate::work::trait_lookup(1);
        let first = entry.by_name.get(&sym).copied();
        let more = entry.more.get(&sym).map_or(&[][..], Vec::as_slice);
        let clauses: Vec<u32> = first.into_iter().chain(more.iter().copied()).collect();
        let traits = self.env.clause_trait();
        clauses.iter().map(|&i| traits[i as usize]).collect()
    }

    /// The body's index of `t`'s clauses by method name, brought up to
    /// date: it covers the clauses up to the count it last saw and takes
    /// the ones pushed since; a truncation that dropped clauses
    /// ([`ParamEnv::epoch`]) rebuilds it. Each clause is indexed once per
    /// epoch, at one step per method of its trait.
    fn bound_methods_of(&mut self, t: Ty) -> &BoundMethods {
        let epoch = self.env.epoch();
        let list = self.env.clauses_of(t);
        let index = &self.cx.methods;
        let entry = self.bound_methods.entry(t).or_default();
        if entry.epoch != epoch || entry.scanned > list.len() {
            *entry = BoundMethods {
                epoch,
                ..BoundMethods::default()
            };
        }
        for &i in &list[entry.scanned..] {
            let tr = self.env.clause_trait()[i as usize];
            for &name in index.names_of(tr) {
                crate::work::trait_lookup(1);
                match entry.by_name.entry(name) {
                    hd_base::hash::hash_map::Entry::Vacant(e) => {
                        e.insert(i);
                    }
                    hd_base::hash::hash_map::Entry::Occupied(_) => {
                        entry.more.entry(name).or_default().push(i);
                    }
                }
            }
        }
        entry.scanned = list.len();
        entry
    }

    /// The candidates of `trait_` for the receiver `t`, indexed by their
    /// trait arguments' heads ([`hd_types::solver::Instantiations`]), or
    /// the goal's other answer. A receiver with no inference variable,
    /// parameter or body-local part, in a body that sees no local impl,
    /// has the same answer in every body of the context, whose one impl
    /// view numbers the candidates' rows: it is solved and indexed once
    /// per context (`BodyCx::instantiations`; a forked context makes its
    /// own), so a call costs one probe, not one candidate per impl.
    pub(crate) fn instantiations(
        &mut self,
        t: Ty,
        trait_: DefId,
    ) -> StageResult<Result<std::sync::Arc<hd_types::solver::Instantiations>, Answer>> {
        let pool = self.pool();
        let closed = !self.cx.locals.has_impls()
            && !t.is_local()
            && !pool.has_infer(t)
            && !pool.has_param(t)
            && !pool.has_canon(t);
        if closed && let Some(found) = self.cx.instantiations.borrow().get(&(t, trait_)) {
            crate::work::scan_work(1);
            return Ok(Ok(std::sync::Arc::clone(found)));
        }
        let goal = Goal::Instantiations { self_ty: t, trait_ };
        let cands = match self.solve_goal(&goal)? {
            Answer::Candidates(c) => c,
            other => return Ok(Err(other)),
        };
        crate::work::scan_work(cands.len());
        let found = std::sync::Arc::new(hd_types::solver::Instantiations::new(pool, cands, |a| {
            self.rigid_head(a).map(crate::trial::RigidHead::code)
        }));
        if closed {
            (self.cx.instantiations.borrow_mut())
                .insert((t, trait_), std::sync::Arc::clone(&found));
        }
        Ok(Ok(found))
    }

    /// The method of a receiver whose impl waits for inference: the one
    /// trait among `traits` the receiver may still implement. Its impl is
    /// chosen once the receiver is known, by a pending call goal.
    fn waiting_trait(
        &mut self,
        t: Ty,
        builtin: &[(DefId, DefId, Vec<Ty>)],
        traits: &[(DefId, DefId)],
        on: Vec<InferVar>,
    ) -> StageResult<Option<Hit>> {
        let mut open: Vec<DefId> = builtin.iter().map(|b| b.0).collect();
        for &(tr, _) in traits {
            if open.contains(&tr) {
                continue;
            }
            let goal = Goal::Instantiations {
                self_ty: t,
                trait_: tr,
            };
            match self.solve_goal(&goal)? {
                Answer::Fails(_) => {}
                Answer::Candidates(c) if c.is_empty() => {}
                _ => open.push(tr),
            }
        }
        match open.as_slice() {
            // ruled out: Methods stalls only when an Instantiations goal stalls.
            [] => Ok(None),
            [tr] => Ok(traits
                .iter()
                .find(|(x, _)| x == tr)
                .map(|&(trait_, method)| Hit::Pending { trait_, method })),
            _ => Ok(Some(Hit::UnknownReceiver(on))),
        }
    }

    /// The receiver and its trait-selecting arguments must be known at lookup
    /// (`trait.resolve.lookup.unknown-receiver`, `.unknown-argument`).
    /// Poison blocking variables so the generic call adds no duplicate error.
    pub(crate) fn unknown_method_receiver(
        &mut self,
        on: &[InferVar],
        name: &str,
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        self.err(
            Code::CannotInferType,
            n,
            &format!("the receiver's type is not known enough here: annotate its binding before selecting `{name}`"),
        );
        let pool = self.pool();
        for &v in on {
            let v = pool.intern_ty(&TyData::Infer(v));
            self.infer
                .rebind(pool, self.infer.shallow(pool, v), Ty::POISON);
        }
        self.poison_value(n)
    }

    /// `recv.name(args)`.
    pub(crate) fn method_on(
        &mut self,
        recv: Ref,
        rt: Ty,
        name: &str,
        args: &Args<'_>,
        (n, bang): (NodeRef<'_>, bool),
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        self.method_on_picked(
            recv,
            rt,
            name,
            args,
            (n, bang),
            want,
            ReceiverPick::Unlooked,
        )
    }

    fn method_on_picked(
        &mut self,
        recv: Ref,
        rt: Ty,
        name: &str,
        args: &Args<'_>,
        (n, bang): (NodeRef<'_>, bool),
        want: Option<Ty>,
        pick: ReceiverPick,
    ) -> StageResult<(Ref, Ty)> {
        let cause = self.report_origins.value(recv);
        let outer = std::mem::replace(&mut self.receiver_cause, cause);
        let outer_value = self.receiver_cause_value.replace(recv);
        let outer_site = std::mem::replace(&mut self.receiver_call_site, n.index());
        let outer_used = std::mem::replace(&mut self.receiver_cause_used, false);
        let out = self.method_on_picked_inner(recv, rt, name, args, (n, bang), want, pick);
        let failed = self.receiver_cause_used;
        let inherited = self.active_receiver_cause();
        self.receiver_cause = outer;
        self.receiver_cause_value = outer_value;
        self.receiver_call_site = outer_site;
        self.receiver_cause_used = outer_used;
        // A definite failed prerequisite establishes causality. A merely
        // waiting or valid arbitrary method does not establish that its
        // result shares the receiver's construction error.
        if failed && let Ok((value, _)) = &out {
            self.report_origins
                .set_value(*value, inherited, self.open_trials != 0);
        }
        out
    }

    fn method_on_picked_inner(
        &mut self,
        recv: Ref,
        rt: Ty,
        name: &str,
        args: &Args<'_>,
        (n, bang): (NodeRef<'_>, bool),
        want: Option<Ty>,
        pick: ReceiverPick,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let dyn_recv = self.dyn_recv.take();
        let rt = self.norm_ty(rt);
        // A receiver that diverges or that an earlier error poisoned adds
        // nothing: the call keeps its type.
        let resolved_receiver = self.resolved(rt);
        if matches!(resolved_receiver, Ty::NEVER | Ty::POISON) {
            if let ReceiverPick::Failed(witness) = &pick {
                self.report_failed_inherent(
                    witness,
                    n,
                    self.active_receiver_cause(),
                    self.receiver_cause_value.unwrap_or(recv),
                );
            }
            for e in &args.positional {
                self.expr(*e, None)?;
            }
            return Ok((Ref(NONE), resolved_receiver));
        }
        // A receiver whose address the call took (`fn.method.auto-address`).
        let addressed = self.addressed(recv, rt);
        // Absence is valid only for the target actually probed. Reading
        // through another reference level requires that new target's lookup.
        let looked_up_missing = match &pick {
            ReceiverPick::Absent(target) => self.norm_ty(*target) == rt,
            _ => false,
        };
        let (hit, failed_pick) = match pick {
            ReceiverPick::Unlooked => (self.resolve_method(rt, name)?, None),
            ReceiverPick::Absent(_) if looked_up_missing => (None, None),
            ReceiverPick::Absent(_) => (self.resolve_method(rt, name)?, None),
            ReceiverPick::Failed(failed) => (None, Some(failed)),
            ReceiverPick::OwnValue(hit) => (Some(hit), None),
        };
        if matches!(
            hit,
            None | Some(
                Hit::Trait { .. } | Hit::Choice { .. } | Hit::Pending { .. } | Hit::Ambiguous(_)
            )
        ) && let Some(path) = self.promoted_method_path(rt, name)
        {
            // A trait candidate beside the promoted one: neither wins
            // (names.method-lookup.ambiguous).
            if hit.is_some() {
                let msg = format!(
                    "`{name}` on {} is ambiguous: a trait method and the promoted method `{}.{name}`; write `Trait::{name}(..)` or the explicit path",
                    self.show(rt),
                    path.join(".")
                );
                self.err(Code::AmbiguousMethod, n, &msg);
                return Ok((Ref(NONE), Ty::POISON));
            }
            let (recv, rt) = self.walk_path(recv, rt, &path, n);
            return self.method_on(recv, rt, name, args, (n, bang), want);
        }
        let mut failed_impl_bound = false;
        let hit = if hit.is_none() {
            // A method call never reads a same-named field. Applicable
            // methods and promoted paths have already had their chance.
            let advice = if self.field_of(rt, name).is_some() {
                format!("; to call the field, write `(x.{name})(..)`")
            } else {
                String::new()
            };
            let msg = format!("no method `{name}` on {}{advice}", self.show(rt));
            let (unknown, failed) = match failed_pick {
                Some(failed) => {
                    self.report_failed_inherent(
                        &failed,
                        n,
                        self.active_receiver_cause(),
                        self.receiver_cause_value.unwrap_or(recv),
                    );
                    (false, Some(*failed))
                }
                _ => self.method_failure_with(
                    rt,
                    name,
                    (n, want),
                    &msg,
                    looked_up_missing,
                    (
                        self.active_receiver_cause(),
                        self.receiver_cause_value.unwrap_or(recv),
                    ),
                ),
            };
            let Some(failed) = failed else {
                if unknown && !bang {
                    self.call_form_fix(rt, name, (args, n), want);
                }
                return Ok((Ref(NONE), Ty::POISON));
            };
            // Replay only the unique head already matched by that probe;
            // never search candidates or re-prove the failing bound.
            let head = pool.subst_owner(failed.head, failed.impl_def, &failed.impl_args);
            let mark = self.infer.trial_mark();
            if self.infer.unify(pool, head, rt).is_err() {
                self.infer.rollback_trial(mark);
                // ruled out: the witness matched this same receiver type;
                // its variables stay live across the snapshot, so receiver
                // checking's later bindings are shared by both sides.
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Body,
                    "a unique failed inherent head no longer matches its receiver",
                ));
            }
            failed_impl_bound = true;
            Some(Hit::Inherent {
                method: failed.method,
                impl_def: failed.impl_def,
                impl_args: failed.impl_args,
            })
        } else {
            hit
        };
        match hit {
            Some(Hit::UnknownReceiver(on)) => Ok(self.unknown_method_receiver(&on, name, n)),
            Some(Hit::TooDeep(traits)) => {
                self.method_too_deep(name, &traits, n);
                Ok((Ref(NONE), Ty::POISON))
            }
            Some(Hit::Ambiguous(traits)) => {
                let names: Vec<String> = self
                    .cx
                    .names
                    .display_names(&traits)
                    .iter()
                    .map(|t| format!("`{t}`"))
                    .collect();
                let msg = format!(
                    "`{name}` on {} is ambiguous: the traits {} each supply it; write `Trait::{name}(..)`",
                    self.show(rt),
                    names.join(" and ")
                );
                self.err(Code::AmbiguousMethod, n, &msg);
                Ok((Ref(NONE), Ty::POISON))
            }
            Some(Hit::Choice {
                trait_,
                method,
                cands,
            }) => {
                let t = self.resolved(self.infer.resolve(pool, rt));
                let recv = match self.ref_receiver_kind(method) {
                    Some(k) if !addressed => self.fit_call_receiver(recv, rt, k, name, n),
                    _ => recv,
                };
                self.choose_method(
                    (trait_, method, t),
                    (&cands.cands, Some(&cands)),
                    Some(recv),
                    args,
                    (n, bang),
                    want,
                )
            }
            Some(Hit::Pending { trait_, method }) => {
                let t = self.resolved(self.infer.resolve(pool, rt));
                let recv = match self.ref_receiver_kind(method) {
                    Some(k) if !addressed => self.fit_call_receiver(recv, rt, k, name, n),
                    _ => recv,
                };
                self.trait_method_call(
                    TraitTarget {
                        trait_,
                        method,
                        self_ty: t,
                        args: vec![],
                    },
                    Some((recv, PENDING_CHOICE)),
                    args,
                    n,
                    (bang, want),
                )
            }
            Some(Hit::Inherent {
                method,
                impl_def,
                impl_args,
            }) => {
                let Some(sig) = self.sig_of(method) else {
                    return Ok(self.poison_value(n));
                };
                let explicit = std::mem::take(&mut self.method_targs);
                let mut vars = self.fresh_generics(&sig, &explicit, n)?;
                self.unsolvable_consts(&sig, method, explicit.len(), &mut vars, n);
                let inst = |x: Ty| {
                    pool.subst_owner(pool.subst_owner(x, impl_def, &impl_args), method, &vars)
                };
                let params: Vec<(Symbol, Ty)> =
                    sig.params.iter().map(|(s, x)| (*s, inst(*x))).collect();
                let has_self = sig.receiver;
                if !has_self {
                    let msg = format!("`{name}` is an associated function, not a method");
                    self.err(Code::UnknownMethod, n, &msg);
                    return Ok((Ref(NONE), Ty::POISON));
                }
                let recv = match self.ref_receiver_kind(method) {
                    Some(k) if !addressed => self.fit_call_receiver(recv, rt, k, name, n),
                    _ => recv,
                };
                // The result context fixes constructor results in callback
                // arguments, as in `.map_err(Union._0)`.
                let has_union_constructor = args
                    .positional
                    .iter()
                    .chain(&args.after_spread)
                    .chain(args.named.iter().map(|(_, value)| value))
                    .chain(args.spread.iter())
                    .any(|value| {
                        value.kind() == SyntaxKind::FieldExpr
                            && value.children().next().is_some_and(|base| {
                                base.kind() == SyntaxKind::NameExpr
                                    && self.cx.src.text(self.cx.src.first(base)) == "Union"
                                    && self.find_local(self.sym_of(base)).is_none()
                            })
                    });
                // The result first where it fixes something an argument
                // would otherwise solve: a union constructor's member, and a
                // closure's bare `F`, which then takes that type and not
                // its own (`fn.closure.type.fixed`).
                let closure_wants = fn_bound_formals(self, method, &sig, &params, &inst);
                if let Some(w) = want.filter(|w| self.joins.hint(*w).is_none())
                    && !sig.suspends
                    && w != Ty::VOID
                    && (has_union_constructor || closure_wants.iter().any(Option::is_some))
                {
                    let ret = self.normalize_deep(inst(sig.ret))?;
                    if pool.has_infer(ret) {
                        let snap = self.infer.snapshot();
                        if self.infer.unify(pool, ret, w).is_err() {
                            self.infer.rollback(snap);
                        }
                    }
                }
                let mut refs = vec![recv];
                let mut all = impl_args.clone();
                all.extend(&vars);
                self.default_owner = Some((method, pool.list(&all), vec![refs[0]]));
                let inferred = inferred_formals(self, method, &sig, &explicit, &params);
                let parameter_hints = self.parameter_hints(inst(sig.ret), &params, want)?;
                let formals = Formals {
                    hints: &parameter_hints,
                    params: &params,
                    defaults: &sig.defaults,
                    variadic: sig.variadic,
                    inferred: &inferred,
                    closure_wants: Some(&closure_wants),
                    destination: ArgumentDestination::Call,
                    crossing: &sig.crossing,
                };
                let before = self.diags.len();
                refs.extend(self.check_args(&formals, 1, args, n, name)?);
                self.finish_result_hint(inst(sig.ret), want);
                if name == "append" && params.len() == 2 && refs.len() == 2 {
                    self.list_element_append_fixes(
                        (rt, params[1].1, self.b.ty_of(refs[1])),
                        args,
                        n,
                        before,
                    );
                }
                self.fill_method_defaults(&sig, &vars, &inst, want)?;
                self.row_argument_vars(impl_def, &impl_args, n);
                self.open_call_params(method, &vars, &refs, n);
                let pending_start = self.pending.len();
                // `h.fact::[D]()` on a structure handle reads a typed fact
                // (annot.handle.fact.typed): `D` is matched against the
                // member's type, not bounded by `Inspectable`.
                let handle_fact = name == "fact"
                    && matches!(
                        pool.get(self.resolved(rt)),
                        TyData::Adt(AdtId::Declared(def), _) if def == self.cx.names.known.field
                    );
                if handle_fact {
                    if let Some(&m) = vars.first() {
                        self.handle_fact_type(rt, m, n)?;
                    }
                } else {
                    self.bounds_of(method, &sig, &vars, &inst, n)?;
                }
                if !failed_impl_bound {
                    self.impl_bounds_of_root(
                        impl_def,
                        &impl_args,
                        n,
                        Some(rt),
                        self.active_receiver_cause(),
                        self.receiver_cause_value.unwrap_or(recv),
                    )?;
                }
                let pending_end = self.pending.len();
                self.inherent_row(method, &sig, (impl_def, &impl_args), &vars, n);
                let mut targs = impl_args.clone();
                targs.extend(&vars);
                let c = Callee::Item {
                    def: method,
                    targs: pool.list(&targs),
                };
                let ret = self.normalize_deep(inst(sig.ret))?;
                let out = self.emit_call(&c, &refs, ret, sig.suspends, bang, n);
                self.link_pending_call(pending_start..pending_end, out.0, n.index());
                Ok(out)
            }
            Some(Hit::Trait {
                trait_,
                method,
                args: targs,
                choice,
            }) => {
                let t = self.infer.resolve(pool, rt);
                // `annot.walker.generic-member-hook-call`: a generic
                // structure member hook is for generated code only. The
                // protocol's own `Self` still calls it, as a default hook must.
                if crate::derive::structure_member_role(
                    self.cx.names,
                    self.cx.lookup,
                    trait_,
                    method,
                )
                .is_some()
                    && let TyData::Param(p) = pool.get(t)
                    && (p.owner != trait_ || p.index != 0)
                {
                    let msg = format!(
                        "`{name}` through a generic `{}` may only be called by generated code",
                        self.cx.names.display_name(trait_)
                    );
                    self.err(Code::GenericMemberCall, n, &msg);
                }
                // A trait value read through `&dyn` or `&mut dyn`
                // (`trait.dyn.ref.member`).
                let via_dyn = dyn_recv.filter(|_| choice.0 == ChoiceKind::TraitValue);
                let Some(sig) = self.declared_sig(method) else {
                    return Ok(self.poison_value(n));
                };
                let (ret, _) = self.result_row(method, sig.ret, sig.row);
                if choice.0 == ChoiceKind::TraitValue
                    && let Some(message) = dyn_unavailable(pool, name, sig, ret)
                {
                    for e in &args.positional {
                        self.expr(*e, Some(Ty::POISON))?;
                    }
                    self.err(Code::DynMemberUnavailable, n, &message);
                    return Ok((Ref(NONE), Ty::POISON));
                }
                if sig.receiver {
                    if choice.0 == ChoiceKind::TraitValue
                        && self.names_self_beyond_receiver(method, trait_, sig)
                    {
                        // The receiver is the only place a trait value can
                        // supply `Self` (trait.dyn.member.self).
                        for e in &args.positional {
                            self.expr(*e, Some(Ty::POISON))?;
                        }
                        let msg = format!(
                            "`{name}` names `Self` outside its receiver, which is unavailable on a trait value"
                        );
                        self.err(Code::DynMemberUnavailable, n, &msg);
                        return Ok((Ref(NONE), Ty::POISON));
                    }
                    // A `self` or `mut self` method takes the object by
                    // value, which cannot move out of a trait value: its
                    // type is unknown here, so neither a move nor a copy
                    // is sound (`trait.dyn.ref.by-value-self`).
                    if choice.0 == ChoiceKind::TraitValue
                        && self.ref_receiver_kind(method).is_none()
                    {
                        for e in &args.positional {
                            self.expr(*e, Some(Ty::POISON))?;
                        }
                        let msg = format!(
                            "`{name}` takes its receiver by value, which cannot move out of a trait value; declare it `&self`, or call it on the concrete value"
                        );
                        self.err(Code::MoveOutOfPlace, n, &msg);
                        return Ok((Ref(NONE), Ty::POISON));
                    }
                    if let Some((false, at)) = via_dyn
                        && self.changes_receiver(sig)
                    {
                        for e in &args.positional {
                            self.expr(*e, Some(Ty::POISON))?;
                        }
                        self.dyn_ref_mut_receiver(name, at, n);
                        return Ok((Ref(NONE), Ty::POISON));
                    }
                } else if choice.0 == ChoiceKind::TraitValue {
                    // An associated function has no receiver for a trait
                    // value to dispatch on (trait.dyn.member.assoc-function).
                    for e in &args.positional {
                        self.expr(*e, Some(Ty::POISON))?;
                    }
                    let msg = format!(
                        "`{name}` is an associated function, which is unavailable on a trait value"
                    );
                    self.err(Code::DynMemberUnavailable, n, &msg);
                    return Ok((Ref(NONE), Ty::POISON));
                }
                // A trait value passes its payload to a reference receiver
                // itself (`hd_mono::SlotRecv`).
                let recv = match self.ref_receiver_kind(method) {
                    Some(k) if !addressed && choice.0 != ChoiceKind::TraitValue => {
                        self.fit_call_receiver(recv, rt, k, name, n)
                    }
                    _ => recv,
                };
                self.trait_method_call(
                    TraitTarget {
                        trait_,
                        method,
                        self_ty: t,
                        args: targs,
                    },
                    Some((recv, choice)),
                    args,
                    n,
                    (bang, want),
                )
            }
            // ruled out: an absent method was diagnosed above, or its
            // unique failed head became the inherent hit checked here.
            None => Ok((Ref(NONE), Ty::POISON)),
        }
    }

    /// Whether a trait method's signature names `Self` anywhere but its
    /// receiver (trait.dyn.member.self). `Self::Assoc` projections do not
    /// count: the associated type is bound by the `dyn` type.
    fn names_self_beyond_receiver(&self, method: DefId, trait_: DefId, sig: &FnSig) -> bool {
        let pool = self.pool();
        let (ret, row) = self.result_row(method, sig.ret, sig.row);
        let has_receiver = sig.receiver;
        let remaining = sig.params.iter().skip(usize::from(has_receiver));
        let tys = remaining
            .map(|p| p.1)
            .chain([ret])
            .chain(sig.generics.iter().flat_map(|g| g.bounds.iter().copied()));
        let mut found = tys.into_iter().any(|t| pool.names_trait_self(t, trait_));
        found |= pool.row_names_trait_self(row, trait_);
        found
    }

    /// Checks each closure argument of a call that chooses among
    /// instantiations once, before the trials, against its parameter type
    /// with the trait's and the method's parameters as fresh variables, so
    /// a trial meets the checked closure and its result unifies with the
    /// candidate's type argument (`trait.resolve.applies.closure`). As
    /// rustc checks a closure body once and solves the pending obligation
    /// after, nested calls cost one body check each, not (k+1)^depth.
    pub(crate) fn precheck_closures(
        &mut self,
        (trait_, method, self_ty): (DefId, DefId, Ty),
        has_recv: bool,
        args: &Args<'_>,
    ) -> StageResult<()> {
        let closure = |e: &NodeRef<'_>| e.kind() == SyntaxKind::ClosureExpr;
        let named = args.named.iter().map(|(_, e)| e);
        if !args.positional.iter().chain(named).any(closure) {
            return Ok(());
        }
        let Some(sig) = self.sig_of(method) else {
            return Ok(());
        };
        let pool = self.pool();
        let n_trait = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let tv: Vec<Ty> = (0..n_trait)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let vars: Vec<Ty> = (0..sig.generics.len())
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let tl = pool.list(&tv);
        let inst = |x: Ty| {
            let x = pool.subst_owner(x, method, &vars);
            let x = pool.subst_trait_params(x, trait_, Some(self_ty), &tv);
            with_assoc_args(pool, x, trait_, tl)
        };
        let params: Vec<(Symbol, Ty)> = sig.params.iter().map(|(s, x)| (*s, inst(*x))).collect();
        let wants = fn_bound_formals(self, method, &sig, &params, &inst);
        let has_self = sig.receiver;
        let skip = usize::from(has_self && has_recv);
        let fixed = params.len() - usize::from(sig.variadic);
        let named = args.named.iter().filter_map(|(name, e)| {
            (params.iter())
                .position(|p| self.cx.names.text(p.0) == name.as_str())
                .map(|j| (j, *e))
        });
        let at: Vec<(usize, NodeRef<'_>)> = (args.positional.iter().enumerate())
            .map(|(i, e)| (skip + i, *e))
            .filter(|(j, _)| *j < fixed)
            .chain(named)
            .filter(|(_, e)| closure(e) && self.pre_args.iter().all(|p| p.0 != e.index()))
            .collect();
        for (j, e) in at {
            let want = match wants[j] {
                Some(f) => f.ty,
                None => self.argument_want(params[j].1, e)?,
            };
            let scoped = match sig.crossing.iter().find(|c| usize::from(c.param) == j) {
                Some(c) => c.lifetime != 0,
                None => wants[j].is_some_and(|f| f.scoped),
            };
            let (r, t) = self.arg_value(e, Some(want), scoped)?;
            self.pre_args.push((e.index(), r, t));
        }
        Ok(())
    }

    /// A trait method call: `Self` is `self_ty`, the trait's parameters
    /// are `targs` (fresh when empty), the receiver is `recv` when given.
    pub(crate) fn trait_method_call(
        &mut self,
        target: TraitTarget,
        recv: Option<(Ref, (ChoiceKind, u32))>,
        args: &Args<'_>,
        n: NodeRef<'_>,
        (bang, want): (bool, Option<Ty>),
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let TraitTarget {
            trait_,
            method,
            self_ty,
            args: mut targs,
        } = target;
        let Some(sig) = self.sig_of(method) else {
            self.note_call(method);
            return Ok(self.poison_value(n));
        };
        let n_trait = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        while targs.len() < n_trait {
            targs.push(self.infer.fresh(pool, VarKind::General));
        }
        let explicit = std::mem::take(&mut self.method_targs);
        let mut vars = self.fresh_generics(&sig, &explicit, n)?;
        self.unsolvable_consts(&sig, method, explicit.len(), &mut vars, n);
        self.row_argument_vars(trait_, &targs, n);
        self.row_argument_self(trait_, self_ty, n);
        let tv = targs.clone();
        let tl = pool.list(&tv);
        let inst = |x: Ty| {
            let x = pool.subst_owner(x, method, &vars);
            let x = pool.subst_trait_params(x, trait_, Some(self_ty), &tv);
            with_assoc_args(pool, x, trait_, tl)
        };
        let params: Vec<(Symbol, Ty)> = sig.params.iter().map(|(s, x)| (*s, inst(*x))).collect();
        let has_self = sig.receiver;
        let mut refs = Vec::new();
        let skip = match recv {
            Some((r, _)) if has_self => {
                refs.push(r);
                1
            }
            _ => 0,
        };
        let inferred = inferred_formals(self, method, &sig, &explicit, &params);
        let closure_wants = fn_bound_formals(self, method, &sig, &params, &inst);
        // The result first, as for an inherent method: an expected adapter
        // type fixes a bare `F` before its closure is checked, which then
        // takes that type, not its own (`fn.closure.own-type`).
        if let Some(w) = want.filter(|w| self.joins.hint(*w).is_none())
            && w != Ty::VOID
            && closure_wants.iter().any(Option::is_some)
        {
            let ret = self.normalize_deep(inst(sig.ret))?;
            if pool.has_infer(ret) {
                let snap = self.infer.snapshot();
                if self.infer.unify(pool, ret, w).is_err() {
                    self.infer.rollback(snap);
                }
            }
        }
        let parameter_hints = self.parameter_hints(inst(sig.ret), &params, want)?;
        let formals = Formals {
            hints: &parameter_hints,
            params: &params,
            defaults: &sig.defaults,
            variadic: sig.variadic,
            inferred: &inferred,
            closure_wants: Some(&closure_wants),
            destination: ArgumentDestination::Call,
            crossing: &sig.crossing,
        };
        let method_name = self
            .cx
            .names
            .text(
                self.cx
                    .lookup
                    .item(method)
                    .map_or(Symbol::from_raw(0), |i| i.name),
            )
            .to_owned();
        // An omitted argument takes the trait declaration's default
        // (`trait.impl.param-default`), whose body shares the trait
        // method's arguments: `Self`, the trait's, then the method's.
        let mut owner_args = vec![self_ty];
        owner_args.extend(&targs);
        owner_args.extend(&vars);
        self.default_owner = Some((method, pool.list(&owner_args), refs.clone()));
        refs.extend(self.check_args(&formals, skip, args, n, &method_name)?);
        self.finish_result_hint(inst(sig.ret), want);
        if let Some(message) = dyn_unavailable(pool, &method_name, &sig, sig.ret) {
            let self_ty = self.resolved(self.infer.resolve(pool, self_ty));
            let inner = self.ref_of(self_ty).map_or(self_ty, |(t, _)| t);
            if matches!(pool.get(inner), TyData::TraitValue { .. }) {
                self.err(Code::DynMemberUnavailable, n, &message);
                self.note_call(method);
                return Ok((Ref(NONE), Ty::POISON));
            }
        }
        self.fill_method_defaults(&sig, &vars, &inst, want)?;
        self.open_call_params(method, &vars, &refs, n);
        let pending_start = self.pending.len();
        self.bounds_of(method, &sig, &vars, &inst, n)?;
        // At an opt-in, or in a tuple template's plan, a `walk`,
        // `describe` or `build` call's walker, describer or source type
        // carries the member obligations.
        if let Some(imp) = self.in_template
            && trait_ == self.cx.names.known.structure
            && matches!(method_name.as_str(), "walk" | "describe" | "build")
        {
            crate::results::note_structure_read(self.cx, imp);
        }
        if (self.opt_in.is_some() || self.plan_sink.is_some())
            && trait_ == self.cx.names.known.structure
            && let Some(&w) = vars.first()
        {
            self.structure_calls.push((method, w));
        }
        let row = self.call_row(method, &sig, &vars, 0);
        let row = pool.subst_row(row, &|p| {
            (p.owner == trait_ && p.index > 0)
                .then(|| tv.get(p.index as usize - 1).copied())
                .flatten()
        });
        self.check_row(self.infer.resolve_row(pool, row), n);
        let choice = match recv {
            Some((_, c)) if c != PENDING_CHOICE => c,
            _ => {
                let st = self.infer.resolve(pool, self_ty);
                let tref = TraitRef {
                    trait_,
                    self_ty: st,
                    args: pool.list(&targs),
                };
                self.call_choice(tref, method, n, refs.first().copied().filter(|_| has_self))?
            }
        };
        let pending_end = self.pending.len();
        self.note_method_call(method, choice);
        let ret = self.normalize_deep(inst(sig.ret))?;
        let mut all = targs.clone();
        all.extend(&vars);
        let c = Callee::TraitMethod {
            trait_,
            method,
            self_ty: self.infer.resolve(pool, self_ty),
            targs: pool.list(&all),
            choice,
        };
        if choice != PENDING_CHOICE
            && let Some(lowered) = self.lowered_call(&c, &refs, ret, bang, n)
        {
            self.link_pending_call(pending_start..pending_end, lowered.0, n.index());
            return Ok(lowered);
        }
        let out = self.emit_call(&c, &refs, ret, sig.suspends, bang, n);
        self.link_pending_call(pending_start..pending_end, out.0, n.index());
        Ok(out)
    }

    /// `trait_.name(recv, args...)` for operators, `Display` and `into_iter`.
    pub(crate) fn trait_call_args(
        &mut self,
        trait_: DefId,
        name: &str,
        recv: Ref,
        rt: Ty,
        args: &[(Ref, Ty, NodeRef<'_>)],
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let (r, t, _) = self.trait_call_inferred(trait_, name, recv, rt, args, n)?;
        Ok((r, t))
    }

    /// The same call with its inferred trait arguments. A language
    /// desugaring such as `for` uses the trait's item type directly.
    pub(crate) fn trait_call_inferred(
        &mut self,
        trait_: DefId,
        name: &str,
        recv: Ref,
        rt: Ty,
        args: &[(Ref, Ty, NodeRef<'_>)],
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty, TyList)> {
        let cause = self.report_origins.value(recv);
        let outer = std::mem::replace(&mut self.receiver_cause, cause);
        let outer_value = self.receiver_cause_value.replace(recv);
        let outer_site = std::mem::replace(&mut self.receiver_call_site, n.index());
        let outer_used = std::mem::replace(&mut self.receiver_cause_used, false);
        let out = self.trait_call_inferred_inner(trait_, name, recv, rt, args, n);
        let failed = self.receiver_cause_used;
        let inherited = self.active_receiver_cause();
        self.receiver_cause = outer;
        self.receiver_cause_value = outer_value;
        self.receiver_call_site = outer_site;
        self.receiver_cause_used = outer_used;
        if failed && let Ok((value, _, _)) = &out {
            self.report_origins
                .set_value(*value, inherited, self.open_trials != 0);
        }
        out
    }

    fn trait_call_inferred_inner(
        &mut self,
        trait_: DefId,
        name: &str,
        recv: Ref,
        rt: Ty,
        args: &[(Ref, Ty, NodeRef<'_>)],
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty, TyList)> {
        let pool = self.pool();
        let method = self.cx.names.member(trait_, PathKind::Member, name);
        let Some(sig) = self.sig_of(method) else {
            let (r, t) = self.poison_value(n);
            return Ok((r, t, TyList::EMPTY));
        };
        let t = self.infer.resolve(pool, rt);
        let n_trait = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let mut targs: Vec<Ty> = (0..n_trait)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        // An operator's right operand fixes `Rhs` when the impl is generic.
        if let (Some(first), Some((_, at, _))) = (targs.first().copied(), args.first())
            && sig.params.get(1).is_some_and(
                |p| matches!(pool.get(p.1), TyData::Param(q) if q.owner == trait_ && q.index == 1),
            )
        {
            let _ = self.infer.unify(pool, first, *at);
        }
        let tref = TraitRef {
            trait_,
            self_ty: t,
            args: pool.list(&targs),
        };
        let code = if trait_ == self.cx.names.known.index && n.kind() == SyntaxKind::IndexExpr {
            Code::TypeMismatch
        } else {
            Code::UnsatisfiedTraitBound
        };
        let pending_start = self.pending.len();
        let ev = self.require_reported_bound_noting(
            tref,
            n,
            code,
            crate::body::BoundReport {
                root: t,
                kind: crate::body::BoundReportKind::Dependent,
                cause: self.active_receiver_cause(),
            },
            recv,
        )?;
        let pending_end = self.pending.len();
        let choice = self.choice_of(ev.as_ref());
        targs = targs
            .into_iter()
            .map(|x| self.infer.resolve(pool, x))
            .collect();
        let tv = targs;
        let tl = pool.list(&tv);
        let inst = |x: Ty| {
            let x = pool.subst_trait_params(x, trait_, Some(t), &tv);
            with_assoc_args(pool, x, trait_, tl)
        };
        let mut refs = vec![recv];
        for (i, (r, at, an)) in args.iter().enumerate() {
            let w = sig.params.get(i + 1).map(|p| inst(p.1));
            refs.push(match w {
                Some(w) => self.coerce(*r, *at, w, *an, "operand", ExpectPosition::Operand),
                None => *r,
            });
        }
        let ret = self.normalize_deep(inst(sig.ret))?;
        let c = Callee::TraitMethod {
            trait_,
            method,
            self_ty: t,
            targs: tl,
            choice,
        };
        let (r, t) = self.emit_call(&c, &refs, ret, sig.suspends, false, n);
        self.link_pending_call(pending_start..pending_end, r, n.index());
        Ok((r, t, tl))
    }

    // ------------------------------------------------------------ projections

    /// The trait that declares `name` for a projection on `base`.
    pub(crate) fn assoc_owner(&self, base: Ty, name: &str) -> Option<(DefId, TyList)> {
        let sym = self.cx.names.syms.intern(name);
        let has = |tr: DefId| match self.cx.lookup.item(tr).map(|i| &i.data) {
            Some(ItemData::Trait(t)) => t.assoc.iter().any(|(s, _)| *s == sym),
            _ => false,
        };
        let env = &self.env;
        env.clauses_of(base)
            .iter()
            .map(|&i| i as usize)
            .find(|&i| has(env.clause_trait()[i]))
            .map(|i| (env.clause_trait()[i], env.clause_args()[i]))
    }

    /// A bound's associated-type bindings at a use site
    /// (`trait.binding.use-site`): each projection of the argument
    /// normalizes and unifies with the bound type, which infers a
    /// parameter named there (`trait.binding.inference`). A projection
    /// still waiting on inference is skipped.
    pub(crate) fn check_bindings(
        &mut self,
        self_ty: Ty,
        bound: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let pool = self.pool();
        let TyData::TraitValue {
            def,
            args,
            bindings,
        } = pool.get(bound)
        else {
            return Ok(());
        };
        let st = self.resolved(self.infer.resolve(pool, self_ty));
        if matches!(st, Ty::NEVER | Ty::POISON) {
            return Ok(());
        }
        for (key, want) in bindings {
            let proj = pool.intern_ty(&TyData::Assoc {
                assoc: key,
                trait_: def,
                self_ty: st,
                args,
            });
            let got = self.normalize_deep(proj)?;
            // A self type inference has not reached yet: the binding is
            // learned once it is, as an opened projection is
            // (`trait.binding.meaning`), so `T < Read[Error = E]` fixes `E`
            // from the `T` a later expected type gives
            // (`types.generic.default.unsolved`).
            if matches!(pool.get(st), TyData::Infer(_)) {
                self.pending.push(crate::body::PendingGoal {
                    operand: hd_tir::ir::Ref(hd_tir::ir::NONE),
                    result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                    report: None,
                    region_source: None,
                    tref: TraitRef {
                        trait_: def,
                        self_ty: st,
                        args,
                    },
                    at: n.index(),
                    kind: crate::body::Waiting::Project {
                        assoc: key,
                        var: want,
                        site: crate::body::ProjectSite::Argument,
                    },
                });
                continue;
            }
            // No impl: the bound itself reported it.
            if matches!(pool.get(got), TyData::Assoc { self_ty, .. }
                if !matches!(pool.get(self.resolved(self_ty)), TyData::Param(_)))
                || pool.has_poison(got)
            {
                continue;
            }
            let snap = self.infer.snapshot();
            let unified = self.infer.unify(pool, got, want).is_ok();
            if unified {
                // An associated binding is type equality, including function
                // rows: ordinary unification deliberately leaves rows alone.
                self.solve_nested_rows(got, want, 1);
            }
            if !unified || !self.perm_fits(got, want, false, 1) {
                self.infer.rollback(snap);
                let msg = format!(
                    "{} does not satisfy {}: its `{}` is {}, not {}",
                    self.show(st),
                    self.cx.names.display_name(def),
                    self.assoc_name(key),
                    self.show(got),
                    self.show(want)
                );
                self.err(Code::UnsatisfiedTraitBound, n, &msg);
            }
        }
        Ok(())
    }

    /// The name of an associated item or binding key.
    fn assoc_name(&self, d: DefId) -> &str {
        self.cx
            .names
            .paths
            .segment(hd_base::PathId::from_raw(d.raw()))
    }

    /// The trait that declares the associated type `name`: `trait_` or
    /// one of its supertraits, with its arguments over `self_ty`, and the
    /// associated item (`trait.binding.name-reach`).
    fn assoc_decl(
        &self,
        trait_: DefId,
        self_ty: Ty,
        args: TyList,
        name: &str,
    ) -> Option<(DefId, TyList, DefId)> {
        let names = self.cx.names;
        crate::body::walk_supertraits(
            self.cx.lookup,
            self.pool(),
            (trait_, args),
            crate::body::Fill::Args(Some(self_ty)),
            |def, args, t| {
                t.assoc
                    .iter()
                    .find(|(s, _)| names.text(*s) == name)
                    .map(|&(_, d)| (def, args, d))
            },
        )
    }

    /// The projection `of` normalizes to `x`, itself normalized once more
    /// with `of` on the stack of active projections. A projection already
    /// on it is a cycle of bindings (`trait.assoc.projection.cycle`) and a
    /// stack of 64 is the depth limit (`trait.assoc.projection.depth`):
    /// each reports `trait-resolution-depth` once and is poison after.
    /// Cost: a scan of the active stack, at most 64 entries, per binding.
    fn normalized(&mut self, of: Ty, x: Ty) -> StageResult<Ty> {
        // A binding in error (a header's unknown binding name) is poison:
        // its poison types come from that error, as a poisoned name's do.
        if self.pool().has_poison(x) {
            self.read_poison_name = true;
        }
        // The whole failed chain is poison, from the projection it starts
        // at outward, so no frame builds a type around the poison.
        if let Some(head) = self.norm_stack.iter().position(|&p| p == of) {
            self.projection_error(of, true);
            self.norm_cut = Some(self.norm_cut.map_or(head, |c| c.min(head)));
            return Ok(Ty::POISON);
        }
        if self.norm_stack.len() >= hd_base::limits::PROJECTION_DEPTH as usize {
            self.projection_error(self.norm_stack[0], false);
            self.norm_cut = Some(0);
            return Ok(Ty::POISON);
        }
        self.norm_stack.push(of);
        let r = self.normalize_deep(x);
        self.norm_stack.pop();
        match self.norm_cut {
            Some(cut) if self.norm_stack.len() >= cut => {
                if self.norm_stack.len() == cut {
                    self.norm_cut = None;
                }
                r.map(|_| Ty::POISON)
            }
            _ => r,
        }
    }

    /// Reports a projection that cannot normalize, once per body for the
    /// projection the cycle or the chain starts at, at the statement
    /// being checked.
    fn projection_error(&mut self, head: Ty, cycle: bool) {
        self.read_poison_name = true;
        if !self.norm_reported.insert(head) {
            return;
        }
        self.log_undo(crate::trial::BodyUndo::NormReported(head));
        let shown = self.show(head);
        let msg = if cycle {
            format!(
                "`{shown}` cannot normalize: its associated-type bindings form a cycle that needs `{shown}` again"
            )
        } else {
            crate::value::projection_too_deep(&shown)
        };
        let node = self.cur_stmt.or(self.fn_body);
        let span = match node {
            Some(n) => self.cx.src.span(self.cx.src.parse.tree.node(n)),
            None => hd_base::Span {
                file: self.cx.src.file,
                lo: self.at,
                hi: self.at,
            },
        };
        self.depth_err(span, &msg);
    }

    /// `t` with its projections normalized as far as inference allows;
    /// a type without projections is returned as is.
    /// Make only the declared bounds of opaque results available. This reads
    /// type descriptors, never a defining body or its hidden representation.
    pub(crate) fn add_opaque_bounds(&mut self, t: Ty) {
        let pool = self.pool();
        if !pool.has_opaque(t) {
            return;
        }
        let mut todo = vec![t];
        let mut seen = HashSet::default();
        while let Some(t) = todo.pop() {
            crate::work::scan_work(1);
            if !pool.has_opaque(t) || !seen.insert(t) {
                continue;
            }
            // An opaque type's arguments, not its bound, may hold another;
            // every other type holds them in its children.
            if let TyData::Opaque { bound, args, .. } = pool.get(t) {
                self.add_bound(t, bound);
                todo.extend_from_slice(pool.list_items(args));
            } else {
                pool.children(t, &mut todo);
            }
        }
    }

    /// `t` with its projections normalized and its opaque types' bounds
    /// added to the environment. With neither reachable through `t`'s
    /// variables ([`hd_types::InferTable::may_hold`], one flag read), `t` shallowly
    /// resolved, or fully when that is known closed: a use resolves the
    /// head only, and writeback resolves the whole type once (#1891).
    pub(crate) fn norm_ty(&mut self, t: Ty) -> Ty {
        let pool = self.pool();
        if !self
            .infer
            .may_hold(pool, t, holds::PROJECTION | holds::OPAQUE)
        {
            return self.infer.shallow_or_closed(pool, t);
        }
        let r = self.infer.resolve(pool, t);
        self.add_opaque_bounds(r);
        if !pool.has_assoc(r) {
            // A type with no variable left is kept resolved, so a later
            // resolve of it costs nothing (#1891).
            return if pool.has_infer(r) { t } else { r };
        }
        self.normalize_deep(r).unwrap_or(r)
    }

    /// Normalizes projections whose self type is known (`crates/hd_check/DESIGN.md` (trait solver)
    /// §4.3): a bound's binding, a trait value's binding, or an impl's
    /// binding. A projection on a parameter with no binding stays rigid,
    /// named by the trait that declares it.
    pub(crate) fn normalize(&mut self, t: Ty) -> StageResult<Ty> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        let TyData::Assoc {
            assoc,
            trait_,
            self_ty,
            args,
        } = pool.get(t)
        else {
            return Ok(t);
        };
        let st = self_ty;
        let name = self.assoc_name(assoc).to_owned();
        let (trait_, args, assoc) = self
            .assoc_decl(trait_, st, args, &name)
            .unwrap_or((trait_, args, assoc));
        let by_name = |bs: &[(DefId, Ty)], me: &Self| {
            bs.iter()
                .find(|(d, _)| me.assoc_name(*d) == name)
                .map(|(_, b)| *b)
        };
        // A clause's binding of this projection: by name, on a clause
        // that reaches it at the projection's arguments.
        let bound = |i: u32, me: &Self| {
            by_name(&me.env.clause_bindings()[i as usize], me).filter(|_| {
                let cx = (me.cx.lookup, &me.cx.names, me.pool());
                crate::body::clause_fixes(cx, &me.env, i, (trait_, args), &name)
            })
        };
        // A trait value's binding, behind a reference or not
        // (`trait.dyn.bound.reference-projection`).
        let value = match pool.get(st) {
            TyData::Ref { inner, .. } => inner,
            _ => st,
        };
        if let TyData::TraitValue { bindings, .. } = pool.get(value) {
            return match by_name(&bindings, self) {
                Some(binding) => self.normalized(t, binding),
                None => Ok(t),
            };
        }
        // A rigid projection's binding, from its associated type's bound
        // (`trait.assoc.bound-use`): under `type Next < Walk[Out = i32]`,
        // `I::Next::Out` is `i32`. Without one, the impl search below
        // still runs, as the projection's self type may be open.
        if let TyData::Assoc { .. } = pool.get(st) {
            self.add_projection_clauses(st);
            let found = self.env.clauses_of(st).iter().find_map(|&i| bound(i, self));
            if let Some(b) = found {
                return self.normalized(t, b);
            }
        }
        if matches!(pool.get(st), TyData::Param(_) | TyData::Opaque { .. }) {
            // A binding on the parameter's bound or on a supertrait
            // clause it reaches (`trait.binding.inside`).
            let found = self.env.clauses_of(st).iter().find_map(|&i| bound(i, self));
            if let Some(b) = found {
                return self.normalized(t, b);
            }
            // Implicit trait arguments (`Self::Error` in a generic
            // trait) are the bound's own, so the projection is the
            // one a call of a sibling method returns.
            let n_trait = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
            let args = if pool.list_items(args).len() < n_trait {
                let env = &self.env;
                env.first_clause(st, trait_)
                    .map_or(args, |i| env.clause_args()[i as usize])
            } else {
                args
            };
            return Ok(pool.intern_ty(&TyData::Assoc {
                assoc,
                trait_,
                self_ty: st,
                args,
            }));
        }
        // A self type that inference has not finished still normalizes
        // when exactly one impl fits whatever its variables become.
        // `P::Error` under a bound `P < Walker[Self]` leaves the trait's
        // arguments implicit: the impl that matches supplies them.
        let n_trait = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let mut av = pool.list_items(args).to_vec();
        while av.len() < n_trait {
            av.push(self.infer.fresh(pool, VarKind::General));
        }
        let tref = TraitRef {
            trait_,
            self_ty: st,
            args: pool.list(&av),
        };
        let answer = self.solve(tref)?;
        let stalled = matches!(answer, Answer::Stalled { .. });
        // A rejected trait has no associated value, nor has one whose proof
        // is past its depth. Its bound reports the error; consumers of
        // this projection must not add follow-ons.
        if matches!(answer, Answer::Fails(_) | Answer::Overflow) {
            return Ok(Ty::POISON);
        }
        if let hd_types::solver::Answer::Holds {
            evidence:
                Evidence::Impl {
                    row,
                    args: impl_args,
                },
            learned,
            ..
        } = answer
            && let Some(table) = self.cx.impl_table(row.module)
        {
            // The one impl that fits fixes the trait's arguments, which
            // the solver learned from its head; the self type's own
            // variables stay open (`List[?]::IntoIter` is `ListIter[?]`).
            let _ = self.infer.unify_batch(pool, &learned);
            let r = row.row as usize;
            let impl_def = table.def[r];
            if let Some((_, b)) = table.assoc[r].iter().find(|(d, _)| *d == assoc) {
                let ia = pool.list_items(impl_args);
                let x = pool.subst_owner(*b, impl_def, ia);
                return self.normalized(t, x);
            }
        }
        // An impl whose head alone fits, with bounds that wait on the self
        // type's literals, still names the projection: under
        // `impl[T < Integer] Iterable[T] for Range[T]`, `Range[?]::IntoIter`
        // is `RangeIter[?]`. The bounds are the trait goal's to check.
        if stalled
            && let Answer::Candidates(cands) =
                self.solve_goal(&hd_types::solver::Goal::Instantiations {
                    self_ty: st,
                    trait_,
                })?
            && let [c] = &cands[..]
            && let Some(table) = self.cx.impl_table(c.row.module)
        {
            let r = c.row.row as usize;
            let impl_def = table.def[r];
            let ia = pool.list_items(c.impl_args);
            // A binding that reads no parameter the self type left open,
            // as `never` under `impl[S] Walker[S] for Encoder`.
            let open = |i: usize| {
                let index = u16::try_from(i).unwrap_or(u16::MAX);
                ia[i]
                    == pool.intern_ty(&TyData::Param(ParamRef {
                        owner: impl_def,
                        index,
                    }))
            };
            if let Some((_, b)) = table.assoc[r].iter().find(|(d, _)| *d == assoc)
                && (0..ia.len())
                    .all(|i| !open(i) || !crate::trial::names_param(pool, *b, impl_def, i))
            {
                let x = pool.subst_owner(*b, impl_def, ia);
                return self.normalized(t, x);
            }
        }
        Ok(t)
    }
}

impl Ck<'_, '_> {
    /// Normalizes every projection inside a type: each distinct node that
    /// holds a projection once (memoized by type id for the call), and a
    /// node with none is returned as it is, so the work is the type's
    /// distinct nodes with a projection, not its expansion as a tree.
    pub(crate) fn normalize_deep(&mut self, t: Ty) -> StageResult<Ty> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if !pool.has_assoc(t) {
            return Ok(t);
        }
        let mut memo = HashMap::default();
        self.normalize_deep_in(t, &mut memo)
    }

    pub(crate) fn normalize_deep_in(
        &mut self,
        t: Ty,
        memo: &mut HashMap<Ty, Ty>,
    ) -> StageResult<Ty> {
        enum Constructor {
            Assoc(DefId, DefId),
            Adt(AdtId, Option<Ty>),
            Ref(bool, bool),
            Function(hd_types::RowId, bool, Inputs, hd_types::FnDeps),
        }
        enum Work {
            Enter(Ty, usize),
            Finish(Ty, Constructor, std::ops::Range<usize>, usize),
        }
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if !pool.has_assoc(t) {
            return Ok(t);
        }
        if let Some(&done) = memo.get(&t) {
            return Ok(done);
        }
        let mut values = vec![Ty::POISON];
        let mut children = Vec::new();
        let mut failed = None;
        hd_base::stack::all(Work::Enter(t, 0), |work, stack| {
            match work {
                Work::Enter(t, out) => {
                    let t = self.infer.resolve(pool, t);
                    if !pool.has_assoc(t) {
                        values[out] = t;
                        return true;
                    }
                    if let Some(&done) = memo.get(&t) {
                        values[out] = done;
                        return true;
                    }
                    hd_types::work::type_node();
                    children.clear();
                    let constructor = match pool.get(t) {
                        TyData::Assoc {
                            self_ty,
                            args,
                            assoc,
                            trait_,
                        } => {
                            children.push(self_ty);
                            children.extend_from_slice(pool.list_items(args));
                            Constructor::Assoc(assoc, trait_)
                        }
                        // Structural sums retain their projection-identity boundary.
                        TyData::Adt(id, args) if id != AdtId::Sum => {
                            let rest = if let Some((fixed, Some(rest))) = pool.product_parts(t) {
                                children.extend_from_slice(fixed);
                                Some(rest)
                            } else {
                                children.extend_from_slice(pool.list_items(args));
                                None
                            };
                            Constructor::Adt(id, rest)
                        }
                        TyData::Ref {
                            inner,
                            mutable,
                            counted,
                        } => {
                            children.push(inner);
                            Constructor::Ref(mutable, counted)
                        }
                        TyData::Fn {
                            params,
                            result,
                            row,
                            suspends,
                            inputs,
                            deps,
                        } => {
                            children.extend_from_slice(pool.list_items(params));
                            children.push(result);
                            Constructor::Function(row, suspends, inputs, deps)
                        }
                        _ => {
                            values[out] = t;
                            return true;
                        }
                    };
                    let first = values.len();
                    values.resize(first + children.len(), Ty::POISON);
                    stack.push(Work::Finish(t, constructor, first..values.len(), out));
                    stack.extend(
                        children
                            .iter()
                            .enumerate()
                            .rev()
                            .map(|(i, &c)| Work::Enter(c, first + i)),
                    );
                }
                Work::Finish(t, constructor, slots, out) => {
                    // Read the exact child answers, not newly resolved input
                    // IDs: a later sibling's normalization can learn bindings.
                    let parts = &values[slots];
                    let data = match constructor {
                        Constructor::Assoc(assoc, trait_) => TyData::Assoc {
                            assoc,
                            trait_,
                            self_ty: parts[0],
                            args: pool.list(&parts[1..]),
                        },
                        Constructor::Adt(id, rest) => TyData::Adt(
                            id,
                            if let Some(rest) = rest {
                                pool.list(&parts.iter().copied().chain([rest]).collect::<Vec<_>>())
                            } else {
                                pool.list(parts)
                            },
                        ),

                        Constructor::Ref(mutable, counted) => TyData::Ref {
                            inner: parts[0],
                            mutable,
                            counted,
                        },
                        Constructor::Function(row, suspends, inputs, deps) => TyData::Fn {
                            params: pool.list(&parts[..parts.len() - 1]),
                            result: parts[parts.len() - 1],
                            row,
                            suspends,
                            inputs,
                            deps,
                        },
                    };
                    let rebuilt = pool.intern_ty(&data);
                    let done = if matches!(data, TyData::Assoc { .. }) {
                        match self.normalize(rebuilt) {
                            Ok(done) => done,
                            Err(error) => {
                                failed = Some(error);
                                return false;
                            }
                        }
                    } else {
                        rebuilt
                    };
                    memo.insert(t, done);
                    values[out] = done;
                }
            }
            true
        });
        failed.map_or(Ok(values[0]), Err)
    }
}

impl Ck<'_, '_> {
    /// Inspect a constructor expectation without erasing inference-variable
    /// identities in its arguments (including opaque return occurrences).
    pub(crate) fn expected_shape(&self, ty: Ty) -> Ty {
        let pool = self.pool();

        self.infer.shallow(pool, ty)
    }

    /// A type with its inference variables resolved.
    pub(crate) fn resolved(&self, t: Ty) -> Ty {
        self.infer.resolve(self.pool(), t)
    }

    /// The template's `T` when the body is a template's method and `tr`
    /// is `Structure` or the template's own trait
    /// (`annot.template.qualified-self`).
    pub(crate) fn template_self(&mut self, tr: DefId) -> Option<Ty> {
        let item = self.b.body_mut().item;
        let ItemData::Method { owner, .. } = &self.cx.lookup.item(item)?.data else {
            return None;
        };
        let ItemData::Impl {
            trait_,
            self_ty,
            kind:
                hd_resolve::ImplKind::Template
                | hd_resolve::ImplKind::TupleTemplate
                | hd_resolve::ImplKind::UnionTemplate,
            ..
        } = &self.cx.lookup.item(*owner)?.data
        else {
            return None;
        };
        (tr == *trait_ || tr == self.cx.names.known.structure).then_some(*self_ty)
    }

    /// The impl choice of a trait method call: the evidence of `tref`, or,
    /// when that waits for inference, [`PENDING_CHOICE`] and a pending
    /// call goal that learns the trait's arguments once the receiver is
    /// known.
    pub(crate) fn call_choice(
        &mut self,
        tref: TraitRef,
        method: DefId,
        n: NodeRef<'_>,
        value: Option<Ref>,
    ) -> StageResult<(ChoiceKind, u32)> {
        let before = self.pending.len();
        let ev = match value {
            Some(value) => self.require_value_bound(tref, n, Code::UnsatisfiedTraitBound, value)?,
            None => self.require_ref(tref, n)?,
        };
        if let Some(p) = self.pending.get_mut(before) {
            p.kind = crate::body::Waiting::Call { method };
            return Ok(PENDING_CHOICE);
        }
        Ok(self.choice_of(ev.as_ref()))
    }

    /// The callee choice a solver answer names (`crates/hd_tir/DESIGN.md`,
    /// "callee record").
    pub(crate) fn choice_of(&self, ev: Option<&Evidence>) -> (ChoiceKind, u32) {
        match ev {
            Some(Evidence::Impl { row, .. }) => {
                let def = self
                    .cx
                    .impl_table(row.module)
                    .map_or(DefId::NONE, |t| t.def[row.row as usize]);
                (ChoiceKind::Impl, def.raw())
            }
            Some(Evidence::Bound { index, .. }) => (ChoiceKind::Bound, u32::from(*index)),
            Some(Evidence::TraitValue { trait_ }) => (ChoiceKind::TraitValue, trait_.raw()),
            // The compiler-supplied implementation plus one. The solver
            // obtained this evidence for the callee's trait (invariant 13).
            Some(Evidence::Builtin(b)) => (ChoiceKind::Builtin, 1 + *b as u32),
            _ => (ChoiceKind::Builtin, 0),
        }
    }
}

impl Ck<'_, '_> {
    /// Whether `def` is a test registration function: `it`, `it_each`,
    /// `it_prop` or `it_prop_with` (`module.testing.direct-call`).
    pub(crate) fn is_registration_fn(&self, def: DefId) -> bool {
        crate::tests::case_runner(self.cx.names.known, def).is_some()
            || self
                .cx
                .lookup
                .item(def)
                .and_then(hd_resolve::Item::intrinsic)
                .is_some_and(|k| self.cx.names.text(k) == "test_case")
    }

    /// `module.testing.reg.body-closure-result.reference-values`: the body closure of a
    /// registration call that writes no result type returns `void`, or
    /// `Result[void, dyn Error]` when it uses `?`
    /// (`expr.try.test.with-try.reference-values`, `expr.try.test.without-try`). The body
    /// is the final parameter, given by name, as a trailing block or last
    /// in position.
    /// Reports a test case's `timeout`, a `Duration?` value, to the
    /// runner: std's `case_timeout` when it holds a duration
    /// (`std-testing.runner.timeout`), nothing for `.None`.
    pub(crate) fn report_timeout(&mut self, timeout: Ref, n: NodeRef<'_>) {
        let pool = self.pool();
        let duration = (pool.sole_arg(
            crate::tests::timeout_ty(self.cx),
            self.cx.names.known.option,
        ))
        .unwrap_or(Ty::POISON);
        let some = self.b.open_block();
        let d = self
            .b
            .payload(timeout, (1, 0), ReadMode::Use, duration, n.index());
        let c = Callee::Item {
            def: self.cx.names.known.case_timeout,
            targs: TyList::EMPTY,
        };
        self.b.call(&c, &[d], Providers::None, Ty::VOID, n.index());
        let some = self.b.close_block(some, None, Ty::VOID, n.index());
        let none = self.b.open_block();
        let none = self.b.close_block(none, None, Ty::VOID, n.index());
        let rec = self.b.refs_record(&[Ref(1), some, none]);
        self.b
            .emit(Tag::SwitchTag, timeout.0, rec, Ty::VOID, n.index());
    }

    fn registration_body_result(
        &mut self,
        params: &[(Symbol, Ty)],
        args: &Args<'_>,
    ) -> StageResult<()> {
        let Some((pname, pty)) = params.last() else {
            return Ok(());
        };
        let pname = self.cx.names.text(*pname).to_owned();
        let body = args
            .named
            .iter()
            .find(|(name, _)| *name == pname)
            .map(|(_, e)| *e)
            .or_else(|| args.positional.get(params.len() - 1).copied());
        let Some(body) = body.filter(|b| b.kind() == SyntaxKind::ClosureExpr) else {
            return Ok(());
        };
        let written = body
            .children()
            .any(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow);
        if written {
            return Ok(());
        }
        let want = crate::tests::case_result(self.cx, crate::tests::has_try(body));
        let pool = self.pool();
        let pt = self.normalize_deep(*pty)?;
        if let TyData::Fn { result, .. } = pool.get(self.resolved(pt)) {
            let _ = self.infer.unify(pool, result, want);
        }
        Ok(())
    }
}

/// A `race!` call written with no task: no argument at all, or the
/// task list passed by name as an empty list literal
/// (`req.combinator.race-empty`, `.race-empty-literal`).
fn race_has_no_tasks(args: &Args<'_>) -> bool {
    if args.spread.is_some() || !args.positional.is_empty() || args.trailing.is_some() {
        return false;
    }
    match args.named.as_slice() {
        [] => true,
        [(name, e)] => {
            name == "tasks" && e.kind() == SyntaxKind::ListExpr && e.children().next().is_none()
        }
        _ => false,
    }
}

/// `f!(..)`'s callee `f` and the bang; any other callee as it is, with
/// the bang it already carries.
fn bang_callee(callee: NodeRef<'_>, bang: bool) -> (NodeRef<'_>, bool) {
    if callee.kind() == SyntaxKind::SuspendExpr {
        let [inner] = callee.parts();
        (inner, true)
    } else {
        (callee, bang)
    }
}

/// Why a method is unavailable on a trait value when its result is
/// `impl Trait` or it needs a static call (`trait.dyn.member.*`); the
/// `Self` and receiver tests stay at the sites.
pub(crate) fn dyn_unavailable(
    pool: hd_types::Types<'_>,
    name: &str,
    sig: &FnSig,
    ret: Ty,
) -> Option<String> {
    if pool.has_opaque(ret) {
        Some(format!(
            "`{name}` returns `impl Trait`, which is unavailable on a trait value; use a generic bound instead"
        ))
    } else if sig.needs_static_call() {
        Some(dyn_type_param_message(name, sig))
    } else {
        None
    }
}

/// The error at a call of a method with its own type parameter through a
/// trait value (`trait.dyn.type-param.hint`).
pub(crate) fn dyn_type_param_message(name: &str, sig: &FnSig) -> String {
    if !sig.has_own_params() {
        // `trait.dyn.member.where`
        return format!(
            "`{name}` has a `where` bound on the trait's parameters, which a trait value cannot check, so it is unavailable on a trait value; call it on a type that implements the trait, or through a generic bound"
        );
    }
    format!(
        "`{name}` has a type or row parameter of its own, which is unavailable on a trait value; use a generic bound on the caller, or give the method a parameter typed `&dyn Trait` or `*dyn Trait`"
    )
}
