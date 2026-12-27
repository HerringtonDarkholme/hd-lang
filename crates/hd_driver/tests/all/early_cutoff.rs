//! Early cutoff in the check keys (#2986, `crates/hd_cache/DESIGN.md`
//! §5.3): a public signature edit in `a` rechecks `a` and the modules
//! that use it, not a module two uses away whose unit between keeps its
//! interface. What such a module can still observe of `a`, a type the
//! unit between names, a trait impl, a re-export, a default argument,
//! rechecks it, as does a module a namespace path reaches. The keys
//! walk the unit graph once a run.

use std::collections::BTreeSet;

use hd_cache::CacheStore;
use hd_driver::{Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

fn check(store: &dyn CacheStore, files: &[(&str, &str)]) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    build_packages(&host, "app", &Packages::default(), &Goal::Analyze)
}

/// The modules a check of `files` rechecks after replacing `from`
/// with `to` in `src/a.hd`, with that run's rendered diagnostics.
fn after_edit(files: &[(&str, &str)], from: &str, to: &str) -> (Vec<String>, String) {
    let out = edited_run(files, from, to);
    (out.counters.modules_checked.clone(), out.render())
}

/// The warm check of `files` after replacing `from` with `to` in
/// `src/a.hd`.
fn edited_run(files: &[(&str, &str)], from: &str, to: &str) -> Output {
    let store = hd_testkit::warm_std_store();
    let cold = check(&store, files);
    let warm = check(&store, files);
    assert!(
        warm.counters.modules_checked.is_empty(),
        "{}",
        cold.render()
    );
    // The interfaces come from their rows.
    assert!(warm.counters.ifaces_built.is_empty());
    let a = files.iter().find(|(p, _)| *p == "src/a.hd").expect("a").1;
    assert!(a.contains(from), "{from}");
    let edited = a.replace(from, to);
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|&(p, t)| (p, if p == "src/a.hd" { edited.as_str() } else { t }))
        .collect();
    check(&store, &files)
}

const LIB: &str = include_str!("programs/early_cutoff/lib.hd");

const A: &str = include_str!("programs/early_cutoff/a.hd");

/// A fixture of this test's programs.
macro_rules! program {
    ($name:literal) => {
        include_str!(concat!("programs/early_cutoff/", $name, ".hd"))
    };
}

#[test]
fn a_signature_edit_rechecks_its_module_and_direct_users_only() {
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("bridge_b")),
        ("src/c.hd", program!("bridge_c")),
        ("src/lib.hd", LIB),
    ];
    let store = hd_testkit::warm_std_store();
    let cold = check(&store, &files);
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    assert_eq!(
        cold.counters.modules_checked,
        ["app", "app.a", "app.b", "app.c"]
    );
    let (checked, _) = after_edit(
        &files,
        "shape(x: i32) -> i32",
        "shape(x: i32, extra: i32 = 0) -> i32",
    );
    assert_eq!(checked, ["app.a", "app.b"]);
    // A body edit rechecks the module alone.
    let (checked, _) = after_edit(&files, "x + 1", "x + 2");
    assert_eq!(checked, ["app.a"]);
}

#[test]
fn a_signature_edit_rechecks_the_headers_of_its_unit_and_direct_users_only() {
    // `c`'s and the root's header checks read `b`'s interface, which
    // keeps its `api_hash`, so their findings are reused.
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("bridge_b")),
        ("src/c.hd", program!("bridge_c")),
        ("src/lib.hd", LIB),
    ];
    let out = edited_run(
        &files,
        "shape(x: i32) -> i32",
        "shape(x: i32, extra: i32 = 0) -> i32",
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert_eq!(
        out.counters.computed("HeaderCheck"),
        2,
        "{:?}",
        out.counters.parts_computed
    );
}

#[test]
fn a_trait_impl_rechecks_a_header_two_uses_away() {
    // `c`'s signature needs `i64: Twice`, which only `a`'s impl gives;
    // `c` reaches the trait through `b`'s re-export.
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("header_b")),
        ("src/c.hd", program!("header_c")),
        ("src/lib.hd", LIB),
    ];
    let store = hd_testkit::warm_std_store();
    let cold = check(&store, &files);
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    let out = edited_run(&files, program!("twice_impl"), "");
    let render = out.render();
    assert!(
        render.contains("unsatisfied-trait-bound") && render.contains("src/c.hd"),
        "{render}"
    );
}

