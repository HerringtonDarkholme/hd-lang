//! What the request to the emitter written in hd holds of the program's
//! bodies ([`crate::ported`], `selfhost/src/emit`).

use hd_base::{Hash128, InstId};
use hd_mono::{Sub, Target, TargetKind};
use hd_tir::ir::{Body, Tag, local_flags};
use hd_types::Ty;

use crate::Input;

mod bodies;
pub(crate) use bodies::BodyGroups;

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

/// The key of the function that makes the call of adapter `id`, which does
/// not forward ([`forwards`]), and its one `Call`; `b` is its body.
pub(crate) fn call_body(input: &Input<'_>, id: InstId, b: &Body) -> (Hash128, u32) {
    // cost: the same first-match scan, retaining instruction ids.
    // ruled out: collection built this body with one `Call`.
    let at = required(b.tags.iter().position(|&t| t == Tag::Call), "one call");
    let mut k = hd_base::StableHasher::new("linear-adapter-call");
    k.hash(input.collected.table.key[id.idx()]);
    (k.finish(), hd_tir::ir::u32_of(at))
}

/// The call an adapter of `target` forwards to itself; `None` when it needs
/// a call body ([`call_body`]).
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

/// The parameter types of instance `id` as its own body's locals have them,
/// substituted, which is what the callee itself counts by (`count.rs`);
/// `None` for one without a body of its own.
pub(crate) fn params_of(input: &Input<'_>, id: InstId) -> Option<Vec<Ty>> {
    let own = input.collected.table.sub[id.idx()] == Sub::Body(0);
    let b = own.then(|| (input.body)(id)).flatten()?;
    Some(param_locals(b).map(|l| b.local_ty[l.idx()]).collect())
}

/// The parameter locals of the body's own function, in order: those
/// flagged as parameters that belong to no closure.
fn param_locals(b: &Body) -> impl Iterator<Item = hd_base::LocalId> + '_ {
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
