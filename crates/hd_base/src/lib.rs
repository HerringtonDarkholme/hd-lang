#![deny(unsafe_code)]
//! `hd_base`: the ID newtype macro, `Hash128` and `StableHasher`, `Span`,
//! `Fuel`, `AppendVec`, the little-endian entry codec and the structured
//! "not implemented" error that every skeleton stage returns,
//! `SliceSort`, the workspace's compact slice sort, and `LineIndex`, a
//! text's line and column lookup
//! (`docs/compiler/design-overview.md` §2.1, `docs/compiler/data-structures.md` §3.1, §3.2, §3.9.4).
//! `append` is the workspace's one audited `unsafe` module.

pub mod append;
pub mod bitset;
mod builtin;
pub mod hash;
pub mod json;
pub mod leb;
pub mod limits;
pub mod lines;
pub mod path;
pub mod process;
pub mod scc;
pub mod sharded;
pub mod sort;
pub mod stable;
pub mod stack;
pub mod trace;
pub mod unsupported;
pub mod wire;
pub mod work;

pub use append::{AppendVec, Range32};
pub use builtin::BuiltinOp;
pub use hash::{FixedState, HashMap, HashSet, set_hash_seed};
pub use sort::{SliceSort, btree_map, btree_set};
pub use stable::{StableHash, StableHasher};
pub use unsupported::{Limit, NotImplemented, Stage, StageResult};

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        #[repr(transparent)]
        pub struct $name(u32);

        impl $name {
            pub const NONE: Self = Self(u32::MAX);

            #[must_use]
            pub const fn from_raw(raw: u32) -> Self {
                Self(raw)
            }

            #[must_use]
            pub const fn raw(self) -> u32 {
                self.0
            }

            #[must_use]
            pub const fn get(self) -> Option<Self> {
                if self.0 == u32::MAX { None } else { Some(self) }
            }

            #[must_use]
            pub fn idx(self) -> usize {
                debug_assert!(self.0 != u32::MAX);
                self.0 as usize
            }
        }

        const _: () = assert!(core::mem::size_of::<$name>() == 4);
    };
}

id!(Symbol);
id!(FileId);
id!(TokenIdx);
id!(NodeIdx);
id!(PackageId);
id!(ModuleId);
id!(UnitId);
id!(PathId);
id!(DefId);
id!(InstId);
id!(ProgramId);
id!(InferVar);
id!(LocalId);
id!(SubId);
id!(CaptureId);
id!(LabelId);

/// A build's profile (`cli.profile.*`): what integer overflow and an
/// invalid shift count do. The debug and test profiles are both checked
/// (`types.arith.checked`); the release profile wraps and masks
/// (`types.arith.release`, `types.arith.shift-count.release`). Emitted
/// code depends on it, so it is part of every code and program key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BuildProfile {
    /// The debug and test profiles: overflow and invalid shifts panic.
    #[default]
    Checked,
    /// The release profile: overflow wraps, a shift count is masked.
    Release,
}

impl BuildProfile {
    /// The profile's name in cache keys.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Release => "release",
        }
    }
}

/// The engine a build is tuned for (`crates/hd_opt/DESIGN.md` (optimization pipelines) §1.1). Every target
/// emits standard Wasm that every engine runs; a target only tunes
/// speed. It is not the output format, and its name is in no
/// key: only the pipeline content it selects is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EngineTarget {
    /// V8, as Node runs it: the default engine's target.
    #[default]
    V8,
    /// Wasmtime (Cranelift).
    Wasmtime,
    /// A web browser's engine: the playground and the web compiler.
    Browser,
}

impl EngineTarget {
    /// Every target, for tables that must cover them all.
    pub const ALL: [Self; 3] = [Self::V8, Self::Wasmtime, Self::Browser];
}

/// The Wasm target a build emits (`types.usize.targets`, `cli.target.*`):
/// the address width of the heap, which is the width of `usize`. It is
/// the one data-layout parameter of a build, as rustc's
/// `TargetDataLayout::pointer_size` and LLVM's `DataLayout` pointer size
/// are: the type pool carries it (`InternPool::target`), and every stage
/// that sizes a `usize` or an address reads it there. Its name is in the
/// toolchain key, so no stage's cached output is shared across targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WasmTarget {
    /// 32-bit addresses: a heap of at most 4 GiB (`module.rt.memory.pages.wasm32`).
    #[default]
    Wasm32,
    /// 64-bit addresses, Wasm memory64 (`types.usize.width.wasm64`).
    Wasm64,
}

