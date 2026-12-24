//! The parameter guarantee supplies a scope, not whole-call immutability.
use super::tests::{build, call, finish, local, test_branch};
use super::*;
use hd_base::{DefId, LocalId, NodeIdx, Symbol};
use hd_tir::ir::{BodyKind, Place, PlaceRoot, TirBuilder};

const LIST: Ty = Ty(29_000);
const SHARED: Ty = Ty(29_001);
const MUTABLE: Ty = Ty(29_002);
const RECORD: Ty = Ty(29_004);
const RAW: Ty = Ty(29_003);
const ROOM: Ty = Ty(29_005);
const BOXED: Ty = Ty(29_006);
const AT: NodeIdx = NodeIdx::NONE;

struct AliasCx;
impl Cx for AliasCx {
    fn target(&self) -> hd_base::WasmTarget {
        hd_base::WasmTarget::Wasm32
    }
    fn tracked(&self, ty: Ty) -> bool {
        matches!(ty, LIST | RAW | BOXED)
    }
    fn load_name(&self) -> Symbol {
        Symbol::NONE
    }
    fn tuple(&self, _: Ty) -> bool {
        false
    }
    fn ref_target(&self, ty: Ty) -> Option<(Ty, bool)> {
        match ty {
            SHARED | MUTABLE | BOXED => Some((LIST, false)),
            RAW => Some((LIST, true)),
            _ => None,
        }
    }
    fn field(&self, ty: Ty, field: u32) -> Option<Ty> {
        match (ty, field) {
            (RECORD, 0) => Some(SHARED),
            (LIST, 2) => Some(Ty::BOOL),
            (LIST, 3) => Some(ROOM),
            (LIST, 4) => Some(BOXED),
            (LIST, 0 | 1) | (RECORD, 1) => Some(usize_ty()),
            _ => None,
        }
    }
    fn intrinsic(&self, callee: &Callee) -> Option<String> {
        let Callee::Item { def, .. } = callee else {
            return None;
        };
        Some(
            match def.raw() {
                2 => "panic",
                3 => "ptr_write",
                4 => "ptr_mut",
                _ => return None,
            }
            .to_owned(),
        )
    }
    fn shared_ref(&self, ty: Ty) -> bool {
        ty == SHARED
    }
    fn mutable_ref(&self, ty: Ty) -> bool {
        ty == MUTABLE
    }
    fn room_pointer(&self, b: &Body, word: u32) -> bool {
        b.view(word).steps(b).last() == Some(Proj::Field(3))
    }
    fn call_writes(&self, c: &Callee) -> bool {
        !matches!(c, Callee::Item {def, ..} if def.raw()==9)
    }
}

#[derive(Clone, Copy, Debug)]
enum Writer {
    Formal,
    Raw,
    Global,
    Opaque,
    Captured,
}
impl Writer {
    const ALL: [Self; 5] = [
        Self::Formal,
        Self::Raw,
        Self::Global,
        Self::Opaque,
        Self::Captured,
    ];
    fn scoped(self) -> bool {
        matches!(self, Self::Formal)
    }
}

fn write(b: &mut TirBuilder, kind: Writer) {
    if matches!(kind, Writer::Opaque) {
        call(b, 90, &[], Ty::VOID);
        return;
    }
    let value = b.const_value(usize_ty(), 7);
    let (root, proj) = match kind {
        Writer::Global => (
            PlaceRoot::Global(DefId::from_raw(70), LIST),
            vec![Proj::Field(0)],
        ),
        Writer::Formal | Writer::Raw | Writer::Captured => {
            let ty = if matches!(kind, Writer::Raw) {
                RAW
            } else {
                MUTABLE
            };
            let flags = local_flags::PARAM
                | if matches!(kind, Writer::Captured) {
                    local_flags::CAPTURED_ASSIGNED
                } else {
                    0
                };
            let target = b.local(ty, Symbol::NONE, flags, AT);
            (PlaceRoot::Local(target), vec![Proj::Deref, Proj::Field(0)])
        }
        Writer::Opaque => unreachable!("ruled out: opaque calls return before forming a store"),
    };
    let word = b.place(&Place { root, proj });
    b.emit(Tag::Store, word, value.0, Ty::VOID, AT);
}