#[test]
fn a_type_the_unit_between_names_carries_no_free_function_edit() {
    // `b`'s interface names `a.Point`, which `c` reads through it, but
    // not `a.shape`: the recheck-precision package's shape.
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("point_b")),
        ("src/c.hd", program!("point_c")),
        ("src/lib.hd", LIB),
    ];
    let (checked, _) = after_edit(
        &files,
        "shape(x: i32) -> i32",
        "shape(x: i32, extra: i32 = 0) -> i32",
    );
    assert_eq!(checked, ["app.a", "app.b"]);
}

#[test]
fn a_type_the_unit_between_names_rechecks_a_user_two_uses_away() {
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("field_b")),
        ("src/c.hd", program!("field_c")),
        ("src/lib.hd", LIB),
    ];
    let (checked, render) = after_edit(&files, "pub x: i64", "pub x: i32");
    assert!(
        checked.contains(&"app.c".to_owned()),
        "{checked:?}\n{render}"
    );
}

#[test]
fn a_trait_impl_rechecks_a_user_that_never_names_its_unit() {
    // `c` names nothing of `a`, but the hint of its failed method call
    // reads `a`'s impl for `i64` (`names.method-lookup.hint.use`).
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("bridge_b")),
        ("src/c.hd", program!("twice_c")),
        ("src/lib.hd", LIB),
    ];
    let store = hd_testkit::warm_std_store();
    let cold = check(&store, &files);
    assert!(
        cold.render().contains("`Twice` supplies it"),
        "{}",
        cold.render()
    );
    let (checked, render) = after_edit(&files, program!("twice_impl"), "");
    assert!(
        checked.contains(&"app.c".to_owned()),
        "{checked:?}\n{render}"
    );
    assert!(!render.contains("`Twice` supplies it"), "{render}");
    // A free function's signature is not such a part.
    let (checked, _) = after_edit(
        &files,
        "shape(x: i32) -> i32",
        "shape(x: i32, extra: i32 = 0) -> i32",
    );
    assert_eq!(checked, ["app.a", "app.b"]);
}

#[test]
fn a_re_exported_signature_rechecks_the_users_of_the_re_export() {
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("reexport_b")),
        ("src/c.hd", program!("reexport_c")),
        ("src/lib.hd", LIB),
    ];
    let (checked, render) = after_edit(
        &files,
        "shape(x: i32) -> i32",
        "shape(x: i32, extra: i32) -> i32",
    );
    assert!(
        checked.contains(&"app.c".to_owned()),
        "{checked:?}\n{render}"
    );
    assert!(render.contains("argument-count"), "{render}");
}

#[test]
fn a_default_argument_rechecks_a_caller_two_uses_away() {
    let files = [
        ("src/a.hd", A),
        ("src/b.hd", program!("opts_b")),
        ("src/c.hd", program!("opts_c")),
        ("src/lib.hd", LIB),
    ];
    let (checked, render) = after_edit(&files, "by: i64 = 2", "by: i64");
    assert!(
        checked.contains(&"app.c".to_owned()),
        "{checked:?}\n{render}"
    );
    assert!(render.contains("error"), "{render}");
}

#[test]
fn a_namespace_path_rechecks_when_a_module_it_reaches_changes() {
    // `user` reaches `a` only through the root namespace, whose unit uses
    // every library module of the package.
    let files = [
        ("src/a.hd", program!("namespace_a")),
        ("src/lib.hd", program!("namespace_lib")),
        ("src/user.hd", program!("namespace_user")),
    ];
    let (checked, render) = after_edit(&files, "num_suffix, str_prefix", "str_prefix");
    assert!(
        checked.contains(&"app.user".to_owned()),
        "{checked:?}\n{render}"
    );
}

/// A chain of `n` modules, each using the one before, and one module
/// that uses all of them.
fn graph(n: usize) -> Vec<(String, String)> {
    let mut files = vec![(
        "src/m0.hd".to_owned(),
        "pub fn step0() -> i64:\n    0\n".to_owned(),
    )];
    for i in 1..n {
        files.push((
            format!("src/m{i}.hd"),
            format!(
                "use pkg.m{p}.step{p}\npub fn step{i}() -> i64:\n    step{p}() + 1\n",
                p = i - 1
            ),
        ));
    }
    let uses: Vec<String> = (0..n).map(|i| format!("use pkg.m{i}.step{i}\n")).collect();
    let uses = uses.concat();
    let sum: Vec<String> = (0..n).map(|i| format!("step{i}()")).collect();
    files.push((
        "src/lib.hd".to_owned(),
        format!("{uses}pub fn run() -> i64:\n    {}\n", sum.join(" + ")),
    ));
    files
}

