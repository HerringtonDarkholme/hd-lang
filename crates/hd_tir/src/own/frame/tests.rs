use std::cell::Cell;

use super::*;
use crate::ir::{BodyKind, Place, Providers, TirBuilder, ref_word};
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{Ty, TyList};

const COUNTED: Ty = Ty(100);
const LOCAL: Ty = Ty(101);
const MIXED: Ty = Ty(102);

#[derive(Default)]
struct Cx {
    tracking_queries: Cell<usize>,
    classifications: Cell<usize>,
    transfers: Cell<usize>,
}

crate::own::test_cx::own_cx!(
    Cx,
    [temporary_owner_name, parts, received],
    lent = [pass, pass_value, may_write, holds_coll],
    {
        fn tracked(&self, ty: Ty) -> bool {
            self.tracking_queries.set(self.tracking_queries.get() + 1);
            self.counted(ty)
        }
        fn counted(&self, ty: Ty) -> bool {
            ty == Ty::STRING || ty == COUNTED || ty == MIXED
        }
        fn keeps(&self, _: &Callee, _: usize, _: usize) -> bool {
            false
        }
        fn suspending(&self, _: DefId) -> bool {
            false
        }

        fn holds_ref(&self, ty: Ty) -> bool {
            self.transfers.set(self.transfers.get() + 1);
            [COUNTED, LOCAL, MIXED].contains(&ty)
        }
        fn counted_refs_only(&self, ty: Ty) -> bool {
            self.classifications.set(self.classifications.get() + 1);
            ty == COUNTED
        }
    }
);

fn call(b: &mut TirBuilder, args: &[Ref], ty: Ty) -> Ref {
    b.call(
        &Callee::Item {
            def: DefId::from_raw(8),
            targs: TyList::EMPTY,
        },
        args,
        Providers::None,
        ty,
        NodeIdx::NONE,
    )
}

fn body(width: usize, depth: usize, extra: Option<Ty>) -> (Body, u32, u32) {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let mut references = Vec::new();
    let mut last = 0;
    for _ in 0..width {
        let owner = b.local(Ty::STRING, Symbol::NONE, 0, NodeIdx::NONE);
        last = owner.raw();
        let initial = call(&mut b, &[], Ty::STRING);
        b.set(owner, initial, NodeIdx::NONE);
        let place = b.place(&Place::local(owner));
        let mut reference = b.emit(Tag::Ref, place, 0, COUNTED, NodeIdx::NONE);
        for _ in 0..depth {
            reference = call(&mut b, &[reference], COUNTED);
        }
        references.push(reference);
    }
    if let Some(ty) = extra {
        let place = b.place(&Place::local(hd_base::LocalId::from_raw(last)));
        references.push(b.emit(Tag::Ref, place, ref_word::LOCAL, ty, NodeIdx::NONE));
    }
    let used = call(&mut b, &references, Ty::VOID).0;
    let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
    (
        // ruled out: the builder above closes every block it opens and
        // types each value, so `finish` has no invalid body to reject.
        b.finish(root, &[]).expect("valid cell-liveness input"),
        used,
        last,
    )
}

#[test]
fn only_nonempty_dependencies_need_address_classification() {
    for width in [1, 64, 1024] {
        let (b, used, _) = body(width, 1, None);
        let cx = Cx::default();
        let mut t = Tables::default();
        t.dep.resize(b.len(), Origins::default());
        let mut ops = Vec::new();
        let at = used as usize;
        let (access, raw) = used_at(&b, &cx, &t, at, &mut ops);
        assert!(access.is_empty() && raw.is_empty());
        assert_eq!(cx.tracking_queries.get(), 0);

        let dependency = Origins::bit(width);
        let arg = b.call_args(at)[0] as usize;
        t.dep[arg] = dependency.clone();
        let (access, raw) = used_at(&b, &cx, &t, at, &mut ops);
        assert_eq!(access, dependency);
        assert!(raw.is_empty());
        assert_eq!(cx.tracking_queries.get(), 1);
    }
}

#[test]
fn entirely_counted_references_create_no_cell_liveness_batches() {
    for (width, depth) in [(250, 20), (1000, 20), (20, 1000)] {
        let (body, _, _) = body(width, depth, None);
        let cx = Cx::default();
        let mut uses = Vec::new();
        extra_cell_uses(
            &body,
            &cx,
            &Tables::default(),
            |_| true,
            &mut |i, l, _, _| {
                uses.push((i, l));
            },
        );
        assert!(uses.is_empty());
        assert_eq!(
            cx.classifications.get(),
            0,
            "the ownership flag needs no type query"
        );
        assert_eq!(
            cx.transfers.get(),
            0,
            "owned references start no dataflow solve"
        );
    }
}

