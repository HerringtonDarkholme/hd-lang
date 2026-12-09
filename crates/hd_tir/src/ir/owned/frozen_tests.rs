//! Invariant 23 behind a `&T` parameter the body never stores (#2456): a
//! borrow of its referent's field lives across a call, even one that
//! receives the reference, and across a write through a `Ptr` or another
//! parameter. Nothing else reaches a live `&T` referent
//! (`ref.excl.shared`, `ref.excl.alias.conflict`,
//! `module.rt.memory.store.shared`). A write through the reference or a
//! copy of it, a stored parameter and a local root still end the borrow.

use super::verify_owned;
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Ref, Tag, TirBuilder,
    local_flags,
};
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{InternPool, Ty, TyData};

/// The passes' facts with a pool: every call may write, every argument
/// is lent, and nothing is counted.
struct Frozen<'a>(&'a InternPool);

crate::own::test_cx::own_cx!(
    Frozen<'_>,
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

/// What runs between the borrow and its last use.
#[derive(Clone, Copy, Debug)]
enum Between {
    /// A call that receives the `&T` parameter.
    CallReceiving,
    /// A store through the other parameter, a `&mut T`.
    StoreOther,
    /// A store through a `Ptr`.
    StorePtr,
    /// A store through the `&T` parameter itself.
    StoreSame,
    /// A store through a value that copies the `&T` parameter.
    StoreCopy,
    /// A store through a local that a copy of the parameter is stored into.
    StoreLocalCopy,
    /// A store through a reference made into the parameter's referent.
    StoreRefInto,
    /// A store through a pointer read from a field of the referent: into
    /// another object.
    StorePointee,
    /// A store that goes on through the borrowed place's own value, as a
    /// list check or change through the parameter does.
    StoreBeyond,
}

/// How the borrowed reference is held.
#[derive(Clone, Copy, PartialEq)]
enum Root {
    /// The `&T` parameter `$0`, never stored.
    Param,
    /// `$0`, stored once more at the end.
    StoredParam,
    /// A local `$2` that a copy of `$0` is stored into.
    Local,
    /// A local `$2` holding a borrow of `$0`'s referent from its one
    /// store, as a loop's hoisted row (`$load`) does; the borrow is of an
    /// element of it.
    Row,
    /// `Row`, with the local stored a second time: it may hold another
    /// value then.
    RowStoredTwice,
}

fn place(b: &mut TirBuilder, root: PlaceRoot, proj: Vec<Proj>) -> u32 {
    b.place(&Place { root, proj })
}

/// A copy read of the reference local `l`.
fn copy_read(b: &mut TirBuilder, l: hd_base::LocalId, ty: Ty, n: NodeIdx) -> Ref {
    let at = place(b, PlaceRoot::Local(l), vec![]);
    b.emit(Tag::Read, at, ReadMode::Copy as u32, ty, n)
}

fn call(b: &mut TirBuilder, pool: &InternPool, args: &[Ref], n: NodeIdx) {
    let callee = Callee::Item {
        def: DefId::from_raw(8),
        targs: pool.list(&[]),
    };
    b.call(&callee, args, Providers::None, Ty::VOID, n);
}

/// `fn f(p: &Pair, q: &mut Pair)`: a borrow of `p.0` (through `root`),
/// then `between`, then a call that uses the borrow.
fn body(pool: &InternPool, root: Root, between: Between) -> Body {
    let n = NodeIdx::from_raw(1);
    let shared = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        mutable: false,
        counted: false,
    });
    let unique = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        mutable: true,
        counted: false,
    });
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let blk = b.open_block();
    let p = b.local(shared, Symbol::from_raw(0), local_flags::PARAM, n);
    let q = b.local(unique, Symbol::from_raw(1), local_flags::PARAM, n);
    let base = if root == Root::Local {
        let copy = b.local(shared, Symbol::from_raw(2), local_flags::ASSIGNED, n);
        let v = copy_read(&mut b, p, shared, n);
        let at = place(&mut b, PlaceRoot::Local(copy), vec![]);
        b.emit(
            Tag::Store,
            at | crate::ir::place::BARE_LOCAL,
            v.0,
            Ty::VOID,
            n,
        );
        copy
    } else {
        p
    };
    let field = vec![Proj::Deref, Proj::Field(0)];
    let at = place(&mut b, PlaceRoot::Local(base), field.clone());
    let mut r = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
    if matches!(root, Root::Row | Root::RowStoredTwice) {
        let row = b.local(Ty::I32, Symbol::from_raw(2), local_flags::ASSIGNED, n);
        let stores = if root == Root::Row { 1 } else { 2 };
        for _ in 0..stores {
            let at = place(&mut b, PlaceRoot::Local(row), vec![]);
            b.emit(
                Tag::Store,
                at | crate::ir::place::BARE_LOCAL,
                r.0,
                Ty::VOID,
                n,
            );
        }
        let index = b.const_value(Ty::I32, 0);
        let at = place(&mut b, PlaceRoot::Local(row), vec![Proj::Elem(index)]);
        r = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
    }
    let one = b.const_value(Ty::I32, 1);
    let store = |b: &mut TirBuilder, root: PlaceRoot, proj: Vec<Proj>| {
        let at = place(b, root, proj);
        b.emit(Tag::Store, at, one.0, Ty::VOID, n);
    };
    match between {
        Between::CallReceiving => {
            let v = copy_read(&mut b, p, shared, n);
            call(&mut b, pool, &[v], n);
        }
        Between::StoreOther => store(&mut b, PlaceRoot::Local(q), field.clone()),
        Between::StorePtr => {
            let address = b.const_value(Ty::I32, 64);
            store(&mut b, PlaceRoot::Ptr(address), vec![]);
        }
        Between::StoreSame => store(&mut b, PlaceRoot::Local(p), field.clone()),
        Between::StoreCopy => {
            let v = copy_read(&mut b, p, shared, n);
            store(&mut b, PlaceRoot::Value(v), field.clone());
        }
        Between::StoreLocalCopy => {
            let copy = b.local(shared, Symbol::from_raw(3), local_flags::ASSIGNED, n);
            let v = copy_read(&mut b, p, shared, n);
            let at = place(&mut b, PlaceRoot::Local(copy), vec![]);
            b.emit(
                Tag::Store,
                at | crate::ir::place::BARE_LOCAL,
                v.0,
                Ty::VOID,
                n,
            );
            store(&mut b, PlaceRoot::Local(copy), field.clone());
        }
        Between::StoreRefInto => {
            let at = place(&mut b, PlaceRoot::Local(p), vec![Proj::Deref]);
            let v = b.emit(Tag::Ref, at, 0, unique, n);
            store(&mut b, PlaceRoot::Value(v), field.clone());
        }
        Between::StoreBeyond => {
            let beyond = vec![Proj::Deref, Proj::Field(0), Proj::Deref, Proj::Field(0)];
            store(&mut b, PlaceRoot::Local(p), beyond);
        }
        Between::StorePointee => {
            let at = place(
                &mut b,
                PlaceRoot::Local(p),
                vec![Proj::Deref, Proj::Field(1)],
            );
            let v = b.emit(Tag::Read, at, ReadMode::Copy as u32, unique, n);
            store(&mut b, PlaceRoot::Value(v), field.clone());
        }
    }
    call(&mut b, pool, &[r], n);
    if root == Root::StoredParam {
        let v = copy_read(&mut b, p, shared, n);
        let at = place(&mut b, PlaceRoot::Local(p), vec![]);
        b.emit(
            Tag::Store,
            at | crate::ir::place::BARE_LOCAL,
            v.0,
            Ty::VOID,
            n,
        );
    }
    let root = b.close_block(blk, None, Ty::VOID, n);
    // ruled out: each body is one block of fixed, well-formed statements,
    // so only the tolerated invariant 22 could fail it.
    b.finish_tolerating(root, &[], &[22])
        .expect("structurally valid")
}

