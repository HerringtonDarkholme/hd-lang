//! A release build takes a component's owned form from the store while
//! its key, the checked bodies its passes read and every summary they
//! asked answer the same (#2826): after a one-body edit, the passes run on
//! that body and the bodies whose recorded answers changed, not on every
//! body the program reaches. The module is a cold build's in every case.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::{Goal, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;

/// `k` modules of 20 small functions and a `run` each, and a `main` that
/// calls every `run`; module `m0` builds its list with weights `i + bump`
/// (#2028's program).
fn program(k: usize, bump: u32) -> Vec<(String, String)> {
    let mut files = Vec::with_capacity(k + 1);
    for m in 0..k {
        let mut src = String::from("pub struct W:\n    pub id: i32\n    pub weight: i64\n\n");
        for i in 0..20 {
            let _ = write!(
                src,
                "fn chain{i}(xs: List[W]) -> i64:\n    xs.iter().filter(fn(w): w.weight % 3 == {}).map(fn(w): w.weight * i64(w.id + {i})).sum::[i64]()\n\n",
                i % 3
            );
        }
        let b = if m == 0 { bump } else { 1 };
        let _ = write!(
            src,
            "pub fn run(n: usize) -> i64:\n    xs := [for i in 0..n => W {{ id: i32(i), weight: i64(i) + {b} }}]\n    let s: i64 = 0\n"
        );
        for i in 0..20 {
            let _ = writeln!(src, "    s = s + chain{i}(xs)");
        }
        src += "    s\n";
        files.push((format!("m{m}.hd"), src));
    }
    let mut main = String::new();
    for m in 0..k {
        let _ = writeln!(main, "use pkg.m{m}.run as run{m}");
    }
    main += "\npub fn main() -> void $ Console:\n    let s: i64 = 0\n";
    for m in 0..k {
        let _ = writeln!(main, "    s = s + run{m}(10)");
    }
    main += "    println(\"$s\")\n";
    files.push(("main.hd".into(), main));
    files
}

fn build(store: &MemoryStore, files: &[(String, String)]) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    let packages = Packages {
        level: OptLevel::Optimized,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "own", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// After an edit to `m0.run`'s body, a warm release build runs the passes
/// on `m0.run` alone of the program's 525 bodies and their std callees.
/// The set is exact, so a body owned per module shows at any `k`.
#[test]
fn a_release_body_edit_owns_only_the_edited_body_at_25_modules() {
    let k = 25;
    let store = MemoryStore::default();
    let cold = build(&store, &program(k, 1));
    assert!(cold.counters.bodies_owned.len() > 21 * k);
    let again = build(&store, &program(k, 1));
    assert_eq!(again.counters.bodies_owned, Vec::<String>::new());
    let edited = program(k, 2);
    let warm = build(&store, &edited);
    let fresh = build(&MemoryStore::default(), &edited);
    assert_eq!(warm.wasm, fresh.wasm);
    assert_eq!(warm.counters.bodies_owned, ["own/m0/run"]);
}

/// `m1.touch` is never inlined, so `main`'s passes read its summary.
/// While `touch` only reads its list, it lends it, and `main` passes `xs`
/// with no count; once it stores the list, `main` must give it a count of
/// its own. After that edit, `main`'s recorded answer changes and it is
/// owned again, though its key, `touch`'s signature included, is the same.
/// After the edit back, the first build's stored forms serve again. Each
/// module is a cold build's, so a stale reuse shows in its bytes.
#[test]
fn a_callee_that_starts_keeping_owns_its_caller_again() {
    let files = |m1: &str| {
        vec![
            ("m1.hd".to_owned(), m1.to_owned()),
            (
                "main.hd".to_owned(),
                include_str!("programs/owned_release_edit/main.hd").to_owned(),
            ),
        ]
    };
    let reads = include_str!("programs/owned_release_edit/m1_reads.hd");
    let keeps = include_str!("programs/owned_release_edit/m1_keeps.hd");
    let store = MemoryStore::default();
    build(&store, &files(reads));
    for (body, owned) in [
        (keeps, ["own/m1/touch", "own/main/main"].as_slice()),
        (reads, [].as_slice()),
        (keeps, [].as_slice()),
    ] {
        let warm = build(&store, &files(body));
        let fresh = build(&MemoryStore::default(), &files(body));
        assert_eq!(warm.wasm, fresh.wasm, "{body}");
        assert_eq!(warm.counters.bodies_owned, owned, "{body}");
    }
}
