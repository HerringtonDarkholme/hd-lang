//! Which trait declares an associated type (`crates/hd_check/DESIGN.md` (trait solver) §4.1): a
//! projection and a binding name the declaring trait's item, which a trait
//! may reach through its supertraits (trait.assoc.projection,
//! trait.binding.name-reach). Header lowering and the body checker both
//! read traits through these, each with its own view of the declarations.

use hd_base::HashSet;

use hd_base::DefId;
use hd_diag::Code;
use hd_types::{ParamRef, Ty, TyData, TyList, Types};

use crate::iface::{Names, show_ty};

/// How the two callers see traits: each trait's direct supertraits, as
/// trait-value types over its `Self` (parameter 0) and its parameters, and
/// the items a trait itself declares as associated types.
pub trait TraitView {
    fn supers(&self, trait_: DefId) -> Vec<Ty>;
    fn own_assoc(&self, trait_: DefId, name: &str) -> Option<DefId>;
    fn own_assocs(&self, trait_: DefId) -> Vec<DefId>;
}

/// Every associated type `trait_` declares or reaches through its
/// supertraits.
#[must_use]
pub fn reached_assocs(pool: Types<'_>, view: &dyn TraitView, trait_: DefId) -> Vec<DefId> {
    let mut out = Vec::new();
    let mut seen = HashSet::default();
    let mut todo = vec![trait_];
    while let Some(t) = todo.pop() {
        if !seen.insert(t) {
            continue;
        }
        out.extend(view.own_assocs(t));
        for s in view.supers(t) {
            if let TyData::TraitValue { def, .. } = pool.get(s) {
                todo.push(def);
            }
        }
    }
    out
}

/// The declarations of the associated type `name` that `trait_[args]`
/// declares or reaches through its supertraits: each declaring trait at
/// its arguments, `Self` read as `self_ty` (kept when `None`), and the
/// associated item. Arguments left implicit (`Self::X` in a trait) stay
/// implicit. A declaration reached twice, as through a diamond, is listed
/// once.
#[must_use]
pub fn assoc_decls(
    pool: Types<'_>,
    view: &dyn TraitView,
    trait_: DefId,
    args: TyList,
    self_ty: Option<Ty>,
    name: &str,
) -> Vec<(DefId, TyList, DefId)> {
    let mut out: Vec<(DefId, TyList, DefId)> = Vec::new();
    let mut seen = HashSet::default();
    let mut todo = vec![(trait_, args)];
    while let Some((t, a)) = todo.pop() {
        if !seen.insert((t, a)) {
            continue;
        }
        if let Some(d) = view.own_assoc(t, name) {
            if !out.iter().any(|x| x.2 == d) {
                out.push((t, a, d));
            }
            continue;
        }
        let known = pool.list_items(a);
        for s in view.supers(t).into_iter().rev() {
            let s = pool.subst_trait_params(s, t, self_ty, known);
            if let TyData::TraitValue { def, args, .. } = pool.get(s) {
                todo.push((def, args));
            }
        }
    }
    out
}

/// Why a written binding is wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Its name reaches no associated type (`unknown-associated-type`).
    Unknown,
    /// Its name reaches two (`ambiguous-associated-type`).
    Ambiguous,
    /// It binds an associated type that an earlier binding of the same
    /// bound binds (`duplicate-associated-binding`).
    Duplicate,
}

/// A written binding that is wrong.
pub struct BadBinding {
    pub name: String,
    pub fault: Fault,
}

impl BadBinding {
    /// The error for this binding in a use of the trait `trait_name`.
    #[must_use]
    pub fn diagnostic(&self, trait_name: &str) -> (Code, String) {
        let (code, how) = match self.fault {
            Fault::Unknown => (
                Code::UnknownAssociatedType,
                "reaches no associated type named",
            ),
            Fault::Ambiguous => (
                Code::AmbiguousAssociatedType,
                "reaches two associated types named",
            ),
            Fault::Duplicate => (
                Code::DuplicateAssociatedBinding,
                "binds twice the type named",
            ),
        };
        (code, format!("`{trait_name}` {how} `{}`", self.name))
    }
}