#[test]
fn an_owner_with_a_local_or_mixed_reference_still_lives_until_its_use() {
    for ty in [LOCAL, MIXED] {
        let (body, consumer, owner) = body(1000, 0, Some(ty));
        let cx = Cx::default();
        let mut uses = Vec::new();
        extra_cell_uses(
            &body,
            &cx,
            &Tables::default(),
            |_| true,
            &mut |i, l, _, _| {
                uses.push((i, l));
            },
        );
        assert!(
            uses.contains(&(consumer, owner)),
            "the uncounted view keeps its owner alive"
        );
        assert!(uses.iter().all(|&(_, l)| l == owner));
        assert!(
            cx.transfers.get() < 16 * body.len(),
            "one owner solve, not one per counted reference"
        );
    }
}

fn local_chains(width: usize, depth: usize) -> (Body, Vec<(u32, u32)>) {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let mut consumers = Vec::new();
    for _ in 0..width {
        let owner = b.local(Ty::STRING, Symbol::NONE, 0, NodeIdx::NONE);
        let initial = call(&mut b, &[], Ty::STRING);
        b.set(owner, initial, NodeIdx::NONE);
        let place = b.place(&Place::local(owner));
        let mut reference = b.emit(Tag::Ref, place, ref_word::LOCAL, LOCAL, NodeIdx::NONE);
        for _ in 0..depth {
            reference = call(&mut b, &[reference], LOCAL);
        }
        let used = call(&mut b, &[reference], Ty::VOID).0;
        consumers.push((used, owner.raw()));
    }
    let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
    // ruled out: all builder blocks are closed and all values have types.
    (
        b.finish(root, &[]).expect("valid local-reference chains"),
        consumers,
    )
}

#[test]
fn all_cell_owners_are_solved_together_at_large_width_and_depth() {
    for (width, depth) in [(1000, 20), (20, 1000)] {
        let (body, consumers) = local_chains(width, depth);
        let cx = Cx::default();
        let mut uses = hd_base::HashSet::default();
        extra_cell_uses(
            &body,
            &cx,
            &Tables::default(),
            |_| true,
            &mut |i, l, _, _| {
                uses.insert((i, l));
            },
        );
        for pair in consumers {
            assert!(uses.contains(&pair), "lost cell use {pair:?}");
        }
        assert!(
            cx.transfers.get() < 16 * body.len(),
            "transfers must be linear in instructions at width {width}, depth {depth}: {} for {} instructions",
            cx.transfers.get(),
            body.len()
        );
    }
}

// Reverse stores force the flow-insensitive solve to discover one new
// local at a time. The initial external references have no local origin;
// a late assignment of the local reference seeds the complete chain.
fn reverse_stores(width: usize, depth: usize) -> (Body, Vec<(u32, u32)>) {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let mut consumers = Vec::new();
    for _ in 0..width {
        let owner = b.local(Ty::STRING, Symbol::NONE, 0, NodeIdx::NONE);
        let initial = call(&mut b, &[], Ty::STRING);
        b.set(owner, initial, NodeIdx::NONE);
        let mut locals = Vec::new();
        for _ in 0..=depth {
            let l = b.local(LOCAL, Symbol::NONE, 0, NodeIdx::NONE);
            let value = call(&mut b, &[], LOCAL);
            b.set(l, value, NodeIdx::NONE);
            locals.push(l);
        }
        for i in (1..=depth).rev() {
            let p = b.place(&Place::local(locals[i - 1]));
            let value = b.emit(Tag::Read, p, 0, LOCAL, NodeIdx::NONE);
            b.set(locals[i], value, NodeIdx::NONE);
        }
        let place = b.place(&Place::local(owner));
        let reference = b.emit(Tag::Ref, place, ref_word::LOCAL, LOCAL, NodeIdx::NONE);
        b.set(locals[0], reference, NodeIdx::NONE);
        let p = b.place(&Place::local(locals[depth]));
        let value = b.emit(Tag::Read, p, 0, LOCAL, NodeIdx::NONE);
        consumers.push((call(&mut b, &[value], Ty::VOID).0, owner.raw()));
    }
    let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
    // ruled out: all blocks are closed and each local is initialized before use.
    (
        b.finish(root, &[]).expect("valid reverse local flows"),
        consumers,
    )
}

