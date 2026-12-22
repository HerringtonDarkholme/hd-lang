use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Callee, CaptureMode, Place, Providers, Tag, TirBuilder, local_flags,
};
use hd_types::{Ty, TyList};

use super::{WORK, run_plain as run};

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

/// A closure's type in these bodies; the pass reads none.
const FN: Ty = Ty(1_000_000);

/// `width` times: `$x := 1`, then `$c := <closure>` with `$c` never
/// read, where the closure makes a closure `depth` deep whose innermost
/// body reads `$x`, each capturing it in `mode`. With `statement`, each
/// closure instead stands alone as a block member, as a local function's
/// defining `Closure` does.
fn closures(width: usize, depth: usize, statement: bool, mode: CaptureMode) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    for k in 0..width {
        // ruled out: a test body has a few tens of thousands of locals.
        let name = |j: usize| Symbol::from_raw(u32::try_from(2 * k + j).expect("few locals"));
        let x = b.local(Ty::I32, name(0), local_flags::ASSIGNED, N);
        let c = b.local(FN, name(1), local_flags::ASSIGNED, N);
        let one = b.const_value(Ty::I32, 1);
        b.set(x, one, N);
        // Open `depth` closures, each inside the last; the innermost
        // reads `$x`, and each outer one ends with the closure it made.
        let mut open = Vec::new();
        for _ in 0..depth {
            let sub = b.open_sub(&[]);
            b.capture(sub, x);
            open.push((sub, b.open_block()));
        }
        let mut tail = b.get(x, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let mut ty = Ty::I32;
        while let Some((sub, block)) = open.pop() {
            let root = b.close_block(block, Some(tail), ty, N);
            tail = b.close_sub(sub, root, FN, N);
            ty = FN;
        }
        if !statement {
            b.set(c, tail, N);
        }
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: each local is stored before it is read.
    b.finish(root, &vec![mode; width * depth])
        .expect("the body builds")
}

/// The `Closure` rows, and the reads of a captured local, left after
/// the run of [`closures`] with copied captures, and its work. `drops`
/// says an `i32` holds a `Drop` value.
fn closures_left(
    width: usize,
    depth: usize,
    statement: bool,
    drops: bool,
) -> (usize, usize, usize) {
    closures_left_in(width, depth, statement, drops, CaptureMode::Copy)
}

/// [`closures_left`] with captures in `mode`.
fn closures_left_in(
    width: usize,
    depth: usize,
    statement: bool,
    drops: bool,
    mode: CaptureMode,
) -> (usize, usize, usize) {
    let mut b = closures(width, depth, statement, mode);
    WORK.with(|w| w.set(0));
    run(&mut b, &|_, _| false, &|t| drops && t == Ty::I32);
    let work = WORK.with(std::cell::Cell::get);
    let count = |t: Tag| b.tags.iter().filter(|&&x| x == t).count();
    (count(Tag::Closure), count(Tag::Read), work)
}

#[test]
fn a_closure_nothing_reads_goes_with_its_body() {
    // #3022: the closure, the store of its unread local, every closure
    // nested in it and the read of `$x` they made go.
    let (made, reads, _) = closures_left(3, 4, false, false);
    assert_eq!((made, reads), (0, 0));
}

#[test]
fn a_closure_holding_a_drop_value_stays() {
    // Going, it would not take `$x`, whose `Drop` would then run where
    // `$x` dies, not where the closure did.
    let (made, reads, _) = closures_left(3, 4, false, true);
    assert_eq!((made, reads), (12, 3));
}

#[test]
fn a_closure_sharing_a_variable_stays() {
    // Sharing `$x` makes it an object whose every access is checked
    // (`ref.excl.alias.shared-variable`), and a copy of the closure's code
    // still runs those checks.
    for mode in [CaptureMode::Shared, CaptureMode::Frame] {
        let (made, reads, _) = closures_left_in(3, 4, false, false, mode);
        assert_eq!((made, reads), (12, 3));
    }
}

#[test]
fn a_defining_closure_stays() {
    // A `Closure` that makes no value is a local function's definition,
    // whose function the backend emits on its own.
    let (made, reads, _) = closures_left(3, 1, true, false);
    assert_eq!((made, reads), (3, 3));
}

/// The work per closure stays flat from 1,000 closures 20 deep to
/// 10,000, and from 1 deep to 20 deep per nested closure.
#[test]
fn dead_closures_cost_linear_work_at_width_10000_and_depth_20() {
    let (_, _, small) = closures_left(1000, 20, false, false);
    let (made, _, large) = closures_left(10_000, 20, false, false);
    assert_eq!(made, 0);
    assert!(large <= 10 * small + 64, "1000: {small}; 10000: {large}");
    let (_, _, shallow) = closures_left(1000, 1, false, false);
    assert!(
        small <= 20 * shallow + 64,
        "depth 1: {shallow}; depth 20: {small}"
    );
    // About a dozen units per nested closure: its two rows counted, judged
    // and deleted, its capture read, its sub-body pushed once.
    assert!(large <= 16 * 20 * 10_000, "{large}");
}

#[derive(Clone, Copy, PartialEq)]
enum Observe {
    None,
    Read,
    Escape,
    Effect,
    Loan,
}

fn private_rooms(width: usize, obs: Observe) -> usize {
    use hd_tir::ir::{NONE, ReadMode, Ref};
    use hd_tir::own::CallMemory;
    let mut b = TirBuilder::new(DefId::from_raw(100), BodyKind::Fn);
    let root = b.open_block();
    let call = |b: &mut TirBuilder, id, args: &[Ref], ty| {
        b.call(
            &Callee::Item {
                def: DefId::from_raw(id),
                targs: TyList::EMPTY,
            },
            args,
            Providers::None,
            ty,
            N,
        )
    };
    let one = b.const_value(Ty::I32, 1);
    for _ in 0..width {
        let ptr = call(&mut b, 1, &[one], Ty::I32);
        let address = call(&mut b, 2, &[ptr, one], Ty::I32);
        call(&mut b, 3, &[address, one], Ty::VOID);
        let read = call(&mut b, 4, &[address], Ty::I32);
        match obs {
            Observe::None => {}
            Observe::Read => {
                call(&mut b, 8, &[read], Ty::VOID);
            }
            Observe::Escape => {
                let local = b.local(
                    Ty::I32,
                    Symbol::NONE,
                    local_flags::READ | local_flags::ASSIGNED,
                    N,
                );
                b.set(local, ptr, N);
                let escapes = b.get(local, ReadMode::Copy, Ty::I32, N);
                call(&mut b, 8, &[escapes], Ty::VOID);
            }
            Observe::Loan => {
                let loan = b.emit(Tag::LoanBegin, address.0, 0, Ty::VOID, N);
                b.emit(Tag::LoanClose, loan.0, NONE, Ty::VOID, N);
            }
            Observe::Effect => {
                call(&mut b, 8, &[address], Ty::VOID);
            }
        }
        call(&mut b, 5, &[ptr], Ty::VOID);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    let mut body = b
        .finish(root, &[])
        // ruled out: the fixture emits each address before all its users.
        .expect("all pointers precede their uses");
    let memory = |callee: &Callee| {
        let Callee::Item { def, .. } = callee else {
            return CallMemory::None;
        };
        match def.raw() {
            1 => CallMemory::Allocate,
            2 => CallMemory::Derive(0),
            3 | 5 => CallMemory::Write(0),
            4 => CallMemory::Load(0),
            _ => CallMemory::None,
        }
    };
    WORK.with(|w| w.set(0));
    let before = body.data.clone();
    assert_eq!(
        super::allocations(&mut body, &memory, &|_| false),
        obs == Observe::None
    );
    if obs == Observe::None {
        assert!(!body.tags.contains(&Tag::Call));
    } else {
        assert_eq!(before, body.data);
    }
    assert_eq!(hd_tir::ir::verify_checked(&body), []);
    WORK.with(std::cell::Cell::get)
}

#[test]
fn an_unused_allocation_goes_with_dead_reads_writes_and_its_free() {
    for obs in [
        Observe::None,
        Observe::Read,
        Observe::Escape,
        Observe::Loan,
        Observe::Effect,
    ] {
        let small = private_rooms(100, obs);
        assert!(private_rooms(1000, obs) <= 10 * small + 8);
    }
}

/// `$a := { f() }` as an inlined lookup leaves it, `$a` never read: with
/// a quiet `f`, the block has no effect, so its scope, the call and the
/// store go (#3337); otherwise the call stays.
fn scoped_call_left(quiet: bool) -> usize {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let a = b.local(Ty::I32, Symbol::from_raw(0), local_flags::ASSIGNED, N);
    let block = b.open_block();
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
    let block = b.close_block(block, Some(made), Ty::I32, N);
    let empty = b.refs_record(&[]);
    let scope = b.emit(Tag::Scope, block.0, empty, Ty::I32, N);
    b.set(a, scope, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: the local is only stored.
    let mut body = b.finish(root, &[]).expect("the body builds");
    run(&mut body, &|_, _| quiet, &|_| false);
    body.tags.iter().filter(|&&t| t == Tag::Call).count()
}

#[test]
fn a_quiet_call_in_an_unused_scope_goes_with_it() {
    assert_eq!(scoped_call_left(true), 0);
    assert_eq!(scoped_call_left(false), 1);
}