/// The written bindings of `trait_[args]`, each keyed by the associated
/// type its name reaches (trait.binding.name-reach), the first of an
/// associated type kept (trait.binding.once). After a bad name, every
/// associated type left unbound is bound to poison, so the uses of its
/// projections report nothing more.
#[must_use]
pub fn resolve_bindings(
    pool: Types<'_>,
    view: &dyn TraitView,
    (trait_, args, self_ty): (DefId, TyList, Option<Ty>),
    written: Vec<(String, Ty)>,
) -> (Vec<(DefId, Ty)>, Vec<BadBinding>) {
    let mut bindings: Vec<(DefId, Ty)> = Vec::new();
    let mut bad = Vec::new();
    for (name, t) in written {
        match assoc_decls(pool, view, trait_, args, self_ty, &name)[..] {
            [(_, _, assoc)] if bindings.iter().any(|(x, _)| *x == assoc) => bad.push(BadBinding {
                name,
                fault: Fault::Duplicate,
            }),
            [(_, _, assoc)] => bindings.push((assoc, t)),
            ref decls => bad.push(BadBinding {
                name,
                fault: if decls.is_empty() {
                    Fault::Unknown
                } else {
                    Fault::Ambiguous
                },
            }),
        }
    }
    if bad.iter().any(|b| b.fault != Fault::Duplicate) {
        for a in reached_assocs(pool, view, trait_) {
            if !bindings.iter().any(|(x, _)| *x == a) {
                bindings.push((a, Ty::POISON));
            }
        }
    }
    (bindings, bad)
}

/// An associated type that a bound fixes, the arguments of the trait
/// that declares it (`Add[T]::Out` and `Add[Complex[T]]::Out` are two
/// projections, `trait.binding.once`), the type it gets, and a flag: for
/// [`super_fixed`] whether the type names a `Self` on the way, for
/// [`bound_clashes`] whether the binding is written.
type Fixed = (DefId, TyList, Ty, bool);

/// The arguments of the trait that declares `assoc`, reached from
/// `trait_[args]` through supertraits with `Self` read as `self_ty`: the
/// trait reference of the projection a binding of `assoc` fixes. `args`
/// itself when no trait on the way declares it.
fn declaring_args(
    pool: Types<'_>,
    view: &dyn TraitView,
    (trait_, args, self_ty): (DefId, TyList, Option<Ty>),
    assoc: DefId,
) -> TyList {
    let mut seen = HashSet::default();
    let mut todo = vec![(trait_, args)];
    while let Some((t, a)) = todo.pop() {
        if !seen.insert((t, a)) {
            continue;
        }
        if view.own_assocs(t).contains(&assoc) {
            return a;
        }
        let known = pool.list_items(a);
        for s in view.supers(t).into_iter().rev() {
            let s = pool.subst_trait_params(s, t, self_ty, known);
            if let TyData::TraitValue { def, args, .. } = pool.get(s) {
                todo.push((def, args));
            }
        }
    }
    args
}

/// The bindings the supertrait lists above `trait_[args]` fix, each with
/// whether it names the `Self` of a trait on the way (trait.binding.super.meaning).
fn super_fixed(
    pool: Types<'_>,
    view: &dyn TraitView,
    (trait_, args, self_ty): (DefId, TyList, Option<Ty>),
) -> Vec<Fixed> {
    let mut out: Vec<Fixed> = Vec::new();
    let mut seen: HashSet<(DefId, TyList)> = HashSet::default();
    let mut todo = vec![(trait_, args)];
    while let Some((tr, a)) = todo.pop() {
        if !seen.insert((tr, a)) {
            continue;
        }
        let known = pool.list_items(a);
        for s in view.supers(tr) {
            let s = pool.subst_trait_params(s, tr, self_ty, known);
            let TyData::TraitValue {
                def: sd,
                args: sa,
                bindings: sb,
            } = pool.get(s)
            else {
                continue;
            };
            for (assoc, b) in sb {
                // `Self` of a trait on the way is parameter 0 of its owner.
                let names_self = std::cell::Cell::new(false);
                let _ = pool.subst(b, &|p: ParamRef| {
                    if p.index == 0 && seen.iter().any(|x| x.0 == p.owner) {
                        names_self.set(true);
                    }
                    None
                });
                let at = declaring_args(pool, view, (sd, sa, self_ty), assoc);
                if !out.iter().any(|x| (x.0, x.1) == (assoc, at)) {
                    out.push((assoc, at, b, names_self.get()));
                }
            }
            todo.push((sd, sa));
        }
    }
    out
}

