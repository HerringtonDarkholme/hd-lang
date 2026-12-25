#![forbid(unsafe_code)]
//! `hd_wasm`: the linear-memory backend (`crates/hd_wasm/DESIGN.md`
//! §23). Values live inline in Wasm linear memory and counted objects are
//! freed by reference counting. This is the sole code generator.
//!
//! [`build`] makes one whole program's module from collection's output:
//! every instance's TIR body becomes one function (`emit`), the runtime
//! pieces the compiler generates are helpers (`rt`), and `module` numbers
//! and encodes them. An optional `UnitStore` reuses emitted instance units;
//! [`build`] still links one whole program at a time.

/// Counts one emitter decision under a key (`tools/tasks/ledger.hd`): `"key"`
/// or a `format!` key, `if cond => key`, or `"key" += n`. Without the
/// `ledger` feature it expands to nothing.
macro_rules! ledger {
    (flush) => {{ #[cfg(feature = "ledger")] crate::ledger::flush() }};
    (if $on:expr => $a:literal else $($rest:tt)+) => {{
        #[cfg(feature = "ledger")]
        if $on { ledger!($a) } else { ledger!($($rest)+) }
    }};
    (if $on:expr => $($key:tt)+) => {{ #[cfg(feature = "ledger")] if $on { ledger!($($key)+) } }};
    ($key:literal += $n:expr) => {{ #[cfg(feature = "ledger")] crate::ledger::add($key, $n) }};
    ($($key:tt)+) => {{ #[cfg(feature = "ledger")] crate::ledger::add(&format!($($key)+), 1) }};
}

mod boundary;
mod bulk;
pub mod cost;
#[cfg(feature = "checked-report")]
mod count_audit;
mod count_tests;
mod cycle;
mod cycle_graph;
mod drive;
mod emit;
mod frame_referents;
mod layout;
#[cfg(feature = "ledger")]
mod ledger;
mod module;
mod op;
mod opt;
mod origins;
pub mod ported;
mod rt;
mod scan;
mod static_data;
pub use static_data::DataRank;
pub mod suspension_work;
mod tables;
mod tail;
mod task;
#[cfg(feature = "testing")]
pub mod testing;
use module::units;
mod verify;
pub mod views;
mod wide;
pub mod work;

use hd_base::{DefId, Hash128, InstId, StageResult};
use hd_mono::{Collected, ProgramEnv};
use hd_opt::steps::Gates;
use hd_tir::ir::Body;
use hd_types::{InternPool, Ty};

pub use boundary::package_module;
#[cfg(feature = "checked-report")]
pub use count_audit::resolve as resolve_count_audit;
pub use emit::{Settle, Settled, settled};
pub use module::{Session, Sym, shared_heap_pages};
pub use origins::{FunctionOrigins, InstructionOrigin, MappedModule, StaticData};
pub use rt::{DISPATCH_ARMS, Helper};

/// An intrinsic's lowering crosses a runtime boundary instead of being
/// ordinary local Wasm work. Shared by emission and inline costing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IntrinsicBoundary {
    Host,
    Vm,
}

#[must_use]
pub fn intrinsic_boundary(key: &str) -> Option<IntrinsicBoundary> {
    match key {
        "string_lower" | "string_upper" | "snapshot_update" => Some(IntrinsicBoundary::Host),
        "mem_grow" => Some(IntrinsicBoundary::Vm),
        _ => None,
    }
}

/// The entry behavior of the program a module runs
/// (`crates/hd_wasm/DESIGN.md` §15.4, "Init order").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A program with `main`: `hd.init` runs `inits` in order, each
    /// flagged one as a forbidden context, and `hd.poll` runs `main`'s
    /// instance `key`; `report` turns its result into the exit status.
    Main {
        main: DefId,
        key: Hash128,
        inits: Vec<(Hash128, bool)>,
        report: Option<Hash128>,
        /// A program that sends crossings to workers: `worker_serve` and its
        /// instance, which `hd.worker` runs in a worker instance after
        /// `hd.init` (`std-remote.workers.serve`).
        worker: Option<(DefId, Hash128)>,
        /// A program that runs steps in instances of their own:
        /// `step_serve` and its instance at the open row, which `hd.step`
        /// runs in a step instance after `hd.init`, with a context of the
        /// providers of `main`'s row (`std-remote.steps.serve`).
        step: Option<(DefId, Hash128)>,
    },
    /// A script (`module.init.script`): `hd.init` runs `before`, and
    /// `hd.poll` runs the script's first own init body `key`, then
    /// `after` (a flagged one as a forbidden context), and exits with 0.
    Script {
        init: DefId,
        key: Hash128,
        before: Vec<(Hash128, bool)>,
        after: Vec<(Hash128, bool)>,
        report: Option<Hash128>,
    },
    /// A test program (`crates/hd_wasm/DESIGN.md` §15.4):
    /// `hd.test.init(N)` runs the units group `N` reaches in `graph`, in
    /// unit order, each init a forbidden context, and `hd.test(N, ctx)`
    /// runs `cases[N]`, an item, its instance key and the report of its
    /// result, as `hd.poll` runs `main`.
    Tests {
        cases: Vec<(DefId, Hash128, Option<Hash128>)>,
        /// A test program that runs steps: `step_serve` and its instance
        /// at the open row. `hd.test.step(N, ctx)` runs it in a step
        /// instance after `hd.test.init`, with a context of the providers
        /// of `cases[N]`'s row (`cli.test.durable`).
        step: Option<(DefId, Hash128)>,
        /// Case items indexed once for entry-root membership queries.
        case_items: hd_base::HashSet<DefId>,
        /// Each unit's inits (a module cycle's), in run order: a unit
        /// runs after every unit it reaches.
        units: Vec<Vec<Hash128>>,
        /// The unit graph as `u32` words: per test module (group) an
        /// offset (`groups + 1` words from word 0), each group's root
        /// units, then per unit an offset (`units + 1` words from word
        /// `unit_offsets`) and each unit's direct dependencies. Every
        /// offset is a word index into `graph`.
        graph: Vec<u32>,
        unit_offsets: u32,
        /// The inits among `inits` of std's runtime modules, which
        /// checked mode's reset after a case never runs again (§23.24).
        runtime_inits: Vec<Hash128>,
    },
    /// A runtime scenario's program (`spec/conformance/README.md`,
    /// Runtime Scenarios): `main`'s entry as [`Entry::Main`] has it, with
    /// `hd.scenario.cleanup` calling `cleanup` when the module declares
    /// it, and every poll of `hold`'s suspension answering Pending
    /// without running its body (flagging the frame active when the
    /// flag is set).
    Scenario {
        main: DefId,
        key: Hash128,
        inits: Vec<(Hash128, bool)>,
        report: Option<Hash128>,
        cleanup: Option<Hash128>,
        hold: Option<(DefId, bool)>,
    },
    /// A REPL session's inputs, all in one module, which a host runs one
    /// after another in one instance: `hd.init.N` and `hd.poll.N` run
    /// input `N` as [`Entry::Script`]'s exports run a script, with no
    /// audit at its end, since its bindings outlive it. After an input
    /// that trapped or did not end with status 0, the host calls
    /// `hd.reset`, which clears the runtime state a trap leaves set, so
    /// the next input starts as the first did.
    Inputs(Vec<ReplInput>),
    /// Development-only fixture bodies, retained without executable exports.
    /// Every supplied instance and its suspension parts survive link pruning.
    Fixture { roots: Vec<Hash128> },
}

/// One input of [`Entry::Inputs`], as [`Entry::Script`] has a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplInput {
    pub number: u32,
    pub init: DefId,
    pub key: Hash128,
    pub before: Vec<(Hash128, bool)>,
    pub after: Vec<(Hash128, bool)>,
}

impl Entry {
    /// The poll entries whose rows supply root provider vtables (`rt::poll`).
    /// A step also uses its caller's context, already among these roots.
    #[must_use]
    pub fn provider_roots(&self) -> Vec<DefId> {
        match self {
            Self::Main {
                main, worker, step, ..
            } => std::iter::once(*main)
                .chain(worker.iter().chain(step).map(|(def, _)| *def))
                .collect(),
            Self::Scenario { main, .. } => vec![*main],
            Self::Script { init, .. } => vec![*init],
            Self::Tests { cases, step, .. } => cases
                .iter()
                .map(|(def, _, _)| *def)
                .chain(step.iter().map(|(def, _)| *def))
                .collect(),
            Self::Inputs(inputs) => inputs.iter().map(|i| i.init).collect(),
            Self::Fixture { .. } => Vec::new(),
        }
    }

    /// Whether the polls of `item`'s suspensions are held, and whether
    /// a held poll flags the frame active.
    #[must_use]
    pub fn held(&self, item: DefId) -> Option<bool> {
        match self {
            Entry::Scenario {
                hold: Some((def, active)),
                ..
            } if *def == item => Some(*active),
            _ => None,
        }
    }

    /// Whether `item` is a root of the entry that only the entry calls:
    /// `main`, or a test case.
    #[must_use]
    pub fn root(&self, item: DefId) -> bool {
        work::entry_roots(1);
        match self {
            Entry::Main { main, .. } | Entry::Scenario { main, .. } => *main == item,
            Entry::Tests { case_items, .. } => case_items.contains(&item),
            Entry::Script { .. } | Entry::Inputs(_) | Entry::Fixture { .. } => false,
        }
    }
}

/// WebAssembly extensions available to instruction selection. Raw Wasm
/// defaults to the baseline, independently of optimizer tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasmFeatures {
    /// The target implements the wide arithmetic proposal.
    pub wide_arithmetic: bool,
}

impl WasmFeatures {
    /// Extensions guaranteed by a fixed engine.
    #[must_use]
    pub const fn for_target(target: hd_base::EngineTarget) -> Self {
        Self {
            wide_arithmetic: matches!(target, hd_base::EngineTarget::Wasmtime),
        }
    }

    /// The complete feature set for artifact and unit keys.
    #[must_use]
    pub fn bits(self) -> u8 {
        let Self { wide_arithmetic } = self;
        u8::from(wide_arithmetic)
    }
}

/// What [`build`] reads: the program's instances in content order, with
/// each one's TIR body and collection's call targets.
/// [`Input::shim`].
pub type ShimFn<'a> = dyn Fn(
        Ty,
        hd_layout::shims::Shim,
        hd_layout::shims::Portion,
        bool,
    ) -> StageResult<(
        hd_layout::shims::Count,
        Hash128,
        Option<std::sync::Arc<Body>>,
    )> + Sync
    + 'a;

/// What emission and the link read of the build's gates, each by the
/// step or phase that reads it ([`hd_opt::steps`]).
pub(crate) trait Reads {
    fn gates(&self) -> &Gates;

    /// The release profile: integer arithmetic wraps and shift counts
    /// are masked (`types.arith.release`), and function names go in
    /// `hd.names` (`crates/hd_wasm/DESIGN.md` §15.9).
    fn release(&self) -> bool {
        use hd_opt::steps::{Input, Step};
        self.gates().reads(Step::Emit, Input::Release)
    }

    /// The optimized pipeline, independently of arithmetic and
    /// count-auditing profiles: whole-program decoder proofs and the
    /// link's optimized phases run only here.
    fn optimized(&self) -> bool {
        use hd_opt::steps::{Input, Step};
        self.gates().reads(
            Step::Emit,
            Input::Flag(hd_opt::passes::flags::EMIT_OPTIMIZED),
        )
    }

    /// Whether the pipeline promotes arguments (`arg_promote`,
    /// `crates/hd_wasm/DESIGN.md` §23.40): emission then reads a local's
    /// value for a primitive comparison's reference to it.
    fn promote_args(&self) -> bool {
        self.gates().runs(hd_opt::steps::Step::ArgPromote)
    }

    /// Whether a nonnegative 32-bit dividend's division by a constant is
    /// a 64-bit multiply and shift (`hd_opt::passes::flags::MUL_DIVIDE`).
    fn mul_divide(&self) -> bool {
        use hd_opt::steps::{Input, Step};
        self.gates()
            .reads(Step::Emit, Input::Flag(hd_opt::passes::flags::MUL_DIVIDE))
    }
}

impl Reads for Input<'_> {
    fn gates(&self) -> &Gates {
        &self.gates
    }
}

#[derive(Clone)]
pub struct Input<'a> {
    pub pool: &'a InternPool,
    pub env: &'a (dyn ProgramEnv + Sync),
    /// What counting a type takes, and its retain or release shim
    /// (`hd_layout::shims`), made once per run: `None` when it counts
    /// nothing or one address.
    pub shim: &'a ShimFn<'a>,
    /// The lang items whose instances count shims are: the retain of a
    /// value and the release of one.
    pub shim_items: (DefId, DefId),
    /// An item's stable path, for function names.
    pub path: &'a (dyn Fn(DefId) -> String + Sync),
    /// The rank of an item's package, which orders the static data its
    /// instances name ([`DataRank`]).
    pub data_rank: &'a (dyn Fn(DefId) -> DataRank + Sync),
    /// Declared package host roots, and identities for their returned handles.
    pub package_host: &'a (dyn Fn(DefId) -> Option<hd_host_abi::schema::Identity> + Sync),
    pub package_trait: &'a (dyn Fn(DefId) -> Option<hd_host_abi::schema::Identity> + Sync),
    pub package_selectors: &'a (dyn Fn(DefId) -> Vec<String> + Sync),
    /// The C table of a package host root bound to a C provider
    /// (`module.host.package.c-types`), whose methods lower as C calls.
    pub package_c: &'a (dyn Fn(DefId) -> Option<hd_host_abi::c::Table> + Sync),
    pub collected: &'a Collected,
    /// The instances in content order (`InstanceTable::content_order`).
    pub order: &'a [InstId],
    /// Each instance's TIR body, by instance: its instance body (a
    /// default argument's or a plan's), its supplied body, or its item's.
    pub body: &'a (dyn Fn(InstId) -> Option<&'a Body> + Sync),
    /// Each instance's settled boundary ([`settled`]), with what settling
    /// it read.
    pub boundary: &'a (dyn Fn(InstId) -> Option<Settle> + Sync),
    /// The private `std.num` implementations of floating power and
    /// remainder, which Wasm has no native instructions for.
    pub float_ops: FloatOps,
    /// The known `std.core.Result` declaration, whose package host values
    /// cross as a result (`hd_host_abi::schema::Value::Result`).
    pub result: DefId,
    pub entry: Entry,
    /// The build's gates, which emission and the link read by step and
    /// phase ([`hd_opt::steps`]): the profile, the pipeline's flags and
    /// whether bodies are verified between phases.
    pub gates: Gates,
    /// The required std runtime instances used by allocation and counting.
    pub runtime: Runtime,
    /// The `std.rt.host_provider` instance per entry row key whose host
    /// provider is installed behind a reference (`req.ref.host.reference-values`).
    /// Features of the engine selected for this module.
    pub features: WasmFeatures,
    pub host_refs: &'a [(Ty, Hash128)],
    /// The facts the ownership passes read (`hd_tir::own::OwnCx`). Every
    /// body went through the passes (`hd_tir::own`), so emission lowers
    /// their read modes, `Drop`s and exit sets and decides no count itself
    /// (`docs/compiler/tir-v2.md`, "The ownership passes"); from these
    /// facts it learns
    /// which use consumes each value (`hd_tir::own::consumers`).
    pub own_cx: &'a (dyn hd_tir::own::OwnCx + Sync),
    /// The whole-program scan (`hd_opt::whole::mutation_targets`): concrete
    /// types whose existing heap objects can be written, or `None` when any
    /// may. Called only for closed-world optimized release links.
    pub mutation_targets: &'a (dyn Fn() -> Option<hd_base::HashSet<Ty>> + Sync),
    /// The flag methods on a call cycle (`hd_opt::whole::coinductive_flags`,
    /// `annot.bound.recursive.flag`): each one's code answers a call made
    /// while the same instance is evaluating with `true`.
    pub coinductive_flags: &'a hd_base::HashSet<Hash128>,
    /// The bang instances that complete at once
    /// (`hd_opt::whole::completes_at_once`, #2419): a bang call of one is
    /// a plain call of its body, not a suspension point.
    pub ready: &'a hd_base::HashSet<Hash128>,
    /// Closed-world drive methods for which every possible target completes at once.
    pub ready_slots: &'a hd_base::HashSet<DefId>,
    /// The store of emitted units a dev link reads and fills (#2423),
    /// `None` where a link may not share one.
    pub units: Option<&'a dyn UnitStore>,
    /// The ported emitter that makes this link's units, where the build
    /// selects one ([`ported`], #3384).
    pub ported: Option<&'a dyn ported::Emitter>,
}

