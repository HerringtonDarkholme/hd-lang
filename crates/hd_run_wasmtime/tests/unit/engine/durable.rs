//! The import boundary's interception point (`host/boundary.rs`): every
//! import a run defines reaches a wrapping durable engine before any
//! provider runs, and tier 1's engine refuses a thread outside a step
//! before it starts. Packages: `package_tests.rs`; C providers:
//! `c_pointers.rs`.

use std::sync::{Arc, Mutex};

use hd_run::durable::{self, Before, Call, End, Engine, Event, Part, Ticket, Tier1, Writer};
use hd_run::{Grants, HostSetup, Limits, Outcome};
use hd_run_wasmtime::internals::Shared;
use hd_run_wasmtime::{EngineConfig, HostIo, RunOptions, RuntimeProfile, Wrapped};
use wasm_encoder::{
    CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection, ImportSection,
    Instruction as I, MemorySection, MemoryType, Module as Wasm, TypeSection, ValType,
};

/// Parameters every import of the walk takes: more than any import reads.
const PARAMS: usize = 8;

/// A module importing each of `imports` as a function of `PARAMS` `i32`s
/// and `results`, whose `hd.init` calls each once with zeros.
fn module(imports: &[(&str, String)], results: &[ValType]) -> Vec<u8> {
    let mut types = TypeSection::new();
    types
        .ty()
        .function(vec![ValType::I32; PARAMS], results.iter().copied());
    types.ty().function([], []);
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut section = ImportSection::new();
    for (module, name) in imports {
        section.import(module, name, EntityType::Function(0));
    }
    let base = u32::try_from(imports.len()).unwrap();
    let mut functions = FunctionSection::new();
    functions.function(1).function(2);
    let mut memory = MemorySection::new();
    memory.memory(MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = ExportSection::new();
    exports.export("hd.x", ExportKind::Memory, 0);
    exports.export("hd.heap", ExportKind::Memory, 0);
    exports.export("hd.init", ExportKind::Func, base);
    exports.export("hd.poll", ExportKind::Func, base + 1);
    let mut init = Function::new([]);
    for i in 0..base {
        for _ in 0..PARAMS {
            init.instruction(&I::I32Const(0));
        }
        init.instruction(&I::Call(i));
        for _ in results {
            init.instruction(&I::Drop);
        }
    }
    init.instruction(&I::End);
    let mut poll = Function::new([]);
    poll.instruction(&I::I32Const(0)).instruction(&I::End);
    let mut code = CodeSection::new();
    code.function(&init).function(&poll);
    let mut wasm = Wasm::new();
    wasm.section(&types)
        .section(&section)
        .section(&functions)
        .section(&memory)
        .section(&exports)
        .section(&code);
    wasm.finish()
}

/// Each call the engine saw, served with no result and no bytes, so no
/// provider runs.
#[derive(Default)]
struct Walk {
    seen: Vec<(String, String, Part)>,
}

impl Engine for Walk {
    fn before(&mut self, call: &Call<'_>) -> std::io::Result<Before> {
        self.seen
            .push((call.module.to_owned(), call.name.to_owned(), call.part));
        Ok(Before::Serve(Vec::new()))
    }
    fn after(&mut self, _: &Call<'_>, _: Ticket, _: &[u8]) -> std::io::Result<()> {
        unreachable!("every call is served")
    }
    fn wake(&mut self, _: &[u32]) -> std::io::Result<()> {
        Ok(())
    }
    fn cancel(&mut self) -> std::io::Result<()> {
        Ok(())
    }
    fn poll(&mut self) {}
    fn end(&mut self, _: &End) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `wasm` wrapped in `engine`: its outcome and standard error.
fn run(wasm: &[u8], profile: RuntimeProfile, engine: &Wrapped) -> (Outcome, String) {
    let err = Shared::default();
    let io = HostIo {
        out: Box::new(Shared::default()),
        err: Box::new(err.clone()),
        input: None,
    };
    let setup = HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: vec![],
        program: "durable".into(),
    };
    let options = RunOptions {
        profile,
        engine: Some(engine),
        ..RunOptions::default()
    };
    let (outcome, _) =
        hd_run_wasmtime::run_wasm(EngineConfig::default(), wasm, &setup, io, &options)
            .expect("the run");
    (outcome, String::from_utf8(err.take()).unwrap())
}

#[test]
fn every_import_a_run_defines_reaches_the_engine_before_its_provider() {
    let profiles = [
        RuntimeProfile::Default,
        RuntimeProfile::MisbehavingHost,
        RuntimeProfile::RawCharacterHost,
        RuntimeProfile::SpecialFloatHost,
        RuntimeProfile::SerdeVault,
        RuntimeProfile::Tick,
        RuntimeProfile::PendingTick,
        RuntimeProfile::DisposedFile,
        RuntimeProfile::PendingGate,
    ];
    for profile in profiles {
        let imports = hd_run_wasmtime::internals::host::imports(profile);
        assert!(
            imports.len() > 100,
            "{profile:?}: {} imports",
            imports.len()
        );
        let walk = Arc::new(Mutex::new(Walk::default()));
        let engine: Wrapped = walk.clone();
        let (outcome, error) = run(&module(&imports, &[]), profile, &engine);
        assert_eq!(outcome, Outcome::Exit(0), "{profile:?}: {error}");
        let seen = std::mem::take(&mut walk.lock().unwrap().seen);
        assert_eq!(seen.len(), imports.len(), "{profile:?}");
        for ((module, name, part), (m, n)) in seen.iter().zip(&imports) {
            assert_eq!((module.as_str(), name.as_str()), (*m, n.as_str()));
            let expected = match (module.as_str(), name.rsplit_once('.')) {
                ("hd:rt", None) if name == "block" => Part::Wait,
                ("hd:rt", None) if name == "abort" => Part::Abort { handle: 0 },
                (_, Some((_, "finish"))) => Part::Finish { handle: 0 },
                (_, Some((_, "start"))) => Part::Start,
                _ => Part::Call,
            };
            assert_eq!(*part, expected, "{module} {name}");
        }
    }
}

const RUN: u128 = 7;

#[test]
fn a_thread_outside_a_step_ends_the_run_before_it_starts() {
    let tier1 = Arc::new(Mutex::new(Tier1::new(
        Writer::create(Vec::new(), RUN).unwrap(),
    )));
    let engine: Wrapped = tier1.clone();
    let imports = [("hd:rt", "thread_spawn".to_owned())];
    let wasm = module(&imports, &[ValType::I32]);
    let (outcome, error) = run(&wasm, RuntimeProfile::Default, &engine);
    assert_eq!(outcome, Outcome::Exit(3));
    let message = "a durable run cannot start a thread outside a step (`hd:rt` `thread_spawn`)";
    assert!(
        error.starts_with(&format!("panic: durable-unsupported: {message}")),
        "{error}"
    );
    // No intent: the call never reached its provider. The end is the
    // panic.
    let journal = durable::read(tier1.lock().unwrap().journal().sink(), RUN).unwrap();
    assert_eq!(
        journal.events()[1..],
        [Event::End(End::Panic(durable::Panic {
            category: "durable-unsupported".into(),
            message: message.into(),
        }))]
    );
}

#[test]
fn a_recorded_std_call_is_an_intent_and_its_reply_before_the_guest_sees_it() {
    let tier1 = Arc::new(Mutex::new(Tier1::new(
        Writer::create(Vec::new(), RUN).unwrap(),
    )));
    let engine: Wrapped = tier1.clone();
    let imports = [("hd:rt", "hash_seed".to_owned())];
    let wasm = module(&imports, &[ValType::I64]);
    let (outcome, error) = run(&wasm, RuntimeProfile::Default, &engine);
    assert_eq!(outcome, Outcome::Exit(0), "{error}");
    let journal = durable::read(tier1.lock().unwrap().journal().sink(), RUN).unwrap();
    let events = &journal.events()[1..];
    assert_eq!(events.len(), 3, "{events:?}");
    // The request is the 8 zero parameters.
    assert_eq!(
        events[0],
        Event::Intent {
            scope: durable::Scope::Main,
            import: 0,
            request: vec![0; PARAMS],
            probes: None,
        }
    );
    assert_eq!(journal.import(0), Some(("hd:rt", "hash_seed")));
    // The reply is the seed the host drew, and no bytes.
    let Event::Result { op, reply } = &events[1] else {
        panic!("{events:?}")
    };
    assert_eq!(op.0, 1);
    let mut at = 0;
    hd_base::leb::get(reply, &mut at, 64).expect("the seed");
    assert_eq!(at, reply.len());
    assert_eq!(events[2], Event::End(End::Exit(0)));
}
