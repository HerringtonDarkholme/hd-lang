//! Several threads compile one module: they share what one of them made of the
//! program (`uses_of` in `src/compile/translate.rs`), and the code is that of
//! one thread.

use hd_engine::{Config, Engine, Module};
use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, TypeSection, ValType,
};

/// How many functions there are, which are more bytes than one thread takes at
/// once.
const COUNT: u32 = 60;

/// A small function that all others call, one with a single caller, and long
/// ones, of which the last calls the function `last` as well.
fn module(last: u32) -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut functions = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut code = CodeSection::new();
    for k in 0..COUNT {
        functions.function(0);
        exports.export(&format!("f{k}"), ExportKind::Func, k);
        let mut f = Function::new([]);
        let mut body = f.instructions();
        body.local_get(0);
        if k > 0 {
            for n in 0..if k == 1 { 20 } else { 300 } {
                body.i32_const(n * 1000 + 7).i32_xor().call(0);
            }
        }
        if k == 2 {
            body.call(1);
        }
        if k == COUNT - 1 {
            body.call(last);
        }
        body.i32_const(3).i32_mul().end();
        code.function(&f);
    }
    let mut module = wasm_encoder::Module::new();
    module.section(&types).section(&functions);
    module.section(&exports).section(&code);
    module.finish()
}

fn image(threads: usize, wasm: &[u8]) -> hd_engine::Result<Vec<u8>> {
    let mut config = Config::new();
    config.compile_threads(threads);
    Module::new(&Engine::new(&config)?, wasm)?.serialize()
}

#[test]
fn the_code_does_not_depend_on_how_many_threads_make_it() {
    let wasm = module(0);
    assert!(wasm.len() > 3 * 24 * 1024, "{} bytes", wasm.len());
    let one = image(1, &wasm).expect("code");
    assert!(one == image(4, &wasm).expect("code"));
}

/// The threads share it before the check of all functions is done, and the
/// check's answer is the one that counts.
#[test]
fn a_call_of_no_function_is_what_the_check_says() {
    for threads in [1, 4] {
        let error = image(threads, &module(1_000_000)).expect_err("a bad module");
        assert!(
            format!("{error:#}").contains("unknown function"),
            "{error:#}"
        );
    }
}
