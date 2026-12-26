//! The stages' own work on whole programs (`HD_WORK`'s `stage_fuel`): the
//! instructions their code runs, as Wasmtime meters them. A pass that is
//! not linear in one of these shapes shows here whatever it does, so no pass
//! has a counter of its own for them. The passes' `tests:` blocks bound each
//! one's work alone.

use std::fmt::Write as _;
use std::path::Path;

use hd_testkit::Scratch;

/// Four times the size may take this many times the work: linear, with the
/// work of the program it grows from apart.
const LINEAR: u64 = 5;

/// The same for a program that nests deeper: a dataflow walk visits a row
/// once per loop around it (Kam and Ullman's bound), and a nested pattern's
/// place has a step per level. The parser limits the depth, so this is a
/// constant factor of the size, not a power of it.
const NESTED: u64 = 8;

/// A program of a size, the size it grows from, how much it first grows
/// by, and what it prints at a size, or nothing where only its build is of
/// interest.
#[derive(Clone, Copy)]
pub(crate) struct Shape {
    name: &'static str,
    program: fn(usize) -> String,
    from: usize,
    n: usize,
    prints: fn(usize) -> Option<usize>,
    most: u64,
}

/// A shape grown from size `from`, past the budgets that change how the
/// compiler builds a small one.
pub(crate) const fn above(from: usize, shape: Shape) -> Shape {
    Shape { from, ..shape }
}

/// A shape that grows in depth.
pub(crate) const fn nested(shape: Shape) -> Shape {
    Shape {
        most: NESTED,
        ..shape
    }
}

pub(crate) const fn shape(name: &'static str, program: fn(usize) -> String, n: usize) -> Shape {
    Shape {
        name,
        program,
        from: 1,
        n,
        prints: |_| None,
        most: LINEAR,
    }
}

const fn printing(
    name: &'static str,
    program: fn(usize) -> String,
    n: usize,
    prints: fn(usize) -> Option<usize>,
) -> Shape {
    Shape {
        name,
        program,
        from: 1,
        n,
        prints,
        most: LINEAR,
    }
}

/// The work of building and running `text`, which must print `printed`.
fn fuel(dir: &Path, cache: &Path, text: &str, release: bool, printed: Option<usize>) -> u64 {
    std::fs::write(dir.join("src/main.hd"), text).expect("write");
    let work = dir.join("work.json");
    let mut command = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    command
        .env("HD_CACHE", crate::counted_images(cache))
        .env("HD_JOBS", "1")
        .env("HD_VERIFY", "1")
        .env("HD_WORK", &work)
        .current_dir(dir)
        .arg("run");
    if release {
        command.arg("--release");
    }
    let out = command.output().expect("run hd");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    if let Some(printed) = printed {
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{printed}\n"));
    }
    let report = std::fs::read_to_string(&work).expect("report");
    let (_, after) = report.split_once("\"stage_fuel\":").expect("the counter");
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().expect("a count")
}

/// Holds each shape to its bound, in a dev and in an optimized build: `4n`
/// more units add at most [`Shape::most`] times the work that `n` more do.
///
/// cost: four builds per shape and mode, about a second each.
pub(crate) fn linear(group: &str, shapes: &[Shape]) {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), &format!("stage-work-{group}"));
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"shape\"\n\n[capabilities]\nConsole = true\nArgs = true\n",
    )
    .expect("write");
    std::fs::create_dir_all(dir.join("src")).expect("src");
    let mut failed = String::new();
    for release in [false, true] {
        for shape in shapes {
            let run = |n| {
                let text = (shape.program)(n);
                fuel(&dir, &dir.cache(), &text, release, (shape.prints)(n))
            };
            // The first build owns the std bodies the others take from the
            // cache.
            let Shape { name, from, n, .. } = *shape;
            run(from + 1);
            let base = run(from);
            let small = run(from + n).saturating_sub(base);
            let large = run(from + 4 * n).saturating_sub(base);
            let line = format!(
                "{name} (release {release}): {base} at {from}, {small} for {n} more, {large} for {}",
                4 * n
            );
            eprintln!("{line}");
            if small == 0 || large > shape.most * small {
                let _ = writeln!(failed, "{line}");
            }
        }
    }
    assert!(failed.is_empty(), "not linear:\n{failed}");
}

