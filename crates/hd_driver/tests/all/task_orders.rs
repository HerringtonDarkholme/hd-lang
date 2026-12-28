//! What a build makes depends neither on the order of its tasks nor on that of
//! a hash table (`docs/compiler/scheduler.md` §6.5, `docs/compiler/data-structures.md`
//! §3.2): no command chooses either. That the number of threads does not matter is
//! `crates/hd_command/tests/command/tests/any_jobs.hd`, whose programs these are.

use std::collections::BTreeMap;

use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, Output, build};
use hd_project::MemorySources;

macro_rules! programs {
    ($folder:literal: $($path:literal),* $(,)?) => {
        &[$((
            $path,
            include_str!(concat!(
                "../../../hd_command/tests/command/programs/any_jobs/",
                $folder,
                $path
            )),
        )),*]
    };
}

type Files = &'static [(&'static str, &'static str)];

/// Generic, derived and row-polymorphic code.
const PROGRAM: Files = programs!["":
    "all.hd",
    "generics.hd",
    "records.hd",
    "rows.hd",
    "geo/mod.hd",
    "geo/keys.hd",
    "geo/records.hd",
    "geo/shapes.hd",
];

/// Two modules that ask one question and get two answers.
const ASKS: Files = programs!["universe/":
    "a/main.hd",
    "b/main.hd",
    "base/mod.hd",
    "base/defs.hd",
    "prod/mod.hd",
    "prod/defs.hd",
];

/// Every entry a build wrote.
type Entries = BTreeMap<(EntryKind, u128), Vec<u8>>;

/// Builds `files` over an empty store, so std's entries are among those it writes.
fn made(files: &[(&str, &str)], goal: &Goal, executor: Executor) -> (Output, Entries) {
    let mut sources = MemorySources::default();
    for (path, text) in files {
        sources.insert(path, text);
    }
    let store = MemoryStore::default();
    let host = Host {
        executor,
        ..hd_testkit::serial_host(&sources, &store)
    };
    let out = build(&host, "demo", goal);
    let entries = store
        .drain_new()
        .into_iter()
        .filter_map(|(kind, key)| Some(((kind, key.0), store.get(kind, &key)?.to_vec())))
        .collect();
    (out, entries)
}

/// Builds `files` in other orders of tasks, files and hash tables, and gives the
/// build that each equals.
fn in_every_order(files: Files, goal: &Goal) -> Output {
    let (first, entries) = made(files, goal, Executor::Serial(SerialOrder::Priority));
    let same = |out: &Output, other: &Entries, what: &str| {
        assert_eq!(out.render(), first.render(), "{what}");
        assert!(out.wasm == first.wasm, "{what}: another module");
        assert!(out.ifaces == first.ifaces, "{what}: another interface");
        let differs = |key: &&(EntryKind, u128)| other.get(key) != entries.get(key);
        let keys = entries.keys().chain(other.keys());
        assert_eq!(
            keys.filter(differs).collect::<Vec<_>>(),
            Vec::<&(EntryKind, u128)>::new(),
            "{what}"
        );
    };
    for order in [
        SerialOrder::Fifo,
        SerialOrder::Shuffled(1),
        SerialOrder::Shuffled(7),
        SerialOrder::Shuffled(0x5eed),
    ] {
        let (out, other) = made(files, goal, Executor::Serial(order));
        same(&out, &other, &format!("{order:?}"));
    }
    for seed in [1, 0x5eed] {
        hd_base::set_hash_seed(seed);
        let (out, other) = made(files, goal, Executor::Pool(2));
        hd_base::set_hash_seed(0);
        same(&out, &other, &format!("seed {seed}"));
    }
    // The order of the files is that in which types and traits get their rows.
    let flipped: Vec<_> = files.iter().rev().copied().collect();
    let (out, other) = made(&flipped, goal, Executor::Serial(SerialOrder::Shuffled(3)));
    same(&out, &other, "flipped files");
    first
}

#[test]
fn a_program_is_the_same_in_every_order() {
    let entry = "all".to_owned();
    let out = in_every_order(PROGRAM, &Goal::Program { entry });
    assert!(out.diags.is_empty(), "{}", out.render());
    assert!(out.wasm.is_some() && !out.ifaces.is_empty());
}

#[test]
fn a_report_is_the_same_in_every_order() {
    let out = in_every_order(ASKS, &Goal::Analyze);
    let text = out.render();
    assert!(
        text.contains("unknown-method") && text.contains("b/main.hd"),
        "{text}"
    );
    assert_eq!(out.diags.len(), 1, "{text}");
}
