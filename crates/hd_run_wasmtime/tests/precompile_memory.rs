//! The memory of a release precompile, and of a compile with the function
//! cache on (`hd run`, `hd test`), follows the code it compiles, not the
//! number of functions that code is split into (#2839). Its own test
//! binary: the counting allocator sees every allocation of the process,
//! and one test means nothing else allocates while it measures.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction,
    MemArg, MemorySection, MemoryType, Module, TypeSection, ValType,
};

/// The system allocator, counting the bytes live and their peak.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(live, Relaxed);
}

// SAFETY: every method forwards to `System` with the caller's arguments
// and only counts sizes on the side. A global allocator is unsafe to
// implement, and counting the heap needs one.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc`.
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            grew(layout.size());
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc_zeroed`.
        let block = unsafe { System.alloc_zeroed(layout) };
        if !block.is_null() {
            grew(layout.size());
        }
        block
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract for `dealloc`.
        unsafe { System.dealloc(block, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's contract for `realloc`.
        let moved = unsafe { System.realloc(block, layout, size) };
        if !moved.is_null() {
            if size >= layout.size() {
                grew(size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        moved
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The code every module holds, in units of one load, two arithmetic
/// operations and a store to a local, with a branch every eighth unit.
const UNITS: u32 = 24_576;

/// A module of `functions` functions, the first exported, that share
/// [`UNITS`] between them. Each is a counted loop over its share of the
/// units, with no calls.
fn module(functions: u32) -> Vec<u8> {
    let units = UNITS / functions;
    let mut types = TypeSection::new();
    types
        .ty()
        .function([ValType::I32, ValType::I32], [ValType::I32]);
    let mut declared = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut code = CodeSection::new();
    for index in 0..functions {
        declared.function(0);
        let mut body = Function::new([]);
        body.instruction(&Instruction::Block(BlockType::Empty));
        body.instruction(&Instruction::Loop(BlockType::Empty));
        for unit in 0..units {
            body.instruction(&Instruction::LocalGet(0));
            body.instruction(&Instruction::I32Load(MemArg {
                offset: u64::from(unit % 1024) * 4,
                align: 2,
                memory_index: 0,
            }));
            body.instruction(&Instruction::LocalGet(1));
            body.instruction(&Instruction::I32Add);
            body.instruction(&Instruction::I32Const((unit ^ index).cast_signed()));
            body.instruction(&Instruction::I32Xor);
            body.instruction(&Instruction::LocalSet(1));
            if unit % 8 == 7 {
                body.instruction(&Instruction::LocalGet(1));
                body.instruction(&Instruction::I32Const(1));
                body.instruction(&Instruction::I32And);
                body.instruction(&Instruction::If(BlockType::Empty));
                body.instruction(&Instruction::LocalGet(1));
                body.instruction(&Instruction::I32Const(3));
                body.instruction(&Instruction::I32Mul);
                body.instruction(&Instruction::LocalSet(1));
                body.instruction(&Instruction::End);
            }
        }
        body.instruction(&Instruction::LocalGet(0));
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::I32Sub);
        body.instruction(&Instruction::LocalTee(0));
        body.instruction(&Instruction::BrIf(0));
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::LocalGet(1));
        body.instruction(&Instruction::End);
        code.function(&body);
    }
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    exports.export("f0", ExportKind::Func, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&declared)
        .section(&memories)
        .section(&exports)
        .section(&code);
    module.finish()
}

/// The most bytes live at once while the release engine precompiles
/// `wasm` on one thread, over what was live before, and the image's size.
fn precompile_peak(wasm: &[u8]) -> (usize, usize) {
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let image = hd_run_wasmtime::precompile(wasm, 1, false).expect("precompiles");
    (PEAK.load(Relaxed) - before, image.len())
}

/// The most bytes live at once while a dev engine compiles `wasm` on one
/// thread with Cranelift's function cache on and no pack to read, over what
/// was live before.
fn cached_compile_peak(wasm: &[u8]) -> usize {
    use hd_run_wasmtime::internals::code_cache::{compile_with_jobs, configure_with, salt};
    let mut config =
        hd_run_wasmtime::internals::wasmtime_config(hd_run_wasmtime::EngineConfig::default());
    configure_with(&mut config).expect("incremental cache");
    let engine = wasmtime::Engine::new(&config).expect("engine");
    let salt = salt(&engine);
    let packs = hd_cache::MemoryStore::default();
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let (module, _) = compile_with_jobs(&packs, &engine, salt, wasm, 1);
    module.expect("compiles");
    PEAK.load(Relaxed) - before
}

/// The same code in 48 functions and in 3,072: the peak stays a small
/// multiple of the image whatever the split. Wasmtime's inlining pipeline
/// kept every finished function's compiler context, its CLIF and compile
/// scratch, until linking: 180 to 200 times the image (#2839). A cached
/// compile holds the pack's functions and its encoding besides.
#[test]
fn a_compile_peak_follows_the_code_not_the_function_count() {
    for functions in [48, 384, 3_072] {
        let wasm = module(functions);
        let (peak, image) = precompile_peak(&wasm);
        let cached = cached_compile_peak(&wasm);
        for (what, peak) in [("precompile", peak), ("cached compile", cached)] {
            assert!(
                peak <= image * 24,
                "a {what} of {functions} functions peaked at {} KB, over 24 times the {} KB image",
                peak / 1024,
                image / 1024,
            );
        }
    }
}