#[test]
fn loops_take_linear_work() {
    linear(
        "loops",
        &[
            // A level nests two deep: 68 levels stay below the nesting limit.
            nested(printing("for-nest", |n| loop_nest(n, "for"), 17, Some)),
            nested(printing("while-nest", |n| loop_nest(n, "while"), 17, Some)),
            printing("list-loop-run", list_loop_run, 100, |n| Some(6 * n)),
            printing("distinct-list-loop-run", list_loop_run_distinct, 100, |n| {
                Some(6 * n)
            }),
            printing("shared-length-loop-run", shared_length_loop_run, 100, |n| {
                Some(6 * n)
            }),
        ],
    );
}

#[test]
fn loops_over_changing_lists_take_linear_work() {
    linear(
        "changing-loops",
        &[
            printing("param-length-loop-run", param_length_loop_run, 100, |n| {
                Some(3 * n)
            }),
            printing("falling-loop-run", falling_loop_run, 100, |n| Some(6 * n)),
            printing("masked-loop-run", masked_loop_run, 100, |n| Some(5 * n)),
            shape("loops-in-closures", |n| closures(n, 1), 100),
            shape("loops-in-nested-closures", |n| closures(n, 20), 100),
        ],
    );
}

#[test]
fn moves_and_matches_take_linear_work() {
    linear(
        "moves",
        &[
            shape("fn-items", fn_items, 100),
            shape("closure-items", closure_items, 100),
            shape("local-instances", local_instances, 100),
            nested(shape("reference-match-nest", reference_match_nest, 32)),
            shape("forwarded-copies", forwarded_copies, 500),
            shape("wide-tuple-comparison", wide_tuple_comparison, 512),
        ],
    );
}

#[test]
fn calls_and_vectors_take_linear_work() {
    linear(
        "calls",
        &[
            shape("closure-env-chain", closure_env_chain, 20),
            shape("trait-object-coercions", trait_object_coercions, 250),
            shape("vector-operations", vector_operations, 20),
        ],
    );
}

/// Templates that walk a record of `n` fields and fold what they learn of
/// each: a flag that remembers the member before, a scan of each member's
/// facts, unrolled, and lookups through the members' handles.
#[test]
fn generated_walks_take_linear_work() {
    linear(
        "walks",
        &[
            above(32, shape("adjacent-members", |n| walk(ADJACENT, n), 24)),
            above(32, shape("unrolled-scan", |n| walk(SCAN, n), 24)),
            above(32, shape("handle-lookups", |n| walk(HANDLE_LOOKUPS, n), 24)),
        ],
    );
}

/// A generic local function called twice at each of `n` types.
fn local_instances(n: usize) -> String {
    let mut types = String::new();
    let mut main = String::from(
        "pub fn main() -> void $ Console:\n    fn tag[S](s: S, k: i32) -> i32:\n        k\n",
    );
    for i in 0..n {
        let _ = writeln!(types, "struct S{i}:\n    v: i32");
        for _ in 0..2 {
            let _ = writeln!(main, "    println(tag(S{i} {{ v: {i} }}, {i}))");
        }
    }
    types + &main
}

macro_rules! template {
    ($name:literal) => {
        include_str!(concat!(
            "../../../hd_driver/tests/all/programs/structure_specialize/",
            $name
        ))
    };
}
const ADJACENT: &str = template!("adjacent.hd");
const SCAN: &str = template!("scan.hd");
const HANDLE_LOOKUPS: &str = template!("handle_lookups.hd");

/// `template` with `n` more fields in each of its records.
fn walk(template: &str, n: usize) -> String {
    let field = |ty: &str| {
        (0..n).fold(String::new(), |mut out, i| {
            let _ = writeln!(out, "    f{i}: {ty}");
            out
        })
    };
    template
        .replace("@FIELDS@", &field("i32"))
        .replace("@PLAIN@\n", &field("i64"))
        .replace("@MARKED@\n", &field("i64"))
}

/// A comparison of two tuples of `n` strings, which moves each part.
fn wide_tuple_comparison(n: usize) -> String {
    let fields = vec!["string"; n].join(", ");
    include_str!("../command/programs/stage_work/wide_tuple_comparison.hd")
        .replace("FIELDS", &fields)
}

