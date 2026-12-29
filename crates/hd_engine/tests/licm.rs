//! Soundness and optimization tests for QBE loop-invariant load hoisting
//! (`hoistloads`), disjoint linear-memory/VMctx alias regions, volatile epoch
//! loads, and large-CFG iterative compilation.

use std::sync::Arc;
use std::time::Duration;

use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, ExportKind, ExportSection, Function, FunctionSection,
    GlobalSection, GlobalType, Instruction as I, MemArg, MemorySection, MemoryType, Module,
    TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A pure loop that stores to linear memory on every iteration while reading
/// `memory.size`, a second memory's base (`memory 1`), and an unmodified
/// mutable global. Disjoint alias regions (`MemHeap` vs `MemMeta`) plus
/// `LoadNoTrap`/`LoadInvar` allow hoisting all three out of the loop.
#[test]
fn pure_loop_hoists_vmctx_loads_past_linear_stores() -> Result<()> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 2,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    memories.memory(MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(7),
    );
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);

    let mut code = CodeSection::new();
    // locals: param 0 = n, local 1 = i, local 2 = acc
    let mut f = Function::new([(2, ValType::I32)]);
    let body = [
        I::Block(BlockType::Empty),
        I::Loop(BlockType::Empty),
        I::LocalGet(1),
        I::LocalGet(0),
        I::I32GeU,
        I::BrIf(1),
        // Write to linear memory 0 (MemHeap) — must not clobber MemMeta loads.
        I::LocalGet(1),
        I::I32Const(2),
        I::I32Shl,
        I::LocalGet(1),
        I::I32Store(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }),
        // Read memory 0 size, memory 1 size, and mutable global 0.
        I::LocalGet(2),
        I::MemorySize(0),
        I::I32Add,
        I::MemorySize(1),
        I::I32Add,
        I::GlobalGet(0),
        I::I32Add,
        // Also read from memory 1 (uses LoadInvar memory[1].base_ptr).
        I::LocalGet(1),
        I::I32Const(2),
        I::I32Shl,
        I::I32Load(MemArg {
            offset: 0,
            align: 2,
            memory_index: 1,
        }),
        I::I32Add,
        I::LocalSet(2),
        I::LocalGet(1),
        I::I32Const(1),
        I::I32Add,
        I::LocalSet(1),
        I::Br(0),
        I::End,
        I::End,
        I::LocalGet(2),
        I::End,
    ];
    for ins in &body {
        f.instruction(ins);
    }
    code.function(&f);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&memories)
        .section(&globals)
        .section(&exports)
        .section(&code);
    let wasm = module.finish();

    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let bytes = compiled.serialize()?;

    // On AArch64, verify the innermost loop body contains no negative-offset
    // LDUR loads from the heap/VMctx base register x28 (all memory.size,
    // memory[1].base_ptr, and global 0 loads were hoisted to the preheader).
    #[cfg(target_arch = "aarch64")]
    {
        let words: Vec<u64> = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .take(13)
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        let u = |k: usize| usize::try_from(words[k]).expect("fits usize");
        let (rest, places, nfuncs, nentries, ncolds, nlocs, nsites, text_len, nframes) =
            (u(3), u(4), u(5), u(6), u(7), u(8), u(9), u(11), u(12));
        let header = 13 * 8;
        let funcs_off = header + places * 4;
        let fn0_start =
            u32::from_le_bytes(bytes[funcs_off..funcs_off + 4].try_into().expect("u32")) as usize;
        let fn0_end = if nfuncs > 1 {
            u32::from_le_bytes(bytes[funcs_off + 4..funcs_off + 8].try_into().expect("u32"))
                as usize
        } else {
            text_len
        };
        let numbers =
            places + nfuncs + nentries + ncolds * 2 + nlocs * 2 + nsites * 4 + nframes * 2;
        let page = 16384usize;
        let img_off = (header + numbers * 4 + rest).next_multiple_of(page);
        let fn_bytes = &bytes[img_off + fn0_start..img_off + fn0_end];
        let insns: Vec<u32> = fn_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect();
        // Find the loop's unconditional backward branch (`B #imm26`, top 6 bits 0b00_0101,
        // sign bit 25 set) or conditional backward branch (`B.cond`, top 8 bits 0x54, sign bit 23 set).
        let mut loop_range = None;
        for (idx, &w) in insns.iter().enumerate() {
            if (w >> 26) == 0b00_0101 && (w & (1 << 25)) != 0 {
                let off = ((w & 0x03ff_ffff).cast_signed() << 6) >> 6;
                if let Some(target) = idx.checked_add_signed(off as isize)
                    && target < idx
                {
                    loop_range = Some(target..=idx);
                    break;
                }
            }
            if (w >> 24) == 0x54 && (w & (1 << 23)) != 0 {
                let off = (((w >> 5) & 0x7_ffff).cast_signed() << 13) >> 13;
                if let Some(target) = idx.checked_add_signed(off as isize)
                    && target < idx
                {
                    loop_range = Some(target..=idx);
                    break;
                }
            }
        }
        let range = loop_range.expect("expected a compiled loop backward branch");
        // Count LDUR (32-bit: 0xB8400000, 64-bit: 0xF8400000) with Rn == x28 (28)
        // and negative imm9 (bit 20 set) inside the loop body.
        let mut neg_vmctx_loads = 0usize;
        for idx in range {
            let w = insns[idx];
            let is_ldur = (w & 0xBFE0_0C00) == 0xB840_0000;
            let rn = (w >> 5) & 31;
            let neg = (w & (1 << 20)) != 0;
            if is_ldur && rn == 28 && neg {
                neg_vmctx_loads += 1;
            }
        }
        assert_eq!(
            neg_vmctx_loads, 0,
            "expected VMctx loads to be hoisted out of pure loop, found {neg_vmctx_loads}"
        );
    }

    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let run = instance.get_typed_func::<i32, i32>(&mut store, "run")?;
    // Each iteration adds memory0.size (2) + memory1.size (1) + global0 (7) + mem1[i] (0) = 10.
    assert_eq!(run.call(&mut store, 100)?, 1000);
    Ok(())
}

