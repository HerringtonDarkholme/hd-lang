#![forbid(unsafe_code)]
//! `hd_types`: the numbers of a run's types (`InternPool`) and paths, and the
//! entry-local tables that carry both to a stage and into cache entries (`docs/compiler/design-overview.md` §2.1,
//! `docs/compiler/data-structures.md` §3.4, §3.6, §3.9.2, §3.20.2; `docs/compiler/type-checking.md` (type checking) §3;
//! `docs/compiler/type-checking.md` (trait solver)).

pub mod content;
pub mod impl_wire;
pub mod impls;
pub mod intern;
pub mod part_sets;
pub mod pool;
pub mod wire;

/// `n`, an index into or the length of one of this crate's tables (the
/// pool's rows, the wire tables), as the `u32` word that indexes them.
pub(crate) fn word(n: usize) -> u32 {
    // Every such table is indexed by `u32` ids (`Ty`, `TyList` and wire
    // rows), as rustc's `newtype_index!` ids
    // are, whose `Idx::new` asserts the same bound.
    // ruled out: no table is built past `u32::MAX` entries, since its ids
    // could not name the entries beyond.
    u32::try_from(n).expect("a type table indexed past u32::MAX")
}

pub use pool::{InternPool, Ty, TyList};
