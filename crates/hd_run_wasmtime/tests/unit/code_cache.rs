mod tests {
    use std::sync::Arc;

    use hd_base::Hash128;
    use hd_cache::{CacheStore, EntryKind, MemoryStore};

    use hd_run_wasmtime::internals::code_cache::{
        Function, MAX_IDLE, Packs, compile_with, configure_with, decode, encode, salt,
        with_compiler_pool,
    };

    /// A fresh engine with the code cache on, so the in-process module
    /// cache cannot answer for it, and its salt.
    fn engine(config: hd_run_wasmtime::EngineConfig) -> (wasmtime::Engine, Hash128) {
        let mut c = hd_run_wasmtime::internals::wasmtime_config(config);
        configure_with(&mut c).expect("incremental cache");
        let engine = wasmtime::Engine::new(&c).expect("engine");
        let salt = salt(&engine);
        (engine, salt)
    }

    /// `(func (export "f{i}") (result i32) i32.const {7i} i32.const 1 i32.add)`
    /// for each `i`.
    fn module(count: u32) -> Vec<u8> {
        use wasm_encoder::{
            CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, Module,
            TypeSection, ValType,
        };
        let mut types = TypeSection::new();
        types.ty().function([], [ValType::I32]);
        let mut functions = FunctionSection::new();
        let mut exports = ExportSection::new();
        let mut code = CodeSection::new();
        for i in 0..count {
            functions.function(0);
            exports.export(&format!("f{i}"), ExportKind::Func, i);
            let mut body = Function::new([]);
            body.instruction(&Instruction::I32Const(i32::try_from(i).expect("small") * 7))
                .instruction(&Instruction::I32Const(1))
                .instruction(&Instruction::I32Add)
                .instruction(&Instruction::End);
            code.function(&body);
        }
        let mut m = Module::new();
        m.section(&types)
            .section(&functions)
            .section(&exports)
            .section(&code);
        m.finish()
    }

    /// An hd program's module: GC structs, strings, closures, trait calls
    /// and the runtime, as `hd run` and `hd test` compile them.
    fn program() -> Vec<u8> {
        program_of(include_str!("programs/code_cache.hd"))
    }

    fn program_of(source: &str) -> Vec<u8> {
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", source);
        let store = MemoryStore::default();
        let host = hd_testkit::serial_host(&sources, &store);
        let built = hd_driver::build(
            &host,
            "shop",
            &hd_driver::Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(built.diags.is_empty(), "{}", built.render());
        built.wasm.expect("the program builds")
    }

    fn call(engine: &wasmtime::Engine, module: &wasmtime::Module, name: &str) -> i32 {
        let mut store = wasmtime::Store::new(engine, ());
        store.set_epoch_deadline(u64::MAX / 2);
        let instance = wasmtime::Instance::new(&mut store, module, &[]).expect("instance");
        instance
            .get_typed_func::<(), i32>(&mut store, name)
            .expect("export")
            .call(&mut store, ())
            .expect("call")
    }

    #[test]
    fn a_warm_compile_takes_every_function_from_the_pack() {
        let packs = MemoryStore::default();
        let bytes = module(5);
        let (cold_engine, cold_salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let (cold, stats) = compile_with(&packs, &cold_engine, cold_salt, &bytes);
        cold.expect("cold compile");
        assert!(stats.compiled >= 5, "{stats:?}");
        assert_eq!(packs.drain_new().len(), 1, "one pack per module");

        let (warm_engine, warm_salt) = engine(hd_run_wasmtime::EngineConfig::default());
        assert_eq!(warm_salt, cold_salt, "the salt is stable");
        let (reused, warm_stats) = compile_with(&packs, &warm_engine, warm_salt, &bytes);
        let reused = reused.expect("warm compile");
        assert_eq!(warm_stats.compiled, 0, "{warm_stats:?}");
        assert!(warm_stats.hits >= 5, "{warm_stats:?}");
        assert!(
            packs.drain_new().is_empty(),
            "a warm compile writes nothing"
        );
        // The reused code runs.
        assert_eq!(call(&warm_engine, &reused, "f3"), 22);
    }

    #[test]
    fn a_warm_compile_of_an_hd_program_compiles_nothing() {
        // Without the inlining pipeline, about one function in twenty
        // misses here.
        let packs = MemoryStore::default();
        let bytes = program();
        let (cold_engine, salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let (cold, stats) = compile_with(&packs, &cold_engine, salt, &bytes);
        cold.expect("cold compile");
        assert!(stats.compiled > 0);
        for _ in 0..2 {
            let (warm_engine, _) = engine(hd_run_wasmtime::EngineConfig::default());
            let (reused, stats) = compile_with(&packs, &warm_engine, salt, &bytes);
            reused.expect("warm compile");
            assert_eq!(stats.compiled, 0, "{stats:?}");
        }
    }

    #[test]
    fn parallel_compilation_preserves_function_packs_at_increasing_width() {
        use hd_run_wasmtime::internals::code_cache::compile_with_jobs;
        for count in [100, 1000] {
            let packs = MemoryStore::default();
            let bytes = module(count);
            let config = hd_run_wasmtime::EngineConfig {
                compilation_jobs: 2,
                ..Default::default()
            };
            let (cold_engine, cold_salt) = engine(config);
            let (cold, stats) = compile_with_jobs(&packs, &cold_engine, cold_salt, &bytes, 2);
            cold.expect("parallel cold compile");
            assert!(stats.compiled >= u64::from(count), "{stats:?}");
            assert_eq!(packs.drain_new().len(), 1, "one pack across workers");
            let (warm_engine, warm_salt) = engine(config);
            let (warm, stats) = compile_with_jobs(&packs, &warm_engine, warm_salt, &bytes, 2);
            assert_eq!(stats.compiled, 0, "width {count}: {stats:?}");
            assert!(stats.hits >= u64::from(count), "{stats:?}");
            assert!(packs.drain_new().is_empty(), "a hit writes nothing");
            assert_eq!(call(&warm_engine, &warm.expect("warm compile"), "f3"), 22);
        }
    }

    #[test]
    fn parallel_compilation_preserves_an_hd_program_pack() {
        use hd_run_wasmtime::internals::code_cache::compile_with_jobs;
        let packs = MemoryStore::default();
        let bytes = program();
        let config = hd_run_wasmtime::EngineConfig {
            compilation_jobs: 2,
            ..Default::default()
        };
        let (cold_engine, salt) = engine(config);
        let (cold, stats) = compile_with_jobs(&packs, &cold_engine, salt, &bytes, 2);
        cold.expect("parallel cold hd compile");
        assert!(stats.compiled > 0);
        for _ in 0..2 {
            let (warm_engine, _) = engine(config);
            let (warm, stats) = compile_with_jobs(&packs, &warm_engine, salt, &bytes, 2);
            warm.expect("parallel warm hd compile");
            assert_eq!(stats.compiled, 0, "{stats:?}");
        }
    }

    #[test]
    fn a_damaged_or_foreign_pack_is_a_miss() {
        let packs = MemoryStore::default();
        let wasm = module(2);
        let (e, salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let (_, cold) = compile_with(&packs, &e, salt, &wasm);
        let (_, stored) = packs.drain_new().pop().expect("pack");
        let mut bytes = packs
            .get(EntryKind::Clpack, &stored)
            .expect("pack")
            .to_vec();
        *bytes.last_mut().expect("byte") ^= 1;
        packs.put(EntryKind::Clpack, &stored, &bytes);
        let (again, stats) = compile_with(&packs, &e, salt, &wasm);
        assert_eq!(call(&e, &again.expect("compile"), "f1"), 8);
        assert_eq!(stats.hits, cold.hits);
        assert_eq!(stats.compiled, cold.compiled);
        // Another module's pack under this key is a miss too.
        let other = module(3);
        compile_with(&packs, &e, salt, &other).0.expect("compile");
        let (_, other_key) = packs.drain_new().pop().expect("pack");
        let foreign = packs.get(EntryKind::Clpack, &other_key).expect("pack");
        packs.put(EntryKind::Clpack, &stored, &foreign);
        let (_, stats) = compile_with(&packs, &e, salt, &wasm);
        assert_eq!(stats.compiled, cold.compiled);
    }

    /// The property engine's module (`code_cache::compile_image`): a warm
    /// compile loads the whole module and translates no function; a
    /// damaged image is a miss that compiles again from the pack.
    #[test]
    fn a_warm_image_load_translates_no_function() {
        use hd_run_wasmtime::internals::code_cache::compile_image_with;
        let packs = MemoryStore::default();
        let wasm = module(5);
        let (cold_engine, salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let (cold, stats) = compile_image_with(Some(&packs), &cold_engine, Some(salt), &wasm, 1);
        cold.expect("cold compile");
        assert!(stats.compiled >= 5, "{stats:?}");
        let written = packs.drain_new();
        assert_eq!(written.len(), 2, "the pack and the image");
        let (_, image) = *written
            .iter()
            .find(|(kind, key)| {
                let bytes = packs.get(*kind, key).expect("entry");
                decode(&bytes, *key).is_none()
            })
            .expect("the image entry");
        let (warm_engine, _) = engine(hd_run_wasmtime::EngineConfig::default());
        let (loaded, stats) = compile_image_with(Some(&packs), &warm_engine, Some(salt), &wasm, 1);
        assert_eq!((stats.hits, stats.compiled), (0, 0), "nothing translated");
        assert!(packs.drain_new().is_empty(), "a hit writes nothing");
        assert_eq!(call(&warm_engine, &loaded.expect("image"), "f3"), 22);
        let mut bytes = packs
            .get(EntryKind::Clpack, &image)
            .expect("image")
            .to_vec();
        *bytes.last_mut().expect("byte") ^= 1;
        packs.put(EntryKind::Clpack, &image, &bytes);
        let (again, stats) = compile_image_with(Some(&packs), &warm_engine, Some(salt), &wasm, 1);
        assert!(stats.hits >= 5, "the pack serves the miss: {stats:?}");
        assert_eq!(call(&warm_engine, &again.expect("compile"), "f1"), 8);
    }

    /// Where no store is installed (a refused store) or the engine has no
    /// cache, the image path compiles and keeps nothing.
    #[test]
    fn without_packs_the_image_path_compiles_and_keeps_nothing() {
        use hd_run_wasmtime::internals::code_cache::compile_image_with;
        let packs = MemoryStore::default();
        let wasm = module(2);
        let (e, salt) = engine(hd_run_wasmtime::EngineConfig::default());
        for (store, salt) in [(None, Some(salt)), (Some(&packs), None)] {
            let store = store.map(|p: &MemoryStore| p as &dyn Packs);
            for _ in 0..2 {
                let (module, _) = compile_image_with(store, &e, salt, &wasm, 1);
                assert_eq!(call(&e, &module.expect("compile"), "f1"), 8);
            }
        }
        assert!(packs.drain_new().is_empty(), "no pack and no image");
    }

    #[test]
    fn a_function_no_compile_uses_ages_out_of_its_pack() {
        let function = |used, idle| Function {
            code: Box::from(&b"code"[..]),
            used,
            idle,
        };
        let mut functions = hd_base::HashMap::default();
        functions.insert(Box::from(&b"used"[..]), function(true, 3));
        functions.insert(Box::from(&b"young"[..]), function(false, MAX_IDLE - 1));
        functions.insert(Box::from(&b"old"[..]), function(false, MAX_IDLE));
        let key = Hash128(7);
        let read = decode(&encode(key, Hash128(1), &functions), key).expect("decodes");
        let idle = |k: &[u8]| read.get(k).map(|f| f.idle);
        assert_eq!(idle(b"used"), Some(0));
        assert_eq!(idle(b"young"), Some(MAX_IDLE));
        assert_eq!(idle(b"old"), None);
        assert!(decode(&encode(key, Hash128(1), &functions), Hash128(8)).is_none());
    }

    /// `callee` returns `k`; `caller` returns `callee() + 1`; `other`
    /// returns `o`. `caller` and `other` are exported.
    fn calls(k: i32, o: i32) -> Vec<u8> {
        use wasm_encoder::{
            CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, Module,
            TypeSection, ValType,
        };
        let mut types = TypeSection::new();
        types.ty().function([], [ValType::I32]);
        let mut functions = FunctionSection::new();
        let mut code = CodeSection::new();
        let bodies: [&[Instruction<'_>]; 3] = [
            &[Instruction::I32Const(k)],
            &[
                Instruction::Call(0),
                Instruction::I32Const(1),
                Instruction::I32Add,
            ],
            &[Instruction::I32Const(o)],
        ];
        for body in bodies {
            functions.function(0);
            let mut f = Function::new([]);
            for ins in body {
                f.instruction(ins);
            }
            code.function(f.instruction(&Instruction::End));
        }
        let mut exports = ExportSection::new();
        exports.export("caller", ExportKind::Func, 1);
        exports.export("other", ExportKind::Func, 2);
        let mut m = Module::new();
        m.section(&types)
            .section(&functions)
            .section(&exports)
            .section(&code);
        m.finish()
    }

    #[test]
    fn test_program_reuses_unchanged_functions_across_edits()
    -> Result<(), Box<dyn std::error::Error>> {
        use hd_run_wasmtime::internals::code_cache::{compile_test_with, finish_writing};
        let store = Arc::new(MemoryStore::default());
        let packs: Arc<dyn Packs> = store.clone();
        let compile = |id, k, o, jobs| -> Result<_, Box<dyn std::error::Error>> {
            let (engine, salt) = engine(hd_run_wasmtime::EngineConfig::default());
            let (module, stats) =
                compile_test_with(&packs, &engine, salt, Hash128(id), &calls(k, o), jobs);
            let module = module?;
            finish_writing();
            assert_eq!(call(&engine, &module, "caller"), k + 1);
            assert_eq!(call(&engine, &module, "other"), o);
            Ok(stats.compiled)
        };
        let cold = compile(1, 10, 5, 1)?;
        assert!(cold >= 3);
        assert_eq!(compile(1, 20, 5, 2)?, 1);
        assert_eq!(compile(1, 20, 6, 1)?, 1);
        assert_eq!(compile(1, 20, 6, 2)?, 0);
        assert_eq!(compile(2, 20, 6, 1)?, cold);
        assert_eq!(store.len(), 2);
        Ok(())
    }

    /// What an edit elsewhere changes of a module.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct Edit {
        /// A type, functions and a global before all others.
        types: bool,
        functions: u32,
        globals: bool,
        /// What one function returns.
        returned: i32,
        /// The value of a global that never changes.
        fixed: i32,
        slots: u64,
        pages: u64,
        exported: bool,
    }

    /// How many functions [`edited`] has besides those an [`Edit`] adds.
    const EDITED: u64 = 8;

    /// A module whose functions name each kind of thing a module has.
    fn edited(edit: Edit) -> Vec<u8> {
        use wasm_encoder::{
            BlockType, CodeSection, ConstExpr, ElementSection, Elements, ExportKind, ExportSection,
            Function, FunctionSection, GlobalSection, GlobalType, Ieee64, Instruction as I, MemArg,
            MemorySection, MemoryType, Module, RefType, TableSection, TableType, TypeSection,
            ValType,
        };
        let [t, g] = [edit.types, edit.globals].map(u32::from);
        let f = edit.functions;
        let at = |offset| MemArg {
            offset,
            align: 2,
            memory_index: 0,
        };
        let mut types = TypeSection::new();
        if edit.types {
            types.ty().function([ValType::F32], []);
        }
        types.ty().function([], [ValType::I32]);
        types.ty().function([ValType::I32], [ValType::I32]);
        let mut globals = GlobalSection::new();
        let global = |mutable, val_type| GlobalType {
            val_type,
            mutable,
            shared: false,
        };
        if edit.globals {
            globals.global(global(true, ValType::I64), &ConstExpr::i64_const(1));
        }
        globals.global(global(true, ValType::I32), &ConstExpr::i32_const(3));
        globals.global(
            global(false, ValType::I32),
            &ConstExpr::i32_const(edit.fixed),
        );
        let bodies: [(u32, &[I<'_>]); 8] = [
            (0, &[I::I32Const(edit.returned)]),
            // Two callees, one of them twice.
            (
                0,
                &[
                    I::Call(f),
                    I::Call(f + 2),
                    I::Call(f + 2),
                    I::Call(f),
                    I::I32Add,
                ],
            ),
            (
                1,
                &[
                    I::LocalGet(0),
                    I::GlobalGet(g),
                    I::I32Add,
                    I::GlobalSet(g),
                    I::GlobalGet(g),
                ],
            ),
            (0, &[I::GlobalGet(g + 1)]),
            (
                1,
                &[
                    I::LocalGet(0),
                    I::I32Const(0),
                    I::CallIndirect {
                        type_index: t + 1,
                        table_index: 0,
                    },
                ],
            ),
            (
                1,
                &[
                    I::LocalGet(0),
                    I::Loop(BlockType::FunctionType(t + 1)),
                    I::If(BlockType::Result(ValType::I32)),
                    I::I32Const(1),
                    I::Else,
                    I::RefFunc(f + 2),
                    I::Drop,
                    I::I32Const(2),
                    I::End,
                    I::End,
                ],
            ),
            (
                0,
                &[
                    I::I32Const(8),
                    I::I32Const(5),
                    I::I32Store(at(4)),
                    I::I32Const(16),
                    I::I32Const(8),
                    I::I32Const(8),
                    I::MemoryCopy {
                        src_mem: 0,
                        dst_mem: 0,
                    },
                    I::I32Const(0),
                    I::MemoryGrow(0),
                    I::I32Const(16),
                    I::I32Const(1),
                    I::I32AtomicRmwAdd(at(4)),
                    I::I32Add,
                ],
            ),
            (
                0,
                &[
                    I::V128Const(7),
                    I::I32Const(1),
                    I::I32x4Splat,
                    I::I32x4Add,
                    I::I32x4ExtractLane(0),
                    I::F64Const(Ieee64::from(2.5)),
                    I::I32TruncSatF64S,
                    I::I32Extend8S,
                    I::I32Add,
                ],
            ),
        ];
        let mut functions = FunctionSection::new();
        let mut code = CodeSection::new();
        for _ in 0..f {
            functions.function(t);
            code.function(
                Function::new([])
                    .instruction(&I::I32Const(9))
                    .instruction(&I::End),
            );
        }
        for (ty, body) in bodies {
            functions.function(t + ty);
            let mut function = Function::new([(1, ValType::I64)]);
            for ins in body {
                function.instruction(ins);
            }
            code.function(function.instruction(&I::End));
        }
        let mut tables = TableSection::new();
        tables.table(TableType {
            element_type: RefType::FUNCREF,
            table64: false,
            minimum: 2 + edit.slots,
            maximum: Some(2 + edit.slots),
            shared: false,
        });
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1 + edit.pages,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut exports = ExportSection::new();
        for k in 0..8 {
            exports.export(&format!("f{k}"), ExportKind::Func, f + k);
        }
        if edit.exported {
            exports.export("memory", ExportKind::Memory, 0);
        }
        let mut elements = ElementSection::new();
        let first = [f + 2];
        let first = Elements::Functions(first.as_slice().into());
        elements.active(None, &ConstExpr::i32_const(0), first);
        let mut m = Module::new();
        m.section(&types)
            .section(&functions)
            .section(&tables)
            .section(&memories)
            .section(&globals)
            .section(&exports)
            .section(&elements)
            .section(&code);
        m.finish()
    }

    /// A function that its Wasm finds has the code a cold compile gives it,
    /// whatever changed around it, and one whose code would differ is not found.
    #[test]
    fn a_function_found_by_its_wasm_has_a_cold_compiles_code() {
        use hd_run_wasmtime::internals::code_cache::precompile_with;
        let plain = Edit::default();
        // Each edit, and how many functions it leaves to translate.
        let edits = [
            (plain, 0),
            (
                Edit {
                    returned: 4,
                    ..plain
                },
                1,
            ),
            (Edit { fixed: 4, ..plain }, 1),
            // The one that checks a type at run time, and the one that names a
            // function, whose record says its type.
            (
                Edit {
                    types: true,
                    ..plain
                },
                2,
            ),
            (
                Edit {
                    functions: 1,
                    ..plain
                },
                1,
            ),
            // Two name a function by a number that now takes two bytes.
            (
                Edit {
                    functions: 200,
                    ..plain
                },
                3,
            ),
            // The one of the global that changes, and the one that names a
            // function: its record stands after the globals.
            (
                Edit {
                    globals: true,
                    ..plain
                },
                2,
            ),
            (Edit { slots: 5, ..plain }, 1),
            // The bytes of an operator name the memory.
            (Edit { pages: 5, ..plain }, EDITED),
            (
                Edit {
                    exported: true,
                    ..plain
                },
                EDITED,
            ),
        ];
        let (engine, salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let build = |packs: &MemoryStore, edit| {
            let wasm = edited(edit);
            let (image, stats) = precompile_with(packs, &engine, salt, b"a", &wasm, 1);
            (image.expect("the module compiles"), stats)
        };
        for (from, _) in edits {
            for (to, translated) in edits {
                let packs = MemoryStore::default();
                build(&packs, from);
                let (image, stats) = build(&packs, to);
                let (cold, _) = build(&MemoryStore::default(), to);
                assert!(image == cold, "{from:?} -> {to:?}");
                if from == plain {
                    let count = EDITED + u64::from(to.functions);
                    assert_eq!(count - stats.known, translated, "{to:?}: {stats:?}");
                }
            }
        }
    }

    /// An hd program's edit gives the image of a cold compile, and its other
    /// functions are not translated.
    #[test]
    fn an_edited_hd_program_has_a_cold_compiles_code() {
        use hd_run_wasmtime::internals::code_cache::precompile_with;
        let (engine, salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let packs = MemoryStore::default();
        let source = include_str!("programs/code_cache.hd");
        let edit = source.replace(
            "    println(\"total",
            "    println(\"in all\")\n    println(\"total",
        );
        assert_ne!(source, edit);
        for (source, again) in [(source, false), (edit.as_str(), true), (source, true)] {
            let wasm = program_of(source);
            let (image, stats) = precompile_with(&packs, &engine, salt, b"a", &wasm, 1);
            let none = MemoryStore::default();
            let (cold, all) = precompile_with(&none, &engine, salt, b"a", &wasm, 1);
            assert!(image.expect("warm") == cold.expect("cold"));
            if again {
                assert!(stats.known * 2 > all.compiled, "{stats:?} of {all:?}");
            }
        }
    }

    /// A release image over the pack of artifact `a` (#2826): an edit
    /// recompiles the functions whose CLIF it changed, and the image is a
    /// cold compile's. Release does not inline (#2839), so a callee's edit
    /// leaves its caller's CLIF alone.
    #[test]
    fn a_release_rebuild_recompiles_only_the_changed_functions() {
        use hd_run_wasmtime::internals::code_cache::precompile_with;
        use hd_run_wasmtime::internals::precompiled::engine;
        let packs = MemoryStore::default();
        let build = |wasm: &[u8]| {
            let e = engine(1, true).expect("release engine");
            let (image, stats) = precompile_with(&packs, &e, salt(&e), b"a", wasm, 1);
            let cold = hd_run_wasmtime::precompile(wasm, 1, false).expect("cold precompile");
            assert!(
                image.expect("precompile") == cold,
                "a reused image is a cold compile's"
            );
            stats.compiled
        };
        let cold = build(&calls(10, 5));
        assert!(cold >= 3, "every function compiles cold: {cold}");
        assert_eq!(build(&calls(10, 5)), 0, "nothing changed");
        // A stale function's code would differ from the cold compile's,
        // which `build` refuses.
        let compiled = build(&calls(20, 5));
        assert_eq!(compiled, 1, "the callee alone");
        assert_eq!(build(&calls(20, 6)), 1, "one function changed");
        assert_eq!(packs.len(), 1, "one pack for the artifact");
    }

    #[test]
    fn another_engine_configuration_keeps_its_own_pack() {
        let packs = MemoryStore::default();
        let wasm = module(2);
        let (dev, dev_salt) = engine(hd_run_wasmtime::EngineConfig::default());
        let (release, release_salt) = engine(hd_run_wasmtime::EngineConfig::pipeline(
            hd_base::OptLevel::Optimized,
        ));
        assert_ne!(dev_salt, release_salt);
        compile_with(&packs, &dev, dev_salt, &wasm).0.expect("dev");
        compile_with(&packs, &release, release_salt, &wasm)
            .0
            .expect("release");
        assert_eq!(packs.len(), 2);
        let (_, stats) = compile_with(&packs, &dev, dev_salt, &wasm);
        assert_eq!(
            stats.compiled, 0,
            "the release pack left the dev pack alone"
        );
    }

    /// A folder keeps one image per stage: the next process of the same
    /// module finds it, and an edited module's, the one a compile without the
    /// folder makes, takes its place.
    #[test]
    fn a_folder_keeps_the_image_of_a_stages_last_module() {
        let dir = tempfile::tempdir().expect("a folder");
        let images = || {
            let mut files: Vec<_> = std::fs::read_dir(dir.path())
                .expect("the folder")
                .map(|entry| entry.expect("an entry").path())
                .filter(|path| path.extension().is_some_and(|e| e == "cwasm"))
                .collect();
            hd_base::SliceSort::sort_stable(&mut files[..]);
            files
        };
        let kept = |name, wasm: &[u8]| hd_run_wasmtime::kept_stage(dir.path(), name, wasm);
        let other = kept("page", &module(1)).expect("another stage's image");
        let first = kept("front", &module(3)).expect("an image");
        let made = std::fs::metadata(&first)
            .and_then(|m| m.modified())
            .expect("its time");
        assert_eq!(kept("front", &module(3)), Ok(first.clone()));
        let again = std::fs::metadata(&first)
            .and_then(|m| m.modified())
            .expect("its time");
        assert_eq!(made, again, "a kept image is not made again");

        let edited = kept("front", &module(4)).expect("the edited module's image");
        let mut left = [edited.clone(), other];
        hd_base::SliceSort::sort_stable(&mut left[..]);
        assert_eq!(images(), left);
        let cold = hd_run_wasmtime::precompile_stage(&module(4), 1, false).expect("precompile");
        let image = std::fs::read(&edited).expect("the image");
        assert!(image.starts_with(&cold), "the image is the cold one");
    }

    /// The one worker of a pool compiles under a lock while another task
    /// waits in its queue: running that one before the lock is free would
    /// hang, if it took the lock.
    #[test]
    fn a_worker_that_compiles_runs_no_other_task_meanwhile() {
        let lock = std::sync::Mutex::new(());
        let free = std::sync::OnceLock::new();
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build();
        pool.expect("a pool").scope(|scope| {
            let _held = lock.lock().expect("the lock");
            scope.spawn(|_| {
                free.set(lock.try_lock().is_ok()).expect("one task");
            });
            // Long enough that a worker which looks for work finds some.
            let wait = std::time::Duration::from_millis(100);
            with_compiler_pool(2, || {
                std::thread::sleep(wait);
                Ok(())
            })
            .expect("no compile fails");
        });
        assert_eq!(free.get(), Some(&true));
    }
}

/// The Windows ownership rule (`code_cache/acl.rs`, #2569) over SIDs and
/// ACLs laid out by hand, so it runs on every platform.
mod acl {
    use hd_run_wasmtime::internals::code_cache::acl::{dacl, owned_alone};

    /// `FILE_ALL_ACCESS`.
    const FULL: u32 = 0x001F_01FF;
    /// `FILE_GENERIC_READ`.
    const READ: u32 = 0x0012_0089;
    /// Read and execute, file-specific and generic: all another trustee
    /// may hold.
    const READ_EXECUTE: u32 = 0x0012_00A9 | 0xA000_0000;

    fn le16(n: usize) -> [u8; 2] {
        u16::try_from(n)
            .expect("ruled out: test ACLs are short")
            .to_le_bytes()
    }

    /// `S-1-<authority>-<subs>`.
    fn sid(authority: u8, subs: &[u32]) -> Vec<u8> {
        let mut sid = vec![1, le16(subs.len())[0], 0, 0, 0, 0, 0, authority];
        sid.extend(subs.iter().flat_map(|s| s.to_le_bytes()));
        sid
    }

    /// An ACL of `(type, flags, mask, trustee)` ACEs.
    fn acl(aces: &[(u8, u8, u32, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for &(kind, flags, mask, trustee) in aces {
            body.extend([kind, flags].into_iter().chain(le16(8 + trustee.len())));
            body.extend(
                mask.to_le_bytes()
                    .into_iter()
                    .chain(trustee.iter().copied()),
            );
        }
        let mut acl = vec![2, 0];
        acl.extend(le16(8 + body.len()).into_iter().chain(le16(aces.len())));
        acl.extend([0, 0].into_iter().chain(body));
        acl
    }

    fn me() -> Vec<u8> {
        sid(5, &[21, 7, 8, 9, 1001])
    }

    /// Everyone, Users, Authenticated Users and another user.
    fn others() -> [Vec<u8>; 4] {
        let other_user = sid(5, &[21, 7, 8, 9, 1002]);
        [sid(1, &[0]), sid(5, &[32, 545]), sid(5, &[11]), other_user]
    }

    #[test]
    fn an_owner_only_dacl_is_the_users_alone() {
        let me = me();
        for (inherit, flags) in [(false, 0), (true, 0x3)] {
            let made = dacl(&me, inherit).expect("dacl");
            assert_eq!(made, acl(&[(0, flags, FULL, &me)]), "the Win32 layout");
            assert!(owned_alone(&me, Some(&made), &me));
        }
        // Others may read, and a deny ACE only takes rights away.
        for other in others() {
            let aces = [
                (0, 0, FULL, &me[..]),
                (0, 0, READ, &other),
                (1, 0, FULL, &other),
            ];
            assert!(owned_alone(&me, Some(&acl(&aces)), &me));
        }
    }

    #[test]
    fn another_owner_is_refused() {
        let me = me();
        let made = dacl(&me, false).expect("dacl");
        for other in others() {
            assert!(!owned_alone(&other, Some(&made), &me));
        }
    }

    /// Everyone, Users, Authenticated Users or another user holding any
    /// right beyond reading: write or append data, delete, change the
    /// DACL or owner, generic write or all.
    #[test]
    fn a_right_to_change_it_for_another_trustee_is_refused() {
        let me = me();
        let rights = (0..32).map(|bit| 1u32 << bit);
        for right in rights.filter(|right| right & READ_EXECUTE == 0) {
            for other in others() {
                // On the object, and inherited only by what is made in it.
                for flags in [0, 0x3, 0xB] {
                    let aces = [(0, 0, FULL, &me[..]), (0, flags, READ | right, &other)];
                    let refused = !owned_alone(&me, Some(&acl(&aces)), &me);
                    assert!(refused, "{other:?} {right:#x} {flags:#x}");
                }
            }
        }
    }

    #[test]
    fn a_missing_dacl_or_an_unread_ace_type_is_refused() {
        let me = me();
        assert!(!owned_alone(&me, None, &me), "a null DACL grants all");
        // Object, callback and callback-object allowed ACEs, even the user's.
        for kind in [5, 9, 11] {
            assert!(!owned_alone(&me, Some(&acl(&[(kind, 0, FULL, &me)])), &me));
        }
    }

    #[test]
    fn truncated_bytes_are_refused() {
        let me = me();
        let made = dacl(&me, true).expect("dacl");
        for len in 0..made.len() {
            assert!(
                !owned_alone(&me, Some(&made[..len]), &me),
                "ACL cut at {len}"
            );
        }
        for len in 0..me.len() {
            assert!(
                !owned_alone(&me[..len], Some(&made), &me),
                "owner cut at {len}"
            );
        }
        // An ACE whose size is shorter than its own header.
        let mut short = made;
        short[10] = 4;
        assert!(!owned_alone(&me, Some(&short), &me));
    }
}

/// The Win32 side on a real directory (#2569).
#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::path::Path;

    use hd_run_wasmtime::internals::code_cache::windows::{
        create_private, owned_alone, private_dir, user,
    };

    /// Grants Everyone write on `path` with `icacls`.
    fn grant_everyone(path: &Path, grant: &str) {
        let mut icacls = std::process::Command::new("icacls");
        icacls.arg(path).args(["/grant", grant]);
        assert!(
            icacls.status().is_ok_and(|s| s.success()),
            "{}",
            path.display()
        );
    }

    #[test]
    fn a_directory_or_entry_everyone_can_write_is_refused() -> std::io::Result<()> {
        let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
        let me = user().expect("the token's user");
        let dir = root.path().join("clpack");
        assert!(private_dir(&dir, &me), "a new directory is made private");
        assert!(private_dir(&dir, &me), "an existing private one is used");
        let entry = dir.join("entry");
        drop(create_private(&entry, &me)?);
        assert!(owned_alone(&File::open(&entry)?, &me));
        grant_everyone(&entry, "*S-1-1-0:(W)");
        assert!(!owned_alone(&File::open(&entry)?, &me), "Everyone writes");
        grant_everyone(&dir, "*S-1-1-0:(OI)(CI)(W)");
        assert!(!private_dir(&dir, &me), "Everyone writes in it");
        Ok(())
    }
}
