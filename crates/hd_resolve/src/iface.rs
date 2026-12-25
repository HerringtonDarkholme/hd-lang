//! Interface records, unit interfaces and their blobs, and impl tables
//! (`crates/hd_resolve/DESIGN.md` §4.10 to §4.12; `docs/compiler/data-structures.md` §3.16;
//! `crates/hd_check/DESIGN.md` (trait solver) §3.3). Types are `hd_types` types in the run's pool; a
//! blob carries them through entry-local tables.

use hd_base::HashMap;
use hd_base::SliceSort as _;
use hd_types::{ANON_SUM, AdtId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::known::KnownItems;
use hd_base::wire::{Reader, Writer};
use hd_base::{AppendVec, DefId, Hash128, PathId, StableHasher, StageResult, Symbol, UnitId};
use hd_intern::{PathKind, PathTable, ShardedInterner};
use hd_types::solver::{
    Declarations, HeadKey, ImplOrigin, ImplTable, PlanStep, SealedTraits, TypeDecl,
};
use hd_types::wire::{TableWriter, Tables};
use hd_types::{
    ConstValue, CopyDecl, FnDeps, InternPool, ParamRef, Prim, RowId, Ty, TyData, TyList, Types,
};

/// The segment prefix of a local declaration's hidden scope; `#` is in no
/// identifier, so no field or parameter default (also `Hidden`) has it.
const LOCAL_SCOPE: &str = "local#";

/// [`Names::is_local`] over a path table.
fn is_local_path(paths: &PathTable, d: DefId) -> bool {
    let mut p = PathId::from_raw(d.raw());
    while p.get().is_some() {
        if paths.kind(p) == PathKind::Hidden && paths.segment(p).starts_with(LOCAL_SCOPE) {
            return true;
        }
        p = paths.parent(p);
    }
    false
}

/// The run-wide tables a resolver writes into.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    pub pool: &'a InternPool,
    pub paths: &'a PathTable,
    pub syms: &'a ShardedInterner,
    /// The std items the compiler recognizes, resolved once for the run.
    pub known: &'a KnownItems,
}

impl Names<'_> {
    /// The trie node of a dotted module path (`app.geo.shapes`): the first
    /// segment is the package.
    #[must_use]
    pub fn module(&self, module: &str) -> PathId {
        let mut segs = module.split('.');
        let package = segs.next().unwrap_or("");
        let mut p = self.paths.intern(PathId::NONE, PathKind::Package, package);
        for s in segs {
            p = self.paths.intern(p, PathKind::Module, s);
        }
        p
    }
    #[must_use]
    pub fn item(&self, module: &str, name: &str) -> DefId {
        DefId::from_raw(
            self.paths
                .intern(self.module(module), PathKind::Item, name)
                .raw(),
        )
    }
    #[must_use]
    pub fn member(&self, owner: DefId, kind: PathKind, name: &str) -> DefId {
        DefId::from_raw(
            self.paths
                .intern(PathId::from_raw(owner.raw()), kind, name)
                .raw(),
        )
    }
    /// The hidden scope of a block-local declaration: a child of the item
    /// whose body declares it, numbered by the declaration's place among
    /// that body's local declarations (`crates/hd_tir/DESIGN.md` "Local items
    /// lift to hidden module items"). The declaration's own path is a child
    /// of this scope, so its last segment is the name a user writes.
    #[must_use]
    pub fn local_scope(&self, owner: DefId, index: usize) -> DefId {
        self.member(owner, PathKind::Hidden, &format!("{LOCAL_SCOPE}{index}"))
    }
    /// Whether `d` is a block-local declaration or one of its members
    /// (`names.local-type.static`): some ancestor is a [`Self::local_scope`].
    #[must_use]
    pub fn is_local(&self, d: DefId) -> bool {
        is_local_path(self.paths, d)
    }
    /// The dotted path of the module that declares `d` (`std.format`).
    #[must_use]
    pub fn module_of(&self, d: DefId) -> String {
        self.module_text(self.module_node(d))
    }
    /// Dotted text at a display or serialization boundary. Hot lookups keep IDs.
    #[must_use]
    pub fn module_text(&self, mut p: PathId) -> String {
        let mut segs = Vec::new();
        while p.get().is_some() {
            segs.push(self.paths.segment(p).to_owned());
            p = self.paths.parent(p);
        }
        segs.reverse();
        segs.join(".")
    }
    /// Whether `d` is declared directly in `module` (its nearest module or
    /// package ancestor is `module`), without rendering any path.
    #[must_use]
    pub fn declared_in(&self, d: DefId, module: PathId) -> bool {
        self.module_node(d) == module
    }
    /// The trie node of the module that declares `d`: its nearest module
    /// or package ancestor.
    #[must_use]
    pub fn module_node(&self, d: DefId) -> PathId {
        self.paths.def_module(PathId::from_raw(d.raw()))
    }
    /// The package node declaring an item, without rendering its module.
    #[must_use]
    pub fn package_node(&self, d: DefId) -> PathId {
        let mut p = self.module_node(d);
        while p.get().is_some() && self.paths.kind(p) != PathKind::Package {
            p = self.paths.parent(p);
        }
        p
    }
    /// The stable path of an item, for messages and relocations.
    #[must_use]
    pub fn path(&self, d: DefId) -> String {
        self.paths.display(PathId::from_raw(d.raw())).to_string()
    }
    /// An item as its user writes it: its declared name (`Eq`). Every
    /// user-facing message and [`show_ty`] name items this way.
    #[must_use]
    pub fn display_name(&self, d: DefId) -> &str {
        self.paths.segment(PathId::from_raw(d.raw()))
    }
    /// Records the names an item's own type and row parameters are
    /// written with, for [`show_ty`]: a trait's `Self` is parameter 0 and
    /// its declared parameters follow.
    pub fn record_params(&self, item: &Item) {
        let owner = PathId::from_raw(item.def.raw());
        let (generics, offset) = match &item.data {
            ItemData::Fn(sig, _) | ItemData::Method { sig, .. } => (sig.generics.as_slice(), 0),
            ItemData::Trait(_) => {
                self.paths.set_param_name(owner, 0, "Self");
                (item.generics.as_slice(), 1)
            }
            _ => (item.generics.as_slice(), 0),
        };
        for (i, g) in generics.iter().enumerate() {
            let index = offset + u16::try_from(i).unwrap_or(u16::MAX);
            self.paths.set_param_name(owner, index, self.text(g.name));
        }
    }
    /// A declared parameter as its user writes it (`T`), or by position
    /// where no declaration was recorded.
    #[must_use]
    pub fn param_name(&self, owner: DefId, index: u16) -> String {
        let shown = SHOWN_ALIAS.with(std::cell::Cell::get);
        let owner = if owner == self.known.alias_params && shown != DefId::NONE {
            shown
        } else {
            owner
        };
        self.paths
            .param_name(PathId::from_raw(owner.raw()), index)
            .unwrap_or_else(|| format!("{}#{index}", self.display_name(owner)))
    }
    fn qualified_name(&self, d: DefId) -> String {
        format!("{}.{}", self.module_of(d), self.display_name(d))
    }

    /// [`Self::display_name`] of each item of one message; items that would
    /// print the same name are qualified by their module (`std.cmp.Eq`).
    #[must_use]
    pub fn display_names(&self, ds: &[DefId]) -> Vec<String> {
        ds.iter()
            .map(|&d| {
                let name = self.display_name(d);
                let clash = ds.iter().any(|&o| o != d && self.display_name(o) == name);
                if clash {
                    self.qualified_name(d)
                } else {
                    name.to_owned()
                }
            })
            .collect()
    }
    #[must_use]
    pub fn path_hash(&self, d: DefId) -> Hash128 {
        self.paths.hash(PathId::from_raw(d.raw()))
    }
    #[must_use]
    pub fn text(&self, s: Symbol) -> &str {
        self.syms.resolve(s)
    }
}

/// A declared type or row parameter: its bounds as trait-value types (the
/// trait's own arguments and bindings included), and its default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generic {
    pub name: Symbol,
    /// The first bound's trait, for checkers that read one bound.
    pub bound: Option<DefId>,
    pub bounds: Vec<Ty>,
    pub default: Option<Ty>,
    /// A row parameter (`$R`).
    pub row: bool,
    /// The declared variance marker: `+T` is 1, `-T` is -1, unmarked 0.
    pub variance: i8,
    /// A struct's, enum's or alias's lifetime parameter
    /// (`ref.lifetime.struct`, `ref.lifetime.enum`, `ref.lifetime.alias`):
    /// it follows the type parameters, and its argument is always
    /// [`lifetime_arg`].
    pub lifetime: bool,
    /// A type parameter bounded by a declared lifetime, as `F < Fn() ->
    /// void & 'a` (`ref.generic.outlives`): that lifetime's 1-based place
    /// in scope, 0 for none.
    pub outlives: u16,
    /// For each of `bounds`, the lifetime each of its local reference
    /// slots writes, in [`hd_types::Types::ref_slots`] order: its 1-based
    /// place in scope, 0 for none (`ref.lifetime.trait.bound-argument`).
    /// Empty when no bound writes one.
    pub bound_lifetimes: Vec<Vec<u16>>,
    /// The lifetime each local reference slot of `default` writes, as
    /// [`Self::bound_lifetimes`]: checked against the bounds' outlives
    /// requirements (`types.generic.default.bound`). Empty when none
    /// writes one.
    pub default_lifetimes: Vec<u16>,
    /// A const parameter's declared scalar type
    /// (`types.generic.const.parameter`). Its argument is a
    /// [`TyData::Const`] value or a bare const parameter.
    pub const_type: Option<Prim>,
    /// An argument-position `impl Trait` parameter. It participates in
    /// inference like an ordinary type parameter but has no explicit type-
    /// argument slot.
    pub anonymous: bool,
    /// A type parameter a local declaration takes from the declarations
    /// around it (`names.local-type.refs`). It leads the list and has no
    /// written argument slot: each use supplies the parameter of the same
    /// name in scope there.
    pub outer: bool,
}

impl Generic {
    /// A std numeric family has exactly one numeric bound. Other bounds
    /// such as Copy do not change the primitive set.
    #[must_use]
    pub fn numeric_family(&self, names: &Names<'_>) -> Option<crate::known::NumericFamily> {
        // cost: one scan of the parameter bounds against a fixed set.
        let mut families = self
            .bounds
            .iter()
            .filter_map(|&b| names.known.numeric_family(names.pool.trait_value(b)?.0));
        let family = families.next()?;
        families.next().is_none().then_some(family)
    }

    /// The sealed bound a blanket implementation's parameter ranges over
    /// (`trait.target.sealed-blanket`): its first bound whose trait is a
    /// [`crate::known::BlanketSet`], with that bound's trait arguments.
    /// Its other bounds narrow nothing the overlap check reads.
    #[must_use]
    pub fn sealed_bound(
        &self,
        names: &Names<'_>,
    ) -> Option<(DefId, TyList, crate::known::BlanketSet)> {
        self.bounds.iter().find_map(|&b| {
            let (d, args) = names.pool.trait_value(b)?;
            Some((d, args, names.known.blanket_set(names.paths, d)?))
        })
    }

    #[must_use]
    pub fn plain(name: Symbol) -> Self {
        Self {
            name,
            bound: None,
            bounds: Vec::new(),
            default: None,
            row: false,
            variance: 0,
            lifetime: false,
            outlives: 0,
            bound_lifetimes: Vec::new(),
            default_lifetimes: Vec::new(),
            const_type: None,
            anonymous: false,
            outer: false,
        }
    }

    /// The slot's kind as `generic-kind-mismatch` names it: `const`,
    /// `row` or `type`.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        if self.const_type.is_some() {
            "const"
        } else if self.row {
            "row"
        } else {
            "type"
        }
    }
}

/// The `generic-kind-mismatch` message for written argument `position`
/// (0-based) of `owner`, whose slot is of kind `slot` (see
/// [`Generic::kind_name`]) and whose argument is `found`
/// (`types.generic.const.argument.kind`). Resolve and check both report
/// with it, so one error reads the same from either stage.
#[must_use]
pub fn generic_kind_mismatch(position: usize, owner: &str, slot: &str, found: &str) -> String {
    format!(
        "argument {} of `{owner}` fills a {slot} parameter, not {found}",
        position + 1
    )
}

/// A const argument's canonical literal spelling
/// (`types.generic.const.display`).
#[must_use]
pub fn const_literal(names: &Names<'_>, v: ConstValue) -> String {
    v.literal(|p| names.paths.segment(p).to_owned())
}

/// The argument of every struct, enum or trait lifetime parameter: one
/// local reference slot, so a value holds a local reference and its origins
/// live in that slot (`ref.lifetime.struct`, `ref.lifetime.enum`,
/// `ref.lifetime.trait.position`). Lifetimes themselves are not types: a
/// signature's slot table names them ([`FnSig::lifetimes`]).
#[must_use]
pub fn lifetime_arg(pool: hd_types::Types<'_>) -> Ty {
    pool.reference(Ty::VOID, false, false)
}

/// Whether `t` is [`lifetime_arg`].
#[must_use]
pub fn is_lifetime_arg(pool: hd_types::Types<'_>, t: Ty) -> bool {
    matches!(
        pool.get(t),
        TyData::Ref {
            inner: Ty::VOID,
            mutable: false,
            counted: false
        }
    )
}

/// A trait reference's arguments with the trait's omitted trailing
/// parameters filled from their defaults, in declaration order, each with
/// the earlier arguments and `Self` substituted (`types.generic.default.fill`,
/// `types.generic.default.written`; `crates/hd_check/DESIGN.md` (trait solver) §2.1). `generics` are
/// the trait's declared parameters (parameter 0 is `Self`). `self_ty` is
/// `None` where no `Self` is known (a `dyn` type or a row key).
///
/// The arguments stay as written when a missing slot has no default, when
/// its default names `Self` and `self_ty` is `None`, or when its default
/// is poisoned: those are errors reported elsewhere. `pool` may hold a
/// body's local types, as a checked bound's arguments do.
#[must_use]
pub fn fill_trait_args(
    pool: hd_types::Types<'_>,
    tr: DefId,
    generics: &[Generic],
    args: TyList,
    self_ty: Option<Ty>,
) -> TyList {
    let n = pool.list_items(args).len();
    if n >= generics.len() {
        return args;
    }
    let mut v = pool.list_items(args).to_vec();
    for g in &generics[n..] {
        let Some(d) = g.default else {
            return args;
        };
        if pool.has_poison(d) {
            return args;
        }
        let needs_self = std::cell::Cell::new(false);
        let known = &v;
        let t = pool.subst(d, &|p: ParamRef| {
            if p.owner != tr {
                return None;
            }
            if p.index == 0 {
                needs_self.set(self_ty.is_none());
                self_ty
            } else {
                known.get(usize::from(p.index) - 1).copied()
            }
        });
        if needs_self.get() {
            return args;
        }
        v.push(t);
    }
    pool.list(&v)
}

/// The owner of `item`'s parameters in its types: the item itself, or,
/// for an alias, [`KnownItems::alias_params`], by which every alias names
/// its parameters by position.
#[must_use]
pub fn params_owner(known: &KnownItems, item: &Item) -> DefId {
    match item.data {
        ItemData::Alias { .. } => known.alias_params,
        _ => item.def,
    }
}

/// An alias body, whose parameters are `alias_params` by position,
/// applied to `args` (`types.alias.same`). Arguments that are the
/// parameters themselves, in order, as `A[S]` inside `type B[S] = ...`,
/// give the body itself in O(arguments), with no walk: rustc's
/// `EarlyBinder::instantiate_identity`. Otherwise [`hd_types::Types::subst`],
/// which walks each distinct node of the body once. The caller's view keeps
/// inference arguments and substituted composite types in their body-local pool.
#[must_use]
pub fn instantiate_alias(pool: Types<'_>, alias_params: DefId, body: Ty, args: &[Ty]) -> Ty {
    let identity = args.iter().enumerate().all(|(i, &a)| {
        let own = |owner: DefId, index: u16| owner == alias_params && usize::from(index) == i;
        match pool.get(a) {
            TyData::Param(p) => own(p.owner, p.index),
            // A row parameter's argument is the row of it alone.
            TyData::Row(r) => {
                let r = pool.row_data(r);
                r.keys.is_empty() && matches!(r.params[..], [p] if own(p.owner, p.index))
            }
            _ => false,
        }
    });
    if identity {
        return body;
    }
    pool.subst_owner(body, alias_params, args)
}

thread_local! {
    /// The alias whose declaration is being lowered or checked on this
    /// thread, whose positional parameters messages name ([`ShowAlias`]).
    static SHOWN_ALIAS: std::cell::Cell<DefId> = const { std::cell::Cell::new(DefId::NONE) };
}

/// While held, messages on this thread show the positional alias
/// parameters ([`KnownItems::alias_params`]) by the names alias `def`
/// writes them with, as `T` in `type G[T, N < const T]`. An alias body
/// keeps no owner of its own, so its declaration's lowering and header
/// check, which report on it, hold one; anywhere else such a parameter
/// is shown by position. O(1) to enter and to read.
pub struct ShowAlias(DefId);

impl ShowAlias {
    #[must_use]
    pub fn enter(def: DefId) -> Self {
        ShowAlias(SHOWN_ALIAS.with(|c| c.replace(def)))
    }
}

impl Drop for ShowAlias {
    fn drop(&mut self) {
        SHOWN_ALIAS.with(|c| c.set(self.0));
    }
}

/// A written type constructor's arguments with the omitted trailing
/// parameters filled from their defaults, in declaration order, each with
/// the earlier arguments substituted (`types.generic.default.written`,
/// `types.generic.default.bare`). `generics` are the declaration's
/// parameters, position for position with its arguments.
///
/// The result is shorter than `generics` where a slot has no default, or a
/// poisoned one (an error reported elsewhere): the caller keeps its own
/// handling of a missing argument.
#[must_use]
pub fn fill_type_args(pool: Types<'_>, owner: DefId, generics: &[Generic], args: &[Ty]) -> Vec<Ty> {
    let mut v = args.to_vec();
    for g in generics.iter().skip(args.len()) {
        let Some(d) = g.default else { break };
        if pool.has_poison(d) {
            break;
        }
        let t = pool.subst_owner(d, owner, &v);
        v.push(t);
    }
    v
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnSig {
    pub generics: Vec<Generic>,
    pub params: Vec<(Symbol, Ty)>,
    /// Per parameter: whether it has a default (defaults are not in the
    /// interface as expressions, §4.10).
    pub defaults: Vec<bool>,
    pub ret: Ty,
    pub row: RowId,
    pub suspends: bool,
    /// The last parameter collects the rest of the arguments (`xs...: T`).
    pub variadic: bool,
    /// The first parameter is the method's receiver, written `self`
    /// (`fn.method.receiver-forms`).
    pub receiver: bool,
    /// The receiver is written `mut self`: the method's own changeable
    /// copy of a receiver of type `Self` (`fn.method.mut-self-value`).
    pub mut_self: bool,
    /// The written lifetimes, for checking them (#1011): one per local
    /// reference slot of the parameters, then of the result, in
    /// [`hd_types::Types::ref_slots`] order over the declared types. 0 is
    /// elided; `k` is the `k`-th lifetime in scope, an enclosing
    /// implementation's first. Empty when the signature writes none.
    /// When a `Suspend` writes one, each `Suspend`'s follows, in order
    /// (`ref.dep.suspension.lifetime`).
    pub lifetimes: Vec<u16>,
    /// For each parameter, then for the result: the lifetime each local
    /// reference slot of the inputs and then of the result of each
    /// function type in its type writes, in
    /// [`hd_types::Types::fn_written_slots`] order, 0 where it writes
    /// none; an elided result slot has the inputs' one written lifetime.
    /// The type keeps no names (`fn.type.lifetime.identity`), so a call
    /// of such a value learns here at which lifetimes it passes each
    /// argument, and a field of its result at which lifetime that field's
    /// function passes its own (`fn.type.lifetime.call.written`). Empty
    /// when none writes one; otherwise one list per parameter and one for
    /// the result.
    pub fn_lifetimes: Vec<Vec<u16>>,
    /// The result reference slots that name a parameter's field path
    /// (`ref.result.path.form`), in source order. Such a slot's lifetime is 0.
    pub paths: Vec<ResultPath>,
    /// The `where` bounds on the enclosing trait's or implementation's
    /// parameters (`trait.where.clause`), in order: the parameter's type
    /// and one bound, a trait value. A call requires each
    /// (`trait.where.call`) and the body assumes each (`trait.where.body`).
    pub wheres: Vec<(Ty, Ty)>,
    /// The crossing parameters (`fn.crossing.parameter`), by index.
    pub crossing: Vec<Crossing>,
    /// For a method of a trait bound to a C provider: each parameter, by
    /// index, that lends the provider a sequence through `std.rt.AsSpan`
    /// (`module.host.package.c-references`), with the element type the
    /// checker resolved. The C table reads it and solves no trait.
    pub spans: Vec<(u16, Ty)>,
}

/// A crossing parameter's marker bound (`fn.crossing.parameter`): the
/// parameter, its marker ([`DefId::NONE`] for one that names no trait,
/// which is reported), and the lifetime its captured references are
/// lent for (`ref.frozen.lifetime`), 0 for none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub param: u16,
    pub marker: DefId,
    pub lifetime: u16,
}

/// The slot lifetime of a reference written `&'static T` (`ref.static.form`),
/// in [`FnSig::lifetimes`], [`Field::lifetimes`] and the written slots of
/// a binding: a reserved number past every lifetime in scope, which the
/// limit on generic parameters keeps far below.
pub const STATIC_LIFETIME: u16 = u16::MAX;

