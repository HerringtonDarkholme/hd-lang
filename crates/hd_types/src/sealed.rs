//! Compiler-supplied impls (`crates/hd_check/DESIGN.md` (trait solver) §3.9): one function answers
//! each sealed trait the compiler implements from the type's form, as the
//! rows of one `match`. The rows read no impl table, so their answers
//! depend on no impl universe; they read only the declarations a
//! [`Declarations`] gives, which are the same in every context of a run.
//!
//! `Num`, `Integer` and `Float` are not rows here: std writes their one
//! impl per primitive (`lib/std/num.hd`), with the bodies of `zero`, `one`
//! and `from_i64`, so the impl tables answer them like any trait.

use crate::{ANON_SUM, AdtId};
use hd_base::{DefId, HashMap, HashSet, InferVar};

use crate::pool::{Prim, Ty, TyData, TyList, Types};
use crate::solver::{BuiltinImpl, FailReason};

/// The sealed traits the rows answer, by `DefId` (`DefId::NONE` for one
/// the run's std does not declare).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SealedTraits {
    pub any: DefId,
    pub any_val: DefId,
    pub any_ref: DefId,
    pub inspectable: DefId,
    pub tuple: DefId,
    /// `Fn[I, O, $R]`, implemented by every plain function type with
    /// matching inputs, output and row.
    pub fn_trait: DefId,
    /// `FnMut[I, O, $R]`, `Fn`'s supertrait, implemented by the same types.
    pub fn_mut_trait: DefId,
    pub structure: DefId,
    pub union_type: DefId,
    /// The `'static` bound (`ref.generic.static`), which a type meets
    /// when it holds no local reference.
    pub static_bound: DefId,
    /// The `Copy` marker (`ref.copy.marker`), which a type meets when no
    /// part of it held by value is a `&mut`, a type declared `!Copy`, or a
    /// type parameter without the bound.
    pub copy: DefId,
    /// Written `Clone` implementations decide first. With no matching
    /// head, the solver tries a copy and then the nominal member proof
    /// (`ref.clone.auto`). Neither fallback is a table row here.
    pub clone: DefId,
    /// `List` and `Map`, values with no identity (`types.coll.no-identity`),
    /// so `AnyVal` types.
    pub list: DefId,
    pub map: DefId,
    /// A suspension has identity regardless of its compiler-seeded declaration.
    pub suspend: DefId,
    /// `Marker` (`module.marker.definition`): a trait that names it as a
    /// supertrait is a marker, which the structural walk answers.
    pub marker: DefId,
    /// `Send`, `Sync` and `Wire` (`module.marker.std`,
    /// `module.marker.sync`), answered from the type's parts
    /// (`module.marker.structural`).
    pub send: DefId,
    pub sync: DefId,
    pub wire: DefId,
    /// `Remote` (`module.remote.std`): a counted trait value of a trait
    /// that extends it is `Wire` (`module.marker.table.remote`).
    pub remote: DefId,
    /// `std.rt.memory.Ptr`, the address of a value of its type argument
    /// (`module.rt.ptr.type`): a marker counts that value as held
    /// (`module.marker.address`), so a type that keeps values behind a
    /// `Ptr` field, `std.rt.memory.Buffer` among them, holds them too.
    pub ptr: DefId,
}

impl Default for SealedTraits {
    fn default() -> Self {
        SealedTraits {
            any: DefId::NONE,
            any_val: DefId::NONE,
            any_ref: DefId::NONE,
            inspectable: DefId::NONE,
            tuple: DefId::NONE,
            fn_trait: DefId::NONE,
            fn_mut_trait: DefId::NONE,
            structure: DefId::NONE,
            union_type: DefId::NONE,
            static_bound: DefId::NONE,
            copy: DefId::NONE,
            clone: DefId::NONE,
            list: DefId::NONE,
            map: DefId::NONE,
            suspend: DefId::NONE,
            marker: DefId::NONE,
            send: DefId::NONE,
            sync: DefId::NONE,
            wire: DefId::NONE,
            remote: DefId::NONE,
            ptr: DefId::NONE,
        }
    }
}

impl SealedTraits {
    /// Whether a row of this module answers goals on `trait_`.
    #[must_use]
    pub fn supplies(&self, trait_: DefId) -> bool {
        trait_ != DefId::NONE && self.supplied().contains(&trait_)
    }

    /// Whether a goal on `trait_` may hold with no impl row: a row of this
    /// module answers it ([`Self::supplies`]), or it is `Clone`, which
    /// also has copy and structural fallbacks (`ref.clone.auto`).
    #[must_use]
    pub fn answers_without_rows(&self, trait_: DefId) -> bool {
        self.supplies(trait_) || (trait_ != DefId::NONE && trait_ == self.clone)
    }

    /// The traits a goal may hold on with no impl row
    /// ([`Self::answers_without_rows`]); `DefId::NONE` for one std does
    /// not declare.
    pub fn rowless(&self) -> impl Iterator<Item = DefId> {
        self.supplied().into_iter().chain([self.clone])
    }

    /// The traits a row of this module answers goals on
    /// ([`Self::supplies`]); `DefId::NONE` for one std does not declare.
    #[must_use]
    pub fn supplied(&self) -> [DefId; 16] {
        [
            self.any,
            self.any_val,
            self.any_ref,
            self.inspectable,
            self.tuple,
            self.fn_trait,
            self.fn_mut_trait,
            self.structure,
            self.union_type,
            self.static_bound,
            self.copy,
            self.send,
            self.sync,
            self.wire,
            self.marker,
            self.remote,
        ]
    }

    /// The parts walk of marker `trait_`: a std marker's own, else a
    /// library marker's.
    #[must_use]
    pub(crate) fn walk_of(&self, trait_: DefId) -> Walk {
        if trait_ == self.send {
            Walk::Send
        } else if trait_ == self.sync {
            Walk::Sync
        } else if trait_ == self.wire {
            Walk::Wire
        } else {
            Walk::Library(trait_)
        }
    }

    /// Whether `trait_` is a marker: it names `Marker` among its direct
    /// supertraits (`module.marker.definition`).
    #[must_use]
    pub fn is_marker(&self, decls: &dyn Declarations, pool: Types<'_>, trait_: DefId) -> bool {
        self.marker != DefId::NONE
            && decls.supertraits(trait_).iter().any(
                |&t| matches!(pool.get(t), TyData::TraitValue { def, .. } if def == self.marker),
            )
    }
}