#[test]
fn cell_origin_worklist_does_not_rescan_the_body_per_alias_depth() {
    for (width, depth) in [(1000, 20), (20, 1000)] {
        let (body, consumers) = reverse_stores(width, depth);
        let cx = Cx::default();
        let mut uses = hd_base::HashSet::default();
        extra_cell_uses(
            &body,
            &cx,
            &Tables::default(),
            |_| true,
            &mut |i, l, _, _| {
                uses.insert((i, l));
            },
        );
        for pair in consumers {
            assert!(uses.contains(&pair), "lost transitive cell use {pair:?}");
        }
        assert!(
            cx.transfers.get() < 32 * body.len(),
            "independent of width {width} and reverse-flow depth {depth}: {} queries for {} instructions",
            cx.transfers.get(),
            body.len()
        );
    }
}

#[test]
fn immutable_frame_queries_match_marking_at_width_and_depth() {
    let mut work = Vec::new();
    for (width, depth) in [(100, 20), (1000, 20), (20, 1000)] {
        let (mut body, _) = local_chains(width, depth);
        let topo = Topology::new(&body);
        let before = (body.data.clone(), body.cap_mode.clone());
        let cx = Cx::default();
        let mut observed = Vec::new();
        Query::All.uses(&body, &topo, &cx, &mut Tables::default(), |i, l, f, k| {
            observed.push((i, l, f, k));
        });
        assert_eq!((&body.data, &body.cap_mode), (&before.0, &before.1));
        let marking = Cx::default();
        let mut marked = Vec::new();
        Query::All.run(
            &mut body,
            &topo,
            &marking,
            &mut Tables::default(),
            |i, l, f, k| marked.push((i, l, f, k)),
        );
        assert_eq!(observed, marked);
        assert_eq!(cx.transfers.get(), marking.transfers.get());
        assert!(
            body.tags
                .iter()
                .enumerate()
                .any(|(i, &tag)| tag == Tag::Ref && body.data[i][1] & ref_word::FRAME != 0)
        );
        work.push(cx.transfers.get());
    }
    assert!(work[1] <= 11 * work[0], "tenfold width: {work:?}");
}

/// A function value type whose `Closure` makes an object (rule 8).
const FUNCTION: Ty = Ty(103);

#[derive(Default)]
struct EnvCx {
    transfers: Cell<usize>,
}

crate::own::test_cx::own_cx!(
    EnvCx,
    [temporary_owner_name, parts, received],
    lent = [pass, pass_value, may_write, holds_coll],
    {
        fn counted(&self, ty: Ty) -> bool {
            ty == Ty::STRING || ty == FUNCTION
        }
        fn keeps(&self, _: &Callee, _: usize, _: usize) -> bool {
            false
        }
        fn suspending(&self, _: DefId) -> bool {
            false
        }
        fn holds_ref(&self, ty: Ty) -> bool {
            self.transfers.set(self.transfers.get() + 1);
            ty == FUNCTION
        }
        fn closure_object(&self, ty: Ty) -> bool {
            ty == FUNCTION
        }
    }
);

/// `width` closures, each copying a string and reaching a call that keeps
/// nothing through `depth` locals stored in reverse order, so the origin
/// solve must carry each closure's bit one local at a time; with `escape`,
/// the last closure is also returned.
fn closure_chains(width: usize, depth: usize, escape: bool) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let mut last = None;
    for _ in 0..width {
        let s = b.local(Ty::STRING, Symbol::NONE, 0, NodeIdx::NONE);
        let initial = call(&mut b, &[], Ty::STRING);
        b.set(s, initial, NodeIdx::NONE);
        let sub = b.open_sub(&[]);
        let inner = b.open_block();
        let body = b.close_block(inner, None, Ty::VOID, NodeIdx::NONE);
        b.capture(sub, s);
        let closure = b.close_sub(sub, body, FUNCTION, NodeIdx::NONE);
        let locals: Vec<_> = (0..=depth)
            .map(|_| b.local(FUNCTION, Symbol::NONE, 0, NodeIdx::NONE))
            .collect();
        for i in (1..=depth).rev() {
            let p = b.place(&Place::local(locals[i - 1]));
            let value = b.emit(Tag::Read, p, 0, FUNCTION, NodeIdx::NONE);
            b.set(locals[i], value, NodeIdx::NONE);
        }
        b.set(locals[0], closure, NodeIdx::NONE);
        let p = b.place(&Place::local(locals[depth]));
        let value = b.emit(Tag::Read, p, 0, FUNCTION, NodeIdx::NONE);
        call(&mut b, &[value], Ty::VOID);
        last = Some(locals[depth]);
    }
    let tail = match last.filter(|_| escape) {
        Some(l) => {
            let p = b.place(&Place::local(l));
            Some(b.emit(Tag::Read, p, 0, FUNCTION, NodeIdx::NONE))
        }
        None => None,
    };
    let ty = if tail.is_some() { FUNCTION } else { Ty::VOID };
    let root = b.close_block(root, tail, ty, NodeIdx::NONE);
    // ruled out: every block is closed and every value typed above.
    b.finish(root, &vec![crate::ir::CaptureMode::Copy; width])
        .expect("valid closure chains")
}

