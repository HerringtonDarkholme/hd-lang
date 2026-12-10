//! The pipelines (`docs/compiler/tiering.md` §6): one [`Pipeline`] per
//! (engine target, level), and [`plan`], which runs the body passes
//! `value_flow`, `devirt_known` and `closure_spec` over one generic body
//! and gives collection their decisions (`crates/hd_opt/DESIGN.md`
//! (optimization pipelines) §2.1). The driver reads a pipeline's
//! [`flags`] to run its instance passes and its link's `inline_counts`.

use std::sync::Arc;

use hd_base::SliceSort as _;
use hd_base::{
    DefId, EngineTarget, Fuel, Hash128, NotImplemented, OptLevel, StableHasher, Stage, StageResult,
};
use hd_mono::ProgramEnv;
use hd_mono::plan::{BodyPlan, Planner, Source};
use hd_tir::ir::{Body, Callee, Tag};

use crate::value_flow::ValueFlow;

/// What a pipeline runs besides suspension lowering, which every
/// pipeline runs ([`Pipeline::flags`]).
pub mod flags {
    /// The body passes, [`super::plan`].
    pub const PLAN: u32 = 1;
    /// Constant decisions after inlining (#1518, `hd_mono::defaults::
    /// specialize`): the driver folds each instance body's `if` and
    /// `match` whose operand its own values decide, an inlined trait
    /// method's constant result among them, and drops what they no longer
    /// run before collection reaches it.
    pub const CONST_FOLD: u32 = 2;
    /// Scalar replacement after inlining (#2365, `crate::sroa`): the
    /// driver forwards each instance body's references to its own local
    /// storage, so an inlined `&mut self` method leaves the local in Wasm
    /// locals ([`super::Knobs::cold_spill`]).
    pub const SROA: u32 = 4;
    /// Case of a known constructor after inlining (#2367,
    /// `crate::known_ctor`): the driver sends each way out of an inlined
    /// body that builds an enum straight to the arm of the match on it.
    pub const KNOWN_CTOR: u32 = 8;
    /// The release summaries (`crates/hd_opt/DESIGN.md` §9): the driver
    /// owns bodies callees first and records what each body's code says
    /// of its parameters.
    pub const SUMMARIES: u32 = 16;
    /// Argument promotion (#1151, `hd_tir::own::promote`): collection
    /// gives a direct call a copy of its callee that takes a small
    /// read-only `&T` parameter by value, and emission passes the value.
    pub const ARG_PROMOTE: u32 = 32;
    /// The link inlines the count fast paths (`crates/hd_wasm/DESIGN.md`
    /// §23.30), which Cranelift does not inline on its own; V8 does, and
    /// runs the inline form slower (#644).
    pub const INLINE_COUNTS: u32 = 64;
    /// Conditional updates and two-way values as selects (#2936,
    /// `crate::select`): the driver rewrites each owned body's `if c:
    /// n += k` as `n += select(c, k, 0)` and `if c: a else: b` of reads
    /// as `select(c, a, b)`.
    pub const SELECT: u32 = 128;
    /// Emission divides a nonnegative 32-bit dividend by a constant as a
    /// 64-bit multiply and shift (#2922, Granlund and Montgomery's
    /// method with a 31-bit dividend, as LLVM's `BuildUDIV` narrows the
    /// magic number by the dividend's known leading zeros). Cranelift
    /// lowers `i32.rem_u` by 1000003 with a 33-bit magic number and its
    /// add-and-halve fixup; the 31-bit dividend needs a 32-bit one and
    /// no fixup. V8 ran the 64-bit form 18% slower than its own
    /// `i32.rem_u` on int-loop, so only the wasmtime pipeline asks.
    pub const MUL_DIVIDE: u32 = 256;
    /// The inliner admits a release reader of local references whose
    /// result holds a count where each argument lends a local place, and
    /// copies such a reader up to the `@inline` budget in a loop (#2971,
    /// `crate::inline`). Cranelift then runs awfy-havlak 2.7% and
    /// list-nested 12.7% faster; V8, which inlines small Wasm calls
    /// itself, ran the larger loops 2 to 5% slower, so only the wasmtime
    /// pipeline asks.
    pub const LOCAL_READERS: u32 = 512;
    /// The inliner gives a derived method with no written hint the
    /// `.Auto` hint under its own budget (`crate::inline`'s
    /// `DERIVED_INLINE_LIMIT`). Cranelift then runs tuple-ordering 11%
    /// faster; V8 ran structure-walk 9% slower, with its validator copied
    /// at eight calls, so only the wasmtime pipeline asks.
    pub const DERIVED_INLINE: u32 = 1024;
    /// Emission lowers every `string.slice` call in place (#2988, V8's
    /// inline `SubString`): its checks and view at the call site, no call
    /// of the std method or its two `boundary` calls. Cranelift then runs
    /// awfy-json 20% and string-slice 32% faster. V8 runs a loop in a
    /// function called once in Liftoff code, with no on-stack replacement
    /// for Wasm: string-slice's loop in `main` took about twice as long
    /// with the inline form as with calls of the tiered-up method (3 to 7%
    /// of the whole run), so only the wasmtime pipeline asks. A compared
    /// slice is lowered in place on every target.
    pub const INLINE_SLICE: u32 = 2048;
}

