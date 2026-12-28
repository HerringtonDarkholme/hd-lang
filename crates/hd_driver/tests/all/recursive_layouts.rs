//! The stack of a pool's thread is the pool's, whoever asks for a build. What the
//! same types do in a program on any number of threads is `any_jobs.hd` of
//! `hd_command`.

use std::fmt::Write as _;

use hd_driver::{Executor, Goal, Host, build};
use hd_project::MemorySources;

/// One group of `n` struct types (a ring through `&`), a chain of `n`
/// struct types and a chain of `n` enums each held by value, and a `main` that
/// uses the first of each.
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
    main.push_str(include_str!(
        "../../../hd_command/tests/command/programs/any_jobs/chains.hd"
    ));
    main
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