fn load(b: &mut TirBuilder, xs: LocalId, field: u32) -> Ref {
    let word = b.place(&Place {
        root: PlaceRoot::Local(xs),
        proj: vec![Proj::Deref, Proj::Field(field)],
    });
    b.emit(Tag::Read, word, ReadMode::Copy as u32, usize_ty(), AT)
}

fn memory_loads(b: &Body, field: u32) -> Vec<usize> {
    (0..b.len())
        .filter(|&i| {
            b.tags[i] == Tag::Read
                && b.decode_place(b.data[i][0]).is_some_and(|p| {
                    p.proj == [Proj::Deref, Proj::Field(field)]
                        && matches!(p.root, PlaceRoot::Local(l) if b.local_ty[l.idx()] == SHARED)
                })
        })
        .collect()
}

#[test]
fn shared_parameter_reuse_requires_a_scoped_writer() {
    for writer in Writer::ALL {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, SHARED);
        load(&mut b, xs, 1);
        write(&mut b, writer);
        load(&mut b, xs, 1);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        assert_eq!(
            load_reuse::run(&mut body, &AliasCx),
            Ok(()),
            "reuse preserves TIR"
        );
        assert_eq!(
            memory_loads(&body, 1).len(),
            if writer.scoped() { 1 } else { 2 },
            "{writer:?}"
        );
    }
}

