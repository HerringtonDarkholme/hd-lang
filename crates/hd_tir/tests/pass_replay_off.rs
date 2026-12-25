//! The pass recorder costs nothing when off (`hd_tir::replay`): a pass at
//! a recording site allocates nothing for the hook, and neither does a
//! question it asks. A recording run allocates its recording, so the
//! count would see a hook that did work.
#![cfg(feature = "test-utils")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use hd_base::{DefId, NodeIdx};
use hd_intern::PathTable;
use hd_tir::ir::{Body, BodyKind, TirBuilder};
use hd_tir::replay::{pass, record_passes, take_recorded};
use hd_types::{InternPool, Ty};

struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to `System` unchanged; the counter is a
// relaxed atomic add. GlobalAlloc requires an unsafe implementation.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `alloc` above with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The allocations of one pass that asks a question and changes a type.
fn allocations(pool: &InternPool, paths: &PathTable, body: &mut Body) -> usize {
    let syms = paths.symbols();
    let before = ALLOCS.load(Relaxed);
    let asked = pass(
        || Some((pool, paths, &syms)),
        "probe",
        body,
        |b, rec| {
            rec.given("input", 7u32);
            b.ty[0] = Ty::NEVER;
            rec.ask("counted", Ty::STRING, || true)
        },
    );
    assert!(asked);
    ALLOCS.load(Relaxed) - before
}

#[test]
fn a_pass_that_is_not_recorded_allocates_nothing_for_the_hook() {
    let (pool, paths) = (InternPool::new(), PathTable::new());
    let body = || {
        let mut b = TirBuilder::new(paths.item("app", "main", "f"), BodyKind::Fn);
        let block = b.open_block();
        let root = b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
        b.finish(root, &[]).expect("a body")
    };
    assert_ne!(body().item, DefId::NONE);
    assert_eq!(allocations(&pool, &paths, &mut body()), 0);
    record_passes(Some([1 << 20, 1 << 20]));
    assert!(allocations(&pool, &paths, &mut body()) > 0);
    // The same body again is not recorded twice.
    allocations(&pool, &paths, &mut body());
    let recorded = take_recorded();
    record_passes(None);
    assert_eq!(recorded["probe"].met, [1, 0]);
    assert_eq!(recorded["probe"].changed.len(), 1);
}
