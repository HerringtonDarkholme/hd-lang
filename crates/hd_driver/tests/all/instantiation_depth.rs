//! `types.generic.instantiation-depth.error` and `cli.build.depth-error`:
//! collection stops at the instantiation depth limit (`crates/hd_mono/DESIGN.md` §13.4)
//! with `instantiation-too-deep` on the call that would exceed it, and a
//! check builds no program, so it reports no depth limit. A generic call
//! cycle whose type arguments grow is found by checking
//! (`types.generic.polymorphic-recursion`). Instance keys hash the
//! pool's shared types, never their trees, so a type that doubles per call
//! stops as fast as one that grows a level.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::{Executor, Goal, Host, Output, build};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

fn run_in(store: &MemoryStore, executor: Executor, text: &str, goal: &Goal) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    let host = Host {
        executor,
        ..hd_testkit::serial_host(&src, store)
    };
    build(&host, "app", goal)
}

fn whole_program() -> Goal {
    Goal::Program {
        entry: "main".into(),
    }
}

fn codes(out: &Output) -> Vec<&str> {
    out.diags.code.iter().map(|c| c.as_str()).collect()
}

/// Each round pairs the receiver with itself: the instance at depth `d`
/// has a tree of 2^d leaves, but only `d + 1` distinct types.
const DOUBLING: &str = "\
trait Grow:
    fn grow(self, depth: i32) -> i32

struct Pair[A, B]:
    a: A
    b: B

impl[A < Copy, B < Copy] Grow for Pair[A, B]:
    fn grow(self, depth: i32) -> i32:
        if depth == 0: return depth
        deeper(Pair { a: self, b: self }, depth - 1)

fn deeper[G < Grow](value: G, depth: i32) -> i32:
    value.grow(depth)

pub fn main() -> void:
    _ := deeper(Pair { a: +1, b: +2 }, +3)
";

/// A chain of `levels` generic calls, each passing a pair of its own
/// argument: the last instance's argument has 2^levels leaves, but the
/// chain has only `levels + 1` distinct types.
fn doubling_chain(levels: usize) -> String {
    let mut s = String::from("struct Pair[A, B]:\n    a: A\n    b: B\n\n");
    for i in 0..levels {
        let _ = writeln!(
            s,
            "fn d{i}[T < Copy](value: T) -> i32:\n    d{}(Pair {{ a: value, b: value }})\n",
            i + 1
        );
    }
    let _ = writeln!(
        s,
        "fn d{levels}[T](value: T) -> i32:\n    0\n\npub fn main() -> void:\n    _ := d0(+1)"
    );
    s
}

/// The type nodes collection walks to build `text` with `store`.
fn type_steps(store: &MemoryStore, text: &str) -> (Output, u64) {
    hd_mono::work::count_type_steps(|| {
        run_in(
            store,
            Executor::Serial(SerialOrder::Priority),
            text,
            &whole_program(),
        )
    })
}

#[test]
fn a_doubling_type_stops_without_exponential_work() {
    // Each level adds one type and one instance. Collection's memo walks
    // each type once; hashes that keep a memo per call walk a level's
    // distinct types again, so the steps may grow quadratically: about
    // twice as many from 6 to 10 levels as from 2 to 6. A walk of each
    // type's tree doubles per level: 16 times as many.
    let store = MemoryStore::default();
    let steps = |levels| {
        let (out, steps) = type_steps(&store, &doubling_chain(levels));
        assert!(out.wasm.is_some(), "{}", out.render());
        steps
    };
    // A first build checks std into the store, so the measured ones
    // differ only in their chains.
    steps(0);
    let (base, small, large) = (steps(2), steps(6), steps(10));
    eprintln!("type steps: 2 levels {base}, 6 levels {small}, 10 levels {large}");
    assert!(small > base, "no type steps counted for the chain");
    assert!(
        large - small <= 4 * (small - base),
        "2 levels: {base}, 6 levels: {small}, 10 levels: {large}"
    );
    // Without the depth limit the doubling cycle reaches 2^34 leaves; the
    // limit stops it 33 levels past the chain's first argument.
    let (program, _) = type_steps(&store, DOUBLING);
    assert_eq!(
        codes(&program),
        ["instantiation-too-deep"],
        "{}",
        program.render()
    );
    let text = program.render();
    assert!(
        text.contains("nest 33 deeper than where it began, past the limit of 32"),
        "{text}"
    );
    // The chain's first instances in full, the last one's 2^33-leaf
    // argument cut short.
    assert!(
        text.contains("main/deeper[app.main.Pair[i32, i32]]`"),
        "{text}"
    );
    assert!(text.contains("...]`"), "{text}");
    assert!(text.len() < 1000, "{text}");
}

