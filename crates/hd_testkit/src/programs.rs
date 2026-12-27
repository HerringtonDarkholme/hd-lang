//! Programs of a chosen size, for the tests that ask how a cost grows with
//! it: the checker's (`crates/hd_command/tests/checker_work.rs`) and the
//! other stages' (`crates/hd_driver/tests/all/pathological.rs`). Each shape
//! once cost more than its size (#1531).

use std::fmt::Write as _;

use hd_project::MemorySources;

// #1529, lexical depth must not multiply omitted-row body checks.
/// The issue's `gen.py nest N`, kept here so the test is self-contained.
#[must_use]
pub fn nested(depth: usize) -> String {
    let mut out = String::from("pub fn main() -> void $ Console:\n");
    for i in 0..depth {
        let indent = "    ".repeat(i + 1);
        let _ = write!(
            out,
            "{indent}fn g{i}(k: i32) -> void:\n{indent}    if k > 0:\n{indent}        g{i}(k - 1)\n"
        );
    }
    let _ = writeln!(out, "{}println(\"deep $k\")", "    ".repeat(depth + 1));
    for i in (1..depth).rev() {
        let _ = writeln!(out, "{}g{i}(1)", "    ".repeat(i + 1));
    }
    out.push_str("    g0(1)\n");
    out
}

#[must_use]
pub fn wide(width: usize) -> String {
    let mut out = String::from("pub fn main() -> void $ Console:\n");
    for i in 0..width {
        let _ = write!(
            out,
            "    fn g{i}(k: i32) -> void:\n        if k > 0:\n            g{i}(k - 1)\n        println(k)\n    g{i}(0)\n"
        );
    }
    out
}

// #1530, cyclic function-value rows use an explicit worklist.
/// The issue's `gen.py chain N`, copied here without an external script.
#[must_use]
pub fn ring(n: usize) -> String {
    let mut out = String::new();
    for i in 0..n {
        let _ = writeln!(out, "fn h{i}(k: i32) -> void:");
        if i == n - 1 {
            let _ = writeln!(out, "    println(\"h{i} $k\")");
        }
        let next = (i + 1) % n;
        let _ = write!(
            out,
            "    if k > 0:\n        next := h{next}\n        next(k - 1)\n\n"
        );
    }
    out.push_str("pub fn main() -> void $ Console:\n    h0(3)\n");
    out
}

// #1774, a chain of omitted results checks callees first from
// any entry, so its body checks do not nest.
/// `g_0` calls `g_1` and so on, each without a result type; `g_n` reads
/// the top-level `z` when `reads_top`. The chain is entered from a
/// top-level statement, or from `main`.
#[must_use]
pub fn omitted_result_chain(n: usize, from_main: bool, reads_top: bool) -> String {
    let mut s = String::from("let z: i32 = 1\n");
    for i in 0..n {
        let _ = writeln!(s, "fn g_{i}(x: i32): g_{}(x)", i + 1);
    }
    let _ = writeln!(
        s,
        "fn g_{n}(x: i32): x{}",
        if reads_top { " + z" } else { "" }
    );
    if from_main {
        s.push_str("pub fn main() -> void $ Console:\n    println(g_0(1))\n");
    } else {
        s.push_str("y := g_0(+1)\nprintln(y)\n");
    }
    s
}

// #1824, a body never checks another inside its own check: one
// that reads a pending callable waits for it on an explicit stack. A cycle
// of omitted results, and a chain whose tail reads a top-level binding
// declared after the statement that calls it, report their one error with
// each body checked at most twice, at depth one.
/// `g_0` calls `g_1` and so on, and the last calls `g_0`.
#[must_use]
pub fn omitted_result_cycle(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(s, "fn g_{i}(x: i32): g_{}(x)", (i + 1) % n);
    }
    s.push_str("pub fn main() -> void $ Console:\n    println(g_0(1))\n");
    s
}

/// A chain of `n` called from a statement before `z` is declared; its
/// tail reads `z`, so the chain waits for that statement's call.
#[must_use]
pub fn omitted_result_chain_reading_later_top(n: usize) -> String {
    let mut s = String::from("y := g_0(+1)\nprintln(y)\nlet z: i32 = 1\n");
    for i in 0..n {
        let _ = writeln!(s, "fn g_{i}(x: i32): g_{}(x)", i + 1);
    }
    let _ = writeln!(s, "fn g_{n}(x: i32): x + z");
    s
}

/// A valid chain that waits: its tail names `z`, an unannotated top-level
/// binding declared after the statement that calls `g_0`, so no body of
/// the chain is checked before that call. The tail's `z` is its own
/// local, so each body waits for its callee once and the program checks.
#[must_use]
pub fn omitted_result_chain_naming_later_top(n: usize) -> String {
    let mut s = String::from("y := g_0(+1)\nprintln(y)\nz := 1\n");
    for i in 0..n {
        let _ = writeln!(s, "fn g_{i}(x: i32): g_{}(x)", i + 1);
    }
    let _ = writeln!(s, "fn g_{n}(x: i32):\n    z := x + 1\n    z");
    s
}

// #1776, each alias of a chain checks its own right-hand side,
// and the walk keeps its own stack. Past `TYPE_DEPTH` levels a chain is
// `type-too-large` (`types.limit.type-size.error`), and the work stays
// linear and the stack bounded up to 20,000 aliases.
/// `type A1 = List[A0]`, `type A2 = List[A1]`, and so on, read by `f`;
/// each `pub` when `public`.
#[must_use]
pub fn alias_chain(n: usize, public: bool) -> String {
    let vis = if public { "pub " } else { "" };
    let mut s = format!("{vis}type A0 = i32\n");
    for i in 1..=n {
        let _ = writeln!(s, "{vis}type A{i} = List[A{}]", i - 1);
    }
    let _ = writeln!(s, "{vis}fn f(x: A{n}) -> A{n}: x");
    s
}

/// #1984's program: `type A0[S < Source] = S::Item`, then `type A{i}[S <
/// Source] = (A{i-1}[S], A{i-1}[S])`, and a function taking and returning
/// `A{n}[S]`. The source grows linearly in `n`; the type doubles.
#[must_use]
pub fn param_alias_chain(n: usize) -> String {
    let mut s = String::from("trait Source:\n    type Item\n\ntype A0[S < Source] = S::Item\n");
    for i in 1..=n {
        let _ = writeln!(s, "type A{i}[S < Source] = (A{}[S], A{}[S])", i - 1, i - 1);
    }
    let _ = writeln!(s, "fn id[S < Source](s: S, v: A{n}[S]) -> A{n}[S]: v");
    s
}

// #1828, the value rule (`recursive-value-type`) decides each
// declaration once per run (#2011), so a
// chain of structs held inline costs its length, not its length per
// struct.
/// `struct C0: x: i32`, `struct C1: next: C0`, and so on.
#[must_use]
pub fn struct_chain(n: usize) -> String {
    let mut s = String::from("struct C0:\n    x: i32\n");
    for i in 1..n {
        let _ = writeln!(s, "\nstruct C{i}:\n    next: C{}", i - 1);
    }
    s
}

// #2008, which declarations hold themselves inline
// is decided once per declaration per
// run, and every body reads the run's decisions: a chain of generic
// structs, each instance used in its own body, costs its length, not its
// length per body that asks.
/// `struct C0[T]: x: T`, `struct C1[T]: next: C0[T]`, and so on, with
/// `fn use{i}()` holding a `C{i}[i32]?`.
#[must_use]
pub fn generic_chain(n: usize) -> String {
    let mut s = String::from("struct C0[T]:\n    x: T\n");
    for i in 1..n {
        let _ = writeln!(s, "\nstruct C{i}[T]:\n    next: C{}[T]", i - 1);
    }
    for i in 0..n {
        let _ = writeln!(s, "\nfn use{i}():\n    let v: C{i}[i32]? = .None");
    }
    s
}

// #2008, a body that holds an instance of a declaration that
// holds itself with growing arguments (`struct G[T]: x: G[(T, T)]`) does
// not walk the instance's fields: they never end, and the walk spent the
// body's whole fuel, then reported `item-too-complex` beside the
// declaration's `recursive-value-type`.
#[must_use]
pub fn growing_users(n: usize) -> String {
    let mut s = String::from("struct G[T]:\n    x: G[(T, T)]\n");
    for i in 0..n {
        let _ = writeln!(
            s,
            "\nfn use{i}():\n    let v: G[i32]? = .None\n    let w = v\n    let u = v"
        );
    }
    s
}

/// A ring of `n` structs, `G{i}[T]` holding `G{i+1}[(T, T)]` and
/// `G{i+1}[(T, bool)]`, the last holding `G0`'s: one group.
#[must_use]
pub fn growing_ring(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let next = (i + 1) % n;
        let _ = writeln!(
            s,
            "struct G{i}[T]:\n    x: G{next}[(T, T)]\n    y: G{next}[(T, bool)]\n"
        );
    }
    s
}

// #1830, the value rule decides each declaration once per run by
// its component (#2011), so a ring of n
// structs, a chain of n structs into a two-struct ring, and a comb of n
// rings hung on a chain each enter their size in types, not a re-walk of
// the chain per struct. Each source grows linearly in n.
/// `struct C{i}: next: C{i+1}`, the last holding `C0`: one ring of `n`.
#[must_use]
pub fn struct_ring(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(s, "struct C{i}:\n    next: C{}\n", (i + 1) % n);
    }
    s
}

/// A chain `C{i}: next: C{i+1}` of `n` structs whose last holds `A`, and
/// the ring `A: b: B`, `B: a: A`.
#[must_use]
pub fn chain_into_ring(n: usize) -> String {
    let mut s = String::from("struct A:\n    b: B\n\nstruct B:\n    a: A\n\n");
    for i in 0..n {
        let next = if i + 1 == n {
            "A".to_owned()
        } else {
            format!("C{}", i + 1)
        };
        let _ = writeln!(s, "struct C{i}:\n    next: {next}\n");
    }
    s
}

/// A chain `C{i}: next: C{i+1}, ring: A{i}` of `n` structs, each also
/// holding its own ring `A{i}: b: B{i}`, `B{i}: a: A{i}`.
#[must_use]
pub fn ring_comb(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(
            s,
            "struct A{i}:\n    b: B{i}\n\nstruct B{i}:\n    a: A{i}\n"
        );
        if i + 1 == n {
            let _ = writeln!(s, "struct C{i}:\n    ring: A{i}\n");
        } else {
            let _ = writeln!(s, "struct C{i}:\n    next: C{}\n    ring: A{i}\n", i + 1);
        }
    }
    s
}

/// A function with `n` parameters, each bounded by a trait whose
/// associated type has the trait as its bound again.
#[must_use]
pub fn self_recursive_bounds(n: usize) -> String {
    let mut s = String::from(
        "trait Walk:\n    type Next < Walk\n    fn step(self) -> Self::Next\n\nfn run[",
    );
    for i in 0..n {
        let _ = write!(s, "{}T{i} < Walk", if i == 0 { "" } else { ", " });
    }
    s.push_str("](value: T0) -> T0::Next:\n    value.step()\n");
    s
}