/// A `dyn` type with the bindings its trait's supertrait lists fix added
/// (trait.binding.super.meaning): every implementation of the trait binds
/// them so, so `dyn PriceFeed` under `PriceFeed < Feed[Item = i32]` is
/// `dyn PriceFeed[Item = i32]` (trait.dyn.binding.identity). A binding
/// that names `Self` is not one a value can carry, and stays a projection.
#[must_use]
pub fn with_super_bindings(pool: Types<'_>, view: &dyn TraitView, t: Ty) -> Ty {
    let TyData::TraitValue {
        def,
        args,
        mut bindings,
    } = pool.get(t)
    else {
        return t;
    };
    for (assoc, _, b, names_self) in super_fixed(pool, view, (def, args, None)) {
        if !names_self && !bindings.iter().any(|(x, _)| *x == assoc) {
            bindings.push((assoc, b));
        }
    }
    pool.intern_ty(&TyData::TraitValue {
        def,
        args,
        bindings,
    })
}

/// The associated types a trait value type leaves unbound: those of its
/// trait and its supertraits that neither it nor a supertrait list binds
/// (trait.dyn.binding.complete.reference-values, req.key.binding.complete). A binding that
/// names `Self` still fixes its type.
#[must_use]
pub fn unbound_assocs(pool: Types<'_>, view: &dyn TraitView, t: Ty) -> Vec<DefId> {
    let TyData::TraitValue {
        def,
        args,
        bindings,
    } = pool.get(t)
    else {
        return Vec::new();
    };
    let fixed = super_fixed(pool, view, (def, args, None));
    reached_assocs(pool, view, def)
        .into_iter()
        .filter(|a| !bindings.iter().any(|(x, _)| x == a) && !fixed.iter().any(|f| f.0 == *a))
        .collect()
}

/// The error for a trait value type that leaves associated types unbound,
/// or `None` when it binds them all.
#[must_use]
pub fn incomplete_message(names: &Names<'_>, view: &dyn TraitView, t: Ty) -> Option<String> {
    let unbound = unbound_assocs(names.pool.types(), view, t);
    if unbound.is_empty() {
        return None;
    }
    let list: Vec<&str> = unbound.iter().map(|a| names.display_name(*a)).collect();
    Some(format!(
        "`{}` leaves `{}` unbound, so it is not a valid `dyn` type",
        show_ty(names, t),
        list.join("`, `")
    ))
}

/// One associated type that two bounds of a list fix, in a generic
/// parameter's bounds or a trait's supertrait list.
pub struct BoundClash {
    pub assoc: DefId,
    /// The two bounds' traits, in list order, and the types they give it.
    pub first: (DefId, Ty),
    pub second: (DefId, Ty),
    /// Both bindings are written (`trait.binding.once.error`); otherwise
    /// two supertrait paths bind it to different types
    /// (`trait.binding.super.conflict`).
    pub written: bool,
}

