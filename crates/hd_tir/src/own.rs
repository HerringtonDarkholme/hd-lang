//! What the Rust compiler still reads of an owned body.
//!
//! The ownership passes themselves are hd: `selfhost/src/own/run.hd` runs
//! them over one body in the optimizer stage, and
//! `selfhost/src/tir/owned/verify.hd` verifies their output.

use hd_types::Ty;

use crate::ir::{Body, u32_of};

pub mod full_copy;

pub mod loans;

mod reason;
pub(crate) mod splice;
pub use splice::{BatchInsert, insert_batch};
mod storage;
pub use storage::RecursiveBindings;
pub use storage::captures as closure_captures;

pub use reason::Reason;

/// Whether a value of a type may be copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tri {
    No,
    Yes,
    /// It holds a type parameter without a `Copy` bound, which an instance
    /// decides: only a generic item's own body holds one.
    Maybe,
}

/// How a call passes one argument, by the callee's signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// A value parameter: the callee owns the argument's count, so the
    /// call consumes it. A type parameter's (or an associated type's)
    /// value parameter is one too: an instance that makes it a value owns
    /// the argument, and one that makes it a reference borrows it, after
    /// which the backend releases what the call consumed.
    Owned,
    /// A reference parameter, a suspending callee's argument (its cold
    /// constructor counts what it keeps), or an `@intrinsic` callee's
    /// argument (the backend lowers the call in place and counts what it
    /// keeps), unless the intrinsic takes over its value argument, as
    /// `string_from_bytes` does: the caller keeps its value.
    Lent,
}

/// A concrete parameter's count convention, recorded by the TIR context.
/// An uncounted value differs from a lent reference: the latter also lends
/// its reads, even though neither convention emits a count operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterMode {
    Uncounted,
    Owned,
    Lent,
}

/// One function-value input convention, shared by ownership and emission.
/// Native value transfer is independent of count ownership: a non-Copy
/// input can transfer its owner while lending its thin reference counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionInput {
    pub mode: ParameterMode,
    /// The native owner and other counts transfer. Thin reference
    /// counts stay with the caller for representation-preserving variance.
    pub transfer: bool,
    /// The input holds a thin reference, as the ownership passes lay it
    /// out (`hd_layout::holds_thin_ref` while they run, when a closure is
    /// still its function value). Emission splits the input's counts by
    /// this record, not by the layout it sees later, where a closure is
    /// its captures, so a caller and an adapter agree on what each holds
    /// (#3116).
    pub thin: bool,
}

impl ParameterMode {
    #[must_use]
    pub fn pass(self) -> Pass {
        if self == Self::Owned {
            Pass::Owned
        } else {
            Pass::Lent
        }
    }
}

pub mod return_loan;

/// Memory a call may change: anything outside it, or what the argument at a
/// bit's place refers to. `handles` are writes that only a proved generated
/// handle in that argument rules out. The stage solves them
/// (`pkg.own.memory_effects`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Writes {
    pub external: bool,
    pub parameters: u64,
    pub handles: u64,
}

impl Writes {
    pub const EXTERNAL: Self = Self {
        external: true,
        parameters: 0,
        handles: 0,
    };

    #[must_use]
    pub fn any(self) -> bool {
        self.external || self.parameters != 0 || self.handles != 0
    }
}

pub use crate::ir::Loc;
pub use crate::ir::{Operand, Role, operands};

/// Clears `v` and refills it with `n` copies of `x`, as a pass resets one
/// of its tables.
pub(crate) fn fill<T: Clone>(v: &mut Vec<T>, n: usize, x: T) {
    v.clear();
    v.resize(n, x);
}

/// Per reference parameter, by position, the first fields of its referent
/// a body and its callees may touch, sorted, or `None` for any part.
pub type ParamFields = Vec<(u32, Option<Vec<u32>>)>;

/// A copy of a value whose type is not `Copy`, after the passes: a `Read`
/// with mode `copy`, a capture with mode `Copy`, or a stated `Retain` of
/// a value that is no counted reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uncopied {
    /// The `Read`, for a capture the `Closure` that makes it, or the
    /// `Retain`.
    pub inst: u32,
    /// For a capture, its row in `Body::cap_local`.
    pub capture: Option<u32>,
    /// Whether `inst` is a `Retain`.
    pub retain: bool,
    /// The copied value's type.
    pub ty: Ty,
    /// `Maybe`: the type holds a type parameter without a `Copy` bound, so only some
    /// instances copy a non-copyable value; `No`: every instance does.
    pub copies: Tri,
}

/// What the optimized pipeline reads of one body
/// (`crates/hd_opt/DESIGN.md` §9, "What a summary says"): facts of
/// its code, never of its signature, which type checking never reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Summary {
    /// Bit k: the body may keep parameter k (receiver first) past the
    /// call. A parameter that holds a `Drop` value is always kept, so its
    /// hooks run at the callee's exit in every pipeline. Parameters past
    /// 63 are always kept; a suspending body has no summary.
    pub kept: u64,
    /// Bit k: value parameter k may hold a count and the body keeps none of it
    /// (`kept` clear), so a caller may pass it borrowed, with no count on
    /// either side (#1289). Parameters past 63 never borrow.
    pub borrows: u64,
    /// The parameter every result of the body is, unchanged: a whole read
    /// of a parameter the body never stores.
    pub returns: Option<u8>,
    /// Whether the body may write memory its caller can reach
    /// ([`WriteEffects::writes`]).
    pub writes: bool,
}

/// The locals of `b`'s own parameters, the receiver first; a closure's are
/// its sub-body's.
#[must_use]
pub fn params(b: &Body) -> Vec<u32> {
    let mut inner = vec![false; b.local_ty.len()];
    for sub in 1..b.sub_params.len() {
        for &local in b.sub_param_locals(sub) {
            inner[local as usize] = true;
        }
    }
    (0..u32_of(b.local_ty.len()))
        .filter(|&l| {
            b.local_flags[l as usize] & crate::ir::local_flags::PARAM != 0 && !inner[l as usize]
        })
        .collect()
}
