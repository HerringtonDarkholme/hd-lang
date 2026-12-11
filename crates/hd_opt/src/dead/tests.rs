use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{Body, BodyKind, Callee, Place, Providers, Tag, TirBuilder, local_flags};
use hd_types::{Ty, TyList};

use super::{WORK, run};

const N: NodeIdx = NodeIdx::from_raw(1);

/// `width` times: `$a := f(); $b := &$a; *$b`, the read unused, then
/// `$c := 5` with `$c` never read. With `quiet`, `f` has no effect.
fn body(width: usize) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    for k in 0..width {
        // ruled out: a test body has a few tens of thousands of locals.
        let name = |j: usize| Symbol::from_raw(u32::try_from(3 * k + j).expect("few locals"));
        let a = b.local(Ty::I32, name(0), local_flags::ASSIGNED, N);
        let r = b.local(Ty::I32, name(1), local_flags::ASSIGNED, N);
        let c = b.local(Ty::I32, name(2), local_flags::ASSIGNED, N);
        let made = b.call(
            &Callee::Item {
                def: DefId::from_raw(7),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::I32,
            N,
        );
        b.set(a, made, N);
        let at = b.place(&Place::local(a));
        let lent = b.emit(Tag::Ref, at, 0, Ty::I32, N);
        b.set(r, lent, N);
        let at = b.place(&Place::local(r));
        b.emit(Tag::Read, at, 0, Ty::I32, N);
        let five = b.const_value(Ty::I32, 5);
        b.set(c, five, N);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: each local is stored before it is read.
    b.finish(root, &[]).expect("the body builds")
}

/// The rows of each tag left after the run, and its work.
fn left(width: usize, quiet: bool) -> (usize, usize, usize, usize) {
    left_with(width, quiet, false)
}

/// As [`left`]; with `drops`, an `i32` holds a `Drop` value.
fn left_with(width: usize, quiet: bool, drops: bool) -> (usize, usize, usize, usize) {
    let mut b = body(width);
    WORK.with(|w| w.set(0));
    assert!(run(&mut b, &|_, _| quiet, &|t| drops && t == Ty::I32));
    let work = WORK.with(std::cell::Cell::get);
    let count = |t: Tag| b.tags.iter().filter(|&&x| x == t).count();
    (
        count(Tag::Call),
        count(Tag::Store),
        count(Tag::Ref) + count(Tag::Read),
        work,
    )
}

#[test]
fn a_reference_nothing_reads_goes_with_its_local() {
    // The call's result keeps its store; the reference, the local that
    // held it, its read and the unread constant go.
    let (calls, stores, refs, _) = left(3, false);
    assert_eq!((calls, stores, refs), (3, 3, 0));
}

#[test]
fn a_use_of_a_drop_value_stays_so_its_drop_keeps_its_place() {
    // The reference and the read of a value that holds a `Drop` are its
    // uses: they and the stores of their locals stay. The constant goes.
    let (calls, stores, refs, _) = left_with(3, true, true);
    assert_eq!((calls, stores, refs), (3, 6, 6));
}

#[test]
fn a_quiet_call_goes_with_its_unread_local() {
    let (calls, stores, refs, _) = left(3, true);
    assert_eq!((calls, stores, refs), (0, 0, 0));
}

/// The work per chain stays flat from 1,000 chains to 10,000.
#[test]
fn dead_code_costs_linear_work_at_width_10000() {
    let (_, _, _, small) = left(1000, true);
    let (calls, _, _, large) = left(10_000, true);
    assert_eq!(calls, 0);
    assert!(large <= 10 * small + 64, "1000: {small}; 10000: {large}");
    assert!(large <= 40 * 10_000, "{large}");
}

/// How the lent place of [`loaned`] is reached.
#[derive(Clone, Copy, PartialEq)]
enum Lent {
    /// `&$a`, `$a` reached by no other name.
    Local,
    /// `&$a`, `$a` captured by a closure.
    Captured,
    /// `&*$a`, through the reference `$a` holds.
    Deref,
}

/// `$a := 1; &<place>` with a loan begun and closed on it, the reference
/// unused. The `Ref` and loan rows left after the run.
fn loaned(lent: Lent) -> usize {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let a = b.local(Ty::I32, Symbol::from_raw(0), local_flags::ASSIGNED, N);
    let one = b.const_value(Ty::I32, 1);
    b.set(a, one, N);
    let proj = if lent == Lent::Deref {
        vec![hd_tir::ir::Proj::Deref]
    } else {
        Vec::new()
    };
    let at = b.place(&Place {
        root: hd_tir::ir::PlaceRoot::Local(a),
        proj,
    });
    let r = b.emit(Tag::Ref, at, 0, Ty::I32, N);
    let begin = b.emit(Tag::LoanBegin, r.0, 0, Ty::VOID, N);
    b.emit(Tag::LoanClose, begin.0, hd_tir::ir::NONE, Ty::VOID, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: the local is stored before it is lent.
    let mut body = b.finish(root, &[]).expect("the body builds");
    if lent == Lent::Captured {
        body.cap_local.push(a);
    }
    run(&mut body, &|_, _| false, &|_| false);
    body.tags
        .iter()
        .filter(|&&t| matches!(t, Tag::Ref | Tag::LoanBegin | Tag::LoanClose))
        .count()
}

#[test]
fn a_loan_another_name_may_reach_stays() {
    // The loan checks the accesses of its span (`ref.excl.alias.call-loan`):
    // a closure that captures `$a`, or a place behind a reference, may
    // conflict with it. A local only its own name reaches cannot.
    assert_eq!(loaned(Lent::Local), 0);
    assert_eq!(loaned(Lent::Captured), 3);
    assert_eq!(loaned(Lent::Deref), 3);
}
