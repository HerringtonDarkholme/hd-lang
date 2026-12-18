#![forbid(unsafe_code)]
//! `hd_structure`: the compiler-supplied `Structure` generator
//! (annotations, "The Structure Trait", "Walk, Describe, And Build",
//! "Members And Variants", "Tuple Structure", "Handles"; `crates/hd_mono/DESIGN.md` §12.3
//! "Derives", §13.6). One generator writes the TIR bodies of `facts`,
//! `name`, `walk`, `describe` and `build` over a [`Target`]: a type and its
//! member list. It reads declarations only, through [`Cx`], and keeps no
//! checker state, so both of its callers use it:
//!
//! - **A derivation, at check time** ([`derivation`]): the checker builds
//!   the target from the struct or enum, the derivation's omitted
//!   members and its facts bodies (`hd_check::structure`). The bodies are
//!   hidden methods of the `Structure`'s owner (`walk` at the hidden path
//!   `structure walk`, [`hidden_method`]): the struct or enum itself
//!   for the declaration's `Structure`, which every derivation without
//!   member lines shares, or the derivation whose member lines give it its
//!   own (`annot.structure.per-derivation`). A derive instance's
//!   `Structure` calls are direct calls of these methods, so one instance
//!   per (method, owner's arguments, walker) serves every derivation and
//!   call site that sees that `Structure`. Each handle is one more hidden
//!   method of the owner with no parameter (`structure handle V`,
//!   `structure handle V M`), which the traversals call. Its body has kind
//!   `Handle`, so codegen builds the handle once per owner instance, on
//!   the first call, and every later call returns that same value
//!   (`annot.handle.constants`). Build's variant and member directories
//!   use those same once-cell bodies and reuse the handles' information.
//!   A `Facts` value is a call of the facts
//!   body that the checker wrote for its slot, or empty, so a member's
//!   facts are read when its handle is first built (`annot.fact.eval.lazy`).
//! - **A tuple type, at codegen** ([`supplied`]): the trait solver's
//!   `Structure` row answers a concrete tuple with `Builtin(Structure)`,
//!   and collection asks for one method's body at that tuple type
//!   ([`tuple_target`], `annot.tuple.*`). The body is the trait method's
//!   instance at the tuple, keyed by the tuple type like any instance. A
//!   tuple uses supplied hidden factories keyed by the exact tuple type,
//!   shared by every traversal. Their `Handle` bodies cache the handles
//!   and metadata directories just like named derivations.
//!
//! The handles and information values are values of `std.meta`'s
//! declarations (`lib/std/meta.hd`), built field by field; their
//! hidden fields (`hd_get`, `hd_holds`, `hd_default`) are closures over the
//! target. A member's handle `Field[S, F]` is a reference to its
//! `FieldRecord`, held in a local's cell that a handle body keeps in static
//! data; `Variant[S]`, `Members[S]` and each `Key[S]` are references to
//! records held the same way. A variant's shared constructor data is
//! read from the globals that hold it.
//! Declaration documentation comes from the resolver's auxiliary item
//! docs, outside semantic hashes.

use hd_types::AdtId;
mod dbg;
pub mod remote;
mod unique;

pub use dbg::{
    codec_body as wire_codec_body, printer_body as dbg_printer_body, target as dbg_target,
    texts_body as debug_texts_body,
};
pub use unique::unique_body;

use hd_base::{DefId, HashSet, LocalId, NodeIdx, Stage, StageResult};
use hd_intern::PathKind;
use hd_resolve::{CallAttrs, FnSig, Generic, Item, ItemData, Lookup, Names};
use hd_tir::Body;
use hd_tir::ir::{
    BodyKind, Callee, ChoiceKind, Coercion, NONE, Place, PlaceRoot, Proj, Providers, ReadMode, Ref,
    Tag, TirBuilder, VerifyError, local_flags, ref_word,
};
use hd_types::ANON_SUM;
use hd_types::{InternPool, ParamRef, Prim, Ty, TyData, TyList};

/// Where the generator reads declarations: `std.meta`'s structs
/// and protocol traits, `Structure` itself, `std.ops.panic_with`.
pub trait Items {
    fn item(&self, def: DefId) -> Option<&Item>;
}

impl Items for Lookup<'_> {
    fn item(&self, def: DefId) -> Option<&Item> {
        Lookup::item(self, def)
    }
}

/// The generator's context: the run's names and the declarations it sees.
/// `stage` labels failures of the generated TIR verifier.
pub struct Cx<'a, 'n> {
    pub names: &'a Names<'n>,
    pub items: &'a dyn Items,
    pub stage: Stage,
}

impl Cx<'_, '_> {
    /// A required Structure protocol's declaration from the resolver view.
    fn trait_data(&self, def: DefId) -> &hd_resolve::TraitData {
        let data = self.items.item(def).and_then(|i| match &i.data {
            ItemData::Trait(data) => Some(data),
            _ => None,
        });
        // ruled out: seed/header lowering supplies Structure and its protocols
        // before either the checker or mono invokes the generator.
        assert!(
            data.is_some(),
            "resolver must supply the structure protocol trait"
        );
        data.as_slice()[0]
    }

    /// A protocol's trait arguments at target `s`: `s`, then the one
    /// lifetime argument for each lifetime the trait declares, as
    /// `Walker[S, 's]` takes the walked value's (annot.walk.lifetime).
    fn protocol_args(&self, def: DefId, s: Ty) -> Vec<Ty> {
        let pool = self.names.pool.types();
        let lifetimes = self
            .items
            .item(def)
            .map_or(0, |i| i.generics.iter().filter(|g| g.lifetime).count());
        std::iter::once(s)
            .chain(std::iter::repeat_n(
                hd_resolve::iface::lifetime_arg(pool),
                lifetimes,
            ))
            .collect()
    }

    /// A required declared method's lowered signature.
    fn method_sig(&self, def: DefId) -> &FnSig {
        let sig = self.items.item(def).and_then(Item::sig);
        // ruled out: header lowering registers FnSig for every declared trait method.
        assert!(
            sig.is_some(),
            "header lowering must supply the method signature"
        );
        sig.as_slice()[0]
    }
}

/// How a variant's member is read and the variant built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// A struct's one variant: fields.
    Data,
    /// An enum's variant: payloads under a tag.
    Enum,
    /// A tuple's one variant (`annot.tuple.variant`): elements.
    Tuple,
}

/// One member of a variant, as a handle describes it.
#[derive(Clone, Debug)]
pub struct Mem {
    /// `name`, or `_0`, `_1`... for an unnamed payload parameter or a
    /// tuple element.
    pub name: String,
    /// The declared name, which names its default body.
    pub declared: String,
    pub position: u32,
    /// Its index among the variant's fields, payloads or elements.
    pub field: u32,
    /// The declared type, over the target's parameters.
    pub ty: Ty,
    pub embedded: bool,
    pub positional: bool,
    pub has_default: bool,
    /// Omitted by the derivation's member lines (`annot.omit.skip`).
    pub omitted: bool,
    /// An omitted positional member whose value comes from its type's
    /// `Default`, rather than from a declared member default.
    pub type_default: Option<(ChoiceKind, u32)>,
    /// A tuple's rest member (`annot.tuple.rest`): `walk` passes it to
    /// `rest` (`annot.walk.rest`).
    pub rest: bool,
    /// `SelfRef`'s variant index: 0 `Absent`, 1 `Optional`, 2 `Required`.
    pub self_ref: u32,
    /// The body that builds the member's `Facts` (`annot.fact.read`), or
    /// `None` when the derivation sees no fact on it.
    pub facts: Option<DefId>,
}

/// A variant's shared constructor field (`annot.variant.shared-pairs`):
/// its name (`_0`, `_1`... when unnamed), the global that holds the
/// variant's value of it, and its type.
#[derive(Clone, Debug)]
pub struct Shared {
    pub name: String,
    pub global: DefId,
    pub ty: Ty,
}

/// One variant; a struct or a tuple is one variant
/// (`annot.variant.data`, `annot.tuple.variant`).
#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub index: u32,
    /// The variant's item, whose hidden members are its payload defaults;
    /// the declaration itself for a struct, `DefId::NONE` for a tuple.
    pub def: DefId,
    pub shape: Shape,
    pub members: Vec<Mem>,
    pub self_ref: u32,
    /// The body that builds the variant's `Facts`, or `None` when the
    /// derivation sees no fact on it (always for a struct's variant,
    /// `annot.variant.data-facts`).
    pub facts: Option<DefId>,
    /// Its shared constructor data, in declaration order.
    pub shared: Vec<Shared>,
}

impl Var {
    fn of_data(&self) -> bool {
        self.shape != Shape::Enum
    }
}

/// What the generator traverses: a type, its name (`T::name()`) and its
/// variants with their members.
#[derive(Clone, Debug)]
pub struct Target {
    pub ty: Ty,
    pub name: String,
    pub vars: Vec<Var>,
    /// The body that builds the type-level `Facts` (`T::facts()`), or
    /// `None` when the derivation sees no type-level fact.
    pub facts: Option<DefId>,
}

/// The `Structure` target of a tuple type (`annot.tuple.*`): one variant
/// named `""` with index 0 and `of_data` true; its members are the
/// elements `_0`, `_1`..., positional, not embedded, with no facts, no doc
/// comment, no default and `self_ref` `.Absent`; a rest element
/// `List[T]...` is the last member, of type `List[T]`. `None` for a type
/// that is not a tuple.
#[must_use]
pub fn tuple_target(pool: &InternPool, ty: Ty) -> Option<Target> {
    let (elems, rest) = pool.product_parts(ty)?;
    let member = |k: usize, t: Ty, rest: bool| {
        let position = u32::try_from(k).unwrap_or(u32::MAX);
        Mem {
            name: format!("_{k}"),
            declared: k.to_string(),
            position,
            field: position,
            ty: t,
            embedded: false,
            positional: true,
            has_default: false,
            omitted: false,
            type_default: None,
            rest,
            self_ref: 0,
            facts: None,
        }
    };
    let mut members: Vec<Mem> = elems
        .iter()
        .enumerate()
        .map(|(k, t)| member(k, *t, false))
        .collect();
    if let Some(r) = rest {
        members.push(member(elems.len(), r, true));
    }
    Some(Target {
        ty,
        name: String::new(),
        vars: vec![Var {
            name: String::new(),
            index: 0,
            def: DefId::NONE,
            shape: Shape::Tuple,
            members,
            self_ref: 0,
            facts: None,
            shared: Vec::new(),
        }],
        facts: None,
    })
}

