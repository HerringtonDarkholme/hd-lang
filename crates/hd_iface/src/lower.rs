//! Use resolution and header lowering for one unit (resolution-and-
//! interfaces.md §4.9, §4.10 steps 1 to 4): item heads, use declarations
//! in every form, the export worklist with `pub use` chains, module scopes
//! with the prelude, and every header lowered to `hd_types`.
//!
//! The same code serves two modes. While `UnitIface(F)` runs, uses of
//! sibling modules resolve through F's own heads and a worklist. Once F's
//! interface is frozen, `ModulePrep` and `Body` resolve them through its
//! export index instead.

use hd_base::HashMap;
use hd_base::SliceSort as _;
use hd_types::AdtId;

use hd_base::{BuildProfile, DefId, PathId, Span, Symbol, TokenIdx};
use hd_diag::{Code, DiagBuf};

use hd_intern::PathKind;
use hd_syntax::{NodeRef, SyntaxKind, TokenKind, TypeForm};
use hd_types::{Inputs, ParamRef, RowId, RowParamRef, Ty, TyData, Types};

use crate::const_eval::ConstName;
use crate::generic_scope::Entry;
use crate::iface::{HeadKind, ImplKind, Item, ItemData, Lookup, Names};
use crate::known::KnownItems;
use crate::view::Src;

use crate::known::TEST_PRELUDE;
pub use crate::known::{PRELUDE, prelude_rows, runtime_module};
use crate::{Binding, BindingKind, ModuleScope};

/// A bare type in a row slot: preserve the name's exact dollar fix-it.
pub fn bare_in_row_slot(
    diags: &mut DiagBuf,
    src: &Src<'_>,
    n: NodeRef<'_>,
    owner: &str,
    position: usize,
) {
    let span = src.span(n);
    diags.error(
        Code::GenericKindMismatch,
        span,
        &format!(
            "argument {} of `{owner}` is a row parameter: write its row after `$`",
            position + 1,
        ),
    );
    if n.kind() == SyntaxKind::NamedType {
        let at = span.before();
        diags.add_fix(
            "write the row after `$`",
            hd_diag::FixSafety::Exact,
            &[(at, "$ ")],
        );
    }
}

/// Function-constructor inputs are a tuple or a tuple-bounded parameter.
/// Header parsing rules out inference variables; body annotations infer them.
pub fn inputs_tuple(pool: Types<'_>, t: Ty, bounded: impl FnOnce(Ty) -> bool) -> bool {
    match pool.get(t) {
        TyData::Adt(AdtId::Product { .. }, _) | TyData::Poison | TyData::Infer(_) => true,
        TyData::Param(_) => bounded(t),
        _ => false,
    }
}

/// The items of a file's `tests:` block (`grammar.tests.item-forms`).
pub fn tests_items<'t>(src: &Src<'t>) -> impl Iterator<Item = NodeRef<'t>> {
    src.items()
        .filter(|c| c.kind() == SyntaxKind::TestsBlock)
        .flat_map(hd_syntax::NodeRef::children)
        .filter(|b| b.kind() == SyntaxKind::Block)
        .flat_map(hd_syntax::NodeRef::children)
}

/// What a written name must denote at its position.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NameRole {
    Type,
    Referent,
    Trait,
}

