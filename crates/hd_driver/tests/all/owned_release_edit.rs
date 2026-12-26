//! A release build takes a component's owned form from the store while
//! its key, the checked bodies its passes read and every summary they
//! asked answer the same (#2826): after a one-body edit, the passes run on
//! that body and the bodies whose recorded answers changed, not on every
//! body the program reaches. The module is a cold build's in every case.

use std::fmt::Write as _;

use hd_cache::CacheStore;
use hd_driver::{CacheVerification, Goal, OptLevel, Output, Packages, build_packages};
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
                "fn chain{i}(xs: &List[W]) -> i64:\n    xs.iter().filter(fn(w): w.weight % 3 == {}).map(fn(w): w.weight * i64(w.id + {i})).sum::[i64]()\n\n",
                i % 3
            );
        }
        let b = if m == 0 { bump } else { 1 };
        let _ = write!(
            src,
            "pub fn run(n: usize) -> i64:\n    xs := [for i in 0..n => W {{ id: i32(i), weight: i64(i) + {b} }}]\n    let s: i64 = 0\n"
        );
        for i in 0..20 {
            let _ = writeln!(src, "    s = s + chain{i}(&xs)");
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

fn build(store: &dyn CacheStore, files: &[(String, String)]) -> Output {
    build_with(store, files, CacheVerification::Always)
}

/// `Always` makes each stored result again, to compare the two.
fn build_with(
    store: &dyn CacheStore,
    files: &[(String, String)],
    cache_verification: CacheVerification,
) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    let packages = Packages {
        level: OptLevel::Optimized,
        cache_verification,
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
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &program(k, 1));
    assert!(cold.counters.bodies_owned.len() > 21 * k);
    let again = build(&store, &program(k, 1));
    assert_eq!(again.counters.bodies_owned, Vec::<String>::new());
    let edited = program(k, 2);
    let warm = build(&store, &edited);
    let fresh = build(&hd_testkit::warm_std_store(), &edited);
    assert_eq!(warm.wasm, fresh.wasm);
    assert_eq!(warm.counters.bodies_owned, ["own/m0/run"]);
}

/// `m1.touch` is never inlined, so `main`'s passes read its summary.
/// While `touch` does not keep its string, it lends it, and `main` passes
/// `xs` with no count; once it stores the string, `main` must give it a
/// count of its own. It is a string because a `List` is not `Copy`: each
/// call would move one, so no list is lent. After that edit, `main`'s recorded answer changes and it is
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
    let store = hd_testkit::warm_std_store();
    build(&store, &files(reads));
    for (body, owned) in [
        (keeps, ["own/m1/touch", "own/main/main"].as_slice()),
        (reads, [].as_slice()),
        (keeps, [].as_slice()),
    ] {
        let warm = build(&store, &files(body));
        let fresh = build(&hd_testkit::warm_std_store(), &files(body));
        assert_eq!(warm.wasm, fresh.wasm, "{body}");
        assert_eq!(warm.counters.bodies_owned, owned, "{body}");
    }
}

/// `m1.fill` makes its closure's function value in its own frame, which the
/// passes record as the coercion's evidence. Its owned form is stored like
/// any other, so an edit to `main` alone does not own it again.
#[test]
fn a_body_with_a_function_value_in_its_frame_is_owned_once() {
    let files = |start: u32| {
        let main = format!(
            "use pkg.m1.fill\n\npub fn main() -> void $ Console:\n    println(\"${{fill({start})}}\")\n"
        );
        vec![
            (
                "m1.hd".to_owned(),
                include_str!("programs/owned_release_edit/m1_frame_value.hd").to_owned(),
            ),
            ("main.hd".to_owned(), main),
        ]
    };
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &files(1));
    let owned = |out: &Output, name: &str| out.counters.bodies_owned.iter().any(|b| b == name);
    assert!(
        owned(&cold, "own/m1/fill"),
        "{:?}",
        cold.counters.bodies_owned
    );
    let warm = build(&store, &files(2));
    let fresh = build(&hd_testkit::warm_std_store(), &files(2));
    assert_eq!(warm.wasm, fresh.wasm);
    assert_eq!(warm.counters.bodies_owned, ["own/main/main"]);
}

