//! Generated huge-CFG test: verifies QBE's passes are iterative and compile a
//! function with >15,000 basic blocks and a 7,500-step SSA phi/value chain
//! without overflowing the compiler worker's 4 MiB stack.

use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction as I,
    Module, TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Generates a module with `steps` sequential `if` diamonds (~2 * steps blocks)
/// chained through one local, producing deep CFG, dominator, phi, and value
/// chains in QBE.
fn deep_module(steps: i32) -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut code = CodeSection::new();
    let mut func = Function::new([]);
    for _ in 0..steps {
        // if param0 >= 0 { param0 = param0 + 1 }
        func.instruction(&I::LocalGet(0));
        func.instruction(&I::I32Const(0));
        func.instruction(&I::I32GeS);
        func.instruction(&I::If(BlockType::Empty));
        func.instruction(&I::LocalGet(0));
        func.instruction(&I::I32Const(1));
        func.instruction(&I::I32Add);
        func.instruction(&I::LocalSet(0));
        func.instruction(&I::End);
    }
    func.instruction(&I::LocalGet(0));
    func.instruction(&I::End);
    code.function(&func);

    let mut exports = ExportSection::new();
    exports.export("deep", ExportKind::Func, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&exports)
        .section(&code);
    module.finish()
}

#[test]
fn fifteen_thousand_block_function_compiles_iteratively() -> Result<()> {
    let steps = 7_500;
    let wasm = deep_module(steps);
    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let deep = instance.get_typed_func::<i32, i32>(&mut store, "deep")?;
    assert_eq!(deep.call(&mut store, 10)?, 10 + steps);
    assert_eq!(deep.call(&mut store, -5)?, -5);
    Ok(())
}

/// Deep dominator chain (1,000 sequential `if` blocks) followed by a loop
/// containing 1,000 distinct large 64-bit constants: exercises `outer[]`
/// lookup and `qsort` in `arm64_hoist_consts` / `amd64_hoist_consts` end-to-end.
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
    let expected = (42i64 + i64::from(DEPTH)) ^ xor_all.cast_signed();
    assert_eq!(run.call(&mut store, (7, 42))?, expected);
    Ok(())
}
