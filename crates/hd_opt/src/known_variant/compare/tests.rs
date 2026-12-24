use hd_base::{DefId, LocalId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Callee, NONE, Place, PlaceRoot, PrimOp, Proj, Providers, ReadMode, Ref, Tag,
    TirBuilder, local_flags,
};
use hd_types::{Prim, Ty, TyList};

use super::super::{WORK, run};

const N: NodeIdx = NodeIdx::from_raw(1);
const I64: Ty = Ty::prim(Prim::I64);

/// What runs between an outer test of `a < c` and an inner one.
#[derive(Clone, Copy, PartialEq)]
enum Between {
    Nothing,
    /// A store of `a`.
    Store,
    /// A store of `total`, which a key reads too.
    Other,
}

fn compare(b: &mut TirBuilder, op: PrimOp, a: LocalId, c: LocalId) -> Ref {
    let x = b.get(a, hd_tir::ir::ReadMode::Copy, I64, N);
    let y = b.get(c, hd_tir::ir::ReadMode::Copy, I64, N);
    b.prim(op as u32, &[x, y], Ty::BOOL, N)
}

/// `if cond: <then>`, the arm built by `then`.
fn when(b: &mut TirBuilder, cond: Ref, then: impl FnOnce(&mut TirBuilder)) -> Ref {
    let arm = b.open_block();
    then(b);
    let arm = b.close_block(arm, None, Ty::VOID, N);
    let arms = b.refs_record(&[arm, Ref(NONE)]);
    b.emit(Tag::If, cond.0, arms, Ty::VOID, N)
}

/// `depth` nested `if a < c:`, then `if a >= c: total = 1`, with
/// `between` before each inner test.
fn level(b: &mut TirBuilder, l: [LocalId; 3], depth: usize, between: Between) {
    let [a, c, total] = l;
    if between != Between::Nothing {
        let v = b.const_value(I64, 0);
        b.set(if between == Between::Store { a } else { total }, v, N);
    }
    if depth == 0 {
        let cond = compare(b, PrimOp::Ge, a, c);
        when(b, cond, |b| {
            let one = b.const_value(I64, 1);
            b.set(total, one, N);
        });
        return;
    }
    let cond = compare(b, PrimOp::Lt, a, c);
    when(b, cond, |b| level(b, l, depth - 1, between));
}

/// A body of two `i64` parameters and a local, whose root block `fill`
/// builds.
fn body(fill: impl FnOnce(&mut TirBuilder, [LocalId; 3])) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let param = local_flags::PARAM | local_flags::READ;
    let a = b.local(I64, Symbol::from_raw(0), param, N);
    let c = b.local(I64, Symbol::from_raw(1), param, N);
    let total = b.local(I64, Symbol::from_raw(2), local_flags::ASSIGNED, N);
    fill(&mut b, [a, c, total]);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is a parameter or stored before it is read.
    b.finish(root, &[]).expect("the tests build")
}

/// The comparisons folded to a constant, the work of the run, and the
/// body's size.
fn folded(mut b: Body) -> (usize, usize, usize) {
    WORK.with(|w| w.set(0));
    run(&mut b, &|_| true, &|_| None, hd_base::WasmTarget::Wasm32);
    let work = WORK.with(std::cell::Cell::get);
    let n = (0..b.len())
        .filter(|&i| b.tags[i] == Tag::Coerce && Ref(b.data[i][0]).as_inst().is_none())
        .count();
    (n, work, b.len())
}

fn nests(width: usize, depth: usize, between: Between) -> (usize, usize, usize) {
    folded(body(|b, l| {
        for _ in 0..width {
            level(b, l, depth, between);
        }
    }))
}

/// `width` times: `if a < c && a < c && ...` (`terms` of them): `total = 1`.
fn chains(width: usize, terms: usize) -> (usize, usize, usize) {
    folded(body(|b, [a, c, total]| {
        for _ in 0..width {
            let mut x = compare(b, PrimOp::Lt, a, c);
            for _ in 1..terms {
                let blk = b.open_block();
                let y = compare(b, PrimOp::Lt, a, c);
                let blk = b.close_block(blk, Some(y), Ty::BOOL, N);
                x = b.emit(Tag::And, x.0, blk.0, Ty::BOOL, N);
            }
            when(b, x, |b| {
                let one = b.const_value(I64, 1);
                b.set(total, one, N);
            });
        }
    }))
}

#[test]
fn a_comparison_an_outer_one_decides_folds() {
    // Each inner `a < c` and the innermost `a >= c`.
    assert_eq!(nests(3, 4, Between::Nothing).0, 3 * 4);
    // A store of `a` kills the fact.
    assert_eq!(nests(3, 4, Between::Store).0, 0);
}

#[test]
fn a_store_to_another_local_keeps_the_facts_of_parameters_never_stored() {
    // `total`, which a key reads, is stored before each test; `a` and `c`
    // are parameters nothing stores, so their facts stand (#3042).
    let (folds, _, _) = folded(body(|b, l| {
        let [_, c, total] = l;
        let cond = compare(b, PrimOp::Lt, total, c);
        when(b, cond, |_| {});
        for _ in 0..3 {
            level(b, l, 4, Between::Other);
        }
    }));
    assert_eq!(folds, 3 * 4);
}

