//! What an instance is specialized on (`selfhost/src/mono/value.hd`):
//! omitted defaults that fold to constants, and the marks of its exclusive
//! and promoted copies.

/// A value that can be copied without allocating or repeating an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Value {
    Scalar(u64),
    Variant(u32),
}

/// The parameters an instance with `defaults` takes by value: the mask of
/// a promoted copy's mark, 0 for any other instance.
#[must_use]
pub fn promoted_mask(defaults: &[(u32, Value)]) -> u64 {
    defaults
        .iter()
        .find_map(|&d| match d {
            (p, Value::Scalar(mask)) if p == u32::MAX - 1 => Some(mask),
            _ => None,
        })
        .unwrap_or(0)
}
