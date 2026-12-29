//! Generated huge-CFG test: verifies QBE's passes are iterative and compile a
//! function with >15,000 basic blocks and a 7,500-step SSA phi/value chain
//! without overflowing the compiler worker's 4 MiB stack.

#![cfg(engine_supported)]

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
