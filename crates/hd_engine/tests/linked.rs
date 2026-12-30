//! A program that hd's own link wrote, whose functions are in no Wasm, runs only
//! where an engine takes what that link writes.

use hd_base::HashMap;
use wasm_encoder::{CustomSection, ExportKind, ExportSection, Module};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The program (`selfhost/src/low/program.hd`) of one function that gives 7 and
/// that is exported as `run`.
fn program() -> Vec<u8> {
    let words = |words: &[u32]| words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut parts: [Vec<u8>; 19] = Default::default();
    // The result's type and the name.
    parts[10] = b"\x7Frun".to_vec();
    // That is the signature of the function 0, which the outside knows.
    parts[0] = words(&[0, 0, 0, 1]);
    parts[9] = words(&[1, 3, 0, 0]);
    parts[14] = words(&[0, 0, 1, 1]);
    parts[15] = words(&[0]);
    // It has no bytes of the program's stack, costs nothing, calls none, and names
    // nothing.
    parts[18] = vec![0, 0, 0, 0, 1, 0, 0, 1, 1, 9, 7, 76, 32, 1];
    parts[16] = words(&[0, 14, 0, 0]);
    let mut out = b"hdp1".to_vec();
    out.extend(u32::MAX.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    for part in &parts {
        out.extend(
            u32::try_from(part.len())
                .expect("a small part")
                .to_le_bytes(),
        );
    }
    for part in &parts {
        out.extend(part);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// The file of that program (`selfhost/src/link/write.hd`).
fn module() -> Vec<u8> {
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    let mut module = Module::new();
    module.section(&exports);
    module.section(&CustomSection {
        name: "hd.program".into(),
        data: program().into(),
    });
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
fn only_an_engine_of_linked_modules_takes_a_linked_program() -> Result<()> {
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
            panic!("such a file has no function");
        };
        let why = why.to_string();
        assert!(why.contains("unknown function 0"), "{why}");
    }
    Ok(())
}
