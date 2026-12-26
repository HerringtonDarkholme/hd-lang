//! Collection's work on whole programs, in the stage that collects:
//! instances, dispatch tables, type hashes and fact contexts.

use std::fmt::Write as _;

use crate::stage_work::{linear, nested, shape};

/// A walk of every path to a shared supertrait doubles at each diamond, and
/// one that waits on every open slot at each call multiplies the tables by
/// the calls (#1987, #2415).
#[test]
fn dispatch_tables_take_linear_work() {
    linear(
        "tables",
        &[
            nested(shape("diamond-depth", |n| diamond(0, n), 6)),
            shape("diamond-width", |n| diamond(n, 20), 40),
            shape("diamond-coercions", |n| repeated(&diamond(10, 20), n), 40),
            shape("late-slots", |n| late_slots(n, 20), 60),
        ],
    );
}

/// A type is hashed and measured once, by its parts' results: the chain's
/// last type is a tree of 2^29 leaves (#1915).
#[test]
fn nested_types_take_linear_work() {
    linear(
        "types",
        &[
            nested(shape("list-type-nest", list_type_nest, 30)),
            nested(shape("doubling-chain", doubling_chain, 7)),
        ],
    );
}

/// Each instance and each release lays out a nest's type and asks whether it
/// holds a `Drop` value. A level's answer comes from the level below it, which
/// is asked once (#1912, #1918, #1989). The instances of `wrap` stay calls, so
/// a release build has one a level.
#[test]
fn nested_values_take_linear_work() {
    linear(
        "values",
        &[
            nested(shape("tuple-pair-nest", tuple_pair_nest, 29)),
            nested(shape("option-nest", option_nest, 29)),
            nested(shape("generic-nest", generic_nest, 7)),
            nested(shape("newtype-nest", newtype_nest, 7)),
        ],
    );
}

/// A field read, a match arm and a call each take a place in a value from the
/// value's one layout (#1909, #1926, #2030).
#[test]
fn value_parts_take_linear_work() {
    linear(
        "parts",
        &[
            shape("wide-struct", wide_struct, 60),
            shape("enum-arms", enum_payload_arms, 60),
            nested(shape("struct-chain", by_value_struct_chain, 30)),
        ],
    );
}

/// Each box counts its own object, so a later use of the list that holds
/// them is no use of the local each value was stored in.
#[test]
fn boxes_in_a_list_take_linear_work() {
    linear("boxes", &[shape("boxes-in-a-list", boxes_in_a_list, 200)]);
}

/// A fact context is one more body to scan, and only for a call whose
/// callee looks a fact up.
#[test]
fn fact_contexts_take_linear_work() {
    const FIND: &str = "if f.find::[Missing]().is_some(): x + 1 else: x";
    linear(
        "facts",
        &[
            shape("facts-unread", |n| facts(n, "x + f.items.len()", ""), 16),
            shape("facts-absent", |n| facts(n, FIND, ""), 16),
            shape(
                "facts-present",
                |n| facts(n, FIND, "box(Missing { key: 1 }), "),
                16,
            ),
        ],
    );
}

/// A chain of `depth` diamonds plus `width` siblings sharing its top.
/// `Target` is deliberately last, after every route through the diamonds.
/// All nodes are methodless except D0/Target, so empty vtables must keep
/// their parent pointers. Both first-path and last-path calls are reachable.
fn diamond(width: usize, depth: usize) -> String {
    let mut s = String::from("trait D0:\n    fn d(&self) -> i32\n\n");
    for i in 0..depth {
        let _ = writeln!(
            s,
            "trait L{i} < D{i}\n\ntrait R{i} < D{i}\n\ntrait D{} < L{i} & R{i}\n",
            i + 1,
        );
    }
    for i in 0..width {
        let _ = writeln!(s, "trait B{i} < D{depth}\n");
    }
    s.push_str("trait Target:\n    fn t(&self) -> i32\n\ntrait Top < ");
    for i in 0..width {
        let _ = write!(s, "B{i} & ");
    }
    let _ = writeln!(s, "D{depth} & Target\n\nstruct S: pass\n");
    s.push_str("impl D0 for S:\n    fn d(&self) -> i32: 1\n\n");
    for i in 0..depth {
        let _ = writeln!(
            s,
            "impl L{i} for S\n\nimpl R{i} for S\n\nimpl D{} for S\n",
            i + 1
        );
    }
    for i in 0..width {
        let _ = writeln!(s, "impl B{i} for S\n");
    }
    s.push_str(
        "impl Target for S:\n    fn t(&self) -> i32: 2\n\nimpl Top for S\n\n\
         fn base(x: &dyn D0) -> i32: x.d()\n\n\
         fn tail(x: &dyn Target) -> i32: x.t()\n\n\
         fn go(x: &dyn Top) -> i32:\n    x.d() + x.t() + base(x) + tail(x)\n\n\
         pub fn main() -> void $ Console:\n    println(go(&S {}))\n",
    );
    s
}