/// The store of emitted units (#2423): what one instance's emission made,
/// kept between links, as rustc keeps a codegen unit's work product. Every
/// input of a unit's emission is in its key, in the instances it reads,
/// or in what it reads of other bodies' summaries and checked bodies,
/// which the store records ([`UnitStore::record`]) and checks again
/// (`crates/hd_wasm/DESIGN.md` §23.41).
pub trait UnitStore: Sync {
    /// What every unit's key holds of the run: the toolchain, the
    /// pipeline and profile, and the root's settings. Not the program's
    /// declarations: each unit is keyed on the ones it reaches
    /// ([`UnitStore::decls`]).
    fn fingerprint(&self) -> Hash128;
    /// The hash of everything instance `id`'s body holds but its node
    /// indices (`hd_tir::wire::content_hash`), as emission reads it, and
    /// every declaration the body names, with its ancestors. The key
    /// supplies the concrete instance's arguments and their declarations.
    fn body_hash(&self, id: InstId, args: hd_types::TyList) -> Option<(Hash128, Vec<DefId>)>;
    /// The hash of every non-std declaration that `defs` and the
    /// declarations `tys` name reach (each declaration's record, the
    /// declarations it names, and the impls that name it), by stable
    /// path: what a unit's emission can read of the program's
    /// declarations. `None` when one has no record the store can hash.
    fn decls(&self, defs: &[DefId], tys: &[Ty]) -> Option<Hash128>;
    /// The unit stored under `key`: the reads it recorded, its types and
    /// its bytes. `known` are types the key pins, which the entry names
    /// by position instead of writing them (`hd_types::wire::TableWriter::knowing`):
    /// an instance's type arguments, or a count shim's type and its
    /// parts. `put` and `get` of one key pass the same list.
    fn get(&self, key: Hash128, known: &[Ty]) -> Option<StoredUnit>;
    fn put(&self, key: Hash128, unit: &StoredUnit, known: &[Ty]);
    /// Runs `f`, recording what it reads of other bodies through the
    /// environment (a release summary, a checked body), each with its
    /// answer; `None` when it cannot be stored.
    fn record(&self, f: &mut dyn FnMut()) -> SummaryReads;
    /// Adds `reads`, which [`UnitStore::record`] gave on this link, to the
    /// recording running on this thread: a fact shared between units, made
    /// by the first that asks, is read by each.
    fn absorb(&self, reads: Option<&[u8]>);
    /// Whether every read in `reads` still has its recorded answer.
    fn unchanged(&self, reads: &[u8]) -> bool;
    /// Whether each reused unit is emitted again and compared, as the
    /// TIR verifier's policy says (rustc's `-Z incremental-verify-ich`).
    fn verify(&self) -> bool;
    /// What the link did: the item paths of the units it emitted, in
    /// emission order, and how many it took from the store.
    fn report(&self, emitted: Vec<String>, reused: usize);
    /// A function's finish stored under `key` (`module::memo`): its
    /// segments' summaries and answers, and the finished function.
    fn finished(&self, key: Hash128) -> Option<Vec<u8>>;
    fn put_finished(&self, key: Hash128, bytes: &[u8]);
    /// Replace this program's previous object pack as a unit.
    fn put_object_pack(&self, key: Hash128, bytes: &[u8]);
    /// What the finish did: the names of the functions that ran their
    /// segments, and how many it took from the store.
    fn report_finished(&self, ran: Vec<String>, reused: usize);
    /// What a dev link's object cache did: the names of the functions
    /// whose objects it made, and how many it took from the store.
    fn report_objects(&self, made: Vec<String>, reused: usize);
    /// The loan facts pack stored under `key` (`emit::loan_facts`): its
    /// bytes, and the types they name by number, which the store keeps as
    /// `hd_types::wire` tables, as a unit's.
    fn loan_pack(&self, key: Hash128) -> Option<(Vec<u8>, Vec<Ty>)>;
    fn put_loan_pack(&self, key: Hash128, bytes: &[u8], tys: &[Ty]);
    /// What the link's loan facts did: the item paths of the instances
    /// whose facts it derived, and how many it took from the store.
    fn report_loans(&self, derived: Vec<String>, reused: usize);
    /// Which program the link makes, across runs: its root package's
    /// identity and its entry. A dev link's object pack is kept under it,
    /// so two programs whose exports agree keep packs of their own.
    fn program(&self) -> Hash128;
}

