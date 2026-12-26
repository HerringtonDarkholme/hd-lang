//! What the request to the emitter written in hd holds of the program's
//! bodies ([`crate::ported`], `selfhost/src/emit`).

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
