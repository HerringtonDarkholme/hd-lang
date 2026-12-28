//! The phase-1 exit program (the shared CLI exit fixture) through the driver:
//! the Wasm is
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
