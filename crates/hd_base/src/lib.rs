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

/// The Wasm target a build emits (`types.usize.targets`):
/// the address width of the heap, which is the width of `usize`. It is
/// the one data-layout parameter of a build, as rustc's
/// `TargetDataLayout::pointer_size` and LLVM's `DataLayout` pointer size
/// are: a run holds it, and every stage
/// that sizes a `usize` or an address reads it there. Its name is in the
/// toolchain key of each stage that lays out values, so these share no entry
/// across targets (`hd_driver::Toolchains`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WasmTarget {
    /// 32-bit addresses: a heap of at most 4 GiB (`module.rt.memory.pages.wasm32`).
    #[default]
    Wasm32,
    /// 64-bit addresses, Wasm memory64 (`types.usize.width.wasm64`).
    Wasm64,
    /// 64-bit direct OS pointers on `hd_engine` (no Wasm linear memory).
    Native,
}

impl WasmTarget {
    /// The target's name, as `types.usize.targets` spells it, and in the
    /// toolchain key.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wasm32 => "wasm32",
            Self::Wasm64 => "wasm64",
            Self::Native => "native",
        }
    }

    /// The target that `byte` of a request names (`target_byte` of
    /// `selfhost/src/driver/request.hd`).
    #[must_use]
    pub const fn of_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Wasm32),
            1 => Some(Self::Wasm64),
            2 => Some(Self::Native),
            _ => None,
        }
    }

    /// The byte that [`WasmTarget::of_byte`] reads.
    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::Wasm32 => 0,
            Self::Wasm64 => 1,
            Self::Native => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hash128(pub u128);

/// The content hash of a byte string: xxh3-128 (`docs/compiler/data-structures.md` §3.2).
#[must_use]
pub fn hash128(bytes: &[u8]) -> Hash128 {
    Hash128(xxhash_rust::xxh3::xxh3_128(bytes))
}