/// The existing type-form lowering, with context-specific name, inference,
/// constraint and lifetime operations supplied by one closure. A child uses
/// `Ok(None)`; a completed form supplies its uninterned data; an error keeps
/// the caller's diagnostic sink and fix-it ordering.
pub fn ty_form<'t, E>(
    pool: Types<'_>,
    known: &KnownItems,
    src: Src<'_>,
    n: NodeRef<'t>,
    role: NameRole,
    mut lower: impl FnMut(
        NodeRef<'t>,
        NameRole,
        Result<Option<TyData>, (Code, String)>,
    ) -> Result<Ty, E>,
) -> Result<Ty, E> {
    fn first<'t, E>(
        n: NodeRef<'t>,
        role: NameRole,
        lower: &mut impl FnMut(
            NodeRef<'t>,
            NameRole,
            Result<Option<TyData>, (Code, String)>,
        ) -> Result<Ty, E>,
    ) -> Result<Ty, E> {
        n.children()
            .find(|c| c.kind().is_type())
            .map_or(Ok(Ty::VOID), |c| lower(c, role, Ok(None)))
    }
    let Some(form) = n.kind().type_form() else {
        return lower(n, role, Ok(None));
    };
    let data = match form {
        TypeForm::Named | TypeForm::Impl | TypeForm::Projection | TypeForm::Context => {
            return lower(n, role, Ok(None));
        }
        TypeForm::Optional => {
            let t = first(n, NameRole::Type, &mut lower)?;
            return Ok(pool.applied(known.option, t));
        }
        TypeForm::Union => {
            let members: Result<Vec<_>, E> = n
                .children()
                .filter(|c| c.kind().is_type())
                .map(|c| lower(c, NameRole::Type, Ok(None)))
                .collect();
            TyData::sum(pool.list(&members?))
        }
        TypeForm::Paren => return first(n, role, &mut lower),
        TypeForm::Rest => {
            let t = first(n, NameRole::Type, &mut lower)?;
            if !matches!(pool.get(t), TyData::Adt(AdtId::Declared(def), _) if def == known.list)
                && t != Ty::POISON
            {
                lower(
                    n,
                    role,
                    Err((
                        Code::TypeMismatch,
                        "a rest element's type must be a `List`".into(),
                    )),
                )?;
            }
            return Ok(t);
        }
        TypeForm::Tuple => {
            let mut elems = Vec::new();
            let mut rest = None;
            for c in n.children().filter(|c| c.kind().is_type()) {
                let t = lower(c, NameRole::Type, Ok(None))?;
                if c.kind() == SyntaxKind::RestType {
                    rest = Some(t);
                } else {
                    elems.push(t);
                }
            }
            let has_rest = rest.is_some();
            elems.extend(rest);
            TyData::Adt(AdtId::Product { rest: has_rest }, pool.list(&elems))
        }
        TypeForm::Dyn => {
            if role != NameRole::Referent {
                return lower(
                    n,
                    role,
                    Err((
                        Code::TraitUsedAsType,
                        "a trait value needs a reference type, `&dyn` or `&mut dyn`".into(),
                    )),
                );
            }
            let Some(c) = Src::child(n, SyntaxKind::NamedType) else {
                return Ok(Ty::POISON);
            };
            let t = lower(c, NameRole::Trait, Ok(None))?;
            if let TyData::TraitValue { def, .. } = pool.get(t)
                && let Some(name) = known.fn_trait_name(def)
            {
                return lower(
                    n,
                    role,
                    Err((
                        Code::InvalidDynType,
                        format!(
                            "`{name}` is a static-dispatch function trait and has no `dyn` form; use a `fn(...) -> ...` type for dynamic calls"
                        ),
                    )),
                );
            }
            pool.get(t)
        }
        TypeForm::Function => {
            let arrow = n
                .direct_token(&src.parse.tokens, TokenKind::Arrow)
                .map(TokenIdx::raw);
            let suspends = n.direct_token(&src.parse.tokens, TokenKind::Bang).is_some();
            let mut params = Vec::new();
            let mut result = Ty::VOID;
            let mut row = RowId::EMPTY;
            let mut inputs = Inputs::Fixed;
            let mut written = 0usize;
            for c in n.children().filter(|c| c.kind().is_type()) {
                let t = lower(c, NameRole::Type, Ok(None))?;
                if c.kind() == SyntaxKind::RequirementRow {
                    if let TyData::Row(r) = pool.get(t) {
                        row = r;
                    }
                } else if arrow.is_some_and(|a| src.first(c).raw() > a) {
                    result = t;
                } else {
                    // `fn.limit.parameters.error`: a function type has no
                    // more inputs than a function declares. The first past
                    // the limit is reported, and every one past it is left
                    // out of the type.
                    written += 1;
                    if written > hd_base::limits::FN_PARAMS as usize {
                        if written == hd_base::limits::FN_PARAMS as usize + 1 {
                            let msg = format!(
                                "this is input {written}, past the limit of {} value parameters",
                                hd_base::limits::FN_PARAMS,
                            );
                            lower(c, NameRole::Type, Err((Code::TooManyParameters, msg)))?;
                        }
                        continue;
                    }
                    inputs = if c.kind() == SyntaxKind::RestType {
                        Inputs::Rest
                    } else {
                        Inputs::Fixed
                    };
                    params.push(t);
                }
            }
            TyData::Fn {
                params: pool.list(&params),
                result,
                row,
                suspends,
                inputs,
                deps: hd_types::FnDeps::NONE,
            }
        }
        TypeForm::Ref => {
            let mutable = n
                .direct_token(&src.parse.tokens, TokenKind::KwMut)
                .is_some();
            let counted = n.direct_token(&src.parse.tokens, TokenKind::Star).is_some();
            let inner = first(n, NameRole::Referent, &mut lower)?;
            TyData::Ref {
                inner,
                mutable,
                counted,
            }
        }
    };
    lower(n, role, Ok(Some(data)))
}

/// Whether `name` is a prelude name (`module.prelude.no-shadow`).
#[must_use]
pub fn is_prelude_name(name: &str) -> bool {
    PRELUDE.iter().any(|(_, list)| list.contains(&name))
}

/// Whether `name` is a prelude name of test code only.
#[must_use]
pub fn is_test_prelude_name(name: &str) -> bool {
    TEST_PRELUDE.iter().any(|(_, list)| list.contains(&name))
}

/// The declaration that a prelude name of test code names
/// (`module.prelude.test-assertions`): an unbound registration or assertion in test code.
#[must_use]
pub fn test_prelude_item(names: &Names<'_>, name: &str) -> Option<DefId> {
    TEST_PRELUDE
        .iter()
        .find(|(_, list)| list.contains(&name))
        .map(|(module, _)| names.item(module, name))
}

/// One own item's head and its node.
#[derive(Clone, Copy)]
pub struct Head<'t> {
    pub name: Symbol,
    pub def: DefId,
    pub kind: HeadKind,
    pub node: NodeRef<'t>,
    pub public: bool,
    /// Where a block-local declaration is visible; `None` at the top level.
    pub local: Option<LocalSite<'t>>,
    /// For an item of a `tests:` block, or a local declaration inside one,
    /// the block: test code, which only the block sees
    /// (`names.tests.inside-only`).
    pub test: Option<NodeRef<'t>>,
}

