//! Code that records how often each part of it runs, and code that is laid out
//! by such a record.

#![cfg(all(target_arch = "x86_64", target_os = "linux"))]

use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction as I,
    Module, TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `run(n)` adds up `half(k)` of each `k` from `n` down to 1, where `half` is
/// `k / 2` of an even `k`, and `k` of another. It stops at a sum of 1000.
fn module() -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    let mut add = |locals: u32, body: &[I<'static>]| {
        functions.function(0);
        let mut function = Function::new([(locals, ValType::I32)]);
        for instruction in body {
            function.instruction(instruction);
        }
        function.instruction(&I::End);
        code.function(&function);
    };
    add(
        1,
        &[
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(0),
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(1),
            I::LocalGet(0),
            I::Call(1),
            I::I32Add,
            I::LocalTee(1),
            I::I32Const(1000),
            I::I32Eq,
            I::If(BlockType::Empty),
            I::Unreachable,
            I::End,
            I::LocalGet(0),
            I::I32Const(1),
            I::I32Sub,
            I::LocalSet(0),
            I::Br(0),
            I::End,
            I::End,
            I::LocalGet(1),
        ],
    );
    add(
        0,
        &[
            I::LocalGet(0),
            I::I32Const(1),
            I::I32And,
            I::If(BlockType::Result(ValType::I32)),
            I::LocalGet(0),
            I::Else,
            I::LocalGet(0),
            I::I32Const(1),
            I::I32ShrU,
            I::End,
        ],
    );
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    let mut module = Module::new();
    module.section(&types).section(&functions);
    module.section(&exports).section(&code);
    module.finish()
}

/// `wasm` with these counts, each below 32: such a number is its own byte, and
/// a zero has how many more follow (`selfhost/src/qbe/counts.hd`).
fn counted(wasm: &[u8], counts: &[u64]) -> Vec<u8> {
    let numbers = counts.iter().flat_map(|count| match count {
        0 => vec![0, 0],
        count => vec![count.to_le_bytes()[0]],
    });
    let data: Vec<u8> = numbers.collect();
    let section = wasm_encoder::CustomSection {
        name: "hd.counts".into(),
        data: data.into(),
    };
    let mut out = wasm[..8].to_vec();
    out.push(wasm_encoder::Section::id(&section));
    wasm_encoder::Encode::encode(&section, &mut out);
    out.extend(&wasm[8..]);
    out
}

fn run(engine: &hd_engine::Engine, module: &hd_engine::Module, n: i32) -> Result<i32> {
    let mut store = hd_engine::Store::new(engine, ());
    let instance = hd_engine::Linker::new(engine).instantiate(&mut store, module)?;
    let run = instance.get_typed_func::<i32, i32>(&mut store, "run")?;
    Ok(run.call(&mut store, n)?)
}

#[test]
fn code_records_its_runs_and_is_laid_out_by_them() -> Result<()> {
    let wasm = module();
    let mut config = hd_engine::Config::new();
    let dir = tempfile::tempdir()?;
    config.record(dir.path());
    let engine = hd_engine::Engine::new(&config)?;
    let compiled = hd_engine::Module::new(&engine, &wasm)?;
    // 1 to 5 give 1, 1, 3, 2 and 5.
    assert_eq!(run(&engine, &compiled, 5)?, 12);
    let files: Vec<_> = std::fs::read_dir(dir.path())?.collect::<std::io::Result<_>>()?;
    assert_eq!(files.len(), 1);
    let record = std::fs::read(files[0].path())?;
    let counts = record.as_chunks().0.iter().copied().map(u64::from_le_bytes);
    let counts: Vec<u64> = counts.collect();
    // `run`: its start, the loop's rounds, the rounds not left at its head,
    // the `if` that never was, what follows that, the ends of the loop, of the
    // block, and of the function, which is not counted.
    // `half`: its start, the odd ones, the even ones, both.
    assert_eq!(counts, [1, 6, 5, 0, 5, 0, 1, 0, 5, 3, 2, 5, 0]);

    let plain = hd_engine::Engine::default();
    let same = hd_engine::Module::new(&plain, &wasm)?;
    let laid = hd_engine::Module::new(&plain, counted(&wasm, &counts))?;
    for n in [0, 5, 9, 36] {
        assert_eq!(run(&plain, &laid, n)?, run(&plain, &same, n)?);
    }
    // Counts that are not this module's make it slower, and nothing else.
    let other = hd_engine::Module::new(&plain, counted(&wasm, &[0, 0, 7]))?;
    assert_eq!(run(&plain, &other, 9)?, run(&plain, &same, 9)?);
    // The part that never ran still stops the program, for those `n` whose sum
    // is 1000 on the way.
    let stops = (0..200).filter(|n| run(&plain, &laid, *n).is_err());
    let same_stops = (0..200).filter(|n| run(&plain, &same, *n).is_err());
    let stops: Vec<i32> = stops.collect();
    assert!(!stops.is_empty());
    assert_eq!(stops, same_stops.collect::<Vec<_>>());
    Ok(())
}