/// The compiler-supplied `Structure` target of a union: one positional,
/// single-payload enum variant `_k` per member, in member order.
#[must_use]
pub fn union_target(pool: &InternPool, ty: Ty) -> Option<Target> {
    let TyData::Adt(ANON_SUM, members) = pool.get(ty) else {
        return None;
    };
    let vars = pool
        .list_items(members)
        .iter()
        .enumerate()
        .map(|(k, &member)| Var {
            name: format!("_{k}"),
            index: u32::try_from(k).unwrap_or(u32::MAX),
            def: DefId::NONE,
            shape: Shape::Enum,
            members: vec![Mem {
                name: "0".to_owned(),
                declared: "0".to_owned(),
                position: 0,
                field: 0,
                ty: member,
                embedded: false,
                positional: true,
                has_default: false,
                omitted: false,
                type_default: None,
                rest: false,
                self_ref: 0,
                facts: None,
            }],
            self_ref: 0,
            facts: None,
            shared: Vec::new(),
        })
        .collect();
    Some(Target {
        ty,
        name: "Union".to_owned(),
        vars,
        facts: None,
    })
}

/// What a derivation adds to its module: hidden methods of its
/// `Structure`'s owner and their bodies.
#[derive(Default)]
pub struct Generated {
    pub items: Vec<Item>,
    pub bodies: Vec<Body>,
}

/// The `Structure` methods of `Structure` itself, by name.
fn structure_methods(cx: &Cx<'_, '_>) -> Vec<(String, DefId, FnSig)> {
    let names = cx.names;
    let st = names.known.structure;
    let t = cx.trait_data(st);
    let mut out = Vec::new();
    for &(sym, sdef) in &t.methods {
        let sig = cx.method_sig(sdef);
        out.push((names.text(sym).to_owned(), sdef, sig.clone()));
    }
    out
}

/// The body of `Structure`'s method `name` for `target`, with signature
/// `sig`; the handles it calls through methods.
fn method_body(
    g: Gen<'_, '_>,
    target: &Target,
    name: &str,
    sig: &FnSig,
) -> StageResult<Option<(Body, Vec<Handle>)>> {
    Ok(Some(match name {
        "facts" => g.facts_body(sig, target.facts)?,
        "name" => g.const_body(sig, &target.name)?,
        "walk" => g.walk_body(sig, &target.vars)?,
        "describe" => g.describe_body(sig, &target.vars)?,
        "build" => g.build_body(sig, &target.vars)?,
        _ => return Ok(None),
    }))
}

/// The hidden method of a derivation's `Structure` owner that holds the
/// generated body of `Structure`'s method `name` (`crates/hd_mono/DESIGN.md` §12.3). The
/// prefix keeps it apart from a field's default body, which a struct
/// holds under the field's name.
#[must_use]
pub fn hidden_method(names: &Names<'_>, owner: DefId, name: &str) -> DefId {
    names.member(owner, PathKind::Hidden, &format!("structure {name}"))
}

/// Whether `def` is the hidden `walk` body emitted for a declaration's
/// compiler-generated `Structure` implementation. User declarations cannot
/// create hidden path segments, so this also excludes custom implementations.
#[must_use]
pub fn is_generated_walk(names: &Names<'_>, def: DefId) -> bool {
    generated_body(names, def) == Some(GeneratedBody::Walk)
}

/// Generator-owned metadata encoded in a hidden method's final path segment.
/// The optimizer uses this instead of recognizing user-visible names or TIR
/// shapes, which keeps custom `Structure` implementations on the generic path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratedBody {
    Build,
    Describe,
    Facts,
    Walk,
    Handle(GeneratedHandle),
}

/// Which immutable handle factory a generated traversal calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratedHandle {
    Variant {
        variant: u32,
    },
    Field {
        variant: u32,
        field: u32,
        declared: bool,
    },
    Members {
        variant: u32,
    },
    Choices,
}

/// Whether field `name` of the `std.meta` handle record `record` holds a
/// closure the generator builds only from reads of the target, its tag
/// tests and the `structure-variant-mismatch` panic: a field handle's
/// `hd_get` (`new_field_handle`) and a variant handle's `hd_holds`
/// (`new_variant_handle`). A call through one writes no memory. A member's
/// `hd_default` runs its declared default, user code, so it is not one.
#[must_use]
pub fn quiet_handle_field(names: &Names<'_>, record: DefId, name: &str) -> bool {
    let meta = |declared: &str| names.item(hd_resolve::known::META_MODULE, declared) == record;
    (name == "hd_get" && meta("FieldRecord")) || (name == "hd_holds" && meta("VariantRecord"))
}

/// The metadata for a compiler-generated traversal or handle body.
#[must_use]
pub fn generated_body(names: &Names<'_>, def: DefId) -> Option<GeneratedBody> {
    let segment = names.paths.segment(hd_base::PathId::from_raw(def.raw()));
    if segment == "structure build" {
        return Some(GeneratedBody::Build);
    }
    if segment == "structure facts" {
        return Some(GeneratedBody::Facts);
    }
    if segment == "structure walk" {
        return Some(GeneratedBody::Walk);
    }
    if segment == "structure describe" {
        return Some(GeneratedBody::Describe);
    }
    if segment == "structure choices" {
        return Some(GeneratedBody::Handle(GeneratedHandle::Choices));
    }
    if let Some(index) = segment.strip_prefix("structure members ") {
        return index
            .parse()
            .ok()
            .map(|variant| GeneratedBody::Handle(GeneratedHandle::Members { variant }));
    }
    let fields = segment.strip_prefix("structure handle ")?;
    let mut fields = fields.split_whitespace();
    let variant = fields.next()?.parse().ok()?;
    let Some(field) = fields.next() else {
        return Some(GeneratedBody::Handle(GeneratedHandle::Variant { variant }));
    };
    let field = field.parse().ok()?;
    let declared = match fields.next() {
        None => false,
        Some("declared") => true,
        Some(_) => return None,
    };
    if fields.next().is_some() {
        return None;
    }
    Some(GeneratedBody::Handle(GeneratedHandle::Field {
        variant,
        field,
        declared,
    }))
}

/// The `Structure` bodies of a derivation over `target` (`crates/hd_mono/DESIGN.md`
/// §12.3): hidden methods of `owner`, one per requested method and one
/// per handle the traversals pass. `owner` is the struct or enum
/// itself for the declaration's `Structure`, which every derivation
/// without member lines shares, or the derivation for one whose member
/// lines edit its own `Structure` (`annot.structure.per-derivation`);
/// `target` is over `owner`'s parameters.
pub fn derivation(
    cx: &Cx<'_, '_>,
    target: &Target,
    owner: DefId,
    requested: &HashSet<(DefId, DefId)>,
) -> StageResult<Generated> {
    let names = cx.names;
    let st = names.known.structure;
    let mut out = Generated::default();
    let mut handles = UniqueWorklist::default();
    // Probe in declaration order, never hash order. Only a requested
    // traversal seeds the transitive worklist of handle factories.
    for &(sym, sdef) in &cx.trait_data(st).methods {
        if !requested.contains(&(owner, sdef)) {
            continue;
        }
        let name = names.text(sym);
        let def = hidden_method(names, owner, name);
        let sig = subst_sig(names, cx.method_sig(sdef), &|p: ParamRef| {
            if p.owner == st && p.index == 0 {
                Some(target.ty)
            } else if p.owner == sdef {
                Some(param(names, def, p.index))
            } else {
                None
            }
        });
        let g = Gen::new(cx, target.ty, def, Handles::Methods(owner));
        let Some((body, wanted)) = method_body(g, target, name, &sig)? else {
            continue;
        };
        out.items.push(Item::new(
            def,
            sym,
            false,
            ItemData::Method {
                owner,
                sig,
                has_body: true,
                call: CallAttrs::default(),
            },
        ));
        out.bodies.push(body);
        handles.extend(wanted);
    }
    let helpers = handle_bodies(cx, target, Handles::Methods(owner), handles.rows)?;
    out.items.extend(helpers.items);
    out.bodies.extend(helpers.bodies);
    Ok(out)
}

/// A requested supplied method and the cached metadata factories it calls.
pub struct Supplied {
    pub body: Body,
    pub helpers: Generated,
}

/// The factories requested by a traversal, including directory dependencies.
fn handle_bodies(
    cx: &Cx<'_, '_>,
    target: &Target,
    mode: Handles,
    handles: Vec<Handle>,
) -> StageResult<Generated> {
    let names = cx.names;
    let owner = mode.owner(names);
    let mut out = Generated::default();
    // Each handle or metadata directory has its own once-cell body.
    // Directory factories can request field/variant factories, so drain
    // the deduplicated worklist to include their dependencies too.
    let mut handles = UniqueWorklist::from_rows(handles);
    let mut next = 0;
    while let Some(h) = handles.rows.get(next).copied() {
        next += 1;
        let mut g = Gen::new(cx, target.ty, h.def, mode);
        g.b = TirBuilder::new(h.def, BodyKind::Handle);
        let blk = g.b.open_block();
        let x = match h.kind {
            HandleKind::Variant => g.new_variant_handle(&target.vars[h.var])?,
            HandleKind::Field(k) => {
                let v = &target.vars[h.var];
                g.new_field_handle(v, &v.members[k], h.f)?
            }
            HandleKind::Members => g.new_members(&target.vars[h.var])?,
            HandleKind::Choices => g.new_choices(&target.vars),
        };
        let root = g.b.close_block(blk, Some(x), h.ty, SYN);
        let (body, wanted) = g.finish(root)?;
        handles.extend(wanted);
        out.items.push(Item::new(
            h.def,
            names.syms.intern("handle"),
            false,
            ItemData::Method {
                owner,
                sig: FnSig::simple(Vec::new(), Vec::new(), helper_ret(cx, mode, h)),
                has_body: true,
                call: CallAttrs::default(),
            },
        ));
        out.bodies.push(body);
    }
    Ok(out)
}

/// A supplied factory's signature is independent of the concrete tuple.
/// Its instance arguments are [tuple] or [tuple, field type].
fn helper_ret(cx: &Cx<'_, '_>, mode: Handles, h: Handle) -> Ty {
    if matches!(mode, Handles::Methods(_)) {
        return h.ty;
    }
    let names = cx.names;
    let g = Gen::new(cx, param(names, h.def, 0), h.def, mode);
    match h.kind {
        HandleKind::Variant => g.variant_ty(),
        HandleKind::Field(_) => g.handle_ty(param(names, h.def, 1)),
        HandleKind::Members => g.members_ty(),
        HandleKind::Choices => g.choices_ty(),
    }
}

