//! End-to-end execution tests for QBE / `hd_engine` codegen optimizations:
//! - Same-block local CSE after GCM (`localcse`)
//! - ARM64 `bic` (`~a & b` and shifted `bic`), shifted-ALU ops (`Oaadd..Oabic`)
//!   across EBBs, power-of-2 multiply lowering, `and + shr` -> `ubfx`,
//!   `0 - x` -> `neg`, `csel` with zero, duplicate compare elimination, and
//!   nested-loop branch orientation.

use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction as I,
    MemArg, MemorySection, MemoryType, Module, TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn build_test_module() -> Vec<u8> {
    let mut types = TypeSection::new();
    // 0: (i32, i32) -> i32
    types
        .ty()
        .function([ValType::I32, ValType::I32], [ValType::I32]);
    // 1: (i32, i32, i32, i32) -> i32
    types.ty().function(
        [ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        [ValType::I32],
    );
    // 2: (i32) -> i32
    types.ty().function([ValType::I32], [ValType::I32]);
    // 3: duplicate of type 0 to exercise Meta::canonical deduplication
    types
        .ty()
        .function([ValType::I32, ValType::I32], [ValType::I32]);

    let mut funcs = FunctionSection::new();
    funcs.function(0); // 0: bic_and_shifts
    funcs.function(1); // 1: paired_select_and_zero
    funcs.function(2); // 2: ubfx_and_neg
    funcs.function(3); // 3: ebb_mul_shift_mem
    funcs.function(0); // 4: licm_atomic_loop

    let mut mems = MemorySection::new();
    mems.memory(MemoryType {
        minimum: 1,
        maximum: Some(1),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });

    let mut exports = ExportSection::new();
    exports.export("bic_and_shifts", ExportKind::Func, 0);
    exports.export("paired_select_and_zero", ExportKind::Func, 1);
    exports.export("ubfx_and_neg", ExportKind::Func, 2);
    exports.export("ebb_mul_shift_mem", ExportKind::Func, 3);
    exports.export("licm_atomic_loop", ExportKind::Func, 4);

    let mut code = CodeSection::new();

    // fn 0: bic_and_shifts(a, b) = (b & ~(a << 3)) + (a + (b << 2)) - (a ^ (b >> 1))
    {
        let mut f = Function::new([]);
        // b & ~(a << 3)
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32Const(3));
        f.instruction(&I::I32Shl);
        f.instruction(&I::I32Const(-1));
        f.instruction(&I::I32Xor);
        f.instruction(&I::I32And);
        // + (a + (b << 2))
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32Const(2));
        f.instruction(&I::I32Shl);
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Add);
        // - (a ^ (b >>u 1))
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32ShrU);
        f.instruction(&I::I32Xor);
        f.instruction(&I::I32Sub);
        f.instruction(&I::End);
        code.function(&f);
    }

    // fn 1: paired_select_and_zero(a, b, x, y) = select(x, 0, a < b) + select(0, y, a < b)
    {
        let mut f = Function::new([]);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32LtS);
        f.instruction(&I::Select);

        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32LtS);
        f.instruction(&I::Select);

        f.instruction(&I::I32Add);
        f.instruction(&I::End);
        code.function(&f);
    }

    // fn 2: ubfx_and_neg(x) = (0 - ((x & 0xff0) >>u 4))
    {
        let mut f = Function::new([]);
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32Const(0xff0));
        f.instruction(&I::I32And);
        f.instruction(&I::I32Const(4));
        f.instruction(&I::I32ShrU);
        f.instruction(&I::I32Sub);
        f.instruction(&I::End);
        code.function(&f);
    }

    // fn 3: ebb_mul_shift_mem(n, seed)
    // Writes two arrays at 0..n*4 and 1024..1024+n*4 using `i * 4` shared across
    // a bounds check (EBB), then sums them in a nested loop.
    {
        let mut f = Function::new([(3, ValType::I32)]); // locals: 2=i, 3=off, 4=sum
        // init loop
        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32GeU);
        f.instruction(&I::BrIf(1));

        // off = i * 4
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(4));
        f.instruction(&I::I32Mul);
        f.instruction(&I::LocalTee(3));
        // mem[0 + off] = i + seed
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Store(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }));

        // EBB split via non-taken bounds check: if i >= 256 trap
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(256));
        f.instruction(&I::I32GeU);
        f.instruction(&I::If(BlockType::Empty));
        f.instruction(&I::Unreachable);
        f.instruction(&I::End);

        // mem[1024 + off] = (i * 2) ^ seed
        f.instruction(&I::I32Const(1024));
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Shl);
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32Xor);
        f.instruction(&I::I32Store(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }));

        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Br(0));
        f.instruction(&I::End);
        f.instruction(&I::End);

        // sum loop
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32GeU);
        f.instruction(&I::BrIf(1));

        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(4));
        f.instruction(&I::I32Mul);
        f.instruction(&I::LocalSet(3));

        f.instruction(&I::LocalGet(4));
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::I32Load(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }));
        f.instruction(&I::I32Const(1024));
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Load(MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(4));

        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Br(0));
        f.instruction(&I::End);
        f.instruction(&I::End);

        f.instruction(&I::LocalGet(4));
        f.instruction(&I::End);
        code.function(&f);
    }

    // fn 4: licm_atomic_loop(n, init) -> sum of plain i32.load values across
    //       i32.atomic.rmw.add + i32.atomic.store + i32.atomic.rmw.cmpxchg.
    //       Verifies LICM never hoists plain loads across atomics in a loop.
    {
        let mut f = Function::new([(2, ValType::I32)]); // local 2 = i, local 3 = sum
        let mem = MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        };
        // mem[2048] = init (via atomic store so there is no plain store in the loop)
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32AtomicStore(mem));
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalSet(3));

        // Loop 1: plain load + atomic.rmw.add (+1)
        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32GeS);
        f.instruction(&I::BrIf(1));
        // sum += mem[2048]
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::I32Load(mem));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(3));
        // atomic add 1 to mem[2048]
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32AtomicRmwAdd(mem));
        f.instruction(&I::Drop);
        // i += 1
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Br(0));
        f.instruction(&I::End);
        f.instruction(&I::End);

        // Loop 2: plain load + atomic.rmw.cmpxchg (+2)
        f.instruction(&I::I32Const(0));
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32GeS);
        f.instruction(&I::BrIf(1));
        // v = mem[2048]; sum += v; cmpxchg(2048, v, v + 2)
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::I32Load(mem));
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(3));
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::I32Load(mem));
        f.instruction(&I::I32Const(2048));
        f.instruction(&I::I32Load(mem));
        f.instruction(&I::I32Const(2));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32AtomicRmwCmpxchg(mem));
        f.instruction(&I::Drop);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(1));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::Br(0));
        f.instruction(&I::End);
        f.instruction(&I::End);

        f.instruction(&I::LocalGet(3));
        f.instruction(&I::End);
        code.function(&f);
    }

    let mut module = Module::new();
    module
        .section(&types)
        .section(&funcs)
        .section(&mems)
        .section(&exports)
        .section(&code);
    module.finish()
}

