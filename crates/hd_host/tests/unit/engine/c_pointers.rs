//! A C provider's pointer arguments are aligned for their number type
//! (`module.host.package.c-aligned`): a `&mut i64` or a `&List[f64]` at an
//! offset that is not a multiple of 8 fails the call with `host-contract`,
//! with the JavaScript glue's message, and no slot runs. A durable engine
//! sees a call's reference arguments as its request and its `&mut`
//! argument after the call as its reply, which a served reply writes back
//! (`host/boundary.rs`). The library is `c_pointers/lib.rs`, built inside
//! the test.

use std::sync::atomic::{AtomicI64, Ordering};

use hd_host::internals::Shared;
use hd_host::native::c::Library;
use hd_host::{EngineConfig, HostIo};
use hd_host_abi::c::{Method as CMethod, Num, Param, Ret, Table};
use hd_host_abi::schema::{Contract, Interface, Method, Value};
use hd_run::{Grants, HostSetup, Limits, Outcome};

use crate::guest::{Do, Guest, ValType};

const CELL: &str = "hd:pkg:cell";

fn contract() -> Contract {
    let method = |name: &str| Method {
        name: name.into(),
        member: name.into(),
        params: Vec::new(),
        result: Value::Int {
            bits: 32,
            signed: true,
        },
        suspends: false,
    };
    Contract {
        interfaces: vec![Interface {
            identity: hd_host_abi::schema::Identity {
                package: "example.org/sdk".into(),
                version: "1.0.0".into(),
                trait_path: "cell.Cell".into(),
            },
            module: CELL.into(),
            selectors: vec!["dep.sdk.cell.Cell".into()],
            handle: false,
            methods: vec![method("bump"), method("sum")],
        }],
    }
}

fn table() -> Table {
    let row = |name: &str, params| CMethod {
        name: name.into(),
        params,
        result: Ret::Num(Num::I32),
        suspends: false,
    };
    Table {
        module: CELL.into(),
        trait_name: "Cell".into(),
        handle: false,
        methods: vec![
            row(
                "bump",
                vec![(
                    "at".into(),
                    Param::Ref {
                        num: Num::I64,
                        mutable: true,
                    },
                )],
            ),
            row(
                "sum",
                vec![(
                    "xs".into(),
                    Param::List {
                        num: Num::F64,
                        mutable: false,
                    },
                )],
            ),
        ],
    }
}

/// A program importing `bump(&mut i64) -> i32` and `sum(&List[f64]) -> i32`, whose
/// `hd.init` runs `init`.
fn module(init: &[Do]) -> Vec<u8> {
    let (one, address) = (&[ValType::I32], ValType::I64);
    Guest {
        imports: &[
            (CELL, "bump", &[address], one),
            (CELL, "sum", &[address, address], one),
        ],
        init,
        sections: &[
            (hd_host_abi::schema::SECTION, contract().encode()),
            (hd_host_abi::c::SECTION, hd_host_abi::c::encode(&[table()])),
        ],
        ..Guest::default()
    }
    .file()
}

/// The library, built into the test's own folder `folder`, so each test
/// counts its own calls, and the test's own handle on it, held across the
/// runs so its counter survives them on Windows.
#[allow(unsafe_code)]
fn library(folder: &str) -> (libloading::Library, Library) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(folder);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("library folder");
    let hash: Vec<String> = table().hash().iter().map(|b| format!("{b:#04x}")).collect();
    let source =
        include_str!("c_pointers/lib.rs").replace("__HASH__", &format!("[{}]", hash.join(", ")));
    std::fs::write(dir.join("lib.rs"), source).expect("library source");
    let file = dir.join(if cfg!(windows) {
        "hd_cell.dll"
    } else if cfg!(target_vendor = "apple") {
        "libhd_cell.dylib"
    } else {
        "libhd_cell.so"
    });
    hd_testkit::cdylib::build(&dir.join("lib.rs"), &file);
    // SAFETY: the test's own library, whose loading runs no initializer.
    let held = unsafe { libloading::Library::new(&file) }.expect("the library");
    let library = Library {
        module: CELL.into(),
        path: file,
        name: "hd_cell".into(),
        package: "sdk".into(),
        triple: "test".into(),
    };
    (held, library)
}

