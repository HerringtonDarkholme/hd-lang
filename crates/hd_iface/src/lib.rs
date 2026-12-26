#![forbid(unsafe_code)]
//! `hd_iface`: a unit's interface, as hd's resolver
//! (`selfhost/src/resolve`) gives it and the Rust stages read it
//! (`crates/hd_iface/DESIGN.md` §4.9 to §4.13, `docs/compiler/data-structures.md`
//! §3.15): its tables and encodings, and impl tables for the solver.

pub mod anchor;
pub mod iface;
pub mod known;
pub mod view;

pub use iface::{
    AllocKind, CallAttrs, Export, Field, FnAttrs, FnSig, Generic, HeadKind, ImplKind, Item,
    ItemData, Items, MarkKind, MustUse, Names, TraitData, TypeAttrs, UnitIface, decode_items,
    decode_lazy, decode_lazy_in, decode_module_uses, decode_private_names, encode_items,
    impl_table, put_item, show_ty, show_ty_full, ty_parts, unit_iface,
};
pub use known::{KnownItems, PRELUDE};
pub use view::Src;
