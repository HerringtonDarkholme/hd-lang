//! Local references (spec/lang/13-values-and-references.md, "Local
//! References"): `&T` and `&mut T` are lent to a call and never kept, so
//! a local reference that reaches a field, a collection element, a
//! top-level binding, a function type's result, a closure capture, a
//! type argument or a counted reference is `local-reference-escapes`,
//! whose message names that position and offers no fix-it. A function's
//! result may hold one, whose source its signature elides
//! ([`declarations`], `crate::dep_results`).
//!
//! Both kinds have one layout (`ref.type.local-uncounted`): they differ
//! only in what the backend knows of the address, so
//! nothing here changes the body's code. Three checks cover the positions:
//! [`declarations`] reads the written types of a module, `coerce` reports
//! a local reference where a counted one is expected
//! ([`Ck::coerce_ref_kind`]), and the body's end reports the inferred
//! types that hold one ([`Ck::check_local_ref_types`]). Captures report
//! when their closure closes ([`Ck::local_ref_captures`]), except for a
//! closure passed directly to a `fn(...)` parameter or written for a
//! field of a type parameter ([`capturing_field`]); dependent-result solving
//! tracks that closure's capture origins.

use hd_base::{HashMap, HashSet, LocalId, TokenIdx};
use hd_diag::{Code, DiagBuf};
use hd_resolve::view::Src;
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::Ref;
use hd_types::AdtId;
use hd_types::{Ty, TyData, Types};

use crate::body::{Ck, ExpectPosition};

/// Where a local reference escapes to (`ref.local.escape.*`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Escape {
    Field,
    Element,
    TopLevel,
    Result,
    Capture,
    TypeArgument,
    /// A trait's type argument in a bound, where only a reference that
    /// names its lifetime may stand (`ref.lifetime.trait.bound-unnamed`).
    BoundArgument,
    /// A position that expects a counted reference
    /// (`ref.local.escape.counted`).
    Counted,
    /// A `*self` call through a local reference
    /// (`fn.method.counted-self.local-receiver`).
    CountedSelf,
}

impl Escape {
    /// The position as the message names it
    /// (`ref.local.escape.position-message`).
    fn what(self) -> &'static str {
        match self {
            Escape::Field => "a field",
            Escape::Element => "a collection element",
            Escape::TopLevel => "a top-level binding",
            Escape::Result => "a function value's result, which has no source for it",
            Escape::Capture => "a closure capture",
            Escape::TypeArgument => "a type argument",
            Escape::BoundArgument => "a bound's type argument; name its lifetime, as in `&'a T`",
            Escape::Counted => "a counted reference",
            Escape::CountedSelf => "a counted reference, as this `*self` call takes one",
        }
    }

    /// The position of a value that `coerce` converts for `what`.
    fn of_value(what: &str) -> Escape {
        match what {
            "field" => Escape::Field,
            "list element" | "map key" | "map value" | "element" => Escape::Element,
            "return" | "result" => Escape::Result,
            _ => Escape::Counted,
        }
    }
}

fn message(at: Escape) -> String {
    format!("a local reference never escapes to {}", at.what())
}

/// The message for a local reference that no written `&` declares, as
/// `&e` makes (`ref.expr.kind.no-counted.advice`).
fn box_message(at: Escape) -> String {
    format!(
        "a local reference never escapes to {}; box the value at its declaration, as `x := box(value)`",
        at.what()
    )
}