/// A block-local declaration's place (`crates/hd_tir/DESIGN.md` "Local items
/// lift to hidden module items"): it is visible from its first byte to
/// the end of its enclosing suite (`names.local-type.name`,
/// `names.local-impl.extent`).
#[derive(Clone, Copy)]
pub struct LocalSite<'t> {
    pub lo: u32,
    pub hi: u32,
    /// The enclosing suite.
    pub suite: hd_base::NodeIdx,
    /// The top-level declaration or statement whose text holds it, which its anchors
    /// count from.
    pub top: NodeRef<'t>,
}

/// A block-local declaration as name lookup sees it, with no syntax.
#[derive(Clone, Copy, Debug)]
pub struct LocalItem {
    pub def: DefId,
    pub name: Symbol,
    pub kind: HeadKind,
    pub lo: u32,
    pub hi: u32,
    pub suite: hd_base::NodeIdx,
}

impl LocalItem {
    /// Whether byte `at` is in this declaration's extent.
    #[must_use]
    pub fn covers(&self, at: u32) -> bool {
        self.lo <= at && at < self.hi
    }
}

/// The block-local declarations among `heads`, indexed.
#[must_use]
pub fn local_items(heads: &[Head<'_>]) -> crate::Locals {
    crate::Locals::new(
        heads
            .iter()
            .filter_map(|h| {
                let l = h.local?;
                Some(LocalItem {
                    def: h.def,
                    name: h.name,
                    kind: h.kind,
                    lo: l.lo,
                    hi: l.hi,
                    suite: l.suite,
                })
            })
            .collect(),
    )
}

/// The stable segment of an impl: its header from `impl` to the colon,
/// spelled as `hd fmt` writes it (`impl[T] Show for Box[T]`). A message
/// that names the impl shows it as source does, and the segment does not
/// change with the header's whitespace.
fn impl_segment(src: &Src<'_>, n: NodeRef<'_>) -> String {
    let block = Src::child(n, SyntaxKind::Block);
    let stop = block.map(|b| src.first(b).raw());
    // Each header token with the kind of the node that holds it, which
    // tells a prefix `&` or `?` from a binary one.
    let mut toks: Vec<(TokenIdx, SyntaxKind)> = std::iter::once(n)
        .chain(n.descendants())
        // The body follows the header in preorder; its nodes are never read.
        .take_while(|d| block.is_none_or(|b| d.index().raw() < b.index().raw()))
        .flat_map(|d| d.direct_tokens().map(move |t| (t, d.kind())))
        .filter(|(t, _)| stop.is_none_or(|s| t.raw() < s))
        .collect();
    toks.sort_stable_by_key(|(t, _)| t.raw());
    let start = toks
        .iter()
        .position(|(t, _)| src.tkind(*t) == Some(TokenKind::KwImpl))
        .unwrap_or(toks.len());
    let mut toks = &toks[start..];
    while let [rest @ .., (t, _)] = toks
        && src.tkind(*t) == Some(TokenKind::Colon)
    {
        toks = rest;
    }
    let mut out = String::new();
    let mut prev: Option<(TokenKind, SyntaxKind)> = None;
    for &(t, holder) in toks {
        let Some(kind) = src.tkind(t) else {
            continue;
        };
        if prev.is_some_and(|p| spaced(p, (kind, holder))) {
            out.push(' ');
        }
        out.push_str(src.text(t));
        prev = Some((kind, holder));
    }
    out
}

/// Whether `hd fmt` puts a space between two header tokens of an impl,
/// each given with the kind of the node that holds it.
fn spaced(
    (prev, prev_holder): (TokenKind, SyntaxKind),
    (next, next_holder): (TokenKind, SyntaxKind),
) -> bool {
    use SyntaxKind as S;
    use TokenKind as T;
    if matches!(
        next,
        T::RParen | T::RBracket | T::Comma | T::Dot | T::ColonColon
    ) || matches!(prev, T::LParen | T::LBracket | T::Dot | T::ColonColon)
    {
        return false;
    }
    // A postfix `?`: `T?`.
    if next == T::Question && next_holder == S::OptionalType {
        return false;
    }
    // A prefix: a reference's `&` or `*`, a variance
    // mark, a negative impl's `!`, or a unary operator in a const
    // argument. A row's `$` is spaced, as in `impl[$ R]`.
    let prefix = match prev {
        T::Amp | T::Star => prev_holder == S::RefType,
        T::Plus | T::Minus => matches!(prev_holder, S::GenericParameter | S::UnaryExpr),
        T::Bang | T::Tilde => matches!(prev_holder, S::ImplDecl | S::UnaryExpr),
        _ => false,
    };
    // An argument or parameter list after what it applies to: `Box[T]`,
    // `impl[T]`, `fn(T)`, `Fn()`.
    let applied = matches!(next, T::LBracket | T::LParen)
        && matches!(
            prev,
            T::Ident | T::RawIdent | T::KwSelfType | T::KwImpl | T::KwFn
        );
    !prefix && !applied
}

/// The head kind of a declaration node.
fn decl_kind(src: &Src<'_>, n: NodeRef<'_>) -> Option<HeadKind> {
    Some(match n.kind() {
        SyntaxKind::FnDecl => HeadKind::Fn,
        SyntaxKind::StructDecl => HeadKind::Struct,
        SyntaxKind::EnumDecl => HeadKind::Enum,
        SyntaxKind::TraitDecl => HeadKind::Trait,
        SyntaxKind::TypeDecl if n.direct_token(&src.parse.tokens, TokenKind::Eq).is_some() => {
            HeadKind::Alias
        }
        SyntaxKind::TypeDecl => HeadKind::Newtype,
        SyntaxKind::ImplDecl => HeadKind::Impl,
        SyntaxKind::LetStmt if src.is_pub(n) => HeadKind::Binding,
        _ => return None,
    })
}

/// The span of a declaration's name, else of the whole declaration.
#[must_use]
pub fn head_name_span(src: &Src<'_>, h: &Head<'_>) -> Span {
    h.node
        .name(&src.parse.tokens)
        .map_or_else(|| src.span(h.node), |t| src.token_span(t))
}

/// Heads of the module's own items: the top-level ones, each followed by
/// the block-local declarations of its bodies (`crates/hd_tir/DESIGN.md` "Local
/// items lift to hidden module items"). With `tests`, as test code is
/// checked, the items of its `tests:` block follow (`names.tests.module-items`).
#[must_use]
pub fn heads<'t>(names: &Names<'_>, src: &Src<'t>, module: &str, tests: bool) -> Vec<Head<'t>> {
    let mut out = Vec::new();
    let mut impl_names: HashMap<String, u32> = HashMap::default();
    // A top-level item whose source holds a parse diagnostic has no
    // head: no check reads it, and its name is poison (`broken_names`).
    let top = src.items().map(|n| (n, None));
    let in_tests = tests
        .then_some(src)
        .into_iter()
        .flat_map(Src::items)
        .filter(|c| c.kind() == SyntaxKind::TestsBlock)
        .flat_map(|b| {
            Src::child(b, SyntaxKind::Block)
                .into_iter()
                .flat_map(hd_syntax::NodeRef::children)
                .map(move |n| (n, Some(b)))
        });
    // Resolve the dotted path once, at its first use. An empty module
    // or one with only skipped declarations still interns nothing here.
    let module = std::cell::LazyCell::new(|| names.module(module));
    for (n, holder) in top.chain(in_tests) {
        let Some(kind) = decl_kind(src, n) else {
            // The tests block is visited through `in_tests`, so its module
            // declarations stay distinct from registration callbacks' locals.
            if n.kind() != SyntaxKind::TestsBlock {
                let owner = DefId::from_raw(module.raw());
                local_heads(
                    names,
                    src,
                    (owner, n),
                    (holder.unwrap_or(n), holder),
                    &mut out,
                );
            }
            continue;
        };
        let h = if kind == HeadKind::Impl {
            let mut seg = impl_segment(src, n);
            let count = impl_names.entry(seg.clone()).or_insert(0);
            *count += 1;
            if *count > 1 {
                seg = format!("{seg} #{count}");
            }
            let def = DefId::from_raw(names.paths.intern(*module, PathKind::Impl, &seg).raw());
            Head {
                name: names.syms.intern(&seg),
                def,
                kind: HeadKind::Impl,
                node: n,
                public: true,
                local: None,
                test: holder,
            }
        } else {
            // A public binding's name is its pattern's, which the parser
            // builds as one name (`module.vis.pub.binding.one-name`).
            let name_node = match kind {
                HeadKind::Binding => n.undecorated().next().unwrap_or(n),
                _ => n,
            };
            let t = name_node.name_part(&src.parse.tokens);
            let text = src.text(t);
            Head {
                name: src.symbol(t, names.syms),
                def: DefId::from_raw(names.paths.intern(*module, PathKind::Item, text).raw()),
                kind,
                node: n,
                public: src.is_pub(n),
                local: None,
                test: holder,
            }
        };
        out.push(h);
        item_local_heads(names, src, h, (holder.unwrap_or(n), holder), &mut out);
    }
    out
}

/// The executable source of one item: function bodies and defaults, or
/// data-field defaults and enum shared-constructor arguments.
fn item_local_heads<'t>(
    names: &Names<'_>,
    src: &Src<'t>,
    h: Head<'t>,
    top: (NodeRef<'t>, Option<NodeRef<'t>>),
    out: &mut Vec<Head<'t>>,
) {
    if h.kind == HeadKind::Binding {
        // A public binding's statement holds its local declarations as
        // any top-level statement does: under the module.
        let owner = DefId::from_raw(names.paths.parent(PathId::from_raw(h.def.raw())).raw());
        local_heads(names, src, (owner, h.node), top, out);
    } else if matches!(
        h.kind,
        HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype | HeadKind::Alias
    ) {
        local_heads(names, src, (h.def, h.node), top, out);
    } else {
        for (owner, f) in body_nodes(names, src, &[h]) {
            local_heads(names, src, (owner, f), top, out);
        }
    }
}

