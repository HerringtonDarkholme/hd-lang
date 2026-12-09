//! The least common type at every site (spec 04 "Least Common Type",
//! `types.lct.*`) and the narrower join of a generic call's arguments
//! (`types.generic.infer.join`). Valid joins build and run on V8
//! (`host/run.ts`); a value that does not join is `no-common-type`,
//! reported once at that value.

use hd_diag::Code;
use hd_driver::{Goal, Output, build};
use hd_project::MemorySources;
use std::fmt::Write as _;

fn built(main: &str, goal: &Goal) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", main);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    build(&host, "app", goal)
}

/// The diagnostic codes of a program checked without running.
fn codes_of(main: &str) -> Vec<Code> {
    let out = built(main, &Goal::Analyze);
    out.diags
        .content_order()
        .into_iter()
        .map(|i| out.diags.code[i])
        .collect()
}

/// The least-common-type work of checking a list literal of `n`
/// integer literals.
fn list_join_work(n: usize) -> u64 {
    let elems: Vec<String> = (0..n).map(|i| format!("+{i}")).collect();
    let main = format!(
        "fn f() -> usize:\n    xs := [{}]\n    xs.len()\n",
        elems.join(", ")
    );
    let (codes, work) = hd_check::work::count_join_work(|| codes_of(&main));
    assert_eq!(codes, vec![], "{n} elements");
    work
}

/// A value that leaves a site's type unchanged costs a constant, so a
/// list literal joins in linear work. Comparing every value with the
/// earlier ones again costs n^2 / 2: 100 times as much for 10 times the
/// elements.
#[test]
fn a_long_list_literal_joins_in_linear_time() {
    let (small, large) = (list_join_work(500), list_join_work(5000));
    assert!(small >= 500, "one unit per joined value: {small}");
    eprintln!("join work: 500 elements {small}, 5000 elements {large}");
    assert!(large <= 12 * small, "500 elements: {small}, 5000: {large}");
}

/// Independent constructor arguments, each with `depth` nested conditionals.
/// Only one branch continues the nesting, so source size is O(width * depth),
/// rather than duplicating the previous expression into both branches.
fn newtype_hint_work(width: usize, depth: usize) -> (u64, u64) {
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
    let ((codes, checks), joins) = hd_check::work::count_join_work(|| {
        hd_check::work::count_item_body_checks(|| codes_of(&source))
    });
    assert_eq!(codes, vec![], "width {width}, depth {depth}");
    let checks: Vec<_> = checks
        .iter()
        .filter(|check| check.owner.contains("/soft_hint_"))
        .collect();
    assert_eq!(checks.len(), width, "one record per generated function");
    for check in &checks {
        assert_eq!(check.checks, 1, "{} was rechecked", check.owner);
        assert!(check.max_active_depth <= 1, "{}", check.owner);
    }
    assert!(
        joins >= width as u64,
        "the generated branches must exercise joins: width {width}, depth {depth}, work {joins}"
    );
    (joins, checks.iter().map(|check| check.fuel_spent).sum())
}

/// A soft constructor context must neither retry an argument at every branch
/// nor compare it with all earlier independent constructors. Body fuel catches
/// repeated expression checking inside one item; joins count the actual work.
#[test]
fn newtype_constructor_hints_are_linear_at_width_1000_and_depth_20() {
    let shallow = (newtype_hint_work(100, 1), newtype_hint_work(1000, 1));
    let deep = (newtype_hint_work(100, 20), newtype_hint_work(1000, 20));
    for (depth, (small, large)) in [(1, shallow), (20, deep)] {
        eprintln!("newtype hint work: depth {depth}, width100 {small:?}, width1000 {large:?}");
        for (a, b) in [(small.0, large.0), (small.1, large.1)] {
            assert!(a > 0, "the generated constructors must be checked");
            assert!(b <= 11 * a, "depth {depth}: width100 {a}, width1000 {b}");
        }
    }
    for (width, (shallow, deep)) in [(100, (shallow.0, deep.0)), (1000, (shallow.1, deep.1))] {
        // Equal-type branches skip redundant joins once the shared site is
        // solved. Fuel still counts checking each additional nested branch.
        assert!(
            deep.1 > 5 * shallow.1,
            "width {width}: {shallow:?}, {deep:?}"
        );
        for (a, b) in [(shallow.0, deep.0), (shallow.1, deep.1)] {
            assert!(b <= 20 * a, "width {width}: depth1 {a}, depth20 {b}");
        }
    }
}
