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

mod asked;
#[cfg(feature = "checked-report")]
mod count_audit;
mod emission;
mod emit;
mod module;
mod origins;
pub mod ported;
#[cfg(feature = "testing")]
pub mod testing;
use module::units;
pub mod views;
pub mod work;

use hd_base::{DefId, Hash128, InstId, StageResult};
use hd_mono::{Collected, ProgramEnv};
use hd_opt::steps::Gates;
use hd_tir::ir::Body;
use hd_types::{InternPool, Ty};

#[cfg(feature = "checked-report")]
pub use count_audit::resolve as resolve_count_audit;
pub use module::{Session, shared_heap_pages};
pub use origins::{FunctionOrigins, InstructionOrigin, MappedModule, StaticData};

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
    /// Whether the program runs steps in instances of their own.
    fn steps(&self) -> bool {
        matches!(
            self,
            Self::Main { step: Some(_), .. } | Self::Tests { step: Some(_), .. }
        )
    }

    /// The functions the entry polls, in its order, whose rows supply the
    /// host's providers (`pkg.tables.program`). A step also uses its
    /// caller's context, already among these roots.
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

    /// Each unit's inits of a test program; none of another.
    pub(crate) fn test_units(&self) -> &[Vec<Hash128>] {
        match self {
            Self::Tests { units, .. } => units,
            _ => &[],
        }
    }

    /// The init that a REPL session's module runs first.
    pub(crate) fn first_input(&self) -> Option<Hash128> {
        let Self::Inputs(inputs) = self else {
            return None;
        };
        (inputs.first()).map(|i| i.before.first().map_or(i.key, |&(key, _)| key))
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

/// What emission and the link read of the build's gates, each by the
/// step that reads it ([`hd_opt::steps`]).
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

    /// Whether the link's optimizer writes a count's fast path in place
    /// (`hd_opt::passes::flags::INLINE_COUNTS`).
    fn inline_counts(&self) -> bool {
        use hd_opt::steps::{Input, Step};
        self.gates().reads(
            Step::Emit,
            Input::Flag(hd_opt::passes::flags::INLINE_COUNTS),
        )
    }

    /// Whether it writes a float times 2.0 as a sum
    /// (`hd_opt::passes::flags::DOUBLE_ADD`).
    fn double_add(&self) -> bool {
        use hd_opt::steps::{Input, Step};
        self.gates()
            .reads(Step::Emit, Input::Flag(hd_opt::passes::flags::DOUBLE_ADD))
    }
}

impl Reads for Input<'_> {
    fn gates(&self) -> &Gates {
        &self.gates
    }
}

/// What [`build`] reads: the program's instances in content order, with
/// each one's TIR body and collection's call targets.
#[derive(Clone)]
pub struct Input<'a> {
    pub pool: &'a InternPool,
    pub env: &'a (dyn ProgramEnv + Sync),
    /// The lang items whose instances count shims are: the retain of a
    /// value and the release of one.
    pub shim_items: (DefId, DefId),
    /// An item's stable path, for function names.
    pub path: &'a (dyn Fn(DefId) -> String + Sync),
    pub collected: &'a Collected,
    /// The instances in content order (`InstanceTable::content_order`).
    pub order: &'a [InstId],
    /// Each instance's TIR body, by instance: its instance body (a
    /// default argument's or a plan's), its supplied body, or its item's.
    pub body: &'a (dyn Fn(InstId) -> Option<&'a Body> + Sync),
    /// The known `std.core.Result` declaration, whose package host values
    /// cross as a result (`hd_host_abi::schema::Value::Result`).
    pub result: DefId,
    pub entry: Entry,
    /// The build's gates, which emission and the link read by step and
    /// phase ([`hd_opt::steps`]): the profile, the pipeline's flags and
    /// whether bodies are verified between phases.
    pub gates: Gates,
    /// Whether the program links std's checked runtime, and whether that one
    /// reports what it finds (`selfhost/src/emit/runtime.hd`).
    pub checked: bool,
    pub report: bool,
    /// Features of the engine selected for this module.
    pub features: WasmFeatures,
    /// The `std.rt.host_provider` instance per entry row key whose host
    /// provider is installed behind a reference (`req.ref.host.reference-values`).
    pub host_refs: &'a [(Ty, Hash128)],
    /// What the calls of each body of a list do, asked once per body whose
    /// units a link makes.
    pub body_calls: &'a AskCalls<'a>,
    /// The store of emitted units a dev link reads and fills (#2423),
    /// `None` where a link may not share one.
    pub units: Option<&'a dyn UnitStore>,
    /// The stages written in hd ([`ported`], #3384): the emitter, which makes
    /// this link's units, and the linker.
    pub ported: &'a dyn ported::Emitter,
}