/// Generic calls at types that share their parts: pairs of pairs, and a
/// function type over one.
const SHARED: &str = "\
fn pair[T < Copy](value: T) -> (T, T):
    (value, value)

fn keep[T](value: T) -> T:
    value

fn apply[A, B](value: A, f: fn(A) -> B) -> B:
    f(value)

pub fn main() -> void $ Console:
    p := pair(pair(pair(+1)))
    _ := keep(p)
    _ := keep((p, p))
    _ := apply(p, pair)
    println(42)
";

#[test]
fn a_warm_rebuild_of_shared_types_links_the_same_module() {
    let store = MemoryStore::default();
    let cold = run_in(
        &store,
        Executor::Serial(SerialOrder::Priority),
        SHARED,
        &whole_program(),
    );
    assert!(cold.diags.is_empty(), "{}", cold.render());
    // A new run interns its types in another order: the keys are the same.
    let warm = run_in(
        &store,
        Executor::Serial(SerialOrder::Shuffled(7)),
        SHARED,
        &whole_program(),
    );
    assert!(warm.diags.is_empty(), "{}", warm.render());
    assert_eq!(warm.wasm, cold.wasm);
}

/// A generic call cycle across two files whose type argument grows by
/// one `List` each round: the unit's joined summaries stop it at check
/// time (`types.generic.polymorphic-recursion`).
const CYCLE_A: &str = "\
use pkg.b.{eat}

pub fn bite[T](xs: List[T], depth: i32) -> i32:
    if depth == 0: 0
    else: eat([xs], depth - 1) + 1
";

const CYCLE_B: &str = "\
use pkg.a.{bite}

pub fn eat[T](xs: List[T], depth: i32) -> i32:
    bite(xs, depth)
";

const CYCLE_MAIN: &str = "\
use pkg.a.{bite}

pub fn main() -> void:
    _ := bite([1], 3)
";

fn check_unit_cycle(store: &MemoryStore, a: &str, b: &str, order: SerialOrder) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", CYCLE_MAIN);
    src.insert("a.hd", a);
    src.insert("b.hd", b);
    let host = Host {
        executor: Executor::Serial(order),
        ..hd_testkit::serial_host(&src, store)
    };
    build(&host, "app", &Goal::Analyze)
}

fn growing_unit_call(out: &Output, file: &str, text: &str, call: &str) {
    assert_eq!(codes(out), ["instantiation-too-deep"], "{}", out.render());
    let at = text.find(call).expect("the growing call");
    let rendered = out.render();
    assert!(rendered.contains(&format!("{file}:{at}..")), "{rendered}");
    assert!(rendered.contains("generic call cycle"), "{rendered}");
    assert_eq!(out.counters.bodies_decoded, 0);
    assert!(out.counters.tir_decoded.is_empty());
}

