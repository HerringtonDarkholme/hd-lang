//! A stack trace has every function that had called another, those too whose
//! bodies are in place of a call.

use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction as I,
    Module, TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `run(n)` calls `middle(n)`, which calls `last(n)`, and that stops if `n` is
/// not zero. `big` has two calls of `middle`, and is not small itself.
fn module() -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], []);
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    let mut add = |body: &[I<'static>]| {
        functions.function(0);
        let mut function = Function::new([]);
        for instruction in body {
            function.instruction(instruction);
        }
        function.instruction(&I::End);
        code.function(&function);
    };
    let mut big = Vec::new();
    for _ in 0..20 {
        big.extend([I::LocalGet(0), I::I32Const(3), I::I32Add, I::LocalSet(0)]);
    }
    for _ in 0..20 {
        big.extend([I::LocalGet(0), I::I32Const(3), I::I32Sub, I::LocalSet(0)]);
    }
    big.extend([I::I32Const(0), I::Call(1), I::LocalGet(0), I::Call(1)]);
    add(&big);
    add(&[I::LocalGet(0), I::Call(2)]);
    let stop = [
        I::LocalGet(0),
        I::If(BlockType::Empty),
        I::Unreachable,
        I::End,
    ];
    add(&stop);
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    let mut module = Module::new();
    module.section(&types).section(&functions);
    module.section(&exports).section(&code);
    module.finish()
}

#[test]
fn a_trace_has_the_functions_in_place_of_calls() -> Result<()> {
    let wasm = module();
    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    // As one from an image, which keeps where those functions are.
    // SAFETY: the bytes are the engine's own.
    #[expect(unsafe_code, reason = "the engine's own bytes")]
    let compiled = unsafe { hd_engine::Module::deserialize(&engine, compiled.serialize()?) }?;
    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let run = instance.get_typed_func::<i32, ()>(&mut store, "run")?;
    run.call(&mut store, 0)?;
    let error = run.call(&mut store, 1).err().ok_or("it stops")?;
    let trace = error
        .downcast_ref::<hd_engine::WasmBacktrace>()
        .ok_or("no trace")?;
    let frames: Vec<_> = trace
        .frames()
        .iter()
        .map(|frame| {
            let at = frame.module_offset().unwrap_or(0);
            (frame.func_index(), wasm[at])
        })
        .collect();
    // The last stops, and the others call.
    assert_eq!(frames, [(2, 0x00), (1, 0x10), (0, 0x10)]);
    // Deserializing from a mapped file keeps zero-copy tables and round-trips
    // identically through `serialize()`.
    let serialized = compiled.serialize()?;
    let path = std::env::temp_dir().join(format!("hd-engine-trace-{}.native", std::process::id()));
    std::fs::write(&path, &serialized)?;
    #[expect(unsafe_code, reason = "the engine's own bytes")]
    let mapped = unsafe { hd_engine::Module::deserialize_file(&engine, &path) }?;
    let _ = std::fs::remove_file(&path);
    assert_eq!(mapped.serialize()?, serialized);
    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &mapped)?;
    let run = instance.get_typed_func::<i32, ()>(&mut store, "run")?;
    let error = run.call(&mut store, 1).err().ok_or("it stops")?;
    let trace = error
        .downcast_ref::<hd_engine::WasmBacktrace>()
        .ok_or("no trace")?;
    let mapped_frames: Vec<_> = trace
        .frames()
        .iter()
        .map(|frame| (frame.func_index(), wasm[frame.module_offset().unwrap_or(0)]))
        .collect();
    assert_eq!(mapped_frames, frames);
    Ok(())
}