/// Asks what the calls of some bodies do ([`BodyCalls`]); the second word: the
/// build names its counts. The last is given what makes each body's, in the
/// bodies' order: running it reads what the body's answers did
/// ([`UnitStore::record`]).
pub type AskCalls<'a> = dyn Fn(&[&Body], bool, &mut dyn FnMut(&mut dyn FnMut() -> BodyCalls)) -> StageResult<()>
    + Sync
    + 'a;

/// What a body's calls do with counts and memory, which their callees'
/// declarations and summaries say. The emitter decides what each value and
/// parameter does with its count from these (`selfhost/src/emit/boundary.hd`).
/// Each list is in instruction order.
#[derive(Default)]
pub struct BodyCalls {
    /// Each argument a call takes with its count, by the call and the
    /// argument's position.
    pub owned: Vec<(u32, u32)>,
    /// In a build that names its counts: those of them whose thin counts
    /// stay with the caller, as a function value's may.
    pub kept: Vec<(u32, u32)>,
    /// The calls that write no memory their caller can reach, of a body that
    /// refers to a pointer's target or of a build that names its counts: only
    /// a short loan and the reason of a copy depend on them.
    pub quiet: Vec<u32>,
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

/// Builds the program's module, or says which construct the linear
/// backend does not lower yet.
pub fn build(input: &Input<'_>) -> StageResult<Vec<u8>> {
    link(input, false, None, None).map(|mapped| mapped.wasm)
}

/// Builds the same module bytes as [`build`], with instruction origins separately.
pub fn build_with_origins(input: &Input<'_>) -> StageResult<MappedModule> {
    link(input, true, None, None)
}

/// Builds a REPL base and records the symbols its later modules can import.
/// The ordinary program entry points never expose this private ABI.
pub fn build_session_base(
    input: &Input<'_>,
    track_origins: bool,
) -> StageResult<(MappedModule, Session)> {
    let mut session = Session::default();
    let mapped = link(input, track_origins, Some(&mut session), None)?;
    Ok((mapped, session))
}

/// Builds an extension importing the previous modules' initialized storage.
pub fn build_session_extension(
    input: &Input<'_>,
    previous: &Session,
    track_origins: bool,
) -> StageResult<(MappedModule, Session)> {
    let mut session = Session::default();
    let mapped = link(input, track_origins, Some(&mut session), Some(previous))?;
    Ok((mapped, session))
}

/// Every entry point runs this link.
fn link(
    input: &Input<'_>,
    track_origins: bool,
    session: Option<&mut Session>,
    previous: Option<&Session>,
) -> StageResult<MappedModule> {
    #[cfg(not(feature = "testing"))]
    return link_prepared(input, track_origins, session, previous);
    #[cfg(feature = "testing")]
    link_hooked(input, track_origins, session, previous)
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
    // Replace final TIR before the facts that its instances share.
    // The hook's local input keeps both consistent throughout emission.
    let body = |id| transformed.get(&id).or_else(|| (input.body)(id));
    let test_input = Input {
        pool: input.pool,
        env: input.env,
        shim_items: input.shim_items,
        path: input.path,
        collected: input.collected,
        order: input.order,
        body: &body,
        result: input.result,
        entry: input.entry.clone(),
        gates: input.gates,
        checked: input.checked,
        report: input.report,
        features: input.features,
        host_refs: input.host_refs,
        body_calls: input.body_calls,
        // The store's body hashes are of the bodies before the hook.
        units: None,
        ported: input.ported,
    };
    link_prepared(&test_input, track_origins, session, previous)
}

/// Says which of a link's units its store held: `HD_WORK`, the trace and the
/// store's report.
fn report_units(input: &Input<'_>, keys: Option<&units::Keys<'_, '_>>, units: &[emission::Made]) {
    use hd_base::work::{Counter, add};
    let reused = units.iter().filter(|u| u.reused).count();
    let emitted = units.len() - reused;
    add(Counter::UnitsReused, reused as u64);
    add(Counter::UnitsEmitted, emitted as u64);
    let Some(keys) = keys else { return };
    drop(hd_base::trace::span("phase", || {
        format!("link: units emitted {emitted}, reused {reused}")
    }));
    let t = &input.collected.table;
    (keys.store).report(
        (units.iter().filter(|u| !u.reused))
            .map(|u| (input.path)(t.item[u.id.idx()]))
            .collect(),
        reused,
    );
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
    let mut m = module::Module::new();
    let facts = m.facts_mut();
    facts.target = input.pool.target();
    #[cfg(feature = "checked-report")]
    {
        facts.count_audit = input.report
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
    // ruled out: hd_driver collects every REPL input, the only open-world
    // link, with all slots (`pkg.mono.collect`'s `open_world`), so a later
    // input's call finds every slot it numbers.
    debug_assert!(
        !facts.open_world || input.collected.all_slots,
        "an open-world link of tables that dropped slots"
    );
    facts.init_insts.clone_from(&input.collected.inits);
    facts.threads = input.collected.threads;
    facts.held =
        (session.is_some()).then(|| previous.map_or_else(Default::default, module::Session::bindings));
    facts.gates = input.gates;
    for id in input.order {
        let key = input.collected.table.key[id.idx()];
        facts.index_instance(key, *id);
    }
    let span = hd_base::trace::span("phase", || "link: emit prepare".to_owned());
    let groups = emit::BodyGroups::new(input.collected.table.item.len(), input.order, input.body);
    // A dev or release link takes each unit whose key and reads are
    // unchanged from the store, and stores each unit it emits (#2423,
    // §23.41).
    let keys = input
        .units
        .filter(|_| session.is_none() && previous.is_none())
        .map(|store| units::Keys::new(input, store, &groups, &m.shared_facts()));
    drop(span);
    let span = hd_base::trace::span("phase", || "link: emit instances".to_owned());
    let units = emission::instances(input, &m, &groups, keys.as_ref())?;
    report_units(input, keys.as_ref(), &units);
    drop(span);
    let span = hd_base::trace::span("phase", || "link: request".to_owned());
    let failed = |id, error| locate_unit_error(input, id, error);
    let epoch = (session.is_some()).then_some(previous);
    let request = module::request::encode(
        input,
        &mut m,
        keys.as_ref(),
        units,
        track_origins,
        epoch,
        failed,
    )?;
    drop(span);
    let _span = hd_base::trace::span("phase", || "link: finish".to_owned());
    let answer = input.ported.link(request.bytes)?;
    let Some(session) = session else {
        return module::request::decode(answer, &request.tys, track_origins, None);
    };
    let mut linked = previous.cloned().unwrap_or_default();
    let mapped = module::request::decode(answer, &request.tys, track_origins, Some(&mut linked))?;
    linked.complete(&input.entry);
    *session = linked;
    Ok(mapped)
}

/// `error`, which instance `id`'s unit met, at the code that asked for the
/// instance.
pub(crate) fn locate_unit_error(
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
