//! Invariant 23 for a borrow into a buffer room a local owns (#3379): the
//! room is part of its owner's storage, so a call given an address into it,
//! a raw memory write, and a write or `&mut` loan of the owner end the
//! borrow, while a call given none, and a `&mut` of another local's frame
//! storage, cross it.

use super::verify_owned;
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Ref, Tag, TirBuilder,
    local_flags, ref_word,
};
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{InternPool, Ty, TyData};

/// Every call may write and lends its arguments; field 0 of parameter 0
/// is its room pointer; callee 9 takes a raw address.
struct Rooms<'a>(&'a InternPool);

crate::own::test_cx::own_cx!(
    Rooms<'_>,
    [temporary_owner_name, may_write, parts],
    lent = [pass, pass_value, received, holds_coll],
    {
        fn counted(&self, _: Ty) -> bool {
            false
        }
        fn pool(&self) -> Option<&InternPool> {
            Some(self.0)
        }
        fn keeps(&self, _: &Callee, _: usize, _: usize) -> bool {
            false
        }
        fn raw_addresses(&self, c: &Callee) -> u32 {
            u32::from(matches!(c, Callee::Item { def, .. } if *def == DefId::from_raw(9)))
        }
        fn room_pointer(&self, b: &Body, word: u32) -> bool {
            let p = b.view(word);
            matches!(p.root, crate::ir::Root::Local(0)) && !p.whole() && p.derefs(b) == 0
        }
    }
);

/// What runs between the borrow and its last use.
#[derive(Clone, Copy, Debug)]
enum Between {
    /// A call given a constant, no address into the room.
    CallClean,
    /// A call given the room pointer.
    CallGivenAddress,
    /// A call that takes a raw address, given a constant.
    RawWrite,
    /// A store into the owner's room pointer.
    OwnerStore,
    /// A `&mut` loan of the owner.
    OwnerLoan,
    /// A `&mut` loan of another local, given to a call, as an inlined
    /// `debug(m)` lends its output buffer.
    OtherLocalLoan,
}

fn call(b: &mut TirBuilder, pool: &InternPool, def: u32, args: &[Ref], n: NodeIdx) {
    let callee = Callee::Item {
        def: DefId::from_raw(def),
        targs: pool.list(&[]),
    };
    b.call(&callee, args, Providers::None, Ty::VOID, n);
}

/// `fn f(xs)`: `p := xs.0`, a borrow of `*p`, then `between`, then a call
/// that uses the borrow.
fn body(pool: &InternPool, between: Between) -> Body {
    let n = NodeIdx::from_raw(1);
    let address = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        mutable: false,
        counted: false,
    });
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let blk = b.open_block();
    let xs = b.local(Ty::I32, Symbol::from_raw(0), local_flags::PARAM, n);
    let pointer = b.place(&Place {
        root: PlaceRoot::Local(xs),
        proj: vec![Proj::Field(0)],
    });
    let p = b.emit(Tag::Read, pointer, ReadMode::Copy as u32, address, n);
    let at = b.place(&Place {
        root: PlaceRoot::Value(p),
        proj: vec![Proj::Deref],
    });
    let r = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
    let one = b.const_value(Ty::I32, 1);
    match between {
        Between::CallClean => call(&mut b, pool, 8, &[one], n),
        Between::CallGivenAddress => call(&mut b, pool, 8, &[p], n),
        Between::RawWrite => call(&mut b, pool, 9, &[one], n),
        Between::OwnerStore => {
            b.emit(Tag::Store, pointer, one.0, Ty::VOID, n);
        }
        Between::OwnerLoan => {
            let whole = b.place(&Place::local(xs));
            let unique = pool.intern_ty(&TyData::Ref {
                inner: Ty::I32,
                mutable: true,
                counted: false,
            });
            b.emit(Tag::Ref, whole, ref_word::MUT, unique, n);
        }
        Between::OtherLocalLoan => {
            let out = b.local(Ty::I32, Symbol::from_raw(1), 0, n);
            let zero = b.const_value(Ty::I32, 0);
            let whole = b.place(&Place::local(out));
            b.emit(Tag::Store, whole, zero.0, Ty::VOID, n);
            let unique = pool.intern_ty(&TyData::Ref {
                inner: Ty::I32,
                mutable: true,
                counted: false,
            });
            let lent = b.emit(Tag::Ref, whole, ref_word::MUT, unique, n);
            call(&mut b, pool, 8, &[lent], n);
        }
    }
    call(&mut b, pool, 8, &[r], n);
    let root = b.close_block(blk, None, Ty::VOID, n);
    // ruled out: each body is one block of fixed, well-formed statements,
    // so only the tolerated invariant 22 could fail it.
    b.finish_tolerating(root, &[], &[22])
        .expect("structurally valid")
}

/// The invariant-23 findings of `body(between)`.
fn crossing(between: Between) -> Vec<String> {
    let pool = InternPool::new();
    let b = body(&pool, between);
    let errs = verify_owned(&b, &Rooms(&pool)).into_iter();
    errs.filter(|e| e.invariant == 23).map(|e| e.what).collect()
}

/// A call given no address into the room cannot change it.
#[test]
fn a_room_borrow_crosses_a_call_given_no_address() {
    assert_eq!(crossing(Between::CallClean), Vec::<String>::new());
}

/// The room is heap memory, so a `&mut` of another local's frame storage,
/// even one a call is given, cannot reach it (`scan_tests` `$test10` in the
/// optimized pipeline, where `debug(m)` inlines).
#[test]
fn a_room_borrow_crosses_a_loan_of_another_local() {
    let found = crossing(Between::OtherLocalLoan);
    assert!(
        !found.iter().any(|w| w.contains("lives across")),
        "{found:?}"
    );
}

/// A call given an address into the room, a raw memory write, and a write
/// or `&mut` loan of the owner each end the borrow.
#[test]
fn a_room_borrow_ends_at_each_change_of_its_room() {
    let missed: Vec<Between> = [
        Between::CallGivenAddress,
        Between::RawWrite,
        Between::OwnerStore,
        Between::OwnerLoan,
    ]
    .into_iter()
    .filter(|&between| !crossing(between).iter().any(|w| w.contains("lives across")))
    .collect();
    assert!(missed.is_empty(), "{missed:?}");
}