/// `a` and `b` each inline `m1.scale`; the walk inlines `a` first, and
/// `b` takes the inliner's remembered copy, whose reads it records as its
/// own. After an edit to `scale`'s body alone, a warm build inlines
/// again exactly the bodies that copied it, and takes every other body's
/// inlined form from the store; each module is a cold build's, so a
/// stale copy in `a` or `b` shows in its bytes. Before #2826 every body
/// was inlined in every build.
#[test]
fn a_callee_edit_inlines_again_only_the_bodies_that_copied_it() {
    let files = |factor: u32| {
        let m1 = if factor == 3 {
            include_str!("programs/owned_release_edit/m1_scale3.hd")
        } else {
            include_str!("programs/owned_release_edit/m1_scale5.hd")
        };
        vec![
            ("m1.hd".to_owned(), m1.to_owned()),
            (
                "main.hd".to_owned(),
                include_str!("programs/owned_release_edit/copies.hd").to_owned(),
            ),
        ]
    };
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &files(3));
    assert!(
        cold.counters.bodies_inlined.len() > 20,
        "{:?}",
        cold.counters.bodies_inlined
    );
    let again = build(&store, &files(3));
    assert_eq!(again.counters.bodies_inlined, Vec::<String>::new());
    // The edit back finds the first build's forms throughout.
    for (factor, inlined) in [
        (5, ["own/main/a", "own/main/b"].as_slice()),
        (3, [].as_slice()),
    ] {
        let warm = build(&store, &files(factor));
        let fresh = build(&hd_testkit::warm_std_store(), &files(factor));
        assert_eq!(warm.wasm, fresh.wasm, "{factor}");
        assert_eq!(warm.counters.bodies_inlined, inlined, "{factor}");
    }
}

/// `m1.first` and `m1.second` call through `OPS`, a plain `let` that
/// nothing reassigns, so each folds the call to `plus` (#3026). Whether
/// `OPS` is constant depends on every body of `m1`, and its value on
/// `m1`'s init: each body that folds records both. When `reset`'s body
/// starts reassigning `OPS`, neither reader's checked body, the
/// declarations nor the init change, yet both inline again and call
/// through the field. When the initializer names `minus`, only the init
/// changes, and both inline again. Each module is a cold build's, so a
/// stale fold shows in its bytes.
#[test]
fn a_new_writer_of_a_let_binding_inlines_its_readers_again() {
    let files = |m1: &str| {
        vec![
            ("m1.hd".to_owned(), m1.to_owned()),
            (
                "main.hd".to_owned(),
                include_str!("programs/owned_release_edit/ops_main.hd").to_owned(),
            ),
        ]
    };
    let plus = include_str!("programs/owned_release_edit/ops_plus.hd");
    let minus = include_str!("programs/owned_release_edit/ops_minus.hd");
    let swap = include_str!("programs/owned_release_edit/ops_swap.hd");
    let store = hd_testkit::warm_std_store();
    build(&store, &files(plus));
    let again = build(&store, &files(plus));
    assert_eq!(again.counters.bodies_inlined, Vec::<String>::new());
    let readers = ["own/m1/first", "own/m1/second"];
    // The edit back to `plus` finds the first build's forms.
    for (m1, name, inline) in [
        (swap, "swap", true),
        (plus, "plus", false),
        (minus, "minus", true),
    ] {
        let warm = build(&store, &files(m1));
        let fresh = build(&hd_testkit::warm_std_store(), &files(m1));
        assert_eq!(warm.wasm, fresh.wasm, "{name}");
        for reader in readers {
            assert_eq!(
                warm.counters.bodies_inlined.iter().any(|b| b == reader),
                inline,
                "{name}: {:?}",
                warm.counters.bodies_inlined
            );
        }
    }
    // A reassigned `OPS` is read, so the fold made a difference.
    assert_ne!(
        again.wasm,
        build(&hd_testkit::warm_std_store(), &files(swap)).wasm
    );
}

