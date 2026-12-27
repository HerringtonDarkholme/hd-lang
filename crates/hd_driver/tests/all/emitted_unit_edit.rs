//! A link takes each instance's emitted unit from the store while the
//! unit's key, the instances its emission read and, in release, the
//! callee summaries it read are unchanged (#2423, #2826): a rebuild emits
//! only the instances an edit reaches, and merges the rest. Each warm module is a cold build's of the same
//! source, byte for byte. A debug compiler emits every reused unit again
//! and compares it (`Units.checked`), so these runs check the keys
//! too.

use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::Hash128;
use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::{CacheVerification, Goal, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;

/// `n` functions `step0` .. in `fs`, each calling `util.bump`, whose body is
/// `bump`; `main` calls each and `note()`, whose body is `note`.
pub(super) fn program(n: usize, note: &str, bump: &str) -> Vec<(String, String)> {
    let util = format!("pub fn bump(x: i64) -> i64:\n    {bump}\n");
    let mut fs = String::from("use pkg.util.bump\n");
    for i in 0..n {
        let _ = write!(
            fs,
            "\npub fn step{i}(x: i64) -> List[i64]:\n    [bump(x), {i}]\n"
        );
    }
    let names: Vec<String> = (0..n).map(|i| format!("step{i}")).collect();
    let mut main = format!("use pkg.fs.{{{}}}\n", names.join(", "));
    let _ = write!(
        main,
        "\npub fn note() -> string:\n    {note}\n\npub fn main() -> void $ Console:\n    let s: usize = 0\n"
    );
    for i in 0..n {
        let _ = writeln!(main, "    s = s + step{i}({i}).len()");
    }
    main += "    println(\"$s ${note()}\")\n";
    vec![
        ("util.hd".into(), util),
        ("fs.hd".into(), fs),
        ("main.hd".into(), main),
    ]
}

fn build(store: &dyn CacheStore, files: &[(String, String)]) -> Output {
    build_at(store, files, OptLevel::default())
}

fn build_at(store: &dyn CacheStore, files: &[(String, String)], level: OptLevel) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let packages = Packages {
        level,
        ..Packages::default()
    };
    let out = build_packages(&host, "own", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// The units a build emitted, of the program's own items.
fn own_emitted(out: &Output) -> Vec<&str> {
    let all = &out.counters.units_emitted;
    all.iter()
        .map(String::as_str)
        .filter(|p| p.starts_with("own/"))
        .collect()
}

/// A cold build emits every unit; an edit to `note`'s body emits `note`
/// and `main`, which reads it, and reuses the rest, at any `n`; an edit
/// to `bump`'s body emits `bump` and each of its `n` callers. Each warm
/// module is the cold build's of its source, and two cold builds agree.
fn edits_emit_only_their_readers(n: usize) {
    let store = hd_testkit::warm_std_store();
    let base = program(n, "\"a\"", "x + 1");
    let cold = build(&store, &base);
    assert_eq!(cold.counters.units_reused, 0);
    assert!(own_emitted(&cold).len() >= n + 3, "n = {n}");
    assert_eq!(cold.wasm, build(&hd_testkit::warm_std_store(), &base).wasm);

    let noted = program(n, "\"b\"", "x + 1");
    let warm = build(&store, &noted);
    assert_eq!(
        own_emitted(&warm),
        ["own/main/main", "own/main/note"],
        "n = {n}"
    );
    assert_eq!(warm.counters.units_emitted.len(), 2, "n = {n}");
    assert_eq!(
        warm.counters.units_reused,
        cold.counters.units_emitted.len() - 2
    );
    assert_eq!(warm.wasm, build(&hd_testkit::warm_std_store(), &noted).wasm);

    let bumped = program(n, "\"b\"", "x + 2");
    let warm = build(&store, &bumped);
    let emitted = own_emitted(&warm);
    assert_eq!(emitted.len(), n + 1, "n = {n}: {emitted:?}");
    assert!(emitted.contains(&"own/util/bump"), "{emitted:?}");
    assert!(
        emitted
            .iter()
            .all(|p| *p == "own/util/bump" || p.starts_with("own/fs/step")),
        "{emitted:?}"
    );
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &bumped).wasm
    );
}

/// `n` functions whose second parameter has a default, `first` the first
/// one's, and a `main` that calls each without it.
fn defaults_program(n: usize, first: &str) -> Vec<(String, String)> {
    let mut main = String::from("fn twice(x: i64) -> i64:\n    x * 2\n");
    for i in 0..n {
        let by = if i == 0 { first } else { "1" };
        let _ = write!(
            main,
            "\nfn step{i}(x: i64, by: i64 = twice({by})) -> List[i64]:\n    [x, by, {i}]\n"
        );
    }
    main += "\npub fn main() -> void $ Console:\n    let mut s: usize = 0\n";
    for i in 0..n {
        let _ = writeln!(main, "    s = s + step{i}({i}).len()");
    }
    main += "    println(\"$s\")\n";
    vec![("main.hd".into(), main)]
}