/// A pipeline's tuning values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knobs {
    /// `closure_spec`'s largest callee, in TIR instructions with their
    /// sub-bodies (`crates/hd_opt/DESIGN.md` (known closure calls) §3.1).
    pub max_insts: u32,
    /// How many specialized instances may nest; 0 makes none.
    pub max_depth: u32,
    /// Whether `sroa` spills a local around a cold call that takes its
    /// address.
    pub cold_spill: bool,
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
        for word in [
            VERSION,
            self.flags,
            max_insts,
            max_depth,
            u32::from(cold_spill),
        ] {
            h.u32(word);
        }
        h.finish()
    }
}

impl Planner for Pipeline {
    fn plan(&self, def: DefId, body: &Body, env: &dyn ProgramEnv) -> Option<Arc<BodyPlan>> {
        self.has(flags::PLAN)
            .then(|| plan(def, body, env, &self.knobs))?
            .map(Arc::new)
    }

    /// `max_depth` when the pipeline plans, else 0: no specialized
    /// instance is made.
    fn spec_depth(&self) -> u32 {
        if self.has(flags::PLAN) {
            self.knobs.max_depth
        } else {
            0
        }
    }
}

const NO_KNOBS: Knobs = Knobs {
    max_insts: 0,
    max_depth: 0,
    cold_spill: false,
};

pub static DEV: Pipeline = Pipeline {
    name: "dev",
    flags: 0,
    knobs: NO_KNOBS,
};
pub static OPTIMIZED: Pipeline = Pipeline {
    name: "optimized",
    flags: flags::PLAN
        | flags::CONST_FOLD
        | flags::SROA
        | flags::KNOWN_CTOR
        | flags::SUMMARIES
        | flags::ARG_PROMOTE
        | flags::SELECT,
    // `closure_spec`'s bounds (`crates/hd_opt/DESIGN.md` (known closure
    // calls) §3.1): bodies of at most 64 TIR instructions, and a
    // specialized instance requested from inside a specialized instance
    // is the last. Measured per target in job (e) of #162
    // (`crates/hd_opt/DESIGN.md` (optimization pipelines) §8): 128/2 emits
    // the same runtime-bench Wasm as 64/2, while 32/1 and no
    // `closure_spec` lose most of A2's gain on V8 and wasmtime alike, so
    // every target shares these values.
    knobs: Knobs {
        max_insts: 64,
        max_depth: 2,
        cold_spill: true,
    },
};

/// [`DEV`] for wasmtime: the link also inlines the count fast paths
/// ([`flags::INLINE_COUNTS`]).
pub static DEV_WASMTIME: Pipeline = Pipeline {
    name: "dev",
    flags: DEV.flags | flags::INLINE_COUNTS | flags::INLINE_SLICE,
    knobs: DEV.knobs,
};
/// [`OPTIMIZED`] for wasmtime, with `inline_counts` as [`DEV_WASMTIME`],
/// and no `sroa` spill around a cold call (#2365, lane 276). Wasmtime's
/// epoch check puts a call on every loop's back edge, so every value a
/// loop carries is live across a call and needs one of the callee-saved
/// registers (ten on aarch64, five on x86-64). A spill keeps the struct's
/// fields in the loop as well as the frame of its copy: lane 274's
/// `UniqList.push` loop then carries 14 values, and Cranelift keeps
/// `len`, `buffer.ptr` and `buffer.capacity` on its stack with a load
/// and a store each per element (200 to 319 ms), where the struct in its
/// slot costs three loads and one store. On V8 the same spill takes the
/// loop from 352 to 120 ms.
pub static OPTIMIZED_WASMTIME: Pipeline = Pipeline {
    name: "optimized",
    flags: OPTIMIZED.flags
        | flags::INLINE_COUNTS
        | flags::MUL_DIVIDE
        | flags::LOCAL_READERS
        | flags::DERIVED_INLINE
        | flags::INLINE_SLICE,
    knobs: Knobs {
        cold_spill: false,
        ..OPTIMIZED.knobs
    },
};

