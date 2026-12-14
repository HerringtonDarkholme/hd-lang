//! Constructor and live-exposure controls for the shared field-store index.
use super::*;
use crate::ir::{
    BodyKind, CaptureMode, Place, PlaceRoot, Storage, TirBuilder, local_flags, ref_word,
};
use hd_base::{DefId, LocalId, NodeIdx, SubId, Symbol};
use hd_types::{InternPool, Ty};

/// mode: sibling write, same-field write, whole borrow, parameter, capture.
fn fixture(width: usize, depth: usize, mode: u8, stale: bool) -> (Body, Vec<usize>) {
    let pool = InternPool::default();
    let pair = pool.product(pool.list(&[Ty::BOOL, Ty::BOOL]), None);
    let n = NodeIdx::NONE;
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let outer = b.open_block();
    let mut reads = Vec::new();
    for _ in 0..width {
        let flags = if mode == 3 {
            local_flags::PARAM
        } else if stale {
            local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED
        } else {
            0
        };
        let root = b.local(pair, Symbol::NONE, flags, n);
        let truth = b.const_value(Ty::BOOL, 1);
        let falsity = b.const_value(Ty::BOOL, 0);
        let mut scopes = Vec::new();
        for _ in 0..depth {
            scopes.push((b.open_scope(), b.open_block()));
        }
        let fields = b.refs_record(&[falsity, falsity]);
        let mut value = b.emit(Tag::NewTuple, NONE, fields, pair, n);
        while let Some((scope, block)) = scopes.pop() {
            let block = b.close_block(block, Some(value), pair, n);
            value = b.close_scope(scope, block, pair, n);
        }
        if mode == 5 || mode == 6 {
            let other = b.local(pair, Symbol::NONE, 0, n);
            b.set(other, value, n);
            if mode == 6 {
                let changed = b.place(&Place {
                    root: PlaceRoot::Local(other),
                    proj: vec![Proj::Field(1)],
                });
                b.emit(Tag::Store, changed, truth.0, Ty::VOID, n);
            }
            let copy = b.get(other, ReadMode::Copy, pair, n);
            value = b.coerce(crate::ir::Coercion::Identity, NONE, copy, pair, n);
        }
        b.set(root, value, n);
        let sibling = b.place(&Place {
            root: PlaceRoot::Local(root),
            proj: vec![Proj::Field(u32::from(mode == 1))],
        });
        b.emit(Tag::Store, sibling, truth.0, Ty::VOID, n);
        if mode == 2 {
            let whole = b.place(&Place::local(root));
            b.emit(
                Tag::Ref,
                whole,
                ref_word::MUT,
                pool.reference(pair, true, false),
                n,
            );
        }
        if mode == 4 {
            let capture = u32_of(b.body_mut().cap_local.len());
            b.body_mut().cap_local.push(root);
            b.body_mut().cap_mode.push(CaptureMode::Shared);
            b.body_mut()
                .inlined
                .shared
                .push((SubId::from_raw(0), capture));
        }
        let field = b.place(&Place {
            root: PlaceRoot::Local(root),
            proj: vec![Proj::Field(1)],
        });
        reads.push(
            b.emit(Tag::Read, field, ReadMode::Copy as u32, Ty::BOOL, n)
                .0 as usize,
        );
    }
    let outer = b.close_block(outer, None, Ty::VOID, n);
    (
        b.finish(outer, &[])
            .expect("ruled out: all blocks close and every operand is defined before use"),
        reads,
    )
}

fn bits(body: &Body, word: u32) -> Option<u64> {
    if word == NONE || word & crate::ir::Ref::CONST_BIT == 0 {
        return None;
    }
    body.consts
        .get((word & !crate::ir::Ref::CONST_BIT) as usize)
        .map(|(_, bits)| *bits)
}

#[test]
fn constructor_field_survives_disjoint_sibling_mutation() {
    let (body, reads) = fixture(1, 20, 0, false);
    let fields = FieldStores::new(&body);
    assert_eq!(
        fields.reaching(reads[0]).and_then(|word| bits(&body, word)),
        Some(0)
    );
}

#[test]
fn explicit_member_overwrite_never_restores_its_initializer() {
    let (body, reads) = fixture(1, 20, 1, false);
    let fields = FieldStores::new(&body);
    assert_eq!(
        fields.reaching(reads[0]).and_then(|word| bits(&body, word)),
        Some(1)
    );
}

