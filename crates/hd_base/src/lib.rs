#![forbid(unsafe_code)]
//! `hd_base`: `Hash128` and `StableHasher`, hash tables of a fixed order, the
//! little-endian entry codec, and `SliceSort`, the workspace's compact slice
//! sort (`docs/compiler/design-overview.md` §2.1,
//! `docs/compiler/data-structures.md` §3.2, §3.9.4).

pub mod hash;
pub mod json;
pub mod leb;
pub mod path;
pub mod process;
pub mod sort;
pub mod stable;
pub mod trace;
pub mod wire;
pub mod work;

pub use hash::{FixedState, HashMap, HashSet, set_hash_seed};
pub use sort::SliceSort;
pub use stable::StableHasher;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hash128(pub u128);

/// The content hash of a byte string: xxh3-128 (`docs/compiler/data-structures.md` §3.2).
#[must_use]
pub fn hash128(bytes: &[u8]) -> Hash128 {
    Hash128(xxhash_rust::xxh3::xxh3_128(bytes))
}
