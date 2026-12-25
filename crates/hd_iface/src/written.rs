//! One lowerer for a written named type (`T`, `m.T`, `T[A, $ R]`), shared
//! by header lowering (`lower.rs`) and body annotations (`hd_check`), in the
//! signature's order: the name ([`head`]), then its arguments ([`args`]),
//! then the constructor they fill ([`apply`], [`trait_args`]). Only the
//! scope differs between the two, so each supplies a [`Scope`]: the
//! header its `Gen`, the body its generic stacks and inference holes.
//! Each step is O(its written names and arguments) plus the scope's
//! lookups.

use std::sync::Arc;

use hd_base::{DefId, PathId, Span, Symbol, TokenIdx};
use hd_diag::{Code, DiagBuf, FixSafety};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_types::{AdtId, Inputs, ParamRef, Prim, RowId, Ty, TyData, Types};

use crate::const_eval::{ConstArg, ConstName};
use crate::iface::{Generic, HeadKind, ImportHint, Names, fill_type_args};
use crate::lower::{NameRole, TopBindings, bare_in_row_slot, inputs_tuple};
use crate::view::Src;

/// The identifier segments of a path, each with its token.
pub type Segs = Vec<(String, TokenIdx)>;

/// A generic parameter in scope, by kind.
pub enum Param {
    Type(Ty),
    Row,
    Const(ParamRef, Option<Prim>),
    /// Not visible here (`types.generic.default.later`), or poison:
    /// already reported.
    Hidden,
}

/// What a resolved path reaches.
#[derive(Clone, Copy)]
pub enum Found {
    Item(DefId, HeadKind),
    /// Nothing, not yet reported.
    None,
    /// Nothing, already reported or broken.
    Reported,
}

/// What a written name stands for, before its arguments.
pub enum Head {
    /// A type parameter, a primitive, `void` or `never`.
    Ty(Ty),
    /// `Self`.
    SelfTy(Ty),
    Item(DefId, HeadKind),
    /// Reported, or bound by a failed `use`.
    Poison,
}

/// The written arguments of a named type, position by position.
pub struct Args<'t> {
    pub tys: Vec<Ty>,
    /// The node each of `tys` was written at.
    pub nodes: Vec<NodeRef<'t>>,
    /// Associated-type bindings (`dyn Supplier[Item = i32]`).
    pub bindings: Vec<(Symbol, Ty)>,
    pub row: Option<RowId>,
}

/// The kind of a declaration's parameter at a position among those
/// written for it (no lifetime, none taken from around it).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Type,
    Row,
    Const(Option<Prim>),
}

impl Slot {
    /// The slot of `g`.
    #[must_use]
    pub fn of(g: &Generic) -> Slot {
        match g.const_type {
            Some(p) => Slot::Const(Some(p)),
            None if g.row => Slot::Row,
            None => Slot::Type,
        }
    }
}

