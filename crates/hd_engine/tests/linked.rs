//! A program that hd's own link wrote, whose functions are in no Wasm, runs only
//! where an engine takes what that link writes.

use hd_base::HashMap;
use wasm_encoder::{CustomSection, ExportKind, ExportSection, Module};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

type Parts = [Vec<u8>; 19];
/// What a case makes of the parts.
type Change<'a> = &'a dyn Fn(&mut Parts);

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The parts of the program (`selfhost/src/low/program.hd`) of one function that
/// gives 7 and that is exported as `run`.
fn parts() -> Parts {
    let mut parts = Parts::default();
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
    parts
}

fn program(parts: &Parts) -> Vec<u8> {
    let mut out = b"hdp1".to_vec();
    out.extend(u32::MAX.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    for part in parts {
        out.extend(
            u32::try_from(part.len())
                .expect("a small part")
                .to_le_bytes(),
        );
    }
    for part in parts {
        out.extend(part);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// The file of a program (`selfhost/src/link/write.hd`).
fn module(parts: &Parts) -> Vec<u8> {
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    let mut module = Module::new();
    module.section(&exports);
    module.section(&CustomSection {
        name: "hd.program".into(),
        data: program(parts).into(),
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
    let wasm = module(&parts());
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

/// Whose calls do not look what is there, so each place has a function that the
/// link put there, and nobody else has the table.
#[test]
fn a_table_that_only_typed_code_calls_through_is_full_and_the_programs_own() -> Result<()> {
    const TABLES: usize = 2;
    const ELEMENTS: usize = 6;
    const ITEMS: usize = 7;
    let engine = hd_engine::Engine::new(hd_engine::Config::new().linked(true))?;
    let run = |change: Change| -> Result<i32> {
        let mut parts = parts();
        // Two places, both of the function 0. The flags are those of a table that
        // has a most and that only typed code calls through.
        parts[TABLES] = words(&[1 | 8, 2, 0, 2, 0]);
        parts[ELEMENTS] = words(&[1 | 0x41 << 16, 0, 0, 0, 0, 2]);
        parts[ITEMS] = words(&[0, 1, 0, 1]);
        change(&mut parts);
        let compiled = hd_engine::Module::new(&engine, module(&parts))?;
        let mut store = hd_engine::Store::new(&engine, ());
        let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
        let run = instance.get_typed_func::<(), i32>(&mut store, "run")?;
        Ok(run.call(&mut store, ())?)
    };
    assert_eq!(run(&|_| ())?, 7);
    // No function has a number, though code that never runs calls by one.
    let empty = |parts: &mut Parts| {
        parts[TABLES] = words(&[1 | 8, 0, 0, 0, 0]);
        parts[ELEMENTS].clear();
        parts[ITEMS].clear();
    };
    assert_eq!(run(&empty)?, 7);
    let wrong: [(&str, Change); 8] = [
        ("may grow", &|p| p[TABLES] = words(&[1 | 8, 2, 0, 3, 0])),
        ("has no most", &|p| p[TABLES] = words(&[8, 2, 0, 0, 0])),
        ("a place with no function", &|p| {
            p[ITEMS] = words(&[0, 1, u32::MAX, 0]);
        }),
        ("a place that nothing fills", &|p| {
            p[TABLES] = words(&[1 | 8, 3, 0, 3, 0]);
        }),
        ("filled from its second place", &|p| {
            p[ELEMENTS] = words(&[1 | 0x41 << 16, 0, 1, 0, 0, 2]);
        }),
        ("filled later", &|p| {
            p[ELEMENTS] = words(&[0, 0, 0, 0, 0, 2]);
        }),
        ("not the only one", &|p| {
            p[TABLES].extend(words(&[1, 0, 0, 0, 0]));
        }),
        ("an export", &|p| p[9].extend(words(&[1, 3, 1, 0]))),
    ];
    for (what, change) in wrong {
        let why = run(change).expect_err(what).to_string();
        assert!(
            why.contains("not the program's own and full"),
            "{what}: {why}"
        );
    }
    // Of another, and beside another program on its memory.
    for (kind, part) in [(1, TABLES), (2, 3)] {
        let imported = |parts: &mut Parts| {
            parts[1] = words(&[1, 3, 1, 3, kind]);
            if part != TABLES {
                parts[part] = words(&[0, 1, 0, 0, 0]);
            }
        };
        let why = run(&imported).expect_err("an import").to_string();
        assert!(why.contains("not the program's own and full"), "{why}");
    }
    Ok(())
}
