//! Which decorators of a function attach a value (annotations, "Function
//! Facts"): every decorator line but the ones the compiler reads itself.

use hd_base::{DefId, NodeIdx, PathId, Span, Symbol, UnitId};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_types::AdtId;

use crate::iface::derived_target;
use crate::view::Src;
use crate::{Binding, BindingKind, Item, ItemData, Lookup, Mark, MarkKind, ModuleScope, Names};
use hd_intern::PathKind;
use hd_types::TyData;

/// A declaration, or a member of one, named where source writes it: in a
/// header or a body, never in a `use` (`cli.lint.deprecated`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenUse {
    /// The item whose header or body writes the name.
    pub owner: DefId,
    pub def: DefId,
    /// The member's names below `def`, as [`Mark::member`] keys them;
    /// empty for `def` itself.
    pub member: Vec<Symbol>,
    /// The written name.
    pub span: Span,
}

/// The decorators that are not facts: each is read by the compiler.
const COMPILER_DECORATORS: &[&str] = &[
    "derive",
    "error",
    "from",
    "source",
    "intrinsic",
    "host",
    "cfg",
    "auto_closing",
    "track_caller",
    "must_use",
    "literal_default",
    "deprecated",
    "experimental",
];

/// A decorator line's callee, without its call and type-argument wrappers.
fn callee(d: NodeRef<'_>) -> Option<NodeRef<'_>> {
    callee_of(d.children().next()?)
}

/// Expression `e` without its call and type-argument wrappers.
#[must_use]
pub fn callee_of(e: NodeRef<'_>) -> Option<NodeRef<'_>> {
    let callee = match e.kind() {
        SyntaxKind::CallExpr => e.children().next()?,
        _ => e,
    };
    if callee.kind() == SyntaxKind::TypeArgsExpr {
        callee.children().next()
    } else {
        Some(callee)
    }
}

/// A decorator line whose callee is a plain name: `@name`, `@name(...)` or
/// `@name::[T](...)`.
pub(crate) struct DecoParts<'t> {
    pub callee: NodeRef<'t>,
    pub args: Option<NodeRef<'t>>,
    /// The callee carries type arguments.
    pub typed: bool,
    /// The line calls nothing: `@name`.
    pub bare: bool,
}

/// The kind and message of a `@deprecated` or `@experimental` line, read
/// from syntax as lowering records it (`annot.lifecycle.interface`), for
/// the readers of source such as `hd doc`. `None` for any other line.
#[must_use]
pub fn lifecycle_line(src: &Src<'_>, d: NodeRef<'_>) -> Option<(crate::MarkKind, Option<String>)> {
    let parts = decorator_parts(d)?;
    let kind = match src.text(src.first_ident(parts.callee)?) {
        "deprecated" => crate::MarkKind::Deprecated,
        "experimental" => crate::MarkKind::Experimental,
        _ => return None,
    };
    let message = parts
        .args
        .and_then(|args| crate::literal::literal_text(src, sole_arg(args)?));
    Some((kind, message))
}

/// The value of an argument list's one positional argument.
pub(crate) fn sole_arg(args: NodeRef<'_>) -> Option<NodeRef<'_>> {
    let mut all = args.children();
    let (Some(one), None) = (all.next(), all.next()) else {
        return None;
    };
    if one.kind() != SyntaxKind::Argument {
        return None;
    }
    let mut inner = one.children();
    let (Some(value), None) = (inner.next(), inner.next()) else {
        return None;
    };
    Some(value)
}

pub(crate) fn decorator_parts(d: NodeRef<'_>) -> Option<DecoParts<'_>> {
    let e = d.children().next()?;
    let bare = e.kind() != SyntaxKind::CallExpr;
    let written = if bare { e } else { e.children().next()? };
    let callee = callee(d)?;
    (callee.kind() == SyntaxKind::NameExpr).then(|| DecoParts {
        callee,
        args: if bare {
            None
        } else {
            Src::child(e, SyntaxKind::ArgumentList)
        },
        typed: written.kind() == SyntaxKind::TypeArgsExpr,
        bare,
    })
}

/// Whether a decorator line is one the compiler consumes as a marker of
/// its target (`@intrinsic`, `@from`, `@source`, `@auto_closing`,
/// `@track_caller`, `@must_use`, `@literal_default`, `@deprecated`,
/// `@experimental`) rather than a value it attaches.
#[must_use]
pub fn is_marker(src: &Src<'_>, d: NodeRef<'_>) -> bool {
    matches!(
        line(src, d),
        Some((Some(name), _)) if matches!(
            name.as_str(),
            "intrinsic"
                | "from"
                | "source"
                | "auto_closing"
                | "track_caller"
                | "must_use"
                | "literal_default"
                | "deprecated"
                | "experimental"
        )
    )
}

/// The name a decorator line writes, with its expression node.
fn line<'t>(src: &Src<'t>, d: NodeRef<'t>) -> Option<(Option<String>, NodeRef<'t>)> {
    let e = d.children().next()?;
    let callee = callee(d)?;
    let name = (callee.kind() == SyntaxKind::NameExpr)
        .then(|| src.first_ident(callee))
        .flatten()
        .map(|t| src.text(t).to_owned());
    Some((name, e))
}

/// The names a path expression writes, outermost first: `a`, `a.b` or
/// `m.T.V`. A chain
/// whose base is not a name (`make().helper`) names no path, so it has
/// none: its last link alone would name an unrelated top-level `helper`.
/// A loop down the chain, so a long `a.b.c...` takes no stack per link.
#[must_use]
pub fn name_path<'t>(src: &Src<'t>, n: NodeRef<'_>) -> Vec<&'t str> {
    let mut at = n;
    let mut out = Vec::new();
    loop {
        match at.kind() {
            SyntaxKind::NameExpr => break,
            SyntaxKind::FieldExpr | SyntaxKind::PathExpr => {
                out.push(src.text(src.last(at)));
                let Some(base) = at.children().next() else {
                    return Vec::new();
                };
                at = base;
            }
            _ => return Vec::new(),
        }
    }
    out.push(src.text(src.first(at)));
    out.reverse();
    out
}

/// The declaration the names `path` reach from `scope`: an item it binds,
/// or an export of a module it binds, which `export` looks up. `None` when
/// the path does not resolve; this emits no error.
#[must_use]
pub fn path_def(
    names: &Names<'_>,
    scope: &ModuleScope,
    export: &dyn Fn(&str, Symbol) -> Option<DefId>,
    path: &[&str],
) -> Option<DefId> {
    let (&first, rest) = path.split_first()?;
    let binding = scope.lookup(names.syms.intern(first))?;
    match (binding.kind, rest) {
        (BindingKind::Item, []) => Some(DefId::from_raw(binding.value)),
        (BindingKind::Module, [.., last]) => {
            let base = scope.modules.get(binding.value as usize)?;
            // A `use` of a module brings in that module alone, not its
            // children. A root module's name is the exception.
            let module = match &rest[..rest.len() - 1] {
                [] => base.clone(),
                _ if base.contains('.') => return None,
                inner => format!("{base}.{}", inner.join(".")),
            };
            export(&module, names.syms.intern(last))
        }
        _ => None,
    }
}

/// Resolves a decorator's callee through the module's scope and its
/// exports ([`path_def`]). An unresolved decorator is checked as an
/// ordinary expression, which reports it.
#[must_use]
pub fn decorator_def(
    src: &Src<'_>,
    names: &Names<'_>,
    scope: &ModuleScope,
    export: &dyn Fn(&str, Symbol) -> Option<DefId>,
    d: NodeRef<'_>,
) -> Option<DefId> {
    path_def(names, scope, export, &name_path(src, callee(d)?))
}

/// The expressions of the decorators before `node` that attach a value, in
/// source order. `compiler` marks decorator nodes the compiler consumes.
#[must_use]
pub fn fact_lines<'t>(
    src: &Src<'t>,
    node: NodeRef<'t>,
    mut compiler: impl FnMut(NodeRef<'t>) -> bool,
) -> Vec<NodeRef<'t>> {
    node.children()
        .filter(|c| c.kind() == SyntaxKind::Decorator)
        .filter(|d| !compiler(*d))
        .filter_map(|d| line(src, d))
        .filter(|(name, _)| {
            name.as_ref()
                .is_none_or(|n| !COMPILER_DECORATORS.contains(&n.as_str()))
        })
        .map(|(_, e)| e)
        .collect()
}

/// Whether an expression of this form can never have a list type: a
/// literal, string, tuple, map, data literal, closure, comparison or
/// logical expression. A member line's right side of such a form is an
/// `invalid-member-line` error (`annot.line.right.not-list`) found from
/// syntax alone; any other form is typed.
#[must_use]
pub fn never_a_list(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::LiteralExpr
            | SyntaxKind::StringExpr
            | SyntaxKind::TupleExpr
            | SyntaxKind::MapExpr
            | SyntaxKind::DataExpr
            | SyntaxKind::ClosureExpr
            | SyntaxKind::ComparisonExpr
            | SyntaxKind::LogicalAndExpr
            | SyntaxKind::LogicalOrExpr
    )
}