/// A local generic header of `n` parameter pairs, each `T{i}` bounded by
/// `Marker[A{i}]`, or `n` local generic functions nested in each other,
/// each with one pair. `Marker`'s parameter is `Copy`, so the header
/// proves each `A{i}: Copy` against its environment.
#[must_use]
pub fn local_generic_headers(n: usize, nested: bool) -> String {
    let mut s = String::from("trait Marker[A < Copy]:\n    pass\n\nfn inspect() -> void:\n");
    if nested {
        for i in 0..n {
            let indent = "    ".repeat(i + 1);
            let _ = writeln!(
                s,
                "{indent}fn g{i}[A{i} < Copy, T{i} < Marker[A{i}]](value: T{i}) -> void:"
            );
        }
        for i in (0..n).rev() {
            let _ = writeln!(s, "{}pass\n", "    ".repeat(i + 2));
        }
    } else {
        s.push_str("    fn choose[");
        for i in 0..n {
            let _ = write!(
                s,
                "{}A{i} < Copy, T{i} < Marker[A{i}]",
                if i == 0 { "" } else { ", " }
            );
        }
        s.push_str("](value: T0) -> void:\n        pass\n\n");
    }
    s.push_str("    pass\n");
    s
}

/// A function value copied through `depth` bindings, then passed `width`
/// times for a parameter whose function type writes a lifetime and
/// returned at the result's.
#[must_use]
pub fn fn_value_uses(width: usize, depth: usize) -> String {
    let mut s = String::from(
        "fn loose['a](value: &'a i32) -> void:\n    pass\n\nlet shared: i32 = 5\n\n\
         fn apply['a](f: fn(&'a i32) -> void, value: &'a i32) -> void:\n    f(value)\n\n\
         fn run['a]() -> fn(&'a i32) -> void:\n    g0 := loose\n",
    );
    for i in 1..=depth {
        let _ = writeln!(s, "    g{i} := g{}", i - 1);
    }
    for _ in 0..width {
        let _ = writeln!(s, "    apply(g{depth}, &shared)");
    }
    let _ = writeln!(s, "    g{depth}");
    s
}

/// A function value copied through `n` bindings, each copy passed once.
#[must_use]
pub fn fn_value_chain_uses(n: usize) -> String {
    let mut s = String::from(
        "fn loose['a](value: &'a i32) -> void:\n    pass\n\nlet shared: i32 = 5\n\n\
         fn apply['a](f: fn(&'a i32) -> void, value: &'a i32) -> void:\n    f(value)\n\n\
         fn run['a]() -> fn(&'a i32) -> void:\n    g0 := loose\n",
    );
    for i in 1..=n {
        let _ = writeln!(s, "    g{i} := g{}", i - 1);
    }
    for i in 1..=n {
        let _ = writeln!(s, "    apply(g{i}, &shared)");
    }
    let _ = writeln!(s, "    g{n}");
    s
}

/// An implementation assigning `width` associated types, each bounded by
/// a trait an impl gives only for a static argument, at a proof `depth`
/// of wrappers deep: the header walks each assignment's proof once.
#[must_use]
pub fn header_outlives(width: usize, depth: usize) -> String {
    let mut s = String::from(
        "trait Saved:\n    pass\n\nstruct Leaf[T]:\n    value: T\n\n\
         struct Wrapped[T]:\n    value: T\n\n\
         impl[T < 'static] Saved for Leaf[T]:\n    pass\n\n\
         impl[T < Saved] Saved for Wrapped[T]:\n    pass\n\ntrait Shelf:\n",
    );
    for i in 0..width {
        let _ = writeln!(s, "    type I{i} < Saved");
    }
    let mut assigned = String::from("Leaf[&'static i32]");
    for _ in 0..depth {
        assigned = format!("Wrapped[{assigned}]");
    }
    s.push_str("\nimpl Shelf for i32:\n");
    for i in 0..width {
        let _ = writeln!(s, "    type I{i} = {assigned}");
    }
    s
}

#[must_use]
pub fn nested_if(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n    let total = value\n");
    for i in 0..n {
        let indent = "    ".repeat(i + 1);
        let _ = writeln!(s, "{indent}if total > {i}:\n{indent}    total -= 1");
    }
    s.push_str("    total\n");
    s
}

#[must_use]
pub fn nested_match(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n");
    for i in 0..n {
        let indent = "    ".repeat(i * 2 + 1);
        let _ = writeln!(
            s,
            "{indent}match value:\n{indent}    0 => 0\n{indent}    _ =>"
        );
    }
    let _ = writeln!(s, "{}value", "    ".repeat(2 * n + 1));
    s
}

#[must_use]
pub fn nested_closures(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n");
    for i in 0..n {
        let indent = "    ".repeat(i + 1);
        let _ = writeln!(s, "{indent}step{i} := fn() -> i32:");
    }
    let _ = writeln!(s, "{}value", "    ".repeat(n + 1));
    for i in (0..n).rev() {
        let _ = writeln!(s, "{}step{i}()", "    ".repeat(i + 1));
    }
    s
}

#[must_use]
pub fn nested_functions(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n");
    for i in 0..n {
        let indent = "    ".repeat(i + 1);
        let _ = writeln!(s, "{indent}fn step{i}(value: i32) -> i32:");
    }
    let _ = writeln!(s, "{}value", "    ".repeat(n + 1));
    for i in (0..n).rev() {
        let _ = writeln!(s, "{}step{i}(value)", "    ".repeat(i + 1));
    }
    s
}

#[must_use]
pub fn parens(n: usize) -> String {
    format!(
        "fn run(value: i32) -> i32:\n    {}value{}\n",
        "(".repeat(n),
        " + 1)".repeat(n)
    )
}

#[must_use]
pub fn sum(n: usize) -> String {
    format!(
        "fn run(value: i32) -> i32:\n    value{}\n",
        " + value".repeat(n - 1)
    )
}

#[must_use]
pub fn list(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> List[i32]:\n    [\n");
    for _ in 0..n {
        s.push_str("        value,\n");
    }
    s.push_str("    ]\n");
    s
}

#[must_use]
pub fn statements(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n    let total = value\n");
    for i in 0..n / 4 {
        let _ = writeln!(s, "    item{i} := value + {i}");
        let _ = writeln!(
            s,
            "    total += item{i}\n    total += value\n    total -= value"
        );
    }
    s.push_str("    total\n");
    s
}

#[must_use]
pub fn inferred_chain(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(s, "fn step{i}(): step{}()\n", i + 1);
    }
    let _ = writeln!(s, "fn step{n}():\n    println(1)\n    1");
    s
}

#[must_use]
pub fn generic_calls(n: usize) -> String {
    let mut s = String::from(
        "fn keep[T](value: T) -> T: value\n\nfn run(value: i32) -> i32:\n    let total = value\n",
    );
    for _ in 0..n {
        s.push_str("    total = keep(total)\n");
    }
    s.push_str("    total\n");
    s
}

#[must_use]
pub fn deferred_questions(n: usize) -> String {
    let mut s = String::from(
        "trait Build:\n    fn make(value: i32) -> Self\n\nimpl Build for Result[i32, string]:\n    fn make(value: i32) -> Result[i32, string]: .Ok(value)\n\nfn make[T < Build](value: i32) -> T: T::make(value)\n\nfn run(value: i32):\n    let total = value\n",
    );
    for _ in 0..n {
        s.push_str("    total = make(total)?\n");
    }
    s.push_str("    let final: Result[i32, string] = .Ok(total)\n    final\n");
    s
}

#[must_use]
pub fn nested_loop_blocks(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n    let total = value\n");
    for i in 0..n {
        let indent = "    ".repeat(i + 1);
        let _ = writeln!(s, "{indent}while total > {i}:\n{indent}    total -= 1");
    }
    s.push_str("    total\n");
    s
}

#[must_use]
pub fn many_fields(n: usize) -> String {
    let mut s = String::from("struct Record:\n");
    for i in 0..n {
        let _ = writeln!(s, "    f{i}: i32");
    }
    s.push_str("\nfn run(value: i32) -> Record:\n    Record {\n");
    for i in 0..n {
        let _ = writeln!(s, "        f{i}: value,");
    }
    s.push_str("    }\n");
    s
}