impl WasmTarget {
    /// Both targets, for tables that must cover them all.
    pub const ALL: [Self; 2] = [Self::Wasm32, Self::Wasm64];

    /// The target's name on the command line and in `hd.toml`
    /// (`cli.target.flag.commands`), and in the toolchain key.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wasm32 => "wasm32",
            Self::Wasm64 => "wasm64",
        }
    }

    /// The target `name` names, or `None` for any other text
    /// (`cli.target.unknown`).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The bytes of an address and of a `usize`: 4 or 8.
    #[must_use]
    pub const fn ptr_bytes(self) -> u8 {
        match self {
            Self::Wasm32 => 4,
            Self::Wasm64 => 8,
        }
    }

    /// The bits of an address and of a `usize`: 32 or 64.
    #[must_use]
    pub const fn ptr_bits(self) -> u8 {
        self.ptr_bytes() * 8
    }

    /// The largest `usize` (`types.usize.behavior`).
    #[must_use]
    pub const fn usize_max(self) -> u64 {
        match self {
            Self::Wasm32 => u32::MAX as u64,
            Self::Wasm64 => u64::MAX,
        }
    }

    /// Whether the heap is a 64-bit memory (Wasm memory64).
    #[must_use]
    pub const fn memory64(self) -> bool {
        matches!(self, Self::Wasm64)
    }
}

/// How much a build optimizes (`crates/hd_opt/DESIGN.md` (optimization pipelines) §3.1): the dev pipeline, or
/// the optimized one that `--release` selects. It is apart from the
/// [`BuildProfile`]: `hd test --release` builds checked and optimized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OptLevel {
    #[default]
    Dev,
    Optimized,
}

impl OptLevel {
    /// Every level, for tables that must cover them all.
    pub const ALL: [Self; 2] = [Self::Dev, Self::Optimized];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub file: FileId,
    pub lo: u32,
    pub hi: u32,
}

const _: () = assert!(core::mem::size_of::<Span>() == 12);

impl Span {
    /// The empty span at the start of this one.
    #[must_use]
    pub fn before(self) -> Span {
        Span {
            hi: self.lo,
            ..self
        }
    }

    /// The empty span at the end of this one.
    #[must_use]
    pub fn after(self) -> Span {
        Span {
            lo: self.hi,
            ..self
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

/// Per-body (or per-goal) work budget (`crates/hd_tir/DESIGN.md` §4.15,
/// `crates/hd_check/DESIGN.md` (trait solver) §7.4). Fuel counts steps, never time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fuel {
    left: u64,
    spent: u64,
}

impl Fuel {
    /// Default per-body budget (§4.15).
    pub const BODY_DEFAULT: u64 = 1 << 24;

    #[must_use]
    pub const fn new(steps: u64) -> Self {
        Self {
            left: steps,
            spent: 0,
        }
    }
    /// Charges `steps`; false once the budget is gone.
    pub fn charge(&mut self, steps: u64) -> bool {
        self.spent = self.spent.saturating_add(steps);
        if steps > self.left {
            self.left = 0;
            false
        } else {
            self.left -= steps;
            true
        }
    }
    #[must_use]
    pub const fn left(self) -> u64 {
        self.left
    }
    #[must_use]
    pub const fn spent(self) -> u64 {
        self.spent
    }
}

#[cfg(test)]
mod tests {
    use super::{DefId, Fuel};

    #[test]
    fn sentinel_is_absent() {
        assert_eq!(DefId::NONE.get(), None);
        assert_eq!(DefId::from_raw(3).get(), Some(DefId::from_raw(3)));
    }

    #[test]
    fn fuel_runs_out() {
        let mut f = Fuel::new(5);
        assert!(f.charge(3));
        assert!(!f.charge(3));
        assert_eq!(f.left(), 0);
        assert_eq!(f.spent(), 6);
    }
}