/// The pipeline of each (target, level) (`crates/hd_opt/DESIGN.md`
/// (optimization pipelines) §3.1). The match is total with no wildcard,
/// so a new target or level does not compile until it has a row. Every
/// target has the same passes: job (e) of #162 measured `closure_spec`'s
/// knobs on V8 and wasmtime and found one best value for both.
/// Wasmtime's link also inlines the count fast paths (#644), and its
/// `sroa` spills nothing around a cold call ([`OPTIMIZED_WASMTIME`]).
#[must_use]
pub const fn pipeline(target: EngineTarget, level: OptLevel) -> &'static Pipeline {
    match (target, level) {
        (EngineTarget::V8 | EngineTarget::Browser, OptLevel::Dev) => &DEV,
        (EngineTarget::V8 | EngineTarget::Browser, OptLevel::Optimized) => &OPTIMIZED,
        (EngineTarget::Wasmtime, OptLevel::Dev) => &DEV_WASMTIME,
        (EngineTarget::Wasmtime, OptLevel::Optimized) => &OPTIMIZED_WASMTIME,
    }
}

/// The body passes' decisions for `body`, the body of `def` (or a body
/// the compiler generated for it), in order: `value_flow`, then
/// `devirt_known` where the body calls a value, then `closure_spec`.
/// `None` for a body that calls nothing, or one whose passes decide
/// nothing. A body past its fuel (`Fuel::BODY_DEFAULT`, one step per
/// instruction each pass walks) is unplanned, which is plain code.
#[must_use]
pub fn plan(def: DefId, body: &Body, env: &dyn ProgramEnv, knobs: &Knobs) -> Option<BodyPlan> {
    let calls = body.tags.contains(&Tag::Call);
    let calls_values = body.tags.contains(&Tag::CallValue);
    if !calls && !calls_values {
        return None;
    }
    let mut fuel = Fuel::new(Fuel::BODY_DEFAULT);
    charge_body(body, &mut fuel).ok()?;
    let flow = ValueFlow::new(body);
    let mut plan = BodyPlan::default();
    if calls_values {
        devirt_known(body, &flow, &mut plan, &mut fuel).ok()?;
    }
    closure_spec(def, body, env, knobs, &flow, &mut plan, &mut fuel).ok()?;
    plan.direct.sort_stable_by_key(|d| d.0);
    (plan != BodyPlan::default()).then_some(plan)
}

/// One fuel step per instruction a body pass walks.
fn charge_body(body: &Body, fuel: &mut Fuel) -> StageResult<()> {
    if fuel.charge(body.len() as u64) {
        Ok(())
    } else {
        Err(NotImplemented::new(Stage::Collect, "pass budget"))
    }
}

/// `devirt_known`, option A1 of `crates/hd_opt/DESIGN.md` (known closure
/// calls): each `CallValue` whose callee is a closure value made in the
/// call's own sub-body (`ValueFlow::made`) has that instruction as its
/// callee's source. Collection makes the call direct where that
/// instruction is a closure.
fn devirt_known(
    body: &Body,
    flow: &ValueFlow,
    plan: &mut BodyPlan,
    fuel: &mut Fuel,
) -> StageResult<()> {
    charge_body(body, fuel)?;
    // cost: one existing instruction scan, retaining each u32 id.
    for (at, &tag) in (0u32..).zip(&body.tags) {
        let i = at as usize;
        if tag != Tag::CallValue {
            continue;
        }
        if let Some(made) = flow.made(body, body.data[i][0], i) {
            plan.direct.push((at, Source::Made(made)));
        }
    }
    Ok(())
}