#[test]
fn the_check_keys_walk_the_unit_graph_once() {
    let steps = |n: usize| {
        let files = graph(n);
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let out = check(&hd_testkit::warm_std_store(), &files);
        assert!(!out.diags.has_errors(), "{}", out.render());
        out.counters.key_steps
    };
    // Units and edges grow by a constant per module, so doubling the
    // modules doubles the steps they add; std's part is in every run.
    let (s1, s2, s4) = (steps(100), steps(200), steps(400));
    let (d1, d2) = (s2 - s1, s4 - s2);
    assert!(d1 > 0 && d2 <= 2 * d1 + d1 / 10, "{s1} -> {s2} -> {s4}");
}

/// A package whose modules each read `a` in a way of its own: by a name, by
/// another, through a re-export under a new name, and as a namespace.
const NAMES: [(&str, &str); 7] = [
    ("src/a.hd", program!("names_a")),
    ("src/again.hd", program!("names_again")),
    ("src/lib.hd", program!("names_lib")),
    ("src/other.hd", program!("names_other")),
    ("src/space.hd", program!("names_space")),
    ("src/through.hd", program!("names_through")),
    ("src/used.hd", program!("names_used")),
];

const FRESH: &str = "\npub fn fresh(x: i32) -> i32:\n    x\n";

#[test]
fn an_edit_rechecks_only_the_modules_that_name_what_it_changes() {
    let last = "fn hidden(x: i32) -> i32:\n    x + 3\n";
    let added = format!("{last}{FRESH}");
    let private = added.replace("\npub fn fresh", "\nfn fresh");
    for (from, to, users) in [
        // No use spells a new name, but a path through the namespace may.
        (last, added.as_str(), &["space"][..]),
        (last, &private, &[]),
        (
            "used(x: i32)",
            "used(x: i32, y: i32 = 0)",
            &["space", "used"],
        ),
        (
            "other(x: i32)",
            "other(x: i32, y: i32 = 0)",
            &["again", "other", "space", "through"],
        ),
        ("SIZE: i64 = 4", "SIZE: i64 = 5", &[]),
    ] {
        let out = edited_run(&NAMES, from, to);
        assert!(!out.diags.has_errors(), "{}", out.render());
        let mut expected = vec!["app.a".to_owned()];
        expected.extend(users.iter().map(|m| format!("app.{m}")));
        assert_eq!(out.counters.modules_checked, expected, "{to}");
        // No other interface reads a function that its headers do not name.
        assert!(
            !out.counters.ifaces_built.iter().any(|u| u == "app"),
            "{to}"
        );
    }
}

#[test]
fn each_edit_of_a_name_reports_what_a_clean_run_does() {
    let mut files = NAMES.to_vec();
    files.push(("src/hint.hd", program!("names_hint")));
    let store = hd_testkit::warm_std_store();
    let mut a = program!("names_a").to_owned();
    let mut reported = Vec::new();
    // Each edit is of what the one before left.
    for (from, to) in [
        ("", ""),
        // A nearer name than the hint of `hint` had, then the name itself.
        (
            "pub fn other",
            "pub fn otharr(x: i32) -> i32:\n    x\n\npub fn other",
        ),
        ("pub fn otharr", "pub fn othar"),
        ("pub fn othar(", "fn othar("),
        ("fn othar(", "fn gone("),
        // A name that others read goes private, then goes, then is another kind
        // of declaration.
        ("pub fn used", "fn used"),
        ("fn used", "fn unused"),
        (
            "fn unused(x: i32) -> i32:\n    x + 1",
            "pub struct used:\n    pub x: i32",
        ),
        (
            "pub struct used:\n    pub x: i32",
            "pub fn used(x: i64) -> i32:\n    i32(x)",
        ),
        (
            "pub fn used(x: i64) -> i32:\n    i32(x)",
            "pub fn used(x: i32) -> i32:\n    x",
        ),
        ("pub let SIZE: i64 = 4", "pub let SIZE: i32 = 4"),
        ("pub let SIZE: i32 = 4", "pub let SIZE: i64 = 4"),
    ] {
        assert!(a.contains(from), "{from}");
        a = a.replacen(from, to, 1);
        let mut now = files.clone();
        now[0].1 = &a;
        let warm = check(&store, &now);
        let clean = check(&hd_testkit::warm_std_store(), &now);
        assert_eq!(warm.render(), clean.render(), "{a}");
        reported.push(warm.render());
    }
    reported.dedup();
    assert!(reported.len() > 8, "{reported:#?}");
}

