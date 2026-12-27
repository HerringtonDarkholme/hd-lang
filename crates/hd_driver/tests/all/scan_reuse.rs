//! A build scans each body in the job that owns it (#3384,
//! `pkg.mono.scanning`): the collection asks for what the scans asked for,
//! which the store keeps with the owned forms, and none of those bodies goes
//! to it. So a rebuild scans only the instances an edit changed, and leaves
//! the other owned forms in their bytes. Each warm module is the cold build's.

use std::fmt::Write as _;

use hd_cache::CacheStore;
use hd_driver::{
    BuildProfile, CacheVerification, Goal, OptLevel, Output, Packages, build_packages,
};
use hd_project::MemorySources;

fn build(store: &dyn CacheStore, text: &str, cache_verification: CacheVerification) -> Output {
    build_with(store, text, cache_verification, BuildProfile::Checked)
}

fn build_with(
    store: &dyn CacheStore,
    text: &str,
    cache_verification: CacheVerification,
    build_profile: BuildProfile,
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
        let store = hd_testkit::warm_std_store();
        let cold = build(&store, &parts(n, 1), trust);
        let warm = build(&store, &parts(n, 2), trust);
        let clean = build(&hd_testkit::warm_std_store(), &parts(n, 2), trust);
        assert!(warm.wasm == clean.wasm, "n = {n}: another module");
        let made = &warm.counters;
        let owned = made.miss("owned") + made.uncached_owned;
        let cold = cold.counters.collected_bodies;
        (cold, made.collected_bodies, owned)
    });
    assert_eq!(sent[0], sent[1], "bodies sent, and owned after one edit");
}

/// Writes a program of some parts, of which one adds a step.
type Text = fn(usize, usize) -> String;

/// A release build too, where which copy of its callee a call runs is the
/// choice of both bodies: a kept scan says what the call offers. The job that
/// makes a body's exclusive copy keeps its scan too. Only the copies that take
/// values are scanned where collection makes them, so a rebuild sends what a
/// cold build does. A dev build of this `hd` decodes each owned form it takes, to
/// verify it, so only this one counts those. One question of collection covers
/// the copies of all functions a body calls, so an edit asks no more for each.
#[test]
fn a_release_edit_scans_what_it_changed() {
    let trust = CacheVerification::TrustValidated;
    let release = |store: &dyn CacheStore, text: &str, policy| {
        build_with(store, text, policy, BuildProfile::Release)
    };
    // Each with how many exclusive copies a part has at least, and how many
    // questions a part it does not change adds to an edit.
    for (program, copies, per_part) in [(parts as Text, 0, 8), (lent, 0, 1), (relying, 1, 1)] {
        let mut asked = Vec::new();
        let sent = [6, 24].map(|n| {
            let store = hd_testkit::warm_std_store();
            let cold = release(&store, &program(n, 1), trust);
            let made = cold.counters.uncached_owned;
            assert!(made >= copies * n, "n = {n}: {made} exclusive copies");
            let (warm, asks) =
                hd_driver::work::count_stage_asks(|| release(&store, &program(n, 2), trust));
            asked.push(asks);
            let clean = release(&hd_testkit::warm_std_store(), &program(n, 2), trust);
            assert!(warm.wasm == clean.wasm, "n = {n}: another module");
            let sent = |out: &Output| out.counters.collected_bodies;
            // The unit of `main` is made again, and reads what the body of each
            // function it calls says to its callers.
            let called = |path: &str| ["make", "lend"].iter().any(|f| path[9..].starts_with(f));
            let mut decoded = warm.counters.owned_decoded.clone();
            decoded.retain(|path| !path.starts_with("own/main/") || !called(path));
            (sent(&cold), sent(&warm), decoded)
        });
        assert_eq!(sent[0], sent[1], "bodies sent, and decoded after one edit");
        assert!(
            asked[1] <= asked[0] + 18 * per_part,
            "questions of an edit: {asked:?}"
        );
    }
}