/// `program` with its one line of `main` stated `n` times.
fn repeated(program: &str, n: usize) -> String {
    let line = "    println(go(&S {}))\n";
    program.replace(line, &line.repeat(n))
}

/// #2415: `width` types coerced to `dyn Wide` before any call names
/// `Wide.called`, and a chain of `depth` traits whose `next` slot each
/// body fills only after it coerces the next type. Every `never_called`
/// slot stays pending; `called` and `next` resolve once per table. A
/// function of its own makes each `Wide` value, so that no body grows.
fn late_slots(width: usize, depth: usize) -> String {
    let mut s = String::from(
        "trait Wide:\n    fn called(&self) -> i32\n    fn never_called_wide(&self) -> i32\n\n",
    );
    for i in 0..width {
        let _ = writeln!(
            s,
            "struct W{i}: pass\n\nimpl Wide for W{i}:\n    fn called(&self) -> i32: {i}\n    \
             fn never_called_wide(&self) -> i32: 0\n"
        );
    }
    for i in 0..depth {
        let _ = writeln!(
            s,
            "trait T{i}:\n    fn next(&self) -> i32\n    fn never_called_{i}(&self) -> i32\n\n\
             struct S{i}: pass\n"
        );
        let next = if i + 1 < depth {
            format!(
                "\n        let x: &dyn T{} = &S{} {{}}\n        x.next()",
                i + 1,
                i + 1
            )
        } else {
            " 1".to_owned()
        };
        let _ = writeln!(
            s,
            "impl T{i} for S{i}:\n    fn next(&self) -> i32:{next}\n    \
             fn never_called_{i}(&self) -> i32: 0\n"
        );
    }
    s.push_str("fn sum(all: List[*dyn Wide]) -> i32:\n    let total = +0\n");
    s.push_str("    for w in all:\n        total = total + w.called()\n    total\n\n");
    s.push_str("pub fn main() -> void $ Console:\n    let mut all: List[*dyn Wide] = []\n");
    for i in 0..width {
        let _ = writeln!(s, "    add{i}(&mut all)");
    }
    s.push_str("    println(sum(all))\n");
    if depth > 0 {
        s.push_str("    let x: &dyn T0 = &S0 {}\n    println(x.next())\n");
    }
    for i in 0..width {
        let _ = writeln!(
            s,
            "\nfn add{i}(all: &mut List[*dyn Wide]) -> void:\n    all.push(box(W{i} {{}}))"
        );
    }
    s
}

/// A list type and literal nested `n` deep in one binding: the scale
/// check's `list-type-nest`.
fn list_type_nest(n: usize) -> String {
    let ty = format!("{}i32{}", "List[".repeat(n), "]".repeat(n));
    let value = format!("{}t{}", "[".repeat(n), "]".repeat(n));
    format!(
        "pub fn main() -> void $ Console:\n    let t = +0\n    let xs: {ty} = {value}\n    t = i32(xs.len())\n    println(\"$t\")\n"
    )
}

/// A chain of `levels` generic calls, each at a pair of its own type
/// argument: the last instance's argument has 2^levels leaves, but the
/// chain has only `levels + 1` distinct types. No value has such a type,
/// whose fields the program would have to hold.
fn doubling_chain(levels: usize) -> String {
    let mut s = String::from("struct Pair[A, B]:\n    a: A\n    b: B\n\n");
    for i in 0..levels {
        let _ = writeln!(
            s,
            "fn d{i}[T](x: i32) -> i32:\n    d{}::[Pair[T, T]](x)\n",
            i + 1
        );
    }
    let _ = writeln!(
        s,
        "fn d{levels}[T](x: i32) -> i32:\n    x\n\npub fn main() -> void:\n    _ := d0::[i32](1)"
    );
    s
}

/// `n` calls of one function that `reads` its facts, each call's a list of
/// `beside` and a value of a type of its own.
fn facts(n: usize, reads: &str, beside: &str) -> String {
    let mut s = String::from(
        "use std.meta.{Facts, inline, Inspectable}\nuse std.cli.{Args, args}\n\nstruct Missing:\n    key: usize\n",
    );
    for i in 0..n {
        let _ = writeln!(s, "struct T{i}: pass");
    }
    let _ = write!(
        s,
        "\n@inline(.Never)\nfn look(f: Facts, x: usize) -> usize:\n    {reads}\n\n\
         pub fn main() -> void $ Console + Args:\n    x := args().len()\n    let total: usize = 0\n",
    );
    for i in 0..n {
        let _ = writeln!(
            s,
            "    total += look(Facts {{ items: box::[List[*dyn Inspectable]]([{beside}box(T{i} {{}})]) }}, x)"
        );
    }
    s.push_str("    println(total)\n");
    s
}

