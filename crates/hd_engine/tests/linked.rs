//! A function in hd's low-level IR, whose body no Wasm has, runs only where an
//! engine takes what hd's own link wrote.

use hd_base::HashMap;
use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, Module, TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A module whose `run` gives 7, in the form of `pkg.emit.direct`: no locals,
/// the mark, how many bytes follow, no bytes of the program's stack, and the
/// function of `pkg.low.stored`, which costs nothing and calls none; its names,
/// of which it has none, come before the end.
fn module() -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([], [ValType::I32]);
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    let mut low = Function::new([]);
    low.raw([0xFF, 14, 0, 0, 0, 0, 1, 0, 0, 1, 1, 9, 7, 76, 32, 1, 0x0B]);
    let mut code = CodeSection::new();
    code.function(&low);
    let mut module = Module::new();
    module.section(&types).section(&functions);
    module.section(&exports).section(&code);
    module.finish()
}

#[derive(Default)]
struct Kept {
    code: HashMap<Vec<u8>, Vec<u8>>,
    last: Option<Vec<u8>>,
}

impl hd_engine::CodeStore for Kept {
    fn get(&mut self, key: &[u8]) -> Option<&[u8]> {
        self.code.get(key).map(Vec::as_slice)
    }

    fn insert(&mut self, key: &[u8], code: Vec<u8>) {
        self.code.insert(key.to_vec(), code);
    }

    fn last(&self) -> Option<&[u8]> {
        self.last.as_deref()
    }

    fn set_last(&mut self, module: Vec<u8>) {
        self.last = Some(module);
    }
}

#[test]
fn only_an_engine_of_linked_modules_takes_a_low_level_function() -> Result<()> {
    let wasm = module();
    let linked = hd_engine::Engine::new(hd_engine::Config::new().linked(true))?;
    let plain = hd_engine::Engine::default();
    let mut kept = Kept::default();
    // Twice, as the second takes the whole module from the store.
    for _ in 0..2 {
        let compiled = hd_engine::Module::with_store(&linked, &wasm, &mut kept)?;
        let mut store = hd_engine::Store::new(&linked, ());
        let instance = hd_engine::Linker::new(&linked).instantiate(&mut store, &compiled)?;
        let run = instance.get_typed_func::<(), i32>(&mut store, "run")?;
        assert_eq!(run.call(&mut store, ())?, 7);
    }
    // The store has the module, yet no other engine takes it from there.
    for refused in [
        hd_engine::Module::new(&plain, &wasm),
        hd_engine::Module::with_store(&plain, &wasm, &mut kept),
    ] {
        let Err(why) = refused else {
            panic!("such a body is no Wasm");
        };
        let why = why.to_string();
        assert!(why.contains("illegal opcode: 0xff"), "{why}");
    }
    Ok(())
}