/// An edit of one default argument emits its own body and `main`, which
/// runs it, at any number of defaults. A stage asks for what it reads of all
/// of them in one question, and each unit reads its own alone.
#[test]
fn an_edit_of_one_default_emits_its_readers_alone() {
    for n in [8, 32] {
        let store = hd_testkit::warm_std_store();
        let cold = build(&store, &defaults_program(n, "1"));
        assert!(own_emitted(&cold).len() > n, "n = {n}");
        let edited = defaults_program(n, "3");
        let warm = build(&store, &edited);
        let emitted = &warm.counters.units_emitted;
        assert_eq!(emitted.len(), 2, "n = {n}: {emitted:?}");
        assert_eq!(
            warm.wasm,
            build(&hd_testkit::warm_std_store(), &edited).wasm
        );
    }
}

/// `n` functions that each read a binding of one value and a list of their
/// own, `first` and `list` the first one's, and a `main` that calls each.
fn bindings_program(n: usize, first: &str, list: &str) -> Vec<(String, String)> {
    let mut main = String::from("use std.meta.inline\n\n");
    for i in 0..n {
        let (one, some) = if i == 0 {
            (first, list)
        } else {
            ("1", "[1, 2]")
        };
        let _ = write!(
            main,
            "let limit{i}: i64 = {one}\nlet table{i}: List[i64] = {some}\n\n\
             @inline(.Never)\nfn step{i}(x: i64) -> List[i64]:\n    [x, limit{i}]\n\n\
             @inline(.Never)\nfn read{i}(k: usize) -> i64:\n    table{i}[k]\n\n"
        );
    }
    main += "pub fn main() -> void $ Console:\n    let mut s: i64 = 0\n";
    for i in 0..n {
        let _ = writeln!(main, "    s = s + step{i}({i})[1] + read{i}(1)");
    }
    main += "    println(\"$s\")\n";
    vec![("main.hd".into(), main)]
}

/// Another value of a top-level constant emits the functions that read it and
/// the init that stores it, at any number of bindings, and another list the
/// init alone, as its readers find it in memory.
#[test]
fn an_edit_of_one_constant_emits_its_readers_alone() {
    for level in OptLevel::ALL {
        for n in [4, 16] {
            let store = hd_testkit::warm_std_store();
            let cold = build_at(&store, &bindings_program(n, "1", "[1, 2]"), level);
            assert!(own_emitted(&cold).len() > 2 * n, "{level:?}, n = {n}");
            for (first, list, reads) in [("3", "[1, 2]", true), ("3", "[1, 5]", false)] {
                let edited = bindings_program(n, first, list);
                let warm = build_at(&store, &edited, level);
                let emitted = own_emitted(&warm);
                let steps: Vec<_> = (emitted.iter().copied())
                    .filter(|p| {
                        p.contains("/step") || p.contains("/read") || p.ends_with("/main/main")
                    })
                    .collect();
                let expected: &[&str] = if reads { &["own/main/step0"] } else { &[] };
                assert_eq!(steps, expected, "{level:?}, n = {n}: {emitted:?}");
                assert_eq!(
                    warm.wasm,
                    build_at(&hd_testkit::warm_std_store(), &edited, level).wasm
                );
            }
        }
    }
}

/// `n` functions `step0` .. and `note`, whose body is `note`, none of them
/// inlined, and a `main` that calls each.
fn release_program(n: usize, note: &str) -> Vec<(String, String)> {
    let mut main = String::from("use std.meta.inline\n");
    for i in 0..n {
        let _ = write!(
            main,
            "\n@inline(.Never)\nfn step{i}(x: i64) -> List[i64]:\n    [x + {i}, x]\n"
        );
    }
    let _ = write!(
        main,
        "\n@inline(.Never)\nfn note() -> string:\n    {note}\n\npub fn main() -> void $ Console:\n    let s: usize = 0\n"
    );
    for i in 0..n {
        let _ = writeln!(main, "    s = s + step{i}({i}).len()");
    }
    main += "    println(\"$s ${note()}\")\n";
    main_file(&main)
}

/// A release link reads its callees' summaries too, recorded with their
/// answers: an edit to `note`'s body emits `note` and `main`, which reads
/// it, of the program's units, and each warm module is a cold build's.
#[test]
fn release_unit_edits_emit_only_their_readers_at_50_functions() {
    let n = 50;
    let level = OptLevel::Optimized;
    let store = hd_testkit::warm_std_store();
    let cold = build_at(&store, &release_program(n, "\"a\""), level);
    assert!(
        own_emitted(&cold).len() >= n + 2,
        "{:?}",
        own_emitted(&cold)
    );
    let noted = release_program(n, "\"b\"");
    let warm = build_at(&store, &noted, level);
    assert_eq!(own_emitted(&warm), ["own/main/main", "own/main/note"]);
    assert_eq!(
        warm.counters.units_reused + warm.counters.units_emitted.len(),
        cold.counters.units_emitted.len()
    );
    let fresh = build_at(&hd_testkit::warm_std_store(), &noted, level);
    assert_eq!(warm.wasm, fresh.wasm);
}