#[test]
fn a_check_accepts_a_same_shape_call_cycle_across_files() {
    let a = CYCLE_A.replace("eat([xs]", "eat(xs");
    let store = MemoryStore::default();
    let cold = check_unit_cycle(&store, &a, CYCLE_B, SerialOrder::Priority);
    assert!(cold.diags.is_empty(), "{}", cold.render());
    let warm = check_unit_cycle(&store, &a, CYCLE_B, SerialOrder::Shuffled(41));
    assert!(warm.diags.is_empty(), "{}", warm.render());
    assert!(warm.counters.modules_checked.is_empty());
    assert!(warm.counters.tir_decoded.is_empty());
    assert_eq!(warm.counters.bodies_decoded, 0);
}

#[test]
fn a_unit_call_cycle_tracks_edits_without_rechecking_unchanged_bodies() {
    let plain_a = CYCLE_A.replace("eat([xs]", "eat(xs");
    let growing_b = CYCLE_B.replace("bite(xs", "bite([xs]");
    let store = MemoryStore::default();
    let base = check_unit_cycle(&store, &plain_a, CYCLE_B, SerialOrder::Priority);
    assert!(base.diags.is_empty(), "{}", base.render());
    for (a, b, module, file, call) in [
        (CYCLE_A, CYCLE_B, "app.a", "a.hd", "eat([xs]"),
        (
            plain_a.as_str(),
            growing_b.as_str(),
            "app.b",
            "b.hd",
            "bite([xs]",
        ),
    ] {
        let bad = check_unit_cycle(&store, a, b, SerialOrder::Shuffled(29));
        growing_unit_call(&bad, file, if file == "a.hd" { a } else { b }, call);
        assert_eq!(bad.counters.modules_checked, [module]);
        let warm = check_unit_cycle(&store, a, b, SerialOrder::Shuffled(7));
        growing_unit_call(&warm, file, if file == "a.hd" { a } else { b }, call);
        assert!(warm.counters.modules_checked.is_empty());
        // Comments move the diagnostic while the summary and bodies stay hot.
        let shifted_a = format!("# shifted\n\n{a}");
        let shifted_b = format!("# shifted\n\n{b}");
        let shifted = check_unit_cycle(&store, &shifted_a, &shifted_b, SerialOrder::Shuffled(53));
        growing_unit_call(
            &shifted,
            file,
            if file == "a.hd" {
                &shifted_a
            } else {
                &shifted_b
            },
            call,
        );
        assert!(shifted.counters.modules_checked.is_empty());
        let fixed = check_unit_cycle(&store, &plain_a, CYCLE_B, SerialOrder::Shuffled(17));
        assert!(fixed.diags.is_empty(), "{}", fixed.render());
        assert!(fixed.counters.modules_checked.is_empty());
        assert!(fixed.counters.tir_decoded.is_empty());
    }
}

/// Declarations over a tuple doubled through `n` aliases: a struct field
/// of it, a generic alias doubled the same way over a parameter, and an
/// implementation head that names it. The source grows linearly in `n`.
fn doubled_declarations(n: usize) -> String {
    let mut s = String::from("type D0 = ()\ntype G0[T] = T\n");
    for i in 1..=n {
        let p = i - 1;
        let _ = writeln!(
            s,
            "type D{i} = (D{p}, D{p})\ntype G{i}[T] = (G{p}[T], G{p}[T])"
        );
    }
    let _ = write!(
        s,
        "\nstruct Big:\n    a: D{n}\n\nstruct Wide[T]:\n    a: G{n}[T]\n\nstruct W[T]:\n    x: i32\n\n\
         trait Tr:\n    fn f(&self) -> i32\n\nimpl Tr for W[D{n}]:\n    fn f(&self) -> i32: self.x\n\n\
         pub fn main() -> void:\n    _ := +1\n"
    );
    s
}

