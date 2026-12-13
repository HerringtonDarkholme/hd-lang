//! Declaration-fact emptiness folds using the same source proof as mono's
//! argument-context specialization. Fact values still evaluate normally.

use hd_base::{DefId, Hash128, HashMap, StableHasher};
use hd_tir::ir::{Body, Callee, PrimOp, Ref, Tag};
use hd_types::Ty;

use crate::structure_specialize::StructureEnv;

pub trait FactEnv: StructureEnv + hd_mono::facts::SourceEnv {
    fn list_is_empty(&self, def: DefId) -> bool;
}

pub fn specialize_calls(env: &dyn FactEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    if !(0..body.len()).any(|i| matches!(hd_tir::inline::plain_call(body, i), Some(Callee::Item { def, .. }) if env.list_is_empty(def))) {
        return hash;
    }
    let mut origins = hd_mono::facts::Origins::default();
    let mut sources = HashMap::default();
    hd_mono::facts::prepare_sources(&mut origins, &mut sources, env, body);
    let values = origins.analyze(
        env.fact_pool(),
        &env.fact_shapes(false),
        &|ty| env.fact_type_hash(ty),
        body,
        &[],
        &sources,
    );
    let mut dependencies = Vec::new();
    let mut folded = Vec::new();
    for call in 0..body.len() {
        let Some(Callee::Item { def, .. }) = hd_tir::inline::plain_call(body, call) else {
            continue;
        };
        if !env.list_is_empty(def) {
            continue;
        }
        let Some(&receiver) = body.call_args(call).first() else {
            continue;
        };
        let Some(&origin) = values.get(receiver as usize) else {
            continue;
        };
        let Some(empty) = origins.items_empty(origin) else {
            continue;
        };
        // Keep the original receiver/producer instructions in the suite:
        // knowing an answer never permits deleting an initializer or panic.
        let input = hd_tir::ir::u32_of(body.consts.len());
        body.consts.push((Ty::BOOL, u64::from(!empty)));
        let args = body.push_record(&[Ref::konst(input).0]);
        body.tags[call] = Tag::Prim;
        body.data[call] = [PrimOp::Not as u32, args];
        dependencies.push(origins.signature(&[origin]));
        folded.push(hd_tir::ir::u32_of(call));
    }
    if dependencies.is_empty() {
        return hash;
    }
    // A folded call is a call no more: its call-loan rows go with it
    // (invariant 16). `folded` is in instruction order.
    body.loan_slots
        .retain(|r| folded.binary_search(&r.call).is_err());
    let mut key = StableHasher::new("declaration-fact-specialize-v2");
    key.hash(hash);
    for dependency in dependencies {
        key.hash(dependency);
    }
    key.finish()
}