/// A result reference slot written `&'param.field T` (`ref.result.path.form`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultPath {
    /// The slot's place among the result's reference slots.
    pub slot: u16,
    /// The parameter it borrows from.
    pub param: u16,
    /// The field names, from the parameter's referent on.
    pub fields: Vec<Symbol>,
}

impl FnSig {
    /// Whether the function has a type or row parameter of its own. A
    /// method with one is unavailable on a `dyn` value
    /// (`trait.dyn.member.type-param`, `trait.dyn.member.row-parameter`).
    #[must_use]
    pub fn has_own_params(&self) -> bool {
        self.generics.iter().any(|g| !g.lifetime)
    }

    /// Whether the method is unavailable on a `dyn` value for what its
    /// signature declares: a type or row parameter of its own, or a
    /// `where` bound (`trait.dyn.member.where`).
    #[must_use]
    pub fn needs_static_call(&self) -> bool {
        self.has_own_params() || !self.wheres.is_empty()
    }

    /// This signature with its first parameter the receiver.
    #[must_use]
    pub fn with_receiver(self) -> Self {
        Self {
            receiver: true,
            ..self
        }
    }

    #[must_use]
    pub fn simple(generics: Vec<Generic>, params: Vec<(Symbol, Ty)>, ret: Ty) -> Self {
        let n = params.len();
        Self {
            generics,
            params,
            defaults: vec![false; n],
            ret,
            row: RowId::EMPTY,
            suspends: false,
            variadic: false,
            receiver: false,
            mut_self: false,
            lifetimes: Vec::new(),
            fn_lifetimes: Vec::new(),
            paths: Vec::new(),
            wheres: Vec::new(),
            crossing: Vec::new(),
            spans: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: Symbol,
    pub ty: Ty,
    pub public: bool,
    pub has_default: bool,
    pub embedded: bool,
    /// A lifetime struct's field (`ref.lifetime.struct.read`): the lifetime
    /// each local reference slot of `ty` names, 1-based among the struct's
    /// lifetimes, 0 when unknown. Empty for a struct without lifetimes.
    /// When a `Suspend` writes one, each `Suspend`'s follows, in order
    /// (`ref.dep.suspension.lifetime`).
    pub lifetimes: Vec<u16>,
    /// The struct's lifetime each local reference slot of the inputs and
    /// then of the result of each function type in `ty` writes, numbered
    /// as `lifetimes`, in [`hd_types::Types::fn_written_slots`] order, 0
    /// where it writes none (`fn.type.lifetime.call.written`). Empty when
    /// none writes one.
    pub fn_lifetimes: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub name: Symbol,
    pub def: DefId,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TraitData {
    pub methods: Vec<(Symbol, DefId)>,
    pub assoc: Vec<(Symbol, DefId)>,
    /// Supertraits as trait-value types over the trait's `Self`.
    pub supers: Vec<Ty>,
    /// For each of `supers`, the trait's lifetime each local reference
    /// slot writes, as [`Generic::bound_lifetimes`]. Empty when none
    /// writes one.
    pub super_lifetimes: Vec<Vec<u16>>,
}

pub use hd_base::BuiltinOp;

/// What a callable's own decorators say: a module-level function's or a
/// method's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CallAttrs {
    /// `@intrinsic("key")`: the body is the compiler's.
    pub intrinsic: Option<Symbol>,
    /// The operation of a bare `@intrinsic` or compiler-supplied language method.
    pub builtin: Option<BuiltinOp>,
    /// The `@inline` or `@cold` line, as one of `INLINE_AUTO`,
    /// `INLINE_ALWAYS`, `INLINE_NEVER` and `COLD`, or 0
    /// (`annot.inline.recognized`).
    pub inline: u8,
    /// The std-internal `@allocator` line, or `AllocKind::None` (#3119).
    pub alloc: AllocKind,
    /// One checked body for each build profile (`annot.cfg.pair`).
    pub configured: bool,
    /// A step function (`annot.step.function`): a valid one, a `!`
    /// function with a body, whose body is checked as the call
    /// `step_do!(NAME): BODY` (`annot.step.body`).
    pub step: bool,
}

/// A `@must_use` line (`annot.must-use.target`): discarding a value of the
/// type, or the result of a call of the function, is an error
/// (`flow.must-use.discard`, `flow.must-use.call`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MustUse {
    /// The string of `@must_use("...")`, which the discard diagnostic
    /// ends with (`flow.must-use.message`); `None` for a bare line.
    pub message: Option<Symbol>,
}

/// What a module-level function's decorators say beyond [`CallAttrs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FnAttrs {
    pub call: CallAttrs,
    /// `@num_suffix` (`LITERAL_SUFFIX`) or `@str_prefix`
    /// (`LITERAL_PREFIX`), or 0 (`expr.literal-fn.marker`).
    pub literal_fn: u8,
    /// The compiler decorator `@auto_closing`
    /// (`annot.auto-closing.compiler-decorator`).
    pub auto_closing: bool,
    /// Decorators attach values: `facts_of` of the function reads its facts
    /// body (`annot.facts-of.result.compiler-decorators.v2`).
    pub has_facts: bool,
    /// The compiler decorator `@track_caller` (`fn.caller.decorator`): a
    /// panic's frame list leaves out its frames (`fn.caller.frames`).
    pub track_caller: bool,
    /// A `@track_caller` function that reads its call site's record: its
    /// body names `Location::caller()` or `Location::caller_args()`, the
    /// compiler writes its body, or it passes its call site on to a
    /// function that reads it. Only such a function takes the hidden
    /// record, and only its direct calls pass one (`fn.caller.reads`,
    /// `fn.caller.site-argument`).
    pub reads_site: bool,
    /// A `@track_caller` function whose body calls `Location::caller_args()`,
    /// or passes its call site on to a function that does
    /// (`fn.caller.record.args`): its call sites' records hold the argument
    /// texts. It implies `reads_site`.
    pub reads_args: bool,
    /// The compiler decorator `@must_use` (`flow.must-use.call`).
    pub must_use: Option<MustUse>,
}

impl FnAttrs {
    /// Whether the function takes the hidden call-site record, and each
    /// direct call passes one (`fn.caller.site-argument`).
    #[must_use]
    pub fn takes_site(&self) -> bool {
        self.track_caller && self.reads_site
    }
}

/// What a struct's, enum's or newtype's declaration says beyond its members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TypeAttrs {
    /// The target kinds a fact type's `@annotate(...)` line allows, as the
    /// bits of `crate::lower::kind` (`annot.target.limit`); `None` limits
    /// nothing.
    pub targets: Option<u16>,
    /// A typed fact type's pattern: the type argument of its
    /// `@annotate::[pattern]` line, over the type's own parameters
    /// (`annot.typed-fact.declare`, `annot.typed-fact.pattern`); `None`
    /// for an untyped fact type or any other type.
    pub fact_pattern: Option<Ty>,
    /// Declared `impl !Copy` (`ref.copy.opt-out`): its values move.
    pub not_copy: bool,
    /// Declared `impl !Clone` (`ref.clone.opt-out`).
    pub not_clone: bool,
    /// A Drop hook prevents automatic cloning, even when all fields clone.
    pub has_drop: bool,
    /// The compiler decorator `@must_use` of a struct or enum, or of a
    /// compiler-declared std type (`flow.must-use.discard`).
    pub must_use: Option<MustUse>,
}

/// What an impl declaration is (`crates/hd_check/DESIGN.md` (trait solver) §3.10, annotations §Templates).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ImplKind {
    /// A written implementation (or an inherent block when the trait is NONE).
    Written,
    /// `impl Tr for T by E`: delegates to the embedded field `E`.
    Delegated,
    /// `impl[T] Tr for T by Structure`: a derivation template, no coherence slot.
    Template,
    /// `impl[T < Tuple] Tr for T by Structure`: every tuple, at every size.
    TupleTemplate,
    /// `impl[T < UnionType] Tr for T by Structure`: every union type.
    UnionTemplate,
    /// `impl Tr for C by Structure`: a derivation block for one target.
    Derivation,
    /// `@derive(Tr)` on a declaration.
    Derived,
    /// `Display`, `Error` or a `From` that `@error` generates for an error
    /// type (spec 14 `annot.error.generates`): an ordinary implementation
    /// whose method bodies the checker writes (`crates/hd_mono/DESIGN.md` §13.14).
    Error,
    /// An unresolved trait impl: its target survives for error recovery only.
    Poison,
}

impl ImplKind {
    const ALL: [ImplKind; 9] = [
        ImplKind::Written,
        ImplKind::Delegated,
        ImplKind::Template,
        ImplKind::TupleTemplate,
        ImplKind::UnionTemplate,
        ImplKind::Derivation,
        ImplKind::Derived,
        ImplKind::Error,
        ImplKind::Poison,
    ];
    /// Whether the head takes a coherence slot and an impl-table row.
    #[must_use]
    pub fn is_impl(self) -> bool {
        !matches!(self, ImplKind::Template | ImplKind::Poison)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemData {
    Fn(FnSig, FnAttrs),
    Struct(Vec<Field>, TypeAttrs),
    Enum {
        shared: Vec<Field>,
        variants: Vec<Variant>,
        attrs: TypeAttrs,
    },
    Trait(TraitData),
    /// `trait_` is `DefId::NONE` for an inherent block.
    Impl {
        trait_: DefId,
        trait_args: TyList,
        /// The implementation lifetime for each lifetime parameter of the
        /// trait, in declaration order (`ref.lifetime.trait.impl-target`).
        trait_lifetimes: Vec<u16>,
        /// The implementation lifetime of each reference slot of `self_ty`.
        self_lifetimes: Vec<u16>,
        /// The implementation lifetime of each reference slot of
        /// `trait_args`, in [`hd_types::Types::ref_slots`] order, 0 where none is
        /// written; empty when none writes one
        /// (`ref.lifetime.trait.impl-argument`).
        trait_slots: Vec<u16>,
        self_ty: Ty,
        methods: Vec<(Symbol, DefId)>,
        assoc: Vec<(DefId, Ty)>,
        /// The implementation lifetime of each reference slot of each of
        /// `assoc`'s types, as `self_lifetimes`; empty where none writes one.
        assoc_lifetimes: Vec<Vec<u16>>,
        by: Option<Symbol>,
        kind: ImplKind,
        /// Carries `std.meta`'s `fills_defaults()`
        /// (`annot.impl-fact.fills-defaults`): as a derivation's source, its
        /// `build` fills each member that declares a default from it.
        fills_defaults: bool,
        /// Carries `@literal_default` (`annot.literal-default`): its target
        /// is the type a value takes when the trait is all that is known of
        /// it, as a list literal with no expected type.
        literal_default: bool,
        /// Every implementation parameter occurs directly in its self head.
        /// Cached during the existing validated head traversal; a false value
        /// conservatively forbids receiver-only diagnostic attribution.
        self_head_params: bool,
        /// The fact types the implementation names with `std.meta`'s
        /// `skips::[F]()` (`annot.impl-fact.skips`): as a derivation's
        /// walker, describer or source, it omits each member whose known
        /// facts hold a value of one of them.
        skips: Vec<Ty>,
    },
    /// A trait's or impl's method; `Self` in a trait method is the trait's
    /// parameter 0, and the trait's declared parameters follow it.
    Method {
        owner: DefId,
        sig: FnSig,
        has_body: bool,
        call: CallAttrs,
    },
    AssocType {
        owner: DefId,
        bounds: Vec<Ty>,
        /// For each of `bounds`, the owning trait's lifetime each local
        /// reference slot writes, as [`TraitData::super_lifetimes`]. Empty
        /// when none writes one.
        bound_lifetimes: Vec<Vec<u16>>,
    },
    Alias {
        body: Ty,
        /// The declared lifetime of each reference slot of `body`, in
        /// slot order (`ref.lifetime.alias`).
        lifetimes: Vec<u16>,
    },
    /// A newtype's base and what its declaration says beyond it: only
    /// `not_copy` applies.
    Newtype(Ty, TypeAttrs),
    /// A std type the compiler declares, with rules of its own and no
    /// written declaration: `List` and `Map` (`types.coll.*`) and `Suspend`
    /// (`types.suspend`), with what its declaration says beyond that: only
    /// `must_use` applies. Not a struct.
    Builtin(TypeAttrs),
    /// A public top-level binding, `pub let NAME: T = value`
    /// (`module.vis.pub.binding`), by its written type: an importer reads
    /// it from the header alone. Its storage is the global its module's
    /// init stores under the same path.
    Binding(Ty),
}

impl ItemData {
    /// An impl with no lifetimes, associated types, `by`, defaults or skips.
    pub(crate) fn impl_head(
        trait_: DefId,
        trait_args: TyList,
        self_ty: Ty,
        methods: Vec<(Symbol, DefId)>,
        kind: ImplKind,
    ) -> Self {
        Self::Impl {
            trait_,
            trait_args,
            trait_lifetimes: vec![],
            self_lifetimes: vec![],
            trait_slots: vec![],
            self_ty,
            methods,
            assoc: vec![],
            assoc_lifetimes: vec![],
            by: None,
            kind,
            fills_defaults: false,
            literal_default: false,
            self_head_params: false,
            skips: vec![],
        }
    }
}

/// Attached documentation, keyed by the relative declaration path.
pub type ItemDocs = Vec<(Vec<String>, String)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub def: DefId,
    pub name: Symbol,
    pub public: bool,
    /// The declaration's own parameters (a function's are in its `FnSig`).
    pub generics: Vec<Generic>,
    /// Attached declaration docs, keyed by relative variant/member names;
    /// an empty path is the type itself. Stored outside semantic blobs.
    pub docs: ItemDocs,
    pub data: ItemData,
    /// The uses of a bounded generic alias its written types make, which
    /// expansion leaves no trace of: each distinct set of goals once, at
    /// the first slot that writes it (`trait.bound.unsatisfied`).
    pub alias_uses: Vec<AliasUse>,
    /// The `@deprecated` and `@experimental` lines of the item and of its
    /// fields and variants (`annot.lifecycle.interface`).
    pub marks: Vec<Mark>,
}

/// A `@deprecated` or `@experimental` line (`annot.lifecycle.targets`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mark {
    /// The marked member's names below the item, as `Item::docs` keys
    /// them: a field, a variant, or a variant and its field. Empty for the
    /// item itself.
    pub member: Vec<Symbol>,
    pub kind: MarkKind,
    pub message: Option<Symbol>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkKind {
    Deprecated,
    Experimental,
}

/// `Alias[args]` written in an item's header, whose alias declares a bound
/// on a parameter: stage B asks the bounds of `args` at `slot`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AliasUse {
    /// The item's written position (`anchor` slots): 0 is its header.
    pub slot: u32,
    /// Each argument the bounds ask of, by position, and a bound with the
    /// arguments substituted: the alias's own entry may be private.
    pub goals: Vec<(u16, Ty, Ty)>,
}

/// `FnAttrs::literal_fn` of a suffix function.
pub const LITERAL_SUFFIX: u8 = 1;
/// `FnAttrs::literal_fn` of a prefix function.
pub const LITERAL_PREFIX: u8 = 2;

/// `CallAttrs::inline` of `@inline` and `@inline(.Auto)`.
pub const INLINE_AUTO: u8 = 1;
/// `CallAttrs::inline` of `@inline(.Always)`.
pub const INLINE_ALWAYS: u8 = 2;
/// `CallAttrs::inline` of `@inline(.Never)`.
pub const INLINE_NEVER: u8 = 3;
/// `CallAttrs::inline` of `@cold`.
pub const COLD: u8 = 4;

/// A callable's std-internal `@allocator` line (#3119).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AllocKind {
    /// No `@allocator` line.
    #[default]
    None,
    /// `@allocator(.Fresh)`: the call returns memory no value reached
    /// before it, and writes nothing else its caller sees.
    Fresh,
    /// `@allocator(.Free)`: the call writes only through the address its
    /// first argument gives.
    Free,
}

impl AllocKind {
    /// The byte an interface record stores.
    #[must_use]
    pub fn byte(self) -> u8 {
        match self {
            AllocKind::None => 0,
            AllocKind::Fresh => 1,
            AllocKind::Free => 2,
        }
    }

    /// The kind `byte` stores; `None` for a byte no kind writes.
    #[must_use]
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(AllocKind::None),
            1 => Some(AllocKind::Fresh),
            2 => Some(AllocKind::Free),
            _ => None,
        }
    }
}

impl Item {
    /// Whether this name itself is deprecated. A mark on a field or
    /// variant does not mark the enclosing type.
    #[must_use]
    pub fn is_deprecated(&self) -> bool {
        self.marks
            .iter()
            .any(|mark| mark.kind == MarkKind::Deprecated && mark.member.is_empty())
    }

    #[must_use]
    pub fn new(def: DefId, name: Symbol, public: bool, data: ItemData) -> Self {
        Self {
            def,
            name,
            public,
            generics: Vec::new(),
            docs: Vec::new(),
            data,
            alias_uses: Vec::new(),
            marks: Vec::new(),
        }
    }
    /// A callable's own attributes: a module-level function's or a
    /// method's; `None` for any other item.
    #[must_use]
    pub fn call(&self) -> Option<&CallAttrs> {
        match &self.data {
            ItemData::Fn(_, a) => Some(&a.call),
            ItemData::Method { call, .. } => Some(call),
            _ => None,
        }
    }
    #[must_use]
    pub fn call_mut(&mut self) -> Option<&mut CallAttrs> {
        match &mut self.data {
            ItemData::Fn(_, a) => Some(&mut a.call),
            ItemData::Method { call, .. } => Some(call),
            _ => None,
        }
    }
    /// A callable's `@intrinsic("key")`.
    #[must_use]
    pub fn intrinsic(&self) -> Option<Symbol> {
        self.call().and_then(|c| c.intrinsic)
    }
    /// The resolved operation supplied by the compiler for this declaration.
    #[must_use]
    pub fn builtin(&self) -> Option<BuiltinOp> {
        self.call().and_then(|c| c.builtin)
    }
    /// Shared inputs read without capture by a builtin declaration. As with
    /// LLVM Intrinsics.td, argument properties belong to the declaration.
    /// Callers must first select the implementation and rule out an hd body.
    /// A value-only signature has an empty mask. Unknown and mutable inputs
    /// receive no guarantee. One pass over the fixed builtin arity.
    #[must_use]
    pub fn builtin_reads(&self, pool: &InternPool) -> Option<u64> {
        self.builtin()?;
        let mut mask = 0;
        for (index, &(_, ty)) in self.sig()?.params.iter().enumerate() {
            if let TyData::Ref { mutable, .. } = pool.get(ty) {
                if mutable || index >= 64 {
                    return None;
                }
                mask |= 1 << index;
            }
        }
        Some(mask)
    }
    /// A callable's `@inline` or `@cold` choice, or 0.
    #[must_use]
    pub fn inline(&self) -> u8 {
        self.call().map_or(0, |c| c.inline)
    }
    /// A callable's `@allocator` kind.
    #[must_use]
    pub fn alloc(&self) -> AllocKind {
        self.call().map_or(AllocKind::None, |c| c.alloc)
    }
    /// Whether this callable has one checked body for each build profile.
    #[must_use]
    pub fn configured(&self) -> bool {
        self.call().is_some_and(|c| c.configured)
    }
    /// Whether this is a `@literal_default` implementation
    /// (`annot.literal-default`).
    #[must_use]
    pub fn literal_default(&self) -> bool {
        matches!(
            self.data,
            ItemData::Impl {
                literal_default: true,
                ..
            }
        )
    }
    /// The item's index flags: whether its `Self` is its first parameter,
    /// and the attributes found without its record.
    fn index_flags(&self, own: bool) -> u8 {
        u8::from(own)
            | if self.configured() { CONFIGURED } else { 0 }
            | if self.literal_default() {
                LITERAL_DEFAULT_ITEM
            } else {
                0
            }
    }
    /// A module-level function's attributes.
    #[must_use]
    pub fn fn_attrs(&self) -> Option<&FnAttrs> {
        match &self.data {
            ItemData::Fn(_, a) => Some(a),
            _ => None,
        }
    }
    /// A struct's or enum's attributes.
    #[must_use]
    pub fn type_attrs(&self) -> Option<&TypeAttrs> {
        match &self.data {
            ItemData::Struct(_, a) | ItemData::Enum { attrs: a, .. } => Some(a),
            _ => None,
        }
    }
    /// The `@must_use` line of a module-level function, a struct, an enum
    /// or a compiler-declared std type (`flow.must-use.discard`,
    /// `flow.must-use.call`); `None` for any other item.
    #[must_use]
    pub fn must_use(&self) -> Option<MustUse> {
        match &self.data {
            ItemData::Fn(_, a) => a.must_use,
            ItemData::Struct(_, a) | ItemData::Enum { attrs: a, .. } | ItemData::Builtin(a) => {
                a.must_use
            }
            _ => None,
        }
    }
    /// Attributes on all nominal values, including newtype bases.
    #[must_use]
    pub fn value_attrs(&self) -> Option<&TypeAttrs> {
        match &self.data {
            ItemData::Newtype(_, attrs) => Some(attrs),
            _ => self.type_attrs(),
        }
    }

    #[must_use]
    pub fn excludes_auto_clone(&self) -> bool {
        self.value_attrs()
            .is_some_and(|a| a.not_clone || a.has_drop)
    }