/// The body of `Structure`'s method `method` at `target`, a type the
/// compiler supplies `Structure` for (a tuple, `crates/hd_mono/DESIGN.md` §13.6). The body
/// belongs to the trait method itself: its signature is the trait's with
/// `Self` replaced by the target, and the method's own parameters stay the
/// trait method's, so an instance's arguments are `[target, own...]`.
/// Handles and directories use cached factories shared by every traversal.
/// `None` for a method the generator does not write.
pub fn supplied(cx: &Cx<'_, '_>, target: &Target, method: DefId) -> StageResult<Option<Supplied>> {
    let names = cx.names;
    let st = names.known.structure;
    let Some((name, _, trait_sig)) = structure_methods(cx).into_iter().find(|m| m.1 == method)
    else {
        return Ok(None);
    };
    let sig = subst_sig(names, &trait_sig, &|p: ParamRef| {
        (p.owner == st && p.index == 0).then_some(target.ty)
    });
    let mode = Handles::Supplied;
    let g = Gen::new(cx, target.ty, method, mode);
    let Some((body, handles)) = method_body(g, target, &name, &sig)? else {
        return Ok(None);
    };
    let helpers = handle_bodies(cx, target, mode, handles)?;
    Ok(Some(Supplied { body, helpers }))
}

/// Rebuild only the supplied traversal after specialization proves that
/// Source.next visits the dense member directory by cursor. Fact-bearing
/// and sparse directories retain their original factory and lookups.
///
/// # Errors
/// The same generated-body verification errors as [`supplied`].
pub fn counted_build(
    cx: &Cx<'_, '_>,
    target: &Target,
    method: DefId,
    cursor: u32,
    sequential: bool,
    subject: Option<u32>,
) -> StageResult<Option<Body>> {
    if target.vars.iter().any(|v| {
        v.members
            .iter()
            .enumerate()
            .any(|(i, m)| m.omitted || m.facts.is_some() || m.position as usize != i)
    }) {
        return Ok(None);
    }
    let Some((_, _, sig)) = structure_methods(cx)
        .into_iter()
        .find(|(name, def, _)| name == "build" && *def == method)
    else {
        return Ok(None);
    };
    let sig = subst_sig(cx.names, &sig, &|p: ParamRef| {
        (p.owner == cx.names.known.structure && p.index == 0).then_some(target.ty)
    });
    let mut g = Gen::new(cx, target.ty, method, Handles::Supplied);
    g.cursor = Some(cursor);
    g.sequential = sequential;
    g.subject = subject;
    Ok(Some(g.build_body(&sig, &target.vars)?.0))
}

/// The traversal whose generated family contains `method`. Hidden tuple
/// factories remain addressable after specialization removes that traversal.
/// Protocol methods are a fixed-size list; handle requests never search members.
#[must_use]
pub fn supplied_root(cx: &Cx<'_, '_>, method: DefId) -> Option<DefId> {
    let names = cx.names;
    let parent = names
        .paths
        .parent(hd_base::PathId::from_raw(method.raw()))
        .raw();
    if parent == names.known.structure.raw() {
        return structure_methods(cx)
            .into_iter()
            .find_map(|(_, def, _)| (def == method).then_some(def));
    }
    let owner = hidden_method(names, names.known.structure, "tuple");
    if parent != owner.raw() {
        return None;
    }
    let name = match generated_body(names, method)? {
        GeneratedBody::Handle(GeneratedHandle::Variant { .. } | GeneratedHandle::Field { .. }) => {
            "walk"
        }
        GeneratedBody::Handle(GeneratedHandle::Members { .. } | GeneratedHandle::Choices) => {
            "build"
        }
        _ => return None,
    };
    structure_methods(cx)
        .into_iter()
        .find_map(|(n, def, _)| (n == name).then_some(def))
}

/// A type parameter of `owner`.
fn param(names: &Names<'_>, owner: DefId, index: u16) -> Ty {
    names
        .pool
        .intern_ty(&TyData::Param(ParamRef { owner, index }))
}

/// A signature with `f` applied to its types and bounds.
pub fn subst_sig(names: &Names<'_>, sig: &FnSig, f: &dyn Fn(ParamRef) -> Option<Ty>) -> FnSig {
    let pool = names.pool;
    let mut s = sig.clone();
    for (_, t) in &mut s.params {
        *t = pool.subst(*t, f);
    }
    s.ret = pool.subst(s.ret, f);
    s.row = pool.subst_row(s.row, f);
    s.generics = sig
        .generics
        .iter()
        .map(|g| Generic {
            bounds: g.bounds.iter().map(|b| pool.subst(*b, f)).collect(),
            default: g.default.map(|d| pool.subst(d, f)),
            ..g.clone()
        })
        .collect();
    for (p, b) in &mut s.wheres {
        *p = pool.subst(*p, f);
        *b = pool.subst(*b, f);
    }
    s
}

/// Where a traversal's handles come from.
#[derive(Clone, Copy)]
enum Handles {
    /// Calls of the hidden handle methods of the `Structure`'s owner,
    /// whose bodies the derivation adds once.
    Methods(DefId),
    /// Supplied tuple factories, instantiated at the exact tuple type.
    Supplied,
}

impl Handles {
    fn owner(self, names: &Names<'_>) -> DefId {
        match self {
            Self::Methods(owner) => owner,
            Self::Supplied => hidden_method(names, names.known.structure, "tuple"),
        }
    }
}

/// Deterministic discovery order with expected constant-time membership.
/// Shared by traversal requests and the directory dependency worklist.
struct UniqueWorklist<T> {
    rows: Vec<T>,
    seen: HashSet<T>,
}

impl<T> Default for UniqueWorklist<T> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            seen: HashSet::default(),
        }
    }
}

impl<T: Copy + Eq + std::hash::Hash> UniqueWorklist<T> {
    fn from_rows(rows: Vec<T>) -> Self {
        let mut out = Self::default();
        out.extend(rows);
        out
    }

    fn insert(&mut self, value: T) {
        if self.seen.insert(value) {
            self.rows.push(value);
        }
    }

    fn extend(&mut self, rows: impl IntoIterator<Item = T>) {
        for value in rows {
            self.insert(value);
        }
    }
}

/// One generated body under construction.
struct Gen<'a, 'n> {
    cx: &'a Cx<'a, 'n>,
    names: &'a Names<'n>,
    b: TirBuilder,
    /// The target, over its parameters.
    target: Ty,
    /// Proven cursor of a counted Source.next.
    cursor: Option<u32>,
    sequential: bool,
    subject: Option<u32>,
    handles: Handles,
    /// The handle methods this body calls, built by their own bodies.
    wanted: UniqueWorklist<Handle>,
}

/// One handle of a derivation (`annot.handle.constants`): a hidden method
/// of the `Structure`'s owner with no parameter that builds it once per
/// owner instance, so every walker and every traversal gets the same
/// value.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum HandleKind {
    Variant,
    Field(usize),
    Members,
    Choices,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Handle {
    var: usize,
    kind: HandleKind,
    /// The handle's `F`: the member's read or declared type.
    f: Ty,
    def: DefId,
    ty: Ty,
}

const SYN: NodeIdx = NodeIdx::NONE;

impl<'a, 'n> Gen<'a, 'n> {
    fn new(cx: &'a Cx<'a, 'n>, target: Ty, def: DefId, handles: Handles) -> Self {
        Gen {
            cx,
            names: cx.names,
            b: TirBuilder::new(def, BodyKind::DeriveInstance),
            target,
            handles,
            cursor: None,
            sequential: false,
            subject: None,
            wanted: UniqueWorklist::default(),
        }
    }

    /// A call of the owner's handle method for `h`.
    fn handle_call(&mut self, owner: DefId, h: Handle) -> Ref {
        let pool = self.names.pool;
        let own: Vec<Ty> = match self.handles {
            Handles::Methods(_) => {
                let n = self.cx.items.item(owner).map_or(0, |i| i.generics.len());
                (0..n)
                    .map(|i| param(self.names, owner, u16::try_from(i).unwrap_or(u16::MAX)))
                    .collect()
            }
            Handles::Supplied => match h.kind {
                HandleKind::Field(_) => vec![self.target, h.f],
                _ => vec![self.target],
            },
        };
        self.wanted.insert(h);
        self.b.call(
            &Callee::Item {
                def: h.def,
                targs: pool.list(&own),
            },
            &[],
            Providers::None,
            h.ty,
            SYN,
        )
    }

    /// The handle `Variant[S]` of `v`.
    fn variant_handle(&mut self, v: &Var) -> Ref {
        let owner = self.handles.owner(self.names);
        // A variant's index is its place in the variant list.
        let var = v.index as usize;
        let ty = self.variant_ty();
        let def = hidden_method(self.names, owner, &format!("handle {}", v.index));
        self.handle_call(
            owner,
            Handle {
                var,
                kind: HandleKind::Variant,
                f: Ty::VOID,
                def,
                ty,
            },
        )
    }

    /// The handle `Field[S, F]` of member `m` of `v`; a declared-type
    /// handle of a `mut` member is its own.
    fn field_handle(&mut self, v: &Var, m: &Mem, f: Ty) -> Ref {
        let owner = self.handles.owner(self.names);
        // A member's position is its place in the variant's members.
        let (var, mem) = (v.index as usize, m.position as usize);
        let ty = self.handle_ty(f);
        let declared = if f == m.ty { "" } else { " declared" };
        let def = hidden_method(
            self.names,
            owner,
            &format!("handle {} {}{declared}", v.index, m.position),
        );
        self.handle_call(
            owner,
            Handle {
                var,
                kind: HandleKind::Field(mem),
                f,
                def,
                ty,
            },
        )
    }

    /// The chosen variant's immutable member directory, shared by builds.
    fn members(&mut self, v: &Var) -> Ref {
        let owner = self.handles.owner(self.names);
        let ty = self.members_ty();
        let def = hidden_method(self.names, owner, &format!("members {}", v.index));
        self.handle_call(
            owner,
            Handle {
                var: v.index as usize,
                kind: HandleKind::Members,
                f: Ty::VOID,
                def,
                ty,
            },
        )
    }

    /// The directory `Members[S]` of `v`'s walked members, with one key
    /// per member, each a reference to its own record.
    fn new_members(&mut self, v: &Var) -> StageResult<Ref> {
        let (mut infos, mut keys) = (Vec::new(), Vec::new());
        let member_t = self.adt(self.std("Member"), &[]);
        let s = self.target;
        let key_def = self.std("KeyRecord");
        let key_t = self.record_ref(key_def, &[s]);
        // A `Member` holds its facts' list, so it does not copy: the entry
        // and the key each build their own, as the field handle does. One
        // capture-free closure serves every key.
        let any = self.closure(&[s], Ty::BOOL, |g, _| Ok(g.bool_(true)))?;
        for m in v.members.iter().filter(|m| !m.omitted) {
            infos.push(self.member_info(v, m));
            let info = self.member_info(v, m);
            let key = self.new_data(key_def, &[s], &[("info", info), ("hd_type", any)]);
            keys.push(self.static_ref(key, key_t));
        }
        let lt = self.adt(self.names.known.list, &[member_t]);
        let infos = self.new_list(lt, &infos);
        let kt = self.adt(self.names.known.list, &[key_t]);
        let keys = self.new_list(kt, &keys);
        let def = self.std("MembersRecord");
        let record = self.new_data(def, &[s], &[("infos", infos), ("hd_keys", keys)]);
        Ok(self.static_ref(record, self.members_ty()))
    }

