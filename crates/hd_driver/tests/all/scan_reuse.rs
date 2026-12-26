//! A dev build scans each body in the job that owns it (#3384,
//! `pkg.mono.scanning`): the collection asks for what the scans asked for,
//! which the store keeps with the owned forms, and none of those bodies goes
//! to it. So a rebuild scans only the instances an edit changed. Each warm
//! module is the cold build's.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::{CacheVerification, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

fn build(store: &MemoryStore, text: &str, cache_verification: CacheVerification) -> Output {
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
    let out = build_packages(&host, "own", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// `n` parts, each with an implementation, closures, a table, an omitted
/// argument, derived implementations and instances of generic functions of
/// its own; the first one's `make` adds `step`.
fn parts(n: usize, step: usize) -> String {
    let mut s = String::from(
        "trait Weigh:\n    fn weigh(&self) -> i32\n\n\
         fn total[T < Weigh](xs: &List[T], from: i32 = start()) -> i32:\n    \
             let sum = from\n    \
             for x in xs:\n        \
                 sum += x.weigh()\n    \
             sum\n\n\
         fn start() -> i32: 3\n\n\
         fn heavy(x: &dyn Weigh) -> bool: x.weigh() > 100\n\n",
    );
    for k in 0..n {
        let step = if k == 0 { step } else { 1 };
        let _ = write!(
            s,
            "@derive(Clone, Eq, Debug)\nstruct Part{k}:\n    x: i32\n    name: string\n\n\
             impl Weigh for Part{k}:\n    fn weigh(&self) -> i32: self.x + {k}\n\n\
             fn make{k}(x: i32) -> i32:\n    \
                 parts := [Part{k} {{ x, name: \"a\" }}, Part{k} {{ x: x + {step}, name: \"b\" }}]\n    \
                 names := [for p in &parts => p.name.clone()]\n    \
                 more := parts.iter().map(fn(p): p.x * x).fold(0, fn(a, b): a + b)\n    \
                 held := if heavy(&parts[0]) || parts.clone() == parts: 1 else: 0\n    \
                 _ := \"${{debug(&parts)}}\"\n    \
                 total(&parts) + more + held + i32(names.len())\n\n",
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let sum = 0\n");
    for k in 0..n {
        let _ = writeln!(s, "    sum += make{k}({k})");
    }
    s.push_str("    println(\"$sum\")\n");
    s
}

#[test]
fn a_build_sends_the_same_bodies_at_any_size() {
    let trust = CacheVerification::TrustValidated;
    let sent = [6, 24].map(|n| {
        let store = MemoryStore::default();
        let cold = build(&store, &parts(n, 1), trust);
        let warm = build(&store, &parts(n, 2), trust);
        let clean = build(&MemoryStore::default(), &parts(n, 2), trust);
        assert!(warm.wasm == clean.wasm, "n = {n}: another module");
        let made = &warm.counters;
        let owned = made.miss("owned") + made.uncached_owned;
        let cold = cold.counters.collected_bodies;
        (cold, made.collected_bodies, owned)
    });
    assert_eq!(sent[0], sent[1], "bodies sent, and owned after one edit");
}

/// `n` parts, each with a body the compiler writes for its type (`dbg`'s)
/// and one collection builds (a function reference's call). At `step` 3 the
/// first referenced function calls another.
fn written(n: usize, step: usize) -> String {
    let mut s = String::new();
    for k in 0..n {
        let step = if k == 0 { step } else { 1 };
        let x = if step == 3 { "x.pow(2)" } else { "x" };
        let _ = write!(
            s,
            "struct Part{k}:\n    x: i32\n\n\
             fn twice{k}(x: i32) -> i32: {x} * 2 + {k}\n\n\
             fn make{k}(x: i32) -> i32:\n    \
                 part := Part{k} {{ x }}\n    \
                 dbg(&part)\n    \
                 let f: fn(i32) -> i32 = twice{k}\n    \
                 part.x + [1, 2].iter().map(fn(v): f(*v)).sum() + {step}\n\n",
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let sum = 0\n");
    for k in 0..n {
        let _ = writeln!(s, "    sum += make{k}({k})");
    }
    s.push_str("    println(\"$sum\")\n");
    s
}

/// A body with no item and no instance of its own is written again in each
/// build, and owned only when it is new (`own::made`).
#[test]
fn an_edit_owns_no_written_body_again() {
    for trust in [CacheVerification::TrustValidated, CacheVerification::Always] {
        let owned = [4, 16].map(|n| {
            let store = MemoryStore::default();
            let cold = build(&store, &written(n, 1), trust);
            let warm = build(&store, &written(n, 2), trust);
            let clean = build(&MemoryStore::default(), &written(n, 2), trust);
            assert!(warm.wasm == clean.wasm, "n = {n}: another module");
            // What a reference's function asks for is not what the body made
            // for the reference does.
            let called = build(&store, &written(n, 3), trust);
            let clean = build(&MemoryStore::default(), &written(n, 3), trust);
            assert!(called.wasm == clean.wasm, "n = {n}: another module");
            let runs = |out: &Output| out.counters.miss("owned") + out.counters.uncached_owned;
            assert!(runs(&cold) > 2 * n, "n = {n}");
            runs(&warm)
        });
        assert_eq!(owned[0], owned[1], "bodies owned after one edit");
    }
}

/// A scan reads more than its instance's own body in each of these: the
/// edit changes that alone, and the caller's scan is no longer what it was.
const READS: &str = "\
use std.ops.Fn

trait Named:
    fn name(&self) -> string

struct Dog: pass

impl Named for Dog:
    fn name(&self) -> string: \"dog\"

fn scale(x: i32, by: i32 = factor()) -> i32: x * by

fn factor() -> i32: 2

fn call[F < Fn(i32) -> i32](f: F) -> i32: f(1) + f(2)

fn adder(a: i32, b: i32) -> i32:
    call(fn(x: i32): x + a)

fn evens(n: i32) -> impl Iterator[i32]:
    [for x in 0..n => x].into_iter().filter(fn(x: &i32): *x % 2 == 0)

fn sum(n: i32) -> i32:
    let sum = 0
    for x in evens(n):
        sum += x
    sum

trait Tell:
    fn tell(&self) -> string

impl Tell for &i32:
    fn tell(&self) -> string: \"shared\"

impl Tell for &mut i32:
    fn tell(&self) -> string: \"unique\"

fn look[T < Tell](x: T) -> string: \"seen\"

fn looks(n: i32) -> string:
    let mut m = n
    first := look(&m)
    second := look(&mut m)
    first + second

fn greet(x: &dyn Named) -> string: x.name()

pub fn main() -> void $ Console:
    println(\"${scale(3)} ${adder(1, 2)} ${sum(9)} ${looks(4)} ${greet(&Dog {})}\")
";

#[test]
fn an_edit_of_what_a_scan_read_is_seen() {
    let edits = [
        // A default's value.
        ("factor()) ->", "7) ->"),
        ("-> i32: 2\n", "-> i32: 5\n"),
        // What a closure that a generic function takes captures.
        ("x + a)", "x + a * b)"),
        // The type a function hides.
        (
            ".filter(fn(x: &i32): *x % 2 == 0)",
            ".map(fn(x: i32): x + 1)",
        ),
        // What a generic function can tell of its argument's type.
        ("\"seen\"", "x.tell()"),
        // An implementation of a type a caller names.
        ("struct Dog: pass", "@derive(Clone)\nstruct Dog: pass"),
        ("\"dog\"", "\"dog\" + \"s\""),
        // Nothing: every body moves in its file.
        ("trait Named:", "fn spare() -> i32: 1 + 2\n\ntrait Named:"),
    ];
    let mut clean = hd_base::HashMap::default();
    let mut check = |store: &MemoryStore, text: &str, to: &str, policy| {
        let clean = clean.entry(text.to_owned()).or_insert_with(|| {
            let trusting = CacheVerification::TrustValidated;
            build(&MemoryStore::default(), text, trusting).wasm
        });
        let warm = build(store, text, policy).wasm;
        assert!(warm == *clean, "`{to}`: another module");
    };
    let trusting = MemoryStore::default();
    let comparing = MemoryStore::default();
    build(&trusting, READS, CacheVerification::TrustValidated);
    build(&comparing, READS, CacheVerification::Always);
    let mut text = READS.to_owned();
    for (from, to) in edits {
        let next = text.replacen(from, to, 1);
        assert_ne!(next, text, "`{from}` is not there");
        // The edit alone, with the others before it, and back.
        for text in [&READS.replacen(from, to, 1), &next, &text] {
            check(&trusting, text, to, CacheVerification::TrustValidated);
        }
        // This build makes each kept scan again, and compares them.
        check(&comparing, &next, to, CacheVerification::Always);
        text = next;
    }
}
