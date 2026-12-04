//! Opt-in work counters of the layout builder, for generated complexity
//! regressions; off unless a test takes a count on its thread.

use hd_base::work::{count, tally as add};
use std::cell::Cell;

thread_local! {
    static MEMBER_LAYOUTS: Cell<Option<u64>> = const { Cell::new(None) };
    static LAYOUT_LEAVES: Cell<Option<u64>> = const { Cell::new(None) };
    static LAYOUT_PARTS: Cell<Option<u64>> = const { Cell::new(None) };
    static SIMD_INSERTS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the instructions `simd_legalize` adds on this thread.
pub fn count_simd_inserts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&SIMD_INSERTS, run)
}

pub fn simd_inserts(n: usize) {
    add(&SIMD_INSERTS, n);
}

/// Counts the members the layout's struct and tuple member memo lays
/// out, its probes, and the enum variants whose payload types are materialized
/// ([`crate::members`] and [`crate::variants`]), the inline
/// parts the walk for a release's `Drop` calls enters, and the types whose
/// `Drop` question is answered from their parts.
pub fn count_member_layouts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&MEMBER_LAYOUTS, run)
}

pub fn member_layouts(n: usize) {
    add(&MEMBER_LAYOUTS, n);
}

/// Counts the types the layout queries compute from their parts on this
/// thread: one per type a layout walk (`by_parts`) answers,
/// which a cache in place answers once per scope.
pub fn count_layout_parts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LAYOUT_PARTS, run)
}

pub fn layout_parts(n: usize) {
    add(&LAYOUT_PARTS, n);
}

/// Counts scalar leaves physically copied when aggregate layouts are placed.
/// An empty ownership walk should never materialize those layouts.
pub fn count_layout_leaves<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LAYOUT_LEAVES, run)
}

pub fn layout_leaves(n: usize) {
    add(&LAYOUT_LEAVES, n);
}