/// `closure_spec`, option A2 of `crates/hd_opt/DESIGN.md` (known closure
/// calls): a small callee that calls a parameter is worth one instance
/// per closure literal passed for it, in which the parameter's calls are
/// direct.
///
/// - As a callee, the body's `spec_params` are the parameters it calls,
///   itself or in a closure it creates (`ValueFlow::called_under` sub 0).
///   None for a body over the `max_insts` knob (TIR instructions, their
///   sub-bodies included; `crates/hd_opt/DESIGN.md` (known closure calls)
///   §3.1, owner Q2), an intrinsic, a suspending function, or one that
///   calls no parameter.
/// - Per `Call` of an item, each argument's source: a value made in the
///   call's sub-body (`ValueFlow::made`) or a parameter passed on
///   unchanged (`ValueFlow::param`).
/// - Per `Closure`, the parameters its sub-body calls, which a specialized
///   instance carries into it.
/// - Per `CallValue` of a parameter, `Source::Param`, which is direct in an
///   instance specialized on it.
fn closure_spec(
    def: DefId,
    body: &Body,
    env: &dyn ProgramEnv,
    knobs: &Knobs,
    flow: &ValueFlow,
    plan: &mut BodyPlan,
    fuel: &mut Fuel,
) -> StageResult<()> {
    charge_body(body, fuel)?;
    let n = flow.param_count();
    if body.len() <= knobs.max_insts as usize && env.intrinsic(def).is_none() && !env.suspends(def)
    {
        // cost: the same parameter scan, retaining its u32 ordinals.
        let called: Vec<bool> = (0u32..).take(n).map(|p| flow.called_under(p, 0)).collect();
        plan.spec_params = called.contains(&true).then_some(called);
    }
    // cost: one existing instruction scan, retaining each u32 id.
    for (at, &tag) in (0u32..).zip(&body.tags) {
        let i = at as usize;
        let [a, b] = body.data[i];
        match tag {
            Tag::CallValue => {
                if let Some(p) = flow.param(body, a) {
                    plan.direct.push((at, Source::Param(p)));
                }
            }
            Tag::Call if matches!(body.callee(i), Some(Callee::Item { .. })) => {
                let rec = body.record(b);
                let sources: Vec<Option<Source>> = rec[..rec.len().saturating_sub(3)]
                    .iter()
                    .map(|&w| match flow.made(body, w, i) {
                        Some(m) => Some(Source::Made(m)),
                        None => flow.param(body, w).map(Source::Param),
                    })
                    .collect();
                if sources.iter().any(Option::is_some) {
                    plan.spec_args.push((at, sources));
                }
            }
            Tag::Closure => {
                // cost: keep the existing per-closure parameter scan and bound.
                let listed: Vec<u32> = (0u32..)
                    .take(n)
                    .filter(|&p| flow.called_under(p, a))
                    .collect();
                if !listed.is_empty() {
                    plan.carry.push((at, listed));
                }
            }
            // No closure-specialization action: non-item calls and all
            // other instruction roles retain their existing plan entries.
            Tag::ItemRef
            | Tag::ProviderGet
            | Tag::Hole
            | Tag::Poison
            | Tag::Prim
            | Tag::And
            | Tag::Or
            | Tag::Call
            | Tag::Is
            | Tag::Intrinsic
            | Tag::DefaultCall
            | Tag::Coerce
            | Tag::Await
            | Tag::AwaitValue
            | Tag::AwaitAll
            | Tag::NewStruct
            | Tag::CopyStruct
            | Tag::NewVariant
            | Tag::NewTuple
            | Tag::NewList
            | Tag::NewMap
            | Tag::RefDyn
            | Tag::RefIdentity
            | Tag::Read
            | Tag::Store
            | Tag::Ref
            | Tag::Drop
            | Tag::IsUnique
            | Tag::FlagSet
            | Tag::FlagClear
            | Tag::Box
            | Tag::With
            | Tag::ContextNew
            | Tag::Block
            | Tag::Scope
            | Tag::Defer
            | Tag::If
            | Tag::Loop
            | Tag::Break
            | Tag::Continue
            | Tag::Return
            | Tag::Unreachable
            | Tag::Match
            | Tag::SwitchTag
            | Tag::SwitchInt
            | Tag::Guard
            | Tag::ToArm
            | Tag::LoanEnd
            | Tag::Retain
            | Tag::Release
            | Tag::MakeUnique
            | Tag::LoanBegin
            | Tag::LoanClose
            | Tag::OwnLoans
            | Tag::Vector => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DEV, Knobs, OPTIMIZED, Pipeline, flags, pipeline};
    use hd_base::{EngineTarget, OptLevel};
    use hd_mono::plan::Planner;

    /// The key is content: a knob or a flag changes it, the name does not.
    #[test]
    fn the_key_covers_flags_and_knobs_not_the_name() {
        let renamed = Pipeline {
            name: "other",
            flags: OPTIMIZED.flags,
            knobs: OPTIMIZED.knobs,
        };
        assert_eq!(renamed.key(), OPTIMIZED.key());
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
    /// `Wasmtime`'s link inlines the count fast paths (#644) and its
    /// `sroa` spills nothing around a cold call, which split its key.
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
            assert!(!pipeline(EngineTarget::V8, level).has(flags::INLINE_SLICE));
            assert!(!pipeline(EngineTarget::Browser, level).has(flags::INLINE_SLICE));
            assert!(pipeline(EngineTarget::Wasmtime, level).has(flags::INLINE_SLICE));
            assert!(!pipeline(EngineTarget::V8, level).has(flags::LOCAL_READERS));
            assert!(!pipeline(EngineTarget::Browser, level).has(flags::LOCAL_READERS));
            assert_eq!(
                pipeline(EngineTarget::Wasmtime, level).has(flags::LOCAL_READERS),
                level == OptLevel::Optimized,
                "{level:?}"
            );
            assert!(!pipeline(EngineTarget::V8, level).has(flags::DERIVED_INLINE));
            assert!(!pipeline(EngineTarget::Browser, level).has(flags::DERIVED_INLINE));
            assert_eq!(
                pipeline(EngineTarget::Wasmtime, level).has(flags::DERIVED_INLINE),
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
            assert_eq!(dev.spec_depth(), 0);
            assert_eq!(optimized.spec_depth(), OPTIMIZED.knobs.max_depth);
        }
    }
}
