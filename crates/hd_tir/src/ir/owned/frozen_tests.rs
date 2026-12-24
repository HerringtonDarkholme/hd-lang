//! Invariant 23 behind a `&T` parameter the body never stores (#2456): a
//! borrow of its referent's field lives across a call, even one that
//! receives the reference, and across a write through a `Ptr` or another
//! parameter. Nothing else reaches a live `&T` referent
//! (`ref.excl.shared`, `ref.excl.alias.conflict`,
//! `module.rt.memory.store.shared`). A write through the reference or a
//! copy of it, a stored parameter and a local root still end the borrow.
//! So does a borrow of an element of the referent's buffer, whether its
//! address comes from a read of the room pointer or from a local that one
//! store fills with that read.

use super::verify_owned;
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Ref, Tag, TirBuilder,
    local_flags,
};
use crate::own::CallMemory;
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{InternPool, Ty, TyData};

/// The passes' facts with a pool: every call may write, every argument
/// is lent, and nothing is counted. Field 0 behind a reference is a room
/// pointer; callee 20 offsets one, and callee 21 makes a reference of it.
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
        fn room_pointer(&self, b: &Body, word: u32) -> bool {
            b.view(word).steps(b).last() == Some(Proj::Field(0))
        }
        fn call_memory(&self, c: &Callee) -> CallMemory {
            match c {
                Callee::Item { def, .. } if def.raw() == 20 => CallMemory::Derive(0),
                _ => CallMemory::None,
            }
        }
        fn plain_result(&self, c: &Callee) -> bool {
            matches!(c, Callee::Item { def, .. } if def.raw() == 21)
        }
        fn raw_addresses(&self, c: &Callee) -> u32 {
            u32::from(self.plain_result(c))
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
    /// store, as a loop's hoisted load (`$load`) does; the borrow reads it.
    Row,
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
    if root == Root::Row {
        let row = b.local(Ty::I32, Symbol::from_raw(2), local_flags::ASSIGNED, n);
        let at = place(&mut b, PlaceRoot::Local(row), vec![]);
        b.emit(
            Tag::Store,
            at | crate::ir::place::BARE_LOCAL,
            r.0,
            Ty::VOID,
            n,
        );
        let at = place(&mut b, PlaceRoot::Local(row), vec![]);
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
/// from its one store, a loop's hoisted load, crosses another root's
/// write as the borrow it holds does.
#[test]
fn a_borrow_through_a_hoisted_row_crosses_another_roots_write() {
    for between in [Between::StoreOther, Between::StorePtr] {
        assert_eq!(crossing(Root::Row, between), Vec::<String>::new());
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

/// How the room pointer an element's address is made from is held.
#[derive(Clone, Copy, Debug)]
enum Room {
    /// The read itself.
    Read,
    /// A local that one store fills with the read, as a hoisted load.
    Local,
    /// A local stored a second time.
    StoredTwice,
    /// A local a reference reaches.
    Addressed,
}

/// `fn f(p: &Buffer, q: &mut Buffer)`: a borrow of an element of the
/// buffer that parameter `of` lends, then a write through a `Ptr` or
/// through parameter `to`, then a call that uses the borrow. The
/// invariant-23 findings.
fn element_crossing(room: Room, of: u32, to: Option<u32>) -> Vec<String> {
    let pool = InternPool::new();
    let n = NodeIdx::from_raw(1);
    let reference = |mutable| {
        pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable,
            counted: false,
        })
    };
    let shared = reference(false);
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let blk = b.open_block();
    let params = [shared, reference(true)].map(|t| {
        let name = Symbol::from_raw(u32::from(t != shared));
        b.local(t, name, local_flags::PARAM, n)
    });
    let one = b.const_value(Ty::I32, 1);
    let field = vec![Proj::Deref, Proj::Field(0)];
    let at = place(&mut b, PlaceRoot::Local(params[of as usize]), field.clone());
    let mut pointer = b.emit(Tag::Read, at, ReadMode::Copy as u32, Ty::I32, n);
    if !matches!(room, Room::Read) {
        let held = b.local(Ty::I32, Symbol::from_raw(2), local_flags::ASSIGNED, n);
        let stores = if matches!(room, Room::StoredTwice) {
            2
        } else {
            1
        };
        for _ in 0..stores {
            b.set(held, pointer, n);
        }
        let at = place(&mut b, PlaceRoot::Local(held), vec![]);
        if matches!(room, Room::Addressed) {
            b.emit(Tag::Ref, at, 0, shared, n);
        }
        pointer = b.emit(Tag::Read, at, ReadMode::Copy as u32, Ty::I32, n);
    }
    let derived = |b: &mut TirBuilder, def, args: &[Ref], ty| {
        let targs = pool.list(&[]);
        let def = DefId::from_raw(def);
        b.call(&Callee::Item { def, targs }, args, Providers::None, ty, n)
    };
    let address = derived(&mut b, 20, &[pointer, one], Ty::I32);
    let element = derived(&mut b, 21, &[address], shared);
    let at = place(&mut b, PlaceRoot::Value(element), vec![Proj::Deref]);
    let borrow = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
    let at = match to {
        Some(k) => place(&mut b, PlaceRoot::Local(params[k as usize]), field),
        None => place(&mut b, PlaceRoot::Ptr(one), vec![]),
    };
    b.emit(Tag::Store, at, one.0, Ty::VOID, n);
    call(&mut b, &pool, &[borrow], n);
    let last = b.close_block(blk, None, Ty::VOID, n);
    // ruled out: as in `body`, only invariant 22 could fail it.
    let b = b
        .finish_tolerating(last, &[], &[22])
        .expect("structurally valid");
    let errs = verify_owned(&b, &Frozen(&pool)).into_iter();
    errs.filter(|e| e.invariant == 23).map(|e| e.what).collect()
}

/// An element of a list a `&T` parameter lends stays as it was across a
/// write through a `Ptr` or another parameter, also when the list's room
/// pointer was loaded once into a local.
#[test]
fn a_borrowed_element_crosses_a_write_through_its_hoisted_room_pointer() {
    for room in [Room::Read, Room::Local] {
        for to in [None, Some(1)] {
            assert_eq!(
                element_crossing(room, 0, to),
                Vec::<String>::new(),
                "{room:?}"
            );
        }
    }
}

/// A local stored twice or addressed may hold another room's pointer, and
/// what a `&mut T` parameter lends may change, so a write ends the borrow.
#[test]
fn a_borrowed_element_of_an_unknown_or_mutable_room_crosses_no_write() {
    for (room, of) in [
        (Room::StoredTwice, 0),
        (Room::Addressed, 0),
        (Room::Read, 1),
        (Room::Local, 1),
    ] {
        let found = element_crossing(room, of, None);
        assert!(
            found.iter().any(|w| w.contains("lives across `Store`")),
            "{room:?} of {of}: {found:?}"
        );
    }
}