/// Soundness: a loop containing `memory.grow` directly, OR calling a helper
/// function that executes `memory.grow`, MUST reload `memory.size` on every
/// iteration and observe the grown page count.
#[test]
fn loop_with_memory_grow_reloads_memory_size() -> Result<()> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]); // 0: run(n) -> sum
    types.ty().function([], [ValType::I32]); // 1: grow_helper() -> old_pages

    let mut funcs = FunctionSection::new();
    funcs.function(0); // 0: direct_grow
    funcs.function(0); // 1: call_grow
    funcs.function(1); // 2: grow_helper (made large enough not to inline)

    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum: Some(64),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });

    let mut exports = ExportSection::new();
    exports.export("direct_grow", ExportKind::Func, 0);
    exports.export("call_grow", ExportKind::Func, 1);

    let mut code = CodeSection::new();
    // func 0: direct memory.grow inside loop
    {
        let mut f = Function::new([(2, ValType::I32)]);
        for ins in [
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(1),
            I::LocalGet(0),
            I::I32GeU,
            I::BrIf(1),
            // acc += memory.size (before grow)
            I::LocalGet(2),
            I::MemorySize(0),
            I::I32Add,
            // grow by 1 page
            I::I32Const(1),
            I::MemoryGrow(0),
            I::Drop,
            // acc += memory.size (after grow)
            I::MemorySize(0),
            I::I32Add,
            I::LocalSet(2),
            I::LocalGet(1),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(1),
            I::Br(0),
            I::End,
            I::End,
            I::LocalGet(2),
            I::End,
        ] {
            f.instruction(&ins);
        }
        code.function(&f);
    }
    // func 1: calls grow_helper inside loop
    {
        let mut f = Function::new([(2, ValType::I32)]);
        for ins in [
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(1),
            I::LocalGet(0),
            I::I32GeU,
            I::BrIf(1),
            I::LocalGet(2),
            I::MemorySize(0),
            I::I32Add,
            I::Call(2),
            I::Drop,
            I::MemorySize(0),
            I::I32Add,
            I::LocalSet(2),
            I::LocalGet(1),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(1),
            I::Br(0),
            I::End,
            I::End,
            I::LocalGet(2),
            I::End,
        ] {
            f.instruction(&ins);
        }
        code.function(&f);
    }
    // func 2: grow_helper (padded so it is not inlined)
    {
        let mut f = Function::new([(1, ValType::I32)]);
        for _ in 0..30 {
            f.instruction(&I::LocalGet(0));
            f.instruction(&I::I32Const(1));
            f.instruction(&I::I32Add);
            f.instruction(&I::LocalSet(0));
        }
        f.instruction(&I::I32Const(1));
        f.instruction(&I::MemoryGrow(0));
        f.instruction(&I::End);
        code.function(&f);
    }

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&memories)
        .section(&exports)
        .section(&code);
    let wasm = module.finish();

    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;

    // Test direct_grow: starts at 1 page; iter 0 adds 1+2=3, iter 1 adds 2+3=5,
    // iter 2 adds 3+4=7, iter 3 adds 4+5=9 -> total 24.
    {
        let mut store = hd_engine::Store::new(&engine, ());
        let inst = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
        let f = inst.get_typed_func::<i32, i32>(&mut store, "direct_grow")?;
        assert_eq!(f.call(&mut store, 4)?, 24);
    }
    // Test call_grow on a fresh instance: same expected sum 24.
    {
        let mut store = hd_engine::Store::new(&engine, ());
        let inst = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
        let f = inst.get_typed_func::<i32, i32>(&mut store, "call_grow")?;
        assert_eq!(f.call(&mut store, 4)?, 24);
    }
    Ok(())
}

