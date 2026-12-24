use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Callee, NONE, Place, PlaceRoot, Proj, Providers, ReadMode, Ref, Tag,
    TirBuilder, local_flags,
};
use hd_types::{InternPool, Ty, TyData, TyList};

use super::{WORK, run};

const N: NodeIdx = NodeIdx::from_raw(1);

/// What runs in a tested arm before the test of the same place in it.
#[derive(Clone, Copy, PartialEq)]
enum Between {
    Nothing,
    /// A store of the tested local.
    Store,
    /// A call that may write memory.
    Call,
}

/// The enum's type is opaque to the pass: any type not `void` stands in.
const ENUM: Ty = Ty::BOOL;

/// `match place: .1 => (between; <depth - 1 more>) ; _ => 0`, the place
/// `[$x]`, or `[*$x]` with `through`.
fn level(
    b: &mut TirBuilder,
    x: hd_base::LocalId,
    through: bool,
    depth: usize,
    between: Between,
) -> Ref {
    // Arms first, as the checker emits them.
    let a0 = b.open_block();
    match between {
        Between::Nothing => {}
        Between::Store => {
            let v = b.const_value(ENUM, 0);
            if through {
                let at = b.place(&Place {
                    root: PlaceRoot::Local(x),
                    proj: vec![Proj::Deref],
                });
                b.emit(Tag::Store, at, v.0, Ty::VOID, N);
            } else {
                b.set(x, v, N);
            }
        }
        Between::Call => {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(7),
                    targs: TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                N,
            );
        }
    }
    let inner = if depth > 1 {
        level(b, x, through, depth - 1, between)
    } else {
        b.const_value(Ty::I32, 1)
    };
    let a0 = b.close_block(a0, Some(inner), Ty::I32, N);
    let a1 = b.open_block();
    let zero = b.const_value(Ty::I32, 0);
    let a1 = b.close_block(a1, Some(zero), Ty::I32, N);
    let dec = b.open_block();
    let at = b.place(&Place {
        root: PlaceRoot::Local(x),
        proj: if through { vec![Proj::Deref] } else { vec![] },
    });
    let read = b.emit(Tag::Read, at, 0, ENUM, N);
    let c0 = b.open_block();
    b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, N);
    let c0 = b.close_block(c0, None, Ty::NEVER, N);
    let c1 = b.open_block();
    b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, N);
    let c1 = b.close_block(c1, None, Ty::NEVER, N);
    let cases = b.refs_record(&[Ref(1), c0, c1]);
    b.emit(Tag::SwitchTag, read.0, cases, Ty::NEVER, N);
    let dec = b.close_block(dec, None, Ty::NEVER, N);
    let blocks = b.refs_record(&[dec, a0, a1]);
    b.emit(Tag::Match, read.0, blocks, Ty::I32, N)
}