/// One stored unit ([`UnitStore`]).
pub struct StoredUnit {
    /// Each other instance its emission read, by key, and that
    /// instance's content hash then, sorted by key.
    pub reads: Vec<(Hash128, Hash128)>,
    pub tys: Vec<Ty>,
    pub bytes: Vec<u8>,
    /// What its emission read of other bodies ([`UnitStore::record`]).
    pub summaries: Vec<u8>,
}

impl StoredUnit {
    /// What the emission of the unit stored at `key` read: the key, each
    /// instance it read and what it read of other bodies. The unit store
    /// takes a unit while these are unchanged, so they name its body, as
    /// its key alone does not: an emission again under the same key reads
    /// other answers. Cost: O(reads + summaries).
    #[must_use]
    pub fn emission(&self, key: Hash128) -> Hash128 {
        let mut h = hd_base::StableHasher::new("unit-emission");
        h.hash(key);
        h.len(self.reads.len());
        for &(inst, content) in &self.reads {
            h.hash(inst);
            h.hash(content);
        }
        h.bytes(&self.summaries);
        h.finish()
    }
}

/// What a step of the link read of other bodies ([`UnitStore::record`]),
/// encoded by the store; `None` where it may not be stored.
pub type SummaryReads = Option<std::sync::Arc<[u8]>>;

/// Runs `f`, recording its reads when the link has a unit store. A store
/// that does not run `f` leaves it unrecorded, so its result is never
/// stored.
pub(crate) fn recorded<T>(input: &Input<'_>, mut f: impl FnMut() -> T) -> (T, SummaryReads) {
    let Some(store) = input.units else {
        return (f(), None);
    };
    let mut out = None;
    let reads = store.record(&mut || out = Some(f()));
    match out {
        Some(value) => (value, reads),
        None => (f(), None),
    }
}

/// [`UnitStore::absorb`] of `reads`, when the link has a unit store.
pub(crate) fn absorb(input: &Input<'_>, reads: &SummaryReads) {
    if let Some(store) = input.units {
        store.absorb(reads.as_deref());
    }
}

/// The most bytes `std.rt.memory`'s `room` gives one room, its
/// `ROOM_BYTES`: the block's pages, with the 128 KiB the allocator keeps,
/// fit a 4 GiB heap. A test in `hd_driver` compares the two.
pub const ROOM_BYTES: u64 = 0xfffe_0000;

/// The std module whose functions emitted code calls by key, and their
/// names: the driver roots them for this backend ([`Runtime`]).
pub const RUNTIME_MODULE: &str = "std.rt.alloc";
pub const RUNTIME_FNS: [&str; 9] = [
    "alloc",
    "free",
    "retain",
    "release",
    "retain_known",
    "release_known",
    "free_block",
    "release_acyclic",
    "release_known_acyclic",
];

/// The checked runtime (`crates/hd_wasm/DESIGN.md` §23.24): the same nine
/// functions over the allocator, then the two the exit audit calls and the
/// two count totals the entry exports.
pub const CHECKED_MODULE: &str = "std.rt.checked";
/// The checked report's hooks, linked only when a checked build asks for
/// its report (`report`): a build that does not emits what a compiler
/// without the `checked-report` feature emits (#2308).
pub const REPORT_MODULE: &str = "std.rt.checked_report";
pub const CHECKED_FNS: &[&str] = &[
    "allocate",
    "free",
    "retain",
    "release",
    "retain_known",
    "release_known",
    "free_acyclic",
    "release_acyclic",
    "release_known_acyclic",
    "live",
    "audit",
    "retained",
    "released",
];

/// [`REPORT_MODULE`]'s functions, in [`Report`]'s order.
#[cfg(feature = "checked-report")]
const REPORT_FNS: &[&str] = &[
    "collected",
    "pointer",
    "length",
    "count_mark",
    "count_mark_generated",
    "count_observe",
    "count_header",
    "count_escape",
    "count_escape_range",
    "count_pairs_pointer",
    "count_pairs_length",
];
#[cfg(not(feature = "checked-report"))]
const REPORT_FNS: &[&str] = &[];

/// Checked-only metrics, then the quarantine's drain, follow the ordinary
/// checked entry points. Keep these at the end so optional reporter hooks
/// retain their existing slots.
pub const CHECKED_METRICS_FNS: [&str; 6] = [
    "observe_unique",
    "unique_checks",
    "no_op_counts",
    "skipped_test",
    "skipped_tests",
    "drain_quarantine",
];

/// The cycle collector (`crates/hd_wasm/DESIGN.md` §23.28), which both
/// runtimes link, including shared-owner `release` and tracing `visit`.
pub const CYCLE_MODULE: &str = "std.rt.cycle";
pub const CYCLE_FNS: [&str; 8] = [
    "collect",
    "due",
    "opaque",
    "visit",
    "marking",
    "adopt_deferred",
    "unregister",
    "release",
];

/// The shared-loan spill (`docs/compiler/ownership.md#the-mechanism-in-detail-formerly-e2`),
/// which both runtimes link: emitted code calls `loan_share` and
/// `loan_unshare` at a full inline count, and `loan_shared` to read the
/// exact count there.
pub const LOAN_MODULE: &str = "std.rt.loan";
pub const LOAN_FNS: [&str; 3] = ["loan_share", "loan_unshare", "loan_shared"];