/// Soundness: a loop that executes 0 times MUST NOT fault even if its body
/// contains a loop-invariant load from an out-of-bounds linear memory address.
#[test]
fn zero_trip_loop_does_not_fault_on_trapping_load() -> Result<()> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum: Some(1),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);

    let mut code = CodeSection::new();
    let mut f = Function::new([(2, ValType::I32)]);
    for ins in [
        I::Block(BlockType::Empty),
        I::Loop(BlockType::Empty),
        // Exit immediately when n == 0 (0-trip loop).
        I::LocalGet(1),
        I::LocalGet(0),
        I::I32GeU,
        I::BrIf(1),
        // Loop-invariant out-of-bounds load (64 MiB past 64 KiB memory).
        I::LocalGet(2),
        I::I32Const(0x0400_0000),
        I::I32Load(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }),
        I::I32Add,
        I::LocalSet(2),
        I::LocalGet(1),
        I::I32Const(1),
        I::I32Add,
        I::LocalSet(1),
        I::Br(0),
        I::End,
        I::End,
        I::LocalGet(2),
        I::End,
    ] {
        f.instruction(&ins);
    }
    code.function(&f);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&memories)
        .section(&exports)
        .section(&code);
    let wasm = module.finish();

    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let inst = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let run = inst.get_typed_func::<i32, i32>(&mut store, "run")?;

    // 0 iterations: must return 0 cleanly without faulting.
    assert_eq!(run.call(&mut store, 0)?, 0);
    // 1 iteration: must trap on out-of-bounds load.
    assert!(run.call(&mut store, 1).is_err());
    Ok(())
}

/// Soundness: epoch counter load (`LoadVolatile`) MUST NOT be hoisted out of
/// an infinite loop; incrementing the engine epoch from another thread must
/// still interrupt the loop.
#[test]
fn epoch_interruption_is_not_hoisted_out_of_loop() -> Result<()> {
    let mut types = TypeSection::new();
    types.ty().function([], []);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut exports = ExportSection::new();
    exports.export("spin", ExportKind::Func, 0);
    let mut code = CodeSection::new();
    let mut f = Function::new([]);
    for ins in [I::Loop(BlockType::Empty), I::Br(0), I::End, I::End] {
        f.instruction(&ins);
    }
    code.function(&f);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&exports)
        .section(&code);
    let wasm = module.finish();

    let mut config = hd_engine::Config::new();
    config.epoch_interruption(true);
    let engine = Arc::new(hd_engine::Engine::new(&config)?);
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    store.set_epoch_deadline(1);
    let inst = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let spin = inst.get_typed_func::<(), ()>(&mut store, "spin")?;

    let kicker = Arc::clone(&engine);
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        kicker.increment_epoch();
    });
    let err = spin.call(&mut store, ()).err();
    handle.join().expect("kicker thread");
    assert!(err.is_some(), "infinite loop must trap on epoch increment");
    Ok(())
}

