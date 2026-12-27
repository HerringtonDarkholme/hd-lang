//! `types.generic.instantiation-depth.error` and `cli.build.depth-error`:
//! collection stops at the instantiation depth limit (`docs/compiler/back-half.md` §13.4)
//! with `instantiation-too-deep` on the call that would exceed it, and a
//! check builds no program, so it reports no depth limit. A generic call
//! cycle whose type arguments grow is found by checking
//! (`types.generic.polymorphic-recursion`). Instance keys hash the
//! pool's shared types, never their trees, so a type that doubles per call
//! stops as fast as one that grows a level.

use hd_cache::CacheStore;
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, Output, build};
use hd_project::MemorySources;

fn run_in(store: &dyn CacheStore, executor: Executor, text: &str, goal: &Goal) -> Output {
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
    out.diags
        .code
        .iter()
        .map(hd_base::diag::Code::as_str)
        .collect()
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
    let store = hd_testkit::warm_std_store();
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

fn check_unit_cycle(store: &dyn CacheStore, a: &str, b: &str, order: SerialOrder) -> Output {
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
    let store = hd_testkit::warm_std_store();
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
    let store = hd_testkit::warm_std_store();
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

fn build_two_files(
    store: &dyn CacheStore,
    (grow, main): (&str, &str),
    order: SerialOrder,
) -> Output {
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
        let store = hd_testkit::warm_std_store();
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
