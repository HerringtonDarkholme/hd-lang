//! Slice 2's exit test (`f1c55020:future-work/compiler/build-order.md` §9) with std as a program's
//! dependency: std's unit interfaces build with no diagnostic, blobs
//! decode to equal interfaces, blob bytes are equal across shuffled serial
//! orders, and a deep-hash edit reaches a dependent's key.

use hd_base::SliceSort as _;
use std::collections::BTreeMap;
use std::sync::Arc;

use hd_base::Stage;
use hd_cache::{CacheStore, MemoryStore};
use hd_driver::{Executor, Goal, Host, Output, Packages, build, build_packages};
use hd_iface::{ItemData, Names, decode_items, encode_items};
use hd_intern::{PathTable, ShardedInterner};
use hd_project::MemorySources;
use hd_sched::SerialOrder;
use hd_types::InternPool;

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

/// A build of `src` for what it says of the program's own modules.
fn run(src: &MemorySources) -> Output {
    run_with(src, &hd_testkit::warm_std_store(), SerialOrder::Priority)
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

fn fresh<T>(f: impl FnOnce(&Names<'_>) -> T) -> T {
    let (pool, paths, syms) = (
        InternPool::new(),
        PathTable::new(),
        ShardedInterner::default(),
    );
    let known = hd_iface::KnownItems::new(&paths);
    f(&Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    })
}

#[test]
fn std_interfaces_build_with_no_diagnostic() {
    let out = cold_hello();
    assert!(out.diags.is_empty(), "{}", out.render());
    assert!(out.wasm.is_some(), "hello world links");
    for st in [Stage::UnitIface, Stage::HeaderCheck, Stage::Coherence] {
        let t = out.report.tally(st);
        assert_eq!(
            (t.not_implemented, t.blocked),
            (0, 0),
            "{}",
            out.report.render()
        );
    }
}

#[test]
fn the_prelude_modules_reexport_the_prelude_tables() {
    let sources = hd_testkit::std_sources();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(
        &host,
        "std",
        &Packages {
            check_roots: Some(vec![
                "prelude.hd".to_owned(),
                "prelude/testing.hd".to_owned(),
            ]),
            ..Packages::default()
        },
        &Goal::Analyze,
    );
    assert!(out.diags.is_empty(), "{}", out.render());
    fresh(|n| {
        let exports: Vec<_> = out
            .ifaces
            .iter()
            .flat_map(|(_, blob)| decode_items(n, blob).expect("decode").1)
            .collect();
        // Resolve every declared prelude path through its public export,
        // so facade moves and aliases preserve the canonical definition.
        // Cost: O(E log E + P log E), for exports E and prelude names P.
        let canonical: BTreeMap<_, _> = exports
            .iter()
            .map(|e| ((e.module.as_str(), n.text(e.name)), e.def))
            .collect();
        for (facade, table) in [
            ("std.prelude", hd_iface::PRELUDE),
            ("std.prelude.testing", hd_iface::known::TEST_PRELUDE),
        ] {
            let mut got: Vec<_> = exports
                .iter()
                .filter(|e| e.module == facade)
                .map(|e| (e.def, n.text(e.name).to_owned()))
                .collect();
            got.sort_stable_by(|left, right| left.1.cmp(&right.1));
            let mut want: Vec<_> = table
                .iter()
                .flat_map(|(module, names)| names.iter().map(|name| (*module, *name)))
                .map(|(module, name)| {
                    let def = canonical
                        .get(&(module, name))
                        .unwrap_or_else(|| panic!("missing public prelude export {module}.{name}"));
                    (*def, name.to_owned())
                })
                .collect();
            want.sort_stable_by(|left, right| left.1.cmp(&right.1));
            assert_eq!(got, want);
        }
    });
}

#[test]
fn std_interfaces_hold_no_poison_type() {
    let out = cold_hello();
    for (unit, blob) in out.ifaces.iter().filter(|f| f.0.starts_with("std")) {
        fresh(|n| {
            let (items, _) = decode_items(n, blob).expect("decode");
            // A real SCC can hold only inherent impls or namespace exports;
            // neither requires a public item export. Check its types directly.
            let mut bad = Vec::new();
            for it in &items {
                let mut tys: Vec<hd_types::Ty> = it
                    .generics
                    .iter()
                    .flat_map(|g| g.bounds.iter().copied().chain(g.default))
                    .collect();
                match &it.data {
                    ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => {
                        tys.extend(s.params.iter().map(|p| p.1));
                        tys.push(s.ret);
                        for g in &s.generics {
                            tys.extend(g.bounds.iter().copied().chain(g.default));
                        }
                    }
                    ItemData::Struct(fs, _) => tys.extend(fs.iter().map(|f| f.ty)),
                    ItemData::Enum {
                        shared, variants, ..
                    } => tys.extend(
                        shared
                            .iter()
                            .chain(variants.iter().flat_map(|v| &v.fields))
                            .map(|f| f.ty),
                    ),
                    ItemData::Trait(t) => tys.extend(t.supers.iter().copied()),
                    ItemData::Impl { self_ty, assoc, .. } => {
                        tys.push(*self_ty);
                        tys.extend(assoc.iter().map(|a| a.1));
                    }
                    ItemData::AssocType { .. } => {}
                    ItemData::Alias { body, .. }
                    | ItemData::Newtype(body, ..)
                    | ItemData::Binding(body) => tys.push(*body),
                    ItemData::Builtin(_) => {}
                }
                if tys.iter().any(|t| n.pool.has_poison(*t)) {
                    bad.push(format!("{} {:?}", n.path(it.def), it.data));
                }
            }
            assert!(
                bad.is_empty(),
                "{unit}: {} items with poison: {:#?}",
                bad.len(),
                &bad[..bad.len().min(10)]
            );
        });
    }
}

/// `annot.lifecycle.interface`: an item's lifecycle marks, and those of
/// its fields, variants and payload fields, are in its interface record.
/// The module's own line marks no item.
#[test]
fn lifecycle_marks_are_in_the_interface() {
    let mut src = MemorySources::default();
    src.insert("main.hd", include_str!("programs/std_interfaces/marks.hd"));
    let out = run(&src);
    assert!(out.diags.is_empty(), "{}", out.render());
    let (_, blob) = out
        .ifaces
        .iter()
        .find(|(unit, _)| !unit.starts_with("std"))
        .expect("the program's interface");
    let mut marks = fresh(|n| {
        let (items, _) = decode_items(n, blob).expect("decode");
        items
            .iter()
            .flat_map(|it| {
                it.marks.iter().map(|m| {
                    let mut path = vec![n.text(it.name).to_owned()];
                    path.extend(m.member.iter().map(|s| n.text(*s).to_owned()));
                    let message = m.message.map(|s| n.text(s).to_owned());
                    format!("{} {:?} {message:?}", path.join("."), m.kind)
                })
            })
            .collect::<Vec<_>>()
    });
    marks.sort_stable();
    assert_eq!(
        marks,
        [
            "Draft.legacy Experimental None",
            "LIMIT Experimental None",
            "Mode.Exact Deprecated Some(\"slow\")",
            "Mode.Exact.limit Experimental None",
            "Sketch Deprecated Some(\"renamed to `Draft`\")",
            "area Deprecated None",
            "begin Deprecated Some(\"use start\")",
            "words Experimental None",
        ]
    );
}

#[test]
fn blobs_decode_to_equal_interfaces() {
    let out = cold_hello();
    assert!(!out.ifaces.is_empty());
    for (unit, blob) in &out.ifaces {
        let again = fresh(|n| {
            let (items, exports) = decode_items(n, blob).expect("decode");
            let (items2, exports2) = decode_items(n, blob).expect("decode twice");
            assert_eq!((&items, &exports), (&items2, &exports2), "{unit}");
            encode_items(n, &items, &exports, &[]).expect("encode")
        });
        assert_eq!(
            &again[..],
            &blob[..],
            "{unit}: re-encoding changed the bytes"
        );
        let third = fresh(|n| {
            let (items, exports) = decode_items(n, &again).expect("decode");
            encode_items(n, &items, &exports, &[]).expect("encode")
        });
        assert_eq!(third, again, "{unit}");
    }
}

#[test]
fn blob_bytes_are_equal_across_shuffled_serial_orders() {
    let src = hello();
    let blobs = |order| -> BTreeMap<String, Arc<[u8]>> {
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

const STATS: &str = include_str!("programs/std_interfaces/stats.hd");

#[test]
fn std_typed_signatures_compile_through_headers() {
    let mut s = MemorySources::default();
    s.insert("stats/calc.hd", STATS);
    s.insert(
        "main.hd",
        include_str!("programs/std_interfaces/stats_main.hd"),
    );
    crate::add_facades(&mut s);
    let out = run(&s);
    let t = out.report.tally(Stage::UnitIface);
    assert_eq!((t.not_implemented, t.blocked), (0, 0));
    assert_eq!(out.report.tally(Stage::HeaderCheck).ok, t.ok);
    assert_eq!(out.report.tally(Stage::Coherence).ok, 1);
    let text = out.render();
    assert!(
        !text.contains("unknown-type") && !text.contains("unknown-import"),
        "{text}"
    );
}

/// A signature's written lifetimes, one per local
/// reference slot of the parameters and then the result, survive the
/// interface blob, a list of local references' among them
/// (`ref.lifetime.store.argument`).
#[test]
fn written_lifetimes_map_reference_slots() {
    let mut s = MemorySources::default();
    s.insert(
        "main.hd",
        include_str!("programs/std_interfaces/lifetimes.hd"),
    );
    let out = run(&s);
    assert!(
        !out.diags
            .code
            .contains(&hd_diag::Code::LocalReferenceEscapes),
        "{}",
        out.render()
    );
    let (_, blob) = out
        .ifaces
        .iter()
        .find(|f| !f.0.starts_with("std"))
        .expect("the program's interface");
    fresh(|n| {
        let (items, _) = decode_items(n, blob).expect("decode");
        let mut got: Vec<(String, Vec<u16>)> = items
            .iter()
            .filter_map(|it| match &it.data {
                ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => {
                    Some((n.text(it.name).to_owned(), s.lifetimes.clone()))
                }
                _ => None,
            })
            .collect();
        got.sort_stable();
        assert_eq!(
            got,
            [
                ("choose".to_owned(), vec![1, 0, 1, 0, 1]),
                ("left_or".to_owned(), vec![1, 2, 1, 2]),
                ("main".to_owned(), vec![]),
                ("plain".to_owned(), vec![]),
            ]
        );
    });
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
        let (out, hint_work) = hd_iface::work::count_hint_work(|| {
            build_packages(
                &host,
                "std",
                &Packages::default(),
                &Goal::Program {
                    entry: "conformance.probe".to_owned(),
                },
            )
        });
        assert_eq!(hint_work, 0, "valid code never asks the std advice index");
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
            out.report.tally(Stage::HeaderCheck).ok,
        );
        if let Some(before) = before {
            assert_eq!(work, before, "width{width}/depth{depth}");
        } else {
            before = Some(work);
        }
    }
}
