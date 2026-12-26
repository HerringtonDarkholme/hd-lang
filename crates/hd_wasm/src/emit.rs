//! What the request to the emitter written in hd holds of the program's
//! bodies ([`crate::ported`], `selfhost/src/emit`).

use hd_base::{Hash128, InstId};
use hd_mono::Sub;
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

/// The key of the function that makes the one call of adapter `id`, which has
/// a body of its own.
pub(crate) fn call_key(input: &Input<'_>, id: InstId) -> Hash128 {
    let mut k = hd_base::StableHasher::new("linear-adapter-call");
    k.hash(input.collected.table.key[id.idx()]);
    k.finish()
}

/// The parameter types of instance `id` as its own body's locals have them,
/// substituted, which is what the callee itself counts by;
/// `None` for one without a body of its own.
pub(crate) fn params_of(input: &Input<'_>, id: InstId) -> Option<Vec<Ty>> {
    let own = input.collected.table.sub[id.idx()] == Sub::Body(0);
    let b = own.then(|| (input.body)(id)).flatten()?;
    Some(b.params().map(|(_, ty)| ty).collect())
}