/// The block-local type, trait and impl declarations of the body of
/// function `f`, in source order, each followed by those of its own
/// method bodies. A declaration's path is a child of its scope
/// ([`Names::local_scope`]), numbered by its place among the body's local
/// declarations (Q-R23.1). Local functions are closures, not items.
fn local_heads<'t>(
    names: &Names<'_>,
    src: &Src<'t>,
    (owner, f): (DefId, NodeRef<'t>),
    (top, holder): (NodeRef<'t>, Option<NodeRef<'t>>),
    out: &mut Vec<Head<'t>>,
) {
    let mut found = Vec::new();
    local_decls(f, &mut found);
    for (i, (n, suite)) in found.into_iter().enumerate() {
        let Some(kind) = decl_kind(src, n) else {
            continue;
        };
        // A local derivation block with no trait is an error of its own
        // (`annot.no-trait.local`), never an impl.
        if kind == HeadKind::Impl && traitless_block(src, n) {
            continue;
        }
        // Module-level executable roots share a namespace, so their
        // declaration node distinguishes same-named locals in different
        // statements. No scope path is interned for a root with no locals.
        let index = if matches!(
            names.paths.kind(hd_base::PathId::from_raw(owner.raw())),
            PathKind::Package | PathKind::Module
        ) {
            n.index().idx()
        } else {
            i
        };
        let scope = names.local_scope(owner, index);
        let (name, def) = if kind == HeadKind::Impl {
            let seg = impl_segment(src, n);
            (
                names.syms.intern(&seg),
                names.member(scope, PathKind::Impl, &seg),
            )
        } else {
            let t = n.name_part(&src.parse.tokens);
            let text = src.text(t);
            (
                src.symbol(t, names.syms),
                names.member(scope, PathKind::Item, text),
            )
        };
        let h = Head {
            name,
            def,
            kind,
            node: n,
            public: false,
            local: Some(LocalSite {
                lo: src.span(n).lo,
                hi: src.span(suite).hi,
                suite: suite.index(),
                top,
            }),
            test: holder,
        };
        out.push(h);
        item_local_heads(names, src, h, (top, holder), out);
    }
}