/// What a nominal type's declaration is, as the rows read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeDecl {
    /// A std type the compiler declares (`List`, `Map`, `Suspend`), or no
    /// type declaration.
    Builtin,
    /// A `struct`: a value type (`types.value.struct`).
    Struct,
    Enum,
    /// A newtype and its base type, over the newtype's own parameters.
    Newtype(Ty),
}

/// The declarations the rows and the trait-value rows (§9.3) read.
pub trait Declarations {
    fn sealed(&self) -> &SealedTraits;
    fn type_decl(&self, def: DefId) -> TypeDecl;
    /// A trait's direct supertraits, as trait value types over the trait's
    /// parameters (`Self` is parameter 0).
    fn supertraits(&self, trait_: DefId) -> &[Ty];
    /// Whether the trait itself declares a member that cannot work through
    /// a `dyn` value, so a `dyn` type does not satisfy a bound on it
    /// (`trait.dyn.member.unavailable`, `trait.dyn.bound.reference`).
    fn has_unavailable_member(&self, trait_: DefId) -> bool;
    /// Member availability through a trait value reference.
    fn has_unavailable_reference_member(&self, trait_: DefId, _mutable: bool) -> bool {
        self.has_unavailable_member(trait_)
    }
    /// Whether a declaration is local to a block suite, which is never
    /// inspectable (`trait.inspectable.not.local`).
    fn is_local(&self, def: DefId) -> bool;
    /// Whether argument `index` of the declaration `def` fills a const
    /// parameter (`types.generic.const.parameter`): a value, not a type.
    fn is_const_slot(&self, _def: DefId, _index: usize) -> bool {
        false
    }
    /// What the `Copy` row reads of a nominal type (`ref.copy.structure`).
    /// The checker's answers [`CopyDecl::Copies`] for a declaration the
    /// value rule rejects (`hd_check::value::SolverDecls`): an instance's
    /// members may grow without end (#2013), and the declaration is
    /// reported. Codegen never meets one.
    fn copy_decl(&self, def: DefId) -> CopyDecl;
    /// The nominal declaration opts out or owns a Drop hook.
    fn excludes_auto_clone(&self, _def: DefId) -> bool {
        false
    }
    /// Whether trait `trait_`'s `Self` is `Copy`: the trait is `Copy` or
    /// has it among its supertraits (`ref.copy.trait.explicit`).
    fn trait_requires_copy(&self, trait_: DefId) -> bool;
}

/// A nominal type's part in the `Copy` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyDecl {
    /// No members the row reads: a std type with no declaration, or a
    /// declaration that holds itself, which the checker reports.
    Copies,
    /// Declared `impl !Copy` (`ref.copy.opt-out`), with its members, which
    /// a marker still reads (`module.marker.not-copy`).
    NotCopy(Vec<Ty>),
    /// The types of its fields and payloads, over its own parameters.
    Members(Vec<Ty>),
}

/// A row's answer: it holds when every subgoal does (each on the same
/// trait, one level deeper), or it fails, or it waits for inference.
/// `Send`'s row also has subgoals on `Sync`: a shared reference is `Send`
/// when its referent is `Send` and `Sync` (`module.marker.table.shared-sync`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Holds(BuiltinImpl, Vec<Ty>),
    HoldsWithSync(BuiltinImpl, Vec<Ty>, Vec<Ty>),
    Fails(FailReason),
    Stalled(InferVar),
}

/// The sealed category of a type's form (`types.sealed.exactly-one`).
enum Category {
    Val,
    Ref,
    /// A newtype has its base type's category (`types.sealed.newtype`).
    Base(Ty),
    None,
}

fn category(pool: Types<'_>, decls: &dyn Declarations, t: Ty) -> Category {
    match pool.get(t) {
        TyData::Prim(_)
        | TyData::Fn { .. }
        | TyData::Closure { .. }
        | TyData::Adt(ANON_SUM | AdtId::Product { .. }, _) => Category::Val,
        // A reference has identity: what it refers to (ref.type.any-ref).
        TyData::TraitValue { .. } | TyData::Ref { .. } => Category::Ref,
        // A collection is a value with no identity (`types.coll.no-identity`).
        TyData::Adt(AdtId::Declared(def), _)
            if def != DefId::NONE && (def == decls.sealed().list || def == decls.sealed().map) =>
        {
            Category::Val
        }
        TyData::Adt(AdtId::Declared(def), _)
            if def != DefId::NONE && def == decls.sealed().suspend =>
        {
            Category::Ref
        }
        TyData::Adt(AdtId::Declared(def), args) => match decls.type_decl(def) {
            TypeDecl::Enum | TypeDecl::Struct => Category::Val,
            TypeDecl::Builtin => Category::Ref,
            TypeDecl::Newtype(base) => {
                let items = pool.list_items(args);
                Category::Base(pool.subst_owner(base, def, items))
            }
        },
        _ => Category::None,
    }
}

/// The subgoal an inspectable type's argument adds (`trait.inspectable.*`):
/// the argument itself, except that a trait value type counts as an
/// argument only (`trait.inspectable.counted-reference-type`) and adds just its
/// local reference arguments, its lifetimes among them, which fail
/// (`trait.inspectable.not.local-reference`).
fn argument(pool: Types<'_>, t: Ty, out: &mut Vec<Ty>) {
    let inner = t;
    if let TyData::TraitValue { args, bindings, .. } = pool.get(inner) {
        let local = |a: &Ty| matches!(pool.get(*a), TyData::Ref { counted: false, .. });
        out.extend(pool.list_items(args).iter().copied().filter(local));
        out.extend(bindings.iter().map(|&(_, b)| b).filter(local));
    } else {
        out.push(t);
    }
}

