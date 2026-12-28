//! Std as a program's dependency: its unit interfaces hold no poison, blob bytes are equal across shuffled serial
//! orders, and a deep-hash edit reaches a dependent's key.

use std::collections::BTreeMap;

use hd_base::wire::Reader;
use hd_cache::{CacheStore, MemoryStore};
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, Output, Packages, build, build_packages};
use hd_project::MemorySources;

fn run_with(src: &MemorySources, store: &dyn CacheStore, order: SerialOrder) -> Output {
    let host = Host {
        executor: Executor::Serial(order),
        ..hd_testkit::serial_host(src, store)
    };
    build(
        &host,
        "app",
        &Goal::Program {
            entry: "main".into(),
        },
    )
}

/// The build of [`hello`] from an empty store, which makes every interface
/// of std that the program reaches: once for the tests that read them.
fn cold_hello() -> &'static Output {
    static OUT: std::sync::OnceLock<Output> = std::sync::OnceLock::new();
    OUT.get_or_init(|| run_with(&hello(), &MemoryStore::default(), SerialOrder::Priority))
}

fn hello() -> MemorySources {
    let mut s = MemorySources::default();
    s.insert("main.hd", include_str!("programs/std_interfaces/hello.hd"));
    s
}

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
    let out = cold_hello();
    let of_std = || out.ifaces.iter().filter(|f| f.0.starts_with("std"));
    assert!(of_std().any(|(_, blob)| type_tags(blob).len() > 10));
    for (unit, blob) in of_std() {
        assert!(!type_tags(blob).contains(&POISON), "{unit}");
    }
}

#[test]
fn blob_bytes_are_equal_across_shuffled_serial_orders() {
    let src = hello();
    let blobs = |order| -> BTreeMap<String, hd_driver::CacheSection> {
        run_with(&src, &MemoryStore::default(), order)
            .ifaces
            .into_iter()
            .collect()
    };
    let base: BTreeMap<_, _> = cold_hello().ifaces.iter().cloned().collect();
    assert!(!base.is_empty());
    for order in [
        SerialOrder::Fifo,
        SerialOrder::Shuffled(1),
        SerialOrder::Shuffled(7),
        SerialOrder::Shuffled(0x5eed),
    ] {
        assert_eq!(blobs(order), base, "{order:?}");
    }
}

#[test]
fn a_type_reached_only_through_a_signature_changes_the_dependents_key() {
    let types = |field: &str| format!("pub struct User:\n    pub name: {field}\n");
    let service = include_str!("programs/std_interfaces/service.hd");
    let main = include_str!("programs/std_interfaces/service_main.hd");
    let program = |field: &str| {
        let mut s = MemorySources::default();
        s.insert("main.hd", main);
        s.insert("service/load.hd", service);
        s.insert("user/types.hd", &types(field));
        crate::add_facades(&mut s);
        s
    };
    let store = hd_testkit::warm_std_store();
    let a = run_with(&program("i32"), &store, SerialOrder::Priority);
    assert!(a.diags.is_empty(), "{}", a.render());
    let b = run_with(&program("i64"), &store, SerialOrder::Priority);
    let deep = |o: &Output, f: &str| o.counters.deep_hashes.get(f).copied();
    assert_ne!(deep(&a, "app.user.types"), deep(&b, "app.user.types"));
    // `service` did not change, but its signature names `User`.
    assert_ne!(deep(&a, "app.service.load"), deep(&b, "app.service.load"));
    // `main` names neither `User` nor its unit.
    assert_ne!(
        a.counters.check_keys.get("app.main"),
        b.counters.check_keys.get("app.main")
    );
    assert!(
        b.counters
            .ifaces_built
            .contains(&"app.service.load".to_owned())
    );
    assert!(
        b.counters
            .ifaces_built
            .iter()
            .all(|m| !m.starts_with("std."))
    );
}

#[test]
fn every_program_shares_stds_check_entries_under_one_profile() {
    let run = |package: &str, profile: Option<Vec<String>>| {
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
        build_packages(&host, package, &packages, &goal)
    };
    let std_keys = |o: &Output| -> Vec<_> {
        let keys = o.counters.check_keys.iter();
        keys.filter(|(m, _)| m.starts_with("std"))
            .map(|(m, k)| (m.clone(), *k))
            .collect()
    };
    let a = run("app", None);
    let b = run("shop", None);
    let console = run("app", Some(vec!["std.console.Console".to_owned()]));
    assert!(!std_keys(&a).is_empty());
    assert_eq!(std_keys(&a), std_keys(&b));
    assert_ne!(
        a.counters.check_keys["app.main"],
        b.counters.check_keys["shop.main"]
    );
    assert_ne!(std_keys(&a), std_keys(&console));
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
