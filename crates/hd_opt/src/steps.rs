//! The body pipeline as one ordered table (#3300): every step that takes a
//! body from checked TIR to the form a backend emits, and every link step,
//! each with where it runs, the build inputs that gate it and that it reads,
//! and the facts of the body that make it worth running.
//!
//! A build reads its gate inputs only through [`Gates`], by step, and a
//! cached body's key is [`Gates::key`]: every input, and the table itself.
//! So a new gate is a [`Gates`] field or a pipeline flag, which the key
//! holds, and a new or moved step changes the table, which the key holds
//! too. rustc's query system and Zig's cache key a result by the inputs it
//! reads; here the reads are declared per step and checked in debug builds
//! ([`Gates::reads`]), not recorded as each step runs, and the key holds
//! every input rather than only those of the steps that ran.

use hd_base::{BuildProfile, Hash128, StableHasher};

pub mod phases;

use crate::passes::{Knobs, Pipeline, flags};

/// A build input a step's gate or its output reads, besides its body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// A pipeline flag ([`flags`]).
    Flag(u32),
    /// The release build profile: overflow wraps.
    Release,
    /// A checked build, whose counts are audited.
    Checked,
    /// The owned verifier runs on each body.
    Verify,
}

/// Where a step runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// An instance's body is made from its template.
    Instance,
    /// Calls are folded and inlined into a body.
    Inline,
    /// A body is cleaned after the inliner; an instance's own body, or a
    /// callee's copy before a caller prices it ([`Fact::INSTANCE`]).
    Cleanup,
    /// The inliner cleans a callee's copy at its call site.
    Site,
    /// The ownership passes and what follows them.
    Own,
    /// Collection, which picks the instances and plans their calls.
    Collect,
    /// The link and emission.
    Link,
}

/// The facts of a body that a step's dirty predicate reads: what the
/// steps before it did to the body.
pub mod fact {
    /// The body is an instance's own body, not a callee's copy.
    pub const INSTANCE: u16 = 1;
    /// The body is a generic instance's.
    pub const GENERIC: u16 = 2;
    /// The inliner copied a call into the body.
    pub const INLINED: u16 = 4;
    /// Generated structure or facts calls folded.
    pub const DECIDED: u16 = 8;
    /// A builtin `clone` became its copy.
    pub const CLONE_READ: u16 = 16;
    /// A dominating test decided a later one.
    pub const KNOWN: u16 = 32;
    /// A loop was unrolled.
    pub const EXPANDED: u16 = 64;
    /// A fold changed the body.
    pub const CHANGED: u16 = 128;
    /// A structure walk was copied in.
    pub const WALK_COPIED: u16 = 256;
    /// The inliner's fold ran over copied calls.
    pub const FOLDED_INLINE: u16 = 512;
    /// The body builds an enum value.
    pub const VARIANTS: u16 = 1024;
    /// The body holds a vector value.
    pub const VECTORS: u16 = 2048;
    /// A copy's constructors were threaded to their arms.
    pub const THREADED: u16 = 4096;
    /// The cleanup folds (its [`super::Step::Fold`] runs).
    pub const FOLDING: u16 = 8192;

    /// The facts whose condition holds.
    #[must_use]
    pub fn of(pairs: &[(bool, u16)]) -> u16 {
        pairs.iter().filter(|p| p.0).fold(0, |m, p| m | p.1)
    }
}

/// When a step whose gate is on is worth running, by the body's facts
/// ([`fact`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dirty {
    /// Always.
    Always,
    /// When the body has every one of these facts.
    All(u16),
    /// When it has any of them.
    Any(u16),
}

impl Dirty {
    const fn holds(self, facts: u16) -> bool {
        match self {
            Self::Always => true,
            Self::All(m) => facts & m == m,
            Self::Any(m) => facts & m != 0,
        }
    }
}

