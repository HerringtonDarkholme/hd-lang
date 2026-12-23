//! Invariant 23 at the end of a local reference into storage the caller
//! holds (#3375, `own::derive::lent_reference_ends`): `r := &(*p).0` from
//! a `&T` parameter `p`, a borrow read of `r`, `Drop [r]`, then a use of
//! the borrow. The end counts nothing and nothing in the body releases
//! `*p`, so the borrow crosses it. A reference into a local the body owns,
//! one behind a counted parameter, and a local stored twice still end it.

use super::verify_owned;
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Tag, TirBuilder,
    local_flags, ref_word,
};
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{InternPool, Ty, TyData};

/// The passes' facts with a pool: every call may write, every argument
/// is lent, and nothing is counted.
struct Facts<'a>(&'a InternPool);

crate::own::test_cx::own_cx!(
    Facts<'_>,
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

/// Where `r`'s reference points.
#[derive(Clone, Copy, Debug)]
enum Origin {
    /// `&(*p).0`, `p: &T` a parameter.
    LentParam,
    /// `&(*p).0`, `p` a counted reference parameter.
    CountedParam,
    /// `&o`, `o` a local the body owns.
    OwnedLocal,
    /// `&(*p).0` stored into `r` twice.
    StoredTwice,
}

fn body(pool: &InternPool, origin: Origin) -> Body {
    let n = NodeIdx::from_raw(1);
    let reference = |counted| {
        pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted,
        })
    };
    let local_ref = reference(false);
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let blk = b.open_block();
    let source = if matches!(origin, Origin::OwnedLocal) {
        let o = b.local(Ty::I32, Symbol::from_raw(0), local_flags::ASSIGNED, n);
        let one = b.const_value(Ty::I32, 1);
        let at = b.place(&Place {
            root: PlaceRoot::Local(o),
            proj: vec![],
        });
        b.emit(
            Tag::Store,
            at | crate::ir::place::BARE_LOCAL,
            one.0,
            Ty::VOID,
            n,
        );
        Place {
            root: PlaceRoot::Local(o),
            proj: vec![],
        }
    } else {
        let ty = reference(matches!(origin, Origin::CountedParam));
        let p = b.local(ty, Symbol::from_raw(0), local_flags::PARAM, n);
        Place {
            root: PlaceRoot::Local(p),
            proj: vec![Proj::Deref, Proj::Field(0)],
        }
    };
    let r = b.local(local_ref, Symbol::from_raw(1), local_flags::ASSIGNED, n);
    let stores = if matches!(origin, Origin::StoredTwice) {
        2
    } else {
        1
    };
    for _ in 0..stores {
        let at = b.place(&source);
        let made = b.emit(Tag::Ref, at, ref_word::LOCAL, local_ref, n);
        let at = b.place(&Place {
            root: PlaceRoot::Local(r),
            proj: vec![],
        });
        b.emit(
            Tag::Store,
            at | crate::ir::place::BARE_LOCAL,
            made.0,
            Ty::VOID,
            n,
        );
    }
    let at = b.place(&Place {
        root: PlaceRoot::Local(r),
        proj: vec![],
    });
    let borrow = b.emit(Tag::Read, at, ReadMode::Borrow as u32, local_ref, n);
    let at = b.place(&Place {
        root: PlaceRoot::Local(r),
        proj: vec![],
    });
    b.emit(Tag::Drop, at, 0, Ty::VOID, n);
    let callee = Callee::Item {
        def: DefId::from_raw(8),
        targs: pool.list(&[]),
    };
    b.call(&callee, &[borrow], Providers::None, Ty::VOID, n);
    let root = b.close_block(blk, None, Ty::VOID, n);
    // ruled out: each body is one block of fixed, well-formed statements,
    // so only the tolerated invariant 22 could fail it.
    b.finish_tolerating(root, &[], &[22])
        .expect("structurally valid")
}

/// Whether invariant 23 finds the borrow living across the `Drop`.
fn crosses_drop(origin: Origin) -> bool {
    let pool = InternPool::new();
    let b = body(&pool, origin);
    verify_owned(&b, &Facts(&pool))
        .into_iter()
        .any(|e| e.invariant == 23 && e.what.contains("lives across `Drop`"))
}

#[test]
fn the_end_of_a_reference_into_a_lent_parameter_writes_nothing() {
    assert!(!crosses_drop(Origin::LentParam));
}

#[test]
fn the_end_of_any_other_local_reference_still_ends_its_borrow() {
    for origin in [
        Origin::CountedParam,
        Origin::OwnedLocal,
        Origin::StoredTwice,
    ] {
        assert!(crosses_drop(origin), "{origin:?}");
    }
}