/// The scope a written type is lowered in.
pub trait Scope<'a> {
    /// A stop that ends lowering (the body's fuel); never for a header.
    type Stop;
    fn names(&self) -> Names<'a>;
    fn src(&self) -> Src<'a>;
    /// The pool the lowered types are interned in.
    fn pool(&self) -> Types<'a>;
    fn diags(&mut self) -> &mut DiagBuf;
    /// The generic parameter `sym` names at `n`.
    fn param(&mut self, sym: Symbol, n: NodeRef<'_>) -> Option<Param>;
    /// `Self` here.
    fn self_ty(&mut self) -> Option<Ty>;
    /// Whether `sym` is bound by a failed `use`.
    fn poisoned(&mut self, sym: Symbol) -> bool;
    /// The declaration a path reaches; a path through a module that
    /// reaches nothing is reported here.
    fn resolve(&mut self, segs: &Segs, n: NodeRef<'_>) -> Found;
    /// Whether `sym` is a parameter of a declaration around this one that
    /// is not in scope (`names.local-type.refs.impl`).
    fn is_outer(&self, sym: Symbol, at: u32) -> bool;
    fn import_hint(&self, name: &str) -> ImportHint;
    /// The closest type name in scope to an unknown `name`.
    fn type_typo(&self, name: &str) -> Option<String>;
    /// `f` of the declared parameters of `def`, when known.
    fn generics<R>(&self, def: DefId, f: impl FnOnce(&[Generic]) -> R) -> Option<R>;
    /// The slot of `def` at `position`; `None` past its last.
    fn slot(&self, def: DefId, position: usize) -> Option<Slot> {
        self.generics(def, |g| {
            g.iter()
                .filter(|g| !g.lifetime && !g.outer)
                .nth(position)
                .map(Slot::of)
        })
        .flatten()
    }
    fn ty(&mut self, n: NodeRef<'_>) -> Result<Ty, Self::Stop>;
    fn row(&mut self, n: NodeRef<'_>) -> Result<RowId, Self::Stop>;
    /// Whether the type parameter `t` is bounded by `Tuple`, or not yet
    /// known not to be.
    fn tuple_bounded(&self, t: Ty) -> bool;
    /// The parameter `name` around a local declaration, as in scope here.
    fn outer_arg(&self, name: Symbol) -> Option<Ty>;
    /// The alias `def` applied to its filled `args`.
    fn alias(&mut self, def: DefId, args: &[Ty], span: Span) -> Ty;
    /// Whether a parameter a written type omits, with no default, is
    /// inferred (a body's explicit type arguments) rather than missing.
    fn infers_omitted(&self) -> bool {
        false
    }
    /// Completes the filled `args` of `def`, written at `n`, past those
    /// written and defaulted: a body's lifetimes and inference holes.
    fn complete(&mut self, _def: DefId, _args: &mut Vec<Ty>, _n: NodeRef<'_>) {}
    /// Whether `sym` is a runtime local here, which shadows the module's
    /// constants in a const expression.
    fn runtime_local(&self, _sym: Symbol) -> bool {
        false
    }
    /// The module's top-level constants, for const arguments.
    fn tops(&mut self) -> Arc<TopBindings>;
    /// What a single name in a const expression reaches, past the
    /// parameters and the top-level constants: `Runtime` for a runtime
    /// value, `Type` for any other declaration, `Poison`, or `Unknown`.
    fn const_item(&mut self, sym: Symbol, in_binding: bool) -> ConstName<'a>;
}

/// The identifier segments of a path node, in order.
#[must_use]
pub fn segments(src: &Src<'_>, n: NodeRef<'_>) -> Segs {
    n.direct_tokens()
        .filter(|t| {
            matches!(
                src.tkind(*t),
                Some(TokenKind::Ident | TokenKind::RawIdent | TokenKind::KwSelfType)
            )
        })
        .map(|t| (src.text(t).to_owned(), t))
        .collect()
}

/// `never`, `void` or the primitive a written name is (`types.prim.set`).
fn builtin_ty(name: &str) -> Option<Ty> {
    match name {
        "never" => Some(Ty::NEVER),
        "void" => Some(Ty::VOID),
        _ => Prim::ALL
            .iter()
            .find(|p| p.name() == name)
            .map(|p| Ty::prim(*p)),
    }
}

const ONLY_THROUGH: &str =
    "a local impl names an enclosing parameter only through its local target or trait";

/// The name a written type reaches, in a type position (`role` a type or
/// referent) or where a trait goes. A parameter or builtin that takes no
/// arguments reports only that, before any argument is lowered
/// (`types.generic.too-long`).
pub fn head<'a, S: Scope<'a>>(s: &mut S, n: NodeRef<'_>, segs: &Segs, role: NameRole) -> Head {
    let src = s.src();
    let span = src.span(n);
    let Some((first, ft)) = segs.first() else {
        return Head::Poison;
    };
    let sym = src.symbol(*ft, s.names().syms);
    if role == NameRole::Trait {
        if segs.len() == 1
            && let Some(Param::Const(..)) = s.param(sym, n)
        {
            let msg = format!("`{first}` is a const parameter, not a trait");
            s.diags().error(Code::GenericKindMismatch, span, &msg);
            return Head::Poison;
        }
        if s.poisoned(sym) {
            return Head::Poison;
        }
        let found = s.resolve(segs, n);
        return match trait_found(s, segs, span, found, true) {
            Some((def, kind)) => Head::Item(def, kind),
            None => Head::Poison,
        };
    }
    if segs.len() == 1 {
        let found = if src.tkind(*ft) == Some(TokenKind::KwSelfType) {
            let Some(t) = s.self_ty() else {
                // `Self` outside a trait or impl body names nothing
                // (`names.self-type.outside`).
                let msg = "no type named `Self` here: `Self` names the implementing type inside a trait or impl";
                s.diags().error(Code::UnknownType, span, msg);
                return Head::Poison;
            };
            Some(Head::SelfTy(t))
        } else {
            match s.param(sym, n) {
                Some(Param::Type(t)) => Some(Head::Ty(t)),
                Some(Param::Row) => {
                    let msg = format!(
                        "`{first}` is a row parameter, not a type: write it in a row after `$`, as in `$ {first}`"
                    );
                    s.diags().error(Code::GenericKindMismatch, span, &msg);
                    return Head::Poison;
                }
                Some(Param::Const(..)) => {
                    // `types.generic.const.type-position`: only a const slot.
                    let msg = format!(
                        "`{first}` is a const parameter, not a type: write it in a const generic argument"
                    );
                    s.diags().error(Code::GenericKindMismatch, span, &msg);
                    return Head::Poison;
                }
                Some(Param::Hidden) => return Head::Poison,
                None => builtin_ty(first).map(Head::Ty),
            }
        };
        // It declares no parameters: any argument list is too long
        // (`types.generic.too-long`).
        if let Some(head) = found {
            if Src::child(n, SyntaxKind::TypeArgumentList).is_none() {
                return head;
            }
            let msg = format!("`{first}` takes no type arguments");
            s.diags().error(Code::ArgumentCount, span, &msg);
            return Head::Poison;
        }
    }
    if s.poisoned(sym) {
        return Head::Poison;
    }
    match s.resolve(segs, n) {
        Found::Item(def, kind) => return Head::Item(def, kind),
        Found::Reported => return Head::Poison,
        Found::None => {}
    }
    if segs.len() != 1 {
        return Head::Poison;
    }
    // A local declaration takes the parameters around it, and a local
    // impl those its local target or trait takes (`names.local-type.refs`):
    // a name around it that is not in scope is one the impl does not take
    // (`names.local-type.refs.impl`).
    if s.is_outer(sym, span.lo) {
        outer_not_taken(s.diags(), first, span);
        return Head::Poison;
    }
    let hint = s.import_hint(first);
    let best = if hint.text.is_empty() {
        s.type_typo(first)
    } else {
        None
    };
    let did = hd_diag::suggest::did_you_mean(best.as_deref());
    let numeric = if hint.text.is_empty() {
        crate::iface::numeric_type_hint(first)
    } else {
        ""
    };
    let msg = format!("no type named `{first}`{}{did}{numeric}", hint.text);
    s.diags().error(Code::UnknownType, span, &msg);
    hint.add_fix(&src, s.diags());
    s.diags().add_typo_fix(src.token_span(*ft), best.as_deref());
    Head::Poison
}

/// `names.local-type.refs.impl`: `name`, a parameter around a local impl,
/// is one the impl does not take.
pub fn outer_not_taken(diags: &mut DiagBuf, name: &str, span: Span) {
    let msg =
        format!("`{name}` is an enclosing parameter this local impl does not take; {ONLY_THROUGH}");
    diags.error(Code::LocalImplOuterParameter, span, &msg);
}

/// The trait a name `found` reaches where a trait goes: reported when it
/// reaches nothing or no trait. `aliases` lets an alias through, for a
/// row alias where a row key goes.
pub fn trait_found<'a, S: Scope<'a>>(
    s: &mut S,
    segs: &Segs,
    span: Span,
    found: Found,
    aliases: bool,
) -> Option<(DefId, HeadKind)> {
    let name = segs.last().map_or("", |s| s.0.as_str());
    let (def, kind) = match found {
        Found::Item(def, kind) => (def, kind),
        Found::Reported => return None,
        Found::None => {
            let src = s.src();
            if segs.len() == 1 {
                let sym = src.symbol(segs[0].1, s.names().syms);
                if s.is_outer(sym, span.lo) {
                    outer_not_taken(s.diags(), name, span);
                    return None;
                }
                let hint = s.import_hint(name);
                let msg = format!("no trait named `{name}`{}", hint.text);
                s.diags().error(Code::UnknownTrait, span, &msg);
                hint.add_fix(&src, s.diags());
            }
            return None;
        }
    };
    if kind != HeadKind::Trait && !(aliases && kind == HeadKind::Alias) {
        let msg = format!("no trait named `{name}`: not a trait");
        s.diags().error(Code::UnknownTrait, span, &msg);
        return None;
    }
    Some((def, kind))
}

fn slot<'a, S: Scope<'a>>(s: &S, def: DefId, position: usize) -> Slot {
    s.slot(def, position).unwrap_or(Slot::Type)
}

/// The written arguments of `n`, a use of `def`: each in the kind of its
/// slot, a row after `$` in a row slot (`req.row.slot.bare`), a const
/// argument in a const slot (`types.generic.const.argument`), else a
/// kind error and poison (`types.generic.const.argument.kind`). The bound
/// sugar `Fn(A, B) -> O $ R` is `[(A, B), O, $ R]`.
pub fn args<'t, 'a, S: Scope<'a>>(
    s: &mut S,
    n: NodeRef<'t>,
    def: DefId,
) -> Result<Args<'t>, S::Stop> {
    let names = s.names();
    let src = s.src();
    let pool = s.pool();
    let mut out = Args {
        tys: Vec::new(),
        nodes: Vec::new(),
        bindings: Vec::new(),
        row: None,
    };
    if (def == names.known.fn_trait || def == names.known.fn_mut_trait)
        && n.direct_token(&src.parse.tokens, TokenKind::Arrow)
            .is_some()
    {
        let mut tys = n
            .children()
            .filter(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow);
        for _ in 0..2 {
            if let Some(t) = tys.next() {
                out.tys.push(s.ty(t)?);
                out.nodes.push(t);
            } else {
                out.tys.push(Ty::VOID);
                out.nodes.push(n);
            }
        }
        let (r, node) = match Src::child(n, SyntaxKind::RequirementRow) {
            Some(r) => (s.row(r)?, r),
            None => (RowId::EMPTY, n),
        };
        out.row = Some(r);
        out.tys.push(pool.intern_ty(&TyData::Row(r)));
        out.nodes.push(node);
        return Ok(out);
    }
    let Some(al) = Src::child(n, SyntaxKind::TypeArgumentList) else {
        return Ok(out);
    };
    for a in al.children() {
        let position = out.tys.len();
        let t = match (a.kind(), slot(s, def, position)) {
            (SyntaxKind::AssociatedTypeBinding, _) => {
                if let (Some(t), Some(ty)) = (a.name(&src.parse.tokens), Src::type_child(a)) {
                    let name = src.symbol(t, names.syms);
                    let ty = s.ty(ty)?;
                    out.bindings.push((name, ty));
                }
                continue;
            }
            // A row argument keeps its position: an alias's row parameter
            // takes it (`req.row.alias.generic.use`).
            (SyntaxKind::RequirementRow, Slot::Const(_)) => {
                kind_mismatch(s, def, position, a, "a row");
                Ty::POISON
            }
            (SyntaxKind::RequirementRow, _) => {
                let r = s.row(a)?;
                out.row = Some(r);
                pool.intern_ty(&TyData::Row(r))
            }
            (SyntaxKind::ConstArgument, Slot::Const(want)) => const_arg(s, a, want),
            (SyntaxKind::ConstArgument, _) => {
                kind_mismatch(s, def, position, a, "a const expression");
                Ty::POISON
            }
            // A bare name in a row slot is that one kind error, before it
            // can be lowered, and misread, as a type.
            (k, Slot::Row) if k.is_type() => {
                bare_in_row_slot(s.diags(), &src, a, names.display_name(def), position);
                Ty::POISON
            }
            (k, Slot::Const(want)) if k.is_type() => const_arg(s, a, want),
            (k, Slot::Type) if k.is_type() => s.ty(a)?,
            // ruled out: a match on a syntax kind; a node of another kind is no type argument.
            _ => continue,
        };
        out.tys.push(t);
        out.nodes.push(a);
        if position == 1
            && let Some(msg) = names.known.lane_count_error(
                def,
                || Some(pool.get(t)),
                || src.node_text(n).to_owned(),
            )
        {
            s.diags().error(Code::SimdLaneCount, src.span(a), &msg);
        }
    }
    Ok(out)
}

/// `argument`, a `found`, fills the slot of `def` at `position`, which
/// takes another kind (`types.generic.const.argument.kind`).
fn kind_mismatch<'a, S: Scope<'a>>(
    s: &mut S,
    def: DefId,
    position: usize,
    argument: NodeRef<'_>,
    found: &str,
) {
    let expected = match slot(s, def, position) {
        Slot::Const(_) => "const",
        Slot::Row => "row",
        Slot::Type => "type",
    };
    let names = s.names();
    let msg = crate::generic_kind_mismatch(position, names.display_name(def), expected, found);
    let span = s.src().span(argument);
    s.diags().error(Code::GenericKindMismatch, span, &msg);
}

/// An argument in a const slot of declared type `want`
/// (`types.generic.const.argument`): a bare const parameter is its
/// [`TyData::Param`], and a closed const expression its evaluated
/// [`TyData::Const`] (`types.generic.const.evaluate`). A bare type or row
/// parameter is a kind error.
pub fn const_arg<'a, S: Scope<'a>>(s: &mut S, argument: NodeRef<'_>, want: Option<Prim>) -> Ty {
    let src = s.src();
    let names = s.names();
    let span = src.span(argument);
    if argument.kind() == SyntaxKind::NamedType
        && let [(name, t)] = segments(&src, argument).as_slice()
    {
        let kind = match s.param(src.symbol(*t, names.syms), argument) {
            Some(Param::Type(_)) => "type",
            Some(Param::Row) => "row",
            Some(Param::Hidden) => return Ty::POISON,
            _ => "",
        };
        if !kind.is_empty() {
            let msg = format!(
                "`{name}` is a {kind} parameter, not a const parameter or closed const expression"
            );
            s.diags().error(Code::GenericKindMismatch, span, &msg);
            return Ty::POISON;
        }
    }
    let tops = s.tops();
    let mut declared = None;
    // A named constant's initializer sees only the module's top level: no
    // parameter or local of the use (`in_binding`).
    let target = s.pool().target();
    let mut lookup = |name: &str, in_binding: bool| {
        let sym = names.syms.intern(name);
        if !in_binding && let Some(Param::Const(p, prim)) = s.param(sym, argument) {
            declared = prim;
            return ConstName::Param(p);
        }
        if !in_binding && s.runtime_local(sym) {
            return ConstName::Runtime;
        }
        if Prim::ALL.iter().any(|p| p.name() == name) {
            return ConstName::Type;
        }
        if let Some(b) = tops.get(&src, name) {
            return b;
        }
        let found = s.const_item(sym, in_binding);
        if matches!(found, ConstName::Unknown) && !in_binding && s.is_outer(sym, span.lo) {
            return ConstName::Untaken;
        }
        found
    };
    let result = crate::const_eval::const_argument(
        &src,
        argument,
        want,
        names.paths,
        target,
        &tops,
        &mut lookup,
    );
    let pool = s.pool();
    match result {
        Ok(ConstArg::Value(v)) => pool.intern_ty(&TyData::Const(v)),
        Ok(ConstArg::Param(p)) => {
            // A bare parameter keeps its own declared type.
            if let (Some(want), Some(have)) = (want, declared)
                && want != have
            {
                let msg = format!(
                    "this const argument has type `{}`, but `{}` is expected",
                    have.name(),
                    want.name()
                );
                s.diags().error(Code::TypeMismatch, span, &msg);
                return Ty::POISON;
            }
            pool.intern_ty(&TyData::Param(p))
        }
        Ok(ConstArg::Poison) => Ty::POISON,
        Err(e) => {
            s.diags().error(e.code, span, &e.message);
            Ty::POISON
        }
    }
}

/// `args` written for `def`, after the type, const and row parameters it
/// takes from around it (`names.local-type.refs`), each the one of the
/// same name in scope here; `None` when it takes none. One not in scope
/// is an enclosing parameter a local impl does not take
/// (`names.local-type.refs.impl`), reported at `span` when `report`.
pub fn with_outer_args<'a, S: Scope<'a>>(
    s: &mut S,
    def: DefId,
    args: &[Ty],
    span: Option<Span>,
) -> Option<Vec<Ty>> {
    let outer: Vec<Symbol> = s.generics(def, |g| {
        g.iter().take_while(|g| g.outer).map(|g| g.name).collect()
    })?;
    if outer.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(outer.len() + args.len());
    let mut reported = false;
    for name in outer {
        let t = s.outer_arg(name);
        if t.is_none()
            && !reported
            && let Some(span) = span
        {
            // A local type and an impl around it take parameters from the
            // same declarations, so only an impl taking fewer than are
            // around it reaches here.
            let names = s.names();
            let msg = format!(
                "`{}` takes the enclosing parameter `{}`, which this local impl does not take; {ONLY_THROUGH}",
                names.display_name(def),
                names.text(name)
            );
            s.diags().error(Code::LocalImplOuterParameter, span, &msg);
            reported = true;
        }
        out.push(t.unwrap_or(Ty::POISON));
    }
    out.extend_from_slice(args);
    Some(out)
}

/// A named type `def`, of `kind`, applied to its written `args` where a
/// type goes: `Fn[I, O, $ R]` of `std.ops` a function type
/// (`fn.type.ctor.inputs`); a type its arguments, after those it takes
/// from around it, with the omitted trailing ones defaulted
/// (`types.generic.default.written`), no more than it has
/// (`types.generic.too-long`) and none missing
/// (`types.generic.default.written-missing`); a trait the `dyn` fix
/// (`types.trait.value.dyn-required.reference-values`); a function no type.
pub fn apply<'a, S: Scope<'a>>(
    s: &mut S,
    (def, kind): (DefId, HeadKind),
    args: &Args<'_>,
    n: NodeRef<'_>,
    referent: bool,
) -> Ty {
    let span = s.src().span(n);
    let names = s.names();
    let pool = s.pool();
    if names.declared_in(def, names.known.ops_module) {
        let name = names.paths.segment(PathId::from_raw(def.raw()));
        if name == "Fn" || name == "SuspendFn" {
            let inputs = args.tys.first().copied().unwrap_or(Ty::POISON);
            if !inputs_tuple(pool, inputs, |t| s.tuple_bounded(t)) {
                let msg = format!(
                    "the inputs of `{name}` are a tuple type or a type parameter bounded by `Tuple`, as in `{name}[(A, B), O, $()]`"
                );
                s.diags().error(Code::GenericKindMismatch, span, &msg);
                return Ty::POISON;
            }
            // Interning gives a tuple its parameter-per-element form, a rest
            // element the `List` it is (`fn.type.vararg-rest`).
            return pool
                .fn_ty(
                    pool.list(&[inputs]),
                    args.tys.get(1).copied().unwrap_or(Ty::VOID),
                    args.row.unwrap_or(RowId::EMPTY),
                )
                .suspends(name == "SuspendFn")
                .inputs(Inputs::Tuple)
                .intern();
        }
    }
    let name = names.display_name(def);
    let args = match kind {
        HeadKind::Alias | HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype => {
            let written = args.tys.len();
            let with_outer = with_outer_args(s, def, &args.tys, Some(span));
            let args = with_outer.as_deref().unwrap_or(&args.tys);
            let taken = args.len() - written;
            let owner = if kind == HeadKind::Alias {
                names.known.alias_params
            } else {
                def
            };
            // A declaration whose parameters are unknown is broken: its
            // arguments stay as written.
            let filled = s.generics(def, |g| {
                let filled = fill_type_args(pool, owner, g, args);
                let missing = g
                    .iter()
                    .skip(filled.len())
                    .find(|g| g.default.is_none())
                    .map(|g| g.name);
                // A lifetime takes no type argument (`ref.lifetime.struct`).
                (filled, missing, g.iter().filter(|g| !g.lifetime).count())
            });
            let (mut filled, missing) = match filled {
                Some((filled, missing, arity)) => {
                    if args.len() > arity {
                        let msg = format!(
                            "`{name}` takes {} type arguments, not {written}",
                            arity - taken
                        );
                        s.diags().error(Code::ArgumentCount, span, &msg);
                        return Ty::POISON;
                    }
                    (filled, missing)
                }
                None => (args.to_vec(), None),
            };
            if let Some(param) = missing
                && !s.infers_omitted()
            {
                let msg = format!(
                    "`{name}` is written without its parameter `{}`, which has no default",
                    names.text(param)
                );
                s.diags().error(Code::PartialGenericArguments, span, &msg);
                return Ty::POISON;
            }
            s.complete(def, &mut filled, n);
            filled
        }
        HeadKind::Trait | HeadKind::Fn | HeadKind::Impl | HeadKind::Binding => Vec::new(),
    };
    match kind {
        HeadKind::Alias => {
            let t = s.alias(def, &args, span);
            // A row alias is row-kinded (`req.row.alias.type-or-key`).
            if matches!(pool.get(t), TyData::Row(_)) {
                let msg = format!(
                    "`{name}` is a row alias, not a type: write it in a row after `$`, as in `$ {name}`"
                );
                s.diags().error(Code::GenericKindMismatch, span, &msg);
                return Ty::POISON;
            }
            t
        }
        HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype => {
            // Each argument has the kind of its parameter
            // (`grammar.type.row-argument.kind`).
            if row_in_type_slot(s, def, &args, span) {
                return Ty::POISON;
            }
            pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&args)))
        }
        HeadKind::Trait => {
            let msg = format!("`{name}` is a trait, not a type");
            s.diags().error(Code::TraitUsedAsType, span, &msg);
            let at = span.before();
            let (title, prefix) = if referent {
                ("insert `dyn` before the trait name", "dyn ")
            } else {
                ("insert `&dyn` before the trait name", "&dyn ")
            };
            s.diags().add_fix(title, FixSafety::Exact, &[(at, prefix)]);
            Ty::POISON
        }
        HeadKind::Fn | HeadKind::Impl | HeadKind::Binding => {
            let msg = format!("no type named `{name}`: not a type");
            s.diags().error(Code::UnknownType, span, &msg);
            Ty::POISON
        }
    }
}