/// The row of `self_ty: trait_` (§3.9), or `None` when no row answers
/// `trait_`. `self_ty` is not poison, and an environment clause did not answer it: a parameter
/// or a projection gets nothing more here (`types.sealed.type-parameter`).
pub(crate) fn row(
    pool: Types<'_>,
    decls: &dyn Declarations,
    trait_: DefId,
    self_ty: Ty,
    copies: &mut CopyMemo,
) -> Option<Row> {
    let s = *decls.sealed();
    if !s.supplies(trait_) {
        return None;
    }
    let t = pool.get(self_ty);
    let holds = |b| Some(Row::Holds(b, Vec::new()));
    // `Any`: every value type, `never`, optionals (`types.any.all`).
    if trait_ == s.any {
        return holds(BuiltinImpl::Any);
    }
    // `Marker`: every type, so it constrains only the traits that extend
    // it (`trait.sealed.marker`).
    // `Remote` too (`trait.sealed.remote`).
    if trait_ == s.marker || trait_ == s.remote {
        return holds(BuiltinImpl::Marker);
    }
    if let TyData::Infer(v) = t {
        return Some(Row::Stalled(v));
    }
    if trait_ == s.static_bound {
        return Some(static_row(pool, self_ty));
    }
    if trait_ == s.copy {
        // An environment clause answers a parameter before this row; a
        // parameter it does not answer has no `Copy` bound. So it does
        // an opaque result, by its written bound alone: its hidden type's
        // copies do not leak (`ref.copy.opaque`).
        if matches!(t, TyData::Param(_) | TyData::Opaque { .. }) {
            return Some(Row::Fails(FailReason::NoImpl));
        }
        let mut subs = Vec::new();
        let walked = copy_parts(
            pool,
            decls,
            Walk::Copy,
            self_ty,
            (&mut subs, &mut Vec::new()),
            copies,
            &|_, _| None,
        );
        return Some(match walked {
            Ok(()) => Row::Holds(BuiltinImpl::Copy, subs),
            Err(r) => Row::Fails(r),
        });
    }
    // `Send`, `Sync` and `Wire` are answered beside their explicit
    // impls, as a library marker is (`module.marker.explicit.only`).
    if trait_ == s.send || trait_ == s.sync || trait_ == s.wire {
        return None;
    }
    // A variable stalled above, before the `'static` and `Copy` rows.
    if matches!(
        t,
        TyData::Param(_) | TyData::Opaque { .. } | TyData::Assoc { .. }
    ) {
        return Some(Row::Fails(FailReason::NoImpl));
    }
    if trait_ == s.any_val || trait_ == s.any_ref {
        let (b, want_ref) = if trait_ == s.any_ref {
            (BuiltinImpl::AnyRef, true)
        } else {
            (BuiltinImpl::AnyVal, false)
        };
        return Some(match category(pool, decls, self_ty) {
            Category::Val if !want_ref => Row::Holds(b, Vec::new()),
            Category::Ref if want_ref => Row::Holds(b, Vec::new()),
            Category::Base(base) => Row::Holds(b, vec![base]),
            // `never` implements neither (`types.sealed.never`).
            _ => Row::Fails(FailReason::WrongCategory),
        });
    }
    if trait_ == s.tuple {
        return Some(if matches!(t, TyData::Adt(AdtId::Product { .. }, _)) {
            Row::Holds(BuiltinImpl::Tuple, Vec::new())
        } else {
            Row::Fails(FailReason::NoImpl)
        });
    }
    if trait_ == s.union_type {
        return Some(if matches!(t, TyData::Adt(ANON_SUM, _)) {
            Row::Holds(BuiltinImpl::Union, Vec::new())
        } else {
            Row::Fails(FailReason::NoImpl)
        });
    }
    if trait_ == s.inspectable {
        let mut subs = Vec::new();
        let ok = match t {
            TyData::Prim(_) => true,
            // A counted reference; a local one, as a struct or enum's
            // lifetime argument is, holds a local reference and fails, so
            // an argument holding one at any depth fails as its own goal
            // (`trait.inspectable.not.local-reference`).
            TyData::Ref {
                inner,
                counted: true,
                ..
            } => {
                argument(pool, inner, &mut subs);
                true
            }
            // Elements are values, not arguments (`trait.inspectable.collections`);
            // a rest element is its list's argument (`annot.tuple.rest`).

            // A declaration applied to inspectable arguments, `Option`
            // included (`trait.inspectable.declared`, `.option`), unless it
            // is local to a block suite (`trait.inspectable.not.local`).
            TyData::Adt(AdtId::Declared(def), _) if decls.is_local(def) => false,
            // Only type arguments count: a const argument is part of the
            // type's identity, and a row argument (`req.row.param.data-owner`)
            // is a requirement row, not a value type.
            TyData::Adt(def, args) => {
                for (i, a) in pool.list_items(args).iter().enumerate() {
                    match def {
                        AdtId::Sum => subs.push(*a),
                        AdtId::Product { rest } => {
                            if rest && i + 1 == pool.list_items(args).len() {
                                argument(pool, *a, &mut subs);
                            } else {
                                subs.push(*a);
                            }
                        }
                        AdtId::Declared(def) => {
                            if !decls.is_const_slot(def, i)
                                && !matches!(pool.get(*a), TyData::Row(_))
                            {
                                argument(pool, *a, &mut subs);
                            }
                        }
                    }
                }
                true
            }
            // `never`, local references, function types and trait values
            // (whose own row is §9.3's) are not inspectable as values.
            _ => false,
        };
        return Some(if ok {
            Row::Holds(BuiltinImpl::Inspectable, subs)
        } else {
            Row::Fails(FailReason::NotInspectable { arg: self_ty })
        });
    }
    // `Structure`: a declared target has it only through a template
    // instance's environment (`annot.structure.generated`). A tuple type
    // has the compiler's (`annot.tuple.structure`): checking never asks it
    // at a concrete tuple, since `Structure` is named only inside a
    // template (`annot.structure.named-positions`), where a tuple
    // template's `T` is a parameter that the environment answers; codegen
    // asks it once a tuple template's instance is collected, and lowers
    // its methods per tuple type (`crates/hd_mono/DESIGN.md` §13.6).
    Some(match t {
        TyData::Adt(AdtId::Product { .. } | ANON_SUM, _) => {
            Row::Holds(BuiltinImpl::Structure, Vec::new())
        }
        _ => Row::Fails(FailReason::NoImpl),
    })
}

/// The answers of earlier parts walks. A type's answer is a function of
/// its interned content and the run's declarations alone, so an entry
/// stays valid for as long as the type's pool does (a body's,
/// `BodyMemo`). A marker's answer also reads which heads have an
/// explicit impl, which are the same in every context of a run.
#[derive(Default, Debug)]
pub(crate) struct CopyMemo {
    /// By walk and type id: `None` for a type that fails, else the
    /// parameters and variables left for the environment, in walk order.
    parts: HashMap<(Walk, Ty), Option<TyList>>,
    /// Each declaration's condition for a walk ([`declared`]).
    decls: HashMap<(Walk, DefId), Cond>,
}

