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
    // 4: (i64, i32) -> i64
    types
        .ty()
        .function([ValType::I64, ValType::I32], [ValType::I64]);

    let mut funcs = FunctionSection::new();
    funcs.function(0); // 0: bic_and_shifts
    funcs.function(1); // 1: paired_select_and_zero
    funcs.function(2); // 2: ubfx_and_neg
    funcs.function(3); // 3: ebb_mul_shift_mem
    funcs.function(4); // 4: extreg_add_sub
    funcs.function(0); // 5: byte_rmw_and_pair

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
    exports.export("extreg_add_sub", ExportKind::Func, 4);
    exports.export("byte_rmw_and_pair", ExportKind::Func, 5);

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

    // fn 4: extreg_add_sub(base: i64, idx: i32) -> i64
    // Exercises ARM64 extended-register ADD/SUB (uxtw/sxtw with shifts 0..4).
    {
        let mut f = Function::new([(1, ValType::I64)]);
        // acc = base + (u64(idx) << 0)
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64ExtendI32U);
        f.instruction(&I::I64Add);
        // + (i64(idx) << 2)
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64ExtendI32S);
        f.instruction(&I::I64Const(2));
        f.instruction(&I::I64Shl);
        f.instruction(&I::I64Add);
        // - (u64(idx) << 3)
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64ExtendI32U);
        f.instruction(&I::I64Const(3));
        f.instruction(&I::I64Shl);
        f.instruction(&I::I64Sub);
        // - (i64(idx) << 4)
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64ExtendI32S);
        f.instruction(&I::I64Const(4));
        f.instruction(&I::I64Shl);
        f.instruction(&I::I64Sub);
        // + i64(idx)
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I64ExtendI32S);
        f.instruction(&I::I64Add);
        // + u64(wrap(base)) to exercise unclean Oextuw from wrap
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::I32WrapI64);
        f.instruction(&I::I64ExtendI32U);
        f.instruction(&I::I64Add);
        f.instruction(&I::LocalSet(2));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::End);
        code.function(&f);
    }

    // fn 5: byte_rmw_and_pair(base, n) -> i32
    // Exercises multi-use same-block unshifted `[x28, xOff]` byte RMW (`ldrb`+`strb`)
    // alongside adjacent 32-bit struct-field pair loads/stores (`ldp`/`stp`).
    {
        let mut f = Function::new([(2, ValType::I32)]); // 2=i, 3=sum
        f.instruction(&I::Block(BlockType::Empty));
        f.instruction(&I::Loop(BlockType::Empty));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::LocalGet(1));
        f.instruction(&I::I32GeU);
        f.instruction(&I::BrIf(1));

        // byte RMW: mem[base + i] = (mem[base + i] + i) ^ 0x5a
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Load8U(MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        }));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Const(0x5a));
        f.instruction(&I::I32Xor);
        f.instruction(&I::I32Store8(MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        }));

        // paired struct store & load at 2048 + i*8 (+0 and +4)
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(3));
        f.instruction(&I::I32Shl);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(10));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Store(MemArg {
            offset: 2048,
            align: 2,
            memory_index: 0,
        }));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(3));
        f.instruction(&I::I32Shl);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(20));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Store(MemArg {
            offset: 2052,
            align: 2,
            memory_index: 0,
        }));

        // sum += mem[base + i] + pair[0] + pair[1]
        f.instruction(&I::LocalGet(3));
        f.instruction(&I::LocalGet(0));
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Add);
        f.instruction(&I::I32Load8U(MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        }));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(3));
        f.instruction(&I::I32Shl);
        f.instruction(&I::I32Load(MemArg {
            offset: 2048,
            align: 2,
            memory_index: 0,
        }));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalGet(2));
        f.instruction(&I::I32Const(3));
        f.instruction(&I::I32Shl);
        f.instruction(&I::I32Load(MemArg {
            offset: 2052,
            align: 2,
            memory_index: 0,
        }));
        f.instruction(&I::I32Add);
        f.instruction(&I::LocalSet(3));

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

    let extreg = instance.get_typed_func::<(i64, i32), i64>(&mut store, "extreg_add_sub")?;
    for &(base, idx) in &[
        (0i64, 0i32),
        (0x1_0000_1234i64, 7),
        (0x7fff_ffff_0000_0001i64, -1),
        (-1_234_567_890_123_i64, i32::MIN),
        (0x0000_ffff_ffff_ffffi64, i32::MAX),
    ] {
        let u = u64::from(idx.cast_unsigned());
        let s = i64::from(idx).cast_unsigned();
        let expected = base
            .cast_unsigned()
            .wrapping_add(u)
            .wrapping_add(s << 2)
            .wrapping_sub(u << 3)
            .wrapping_sub(s << 4)
            .wrapping_add(s)
            .wrapping_add(base.cast_unsigned() & 0xffff_ffff)
            .cast_signed();
        assert_eq!(
            extreg.call(&mut store, (base, idx))?,
            expected,
            "extreg_add_sub({base:#x}, {idx:#x})"
        );
    }

    let rmw = instance.get_typed_func::<(i32, i32), i32>(&mut store, "byte_rmw_and_pair")?;
    let n = 40u32;
    let expected_rmw: u32 = (0..n)
        .map(|i| ((i & 0xff) ^ 0x5a) + (i + 10) + (i + 20))
        .fold(0u32, u32::wrapping_add);
    assert_eq!(
        rmw.call(&mut store, (4096, n.cast_signed()))?
            .cast_unsigned(),
        expected_rmw
    );
    Ok(())
}
