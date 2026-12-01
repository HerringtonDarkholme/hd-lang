//! `std-simd.from-fn.constant` (docs/future-work/SIMD.md): at decode, a
//! `Simd::from_fn` call whose closure only computes from the lane index
//! becomes a constant vector, in every build. Every other `std.simd`
//! operation stays its `Vector` instruction, which `simd_legalize`
//! (`hd_layout`) gives the target's shape. Cost: one item lookup per body
//! without `std.simd`; else one tag scan.

use hd_base::{DefId, Hash128, StableHasher};
use hd_intern::PathKind;
use hd_tir::ir::{Body, Callee, Ref, Tag, VecOp};
use hd_types::TyData;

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
        let mut changed = false;
        for i in 0..body.len() {
            changed |= body.tags[i] == Tag::Call && from_fn_lanes(self, body, i, from_fn);
        }
        if !changed {
            return hash;
        }
        let mut digest = StableHasher::new("simd-from-fn-v1");
        digest.hash(hash);
        digest.hash(names.path_hash(from_fn));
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
    let pool = &run.pool;
    let (Some(Callee::Item { def, .. }), TyData::Adt(_, args)) = (
        Callee::from_words(body.record(body.data[i][0])),
        pool.get(body.ty[i]),
    ) else {
        return false;
    };
    let (&[lane, count], Some(&c)) = (pool.list_items(args), body.record(body.data[i][1]).first())
    else {
        return false;
    };
    let (Some(p), TyData::Const(hd_types::ConstValue::Int { bits: n, .. })) =
        (hd_mono::scalar::primitive(lane), pool.get(count))
    else {
        return false;
    };
    let closure = c & Ref::CONST_BIT == 0
        && body.tags[c as usize] == Tag::Closure
        && body.record(body.data[c as usize][1]).get(1) == Some(&0);
    if def != from_fn || !p.is_integer() || !closure {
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
    let at = crate::u32_of(body.consts.len());
    body.consts
        .extend(lanes.into_iter().map(|bits| (lane, bits)));
    let refs: Vec<u32> = (at..crate::u32_of(body.consts.len()))
        .map(|k| k | Ref::CONST_BIT)
        .collect();
    body.data[i] = [VecOp::Const as u32, body.push_record(&refs)];
    body.tags[i] = Tag::Vector;
    true
}
