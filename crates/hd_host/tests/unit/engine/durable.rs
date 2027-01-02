//! The import boundary's interception point (`host/boundary.rs`): every
//! import a run defines reaches a wrapping durable engine before any
//! provider runs, and a durable run's engine (`journaled.rs`) refuses a
//! thread outside a step before it starts. Packages: `package_tests.rs`; C providers:
//! `c_pointers.rs`.

use std::sync::{Arc, Mutex};

use hd_base::wire::{Reader, Writer};
use hd_host::internals::Shared;
use hd_host::{EngineConfig, HostIo, RunOptions, RuntimeProfile, Wrapped};
use hd_run::durable::{Pipe, Probe, Stage, op, tag};
use hd_run::{Grants, HostSetup, Limits, Outcome};
use wasm_encoder::{
    CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection, ImportSection,
    Instruction as I, MemorySection, MemoryType, Module as Wasm, TypeSection, ValType,
};

use super::journaled::{Kind, Run};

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

type SeenCall = (String, String, u8, Option<u32>);

/// Each call the stage saw, served with no result and no bytes, so no
/// provider runs.
#[derive(Default)]
struct Walk {
    sites: Vec<(String, String)>,
    seen: Arc<Mutex<Vec<SeenCall>>>,
}

impl Stage for Walk {
    fn ask(&mut self, job: Vec<u8>, _: &mut dyn Probe) -> std::io::Result<Vec<u8>> {
        let mut r = Reader::new(&job);
        match r.u8() {
            op::SITE => {
                let _in_step = r.u8();
                let (module, name) = (r.str().to_owned(), r.str().to_owned());
                let number = u32::try_from(self.sites.len()).unwrap();
                self.sites.push((module, name));
                let mut w = Writer::default();
                w.u32(number);
                w.u8(0);
                Ok(w.bytes)
            }
            op::BEFORE => {
                let (_wall, _mono, _step, _attempt, _polls) =
                    (r.u64(), r.u64(), r.u64(), r.u32(), r.u64());
                let site = usize::try_from(r.u32()).unwrap();
                let part = r.u8();
                let handle = matches!(part, tag::PART_FINISH | tag::PART_ABORT).then(|| r.u32());
                let (module, name) = self.sites[site].clone();
                self.seen.lock().unwrap().push((module, name, part, handle));
                Ok(vec![0, tag::BEFORE_SERVE])
            }
            op::REPAIRS => {
                let mut w = Writer::default();
                w.u8(0);
                w.u32(0);
                w.u32(0);
                w.u32(0);
                Ok(w.bytes)
            }
            op::END => Ok(vec![0]),
            op::WAKE | op::CANCELLED => Ok(Vec::new()),
            other => Err(std::io::Error::other(format!("unexpected op {other}"))),
        }
    }
}

/// Runs `wasm` wrapped in `engine`: its outcome and standard error.
fn run(wasm: &[u8], profile: RuntimeProfile, engine: &Wrapped) -> (Outcome, String) {
    let err = Shared::default();
    let io = HostIo {
        out: Box::new(Shared::default()),
        err: Box::new(err.clone()),
        input: None,
        process: false,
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
    let outcome =
        hd_host::run_wasm(EngineConfig::default(), wasm, &setup, io, &options).expect("the run");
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
        let imports = hd_host::internals::host::imports(profile);
        assert!(
            imports.len() > 100,
            "{profile:?}: {} imports",
            imports.len()
        );
        let seen_buf = Arc::new(Mutex::new(Vec::new()));
        let walk = Walk {
            sites: Vec::new(),
            seen: Arc::clone(&seen_buf),
        };
        let engine: Wrapped = Pipe::new(Box::new(walk)).into_shared();
        let (outcome, error) = run(&module(&imports, &[]), profile, &engine);
        assert_eq!(outcome, Outcome::Exit(0), "{profile:?}: {error}");
        let seen = std::mem::take(&mut *seen_buf.lock().unwrap());
        assert_eq!(seen.len(), imports.len(), "{profile:?}");
        for ((module, name, part, handle), (m, n)) in seen.iter().zip(&imports) {
            assert_eq!((module.as_str(), name.as_str()), (*m, n.as_str()));
            let expected = match (module.as_str(), name.rsplit_once('.')) {
                ("hd:rt", None) if name == "block" => (tag::PART_WAIT, None),
                ("hd:rt", None) if name == "abort" => (tag::PART_ABORT, Some(0)),
                (_, Some((_, "finish"))) => (tag::PART_FINISH, Some(0)),
                (_, Some((_, "start"))) => (tag::PART_START, None),
                _ => (tag::PART_CALL, None),
            };
            assert_eq!((*part, *handle), expected, "{module} {name}");
        }
    }
}

#[test]
fn a_thread_outside_a_step_ends_the_run_before_it_starts() {
    let tier1 = Run::fresh(usize::MAX, false);
    let imports = [("hd:rt", "thread_spawn".to_owned())];
    let wasm = module(&imports, &[ValType::I32]);
    let (outcome, error) = run(&wasm, RuntimeProfile::Default, &tier1.engine);
    assert!(matches!(outcome, Outcome::Panic { .. }));
    let message = "a durable run cannot start a thread outside a step (`hd:rt` `thread_spawn`)";
    assert!(
        error.starts_with(&format!("panic: durable-unsupported: {message}")),
        "{error}"
    );
    // No intent: the call never reached its provider. The end is the
    // panic.
    let rows = tier1.journal().rows();
    let [_, end] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(end.kind, Some(Kind::End));
    let said = format!("durable-unsupported: {message}");
    assert_eq!(end.bytes, said.as_bytes());
}

#[test]
fn a_recorded_std_call_is_an_intent_and_its_reply_before_the_guest_sees_it() {
    let tier1 = Run::fresh(usize::MAX, false);
    let imports = [("hd:rt", "hash_seed".to_owned())];
    let wasm = module(&imports, &[ValType::I64]);
    let (outcome, error) = run(&wasm, RuntimeProfile::Default, &tier1.engine);
    assert_eq!(outcome, Outcome::Exit(0), "{error}");
    let rows = tier1.journal().rows();
    let [_, intent, result, end] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    // The request is the 8 zero parameters.
    assert_eq!(intent.kind, Some(Kind::Intent));
    assert_eq!(
        (intent.bytes.as_slice(), &intent.probes),
        (&[0; PARAMS][..], &None)
    );
    assert_eq!(
        (intent.module.as_str(), intent.name.as_str()),
        ("hd:rt", "hash_seed")
    );
    // The reply is the seed the host drew, and no bytes.
    assert_eq!((result.kind, result.op), (Some(Kind::Result), 1));
    let mut at = 0;
    hd_base::leb::get(&result.bytes, &mut at, 64).expect("the seed");
    assert_eq!(at, result.bytes.len());
    assert_eq!(
        (end.kind, end.bytes.as_slice()),
        (Some(Kind::End), &[0][..])
    );
}