    /// One variant directory per derived type, rather than per build.
    fn choices(&mut self) -> Ref {
        let owner = self.handles.owner(self.names);
        let ty = self.choices_ty();
        let def = hidden_method(self.names, owner, "choices");
        self.handle_call(
            owner,
            Handle {
                var: 0,
                kind: HandleKind::Choices,
                f: Ty::VOID,
                def,
                ty,
            },
        )
    }

    fn new_choices(&mut self, vars: &[Var]) -> Ref {
        let mut handles = Vec::new();
        for v in vars {
            handles.push(self.variant_handle(v));
        }
        let ty = self.adt(self.names.known.list, &[self.variant_ty()]);
        let list = self.new_list(ty, &handles);
        self.static_ref(list, self.choices_ty())
    }

    /// The variant directory's type `*List[Variant[S]]`: a reference to
    /// the list in static data, which every build lends to its source's
    /// `variant` (`annot.build.enum-variant`), so no build copies or counts
    /// it.
    fn choices_ty(&self) -> Ty {
        let list = self.adt(self.names.known.list, &[self.variant_ty()]);
        self.names.pool.reference(list, false, true)
    }

    fn std(&self, name: &str) -> DefId {
        self.names.item(hd_resolve::known::META_MODULE, name)
    }

    fn adt(&self, def: DefId, args: &[Ty]) -> Ty {
        let pool = self.names.pool;
        pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(args)))
    }

    /// A shared reference to the `std.meta` record `def[args]`, the
    /// type of a handle, key or member directory.
    fn record_ref(&self, def: DefId, args: &[Ty]) -> Ty {
        let record = self.adt(def, args);
        self.names.pool.reference(record, false, true)
    }

    /// A member's handle type `Field[S, F]`: a shared reference to its
    /// `FieldRecord[S, F]`.
    fn handle_ty(&self, f: Ty) -> Ty {
        self.record_ref(self.names.known.field, &[self.target, f])
    }

    /// A variant's handle type `Variant[S]`: a shared reference to its
    /// `VariantRecord[S]`.
    fn variant_ty(&self) -> Ty {
        self.record_ref(self.std("VariantRecord"), &[self.target])
    }

    /// A member directory's type `Members[S]`: a shared reference to its
    /// `MembersRecord[S]`.
    fn members_ty(&self) -> Ty {
        self.record_ref(self.std("MembersRecord"), &[self.target])
    }

    /// The value at `path` in the `std.meta` record that `r` refers
    /// to, read in one place: each step is a struct and its field.
    fn record_path(&mut self, r: Ref, path: &[(DefId, &str)], t: Ty) -> Ref {
        let mut proj = vec![Proj::Deref];
        for &(def, name) in path {
            let (k, _) = self.std_field(def, name);
            proj.push(Proj::Field(k));
        }
        let word = self.b.place(&Place {
            root: PlaceRoot::Value(r),
            proj,
        });
        self.b.emit(Tag::Read, word, ReadMode::Copy as u32, t, SYN)
    }

    /// A reference of type `t` to `record`, held in a local's cell, which
    /// a handle body places in static data (`hd_wasm`), so the
    /// reference is one address no count changes.
    fn static_ref(&mut self, record: Ref, t: Ty) -> Ref {
        let rt = self.b.ty_of(record);
        let held = self.b.local(
            rt,
            self.names.syms.intern("$record"),
            local_flags::READ
                | local_flags::ASSIGNED
                | local_flags::CAPTURED
                | local_flags::CAPTURED_ASSIGNED,
            SYN,
        );
        self.b.set(held, record, SYN);
        let word = self.b.place(&Place::local(held));
        self.b.emit(Tag::Ref, word, 0, t, SYN)
    }

    fn fn_ty(&self, params: &[Ty], result: Ty) -> Ty {
        let pool = self.names.pool;
        pool.intern_ty(&TyData::Fn {
            params: pool.list(params),
            result,
            row: hd_types::RowId::EMPTY,
            suspends: false,
            inputs: hd_types::Inputs::Fixed,
            deps: pool.types().fn_deps_written(params, result, &[]),
        })
    }

    /// The fields of a `std.meta` struct.
    fn std_fields(&self, def: DefId) -> &'a [hd_resolve::Field] {
        let fields = self.cx.items.item(def).and_then(|i| match &i.data {
            ItemData::Struct(fields, _) => Some(fields.as_slice()),
            _ => None,
        });
        // ruled out: checker/mono views include the records of annot.structure.decl.
        assert!(
            fields.is_some(),
            "resolver must supply the structure record"
        );
        fields.as_slice()[0]
    }

    /// A required metadata field's declared index and data.
    fn std_field(&self, def: DefId, name: &str) -> (u32, &'a hd_resolve::Field) {
        let field = (0u32..)
            .zip(self.std_fields(def))
            .find(|(_, f)| self.names.text(f.name) == name);
        // ruled out: record paths and metadata reads name the declared fields
        // of annot.structure.decl; their TIR field indices are u32.
        assert!(
            field.is_some(),
            "structure record must declare field {name}"
        );
        field.as_slice()[0]
    }

    /// A nongeneric `std.meta` metadata field's declared type.
    fn field_ty(&self, def: DefId, field: &str) -> Ty {
        self.std_field(def, field).1.ty
    }

    /// A data value of `def[args]` from its fields' values by name, in
    /// declaration order.
    fn new_data(&mut self, def: DefId, args: &[Ty], vals: &[(&str, Ref)]) -> Ref {
        let fs = self.std_fields(def);
        let mut refs = Vec::new();
        for f in fs {
            let n = self.names.text(f.name);
            let value = vals.iter().find(|(k, _)| *k == n);
            // ruled out: each generator constructor supplies the declared record fields.
            assert!(
                value.is_some(),
                "structure constructor must supply field {n}"
            );
            refs.push(value.as_slice()[0].1);
        }
        let rec = self.b.refs_record(&refs);
        let t = self.adt(def, args);
        self.b.emit(Tag::NewStruct, NONE, rec, t, SYN)
    }

    fn str_(&mut self, s: &str) -> Ref {
        self.b.const_str(s)
    }

    fn usize_(&mut self, n: u32) -> Ref {
        self.b.const_value(Ty::prim(Prim::Usize), u64::from(n))
    }

    fn bool_(&mut self, v: bool) -> Ref {
        self.b.const_value(Ty::BOOL, u64::from(v))
    }

    /// A payload-free variant `index` of `t` (`.None`, `SelfRef.Absent`).
    fn unit_variant(&mut self, index: u32, t: Ty) -> Ref {
        let rec = self.b.refs_record(&[]);
        self.b.emit(Tag::NewVariant, index, rec, t, SYN)
    }

    /// An empty list of type `t` (a `List[...]`).
    fn empty_list(&mut self, t: Ty) -> Ref {
        self.new_list(t, &[])
    }

    /// A list `lt` of `items`, built as a list literal is
    /// (`expr.list.builder`): `literal_with_capacity` of their count, then
    /// one `literal_push` of each on a local holding it.
    fn new_list(&mut self, lt: Ty, items: &[Ref]) -> Ref {
        let names = self.names;
        let pool = names.pool;
        let from_list = names.known.boundary.from_list;
        let targs = pool.list(&[self.list_item(lt)]);
        let call = |method| Callee::TraitMethod {
            trait_: from_list,
            method,
            self_ty: lt,
            targs,
            choice: (ChoiceKind::Bound, 0),
        };
        let n = self.usize_(u32::try_from(items.len()).unwrap_or(u32::MAX));
        let with_capacity = call(names.known.boundary.list_with_capacity);
        let v = self.b.call(&with_capacity, &[n], Providers::None, lt, SYN);
        if items.is_empty() {
            return v;
        }
        let l = self.b.local(
            lt,
            names.syms.intern("$list"),
            local_flags::READ | local_flags::ASSIGNED,
            SYN,
        );
        self.b.set(l, v, SYN);
        let push = call(names.known.boundary.push);
        let rt = pool.reference(lt, true, false);
        for &x in items {
            let word = self.b.place(&Place::local(l));
            let r = (self.b).emit(Tag::Ref, word, ref_word::LOCAL | ref_word::MUT, rt, SYN);
            self.b.call(&push, &[r, x], Providers::None, Ty::VOID, SYN);
        }
        self.b.get(l, ReadMode::Move, lt, SYN)
    }

    /// `Facts { items: box::[List[*dyn Inspectable]]([]) }`: the field is a `*List` every copy of
    /// the `Facts` shares (`annot.structure.reference-facts`).
    fn no_facts(&mut self) -> Ref {
        let facts = self.std("Facts");
        let shared = self.field_ty(facts, "items");
        let lt = match self.names.pool.get(shared) {
            TyData::Ref { inner, .. } => inner,
            _ => shared,
        };
        let list = self.empty_list(lt);
        let items = self.static_ref(list, shared);
        self.new_data(facts, &[], &[("items", items)])
    }

    /// The `Facts` that `body` builds (`annot.fact.read`): a call of it,
    /// like a default's, since it takes no argument; or `Facts { items:
    /// [] }` with no body.
    fn facts_value(&mut self, body: Option<DefId>) -> Ref {
        let Some(def) = body else {
            return self.no_facts();
        };
        let t = self.adt(self.std("Facts"), &[]);
        let targs = self.facts_args(def);
        let a = self.b.refs_record(&[Ref(def.raw()), Ref(targs.0)]);
        let earlier = self.b.call_args_record(&[], hd_tir::ir::Providers::None);
        self.b.emit(Tag::DefaultCall, a, earlier, t, SYN)
    }

    /// The instance arguments of the facts body `def` here: a typed fact
    /// is a value at the member's type (`annot.typed-fact.check`), so a
    /// generic target's facts body is generic too. A body of the struct
    /// or enum itself takes the target's arguments; one of a derivation
    /// that owns this `Structure` takes the derivation's own parameters.
    fn facts_args(&self, def: DefId) -> TyList {
        let names = self.names;
        let pool = names.pool;
        let owner = DefId::from_raw(
            names
                .paths
                .parent(hd_base::PathId::from_raw(def.raw()))
                .raw(),
        );
        if let TyData::Adt(AdtId::Declared(data), args) = pool.get(self.target)
            && data == owner
        {
            return args;
        }
        let n = self.cx.items.item(owner).map_or(0, |i| i.generics.len());
        let own: Vec<Ty> = (0..n)
            .map(|i| param(names, owner, u16::try_from(i).unwrap_or(u16::MAX)))
            .collect();
        pool.list(&own)
    }

    /// `VariantInfo.shared` of `v` (`annot.variant.shared-pairs`): each
    /// shared field's name with its value, read from its global.
    fn shared_pairs(&mut self, v: &Var) -> Ref {
        let pool = self.names.pool;
        let lt = self.field_ty(self.std("VariantInfo"), "shared");
        // ruled out: annot.structure.decl/annot.variant.shared-pairs declare
        // VariantInfo.shared as List[(string, *dyn Inspectable)].
        let (def, args) = pool.adt_parts(lt);
        assert_eq!(
            def, self.names.known.list,
            "VariantInfo.shared must be List"
        );
        let pair_t = pool.list_items(args)[0];
        // ruled out: shared pairs erase values to *dyn Inspectable, as
        // annot.variant.shared-pairs declares; no field-dependent type remains.
        let inner = pool.bare_trait(self.names.known.inspectable);
        let mut pairs = Vec::new();
        for f in &v.shared {
            let name = self.str_(&f.name);
            let global = self.b.place(&Place {
                root: PlaceRoot::Global(f.global, f.ty),
                proj: vec![],
            });
            let x = (self.b).emit(Tag::Read, global, ReadMode::Copy as u32, f.ty, SYN);
            let value = self.erase_value_reference(x, f.ty, inner);
            let rec = self.b.refs_record(&[name, value]);
            pairs.push(self.b.emit(Tag::NewTuple, NONE, rec, pair_t, SYN));
        }
        self.new_list(lt, &pairs)
    }

    fn self_ref(&mut self, k: u32) -> Ref {
        let t = self.adt(self.std("SelfRef"), &[]);
        self.unit_variant(k, t)
    }

    /// A closure `fn(params) -> ret` with no capture; `body` returns its
    /// value from the parameters' locals.
    fn closure(
        &mut self,
        params: &[Ty],
        ret: Ty,
        body: impl FnOnce(&mut Self, &[LocalId]) -> StageResult<Ref>,
    ) -> StageResult<Ref> {
        let syms = self.names.syms;
        let ls: Vec<LocalId> = params
            .iter()
            .enumerate()
            .map(|(i, t)| {
                self.b
                    .local(*t, syms.intern(&format!("p{i}")), local_flags::PARAM, SYN)
            })
            .collect();
        let m = self.b.open_sub(&ls);
        let blk = self.b.open_block();
        let v = body(self, &ls)?;
        let tail = (self.b.ty_of(v) != Ty::NEVER).then_some(v);
        let root = self.b.close_block(blk, tail, ret, SYN);
        let ft = self.fn_ty(params, ret);
        Ok(self.b.close_sub(m, root, ft, SYN))
    }

    /// Erases an existing reference while preserving its place identity:
    /// a `RefDyn`, as the checker's `build_dyn_ref` makes one, whose block
    /// makes the trait value converting the reference
    /// (`crates/hd_tir/DESIGN.md` §4.13.11).
    fn erase_reference(&mut self, src: Ref, src_ty: Ty, tv: Ty) -> Ref {
        let pool = self.names.pool;
        let held = self
            .b
            .local(src_ty, self.names.syms.intern("$reference"), 0, SYN);
        self.b.set(held, src, SYN);
        let rt = pool.reference(tv, false, true);
        let addr = self.b.open_block();
        let source = self.b.get(held, ReadMode::Copy, src_ty, SYN);
        let value = self
            .b
            .coerce(Coercion::RefToTraitValue, NONE, source, tv, SYN);
        let addr = self.b.close_block(addr, Some(value), tv, SYN);
        self.b.emit(Tag::RefDyn, addr.0, NONE, rt, SYN)
    }

    /// A copied value in a new object, erased as a shared trait reference.
    fn erase_value_reference(&mut self, value: Ref, ty: Ty, tv: Ty) -> Ref {
        let pool = self.names.pool;
        let reference = pool.reference(ty, true, true);
        let source = self.b.call(
            &Callee::Item {
                def: self.names.known.host_provider,
                targs: pool.list(&[ty]),
            },
            &[value],
            Providers::None,
            reference,
            SYN,
        );
        self.erase_reference(source, reference, tv)
    }

    fn shared(&self, t: Ty) -> Ty {
        self.names.pool.reference(t, false, false)
    }

    /// Lends the target for a tag test without acquiring its value.
    fn borrowed_value(&mut self, s: Ref) -> Ref {
        let place = self.b.place(&Place {
            root: PlaceRoot::Value(s),
            proj: vec![Proj::Deref],
        });
        self.b
            .emit(Tag::Read, place, ReadMode::Borrow as u32, self.target, SYN)
    }

    /// Lends member `m` in the target that `s` refers to, without copying it.
    fn member_reference(&mut self, s: Ref, v: &Var, m: &Mem, t: Ty) -> Ref {
        // A newtype's sole member has the same representation as its
        // owner. Lend that place as its base, as a derived receiver does.
        if matches!(
            self.cx.items.item(v.def).map(|i| &i.data),
            Some(ItemData::Newtype(..))
        ) {
            return self
                .b
                .coerce(Coercion::Weaken, NONE, s, self.shared(t), SYN);
        }
        let mut proj = vec![Proj::Deref];
        match v.shape {
            Shape::Data | Shape::Tuple => proj.push(Proj::Field(m.field)),
            Shape::Enum => proj.extend([Proj::Variant(v.index), Proj::Field(m.field)]),
        }
        let place = self.b.place(&Place {
            root: PlaceRoot::Value(s),
            proj,
        });
        // A local reference, which the checker marks (`lower_body_refs`).
        self.b
            .emit(Tag::Ref, place, ref_word::LOCAL, self.shared(t), SYN)
    }

    /// `SwitchTag s [#index then else]` of type `t`.
    fn switch_tag(&mut self, s: Ref, index: u32, then: Ref, other: Ref, t: Ty) -> Ref {
        let rec = self.b.refs_record(&[Ref(index), then, other]);
        self.b.emit(Tag::SwitchTag, s.0, rec, t, SYN)
    }

    /// A tag test of a borrowed enum uses the ordinary match decision
    /// region, so ownership lends its scrutinee instead of copying it.
    fn switch_borrowed_tag(&mut self, s: Ref, index: u32, then: Ref, other: Ref, t: Ty) -> Ref {
        let db = self.b.open_block();
        let value = self.borrowed_value(s);
        let yes = self.b.open_block();
        self.b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, SYN);
        let yes = self.b.close_block(yes, None, Ty::NEVER, SYN);
        let no = self.b.open_block();
        self.b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, SYN);
        let no = self.b.close_block(no, None, Ty::NEVER, SYN);
        self.switch_tag(value, index, yes, no, Ty::VOID);
        let decision = self.b.close_block(db, None, Ty::NEVER, SYN);
        let blocks = self.b.refs_record(&[decision, then, other]);
        self.b.emit(Tag::Match, s.0, blocks, t, SYN)
    }

    /// A categorized panic (`flow.panic.report`), through std's
    /// `panic_with` intrinsic: a `never` value.
    fn panic(&mut self, category: &str, message: &str) -> Ref {
        let def = self
            .names
            .item(hd_resolve::known::BYTES_MODULE, "panic_with");
        let c = self.str_(category);
        let msg = self.str_(message);
        self.b.call(
            &Callee::Item {
                def,
                targs: TyList::EMPTY,
            },
            &[c, msg],
            Providers::None,
            Ty::VOID,
            SYN,
        );
        self.b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, SYN)
    }

    fn doc_value(&mut self, v: &Var, member: Option<&Mem>, type_doc: bool) -> Ref {
        let names = self.names;
        if v.def == DefId::NONE {
            let ty = self.field_ty(self.std("Member"), "doc");
            return self.unit_variant(0, ty);
        }
        let mut path = Vec::new();
        let owner = if v.shape == Shape::Enum {
            let p = hd_base::PathId::from_raw(v.def.raw());
            if !type_doc {
                path.push(names.paths.segment(p).to_owned());
            }
            DefId::from_raw(names.paths.parent(p).raw())
        } else {
            v.def
        };
        if let Some(m) = member {
            path.push(m.declared.clone());
        }
        let text = self
            .cx
            .items
            .item(owner)
            .and_then(|i| i.docs.iter().find(|(p, _)| *p == path))
            .map(|(_, text)| text.clone());
        let ty = self.field_ty(self.std("Member"), "doc");
        match text {
            Some(text) => {
                let value = self.str_(&text);
                let rec = self.b.refs_record(&[value]);
                self.b.emit(Tag::NewVariant, 1, rec, ty, SYN)
            }
            None => self.unit_variant(0, ty),
        }
    }

    /// `VariantInfo` of `v`.
    fn variant_info(&mut self, v: &Var) -> Ref {
        let vi = self.std("VariantInfo");
        let name = self.str_(&v.name);
        let index = self.usize_(v.index);
        let facts = self.facts_value(v.facts);
        let doc = self.doc_value(v, None, false);
        let type_doc = self.doc_value(v, None, true);
        let of_data = self.bool_(v.of_data());
        let positional = self.usize_(
            v.members
                .iter()
                .filter(|m| m.positional)
                .fold(0, |n, _| n + 1),
        );
        let named = self.usize_(
            v.members
                .iter()
                .filter(|m| !m.positional)
                .fold(0, |n, _| n + 1),
        );
        let included_positional = self.usize_(
            v.members
                .iter()
                .filter(|m| m.positional && !m.omitted)
                .fold(0, |n, _| n + 1),
        );
        let shared = self.shared_pairs(v);
        let self_ref = self.self_ref(v.self_ref);
        self.new_data(
            vi,
            &[],
            &[
                ("name", name),
                ("index", index),
                ("facts", facts),
                ("doc", doc),
                ("type_doc", type_doc),
                ("of_data", of_data),
                ("positional", positional),
                ("named", named),
                ("included_positional", included_positional),
                ("shared", shared),
                ("self_ref", self_ref),
            ],
        )
    }

    /// The handle `Variant[S]` of `v` (`annot.handle.constants`), with
    /// `holds` (`annot.handle.holds`).
    fn new_variant_handle(&mut self, v: &Var) -> StageResult<Ref> {
        let info = self.variant_info(v);
        let s = self.target;
        let of_data = v.of_data();
        let index = v.index;
        let borrowed = self.shared(s);
        let holds = self.closure(&[borrowed], Ty::BOOL, |g, ps| {
            if of_data {
                return Ok(g.bool_(true));
            }
            let source = g.b.get(ps[0], ReadMode::Copy, borrowed, SYN);
            let tb = g.b.open_block();
            let t = g.bool_(true);
            let then = g.b.close_block(tb, Some(t), Ty::BOOL, SYN);
            let eb = g.b.open_block();
            let f = g.bool_(false);
            let other = g.b.close_block(eb, Some(f), Ty::BOOL, SYN);
            Ok(g.switch_borrowed_tag(source, index, then, other, Ty::BOOL))
        })?;
        let var = self.std("VariantRecord");
        let record = self.new_data(var, &[s], &[("info", info), ("hd_holds", holds)]);
        Ok(self.static_ref(record, self.variant_ty()))
    }

    /// `Member` of `m`.
    fn member_info(&mut self, v: &Var, m: &Mem) -> Ref {
        let mi = self.std("Member");
        let name = self.str_(&m.name);
        let position = self.usize_(m.position);
        let facts = self.facts_value(m.facts);
        let doc = self.doc_value(v, Some(m), false);
        let embedded = self.bool_(m.embedded);
        let positional = self.bool_(m.positional);
        let self_ref = self.self_ref(m.self_ref);
        self.new_data(
            mi,
            &[],
            &[
                ("name", name),
                ("position", position),
                ("facts", facts),
                ("doc", doc),
                ("embedded", embedded),
                ("positional", positional),
                ("self_ref", self_ref),
            ],
        )
    }

    /// The handle `Field[S, F]` of member `m` of `v`, `F` being `f`
    /// (`annot.handle.*`): `get` reads the member, panicking with
    /// `structure-variant-mismatch` on another variant; `default` runs
    /// the member's declared default.
    fn new_field_handle(&mut self, v: &Var, m: &Mem, f: Ty) -> StageResult<Ref> {
        let info = self.member_info(v, m);
        let s = self.target;
        let borrowed = self.shared(s);
        let result = self.shared(f);
        let get = self.closure(&[borrowed], result, |g, ps| {
            let x = g.b.get(ps[0], ReadMode::Copy, borrowed, SYN);
            if v.of_data() {
                return Ok(g.member_reference(x, v, m, f));
            }
            let tb = g.b.open_block();
            let val = g.member_reference(x, v, m, f);
            let then = g.b.close_block(tb, Some(val), result, SYN);
            let eb = g.b.open_block();
            g.panic(
                "structure-variant-mismatch",
                &format!("the value does not hold the variant `{}`", v.name),
            );
            let other = g.b.close_block(eb, None, Ty::NEVER, SYN);
            Ok(g.switch_borrowed_tag(x, v.index, then, other, result))
        })?;
        let has_default = self.bool_(m.has_default);
        let opt = self.names.pool.applied(self.names.known.option, f);
        let default = self.closure(&[], opt, |g, _| {
            if !m.has_default {
                return Ok(g.unit_variant(0, opt));
            }
            let d = g.default_of(v, m, f);
            let rec = g.b.refs_record(&[d]);
            Ok(g.b.emit(Tag::NewVariant, 1, rec, opt, SYN))
        })?;
        let field = self.names.known.field;
        let record = self.new_data(
            field,
            &[s, f],
            &[
                ("info", info),
                ("hd_get", get),
                ("hd_has_default", has_default),
                ("hd_default", default),
            ],
        );
        Ok(self.static_ref(record, self.handle_ty(f)))
    }

    /// A call of a walker, describer or source method through the body's
    /// own parameter `w`: its result.
    fn protocol_call(
        &mut self,
        trait_: DefId,
        method: &str,
        w: (LocalId, Ty),
        method_args: &[Ty],
        args: &[Ref],
    ) -> Ref {
        let names = self.names;
        let pool = names.pool;
        let mdef = self.trait_method(trait_, method);
        let sig = self.cx.method_sig(mdef);
        // `w` is a `&mut W` (annot.structure.protocol-ref); each protocol
        // method takes `&mut self`, so the call passes the reference on.
        let wt = match pool.get(w.1) {
            TyData::Ref { inner, .. } => inner,
            _ => w.1,
        };
        let s = self.target;
        let ret = pool.subst(sig.ret, &|p: ParamRef| {
            if p.owner == trait_ {
                Some(if p.index == 0 { wt } else { s })
            } else if p.owner == mdef {
                method_args.get(usize::from(p.index)).copied()
            } else {
                None
            }
        });
        let protocol = self.cx.protocol_args(trait_, s);
        let ret = hd_types::with_assoc_args(pool.types(), ret, trait_, pool.list(&protocol));
        let recv = self.b.get(w.0, ReadMode::Copy, w.1, SYN);
        let mut all = vec![recv];
        all.extend_from_slice(args);
        let mut targs = protocol;
        targs.extend_from_slice(method_args);
        self.b.call(
            &Callee::TraitMethod {
                trait_,
                method: mdef,
                self_ty: wt,
                targs: pool.list(&targs),
                choice: (ChoiceKind::Bound, 0),
            },
            &all,
            Providers::None,
            ret,
            SYN,
        )
    }

    /// `trait_`'s declared method `method`.
    fn trait_method(&self, trait_: DefId, method: &str) -> DefId {
        let t = self.cx.trait_data(trait_);
        let member = t
            .methods
            .iter()
            .find(|(n, _)| self.names.text(*n) == method);
        // ruled out: callers name only std traits' declared methods.
        assert!(member.is_some(), "std trait must declare method {method}");
        member.as_slice()[0].1
    }

    /// The error type of a `Result` value `r`.
    fn result_args(&self, r: Ref) -> (Ty, Ty) {
        let pool = self.names.pool;
        // ruled out: std protocol methods consumed by try_void/try_value declare
        // Result[success, Error]; substitution preserves its constructor and arguments.
        let (def, args) = pool.adt_parts(self.b.ty_of(r));
        assert_eq!(
            def, self.names.known.result,
            "protocol results must be Result"
        );
        let items = pool.list_items(args);
        (items[0], items[1])
    }

    /// `r?` for a `Result[void, E]` in a body whose result type is `ret`.
    fn try_void(&mut self, r: Ref, ret: Ty) {
        let (_, err) = self.result_args(r);
        let ob = self.b.open_block();
        let ok = self.b.close_block(ob, None, Ty::VOID, SYN);
        let eb = self.b.open_block();
        let e = self.b.payload(r, (1, 0), ReadMode::Move, err, SYN);
        let rec = self.b.refs_record(&[e]);
        let v = self.b.emit(Tag::NewVariant, 1, rec, ret, SYN);
        self.b.emit(Tag::Return, v.0, NONE, Ty::NEVER, SYN);
        let other = self.b.close_block(eb, None, Ty::NEVER, SYN);
        self.switch_tag(r, 0, ok, other, Ty::VOID);
    }

    /// The parameters' locals of a body with signature `sig`.
    fn params<const N: usize>(&mut self, sig: &FnSig) -> [(LocalId, Ty); N] {
        // ruled out: seed::items fixes walk/describe/build at 2/1/1 parameters;
        // derivation and supplied substitute types without changing the shape.
        std::array::from_fn(|i| {
            let (n, t) = sig.params[i];
            (self.b.local(t, n, local_flags::PARAM, SYN), t)
        })
    }

    fn finish(self, root: Ref) -> StageResult<(Body, Vec<Handle>)> {
        let wanted = self.wanted.rows;
        let stage = self.cx.stage;
        let mut body = self
            .b
            .finish(root, &[])
            .map_err(|e| VerifyError::bug(stage, "generated structure TIR verifier", &e))?;
        // The backend reads no dependency map (`hd_types::Types::erase_fn_deps`).
        let pool = self.cx.names.pool;
        hd_tir::ir::map_body_types(&mut body, &|t| pool.erase_fn_deps(t), &|l| {
            pool.erase_fn_deps_list(l)
        });
        Ok((body, wanted))
    }

    /// `facts()`: the type-level facts (`annot.fact.read`), which `body`
    /// builds, or none.
    fn facts_body(mut self, sig: &FnSig, body: Option<DefId>) -> StageResult<(Body, Vec<Handle>)> {
        let blk = self.b.open_block();
        let f = self.facts_value(body);
        let root = self.b.close_block(blk, Some(f), sig.ret, SYN);
        self.finish(root)
    }

    /// A body that returns one string constant (`name()`,
    /// `annot.structure.name`, `annot.tuple.name`).
    fn const_body(mut self, sig: &FnSig, text: &str) -> StageResult<(Body, Vec<Handle>)> {
        let blk = self.b.open_block();
        let v = self.str_(text);
        let root = self.b.close_block(blk, Some(v), sig.ret, SYN);
        self.finish(root)
    }

    /// The traversal of one variant: `variant`, then each member it does
    /// not omit (`annot.walk.enum-match`, `annot.walk.enum-members`,
    /// `annot.describe.order`); `walk` passes a rest member to `rest`
    /// (`annot.walk.rest`). `value` is the walked value, or `None` for
    /// `describe`.
    fn visit(&mut self, trait_: DefId, w: (LocalId, Ty), v: &Var, value: Option<Ref>, ret: Ty) {
        let data = trait_ == self.names.known.walker && v.shape == Shape::Data;
        let h = self.variant_handle(v);
        let method = if data { "data_variant" } else { "variant" };
        let r = self.protocol_call(trait_, method, w, &[], &[h]);
        self.try_void(r, ret);
        for m in v.members.iter().filter(|m| !m.omitted) {
            let f = m.ty;
            let h = self.field_handle(v, m, f);
            let mut args = vec![h];
            let (method, targ) = match value {
                Some(s) => {
                    args.push(self.member_reference(s, v, m, f));
                    if data {
                        ("data_member", f)
                    } else if m.rest {
                        ("rest", self.list_item(f))
                    } else {
                        ("member", f)
                    }
                }
                None => ("member", f),
            };
            let r = self.protocol_call(trait_, method, w, &[targ], &args);
            self.try_void(r, ret);
        }
    }

    /// The item type `T` of a rest member's `List[T]`.
    fn list_item(&self, t: Ty) -> Ty {
        let pool = self.names.pool;
        // ruled out: tuple rests (types.tuple.rest.list) and the directories
        // the generated bodies build are List[T].
        let (def, args) = pool.adt_parts(t);
        assert_eq!(
            def, self.names.known.list,
            "a generated list must be a List"
        );
        pool.list_items(args)[0]
    }

    /// `.Ok(())` of `ret`.
    fn ok_void(&mut self, ret: Ty) -> Ref {
        let rec = self.b.refs_record(&[Ref(NONE)]);
        self.b.emit(Tag::NewVariant, 0, rec, ret, SYN)
    }

    /// `walk(&self, w)`: matches the borrowed value, then lends its members.
    fn walk_body(mut self, sig: &FnSig, vars: &[Var]) -> StageResult<(Body, Vec<Handle>)> {
        let [(s, st), w] = self.params(sig);
        let walker = self.names.known.walker;
        let blk = self.b.open_block();
        let x = self.b.get(s, ReadMode::Copy, st, SYN);
        match vars {
            [v] if v.of_data() => self.visit(walker, w, v, Some(x), sig.ret),
            [] => {
                self.b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, SYN);
            }
            _ => self.dispatch(vars, x, &mut |g, v| g.visit(walker, w, v, Some(x), sig.ret)),
        }
        let ok = self.ok_void(sig.ret);
        let root = self.b.close_block(blk, Some(ok), sig.ret, SYN);
        self.finish(root)
    }

    /// `describe(d)`: every variant in order (`annot.describe.order`).
    fn describe_body(mut self, sig: &FnSig, vars: &[Var]) -> StageResult<(Body, Vec<Handle>)> {
        let [d] = self.params(sig);
        let describer = self.names.known.describer;
        let blk = self.b.open_block();
        for v in vars {
            self.visit(describer, d, v, None, sig.ret);
        }
        let ok = self.ok_void(sig.ret);
        let root = self.b.close_block(blk, Some(ok), sig.ret, SYN);
        self.finish(root)
    }

    /// `r?` for a `Result[T, E]`: its `T`, or a return of the `.Err`.
    fn try_value(&mut self, r: Ref, ret: Ty) -> Ref {
        let (ok_t, err) = self.result_args(r);
        let ob = self.b.open_block();
        let v = self.b.payload(r, (0, 0), ReadMode::Move, ok_t, SYN);
        let ok = self.b.close_block(ob, Some(v), ok_t, SYN);
        let eb = self.b.open_block();
        let e = self.b.payload(r, (1, 0), ReadMode::Move, err, SYN);
        let rec = self.b.refs_record(&[e]);
        let v = self.b.emit(Tag::NewVariant, 1, rec, ret, SYN);
        self.b.emit(Tag::Return, v.0, NONE, Ty::NEVER, SYN);
        let other = self.b.close_block(eb, None, Ty::NEVER, SYN);
        self.switch_tag(r, 0, ok, other, ok_t)
    }

    /// `SwitchInt v [#value then else]` of type `t`.
    fn switch_int(&mut self, v: Ref, value: u32, then: Ref, other: Ref, t: Ty) -> Ref {
        let rec = self.b.refs_record(&[Ref(value), then, other]);
        self.b.emit(Tag::SwitchInt, v.0, rec, t, SYN)
    }

    /// The declared default of member `m` of `v`, as a value of type `t`
    /// (`annot.handle.default`, `annot.omit.default`).
    fn default_of(&mut self, v: &Var, m: &Mem, t: Ty) -> Ref {
        let body = self.names.member(v.def, PathKind::Hidden, &m.declared);
        // ruled out: checker defaults belong to ADTs; tuple/union_target set none.
        let (_, args) = self.names.pool.adt_parts(self.target);
        let a = self.b.refs_record(&[Ref(body.raw()), Ref(args.0)]);
        let bw = self.b.call_args_record(&[], hd_tir::ir::Providers::None);
        self.b.emit(Tag::DefaultCall, a, bw, t, SYN)
    }

    /// `T::default()` for a skipped positional member whose type is `T`.
    fn type_default(&mut self, t: Ty, choice: (ChoiceKind, u32)) -> Ref {
        let trait_ = self.names.known.default;
        let method = self.names.member(trait_, PathKind::Member, "default");
        self.b.call(
            &Callee::TraitMethod {
                trait_,
                method,
                self_ty: t,
                targs: TyList::EMPTY,
                choice,
            },
            &[],
            Providers::None,
            t,
            SYN,
        )
    }

    /// Builds variant `v` from the source `src` (`annot.build.next-option` to
    /// `annot.build.construct`, `annot.tuple.build`): `next` until
    /// `.None`, `member` per key with the value read so far, `missing` per
    /// member never named, then the value from one local per member.
    fn build_variant(&mut self, v: &Var, src: (LocalId, Ty), ret: Ty) -> Ref {
        enum Keys {
            Cursor(u32),
            Directory(Ref),
        }
        let names = self.names;
        let pool = names.pool;
        let source = names.known.source;
        if self.sequential
            && let Some(field) = self.cursor
        {
            // No hook can reset the cursor. Each member is visited exactly
            // once with no previous value. Preserve cursor writes even on
            // errors, before handing control to the source.
            let place = self.b.place(&Place {
                root: PlaceRoot::Local(src.0),
                proj: vec![Proj::Deref, Proj::Field(field)],
            });
            let mut values = Vec::with_capacity(v.members.len());
            for m in &v.members {
                let next = self.usize_(m.position + 1);
                self.b.emit(Tag::Store, place, next.0, Ty::VOID, SYN);
                let x = self.read_member(v, m, None, src, ret);
                values.push(x);
            }
            return self.construct(v, &values);
        }
        let walked: Vec<&Mem> = v.members.iter().filter(|m| !m.omitted).collect();
        let members = match self.cursor {
            Some(field) => Keys::Cursor(field),
            None => Keys::Directory(self.members(v)),
        };
        let slots: Vec<LocalId> = walked
            .iter()
            .map(|m| {
                let t = pool.applied(names.known.option, m.ty);
                let l = self.b.local(
                    t,
                    names.syms.intern(&m.name),
                    local_flags::READ | local_flags::ASSIGNED,
                    SYN,
                );
                let none = self.unit_variant(0, t);
                self.b.set(l, none, SYN);
                l
            })
            .collect();
        let lp = self.b.open_loop();
        let lb = self.b.open_block();
        let pos = match members {
            Keys::Directory(members) => {
                let r = self.protocol_call(source, "next", src, &[], &[members]);
                let key_option = self.try_value(r, ret);
                let key_def = self.std("KeyRecord");
                let key_ty = self.record_ref(key_def, &[self.target]);
                let nb = self.b.open_block();
                self.b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, SYN);
                let none = self.b.close_block(nb, None, Ty::NEVER, SYN);
                let sb = self.b.open_block();
                let key = self
                    .b
                    .payload(key_option, (1, 0), ReadMode::Move, key_ty, SYN);
                let some = self.b.close_block(sb, Some(key), key_ty, SYN);
                let key = self.switch_tag(key_option, 0, none, some, key_ty);
                let member = self.std("Member");
                let path = [(key_def, "info"), (member, "position")];
                self.record_path(key, &path, Ty::prim(Prim::Usize))
            }
            Keys::Cursor(field) => {
                use hd_tir::ir::PrimOp;
                // Read the actual cursor on every iteration. A hook can change
                // it, and only the induction proof may assume a fixed trip count.
                let at = self.b.place(&Place {
                    root: PlaceRoot::Local(src.0),
                    proj: vec![Proj::Deref, Proj::Field(field)],
                });
                let t = Ty::prim(Prim::Usize);
                let index = self.b.emit(Tag::Read, at, ReadMode::Copy as u32, t, SYN);
                let count = self.usize_(hd_tir::ir::u32_of(walked.len()));
                let end = self
                    .b
                    .prim(PrimOp::Ge as u32, &[index, count], Ty::BOOL, SYN);
                let exit = self.b.open_block();
                self.b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, SYN);
                let done = self.b.close_block(exit, None, Ty::NEVER, SYN);
                let arms = self.b.refs_record(&[done, Ref(NONE)]);
                self.b.emit(Tag::If, end.0, arms, Ty::VOID, SYN);
                let one = self.usize_(1);
                let next = self.b.prim(PrimOp::Add as u32, &[index, one], t, SYN);
                self.b.emit(Tag::Store, at, next.0, Ty::VOID, SYN);
                index
            }
        };
        self.read_key(v, &walked, &slots, pos, src, ret);
        let body = self.b.close_block(lb, None, Ty::VOID, SYN);
        self.b.close_loop(lp, body, Ty::VOID, SYN);
        let mut values = Vec::new();
        let mut k = 0;
        for m in &v.members {
            if m.omitted {
                values.push(match m.type_default {
                    Some(choice) => self.type_default(m.ty, choice),
                    None => self.default_of(v, m, m.ty),
                });
                continue;
            }
            let slot = slots[k];
            k += 1;
            let ot = pool.applied(names.known.option, m.ty);
            let cur = self.b.get(slot, ReadMode::Move, ot, SYN);
            let sb = self.b.open_block();
            let got = self.b.payload(cur, (1, 0), ReadMode::Move, m.ty, SYN);
            let some = self.b.close_block(sb, Some(got), m.ty, SYN);
            let nb = self.b.open_block();
            let h = self.field_handle(v, m, m.ty);
            let r = self.protocol_call(source, "missing", src, &[m.ty], &[h]);
            let x = self.try_value(r, ret);
            let none = self.b.close_block(nb, Some(x), m.ty, SYN);
            values.push(self.switch_tag(cur, 1, some, none, m.ty));
        }
        self.construct(v, &values)
    }

    fn construct(&mut self, v: &Var, values: &[Ref]) -> Ref {
        let s = self.target;
        let rec = self.b.refs_record(values);
        match v.shape {
            Shape::Data => {
                let t = s;
                self.b.emit(Tag::NewStruct, NONE, rec, t, SYN)
            }
            Shape::Tuple => self.b.emit(Tag::NewTuple, NONE, rec, s, SYN),
            Shape::Enum => self.b.emit(Tag::NewVariant, v.index, rec, s, SYN),
        }
    }

    fn read_member(
        &mut self,
        v: &Var,
        m: &Mem,
        previous: Option<LocalId>,
        src: (LocalId, Ty),
        ret: Ty,
    ) -> Ref {
        let h = self.field_handle(v, m, m.ty);
        let ot = self.names.pool.applied(self.names.known.option, m.ty);
        let prev = match previous {
            Some(slot) => self.b.get(slot, ReadMode::Move, ot, SYN),
            None => self.unit_variant(0, ot),
        };
        let method = if v.shape == Shape::Data {
            "data_member"
        } else {
            "member"
        };
        let r = self.protocol_call(self.names.known.source, method, src, &[m.ty], &[h, prev]);
        self.try_value(r, ret)
    }

    /// One key of `build`'s loop: the member at position `pos` gets
    /// `s.member(h, previous)`; a key of no member of the variant panics
    /// (`annot.build.foreign-key`).
    fn read_key(
        &mut self,
        v: &Var,
        walked: &[&Mem],
        slots: &[LocalId],
        pos: Ref,
        src: (LocalId, Ty),
        ret: Ty,
    ) {
        let Some((m, later)) = walked.split_first() else {
            self.panic(
                "structure-variant-mismatch",
                &format!("the key names no member of the variant `{}`", v.name),
            );
            return;
        };
        let pool = self.names.pool;
        let tb = self.b.open_block();
        let ot = pool.applied(self.names.known.option, m.ty);
        let x = self.read_member(v, m, Some(slots[0]), src, ret);
        let rec = self.b.refs_record(&[x]);
        let some = self.b.emit(Tag::NewVariant, 1, rec, ot, SYN);
        self.b.set(slots[0], some, SYN);
        let then = self.b.close_block(tb, None, Ty::VOID, SYN);
        let eb = self.b.open_block();
        self.read_key(v, later, &slots[1..], pos, src, ret);
        let other = self.b.close_block(eb, None, Ty::VOID, SYN);
        self.switch_int(pos, m.position, then, other, Ty::VOID);
    }

    /// `build(s)` (`annot.build.enum-variant`): the source chooses among every
    /// variant, then the chosen one is built.
    fn build_body(mut self, sig: &FnSig, vars: &[Var]) -> StageResult<(Body, Vec<Handle>)> {
        let [src] = self.params(sig);
        let names = self.names;
        let ret = sig.ret;
        let blk = self.b.open_block();
        let value = match vars {
            [v] if v.shape == Shape::Data => {
                let choice = self.variant_handle(v);
                let r = self.protocol_call(names.known.source, "data_variant", src, &[], &[choice]);
                let _ = self.try_value(r, ret);
                self.build_variant(v, src, ret)
            }
            // A tuple has one structural choice but no discriminant.
            // A proven holds loop always picks the only choice.
            [v] if self.subject.is_some() => self.build_variant(v, src, ret),
            _ if let Some(field) = self.subject => {
                let place = self.b.place(&Place {
                    root: PlaceRoot::Local(src.0),
                    proj: vec![Proj::Deref, Proj::Field(field)],
                });
                let subject = self.b.emit(
                    Tag::Read,
                    place,
                    ReadMode::Copy as u32,
                    self.shared(self.target),
                    SYN,
                );
                let mut arms = Vec::with_capacity(vars.len() + 1);
                let decision = self.b.open_block();
                let value = self.borrowed_value(subject);
                self.decide_variants(vars, value);
                arms.push(self.b.close_block(decision, None, Ty::NEVER, SYN));
                for v in vars {
                    let block = self.b.open_block();
                    let value = self.build_variant(v, src, ret);
                    arms.push(self.b.close_block(block, Some(value), self.target, SYN));
                }
                let rec = self.b.refs_record(&arms);
                self.b.emit(Tag::Match, subject.0, rec, self.target, SYN)
            }
            _ => {
                let directory = self.choices();
                let list = self.adt(names.known.list, &[self.variant_ty()]);
                let place = self.b.place(&Place {
                    root: PlaceRoot::Value(directory),
                    proj: vec![Proj::Deref],
                });
                let choices = self
                    .b
                    .emit(Tag::Ref, place, ref_word::LOCAL, self.shared(list), SYN);
                let r = self.protocol_call(names.known.source, "variant", src, &[], &[choices]);
                let chosen = self.try_value(r, ret);
                let path = [
                    (self.std("VariantRecord"), "info"),
                    (self.std("VariantInfo"), "index"),
                ];
                let index = self.record_path(chosen, &path, Ty::prim(Prim::Usize));
                self.build_choice(vars, index, src, ret)
            }
        };
        let rec = self.b.refs_record(&[value]);
        let ok = self.b.emit(Tag::NewVariant, 0, rec, ret, SYN);
        let root = self.b.close_block(blk, Some(ok), ret, SYN);
        self.finish(root)
    }

    /// The chosen variant, by its index, built.
    fn build_choice(&mut self, vars: &[Var], index: Ref, src: (LocalId, Ty), ret: Ty) -> Ref {
        let s = self.target;
        let Some((v, later)) = vars.split_first() else {
            return self.panic(
                "structure-variant-mismatch",
                "the source chose no variant of the type",
            );
        };
        let tb = self.b.open_block();
        let x = self.build_variant(v, src, ret);
        let then = self.b.close_block(tb, Some(x), s, SYN);
        let eb = self.b.open_block();
        let y = self.build_choice(later, index, src, ret);
        let tail = (self.b.ty_of(y) != Ty::NEVER).then_some(y);
        let other = self
            .b
            .close_block(eb, tail, if tail.is_some() { s } else { Ty::NEVER }, SYN);
        self.switch_int(index, v.index, then, other, s)
    }

    /// Walks a borrowed enum through an ordinary match: one decision read,
    /// then the selected variant's callbacks in its arm.
    fn dispatch(&mut self, vars: &[Var], subject: Ref, each: &mut dyn FnMut(&mut Self, &Var)) {
        let mut arms = Vec::with_capacity(vars.len());
        for variant in vars {
            let arm = self.b.open_block();
            each(self, variant);
            arms.push(self.b.close_block(arm, None, Ty::VOID, SYN));
        }
        let db = self.b.open_block();
        let value = self.borrowed_value(subject);
        self.decide_variants(vars, value);
        let decision = self.b.close_block(db, None, Ty::NEVER, SYN);
        let mut blocks = vec![decision];
        blocks.extend(arms);
        let blocks = self.b.refs_record(&blocks);
        self.b.emit(Tag::Match, subject.0, blocks, Ty::VOID, SYN);
    }

    fn decide_variants(&mut self, vars: &[Var], value: Ref) {
        // Cost: open and close one pair of blocks per variant. Store
        // pending false branches off the native stack even for wide enums.
        let mut pending = Vec::with_capacity(vars.len());
        for (arm, variant) in vars.iter().enumerate() {
            let yes = self.b.open_block();
            self.b
                .emit(Tag::ToArm, hd_tir::ir::u32_of(arm), NONE, Ty::NEVER, SYN);
            let yes = self.b.close_block(yes, None, Ty::NEVER, SYN);
            pending.push((variant.index, yes, self.b.open_block()));
        }
        self.b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, SYN);
        for (tag, yes, no) in pending.into_iter().rev() {
            let no = self.b.close_block(no, None, Ty::NEVER, SYN);
            self.switch_tag(value, tag, yes, no, Ty::VOID);
        }
    }
}

