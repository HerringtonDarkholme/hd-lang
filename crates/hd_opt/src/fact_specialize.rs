//! Declaration-fact folds using the same source proof as mono's
//! argument-context specialization. Fact values still evaluate normally.

use hd_base::{DefId, Hash128, HashMap, StableHasher};
use hd_tir::ir::{Body, Callee, PrimOp, Ref, Tag};
use hd_types::Ty;

use crate::structure_specialize::StructureEnv;

pub trait FactEnv: StructureEnv + hd_mono::facts::SourceEnv {
    fn reads_fact(&self, def: DefId) -> bool;
    fn list_is_empty(&self, def: DefId) -> bool;
}

pub fn specialize_calls(env: &dyn FactEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let mut lookup = false;
    let mut emptiness = false;
    for i in 0..body.len() {
        if let Some(Callee::Item { def, .. }) = hd_tir::inline::plain_call(body, i) {
            lookup |= env.reads_fact(def);
            emptiness |= env.list_is_empty(def);
        }
    }
    if !lookup && !emptiness {
        return hash;
    }
    let mut origins = hd_mono::facts::Origins::for_local_folding();
    let mut sources = HashMap::default();
    hd_mono::facts::prepare_sources(&mut origins, &mut sources, env, body);
    // Keep type-level and effectful factories on the ordinary lookup
    // path. Even a negative answer must trigger the first read. Filter
    // after preparation: a handle's proof includes its nested facts.
    if lookup {
        sources.retain(|&(def, args), origin| {
            origins.contains_facts(*origin)
                && matches!(env.inert_handle(def, args), Some((true, _)))
        });
        lookup = !sources.is_empty();
        if !lookup && !emptiness {
            return hash;
        }
    }
    let values = origins.analyze(
        env.fact_pool(),
        &env.fact_shapes(false),
        &|ty| env.fact_type_hash(ty),
        body,
        &[],
        &sources,
    );
    let mut dependencies = Vec::new();
    let mut folded = vec![false; body.len()];
    // cost: two linear walks of the operands. Bound total new constant
    // words by the caller's row count: repeated reads of a wide record
    // cannot multiply that width by the number of callers' lookups.
    let mut room = body.len();
    let mut erased = vec![false; body.len()];
    let mut uses = vec![0usize; if lookup { body.len() } else { 0 }];
    let mut operands = Vec::new();
    for i in 0..uses.len() {
        hd_tir::own::operands(body, i, &mut operands);
        for op in &operands {
            if let Some(count) = uses.get_mut(op.value as usize) {
                *count += 1;
            }
        }
    }
    for call in 0..body.len() {
        let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(body, call) else {
            continue;
        };

        let Some(&receiver) = body.call_args(call).first() else {
            continue;
        };
        let Some(&origin) = values.get(receiver as usize) else {
            continue;
        };
        if lookup && env.reads_fact(def) {
            let Some(&want) = env.fact_pool().list_items(targs).last() else {
                continue;
            };
            let at = receiver as usize;
            if uses[at] != 1
                || body.tags[at] != Tag::Ref
                || body.data[at][1] != hd_tir::ir::ref_word::LOCAL
            {
                continue;
            }
            let identity = origins.type_identity(&|ty| env.fact_type_hash(ty), want);
            let Some(slot) = origins.find(origin, identity) else {
                continue;
            };
            // A sole-use shared borrow and its call give us two rows
            // for the literal and Some. Keep the factory in place:
            // only inert_handle may later prove its effects removable.
            if let Some(slot) = slot {
                let Some(fields) = origins.literal_fields(origin, slot, want) else {
                    continue;
                };
                let Some(left) = room.checked_sub(fields.len()) else {
                    continue;
                };
                room = left;
                let mut args = Vec::with_capacity(fields.len());
                for &field in fields {
                    args.push(Ref::konst(hd_tir::ir::u32_of(body.consts.len())).0);
                    body.consts.push(field);
                }
                let rec = body.push_record(&args);
                body.tags[at] = Tag::NewStruct;
                body.data[at] = [hd_tir::ir::NONE, rec];
                body.ty[at] = want;
                let payload = body.push_record(&[receiver]);
                body.data[call] = [1, payload];
            } else {
                let empty = body.push_record(&[]);
                body.tags[at] = Tag::Block;
                body.data[at] = [empty, hd_tir::ir::NONE];
                body.ty[at] = Ty::VOID;
                body.data[call] = [0, empty];
            }
            body.tags[call] = Tag::NewVariant;
            erased[at] = true;
            folded[call] = true;
            dependencies.push(origins.signature(&[origin]));
            continue;
        }
        if !env.list_is_empty(def) {
            continue;
        }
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
        folded[call] = true;
    }
    if dependencies.is_empty() {
        return hash;
    }
    // LoanBegin names its reference, LoanClose its earlier LoanBegin.
    // Forward order removes both without disturbing any other loan.
    if erased.contains(&true) {
        let empty = body.push_record(&[]);
        for i in 0..body.len() {
            if matches!(body.tags[i], Tag::LoanBegin | Tag::LoanClose)
                && erased[body.data[i][0] as usize]
            {
                erased[i] = true;
                body.tags[i] = Tag::Block;
                body.data[i] = [empty, hd_tir::ir::NONE];
                body.ty[i] = Ty::VOID;
            }
        }
    }
    // A folded call is a call no more: its call-loan rows go with it
    // (invariant 16).
    body.loan_slots.retain(|r| !folded[r.call as usize]);
    let mut key = StableHasher::new("declaration-fact-specialize-v3");
    key.hash(hash);
    for dependency in dependencies {
        key.hash(dependency);
    }
    key.finish()
}
