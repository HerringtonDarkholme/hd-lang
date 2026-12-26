//! What the Rust compiler still reads of an owned body.
//!
//! The ownership passes themselves are hd: `selfhost/src/own/run.hd` runs
//! them over one body in the optimizer stage, and
//! `selfhost/src/tir/owned/verify.hd` verifies their output.

use hd_types::Ty;

use crate::ir::{Body, u32_of};

pub(crate) mod full_copy;

mod reason;
mod work;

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

pub mod return_loan;

pub use crate::ir::{Operand, Role, operands};

/// Clears `v` and refills it with `n` copies of `x`, as a pass resets one
/// of its tables.
pub(crate) fn fill<T: Clone>(v: &mut Vec<T>, n: usize, x: T) {
    v.clear();
    v.resize(n, x);
}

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