/// `grammar.type.row-argument.kind`: reports a row among `args` that
/// fills a type parameter of `def`. The other way round, a type in a row
/// slot, is reported where it is written, and leaves poison here.
pub fn row_in_type_slot<'a, S: Scope<'a>>(s: &mut S, def: DefId, args: &[Ty], span: Span) -> bool {
    let pool = s.pool();
    let Some(i) = (0..args.len()).find(|&i| {
        matches!(pool.get(args[i]), TyData::Row(_))
            && s.slot(def, i).is_some_and(|k| k != Slot::Row)
    }) else {
        return false;
    };
    let names = s.names();
    let msg = format!(
        "argument {} of `{}` is a type parameter, not a row",
        i + 1,
        names.display_name(def)
    );
    s.diags().error(Code::GenericKindMismatch, span, &msg);
    true
}

/// A trait `def` applied to its written `args` where a trait goes: no
/// more than it takes (`types.generic.too-long`), each of its kind, after
/// the parameters a local trait takes from around it, the omitted
/// trailing ones filled from their defaults with `self_ty` as `Self`
/// (`types.generic.default.written`), and each binding naming an
/// associated type the trait declares or reaches through its supertraits
/// (`trait.binding.name-reach`). `None` once reported.
pub fn trait_value<'a, S: Scope<'a>>(
    s: &mut S,
    (def, args): (DefId, &Args<'_>),
    self_ty: Option<Ty>,
    view: &dyn crate::assoc::TraitView,
    span: Span,
) -> Option<Ty> {
    let pool = s.pool();
    let names = s.names();
    let max = s.generics(def, |g| {
        g.iter().filter(|g| !g.lifetime && !g.outer).count()
    });
    if let Some(max) = max
        && args.tys.len() > max
    {
        let msg = format!(
            "`{}` takes {max} type arguments, not {}",
            names.display_name(def),
            args.tys.len()
        );
        s.diags().error(Code::ArgumentCount, span, &msg);
        return None;
    }
    if row_in_type_slot(s, def, &args.tys, span) {
        return None;
    }
    let with_outer = with_outer_args(s, def, &args.tys, Some(span));
    let list = pool.list(with_outer.as_deref().unwrap_or(&args.tys));
    let list = s
        .generics(def, |g| crate::fill_trait_args(pool, def, g, list, self_ty))
        .unwrap_or(list);
    let bound = args
        .bindings
        .iter()
        .map(|&(name, t)| (names.text(name).to_owned(), t))
        .collect();
    let (bindings, bad) = crate::assoc::resolve_bindings(pool, view, (def, list, self_ty), bound);
    for b in bad {
        let (code, msg) = b.diagnostic(names.display_name(def));
        s.diags().error(code, span, &msg);
    }
    Some(pool.intern_ty(&TyData::TraitValue {
        def,
        args: list,
        bindings,
    }))
}