#[test]
fn parameters_actual_captures_and_whole_borrows_stay_unknown() {
    for mode in [2, 3, 4] {
        let (body, reads) = fixture(1, 20, mode, true);
        assert_eq!(
            FieldStores::new(&body).reaching(reads[0]),
            None,
            "mode {mode}"
        );
    }
    for storage in [Storage::Slot, Storage::Cell, Storage::Static] {
        let (mut body, reads) = fixture(1, 20, 0, false);
        body.storage
            .push((SubId::from_raw(0), LocalId::from_raw(0), storage));
        assert_eq!(FieldStores::new(&body).reaching(reads[0]), None);
    }
}

#[test]
fn stale_capture_flags_without_exposure_do_not_hide_constructor_fields() {
    let (body, reads) = fixture(1, 20, 0, true);
    assert_eq!(
        FieldStores::new(&body)
            .reaching(reads[0])
            .and_then(|word| bits(&body, word)),
        Some(0)
    );
}

#[test]
fn constructor_index_cost_is_linear_in_width_and_scope_depth() {
    for (width, depth) in [(100, 0), (1000, 0), (1000, 20), (1, 1000)] {
        let (body, reads) = fixture(width, depth, 0, true);
        let mut work = 0;
        let fields = FieldStores::with_work(&body, &mut || {
            work += 1;
        });
        for read in reads {
            assert_eq!(
                fields.reaching(read).and_then(|word| bits(&body, word)),
                Some(0)
            );
        }
        let size = body.len() + body.local_ty.len() + body.storage.len() + body.cap_local.len();
        assert!(work <= 24 * size, "{width}/{depth}: {work} > {}", 24 * size);
    }
}

#[test]
fn transparent_whole_copies_require_an_unchanged_source() {
    let (body, reads) = fixture(1, 4, 5, false);
    let fields = FieldStores::new(&body);
    assert_eq!(
        fields.reaching(reads[0]).and_then(|w| bits(&body, w)),
        Some(0)
    );
    let (body, reads) = fixture(1, 4, 6, false);
    assert_eq!(FieldStores::new(&body).reaching(reads[0]), None);
}

#[test]
fn independent_roots_keep_field_facts_while_captured_storage_loses_them() -> Result<(), String> {
    let pool = InternPool::default();
    let pair = pool.product(pool.list(&[Ty::BOOL, Ty::BOOL]), None);
    let n = NodeIdx::NONE;
    for width in [1, 1000] {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let outer = b.open_block();
        let make = |b: &mut TirBuilder| {
            let local = b.local(pair, Symbol::NONE, 0, n);
            let yes = b.const_value(Ty::BOOL, 1);
            let no = b.const_value(Ty::BOOL, 0);
            let record = b.refs_record(&[yes, no]);
            let value = b.emit(Tag::NewTuple, NONE, record, pair, n);
            b.set(local, value, n);
            local
        };
        let read = |b: &mut TirBuilder, local| {
            let place = b.place(&Place {
                root: PlaceRoot::Local(local),
                proj: vec![Proj::Field(0)],
            });
            b.emit(Tag::Read, place, ReadMode::Copy as u32, Ty::BOOL, n)
        };
        let parent = make(&mut b);
        let mut private = Vec::new();
        let mut shared = Vec::new();
        for _ in 0..width {
            let captured = make(&mut b);
            let sub = b.open_sub(&[]);
            let inner = b.open_block();
            b.capture(sub, captured);
            let child = make(&mut b);
            shared.push(read(&mut b, captured));
            let item = read(&mut b, child);
            private.push(item);
            let block = b.close_block(inner, Some(item), Ty::BOOL, n);
            b.close_sub(sub, block, Ty::BOOL, n);
            shared.push(read(&mut b, captured));
        }
        private.push(read(&mut b, parent));
        let outer = b.close_block(outer, None, Ty::VOID, n);
        let body = b
            .finish(outer, &vec![CaptureMode::Shared; width])
            .map_err(|err| format!("{err:?}"))?;
        let mut work = 0;
        let fields = FieldStores::with_work(&body, &mut || work += 1);
        for value in private {
            assert_eq!(
                fields
                    .reaching(value.0 as usize)
                    .and_then(|v| bits(&body, v)),
                Some(1)
            );
        }
        for value in shared {
            assert_eq!(fields.field(value.0 as usize), None);
            assert_eq!(fields.reaching(value.0 as usize), None);
        }
        assert!(work <= 24 * (body.len() + body.local_ty.len() + body.cap_local.len()));
    }
    Ok(())
}
