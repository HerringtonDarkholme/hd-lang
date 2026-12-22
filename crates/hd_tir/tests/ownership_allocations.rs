//! One test in its own binary, as in `hd_run_wasmtime/precompile_memory`.
//! Count requests inside the passes, excluding construction of the input.
use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{BodyKind, Callee, ReadMode, TirBuilder, local_flags};
use hd_tir::own::{OwnCx, OwnScratch, Pass, run};
use hd_types::Ty;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static REQUESTS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forward each request unchanged to System, incrementing only a
// non-allocating counter. GlobalAlloc requires an unsafe implementation.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        REQUESTS.fetch_add(1, Relaxed);
        // SAFETY: the caller's contract for alloc.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        REQUESTS.fetch_add(1, Relaxed);
        // SAFETY: the caller's contract for alloc_zeroed.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        REQUESTS.fetch_add(1, Relaxed);
        // SAFETY: the caller's contract for realloc.
        unsafe { System.realloc(block, layout, size) }
    }
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract for dealloc.
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

struct Strings;
impl OwnCx for Strings {
    fn temporary_owner_name(&self) -> Symbol {
        Symbol::NONE
    }
    fn counted(&self, ty: Ty) -> bool {
        ty == Ty::STRING
    }
    fn pass(&self, _: &Callee, _: usize, _: usize) -> Pass {
        Pass::Owned
    }
    fn pass_value(&self, _: Ty, _: usize, _: usize) -> Pass {
        Pass::Owned
    }
    fn may_write(&self, _: &Callee) -> bool {
        false
    }
    fn parts(&self, _: Ty, _: Option<u32>, _: &mut Vec<Ty>) -> bool {
        false
    }
    fn received(&self, _: DefId, _: usize, _: usize) -> Pass {
        Pass::Owned
    }
    fn holds_coll(&self, _: Ty) -> bool {
        false
    }
}

#[test]
fn ownership_allocations_per_instruction() -> Result<(), String> {
    let mut scratch = OwnScratch::default();
    for statements in [10, 1000, 10] {
        let at = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        let input = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, at);
        let dest = b.local(Ty::STRING, Symbol::NONE, 0, at);
        for _ in 0..statements {
            let value = b.get(input, ReadMode::Copy, Ty::STRING, at);
            b.set(dest, value, at);
        }
        let root = b.close_block(block, None, Ty::VOID, at);
        let mut body = b
            .finish(root, &[])
            .map_err(|errors| format!("{errors:?}"))?;
        let instructions = body.len();
        let mut warmup = body.clone();
        run(&mut warmup, &Strings, &mut scratch)?;
        let before = REQUESTS.load(Relaxed);
        run(&mut body, &Strings, &mut scratch)?;
        let allocations = REQUESTS.load(Relaxed) - before;
        eprintln!("{instructions} instructions, {allocations} allocation requests");
        // Allow fixed pass setup plus 0.6 requests per instruction.
        // Rebuilding the graphs used 424 and 9473 requests here.
        assert!(
            allocations <= 300 + 3 * instructions / 5,
            "{allocations} for {instructions} instructions"
        );
    }
    Ok(())
}
