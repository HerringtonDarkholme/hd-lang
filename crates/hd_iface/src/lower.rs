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

use hd_base::{BuildProfile, DefId, Span};
use hd_diag::{Code, DiagBuf};

use hd_syntax::{NodeRef, SyntaxKind};

use crate::iface::{HeadKind, Item};
use crate::view::Src;

use crate::ModuleScope;

/// The kind of every item a scope can name.
pub(crate) type Kinds = HashMap<DefId, HeadKind>;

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
