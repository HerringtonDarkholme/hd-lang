//! The phase-1 exit program (the shared CLI exit fixture) through the driver:
//! std bodies reach emission, a second run is warm, and the Wasm is
//! byte-identical across the serial and pool executors. Its output on V8
//! is checked by `hd_command`'s `run` tests.

use std::path::Path;

use hd_cache::CacheStore;
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, Output, build};
use hd_project::MemorySources;

fn sources() -> MemorySources {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hd_command/tests/cases/samples/exit/main.hd");
    let mut s = MemorySources::default();
    s.insert(
        "main.hd",
        &std::fs::read_to_string(file).expect("exit sample"),
    );
    s
}

fn run(store: &dyn CacheStore, src: &MemorySources, executor: Executor) -> Output {
    let host = Host {
        executor,
        ..hd_testkit::serial_host(src, store)
    };
    let out = build(
        &host,
        "app",
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(out.diags.is_empty(), "{}", out.render());
    out
}

#[test]
fn exit_program_collects_std_and_runs_warm() {
    let src = sources();
    let store = hd_testkit::warm_std_store();
    let cold = run(&store, &src, Executor::Serial(SerialOrder::Priority));
    let wasm = cold.wasm.clone().expect("wasm");
    assert_eq!(&wasm[..4], b"\0asm");
    assert!(
        cold.counters.tir_decoded.iter().any(|m| m == "std.console"),
        "std's println body is decoded for collection: {:?}",
        cold.counters.tir_decoded
    );

    let again = run(&store, &src, Executor::Serial(SerialOrder::Priority));
    let c = &again.counters;
    assert!(
        c.modules_checked.is_empty(),
        "rechecked: {:?}",
        c.modules_checked
    );
    assert_eq!(c.hit("link"), 1);
    assert!(c.tir_decoded.is_empty());
    assert_eq!(again.wasm.as_deref(), Some(wasm.as_slice()));
}

#[test]
fn exit_program_bytes_match_across_executors() {
    let src = sources();
    let serial = run(
        &hd_testkit::warm_std_store(),
        &src,
        Executor::Serial(SerialOrder::Fifo),
    );
    let pool = run(&hd_testkit::warm_std_store(), &src, Executor::Pool(4));
    let lifo = run(
        &hd_testkit::warm_std_store(),
        &src,
        Executor::Serial(SerialOrder::Priority),
    );
    let w = serial.wasm.expect("serial wasm");
    assert_eq!(pool.wasm.as_deref(), Some(w.as_slice()));
    assert_eq!(lifo.wasm.as_deref(), Some(w.as_slice()));
}