/// `n` operations on a vector of four registers, each legalized to a fixed
/// count of instructions.
fn vector_operations(n: usize) -> String {
    let ops = "    x = x.swizzle_dyn(m)\n    total = total + x.reduce_min()\n";
    include_str!("../command/programs/stage_work/vector_operations.hd")
        .replace("    # ops\n", &ops.repeat(n))
}

/// `for` (or `while`) loops nested `n` deep, each level adding one: the
/// scale check's `for-nest` and `while-nest` shapes.
fn loop_nest(n: usize, kind: &str) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +0\n");
    for i in 0..n {
        let indent = "    ".repeat(i + 1);
        if kind == "for" {
            let _ = writeln!(s, "{indent}for k{i} in 0..1:");
        } else {
            let _ = writeln!(s, "{indent}while t < {}:", i + 1);
        }
        let _ = writeln!(s, "{indent}    t = t + 1");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops one after another, each over a list by its index: the
/// range-index proof lists each loop's instructions and the statements
/// before it.
fn list_loop_run(n: usize) -> String {
    let mut s =
        String::from("pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    let t = +0\n");
    for _ in 0..n {
        s.push_str("    for i in 0..xs.len():\n        t = t + xs[i]\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops one after another below one length read: each loop's
/// region of the list is the hoisting pass's, not a walk of every loop
/// before it.
fn shared_length_loop_run(n: usize) -> String {
    let mut s = String::from(
        "pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    m := xs.len()\n    let t = +0\n",
    );
    for _ in 0..n {
        s.push_str("    for i in 0..m:\n        t = t + xs[i]\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops one after another, each over its own list by its index:
/// each list's aliases are walked once, over what reaches that list
/// (#1982).
fn list_loop_run_distinct(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    xs{k} := [1, 2, 3]");
        let _ = writeln!(s, "    for i in 0..xs{k}.len():\n        t = t + xs{k}[i]");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` falling-index loops one after another over one list (#1982): each
/// asks which accesses checked its entry index.
fn falling_loop_run(n: usize) -> String {
    let mut s =
        String::from("pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    let top{k}: usize = 2\n    t = t + xs[top{k}]");
        let _ = writeln!(s, "    let v{k}: usize = top{k}\n    while v{k} > 0:");
        let _ = writeln!(s, "        t = t + xs[v{k} - 1]\n        v{k} = v{k} - 1");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` masked-index loops one after another over one list (#1982), each
/// under its own length test.
fn masked_loop_run(n: usize) -> String {
    let mut s = String::from(
        "pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    let t = +0\n    let m: usize = 3\n",
    );
    for _ in 0..n {
        s.push_str("    if xs.len() > 0:\n        for i in 0..m:\n");
        s.push_str("            t = t + xs[i & (xs.len() - 1)]\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops below one length read of a by-value list parameter, each
/// pushing onto another list: the parameter's list keeps its length across
/// the push, a call that may write, so its region is the hoisting pass's,
/// not a walk of every loop before it.
fn param_length_loop_run(n: usize) -> String {
    let mut s = String::from(
        "fn total(xs: List[i64]) -> i64:\n    m := xs.len()\n    let mut out: List[i64] = []\n",
    );
    for _ in 0..n {
        s.push_str("    for i in 0..m:\n        out.push(xs[i])\n");
    }
    s.push_str("    i64(out.len())\n\npub fn main() -> void $ Console:\n    println(total([1i64, 2, 3]))\n");
    s
}

/// `n` functions, each called once from `main` as `t = f0000(t)`: the
/// scale check's `fn-items`.
fn fn_items(n: usize) -> String {
    let mut s = String::new();
    for k in 0..n {
        let _ = writeln!(s, "fn f{k:04}(x: i32) -> i32: x + 3\n");
    }
    s.push_str("pub fn main() -> void $ Console:\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    t = f{k:04}(t)");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` closures of `main`, each capturing `t` and called once: the scale
/// check's `closures`.
fn closure_items(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    c{k} := fn(x: i32) -> i32: x + t\n    t = c{k}(+1)");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// A tuple of `string`s nested `n` deep, matched through a reference by
/// one nested pattern that binds its deepest leaf.
fn reference_match_nest(n: usize) -> String {
    let ty = format!("{}string{}", "(string, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, ".repeat(n), ")".repeat(n));
    let mut pattern = String::from("z");
    for i in (0..n).rev() {
        pattern = format!("(a{i}, {pattern})");
    }
    format!(
        "fn last(x: {ty}) -> string:\n    match &x:\n        {pattern} => z\n\n\
         pub fn main() -> void $ Console:\n    let t = \"s\"\n    println(last({value}))\n"
    )
}

/// Forwarding a copy (`self := s`) reads only the
/// instructions that name the local, not the whole body per store. Each
/// `mk(s)` call below inlines to one such binding.
fn forwarded_copies(n: usize) -> String {
    let mut out = String::from(
        "fn mk(s: string) -> string:\n  s\n\nfn f(s: string) -> usize:\n  let mut t = 0\n",
    );
    for _ in 0..n {
        out.push_str("  t += mk(s).len()\n");
    }
    out.push_str("  t\n\npub fn main() -> void $ Console:\n  println(f(\"x\"))\n");
    out
}

/// A call chain `n` levels deep whose every level passes a new closure,
/// capturing the level's `fn` parameter and a counted string, to the
/// level below, which only calls it: each closure's environment may live
/// in its maker's frame (#2918). Each chain names its levels apart
/// (`c{n}_level{i}`): the builds share a warm store, and a level the same
/// in two chains would be owned once, by the first (#3342).
fn closure_env_chain(n: usize) -> String {
    let mut s = format!(
        "use std.meta.inline\n\n@inline(.Never)\nfn c{n}_level0(f: fn(i64) -> i64, label: string) -> i64:\n    f(i64(label.len()))\n",
    );
    for i in 1..=n {
        let _ = write!(
            s,
            "\n@inline(.Never)\nfn c{n}_level{i}(f: fn(i64) -> i64, label: string) -> i64:\n    c{n}_level{}(fn(y: i64) -> i64: f(y) + i64(label.len()), label) + 1\n",
            i - 1
        );
    }
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    label := [\"a\", \"b\"].join(\"\")\n    println(c{n}_level{n}(fn(x: i64) -> i64: x + 1, label))\n"
    );
    s
}

/// The issue's `gen.py N`: `n` boxed values coerced to `*dyn Shape`.
fn trait_object_coercions(n: usize) -> String {
    let mut s = String::from(
        "trait Shape:\n    fn area(&self) -> f64\n\nstruct Sq:\n    side: f64\nimpl Shape for Sq:\n    fn area(&self) -> f64: self.side * self.side\n\nfn use_it(s: *dyn Shape) -> f64: s.area()\n\nfn many() -> f64:\n    let mut t = 0.0\n",
    );
    for i in 0..n {
        let _ = writeln!(s, "    b{i} := box(Sq {{ side: {i}.0 }})");
        let _ = writeln!(s, "    t = t + use_it(b{i})");
    }
    s.push_str("    t\n\npub fn main() -> void $ Console:\n    println(many())\n");
    s
}

/// Closures of one body, each with a loop over a list of its own that
/// holds a capture. All nested functions belong to one TIR body: width adds sibling
/// captures/calls; depth adds wrappers without multiplying their source.
fn closures(width: usize, depth: usize) -> String {
    let mut source = String::from("fn run() -> i32:\n");
    let mut indent = "    ".to_owned();
    for level in 0..depth {
        let _ = writeln!(source, "{indent}nested{level} := fn() -> i32:");
        indent.push_str("    ");
    }
    let _ = writeln!(source, "{indent}let total = +0");
    for index in 0..width {
        let _ = writeln!(source, "{indent}c{index} := fn(x: i32) -> i32:");
        let _ = writeln!(source, "{indent}    xs := [x, total]");
        let _ = writeln!(source, "{indent}    let result = +0");
        let _ = writeln!(source, "{indent}    for i in 0..xs.len():");
        let _ = writeln!(source, "{indent}        result += xs[i]");
        let _ = writeln!(source, "{indent}    result");
        let _ = writeln!(source, "{indent}total = c{index}(+1)");
    }
    let _ = writeln!(source, "{indent}total");
    for level in (0..depth).rev() {
        indent.truncate(indent.len() - 4);
        let _ = writeln!(source, "{indent}nested{level}()");
    }
    source.push_str("\npub fn main() -> void $ Console:\n    println(run())\n");
    source
}
