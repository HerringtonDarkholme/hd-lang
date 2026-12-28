//! A dev build after an edit patches the module of the last link where the
//! program names what it did (#3384, `pkg.link.patch`). Each warm module is the
//! cold build's, whether the link patches or not.

use std::fmt::Write as _;

use hd_cache::CacheStore;
use hd_driver::{CacheVerification, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

fn build(store: &dyn CacheStore, text: &str, cache_verification: CacheVerification) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    let host = hd_testkit::serial_host(&src, store);
    let packages = Packages {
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

/// What each edit changes, in a program of `n` functions that is large enough
/// for its numbers to be spaced. Each has a text of its own, calls the next few
/// and goes through a trait, so its code names data, functions, table slots and
/// tables.
fn program(n: usize) -> String {
    let mut s = String::from(
        "\
use std.meta.inline

trait Named:
    fn name(&self) -> string
    fn size(&self) -> i32

struct First:
    label: string

struct Second:
    count: i32

impl Named for First:
    fn name(&self) -> string: self.label.clone()
    fn size(&self) -> i32: i32(self.label.len())

impl Named for Second:
    fn name(&self) -> string: \"second ${self.count}\"
    fn size(&self) -> i32: self.count

let GREETING: string = \"hello there\"

@inline(.Never)
fn rare(x: i32) -> i32:
    let sum = x
    for k in 0..x:
        sum += k * x
        if sum > 1000:
            sum -= 999
    sum

fn work(x: i32) -> i32:
    let sum = x + 40
    let mut all: List[string] = [\"one\", \"two\"]
    for k in 0..x:
        sum += k * 2
        all.push(\"number $k\")
    if sum > 1_000_000:
        panic(\"too large a sum\")
    sum + i32(all.len())

pub fn main() -> void $ Console:
    let sum = work(5) + rare(3)
",
    );
    for k in 0..n {
        let _ = writeln!(s, "    sum += run{k}({k}, 3)");
    }
    s.push_str("    println(\"$sum $GREETING\")\n\n");
    for k in 0..n {
        let next = (k + 1) % n;
        let of = ["First { label: \"t\" }", "Second { count: x }"][k % 2];
        let _ = write!(
            s,
            "fn run{k}(x: i32, depth: i32) -> i32:\n    \
                 let of: *dyn Named = box({of})\n    \
                 let sum = of.size()\n    \
                 if depth > 0:\n        \
                     sum += run{next}(x, depth - 1)\n    \
                 if of.name() == \"nothing {k}\":\n        \
                     sum += {k}\n    \
                 for j in 0..depth:\n        \
                     sum += j * x\n    \
                 sum\n\n",
        );
    }
    s
}

/// Edits of [`program`], each list one after another, that leave it with what it
/// had: the link patches the last module.
const PATCHED: &[&[(&str, &str)]] = &[
    &[
        ("x + 40", "x + 41"),
        ("k * 2", "k - 2"),
        ("[\"one\", \"two\"]", "[\"one\"]"),
        ("\"too large a sum\"", "\"a sum that is much too large\""),
    ],
    &[
        // Its code moves in its file too, and has more lines.
        (
            "fn work(x: i32) -> i32:\n",
            "# A comment.\n\nfn work(x: i32) -> i32:\n    let y = x\n    y += 1\n    y -= 1\n",
        ),
        (
            "[\"one\", \"two\"]",
            "[\"one\", \"two\", \"two\", \"three\"]",
        ),
        // Calls of what the program calls elsewhere, one more and one less.
        ("x + 40", "x + 40 + rare(x) + rare(2)"),
        ("work(5) + rare(3)", "work(5)"),
    ],
];

/// Edits that change more: what a binding holds and who reads it, what the
/// program has, and code that others copy.
const LINKED: &[(&str, &str)] = &[
    ("hello there", "hello, you there"),
    (
        "sum + i32(all.len())",
        "sum + i32(all.len() + GREETING.len())",
    ),
    ("sum + i32(all.len())", "sum + i32(all.capacity())"),
    ("work(5) + rare(3)", "work(5)"),
    (
        "self.count\n\nlet GREETING",
        "self.count + 1\n\nlet GREETING",
    ),
];

fn edited(text: &str, (from, to): (&str, &str)) -> String {
    let edited = text.replacen(from, to, 1);
    assert_ne!(edited, text, "`{from}` is not there");
    edited
}

/// cost: thirteen edits of a program of 1100 functions, and three clean builds.
#[test]
fn a_patched_module_is_a_clean_builds() {
    let trust = CacheVerification::TrustValidated;
    let program = program(1100);
    let store = hd_testkit::warm_std_store();
    let all = build(&store, &program, trust).counters.linked_functions;
    assert!(all > 1024, "a program of {all} functions");
    let mut last = String::new();
    for edits in PATCHED {
        let mut text = program.clone();
        let mut module = None;
        for &(from, to) in *edits {
            text = edited(&text, (from, to));
            let warm = build(&store, &text, trust);
            let wrote = warm.counters.linked_functions;
            assert!(wrote < 10, "`{to}`: {wrote} of {all} functions");
            module = warm.wasm;
        }
        let clean = build(&hd_testkit::warm_std_store(), &text, trust);
        assert!(module == clean.wasm, "another module after {edits:?}");
        last = text;
    }
    // This one compares the patch with a link from the units.
    build(
        &store,
        &edited(&last, ("1_000_000", "2_000_000")),
        CacheVerification::Always,
    );
    for &(from, to) in LINKED {
        let warm = build(&store, &edited(&program, (from, to)), trust);
        let wrote = warm.counters.linked_functions;
        assert!(wrote > 1024, "`{to}`: {wrote} of {all} functions");
    }
}

/// An edit of one function writes that one, whatever the program's size, and the
/// edits after it do too: each patches the last whole link.
#[test]
fn an_edit_writes_one_function_at_any_size() {
    let trust = CacheVerification::TrustValidated;
    for n in [1100, 2200] {
        let text = program(n);
        let store = hd_testkit::warm_std_store();
        assert!(build(&store, &text, trust).counters.linked_functions > n);
        for step in 41..43 {
            let edited = text.replacen("x + 40", &format!("x + {step}"), 1);
            let warm = build(&store, &edited, trust);
            assert_eq!(warm.counters.linked_functions, 1, "n = {n}");
        }
    }
}
