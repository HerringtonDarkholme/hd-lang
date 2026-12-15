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
    wrapped_factory(pool, lent, 0)
}

fn wrapped_factory(pool: &InternPool, lent: bool, depth: usize) -> Body {
    let mut b = TirBuilder::new(FACTORY, BodyKind::Handle);
    let root = b.open_block();
    let r = b.local(RECORD, Symbol::from_raw(0), local_flags::ASSIGNED, N);
    let mut scopes = Vec::new();
    for _ in 0..depth {
        let label = hd_tir::ir::u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        scopes.push((label, b.open_scope(), b.open_block()));
    }
    let seven = b.const_value(Ty::I32, 7);
    let def = b.refs_record(&[Ref(GETTER.raw())]);
    let targs = b.refs_record(&[Ref(TyList::EMPTY.0)]);
    let item = b.emit(Tag::ItemRef, def, targs, FN, N);
    let members = b.refs_record(&[seven, item]);
    let made = b.emit(Tag::NewStruct, NONE, members, RECORD, N);
    let mut made = made;
    for (label, scope, block) in scopes.into_iter().rev() {
        b.emit(Tag::Break, label, made.0, Ty::NEVER, N);
        let inner = b.close_block(block, None, Ty::NEVER, N);
        b.body_mut().label_inst[label as usize] = inner.0;
        made = b.close_scope(scope, inner, RECORD, N);
    }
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

#[test]
fn prepared_fields_do_not_authorize_deleting_the_original_call() {
    let pool = InternPool::default();
    let (body, reads) = caller(&pool, 1);
    let place = body
        .decode_place(body.data[reads[0].0][0])
        // ruled out: the selected rows come from the field-read builder.
        .expect("the caller emits a field read");
    for lent in [false, true] {
        let prepared =
            super::Source::prepared(&pool, factory(&pool, lent), Hash128::default(), false);
        let mut statics = Statics::new(&pool, &|_, _| None, &|_| None, &body);
        statics.supply(FACTORY, TyList::EMPTY, &prepared, None);
        match statics.leaf(&body, &place) {
            Some(Leaf::Const { bits: 7, .. }) => assert!(!lent),
            None => assert!(lent),
            _ => panic!("unexpected prepared field"),
        }
        let (inert, asked) = statics.inert_calls(&body);
        assert_eq!(asked, [0]);
        assert!(!inert.contains(&true));
    }
}

#[test]
fn nested_initializer_scopes_are_indexed_once_for_all_readers() {
    let pool = InternPool::default();
    for (depth, width) in [(1, 1), (20, 1000), (1000, 1000)] {
        let (body, reads) = caller(&pool, width);
        let built = wrapped_factory(&pool, false, depth);
        let rows = built.len();
        WORK.with(|n| n.set(0));
        let source = super::Source::prepared(&pool, built, Hash128::default(), false);
        let mut statics = Statics::new(&pool, &|_, _| None, &|_| None, &body);
        statics.supply(FACTORY, TyList::EMPTY, &source, None);
        for (i, field) in reads {
            let place = body
                .decode_place(body.data[i][0])
                // ruled out: the selected rows come from the field-read builder.
                .expect("the caller emits a field read");
            assert!(matches!(
                (field, statics.leaf(&body, &place)),
                (0, Some(Leaf::Const { bits: 7, .. })) | (1, Some(Leaf::Item { .. }))
            ));
        }
        assert!(WORK.with(std::cell::Cell::get) <= 4 * rows + 12 * width);
    }
}

#[derive(Clone, Copy)]
enum Gate {
    Skip,
    Take,
    Unknown,
    Expose,
}

fn updated_record(width: usize, gate: Gate) -> (Body, u32) {
    use hd_tir::ir::{PrimOp, ReadMode, ref_word, u32_of};

    let pool = InternPool::new();
    let ty = Ty::prim(hd_types::Prim::Usize);
    let tuple = pool.product(pool.list(&vec![ty; width]), None);
    let mut b = TirBuilder::new(FACTORY, BodyKind::Handle);
    let root = b.open_block();
    let zero = b.const_value(ty, 0);
    let one = b.const_value(ty, 1);
    let cond = match gate {
        Gate::Unknown => b.call(
            &Callee::Item {
                def: GETTER,
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::BOOL,
            N,
        ),
        Gate::Skip => b.const_value(Ty::BOOL, 0),
        _ => b.const_value(Ty::BOOL, 1),
    };
    let members = b.refs_record(&vec![zero; width]);
    let made = b.emit(Tag::NewTuple, NONE, members, tuple, N);
    let local = b.local(tuple, Symbol::NONE, local_flags::ASSIGNED, N);
    b.set(local, made, N);
    let arm = b.open_block();
    for k in 0..width {
        let place = b.place(&Place {
            root: PlaceRoot::Local(local),
            proj: vec![Proj::Field(u32_of(k))],
        });
        let read = b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, N);
        let next = b.prim(PrimOp::Add as u32, &[read, one], ty, N);
        b.emit(Tag::Store, place, next.0, Ty::VOID, N);
    }
    let arm = b.close_block(arm, None, Ty::VOID, N);
    let arms = b.refs_record(&[arm, Ref(NONE)]);
    b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
    if matches!(gate, Gate::Expose) {
        let p = b.place(&Place::local(local));
        let lend = b.emit(
            Tag::Ref,
            p,
            ref_word::LOCAL | ref_word::MUT,
            pool.reference(tuple, true, false),
            N,
        );
        b.call(
            &Callee::Item {
                def: GETTER,
                targs: TyList::EMPTY,
            },
            &[lend],
            Providers::None,
            Ty::VOID,
            N,
        );
    }
    let moved = b.get(local, ReadMode::Move, tuple, N);
    let root = b.close_block(root, Some(moved), tuple, N);
    (
        // ruled out: the fixture stores the record before moving it.
        b.finish(root, &[]).expect("a local record before its move"),
        moved.0,
    )
}

#[test]
fn conditional_writes_only_supply_decided_unescaped_values() {
    for gate in [Gate::Skip, Gate::Unknown, Gate::Expose] {
        let (b, _) = updated_record(3, gate);
        assert!(super::values::index(&b).is_none_or(|m| m.is_empty()));
    }
}

#[test]
fn scalar_updates_cost_one_pass_through_the_selected_arm() {
    for width in [1, 100, 1000] {
        let (b, moved) = updated_record(width, Gate::Take);
        WORK.with(|n| n.set(0));
        // ruled out: the branch input is a literal in both fixtures.
        let out = super::values::index(&b).expect("the condition is known");
        assert_eq!(out.len(), width);
        for k in 0..hd_tir::ir::u32_of(width) {
            assert_eq!(out[&(moved, k)].1, 1);
        }
        assert!(WORK.with(std::cell::Cell::get) <= 2 * b.len());
    }
}

fn invoke(b: &mut TirBuilder, id: u32, args: &[Ref], ty: Ty) -> Ref {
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
}

fn memory(def: DefId) -> super::Operation {
    use super::Operation;
    match def.raw() {
        41 => Operation::Allocate,
        42 => Operation::Offset,
        43 => Operation::Borrow,
        _ => Operation::Unknown,
    }
}

#[derive(Clone, Copy)]
enum Write {
    Ordered,
    Repeated,
    Gap,
    Escape,
    OtherAllocation,
    Indirect(bool),
}

fn array(pool: &InternPool, width: usize, mode: Write) -> Body {
    let mut b = TirBuilder::new(FACTORY, BodyKind::Handle);
    let root = b.open_block();
    let alloc = invoke(
        &mut b,
        if matches!(mode, Write::OtherAllocation) {
            40
        } else {
            41
        },
        &[],
        Ty::I32,
    );
    let fields = b.refs_record(&[alloc]);
    let ptr = b.emit(Tag::NewStruct, NONE, fields, RECORD, N);
    for i in 0..width {
        let k = match mode {
            Write::Repeated => 0,
            Write::Gap => i + 1,
            _ => i,
        };
        let n = b.const_value(Ty::I32, k as u64);
        let address = invoke(&mut b, 42, &[ptr, n], RECORD);
        let field = b.const_value(Ty::I32, (i + 11) as u64);
        let payload = b.refs_record(&[field]);
        let value = b.emit(Tag::NewStruct, NONE, payload, RECORD, N);
        let value = if let Write::Indirect(lent) = mode {
            let l = b.local(RECORD, Symbol::NONE, local_flags::ASSIGNED, N);
            b.set(l, value, N);
            let at = b.place(&Place::local(l));
            if lent {
                b.emit(Tag::Ref, at, 1, shared(pool, true), N);
            }
            b.emit(Tag::Ref, at, 0, shared(pool, false), N)
        } else {
            value
        };
        let target = b.place(&Place {
            root: PlaceRoot::Ptr(address),
            proj: vec![],
        });
        b.emit(Tag::Store, target, value.0, Ty::VOID, N);
    }
    if matches!(mode, Write::Escape) {
        invoke(&mut b, 44, &[ptr], Ty::VOID);
    }
    let fields = b.refs_record(&[ptr]);
    let record = b.emit(Tag::NewStruct, NONE, fields, RECORD, N);
    let l = b.local(RECORD, Symbol::NONE, local_flags::ASSIGNED, N);
    b.set(l, record, N);
    let place = b.place(&Place::local(l));
    let result = b.emit(Tag::Ref, place, 0, shared(pool, false), N);
    let root = b.close_block(root, Some(result), shared(pool, false), N);
    b.finish(root, &[])
        // ruled out: the only store initializes the local before the reference.
        .expect("all stores precede the shared result")
}

fn lookup(pool: &InternPool, body: Body, k: usize) -> Option<Leaf> {
    read_cell(pool, body, k, false)
}

fn read_cell(pool: &InternPool, body: Body, k: usize, indirect: bool) -> Option<Leaf> {
    let mut b = TirBuilder::new(GETTER, BodyKind::Fn);
    let root = b.open_block();
    let handle = invoke(&mut b, FACTORY.raw(), &[], shared(pool, false));
    let at = b.place(&Place {
        root: PlaceRoot::Value(handle),
        proj: vec![Proj::Deref, Proj::Field(0)],
    });
    let ptr = b.emit(Tag::Read, at, 0, RECORD, N);
    let n = b.const_value(Ty::I32, k as u64);
    let address = invoke(&mut b, 42, &[ptr, n], RECORD);
    let item = invoke(&mut b, 43, &[address], shared(pool, false));
    let item = if indirect {
        let at = b.place(&Place {
            root: PlaceRoot::Value(item),
            proj: vec![Proj::Deref],
        });
        b.emit(Tag::Read, at, 0, shared(pool, false), N)
    } else {
        item
    };
    let place = Place {
        root: PlaceRoot::Value(item),
        proj: vec![Proj::Deref, Proj::Field(0)],
    };
    let at = b.place(&place);
    b.emit(Tag::Read, at, 0, Ty::I32, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: the address is defined before the load.
    let caller = b.finish(root, &[]).expect("the pointer has a definition");
    let source = super::Source::evaluate(pool, body, Hash128::default(), false, &memory);
    let mut statics = Statics::for_loads(pool, &|_, _| None, &|_| None, &caller, Some(&memory));
    statics.supply(FACTORY, TyList::EMPTY, &source, None);
    statics.leaf(&caller, &place)
}

#[test]
fn indexed_loads_require_a_closed_fresh_allocation() {
    let pool = InternPool::default();
    for width in [2, 1000] {
        let body = array(&pool, width, Write::Ordered);
        let rows = body.len();
        WORK.with(|n| n.set(0));
        let leaf = lookup(&pool, body, width - 1);
        assert!(matches!(leaf,Some(Leaf::Const{bits,..}) if bits==width as u64+10));
        assert!(WORK.with(std::cell::Cell::get) <= 2 * rows + 100);
    }
    assert!(lookup(&pool, array(&pool, 2, Write::Ordered), 2).is_none());
    for mode in [
        Write::Repeated,
        Write::Gap,
        Write::Escape,
        Write::OtherAllocation,
    ] {
        assert!(lookup(&pool, array(&pool, 2, mode), 0).is_none());
    }
    let mut body = array(&pool, 2, Write::Ordered);
    body.kind = BodyKind::Fn;
    assert!(lookup(&pool, body, 0).is_none());
}

#[test]
fn a_pointer_load_can_name_an_immutable_record_but_not_a_mutable_alias() {
    let pool = InternPool::default();
    let read = |lent| read_cell(&pool, array(&pool, 4, Write::Indirect(lent)), 2, true);
    assert!(matches!(read(false), Some(Leaf::Const { bits: 13, .. })));
    assert!(read(true).is_none());
}

#[test]
fn a_reader_requires_every_operand_to_be_immutable_at_each_site() {
    let pool = InternPool::default();
    let mut reader = TirBuilder::new(DefId::from_raw(45), BodyKind::Fn);
    let root = reader.open_block();
    let flags = local_flags::PARAM | local_flags::READ;
    reader.local(shared(&pool, false), Symbol::from_raw(1), flags, N);
    let rhs = reader.local(shared(&pool, false), Symbol::from_raw(2), flags, N);
    let place = reader.place(&Place {
        root: PlaceRoot::Local(rhs),
        proj: vec![Proj::Deref, Proj::Field(0)],
    });
    let value = reader.emit(
        Tag::Read,
        place,
        hd_tir::ir::ReadMode::Copy as u32,
        Ty::I32,
        N,
    );
    let root = reader.close_block(root, Some(value), Ty::I32, N);
    // ruled out: the reader declares both parameters before the read.
    let copy = reader.finish(root, &[]).expect("read the second parameter");
    for width in [1, 1_000] {
        let mut b = TirBuilder::new(GETTER, BodyKind::Fn);
        let root = b.open_block();
        let fixed = invoke(&mut b, FACTORY.raw(), &[], shared(&pool, false));
        let writable = invoke(&mut b, FACTORY.raw(), &[], shared(&pool, true));
        let mut calls = Vec::new();
        for _ in 0..width {
            for arg in [fixed, writable] {
                let c = invoke(&mut b, 45, &[fixed, arg], Ty::I32);
                calls.push((c.0 as usize, arg == fixed));
            }
        }
        let root = b.close_block(root, None, Ty::VOID, N);
        let mut b = b
            .finish(root, &[])
            // ruled out: both operands are defined before each generated call.
            .expect("both inputs are defined before the calls");
        let source =
            super::Source::prepared(&pool, factory(&pool, false), Hash128::default(), false);
        let mut index = Statics::for_loads(&pool, &|_, _| None, &|_| None, &b, Some(&memory));
        index.supply(FACTORY, TyList::EMPTY, &source, None);
        WORK.with(|work| work.set(0));
        let mut sites = Vec::new();
        for (call, expected) in calls {
            let proved = index.immutable_arguments(&b, b.call_args(call), 3);
            assert_eq!(proved.is_some(), expected);
            if proved.is_some() {
                sites.push(hd_tir::inline::Site {
                    call,
                    copy: copy.clone(),
                    by_value: 0,
                    by_ref: 3,
                    places: 0,
                    callee: false,
                });
            }
        }
        assert_eq!(WORK.with(std::cell::Cell::get), 3 * width);
        sites.reverse();
        // ruled out: sites name distinct plain calls with matching arity.
        let done = hd_tir::inline::inline_calls(&mut b, sites).expect("inline the proved sites");
        assert_eq!(done.iter().filter(|&&ok| ok).count(), width);
        let mut remaining = 0;
        for i in 0..b.len() {
            if b.tags[i] == Tag::Call
                && matches!(b.callee(i), Some(Callee::Item { def, .. }) if def.raw() == 45)
            {
                assert_eq!(b.value_ty(b.call_args(i)[1]), Some(shared(&pool, true)));
                remaining += 1;
            }
        }
        assert_eq!(remaining, width);
    }
}

#[test]
fn a_copied_allocator_keeps_its_fresh_result_only_at_its_own_anchor() {
    let pool = InternPool::default();
    for (mode, id, expected) in [
        (Write::Ordered, 41, true),
        (Write::OtherAllocation, 40, false),
    ] {
        let mut body = array(&pool, 2, mode);
        let mut b = TirBuilder::new(DefId::from_raw(id), BodyKind::Fn);
        let root = b.open_block();
        let result = b.const_value(Ty::I32, 123);
        let root = b.close_block(root, Some(result), Ty::I32, N);
        // ruled out: the only result is a literal defined in this block.
        let copy = b.finish(root, &[]).expect("constant return");
        let site = hd_tir::inline::Site {
            call: 0,
            copy,
            by_ref: 0,
            by_value: 0,
            places: 0,
            callee: false,
        };
        assert_eq!(
            // ruled out: the site is the sole call and has the fixture callee’s arity.
            hd_tir::inline::inline_calls(&mut body, vec![site]).expect("copy allocator"),
            [true]
        );
        assert_eq!(lookup(&pool, body, 1).is_some(), expected);
    }
}

#[test]
fn only_identical_dominating_shared_definitions_replace_the_binding() {
    use hd_tir::ir::ReadMode;
    let pool = InternPool::default();
    let source = super::Source::prepared(&pool, factory(&pool, false), Hash128::default(), false);
    for (same, dominates, mode, expected) in [
        (true, true, ReadMode::Copy, true),
        (false, true, ReadMode::Copy, false),
        (true, false, ReadMode::Copy, false),
        (true, true, ReadMode::Move, false),
    ] {
        let mut builder = TirBuilder::new(GETTER, BodyKind::Fn);
        let root = builder.open_block();
        let ty = shared(&pool, false);
        let local = builder.local(
            ty,
            Symbol::NONE,
            local_flags::ASSIGNED | local_flags::READ,
            N,
        );
        let first = invoke(&mut builder, FACTORY.raw(), &[], ty);
        let second = if same {
            first
        } else {
            invoke(&mut builder, FACTORY.raw(), &[], ty)
        };
        for v in [first, second] {
            builder.set(local, v, N);
            builder.get(local, mode, ty, N);
        }
        let root = builder.close_block(root, None, Ty::VOID, N);
        let b = builder
            .finish(root, &[])
            // ruled out: each generated read immediately follows a store to its local.
            .expect("each read follows its definition");
        let mut index = Statics::for_loads(&pool, &|_, _| None, &|_| None, &b, Some(&memory));
        index.supply(FACTORY, TyList::EMPTY, &source, None);
        let bindings = index.shared_bindings(&b, &|_, _| dominates);
        assert_eq!(bindings[local.idx()].is_some(), expected);
    }
}
