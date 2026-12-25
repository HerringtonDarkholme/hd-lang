//! What a host leaf's call takes and gives (`crates/hd_wasm/DESIGN.md`
//! §23.21), and the frame storage a suspending body asks for. The task
//! runtime itself is `selfhost/src/emit/rt/task.hd`.

use crate::boundary::LTy;
use crate::module::Val;

/// A host method's argument (`crates/hd_run_wasmtime/DESIGN.md` §17.4,
/// "Arguments").
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HostArg {
    /// A string, the method's only argument: its bytes cross in the
    /// exchange buffer and its length is the parameter.
    Str,
    /// A scalar, a Wasm parameter of the import.
    Scalar(Val),
    /// A Wasm64 `usize` whose row states an `i32`: the import takes it
    /// wrapped, as the host ABI's scalars stay 32 bits.
    Usize,
    /// A structured value, encoded in the exchange buffer after the ones
    /// before it (`boundary.rs`).
    Buf(LTy),
    /// A local reference to a sequence of numbers that crosses through
    /// `AsSpan` (`module.boundary.sequence`, `module.host.package.c-references`),
    /// for a C provider: its value
    /// is the place's address, which `span_base` and `span_len` (these
    /// instances) take for the elements' address and the length. The
    /// sequence has one owner, so a `&mut` one is written in place.
    Span([hd_base::Hash128; 2]),
}

impl HostArg {
    /// The argument's Wasm values, where an address is of class `ptr`
    /// ([`Val::pointer`]).
    #[must_use]
    pub fn vals(&self, ptr: Val) -> Vec<Val> {
        match self {
            HostArg::Str => vec![ptr, ptr],
            HostArg::Scalar(v) => vec![*v],
            HostArg::Usize => vec![Val::I64],
            HostArg::Buf(b) => b.vals(),
            HostArg::Span(_) => vec![ptr],
        }
    }
}

/// A host leaf's result as its import answers it, always in the buffer
/// (§17.4): nothing; an enum of tags, read as its variant index and its
/// payload's; or any other value, through its decoder.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HostRes {
    Void,
    Tags,
    Buf(LTy),
}

impl HostRes {
    #[must_use]
    pub fn vals(&self) -> Vec<Val> {
        match self {
            HostRes::Void => vec![],
            HostRes::Tags => vec![Val::I32, Val::I32],
            HostRes::Buf(b) => b.vals(),
        }
    }
}

/// Scalar storage after the stable addressable-cell region of a task.
#[cfg_attr(feature = "testing", derive(Debug))]
pub(crate) struct FrameSpill {
    pub start: u32,
    pub size: u32,
    pub row: Vec<u32>,
    pub reason: Option<hd_tir::own::Reason>,
    pub origin: Option<(String, u32, usize)>,
    pub names_counts: bool,
}
