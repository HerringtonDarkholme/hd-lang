//! Use resolution and header lowering for one unit (resolution-and-
//! interfaces.md §4.9, §4.10 steps 1 to 4): item heads, use declarations
//! in every form, the export worklist with `pub use` chains, module scopes
//! with the prelude, and every header lowered to `hd_types`.
//!
//! The same code serves two modes. While `UnitIface(F)` runs, uses of
//! sibling modules resolve through F's own heads and a worklist. Once F's
//! interface is frozen, `ModulePrep` and `Body` resolve them through its
//! export index instead.

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::AdtId;
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::Arc;

use hd_base::{BuildProfile, DefId, PathId, Span, Symbol, TokenIdx};
use hd_diag::{Code, DiagBuf};

use hd_intern::PathKind;
use hd_project::{UseRootError, UseRoots};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind, TypeForm};
use hd_types::{
    Inputs, InternPool, ParamRef, Prim, RowData, RowId, RowParamRef, Ty, TyData, TyList, Types,
};

use crate::const_eval::{ConstArg, ConstName};
use crate::generic_scope::{Entry, Scoped};
use crate::iface::{
    CallAttrs, Export, Field, FnAttrs, FnSig, Generic, HeadKind, ImplKind, Item, ItemData, Lookup,
    Names, ResultPath, TraitData, UnitIface, Variant, fill_trait_args, fill_type_args, show_ty,
};
use crate::known::KnownItems;
use crate::variance::{self, Seen};
use crate::view::Src;

mod decls;
mod decorators;
use crate::known::TEST_PRELUDE;
pub use crate::known::{PRELUDE, prelude_rows, runtime_module};
use crate::{Binding, BindingKind, ModuleScope, Origin};

/// The written generic slot's row kind, or none past the declaration.
#[must_use]
pub fn row_slot(generics: &[Generic], position: usize) -> Option<bool> {
    generics
        .iter()
        .filter(|g| !g.lifetime && !g.outer)
        .nth(position)
        .map(|g| g.row)
}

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
        let at = Span {
            hi: span.lo,
            ..span
        };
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
            for c in n.children().filter(|c| c.kind().is_type()) {
                let t = lower(c, NameRole::Type, Ok(None))?;
                if c.kind() == SyntaxKind::RequirementRow {
                    if let TyData::Row(r) = pool.get(t) {
                        row = r;
                    }
                } else if arrow.is_some_and(|a| src.first(c).raw() > a) {
                    result = t;
                } else {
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

/// The outside of one unit: which unit holds a module, and the frozen
/// interfaces of other units.
pub trait World {
    fn module_unit(&self, module: &str) -> Option<u32>;
    /// Dotted text already owned by the world, when it indexes module nodes.
    fn module_path_node(&self, _module: PathId) -> Option<&str> {
        None
    }
    /// A known module's unit without rendering a dotted path. Small worlds
    /// may keep the text-only implementation; the project driver indexes nodes.
    fn module_unit_node(&self, names: &Names<'_>, module: PathId) -> Option<u32> {
        if let Some(text) = self.module_path_node(module) {
            self.module_unit(text)
        } else {
            self.module_unit(&names.module_text(module))
        }
    }
    /// Whether a `use` may name the module: it exists and is not its own
    /// program (`module.path.main-no-use`).
    fn usable(&self, module: &str) -> bool;
    /// Whether `module` is test-only code (a test module or an integration
    /// test module), which non-test code may not use
    /// (`module.test.non-test-use.test-module`).
    fn test_only(&self, module: &str) -> bool;
    /// Whether the parent of the module at `module` re-exports it
    /// (`module.use.facade.module`); `None` when no module has that path.
    fn published(&self, module: &str) -> Option<bool>;
    fn iface(&self, unit: u32) -> Option<Arc<UnitIface>>;
    /// Explicit immutable std advice, independent of the checked interfaces.
    fn import_hints(&self) -> crate::iface::ImportHints<'_>;
    /// Holds (`true`) or resumes the recording of the reads that follow,
    /// in a world that records them ([`Recorded`]): binding a use reads
    /// quietly, since its reads count only once a lookup consults a name
    /// it binds (#248).
    fn hold_reads(&self, _held: bool) {}
}

/// A [`World`] that records what one unit's header lowering reads of
/// it (#248): each module path it asks about, found or not, and each
/// unit whose interface it opens. A use's own reads are held while it
/// binds, and count once a lookup consults a name it binds
/// ([`build_unit`] reads them again then). `UnitIface(F)` keys F's
/// interface by these reads, not by every unit F's uses reach
/// (`crates/hd_cache/DESIGN.md` §5.3).
pub struct Recorded<'a> {
    world: &'a dyn World,
    reads: std::sync::Mutex<Reads>,
    held: std::sync::atomic::AtomicBool,
}

/// What a [`Recorded`] world was asked, sorted, without repeats.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    /// Each module path asked for its unit, its use, or its test role.
    pub modules: Vec<String>,
    /// Each unit whose interface was opened, by unit ID.
    pub units: Vec<u32>,
}

impl<'a> Recorded<'a> {
    #[must_use]
    pub fn new(world: &'a dyn World) -> Self {
        Self {
            world,
            reads: std::sync::Mutex::default(),
            held: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn held(&self) -> bool {
        self.held.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The reads so far.
    #[must_use]
    pub fn reads(&self) -> Reads {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Reads> {
        self.reads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn module(&self, module: &str) {
        if self.held() {
            return;
        }
        let mut r = self.lock();
        if let Err(at) = r.modules.binary_search_by(|m| m.as_str().cmp(module)) {
            r.modules.insert(at, module.to_owned());
        }
    }
}

impl World for Recorded<'_> {
    fn import_hints(&self) -> crate::iface::ImportHints<'_> {
        self.world.import_hints()
    }
    fn module_path_node(&self, module: PathId) -> Option<&str> {
        self.world.module_path_node(module)
    }
    fn module_unit_node(&self, names: &Names<'_>, module: PathId) -> Option<u32> {
        if let Some(text) = self.world.module_path_node(module) {
            self.module(text);
        } else {
            self.module(&names.module_text(module));
        }
        self.world.module_unit_node(names, module)
    }
    fn module_unit(&self, module: &str) -> Option<u32> {
        self.module(module);
        self.world.module_unit(module)
    }
    fn usable(&self, module: &str) -> bool {
        self.module(module);
        self.world.usable(module)
    }
    fn test_only(&self, module: &str) -> bool {
        self.module(module);
        self.world.test_only(module)
    }
    fn published(&self, module: &str) -> Option<bool> {
        self.module(module);
        self.world.published(module)
    }
    fn iface(&self, unit: u32) -> Option<Arc<UnitIface>> {
        if !self.held() {
            let mut r = self.lock();
            if let Err(at) = r.units.binary_search(&unit) {
                r.units.insert(at, unit);
            }
        }
        self.world.iface(unit)
    }
    fn hold_reads(&self, held: bool) {
        self.held.store(held, std::sync::atomic::Ordering::Relaxed);
    }
}

/// One name of a use: the declaration, its local name, where it is.
#[derive(Clone, Debug)]
pub struct UseName {
    pub name: String,
    pub alias: Option<String>,
    pub span: Span,
}

/// A use declaration with its root (`pkg`, `std`, `dep.NAME`, `self`,
/// `super`) rewritten to absolute module path segments.
#[derive(Clone, Debug)]
pub struct UseDecl {
    pub public: bool,
    pub path: Vec<String>,
    /// `use M.{a, b as c}`; `None` for a single use.
    pub group: Option<Vec<UseName>>,
    pub alias: Option<String>,
    pub span: Span,
    /// Why the path's root names no module path; `path` is then as written.
    pub root_error: Option<UseRootError>,
    /// The path's first segment as written, before `path` resolved it.
    pub written_root: String,
    /// The path before its roots were rewritten, for a missing module's
    /// message when its absolute path names compiler-owned test code.
    written_path: String,
    /// Where the written path is, from its first segment to its last.
    path_span: Span,
    /// A synthetic doc-test module sees only the package's library view.
    doc_test: bool,
    /// Its source holds a parse diagnostic (`grammar.recovery.item`): it
    /// binds each name it shows as poison, and reports nothing.
    pub broken: bool,
}

impl UseDecl {
    #[must_use]
    pub fn module(&self) -> String {
        self.path.join(".")
    }

    fn missing_module(&self, module: &str) -> String {
        missing_module_diagnostic(
            module,
            &self.written_path,
            self.doc_test,
            &self.written_root,
        )
    }
}

/// Formats a missing module found in either skim metadata or full resolution.
#[must_use]
pub fn missing_module_diagnostic(
    module: &str,
    written_path: &str,
    doc_test: bool,
    written_root: &str,
) -> String {
    let written = doc_test || module.split('.').any(|s| matches!(s, "$tests" | "$tasks"));
    let path = if written { written_path } else { module };
    let mut message = format!("no module named `{path}`");
    if doc_test && written_root == "pkg" {
        message.push_str("; doc tests see only library modules, not the executable's declarations");
    }
    message
}

/// The top-level use declarations of a file, in order. The uses of its
/// `tests:` block are [`test_use_decls`].
#[must_use]
pub fn use_decls(src: &Src<'_>, roots: &UseRoots) -> Vec<UseDecl> {
    src.root()
        .children()
        .filter(|c| c.kind() == SyntaxKind::UseDecl)
        .map(|item| use_decl(src, item, roots, false))
        .collect()
}

/// The items of a file's `tests:` block (`grammar.tests.item-forms`).
pub fn tests_items<'t>(src: &Src<'t>) -> impl Iterator<Item = NodeRef<'t>> {
    src.items()
        .filter(|c| c.kind() == SyntaxKind::TestsBlock)
        .flat_map(hd_syntax::NodeRef::children)
        .filter(|b| b.kind() == SyntaxKind::Block)
        .flat_map(hd_syntax::NodeRef::children)
}

/// The use declarations of a file's `tests:` block, in order. They are
/// test code, and only the block sees their names (`names.tests.inside-only`).
#[must_use]
pub fn test_use_decls(src: &Src<'_>, roots: &UseRoots) -> Vec<UseDecl> {
    tests_items(src)
        .filter(|c| c.kind() == SyntaxKind::UseDecl)
        .map(|item| use_decl(src, item, roots, true))
        .collect()
}

/// One use declaration; `tests` when it is in a `tests:` block.
fn use_decl(src: &Src<'_>, item: NodeRef<'_>, roots: &UseRoots, tests: bool) -> UseDecl {
    let mut path: Vec<String> = Vec::new();
    let mut alias = None;
    let mut public = false;
    let mut after_as = false;
    let mut seen_use = false;
    let mut path_span: Option<Span> = None;
    for t in item.direct_tokens() {
        match src.tkind(t) {
            Some(TokenKind::KwPub) => public = true,
            Some(TokenKind::Ident | TokenKind::RawIdent | TokenKind::KwSelfValue) => {
                let text = src.text(t);
                if !seen_use && text == "use" {
                    seen_use = true;
                } else if text == "as" {
                    after_as = true;
                } else if after_as {
                    alias = Some(text.to_owned());
                } else {
                    path.push(text.to_owned());
                    let at = src.token_span(t);
                    path_span = Some(path_span.map_or(at, |p| Span { hi: at.hi, ..p }));
                }
            }
            // ruled out: a match on a token kind; punctuation and the other tokens of a `use` line add nothing to its path.
            _ => {}
        }
    }
    let group = Src::child(item, SyntaxKind::UseGroup).map(|g| {
        g.children()
            .filter(|c| c.kind() == SyntaxKind::UseItem)
            .filter_map(|ui| {
                let toks: Vec<_> = ui
                    .direct_tokens()
                    .filter(|t| {
                        matches!(src.tkind(*t), Some(TokenKind::Ident | TokenKind::RawIdent))
                    })
                    .collect();
                let first = *toks.first()?;
                let alias = (toks.len() >= 3 && src.text(toks[1]) == "as")
                    .then(|| src.text(toks[2]).to_owned());
                Some(UseName {
                    name: src.text(first).to_owned(),
                    alias,
                    span: src.span(ui),
                })
            })
            .collect()
    });
    // A `tests:` block's use is test code, which may name a dev
    // dependency (`module.test.dev-dependency.in-tests`).
    let absolute = if tests {
        roots.absolute_in_tests(&path)
    } else {
        roots.absolute(&path)
    };
    // `use dep.NAME` binds `NAME`, the final component as written
    // (`names.use.final-component`), not the root of the package it names,
    // which another package of the same name may change
    // (`module.dep.key-name`).
    let alias = match (&alias, &group, path.as_slice()) {
        (None, None, [root, name]) if root == "dep" => Some(name.clone()),
        _ => alias,
    };
    let written_root = path.first().cloned().unwrap_or_default();
    let written_path = path.join(".");
    let (path, root_error) = match absolute {
        Ok(abs) => (abs, None),
        Err(e) => (path, Some(e)),
    };
    UseDecl {
        public,
        path,
        group,
        alias,
        span: src.span(item),
        root_error,
        written_root,
        written_path,
        path_span: path_span.unwrap_or_else(|| src.span(item)),
        doc_test: roots.doc_test,
        broken: src.parse.is_broken(item.index()),
    }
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
    // A prefix: a reference's `&` or `*`, a `?Copy` bound, a variance
    // mark, a negative impl's `!`, or a unary operator in a const
    // argument. A row's `$` is spaced, as in `impl[$ R]`.
    let prefix = match prev {
        T::Amp | T::Star => prev_holder == S::RefType,
        T::Question => prev_holder == S::BoundList,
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

/// The names a module's broken top-level declarations and statements
/// would bind (`grammar.recovery.item`): each is poison, so a use of one
/// reports nothing more. An implementation binds no name. Empty, at no
/// cost, when the module parses.
fn broken_names(names: &Names<'_>, src: &Src<'_>) -> Vec<Symbol> {
    let mut out = Vec::new();
    for n in src.broken() {
        match decl_kind(src, n) {
            Some(HeadKind::Impl) => {}
            Some(_) => out.extend(n.name(&src.parse.tokens)),
            // A statement's binding patterns, each one name.
            None if n.kind() != SyntaxKind::Error => out.extend(
                n.descendants()
                    .filter(|p| p.kind() == SyntaxKind::BindingPattern)
                    .filter_map(|p| {
                        let mut toks = src.tokens(p);
                        toks.next().filter(|_| toks.next().is_none())
                    }),
            ),
            // A line the parser kept as tokens, as `pub LIMIT := +10`: the
            // names before a `:=` and after a `let`.
            None => {
                let toks: Vec<_> = src.tokens(n).collect();
                for (i, &t) in toks.iter().enumerate() {
                    let ident =
                        matches!(src.tkind(t), Some(TokenKind::Ident | TokenKind::RawIdent));
                    let next = toks.get(i + 1).and_then(|&u| src.tkind(u));
                    let prev = i
                        .checked_sub(1)
                        .and_then(|k| src.tkind(toks[k]))
                        .filter(|&k| k != TokenKind::KwMut)
                        .or_else(|| i.checked_sub(2).and_then(|k| src.tkind(toks[k])));
                    if ident && (next == Some(TokenKind::ColonEq) || prev == Some(TokenKind::KwLet))
                    {
                        out.push(t);
                    }
                }
            }
        }
    }
    out.into_iter().map(|t| src.symbol(t, names.syms)).collect()
}

/// The span of a declaration's name, else of the whole declaration.
#[must_use]
pub fn head_name_span(src: &Src<'_>, h: &Head<'_>) -> Span {
    h.node
        .name(&src.parse.tokens)
        .map_or_else(|| src.span(h.node), |t| src.token_span(t))
}

/// The name token of a member of a trait, an implementation or a block: a
/// function or an associated type.
fn member_name(src: &Src<'_>, f: NodeRef<'_>) -> Option<hd_base::TokenIdx> {
    f.name(&src.parse.tokens)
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
    let in_tests = src
        .items()
        .filter(|c| tests && c.kind() == SyntaxKind::TestsBlock)
        .flat_map(|b| {
            Src::child(b, SyntaxKind::Block)
                .into_iter()
                .flat_map(hd_syntax::NodeRef::children)
                .map(move |n| (n, Some(b)))
        });
    for (n, holder) in top.chain(in_tests) {
        let Some(kind) = decl_kind(src, n) else {
            // The tests block is visited through `in_tests`, so its module
            // declarations stay distinct from registration callbacks' locals.
            if n.kind() != SyntaxKind::TestsBlock {
                let owner = DefId::from_raw(names.module(module).raw());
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
            let def = DefId::from_raw(
                names
                    .paths
                    .intern(names.module(module), PathKind::Impl, &seg)
                    .raw(),
            );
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
                HeadKind::Binding => n.children().next().unwrap_or(n),
                _ => n,
            };
            let t = name_node.name_part(&src.parse.tokens);
            let text = src.text(t);
            Head {
                name: src.symbol(t, names.syms),
                def: names.item(module, text),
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

/// Each declaration's visible type, const and row parameter context,
/// plus its lexical context for diagnosing untaken names (#1890, #2249).
/// Impl boundaries inherit only their local target's and trait's captures;
/// method-own parameters extend that context. Captured trait Self is kept
/// separately from the nearest lexical owner of the Self spelling.
///
/// One iterative preorder walk builds shared contexts. Appends are O(1);
/// a true target/trait union is linear in their visible lists. A header
/// query reads its visible lists and raw lexical ancestors once. Local
/// names precede their uses, so the walk needs no retry or recursive query.
pub(crate) struct Enclosing {
    frames: Vec<Frame>,
    lists: CaptureLists,
    at: HashMap<u32, Enclosed>,
}

/// A persistent visible parameter context. The trait Self remains a
/// parameter when a local target carries it through an intervening impl.
#[derive(Clone, Copy, Default)]
struct Captures {
    lists: usize,
    trait_self: Option<hd_base::NodeIdx>,
}

/// Appending a declaration's own list shares its parent. An impl unions
/// the lists of its target and trait; only a genuine non-prefix union
/// stores a flat list. Thus nested functions add no copied parent lists.
#[derive(Default)]
struct CaptureLists {
    nodes: Vec<CaptureList>,
}

enum CaptureList {
    Append {
        parent: usize,
        list: hd_base::NodeIdx,
    },
    Union(Vec<hd_base::NodeIdx>),
}

impl CaptureLists {
    // Zero is the empty context; stored contexts are numbered from one.
    fn append(&mut self, parent: usize, list: hd_base::NodeIdx) -> usize {
        self.nodes.push(CaptureList::Append { parent, list });
        self.nodes.len()
    }

    fn read(&self, mut context: usize) -> Vec<hd_base::NodeIdx> {
        let mut tail = Vec::new();
        while context != 0 {
            match &self.nodes[context - 1] {
                CaptureList::Append { parent, list } => {
                    crate::work::enclosing_step();
                    tail.push(*list);
                    context = *parent;
                }
                CaptureList::Union(prefix) => {
                    let mut out = Vec::with_capacity(prefix.len() + tail.len());
                    out.extend(
                        prefix
                            .iter()
                            .inspect(|_| crate::work::enclosing_step())
                            .copied(),
                    );
                    out.extend(tail.into_iter().rev());
                    return out;
                }
            }
        }
        tail.reverse();
        tail
    }

    fn union(&mut self, left: usize, right: usize) -> usize {
        if left == 0 || left == right {
            return right;
        }
        if right == 0 {
            return left;
        }
        let (a, b) = (self.read(left), self.read(right));
        let mut out = Vec::with_capacity(a.len() + b.len());
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            crate::work::enclosing_step();
            match a[i].raw().cmp(&b[j].raw()) {
                std::cmp::Ordering::Less => {
                    out.push(a[i]);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    out.push(b[j]);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    out.push(a[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        out.extend_from_slice(&a[i..]);
        out.extend_from_slice(&b[j..]);
        // Reuse subset contexts, so repeated nested unions cannot build
        // an ever-deeper chain that adds no visible parameter.
        if out == a {
            return left;
        }
        if out == b {
            return right;
        }
        self.nodes.push(CaptureList::Union(out));
        self.nodes.len()
    }
}

#[derive(Clone, Copy)]
struct Enclosed {
    around: u32,
    captures: Captures,
}

#[derive(Default)]
struct EnclosingScope {
    raw_lists: Vec<hd_base::NodeIdx>,
    lists: Vec<hd_base::NodeIdx>,
    self_owner: Option<hd_base::NodeIdx>,
    trait_self: Option<hd_base::NodeIdx>,
}

/// One lexical frame, with a shared visible-parameter context.
#[derive(Clone, Copy)]
struct Frame {
    around: u32,
    list: Option<hd_base::NodeIdx>,
    self_owner: Option<hd_base::NodeIdx>,
    captures: Captures,
}

impl Enclosing {
    fn new(src: &Src<'_>, locals: &crate::Locals, names: &Names<'_>) -> Self {
        let mut frames = vec![Frame {
            around: 0,
            list: None,
            self_owner: None,
            captures: Captures::default(),
        }];
        let mut at = HashMap::<u32, Enclosed>::default();
        let mut lists = CaptureLists::default();
        let mut open: Vec<(u32, u32)> = Vec::new();
        for n in src.root().descendants() {
            crate::work::enclosing_step();
            while open.last().is_some_and(|&(end, _)| n.index().raw() >= end) {
                open.pop();
            }
            let Some(kind) = decl_kind(src, n) else {
                continue;
            };
            let around = open.last().map_or(0, |&(_, f)| f);
            let mut captures = frames[around as usize].captures;
            if kind == HeadKind::Impl {
                let mut types = n.children().filter(|c| c.kind().is_type());
                let first = types.next();
                let second = types.next();
                let lookup = |ty: Option<NodeRef<'_>>, trait_only| {
                    let token = src.first_ident(ty?)?;
                    let local = locals.at(src.symbol(token, names.syms), src.span(n).lo)?;
                    if trait_only && local.kind != HeadKind::Trait {
                        return None;
                    }
                    // Valid local names precede their uses (names.local-type.name).
                    // Broken declarations are diagnosed by ordinary header lowering.
                    crate::work::enclosing_step();
                    at.get(&local.lo).map(|entry| entry.captures)
                };
                let target = lookup(second.or(first), false).unwrap_or_default();
                let tr = second.and_then(|_| lookup(first, true)).unwrap_or_default();
                captures = Captures {
                    lists: lists.union(target.lists, tr.lists),
                    trait_self: target.trait_self.or(tr.trait_self),
                };
            } else if kind == HeadKind::Trait {
                // A local trait declares its own Self, rather than taking
                // the Self of the trait around its declaration.
                captures.trait_self = None;
            }
            at.insert(src.span(n).lo, Enclosed { around, captures });
            let owns_self = matches!(n.kind(), SyntaxKind::ImplDecl | SyntaxKind::TraitDecl);
            let list = Src::child(n, SyntaxKind::GenericParameterList);
            if owns_self || list.is_some() {
                let self_owner = if owns_self {
                    Some(n.index())
                } else {
                    frames[around as usize].self_owner
                };
                let frame = u32::try_from(frames.len()).unwrap_or(0);
                if let Some(gl) = list {
                    captures.lists = lists.append(captures.lists, gl.index());
                }
                if kind == HeadKind::Trait {
                    captures.trait_self = Some(n.index());
                }
                frames.push(Frame {
                    around,
                    list: list.map(NodeRef::index),
                    self_owner,
                    captures,
                });
                open.push((n.end().raw(), frame));
            }
        }
        Enclosing { frames, lists, at }
    }

    fn of(&self, decl: u32) -> EnclosingScope {
        let Some(&Enclosed { around, captures }) = self.at.get(&decl) else {
            return EnclosingScope::default();
        };
        let mut out = EnclosingScope {
            self_owner: self.frames[around as usize].self_owner,
            trait_self: captures.trait_self,
            lists: self.lists.read(captures.lists),
            ..EnclosingScope::default()
        };
        let mut f = around;
        // The raw view is kept only for diagnosing names an impl cannot
        // see; ordinary header lowering uses the visible context above.
        while f != 0 {
            crate::work::enclosing_step();
            let frame = self.frames[f as usize];
            out.raw_lists.extend(frame.list);
            f = frame.around;
        }
        out.raw_lists.reverse();
        out
    }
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

/// One module of the unit being resolved.
pub struct ModIn<'t> {
    pub path: String,
    /// What the roots of its use paths name.
    pub roots: UseRoots,
    pub src: Src<'t>,
    /// Compiler-supplied items of this module (`seed`).
    pub seeds: Vec<Item>,
    /// Whether its test code is checked (`hd check --tests`, `hd test`):
    /// the items of its `tests:` block are then items of the module, which
    /// only the block sees. A unit interface never holds them.
    pub tests: bool,
    /// For a REPL input (`f1c55020:future-work/compiler/repl-plan.md` §2.2): the session scope its own
    /// scope is nested in. Every top-level declaration and `use` of the
    /// input is then exported, so later inputs see it whatever its `pub`.
    pub session: Option<Arc<SessionScope>>,
}

/// The names a REPL input sees besides its own: `src/lib.hd`'s scope, its
/// private declarations included (`cli.repl.package.lib`), with each
/// earlier input's top-level names nested in it, the newest last.
#[derive(Clone, Debug, Default)]
pub struct SessionScope {
    pub scope: ModuleScope,
    pub kinds: Kinds,
    /// What declared each of those names: `src/lib.hd` or `repl#N`
    /// (`cli.repl.redeclare.binding`, `cli.repl.redeclare.type`).
    pub declared_by: HashMap<Symbol, String>,
    /// The paths of the modules the session holds besides the input:
    /// `src/lib.hd`'s and the earlier inputs'. A session counts as one
    /// module wherever a rule compares modules, so an implementation in
    /// the input may have an owner declared in one of them
    /// ([`impl_placement`]).
    pub modules: Vec<String>,
}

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
    /// The syntax nodes of the module's derivation blocks.
    pub blocks: Vec<hd_base::NodeIdx>,
}

pub struct UnitOut {
    pub modules: Vec<ModOut>,
    pub exports: Vec<Export>,
    /// The interface's private-name index: each top-level declaration
    /// without `pub`, as (module path, name), sorted (§4.9).
    pub private_names: Vec<(String, Symbol)>,
    /// Names no use can reach through this unit: each public name whose
    /// `pub use` chain returns to a `pub use` it passed
    /// (`module.pub-use.chain.loop`), as (module path, name), sorted. A
    /// use through another unit reads them as a loop, quietly.
    pub loop_names: Vec<(String, Symbol)>,
    /// The names of declarations whose source holds a parse diagnostic
    /// (`grammar.recovery.item`), as (module path, name), sorted. A use
    /// of one binds poison, quietly.
    pub broken_names: Vec<(String, Symbol)>,
    /// For each REPL input ([`ModIn::session`]): the modules its `use`s
    /// bind, as (module path, local name, used module path), sorted.
    pub module_uses: Vec<(String, String, String)>,
}

/// What one resolution needs from the run.
pub struct Cx<'a> {
    pub names: Names<'a>,
    pub unit: u32,
    pub world: &'a dyn World,
}

type Res = Result<(DefId, HeadKind), Code>;

struct Resolver<'a, 'b> {
    cx: &'b Cx<'a>,
    frozen: Option<Arc<UnitIface>>,
    // Module identity is the package/module trie node, never an item node or
    // an hd_project::ModuleTable row. Text is shared only at World/blob boundaries.
    module_keys: HashMap<Arc<str>, PathId>,
    module_paths: HashMap<PathId, Arc<str>>,
    own: HashMap<(PathId, Symbol), (DefId, HeadKind, bool)>,
    /// The names of the unit's broken declarations ([`broken_names`]).
    broken: HashSet<(PathId, Symbol)>,
    pub_uses: HashMap<(PathId, Symbol), (PathId, Symbol)>,
    memo: RefCell<HashMap<(PathId, Symbol), Res>>,
    visiting: RefCell<HashSet<(PathId, Symbol)>>,
    /// Re-export loops already reported, each as its cycle's sorted nodes,
    /// so a loop is one error (`module.pub-use.chain.loop`).
    loops_reported: RefCell<HashSet<Vec<(PathId, Symbol)>>>,
    /// Each module's top-level bindings, by module, built on first use.
    top_bindings: RefCell<HashMap<Box<str>, Arc<TopBindings>>>,
    /// Each module's [`Enclosing`], built on its first local header.
    enclosing: RefCell<HashMap<Box<str>, Arc<Enclosing>>>,
    /// Associated type names of this unit's traits, from their heads.
    trait_assoc: HashMap<DefId, Vec<Symbol>>,
    /// The declared variance markers of the unit's own declarations.
    variances: HashMap<DefId, Vec<i8>>,
    /// Whether each generic parameter of the unit's own declarations is
    /// a row parameter, from their heads.
    row_params: HashMap<DefId, Vec<bool>>,
    /// The kind of each non-lifetime generic parameter of a unit
    /// declaration, from their heads. Other units' come from their
    /// interfaces' [`Generic::const_type`].
    const_params: HashMap<DefId, Vec<Slot>>,
    /// This unit's aliases, each lowered after the aliases it names:
    /// whether each generic parameter is a row parameter, and the body.
    aliases: RefCell<HashMap<DefId, AliasBody>>,
    /// Each alias's [`Lower::alias_in_order`] answer, asked at every use.
    in_order: RefCell<HashMap<DefId, bool>>,
    /// The bounded alias uses each item's written types make, by item
    /// ([`Item::alias_uses`]); moved into the items once they are lowered.
    alias_uses: RefCell<HashMap<DefId, Vec<crate::AliasUse>>>,
    /// The item and written slot whose types are being lowered, and the
    /// slot its next field takes ([`crate::anchor`] slots).
    use_at: Cell<(DefId, u32, u32)>,
    seeds: HashMap<DefId, Item>,
    /// The declared parameters of the traits of the modules being lowered,
    /// recorded by [`lower_aliases`] after the aliases and traits each
    /// trait's header names, so a trait reference fills its defaults
    /// whatever the declaration order, and a private trait (which a frozen
    /// interface leaves out) is filled as while it was built.
    own_traits: RefCell<HashMap<DefId, Vec<Generic>>>,
    /// The declared parameters of the unit's own aliases and of its data
    /// types, enums and newtypes that declare a default, so a written type
    /// fills its omitted trailing arguments from them (`fill_type_args`).
    /// They are recorded by [`lower_aliases`], each after the aliases and
    /// structs its declaration names.
    own_types: RefCell<HashMap<DefId, Vec<Generic>>>,
    /// The structs, enums and newtypes an `impl !Copy` names (`ref.copy.opt-out`),
    /// marked on their items once each module is lowered.
    not_copy: RefCell<HashSet<DefId>>,
    /// The supertraits of the traits of the modules being lowered, as
    /// trait-value types over each trait's `Self`, recorded with
    /// `own_traits`, so a projection or a binding finds the trait that
    /// declares its associated type (trait.binding.name-reach) whatever
    /// the declaration order.
    own_supers: RefCell<HashMap<DefId, Vec<Ty>>>,
    /// The supertrait edges dropped to break the unit's supertrait
    /// cycles, by child trait, in declared order: each cycle is reported
    /// (`trait.super.acyclic`), and the lowered graph keeps no cycle, so
    /// every later walk over supertraits ends without a depth limit.
    cut_supers: HashMap<DefId, Vec<DefId>>,
    /// The REPL inputs being lowered ([`ModIn::session`]): no `use` names
    /// one, yet each exports its own names.
    inputs: HashSet<String>,
    /// For each REPL input being lowered: the other modules of its
    /// session ([`SessionScope::modules`]).
    session_modules: HashMap<String, Vec<String>>,
}

impl Resolver<'_, '_> {
    /// The top-level bindings of `module`, whose source is `src`, indexed
    /// on first use and shared by every header of the module (#1673).
    fn top_bindings(&self, module: &str, src: &Src<'_>) -> Arc<TopBindings> {
        if let Some(t) = self.top_bindings.borrow().get(module) {
            return Arc::clone(t);
        }
        let t = Arc::new(TopBindings::of(src));
        self.top_bindings
            .borrow_mut()
            .insert(module.into(), Arc::clone(&t));
        t
    }

    /// The declarations around each declaration of `module`, whose source
    /// is `src`, indexed on first use and shared by every pass (#1890).
    fn enclosing(&self, module: &str, src: &Src<'_>, locals: &crate::Locals) -> Arc<Enclosing> {
        if let Some(e) = self.enclosing.borrow().get(module) {
            return Arc::clone(e);
        }
        let e = Arc::new(Enclosing::new(src, locals, &self.cx.names));
        self.enclosing
            .borrow_mut()
            .insert(module.into(), Arc::clone(&e));
        e
    }

    fn intern_module(&mut self, path: &str) -> PathId {
        if let Some(&module) = self.module_keys.get(path) {
            return module;
        }
        let module = self.cx.names.module(path);
        let text: Arc<str> = path.into();
        self.module_keys.insert(Arc::clone(&text), module);
        self.module_paths.insert(module, text);
        module
    }

    fn module_text(&self, module: PathId) -> &str {
        &self.module_paths[&module]
    }

    fn module_exists(&self, module: &str) -> bool {
        self.cx.world.usable(module)
    }

    fn export<'s>(&'s self, mut module: &'s str, mut name: Symbol) -> Res {
        let frozen = |i: &UnitIface, module: &str, name: Symbol| {
            i.export(module, name)
                .map(|e| (e.def, e.kind))
                .ok_or(if i.is_private(module, name) {
                    Code::PrivateImport
                } else if i.loop_names.contains(&(module.to_owned(), name)) {
                    Code::ReExportLoop
                } else if i.broken_names.contains(&(module.to_owned(), name)) {
                    Code::SyntaxError
                } else {
                    Code::UnknownImport
                })
        };
        // A re-export has one successor. Walk it once, then memoize the
        // result for every link: no native stack depth or chain rescans.
        // Direct declarations and memo hits allocate no chain storage.
        let mut chain = Vec::new();
        let result = loop {
            let Some(f) = self
                .cx
                .world
                .module_unit(module)
                .filter(|_| self.cx.world.usable(module) || self.inputs.contains(module))
            else {
                break Err(Code::UnknownModule);
            };
            if f != self.cx.unit {
                break match self.cx.world.iface(f) {
                    Some(i) => frozen(&i, module, name),
                    None if self.cx.world.test_only(module) => Err(Code::TestOnlyUse),
                    None => Err(Code::UnknownModule),
                };
            }
            if let Some(i) = &self.frozen {
                break frozen(i, module, name);
            }
            let Some(&node) = self.module_keys.get(module) else {
                break Err(Code::UnknownImport);
            };
            let key = (node, name);
            if let Some(result) = self.memo.borrow().get(&key) {
                break *result;
            }
            if let Some(&(def, kind, public)) = self.own.get(&key) {
                let result = if public {
                    Ok((def, kind))
                } else {
                    Err(Code::PrivateImport)
                };
                self.memo.borrow_mut().insert(key, result);
                break result;
            }
            let Some(&(next, next_name)) = self.pub_uses.get(&key) else {
                let result = Err(if self.broken.contains(&key) {
                    Code::SyntaxError
                } else {
                    Code::UnknownImport
                });
                self.memo.borrow_mut().insert(key, result);
                break result;
            };
            if !self.visiting.borrow_mut().insert(key) {
                break Err(Code::ReExportLoop);
            }
            chain.push(key);
            module = self.module_text(next);
            name = next_name;
        };
        for key in chain {
            self.memo.borrow_mut().insert(key, result);
            self.visiting.borrow_mut().remove(&key);
        }
        result
    }

    /// Whether `module` lives in the unit being lowered: only then did
    /// the lookup above follow this unit's own `pub use` chain.
    fn is_own_unit(&self, module: &str) -> bool {
        self.cx.world.module_unit(module) == Some(self.cx.unit)
    }

    /// The `pub use` cycle reachable from `key`, if following the chain
    /// returns to a link it passed (`module.pub-use.chain.loop`): the
    /// cycle's nodes in a canonical order, whatever link the walk starts
    /// from.
    fn export_cycle(&self, key: (PathId, Symbol)) -> Option<Vec<(PathId, Symbol)>> {
        let mut at = key;
        let mut seen: HashMap<(PathId, Symbol), usize> = HashMap::default();
        let mut chain: Vec<(PathId, Symbol)> = Vec::new();
        while chain.len() <= self.pub_uses.len() {
            if let Some(&start) = seen.get(&at) {
                let mut cycle = chain[start..].to_vec();
                cycle.sort_stable_by(|a, b| {
                    (self.module_text(a.0), self.cx.names.text(a.1))
                        .cmp(&(self.module_text(b.0), self.cx.names.text(b.1)))
                });
                return Some(cycle);
            }
            seen.insert(at, chain.len());
            let next = *self.pub_uses.get(&at)?;
            chain.push(at);
            at = next;
        }
        None
    }

    /// Reports a re-export loop once per cycle, at `span`. A loop through
    /// another unit was reported when its interface was built, so its
    /// uses stay quiet here.
    fn report_loop(&self, diags: &mut DiagBuf, span: hd_base::Span, module: &str, name: Symbol) {
        if !self.is_own_unit(module) {
            return;
        }
        let cycle = self
            .module_keys
            .get(module)
            .and_then(|&module| self.export_cycle((module, name)));
        let fresh = match cycle {
            Some(cycle) => self.loops_reported.borrow_mut().insert(cycle),
            // No cycle in this unit's chain: report, as before.
            None => true,
        };
        if fresh {
            let msg = format!("re-export loop through `{}`", self.cx.names.text(name));
            diags.error(Code::ReExportLoop, span, &msg);
        }
    }

    /// An item of another unit or a seed, for kinds and alias bodies.
    fn item(&self, d: DefId) -> Option<Item> {
        if let Some(i) = self.seeds.get(&d) {
            return Some(i.clone());
        }
        let module = self.cx.names.module_node(d);
        let f = self.cx.world.module_unit_node(&self.cx.names, module)?;
        let iface = if f == self.cx.unit {
            self.frozen.clone()?
        } else {
            self.cx.world.iface(f)?
        };
        iface.item(d).cloned()
    }

    /// A trait reference's arguments with the omitted trailing ones filled
    /// from the trait's defaults (`iface::fill_trait_args`): `impl Add for
    /// Money` implements `Add[Money]` (`expr.op.trait.rhs-self`), and
    /// `T < Add` is `T < Add[T]`.
    fn fill_trait_args(&self, tr: DefId, args: TyList, self_ty: Option<Ty>) -> TyList {
        let pool = self.cx.names.pool.types();
        if let Some(g) = self.own_traits.borrow().get(&tr) {
            return fill_trait_args(pool, tr, g, args, self_ty);
        }
        match self.item(tr) {
            Some(item) => fill_trait_args(pool, tr, &item.generics, args, self_ty),
            None => args,
        }
    }

    /// The number of explicit type, row and const arguments a trait takes;
    /// its lifetime parameters take lifetime arguments instead.
    fn trait_arity(&self, tr: DefId) -> Option<usize> {
        // The parameters a local trait takes from around it have no written
        // argument (`names.local-type.refs`).
        if let Some(g) = self.own_traits.borrow().get(&tr) {
            return Some(g.iter().filter(|g| !g.lifetime && !g.outer).count());
        }
        self.item(tr).map(|item| {
            item.generics
                .iter()
                .filter(|g| !g.lifetime && !g.outer)
                .count()
        })
    }

    /// A written type constructor's arguments with the omitted trailing
    /// ones filled from the declaration's defaults
    /// (`types.generic.default.written`): `Outcome[string]` is
    /// `Result[string, AppError]` for `type Outcome[T, E = AppError]`.
    ///
    /// The second result names the first type parameter left without an
    /// argument that has no default (`types.generic.default.written-missing`);
    /// the third is the number of parameters the declaration has
    /// (`types.generic.too-long`). `alias` says `def` is an alias, whose
    /// defaults name its parameters by position.
    fn fill_type_args(
        &self,
        def: DefId,
        alias: bool,
        args: &[Ty],
    ) -> (Vec<Ty>, Option<String>, Option<usize>) {
        let pool = self.cx.names.pool;
        let owner = if alias {
            self.cx.names.known.alias_params
        } else {
            def
        };
        let fill = |generics: &[Generic]| {
            let filled = fill_type_args(pool.types(), owner, generics, args);
            let missing = generics
                .iter()
                .skip(filled.len())
                .find(|g| g.default.is_none())
                .map(|g| self.cx.names.text(g.name).to_owned());
            // A lifetime takes no type argument (`ref.lifetime.struct`).
            let arity = generics.iter().filter(|g| !g.lifetime).count();
            (filled, missing, Some(arity))
        };
        self.with_generics(def, fill)
            .unwrap_or_else(|| (args.to_vec(), None, None))
    }

    /// How many lifetime parameters the struct, enum, trait or alias `def`
    /// declares.
    fn lifetime_count(&self, def: DefId) -> usize {
        self.with_generics(def, |g| g.iter().filter(|g| g.lifetime).count())
            .unwrap_or(0)
    }

    /// `f` of the declared parameters of `def`, when they are known.
    fn with_generics<R>(&self, def: DefId, f: impl FnOnce(&[Generic]) -> R) -> Option<R> {
        if let Some(g) = self.own_traits.borrow().get(&def) {
            return Some(f(g));
        }
        if let Some(g) = self.own_types.borrow().get(&def) {
            return Some(f(g));
        }
        if let Some(i) = self.seeds.get(&def) {
            return Some(f(&i.generics));
        }
        let module = self.cx.names.module_node(def);
        let iface = self
            .cx
            .world
            .module_unit_node(&self.cx.names, module)
            .and_then(|f| {
                if f == self.cx.unit {
                    self.frozen.clone()
                } else {
                    self.cx.world.iface(f)
                }
            });
        iface
            .as_ref()
            .and_then(|i| i.item(def))
            .map(|item| f(&item.generics))
    }

    /// A trait's direct supertraits as trait-value types over its `Self`.
    fn supers_of(&self, tr: DefId) -> Vec<Ty> {
        if let Some(v) = self.own_supers.borrow().get(&tr) {
            return v.clone();
        }
        match self.item(tr).map(|i| i.data) {
            Some(ItemData::Trait(t)) => t.supers,
            _ => Vec::new(),
        }
    }

    fn trait_has_assoc(&self, tr: DefId, name: Symbol) -> bool {
        if let Some(v) = self.trait_assoc.get(&tr) {
            return v.contains(&name);
        }
        match self.item(tr).map(|i| i.data) {
            Some(ItemData::Trait(t)) => t.assoc.iter().any(|a| a.0 == name),
            _ => false,
        }
    }
}

impl crate::assoc::TraitView for Resolver<'_, '_> {
    fn supers(&self, trait_: DefId) -> Vec<Ty> {
        self.supers_of(trait_)
    }
    fn own_assoc(&self, trait_: DefId, name: &str) -> Option<DefId> {
        let names = &self.cx.names;
        self.trait_has_assoc(trait_, names.syms.intern(name))
            .then(|| names.member(trait_, PathKind::Member, name))
    }
    fn own_assocs(&self, trait_: DefId) -> Vec<DefId> {
        let names = &self.cx.names;
        let syms = match self.trait_assoc.get(&trait_) {
            Some(v) => v.clone(),
            None => match self.item(trait_).map(|i| i.data) {
                Some(ItemData::Trait(t)) => t.assoc.iter().map(|a| a.0).collect(),
                _ => Vec::new(),
            },
        };
        syms.into_iter()
            .map(|s| names.member(trait_, PathKind::Member, names.text(s)))
            .collect()
    }
}

fn bind_item(scope: &mut ModuleScope, name: Symbol, def: DefId, origin: Origin, row: u32) {
    scope.bind(
        name,
        Binding {
            kind: BindingKind::Item,
            value: def.raw(),
        },
        origin,
        row,
    );
}

/// A name a failed `use` would have bound: later references stay quiet.
fn bind_poison(scope: &mut ModuleScope, name: Symbol, origin: Origin, row: u32) {
    scope.bind(
        name,
        Binding {
            kind: BindingKind::Poison,
            value: 0,
        },
        origin,
        row,
    );
}

/// Poisons every name a whole `use` would have bound.
fn poison_use(scope: &mut ModuleScope, names: &Names<'_>, u: &UseDecl, row: u32) {
    if let Some(group) = &u.group {
        for g in group {
            let local = names.syms.intern(g.alias.as_deref().unwrap_or(&g.name));
            bind_poison(scope, local, use_origin(u), row);
        }
    } else if let Some(last) = u.path.last() {
        let local = names
            .syms
            .intern(u.alias.as_deref().unwrap_or(last.as_str()));
        bind_poison(scope, local, use_origin(u), row);
    }
}

fn use_origin(u: &UseDecl) -> Origin {
    if u.public {
        Origin::PubUse
    } else {
        Origin::Use
    }
}

fn scope_of(
    r: &Resolver<'_, '_>,
    m: &ModIn<'_>,
    heads: &[Head<'_>],
    uses: &[UseDecl],
    diags: &mut DiagBuf,
) -> (ModuleScope, Kinds) {
    let mut scope = ModuleScope::default();
    let mut kinds = Kinds::default();
    for h in heads {
        // A local declaration's name is in no module scope
        // (`names.local-type.static`); lowering finds it by position. Only
        // its `tests:` block sees a test item (`names.tests.inside-only`).
        if h.kind != HeadKind::Impl && h.local.is_none() && h.test.is_none() {
            bind_item(&mut scope, h.name, h.def, Origin::Own, u32::MAX);
        }
        kinds.insert(h.def, h.kind);
    }
    for name in broken_names(&r.cx.names, &m.src) {
        if scope.lookup(name).is_none() {
            bind_poison(&mut scope, name, Origin::Own, u32::MAX);
        }
    }
    for s in &m.seeds {
        if let Some(k) = s.kind()
            && scope.lookup(s.name).is_none()
        {
            bind_item(&mut scope, s.name, s.def, Origin::Own, u32::MAX);
            kinds.insert(s.def, k);
        }
    }
    // An interface build notes the names its lowering looks up, which
    // decide the uses whose reads key it (`reread_uses`).
    if r.frozen.is_none() {
        scope.track();
    }
    bind_uses(r, &m.path, &mut scope, &mut kinds, uses, diags);
    if let Some(outer) = &m.session {
        let seen = scope.looked_up.take();
        scope = outer.scope.overlay(&scope);
        scope.looked_up = seen;
        for (d, k) in &outer.kinds {
            kinds.entry(*d).or_insert(*k);
        }
    }
    prelude(r, m, heads, uses, &mut scope, &mut kinds, diags);
    (scope, kinds)
}

/// The scope inside a module's `tests:` block (spec 03 "Tests Blocks"):
/// the module's scope with the block's items and uses nested in it, so
/// the block sees every module name (`names.tests.sees-module`) and its
/// own names win inside it (`names.tests.shadow`).
fn test_scope_of(
    r: &Resolver<'_, '_>,
    (src, importer): (&Src<'_>, &str),
    heads: &[Head<'_>],
    (scope, kinds): (&ModuleScope, &mut Kinds),
    uses: &[UseDecl],
    diags: &mut DiagBuf,
) -> ModuleScope {
    let mut inner = ModuleScope::default();
    for h in heads
        .iter()
        .filter(|h| h.test.is_some() && h.local.is_none() && h.kind != HeadKind::Impl)
    {
        let span = src.span(h.node);
        let name = r.cx.names.text(h.name);
        if h.public {
            let msg = format!("`{name}` is an item of a `tests:` block, which cannot be `pub`");
            diags.error(Code::PublicTestItem, span, &msg);
        }
        // A test item is a module item, so it repeats no module name
        // declared outside the block (`names.tests.unique`).
        let outside = scope
            .index
            .get(&h.name)
            .map(|&row| scope.origin[row as usize]);
        if matches!(outside, Some(Origin::Own | Origin::Use | Origin::PubUse)) {
            let msg = format!("the module already declares `{name}` outside its `tests:` block");
            diags.error(Code::DuplicateModuleName, span, &msg);
            continue;
        }
        // And no module name twice inside it (`names.module.unique`).
        if inner.lookup(h.name).is_some() {
            let msg = format!("`{name}` is already declared in the `tests:` block");
            diags.error(Code::DuplicateModuleName, span, &msg);
            continue;
        }
        bind_item(&mut inner, h.name, h.def, Origin::Own, u32::MAX);
    }
    for u in uses.iter().filter(|u| u.public) {
        let msg = "a use of a `tests:` block cannot be `pub`";
        diags.error(Code::PublicTestItem, u.span, msg);
    }
    bind_uses(r, importer, &mut inner, kinds, uses, diags);
    scope.overlay(&inner)
}

/// The same use-root failure at normalization and full name resolution.
#[must_use]
pub fn use_root_diagnostic<S: AsRef<str>>(error: UseRootError, path: &[S]) -> (Code, String) {
    let dep = path.get(1).map_or("", AsRef::as_ref);
    match error {
        UseRootError::AboveRoot => (
            Code::UnknownModule,
            "the path goes above the root".to_owned(),
        ),
        UseRootError::UnknownDependency => (
            Code::UnknownModule,
            format!("`dep.{dep}` names no dependency of this package"),
        ),
        UseRootError::UnknownRoot => (
            Code::UnknownModule,
            format!(
                "`{}` is no use root; a path starts with `pkg`, `std`, `dep`, `self` or `super`",
                path.first().map_or("", AsRef::as_ref)
            ),
        ),
        // `module.test.non-test-use.dev-dependency`,
        // `cli.dep.dev-use.remove-first`.
        UseRootError::TestOnly => (
            Code::TestOnlyUse,
            format!(
                "`dep.{dep}` is a dev dependency, which only test code may use; to use it here, run `hd remove {dep}`, then `hd add {dep} PATH@VERSION` to put it in [dependencies]"
            ),
        ),
        // `module.test.cyclic-dev-unit`.
        UseRootError::CyclicTest => (
            Code::CyclicTestDependency,
            format!(
                "`dep.{dep}` depends on this package, so a unit test may not use it; use it from an integration test under tests/"
            ),
        ),
        // `module.rt.std-only.error`.
        UseRootError::StdOnly => (
            Code::StdOnlyUse,
            format!(
                "`{}` is a runtime module, which only the standard library may use",
                path.iter()
                    .take(3)
                    .map(AsRef::as_ref)
                    .collect::<Vec<_>>()
                    .join(".")
            ),
        ),
    }
}

/// Binds the names of `uses` in `scope`, and reports each use that names
/// nothing, whose names stay quiet (poisoned).
fn bind_uses(
    r: &Resolver<'_, '_>,
    importer: &str,
    scope: &mut ModuleScope,
    kinds: &mut Kinds,
    uses: &[UseDecl],
    diags: &mut DiagBuf,
) {
    let names = &r.cx.names;
    r.cx.world.hold_reads(true);
    let mut child = String::new();
    for (row, u) in uses.iter().enumerate() {
        let row = u32::try_from(row).unwrap_or(u32::MAX);
        let module = u.module();
        if u.broken {
            poison_use(scope, names, u, row);
            continue;
        }
        if let Some(e) = u.root_error {
            let (code, msg) = use_root_diagnostic(e, &u.path);
            diags.error(code, u.span, &msg);
            poison_use(scope, names, u, row);
            continue;
        }
        // A use of a module it may not name still binds its names, so the
        // module's code checks against them (`module.vis.parent`).
        report_private(r, importer, u, diags);
        if let Some(group) = &u.group {
            {
                if !r.module_exists(&module) {
                    let msg = u.missing_module(&module);
                    diags.error(Code::UnknownModule, u.span, &msg);
                    poison_use(scope, names, u, row);
                    continue;
                }
                for g in group {
                    let sym = names.syms.intern(&g.name);
                    child.clear();
                    child.push_str(&module);
                    child.push('.');
                    child.push_str(&g.name);
                    // In a module's own `pub use M.{c}`, `c` names its child
                    // module, since re-exporting its own binding means
                    // nothing (`module.use.facade.module`). Elsewhere a
                    // declaration of the module wins.
                    let own = u.public && module == importer && r.module_exists(&child);
                    let found = r.export(&module, sym);
                    if own || (found == Err(Code::UnknownImport) && r.module_exists(&child)) {
                        reexport_child(r, importer, (scope, &mut *diags), u, g, row);
                        continue;
                    }
                    match found {
                        Ok((d, k)) => {
                            let local = names.syms.intern(g.alias.as_deref().unwrap_or(&g.name));
                            let origin = if u.public {
                                Origin::PubUse
                            } else {
                                Origin::Use
                            };
                            bind_item(scope, local, d, origin, row);
                            kinds.insert(d, k);
                        }
                        Err(Code::ReExportLoop) => {
                            r.report_loop(diags, g.span, &module, sym);
                            let local = names.syms.intern(g.alias.as_deref().unwrap_or(&g.name));
                            bind_poison(scope, local, use_origin(u), row);
                        }
                        // A broken declaration (`grammar.recovery.item`).
                        Err(Code::SyntaxError) => {
                            let local = names.syms.intern(g.alias.as_deref().unwrap_or(&g.name));
                            bind_poison(scope, local, use_origin(u), row);
                        }
                        Err(code) => {
                            let msg = export_failure(code, &g.name, &module);
                            diags.error(code, g.span, &msg);
                            let local = names.syms.intern(g.alias.as_deref().unwrap_or(&g.name));
                            bind_poison(scope, local, use_origin(u), row);
                        }
                    }
                }
            }
        } else {
            {
                let Some((last, parent)) = u.path.split_last() else {
                    continue;
                };
                let parent = parent.join(".");
                let local = names
                    .syms
                    .intern(u.alias.as_deref().unwrap_or(last.as_str()));
                let as_decl = (!parent.is_empty())
                    .then(|| r.export(&parent, names.syms.intern(last)))
                    .and_then(Result::ok);
                if r.module_exists(&module) {
                    if as_decl.is_some() {
                        let msg = format!(
                            "'{last}' names both the module '{last}' and a declaration of module '{}'; rename one",
                            u.written_root
                        );
                        diags.error(Code::AmbiguousImport, u.span, &msg);
                        bind_poison(scope, local, use_origin(u), row);
                        continue;
                    }
                    let idx = u32::try_from(scope.modules.len()).unwrap_or(u32::MAX);
                    scope.modules.push(module.clone());
                    scope.bind(
                        local,
                        Binding {
                            kind: BindingKind::Module,
                            value: idx,
                        },
                        Origin::Use,
                        row,
                    );
                } else if let Some((d, k)) = as_decl {
                    bind_item(scope, local, d, Origin::Use, row);
                    kinds.insert(d, k);
                } else if !r.module_exists(&parent) {
                    let msg = u.missing_module(&parent);
                    diags.error(Code::UnknownModule, u.span, &msg);
                    bind_poison(scope, local, use_origin(u), row);
                } else {
                    let code = r
                        .export(&parent, names.syms.intern(last))
                        .err()
                        .unwrap_or(Code::UnknownImport);
                    if code == Code::ReExportLoop {
                        r.report_loop(diags, u.span, &parent, names.syms.intern(last));
                    } else if code == Code::SyntaxError {
                        // A broken declaration (`grammar.recovery.item`).
                    } else {
                        let msg = export_failure(code, last, &parent);
                        diags.error(code, u.span, &msg);
                    }
                    bind_poison(scope, local, use_origin(u), row);
                }
            }
        }
    }
    r.cx.world.hold_reads(false);
}

/// The written form of the first `k` segments of `u`'s absolute path:
/// the same segments past the root, which `pkg`, `self`, `super` or
/// `dep.NAME` spelled. The absolute path when the root covers them.
fn written_prefix(u: &UseDecl, k: usize) -> String {
    let written: Vec<&str> = u.written_path.split('.').collect();
    match (k + written.len()).checked_sub(u.path.len()) {
        Some(keep) if (1..=written.len()).contains(&keep) => written[..keep].join("."),
        _ => u.path[..k].join("."),
    }
}

/// Reports `u` when its path names a module `importer` may not name: a
/// nested module outside whose parent's subtree `importer` is, and which
/// the parent does not re-export (`module.vis.parent`). When the parent
/// re-exports each declaration the use names, a fix-it names them through
/// the parent (`module.vis.parent.fix`). Cost: one `published` question
/// per path segment, and two export lookups per name for the fix-it.
fn report_private(r: &Resolver<'_, '_>, importer: &str, u: &UseDecl, diags: &mut DiagBuf) {
    let world = r.cx.world;
    let Some(k) = hd_project::hidden_prefix(importer, &u.path, |p| world.published(p)) else {
        return;
    };
    let hidden = written_prefix(u, k);
    let parent = written_prefix(u, k - 1);
    // A directory without `mod.hd` is no module, so nothing can re-export
    // its modules (`module.vis.parent.root`): say where the facade goes.
    let owner = u.path[..k - 1].join(".");
    let hint = if !hd_project::is_root_path(&owner) && !r.module_exists(&owner) {
        let child = &u.path[k - 1];
        format!(
            "; `{parent}` is a directory without `mod.hd`: add one with `pub use self.{{{child}}}`"
        )
    } else {
        String::new()
    };
    let msg = format!(
        "`{hidden}` is a child module of `{parent}`, which does not re-export it, so only `{parent}` and the modules below it may use it{hint}"
    );
    diags.error(Code::PrivateModule, u.span, &msg);
    // Unlike ordinary use binding, this query contributes to the interface's
    // diagnostic and exact repair. Record the facade exports it reads so a
    // redirect invalidates the finding even when no header uses that facade.
    world.hold_reads(false);
    let repair = reexported_path(r, u, k, &parent);
    world.hold_reads(true);
    if let Some(path) = repair {
        let shown = match &u.group {
            Some(group) => {
                let names: Vec<&str> = group.iter().map(|g| g.name.as_str()).collect();
                format!("{path}.{{{}}}", names.join(", "))
            }
            None => path.clone(),
        };
        let title = format!("use `{shown}`, which `{parent}` re-exports");
        diags.add_fix(&title, hd_diag::FixSafety::Exact, &[(u.path_span, &path)]);
    }
}

/// The written path that names `u`'s declarations through the parent of
/// the hidden module at `u.path[..k]`, written `parent`, when the parent
/// exports each under its own name as the same declaration. `None` for a
/// use of a module's namespace, which no declaration re-export replaces.
fn reexported_path(r: &Resolver<'_, '_>, u: &UseDecl, k: usize, parent: &str) -> Option<String> {
    let names = &r.cx.names;
    let owner = u.path[..k - 1].join(".");
    let (declaring, written): (String, Vec<&str>) = if let Some(group) = &u.group {
        (u.module(), group.iter().map(|g| g.name.as_str()).collect())
    } else {
        if r.module_exists(&u.module()) {
            return None;
        }
        let (last, path) = u.path.split_last()?;
        (path.join("."), vec![last.as_str()])
    };
    for name in &written {
        if r.module_exists(&format!("{declaring}.{name}")) {
            return None;
        }
        let sym = names.syms.intern(name);
        let (d, _) = r.export(&declaring, sym).ok()?;
        let (via, _) = r.export(&owner, sym).ok()?;
        if d != via {
            return None;
        }
    }
    Some(match (&u.group, written.as_slice()) {
        (None, [last]) => format!("{parent}.{last}"),
        _ => parent.to_owned(),
    })
}

/// The grouped name `g` of `u` names a child module of `u`'s module that
/// declares no such name. In a `pub use` in that module it re-exports the
/// child and binds no name (`module.use.facade.module`): a root facade
/// re-exports modules named like prelude names, such as `std.meta`.
/// Any other module may not re-export it
/// (`module.use.facade.module.own`), and a plain grouped use names
/// declarations only (`module.use.grouped`): the namespace is `use M.child`.
fn reexport_child(
    r: &Resolver<'_, '_>,
    importer: &str,
    (scope, diags): (&mut ModuleScope, &mut DiagBuf),
    u: &UseDecl,
    g: &UseName,
    row: u32,
) {
    let local =
        r.cx.names
            .syms
            .intern(g.alias.as_deref().unwrap_or(&g.name));
    let module = u.module();
    let (code, msg) = if !u.public {
        let path = written_prefix(u, u.path.len());
        (
            Code::UnknownImport,
            format!(
                "`{path}` declares no `{0}`; `{0}` is its child module, which `use {path}.{0}` names",
                g.name
            ),
        )
    } else if module != importer {
        (
            Code::PrivateModule,
            format!(
                "only `{module}` may re-export its child module `{}`; a module re-exports only its own children",
                g.name
            ),
        )
    } else {
        return;
    };
    diags.error(code, g.span, &msg);
    bind_poison(scope, local, use_origin(u), row);
}

/// Asks the world again what [`bind_uses`] asked it for each use of
/// `uses` that binds a name of `seen`, so a recording world
/// ([`Recorded`]) counts those reads.
fn reread_uses(r: &Resolver<'_, '_>, uses: &[UseDecl], seen: &HashSet<Symbol>) {
    let names = &r.cx.names;
    let local = |name: &str, alias: &Option<String>| {
        seen.contains(&names.syms.intern(alias.as_deref().unwrap_or(name)))
    };
    for u in uses.iter().filter(|u| u.root_error.is_none()) {
        let module = u.module();
        if let Some(group) = &u.group {
            let mut asked = false;
            for g in group.iter().filter(|g| local(&g.name, &g.alias)) {
                if !asked {
                    asked = true;
                    let _ = r.module_exists(&module);
                }
                let _ = r.module_exists(&format!("{module}.{}", g.name));
                let _ = r.export(&module, names.syms.intern(&g.name));
            }
        } else if let Some((last, parent)) = u.path.split_last()
            && local(last, &u.alias)
        {
            let _ = r.module_exists(&module);
            if !parent.is_empty() {
                let parent = parent.join(".");
                let _ = r.export(&parent, names.syms.intern(last));
                let _ = r.module_exists(&parent);
            }
        }
    }
}

/// The names `u` exports from its module `m`, each as (local name,
/// module, declared name): the grouped names of a `pub use`. A REPL input
/// ([`ModIn::session`]) exports every name its uses bind to a declaration,
/// so a single use's name reaches later inputs as a grouped one's does. A
/// single use that names a module binds no declaration.
fn reexports(r: &Resolver<'_, '_>, m: &ModIn<'_>, u: &UseDecl) -> Vec<(Symbol, String, Symbol)> {
    let names = &r.cx.names;
    let session = m.session.is_some();
    if let Some(group) = &u.group {
        if !(u.public || session) {
            return Vec::new();
        }
        let module = u.module();
        // A name of a child module that the module does not declare
        // re-exports the module, no declaration (`module.use.facade.module`).
        return group
            .iter()
            .filter(|g| {
                let child = format!("{module}.{}", g.name);
                if module == m.path {
                    return !r.module_exists(&child);
                }
                declares(r, &module, names.syms.intern(&g.name)) || !r.module_exists(&child)
            })
            .map(|g| {
                let local = names.syms.intern(g.alias.as_deref().unwrap_or(&g.name));
                (local, module.clone(), names.syms.intern(&g.name))
            })
            .collect();
    }
    let Some((last, parent)) = u.path.split_last() else {
        return Vec::new();
    };
    if !session || u.root_error.is_some() || parent.is_empty() || r.module_exists(&u.module()) {
        return Vec::new();
    }
    let local = names
        .syms
        .intern(u.alias.as_deref().unwrap_or(last.as_str()));
    vec![(local, parent.join("."), names.syms.intern(last))]
}

/// Whether `module` declares `name`: a head of this unit's own module, or
/// an export of another unit's frozen interface. A unit's own `pub use`
/// links are still being collected, so they are not asked.
fn declares(r: &Resolver<'_, '_>, module: &str, name: Symbol) -> bool {
    if r.is_own_unit(module) {
        r.module_keys
            .get(module)
            .is_some_and(|&m| r.own.contains_key(&(m, name)))
    } else {
        r.export(module, name).is_ok()
    }
}

/// What the user reads when `module` does not give `name` to an import.
fn export_failure(code: Code, name: &str, module: &str) -> String {
    match code {
        Code::PrivateImport => format!("'{name}' is private to module '{module}'"),
        Code::UnknownModule => format!("no module named '{module}'"),
        Code::ReExportLoop => format!("re-export loop through `{name}`"),
        Code::TestOnlyUse => format!("`{module}` is test-only code, which only test code may use"),
        _ => format!("module '{module}' declares no '{name}'"),
    }
}

/// Binds each prelude name that `scope` leaves free, and reports each
/// own declaration that shadows one (`module.prelude.no-shadow`).
fn prelude(
    r: &Resolver<'_, '_>,
    m: &ModIn<'_>,
    heads: &[Head<'_>],
    uses: &[UseDecl],
    scope: &mut ModuleScope,
    kinds: &mut Kinds,
    diags: &mut DiagBuf,
) {
    let names = &r.cx.names;
    let test_module = r.cx.world.test_only(&m.path);
    for (module, list) in prelude_rows(&m.path)
        .iter()
        .chain(TEST_PRELUDE.iter().filter(|_| test_module))
    {
        if !r.module_exists(module) {
            continue;
        }
        for name in *list {
            let sym = names.syms.intern(name);
            let Ok((d, k)) = r.export(module, sym) else {
                continue;
            };
            match scope.lookup(sym) {
                None => {
                    bind_item(scope, sym, d, Origin::Prelude, u32::MAX);
                    kinds.insert(d, k);
                }
                Some(b) if b.kind == BindingKind::Item && b.value == d.raw() => {}
                Some(_) => {
                    // `module.prelude.no-shadow`: locate an imported name at
                    // its use, using the binding's existing use-row index.
                    let span = scope
                        .index
                        .get(&sym)
                        .and_then(|&row| uses.get(scope.use_row[row as usize] as usize))
                        .map(|u| {
                            u.group
                                .as_ref()
                                .and_then(|group| {
                                    group
                                        .iter()
                                        .find(|g| g.alias.as_deref().unwrap_or(&g.name) == *name)
                                })
                                .map_or(u.span, |g| g.span)
                        })
                        .or_else(|| {
                            heads
                                .iter()
                                .find(|h| h.name == sym && h.local.is_none() && h.test.is_none())
                                .map(|h| m.src.span(h.node))
                        })
                        .unwrap_or_else(|| m.src.span(m.src.root()));
                    let msg = format!("`{name}` shadows a prelude name");
                    diags.error(Code::PreludeNameShadow, span, &msg);
                }
            }
            // A local type declaration is subject to the same rule
            // (`names.local-type.prelude`).
            for h in heads
                .iter()
                .filter(|h| h.name == sym && h.local.is_some() && h.kind != HeadKind::Impl)
            {
                let msg = format!("`{name}` shadows a prelude name");
                diags.error(Code::PreludeNameShadow, m.src.span(h.node), &msg);
            }
        }
    }
    // Whole test modules have their test names bound above. An ordinary
    // module does not bind them, yet its declarations cannot take one
    // (`module.prelude.no-shadow`). Their declaring module is the source.
    if test_module {
        return;
    }
    for (module, list) in TEST_PRELUDE {
        if m.path == *module {
            continue;
        }
        for name in *list {
            let sym = names.syms.intern(name);
            for h in heads
                .iter()
                .filter(|h| h.name == sym && h.local.is_none() && h.test.is_none())
            {
                let msg = format!("`{name}` shadows a prelude name");
                diags.error(Code::PreludeNameShadow, m.src.span(h.node), &msg);
            }
        }
    }
}

/// An associated type declared in a trait or bound in an impl body.
/// An associated type member: its name, its def, its value in an
/// implementation, and its bounds in a trait (`trait.assoc.bound-decl`).
/// An associated type's name, definition, value and bounds, with each
/// bound's written lifetimes as [`Lower::with_slots`] records them.
/// An associated type member: its name, definition, assigned type (an
/// implementation's) and the lifetime of each reference slot that type
/// writes, and its bounds (a trait's) with the lifetimes each writes.
type AssocDecl = (Symbol, DefId, Option<Ty>, Vec<u16>, Vec<Ty>, Vec<Vec<u16>>);

/// A bound's trait and its arguments, defaults filled.
type BoundRef = (DefId, TyList);

/// A same-unit alias's parameter kinds, expanded body and the declared
/// lifetime of each body reference slot.
type AliasBody = (Vec<bool>, Ty, Vec<u16>);

/// What a slot path of [`fold_slot_paths`] meets in an alias body: a
/// parameter of the alias, by index, or a local reference.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotItem {
    Param(u16),
    Ref,
}

/// Folds what `t`'s slot paths meet, in [`Types::ref_slots`] order:
/// through a reference of either kind, `mut`, an optional, a tuple's
/// elements and rest and a type's arguments. A node's value is `leaf` of
/// the node, then each part's value joined on in written order; a part
/// that holds no parameter, reference or opaque type is skipped whole.
/// Each distinct node is folded once, from its parts' values, so a type
/// the pool shares (`type A{i}[S] = (A{i-1}[S], A{i-1}[S])`) costs its
/// distinct nodes, not its `2^i` paths (#1984). `join` refuses a value
/// past its caller's bound, and the fold then answers `None`. The walk
/// keeps its own stack: a type nested 20,000 deep, as a chain of aliases
/// makes, is no native recursion.
fn fold_slot_paths<V: Clone + Default>(
    pool: Types<'_>,
    t: Ty,
    leaf: impl Fn(&TyData) -> V,
    join: impl Fn(&mut V, &V) -> bool,
) -> Option<V> {
    fn parts(pool: Types<'_>, d: &TyData) -> Vec<Ty> {
        match *d {
            TyData::Ref { inner, .. } => vec![inner],

            TyData::Adt(_, args)
            | TyData::TraitValue { args, .. }
            | TyData::Closure { captures: args, .. } => pool.list_items(args).to_vec(),
            // No path to a reference slot goes through these.
            TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Fn { .. }
            | TyData::Opaque { .. }
            | TyData::Param(_)
            | TyData::Const(_)
            | TyData::Assoc { .. }
            | TyData::Infer(_)
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => Vec::new(),
        }
    }
    let mut done: HashMap<Ty, V> = HashMap::default();
    // `(node, entered)`: a node is entered, then folded once its parts are.
    let mut stack = vec![(t, false)];
    while let Some((n, entered)) = stack.pop() {
        if done.contains_key(&n) {
            continue;
        }
        if !(pool.has_param(n) || pool.has_ref(n) || pool.has_opaque(n)) {
            done.insert(n, V::default());
            continue;
        }
        let d = pool.get(n);
        let ps = parts(pool, &d);
        if entered || ps.is_empty() {
            crate::work::slot_path_node();
            let mut v = leaf(&d);
            for p in &ps {
                if !join(&mut v, &done[p]) {
                    return None;
                }
            }
            done.insert(n, v);
        } else {
            stack.push((n, true));
            stack.extend(ps.into_iter().map(|p| (p, false)));
        }
    }
    done.remove(&t)
}

/// The items `t`'s slot paths meet, in order, where `item` names one;
/// `None` past `cap` of them.
fn slot_items(
    pool: Types<'_>,
    t: Ty,
    cap: usize,
    item: impl Fn(&TyData) -> Option<SlotItem>,
) -> Option<Vec<SlotItem>> {
    fold_slot_paths(
        pool,
        t,
        |d| item(d).into_iter().collect::<Vec<_>>(),
        |v, part| {
            v.extend_from_slice(part);
            v.len() <= cap
        },
    )
}

/// A type parameter in scope.
#[derive(Clone)]
struct TyParam {
    name: Symbol,
    ty: Ty,
    /// Each bound's trait with its (default-filled) arguments.
    bounds: Vec<BoundRef>,
    /// Its bounds are not lowered yet: whether one is `Tuple` is not known.
    pending: bool,
    /// A bound names no trait, already reported: a projection from it
    /// adds no second error.
    poisoned: bool,
}

impl TyParam {
    fn new(name: Symbol, ty: Ty) -> Self {
        TyParam {
            name,
            ty,
            bounds: Vec::new(),
            pending: false,
            poisoned: false,
        }
    }
}

impl Entry for TyParam {
    fn name(&self) -> Symbol {
        self.name
    }
    fn ty(&self) -> Option<Ty> {
        Some(self.ty)
    }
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

/// The generic parameters in scope while lowering one header, each kind
/// indexed by name, so a use finds its parameter in O(1) (#1857).
#[derive(Clone, Default)]
struct Gen {
    /// Type parameters in scope.
    tys: Scoped<TyParam>,
    rows: Scoped<(Symbol, RowParamRef)>,
    /// Const parameters in scope: name, stable slot, declared scalar type,
    /// and declaration span for kind diagnostics.
    consts: Scoped<(Symbol, ParamRef, Ty, Span)>,
    /// Lifetime variables in scope, spelled with their `'`
    /// (`types.lifetime.scope`).
    lifetimes: Scoped<Symbol>,
    /// A lifetime past `hd_base::limits::GENERIC_PARAMS` was declared in
    /// scope and reported: it and every later one are left out, and a
    /// lifetime name not in scope reports nothing more.
    lifetimes_past: bool,
    /// Where each type parameter's name is declared.
    decls: Scoped<(Symbol, Span)>,
    /// Non-lifetime parameters in declaration order, including enclosing
    /// scopes. Types and consts both use Param; rows wrap their slot in Row.
    opaque_params: Vec<(ParamRef, bool)>,
    /// Share the argument list across opaque occurrences in one scope.
    opaque_cache: Cell<Option<(usize, Option<Ty>, TyList)>>,
    self_ty: Option<Ty>,
    /// The lifetime of each reference slot of an implementation's target,
    /// which `self` and `Self` take (`ref.lifetime.struct.impl`).
    self_slots: Vec<u16>,
    self_trait: Option<BoundRef>,
}

impl Gen {
    /// Adds one header's bindings while retaining the enclosing scope's
    /// entries and bounds. Signature lowering appends entries; only the
    /// bounds of newly appended type parameters are filled in place.
    fn with_scope<R>(&mut self, lower: impl FnOnce(&mut Self) -> R) -> R {
        let lengths = (
            self.tys.len(),
            self.rows.len(),
            self.consts.len(),
            self.decls.len(),
            self.lifetimes.len(),
        );
        let context = (self.self_ty, self.self_trait);
        let opaque_len = self.opaque_params.len();
        let opaque_cache = self.opaque_cache.get();
        let value = lower(self);
        self.tys.truncate(lengths.0);
        self.rows.truncate(lengths.1);
        self.consts.truncate(lengths.2);
        self.decls.truncate(lengths.3);
        self.lifetimes.truncate(lengths.4);
        self.opaque_params.truncate(opaque_len);
        self.opaque_cache.set(opaque_cache);
        (self.self_ty, self.self_trait) = context;
        value
    }

    fn opaque_args(&self, pool: Types<'_>) -> TyList {
        // A trait method also captures Self, even when its bound omits it.
        let self_ty = self.self_trait.and(self.self_ty);
        let len = self.opaque_params.len();
        if let Some((known_len, known_self, args)) = self.opaque_cache.get()
            && known_len == len
            && known_self == self_ty
        {
            return args;
        }
        let mut args = Vec::with_capacity(len + usize::from(self_ty.is_some()));
        args.extend(self_ty);
        for &(param, row) in &self.opaque_params {
            crate::work::opaque_argument();
            args.push(if row {
                pool.intern_ty(&TyData::Row(pool.row(&RowData {
                    keys: Vec::new(),
                    params: vec![RowParamRef {
                        owner: param.owner,
                        index: param.index,
                    }],
                })))
            } else {
                pool.intern_ty(&TyData::Param(param))
            });
        }
        let args = pool.list(&args);
        self.opaque_cache.set(Some((len, self_ty, args)));
        args
    }
}

/// A result being lowered: the parameters, their reference slot count,
/// and the field paths written so far (`ref.result.path.form`).
type ResultPaths = (Vec<(Symbol, Ty)>, usize, Vec<ResultPath>);

/// A local declaration's view of the declarations around it: their
/// generic lists and whether an impl or trait is among them. The names
/// are hashed on the first lookup, which only a name that reached nothing
/// makes, so a header with no such name pays nothing for them.
#[derive(Default)]
struct Outer {
    lists: Vec<hd_base::NodeIdx>,
    has_self: bool,
    names: OnceCell<HashSet<Symbol>>,
}

struct Lower<'a, 'r, 'x> {
    r: &'a Resolver<'r, 'x>,
    names: Names<'r>,
    src: Src<'a>,
    module: &'a str,
    scope: &'a ModuleScope,
    kinds: &'a Kinds,
    diags: &'a mut DiagBuf,
    /// The named function whose return annotation is being lowered and
    /// the next opaque occurrence, in source order, and whether its
    /// opaque results borrow from a local reference parameter
    /// (`types.opaque.borrows`).
    opaque_result: Option<(DefId, u32, bool)>,
    /// While a result type is lowered (`ref.result.path.form`).
    result_paths: Option<ResultPaths>,
    /// Type parameters already reported as used in a row: one error per
    /// parameter, at its first use.
    kind_reported: HashSet<u32>,
    /// While a signature's parameter or result type is lowered: the
    /// lifetime of each local reference slot so far (`FnSig::lifetimes`).
    slots: Option<Vec<u16>>,
    /// The lifetimes the inputs and result of each function type lowered
    /// so far write, in [`hd_types::Types::fn_written_slots`] order, for
    /// [`FnSig::fn_lifetimes`] and [`Field::fn_lifetimes`].
    fn_written: Vec<u16>,
    /// Alongside `slots`: the lifetime each `Suspend` names, 0 when
    /// omitted, after its type argument's (`ref.dep.suspension.lifetime`).
    held: Option<Vec<u16>>,
    /// While a field's type is lowered (`ref.local.escape.field`).
    in_field: bool,
    /// The module's block-local declarations.
    locals: &'a crate::Locals,
    /// The byte where the header being lowered is declared: the local
    /// declarations whose extent holds it are in scope.
    at: u32,
    /// For a local declaration: the type, const and row parameters (and
    /// `Self`) of the declarations around it.
    outer: Outer,
    /// For a local declaration that names one of them: the generic lists
    /// of the declarations around it, whose type parameters lead its own
    /// (`names.local-type.refs`, [`Lower::outer_generics_at`]).
    outer_lists: Vec<hd_base::NodeIdx>,
    /// For a local declaration: the innermost impl or trait around it,
    /// whose `Self` it names when it has none of its own
    /// (`names.self-type.impl`, `names.local-type.refs`).
    outer_self: Option<hd_base::NodeIdx>,
    /// The trait whose Self is carried by the visible capture context.
    outer_trait: Option<hd_base::NodeIdx>,
    /// For a local declaration that takes the parameters around it inside
    /// a trait: it takes the trait's `Self` too, as a leading parameter
    /// named `Self` (`names.local-type.refs`), since `Self` there is the
    /// eventual implementing type.
    outer_takes_self: bool,
    /// The chain edges of this unit's `@track_caller` functions: a
    /// function, and a function of this unit its body may call, which it
    /// passes its call site on to (`fn.caller.chain`). [`caller_chains`]
    /// follows them once every module is lowered.
    chains: Vec<(DefId, DefId)>,
}

impl Lower<'_, '_, '_> {
    /// Whether `name` is a parameter, or the `Self`, of a declaration
    /// around this local one ([`Outer`]): one hash probe per use, after one
    /// pass over the enclosing lists.
    fn is_outer(&self, name: Symbol) -> bool {
        let o = &self.outer;
        if o.lists.is_empty() && !o.has_self {
            return false;
        }
        let names = o.names.get_or_init(|| {
            let mut names: HashSet<Symbol> = parameter_names(&self.src, &o.lists)
                .map(|t| self.sym_token(t))
                .collect();
            if o.has_self {
                names.insert(self.sym("Self"));
            }
            crate::work::outer_names(names.len());
            names
        });
        crate::work::outer_probe();
        names.contains(&name)
    }

    /// Enters head `h`. The local declarations in scope are those visible
    /// where it is declared, itself included, and a local one sees the
    /// type, const and row parameters of the declarations around it, local
    /// functions' included (`names.local-type.refs`). A local struct,
    /// enum, newtype or alias takes them as its leading parameters, as a
    /// local impl of one does ([`Self::outer_generics_at`]).
    fn enter(&mut self, h: &Head<'_>) {
        self.at = self.src.span(h.node).lo;
        self.r.use_at.set((h.def, 0, 1));
        let scope = match h.local {
            Some(_) => self
                .r
                .enclosing(self.module, &self.src, self.locals)
                .of(self.at),
            None => EnclosingScope::default(),
        };
        self.outer = Outer {
            lists: scope.raw_lists,
            has_self: scope.self_owner.is_some(),
            names: OnceCell::new(),
        };
        self.outer_self = scope.self_owner;
        self.outer_trait = scope.trait_self;
        let takes = h.kind != HeadKind::Fn;
        self.outer_takes_self = takes && scope.trait_self.is_some();
        self.outer_lists = if takes { scope.lists } else { Vec::new() };
    }

    /// The trait whose Self the visible context captures, including
    /// through a local target inside an intervening impl.
    fn enclosing_trait(&self) -> Option<DefId> {
        let owner = self.src.parse.tree.node(self.outer_trait?);
        if owner.kind() != SyntaxKind::TraitDecl {
            return None;
        }
        let name = owner.name(&self.src.parse.tokens)?;
        let sym = self.src.symbol(name, self.names.syms);
        if let Some(local) = self.locals.at(sym, self.src.span(owner).lo) {
            return Some(local.def);
        }
        let b = self.scope.lookup(sym)?;
        (b.kind == BindingKind::Item).then(|| DefId::from_raw(b.value))
    }

    /// The type parameters of the declarations around a local one, which
    /// lead its own (`names.local-type.refs`): each list lowered again
    /// with the local declaration as their owner, so its header and body
    /// name them as its own. Their diagnostics are the enclosing
    /// declarations', reported there.
    ///
    /// Numbered from `base`: 1 for a trait, whose parameter 0 is `Self`.
    /// `def` names the parameters, `owner` owns their types (see
    /// [`Self::generics`]).
    fn outer_generics_at(
        &mut self,
        (def, owner): (DefId, DefId),
        base: u16,
        gn: &mut Gen,
    ) -> Vec<Generic> {
        let lists = std::mem::take(&mut self.outer_lists);
        let mark = self.diags.mark();
        let mut out: Vec<Generic> = Vec::new();
        if self.outer_takes_self {
            // The enclosing trait's `Self`, the eventual implementing type.
            let name = self.sym("Self");
            let index = base;
            self.names
                .paths
                .set_param_name(hd_base::PathId::from_raw(def.raw()), index, "Self");
            let t = self
                .names
                .pool
                .intern_ty(&TyData::Param(ParamRef { owner, index }));
            gn.tys.push(TyParam::new(name, t));
            gn.opaque_params.push((ParamRef { owner, index }, false));
            out.push(Generic::plain(name));
        }
        for &gl in &lists {
            let gl = self.src.parse.tree.node(gl);
            let offset = base.saturating_add(u16::try_from(out.len()).unwrap_or(u16::MAX));
            out.extend(self.generics(Some(gl), (def, owner), offset, gn));
        }
        // The taken `Self` implements its trait, at the trait's parameters
        // as taken here, so a local impl's body can call its methods.
        if self.outer_takes_self
            && let Some(tr) = self.enclosing_trait()
            && let Some(names) = self
                .r
                .with_generics(tr, |g| g.iter().map(|g| g.name).collect::<Vec<_>>())
        {
            let args: Vec<Ty> = names
                .iter()
                .map(|n| gn.tys.last(*n).map_or(Ty::POISON, |t| t.ty))
                .collect();
            let args = self.names.pool.list(&args);
            let bound = self.names.pool.intern_ty(&TyData::TraitValue {
                def: tr,
                args,
                bindings: vec![],
            });
            out[0].bound = Some(tr);
            out[0].bounds = vec![bound];
            if let Some(t) = gn
                .tys
                .last_index(out[0].name)
                .and_then(|i| gn.tys.get_mut(i))
            {
                t.bounds.push((tr, args));
            }
        }
        self.diags.truncate(mark);
        self.outer_lists = lists;
        for g in &mut out {
            g.outer = true;
        }
        out
    }

    /// The parameters of a declaration: those it takes from around it,
    /// then its own list `gl`.
    fn own_generics(&mut self, gl: Option<NodeRef<'_>>, def: DefId, gn: &mut Gen) -> Vec<Generic> {
        self.own_generics_as(gl, (def, def), gn)
    }

    /// [`Self::own_generics`], with the parameters' types owned by `owner`
    /// and named under `def`: an alias's are positional
    /// ([`crate::KnownItems::alias_params`]).
    fn own_generics_as(
        &mut self,
        gl: Option<NodeRef<'_>>,
        (def, owner): (DefId, DefId),
        gn: &mut Gen,
    ) -> Vec<Generic> {
        let mut out = self.outer_generics_at((def, owner), 0, gn);
        let offset = u16::try_from(out.len()).unwrap_or(u16::MAX);
        out.extend(self.generics(gl, (def, owner), offset, gn));
        out
    }

    /// A written use of `def` with its written arguments `args`, after
    /// the arguments of the parameters it takes from around it: each the
    /// type, const or row parameter of the same name in scope here. `None` when it takes
    /// none. A const or row parameter is in scope in a local impl whose
    /// local target takes it: `impl Held` inside `fn measure[N < const i32]`
    /// (conformance `a-local-type-names-an-enclosing-const-parameter`) or
    /// inside `fn run[$ R]` (`a-local-row-holder-method-uses-the-enclosing-context`).
    /// One not in scope is an enclosing parameter a local impl does
    /// not take (`names.local-type.refs.impl`), reported at `span`.
    fn with_outer_args(
        &mut self,
        def: DefId,
        gn: &Gen,
        args: &[Ty],
        span: Span,
    ) -> Option<Vec<Ty>> {
        let names: Vec<Symbol> = self.r.with_generics(def, |g| {
            g.iter().take_while(|g| g.outer).map(|g| g.name).collect()
        })?;
        if names.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(names.len() + args.len());
        let self_sym = self.names.syms.intern("Self");
        for n in names {
            if let Some(t) = gn.tys.last(n) {
                out.push(t.ty);
            } else if n == self_sym
                && let Some(t) = gn.self_ty
            {
                // The enclosing trait's `Self`, in its own body.
                out.push(t);
            } else if let Some((_, slot, _, _)) = gn.consts.last(n) {
                out.push(self.names.pool.intern_ty(&TyData::Param(*slot)));
            } else if let Some((_, r)) = gn.rows.last(n) {
                let pool = self.names.pool;
                let row = pool.row(&hd_types::RowData {
                    keys: vec![],
                    params: vec![*r],
                });
                out.push(pool.intern_ty(&TyData::Row(row)));
            } else {
                // A local type and an impl around which take parameters
                // from the same declarations take the same ones, so only
                // an impl taking fewer than are around it reaches here.
                let msg = format!(
                    "`{}` takes the enclosing parameter `{}`, which this local impl does not take; a local impl names an enclosing parameter only through its local target or trait",
                    self.names.display_name(def),
                    self.names.text(n)
                );
                self.diags.error(Code::LocalImplOuterParameter, span, &msg);
                out.push(Ty::POISON);
            }
        }
        out.extend_from_slice(args);
        Some(out)
    }

    /// Whether the module belongs to the standard library, which is the
    /// one package allowed to implement a sealed trait.
    fn in_std(&self) -> bool {
        self.module.split('.').next() == Some("std")
    }

    fn sym(&self, text: &str) -> Symbol {
        self.names.syms.intern(text)
    }

    /// The written lifetimes of every function type in `ty`, just
    /// lowered (`fn.type.lifetime.call.written`); empty when none writes
    /// one. A type an alias expands to holds function types this
    /// lowering did not record, so a record that does not cover `ty`'s
    /// [`hd_types::Types::fn_written_slots`] is dropped: no position of it
    /// can be trusted.
    fn take_fn_written(&mut self, ty: Ty) -> Vec<u16> {
        let lts = std::mem::take(&mut self.fn_written);
        if lts.iter().all(|&l| l == 0) || lts.len() != self.names.pool.types().fn_written_slots(ty)
        {
            return Vec::new();
        }
        lts
    }

    fn sym_token(&self, token: hd_base::TokenIdx) -> Symbol {
        self.src.symbol(token, self.names.syms)
    }

    fn import_hint(&self, name: &str) -> crate::iface::ImportHint {
        if self.in_std() {
            return crate::iface::ImportHint::default();
        }
        self.r.cx.world.import_hints().hint(name)
    }

    fn segments(&self, n: NodeRef<'_>) -> Vec<(String, hd_base::TokenIdx)> {
        n.direct_tokens()
            .filter(|t| {
                matches!(
                    self.src.tkind(*t),
                    Some(TokenKind::Ident | TokenKind::RawIdent | TokenKind::KwSelfType)
                )
            })
            .map(|t| (self.src.text(t).to_owned(), t))
            .collect()
    }

    /// Whether a name was bound by a failed `use` (an earlier error).
    fn is_poisoned(&self, sym: Symbol) -> bool {
        self.locals.at(sym, self.at).is_none()
            && self
                .scope
                .lookup(sym)
                .is_some_and(|b| b.kind == BindingKind::Poison)
    }

    /// The declaration a (possibly qualified) name reaches.
    fn resolve_path(
        &mut self,
        segs: &[(String, hd_base::TokenIdx)],
        span: Span,
    ) -> Option<(DefId, HeadKind)> {
        let (first, token) = segs.first()?;
        let first_sym = self.sym_token(*token);
        if self.is_poisoned(first_sym) {
            return None;
        }
        // A local declaration in scope here shadows the module's names.
        if segs.len() == 1
            && let Some(l) = self.locals.at(first_sym, self.at)
        {
            return Some((l.def, l.kind));
        }
        let b = self.scope.lookup(first_sym);
        if segs.len() == 1 {
            return match b {
                Some(Binding {
                    kind: BindingKind::Item,
                    value,
                }) => {
                    let d = DefId::from_raw(value);
                    let k = self
                        .kinds
                        .get(&d)
                        .copied()
                        .or_else(|| self.r.item(d).and_then(|i| i.kind()))?;
                    Some((d, k))
                }
                _ => None,
            };
        }
        let Some(Binding {
            kind: BindingKind::Module,
            value,
        }) = b
        else {
            let msg = format!("`{first}` is not defined");
            self.diags.error(Code::UnknownName, span, &msg);
            return None;
        };
        let mut module = self.scope.modules.get(value as usize)?.clone();
        // A `use` of a module brings in that module alone, not its children
        // (`module.path.no-child-import`, `module.path.no-std-child-import`);
        // only a root module's name leads to them.
        if segs.len() > 2 && module.contains('.') {
            let msg = format!("`{first}` does not bring in the child modules of `{module}`");
            self.diags.error(Code::UnknownImport, span, &msg);
            return None;
        }
        for (s, _) in &segs[1..segs.len() - 1] {
            module.push('.');
            module.push_str(s);
        }
        // A root's name leads to its nested modules only where a use
        // could name them (`module.vis.parent`).
        if segs.len() > 2 {
            let world = self.r.cx.world;
            let path: Vec<&str> = module.split('.').collect();
            if let Some(k) = hd_project::hidden_prefix(self.module, &path, |p| world.published(p)) {
                let written: Vec<&str> = segs[..k.min(segs.len())]
                    .iter()
                    .map(|(s, _)| s.as_str())
                    .collect();
                let hidden = written.join(".");
                let parent = written[..written.len() - 1].join(".");
                let msg = format!(
                    "`{hidden}` is a child module of `{parent}`, which does not re-export it, so only `{parent}` and the modules below it may use it"
                );
                self.diags.error(Code::PrivateModule, span, &msg);
            }
        }
        let (last, token) = segs.last()?;
        let last_sym = self.sym_token(*token);
        match self.r.export(&module, last_sym) {
            Ok(x) => Some(x),
            Err(Code::ReExportLoop) => {
                let r = self.r;
                r.report_loop(&mut *self.diags, span, &module, last_sym);
                None
            }
            // A broken declaration (`grammar.recovery.item`).
            Err(Code::SyntaxError) => None,
            Err(code) => {
                let msg = export_failure(code, last, &module);
                self.diags.error(code, span, &msg);
                None
            }
        }
    }

    fn type_args(
        &mut self,
        n: NodeRef<'_>,
        gn: &Gen,
        def: DefId,
    ) -> (Vec<Ty>, Vec<(Symbol, Ty)>, Option<RowId>) {
        let mut args = Vec::new();
        let mut bindings = Vec::new();
        let mut row = None;
        let mut position = 0_usize;
        if let Some(al) = Src::child(n, SyntaxKind::TypeArgumentList) {
            for a in al.children() {
                let at = position;
                match a.kind() {
                    SyntaxKind::AssociatedTypeBinding => {
                        let Some(t) = a.name(&self.src.parse.tokens) else {
                            continue;
                        };
                        let name = self.sym_token(t);
                        let ty = self.ty(Src::type_child(a), gn);
                        bindings.push((name, ty));
                    }
                    // A row argument keeps its position: an alias's row
                    // parameter takes it (`req.row.alias.generic.use`).
                    SyntaxKind::RequirementRow => {
                        if self.const_slot(def, position) {
                            self.kind_mismatch(def, position, a, "a row");
                            args.push(Ty::POISON);
                        } else {
                            let r = self.row(Some(a), gn);
                            row = Some(r);
                            args.push(self.names.pool.intern_ty(&TyData::Row(r)));
                        }
                        position += 1;
                    }
                    SyntaxKind::ConstArgument => {
                        if let Slot::Const(want) = self.slot(def, position) {
                            args.push(self.lower_const_argument(a, gn, want));
                        } else {
                            self.kind_mismatch(def, position, a, "a const expression");
                            args.push(Ty::POISON);
                        }
                        position += 1;
                    }
                    // A row slot takes its row after `$` (`req.row.slot.bare`):
                    // a bare name there is that one kind error, before it can
                    // be lowered, and misread, as a type.
                    k if k.is_type() && self.row_slot(def, position) => {
                        bare_in_row_slot(
                            self.diags,
                            &self.src,
                            a,
                            self.names.display_name(def),
                            position,
                        );
                        args.push(Ty::POISON);
                        position += 1;
                    }
                    k if k.is_type() => {
                        if let Slot::Const(want) = self.slot(def, position) {
                            args.push(self.lower_const_argument(a, gn, want));
                        } else {
                            args.push(self.ty(Some(a), gn));
                        }
                        position += 1;
                    }
                    // ruled out: a match on a syntax kind; a node of another kind is no type argument.
                    _ => {}
                }
                if at == 1
                    && position == 2
                    && let Some(msg) = self.names.known.lane_count_error(
                        def,
                        || args.get(1).map(|&c| self.names.pool.get(c)),
                        || self.src.node_text(n).to_owned(),
                    )
                {
                    self.diags
                        .error(Code::SimdLaneCount, self.src.span(a), &msg);
                }
            }
        }
        (args, bindings, row)
    }

    /// The trait arguments of the bound sugar `Fn(A, B) -> O $ R`:
    /// `[(A, B), O, $ R]`. The parser keeps the whole form in one
    /// `NamedType`, with its inputs tuple and output as children.
    fn fn_trait_args(
        &mut self,
        n: NodeRef<'_>,
        gn: &Gen,
    ) -> (Vec<Ty>, Vec<(Symbol, Ty)>, Option<RowId>) {
        let pool = self.names.pool;
        let mut tys = n
            .children()
            .filter(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow);
        let input = self.ty(tys.next(), gn);
        let output = self.ty(tys.next(), gn);
        let row = Src::child(n, SyntaxKind::RequirementRow)
            .map_or(RowId::EMPTY, |r| self.row(Some(r), gn));
        (
            vec![input, output, pool.intern_ty(&TyData::Row(row))],
            vec![],
            Some(row),
        )
    }

    fn const_slot(&self, def: DefId, position: usize) -> bool {
        matches!(self.slot(def, position), Slot::Const(_))
    }

    /// The kind of the generic parameter of `def` at `position` among its
    /// non-lifetime parameters.
    fn slot(&self, def: DefId, position: usize) -> Slot {
        match self.r.const_params.get(&def) {
            Some(slots) => slots.get(position).copied().unwrap_or(Slot::Type),
            None => self
                .r
                .item(def)
                .and_then(|i| {
                    i.generics
                        .iter()
                        .filter(|g| !g.lifetime && !g.outer)
                        .nth(position)
                        .and_then(|g| g.const_type)
                })
                .map_or(Slot::Type, |p| Slot::Const(Some(p))),
        }
    }

    /// Whether the generic parameter of `def` at `position` among its
    /// non-lifetime parameters is a row parameter, whose argument is a row
    /// slot (`req.row.slot.list`, `req.row.slot.data`).
    fn row_slot(&self, def: DefId, position: usize) -> bool {
        self.param_is_row(def, position) == Some(true)
    }

    /// Whether the generic parameter of `def` at `position` among its
    /// non-lifetime parameters is a row parameter; `None` past the last.
    fn param_is_row(&self, def: DefId, position: usize) -> Option<bool> {
        match self.r.row_params.get(&def) {
            Some(rows) => rows.get(position).copied(),
            None => self
                .r
                .item(def)
                .and_then(|i| row_slot(&i.generics, position)),
        }
    }

    /// `argument`, a `found`, fills the slot of `def` at `position`, which
    /// takes another kind (`types.generic.const.argument.kind`).
    fn kind_mismatch(&mut self, def: DefId, position: usize, argument: NodeRef<'_>, found: &str) {
        let name = self.names.display_name(def);
        let expected = if self.const_slot(def, position) {
            "const"
        } else if self.row_slot(def, position) {
            "row"
        } else {
            "type"
        };
        let msg = crate::generic_kind_mismatch(position, name, expected, found);
        self.diags
            .error(Code::GenericKindMismatch, self.src.span(argument), &msg);
    }

    /// An argument in a const slot of declared type `want`
    /// (`types.generic.const.argument`): a bare const parameter is its
    /// [`TyData::Param`], and a closed const expression its evaluated
    /// [`TyData::Const`] (`types.generic.const.evaluate`). A bare type or
    /// row parameter is a kind error.
    fn lower_const_argument(&mut self, argument: NodeRef<'_>, gn: &Gen, want: Option<Prim>) -> Ty {
        if argument.kind() == SyntaxKind::NamedType {
            let segs = self.segments(argument);
            if let [(name, _)] = segs.as_slice() {
                let sym = self.sym(name);
                let kind = if gn.tys.contains(sym) {
                    Some("type")
                } else if gn.rows.contains(sym) {
                    Some("row")
                } else {
                    None
                };
                if let Some(kind) = kind {
                    let msg = format!(
                        "`{name}` is a {kind} parameter, not a const parameter or closed const expression"
                    );
                    self.diags
                        .error(Code::GenericKindMismatch, self.src.span(argument), &msg);
                    return Ty::POISON;
                }
            }
        }
        let src = self.src;
        let pool = self.names.pool;
        let mut declared = None;
        let tops = self.r.top_bindings(self.module, &src);
        let result = {
            let syms = self.names.syms;
            // A named constant's initializer sees only the module's top
            // level: no parameter or local of the use (`in_binding`).
            let mut lookup = |name: &str, in_binding: bool| {
                let sym = syms.intern(name);
                if !in_binding && let Some((_, slot, ty, _)) = gn.consts.first(sym) {
                    declared = Some(*ty);
                    return ConstName::Param(*slot);
                }
                if Prim::ALL.iter().any(|p| p.name() == name) {
                    return ConstName::Type;
                }
                if let Some(binding) = tops.get(&src, name) {
                    return binding;
                }
                let kind = self
                    .locals
                    .at(sym, self.at)
                    .filter(|_| !in_binding)
                    .map(|local| local.kind)
                    .or_else(|| {
                        let binding = self.scope.lookup(sym)?;
                        if binding.kind == BindingKind::Poison {
                            return None;
                        }
                        (binding.kind == BindingKind::Item).then(|| {
                            let def = DefId::from_raw(binding.value);
                            self.kinds
                                .get(&def)
                                .copied()
                                .or_else(|| self.r.item(def).and_then(|item| item.kind()))
                        })?
                    });
                match kind {
                    Some(HeadKind::Fn) => ConstName::Runtime,
                    Some(_) => ConstName::Type,
                    None if self.is_poisoned(sym) => ConstName::Poison,
                    None if !in_binding && self.is_outer(sym) => ConstName::Untaken,
                    None => ConstName::Unknown,
                }
            };
            crate::const_eval::const_argument(&src, argument, want, self.names.paths, &mut lookup)
        };
        match result {
            Ok(ConstArg::Value(v)) => pool.intern_ty(&TyData::Const(v)),
            Ok(ConstArg::Param(p)) => {
                // A bare parameter keeps its own declared type.
                if let (Some(want), Some(TyData::Prim(have))) =
                    (want, declared.map(|t| pool.get(t)))
                    && want != have
                {
                    let msg = format!(
                        "this const argument has type `{}`, but `{}` is expected",
                        have.name(),
                        want.name()
                    );
                    self.diags
                        .error(Code::TypeMismatch, self.src.span(argument), &msg);
                    return Ty::POISON;
                }
                pool.intern_ty(&TyData::Param(p))
            }
            Ok(ConstArg::Poison) => Ty::POISON,
            Err(e) => {
                self.diags
                    .error(e.code, self.src.span(argument), &e.message);
                Ty::POISON
            }
        }
    }

    /// A trait reference (a bound, a supertrait, an impl's trait, a `dyn`
    /// or a row key) as a trait-value type, its omitted trailing arguments
    /// filled from their defaults with `self_ty` as `Self`
    /// (`types.generic.default.written`). `self_ty` is `None` for a `dyn`
    /// type and a row key.
    fn trait_value(&mut self, n: NodeRef<'_>, gn: &Gen, self_ty: Option<Ty>) -> Option<Ty> {
        let segs = self.segments(n);
        let span = self.src.span(n);
        if let [(name, token)] = segs.as_slice()
            && gn.consts.contains(self.sym_token(*token))
        {
            let msg = format!("`{name}` is a const parameter, not a trait");
            self.diags.error(Code::GenericKindMismatch, span, &msg);
            return None;
        }
        if segs
            .first()
            .is_some_and(|s| self.is_poisoned(self.sym_token(s.1)))
        {
            return None;
        }
        let found = self.resolve_path(&segs, span);
        self.trait_value_from(n, gn, self_ty, found)
    }

    /// [`Self::trait_value`] once its name has resolved to `found`.
    fn trait_value_from(
        &mut self,
        n: NodeRef<'_>,
        gn: &Gen,
        self_ty: Option<Ty>,
        found: Option<(DefId, HeadKind)>,
    ) -> Option<Ty> {
        let segs = self.segments(n);
        let span = self.src.span(n);
        if let [(name, token)] = segs.as_slice()
            && gn.consts.contains(self.sym_token(*token))
        {
            let msg = format!("`{name}` is a const parameter, not a trait");
            self.diags.error(Code::GenericKindMismatch, span, &msg);
            return None;
        }
        let Some((def, kind)) = found else {
            let name = segs.last().map_or("", |s| s.0.as_str()).to_owned();
            // A row parameter around a local impl that does not take it
            // (`names.local-type.refs.impl`).
            if segs.len() == 1 && self.is_outer(self.sym(&name)) {
                let msg = format!(
                    "`{name}` is an enclosing parameter this local impl does not take; a local impl names an enclosing parameter only through its local target or trait"
                );
                self.diags.error(Code::LocalImplOuterParameter, span, &msg);
                return None;
            }
            if segs.len() == 1 {
                let hint = self.import_hint(&name);
                let msg = format!("no trait named `{name}`{}", hint.text);
                self.diags.error(Code::UnknownTrait, span, &msg);
                hint.add_fix(&self.src, self.diags);
            }
            return None;
        };
        if kind != HeadKind::Trait {
            let msg = format!(
                "no trait named `{}`: not a trait",
                segs.last().map_or("", |s| s.0.as_str())
            );
            self.diags.error(Code::UnknownTrait, span, &msg);
            return None;
        }
        let (args, written, _) = if (def == self.names.known.fn_trait
            || def == self.names.known.fn_mut_trait)
            && n.direct_token(&self.src.parse.tokens, TokenKind::Arrow)
                .is_some()
        {
            self.fn_trait_args(n, gn)
        } else {
            self.type_args(n, gn, def)
        };
        self.lifetime_args(n, (def, kind), gn);
        if let Some(max) = self.r.trait_arity(def)
            && args.len() > max
        {
            self.too_many_args(def, max, args.len(), span);
            return None;
        }
        if self.row_in_type_slot(def, &args, span) {
            return None;
        }
        let args = self.with_outer_args(def, gn, &args, span).unwrap_or(args);
        let args = self
            .r
            .fill_trait_args(def, self.names.pool.list(&args), self_ty);
        // A binding names an associated type the trait declares or
        // reaches through its supertraits (trait.binding.name-reach).
        let written = written
            .into_iter()
            .map(|(name, t)| (self.names.text(name).to_owned(), t))
            .collect();
        let (bindings, bad) = crate::assoc::resolve_bindings(
            self.names.pool.types(),
            self.r,
            (def, args, self_ty),
            written,
        );
        for b in bad {
            let (code, msg) = b.diagnostic(self.names.display_name(def));
            self.diags.error(code, span, &msg);
        }
        Some(self.names.pool.intern_ty(&TyData::TraitValue {
            def,
            args,
            bindings,
        }))
    }

    /// Two bounds of one list fix one associated type
    /// (`trait.binding.once.error`, `trait.binding.super.conflict`).
    fn bound_clashes(&mut self, self_ty: Ty, bounds: &[Ty], span: Span) {
        let pool = self.names.pool.types();
        for c in crate::assoc::bound_clashes(pool, self.r, self_ty, bounds) {
            let msg = crate::assoc::clash_message(&self.names, &c);
            self.diags
                .error(Code::DuplicateAssociatedBinding, span, &msg);
        }
    }

    /// A trait value type binds every associated type of its trait and
    /// supertraits (trait.dyn.binding.complete.reference-values, req.key.binding.complete).
    fn require_complete(&mut self, t: Ty, span: Span) {
        if let Some(msg) = crate::assoc::incomplete_message(&self.names, self.r, t) {
            self.diags.error(Code::InvalidDynType, span, &msg);
        }
    }

    fn trait_of(&self, t: Ty) -> Option<DefId> {
        self.names.pool.trait_value(t).map(|(def, _)| def)
    }

    fn row(&mut self, n: Option<NodeRef<'_>>, gn: &Gen) -> RowId {
        let Some(n) = n else { return RowId::EMPTY };
        let mut data = RowData::default();
        for c in n.children() {
            if c.kind() != SyntaxKind::NamedType {
                continue;
            }
            let segs = self.segments(c);
            if segs.len() == 1
                && let Some((_, p)) = gn.rows.first(self.sym_token(segs[0].1))
            {
                data.params.push(*p);
                continue;
            }
            if segs.len() == 1 && self.type_param_in_row(c, &segs[0], gn) {
                continue;
            }
            if segs
                .first()
                .is_some_and(|s| self.is_poisoned(self.sym_token(s.1)))
            {
                continue;
            }
            let found = self.resolve_path(&segs, self.src.span(c));
            if let Some((def, HeadKind::Alias)) = found {
                self.alias_in_row(c, def, gn, &mut data);
                continue;
            }
            if let Some(t) = self.trait_value_from(c, gn, None, found) {
                self.require_complete(t, self.src.span(c));
                let t = crate::assoc::with_super_bindings(self.names.pool.types(), self.r, t);
                data.keys.push(t);
            }
        }
        self.names.pool.row(&data)
    }

    /// `req.row.param.unmarked`: a type-kinded parameter written in a row.
    /// Reports whether `name` is such a parameter.
    fn type_param_in_row(
        &mut self,
        c: NodeRef<'_>,
        (name, token): &(String, hd_base::TokenIdx),
        gn: &Gen,
    ) -> bool {
        let sym = self.sym_token(*token);
        if let Some(&(_, _, _, decl)) = gn.consts.last(sym) {
            if self.kind_reported.insert(decl.lo) {
                let msg = format!(
                    "`{name}` is a const parameter used in a row; a row takes a `$` row parameter or a trait key"
                );
                self.diags
                    .error(Code::GenericKindMismatch, self.src.span(c), &msg);
            }
            return true;
        }
        let Some(&(_, decl)) = gn.decls.last(sym) else {
            return false;
        };
        if !self.kind_reported.insert(decl.lo) {
            return true;
        }
        let span = self.src.span(c);
        let msg = format!("`{name}` is a type parameter used in a row: declare it as `${name}`");
        self.diags.error(Code::GenericKindMismatch, span, &msg);
        let at = Span {
            hi: decl.lo,
            ..decl
        };
        self.diags.add_fix(
            &format!("declare `{name}` as a row parameter"),
            hd_diag::FixSafety::Exact,
            &[(at, "$")],
        );
        true
    }

    /// An alias written in a row (`req.row.alias.expand`): a row alias
    /// stands for its keys, which the row flattens in. A type alias names
    /// a type, never a key (`req.row.alias.type-alias.key`).
    fn alias_in_row(&mut self, c: NodeRef<'_>, def: DefId, gn: &Gen, data: &mut RowData) {
        let (args, _, _) = self.type_args(c, gn, def);
        let span = self.src.span(c);
        let t = self.expand_alias(def, &args, span);
        let name = self.names.display_name(def).to_owned();
        match self.names.pool.get(t) {
            TyData::Row(_) => data.keys.push(t),
            TyData::Poison => {}
            _ => {
                let msg = format!("no trait named `{name}`: not a trait");
                self.diags.error(Code::UnknownTrait, span, &msg);
            }
        }
    }

    /// An alias's body, and whether each of its generic parameters is a
    /// row parameter.
    fn alias_body(&self, def: DefId) -> Option<AliasBody> {
        if let Some(a) = self.r.aliases.borrow().get(&def) {
            return Some(a.clone());
        }
        match self.r.item(def) {
            Some(Item {
                data: ItemData::Alias { body, lifetimes },
                generics,
                ..
            }) => Some((generics.iter().map(|g| g.row).collect(), body, lifetimes)),
            _ => None,
        }
    }

    /// An alias applied to `args`: its body with them substituted, after
    /// each argument's kind is checked against its parameter's
    /// (`req.row.alias.generic.kind`, `req.row.slot.dollar`).
    fn expand_alias(&mut self, def: DefId, args: &[Ty], span: Span) -> Ty {
        let pool = self.names.pool;
        // `lower_aliases` lowers each alias before the declarations that
        // name it, so only an alias of a reported `alias-cycle` is missing.
        let Some((rows, body, _)) = self.alias_body(def) else {
            return Ty::POISON;
        };
        // A row slot's argument is a row or, once reported where it is
        // written, poison ([`Self::bare_in_row_slot`]); only a row in a
        // type slot is left to report.
        if args
            .iter()
            .zip(&rows)
            .any(|(a, row)| !*row && matches!(pool.get(*a), TyData::Row(_)))
        {
            let name = self.names.display_name(def);
            let msg = format!("`{name}` takes a type here, not a row");
            self.diags.error(Code::GenericKindMismatch, span, &msg);
            return Ty::POISON;
        }
        crate::instantiate_alias(pool.types(), self.names.known.alias_params, body, args)
    }

    /// Keeps `def[args]` for stage B when `def` bounds a parameter, as
    /// expansion leaves no trace of it (`trait.bound.unsatisfied`): one
    /// push per use, O(the alias's parameters and bounds) to substitute.
    fn record_alias_use(&self, def: DefId, args: &[Ty]) {
        let (item, slot, _) = self.r.use_at.get();
        // Types lowered outside an item's header (a supertrait pass, a
        // broken declaration) belong to no item's check.
        if item == DefId::NONE {
            return;
        }
        // The goals: each non-default argument with each of its
        // parameter's bounds, the arguments substituted by position
        // (`types.generic.default.bound`); the alias's own interface entry
        // may be private, so stage B gets them here.
        let pool = self.names.pool;
        let params = self.names.known.alias_params;
        let goals_of = |gs: &[Generic]| -> Vec<(u16, Ty, Ty)> {
            let mut goals = Vec::new();
            for (i, g) in gs
                .iter()
                .enumerate()
                .filter(|(_, g)| !g.row && !g.bounds.is_empty())
            {
                let Some(&arg) = args.get(i) else { continue };
                if g.default
                    .is_some_and(|d| arg == crate::instantiate_alias(pool.types(), params, d, args))
                {
                    continue;
                }
                let at = u16::try_from(i).unwrap_or(u16::MAX);
                goals.extend(g.bounds.iter().map(|&b| {
                    (
                        at,
                        arg,
                        crate::instantiate_alias(pool.types(), params, b, args),
                    )
                }));
            }
            goals
        };
        let own = self.r.own_types.borrow().get(&def).map(|gs| goals_of(gs));
        let goals = own.unwrap_or_else(|| {
            self.r
                .item(def)
                .map_or_else(Vec::new, |it| goals_of(&it.generics))
        });
        if goals.is_empty() {
            return;
        }
        self.r
            .alias_uses
            .borrow_mut()
            .entry(item)
            .or_default()
            .push(crate::AliasUse { slot, goals });
    }

    /// Lowers the written type at `slot` of the current item
    /// ([`Resolver::use_at`]).
    fn ty_in_slot(&mut self, slot: u32, n: Option<NodeRef<'_>>, gn: &Gen) -> Ty {
        let (item, before, next) = self.r.use_at.get();
        self.r.use_at.set((item, slot, next));
        let t = self.ty(n, gn);
        self.r.use_at.set((item, before, next));
        t
    }

    fn ctor(
        &mut self,
        def: DefId,
        (kind, gn, referent): (HeadKind, &Gen, bool),
        args: &[Ty],
        row: Option<RowId>,
        span: Span,
    ) -> Ty {
        let pool = self.names.pool;
        if self.names.declared_in(def, self.names.known.ops_module) {
            let name = self.names.paths.segment(PathId::from_raw(def.raw()));
            if name == "Fn" || name == "SuspendFn" {
                let inputs = args.first().copied().unwrap_or(Ty::POISON);
                if !self.inputs_tuple(inputs, gn) {
                    let msg = format!(
                        "the inputs of `{name}` are a tuple type or a type parameter bounded by `Tuple`, as in `{name}[(A, B), O, $()]`"
                    );
                    self.diags.error(Code::GenericKindMismatch, span, &msg);
                    return Ty::POISON;
                }
                // Interning gives a tuple its parameter-per-element form,
                // a rest element the `List` it is (`fn.type.vararg-rest`).
                return pool.intern_ty(&TyData::Fn {
                    params: pool.list(&[inputs]),
                    result: args.get(1).copied().unwrap_or(Ty::VOID),
                    row: row.unwrap_or(RowId::EMPTY),
                    suspends: name == "SuspendFn",
                    inputs: Inputs::Tuple,
                    deps: hd_types::FnDeps::NONE,
                });
            }
        }
        // A written type omits its defaulted trailing arguments
        // (`types.generic.default.written`, `types.generic.default.bare`).
        let filled;
        let with_outer;
        let args = if matches!(
            kind,
            HeadKind::Alias | HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype
        ) {
            // A local type takes the parameters around it first
            // (`names.local-type.refs`); none is written.
            let written = args.len();
            with_outer = self.with_outer_args(def, gn, args, span);
            let args = with_outer.as_deref().unwrap_or(args);
            let taken = args.len() - written;
            let (f, missing, arity) = self.r.fill_type_args(def, kind == HeadKind::Alias, args);
            // `types.generic.too-long`: no more arguments than parameters.
            if let Some(max) = arity.filter(|max| args.len() > *max) {
                self.too_many_args(def, max - taken, written, span);
                return Ty::POISON;
            }
            // A parameter left without an argument or a default
            // (`types.generic.default.written-missing`).
            if let Some(param) = missing {
                let msg = format!(
                    "`{}` is written without its parameter `{param}`, which has no default",
                    self.names.display_name(def)
                );
                self.diags.error(Code::PartialGenericArguments, span, &msg);
                return Ty::POISON;
            }
            filled = f;
            filled.as_slice()
        } else {
            args
        };
        match kind {
            HeadKind::Alias => {
                self.record_alias_use(def, args);
                let t = self.expand_alias(def, args, span);
                // A row alias is row-kinded (`req.row.alias.type-or-key`).
                if matches!(pool.get(t), TyData::Row(_)) {
                    let name = self.names.display_name(def);
                    let msg = format!(
                        "`{name}` is a row alias, not a type: write it in a row after `$`, as in `$ {name}`"
                    );
                    self.diags.error(Code::GenericKindMismatch, span, &msg);
                    return Ty::POISON;
                }
                t
            }
            HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype => {
                // Each argument has the kind of its parameter
                // (`grammar.type.row-argument.kind`).
                if self.row_in_type_slot(def, args, span) {
                    return Ty::POISON;
                }
                pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(args)))
            }
            HeadKind::Trait => {
                let msg = format!("`{}` is a trait, not a type", self.names.display_name(def));
                self.diags.error(Code::TraitUsedAsType, span, &msg);
                let at = Span {
                    hi: span.lo,
                    ..span
                };
                let (message, prefix) = if referent {
                    ("insert `dyn` before the trait name", "dyn ")
                } else {
                    ("insert `&dyn` before the trait name", "&dyn ")
                };
                self.diags
                    .add_fix(message, hd_diag::FixSafety::Exact, &[(at, prefix)]);
                Ty::POISON
            }
            HeadKind::Fn | HeadKind::Impl | HeadKind::Binding => {
                let msg = format!(
                    "no type named `{}`: not a type",
                    self.names.display_name(def)
                );
                self.diags.error(Code::UnknownType, span, &msg);
                Ty::POISON
            }
        }
    }

    /// `types.generic.too-long`: a written type or trait with more
    /// arguments than its declaration has parameters.
    fn too_many_args(&mut self, def: DefId, max: usize, got: usize, span: Span) {
        let msg = format!(
            "`{}` takes {max} type arguments, not {got}",
            self.names.display_name(def)
        );
        self.diags.error(Code::ArgumentCount, span, &msg);
    }

    /// `Self` in a local declaration with none of its own: the target of
    /// the impl around it (`names.self-type.impl`), lowered here, where
    /// the impl's parameters are those the declaration takes from around
    /// it (`names.local-type.refs`). `None` outside an impl or trait.
    /// Inside a trait, `Self` is the eventual implementing type, which a
    /// local declaration takes as a leading parameter named `Self`.
    fn outer_self_ty(&mut self, gn: &Gen) -> Option<Ty> {
        let owner = self.src.parse.tree.node(self.outer_self?);
        if owner.kind() == SyntaxKind::TraitDecl {
            // The leading parameter a local declaration takes for it
            // (`outer_takes_self`).
            let sym = self.names.syms.intern("Self");
            return gn.tys.last(sym).map(|t| t.ty);
        }
        let target = owner.children().filter(|c| c.kind().is_type()).last()?;
        Some(self.ty(Some(target), gn))
    }

    /// Whether the named type `n`, `name`, which declares no generic
    /// parameters, writes a type argument list, which is then too long
    /// (`types.generic.too-long`).
    fn type_arguments_written(&mut self, n: NodeRef<'_>, name: &str) -> bool {
        if Src::child(n, SyntaxKind::TypeArgumentList).is_none() {
            return false;
        }
        let msg = format!("`{name}` takes no type arguments");
        self.diags
            .error(Code::ArgumentCount, self.src.span(n), &msg);
        true
    }

    fn named(&mut self, n: NodeRef<'_>, gn: &Gen, referent: bool) -> Ty {
        let segs = self.segments(n);
        let span = self.src.span(n);
        let Some((first, ft)) = segs.first().cloned() else {
            return Ty::POISON;
        };
        if segs.len() == 1 {
            if self.src.tkind(ft) == Some(TokenKind::KwSelfType) {
                let Some(self_ty) = gn.self_ty.or_else(|| self.outer_self_ty(gn)) else {
                    // `Self` outside a trait or impl body names nothing
                    // (`names.self-type.outside`).
                    let msg = "no type named `Self` here: `Self` names the implementing type inside a trait or impl";
                    self.diags.error(Code::UnknownType, span, msg);
                    return Ty::POISON;
                };
                if self.type_arguments_written(n, "Self") {
                    return Ty::POISON;
                }
                if let Some(slots) = &mut self.slots
                    && gn.self_slots.len() == self.names.pool.types().ref_slots(self_ty)
                {
                    slots.extend(&gn.self_slots);
                }
                return self_ty;
            }
            let sym = self.sym_token(ft);
            if let Some(t) = gn.tys.last(sym) {
                let t = t.ty;
                return if self.type_arguments_written(n, &first) {
                    Ty::POISON
                } else {
                    t
                };
            }
            if gn.rows.contains(sym) {
                let msg = format!(
                    "`{first}` is a row parameter, not a type: write it in a row after `$`, as in `$ {first}`"
                );
                self.diags.error(Code::GenericKindMismatch, span, &msg);
                return Ty::POISON;
            }
            if gn.consts.contains(sym) {
                let msg = format!(
                    "`{first}` is a const parameter, not a type: write it in a const generic argument"
                );
                self.diags.error(Code::GenericKindMismatch, span, &msg);
                return Ty::POISON;
            }
            let builtin = match first.as_str() {
                "never" => Some(Ty::NEVER),
                "void" => Some(Ty::VOID),
                _ => Prim::ALL
                    .iter()
                    .find(|p| p.name() == first)
                    .map(|p| Ty::prim(*p)),
            };
            if let Some(t) = builtin {
                return if self.type_arguments_written(n, &first) {
                    Ty::POISON
                } else {
                    t
                };
            }
        }
        if self.is_poisoned(self.sym_token(ft)) {
            return Ty::POISON;
        }
        let Some((def, kind)) = self.resolve_path(&segs, span) else {
            // A local struct, enum, newtype, alias or trait takes the type,
            // const and row parameters around it, and a local impl those its
            // local target or trait takes (`names.local-type.refs`, `enter`):
            // a name around it that is not in scope is one the impl does not
            // take (`names.local-type.refs.impl`).
            if segs.len() == 1 && self.is_outer(self.sym(&first)) {
                let msg = format!(
                    "`{first}` is an enclosing parameter this local impl does not take; a local impl names an enclosing parameter only through its local target or trait"
                );
                self.diags.error(Code::LocalImplOuterParameter, span, &msg);
                return Ty::POISON;
            }
            if segs.len() == 1 {
                let hint = self.import_hint(&first);
                let params: Vec<Symbol> = gn.tys.iter().map(|p| p.name).collect();
                let best = hint.text.is_empty().then(|| {
                    let kind = |d| {
                        self.kinds
                            .get(&d)
                            .copied()
                            .or_else(|| self.r.item(d)?.kind())
                    };
                    let scope = (&*self.scope, &*self.locals, self.at);
                    crate::iface::type_typo(&self.names, scope, Some(&params), &first, kind)
                });
                let best = best.flatten().map(str::to_owned);
                let did = hd_diag::suggest::did_you_mean(best.as_deref());
                let numeric = if hint.text.is_empty() {
                    crate::iface::numeric_type_hint(&first)
                } else {
                    ""
                };
                let msg = format!("no type named `{first}`{}{did}{numeric}", hint.text);
                self.diags.error(Code::UnknownType, span, &msg);
                hint.add_fix(&self.src, self.diags);
                self.diags
                    .add_typo_fix(self.src.token_span(ft), best.as_deref());
            }
            return Ty::POISON;
        };
        let before = self.slots.as_ref().map(Vec::len);
        // An opaque type in a type argument of a list, a map or a trait,
        // where no local reference may be, borrows nothing
        // (`types.opaque.borrows.position`).
        let known = &self.names.known;
        let borrows = self.opaque_result.map(|(_, _, b)| b);
        if kind == HeadKind::Trait || def == known.list || def == known.map {
            self.opaque_result = self.opaque_result.map(|(o, s, _)| (o, s, false));
        }
        let (args, bindings, row) = self.type_args(n, gn, def);
        if let (Some((o, s, _)), Some(b)) = (self.opaque_result, borrows) {
            self.opaque_result = Some((o, s, b));
        }
        let alias_arg_slots = (kind == HeadKind::Alias
            && (self.r.lifetime_count(def) != 0
                || self
                    .alias_body(def)
                    .is_some_and(|(_, _, lts)| lts.contains(&crate::iface::STATIC_LIFETIME))
                    && self.slots.as_ref().is_some_and(|slots| {
                        before.is_some_and(|at| slots[at..].iter().all(|&l| l == 0))
                    })))
        .then(|| {
            self.slots
                .as_ref()
                .and_then(|slots| before.map(|from| slots[from..].to_vec()))
        })
        .flatten();
        // Only a trait has associated types (trait.binding.non-trait).
        if matches!(kind, HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype)
            && let Some((name, _)) = bindings.first()
        {
            let msg = format!(
                "`{}` is not a trait, so it has no associated type `{}`",
                self.names.display_name(def),
                self.names.text(*name)
            );
            self.diags.error(Code::UnknownAssociatedType, span, &msg);
        }
        let t = self.ctor(def, (kind, gn, referent), &args, row, span);
        let lifetime_args = self.lifetime_args(n, (def, kind), gn);
        if let Some(before) = before {
            let placed_alias = alias_arg_slots.is_some_and(|arg_slots| {
                self.place_alias_slots(def, &args, &arg_slots, &lifetime_args, before, t)
            });
            // An alias may move or repeat its arguments, so a lifetime
            // written in one has no known slot, unless the alias keeps
            // them in order, as `Option[T]` does (`ref.lifetime.alias-in-order`).
            // Only a written lifetime has a slot to keep: with none among
            // the arguments' slots, the alias's slots are all unwritten
            // either way, and its order is not asked.
            let written = self
                .slots
                .as_ref()
                .is_some_and(|slots| slots[before..].iter().any(|l| *l != 0));
            if kind == HeadKind::Alias && !placed_alias && written && !self.alias_in_order(def) {
                self.unplaced_slots(n, before);
            }
            self.place_slots(n, before, t, true);
        }
        t
    }

    /// Whether the alias `def` uses each of its parameters once, in order,
    /// where it has reference slots, and adds none of its own, so the
    /// slots of its arguments are the slots of the type it names.
    ///
    /// The answer is kept per alias, and found by [`slot_items`], which
    /// folds each distinct node of the body once and stops past one more
    /// parameter than the alias has: a body that repeats its parameter
    /// `2^n` times (`type A{i}[S] = (A{i-1}[S], A{i-1}[S])`) costs its
    /// distinct nodes, not its `2^n` paths (#1984).
    fn alias_in_order(&self, def: DefId) -> bool {
        if let Some(&known) = self.r.in_order.borrow().get(&def) {
            return known;
        }
        let Some((rows, body, _)) = self.alias_body(def) else {
            return false;
        };
        let pool = self.names.pool.types();
        let owner = self.names.known.alias_params;
        let answer = pool.ref_slots(body) == 0
            && slot_items(pool, body, rows.len(), |d| match d {
                TyData::Param(p) if p.owner == owner => Some(SlotItem::Param(p.index)),
                _ => None,
            })
            .is_some_and(|seen| {
                seen.len() == rows.len()
                    && seen
                        .iter()
                        .enumerate()
                        .all(|(i, &p)| p == SlotItem::Param(u16::try_from(i).unwrap_or(u16::MAX)))
            });
        self.r.in_order.borrow_mut().insert(def, answer);
        answer
    }

    /// Reorders and repeats the written slots of a lifetime alias's type
    /// arguments, and instantiates each slot owned by one of the alias's
    /// lifetime parameters (`ref.lifetime.alias`).
    fn place_alias_slots(
        &mut self,
        def: DefId,
        args: &[Ty],
        written_slots: &[u16],
        lifetime_args: &[u16],
        before: usize,
        expanded: Ty,
    ) -> bool {
        let Some((_, body, body_lifetimes)) = self.alias_body(def) else {
            return false;
        };
        let Some(generics) = self.r.with_generics(def, <[Generic]>::to_vec) else {
            return false;
        };
        let filled = self.r.fill_type_args(def, true, args).0;
        let pool = self.names.pool.types();
        let mut at = 0_usize;
        let mut slots_by_param = Vec::new();
        for (position, (&arg, generic)) in filled.iter().zip(&generics).enumerate() {
            if generic.lifetime {
                continue;
            }
            let n = pool.ref_slots(arg);
            if position < args.len() {
                let end = at.saturating_add(n).min(written_slots.len());
                let mut slots = written_slots[at.min(end)..end].to_vec();
                slots.resize(n, 0);
                slots_by_param.push(slots);
                at = end;
            } else {
                slots_by_param.push(vec![0; n]);
            }
        }
        // Each item adds at least one slot: a parameter whose argument
        // has none is left out, so there are no more items than slots.
        let want = pool.ref_slots(expanded);
        let owner = self.names.known.alias_params;
        let Some(items) = slot_items(pool, body, want, |data| match data {
            TyData::Param(p)
                if p.owner == owner
                    && slots_by_param
                        .get(usize::from(p.index))
                        .is_some_and(|s| !s.is_empty()) =>
            {
                Some(SlotItem::Param(p.index))
            }
            TyData::Ref { counted: false, .. } => Some(SlotItem::Ref),
            // ruled out: a visitor over every part; only a parameter and a local reference have slots.
            _ => None,
        }) else {
            return false;
        };
        let mut declared_at = 0;
        let mut out = Vec::new();
        for item in items {
            match item {
                SlotItem::Param(p) => out.extend_from_slice(&slots_by_param[usize::from(p)]),
                SlotItem::Ref => {
                    let lifetime = body_lifetimes.get(declared_at).copied().unwrap_or(0);
                    declared_at += 1;
                    out.push(if lifetime == crate::iface::STATIC_LIFETIME {
                        lifetime
                    } else {
                        lifetime
                            .checked_sub(1)
                            .and_then(|l| lifetime_args.get(usize::from(l)).copied())
                            .unwrap_or(0)
                    });
                }
            }
        }
        if out.len() != want {
            return false;
        }
        let Some(slots) = &mut self.slots else {
            return false;
        };
        slots.truncate(before);
        slots.extend(out);
        true
    }

    /// `types.lifetime.declare`: each `'name` of a generic list joins the
    /// scope, in any order beside the list's type parameters
    /// (`types.lifetime.free-order`).
    /// Only a function's, an implementation's, a method's and a top-level
    /// struct's, enum's, trait's or alias's lifetimes are checked; declaring one
    /// elsewhere is an error until its checks land
    /// (`ref.lifetime.not-yet.local-or-newtype-owner`).
    fn declare_lifetimes(&mut self, gl: NodeRef<'_>, gn: &mut Gen) {
        let mut checked = None;
        for p in gl.children() {
            if p.kind() != SyntaxKind::LifetimeParameter {
                continue;
            }
            let Some(t) = p.direct_token(&self.src.parse.tokens, TokenKind::Lifetime) else {
                continue;
            };
            let name = self.sym_token(t);
            // types.limit.generic-params.error, reported on the first one
            // past it. A lifetime past the limit is left out, so no later
            // stage numbers past it, and costs no lookup.
            let full = gn.lifetimes.len() >= hd_base::limits::GENERIC_PARAMS as usize;
            if self.r.frozen.is_none() {
                let text = self.src.text(t);
                let checked = *checked.get_or_insert_with(|| self.lifetimes_checked(gl));
                // The parser reports `'static` (types.lifetime.static).
                if text == "'static" {
                    continue;
                }
                if full {
                    if !gn.lifetimes_past {
                        let msg = format!(
                            "`{text}` is lifetime parameter {} in scope here, past the limit of {}",
                            gn.lifetimes.len() + 1,
                            hd_base::limits::GENERIC_PARAMS,
                        );
                        self.diags
                            .error(Code::TooManyGenericParameters, self.src.span(p), &msg);
                    }
                } else if gn.lifetimes.contains(name) {
                    let msg = format!("`{text}` is already a lifetime in scope");
                    self.diags
                        .error(Code::DuplicateBinding, self.src.span(p), &msg);
                } else if !checked {
                    let msg = format!(
                        "lifetime `{text}` is not checked yet here; so far only functions, implementations, methods, structs, enums, traits and type aliases take lifetimes"
                    );
                    self.diags
                        .error(Code::ReferencesNotYetChecked, self.src.span(p), &msg);
                }
            }
            if full {
                gn.lifetimes_past = true;
                continue;
            }
            gn.lifetimes.push(name);
        }
    }

    /// The nodes from the root down to the declaration that owns the
    /// generic list `gl`.
    fn owner_path<'s>(&'s self, gl: NodeRef<'_>) -> Vec<NodeRef<'s>> {
        let x = gl.index().raw();
        let holder = |p: NodeRef<'s>| {
            p.children()
                .find(|c| c.index().raw() <= x && x < c.end().raw())
        };
        // The root's child that holds `gl`: the item index lists the root's
        // children in order (all but `use` and error nodes), so a binary
        // search finds it in O(log items), not a walk over every item
        // before it, which made lowering a module quadratic in its items.
        let at = &self.src.parse.items.at;
        let top = at
            .partition_point(|a| a.raw() <= x)
            .checked_sub(1)
            .map(|k| self.src.parse.tree.node(at[k]))
            .filter(|c| x < c.end().raw());
        let mut path = vec![self.src.root()];
        let mut next = top.or_else(|| holder(self.src.root()));
        while let Some(c) = next {
            if c.index() == gl.index() {
                break;
            }
            path.push(c);
            next = holder(c);
        }
        path
    }

    /// Whether `gl` is a top-level struct's, enum's, trait's or alias's generic
    /// list, whose lifetimes are generic parameters of the type
    /// (`ref.lifetime.struct`, `ref.lifetime.enum`, `ref.lifetime.trait`,
    /// `ref.lifetime.alias`).
    fn lifetime_generics(&self, gl: NodeRef<'_>) -> bool {
        matches!(self.owner_path(gl).as_slice(),
            [outer, owner] if (matches!(owner.kind(), SyntaxKind::StructDecl | SyntaxKind::EnumDecl | SyntaxKind::TraitDecl)
                || (owner.kind() == SyntaxKind::TypeDecl
                    && owner.direct_token(&self.src.parse.tokens, TokenKind::Eq).is_some()))
                && outer.kind() == SyntaxKind::Root)
    }

    /// Whether the lifetimes the generic list `gl` declares are checked
    /// (`ref.lifetime.declarations`): a top-level function's, an
    /// implementation's, a method's of an implementation or a trait, or
    /// a top-level struct's, enum's, trait's or alias's
    /// (`ref.lifetime.struct`, `ref.lifetime.enum`, `ref.lifetime.trait`,
    /// `ref.lifetime.alias`).
    fn lifetimes_checked(&self, gl: NodeRef<'_>) -> bool {
        if self.lifetime_generics(gl) {
            return true;
        }
        match self.owner_path(gl).as_slice() {
            [.., owner] if owner.kind() == SyntaxKind::ImplDecl => true,
            [outer, owner] if owner.kind() == SyntaxKind::FnDecl => {
                outer.kind() == SyntaxKind::Root
            }
            // A method: the implementation's or the trait's block holds it.
            [.., owner_decl, block, owner] if owner.kind() == SyntaxKind::FnDecl => {
                block.kind() == SyntaxKind::Block
                    && matches!(
                        owner_decl.kind(),
                        SyntaxKind::ImplDecl | SyntaxKind::TraitDecl
                    )
            }
            _ => false,
        }
    }

    /// The lifetime arguments written in the named type `n` of `def`: one
    /// per lifetime parameter or none. A signature records each one's slot,
    /// after the type arguments' slots, 0 for an elided one
    /// (`ref.lifetime.struct.elide`, `ref.lifetime.trait.position`,
    /// `ref.lifetime.alias`); in a field an elided one is a local reference
    /// escaping to the field.
    fn lifetime_args(
        &mut self,
        n: NodeRef<'_>,
        (def, kind): (DefId, HeadKind),
        gn: &Gen,
    ) -> Vec<u16> {
        let toks = &self.src.parse.tokens;
        let written: Vec<hd_base::TokenIdx> = Src::child(n, SyntaxKind::TypeArgumentList)
            .map(|l| {
                l.direct_tokens()
                    .filter(|&t| toks.kind(t) == TokenKind::Lifetime)
                    .collect()
            })
            .unwrap_or_default();
        let typed = matches!(
            kind,
            HeadKind::Struct | HeadKind::Enum | HeadKind::Trait | HeadKind::Alias
        );
        let want = if typed { self.r.lifetime_count(def) } else { 0 };
        let ids: Vec<u16> = written.iter().map(|&t| self.lifetime_of(t, gn)).collect();
        // `Suspend[R, 'a]`: one optional lifetime, for what the suspension
        // holds (`ref.dep.suspension.lifetime`).
        if def == self.names.known.suspend {
            if ids.len() > 1 && self.r.frozen.is_none() {
                let msg = "`Suspend` takes at most 1 lifetime argument";
                self.diags.error(Code::ArgumentCount, self.src.span(n), msg);
            }
            if let Some(held) = &mut self.held {
                held.push(ids.first().copied().unwrap_or(0));
            }
            return ids;
        }
        if self.r.frozen.is_none() {
            let name = self.names.display_name(def).to_owned();
            let span = self.src.span(n);
            if want == 0 && !written.is_empty() && !typed {
                let msg = "a lifetime argument is not checked yet here; so far only a struct, enum, trait or type alias takes one";
                self.diags.error(Code::ReferencesNotYetChecked, span, msg);
            } else if !written.is_empty() && written.len() != want {
                let s = if want == 1 { "" } else { "s" };
                let msg = format!(
                    "`{name}` takes {want} lifetime argument{s}, not {}",
                    written.len()
                );
                self.diags.error(Code::ArgumentCount, span, &msg);
            } else if written.is_empty() && want > 0 && self.in_field {
                let msg = format!(
                    "a local reference never escapes to a field, and `{name}` holds one; a field writes one of its declaration's lifetimes as the argument, as in `{name}[T, 'a]`"
                );
                self.diags.error(Code::LocalReferenceEscapes, span, &msg);
            }
        }
        if let Some(slots) = &mut self.slots {
            slots.extend((0..want).map(|k| ids.get(k).copied().unwrap_or(0)));
        }
        ids
    }

    /// The lifetime written directly in `n` (a reference type or a
    /// receiver): 0 when elided, else its 1-based place in scope. An
    /// undeclared one is `unknown-lifetime` (`types.lifetime.unknown`).
    fn lifetime(&mut self, n: NodeRef<'_>, gn: &Gen) -> u16 {
        let Some(t) = n.direct_token(&self.src.parse.tokens, TokenKind::Lifetime) else {
            return 0;
        };
        if n.direct_token(&self.src.parse.tokens, TokenKind::Dot)
            .is_some()
        {
            self.result_path(n, t);
            return 0;
        }
        self.lifetime_of(t, gn)
    }

    /// `ref.result.path.form`: `&'p.f T` in a result names reference parameter
    /// `p` and its fields, which the checker resolves; its slot elides.
    fn result_path(&mut self, n: NodeRef<'_>, t: hd_base::TokenIdx) {
        let toks = &self.src.parse.tokens;
        let fields: Vec<Symbol> = (n.direct_tokens())
            .filter(|&k| matches!(toks.kind(k), TokenKind::Ident | TokenKind::RawIdent))
            .map(|k| self.sym_token(k))
            .collect();
        let report = self.r.frozen.is_none();
        // A path that names no reference parameter still writes its slot.
        let mut path = ResultPath {
            slot: 0,
            param: u16::MAX,
            fields,
        };
        let slot = self.slots.as_ref().map_or(0, Vec::len);
        let (span, name) = (self.src.token_span(t), &self.src.text(t)[1..]);
        let Some((params, ins, out)) = &mut self.result_paths else {
            if report {
                let msg =
                    "a field path names a result's source only, as in `-> &'self.name string`";
                self.diags.error(Code::UnknownLifetime, span, msg);
            }
            return;
        };
        let pool = self.names.pool;
        let param = params.iter().position(|&(s, t)| {
            self.names.text(s) == name && matches!(pool.get(t), TyData::Ref { counted: false, .. })
        });
        let Some(param) = param else {
            if report {
                let msg = format!(
                    "`'{name}` names no `&` or `&mut` parameter, where a field path starts"
                );
                self.diags.error(Code::UnknownLifetime, span, &msg);
            }
            return out.push(path);
        };
        path.slot = u16::try_from(slot.saturating_sub(*ins)).unwrap_or(u16::MAX);
        path.param = u16::try_from(param).unwrap_or(u16::MAX);
        out.push(path);
    }

    /// [`Self::lifetime`] of the lifetime token `t`.
    fn lifetime_of(&mut self, t: hd_base::TokenIdx, gn: &Gen) -> u16 {
        let name = self.sym_token(t);
        if let Some(i) = gn.lifetimes.first_index(name) {
            return u16::try_from(i + 1).unwrap_or(u16::MAX);
        }
        if gn.lifetimes_past {
            // Past the limit, already reported: a name left out.
            return 0;
        }
        if self.src.text(t) == "'static" {
            // ref.static.form: the reserved static lifetime.
            return crate::iface::STATIC_LIFETIME;
        }
        if self.r.frozen.is_none() {
            let text = self.src.text(t);
            let msg = format!(
                "no lifetime named `{text}` here: declare it in the generic list, as in `['{}]`",
                &text[1..]
            );
            self.diags
                .error(Code::UnknownLifetime, self.src.token_span(t), &msg);
        }
        0
    }

    /// Lines the slots recorded since `before` up with the reference slots
    /// of `t`, lowered from `n`. Where they differ (a type alias, a
    /// counted reference), a written lifetime cannot be placed and is not
    /// checked yet; a function type records its own slots. A struct's
    /// defaulted arguments (`trailing`) add elided slots after the written
    /// ones.
    fn place_slots(&mut self, n: NodeRef<'_>, before: usize, t: Ty, trailing: bool) {
        let want = self.names.pool.types().ref_slots(t);
        let Some(slots) = &mut self.slots else { return };
        let have = slots.len() - before;
        if have == want {
            return;
        }
        if !(trailing && have < want) {
            self.unplaced_slots(n, before);
        }
        if let Some(slots) = &mut self.slots {
            slots.resize(before + want, 0);
        }
    }

    /// Drops the slots recorded since `before`; a written lifetime among
    /// them is not checked yet.
    fn unplaced_slots(&mut self, n: NodeRef<'_>, before: usize) {
        let Some(slots) = &mut self.slots else { return };
        let written = slots[before..].iter().any(|l| *l != 0);
        slots.truncate(before);
        // A field's unplaced lifetime is unknown, and its reads
        // conservative (`ref.lifetime.struct.read`).
        if written && self.r.frozen.is_none() && !self.in_field {
            self.diags.error(
                Code::ReferencesNotYetChecked,
                self.src.span(n),
                "a lifetime here is not checked yet",
            );
        }
    }

    /// Whether `t` may be the inputs argument of `Fn` or `SuspendFn`: a
    /// tuple type, or a type parameter bounded by `Tuple`
    /// (`fn.type.ctor.inputs-tuple`).
    fn inputs_tuple(&self, t: Ty, gn: &Gen) -> bool {
        inputs_tuple(self.names.pool.types(), t, |t| {
            gn.tys.of_ty(t).is_some_and(|p| {
                p.pending
                    || p.bounds
                        .iter()
                        .any(|(def, _)| *def == self.names.known.tuple)
            })
        })
    }

    fn ty(&mut self, n: Option<NodeRef<'_>>, gn: &Gen) -> Ty {
        self.ty_at(n, gn, false)
    }

    // `dyn Tr` describes a referent or an inherent implementation target;
    // it is never a sized value type in its own right.
    fn ty_at(&mut self, n: Option<NodeRef<'_>>, gn: &Gen, referent: bool) -> Ty {
        // A declaration never holds `_`: the parser reports it
        // (`types.generic.placeholder.not-type`) and resolution never runs on
        // a tree with syntax errors. Every owner of a requirement row reads
        // the row apart from its types.
        debug_assert!(
            n.is_none_or(|n| n.kind().type_form().is_some()),
            "not a declaration type"
        );
        let Some((n, form)) = n.and_then(|n| Some((n, n.kind().type_form()?))) else {
            return Ty::VOID;
        };
        let Some(before) = self.slots.as_ref().map(Vec::len) else {
            return self.ty_form(n, form, gn, referent);
        };
        let t = self.ty_form(n, form, gn, referent);
        self.place_slots(n, before, t, false);
        t
    }

    fn ty_form(&mut self, n: NodeRef<'_>, form: TypeForm, gn: &Gen, referent: bool) -> Ty {
        let pool = self.names.pool;
        let src = self.src;
        let known = self.names.known;
        let role = if referent {
            NameRole::Referent
        } else {
            NameRole::Type
        };
        let mut function = if form == TypeForm::Function {
            let outer = self.slots.replace(Vec::new());
            let held = self.held.take();
            let field = std::mem::replace(&mut self.in_field, false);
            Some((outer, held, field))
        } else {
            None
        };
        if form == TypeForm::Ref {
            let mutable = n
                .direct_token(&src.parse.tokens, TokenKind::KwMut)
                .is_some();
            let counted = n.direct_token(&src.parse.tokens, TokenKind::Star).is_some();
            let lifetime = self.lifetime(n, gn);
            if lifetime == crate::iface::STATIC_LIFETIME && mutable && self.r.frozen.is_none() {
                self.diags.error(Code::StaticReferenceMut, src.span(n),
                    "a static reference is read-only: `&'static mut T` is not a type, since a source that can change would need a count; write `&'static T`, or `*mut T` for a shared value that changes");
            }
            if !counted && let Some(slots) = &mut self.slots {
                slots.push(lifetime);
            }
        }
        let root = n.index();
        let result: Result<Ty, std::convert::Infallible> =
            ty_form(pool.types(), known, src, n, role, |n, role, input| {
                match input {
                    Err((code, message)) => {
                        self.diags.error(code, src.span(n), &message);
                        return Ok(Ty::POISON);
                    }
                    Ok(Some(mut data)) => {
                        if let TyData::Fn {
                            params,
                            result,
                            deps,
                            ..
                        } = &mut data
                            && let Some((outer, outer_held, in_field)) = function.take()
                        {
                            let written =
                                std::mem::replace(&mut self.slots, outer).unwrap_or_default();
                            self.held = outer_held;
                            self.in_field = in_field;
                            // The record of its own slots: each input's written
                            // lifetime, then each result slot's, an elided one taking
                            // the inputs' one written lifetime (`fn.type.lifetime.elide`),
                            // or 0 when they have none or more than one.
                            let n_in: usize = pool
                                .list_items(*params)
                                .iter()
                                .map(|&t| pool.types().ref_slots(t))
                                .sum();
                            let n_out = pool.types().ref_slots(*result);
                            let mut own = written.clone();
                            own.resize(n_in + n_out, 0);
                            let (ins, outs) = own.split_at_mut(n_in);
                            let one = match ins.split_first() {
                                Some((&l, rest)) if l != 0 && rest.iter().all(|&m| m == l) => l,
                                _ => 0,
                            };
                            for l in outs.iter_mut().filter(|l| **l == 0) {
                                *l = one;
                            }
                            self.fn_written.extend(own);
                            *deps = pool.types().fn_deps_written(
                                pool.list_items(*params),
                                *result,
                                &written,
                            );
                        }
                        let mut t = pool.intern_ty(&data);
                        if n.kind() == SyntaxKind::DynType {
                            t = crate::assoc::with_super_bindings(pool.types(), self.r, t);
                            self.require_complete(t, src.span(n));
                        }
                        return Ok(t);
                    }
                    Ok(None) => (),
                }
                if n.kind() == SyntaxKind::RequirementRow {
                    return Ok(pool.intern_ty(&TyData::Row(self.row(Some(n), gn))));
                }
                if n.index() != root {
                    return Ok(if role == NameRole::Trait {
                        self.trait_value(n, gn, None).unwrap_or(Ty::POISON)
                    } else {
                        self.ty_at(Some(n), gn, role == NameRole::Referent)
                    });
                }
                Ok(match n.kind() {
                    SyntaxKind::NamedType => self.named(n, gn, role == NameRole::Referent),
                    SyntaxKind::ImplType => {
                        let Some((owner, site, borrows)) = self.opaque_result else {
                            self.diags.error(
                                Code::TypeMismatch,
                                self.src.span(n),
                                "`impl Trait` needs a named function's return annotation",
                            );
                            return Ok(Ty::POISON);
                        };
                        // An opaque type in the bound's arguments borrows nothing.
                        self.opaque_result = Some((owner, site + 1, false));
                        let bound = Src::child(n, SyntaxKind::NamedType)
                            .and_then(|n| self.trait_value(n, gn, None))
                            .unwrap_or(Ty::POISON);
                        if let Some((o, s, _)) = self.opaque_result {
                            self.opaque_result = Some((o, s, borrows));
                        }
                        let args = gn.opaque_args(pool.types());
                        pool.intern_ty(&TyData::Opaque {
                            owner,
                            site,
                            borrows,
                            args,
                            bound,
                        })
                    }
                    SyntaxKind::ProjectionType => {
                        let base_node = n.children().find(|c| c.kind().is_type());
                        let base = self.ty(base_node, gn);
                        let Some(t) = n.name(&self.src.parse.tokens) else {
                            return Ok(Ty::POISON);
                        };
                        let name = self.sym_token(t);
                        // `Self::X` inside a trait leaves the trait's arguments
                        // implicit (each use instantiates them); `T::X` names the
                        // bound's arguments, defaults filled, so `T::Out` under
                        // `T < Add` is `<T as Add[T]>::Out`.
                        let mut cands: Vec<BoundRef> = gn
                            .self_trait
                            .filter(|_| Some(base) == gn.self_ty)
                            .into_iter()
                            .collect();
                        let param = gn.tys.of_ty(base);
                        if let Some(p) = param {
                            cands.extend(p.bounds.iter().copied());
                        }
                        // The projection names the trait that declares the
                        // associated type, which a bound may reach through its
                        // supertraits (`crates/hd_check/DESIGN.md` (trait solver) §4.1).
                        let mut decls: Vec<(DefId, TyList, DefId)> = Vec::new();
                        for &(tr, a) in &cands {
                            for d in self.assoc_decls(tr, a, Some(base), name) {
                                if !decls.iter().any(|x| x.2 == d.2) {
                                    decls.push(d);
                                }
                            }
                        }
                        if decls.len() > 1 {
                            let msg = format!(
                                "`{}` names an associated type that two bounds declare",
                                self.names.text(name)
                            );
                            self.diags
                                .error(Code::AmbiguousAssociatedType, self.src.span(n), &msg);
                        }
                        if decls.is_empty() && cands.is_empty() && param.is_some_and(|p| p.poisoned)
                        {
                            return Ok(Ty::POISON);
                        }
                        if decls.is_empty() {
                            // No bound declares the name: an associated-type
                            // error at the projection, not a fabricated member
                            // with knock-on errors below
                            // (`trait.assoc.no-type`). A type with no bound,
                            // a concrete one included, selects none either.
                            let msg = if cands.is_empty() {
                                format!(
                                    "`{}` projects from a type with no bound that declares it",
                                    self.names.text(name)
                                )
                            } else {
                                format!(
                                    "`{}` names no associated type that any bound declares",
                                    self.names.text(name)
                                )
                            };
                            self.diags
                                .error(Code::UnknownAssociatedType, self.src.span(n), &msg);
                            return Ok(Ty::POISON);
                        }
                        let (trait_, args, assoc) = decls[0];
                        pool.intern_ty(&TyData::Assoc {
                            assoc,
                            trait_,
                            self_ty: base,
                            args,
                        })
                    }
                    SyntaxKind::ContextType => self.context_ty(n, gn),
                    _ => Ty::POISON,
                })
            });
        match result {
            Ok(t) => t,
            Err(never) => match never {},
        }
    }

    /// Whether `bounds` name `Fn` or `FnMut`: such a parameter has no
    /// default `Copy` bound, since a closure's own type copies only when
    /// its captures do (`ref.copy.generic.fn`).
    fn fn_bounded(&self, bounds: &[Ty]) -> bool {
        let known = &self.names.known;
        bounds.iter().any(|&b| {
            self.trait_of(b)
                .is_some_and(|d| d == known.fn_trait || d == known.fn_mut_trait)
        })
    }

    /// The `Copy` bound a type parameter has by default
    /// (`ref.copy.generic.default`).
    fn copy_bound(&self) -> Ty {
        self.names.pool.intern_ty(&TyData::TraitValue {
            def: self.names.known.copy,
            args: TyList::EMPTY,
            bindings: vec![],
        })
    }

    /// The first token of each bound in `bl` written after a `?`.
    fn relaxed_tokens(&self, bl: NodeRef<'_>) -> Vec<u32> {
        let toks = &self.src.parse.tokens;
        bl.direct_tokens()
            .filter(|&t| toks.kind(t) == TokenKind::Question)
            .map(|t| t.raw() + 1)
            .collect()
    }

    /// `T < ?B` and `trait T < ?B`: only `?Copy`
    /// (`ref.copy.generic.relaxed`).
    fn relaxed_bound(&mut self, b: NodeRef<'_>, bound: Ty) {
        if self.r.frozen.is_none() && self.trait_of(bound) != Some(self.names.known.copy) {
            let msg = "only `Copy` is a default bound, so `?` lifts only `?Copy`";
            self.diags
                .error(Code::InvalidRelaxedBound, self.src.span(b), msg);
        }
    }

    /// A generic parameter list: names first, so bounds may name later
    /// parameters, then bounds and defaults. Each type parameter is `Copy`
    /// unless written `?Copy` (`ref.copy.generic.default`).
    /// `def` is the declaration, under which the parameters' names are
    /// recorded for messages; `owner` owns their types (`TyData::Param`),
    /// `def` itself except for an alias.
    fn generics(
        &mut self,
        gl: Option<NodeRef<'_>>,
        (def, owner): (DefId, DefId),
        offset: u16,
        gn: &mut Gen,
    ) -> Vec<Generic> {
        let Some(gl) = gl else { return Vec::new() };
        let lifetimes_from = gn.lifetimes.len();
        self.declare_lifetimes(gl, gn);
        let params: Vec<NodeRef<'_>> = gl
            .children()
            .filter(|c| {
                matches!(
                    c.kind(),
                    SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                )
            })
            .collect();
        let mut out = Vec::new();
        for (i, g) in params.iter().enumerate() {
            let Some(t) = g.name(&self.src.parse.tokens) else {
                continue;
            };
            let name = self.sym_token(t);
            // types.limit.generic-params.error, reported on the first one
            // past it. A parameter past the limit is no parameter of the
            // declaration, so no later stage counts past it, and costs no
            // name check; its name binds the poison type, so its uses
            // report nothing more.
            let at = usize::from(offset) + i;
            if at >= hd_base::limits::GENERIC_PARAMS as usize {
                if self.r.frozen.is_none() && at == hd_base::limits::GENERIC_PARAMS as usize {
                    let msg = format!(
                        "`{}` is generic parameter {} in scope here, past the limit of {} besides lifetimes",
                        self.src.text(t),
                        at + 1,
                        hd_base::limits::GENERIC_PARAMS,
                    );
                    self.diags
                        .error(Code::TooManyGenericParameters, self.src.span(*g), &msg);
                }
                gn.tys.push(TyParam::new(name, Ty::POISON));
                continue;
            }
            let name_span = self.src.token_span(t);
            if self.r.frozen.is_none() {
                self.prelude_shadow(*g, self.src.text(t));
            }
            // No type parameter reuses the name of one in scope: an
            // enclosing implementation's or trait's, or an earlier one of
            // this list (`names.type-param.no-redeclare`).
            if self.r.frozen.is_none()
                && (gn.tys.contains(name) || gn.rows.contains(name) || gn.consts.contains(name))
            {
                let kind = if g.kind() == SyntaxKind::ConstParameter || gn.consts.contains(name) {
                    "generic"
                } else {
                    "type"
                };
                let msg = format!(
                    "`{}` is already a {kind} parameter in scope",
                    self.src.text(t)
                );
                self.diags
                    .error(Code::DuplicateBinding, self.src.span(*g), &msg);
            }
            let index = offset + u16::try_from(i).unwrap_or(u16::MAX);
            self.names.paths.set_param_name(
                hd_base::PathId::from_raw(def.raw()),
                index,
                self.src.text(t),
            );
            let row = g
                .direct_token(&self.src.parse.tokens, TokenKind::Dollar)
                .is_some();
            let const_parameter = g.kind() == SyntaxKind::ConstParameter;
            let mut const_type = None;
            // The type parameter's entry, at the index it was pushed at.
            let mut slot = None;
            if const_parameter {
                let slot = ParamRef { owner, index };
                let declared = self.ty(Src::type_child(*g), gn);
                if let TyData::Prim(p) = self.names.pool.get(declared)
                    && !p.is_float()
                {
                    const_type = Some(p);
                }
                if const_type.is_none() && declared != Ty::POISON {
                    let msg = format!(
                        "const parameter `{}` has type `{}`; expected an integer type, `bool`, `char`, or `string`",
                        self.src.text(t),
                        show_ty(&self.names, declared)
                    );
                    self.diags
                        .error(Code::GenericKindMismatch, self.src.span(*g), &msg);
                }
                gn.consts.push((name, slot, declared, name_span));
            } else if row {
                gn.rows.push((name, RowParamRef { owner, index }));
            } else {
                let t = self
                    .names
                    .pool
                    .intern_ty(&TyData::Param(ParamRef { owner, index }));
                slot = Some(gn.tys.push(TyParam {
                    pending: true,
                    ..TyParam::new(name, t)
                }));
                gn.decls.push((name, name_span));
            }
            gn.opaque_params.push((ParamRef { owner, index }, row));
            let mut generic = Generic::plain(name);
            generic.const_type = const_type;
            let toks = &self.src.parse.tokens;
            if g.direct_token(toks, TokenKind::Plus).is_some() {
                generic.variance = 1;
            } else if g.direct_token(toks, TokenKind::Minus).is_some() {
                generic.variance = -1;
            }
            out.push((generic, *g, row, const_parameter, slot));
        }
        let mut done = Vec::new();
        let mut defaulted = false;
        for (position, (mut g, node, row, const_parameter, slot)) in out.into_iter().enumerate() {
            self.generic_default_rules(&params, position, row, &mut defaulted);
            if const_parameter {
                done.push(g);
                continue;
            }
            let mut bounds = Vec::new();
            let mut bound_lifetimes = Vec::new();
            let mut lifted = false;
            if let Some(bl) = Src::child(node, SyntaxKind::BoundList) {
                let me = slot.map(|i| gn.tys[i].ty);
                let relaxed = self.relaxed_tokens(bl);
                for b in bl.children().filter(|c| c.kind() == SyntaxKind::NamedType) {
                    // A bound that names no trait is already reported. It
                    // stays as poison, so that the parameter satisfies
                    // every trait and adds no second error.
                    let (bound, written) = self.with_slots(|low| low.trait_value(b, gn, me));
                    let bound = bound.unwrap_or(Ty::POISON);
                    // `?Copy` lifts the default bound and adds none
                    // (`ref.copy.generic.relaxed`).
                    if relaxed.contains(&b.first_token().raw()) {
                        if bound != Ty::POISON {
                            self.relaxed_bound(b, bound);
                        }
                        lifted = true;
                        continue;
                    }
                    // `Structure` is named only inside a template, never as
                    // a parameter bound (`annot.structure.named-positions`).
                    if self.r.frozen.is_none()
                        && self
                            .names
                            .pool
                            .trait_value(bound)
                            .is_some_and(|(def, _)| def == self.names.known.structure)
                    {
                        self.diags.error(
                            Code::StructureOutsideTemplate,
                            self.src.span(b),
                            "`Structure` may be named only inside a template",
                        );
                    }
                    bounds.push(bound);
                    bound_lifetimes.push(written);
                }
                // `T < 'static` (ref.generic.static), or one declared
                // lifetime (`F < Fn() -> void & 'a`, ref.generic.outlives).
                for t in bl.direct_tokens() {
                    if self.src.parse.tokens.kind(t) != TokenKind::Lifetime {
                        continue;
                    }
                    if self.src.text(t) == "'static" {
                        bounds.push(self.names.pool.intern_ty(&TyData::TraitValue {
                            def: self.names.known.static_bound,
                            args: TyList::EMPTY,
                            bindings: vec![],
                        }));
                    } else if row || g.outlives != 0 {
                        if self.r.frozen.is_none() {
                            self.diags.error(
                                Code::ReferencesNotYetChecked,
                                self.src.token_span(t),
                                "one lifetime bounds a type parameter so far",
                            );
                        }
                    } else {
                        g.outlives = self.lifetime_of(t, gn);
                    }
                }
                if let Some(me) = me {
                    let resolved: Vec<Ty> = bounds
                        .iter()
                        .copied()
                        .filter(|b| *b != Ty::POISON)
                        .collect();
                    self.bound_clashes(me, &resolved, self.src.span(bl));
                }
            }
            g.bound = bounds
                .iter()
                .find(|b| **b != Ty::POISON)
                .and_then(|b| self.trait_of(*b))
                .filter(|d| *d != self.names.known.static_bound);
            if let Some(p) = slot.and_then(|i| gn.tys.get_mut(i)) {
                p.bounds = bounds
                    .iter()
                    .filter_map(|b| self.names.pool.trait_value(*b))
                    .collect();
                p.poisoned = bounds.contains(&Ty::POISON);
                p.pending = false;
            }
            if !row && !lifted && !self.fn_bounded(&bounds) {
                bounds.push(self.copy_bound());
            }
            g.bound_lifetimes = self.slot_lists(&bounds, bound_lifetimes);
            g.bounds = bounds;
            if let Some(d) = Src::child(node, SyntaxKind::TypeDefault) {
                if row {
                    if let Some(c) = Src::child(d, SyntaxKind::RequirementRow) {
                        let default = self.row(Some(c), gn);
                        g.default = Some(self.names.pool.intern_ty(&TyData::Row(default)));
                    }
                } else if let Some(c) = d
                    .children()
                    .find(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow)
                {
                    let (default, written) = self.written_type(c, gn);
                    if written.iter().any(|&l| l != 0) {
                        g.default_lifetimes = written;
                    }
                    g.default = Some(default);
                }
            }
            g.row = row;
            done.push(g);
        }
        // `ref.lifetime.struct`, `ref.lifetime.enum`, `ref.lifetime.trait`,
        // `ref.lifetime.alias`:
        // a type's lifetimes follow its type parameters, in the order
        // written, each taking the one lifetime argument by default.
        if self.lifetime_generics(gl) {
            let lt = crate::iface::lifetime_arg(self.names.pool.types());
            for &name in &gn.lifetimes[lifetimes_from..] {
                done.push(Generic {
                    default: Some(lt),
                    lifetime: true,
                    ..Generic::plain(name)
                });
            }
        }
        done
    }

    /// `types.generic.default.order`, `.later`, `.kind`: the
    /// parameter at `position` of a generic list follows a defaulted one
    /// only with a default of its own, and a default names neither its own
    /// parameter nor a later one. `defaulted`: an earlier parameter had one.
    fn generic_default_rules(
        &mut self,
        params: &[NodeRef<'_>],
        position: usize,
        row: bool,
        defaulted: &mut bool,
    ) {
        let node = params[position];
        let Some(default) = Src::child(node, SyntaxKind::TypeDefault) else {
            if *defaulted {
                let msg = format!(
                    "`{}` follows a parameter with a default, so it needs one too",
                    self.src.text(
                        node.name(&self.src.parse.tokens)
                            .unwrap_or(self.src.first(node))
                    )
                );
                self.diags
                    .error(Code::DefaultOrder, self.src.span(node), &msg);
            }
            return;
        };
        *defaulted = true;
        let toks = &self.src.parse.tokens;
        // `types.generic.default.kind`: a row after `$` for a row parameter,
        // a type for a type parameter.
        let row_default = default.children().any(|c| {
            c.kind() == SyntaxKind::RequirementRow
                && c.direct_token(toks, TokenKind::Dollar).is_some()
        });
        let const_default = Src::child(default, SyntaxKind::ConstArgument).is_some();
        if const_default {
            let wants = if row { "row" } else { "type" };
            let msg = format!(
                "the default is a const expression, but its parameter is a {wants} parameter"
            );
            self.diags
                .error(Code::GenericKindMismatch, self.src.span(default), &msg);
        } else if row_default != row {
            let (has, wants) = if row {
                ("a type", "row")
            } else {
                ("a row", "type")
            };
            let msg = format!("the default is {has}, but its parameter is a {wants} parameter");
            self.diags
                .error(Code::GenericKindMismatch, self.src.span(default), &msg);
        }
        let later: Vec<&str> = params[position..]
            .iter()
            .filter_map(|p| p.name(toks))
            .map(|t| self.src.text(t))
            .collect();
        for c in default
            .descendants()
            .filter(|c| c.kind() == SyntaxKind::NamedType)
        {
            let segs = self.segments(c);
            if let [(first, _)] = segs.as_slice()
                && later.contains(&first.as_str())
            {
                let msg =
                    format!("a default cannot name `{first}`, its own parameter or a later one");
                self.diags
                    .error(Code::BindingNotYetVisible, self.src.span(c), &msg);
            }
        }
    }

    /// `fn.default.order-final-function`, `data.shared.default.order`:
    /// after the first parameter with a default, every following
    /// parameter has one. A variadic parameter never needs one; a final
    /// parameter of function type does not either, when `final_fn`, nor a
    /// final bare type parameter with a zero-argument `Fn` bound, when
    /// `bare_fn` (see [`Self::final_bare_fn`]).
    fn parameter_default_order(&mut self, params: &[NodeRef<'_>], final_fn: bool, bare_fn: bool) {
        let toks = &self.src.parse.tokens;
        let mut defaulted = false;
        for (i, p) in params.iter().enumerate() {
            if Src::child(*p, SyntaxKind::DefaultValue).is_some() {
                defaulted = true;
                continue;
            }
            let exempt = p.direct_token(toks, TokenKind::Ellipsis).is_some()
                || (final_fn
                    && i + 1 == params.len()
                    && (bare_fn
                        || Src::type_child(*p)
                            .is_some_and(|t| t.kind() == SyntaxKind::FunctionType)));
            if defaulted && !exempt {
                let name = p.name(toks).map_or("a parameter", |t| self.src.text(t));
                let msg =
                    format!("`{name}` follows a parameter with a default, so it needs one too");
                self.diags
                    .error(Code::DefaultOrder, self.src.span(*p), &msg);
            }
        }
    }

    /// Whether the final parameter's type is a bare type parameter of
    /// `generics` bounded by a zero-argument `Fn` or `FnMut`, which a
    /// trailing block fills as it fills a function type
    /// (`fn.default.final-function`).
    fn final_bare_fn(&mut self, params: &[NodeRef<'_>], generics: &[Generic]) -> bool {
        let Some(t) = params.last().and_then(|p| Src::type_child(*p)) else {
            return false;
        };
        let toks = &self.src.parse.tokens;
        let mut idents = t
            .direct_tokens()
            .filter(|&k| toks.kind(k) == TokenKind::Ident);
        let (Some(name), None) = (idents.next(), idents.next()) else {
            return false;
        };
        if t.children().next().is_some() {
            return false;
        }
        let name = self.sym_token(name);
        let pool = self.names.pool;
        generics.iter().filter(|g| g.name == name).any(|g| {
            g.bounds.iter().any(|b| match pool.get(*b) {
                TyData::TraitValue { def, args, .. } => {
                    self.names.known.fn_trait_name(def).is_some()
                        && matches!(
                            pool.list_items(args).first().map(|i| pool.get(*i)),
                            Some(TyData::Adt(AdtId::Product { rest: false }, elems))
                                if pool.list_items(elems).is_empty()
                        )
                }
                _ => false,
            })
        })
    }

    /// `fn.decl.result-required-pub`: a public function, a public inherent
    /// method, and a trait method or the method of a trait implementation
    /// declare their result type.
    fn result_required(&mut self, f: NodeRef<'_>, required: bool) {
        if required && self.r.frozen.is_none() && Src::type_child(f).is_none() {
            self.diags.error(
                Code::MissingResultType,
                self.src.span(f),
                "this declaration must state its result type: write `-> T`",
            );
        }
    }

    /// `module.prelude.no-shadow`: a parameter or a type parameter does not
    /// bind a prelude name.
    fn prelude_shadow(&mut self, node: NodeRef<'_>, name: &str) {
        let prelude = PRELUDE
            .iter()
            .any(|(module, list)| list.contains(&name) && self.r.module_exists(module));
        if prelude {
            let msg = format!("`{name}` shadows a prelude name");
            self.diags
                .error(Code::PreludeNameShadow, self.src.span(node), &msg);
        }
    }

    /// `fn.vararg.final`: a vararg is the last positional parameter.
    fn vararg_final(&mut self, params: &[NodeRef<'_>]) {
        let toks = &self.src.parse.tokens;
        for p in params.iter().rev().skip(1) {
            if p.direct_token(toks, TokenKind::Ellipsis).is_some() {
                let name = p.name(toks).map_or("a parameter", |t| self.src.text(t));
                let msg = format!("`{name}` is a vararg, so it must be the last parameter");
                self.diags
                    .error(Code::NonfinalVararg, self.src.span(*p), &msg);
            }
        }
    }

    /// A function header: generics, parameters, result, row, `!`.
    fn sig(&mut self, f: NodeRef<'_>, owner: DefId, gn: &mut Gen) -> FnSig {
        // A method's types are its own item's slots, not its block's.
        let around = self.r.use_at.replace((owner, 0, 1));
        let sig = gn.with_scope(|gn| self.sig_in_scope(f, owner, gn));
        self.r.use_at.set(around);
        sig
    }

    /// Lowers one argument-position `impl Trait` as a fresh anonymous type
    /// parameter appended to the function's written generic parameters.
    fn anonymous_parameter(
        &mut self,
        n: NodeRef<'_>,
        owner: DefId,
        index: u16,
        gn: &mut Gen,
    ) -> (Ty, Generic) {
        let label = format!("<impl:{index}>");
        let name = self.sym(&label);
        self.names.paths.set_param_name(
            hd_base::PathId::from_raw(owner.raw()),
            index,
            "impl Trait",
        );
        let ty = self
            .names
            .pool
            .intern_ty(&TyData::Param(ParamRef { owner, index }));
        let slot = gn.tys.push(TyParam::new(name, ty));
        gn.decls.push((name, self.src.span(n)));
        gn.opaque_params.push((ParamRef { owner, index }, false));

        let mut bounds = Vec::new();
        let mut written = Vec::new();
        if let Some(bound_node) = n.children().find(|c| c.kind() == SyntaxKind::NamedType) {
            // The bound is no part of the parameter's type, which is the
            // type parameter and has no reference slot: its references
            // record no slot of the signature (`FnSig::lifetimes`), as a
            // named type parameter's bound records none, but the bound's
            // own (`Generic::bound_lifetimes`).
            let held = self.held.take();
            let (bound, lifetimes) =
                self.with_slots(|low| low.trait_value(bound_node, gn, Some(ty)));
            let bound = bound.unwrap_or(Ty::POISON);
            written.push(lifetimes);
            self.held = held;
            if self.r.frozen.is_none()
                && self
                    .names
                    .pool
                    .trait_value(bound)
                    .is_some_and(|(def, _)| def == self.names.known.structure)
            {
                self.diags.error(
                    Code::StructureOutsideTemplate,
                    self.src.span(bound_node),
                    "`Structure` may be named only inside a template",
                );
            }
            bounds.push(bound);
        }

        let mut generic = Generic::plain(name);
        generic.anonymous = true;
        if let Some(token) = n.direct_token(&self.src.parse.tokens, TokenKind::Lifetime) {
            if self.src.text(token) == "'static" {
                bounds.push(self.names.pool.intern_ty(&TyData::TraitValue {
                    def: self.names.known.static_bound,
                    args: TyList::EMPTY,
                    bindings: vec![],
                }));
            } else {
                generic.outlives = self.lifetime_of(token, gn);
            }
        }
        let resolved: Vec<Ty> = bounds
            .iter()
            .copied()
            .filter(|bound| *bound != Ty::POISON)
            .collect();
        self.bound_clashes(ty, &resolved, self.src.span(n));
        generic.bound = bounds
            .iter()
            .find(|bound| **bound != Ty::POISON)
            .and_then(|bound| self.trait_of(*bound))
            .filter(|def| *def != self.names.known.static_bound);
        // This parameter's entry, at the index it was pushed at.
        if let Some(entry) = gn.tys.get_mut(slot) {
            entry.bounds = bounds
                .iter()
                .filter_map(|bound| self.names.pool.trait_value(*bound))
                .collect();
            entry.poisoned = bounds.contains(&Ty::POISON);
        }
        // A function's parameter, so `Copy` by default
        // (`ref.copy.generic.default`).
        if !self.fn_bounded(&bounds) {
            bounds.push(self.copy_bound());
        }
        generic.bound_lifetimes = self.slot_lists(&bounds, written);
        generic.bounds = bounds;
        (ty, generic)
    }

    fn sig_in_scope(&mut self, f: NodeRef<'_>, owner: DefId, gn: &mut Gen) -> FnSig {
        let mut generics = self.generics(
            Src::child(f, SyntaxKind::GenericParameterList),
            (owner, owner),
            0,
            gn,
        );
        let mut params = Vec::new();
        let mut defaults = Vec::new();
        let mut variadic = false;
        let mut mut_self = false;
        let mut fn_lifetimes: Vec<Vec<u16>> = Vec::new();
        let mut crossing = Vec::new();
        let saved = self.slots.replace(Vec::new());
        let saved_held = self.held.replace(Vec::new());
        if let Some(pl) = Src::child(f, SyntaxKind::ParameterList) {
            let nodes: Vec<NodeRef<'_>> = pl
                .children()
                .filter(|c| c.kind() == SyntaxKind::Parameter)
                .collect();
            let bare_fn = self.final_bare_fn(&nodes, &generics);
            self.parameter_default_order(&nodes, true, bare_fn);
            self.vararg_final(&nodes);
            for (i, p) in nodes.into_iter().enumerate() {
                let toks = &self.src.parse.tokens;
                if let Some(token) = p.direct_token(toks, TokenKind::KwSelfValue) {
                    let st = gn.self_ty.unwrap_or(Ty::POISON);
                    let pool = self.names.pool;
                    let mutable = p.direct_token(toks, TokenKind::KwMut).is_some();
                    // `fn.method.ref-self`: `&self` is `&Self` and
                    // `&mut self` is `&mut Self`, for every kind of type.
                    // `fn.method.counted-self`: `*self` and `*mut self` are
                    // today's reference too.
                    let counted = p.direct_token(toks, TokenKind::Star).is_some();
                    let st = if p.direct_token(toks, TokenKind::Amp).is_some() || counted {
                        pool.intern_ty(&TyData::Ref {
                            inner: st,
                            mutable,
                            counted,
                        })
                    } else {
                        // `fn.method.mut-self-struct`: `mut self` is the
                        // method's own changeable copy, of type `Self`.
                        mut_self = mutable;
                        st
                    };
                    // ref.lifetime.receiver: `&'a self`; the referent's
                    // slots are the target's (`ref.lifetime.struct.impl`).
                    let lifetime = self.lifetime(p, gn);
                    if let Some(slots) = &mut self.slots {
                        let want = pool.types().ref_slots(st);
                        let mut own = match pool.get(st) {
                            TyData::Ref { counted: false, .. } => vec![lifetime],
                            _ => vec![],
                        };
                        own.extend(&gn.self_slots);
                        if own.len() != want {
                            own = vec![lifetime];
                        }
                        own.resize(want, 0);
                        slots.extend(own);
                    }
                    params.push((self.sym_token(token), st));
                    defaults.push(false);
                    fn_lifetimes.push(Vec::new());
                    continue;
                }
                if p.direct_token(toks, TokenKind::Ellipsis).is_some() {
                    variadic = true;
                }
                let token = p.name(toks);
                let name = token.map_or_else(|| i.to_string(), |t| self.src.text(t).to_owned());
                let sym = token.map_or_else(|| self.sym(&name), |t| self.sym_token(t));
                if self.r.frozen.is_none() {
                    self.prelude_shadow(p, &name);
                    // `names.type-param.no-redeclare`: no parameter reuses
                    // the name of a type parameter in scope, the
                    // function's own or an enclosing one's.
                    if gn.tys.contains(sym) || gn.rows.contains(sym) {
                        let msg = format!("`{name}` is a type parameter in scope");
                        self.diags
                            .error(Code::DuplicateBinding, self.src.span(p), &msg);
                    }
                    // `names.fn.params.scope`: value parameters have
                    // distinct names.
                    if params.iter().any(|(s, _)| *s == sym) {
                        let msg = format!("`{name}` names an earlier parameter");
                        self.diags
                            .error(Code::DuplicateBinding, self.src.span(p), &msg);
                    }
                }
                let type_node = Src::type_child(p);
                self.fn_written.clear();
                let ty = if let Some(node) =
                    type_node.filter(|node| node.kind() == SyntaxKind::ImplType)
                {
                    let index = u16::try_from(generics.len()).unwrap_or(u16::MAX);
                    let (ty, generic) = self.anonymous_parameter(node, owner, index, gn);
                    generics.push(generic);
                    ty
                } else {
                    self.ty_in_slot(param_slot(params.len()), type_node, gn)
                };
                if let Some(bound) = type_node
                    .filter(|t| t.kind() == SyntaxKind::FunctionType)
                    .and_then(|t| Src::child(t, SyntaxKind::MarkerBound))
                {
                    let param = u16::try_from(params.len()).unwrap_or(u16::MAX);
                    crossing.push(self.marker_bound(bound, param, gn));
                }
                // `fn.type.lifetime.call.written`: the lifetimes the inputs
                // and results of its function types write, which no type
                // keeps.
                fn_lifetimes.push(self.take_fn_written(ty));
                // `fn.vararg.type.kinds`: a vararg's type is a `List`, a
                // tuple type, or a type parameter bounded by `Tuple`.
                if p.direct_token(toks, TokenKind::Ellipsis).is_some() {
                    let inner = ty;
                    let list = self.names.known.list;
                    let is_list = matches!(self.names.pool.get(inner), TyData::Adt(AdtId::Declared(def), _) if def == list);
                    if !is_list && inner != Ty::POISON && !self.inputs_tuple(inner, gn) {
                        self.diags.error(
                            Code::TypeMismatch,
                            self.src.span(p),
                            "a vararg's type must be a `List`, a tuple type, or a type parameter bounded by `Tuple`",
                        );
                    }
                }
                params.push((sym, ty));
                defaults.push(Src::child(p, SyntaxKind::DefaultValue).is_some());
            }
        }
        let borrows = params
            .iter()
            .any(|&(_, t)| self.names.pool.types().ref_slots(t) > 0);
        let before = self.opaque_result.replace((owner, 0, borrows));
        let ins = self.slots.as_ref().map_or(0, Vec::len);
        self.result_paths = Some((params.clone(), ins, Vec::new()));
        self.fn_written.clear();
        let ret = self.ty_in_slot(param_slot(params.len()), Src::type_child(f), gn);
        fn_lifetimes.push(self.take_fn_written(ret));
        let mut paths = self.result_paths.take().map(|p| p.2).unwrap_or_default();
        let written_paths = paths.len();
        paths.retain(|p| p.param != u16::MAX);
        self.opaque_result = before;
        // `ref.result.path.trait`: a trait's method names the whole `self`,
        // and an implementation's is no more precise.
        if let (Some(p), [.., decl, _]) = (paths.first(), self.owner_path(f).as_slice())
            && (decl.kind() == SyntaxKind::TraitDecl
                || decl.kind() == SyntaxKind::ImplDecl
                    && decl.children().filter(|c| c.kind().is_type()).count() > 1)
        {
            if self.r.frozen.is_none() {
                let msg = format!(
                    "a trait's method names the whole `{}`, so neither it nor an implementation names a field path",
                    self.names.text(params[usize::from(p.param)].0)
                );
                let at = Src::type_child(f).unwrap_or(f);
                self.diags
                    .error(Code::TraitMethodSignature, self.src.span(at), &msg);
            }
            paths.clear();
        }
        let mut lifetimes = std::mem::replace(&mut self.slots, saved).unwrap_or_default();
        let held = std::mem::replace(&mut self.held, saved_held).unwrap_or_default();
        if let Some(rn) = Src::type_child(f)
            && self.r.frozen.is_none()
        {
            self.elided_source(rn, &params, ret, &lifetimes, written_paths);
        }
        let pool = self.names.pool.types();
        with_held(
            &mut lifetimes,
            params.iter().map(|p| p.1).chain([ret]),
            &held,
            pool,
        );
        if lifetimes.iter().all(|l| *l == 0) {
            lifetimes = Vec::new();
        }
        if fn_lifetimes.iter().flatten().all(|l| *l == 0) {
            fn_lifetimes = Vec::new();
        }
        let row = self.row(Src::child(f, SyntaxKind::RequirementRow), gn);
        let wheres = self.wheres(f, gn);
        let suspends = f
            .direct_token(&self.src.parse.tokens, TokenKind::Bang)
            .is_some();
        FnSig {
            generics,
            params,
            defaults,
            ret,
            row,
            suspends,
            variadic,
            mut_self,
            lifetimes,
            fn_lifetimes,
            paths,
            wheres,
            crossing,
        }
    }

    /// A crossing parameter's `+ M & 's` (`fn.crossing.parameter`): its
    /// marker, checked to extend `Marker` with the signature
    /// (`fn.crossing.parameter.marker`), and the lifetime its captured
    /// references are lent for (`fn.crossing.parameter.lifetime`).
    fn marker_bound(&mut self, n: NodeRef<'_>, param: u16, gn: &Gen) -> crate::iface::Crossing {
        let marker = match Src::child(n, SyntaxKind::NamedType)
            .and_then(|t| self.trait_value(t, gn, None))
            .map(|t| self.names.pool.get(t))
        {
            Some(TyData::TraitValue { def, .. }) => def,
            _ => DefId::NONE,
        };
        let toks = &self.src.parse.tokens;
        let lifetime = n
            .direct_token(toks, TokenKind::Lifetime)
            .map_or(0, |t| self.lifetime_of(t, gn));
        crate::iface::Crossing {
            param,
            marker,
            lifetime,
        }
    }

    /// A method's `where` bounds (`trait.where.clause`): each subject is
    /// an enclosing parameter in scope, which the parser checked
    /// (`trait.where.subject`), so a name that finds none is already
    /// reported. Bounds lower as a generic parameter's do.
    fn wheres(&mut self, f: NodeRef<'_>, gn: &mut Gen) -> Vec<(Ty, Ty)> {
        let mut out = Vec::new();
        let Some(clause) = Src::child(f, SyntaxKind::WhereClause) else {
            return out;
        };
        for wb in clause
            .children()
            .filter(|c| c.kind() == SyntaxKind::WhereBound)
        {
            let Some(name) = wb.name(&self.src.parse.tokens) else {
                continue;
            };
            let sym = self.sym_token(name);
            let Some(subject) = gn.tys.last(sym).map(|p| p.ty) else {
                continue;
            };
            let Some(bl) = Src::child(wb, SyntaxKind::BoundList) else {
                continue;
            };
            for b in bl.children().filter(|c| c.kind() == SyntaxKind::NamedType) {
                let (bound, _) = self.with_slots(|low| low.trait_value(b, gn, Some(subject)));
                if let Some(bound) = bound {
                    out.push((subject, bound));
                }
            }
        }
        out
    }

    /// `ref.dep.elide`, `ref.lifetime.elide`: a result slot of `ret`,
    /// lowered from `rn`, that writes no lifetime takes a `&self` or
    /// `&mut self` receiver's, or else the one lifetime of the parameters'
    /// slots, each slot that writes none having its own; a lifetime
    /// struct's lifetimes are slots too (`ref.lifetime.struct.elide`).
    /// None is `reference-result-without-source`, two or more are
    /// `ambiguous-reference-source`. An opaque type borrows from every
    /// parameter instead (`types.opaque.borrows.source`).
    fn elided_source(
        &mut self,
        rn: NodeRef<'_>,
        params: &[(Symbol, Ty)],
        ret: Ty,
        slots: &[u16],
        paths: usize,
    ) {
        let pool = self.names.pool.types();
        let ins: usize = params.iter().map(|&(_, t)| pool.ref_slots(t)).sum();
        let opaque = fold_slot_paths(
            pool,
            ret,
            |d| usize::from(matches!(d, TyData::Opaque { borrows: true, .. })),
            |n: &mut usize, part| {
                *n = n.saturating_add(*part);
                true
            },
        )
        .unwrap_or(0);
        let out = slots.get(ins..).unwrap_or_default();
        // A field path's slot names its source (`ref.result.path.lifetime`).
        if out.iter().filter(|l| **l == 0).count() <= opaque + paths {
            return;
        }
        // Each parameter slot's parameter, and its lifetime or its own.
        let mut found: Vec<(Symbol, u32)> = Vec::new();
        let mut own = 1u32 << 16;
        let mut at = 0;
        for (i, &(name, t)) in params.iter().enumerate() {
            let n = pool.ref_slots(t);
            at += n;
            if self.names.text(name) == "self" {
                if i == 0 && matches!(pool.get(t), TyData::Ref { counted: false, .. }) {
                    return;
                }
                continue;
            }
            for &l in slots.get(at - n..at).unwrap_or_default() {
                own += 1;
                found.push((name, if l == 0 { own } else { u32::from(l) }));
            }
        }
        let span = self.src.span(rn);
        let Some(&(one, first)) = found.first() else {
            self.diags.error(
                Code::ReferenceResultWithoutSource,
                span,
                "a reference result needs a reference parameter to borrow from",
            );
            return;
        };
        let Some(&(other, _)) = found.iter().find(|(_, l)| *l != first) else {
            return;
        };
        let from = if other == one {
            format!("either reference in `{}`", self.names.text(one))
        } else {
            format!("`{}` or `{}`", self.names.text(one), self.names.text(other))
        };
        let msg = format!("the result may borrow from {from}; write a lifetime to name its source");
        self.diags.error(Code::AmbiguousReferenceSource, span, &msg);
    }

    /// The fields in `holder`. A lifetime struct's (`lifetimes`) record
    /// the lifetime of each local reference slot (`ref.lifetime.struct.read`).
    fn fields(&mut self, holder: Option<NodeRef<'_>>, gn: &Gen, lifetimes: bool) -> Vec<Field> {
        let mut out = Vec::new();
        let Some(holder) = holder else { return out };
        for (i, f) in holder.children().enumerate() {
            let (tn, embedded) = match f.kind() {
                SyntaxKind::DataField | SyntaxKind::Parameter => (Src::type_child(f), false),
                SyntaxKind::EmbeddedField => (Src::type_child(f), true),
                _ => continue,
            };
            let name = if embedded {
                let token = tn
                    .map(|t| self.segments(t))
                    .and_then(|s| s.last().map(|x| x.1));
                token.map_or_else(|| self.sym(""), |t| self.sym_token(t))
            } else {
                let token = f.name(&self.src.parse.tokens);
                let text = token.map_or_else(|| i.to_string(), |t| self.src.text(t).to_owned());
                token.map_or_else(|| self.sym(&text), |t| self.sym_token(t))
            };
            let outer = std::mem::replace(&mut self.in_field, true);
            // A struct without lifetimes records its fields' slots too, and
            // keeps them only when one is `&'static T` (`ref.static.not-local`).
            let saved = self.slots.replace(Vec::new());
            let saved_held = std::mem::replace(&mut self.held, lifetimes.then(Vec::new));
            self.fn_written.clear();
            let (item, at, slot) = self.r.use_at.get();
            self.r.use_at.set((item, at, slot + 1));
            let ty = self.ty_in_slot(slot, tn, gn);
            // `fn.type.lifetime.call.written`: the struct's lifetimes the
            // inputs and results of its function types write, which no
            // type keeps.
            let fn_lifetimes = self.take_fn_written(ty);
            let mut slots = std::mem::replace(&mut self.slots, saved).unwrap_or_default();
            let held = std::mem::replace(&mut self.held, saved_held).unwrap_or_default();
            with_held(&mut slots, [ty], &held, self.names.pool.types());
            if !lifetimes && !slots.contains(&crate::iface::STATIC_LIFETIME) {
                slots.clear();
            }
            self.in_field = outer;
            out.push(Field {
                name,
                ty,
                public: self.src.is_pub(f),
                has_default: !embedded && Src::child(f, SyntaxKind::DefaultValue).is_some(),
                embedded,
                lifetimes: slots,
                fn_lifetimes,
            });
        }
        out
    }

    /// `grammar.type.row-argument.kind`: reports a row among `args` that
    /// fills a type parameter of `def`. The other way round, a type in a row
    /// slot, is reported where it is written ([`Self::bare_in_row_slot`]),
    /// and leaves poison here.
    fn row_in_type_slot(&mut self, def: DefId, args: &[Ty], span: Span) -> bool {
        let pool = self.names.pool;
        let Some(i) = (0..args.len()).find(|&i| {
            matches!(pool.get(args[i]), TyData::Row(_)) && self.param_is_row(def, i) == Some(false)
        }) else {
            return false;
        };
        let msg = format!(
            "argument {} of `{}` is a type parameter, not a row",
            i + 1,
            self.names.display_name(def)
        );
        self.diags.error(Code::GenericKindMismatch, span, &msg);
        true
    }

    /// The field nodes under `holder`, in the order [`Self::fields`] lowers
    /// them.
    fn field_nodes(holder: Option<NodeRef<'_>>) -> impl Iterator<Item = NodeRef<'_>> {
        holder.into_iter().flat_map(NodeRef::children).filter(|c| {
            matches!(
                c.kind(),
                SyntaxKind::DataField | SyntaxKind::Parameter | SyntaxKind::EmbeddedField
            )
        })
    }

    /// The shape rules of a struct's fields: names are unique
    /// (`data.field.unique`, `data.embed.unique`), and a type embeds at
    /// most three fields (`data.embed.width`).
    fn data_fields(&mut self, holder: Option<NodeRef<'_>>, fields: &[Field]) {
        let mut first: HashMap<Symbol, usize> = HashMap::default();
        let mut embedded = 0;
        for (i, (node, f)) in Self::field_nodes(holder).zip(fields).enumerate() {
            let span = self.src.span(node);
            let name = self.names.text(f.name).to_owned();
            if let Some(&j) = first.get(&f.name) {
                let code = if f.embedded || fields[j].embedded {
                    Code::DuplicateEmbeddedField
                } else {
                    Code::DuplicateField
                };
                let msg = format!("the field `{name}` is declared twice");
                self.diags.error(code, span, &msg);
            } else {
                first.insert(f.name, i);
            }
            if f.embedded {
                embedded += 1;
                if embedded == 4 {
                    let msg =
                        format!("`{name}` is a fourth embedded field; a type embeds at most three");
                    self.diags.error(Code::TooManyEmbeddedFields, span, &msg);
                }
            }
        }
    }

    /// A named parameter under `holder` that repeats an earlier one of the
    /// same list (`data.field.unique`); `what` names the list in the error.
    fn repeated_names(&mut self, holder: Option<NodeRef<'_>>, what: &str) {
        let mut seen: HashSet<String> = HashSet::default();
        for p in Self::field_nodes(holder) {
            let Some(pt) = p.name(&self.src.parse.tokens) else {
                continue;
            };
            let name = self.src.text(pt).to_owned();
            if !seen.insert(name.clone()) {
                let msg = format!("{what} `{name}` is declared twice");
                self.diags
                    .error(Code::DuplicateField, self.src.span(p), &msg);
            }
        }
    }

    /// A shared parameter whose type names a type parameter
    /// (`data.shared.type-parameter`) or a lifetime of the enum
    /// (`data.shared.lifetime`) is an error when `report` is set, and its
    /// type becomes poison either way, so later stages stay silent.
    fn shared_type_parameters(
        &mut self,
        shared: &mut [Field],
        shared_node: Option<NodeRef<'_>>,
        gn: &Gen,
        report: bool,
    ) {
        let toks = &self.src.parse.tokens;
        for (n, f) in Self::field_nodes(shared_node).zip(shared.iter_mut()) {
            let lifetime = Src::type_child(n).is_some_and(|t| {
                std::iter::once(t).chain(t.descendants()).any(|c| {
                    c.direct_tokens().any(|k| {
                        toks.kind(k) == TokenKind::Lifetime
                            && gn.lifetimes.contains(self.sym_token(k))
                    })
                })
            });
            if !lifetime && !self.names.pool.has_param(f.ty) {
                continue;
            }
            f.ty = Ty::POISON;
            if report {
                let name = self.names.text(f.name).to_owned();
                let why = if lifetime {
                    "a lifetime of the enum, but shared data is made at module start and holds no local reference"
                } else {
                    "a type parameter, but shared data has one copy per variant"
                };
                let msg = format!("the shared field `{name}` names {why}");
                self.diags
                    .error(Code::SharedEnumParameter, self.src.span(n), &msg);
            }
        }
    }

    /// An enum's variants are unique (`data.enum.unique`), and a variant's
    /// named payload parameter does not repeat a named shared parameter
    /// (`data.shared.payload-names`).
    fn enum_names(
        &mut self,
        shared: &[Field],
        shared_node: Option<NodeRef<'_>>,
        block: Option<NodeRef<'_>>,
    ) {
        let shared_named: HashSet<Symbol> = Self::field_nodes(shared_node)
            .zip(shared)
            .filter(|(n, _)| n.name(&self.src.parse.tokens).is_some())
            .map(|(_, f)| f.name)
            .collect();
        self.repeated_names(shared_node, "the shared parameter");
        let mut seen = HashSet::default();
        for v in block
            .iter()
            .flat_map(|b| b.children())
            .filter(|c| c.kind() == SyntaxKind::EnumVariant)
        {
            let Some(t) = v.name(&self.src.parse.tokens) else {
                continue;
            };
            let text = self.src.text(t).to_owned();
            if !seen.insert(text.clone()) {
                let msg = format!("the variant `{text}` is declared twice");
                self.diags
                    .error(Code::DuplicateVariant, self.src.span(v), &msg);
            }
            self.repeated_names(
                Src::child(v, SyntaxKind::ParameterList),
                "the payload parameter",
            );
            for p in Self::field_nodes(Src::child(v, SyntaxKind::ParameterList)) {
                let Some(pt) = p.name(&self.src.parse.tokens) else {
                    continue;
                };
                let name = self.src.text(pt).to_owned();
                if shared_named.contains(&self.sym(&name)) {
                    let msg = format!(
                        "the payload parameter `{name}` repeats a shared parameter of the enum"
                    );
                    self.diags
                        .error(Code::DuplicateField, self.src.span(p), &msg);
                }
            }
        }
    }

    /// A declaration's declared parameter variances (types.variance.list,
    /// types.variance.map for the built-in collections).
    fn variances(&self, def: DefId) -> Vec<i8> {
        let known = self.names.known;
        match def {
            d if d == known.list => vec![1],
            d if d == known.map => vec![0, 1],
            _ if self.r.variances.contains_key(&def) => self.r.variances[&def].clone(),
            _ => self
                .r
                .item(def)
                .map(|i| i.generics.iter().map(|g| g.variance).collect())
                .unwrap_or_default(),
        }
    }

    /// Checks the fields under `holder` against the declared markers of
    /// `owner`'s parameters (types.variance.verified): each field is a
    /// positive position, an embedded one an invariant position.
    fn field_variance(
        &mut self,
        owner: DefId,
        generics: &[Generic],
        holder: Option<NodeRef<'_>>,
        fields: &[Field],
    ) {
        let Some(holder) = holder else { return };
        let nodes = holder.children().filter(|c| {
            matches!(
                c.kind(),
                SyntaxKind::DataField | SyntaxKind::Parameter | SyntaxKind::EmbeddedField
            )
        });
        let mut bad = Vec::new();
        for (node, f) in nodes.zip(fields) {
            let mut seen = vec![Seen::default(); generics.len()];
            let pol = i8::from(!f.embedded);
            let var_of = |d: DefId| self.variances(d);
            variance::walk(self.names.pool, f.ty, pol, owner, &var_of, &mut seen);
            if let Some(g) = Self::broken(generics, &seen) {
                bad.push((self.src.span(node), g));
            }
        }
        for (span, g) in bad {
            self.variance_error(span, g);
        }
    }

    /// The first parameter whose occurrences break its marker.
    fn broken(generics: &[Generic], seen: &[Seen]) -> Option<(Symbol, i8)> {
        generics
            .iter()
            .zip(seen)
            .find(|(g, s)| s.breaks(g.variance))
            .map(|(g, _)| (g.name, g.variance))
    }

    fn variance_error(&mut self, span: Span, (name, marker): (Symbol, i8)) {
        let msg = format!(
            "`{}` is declared {}, but it occurs in a {} position here",
            self.names.text(name),
            if marker > 0 {
                "covariant (`+`)"
            } else {
                "contravariant (`-`)"
            },
            if marker > 0 {
                "negative or invariant"
            } else {
                "positive or invariant"
            }
        );
        self.diags.error(Code::InvalidVariance, span, &msg);
    }

    /// The instance methods of an inherent impl, checked by the variance
    /// each impl parameter has in the target (types.variance.surface,
    /// types.variance.target.check).
    fn impl_variance(
        &mut self,
        def: DefId,
        generics: &[Generic],
        (self_ty, gn): (Ty, &mut Gen),
        block: NodeRef<'_>,
    ) {
        let pool = self.names.pool;
        let Some((target, args)) = pool.adt(self_ty) else {
            return;
        };
        // The built-in collections' variance is the language's, not their
        // implementations' (types.variance.list, types.variance.map).
        if target == self.names.known.list || target == self.names.known.map {
            return;
        }
        let declared = self.variances(target);
        if declared.iter().all(|v| *v == 0) {
            return;
        }
        // Each impl parameter's derived variance in the target.
        let mut seen = vec![Seen::default(); generics.len()];
        for (a, v) in pool.list_items(args).iter().copied().zip(&declared) {
            let var_of = |d: DefId| self.variances(d);
            variance::walk(pool, a, *v, def, &var_of, &mut seen);
        }
        let derived: Vec<Generic> = generics
            .iter()
            .zip(&seen)
            .map(|(g, s)| Generic {
                variance: s.derived(),
                ..g.clone()
            })
            .collect();
        if derived.iter().all(|g| g.variance == 0) {
            return;
        }
        let mut bad = Vec::new();
        for f in block.children().filter(|c| c.kind() == SyntaxKind::FnDecl) {
            let Some(pl) = Src::child(f, SyntaxKind::ParameterList) else {
                continue;
            };
            let toks = &self.src.parse.tokens;
            let params: Vec<NodeRef<'_>> = pl
                .children()
                .filter(|c| c.kind() == SyntaxKind::Parameter)
                .collect();
            if params
                .first()
                .is_none_or(|p| p.direct_token(toks, TokenKind::KwSelfValue).is_none())
            {
                continue;
            }
            let Some(name) = f.name(toks) else {
                continue;
            };
            let text = self.src.text(name).to_owned();
            let mdef = self.names.member(def, PathKind::Member, &text);
            let mut probe = std::mem::take(self.diags);
            let sig = self.sig(f, mdef, gn);
            std::mem::swap(self.diags, &mut probe);
            let mut seen = vec![Seen::default(); generics.len()];
            let var_of = |d: DefId| self.variances(d);
            for (_, t) in sig.params.iter().skip(1) {
                variance::walk(pool, *t, -1, def, &var_of, &mut seen);
            }
            variance::walk(pool, sig.ret, 1, def, &var_of, &mut seen);
            for k in pool.row_data(sig.row).keys {
                variance::walk(pool, k, 0, def, &var_of, &mut seen);
            }
            if let Some(g) = Self::broken(&derived, &seen) {
                bad.push((self.src.span(f), g));
            }
        }
        for (span, g) in bad {
            self.variance_error(span, g);
        }
    }

    fn decorators(&self, n: NodeRef<'_>) -> Vec<(String, Vec<String>)> {
        n.children()
            .filter(|c| c.kind() == SyntaxKind::Decorator)
            .filter_map(|d| decorator_line(&self.src, d))
            .collect()
    }

    /// `result_required`: each method declares its result type, as a
    /// trait's methods and a trait implementation's do
    /// (`fn.decl.result-required-pub`).
    fn members(
        &mut self,
        block: Option<NodeRef<'_>>,
        owner: DefId,
        public: bool,
        result_required: bool,
        gn: &mut Gen,
        out: &mut Vec<Item>,
    ) -> (Vec<(Symbol, DefId)>, Vec<AssocDecl>) {
        let mut methods = Vec::new();
        let mut assoc = Vec::new();
        for f in block.iter().flat_map(|b| b.children()) {
            match f.kind() {
                SyntaxKind::FnDecl => {
                    let Some(t) = member_name(&self.src, f) else {
                        continue;
                    };
                    let text = self.src.text(t).to_owned();
                    let name = self.sym_token(t);
                    let def = self.names.member(owner, PathKind::Member, &text);
                    self.result_required(f, result_required || self.src.is_pub(f));
                    let sig = self.sig(f, def, gn);
                    let call = CallAttrs {
                        intrinsic: self.checked_intrinsic(f, &sig),
                        inline: self.inline_hint(f),
                        configured: false,
                    };
                    out.push(Item::new(
                        def,
                        name,
                        public || self.src.is_pub(f),
                        ItemData::Method {
                            owner,
                            sig,
                            has_body: Src::child(f, SyntaxKind::Block).is_some(),
                            call,
                        },
                    ));
                    methods.push((name, def));
                }
                SyntaxKind::AssociatedTypeDecl => {
                    let Some(t) = f.name(&self.src.parse.tokens) else {
                        continue;
                    };
                    let text = self.src.text(t).to_owned();
                    let def = self.names.member(owner, PathKind::Member, &text);
                    let (ty, slots) = Src::type_child(f).map_or((None, Vec::new()), |c| {
                        let (t, slots) = self.written_type(c, gn);
                        (Some(t), slots)
                    });
                    let (mut bounds, mut written) = (Vec::new(), Vec::new());
                    if let Some(bl) = Src::child(f, SyntaxKind::BoundList) {
                        for b in bl.children().filter(|c| c.kind() == SyntaxKind::NamedType) {
                            let (t, lts) = self.with_slots(|me| me.trait_value(b, gn, gn.self_ty));
                            if let Some(t) = t {
                                bounds.push(t);
                                written.push(lts);
                            }
                        }
                    }
                    assoc.push((self.sym_token(t), def, ty, slots, bounds, written));
                }
                // ruled out: a match on a syntax kind; the trait's other members are not methods or associated types.
                _ => {}
            }
        }
        (methods, assoc)
    }

    /// A trait or trait implementation declares each member once
    /// (trait.member.unique). Error: `duplicate-trait-member`.
    /// A marker declares no member (`module.marker.members`), and its
    /// `Self` is not bound by `Copy` (`module.marker.not-copy`).
    fn marker_members(&mut self, self_ty: Ty, supers: &[Ty], block: Option<NodeRef<'_>>) {
        let marker = self.names.known.marker;
        let is_marker = marker != DefId::NONE
            && supers.iter().any(
                |&t| matches!(self.names.pool.get(t), TyData::TraitValue { def, .. } if def == marker),
            );
        if !is_marker {
            return;
        }
        if let TyData::Param(p) = self.names.pool.get(self_ty) {
            self.r.not_copy.borrow_mut().insert(p.owner);
        }
        if self.r.frozen.is_some() {
            return;
        }
        for f in block.iter().flat_map(|b| b.children()).filter(|f| {
            matches!(
                f.kind(),
                SyntaxKind::FnDecl | SyntaxKind::AssociatedTypeDecl
            )
        }) {
            self.diags.error(
                Code::InvalidMarkerTrait,
                self.src.span(f),
                "a marker trait declares no members",
            );
        }
    }

    fn duplicate_members(&mut self, block: Option<NodeRef<'_>>) {
        if self.r.frozen.is_some() {
            return;
        }
        let mut seen = HashSet::default();
        let mut bad = Vec::new();
        for f in block.iter().flat_map(|b| b.children()) {
            if !matches!(
                f.kind(),
                SyntaxKind::FnDecl | SyntaxKind::AssociatedTypeDecl
            ) {
                continue;
            }
            let Some(t) = member_name(&self.src, f) else {
                continue;
            };
            let text = self.src.text(t).to_owned();
            if !seen.insert(text.clone()) {
                let configured = block
                    .into_iter()
                    .flat_map(NodeRef::children)
                    .filter(|other| other.kind() == SyntaxKind::FnDecl)
                    .filter_map(|other| member_name(&self.src, other).map(|name| (other, name)))
                    .any(|(other, name)| self.src.text(name) == text && has_cfg(&self.src, other));
                if configured {
                    continue;
                }
                bad.push((self.src.span(f), text));
            }
        }
        for (span, text) in bad {
            let msg = format!("`{text}` is declared twice");
            self.diags.error(Code::DuplicateTraitMember, span, &msg);
        }
    }

    /// The literal marker of one decorator, resolved through the module's
    /// scope rather than matched by its written first segment.
    fn literal_marker(&self, d: NodeRef<'_>) -> Option<u8> {
        let def = self.decorator_def(d)?;
        if def == self.names.known.num_suffix {
            Some(crate::iface::LITERAL_SUFFIX)
        } else if def == self.names.known.str_prefix {
            Some(crate::iface::LITERAL_PREFIX)
        } else {
            None
        }
    }

    /// Whether a decorator names a literal marker or std's `inline`,
    /// `cold` or `annotate`, which attach no runtime fact, resolved once
    /// (`annot.inline.recognized`, `annot.facts-of.result.compiler-decorators.v2`).
    fn valueless_marker(&self, d: NodeRef<'_>) -> bool {
        let known = &self.names.known;
        let markers = [
            known.num_suffix,
            known.str_prefix,
            known.inline,
            known.cold,
            known.annotate,
        ];
        self.decorator_def(d)
            .is_some_and(|def| markers.contains(&def))
    }

    /// `@num_suffix` or `@str_prefix` before a function.
    fn literal_fn(&self, n: NodeRef<'_>) -> u8 {
        n.children()
            .filter(|c| c.kind() == SyntaxKind::Decorator)
            .find_map(|d| self.literal_marker(d))
            .unwrap_or(0)
    }

    fn intrinsic(&self, n: NodeRef<'_>) -> Option<Symbol> {
        self.decorators(n)
            .into_iter()
            .find(|(d, _)| d == "intrinsic")
            .and_then(|(_, a)| a.first().map(|k| self.sym(k)))
    }

    /// A std declaration's `@intrinsic("key")`, checked against the
    /// intrinsic table (`trait.impl.intrinsic.shape`). An unknown key or a
    /// signature of none of the key's shapes is reported on the decorator,
    /// once, while the interface is built.
    fn checked_intrinsic(&mut self, n: NodeRef<'_>, sig: &FnSig) -> Option<Symbol> {
        let (d, key) = n
            .children()
            .filter(|c| c.kind() == SyntaxKind::Decorator)
            .find_map(|d| match decorator_line(&self.src, d) {
                Some((name, args)) if name == "intrinsic" => Some((d, args.into_iter().next()?)),
                _ => None,
            })?;
        // Outside std, `@intrinsic` names no binding
        // (`trait.impl.intrinsic.std-only`), which decorator checking reports.
        if self.in_std() && self.r.frozen.is_none() {
            let msg = match crate::intrinsics::check(&self.names, &key, sig) {
                Ok(()) => None,
                Err(crate::intrinsics::Misfit::Unknown) => {
                    Some(format!("no intrinsic has the key `{key}`"))
                }
                Err(crate::intrinsics::Misfit::Shape(shapes)) => Some(format!(
                    "the intrinsic `{key}` has the signature `{shapes}`"
                )),
            };
            if let Some(msg) = msg {
                self.diags
                    .error(Code::InvalidIntrinsic, self.src.span(d), &msg);
            }
        }
        Some(self.sym(&key))
    }

    /// Reports a user `impl` of the sealed trait `trait_`, on the `impl`
    /// (`trait.sealed.user-impl`).
    fn sealed_impl_rejected(&mut self, imp: NodeRef<'_>, trait_: DefId) {
        if self.r.frozen.is_some() {
            return;
        }
        let msg = format!(
            "`{}` is sealed: only the compiler and the standard library implement it",
            self.names.display_name(trait_)
        );
        self.diags
            .error(Code::SealedTraitImplementation, self.src.span(imp), &msg);
    }

    /// `impl !Copy for T` (`ref.copy.opt-out`): `T`, a struct, enum or newtype of
    /// this module, does not copy. It declares no implementation, so it
    /// adds no item; the module's lowering marks the target.
    fn negative_impl(&mut self, h: &Head<'_>, (trait_, self_ty): (DefId, Ty)) {
        let n = h.node;
        let pool = self.names.pool;
        let target = match pool.get(self_ty) {
            TyData::Adt(AdtId::Declared(def), _) if def.get().is_some() => self
                .kinds
                .get(&def)
                .copied()
                .or_else(|| self.r.item(def).and_then(|i| i.kind()))
                .filter(|k| matches!(k, HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype))
                .map(|_| def),
            _ => None,
        };
        let session = self
            .r
            .session_modules
            .get(self.module)
            .map_or(&[][..], Vec::as_slice);
        let placed = target.is_some()
            && impl_placement(
                &self.names,
                (self.module, session),
                (DefId::NONE, TyList::EMPTY, self_ty),
                ImplKind::Written,
                false,
            )
            .is_none();
        let msg = if trait_ != self.names.known.copy {
            Some("only `Copy` has a negative implementation, as `impl !Copy for T`")
        } else if target.is_none() {
            Some("a negative implementation targets a struct, an enum or a newtype")
        } else if !placed {
            Some("`impl !Copy` belongs in the module that declares its target")
        } else if Src::child(n, SyntaxKind::Block).is_some() {
            Some("a negative implementation declares no members")
        } else {
            None
        };
        if let Some(msg) = msg {
            if self.r.frozen.is_none() && trait_ != DefId::NONE {
                self.diags
                    .error(Code::InvalidNegativeImpl, self.src.span(n), msg);
            }
            return;
        }
        if let Some(def) = target {
            self.r.not_copy.borrow_mut().insert(def);
        }
    }

    fn poisoned_impl(h: &Head<'_>, self_ty: Ty, generics: Vec<Generic>, out: &mut Vec<Item>) {
        let mut item = Item::new(
            h.def,
            h.name,
            true,
            ItemData::Impl {
                trait_: DefId::NONE,
                trait_args: TyList::EMPTY,
                trait_lifetimes: vec![],
                self_lifetimes: vec![],
                trait_slots: vec![],
                self_ty,
                methods: vec![],
                assoc: vec![],
                assoc_lifetimes: vec![],
                by: None,
                kind: ImplKind::Poison,
                fills_defaults: false,
                skips: vec![],
            },
        );
        item.generics = generics;
        out.push(item);
    }

    /// A top-level implementation whose source holds a parse diagnostic
    /// (`grammar.recovery.item`): a poisoned impl of its target, lowered
    /// quietly, so a member or a bound of that target reports nothing
    /// more. Its members are not read.
    fn broken_impl(&mut self, n: NodeRef<'_>, at: usize, out: &mut Vec<Item>) {
        let seg = format!("{} #broken{at}", impl_segment(&self.src, n));
        let def = DefId::from_raw(
            self.names
                .paths
                .intern(self.names.module(self.module), PathKind::Impl, &seg)
                .raw(),
        );
        let h = Head {
            name: self.names.syms.intern(&seg),
            def,
            kind: HeadKind::Impl,
            node: n,
            public: true,
            local: None,
            test: None,
        };
        let mark = self.diags.mark();
        let mut gn = Gen::default();
        let generics = self.own_generics(
            Src::child(n, SyntaxKind::GenericParameterList),
            h.def,
            &mut gn,
        );
        let tys: Vec<NodeRef<'_>> = n.children().filter(|c| c.kind().is_type()).collect();
        if let [.., target] = tys.as_slice() {
            let self_ty = self.ty_at(Some(*target), &gn, true);
            Self::poisoned_impl(&h, self_ty, generics, out);
        }
        self.diags.truncate(mark);
    }

    fn impl_item(&mut self, h: &Head<'_>, out: &mut Vec<Item>) {
        let n = h.node;
        let pool = self.names.pool;
        let mut gn = Gen::default();
        let generics = self.own_generics(
            Src::child(n, SyntaxKind::GenericParameterList),
            h.def,
            &mut gn,
        );
        let tys: Vec<NodeRef<'_>> = n.children().filter(|c| c.kind().is_type()).collect();
        let (trait_node, target) = match tys.as_slice() {
            [t] => (None, *t),
            [tr, t, ..] => (Some(*tr), *t),
            [] => return,
        };
        // `ref.lifetime.impl-target`: the target's lifetimes are those of
        // its methods' `self` and `Self`.
        let saved = self.slots.replace(Vec::new());
        let self_ty = self.ty_at(Some(target), &gn, true);
        gn.self_slots = std::mem::replace(&mut self.slots, saved).unwrap_or_default();
        // `ref.lifetime.struct.impl.elided`: a lifetime struct's
        // lifetimes are its last slots.
        if let Some((def, _)) = pool.adt(self_ty)
            && let k = self.r.lifetime_count(def)
            && k > 0
            && gn.self_slots.iter().rev().take(k).all(|l| *l == 0)
            && self.r.frozen.is_none()
        {
            let name = self.names.display_name(def).to_owned();
            let msg = format!(
                "write the lifetime arguments of `{name}`, as in `{name}[T, 'a]`; an elided one is not checked yet in an implementation's target"
            );
            self.diags
                .error(Code::ReferencesNotYetChecked, self.src.span(target), &msg);
        }
        gn.self_ty = Some(self_ty);
        let toks: Vec<_> = n.direct_tokens().collect();
        let by = toks
            .iter()
            .position(|t| self.src.tkind(*t) == Some(TokenKind::Ident) && self.src.text(*t) == "by")
            .and_then(|i| toks.get(i + 1))
            .map(|t| self.src.text(*t).to_owned());
        // `annot.block.structure-use`: `by Structure` must name
        // `std.meta.Structure`, imported with `use` like any other
        // name.
        if by.as_deref() == Some("Structure")
            && self.r.frozen.is_none()
            && !names_std_structure(&self.names, self.scope)
        {
            let at = toks
                .iter()
                .position(|t| {
                    self.src.tkind(*t) == Some(TokenKind::Ident) && self.src.text(*t) == "Structure"
                })
                .map_or_else(|| self.src.span(n), |i| self.src.token_span(toks[i]));
            self.diags.error(
                Code::UnknownTrait,
                at,
                "`Structure` is unknown without `use std.meta.Structure`",
            );
        }
        let bare_param = matches!(pool.get(self_ty), TyData::Param(p) if p.owner == h.def);
        // An inherent implementation cannot target a tuple or a transparent
        // alias, whichever package owns the type it names
        // (`trait.own.inherent.tuple-alias`).
        if trait_node.is_none() && by.is_none() && self.tuple_or_alias_target(target, self_ty, n) {
            if self.r.frozen.is_none() {
                self.diags.error(
                    Code::InvalidImplTarget,
                    self.src.span(n),
                    "an inherent implementation cannot target a tuple or a transparent alias",
                );
            }
            return;
        }
        let (trait_, trait_args, trait_lifetimes, trait_slots, header_bindings) = match trait_node {
            None => (
                DefId::NONE,
                TyList::EMPTY,
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ),
            Some(tn) => {
                let segs = self.segments(tn);
                if segs
                    .first()
                    .is_some_and(|s| self.is_poisoned(self.sym_token(s.1)))
                {
                    Self::poisoned_impl(h, self_ty, generics, out);
                    return;
                }
                let found = self.resolve_path(&segs, self.src.span(tn));
                // `Suspend[T]` is the compiler's suspension type, not a
                // trait (`req.protocol.builtin`).
                if let Some((def, kind)) = found
                    && kind != HeadKind::Trait
                    && self.names.known.is_sealed(def)
                    && !self.in_std()
                {
                    if self.r.frozen.is_none() {
                        let msg = format!(
                            "no trait named `{}`: it is a built-in type, not a trait",
                            self.names.display_name(def)
                        );
                        self.diags
                            .error(Code::UnknownTrait, self.src.span(tn), &msg);
                    }
                    return;
                }
                let saved = self.slots.replace(Vec::new());
                let tv = self.trait_value_from(tn, &gn, Some(self_ty), found);
                let trait_slots = std::mem::replace(&mut self.slots, saved).unwrap_or_default();
                let Some(tv) = tv else {
                    Self::poisoned_impl(h, self_ty, generics, out);
                    return;
                };
                match pool.get(tv) {
                    TyData::TraitValue {
                        def,
                        args,
                        bindings,
                    } => {
                        let k = self.r.lifetime_count(def);
                        let from = trait_slots.len().saturating_sub(k);
                        let lifetimes = trait_slots[from..].to_vec();
                        // Each slot of the trait arguments, where they write
                        // a lifetime (`ref.lifetime.trait.impl-argument`).
                        let written = trait_slots.iter().any(|&l| l != 0)
                            && trait_slots.len() == pool.types().ref_slots(tv);
                        let slots = if written { trait_slots } else { Vec::new() };
                        (def, args, lifetimes, slots, bindings)
                    }
                    _ => return,
                }
            }
        };
        gn.self_trait = (trait_ != DefId::NONE).then_some((trait_, trait_args));
        // An impl head names `Structure` outside a template, an error of
        // its own beside the sealed one below, in both the positive and
        // the negative form (`annot.structure.named-positions.error`).
        if trait_ == self.names.known.structure
            && self.r.frozen.is_none()
            && let Some(tn) = trait_node
        {
            self.diags.error(
                Code::StructureOutsideTemplate,
                self.src.span(tn),
                "`Structure` may be named only inside a template",
            );
        }
        if n.direct_token(&self.src.parse.tokens, TokenKind::Bang)
            .is_some()
        {
            self.negative_impl(h, (trait_, self_ty));
            return;
        }
        // Only the compiler and the standard library implement a sealed
        // trait (`trait.sealed.user-impl`). The rejected implementation
        // is left out, so nothing else is reported about it.
        if !self.in_std() && self.names.known.is_sealed_trait(self.names.paths, trait_) {
            self.sealed_impl_rejected(n, trait_);
            return;
        }
        // A target is a type constructor, never a bare type parameter
        // (`trait.target.bare-parameter`). A derivation template is no
        // implementation (`trait.target.template`). The exceptions are a
        // standard-library numeric family (`trait.target.numeric-family`)
        // and a trait implementation whose target parameter has a sealed
        // bound (`trait.target.sealed-blanket`).
        let numeric_family = bare_param
            && by.as_deref() != Some("Structure")
            && self.in_std()
            && self.numeric_family(&generics);
        let sealed_blanket = bare_param
            && by.is_none()
            && trait_ != DefId::NONE
            && match pool.get(self_ty) {
                TyData::Param(p) => generics
                    .get(usize::from(p.index))
                    .is_some_and(|g| g.sealed_bound(&self.names).is_some()),
                _ => false,
            };
        if bare_param && by.as_deref() != Some("Structure") && !numeric_family && !sealed_blanket {
            if self.r.frozen.is_none() {
                self.diags.error(
                    Code::BareParameterImplTarget,
                    self.src.span(target),
                    "an implementation target must start with a type constructor, not a bare type parameter",
                );
            }
            return;
        }
        let tuple_bound = bare_param
            && generics
                .first()
                .is_some_and(|g| g.bound.is_some_and(|b| b == self.names.known.tuple));
        let union_bound = bare_param
            && generics
                .first()
                .is_some_and(|g| g.bound.is_some_and(|b| b == self.names.known.union_type));
        let kind = match by.as_deref() {
            Some("Structure") if tuple_bound => ImplKind::TupleTemplate,
            Some("Structure") if union_bound => ImplKind::UnionTemplate,
            Some("Structure") if bare_param => ImplKind::Template,
            Some("Structure") => ImplKind::Derivation,
            Some(_) => ImplKind::Delegated,
            None => ImplKind::Written,
        };
        // A template sits in its trait's module or in a module of the same
        // package that re-exports the trait (`annot.template.module`). The
        // rejected template is left out, so it derives nothing.
        if matches!(
            kind,
            ImplKind::Template | ImplKind::TupleTemplate | ImplKind::UnionTemplate
        ) && !self.template_placed(h.def, trait_)
        {
            if self.r.frozen.is_none() {
                self.diags.error(
                    Code::MisplacedDerivation,
                    self.src.span(n),
                    "a template belongs in the module of its trait or a module of the same package that re-exports it",
                );
            }
            return;
        }
        // The package and module that may declare the implementation
        // (`trait.own.*`). The rejected implementation is left out, so no
        // overlap or body error follows it.
        let session = self
            .r
            .session_modules
            .get(self.module)
            .map_or(&[][..], Vec::as_slice);
        if let Some(code) = impl_placement(
            &self.names,
            (self.module, session),
            (trait_, trait_args, self_ty),
            kind,
            numeric_family,
        ) {
            if self.r.frozen.is_none() {
                let name = self.names.display_name(h.def);
                let msg = if code == Code::NonlocalImpl {
                    format!("`{name}` belongs in the module of its trait or target")
                } else {
                    format!("`{name}` is in a package that owns neither its trait nor its target")
                };
                self.diags.error(code, self.src.span(n), &msg);
            }
            return;
        }
        if self.r.frozen.is_none() {
            let head = ImplHead {
                target,
                trait_args,
                self_ty,
            };
            self.impl_head_rules(h, &generics, &head, trait_node.is_some());
        }
        if self.r.frozen.is_none() {
            // A header without a trait never delegates
            // (trait.by.no-trait.error).
            if trait_ == DefId::NONE && kind == ImplKind::Delegated {
                self.diags.error(
                    Code::InvalidDelegation,
                    self.src.span(n),
                    "an implementation without a trait has nothing to delegate; only `by Structure` may follow it",
                );
            }
            // A delegating implementation takes its associated types from
            // the part (trait.by.assoc-binding).
            if trait_ != DefId::NONE && kind == ImplKind::Delegated {
                for c in Src::child(n, SyntaxKind::Block)
                    .iter()
                    .flat_map(|b| b.children())
                    .filter(|c| c.kind() == SyntaxKind::AssociatedTypeDecl)
                {
                    self.diags.error(
                        Code::InvalidDelegation,
                        self.src.span(c),
                        "a delegating implementation takes its associated types from the part, so it binds none",
                    );
                }
            }
        }
        // A block with no trait writes metadata only and declares no
        // members (`annot.no-trait.not-inherent`).
        let block = if trait_ == DefId::NONE && by.as_deref() == Some("Structure") {
            None
        } else {
            Src::child(n, SyntaxKind::Block)
        };
        if trait_ != DefId::NONE {
            self.duplicate_members(block);
        }
        let (methods, assoc_decls) = self.members(
            block,
            h.def,
            trait_ != DefId::NONE,
            trait_ != DefId::NONE,
            &mut gn,
            out,
        );
        if trait_ == DefId::NONE
            && self.r.frozen.is_none()
            && let Some(b) = block
        {
            self.impl_variance(h.def, &generics, (self_ty, &mut gn), b);
        }
        let mut assoc_lifetimes = vec![Vec::new(); header_bindings.len()];
        let mut assoc: Vec<(DefId, Ty)> = header_bindings;
        for (name, _, ty, slots, ..) in assoc_decls {
            if trait_ != DefId::NONE {
                assoc.push((
                    self.names
                        .member(trait_, PathKind::Member, self.names.text(name)),
                    ty.unwrap_or(Ty::POISON),
                ));
                let written = slots.iter().any(|&l| l != 0);
                assoc_lifetimes.push(if written { slots } else { Vec::new() });
            }
        }
        let mut it = Item::new(
            h.def,
            h.name,
            true,
            ItemData::Impl {
                trait_,
                trait_args,
                trait_lifetimes,
                self_lifetimes: gn.self_slots.clone(),
                trait_slots,
                self_ty,
                methods,
                assoc,
                assoc_lifetimes,
                by: by.map(|b| self.sym(&b)),
                kind,
                fills_defaults: self.fills_defaults(h.node),
                skips: self.skips(h.node, &gn),
            },
        );
        it.generics = generics;
        out.push(it);
    }

    /// Whether the template `def` of `trait_` may sit in this module
    /// (`annot.template.module`): the trait's own module, a session
    /// counting as one, or a module of the trait's package whose scope
    /// re-exports it with `pub use`.
    fn template_placed(&self, def: DefId, trait_: DefId) -> bool {
        let session: Vec<PathId> = (self.r.session_modules.get(self.module))
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|m| self.names.module(m))
            .collect();
        if same_module(&self.names, &session, def, trait_) {
            return true;
        }
        let s = self.scope;
        self.names.package_node(def) == self.names.package_node(trait_)
            && s.binding.iter().zip(&s.origin).any(|(b, o)| {
                *o == Origin::PubUse
                    && b.kind == BindingKind::Item
                    && DefId::from_raw(b.value) == trait_
            })
    }

    /// Whether every type parameter is bounded by exactly one of `Num`,
    /// `Integer` and `Float`: the standard library's numeric families
    /// (`trait.target.numeric-family`).
    fn numeric_family(&self, generics: &[Generic]) -> bool {
        let numeric = [
            self.names.known.num,
            self.names.known.integer,
            self.names.known.float,
        ];
        generics.iter().filter(|g| !g.row).all(|g| {
            g.sealed_bound(&self.names)
                .is_some_and(|(b, ..)| numeric.contains(&b))
        })
    }

    /// Whether the target of an inherent implementation is a tuple or a
    /// transparent alias. A primitive name is no alias, whatever the
    /// prelude binds it to.
    fn tuple_or_alias_target(
        &mut self,
        target: NodeRef<'_>,
        self_ty: Ty,
        imp: NodeRef<'_>,
    ) -> bool {
        let segs = self.segments(target);
        let alias = target.kind() == SyntaxKind::NamedType
            && matches!(segs.as_slice(), [(first, _)]
                if !Prim::ALL.iter().any(|p| p.name() == first)
                    && self.resolve_path(&segs, self.src.span(imp)).is_some_and(|(_, k)| k == HeadKind::Alias));
        alias
            || matches!(
                self.names.pool.get(self_ty),
                TyData::Adt(AdtId::Product { .. }, _)
            )
    }

    /// What an implementation head must satisfy: no trait value type or
    /// row extension as a target (`trait.target.trait-value.error`,
    /// `trait.target.row-argument.extension`), and every type parameter
    /// constrained by the head (`trait.overlap.constrained-head`,
    /// `trait.overlap.head-projection`).
    fn impl_head_rules(
        &mut self,
        h: &Head<'_>,
        generics: &[Generic],
        head: &ImplHead<'_>,
        has_trait: bool,
    ) {
        let pool = self.names.pool;
        let span = self.src.span(h.node);
        let args: Vec<Ty> = pool.list_items(head.trait_args).to_vec();
        let roots: Vec<Ty> = args.iter().copied().chain([head.self_ty]).collect();
        let mut impl_target = head.self_ty;
        while let TyData::Ref { inner, .. } = pool.get(impl_target) {
            impl_target = inner;
        }
        if has_trait && matches!(pool.get(impl_target), TyData::TraitValue { .. }) {
            self.diags.error(
                Code::TraitValueImplTarget,
                self.src.span(head.target),
                "a trait value type is never an implementation target",
            );
        }
        if roots.iter().any(|t| {
            ty_any(pool, *t, &mut |d| match d {
                TyData::Fn { row, .. } | TyData::Row(row) => {
                    let r = pool.row_data(row);
                    !r.params.is_empty() && !r.keys.is_empty()
                }
                _ => false,
            })
        }) {
            self.diags.error(
                Code::InvalidImplTarget,
                span,
                "a row argument in an implementation head cannot extend a row parameter",
            );
        }
        let own = |d: &TyData| matches!(d, TyData::Param(p) if p.owner == h.def);
        let projects = roots.iter().any(|t| {
            ty_any(pool, *t, &mut |d| {
                matches!(d, TyData::Assoc { self_ty, .. } if ty_any(pool, self_ty, &mut |x| own(&x)))
            })
        });
        if projects {
            self.diags.error(
                Code::UnconstrainedImplParameter,
                span,
                "an implementation head cannot project one of its type parameters",
            );
            return;
        }
        let mut constrained: HashSet<u16> = HashSet::default();
        let note = |t: Ty, set: &mut HashSet<u16>| {
            ty_any(pool, t, &mut |d| {
                if let TyData::Param(p) = d
                    && p.owner == h.def
                {
                    set.insert(p.index);
                }
                false
            });
        };
        for t in &roots {
            note(*t, &mut constrained);
        }
        // An associated-type binding in the bound of a constrained
        // parameter constrains the parameter it names, and so do a
        // callable bound's inputs, output and row: a callable type has one
        // `Fn` instantiation (`trait.overlap.constrained-binding`).
        let known = &self.names.known;
        let callable = |d: DefId| d == known.fn_trait || d == known.fn_mut_trait;
        loop {
            let before = constrained.len();
            for (i, g) in generics.iter().enumerate() {
                if g.row || !constrained.contains(&u16::try_from(i).unwrap_or(u16::MAX)) {
                    continue;
                }
                for b in &g.bounds {
                    if let TyData::TraitValue {
                        def,
                        args,
                        bindings,
                    } = pool.get(*b)
                    {
                        for (_, t) in bindings {
                            note(t, &mut constrained);
                        }
                        if callable(def) {
                            for &t in pool.list_items(args) {
                                note(t, &mut constrained);
                            }
                        }
                    }
                }
            }
            if constrained.len() == before {
                break;
            }
        }
        for (i, g) in generics.iter().enumerate() {
            if !g.row && !constrained.contains(&u16::try_from(i).unwrap_or(u16::MAX)) {
                let msg = format!(
                    "the type parameter `{}` appears in neither the trait arguments nor the target",
                    self.names.text(g.name)
                );
                self.diags
                    .error(Code::UnconstrainedImplParameter, span, &msg);
            }
        }
    }

    /// `@derive(X, ...)`: the head `impl[T < X, ...] X for D[T, ...]`
    /// (`annot.derive.means`, derived bounds).
    fn derived(&mut self, h: &Head<'_>, generics: &[Generic], members: &[Ty], out: &mut Vec<Item>) {
        let pool = self.names.pool;
        let mut member_params = HashSet::default();
        for &member in members {
            ty_any(pool, member, &mut |data| {
                if let TyData::Param(param) = data
                    && param.owner == h.def
                {
                    member_params.insert(param.index);
                }
                false
            });
        }
        for (d, args) in self.decorators(h.node) {
            if d != "derive" {
                continue;
            }
            for a in args {
                let sym = self.sym(&a);
                if self.is_poisoned(sym) {
                    continue;
                }
                let Some(Binding {
                    kind: BindingKind::Item,
                    value,
                }) = self.scope.lookup(sym)
                else {
                    let hint = if self.scope.lookup(sym).is_none() {
                        self.import_hint(&a)
                    } else {
                        crate::iface::ImportHint::default()
                    };
                    let msg = format!("no trait named `{a}`{}", hint.text);
                    self.diags
                        .error(Code::UnknownTrait, self.src.span(h.node), &msg);
                    hint.add_fix(&self.src, self.diags);
                    continue;
                };
                let tr = DefId::from_raw(value);
                let seg = format!("derive {a} for {}", self.names.text(h.name));
                let def = DefId::from_raw(
                    self.names
                        .paths
                        .intern(self.names.module(self.module), PathKind::Impl, &seg)
                        .raw(),
                );
                let params: Vec<Ty> = (0..generics.len())
                    .map(|i| {
                        let index = u16::try_from(i).unwrap_or(u16::MAX);
                        if generics[i].row {
                            let row = pool.row(&RowData {
                                keys: Vec::new(),
                                params: vec![RowParamRef { owner: def, index }],
                            });
                            pool.intern_ty(&TyData::Row(row))
                        } else {
                            pool.intern_ty(&TyData::Param(ParamRef { owner: def, index }))
                        }
                    })
                    .collect();
                // The type's own parameters, moved to the implementation's.
                let own = |t: Ty| {
                    pool.subst(t, &|p: ParamRef| {
                        (p.owner == h.def).then(|| params.get(usize::from(p.index)).copied())?
                    })
                };
                let mut gs = Vec::new();
                for (i, (g, &param)) in generics.iter().zip(&params).enumerate() {
                    let mut g2 = Generic::plain(g.name);
                    if !g.row && g.const_type.is_none() {
                        // The bounds the type declares on the parameter
                        // stay (`annot.bound.declared`). Only a type parameter
                        // used by a member gets `T < X`
                        // (`annot.bound.params`).
                        g2.bounds = g.bounds.iter().map(|b| own(*b)).collect();
                        g2.bound = g.bound;
                        let index = u16::try_from(i).unwrap_or(u16::MAX);
                        if member_params.contains(&index) {
                            let derived = pool.intern_ty(&TyData::TraitValue {
                                def: tr,
                                args: self.r.fill_trait_args(tr, TyList::EMPTY, Some(param)),
                                bindings: vec![],
                            });
                            if !g2.bounds.contains(&derived) {
                                g2.bounds.push(derived);
                            }
                            g2.bound = g2.bound.or(Some(tr));
                        }
                    }
                    g2.row = g.row;
                    g2.const_type = g.const_type;
                    gs.push(g2);
                }
                let self_ty =
                    pool.intern_ty(&TyData::Adt(AdtId::Declared(h.def), pool.list(&params)));
                let mut it = Item::new(
                    def,
                    self.sym(&seg),
                    true,
                    ItemData::Impl {
                        trait_: tr,
                        trait_args: self.r.fill_trait_args(tr, TyList::EMPTY, Some(self_ty)),
                        trait_lifetimes: vec![],
                        self_lifetimes: vec![],
                        trait_slots: vec![],
                        self_ty,
                        methods: vec![],
                        assoc: vec![],
                        assoc_lifetimes: vec![],
                        by: None,
                        kind: ImplKind::Derived,
                        fills_defaults: false,
                        skips: vec![],
                    },
                );
                it.generics = gs;
                out.push(it);
            }
        }
    }

    /// `@error` on a struct or an enum: the heads of the generated
    /// `impl Display`, `impl Error` and one `impl From[P]` per `@from`
    /// member (spec 14 `annot.error.generates`), each an ordinary
    /// implementation with one method, whose body the checker writes
    /// (`crates/hd_mono/DESIGN.md` §13.14). `fields` are each variant's members (a data
    /// type's fields as its one variant), over the declaration's
    /// parameters. A generic error type gets the generated bounds
    /// (`annot.error.bound.*`).
    fn error_impls(
        &mut self,
        h: &Head<'_>,
        generics: &[Generic],
        fields: &[&[Field]],
        out: &mut Vec<Item>,
    ) {
        use crate::error_type::{Generated, Message, interpolated, label, shape};
        let Some(shape) = shape(&self.src, h.node) else {
            return;
        };
        let pool = self.names.pool;
        let known = self.names.known;
        let param_of = |t: Ty| match pool.get(t) {
            TyData::Param(p) if p.owner == h.def => Some(usize::from(p.index)),
            _ => None,
        };
        // Which roles each parameter plays: the type of an interpolated, a
        // transparent, or a cause member.
        let n = generics.len();
        let (mut shown, mut transparent, mut cause) =
            (vec![false; n], vec![false; n], vec![false; n]);
        for (v, fs) in shape.variants.iter().zip(fields) {
            if v.members.len() != fs.len() {
                continue;
            }
            match v.message {
                Message::Text(msg) => {
                    let used = interpolated(&self.src, msg);
                    for f in *fs {
                        if used.contains(&label(&self.names, f))
                            && let Some(i) = param_of(f.ty)
                        {
                            shown[i] = true;
                        }
                    }
                }
                Message::Transparent => {
                    if let Some(i) = fs.first().and_then(|f| param_of(f.ty)) {
                        transparent[i] = true;
                    }
                }
                Message::Absent => {}
            }
            if let Some(c) = v.cause() {
                let t = fs[c].ty;
                let inner = pool.sole_arg(t, known.option).unwrap_or(t);
                if let Some(i) = param_of(inner) {
                    cause[i] = true;
                }
            }
        }
        let display_bounds: Vec<Vec<DefId>> = (0..n)
            .map(|i| {
                if shown[i] || transparent[i] {
                    vec![known.display]
                } else {
                    vec![]
                }
            })
            .collect();
        let error_bounds: Vec<Vec<DefId>> = (0..n)
            .map(|i| {
                if cause[i] || transparent[i] {
                    vec![known.error]
                } else if shown[i] {
                    vec![known.display, known.inspectable]
                } else {
                    vec![known.inspectable]
                }
            })
            .collect();
        let error_ty = pool.intern_ty(&TyData::TraitValue {
            def: known.error,
            args: TyList::EMPTY,
            bindings: vec![],
        });
        let cause_ref = pool.intern_ty(&TyData::Ref {
            inner: error_ty,
            mutable: false,
            counted: true,
        });
        let cause_ty = pool.applied(known.option, cause_ref);
        let mut heads = Vec::new();
        for g in shape.generated() {
            heads.push(match g {
                Generated::Display => (g, known.display, None, display_bounds.clone()),
                Generated::Error => (g, known.error, None, error_bounds.clone()),
                Generated::From { variant, member } => {
                    let Some(f) = fields.get(variant).and_then(|fs| fs.get(member)) else {
                        continue;
                    };
                    // A `@from` of a bare type parameter generates no `From`
                    // (`annot.error.from.type-parameter`, already reported).
                    if param_of(f.ty).is_some() || pool.has_poison(f.ty) {
                        continue;
                    }
                    (g, known.from, Some(f.ty), vec![vec![]; n])
                }
            });
        }
        for (g, tr, arg, bounds) in heads {
            let def = g.def(&self.names, h.def);
            let mut gs = Vec::new();
            let mut params = Vec::new();
            for (i, decl) in generics.iter().enumerate() {
                let index = u16::try_from(i).unwrap_or(u16::MAX);
                let param = if decl.row {
                    let row = pool.row(&RowData {
                        keys: Vec::new(),
                        params: vec![RowParamRef { owner: def, index }],
                    });
                    pool.intern_ty(&TyData::Row(row))
                } else {
                    pool.intern_ty(&TyData::Param(ParamRef { owner: def, index }))
                };
                params.push(param);
                let mut g2 = Generic::plain(decl.name);
                g2.row = decl.row;
                g2.const_type = decl.const_type;
                if !decl.row && decl.const_type.is_none() {
                    g2.bound = bounds[i].first().copied();
                    g2.bounds = bounds[i]
                        .iter()
                        .map(|&b| {
                            pool.intern_ty(&TyData::TraitValue {
                                def: b,
                                args: self.r.fill_trait_args(b, TyList::EMPTY, Some(param)),
                                bindings: vec![],
                            })
                        })
                        .collect();
                    // `Copy` as on the type's own parameter
                    // (`ref.copy.generic.default`).
                    let copy = self.copy_bound();
                    if decl.bounds.contains(&copy) {
                        g2.bounds.push(copy);
                    }
                }
                gs.push(g2);
            }
            let own = |t: Ty| {
                pool.subst(t, &|p: ParamRef| {
                    (p.owner == h.def).then(|| params.get(usize::from(p.index)).copied())?
                })
            };
            let self_ty = pool.intern_ty(&TyData::Adt(AdtId::Declared(h.def), pool.list(&params)));
            let arg = arg.map(own);
            let trait_args = self.r.fill_trait_args(
                tr,
                arg.map_or(TyList::EMPTY, |a| pool.list(&[a])),
                Some(self_ty),
            );
            let method = g.method();
            let mdef = self.names.member(def, PathKind::Member, method);
            // `Display.to_string` and `Error.source` take `&self`.
            let self_ref = pool.intern_ty(&TyData::Ref {
                inner: self_ty,
                mutable: false,
                counted: false,
            });
            let sig = match (g, arg) {
                (Generated::Display, _) => {
                    FnSig::simple(vec![], vec![(self.sym("self"), self_ref)], Ty::STRING)
                }
                (Generated::Error, _) => {
                    FnSig::simple(vec![], vec![(self.sym("self"), self_ref)], cause_ty)
                }
                (Generated::From { .. }, a) => FnSig::simple(
                    vec![],
                    vec![(self.sym("value"), a.unwrap_or(Ty::POISON))],
                    self_ty,
                ),
            };
            let methods = if g == Generated::Error && !shape.has_cause() {
                Vec::new()
            } else {
                out.push(Item::new(
                    mdef,
                    self.sym(method),
                    true,
                    ItemData::Method {
                        owner: def,
                        sig,
                        has_body: true,
                        call: CallAttrs::default(),
                    },
                ));
                vec![(self.sym(method), mdef)]
            };
            let seg = g.segment(self.names.display_name(h.def));
            let mut it = Item::new(
                def,
                self.sym(&seg),
                true,
                ItemData::Impl {
                    trait_: tr,
                    trait_args,
                    trait_lifetimes: vec![],
                    self_lifetimes: vec![],
                    trait_slots: vec![],
                    self_ty,
                    methods,
                    assoc: vec![],
                    assoc_lifetimes: vec![],
                    by: None,
                    kind: ImplKind::Error,
                    fills_defaults: false,
                    skips: vec![],
                },
            );
            it.generics = gs;
            out.push(it);
        }
    }

    /// A trait's `Self` (its parameter 0), the scope of its header, and
    /// its declared parameters.
    fn trait_generics(&mut self, h: &Head<'_>) -> (Ty, Gen, Vec<Generic>) {
        let self_ty = self.names.pool.intern_ty(&TyData::Param(ParamRef {
            owner: h.def,
            index: 0,
        }));
        self.names
            .paths
            .set_param_name(hd_base::PathId::from_raw(h.def.raw()), 0, "Self");
        let mut gn = Gen {
            self_ty: Some(self_ty),
            self_trait: Some((h.def, TyList::EMPTY)),
            ..Gen::default()
        };
        let gl = Src::child(h.node, SyntaxKind::GenericParameterList);
        // A local trait's parameters from around it lead its own
        // (`names.local-type.refs`).
        let mut generics = self.outer_generics_at((h.def, h.def), 1, &mut gn);
        let offset = 1 + u16::try_from(generics.len()).unwrap_or(u16::MAX - 1);
        generics.extend(self.generics(gl, (h.def, h.def), offset, &mut gn));
        (self_ty, gn, generics)
    }

    /// A trait declaration's supertrait list, as trait-value types over
    /// its `Self`.
    /// `?Copy` adds none, and marks the trait as one a non-copyable type
    /// may implement (`ref.copy.trait.relaxed`).
    fn supers(&mut self, n: NodeRef<'_>, gn: &Gen, self_ty: Ty) -> (Vec<Ty>, Vec<Vec<u16>>) {
        let mut supers = Vec::new();
        let mut written_lifetimes = Vec::new();
        if let Some(bl) = Src::child(n, SyntaxKind::BoundList) {
            let relaxed = self.relaxed_tokens(bl);
            for b in bl.children().filter(|c| c.kind() == SyntaxKind::NamedType) {
                if relaxed.contains(&b.first_token().raw()) {
                    if let Some(t) = self.trait_value(b, gn, Some(self_ty)) {
                        self.relaxed_bound(b, t);
                    }
                    if let TyData::Param(p) = self.names.pool.get(self_ty) {
                        self.r.not_copy.borrow_mut().insert(p.owner);
                    }
                    continue;
                }
                let (t, written) = self.with_slots(|me| me.trait_value(b, gn, Some(self_ty)));
                if let Some(t) = t {
                    // A supertrait bound lists a trait once
                    // (`trait.super.unique`).
                    if self.r.frozen.is_none() && supers.contains(&t) {
                        let msg = format!(
                            "the supertrait `{}` is listed twice",
                            show_ty(&self.names, t)
                        );
                        self.diags
                            .error(Code::DuplicateSupertrait, self.src.span(b), &msg);
                    }
                    supers.push(t);
                    written_lifetimes.push(written);
                }
            }
            self.bound_clashes(self_ty, &supers, self.src.span(bl));
        }
        if let TyData::Param(p) = self.names.pool.get(self_ty)
            && let Some(cut) = self.r.cut_supers.get(&p.owner)
        {
            // A cycle, already reported: its lifetimes are not kept.
            cut_edges(self.names.pool, &mut supers, cut);
            written_lifetimes.clear();
        }
        let lifetimes = self.slot_lists(&supers, written_lifetimes);
        (supers, lifetimes)
    }

    /// Lowers with a slot table, as an implementation header does: the
    /// result, and the lifetime each local reference slot writes.
    fn with_slots<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (R, Vec<u16>) {
        let saved = self.slots.replace(Vec::new());
        let r = f(self);
        (
            r,
            std::mem::replace(&mut self.slots, saved).unwrap_or_default(),
        )
    }

    /// Type `c` and the lifetime each of its local reference slots writes,
    /// then each `Suspend` in it names (`ref.dep.suspension.lifetime`), as
    /// a signature's: [`Generic::default_lifetimes`] and an
    /// implementation's assigned types.
    fn written_type(&mut self, c: NodeRef<'_>, gn: &mut Gen) -> (Ty, Vec<u16>) {
        let saved_held = self.held.replace(Vec::new());
        let (t, mut slots) = self.with_slots(|low| low.ty(Some(c), gn));
        let held = std::mem::replace(&mut self.held, saved_held).unwrap_or_default();
        with_held(&mut slots, [t], &held, self.names.pool.types());
        (t, slots)
    }

    /// The slot-lifetime lists of `tys` (`Generic::bound_lifetimes`): each
    /// of `written` that has one entry per reference slot of its type,
    /// zeros for one that does not, padded with zeros for the types past
    /// `written`; empty when none writes a lifetime.
    fn slot_lists(&self, tys: &[Ty], written: Vec<Vec<u16>>) -> Vec<Vec<u16>> {
        if written.iter().all(|l| l.iter().all(|&x| x == 0)) {
            return Vec::new();
        }
        let pool = self.names.pool.types();
        let mut written = written.into_iter();
        (tys.iter())
            .map(|&t| {
                let n = pool.ref_slots(t);
                written
                    .next()
                    .filter(|l| l.len() == n)
                    .unwrap_or_else(|| vec![0; n])
            })
            .collect()
    }

    /// The declarations of the associated type `name` that `tr[args]`
    /// declares or reaches through its supertraits
    /// (`assoc::assoc_decls`).
    fn assoc_decls(
        &self,
        tr: DefId,
        args: TyList,
        self_ty: Option<Ty>,
        name: Symbol,
    ) -> Vec<(DefId, TyList, DefId)> {
        let pool = self.names.pool.types();
        crate::assoc::assoc_decls(pool, self.r, tr, args, self_ty, self.names.text(name))
    }

    /// What the body `block` of the `@track_caller` function `def` reads
    /// of its call site's record, as [`SiteReads`]: the record when it
    /// names `caller` (`Location::caller()`, `fn.caller.reads`), the
    /// argument texts too when it names `caller_args`
    /// (`fn.caller.record.args`), and what a `@track_caller` function of
    /// another unit it may call reads (`fn.caller.chain`). A function of
    /// this unit it may call becomes a chain edge instead, which
    /// [`caller_chains`] follows once every module is lowered.
    ///
    /// A name counts when the module scope binds it to an item, or when it
    /// heads a module path whose segment names an exported function. A
    /// name that something local shadows still counts, and so does any
    /// `caller`: a record nobody reads costs one argument and static data,
    /// while a missed read loses the call site.
    ///
    /// Cost: one pass over the body's tokens, one scope lookup per name,
    /// and one interface lookup per distinct function of another unit;
    /// in a frozen unit, one interface lookup.
    fn caller_reads(&mut self, def: DefId, block: NodeRef<'_>) -> SiteReads {
        // A frozen unit's interface holds what its chains settled, while
        // the modules lowered now may leave out a chain's callee.
        if self.r.frozen.is_some()
            && let Some(a) = self.r.item(def).and_then(|it| it.fn_attrs().copied())
        {
            return SiteReads {
                site: a.reads_site,
                args: a.reads_args,
            };
        }
        let src = self.src;
        let tokens: Vec<TokenIdx> = src.tokens(block).collect();
        let is_name =
            |t: TokenIdx| matches!(src.tkind(t), Some(TokenKind::Ident | TokenKind::RawIdent));
        let is_dot = |t: TokenIdx| src.tkind(t) == Some(TokenKind::Dot);
        let mut seen: HashSet<DefId> = HashSet::default();
        let mut reads = SiteReads::default();
        let mut i = 0;
        while i < tokens.len() {
            let t = tokens[i];
            i += 1;
            if !is_name(t) {
                continue;
            }
            let text = src.text(t);
            if text == "caller_args" {
                return SiteReads::ARGS;
            }
            reads.site |= text == "caller";
            // A name after `.` is a field or a method, or a module path's
            // segment, which its head reads below.
            if i >= 2 && is_dot(tokens[i - 2]) {
                continue;
            }
            let target = match self.scope.lookup(self.sym_token(t)) {
                Some(Binding {
                    kind: BindingKind::Item | BindingKind::Prelude,
                    value,
                }) => Some(DefId::from_raw(value)),
                // `m.f(...)` or `m.child.f(...)`: the first segment that
                // names an exported function.
                Some(Binding {
                    kind: BindingKind::Module,
                    value,
                }) => {
                    // ruled out: a module binding indexes its scope's modules;
                    // an empty path would export nothing.
                    let mut module = self
                        .scope
                        .modules
                        .get(value as usize)
                        .cloned()
                        .unwrap_or_default();
                    let mut found = None;
                    while i + 1 < tokens.len() && is_dot(tokens[i]) && is_name(tokens[i + 1]) {
                        let seg = tokens[i + 1];
                        i += 2;
                        if let Ok((d, HeadKind::Fn)) = self.r.export(&module, self.sym_token(seg)) {
                            found = Some(d);
                            break;
                        }
                        module.push('.');
                        module.push_str(src.text(seg));
                    }
                    found
                }
                // An ambiguous or a poisoned name calls nothing; the
                // checker reports it.
                Some(Binding {
                    kind: BindingKind::Ambiguous | BindingKind::Poison,
                    ..
                })
                | None => None,
            };
            let Some(d) = target.filter(|&d| d != def && seen.insert(d)) else {
                continue;
            };
            let names = &self.r.cx.names;
            if self
                .r
                .cx
                .world
                .module_unit_node(names, names.module_node(d))
                == Some(self.r.cx.unit)
            {
                self.chains.push((def, d));
            } else if let Some(a) = self
                .r
                .item(d)
                .and_then(|it| it.fn_attrs().copied())
                .filter(FnAttrs::takes_site)
            {
                if a.reads_args {
                    return SiteReads::ARGS;
                }
                reads.site = true;
            }
        }
        reads
    }

    fn item(&mut self, h: &Head<'_>, out: &mut Vec<Item>) {
        let n = h.node;
        // The local declarations in scope are those visible where this one
        // is declared, itself included (`names.local-type.refs`).
        self.enter(h);
        let block = Src::child(n, SyntaxKind::Block);
        let gl = Src::child(n, SyntaxKind::GenericParameterList);
        match h.kind {
            HeadKind::Fn => {
                self.result_required(n, h.public);
                let sig = self.sig(n, h.def, &mut Gen::default());
                let attrs = FnAttrs {
                    call: CallAttrs {
                        intrinsic: self.checked_intrinsic(n, &sig),
                        inline: self.inline_hint(n),
                        configured: false,
                    },
                    literal_fn: self.literal_fn(n),
                    auto_closing: self.auto_closing(n),
                    has_facts: !crate::facts::fact_lines(&self.src, n, |d| {
                        self.valueless_marker(d)
                    })
                    .is_empty(),
                    track_caller: self.track_caller(n),
                    reads_site: false,
                    reads_args: false,
                };
                // `fn.caller.site-argument`: a body the compiler writes may read
                // the record, as `debug_texts`'s does.
                let reads = match block {
                    Some(b) if attrs.track_caller => self.caller_reads(h.def, b),
                    _ => SiteReads::default(),
                };
                let attrs = FnAttrs {
                    reads_site: attrs.track_caller
                        && (reads.site || attrs.call.intrinsic.is_some()),
                    reads_args: reads.args,
                    ..attrs
                };
                out.push(Item::new(h.def, h.name, h.public, ItemData::Fn(sig, attrs)));
            }
            HeadKind::Struct => {
                let mut gn = Gen::default();
                let generics = self.own_generics(gl, h.def, &mut gn);
                let lifetimes = generics.iter().any(|g| g.lifetime);
                let fields = self.fields(block, &gn, lifetimes);
                if self.r.frozen.is_none() {
                    self.field_variance(h.def, &generics, block, &fields);
                    self.data_fields(block, &fields);
                }
                let member_types: Vec<_> = fields.iter().map(|field| field.ty).collect();
                self.derived(h, &generics, &member_types, out);
                self.error_impls(h, &generics, &[fields.as_slice()], out);
                let attrs = self.type_attrs(n, &gn);
                let mut it = Item::new(h.def, h.name, h.public, ItemData::Struct(fields, attrs));
                it.generics = generics;
                out.push(it);
            }
            HeadKind::Enum => {
                let mut gn = Gen::default();
                let generics = self.own_generics(gl, h.def, &mut gn);
                // `ref.lifetime.enum.payload`: a payload records its slots'
                // lifetimes as a lifetime struct's field does.
                let lifetimes = generics.iter().any(|g| g.lifetime);
                let shared_params = Src::child(n, SyntaxKind::ParameterList);
                let nodes: Vec<NodeRef<'_>> = shared_params
                    .iter()
                    .flat_map(|pl| pl.children())
                    .filter(|c| c.kind() == SyntaxKind::Parameter)
                    .collect();
                self.parameter_default_order(&nodes, false, false);
                let mut shared = self.fields(shared_params, &gn, false);
                let check = self.r.frozen.is_none();
                let holder = Src::child(n, SyntaxKind::ParameterList);
                self.shared_type_parameters(&mut shared, holder, &gn, check);
                if check {
                    self.field_variance(h.def, &generics, holder, &shared);
                    self.enum_names(&shared, holder, block);
                }
                let mut variants = Vec::new();
                for v in block
                    .iter()
                    .flat_map(|b| b.children())
                    .filter(|c| c.kind() == SyntaxKind::EnumVariant)
                {
                    let Some(t) = v.name(&self.src.parse.tokens) else {
                        continue;
                    };
                    let text = self.src.text(t).to_owned();
                    let fields =
                        self.fields(Src::child(v, SyntaxKind::ParameterList), &gn, lifetimes);
                    if check {
                        let holder = Src::child(v, SyntaxKind::ParameterList);
                        self.field_variance(h.def, &generics, holder, &fields);
                    }
                    variants.push(Variant {
                        name: self.sym_token(t),
                        def: self.names.member(h.def, PathKind::Variant, &text),
                        fields,
                    });
                }
                let member_types: Vec<_> = shared
                    .iter()
                    .chain(variants.iter().flat_map(|variant| &variant.fields))
                    .map(|field| field.ty)
                    .collect();
                self.derived(h, &generics, &member_types, out);
                let payloads: Vec<&[Field]> =
                    variants.iter().map(|v| v.fields.as_slice()).collect();
                self.error_impls(h, &generics, &payloads, out);
                let data = ItemData::Enum {
                    shared,
                    variants,
                    attrs: self.type_attrs(n, &gn),
                };
                let mut it = Item::new(h.def, h.name, h.public, data);
                it.generics = generics;
                out.push(it);
            }
            HeadKind::Trait => {
                let (self_ty, mut gn, generics) = self.trait_generics(h);
                // A trait's parameters are invariant (types.variance.trait-params).
                if self.r.frozen.is_none()
                    && let Some(gl) = gl
                {
                    for (g, node) in generics.iter().zip(gl.children().filter(|c| {
                        matches!(
                            c.kind(),
                            SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                        )
                    })) {
                        if g.variance != 0 {
                            let msg = format!(
                                "trait parameter `{}` is invariant and takes no marker",
                                self.names.text(g.name)
                            );
                            self.diags
                                .error(Code::InvalidVariance, self.src.span(node), &msg);
                        }
                    }
                }
                let (supers, super_lifetimes) = self.supers(n, &gn, self_ty);
                self.marker_members(self_ty, &supers, block);
                self.duplicate_members(block);
                let (methods, assoc_decls) =
                    self.members(block, h.def, h.public, true, &mut gn, out);
                let mut assoc = Vec::new();
                // A trait's associated type takes no value
                // (`grammar.trait.associated-type.bound`); the parser
                // rejects one, so its type is not lowered.
                for (name, def, _, _, bounds, written) in assoc_decls {
                    let bound_lifetimes = self.slot_lists(&bounds, written);
                    out.push(Item::new(
                        def,
                        name,
                        h.public,
                        ItemData::AssocType {
                            owner: h.def,
                            bounds,
                            bound_lifetimes,
                        },
                    ));
                    assoc.push((name, def));
                }
                let mut it = Item::new(
                    h.def,
                    h.name,
                    h.public,
                    ItemData::Trait(TraitData {
                        methods,
                        assoc,
                        supers,
                        super_lifetimes,
                        relaxed_copy: false,
                    }),
                );
                it.generics = generics;
                out.push(it);
            }
            HeadKind::Impl => self.impl_item(h, out),
            HeadKind::Alias => self.alias_item(h, false, out),
            HeadKind::Newtype => {
                let mut gn = Gen::default();
                let generics = self.own_generics(gl, h.def, &mut gn);
                let t = self.ty_in_slot(1, n.children().find(|c| c.kind().is_type()), &gn);
                // `@derive` on a newtype names implementations from the
                // base type's (`trait.derive.newtype`).
                self.derived(h, &generics, &[t], out);
                let mut it = Item::new(
                    h.def,
                    h.name,
                    h.public,
                    ItemData::Newtype(t, crate::iface::TypeAttrs::default()),
                );
                it.generics = generics;
                out.push(it);
            }
            // The written type alone, which the parser requires
            // (`module.vis.pub.binding.type`): an importer reads it from
            // the header, as Rust's metadata carries a `pub const`'s type.
            HeadKind::Binding => {
                let t = self.ty_in_slot(1, Src::type_child(n), &Gen::default());
                out.push(Item::new(h.def, h.name, h.public, ItemData::Binding(t)));
            }
        }
        if let Some(item) = out.iter_mut().rev().find(|item| item.def == h.def) {
            self.declaration_docs(n, &mut item.docs, &[]);
        }
    }

    /// Attached docs use the same normalization and decorator handling as `hd_doc`.
    fn declaration_docs(
        &self,
        node: NodeRef<'_>,
        out: &mut Vec<(Vec<String>, String)>,
        path: &[String],
    ) {
        let first = node.first_token();
        let head = node.direct_tokens().next().unwrap_or(first);
        let mut parts = vec![hd_syntax::doc_text(
            self.src.text,
            &self.src.parse.tokens,
            first,
        )];
        if head != first {
            parts.push(hd_syntax::doc_text(
                self.src.text,
                &self.src.parse.tokens,
                head,
            ));
        }
        parts.retain(|part| !part.is_empty());
        let text = parts.join("\n");
        if !text.is_empty() {
            out.push((path.to_vec(), text));
        }
        for holder in node
            .children()
            .filter(|n| matches!(n.kind(), SyntaxKind::Block | SyntaxKind::ParameterList))
        {
            for (index, child) in holder.children().enumerate() {
                if !matches!(
                    child.kind(),
                    SyntaxKind::DataField
                        | SyntaxKind::Parameter
                        | SyntaxKind::EmbeddedField
                        | SyntaxKind::EnumVariant
                ) {
                    continue;
                }
                let name = if child.kind() == SyntaxKind::EmbeddedField {
                    Src::type_child(child)
                        .map(|t| self.segments(t))
                        .and_then(|s| s.last().map(|x| x.0.clone()))
                        .unwrap_or_default()
                } else {
                    child
                        .name(&self.src.parse.tokens)
                        .map_or_else(|| index.to_string(), |t| self.src.text(t).to_owned())
                };
                let mut next = path.to_vec();
                next.push(name);
                self.declaration_docs(child, out, &next);
            }
        }
    }

    /// A transparent alias (`types.alias.same`), or a row alias, whose
    /// right side is a row after `$` (`req.row.alias.dollar`), stored
    /// expanded (`req.row.alias.expand.first`). A member of an alias
    /// cycle keeps a poisoned body (`types.alias.cycle`).
    fn alias_item(&mut self, h: &Head<'_>, cyclic: bool, out: &mut Vec<Item>) {
        let n = h.node;
        self.enter(h);
        let mut gn = Gen::default();
        let gl = Src::child(n, SyntaxKind::GenericParameterList);
        // The body names the alias's parameters by position
        // (`KnownItems::alias_params`), so a use of another alias at
        // them, as `A[S]` in `type B[S] = (A[S], A[S])`, is `A`'s body
        // itself.
        let owner = self.names.known.alias_params;
        // Its messages name those parameters as the alias writes them.
        let _shown = crate::ShowAlias::enter(h.def);
        let generics = self.own_generics_as(gl, (h.def, owner), &mut gn);
        let body = n.children().find(|c| c.kind().is_type());
        let saved = self.slots.replace(Vec::new());
        let t = match body {
            _ if cyclic => Ty::POISON,
            Some(b) if b.kind() == SyntaxKind::RequirementRow => {
                if b.direct_token(&self.src.parse.tokens, TokenKind::Dollar)
                    .is_some()
                {
                    let r = self.row(Some(b), &gn);
                    self.names.pool.intern_ty(&TyData::Row(r))
                } else {
                    // `req.row.alias.dollar.missing`
                    let msg = format!(
                        "a row alias's right side is a row written after `$`: write `type {} = $ ...`",
                        self.names.text(h.name)
                    );
                    self.diags
                        .error(Code::GenericKindMismatch, self.src.span(b), &msg);
                    Ty::POISON
                }
            }
            b => self.ty_in_slot(1, b, &gn),
        };
        let lifetimes = std::mem::replace(&mut self.slots, saved).unwrap_or_default();
        let rows = generics.iter().map(|g| g.row).collect();
        self.r
            .aliases
            .borrow_mut()
            .insert(h.def, (rows, t, lifetimes.clone()));
        self.r
            .own_types
            .borrow_mut()
            .insert(h.def, generics.clone());
        let mut it = Item::new(
            h.def,
            h.name,
            h.public,
            ItemData::Alias { body: t, lifetimes },
        );
        it.generics = generics;
        out.push(it);
    }

    /// The unit declarations (by index in `index`) that the part `scan`
    /// of the declaration `n` names, other than through its own generic
    /// parameters.
    fn named_in_order(
        &mut self,
        (n, scan): (NodeRef<'_>, NodeRef<'_>),
        index: &HashMap<DefId, usize>,
    ) -> Vec<usize> {
        let params: Vec<&str> = Src::child(n, SyntaxKind::GenericParameterList)
            .iter()
            .flat_map(|gl| gl.children())
            .filter(|g| {
                matches!(
                    g.kind(),
                    SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                )
            })
            .filter_map(|g| g.name(&self.src.parse.tokens))
            .map(|t| self.src.text(t))
            .collect();
        let mut out = Vec::new();
        for c in scan
            .descendants()
            .filter(|c| c.kind() == SyntaxKind::NamedType)
        {
            let segs = self.segments(c);
            let Some((first, token)) = segs.first() else {
                continue;
            };
            if (segs.len() == 1 && params.contains(&first.as_str()))
                || self.is_poisoned(self.sym_token(*token))
            {
                continue;
            }
            if let Some((d, _)) = self.resolve_path(&segs, self.src.span(c))
                && let Some(&i) = index.get(&d)
            {
                out.push(i);
            }
        }
        out.sort_stable();
        out.dedup();
        out
    }

    /// The declared parameters of a struct, enum or newtype, recorded
    /// for the written types that count or fill them
    /// (`types.generic.too-long`, `types.generic.default.written`). The item's own
    /// lowering reports their diagnostics, so these are dropped.
    fn record_defaults(&mut self, h: &Head<'_>) {
        self.enter(h);
        let gl = Src::child(h.node, SyntaxKind::GenericParameterList);
        let generics = self.own_generics(gl, h.def, &mut Gen::default());
        self.r.own_types.borrow_mut().insert(h.def, generics);
    }

    /// A trait's declared parameters and supertraits, for the references
    /// lowered after it (`Resolver::own_traits`, `Resolver::own_supers`).
    /// The main lowering reports their diagnostics and records their
    /// alias uses.
    fn record_trait_header(&mut self, h: &Head<'_>) {
        self.enter(h);
        self.r.use_at.set((DefId::NONE, 0, 1));
        let (self_ty, gn, generics) = self.trait_generics(h);
        self.r
            .own_traits
            .borrow_mut()
            .entry(h.def)
            .or_insert(generics);
        let (supers, _) = self.supers(h.node, &gn, self_ty);
        self.r
            .own_supers
            .borrow_mut()
            .entry(h.def)
            .or_insert(supers);
    }

    /// `$.Context[$ Row]` (`req.context.row`): a context type indexed by
    /// its row, which expands like any row (`req.row.alias.expand.first`).
    fn context_ty(&mut self, n: NodeRef<'_>, gn: &Gen) -> Ty {
        let Some(c) = n.children().find(|c| c.kind().is_type()) else {
            return Ty::POISON;
        };
        let has_dollar = c.kind() == SyntaxKind::RequirementRow
            && c.direct_token(&self.src.parse.tokens, TokenKind::Dollar)
                .is_some();
        if !has_dollar {
            // The brackets are a row slot (`req.context.dollar`).
            let msg = format!(
                "`$.Context[...]` takes a row written after `$`, as in `$.Context[$ {}]`",
                self.src.text(self.src.first(c))
            );
            self.diags
                .error(Code::GenericKindMismatch, self.src.span(c), &msg);
            return Ty::POISON;
        }
        let row = self.row(Some(c), gn);
        let pool = self.names.pool;
        if !pool.row_data(row).params.is_empty() {
            self.diags.error(
                Code::RowParameterInContext,
                self.src.span(c),
                "`$.Context[...]` takes only a concrete row, not a row parameter",
            );
            return Ty::POISON;
        }
        pool.intern_ty(&TyData::Context(row))
    }
}

/// Whether `h` is a struct, enum or newtype, whose parameters are
/// recorded before any signature is lowered.
fn declares_params(h: &Head<'_>) -> bool {
    matches!(
        h.kind,
        HeadKind::Struct | HeadKind::Enum | HeadKind::Newtype
    )
}

/// Lowers every alias of the unit before any other header, each after
/// the aliases its declaration names, whatever the declaration order
/// (`crates/hd_resolve/DESIGN.md`, "Row aliases and context types in
/// interfaces"). Every struct, enum and newtype takes part in that
/// order, for its generic parameters alone: a written type counts its
/// arguments against them (`types.generic.too-long`) and fills the omitted
/// ones from their defaults (`types.generic.default.written`), so an alias
/// that names it comes after the aliases its defaults name. Every trait
/// takes part for its header, its parameters and supertraits, which a
/// written trait reference fills its arguments from and a binding reaches
/// through (`Lower::record_trait_header`).
/// An alias that expands to itself is `alias-cycle`, reported once per
/// cycle, on its declaration that comes first in the source
/// (`types.alias.cycle.reported`). Returns each module's alias items.
fn lower_aliases(
    r: &Resolver<'_, '_>,
    mods: &[ModIn<'_>],
    all_heads: &[Vec<Head<'_>>],
    scopes: &mut [ModScopes],
    diags: &mut DiagBuf,
) -> Vec<Vec<Item>> {
    let mut sites: Vec<(usize, &Head<'_>)> = Vec::new();
    for (mi, hs) in all_heads.iter().enumerate() {
        sites.extend(
            hs.iter()
                .filter(|h| {
                    matches!(h.kind, HeadKind::Alias | HeadKind::Trait) || declares_params(h)
                })
                .map(|h| (mi, h)),
        );
    }
    let index: HashMap<DefId, usize> = sites
        .iter()
        .enumerate()
        .map(|(i, (_, h))| (h.def, i))
        .collect();
    let locals: Vec<crate::Locals> = all_heads.iter().map(|hs| local_items(hs)).collect();
    let mut scratch = DiagBuf::default();
    let edges: Vec<Vec<usize>> = sites
        .iter()
        .map(|&(mi, h)| {
            let s = &scopes[mi];
            let scope = match (h.test, &s.tests) {
                (Some(_), Some(tests)) => tests,
                _ => &s.scope,
            };
            let mut low = Lower {
                r,
                names: r.cx.names,
                src: mods[mi].src,
                module: &mods[mi].path,
                scope,
                kinds: &s.kinds,
                diags: &mut scratch,
                opaque_result: None,
                result_paths: None,
                kind_reported: HashSet::default(),
                slots: None,
                fn_written: Vec::new(),
                held: None,
                in_field: false,
                locals: &locals[mi],
                at: mods[mi].src.span(h.node).lo,
                outer: Outer::default(),
                outer_lists: Vec::new(),
                outer_self: None,
                outer_trait: None,
                outer_takes_self: false,
                chains: Vec::new(),
            };
            let gl = Src::child(h.node, SyntaxKind::GenericParameterList);
            let scans = match h.kind {
                HeadKind::Alias => [Some(h.node), None],
                HeadKind::Trait => [gl, Src::child(h.node, SyntaxKind::BoundList)],
                _ => [gl, None],
            };
            scans
                .into_iter()
                .flatten()
                .flat_map(|scan| low.named_in_order((h.node, scan), &index))
                .collect()
        })
        .collect();
    let is_alias = |i: usize| sites[i].1.kind == HeadKind::Alias;
    let mut out: Vec<Vec<Item>> = (0..mods.len()).map(|_| Vec::new()).collect();
    for comp in components(&edges) {
        let cyclic = comp.iter().any(|&i| is_alias(i))
            && (comp.len() > 1 || edges[comp[0]].contains(&comp[0]));
        let first = comp.iter().copied().filter(|&i| is_alias(i)).min();
        for &i in &comp {
            let (mi, h) = sites[i];
            let ModScopes {
                scope,
                kinds,
                tests,
                test_diags,
            } = &mut scopes[mi];
            let (scope, diags): (&ModuleScope, &mut DiagBuf) = match (h.test, tests.as_ref()) {
                (Some(_), Some(tests)) => (tests, test_diags),
                _ => (&*scope, &mut *diags),
            };
            let src = mods[mi].src;
            if cyclic && Some(i) == first {
                let names = r.cx.names;
                let others: Vec<String> = comp
                    .iter()
                    .filter(|&&j| j != i)
                    .map(|&j| format!("`{}`", names.text(sites[j].1.name)))
                    .collect();
                let msg = if others.is_empty() {
                    format!("`{}` expands to itself", names.text(h.name))
                } else {
                    format!(
                        "`{}` expands to itself through {}",
                        names.text(h.name),
                        others.join(", ")
                    )
                };
                diags.error(Code::AliasCycle, src.span(h.node), &msg);
            }
            let mut dropped = DiagBuf::default();
            let alias = h.kind == HeadKind::Alias;
            let mut low = Lower {
                r,
                names: r.cx.names,
                src,
                module: &mods[mi].path,
                scope,
                kinds: &*kinds,
                diags: if alias { diags } else { &mut dropped },
                opaque_result: None,
                result_paths: None,
                kind_reported: HashSet::default(),
                slots: None,
                fn_written: Vec::new(),
                held: None,
                in_field: false,
                locals: &locals[mi],
                at: 0,
                outer: Outer::default(),
                outer_lists: Vec::new(),
                outer_self: None,
                outer_trait: None,
                outer_takes_self: false,
                chains: Vec::new(),
            };
            match h.kind {
                HeadKind::Alias => low.alias_item(h, cyclic, &mut out[mi]),
                HeadKind::Trait => low.record_trait_header(h),
                _ => low.record_defaults(h),
            }
            r.use_at.set((DefId::NONE, 0, 1));
        }
    }
    out
}

/// The anchor slot of a signature's type after `params` parameters: its
/// next parameter's, or its result's.
fn param_slot(params: usize) -> u32 {
    u32::try_from(params + 1).unwrap_or(0)
}

/// Moves the bounded alias uses recorded for `items` into them, each
/// distinct set of goals once, at its first recorded slot: O(goals).
fn take_alias_uses(r: &Resolver<'_, '_>, items: &mut [Item]) {
    let mut uses = r.alias_uses.borrow_mut();
    if uses.is_empty() {
        return;
    }
    for it in items.iter_mut() {
        let Some(mut v) = uses.remove(&it.def) else {
            continue;
        };
        let mut seen = HashSet::default();
        v.retain(|u| seen.insert(u.goals.clone()));
        it.alias_uses = v;
    }
}

/// The written head of an implementation, as `impl_head_rules` reads it.
struct ImplHead<'t> {
    target: NodeRef<'t>,
    trait_args: TyList,
    self_ty: Ty,
}

/// Whether `pred` holds of `t` or of any type inside it: every part, an
/// opaque type's arguments and bound included, in written order.
///
/// Cost: each distinct type once, from an explicit stack. `pred` tests a
/// type's data, and a caller's side effect only collects what it finds,
/// the same on a second visit; so a type doubled through n aliases costs
/// n visits, not its 2^n parts, and no native recursion follows its depth.
fn ty_any(pool: &InternPool, t: Ty, pred: &mut dyn FnMut(TyData) -> bool) -> bool {
    let mut seen: HashSet<Ty> = HashSet::default();
    let (mut stack, mut kids) = (vec![t], Vec::new());
    while let Some(t) = stack.pop() {
        if !seen.insert(t) {
            continue;
        }
        crate::work::declaration_type_visit();
        if pred(pool.get(t)) {
            return true;
        }
        kids.clear();
        pool.types().children(t, &mut kids);
        stack.extend(kids.iter().rev());
    }
    false
}

/// `trait.super.acyclic`, `trait.super.cycle-report`: the supertrait graph
/// of the unit's traits has no cycle. A cycle is one error, on its trait
/// that comes first by module and then by source position.
fn supertrait_cycles(
    r: &Resolver<'_, '_>,
    mods: &[ModIn<'_>],
    all_heads: &[Vec<Head<'_>>],
    diags: &mut DiagBuf,
) {
    let mut sites: Vec<(usize, &Head<'_>)> = Vec::new();
    for (mi, hs) in all_heads.iter().enumerate() {
        sites.extend(
            hs.iter()
                .filter(|h| h.kind == HeadKind::Trait)
                .map(|h| (mi, h)),
        );
    }
    let index: HashMap<DefId, usize> = sites
        .iter()
        .enumerate()
        .map(|(i, (_, h))| (h.def, i))
        .collect();
    let pool = r.cx.names.pool;
    // The graph as written: the lowered edges and the cut ones.
    let edges: Vec<Vec<usize>> = sites
        .iter()
        .map(|(_, h)| {
            r.own_supers
                .borrow()
                .get(&h.def)
                .into_iter()
                .flatten()
                .filter_map(|t| pool.trait_value(*t).map(|(def, _)| def))
                .chain(r.cut_supers.get(&h.def).into_iter().flatten().copied())
                .filter_map(|def| index.get(&def).copied())
                .collect()
        })
        .collect();
    for comp in components(&edges) {
        if comp.len() < 2 && !edges[comp[0]].contains(&comp[0]) {
            continue;
        }
        let first = comp.iter().copied().min().unwrap_or(0);
        let (mi, h) = sites[first];
        let names = r.cx.names;
        let others: Vec<String> = comp
            .iter()
            .filter(|&&j| j != first)
            .map(|&j| format!("`{}`", names.text(sites[j].1.name)))
            .collect();
        let msg = if others.is_empty() {
            format!("`{}` is its own supertrait", names.text(h.name))
        } else {
            format!(
                "`{}` is its own supertrait through {}",
                names.text(h.name),
                others.join(", ")
            )
        };
        diags.error(Code::SupertraitCycle, mods[mi].src.span(h.node), &msg);
    }
}

/// Breaks every cycle of the unit's supertrait graph: a depth-first
/// walk from each trait in declaration order, supertraits in declared
/// order, records each edge to a trait still on its path as cut
/// ([`Resolver::cut_supers`]) and drops it from `own_supers`; the lowered
/// declarations leave it out too. What is left is acyclic and keeps every
/// other edge, so a bound on the first trait of a cycle still reaches the
/// rest of it. Each cycle is reported by [`supertrait_cycles`]. Linear in
/// the unit's traits and supertrait edges, once per unit.
fn cut_supertrait_cycles(r: &mut Resolver<'_, '_>, all_heads: &[Vec<Head<'_>>]) {
    let traits: Vec<DefId> = all_heads
        .iter()
        .flatten()
        .filter(|h| h.kind == HeadKind::Trait)
        .map(|h| h.def)
        .collect();
    let index: HashMap<DefId, usize> = traits.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    let pool = r.cx.names.pool;
    let own_supers = r.own_supers.get_mut();
    let edges: Vec<Vec<usize>> = traits
        .iter()
        .map(|d| {
            own_supers
                .get(d)
                .into_iter()
                .flatten()
                .filter_map(|t| pool.trait_value(*t))
                .filter_map(|(def, _)| index.get(&def).copied())
                .collect()
        })
        .collect();
    // 0: not reached; 1: on the current path; 2: done.
    let mut state = vec![0u8; traits.len()];
    let mut cut: HashMap<DefId, Vec<DefId>> = HashMap::default();
    let mut path: Vec<(usize, usize)> = Vec::new();
    for root in 0..traits.len() {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        path.push((root, 0));
        while let Some((v, next)) = path.last_mut() {
            let v = *v;
            let Some(&w) = edges[v].get(*next) else {
                state[v] = 2;
                path.pop();
                continue;
            };
            *next += 1;
            if state[w] == 0 {
                state[w] = 1;
                path.push((w, 0));
            } else if state[w] == 1 {
                // An edge back into the path closes a cycle.
                let to = cut.entry(traits[v]).or_default();
                if !to.contains(&traits[w]) {
                    to.push(traits[w]);
                }
            }
        }
    }
    for (from, to) in &cut {
        if let Some(supers) = own_supers.get_mut(from) {
            cut_edges(pool, supers, to);
        }
    }
    r.cut_supers = cut;
}

/// `supers` without the edges to the traits `cut`, which close a reported
/// supertrait cycle: they become one poison bound, so a bound on the
/// trait satisfies every goal and names every member quietly, as a bound
/// naming no trait does, and the cycle stays the only error.
fn cut_edges(pool: &InternPool, supers: &mut Vec<Ty>, cut: &[DefId]) {
    let before = supers.len();
    supers.retain(|t| pool.trait_value(*t).is_none_or(|(d, _)| !cut.contains(&d)));
    if supers.len() != before && !supers.contains(&Ty::POISON) {
        supers.push(Ty::POISON);
    }
}

/// The strongly connected components of a graph ([`hd_base::scc`]), each
/// after every component it reaches: dependencies first. Members of a
/// component are in index order.
fn components(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let sccs = hd_base::scc::sccs_of(edges);
    (sccs.iter())
        .map(|m| {
            let mut comp: Vec<usize> = m.iter().map(|&x| x as usize).collect();
            comp.sort_stable();
            comp
        })
        .collect()
}

/// The placement error of an implementation head, if it is outside its
/// owners (`trait.own.*`): `OrphanImpl` when no owner is in the impl's
/// package, `NonlocalImpl` when one is but not in this module. An
/// inherent implementation is owned by its target's declaring module,
/// or its fixed built-in std home. `None` for what is no implementation
/// of its own: a template or a derivation block.
///
/// `session` holds the modules that count as `module` too: for a REPL
/// input, `src/lib.hd` and the earlier inputs, since a session is one
/// module ([`SessionScope::modules`]); empty for any other module.
#[must_use]
pub fn impl_placement(
    names: &Names<'_>,
    (module, session): (&str, &[String]),
    (trait_, trait_args, self_ty): (DefId, TyList, Ty),
    kind: ImplKind,
    numeric_family: bool,
) -> Option<Code> {
    let pool = names.pool;
    let std_package = module.split('.').next() == Some("std");
    let numeric_family = std_package && numeric_family;
    let module = names.module(module);
    let session: Vec<PathId> = session.iter().map(|m| names.module(m)).collect();
    let package = names.package_node(DefId::from_raw(module.raw()));
    let ctor_module = |t: Ty| -> Option<PathId> {
        match pool.get(t) {
            TyData::Adt(AdtId::Declared(def), _) | TyData::TraitValue { def, .. }
                if def.get().is_some() =>
            {
                Some(names.module_node(def))
            }
            TyData::Prim(_)
            | TyData::Adt(AdtId::Product { .. }, _)
            | TyData::Fn { .. }
            | TyData::Ref { .. } => Some(names.known.core_module),
            // `trait.target.numeric-family.each`: the validated family
            // stands for primitive types, all declared by the core module.
            TyData::Param(_) if numeric_family => Some(names.known.core_module),
            _ => None,
        }
    };
    let mut owners = Vec::new();
    if trait_ == DefId::NONE {
        // `trait.own.inherent`, `trait.own.module.inherent-target`: only
        // a written inherent block, and only the target's own module.
        if kind != ImplKind::Written {
            return None;
        }
        // Built-in inherent implementations use their fixed std home;
        // a numeric family expands only to the primitives of std.num.
        let home = std_package
            .then(|| {
                if numeric_family && matches!(pool.get(self_ty), TyData::Param(_)) {
                    Some(crate::known::NUM_MODULE)
                } else {
                    names.known.inherent_home(pool, self_ty)
                }
            })
            .flatten();
        if let Some(home) = home {
            owners.push(names.module(home));
        } else {
            owners.extend(ctor_module(self_ty));
        }
    } else {
        if !kind.is_impl() {
            return None;
        }
        owners.push(names.module_node(trait_));
        owners.extend(ctor_module(self_ty));
        owners.extend(
            pool.list_items(trait_args)
                .iter()
                .copied()
                .filter_map(ctor_module),
        );
    }
    if owners.iter().any(|o| *o == module || session.contains(o)) {
        return None;
    }
    let local = owners
        .iter()
        .any(|o| names.package_node(DefId::from_raw(o.raw())) == package);
    Some(if local {
        Code::NonlocalImpl
    } else {
        Code::OrphanImpl
    })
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

/// One module's items by `DefId`, and its impls by the type they target,
/// built once per module so the per-item checks look items up instead of
/// scanning them (#118). Lists keep item order, so every report keeps its
/// order.
pub(crate) struct ItemIndex {
    by_def: HashMap<DefId, usize>,
    by_target: HashMap<DefId, Vec<usize>>,
}

impl ItemIndex {
    pub(crate) fn new(names: &Names<'_>, items: &[Item]) -> Self {
        let mut by_def =
            HashMap::with_capacity_and_hasher(items.len(), hd_base::FixedState::default());
        let mut by_target: HashMap<DefId, Vec<usize>> = HashMap::default();
        for (i, it) in items.iter().enumerate() {
            by_def.entry(it.def).or_insert(i);
            if let ItemData::Impl { self_ty, .. } = &it.data
                && let Some((def, _)) = names.pool.adt(*self_ty)
            {
                by_target.entry(def).or_default().push(i);
            }
        }
        ItemIndex { by_def, by_target }
    }

    /// The item `d`, the first with that `DefId` as a scan would find it.
    pub(crate) fn get<'a>(&self, items: &'a [Item], d: DefId) -> Option<&'a Item> {
        self.by_def.get(&d).and_then(|&i| items.get(i))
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
        &|d| {
            crate::work::item_probe();
            lookup.own.get(*lookup.own_index.get(&d)?)
        },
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

fn has_cfg(src: &Src<'_>, node: NodeRef<'_>) -> bool {
    node.children()
        .filter(|c| c.kind() == SyntaxKind::Decorator)
        .filter_map(|d| decorator_line(src, d))
        .any(|(name, _)| name == "cfg")
}

/// What a `@track_caller` function's body reads of its call site's record
/// ([`Lower::caller_reads`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SiteReads {
    /// The record (`fn.caller.reads`).
    site: bool,
    /// The argument texts too (`fn.caller.record.args`).
    args: bool,
}

impl SiteReads {
    const ARGS: Self = Self {
        site: true,
        args: true,
    };
}

/// `fn.caller.reads` and `fn.caller.record.args` through a chain, across
/// the unit's modules: a `@track_caller` function that may call one of
/// the unit that reads its record passes its call site on, so it reads
/// its own record too, and its records hold argument texts when the
/// callee's do. A chain into another unit was settled while lowering
/// ([`Lower::caller_reads`]), from that unit's interface. `fns` are the
/// unit's functions; the result counts the edges followed.
///
/// Cost: linear in the functions and the chain edges, whatever the chains'
/// width or depth: each function gains each of its two bits at most once,
/// and each edge is followed once per bit its callee gains.
fn caller_chains<'i>(
    fns: impl IntoIterator<Item = (DefId, &'i mut FnAttrs)>,
    edges: &[(DefId, DefId)],
) -> usize {
    if edges.is_empty() {
        return 0;
    }
    let mut callers: HashMap<DefId, Vec<DefId>> = HashMap::default();
    for &(caller, callee) in edges {
        callers.entry(callee).or_default().push(caller);
    }
    let mut attrs: HashMap<DefId, &mut FnAttrs> =
        fns.into_iter().filter(|(_, a)| a.track_caller).collect();
    // Each entry is a callee and the bits its callers take from it.
    let mut work: Vec<(DefId, SiteReads)> = attrs
        .iter()
        .filter(|(_, a)| a.reads_site)
        .map(|(d, a)| {
            let reads = SiteReads {
                site: true,
                args: a.reads_args,
            };
            (*d, reads)
        })
        .collect();
    let mut followed = 0;
    while let Some((callee, reads)) = work.pop() {
        for caller in callers.get(&callee).into_iter().flatten() {
            followed += 1;
            let Some(a) = attrs.get_mut(caller) else {
                continue;
            };
            let gained = SiteReads {
                site: !a.reads_site,
                args: reads.args && !a.reads_args,
            };
            if gained != SiteReads::default() {
                a.reads_site = true;
                a.reads_args |= reads.args;
                work.push((*caller, gained));
            }
        }
    }
    followed
}

/// Validates configured callable pairs after both signatures have been
/// lowered, then keeps their one shared interface item.
fn configured_pairs(
    names: &Names<'_>,
    src: &Src<'_>,
    heads: &[Head<'_>],
    items: &mut Vec<Item>,
    diags: &mut DiagBuf,
    report: bool,
) {
    let mut grouped: HashMap<DefId, Vec<NodeRef<'_>>> = HashMap::default();
    for (def, node) in body_nodes(names, src, heads) {
        grouped.entry(def).or_default().push(node);
    }
    let mut configured = HashSet::default();
    for (def, nodes) in grouped {
        if !nodes.iter().any(|n| has_cfg(src, *n)) {
            continue;
        }
        configured.insert(def);
        if nodes.iter().any(|n| !has_cfg(src, *n)) {
            if report {
                let at = nodes
                    .iter()
                    .find(|n| !has_cfg(src, **n))
                    .copied()
                    .unwrap_or(nodes[0]);
                diags.error(
                    Code::InvalidCfgDeclaration,
                    src.span(at),
                    "every declaration of a configured name needs `@cfg(.Debug)` or `@cfg(.Release)`",
                );
            }
            continue;
        }
        let profiles: Vec<Option<BuildProfile>> =
            nodes.iter().map(|n| cfg_profile(src, *n)).collect();
        if profiles.iter().any(Option::is_none) {
            continue;
        }
        let debug = profiles
            .iter()
            .filter(|p| **p == Some(BuildProfile::Checked))
            .count();
        let release = profiles
            .iter()
            .filter(|p| **p == Some(BuildProfile::Release))
            .count();
        if debug != 1 || release != 1 || nodes.len() != 2 {
            if report {
                let duplicate = |profile| {
                    nodes
                        .iter()
                        .zip(&profiles)
                        .filter(|(_, found)| **found == Some(profile))
                        .nth(1)
                        .map(|(node, _)| *node)
                };
                let at = duplicate(BuildProfile::Checked)
                    .or_else(|| duplicate(BuildProfile::Release))
                    .unwrap_or(nodes[0]);
                diags.error(
                    Code::InvalidCfgDeclaration,
                    src.span(at),
                    "a configured name has exactly one `@cfg(.Debug)` and one `@cfg(.Release)` declaration",
                );
            }
            continue;
        }
        let own: Vec<&Item> = items.iter().filter(|it| it.def == def).collect();
        let same = own.len() == 2
            && own[0].public == own[1].public
            && own[0].generics == own[1].generics
            && same_signature(&own[0].data, &own[1].data);
        if !same && report {
            diags.error(
                Code::InvalidCfgDeclaration,
                src.span(nodes[1]),
                "the `.Debug` and `.Release` declarations must have identical signatures",
            );
        }
    }
    if configured.is_empty() {
        return;
    }
    let mut seen = HashSet::default();
    items.retain(|it| !configured.contains(&it.def) || seen.insert(it.def));
    for it in items.iter_mut().filter(|it| configured.contains(&it.def)) {
        // `body_nodes` yields only functions and methods.
        if let Some(c) = it.call_mut() {
            c.configured = true;
        }
    }
    for it in items {
        let methods = match &mut it.data {
            ItemData::Trait(data) => &mut data.methods,
            ItemData::Impl { methods, .. } => methods,
            _ => continue,
        };
        let mut seen = HashSet::default();
        methods.retain(|(_, def)| seen.insert(*def));
    }
}

/// Whether two declarations of a configured callable have one signature
/// (`annot.cfg.signature`). Their own attributes, such as `@inline`, may
/// differ.
fn same_signature(a: &ItemData, b: &ItemData) -> bool {
    match (a, b) {
        (ItemData::Fn(x, _), ItemData::Fn(y, _)) => x == y,
        (
            ItemData::Method {
                owner: o1,
                sig: s1,
                has_body: b1,
                call: _,
            },
            ItemData::Method {
                owner: o2,
                sig: s2,
                has_body: b2,
                call: _,
            },
        ) => o1 == o2 && s1 == s2 && b1 == b2,
        _ => a == b,
    }
}

/// The traits that a derived trait needs in the same `@derive` list
/// (`trait.derive.related.same-list`): `Hash` and `PartialOrd` need `Eq`, and
/// `Ord` needs `Eq` and `PartialOrd`.
fn needed_traits(known: &KnownItems, tr: DefId) -> Vec<DefId> {
    if tr == known.hash || tr == known.partial_ord {
        vec![known.eq]
    } else if tr == known.ord {
        vec![known.eq, known.partial_ord]
    } else {
        Vec::new()
    }
}

/// Whether two traits are related (`trait.derive.related`): `Hash`,
/// `PartialOrd` and `Ord` each relate to `Eq`, and `Ord` also to `PartialOrd`.
fn related_traits(known: &KnownItems, a: DefId, b: DefId) -> bool {
    let pair = |x: DefId, y: DefId| (a == x && b == y) || (a == y && b == x);
    pair(known.hash, known.eq)
        || pair(known.partial_ord, known.eq)
        || pair(known.ord, known.eq)
        || pair(known.ord, known.partial_ord)
}

/// The related-trait rules of derivation (`trait.derive.related.same-list`,
/// `trait.derive.related.no-mix`), each `@derive` line reported once. A line
/// breaks a rule when it lacks a needed trait, or when one of its traits is
/// related to a trait the module hand-writes for the same type. A line with
/// an unresolved name is skipped: its name already has an error. A line
/// that breaks a rule derives nothing: its error replaces every later
/// error for its implementations (`trait.derive.related.replaces`), in the
/// interface and in every later lowering of the module, which sees the
/// same lines. `report` is false for those later lowerings, whose errors
/// the interface already holds. Returns whether any implementation was
/// dropped.
fn related_derives(
    names: &Names<'_>,
    items: &mut Vec<Item>,
    index: &ItemIndex,
    heads: &[Head<'_>],
    scope: &ModuleScope,
    src: &Src<'_>,
    diags: &mut DiagBuf,
    report: bool,
) -> bool {
    let known = names.known;
    let mut broken: Vec<(DefId, Vec<DefId>)> = Vec::new();
    for h in heads {
        let written: Vec<DefId> = index
            .impls_for(items, h.def)
            .filter_map(|i| match &i.data {
                ItemData::Impl {
                    trait_,
                    kind: ImplKind::Written | ImplKind::Delegated,
                    ..
                } if *trait_ != DefId::NONE => Some(*trait_),
                _ => None,
            })
            .collect();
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
            let traits: Option<Vec<DefId>> = args
                .iter()
                .map(|a| match scope.lookup(names.syms.intern(a)) {
                    Some(Binding {
                        kind: BindingKind::Item,
                        value,
                    }) => Some(DefId::from_raw(value)),
                    _ => None,
                })
                .collect();
            let Some(traits) = traits else {
                continue;
            };
            let short = traits
                .iter()
                .any(|&t| needed_traits(known, t).iter().any(|n| !traits.contains(n)));
            let mixed = traits
                .iter()
                .any(|&t| written.iter().any(|&w| related_traits(known, t, w)));
            if short || mixed {
                if report {
                    let mut missing: Vec<_> = traits
                        .iter()
                        .flat_map(|&t| needed_traits(known, t))
                        .filter(|t| !traits.contains(t))
                        .map(|t| names.display_name(t))
                        .collect();
                    missing.sort_stable();
                    missing.dedup();
                    let detail = if missing.is_empty() {
                        String::new()
                    } else {
                        format!("; missing `{}`", missing.join("`, `"))
                    };
                    diags.error(
                        Code::MixedDerivedLaw,
                        src.span(d),
                        &format!("`@derive` must list the traits a derived trait needs, and cannot mix with hand-written related traits{detail}"),
                    );
                }
                broken.push((h.def, traits));
            }
        }
    }
    if broken.is_empty() {
        return false;
    }
    items.retain(|it| {
        let ItemData::Impl {
            trait_,
            self_ty,
            kind: ImplKind::Derived,
            ..
        } = &it.data
        else {
            return true;
        };
        let Some((def, _)) = names.pool.adt(*self_ty) else {
            return true;
        };
        !broken
            .iter()
            .any(|(ty, traits)| *ty == def && traits.contains(trait_))
    });
    true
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
            let (name, args) = decorator_line(src, d)?;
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

/// The syntax nodes of the derivation blocks among a module's heads.
fn derivation_nodes(
    names: &Names<'_>,
    items: &[Item],
    index: &ItemIndex,
    heads: &[Head<'_>],
) -> Vec<hd_base::NodeIdx> {
    heads
        .iter()
        .filter(|h| h.kind == HeadKind::Impl)
        .filter(|h| {
            index
                .get(items, h.def)
                .is_some_and(|it| derivation_block(names, it))
        })
        .map(|h| h.node.index())
        .collect()
}

/// The placement rules of derivation syntax (`annot.template.unique`, `annot.block.module`, `annot.block.newtype.error`,
/// `annot.line.placement-blocks`, `annot.no-trait.*`), each reported once on
/// the block or member. `extra` holds the targets of blocks that sit in
/// another module of the session, and `blocked` the types that another
/// module of the session gives a derivation block with no trait.
fn placement(
    names: &Names<'_>,
    session: &[PathId],
    (items, extra, mut blocked): (&[Item], &[Item], HashSet<DefId>),
    index: &ItemIndex,
    heads: &[Head<'_>],
    src: &Src<'_>,
    diags: &mut DiagBuf,
) {
    // The traits that already have their one template of each kind.
    let mut templated: HashSet<(DefId, ImplKind)> = HashSet::default();
    // The types that already have their one derivation block with no trait.
    for h in heads.iter().filter(|h| h.kind == HeadKind::Impl) {
        let Some(it) = index.get(items, h.def) else {
            continue;
        };
        let ItemData::Impl {
            trait_,
            by,
            self_ty,
            kind,
            ..
        } = &it.data
        else {
            continue;
        };
        let msg = misplaced_block_in(
            names,
            session,
            &|d| {
                index
                    .get(items, d)
                    .or_else(|| extra.iter().find(|i| i.def == d))
            },
            it,
        );
        if let Some(msg) = msg {
            diags.error(Code::MisplacedDerivation, src.span(h.node), msg);
        }
        // A trait has at most one template of each kind, so a second is an
        // error.
        if matches!(
            kind,
            ImplKind::Template | ImplKind::TupleTemplate | ImplKind::UnionTemplate
        ) && msg.is_none()
            && !templated.insert((*trait_, *kind))
        {
            let msg = match kind {
                ImplKind::TupleTemplate => "a trait has at most one tuple template",
                ImplKind::UnionTemplate => "a trait has at most one union template",
                _ => "a trait has at most one template",
            };
            diags.error(Code::OverlappingImpl, src.span(h.node), msg);
        }
        let traitless = *trait_ == DefId::NONE && by.is_some_and(|b| names.text(b) == "Structure");
        // A type has at most one derivation block with no trait, so a
        // second is an error (`annot.no-trait.unique`). A misplaced block
        // is already one error and counts for nothing.
        if traitless
            && msg.is_none()
            && let Some((def, _)) = names.pool.adt(*self_ty)
            && !blocked.insert(def)
        {
            diags.error(
                Code::OverlappingImpl,
                src.span(h.node),
                "a type has at most one derivation block with no trait",
            );
        }
        let block = derivation_block(names, it);
        for m in Src::child(h.node, SyntaxKind::Block)
            .into_iter()
            .flat_map(NodeRef::children)
        {
            let what = match m.kind() {
                SyntaxKind::Derivation if !block => "a member line belongs in a derivation block",
                SyntaxKind::FnDecl | SyntaxKind::AssociatedTypeDecl if traitless => {
                    "a derivation block with no trait holds only member lines"
                }
                _ => continue,
            };
            diags.error(Code::MisplacedDerivation, src.span(m), what);
        }
    }
    // A derivation block with no trait in a local scope
    // (`annot.no-trait.local`): any such impl not at the module's top level.
    let top: Vec<_> = src.root().children().map(NodeRef::index).collect();
    for n in src.root().descendants() {
        if traitless_block(src, n) && !top.contains(&n.index()) {
            diags.error(
                Code::MisplacedDerivation,
                src.span(n),
                "a derivation block with no trait cannot be local",
            );
        }
    }
}

/// The modules of the REPL input `module`'s session, the input included, as
/// paths; empty for any other module.
fn session_paths(
    names: &Names<'_>,
    module: &str,
    sessions: &HashMap<String, Vec<String>>,
) -> Vec<PathId> {
    let Some(mods) = sessions.get(module) else {
        return Vec::new();
    };
    std::iter::once(module)
        .chain(mods.iter().map(String::as_str))
        .map(|m| names.module(m))
        .collect()
}

/// The declarations, in other modules of the session, that the derivation
/// blocks of `items` target: a block's target is checked where it is
/// declared (`annot.block.newtype.error`, `annot.no-trait.target`).
fn session_targets(
    r: &Resolver<'_, '_>,
    items: &[Item],
    index: &ItemIndex,
    session: &[PathId],
) -> Vec<Item> {
    let names = &r.cx.names;
    let mut out: Vec<Item> = Vec::new();
    if session.is_empty() {
        return out;
    }
    for it in items {
        let ItemData::Impl { self_ty, .. } = &it.data else {
            continue;
        };
        let Some((def, _)) = names.pool.adt(*self_ty) else {
            continue;
        };
        if index.get(items, def).is_some()
            || out.iter().any(|i| i.def == def)
            || !derivation_block(names, it)
        {
            continue;
        }
        let Some(iface) =
            r.cx.world
                .module_unit_node(names, names.module_node(def))
                .and_then(|f| r.cx.world.iface(f))
        else {
            continue;
        };
        if let Some(target) = iface.item(def) {
            out.push(target.clone());
        }
    }
    out
}

/// The types to which an earlier module of the REPL input `module`'s
/// session gives its one derivation block with no trait, so a block in the
/// input is a second one (`annot.no-trait.unique`,
/// `cli.repl.redefine.impl`). Empty for any other module.
fn session_blocks(r: &Resolver<'_, '_>, module: &str) -> HashSet<DefId> {
    let names = &r.cx.names;
    let mut out = HashSet::default();
    for m in r.session_modules.get(module).into_iter().flatten() {
        let Some(iface) = r.cx.world.module_unit(m).and_then(|f| r.cx.world.iface(f)) else {
            continue;
        };
        let node = names.module(m);
        for it in iface.items.impls() {
            if let ItemData::Impl {
                trait_,
                by: Some(by),
                self_ty,
                ..
            } = &it.data
                && *trait_ == DefId::NONE
                && names.text(*by) == "Structure"
                && names.module_node(it.def) == node
                && let Some((def, _)) = names.pool.adt(*self_ty)
            {
                out.insert(def);
            }
        }
    }
    out
}

/// The diagnostics a use of the unit's modules reports when it names
/// nothing (`USE_CODES`), in the order [`build_unit`] meets them:
/// `HeaderCheck(F)` reports them (#248), so the interface entry, keyed
/// by the units F's headers read, holds none. They depend on every
/// unit F's uses reach, and on F's own uses.
pub fn use_diags(cx: &Cx<'_>, mods: &[ModIn<'_>], diags: &mut DiagBuf) {
    let names = &cx.names;
    let all_heads: Vec<Vec<Head<'_>>> = mods
        .iter()
        .map(|m| heads(names, &m.src, &m.path, m.tests))
        .collect();
    let all_uses: Vec<Vec<UseDecl>> = mods.iter().map(|m| use_decls(&m.src, &m.roots)).collect();
    let r = resolver(cx, mods, &all_heads, &all_uses, None);
    for ((m, hs), us) in mods.iter().zip(&all_heads).zip(&all_uses) {
        let mut scoping = DiagBuf::default();
        let _ = scope_of(&r, m, hs, us, &mut scoping);
        diags.append_if(&scoping, &is_use_code);
    }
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

fn is_use_code(code: Code) -> bool {
    USE_CODES.contains(&code)
}

/// The resolver of one unit's lowering: its own heads and `pub use`
/// links, over `frozen` once its interface is built.
fn resolver<'a, 'b>(
    cx: &'b Cx<'a>,
    mods: &[ModIn<'_>],
    all_heads: &[Vec<Head<'_>>],
    all_uses: &[Vec<UseDecl>],
    frozen: Option<Arc<UnitIface>>,
) -> Resolver<'a, 'b> {
    let names = &cx.names;
    let mut r = Resolver {
        cx,
        frozen,
        module_keys: HashMap::default(),
        module_paths: HashMap::default(),
        own: HashMap::default(),
        broken: HashSet::default(),
        pub_uses: HashMap::default(),
        memo: RefCell::new(HashMap::default()),
        visiting: RefCell::new(HashSet::default()),
        loops_reported: RefCell::new(HashSet::default()),
        top_bindings: RefCell::new(HashMap::default()),
        enclosing: RefCell::new(HashMap::default()),
        trait_assoc: HashMap::default(),
        variances: HashMap::default(),
        row_params: HashMap::default(),
        const_params: HashMap::default(),
        aliases: RefCell::new(HashMap::default()),
        in_order: RefCell::new(HashMap::default()),
        alias_uses: RefCell::new(HashMap::default()),
        use_at: Cell::new((DefId::NONE, 0, 1)),
        seeds: HashMap::default(),
        own_traits: RefCell::new(HashMap::default()),
        own_types: RefCell::new(HashMap::default()),
        not_copy: RefCell::new(HashSet::default()),
        own_supers: RefCell::new(HashMap::default()),
        cut_supers: HashMap::default(),
        inputs: mods
            .iter()
            .filter(|m| m.session.is_some())
            .map(|m| m.path.clone())
            .collect(),
        session_modules: mods
            .iter()
            .filter_map(|m| Some((m.path.clone(), m.session.as_ref()?.modules.clone())))
            .collect(),
    };
    for (m, hs) in mods.iter().zip(all_heads) {
        let module = r.intern_module(&m.path);
        for name in broken_names(names, &m.src) {
            r.broken.insert((module, name));
        }
        for h in hs {
            if h.kind == HeadKind::Impl {
                continue;
            }
            // A local declaration is no module member (`names.local-type.static`),
            // and no other module sees a test item (`names.tests.inside-only`).
            if h.local.is_none() && h.test.is_none() {
                r.own.entry((module, h.name)).or_insert((
                    h.def,
                    h.kind,
                    h.public || m.session.is_some(),
                ));
            }
            if let Some(gl) = Src::child(h.node, SyntaxKind::GenericParameterList) {
                let toks = &m.src.parse.tokens;
                let vs = gl
                    .children()
                    .filter(|c| {
                        matches!(
                            c.kind(),
                            SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                        )
                    })
                    .map(|g| {
                        if g.direct_token(toks, TokenKind::Plus).is_some() {
                            1
                        } else if g.direct_token(toks, TokenKind::Minus).is_some() {
                            -1
                        } else {
                            0
                        }
                    })
                    .collect();
                r.variances.insert(h.def, vs);
                let rows = gl
                    .children()
                    .filter(|c| {
                        matches!(
                            c.kind(),
                            SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                        )
                    })
                    .map(|g| g.direct_token(toks, TokenKind::Dollar).is_some())
                    .collect();
                r.row_params.insert(h.def, rows);
                let consts = gl
                    .children()
                    .filter(|c| {
                        matches!(
                            c.kind(),
                            SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                        )
                    })
                    .map(|g| {
                        if g.kind() != SyntaxKind::ConstParameter {
                            return Slot::Type;
                        }
                        Slot::Const(Src::type_child(g).and_then(|t| {
                            let name = m.src.text(m.src.first(t));
                            Prim::ALL
                                .iter()
                                .copied()
                                .find(|p| !p.is_float() && p.name() == name)
                        }))
                    })
                    .collect();
                r.const_params.insert(h.def, consts);
            }
            if h.kind == HeadKind::Trait {
                let assoc = Src::child(h.node, SyntaxKind::Block)
                    .iter()
                    .flat_map(|b| b.children())
                    .filter(|c| c.kind() == SyntaxKind::AssociatedTypeDecl)
                    .filter_map(|c| c.name(&m.src.parse.tokens))
                    .map(|t| m.src.symbol(t, names.syms))
                    .collect();
                r.trait_assoc.insert(h.def, assoc);
            }
        }
        for s in &m.seeds {
            if let Some(k) = s.kind() {
                r.own
                    .entry((module, s.name))
                    .or_insert((s.def, k, s.public));
                r.seeds.insert(s.def, s.clone());
                if let (ItemData::Alias { body, lifetimes }, HeadKind::Alias) = (&s.data, k) {
                    let rows = s.generics.iter().map(|g| g.row).collect();
                    r.aliases
                        .borrow_mut()
                        .insert(s.def, (rows, *body, lifetimes.clone()));
                }
                if let ItemData::Trait(t) = &s.data {
                    r.trait_assoc
                        .insert(s.def, t.assoc.iter().map(|a| a.0).collect());
                }
            }
        }
    }
    for (m, us) in mods.iter().zip(all_uses) {
        let from = r.module_keys[m.path.as_str()];
        for u in us {
            for (local, module, name) in reexports(&r, m, u) {
                let target = r.intern_module(&module);
                r.pub_uses.insert((from, local), (target, name));
            }
        }
    }
    r
}

/// The kind of a generic parameter slot: a type (or row) parameter, or a
/// const parameter with its declared scalar type, `None` when that type
/// is an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Type,
    Const(Option<Prim>),
}

/// A module's top-level bindings by name: each name a root statement
/// `name := e` binds, a chain `a := b := e` binding each name to `e`, with
/// its initializer. When two statements bind one name, the first one's.
/// A named constant reads its initializer here (`types.generic.const.argument`).
/// Built once per module, so a read is one hash lookup (#1673).
/// Cost: one pass over the module's root statements.
#[derive(Debug, Default)]
pub struct TopBindings(HashMap<Box<str>, hd_base::NodeIdx>);

impl TopBindings {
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
        Self(by_name)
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

/// Public declaration and re-export names, grouped by input module.
/// Cost: one pass over the own names and written uses, not an own-name scan
/// per module. Resolution itself shares the resolver's export-chain memo.
fn public_names(
    r: &Resolver<'_, '_>,
    mods: &[ModIn<'_>],
    uses: &[Vec<UseDecl>],
) -> Vec<Vec<Symbol>> {
    let mut own: HashMap<PathId, Vec<Symbol>> = HashMap::default();
    for (&(module, name), &(_, _, public)) in &r.own {
        if public {
            own.entry(module).or_default().push(name);
        }
    }
    mods.iter()
        .zip(uses)
        .map(|(m, us)| {
            let mut names = own
                .remove(&r.module_keys[m.path.as_str()])
                .unwrap_or_default();
            for u in us {
                names.extend(reexports(r, m, u).into_iter().map(|(local, _, _)| local));
            }
            names
        })
        .collect()
}

/// Resolve only public names and their declaration identities: no type or
/// body lowering, interface construction, or implementation indexing.
/// The same name resolver and public-use rules serve ordinary interfaces.
#[must_use]
pub fn public_exports(cx: &Cx<'_>, mods: &[ModIn<'_>]) -> Vec<Export> {
    let all_heads: Vec<_> = mods
        .iter()
        .map(|m| heads(&cx.names, &m.src, &m.path, false))
        .collect();
    let all_uses: Vec<_> = mods.iter().map(|m| use_decls(&m.src, &m.roots)).collect();
    let r = resolver(cx, mods, &all_heads, &all_uses, None);
    let mut seen = HashSet::default();
    let mut exports = Vec::new();
    for (m, names) in mods.iter().zip(public_names(&r, mods, &all_uses)) {
        for name in names {
            if seen.insert((m.path.as_str(), name))
                && let Ok((def, kind)) = r.export(&m.path, name)
            {
                exports.push(Export {
                    module: m.path.clone(),
                    name,
                    def,
                    kind,
                });
            }
        }
    }
    exports
}

/// Resolves and lowers the modules of one unit (§4.10 steps 1 to 4).
/// Without `frozen`, `mods` must be every module of the unit: sibling
/// uses resolve through their heads, and the unit's exports are
/// computed. With `frozen`, sibling uses read its export index, and `mods`
/// may be any subset.
pub fn build_unit(
    cx: &Cx<'_>,
    mods: &[ModIn<'_>],
    frozen: Option<Arc<UnitIface>>,
    diags: &mut DiagBuf,
) -> UnitOut {
    let names = &cx.names;
    let all_heads: Vec<Vec<Head<'_>>> = mods
        .iter()
        .map(|m| heads(names, &m.src, &m.path, m.tests))
        .collect();
    let all_uses: Vec<Vec<UseDecl>> = mods.iter().map(|m| use_decls(&m.src, &m.roots)).collect();
    let mut r = resolver(cx, mods, &all_heads, &all_uses, frozen);
    let mut out = UnitOut {
        modules: Vec::new(),
        exports: Vec::new(),
        private_names: Vec::new(),
        loop_names: Vec::new(),
        broken_names: Vec::new(),
        module_uses: Vec::new(),
    };
    let mut scopes: Vec<ModScopes> = mods
        .iter()
        .zip(&all_heads)
        .zip(&all_uses)
        .map(|((m, hs), us)| {
            // An interface leaves the use diagnostics to `HeaderCheck`
            // ([`use_diags`]).
            let mut scoping = DiagBuf::default();
            let (scope, mut kinds) = scope_of(&r, m, hs, us, &mut scoping);
            diags.append_if(&scoping, &|c| r.frozen.is_some() || !is_use_code(c));
            let mut test_diags = DiagBuf::default();
            let tests = m.tests.then(|| {
                let uses = test_use_decls(&m.src, &m.roots);
                test_scope_of(
                    &r,
                    (&m.src, &m.path),
                    hs,
                    (&scope, &mut kinds),
                    &uses,
                    &mut test_diags,
                )
            });
            ModScopes {
                scope,
                kinds,
                tests,
                test_diags,
            }
        })
        .collect();
    // A use bound above may have filled the memo of this unit's own
    // `pub use` chains while its reads were held: they are read again,
    // recorded, when a lookup needs them.
    r.memo.borrow_mut().clear();
    let alias_items = lower_aliases(&r, mods, &all_heads, &mut scopes, diags);
    cut_supertrait_cycles(&mut r, &all_heads);
    let mut chain_edges: Vec<(DefId, DefId)> = Vec::new();
    for (((m, hs), s), mut items) in mods.iter().zip(&all_heads).zip(scopes).zip(alias_items) {
        let ModScopes {
            scope,
            kinds,
            tests,
            mut test_diags,
        } = s;
        {
            let locals = local_items(hs);
            // A test item's header resolves in its block's scope, and its
            // diagnostics are test code's.
            let parts = [
                (Some(&scope), &mut *diags, false),
                (tests.as_ref(), &mut test_diags, true),
            ];
            for (scope, diags, test) in parts {
                let Some(scope) = scope else { continue };
                let mut low = Lower {
                    r: &r,
                    names: cx.names,
                    src: m.src,
                    module: &m.path,
                    scope,
                    kinds: &kinds,
                    diags,
                    opaque_result: None,
                    result_paths: None,
                    kind_reported: HashSet::default(),
                    slots: None,
                    fn_written: Vec::new(),
                    held: None,
                    in_field: false,
                    locals: &locals,
                    at: 0,
                    outer: Outer::default(),
                    outer_lists: Vec::new(),
                    outer_self: None,
                    outer_trait: None,
                    outer_takes_self: false,
                    chains: Vec::new(),
                };
                // The aliases are lowered already (`lower_aliases`).
                for h in hs
                    .iter()
                    .filter(|h| h.test.is_some() == test && h.kind != HeadKind::Alias)
                {
                    low.item(h, &mut items);
                    r.use_at.set((DefId::NONE, 0, 1));
                }
                if !test {
                    for (at, n) in m.src.broken().enumerate() {
                        if n.kind() == SyntaxKind::ImplDecl {
                            low.broken_impl(n, at, &mut items);
                        }
                    }
                }
                chain_edges.append(&mut low.chains);
            }
        }
        configured_pairs(names, &m.src, hs, &mut items, diags, r.frozen.is_none());
        take_alias_uses(&r, &mut items);
        {
            let not_copy = r.not_copy.borrow();
            for it in items.iter_mut().filter(|i| not_copy.contains(&i.def)) {
                // `impl !Copy` marks a struct, an enum or a newtype
                // (`ref.copy.opt-out`), `< ?Copy` a trait
                // (`ref.copy.trait.relaxed`).
                match &mut it.data {
                    ItemData::Struct(_, a)
                    | ItemData::Enum { attrs: a, .. }
                    | ItemData::Newtype(_, a) => a.not_copy = true,
                    ItemData::Trait(t) => t.relaxed_copy = true,
                    // ruled out: `ref.copy.opt-out.invalid` rejects `impl !Copy`
                    // of any other kind before this point.
                    ItemData::Fn(..)
                    | ItemData::Impl { .. }
                    | ItemData::Method { .. }
                    | ItemData::AssocType { .. }
                    | ItemData::Alias { .. }
                    | ItemData::Binding(_)
                    | ItemData::Builtin => {}
                }
            }
        }
        let mut have: HashSet<DefId> = items.iter().map(|i| i.def).collect();
        for s in &m.seeds {
            if have.insert(s.def) {
                items.push(s.clone());
            }
        }
        // A compiler-supplied member of a trait the module's source
        // declares (`Inspectable.downcast`) joins that trait's methods.
        for s in &m.seeds {
            let ItemData::Method { owner, .. } = &s.data else {
                continue;
            };
            if let Some(ItemData::Trait(t)) = items
                .iter_mut()
                .find(|i| i.def == *owner)
                .map(|i| &mut i.data)
                && !t.methods.iter().any(|(_, d)| *d == s.def)
            {
                t.methods.push((s.name, s.def));
            }
        }
        let mut index = ItemIndex::new(names, &items);
        if r.frozen.is_none() {
            let session = session_paths(names, &m.path, &r.session_modules);
            let extra = session_targets(&r, &items, &index, &session);
            let blocked = session_blocks(&r, &m.path);
            placement(
                names,
                &session,
                (&items, &extra, blocked),
                &index,
                hs,
                &m.src,
                diags,
            );
        }
        let dropped = related_derives(
            names,
            &mut items,
            &index,
            hs,
            &scope,
            &m.src,
            diags,
            r.frozen.is_none(),
        );
        if dropped {
            // Broken `@derive` lines drop their derived implementations
            // above, moving every later item: rebuild their index.
            index = ItemIndex::new(names, &items);
        }
        let anchors = crate::anchor::collect(names, &m.src, hs, &items, &index);
        let blocks = derivation_nodes(names, &items, &index, hs);
        out.modules.push(ModOut {
            items,
            scope,
            tests,
            test_diags,
            kinds,
            anchors,
            blocks,
        });
    }
    let index = UnitItems::new(&out.modules);
    drop_extra_methods(&r, &mut out.modules, &index);
    delegations(&r, &mut out.modules, &index);
    caller_chains(
        out.modules
            .iter_mut()
            .flat_map(|m| m.items.iter_mut())
            .filter_map(|i| match &mut i.data {
                ItemData::Fn(_, a) => Some((i.def, a)),
                _ => None,
            }),
        &chain_edges,
    );
    if r.frozen.is_none() {
        supertrait_cycles(&r, mods, &all_heads, diags);
        let items: HashMap<DefId, &Item> = out
            .modules
            .iter()
            .flat_map(|m| m.items.iter())
            .map(|i| (i.def, i))
            .collect();
        let no_locals = crate::Locals::default();
        for (m, o) in mods.iter().zip(&out.modules) {
            let mut low = Lower {
                r: &r,
                names: cx.names,
                src: m.src,
                module: &m.path,
                scope: &o.scope,
                kinds: &o.kinds,
                diags,
                opaque_result: None,
                result_paths: None,
                kind_reported: HashSet::default(),
                slots: None,
                fn_written: Vec::new(),
                held: None,
                in_field: false,
                locals: &no_locals,
                at: 0,
                outer: Outer::default(),
                outer_lists: Vec::new(),
                outer_self: None,
                outer_trait: None,
                outer_takes_self: false,
                chains: Vec::new(),
            };
            low.check_module_decorators(&items);
        }
    }
    if r.frozen.is_none() {
        decls::check(&r, mods, &all_heads, &out.modules, diags);
        let mut seen = HashSet::default();
        for ((m, us), publics) in mods
            .iter()
            .zip(&all_uses)
            .zip(public_names(&r, mods, &all_uses))
        {
            let module = r.module_keys[m.path.as_str()];
            for name in publics {
                if !seen.insert((module, name)) {
                    continue;
                }
                match r.export(&m.path, name) {
                    Ok((def, kind)) => out.exports.push(Export {
                        module: m.path.clone(),
                        name,
                        def,
                        kind,
                    }),
                    Err(Code::ReExportLoop) => {
                        out.loop_names.push((m.path.clone(), name));
                        let span = us
                            .iter()
                            .find(|u| u.public)
                            .map_or(m.src.span(m.src.root()), |u| u.span);
                        r.report_loop(diags, span, &m.path, name);
                    }
                    Err(_) => {}
                }
            }
        }
        out.exports.sort_stable_by(|a, b| {
            (a.module.as_str(), names.text(a.name)).cmp(&(b.module.as_str(), names.text(b.name)))
        });
        for (m, o) in mods.iter().zip(&out.modules) {
            if m.session.is_none() {
                continue;
            }
            let sc = &o.scope;
            for ((&name, b), origin) in sc.name.iter().zip(&sc.binding).zip(&sc.origin) {
                if b.kind != BindingKind::Module || *origin != Origin::Use {
                    continue;
                }
                if let Some(target) = sc.modules.get(b.value as usize) {
                    // A name an earlier input left in the session is in
                    // this scope too; only the input's own uses are its
                    // record, so a redeclaration names the first input.
                    let inherited = m.session.as_ref().is_some_and(|outer| {
                        outer.scope.lookup(name).is_some_and(|ob| {
                            ob.kind == BindingKind::Module
                                && outer.scope.modules.get(ob.value as usize) == Some(target)
                        })
                    });
                    if inherited {
                        continue;
                    }
                    let local = names.text(name).to_owned();
                    out.module_uses
                        .push((m.path.clone(), local, target.clone()));
                }
            }
        }
        out.module_uses.sort_stable();
        out.private_names = r
            .own
            .iter()
            .filter(|(_, (_, _, public))| !public)
            .map(|(&(module, name), _)| (r.module_text(module).to_owned(), name))
            .collect();
        out.private_names.sort_stable_by(|a, b| {
            (a.0.as_str(), names.text(a.1)).cmp(&(b.0.as_str(), names.text(b.1)))
        });
        out.loop_names.sort_stable_by(|a, b| {
            (a.0.as_str(), names.text(a.1)).cmp(&(b.0.as_str(), names.text(b.1)))
        });
        out.broken_names = r
            .broken
            .iter()
            .filter(|key| !r.own.contains_key(*key))
            .map(|&(module, name)| (r.module_text(module).to_owned(), name))
            .collect();
        out.broken_names.sort_stable_by(|a, b| {
            (a.0.as_str(), names.text(a.1)).cmp(&(b.0.as_str(), names.text(b.1)))
        });
        // A use read quietly while it bound (`bind_uses`); what the
        // lowering made of a name it binds depends on those reads, so
        // they count for each name a lookup consulted.
        for ((m, us), o) in mods.iter().zip(&all_uses).zip(&out.modules) {
            let seen = o.scope.looked_up();
            reread_uses(&r, us, &seen);
            if m.tests {
                reread_uses(&r, &test_use_decls(&m.src, &m.roots), &seen);
            }
        }
    }
    out
}

/// The unit's lowered items by `DefId`, as (module, item): the first of
/// each `DefId`, as a scan would find it. Built once, after every module
/// is lowered, so each implementation finds its trait, part and trait
/// methods by one probe (#1888). The passes that read it only add items
/// after their scan, so the positions hold while it is read.
struct UnitItems(HashMap<DefId, (usize, usize)>);

impl UnitItems {
    fn new(modules: &[ModOut]) -> Self {
        let mut at = HashMap::default();
        for (mi, m) in modules.iter().enumerate() {
            for (ii, it) in m.items.iter().enumerate() {
                at.entry(it.def).or_insert((mi, ii));
            }
        }
        UnitItems(at)
    }

    /// The item `d`: the unit's, or else another unit's or a seed.
    fn get<'a>(
        &self,
        r: &Resolver<'_, '_>,
        modules: &'a [ModOut],
        d: DefId,
    ) -> Option<std::borrow::Cow<'a, Item>> {
        crate::work::item_probe();
        match self.0.get(&d) {
            Some(&(mi, ii)) => Some(std::borrow::Cow::Borrowed(&modules[mi].items[ii])),
            None => r.item(d).map(std::borrow::Cow::Owned),
        }
    }
}

/// Leaves out of a written or delegating implementation each method its
/// trait does not declare (spec 09 `trait.impl.extra-methods`): such a
/// method is no part of the trait implementation, so a later call to it is
/// the ordinary unknown method. The checker reports it once, where its body
/// is checked.
fn drop_extra_methods(r: &Resolver<'_, '_>, modules: &mut [ModOut], index: &UnitItems) {
    // Each trait's method names, hashed once however many implementations
    // it has; `None` for a trait reference that names no trait.
    let mut declared: HashMap<DefId, Option<HashSet<Symbol>>> = HashMap::default();
    let mut drops: Vec<(usize, usize, DefId)> = Vec::new();
    for (mi, m) in modules.iter().enumerate() {
        for (ii, it) in m.items.iter().enumerate() {
            let ItemData::Impl {
                trait_,
                methods,
                kind: ImplKind::Written | ImplKind::Delegated,
                ..
            } = &it.data
            else {
                continue;
            };
            if *trait_ == DefId::NONE {
                continue;
            }
            let names = declared.entry(*trait_).or_insert_with(|| {
                match index.get(r, modules, *trait_).as_deref().map(|i| &i.data) {
                    Some(ItemData::Trait(td)) => Some(td.methods.iter().map(|&(n, _)| n).collect()),
                    _ => None,
                }
            });
            let Some(names) = names else {
                continue;
            };
            crate::work::item_probes(methods.len());
            if methods.iter().any(|(n, _)| !names.contains(n)) {
                drops.push((mi, ii, *trait_));
            }
        }
    }
    for (mi, ii, trait_) in drops {
        if let Some(Some(names)) = declared.get(&trait_)
            && let ItemData::Impl { methods, .. } = &mut modules[mi].items[ii].data
        {
            methods.retain(|(n, _)| names.contains(n));
        }
    }
}

/// The members a delegating implementation `impl Tr for C by E` takes
/// from its part (spec 09 "Delegation", `crates/hd_check/DESIGN.md` (trait solver) §3.10), once every
/// item of the unit is lowered:
///
/// - each associated type of `Tr` is bound to the projection
///   `<F as Tr[A]>::Name`, where `F` is the embedded field `E`'s type at
///   `C`'s arguments (trait.by.assoc-types); normalizing it is an ordinary
///   projection;
/// - each method of `Tr` with a receiver that the body does not write
///   gets a forwarding method, with the trait method's signature at
///   `Self = C[...]` (trait.by.generated-receiver), whose body the checker writes
///   as `Tr::m(self.E, arguments...)` (`hd_check::delegate`).
///
/// A `@derive` on a newtype takes every method of its trait, receiver or
/// not, from the base type the same way, over the newtype's base in place
/// of a field (`trait.derive.newtype.base`; `hd_check::newtype` writes the
/// bodies, which wrap and unwrap the `Self` positions).
///
/// An implementation whose part is not an embedded field of a struct
/// takes nothing: the checker reports it (`invalid-delegation`).
fn delegations(r: &Resolver<'_, '_>, modules: &mut [ModOut], index: &UnitItems) {
    let names = &r.cx.names;
    let pool = names.pool;
    let item = |d: DefId| index.get(r, modules, d);
    let mut found: Vec<Taken> = Vec::new();
    for (mi, m) in modules.iter().enumerate() {
        for (ii, it) in m.items.iter().enumerate() {
            let ItemData::Impl {
                trait_,
                trait_args,
                self_ty,
                methods,
                assoc,
                by,
                kind: kind @ (ImplKind::Delegated | ImplKind::Derived),
                ..
            } = &it.data
            else {
                continue;
            };
            let (trait_, trait_args, self_ty) = (*trait_, *trait_args, *self_ty);
            let TyData::Adt(AdtId::Declared(c), cargs) = pool.get(self_ty) else {
                continue;
            };
            let ca = pool.list_items(cargs);
            let at_args = |t: Ty| {
                pool.subst(t, &|q: ParamRef| {
                    (q.owner == c)
                        .then(|| ca.get(q.index as usize).copied())
                        .flatten()
                })
            };
            // A delegating implementation takes the methods with a receiver
            // from an embedded field. A derived newtype takes every method
            // from its base type (trait.derive.newtype.base).
            let target = item(c);
            let (part, receivers_only) = match (kind, by, target.as_deref().map(|i| &i.data)) {
                (ImplKind::Delegated, Some(by), Some(ItemData::Struct(fields, _))) => {
                    let Some(field) = fields.iter().find(|f| f.embedded && f.name == *by) else {
                        continue;
                    };
                    (at_args(field.ty), true)
                }
                (ImplKind::Derived, _, Some(ItemData::Newtype(inner, _))) => {
                    (at_args(*inner), false)
                }
                _ => continue,
            };
            let trait_item = item(trait_);
            let Some(ItemData::Trait(td)) = trait_item.as_deref().map(|i| &i.data) else {
                continue;
            };
            // What the implementation writes, hashed once: each trait
            // member then asks one probe, not a scan of the written ones.
            crate::work::item_probes(assoc.len() + methods.len());
            let bound: HashSet<DefId> = assoc.iter().map(|&(x, _)| x).collect();
            let written: HashSet<Symbol> = methods.iter().map(|&(w, _)| w).collect();
            let binds: Vec<(DefId, Ty)> = td
                .assoc
                .iter()
                .filter(|(_, a)| !bound.contains(a))
                .map(|&(_, a)| {
                    (
                        a,
                        pool.intern_ty(&TyData::Assoc {
                            assoc: a,
                            trait_,
                            self_ty: part,
                            args: trait_args,
                        }),
                    )
                })
                .collect();
            let targs = pool.list_items(trait_args);
            let mut fwd = Vec::new();
            for &(name, tm) in &td.methods {
                if written.contains(&name) {
                    continue;
                }
                let Some(sig) = item(tm).and_then(|i| i.sig().cloned()) else {
                    continue;
                };
                if receivers_only && sig.params.first().is_none_or(|p| names.text(p.0) != "self") {
                    continue;
                }
                let def = names.member(it.def, PathKind::Member, names.text(name));
                // The trait's `Self` and parameters at the implementation's,
                // the method's own parameters as the forwarder's.
                let at = |q: ParamRef| {
                    if q.owner == trait_ {
                        if q.index == 0 {
                            Some(self_ty)
                        } else {
                            targs.get(usize::from(q.index) - 1).copied()
                        }
                    } else if q.owner == tm {
                        Some(pool.intern_ty(&TyData::Param(ParamRef {
                            owner: def,
                            index: q.index,
                        })))
                    } else {
                        None
                    }
                };
                let ty = |t: Ty| pool.subst(t, &at);
                let generics = sig
                    .generics
                    .iter()
                    .map(|g| Generic {
                        bounds: g.bounds.iter().map(|b| ty(*b)).collect(),
                        default: g.default.map(ty),
                        ..g.clone()
                    })
                    .collect();
                let fsig = FnSig {
                    generics,
                    params: sig.params.iter().map(|(n, t)| (*n, ty(*t))).collect(),
                    defaults: sig.defaults.clone(),
                    ret: ty(sig.ret),
                    row: pool.subst_row(sig.row, &at),
                    suspends: sig.suspends,
                    variadic: sig.variadic,
                    mut_self: sig.mut_self,
                    lifetimes: sig.lifetimes.clone(),
                    fn_lifetimes: sig.fn_lifetimes.clone(),
                    paths: sig.paths.clone(),
                    wheres: sig.wheres.iter().map(|&(p, b)| (ty(p), ty(b))).collect(),
                    crossing: sig.crossing.clone(),
                };
                fwd.push(Item::new(
                    def,
                    name,
                    true,
                    ItemData::Method {
                        owner: it.def,
                        sig: fsig,
                        has_body: true,
                        call: CallAttrs::default(),
                    },
                ));
            }
            found.push(Taken {
                at: (mi, ii),
                binds,
                forwarders: fwd,
            });
        }
    }
    for t in found {
        let items = &mut modules[t.at.0].items;
        if let ItemData::Impl { methods, assoc, .. } = &mut items[t.at.1].data {
            assoc.extend(t.binds);
            methods.extend(t.forwarders.iter().map(|f| (f.name, f.def)));
        }
        items.extend(t.forwarders);
    }
}

/// What one delegating implementation takes from its part: where it is
/// (module, item), its associated-type bindings and its forwarding
/// methods.
struct Taken {
    at: (usize, usize),
    binds: Vec<(DefId, Ty)>,
    forwarders: Vec<Item>,
}

/// One module's scopes while its unit resolves: its own, and with test
/// code, its `tests:` block's, whose diagnostics are kept apart.
struct ModScopes {
    scope: ModuleScope,
    kinds: Kinds,
    tests: Option<ModuleScope>,
    test_diags: DiagBuf,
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
mod caller_chain_tests {
    use super::caller_chains;
    use crate::FnAttrs;
    use hd_base::DefId;

    /// A `@track_caller` function that reads its record when `site`, and
    /// the argument texts too when `args`.
    fn tracked(site: bool, args: bool) -> FnAttrs {
        FnAttrs {
            track_caller: true,
            reads_site: site || args,
            reads_args: args,
            ..FnAttrs::default()
        }
    }

    /// A chain 1000 deep and a fan of 1000 callers: every caller reads
    /// the record and the texts, and each edge is followed at most once
    /// per bit.
    #[test]
    fn chains_mark_each_function_once_at_any_width_and_depth() {
        let def = |i: u32| DefId::from_raw(i + 1);
        let n = 1000;
        // Depth: function i calls i + 1, and the last one reads.
        let mut deep: Vec<FnAttrs> = (0..n).map(|i| tracked(false, i == n - 1)).collect();
        let edges: Vec<_> = (0..n - 1).map(|i| (def(i), def(i + 1))).collect();
        let followed = caller_chains((0..n).map(def).zip(deep.iter_mut()), &edges);
        assert!(deep.iter().all(|a| a.reads_site && a.reads_args));
        assert_eq!(followed, edges.len());
        // Width: every function calls the reader 0, and 20 calls of each
        // other function lead nowhere new.
        let mut wide: Vec<FnAttrs> = (0..n).map(|i| tracked(false, i == 0)).collect();
        let mut edges: Vec<_> = (1..n).map(|i| (def(i), def(0))).collect();
        edges.extend((1..n).flat_map(|i| (1..=20).map(move |k| (def(i), def((i + k) % n)))));
        let followed = caller_chains((0..n).map(def).zip(wide.iter_mut()), &edges);
        assert!(wide.iter().all(|a| a.reads_site && a.reads_args));
        assert!(followed <= edges.len(), "{followed} > {}", edges.len());
        // The same fan, where 0 reads only the location and 1 the texts:
        // a function may gain the record first and the texts later, so an
        // edge is followed at most twice.
        let mut mixed: Vec<FnAttrs> = (0..n).map(|i| tracked(i == 0, i == 1)).collect();
        let followed = caller_chains((0..n).map(def).zip(mixed.iter_mut()), &edges);
        assert!(mixed.iter().all(|a| a.reads_site));
        assert!(!mixed[0].reads_args && mixed[2..].iter().all(|a| a.reads_args));
        assert!(
            followed <= 2 * edges.len(),
            "{followed} > 2 * {}",
            edges.len()
        );
        // The same fan where nothing reads: no function takes a record.
        let mut none: Vec<FnAttrs> = (0..n).map(|_| tracked(false, false)).collect();
        let followed = caller_chains((0..n).map(def).zip(none.iter_mut()), &edges);
        assert!(none.iter().all(|a| !a.reads_site && !a.takes_site()));
        assert_eq!(followed, 0);
        // A reader of the location alone gives its callers no texts.
        let mut site = [tracked(true, false), tracked(false, false)];
        let [reader, relay] = &mut site;
        caller_chains([(def(0), reader), (def(1), relay)], &[(def(1), def(0))]);
        assert!(site[1].reads_site && !site[1].reads_args);
        // A function without `@track_caller` passes nothing on.
        let mut plain = [tracked(true, true), FnAttrs::default()];
        let [reader, untracked] = &mut plain;
        caller_chains([(def(0), reader), (def(1), untracked)], &[(def(1), def(0))]);
        assert!(!plain[1].reads_site && !plain[1].reads_args);
    }
}

#[cfg(test)]
mod prelude_tests {
    use super::{PRELUDE, Src, TEST_PRELUDE, use_decls};
    use hd_base::SliceSort as _;

    fn assert_exports(text: &str, table: &[(&str, &[&str])]) {
        let parsed = hd_syntax::parse(text.as_bytes());
        assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
        let src = Src {
            parse: &parsed,
            text,
            file: hd_base::FileId::from_raw(0),
        };
        let mut exports = Vec::new();
        for declaration in use_decls(&src, &hd_project::UseRoots::default()) {
            if !declaration.public {
                continue;
            }
            assert!(declaration.root_error.is_none());
            assert!(declaration.alias.is_none());
            let mut path = declaration.path;
            if let Some(group) = declaration.group {
                let module = path.join(".");
                for name in group {
                    assert!(name.alias.is_none());
                    exports.push((module.clone(), name.name));
                }
            } else {
                let name = path.pop().expect("an exported name");
                exports.push((path.join("."), name));
            }
        }
        let mut expected: Vec<_> = table
            .iter()
            .flat_map(|(module, names)| {
                names
                    .iter()
                    .map(|name| ((*module).to_owned(), (*name).to_owned()))
            })
            .collect();
        exports.sort_stable();
        expected.sort_stable();
        assert_eq!(exports, expected);
    }

    /// A partial std source is a valid resolver input while its interface
    /// is being built. Missing/private exports must not become bindings.
    #[test]
    fn partial_prelude_binds_only_exports_present_in_the_source() -> Result<(), &'static str> {
        use super::{Cx, ModIn, World, build_unit};
        use crate::{BindingKind, KnownItems, Names, Origin, UnitIface};
        use hd_base::FileId;
        use hd_diag::DiagBuf;
        use hd_intern::{PathTable, ShardedInterner};
        use hd_project::UseRoots;
        use hd_types::InternPool;
        use std::sync::Arc;

        struct PartialStd;
        impl World for PartialStd {
            fn import_hints(&self) -> crate::iface::ImportHints<'_> {
                crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX)
            }

            fn module_unit(&self, module: &str) -> Option<u32> {
                matches!(module, "std.cmp" | "app").then_some(0)
            }
            fn usable(&self, module: &str) -> bool {
                self.module_unit(module).is_some()
            }
            fn test_only(&self, _: &str) -> bool {
                false
            }
            fn published(&self, module: &str) -> Option<bool> {
                self.usable(module).then_some(false)
            }
            fn iface(&self, _: u32) -> Option<Arc<UnitIface>> {
                None
            }
        }

        let text = include_str!("../tests/fixtures/partial-prelude/cmp.hd");
        let parsed = hd_syntax::parse(text.as_bytes());
        assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
        let empty = hd_syntax::parse(b"");
        let pool = InternPool::new();
        let paths = PathTable::new();
        let syms = ShardedInterner::default();
        let known = KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let cx = Cx {
            names,
            unit: 0,
            world: &PartialStd,
        };
        let mods: Vec<_> = [(0, "std.cmp", text, &parsed), (1, "app", "", &empty)]
            .into_iter()
            .map(|(file, path, text, parse)| ModIn {
                path: path.into(),
                roots: UseRoots::default(),
                src: Src {
                    parse,
                    text,
                    file: FileId::from_raw(file),
                },
                seeds: Vec::new(),
                tests: false,
                session: None,
            })
            .collect();
        let mut diags = DiagBuf::default();
        let out = build_unit(&cx, &mods, None, &mut diags);
        assert!(diags.is_empty(), "{:?}", diags.code);
        let scope = &out.modules.get(1).ok_or("app module")?.scope;
        let eq = syms.intern("Eq");
        let binding = scope.lookup(eq).ok_or("public Eq binding")?;
        assert_eq!(binding.kind, BindingKind::Item);
        assert_eq!(binding.value, names.item("std.cmp", "Eq").raw());
        let row = scope.index[&eq] as usize;
        assert_eq!(scope.origin[row], Origin::Prelude);
        for absent in ["Ord", "PartialOrd", "Ordering", "Display", "i32"] {
            assert_eq!(scope.lookup(syms.intern(absent)), None, "{absent}");
        }
        assert_eq!(out.exports.len(), 1);
        assert_eq!(out.exports[0].def, names.item("std.cmp", "Eq"));
        Ok(())
    }

    #[test]
    fn ordinary_prelude_matches_its_hd_exports() {
        assert_exports(include_str!("../../../lib/std/prelude.hd"), PRELUDE);
    }

    #[test]
    fn test_prelude_matches_its_hd_exports() {
        assert_exports(
            include_str!("../../../lib/std/prelude/testing.hd"),
            TEST_PRELUDE,
        );
    }
}

#[cfg(test)]
mod module_key_tests {
    use super::{Cx, Recorded, Resolver, World, resolver};
    use crate::{HeadKind, KnownItems, Names, UnitIface};
    use hd_base::{DefId, PathId};
    use hd_diag::Code;
    use hd_intern::{PathTable, ShardedInterner};
    use hd_types::InternPool;
    use std::sync::Arc;

    std::thread_local! {
        static EXPORT_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    struct Modules;

    impl World for Modules {
        fn import_hints(&self) -> crate::iface::ImportHints<'_> {
            crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX)
        }

        fn module_unit(&self, module: &str) -> Option<u32> {
            EXPORT_LOOKUPS.with(|count| count.set(count.get() + 1));
            match module {
                "app" | "app.a" | "app.z" => Some(0),
                "dep.mod" => Some(1),
                _ => None,
            }
        }

        fn usable(&self, module: &str) -> bool {
            self.module_unit(module).is_some()
        }

        fn test_only(&self, _module: &str) -> bool {
            false
        }

        fn published(&self, module: &str) -> Option<bool> {
            self.usable(module).then_some(false)
        }

        fn iface(&self, _unit: u32) -> Option<Arc<UnitIface>> {
            None
        }
    }

    fn with_resolver(test: impl FnOnce(&mut Resolver<'_, '_>)) {
        let pool = InternPool::new();
        let paths = PathTable::new();
        let syms = ShardedInterner::default();
        let known = KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let cx = Cx {
            names,
            unit: 0,
            world: &Modules,
        };
        test(&mut resolver(&cx, &[], &[], &[], None));
    }

    #[test]
    fn declaring_module_and_package_keep_distinct_identity() {
        with_resolver(|r| {
            let names = &r.cx.names;
            let a = names.item("first.deep.mod", "Same");
            let b = names.item("second.deep.mod", "Same");
            let member = names.member(
                names.local_scope(a, 1),
                hd_intern::PathKind::Member,
                "field",
            );
            assert_eq!(names.module_node(member), names.module_node(a));
            assert_ne!(names.module_node(a), names.module_node(b));
            assert_eq!(names.package_node(member), names.module("first"));
            assert_ne!(names.package_node(a), names.package_node(b));
            assert_eq!(
                names.module_text(names.module_node(member)),
                "first.deep.mod"
            );
            assert_eq!(names.module_of(member), "first.deep.mod");
            assert_eq!(names.module_text(PathId::NONE), "");
        });
    }

    #[test]
    fn node_lookup_keeps_text_worlds_and_recorded_reads() {
        with_resolver(|r| {
            struct Indexed {
                app: PathId,
            }
            impl World for Indexed {
                fn import_hints(&self) -> crate::iface::ImportHints<'_> {
                    crate::iface::ImportHints::Index(&crate::iface::EMPTY_IMPORT_INDEX)
                }

                fn module_unit(&self, _: &str) -> Option<u32> {
                    panic!("node lookup must not fall back to text");
                }
                fn module_path_node(&self, node: PathId) -> Option<&str> {
                    (node == self.app).then_some("app.a")
                }
                fn module_unit_node(&self, _: &Names<'_>, node: PathId) -> Option<u32> {
                    (node == self.app).then_some(0)
                }
                fn usable(&self, _: &str) -> bool {
                    true
                }
                fn test_only(&self, _: &str) -> bool {
                    false
                }
                fn published(&self, _: &str) -> Option<bool> {
                    Some(false)
                }
                fn iface(&self, _: u32) -> Option<Arc<UnitIface>> {
                    None
                }
            }
            let names = &r.cx.names;
            let app = names.module("app.a");
            let missing = names.module("missing");
            assert_eq!(Modules.module_unit_node(names, app), Some(0));
            assert_eq!(Modules.module_unit_node(names, missing), None);
            let world = Indexed { app };
            let recorded = Recorded::new(&world);
            assert_eq!(recorded.module_unit_node(names, app), Some(0));
            assert_eq!(recorded.module_unit_node(names, app), Some(0));
            assert_eq!(recorded.reads().modules, vec!["app.a"]);
            recorded.hold_reads(true);
            assert_eq!(recorded.module_unit_node(names, missing), None);
            assert_eq!(recorded.reads().modules, vec!["app.a"]);
            recorded.hold_reads(false);
            assert_eq!(recorded.module_unit_node(names, missing), None);
            assert_eq!(recorded.reads().modules, vec!["app.a", "missing"]);
        });
    }

    #[test]
    fn keys_preserve_module_identity_and_export_failures() {
        with_resolver(|r| {
            let z = r.intern_module("app.z");
            let a = r.intern_module("app.a");
            assert_eq!(r.intern_module("app.z"), z);
            assert_ne!(a, z);
            assert_eq!(r.module_text(a), "app.a");
            assert_eq!(r.module_keys.len(), 2);
            let name = r.cx.names.syms.intern("visible");
            let def = r.cx.names.item("app.a", "visible");
            r.own.insert((a, name), (def, HeadKind::Fn, true));
            r.pub_uses.insert((z, name), (a, name));
            assert_eq!(r.export("app.z", name), Ok((def, HeadKind::Fn)));
            let hidden = r.cx.names.syms.intern("hidden");
            r.own
                .insert((a, hidden), (DefId::NONE, HeadKind::Fn, false));
            assert_eq!(r.export("app.a", hidden), Err(Code::PrivateImport));
            assert_eq!(r.export("app.z", hidden), Err(Code::UnknownImport));
            assert_eq!(r.export("app", hidden), Err(Code::UnknownImport));
            assert_eq!(r.export("missing", hidden), Err(Code::UnknownModule));
            assert_eq!(r.export("dep.mod", hidden), Err(Code::UnknownModule));
        });
    }

    #[test]
    fn reexport_chains_share_linear_work_without_native_recursion() {
        for (width, depth) in [(100, 2), (1000, 20), (1, 20_000)] {
            with_resolver(|r| {
                let module = r.intern_module("app.a");
                let names = &r.cx.names;
                let tail: Vec<_> = (0..=depth)
                    .map(|i| names.syms.intern(&format!("step_{i}")))
                    .collect();
                let def = names.item("app.a", "value");
                r.own
                    .insert((module, tail[depth]), (def, HeadKind::Fn, true));
                for pair in tail.windows(2) {
                    r.pub_uses.insert((module, pair[0]), (module, pair[1]));
                }
                let roots: Vec<_> = (0..width)
                    .map(|i| names.syms.intern(&format!("entry_{i}")))
                    .collect();
                for &root in &roots {
                    r.pub_uses.insert((module, root), (module, tail[0]));
                }
                EXPORT_LOOKUPS.with(|count| count.set(0));
                for &root in &roots {
                    assert_eq!(r.export("app.a", root), Ok((def, HeadKind::Fn)));
                }
                // Each new link is resolved once. Later roots share the
                // tail's memo; module_unit and usable each query the world.
                let cold = EXPORT_LOOKUPS.with(std::cell::Cell::get);
                assert!(
                    cold <= 2 * (2 * width + depth + 1),
                    "{width}/{depth}: {cold}"
                );
                EXPORT_LOOKUPS.with(|count| count.set(0));
                for &root in &roots {
                    assert_eq!(r.export("app.a", root), Ok((def, HeadKind::Fn)));
                }
                assert_eq!(EXPORT_LOOKUPS.with(std::cell::Cell::get), 2 * width);
                assert!(r.visiting.borrow().is_empty());
            });
        }
    }

    #[test]
    fn cycle_keys_are_canonical_by_text_not_intern_order() {
        with_resolver(|r| {
            let z = r.intern_module("app.z");
            let a = r.intern_module("app.a");
            let name = r.cx.names.syms.intern("value");
            let ka = (a, name);
            let kz = (z, name);
            r.pub_uses.insert(ka, kz);
            r.pub_uses.insert(kz, ka);
            assert_eq!(r.export_cycle(kz), Some(vec![ka, kz]));
            assert_eq!(r.export_cycle(ka), Some(vec![ka, kz]));
            assert_eq!(r.export("app.z", name), Err(Code::ReExportLoop));
            assert!(r.visiting.borrow().is_empty());
            assert_ne!(a, PathId::NONE);
        });
    }
}

/// Appends the lifetimes `Suspend` types name (`held`) to the reference
/// slots' `lifetimes` of `tys`, which it pads first, when one is written
/// (`FnSig::lifetimes`, `Field::lifetimes`).
fn with_held(
    lifetimes: &mut Vec<u16>,
    tys: impl IntoIterator<Item = Ty>,
    held: &[u16],
    pool: hd_types::Types<'_>,
) {
    if held.iter().any(|&l| l != 0) {
        let refs = tys.into_iter().map(|t| pool.ref_slots(t)).sum();
        lifetimes.resize(refs, 0);
        lifetimes.extend(held);
    }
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
        let parsed = hd_syntax::parse(text.as_bytes());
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

#[cfg(test)]
mod opaque_parameter_tests {
    use super::*;

    #[test]
    fn opaque_arguments_visit_each_slot_once_at_1k_and_10k() {
        let pool = InternPool::new();
        let types = pool.types();
        for count in [1000_u16, 10000] {
            let mut generics = Gen::default();
            for index in 0..count {
                generics.opaque_params.push((
                    ParamRef {
                        owner: DefId::from_raw(1),
                        index,
                    },
                    index % 3 == 1,
                ));
            }
            let ((args, probes), visits) = crate::work::count_opaque_arguments(|| {
                crate::work::count_scope_probes(|| {
                    let args = generics.opaque_args(types);
                    for _ in 0..count {
                        assert_eq!(generics.opaque_args(types), args);
                    }
                    types.list_items(args)
                })
            });
            assert_eq!(args.len(), usize::from(count));
            assert_eq!(visits, u64::from(count));
            assert_eq!(probes, 0);
            assert_eq!(
                types.get(args[0]),
                TyData::Param(ParamRef {
                    owner: DefId::from_raw(1),
                    index: 0
                })
            );
            assert!(matches!(types.get(args[1]), TyData::Row(_)));
            assert_eq!(
                types.get(args[2]),
                TyData::Param(ParamRef {
                    owner: DefId::from_raw(1),
                    index: 2
                })
            );
        }
    }

    #[test]
    fn opaque_arguments_restore_enclosing_slots_after_nested_scopes() {
        let pool = InternPool::new();
        let types = pool.types();
        let outer = ParamRef {
            owner: DefId::from_raw(1),
            index: 0,
        };
        let inner = ParamRef {
            owner: DefId::from_raw(2),
            index: 0,
        };
        let mut generics = Gen::default();
        generics.opaque_params.push((outer, false));
        let outer_args = generics.opaque_args(types);
        generics.with_scope(|generics| {
            generics.opaque_params.push((inner, true));
            assert_eq!(types.list_items(generics.opaque_args(types)).len(), 2);
            generics.with_scope(|generics| {
                generics.opaque_params.push((
                    ParamRef {
                        owner: DefId::from_raw(3),
                        index: 0,
                    },
                    false,
                ));
                assert_eq!(types.list_items(generics.opaque_args(types)).len(), 3);
            });
            assert_eq!(types.list_items(generics.opaque_args(types)).len(), 2);
        });
        let (after, visits) = crate::work::count_opaque_arguments(|| generics.opaque_args(types));
        assert_eq!(after, outer_args);
        assert_eq!(visits, 0);
    }

    #[test]
    fn opaque_arguments_cache_tracks_trait_self() {
        let pool = InternPool::new();
        let types = pool.types();
        let integer = types.intern_ty(&TyData::Prim(Prim::I32));
        let string = types.intern_ty(&TyData::Prim(Prim::String));
        let mut generics = Gen {
            self_trait: Some((DefId::from_raw(1), TyList::EMPTY)),
            self_ty: Some(integer),
            ..Gen::default()
        };
        assert_eq!(generics.opaque_args(types), types.list(&[integer]));
        generics.self_ty = Some(string);
        assert_eq!(generics.opaque_args(types), types.list(&[string]));
        generics.self_trait = None;
        assert_eq!(generics.opaque_args(types), TyList::EMPTY);
    }
}