/// The ordinary std implementations of floating operators absent from Wasm.
/// Collection reaches each through a corresponding operator or source call.
pub const FLOAT_MODULE: &str = "std.num";
pub const FLOAT_POW_F64: &str = "float_pow_f64";
pub const FLOAT_REM_F64: &str = "float_rem_f64";
pub const FLOAT_POW_F32: &str = "libm_powf";

/// Collected floating operators' instance keys; unused implementations are absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatOps {
    pub pow: Option<Hash128>,
    pub rem: Option<Hash128>,
    pub pow_f32: Option<Hash128>,
}

/// The runtime module a build links: the checked one in checked mode.
#[must_use]
pub const fn runtime_module(checked: bool) -> &'static str {
    if checked {
        CHECKED_MODULE
    } else {
        RUNTIME_MODULE
    }
}

/// The names of [`runtime_module`]'s functions that emitted code calls.
#[must_use]
pub const fn runtime_fns(checked: bool) -> &'static [&'static str] {
    if checked { CHECKED_FNS } else { &RUNTIME_FNS }
}

/// Every runtime function that emitted code calls, as `(module, name)`:
/// [`runtime_fns`] of [`runtime_module`], the report's hooks when a
/// checked build asks for its `report` (and the `checked-report` feature
/// has them), checked metrics when checked, then the collector's
/// [`CYCLE_FNS`], then the allocator metadata/class paths, `block_of` and
/// `block_bytes`, then the spill's [`LOAN_FNS`].
/// [`Runtime::from_keys`] reads their keys in this order.
#[must_use]
pub fn runtime_items(checked: bool, report: bool) -> Vec<(&'static str, &'static str)> {
    let module = runtime_module(checked);
    runtime_fns(checked)
        .iter()
        .map(|n| (module, *n))
        .chain(
            (checked && report)
                .then_some(REPORT_FNS)
                .into_iter()
                .flatten()
                .map(|n| (REPORT_MODULE, *n)),
        )
        .chain(
            checked
                .then_some(CHECKED_METRICS_FNS)
                .into_iter()
                .flatten()
                .map(|n| (CHECKED_MODULE, n)),
        )
        .chain(CYCLE_FNS.iter().map(|n| (CYCLE_MODULE, *n)))
        .chain([
            (RUNTIME_MODULE, "metadata"),
            (RUNTIME_MODULE, "alloc_class"),
            (RUNTIME_MODULE, "block_of"),
            (RUNTIME_MODULE, "block_bytes"),
        ])
        .chain(LOAN_FNS.iter().map(|n| (LOAN_MODULE, *n)))
        .collect()
}

/// The instance keys of the runtime functions that emitted code calls
/// (`crates/hd_wasm/DESIGN.md` §23.16): the allocator and the counts, the
/// collector's, and in checked mode the audit's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Runtime {
    pub alloc: Hash128,
    pub free: Hash128,
    pub retain: Hash128,
    pub release: Hash128,
    pub retain_known: Hash128,
    pub release_known: Hash128,
    pub block_of: Hash128,
    pub block_bytes: Hash128,
    pub cycle: Cycle,
    pub acyclic: Acyclic,
    pub loan: Loan,
    pub checked: Option<Checked>,
    /// Private constant-class allocator entry points, unused by checked code.
    pub small: SmallAlloc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmallAlloc {
    pub metadata: Hash128,
    pub alloc: Hash128,
}

/// The shared-loan spill's functions ([`LOAN_FNS`]): `share(header)` and
/// `unshare(header)` begin and end a shared loan at a full inline count,
/// and `shared(header)` is the exact count there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loan {
    pub share: Hash128,
    pub unshare: Hash128,
    pub shared: Hash128,
}

/// The runtime's free and releases without collector hooks, which a
/// program links in place of [`Runtime`]'s when none of its objects takes
/// part in cycle collection (`crates/hd_wasm/DESIGN.md` §23.28), so
/// it links no `std.rt.cycle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Acyclic {
    pub free: Hash128,
    pub release: Hash128,
    pub release_known: Hash128,
}

/// The cycle collector's functions (`crates/hd_wasm/DESIGN.md` §23.28):
/// `collect(trace, release, free)`, `due()`, whether a collection is due,
/// `opaque(address)`, which marks a new frame as never entered, and
/// `visit(address)`, which takes a reference that traced glue releases, and
/// `marking()`, whether a collection traces release glue only to mark or
/// scan, when glue changes nothing but through its releases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cycle {
    pub collect: Hash128,
    /// Claims ended workers' unjoined candidates before collection, only
    /// in a program whose reachable code starts threads.
    pub adopt_deferred: Hash128,
    pub due: Hash128,
    pub opaque: Hash128,
    pub visit: Hash128,
    /// Resolves one arbitrary address for either counting or collector tracing.
    pub release: Hash128,
    pub marking: Hash128,
    /// Removes a buffer from the sender's candidate roots at a crossing.
    pub unregister: Hash128,
}

/// The checked runtime's audit functions (`crates/hd_wasm/DESIGN.md`
/// §23.24): `live()`, the blocks allocated and not yet freed, and
/// `audit(expected)`, which panics unless that is `expected`; `retained()`
/// and `released()`, the counts added and taken so far, which the entry
/// exports as `hd.retained` and `hd.released` for measuring elision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checked {
    pub live: Hash128,
    pub audit: Hash128,
    pub retained: Hash128,
    pub released: Hash128,
    pub observe_unique: Hash128,
    pub unique_checks: Hash128,
    pub no_op_counts: Hash128,
    pub skipped_test: Hash128,
    pub skipped_tests: Hash128,
    /// `drain_quarantine()`, which gives every quarantined block back to
    /// the allocator: a thread's last step before its heap retires.
    pub drain_quarantine: Hash128,
    /// The report's hooks, when the build asked for its report.
    pub report: Option<Report>,
}

/// [`REPORT_MODULE`]'s hooks: the collector's report and the count audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub collected: Hash128,
    pub pointer: Hash128,
    pub length: Hash128,
    pub count_audit: CountAudit,
}

/// Checked-only runtime hooks. Each address observer returns its address
/// unchanged, so inserting it preserves the surrounding Wasm stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CountAudit {
    pub mark: Hash128,
    pub generated: Hash128,
    pub observe: Hash128,
    pub header: Hash128,
    pub escape: Hash128,
    pub escape_range: Hash128,
    pub pointer: Hash128,
    pub length: Hash128,
}

impl Runtime {
    /// The checked report's hooks, when this checked build links them.
    #[must_use]
    pub fn report(&self) -> Option<Report> {
        self.checked.and_then(|c| c.report)
    }

    /// The runtime from each of [`runtime_items`]' instance keys, in
    /// order, when collection reached them all.
    #[must_use]
    pub fn from_keys(keys: &[Option<Hash128>]) -> Option<Runtime> {
        let keys: Vec<Hash128> = keys.iter().copied().collect::<Option<_>>()?;
        let (keys, [share, unshare, shared]) = keys.split_last_chunk::<3>()?;
        let (keys, [metadata, alloc_class, block_of, block_bytes]) =
            keys.split_last_chunk::<4>()?;
        let (counts, rest) = keys.split_first_chunk::<9>()?;
        let base = CHECKED_FNS.len() - 9 + CHECKED_METRICS_FNS.len();
        let (checked, rest) = match rest.len() {
            n if n == CYCLE_FNS.len() => (None, rest),
            n if n == CYCLE_FNS.len() + base || n == CYCLE_FNS.len() + base + REPORT_FNS.len() => {
                let (c, rest) = rest.split_at(n - CYCLE_FNS.len());
                // The report's hooks follow the audit's four.
                let report = (c.len() > base).then(|| Report {
                    collected: c[4],
                    pointer: c[5],
                    length: c[6],
                    count_audit: CountAudit {
                        mark: c[7],
                        generated: c[8],
                        observe: c[9],
                        header: c[10],
                        escape: c[11],
                        escape_range: c[12],
                        pointer: c[13],
                        length: c[14],
                    },
                });
                (
                    Some(Checked {
                        live: c[0],
                        audit: c[1],
                        retained: c[2],
                        released: c[3],
                        observe_unique: c[c.len() - 6],
                        unique_checks: c[c.len() - 5],
                        no_op_counts: c[c.len() - 4],
                        skipped_test: c[c.len() - 3],
                        skipped_tests: c[c.len() - 2],
                        drain_quarantine: c[c.len() - 1],
                        report,
                    }),
                    rest,
                )
            }
            _ => return None,
        };
        let [
            collect,
            due,
            opaque,
            visit,
            marking,
            adopt_deferred,
            unregister,
            cycle_release,
        ] = *rest
        else {
            return None;
        };
        let [
            alloc,
            free,
            retain,
            release,
            retain_known,
            release_known,
            acyclic_free,
            acyclic_release,
            acyclic_release_known,
        ] = *counts;
        Some(Runtime {
            alloc,
            free,
            retain,
            release,
            retain_known,
            release_known,
            block_of: *block_of,
            block_bytes: *block_bytes,
            small: SmallAlloc {
                metadata: *metadata,
                alloc: *alloc_class,
            },
            cycle: Cycle {
                collect,
                adopt_deferred,
                due,
                opaque,
                visit,
                release: cycle_release,
                marking,
                unregister,
            },
            acyclic: Acyclic {
                free: acyclic_free,
                release: acyclic_release,
                release_known: acyclic_release_known,
            },
            loan: Loan {
                share: *share,
                unshare: *unshare,
                shared: *shared,
            },
            checked,
        })
    }
}

