//! A program that hd's own link wrote: what the engine takes of one, and what it refuses.

mod support;

use support::{Parts, module, seven, words};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// What a case makes of the parts.
type Change<'a> = &'a dyn Fn(&mut Parts);

fn run(engine: &hd_engine::Engine, compiled: &hd_engine::Module) -> Result<i32> {
    let mut store = hd_engine::Store::new(engine, ());
    let instance = hd_engine::Linker::new(engine).instantiate(&mut store, compiled)?;
    let run = instance.get_typed_func::<(), i32>(&mut store, "run")?;
    Ok(run.call(&mut store, ())?)
}

/// A program in Wasm memory, and a module of Wasm functions, are V8's alone.
#[test]
fn the_engine_takes_only_a_program_of_os_memory() -> Result<()> {
    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, module(*b"hdp2", &seven()))?;
    assert_eq!(run(&engine, &compiled)?, 7);
    for wasm in [module(*b"hdp1", &seven()), b"\0asm\x01\0\0\0".to_vec()] {
        assert!(hd_engine::Module::new(&engine, wasm).is_err());
    }
    Ok(())
}

/// An image that is mapped keeps its tables where they are and writes them back alike.
#[test]
fn an_image_from_a_file_is_the_one_from_bytes() -> Result<()> {
    let engine = hd_engine::Engine::default();
    let image = hd_engine::Module::new(&engine, module(*b"hdp2", &seven()))?.serialize()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("seven.native");
    std::fs::write(&path, &image)?;
    // SAFETY: the bytes are the engine's own.
    #[expect(unsafe_code, reason = "the engine's own bytes")]
    let loaded = unsafe {
        [
            hd_engine::Module::deserialize(&engine, &image)?,
            hd_engine::Module::deserialize_file(&engine, &path)?,
        ]
    };
    for compiled in loaded {
        assert_eq!(compiled.serialize()?, image);
        assert_eq!(run(&engine, &compiled)?, 7);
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
    let engine = hd_engine::Engine::default();
    let run = |change: Change| -> Result<i32> {
        let mut parts = seven();
        // Two places, both of the function 0. The flags are those of a table that
        // has a most and that only typed code calls through.
        parts[TABLES] = words(&[1 | 8, 2, 0, 2, 0]);
        parts[ELEMENTS] = words(&[1 | 0x41 << 16, 0, 0, 0, 0, 2]);
        parts[ITEMS] = words(&[0, 1, 0, 1]);
        change(&mut parts);
        run(
            &engine,
            &hd_engine::Module::new(&engine, module(*b"hdp2", &parts))?,
        )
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
    let of_another = |parts: &mut Parts| parts[1] = words(&[1, 3, 1, 3, 1]);
    let why = run(&of_another).expect_err("an import").to_string();
    assert!(why.contains("not the program's own and full"), "{why}");
    Ok(())
}