/// The narrow resolution read-only tooling asks of a checked module: what
/// one written name binds in the module's scope, which of its declarations
/// are derivation blocks, and the module's own `@derive` implementations.
/// Lowering collects nothing for it; the derivation lints read written
/// names and decorators from syntax and resolve them here.
#[derive(Clone, Copy)]
pub struct DeclView<'v> {
    names: Names<'v>,
    unit: UnitId,
    scope: &'v ModuleScope,
    lookup: &'v Lookup<'v>,
    blocks: &'v [NodeIdx],
}

impl<'v> DeclView<'v> {
    #[must_use]
    #[cfg_attr(feature = "testing", inline(never))]
    pub const fn new(
        names: Names<'v>,
        unit: UnitId,
        scope: &'v ModuleScope,
        lookup: &'v Lookup<'v>,
        blocks: &'v [NodeIdx],
    ) -> Self {
        Self {
            names,
            unit,
            scope,
            lookup,
            blocks,
        }
    }

    /// Whether the declaration at node `n` is a derivation block, as the
    /// module's lowering resolved it (`annot.no-trait.form`). Cost: a scan
    /// of the module's blocks, usually none or a few.
    #[must_use]
    pub fn derivation_block(&self, n: NodeIdx) -> bool {
        self.blocks.contains(&n)
    }