/// A tuple type, value and pattern nested `n` deep with two values a
/// level, `(i32, i32, (i32, i32, ...))`: over 16 values from 8 levels on.
fn tuple_pair_nest(n: usize) -> String {
    let ty = format!("{}i32{}", "(i32, i32, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, t, ".repeat(n), ")".repeat(n));
    let mut pattern = String::from("z");
    for i in (0..n).rev() {
        pattern = format!("(a{i}, b{i}, {pattern})");
    }
    format!(
        "pub fn main() -> void $ Console:\n    let t = +1\n    let x: {ty} = {value}\n    let {pattern} = x\n    t = z\n    println(\"$t\")\n"
    )
}

/// An option type, value and pattern nested `n` deep.
fn option_nest(n: usize) -> String {
    let ty = format!("i32{}", "?".repeat(n));
    let value = format!("{}t{}", ".Some(".repeat(n), ")".repeat(n));
    let pattern = format!("{}v{}", ".Some(".repeat(n), ")".repeat(n));
    // At depth 0 the binding pattern matches every value.
    let rest = if n == 0 { "" } else { "        _ => +0\n" };
    format!(
        "pub fn main() -> void $ Console:\n    let t = +0\n    let o: {ty} = {value}\n    t = match o:\n        {pattern} => v\n{rest}    println(\"$t\")\n"
    )
}

/// A generic struct instantiated `n` deep through a generic function.
fn generic_nest(n: usize) -> String {
    format!(
        "use std.meta.inline\n\nstruct W[T]:\n    v: T\n\n@inline(.Never)\nfn wrap[T](x: T) -> W[T]: W {{ v: x }}\n\npub fn main() -> void $ Console:\n    let t = +0\n    w := {}t{}\n    t = w{}\n    println(\"$t\")\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".v".repeat(n)
    )
}

/// A generic newtype nested `n` deep by a call per level: each level's
/// value `N^i[i32]` is a newtype over the level below.
fn newtype_nest(n: usize) -> String {
    format!(
        "use std.meta.inline\n\ntype N[T](T)\n\n@inline(.Never)\nfn wrap[T](x: T) -> N[T]: N(x)\n\npub fn main() -> void $ Console:\n    let t = +0\n    w := {}t{}\n    println(\"${{t}}\")\n    _ := w\n",
        "wrap(".repeat(n),
        ")".repeat(n),
    )
}

/// A struct of `n` fields, each read once (#1926).
fn wide_struct(n: usize) -> String {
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

/// One enum with `n` payload variants, each read by a match arm (#1909).
fn enum_payload_arms(n: usize) -> String {
    let mut s = String::from("enum Big:\n    Zero\n");
    for i in 0..n {
        let _ = writeln!(s, "    V{i}(x: i32)");
    }
    s.push_str("\nfn weigh(b: Big) -> i32:\n    match b:\n        .Zero => +0\n");
    for i in 0..n {
        let _ = writeln!(s, "        .V{i}(x) => x + 1");
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(weigh(Big.Zero))\n");
    s
}

/// One list that `n` lines each push a box to.
fn boxes_in_a_list(n: usize) -> String {
    let mut s =
        String::from("pub fn main() -> void $ Console:\n    let mut all: List[*u32] = []\n");
    for i in 0..n {
        let _ = writeln!(s, "    all.push(box(u32({i})))");
    }
    s.push_str("    println(all.len())\n");
    s
}

/// `n` structs, each holding the one before by value, each with a
/// constructor and a getter that reads the part before: #2030's shape.
fn by_value_struct_chain(n: usize) -> String {
    let mut s = String::from(
        "struct T0:\n    v: i32\n\nfn mk0() -> T0: T0 { v: +1 }\nfn get0(t: T0) -> i32: t.v\n",
    );
    for i in 1..n {
        let p = i - 1;
        let _ = write!(
            s,
            "\nstruct T{i}:\n    inner: T{p}\n    v: i32\n\nfn mk{i}() -> T{i}: T{i} {{ inner: mk{p}(), v: +{i} }}\nfn get{i}(t: T{i}) -> i32: get{p}(t.inner) + 1\n"
        );
    }
    let last = n - 1;
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    println(\"${{get{last}(mk{last}())}}\")\n"
    );
    s
}