/// A release link's passes run on the units an edit reaches alone, and take
/// what the last link of the program made of every other, whose functions they
/// do not read (`pkg.wasm_opt.kept`): as many functions after an edit of
/// `note` in a program with 20 functions more as in a small one. They were most of what an
/// edit of a large program cost. The module is a cold build's, at one job and
/// on a pool.
#[test]
fn a_release_edit_runs_the_link_passes_on_what_it_reaches_alone() {
    let build = |store: &dyn CacheStore, n: usize, note: &str, threads: Option<usize>| {
        let mut src = MemorySources::default();
        for (path, text) in release_program(n, note) {
            src.insert(&path, &text);
        }
        let serial = hd_testkit::serial_host(&src, store);
        let host = hd_driver::Host {
            executor: threads.map_or(serial.executor, hd_driver::Executor::Pool),
            ..serial
        };
        let packages = Packages {
            build_profile: hd_driver::BuildProfile::Release,
            level: OptLevel::Optimized,
            cache_verification: CacheVerification::TrustValidated,
            ..Packages::default()
        };
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = build_packages(&host, "own", &packages, &goal);
        assert!(out.wasm.is_some(), "{}", out.render());
        out
    };
    let after_edit = |n: usize, edited: &str, threads: Option<usize>| {
        let store = hd_testkit::warm_std_store();
        let cold = build(&store, n, "\"a\".repeat(2)", threads);
        let all = cold.counters.linked_functions;
        assert!(all >= n + 2, "{all}");
        let warm = build(&store, n, edited, threads);
        let fresh = build(&hd_testkit::warm_std_store(), n, edited, threads);
        assert_eq!(warm.wasm, fresh.wasm, "{threads:?}");
        assert_eq!(fresh.counters.linked_functions, all);
        warm.counters.linked_functions
    };
    for threads in [None, Some(4)] {
        let small = after_edit(5, "\"a\".repeat(3)", threads);
        assert!((1..=4).contains(&small), "{small}");
        assert_eq!(
            after_edit(25, "\"a\".repeat(3)", threads),
            small,
            "{threads:?}"
        );
        // Other bytes at the same place change no code.
        assert_eq!(after_edit(5, "\"b\".repeat(2)", threads), 0, "{threads:?}");
    }
}

/// The function bodies of `wasm`, in order.
fn bodies(wasm: &[u8]) -> Vec<&[u8]> {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .filter_map(|p| match p.expect("a linked module parses") {
            wasmparser::Payload::CodeSectionEntry(body) => {
                let at = |k: u64| usize::try_from(k).expect("a body inside the module");
                Some(&wasm[at(body.range().start)..at(body.range().end)])
            }
            _ => None,
        })
        .collect()
}

/// Static data is laid out by package, std's before the program's, the
/// most aligned first (#2826): an edit that lengthens the program's
/// string changes only the body that reads it, where a layout in request
/// order moved every string requested after it.
#[test]
fn a_longer_string_changes_only_the_body_that_reads_it() {
    let level = OptLevel::Optimized;
    let build = |note: &str| {
        let out = build_at(
            &hd_testkit::warm_std_store(),
            &release_program(5, note),
            level,
        );
        out.wasm.expect("a module")
    };
    let (short, long) = (build("\"a\""), build("\"a much longer note than before\""));
    let (short, long) = (bodies(&short), bodies(&long));
    assert_eq!(short.len(), long.len());
    let changed = short.iter().zip(&long).filter(|(a, b)| a != b).count();
    assert!(short.len() > 50, "{}", short.len());
    // `note`'s, which reads it: 10 of 56 in request order.
    assert_eq!(changed, 1, "{changed} of {} bodies changed", short.len());
}

#[test]
fn unit_edits_emit_only_their_readers_at_5_functions() {
    edits_emit_only_their_readers(5);
}

#[test]
fn unit_edits_emit_only_their_readers_at_50_functions() {
    edits_emit_only_their_readers(50);
}

/// A function that names a capture-free function value, a named
/// function's or a closure's, holds its static closure object by the
/// unit's own number, which the merge makes the module's (#1436): the
/// unit is stored, so an edit of `note` emits only `note` and `main`.
#[test]
fn a_unit_naming_a_static_closure_object_is_reused() {
    let store = hd_testkit::warm_std_store();
    let source = include_str!("programs/emitted_unit_edit/function_values.hd");
    let cold = build(&store, &main_file(source));
    assert!(own_emitted(&cold).contains(&"own/main/named"));
    let edited = source.replacen("    \"a\"", "    \"b\"", 1);
    let warm = build(&store, &main_file(&edited));
    assert_eq!(own_emitted(&warm), ["own/main/main", "own/main/note"]);
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &main_file(&edited)).wasm
    );
}

