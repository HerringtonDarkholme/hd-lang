//! Epoch checks (#2881): a plain run's code, and a release image, have
//! none; a run with a time limit or sampling has one at the function's
//! entry and one at the head of each loop, which runs every round.

use hd_base::OptLevel;
use hd_run_wasmtime::EngineConfig;
use hd_run_wasmtime::internals::{load_image, wasmtime_config};

/// `count(n)`: a loop that runs `n` rounds and returns 0.
fn counting_loop() -> Vec<u8> {
    use wasm_encoder::{
        BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction,
        Module, TypeSection, ValType,
    };
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut exports = ExportSection::new();
    exports.export("count", ExportKind::Func, 0);
    let mut body = Function::new([]);
    body.instruction(&Instruction::Loop(BlockType::Empty))
        .instruction(&Instruction::LocalGet(0))
        .instruction(&Instruction::I32Const(1))
        .instruction(&Instruction::I32Sub)
        .instruction(&Instruction::LocalTee(0))
        .instruction(&Instruction::BrIf(0))
        .instruction(&Instruction::End)
        .instruction(&Instruction::LocalGet(0))
        .instruction(&Instruction::End);
    let mut code = CodeSection::new();
    code.function(&body);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&exports)
        .section(&code);
    module.finish()
}

/// The epoch checks one call of `count(rounds)` runs: each one that runs
/// calls the deadline callback, as a deadline that is always due makes it.
fn checks(engine: &wasmtime::Engine, module: &wasmtime::Module, rounds: i32) -> u32 {
    let mut store = wasmtime::Store::new(engine, 0_u32);
    store.epoch_deadline_callback(|mut cx| {
        *cx.data_mut() += 1;
        Ok(wasmtime::UpdateDeadline::Continue(0))
    });
    store.set_epoch_deadline(0);
    let instance = wasmtime::Instance::new(&mut store, module, &[]).expect("instance");
    let count = instance
        .get_typed_func::<i32, i32>(&mut store, "count")
        .expect("count");
    assert_eq!(count.call(&mut store, rounds).expect("count runs"), 0);
    *store.data()
}

fn compiled(config: EngineConfig) -> (wasmtime::Engine, wasmtime::Module) {
    let engine = wasmtime::Engine::new(&wasmtime_config(config)).expect("engine");
    let module = wasmtime::Module::new(&engine, counting_loop()).expect("module");
    (engine, module)
}

#[test]
fn a_plain_release_run_has_no_epoch_check() {
    let (engine, module) = compiled(EngineConfig::run(OptLevel::Optimized, None, false));
    assert_eq!(checks(&engine, &module, 1000), 0);
}

#[test]
fn a_time_limit_or_sampling_checks_at_the_entry_and_each_round() {
    for (wall_ms, sampling) in [(Some(1000), false), (None, true)] {
        let config = EngineConfig::run(OptLevel::Optimized, wall_ms, sampling);
        let (engine, module) = compiled(config);
        // One at the loop's head per round, and Wasmtime's at the entry. hd's
        // own engine has none at the entry of a function that calls none: only
        // its loops can run long.
        let checks = checks(&engine, &module, 1000);
        assert!(
            (1000..=1001).contains(&checks),
            "{checks} {wall_ms:?} {sampling}"
        );
    }
}

#[test]
fn the_release_image_has_no_epoch_check_and_loads_into_no_engine_with_them() {
    let image = hd_run_wasmtime::precompile(&counting_loop(), 1, false).expect("precompile");
    let plain = wasmtime::Engine::new(&wasmtime_config(EngineConfig::run(
        OptLevel::Optimized,
        None,
        false,
    )))
    .expect("engine");
    let module = load_image(&plain, &image).expect("the plain engine loads the image");
    assert_eq!(checks(&plain, &module, 1000), 0);
    let checked = wasmtime::Engine::new(&wasmtime_config(EngineConfig::run(
        OptLevel::Optimized,
        Some(1000),
        false,
    )))
    .expect("engine");
    assert!(load_image(&checked, &image).is_none());
}