/// Rule 8's planning moves a closure's environment to the frame when its
/// value only reaches a call that keeps nothing, however many a body
/// has, and its work is linear in the body: tenfold width or fiftyfold depth
/// multiplies the transfers at most so.
#[test]
fn frame_environments_are_planned_in_linear_work_at_width_and_depth() {
    let flagged = |body: &Body| {
        body.sub_flags
            .iter()
            .filter(|&&f| f & crate::ir::sub_flags::FRAME_ENV != 0)
            .count()
    };
    let mut work = Vec::new();
    for (width, depth) in [(20, 20), (200, 20), (20, 1000)] {
        let mut body = closure_chains(width, depth, false);
        let topo = Topology::new(&body);
        let cx = EnvCx::default();
        let mut copied = hd_base::HashSet::default();
        Query::Insertion.run(
            &mut body,
            &topo,
            &cx,
            &mut Tables::default(),
            |_, l, frame, _| {
                if frame {
                    copied.insert(l);
                }
            },
        );
        assert_eq!(flagged(&body), width, "width {width}, depth {depth}");
        assert_eq!(copied.len(), width);
        assert!(
            cx.transfers.get() < 64 * body.len(),
            "linear at width {width}, depth {depth}: {} transfers for {} instructions",
            cx.transfers.get(),
            body.len()
        );
        work.push((cx.transfers.get(), body.len()));
    }
    // Instructions grow tenfold and fiftyfold; the work grows with them.
    assert!(work[1].0 <= 11 * work[0].0, "tenfold width: {work:?}");
    assert!(work[2].0 <= 51 * work[0].0, "fiftyfold depth: {work:?}");
    // A returned closure leaves the frame; a later run marks nothing new.
    let mut body = closure_chains(3, 2, true);
    let topo = Topology::new(&body);
    Query::Insertion.run(
        &mut body,
        &topo,
        &EnvCx::default(),
        &mut Tables::default(),
        |_, _, _, _| {},
    );
    assert_eq!(
        flagged(&body),
        2,
        "the returned closure keeps its heap environment"
    );
    let mut again = closure_chains(3, 2, false);
    let topo = Topology::new(&again);
    Query::All.run(
        &mut again,
        &topo,
        &EnvCx::default(),
        &mut Tables::default(),
        |_, _, _, _| {},
    );
    assert_eq!(
        flagged(&again),
        0,
        "only insertion's plan moves an environment"
    );
}

/// A list local that `width` pointers lead into, through each of which a
/// reference into its own cell local is stored, as a pushed box is: each
/// cell's local has type `cell`. The pointers are call results whose
/// origins take what the list holds, so each may point into every cell.
fn stored_elements(width: usize, cell: Ty) -> (Body, u32, Vec<u32>) {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let list = b.local(LOCAL, Symbol::NONE, 0, NodeIdx::NONE);
    let initial = call(&mut b, &[], LOCAL);
    b.set(list, initial, NodeIdx::NONE);
    let mut cells = Vec::new();
    for _ in 0..width {
        let local = b.local(cell, Symbol::NONE, 0, NodeIdx::NONE);
        let value = call(&mut b, &[], cell);
        b.set(local, value, NodeIdx::NONE);
        cells.push(local.raw());
        let place = b.place(&Place::local(local));
        let element = b.emit(Tag::Ref, place, ref_word::MUT, COUNTED, NodeIdx::NONE);
        let place = b.place(&Place::local(list));
        let lent = b.emit(Tag::Ref, place, ref_word::LOCAL, LOCAL, NodeIdx::NONE);
        let slot = call(&mut b, &[lent], LOCAL);
        let place = b.place(&Place {
            root: crate::ir::PlaceRoot::Ptr(slot),
            proj: Vec::new(),
        });
        b.emit(Tag::Store, place, element.0, Ty::VOID, NodeIdx::NONE);
    }
    let place = b.place(&Place::local(list));
    let read = b.emit(
        Tag::Read,
        place,
        ReadMode::Copy as u32,
        LOCAL,
        NodeIdx::NONE,
    );
    call(&mut b, &[read], Ty::VOID);
    let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
    // ruled out: all blocks are closed and every value has a type.
    (
        b.finish(root, &[]).expect("valid stored elements"),
        list.raw(),
        cells,
    )
}

