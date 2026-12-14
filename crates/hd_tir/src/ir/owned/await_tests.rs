//! Invariant 23 at a suspension point (#3137): a borrow of an owned
//! value's words crosses an `Await`, as a guard's view of a scrutinee
//! does (`flow.match.guard.borrow`). No other code reaches the value while
//! the body waits, and the frame keeps it to its consumer. A borrow of a
//! value that is itself a borrow, a borrow through a dereference of an
//! owned value, into a shared object other code may change while the body
//! waits, and a borrow of a local the body stores still end at the
//! suspension. A variant's payload lies in the value's own words.

use super::verify_owned;
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Tag, TirBuilder,
    local_flags,
};
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{InternPool, Ty};

/// The passes' facts with a pool: every call may write, every argument
/// is lent, and nothing is counted.
struct Plain<'a>(&'a InternPool);

crate::own::test_cx::own_cx!(
    Plain<'_>,
    [temporary_owner_name, may_write, parts],
    lent = [pass, pass_value, received, holds_coll],
    {
        fn counted(&self, _: Ty) -> bool {
            false
        }
        fn pool(&self) -> Option<&InternPool> {
            Some(self.0)
        }
    }
);

/// What the borrow that crosses the `Await` views.
#[derive(Clone, Copy, Debug)]
enum Viewed {
    /// A field of a call's result, an owned value: `Read borrow [%v .0]`.
    OwnedValue,
    /// A field of an owned value's variant payload, in place:
    /// `Read borrow [%v as .0 .0]`.
    OwnedPayload,
    /// A field behind an owned value's pointer, `Read borrow [%v * .0]`:
    /// a shared object, not the value's own words.
    OwnedReferent,
    /// A field of a value that is a borrow of a local the body stores.
    BorrowedValue,
    /// A field of a local the body stores.
    StoredLocal,
}

fn callee(pool: &InternPool, def: u32) -> Callee {
    Callee::Item {
        def: DefId::from_raw(def),
        targs: pool.list(&[]),
    }
}

/// `viewed`, then an `Await`, then a call that uses the borrow, then a
/// call that takes what it views.
fn body(pool: &InternPool, viewed: Viewed) -> Body {
    let n = NodeIdx::from_raw(1);
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let blk = b.open_block();
    let local = b.local(Ty::I32, Symbol::from_raw(0), local_flags::ASSIGNED, n);
    let made = b.call(&callee(pool, 8), &[], Providers::None, Ty::I32, n);
    let set = b.place(&Place::local(local));
    b.emit(Tag::Store, set, made.0, Ty::VOID, n);
    let fresh = b.call(&callee(pool, 9), &[], Providers::None, Ty::I32, n);
    let mut field = vec![Proj::Field(0)];
    let (owner, root) = match viewed {
        Viewed::OwnedValue => (fresh, PlaceRoot::Value(fresh)),
        Viewed::OwnedPayload => {
            field.insert(0, Proj::Variant(0));
            (fresh, PlaceRoot::Value(fresh))
        }
        Viewed::OwnedReferent => {
            field.insert(0, Proj::Deref);
            (fresh, PlaceRoot::Value(fresh))
        }
        Viewed::BorrowedValue => {
            let at = b.place(&Place::local(local));
            let v = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
            (fresh, PlaceRoot::Value(v))
        }
        Viewed::StoredLocal => (fresh, PlaceRoot::Local(local)),
    };
    let at = b.place(&Place { root, proj: field });
    let view = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
    let target = b.record(&callee(pool, 10).words());
    let args = b.call_args_record(&[], Providers::None);
    b.emit(Tag::Await, target, args, Ty::VOID, n);
    b.call(&callee(pool, 11), &[view], Providers::None, Ty::VOID, n);
    b.call(&callee(pool, 12), &[owner], Providers::None, Ty::VOID, n);
    let root = b.close_block(blk, None, Ty::VOID, n);
    // ruled out: each body is one block of fixed, well-formed statements,
    // so only the tolerated invariant 22 could fail it.
    b.finish_tolerating(root, &[], &[22])
        .expect("structurally valid")
}

/// Whether invariant 23 reports the borrow living across the `Await`.
fn crosses_await(viewed: Viewed) -> bool {
    let pool = InternPool::new();
    let b = body(&pool, viewed);
    !verify_owned(&b, &Plain(&pool))
        .into_iter()
        .any(|e| e.invariant == 23 && e.what.contains("lives across `Await`"))
}

/// A guard's view of an owned scrutinee, or of its variant's payload,
/// waits with the guard.
#[test]
fn a_borrow_of_an_owned_value_crosses_an_await() {
    for viewed in [Viewed::OwnedValue, Viewed::OwnedPayload] {
        assert!(crosses_await(viewed), "{viewed:?}");
    }
}

/// A borrow of a borrowed value, a borrow through an owned value's
/// pointer and a borrow of a local the body stores end at the suspension.
#[test]
fn other_borrows_end_at_an_await() {
    for viewed in [
        Viewed::OwnedReferent,
        Viewed::BorrowedValue,
        Viewed::StoredLocal,
    ] {
        assert!(!crosses_await(viewed), "{viewed:?}");
    }
}