/// Builds the program's module, or says which construct the linear
/// backend does not lower yet.
pub fn build(input: &Input<'_>) -> StageResult<Vec<u8>> {
    // Every layout and walk the link asks for is computed once.
    layout::cached(|| link(input, false, None, None)).map(|mapped| mapped.wasm)
}

/// Builds the same module bytes as [`build`], with instruction origins separately.
pub fn build_with_origins(input: &Input<'_>) -> StageResult<MappedModule> {
    layout::cached(|| link(input, true, None, None))
}

/// Builds a REPL base and records the symbols its later modules can import.
/// The ordinary program entry points never expose this private ABI.
pub fn build_session_base(
    input: &Input<'_>,
    track_origins: bool,
) -> StageResult<(MappedModule, Session)> {
    let mut session = Session::default();
    let mapped = layout::cached(|| link(input, track_origins, Some(&mut session), None))?;
    Ok((mapped, session))
}

/// Builds an extension importing the previous modules' initialized storage.
pub fn build_session_extension(
    input: &Input<'_>,
    previous: &Session,
    track_origins: bool,
) -> StageResult<(MappedModule, Session)> {
    let mut session = Session::default();
    let mapped = layout::cached(|| link(input, track_origins, Some(&mut session), Some(previous)))?;
    Ok((mapped, session))
}

/// Every entry point runs this link with the same layout cache. At its
/// end, still inside the cache, the self-host harness's recording of
/// what it laid out (`hd_layout::replay`): one relaxed load when off,
/// nothing without that crate's `testing` feature.
fn link(
    input: &Input<'_>,
    track_origins: bool,
    session: Option<&mut Session>,
    previous: Option<&Session>,
) -> StageResult<MappedModule> {
    #[cfg(not(feature = "testing"))]
    let linked = link_prepared(input, track_origins, session, previous);
    #[cfg(feature = "testing")]
    let linked = link_hooked(input, track_origins, session, previous);
    hd_layout::replay::link_done(input.pool, input.env);
    linked
}

/// [`link`], with the testing hook's final TIR in place of the input's.
#[cfg(feature = "testing")]
fn link_hooked(
    input: &Input<'_>,
    track_origins: bool,
    session: Option<&mut Session>,
    previous: Option<&Session>,
) -> StageResult<MappedModule> {
    let Some(transformed) = testing::emit::transformed_bodies(input) else {
        return link_prepared(input, track_origins, session, previous);
    };
    // Replace final TIR before shared body facts and its ownership boundary.
    // The hook's local input keeps both consistent throughout emission.
    let body = |id| transformed.get(&id).or_else(|| (input.body)(id));
    let boundary = |id| {
        if transformed.contains_key(&id) {
            None
        } else {
            (input.boundary)(id)
        }
    };
    let test_input = Input {
        pool: input.pool,
        env: input.env,
        shim: input.shim,
        shim_items: input.shim_items,
        path: input.path,
        data_rank: input.data_rank,
        package_host: input.package_host,
        package_trait: input.package_trait,
        package_selectors: input.package_selectors,
        package_c: input.package_c,
        collected: input.collected,
        order: input.order,
        body: &body,
        boundary: &boundary,
        float_ops: input.float_ops,
        result: input.result,
        entry: input.entry.clone(),
        gates: input.gates,
        runtime: input.runtime,
        features: input.features,
        host_refs: input.host_refs,
        own_cx: input.own_cx,
        mutation_targets: input.mutation_targets,
        coinductive_flags: input.coinductive_flags,
        ready: input.ready,
        ready_slots: input.ready_slots,
        // The store's body hashes are of the bodies before the hook.
        units: None,
        // Nor does the ported emitter see the hook's bodies.
        ported: None,
    };
    link_prepared(&test_input, track_origins, session, previous)
}

/// Who made a unit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Maker {
    /// The Rust emitter, or no one yet.
    Rust,
    Store,
    /// The ported emitter, as this instance of its request.
    Ported(usize),
}

/// One instance's unit on its way to the merge.
struct Made {
    id: InstId,
    cell: Option<emit::BodyFactCell>,
    /// Its key in the store, when it can be stored.
    key: Option<Hash128>,
    unit: Option<module::Emitted<hd_base::NotImplemented>>,
    by: Maker,
    /// What its emission read ([`StoredUnit::emission`]).
    emission: Option<Hash128>,
}

/// Says who made each of a link's `units`: `HD_WORK`, the trace and the
/// store's report.
fn report_units(input: &Input<'_>, keys: Option<&units::Keys<'_, '_>>, units: &[Made]) {
    use hd_base::work::{Counter, add};
    let count = |by: fn(Maker) -> bool| units.iter().filter(|u| by(u.by)).count();
    let reused = count(|by| by == Maker::Store);
    let rust = count(|by| by == Maker::Rust);
    let ported = units.len() - reused - rust;
    add(Counter::UnitsReused, reused as u64);
    add(Counter::UnitsEmitted, rust as u64);
    let Some(keys) = keys else { return };
    drop(hd_base::trace::span("phase", || {
        let by = if ported == 0 {
            String::new()
        } else {
            format!(" ({ported} by the ported stage)")
        };
        format!("link: units emitted {}{by}, reused {reused}", rust + ported)
    }));
    let t = &input.collected.table;
    (keys.store).report(
        (units.iter().filter(|u| u.by != Maker::Store))
            .map(|u| (input.path)(t.item[u.id.idx()]))
            .collect(),
        reused,
    );
}

/// `error`, which instance `id`'s unit met, at its source.
fn locate_unit_error(
    input: &Input<'_>,
    id: InstId,
    error: hd_base::NotImplemented,
) -> hd_base::NotImplemented {
    let table = &input.collected.table;
    locate_instance_layout_error(
        error,
        || input.env.source_span(table.origin[id.idx()]),
        || {
            let item = table.item[id.idx()];
            (input.env).source_span(hd_tir::ir::SourceAt::decl(item))
        },
    )
}

/// The runtime's functions, which a session keeps even when input 1 does not
/// use a facility that a later input needs: its state must have one owner.
fn session_runtime(input: &Input<'_>) -> Vec<Hash128> {
    (input.order.iter())
        .filter_map(|id| {
            (input.path)(input.collected.table.item[id.idx()])
                .starts_with("std/rt.")
                .then_some(input.collected.table.key[id.idx()])
        })
        .collect()
}