/// The type, const and row parameters, and the `Self`, of a module's
/// declarations, by name, with the bytes each declaration encloses
/// (#1877). The checker asks it, for a name that reached nothing, whether
/// a declaration around the use declares it: a body that cannot see one
/// is a local impl's that does not take it (`names.local-type.refs.impl`).
/// Built by one walk of the module's tree, on the first such name; each
/// question is then one hash probe and one binary search.
pub struct EnclosingParams {
    by_name: HashMap<Box<str>, crate::Innermost>,
}

impl EnclosingParams {
    #[must_use]
    pub fn new<'s>(src: &Src<'s>) -> Self {
        let mut extents: HashMap<&'s str, Vec<(usize, u32, u32)>> = HashMap::default();
        let mut add = |name: &'s str, lo: u32, hi: u32| {
            crate::work::enclosing_names(1);
            let list = extents.entry(name).or_default();
            list.push((list.len(), lo, hi));
        };
        for n in src.root().descendants() {
            if decl_kind(src, n).is_none() {
                continue;
            }
            // A use at a declaration's first byte is outside it.
            let span = src.span(n);
            let (lo, hi) = (span.lo.saturating_add(1), span.hi);
            if matches!(n.kind(), SyntaxKind::ImplDecl | SyntaxKind::TraitDecl) {
                add("Self", lo, hi);
            }
            if let Some(gl) = Src::child(n, SyntaxKind::GenericParameterList) {
                for t in parameter_names(src, &[gl.index()]) {
                    add(src.text(t), lo, hi);
                }
            }
        }
        let by_name = extents
            .into_iter()
            .map(|(name, list)| (Box::from(name), crate::Innermost::new(&list)))
            .collect();
        EnclosingParams { by_name }
    }

    /// Whether `name` is a type, const or row parameter, or the `Self`, of
    /// a declaration around byte `at`.
    #[must_use]
    pub fn holds(&self, name: &str, at: u32) -> bool {
        crate::work::enclosing_names(1);
        self.by_name.get(name).is_some_and(|m| m.at(at).is_some())
    }
}

/// The name tokens of the parameters of the generic lists `lists`.
fn parameter_names<'s>(
    src: &'s Src<'_>,
    lists: &'s [hd_base::NodeIdx],
) -> impl Iterator<Item = hd_base::TokenIdx> + 's {
    lists
        .iter()
        .flat_map(|&gl| src.parse.tree.node(gl).children())
        .filter_map(|g| g.name(&src.parse.tokens))
}

/// The local declarations under `n` with their suites, outside nested
/// local declarations (whose methods are bodies of their own). A local
/// function and a closure belong to the enclosing body.
fn local_decls<'t>(n: NodeRef<'t>, out: &mut Vec<(NodeRef<'t>, NodeRef<'t>)>) {
    for c in n.children() {
        let decl = matches!(
            c.kind(),
            SyntaxKind::StructDecl
                | SyntaxKind::EnumDecl
                | SyntaxKind::TraitDecl
                | SyntaxKind::TypeDecl
                | SyntaxKind::ImplDecl
        );
        if decl && n.kind() == SyntaxKind::Block {
            out.push((c, n));
        } else {
            local_decls(c, out);
        }
    }
}

/// The kind of every item a scope can name.
pub type Kinds = HashMap<DefId, HeadKind>;

/// One module's result: all its items (private ones included), its scope
/// and the kinds of the names the scope binds.
pub struct ModOut {
    pub items: Vec<Item>,
    pub scope: ModuleScope,
    /// With [`ModIn::tests`], the scope inside its `tests:` block: the
    /// module's scope with the block's uses and items nested in it
    /// (`names.tests.sees-module`, `names.tests.shadow`).
    pub tests: Option<ModuleScope>,
    /// The diagnostics of its `tests:` block's uses and item headers,
    /// which no unit interface reports.
    pub test_diags: DiagBuf,
    pub kinds: Kinds,
    /// Declaration-relative positions of the items (`anchor`).
    pub anchors: crate::anchor::Anchors,
    /// Resolved always-inline attributes, including private methods.
    pub inline_sites: HashMap<DefId, Span>,
    /// The syntax nodes of the module's derivation blocks.
    pub blocks: Vec<hd_base::NodeIdx>,
    /// Each declaration a written type or trait in its headers names, at
    /// that name, in source order: what the `deprecated` lint reads of
    /// headers.
    pub uses: Vec<crate::facts::WrittenUse>,
    /// Each declaration a `use` line imports, at its written name, in
    /// source order; empty unless [`ModIn::imports`].
    pub imports: Vec<crate::facts::WrittenUse>,
}

