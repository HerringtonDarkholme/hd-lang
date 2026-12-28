//! #2852: one package's path work in the trie's dedup index is the same
//! whatever another package holds. std's paths hash the same inputs, and
//! grow the same shards, beside a root package of 16 modules and one of
//! 64, though the root's paths number std's differently. Each
//! count is a run of its own, since the `hashes` counter is the process's.

use hd_base::{PathId, work};
use hd_driver::paths::{PathKind, PathTable};

/// The segments both root packages spell their modules and items with,
/// so the two runs intern the same symbols and differ only in paths.
const WORDS: [&str; 8] = ["io", "text", "list", "map", "time", "net", "fs", "task"];

fn hashes() -> u64 {
    work::totals()
        .into_iter()
        .find_map(|(name, count)| (name == "hashes").then_some(count))
        .unwrap_or_default()
}

/// A root package of `modules` two-segment modules, each with every word
/// as an item.
fn root(paths: &PathTable, modules: usize) {
    let package = paths.intern(PathId::NONE, PathKind::Package, "app");
    for i in 0..modules {
        let outer = paths.intern(package, PathKind::Module, WORDS[i % WORDS.len()]);
        let module = paths.intern(
            outer,
            PathKind::Module,
            WORDS[i / WORDS.len() % WORDS.len()],
        );
        for word in WORDS {
            paths.intern(module, PathKind::Item, word);
        }
    }
}

/// std's work, on a thread of its own so no read-through slot of the
/// root's work is warm: interning 40 modules of 50 items and members,
/// then finding each again. Its hash count, and the first item's ID.
fn std_work(paths: &PathTable) -> (u64, PathId) {
    std::thread::scope(|s| {
        s.spawn(|| {
            let before = hashes();
            let package = paths.intern(PathId::NONE, PathKind::Package, "std");
            let mut items = Vec::new();
            for m in 0..40 {
                let outer = paths.intern(package, PathKind::Module, WORDS[m % WORDS.len()]);
                let module = paths.intern(outer, PathKind::Module, &format!("m{m}"));
                for i in 0..50 {
                    let item = paths.intern(module, PathKind::Item, &format!("Item{i}"));
                    paths.intern(item, PathKind::Member, WORDS[i % WORDS.len()]);
                    items.push((module, format!("Item{i}"), item));
                }
            }
            for (module, name, item) in &items {
                assert_eq!(paths.find(*module, PathKind::Item, name), Some(*item));
            }
            (hashes() - before, items[0].2)
        })
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// The variable naming the root's module count in a child run.
const ROOT_MODULES: &str = "HD_TEST_ROOT_MODULES";

/// std's hash count and first item ID beside a root of `modules`
/// modules, in a run of its own, as two builds are: each numbers its
/// tables, and so its read-through slots, from the start.
fn std_work_in_a_run(modules: usize) -> Result<(u64, u32), String> {
    let out = std::env::current_exe()
        .and_then(|test| {
            std::process::Command::new(test)
                .args([
                    "package_index::std_path_work_hashes_the_same_inputs_beside_roots_of_two_sizes",
                    "--exact",
                    "--nocapture",
                ])
                .env(ROOT_MODULES, modules.to_string())
                .output()
        })
        .map_err(|error| format!("the run beside {modules} modules did not start: {error}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("std work: ")?.split_once(' '))
        .and_then(|(hashes, first)| Some((hashes.parse().ok()?, first.parse().ok()?)))
        .ok_or_else(|| {
            format!(
                "the run beside {modules} modules reported no count:\n{stdout}{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
}

#[test]
fn std_path_work_hashes_the_same_inputs_beside_roots_of_two_sizes() {
    if let Some(modules) = std::env::var(ROOT_MODULES)
        .ok()
        .and_then(|m| m.parse().ok())
    {
        work::start();
        let paths = PathTable::new();
        root(&paths, modules);
        let (hashes, first) = std_work(&paths);
        println!("std work: {hashes} {}", first.raw());
        return;
    }
    let (small, large) = (std_work_in_a_run(16), std_work_in_a_run(64));
    let hashes = |run: &Result<(u64, u32), String>| run.clone().map(|(hashes, _)| hashes);
    let first = |run: &Result<(u64, u32), String>| run.clone().map(|(_, first)| first);
    assert!(hashes(&small).is_ok_and(|n| n > 0), "{small:?}");
    // The larger root numbers std's paths later.
    assert_ne!(first(&small), first(&large));
    assert_eq!(
        hashes(&small),
        hashes(&large),
        "std's hashes beside a 16-module root and a 64-module root"
    );
}
