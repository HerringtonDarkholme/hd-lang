//! `std-simd.from-fn.constant` and `std-simd.from-list.constant`
//! (docs/compiler/lowering-catalog.md, SIMD): at decode, a `Simd::from_fn` call whose
//! closure only computes from the lane index, and a `Simd::from_list` call
//! of a list literal of build-time constants, become a constant vector, in
//! every build. Every other `std.simd` operation stays its `Vector`
//! instruction, which `simd_legalize` (`hd_layout`) gives the target's
//! shape. Cost: one item lookup per body without `std.simd`; else one tag
//! scan, and for a body with a `from_list` call one constant walk.
//! A release build folds what inlining makes known later
//! (`hd_mono::defaults::fold`).

use hd_base::DefId;
use hd_tir::ir::{Body, Callee, Place, PlaceRoot, Ref, Tag, Topology, VecOp, ref_word};
use hd_types::{InternPool, Ty, TyData};

/// Return whether a constructor folded, so the caller can key the body.
#[must_use]
pub fn fold(
    pool: &InternPool,
    body: &mut Body,
    from_fn: DefId,
    from_list: DefId,
    push: DefId,
    with_capacity: DefId,
) -> bool {
    let mut changed = false;
    let mut index = None;
    for i in 0..body.len() {
        if body.tags[i] != Tag::Call {
            continue;
        }
        let Some(Callee::Item { def, .. }) = body.callee(i) else {
            continue;
        };
        if def != from_fn && def != from_list {
            continue;
        }
        let Some((lane, n, arg)) = vector_call(pool, body, i) else {
            continue;
        };
        let lanes = if def == from_fn {
            from_fn_lanes(body, lane, n, arg, pool.target())
        } else {
            from_list_lanes(
                body,
                lane,
                n,
                arg,
                (push, with_capacity),
                &mut index,
                pool.target(),
            )
        };
        if let Some(lanes) = lanes {
            constant_vector(body, i, lane, lanes);
            changed = true;
        }
    }
    changed
}

/// Evaluate a capture-free integer closure at each index. Cost: one
/// extraction, then O(closure size) per lane, at most 64 lanes.
fn from_fn_lanes(
    body: &Body,
    lane: Ty,
    n: u64,
    c: u32,
    t: hd_base::WasmTarget,
) -> Option<Vec<u64>> {
    let p = hd_mono::scalar::primitive(lane)?;
    let closure = c & Ref::CONST_BIT == 0
        && body.tags[c as usize] == Tag::Closure
        && body.record(body.data[c as usize][1]).get(1) == Some(&0);
    if !p.is_integer() || !closure {
        return None;
    }
    // The closure alone, whose only effects are its operators' panics.
    let closure =
        hd_tir::inline::function_body(body, body.data[c as usize][0] as usize, usize::MAX)?;
    let computes = (closure.tags.iter()).all(|t| {
        matches!(
            t,
            Tag::Read | Tag::Prim | Tag::Coerce | Tag::Block | Tag::If | Tag::And | Tag::Or
        )
    });
    if !computes {
        return None;
    }
    let param = (closure.local_flags.iter()).position(|f| f & hd_tir::ir::local_flags::PARAM != 0);
    (0..n)
        .map(|k| hd_mono::defaults::result_given(&closure, param?, k, t))
        .collect()
}

fn vector_call(pool: &InternPool, body: &Body, i: usize) -> Option<(Ty, u64, u32)> {
    let TyData::Adt(_, args) = pool.get(body.ty[i]) else {
        return None;
    };
    let (&[lane, count], Some(&arg)) =
        (pool.list_items(args), body.record(body.data[i][1]).first())
    else {
        return None;
    };
    let TyData::Const(hd_types::ConstValue::Int { bits: n, .. }) = pool.get(count) else {
        return None;
    };
    Some((lane, n, arg))
}

/// What [`from_list_lanes`] reads of a body, made once for the body's
/// first `from_list` call: each value's known constant
/// (`hd_mono::defaults::known_scalars`) and its use count, each local's
/// `Ref`, `Read` and `Store` instructions, each `literal_push` call by its
/// receiver, and the block structure.
struct ListIndex {
    known: Vec<Option<u64>>,
    uses: Vec<u32>,
    places: Vec<Vec<u32>>,
    pushes: hd_base::HashMap<u32, u32>,
    topo: Topology,
}