/// A row-polymorphic instance is compiled once over the open row
/// (`pkg.mono.rows`), a reserved placeholder its body's types hold: its
/// unit is stored, and so is each unit that reads it, so an edit of
/// `note` emits only `note` and `main`, in dev and in release.
#[test]
fn a_row_polymorphic_instance_and_its_callers_are_reused() {
    let source = include_str!("programs/emitted_unit_edit/open_row.hd");
    let edited = source.replacen("    \"a\"", "    \"b\"", 1);
    assert_ne!(source, edited, "the edit applies");
    for level in [OptLevel::default(), OptLevel::Optimized] {
        let store = hd_testkit::warm_std_store();
        let cold = build_at(&store, &main_file(source), level);
        assert!(
            own_emitted(&cold).contains(&"own/main/twice"),
            "{:?}",
            own_emitted(&cold)
        );
        let warm = build_at(&store, &main_file(&edited), level);
        assert_eq!(
            own_emitted(&warm),
            ["own/main/main", "own/main/note"],
            "{level:?}"
        );
        let fresh = build_at(&hd_testkit::warm_std_store(), &main_file(&edited), level);
        assert_eq!(warm.wasm, fresh.wasm, "{level:?}");
    }
}

/// `projects` builds function values whose row `Prep` lists two traits,
/// in an order by type number, which a warm build that decodes `video`
/// from the store numbers differently. Its slot facts are a set of the
/// traits' layouts, so its unit is reused, and so is that of `command_line`,
/// which makes vtables: an edit of `note` emits `note` and `main`.
#[test]
fn a_units_slot_facts_do_not_depend_on_its_row_keys_order() {
    let file = |name: &str, text: &str| (name.to_owned(), text.to_owned());
    let files = |note: &str| {
        vec![
            file(
                "video.hd",
                include_str!("programs/emitted_unit_edit/row_keys/video.hd"),
            ),
            file(
                "examples.hd",
                include_str!("programs/emitted_unit_edit/row_keys/examples.hd"),
            ),
            file(
                "cli.hd",
                include_str!("programs/emitted_unit_edit/row_keys/cli.hd"),
            ),
            file(
                "notes.hd",
                &include_str!("programs/emitted_unit_edit/row_keys/notes.hd")
                    .replacen("\"a\"", note, 1),
            ),
            file(
                "main.hd",
                include_str!("programs/emitted_unit_edit/row_keys/main.hd"),
            ),
        ]
    };
    for level in [OptLevel::default(), OptLevel::Optimized] {
        let store = hd_testkit::warm_std_store();
        build_at(&store, &files("\"a\""), level);
        let warm = build_at(&store, &files("\"b\""), level);
        assert_eq!(
            own_emitted(&warm),
            ["own/main/main", "own/notes/note"],
            "{level:?}"
        );
        let fresh = build_at(&hd_testkit::warm_std_store(), &files("\"b\""), level);
        assert_eq!(warm.wasm, fresh.wasm, "{level:?}");
    }
}

/// A local function takes its closure argument as a function input; how
/// is the run's answer for the closure's type, which the ownership passes
/// see as its signature's function value and a link as its tuple of
/// captures (#2641). Each build makes that answer in the passes' view,
/// whichever asks first: a warm build loads the owned bodies from the
/// store, so its link asks first, and its re-emission of every reused
/// unit (`Units.checked`) makes the cold build's bytes.
#[test]
fn a_local_functions_closure_input_is_passed_alike_cold_and_warm() {
    /// `store` without its linked modules: a build links again.
    struct Unlinked<'a>(&'a dyn CacheStore);
    impl CacheStore for Unlinked<'_> {
        fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
            (kind != EntryKind::Link)
                .then(|| self.0.get(kind, key))
                .flatten()
        }
        fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
            if kind != EntryKind::Link {
                self.0.put(kind, key, bytes);
            }
        }
        fn touch(&self, kind: EntryKind, key: &Hash128) {
            self.0.touch(kind, key);
        }
    }
    let source = main_file(include_str!(
        "programs/emitted_unit_edit/local_closure_input.hd"
    ));
    let store = hd_testkit::warm_std_store();
    let cold = build(&Unlinked(&store), &source);
    assert!(own_emitted(&cold).contains(&"own/main/main"));
    let warm = build(&Unlinked(&store), &source);
    assert_eq!(own_emitted(&warm), Vec::<&str>::new());
    assert_eq!(
        warm.counters.units_reused,
        cold.counters.units_emitted.len()
    );
    assert_eq!(warm.wasm, cold.wasm);
}

/// The one file of `source`, as `main.hd`.
fn main_file(source: &str) -> Vec<(String, String)> {
    vec![("main.hd".to_owned(), source.to_owned())]
}

