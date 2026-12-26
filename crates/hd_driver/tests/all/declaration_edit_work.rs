//! A rebuild's ownership work grows with the edit, not the program
//! (#3342): a stored owned form records the declarations its passes could
//! read, each by deep hash (`Run::reads_with_decls`), instead of keying on one
//! hash of every declaration. So adding a function no body names makes no
//! body again, in dev or release, and a literal edit makes its body and
//! the bodies that copied it. Each warm module is a cold build's, at two
//! program sizes.

use std::fmt::Write as _;

use hd_base::SliceSort as _;
use hd_cache::CacheStore;
use hd_driver::{BuildProfile, EngineTarget, Goal, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;

/// `k` modules of 20 small functions and a `run` each, and a `main` that
/// calls every `run`. `extra` is appended to `m0`, and `word` is the
/// literal `m0.label` returns.
fn program(k: usize, extra: &str, word: &str) -> Vec<(String, String)> {
    let mut files = Vec::with_capacity(k + 1);
    for m in 0..k {
        let mut src = String::from("pub struct W:\n    pub id: i32\n    pub weight: i64\n\n");
        for i in 0..20 {
            let _ = write!(
                src,
                "fn chain{i}(xs: &List[W]) -> i64:\n    xs.iter().filter(fn(w): w.weight % 3 == {}).map(fn(w): w.weight * i64(w.id + {i})).sum::[i64]()\n\n",
                i % 3
            );
        }
        if m == 0 {
            let _ = write!(
                src,
                "pub fn label(n: i64) -> string:\n    if n > 0:\n        return \"{word}\"\n    \"none\"\n\n{extra}"
            );
        }
        src += "pub fn run(n: usize) -> i64:\n    xs := [for i in 0..n => W { id: i32(i), weight: i64(i) + 1 }]\n    let s: i64 = 0\n";
        for i in 0..20 {
            let _ = writeln!(src, "    s = s + chain{i}(&xs)");
        }
        src += "    s\n\n";
        files.push((format!("m{m}.hd"), src));
    }
    let mut main = String::from("use pkg.m0.label\n");
    for m in 0..k {
        let _ = writeln!(main, "use pkg.m{m}.run as run{m}");
    }
    main += "\npub fn main() -> void $ Console:\n    let s: i64 = 0\n";
    for m in 0..k {
        let _ = writeln!(main, "    s = s + run{m}(10)");
    }
    main += "    println(\"${label(s)} $s\")\n";
    files.push(("main.hd".into(), main));
    files
}

fn build(store: &dyn CacheStore, files: &[(String, String)], release: bool) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    let mut packages = Packages::default();
    if release {
        packages.level = OptLevel::Optimized;
        packages.target = EngineTarget::Wasmtime;
        packages.build_profile = BuildProfile::Release;
    }
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "own", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// The bodies and instances a build ran the inliner or the passes on.
fn made(out: &Output) -> Vec<String> {
    let c = &out.counters;
    let mut all: Vec<String> = (c.bodies_owned.iter())
        .chain(&c.instances_owned)
        .chain(&c.bodies_inlined)
        .cloned()
        .collect();
    all.sort_stable();
    all.dedup();
    all
}

/// Builds the program at `k` cold, then after `edit` warm and cold;
/// gives what the warm build made, and checks its module is the cold
/// one's.
fn warm_after(k: usize, release: bool, edit: (&str, &str)) -> Vec<String> {
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &program(k, "", "some"), release);
    assert!(made(&cold).len() > 21 * k, "k = {k}");
    let edited = program(k, edit.0, edit.1);
    let warm = build(&store, &edited, release);
    let fresh = build(&hd_testkit::warm_std_store(), &edited, release);
    assert!(
        warm.wasm == fresh.wasm,
        "k = {k}: not a cold build's module"
    );
    made(&warm)
}

const UNUSED: &str = "pub fn unused(n: i64) -> i64:\n    n * 7\n\n";

#[test]
fn adding_an_unused_function_makes_no_body_at_any_size() {
    for release in [false, true] {
        for k in [4, 16] {
            let made = warm_after(k, release, (UNUSED, "some"));
            assert_eq!(made, Vec::<String>::new(), "release {release}, k = {k}");
        }
    }
}

