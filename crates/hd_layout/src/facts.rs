//! Type facts the ownership passes and the optimizer read from a type's
//! layout: whether it is counted, and a reference's target and ownership.

use hd_mono::ProgramEnv;
use hd_types::{InternPool, Ty};

use crate::{Kind, kind};

/// Whether `ty` needs ownership tracking: a counted leaf or a Drop hook.
/// Whether a value of a concrete type holds a count.
#[must_use]
pub fn counted_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    crate::holds_drop(pool, env, ty) || crate::tracked(pool, env, ty)
}

/// A reference's ownership from one normalized layout query: None for a
/// non-reference, false for a local loan, true for a counted owner.
#[must_use]
pub fn reference_ownership(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Option<bool> {
    match kind(pool, env, ty) {
        Kind::Ref { whole, .. } => Some(whole),
        Kind::Value => None,
    }
}