impl Entry for (Symbol, RowParamRef) {
    fn name(&self) -> Symbol {
        self.0
    }
}

impl Entry for (Symbol, ParamRef, Ty, Span) {
    fn name(&self) -> Symbol {
        self.0
    }
}

impl Entry for (Symbol, Span) {
    fn name(&self) -> Symbol {
        self.0
    }
}

impl Entry for Symbol {
    fn name(&self) -> Symbol {
        *self
    }
}

/// Whether a syntax node is `impl X by Structure`, a derivation block with
/// no trait (`annot.no-trait.form`).
#[must_use]
pub fn traitless_block(src: &Src<'_>, n: NodeRef<'_>) -> bool {
    if n.kind() != SyntaxKind::ImplDecl || n.children().filter(|c| c.kind().is_type()).count() != 1
    {
        return false;
    }
    let words: Vec<&str> = n.direct_tokens().map(|t| src.text(t)).collect();
    words
        .iter()
        .position(|w| *w == "by")
        .and_then(|i| words.get(i + 1))
        .is_some_and(|w| *w == "Structure")
}

/// Whether `a` and `b` are declared in the same module, where all the
/// modules of `session` count as one: for a REPL input, the input itself,
/// `src/lib.hd` and the earlier inputs ([`SessionScope::modules`]). Empty
/// for a program and any other module.
fn same_module(names: &Names<'_>, session: &[PathId], a: DefId, b: DefId) -> bool {
    let (x, y) = (names.module_node(a), names.module_node(b));
    x == y || (session.contains(&x) && session.contains(&y))
}

/// One module's impls by the type they target, built once per module so
/// the per-item checks look them up instead of scanning its items (#118). Lists keep item order, so every report keeps its
/// order.
pub(crate) struct ItemIndex {
    by_target: HashMap<DefId, Vec<usize>>,
}

impl ItemIndex {
    pub(crate) fn new(names: &Names<'_>, items: &[Item]) -> Self {
        let mut by_target: HashMap<DefId, Vec<usize>> = HashMap::default();
        for (i, it) in items.iter().enumerate() {
            if let ItemData::Impl { self_ty, .. } = &it.data
                && let Some((def, _)) = names.pool.adt(*self_ty)
            {
                by_target.entry(def).or_default().push(i);
            }
        }
        ItemIndex { by_target }
    }

    /// The impls whose target is the struct or enum `d`, in item order.
    pub(crate) fn impls_for<'a>(
        &self,
        items: &'a [Item],
        d: DefId,
    ) -> impl Iterator<Item = &'a Item> {
        self.by_target
            .get(&d)
            .into_iter()
            .flatten()
            .filter_map(|&i| items.get(i))
    }
}

/// Why a derivation block is rejected, if it is: it is declared outside the
/// module of its target (`annot.block.module`, `annot.no-trait.module`),
/// targets a newtype (`annot.block.newtype.error`) or, with no trait, any
/// target but a struct or enum with an unbounded header
/// (`annot.no-trait.target`, `annot.no-trait.generic.error`). `items` are
/// the items of the block's module; a target in another module of `session`
/// is not among them and goes unchecked here. Rejected blocks stay out of
/// the derivation checks.
#[must_use]
pub fn misplaced_block(
    names: &Names<'_>,
    session: &[PathId],
    lookup: &Lookup<'_>,
    it: &Item,
) -> Option<&'static str> {
    misplaced_block_in(
        names,
        session,
        &|d| lookup.own.get(*lookup.own_index.get(&d)?),
        it,
    )
}

/// `misplaced_block`, with `item` finding an item of `module` by `DefId`.
fn misplaced_block_in<'a>(
    names: &Names<'_>,
    session: &[PathId],
    item: &dyn Fn(DefId) -> Option<&'a Item>,
    it: &Item,
) -> Option<&'static str> {
    let pool = names.pool;
    let ItemData::Impl {
        trait_,
        self_ty,
        by,
        ..
    } = &it.data
    else {
        return None;
    };
    let traitless = *trait_ == DefId::NONE && by.is_some_and(|b| names.text(b) == "Structure");
    if !derivation_block(names, it) {
        return None;
    }
    let Some((def, args)) = pool.adt(*self_ty) else {
        return traitless.then_some("a derivation block with no trait targets a data type or enum");
    };
    if !same_module(names, session, it.def, def) {
        return Some("a derivation block belongs in the module that declares its target");
    }
    let target = item(def)?;
    match &target.data {
        ItemData::Newtype(..) => {
            return Some("a derivation block cannot target a newtype; derive it with `@derive`");
        }
        ItemData::Struct(_, _) | ItemData::Enum { .. } => {}
        _ if traitless => {
            return Some("a derivation block with no trait targets a data type or enum");
        }
        _ => {}
    }
    if traitless {
        let own = pool.list_items(args);
        let plain = it.generics.len() == target.generics.len()
            && own.len() == it.generics.len()
            && it.generics.iter().enumerate().all(|(i, g)| {
                let index = u16::try_from(i).unwrap_or(u16::MAX);
                g.bound.is_none()
                    && g.bounds.iter().all(|b| {
                        pool.trait_value(*b)
                            .is_some_and(|(d, _)| d == names.known.copy)
                    })
                    && g.default.is_none()
                    && own.get(i).is_some_and(|a| {
                        if g.row {
                            let TyData::Row(row) = pool.get(*a) else {
                                return false;
                            };
                            let row = pool.row_data(row);
                            row.keys.is_empty()
                                && row.params
                                    == [RowParamRef {
                                        owner: it.def,
                                        index,
                                    }]
                        } else {
                            pool.get(*a)
                                == TyData::Param(ParamRef {
                                    owner: it.def,
                                    index,
                                })
                        }
                    })
            });
        if !plain {
            return Some(
                "a derivation block with no trait declares the target's own parameters, without bounds",
            );
        }
    }
    None
}