/// `main` copies `m1.checked` as its simplified body (#3034): once
/// `guard`'s `pass` is copied into it, nothing reads the condition's
/// closure, which goes, and `checked` is `x + 1`. `main`'s copy thus
/// rests on `guard`'s body as well as `checked`'s, which `checked`'s copy
/// read. After `guard` starts calling the condition, a warm build inlines
/// `main` again with the closure kept, and after the edit back the first
/// build's forms serve again. Each module is a cold build's, so a stale
/// copy in `main` shows in its bytes.
#[test]
fn an_edit_to_a_callee_of_a_simplified_copy_inlines_its_caller_again() {
    let files = |m1: &str| {
        vec![
            ("m1.hd".to_owned(), m1.to_owned()),
            (
                "main.hd".to_owned(),
                include_str!("programs/owned_release_edit/guarded.hd").to_owned(),
            ),
        ]
    };
    let skips = include_str!("programs/owned_release_edit/m1_guard_pass.hd");
    let checks = include_str!("programs/owned_release_edit/m1_guard_check.hd");
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &files(skips));
    assert!(
        cold.counters
            .bodies_inlined
            .iter()
            .any(|b| b == "own/main/main")
    );
    for (body, again) in [(checks, true), (skips, false), (checks, false)] {
        let warm = build(&store, &files(body));
        let fresh = build(&hd_testkit::warm_std_store(), &files(body));
        assert_eq!(warm.wasm, fresh.wasm, "{body}");
        let inlined = &warm.counters.bodies_inlined;
        assert_eq!(
            inlined.iter().any(|b| b == "own/main/main"),
            again,
            "{inlined:?}"
        );
    }
}

/// A warm walk reads each stored inlined body's callees and memory
/// equation from the store beside it, and decodes the body only when its
/// component's passes run (#2826). After an edit to `m0.run`, no body of
/// the program is decoded. After `m1.touch` starts keeping its string,
/// `main`'s recorded answer changes, so its passes run again on its stored
/// inlined body: the one decoded. Both forms of `touch` write `c.seen` and
/// call nothing, so what the inliner reads of the call, and so `main`'s
/// inlined body, stays the same; a `touch` that wrote nothing before, or
/// called a function the other does not, would inline `main` again and
/// decode nothing. Each module is a cold build's.
#[test]
fn a_warm_release_walk_decodes_only_the_inlined_bodies_whose_passes_run() {
    let store = hd_testkit::warm_std_store();
    build(&store, &program(25, 1));
    let edited = program(25, 2);
    let warm = build(&store, &edited);
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &edited).wasm
    );
    assert_eq!(warm.counters.inlined_decoded, Vec::<String>::new());
    let files = |m1: &str| {
        vec![
            ("m1.hd".to_owned(), m1.to_owned()),
            (
                "main.hd".to_owned(),
                include_str!("programs/owned_release_edit/main.hd").to_owned(),
            ),
        ]
    };
    let store = hd_testkit::warm_std_store();
    build(
        &store,
        &files(include_str!("programs/owned_release_edit/m1_reads.hd")),
    );
    let keeps = files(include_str!("programs/owned_release_edit/m1_keeps.hd"));
    let warm = build(&store, &keeps);
    assert_eq!(warm.wasm, build(&hd_testkit::warm_std_store(), &keeps).wasm);
    assert_eq!(
        warm.counters.bodies_owned,
        ["own/m1/touch", "own/main/main"]
    );
    assert_eq!(warm.counters.inlined_decoded, ["own/main/main"]);
}

