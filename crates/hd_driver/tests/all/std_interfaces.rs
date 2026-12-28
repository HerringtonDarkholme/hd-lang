//! Std as a program's dependency: its unit interfaces hold no poison, its checks
//! are of one host's effects, and a module of it that nothing uses costs nothing.

use hd_base::wire::Reader;
use hd_cache::MemoryStore;
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, Packages, build, build_packages};
use hd_project::MemorySources;

/// The tags of the types that `blob` names, whose tables start it
/// (`crates/hd_driver/src/tables.rs`).
fn type_tags(blob: &[u8]) -> Vec<u8> {
    let mut r = Reader::new(blob);
    for _ in 0..r.count() {
        r.u32();
        r.u8();
        r.blob();
    }
    for _ in 0..r.count() {
        r.blob();
    }
    let tag = |r: &mut Reader<'_>| {
        let tag = r.u8();
        (0..r.count()).for_each(|_| _ = r.u32());
        tag
    };
    let tags = (0..r.count()).map(|_| tag(&mut r)).collect();
    assert!(r.ok(), "the tables read");
    tags
}

#[test]
fn std_interfaces_hold_no_poison_type() {
    const POISON: u8 = 2;
    let mut sources = MemorySources::default();
    sources.insert("main.hd", include_str!("programs/std_interfaces/hello.hd"));
    // An empty store: the build makes every interface that the program reaches.
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let entry = "main".to_owned();
    let out = build(&host, "app", &Goal::Program { entry });
    let of_std = || out.ifaces.iter().filter(|f| f.0.starts_with("std"));
    assert!(of_std().any(|(_, blob)| type_tags(blob).len() > 10));
    for (unit, blob) in of_std() {
        assert!(!type_tags(blob).contains(&POISON), "{unit}");
    }
}

/// The effects that a host provides are part of the key of each check. No command
/// chooses them, only a program that builds packages. That programs under one
/// profile share std's checks is `host_imports.hd` of `hd_command`.
#[test]
fn stds_check_entries_are_of_one_profile() {
    let keys = |profile: Option<Vec<String>>| -> Vec<_> {
        let mut sources = MemorySources::default();
        sources.insert("main.hd", include_str!("programs/std_interfaces/one.hd"));
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let packages = Packages {
            profile,
            ..Packages::default()
        };
        let goal = Goal::Program {
            entry: "main".to_owned(),
        };
        let out = build_packages(&host, "app", &packages, &goal);
        let keys = out.counters.check_keys.into_iter();
        keys.filter(|(m, _)| m.starts_with("std")).collect()
    };
    let every = keys(None);
    assert!(!every.is_empty());
    assert_ne!(every, keys(Some(vec!["std.console.Console".to_owned()])));
}

/// Unused std files are not implicit interface/body roots (#2363).
/// Count actual work at tenfold width and depth20, not elapsed time.
#[test]
fn unreachable_std_growth_does_not_expand_parsing_or_checking() {
    let mut before = None;
    for (width, depth) in [(100, 2), (1000, 20)] {
        let mut sources = hd_testkit::std_sources();
        sources.insert(
            "conformance/probe.hd",
            include_str!("programs/std_interfaces/hello.hd"),
        );
        for item in 0..width {
            let mut path = format!("unrelated_{item}");
            for _ in 1..depth {
                path.push_str("/nested");
            }
            path.push_str("/leaf.hd");
            sources.insert(&path, include_str!("programs/std_interfaces/one.hd"));
        }
        let store = MemoryStore::default();
        let host = Host {
            executor: Executor::Serial(SerialOrder::Shuffled(7)),
            ..hd_testkit::serial_host(&sources, &store)
        };
        let out = build_packages(
            &host,
            "std",
            &Packages::default(),
            &Goal::Program {
                entry: "conformance.probe".to_owned(),
            },
        );
        assert!(out.diags.is_empty(), "{}", out.render());
        assert!(out.wasm.is_some(), "std-root probe links");
        assert!(
            out.counters
                .parsed
                .iter()
                .all(|m| !m.starts_with("std.unrelated_"))
        );
        let work = (
            out.counters.parsed.len(),
            out.counters.ifaces_built.len(),
            out.counters.modules_checked.len(),
            out.counters.parts_computed["HeaderCheck"],
        );
        if let Some(before) = before {
            assert_eq!(work, before, "width{width}/depth{depth}");
        } else {
            before = Some(work);
        }
    }
}
