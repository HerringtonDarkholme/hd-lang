use std::sync::Arc;

use hd_base::{DefId, Hash128, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Callee, NONE, Place, PlaceRoot, Proj, Providers, Ref, Tag, TirBuilder,
    local_flags,
};
use hd_types::{InternPool, Ty, TyData, TyList};

use super::{Leaf, Statics, WORK};

const N: NodeIdx = NodeIdx::from_raw(1);
const FACTORY: DefId = DefId::from_raw(9);
const GETTER: DefId = DefId::from_raw(11);
/// The record's type is opaque to the pass: any type stands in.
const RECORD: Ty = Ty::STRING;
const FN: Ty = Ty::BOOL;

fn shared(pool: &InternPool, mutable: bool) -> Ty {
    pool.intern_ty(&TyData::Ref {
        inner: RECORD,
        mutable,
        counted: true,
    })
}

/// A built-once body: `$r := { 7, GETTER }; *$r`, its reference taken
/// mutably too with `lent`.
fn factory(pool: &InternPool, lent: bool) -> Body {
    let mut b = TirBuilder::new(FACTORY, BodyKind::Handle);
    let root = b.open_block();
    let r = b.local(RECORD, Symbol::from_raw(0), local_flags::ASSIGNED, N);
    let seven = b.const_value(Ty::I32, 7);
    let def = b.refs_record(&[Ref(GETTER.raw())]);
    let targs = b.refs_record(&[Ref(TyList::EMPTY.0)]);
    let item = b.emit(Tag::ItemRef, def, targs, FN, N);
    let members = b.refs_record(&[seven, item]);
    let made = b.emit(Tag::NewStruct, NONE, members, RECORD, N);
    b.set(r, made, N);
    let at = b.place(&Place::local(r));
    if lent {
        b.emit(Tag::Ref, at, 1, shared(pool, true), N);
    }
    let result = b.emit(Tag::Ref, at, 0, shared(pool, false), N);
    let root = b.close_block(root, Some(result), shared(pool, false), N);
    // ruled out: the record is stored before its reference is taken.
    b.finish(root, &[]).expect("the factory builds")
}

