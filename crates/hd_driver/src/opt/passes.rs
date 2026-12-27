//! The pipelines (`docs/compiler/tiering.md` §6): one [`Pipeline`] per
//! (engine target, level). The driver reads a pipeline's [`flags`] for its
//! link's `inline_counts`, and tells them to the stage, which runs the
//! passes they name (`selfhost/src/opt/pipeline.hd`).

use hd_base::{EngineTarget, Hash128, OptLevel, StableHasher};

/// Which loops may trade a persistent address for scalar locals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColdSpill {
    Off,
    On,
    LowPressure,
}

/// What a pipeline runs besides suspension lowering, which every
/// pipeline runs ([`Pipeline::flags`]).
pub mod flags {
    /// The body passes, `pkg.opt.pipeline.plan`.
    pub(crate) const PLAN: u32 = 1;
    /// Constant decisions after inlining (#1518, `pkg.mono.folds`): the driver folds each instance body's `if` and
    /// `match` whose operand its own values decide, an inlined trait
    /// method's constant result among them, and drops what they no longer
    /// run before collection reaches it.
    pub(crate) const CONST_FOLD: u32 = 2;
    /// Scalar replacement after inlining (#2365, `pkg.opt.sroa`): the
    /// driver forwards each instance body's references to its own local
    /// storage, so an inlined `&mut self` method leaves the local in Wasm
    /// locals ([`super::Knobs::cold_spill`]).
    pub(crate) const SROA: u32 = 4;
    /// Case of a known constructor after inlining (#2367,
    /// `pkg.opt.known_ctor`): the driver sends each way out of an inlined
    /// body that builds an enum straight to the arm of the match on it.
    pub(crate) const KNOWN_CTOR: u32 = 8;
    /// The release summaries (`docs/compiler/optimizer.md` §9): the driver
    /// owns bodies callees first and records what each body's code says
    /// of its parameters.
    pub(crate) const SUMMARIES: u32 = 16;
    /// Argument promotion (#1151, `selfhost/src/own/promote.hd`): collection
    /// gives a direct call a copy of its callee that takes a small
    /// read-only `&T` parameter by value, and emission passes the value.
    pub(crate) const ARG_PROMOTE: u32 = 32;
    /// The link inlines the count fast paths (`docs/compiler/wasm.md`
    /// §23.30), which Cranelift does not inline on its own; V8 does, and
    /// runs the inline form slower (#644).
    pub const INLINE_COUNTS: u32 = 64;
    /// Conditional updates and two-way values as selects (#2936,
    /// `crate::opt::select`): the driver rewrites each owned body's `if c:
    /// n += k` as `n += select(c, k, 0)` and `if c: a else: b` of reads
    /// as `select(c, a, b)`.
    pub(crate) const SELECT: u32 = 128;
    /// Emission divides a nonnegative 32-bit dividend by a constant as a
    /// 64-bit multiply and shift (#2922, Granlund and Montgomery's
    /// method with a 31-bit dividend, as LLVM's `BuildUDIV` narrows the
    /// magic number by the dividend's known leading zeros). Cranelift
    /// and `TurboFan` lower `i32.rem_u` by 1000003 with a 33-bit magic
    /// number and its add-and-halve fixup; the 31-bit dividend needs a
    /// 32-bit one and no fixup. V8 runs int-loop 22% faster with it. Only
    /// Liftoff, which divides, is slower.
    pub const MUL_DIVIDE: u32 = 256;
    /// The inliner admits a release reader of local references whose
    /// result holds a count where each argument lends a local place, and
    /// copies such a reader up to the `@inline` budget in a loop (#2971,
    /// `crate::opt::inline`). Cranelift then runs awfy-havlak 2.7% and
    /// list-nested 12.7% faster; V8, which inlines small Wasm calls
    /// itself, ran the larger loops 2 to 5% slower, so only the wasmtime
    /// pipeline asks.
    pub(crate) const LOCAL_READERS: u32 = 512;
    /// The link writes a float times 2.0 of a local's value as that value
    /// plus itself (#2934, `hd_driver::wasm` `opt/constant.rs`). Cranelift keeps
    /// `fmul x, 2.0`; V8's `TurboFan` already rewrites it, and Liftoff ran a
    /// loop of `x + x` 58% slower than its multiply, so only the
    /// wasmtime pipeline asks.
    pub const DOUBLE_ADD: u32 = 2048;
    /// The bounds-check proofs that hold only where overflow wraps
    /// (`crate::opt::prove`'s release proofs).
    pub(crate) const RELEASE_PROOFS: u32 = 4096;
    /// Calls lowered as tail calls (`pkg.own.tail`, #2422).
    pub(crate) const TAIL_CALLS: u32 = 8192;
    /// Collection proves fact lookups and folds them to their source
    /// (`pkg.mono.origins`).
    pub(crate) const FACT_PROOFS: u32 = 16384;
    /// Emission's optimized forms (`hd_driver::wasm`'s `optimized` input).
    pub const EMIT_OPTIMIZED: u32 = 32768;
    /// The link moves each loop of a function that is entered only a few
    /// times into a function of its own, which returns now and then and is
    /// called again (`pkg.wasm_opt.reenter`). V8 has no on-stack
    /// replacement for Wasm, so such a loop else runs in Liftoff's code to
    /// its end. Cranelift compiles once, so only the V8 pipeline asks.
    pub(crate) const REENTER: u32 = 65536;
}

