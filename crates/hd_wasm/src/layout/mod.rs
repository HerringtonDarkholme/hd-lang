//! The Wasm lowering of a layout (`crates/hd_wasm/DESIGN.md` §23.3): how a
//! function takes its arguments. The layouts themselves are `hd_layout`'s,
//! which this module re-exports, as `rustc_codegen_ssa` maps `rustc_abi`'s
//! `Primitive` and `Scalar` to backend values.

pub use hd_layout::*;
use hd_mono::ProgramEnv;
use hd_types::{InternPool, Ty};

/// How a plain function's parameter takes its argument
/// (`crates/hd_wasm/DESIGN.md` §23.25; git history at 7ccbb4ea8, `REFCOUNT_RUNTIME.md` §4.3), fixed
/// by the parameter's type alone so that every caller and the callee
/// agree without reading each other's bodies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pass {
    /// Nothing in the value is counted.
    Uncounted,
    /// A value parameter `T`: the callee's own copy, which arrives with a
    /// count of each counted reference and which the callee releases.
    /// The caller moves its value in at its last use, else counts a copy.
    Owned,
    /// A `&T` parameter: a borrowed read. The caller keeps the argument
    /// alive for the call, and neither side counts it.
    Borrowed,
}

/// How a plain function takes a parameter of type `t`; `counts` is whether
/// the program counts at all.
pub fn pass(pool: &InternPool, env: &dyn ProgramEnv, counts: bool, t: Ty) -> Pass {
    pass_mode(pool, env, counts, t, env.parameter_mode(t, false))
}

/// Physical lowering of TIR's ownership answer; no type or borrowing policy.
pub fn pass_mode(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    counts: bool,
    t: Ty,
    mode: hd_tir::own::ParameterMode,
) -> Pass {
    use hd_tir::own::ParameterMode;
    if !counts {
        return Pass::Uncounted;
    }
    match mode {
        ParameterMode::Lent => Pass::Borrowed,
        ParameterMode::Uncounted => Pass::Uncounted,
        ParameterMode::Owned if counted(pool, env, t) => Pass::Owned,
        ParameterMode::Owned => Pass::Uncounted,
    }
}