    /// What the `Copy` row reads of a type declaration
    /// (`ref.copy.structure`): its fields, payloads or base, marked when
    /// it is declared `!Copy`.
    #[must_use]
    pub fn copy_decl(&self) -> CopyDecl {
        let members = match &self.data {
            ItemData::Struct(fs, _) => fs.iter().map(|f| f.ty).collect(),
            // A value holds its payload; its variant's shared data is one
            // global every value reads (`ref.move.holds`,
            // `data.shared.no-move`).
            ItemData::Enum { variants, .. } => variants
                .iter()
                .flat_map(|v| &v.fields)
                .map(|f| f.ty)
                .collect(),
            // A newtype holds its base by value (`types.newtype.holds`).
            ItemData::Newtype(base, _) => vec![*base],
            _ => return CopyDecl::Copies,
        };
        match self.value_attrs() {
            Some(a) if a.not_copy => CopyDecl::NotCopy(members),
            _ => CopyDecl::Members(members),
        }
    }
    /// What the solver's compiler-supplied rows read of a type
    /// declaration (`crates/hd_check/DESIGN.md` (trait solver) §3.9).
    #[must_use]
    pub fn type_decl(&self) -> TypeDecl {
        match &self.data {
            ItemData::Enum { .. } => TypeDecl::Enum,
            ItemData::Newtype(base, _) => TypeDecl::Newtype(*base),
            ItemData::Struct(_, _) => TypeDecl::Struct,
            _ => TypeDecl::Builtin,
        }
    }
    /// A trait's direct supertraits; none for any other item.
    #[must_use]
    pub fn supertraits(&self) -> &[Ty] {
        match &self.data {
            ItemData::Trait(t) => &t.supers,
            _ => &[],
        }
    }
    #[must_use]
    pub fn sig(&self) -> Option<&FnSig> {
        match &self.data {
            ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => Some(s),
            _ => None,
        }
    }
    #[must_use]
    pub fn kind(&self) -> Option<HeadKind> {
        Some(match self.data {
            ItemData::Fn(_, _) => HeadKind::Fn,
            // A builtin type names a type constructor as a struct does.
            ItemData::Struct(_, _) | ItemData::Builtin(_) => HeadKind::Struct,
            ItemData::Enum { .. } => HeadKind::Enum,
            ItemData::Trait(_) => HeadKind::Trait,
            ItemData::Impl { .. } => HeadKind::Impl,
            ItemData::Alias { .. } => HeadKind::Alias,
            ItemData::Newtype(..) => HeadKind::Newtype,
            ItemData::Binding(_) => HeadKind::Binding,
            ItemData::Method { .. } | ItemData::AssocType { .. } => return None,
        })
    }
}

/// An item's head: what scopes need before any type is lowered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum HeadKind {
    Fn,
    Struct,
    Enum,
    Trait,
    Impl,
    Alias,
    Newtype,
    /// `pub let NAME: T = value` (`module.vis.pub.binding`).
    Binding,
}

impl HeadKind {
    pub(crate) const ALL: [HeadKind; 8] = [
        HeadKind::Fn,
        HeadKind::Struct,
        HeadKind::Enum,
        HeadKind::Trait,
        HeadKind::Impl,
        HeadKind::Alias,
        HeadKind::Newtype,
        HeadKind::Binding,
    ];
    /// Names a type constructor.
    #[must_use]
    pub fn is_type(self) -> bool {
        matches!(
            self,
            HeadKind::Struct | HeadKind::Enum | HeadKind::Alias | HeadKind::Newtype
        )
    }
}

/// One exported name of a module, `pub use` chains followed to the real
/// declaration (§4.9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub module: String,
    pub name: Symbol,
    pub def: DefId,
    pub kind: HeadKind,
}

/// A foreign primitive spelling that failed ordinary name resolution.
/// User declarations with these names still resolve normally.
#[must_use]
pub fn numeric_type_hint(name: &str) -> &'static str {
    if matches!(name, "isize" | "int" | "uint" | "float" | "double") {
        "; use a fixed-width numeric type such as i32, i64 or f64; indices use usize"
    } else {
        ""
    }
}

/// Where std offers a name a module did not import: the message's hint,
/// and the one path to import when there is exactly one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportHint {
    /// The text the message ends with: an `add use` naming the one path,
    /// a list of the several homes, or empty when std has none.
    pub text: String,
    /// The path a `use` imports, when std has one home for the name.
    pub path: Option<String>,
}

impl ImportHint {
    /// Attaches to the diagnostic pushed last the fix-it that adds
    /// `use <path>` to the file of `src` ([`hd_syntax::Parse::use_insertion`]),
    /// when std has one home for the name. It is exact: the name is free,
    /// or the hint would not be asked for, and the `use` binds it.
    pub fn add_fix(&self, src: &crate::Src<'_>, diags: &mut hd_diag::DiagBuf) {
        let Some(path) = &self.path else {
            return;
        };
        let place = src.parse.use_insertion(src.text);
        let nl = place.newline;
        let text = if place.after_use {
            format!("{nl}use {path}")
        } else {
            format!("use {path}{nl}{nl}")
        };
        let span = hd_base::Span {
            file: src.file,
            lo: place.at,
            hi: place.at,
        };
        diags.add_fix(
            &format!("add `use {path}`"),
            hd_diag::FixSafety::Exact,
            &[(span, &text)],
        );
    }
}

/// Public std exports by the name an import hint asks for (#1876).
/// A caller supplies one explicit index; the driver builds its shared
/// embedded-std index lazily, only when a diagnostic asks for advice.
/// Owned names let either index outlive the interner that built it.
#[derive(Debug, Default)]
pub struct ImportIndex {
    /// By name, each std export of it: its module path, its item's
    /// declaring module (with the name, the item's identity in any world
    /// that loads the same std), and whether that path is a re-export
    /// rather than the declaring module (a trait of `std.core` is named by
    /// the module that re-exports it, as Rust's std names core's).
    by_name: HashMap<String, Vec<(String, String, bool)>>,
    /// By last segment, the std modules that export something.
    by_leaf: HashMap<String, Vec<String>>,
}

/// Explicit advice for a compiler world: an existing index, or its lazy factory.
#[derive(Clone, Copy)]
pub enum ImportHints<'a> {
    Index(&'a ImportIndex),
    Lazy(&'a dyn ImportIndexSource),
}

pub trait ImportIndexSource: Sync {
    fn import_index(&self) -> &ImportIndex;
}

impl ImportHints<'_> {
    /// The index itself, built if it is lazy.
    #[must_use]
    pub fn index(&self) -> &ImportIndex {
        match self {
            Self::Index(index) => index,
            Self::Lazy(index) => index.import_index(),
        }
    }

    pub(crate) fn hint(self, name: &str, declared: Option<&str>) -> ImportHint {
        match self {
            Self::Index(index) => index.hint_of(name, declared),
            Self::Lazy(index) => index.import_index().hint_of(name, declared),
        }
    }
}

/// An explicit empty advice index for worlds with no std export source.
pub static EMPTY_IMPORT_INDEX: std::sync::LazyLock<ImportIndex> =
    std::sync::LazyLock::new(ImportIndex::default);

impl ImportIndex {
    /// Own the public names and paths; the source interner may then be dropped.
    #[must_use]
    pub fn new(names: &Names<'_>, exports: &[Export]) -> ImportIndex {
        let mut out = ImportIndex::default();
        let mut modules = hd_base::HashSet::default();
        for e in exports {
            crate::work::hint_work(1);
            // Only the import path must be public. A public re-export
            // can make a runtime declaration available to user code.
            if !e.module.starts_with("std.") || crate::lower::runtime_module(&e.module) {
                continue;
            }
            let declared = names.module_of(e.def);
            if modules.insert(e.module.as_str()) {
                let leaf = e.module.rsplit('.').next().unwrap_or(&e.module);
                out.by_leaf
                    .entry(leaf.to_owned())
                    .or_default()
                    .push(e.module.clone());
            }
            let reexport = if declared == crate::known::CORE_MODULE {
                e.module == crate::known::CORE_MODULE
            } else {
                declared != e.module
            };
            out.by_name
                .entry(names.text(e.name).to_owned())
                .or_default()
                .push((e.module.clone(), declared, reexport));
        }
        out
    }

    /// The index of `rows`, as the front stage writes it
    /// (`ImportIndex.rows` in `selfhost/src/resolve/hints.hd`), a row a
    /// line: `home NAME MODULE DECLARED REEXPORT` or `leaf NAME MODULE`.
    /// `None` when a row is neither. Cost: one pass over the rows.
    #[must_use]
    pub fn from_rows(rows: &str) -> Option<ImportIndex> {
        let mut out = ImportIndex::default();
        for row in rows.lines() {
            let words: Vec<&str> = row.split(' ').collect();
            match words[..] {
                ["home", name, module, declared, reexport @ ("0" | "1")] => out
                    .by_name
                    .entry(name.to_owned())
                    .or_default()
                    .push((module.to_owned(), declared.to_owned(), reexport == "1")),
                ["leaf", name, module] => out
                    .by_leaf
                    .entry(name.to_owned())
                    .or_default()
                    .push(module.to_owned()),
                _ => return None,
            }
        }
        Some(out)
    }

    /// The rows a hint for `name` reads: each std export of it (its
    /// module, its item's declaring module, and whether that path is a
    /// re-export), and the std modules of that name.
    #[must_use]
    pub fn candidates(&self, name: &str) -> (&[(String, String, bool)], &[String]) {
        (
            self.by_name.get(name).map_or(&[], Vec::as_slice),
            self.by_leaf.get(name).map_or(&[], Vec::as_slice),
        )
    }

    /// One name probe, plus work proportional to its matching candidates.
    #[must_use]
    pub fn hint(&self, name: &str) -> ImportHint {
        self.hint_of(name, None)
    }

    /// [`Self::hint`] for the item `name` that `declared` declares, when
    /// given: a std item a world has as a `DefId` of its own (a trait
    /// that supplies a method), which no module leaf stands for.
    #[must_use]
    pub fn hint_of(&self, name: &str, declared: Option<&str>) -> ImportHint {
        let mut items = HashMap::<&str, (bool, String)>::default();
        let mut modules = std::collections::BTreeSet::new();
        crate::work::hint_work(1);
        if let (Some(found), None) = (self.by_leaf.get(name), declared) {
            modules.extend(found.iter().cloned());
        }
        for (module, home, reexport) in self.by_name.get(name).into_iter().flatten() {
            crate::work::hint_work(1);
            if declared.is_some_and(|d| d != home) {
                continue;
            }
            let path = format!("{module}.{name}");
            let found = items.entry(home).or_insert((*reexport, path.clone()));
            if (*reexport, &path) < (found.0, &found.1) {
                *found = (*reexport, path);
            }
        }
        let mut paths: Vec<String> = items.into_values().map(|(_, path)| path).collect();
        paths.extend(modules);
        paths.sort_stable();
        paths.dedup();
        match paths.as_slice() {
            [] => ImportHint::default(),
            [path] => ImportHint {
                text: format!("; add `use {path}`"),
                path: Some(path.clone()),
            },
            _ => {
                let modules: Vec<_> = paths
                    .iter()
                    .map(|p| {
                        format!(
                            "`{}`",
                            p.rsplit_once('.').map_or(p.as_str(), |(module, _)| module)
                        )
                    })
                    .collect();
                ImportHint {
                    text: format!(
                        "; `{name}` has several public std homes: {}; add a `use` from the intended module",
                        modules.join(", ")
                    ),
                    path: None,
                }
            }
        }
    }
}

/// The type a misspelt `name` most likely meant (#2332,
/// [`hd_diag::suggest::best_match`]): a struct, enum, alias or newtype
/// that `locals` binds at byte `at` or `scope` binds, `kind` telling an
/// item's kind, or, given `params`, one of those type parameters or a
/// builtin type; without them, a struct only, as a literal names. A near candidate is looked up in `scope`, so a scope that
/// notes its lookups (#248) keys on it. Cost: one pass over the names in
/// scope, on an error only.
pub fn type_typo<'n>(
    names: &'n Names<'_>,
    (scope, locals, at): (&crate::ModuleScope, &crate::Locals, u32),
    params: Option<&[Symbol]>,
    name: &str,
    kind: impl Fn(DefId) -> Option<HeadKind>,
) -> Option<&'n str> {
    let typed = params.is_some();
    let builtins = ["never", "void"]
        .into_iter()
        .chain(Prim::ALL.iter().map(|p| p.name()))
        .filter(|_| typed);
    let params = params.unwrap_or_default();
    let visible = locals
        .items()
        .iter()
        .filter(|l| l.covers(at))
        .map(|l| l.name);
    let syms = params.iter().chain(&scope.name).copied().chain(visible);
    let candidates: Vec<&str> = syms.map(|s| names.text(s)).chain(builtins).collect();
    let builtin =
        |c: &str| typed && (c == "never" || c == "void" || Prim::ALL.iter().any(|p| p.name() == c));
    let fits = |k: HeadKind| {
        if typed {
            k.is_type()
        } else {
            k == HeadKind::Struct
        }
    };
    hd_diag::suggest::best_match(name, candidates.iter().copied(), |c| {
        let Some(s) = names.syms.find(c) else {
            return builtin(c);
        };
        let item = match locals.at(s, at) {
            Some(l) => Some(l.kind),
            None => scope
                .lookup(s)
                .filter(|b| b.kind == crate::BindingKind::Item)
                .and_then(|b| kind(DefId::from_raw(b.value))),
        };
        params.contains(&s) || builtin(c) || item.is_some_and(fits)
    })
}

/// A run's dense interface-item directory. Each unit registers its index
/// once, after attaching metadata and before publishing its frozen interface.
/// Registration reads no item records. Rows may grow while other units are
/// being checked; published rows are atomic and readers never take the writer
/// lock. Each lookup still restricts access to its own interface closure.
#[derive(Default)]
pub struct IfaceIndex {
    rows: AppendVec<AtomicU64>,
    writer: Mutex<()>,
}

impl IfaceIndex {
    const MISSING: u64 = u64::MAX;
    const AMBIGUOUS: u64 = u64::MAX - 1;

    /// Adds one frozen unit's `(DefId, item slot)` index. The driver calls
    /// this before publishing the interface's `Arc`, on cache hits and misses.
    /// `UnitId::NONE` is not a unit. Re-registering the same index is inert.
    pub fn insert(&self, unit: UnitId, iface: &UnitIface) {
        assert!(unit.get().is_some(), "an interface has a unit");
        let Some(last) = iface
            .by_def
            .keys()
            .filter_map(|d| d.get())
            .map(DefId::raw)
            .max()
        else {
            return;
        };
        // A writer that panicked left whole rows only, so the lock's data
        // stays usable.
        let _writer = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while self.rows.len() <= last {
            self.rows.push(AtomicU64::new(Self::MISSING));
        }
        for (&def, &slot) in &iface.by_def {
            if def.get().is_none() {
                continue;
            }
            let value = (u64::from(unit.raw()) << 32)
                | u64::from(u32::try_from(slot).expect("interface item slot"));
            let row = self.rows.get(def.raw()).expect("interface index row");
            let old = row.load(Ordering::Relaxed);
            row.store(
                if old == Self::MISSING || old == value {
                    value
                } else {
                    // A malformed/recovery interface may repeat an identity
                    // in another unit. Keep the old ordered search for that
                    // identity alone, including fallback after a bad record.
                    Self::AMBIGUOUS
                },
                Ordering::Release,
            );
        }
    }

    /// The sole registered location, without granting visibility to it.
    /// Missing and recovery-duplicate IDs have no unique location.
    #[must_use]
    pub fn unique_location(&self, def: DefId) -> Option<(UnitId, usize)> {
        let location = self.location(def);
        if matches!(location, Self::MISSING | Self::AMBIGUOUS) {
            return None;
        }
        Some((
            UnitId::from_raw(u32::try_from(location >> 32).ok()?),
            usize::try_from(location & u64::from(u32::MAX)).ok()?,
        ))
    }

    fn location(&self, def: DefId) -> u64 {
        self.rows
            .get(def.raw())
            .map_or(Self::MISSING, |row| row.load(Ordering::Acquire))
    }
}

/// An immutable checking context. The driver shares its dependency set
/// and reads interfaces from its once-published unit table; lookup does
/// not copy a closure or allocate a slot for every visible unit.
pub trait InterfaceContext: Sync {
    fn unit(&self, unit: UnitId) -> Option<&UnitIface>;
    fn iter(&self) -> Box<dyn Iterator<Item = &UnitIface> + '_>;
    /// The interface of the unit that holds `module`, among [`Self::iter`]'s.
    /// The default scans them; a context that knows each module's unit
    /// answers with one probe.
    fn module(&self, module: &str) -> Option<&UnitIface> {
        self.iter().find(|i| i.export_index.contains_key(module))
    }
}

pub type Interfaces<'a> = dyn InterfaceContext + 'a;

#[cfg(any(test, feature = "testing"))]
#[path = "../tests/support/interface_context.rs"]
mod context_fixtures;

/// Finds items by `DefId` across one module's own items and the
/// interfaces of its closure.
pub struct Lookup<'a> {
    pub own: &'a [Item],
    pub own_index: HashMap<DefId, usize>,
    pub ifaces: &'a Interfaces<'a>,
    index: &'a IfaceIndex,
    import_hints: ImportHints<'a>,
    /// The own items' derivation templates by trait, made on the first
    /// derivation that asks.
    templates: std::sync::OnceLock<HashMap<DefId, DefId>>,
    /// The own items' `@literal_default` implementations by trait, made
    /// on the first ask.
    literal_defaults: std::sync::OnceLock<HashMap<DefId, DefId>>,
}

/// Each trait's derivation template among `items`: the first in order.
fn templates_by_trait<'i>(items: impl Iterator<Item = &'i Item>) -> HashMap<DefId, DefId> {
    let mut out = HashMap::default();
    for it in items {
        crate::work::derive_work(1);
        if let ItemData::Impl {
            trait_,
            kind: ImplKind::Template,
            ..
        } = &it.data
        {
            out.entry(*trait_).or_insert(it.def);
        }
    }
    out
}

impl<'a> Lookup<'a> {
    /// Own items over a persistent dependency context. Only the own
    /// declarations are indexed here; inherited metadata stays shared.
    #[must_use]
    pub fn new(
        own: &'a [Item],
        context: &'a dyn InterfaceContext,
        index: &'a IfaceIndex,
        import_hints: ImportHints<'a>,
    ) -> Self {
        Self {
            own,
            own_index: own.iter().enumerate().map(|(i, it)| (it.def, i)).collect(),
            ifaces: context,
            index,
            import_hints,
            templates: std::sync::OnceLock::new(),
            literal_defaults: std::sync::OnceLock::new(),
        }
    }

    #[must_use]
    pub fn import_hint(&self, name: &str) -> ImportHint {
        self.import_hints.hint(name, None)
    }

    /// Where std exports the item `def`, named `name`, for a `use` of it
    /// ([`ImportIndex::hint_of`]).
    #[must_use]
    pub fn import_hint_of(&self, names: &Names<'_>, def: DefId, name: &str) -> ImportHint {
        self.import_hints.hint(name, Some(&names.module_of(def)))
    }

    /// The derivation template of `trait_` (`annot.template.form`): the
    /// own items' first, then the first interface's that has one. One
    /// probe per interface, against an index made once.
    #[must_use]
    pub fn template_of(&self, trait_: DefId) -> Option<DefId> {
        crate::work::derive_work(1);
        self.templates
            .get_or_init(|| templates_by_trait(self.own.iter()))
            .get(&trait_)
            .copied()
            .or_else(|| self.ifaces.iter().find_map(|f| f.template_of(trait_)))
    }
    /// The `@literal_default` implementation of `trait_`
    /// (`annot.literal-default`): one lives in the trait's own module, so
    /// the own items answer, or the interface of the trait's unit does. A
    /// trait of a REPL session (`session`) may have it in any later
    /// input, so every interface is asked, O(units).
    #[must_use]
    pub fn literal_default_of(&self, trait_: DefId, session: bool) -> Option<&'a Item> {
        let own = self.literal_defaults.get_or_init(|| {
            let mut out = HashMap::default();
            for it in self.own {
                if let ItemData::Impl {
                    trait_,
                    literal_default: true,
                    ..
                } = it.data
                {
                    out.entry(trait_).or_insert(it.def);
                }
            }
            out
        });
        if let Some(d) = own.get(&trait_) {
            return self.item(*d);
        }
        let everywhere = || {
            self.ifaces
                .iter()
                .find_map(|f| f.items.literal_default_of(trait_))
        };
        match self.index.location(trait_) {
            _ if session => everywhere(),
            IfaceIndex::AMBIGUOUS | IfaceIndex::MISSING => everywhere(),
            location => {
                let unit = u32::try_from(location >> 32).ok()?;
                self.unit(UnitId::from_raw(unit))?
                    .items
                    .literal_default_of(trait_)
            }
        }
    }
    /// The interface of `unit`, when the closure holds it.
    #[must_use]
    pub fn unit(&self, unit: UnitId) -> Option<&'a UnitIface> {
        self.ifaces.unit(unit)
    }
    #[must_use]
    pub fn item(&self, d: DefId) -> Option<&'a Item> {
        if let Some(&i) = self.own_index.get(&d) {
            return self.own.get(i);
        }
        self.interface_item(d)
    }

    /// The lifecycle marks of `d`: an item's own and its members', or a
    /// module's line when `d` is a module's path. Cost: an item lookup;
    /// a module scans each interface's few module marks.
    pub fn marks_of(&self, d: DefId) -> impl Iterator<Item = &'a Mark> + '_ {
        let item = self.item(d).map_or(&[][..], |i| i.marks.as_slice());
        let modules = item.is_empty().then(|| {
            self.ifaces.iter().flat_map(move |f| {
                f.items
                    .module_marks()
                    .iter()
                    .filter(move |(m, _)| *m == d)
                    .map(|(_, mark)| mark)
            })
        });
        item.iter().chain(modules.into_iter().flatten())
    }

    /// An interface item only, preserving first-interface recovery order.
    #[must_use]
    pub fn interface_item(&self, d: DefId) -> Option<&'a Item> {
        match self.index.location(d) {
            IfaceIndex::AMBIGUOUS => self.ifaces.iter().find_map(|f| f.item(d)),
            IfaceIndex::MISSING if d == DefId::NONE => self.ifaces.iter().find_map(|f| f.item(d)),
            IfaceIndex::MISSING => None,
            location => {
                let unit = u32::try_from(location >> 32).ok()?;
                let slot = usize::try_from(location & u64::from(u32::MAX)).ok()?;
                self.unit(UnitId::from_raw(unit))?.items.get(slot)
            }
        }
    }

    /// Whether any visible interface's item satisfies `test`. Recovery
    /// duplicates keep the old ordered scan; ordinary IDs use one index
    /// read rather than walking every interface of every caller.
    pub fn interface_satisfies(&self, d: DefId, test: impl Fn(&Item) -> bool) -> bool {
        match self.index.location(d) {
            IfaceIndex::AMBIGUOUS => self.ifaces.iter().any(|f| f.item(d).is_some_and(&test)),
            _ => self.interface_item(d).is_some_and(test),
        }
    }

    /// Failed trait declarations whose target still needs error recovery.
    #[must_use]
    pub fn poisoned_impls(&self) -> Vec<&'a Item> {
        let poisoned = |i: &&Item| {
            matches!(
                i.data,
                ItemData::Impl {
                    kind: ImplKind::Poison,
                    ..
                }
            )
        };
        let mut out: Vec<&Item> = self.own.iter().filter(poisoned).collect();
        for f in self.ifaces.iter() {
            out.extend(f.items.impls().filter(poisoned));
        }
        out
    }
}