/// `width` nests of `depth` matches on `$x` (or `*$x`), in one body.
fn body(pool: &InternPool, width: usize, depth: usize, through: bool, between: Between) -> Body {
    let ty = if through {
        pool.intern_ty(&TyData::Ref {
            inner: ENUM,
            mutable: true,
            counted: false,
        })
    } else {
        ENUM
    };
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let x = b.local(
        ty,
        Symbol::from_raw(0),
        local_flags::PARAM | local_flags::READ,
        N,
    );
    let total = b.local(Ty::I32, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    for _ in 0..width {
        let v = level(&mut b, x, through, depth, between);
        b.set(total, v, N);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read.
    b.finish(root, &[]).expect("the matches build")
}

/// The switches left with one target, and the work of the run.
fn folded(
    width: usize,
    depth: usize,
    through: bool,
    between: Between,
    writes: bool,
) -> (usize, usize, usize) {
    let pool = InternPool::default();
    let mut b = body(&pool, width, depth, through, between);
    WORK.with(|w| w.set(0));
    run(&mut b, &|_| writes, &|_| None, hd_base::WasmTarget::Wasm32);
    let work = WORK.with(std::cell::Cell::get);
    let one = (0..b.len())
        .filter(|&i| b.tags[i] == Tag::SwitchTag && b.record(b.data[i][1]).len() == 1)
        .count();
    (one, work, b.len())
}

#[test]
fn a_test_an_outer_test_decides_keeps_one_target() {
    // Every match below the first of a nest is decided.
    assert_eq!(folded(3, 4, false, Between::Nothing, true).0, 3 * 3);
    assert_eq!(folded(3, 4, true, Between::Nothing, true).0, 3 * 3);
    // A call writes no local that nothing lends.
    assert_eq!(folded(3, 4, false, Between::Call, true).0, 3 * 3);
    // A call that writes nothing keeps a fact behind a reference.
    assert_eq!(folded(3, 4, true, Between::Call, false).0, 3 * 3);
}

#[test]
fn a_write_between_the_tests_keeps_the_second() {
    assert_eq!(folded(3, 4, false, Between::Store, true).0, 0);
    assert_eq!(folded(3, 4, true, Between::Store, true).0, 0);
    assert_eq!(folded(3, 4, true, Between::Call, true).0, 0);
}

/// Whether a call writes is asked only of a body with a key in memory:
/// the answer reads the callee, so a body whose facts are all on locals
/// does not depend on it, and folds the same.
#[test]
fn a_body_without_a_key_in_memory_asks_no_call_whether_it_writes() {
    let asked = |through: bool| {
        let pool = InternPool::default();
        let mut b = body(&pool, 3, 4, through, Between::Call);
        let count = std::cell::Cell::new(0);
        run(
            &mut b,
            &|_| {
                count.set(count.get() + 1);
                true
            },
            &|_| None,
            hd_base::WasmTarget::Wasm32,
        );
        let one = (0..b.len())
            .filter(|&i| b.tags[i] == Tag::SwitchTag && b.record(b.data[i][1]).len() == 1)
            .count();
        (count.get(), one)
    };
    assert_eq!(asked(false), (0, 3 * 3));
    assert_eq!(asked(true), (3 * 4, 0));
}

/// The work per instruction stays flat from width 100 to width 1000 and
/// from depth 2 to depth 20: one walk, each fact pushed and popped once.
#[test]
fn known_variants_cost_linear_work_at_width_1000_and_depth_20() {
    let narrow = folded(100, 2, true, Between::Nothing, true);
    let wide = folded(1000, 2, true, Between::Nothing, true);
    let deep = folded(50, 20, true, Between::Nothing, true);
    let (one, _, _) = folded(1000, 20, true, Between::Nothing, true);
    assert_eq!(one, 1000 * 19);
    // Work per instruction, `work / len`, compared by cross-multiplying.
    let ((_, nw, nl), (_, ww, wl), (_, dw, dl)) = (narrow, wide, deep);
    assert!(
        ww * nl * 10 <= nw * wl * 11,
        "work {nw}/{nl} then {ww}/{wl}"
    );
    assert!(
        dw * nl * 10 <= nw * dl * 15,
        "work {nw}/{nl} then {dw}/{dl} at depth 20"
    );
}

/// `depth` nested `Scope`s, the innermost a match on `$x` whose arm 0
/// leaves it and whose arm 1 does not finish (with `twice`, arm 1 leaves
/// it too); each outer `Scope` is left by a `Break` after the inner one.
fn exits(b: &mut TirBuilder, x: hd_base::LocalId, depth: usize, twice: bool) -> Ref {
    // ruled out: a test body has a few thousand labels, far below u32.
    let label = u32::try_from(b.body().label_inst.len()).expect("labels");
    b.body_mut().label_inst.push(NONE);
    let m = b.open_scope();
    let body = b.open_block();
    if depth > 1 {
        exits(b, x, depth - 1, twice);
        b.emit(Tag::Break, label, NONE, Ty::NEVER, N);
    } else {
        let a0 = b.open_block();
        b.emit(Tag::Break, label, NONE, Ty::NEVER, N);
        let a0 = b.close_block(a0, None, Ty::NEVER, N);
        let a1 = b.open_block();
        if twice {
            b.emit(Tag::Break, label, NONE, Ty::NEVER, N);
        } else {
            b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, N);
        }
        let a1 = b.close_block(a1, None, Ty::NEVER, N);
        test(b, x, a0, a1, Ty::NEVER);
    }
    let body = b.close_block(body, None, Ty::NEVER, N);
    b.body_mut().label_inst[label as usize] = body.0;
    b.close_scope(m, body, Ty::VOID, N)
}

/// `match $x: .0 => a0, .1 => a1`.
fn test(b: &mut TirBuilder, x: hd_base::LocalId, a0: Ref, a1: Ref, ty: Ty) -> Ref {
    let dec = b.open_block();
    let at = b.place(&Place {
        root: PlaceRoot::Local(x),
        proj: vec![],
    });
    let read = b.emit(Tag::Read, at, 0, ENUM, N);
    let c0 = b.open_block();
    b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, N);
    let c0 = b.close_block(c0, None, Ty::NEVER, N);
    let c1 = b.open_block();
    b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, N);
    let c1 = b.close_block(c1, None, Ty::NEVER, N);
    let cases = b.refs_record(&[Ref(1), c0, c1]);
    b.emit(Tag::SwitchTag, read.0, cases, Ty::NEVER, N);
    let dec = b.close_block(dec, None, Ty::NEVER, N);
    let arms = b.refs_record(&[dec, a0, a1]);
    b.emit(Tag::Match, read.0, arms, ty, N)
}

