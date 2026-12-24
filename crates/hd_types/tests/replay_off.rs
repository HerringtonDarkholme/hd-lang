//! The replay hook costs nothing when off ([`hd_types::replay`]): a table
//! that does not record allocates nothing for its calls past their own
//! work. A counting allocator counts a warmed-up round of reads, which
//! allocate nothing themselves; a recording table's same round allocates
//! its events, so the count would see a hook that did work.
#![cfg(feature = "testing")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_types::{InferTable, InternPool, LocalPool, Ty, Types, VarKind, holds};

struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to `System` unchanged; the counter is a
// relaxed atomic add. GlobalAlloc requires an unsafe implementation.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc_zeroed` requires.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `alloc` above with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as `GlobalAlloc::realloc` requires, forwarded.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// A round of the reads a checker makes most that answer from the table
/// and the pool without allocating: `resolve` is left out, as its walk
/// takes a work stack of its own.
fn reads(table: &mut InferTable, pool: Types<'_>, vars: &[Ty]) {
    for &v in vars {
        let _ = table.shallow(pool, v);
        let _ = table.shallow_or_closed(pool, v);
        let _ = table.kind_of(pool, v);
        let _ = table.class_of(pool, v);
        let _ = table.may_hold(pool, v, holds::POISON);
    }
    let s = table.snapshot();
    table.rollback(s);
    let m = table.trial_mark();
    table.rollback_trial(m);
}

fn allocations(table: &mut InferTable) -> usize {
    let global = InternPool::new();
    let local = LocalPool::new();
    let pool = Types::with_local(&global, &local);
    let vars: Vec<Ty> = (0..64)
        .map(|_| table.fresh(pool, VarKind::General))
        .collect();
    for w in vars.windows(2).step_by(2) {
        table.unify(pool, w[0], w[1]).expect("two variables unify");
    }
    table
        .unify(pool, vars[0], Ty::I32)
        .expect("a variable takes i32");
    // Warm the table, then count a second, identical round.
    reads(table, pool, &vars);
    let before = ALLOCS.load(Ordering::Relaxed);
    reads(table, pool, &vars);
    ALLOCS.load(Ordering::Relaxed) - before
}

#[test]
fn a_table_that_does_not_record_allocates_nothing_for_the_hook() {
    assert_eq!(allocations(&mut InferTable::default()), 0);
    // The count sees a hook that works: a recording table's round
    // allocates its events.
    assert!(allocations(&mut InferTable::recording()) > 0);
}
