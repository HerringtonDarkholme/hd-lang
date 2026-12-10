use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Callee, NONE, Place, PlaceRoot, Proj, Providers, Ref, Tag, TirBuilder,
    local_flags,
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
    run(&mut b, &|_| writes);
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
    run(&mut body, &|_| true);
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