impl ListIndex {
    fn new(body: &Body, push: DefId, t: hd_base::WasmTarget) -> Self {
        let values = |w| matches!(w, hd_tir::ir::Word::Value(_));
        let uses = hd_tir::ir::use_counts(body, 0..body.len(), values, |_| {});
        let mut places = vec![Vec::new(); body.local_ty.len()];
        let mut pushes = hd_base::HashMap::default();
        for x in 0..body.len() {
            let tag = body.tags[x];
            if matches!(tag, Tag::Ref | Tag::Read | Tag::Store)
                && let Some(Place {
                    root: PlaceRoot::Local(l),
                    ..
                }) = body.decode_place(body.data[x][0])
            {
                places[l.idx()].push(hd_tir::ir::u32_of(x));
            } else if tag == Tag::Call
                && is_method(body, x, push)
                && let Some(&receiver) = body.call_args(x).first()
            {
                pushes.insert(receiver, hd_tir::ir::u32_of(x));
            }
        }
        Self {
            known: hd_mono::defaults::known_scalars(body, t),
            uses,
            places,
            pushes,
            topo: Topology::new(body),
        }
    }
}

/// Whether instruction `x` calls trait method `method`.
fn is_method(body: &Body, x: usize, method: DefId) -> bool {
    matches!(body.callee(x), Some(Callee::TraitMethod { method: m, .. }) if m == method)
}

/// The literal `list` builds through the list literal protocol
/// (`expr.list.builder`) when nothing else touches its builder: a local
/// whose one store is a `literal_with_capacity` call, then one
/// `literal_push` per item through `&mut` of the whole local, all in the
/// store's block, then `list`, the one read of the local. Its items in
/// order, and the instructions that build it.
fn literal_items(
    body: &Body,
    index: &ListIndex,
    list: u32,
    start: DefId,
) -> Option<(Vec<u32>, Vec<u32>)> {
    let whole_local = |x: u32| match body.decode_place(body.data[x as usize][0]) {
        Some(Place {
            root: PlaceRoot::Local(l),
            proj,
        }) if proj.is_empty() => Some(l.idx()),
        _ => None,
    };
    if list & Ref::CONST_BIT != 0 || body.tags[list as usize] != Tag::Read {
        return None;
    }
    let l = whole_local(list)?;
    let blk = index.topo.blk[list as usize];
    let (mut store, mut items, mut built) = (None, Vec::new(), vec![list]);
    for &x in &index.places[l] {
        let at = x as usize;
        if index.topo.blk[at] != blk || whole_local(x) != Some(l) {
            return None;
        }
        match body.tags[at] {
            Tag::Read if x == list => {}
            Tag::Store if store.is_none() && x < list => {
                let value = body.data[at][1];
                let called = value & Ref::CONST_BIT == 0
                    && body.tags[value as usize] == Tag::Call
                    && is_method(body, value as usize, start);
                if !called || !items.is_empty() {
                    return None;
                }
                store = Some(x);
                built.extend([x, value]);
            }
            Tag::Ref if store.is_some() && x < list && body.data[at][1] & ref_word::MUT != 0 => {
                let call = *index.pushes.get(&x)?;
                let &[receiver, item] = body.call_args(call as usize) else {
                    return None;
                };
                if receiver != x || index.topo.blk[call as usize] != blk || call > list {
                    return None;
                }
                items.push(item);
                built.extend([x, call]);
            }
            _ => return None,
        }
    }
    store.map(|_| (items, built))
}

/// Consume a single-use list literal only after proving all its lanes
/// constant. Float lanes retain their bits. Cost: O(N) after indexing.
fn from_list_lanes(
    body: &mut Body,
    lane: Ty,
    n: u64,
    list: u32,
    (push, with_capacity): (DefId, DefId),
    index: &mut Option<ListIndex>,
    t: hd_base::WasmTarget,
) -> Option<Vec<u64>> {
    hd_mono::scalar::primitive(lane)?;
    let index = index.get_or_insert_with(|| ListIndex::new(body, push, t));
    let (items, built) = literal_items(body, index, list, with_capacity)?;
    if items.len() as u64 != n || index.uses[list as usize] != 1 {
        return None;
    }
    let lanes = items
        .iter()
        .map(|&w| match Ref(w).as_inst() {
            None => body.consts.get((w & !Ref::CONST_BIT) as usize).map(|c| c.1),
            Some(at) => index.known.get(at.0 as usize).copied().flatten(),
        })
        .collect::<Option<_>>()?;
    // The literal's only reader is this call: it makes no list now.
    let empty = body.push_record(&[]);
    for x in built {
        body.tags[x as usize] = Tag::Block;
        body.data[x as usize] = [empty, hd_tir::ir::NONE];
        body.ty[x as usize] = Ty::VOID;
    }
    Some(lanes)
}

/// Call `i` as the `Vector` `Const` of `lanes`, each of type `lane`.
fn constant_vector(body: &mut Body, i: usize, lane: Ty, lanes: Vec<u64>) {
    let at = hd_tir::ir::u32_of(body.consts.len());
    body.consts
        .extend(lanes.into_iter().map(|bits| (lane, bits)));
    let refs: Vec<u32> = (at..hd_tir::ir::u32_of(body.consts.len()))
        .map(|k| k | Ref::CONST_BIT)
        .collect();
    body.data[i] = [VecOp::Const as u32, body.push_record(&refs)];
    body.tags[i] = Tag::Vector;
}