/// The body that returns the constant `bits` of type `ty`: `build_id()`'s,
/// the build ID which std's framing reads (`module.remote.handle-call.build`),
/// `interface_of[T]()`'s, `T`'s interface number (`module.remote.interface`),
/// `type_number[T]()`'s, and `is_copy[T]()`'s, whether `T` is `Copy`
/// (`module.rt.ptr.is-copy`).
pub fn constant_body(cx: &Cx<'_, '_>, item: DefId, ty: Ty, bits: u64) -> StageResult<Body> {
    let mut g = Gen::new(cx, ty, item, Handles::Supplied);
    let blk = g.b.open_block();
    let id = g.b.const_value(ty, bits);
    let root = g.b.close_block(blk, Some(id), ty, SYN);
    g.finish(root).map(|(body, _)| body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Count the membership operations themselves, so a linear Vec scan
    /// would fail the same test even if its outer worklist stayed iterative.
    #[test]
    fn generated_handle_dependencies_have_linear_width_and_depth_work() {
        #[derive(Clone, Copy)]
        struct Key<'a> {
            column: usize,
            depth: usize,
            work: &'a std::cell::Cell<usize>,
        }
        impl PartialEq for Key<'_> {
            fn eq(&self, other: &Self) -> bool {
                self.work.set(self.work.get() + 1);
                (self.column, self.depth) == (other.column, other.depth)
            }
        }
        impl Eq for Key<'_> {}
        impl std::hash::Hash for Key<'_> {
            fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
                self.work.set(self.work.get() + 1);
                std::hash::Hash::hash(&self.column, hasher);
                std::hash::Hash::hash(&self.depth, hasher);
            }
        }
        let run = |width, depth| {
            let work = std::cell::Cell::new(0);
            let mut queue = UniqueWorklist::default();
            for column in 0..width {
                queue.insert(Key {
                    column,
                    depth: 0,
                    work: &work,
                });
            }
            let mut next = 0;
            while let Some(key) = queue.rows.get(next).copied() {
                next += 1;
                queue.insert(key);
                if key.depth + 1 < depth {
                    let child = Key {
                        depth: key.depth + 1,
                        ..key
                    };
                    queue.insert(child);
                    queue.insert(child);
                }
            }
            assert_eq!(queue.rows.len(), width * depth);
            assert!(
                work.get() <= 32 * width * depth,
                "width={width} depth={depth} work={}",
                work.get()
            );
            work.get()
        };
        let small = run(100, 20);
        let large = run(1000, 20);
        assert!(large <= 12 * small, "100: {small}, 1000: {large}");
        run(20, 1000);
    }

    /// `annot.tuple.members`, `.rest`, `.variant`, `.name`.
    #[test]
    fn a_tuple_target_lists_its_elements_then_its_rest_member() {
        let pool = InternPool::new();
        let list = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(7)),
            pool.list(&[Ty::I32]),
        ));
        let t = pool.product(pool.list(&[Ty::I32, Ty::BOOL]), Some(list));
        let target = tuple_target(&pool, t).expect("a tuple");
        assert_eq!(target.name, "");
        let [v] = &target.vars[..] else {
            panic!("one variant");
        };
        assert_eq!((v.name.as_str(), v.index, v.shape), ("", 0, Shape::Tuple));
        assert!(v.of_data());
        let shown: Vec<_> = v
            .members
            .iter()
            .map(|m| {
                (
                    m.name.as_str(),
                    m.position,
                    m.ty,
                    m.rest,
                    m.positional,
                    m.embedded,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("_0", 0, Ty::I32, false, true, false),
                ("_1", 1, Ty::BOOL, false, true, false),
                ("_2", 2, list, true, true, false),
            ]
        );
        assert!(v.members.iter().all(|m| !m.has_default && m.self_ref == 0));
        assert!(tuple_target(&pool, Ty::I32).is_none());
    }

    #[test]
    fn a_union_target_is_an_enum_with_one_positional_payload_per_case() {
        let pool = InternPool::new();
        let t = pool.intern_ty(&TyData::sum(pool.list(&[Ty::I32, Ty::STRING])));
        let target = union_target(&pool, t).expect("a union");
        assert_eq!(target.name, "Union");
        let shown: Vec<_> = target
            .vars
            .iter()
            .map(|v| (v.name.as_str(), v.index, v.shape, v.members[0].ty))
            .collect();
        assert_eq!(
            shown,
            [
                ("_0", 0, Shape::Enum, Ty::I32),
                ("_1", 1, Shape::Enum, Ty::STRING)
            ]
        );
        assert!(target.vars.iter().all(|v| v.members[0].positional));
        assert!(union_target(&pool, Ty::I32).is_none());
    }
}
