//! Copies for value parameters that a cold frame or its fresh body
//! receives lent.
//!
//! The selected ABI can instead supply the count, as it does for
//! concrete `Drop` values and by-value parameters selected by the
//! suspending function's instantiated calling convention. In that case the declaration lowers no copy.

use super::params;
use crate::ir::Body;

/// The explicit parameters of this sub-body, excluding captured locals.
pub(super) fn locals(b: &Body, sub: u32) -> Vec<u32> {
    if sub == 0 {
        params(b)
    } else {
        b.sub_param_locals(sub as usize).to_vec()
    }
}
