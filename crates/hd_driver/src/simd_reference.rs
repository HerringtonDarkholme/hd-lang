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

use hd_base::{DefId, Hash128, StableHasher};
use hd_intern::PathKind;
use hd_tir::ir::{Body, Callee, Ref, Tag, VecOp};
use hd_types::{Ty, TyData};

use crate::{ProgramItems, Run};

impl Run<'_> {
    pub(super) fn simd_reference_calls(
        &self,
        body: &mut Body,
        hash: Hash128,
        items: Option<&ProgramItems>,
    ) -> Hash128 {
        let names = self.names();
        if items.is_none_or(|items| items.get(names.known.simd).is_none()) {
            return hash;
        }
        let module = hd_resolve::known::SIMD_MODULE;
        let owner = names.member(
            DefId::from_raw(names.module(module).raw()),
            PathKind::Impl,
            "impl[T < Lane, N < const usize] Simd[T, N]",
        );
        let from_fn = names.member(owner, PathKind::Member, "from_fn");
        let from_list = names.member(owner, PathKind::Member, "from_list");
        let mut changed = false;
        let mut known = None;
        for i in 0..body.len() {
            changed |= body.tags[i] == Tag::Call
                && (from_fn_lanes(self, body, i, from_fn)
                    || from_list_lanes(self, body, i, from_list, &mut known));
        }
        if !changed {
            return hash;
        }
        let mut digest = StableHasher::new("simd-from-fn-v1");
        digest.hash(hash);
        digest.hash(names.path_hash(from_fn));
        digest.hash(names.path_hash(from_list));
        digest.finish()
    }
}

/// `std-simd.from-fn.constant`: call `i` of `Simd::from_fn` at a known
/// integer lane type and count, whose argument is a closure literal that
/// captures nothing and only computes, becomes the constant vector of its
/// lanes, in every build. Each lane is the closure's value at its index,
/// by the defaults fold's constant propagation (`hd_mono::defaults`); a
/// lane it cannot know, or that would panic in a debug build, leaves the
/// call. Cost: one copy of the closure, O(the body), then O(the closure)
/// per lane, at most 64 lanes.
fn from_fn_lanes(run: &Run<'_>, body: &mut Body, i: usize, from_fn: DefId) -> bool {
    let Some((lane, n, c)) = vector_call(run, body, i, from_fn) else {
        return false;
    };
    let Some(p) = hd_mono::scalar::primitive(lane) else {
        return false;
    };
    let closure = c & Ref::CONST_BIT == 0
        && body.tags[c as usize] == Tag::Closure
        && body.record(body.data[c as usize][1]).get(1) == Some(&0);
    if !p.is_integer() || !closure {
        return false;
    }
    // The closure alone, whose only effects are its operators' panics.
    let Some(closure) =
        hd_tir::inline::function_body(body, body.data[c as usize][0] as usize, usize::MAX)
    else {
        return false;
    };
    let computes = (closure.tags.iter()).all(|t| {
        matches!(
            t,
            Tag::Read | Tag::Prim | Tag::Coerce | Tag::Block | Tag::If | Tag::And | Tag::Or
        )
    });
    let param = (closure.local_flags.iter()).position(|f| f & hd_tir::ir::local_flags::PARAM != 0);
    let lanes: Option<Vec<u64>> = (0..n)
        .map(|k| hd_mono::defaults::result_given(&closure, param?, k))
        .collect();
    let Some(lanes) = lanes.filter(|_| computes) else {
        return false;
    };
    constant_vector(body, i, lane, lanes);
    true
}

/// Call `i`'s lane type and count when it calls `def` with a known
/// `Simd[T, N]` result, and its first argument.
fn vector_call(run: &Run<'_>, body: &Body, i: usize, def: DefId) -> Option<(Ty, u64, u32)> {
    let pool = &run.pool;
    let (Some(Callee::Item { def: called, .. }), TyData::Adt(_, args)) = (
        Callee::from_words(body.record(body.data[i][0])),
        pool.get(body.ty[i]),
    ) else {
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
    (called == def).then_some((lane, n, arg))
}

/// `std-simd.from-list.constant`: call `i` of `Simd::from_list` whose
/// argument is a list literal of `N` lanes, each a constant or a value
/// the body's constant walk knows (`hd_mono::defaults::known_scalars`,
/// made once per body into `known` with each value's use count), becomes
/// the constant vector of its lanes, in every build, and the literal,
/// which nothing else reads, makes no list. A float lane keeps its literal's bits. Any other
/// argument leaves the checked constructor. Cost: O(N) per call after
/// the one walk.
fn from_list_lanes(
    run: &Run<'_>,
    body: &mut Body,
    i: usize,
    from_list: DefId,
    known: &mut Option<(Vec<Option<u64>>, Vec<u32>)>,
) -> bool {
    let Some((lane, n, list)) = vector_call(run, body, i, from_list) else {
        return false;
    };
    let literal = list & Ref::CONST_BIT == 0
        && body.tags[list as usize] == Tag::NewList
        && body.data[list as usize][0] == hd_tir::ir::NONE;
    if !literal || hd_mono::scalar::primitive(lane).is_none() {
        return false;
    }
    let items = body.record(body.data[list as usize][1]);
    if items.len() as u64 != n {
        return false;
    }
    let (known, uses) = known.get_or_insert_with(|| {
        let mut uses = vec![0u32; body.len()];
        for x in 0..body.len() {
            hd_tir::ir::slots(body, x, |_, v, w| {
                if matches!(w, hd_tir::ir::Word::Value(_)) && v & Ref::CONST_BIT == 0 {
                    uses[v as usize] += 1;
                }
            });
        }
        (hd_mono::defaults::known_scalars(body), uses)
    });
    if uses[list as usize] != 1 {
        return false;
    }
    let lanes: Option<Vec<u64>> = items
        .iter()
        .map(|&w| match Ref(w).as_inst() {
            None => body.consts.get((w & !Ref::CONST_BIT) as usize).map(|c| c.1),
            Some(at) => known.get(at.0 as usize).copied().flatten(),
        })
        .collect();
    let Some(lanes) = lanes else {
        return false;
    };
    // The literal's only reader is this call: it makes no list now.
    let empty = body.push_record(&[]);
    body.tags[list as usize] = Tag::Block;
    body.data[list as usize] = [empty, hd_tir::ir::NONE];
    body.ty[list as usize] = Ty::VOID;
    constant_vector(body, i, lane, lanes);
    true
}

/// Call `i` as the `Vector` `Const` of `lanes`, each of type `lane`.
fn constant_vector(body: &mut Body, i: usize, lane: Ty, lanes: Vec<u64>) {
    let at = crate::u32_of(body.consts.len());
    body.consts
        .extend(lanes.into_iter().map(|bits| (lane, bits)));
    let refs: Vec<u32> = (at..crate::u32_of(body.consts.len()))
        .map(|k| k | Ref::CONST_BIT)
        .collect();
    body.data[i] = [VecOp::Const as u32, body.push_record(&refs)];
    body.tags[i] = Tag::Vector;
}