/// One decorator line as its name and its argument texts (`@derive(Eq, Hash)`
/// gives `derive` and `Eq`, `Hash`). `None` for a form with no name.
fn decorator_line(src: &Src<'_>, d: NodeRef<'_>) -> Option<(String, Vec<String>)> {
    let e = d.children().next()?;
    let (name_node, args) = match e.kind() {
        SyntaxKind::CallExpr => (e.children().next(), Src::child(e, SyntaxKind::ArgumentList)),
        _ => (Some(e), None),
    };
    let name = name_node.and_then(|x| src.first_ident(x))?;
    let mut list = Vec::new();
    for a in args.iter().flat_map(|l| l.children()) {
        let text: String = src.tokens(a).map(|t| src.text(t)).collect();
        list.push(text.trim_matches('"').to_owned());
    }
    Some((src.text(name).to_owned(), list))
}

/// The build profile named by a valid `@cfg` line on `node`.
/// A malformed line is left to decorator checking and is not a profile.
#[must_use]
pub fn cfg_profile(src: &Src<'_>, node: NodeRef<'_>) -> Option<BuildProfile> {
    let mut found = None;
    for d in node
        .children()
        .filter(|c| c.kind() == SyntaxKind::Decorator)
    {
        let Some((name, args)) = decorator_line(src, d) else {
            continue;
        };
        if name != "cfg" {
            continue;
        }
        let profile = match args.as_slice() {
            [arg] if arg == ".Debug" => BuildProfile::Checked,
            [arg] if arg == ".Release" => BuildProfile::Release,
            _ => return None,
        };
        if found.replace(profile).is_some() {
            return None;
        }
    }
    found
}

/// Whether `Structure` in `scope` names `std.meta.Structure`
/// (`annot.block.structure-use`).
#[must_use]
pub fn names_std_structure(names: &Names<'_>, scope: &ModuleScope) -> bool {
    matches!(
        scope.lookup(names.syms.intern("Structure")),
        Some(Binding {
            kind: BindingKind::Item,
            value,
        }) if DefId::from_raw(value) == names.known.structure
    )
}

/// The derivation template of `trait_` (`annot.template.form`), among a
/// module's own items, then the interfaces it sees. A misplaced template
/// is never lowered (`annot.template.module`), so it derives nothing.
#[must_use]
pub fn template_of(lookup: &Lookup<'_>, trait_: DefId) -> Option<DefId> {
    lookup.template_of(trait_)
}

/// The `@derive` line of `ty`'s declaration that names `trait_`, if one
/// resolves: its span, for `underivable-trait` (`annot.derive.other`,
/// `annot.derive.error-trait`).
#[must_use]
pub fn derive_span<'h, 't: 'h>(
    names: &Names<'_>,
    scope: &ModuleScope,
    src: &Src<'_>,
    heads_of_ty: impl IntoIterator<Item = &'h Head<'t>>,
    trait_: DefId,
) -> Option<Span> {
    for h in heads_of_ty {
        for d in h
            .node
            .children()
            .filter(|c| c.kind() == SyntaxKind::Decorator)
        {
            let Some((name, args)) = decorator_line(src, d) else {
                continue;
            };
            if name != "derive" {
                continue;
            }
            for a in args {
                let resolved = match scope.lookup(names.syms.intern(&a)) {
                    Some(Binding {
                        kind: BindingKind::Item,
                        value,
                    }) => DefId::from_raw(value),
                    _ => continue,
                };
                if resolved == trait_ {
                    return Some(src.span(d));
                }
            }
        }
    }
    None
}

/// Whether an impl item is a derivation block: `by Structure` on a trait, or
/// with no trait (`annot.no-trait.form`). This is the one test for a block.
pub(crate) fn derivation_block(names: &Names<'_>, it: &Item) -> bool {
    let ItemData::Impl {
        trait_, kind, by, ..
    } = &it.data
    else {
        return false;
    };
    let traitless = *trait_ == DefId::NONE && by.is_some_and(|b| names.text(b) == "Structure");
    traitless || *kind == ImplKind::Derivation
}

/// The codes a `use` that names nothing reports while module scopes are
/// built: [`use_diags`]' codes, which `build_unit` leaves out.
/// `re-export-loop` is not one: it depends only on the unit's own
/// source, and its interface reports it once per loop.
pub const USE_CODES: [Code; 6] = [
    Code::UnknownImport,
    Code::PrivateImport,
    Code::UnknownModule,
    Code::AmbiguousImport,
    Code::TestOnlyUse,
    Code::CyclicTestDependency,
];