#[test]
fn a_store_through_a_pointer_fills_only_locals_whose_type_holds_it() {
    for width in [100, 1000] {
        let (body, list, cells) = stored_elements(width, Ty::I32);
        let topo = Topology::new(&body);
        let mut t = Tables::default();
        Query::All.uses(&body, &topo, &Cx::default(), &mut t, |_, _, _, _| {});
        let held = |l: u32| t.held[l as usize].bits().count();
        assert_eq!(held(list), width, "the list holds every stored element");
        assert!(
            cells.iter().all(|&l| held(l) == 0),
            "an `i32` cell holds no reference stored through a pointer"
        );
    }
    // A cell whose type may hold a reference stays a holder.
    let (body, _, cells) = stored_elements(100, MIXED);
    let topo = Topology::new(&body);
    let mut t = Tables::default();
    Query::All.uses(&body, &topo, &Cx::default(), &mut t, |_, _, _, _| {});
    assert!(
        cells
            .iter()
            .all(|&l| t.held[l as usize].bits().count() == 100)
    );
}

/// An address: a type that may hold a reference, with nothing to track.
const ADDRESS: Ty = Ty(103);

struct AddressCx;

crate::own::test_cx::own_cx!(
    AddressCx,
    [temporary_owner_name, parts, received],
    lent = [pass, pass_value, may_write, holds_coll],
    {
        fn counted(&self, ty: Ty) -> bool {
            ty == Ty::STRING
        }
        fn tracked(&self, ty: Ty) -> bool {
            ty == Ty::STRING || ty == LOCAL
        }
        fn holds_ref(&self, ty: Ty) -> bool {
            ty == ADDRESS || ty == LOCAL
        }
        fn holds_drop(&self, _: Ty) -> crate::own::Tri {
            crate::own::Tri::No
        }
    }
);

/// `n := look(&s); at := place(n)`, where `n` has type `made`, then a read
/// through the address `at`: how the read uses `s`, as `tables` ask.
fn use_through(made: Ty, mut tables: Tables) -> Vec<UseKind> {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let owner = b.local(Ty::STRING, Symbol::NONE, 0, NodeIdx::NONE);
    let initial = call(&mut b, &[], Ty::STRING);
    b.set(owner, initial, NodeIdx::NONE);
    let place = b.place(&Place::local(owner));
    let lent = b.emit(Tag::Ref, place, ref_word::LOCAL, LOCAL, NodeIdx::NONE);
    let made = call(&mut b, &[lent], made);
    let at = call(&mut b, &[made], ADDRESS);
    let through = b.place(&Place {
        root: crate::ir::PlaceRoot::Ptr(at),
        proj: Vec::new(),
    });
    let copy = ReadMode::Copy as u32;
    let read = b.emit(Tag::Read, through, copy, Ty::I32, NodeIdx::NONE);
    let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
    // ruled out: the one block is closed and every value has a type.
    let body = b.finish(root, &[]).expect("valid address use");
    let targets = [(owner.raw(), body.data[lent.0 as usize][0])];
    let mut kinds = Vec::new();
    part_uses(&body, &AddressCx, &mut tables, &targets, |i, _, kind| {
        if i == read.0 {
            kinds.push(kind);
        }
    });
    kinds
}

#[test]
fn an_address_made_from_a_count_holds_no_loan_of_what_was_counted() {
    let count = Ty::prim(hd_types::Prim::Usize);
    assert_eq!(use_through(count, Tables::loans()), []);
    // A pass keeps the count for a possible address, and a pointer made
    // from the string is a loan of it for both.
    assert_eq!(use_through(count, Tables::default()), [UseKind::Access]);
    assert_eq!(use_through(ADDRESS, Tables::loans()), [UseKind::Access]);
}