/// `n` functions that each lend a local to a function of its own, which passes
/// the reference on: no copy of that can take a value in place of it, and its
/// owner's job says so, so no call reads its body to find out.
fn lent(n: usize, step: usize) -> String {
    let mut s =
        String::from("use std.meta.inline\n\n@inline(.Never)\nfn read(x: &i32) -> i32: *x + 1\n\n");
    for k in 0..n {
        let step = if k == 0 { step } else { 1 };
        let _ = write!(
            s,
            "@inline(.Never)\nfn pass{k}(x: &i32) -> i32: read(x) + {k}\n\n\
             @inline(.Never)\nfn lend{k}(x: i32) -> i32:\n    \
                 own := x * {step}\n    \
                 pass{k}(&own)\n\n",
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let sum = 0\n");
    for k in 0..n {
        let _ = writeln!(s, "    sum += lend{k}({k})");
    }
    s.push_str("    println(\"$sum\")\n");
    s
}

/// `n` types whose method reads a field of its receiver again after a call that
/// may write it, so each call runs a copy which relies on the receiver being
/// its caller's alone.
fn relying(n: usize, step: usize) -> String {
    let mut s = String::from("use std.meta.inline\n\n");
    for k in 0..n {
        let step = if k == 0 { step } else { 1 };
        let _ = write!(
            s,
            "struct Node{k}:\n    \
                 n: i64\n    left: (*mut Node{k})?\n    right: (*mut Node{k})?\n\n\
             impl Node{k}:\n    fn walk(&mut self) -> void:\n        \
                 let .Some(left) = self.left else:\n            \
                     self.n = {k}\n            \
                     return\n        \
                 let .Some(right) = self.right else: return\n        \
                 left.walk()\n        \
                 right.walk()\n        \
                 self.n = left.n + right.n\n\n\
             fn leaf{k}() -> *mut Node{k}:\n    \
                 box(Node{k} {{ n: 0, left: .None, right: .None }})\n\n\
             @inline(.Never)\nfn make{k}(x: i32) -> i32:\n    \
                 t := box(Node{k} {{ n: 0, left: .Some(leaf{k}()), right: .Some(leaf{k}()) }})\n    \
                 t.walk()\n    \
                 i32(t.n) + x * {step}\n\n",
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let sum = 0\n");
    for k in 0..n {
        let _ = writeln!(s, "    sum += make{k}({k})");
    }
    s.push_str("    println(\"$sum\")\n");
    s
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
            let store = hd_testkit::warm_std_store();
            let cold = build(&store, &written(n, 1), trust);
            let warm = build(&store, &written(n, 2), trust);
            let clean = build(&hd_testkit::warm_std_store(), &written(n, 2), trust);
            assert!(warm.wasm == clean.wasm, "n = {n}: another module");
            // What a reference's function asks for is not what the body made
            // for the reference does.
            let called = build(&store, &written(n, 3), trust);
            let clean = build(&hd_testkit::warm_std_store(), &written(n, 3), trust);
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

/// Which copy of its callee each call runs in a release build is the choice of
/// both bodies: an edit of the callee alone changes what the caller's kept scan
/// comes to.
const COPIES: &str = "\
use std.meta.inline

struct Bag:
    names: List[string]

@inline(.Never)
fn bump(count: &mut i32) -> void:
    *count += 1

@inline(.Never)
fn read(x: &i32) -> i32: *x + 1

@inline(.Never)
fn twice(x: &i32) -> i32: *x * 2

@inline(.Never)
fn total(items: &List[string], count: &mut i32) -> usize:
    let mut sum: usize = 0
    for item in items:
        sum += item.len()
        bump(count)
    sum

@inline(.Never)
fn sum_bag(bag: &Bag, count: &mut i32) -> usize:
    total(&bag.names, count)

@inline(.Never)
fn each(n: i32, step: fn(i32) -> i32) -> i32:
    let mut sum = 0
    for i in 0..n:
        sum += step(i)
    sum

@inline(.Never)
fn both(n: i32, step: fn(i32) -> i32) -> i32:
    each(n, step) + each(n + 1, fn(x): step(x) + 1)

@inline(.Never)
fn run(bag: Bag) -> usize:
    let mut count = 0
    lent := count + 3
    called := both(3, fn(x): x * lent) + each(2, fn(x): x - 1)
    sum_bag(&bag, &mut count) + usize(twice(&lent)) + usize(count + called)

pub fn main() -> void $ Console:
    bag := Bag { names: [\"a\", \"bc\"] }
    println(\"${run(bag)}\")
";

const READ_EDITS: &[(&str, &str)] = &[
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

#[test]
fn an_edit_of_what_a_scan_read_is_seen() {
    check_edits(READS, READ_EDITS, BuildProfile::Checked);
}

#[test]
fn a_release_edit_of_what_a_scan_read_is_seen() {
    check_edits(READS, READ_EDITS, BuildProfile::Release);
}

#[test]
fn an_edit_of_what_a_copy_relies_on_is_seen() {
    let edits = [
        // `total` writes nothing, so it and `sum_bag` need no exclusive copy.
        ("        bump(count)\n", ""),
        // `total` relies on nothing where it only counts.
        (
            "    for item in items:\n        sum += item.len()\n",
            "    for _ in 0..items.len():\n        sum += 1\n",
        ),
        // `twice` passes its reference on, so it takes no value.
        ("*x * 2", "read(x) * 2"),
        ("read(x) * 2", "*x * 3"),
        // `each` calls its closure no more, so none is worth a copy, then
        // `both` passes on only the one it makes.
        ("sum += step(i)", "sum += i"),
        ("sum += i\n", "sum += step(i) * 2\n"),
        ("each(n, step) +", "step(n) +"),
        // The caller's own part.
        ("lent := count + 3", "lent := count + 4"),
        ("fn(x): x - 1", "fn(x): x - 2"),
    ];
    check_edits(COPIES, &edits, BuildProfile::Release);
}

/// The module after each of `edits` of `program`, alone and after the ones
/// before it, is a cold build's.
fn check_edits(program: &str, edits: &[(&str, &str)], profile: BuildProfile) {
    let mut clean = hd_base::HashMap::default();
    let mut check = |store: &dyn CacheStore, text: &str, to: &str, policy| {
        let clean = clean.entry(text.to_owned()).or_insert_with(|| {
            let trusting = CacheVerification::TrustValidated;
            build_with(&hd_testkit::warm_std_store(), text, trusting, profile).wasm
        });
        let warm = build_with(store, text, policy, profile).wasm;
        assert!(warm == *clean, "`{to}`: another module");
    };
    let trusting = hd_testkit::warm_std_store();
    let comparing = hd_testkit::warm_std_store();
    build_with(
        &trusting,
        program,
        CacheVerification::TrustValidated,
        profile,
    );
    build_with(&comparing, program, CacheVerification::Always, profile);
    let mut text = program.to_owned();
    for &(from, to) in edits {
        let next = text.replacen(from, to, 1);
        assert_ne!(next, text, "`{from}` is not there");
        // The edit alone, with the others before it, and back.
        for text in [&program.replacen(from, to, 1), &next, &text] {
            check(&trusting, text, to, CacheVerification::TrustValidated);
        }
        // This build makes each kept scan again, and compares them.
        check(&comparing, &next, to, CacheVerification::Always);
        text = next;
    }
}
