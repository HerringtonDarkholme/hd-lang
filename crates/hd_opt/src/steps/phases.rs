//! The link's Wasm cleanup phases (#3299): the [`super::Step::Emit`] step
//! of the body table, spelled out as one ordered sub-table. Each row names
//! its segment, the inputs that gate it, what runs after it when it changed
//! the function, how many times it may run again, and the properties of a
//! function it requires, forbids, establishes and clears, as LLVM's
//! `MachineFunctionProperties` do.
//!
//! [`order`] checks the requirements against the order, for a build's
//! gates, before a phase runs; `hd_wasm`'s verifier checks the properties
//! a body must have after each phase, in builds that verify
//! ([`super::Gates::verifies`]). Binaryen's pass runner validates the
//! module between passes under `--validate`, and Cranelift runs its
//! verifier after each pass under `enable_verifier`; here the verifier
//! runs on each function after each phase of the table, and the
//! properties come from the table, not from flags each pass sets.

use super::{Gates, Input};
use crate::passes::flags;

/// Properties of a function's body at a point of the table.
pub mod prop {
    /// No emission marker is left (`LoadAll`, `SpillBase`): every body
    /// is as `Module::define` takes it. Every phase requires it.
    pub const MARKERS_EXPANDED: u8 = 1;
    /// Its locals are shared (`opt::coalesce`).
    pub const COALESCED: u8 = 2;
    /// No signature is wider than `wide::WIDTH`.
    pub const WIDE_LOWERED: u8 = 4;
    /// Each bulk memory operation of an unknown or small length is a
    /// helper call or inline code.
    pub const BULK_LOWERED: u8 = 8;
    /// A marked call is a `return_call`, which ends its block.
    pub const FINAL: u8 = 16;
}

/// Where a phase runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    /// The optimized pipeline's segments, each run on every function
    /// between two whole-program steps, and reused from the store.
    Locals,
    Counts,
    Quiet,
    Tests,
    Rules,
    /// The lookup tables, one function after another.
    Tables,
    /// The dev pipeline's locals, where the optimized pipeline's segments
    /// are not.
    Share,
    /// Bulk memory and wide signatures, in every pipeline.
    Lower,
    /// The optimized rewrites on the final signatures.
    Final,
    /// Tail calls, the last step that edits code.
    Tail,
    /// Run only after another phase that changed the function.
    Cleanup,
}

/// One row of [`PHASES`].
#[derive(Debug)]
pub struct PhaseInfo {
    pub name: &'static str,
    pub segment: Segment,
    /// The inputs that must all hold for the phase to run.
    pub gate: &'static [Input],
    /// The inputs its output reads besides its gate.
    pub reads: &'static [Input],
    /// What runs after it, in order, when it changed the function: each
    /// one's own step, never its `then`.
    pub then: &'static [Phase],
    /// The most times it and its `then` run while it changes the function.
    pub rounds: u8,
    pub requires: u8,
    pub forbids: u8,
    pub establishes: u8,
    pub clears: u8,
}