/// `use_a` calls `a` through a trait value and `use_b` calls `b`, a later
/// method of the same trait. Once a vtable keeps only the slots some call
/// through a trait value names (#2415, #2420), `b`'s slot index depends
/// on whether any call names `a`: an edit that takes away the only dyn
/// call of `a` must emit `use_b` again, and the warm module is the cold
/// build's of the edited source.
#[test]
fn removing_the_only_dyn_call_of_a_method_emits_the_dyn_calls_of_its_trait() {
    let source = include_str!("programs/emitted_unit_edit/two_dyn_callers.hd");
    // `use_a` returns 1: `a` loses its only call through `dyn Shape`.
    let edited = source.replacen("    s.a()", "    1", 1);
    assert_ne!(source, edited, "the edit applies");
    let store = hd_testkit::warm_std_store();
    build(&store, &main_file(source));
    let warm = build(&store, &main_file(&edited));
    let emitted = own_emitted(&warm);
    assert!(emitted.contains(&"own/main/use_a"), "{emitted:?}");
    assert!(emitted.contains(&"own/main/use_b"), "{emitted:?}");
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &main_file(&edited)).wasm
    );
}

/// `widen` makes no dyn call: it reads `Base`'s table from a `dyn Child`
/// table at the offset after `Child`'s own kept slots. Taking away the
/// only call of `extra` drops `Child`'s one slot, so that offset moves
/// from 4 to 0, and `widen` must be emitted again (its `callee_reps`
/// slot facts, `Collected::slot_facts`).
#[test]
fn dropping_a_child_traits_only_called_slot_emits_its_widenings_again() {
    let source = include_str!("programs/emitted_unit_edit/child_widening.hd");
    // `use_extra` returns 1: `extra` loses its only call.
    let edited = source.replacen("    c.extra()", "    1", 1);
    assert_ne!(source, edited, "the edit applies");
    let store = hd_testkit::warm_std_store();
    build(&store, &main_file(source));
    let warm = build(&store, &main_file(&edited));
    let emitted = own_emitted(&warm);
    assert!(emitted.contains(&"own/main/widen"), "{emitted:?}");
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &main_file(&edited)).wasm
    );
}

/// Which slots `T` keeps depends on every caller: without the only call of
/// `b`, the slot of `c` moves, so `call_c`, whose own body is the same, is
/// emitted again. `plain`, which touches no trait value, is not.
#[test]
fn dropping_another_functions_call_emits_a_dyn_caller_again() {
    let source = include_str!("programs/dyn_diamond_work/three_dyn_callers.hd");
    // `call_b` calls `a` instead: `b` loses its only call through `dyn T`.
    let edited = source.replacen("x.b()", "x.a()", 1);
    assert_ne!(source, edited, "the edit applies");
    let store = hd_testkit::warm_std_store();
    build(&store, &main_file(source));
    let warm = build(&store, &main_file(&edited));
    let emitted = own_emitted(&warm);
    assert!(emitted.contains(&"own/main/call_c"), "{emitted:?}");
    assert!(!emitted.contains(&"own/main/plain"), "{emitted:?}");
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &main_file(&edited)).wasm
    );
}

/// The program `declarations.hd`, with each of `edits` (`from`, `to`)
/// made once, built warm over its cold build: the units the warm build
/// emitted, after checking its module is the cold build's of the edited
/// source.
fn declarations_edit(edits: &[(&str, &str)]) -> Vec<String> {
    let source = include_str!("programs/emitted_unit_edit/declarations.hd");
    let mut edited = source.to_owned();
    for (from, to) in edits {
        let next = edited.replace(from, to);
        assert_ne!(next, edited, "the edit {from:?} applies");
        edited = next;
    }
    let store = hd_testkit::warm_std_store();
    build(&store, &main_file(source));
    let warm = build(&store, &main_file(&edited));
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &main_file(&edited)).wasm
    );
    own_emitted(&warm).into_iter().map(str::to_owned).collect()
}

/// A unit's key holds only the declarations its code reaches, so a
/// function no unit calls emits no unit again (#2423).
#[test]
fn adding_an_unused_function_emits_no_unit() {
    let emitted = declarations_edit(&[("#~ ", "")]);
    assert_eq!(emitted, Vec::<String>::new());
}

/// A field added to a struct changes the layout `area` reads, though its
/// body names the same fields: `area` is emitted again.
#[test]
fn a_field_added_to_a_used_struct_emits_its_readers() {
    let emitted = declarations_edit(&[("    h: i64", "    h: i64\n    d: i64 = 0")]);
    assert!(emitted.iter().any(|p| p == "own/main/area"), "{emitted:?}");
    assert!(
        !emitted.iter().any(|p| p == "own/main/twice"),
        "{emitted:?}"
    );
}