/// The value a field initializer or an argument passes, without its
/// parentheses.
fn value_of(e: NodeRef<'_>) -> NodeRef<'_> {
    let e = crate::elem_refs::strip_parens(e);
    match e.kind() {
        SyntaxKind::DataFieldInit | SyntaxKind::Argument | SyntaxKind::NamedArgument => e
            .children()
            .last()
            .map_or(e, crate::elem_refs::strip_parens),
        _ => e,
    }
}

/// A written local reference type in a position that keeps it
/// (`ref.local.escape.field`, `.top-level`, `.trait-argument`): one
/// error per `&`. A parameter, a local binding, an impl's target, a
/// function's result and a function type's parameters and result may be
/// local references. So may an impl's trait arguments, where an unnamed
/// `&` has a fresh lifetime of the impl
/// (`ref.lifetime.trait.impl-unnamed`), and a bound's, with a named
/// lifetime (`ref.lifetime.trait.bound-argument`). A function type's result that holds one needs one
/// source (`fn.type.lifetime.elide`); a function's is the resolver's
/// (`ref.dep.elide`).
pub fn declarations(src: &Src<'_>, diags: &mut DiagBuf) {
    for item in src.items() {
        match item.kind() {
            // A top-level binding's annotation (`ref.local.escape.top-level`).
            SyntaxKind::LetStmt => {
                for c in item.children() {
                    if c.kind().is_type() {
                        walk_ty(src, c, Some(Escape::TopLevel), diags);
                    } else {
                        walk(src, c, diags);
                    }
                }
            }
            _ => walk(src, item, diags),
        }
    }
}

/// One step of [`walk`]'s work: a node to walk, a type to check in its
/// position, or a body's local functions.
enum Task<'t> {
    Walk(NodeRef<'t>),
    Ty(NodeRef<'t>, Option<Escape>),
    LocalFns(NodeRef<'t>),
}

/// Every type under `n` outside a type, in its declaration's position. A
/// work stack, not recursion: a method chain nests one node per link, so
/// a long one would overflow the stack (#1180). Each node's tasks run in
/// order, before its next sibling's, as a recursive walk would.
fn walk(src: &Src<'_>, n: NodeRef<'_>, diags: &mut DiagBuf) {
    let mut stack = vec![Task::Walk(n)];
    let mut next = Vec::new();
    while let Some(task) = stack.pop() {
        match task {
            Task::Walk(n) => walk_node(src, n, &mut next),
            Task::Ty(n, at) => walk_ty(src, n, at, diags),
            Task::LocalFns(n) => local_fns(src, n, diags),
        }
        stack.extend(next.drain(..).rev());
    }
}

/// The tasks of walking node `n`, in order. A type outside a field, as a
/// parameter's, a result's, a closure's or an expression's type arguments
/// (`ref.generic.local`), may hold a local reference.
fn walk_node<'t>(src: &Src<'_>, n: NodeRef<'t>, next: &mut Vec<Task<'t>>) {
    match n.kind() {
        SyntaxKind::DataField => {
            for c in n.children() {
                if c.kind().is_type() {
                    next.push(Task::Ty(c, Some(Escape::Field)));
                } else {
                    next.push(Task::Walk(c));
                }
            }
        }
        // An enum variant's payload fields.
        SyntaxKind::EnumVariant => {
            for c in n.children() {
                if c.kind() == SyntaxKind::ParameterList {
                    for p in c.children() {
                        for t in p.children() {
                            if t.kind().is_type() {
                                next.push(Task::Ty(t, Some(Escape::Field)));
                            } else {
                                next.push(Task::Walk(t));
                            }
                        }
                    }
                } else {
                    next.push(Task::Walk(c));
                }
            }
        }
        // A bound's traits, a type parameter's, a supertrait's or an
        // associated type's: their type arguments may hold a reference
        // only with a named lifetime (`ref.lifetime.trait.bound-argument`,
        // `.bound-unnamed`). Its `?`, `&` and lifetime bounds are tokens,
        // so its only other node would be a parse error's.
        SyntaxKind::BoundList => {
            for c in n.children().filter(|c| c.kind().is_type()) {
                next.push(Task::Ty(c, Some(Escape::BoundArgument)));
            }
        }
        // A function's written result's source is the resolver's
        // (`ref.dep.elide`); a local function's is a closure's.
        SyntaxKind::FnDecl => {
            for c in n.children() {
                if c.kind() == SyntaxKind::Block {
                    next.push(Task::LocalFns(c));
                }
                next.push(Task::Walk(c));
            }
        }
        // An alias holds what its type holds (`ref.local.holding`), so its
        // uses report. A newtype's value is its one field.
        SyntaxKind::TypeDecl => {
            if n.direct_token(&src.parse.tokens, TokenKind::Eq).is_none() {
                for c in n.children().filter(|c| c.kind().is_type()) {
                    next.push(Task::Ty(c, Some(Escape::Field)));
                }
            }
        }
        _ if n.kind().is_type() => next.push(Task::Ty(n, None)),
        _ => {
            for c in n.children() {
                next.push(Task::Walk(c));
            }
        }
    }
}

/// The type `n` in position `at`: `None` where a local reference may
/// stand, as a parameter's type does. A generic type's type arguments,
/// a list's and a map's included, stand where the instance stands
/// (`ref.lifetime.store.argument`).
fn walk_ty(src: &Src<'_>, n: NodeRef<'_>, at: Option<Escape>, diags: &mut DiagBuf) {
    match n.kind() {
        SyntaxKind::RefType => {
            let amp = n.direct_token(&src.parse.tokens, TokenKind::Amp);
            // `ref.lifetime.struct.field`: a field's `&'a T` names a
            // lifetime of its declaration, and a bound's a lifetime in
            // scope (`ref.lifetime.trait.bound-argument`), which the
            // resolver checks.
            // A static reference is storable in every position
            // (`ref.static.not-local`); other named lifetimes need a
            // declaration or bound to relate their reference slots.
            let lifetime = n.direct_token(&src.parse.tokens, TokenKind::Lifetime);
            let named = lifetime.is_some_and(|t| src.text(t) == "'static")
                || matches!(at, Some(Escape::Field | Escape::BoundArgument)) && lifetime.is_some();
            if let (Some(_), Some(at), false) = (amp, at, named) {
                diags.error(Code::LocalReferenceEscapes, src.span(n), &message(at));
            }
            // A local reference may refer to a local reference
            // (`ref.type.group`); a counted one holds what its referent
            // holds (`ref.local.holding.counted`).
            let inner = if amp.is_some() { None } else { at };
            for c in n.children() {
                walk_ty(src, c, inner, diags);
            }
        }
        // `ref.local.holding`: a tuple holds what its elements hold.
        SyntaxKind::TupleType | SyntaxKind::ParenType => {
            for c in n.children() {
                walk_ty(src, c, at, diags);
            }
        }
        // `ref.local.holding`: an optional, and a generic type's instance,
        // hold what their type arguments hold, where a local reference may
        // stand (`ref.dep.result`, `ref.lifetime.store.argument`).
        SyntaxKind::OptionalType => {
            for c in n.children() {
                walk_ty(src, c, at, diags);
            }
        }
        SyntaxKind::NamedType => {
            for c in n.children() {
                if c.kind() == SyntaxKind::TypeArgumentList {
                    for a in c.children() {
                        walk_ty(src, a, at, diags);
                    }
                } else {
                    walk_ty(src, c, None, diags);
                }
            }
        }
        // An anonymous parameter writes an ordinary trait bound
        // (`types.impl-parameter.anonymous`), including its named lifetimes.
        SyntaxKind::ImplType => {
            for bound in n.children() {
                walk_ty(src, bound, Some(Escape::BoundArgument), diags);
            }
        }
        // A trait value's trait, its one child: its
        // type arguments are a trait's wherever the type stands, a
        // parameter's included. `Fn(A) -> O` writes no argument list, so
        // its inputs and result stay a function type's.
        SyntaxKind::DynType => {
            for a in n.children().flat_map(NodeRef::children) {
                walk_ty(src, a, None, diags);
            }
        }
        // `ref.local.escape.trait-argument`: a trait's type arguments.
        SyntaxKind::TypeArgumentList => {
            for c in n.children() {
                walk_ty(src, c, Some(Escape::TypeArgument), diags);
            }
        }
        // A function type's parameters may be local, and so may its
        // result, which needs a source as a function's does
        // (`fn.type.lifetime.elide`).
        SyntaxKind::FunctionType => {
            let arrow = n
                .direct_token(&src.parse.tokens, TokenKind::Arrow)
                .map(|t| src.token_span(t).lo);
            let mut ins = Vec::new();
            let mut outs = Vec::new();
            let mut ret = None;
            for c in n.children() {
                let result = arrow.is_some_and(|a| src.span(c).lo > a);
                if c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow {
                    if result {
                        ref_positions(src, c, &mut outs);
                        ret = Some(c);
                    } else {
                        ref_positions(src, c, &mut ins);
                    }
                }
                walk_ty(src, c, None, diags);
            }
            if let Some(ret) = ret
                && outs.iter().any(Option::is_none)
            {
                fn_type_source(src, ret, &ins, diags);
            }
        }
        _ => {
            for c in n.children() {
                if c.kind().is_type() || c.kind() == SyntaxKind::TypeArgumentList {
                    walk_ty(src, c, None, diags);
                } else {
                    walk(src, c, diags);
                }
            }
        }
    }
}

/// The local reference positions of the written type `n`
/// (`ref.dep.position`): each `&` outside a function type, with the
/// lifetime it writes.
fn ref_positions<'s>(src: &Src<'s>, n: NodeRef<'_>, out: &mut Vec<Option<&'s str>>) {
    if n.kind() == SyntaxKind::FunctionType {
        return;
    }
    let toks = &src.parse.tokens;
    if n.kind() == SyntaxKind::RefType && n.direct_token(toks, TokenKind::Amp).is_some() {
        out.push(
            n.direct_token(toks, TokenKind::Lifetime)
                .map(|t| src.text(t)),
        );
    }
    for c in n.children() {
        ref_positions(src, c, out);
    }
}

/// Each local function in the body `n`, outside a nested function or a
/// local implementation or trait: a closure, so a written result that
/// holds a local reference needs one source as a function type's does
/// (`fn.closure.lifetime`).
fn local_fns(src: &Src<'_>, n: NodeRef<'_>, diags: &mut DiagBuf) {
    // A work stack in source order, as `walk`'s: a long chain nests deep.
    let mut stack: Vec<NodeRef<'_>> = n.children().collect();
    stack.reverse();
    while let Some(c) = stack.pop() {
        match c.kind() {
            SyntaxKind::FnDecl => {
                let Some(ret) = c
                    .children()
                    .find(|t| t.kind().is_type() && t.kind() != SyntaxKind::RequirementRow)
                else {
                    continue;
                };
                let mut outs = Vec::new();
                ref_positions(src, ret, &mut outs);
                if outs.iter().any(Option::is_none) {
                    let mut ins = Vec::new();
                    for p in c
                        .children()
                        .filter(|p| p.kind() == SyntaxKind::ParameterList)
                    {
                        ref_positions(src, p, &mut ins);
                    }
                    fn_type_source(src, ret, &ins, diags);
                }
            }
            SyntaxKind::ImplDecl | SyntaxKind::TraitDecl => {}
            _ => {
                let start = stack.len();
                stack.extend(c.children());
                stack[start..].reverse();
            }
        }
    }
}

/// `fn.type.lifetime.elide`: a result position of a function type that
/// writes no lifetime takes the inputs' one lifetime, `ins` holding each
/// input position's. None is `reference-result-without-source`, and two
/// or more are `ambiguous-reference-source`.
fn fn_type_source(src: &Src<'_>, ret: NodeRef<'_>, ins: &[Option<&str>], diags: &mut DiagBuf) {
    if ins.is_empty() {
        diags.error(
            Code::ReferenceResultWithoutSource,
            src.span(ret),
            "a reference result needs a reference parameter to borrow from",
        );
        return;
    }
    let first = ins[0];
    if first.is_none() && ins.len() > 1 || ins.iter().any(|l| *l != first) {
        diags.error(
            Code::AmbiguousReferenceSource,
            src.span(ret),
            "the result may borrow from more than one reference parameter; write a lifetime to name its source",
        );
    }
}

/// Where a value of type `t` keeps a local reference: in a type argument
/// of a trait value or an opaque type, or as a
/// function type's result. A local reference at the top (`top_ok`), in a
/// tuple, an optional, a counted reference or another generic type's
/// instance at the top (`ref.local.holding`), as a function type's
/// parameter or behind a local reference is no escape.
///
/// A part's answer is its parts' first, kept in `memo`; the walk keeps
/// its own frames, so the native stack is constant in the depth.
pub fn escape_in(pool: Types<'_>, t: Ty, top_ok: bool, memo: &mut EscapeMemo) -> Option<Escape> {
    // A part to enter: its type, whether its top may hold a reference, its
    // depth, and whether it is the result of a function type with no
    // source, whose own local reference escapes as the result. A frame is
    // a part being entered, where its own parts start in `parts`, and the
    // part it is entering.
    type Part = (Ty, bool, u32, bool);
    let (mut frames, mut parts) = (Vec::<(Part, usize, Part)>::new(), Vec::<Part>::new());
    let mut next = Some((t, top_ok, 0, false));
    loop {
        // Enter `next`: answer it at once, or open a frame for its parts.
        let mut answer = None;
        if let Some(p @ (t, top_ok, depth, _)) = next.take() {
            let (d, base) = (depth + 1, parts.len());
            let part = |t, top_ok| (t, top_ok, d, false);
            let list = |parts: &mut Vec<Part>, l, top| {
                parts.extend(pool.list_items(l).iter().rev().map(|&a| part(a, top)));
            };
            if depth > hd_base::limits::TYPE_DEPTH || !pool.has_ref(t) {
                answer = Some(None);
            } else if let Some(&e) = memo.get(&(t, top_ok)) {
                answer = Some(e);
            } else {
                match pool.get(t) {
                    TyData::Ref {
                        counted: false,
                        inner,
                        ..
                    } => {
                        if top_ok {
                            parts.push(part(inner, true));
                        } else {
                            answer = Some(Some(Escape::TypeArgument));
                        }
                    }
                    // A counted reference holds what its referent holds
                    // (`ref.local.holding.counted`), as a generic instance does.
                    TyData::Ref { inner, .. } => parts.push(part(inner, top_ok)),

                    TyData::Adt(_, args) => {
                        list(&mut parts, args, top_ok);
                    }
                    // An opaque type that borrows holds a local reference of
                    // its own, at the top as a reference is
                    // (`types.opaque.borrows`).
                    TyData::Opaque { borrows: true, .. } if !top_ok => {
                        answer = Some(Some(Escape::TypeArgument));
                    }
                    TyData::Opaque { args, .. } => list(&mut parts, args, false),
                    // A closure holds what its captures hold, as a tuple
                    // of them does.
                    TyData::Closure { captures, .. } => list(&mut parts, captures, top_ok),
                    TyData::TraitValue { args, bindings, .. } => {
                        parts.extend(bindings.iter().rev().map(|&(_, b)| part(b, false)));
                        parts.extend(pool.list_items(args).iter().rev().map(|&a| {
                            let top = top_ok && hd_resolve::iface::is_lifetime_arg(pool, a);
                            part(a, top)
                        }));
                    }
                    // A projection holds what its base and its trait's
                    // arguments hold, at the top as a generic instance does
                    // (`ref.local.holding`). Its arguments are a bound's, a
                    // lifetime argument or a `&'a T` the bound wrote, which
                    // the bound itself answers for
                    // (`ref.lifetime.trait.bound-argument`), so they escape
                    // nowhere here.
                    TyData::Assoc { self_ty, args, .. } => {
                        list(&mut parts, args, top_ok);
                        parts.push(part(self_ty, top_ok));
                    }
                    // A result with a source may hold a local reference at
                    // the top, as a function's may (`fn.type.lifetime.result`).
                    TyData::Fn { params, result, .. } => {
                        let sourced = pool.fn_ty_deps(t).is_some_and(|(_, outs)| !outs.is_empty());
                        parts.push((result, sourced, d, !sourced));
                        list(&mut parts, params, true);
                    }
                    // Not entered: no reference value inside, a goal in error
                    // or still open, or a row or context, whose keys name
                    // providers.
                    TyData::Param(_)
                    | TyData::Prim(_)
                    | TyData::Never
                    | TyData::Poison
                    | TyData::Const(_)
                    | TyData::Infer(_)
                    | TyData::Canon(_)
                    | TyData::Row(_)
                    | TyData::Context(_) => answer = Some(None),
                }
            }
            if answer.is_none() {
                frames.push((p, base, p));
            }
        }
        // Give the answer to the frame that entered the part: a frame ends
        // on its first escape, or when it has no part left, and its answer
        // goes to the frame below.
        loop {
            let Some((part, base, entering)) = frames.last_mut() else {
                return answer.flatten();
            };
            let e = match answer {
                Some(Some(Escape::TypeArgument))
                    if entering.3 && is_local_ref(pool, entering.0) =>
                {
                    Some(Escape::Result)
                }
                Some(e) => e,
                None => None,
            };
            if e.is_none()
                && parts.len() > *base
                && let Some(p) = parts.pop()
            {
                *entering = p;
                next = Some(p);
                break;
            }
            parts.truncate(*base);
            let (t, top_ok, depth, _) = *part;
            frames.pop();
            // Only a walk the depth limit cut nowhere is the type's answer.
            if depth + pool.depth(t) <= hd_base::limits::TYPE_DEPTH {
                memo.insert((t, top_ok), e);
            }
            answer = Some(e);
        }
    }
}

/// [`escape_in`]'s answers, by type and whether the top may hold a
/// reference: the pool shares a part between its uses, so each distinct
/// part is walked once, and a tuple doubled n times costs n steps, not
/// 2^n (#1887).
pub type EscapeMemo = HashMap<(Ty, bool), Option<Escape>>;

/// Whether a value of type `t` holds a local reference anywhere, its top
/// included (`ref.local.holding`).
#[must_use]
pub fn holds_local_ref(pool: Types<'_>, t: Ty) -> bool {
    escape_in(pool, t, false, &mut EscapeMemo::default()).is_some()
}

/// `ref.generic.outlives.position`: the lifetime that bounds field type `f`
/// of `def`, a type parameter of `def` bounded by a declared lifetime, as
/// `on_click: F` of `struct Button[F < Fn() -> void & 'a, 'a]`.
pub(crate) fn outlives_field(
    pool: Types<'_>,
    def: hd_base::DefId,
    generics: &[hd_resolve::Generic],
    f: Ty,
) -> Option<u16> {
    match pool.get(f) {
        TyData::Param(p) if p.owner == def => generics
            .get(p.index as usize)
            .map(|g| g.outlives)
            .filter(|&l| l != 0),
        _ => None,
    }
}

/// `ref.generic.outlives.field`: whether a closure written in a struct
/// literal for field type `f` of `def` may capture local references: `f`
/// is a type parameter of `def` that `'static` does not bound.
pub(crate) fn capturing_field(
    pool: Types<'_>,
    static_bound: hd_base::DefId,
    def: hd_base::DefId,
    generics: &[hd_resolve::Generic],
    f: Ty,
) -> bool {
    match pool.get(f) {
        TyData::Param(p) if p.owner == def => generics
            .get(p.index as usize)
            .is_some_and(|g| !static_bounded(pool, static_bound, g)),
        _ => false,
    }
}

/// `ref.generic.outlives.argument`: whether a closure written for a
/// parameter of bare type parameter `index` of `owner` may capture local
/// references, as [`scoped_param`] decides.
pub(crate) fn scoped_fn_generic(
    pool: Types<'_>,
    static_bound: hd_base::DefId,
    owner: hd_base::DefId,
    sig: &hd_resolve::FnSig,
    index: usize,
) -> bool {
    let Some(g) = sig.generics.get(index) else {
        return false;
    };
    let p = hd_types::ParamRef {
        owner,
        index: u16::try_from(index).unwrap_or(u16::MAX),
    };
    !static_bounded(pool, static_bound, g) && scoped_param(pool, sig, p)
}

/// Whether `'static` bounds generic `g` (`ref.generic.static`).
pub(crate) fn static_bounded(
    pool: Types<'_>,
    static_bound: hd_base::DefId,
    g: &hd_resolve::Generic,
) -> bool {
    g.bounds
        .iter()
        .any(|&b| pool.trait_value(b).is_some_and(|(d, _)| d == static_bound))
}

/// Whether `t` names `p` under a position ([`scoped_param`]).
#[must_use]
pub fn hidden(pool: Types<'_>, t: Ty, p: hd_types::ParamRef) -> bool {
    !hd_base::stack::all((t, false, 0), |(t, under, depth), stack| {
        if depth > hd_base::limits::TYPE_DEPTH || !pool.has_param(t) {
            return true;
        }
        let d = depth + 1;
        let list = |stack: &mut Vec<_>, l: hd_types::TyList, under: bool| {
            stack.extend(pool.list_items(l).iter().map(|&a| (a, under, d)));
        };
        match pool.get(t) {
            TyData::Param(q) => return !(under && q == p),
            TyData::Ref { inner: i, .. } => stack.push((i, under, d)),

            TyData::Adt(_, args) | TyData::TraitValue { args, .. } => list(stack, args, under),
            TyData::Fn { params, result, .. } => {
                list(stack, params, true);
                stack.push((result, true, d));
            }
            // No parameter names an opaque type
            // (`grammar.fn.impl-type.positions`), and a result that does
            // is answered below before this walk.
            _ => return true,
        }
        true
    })
}

/// `ref.generic.outlives.instance`: whether an argument of type parameter
/// `p` may hold a closure's captured origins at a call of `sig`. Each
/// type `sig` names `p` in gives it a position, except a function type
/// and an opaque type, which have none for what `p` holds.
pub(crate) fn scoped_param(
    pool: Types<'_>,
    sig: &hd_resolve::FnSig,
    p: hd_types::ParamRef,
) -> bool {
    !pool.has_opaque(sig.ret)
        && !sig.params.iter().any(|&(_, t)| hidden(pool, t, p))
        && !hidden(pool, sig.ret, p)
}

fn is_local_ref(pool: Types<'_>, t: Ty) -> bool {
    match pool.get(t) {
        TyData::Ref { counted, .. } => !counted,
        TyData::Opaque { borrows, .. } => borrows,
        _ => false,
    }
}

/// Whether `from` converts to `to` by kinds alone (`ref.convert.lend`):
/// the two types are one at run time, and each reference where they
/// differ lends a counted reference as a local one, or in a function
/// type's parameter takes the local one where a counted one is passed.
/// Other positions keep their kind (`ref.type.kind-distinct`).
#[must_use]
pub fn lends(pool: Types<'_>, from: Ty, to: Ty, polarity: i8) -> bool {
    hd_base::stack::all(
        (from, to, polarity, 0),
        |(from, to, polarity, depth), stack| {
            if from == to {
                return true;
            }
            if depth > hd_base::limits::TYPE_DEPTH {
                return false;
            }
            let d = depth + 1;
            let list = |stack: &mut Vec<_>, a: hd_types::TyList, b: hd_types::TyList, p: i8| {
                let (a, b) = (pool.list_items(a), pool.list_items(b));
                stack.extend(a.iter().zip(b).map(|(&x, &y)| (x, y, p, d)));
                a.len() == b.len()
            };
            match (pool.get(from), pool.get(to)) {
                (
                    TyData::Ref {
                        inner: a,
                        mutable: ma,
                        counted: ka,
                    },
                    TyData::Ref {
                        inner: b,
                        mutable: mb,
                        counted: kb,
                    },
                ) if ma == mb => {
                    stack.push((a, b, 0, d));
                    match polarity {
                        1 => ka || !kb,
                        -1 => kb || !ka,
                        _ => ka == kb,
                    }
                }
                (TyData::Adt(x, a), TyData::Adt(y, b)) if x == y => {
                    let p = if matches!(x, AdtId::Product { .. }) {
                        polarity
                    } else {
                        0
                    };
                    list(stack, a, b, p)
                }
                (
                    TyData::Fn {
                        params: pa,
                        result: ra,
                        row: wa,
                        suspends: sa,
                        inputs: ia,
                        deps: da,
                    },
                    TyData::Fn {
                        params: pb,
                        result: rb,
                        row: wb,
                        suspends: sb,
                        inputs: ib,
                        deps: db,
                    },
                ) => {
                    stack.push((ra, rb, polarity, d));
                    wa == wb && da == db && sa == sb && ia == ib && list(stack, pa, pb, -polarity)
                }
                _ => false,
            }
        },
    )
}

impl Ck<'_, '_> {
    /// Whether `got` converts to `want` by reference kinds alone, which
    /// needs no conversion at run time ([`lends`]).
    pub(crate) fn lends_by_kind(&self, got: Ty, want: Ty) -> bool {
        let pool = self.pool();
        let (g, w) = (
            self.infer.resolve(pool, got),
            self.infer.resolve(pool, want),
        );
        if !pool.has_ref(g) || !pool.has_ref(w) || pool.has_infer(g) || pool.has_infer(w) {
            return false;
        }
        lends(pool, g, w, 1)
    }

    /// The kind step of `coerce` (`ref.convert.lend`,
    /// `ref.local.escape.counted`): a counted reference `g` lends itself
    /// where the local `w` is expected, with no conversion, and a local
    /// one where a counted one, or an optional of one, is expected is an
    /// error. `None` when neither applies.
    pub(crate) fn coerce_ref_kind(
        &mut self,
        r: Ref,
        g: Ty,
        w: Ty,
        n: NodeRef<'_>,
        what: &str,
        (target, position): (Ty, ExpectPosition),
    ) -> Option<Ref> {
        let pool = self.pool();
        let got = self.ref_counted(g)?;
        let w = self.infer.shallow(pool, w);
        let (want, optional) = match pool.get(w) {
            TyData::Ref { counted, .. } => (counted, false),
            _ => match pool.get(self.infer.shallow(pool, self.option_arg(w)?)) {
                TyData::Ref { counted, .. } => (counted, true),
                _ => return None,
            },
        };
        match (got, want) {
            (false, true) => {
                self.local_ref_escapes(n, Escape::of_value(what));
                Some(r)
            }
            (true, false) if !optional => {
                let (inner, source_mutable) = self.ref_of(g)?;
                let (_, wanted_mutable) = self.ref_of(w)?;
                // Borrow with its final permission. An intermediate &mut
                // before a requested shared view would create an exclusive
                // site that the conversion never asked for.
                let mutable = source_mutable && wanted_mutable;
                let lent = self.ref_ty(inner, mutable, false);
                let place = crate::refs::Place {
                    root: crate::refs::Root::Deref(r, g),
                    path: Vec::new(),
                    ty: inner,
                };
                let r = self.make_ref(&place, mutable, lent, n);
                Some(self.coerce(r, lent, target, n, what, position))
            }
            _ => None,
        }
    }

    /// Reports the local reference `value` escaping to `at`.
    pub(crate) fn local_ref_escapes(&mut self, value: NodeRef<'_>, at: Escape) {
        let e = value_of(value);
        let local = self.named_local(value);
        match local.and_then(|l| self.local_ref_token(l)) {
            Some(_) => self.err(Code::LocalReferenceEscapes, value, &message(at)),
            None if local.is_some() || e.kind() == SyntaxKind::RefExpr => {
                self.err(Code::LocalReferenceEscapes, value, &box_message(at));
            }
            None => self.err(Code::LocalReferenceEscapes, value, &message(at)),
        }
    }

    /// `ref.local.escape.top-level`: a top-level binding's annotation `n`
    /// of type `t` that holds a local reference with no `&` written, as a
    /// struct with lifetimes does (`ref.lifetime.struct.holds`). A written
    /// `&` reported already ([`declarations`]).
    pub(crate) fn top_level_annotation(&mut self, t: Ty, n: NodeRef<'_>) {
        let toks = &self.cx.src.parse.tokens;
        let written = std::iter::once(n).chain(n.descendants()).any(|d| {
            d.kind() == SyntaxKind::RefType && d.direct_token(toks, TokenKind::Amp).is_some()
        });
        if !written && holds_local_ref(self.pool(), t) {
            self.err(Code::LocalReferenceEscapes, n, &message(Escape::TopLevel));
        }
    }

    /// A `*self` or `*mut self` call of `name` on a place, or on a value
    /// that is no place (`temporary`), which has no object for a counted
    /// reference to refer to (`fn.method.counted-self.place`,
    /// `fn.method.counted-self.temporary-error`).
    pub(crate) fn counted_self_on_value(&mut self, n: NodeRef<'_>, name: &str, temporary: bool) {
        let msg = if temporary {
            format!(
                "`{name}` takes a counted reference to its receiver, but a counted reference never refers to a temporary; box the value first, as `box(value).{name}()`"
            )
        } else {
            format!(
                "`{name}` takes a counted reference to its receiver, but a counted reference never refers to a variable, a field or an element; box the value at its declaration, as `x := box(value)`"
            )
        };
        self.err(Code::LocalReferenceEscapes, n, &msg);
    }

    /// The local the expression `e` names: a name, or the value of a
    /// field initializer or an argument, a shorthand `Name { x }` included.
    fn named_local(&self, e: NodeRef<'_>) -> Option<LocalId> {
        let e = crate::elem_refs::strip_parens(e);
        match e.kind() {
            SyntaxKind::NameExpr => Some(self.find_local(self.sym_of(e))?.0),
            SyntaxKind::DataFieldInit | SyntaxKind::Argument => match e.children().next() {
                Some(v) => self.named_local(v),
                None => Some(self.find_local(self.sym_of(e))?.0),
            },
            _ => None,
        }
    }

    /// The `&` of the type local `l` was declared with: a parameter's, a
    /// `&self` receiver's, an annotated binding's, or for a binding
    /// inferred from another local, that local's.
    fn local_ref_token(&self, l: LocalId) -> Option<TokenIdx> {
        if let Some(&t) = self.ref_origins.get(&l) {
            return Some(t);
        }
        let body = self.b.body();
        let syn = *body.local_syn.get(l.idx())?;
        if syn == hd_base::NodeIdx::NONE {
            return None;
        }
        let name = self.cx.names.text(*body.local_name.get(l.idx())?);
        let node = self.cx.src.parse.tree.node(syn);
        let params = match node.kind() {
            SyntaxKind::Parameter => return self.param_amp(node),
            _ => node.child(SyntaxKind::ParameterList)?,
        };
        let toks = &self.cx.src.parse.tokens;
        let p = params.children().find(|p| {
            p.direct_token(toks, TokenKind::KwSelfValue)
                .or_else(|| p.name(toks))
                .is_some_and(|t| self.cx.src.text(t) == name)
        })?;
        self.param_amp(p)
    }

    /// The `&` of a parameter's reference type, or of a `&self` receiver.
    fn param_amp(&self, p: NodeRef<'_>) -> Option<TokenIdx> {
        let toks = &self.cx.src.parse.tokens;
        p.direct_token(toks, TokenKind::Amp).or_else(|| {
            p.children()
                .find(|c| c.kind() == SyntaxKind::RefType)
                .and_then(|r| r.direct_token(toks, TokenKind::Amp))
        })
    }

    /// Records where the binding `l` of `let`/`:=` statement `at` with
    /// initializer `rhs` takes its local reference type from: its
    /// annotation's `&`, or the local `rhs` names. This keeps diagnostics
    /// for `&e` distinct from diagnostics for a declared local reference.
    pub(crate) fn note_ref_origin(&mut self, l: LocalId, at: NodeRef<'_>, rhs: NodeRef<'_>) {
        if self.ref_counted(self.b.local_ty(l)) != Some(false) {
            return;
        }
        let toks = &self.cx.src.parse.tokens;
        let written = at
            .children()
            .find(|c| c.kind() == SyntaxKind::RefType)
            .and_then(|r| r.direct_token(toks, TokenKind::Amp));
        let from = written.or_else(|| {
            let src = self.named_local(rhs)?;
            (src != l).then(|| self.local_ref_token(src))?
        });
        if let Some(t) = from {
            self.ref_origins.insert(l, t);
        }
    }

    /// `ref.local.escape.fn-capture`: the closure `n` captures a local
    /// that holds a local reference, `self` of a `&self` method included,
    /// or a value of a type parameter not bounded by `'static`. A closure
    /// written for a bare `F < Fn(..)` parameter is scoped and carries
    /// those origins instead (`ref.generic.outlives.argument`).
    /// Each rejected local reports once, at the outermost closure that
    /// captures it, with the fix-its of `ref.local.escape.fn-capture.fix`.
    pub(crate) fn local_ref_captures(
        &mut self,
        mark: hd_tir::ir::SubMark,
        n: NodeRef<'_>,
        scoped: bool,
    ) {
        let pool = self.pool();
        for l in self.b.open_captures(mark) {
            if self.ref_captured.contains(&l) {
                continue;
            }
            let t = self.infer.resolve(pool, self.b.local_ty(l));
            if holds_local_ref(pool, t) {
                if scoped {
                    continue;
                }
                self.ref_captured.insert(l);
                self.log_undo(crate::trial::BodyUndo::RefCaptured(l));
                self.err(Code::LocalReferenceEscapes, n, &message(Escape::Capture));
                self.fn_capture_fixes(n, l, t);
            } else if pool.has_param(t) && !self.meets_static(t) {
                // `ref.generic.static.capture`: a capture of a type
                // parameter's value needs the parameter's `'static`,
                // except in a scoped closure, which may capture what may
                // hold a local reference as it may capture one
                // (`ref.generic.static.capture.scoped`).
                if scoped {
                    continue;
                }
                self.ref_captured.insert(l);
                self.log_undo(crate::trial::BodyUndo::RefCaptured(l));
                let msg = format!(
                    "{}, and `{}` may hold one; its type parameter needs the bound `'static`",
                    message(Escape::Capture),
                    self.show(t)
                );
                self.err(Code::LocalReferenceEscapes, n, &msg);
            }
        }
    }

    /// The fix-its for closure `n` capturing local `l` of type `t`: the
    /// callee's `fn(...)` parameter as `impl Fn(...)`, or `mut` and
    /// `impl FnMut(...)` for a `&mut` capture, when the callee is a
    /// function of this file (`ref.local.escape.fn-capture.fix-callee`),
    /// and a copy of a `&T` referent bound before the statement
    /// (`ref.local.escape.fn-capture.fix-copy`). On the error path only:
    /// one walk up from `n`, indexed name/layout queries, and the returned
    /// edit bytes. The source-name index is made once per module. Wrapping
    /// an inline enclosing suite visits only its edited code lines.
    fn fn_capture_fixes(&mut self, n: NodeRef<'_>, l: LocalId, t: Ty) {
        let src = self.cx.src;
        let TyData::Ref {
            counted: false,
            mutable,
            ..
        } = self.pool().get(t)
        else {
            return;
        };
        let point = |lo| hd_base::Span {
            file: src.file,
            lo,
            hi: lo,
        };
        if let Some(edits) = self.callee_fn_param(n, mutable, &point) {
            let word = if mutable { "FnMut" } else { "Fn" };
            let title = format!("take the callee's parameter as `impl {word}(...)`");
            let edits: Vec<_> = edits.iter().map(|(at, x)| (*at, x.as_str())).collect();
            (self.diags).add_fix(&title, hd_diag::FixSafety::Suggestion, &edits);
        }
        let name = self.cx.names.text(self.b.body().local_name[l.idx()]);
        let tree = &src.parse.tree;
        let statement = std::iter::successors(Some(n.index()), |&x| tree.parent(x)).find(|&x| {
            tree.parent(x)
                .is_some_and(|p| tree.kind(p) == SyntaxKind::Block)
        });
        if let (false, false, Some(x)) = (mutable, name == "self", statement)
            && let Some(edits) = self.capture_copy_edits(n, tree.node(x), l, name)
        {
            let title = format!("capture a copy of `*{name}`");
            let edits: Vec<_> = edits
                .iter()
                .map(|(at, text)| (*at, text.as_str()))
                .collect();
            self.diags
                .add_fix(&title, hd_diag::FixSafety::Suggestion, &edits);
        }
    }

    fn capture_fix_index(&self) -> &crate::capture_fixes::CaptureFixes {
        self.cx.traits_in_scope.capture_fixes.get_or_init(|| {
            Box::new(crate::capture_fixes::CaptureFixes::new(
                self.cx.src,
                self.cx.scope,
                self.cx.names,
            ))
        })
    }

    /// Keep the reference's name and type in the closure, but borrow an owned
    /// copy captured there. Lexical binding handles every use and shadowing;
    /// no per-capture body walk or type-directed source rewrite is needed.
    fn capture_copy_edits(
        &self,
        closure: NodeRef<'_>,
        statement: NodeRef<'_>,
        local: LocalId,
        name: &str,
    ) -> Option<Vec<(hd_base::Span, String)>> {
        let src = self.cx.src;
        let tree = &src.parse.tree;
        let index = self.capture_fix_index();
        let copy = index.copy_name(closure.index(), local);
        let name = if hd_syntax::keyword(name).is_some() {
            format!("`{name}`")
        } else {
            name.to_owned()
        };
        let body = if closure.kind() == SyntaxKind::Block {
            closure
        } else {
            Src::child(closure, SyntaxKind::Block)?
        };
        let first = src.span(body.children().next()?);
        let statement_span = src.span(statement);
        let tokens = &src.parse.tokens;
        let line = |at| {
            let row = tokens.line_of(at);
            (tokens.line_start[row], usize::from(tokens.line_indent[row]))
        };
        let (statement_line, statement_indent) = line(statement_span.lo);
        let inline_statement =
            statement_span.lo as usize - statement_line as usize > statement_indent;
        let delta = if inline_statement { 4 } else { 0 };
        let indent = " ".repeat(statement_indent + delta);
        let newline = src.parse.use_insertion(src.text).newline;
        let at = |lo, hi| hd_base::Span {
            file: src.file,
            lo,
            hi,
        };
        let mut edits = Vec::new();
        let binding = format!("{copy} := *{name}{newline}{indent}");
        if inline_statement {
            let block = tree.node(tree.parent(statement.index())?);
            let header = tree.node(tree.parent(block.index())?);
            let colon = src.token_span(header.direct_token(&src.parse.tokens, TokenKind::Colon)?);
            edits.push((
                at(colon.hi, statement_span.lo),
                format!("{newline}{indent}{binding}"),
            ));
            let from = tokens
                .line_start
                .partition_point(|&lo| lo <= statement_span.lo);
            let to = tokens
                .line_start
                .partition_point(|&lo| lo < statement_span.hi);
            edits.extend(
                (from..to)
                    // These bytes belong to a string value, not code layout.
                    .filter(|&row| {
                        tokens.line_flags[row].0 & hd_syntax::LineFlags::CONTINUES_STRING == 0
                    })
                    .map(|row| {
                        let lo = tokens.line_start[row];
                        (at(lo, lo), "    ".to_owned())
                    }),
            );
        } else {
            edits.push((at(statement_span.lo, statement_span.lo), binding));
        }
        let (body_line, body_indent) = line(first.lo);
        if first.lo as usize - body_line as usize == body_indent {
            let indent = " ".repeat(body_indent + delta);
            edits.push((
                at(first.lo, first.lo),
                format!("{name} := &{copy}{newline}{indent}"),
            ));
        } else {
            let header = if closure.kind() == SyntaxKind::Block {
                tree.node(tree.parent(closure.index())?)
            } else {
                closure
            };
            let colon = src.token_span(header.direct_token(&src.parse.tokens, TokenKind::Colon)?);
            let indent = " ".repeat((body_indent + delta + 4).max(statement_indent + delta + 4));
            edits.push((
                at(colon.hi, first.lo),
                format!("{newline}{indent}{name} := &{copy}{newline}{indent}"),
            ));
            let end = src.span(body).hi;
            let next = src.last(body).raw().checked_add(1).map(TokenIdx::from_raw);
            if let Some(next) = next
                && let Some(kind) = src.tkind(next)
                && matches!(
                    kind,
                    TokenKind::RParen
                        | TokenKind::RBracket
                        | TokenKind::RBrace
                        | TokenKind::Comma
                        | TokenKind::KwElse
                )
                && tokens.line_of(end) == tokens.line_of(src.token_span(next).lo)
            {
                let indent = if kind == TokenKind::KwElse && inline_statement {
                    statement_indent
                } else {
                    body_indent + delta
                };
                let indent = " ".repeat(indent);
                edits.push((
                    at(end, src.token_span(next).lo),
                    format!("{newline}{indent}"),
                ));
            }
        }
        Some(edits)
    }

    /// The edits that make the parameter that closure `n` is written for
    /// take `impl Fn(...)`, or `impl FnMut(...)` when `writes`: `n` is a
    /// positional argument or a trailing block of a call of a function
    /// declared at the top of this file, with a written `fn(...)` type
    /// there. A shadowed name uses a visible alias or a fresh import and
    /// the equivalent generic trait bound instead of callable sugar.
    fn callee_fn_param(
        &self,
        n: NodeRef<'_>,
        writes: bool,
        point: &dyn Fn(u32) -> hd_base::Span,
    ) -> Option<Vec<(hd_base::Span, String)>> {
        let (src, toks) = (self.cx.src, &self.cx.src.parse.tokens);
        let up = |x: NodeRef<'_>| {
            src.parse
                .tree
                .parent(x.index())
                .map(|p| src.parse.tree.node(p))
        };
        let parent = up(n)?;
        let (callee, j) = match parent.kind() {
            SyntaxKind::Argument => {
                let call = up(up(parent)?)?;
                let [callee, list] = (call.kind() == SyntaxKind::CallExpr).then(|| call.parts())?;
                let before = list.children().take_while(|c| c.index() != parent.index());
                (
                    callee,
                    before.filter(|c| c.kind() == SyntaxKind::Argument).count(),
                )
            }
            SyntaxKind::TrailingCallExpr => match parent.parts() {
                [head, _] if head.kind() == SyntaxKind::CallExpr => {
                    let [callee, list] = head.parts();
                    (callee, list.children().count())
                }
                [head, _] => (head, 0),
            },
            _ => return None,
        };
        // A local that shadows a function names no declaration here.
        if callee.kind() != SyntaxKind::NameExpr || self.find_local(self.sym_of(callee)).is_some() {
            return None;
        }
        let names = self.capture_fix_index();
        let (parameter, name) = names.parameter(self.sym_of(callee), j, writes)?;
        let spelling = self.cx.names.text(name.word);
        let word = if name.raw {
            std::borrow::Cow::Owned(format!("`{spelling}`"))
        } else {
            std::borrow::Cow::Borrowed(spelling)
        };
        let param = src.parse.tree.node(parameter);
        let ty = param
            .children()
            .find(|c| c.kind() == SyntaxKind::FunctionType)?;
        // A plain callable bound cannot preserve suspension or crossing
        // semantics. Keep the independent copy alternative in those cases.
        if ty.direct_token(toks, TokenKind::Bang).is_some()
            || Src::child(ty, SyntaxKind::MarkerBound).is_some()
        {
            return None;
        }
        let kw = ty.direct_token(toks, TokenKind::KwFn)?;
        let mut edits = if name.sugar {
            vec![(src.token_span(kw), format!("impl {word}"))]
        } else {
            let types: Vec<_> = ty
                .children()
                .filter(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow)
                .collect();
            let result = *types.last()?;
            let open = src.token_span(ty.direct_token(toks, TokenKind::LParen)?).lo;
            let close = src.token_span(ty.direct_token(toks, TokenKind::RParen)?).hi;
            let mut inputs = src.text[open as usize..close as usize].to_owned();
            // A single input needs a tuple comma; insert it before any
            // trailing comment, preserving the written type and its trivia.
            if types.len() == 2 && ty.direct_token(toks, TokenKind::Comma).is_none() {
                inputs.insert((src.span(types[0]).hi - open) as usize, ',');
            }
            let row =
                Src::child(ty, SyntaxKind::RequirementRow).map_or("$()", |row| src.node_text(row));
            let bound = format!("impl {}[{inputs}, {}, {row}]", word, src.node_text(result));
            vec![(src.span(ty), bound)]
        };
        // Calling an `FnMut` value needs a writable binding (`fn.trait.read-only`).
        if writes && param.direct_token(toks, TokenKind::KwMut).is_none() {
            edits.push((point(src.span(param).lo), "mut ".to_owned()));
        }
        if let Some(import) = name.import {
            let place = src.parse.use_insertion(src.text);
            let nl = place.newline;
            let line = if place.after_use {
                format!("{nl}{import}")
            } else {
                format!("{import}{nl}{nl}")
            };
            edits.push((point(place.at), line));
        }
        Some(edits)
    }

    /// Whether `t` meets `'static` (`ref.generic.static`); a goal that
    /// waits on inference meets it here.
    fn meets_static(&mut self, t: Ty) -> bool {
        let tref = hd_types::solver::TraitRef {
            trait_: self.cx.names.known.static_bound,
            self_ty: t,
            args: hd_types::TyList::EMPTY,
        };
        !matches!(self.solve(tref), Ok(hd_types::solver::Answer::Fails(_)))
    }

    /// The types the finished body inferred that keep a local reference
    /// (`ref.local.escape.trait-argument`): a value's, a local's, and a
    /// local function call's type arguments
    /// (`ref.generic.local.local-function`). A written type reported
    /// already ([`declarations`]), so a type the body or its signature
    /// writes is skipped, and so is each type inside one, as the trait
    /// value a written `*mut dyn Store[&Point]` coerces to. Body and local
    /// types report once per type; local function call arguments report at
    /// every call site.
    ///
    /// Cost: one visit per distinct type inside a written type that holds
    /// a reference, then one set lookup per value and local.
    pub(crate) fn check_local_ref_types(&mut self) {
        let mut local_calls = std::mem::take(&mut self.local_ref_call_targs);
        for (_, args, _) in &mut local_calls {
            for arg in args {
                *arg = self.zonk(*arg);
            }
        }
        let pool = self.pool();
        let mut declared: HashSet<Ty> = HashSet::default();
        let mut parts: Vec<Ty> = self.declared_tys.iter().copied().collect();
        while let Some(t) = parts.pop() {
            if pool.has_ref(t) && declared.insert(t) {
                pool.children(t, &mut parts);
            }
        }
        let mut seen: HashSet<(Ty, bool)> = HashSet::default();
        let mut memo = EscapeMemo::default();
        let mut found: Vec<(hd_base::NodeIdx, Escape)> = Vec::new();
        let body = self.b.body();
        // A type seen at the top may still report as a type argument.
        let mut look =
            |t: Ty, top_ok: bool, skip_declared: bool, dedup_ty: bool, at: hd_base::NodeIdx| {
                if at == hd_base::NodeIdx::NONE || pool.has_poison(t) || !pool.has_ref(t) {
                    return;
                }
                if (skip_declared && declared.contains(&t))
                    || (dedup_ty && !seen.insert((t, top_ok)))
                {
                    return;
                }
                let e = if top_ok || !is_local_ref(pool, t) {
                    escape_in(pool, t, top_ok, &mut memo)
                } else {
                    Some(Escape::TypeArgument)
                };
                if let Some(e) = e {
                    found.push((at, e));
                }
            };
        for i in 0..body.tags.len() {
            look(body.ty[i], true, true, true, body.syn[i]);
        }
        // A local function's type arguments, written or inferred
        // (`ref.generic.local.local-function`).
        for (at, args, _) in local_calls {
            for a in args {
                look(a, false, false, false, at);
            }
        }
        for (l, &t) in body.local_ty.iter().enumerate() {
            if body.local_flags[l] & hd_tir::ir::local_flags::PARAM != 0 {
                continue;
            }
            look(t, true, true, true, body.local_syn[l]);
        }
        // One report per source position: a call and its callee start
        // at the same place.
        let mut reported = self.bound_escapes.clone();
        for (at, e) in found {
            let node = self.cx.src.parse.tree.node(at);
            if !reported.insert(self.cx.src.span(node).lo) {
                continue;
            }
            self.err(Code::LocalReferenceEscapes, node, &message(e));
        }
    }
}