/// A package whose modules each read the types of `a` in a way of its own: by
/// name, by a field two uses away, by a method there, and by a trait.
const TYPES: [(&str, &str); 8] = [
    ("src/a.hd", program!("types_a")),
    ("src/alone.hd", program!("types_alone")),
    ("src/between.hd", program!("types_between")),
    ("src/calls.hd", program!("types_calls")),
    ("src/derived.hd", program!("types_derived")),
    ("src/field.hd", program!("types_field")),
    ("src/lib.hd", program!("types_lib")),
    ("src/solves.hd", program!("types_solves")),
];

/// One edit of `a` in [`TYPES`]: what it replaces, with what, and the modules
/// besides `a` that it rechecks.
type Edit = (&'static str, &'static str, Vec<&'static str>);

/// The edits of a file of them: each is a line of `@@` with those modules and,
/// after a `#`, a note; then what it replaces, a line of `==`, and with what.
fn edits(text: &'static str) -> Vec<Edit> {
    let edits = text.split("@@").skip(1).map(|edit| {
        let (head, edit) = edit.split_once('\n').expect("a head line");
        let (from, to) = edit.split_once("\n==\n").expect("two texts");
        let users = head.split('#').next().expect("the first part");
        let to = to.strip_suffix('\n').expect("a last line");
        (from, to, users.split_whitespace().collect())
    });
    edits.collect()
}

/// The edits that leave every module without an error.
fn right_edits() -> Vec<Edit> {
    edits(include_str!("programs/early_cutoff/types_edits.txt"))
}

#[test]
fn an_edit_of_a_type_rechecks_only_the_modules_that_it_leads_to() {
    for (from, to, users) in right_edits() {
        let out = edited_run(&TYPES, from, to);
        assert!(!out.diags.has_errors(), "{to}: {}", out.render());
        let mut expected = vec!["app.a".to_owned()];
        expected.extend(users.iter().map(|m| format!("app.{m}")));
        assert_eq!(out.counters.modules_checked, expected, "{to}");
    }
}

/// The `check` entries that builds put, which must agree on every key.
fn agree(warm: &hd_cache::MemoryStore, clean: &hd_cache::MemoryStore, what: &str) -> usize {
    let mut shared = 0;
    for (kind, key) in clean.drain_new() {
        if kind != hd_cache::EntryKind::Check {
            continue;
        }
        let Some(kept) = warm.get(kind, &key) else {
            continue;
        };
        shared += 1;
        assert!(
            Some(kept) == clean.get(kind, &key),
            "an entry of one key differs from a clean run's: {what}"
        );
    }
    shared
}

/// Each edit alone, then every edit on top of those before it, over a store
/// that keeps what each run left: what a run reuses is what a clean run makes.
#[test]
fn each_edit_of_a_type_leaves_what_a_clean_run_does() {
    let mut files = TYPES.to_vec();
    files.push(("src/wrong.hd", program!("types_wrong")));
    let base = program!("types_a");
    let more = edits(include_str!("programs/early_cutoff/types_errors.txt"));
    let unchanged = ("", "", Vec::new());
    let edits = std::iter::once(unchanged).chain(right_edits()).chain(more);
    let store = hd_testkit::warm_std_store();
    let (mut a, mut shared, mut reported) = (base.to_owned(), 0, BTreeSet::new());
    for (from, to, _) in edits {
        let grown = a.replacen(from, to, 1);
        for text in [base.replacen(from, to, 1), grown.clone()] {
            let mut now = files.clone();
            now[0].1 = &text;
            let warm = check(&store, &now);
            let empty = hd_testkit::warm_std_store();
            let clean = check(&empty, &now);
            assert_eq!(warm.render(), clean.render(), "{text}");
            shared += agree(store.memory(), empty.memory(), &text);
            reported.insert(warm.render());
        }
        a = grown;
    }
    assert!(shared > 100, "{shared}");
    assert!(reported.len() > 8, "{reported:#?}");
}