/// A callee's new signature emits it and its caller again, and nothing
/// that calls neither.
#[test]
fn a_used_callees_signature_change_emits_its_callers() {
    let emitted = declarations_edit(&[
        (
            "fn bump(x: i64) -> i64:",
            "fn bump(x: i64, by: i64 = 1) -> i64:",
        ),
        ("    x + 1", "    x + by"),
    ]);
    assert!(emitted.iter().any(|p| p == "own/main/bump"), "{emitted:?}");
    assert!(emitted.iter().any(|p| p == "own/main/twice"), "{emitted:?}");
    assert!(!emitted.iter().any(|p| p == "own/main/area"), "{emitted:?}");
}

/// An impl that names a type is reached from the type: `Shape` stops
/// being a copy type, so `area`, which takes one, is emitted again.
#[test]
fn an_impl_added_for_a_used_type_emits_its_users() {
    let emitted = declarations_edit(&[("#copy: ", "")]);
    assert!(emitted.iter().any(|p| p == "own/main/area"), "{emitted:?}");
    assert!(
        !emitted.iter().any(|p| p == "own/main/twice"),
        "{emitted:?}"
    );
}

/// The program of #2618: `n` functions no trait touches, one `*dyn Shape`
/// source `Sq` and, when `second`, another source `Ci`.
fn dyn_sources(n: usize, second: bool) -> Vec<(String, String)> {
    let mut s = String::from(
        "trait Shape:\n    fn area(&self) -> f64\n\n\
         struct Sq:\n    side: f64\nimpl Shape for Sq:\n    fn area(&self) -> f64: self.side * self.side\n\n\
         struct Ci:\n    r: f64\nimpl Shape for Ci:\n    fn area(&self) -> f64: self.r * self.r * 3.0\n\n\
         fn use_it(s: *dyn Shape) -> f64: s.area()\n\n",
    );
    for i in 0..n {
        let _ = writeln!(s, "fn step{i}(x: i64) -> i64: x + {i}");
    }
    s.push_str("pub fn main() -> void $ Console:\n    let mut s: i64 = 0\n");
    for i in 0..n {
        let _ = writeln!(s, "    s = s + step{i}({i})");
    }
    s.push_str("    println(\"${s} ${use_it(box(Sq { side: 2.0 }))}\")\n");
    if second {
        s.push_str("    println(\"${use_it(box(Ci { r: 2.0 }))}\")\n");
    }
    main_file(&s)
}

/// A second type converted to `*dyn Shape` changes the list of types a
/// `*dyn Shape` receiver may lend, which only the units that receive
/// through `Shape` read: the `step` functions keep their stored units, and
/// the warm module is the cold build's.
#[test]
fn a_second_dyn_source_emits_only_the_units_that_receive_through_the_trait() {
    let store = hd_testkit::warm_std_store();
    build(&store, &dyn_sources(40, false));
    let warm = build(&store, &dyn_sources(40, true));
    let emitted = own_emitted(&warm);
    assert!(emitted.len() <= 4, "{emitted:?}");
    assert!(
        !emitted.iter().any(|p| p.starts_with("own/main/step")),
        "{emitted:?}"
    );
    assert_eq!(
        warm.wasm,
        build(&hd_testkit::warm_std_store(), &dyn_sources(40, true)).wasm
    );
}

/// A package of two programs, `first` and `second`, which both call
/// `describe`, whose three strings the finish lowers to a lookup table of
/// their addresses (`tables::lower`), and `note`, whose body is `note`.
fn table_package(note: &str) -> Vec<(String, String)> {
    let table = "use std.meta.inline\n\n@inline(.Never)\npub fn describe(kind: usize, name: string) -> string:\n    kind_name := if kind == 0: \"each\" else if kind == 1: \"if\" else: \"unless\"\n    \"<$kind_name> $name\"\n";
    let notes =
        format!("use std.meta.inline\n\n@inline(.Never)\npub fn note() -> string:\n    {note}\n");
    let program = |tag: &str| {
        format!(
            "use pkg.table.describe\nuse pkg.notes.note\n\npub fn main() -> void $ Console:\n    for i in 0..3:\n        println(\"{tag} ${{describe(i, note())}}\")\n"
        )
    };
    vec![
        ("table.hd".into(), table.into()),
        ("notes.hd".into(), notes),
        ("first.hd".into(), program("first")),
        ("second.hd".into(), program("second")),
    ]
}