/// `width` times: the nest of [`exits`], then a match on `$x`.
fn scoped(width: usize, depth: usize, twice: bool) -> (usize, usize, usize) {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let x = b.local(
        ENUM,
        Symbol::from_raw(0),
        local_flags::PARAM | local_flags::READ,
        N,
    );
    let total = b.local(Ty::I32, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    for _ in 0..width {
        exits(&mut b, x, depth, twice);
        let a0 = b.open_block();
        let one = b.const_value(Ty::I32, 1);
        let a0 = b.close_block(a0, Some(one), Ty::I32, N);
        let a1 = b.open_block();
        let zero = b.const_value(Ty::I32, 0);
        let a1 = b.close_block(a1, Some(zero), Ty::I32, N);
        let v = test(&mut b, x, a0, a1, Ty::I32);
        b.set(total, v, N);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read.
    let mut body = b.finish(root, &[]).expect("the scopes build");
    WORK.with(|w| w.set(0));
    run(&mut body, &|_| true, &|_| None, hd_base::WasmTarget::Wasm32);
    let work = WORK.with(std::cell::Cell::get);
    let one = (0..body.len())
        .filter(|&i| body.tags[i] == Tag::SwitchTag && body.record(body.data[i][1]).len() == 1)
        .count();
    (one, work, body.len())
}

#[test]
fn a_scope_left_by_one_break_keeps_what_holds_there() {
    // The match after the nest knows arm 0's variant, through each level,
    // and so does every later test of `$x`: all but the first.
    assert_eq!(scoped(3, 1, false).0, 5);
    assert_eq!(scoped(3, 5, false).0, 5);
    // Two `Break`s, one per variant: nothing is known after the `Scope`.
    assert_eq!(scoped(3, 1, true).0, 0);
    assert_eq!(scoped(3, 5, true).0, 0);
}

/// A fact carried out of 20 nested `Scope`s costs one step per `Scope`:
/// the work per instruction stays flat from width 100 to 1000 and from
/// depth 2 to depth 20.
#[test]
fn carried_facts_cost_linear_work_at_width_1000_and_depth_20() {
    let (_, nw, nl) = scoped(100, 2, false);
    let (one, ww, wl) = scoped(1000, 2, false);
    assert_eq!(one, 1999);
    let (one, dw, dl) = scoped(50, 20, false);
    assert_eq!(one, 99);
    assert!(
        ww * nl * 10 <= nw * wl * 11,
        "work {nw}/{nl} then {ww}/{wl}"
    );
    assert!(
        dw * nl * 10 <= nw * dl * 15,
        "work {nw}/{nl} then {dw}/{dl} at depth 20"
    );
}

/// What happens to a `&` of the built local before its test.
#[derive(Clone, Copy, PartialEq)]
enum Lend {
    None,
    /// `$r := &$y; $p := $r; *$p`: copies carry it to a load.
    Loaded,
    /// `$r := &$y; f($r)`: a call receives it.
    Passed,
}

/// `width` times: `$y := .1` then `match $y`, or, with `given`, only
/// `match $x` of parameter `$x` that the site gives `.1`. The switches
/// left with one target, and the work of the run.
fn constructed(width: usize, given: bool) -> (usize, usize, usize) {
    lent(width, given, Lend::None)
}

/// As [`constructed`], with `lend` between the store and the test.
fn lent(width: usize, given: bool, lend: Lend) -> (usize, usize, usize) {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let x = b.local(
        ENUM,
        Symbol::from_raw(0),
        local_flags::PARAM | local_flags::READ,
        N,
    );
    let total = b.local(Ty::I32, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    for k in 0..width {
        let tested = if given {
            x
        } else {
            // ruled out: a test body has a few thousand locals.
            let name = Symbol::from_raw(u32::try_from(k + 2).expect("few locals"));
            let y = b.local(ENUM, name, local_flags::ASSIGNED | local_flags::READ, N);
            let none = b.refs_record(&[]);
            let made = b.emit(Tag::NewVariant, 1, none, ENUM, N);
            b.set(y, made, N);
            if lend != Lend::None {
                let at = b.place(&Place::local(y));
                let r = b.emit(Tag::Ref, at, 0, ENUM, N);
                if lend == Lend::Passed {
                    b.call(
                        &Callee::Item {
                            def: DefId::from_raw(7),
                            targs: TyList::EMPTY,
                        },
                        &[r],
                        Providers::None,
                        Ty::VOID,
                        N,
                    );
                } else {
                    // ruled out: a test body has a few thousand locals.
                    let name = Symbol::from_raw(u32::try_from(width + k + 2).expect("few locals"));
                    let p = b.local(ENUM, name, local_flags::ASSIGNED | local_flags::READ, N);
                    b.set(p, r, N);
                    let at = b.place(&Place {
                        root: PlaceRoot::Local(p),
                        proj: vec![Proj::Deref],
                    });
                    b.emit(Tag::Read, at, 0, ENUM, N);
                }
            }
            y
        };
        let a0 = b.open_block();
        let one = b.const_value(Ty::I32, 1);
        let a0 = b.close_block(a0, Some(one), Ty::I32, N);
        let a1 = b.open_block();
        let zero = b.const_value(Ty::I32, 0);
        let a1 = b.close_block(a1, Some(zero), Ty::I32, N);
        let v = test(&mut b, tested, a0, a1, Ty::I32);
        b.set(total, v, N);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read.
    let mut body = b.finish(root, &[]).expect("the tests build");
    WORK.with(|w| w.set(0));
    let facts = [super::Given {
        param: 0,
        deref: false,
        variant: 1,
    }];
    super::run_given(
        &mut body,
        &|_| true,
        if given { &facts } else { &[] },
        hd_base::WasmTarget::Wasm32,
    );
    let work = WORK.with(std::cell::Cell::get);
    let one = (0..body.len())
        .filter(|&i| body.tags[i] == Tag::SwitchTag && body.record(body.data[i][1]).len() == 1)
        .count();
    (one, work, body.len())
}

#[test]
fn a_test_of_a_built_variant_or_a_given_one_keeps_one_target() {
    // Every test is decided, the first too: the constructor, or the
    // site's argument, says what it holds.
    assert_eq!(constructed(3, false).0, 3);
    assert_eq!(constructed(3, true).0, 3);
}

#[test]
fn a_reference_a_call_receives_exposes_its_local() {
    // std writes a `std.sync` lock's value through a `&`
    // (`module.rt.memory.store.shared`): the call may change `$y`. A
    // reference only loads read leaves the fact.
    assert_eq!(lent(3, false, Lend::Passed).0, 0);
    assert_eq!(lent(3, false, Lend::Loaded).0, 3);
}

/// The work per instruction stays flat from width 1,000 to width 10,000
/// for locals lent to loads and to calls.
#[test]
fn lent_locals_cost_linear_work_at_width_10000() {
    for lend in [Lend::Loaded, Lend::Passed] {
        let (_, nw, nl) = lent(1000, false, lend);
        let (_, ww, wl) = lent(10_000, false, lend);
        assert!(
            ww * nl * 10 <= nw * wl * 11,
            "work {nw}/{nl} then {ww}/{wl}"
        );
    }
}

/// The work per instruction stays flat from width 100 to width 1000, for
/// facts from constructors and from a site's arguments.
#[test]
fn built_and_given_facts_cost_linear_work_at_width_1000() {
    for given in [false, true] {
        let (_, nw, nl) = constructed(100, given);
        let (one, ww, wl) = constructed(1000, given);
        assert_eq!(one, 1000);
        assert!(
            ww * nl * 10 <= nw * wl * 11,
            "work {nw}/{nl} then {ww}/{wl}"
        );
    }
}

/// `$y := .0; $n := $y?`, the `?` a switch that makes the payload's value
/// and leaves on `.0`: the fact decides it, but it stays as it is, typed
/// `i32` with both targets. A `never` switch with one arm is a form the
/// ownership passes mishandle (they borrowed the payload `?` moves out
/// of `$y` across `$y`'s drop, std-ops.defer.cleanup's closure case).
#[test]
fn a_value_switch_whose_decided_target_never_finishes_stays() {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let y = b.local(
        ENUM,
        Symbol::from_raw(0),
        local_flags::ASSIGNED | local_flags::READ,
        N,
    );
    let n = b.local(Ty::I32, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    let none = b.refs_record(&[]);
    let made = b.emit(Tag::NewVariant, 0, none, ENUM, N);
    b.set(y, made, N);
    let at = b.place(&Place::local(y));
    let read = b.emit(Tag::Read, at, 0, ENUM, N);
    let leave = b.open_block();
    b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, N);
    let leave = b.close_block(leave, None, Ty::NEVER, N);
    let cases = b.refs_record(&[Ref(0), leave, Ref(NONE)]);
    let unwrapped = b.emit(Tag::SwitchTag, read.0, cases, Ty::I32, N);
    b.set(n, unwrapped, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read.
    let mut body = b.finish(root, &[]).expect("the unwrap builds");
    assert!(!run(
        &mut body,
        &|_| true,
        &|_| None,
        hd_base::WasmTarget::Wasm32
    ));
    let s = unwrapped.0 as usize;
    assert_eq!(body.record(body.data[s][1]), [0, leave.0, NONE]);
    assert_eq!(body.ty[s], Ty::I32);
}

/// `$y := .1; match $y: .1 if c => 1, _ => 0`: decided, the switch goes
/// to the guard, which runs the first arm when it holds and still reaches
/// the second when it fails.
#[test]
fn a_decided_guard_keeps_both_of_its_arms() {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let y = b.local(
        ENUM,
        Symbol::from_raw(0),
        local_flags::ASSIGNED | local_flags::READ,
        N,
    );
    let c = b.local(
        Ty::BOOL,
        Symbol::from_raw(1),
        local_flags::PARAM | local_flags::READ,
        N,
    );
    let total = b.local(Ty::I32, Symbol::from_raw(2), local_flags::ASSIGNED, N);
    let none = b.refs_record(&[]);
    let made = b.emit(Tag::NewVariant, 1, none, ENUM, N);
    b.set(y, made, N);
    // Each arm runs a statement, which an unreached arm would lose.
    let a0 = b.open_block();
    let at = b.place(&Place::local(c));
    b.emit(Tag::Read, at, 0, Ty::BOOL, N);
    let one = b.const_value(Ty::I32, 1);
    let a0 = b.close_block(a0, Some(one), Ty::I32, N);
    let a1 = b.open_block();
    let at = b.place(&Place::local(c));
    b.emit(Tag::Read, at, 0, Ty::BOOL, N);
    let zero = b.const_value(Ty::I32, 0);
    let a1 = b.close_block(a1, Some(zero), Ty::I32, N);
    let dec = b.open_block();
    let at = b.place(&Place::local(y));
    let read = b.emit(Tag::Read, at, 0, ENUM, N);
    let guarded = b.open_block();
    let cond = b.open_block();
    let at = b.place(&Place::local(c));
    let held = b.emit(Tag::Read, at, 0, Ty::BOOL, N);
    let cond = b.close_block(cond, Some(held), Ty::BOOL, N);
    let holds = b.open_block();
    b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, N);
    let holds = b.close_block(holds, None, Ty::NEVER, N);
    let fails = b.open_block();
    b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, N);
    let fails = b.close_block(fails, None, Ty::NEVER, N);
    let arms = b.refs_record(&[holds, fails]);
    b.emit(Tag::Guard, cond.0, arms, Ty::NEVER, N);
    let guarded = b.close_block(guarded, None, Ty::NEVER, N);
    let other = b.open_block();
    b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, N);
    let other = b.close_block(other, None, Ty::NEVER, N);
    let cases = b.refs_record(&[Ref(1), guarded, other]);
    b.emit(Tag::SwitchTag, read.0, cases, Ty::NEVER, N);
    let dec = b.close_block(dec, None, Ty::NEVER, N);
    let blocks = b.refs_record(&[dec, a0, a1]);
    let v = b.emit(Tag::Match, read.0, blocks, Ty::I32, N);
    b.set(total, v, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read.
    let mut body = b.finish(root, &[]).expect("the guarded match builds");
    assert!(run(
        &mut body,
        &|_| true,
        &|_| None,
        hd_base::WasmTarget::Wasm32
    ));
    let arm_ends = |arm: Ref| {
        let members = body.record(body.data[arm.0 as usize][0]);
        members
            .iter()
            .any(|&m| body.tags[m as usize] == Tag::Unreachable)
    };
    assert!(!arm_ends(a0));
    assert!(!arm_ends(a1));
}

/// `$y0 := .1`, then `links` times `$yk := $y(k-1)`, then `f($yn)`, or
/// with `lend` `f(&$yn)`; with `before`, `g(&$yn)` runs first. What `f`
/// gives its parameter, and the work of building [`super::Arguments`]
/// and asking.
fn chain(links: usize, lend: bool) -> (Vec<super::Given>, usize) {
    chain_after(links, lend, false)
}

fn chain_after(links: usize, lend: bool, before: bool) -> (Vec<super::Given>, usize) {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let flags = local_flags::ASSIGNED | local_flags::READ;
    let mut y = b.local(ENUM, Symbol::from_raw(0), flags, N);
    let none = b.refs_record(&[]);
    let made = b.emit(Tag::NewVariant, 1, none, ENUM, N);
    b.set(y, made, N);
    for k in 1..=links {
        // ruled out: a test body has a few tens of thousands of locals.
        let name = Symbol::from_raw(u32::try_from(k).expect("few locals"));
        let next = b.local(ENUM, name, flags, N);
        let at = b.place(&Place::local(y));
        let read = b.emit(Tag::Read, at, ReadMode::Use as u32, ENUM, N);
        b.set(next, read, N);
        y = next;
    }
    let callee = |def| Callee::Item {
        def: DefId::from_raw(def),
        targs: TyList::EMPTY,
    };
    if before {
        let at = b.place(&Place::local(y));
        let earlier = b.emit(Tag::Ref, at, 0, ENUM, N);
        b.call(&callee(8), &[earlier], Providers::None, Ty::VOID, N);
    }
    let at = b.place(&Place::local(y));
    let arg = if lend {
        b.emit(Tag::Ref, at, 0, ENUM, N)
    } else {
        b.emit(Tag::Read, at, ReadMode::Use as u32, ENUM, N)
    };
    let call = b.call(&callee(7), &[arg], Providers::None, Ty::VOID, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read.
    let body = b.finish(root, &[]).expect("the chain builds");
    WORK.with(|w| w.set(0));
    let args = super::Arguments::new(&body);
    // ruled out: the call is an instruction.
    let given = args.given(&body, call.as_inst().expect("a call row").0 as usize);
    (given, WORK.with(std::cell::Cell::get))
}

#[test]
fn a_chain_of_1000_copies_still_gives_its_variant() {
    // By value, and through the reference the call alone receives.
    for lend in [false, true] {
        let (given, _) = chain(1000, lend);
        assert_eq!(
            given,
            [super::Given {
                param: 0,
                deref: lend,
                variant: 1,
            }]
        );
    }
}

#[test]
fn a_reference_an_earlier_call_receives_gives_nothing() {
    // `g` may write `$yn` through its reference (std writes a lock's
    // value so) before `f` runs.
    for lend in [false, true] {
        assert_eq!(chain_after(3, lend, true).0, []);
    }
}

/// Each link is resolved once: the work per link stays flat from 1,000
/// links to 10,000.
#[test]
fn argument_chains_cost_linear_work_at_10000_links() {
    for lend in [false, true] {
        let (_, small) = chain(1000, lend);
        let (given, large) = chain(10_000, lend);
        assert_eq!(given.len(), 1);
        assert!(
            large * 1000 <= small * 10_000 * 11 / 10,
            "{small} then {large}"
        );
    }
}

#[test]
fn a_variant_stored_in_a_field_of_an_unborrowed_local_decides_the_match() {
    for overwrite in [false, true] {
        let pool = InternPool::default();
        let pair = pool.product(pool.list(&[ENUM, ENUM]), None);
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(ENUM, Symbol::from_raw(0), local_flags::PARAM, N);
        let record = b.local(pair, Symbol::from_raw(1), local_flags::ASSIGNED, N);
        let tested = b.local(ENUM, Symbol::from_raw(2), local_flags::READ, N);
        let unknown = b.get(input, ReadMode::Copy, ENUM, N);
        let fields = b.refs_record(&[unknown, unknown]);
        let init = b.emit(Tag::NewTuple, NONE, fields, pair, N);
        b.set(record, init, N);
        let empty = b.refs_record(&[]);
        let made = b.emit(Tag::NewVariant, 1, empty, ENUM, N);
        let at = b.place(&Place {
            root: PlaceRoot::Local(record),
            proj: vec![Proj::Field(1)],
        });
        b.emit(Tag::Store, at, made.0, Ty::VOID, N);
        if overwrite {
            b.emit(Tag::Store, at, unknown.0, Ty::VOID, N);
        }
        let read = b.emit(Tag::Read, at, ReadMode::Copy as u32, ENUM, N);
        b.set(tested, read, N);
        let left = b.open_block();
        let left = b.close_block(left, None, Ty::VOID, N);
        let right = b.open_block();
        let right = b.close_block(right, None, Ty::VOID, N);
        test(&mut b, tested, left, right, Ty::VOID);
        let root = b.close_block(root, None, Ty::VOID, N);
        // ruled out: the parameter initializes the pair and the field read initializes tested.
        let mut body = b.finish(root, &[]).expect("initialized locals");
        super::run_given(&mut body, &|_| true, &[], hd_base::WasmTarget::Wasm32);
        let switch = body
            .tags
            .iter()
            .position(|&t| t == Tag::SwitchTag)
            // ruled out: test emits one SwitchTag and run_given only narrows its targets.
            .expect("switch");
        assert_eq!(
            body.record(body.data[switch][1]).len(),
            if overwrite { 3 } else { 1 }
        );
    }
}

fn tag_map_body(
    plan: &hd_tir::ir::TagMap,
    result: Ty,
    variant: Option<u32>,
    through: bool,
    clobber: bool,
) -> (Body, Vec<usize>) {
    use hd_tir::ir::IntrinsicOp;
    let pool = InternPool::new();
    let mut b = TirBuilder::new(DefId::from_raw(200), BodyKind::Fn);
    let root = b.open_block();
    let ty = if through {
        pool.reference(ENUM, false, false)
    } else {
        ENUM
    };
    let local = variant
        .is_none()
        .then(|| b.local(ty, Symbol::NONE, local_flags::PARAM, N));
    let mut sources = Vec::new();
    let mut maps = Vec::new();
    for at in 0..2 {
        if at == 1 && clobber {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(201),
                    targs: TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                N,
            );
        }
        let source = if let Some(variant) = variant {
            let args = b.refs_record(&[]);
            b.emit(Tag::NewVariant, variant, args, ENUM, N)
        } else {
            let place = b.place(&Place {
                root: PlaceRoot::Local(local.unwrap()),
                proj: if through { vec![Proj::Deref] } else { vec![] },
            });
            b.emit(Tag::Read, place, ReadMode::Copy as u32, ENUM, N)
        };
        // A valid placeholder avoids bypassing checked-body construction.
        let zero = b.const_value(Ty::prim(hd_types::Prim::U64), 0);
        let args = b.refs_record(&[source, zero, zero]);
        let mapped = b.emit(Tag::Intrinsic, IntrinsicOp::TagMap as u32, args, result, N);
        maps.push(mapped.0 as usize);
        sources.push(source.0);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    let mut body = b.finish(root, &[]).unwrap();
    for (&map, source) in maps.iter().zip(sources) {
        body.data[map][1] = plan.encode(&mut body, source);
    }
    (body, maps)
}

#[test]
fn tag_map_constants_preserve_result_width_signed_bits_and_wrap() {
    use hd_tir::ir::{TagMap, TagTest};
    use hd_types::Prim;
    for (plan, variant, ty, expected) in [
        (
            TagMap::Line { c: u64::MAX, d: 2 },
            1,
            Ty::prim(Prim::U64),
            1,
        ),
        (TagMap::Table(vec![0, 255]), 1, Ty::prim(Prim::I8), u64::MAX),
        (TagMap::One(0x1ff), 0, Ty::prim(Prim::U8), 255),
        (
            TagMap::Bits { map: 0x3210, w: 4 },
            2,
            Ty::prim(Prim::U32),
            2,
        ),
        (
            TagMap::Two {
                test: TagTest::Below(2),
                yes: 7,
                no: 9,
            },
            1,
            Ty::I32,
            7,
        ),
    ] {
        let (mut body, maps) = tag_map_body(&plan, ty, Some(variant), false, false);
        assert!(super::run_given(
            &mut body,
            &|_| true,
            &[],
            hd_base::WasmTarget::Wasm32
        ));
        for row in maps {
            assert_eq!(body.tags[row], Tag::Coerce);
            let word = body.data[row][0];
            assert_eq!(
                body.consts[(word & !Ref::CONST_BIT) as usize],
                (ty, expected)
            );
        }
    }
}

#[test]
fn tag_map_given_reference_facts_survive_maps_but_not_unknown_writes() {
    use hd_tir::ir::TagMap;
    let given = [super::Given {
        param: 0,
        deref: true,
        variant: 1,
    }];
    for clobber in [false, true] {
        let (mut body, maps) =
            tag_map_body(&TagMap::Table(vec![4, 9]), Ty::I32, None, true, clobber);
        assert!(super::run_given(
            &mut body,
            &|_| true,
            &given,
            hd_base::WasmTarget::Wasm32
        ));
        assert_eq!(body.tags[maps[0]], Tag::Coerce);
        assert_eq!(
            body.tags[maps[1]],
            if clobber { Tag::Intrinsic } else { Tag::Coerce }
        );
    }
    let (mut body, maps) = tag_map_body(&TagMap::One(7), Ty::I32, None, false, false);
    assert!(!super::run_given(
        &mut body,
        &|_| true,
        &[],
        hd_base::WasmTarget::Wasm32
    ));
    assert!(maps.into_iter().all(|i| body.tags[i] == Tag::Intrinsic));
}

#[test]
fn tag_map_table_folding_work_is_linear_in_body_metadata() {
    let mut previous = None;
    for width in [100usize, 1000] {
        let plan = hd_tir::ir::TagMap::Table((0..width as u64).map(|i| i * 7).collect());
        let (mut body, maps) = tag_map_body(
            &plan,
            Ty::prim(hd_types::Prim::U64),
            Some(hd_tir::ir::u32_of(width) - 1),
            false,
            false,
        );
        WORK.with(|w| w.set(0));
        assert!(super::run_given(
            &mut body,
            &|_| true,
            &[],
            hd_base::WasmTarget::Wasm32
        ));
        let work = WORK.with(std::cell::Cell::get);
        for row in maps {
            assert_eq!(body.tags[row], Tag::Coerce);
            assert_eq!(
                body.consts[(body.data[row][0] & !Ref::CONST_BIT) as usize].1,
                (width as u64 - 1) * 7
            );
        }
        assert!(work > 0);
        if let Some(old) = previous {
            assert!(work <= old * 11, "{old} -> {work}");
        }
        previous = Some(work);
    }
}

fn overwritten_tags(width: usize, indirect: bool) -> usize {
    let pool = InternPool::default();
    let reference = pool.intern_ty(&TyData::Ref {
        inner: ENUM,
        mutable: true,
        counted: false,
    });
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let local = b.local(
        ENUM,
        Symbol::NONE,
        local_flags::ASSIGNED | local_flags::READ,
        N,
    );
    let mut targets = Vec::new();
    for k in 0..width {
        let tag = u32::from(k % 2 != 0);
        let payload = b.const_value(Ty::I32, k as u64);
        let fields = b.refs_record(&[payload]);
        let made = b.emit(Tag::NewVariant, tag, fields, ENUM, N);
        b.set(local, made, N);
        if indirect {
            let at = b.place(&Place::local(local));
            let alias = b.emit(Tag::Ref, at, 0, reference, N);
            let dst = b.place(&Place {
                root: PlaceRoot::Value(alias),
                proj: vec![Proj::Deref],
            });
            let other = b.emit(Tag::NewVariant, 1 - tag, fields, ENUM, N);
            b.emit(Tag::Store, dst, other.0, Ty::VOID, N);
        }
        let block = b.open_block();
        let moved = b.get(local, ReadMode::Move, ENUM, N);
        let block = b.close_block(block, Some(moved), ENUM, N);
        let empty = b.refs_record(&[]);
        let read = b.emit(Tag::Scope, block.0, empty, ENUM, N);
        let mut arm = |variant| {
            let block = b.open_block();
            let p = b.place(&Place {
                root: PlaceRoot::Value(read),
                proj: vec![Proj::Variant(variant), Proj::Field(0)],
            });
            let value = b.emit(Tag::Read, p, ReadMode::Move as u32, Ty::I32, N);
            b.close_block(block, Some(value), Ty::I32, N)
        };
        let a = arm(1);
        let c = arm(0);
        let cases = b.refs_record(&[Ref(1), a, c]);
        let switch = b.emit(Tag::SwitchTag, read.0, cases, Ty::I32, N);
        targets.push((switch.0, payload.0, if tag == 1 { a.0 } else { c.0 }));
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    let mut body = b
        .finish(root, &[])
        // ruled out: each generated move has its own preceding whole store.
        .expect("each move follows a fresh whole store");
    WORK.with(|w| w.set(0));
    let forwarded = super::projections(&mut body, &|_| true, |_, _| {});
    // Analysis must leave every original arm connected. The ordinary
    // fold and its reachability sweep own the control-flow edit.
    for &(row, _, _) in &targets {
        assert_eq!(body.record(body.data[row as usize][1]).len(), 3);
    }
    run(&mut body, &|_| true, &|_| None, hd_base::WasmTarget::Wasm32);
    for (row, payload, expected) in targets {
        assert_eq!(forwarded.get(&row).copied(), (!indirect).then_some(payload));
        let cases = body.record(body.data[row as usize][1]);
        if indirect {
            assert_eq!(cases.len(), 3);
        } else {
            assert_eq!(cases, &[expected]);
        }
    }
    WORK.with(std::cell::Cell::get)
}

#[test]
fn whole_stores_decide_each_moved_tag_until_an_alias_writes() {
    for indirect in [false, true] {
        let small = overwritten_tags(100, indirect);
        let large = overwritten_tags(1_000, indirect);
        assert!(large <= 10 * small + 32, "100: {small}, 1000: {large}");
    }
}
