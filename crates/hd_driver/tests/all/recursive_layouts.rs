//! Large groups and long chains of recursive layouts (#120): their depth is
//! no native stack depth. Small ones are the stage cases of
//! `tests/cases/recursive-layouts/`.

use std::fmt::Write as _;
use std::path::Path;

use hd_testkit::Scratch;

use hd_cache::CacheStore;
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, build};
use hd_project::MemorySources;

/// Builds `main` as the entry module, the same bytes from the serial and
/// pool executors and from a warm cache (whose code entries decode their
/// recursion groups), and returns its standard output on V8.
fn output_of(name: &str, main: &str) -> String {
    let mut src = MemorySources::default();
    src.insert("main.hd", main);
    let wasm = |store: &dyn CacheStore, executor| {
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&src, store)
        };
        let out = build(
            &host,
            "app",
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(out.diags.is_empty(), "{name}: {}", out.render());
        (out.wasm.expect("wasm"), out.counters.emitted)
    };
    let store = hd_testkit::warm_std_store();
    let (serial, _) = wasm(&store, Executor::Serial(SerialOrder::Priority));
    let (pool, _) = wasm(&hd_testkit::warm_std_store(), Executor::Pool(4));
    assert_eq!(pool, serial, "{name}: pool bytes");
    let (again, emitted) = wasm(&store, Executor::Serial(SerialOrder::Priority));
    assert_eq!(emitted, 0, "{name}: re-emitted");
    assert_eq!(again, serial, "{name}: warm bytes");
    let path = Scratch::unmade(
        env!("CARGO_TARGET_TMPDIR"),
        &format!("recursive-{name}.wasm"),
    );
    std::fs::write(&path, &serial).expect("write wasm");
    let ran = hd_testkit::node::command()
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
        .arg(&path)
        .output()
        .expect("node");
    let _ = std::fs::remove_file(&path);
    assert!(
        ran.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    String::from_utf8(ran.stdout).expect("UTF-8")
}

/// One group of `n` struct types (a ring through `&`), a chain of `n`
/// struct types and a chain of `n` enums each held by value, and a `main`
/// that prints `2`, `4` and `1`.
fn long_chains(n: usize) -> String {
    let mut main = String::new();
    for i in 0..n {
        let ring = (i + 1) % n;
        // The chain's last type holds an `i32` where the others hold the next.
        let (chain, held) = if i + 1 < n {
            (format!("C{}", i + 1), format!("E{}", i + 1))
        } else {
            ("i32".to_owned(), "i32".to_owned())
        };
        writeln!(main, "struct R{i}:\n    v: i32\n    next: *R{ring}?\n").expect("write");
        writeln!(main, "struct C{i}:\n    v: i32\n    next: {chain}?\n").expect("write");
        writeln!(main, "enum E{i}:\n    Stop\n    Go(next: {held})\n").expect("write");
    }
    main.push_str(
        "\
fn around(r: R0) -> i32:
    match r.next:
        .Some(n) => n.v
        .None => 0

fn along(c: C0) -> i32:
    match c.next:
        .Some(n) => n.v
        .None => 0

fn tag(e: E0) -> i32:
    match e:
        .Stop => 0
        .Go(_n) => 1

pub fn main() -> void $ Console:
    println(around(R0 { v: +1, next: .Some(box(R1 { v: +2, next: .None })) }))
    println(along(C0 { v: +3, next: .Some(C1 { v: +4, next: .None }) }))
    println(tag(E0.Go(E1.Stop)))
",
    );
    main
}

#[test]
fn a_large_recursion_group_and_long_chains_of_types() {
    // Layout, encoding and link walk the types with loops, so their depth
    // is no native stack depth. A chain value is thousands of Wasm values,
    // more than an engine takes as a function's parameters, so it passes
    // through the shadow stack (`docs/compiler/wasm.md` §23.29).
    assert_eq!(output_of("long", &long_chains(1500)), "2\n4\n1\n");
}

/// #2423: a pool build runs its tasks on its own threads, each at the
/// bottom of a `hd_driver::sched::pool::WORKER_STACK` stack, wherever its caller
/// runs. Here the caller is a 64 KiB rayon worker, and the long chains'
/// build needs about 100 KiB: a run that stayed on a rayon caller, as
/// nested runs do, overflowed it.
#[test]
fn a_pool_build_from_a_small_rayon_worker_runs_on_the_pool_stacks()
-> Result<(), rayon::ThreadPoolBuildError> {
    let mut src = MemorySources::default();
    src.insert("main.hd", &long_chains(1500));
    let small = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .stack_size(64 << 10)
        .build()?;
    let out = small.install(|| {
        let store = hd_testkit::warm_std_store();
        let host = Host {
            executor: Executor::Pool(2),
            ..hd_testkit::serial_host(&src, &store)
        };
        build(
            &host,
            "app",
            &Goal::Program {
                entry: "main".into(),
            },
        )
    });
    assert!(out.diags.is_empty(), "{}", out.render());
    assert!(out.wasm.is_some());
    Ok(())
}
