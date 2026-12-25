//! The Wasm backend's lowering cost (`hd_wasm::cost`), which the inliner
//! prices a copy by: every intrinsic key a declaration may name has an
//! entry, so a call of one is never priced by a default.

/// The keys the compiler gives a seeded std item's intrinsic body
/// (`selfhost/src/resolve/seed.hd`), which have no row in the intrinsic table.
const SEEDED: &[&str] = &["box", "fn_call", "panic_message", "task_all", "test_case"];

#[test]
fn every_intrinsic_has_a_lowering_cost() {
    let missing: Vec<_> = hd_iface::intrinsics::INTRINSICS
        .iter()
        .map(|(key, _)| *key)
        .chain(SEEDED.iter().copied())
        .filter(|key| hd_wasm::cost::intrinsic(key).is_none())
        .collect();
    assert!(missing.is_empty(), "no lowering cost: {missing:?}");
    // The table names no key the compiler does not lower.
    let stale: Vec<_> = hd_wasm::cost::INTRINSICS
        .iter()
        .map(|(key, _)| *key)
        .filter(|key| hd_iface::intrinsics::lowering(key).is_none() && !SEEDED.contains(key))
        .collect();
    assert!(stale.is_empty(), "no such intrinsic: {stale:?}");
}

/// Programs over much of std: JSON and serde, maps, strings, regex and trait
/// values.
const PROGRAMS: [&str; 5] = [
    include_str!("../../../../bench/programs/json/main.hd"),
    include_str!("../../../../bench/programs/integer-map-count/main.hd"),
    include_str!("../../../../bench/programs/string-builder/main.hd"),
    include_str!("../../../../bench/programs/plugins/main.hd"),
    include_str!("../../../../bench/programs/regex-scan/main.hd"),
];

/// Each function's name (the `hd.names` section a release module keeps)
/// and its instruction count, `end` included.
fn emitted(wasm: &[u8]) -> Vec<(String, usize)> {
    use wasmparser::{BinaryReader, Parser, Payload};
    let mut imported = 0;
    let mut sizes = Vec::new();
    let mut names = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.expect("a module the build wrote") {
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    if matches!(
                        import.expect("an import").ty,
                        wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                    ) {
                        imported += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let mut ops = body.get_operators_reader().expect("operators");
                let mut n = 0;
                while !ops.eof() {
                    ops.read().expect("an operator");
                    n += 1;
                }
                sizes.push(n);
            }
            Payload::CustomSection(c) if c.name() == "hd.names" => {
                let mut r = BinaryReader::new(c.data(), 0);
                let count = r.read_var_u32().expect("a count");
                for _ in 0..count {
                    let f = r.read_var_u32().expect("an index");
                    let name = r.read_string().expect("a name");
                    names.push((f, name.to_owned()));
                }
            }
            _ => {}
        }
    }
    names
        .into_iter()
        .filter_map(|(f, name)| Some((name, *sizes.get((f as usize).checked_sub(imported)?)?)))
        .collect()
}