#[test]
fn a_literal_edit_makes_its_body_and_its_inliners_at_any_size() {
    for release in [false, true] {
        let sizes: Vec<Vec<String>> = [4, 16]
            .into_iter()
            .map(|k| warm_after(k, release, ("", "many")))
            .collect();
        // Release inlines `label` into `main`, which is then all it makes.
        assert!(!sizes[0].is_empty(), "release {release}");
        assert!(
            sizes[0]
                .iter()
                .all(|b| b == "own/m0/label" || b == "own/main/main"),
            "release {release}: {:?}",
            sizes[0]
        );
        assert_eq!(sizes[0], sizes[1], "release {release}");
    }
}

/// The declarations' hashes are kept under what the modules declare
/// (`selfhost/src/program/declared.hd`): an edit in a body reads no
/// declaration again, and one of a declaration reads each type once.
#[test]
fn a_body_edit_reads_no_declaration_again() {
    let rows = |k: usize| {
        let store = hd_testkit::warm_std_store();
        let read = |extra: &str, word: &str| {
            build(&store, &program(k, extra, word), false)
                .counters
                .decl_rows
        };
        let cold = read("", "some");
        assert_eq!(read("", "many"), 0, "k = {k}: an edit in a body");
        let added = include_str!("programs/declaration_edit_work/added.hd");
        let edited = read(added, "many");
        assert!(
            cold > 0 && (cold..=cold + 5).contains(&edited),
            "k = {k}: {cold} type rows, then {edited}"
        );
        cold
    };
    let (small, large) = (rows(4), rows(16));
    assert!(large <= 5 * small, "type rows: {small}, then {large}");
}

/// Removing the direct calls moves the callbacks to a later walk, when
/// StringBuilder.push has a lent summary. No counted pointer is forwarded
/// by push, so that summary cannot change the callbacks' inlining (#3342).
#[test]
fn removing_direct_calls_does_not_reinline_the_callbacks() -> Result<(), &'static str> {
    // Repeat the helper, indirect call and direct call sections together.
    let template =
        include_str!("programs/declaration_edit_work/callbacks.hd").replace("\r\n", "\n");
    let parts: Vec<_> = template.split("# ---\n").collect();
    let [imports, helper, main, indirect, direct] = parts[..] else {
        return Err("expected five callback fixture sections");
    };
    for count in [1, 10] {
        let mut src = imports.to_owned();
        for i in 0..=count {
            src += &helper.replace('N', &i.to_string());
        }
        src += main;
        for i in 1..=count {
            src += &indirect.replace('N', &i.to_string());
        }
        let edited = [("main.hd".into(), src.clone())];
        for i in 1..=count {
            src += &direct.replace('N', &i.to_string());
        }
        let store = hd_testkit::warm_std_store();
        build(&store, &[("main.hd".into(), src)], true);
        let warm = build(&store, &edited, true);
        let fresh = build(&hd_testkit::warm_std_store(), &edited, true);
        assert!(warm.wasm == fresh.wasm, "callbacks = {count}");
        let changed: Vec<_> = made(&warm)
            .into_iter()
            .filter(|name| name.starts_with("own/main/"))
            .collect();
        assert_eq!(changed, ["own/main/main"], "callbacks = {count}");
    }
    Ok(())
}

/// A direct call that forwards an argument can ask for closure
/// specialization. Intrinsics cannot specialize, so even the cold build
/// must not run the ownership passes on their placeholder bodies.
#[test]
fn intrinsic_placeholders_are_not_owned() {
    let cold = build(&hd_testkit::warm_std_store(), &program(1, "", "one"), true);
    let placeholders: Vec<_> = cold
        .counters
        .bodies_owned
        .iter()
        .filter(|name| {
            matches!(
                name.as_str(),
                "std/rt.memory/store_u32" | "std/rt.memory/load_u32" | "std/rt.memory/grow"
            )
        })
        .collect();
    assert!(placeholders.is_empty(), "{placeholders:?}");
}