/// What a call of each body does is kept with what each callee does
/// (`pkg.program.summaries`), so after an edit that leaves what `m0.run` does,
/// a build finds that of `m0.run` alone again. For each module more it decodes
/// one body more, the `run` that `main` takes in. The keys of the inlined
/// bodies hold what every call below them does, and each of a module's 21
/// bodies was decoded again to find it.
#[test]
fn a_release_edit_reads_only_the_edited_body_to_learn_what_calls_do() {
    let decoded = |modules: usize| {
        let store = hd_testkit::warm_std_store();
        build(&store, &program(modules, 1));
        let edited = program(modules, 2);
        let warm = build_with(&store, &edited, CacheVerification::TrustValidated);
        assert_eq!(
            warm.wasm,
            build(&hd_testkit::warm_std_store(), &edited).wasm
        );
        assert_eq!(warm.counters.misses.get("effects"), Some(&1));
        assert!(warm.counters.hit("effects") > 21 * modules);
        warm.counters.bodies_decoded
    };
    assert_eq!(decoded(25), decoded(5) + 20);
}

/// A release build keys each component's owned form, never a node's, so
/// its ownership walks probe the store for no node, cold or warm
/// (#2826); a dev build, which keys each node's, probes for them.
#[test]
fn a_release_walk_probes_the_store_for_no_owned_node() {
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &program(3, 1));
    assert_eq!(cold.counters.owned_probes, 0);
    let warm = build(&store, &program(3, 2));
    assert_eq!(warm.counters.owned_probes, 0);
    let mut src = MemorySources::default();
    for (path, text) in &program(3, 1) {
        src.insert(path, text);
    }
    let dev_store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&src, &dev_store);
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let dev = build_packages(&host, "own", &Packages::default(), &goal);
    assert!(
        dev.counters.owned_probes > 100,
        "{}",
        dev.counters.owned_probes
    );
}

/// Only an unrelated body's use changes. The callee and caller keep
/// their checked hashes. A warm hit must recheck the use count (#3179).
#[test]
fn a_second_use_invalidates_the_sole_caller_bonus() {
    const ONE: &str = include_str!("../cases/inline/sole-loop-caller.hd");
    let compile = |store: &dyn CacheStore, text: &str| {
        let mut src = MemorySources::default();
        src.insert("main.hd", text);
        let host = hd_testkit::serial_host(&src, store);
        let packages = Packages {
            target: hd_driver::EngineTarget::Wasmtime,
            build_profile: hd_driver::BuildProfile::Release,
            level: OptLevel::Optimized,
            verify_own: true,
            ..Packages::default()
        };
        let out = build_packages(
            &host,
            "own",
            &packages,
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(out.wasm.is_some(), "{}", out.render());
        out
    };
    let kept = |out: &Output| {
        out.counters
            .bodies_owned
            .iter()
            .any(|s| s == "own/main/score")
    };
    let exported = ONE.replace("fn score(", "pub fn score(");
    let recursive = ONE.replace("return total", "return score(data, path)");
    for text in [exported, recursive] {
        let cold = compile(&hd_testkit::warm_std_store(), &text);
        assert!(kept(&cold), "{:?}", cold.counters.bodies_owned);
    }
    let call = "score(data, path)";
    let value =
        "let f: fn(&List[List[i32]], &List[(usize, usize)]) -> i32 = score\n    f(data, path)";
    for use_site in [call, value] {
        let prefix =
            "\nfn other(data: &List[List[i32]], path: &List[(usize, usize)]) -> i32:\n    ";
        let before = format!("{ONE}{prefix}0\n");
        let after = format!("{ONE}{prefix}{use_site}\n");
        let store = hd_testkit::warm_std_store();
        let first = compile(&store, &before);
        let warm = compile(&store, &after);
        let cold = compile(&hd_testkit::warm_std_store(), &after);
        assert_eq!(warm.wasm, cold.wasm, "{use_site}");
        assert!(
            warm.counters
                .bodies_inlined
                .iter()
                .any(|s| s == "own/main/main"),
            "{:?}",
            warm.counters.bodies_inlined
        );
        assert!(!kept(&first), "{:?}", first.counters.bodies_owned);
        assert!(kept(&cold), "{:?}", cold.counters.bodies_owned);
        assert_ne!(first.wasm, cold.wasm);
    }
}
