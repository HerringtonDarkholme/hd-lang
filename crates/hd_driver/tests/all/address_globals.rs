//! The link gives the program's bindings their addresses in instance order
//! (`hd_wasm::address_globals`), from what each body's own job found of it
//! (`selfhost/src/own/pointer/found.hd`), so the slots do not depend on the
//! thread count (#3342).

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::{Executor, Goal, Host, Output, build};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

/// `n` bindings, each written and read by a function of its own, which
/// pushes to a list binding every function shares.
fn program(n: usize) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "let mut log: List[i32] = []");
    for i in 0..n {
        let _ = writeln!(s, "let total{i}: i32 = 0");
    }
    for i in 0..n {
        let _ = writeln!(s, "fn bump{i}() -> void:");
        let _ = writeln!(s, "    total{i} = total{i} + 1");
        let _ = writeln!(s, "    log.push(total{i})");
    }
    let _ = writeln!(s, "pub fn main() -> void $ Console:");
    for i in 0..n {
        let _ = writeln!(s, "    bump{i}()");
    }
    let _ = writeln!(s, "    println(log.len())");
    s
}

fn built(n: usize, executor: Executor) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", &program(n));
    let store = MemoryStore::default();
    let host = Host {
        executor,
        ..hd_testkit::serial_host(&src, &store)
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

/// One thread and four give the same module.
#[test]
fn the_bindings_addresses_do_not_depend_on_the_thread_count() {
    let one = built(64, Executor::Serial(SerialOrder::Priority));
    let four = built(64, Executor::Pool(4));
    assert!(one.wasm.is_some());
    assert!(one.wasm == four.wasm, "the modules differ");
}