/// A pipeline's tuning values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knobs {
    /// `closure_spec`'s largest callee, in TIR instructions with their
    /// sub-bodies (`docs/compiler/optimizer.md` (known closure calls) §3.1).
    pub max_insts: u32,
    /// How many specialized instances may nest; 0 makes none.
    pub max_depth: u32,
    /// Whether `sroa` spills a local around a cold call that takes its
    /// address.
    pub cold_spill: ColdSpill,
}

/// A pipeline (§6.3): what it runs and its knobs.
#[derive(Debug)]
pub struct Pipeline {
    /// A label for messages; not content, so never hashed.
    pub name: &'static str,
    pub flags: u32,
    pub knobs: Knobs,
}

/// The version of what the passes decide: bump it with any change to
/// [`plan`]'s output, or to a flag's meaning.
const VERSION: u32 = 1;

impl Pipeline {
    /// Whether the pipeline runs `flag`.
    #[must_use]
    pub const fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// The pipeline's key (§6.4): its flags and knobs, never its name or
    /// target, so rows of equal content share every cache entry.
    #[must_use]
    pub fn key(&self) -> Hash128 {
        let mut h = StableHasher::new("pipeline");
        let Knobs {
            max_insts,
            max_depth,
            cold_spill,
        } = self.knobs;
        for word in [VERSION, self.flags, max_insts, max_depth, cold_spill as u32] {
            h.u32(word);
        }
        h.finish()
    }
}

const NO_KNOBS: Knobs = Knobs {
    max_insts: 0,
    max_depth: 0,
    cold_spill: ColdSpill::Off,
};

pub(crate) static DEV: Pipeline = Pipeline {
    name: "dev",
    flags: 0,
    knobs: NO_KNOBS,
};
pub(crate) static OPTIMIZED: Pipeline = Pipeline {
    name: "optimized",
    flags: flags::PLAN
        | flags::CONST_FOLD
        | flags::SROA
        | flags::KNOWN_CTOR
        | flags::SUMMARIES
        | flags::ARG_PROMOTE
        | flags::SELECT
        | flags::MUL_DIVIDE
        | flags::RELEASE_PROOFS
        | flags::TAIL_CALLS
        | flags::FACT_PROOFS
        | flags::EMIT_OPTIMIZED
        | flags::REENTER,
    // `closure_spec`'s bounds (`docs/compiler/optimizer.md` (known closure
    // calls) §3.1): bodies of at most 64 TIR instructions, and a
    // specialized instance requested from inside a specialized instance
    // is the last. Measured per target in job (e) of #162
    // (`docs/compiler/optimizer.md` (optimization pipelines) §8): 128/2 emits
    // the same runtime-bench Wasm as 64/2, while 32/1 and no
    // `closure_spec` lose most of A2's gain on V8 and wasmtime alike, so
    // every target shares these values.
    knobs: Knobs {
        max_insts: 64,
        max_depth: 2,
        cold_spill: ColdSpill::On,
    },
};

/// [`DEV`] for wasmtime: the link also inlines the count fast paths
/// ([`flags::INLINE_COUNTS`]).
pub(crate) static DEV_WASMTIME: Pipeline = Pipeline {
    name: "dev",
    flags: DEV.flags | flags::INLINE_COUNTS,
    knobs: DEV.knobs,
};
/// [`OPTIMIZED`] for wasmtime, with `inline_counts` as [`DEV_WASMTIME`].
/// Cold calls can spill on both engines now that a temporary with no
/// cleanup reader needs no drop slots or move-out stores (#3159).
/// On Wasmtime the epoch check already competes for registers at
/// the back edge. Keep the aggregate in memory if the hot path also
/// carries its fields across a call.
pub static OPTIMIZED_WASMTIME: Pipeline = Pipeline {
    name: "optimized",
    flags: (OPTIMIZED.flags & !flags::REENTER)
        | flags::INLINE_COUNTS
        | flags::LOCAL_READERS
        | flags::DOUBLE_ADD,
    knobs: Knobs {
        cold_spill: ColdSpill::LowPressure,
        ..OPTIMIZED.knobs
    },
};