/// What a declaration needs for a parts walk, over its own parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Cond {
    /// The parts left, each with the walk that asks it: parameters, and
    /// parts an explicit impl answers. `Send` asks a shared reference's
    /// referent's parts as `Sync` too.
    Holds(Vec<(Walk, Ty)>),
    Fails,
    /// A part an explicit impl answers grows past `TYPE_DEPTH` through a
    /// generic recursion (`types.limit.type-size.error`).
    TooLarge,
}

/// Declaration `def`'s condition for parts walk `walk`, judged once with
/// its parameters abstract (`module.marker.structural`, #2512); a use
/// instantiates it at its arguments. A declaration met again on the way,
/// itself or a mutual one, is assumed to hold, so the answer is the
/// greatest fixed point (`annot.bound.recursive`).
///
/// rustc takes an ADT's field types at the instance as its auto-trait
/// constituents (`instantiate_constituent_tys_for_auto_trait`) and an
/// auto-trait cycle as holding (`TraitPredicate::is_coinductive`), so
/// polymorphic recursion makes a deeper goal at each step until its
/// recursion limit (E0275). Here a node is a declaration over its own
/// parameters: a part `D2[A..]` takes `D2`'s parts at `A..`, and a
/// parameter of `D2` becomes a subterm of `A..`, so a node's parts are
/// finitely many. Only a part an explicit impl answers is instantiated
/// and may grow; it stops at `TYPE_DEPTH`.
///
/// One work stack, no native recursion. A node sends each new part to its
/// users once, so the cost is each node's parts once plus a substitution
/// per part and use: O(declarations x markers) per body memo, then
/// O(parameters) per use.
fn declared(
    pool: Types<'_>,
    decls: &dyn Declarations,
    walk: Walk,
    def: DefId,
    memo: &mut CopyMemo,
    explicit: &dyn Fn(Walk, Ty) -> Option<bool>,
) -> Cond {
    struct Node {
        def: DefId,
        cond: Cond,
        seen: HashSet<(Walk, Ty)>,
        users: Vec<(usize, TyList)>,
    }
    /// Ends node `n` and every node that uses it, transitively.
    fn stop(nodes: &mut [Node], n: usize, cond: &Cond) {
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            if matches!(nodes[x].cond, Cond::Holds(_)) {
                nodes[x].cond = cond.clone();
                stack.extend(nodes[x].users.iter().map(|&(u, _)| u));
            }
        }
    }
    if let Some(cond) = memo.decls.get(&(walk, def)) {
        return cond.clone();
    }
    let s = *decls.sealed();
    let (mut nodes, mut at) = (Vec::new(), HashMap::default());
    // Parts to walk, each a type over its node's declaration's parameters.
    let mut work: Vec<(usize, Walk, Ty)> = Vec::new();
    let open = |nodes: &mut Vec<Node>, work: &mut Vec<_>, w: Walk, d: DefId| {
        let n = nodes.len();
        let (cond, seen) = (Cond::Holds(Vec::new()), HashSet::default());
        nodes.push(Node {
            def: d,
            cond,
            seen,
            users: Vec::new(),
        });
        if let CopyDecl::Members(ms) | CopyDecl::NotCopy(ms) = decls.copy_decl(d) {
            work.extend(ms.into_iter().rev().map(|m| (n, w, m)));
        }
        n
    };
    at.insert((walk, def), open(&mut nodes, &mut work, walk, def));
    while let Some((n, w, t)) = work.pop() {
        if !matches!(nodes[n].cond, Cond::Holds(_)) || !nodes[n].seen.insert((w, t)) {
            continue;
        }
        crate::work::type_node();
        let data = pool.get(t);
        let (leaf, fails) = match explicit(w, t) {
            _ if pool.depth(t) > hd_base::limits::TYPE_DEPTH => (false, Some(Cond::TooLarge)),
            Some(true) => (true, None),
            Some(false) => (false, Some(Cond::Fails)),
            None => (matches!(data, TyData::Param(_) | TyData::Infer(_)), None),
        };
        let mut parts = Vec::new();
        let fails = fails.or_else(|| match data {
            _ if leaf => {
                if let Cond::Holds(left) = &mut nodes[n].cond {
                    left.push((w, t));
                }
                let d = nodes[n].def;
                let users = nodes[n].users.iter();
                work.extend(users.map(|&(u, args)| (u, w, instance(pool, t, d, args))));
                None
            }
            TyData::Adt(AdtId::Sum | AdtId::Product { .. }, args)
            | TyData::Closure { captures: args, .. } => {
                parts.extend_from_slice(pool.list_items(args));
                None
            }
            TyData::Adt(AdtId::Declared(d), args) => match decls.copy_decl(d) {
                // `Copy` copies a collection's buffer and a pointer's
                // address alone (`module.rt.ptr.copy`).
                CopyDecl::NotCopy(_) if w == Walk::Copy => Some(Cond::Fails),
                CopyDecl::Copies if w == Walk::Copy => None,
                CopyDecl::Copies if d == s.list || d == s.map => {
                    parts.extend_from_slice(pool.list_items(args));
                    (w == Walk::Sync).then_some(Cond::Fails)
                }
                CopyDecl::Copies => {
                    (decls.type_decl(d) == TypeDecl::Builtin).then_some(Cond::Fails)
                }
                CopyDecl::Members(_) | CopyDecl::NotCopy(_) => {
                    if d == s.ptr && w != Walk::Copy {
                        parts.extend_from_slice(pool.list_items(args));
                    }
                    // A finished declaration's condition, or the current
                    // one of an open node, which sends this one the rest.
                    let cond = memo.decls.get(&(w, d)).cloned().unwrap_or_else(|| {
                        let m = *at
                            .entry((w, d))
                            .or_insert_with(|| open(&mut nodes, &mut work, w, d));
                        nodes[m].users.push((n, args));
                        nodes[m].cond.clone()
                    });
                    match cond {
                        Cond::Holds(left) => {
                            let left = left.into_iter().rev();
                            work.extend(left.map(|(lw, l)| (n, lw, instance(pool, l, d, args))));
                            None
                        }
                        cond => Some(cond),
                    }
                }
            },
            // Only a `&mut` held by value blocks a copy.
            TyData::Ref {
                mutable, counted, ..
            } if w == Walk::Copy => (mutable && !counted).then_some(Cond::Fails),
            _ if w == Walk::Copy => None,
            // A shared reference is `Send` when its referent is `Send`
            // and `Sync` (`module.marker.table.shared-sync`).
            TyData::Ref {
                mutable: false,
                counted: false,
                inner,
                ..
            } if w == Walk::Send => {
                work.extend([(n, Walk::Send, inner), (n, Walk::Sync, inner)]);
                None
            }
            _ => (!marker_leaf(pool, decls, w, &data, &mut parts)).then_some(Cond::Fails),
        });
        work.extend(parts.into_iter().rev().map(|p| (n, w, p)));
        if let Some(cond) = fails {
            stop(&mut nodes, n, &cond);
        }
    }
    for (key, n) in at {
        memo.decls.insert(key, nodes[n].cond.clone());
    }
    nodes.swap_remove(0).cond
}

