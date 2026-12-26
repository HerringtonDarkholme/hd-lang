//! What the request to the emitter written in hd holds of the program's
//! bodies ([`crate::ported`], `selfhost/src/emit`).

use hd_tir::ir::{Body, Tag, local_flags};
use hd_types::Ty;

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

/// The one `Call` of `b`, the body that collection made for an adapter.
pub(crate) fn one_call(b: &Body) -> u32 {
    // cost: the same first-match scan, retaining instruction ids.
    // ruled out: collection built this body with one `Call`.
    let at = required(b.tags.iter().position(|&t| t == Tag::Call), "one call");
    hd_tir::ir::u32_of(at)
}

/// The parameter types of body `b`'s own function as its locals have them,
/// substituted, which is what the callee itself counts by.
pub(crate) fn params_of(b: &Body) -> Vec<Ty> {
    param_locals(b).map(|l| b.local_ty[l.idx()]).collect()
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