/// The associated types that two bounds of one list both fix, `self_ty`
/// being the bounded type (`Self` of a trait for its supertrait list). A
/// written binding repeated in another bound is a clash even when it
/// names the same type; bindings that arrive through supertraits merge
/// when they name the same type and clash when they do not
/// (`trait.binding.once.elaborated`, `trait.binding.super.merge`).
#[must_use]
pub fn bound_clashes(
    pool: Types<'_>,
    view: &dyn TraitView,
    self_ty: Ty,
    bounds: &[Ty],
) -> Vec<BoundClash> {
    let mut out: Vec<BoundClash> = Vec::new();
    let fixed: Vec<(DefId, Vec<Fixed>)> = bounds
        .iter()
        .filter_map(|b| {
            let TyData::TraitValue {
                def,
                args,
                bindings,
            } = pool.get(*b)
            else {
                return None;
            };
            let mut all: Vec<Fixed> = bindings
                .into_iter()
                .map(|(a, t)| {
                    let at = declaring_args(pool, view, (def, args, Some(self_ty)), a);
                    (a, at, t, true)
                })
                .collect();
            let supers = super_fixed(pool, view, (def, args, Some(self_ty)));
            // A binding written in the bound against one its own
            // supertraits fix (`trait.binding.super.conflict.bound`).
            for &(a, at, t, _) in &all {
                if let Some(&(_, _, st, _)) = supers.iter().find(|x| (x.0, x.1) == (a, at))
                    && t != st
                    && !pool.has_poison(t)
                    && !pool.has_poison(st)
                    && !out.iter().any(|c| c.assoc == a)
                {
                    out.push(BoundClash {
                        assoc: a,
                        first: (def, t),
                        second: (def, st),
                        written: false,
                    });
                }
            }
            for (a, at, t, _) in supers {
                if !all.iter().any(|x| (x.0, x.1) == (a, at)) {
                    all.push((a, at, t, false));
                }
            }
            Some((def, all))
        })
        .collect();
    for (i, (d1, f1)) in fixed.iter().enumerate() {
        for (d2, f2) in &fixed[i + 1..] {
            for &(assoc, at, t1, w1) in f1 {
                let Some(&(_, _, t2, w2)) = f2.iter().find(|x| (x.0, x.1) == (assoc, at)) else {
                    continue;
                };
                let same = t1 == t2;
                if pool.has_poison(t1)
                    || pool.has_poison(t2)
                    || (same && !(w1 && w2))
                    || out.iter().any(|c| c.assoc == assoc)
                {
                    continue;
                }
                out.push(BoundClash {
                    assoc,
                    first: (*d1, t1),
                    second: (*d2, t2),
                    written: w1 && w2,
                });
            }
        }
    }
    out
}

/// The error for a [`BoundClash`], naming both bounds.
#[must_use]
pub fn clash_message(names: &Names<'_>, c: &BoundClash) -> String {
    let name = names.display_name(c.assoc);
    let (a, b) = (
        names.display_name(c.first.0),
        names.display_name(c.second.0),
    );
    if !c.written && c.first.0 == c.second.0 {
        format!(
            "`{name}` is bound to `{}` in `{a}`, whose supertraits fix it to `{}`",
            show_ty(names, c.first.1),
            show_ty(names, c.second.1)
        )
    } else if c.written {
        format!("`{name}` is bound in both `{a}` and `{b}`, and a projection is bound once")
    } else {
        format!(
            "`{name}` is `{}` through `{a}` and `{}` through `{b}`",
            show_ty(names, c.first.1),
            show_ty(names, c.second.1)
        )
    }
}

/// Traits as a body sees them: through its module's items and the
/// interfaces it reads.
pub struct LookupView<'a> {
    pub lookup: &'a crate::Lookup<'a>,
    pub names: &'a crate::Names<'a>,
}

impl TraitView for LookupView<'_> {
    fn supers(&self, trait_: DefId) -> Vec<Ty> {
        match self.lookup.item(trait_).map(|i| &i.data) {
            Some(crate::ItemData::Trait(t)) => t.supers.clone(),
            _ => Vec::new(),
        }
    }
    fn own_assoc(&self, trait_: DefId, name: &str) -> Option<DefId> {
        match self.lookup.item(trait_).map(|i| &i.data) {
            Some(crate::ItemData::Trait(t)) => t
                .assoc
                .iter()
                .find(|(s, _)| self.names.text(*s) == name)
                .map(|(_, d)| *d),
            _ => None,
        }
    }
    fn own_assocs(&self, trait_: DefId) -> Vec<DefId> {
        match self.lookup.item(trait_).map(|i| &i.data) {
            Some(crate::ItemData::Trait(t)) => t.assoc.iter().map(|(_, d)| *d).collect(),
            _ => Vec::new(),
        }
    }
}