/// `t`, over declaration `def`'s parameters, at arguments `args`.
fn instance(pool: Types<'_>, t: Ty, def: DefId, args: TyList) -> Ty {
    let items = pool.list_items(args);
    pool.subst_owner(t, def, items)
}

/// Which trait a parts walk answers: `Copy`, a std marker, or a library
/// marker (`module.marker.structural`). One walk serves them all; they
/// differ only in what a leaf may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Walk {
    Copy,
    Send,
    Sync,
    Wire,
    Library(DefId),
}

/// A marker's row: the parts walk, which leaves parameters, variables and
/// (for a library marker) the parts an explicit impl answers as subgoals
/// on the same trait.
pub(crate) fn marker_row(
    pool: Types<'_>,
    decls: &dyn Declarations,
    walk: Walk,
    self_ty: Ty,
    memo: &mut CopyMemo,
    explicit: &dyn Fn(Walk, Ty) -> Option<bool>,
) -> Row {
    let (mut subs, mut syncs) = (Vec::new(), Vec::new());
    match copy_parts(
        pool,
        decls,
        walk,
        self_ty,
        (&mut subs, &mut syncs),
        memo,
        explicit,
    ) {
        Err(r) => Row::Fails(r),
        Ok(()) if syncs.is_empty() => Row::Holds(BuiltinImpl::Marker, subs),
        Ok(()) => Row::HoldsWithSync(BuiltinImpl::Marker, subs, syncs),
    }
}

/// How a marker walk judges a node that is not a composite: `None` to
/// keep walking (its parts, if any, are pushed), `Some(false)` to fail.
/// `Copy` judges in [`copy_parts`] itself.
fn marker_leaf(
    pool: Types<'_>,
    decls: &dyn Declarations,
    walk: Walk,
    data: &TyData,
    stack: &mut Vec<Ty>,
) -> bool {
    let s = decls.sealed();
    match *data {
        // A string holds a counted buffer (`module.marker.sync.leaf`).
        TyData::Prim(Prim::String) if walk == Walk::Sync => false,
        TyData::Prim(_) | TyData::Never | TyData::Poison => !matches!(walk, Walk::Library(_)),
        // `&T` and `&mut T` are `Sync` when `T` is
        // (`module.marker.sync.refs`); [`copy_parts`] asks a shared
        // reference's `Send`; a remote reference is `Wire`
        // (`module.marker.table.remote`).
        TyData::Ref { counted, inner, .. } => match walk {
            Walk::Sync if !counted => {
                stack.push(inner);
                true
            }
            Walk::Wire if counted => matches!(
                pool.get(inner),
                TyData::TraitValue { def, .. }
                    if s.remote != DefId::NONE && extends(pool, decls, def, s.remote)
            ),
            _ => false,
        },
        // A function value, a trait value, a provider context, a
        // projection or an opaque type crosses nowhere
        // (`module.marker.table.fn-value`, `.counted`, `.provider`).
        _ => false,
    }
}

/// Whether trait `def` names `base` among its supertraits, at any depth.
/// Cost: the supertrait graph above `def`, each trait once.
fn extends(pool: Types<'_>, decls: &dyn Declarations, def: DefId, base: DefId) -> bool {
    let mut seen = vec![def];
    let mut at = 0;
    while let Some(&d) = seen.get(at) {
        at += 1;
        for &t in decls.supertraits(d) {
            if let TyData::TraitValue { def: up, .. } = pool.get(t) {
                if up == base {
                    return true;
                }
                if !seen.contains(&up) {
                    seen.push(up);
                }
            }
        }
    }
    false
}