/// The price the inliner gives every std body of a release build is
/// within a stated factor of the Wasm instructions the build emits for
/// it: at least 85% of bodies within 2x, 93% within 3x, with the
/// geometric mean of price over emitted between 0.8 and 1.25. The rest
/// are bodies the Wasm optimizer folds once their arguments are known
/// (a table of constants, a generic body's type tests), which a static
/// price cannot see, or that copy a value in memory whose counts the
/// release fast paths write in place. Run with `--nocapture` for the
/// distribution and the outliers.
#[test]
fn a_std_body_is_priced_near_the_wasm_it_emits() {
    use hd_base::HashMap;
    let store = crate::support::warm_std_store();
    let mut ratios: HashMap<String, (usize, usize)> = HashMap::default();
    for text in PROGRAMS {
        hd_driver::testing::arm_prices();
        let packages = hd_driver::Packages {
            build_profile: hd_base::BuildProfile::Release,
            level: hd_base::OptLevel::Optimized,
            target: hd_base::EngineTarget::Wasmtime,
            ..hd_driver::Packages::default()
        };
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", text);
        let host = hd_testkit::serial_host(&sources, &store);
        let out = hd_driver::build_packages(
            &host,
            "app",
            &packages,
            &hd_driver::Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        let prices = hd_driver::testing::take_prices();
        let wasm = out.wasm.expect("a release module");
        let mut count: HashMap<&str, usize> = HashMap::default();
        for p in &prices {
            *count.entry(p.name.as_str()).or_default() += 1;
        }
        let emitted = emitted(&wasm);
        let mut functions: HashMap<&str, usize> = HashMap::default();
        for (name, _) in &emitted {
            *functions.entry(name.as_str()).or_default() += 1;
        }
        let sizes: HashMap<_, _> = emitted.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        for p in &prices {
            // A generic item's instances share one name; a body's own
            // sub-bodies are functions of their own.
            let one = count[p.name.as_str()] == 1 && functions.get(p.name.as_str()) == Some(&1);
            if one && p.name.starts_with("std/") && p.name.ends_with("#0") {
                ratios.insert(p.name.clone(), (p.full, sizes[p.name.as_str()]));
            }
        }
    }
    let mut rs: Vec<_> = ratios
        .iter()
        .filter(|(_, (_, emitted))| *emitted > 0)
        .map(|(name, &(price, emitted))| (real(price.max(1)) / real(emitted), name, price, emitted))
        .collect();
    hd_base::SliceSort::sort_stable_by(&mut rs[..], |a, b| a.0.total_cmp(&b.0));
    let n = rs.len();
    assert!(n >= 200, "only {n} std bodies priced");
    let within = |f: f64| real(rs.iter().filter(|r| r.0 <= f && r.0 >= 1.0 / f).count()) / real(n);
    let mean = (rs.iter().map(|r| r.0.ln()).sum::<f64>() / real(n)).exp();
    println!(
        "{n} std bodies, price/emitted: p5 {:.2} p25 {:.2} median {:.2} p75 {:.2} p95 {:.2}, \
         geomean {mean:.2}; within 1.5x {:.0}%, 2x {:.0}%, 3x {:.0}%",
        rs[n / 20].0,
        rs[n / 4].0,
        rs[n / 2].0,
        rs[3 * n / 4].0,
        rs[19 * n / 20].0,
        100.0 * within(1.5),
        100.0 * within(2.0),
        100.0 * within(3.0),
    );
    for r in rs.iter().take(8).chain(rs.iter().rev().take(8)) {
        println!("  {:.2} price {} emitted {} {}", r.0, r.2, r.3, r.1);
    }
    assert!(within(2.0) >= 0.85, "{:.2} within 2x", within(2.0));
    assert!(within(3.0) >= 0.93, "{:.2} within 3x", within(3.0));
    assert!((0.8..=1.25).contains(&mean), "geomean {mean:.2}");
}

/// A count as a float; every count here fits in 32 bits.
fn real(n: usize) -> f64 {
    f64::from(u32::try_from(n).expect("a count fits in 32 bits"))
}

/// A store that keeps no linked module: a second build of a program
/// emits its units again, taking each stored one it finds.
struct Relink<'a>(&'a hd_cache::MemoryStore);

impl hd_cache::CacheStore for Relink<'_> {
    fn get(
        &self,
        kind: hd_cache::EntryKind,
        key: &hd_base::Hash128,
    ) -> Option<std::sync::Arc<[u8]>> {
        (kind != hd_cache::EntryKind::Link)
            .then(|| self.0.get(kind, key))
            .flatten()
    }
    fn put(&self, kind: hd_cache::EntryKind, key: &hd_base::Hash128, bytes: &[u8]) {
        if kind != hd_cache::EntryKind::Link {
            self.0.put(kind, key, bytes);
        }
    }
    fn touch(&self, kind: hd_cache::EntryKind, key: &hd_base::Hash128) {
        self.0.touch(kind, key);
    }
}