/// How many slot calls the library ran.
#[allow(unsafe_code)]
fn calls(held: &libloading::Library) -> u32 {
    // SAFETY: the test's own library; `calls` takes nothing.
    unsafe {
        let calls = held
            .get::<unsafe extern "C" fn() -> u32>(b"calls")
            .expect("calls");
        calls()
    }
}

/// Runs `init` with the library bound: its outcome and standard error.
#[allow(unsafe_code)]
fn run(library: &Library, init: &[Do]) -> (Outcome, String) {
    let err = Shared::default();
    let io = HostIo {
        out: Box::new(Shared::default()),
        err: Box::new(err.clone()),
        input: None,
        process: false,
    };
    let setup = HostSetup {
        grants: Grants::with_consent(
            [("dep.sdk.cell.Cell".to_owned(), true)]
                .into_iter()
                .collect(),
        ),
        limits: Limits::default(),
        args: vec![],
        program: "c-pointers".into(),
    };
    let wasm = module(init);
    let options = hd_host::RunOptions {
        c: std::slice::from_ref(library),
        ..Default::default()
    };
    let outcome =
        hd_host::run_wasm(EngineConfig::default(), &wasm, &setup, io, &options).expect("the run");
    (outcome, String::from_utf8(err.take()).unwrap())
}

#[test]
fn a_misaligned_pointer_argument_fails_the_call_and_runs_no_slot() {
    let (held, library) = library("c-pointers");
    let message = "panic: host-contract: package host: misaligned C pointer argument";
    // Numbers of the program, and addresses 4 past a multiple of 8.
    let numbers = Box::leak(Box::new([0i64; 4]));
    let at = numbers.as_mut_ptr() as usize;
    let cases: [(&str, &[Do]); 2] = [
        ("&mut i64", &[Do::At(at + 4), Do::Call(0), Do::Drop]),
        (
            "&List[f64]",
            &[Do::At(at + 12), Do::At(1), Do::Call(1), Do::Drop],
        ),
    ];
    for (case, body) in cases {
        let (outcome, error) = run(&library, body);
        assert!(matches!(outcome, Outcome::Panic { .. }), "{case}: {error}");
        assert!(error.starts_with(message), "{case}: {error}");
    }
    assert_eq!(calls(&held), 0, "no slot ran");
    // The same calls at multiples of 8 reach the slots.
    let (outcome, error) = run(
        &library,
        &[
            Do::At(at + 8),
            Do::Call(0),
            Do::Drop,
            Do::At(at + 16),
            Do::At(1),
            Do::Call(1),
            Do::Drop,
        ],
    );
    assert_eq!(outcome, Outcome::Exit(0), "{error}");
    assert_eq!(calls(&held), 2);
}

/// A stand-in for replay: each call's request and reply as the first run
/// made them, then served to a second run while its requests match.
#[derive(Default)]
struct ReplayState {
    sites: Vec<String>,
    record: Vec<(Vec<u8>, Vec<u8>)>,
    serving: Option<usize>,
    diverged: bool,
}

struct Replay(std::sync::Arc<std::sync::Mutex<ReplayState>>);