/// The pipeline of each (target, level) (`docs/compiler/optimizer.md`
/// (optimization pipelines) §3.1). The match is total with no wildcard,
/// so a new target or level does not compile until it has a row. Every
/// target has the same passes: job (e) of #162 measured `closure_spec`'s
/// knobs on V8 and wasmtime and found one best value for both.
/// Wasmtime's link also inlines the count fast paths (#644).
#[must_use]
pub const fn pipeline(target: EngineTarget, level: OptLevel) -> &'static Pipeline {
    match (target, level) {
        (EngineTarget::V8 | EngineTarget::Browser, OptLevel::Dev) => &DEV,
        (EngineTarget::V8 | EngineTarget::Browser, OptLevel::Optimized) => &OPTIMIZED,
        (EngineTarget::Wasmtime, OptLevel::Dev) => &DEV_WASMTIME,
        (EngineTarget::Wasmtime, OptLevel::Optimized) => &OPTIMIZED_WASMTIME,
    }
}

#[cfg(test)]
mod tests {
    use super::{DEV, Knobs, OPTIMIZED, Pipeline, flags, pipeline};
    use hd_base::{EngineTarget, OptLevel};

    /// The key is content: a knob or a flag changes it, the name does not.
    #[test]
    fn the_key_covers_flags_and_knobs_not_the_name() {
        let renamed = Pipeline {
            name: "other",
            flags: OPTIMIZED.flags,
            knobs: OPTIMIZED.knobs,
        };
        assert_eq!(renamed.key(), OPTIMIZED.key());
        let scoped = Pipeline {
            knobs: super::OPTIMIZED_WASMTIME.knobs,
            ..renamed
        };
        assert_ne!(scoped.key(), OPTIMIZED.key());
        let wider = Pipeline {
            knobs: Knobs {
                max_insts: 128,
                ..OPTIMIZED.knobs
            },
            ..renamed
        };
        assert_ne!(wider.key(), OPTIMIZED.key());
        let linked = Pipeline {
            flags: OPTIMIZED.flags | flags::INLINE_COUNTS,
            ..wider
        };
        assert_ne!(linked.key(), OPTIMIZED.key());
        assert_ne!(DEV.key(), OPTIMIZED.key());
    }

    /// `V8` and `Browser` share keys while their content is equal.
    /// `Wasmtime`'s link inlines the count fast paths (#644), splitting its key.
    #[test]
    fn equal_content_shares_a_key() {
        for level in OptLevel::ALL {
            let key = |target| pipeline(target, level).key();
            assert_eq!(
                key(EngineTarget::V8),
                key(EngineTarget::Browser),
                "{level:?}"
            );
            assert_ne!(
                key(EngineTarget::V8),
                key(EngineTarget::Wasmtime),
                "{level:?}"
            );
            assert!(!pipeline(EngineTarget::V8, level).has(flags::INLINE_COUNTS));
            assert!(pipeline(EngineTarget::Wasmtime, level).has(flags::INLINE_COUNTS));
            assert!(!pipeline(EngineTarget::V8, level).has(flags::LOCAL_READERS));
            assert!(!pipeline(EngineTarget::Browser, level).has(flags::LOCAL_READERS));
            assert_eq!(
                pipeline(EngineTarget::Wasmtime, level).has(flags::LOCAL_READERS),
                level == OptLevel::Optimized,
                "{level:?}"
            );
            assert!(!pipeline(EngineTarget::V8, level).has(flags::DOUBLE_ADD));
            assert!(!pipeline(EngineTarget::Browser, level).has(flags::DOUBLE_ADD));
            assert_eq!(
                pipeline(EngineTarget::Wasmtime, level).has(flags::DOUBLE_ADD),
                level == OptLevel::Optimized,
                "{level:?}"
            );
        }
    }

    /// Only a pipeline that plans makes specialized instances.
    #[test]
    fn only_the_optimized_pipelines_plan() {
        for target in EngineTarget::ALL {
            let (dev, optimized) = (
                pipeline(target, OptLevel::Dev),
                pipeline(target, OptLevel::Optimized),
            );
            assert_eq!((dev.name, optimized.name), (DEV.name, OPTIMIZED.name));
            assert!(!dev.has(flags::PLAN));
            assert!(optimized.has(flags::PLAN));
        }
    }
}