macro_rules! phases {
    ($(
        $(#[$doc:meta])*
        $phase:ident: $segment:ident, gate [$($gate:expr),*], reads [$($read:expr),*],
            then [$($then:ident),*] $(x $rounds:literal)?,
            props ($requires:expr, $forbids:expr, $establishes:expr, $clears:expr);
    )*) => {
        /// A phase of the link; its row in [`PHASES`] is its index.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Phase {
            $($(#[$doc])* $phase,)*
        }

        /// Every phase by its index.
        const ALL: &[Phase] = &[$(Phase::$phase),*];

        /// Every phase, in the order a function meets them.
        pub static PHASES: &[PhaseInfo] = &[$(PhaseInfo {
            name: stringify!($phase),
            segment: Segment::$segment,
            gate: &[$($gate),*],
            reads: &[$($read),*],
            then: &[$(Phase::$then),*],
            rounds: phases!(@rounds $($rounds)?),
            requires: $requires,
            forbids: $forbids,
            establishes: $establishes,
            clears: $clears,
        },)*];
    };
    (@rounds) => { 1 };
    (@rounds $n:literal) => { $n };
}

use Input::Flag;
use prop::{BULK_LOWERED, COALESCED, FINAL, WIDE_LOWERED};

const OPT: Input = Flag(flags::EMIT_OPTIMIZED);
const DOUBLE: Input = Flag(flags::DOUBLE_ADD);

phases! {
    /// The constants each local holds, folded.
    FoldLocals: Locals, gate [OPT], reads [DOUBLE], then [], props (0, 0, 0, 0);
    /// The local rules.
    Locals: Locals, gate [OPT], reads [], then [], props (0, 0, 0, 0);
    /// Counts that cancel and counts of static data, gone.
    StaticCounts: Counts, gate [OPT], reads [], then [Locals], props (0, 0, 0, 0);
    /// Calls of functions that do nothing, gone.
    DropQuietCalls: Quiet, gate [OPT], reads [], then [Locals], props (0, 0, 0, 0);
    /// The count fast paths inlined.
    InlineCounts: Quiet, gate [OPT, Flag(flags::INLINE_COUNTS)], reads [], then [Locals],
        props (0, 0, 0, 0);
    /// A count's tests of null and static data.
    CountTests: Tests, gate [OPT], reads [], then [Locals, Callees], props (0, 0, 0, 0);
    /// Branches and labels that only fall through.
    Blocks: Rules, gate [OPT], reads [], then [Locals], props (0, 0, 0, 0);
    /// The constants of static words, folded.
    FoldStatic: Rules, gate [OPT], reads [DOUBLE], then [Locals, Blocks, Callees],
        props (0, 0, 0, 0);
    DeleteEmptyLoops: Rules, gate [OPT], reads [], then [Locals, Blocks], props (0, 0, 0, 0);
    /// Byte search loops as word searches; a loop's own temporary must
    /// keep its local.
    ByteSearches: Rules, gate [OPT], reads [], then [Locals, Blocks],
        props (0, COALESCED, 0, 0);
    /// The frame shrunk to what is stored in it; its base must keep its
    /// local.
    ShrinkFrame: Rules, gate [OPT], reads [], then [Locals, Blocks], props (0, COALESCED, 0, 0);
    /// Locals shared.
    Coalesce: Rules, gate [OPT], reads [], then [], props (0, 0, COALESCED, 0);
    /// Loop bounds versioned and loops peeled.
    VersionBounds: Rules, gate [OPT], reads [], then [Locals, Blocks, Coalesce],
        props (COALESCED, 0, 0, 0);
    /// Rule 15 across sets: twice, since the local rules after the first
    /// turn a leaf's sets whose last read went into drops, which the
    /// second takes back.
    BuriedDrops: Rules, gate [OPT], reads [], then [Locals] x 2, props (COALESCED, 0, 0, 0);
    /// Switches as lookup tables.
    Tables: Tables, gate [OPT], reads [], then [Locals, Coalesce], props (0, 0, 0, 0);
    /// The callee lists, from the code.
    Callees: Cleanup, gate [], reads [], then [], props (0, 0, 0, 0);
    /// Locals shared, where the optimized segments did not.
    ShareLocals: Share, gate [], reads [], then [], props (0, 0, COALESCED, 0);
    /// Bulk memory operations of an unknown or small length.
    BulkLower: Lower, gate [], reads [], then [], props (0, 0, BULK_LOWERED, 0);
    /// Wide signatures through the shadow stack, whose frames add fills.
    WideLower: Lower, gate [], reads [], then [], props (0, 0, WIDE_LOWERED, BULK_LOWERED);
    /// The wide frames' fills.
    BulkLowerFill: Lower, gate [], reads [], then [], props (WIDE_LOWERED, 0, BULK_LOWERED, 0);
    LoopBases: Final, gate [OPT], reads [], then [], props (WIDE_LOWERED | BULK_LOWERED, 0, 0, 0);
    FinalBlocks: Final, gate [OPT], reads [], then [], props (WIDE_LOWERED, 0, 0, 0);
    Fill: Final, gate [OPT], reads [], then [], props (WIDE_LOWERED, 0, 0, 0);
    Rotate: Final, gate [OPT], reads [], then [], props (WIDE_LOWERED, 0, 0, 0);
    MinMax: Final, gate [OPT], reads [], then [], props (WIDE_LOWERED, 0, 0, 0);
    /// Marked calls in tail position as `return_call`.
    TailCalls: Tail, gate [], reads [], then [], props (WIDE_LOWERED | BULK_LOWERED, 0, FINAL, 0);
}

impl Phase {
    #[must_use]
    pub fn info(self) -> &'static PhaseInfo {
        &PHASES[self as usize]
    }

    /// The phases of `segment`, in order.
    pub fn of(segment: Segment) -> impl Iterator<Item = Self> {
        (0..PHASES.len())
            .filter(move |&k| PHASES[k].segment == segment)
            .map(|k| ALL[k])
    }
}

const PHASES_LEN: usize = ALL.len();

/// The properties of a function at each point of the table.
#[derive(Clone, Copy, Debug)]
pub struct Order {
    /// Before and after each phase, for the gates; a phase whose gate is
    /// off leaves them as they were.
    before: [u8; PHASES_LEN],
    after: [u8; PHASES_LEN],
}

impl Order {
    /// What a function holds after `phase`, run or skipped.
    #[must_use]
    pub fn after(&self, phase: Phase) -> u8 {
        self.after[phase as usize]
    }

    /// What it holds when `phase` starts.
    #[must_use]
    pub fn before(&self, phase: Phase) -> u8 {
        self.before[phase as usize]
    }
}

/// The properties along the table for `gates`, from what emission
/// establishes ([`prop::MARKERS_EXPANDED`]); an error names the first
/// phase whose requirements the order does not meet.
///
/// # Errors
/// A phase that runs where a property it requires is missing, or one it
/// forbids holds.
pub fn order(gates: &Gates) -> Result<Order, String> {
    let mut held = prop::MARKERS_EXPANDED;
    let mut order = Order {
        before: [0; PHASES_LEN],
        after: [0; PHASES_LEN],
    };
    for (k, row) in PHASES.iter().enumerate() {
        order.before[k] = held;
        // A cleanup runs inside the phase that names it, whose own
        // properties hold for it.
        if row.segment != Segment::Cleanup && gates.runs_phase(ALL[k]) {
            if row.requires & !held != 0 || row.forbids & held != 0 {
                return Err(format!(
                    "phase {} runs where {:#x} holds, but requires {:#x} and forbids {:#x}",
                    row.name, held, row.requires, row.forbids
                ));
            }
            held = (held | row.establishes) & !row.clears;
            for then in row.then {
                held |= then.info().establishes;
            }
        }
        order.after[k] = held;
    }
    Ok(order)
}