    /// The module's derivation blocks, by their nodes, as its lowering
    /// resolved them (`annot.no-trait.form`).
    #[must_use]
    pub const fn derivation_blocks(&self) -> &'v [NodeIdx] {
        self.blocks
    }

    /// The item a single written name binds in the module's scope, as a
    /// one-segment type name resolves.
    #[must_use]
    pub fn item_named(&self, name: &str) -> Option<(DefId, &'v Item)> {
        let Some(Binding {
            kind: BindingKind::Item,
            value,
        }) = self.scope.lookup(self.names.syms.intern(name))
        else {
            return None;
        };
        let def = DefId::from_raw(value);
        Some((def, self.lookup.item(def)?))
    }

    /// The `@deprecated` mark that `used` names, unless the use is inside
    /// the marked item itself (`cli.lint.deprecated.own`): in its header,
    /// in its body, or in a default or check body the item holds.
    #[must_use]
    pub fn deprecation(&self, used: &WrittenUse) -> Option<&'v Mark> {
        let mark = self.lookup.marks_of(used.def).find(|m| {
            m.kind == MarkKind::Deprecated && m.member.as_slice() == used.member.as_slice()
        })?;
        if used.member.is_empty() {
            let paths = &self.names.paths;
            let mut at = PathId::from_raw(used.owner.raw());
            loop {
                if at.raw() == used.def.raw() {
                    return None;
                }
                if at == PathId::NONE || paths.kind(at) != PathKind::Hidden {
                    break;
                }
                at = paths.parent(at);
            }
        }
        Some(mark)
    }

    /// Whether this name, including an import alias, names the prelude Clone.
    #[must_use]
    pub fn names_clone(&self, name: &str) -> bool {
        self.item_named(name)
            .is_some_and(|(def, _)| def == self.names.known.clone)
    }

    /// The package node declaring `def`.
    #[must_use]
    pub fn package_of(&self, def: DefId) -> PathId {
        self.names.package_node(def)
    }

    /// The text of an interned name.
    #[must_use]
    pub fn text(&self, s: Symbol) -> &str {
        self.names.text(s)
    }

    /// Whether `def` is a module's path, as a module's use names it.
    #[must_use]
    pub fn is_module(&self, def: DefId) -> bool {
        matches!(
            self.names.paths.kind(PathId::from_raw(def.raw())),
            PathKind::Module | PathKind::Package
        )
    }

    /// An item's name as a use writes it: a method's after its type's or
    /// trait's, as `Tool.label`.
    #[must_use]
    pub fn used_name(&self, def: DefId) -> String {
        let name = self.names.display_name(def);
        let Some(Item {
            data: ItemData::Method { owner, .. },
            ..
        }) = self.lookup.item(def)
        else {
            return name.to_owned();
        };
        let owner = match self.lookup.item(*owner).map(|i| &i.data) {
            Some(ItemData::Impl { self_ty, .. }) => match self.names.pool.get(*self_ty) {
                TyData::Adt(AdtId::Declared(target), _) => target,
                _ => return name.to_owned(),
            },
            _ => *owner,
        };
        format!("{}.{name}", self.names.display_name(owner))
    }

    /// An item's declared name, as messages write it.
    #[must_use]
    pub fn display_name(&self, def: DefId) -> &str {
        self.names.display_name(def)
    }

    /// The `@derive` implementations of `targets`, which are in the order
    /// of their numbers, that the module's unit declares, as (target,
    /// trait) pairs: the module's own items, then its unit's interface,
    /// which may repeat them. Cost: one pass over the module's items, one
    /// lookup per target, and one index per unit ([`crate::iface::Items::derived_of`]).
    pub fn derived_of<'t>(
        &self,
        targets: &'t [DefId],
    ) -> impl Iterator<Item = (DefId, DefId)> + use<'_, 'v, 't> {
        let pool = self.names.pool;
        let own = (!targets.is_empty()).then_some(self.lookup.own);
        let own = own.into_iter().flatten().filter_map(move |item| {
            crate::work::derive_work(1);
            derived_target(item, pool).filter(|(target, _)| {
                targets
                    .binary_search_by_key(&target.raw(), |t| t.raw())
                    .is_ok()
            })
        });
        let unit = self.lookup.unit(self.unit);
        let unit = unit.into_iter().flat_map(move |unit| {
            let of = move |&target: &'t DefId| unit.items.derived_of(target, pool);
            targets.iter().flat_map(of)
        });
        own.chain(unit.filter_map(move |item| derived_target(item, pool)))
    }
}