/// Program `entry` of `files`, optimized, on a pool of `threads`, or
/// serially for `None`.
fn build_entry(
    store: &dyn CacheStore,
    files: &[(String, String)],
    entry: &str,
    threads: Option<usize>,
) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let serial = hd_testkit::serial_host(&src, store);
    let host = hd_driver::Host {
        executor: threads.map_or(serial.executor, hd_driver::Executor::Pool),
        ..serial
    };
    let goal = Goal::Program {
        entry: entry.into(),
    };
    let packages = Packages {
        level: OptLevel::Optimized,
        ..Packages::default()
    };
    let out = build_packages(&host, "own", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// The store keys every entry by the compiler build (`toolchain_key`): a
/// build keyed as another compiler finds none of the first one's entries,
/// so it hits and misses each kind as often as a build on an empty store,
/// reuses no unit, and writes the same module; the first
/// compiler then misses nothing.
#[test]
fn another_compiler_build_misses_every_entry_and_writes_the_same_module() {
    let files = table_package("\"a\"");
    let build = |identity: &str, store: &dyn CacheStore| {
        hd_driver::testing::as_compiler(identity, || build_entry(store, &files, "first", None))
    };
    let store = MemoryStore::default();
    let first = build("hd test-a", &store);
    let other = build("hd test-b", &store);
    let empty = build("hd test-b", &MemoryStore::default());
    assert_ne!(other.toolchain, first.toolchain);
    assert_eq!(other.counters.hits, empty.counters.hits);
    assert_eq!(other.counters.misses, empty.counters.misses);
    assert_eq!(other.counters.units_reused, 0);
    assert_eq!(other.wasm, first.wasm);
    let again = build("hd test-a", &store);
    assert!(
        again.counters.misses.is_empty(),
        "{:?}",
        again.counters.misses
    );
    assert_eq!(again.wasm, first.wasm);
}

/// `goal` of `own`, which requires package `shape` of `shape` when it is
/// given, built for `hd build --release` (the release profile, optimized)
/// on a pool of `threads`, or serially for `None`, as `hd` builds with one
/// job.
fn build_release(
    store: &dyn CacheStore,
    (own, goal): (&MemorySources, &Goal),
    shape: Option<&MemorySources>,
    threads: Option<usize>,
) -> Output {
    let serial = hd_testkit::serial_host(own, store);
    let host = hd_driver::Host {
        executor: threads.map_or(serial.executor, hd_driver::Executor::Pool),
        ..serial
    };
    let mut packages = Packages {
        build_profile: hd_driver::BuildProfile::Release,
        level: OptLevel::Optimized,
        ..Packages::default()
    };
    if let Some(sources) = shape {
        packages.requires = vec![("shape".to_owned(), 1)];
        packages.deps = vec![hd_driver::Dependency {
            name: "shape".to_owned(),
            identity: "/w/shape".to_owned(),
            sources,
            requires: Vec::new(),
            fetched: false,
        }];
    }
    let out = build_packages(&host, "own", &packages, goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// Package `own`'s `main`, which calls `n` non-inlined functions of
/// package `shape` and its own `note`, whose body is `note`, built as
/// [`build_release`] builds.
fn build_dependent(store: &dyn CacheStore, n: usize, note: &str, threads: Option<usize>) -> Output {
    let mut shape = String::from("use std.meta.inline\n");
    for i in 0..n {
        let _ = write!(
            shape,
            "\n@inline(.Never)\npub fn step{i}(x: i64) -> List[i64]:\n    [x + {i}, x]\n"
        );
    }
    let mut dep = MemorySources::default();
    dep.insert("src/lib.hd", &shape);
    let names: Vec<String> = (0..n).map(|i| format!("step{i}")).collect();
    let mut main = format!(
        "use std.meta.inline\nuse dep.shape.{{{}}}\n",
        names.join(", ")
    );
    let _ = write!(
        main,
        "\n@inline(.Never)\nfn note() -> string:\n    {note}\n\npub fn main() -> void $ Console:\n    let s: usize = 0\n"
    );
    for i in 0..n {
        let _ = writeln!(main, "    s = s + step{i}({i}).len()");
    }
    main += "    println(\"$s ${note()}\")\n";
    let mut src = MemorySources::default();
    src.insert("main.hd", &main);
    let goal = Goal::Program {
        entry: "main".into(),
    };
    build_release(store, (&src, &goal), Some(&dep), threads)
}

/// A release link with one job emits each unit on its own thread, which
/// holds the closed-world mutation targets, and stored none of them. Now
/// each unit emits under the targets on any thread and the link's key
/// holds them: after an edit to `note`, a dependent package's link emits
/// `note` and `main`, which reads it, and takes every other unit, its
/// dependency's and std's, from the store, at one job and on a pool.
#[test]
fn a_one_job_release_edit_in_a_dependent_package_emits_only_its_readers() {
    let n = 20;
    for threads in [None, Some(4)] {
        let store = hd_testkit::warm_std_store();
        let cold = build_dependent(&store, n, "\"a\"", threads);
        assert_eq!(cold.counters.units_reused, 0, "{threads:?}");
        assert!(
            cold.counters.units_emitted.len() > n + 2,
            "{threads:?}: {:?}",
            cold.counters.units_emitted
        );
        let warm = build_dependent(&store, n, "\"b\"", threads);
        assert_eq!(
            warm.counters.units_emitted,
            ["own/main/main", "own/main/note"],
            "{threads:?}"
        );
        assert_eq!(
            warm.counters.units_reused,
            cold.counters.units_emitted.len() - 2,
            "{threads:?}"
        );
        let fresh = build_dependent(&hd_testkit::warm_std_store(), n, "\"b\"", threads);
        assert_eq!(warm.wasm, fresh.wasm, "{threads:?}");
    }
}

/// A unit emitted on a pool thread proves a read-only recursive type
/// acyclic, as one emitted on the link's own thread does (#935): the
/// release module of `pointer_calls.hd`'s functions is the same at one
/// job and on pools of 2 and 4.
#[test]
fn a_release_module_is_the_same_at_any_thread_count() {
    let mut src = MemorySources::default();
    src.insert(
        "main.hd",
        include_str!("programs/emitted_unit_edit/pointer_calls.hd"),
    );
    let goal = Goal::Fixture {
        modules: vec!["main".into()],
    };
    let build =
        |threads| build_release(&hd_testkit::warm_std_store(), (&src, &goal), None, threads);
    let serial = build(None);
    for threads in [2, 4] {
        assert_eq!(serial.wasm, build(Some(threads)).wasm, "{threads} threads");
    }
}

/// `n` structs `S0` .., each with `i + 1` integers before a list, so each
/// has a shape of its own and its own count shims, which `main` makes
/// and drops, then prints `note`.
fn shim_program(n: usize, note: &str) -> Vec<(String, String)> {
    let mut main = String::new();
    for i in 0..n {
        let _ = writeln!(main, "struct S{i}:");
        for k in 0..=i {
            let _ = writeln!(main, "    a{k}: i64");
        }
        main += "    xs: List[i64]\n\n";
    }
    main += "pub fn main() -> void $ Console:\n    let total: usize = 0\n";
    for i in 0..n {
        let fields: Vec<String> = (0..=i).map(|k| format!("a{k}: {k}")).collect();
        let _ = writeln!(
            main,
            "    s{i} := S{i} {{ {}, xs: [1, 2] }}\n    total = total + s{i}.xs.len()",
            fields.join(", ")
        );
    }
    let _ = writeln!(main, "    println(\"$total {note}\")");
    main_file(&main)
}

/// The link stores each count shim as a unit (#3342): an edit that
/// leaves every type as it was emits no shim, at 4 and at 16 shapes, and
/// the warm module is a cold build's.
#[test]
fn an_edit_that_keeps_the_types_emits_no_count_shim() {
    for n in [4, 16] {
        let store = hd_testkit::warm_std_store();
        let (cold, made) =
            hd_driver::wasm::work::count_shims_emitted(|| build(&store, &shim_program(n, "a")));
        assert!(made >= n as u64, "n = {n}: {made} shims at a cold build");
        let edited = shim_program(n, "b");
        let (warm, made) = hd_driver::wasm::work::count_shims_emitted(|| build(&store, &edited));
        assert_eq!(made, 0, "n = {n}: shims emitted at a warm build");
        assert_eq!(
            warm.wasm,
            build(&hd_testkit::warm_std_store(), &edited).wasm,
            "n = {n}"
        );
        assert!(cold.wasm.is_some());
    }
}

/// A link sends the emitter only the bodies of the units it emits, and the
/// emitter asks the program about the calls of no other (#3342): an edit of
/// `note` sends as many bodies at 8 functions as at 32, and a cold build one
/// for each function at least. The builds trust their cache hits: a verifying
/// build emits each reused unit again.
#[test]
fn a_warm_link_sends_the_bodies_of_the_units_it_emits_only() {
    let trusting = |store: &dyn CacheStore, files: &[(String, String)]| {
        let mut src = MemorySources::default();
        for (path, text) in files {
            src.insert(path, text);
        }
        let host = hd_testkit::serial_host(&src, store);
        let packages = Packages {
            cache_verification: CacheVerification::TrustValidated,
            ..Packages::default()
        };
        let goal = Goal::Program {
            entry: "main".into(),
        };
        build_packages(&host, "own", &packages, &goal)
    };
    let mut warm_sent = Vec::new();
    for n in [8, 32] {
        let store = hd_testkit::warm_std_store();
        let base = program(n, "\"a\"", "x + 1");
        let (cold, sent) = hd_driver::wasm::work::count_link_bodies(|| trusting(&store, &base));
        assert!(sent >= n as u64, "n = {n}: {sent} bodies cold");
        assert!(cold.wasm.is_some(), "{}", cold.render());
        let noted = program(n, "\"b\"", "x + 1");
        let (warm, sent) = hd_driver::wasm::work::count_link_bodies(|| trusting(&store, &noted));
        assert_eq!(warm.counters.units_emitted.len(), 2, "n = {n}");
        assert_eq!(
            warm.wasm,
            build(&hd_testkit::warm_std_store(), &noted).wasm,
            "n = {n}"
        );
        warm_sent.push(sent);
    }
    assert_eq!(warm_sent[0], warm_sent[1], "bodies at 8 and 32 functions");
}