/// The invariant-23 findings of `body(root, between)`.
fn crossing(root: Root, between: Between) -> Vec<String> {
    let pool = InternPool::new();
    let b = body(&pool, root, between);
    let errs = verify_owned(&b, &Frozen(&pool)).into_iter();
    errs.filter(|e| e.invariant == 23).map(|e| e.what).collect()
}

/// A call that receives the `&T` reference cannot write through it, and
/// a write through another parameter or a `Ptr` cannot reach its referent.
#[test]
fn a_borrow_behind_a_shared_parameter_crosses_calls_and_other_writes() {
    for between in [
        Between::CallReceiving,
        Between::StoreOther,
        Between::StorePtr,
        Between::StorePointee,
        Between::StoreBeyond,
    ] {
        assert_eq!(crossing(Root::Param, between), Vec::<String>::new());
    }
}

/// A write through the reference itself, or through a value or local
/// that copies it or points into its referent, writes the borrowed place.
#[test]
fn a_write_through_the_shared_reference_or_a_copy_ends_the_borrow() {
    let missed: Vec<Between> = [
        Between::StoreSame,
        Between::StoreCopy,
        Between::StoreLocalCopy,
        Between::StoreRefInto,
    ]
    .into_iter()
    .filter(|&between| {
        !crossing(Root::Param, between)
            .iter()
            .any(|w| w.contains("lives across `Store`"))
    })
    .collect();
    assert!(missed.is_empty(), "{missed:?}");
}

/// A stored parameter may name another referent after the store, so it
/// takes no exemption: a call and another root's write end the borrow.
#[test]
fn a_stored_shared_parameter_takes_no_exemption() {
    for between in [Between::CallReceiving, Between::StoreOther] {
        let found = crossing(Root::StoredParam, between);
        assert!(
            found.iter().any(|w| w.contains("lives across")),
            "{between:?}: {found:?}"
        );
    }
}

/// A borrow read through a local that holds a borrow of the referent
/// from its one store, a loop's hoisted row, crosses another root's write
/// as the borrow it holds does. Stored twice, the local may hold another
/// value, and the write ends the borrow.
#[test]
fn a_borrow_through_a_hoisted_row_crosses_only_when_it_is_stored_once() {
    for between in [Between::StoreOther, Between::StorePtr] {
        assert_eq!(crossing(Root::Row, between), Vec::<String>::new());
        let found = crossing(Root::RowStoredTwice, between);
        assert!(
            found.iter().any(|w| w.contains("lives across `Store`")),
            "{between:?}: {found:?}"
        );
    }
}

/// A borrow through a local that holds a copy of the reference takes no
/// exemption: another root's write ends it.
#[test]
fn a_borrow_through_a_local_takes_no_exemption() {
    let found = crossing(Root::Local, Between::StoreOther);
    assert!(
        found.iter().any(|w| w.contains("lives across `Store`")),
        "{found:?}"
    );
}
