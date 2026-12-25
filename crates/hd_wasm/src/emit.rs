//! What the request to the emitter written in hd holds of the program
//! ([`crate::ported`], `selfhost/src/emit`), and what the link itself reads
//! of it: which parameters pass by address, a call's argument types, the
//! keys of a row, the loans a link leaves out, and the vtables' slots.

use hd_base::{DefId, Hash128, HashMap, InstId};
use hd_mono::{Sub, Target, TargetKind, subst};
use hd_tir::ir::{Body, Tag, local_flags};
use hd_types::{AdtId, Ty, TyData, TyList};

use crate::Input;
use crate::module::Module;

mod bodies;
pub(crate) mod borrow;
pub(crate) use bodies::BodyGroups;
pub(crate) use indirect::prepare as prepare_indirect;
mod loan_facts;
pub(crate) use borrow::lent_receiver_reads;
pub(crate) use hd_tir::own::pointer::LoanSite;
pub(crate) use hd_tir::own::pointer::global_root;
pub(crate) mod ctx;
pub(crate) use ctx::ctx_lookup;
pub(crate) use ctx::key_id;
pub(crate) use ctx::slot_ctx;
pub(crate) mod dyn_value;
pub(crate) use dyn_value::slot_call;
mod excl;
pub(crate) use excl::collect_loans;
mod indirect;
pub(crate) use indirect::Params as IndirectParams;
mod promote;
pub use promote::{Settle, Settled, settled};
pub(crate) mod susp;

/// Read a fact guaranteed by the named checked/collected producer.
/// Typed accessors keep the producer proof beside the lookup; sharing this
/// failure avoids a separate impossible branch at every consumer.
#[track_caller]
pub(crate) fn required<T>(value: Option<T>, producer: &str) -> T {
    match value {
        Some(value) => value,
        // ruled out: each typed accessor establishes its checker, collection
        // or ownership producer before requesting the mandatory fact.
        None => unreachable!("{producer}"),
    }
}

/// The ownership boundary of body `b` of `item`, which no link pass
/// settled: a generated body's.
fn boundary_of(
    input: &Input<'_>,
    b: &Body,
    targets: &HashMap<u32, Target>,
    item: DefId,
    cold: bool,
    lends: u64,
) -> std::sync::Arc<hd_tir::own::boundary::Boundary> {
    let inputs = promote::boundary_inputs(input, b, targets, item, cold, lends);
    let topo = hd_tir::ir::Topology::new(b);
    let work = &mut crate::work::loan_queries;
    let mut boundary = hd_tir::own::boundary::plan(b, &topo, input.own_cx, &inputs, work);
    promote::short_loans(input, b, &topo, &mut boundary);
    std::sync::Arc::new(boundary)
}

/// The call body of an adapter that does not forward ([`forwards`]).
pub(crate) struct CallBody {
    /// Its key.
    pub key: Hash128,
    /// Its one `Call`.
    pub at: u32,
    /// The item's result, and the suspension the function gives instead
    /// for a suspending item: the item's call is its cold constructor,
    /// whose frame the function returns (`fn.ref.suspending`).
    pub ret: Ty,
    pub cold: Option<Ty>,
}

impl CallBody {
    /// Adapter `id`'s, whose body is `b`.
    pub(crate) fn of(input: &Input<'_>, id: InstId, b: &Body) -> Self {
        let t = &input.collected.table;
        let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
        let (pool, env) = (input.pool, input.env);
        let ret = subst(pool, env, item, args, env.ret(item).unwrap_or(Ty::VOID));
        let cold = env.suspends(item).then(|| {
            pool.intern_ty(&TyData::Adt(
                AdtId::Declared(env.suspend_def()),
                pool.list(&[ret]),
            ))
        });
        // cost: the same first-match scan, retaining instruction ids.
        let at = (0u32..=u32::MAX)
            .zip(&b.tags)
            .find_map(|(i, &t)| (t == Tag::Call).then_some(i))
            // ruled out: collection built this body with one `Call`.
            .expect("one call");
        let mut k = hd_base::StableHasher::new("linear-adapter-call");
        k.hash(t.key[id.idx()]);
        Self {
            key: k.finish(),
            at,
            ret,
            cold,
        }
    }

    /// Its ownership boundary, whose one call reaches `target`.
    pub(crate) fn boundary(
        &self,
        input: &Input<'_>,
        id: InstId,
        b: &Body,
        target: Target,
    ) -> std::sync::Arc<hd_tir::own::boundary::Boundary> {
        let calls = HashMap::from_iter([(self.at, target)]);
        let item = input.collected.table.item[id.idx()];
        boundary_of(input, b, &calls, item, self.cold.is_some(), 0)
    }
}

/// The call an adapter of `target` forwards to itself; `None` when it needs
/// a call body ([`CallBody`]).
pub(crate) fn forwards<'t>(
    input: &Input<'_>,
    target: &'t Target,
) -> Option<&'t hd_mono::CallTarget> {
    match target {
        Target::Call(ct)
            if ct.kind == TargetKind::Instance && !input.env.transfer_adapter(ct.item, ct.args) =>
        {
            Some(ct)
        }
        _ => None,
    }
}

/// The parameter types of instance `key` of `item` at `args`, as its own
/// body's parameter locals have them ([`param_locals`]), substituted: what
/// the callee itself counts by (`count.rs`). An instance without a body of
/// its own has its item's declared parameters.
pub(crate) fn callee_params(
    input: &Input<'_>,
    m: &Module,
    key: hd_base::Hash128,
    item: DefId,
    args: TyList,
) -> Vec<Ty> {
    params_of(input, m.inst(key), item, args)
}

/// [`callee_params`] of the callee whose instance is `inst`, if any.
pub(crate) fn params_of(
    input: &Input<'_>,
    inst: Option<hd_base::InstId>,
    item: DefId,
    args: TyList,
) -> Vec<Ty> {
    let (pool, env) = (input.pool, input.env);
    let t = &input.collected.table;
    if let Some(id) = inst
        && t.sub[id.idx()] == Sub::Body(0)
        && let Some(b) = (input.body)(id)
    {
        return param_locals(b)
            .into_iter()
            .map(|l| b.local_ty[l.idx()])
            .collect();
    }
    env.params(item)
        .unwrap_or_default()
        .into_iter()
        .map(|p| subst(pool, env, item, args, p))
        .collect()
}

/// The parameter locals of the body's own function, in order: those
/// flagged as parameters that belong to no closure.
pub(super) fn param_local_ids(b: &Body) -> impl Iterator<Item = hd_base::LocalId> + '_ {
    let mut in_sub = vec![false; b.local_ty.len()];
    for sub in 1..b.sub_params.len() {
        for &l in b.sub_param_locals(sub) {
            if let Some(x) = in_sub.get_mut(l as usize) {
                *x = true;
            }
        }
    }
    // cost: retain IDs in the existing linear local-column scan.
    // TIR already numbers every local in this u32 domain.
    (0..=u32::MAX)
        .map(hd_base::LocalId::from_raw)
        .take(b.local_ty.len())
        .filter(move |l| b.local_flags[l.idx()] & local_flags::PARAM != 0 && !in_sub[l.idx()])
}

pub(super) fn param_locals(b: &Body) -> Vec<hd_base::LocalId> {
    param_local_ids(b).collect()
}

/// The low Wasm32 word of a constant's stored bits.
#[must_use]
pub fn low_u32(bits: u64) -> u32 {
    let [a, b, c, d, ..] = bits.to_le_bytes();
    u32::from_le_bytes([a, b, c, d])
}
