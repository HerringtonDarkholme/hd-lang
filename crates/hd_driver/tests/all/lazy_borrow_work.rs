//! #1540: the emitter decides which enum reads through `&` a match reads
//! in place (`Lazy` of `selfhost/src/emit/place.hd`) from a per-body use
//! fact, so a body with n matches through `&` costs O(n), not n body
//! scans (.agents/skills/shared-rules.md "Cost Model").

use std::fmt::Write as _;

use hd_driver::{Goal, build};
use hd_project::MemorySources;

/// `sum` matches `a: &A` n times; each match reads `a` through `&`, and
/// its `.Maybe(.Some(x))` arm reads the nested optional in place too.
fn matches(n: usize) -> String {
    let mut s = String::from(
        "enum A:\n    Maybe(i32?)\n    Must(i32)\n\nfn sum(a: &A) -> i32:\n    let s = +0\n",
    );
    for k in 0..n {
        let _ = write!(
            s,
            "    v{k} := match a:\n        .Maybe(.Some(x)) => x\n        \
             .Maybe(.None) => +{k}\n        .Must(y) => y\n    s = s + v{k}\n"
        );
    }
    s.push_str(
        "    s\n\npub fn main() -> void $ Console:\n    a := A.Must(+1)\n    println(sum(&a))\n",
    );
    s
}

/// The use-fact work of building `matches(n)` to Wasm.
fn work(n: usize) -> u64 {
    source_work(&matches(n))
}

fn source_work(source: &str) -> u64 {
    let mut src = MemorySources::default();
    src.insert("main.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let (out, work) = hd_wasm::work::count_emission(|| build(&host, "app", &goal));
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.wasm.is_some(), "no wasm");
    work
}

#[test]
fn matches_through_a_reference_cost_linear_use_fact_work() {
    let (base, small, large) = (work(0), work(100), work(1000));
    eprintln!("use-fact work: n=0 {base}, n=100 {small}, n=1000 {large}");
    // The program's other bodies are the same at every size, so the work
    // the matches add is `large - base` and `small - base`. Linear work
    // adds 9 times as much from 100 to 1,000 as from 0 to 100; a body
    // scan per match adds about 99 times as much.
    assert!(small > base, "no use-fact work counted for the matches");
    assert!(
        large - small <= 10 * (small - base),
        "n=0: {base}, n=100: {small}, n=1000: {large}"
    );
}

/// All nested functions belong to one TIR body. Width adds sibling
/// captures/calls; depth adds wrappers without multiplying their source.
fn closures(width: usize, depth: usize, loops: bool) -> String {
    let mut source = String::from("fn run() -> i32:\n");
    let mut indent = "    ".to_owned();
    for level in 0..depth {
        writeln!(source, "{indent}nested{level} := fn() -> i32:").expect("string");
        indent.push_str("    ");
    }
    writeln!(source, "{indent}let total = +0").expect("string");
    for index in 0..width {
        if loops {
            writeln!(source, "{indent}c{index} := fn(x: i32) -> i32:").expect("string");
            writeln!(source, "{indent}    xs := [x, total]").expect("string");
            writeln!(source, "{indent}    let result = +0").expect("string");
            writeln!(source, "{indent}    for i in 0..xs.len():").expect("string");
            writeln!(source, "{indent}        result += xs[i]").expect("string");
            writeln!(source, "{indent}    result").expect("string");
        } else {
            writeln!(source, "{indent}c{index} := fn(x: i32) -> i32: x + total").expect("string");
        }
        writeln!(source, "{indent}total = c{index}(+1)").expect("string");
    }
    writeln!(source, "{indent}total").expect("string");
    for level in (0..depth).rev() {
        indent.truncate(indent.len() - 4);
        writeln!(source, "{indent}nested{level}()").expect("string");
    }
    source.push_str("\npub fn main() -> void $ Console:\n    println(run())\n");
    source
}

#[test]
fn closures_share_one_use_census_at_width_1000_and_depth_20() {
    for depth in [1, 20] {
        let base = source_work(&closures(0, depth, false));
        let small = source_work(&closures(100, depth, false));
        let large = source_work(&closures(1000, depth, false));
        eprintln!("closure use work depth={depth}: zero={base}, n100={small}, n1000={large}");
        assert!(small > base, "the actual census must run");
        assert!(
            large - base <= 11 * (small - base),
            "depth={depth}: {base}, {small}, {large}"
        );
    }
}

/// The preorder added by #1916 is another immutable body analysis: loop
/// queries in sibling closures must share it too, including deep wrappers.
#[test]
fn closures_share_the_loop_preorder_at_width_1000_and_depth_20() {
    for depth in [1, 20] {
        // The loop proofs run in `hd_opt::prove`, which counts its own
        // scans; the first build proves the std bodies later ones reuse.
        let work =
            |width| hd_opt::prove::count_scans(|| source_work(&closures(width, depth, true))).1;
        work(0);
        let (base, small, large) = (work(0), work(100), work(1000));
        eprintln!("closure loop work depth={depth}: zero={base}, n100={small}, n1000={large}");
        assert!(small > base, "the real loop proofs must run");
        assert!(
            large - base <= 11 * (small - base),
            "depth={depth}: {base}, {small}, {large}"
        );
    }
}

/// O(width * depth) generated source, with linearly nested joins rather
/// than a binary tree. Each comparison reaches a decision through the
/// same forwarding graph the emitter analyzes after inlining.
fn ordering_joins(width: usize, depth: usize) -> String {
    let mut value = String::new();
    for level in 0..depth {
        let _ = write!(value, "(if choose{level}: a.cmp(&b) else: ");
    }
    value.push_str("b.cmp(&a)");
    value.push_str(&")".repeat(depth));
    let mut source = String::from("use std.meta.inline\n\n@inline(.Never)\nfn run(a: i32, b: i32");
    // Distinct parameters keep nested false edges independent: branch
    // folding cannot collapse twenty tests of the same condition.
    for level in 0..depth {
        let _ = write!(source, ", choose{level}: bool");
    }
    source.push_str(") -> i32:\n    let total = +0\n");
    for i in 0..width {
        let _ = write!(
            source,
            "    predicate{i} := match {value}:\n        .Less => true\n        _ => false\n    if predicate{i}:\n        total += 1\n"
        );
    }
    source.push_str("    total\n\npub fn main() -> void $ Console:\n    println(run(+1, +2");
    for _ in 0..depth {
        source.push_str(", true");
    }
    source.push_str("))\n");
    source
}

#[test]
fn comparison_forwarding_work_scales_at_width_1000_and_depth_20() {
    let mut nested_work = Vec::new();
    for depth in [1, 20] {
        let base = source_work(&ordering_joins(0, depth));
        let small = source_work(&ordering_joins(100, depth));
        let large = source_work(&ordering_joins(1000, depth));
        assert!(small > base, "comparison analysis must count its work");
        assert!(
            large - base <= 12 * (small - base),
            "comparison forwarding depth={depth}: base={base}, small={small}, large={large}"
        );
        nested_work.push(large - base);
    }
    // Twenty nested joins add twenty times the source, with room for
    // path-compression overhead; a walk per nesting path exceeds this.
    assert!(nested_work[1] <= 40 * nested_work[0], "{nested_work:?}");
}