fn loop_body(writer: Option<Writer>, before_loop: bool) -> Body {
    let mut b = build();
    let root = b.open_block();
    let xs = local(&mut b, SHARED);
    let index = b.local(usize_ty(), Symbol::NONE, 0, AT);
    let bound = b.local(usize_ty(), Symbol::NONE, 0, AT);
    let zero = b.const_value(usize_ty(), 0);
    let one = b.const_value(usize_ty(), 1);
    b.set(index, zero, AT);
    let len = load(&mut b, xs, 0);
    b.set(bound, len, AT);
    if before_loop && let Some(writer) = writer {
        write(&mut b, writer);
    }
    let lp = b.open_loop();
    let block = b.open_block();
    let at = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
    let end = b.get(bound, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
    let condition = b.prim(PrimOp::Lt as u32, &[at, end], Ty::BOOL, AT);
    test_branch(&mut b, lp.0.raw(), condition);
    if !before_loop && let Some(writer) = writer {
        write(&mut b, writer);
    }
    let at = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
    let len = load(&mut b, xs, 0);
    let outside = b.prim(PrimOp::Ge as u32, &[at, len], Ty::BOOL, AT);
    let panic = b.open_block();
    call(&mut b, 2, &[], Ty::VOID);
    let panic = b.close_block(panic, None, Ty::VOID, AT);
    let arms = b.refs_record(&[panic, Ref(NONE)]);
    b.emit(Tag::If, outside.0, arms, Ty::VOID, AT);
    load(&mut b, xs, 1);
    let at = b.get(index, hd_tir::ir::ReadMode::Copy, usize_ty(), AT);
    let step = b.prim(PrimOp::Add as u32, &[at, one], usize_ty(), AT);
    b.set(index, step, AT);
    let block = b.close_block(block, None, Ty::VOID, AT);
    b.close_loop(lp, block, Ty::VOID, AT);
    let root = b.close_block(root, None, Ty::VOID, AT);
    finish(b, root)
}

#[test]
fn loop_hoists_only_past_scoped_parameter_writers() {
    for writer in Writer::ALL {
        let mut body = loop_body(Some(writer), false);
        assert_eq!(
            loop_loads::run(&mut body, &AliasCx),
            Ok(()),
            "loop hoists preserve TIR"
        );
        let topo = Topology::new(&body);
        let in_loop = memory_loads(&body, 1)
            .into_iter()
            .filter(|&i| topo.loop_of[i] != NONE)
            .count();
        assert_eq!(in_loop, usize::from(!writer.scoped()), "{writer:?}");
    }
}

#[test]
fn counted_field_writes_preserve_only_disjoint_shared_scalars() {
    // The shared formal may point at the same object as the box. Only
    // a different scalar type gives independence. A second dereference
    // (field 4) loses the direct-field proof, even for a bool store.
    for (writers, opaque, expected) in [
        (&[2][..], false, [false, true, false]),
        (&[0], false, [true, false, true]),
        (&[1], false, [true, false, true]),
        (&[4], false, [true; 3]),
        (&[0, 2], false, [true; 3]),
        (&[2], true, [true; 3]),
    ] {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let xs = local(&mut b, SHARED);
        let target = local(&mut b, BOXED);
        let lp = b.open_loop();
        let block = b.open_block();
        for &field in writers {
            let mut proj = vec![Proj::Deref, Proj::Field(field)];
            if field == 4 {
                proj.extend([Proj::Deref, Proj::Field(2)]);
            }
            let ty = if field >= 2 { Ty::BOOL } else { usize_ty() };
            let value = b.const_value(ty, 1);
            let word = b.place(&Place {
                root: PlaceRoot::Local(target),
                proj,
            });
            b.emit(Tag::Store, word, value.0, Ty::VOID, AT);
        }
        if opaque {
            write(&mut b, Writer::Opaque);
        }
        for (field, ty) in [(1, usize_ty()), (2, Ty::BOOL), (3, ROOM)] {
            let word = b.place(&Place {
                root: PlaceRoot::Local(xs),
                proj: vec![Proj::Deref, Proj::Field(field)],
            });
            b.emit(Tag::Read, word, ReadMode::Copy as u32, ty, AT);
        }
        let block = b.close_block(block, None, Ty::VOID, AT);
        b.close_loop(lp, block, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        assert_eq!(loop_loads::run(&mut body, &AliasCx), Ok(()));
        let topo = Topology::new(&body);
        let inside = [1, 2, 3].map(|field| {
            let loads = memory_loads(&body, field);
            assert_eq!(loads.len(), 1);
            topo.loop_of[loads[0]] != NONE
        });
        assert_eq!(inside, expected, "writers {writers:?}, opaque {opaque}");
    }
}

#[test]
fn an_unknown_preloop_write_keeps_the_bounds_guard() {
    for writer in [None, Some(Writer::Formal), Some(Writer::Opaque)] {
        let mut body = loop_body(writer, true);
        assert_eq!(
            loop_loads::run(&mut body, &AliasCx),
            Ok(()),
            "bounds proof preserves TIR"
        );
        let decided = (0..body.len())
            .filter(|&i| body.tags[i] == Tag::If && body.data[i][0] & Ref::CONST_BIT != 0)
            .count();
        assert_eq!(
            decided,
            usize::from(!matches!(writer, Some(Writer::Opaque))),
            "{writer:?}"
        );
    }
}

fn scoped_reads(width: usize, depth: usize, writer: Writer) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let xs = local(&mut b, SHARED);
    let mut scopes = Vec::new();
    for _ in 0..depth {
        scopes.push(b.open_block());
    }
    write(&mut b, writer);
    for _ in 0..width {
        if writer.scoped() {
            write(&mut b, writer);
        }
        load(&mut b, xs, 1);
    }
    for scope in scopes.into_iter().rev() {
        let child = b.close_block(scope, None, Ty::VOID, AT);
        let empty = b.refs_record(&[]);
        b.emit(Tag::Scope, child.0, empty, Ty::VOID, AT);
    }
    let root = b.close_block(root, None, Ty::VOID, AT);
    finish(b, root)
}

#[test]
fn a_scope_does_not_lift_a_load_before_an_unknown_writer() {
    let mut body = scoped_reads(2, 2, Writer::Opaque);
    assert_eq!(
        load_reuse::run(&mut body, &AliasCx),
        Ok(()),
        "scope reuse preserves TIR"
    );
    let loads = memory_loads(&body, 1);
    assert_eq!(
        loads.len(),
        1,
        "the two post-write loads may reuse one another"
    );
    let topo = Topology::new(&body);
    let block = topo.blk[loads[0]] as usize;
    assert_eq!(
        body.tags[topo.owner[block] as usize],
        Tag::Scope,
        "the actual load must remain in the scope after its writer"
    );
}

#[test]
fn scoped_writer_census_scales_at_width_1000_and_depth_20() {
    let work = |width, depth| {
        let mut body = scoped_reads(width, depth, Writer::Formal);
        let (result, work) = count_scans(|| load_reuse::run(&mut body, &AliasCx));
        assert_eq!(result, Ok(()), "generated scope reuses");
        assert_eq!(memory_loads(&body, 1).len(), 1);
        work
    };
    let small = work(100, 20);
    let wide = work(1000, 20);
    let shallow = work(1000, 2);
    assert!(
        small > 0 && wide <= 11 * small,
        "width100/1000 work: {small}/{wide}"
    );
    assert!(wide <= shallow + 200, "depth2/20 work: {shallow}/{wide}");
}

#[test]
fn a_record_update_preserves_only_an_unexposed_sibling_reference() {
    let trial = |width: usize, overwritten: bool, expose: bool, opaque: bool| {
        let mut b = build();
        let root = b.open_block();
        let reference = local(&mut b, SHARED);
        let first = b.get(reference, ReadMode::Copy, SHARED, AT);
        let zero = b.const_value(usize_ty(), 0);
        let mut slots = Vec::new();
        for _ in 0..width {
            let slot = b.local(
                RECORD,
                Symbol::NONE,
                local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED,
                AT,
            );
            let args = b.refs_record(&[first, zero]);
            let initial = b.emit(Tag::NewStruct, NONE, args, RECORD, AT);
            b.set(slot, initial, AT);
            if expose {
                let address = b.place(&Place::local(slot));
                b.emit(Tag::Ref, address, 0, MUTABLE, AT);
            }
            slots.push(slot);
        }
        let lp = b.open_loop();
        let block = b.open_block();
        for slot in slots {
            let root = PlaceRoot::Local(slot);
            let field = u32::from(!overwritten);
            let word = b.place(&Place {
                root,
                proj: vec![Proj::Field(field)],
            });
            b.emit(
                Tag::Store,
                word,
                if overwritten { first.0 } else { zero.0 },
                Ty::VOID,
                AT,
            );
            let source = b.place(&Place {
                root,
                proj: vec![Proj::Field(0), Proj::Deref, Proj::Field(1)],
            });
            let borrowed = b.place(&Place {
                root,
                proj: vec![Proj::Field(0), Proj::Deref],
            });
            b.emit(Tag::Ref, borrowed, 0, SHARED, AT);
            b.emit(Tag::Read, source, ReadMode::Copy as u32, usize_ty(), AT);
        }
        if opaque {
            write(&mut b, Writer::Opaque);
        }
        let block = b.close_block(block, None, Ty::VOID, AT);
        b.close_loop(lp, block, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        let (result, work) = count_scans(|| loop_loads::run(&mut body, &AliasCx));
        assert_eq!(result, Ok(()));
        let topo = Topology::new(&body);
        let inside = (0..body.len())
            .filter(|&i| {
                body.tags[i] == Tag::Read
                    && topo.loop_of[i] != NONE
                    && !body.view(body.data[i][0]).whole()
            })
            .count();
        assert_eq!(
            inside,
            if overwritten || expose || opaque {
                width
            } else {
                0
            }
        );
        work
    };
    let small = trial(100, false, false, false);
    let large = trial(1000, false, false, false);
    assert!(small > 0 && large <= small * 11);
    trial(1, true, false, false);
    trial(1, false, true, false);
    trial(1, false, false, true);
}

#[test]
fn typed_pointer_writes_preserve_only_a_live_shared_referent() {
    let trial = |width: usize, indirect: bool, shared: bool| {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, if shared { SHARED } else { MUTABLE });
        let raw = local(&mut b, RAW);
        let zero = b.const_value(usize_ty(), 0);
        let lp = b.open_loop();
        let block = b.open_block();
        for _ in 0..width {
            let pointer = b.get(raw, ReadMode::Copy, RAW, AT);
            if indirect {
                let addr = call(&mut b, 4, &[pointer], MUTABLE);
                let dest = b.place(&Place {
                    root: PlaceRoot::Value(addr),
                    proj: vec![Proj::Deref, Proj::Field(0)],
                });
                b.emit(Tag::Store, dest, zero.0, Ty::VOID, AT);
            } else {
                call(&mut b, 3, &[pointer, zero], Ty::VOID);
            }
            load(&mut b, xs, 1);
        }
        let block = b.close_block(block, None, Ty::VOID, AT);
        b.close_loop(lp, block, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        let (result, work) = count_scans(|| loop_loads::run(&mut body, &AliasCx));
        assert_eq!(result, Ok(()));
        let topo = Topology::new(&body);
        let reads = (0..body.len())
            .filter(|&i| {
                body.tags[i] == Tag::Read
                    && topo.loop_of[i] != NONE
                    && !body.view(body.data[i][0]).whole()
            })
            .count();
        assert_eq!(reads, if shared { 0 } else { width });
        work
    };
    for indirect in [false, true] {
        let small = trial(100, indirect, true);
        let large = trial(1000, indirect, true);
        assert!(small > 0 && large <= 11 * small);
        trial(1, indirect, false);
    }
}

#[test]
fn conditional_borrows_are_not_speculated_across_calls() {
    let run = |width: usize, across_call: bool, exits: bool, demand: bool| {
        let mut b = build();
        let root = b.open_block();
        let xs = local(&mut b, SHARED);
        let take = local(&mut b, Ty::BOOL);
        let lp = b.open_loop();
        let block = b.open_block();
        let cond = b.get(take, ReadMode::Copy, Ty::BOOL, AT);
        let yes = b.open_block();
        for _ in 0..width {
            let word = b.place(&Place {
                root: PlaceRoot::Local(xs),
                proj: vec![Proj::Deref],
            });
            b.emit(Tag::Read, word, ReadMode::Borrow as u32, LIST, AT);
        }
        if across_call {
            call(&mut b, 9, &[], Ty::VOID);
        } else {
            // A pure built-in operation has its own row, but the
            // surrounding branch still has no ordinary call.
            let first = b.const_str("first");
            let second = b.const_str("second");
            let args = b.refs_record(&[first, second]);
            b.emit(
                Tag::Intrinsic,
                hd_tir::ir::IntrinsicOp::StrEq as u32,
                args,
                Ty::BOOL,
                AT,
            );
        }
        let yes = b.close_block(yes, None, Ty::VOID, AT);
        let no = b.open_block();
        if exits {
            b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, AT);
        }
        let no = b.close_block(no, None, Ty::VOID, AT);
        let arms = b.refs_record(&[yes, no]);
        b.emit(Tag::If, cond.0, arms, Ty::VOID, AT);
        if demand {
            let word = b.place(&Place {
                root: PlaceRoot::Local(xs),
                proj: vec![Proj::Deref],
            });
            b.emit(Tag::Read, word, ReadMode::Borrow as u32, LIST, AT);
        }
        let block = b.close_block(block, None, Ty::VOID, AT);
        b.close_loop(lp, block, Ty::VOID, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = finish(b, root);
        let (result, work) = count_scans(|| loop_loads::run(&mut body, &AliasCx));
        assert_eq!(result, Ok(()));
        let topo = Topology::new(&body);
        let loads: Vec<_> = (0..body.len())
            .filter(|&i| {
                body.tags[i] == Tag::Read && body.ty[i] == LIST && body.local_read(i).is_none()
            })
            .collect();
        let retained = across_call && !exits && !demand;
        assert_eq!(loads.len(), if retained { width } else { 1 });
        assert!(
            loads
                .into_iter()
                .all(|at| (topo.loop_of[at] != NONE) == retained)
        );
        work
    };
    run(8, false, false, false);
    for (exits, demand) in [(false, false), (true, false), (false, true)] {
        let small = run(100, true, exits, demand);
        assert!(small > 0 && run(1000, true, exits, demand) <= 11 * small);
    }
}

#[test]
fn a_scalar_can_leave_its_inner_loop_without_crossing_an_outer_call() {
    let mut b = build();
    let root = b.open_block();
    let xs = local(&mut b, SHARED);
    let outer = b.open_loop();
    let block = b.open_block();
    call(&mut b, 9, &[], Ty::VOID);
    let inner = b.open_loop();
    let body = b.open_block();
    load(&mut b, xs, 1);
    load(&mut b, xs, 1);
    let body = b.close_block(body, None, Ty::VOID, AT);
    b.close_loop(inner, body, Ty::VOID, AT);
    let block = b.close_block(block, None, Ty::VOID, AT);
    b.close_loop(outer, block, Ty::VOID, AT);
    let root = b.close_block(root, None, Ty::VOID, AT);
    let mut body = finish(b, root);
    assert_eq!(loop_loads::run(&mut body, &AliasCx), Ok(()));
    let topo = Topology::new(&body);
    let loads = memory_loads(&body, 1);
    assert_eq!(loads.len(), 1);
    let owner = topo.loop_of[loads[0]];
    assert_ne!(owner, NONE);
    assert_eq!(topo.loop_of[owner as usize], NONE);
}