#[test]
fn a_mirrored_comparison_folds_and_a_weaker_one_does_not() {
    let pair = |outer: PrimOp, inner: PrimOp, swap: bool| {
        folded(body(|b, [a, c, total]| {
            let cond = compare(b, outer, a, c);
            when(b, cond, |b| {
                let inner = if swap {
                    compare(b, inner, c, a)
                } else {
                    compare(b, inner, a, c)
                };
                when(b, inner, |b| {
                    let one = b.const_value(I64, 1);
                    b.set(total, one, N);
                });
            });
        }))
        .0
    };
    // `a < c` decides `c > a`, `c <= a`, `a != c` and `a == c`.
    assert_eq!(pair(PrimOp::Lt, PrimOp::Gt, true), 1);
    assert_eq!(pair(PrimOp::Lt, PrimOp::Le, true), 1);
    assert_eq!(pair(PrimOp::Lt, PrimOp::Ne, false), 1);
    assert_eq!(pair(PrimOp::Lt, PrimOp::Eq, false), 1);
    // `a <= c` leaves `a < c` open, and `a != c` leaves `a < c` open.
    assert_eq!(pair(PrimOp::Le, PrimOp::Lt, false), 0);
    assert_eq!(pair(PrimOp::Ne, PrimOp::Lt, false), 0);
}

#[test]
fn each_term_of_a_chain_after_the_first_folds() {
    assert_eq!(chains(3, 5).0, 3 * 4);
}

/// `width` times: `n := *r`, `a = 0`, a call that may write when `call`,
/// then `if a < n: (if a >= n: total = 1)`. `n` is a length held before a
/// loop that stores its index: the fact rests on `a`'s read for the local
/// generation and on `*r`'s, before the store, for memory alone.
fn held(width: usize, call: bool) -> (usize, usize, usize) {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let param = local_flags::PARAM | local_flags::READ;
    let assigned = local_flags::ASSIGNED | local_flags::READ;
    let r = b.local(I64, Symbol::from_raw(0), param, N);
    let a = b.local(I64, Symbol::from_raw(1), assigned, N);
    let total = b.local(I64, Symbol::from_raw(2), local_flags::ASSIGNED, N);
    for k in 0..width {
        // ruled out: a test body has a few thousand locals.
        let name = Symbol::from_raw(u32::try_from(k + 3).expect("few locals"));
        let n = b.local(I64, name, assigned, N);
        let at = b.place(&Place {
            root: PlaceRoot::Local(r),
            proj: vec![Proj::Deref],
        });
        let v = b.emit(Tag::Read, at, ReadMode::Use as u32, I64, N);
        b.set(n, v, N);
        let zero = b.const_value(I64, 0);
        b.set(a, zero, N);
        if call {
            let callee = Callee::Item {
                def: DefId::from_raw(7),
                targs: TyList::EMPTY,
            };
            b.call(&callee, &[], Providers::None, Ty::VOID, N);
        }
        let cond = compare(&mut b, PrimOp::Lt, a, n);
        when(&mut b, cond, |b| {
            let inner = compare(b, PrimOp::Ge, a, n);
            when(b, inner, |b| {
                let one = b.const_value(I64, 1);
                b.set(total, one, N);
            });
        });
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is a parameter or stored before it is read.
    folded(b.finish(root, &[]).expect("the tests build"))
}

#[test]
fn a_value_read_through_a_reference_before_a_store_to_the_index_still_decides() {
    // `a = 0` changes `a` alone: `*r`'s read stands for memory (#3015).
    assert_eq!(held(3, false).0, 3);
    // A call that may write memory after the read kills the fact.
    assert_eq!(held(3, true).0, 0);
}

/// The work per instruction stays flat from width 100 to width 1000,
/// from depth 2 to depth 20, and from a chain of 2 terms to one of 20:
/// one walk, each fact pushed and popped once, each condition followed
/// once per consumer.
#[test]
fn dominated_comparisons_cost_linear_work_at_width_1000_and_depth_20() {
    let narrow = nests(100, 2, Between::Nothing);
    let wide = nests(1000, 2, Between::Nothing);
    let deep = nests(50, 20, Between::Nothing);
    assert_eq!(nests(1000, 20, Between::Nothing).0, 1000 * 20);
    let ((_, nw, nl), (_, ww, wl), (_, dw, dl)) = (narrow, wide, deep);
    assert!(
        ww * nl * 10 <= nw * wl * 11,
        "work {nw}/{nl} then {ww}/{wl}"
    );
    assert!(
        dw * nl * 10 <= nw * dl * 15,
        "work {nw}/{nl} then {dw}/{dl} at depth 20"
    );
    let short = chains(500, 2);
    let long = chains(500, 20);
    assert_eq!(chains(1000, 20).0, 1000 * 19);
    let ((_, sw, sl), (_, lw, ll)) = (short, long);
    let ((_, hw, hl), (_, kw, kl)) = (held(100, false), held(1000, false));
    assert_eq!(held(1000, false).0, 1000);
    assert!(
        kw * hl * 10 <= hw * kl * 11,
        "work {hw}/{hl} then {kw}/{kl} for held values"
    );
    assert!(
        lw * sl * 10 <= sw * ll * 15,
        "work {sw}/{sl} then {lw}/{ll} for a chain of 20"
    );
}