/// A module's top-level bindings by name: each name a root statement
/// `name := e` binds, a chain `a := b := e` binding each name to `e`, with
/// its initializer. When two statements bind one name, the first one's.
/// A named constant reads its initializer here (`types.generic.const.argument`).
/// Built once per module, so a read is one hash lookup (#1673).
/// Cost: one pass over the module's root statements.
///
/// It also keeps what const evaluation read of each named constant, so
/// the module's arguments and initializers together read each once.
#[derive(Debug, Default)]
pub struct TopBindings(
    HashMap<Box<str>, hd_base::NodeIdx>,
    std::sync::Mutex<crate::const_eval::ConstRead>,
);

impl TopBindings {
    /// What was read of the module's named constants.
    pub(crate) fn read(&self) -> std::sync::MutexGuard<'_, crate::const_eval::ConstRead> {
        self.1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The index of `src`'s root statements.
    #[must_use]
    pub fn of(src: &Src<'_>) -> Self {
        let mut by_name: HashMap<Box<str>, hd_base::NodeIdx> = HashMap::default();
        let mut names = Vec::new();
        for stmt in src.items() {
            if stmt.kind() != SyntaxKind::ExprStmt {
                continue;
            }
            let mut node = stmt
                .children()
                .next()
                .filter(|b| b.kind() == SyntaxKind::BindingExpr);
            names.clear();
            while let Some(b) = node {
                let (Some(pattern), Some(rhs)) = (b.children().next(), b.children().last()) else {
                    break;
                };
                if pattern.kind() == SyntaxKind::BindingPattern {
                    let mut toks = src.tokens(pattern);
                    if let (Some(t), None) = (toks.next(), toks.next()) {
                        names.push(src.text(t));
                    }
                }
                if rhs.kind() != SyntaxKind::BindingExpr {
                    for name in names.drain(..) {
                        by_name.entry(name.into()).or_insert(rhs.index());
                    }
                    break;
                }
                node = Some(rhs);
            }
        }
        Self(by_name, std::sync::Mutex::default())
    }

    /// The binding `name` reaches in `src`, the module this index is of.
    #[must_use]
    pub fn get<'a>(&self, src: &Src<'a>, name: &str) -> Option<ConstName<'a>> {
        self.0.get(name).map(|&init| ConstName::Binding {
            src: *src,
            init: src.parse.tree.node(init),
        })
    }
}

/// The function nodes with bodies, by item: own functions and the methods
/// of impls.
#[must_use]
pub fn body_nodes<'t>(
    names: &Names<'_>,
    src: &Src<'t>,
    heads: &[Head<'t>],
) -> Vec<(DefId, NodeRef<'t>)> {
    let mut out = Vec::new();
    for h in heads {
        match h.kind {
            HeadKind::Fn => out.push((h.def, h.node)),
            // An impl's methods, and a trait's default method bodies.
            // A block with no trait declares no members.
            HeadKind::Impl if traitless_block(src, h.node) => {}
            HeadKind::Impl | HeadKind::Trait => {
                for f in Src::child(h.node, SyntaxKind::Block)
                    .iter()
                    .flat_map(|b| b.children())
                {
                    if f.kind() == SyntaxKind::FnDecl
                        && let Some(t) = f.name(&src.parse.tokens)
                    {
                        out.push((names.member(h.def, PathKind::Member, src.text(t)), f));
                    }
                }
            }
            // A type declaration has no body; a public binding's value
            // is its module's init statement.
            HeadKind::Struct
            | HeadKind::Enum
            | HeadKind::Alias
            | HeadKind::Newtype
            | HeadKind::Binding => {}
        }
    }
    out
}

#[cfg(test)]
mod top_binding_tests {
    use super::{Src, TopBindings};
    use crate::const_eval::ConstName;
    use std::fmt::Write as _;

    fn init_text<'a>(src: &Src<'a>, index: &TopBindings, name: &str) -> Option<&'a str> {
        match index.get(src, name)? {
            ConstName::Binding { src, init } => Some(src.text(src.first(init))),
            _ => None,
        }
    }

    /// #1673: the index is built once per module, and a read is one hash
    /// lookup, at any position in a module of thousands of statements.
    #[test]
    fn a_module_of_thousands_of_bindings_is_indexed_once() {
        let mut text = String::new();
        for i in 0..4000 {
            let _ = writeln!(text, "N{i} := {i}");
        }
        text.push_str("A := B := 7\nN0 := 9\nfn f() -> i32: +1\n");
        let parsed = hd_testkit::parse(text.as_bytes());
        assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
        let src = Src {
            parse: &parsed,
            text: &text,
            file: hd_base::FileId::from_raw(0),
        };
        let index = TopBindings::of(&src);
        assert_eq!(index.0.len(), 4002);
        assert_eq!(init_text(&src, &index, "N3999"), Some("3999"));
        assert_eq!(init_text(&src, &index, "N2000"), Some("2000"));
        // A chain binds each name to its last initializer; the first
        // statement binding a name is the one read.
        assert_eq!(init_text(&src, &index, "A"), Some("7"));
        assert_eq!(init_text(&src, &index, "B"), Some("7"));
        assert_eq!(init_text(&src, &index, "N0"), Some("0"));
        assert!(index.get(&src, "f").is_none());
    }
}
