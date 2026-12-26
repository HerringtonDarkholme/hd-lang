#![forbid(unsafe_code)]
//! `hd_iface`: a unit's interface and a module's scope, as hd's resolver
//! (`selfhost/src/resolve`) gives them and the Rust stages read them
//! (`crates/hd_iface/DESIGN.md` §4.9 to §4.13, `docs/compiler/data-structures.md`
//! §3.15): their tables and encodings, impl tables for the solver, the
//! overlap check, and the lookups of a body's names in them.

use hd_base::{DefId, HashMap, Symbol};

pub mod anchor;
pub mod assoc;
pub mod const_eval;
pub mod facts;
pub mod header;
pub mod iface;
pub mod intrinsics;
pub mod known;
pub mod lower;
pub mod module_wire;
pub mod view;
pub mod work;

pub use header::Universe;
pub(crate) use iface::Mark;
pub use iface::{
    AllocKind, CallAttrs, Export, Field, FnAttrs, FnSig, Generic, HeadKind, ImplKind, Item,
    ItemData, Items, Lookup, MarkKind, MustUse, Names, TraitData, TypeAttrs, UnitIface,
    declares_assoc_function, decode_items, decode_lazy, decode_lazy_in, decode_module_uses,
    decode_private_names, encode_items, encode_module_uses, encode_private_names, impl_table,
    item_fingerprint, mentioned_defs, show_ty, show_ty_full, show_ty_within, ty_parts, unit_iface,
};
pub use known::{KnownItems, PRELUDE};
pub use lower::{ModOut, USE_CODES};
pub use view::Src;

/// What a module-level name is bound to (§3.15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BindingKind {
    Item,
    Module,
    Prelude,
    Ambiguous,
    Poison,
}

/// 8 bytes: a kind and a value (a `DefId`, `ModuleId` or candidate range).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Binding {
    pub kind: BindingKind,
    pub value: u32,
}
const _: () = assert!(core::mem::size_of::<Binding>() == 8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Origin {
    Own,
    Use,
    PubUse,
    Prelude,
}

/// A module's frozen scope after `ModulePrep` (§3.15).
#[derive(Clone, Debug, Default)]
pub struct ModuleScope {
    pub name: Vec<Symbol>,
    pub binding: Vec<Binding>,
    pub origin: Vec<Origin>,
    pub index: HashMap<Symbol, u32>,
    /// Module paths that `Module` bindings name, by binding value.
    pub modules: Vec<String>,
}

impl ModuleScope {
    #[must_use]
    pub(crate) fn lookup(&self, name: Symbol) -> Option<Binding> {
        self.index.get(&name).map(|&r| self.binding[r as usize])
    }
}

/// What a name of a module's scope stands for, spelled for readers outside
/// the run's tables (`hd doc` links).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    /// A declared item, by its declaring module and its name.
    Item { module: String, name: String },
    /// A module, by its path.
    Module(String),
}

impl ModuleScope {
    /// The names this scope binds to one item or module, as text. Names
    /// that are ambiguous or poisoned bind nothing readable and are left out.
    #[must_use]
    pub fn named(&self, names: &iface::Names<'_>) -> Vec<(String, Named)> {
        self.name
            .iter()
            .zip(&self.binding)
            .filter_map(|(&n, b)| {
                let target = match b.kind {
                    BindingKind::Item | BindingKind::Prelude => {
                        let d = DefId::from_raw(b.value);
                        Named::Item {
                            module: names.module_of(d),
                            name: names.display_name(d).to_owned(),
                        }
                    }
                    BindingKind::Module => {
                        Named::Module(self.modules.get(b.value as usize)?.clone())
                    }
                    BindingKind::Ambiguous | BindingKind::Poison => return None,
                };
                Some((names.text(n).to_owned(), target))
            })
            .collect()
    }
}
