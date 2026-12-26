//! Which decorators of a function attach a value (annotations, "Function
//! Facts"): every decorator line but the ones the compiler reads itself.

use hd_base::{DefId, NodeIdx, PathId, Span, Symbol, UnitId};
use hd_types::AdtId;

use crate::iface::derived_target;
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