#[must_use]
pub fn enum_match(n: usize) -> String {
    let mut s = String::from("enum Code:\n");
    for i in 0..n {
        let _ = writeln!(s, "    V{i}");
    }
    s.push_str("\nfn run(code: Code) -> i32:\n    match code:\n");
    for i in 0..n {
        let _ = writeln!(s, "        .V{i} => {}", (i * 37) % 101);
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(run(Code.V0))\n");
    s
}

// #1832, a match's reachability and coverage are one usefulness
// pass, so a flat match whose arms share a head constructor costs its
// rows times its columns. Asking per arm against the earlier arms cost
// (3n² + 29n + 62) / 2 for the tuple match, and 1,670 arms passed
// `MATCH_WORK`.
/// `n` arms `(0, k, _)` over `(i32, i32, i32)`, and a final `_`.
#[must_use]
pub fn flat_tuple_match(n: usize) -> String {
    let mut s = String::from("fn run(a: i32, b: i32, c: i32) -> i32:\n    match (a, b, c):\n");
    for k in 0..n {
        let _ = writeln!(s, "        (0, {k}, _) => {k}");
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

/// `n` arms `Point { x: 0, y: k }` over a struct, and a final `_`.
#[must_use]
pub fn flat_struct_match(n: usize) -> String {
    let mut s = String::from(
        "struct Point:\n    x: i32\n    y: i32\n    z: i32\n\nfn run(p: Point) -> i32:\n    match p:\n",
    );
    for k in 0..n {
        let _ = writeln!(s, "        Point {{ x: 0, y: {k} }} => {k}");
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

// #1845, a match's decision tree is built from a work stack, and
// a literal column is partitioned by value once, so a flat literal match
// costs its arms, not n² / 2, and nests no native call per arm. Before,
// 3,000 literal arms overflowed a test thread's stack and 50,000 aborted
// `hd check`.
/// `n` integer literal arms, and a final `_`.
#[must_use]
pub fn literal_match(n: usize) -> String {
    let mut s = String::from("fn run(a: i32) -> i32:\n    match a:\n");
    for k in 0..n {
        let _ = writeln!(s, "        {k} => {}", k % 7);
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

/// `n` string literal arms, and a final `_`.
#[must_use]
pub fn string_match(n: usize) -> String {
    let mut s = String::from("fn run(a: string) -> i32:\n    match a:\n");
    for k in 0..n {
        let _ = writeln!(s, "        \"k{k}\" => {}", k % 7);
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

/// `n` negative float literal arms, and a final `_`.
#[must_use]
pub fn negative_float_match(n: usize) -> String {
    let mut s = String::from("fn run(a: f64) -> i32:\n    match a:\n");
    for k in 0..n {
        let _ = writeln!(s, "        -{k}.5 => {}", k % 7);
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

/// `n` guarded arms, each a leaf whose fail side is the arms below.
#[must_use]
pub fn guarded_match(n: usize) -> String {
    let mut s = String::from("fn run(a: i32, g: bool) -> i32:\n    match a:\n");
    for k in 0..n {
        let _ = writeln!(s, "        _ if g => {k}");
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

/// `n` arms alternating a literal and a range, which tests one row each.
#[must_use]
pub fn literal_range_match(n: usize) -> String {
    let mut s = String::from("fn run(a: i32) -> i32:\n    match a:\n");
    for k in 0..n / 2 {
        let _ = writeln!(s, "        {} => {k}", 3 * k);
        let _ = writeln!(s, "        {}..={} => {k}", 3 * k + 1, 3 * k + 2);
    }
    let _ = writeln!(s, "        _ => {n}");
    s
}

#[must_use]
pub fn cross_statement_literals(n: usize) -> String {
    let mut s =
        String::from("fn consume(value: i32) -> void: pass\n\nfn run() -> void $ Console:\n");
    for i in 0..n {
        let _ = writeln!(s, "    v{i} := {i}\n    println(v{i})\n    consume(v{i})");
    }
    s
}

// Diagnostics: #1861, a type a message names is cut at
// `SHOWN_TYPE_BYTES` and `SHOWN_TYPE_DEPTH` (`selfhost/src/resolve/show.hd`), so neither the message nor
// the time to print it grows with the type's expanded size. An 18-level
// doubled tuple of strings printed 5.2 MB, and its printing time doubled
// with each level.
/// `x0 := "a"`, `x1 := (x0, x0)`, ... and `x{levels}` bound to an `i32`.
#[must_use]
pub fn doubled_tuple(levels: usize) -> String {
    let mut s = String::from("fn main() -> void:\n    x0 := \"a\"\n");
    for i in 1..=levels {
        let _ = writeln!(s, "    x{i} := (x{}, x{})", i - 1, i - 1);
    }
    let _ = writeln!(s, "    let y: i32 = x{levels}");
    s
}

/// #1887's program: a tuple of references doubled `levels` times, the
/// source linear in `levels`.
#[must_use]
pub fn doubled_references(levels: usize) -> String {
    let mut s = String::from(
        "struct Point:\n    x: i32\nfn main():\n    p := Point { x: 1 }\n    x0 := &p\n",
    );
    for i in 1..=levels {
        let _ = writeln!(s, "    x{i} := (x{}, x{})", i - 1, i - 1);
    }
    let _ = writeln!(s, "    _ := x{levels}");
    s
}

// #1839, a settle solves the omitted rows that reach only
// checked callables by searching from what it changed, not by a fixpoint
// over every waiting row: in a ring of direct calls each check settles
// with every earlier member's row waiting, which cost W^4 (a ring of 400
// took 3.2 billion steps).
/// `h{i}` calls `h{i+1}`, the last calls `h0`, each with an omitted row.
#[must_use]
pub fn row_ring(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let next = (i + 1) % n;
        let _ = writeln!(
            s,
            "fn h{i}(k: i32) -> void:\n    if k > 0:\n        h{next}(k - 1)\n"
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    h0(3)\n    println(\"x\")\n");
    s
}

/// `hub` calls each `w{i}`, and each calls `hub`: the hub's row waits on
/// every member until the last is checked.
#[must_use]
pub fn row_hub(n: usize) -> String {
    let mut s = String::from("fn hub(k: i32) -> void:\n    if k > 0:\n");
    for i in 0..n {
        let _ = writeln!(s, "        w{i}(k - 1)");
    }
    for i in 0..n {
        let _ = writeln!(
            s,
            "fn w{i}(k: i32) -> void:\n    if k > 0:\n        hub(k - 1)\n"
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    hub(3)\n    println(\"x\")\n");
    s
}

/// `n` functions with omitted results, each declaring a struct with an
/// inherent method `get` and calling it.
#[must_use]
pub fn same_named_methods(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    println(g0())\n\n");
    for i in 0..n {
        let _ = write!(
            s,
            "fn g{i}():\n    struct P:\n        x: i32\n    impl P:\n        fn get(self) -> i32:\n            self.x\n    p := P {{ x: {i} }}\n    p.get()\n\n"
        );
    }
    s
}

/// `n` functions, each declaring a local trait `Ti` with a method `get`,
/// an impl of it for a local struct and the call `p.get()`: `n` local
/// traits declare `get`, and each call sees one of them.
#[must_use]
pub fn local_traits_of_one_method(n: usize) -> String {
    let mut out = String::from("pub fn main() -> void: pass\n");
    for i in 0..n {
        let _ = write!(
            out,
            "fn g{i}() -> i32:\n    struct P:\n        a: i32\n    trait T{i}:\n        fn get(self) -> i32\n    impl T{i} for P:\n        fn get(self) -> i32: self.a\n    p := P {{ a: +1 }}\n    p.get()\n"
        );
    }
    out
}

/// `n` module-level traits `Ti` declaring `get` and `make`, each with a
/// subtrait `Si`, a struct implementing both, and calls through a bound
/// (`x.get()`, `T::make()`) and through a trait value (`v.get()`): calls
/// that do not ask the module's available traits.
#[must_use]
pub fn bounded_traits_of_one_method(n: usize) -> String {
    let mut out = String::from("pub fn main() -> void: pass\n");
    for i in 0..n {
        let _ = write!(
            out,
            "trait T{i}:\n    fn get(&self) -> i32\n    fn make() -> Self\ntrait S{i} < T{i}:\n    fn other(self) -> i32\nstruct P{i}:\n    a: i32\nimpl T{i} for P{i}:\n    fn get(&self) -> i32: self.a\n    fn make() -> Self: P{i} {{ a: +1 }}\nimpl S{i} for P{i}:\n    fn other(self) -> i32: self.a\nfn h{i}[T < S{i}](x: T) -> i32: x.get()\nfn k{i}[T < T{i}]() -> T: T::make()\nfn d{i}(v: &dyn S{i}) -> i32: v.get()\n"
        );
    }
    out
}

/// `n` functions, each declaring a local struct `P` with an inherent
/// `get` and calling it: `n` inherent members of one name, each of its
/// own head.
#[must_use]
pub fn inherent_members_of_one_name(n: usize) -> String {
    let mut out = String::from("pub fn main() -> void: pass\n");
    for i in 0..n {
        let _ = write!(
            out,
            "fn g{i}() -> i32:\n    struct P:\n        a: i32\n    impl P:\n        fn get(self) -> i32: self.a\n    p := P {{ a: +1 }}\n    p.get()\n"
        );
    }
    out
}

/// A chain of `n` functions down to one that reads a top-level `let`,
/// and `n` crossing closures, each calling the head of the chain
/// (`fn.crossing.global`).
#[must_use]
pub fn crossing_chain(n: usize) -> String {
    let mut s = String::from(
        "use std.meta.Wire\n\nfn run(code: fn() -> i32 + Wire) -> i32:\n    code()\n\nlet counter = +0\n\n",
    );
    let _ = writeln!(s, "fn g{n}() -> i32:\n    counter\n");
    for i in (0..n).rev() {
        let _ = writeln!(s, "fn g{i}() -> i32:\n    g{}()\n", i + 1);
    }
    s.push_str("pub fn main() -> void:\n");
    for _ in 0..n {
        s.push_str("    _ := run(fn() -> i32: g0())\n");
    }
    s
}

/// `n` enums, each with a `Serialize` derivation block of its own.
#[must_use]
pub fn enum_views(n: usize) -> String {
    let mut s = String::from(
        "use std.encoding.Serialize\nuse std.meta.Structure\n\npub fn main() -> void: pass\n",
    );
    for i in 0..n {
        let _ = write!(
            s,
            "\nenum E{i}:\n    A(v: i32)\n\nimpl Serialize for E{i} by Structure:\n    Self += []\n"
        );
    }
    s
}

/// `n` calls each passing `&mut` of an element of one list beside another
/// argument, which asks `ref.excl.args` (#2134).
#[must_use]
pub fn element_loan_calls(n: usize) -> String {
    let mut s = String::from(
        "fn bump(x: &mut i32, by: i32) -> void:\n    *x += by\n\npub fn main() -> void $ Console:\n    let mut xs: List[i32] = [+0, +0, +0]\n",
    );
    for i in 0..n {
        let _ = writeln!(
            s,
            "    by{i} := xs[{}]\n    bump(&mut xs[{}], by{i})",
            (i + 1) % 3,
            i % 3
        );
    }
    s.push_str("    println(xs[0])\n");
    s
}

/// `n` calls each passing a reference to one local beside another
/// argument: each is a site loan whose argument region is its own
/// component (#2154).
#[must_use]
pub fn reference_calls(n: usize) -> String {
    let mut s = String::from(
        "fn look(x: &i32, by: i32) -> i32:\n    *x + by\n\npub fn main() -> void $ Console:\n    let a = +1\n    let mut t = +0\n",
    );
    for _ in 0..n {
        s.push_str("    t += look(&a, t)\n");
    }
    s.push_str("    println(t)\n");
    s
}

/// `n` built-in pushes, each onto an element of one list, whose argument
/// takes `&mut` of another list (`ref.elem.access.live`).
#[must_use]
pub fn element_receiver_pushes(n: usize) -> String {
    let mut s = String::from(
        "fn grow(v: &mut List[i32]) -> i32:\n    v.push(+1)\n    +0\n\npub fn main() -> void $ Console:\n    let mut xs: List[List[i32]] = [[+0], [+0], [+0]]\n    let mut ys: List[i32] = []\n",
    );
    for i in 0..n {
        let _ = writeln!(s, "    xs[{}].push(grow(&mut ys))", i % 3);
    }
    s.push_str("    println(xs[0][0])\n");
    s
}

/// One struct of `n` fields, built with every field and read field by
/// field, and a function that takes it by value: the scale check's
/// `wide-struct` shape.
#[must_use]
pub fn wide_struct(n: usize) -> String {
    let mut s = String::from("struct Wide:\n");
    for i in 0..n {
        let _ = writeln!(s, "    f{i}: i32");
    }
    s.push_str("\nfn total(w: Wide) -> i32:\n    w.f0\n");
    s.push_str("\npub fn main() -> void $ Console:\n    let t = +0\n    w := Wide {\n");
    for i in 0..n {
        let _ = writeln!(s, "        f{i}: +1,");
    }
    s.push_str("    }\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = t + w.f{i}");
    }
    s.push_str("    println(\"${t + total(w)}\")\n");
    s
}

/// One function whose row names `n` traits, each declaring a method of
/// one name, and uses each with `$.use`: the scale check's `row-traits`
/// shape, plus a caller under the same keys in reverse order.
#[must_use]
pub fn row_traits(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = write!(s, "trait R{i}:\n    fn r(&self) -> i32\n\n");
    }
    let keys: Vec<String> = (0..n).map(|i| format!("R{i}")).collect();
    let _ = writeln!(s, "fn needs() -> i32 $ Console + {}:", keys.join(" + "));
    s.push_str("    let t = +0\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = t + $.use(R{i}).r()");
    }
    s.push_str("    t\n\n");
    let reversed: Vec<&str> = keys.iter().rev().map(String::as_str).collect();
    let _ = writeln!(
        s,
        "fn caller() -> i32 $ Console + {}:",
        reversed.join(" + ")
    );
    s.push_str("    needs()\n\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// `n` types that implement `Disposable`, each disposed by a `using`
/// binding in a function main calls: the form of the scale check's
/// `syntax-items` shape that grew.
#[must_use]
pub fn using_bindings(n: usize) -> String {
    let mut s = String::from("use std.ops.Disposable\n\n");
    for i in 0..n {
        let _ = write!(
            s,
            "struct Res{i}:\n    n: i32\n\nimpl Disposable for Res{i}:\n    fn dispose(&mut self) -> void:\n        pass\n\nfn run{i}(x: i32) -> i32:\n    using res = box(Res{i} {{ n: x }})\n    x\n\n"
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let t = +0\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = run{i}(t)");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` traits that each declare a method of one name, with a defaulted
/// parameter, each implemented by its own struct and called once: the
/// scale check's `type-defaults` shape.
#[must_use]
pub fn same_name_traits(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = write!(
            s,
            "trait Mix{i}[Rhs = Self]:\n    fn mix(&self, other: Rhs) -> i32\n\nstruct P{i}:\n    a: i32\n\nimpl Mix{i} for P{i}:\n    fn mix(&self, other: P{i}) -> i32: self.a + other.a\n\n"
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let t = +0\n");
    for i in 0..n {
        let _ = writeln!(
            s,
            "    p{i} := P{i} {{ a: +1 }}\n    t = p{i}.mix(P{i} {{ a: t }})"
        );
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// One struct implementing `n` traits, each declaring its own method,
/// and each method called once: #2029's shape.
#[must_use]
pub fn struct_of_many_traits(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = write!(s, "trait T{i}:\n    fn m{i}(&self) -> i32\n\n");
    }
    s.push_str("struct S:\n    v: i32\n\n");
    for i in 0..n {
        let _ = write!(
            s,
            "impl T{i} for S:\n    fn m{i}(&self) -> i32: self.v + {i}\n\n"
        );
    }
    s.push_str("fn run() -> i32:\n    s := S { v: +1 }\n    let total = +0\n");
    for i in 0..n {
        let _ = writeln!(s, "    total = total + s.m{i}()");
    }
    s.push_str("    total\n\npub fn main() -> void $ Console:\n    println(\"${run()}\")\n");
    s
}

/// #2029's shape across modules: `traits.hd` declares `n` traits,
/// `impls.hd` a struct implementing each, and each of `n` more modules
/// calls one of its methods.
#[must_use]
pub fn struct_of_many_traits_called_from_modules(n: usize) -> MemorySources {
    let mut src = MemorySources::default();
    let mut traits = String::new();
    for i in 0..n {
        let _ = write!(traits, "pub trait T{i}:\n    fn m{i}(&self) -> i32\n\n");
    }
    src.insert("traits.hd", &traits);
    let mut impls = String::new();
    for i in 0..n {
        let _ = writeln!(impls, "use pkg.traits.T{i}");
    }
    impls.push_str("\npub struct S:\n    pub v: i32\n\n");
    for i in 0..n {
        let _ = write!(
            impls,
            "impl T{i} for S:\n    fn m{i}(&self) -> i32: self.v + {i}\n\n"
        );
    }
    src.insert("impls.hd", &impls);
    for i in 0..n {
        src.insert(
            &format!("c{i}.hd"),
            &format!(
                "use pkg.impls.S\nuse pkg.traits.T{i}\n\npub fn call{i}(s: S) -> i32: s.m{i}()\n"
            ),
        );
    }
    src.insert(
        "main.hd",
        "pub fn main() -> void $ Console:\n    println(\"0\")\n",
    );
    src
}

/// One struct of `n` fields, and `n` functions that each hold a tuple of
/// two values of it and compare them: review F15's shape, with the
/// struct inside a body's own tuple type so the body's containment walk
/// reaches its fields.
#[must_use]
pub fn compared_wide_values(n: usize) -> String {
    let mut s = String::from("@derive(Eq)\nstruct Wide:\n");
    for i in 0..n {
        let _ = writeln!(s, "    f{i}: i32");
    }
    for i in 0..n {
        let _ = write!(
            s,
            "\nfn same{i}(a: Wide, b: Wide) -> bool:\n    pair := (a, b)\n    pair._0 == pair._1\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// A trait and `n` generic structs, each implementing it by calling the
/// method through its parameter's bound: review F11's shape, where each
/// body's init facts listed every impl method of the module.
#[must_use]
pub fn bound_dispatch_impls(n: usize) -> String {
    let mut s = String::from("trait Get:\n    fn get(&self) -> i32\n");
    for i in 0..n {
        let _ = write!(
            s,
            "\nstruct W{i}[A]:\n    v: A\n\nimpl[A < Get] Get for W{i}[A]:\n    fn get(&self) -> i32: self.v.get()\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// A trait, `n` structs implementing it, and `n` functions each calling
/// it through a trait value: #1936's trait-value form.
#[must_use]
pub fn trait_value_dispatch_impls(n: usize) -> String {
    let mut s = String::from("trait Get:\n    fn get(&self) -> i32\n");
    for i in 0..n {
        let _ = write!(
            s,
            "\nstruct W{i}:\n    v: i32\n\nimpl Get for W{i}:\n    fn get(&self) -> i32: self.v\n\nfn call{i}(g: &dyn Get) -> i32: g.get()\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// `x.go(if true: x.go(…) else: +0)` nested `depth` deep under an `i32`
/// binding, with three instantiations of `Go` for `X`: review F9's shape.
#[must_use]
pub fn nested_method_choice(depth: usize) -> String {
    let mut s =
        String::from("trait Go[A]:\n    fn go(&self, a: A) -> A\n\nstruct X:\n    n: i32\n");
    for t in ["i32", "i64", "f64"] {
        let _ = write!(
            s,
            "\nimpl Go[{t}] for X:\n    fn go(&self, a: {t}) -> {t}: a\n"
        );
    }
    let mut e = String::from("+0");
    for _ in 0..depth {
        e = format!("x.go(if true: {e} else: +0)");
    }
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    x := X {{ n: 1 }}\n    let y: i32 = {e}\n    println(\"$y\")\n"
    );
    s
}

/// `n` instantiations `impl Tr[A_i] for X` and `n` calls `x.go(A_i { })`:
/// review F10's shape.
#[must_use]
pub fn instantiation_per_argument(n: usize) -> String {
    let mut s =
        String::from("trait Tr[A]:\n    fn go(&self, a: A) -> i32\n\nstruct X:\n    n: i32\n");
    for i in 0..n {
        let _ = write!(
            s,
            "\nstruct A{i}:\n    n: i32\n\nimpl Tr[A{i}] for X:\n    fn go(&self, a: A{i}) -> i32: a.n\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    x := X { n: 1 }\n    let t = +0\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = t + x.go(A{i} {{ n: 1 }})");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// One type parameter bounded by `n` traits, each declaring one method,
/// and one call of each method on a value of it: the scale check's
/// `param-bounds` shape.
#[must_use]
pub fn param_bounds(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = write!(s, "trait B{i}:\n    fn b{i}(&self) -> i32\n\n");
    }
    let bounds: Vec<String> = (0..n).map(|i| format!("B{i}")).collect();
    let _ = writeln!(s, "fn bounded[T < {}](x: T) -> i32:", bounds.join(" & "));
    s.push_str("    let t = +0\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = t + x.b{i}()");
    }
    s.push_str("    t\n\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// One type parameter bounded by `n` traits, each declaring one function
/// with no receiver, and one `T::s{i}()` call of each.
#[must_use]
pub fn param_assoc_calls(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = write!(s, "trait S{i}:\n    fn s{i}() -> i32\n\n");
    }
    let bounds: Vec<String> = (0..n).map(|i| format!("S{i}")).collect();
    let _ = writeln!(s, "fn bounded[T < {}]() -> i32:", bounds.join(" & "));
    s.push_str("    let t = +0\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = t + T::s{i}()");
    }
    s.push_str("    t\n\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// A tuple type, value and pattern nested `n` deep: the scale check's
/// `tuple-nest`.
#[must_use]
pub fn tuple_nest(n: usize) -> String {
    let ty = format!("{}i32{}", "(i32, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, ".repeat(n), ")".repeat(n));
    let mut pattern = String::from("z");
    for i in (0..n).rev() {
        pattern = format!("(a{i}, {pattern})");
    }
    format!(
        "pub fn main() -> void $ Console:\n    let t = +1\n    let x: {ty} = {value}\n    let {pattern} = x\n    t = z\n    println(\"$t\")\n"
    )
}

/// An option type, value and pattern nested `n` deep: the scale check's
/// `option-nest`.
#[must_use]
pub fn option_nest(n: usize) -> String {
    let ty = format!("i32{}", "?".repeat(n));
    let value = format!("{}t{}", ".Some(".repeat(n), ")".repeat(n));
    let pattern = format!("{}v{}", ".Some(".repeat(n), ")".repeat(n));
    // At depth 0 the binding pattern matches every value.
    let rest = if n == 0 { "" } else { "        _ => +0\n" };
    format!(
        "pub fn main() -> void $ Console:\n    let t = +0\n    let o: {ty} = {value}\n    t = match o:\n        {pattern} => v\n{rest}    println(\"$t\")\n"
    )
}

/// A `!Copy` struct held `n` tuples deep through named aliases
/// (`type D{i} = (D{i-1}, i32)`), and a function reading a value of each
/// depth, deepest first: each copy question's answer is a blocker below
/// every level asked before it.
#[must_use]
pub fn blocked_tuple_aliases(n: usize) -> String {
    let mut s = String::from("struct T:\n    n: i32\n\nimpl !Copy for T\n\ntype D0 = (T, i32)\n");
    for i in 1..=n {
        let _ = writeln!(s, "type D{i} = (D{}, i32)", i - 1);
    }
    for i in (0..=n).rev() {
        let _ = write!(s, "\nfn pass{i}(x: D{i}) -> D{i}: x\n");
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// A tuple pattern nested `n` deep binding `a{i}` at depth `i`, and a
/// reference to each binding: each reference asks its binding's scope.
#[must_use]
pub fn referenced_pattern_nest(n: usize) -> String {
    let ty = format!("{}i32{}", "(i32, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, ".repeat(n), ")".repeat(n));
    let mut pattern = String::from("z");
    for i in (0..n).rev() {
        pattern = format!("(a{i}, {pattern})");
    }
    let mut s = format!(
        "pub fn main() -> void $ Console:\n    let t = +1\n    let x: {ty} = {value}\n    let {pattern} = x\n"
    );
    for i in 0..n {
        let _ = writeln!(s, "    let r{i} = &a{i}\n    t = t + *r{i}");
    }
    s.push_str("    println(\"$t $z\")\n");
    s
}

/// `n` functions, each declaring a local trait `T{i}` with a method
/// `get{i}`, and `name` too when `shared`, and failing one call
/// `q.get()` on an `i32`: #1933's shape. Every other function's trait
/// declares `get` but is not available, and every function adds a
/// method name to the program.
#[must_use]
pub fn failing_local_trait_calls(n: usize, shared: bool) -> String {
    let mut s = String::new();
    for i in 0..n {
        let get = if shared {
            "        fn get(self) -> i32\n"
        } else {
            ""
        };
        let _ = write!(
            s,
            "fn call{i}(q: i32) -> i32:\n    trait T{i}:\n{get}        fn get{i}(self) -> i32\n    q.get()\n\n"
        );
    }
    s
}

// #2622, a question about one local costs O(1), so a body's cost
// is linear in its locals.
/// `n` `let mut` locals, each passed by `&mut` three times.
#[must_use]
pub fn many_mut_locals(n: usize) -> String {
    let mut s = String::from(
        "fn bump(x: &mut i32) -> void:\n    *x = *x + 1\n\npub fn main() -> void $ Console:\n",
    );
    for i in 0..n {
        let _ = writeln!(s, "    let mut v{i}: i32 = 0");
    }
    for i in 0..n {
        for _ in 0..3 {
            let _ = writeln!(s, "    bump(&mut v{i})");
        }
    }
    s.push_str("    println(v0)\n");
    s
}

// #2623, a call cycle's inferred row settles by a worklist, so each
// edge is revisited only when its callee's row grew.
/// The issue's `gen.py N fwd`, with `fan` calls per function: a cycle of `n`
/// functions, `g_i` calling the next `fan` ones in source order, the last
/// printing, so the inferred `$ Console` crosses the whole cycle.
#[must_use]
pub fn call_cycle(n: usize, fan: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(
            s,
            "fn g{i}(n: i32) -> i32:\n    if n == 0:\n        return 0"
        );
        if i == n - 1 {
            s.push_str("    println(\"x\")\n");
        }
        for k in 1..=fan {
            let _ = writeln!(s, "    g{}(n - 1)", (i + k) % n);
        }
        s.push('\n');
    }
    s.push_str("pub fn main() -> void $ Console:\n    println(g0(3))\n");
    s
}

// #2679, an enum's shared data is checked with one name index of
// its variants, one lookup per syntax variant, not a scan per variant.
#[must_use]
pub fn shared_data_enum(n: usize) -> String {
    let mut out = String::from("enum Code(code: i32):\n");
    for i in 0..n {
        let _ = writeln!(out, "    V{i} -> Code({i})");
    }
    out.push_str("\npub fn main() -> void $ Console:\n    c := Code.V0\n    println(c.code)\n");
    out
}

// a call cycle whose callee is checked before its caller keeps its
// blocked verdicts across settles, so a settle does not re-walk the chain.
/// `call_cycle` reversed: `g_i` calls the previous `fan` functions, so each
/// body is checked after the callees it calls and the cycle closes last.
#[must_use]
pub fn call_cycle_rev(n: usize, fan: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(
            s,
            "fn g{i}(n: i32) -> i32:\n    if n == 0:\n        return 0"
        );
        if i == n - 1 {
            s.push_str("    println(\"x\")\n");
        }
        for k in 1..=fan.min(n) {
            let _ = writeln!(s, "    g{}(n - 1)", (i + n - k) % n);
        }
        s.push('\n');
    }
    s.push_str("pub fn main() -> void $ Console:\n    println(g0(3))\n");
    s
}

/// #2620: `depth` nested closure arguments, each to a method of `X` that
/// chooses among `k` instantiations of `Tk` by the closure's result.
#[must_use]
pub fn nested_closure_choices(k: usize, depth: usize) -> String {
    let tys = [
        "string", "i32", "i64", "u8", "u16", "u32", "u64", "i8", "i16", "f32", "f64", "bool",
    ];
    let mut s = String::from(
        "trait Tk[T]:\n    fn tk(&self, f: fn(i32) -> T) -> T\n\nstruct X:\n    v: i32\n\n",
    );
    for t in &tys[..k] {
        let _ = write!(
            s,
            "impl Tk[{t}] for X:\n    fn tk(&self, f: fn(i32) -> {t}) -> {t}: f(self.v)\n\n"
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    let x = X { v: 1 }\n");
    for i in 0..depth {
        let pad = "    ".repeat(i + 1);
        let _ = writeln!(s, "{pad}let r{i} = x.tk(fn(a{i}):");
    }
    for i in (0..depth).rev() {
        let pad = "    ".repeat(i + 1);
        let _ = writeln!(s, "{pad}    \"a\"\n{pad})");
    }
    s.push_str("    println(\"done\")\n");
    s
}

/// The nested functions of [`nested`], each generic and calling the one
/// around it.
#[must_use]
pub fn nested_generic(depth: usize) -> String {
    let mut source = nested(depth);
    for i in (0..depth).rev() {
        source = source.replace(&format!("fn g{i}(k:"), &format!("fn g{i}[T{i}](k:"));
        source = source.replace(&format!("g{i}("), &format!("g{i}::[i32]("));
        if i > 0 {
            let header = format!("{}fn g{i}[T{i}](k: i32) -> void:\n", "    ".repeat(i + 1));
            let use_parent = format!("{}g{}::[i32](0)\n", "    ".repeat(i + 2), i - 1);
            source = source.replace(&header, &format!("{header}{use_parent}"));
        }
    }
    source
}

/// `depth` matches inside each other, each on every variant of an enum of
/// `width`.
#[must_use]
pub fn exhaustive_enum_matches(width: usize, depth: usize) -> String {
    let mut s = String::from("enum Wide:\n");
    for k in 0..width {
        let _ = writeln!(s, "    V{k}");
    }
    let _ = writeln!(s, "\nfn run{width}_{depth}(value: Wide) -> usize:");
    for level in 0..depth {
        let indent = "    ".repeat(2 * level + 1);
        let _ = writeln!(s, "{indent}match value:");
        for k in 0..width - 1 {
            let _ = writeln!(s, "{indent}    .V{k} => {k}");
        }
        let _ = writeln!(s, "{indent}    .V{} =>", width - 1);
    }
    let _ = writeln!(s, "{}0", "    ".repeat(2 * depth + 1));
    s
}

/// A write through an exclusive loan inside `depth` loops, beside the
/// pattern of [`referenced_pattern_nest`] on another root.
#[must_use]
pub fn unrelated_exclusive_loan(depth: usize, n: usize) -> String {
    let mut source = String::from(
        "pub fn main() -> void $ Console:\n    let mut guard = +0\n    let exclusive = &mut guard\n",
    );
    for level in 0..depth {
        let _ = writeln!(
            source,
            "{}for tick{level} in 0..1:",
            "    ".repeat(level + 1)
        );
    }
    let indent = "    ".repeat(depth);
    for line in referenced_pattern_nest(n).lines().skip(1) {
        if line.starts_with("    println") {
            let _ = writeln!(source, "{indent}    *exclusive += 1");
        }
        let _ = writeln!(source, "{indent}{line}");
    }
    source
}

/// `n` constants, each read twice by a function, every other one
/// reassigned by another.
#[must_use]
pub fn top_level_constants(n: usize) -> String {
    let mut source = String::new();
    for i in 0..n {
        let _ = writeln!(source, "let x{i}: i64 = {i}");
    }
    for i in 0..n {
        if i % 2 == 0 {
            let _ = writeln!(source, "\nfn set{i}() -> void:");
            let _ = writeln!(source, "    x{i} = x{i} + 1");
        }
        let _ = writeln!(source, "\nfn get{i}() -> i64:");
        let _ = writeln!(source, "    x{i} + x{i}");
    }
    source
}

/// A function of a const parameter and `width` inputs, each a pair of
/// pairs `depth` deep that holds the parameter in each leaf, with `calls`
/// calls that infer it: from one body, where the function is local, or
/// each from its own.
#[must_use]
pub fn const_inferred_calls(
    width: usize,
    depth: usize,
    calls: usize,
    across_bodies: bool,
) -> String {
    let mut out =
        String::from("struct Fixed[N < const usize]:\n    value: i32\ntype Layer0[T] = T\n");
    for level in 1..=depth {
        let before = level - 1;
        let _ = writeln!(
            out,
            "type Layer{level}[T] = (Layer{before}[T], Layer{before}[T])"
        );
    }
    let parameters = (0..width)
        .map(|i| format!("p{i}: Layer{depth}[Fixed[N]]"))
        .collect::<Vec<_>>()
        .join(", ");
    let arguments = vec!["value"; width].join(", ");
    if across_bodies {
        let _ = writeln!(
            out,
            "fn inner[N < const usize]({parameters}) -> void:\n    pass"
        );
        for caller in 0..calls {
            let _ = writeln!(
                out,
                "fn outer{caller}(value: Layer{depth}[Fixed[4]]) -> void:\n    inner({arguments})"
            );
        }
    } else {
        let _ = writeln!(out, "fn outer(value: Layer{depth}[Fixed[4]]) -> void:");
        let _ = writeln!(
            out,
            "    fn inner[N < const usize]({parameters}) -> void:\n        pass"
        );
        for _ in 0..calls {
            let _ = writeln!(out, "    inner({arguments})");
        }
    }
    out
}

/// A function that pushes to each of `n` top-level lists.
#[must_use]
pub fn pushes_to_top_level_lists(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(s, "let mut xs{i}: List[i32] = []");
    }
    s.push_str("\nfn push_all() -> void:\n");
    for i in 0..n {
        let _ = writeln!(s, "    xs{i}.push(+1)");
    }
    s.push_str("    ()\n");
    s
}

/// `n` exclusive loans of one local, each used by the next line's call.
#[must_use]
pub fn loans_of_one_local(n: usize) -> String {
    let mut s = String::from(
        "fn bump(x: &mut i32, y: &i32) -> void:\n    *x = *x + *y\n\npub fn main() -> void $ Console:\n    let mut v: i32 = 0\n    let w: i32 = 1\n",
    );
    for i in 0..n {
        let _ = write!(s, "    let r{i} = &mut v\n    bump(r{i}, &w)\n");
    }
    s.push_str("    println(v)\n");
    s
}

/// A function whose result is a tuple of `width` opaque types.
#[must_use]
pub fn opaque_results(width: usize) -> String {
    let mut out = String::from("fn wide() -> (");
    for i in 0..width {
        out.push_str(if i == 0 {
            "impl Display"
        } else {
            ", impl Display"
        });
    }
    out.push_str(
        "):
    (",
    );
    for i in 0..width {
        let _ = write!(out, "{}{i}", if i == 0 { "" } else { ", " });
    }
    out.push_str(
        ")
pub fn main() -> void $ Console:
    _ := wide()
",
    );
    out
}

/// `width` uses of a requirement that a provider of a wider trait supplies,
/// under `depth` providers, or each in its own body. The wider trait has
/// `graph` more supertraits.
#[must_use]
pub fn supplied_requirements(width: usize, depth: usize, graph: usize, bodies: bool) -> String {
    let mut out = String::from("trait Base:\n    fn base(&self) -> i32\n");
    for i in 0..graph {
        let _ = writeln!(out, "trait Side{i}:\n    pass");
    }
    out.push_str("trait Named < Base");
    for i in 0..graph {
        let _ = write!(out, " & Side{i}");
    }
    out.push_str(":\n    fn name(&self) -> i32\nstruct Source:\n    n: i32\nimpl Base for Source:\n    fn base(&self) -> i32: self.n\n");
    for i in 0..graph {
        let _ = writeln!(out, "impl Side{i} for Source:\n    pass");
    }
    out.push_str("impl Named for Source:\n    fn name(&self) -> i32: self.n\nfn needs() -> i32 $ Base:\n    $.use(Base).base()\n");
    if bodies {
        for i in 0..width {
            let _ = writeln!(out, "fn worker_{i}() -> i32 $ Named:\n    needs()");
        }
    } else {
        out.push_str("fn run() -> i32 $ Named:\n    let total = +0\n");
        let mut indent = "    ".to_owned();
        for _ in 0..depth {
            let _ = writeln!(out, "{indent}$.with(Named=box(Source {{ n: 1 }})):");
            indent.push_str("    ");
        }
        for _ in 0..width {
            let _ = writeln!(out, "{indent}total += needs()");
        }
        out.push_str("    total\n");
    }
    out.push_str("pub fn main() -> void $ Console:\n    $.with(Named=box(Source { n: 1 })):\n");
    if bodies {
        out.push_str("        let total = +0\n");
        for i in 0..width {
            let _ = writeln!(out, "        total += worker_{i}()");
        }
        out.push_str("        println(total)\n");
    } else {
        out.push_str("        println(run())\n");
    }
    out
}

/// `n` uses of a requirement that each of `n` keys in the row supplies, each
/// under a provider that does not.
#[must_use]
pub fn competing_scopes(n: usize) -> String {
    let mut source = String::from("trait Base:\n    fn base(&self) -> i32\n");
    for i in 0..n {
        let _ = writeln!(source, "trait Supplier_{i} < Base:\n    pass");
    }
    source.push_str("trait Other:\n    fn other(&self) -> i32\ntrait Unrelated < Other:\n    pass\nstruct Noise: pass\nimpl Other for Noise:\n    fn other(&self) -> i32: +0\nimpl Unrelated for Noise:\n    pass\nfn needs() -> i32 $ Base:\n    $.use(Base).base()\nfn run() -> i32 $ ");
    for i in 0..n {
        if i > 0 {
            source.push_str(" + ");
        }
        let _ = write!(source, "Supplier_{i}");
    }
    source.push_str(":\n    let total = +0\n");
    for _ in 0..n {
        source.push_str("    $.with(Unrelated=box(Noise {})):\n        total += needs()\n");
    }
    source.push_str("    total\npub fn main() -> void:\n    pass\n");
    source
}

/// `n` uses of a requirement with a binding, under `n` providers whose
/// binding is another.
#[must_use]
pub fn constrained_competing_scopes(n: usize) -> String {
    let mut source = String::from(
        "trait Base:\n    type Item\n    fn base(&self) -> i32\ntrait Other:\n    fn other(&self) -> i32\ntrait Unrelated < Other:\n    pass\nstruct Noise: pass\nimpl Base for Noise:\n    type Item = i32\n    fn base(&self) -> i32: +0\nimpl Other for Noise:\n    fn other(&self) -> i32: +0\nimpl Unrelated for Noise:\n    pass\n",
    );
    for i in 0..n {
        let _ = writeln!(
            source,
            "trait Bad_{i} < Base[Item = i32]:\n    pass\nimpl Bad_{i} for Noise:\n    pass"
        );
    }
    source.push_str("trait Good < Base[Item = string]:\n    pass\nfn needs() -> i32 $ Base[Item = string]:\n    $.use(Base[Item = string]).base()\nfn run() -> i32 $ Good:\n    $.with(");
    for i in 0..n {
        if i > 0 {
            source.push_str(", ");
        }
        let _ = write!(source, "Bad_{i}=box(Noise {{}})");
    }
    source.push_str("):\n        let total = +0\n");
    for _ in 0..n {
        source.push_str("        $.with(Unrelated=box(Noise {})):\n            total += needs()\n");
    }
    source.push_str("        total\npub fn main() -> void:\n    pass\n");
    source
}

/// #2274: a match on a tuple of `width` `bool`s with two arms per column,
/// `true` there and `_` elsewhere, then `false` there: the first two arms
/// cover every value, so the rest are unreachable.
#[must_use]
pub fn two_arms_per_column(width: usize) -> String {
    let mut s = String::from("fn pick(t: (");
    s.push_str(&vec!["bool"; width].join(", "));
    s.push_str(")) -> i32:\n    match t:\n");
    for i in 0..width {
        for (k, b) in ["true", "false"].into_iter().enumerate() {
            let mut cells = vec!["_"; width];
            cells[i] = b;
            let _ = writeln!(s, "        ({}) => {}", cells.join(", "), 2 * i + k);
        }
    }
    s
}

/// A call whose `width` bounds each rest on a chain of `depth`
/// implementations down to one that asks `'static` of the value.
#[must_use]
pub fn outlives_proofs(width: usize, depth: usize, constants: bool) -> String {
    let extra = if constants { ", N < const usize" } else { "" };
    let target = if constants {
        "Wrapped[T, N]"
    } else {
        "Wrapped[T]"
    };
    let mut text = format!(
        "struct Wrapped[T{extra}]:\n    value: T\ntrait Seed0:\n    pass\nimpl[T < 'static{extra}] Seed0 for {target}:\n    pass\n"
    );
    for d in 1..=depth {
        let _ = write!(
            text,
            "trait Seed{d}:\n    pass\nimpl[T < Seed{}{extra}] Seed{d} for {target}:\n    pass\n",
            d - 1,
        );
    }
    for i in 0..width {
        let _ = write!(
            text,
            "trait Branch{i}:\n    pass\nimpl[T < Seed{depth}{extra}] Branch{i} for {target}:\n    pass\n",
        );
    }
    text.push_str("fn require[T < ");
    for i in 0..width {
        if i != 0 {
            text.push_str(" & ");
        }
        let _ = write!(text, "Branch{i}");
    }
    text.push_str("](value: T) -> void: pass\nfn accepted(value: ");
    for _ in 0..depth + 2 {
        text.push_str("Wrapped[");
    }
    text.push('(');
    for i in 0..width {
        if i != 0 {
            text.push_str(", ");
        }
        text.push_str("&'static i32");
    }
    text.push(')');
    for _ in 0..depth + 2 {
        text.push_str(if constants { ", 0]" } else { "]" });
    }
    text.push_str(") -> void: require(value)\npub fn main() -> void: pass\n");
    text
}

/// [`outlives_proofs`], where the head of an implementation asks for
/// `'static`.
#[must_use]
pub fn outlives_proofs_by_head(width: usize, depth: usize) -> String {
    let mut text = String::from(
        "struct Wrapped[T]:\n    value: T\nstruct Pair[A, B]:\n    left: A\n    right: B\ntrait Seed0:\n    pass\nimpl[T] Seed0 for Pair[T, &'static i32]:\n    pass\n",
    );
    for d in 1..=depth {
        let _ = write!(
            text,
            "trait Seed{d}:\n    pass\nimpl[T < Seed{}] Seed{d} for Wrapped[T]:\n    pass\n",
            d - 1
        );
    }
    for i in 0..width {
        let _ = write!(
            text,
            "trait Branch{i}:\n    pass\nimpl[T < Seed{depth}] Branch{i} for Wrapped[T]:\n    pass\n"
        );
    }
    text.push_str("fn require[T < ");
    for i in 0..width {
        if i != 0 {
            text.push_str(" & ");
        }
        let _ = write!(text, "Branch{i}");
    }
    text.push_str("](value: T) -> void: pass\nfn accepted['a](value: ");
    for _ in 0..=depth {
        text.push_str("Wrapped[");
    }
    text.push_str("Pair[(");
    for i in 0..width {
        if i != 0 {
            text.push_str(", ");
        }
        text.push_str("&'a i32");
    }
    text.push_str("), &'static i32]");
    for _ in 0..=depth {
        text.push(']');
    }
    text.push_str(
        ") -> void:\n    require(value)\n    require(value)\npub fn main() -> void: pass\n",
    );
    text
}

/// A call whose `width` bounds take a type `depth` deep that holds a
/// lifetime.
#[must_use]
pub fn outlives_proofs_by_argument(width: usize, depth: usize) -> String {
    let mut text = String::from(
        "struct Wrapped[T]:\n    value: T\nstruct Holder:\n    value: i32\ntype Deep[T] = ",
    );
    for _ in 0..depth {
        text.push_str("Wrapped[");
    }
    text.push('T');
    for _ in 0..depth {
        text.push(']');
    }
    text.push('\n');
    for i in 0..width {
        let _ = write!(
            text,
            "trait Branch{i}[A]:\n    pass\nimpl Branch{i}[Deep[&'static i32]] for Holder:\n    pass\n"
        );
    }
    text.push_str("fn require['a, T < ");
    for i in 0..width {
        if i != 0 {
            text.push_str(" & ");
        }
        let _ = write!(text, "Branch{i}[Deep[&'a i32]]");
    }
    text.push_str("](value: T, marker: Deep[&'a i32]) -> void: pass\nfn accepted(value: Holder, marker: Deep[&'static i32]) -> void:\n    require(value, marker)\n    require(value, marker)\npub fn main() -> void: pass\n");
    text
}

/// `width` conversions to a trait value, each resting on the chain of
/// [`outlives_proofs`].
#[must_use]
pub fn conversions_with_outlives_proofs(width: usize, depth: usize) -> String {
    let mut text = String::from(
        "struct Wrapped[T]:\n    value: T\ntrait Seed0:\n    pass\nimpl[T < 'static] Seed0 for Wrapped[T]:\n    pass\n",
    );
    for d in 1..=depth {
        let _ = write!(
            text,
            "trait Seed{d}:\n    pass\nimpl[T < Seed{}] Seed{d} for Wrapped[T]:\n    pass\n",
            d - 1
        );
    }
    let _ = write!(
        text,
        "trait Saved:\n    fn number(&self) -> i32\nimpl[T < Seed{depth}] Saved for Wrapped[T]:\n    fn number(&self) -> i32: +7\nfn accepted(value: &"
    );
    for _ in 0..depth + 2 {
        text.push_str("Wrapped[");
    }
    text.push_str("&'static i32");
    for _ in 0..depth + 2 {
        text.push(']');
    }
    text.push_str(") -> void:\n");
    for i in 0..width {
        let _ = writeln!(text, "    let view{i}: &dyn Saved = value");
    }
    text.push_str("    pass\npub fn main() -> void: pass\n");
    text
}

/// `width` copies of a value whose `AutoClosing` rests on the chain of
/// [`outlives_proofs`]: it holds where the value is `'static`.
#[must_use]
pub fn copies_with_outlives_proofs(width: usize, depth: usize, static_value: bool) -> String {
    let mut text = String::from(
        "use std.ops.{AutoClosing, Disposable}\nstruct Wrapped[T]:\n    value: T\ntrait Seed0:\n    pass\nimpl[T < 'static] Seed0 for Wrapped[T]:\n    pass\n",
    );
    for d in 1..=depth {
        let _ = write!(
            text,
            "trait Seed{d}:\n    pass\nimpl[T < Seed{}] Seed{d} for Wrapped[T]:\n    pass\n",
            d - 1
        );
    }
    let _ = write!(
        text,
        "impl[T < Seed{depth}] Disposable for Wrapped[T]:\n    fn dispose(&mut self) -> void: pass\nimpl[T < Seed{depth}] AutoClosing for Wrapped[T]:\n    pass\nfn accepted['a](value: "
    );
    for _ in 0..depth + 2 {
        text.push_str("Wrapped[");
    }
    text.push_str(if static_value {
        "&'static i32"
    } else {
        "&'a i32"
    });
    for _ in 0..depth + 2 {
        text.push(']');
    }
    text.push_str(") -> void:\n");
    for i in 0..width {
        let _ = writeln!(text, "    let copy{i} = value");
    }
    text.push_str("    pass\npub fn main() -> void: pass\n");
    text
}

/// `width` bodies, each passing a function through `depth` calls that take their row from it.
#[must_use]
pub fn delayed_function_arguments(width: usize, depth: usize) -> String {
    let mut source = String::from(
        "use std.ops.Fn\n\nfn invoke[F, T, R, $ E](call: fn(&F, (T,)) -> R $ E, f: F, value: T) -> R $ E:\n    call(&f, (value,))\n\nfn logged(value: i32) -> i32 $ Console:\n    println(value)\n    value + 1\n\n",
    );
    for i in 0..width {
        let _ = writeln!(source, "fn worker{i}() -> i32:");
        let expression = format!(
            "{}+0{}",
            "invoke(Fn::call, logged, ".repeat(depth),
            ")".repeat(depth),
        );
        let _ = writeln!(source, "    {expression}\n");
    }
    source.push_str("pub fn main() -> void $ Console:\n    println(worker0())\n");
    source
}

/// `n` operators before one operand, `*` and `&` by turns.
#[must_use]
pub fn prefix_operators(n: usize) -> String {
    format!("fn f(x: i32) -> i32:\n    {}x\n", "* & ".repeat(n / 2))
}

/// A list literal of `n` integers whose class the literal joins.
#[must_use]
pub fn joined_list(n: usize) -> String {
    let elems: Vec<String> = (0..n).map(|i| format!("+{i}")).collect();
    format!(
        "fn f() -> usize:\n    xs := [{}]\n    xs.len()\n",
        elems.join(", ")
    )
}

/// `width` constructor calls, each with `depth` conditionals inside each
/// other. One branch alone goes deeper, so the text grows as `width *
/// depth`.
#[must_use]
pub fn newtype_constructors(width: usize, depth: usize) -> String {
    let mut expression = "(if flag: ".repeat(depth);
    expression.push_str("Outer(Key(\"x\"))");
    expression.push_str(&" else: Outer(Key(\"x\")))".repeat(depth));
    let mut source = String::from("type Key(string)\ntype Outer(Key)\n");
    for index in 0..width {
        let _ = writeln!(
            source,
            "fn soft_hint_{index}(flag: bool) -> Key:\n    Key({expression})\n"
        );
    }
    source
}

/// `n` functions of one line.
#[must_use]
pub fn small_functions(n: usize) -> String {
    let mut source = String::new();
    for i in 0..n {
        let _ = writeln!(source, "pub fn add{i:04}(x: i32) -> i32: x + 1");
    }
    source
}

/// What each module of [`module_chain`] holds beside its one function.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Nothing,
    /// A trait whose method every module names alike.
    ATrait,
    /// An implementation of one shared trait at its own argument.
    AnImplementation,
    /// An implementation of a trait of its own, and a call of its method.
    ItsOwnTrait,
}

/// `n` modules, each using the one before it and each with a top-level
/// binding, and a test module for each (#2063).
#[must_use]
pub fn tested_module_chain(n: usize) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("src/m0.hd", "base0 := +1\n\npub fn step0() -> i32: base0\n");
    for i in 1..n {
        let p = i - 1;
        src.insert(
            &format!("src/m{i}.hd"),
            &format!(
                "use pkg.m{p}.step{p}\n\nbase{i} := step{p}()\n\npub fn step{i}() -> i32: base{i} + 1\n"
            ),
        );
    }
    for i in 0..n {
        src.insert(
            &format!("src/m{i}_test.hd"),
            &format!(
                "use pkg.m{i}.step{i}\nuse std.testing.assert_equal\n\nit(\"chain {i}\"):\n    assert_equal(step{i}(), {}, reason=\"counts up\")\n",
                i + 1
            ),
        );
    }
    src
}

/// `n` modules in one unit, since each uses the next: each has a type with a
/// derive and a derivation block beside it, which the linter compares.
#[must_use]
pub fn derives_in_a_ring(n: usize) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("src/probe.hd", include_str!("programs/probe.hd"));
    let one = include_str!("programs/ring.hd");
    for i in 0..n {
        let next = format!("_{}", (i + 1) % n);
        let text = one
            .replace("_next", &next)
            .replace("_this", &format!("_{i}"));
        src.insert(&format!("src/m_{i}.hd"), &text);
    }
    src
}

/// `n` functions, each with facts of every kind that a lint reads.
#[must_use]
pub fn linted_bodies(n: usize) -> String {
    let (shared, body) = include_str!("programs/linted_bodies.hd")
        .split_once("# body\n")
        .unwrap_or_default();
    let bodies = (0..n).map(|i| body.replace("f_0", &format!("f_{i}")));
    shared.to_owned() + &bodies.collect::<String>()
}

/// `n` modules, each calling the one before.
#[must_use]
pub fn module_chain(n: usize, holds: Holds) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("src/main.hd", "pub fn main() -> void:\n    pass\n");
    let shared = matches!(holds, Holds::AnImplementation);
    let own = matches!(holds, Holds::ItsOwnTrait);
    if shared || own {
        let mut text = String::new();
        for i in 0..if shared { 1 } else { n } {
            let name = if shared { String::new() } else { i.to_string() };
            let _ = writeln!(
                text,
                "pub trait Pick{name}[T]:\n    fn pick{name}(self) -> T\n"
            );
        }
        text.push_str("pub struct Receiver:\n    pub n: i32\n");
        src.insert("src/definitions.hd", &text);
    }
    for i in 0..n {
        let name = if own { i.to_string() } else { String::new() };
        let mut text = String::new();
        if shared || own {
            let _ = writeln!(text, "use pkg.definitions.{{Pick{name}, Receiver}}");
        }
        if i == 0 {
            text.push_str("pub fn step() -> i32:\n    +1\n");
        } else {
            let _ = writeln!(
                text,
                "use pkg.m{}.step as previous\n\npub fn step() -> i32:\n    previous() + 1",
                i - 1
            );
        }
        if matches!(holds, Holds::ATrait) {
            text.push_str("\npub trait ContextLabel:\n    fn context_label(self) -> i32\n");
        }
        if shared || own {
            let _ = writeln!(
                text,
                "\npub struct Product:\n    pub id: i32\n\nimpl Pick{name}[Product] for Receiver:\n    fn pick{name}(self) -> Product:\n        Product {{ id: self.n }}"
            );
        }
        if own {
            let _ = writeln!(
                text,
                "\npub fn picked() -> Product:\n    Receiver {{ n: 1 }}.pick{name}()"
            );
        }
        src.insert(&format!("src/m{i}.hd"), &text);
    }
    src
}

/// `n` names passing on one registered value, and `n - 1` fresh values that
/// nothing registers.
#[must_use]
pub fn disposable_aliases(n: usize) -> String {
    let mut s = String::from(
        "use std.ops.Disposable\n\nstruct Guard:\n    id: i32\n\nimpl Disposable for Guard:\n    fn dispose(&mut self) -> void:\n        pass\n\nfn open() -> Result[Guard, i32]:\n    .Ok(Guard { id: +1 })\n\nfn chain() -> Result[void, i32]:\n    using managed = open()?\n    alias_0 := managed\n",
    );
    for i in 1..n {
        let _ = writeln!(
            s,
            "    alias_{i} := alias_{}\n    fresh_{i} := open()?\n    _ := fresh_{i}.id",
            i - 1
        );
    }
    let _ = writeln!(s, "    _ := alias_{}.id\n    .Ok(())", n - 1);
    s
}

/// `n` named constants, each the one before it plus 0, and a const
/// argument that names the last.
#[must_use]
pub fn const_chain(n: usize) -> String {
    let mut s = String::from("struct Wide[N < const u64]:\n    v: i32\n\nc0 := 1\n");
    for i in 1..n {
        let _ = writeln!(s, "c{i} := c{} + 0", i - 1);
    }
    let _ = write!(
        s,
        "\nfn f(a: &Wide[c{}]) -> i32: a.v\n\npub fn main() -> void: pass\n",
        n - 1
    );
    s
}

/// A doubled tuple `n` levels deep passed on: through a generic call
/// (`id(x{n})`), or through an alias chain `type A{i} = (A{i-1}, A{i-1})`.
/// Or a pair of `Two[...Two[S::Item]]` (`n` deep), each node holding a
/// projection, both halves one type, passed on from a parameter; or the
/// same pair over a type parameter `T` (`param`).
#[must_use]
pub fn passed_doubled(shape: &str, n: usize) -> String {
    let mut s = String::new();
    match shape {
        "generic" => s.push_str("fn id[T](v: T) -> T: v\n"),
        "alias" => {
            s.push_str("type A0 = string\n");
            for i in 1..=n {
                let _ = writeln!(s, "type A{i} = (A{}, A{})", i - 1, i - 1);
            }
            let _ = writeln!(s, "fn id(v: A{n}) -> A{n}: v");
        }
        _ => {
            s.push_str(
                "trait Source:\n    type Item\n\nstruct P: pass\n\n\
                 impl Source for P:\n    type Item = string\n\n\
                 struct Two[T]:\n    a: T\n    b: T\n\n",
            );
            // `param`: the chain holds a parameter itself, not only in a
            // projection, so each level leaves it for the environment.
            let param = shape == "param";
            let bottom = if param { "T" } else { "S::Item" };
            let (mut w, mut v) = (String::from(bottom), String::from("string"));
            for _ in 0..n {
                w = format!("Two[{w}]");
                v = format!("Two[{v}]");
            }
            if param {
                let _ = writeln!(s, "fn id[T](v: ({w}, {w})) -> ({w}, {w}): v");
                let _ = writeln!(s, "fn pass_on(v: ({v}, {v})) -> void:\n    _ := id(v)");
            } else {
                let _ = writeln!(s, "fn id[S < Source](s: S, v: ({w}, {w})) -> ({w}, {w}): v");
                let _ = writeln!(
                    s,
                    "fn pass_on(v: ({v}, {v})) -> void:\n    _ := id(P {{}}, v)"
                );
            }
            return s;
        }
    }
    s.push_str("pub fn main() -> void:\n    x0 := \"a\"\n");
    for i in 1..=n {
        let _ = writeln!(s, "    x{i} := (x{}, x{})", i - 1, i - 1);
    }
    let _ = writeln!(s, "    _ := id(x{n})");
    s
}

/// `n` traits, each with an implementation, a newtype and a struct that
/// derive `Eq`, and a struct with a block with no trait that derives
/// `Debug`: `3n` derivations, each finding its template, its heads and
/// its target's block.
#[must_use]
pub fn derived_types(n: usize) -> String {
    let mut s = String::from("use std.meta.Structure\n\n");
    for i in 0..n {
        let _ = write!(
            s,
            "trait T{i}:\n    fn f(self) -> i32\n\nstruct S{i}:\n    a: i32\n\nimpl T{i} for S{i}:\n    fn f(self) -> i32: self.a\n\n@derive(Eq)\ntype M{i}(i32)\n\n@derive(Eq)\nstruct D{i}:\n    a: i32\n\n@derive(Debug)\nstruct B{i}:\n    a: i32\n\nimpl B{i} by Structure:\n    a = []\n\n"
        );
    }
    s
}

/// `struct G[T]` with two fields that grow its argument, `struct H`
/// holding `G[i32]`, and `n` bodies passing a `G[i32]?` and an `H?` to a
/// generic function.
#[must_use]
pub fn growing_generic_calls(n: usize) -> String {
    let mut s = String::from(
        "struct G[T]:\n    x: G[(T, T)]\n    y: G[(T, bool)]\n\nstruct H:\n    g: G[i32]\n\
         \nfn keep[T](t: T) -> T:\n    t\n",
    );
    for i in 0..n {
        let _ = writeln!(
            s,
            "\nfn use{i}():\n    let g: G[i32]? = .None\n    let h: H? = .None\n    \
             let u = keep(g)\n    let v = keep(h)"
        );
    }
    s
}

/// A generic struct instantiated `n` deep through a generic function, on
/// an integer literal.
#[must_use]
pub fn generic_nest(n: usize) -> String {
    format!(
        "struct W[T]:\n    v: T\n\nfn wrap[T](x: T) -> W[T]: W {{ v: x }}\n\npub fn main() -> void $ Console:\n    let t = +0\n    w := {}t{}\n    t = w{}\n    println(\"$t\")\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".v".repeat(n)
    )
}

/// [`generic_nest`] inside a generic function, on its parameter: each
/// level's type `W^i[T]` holds the parameter, not a variable.
#[must_use]
pub fn generic_nest_in_generic(n: usize) -> String {
    format!(
        "struct W[T]:\n    v: T\n\nfn wrap[T](x: T) -> W[T]: W {{ v: x }}\n\nfn nest[T](t: T) -> T:\n    w := {}t{}\n    w{}\n\npub fn main() -> void $ Console:\n    t := nest(+0)\n    println(\"$t\")\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".v".repeat(n)
    )
}

/// [`generic_nest`] with nine parameters: each level's type
/// `W^i[?t, ?a, ..., ?h]` holds the level below and the same eight
/// literal variables, nine variables in all, which stay unbound to the
/// body's end.
#[must_use]
pub fn wide_generic_nest(n: usize) -> String {
    let params = "T, A, B, C, D, E, F, G, H";
    let fields = "v: T, a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H";
    let mut s = format!(
        "struct W[{params}]:\n{}\n\nfn wrap[{params}](v: T, a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H) -> W[{params}]:\n    W {{ v: v, a: a, b: b, c: c, d: d, e: e, f: f, g: g, h: h }}\n\npub fn main() -> void $ Console:\n    let t = +0\n",
        fields
            .split(", ")
            .map(|f| format!("    {f}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    for x in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        let _ = writeln!(s, "    let {x} = +0");
    }
    let _ = writeln!(
        s,
        "    w := {}t{}\n    t = w{}\n    println(\"$t $a $b $c $d $e $f $g $h\")",
        "wrap(".repeat(n),
        ", a, b, c, d, e, f, g, h)".repeat(n),
        ".v".repeat(n)
    );
    s
}

/// `n` functions, each declaring a local struct `P` and an inherent local
/// impl of it, and calling its method: `n` locals of one name, and `n`
/// local impls each seen by one body.
#[must_use]
pub fn local_types(n: usize) -> String {
    let mut out = String::from("pub fn main() -> void: pass\n");
    for i in 0..n {
        let _ = write!(
            out,
            "fn g{i}() -> i32:\n    struct P:\n        a: i32\n        b: i32\n    impl P:\n        fn get{i}(self) -> i32: self.a\n    p := P {{ a: +1, b: +2 }}\n    p.get{i}()\n"
        );
    }
    out
}

/// A ring of `depth` enums, each with `width` variants that hold the next
/// enum at a different wrapper of `T` (`module.marker.structural`, #2512),
/// asked `Send` at `i32`, or at `*Point`, which its `Leaf` reaches.
#[must_use]
pub fn marker_growth(width: usize, depth: usize, bad: bool) -> String {
    let mut s = String::from("use std.meta.Send\n\nstruct Point:\n    x: i32\n\n");
    for k in 0..width {
        let _ = writeln!(s, "struct W{k}[T]:\n    v: T\n");
    }
    for i in 0..depth {
        let _ = writeln!(s, "enum G{i}[T]:\n    Done\n    Leaf(T)");
        for k in 0..width {
            let _ = writeln!(s, "    V{k}(List[G{}[W{k}[T]]])", (i + 1) % depth);
        }
        s.push('\n');
    }
    let arg = if bad { "*Point" } else { "i32" };
    let _ = writeln!(
        s,
        "fn check_send[T < Send](value: T) -> void:\n    pass\n\nfn demo(g: G0[{arg}]) -> void:\n    check_send(g)"
    );
    s
}

/// A value of `Two` doubled `n` levels deep, passed to a `Wire` bound or
/// to a library marker's (`module.marker.structural`).
#[must_use]
pub fn marker_doubled(library: bool, n: usize) -> String {
    let mut s = String::from(
        "use std.meta.{Marker, Wire}\n\npub trait Gpu < Marker\n\nimpl Gpu for string\n\nstruct Two[T]:\n    a: T\n    b: T\n\nfn post[T < Wire](v: T) -> void: pass\n\nfn launch[T < Gpu](v: T) -> void: pass\n\npub fn main() -> void:\n    x0 := \"a\"\n",
    );
    for i in 1..=n {
        let _ = writeln!(s, "    x{i} := Two {{ a: x{}, b: x{} }}", i - 1, i - 1);
    }
    let _ = writeln!(s, "    {}(x{n})", if library { "launch" } else { "post" });
    s
}

/// One body of `n` tracked calls, one per line, whose callee reads the
/// argument texts.
#[must_use]
pub fn tracked_calls(n: usize) -> String {
    let mut s = String::from(
        "use std.meta.Location\n\n@track_caller\nfn at(x: i32) -> i32:\n    if Location::caller_args().is_empty(): 0 else: x\n\npub fn run() -> i32:\n    let s = 0\n",
    );
    for _ in 0..n {
        s.push_str("    s = at(s + 1)\n");
    }
    s.push_str("    s\n");
    s
}

/// A body binding `p0 := (+1, +2)`, then `p{i} := (p{i-1}, p{i-1})` for
/// `n` levels (a type of 2^n leaves and n distinct nodes, while its
/// literals are open), or `x0 := ["a"]`, then `x{i} := [x{i-1}]`.
#[must_use]
pub fn doubled_types(doubled: bool, n: usize) -> String {
    let mut s = String::from("pub fn main() -> void:\n");
    if doubled {
        s.push_str("    p0 := (+1, +2)\n");
        for i in 1..=n {
            let _ = writeln!(s, "    p{i} := (p{}, p{})", i - 1, i - 1);
        }
        let _ = writeln!(s, "    _ := p{n}");
    } else {
        s.push_str("    x0 := [\"a\"]\n");
        for i in 1..=n {
            let _ = writeln!(s, "    x{i} := [x{}]", i - 1);
        }
        let _ = writeln!(s, "    _ := x{n}");
    }
    s
}

/// `k` units of one module each, every module calling `get` on the
/// struct `S` of the root unit's `shared` module: lane 126's measure
/// of the unit slots a module's view scans per receiver head.
#[must_use]
pub fn modules_in_many_units_call_one_type(k: usize) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert(
        "shared.hd",
        "pub trait Get:\n    fn get(&self) -> i32\n\npub struct S:\n    pub v: i32\n\nimpl Get for S:\n    fn get(&self) -> i32: self.v\n",
    );
    for i in 0..k {
        src.insert(
            &format!("d{i}/m.hd"),
            &format!("use pkg.shared.{{S, Get}}\n\npub fn call{i}(s: S) -> i32: s.get()\n"),
        );
    }
    src.insert(
        "main.hd",
        "pub fn main() -> void $ Console:\n    println(\"0\")\n",
    );
    src
}

/// `n` structs, each with its own implementation of `Get` and a function that
/// calls it, so each call is a goal of its own; `Get` has a blanket
/// implementation on `Integer` beside them when `blanket`.
#[must_use]
pub fn calls_of_one_trait(n: usize, blanket: bool) -> String {
    let mut s = String::from("use std.num.Integer\n\ntrait Get:\n    fn get(self) -> i32\n");
    if blanket {
        s.push_str("\nimpl[N < Integer] Get for N:\n    fn get(self) -> i32: 7\n");
    }
    for i in 0..n {
        let _ = write!(
            s,
            "\nstruct S{i}:\n    v: i32\n\nimpl Get for S{i}:\n    fn get(self) -> i32: self.v\n\nfn call{i}(s: S{i}) -> i32: s.get()\n"
        );
    }
    s.push_str("\npub fn main() -> void:\n    pass\n");
    s
}

/// `n` struct declarations, each holding the next by value, over a
/// `!Copy` struct, with a function per level that moves a value of that
/// level's type: the ownership passes ask `Copy` of each level. With
/// `newtype`, each level is a newtype over the next instead.
#[must_use]
pub fn declaration_chain(n: usize, newtype: bool) -> String {
    let mut s = String::from(
        "use std.meta.inline\n\nstruct Bottom:\n    id: i32\n\nimpl !Copy for Bottom\n\n",
    );
    for i in 0..n {
        let (next, inner) = if i + 1 < n {
            (format!("S{}", i + 1), format!("make{}()", i + 1))
        } else {
            ("Bottom".to_owned(), "Bottom { id: 1 }".to_owned())
        };
        let (decl, value) = if newtype {
            (format!("type S{i}({next})"), format!("S{i}({inner})"))
        } else {
            (
                format!("struct S{i}:\n    inner: {next}"),
                format!("S{i} {{ inner: {inner} }}"),
            )
        };
        let _ = write!(
            s,
            "{decl}\n\n@inline(.Never)\nfn keep{i}(x: S{i}) -> S{i}:\n    y := x\n    y\n\nfn make{i}() -> S{i}:\n    keep{i}({value})\n\n"
        );
    }
    s.push_str("pub fn main() -> void:\n    _ := make0()\n");
    s
}