/// End-to-end execution check for the ~15k-block `deep_cfg` sibling-loops shape:
/// 2,000 sequential sibling loops in one function, each with an if/else entry
/// requiring preheader insertion and a hoistable `memory.size` + `global.get`
/// load beside a linear-memory store.
#[test]
fn fifteen_thousand_block_sibling_loops_compile_and_run() -> Result<()> {
    const N_LOOPS: u32 = 2_000;
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 2,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(3),
    );
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);

    let mut code = CodeSection::new();
    let mut f = Function::new([(2, ValType::I32)]);
    for k in 0..N_LOOPS {
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32Const(0));
        f.instruction(&I::I32GtS);
        f.instruction(&I::If(BlockType::Empty));
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalSet(1));
        f.instruction(&I::Else);
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalSet(1));
        f.instruction(&I::End);

        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32GeS);
        f.instruction(&I::BrIf(1));
        f.instruction(&I::I32Const(((k % 256) * 4).cast_signed()));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32Store(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::MemorySize(0));
        f.instruction(&I::I32Add);
        f.instruction(&I::GlobalGet(0));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(1));
        f.instruction(&I::Br(0));
        f.instruction(&I::End);
        f.instruction(&I::End);
    }
    f.instruction(&I::LocalGet(2));
    f.instruction(&I::End);
    code.function(&f);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&memories)
        .section(&globals)
        .section(&exports)
        .section(&code);
    let wasm = module.finish();

    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let inst = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let run = inst.get_typed_func::<i32, i32>(&mut store, "run")?;
    // Each of 2,000 loops runs 3 times adding memory.size (2) + global (3) = 5.
    assert_eq!(run.call(&mut store, 3)?, N_LOOPS.cast_signed() * 3 * 5);
    assert_eq!(run.call(&mut store, 0)?, 0);
    Ok(())
}

/// End-to-end execution check for a deep dominator chain (1,000 sequential `if`
/// blocks) followed by a loop containing 1,000 distinct large 64-bit constants.
#[test]
fn deep_nest_large_constants_compile_and_run() -> Result<()> {
    const DEPTH: u32 = 1_000;
    let mut types = TypeSection::new();
    types
        .ty()
        .function([ValType::I32, ValType::I64], [ValType::I64]);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);

    let mut code = CodeSection::new();
    let mut f = Function::new([(1, ValType::I32)]);
    for k in 0..DEPTH {
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32Const((k & 7).cast_signed()));
        f.instruction(&I::I32GeS);
        f.instruction(&I::If(BlockType::Empty));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64Const(1));
        f.instruction(&I::I64Add);
        f.instruction(&I::LocalSet(1));
        f.instruction(&I::End);
    }
    f.instruction(&I::Block(BlockType::Empty));
    f.instruction(&I::Loop(BlockType::Empty));
    f.instruction(&I::LocalGet(2));
    f.instruction(&I::LocalGet(0));
    f.instruction(&I::I32GeS);
    f.instruction(&I::BrIf(1));
    let mut xor_all = 0u64;
    for k in 0..DEPTH {
        let big = 0x1234_5678_9abc_def0_u64
            .wrapping_add(u64::from(k).wrapping_mul(0x0001_0001_0001_0003));
        xor_all ^= big;
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64Const(big.cast_signed()));
        f.instruction(&I::I64Xor);
        f.instruction(&I::LocalSet(1));
    }
    f.instruction(&I::LocalGet(2));
    f.instruction(&I::I32Const(1));
    f.instruction(&I::I32Add);
    f.instruction(&I::LocalSet(2));
    f.instruction(&I::Br(0));
    f.instruction(&I::End);
    f.instruction(&I::End);
    f.instruction(&I::LocalGet(1));
    f.instruction(&I::End);
    code.function(&f);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&exports)
        .section(&code);
    let wasm = module.finish();

    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let inst = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let run = inst.get_typed_func::<(i32, i64), i64>(&mut store, "run")?;
    // For n = 7: every `k & 7 <= 7` adds 1 (total +1000), and odd iteration count 7 xors `xor_all` once.
    let expected = (42i64 + i64::from(DEPTH)) ^ xor_all.cast_signed();
    assert_eq!(run.call(&mut store, (7, 42))?, expected);
    Ok(())
}