/// `width` reads of each field through a call of the factory.
fn caller(pool: &InternPool, width: usize) -> (Body, Vec<(usize, u32)>) {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let mut reads = Vec::new();
    for _ in 0..width {
        let handle = b.call(
            &Callee::Item {
                def: FACTORY,
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            shared(pool, false),
            N,
        );
        for (field, ty) in [(0, Ty::I32), (1, FN)] {
            let at = b.place(&Place {
                root: PlaceRoot::Value(handle),
                proj: vec![Proj::Deref, Proj::Field(field)],
            });
            let read = b.emit(Tag::Read, at, 0, ty, N);
            reads.push((read.0 as usize, field));
        }
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: each read follows the call it reads through.
    (b.finish(root, &[]).expect("the caller builds"), reads)
}

/// The leaves of the caller's reads, the work, and the fetches.
fn leaves(width: usize, lent: bool) -> (Vec<Option<Leaf>>, usize, usize) {
    let pool = InternPool::default();
    let source = Arc::new(factory(&pool, lent));
    let fetched = std::cell::Cell::new(0);
    let once = |def: DefId, _: TyList| {
        fetched.set(fetched.get() + 1);
        (def == FACTORY).then(|| (source.clone(), Hash128::default()))
    };
    let (body, reads) = caller(&pool, width);
    WORK.with(|w| w.set(0));
    let mut statics = Statics::new(&pool, &once, &|_| None, &body);
    let found = reads
        .iter()
        .map(|&(i, _)| {
            let place = body.decode_place(body.data[i][0])?;
            statics.leaf(&body, &place)
        })
        .collect();
    (found, WORK.with(std::cell::Cell::get), fetched.get())
}

#[test]
fn a_read_of_built_once_data_is_its_member() {
    let (found, _, fetched) = leaves(3, false);
    for pair in found.chunks(2) {
        assert!(matches!(
            pair[0],
            Some(Leaf::Const {
                ty: Ty::I32,
                bits: 7,
                ..
            })
        ));
        assert!(matches!(pair[1], Some(Leaf::Item { .. })));
    }
    // Each source is fetched once per caller.
    assert_eq!(fetched, 1);
}

#[test]
fn a_record_lent_mutably_is_no_constant() {
    let (found, _, _) = leaves(3, true);
    assert!(found.iter().all(Option::is_none));
}

/// The work per read stays flat from 1,000 reads to 10,000: each read
/// follows a fixed number of links, and the source is indexed once.
#[test]
fn static_reads_cost_linear_work_at_width_10000() {
    let (_, small, _) = leaves(1000, false);
    let (found, large, _) = leaves(10_000, false);
    assert!(found.iter().all(Option::is_some));
    assert!(large <= 10 * small + 64, "1000: {small}; 10000: {large}");
    assert!(large <= 8 * 2 * 10_000, "{large}");
}

const GLOBAL: DefId = DefId::from_raw(13);

/// A module init that stores `{7, GETTER}` into each of `bindings`
/// top-level bindings, `GLOBAL + k`, and stores the first again with
/// `twice`.
fn init(bindings: u32, twice: bool) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(5), BodyKind::Init);
    let root = b.open_block();
    for k in 0..bindings {
        let seven = b.const_value(Ty::I32, 7);
        let def = b.refs_record(&[Ref(GETTER.raw())]);
        let targs = b.refs_record(&[Ref(TyList::EMPTY.0)]);
        let item = b.emit(Tag::ItemRef, def, targs, FN, N);
        let members = b.refs_record(&[seven, item]);
        let made = b.emit(Tag::NewStruct, NONE, members, RECORD, N);
        let at = b.place(&Place {
            root: PlaceRoot::Global(DefId::from_raw(GLOBAL.raw() + k), RECORD),
            proj: vec![],
        });
        b.emit(Tag::Store, at, made.0, Ty::VOID, N);
        if twice && k == 0 {
            b.emit(Tag::Store, at, made.0, Ty::VOID, N);
        }
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: each store's value precedes it.
    b.finish(root, &[]).expect("the init builds")
}

/// The leaves of `G.0` and `G.1` for each of `width` bindings read in one
/// body, the work, and the init bodies fetched.
fn global_leaves(width: u32, twice: bool) -> (Vec<Option<Leaf>>, usize, usize) {
    let pool = InternPool::default();
    WORK.with(|w| w.set(0));
    let source = Arc::new(init(width, twice));
    let stored = super::stored_globals(&source);
    let fetched = std::cell::Cell::new(0);
    let globals = |def: DefId| {
        fetched.set(fetched.get() + 1);
        Some(super::Constant {
            body: source.clone(),
            hash: Hash128::default(),
            value: *stored.get(&def)?,
        })
    };
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let mut reads = Vec::new();
    for k in 0..width {
        for (field, ty) in [(0, Ty::I32), (1, FN)] {
            let at = b.place(&Place {
                root: PlaceRoot::Global(DefId::from_raw(GLOBAL.raw() + k), RECORD),
                proj: vec![Proj::Field(field)],
            });
            reads.push(b.emit(Tag::Read, at, 0, ty, N).0 as usize);
        }
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: the body only reads.
    let body = b.finish(root, &[]).expect("the reader builds");
    let mut statics = Statics::new(&pool, &|_, _| None, &globals, &body);
    let found = reads
        .iter()
        .map(|&i| statics.leaf(&body, &body.decode_place(body.data[i][0])?))
        .collect();
    (found, WORK.with(std::cell::Cell::get), fetched.get())
}

#[test]
fn a_field_of_a_binding_stored_once_is_its_member() {
    let (found, _, fetched) = global_leaves(3, false);
    // The function is its item; the number stays a read.
    for pair in found.chunks(2) {
        assert_eq!(pair[0], None);
        assert!(matches!(pair[1], Some(Leaf::Item { .. })));
    }
    // Each binding is asked for once per reading body.
    assert_eq!(fetched, 3);
}

#[test]
fn a_binding_stored_twice_is_no_constant() {
    let (found, _, _) = global_leaves(3, true);
    assert!(found[..2].iter().all(Option::is_none));
    assert!(found[3..].iter().step_by(2).all(Option::is_some));
}

/// Indexing the init and reading every binding's fields stays linear
/// from 1,000 bindings to 10,000.
#[test]
fn constant_bindings_cost_linear_work_at_width_10000() {
    let (_, small, _) = global_leaves(1000, false);
    let (found, large, _) = global_leaves(10_000, false);
    assert!(found[1..].iter().step_by(2).all(Option::is_some));
    assert!(large <= 10 * small + 64, "1000: {small}; 10000: {large}");
    assert!(large <= 16 * 10_000, "{large}");
}