/// The declarations the solver's compiler-supplied rows and trait-value
/// rows read (`crates/hd_check/DESIGN.md` (trait solver) §3.9, §9.3), over a context's lookup.
pub struct LookupDecls<'a> {
    pub lookup: &'a Lookup<'a>,
    pub pool: &'a InternPool,
    pub sealed: SealedTraits,
    pub paths: &'a PathTable,
    pub syms: &'a ShardedInterner,
}

/// Whether the trait `trait_` declares an associated function, a member
/// with no `self` receiver, which cannot work through a `dyn` value
/// (`trait.dyn.member.assoc-function`). `item` reads a declaration.
#[must_use]
pub fn declares_assoc_function<'i>(
    item: impl Fn(DefId) -> Option<&'i Item>,
    trait_: DefId,
) -> bool {
    let Some(ItemData::Trait(t)) = item(trait_).map(|i| &i.data) else {
        return false;
    };
    t.methods.iter().any(|(_, m)| {
        matches!(
            item(*m).map(|i| &i.data),
            Some(ItemData::Method { sig, .. })
                if !sig.receiver
        )
    })
}

impl Declarations for LookupDecls<'_> {
    fn sealed(&self) -> &SealedTraits {
        &self.sealed
    }
    fn is_const_slot(&self, def: DefId, index: usize) -> bool {
        self.lookup
            .item(def)
            .and_then(|i| i.generics.get(index))
            .is_some_and(|g| g.const_type.is_some())
    }
    fn type_decl(&self, def: DefId) -> TypeDecl {
        self.lookup
            .item(def)
            .map_or(TypeDecl::Builtin, Item::type_decl)
    }
    fn supertraits(&self, trait_: DefId) -> &[Ty] {
        self.lookup.item(trait_).map_or(&[], Item::supertraits)
    }
    fn has_unavailable_member(&self, trait_: DefId) -> bool {
        // A reference receiver is available (`trait.dyn.member.other-with-opaque`).
        declares_assoc_function(|d| self.lookup.item(d), trait_)
    }
    fn has_unavailable_reference_member(&self, trait_: DefId, mutable: bool) -> bool {
        let Some(ItemData::Trait(t)) = self.lookup.item(trait_).map(|i| &i.data) else {
            return false;
        };
        t.methods.iter().any(|(_, method)| {
            self.lookup.item(*method).and_then(Item::sig).is_some_and(|sig| {
                let required = self.lookup.item(*method).is_some_and(|i| {
                    matches!(i.data, ItemData::Method { has_body: false, .. })
                });
                // A required by-value `self` member has no body to run at
                // the reference, whose object cannot move out
                // (`trait.dyn.ref.by-value-self`).
                self.pool.has_opaque(sig.ret) || (required && sig.needs_static_call()) || !sig.receiver || sig.params.first().is_none_or(|&(_, ty)| {
                    matches!(self.pool.get(ty), TyData::Ref { mutable: true, .. } if !mutable)
                        || (required && !matches!(self.pool.get(ty), TyData::Ref { .. }))
                })
            })
        })
    }
    fn is_local(&self, def: DefId) -> bool {
        is_local_path(self.paths, def)
    }
    fn excludes_auto_clone(&self, def: DefId) -> bool {
        self.lookup.item(def).is_some_and(Item::excludes_auto_clone)
    }
    fn copy_decl(&self, def: DefId) -> CopyDecl {
        self.lookup
            .item(def)
            .map_or(CopyDecl::Copies, Item::copy_decl)
    }
    fn trait_requires_copy(&self, trait_: DefId) -> bool {
        trait_implies_copy(
            self.pool.types(),
            &|d| self.lookup.item(d),
            self.sealed.copy,
            trait_,
        )
    }
}

// ------------------------------------------------------------- the blob

/// A unit's interface (§4.10): its exported items, every impl and their
/// members, the export index with chains followed, the blob they were read
/// from or written to, and the deep hash.
#[derive(Debug)]
pub struct UnitIface {
    pub unit: String,
    pub items: Items,
    pub by_def: HashMap<DefId, usize>,
    pub exports: Vec<Export>,
    /// Each export's place in `exports`, by module path, then name: a
    /// lookup by `&str` allocates nothing, as one keyed by an owned
    /// `(String, Symbol)` pair would per call.
    pub export_index: HashMap<String, HashMap<Symbol, usize>>,
    pub blob: Arc<[u8]>,
    /// The hash of what a dependent's check can read: the blob without
    /// the impls of private types (`private_impl_items`).
    pub api_hash: Hash128,
    /// The hash of the whole blob, every impl head included: what
    /// coherence and the unit's own header check read.
    pub heads_hash: Hash128,
    pub deep_hash: Hash128,
    /// The hash of the part of the API a unit reads without naming this
    /// one ([`transitive_hash`]): what every unit whose closure holds this
    /// one folds in, where only its direct users fold `api_hash` (#2986).
    /// Zero until the driver sets it.
    pub visible_hash: Hash128,
    /// The other units whose functions or bindings the interface names
    /// ([`named_values`]), by path: a check that reads this interface
    /// reads those units whole, and the rest of what it names through
    /// their `visible_hash` (#2986). Empty until the driver sets it.
    pub value_units: Vec<String>,
    /// Where each item and written type sits: `(item, slot)` to (module
    /// index in the unit, anchor). Outside every hash; diagnostics only.
    pub spans: HashMap<(DefId, u32), (u32, crate::anchor::Anchor)>,
    /// The private-name index (`crates/hd_resolve/DESIGN.md` §4.9): each
    /// top-level declaration without `pub`, as (module path, name). A
    /// failed export lookup that finds a row is `private-import`. Outside
    /// every hash; diagnostics only.
    pub private_names: hd_base::HashSet<(String, Symbol)>,
    /// Names no use can reach through this unit: each public name whose
    /// `pub use` chain loops (`module.pub-use.chain.loop`), as (module
    /// path, name). A failed export lookup that finds a row is
    /// `re-export-loop`, reported where the loop was built, quietly
    /// through other units. Outside every hash; diagnostics only.
    pub loop_names: hd_base::HashSet<(String, Symbol)>,
    /// The names of declarations whose source holds a parse diagnostic
    /// (`grammar.recovery.item`), as (module path, name): a use of one
    /// binds poison, quietly. Part of every hash when not empty
    /// ([`UnitIface::set_broken`]); such an interface is never stored.
    pub broken_names: hd_base::HashSet<(String, Symbol)>,
    /// The hash of `private_names` and `loop_names` as their entry
    /// sections encode them: what a failed lookup reads besides the
    /// exports, so a key over the reads of a unit's header lowering
    /// takes it with the deep hash (#248). Zero until the driver sets it.
    pub names_hash: Hash128,
    /// Each trait's derivation template among the items, the first in
    /// order (`annot.template.form`), made on the first derivation that
    /// asks (#1928). Outside every hash.
    pub templates: std::sync::OnceLock<HashMap<DefId, DefId>>,
    /// The modules a REPL input's `use`s name, as (input module path,
    /// local name, module path): what the input leaves in the session
    /// besides its exports (`cli.repl.uses.other`). Empty for any other
    /// unit. Part of the API hash when not empty, since later inputs
    /// resolve names through it.
    pub module_uses: Vec<(String, String, String)>,
}

impl UnitIface {
    /// The derivation template of `trait_` among the items: one probe of
    /// an index of the template impls, made once by their tags.
    #[must_use]
    pub fn template_of(&self, trait_: DefId) -> Option<DefId> {
        self.templates
            .get_or_init(|| {
                let items = &self.items;
                templates_by_trait(
                    (0..items.len())
                        .filter(|&i| {
                            items
                                .impl_kind(i)
                                .is_some_and(|(k, _)| k == ImplKind::Template)
                        })
                        .filter_map(|i| items.get(i)),
                )
            })
            .get(&trait_)
            .copied()
    }

    #[must_use]
    pub fn item(&self, d: DefId) -> Option<&Item> {
        self.by_def.get(&d).and_then(|&i| self.items.get(i))
    }
    #[must_use]
    pub fn export(&self, module: &str, name: Symbol) -> Option<&Export> {
        self.export_index
            .get(module)
            .and_then(|names| names.get(&name))
            .and_then(|&i| self.exports.get(i))
    }

    /// Records the unit's broken names (`grammar.recovery.item`). A
    /// dependent's check reads them, as poison, so they join the heads, API
    /// and deep hashes; `mentions` are those [`unit_iface`] took. No
    /// hash changes when `rows` is empty.
    pub fn set_broken(
        &mut self,
        names: &Names<'_>,
        rows: Vec<(String, Symbol)>,
        mentions: &[(String, Hash128)],
    ) {
        if rows.is_empty() {
            return;
        }
        let mut k = StableHasher::new("iface-broken");
        k.u32(u32::try_from(rows.len()).unwrap_or(u32::MAX));
        for (module, name) in &rows {
            k.str(module);
            k.str(names.text(*name));
        }
        let rows_hash = k.finish();
        let fold = |h: Hash128| {
            let mut k = StableHasher::new("iface-broken");
            k.hash(h);
            k.hash(rows_hash);
            k.finish()
        };
        self.heads_hash = fold(self.heads_hash);
        self.api_hash = fold(self.api_hash);
        self.visible_hash = fold(self.visible_hash);
        self.deep_hash = deep_hash(self.api_hash, mentions);
        self.broken_names = rows.into_iter().collect();
    }

    /// Whether `module` declares `name` without `pub`.
    #[must_use]
    pub fn is_private(&self, module: &str, name: Symbol) -> bool {
        self.private_names.contains(&(module.to_owned(), name))
    }
}

/// The private-name index section of an interface entry: (module path,
/// name) rows, sorted.
#[must_use]
pub fn encode_private_names(names: &Names<'_>, rows: &[(String, Symbol)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(rows);
    for (module, name) in rows {
        w.str(module);
        w.str(names.text(*name));
    }
    w.bytes
}

/// The module-use section of an interface entry: (input module path,
/// local name, module path) rows.
#[must_use]
pub fn encode_module_uses(rows: &[(String, String, String)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(rows);
    for (module, local, target) in rows {
        w.str(module);
        w.str(local);
        w.str(target);
    }
    w.bytes
}

/// Reads [`encode_module_uses`].
#[must_use]
pub fn decode_module_uses(b: &[u8]) -> Option<Vec<(String, String, String)>> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let module = r.str().to_owned();
        let local = r.str().to_owned();
        let target = r.str().to_owned();
        out.push((module, local, target));
    }
    r.ok().then_some(out)
}

/// Reads [`encode_private_names`].
#[must_use]
pub fn decode_private_names(names: &Names<'_>, b: &[u8]) -> Option<Vec<(String, Symbol)>> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let module = r.str().to_owned();
        let name = names.syms.intern(r.str());
        out.push((module, name));
    }
    r.ok().then_some(out)
}

fn put_generics(w: &mut Writer, t: &mut TableWriter<'_>, gs: &[Generic]) -> StageResult<()> {
    w.len_of(gs);
    for g in gs {
        w.u32(t.sym(g.name));
        w.u32(g.bound.map_or(u32::MAX, |b| t.def(b)));
        w.len_of(&g.bounds);
        for b in &g.bounds {
            w.u32(t.ty(*b)?);
        }
        w.u32(match g.default {
            Some(d) => t.ty(d)?,
            None => u32::MAX,
        });
        let variance = match g.variance {
            1 => 0b0100,
            -1 => 0b1000,
            _ => 0,
        };
        let konst = u8::from(g.const_type.is_some()) << 5;
        let anonymous = u8::from(g.anonymous) << 6;
        let outer = u8::from(g.outer) << 7;
        w.u8(u8::from(g.row) | variance | (u8::from(g.lifetime) << 4) | konst | anonymous | outer);
        w.u32(u32::from(g.outlives));
        put_lifetime_lists(w, &g.bound_lifetimes);
        put_lifetime_lists(w, std::slice::from_ref(&g.default_lifetimes));
        if let Some(p) = g.const_type {
            w.u8(p as u8);
        }
    }
    Ok(())
}

fn get_generics(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<Generic>> {
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let name = t.sym(r.u32())?;
        let b = r.u32();
        let bound = if b == u32::MAX { None } else { Some(t.def(b)?) };
        let mut bounds = Vec::new();
        for _ in 0..r.count() {
            bounds.push(t.ty(r.u32())?);
        }
        let d = r.u32();
        let default = if d == u32::MAX { None } else { Some(t.ty(d)?) };
        let flags = r.u8();
        let outlives = u16::try_from(r.u32()).ok()?;
        let bound_lifetimes = get_lifetime_lists(r)?;
        let default_lifetimes = get_lifetime_lists(r)?.pop()?;
        let const_type = if flags & 0b10_0000 == 0 {
            None
        } else {
            Some(*Prim::ALL.get(usize::from(r.u8()))?)
        };
        out.push(Generic {
            name,
            bound,
            bounds,
            default,
            row: flags & 1 != 0,
            variance: match flags & 0b1100 {
                0b0100 => 1,
                0b1000 => -1,
                _ => 0,
            },
            lifetime: flags & 0b1_0000 != 0,
            outlives,
            bound_lifetimes,
            default_lifetimes,
            const_type,
            anonymous: flags & 0b100_0000 != 0,
            outer: flags & 0b1000_0000 != 0,
        });
    }
    Some(out)
}

/// A list of slot-lifetime lists, as [`Generic::bound_lifetimes`].
fn put_lifetime_lists(w: &mut Writer, lists: &[Vec<u16>]) {
    w.len_of(lists);
    for l in lists {
        w.len_of(l);
        for x in l {
            w.u32(u32::from(*x));
        }
    }
}

fn get_lifetime_lists(r: &mut Reader<'_>) -> Option<Vec<Vec<u16>>> {
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let mut l = Vec::new();
        for _ in 0..r.count() {
            l.push(u16::try_from(r.u32()).ok()?);
        }
        out.push(l);
    }
    Some(out)
}

fn put_sig(w: &mut Writer, t: &mut TableWriter<'_>, s: &FnSig) -> StageResult<()> {
    put_generics(w, t, &s.generics)?;
    w.len_of(&s.params);
    for (i, (n, ty)) in s.params.iter().enumerate() {
        w.u32(t.sym(*n));
        w.u32(t.ty(*ty)?);
        w.u8(u8::from(s.defaults.get(i).copied().unwrap_or(false)));
    }
    w.u32(t.ty(s.ret)?);
    w.u32(t.row_id(s.row)?);
    w.u8(u8::from(s.suspends)
        | (u8::from(s.variadic) << 1)
        | (u8::from(s.mut_self) << 2)
        | (u8::from(!s.spans.is_empty()) << 3)
        | (u8::from(s.receiver) << 4));
    w.len_of(&s.lifetimes);
    for l in &s.lifetimes {
        w.u32(u32::from(*l));
    }
    put_lifetime_lists(w, &s.fn_lifetimes);
    w.len_of(&s.paths);
    for p in &s.paths {
        w.u32(u32::from(p.slot));
        w.u32(u32::from(p.param));
        w.len_of(&p.fields);
        for f in &p.fields {
            w.u32(t.sym(*f));
        }
    }
    w.len_of(&s.wheres);
    for (p, b) in &s.wheres {
        w.u32(t.ty(*p)?);
        w.u32(t.ty(*b)?);
    }
    w.len_of(&s.crossing);
    for c in &s.crossing {
        w.u32(u32::from(c.param));
        w.u32(t.def(c.marker));
        w.u32(u32::from(c.lifetime));
    }
    if !s.spans.is_empty() {
        w.len_of(&s.spans);
        for &(param, elem) in &s.spans {
            w.u32(u32::from(param));
            w.u32(t.ty(elem)?);
        }
    }
    Ok(())
}

fn get_sig(r: &mut Reader<'_>, t: &Tables) -> Option<FnSig> {
    let generics = get_generics(r, t)?;
    let mut params = Vec::new();
    let mut defaults = Vec::new();
    for _ in 0..r.count() {
        let n = t.sym(r.u32())?;
        params.push((n, t.ty(r.u32())?));
        defaults.push(r.u8() != 0);
    }
    let ret = t.ty(r.u32())?;
    let row = RowId(*t.rows.get(r.u32() as usize)?);
    let flags = r.u8();
    let mut lifetimes = Vec::new();
    for _ in 0..r.count() {
        lifetimes.push(u16::try_from(r.u32()).ok()?);
    }
    let fn_lifetimes = get_lifetime_lists(r)?;
    let mut paths = Vec::new();
    for _ in 0..r.count() {
        let slot = u16::try_from(r.u32()).ok()?;
        let param = u16::try_from(r.u32()).ok()?;
        let fields = (0..r.count())
            .map(|_| t.sym(r.u32()))
            .collect::<Option<_>>()?;
        paths.push(ResultPath {
            slot,
            param,
            fields,
        });
    }
    let mut wheres = Vec::new();
    for _ in 0..r.count() {
        wheres.push((t.ty(r.u32())?, t.ty(r.u32())?));
    }
    let mut crossing = Vec::new();
    for _ in 0..r.count() {
        let param = u16::try_from(r.u32()).ok()?;
        let marker = t.def_or_none(r.u32())?;
        let lifetime = u16::try_from(r.u32()).ok()?;
        crossing.push(Crossing {
            param,
            marker,
            lifetime,
        });
    }
    let mut spans = Vec::new();
    if flags & 8 != 0 {
        for _ in 0..r.count() {
            spans.push((u16::try_from(r.u32()).ok()?, t.ty(r.u32())?));
        }
    }
    Some(FnSig {
        generics,
        params,
        defaults,
        ret,
        row,
        suspends: flags & 1 != 0,
        variadic: flags & 2 != 0,
        receiver: flags & 16 != 0,
        mut_self: flags & 4 != 0,
        lifetimes,
        fn_lifetimes,
        paths,
        wheres,
        crossing,
        spans,
    })
}

fn put_fields(w: &mut Writer, t: &mut TableWriter<'_>, fields: &[Field]) -> StageResult<()> {
    w.len_of(fields);
    for f in fields {
        w.u32(t.sym(f.name));
        w.u32(t.ty(f.ty)?);
        w.u8(u8::from(f.public) | (u8::from(f.has_default) << 1) | (u8::from(f.embedded) << 2));
        w.len_of(&f.lifetimes);
        for l in &f.lifetimes {
            w.u32(u32::from(*l));
        }
        w.len_of(&f.fn_lifetimes);
        for l in &f.fn_lifetimes {
            w.u32(u32::from(*l));
        }
    }
    Ok(())
}