#[test]
fn codegen_patterns_match_reference() -> Result<()> {
    let wasm = build_test_module();
    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;

    let bic = instance.get_typed_func::<(i32, i32), i32>(&mut store, "bic_and_shifts")?;
    for &(a, b) in &[(0u32, 0u32), (0x11, 0xffff), (0x1234_5678, 0x9abc_def0)] {
        let expected = (b & !(a << 3))
            .wrapping_add(a.wrapping_add(b << 2))
            .wrapping_sub(a ^ (b >> 1));
        assert_eq!(
            bic.call(&mut store, (a.cast_signed(), b.cast_signed()))?
                .cast_unsigned(),
            expected
        );
    }

    let psel = instance
        .get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "paired_select_and_zero")?;
    assert_eq!(psel.call(&mut store, (1, 5, 17, 29))?, 17);
    assert_eq!(psel.call(&mut store, (5, 1, 17, 29))?, 29);
    assert_eq!(psel.call(&mut store, (5, 5, 17, 29))?, 29);

    let ubfx = instance.get_typed_func::<i32, i32>(&mut store, "ubfx_and_neg")?;
    for &x in &[0u32, 0x1234_5678, 0xffff_ffff, 0x0000_0ab0] {
        let expected = 0u32.wrapping_sub((x & 0xff0) >> 4);
        assert_eq!(
            ubfx.call(&mut store, x.cast_signed())?.cast_unsigned(),
            expected
        );
    }

    let ebb = instance.get_typed_func::<(i32, i32), i32>(&mut store, "ebb_mul_shift_mem")?;
    let n = 32u32;
    let seed = 0x5a5au32;
    let expected: u32 = (0..n)
        .map(|i| i.wrapping_add(seed).wrapping_add((i << 1) ^ seed))
        .fold(0u32, u32::wrapping_add);
    assert_eq!(
        ebb.call(&mut store, (n.cast_signed(), seed.cast_signed()))?
            .cast_unsigned(),
        expected
    );

    let licm_at = instance.get_typed_func::<(i32, i32), i32>(&mut store, "licm_atomic_loop")?;
    // Loop 1: 1 + 2 + 3 + 4 = 10 (mem becomes 5).
    // Loop 2: 5 + 7 + 9 + 11 = 32 (mem becomes 13). Total = 42.
    assert_eq!(licm_at.call(&mut store, (4, 1))?, 42);
    Ok(())
}