// Resolve: the variance walk of a field and the implementation-head search
// visited every part of a type, with no memo: `struct Big: a: D28` over
// `()` did not check in 60 s, nor did `impl Tr for W[D130]` (hd_check's
// `conform::has_assoc`). Each now visits a distinct type (and polarity)
// once. No call of `W[D130]`'s method: `inst_cycles::head_match` is a
// separate gap.
#[test]
fn declarations_over_a_doubling_type_visit_each_type_once() {
    let store = MemoryStore::default();
    let visits = |n: usize| {
        let (out, visits) = hd_resolve::work::count_declaration_type_visits(|| {
            run_in(
                &store,
                Executor::Serial(SerialOrder::Priority),
                &doubled_declarations(n),
                &Goal::Analyze,
            )
        });
        assert!(!out.diags.has_errors(), "{n}: {}", out.render());
        visits
    };
    visits(1);
    let base = visits(1);
    let (small, large) = (visits(13) - base, visits(130) - base);
    eprintln!("declaration type visits past depth 1: 13 levels {small}, 130 levels {large}");
    assert!(
        small > 0 && large <= 10 * small + 100,
        "13 levels: {small}, 130 levels: {large}"
    );
}

/// The ownership walk owns a body's callees before collection reaches
/// them, in dev and release: it enters no instance past the depth limit,
/// so a cycle whose type grows stops at collection's report instead of
/// growing without end.
#[test]
fn the_ownership_walk_stops_at_the_depth_limit_in_each_profile() {
    let text = include_str!(
        "../cases/instantiation-depth/growth-through-a-bound-stops-at-the-depth-limit.hd"
    );
    let release = hd_driver::Packages {
        level: hd_driver::OptLevel::Optimized,
        build_profile: hd_driver::BuildProfile::Release,
        ..hd_driver::Packages::default()
    };
    for packages in [hd_driver::Packages::default(), release] {
        let mut src = MemorySources::default();
        src.insert("main.hd", text);
        let store = MemoryStore::default();
        let host = hd_testkit::serial_host(&src, &store);
        let out = hd_driver::build_packages(&host, "app", &packages, &whole_program());
        assert_eq!(codes(&out), ["instantiation-too-deep"], "{}", out.render());
    }
}

/// A derivation template whose method calls itself at a growing type,
/// in another file than the derivation (#2856). The derive instance's
/// body is the template's (`annot.template.instance`), so the depth
/// limit's error stands at the template's call.
const TEMPLATE_GROW: &str = "\
use std.meta.{Structure, Describer, Variant, Field}

pub trait Grow:
    fn run[W](&self) -> void

pub struct Wrap[T]: pass

struct Probe: pass

impl[S] Describer[S] for Probe:
    type Error = void
    fn variant(&mut self, v: Variant[S]) -> Result[void, void]: .Ok(())
    fn member[F](&mut self, h: Field[S, F]) -> Result[void, void]: .Ok(())

impl[T] Grow for T by Structure:
    fn run[W](&self) -> void:
        let mut probe = Probe {}
        _ := T::describe(&mut probe)
        self.run::[Wrap[W]]()
";

const DERIVED_MAIN: &str = "\
use pkg.grow.Grow

@derive(Grow)
struct Item: pass

pub fn main() -> void:
    Item {}.run::[i32]()
";

/// The neighbour with no derivation: a written method that grows its
/// type argument through a bound, so only collection's limit stops it.
const PLAIN_GROW: &str = "\
pub trait Grow:
    fn run[W](&self) -> void

pub struct Wrap[T]: pass

pub struct Plain: pass

impl Grow for Plain:
    fn run[W](&self) -> void:
        spin::[Plain, W](self)

fn spin[G < Grow, W](g: &G) -> void:
    g.run::[Wrap[W]]()
";

const PLAIN_MAIN: &str = "\
use pkg.grow.{Grow, Plain}

pub fn main() -> void:
    Plain {}.run::[i32]()
";

fn build_two_files(store: &MemoryStore, (grow, main): (&str, &str), order: SerialOrder) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", main);
    src.insert("grow.hd", grow);
    let host = Host {
        executor: Executor::Serial(order),
        ..hd_testkit::serial_host(&src, store)
    };
    build(&host, "app", &whole_program())
}