/// The inliner prices a copy by layouts it takes from the run's cache,
/// never a link's: on a pool, a thread emitting a link's units may own a
/// body, and a layout the pricing put in that link's cache changed what
/// the link emitted for a unit it had stored. A release program built
/// again, serially and on a pool in both orders, takes every stored unit
/// whose emission again gives its bytes (`CacheVerification::Always`).
#[test]
fn a_stored_unit_emits_again_the_same_on_any_executor() {
    let program = include_str!("programs/stored-unit-emits-again.hd");
    let packages = hd_driver::Packages {
        build_profile: hd_base::BuildProfile::Release,
        level: hd_base::OptLevel::Optimized,
        checked: true,
        verify_own: true,
        cache_verification: hd_driver::CacheVerification::Always,
        ..hd_driver::Packages::default()
    };
    let pool = hd_driver::Executor::Pool(8);
    let serial = hd_driver::Executor::Serial(hd_sched::SerialOrder::Priority);
    for order in [[serial, pool], [pool, serial]] {
        let store = hd_cache::MemoryStore::default();
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", program);
        let goal = hd_driver::Goal::Program {
            entry: "main".into(),
        };
        let mut first = hd_testkit::serial_host(&sources, &store);
        first.executor = order[0];
        let made = hd_driver::build_packages(&first, "app", &packages, &goal);
        assert!(!made.diags.has_errors(), "{}", made.render());
        let relink = Relink(&store);
        let mut again = hd_testkit::serial_host(&sources, &relink);
        again.executor = order[1];
        let remade = hd_driver::build_packages(&again, "app", &packages, &goal);
        assert!(!remade.diags.has_errors(), "{}", remade.render());
        assert!(remade.counters.units_reused > 0);
        assert_eq!(made.wasm, remade.wasm);
    }
}

/// A copy's reason (`hd_tir::own::copy_reasons`) is a function of the
/// body, not of how its records are numbered: the store compacts them, and
/// a run that takes a body from the store gave a `LoanEnd` of a scope's
/// loan a place read from the scope's block word, which named another
/// record there. This program's `main` holds such loans.
#[test]
fn copy_reasons_survive_the_wire_form() {
    let program = include_str!("programs/stored-unit-emits-again.hd");
    let packages = hd_driver::Packages {
        build_profile: hd_base::BuildProfile::Release,
        level: hd_base::OptLevel::Optimized,
        checked: true,
        ..hd_driver::Packages::default()
    };
    let store = hd_cache::MemoryStore::default();
    hd_driver::testing::arm_wire_reasons();
    let out = crate::support::build_on(&store, program, &packages, None);
    let changed = hd_driver::testing::take_wire_reasons();
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(
        changed.is_empty(),
        "reasons change in the wire form: {changed:?}"
    );
}

/// The inliner prices a body and asks whether a value lives in memory
/// over the run's layouts, never a link's: a thread that owns a body may
/// be emitting a link's units, and what the questions left in that link's
/// cache would change its emission. Each body here is priced and queried
/// inside a link's cache, which must stay as it was.
#[test]
fn pricing_leaves_a_link_layout_cache_alone() {
    let program = include_str!("programs/stored-unit-emits-again.hd");
    let packages = hd_driver::Packages {
        build_profile: hd_base::BuildProfile::Release,
        level: hd_base::OptLevel::Optimized,
        ..hd_driver::Packages::default()
    };
    let store = hd_cache::MemoryStore::default();
    hd_driver::testing::arm_link_layouts();
    let out = crate::support::build_on(&store, program, &packages, None);
    let changed = hd_driver::testing::take_link_layouts();
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(changed.is_empty(), "a link's layouts changed: {changed:?}");
}