/// Whether `t` may copy (`ref.copy.structure`): no part held by value is
/// a `&mut`, a type declared `!Copy`, or a type parameter whose bound
/// fails. The parameters and inference variables it reaches are left in
/// `subs`, for the environment to answer. A projection and an opaque type
/// copy, as today.
///
/// A work stack, not recursion: a declaration's members nest as deep as
/// the program's types do, and a fixed depth cap answered "copies" past
/// it (#1777). Each distinct node with parts, and each parameter or
/// variable, is entered once (`marks`, by type id): that ends a cycle
/// through a declaration (`Node { next: Node? }`), and walks a part
/// shared by many fields (`Pair[X, X]`) or tuple slots (`(T, T)` nested
/// n deep, 2^n leaves) once, so the work is the type's distinct nodes
/// (#1886). Parts are taken left to right, so `subs` keeps the order a
/// recursive walk gives.
///
/// Across walks, `memo` keeps each asked type's answer, and on success
/// every entered node whose answer the walk knows. A walk stops at a part
/// with an answer and takes its parts (#1912): a generic call per level
/// of `wrap(wrap(...))` asks `Copy` of `W^i[?int]`, whose member
/// `W^(i-1)[?int]` the call below asked, so each level walks one new
/// node, not the `i` below it. The walk keeps its open path, so a node's
/// answer is known when its last part is done: nothing left, or the one
/// list of parameters and variables every part that leaves something
/// leaves (an interned list, compared by id). A node whose parts leave
/// different lists, or that reaches a node still open (a cycle), is not
/// kept, which bounds the work per node by its parts. So a chain asked
/// from the top down (`Two[Two[S::Item]]`, or `Two[Two[T]]`) answers each
/// level below from the first walk (#1985). Cost: the distinct nodes no
/// earlier walk answered, plus the answered parts' variables; a hash
/// probe per node with parts, and one interned list per parameter or
/// variable.
fn copy_parts(
    pool: Types<'_>,
    decls: &dyn Declarations,
    walk: Walk,
    root: Ty,
    (subs, syncs): (&mut Vec<Ty>, &mut Vec<Ty>),
    memo: &mut CopyMemo,
    explicit: &dyn Fn(Walk, Ty) -> Option<bool>,
) -> Result<(), FailReason> {
    /// What a node leaves for the environment, as far as the walk knows.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Left {
        Nothing,
        List(TyList),
        Unknown,
    }
    impl Left {
        fn and(self, other: Left) -> Left {
            match (self, other) {
                (Left::Nothing, x) | (x, Left::Nothing) => x,
                (Left::List(a), Left::List(b)) if a == b => self,
                _ => Left::Unknown,
            }
        }
    }
    /// Enter a node, or close it, the innermost open one, once its
    /// parts are done.
    enum Step {
        Enter(Ty),
        Close(Ty),
    }
    /// The open node that holds the part just met takes what it leaves.
    fn take(open: &mut [(Ty, Left)], left: Left) {
        if let Some(top) = open.last_mut() {
            top.1 = top.1.and(left);
        }
    }
    /// A parameter or variable met for the first time is left.
    fn leave(pool: Types<'_>, marks: &mut HashMap<Ty, Left>, subs: &mut Vec<Ty>, t: Ty) -> Left {
        if let Some(&left) = marks.get(&t) {
            return left;
        }
        let left = Left::List(pool.list(&[t]));
        marks.insert(t, left);
        subs.push(t);
        left
    }
    let start = subs.len();
    let synced = syncs.len();
    let mut stack: Vec<Step> = vec![Step::Enter(root)];
    // What each entered node leaves. A node on the open path reads
    // `Unknown` until it closes, so a cycle back to it is not kept. A
    // cycle is a declaration that holds itself: the checker reports it
    // and its `copy_decl` answers it as copying, so only another
    // `Declarations` walks one.
    let mut marks: HashMap<Ty, Left> = HashMap::default();
    // The open path, each node with what its parts so far leave.
    let mut open: Vec<(Ty, Left)> = Vec::new();
    // Entered nodes with parts and no parameter or variable: on success,
    // each copies with nothing left, a cycle through them included.
    let mut closed: Vec<Ty> = Vec::new();
    while let Some(step) = stack.pop() {
        let t = match step {
            Step::Enter(t) => t,
            Step::Close(t) => {
                let left = open.pop().map_or(Left::Unknown, |(_, left)| left);
                marks.insert(t, left);
                take(&mut open, left);
                continue;
            }
        };
        let data = pool.get(t);
        // A type with an explicit impl of a std marker has each std marker
        // only through its impl (`module.marker.explicit.only`): a part
        // with one is left for that impl to answer, and a type without
        // one fails. The goal's own type was matched against its impls.
        let answered = match walk {
            Walk::Copy => false,
            _ => match explicit(walk, t) {
                Some(true) => t != root,
                Some(false) => return fails(memo, walk, root),
                None => false,
            },
        };
        match data {
            _ if answered => {
                if !marks.contains_key(&t) {
                    crate::work::type_node();
                }
                let left = leave(pool, &mut marks, subs, t);
                take(&mut open, left);
                continue;
            }
            // An opaque result copies by its bound, as a parameter does
            // (`ref.copy.opaque`): a goal its clauses answer.
            TyData::Opaque { .. } if walk == Walk::Copy => {
                if !marks.contains_key(&t) {
                    crate::work::type_node();
                }
                let left = leave(pool, &mut marks, subs, t);
                take(&mut open, left);
                continue;
            }
            TyData::Param(_) | TyData::Infer(_) => {
                if !marks.contains_key(&t) {
                    crate::work::type_node();
                }
                let left = leave(pool, &mut marks, subs, t);
                take(&mut open, left);
                continue;
            }
            TyData::Adt(AdtId::Product { .. }, _) | TyData::Adt(..) | TyData::Closure { .. } => {
                if let Some(&left) = marks.get(&t) {
                    take(&mut open, left);
                    continue;
                }
                match memo.parts.get(&(walk, t)) {
                    Some(None) => return fails(memo, walk, root),
                    Some(Some(list)) => {
                        let list = *list;
                        for &s in pool.list_items(list) {
                            leave(pool, &mut marks, subs, s);
                        }
                        let left = if pool.list_items(list).is_empty() {
                            Left::Nothing
                        } else {
                            Left::List(list)
                        };
                        marks.insert(t, left);
                        take(&mut open, left);
                        continue;
                    }
                    // A marker's walk may leave a part an explicit impl
                    // answers, so its nodes are not closed.
                    None if !pool.has_param(t) && !pool.has_infer(t) && walk == Walk::Copy => {
                        closed.push(t);
                    }
                    None => {}
                }
                marks.insert(t, Left::Unknown);
                open.push((t, Left::Nothing));
                stack.push(Step::Close(t));
            }
            TyData::Ref { .. }
            | TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Fn { .. }
            | TyData::TraitValue { .. }
            | TyData::Opaque { .. }
            | TyData::Const(_)
            | TyData::Assoc { .. }
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => {}
        }
        crate::work::type_node();
        match data {
            // A closure is a value of its captures, as a tuple of them.
            TyData::Adt(AdtId::Sum | AdtId::Product { .. }, args)
            | TyData::Closure { captures: args, .. } => {
                stack.extend(pool.list_items(args).iter().rev().map(|&m| Step::Enter(m)));
            }
            TyData::Adt(AdtId::Declared(def), args) => match decls.copy_decl(def) {
                CopyDecl::NotCopy(_) if walk == Walk::Copy => return fails(memo, walk, root),
                // A collection holds its type arguments by value for a
                // marker (`module.marker.structural`); a suspension and
                // any other built-in crosses nowhere.
                CopyDecl::Copies if walk != Walk::Copy => {
                    let s = decls.sealed();
                    // A list or map holds a counted buffer
                    // (`module.marker.sync.leaf`).
                    if walk == Walk::Sync && (def == s.list || def == s.map) {
                        return fails(memo, walk, root);
                    }
                    if def == s.list || def == s.map {
                        let items = pool.list_items(args);
                        stack.extend(items.iter().rev().map(|&a| Step::Enter(a)));
                    } else if decls.type_decl(def) == TypeDecl::Builtin {
                        return fails(memo, walk, root);
                    }
                }
                CopyDecl::Copies => {}
                CopyDecl::Members(_) | CopyDecl::NotCopy(_) => {
                    // A `Ptr[T]` reaches a `T` through an address its field
                    // does not name, so a marker walks `T` as its part
                    // (`module.marker.address`), as rustc's auto-trait walk
                    // takes a raw pointer's pointee as its constituent
                    // (`instantiate_constituent_tys_for_auto_trait`). `Copy`
                    // copies the address alone (`module.rt.ptr.copy`).
                    if walk != Walk::Copy && def == decls.sealed().ptr {
                        stack.extend(pool.list_items(args).iter().rev().map(|&a| Step::Enter(a)));
                    }
                    // The declaration's condition at the arguments: each
                    // part it leaves is an argument's part or a part an
                    // explicit impl answers, so the walk never instantiates
                    // the declaration's fields (#2512).
                    let parts = match declared(pool, decls, walk, def, memo, explicit) {
                        Cond::Holds(parts) => parts,
                        Cond::Fails => return fails(memo, walk, root),
                        Cond::TooLarge => return Err(FailReason::TypeTooLarge),
                    };
                    for &(w, p) in parts.iter().rev() {
                        let p = instance(pool, p, def, args);
                        if w == walk {
                            stack.push(Step::Enter(p));
                        } else if let Err(r) = sync_parts(pool, decls, p, syncs, memo, explicit) {
                            return failed(memo, walk, root, r);
                        }
                    }
                }
            },
            // `Copy`: only a `&mut` held by value blocks a copy; a
            // projection and an opaque type copy, as today.
            TyData::Ref {
                mutable, counted, ..
            } if walk == Walk::Copy => {
                if mutable && !counted {
                    return fails(memo, walk, root);
                }
            }
            TyData::Param(_) | TyData::Infer(_) => {}
            _ if walk == Walk::Copy => {}
            // A shared reference is `Send` when its referent is `Sync` as
            // well (`module.marker.table.shared-sync`).
            TyData::Ref {
                mutable: false,
                counted: false,
                inner,
                ..
            } if walk == Walk::Send => {
                if let Err(r) = sync_parts(pool, decls, inner, syncs, memo, explicit) {
                    return failed(memo, walk, root, r);
                }
                stack.push(Step::Enter(inner));
            }
            // A marker judges every other node by its leaf rule.
            _ => {
                let mut parts = Vec::new();
                if !marker_leaf(pool, decls, walk, &data, &mut parts) {
                    return fails(memo, walk, root);
                }
                stack.extend(parts.into_iter().map(Step::Enter));
            }
        }
    }
    // A walk that left `Sync` subgoals keeps no answer: the memo holds
    // a node's subgoals on its own trait alone.
    if syncs.len() != synced {
        return Ok(());
    }
    for t in closed {
        memo.parts.insert((walk, t), Some(TyList::EMPTY));
    }
    for (&t, &left) in &marks {
        if matches!(pool.get(t), TyData::Param(_) | TyData::Infer(_)) {
            continue;
        }
        match left {
            Left::Nothing => {
                memo.parts.insert((walk, t), Some(TyList::EMPTY));
            }
            Left::List(list) => {
                memo.parts.insert((walk, t), Some(list));
            }
            Left::Unknown => {}
        }
    }
    memo.parts
        .insert((walk, root), Some(pool.list(&subs[start..])));
    Ok(())
}