/// `instantiation-too-deep`, the one error, at `call` in `grow.hd`.
fn too_deep_in_grow(out: &Output, grow: &str, call: &str) {
    assert_eq!(codes(out), ["instantiation-too-deep"], "{}", out.render());
    let span = out.diags.primary[0];
    let at = grow.find(call).expect("the growing call");
    assert_eq!(
        (out.files[span.file.idx()].as_str(), span.lo as usize),
        ("grow.hd", at),
        "{}",
        out.render()
    );
    assert!(
        out.render().contains("past the limit of 32"),
        "{}",
        out.render()
    );
}

#[test]
fn a_derived_growing_call_reports_at_the_template_in_cold_and_warm_builds() {
    for (files, call) in [
        ((TEMPLATE_GROW, DERIVED_MAIN), "self.run::[Wrap[W]]()"),
        ((PLAIN_GROW, PLAIN_MAIN), "g.run::[Wrap[W]]()"),
    ] {
        let store = MemoryStore::default();
        let cold = build_two_files(&store, files, SerialOrder::Priority);
        too_deep_in_grow(&cold, files.0, call);
        let warm = build_two_files(&store, files, SerialOrder::Shuffled(13));
        too_deep_in_grow(&warm, files.0, call);
        assert!(
            warm.counters.modules_checked.is_empty(),
            "{}",
            warm.render()
        );
    }
}

/// `types.generic.instantiation-depth`: a `List` level of a type the
/// program writes is one level of that type, as for any other generic
/// struct, and never an instantiation step that grows. A nest 64 deep, past
/// the limit of 32, builds in a non-generic body and in a generic one at a
/// shallow type argument; its drop instances shrink level by level.
#[test]
fn a_written_list_nest_past_the_depth_limit_builds_in_any_body() {
    let ty = format!("{}i32{}", "List[".repeat(64), "]".repeat(64));
    let value = format!("{}+1{}", "[".repeat(64), "]".repeat(64));
    let store = MemoryStore::default();
    for body in [
        format!("pub fn main() -> void:\n    let xs: {ty} = {value}\n    _ := xs.len()\n"),
        format!(
            "fn hold[T](_x: T) -> usize:\n    let xs: {ty} = {value}\n    xs.len()\n\n\
             pub fn main() -> void:\n    _ := hold(+1)\n"
        ),
    ] {
        let out = run_in(
            &store,
            Executor::Serial(SerialOrder::Priority),
            &body,
            &whole_program(),
        );
        assert!(out.wasm.is_some(), "{}", out.render());
    }
}

/// A chain of 300 struct types, each holding a list of the next, with
/// derived `Clone` and `Eq`, builds: each struct's method is not generic,
/// so it starts a new request chain, and the chain limit of 256 never
/// sees the program's types as one chain. Drop glue reaching each part
/// consumes no chain step either.
#[test]
fn a_struct_chain_of_lists_past_the_chain_limit_builds() {
    let n = 300;
    // Explicit derivation keeps each Clone method non-generic. This tests
    // request chains independently of the depth of a single trait proof.
    let mut body = String::from("use std.meta.Structure\n\n");
    for i in 0..n {
        let next = if i + 1 < n {
            format!("List[S{}]", i + 1)
        } else {
            "i32".to_owned()
        };
        let _ = writeln!(body, "@derive(Eq)\nstruct S{i}:\n    next: {next}\n");
        let _ = writeln!(body, "impl Clone for S{i} by Structure\n");
    }
    body.push_str(
        "pub fn main() -> void:\n    s := S0 { next: [] }\n    t := s.clone()\n    _ := s == t\n",
    );
    let out = run_in(
        &MemoryStore::default(),
        Executor::Serial(SerialOrder::Priority),
        &body,
        &whole_program(),
    );
    assert!(out.wasm.is_some(), "{}", out.render());
}