fn link_prepared(
    input: &Input<'_>,
    track_origins: bool,
    session: Option<&mut Session>,
    previous: Option<&Session>,
) -> StageResult<MappedModule> {
    let prepared = previous.map(|previous| {
        let mut prepared = input.clone();
        previous.prepare(&mut prepared.entry);
        prepared
    });
    let input = prepared.as_ref().unwrap_or(input);
    let mut m = module::Module::new(&input.runtime);
    let facts = m.facts_mut();
    facts.target = input.pool.target();
    #[cfg(feature = "checked-report")]
    {
        facts.allocation_kind_reporting =
            input.runtime.report().is_some() && !matches!(input.entry, Entry::Fixture { .. });
        facts.count_audit = input.runtime.report().is_some()
            && !matches!(input.entry, Entry::Fixture { .. } | Entry::Inputs(_))
            && session.is_none()
            && previous.is_none();
        facts.track_origins = track_origins || facts.count_audit;
    }
    #[cfg(not(feature = "checked-report"))]
    {
        facts.track_origins = track_origins;
    }
    facts.open_world = session.is_some() || matches!(input.entry, Entry::Inputs(_));
    facts.ready.clone_from(input.ready);
    // ruled out: hd_driver collects every REPL input, the only open-world
    // link, with all slots (`hd_mono::collect`'s `open_world`), so a later
    // input's call finds every slot it numbers.
    debug_assert!(
        !facts.open_world || input.collected.all_slots,
        "an open-world link of tables that dropped slots"
    );
    facts.init_insts.clone_from(&input.collected.inits);
    facts.threads = input.collected.threads;
    facts.gates = input.gates;
    for id in input.order {
        let key = input.collected.table.key[id.idx()];
        facts.index_instance(key, *id);
        let item = input.collected.table.item[id.idx()];
        if (input.path)(item).starts_with("std/rt.cycle/") {
            facts.cycle_insts.insert(key);
        }
        if runtime_item(&(input.path)(item)) {
            facts.rt_insts.insert(key);
        }
        if input.env.cold(item) {
            facts.cold_insts.insert(key);
        }
        if input.env.never_inline(item) {
            facts.never_insts.insert(key);
        }
    }
    let targets = (input.release() && input.optimized() && !m.open_world)
        .then(|| (input.mutation_targets)())
        .flatten()
        .map(std::sync::Arc::new);
    let _acyclic = cycle::mutation_targets(targets.clone());
    // A pool thread keeps one layout cache for this link's maps, as the
    // link's own thread has its own (`hd_layout::cached_for_run`).
    let layouts = {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        1 << 63 | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let span = hd_base::trace::span("phase", || "link: emit prepare".to_owned());
    let written = address_globals(input, &mut m, session.is_some(), previous, layouts)?;
    const_globals(input, &mut m, session.is_some(), previous, &written)?;
    drive::collect(input, &mut m);
    let groups = emit::BodyGroups::new(input.collected.table.item.len(), input.order, input.body);
    // A dev or release link takes each unit whose key and reads are
    // unchanged from the store, and stores each unit it emits (#2423,
    // §23.41); its loan facts start from the same instance bases.
    let bases = input
        .units
        .filter(|_| session.is_none() && previous.is_none())
        .map(|store| units::Bases::new(input, store, &groups));
    emit::collect_loans(input, &mut m, layouts, bases.as_ref(), &groups)?;
    emit::prepare_indirect(input, &mut m);
    drop(span);
    let span = hd_base::trace::span("phase", || "link: emit instances".to_owned());
    // Each instance emits on a module of its own, on the task's threads;
    // the merge, in order, numbers what they added as one serial
    // emission would have (`Module::merge`), so the bytes do not depend
    // on the thread count.
    let facts = m.shared_facts();
    let cells = (0..groups.distinct.len())
        .map(|_| emit::BodyFactCell::default())
        .collect::<Vec<_>>();
    let mut units: Vec<_> = (input.order.iter())
        .map(|&id| Made {
            id,
            cell: groups.index(id).map(|k| cells[k].clone()),
            key: None,
            unit: None,
            by: Maker::Rust,
            emission: None,
        })
        .collect();
    drop(cells);
    // A ported emitter makes units for a plain program only: a session's
    // units name an earlier module's, and a mapped build's hold source
    // anchors.
    let ported = input
        .ported
        .filter(|_| session.is_none() && previous.is_none() && !track_origins);
    // A recording holds each unit as the Rust emitter makes it.
    let recording = ported.is_some_and(ported::Emitter::records);
    let ported = ported.filter(|p| p.emits() || recording);
    let keys = bases
        .filter(|_| !recording)
        .map(|bases| units::Keys::new(bases, &facts, targets.as_deref()));
    // The link's init constants fold rewrites an init's locals first
    // (`opt::constants`), so an init's unit leaves them to the link.
    let inits: hd_base::HashSet<_> = facts.init_insts.iter().copied().collect();
    let shares = |id: InstId| !recording && !inits.contains(&input.collected.table.key[id.idx()]);
    // Each unit emits under the link's closed-world mutation targets,
    // which the link's key holds, on whichever thread runs it: a pool
    // thread has its own, so the bytes do not depend on the thread count.
    let emit = |id: InstId, cell: Option<emit::BodyFactCell>| {
        let _acyclic = cycle::mutation_targets(targets.clone());
        hd_layout::cached_for_run(layouts, || {
            module::Module::emit_unit(&facts, cell.map(|c| (id, c)), shares(id), |m| {
                emit::instance(input, m, id)
            })
        })
    };
    // The instance's key holds its type arguments, which a stored entry
    // names by position.
    let known = |id: InstId| input.pool.list_items(input.collected.table.args[id.idx()]);
    // Takes a unit from the store while its key and its reads are unchanged.
    let reuse = |made: &mut Made| {
        let Some(keys) = &keys else { return };
        made.key = keys.key(made.id);
        let Some(key) = made.key else { return };
        let Some(stored) = keys.store.get(key, known(made.id)) else {
            return;
        };
        if !keys.fresh(&facts, &stored.reads) || !keys.store.unchanged(&stored.summaries) {
            return;
        }
        let Some(unit) = module::wire::decode(&stored.bytes, &stored.tys) else {
            return;
        };
        if keys.store.verify() {
            let again = module::wire::encode(&emit(made.id, made.cell.take()));
            assert!(
                again.is_some_and(|(bytes, tys)| bytes == stored.bytes && tys == stored.tys),
                "a stored unit of {} differs from its emission again",
                (input.path)(input.collected.table.item[made.id.idx()])
            );
        }
        made.by = Maker::Store;
        made.emission = Some(stored.emission(key));
        made.unit = Some(unit);
    };
    // The ported emitter answers once for the units the store does not
    // hold, so what crosses to it is what an edit reaches, not the program.
    let request = match ported {
        None => None,
        Some(ported) => {
            hd_sched::par_each_mut(&mut units, |_, made| reuse(made));
            let asked: Vec<usize> = (units.iter().enumerate())
                .filter(|(_, u)| u.unit.is_none())
                .map(|(k, _)| k)
                .collect();
            let ids: Vec<InstId> = asked.iter().map(|&k| units[k].id).collect();
            let request = (!ids.is_empty()).then(|| ported::Link::new(input, &m, &groups, &ids));
            if let Some(request) = request.as_ref().filter(|_| !recording) {
                for (part, (at, answer)) in asked.into_iter().zip(ported.emit(request)?).enumerate()
                {
                    let Some((bytes, tys)) = answer else { continue };
                    let Some(unit) = module::wire::decode(&bytes, &tys) else {
                        return Err(hd_base::NotImplemented::bug(
                            hd_base::Stage::Emit,
                            "the ported `emit` stage gave a unit of another form",
                        ));
                    };
                    units[at].unit = Some(unit);
                    units[at].by = Maker::Ported(part);
                }
            }
            request
        }
    };
    hd_sched::par_each_mut(&mut units, |_, made| {
        if ported.is_none() {
            reuse(made);
        }
        // What the unit read of other bodies and of other instances.
        let (summaries, reads) = match made.by {
            Maker::Store => return,
            Maker::Ported(part) => {
                // ruled out: `by` is set with the unit, from the request.
                let unit = emit::required(made.unit.as_mut(), "a ported unit");
                let read = emit::required(request.as_ref(), "its request").reads_of(part);
                if shares(made.id) && !input.optimized() {
                    unit.share_locals();
                }
                (read.summaries.clone(), read.insts.clone())
            }
            Maker::Rust => {
                let cell = made.cell.take();
                let (Some(keys), Some(_)) = (&keys, made.key) else {
                    made.unit = Some(emit(made.id, cell));
                    return;
                };
                let mut cell = Some(cell);
                let summaries = (keys.store)
                    .record(&mut || made.unit = Some(emit(made.id, cell.take().flatten())));
                // ruled out: `record` runs its argument once.
                let unit = emit::required(made.unit.as_ref(), "a recorded unit");
                (summaries, unit.take_reads())
            }
        };
        let own = input.collected.table.key[made.id.idx()];
        if let (Some(keys), Some(key), Some(unit)) = (&keys, made.key, &made.unit)
            && let Some(summaries) = summaries
            && let Some((bytes, tys)) = module::wire::encode(unit)
            && let Some(reads) = keys.reads(&facts, own, reads)
        {
            let unit = StoredUnit {
                reads,
                tys,
                bytes,
                summaries: summaries.to_vec(),
            };
            made.emission = Some(unit.emission(key));
            keys.store.put(key, &unit, known(made.id));
        }
    });
    let recorded = request.filter(|_| recording).map(|request| {
        let made = units
            .iter()
            .map(|u| u.unit.as_ref().and_then(module::wire::encode))
            .collect();
        (request, made)
    });
    report_units(input, keys.as_ref(), &units);
    drop(facts);
    if let Some(linker) = ported::linker(input).filter(|_| recorded.is_none()) {
        drop(span);
        let units = (units.into_iter())
            // ruled out: `par_each_mut` ran every unit.
            .map(|made| (made.id, emit::required(made.unit, "an emitted unit")))
            .collect();
        let span = hd_base::trace::span("phase", || "link: request".to_owned());
        let failed = |id, error| locate_unit_error(input, id, error);
        let epoch = (session.is_some()).then(|| module::request::Epoch {
            previous,
            kept: session_runtime(input),
        });
        let request = module::request::encode(
            input,
            &mut m,
            keys.as_ref(),
            ported,
            units,
            track_origins,
            epoch,
            failed,
        )?;
        drop(span);
        let _span = hd_base::trace::span("phase", || "link: finish".to_owned());
        let answer = linker.link(request)?;
        let Some(session) = session else {
            return module::request::decode(answer, track_origins, None);
        };
        let mut linked = previous.cloned().unwrap_or_default();
        let mapped = module::request::decode(answer, track_origins, Some(&mut linked))?;
        linked.complete(&input.entry);
        *session = linked;
        return Ok(mapped);
    }
    for made in units {
        let id = made.id;
        // ruled out: `par_each_mut` runs every unit.
        let emitted = emit::required(made.unit, "an emitted unit");
        // A serial unit's body is emitted again on the module.
        let emission = made.emission.filter(|_| !emitted.serial());
        let rank = (input.data_rank)(input.collected.table.item[id.idx()]);
        let f = m
            .merge(
                emitted,
                rank,
                |m| emit::instance(input, m, id),
                |m, ask| emit::dyn_value::trait_table(input, m, id, ask),
            )
            .map_err(|error| locate_unit_error(input, id, error))?;
        let inst = input.collected.table.key[id.idx()];
        if let Some(key) = emission {
            m.unit_emissions.insert(inst, key);
        }
        m.define(Sym::Inst(inst), f);
    }
    drop(span);
    let span = hd_base::trace::span("phase", || "link: entry, shims".to_owned());
    rt::entry(input, &mut m)?;
    emit::shims(input, &mut m, keys.as_ref(), ported, recorded)?;
    #[cfg(feature = "checked-report")]
    if let Some(r) = m.runtime.report()
        && m.count_audit
    {
        let h = r.count_audit;
        m.retain_instances(&[
            h.mark,
            h.generated,
            h.observe,
            h.header,
            h.escape,
            h.escape_range,
        ]);
    }
    if let Some(session) = session {
        let runtime = session_runtime(input);
        m.retain_instances(&runtime);
        if previous.is_none() {
            // Extension constants are static storage, not counted heap
            // objects. The private bump allocator owns pages outside std's
            // object allocator, so block_of never retains or frees them.
            m.export("hd.session.alloc", Sym::Helper(Helper::Alloc));
        }
        let (mapped, mut linked) = if let Some(previous) = previous {
            m.finish_extension(previous)?
        } else {
            m.finish_session(true)?
        };
        linked.complete(&input.entry);
        *session = linked;
        return Ok(mapped);
    }
    drop(span);
    let _span = hd_base::trace::span("phase", || "link: finish".to_owned());
    let store = input.units.filter(|_| previous.is_none());
    m.finish_stored(store).map(|mapped| {
        if track_origins {
            mapped
        } else {
            MappedModule {
                wasm: mapped.wasm,
                functions: Vec::new(),
            }
        }
    })
}

/// Attach the requesting item's position when layout has no finer source
/// context. Successful emission performs no source-position lookup.
fn locate_layout_error(
    error: hd_base::NotImplemented,
    source: impl FnOnce() -> Option<hd_base::Span>,
) -> hd_base::NotImplemented {
    if error.limit.is_some()
        && error.span.is_none()
        && let Some(span) = source()
    {
        return error.at(span);
    }
    error
}

/// Keep layout and instantiation attribution separate. Resolve positions
/// only on failure, preserving any finer location the inner stage supplied.
fn locate_instance_layout_error(
    mut error: hd_base::NotImplemented,
    origin: impl FnOnce() -> Option<hd_base::Span>,
    layout: impl FnOnce() -> Option<hd_base::Span>,
) -> hd_base::NotImplemented {
    if error.limit.is_none() || error.span.is_some() {
        return error;
    }
    let origin = origin();
    let layout = layout();
    if let Some(span) = origin.or(layout) {
        if layout != Some(span) {
            error.layout_span = layout;
        }
        return error.at(span);
    }
    error
}

fn global_source_span(input: &Input<'_>, global: DefId) -> Option<hd_base::Span> {
    // cost: only a failed global layout asks this. Scan existing initializer
    // roots and each unique body's rows once to find the binding's store,
    // without adding successful-build
    // metadata or decoding places. Sibling init roots may share one body;
    // initializer stores retain their declaration syns.
    let mut seen = hd_base::HashSet::default();
    for id in input.order {
        let Some(body) = (input.body)(*id).filter(|body| body.kind == hd_tir::ir::BodyKind::Init)
        else {
            continue;
        };
        if !seen.insert(std::ptr::from_ref(body)) {
            continue;
        }
        for i in 0..body.len() {
            if body.tags[i] == hd_tir::ir::Tag::Store
                && matches!(body.view(body.data[i][0]).root, hd_tir::ir::Root::Global(def, _) if def == global)
                && body.syn[i] != hd_base::NodeIdx::NONE
                && let Some(span) = input
                    .env
                    .source_span(hd_tir::ir::SourceAt::of(body.item, body, i))
            {
                return Some(span);
            }
        }
    }
    input.env.source_span(hd_tir::ir::SourceAt::decl(global))
}

/// Gives each top-level binding that some reference refers to a static
/// slot of its layout, which its reads and writes use from then on
/// (`crates/hd_wasm/DESIGN.md` §23.20): a reference is its address.
fn address_globals(
    input: &Input<'_>,
    m: &mut module::Module,
    session: bool,
    previous: Option<&Session>,
    layouts: u64,
) -> StageResult<hd_base::HashSet<Hash128>> {
    // The bindings a place writes: a store, a change in place or a `&mut`,
    // through the binding or a read of it. An init's store of a whole
    // binding is no such write: it runs before any reference to the
    // binding exists, which is the binding's own init or a later one
    // (`ref.excl.alias.global`). So an immutable binding is never an
    // object, and threads that lend it, as every `std.sync` global, take
    // no loan on it (#2503): a loan's count is a plain add on the slot's
    // header, which threads would race on.
    //
    // Each body's read roots, and each instance's writes and the bindings
    // it addresses, are its own: they are found on the link's threads,
    // each with the link's layout cache, and taken in instance order (as
    // rustc maps its codegen units, then merges them in a fixed order),
    // so the slots are the same at any thread count (#3342).
    let inits: hd_base::HashSet<Hash128> = input.collected.inits.iter().copied().collect();
    let mut at = hd_base::HashMap::<*const hd_tir::ir::Body, usize>::default();
    let mut distinct: Vec<&hd_tir::ir::Body> = Vec::new();
    let mut instances: Vec<(InstId, &hd_tir::ir::Body, usize)> = Vec::new();
    for &id in input.order {
        let Some(b) = (input.body)(id) else {
            continue;
        };
        let k = *at.entry(std::ptr::from_ref(b)).or_insert_with(|| {
            distinct.push(b);
            distinct.len() - 1
        });
        instances.push((id, b, k));
    }
    let storage = hd_sched::par_map(&distinct, |b| {
        crate::work::global_scans(b.len());
        b.read_roots()
    });
    let writes = hd_sched::par_map(&instances, |&(id, b, k)| {
        hd_layout::cached_for_run(layouts, || {
            let roots = &storage[k];
            let init = (input.collected.table.key.get(id.idx())).is_some_and(|k| inits.contains(k));
            crate::work::global_scans(b.len());
            let mut out = Vec::new();
            for i in 0..b.len() {
                let write = match b.tags[i] {
                    hd_tir::ir::Tag::Store => true,
                    hd_tir::ir::Tag::Ref => layout::ref_mutable(input.pool, input.env, b.ty[i]),
                    _ => false,
                };
                if let Some(p) = write.then(|| b.decode_place(b.data[i][0])).flatten()
                    && !(init
                        && b.tags[i] == hd_tir::ir::Tag::Store
                        && p.proj.is_empty()
                        && matches!(p.root, hd_tir::ir::PlaceRoot::Global(..)))
                    && let Some((def, _)) = emit::global_root(roots, &p)
                {
                    out.push(input.env.path_hash(def));
                }
            }
            out
        })
    });
    let written: hd_base::HashSet<Hash128> = writes.into_iter().flatten().collect();
    let globals = hd_sched::par_map(&instances, |&(id, b, k)| {
        hd_layout::cached_for_run(layouts, || {
            addressed(input, session, &written, &storage[k], id, b)
        })
    });
    for (def, ty) in globals.into_iter().flatten() {
        let h = input.env.path_hash(def);
        if m.addressed.contains_key(&h) {
            continue;
        }
        if session && m.track_origins {
            m.storage_names.insert(h, (input.path)(def));
        }
        // An object's slot follows a zero header (`ref.excl.alias.global`).
        // A session's bindings all have one, as a later input may write
        // one that this one only reads.
        let object = session || written.contains(&h);
        let header = if object { module::HEADER } else { 0 };
        let address = if session {
            if !previous.is_some_and(|p| p.has_binding(h)) {
                let lay = layout::mem(input.pool, input.env, ty).map_err(|error| {
                    locate_layout_error(error, || global_source_span(input, def))
                })?;
                let at = m.static_slot(header + lay.size, lay.align.max(4)) + header;
                m.facts_mut().binding_slots.insert(h, at);
                m.label_static(at, &(input.path)(def));
            }
            module::Address::Binding(h)
        } else {
            let lay = layout::mem(input.pool, input.env, ty)
                .map_err(|error| locate_layout_error(error, || global_source_span(input, def)))?;
            let at = m.static_slot(header + lay.size, lay.align.max(4)) + header;
            m.label_static(at, &(input.path)(def));
            module::Address::Static(at)
        };
        if object {
            m.facts_mut().objects.insert(h);
        }
        m.facts_mut().addressed.insert(h, address);
    }
    Ok(written)
}

/// The bindings instance `id`, of body `b` with read roots `roots`,
/// gives an address to, in its instruction order ([`address_globals`]).
fn addressed(
    input: &Input<'_>,
    session: bool,
    written: &hd_base::HashSet<Hash128>,
    roots: &[hd_tir::ir::Root],
    id: InstId,
    b: &hd_tir::ir::Body,
) -> Vec<(DefId, Ty)> {
    let receivers = emit::lent_receiver_reads(input, id, b);
    crate::work::global_scans(b.len());
    let mut out = Vec::new();
    for i in 0..b.len() {
        // Every thread reads the program's bindings, so a program that
        // starts threads keeps them on its shared heap; the runtime's
        // are each instance's own (`fn.crossing.global.runtime`). One
        // that no code reads is seen by no thread: it stays a global,
        // which the init constant fold can take.
        let global = if match b.tags[i] {
            hd_tir::ir::Tag::Read => session || input.collected.threads,
            hd_tir::ir::Tag::Store => session,
            _ => false,
        } {
            b.decode_place(b.data[i][0]).and_then(|p| match p.root {
                hd_tir::ir::PlaceRoot::Global(def, ty)
                    if session || !runtime_item(&(input.path)(def)) =>
                {
                    Some((def, ty))
                }
                _ => None,
            })
        } else if receivers.contains(&i) {
            // A receiver read lends the pointer it reads from a
            // written binding, which its call loan then holds.
            b.decode_place(b.data[i][0])
                .and_then(|p| emit::global_root(roots, &p))
                .filter(|(def, _)| written.contains(&input.env.path_hash(*def)))
        } else {
            referenced_global(input.env, b, roots, i, written)
        };
        out.extend(global);
    }
    out
}

/// The constant-initialized bindings (`module.init.constant`): one in a
/// Wasm global starts with its value ([`module::Module::const_inits`]); one
/// in a static slot takes it at the start of the first init of its module
/// cycle ([`module::Facts::slot_consts`]), as no statement of the cycle
/// waits for it, so a cycle-mate that runs first reads its value.
///
/// A test program's units are its cycles, and each runs its first init
/// whenever it runs. A program runs every init once, in order, so its
/// first non-runtime init takes them all: an init before a binding's
/// cycle cannot name it, as only a module that imports the binding's runs
/// after it. A runtime module's go with its own init, which every thread's
/// instance runs again.
///
/// A session's build runs, once and in order, each input's inits that no
/// earlier build ran, then the input's own. Its first init takes the
/// constants of every init it runs, the runtime's too (#3102): there each
/// is a slot in the session's memory, and a cycle-mate whose init runs
/// before the runtime module's may allocate. std's encoding module boxes
/// a value at its init, before the allocator's own, which reads `PAGE`.
/// So does a binding whose init an earlier build ran, when this build is
/// the first to read it and so gives it its slot: that init does not run
/// again, and no other would store the value.
/// An earlier build's binding keeps the value its inputs gave it: a later
/// input's init, whose unit joins the earlier ones', carries its row but
/// stores nothing.
///
/// A binding of several values, a list's, a box's or a struct's, takes
/// its value where a slot's would, whether it has a slot or Wasm
/// globals ([`module::Facts::init_values`]), with whether some code
/// writes it (`written`, [`address_globals`]'s) and whether its init runs
/// again, as a test program's does.
/// Cost: one look at each init's rows.
fn const_globals(
    input: &Input<'_>,
    m: &mut module::Module,
    session: bool,
    previous: Option<&Session>,
    written: &hd_base::HashSet<Hash128>,
) -> StageResult<()> {
    let inits: hd_base::HashSet<Hash128> = input.collected.inits.iter().copied().collect();
    let first = match (&input.entry, session) {
        (Entry::Inputs(inputs), true) => {
            (inputs.first()).map(|i| i.before.first().map_or(i.key, |(k, _)| *k))
        }
        (_, true) => None,
        (_, false) => (input.collected.inits.iter())
            .find(|k| !m.rt_insts.contains(*k))
            .copied(),
    };
    let mut unit_of: hd_base::HashMap<Hash128, Hash128> = hd_base::HashMap::default();
    if let Entry::Tests { units, .. } = &input.entry {
        for unit in units {
            for &k in unit {
                unit_of.insert(k, unit[0]);
            }
        }
    }
    let mut slots = std::collections::BTreeMap::<Hash128, Vec<(Hash128, Ty, u64)>>::new();
    let mut values = std::collections::BTreeMap::<Hash128, Vec<module::InitValue>>::new();
    let stored = previous.map_or_default(Session::stored_bindings);
    // The cycle start that stores binding `h` of init `key`, which `reset`
    // says is no runtime module's: the session build's or program's first
    // init, a test
    // unit's, or the init's own.
    let start = |key: Hash128, reset: bool| match (reset, unit_of.get(&key), first) {
        (_, _, Some(first)) if session => first,
        (false, ..) => key,
        (true, Some(&unit), _) => unit,
        (true, None, Some(first)) if unit_of.is_empty() => first,
        _ => key,
    };
    for id in input.order {
        let key = input.collected.table.key[id.idx()];
        if !inits.contains(&key) {
            continue;
        }
        let Some(b) = (input.body)(*id) else {
            continue;
        };
        for &(def, ty, [lo, hi]) in &b.const_inits {
            let h = input.env.path_hash(def);
            if previous.is_some_and(|p| p.has_binding(h)) {
                continue;
            }
            let bits = u64::from(lo) | u64::from(hi) << 32;
            let reset = !runtime_item(&(input.path)(def));
            if m.addressed.contains_key(&h) {
                slots
                    .entry(start(key, reset))
                    .or_default()
                    .push((h, ty, bits));
                continue;
            }
            // ruled out: the checker gives a constant initializer only to
            // an integer, a `bool` or a `char`, one Wasm value each.
            let Ok([v]) = <[_; 1]>::try_from(layout::vals(input.pool, input.env, ty)?) else {
                continue;
            };
            m.const_inits.insert(h, (v, bits, reset));
        }
        for &(def, ty, words) in &b.const_values {
            let h = input.env.path_hash(def);
            // A binding an earlier input holds as this input does, in a
            // slot or in Wasm globals, keeps the values it stored then: a
            // session extension places none of their data again. One an
            // earlier input never read, or held the other way, takes its
            // values here, where a read first needs them.
            let held = if m.addressed.contains_key(&h) {
                previous.is_some_and(|p| p.has_binding(h))
            } else {
                stored.contains(&h)
            };
            if held {
                continue;
            }
            let reset = !runtime_item(&(input.path)(def));
            let words = (b.const_words)
                .get(words.start as usize..(words.start + words.len) as usize)
                .unwrap_or_default()
                .to_vec();
            values
                .entry(start(key, reset))
                .or_default()
                .push(module::InitValue {
                    binding: h,
                    ty,
                    words,
                    written: written.contains(&h),
                    reruns: !unit_of.is_empty(),
                });
        }
    }
    m.facts_mut().slot_consts = slots;
    m.facts_mut().init_values = values;
    Ok(())
}

/// Whether the item at `path` is in a runtime module, `std.rt` or one
/// under it (`module.rt.std-only`), whose arithmetic wraps in every
/// profile.
#[must_use]
pub fn runtime_item(path: &str) -> bool {
    ["std/rt/", "std/rt."].iter().any(|p| path.starts_with(p))
}

/// The top-level binding, with its type, that reference `i` of body `b`
/// starts its place from: a `Ref` with a global root, or one rooted at a
/// read of a binding some place writes (`written`), as a loop over
/// `&mut G` makes, since an access from another function must then see
/// its loans.
fn referenced_global(
    env: &dyn ProgramEnv,
    b: &hd_tir::ir::Body,
    roots: &[hd_tir::ir::Root],
    i: usize,
    written: &hd_base::HashSet<hd_base::Hash128>,
) -> Option<(DefId, Ty)> {
    if b.tags[i] != hd_tir::ir::Tag::Ref {
        return None;
    }
    let p = b.decode_place(b.data[i][0])?;
    match p.root {
        hd_tir::ir::PlaceRoot::Global(def, ty) => Some((def, ty)),
        _ => emit::global_root(roots, &p).filter(|(def, _)| written.contains(&env.path_hash(*def))),
    }
}
