//! A build after an edit takes the program that the last build collected where
//! each question of that collection still has its answer (#3384,
//! `hd_driver::recollect`). Each warm module is the cold build's, whether the
//! edit changes what its function asks for or not.

use std::fmt::Write as _;

use hd_cache::CacheStore;
use hd_driver::{
    BuildProfile, CacheVerification, Goal, OptLevel, Output, Packages, build_packages,
};
use hd_project::MemorySources;

fn build(
    store: &dyn CacheStore,
    text: &str,
    build_profile: BuildProfile,
    cache_verification: CacheVerification,
) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    let host = hd_testkit::serial_host(&src, store);
    let level = match build_profile {
        BuildProfile::Release => OptLevel::Optimized,
        BuildProfile::Checked => OptLevel::Dev,
    };
    let packages = Packages {
        build_profile,
        level,
        cache_verification,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "again", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// `n` functions, each with a type, a generated body, a closure and a text of
/// its own; the first one adds `step`.
fn functions(n: usize, step: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let sum: i32 = 0\n");
    for k in 0..n {
        let _ = writeln!(s, "    sum += run{k}({k})");
    }
    s.push_str("    println(\"$sum\")\n\n");
    for k in 0..n {
        let step = if k == 0 { step } else { 1 };
        let _ = write!(
            s,
            "@derive(Clone, Eq)\nstruct Part{k}:\n    x: i32\n    name: string\n\n\
             fn run{k}(x: i32) -> i32:\n    \
                 parts := [(Part{k} {{ x, name: \"a{k}\" }}, x + {step})]\n    \
                 same := if parts.clone() == parts: 1 else: 0\n    \
                 parts.iter().map(fn(p): p._0.x * p._1).fold(same, fn(a, b): a + b)\n\n",
        );
    }
    s
}

/// An edit of a constant asks no body of the collection at any size, and a few
/// questions for each function.
#[test]
fn an_edit_of_a_constant_collects_nothing_at_any_size() {
    for (profile, per_function) in [(BuildProfile::Checked, 12), (BuildProfile::Release, 2)] {
        let asked = [5, 20].map(|n| {
            let trust = CacheVerification::TrustValidated;
            let store = hd_testkit::warm_std_store();
            let cold = build(&store, &functions(n, 1), profile, trust);
            assert_eq!(cold.counters.collected_again, 0);
            let (warm, asked) = hd_driver::work::count_stage_asks(|| {
                build(&store, &functions(n, 2), profile, trust)
            });
            let made = &warm.counters;
            assert_eq!((made.collected_again, made.collected_bodies), (1, 0));
            let clean = hd_testkit::warm_std_store();
            let clean = build(&clean, &functions(n, 2), profile, trust);
            assert!(warm.wasm == clean.wasm, "n = {n}: another module");
            asked
        });
        // The questions that the last collection asked, and no body.
        assert!(
            asked[1] <= asked[0] + 15 * per_function,
            "questions of an edit: {asked:?}"
        );
    }
}

const PROGRAM: &str = "\
use std.meta.inline

trait Named:
    fn name(&self) -> string
    fn loud(&self) -> string: self.name() + \"!\"

@derive(Clone, Eq, Debug)
struct Point:
    x: i32
    y: i32

@derive(Clone)
struct Held[T]:
    value: T

impl Named for Point:
    fn name(&self) -> string: \"point\"

fn greet(x: &dyn Named) -> string: x.loud()

fn copies() -> usize:
    pairs := [(Point { x: 1, y: 2 }, Held { value: 7 })]
    pairs.clone().len()

fn work(n: i32) -> i32:
    let sum = n + 40
    for k in 0..n:
        sum += k * 2
    sum

@inline(.Never)
fn unused(n: i32) -> i32: n + 1

pub fn main() -> void $ Console:
    point := Point { x: 1, y: 2 }
    println(greet(&point))
    println(\"${work(5)} ${copies()}\")
";

/// Edits of [`PROGRAM`], each with whether the program stays that of the last
/// collection.
const EDITS: &[(&str, &str, bool)] = &[
    // The body asks for the same.
    ("n + 40", "n + 41", true),
    ("k * 2", "k - 2", true),
    ("\"point\"", "\"a point\"", true),
    // Its code moves in its file too.
    (
        "fn work(n: i32) -> i32:\n    let sum = n + 40",
        "# A comment.\n\nfn work(n: i32) -> i32:\n    let sum = n + 42",
        true,
    ),
    // It asks for more, for less, or for another.
    ("    sum\n\n@inline", "    unused(sum)\n\n@inline", false),
    ("    println(greet(&point))\n", "", false),
    ("println(greet(&point))", "println(debug(&point))", false),
    ("for k in 0..n", "for k in [1, 2, 3]", false),
    // What an instance is made of is gone, or is another.
    (
        "    pairs := [(Point { x: 1, y: 2 }, Held { value: 7 })]\n    pairs.clone().len()",
        "    pairs := [(Point { x: 1, y: 2 }, Held { value: true })]\n    pairs.clone().len()",
        false,
    ),
    (
        "@derive(Clone)\nstruct Held[T]:\n    value: T",
        "struct Held[T]:\n    value: T\n\n\
         impl[T < Clone] Clone for Held[T]:\n    \
             fn clone(&self) -> Self: Held { value: self.value.clone() }",
        false,
    ),
    ("    y: i32\n", "    y: i64\n", false),
    (
        "    fn name(&self) -> string: \"point\"",
        "    fn name(&self) -> string: \"point\"\n    fn loud(&self) -> string: \"POINT\"",
        false,
    ),
    (
        "@inline(.Never)\nfn unused(n: i32) -> i32: n + 1\n\n",
        "",
        false,
    ),
];

/// The edits that take away what a kept instance names: the last collection's
/// instances are looked for before its questions are asked.
const GONE: &[(&str, &str)] = &[
    (
        "@derive(Clone)\nstruct Held[T]:\n    value: T",
        "struct Held:\n    value: i32",
    ),
    (
        "    pairs := [(Point { x: 1, y: 2 }, Held { value: 7 })]\n    pairs.clone().len()",
        "    pairs := [(Point { x: 1, y: 2 }, Held { value: 7 })]\n    pairs.len()",
    ),
];

fn check(profile: BuildProfile) {
    let trust = CacheVerification::TrustValidated;
    let clean = |text: &str| build(&hd_testkit::warm_std_store(), text, profile, trust).wasm;
    let store = hd_testkit::warm_std_store();
    let first = clean(PROGRAM);
    build(&store, PROGRAM, profile, trust);
    for &(from, to, again) in EDITS {
        let text = PROGRAM.replacen(from, to, 1);
        assert_ne!(text, PROGRAM, "`{from}` is not there");
        // This one compares each answer of the store with making it again.
        for policy in [trust, CacheVerification::Always] {
            let warm = build(&store, &text, profile, policy);
            assert!(warm.wasm == clean(&text), "`{to}`: another module");
            if policy == trust {
                assert_eq!(warm.counters.collected_again, usize::from(again), "`{to}`");
            }
            let back = build(&store, PROGRAM, profile, trust);
            assert!(back.wasm == first, "back from `{to}`: another module");
        }
    }
    let text = (GONE.iter()).fold(PROGRAM.to_owned(), |text, (from, to)| {
        assert!(text.contains(from), "`{from}` is not there");
        text.replacen(from, to, 1)
    });
    let warm = build(&store, &text, profile, trust);
    assert!(
        warm.wasm == clean(&text),
        "without `Held[T]`: another module"
    );
}

#[test]
fn each_edit_gives_the_cold_module() {
    check(BuildProfile::Checked);
}

#[test]
fn each_release_edit_gives_the_cold_module() {
    check(BuildProfile::Release);
}