/// A `Send` walk's `Sync` parts of `t`, left in `syncs`: that walk's own.
/// Its memo keeps the answer, so each referent is walked once.
fn sync_parts(
    pool: Types<'_>,
    decls: &dyn Declarations,
    t: Ty,
    syncs: &mut Vec<Ty>,
    memo: &mut CopyMemo,
    explicit: &dyn Fn(Walk, Ty) -> Option<bool>,
) -> Result<(), FailReason> {
    copy_parts(
        pool,
        decls,
        Walk::Sync,
        t,
        (syncs, &mut Vec::new()),
        memo,
        explicit,
    )
}

/// Whether some instance of a declaration may be `Copy`
/// (`module.rt.drop.not-copy.declaration`): the `Copy` row's own walk
/// ([`copy_parts`]) over the declaration's identity type `D[P..]`. The
/// walk leaves each parameter for an environment and judges none, so no
/// parameter counts, with or without a `Copy` bound: only a part held by value that is a
/// `&mut`, a declaration declared `!Copy`, or one holding either, fails.
/// Cost: the identity type's distinct nodes, once per asked declaration.
#[must_use]
pub fn may_copy(pool: Types<'_>, decls: &dyn Declarations, identity: Ty) -> bool {
    let walked = copy_parts(
        pool,
        decls,
        Walk::Copy,
        identity,
        (&mut Vec::new(), &mut Vec::new()),
        &mut CopyMemo::default(),
        &|_, _| None,
    );
    walked.is_ok()
}

/// What the explicit impls answer for part `t` of marker walk `w`
/// (`module.marker.explicit.only`): `Some(true)` for a type with an impl
/// of the walk's marker; for a std marker, `Some(false)` for one with an
/// impl of another std marker only; `None` for one the walk judges by its
/// parts. `has` probes the impls of one trait at one head.
pub(crate) fn explicit_answer(
    s: &SealedTraits,
    w: Walk,
    t: Ty,
    has: &mut dyn FnMut(DefId, Ty) -> bool,
) -> Option<bool> {
    let own = match w {
        Walk::Library(d) => return has(d, t).then_some(true),
        // ruled out: `Copy`'s walk asks for no explicit impl.
        Walk::Copy => return None,
        Walk::Send => s.send,
        Walk::Sync => s.sync,
        Walk::Wire => s.wire,
    };
    if has(own, t) {
        return Some(true);
    }
    [s.send, s.sync, s.wire]
        .into_iter()
        .any(|m| m != DefId::NONE && has(m, t))
        .then_some(false)
}

/// [`copy_parts`]'s answer for a type with a part that does not copy:
/// only the asked type is kept, since the walk stopped before its other
/// parts were answered.
fn fails(memo: &mut CopyMemo, walk: Walk, root: Ty) -> Result<(), FailReason> {
    failed(memo, walk, root, FailReason::NoImpl)
}

/// [`fails`] for reason `r`. A type past `TYPE_DEPTH` keeps no answer
/// here: its declaration's condition keeps it.
fn failed(memo: &mut CopyMemo, walk: Walk, root: Ty, r: FailReason) -> Result<(), FailReason> {
    if r == FailReason::NoImpl {
        memo.parts.insert((walk, root), None);
    }
    Err(r)
}