impl hd_run::durable::Stage for Replay {
    fn ask(
        &mut self,
        job: Vec<u8>,
        _: &mut dyn hd_run::durable::Probe,
    ) -> std::io::Result<Vec<u8>> {
        use hd_base::wire::{Reader, Writer};
        use hd_run::durable::{op, tag};
        let mut state = self.0.lock().unwrap();
        let mut r = Reader::new(&job);
        match r.u8() {
            op::SITE => {
                let _in_step = r.u8();
                let _module = r.str();
                let name = r.str().to_owned();
                let number = u32::try_from(state.sites.len()).unwrap();
                state.sites.push(name);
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
                if matches!(part, tag::PART_FINISH | tag::PART_ABORT) {
                    let _handle = r.u32();
                }
                let req = r.rest();
                let mut w = Writer::default();
                w.u8(0); // not replaying
                let Some(next) = state.serving.as_mut() else {
                    state.record.push((req.to_vec(), Vec::new()));
                    w.u8(tag::BEFORE_DISPATCH);
                    w.u64(0);
                    return Ok(w.bytes);
                };
                let idx = *next;
                *next += 1;
                let (request, reply) = &state.record[idx];
                if request.as_slice() != req {
                    state.diverged = true;
                    w.u8(tag::BEFORE_REFUSE);
                    w.str(&format!("diverged at `{}`", state.sites[site]));
                    return Ok(w.bytes);
                }
                w.u8(tag::BEFORE_SERVE);
                w.bytes.extend_from_slice(reply);
                Ok(w.bytes)
            }
            op::AFTER => {
                let (_step, _attempt, _polls, _site) = (r.u64(), r.u32(), r.u64(), r.u32());
                let part = r.u8();
                if matches!(part, tag::PART_FINISH | tag::PART_ABORT) {
                    let _handle = r.u32();
                }
                let _ticket = r.u64();
                state.record.last_mut().expect("a recorded call").1 = r.rest().to_vec();
                Ok(Vec::new())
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

/// Runs `init` with the library bound, wrapped in `engine`.
fn run_wrapped(library: &Library, init: &[Do], engine: &hd_host::Wrapped) -> (Outcome, String) {
    let err = Shared::default();
    let io = HostIo {
        out: Box::new(Shared::default()),
        err: Box::new(err.clone()),
        input: None,
        process: false,
    };
    let setup = HostSetup {
        grants: Grants::with_consent(
            [("dep.sdk.cell.Cell".to_owned(), true)]
                .into_iter()
                .collect(),
        ),
        limits: Limits::default(),
        args: vec![],
        program: "c-pointers".into(),
    };
    let options = hd_host::RunOptions {
        c: std::slice::from_ref(library),
        engine: Some(engine),
        ..Default::default()
    };
    let outcome = hd_host::run_wasm(EngineConfig::default(), &module(init), &setup, io, &options)
        .expect("the run");
    (outcome, String::from_utf8(err.take()).unwrap())
}

/// `bump` of the number at `at`, then `sum` of it, which reads what `bump` left.
fn bump_then_sum(at: usize) -> [Do; 7] {
    [
        Do::At(at),
        Do::Call(0),
        Do::Drop,
        Do::At(at),
        Do::At(1),
        Do::Call(1),
        Do::Drop,
    ]
}

#[test]
fn a_c_calls_references_are_its_request_and_its_out_buffer_its_reply() {
    let (held, library) = library("c-pointers-durable");
    let cell = Box::leak(Box::new(AtomicI64::new(0)));
    let run = |value: i64, engine: &hd_host::Wrapped| {
        cell.store(value, Ordering::SeqCst);
        run_wrapped(&library, &bump_then_sum(cell.as_ptr() as usize), engine)
    };
    let replay = std::sync::Arc::new(std::sync::Mutex::new(ReplayState::default()));
    let engine: hd_host::Wrapped =
        hd_run::durable::Pipe::new(Box::new(Replay(std::sync::Arc::clone(&replay)))).into_shared();
    let (outcome, error) = run(41, &engine);
    assert_eq!(outcome, Outcome::Exit(0), "{error}");
    assert_eq!(calls(&held), 2);
    let bytes = |v: i64| v.to_le_bytes().to_vec();
    {
        let replay = replay.lock().unwrap();
        // `bump`: 0 for the address, which another run has elsewhere, then the
        // `&mut i64`'s bytes before the call; its reply is the result 0, then
        // the bytes after it.
        assert_eq!(replay.record[0].0, [vec![0], bytes(41)].concat());
        assert_eq!(replay.record[0].1, [vec![0], bytes(42)].concat());
        // `sum`: 0 and the count, then the list's bytes.
        assert_eq!(replay.record[1].0, [vec![0, 1], bytes(42)].concat());
    }
    // Served, `bump` writes 42 back without its slot running: `sum`'s
    // request reads it.
    replay.lock().unwrap().serving = Some(0);
    let (outcome, error) = run(41, &engine);
    assert_eq!(outcome, Outcome::Exit(0), "{error}");
    assert_eq!(calls(&held), 2, "no slot ran");
    assert!(!replay.lock().unwrap().diverged);
    // A changed in-buffer is another request.
    replay.lock().unwrap().serving = Some(0);
    let (outcome, error) = run(40, &engine);
    assert!(matches!(outcome, Outcome::Panic { .. }));
    assert!(
        error.starts_with("panic: durable-unsupported: diverged at `bump`"),
        "{error}"
    );
    assert!(replay.lock().unwrap().diverged);
    assert_eq!(calls(&held), 2, "no slot ran");
}