/// One row of [`STEPS`].
#[derive(Debug)]
pub struct StepInfo {
    pub name: &'static str,
    pub origin: Origin,
    /// The inputs that must all hold for the step to run.
    pub gate: &'static [Input],
    /// The inputs the step's output reads besides its gate.
    pub reads: &'static [Input],
    pub dirty: Dirty,
}

macro_rules! steps {
    ($(
        $(#[$doc:meta])*
        $step:ident: $origin:ident, gate [$($gate:expr),*], reads [$($read:expr),*], $dirty:expr;
    )*) => {
        /// A step of the pipeline; its row in [`STEPS`] is its index.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Step {
            $($(#[$doc])* $step,)*
        }

        /// Every step, in the order a body meets them.
        pub static STEPS: &[StepInfo] = &[$(StepInfo {
            name: stringify!($step),
            origin: Origin::$origin,
            gate: &[$($gate),*],
            reads: &[$($read),*],
            dirty: $dirty,
        },)*];
    };
}

use Dirty::{All, Always, Any};
use Input::{Checked, Flag, Release, Verify};
use fact::{
    CHANGED, CLONE_READ, DECIDED, EXPANDED, FOLDED_INLINE, FOLDING, GENERIC, INLINED, INSTANCE,
    KNOWN, THREADED, VARIANTS, VECTORS, WALK_COPIED,
};

steps! {
    /// The template at the instance's arguments.
    Instantiate: Instance, gate [], reads [], Always;
    /// A generated structure walk or build at its shape.
    SharedStructure: Instance, gate [], reads [], Always;
    /// The instance's own capture modes.
    CopyCaptures: Instance, gate [], reads [], All(GENERIC);
    /// Closed calls rechosen at the instance's types.
    RechooseClosed: Inline, gate [], reads [], Always;
    PromoteInputs: Inline, gate [], reads [], Always;
    /// A `Copy` type's builtin `clone` as its copy.
    CloneCopy: Inline, gate [], reads [], Always;
    /// Concatenation pieces streamed into their consumer.
    StreamPieces: Inline, gate [Flag(flags::CONST_FOLD)], reads [], Always;
    /// Generated structure calls specialized.
    StructureCalls: Inline, gate [], reads [], Always;
    /// Declaration facts specialized.
    FactCalls: Inline, gate [], reads [], Always;
    /// Builtin copies a copied walk exposed.
    CloneCopyWalk: Inline, gate [], reads [], All(WALK_COPIED);
    /// The inliner.
    Inline: Inline, gate [],
        reads [Flag(flags::CONST_FOLD), Flag(flags::LOCAL_READERS), Flag(flags::SUMMARIES)],
        Always;
    /// Result guards no callee transfers through.
    PruneGuards: Cleanup, gate [], reads [], Always;
    /// Scalar replacement of an instance's inlined references.
    Sroa: Cleanup, gate [Flag(flags::SROA)], reads [], All(INSTANCE | INLINED);
    /// Inlined constructors sent to the arms that match them.
    KnownCtor: Cleanup, gate [Flag(flags::KNOWN_CTOR)], reads [], All(INLINED);
    /// Loops unrolled.
    Unroll: Cleanup, gate [Flag(flags::CONST_FOLD)], reads [], All(INSTANCE);
    /// Tests a dominating test decides.
    KnownVariant: Cleanup, gate [Flag(flags::CONST_FOLD)], reads [], All(INSTANCE);
    /// The constant fold.
    Fold: Cleanup, gate [Flag(flags::CONST_FOLD)], reads [], Always;
    /// The decisions generated calls made, without the full fold.
    Specialize: Cleanup, gate [], reads [], All(DECIDED);
    /// What decided tests and folds left unread.
    DiscardDead: Cleanup, gate [], reads [], Any(KNOWN | CLONE_READ | FOLDED_INLINE);
    /// Initializers an unrolled loop exposed.
    FoldInitializers: Cleanup, gate [], reads [], All(EXPANDED);
    /// Whole copies forwarded, and the dead allocations they leave.
    ForwardCopies: Cleanup, gate [Flag(flags::CONST_FOLD), Release], reads [],
        All(INSTANCE | INLINED);
    /// The capture facts of what is left.
    SettleCaptures: Cleanup, gate [], reads [], Any(INLINED | KNOWN | CHANGED | CLONE_READ);
    /// A copied walk's unread handle records.
    DropUnreadRecords: Cleanup, gate [], reads [], Any(INLINED | VARIANTS);
    /// Constant tag assignments.
    TagMap: Cleanup, gate [], reads [], Any(INSTANCE | FOLDING);
    /// The void continuation graph.
    Control: Cleanup, gate [], reads [], Always;
    /// Scalar replacement of a derived copy at its site.
    SiteSroa: Site, gate [Flag(flags::SROA)], reads [], Always;
    /// A copy's constructors threaded at its site.
    SiteKnownCtor: Site, gate [Flag(flags::KNOWN_CTOR)], reads [], Always;
    /// The fold of what threading exposed.
    SiteFold: Site, gate [Flag(flags::KNOWN_CTOR), Flag(flags::CONST_FOLD)], reads [],
        All(THREADED);
    /// Places rooted across pure calls.
    RootPureCalls: Own, gate [], reads [], Always;
    /// The ownership passes.
    Own: Own, gate [], reads [], Always;
    /// The census the later passes may only shrink.
    Census: Own, gate [Verify], reads [], Always;
    /// What the body's code says of its parameters.
    Summarize: Own, gate [Flag(flags::SUMMARIES)], reads [], Always;
    /// Bounds checks proved in range.
    Prove: Own, gate [], reads [Flag(flags::RELEASE_PROOFS), Release], Always;
    /// Conditional updates and two-way values as selects.
    Select: Own, gate [Flag(flags::SELECT)], reads [Release], Always;
    /// The owned verifier on the passes' output.
    VerifyOwned: Own, gate [Verify], reads [], Always;
    /// The exit set as statements.
    Elaborate: Own, gate [], reads [], Always;
    /// Vector values legalized for the target.
    SimdLegalize: Own, gate [], reads [], All(VECTORS);
    /// Calls lowered as tail calls.
    TailCalls: Own, gate [Flag(flags::TAIL_CALLS)], reads [Release], Always;
    /// The owned verifier on the elaborated form.
    VerifyElaborated: Own, gate [Verify], reads [], Always;
    /// The body passes' plans ([`crate::passes::plan`]).
    Plan: Collect, gate [Flag(flags::PLAN)], reads [], Always;
    /// Fact lookups proved and folded.
    FactProofs: Collect, gate [Flag(flags::FACT_PROOFS)], reads [], Always;
    /// Small read-only reference arguments passed by value.
    ArgPromote: Collect, gate [Flag(flags::ARG_PROMOTE)], reads [], Always;
    /// Emission, with its optimized forms and its arithmetic.
    Emit: Link, gate [],
        reads [Flag(flags::EMIT_OPTIMIZED), Flag(flags::MUL_DIVIDE),
            Release, Checked],
        Always;
}

impl Step {
    #[must_use]
    pub fn info(self) -> &'static StepInfo {
        &STEPS[self as usize]
    }
}

/// Every gate input of a build: the only way a step reads one.
#[derive(Clone, Copy, Debug)]
pub struct Gates {
    flags: u32,
    knobs: Knobs,
    profile: BuildProfile,
    checked: bool,
    verify: bool,
    /// [`Gates::key`], made once.
    key: Hash128,
}

/// The version of what the steps do: bump it with a change to a step's
/// output that the table does not show.
const VERSION: u32 = 1;

impl Gates {
    #[must_use]
    pub fn new(pipeline: &Pipeline, profile: BuildProfile, checked: bool, verify: bool) -> Self {
        Self {
            flags: pipeline.flags,
            knobs: pipeline.knobs,
            profile,
            checked,
            verify,
            key: Hash128::default(),
        }
        .keyed()
    }

    fn keyed(mut self) -> Self {
        self.key = self.compute_key();
        self
    }

    fn input(&self, i: Input) -> bool {
        match i {
            Input::Flag(f) => self.flags & f != 0,
            Input::Release => self.profile == BuildProfile::Release,
            Input::Checked => self.checked,
            Input::Verify => self.verify,
        }
    }

    /// Whether the build is checked: an input to emission, read outside
    /// the body steps too.
    #[must_use]
    pub fn checked(&self) -> bool {
        self.checked
    }

    /// Whether the owned verifier runs: the gate of the verifier steps,
    /// and of the cache-hit audit.
    #[must_use]
    pub fn verifies(&self) -> bool {
        self.verify
    }

    /// Whether link phase `phase` runs in this build.
    #[must_use]
    pub fn runs_phase(&self, phase: phases::Phase) -> bool {
        phase.info().gate.iter().all(|&i| self.input(i))
    }

    /// Input `i`, which link phase `phase` declares among its gate or its
    /// reads.
    #[must_use]
    pub fn phase_reads(&self, phase: phases::Phase, i: Input) -> bool {
        let info = phase.info();
        debug_assert!(
            info.gate.contains(&i) || info.reads.contains(&i),
            "phase {} reads {i:?}, which its row does not declare",
            info.name
        );
        self.input(i)
    }

    /// Whether `step` runs in this build.
    #[must_use]
    pub fn runs(&self, step: Step) -> bool {
        step.info().gate.iter().all(|&i| self.input(i))
    }

    /// Whether `step` runs on a body with `facts` ([`fact`]).
    #[must_use]
    pub fn runs_on(&self, step: Step, facts: u16) -> bool {
        self.runs(step) && step.info().dirty.holds(facts)
    }

    /// Input `i`, which `step` declares among its gate or its reads.
    #[must_use]
    pub fn reads(&self, step: Step, i: Input) -> bool {
        let info = step.info();
        debug_assert!(
            info.gate.contains(&i) || info.reads.contains(&i),
            "step {} reads {i:?}, which its row does not declare",
            info.name
        );
        self.input(i)
    }

    /// The knobs, which `step` reads.
    #[must_use]
    pub fn knobs(&self, step: Step) -> Knobs {
        debug_assert!(
            matches!(step, Step::Sroa | Step::Plan),
            "step {} reads the knobs",
            step.info().name
        );
        self.knobs
    }

    /// The key of every output a step makes: each gate input, and the
    /// table of steps itself, so a new input or a new, moved or regated
    /// step makes a new key.
    #[must_use]
    pub fn key(&self) -> Hash128 {
        self.key
    }

    fn compute_key(&self) -> Hash128 {
        let mut h = StableHasher::new("body-steps");
        h.u32(VERSION);
        for s in STEPS {
            h.str(s.name);
            h.u8(s.origin as u8);
            for list in [s.gate, s.reads] {
                h.len(list.len());
                for &i in list {
                    hash_input(&mut h, i);
                }
            }
            let (tag, mask) = match s.dirty {
                Dirty::Always => (0, 0),
                Dirty::All(m) => (1, m),
                Dirty::Any(m) => (2, m),
            };
            h.u8(tag);
            h.u16(mask);
        }
        for p in phases::PHASES {
            h.str(p.name);
            h.u8(p.segment as u8);
            for list in [p.gate, p.reads] {
                h.len(list.len());
                for &i in list {
                    hash_input(&mut h, i);
                }
            }
            h.len(p.then.len());
            for &t in p.then {
                h.u8(t as u8);
            }
            for word in [p.rounds, p.requires, p.forbids, p.establishes, p.clears] {
                h.u8(word);
            }
        }
        let Self {
            flags,
            knobs:
                Knobs {
                    max_insts,
                    max_depth,
                    cold_spill,
                },
            profile,
            checked,
            verify,
            key: _,
        } = *self;
        for word in [flags, max_insts, max_depth, cold_spill as u32] {
            h.u32(word);
        }
        h.u8(profile as u8);
        h.u8(u8::from(checked));
        h.u8(u8::from(verify));
        h.finish()
    }
}

fn hash_input(h: &mut StableHasher, i: Input) {
    let (tag, word) = match i {
        Input::Flag(f) => (0, f),
        Input::Release => (1, 0),
        Input::Checked => (2, 0),
        Input::Verify => (3, 0),
    };
    h.u8(tag);
    h.u32(word);
}

impl Default for Gates {
    /// The dev pipeline's gates, in a checked profile that is no checked
    /// build and does not verify.
    fn default() -> Self {
        Self::new(&crate::passes::DEV, BuildProfile::Checked, false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passes::{DEV, OPTIMIZED_WASMTIME};

    /// Every flag a pipeline may set, each gate input, and each knob
    /// changes the key: no input reaches a step without it.
    #[test]
    fn each_gate_input_changes_the_key() {
        let base = Gates::new(&DEV, BuildProfile::Checked, false, false);
        let mut seen = vec![base.key()];
        let mut flips: Vec<Gates> = Vec::new();
        for bit in 0..32 {
            if OPTIMIZED_WASMTIME.flags & (1 << bit) != 0 {
                flips.push(Gates {
                    flags: 1 << bit,
                    ..base
                });
            }
        }
        flips.push(Gates {
            profile: BuildProfile::Release,
            ..base
        });
        flips.push(Gates {
            checked: true,
            ..base
        });
        flips.push(Gates {
            verify: true,
            ..base
        });
        flips.push(Gates {
            knobs: OPTIMIZED_WASMTIME.knobs,
            ..base
        });
        for g in flips {
            let k = g.keyed().key();
            assert!(!seen.contains(&k), "{g:?} shares a key");
            seen.push(k);
        }
    }

    /// Every pipeline flag gates or is read by some step, so a flag no
    /// step names cannot be set unread.
    #[test]
    fn every_pipeline_flag_is_a_step_input() {
        for bit in 0..32 {
            let f = 1u32 << bit;
            if OPTIMIZED_WASMTIME.flags & f == 0 {
                continue;
            }
            let named = |gate: &[Input], reads: &[Input]| {
                gate.contains(&Input::Flag(f)) || reads.contains(&Input::Flag(f))
            };
            assert!(
                STEPS.iter().any(|s| named(s.gate, s.reads))
                    || phases::PHASES.iter().any(|p| named(p.gate, p.reads)),
                "flag {f} is no step's input"
            );
        }
    }

    /// Every pipeline's gates, checked and not, meet each phase's
    /// requirements in the table's order.
    #[test]
    fn the_phase_order_meets_every_requirement() {
        use crate::passes::{DEV, DEV_WASMTIME, OPTIMIZED};
        for p in [&DEV, &DEV_WASMTIME, &OPTIMIZED, &OPTIMIZED_WASMTIME] {
            for profile in [BuildProfile::Checked, BuildProfile::Release] {
                for checked in [false, true] {
                    let gates = Gates::new(p, profile, checked, true);
                    if let Err(e) = phases::order(&gates) {
                        panic!("{}: {e}", p.name);
                    }
                }
            }
        }
    }

    /// The properties follow the order: wide lowering before the fills
    /// it adds, and the tail calls last.
    #[test]
    fn properties_follow_the_order() {
        use phases::{Phase, prop};
        let gates = Gates::new(&DEV, BuildProfile::Checked, false, true);
        let order = phases::order(&gates);
        let Ok(order) = order else {
            panic!("the dev order: {order:?}")
        };
        assert_eq!(
            order.before(Phase::BulkLowerFill) & prop::WIDE_LOWERED,
            prop::WIDE_LOWERED
        );
        assert_eq!(order.before(Phase::WideLower) & prop::WIDE_LOWERED, 0);
        assert_eq!(order.after(Phase::WideLower) & prop::BULK_LOWERED, 0);
        assert_eq!(order.after(Phase::TailCalls) & prop::FINAL, prop::FINAL);
    }
}