/// Structural requirements of `ref.generic.static.no-local`. Qualifiers
/// and captured value origins live outside Ty, so successful compound
/// proofs defer those checks to the ordinary region pass. A parameter
/// still needs its own bound, answered by the environment before this row.
fn static_row(pool: Types<'_>, self_ty: Ty) -> Row {
    let mut subs = Vec::new();
    match pool.get(self_ty) {
        TyData::Ref { inner, .. } => subs.push(inner),

        TyData::Adt(_, args) | TyData::Closure { captures: args, .. } => {
            subs.extend_from_slice(pool.list_items(args));
        }
        // A projection meets it when its parts do, as Rust's projection
        // rule has it (RFC 1214). An opaque type's hidden type is unknown
        // here, so it meets it only by an environment clause.
        TyData::Assoc { self_ty, args, .. } => {
            subs.push(self_ty);
            subs.extend_from_slice(pool.list_items(args));
        }
        // An environment clause answers a parameter before this row.
        TyData::Param(_) | TyData::Opaque { .. } => return Row::Fails(FailReason::NoImpl),
        // No structural part to ask. A function's captures are value
        // origins checked by the deferred requirement, not signature types.
        TyData::Prim(_)
        | TyData::Never
        | TyData::Poison
        | TyData::Fn { .. }
        | TyData::TraitValue { .. }
        | TyData::Const(_)
        | TyData::Infer(_)
        | TyData::Canon(_)
        | TyData::Row(_)
        | TyData::Context(_) => {}
    }
    subs.retain(|&t| {
        pool.has_ref(t) || pool.has_param(t) || pool.has_infer(t) || pool.has_assoc(t)
    });
    Row::Holds(BuiltinImpl::Static, subs)
}

#[cfg(test)]
mod coverage_contracts {
    use super::*;
    use crate::ParamRef;

    struct Decl {
        sealed: SealedTraits,
        unavailable: bool,
    }

    impl Declarations for Decl {
        fn sealed(&self) -> &SealedTraits {
            &self.sealed
        }
        fn type_decl(&self, def: DefId) -> TypeDecl {
            assert!(def.get().is_some(), "anonymous sum has no declaration");
            TypeDecl::Builtin
        }
        fn supertraits(&self, _: DefId) -> &[Ty] {
            &[]
        }
        fn has_unavailable_member(&self, _: DefId) -> bool {
            self.unavailable
        }
        fn is_local(&self, def: DefId) -> bool {
            assert!(def.get().is_some(), "anonymous sum has no declaration");
            false
        }
        fn is_const_slot(&self, def: DefId, _: usize) -> bool {
            assert!(def.get().is_some(), "anonymous sum has no declaration");
            false
        }
        fn copy_decl(&self, def: DefId) -> CopyDecl {
            assert!(def.get().is_some(), "anonymous sum has no declaration");
            CopyDecl::Copies
        }
        fn trait_requires_copy(&self, _: DefId) -> bool {
            false
        }
    }

    #[test]
    fn anonymous_sum_rows_never_query_a_nominal_declaration() {
        let global = crate::InternPool::new();
        let p = global.types();
        let id = DefId::from_raw;
        let decls = Decl {
            sealed: SealedTraits {
                any_val: id(1),
                any_ref: id(2),
                inspectable: id(3),
                union_type: id(4),
                structure: id(5),
                copy: id(6),
                send: id(7),
                wire: id(8),
                ..SealedTraits::default()
            },
            unavailable: false,
        };
        let members = [Ty::I32, Ty::STRING];
        let sum = p.intern_ty(&TyData::sum(p.list(&members)));
        let mut memo = CopyMemo::default();
        for (trait_, builtin) in [
            (1, BuiltinImpl::AnyVal),
            (4, BuiltinImpl::Union),
            (5, BuiltinImpl::Structure),
            (6, BuiltinImpl::Copy),
        ] {
            assert_eq!(
                row(p, &decls, id(trait_), sum, &mut memo),
                Some(Row::Holds(builtin, Vec::new())),
            );
        }
        // `Send` and `Wire` are answered by the solver beside their impls
        // (module.marker.explicit.only), so the sealed table has no row.
        for trait_ in [7, 8] {
            assert_eq!(row(p, &decls, id(trait_), sum, &mut memo), None);
        }
        assert_eq!(
            row(p, &decls, id(2), sum, &mut memo),
            Some(Row::Fails(FailReason::WrongCategory)),
        );
        assert_eq!(
            row(p, &decls, id(3), sum, &mut memo),
            Some(Row::Holds(BuiltinImpl::Inspectable, members.to_vec())),
        );
    }

    #[test]
    fn default_reference_member_availability_delegates_for_both_permissions() {
        for unavailable in [false, true] {
            let decl = Decl {
                sealed: SealedTraits::default(),
                unavailable,
            };
            let declarations: &dyn Declarations = &decl;
            for mutable in [false, true] {
                assert_eq!(
                    declarations.has_unavailable_reference_member(DefId::from_raw(1), mutable),
                    unavailable
                );
            }
        }
    }

    #[test]
    fn projected_static_rows_keep_base_and_argument_subgoals() {
        let global = crate::InternPool::new();
        let p = global.types();
        let owner = DefId::from_raw(1);
        let base = p.intern_ty(&TyData::Param(ParamRef { owner, index: 0 }));
        let argument = p.intern_ty(&TyData::Param(ParamRef { owner, index: 1 }));
        let reference = p.reference(Ty::BOOL, false, true);
        let projection = |base, args: &[Ty]| {
            p.intern_ty(&TyData::Assoc {
                assoc: DefId::from_raw(2),
                trait_: owner,
                self_ty: base,
                args: p.list(args),
            })
        };
        assert_eq!(
            static_row(p, projection(base, &[Ty::I32, reference, argument])),
            Row::Holds(BuiltinImpl::Static, vec![base, reference, argument]),
        );
        assert_eq!(
            static_row(p, projection(Ty::I32, &[Ty::BOOL])),
            Row::Holds(BuiltinImpl::Static, vec![]),
        );
        let local = p.reference(Ty::I32, false, false);
        assert_eq!(
            static_row(p, projection(Ty::I32, &[local])),
            Row::Holds(BuiltinImpl::Static, vec![local]),
        );
        assert_eq!(
            static_row(p, local),
            Row::Holds(BuiltinImpl::Static, vec![])
        );
    }
}