fn get_fields(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<Field>> {
    let mut fields = Vec::new();
    for _ in 0..r.count() {
        let name = t.sym(r.u32())?;
        let ty = t.ty(r.u32())?;
        let f = r.u8();
        let mut lifetimes = Vec::new();
        for _ in 0..r.count() {
            lifetimes.push(u16::try_from(r.u32()).ok()?);
        }
        let mut fn_lifetimes = Vec::new();
        for _ in 0..r.count() {
            fn_lifetimes.push(u16::try_from(r.u32()).ok()?);
        }
        fields.push(Field {
            name,
            ty,
            public: f & 1 != 0,
            has_default: f & 2 != 0,
            embedded: f & 4 != 0,
            lifetimes,
            fn_lifetimes,
        });
    }
    Some(fields)
}

fn put_pairs(w: &mut Writer, t: &mut TableWriter<'_>, ps: &[(Symbol, DefId)]) {
    w.len_of(ps);
    for (n, d) in ps {
        w.u32(t.sym(*n));
        w.u32(t.def(*d));
    }
}

fn get_pairs(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<(Symbol, DefId)>> {
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let n = t.sym(r.u32())?;
        out.push((n, t.def(r.u32())?));
    }
    Some(out)
}

fn put_tys(w: &mut Writer, t: &mut TableWriter<'_>, tys: &[Ty]) -> StageResult<()> {
    w.len_of(tys);
    for x in tys {
        w.u32(t.ty(*x)?);
    }
    Ok(())
}

fn get_tys(r: &mut Reader<'_>, t: &Tables) -> Option<Vec<Ty>> {
    (0..r.count()).map(|_| t.ty(r.u32())).collect()
}

fn put_item(w: &mut Writer, t: &mut TableWriter<'_>, it: &Item) -> StageResult<()> {
    w.u32(t.def(it.def));
    w.u32(t.sym(it.name));
    w.u8(u8::from(it.public));
    put_generics(w, t, &it.generics)?;
    w.len_of(&it.alias_uses);
    for u in &it.alias_uses {
        w.u32(u.slot);
        w.len_of(&u.goals);
        for &(i, arg, bound) in &u.goals {
            w.u32(u32::from(i));
            w.u32(t.ty(arg)?);
            w.u32(t.ty(bound)?);
        }
    }
    w.len_of(&it.marks);
    for m in &it.marks {
        w.len_of(&m.member);
        for &name in &m.member {
            w.u32(t.sym(name));
        }
        w.u8(u8::from(m.kind == MarkKind::Experimental));
        w.u32(m.message.map_or(u32::MAX, |s| t.sym(s)));
    }
    match &it.data {
        ItemData::Fn(s, a) => {
            w.u8(0);
            put_sig(w, t, s)?;
            put_call(
                w,
                t,
                a.call,
                u8::from(a.auto_closing) << 2
                    | u8::from(a.has_facts) << 3
                    | u8::from(a.track_caller) << 4
                    | u8::from(a.reads_args) << 5
                    | u8::from(a.reads_site) << 6
                    | u8::from(a.must_use.is_some()) << 7,
            );
            w.u8(a.literal_fn);
            if let Some(m) = a.must_use {
                put_must_use(w, t, m);
            }
        }
        ItemData::Struct(fields, a) => {
            w.u8(1);
            put_fields(w, t, fields)?;
            put_type_attrs(w, t, a)?;
        }
        ItemData::Trait(td) => {
            w.u8(2);
            put_pairs(w, t, &td.methods);
            put_pairs(w, t, &td.assoc);
            put_tys(w, t, &td.supers)?;
            put_lifetime_lists(w, &td.super_lifetimes);
        }
        ItemData::Impl {
            trait_,
            trait_args,
            trait_lifetimes,
            self_lifetimes,
            trait_slots,
            self_ty,
            methods,
            assoc,
            assoc_lifetimes,
            by,
            kind,
            fills_defaults,
            literal_default,
            self_head_params,
            skips,
        } => {
            w.u8(3);
            w.u32(if *trait_ == DefId::NONE {
                u32::MAX
            } else {
                t.def(*trait_)
            });
            w.u32(t.list(*trait_args)?);
            w.len_of(trait_lifetimes);
            for l in trait_lifetimes {
                w.u32(u32::from(*l));
            }
            w.len_of(self_lifetimes);
            for l in self_lifetimes {
                w.u32(u32::from(*l));
            }
            w.len_of(trait_slots);
            for l in trait_slots {
                w.u32(u32::from(*l));
            }
            w.u32(t.ty(*self_ty)?);
            put_pairs(w, t, methods);
            w.len_of(assoc);
            for (d, x) in assoc {
                w.u32(t.def(*d));
                w.u32(t.ty(*x)?);
            }
            put_lifetime_lists(w, assoc_lifetimes);
            w.u32(by.map_or(u32::MAX, |s| t.sym(s)));
            w.u8(*kind as u8
                | if *fills_defaults { FILLS_DEFAULTS } else { 0 }
                | if *literal_default { LITERAL_DEFAULT } else { 0 }
                | if *self_head_params {
                    SELF_HEAD_PARAMS
                } else {
                    0
                });
            put_tys(w, t, skips)?;
        }
        ItemData::Method {
            owner,
            sig,
            has_body,
            call,
        } => {
            w.u8(4);
            w.u32(t.def(*owner));
            put_sig(w, t, sig)?;
            put_call(w, t, *call, u8::from(*has_body) << 2);
        }
        ItemData::Enum {
            shared,
            variants,
            attrs,
        } => {
            w.u8(5);
            put_fields(w, t, shared)?;
            w.len_of(variants);
            for v in variants {
                w.u32(t.sym(v.name));
                w.u32(t.def(v.def));
                put_fields(w, t, &v.fields)?;
            }
            put_type_attrs(w, t, attrs)?;
        }
        ItemData::AssocType {
            owner,
            bounds,
            bound_lifetimes,
        } => {
            w.u8(6);
            w.u32(t.def(*owner));
            put_tys(w, t, bounds)?;
            put_lifetime_lists(w, bound_lifetimes);
        }
        ItemData::Alias { body, lifetimes } => {
            w.u8(7);
            w.u32(t.ty(*body)?);
            w.len_of(lifetimes);
            for l in lifetimes {
                w.u32(u32::from(*l));
            }
        }
        ItemData::Newtype(x, a) => {
            w.u8(8);
            w.u32(t.ty(*x)?);
            put_type_attrs(w, t, a)?;
        }
        ItemData::Builtin(a) => {
            w.u8(9);
            put_type_attrs(w, t, a)?;
        }
        ItemData::Binding(ty) => {
            w.u8(10);
            w.u32(t.ty(*ty)?);
        }
    }
    Ok(())
}

fn get_item(r: &mut Reader<'_>, t: &Tables) -> Option<Item> {
    let def = t.def(r.u32())?;
    let name = t.sym(r.u32())?;
    let public = r.u8() != 0;
    let generics = get_generics(r, t)?;
    let alias_uses = (0..r.count())
        .map(|_| {
            Some(AliasUse {
                slot: r.u32(),
                goals: (0..r.count())
                    .map(|_| Some((u16::try_from(r.u32()).ok()?, t.ty(r.u32())?, t.ty(r.u32())?)))
                    .collect::<Option<Vec<_>>>()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let marks = (0..r.count())
        .map(|_| {
            let member = (0..r.count())
                .map(|_| t.sym(r.u32()))
                .collect::<Option<Vec<_>>>()?;
            let kind = match r.u8() {
                0 => MarkKind::Deprecated,
                1 => MarkKind::Experimental,
                _ => return None,
            };
            let i = r.u32();
            let message = if i == u32::MAX { None } else { Some(t.sym(i)?) };
            Some(Mark {
                member,
                kind,
                message,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let data = match r.u8() {
        0 => {
            let sig = get_sig(r, t)?;
            let (call, flags) = get_call(r, t)?;
            ItemData::Fn(
                sig,
                FnAttrs {
                    call,
                    auto_closing: flags & 4 != 0,
                    has_facts: flags & 8 != 0,
                    track_caller: flags & 16 != 0,
                    reads_args: flags & 32 != 0,
                    reads_site: flags & 64 != 0,
                    literal_fn: r.u8(),
                    must_use: if flags & 128 != 0 {
                        Some(get_must_use(r, t)?)
                    } else {
                        None
                    },
                },
            )
        }
        1 => ItemData::Struct(get_fields(r, t)?, get_type_attrs(r, t)?),
        2 => ItemData::Trait(TraitData {
            methods: get_pairs(r, t)?,
            assoc: get_pairs(r, t)?,
            supers: get_tys(r, t)?,
            super_lifetimes: get_lifetime_lists(r)?,
        }),
        3 => {
            let tr = r.u32();
            let trait_ = if tr == u32::MAX {
                DefId::NONE
            } else {
                t.def(tr)?
            };
            let trait_args = t.list(r.u32())?;
            let mut trait_lifetimes = Vec::new();
            for _ in 0..r.count() {
                trait_lifetimes.push(u16::try_from(r.u32()).ok()?);
            }
            let mut self_lifetimes = Vec::new();
            for _ in 0..r.count() {
                self_lifetimes.push(u16::try_from(r.u32()).ok()?);
            }
            let mut trait_slots = Vec::new();
            for _ in 0..r.count() {
                trait_slots.push(u16::try_from(r.u32()).ok()?);
            }
            let self_ty = t.ty(r.u32())?;
            let methods = get_pairs(r, t)?;
            let mut assoc = Vec::new();
            for _ in 0..r.count() {
                let d = t.def(r.u32())?;
                assoc.push((d, t.ty(r.u32())?));
            }
            let assoc_lifetimes = get_lifetime_lists(r)?;
            let b = r.u32();
            let by = if b == u32::MAX { None } else { Some(t.sym(b)?) };
            let k = r.u8();
            let kind = *ImplKind::ALL.get(usize::from(
                k & !(FILLS_DEFAULTS | LITERAL_DEFAULT | SELF_HEAD_PARAMS),
            ))?;
            ItemData::Impl {
                trait_,
                trait_args,
                trait_lifetimes,
                self_lifetimes,
                trait_slots,
                self_ty,
                methods,
                assoc,
                assoc_lifetimes,
                by,
                kind,
                fills_defaults: k & FILLS_DEFAULTS != 0,
                literal_default: k & LITERAL_DEFAULT != 0,
                self_head_params: k & SELF_HEAD_PARAMS != 0,
                skips: get_tys(r, t)?,
            }
        }
        4 => {
            let owner = t.def(r.u32())?;
            let sig = get_sig(r, t)?;
            let (call, flags) = get_call(r, t)?;
            ItemData::Method {
                owner,
                sig,
                has_body: flags & 4 != 0,
                call,
            }
        }
        5 => {
            let shared = get_fields(r, t)?;
            let mut variants = Vec::new();
            for _ in 0..r.count() {
                let name = t.sym(r.u32())?;
                let def = t.def(r.u32())?;
                variants.push(Variant {
                    name,
                    def,
                    fields: get_fields(r, t)?,
                });
            }
            ItemData::Enum {
                shared,
                variants,
                attrs: get_type_attrs(r, t)?,
            }
        }
        6 => {
            let owner = t.def(r.u32())?;
            let bounds = get_tys(r, t)?;
            let bound_lifetimes = get_lifetime_lists(r)?;
            ItemData::AssocType {
                owner,
                bounds,
                bound_lifetimes,
            }
        }
        7 => {
            let body = t.ty(r.u32())?;
            let mut lifetimes = Vec::new();
            for _ in 0..r.count() {
                lifetimes.push(u16::try_from(r.u32()).ok()?);
            }
            ItemData::Alias { body, lifetimes }
        }
        8 => ItemData::Newtype(t.ty(r.u32())?, get_type_attrs(r, t)?),
        9 => ItemData::Builtin(get_type_attrs(r, t)?),
        10 => ItemData::Binding(t.ty(r.u32())?),
        _ => return None,
    };
    Some(Item {
        def,
        name,
        public,
        generics,
        docs: Vec::new(),
        data,
        alias_uses,
        marks,
    })
}

/// In an impl record's kind byte: the impl carries `fills_defaults()`.
const FILLS_DEFAULTS: u8 = 0x80;
/// In an impl record's kind byte: the impl carries `@literal_default`.
const LITERAL_DEFAULT: u8 = 0x40;
const SELF_HEAD_PARAMS: u8 = 0x20;

/// A callable's attributes: the intrinsic key, the inline choice, the
/// allocator kind, and one flags byte whose bit 0 is `configured` and bit 1 `step`; the caller's
/// own flags take bits 2 and up.
fn put_call(w: &mut Writer, t: &mut TableWriter<'_>, c: CallAttrs, flags: u8) {
    w.u32(c.intrinsic.map_or(u32::MAX, |s| t.sym(s)));
    w.u8(c.builtin.map_or(u8::MAX, |op| op as u8));
    w.u8(c.inline);
    w.u8(c.alloc.byte());
    w.u8(flags | u8::from(c.configured) | u8::from(c.step) << 1);
}

/// Reads `put_call`'s record; returns the flags byte for the caller's bits.
fn get_call(r: &mut Reader<'_>, t: &Tables) -> Option<(CallAttrs, u8)> {
    let i = r.u32();
    let intrinsic = if i == u32::MAX { None } else { Some(t.sym(i)?) };
    let b = r.u8();
    let builtin = if b == u8::MAX {
        None
    } else {
        Some(BuiltinOp::from_byte(b)?)
    };
    let inline = r.u8();
    let alloc = AllocKind::from_byte(r.u8())?;
    let flags = r.u8();
    let call = CallAttrs {
        intrinsic,
        builtin,
        inline,
        alloc,
        configured: flags & 1 != 0,
        step: flags & 2 != 0,
    };
    Some((call, flags))
}

/// A `@must_use` line, whose presence a flag bit of its owner records:
/// its message's symbol, or `u32::MAX` for a bare line.
fn put_must_use(w: &mut Writer, t: &mut TableWriter<'_>, m: MustUse) {
    w.u32(m.message.map_or(u32::MAX, |s| t.sym(s)));
}

fn get_must_use(r: &mut Reader<'_>, t: &Tables) -> Option<MustUse> {
    let i = r.u32();
    let message = if i == u32::MAX { None } else { Some(t.sym(i)?) };
    Some(MustUse { message })
}

/// A struct's, enum's, newtype's or compiler-declared type's attributes.
/// The common case, none at all, is one byte; otherwise bit 1 adds
/// `targets`, bit 2 `fact_pattern` and bit 3 `must_use`. Bits 4 and 5 mark `!Clone` and Drop.
fn put_type_attrs(w: &mut Writer, t: &mut TableWriter<'_>, a: &TypeAttrs) -> StageResult<()> {
    let flags = u8::from(a.not_copy)
        | if a.targets.is_some() { 2 } else { 0 }
        | if a.fact_pattern.is_some() { 4 } else { 0 }
        | if a.must_use.is_some() { 8 } else { 0 }
        | (u8::from(a.not_clone) << 4)
        | (u8::from(a.has_drop) << 5);
    w.u8(flags);
    if let Some(m) = a.targets {
        w.u32(u32::from(m));
    }
    if let Some(p) = a.fact_pattern {
        w.u32(t.ty(p)?);
    }
    if let Some(m) = a.must_use {
        put_must_use(w, t, m);
    }
    Ok(())
}

fn get_type_attrs(r: &mut Reader<'_>, t: &Tables) -> Option<TypeAttrs> {
    let flags = r.u8();
    let targets = if flags & 2 != 0 {
        Some(u16::try_from(r.u32()).ok()?)
    } else {
        None
    };
    let fact_pattern = if flags & 4 != 0 {
        Some(t.ty(r.u32())?)
    } else {
        None
    };
    let must_use = if flags & 8 != 0 {
        Some(get_must_use(r, t)?)
    } else {
        None
    };
    Some(TypeAttrs {
        targets,
        fact_pattern,
        not_copy: flags & 1 != 0,
        not_clone: flags & 16 != 0,
        has_drop: flags & 32 != 0,
        must_use,
    })
}

/// Documentation is an auxiliary entry section: never part of API, head,
/// coherence or deep hashes, even when its text changes generated bodies.
#[must_use]
pub fn encode_docs(items: &[Item]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(items);
    for item in items {
        w.len_of(&item.docs);
        for (path, text) in &item.docs {
            w.len_of(path);
            for segment in path {
                w.str(segment);
            }
            w.str(text);
        }
    }
    w.bytes
}

/// Encodes items and exports: entry-local tables, then the records. The
/// bytes depend only on content: items in their given (module, source)
/// order, exports sorted by (module, name).
pub fn encode_items<'a>(
    names: &Names<'_>,
    items: impl IntoIterator<Item = &'a Item>,
    exports: &[Export],
    module_marks: &[(DefId, Mark)],
) -> StageResult<Vec<u8>> {
    encode_records(names, items, exports.iter().collect(), module_marks)
}

// Like rustc_metadata's encoder, write records from borrowed declarations.
// cost: one visit per selected item, plus the existing export sort. Emit
// the count with the finished index so a filtered view needs no prepass.
fn encode_records<'a>(
    names: &Names<'_>,
    items: impl IntoIterator<Item = &'a Item>,
    mut ex: Vec<&Export>,
    module_marks: &[(DefId, Mark)],
) -> StageResult<Vec<u8>> {
    let mut t = TableWriter::new(names.pool, names.paths, names.syms);
    // The records, each at an offset the index names, so one decodes alone.
    let mut body = Writer::default();
    let mut index = Writer::default();
    let mut count = 0_u32;
    for it in items {
        // Each record occupies at least one byte in the u32-offset blob.
        count += 1;
        index.u32(t.def(it.def));
        index.u32(u32::try_from(body.bytes.len()).expect("blob"));
        index.u8(impl_tag(it));
        let (own, params) = param_names(it);
        index.u8(it.index_flags(own));
        index.len_of(params);
        for g in params {
            index.u32(t.sym(g.name));
        }
        put_item(&mut body, &mut t, it)?;
    }
    let mut w = Writer::default();
    ex.sort_stable_by(|a, b| {
        (a.module.as_str(), names.text(a.name)).cmp(&(b.module.as_str(), names.text(b.name)))
    });
    w.len_of(&ex);
    for e in ex {
        w.str(&e.module);
        w.u32(t.sym(e.name));
        w.u32(t.def(e.def));
        w.u8(e.kind as u8);
    }
    w.len_of(module_marks);
    for (module, mark) in module_marks {
        w.u32(t.def(*module));
        w.u8(u8::from(mark.kind == MarkKind::Experimental));
        w.u32(mark.message.map_or(u32::MAX, |s| t.sym(s)));
    }
    let mut out = Writer::default();
    t.write(&mut out);
    out.u32(count);
    out.bytes.extend_from_slice(&index.bytes);
    out.blob(&body.bytes);
    out.bytes.extend_from_slice(&w.bytes);
    Ok(out.bytes)
}

/// One item's fingerprint and the declarations its record names: the hash
/// of its record as [`encode_items`] writes it, with tables of its own, so
/// paths, symbols and types are named by content, not by their positions
/// in a module's blob; and every path those tables hold (each with its
/// ancestors). An item added to or removed from the module leaves the
/// others' fingerprints as they were, as rustc's per-item `hir_owner`
/// hashes do. A type `hashed` gives a hash for is written as that hash,
/// not its rows, and listed in `tys` instead of adding its paths, so over
/// a memo of type hashes the cost is the record's own words.
pub fn item_fingerprint(
    names: &Names<'_>,
    it: &Item,
    hashed: &dyn Fn(Ty) -> Option<Hash128>,
) -> StageResult<ItemFingerprint> {
    let mut t = TableWriter::hashing(names.pool, names.paths, names.syms, hashed);
    let mut body = Writer::default();
    body.u32(t.def(it.def));
    body.u8(impl_tag(it));
    let (own, params) = param_names(it);
    body.u8(it.index_flags(own));
    body.len_of(params);
    for g in params {
        body.u32(t.sym(g.name));
    }
    put_item(&mut body, &mut t, it)?;
    let mut w = Writer::default();
    t.write(&mut w);
    w.bytes.extend_from_slice(&body.bytes);
    let mut h = StableHasher::new("item-fingerprint-v1");
    h.bytes(&w.bytes);
    Ok(ItemFingerprint {
        hash: h.finish(),
        paths: t.paths().collect(),
        tys: t.hashed_tys().to_vec(),
        rows: t.ty_rows(),
    })
}

/// What [`item_fingerprint`] gives: the record's hash, the paths its
/// tables hold, the types it wrote as their hash, and how many type rows
/// it wrote (its work).
pub struct ItemFingerprint {
    pub hash: Hash128,
    pub paths: Vec<PathId>,
    pub tys: Vec<Ty>,
    pub rows: usize,
}

/// An item's index tag: its impl kind's position in `ImplKind::ALL`, with
/// `INHERENT` set for an inherent block; `TRAIT` for a trait; else
/// `NOT_IMPL`.
fn impl_tag(item: &Item) -> u8 {
    match &item.data {
        ItemData::Impl { kind, trait_, .. } => {
            let at = ImplKind::ALL.iter().position(|k| k == kind).unwrap_or(0);
            u8::try_from(at).unwrap_or(0) | if *trait_ == DefId::NONE { INHERENT } else { 0 }
        }
        ItemData::Trait(_) => TRAIT,
        _ => NOT_IMPL,
    }
}

const NOT_IMPL: u8 = 0xff;
const TRAIT: u8 = 0xfe;
const INHERENT: u8 = 0x80;
/// In an item's index flags: the item is `configured`, read without its record.
const CONFIGURED: u8 = 2;
/// In an item's index flags: the item is a `@literal_default`
/// implementation, found without its record.
const LITERAL_DEFAULT_ITEM: u8 = 4;

/// The generic parameters `record_params` names for an item, and whether
/// its own `Self` comes first (a trait's).
fn param_names(item: &Item) -> (bool, &[Generic]) {
    match &item.data {
        ItemData::Fn(sig, _) | ItemData::Method { sig, .. } => (false, &sig.generics),
        ItemData::Trait(_) => (true, &item.generics),
        _ => (false, &item.generics),
    }
}

/// Decodes items and exports into this run; `None` on a malformed blob (a miss).
#[must_use]
pub fn decode_items(names: &Names<'_>, bytes: &[u8]) -> Option<(Vec<Item>, Vec<Export>)> {
    let (items, exports) = decode_lazy(names, Arc::from(bytes))?;
    let n = u64::try_from(items.len()).unwrap_or(u64::MAX);
    hd_base::work::add(hd_base::work::Counter::ItemDecodes, n);
    let all = (0..items.len())
        .map(|i| items.get(i).cloned())
        .collect::<Option<Vec<Item>>>()?;
    Some((all, exports))
}

/// Reads a blob's tables, item index and exports into this run, and
/// leaves each item record to decode on first use (`Items`,
/// docs/compiler/data-structures.md §3.9.1). The items' parameter names
/// are recorded now, as an eager decode records them.
#[must_use]
pub fn decode_lazy(names: &Names<'_>, bytes: Arc<[u8]>) -> Option<(Items, Vec<Export>)> {
    let whole = 0..bytes.len();
    decode_lazy_in(names, bytes, whole)
}

/// `decode_lazy` of the blob at `range` of `bytes`, which it keeps instead of
/// copying the blob out.
#[must_use]
pub fn decode_lazy_in(
    names: &Names<'_>,
    bytes: Arc<[u8]>,
    range: std::ops::Range<usize>,
) -> Option<(Items, Vec<Export>)> {
    let start = range.start;
    let mut r = Reader::new(bytes.get(range)?);
    let t = Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let n = r.count();
    let (mut defs, mut offsets, mut tags) = (
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
    );
    let (mut configured, mut literal_defaults) = (Vec::new(), Vec::new());
    for i in 0..n {
        let def = t.def(r.u32())?;
        offsets.push(r.u32());
        tags.push(r.u8());
        let flags = r.u8();
        let own = flags & 1 != 0;
        if flags & CONFIGURED != 0 {
            configured.push(u32::try_from(i).ok()?);
        }
        if flags & LITERAL_DEFAULT_ITEM != 0 {
            literal_defaults.push(u32::try_from(i).ok()?);
        }
        let owner = PathId::from_raw(def.raw());
        if own {
            names.paths.set_param_name(owner, 0, "Self");
        }
        for i in 0..r.count() {
            let name = t.sym(r.u32())?;
            let index = u16::from(own) + u16::try_from(i).unwrap_or(u16::MAX);
            names.paths.set_param_name(owner, index, names.text(name));
        }
        defs.push(def);
    }
    let body = r.blob();
    let base = start + r.pos() - body.len();
    let mut exports = Vec::new();
    for _ in 0..r.count() {
        let module = r.str().to_owned();
        let name = t.sym(r.u32())?;
        let def = t.def(r.u32())?;
        let kind = *HeadKind::ALL.get(r.u8() as usize)?;
        exports.push(Export {
            module,
            name,
            def,
            kind,
        });
    }
    let mut module_marks = Vec::new();
    for _ in 0..r.count() {
        let module = t.def(r.u32())?;
        let kind = match r.u8() {
            0 => MarkKind::Deprecated,
            1 => MarkKind::Experimental,
            _ => return None,
        };
        let i = r.u32();
        let message = if i == u32::MAX { None } else { Some(t.sym(i)?) };
        let mark = Mark {
            member: Vec::new(),
            kind,
            message,
        };
        module_marks.push((module, mark));
    }
    if !r.ok() {
        return None;
    }
    let source = Some(Source {
        bytes,
        tables: t,
        base,
        offsets,
        docs: Vec::new(),
    });
    let mut items = Items::with_source(defs, tags, source);
    items.configured = configured;
    items.literal_defaults = literal_defaults;
    items.module_marks = module_marks;
    Some((items, exports))
}

/// Where a lazily decoded item's records are: the blob, its tables in
/// this run, and each record's offset in the item region at `base`.
#[derive(Debug)]
struct Source {
    bytes: Arc<[u8]>,
    tables: Tables,
    base: usize,
    offsets: Vec<u32>,
    docs: Vec<ItemDocs>,
}

/// The nominal type and the trait of a `@derive` implementation.
#[must_use]
pub fn derived_target(item: &Item, pool: &InternPool) -> Option<(DefId, DefId)> {
    let ItemData::Impl {
        trait_,
        self_ty,
        kind: ImplKind::Derived,
        ..
    } = &item.data
    else {
        return None;
    };
    match pool.get(*self_ty) {
        TyData::Adt(AdtId::Declared(def), _) => Some((def, *trait_)),
        _ => None,
    }
}

/// A unit interface's items, by position: each decoded from the blob on
/// first use (docs/compiler/data-structures.md §3.9.1), or given whole when the
/// interface was built in this run. `decoded` counts the records read.
#[derive(Debug, Default)]
pub struct Items {
    defs: Vec<DefId>,
    /// Each item's `impl_tag`, so an impl is found without its record.
    tags: Vec<u8>,
    /// The positions of the `configured` items, so one is found without its record.
    configured: Vec<u32>,
    /// The positions of the `@literal_default` implementations, likewise.
    literal_defaults: Vec<u32>,
    /// The lifecycle lines of the unit's modules, by module path
    /// (`annot.lifecycle.module`).
    module_marks: Vec<(DefId, Mark)>,
    slots: Vec<std::sync::OnceLock<Option<Item>>>,
    source: Option<Source>,
    decoded: std::sync::atomic::AtomicUsize,
    /// The positions of the `@derive` implementations by their target, made
    /// on the first ask.
    derived: std::sync::OnceLock<HashMap<DefId, Vec<u32>>>,
}

impl Items {
    /// Items built in this run.
    #[must_use]
    pub fn new(items: Vec<Item>) -> Self {
        let defs = items.iter().map(|i| i.def).collect();
        let tags = items.iter().map(impl_tag).collect();
        let positions = |keep: fn(&Item) -> bool| {
            (0..items.len())
                .filter(|&i| keep(&items[i]))
                // ruled out: more than 2^32 items; `encode_items` indexes them in u32 words.
                .map(|i| u32::try_from(i).expect("items"))
                .collect()
        };
        let configured = positions(Item::configured);
        let literal_defaults = positions(Item::literal_default);
        let slots = items
            .into_iter()
            .map(|i| std::sync::OnceLock::from(Some(i)))
            .collect();
        Self {
            defs,
            tags,
            configured,
            literal_defaults,
            module_marks: Vec::new(),
            slots,
            source: None,
            decoded: std::sync::atomic::AtomicUsize::new(0),
            derived: std::sync::OnceLock::new(),
        }
    }

    fn with_source(defs: Vec<DefId>, tags: Vec<u8>, source: Option<Source>) -> Self {
        let slots = defs.iter().map(|_| std::sync::OnceLock::new()).collect();
        Self {
            defs,
            tags,
            configured: Vec::new(),
            literal_defaults: Vec::new(),
            module_marks: Vec::new(),
            slots,
            source,
            decoded: std::sync::atomic::AtomicUsize::new(0),
            derived: std::sync::OnceLock::new(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// The lifecycle lines of the unit's modules, each under its module's
    /// path as a `DefId`.
    #[must_use]
    pub fn module_marks(&self) -> &[(DefId, Mark)] {
        &self.module_marks
    }

    /// Sets [`Self::module_marks`] of items built in this run.
    pub fn set_module_marks(&mut self, marks: Vec<(DefId, Mark)>) {
        self.module_marks = marks;
    }

    /// Out of line, so its coverage counters are this crate's: a copy
    /// inlined into a caller's crate (a release build's small functions)
    /// counts apart.
    #[must_use]
    #[inline(never)]
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// The items' definitions, in order, without decoding a record.
    #[must_use]
    pub fn defs(&self) -> &[DefId] {
        &self.defs
    }

    /// Item `i`, decoded on first use; `None` past the end or for a
    /// malformed record.
    #[must_use]
    pub fn get(&self, i: usize) -> Option<&Item> {
        self.slots
            .get(i)?
            .get_or_init(|| {
                let src = self.source.as_ref()?;
                let at = src.base + *src.offsets.get(i)? as usize;
                self.decoded
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut item = get_item(&mut Reader::new(src.bytes.get(at..)?), &src.tables)?;
                item.docs = src.docs.get(i).cloned().unwrap_or_default();
                Some(item)
            })
            .as_ref()
    }

    /// Attaches the auxiliary doc section without changing semantic hashes.
    /// This must run before any lazy item is read.
    pub fn attach_docs(&mut self, bytes: &[u8]) -> Option<()> {
        let mut r = Reader::new(bytes);
        let count = r.count();
        if count != self.len() {
            return None;
        }
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            let mut docs = Vec::new();
            for _ in 0..r.count() {
                let path = (0..r.count()).map(|_| r.str().to_owned()).collect();
                docs.push((path, r.str().to_owned()));
            }
            rows.push(docs);
        }
        if !r.ok() || !r.at_end() {
            return None;
        }
        for (slot, docs) in self.slots.iter_mut().zip(&rows) {
            if let Some(Some(item)) = slot.get_mut() {
                item.docs.clone_from(docs);
            }
        }
        if let Some(src) = &mut self.source {
            src.docs = rows;
        }
        Some(())
    }

    /// Item `i`'s impl kind, and whether it is an inherent block, read
    /// from the index: `None` for an item that is not an impl.
    #[must_use]
    pub fn impl_kind(&self, i: usize) -> Option<(ImplKind, bool)> {
        let tag = *self.tags.get(i)?;
        if tag == NOT_IMPL || tag == TRAIT {
            return None;
        }
        let kind = *ImplKind::ALL.get(usize::from(tag & !INHERENT))?;
        Some((kind, tag & INHERENT != 0))
    }

    /// The impls, in order, decoding only their records.
    pub fn impls(&self) -> impl Iterator<Item = &Item> {
        (0..self.len())
            .filter(|&i| self.impl_kind(i).is_some())
            .filter_map(|i| self.get(i))
    }

    /// The `@derive` implementations of the type `target`, in order. Cost:
    /// one lookup; the first ask of a unit's items indexes them, one
    /// decoded record per derived implementation.
    pub fn derived_of(&self, target: DefId, pool: &InternPool) -> impl Iterator<Item = &Item> {
        let index = self.derived.get_or_init(|| {
            let mut index: HashMap<DefId, Vec<u32>> = HashMap::default();
            for i in 0..self.len() {
                if !matches!(self.impl_kind(i), Some((ImplKind::Derived, _))) {
                    continue;
                }
                crate::work::derive_work(1);
                let target = self.get(i).and_then(|item| derived_target(item, pool));
                if let (Some((target, _)), Ok(i)) = (target, u32::try_from(i)) {
                    index.entry(target).or_default().push(i);
                }
            }
            index
        });
        crate::work::derive_work(1);
        let rows = index.get(&target).map_or(&[][..], Vec::as_slice);
        rows.iter().filter_map(|&i| self.get(i as usize))
    }

    /// The `configured` items, in order, decoding only their records.
    pub fn configured(&self) -> impl Iterator<Item = &Item> {
        self.configured.iter().filter_map(|i| self.get(*i as usize))
    }

    /// The `@literal_default` implementation of `trait_` among the items
    /// (`annot.literal-default`), decoding only the marked records.
    #[must_use]
    pub fn literal_default_of(&self, trait_: DefId) -> Option<&Item> {
        self.literal_defaults
            .iter()
            .filter_map(|i| self.get(*i as usize))
            .find(|it| matches!(it.data, ItemData::Impl { trait_: t, .. } if t == trait_))
    }

    /// The traits, in order, decoding only their records.
    pub fn traits(&self) -> impl Iterator<Item = &Item> {
        (0..self.len())
            .filter(|&i| self.tags.get(i) == Some(&TRAIT))
            .filter_map(|i| self.get(i))
    }

    /// How many records of items other than impls and traits were
    /// decoded: the ones a run asked for by definition.
    #[must_use]
    pub fn decoded_other(&self) -> usize {
        if self.source.is_none() {
            return 0;
        }
        (0..self.len())
            .filter(|&i| self.tags.get(i) == Some(&NOT_IMPL))
            .filter(|&i| self.slots.get(i).is_some_and(|s| s.get().is_some()))
            .count()
    }

    /// Every item, in order, each decoded on first use.
    pub fn iter(&self) -> impl Iterator<Item = &Item> {
        (0..self.len()).filter_map(|i| self.get(i))
    }

    /// How many records were decoded from the blob.
    #[must_use]
    pub fn decoded(&self) -> usize {
        self.decoded.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl<'a> IntoIterator for &'a Items {
    type Item = &'a Item;
    type IntoIter = Box<dyn Iterator<Item = &'a Item> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

/// `deep_hash(F) = H("deep", api_hash(F), sorted [(path(G), deep_hash(G))
/// for G in mentions(F)])` (§4.11.3).
#[must_use]
pub fn deep_hash(api_hash: Hash128, mentions: &[(String, Hash128)]) -> Hash128 {
    let mut m: Vec<&(String, Hash128)> = mentions.iter().collect();
    m.sort_stable();
    let mut h = StableHasher::new("deep");
    h.hash(api_hash);
    h.u32(u32::try_from(m.len()).expect("mentions"));
    for (p, d) in m {
        h.str(p);
        h.hash(*d);
    }
    h.finish()
}

/// The hash of what a unit reads of another without naming it (#2986):
/// every item but a free function and a public binding, and every
/// re-export. Method lookup, the trait solver, and the hint that names a
/// trait to `use` read the implementations of the whole closure
/// (`names.member.known-impl`), and through them their traits, members
/// and types. A free function or a binding is read only by its name: by
/// a unit that uses its module, which reads its `api_hash`, or through
/// a `pub use` of it, which lists the declaring unit among the
/// re-exporter's [`named_values`] units.
/// `items` are what a dependent reads, without the impls of private
/// types, as `api_hash` covers them. Cost: one encoding of `items`.
pub fn transitive_hash<'a>(
    names: &Names<'_>,
    items: impl IntoIterator<Item = &'a Item>,
    exports: &[Export],
    module_uses: &[(String, String, String)],
) -> StageResult<Hash128> {
    let mut own = hd_base::HashSet::default();
    let mut reached = Vec::new();
    for item in items {
        own.insert(item.def);
        if !matches!(item.data, ItemData::Fn(..) | ItemData::Binding(_)) {
            reached.push(item);
        }
    }
    let reexports = exports.iter().filter(|e| !own.contains(&e.def)).collect();
    let mut k = StableHasher::new("iface-transitive");
    k.bytes(&encode_records(names, reached, reexports, &[])?);
    k.bytes(&encode_module_uses(module_uses));
    Ok(k.finish())
}

/// What other units may see: public items, every impl, the members of
/// both, and each private type declaration their headers reach, at any
/// depth. A dependent's solver walks a public type's fields into a private
/// one for `Copy` and the markers (`ref.copy.structure`,
/// `module.marker.structural`), as rustc's metadata keeps every ADT; it
/// cannot name one, since only `exports` bind names. Cost: one pass over
/// the kept headers' types, each type once.
#[must_use]
pub fn interface_items(pool: &InternPool, mut items: Vec<Item>) -> Vec<Item> {
    let by_def: HashMap<DefId, usize> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (it.def, i))
        .collect();
    let mut keep = vec![false; items.len()];
    let (mut defs, mut tys) = (Vec::new(), Vec::new());
    for (i, it) in items.iter().enumerate() {
        if it.public || matches!(it.data, ItemData::Impl { .. }) {
            keep[i] = true;
            header_parts(pool, it, &mut defs, &mut tys);
        }
    }
    let mut seen = hd_base::HashSet::default();
    while let Some(t) = tys.pop() {
        if !seen.insert(t) {
            continue;
        }
        let mut named = Vec::new();
        ty_parts(pool, t, &mut named, &mut tys);
        for d in named {
            let Some(&j) = by_def.get(&d) else { continue };
            let it = &items[j];
            if !keep[j]
                && matches!(
                    it.data,
                    ItemData::Struct(..)
                        | ItemData::Enum { .. }
                        | ItemData::Newtype(..)
                        | ItemData::Alias { .. }
                )
            {
                keep[j] = true;
                header_parts(pool, it, &mut defs, &mut tys);
            }
        }
    }
    // Compact the caller's vector in source order. Each item has one
    // keep bit at its original index, including private dependencies.
    let mut keep = keep.into_iter();
    items.retain(|_| keep.next() == Some(true));
    items
}

/// The impls among `all` (a unit's items) whose target or trait is a
/// private declaration of the unit, and their members: only
/// coherence and the unit's own checks read them, so they stay out of
/// `api_hash` (`crates/hd_resolve/DESIGN.md` §4.10, "Two hashes, two
/// readers"). A target is private when its head is a private type; a
/// type in an argument does not count, which keeps more in the hash.
#[must_use]
pub fn private_impl_items(pool: &InternPool, all: &[Item]) -> hd_base::HashSet<DefId> {
    let private: hd_base::HashSet<DefId> = all
        .iter()
        .filter(|i| {
            !i.public
                && !matches!(
                    i.data,
                    ItemData::Impl { .. } | ItemData::Method { .. } | ItemData::AssocType { .. }
                )
        })
        .map(|i| i.def)
        .collect();
    let mut out = hd_base::HashSet::default();
    for i in all {
        if let ItemData::Impl {
            trait_, self_ty, ..
        } = &i.data
        {
            let head = match pool.get(*self_ty) {
                TyData::Adt(AdtId::Declared(def), _) => Some(def),
                _ => None,
            };
            if private.contains(trait_) || head.is_some_and(|d| private.contains(&d)) {
                out.insert(i.def);
            }
        }
    }
    for i in all {
        if let ItemData::Method { owner, .. } | ItemData::AssocType { owner, .. } = &i.data
            && out.contains(owner)
        {
            out.insert(i.def);
        }
    }
    out
}

/// The functions and bindings among the items a set of interface items
/// names ([`mentioned_defs`]): each export of one, its own or re-exported,
/// and the owner of each closure type its headers write. Every other item
/// it names is a type, a trait or an associated type, which
/// [`transitive_hash`] covers; one of these is read only through the
/// interface that names it, so a check that reads that interface reads
/// the unit that declares it whole (#2986).
#[must_use]
pub fn named_values<'a>(
    pool: &InternPool,
    items: impl IntoIterator<Item = &'a Item>,
    exports: &[Export],
) -> Vec<DefId> {
    let mut out: Vec<DefId> = exports
        .iter()
        .filter(|e| matches!(e.kind, HeadKind::Fn | HeadKind::Binding))
        .map(|e| e.def)
        .collect();
    let mut stack = Vec::new();
    let mut defs = Vec::new();
    for it in items {
        header_parts(pool, it, &mut defs, &mut stack);
    }
    let mut seen = hd_base::HashSet::default();
    while let Some(t) = stack.pop() {
        if !seen.insert(t) {
            continue;
        }
        if let TyData::Closure { item, .. } = pool.get(t) {
            out.push(item);
        }
        pool.types().children(t, &mut stack);
    }
    out.sort_stable_by_key(|d| d.raw());
    out.dedup();
    out
}

/// Every item a set of interface items names, in first-mention order:
/// the units of these are the interface's `mentions` (§4.11.3).
#[must_use]
pub fn mentioned_defs<'a>(
    pool: &InternPool,
    items: impl IntoIterator<Item = &'a Item>,
    exports: &[Export],
) -> Vec<DefId> {
    let mut out = Vec::new();
    let mut seen = hd_base::HashSet::default();
    let mut push = |d: DefId, out: &mut Vec<DefId>| {
        if d != DefId::NONE && seen.insert(d) {
            out.push(d);
        }
    };
    let mut tys = Vec::new();
    let mut defs = Vec::new();
    for it in items {
        header_parts(pool, it, &mut defs, &mut tys);
        for d in defs.drain(..) {
            push(d, &mut out);
        }
    }
    for e in exports {
        push(e.def, &mut out);
    }
    let mut stack = tys;
    let mut seen_ty = hd_base::HashSet::default();
    while let Some(t) = stack.pop() {
        if !seen_ty.insert(t) {
            continue;
        }
        ty_parts(pool, t, &mut defs, &mut stack);
        for d in defs.drain(..) {
            push(d, &mut out);
        }
    }
    out
}

/// The written types of `it`'s header, onto `tys`, and the items it
/// names outside them (an impl's trait), onto `defs`: where
/// [`mentioned_defs`] starts.
pub fn header_parts(pool: &InternPool, it: &Item, defs: &mut Vec<DefId>, tys: &mut Vec<Ty>) {
    let gens = |gs: &[Generic], tys: &mut Vec<Ty>| {
        for g in gs {
            tys.extend(g.bounds.iter().copied());
            tys.extend(g.default);
        }
    };
    gens(&it.generics, tys);
    match &it.data {
        ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => {
            gens(&s.generics, tys);
            tys.extend(s.params.iter().map(|p| p.1));
            tys.push(s.ret);
            tys.extend(pool.row_data(s.row).keys);
        }
        ItemData::Struct(fs, _) => tys.extend(fs.iter().map(|f| f.ty)),
        ItemData::Enum {
            shared, variants, ..
        } => {
            tys.extend(shared.iter().map(|f| f.ty));
            for v in variants {
                tys.extend(v.fields.iter().map(|f| f.ty));
            }
        }
        ItemData::Trait(t) => tys.extend(t.supers.iter().copied()),
        ItemData::Impl {
            trait_,
            trait_args,
            self_ty,
            assoc,
            ..
        } => {
            defs.push(*trait_);
            tys.extend(pool.list_items(*trait_args));
            tys.push(*self_ty);
            tys.extend(assoc.iter().map(|a| a.1));
        }
        ItemData::AssocType { bounds, .. } => tys.extend(bounds.iter().copied()),
        ItemData::Alias { body, .. } | ItemData::Newtype(body, _) | ItemData::Binding(body) => {
            tys.push(*body);
        }
        ItemData::Builtin(_) => {}
    }
}

/// The items the type `t` names itself, onto `defs` (`DefId::NONE` may
/// be among them), and the types it is made of, onto `tys`: one step of
/// [`mentioned_defs`]'s walk.
pub fn ty_parts(pool: &InternPool, t: Ty, defs: &mut Vec<DefId>, tys: &mut Vec<Ty>) {
    match pool.get(t) {
        TyData::Adt(def, _) => defs.extend(def.get()),
        TyData::TraitValue { def, .. } => defs.push(def),
        // The closure's item is its owner's, which names it.
        TyData::Closure { item, .. } => defs.push(item),
        TyData::Assoc { trait_, .. } => defs.push(trait_),
        _ => {}
    }
    pool.types().children(t, tys);
}

/// A unit interface over items (already filtered), exports and their
/// blob; `mentions` are the deep hashes of the other units it names.
#[must_use]
pub fn unit_iface(
    unit: &str,
    items: Items,
    exports: Vec<Export>,
    blob: Arc<[u8]>,
    api_blob: Option<Hash128>,
    mentions: &[(String, Hash128)],
    module_uses: Vec<(String, String, String)>,
) -> UnitIface {
    let by_def = items
        .defs()
        .iter()
        .enumerate()
        .map(|(i, d)| (*d, i))
        .collect();
    let mut export_index: HashMap<String, HashMap<Symbol, usize>> = HashMap::default();
    for (i, e) in exports.iter().enumerate() {
        match export_index.get_mut(&e.module) {
            Some(names) => {
                names.insert(e.name, i);
            }
            None => {
                export_index.insert(e.module.clone(), [(e.name, i)].into_iter().collect());
            }
        }
    }
    // `heads_hash` covers the whole blob; `api_hash` covers it without
    // the impls of private types (`api_blob`, the hash of that encoding,
    // when there are any).
    let with_uses = |h: Hash128| {
        if module_uses.is_empty() {
            h
        } else {
            let mut k = StableHasher::new("iface-uses");
            k.hash(h);
            k.bytes(&encode_module_uses(&module_uses));
            k.finish()
        }
    };
    let heads_hash = with_uses(hd_base::hash128(&blob));
    let api_hash = api_blob.map_or(heads_hash, with_uses);
    let deep_hash = deep_hash(api_hash, mentions);
    UnitIface {
        unit: unit.to_owned(),
        items,
        by_def,
        exports,
        export_index,
        blob,
        api_hash,
        heads_hash,
        deep_hash,
        visible_hash: Hash128::default(),
        value_units: Vec::new(),
        spans: HashMap::default(),
        private_names: hd_base::HashSet::default(),
        loop_names: hd_base::HashSet::default(),
        broken_names: hd_base::HashSet::default(),
        names_hash: Hash128::default(),
        templates: std::sync::OnceLock::new(),
        module_uses,
    }
}

/// The solver's impl table (`crates/hd_check/DESIGN.md` (trait solver) §3.3) over the impls of a
/// scope: rows grouped by trait, in stable path order within a trait.
/// Templates take no row; inherent blocks are not trait impls.
#[must_use]
pub fn impl_table(names: &Names<'_>, impls: &[&Item]) -> ImplTable {
    // Keep each row's validated implementation data through sorting rather
    // than rebuilding an item lookup and recovering from impossible misses.
    struct Row<'a> {
        trait_: DefId,
        item: &'a Item,
        self_ty: Ty,
        args: TyList,
        kind: ImplKind,
        assoc: &'a [(DefId, Ty)],
        outlives: bool,
        self_head_params: bool,
        rank: Hash128,
    }
    let mut rows: Vec<Row<'_>> = impls
        .iter()
        .filter_map(|i| match &i.data {
            ItemData::Impl {
                trait_,
                self_ty,
                trait_args,
                kind,
                assoc,
                self_lifetimes,
                trait_slots,
                self_head_params,
                ..
            } if *trait_ != DefId::NONE && kind.is_impl() => Some(Row {
                trait_: *trait_,
                item: i,
                self_ty: *self_ty,
                args: *trait_args,
                kind: *kind,
                assoc,
                self_head_params: *self_head_params,
                outlives: self_lifetimes
                    .iter()
                    .chain(trait_slots)
                    .any(|&l| l == STATIC_LIFETIME),
                rank: names.path_hash(i.def),
            }),
            _ => None,
        })
        .collect();
    rows.sort_stable_by_key(|r| (names.path_hash(r.trait_), r.rank));
    let mut t = ImplTable::default();
    for (n, r) in rows.into_iter().enumerate() {
        let Row {
            trait_,
            item,
            self_ty,
            args,
            kind,
            assoc,
            outlives,
            self_head_params,
            rank,
        } = r;
        let def = item.def;
        let generics = &item.generics;
        let n = u32::try_from(n).expect("impls");
        t.by_trait
            .entry(trait_.raw())
            .and_modify(|e| e.1 = n + 1)
            .or_insert((n, n + 1));
        t.trait_.push(trait_);
        t.def.push(def);
        t.head_key.push(match kind {
            ImplKind::TupleTemplate => HeadKey::TupleAny,
            ImplKind::UnionTemplate => HeadKey::UnionAny,
            _ => HeadKey::of(names.pool.types(), self_ty),
        });
        t.n_params
            .push(u8::try_from(generics.len()).unwrap_or(u8::MAX));
        t.head_self.push(self_ty);
        t.head_args.push(args);
        t.head_outlives.push(outlives);
        t.self_head_params.push(self_head_params);
        let mut plan = Vec::new();
        for (gi, g) in generics.iter().enumerate() {
            for b in &g.bounds {
                if let TyData::TraitValue {
                    def: tr,
                    args,
                    bindings,
                } = names.pool.get(*b)
                {
                    let param = u8::try_from(gi).unwrap_or(u8::MAX);
                    plan.push(PlanStep::Bound {
                        param,
                        trait_: tr,
                        args,
                    });
                    let known = &names.known;
                    if tr == known.fn_trait || tr == known.fn_mut_trait {
                        plan.push(PlanStep::Call {
                            param,
                            args,
                            suspend: known.suspend,
                        });
                    }
                    // A binding to a bare impl parameter fixes it.
                    for (assoc, bt) in bindings {
                        if let TyData::Param(p) = names.pool.get(bt)
                            && p.owner == def
                        {
                            plan.push(PlanStep::Bind {
                                param,
                                trait_: tr,
                                args,
                                assoc,
                                target: u8::try_from(p.index).unwrap_or(u8::MAX),
                            });
                        }
                    }
                }
            }
        }
        t.plan.push(plan);
        t.assoc.push(assoc.to_vec());
        t.origin.push(match kind {
            ImplKind::TupleTemplate => ImplOrigin::TupleTemplate,
            ImplKind::UnionTemplate => ImplOrigin::UnionTemplate,
            ImplKind::Delegated => ImplOrigin::Delegated { field: 0 },
            ImplKind::Derived | ImplKind::Derivation => ImplOrigin::Derived { template: trait_ },
            ImplKind::Written | ImplKind::Template | ImplKind::Error | ImplKind::Poison => {
                ImplOrigin::Written
            }
        });
        t.rank
            .push(u64::try_from(rank.0 & u128::from(u64::MAX)).expect("rank"));
    }
    t.index();
    t
}

/// Bytes past which a type a message names is cut, with [`ELIDED`] for
/// the rest: about 25 tokens, room for two types in one short message.
/// rustc shortens a long type the same way (its `type_length_limit`
/// printing). Without the cut, one `type-mismatch` on an 18-level
/// doubled tuple printed 5.2 MB and took time exponential in the depth,
/// as the printer expanded each shared part once per use.
pub const SHOWN_TYPE_BYTES: usize = 100;

/// Type constructors a type a message names shows on one path; a
/// constructor below that many shows as [`ELIDED`], so a 64-deep
/// `List[List[...]]` reads as its outer levels.
pub const SHOWN_TYPE_DEPTH: u32 = 8;

/// What stands for the part of a type a message leaves out. A rest
/// element is written `T...`, so a bare `...` names no type.
pub const ELIDED: &str = "...";

/// A type as a user reads it: items by name, parameters by position.
/// Cut at [`SHOWN_TYPE_BYTES`] and [`SHOWN_TYPE_DEPTH`]; tooling that
/// needs the whole text uses [`show_ty_full`].
#[must_use]
pub fn show_ty(names: &Names<'_>, t: Ty) -> String {
    show_ty_in(names, names.pool.types(), t)
}

/// [`show_ty`] uncut: a runtime name, a stack frame or a document,
/// which print a type whole whatever its size.
#[must_use]
pub fn show_ty_full(names: &Names<'_>, t: Ty) -> String {
    Shower::new(
        names,
        names.pool.types(),
        (false, false),
        usize::MAX,
        u32::MAX,
    )
    .show(t)
}

/// [`show_ty`] cut at `bytes` only: a dump, which prints one type for each
/// row and must stay linear in the rows, though a type's whole text can be
/// exponential in its depth.
#[must_use]
pub fn show_ty_within(names: &Names<'_>, t: Ty, bytes: usize) -> String {
    Shower::new(names, names.pool.types(), (false, false), bytes, u32::MAX).show(t)
}

/// [`show_ty`] for a type that may live in a body's local pool.
#[must_use]
pub fn show_ty_in(names: &Names<'_>, pool: hd_types::Types<'_>, t: Ty) -> String {
    show_ty_opts(names, pool, t, false, false)
}

/// [`show_ty_in`] uncut, as [`show_ty_full`].
#[must_use]
pub fn show_ty_full_in(names: &Names<'_>, pool: hd_types::Types<'_>, t: Ty) -> String {
    Shower::new(names, pool, (false, false), usize::MAX, u32::MAX).show(t)
}

/// [`show_ty_in`] with the requirement row of every function type written
/// after its result, as `fn() -> string $ Db`. A mismatch between types
/// that differ only in rows reads with these.
#[must_use]
pub fn show_ty_rows_in(names: &Names<'_>, pool: hd_types::Types<'_>, t: Ty) -> String {
    show_ty_opts(names, pool, t, true, false)
}

/// Item paths for a diagnostic pair whose short rendered names clash.
#[must_use]
pub fn show_ty_qualified_in(
    names: &Names<'_>,
    pool: hd_types::Types<'_>,
    t: Ty,
    rows: bool,
) -> String {
    show_ty_opts(names, pool, t, rows, true)
}

/// Qualified diagnostic rendering with short opaque bounds, owners and arguments.
/// A caller comparing two types may fall back to full paths if these still clash.
#[must_use]
pub fn show_ty_diagnostic_in(
    names: &Names<'_>,
    pool: hd_types::Types<'_>,
    t: Ty,
    rows: bool,
) -> String {
    let mut shower = Shower::new(
        names,
        pool,
        (rows, true),
        SHOWN_TYPE_BYTES,
        SHOWN_TYPE_DEPTH,
    );
    shower.short_opaque_paths = true;
    shower.show(t)
}

fn show_ty_opts(
    names: &Names<'_>,
    pool: hd_types::Types<'_>,
    t: Ty,
    rows: bool,
    qualified: bool,
) -> String {
    Shower::new(
        names,
        pool,
        (rows, qualified),
        SHOWN_TYPE_BYTES,
        SHOWN_TYPE_DEPTH,
    )
    .show(t)
}

/// The lifetime marks of a function type's reference slots, inputs then
/// result, for a message (`fn.type.lifetime.identity`): `None` when
/// elision gives its map, else a name for each slot that shares one.
fn lifetime_marks(
    pool: hd_types::Types<'_>,
    t: Ty,
    params: TyList,
    result: Ty,
    deps: FnDeps,
    mut visit: impl FnMut(),
) -> Option<Marks> {
    // Keep validation of open or misaligned maps; the caller already decoded Fn.
    let (ins, outs) = pool.fn_ty_deps(t).filter(|(_, outs)| !outs.is_empty())?;
    if pool.fn_deps_written(pool.list_items(params), result, &[]) == deps {
        return None;
    }
    let mut first = HashMap::default();
    let mut marks = std::collections::VecDeque::with_capacity(ins.len() + outs.len());
    for (at, &lifetime) in ins.iter().chain(outs).enumerate() {
        visit();
        let earlier = *first.entry(lifetime).or_insert(at);
        let shared = earlier != at;
        let name = (shared && lifetime != 0)
            .then(|| char::from(b'a' + u8::try_from((lifetime - 1) % 26).unwrap_or(0)));
        if shared {
            // Every earlier iteration appended one mark, so this index
            // precedes the current end even if the deque's storage grew.
            marks[earlier] = name;
        }
        marks.push_back(name);
    }
    Some(std::cell::RefCell::new(marks))
}

/// Each reference slot's mark, in [`hd_types::Types::ref_slots`] order.
type Marks = std::cell::RefCell<std::collections::VecDeque<Option<char>>>;

/// The type printer: one output buffer, cut at `limit` bytes and
/// `max_depth` constructors. Once cut, it writes only the closing
/// brackets of the constructors still open, so a cut type stays
/// balanced. Cost: the shown text plus one step per constructor still
/// open and per sibling skipped after the cut, whatever the type's
/// expanded size; a full print (`usize::MAX`) is the expanded size.
struct Shower<'s, 'n> {
    names: &'s Names<'n>,
    pool: hd_types::Types<'s>,
    rows: bool,
    qualified: bool,
    short_opaque_paths: bool,
    out: String,
    limit: usize,
    max_depth: u32,
    /// Set once `out` reached `limit`: what follows is left out.
    cut: bool,
}

impl<'s, 'n> Shower<'s, 'n> {
    fn new(
        names: &'s Names<'n>,
        pool: hd_types::Types<'s>,
        (rows, qualified): (bool, bool),
        limit: usize,
        max_depth: u32,
    ) -> Self {
        Self {
            names,
            pool,
            rows,
            qualified,
            short_opaque_paths: false,
            out: String::new(),
            limit,
            max_depth,
            cut: false,
        }
    }

    fn show(mut self, t: Ty) -> String {
        self.ty(t, 0, None);
        self.out
    }

    /// Writes `s`, or [`ELIDED`] in its place and the cut when it does
    /// not fit: a name is shown whole or not at all.
    fn put(&mut self, s: &str) {
        if self.cut {
            return;
        }
        if s.len() <= self.limit.saturating_sub(self.out.len()) {
            self.out.push_str(s);
        } else {
            self.out.push_str(ELIDED);
            self.cut = true;
        }
    }

    /// Writes a separator before a part, past the limit if need be, so
    /// a cut reads `a, ...` and never `a...`, a rest element.
    fn sep(&mut self, s: &str) {
        if !self.cut {
            self.out.push_str(s);
        }
    }

    /// Writes the closing bracket of a constructor this printer opened,
    /// even after the cut.
    fn close(&mut self, s: &str) {
        self.out.push_str(s);
    }

    /// `t` as another printer with the room left here writes it, with
    /// rows or not: a part this printer transforms before it writes it.
    fn render(&self, t: Ty, depth: u32, rows: bool) -> (String, bool) {
        let mut sub = Shower::new(
            self.names,
            self.pool,
            (rows, self.qualified),
            self.limit.saturating_sub(self.out.len()),
            self.max_depth,
        );
        sub.short_opaque_paths = self.short_opaque_paths;
        sub.ty(t, depth, None);
        (sub.out, sub.cut)
    }

    /// Writes a part [`Self::render`] wrote, and takes its cut.
    fn put_rendered(&mut self, (text, cut): (String, bool)) {
        self.put(&text);
        self.cut |= cut;
    }

    fn seg(&mut self, d: DefId) {
        let names = self.names;
        if self.qualified {
            self.put(&names.qualified_name(d));
        } else {
            self.put(names.display_name(d));
        }
    }

    /// Writes `items` separated by `sep`, stopping at the cut.
    fn list(&mut self, items: &[Ty], sep: &str, depth: u32, marks: Option<&Marks>) {
        for (i, &x) in items.iter().enumerate() {
            if self.cut {
                return;
            }
            if i > 0 {
                self.sep(sep);
            }
            self.ty(x, depth, marks);
        }
    }

    /// Whether `t` is written in the `fn(...) -> T` form, which takes
    /// what follows it into its result.
    fn is_fn_sugar(&self, t: Ty) -> bool {
        matches!(self.pool.get(t), TyData::Fn { inputs, .. } if inputs != hd_types::Inputs::Tuple)
    }

    /// Writes `t`, in parentheses when `group`.
    fn grouped(&mut self, group: bool, t: Ty, depth: u32, marks: Option<&Marks>) {
        if group {
            self.put("(");
            self.ty(t, depth, marks);
            self.close(")");
        } else {
            self.ty(t, depth, marks);
        }
    }

    /// Whether `t` is written as one name, with no part below it.
    fn is_atom(&self, t: Ty) -> bool {
        match self.pool.get(t) {
            TyData::Adt(AdtId::Declared(_) | AdtId::Sum, args)
            | TyData::TraitValue { args, .. } => args == TyList::EMPTY,
            TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Const(_)
            | TyData::Param(_)
            | TyData::Infer(_)
            | TyData::Canon(_) => true,
            _ => false,
        }
    }

    /// Writes `t`, `depth` constructors below the printed type's root.
    fn ty(&mut self, t: Ty, depth: u32, marks: Option<&Marks>) {
        if self.cut {
            return;
        }
        if depth >= self.max_depth && !self.is_atom(t) {
            self.put(ELIDED);
            return;
        }
        let pool = self.pool;
        let d = depth + 1;
        match pool.get(t) {
            TyData::Prim(p) => self.put(p.name()),
            TyData::Never => self.put("never"),
            TyData::Poison => self.put("_"),
            TyData::Const(v) => self.put(&const_literal(self.names, v)),
            // `Option[T]` is spelled `T?` (`types.option.sugar`).
            // `?` follows a reference access type, so a function or union
            // inside is grouped (`grammar.type.optional.function`).
            TyData::Adt(..) if let Some(inner) = pool.sole_arg(t, self.names.known.option) => {
                let group =
                    matches!(pool.get(inner), TyData::Adt(ANON_SUM, _)) || self.is_fn_sugar(inner);
                self.grouped(group, inner, d, marks);
                self.put("?");
            }
            TyData::Adt(AdtId::Declared(def), args) | TyData::TraitValue { def, args, .. }
                if args == TyList::EMPTY =>
            {
                self.seg(def);
            }
            // Lifetime arguments are not shown (`ref.lifetime.struct`,
            // `ref.lifetime.enum`, `ref.lifetime.trait`).
            TyData::Adt(ANON_SUM, args) => {
                for (i, &member) in pool.list_items(args).iter().enumerate() {
                    if self.cut {
                        break;
                    }
                    if i > 0 {
                        self.sep(" | ");
                    }
                    // A function member would take the args after it
                    // into its result type.
                    let group = matches!(pool.get(member), TyData::Adt(ANON_SUM, _))
                        || self.is_fn_sugar(member);
                    self.grouped(group, member, d, marks);
                }
            }
            TyData::Adt(AdtId::Declared(def), args) | TyData::TraitValue { def, args, .. } => {
                let items = pool.list_items(args);
                let shown: Vec<Ty> = if items.iter().any(|&x| is_lifetime_arg(pool, x)) {
                    items
                        .iter()
                        .copied()
                        .filter(|&x| !is_lifetime_arg(pool, x))
                        .collect()
                } else {
                    items.to_vec()
                };
                self.seg(def);
                if !shown.is_empty() {
                    self.put("[");
                    self.list(&shown, ", ", d, marks);
                    self.close("]");
                }
            }
            // A one-element tuple keeps its trailing comma, a rest element
            // alone included (`types.tuple.one-element`, `grammar.type.rest`):
            // `(T)` is a grouped `T`.
            TyData::Adt(AdtId::Product { .. }, _) => {
                let (elems, rest) = pool.product_parts(t).unwrap_or_default();
                self.put("(");
                self.list(elems, ", ", d, marks);
                if let Some(r) = rest {
                    if !elems.is_empty() {
                        self.put(", ");
                    }
                    self.ty(r, d, marks);
                    self.put("...");
                }
                if elems.len() + usize::from(rest.is_some()) == 1 {
                    self.put(",");
                }
                self.close(")");
            }
            // A closure's own type has no spelling: its signature, marked
            // as a closure's (`fn.closure.own-type`).
            TyData::Closure { sig, .. } => {
                self.put("closure ");
                self.ty(sig, d, None);
            }

            TyData::Ref {
                inner,
                mutable,
                counted,
            } => {
                let mark = marks
                    .filter(|_| !counted)
                    .and_then(|m| m.borrow_mut().pop_front())
                    .flatten();
                self.put(if counted { "*" } else { "&" });
                if let Some(c) = mark {
                    self.put(&format!("'{c} "));
                }
                if mutable {
                    self.put("mut ");
                }
                if matches!(pool.get(inner), TyData::TraitValue { .. }) {
                    self.put("dyn ");
                }
                // A referent is a reference type: an optional, union or
                // function type is grouped, and so is a reference, except a
                // counted one under a local one (`&*T`).
                let group = match pool.get(inner) {
                    TyData::Adt(ANON_SUM, _) => true,
                    TyData::Ref { counted: c, .. } => counted || !c,
                    TyData::Adt(..) => pool.sole_arg(inner, self.names.known.option).is_some(),
                    _ => self.is_fn_sugar(inner),
                };
                self.grouped(group, inner, d, marks);
            }
            // Inputs of an arity not known here have no sugar form.
            TyData::Fn {
                params,
                result,
                row,
                suspends,
                inputs: hd_types::Inputs::Tuple,
                ..
            } => {
                self.put(if suspends { "SuspendFn[" } else { "Fn[" });
                self.list(pool.list_items(params), ", ", d, None);
                self.put(", ");
                self.ty(result, d, None);
                self.put(", ");
                self.row(row, d);
                self.close("]");
            }
            TyData::Fn {
                params,
                result,
                row,
                suspends,
                deps,
                inputs,
                ..
            } => {
                let own = lifetime_marks(pool, t, params, result, deps, || {});
                let own = own.as_ref();
                self.put(if suspends { "fn!(" } else { "fn(" });
                self.list(pool.list_items(params), ", ", d, own);
                if inputs == hd_types::Inputs::Rest {
                    self.put("...");
                }
                self.close(")");
                self.put(" -> ");
                // A requirement clause after a function result belongs to
                // the result (`grammar.type.row-owner`): group it.
                let shows_row = self.rows && row != hd_types::RowId::EMPTY;
                self.grouped(shows_row && self.is_fn_sugar(result), result, d, own);
                if shows_row {
                    self.put(" ");
                    self.row(row, d);
                }
            }
            TyData::Opaque {
                owner, args, bound, ..
            } => {
                self.put("impl ");
                // A bound renders as a trait name. `dyn` is emitted only
                // by a reference, after its `&` or `*` prefix.
                let qualified = self.qualified;
                if self.short_opaque_paths {
                    self.qualified = false;
                }
                let shown = self.render(bound, d, self.rows);
                self.put_rendered(shown);
                if qualified {
                    self.put(" returned by ");
                    self.seg(owner);
                    self.put("[");
                    self.list(pool.list_items(args), ", ", d, marks);
                    self.close("]");
                }
                self.qualified = qualified;
            }
            TyData::Param(p) => self.put(&self.names.param_name(p.owner, p.index)),
            TyData::Assoc { assoc, self_ty, .. } => {
                self.ty(self_ty, d, None);
                self.put("::");
                self.seg(assoc);
            }
            TyData::Infer(_) | TyData::Canon(_) => self.put("?"),
            TyData::Row(r) => self.row(r, d),
            TyData::Context(r) => {
                self.put("$.Context[");
                self.row(r, d);
                self.close("]");
            }
        }
    }

    /// A row as a user reads it, after `$`: its keys in content order
    /// (`crates/hd_sched/DESIGN.md` §6.5), not interning order, then its
    /// row parameters. Each key is rendered to sort it, in the room left.
    fn row(&mut self, r: hd_types::RowId, depth: u32) {
        let d = self.pool.row_data(r);
        if d.keys.is_empty() && d.params.is_empty() {
            self.put("$()");
            return;
        }
        let mut parts: Vec<(String, bool)> = d
            .keys
            .iter()
            .map(|k| self.render(*k, depth, false))
            .collect();
        parts.sort_stable_by(|a, b| a.0.cmp(&b.0));
        let mut ps: Vec<String> = d
            .params
            .iter()
            .map(|p| self.names.param_name(p.owner, p.index))
            .collect();
        ps.sort_stable();
        parts.extend(ps.into_iter().map(|p| (p, false)));
        self.put("$ ");
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                self.sep(" + ");
            }
            self.put_rendered(part);
        }
    }
}

/// Whether a bound on trait `def` implies `Copy` (`ref.copy.trait.explicit`):
/// it is `copy`, or one of its supertraits, transitively, is. A type
/// parameter or a trait's `Self` is `Copy` only through such a bound, as
/// Rust's `T: Copy` holds only when written or implied by a supertrait.
/// Cost: one visit per trait the supertrait graph reaches from `def`.
pub fn trait_implies_copy<'a>(
    pool: hd_types::Types<'_>,
    find: &dyn Fn(DefId) -> Option<&'a Item>,
    copy: DefId,
    def: DefId,
) -> bool {
    let mut seen = hd_base::HashSet::default();
    seen.insert(def);
    let mut work = vec![def];
    while let Some(d) = work.pop() {
        if d == copy {
            return true;
        }
        let Some(ItemData::Trait(t)) = find(d).map(|item| &item.data) else {
            continue;
        };
        for &s in &t.supers {
            if let Some((sd, _)) = pool.trait_value(s)
                && seen.insert(sd)
            {
                work.push(sd);
            }
        }
    }
    false
}

/// Whether trait `def` or a supertrait of it declares a method: what a
/// type parameter bounded by it can be called through. One visit per
/// trait of the supertrait closure.
pub fn trait_declares_methods<'a>(
    pool: hd_types::Types<'_>,
    find: &dyn Fn(DefId) -> Option<&'a Item>,
    def: DefId,
) -> bool {
    let mut seen = hd_base::HashSet::default();
    seen.insert(def);
    let mut work = vec![def];
    while let Some(d) = work.pop() {
        let Some(ItemData::Trait(t)) = find(d).map(|item| &item.data) else {
            continue;
        };
        if !t.methods.is_empty() {
            return true;
        }
        for &s in &t.supers {
            if let Some((sd, _)) = pool.trait_value(s)
                && seen.insert(sd)
            {
                work.push(sd);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{
        AllocKind, CallAttrs, Export, FnAttrs, FnSig, Generic, HeadKind, INLINE_NEVER, Item,
        ItemData, LITERAL_SUFFIX, MustUse, Names, TypeAttrs, decode_items, decode_lazy,
        encode_items,
    };
    use hd_intern::{PathTable, ShardedInterner};
    use hd_types::{InternPool, ParamRef, Ty, TyData};

    fn indexed_item(def: hd_base::DefId, name: u32) -> Item {
        Item::new(
            def,
            hd_base::Symbol::from_raw(name),
            true,
            ItemData::Struct(Vec::new(), TypeAttrs::default()),
        )
    }

    #[test]
    fn interface_selection_moves_kept_headers_in_source_order() {
        let pool = InternPool::new();
        for width in [1, 64, 1024] {
            let mut items = Vec::new();
            let mut expected = Vec::new();
            for i in 1..=width {
                let mut item = indexed_item(hd_base::DefId::from_raw(i), i);
                item.public = i % 3 != 1;
                item.generics.push(Generic::plain(item.name));
                if item.public {
                    expected.push((item.def, item.generics.as_ptr()));
                }
                items.push(item);
            }
            let kept = super::interface_items(&pool, items);
            assert_eq!(kept.len(), expected.len());
            for (item, (def, params)) in kept.iter().zip(expected) {
                assert_eq!(item.def, def);
                assert_eq!(item.generics.as_ptr(), params);
            }
        }
    }

    fn indexed_unit(unit: &str, items: super::Items) -> super::UnitIface {
        super::unit_iface(
            unit,
            items,
            Vec::new(),
            std::sync::Arc::from(&b""[..]),
            None,
            &[],
            Vec::new(),
        )
    }

    #[test]
    fn function_lifetime_names_take_linear_work_at_width_and_depth() -> Result<(), &'static str> {
        use hd_types::{Inputs, InternPool, RowId, Ty, TyData};
        for width in [100, 1_000] {
            for depth in [0, 20] {
                let pool = InternPool::new();
                let reference = pool.reference(Ty::I32, false, false);
                let mut input = pool.product(pool.list(&vec![reference; width]), None);
                for _ in 0..depth {
                    input = pool.product(pool.list(&[input]), None);
                }
                let mut ins = vec![1; width];
                ins[width - 1] = 2;
                let params = pool.list(&[input]);
                let deps = pool.types().fn_deps(&ins, &[2]);
                let function = pool.intern_ty(&TyData::Fn {
                    params,
                    result: reference,
                    row: RowId::EMPTY,
                    suspends: false,
                    inputs: Inputs::Fixed,
                    deps,
                });
                let mut work = 0;
                let marks =
                    super::lifetime_marks(pool.types(), function, params, reference, deps, || {
                        work += 1;
                    })
                    .ok_or("non-elided function lifetimes")?;
                let marks = marks.borrow();
                assert_eq!(marks.len(), width + 1);
                // Dependency canonicalization splits input lifetimes absent from
                // the result; only the last input/result pair shares a name.
                assert!(marks.iter().take(width - 1).all(Option::is_none));
                assert!(marks[width - 1].is_some());
                assert_eq!(marks[width - 1], marks[width]);
                println!("width={width} depth={depth} lifetime_id_visits={work}");
                assert!(
                    work <= width + 1,
                    "{work} lifetime-ID visits at width {width}, depth {depth}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn lookup_keeps_own_precedence_and_restricts_sparse_ids_to_visible_units() {
        use hd_base::{DefId, UnitId};
        let shared = DefId::from_raw(3);
        let distant = DefId::from_raw(257);
        let first = indexed_unit("first", super::Items::new(vec![indexed_item(shared, 1)]));
        let later = indexed_unit("later", super::Items::new(vec![indexed_item(distant, 2)]));
        let index = super::IfaceIndex::default();
        index.insert(UnitId::from_raw(2), &first);
        let visible = [(UnitId::from_raw(2), &first)];
        let interfaces = visible;
        let lookup = super::Lookup::new(
            &[],
            &interfaces,
            &index,
            crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX),
        );
        assert!(std::ptr::eq(
            lookup.item(shared).unwrap(),
            first.item(shared).unwrap()
        ));
        assert!(lookup.item(distant).is_none(), "a pending unit has no row");
        // A later unit may publish while an older lookup is being used.
        // Its new rows must not become visible in that lookup's closure.
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                for _ in 0..100 {
                    assert!(lookup.item(shared).is_some());
                    assert!(lookup.item(distant).is_none());
                }
            });
            index.insert(UnitId::from_raw(7), &later);
            reader.join().unwrap();
        });
        assert!(lookup.item(distant).is_none(), "outside the closure");
        assert!(lookup.item(DefId::from_raw(256)).is_none(), "a sparse hole");
        assert!(
            lookup.item(DefId::from_raw(u32::MAX - 1)).is_none(),
            "foreign id"
        );
        assert!(lookup.item(DefId::NONE).is_none());
        let own = vec![indexed_item(shared, 3), indexed_item(shared, 4)];
        let interfaces = [(UnitId::from_raw(2), &first), (UnitId::from_raw(7), &later)];
        let lookup = super::Lookup::new(
            &own,
            &interfaces,
            &index,
            crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX),
        );
        assert!(
            std::ptr::eq(lookup.item(shared).unwrap(), own.get(1).unwrap()),
            "last own item wins"
        );
        assert!(std::ptr::eq(
            lookup.item(distant).unwrap(),
            later.item(distant).unwrap()
        ));
    }

    #[test]
    fn lookup_preserves_unit_order_and_bad_record_fallback_for_duplicate_ids() {
        use hd_base::{DefId, UnitId};
        let shared = DefId::from_raw(3);
        let first = indexed_unit("first", super::Items::new(vec![indexed_item(shared, 1)]));
        let second = indexed_unit(
            "second",
            super::Items::new(vec![indexed_item(shared, 2), indexed_item(shared, 3)]),
        );
        let missing = indexed_unit(
            "missing",
            super::Items::with_source(vec![shared], vec![super::NOT_IMPL], None),
        );
        let index = super::IfaceIndex::default();
        // Registration order cannot decide a lookup's duplicate precedence.
        index.insert(UnitId::from_raw(4), &second);
        index.insert(UnitId::from_raw(1), &first);
        index.insert(UnitId::from_raw(7), &missing);
        let interfaces = [
            (UnitId::from_raw(1), &first),
            (UnitId::from_raw(4), &second),
        ];
        let lookup = super::Lookup::new(
            &[],
            &interfaces,
            &index,
            crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX),
        );
        assert!(std::ptr::eq(
            lookup.item(shared).unwrap(),
            first.item(shared).unwrap()
        ));
        let interfaces = [
            (UnitId::from_raw(7), &missing),
            (UnitId::from_raw(4), &second),
        ];
        let lookup = super::Lookup::new(
            &[],
            &interfaces,
            &index,
            crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX),
        );
        assert!(std::ptr::eq(
            lookup.item(shared).unwrap(),
            second.items.get(1).unwrap()
        ));
    }

    #[test]
    fn lookup_directory_keeps_interface_records_lazy() {
        use hd_base::UnitId;
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let items: Vec<Item> = (0..3)
            .map(|i| {
                let name = format!("item{i}");
                Item::new(
                    names.item("app", &name),
                    syms.intern(&name),
                    true,
                    ItemData::Struct(Vec::new(), TypeAttrs::default()),
                )
            })
            .collect();
        let blob = encode_items(&names, &items, &[], &[]).unwrap();
        let (lazy, _) = decode_lazy(&names, std::sync::Arc::from(blob)).unwrap();
        let iface = indexed_unit("app", lazy);
        let index = super::IfaceIndex::default();
        index.insert(UnitId::from_raw(0), &iface);
        let interfaces = [(UnitId::from_raw(0), &iface)];
        let lookup = super::Lookup::new(
            &[],
            &interfaces,
            &index,
            crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX),
        );
        assert_eq!(
            iface.items.decoded(),
            0,
            "directory construction reads only indexes"
        );
        assert_eq!(lookup.item(items[1].def), Some(&items[1]));
        assert_eq!(lookup.item(items[1].def), Some(&items[1]));
        assert_eq!(
            iface.items.decoded(),
            1,
            "only the selected record decodes, once"
        );
    }

    #[test]
    fn docs_round_trip_outside_the_semantic_blob() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let mut item = Item::new(
            names.item("app", "Record"),
            syms.intern("Record"),
            true,
            ItemData::Struct(vec![], TypeAttrs::default()),
        );
        let plain = encode_items(&names, &[item.clone()], &[], &[]).expect("semantic blob");
        item.docs = vec![
            (vec![], "Type docs.".into()),
            (vec!["field".into()], "Field docs.".into()),
        ];
        let blob = encode_items(&names, &[item.clone()], &[], &[]).expect("semantic blob");
        assert_eq!(blob, plain, "docs never alter API or coherence hashes");
        let docs = super::encode_docs(&[item.clone()]);
        let (mut lazy, _) = decode_lazy(&names, std::sync::Arc::from(blob)).expect("decode");
        lazy.attach_docs(&docs).expect("auxiliary docs");
        assert_eq!(lazy.decoded(), 0, "attaching docs preserves lazy items");
        assert_eq!(lazy.get(0), Some(&item));
        assert!(
            lazy.attach_docs(&docs[..docs.len() - 1]).is_none(),
            "truncated metadata is a miss"
        );
    }

    #[test]
    fn receiver_head_fact_survives_eager_lazy_and_solver_table_headers() {
        println!(
            "receiver-head metadata: ItemData={}B ImplTable={}B, one bool per row, zero additional encoded bytes",
            std::mem::size_of::<ItemData>(),
            std::mem::size_of::<hd_types::solver::ImplTable>(),
        );
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let mut encoded_len = None;
        for fact in [false, true] {
            let mut data = ItemData::impl_head(
                names.item("app", "Trait"),
                pool.list(&[]),
                Ty::I32,
                vec![],
                super::ImplKind::Written,
            );
            let ItemData::Impl {
                self_head_params, ..
            } = &mut data
            else {
                unreachable!("ruled out: impl_head constructs an implementation");
            };
            *self_head_params = fact;
            let item = Item::new(
                names.item("app", "implementation"),
                syms.intern("implementation"),
                false,
                data,
            );
            let blob = encode_items(&names, std::slice::from_ref(&item), &[], &[])
                .expect("encode implementation");
            if let Some(previous) = encoded_len {
                assert_eq!(blob.len(), previous);
            }
            encoded_len = Some(blob.len());
            let (decoded, _) = decode_items(&names, &blob).expect("eager implementation");
            assert_eq!(decoded[0], item);
            let (lazy, _) =
                decode_lazy(&names, std::sync::Arc::from(blob)).expect("lazy implementation");
            assert_eq!(lazy.get(0), Some(&item));
            let table = super::impl_table(&names, &[&decoded[0]]);
            assert_eq!(table.self_head_params, [fact]);
            assert_eq!(table.head_self.len(), table.self_head_params.len());
        }
    }

    #[test]
    fn items_round_trip_into_a_fresh_run() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let n = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let f = n.item("app.geo", "first");
        let t = pool.intern_ty(&TyData::Param(ParamRef { owner: f, index: 0 }));
        let mut anonymous = Generic::plain(syms.intern("T"));
        anonymous.anonymous = true;
        let sig = FnSig::simple(vec![anonymous], vec![(syms.intern("a"), t)], t);
        let attrs = FnAttrs {
            call: CallAttrs {
                intrinsic: Some(syms.intern("first")),
                builtin: Some(super::BuiltinOp::Abs),
                inline: INLINE_NEVER,
                alloc: AllocKind::Free,
                configured: true,
                step: true,
            },
            literal_fn: LITERAL_SUFFIX,
            auto_closing: true,
            has_facts: true,
            track_caller: true,
            reads_site: true,
            reads_args: true,
            must_use: Some(MustUse {
                message: Some(syms.intern("keep the first")),
            }),
        };
        let item = Item::new(f, syms.intern("first"), true, ItemData::Fn(sig, attrs));
        let items = vec![item];
        let exports = vec![Export {
            module: "app.geo".into(),
            name: syms.intern("first"),
            def: f,
            kind: HeadKind::Fn,
        }];
        let geo = super::DefId::from_raw(n.module("app.geo").raw());
        let marks = [(
            geo,
            super::Mark {
                member: Vec::new(),
                kind: super::MarkKind::Deprecated,
                message: Some(syms.intern("use app.map")),
            },
        )];
        let blob = encode_items(&n, &items, &exports, &marks).expect("encode");
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known2 = crate::KnownItems::new(&paths2);
        let n2 = Names {
            pool: &pool2,
            paths: &paths2,
            syms: &syms2,
            known: &known2,
        };
        let (back, ex) = decode_items(&n2, &blob).expect("decode");
        assert_eq!(back[0].def, n2.item("app.geo", "first"));
        assert_eq!(ex[0].def, n2.item("app.geo", "first"));
        let ItemData::Fn(sig, back_attrs) = &back[0].data else {
            panic!("not a function");
        };
        assert_eq!(back_attrs.call.inline, INLINE_NEVER);
        assert_eq!(back_attrs.call.alloc, AllocKind::Free);
        assert!(back_attrs.call.configured && back[0].configured());
        assert!(back_attrs.call.step);
        assert_eq!(back_attrs.literal_fn, LITERAL_SUFFIX);
        assert!(back_attrs.auto_closing && back_attrs.has_facts);
        assert!(back_attrs.track_caller && back_attrs.reads_site && back_attrs.reads_args);
        assert_eq!(
            back[0]
                .must_use()
                .and_then(|m| m.message)
                .map(|k| n2.text(k)),
            Some("keep the first")
        );
        assert_eq!(back[0].intrinsic().map(|k| n2.text(k)), Some("first"));
        assert!(sig.generics[0].anonymous);
        // A module's lifecycle line comes back under the module's path.
        let (lazy, _) = decode_lazy(&n2, std::sync::Arc::from(blob.as_slice())).expect("lazy");
        let [(module, mark)] = lazy.module_marks() else {
            panic!("one module mark");
        };
        assert_eq!(module.raw(), n2.module("app.geo").raw());
        assert_eq!(mark.kind, super::MarkKind::Deprecated);
        assert_eq!(mark.message.map(|m| n2.text(m)), Some("use app.map"));
        let marks = lazy.module_marks().to_vec();
        assert_eq!(encode_items(&n2, &back, &ex, &marks).expect("again"), blob);
        // The parameter names come with the index, before any record.
        assert_eq!(n2.param_name(back[0].def, 0), "T");
    }

    #[test]
    fn alias_lifetime_slots_round_trip() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let def = names.item("app", "Borrowed");
        let body = pool.reference(Ty::VOID, false, false);
        let item = Item::new(
            def,
            syms.intern("Borrowed"),
            true,
            ItemData::Alias {
                body,
                lifetimes: vec![1],
            },
        );
        let blob = encode_items(&names, &[item], &[], &[]).expect("encode");

        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let (items, _) = decode_items(&names, &blob).expect("decode");
        let ItemData::Alias { lifetimes, .. } = &items[0].data else {
            panic!("not an alias");
        };
        assert_eq!(lifetimes, &[1]);
    }

    /// A lazily read interface decodes only the records asked for
    /// (docs/compiler/data-structures.md §3.9.1, #213): its index names
    /// every item's definition and parameters without decoding one.
    #[test]
    fn a_lazy_interface_decodes_only_the_items_it_is_asked_for() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = crate::KnownItems::new(&paths);
        let n = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let items: Vec<Item> = (0..10)
            .map(|i| {
                let name = format!("f{i}");
                let f = n.item("app.geo", &name);
                let t = pool.intern_ty(&TyData::Param(ParamRef { owner: f, index: 0 }));
                let sig = FnSig::simple(
                    vec![Generic::plain(syms.intern("T"))],
                    vec![(syms.intern("a"), t)],
                    t,
                );
                Item::new(
                    f,
                    syms.intern(&name),
                    true,
                    ItemData::Fn(sig, FnAttrs::default()),
                )
            })
            .collect();
        let blob = encode_items(&n, &items, &[], &[]).expect("encode");
        let (items2, _) = decode_lazy(&n, std::sync::Arc::from(blob.as_slice())).expect("decode");
        assert_eq!(items2.len(), 10);
        assert_eq!(items2.decoded(), 0, "the index reads no record");
        assert_eq!(items2.defs()[7], n.item("app.geo", "f7"));
        assert_eq!(items2.get(7).expect("item").name, syms.intern("f7"));
        assert_eq!(items2.get(7).expect("again").def, n.item("app.geo", "f7"));
        assert_eq!(items2.decoded(), 1, "one record, decoded once");
        assert_eq!(items2.iter().count(), 10);
        assert_eq!(items2.decoded(), 10);
    }
}
