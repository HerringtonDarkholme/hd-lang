#![forbid(unsafe_code)]
//! `hd_driver`: the one driver (`docs/compiler/design-overview.md` §1, `crates/hd_sched/DESIGN.md` §6.1).
//! A run is the task graph of §6.1 over a package: skim, unit graph,
//! unit interfaces, header checks, module prep, bodies, module finish,
//! coherence, init order, package result, then `Collect` and
//! `Link` for a program. Every task writes its result into a per-kind slot
//! (`OnceLock`), so the serial, stepping and pool executors run the same
//! task code. Every stage boundary goes through the caller's `CacheStore`.
//!
//! The driver holds no file system, process or clock: sources, the cache
//! store, the executor and the clock come from the caller (design-overview
//! §2.2 rules 1 and 3).
//!
//! A run stops at a stage that answers "not implemented": the answer
//! becomes an internal `unsupported` diagnostic, which is an error.
//! `analyze_package` runs the same code and only reports the counts.

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_opt::steps::Step;
use hd_types::AdtId;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use crate::check::init::InputBinding;
use crate::check::ported::{Flow, Joint, Ported, Written};
use hd_base::wire::{Reader, Writer};
pub use hd_base::{BuildProfile, EngineTarget, OptLevel, WasmTarget};
use hd_base::{
    DefId, FileId, Hash128, ModuleId, NotImplemented, PathId, Span, StageResult, UnitId,
};
use hd_cache::{
    CacheStore, EntryKind, FileApi, MemoryStore, check_key, hdr_key, iface_key, init_key,
    parse_key, prog_key, reads_key, toolchain_key,
};
use hd_diag::{Code, DiagBuf, Severity};
use hd_iface::iface::IfaceIndex;
use hd_iface::{Item, ItemData, Items, ModOut, Names, Src, UnitIface};
use hd_intern::{PathTable, ShardedInterner};
use hd_mono::layout::LayoutEnv;
use hd_mono::{Collected, HostItems, ProgramEnv};
use hd_project::{
    MemorySources, ModuleGraph, ModuleTable, PackageIn, Role, Scope, SourceEntry, SourceSet,
};
use hd_sched::{ExtTask, SerialOrder, SerialScheduler, Spawn, TaskGraph, TaskId, TaskKind};
use hd_syntax::Parse;
use hd_tir::Body;
use hd_types::impls::{ImplTable, MemberStep, OwnerMap, UnitImpls};
use hd_types::{InternPool, Ty, TyData, TyList};
pub use hd_wasm::views::{CountAction, CountOperation};
pub use hd_wasm::{FunctionOrigins, InstructionOrigin, StaticData};
pub use layouts::{FieldLayout, Niche, Place, TypeLayout};

// The web compiler builds without the analysis hook; `analysis_off.rs`
// holds the no-op twin of each hook the run calls.
#[cfg_attr(not(feature = "analysis"), path = "analysis_off.rs")]
pub mod analysis;
pub mod bench;
mod c_tables;
pub mod check;
mod checked;
mod checked_rooms;
mod chunks;
pub use chunks::ChunkPrice;
mod collect_stage;
mod contexts;
mod dbg;
mod diag_rows;
pub mod diagnostics;
mod front;
use front::{
    GraphClaim, GraphParts, Lines, body_index, cfg_body_key, configured_body_keys, encode_overlaps,
    item_section, read_labels, split_sections, summary_constants, write_labels,
};
mod host_declarations;
pub mod ide;
mod joint;
mod layouts;
mod opt_answers;
pub mod opt_stage;
mod own;
mod own_answers;
mod package_result;
pub use own::copy_report_label;
mod positions;
mod remote;
mod report;
mod resolve_trace;
mod unit_stage;
pub use resolve_trace::ResolveTrace;
mod rows;
pub mod selfhost;
mod skims;
mod stamps;
mod stdlib;
mod table_stage;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;
mod tir_view;
pub use stdlib::StandardLibrary;
mod unit_decls;
pub mod work;
pub use hd_base::lines::count_indexed_bytes;
pub use texts::Texts;

include!(concat!(env!("OUT_DIR"), "/std_manifest.rs"));

/// The module of the entry and test-case result glue ([`RT_SOURCE`]).
pub const ENTRY_MODULE: &str = hd_iface::known::ENTRY_MODULE;
/// The [`ENTRY_MODULE`] functions an entry's glue hands a root's result to,
/// plain, `Error` and `dyn Error` (`report_fn`).
const ENTRY_STATUS_FNS: [&str; 3] = ["entry_status", "entry_status_error", "entry_status_dyn_ref"];

/// The virtual file of [`ENTRY_MODULE`]: a unit of its own under `rt/`,
/// so the runtime unit `rt/` uses none of the std modules it uses.
pub const ENTRY_PATH: &str = "rt/entry/mod.hd";

/// `std.rt.entry`: the hd the compiler roots after an entry point or a test case
/// returns (module.entry.exit-report, module.testing.passes): the status
/// `report()` gives, after an `.Err`'s report on standard error
/// (module.entry.err-sources-to-stderr). The driver picks one by the result type:
/// `entry_status` for any `Termination`, `entry_status_error` for a
/// `Result` whose error type implements `Error` and `entry_status_dyn_ref`
/// for the erased `dyn Error`; the last two print the cause chain
/// (module.entry.err-render-chain) on standard error and give status 1
/// (module.entry.termination.err-one). A test case's `Result` goes through
/// the same functions (module.testing.fail-cases). `host_provider` boxes a host
/// provider, the reference an entry installs for a key
/// whose trait has a `&self` or `&mut self` method
/// (req.ref.host.reference-values); the driver roots one instance per such
/// key of an entry row. It is compiler-supplied, like `std.core`.
pub const RT_SOURCE: &str = include_str!("rt_entry.hd");

/// The modules the compiler roots after an entry or a test case, whatever
/// the program uses: [`ENTRY_MODULE`] (`RT_SOURCE`) and the runtime
/// allocator's module, whose unit holds the other runtime modules that
/// emitted code calls.
fn rt_roots(
    table: &ModuleTable,
    checked: bool,
    report: bool,
) -> impl Iterator<Item = ModuleId> + '_ {
    // A checked build links the checked runtime, which has units of its
    // own (`std.rt.checked`, and `std.rt.checked_report` when it asks for
    // the report).
    let checked_rt: &[&str] = match (checked, report) {
        (true, true) => &[hd_wasm::CHECKED_MODULE, hd_wasm::REPORT_MODULE],
        (true, false) => &[hd_wasm::CHECKED_MODULE],
        _ => &[],
    };
    // The runtime's own modules (`module.rt.modules`): `std.rt` and its
    // children, whose functions emitted code and the compiler's own
    // lowering call, whatever the program uses. The checked runtime and
    // the entry's hd are rooted above.
    let leaf = table
        .module(hd_iface::known::RUNTIME_MODULE)
        .into_iter()
        .chain(table.modules.iter().filter_map(|module| {
            let child = module
                .path
                .strip_prefix(hd_iface::known::RUNTIME_MODULE)?
                .strip_prefix('.')?;
            let own = !child.contains('.')
                && ![
                    ENTRY_MODULE,
                    hd_wasm::CHECKED_MODULE,
                    hd_wasm::REPORT_MODULE,
                ]
                .contains(&module.path.as_str());
            (own && module.role != Role::Test).then_some(module.id)
        }));
    [ENTRY_MODULE, hd_wasm::RUNTIME_MODULE]
        .into_iter()
        .chain(checked_rt.iter().copied())
        .filter_map(|path| table.module(path))
        .chain(leaf)
}

/// A source set with the virtual [`ENTRY_PATH`] added when it is missing: a
/// run whose root package is std itself.
fn with_entry(sources: &dyn SourceSet) -> MemorySources {
    let mut s = MemorySources::default();
    for e in sources.list() {
        if let Some(b) = sources.read(&e.path) {
            s.insert(&e.path, &String::from_utf8_lossy(&b));
        }
    }
    if sources.read(ENTRY_PATH).is_none() {
        s.insert(ENTRY_PATH, RT_SOURCE);
    }
    s
}

/// The hash of a source set's paths and texts (the std part of the
/// toolchain key, `crates/hd_cache/DESIGN.md` §5.3).
fn sources_hash(sources: &dyn SourceSet, leaf: Option<&str>) -> Hash128 {
    let mut h = hd_base::StableHasher::new("std-sources");
    for e in sources.list() {
        if leaf == Some(e.path.as_str()) {
            continue;
        }
        h.str(&e.path);
        if let Some(b) = sources.read(&e.path) {
            h.bytes(&b);
        }
    }
    h.finish()
}

pub use hd_base::Stage;
pub use positions::{BodyAt, PositionPool, Positions};
pub use report::{Counters, InlineWork, PipelineReport, Tally};

/// The compiler build id: `build.rs` hashes the compiler crates' sources,
/// the workspace's lockfile and the build's configuration.
const COMPILER: &str = concat!("hd 0 ", env!("HD_BUILD_ID"));

/// The toolchain key of a run for Wasm target `target` with `options`
/// (`hd_cache::toolchain_key`): this compiler's, or, in a test, the one
/// [`testing::as_compiler`] names. The target's name is in it, as rustc
/// puts the target triple in every crate's hash, so no stage's output is
/// shared between targets, and a Wasm32 key is the one it always was.
fn toolchain(target: WasmTarget, options: &str) -> Hash128 {
    #[cfg(feature = "testing")]
    if let Some(compiler) = testing::compiler() {
        return toolchain_key(&compiler, target.name(), options);
    }
    match selfhost::identity() {
        Some(stages) => toolchain_key(&format!("{COMPILER} {stages}"), target.name(), options),
        None => toolchain_key(COMPILER, target.name(), options),
    }
}
const ROLE: &str = "lib";
const LAYOUT: u16 = hd_cache::LAYOUT_VERSION;

/// The caller's clock, for stage times only (never in an output).
pub trait Clock: Sync {
    fn now_ns(&self) -> u64;
}

/// The extra roots of one collection, in the order `pkg.mono.collect`
/// reports their instances (`Collected::extra`), with each root's
/// position: adding a root and finding its instance are one hash probe
/// each, so a build with r extra roots spends O(r) here, not O(r^2).
#[derive(Default)]
struct ExtraRoots {
    roots: Vec<(DefId, TyList)>,
    at: HashMap<(DefId, TyList), usize>,
}

impl ExtraRoots {
    /// Adds `r` after the roots so far unless it is already one.
    fn insert(&mut self, r: (DefId, TyList)) {
        work::root_lookup();
        if let hd_base::hash::hash_map::Entry::Vacant(e) = self.at.entry(r) {
            e.insert(self.roots.len());
            self.roots.push(r);
        }
    }

    /// `r`'s position among the roots.
    fn position(&self, r: (DefId, TyList)) -> Option<usize> {
        work::root_lookup();
        self.at.get(&r).copied()
    }
}

/// A clock that reads zero: the browser and deterministic tests.
pub struct NoClock;

impl Clock for NoClock {
    fn now_ns(&self) -> u64 {
        0
    }
}

/// Which executor runs the graph (`crates/hd_sched/DESIGN.md` §6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Executor {
    Serial(SerialOrder),
    /// Needs the `threads` feature.
    #[cfg(feature = "threads")]
    Pool(usize),
}

impl Executor {
    /// How many threads the graph runs on.
    fn threads(self) -> usize {
        match self {
            Executor::Serial(_) => 1,
            #[cfg(feature = "threads")]
            Executor::Pool(threads) => threads,
        }
    }
}

/// A job of a unit in the front stage, as the driver answers its requests
/// ([`Run::unit_answer`]).
#[derive(Default)]
struct UnitJob<'a> {
    /// The instance it runs in.
    at: usize,
    /// The file it was asked to parse, until it told its parse.
    parsing: Option<skims::Parsing<'a>>,
    /// Std's import index, which it builds.
    index: Option<BuildingIndex<'a>>,
    /// What it told the driver and does not read.
    failed: Option<NotImplemented>,
    /// The interfaces it may read.
    reads: Reads,
}

/// The interfaces of other units a job of a unit may read: those its task
/// waits for, so that one built early changes nothing.
#[derive(Clone, Copy, Default)]
enum Reads {
    /// Those the unit's uses lead to.
    #[default]
    Uses,
    /// Those a module's body reads: its unit's, those the uses of its
    /// `tests:` block lead to in the test role, and the language's.
    Module(usize),
    /// Every one: the check of the unit's bodies waits for the language's.
    Every,
}

/// Which job of the run's front stage builds std's import index: one at a
/// time, so a hint of another waits for it.
#[derive(Default)]
struct IndexJob {
    building: Mutex<bool>,
    ended: std::sync::Condvar,
}

/// The claim to build std's import index. The job that has it waits for
/// nothing but files other jobs parse now ([`skims::FileSkims::source`]).
struct BuildingIndex<'a>(&'a IndexJob);

impl IndexJob {
    fn claim(&self) -> Option<BuildingIndex<'_>> {
        // A claim is made only when it is one: dropping it ends the build.
        let taken = std::mem::replace(&mut *lock(&self.building), true);
        if taken {
            None
        } else {
            Some(BuildingIndex(self))
        }
    }

    /// Returns once no job builds the index.
    fn wait(&self) {
        drop(
            self.ended
                .wait_while(lock(&self.building), |building| *building),
        );
    }
}

impl Drop for BuildingIndex<'_> {
    fn drop(&mut self) {
        *lock(&self.0.building) = false;
        self.0.ended.notify_all();
    }
}

/// What the caller supplies.
pub struct Host<'a> {
    /// The installed std source tree or browser bundle, supplied by the host.
    pub std: &'a StandardLibrary,
    /// Item paths whose checked bodies the output renders (golden tests),
    /// and, when collection reads them, the bodies after the ownership
    /// passes ([`Output::own_text`]); a path ending in `*` renders every
    /// body whose path starts with what precedes it (`app/*`, the stage
    /// fixtures of `hd_testkit::stages`).
    /// Only a test build with the `fixtures` feature prints bodies
    /// (`src/tir_view.rs`).
    pub render_tir: &'a [&'a str],
    pub sources: &'a dyn SourceSet,
    pub store: &'a dyn CacheStore,
    pub clock: &'a dyn Clock,
    pub executor: Executor,
}

impl<'a> Host<'a> {
    /// A host that renders no bodies, reads no clock and runs the graph
    /// serially in priority order: what tests, the web compiler and
    /// [`analyze_package`] build on, varying a field with `..`.
    #[must_use]
    pub fn serial(
        std: &'a StandardLibrary,
        sources: &'a dyn SourceSet,
        store: &'a dyn CacheStore,
    ) -> Self {
        Host {
            std,
            render_tir: &[],
            sources,
            store,
            clock: &NoClock,
            executor: Executor::Serial(SerialOrder::Priority),
        }
    }
}

/// A scenario's held call (issue #56): the suspending function whose
/// polls the build stubs, so the driver owns an unfinished root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioHold {
    /// The suspending function to hold, by its top-level name.
    pub func: String,
    /// Whether the stub leaves the frame flagged active, so the next
    /// same-driver poll reports `suspension-reentrant-poll` (`reentrant-poll`).
    pub active: bool,
}

/// What a run is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goal {
    /// A program whose root is `fn main` of this module (its path below
    /// the package, as `main` or `app.main`).
    Program { entry: String },
    /// The package's unit-test program (`docs/compiler/engines-and-test-runner.md`
    /// §19.1): every selected `it` case of its `tests:` blocks, each a
    /// root. `module` limits the cases to one module (`hd test FILE`),
    /// `filter` to the names that contain it (`cli.test.filter`).
    Tests {
        module: Option<String>,
        filter: Option<String>,
    },
    /// A scenario program: the package's entry `main` or `main!` built
    /// with the scenario exports (`hd.cancel`), which drives a runtime
    /// scenario instead of running to completion. The runner builds it,
    /// never the CLI.
    Scenario {
        entry: String,
        /// The suspending function a scenario holds: every poll of its
        /// suspension answers pending without running its body (the
        /// `fixture-runtime-pending-function` directive, or `main` for
        /// `competing-drivers`, whose owned-but-unfinished root is the
        /// whole point, and for `reentrant-poll`, whose frame the next
        /// same-driver poll must find active).
        hold: Option<ScenarioHold>,
    },
    /// Development-only emission of case modules' functions, methods and
    /// closures, without an executable entry or host exports. Each of
    /// `modules` is a package-relative dotted path (as `main`); every
    /// one's definitions are roots, so one link emits many cases (the
    /// self-host harness's emit inputs, #3384). Uninstantiated generics
    /// are skipped with notes in [`Output::fixture_notes`].
    /// Requires the default-enabled `fixtures` crate feature.
    Fixture { modules: Vec<String> },
    /// Every stage over a package; "not implemented" is counted.
    Analyze,
    /// `Analyze`, with each module's `tests:` blocks checked as test code
    /// into its test-role `check` entry, as a test run checks them
    /// (`hd check --tests`, `cli.check.tests`).
    CheckTests,
    /// The `input`th input of a REPL session (docs/compiler/live-execution.md): the root
    /// package's synthetic file `repl#N` ([`hd_project::repl_file`]), a
    /// module outside every package unit, polled as a script. The
    /// sources hold the session's earlier inputs as `repl#K` files, `K`
    /// below `input`, without the inputs that panicked
    /// (`cli.repl.panic.binding`). An input sees `src/lib.hd`'s scope with
    /// each earlier input's top-level names nested in it
    /// (`cli.repl.package.lib`), from the first input that names one of
    /// the library's names on. The run reads and builds only what the
    /// input reaches. With [`Packages::session`], it links as
    /// one more module of that session, so only it is checked, emitted
    /// and linked as one whole-history module.
    ReplInput { input: u32 },
    /// The property engine (`std.testing.engine`, `std-testing.runner.engine`): a
    /// program of std alone, whose one case entry, `hd.test(0, ctx)`, is
    /// the engine's `step` ([`engine_wasm`]).
    Engine,
}

/// The module of the property engine ([`Goal::Engine`]).
pub const ENGINE_MODULE: &str = hd_iface::known::ENGINE_MODULE;

/// A test case as the test plan lists it (§19.2), in content order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    /// The module path, as `pkg.math`.
    pub module: String,
    /// The package-relative file and the registration's 1-based line.
    pub file: String,
    pub line: u32,
    pub name: String,
    /// `it`, `it_each`, `it_prop` or `it_prop_with`.
    pub kind: String,
    pub ignore: Option<String>,
    pub expect_panic: Option<String>,
    /// Why the case cannot run yet.
    pub unsupported: Option<String>,
    /// For a case that runs: its numbers for `hd.test(i, ctx)` and
    /// `hd.test.init(j)`, in its chunk's program.
    pub run: Option<(u32, u32)>,
    /// Its chunk ([`Output::chunks`]); 0 when the cases are one program.
    pub chunk: u32,
}

impl TestCase {
    /// A property test case's base seed (`cli.test.seed`): `flag` (`hd
    /// test --seed N`, `cli.test.seed.flag`) when given, else a hash of the
    /// case's name (64-bit FNV-1a, kept non-negative), so the same name
    /// gives the same seed on every run. Other cases draw nothing and have
    /// none.
    #[must_use]
    pub fn base_seed(&self, flag: Option<i64>) -> Option<i64> {
        if !matches!(self.kind.as_str(), "it_prop" | "it_prop_with") {
            return None;
        }
        Some(flag.unwrap_or_else(|| {
            let hash = self.name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
            i64::try_from(hash >> 1).unwrap_or(i64::MAX)
        }))
    }
}

/// Whether a package-relative file is an integration test file
/// (`module.test.integration`): a file directly under `tests/`.
#[must_use]
pub fn integration_test_file(path: &str) -> bool {
    path.strip_prefix("tests/")
        .is_some_and(|rest| !rest.contains('/'))
}

/// One program of a test run (`docs/compiler/engines-and-test-runner.md` §19.1), built on
/// its own: the unit-test program, or an integration test file
/// (`module.test.integration`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestProgram {
    /// The integration test file; `None` for the unit-test program.
    pub file: Option<String>,
    /// The files its build links: FILE's module or the integration test
    /// file with what it uses (`cli.package.file`), else every file but
    /// those under `tests/`. A joined CLI program adds the integration roots
    /// and the shared test modules they reach.
    pub keep: Vec<String>,
    /// The module whose cases it selects ([`Goal::Tests`]).
    pub module: Option<String>,
}

/// The programs a test run of `package` builds over `sources`: the
/// unit-test program unless `only` (`hd test FILE`) is an integration test
/// file; then each integration test file, or `only` alone when it is one.
/// When `only` is another file, a file under `tests/` is a program only if
/// `doc(path)` says it is a doc test of `only`'s (`module.test.doc.program`).
#[must_use]
pub fn test_programs(
    package: &str,
    sources: &dyn SourceSet,
    only: Option<&str>,
    doc: &dyn Fn(&str) -> bool,
    store: &dyn CacheStore,
) -> Vec<TestProgram> {
    let paths: Vec<String> = sources.list().into_iter().map(|e| e.path).collect();
    let mut out = Vec::new();
    if !only.is_some_and(integration_test_file) {
        out.push(TestProgram {
            file: None,
            keep: match only {
                Some(f) => use_closure(package, sources, f, store),
                None => paths
                    .iter()
                    .filter(|p| !p.starts_with("tests/"))
                    .cloned()
                    .collect(),
            },
            module: only.map(|f| hd_project::module_path(package, f)),
        });
    }
    for p in &paths {
        let wanted = match only {
            Some(f) if integration_test_file(f) => p == f,
            Some(_) => doc(p),
            None => integration_test_file(p),
        };
        if wanted {
            out.push(TestProgram {
                file: Some(p.clone()),
                keep: use_closure(package, sources, p, store),
                module: Some(hd_project::module_path(package, p)),
            });
        }
    }
    out
}

/// A plain CLI test run joins all integration tests to the unit program.
/// Doc tests still build alone, since e.g. a compile-fail test must fail
/// independently. A file selection and the web runner use [`test_programs`].
#[must_use]
pub fn joined_test_programs(
    package: &str,
    sources: &dyn SourceSet,
    doc: &dyn Fn(&str) -> bool,
    store: &dyn CacheStore,
) -> Vec<TestProgram> {
    let mut keep = Vec::new();
    let mut separate = Vec::new();
    let mut integration = false;
    let mut nested = false;
    for entry in sources.list() {
        let path = entry.path;
        if !path.starts_with("tests/") {
            keep.push(path);
        } else if !integration_test_file(&path) {
            nested = true;
        } else if doc(&path) {
            separate.push(path);
        } else {
            integration = true;
            keep.push(path);
        }
    }
    // Without helpers every possible file is already included. Otherwise
    // seed a single worklist with all integration roots (rustc_passes'
    // reachable). Walk through source modules as well, but append only
    // reached helpers. Cost: one discovery, one visit per reached module
    // and use, regardless of how many integration files share them.
    if integration && nested {
        let table = one_package(package, sources);
        let roots = table
            .files
            .iter()
            .enumerate()
            .filter(|(_, p)| integration_test_file(p) && !doc(p))
            .map(|(i, _)| i)
            .collect();
        walk_uses(&table, sources, store, roots, |path| {
            if path.starts_with("tests/") && !integration_test_file(path) {
                keep.push(path.to_owned());
            }
        });
        keep.sort_stable();
    }
    let mut out = vec![TestProgram {
        file: None,
        keep,
        module: None,
    }];
    for path in separate {
        out.push(TestProgram {
            keep: use_closure(package, sources, &path, store),
            module: Some(hd_project::module_path(package, &path)),
            file: Some(path),
        });
    }
    out
}

/// A body as collection reads it, after the ownership passes
/// (`docs/compiler/tir-v2.md`, "Where and when the passes run"): its
/// readable text (`src/tir_view.rs`) and each instruction's syntax node,
/// which the `own` fixture view places it by.
#[derive(Clone, Debug)]
pub struct OwnText {
    pub text: String,
    pub syn: Vec<hd_base::NodeIdx>,
}

/// A concrete fixture type and the source declaration the view filters.
#[derive(Clone, Debug)]
pub struct FixtureLayout {
    pub item: String,
    pub file: String,
    pub lo: u32,
    pub hi: u32,
    pub layout: TypeLayout,
}

/// What a program's package host traits need of its host: the checked
/// contract, and the C tables of its C-bound traits. The client asks the
/// host bindings' stage for the text of either (`hd_stages::host_abi`).
#[derive(Clone, Debug)]
pub struct HostArtifacts {
    pub contract: hd_host_abi::schema::Contract,
    pub c_tables: Vec<hd_host_abi::c::Table>,
}

/// Reads the validated package host metadata of a module, which may come
/// from a cache or an artifact; `None` when it has no package host trait.
pub fn host_artifacts(wasm: &[u8]) -> Result<Option<HostArtifacts>, &'static str> {
    let metadata = hd_host_abi::schema::module_metadata(wasm)?;
    let c_tables = metadata.c_tables;
    let contract = metadata
        .contract
        .filter(|contract| !contract.interfaces.is_empty());
    Ok(contract.map(|contract| HostArtifacts { contract, c_tables }))
}

/// The root entry whose checked requirement row needs a capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilityEntry {
    Main,
    Task,
    Test(String),
}

/// One capability in a checked root entry's requirement row.
/// Selectors are equivalent manifest spellings for the same nominal trait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryCapability {
    pub span: Span,
    pub selectors: Vec<String>,
    pub entry: CapabilityEntry,
    /// Whether the span is a written requirement row rather than an entry point.
    pub written_row: bool,
}

/// The result of a run.
pub struct Output {
    /// Policy-free findings from the optional post-verification analysis.
    pub analysis_diags: DiagBuf,
    /// Checked entry rows, including capabilities unused by the linked code.
    pub entry_capabilities: Vec<EntryCapability>,
    /// With [`Packages::c_tables`]: each root-package host trait bound to
    /// a C provider, and each handle trait such a trait returns, by its
    /// package-relative trait path, with its library and C table, sorted
    /// by path. A trait whose check failed has none.
    pub c_tables: Vec<(String, String, hd_host_abi::c::Table)>,
    pub wasm: Option<Vec<u8>>,
    /// With [`Packages::test_chunks`], a test program split into chunks
    /// (`docs/compiler/engines-and-test-runner.md` §19.1): each chunk's
    /// program, which [`TestCase::chunk`] numbers, and `wasm` is `None`.
    /// Empty when the cases are one program.
    pub chunks: Vec<Vec<u8>>,
    /// What the package host traits need when the default-enabled
    /// `host-artifacts` feature is on.
    pub host_artifacts: Option<HostArtifacts>,
    /// Off-band instruction origins, when `Packages::instruction_origins` is enabled.
    pub instruction_origins: Vec<FunctionOrigins>,
    pub diags: DiagBuf,
    /// Package-relative file paths, indexed by a diagnostic's `FileId`.
    pub files: Vec<String>,
    /// Per file, the text the run read: the text its spans index. A
    /// dependency's file (`<std>/encoding/serde.hd`) is not in the root package's
    /// sources, so positions are located in this text.
    pub texts: Texts<'static>,
    /// Per file, the files of the modules its `use`s reach, its `tests:`
    /// block's included (from the skims this run made; empty for a file it
    /// did not skim).
    pub uses: Vec<Vec<usize>>,
    /// Per file, the hash of its text (`hd_syntax` skim's `source_hash`),
    /// from the skims this run made or its set's last-run record; `None`
    /// for a file it did not skim. A caller fingerprints sources with it
    /// instead of reading every text.
    pub source_hashes: Vec<Option<Hash128>>,
    /// Per file, its module's path.
    pub modules: Vec<String>,
    /// Per file, its module's `check` entry, which [`Output::positions`]
    /// reads.
    checks: Vec<Option<Arc<[u8]>>>,
    /// Parses and source columns already read by this build. Missing data
    /// stays lazy in `Positions`, including modules skipped by a warm link.
    position_inputs: Vec<Arc<positions::ModuleInput>>,
    /// Per file, its module's path as a panic frame names it
    /// (`cli.test.report.frame`), which [`Output::positions`] reads.
    printed: Vec<String>,
    /// Each selected test case's body, by its stable item path
    /// (`shop/$test0`), with the case's registered name.
    test_bodies: Vec<(String, String)>,
    /// How user text shows the module roots that differ from their
    /// package's identifier or share its name (`ModuleTable::shown_roots`).
    pub shown_roots: Vec<hd_project::ShownRoot>,
    pub counters: Counters,
    pub report: PipelineReport,
    /// Each built unit interface's blob, by unit path.
    pub ifaces: Vec<(String, Arc<[u8]>)>,
    /// With [`Packages::resolve_trace`], each unit whose interface the run
    /// built, in build order.
    pub resolve_traces: Vec<ResolveTrace>,
    /// Public modules of the package and dependencies, as seen by
    /// an importer outside the package. Empty without `doc_scopes`.
    pub doc_pages: Vec<String>,
    /// With [`Packages::doc_scopes`], each module of the root package with
    /// the names its scope binds: its own declarations and its `use`s.
    pub scopes: Vec<(String, Vec<(String, hd_iface::Named)>)>,
    /// With [`Packages::query`], what the name there refers to.
    pub reference: Option<ide::Reference>,
    /// With a completion [`Packages::query`], the names that may be
    /// written there.
    pub completion: Option<Vec<ide::Candidate>>,
    /// With a uses [`Packages::query`], every place the root package's
    /// checked modules name what the name there refers to, its
    /// declaration among them, each as an output file index and a byte
    /// span, in file and offset order.
    pub name_uses: Option<Vec<(usize, u32, u32)>>,
    /// With an annotate [`Packages::query`], what each identifier of the
    /// queried modules refers to ([`ide::Ask::Annotate`]).
    pub annotations: Option<Vec<ide::Annotated>>,
    /// Readable TIR of the bodies a `Host::render_tir` named, by item path.
    pub tir_text: std::collections::BTreeMap<String, String>,
    /// The bodies a `Host::render_tir` named that collection read, after
    /// the ownership passes, by item path.
    pub own_text: std::collections::BTreeMap<String, OwnText>,
    /// Deterministic development fixture notes, separate from language diagnostics.
    pub fixture_notes: Vec<String>,
    /// Actual backend layouts of a development fixture's concrete struct declarations.
    pub fixture_layouts: Vec<FixtureLayout>,
    /// A test run's selected cases, in content order.
    pub tests: Vec<TestCase>,
    /// Items in the run's global `InternPool` at the end (a size counter).
    pub pool_items: u32,
    /// With [`Packages::session`] and a linked module: what the module adds
    /// to the session, its exports and the inits it runs. Once the module
    /// has run, the caller adds it ([`Session::add`]) before building the
    /// next module; a module that failed adds nothing.
    pub session_added: Option<Session>,
    /// The engine target whose pipeline built this output
    /// ([`Packages::target`]), as the caller asked for it.
    pub target: EngineTarget,
    /// Instruction sets by host binding. Omission uses the fixed target.
    pub features: Option<HostTargets<WasmFeatures>>,
    /// The optimization level whose pipeline built this output
    /// ([`Packages::level`]).
    pub level: OptLevel,
    /// Whether allocation/count auditing was enabled.
    pub checked: bool,
    /// The run's toolchain key (`crates/hd_cache/DESIGN.md` §5.3): the compiler build and the
    /// std sources it built with.
    pub toolchain: Hash128,
    /// The content key of the pipeline that built this output
    /// (`crates/hd_opt/DESIGN.md` (optimization pipelines) §3.2), for its `target` and `level`.
    pub pipeline: Hash128,
}

impl Output {
    /// Diagnostics as `severity: file:lo..hi: code: message`, in content
    /// order. Tests use this form; the CLI uses [`Output::render_located`].
    #[must_use]
    pub fn render(&self) -> String {
        self.diags
            .render_compact(&|s: Span| format!("{}:{}..{}", self.file_name(s), s.lo, s.hi))
    }

    /// Diagnostics as `severity: file:line:column: code: message`, in content
    /// order. Line and column are 1-based; the column counts characters from
    /// the line start.
    #[must_use]
    pub fn render_located(&self) -> String {
        self.diags.render_compact(&|s: Span| {
            let (file, line, column) = self.locate(s);
            format!("{file}:{line}:{column}")
        })
    }

    /// Text for the user: each internal module path of test or task code
    /// named by its file (`hd_project::user_text`), and each package named
    /// by its name, with its dependency key after a type when another
    /// package shares that name (`hd_project::show_roots`).
    #[must_use]
    pub fn user_text(&self, text: &str) -> String {
        let text = hd_project::user_text(text, &|path| {
            let i = self.modules.iter().position(|m| m == path)?;
            self.files.get(i).cloned()
        });
        if self.shown_roots.is_empty() {
            text
        } else {
            hd_project::show_roots(&text, &self.shown_roots)
        }
    }

    /// The package-relative file, 1-based line and column of a span's start.
    #[must_use]
    pub fn locate(&self, s: Span) -> (String, usize, usize) {
        let file = self.file_name(s);
        let (line, column) = s
            .file
            .get()
            .and_then(|_| self.texts.line_column(s.file.idx(), s.lo as usize))
            .unwrap_or((1, 1));
        (file, line, column)
    }

    /// What resolves the anchors of the built program's line table to
    /// files and lines (`crates/hd_wasm/DESIGN.md` §15.9), its modules kept in `pool`
    /// with those of the command's other programs.
    #[must_use]
    pub fn positions(&self, pool: &mut PositionPool) -> Positions {
        Positions::new(pool, self)
    }

    fn file_name(&self, s: Span) -> String {
        s.file
            .get()
            .and_then(|_| self.files.get(s.file.idx()).cloned())
            .unwrap_or_default()
    }
}

struct SkimOut {
    /// The text's own skim.
    file: Arc<skims::FileSkim>,
    /// The module paths its library code uses: its unit edges and
    /// `closure(m)`.
    uses: Vec<String>,
    /// The module paths only its `tests:` block uses, which make no unit
    /// edge (`module.cycle.test-code`) and widen only the test role's
    /// closure ([`Run::module_closure`]).
    test_uses: Vec<String>,
    /// Its library uses as the module graph reads them: the written ones,
    /// then the implicit ones (`hd_project::UseRef`).
    refs: Vec<hd_project::UseRef>,
    /// Structural use-root failures, already found while forming edges.
    root_errors: Vec<(u32, hd_project::UseRootError)>,
}

/// A unit's stage-A diagnostics, with the module each belongs to, the
/// severity each was reported with and its fix-its (a cache hit re-emits
/// them).
type IfaceDiags = Vec<(
    usize,
    Code,
    Severity,
    hd_iface::anchor::Anchor,
    String,
    Vec<IfaceFix>,
    Vec<IfaceLabel>,
)>;

/// A secondary location anchored to its declaration, including other modules.
struct IfaceLabel {
    module: String,
    anchor: hd_iface::anchor::Anchor,
    message: String,
}

/// A stage-A fix-it as an interface entry keeps it: no byte offsets, as
/// for its diagnostic. Each edit is its module, an anchor of the token at
/// its start, its start and end as byte distances from that token's start
/// (wrapping, so whitespace before the token makes them negative), and
/// its text.
struct IfaceFix {
    title: String,
    exact: bool,
    edits: Vec<(usize, hd_iface::anchor::Anchor, u32, u32, String)>,
}

/// A module's TIR and body diagnostics after `Body(m)`, the hidden
/// methods its derivations add (`crates/hd_tir/DESIGN.md` §4.13.9), and the
/// results and rows inferred for its private callables (§4.13.1).
struct BodyOut {
    bodies: Vec<Written>,
    /// Those of `@cfg` functions, by index.
    configured: Vec<(usize, BuildProfile)>,
    diags: DiagBuf,
    derived: Vec<Item>,
    inferred: Vec<crate::check::ported::Inferred>,
    dbg: Vec<crate::check::DbgRef>,
    bindings: Vec<InputBinding>,
    /// What the checks of several modules read of it: its part of its
    /// unit's, the bindings that only their statement stores, and its flow.
    joint: Joint,
    constants: Vec<DefId>,
    flow: Flow,
    /// The C tables of its host traits ([`c_tables`]).
    c_tables: Vec<u8>,
}

/// Only a fetched or freshly stored entry can populate a check row.
#[derive(Clone, Copy)]
enum CheckInput {
    Row,
    Full,
    Fetched(Hash128),
    Fresh(Hash128),
}

/// A module's `check` entry, as far as `prog_key` needs it.
struct CheckOut {
    /// Absent when a compact row suffices for every remaining reader.
    entry: Option<Arc<[u8]>>,
    /// The module's flow (the entry's section 5, [`joint::encode_flow`]),
    /// which `InitOrder` and the check of the crossing closures read.
    summary: Box<[u8]>,
    content: Hash128,
    has_errors: bool,
    /// Its part of its unit's checks (the entry's section 8).
    joint: Joint,
    /// The module has an init body, known without reading the entry's bodies.
    has_init: bool,
    /// The C tables of its host traits (the entry's section 9, [`c_tables`]).
    c_tables: Box<[u8]>,
}

/// One cached generated traversal and its immutable handle dependencies.
struct SuppliedFamily {
    bodies: Vec<Body>,
    index: HashMap<DefId, usize>,
    hash: Hash128,
    inlineable: bool,
}
type SuppliedFamilyCell = Arc<OnceLock<StageResult<Option<Arc<SuppliedFamily>>>>>;

/// The program as `Collect` decoded it.
struct ProgramTables {
    items: ProgramItems,
    /// Supplied tuple factories have no checked declaration. Their generic
    /// return templates serve collection and emission; bodies live in Collected.
    supplied_rets: Mutex<HashMap<DefId, Ty>>,
    supplied_families: Mutex<HashMap<(DefId, Ty), SuppliedFamilyCell>>,
    private_templates: OnceLock<Vec<(DefId, DefId, DefId)>>,
    /// Public prelude export identities, resolved once for this checked program.
    prelude_names: PreludeNames,
    /// The build ID (`Env::build_id`), made once per build.
    build_id: OnceLock<u64>,
    bodies: Bodies,
    /// A test program's impls that no unit table holds: those of the
    /// `tests:` blocks, which only the test role checks
    /// (`names.tests.module-items`, `module.test.code`). The program view
    /// reads them as its own table, so a memo entry that probed one is
    /// never shared with a library-role context, nor one of theirs used
    /// here. Empty outside a test run.
    test_impls: ImplTable,
    /// Each closure type's run-time tuple (`LayoutEnv::closure_repr`),
    /// made once from its item's decoded body.
    closure_reprs: Mutex<HashMap<Ty, Option<Ty>>>,
    /// The declarations with a `std.rt.Drop` implementation, found once on
    /// the first layout that asks.
    drop_impls: OnceLock<HashSet<DefId>>,
    /// The template of each trait that has one, the first in item order.
    templates: OnceLock<HashMap<DefId, DefId>>,
    /// The dev ownership walks' store probes (`own::Run::owned_bottom_up`):
    /// each node probed or walked, and the probes no walk has taken yet.
    probes: Mutex<own::Probes>,
    /// Where the scans of each instance owned in dev are kept
    /// ([`own::scans`]).
    scans: Mutex<HashMap<own::Node, Arc<own::scans::Scans>>>,
    /// Each stored owned form's content hash and names, by its body's
    /// address (`own::keep_wire`), for the dev link's unit keys.
    /// In shards by address, so the link's threads read it without
    /// waiting on each other.
    wires: hd_base::sharded::Sharded<HashMap<usize, own::Wire>>,
    /// The program's non-std declarations' deep hashes ([`Run::decls`]),
    /// made on first use: a stored owned form's recorded declarations
    /// and a stored unit's key read them.
    decls: OnceLock<unit_decls::Decls>,
}

/// Immutable late-program naming metadata. The fixed prelude is resolved
/// once; repeated nominal renders perform only one declaration-ID lookup.
#[derive(Default)]
struct PreludeNames(OnceLock<HashMap<DefId, &'static str>>);

impl PreludeNames {
    fn get(
        &self,
        def: DefId,
        mut exported: impl FnMut(&str, &str) -> Option<DefId>,
    ) -> Option<&'static str> {
        if def == DefId::NONE {
            return None;
        }
        self.0
            .get_or_init(|| {
                let mut names = HashMap::default();
                for &(module, bindings) in hd_iface::PRELUDE {
                    for &name in bindings {
                        if let Some(def) = exported(module, name).filter(|d| *d != DefId::NONE) {
                            names.entry(def).or_insert(name);
                        }
                    }
                }
                names
            })
            .get(&def)
            .copied()
    }
}

/// The items collected for one program, each decoded on first use: a program reads
/// a small part of std. Declaration IDs share the run's path table, so holes
/// include module paths and declarations outside this program.
#[derive(Default)]
struct ProgramItems {
    sources: Vec<ItemSource>,
    /// By declaration: its source and its position there.
    slots: Vec<Option<(u32, u32)>>,
    /// std's modules, whose entries are read on first use.
    std: StdModules,
}

/// What reading a module's `check` entry needs of its run.
struct EntryCx {
    pool: Arc<InternPool>,
    paths: Arc<PathTable>,
    syms: Arc<ShardedInterner>,
    known: Arc<hd_iface::KnownItems>,
    build_profile: BuildProfile,
}

/// std's modules in this program. A program reaches a small part of std, so a module's
/// items and bodies are indexed when something first asks for one of them. Every item
/// and body of a std module has a path under that module, and its impls are in the
/// unit interface, so a lookup needs only its own module.
#[derive(Default)]
struct StdModules {
    cx: Option<EntryCx>,
    /// By the module's path node: its position in `modules`.
    by_node: HashMap<PathId, u32>,
    modules: Vec<StdModule>,
    /// By declaration, for the paths known when the tables were built: 0 for not
    /// looked up yet, 1 for no std module, else 2 plus its position in `modules`.
    /// Lookups are frequent, and most ask again for a declaration they asked for.
    known: Vec<std::sync::atomic::AtomicU32>,
}

struct StdModule {
    m: usize,
    entry: Arc<[u8]>,
    read: OnceLock<Option<StdEntry>>,
}

struct StdEntry {
    items: hd_iface::Items,
    positions: HashMap<DefId, u32>,
    bodies: HashMap<Hash128, LazyBody>,
}

impl StdModules {
    /// The entry of the std module that declares `def`, or `None` when no std module
    /// does. A module whose entry does not decode reads as empty, and `Collect`
    /// fails when a body it needs is missing.
    fn entry_of(&self, def: DefId) -> Option<&StdEntry> {
        use std::sync::atomic::Ordering::Relaxed;
        let cx = self.cx.as_ref()?;
        let known = self.known.get(def.raw() as usize);
        let at = match known.map_or(0, |k| k.load(Relaxed)) {
            0 => {
                if def.raw() >= cx.paths.len() {
                    return None;
                }
                let node = cx.paths.def_module(PathId::from_raw(def.raw()));
                let at = self.by_node.get(&node).copied();
                if let Some(k) = known {
                    k.store(at.map_or(1, |at| at + 2), Relaxed);
                }
                at?
            }
            1 => return None,
            at => at - 2,
        };
        let module = &self.modules[at as usize];
        module
            .read
            .get_or_init(|| StdEntry::read(cx, module.m, &module.entry))
            .as_ref()
    }

    /// The entries read so far.
    fn read_entries(&self) -> impl Iterator<Item = &StdEntry> {
        self.modules.iter().filter_map(|m| m.read.get()?.as_ref())
    }
}

impl StdEntry {
    fn read(cx: &EntryCx, m: usize, entry: &Arc<[u8]>) -> Option<StdEntry> {
        let names = Names {
            pool: &cx.pool,
            paths: &cx.paths,
            syms: &cx.syms,
            known: &cx.known,
        };
        let range = item_section(entry)?;
        let items = hd_iface::decode_lazy_in(&names, entry.clone(), range)?.0;
        let configured = configured_bodies(&names, &items, cx.build_profile);
        let mut bodies = HashMap::default();
        for (mut item, at) in body_index(entry)? {
            if let Some(selected) = configured.get(&item) {
                let Some(canonical) = selected else { continue };
                item = *canonical;
            }
            let lazy = LazyBody {
                wire: Some((m, entry.clone(), at)),
                forms: OnceLock::new(),
            };
            bodies.insert(item, lazy);
        }
        let positions = items
            .defs()
            .iter()
            .enumerate()
            .map(|(i, def)| (*def, u32_of(i)))
            .collect();
        Some(StdEntry {
            items,
            positions,
            bodies,
        })
    }
}

/// A module's configured bodies: each profile's key, and the canonical key when this
/// build selects that profile (`annot.cfg.selection`).
fn configured_bodies(
    names: &Names<'_>,
    items: &hd_iface::Items,
    profile: BuildProfile,
) -> HashMap<Hash128, Option<Hash128>> {
    let mut configured = HashMap::default();
    for it in items.configured() {
        for canonical in configured_body_keys(names, it) {
            let debug = cfg_body_key(canonical, BuildProfile::Checked);
            let release = cfg_body_key(canonical, BuildProfile::Release);
            configured.insert(
                debug,
                (profile == BuildProfile::Checked).then_some(canonical),
            );
            configured.insert(
                release,
                (profile == BuildProfile::Release).then_some(canonical),
            );
        }
    }
    configured
}

/// Where a program's items come from.
enum ItemSource {
    Check(Box<hd_iface::Items>),
    Interface(Arc<UnitIface>),
}

impl ItemSource {
    fn items(&self) -> &hd_iface::Items {
        match self {
            ItemSource::Check(items) => items,
            ItemSource::Interface(iface) => &iface.items,
        }
    }
}

impl ProgramItems {
    fn get(&self, def: DefId) -> Option<&Item> {
        if let Some(entry) = self.std.entry_of(def)
            && let Some(at) = entry.positions.get(&def)
        {
            return entry.items.get(*at as usize);
        }
        let (source, at) = (*self.slots.get(def.raw() as usize)?)?;
        self.sources[source as usize].items().get(at as usize)
    }

    /// The impls this program holds whose kind and inherence `want` accepts,
    /// reading only their records.
    fn impls(&self, want: fn(hd_iface::ImplKind, bool) -> bool) -> impl Iterator<Item = &Item> {
        self.sources
            .iter()
            .enumerate()
            .flat_map(move |(s, source)| {
                let items = source.items();
                items.defs().iter().enumerate().filter_map(move |(i, def)| {
                    let (kind, inherent) = items.impl_kind(i)?;
                    let held = self.slots[def.raw() as usize] == Some((u32_of(s), u32_of(i)));
                    (held && want(kind, inherent)).then(|| items.get(i))?
                })
            })
    }

    /// The items this program holds, each in its current version, but
    /// those `std` says are std's, reading every record.
    fn program_items<'s>(
        &'s self,
        std: &'s dyn Fn(DefId) -> bool,
    ) -> impl Iterator<Item = &'s Item> + 's {
        self.sources
            .iter()
            .enumerate()
            .flat_map(move |(s, source)| {
                let items = source.items();
                items.defs().iter().enumerate().filter_map(move |(i, def)| {
                    let held = self.slots[def.raw() as usize] == Some((u32_of(s), u32_of(i)));
                    (held && !std(*def)).then(|| items.get(i))?
                })
            })
    }

    /// A checked module's items replace earlier versions of those items.
    fn add_checked(&mut self, items: hd_iface::Items) {
        self.add(ItemSource::Check(Box::new(items)), true);
    }

    /// A unit interface's items fill gaps without replacing checked declarations.
    fn add_interface(&mut self, iface: Arc<UnitIface>) {
        self.add(ItemSource::Interface(iface), false);
    }

    fn add(&mut self, source: ItemSource, replace: bool) {
        let at = u32_of(self.sources.len());
        for (i, def) in source.items().defs().iter().enumerate() {
            assert!(def.get().is_some(), "program item has a declaration");
            let def = def.raw() as usize;
            if self.slots.len() <= def {
                self.slots.resize(def + 1, None);
            }
            if replace || self.slots[def].is_none() {
                self.slots[def] = Some((at, u32_of(i)));
            }
        }
        self.sources.push(source);
    }
}

/// The program's TIR bodies ([`Run::body_of`]), by item. Each is decoded
/// on first use: collection reaches a small part of the program (most of
/// std is never called), and a relink after an edit would otherwise
/// decode every body of every module again (#49). An earlier REPL input's
/// bodies are read the same way, so a build does not decode the session.
struct Bodies {
    /// By the item's path hash, which a `check` entry stores with each
    /// body: indexing interns nothing.
    all: HashMap<Hash128, LazyBody>,
    /// Set when a body's bytes did not decode: `Collect` then fails as a
    /// module whose entry did not decode.
    bad: std::sync::atomic::AtomicBool,
    /// Set when the ownership passes refused a body, or their output
    /// failed its verification: `Collect` then fails with it.
    own_error: Mutex<Option<String>>,
}

/// One body: where its wire bytes are, and what a build derives from them. The
/// table holds one per body of every module and a build reads few, so the
/// derived forms are allocated on first use.
struct LazyBody {
    /// The module, its `check` entry, and the body's bytes in it; `None`
    /// for a body built in this run (a module cycle's init run).
    wire: Option<(usize, Arc<[u8]>, std::ops::Range<usize>)>,
    forms: OnceLock<Box<BodyForms>>,
}

/// A body once decoded, and with the ownership passes on, the body after them.
#[derive(Default)]
struct BodyForms {
    /// Whether a checked exit transfers a pointer guard, before inlining.
    returns_guard: OnceLock<bool>,
    body: OnceLock<Option<(Body, Hash128)>>,
    owned: OnceLock<Option<(Body, Hash128)>>,
    /// Set once a rendering build has offered the body to its view.
    rendered: OnceLock<()>,
    /// The body's TIR hash, read from its bytes once per run
    /// ([`LazyBody::tir_hash`]).
    tir: OnceLock<Option<Hash128>>,
    /// The digest of the declarations the body's bytes name, once per run
    /// ([`Run::body_decls`]).
    decls: OnceLock<Option<Hash128>>,
}

impl std::ops::Deref for LazyBody {
    type Target = BodyForms;
    fn deref(&self) -> &BodyForms {
        self.forms.get_or_init(Box::default)
    }
}

impl LazyBody {
    /// The TIR hash of the body's stored bytes (`hd_tir::wire::tir_hash`),
    /// once per run: every store key and recorded read that names the body
    /// hashes its bytes once, not once per reader. `None` for a body built
    /// in this run, which has no bytes.
    fn tir_hash(&self) -> Option<Hash128> {
        *self.tir.get_or_init(|| {
            let (_, entry, at) = self.wire.as_ref()?;
            entry.get(at.clone()).map(hd_tir::wire::tir_hash)
        })
    }

    /// Whether there is a body, without decoding it: its bytes in a check
    /// entry, which the store took whole and checksummed, or a body built
    /// in this run. Collection asks it of each callee (`has_body`); a
    /// decode there read every callee's checked body, though a dev build
    /// takes most owned forms from the store and reads none of them.
    fn present(&self) -> bool {
        match &self.wire {
            Some((_, entry, at)) => entry.get(at.clone()).is_some(),
            None => self.body.get().is_some_and(Option::is_some),
        }
    }

    fn ready(body: Body, tir: Hash128) -> Self {
        let forms = BodyForms {
            body: OnceLock::from(Some((body, tir))),
            ..BodyForms::default()
        };
        LazyBody {
            wire: None,
            forms: OnceLock::from(Box::new(forms)),
        }
    }
}

/// One run of a module cycle's initialization (`InitOrder`, spec 10
/// `module.init.cycle.step`): statements `start..end` of `module`, which
/// run one after another, and their instructions in its `Init` body.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InitRun {
    module: String,
    start: u32,
    end: u32,
    insts: std::ops::Range<u32>,
}

struct CollectOut {
    collected: Collected,
    order: Vec<hd_base::InstId>,
    prog_key: Hash128,
    roots: Roots,
    /// The `std.rt.host_provider` instance per entry row key whose host
    /// provider is installed behind a reference (req.ref.host.reference-values).
    host_refs: Vec<(Ty, Hash128)>,
}

/// Module `m`'s skim: its text's skim `file`, with the module paths it
/// uses, `session` among them, the session modules of a REPL input
/// ([`session_uses`]), and apart the paths its `tests:` block uses.
fn skim_module(
    table: &ModuleTable,
    m: usize,
    file: Arc<skims::FileSkim>,
    session: Vec<String>,
) -> SkimOut {
    let module = &table.modules[m].path;
    let roots = table.use_roots(ModuleId::from_raw(u32_of(m)));
    let (mut refs, root_errors) = written_refs(&file, &roots);
    let mut uses: Vec<String> = refs.iter().map(|r| r.path.clone()).collect();
    // A `tests:` block's uses, of this package or another, such as a dev
    // dependency (`module.test.dev-dependency.in-tests`): the block is
    // test code, so they make no unit edge (`module.cycle.test-code`).
    // The block is checked with its module in the test role, whose
    // closure they join.
    let mut test_uses = written_test_uses(&file.test_uses, &roots);
    // Test code has the prelude's `std.testing` row
    // (`module.prelude.test-assertions`), and its test cases run bodies of
    // `std.testing` (`case_timeout` for a `timeout`), so that unit
    // joins its closure; std's own test code makes no such edge. A test
    // module is test code as a whole, in a unit no library code uses;
    // a `tests:` block is test code only in the test role.
    let package = table.modules[m].package;
    let testing_elsewhere = table
        .module_of_use(hd_iface::known::TESTING_MODULE)
        .is_some_and(|t| table.modules[t.idx()].package != package);
    if testing_elsewhere {
        if table.modules[m].role == hd_project::Role::Test {
            uses.push(hd_iface::known::TESTING_MODULE.to_owned());
            refs.push(namespace_ref(hd_iface::known::TESTING_MODULE));
        } else if file.has_tests_block {
            test_uses.push(hd_iface::known::TESTING_MODULE.to_owned());
        }
    }
    // A REPL input sees `src/lib.hd`, once its session holds it, and the
    // earlier inputs through its session scope, so their units join its
    // closure. It uses the library and the input just before it: that
    // input uses the one before, so the closure, and every key and order
    // over it, is the same as with a use of each earlier input, at one
    // edge per input instead of one per pair of inputs.
    refs.extend(session.iter().map(|s| namespace_ref(s)));
    uses.extend(session);
    // The prelude's fixed uses (`module.prelude.fixed-uses`): each row is
    // a grouped use of its names.
    if module != hd_iface::known::CORE_MODULE {
        for (row, names) in hd_iface::known::prelude_rows(module) {
            uses.push((*row).to_owned());
            refs.push(hd_project::UseRef {
                path: (*row).to_owned(),
                grouped: true,
                public: false,
                names: names
                    .iter()
                    .map(|n| ((*n).to_owned(), (*n).to_owned()))
                    .collect(),
                line: None,
            });
        }
    }
    SkimOut {
        file,
        uses,
        test_uses,
        refs,
        root_errors,
    }
}

/// The fixed language providers: prelude declarations, compiler-known
/// items and built-in inherent homes. These are checking prerequisites,
/// not source `use` edges, so they create no artificial module cycles.
/// Cost: O(K) lookups for the fixed compiler tables, never a path-table scan.
fn language_modules(table: &ModuleTable) -> Vec<usize> {
    let paths = hd_iface::known::PRELUDE
        .iter()
        .map(|(p, _)| *p)
        .chain(hd_iface::known::item_modules().iter().map(String::as_str))
        .chain(hd_iface::known::BUILTIN_HOMES.iter().copied());
    let mut modules: Vec<usize> = paths
        .filter_map(|p| table.module(p).map(ModuleId::idx))
        .collect();
    modules.sort_stable();
    modules.dedup();
    modules
}

/// An implicit use of module `path` as a namespace.
fn namespace_ref(path: &str) -> hd_project::UseRef {
    hd_project::UseRef {
        path: path.to_owned(),
        ..hd_project::UseRef::default()
    }
}

/// A file's written library uses as the module graph reads them, their
/// roots replaced by the module paths they name. A path whose root names
/// nothing makes no edge; resolution reports it.
fn written_refs(
    file: &skims::FileSkim,
    roots: &hd_project::UseRoots,
) -> (
    Vec<hd_project::UseRef>,
    Vec<(u32, hd_project::UseRootError)>,
) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for (line, (path, shape)) in (0u32..).zip(file.use_paths.iter().zip(&file.use_shapes)) {
        if path.is_empty() {
            continue;
        }
        let segs: Vec<&str> = path.split('.').collect();
        match roots.absolute(&segs) {
            Ok(abs) => out.push(hd_project::UseRef {
                path: abs.join("."),
                grouped: shape.grouped,
                public: shape.public,
                names: shape.names.clone(),
                line: Some(line),
            }),
            Err(error) => errors.push((line, error)),
        }
    }
    (out, errors)
}

/// The roots a program's exports poll.
enum Roots {
    /// All collected own fixture bodies, independent of executable exports.
    #[cfg(feature = "fixtures")]
    Fixture(Vec<Hash128>),
    /// `main`, its report and the inits it reaches.
    Main {
        def: DefId,
        key: Hash128,
        /// The entry module's own init bodies, the inits that may
        /// `block_on`: its whole init, or its runs in a module cycle.
        entry_inits: Vec<Hash128>,
        report: Option<Hash128>,
    },
    /// A script: its first own init body, which runs with its entry
    /// providers after the inits before it. `own` holds every own body:
    /// its whole init, or its runs in a module cycle. The inits after the
    /// first then run in order, the own ones with the entry providers.
    Script {
        def: DefId,
        key: Hash128,
        own: Vec<Hash128>,
        /// The report function of a result that `?` makes
        /// (`module.init.script-try.reference-values`).
        report: Option<Hash128>,
    },
    /// The inputs of a joined REPL build ([`Packages::inputs_from`]), in
    /// order, each a script.
    Inputs(Vec<JoinedInput>),
    /// Each running case (item, instance, report), and the init units
    /// ([`hd_wasm::Entry::Tests`]).
    Tests {
        cases: Vec<(DefId, Hash128, Option<Hash128>)>,
        units: Vec<Vec<Hash128>>,
        deps: Vec<Vec<u32>>,
        groups: Vec<Vec<u32>>,
    },
    /// A scenario's `main`, its report and the inits it reaches: like
    /// `Main`, but linked with the scenario exports.
    Scenario {
        def: DefId,
        key: Hash128,
        /// The entry module's own init bodies, the inits that may
        /// `block_on`: its whole init, or its runs in a module cycle.
        entry_inits: Vec<Hash128>,
        report: Option<Hash128>,
        /// The entry module's top-level cleanup function, called by
        /// `hd.scenario.cleanup`; `None` when it declares none.
        cleanup: Option<Hash128>,
    },
}

/// One input of a joined REPL build: its number, its first own init body
/// and that body's instance, every init it runs, in order, and its own
/// ones (as [`Roots::Script`]'s `own`).
struct JoinedInput {
    number: u32,
    def: DefId,
    key: Hash128,
    inits: Vec<Hash128>,
    own: Vec<Hash128>,
}

/// A module's `tests:` blocks after checking: the case items and the
/// registrations.
type TestsOut = (Vec<Item>, Vec<crate::check::tests::TestReg>);

/// A user template of a unit's interface: its declaring module's path
/// and its trait, `None` for a tuple template.
type UnitTemplate = (String, Option<DefId>);

/// What a key reads of a unit's closure, folded once per unit in
/// dependency order (a Merkle digest, as a content-addressed build hashes
/// a node over its inputs' hashes): the paths and deep hashes, the names
/// hashes, and the user template modules of the closure. A key then
/// hashes the digests of the units it reads directly, not each unit of
/// their closures. Cost: O(direct uses + templates) per unit, once.
struct Digest {
    deep: Hash128,
    /// The closure's [`UnitIface::visible_hash`]es: the part of each
    /// interface a unit reads without naming its unit (#2986).
    visible: Hash128,
    names: Hash128,
    templates: Arc<[UnitTemplate]>,
}

/// One tuple template's member steps, computed once (`docs/compiler/type-checking.md` (trait solver)
/// §3.9); `None` for a template whose body does not check.
type Plans = HashMap<DefId, Arc<[MemberStep]>>;

/// `src/lib.hd` lowered for a REPL session: its scope, its kinds, and its
/// private items, which no interface carries.
struct LibScope {
    scope: hd_iface::ModuleScope,
    private: Vec<Item>,
}

/// The REPL input modules of a run ([`Goal::ReplInput`]), and which of
/// them see `src/lib.hd`.
struct ReplInputs {
    /// (number, module), by number.
    sorted: Vec<(u32, usize)>,
    /// `sorted` without the failed inputs ([`Packages::failed_inputs`]):
    /// the inputs a later input sees.
    visible: Vec<(u32, usize)>,
    /// The failed inputs, listed here or not.
    failed: HashSet<u32>,
    /// Each module's number, if it is an input.
    numbers: Vec<Option<u32>>,
    /// The input this run builds, by module; `None` for the prelude, which
    /// is no user input of a package, and every other
    /// goal.
    input: Option<usize>,
    /// The numbers of the inputs this run builds, from the first to the
    /// goal's input ([`Packages::inputs_from`]); `None` for every other
    /// goal.
    built: Option<(u32, u32)>,
    /// Whether the run builds them as one module of several inputs, with
    /// numbered entry exports ([`Packages::inputs_from`]).
    joined: bool,
    /// The root package's `src/lib.hd`, if it has one.
    lib: Option<usize>,
    /// Per module: whether it is an input whose session holds `src/lib.hd`
    /// (`cli.repl.package.lib`). A session loads the library lazily: from
    /// the first input that names one of its names on, so a session whose
    /// library does not build still evaluates an input that never names it
    /// ([`ReplInputs::new`]).
    with_lib: Vec<bool>,
}

impl ReplInputs {
    /// The REPL inputs among `table`'s modules, for a run of `goal`. An
    /// input's session holds `src/lib.hd` when an earlier input's does, or
    /// when one of the input's identifiers is a name the library declares
    /// ([`lib_names`]), or, for a completion (`completing`), when it is
    /// the goal's input: the word being written may name any of the
    /// library's names. `text` reads a module's text; only the library's
    /// and the inputs' are read, and only while no input holds the library.
    fn new(
        table: &ModuleTable,
        goal: &Goal,
        (from, session): (Option<u32>, Option<&Session>),
        (failed, completing): (&[u32], bool),
        text: &mut dyn FnMut(usize) -> Arc<str>,
    ) -> Self {
        let n = table.modules.len();
        // A set, so each input asks once whether it failed.
        let failed: HashSet<u32> = failed.iter().copied().collect();
        let numbers: Vec<Option<u32>> = (0..n)
            .map(|k| {
                (table.modules[k].package == 0)
                    .then(|| hd_project::repl_input(&table.files[k]))
                    .flatten()
            })
            .collect();
        let mut sorted: Vec<(u32, usize)> = numbers
            .iter()
            .enumerate()
            .filter_map(|(k, n)| Some(((*n)?, k)))
            .collect();
        sorted.sort_stable();
        let visible: Vec<(u32, usize)> = sorted
            .iter()
            .filter(|(n, _)| !failed.contains(n))
            .copied()
            .collect();
        let built = match goal {
            Goal::ReplInput { input } => Some(*input),
            _ => None,
        };
        let input = built.and_then(|b| sorted.iter().find(|(n, _)| *n == b).map(|(_, k)| *k));
        let lib = table
            .sources
            .iter()
            .position(|(p, file)| *p == 0 && file == "src/lib.hd");
        let mut with_lib = vec![false; n];
        if let (Some(lib), Some(built)) = (lib, built) {
            let mut names: Option<HashSet<String>> = None;
            // An input the session holds says whether its session held the
            // library, and so does the session's last input before one
            // built here that did not fail, so the inputs a build leaves
            // out still decide it (`Session::reach`).
            let kept = |number: u32| Some(session?.inputs.get(&number)?.lib);
            let before = |number: u32| {
                session.is_some_and(|session| {
                    (session.inputs.range(..number).rev())
                        .find(|&(&n, _)| !failed.contains(&n))
                        .is_some_and(|(_, entries)| entries.lib)
                })
            };
            let mut joined = false;
            for &(number, k) in sorted.iter().take_while(|(number, _)| *number <= built) {
                let own = kept(number).unwrap_or_else(|| {
                    joined || before(number) || (completing && number == built) || {
                        let names = names.get_or_insert_with(|| lib_names(&text(lib)));
                        names_any(&text(k), names)
                    }
                });
                with_lib[k] = own;
                // A failed input's session is its own: it leaves the
                // library out of later inputs' that never name it.
                if !failed.contains(&number) {
                    joined = own;
                }
            }
        }
        ReplInputs {
            sorted,
            visible,
            failed,
            numbers,
            input,
            built: built.map(|b| (from.unwrap_or(b), b)),
            joined: built.is_some() && from.is_some(),
            lib,
            with_lib,
        }
    }

    /// Whether the run builds input `number` ([`ReplInputs::built`]).
    fn builds(&self, number: u32) -> bool {
        self.built
            .is_some_and(|(first, last)| (first..=last).contains(&number))
    }
}

/// The names that make an input need `src/lib.hd`: the library's
/// top-level names, and the name of each of its functions and methods, as
/// a method of a library trait implemented for a std type is called by
/// its name alone (`names.member.trait-available`). From its tokens, so
/// a library that does not parse or check still has them.
fn lib_names(text: &str) -> HashSet<String> {
    let tokens = hd_syntax::lex(text.as_bytes()).tokens;
    hd_syntax::top_level_names_from_tokens(text, &tokens)
        .into_iter()
        .chain(hd_syntax::function_names(text, &tokens))
        .collect()
}

/// Whether an identifier of `text` is one of `names`.
fn names_any(text: &str, names: &HashSet<String>) -> bool {
    let lexed = hd_syntax::lex(text.as_bytes());
    let tokens = &lexed.tokens;
    (0..tokens.len()).any(|i| {
        tokens.kind[i] == hd_syntax::TokenKind::Ident
            && text
                .get(tokens.start[i] as usize..tokens.end[i] as usize)
                .is_some_and(|w| names.contains(w))
    })
}

/// The nearest module above module `m`, whose `pub use` lines decide
/// whether `m` is visible (`module.vis.parent`, `module.vis.parent.root`): a
/// walk that reads `m` reads it too. A directory without `mod.hd` is
/// passed over. Cost: O(depth) path lookups.
fn module_above(table: &ModuleTable, m: usize) -> Option<ModuleId> {
    let mut path = table.modules[m].path.as_str();
    while let Some((parent, _)) = path.rsplit_once('.') {
        if let Some(id) = table.module(parent) {
            return Some(id);
        }
        path = parent;
    }
    None
}

/// The module texts of a REPL input's build: the modules the input
/// reaches from its own module, through its uses and its session's
/// (`cli.repl.package.lib`, `cli.repl.uses.other`), and from `std.rt.entry`,
/// which the compiler roots after an entry, and each module of
/// another package's unit it reaches. Every other text is empty and
/// never read, so a root-package unit the input reaches holds only its
/// reached modules for the run ([`Run::builds_module`]): an implementation
/// in a module that no reached module uses is not in the session, as one
/// in a unit outside the input's closure is not. Each reached module's
/// ancestors are read too, whose `pub use` lines decide its visibility.
/// Also each reached module's skim, which the walk computes anyway.
/// `None` when the run
/// builds no input of `repl`.
#[inline(never)]
fn repl_texts<'a>(
    table: &ModuleTable,
    session: Option<&Session>,
    repl: &ReplInputs,
    texts: &Texts<'a>,
    files: &skims::FileSkims<'_>,
) -> Option<ModuleTexts<'a>> {
    let start = repl.input?;
    let n = table.modules.len();
    let mut skims: Vec<Option<SkimOut>> = (0..n).map(|_| None).collect();
    let mut stack = vec![start];
    // The compiler roots `std.rt.entry` and the runtime after an entry, a
    // REPL input's too (`RT_SOURCE`).
    stack.extend(rt_roots(table, false, false).map(ModuleId::idx));
    // Fixed implicit providers, closed through their real uses below.
    stack.extend(language_modules(table));
    while let Some(m) = stack.pop() {
        if skims[m].is_some() {
            continue;
        }
        let file = files.get(table, m, || Arc::clone(&texts[m]));
        let mut uses = session_uses(table, repl, m);
        // A retained binding needs its type's impls even if the import
        // that introduced the type is outside this input's name closure.
        // cost: one lookup per reached input, one edge per provider.
        if let Some(entries) = repl.numbers[m].and_then(|n| session?.inputs.get(&n)) {
            uses.extend(entries.providers.iter().cloned());
        }
        let s = skim_module(table, m, file, uses);
        for u in &s.uses {
            if let Some(id) = table.module_of_use(u) {
                stack.push(id.idx());
            }
        }
        // The walk follows every module a use names, `pub use` lines
        // included, so it reaches every module the reached ones depend on:
        // each unit it reaches is whole, as in a full build.
        skims[m] = Some(s);
        // And the nearest module above it, whose `pub use` lines decide
        // whether it is visible: so every ancestor's text is read.
        stack.extend(module_above(table, m).map(ModuleId::idx));
    }
    let reached = Some(skims.iter().map(Option::is_some).collect());
    Some(ModuleTexts {
        texts: texts.clone(),
        skims,
        reached,
    })
}

/// The module texts of a run, each read on first use. A REPL input reads
/// those it reaches; std's import index reads the rest of std.
struct ModuleTexts<'a> {
    texts: Texts<'a>,
    /// The skims computed while reading, by module.
    skims: Vec<Option<SkimOut>>,
    /// Per module, whether it was read; `None` when every module was.
    reached: Option<Vec<bool>>,
}

/// The modules REPL input `m` uses for its session scope: `src/lib.hd`,
/// when its session holds it, and the input just before it. None for any
/// other module.
fn session_uses(table: &ModuleTable, repl: &ReplInputs, m: usize) -> Vec<String> {
    let Some(number) = repl.numbers[m] else {
        return Vec::new();
    };
    let at = repl.sorted.partition_point(|(k, _)| *k < number);
    let last = at.checked_sub(1).map(|i| repl.sorted[i].1);
    repl.lib
        .filter(|_| repl.with_lib[m])
        .into_iter()
        .chain(last)
        .map(|k| table.modules[k].path.clone())
        .collect()
}

/// A claimed miss the task still owes a put: dropping it abandons the
/// claim, a no-op once the entry is put ([`Run::lookup_owed`]).
/// `GraphParts::claimed` holds one handed on to the graph part tasks.
#[must_use = "dropping the guard at once ends the claim before the put"]
struct Owed<'s> {
    store: &'s dyn CacheStore,
    kind: EntryKind,
    key: Hash128,
}

impl Drop for Owed<'_> {
    fn drop(&mut self) {
        self.store.abandon(self.kind, &self.key);
    }
}

struct Run<'a> {
    /// The attached analysis consumer, when a lint run asked for one.
    lint: Option<analysis::Lint<'a>>,
    host: &'a Host<'a>,
    package: String,
    /// Whether the root package is a single-file program
    /// ([`Packages::single_file`]).
    single_file: bool,
    goal: Goal,
    /// Resolve package interfaces only, for native release consent.
    metadata_only: bool,
    /// The host capability traits of the run's runtime profile, by item
    /// path ([`Packages::profile`]).
    profile: Vec<DefId>,
    /// Those of them that the runner binds for an integration test case: all
    /// but the packages' own.
    test_traits: Vec<DefId>,
    bound_rows: unit_stage::BoundRows,
    host_packages: Vec<HostPackage>,
    /// Each trait that a `[host]` table lists, built once from
    /// `host_packages` ([`declared_hosts`]).
    host_index: HashMap<(u16, String), usize>,
    host_contract_key: Option<Hash128>,
    table: ModuleTable,
    /// The run's module trie nodes mapped to project rows. Never cast between
    /// `PathId` and `ModuleId`: the tables have unrelated insertion orders.
    module_nodes: HashMap<PathId, ModuleId>,
    texts: Texts<'a>,
    span_indexes: Vec<OnceLock<hd_iface::anchor::SpanIndex>>,
    pool: Arc<InternPool>,
    paths: Arc<PathTable>,
    /// The compiler-known std items, resolved once for the run.
    known: Arc<hd_iface::KnownItems>,
    syms: Arc<ShardedInterner>,
    /// Per unit: its impl table and `arg_impls` section, built once per
    /// run from its interface on first use.
    unit_impls: Vec<OnceLock<Option<Arc<UnitImpls>>>>,
    toolchain: Hash128,
    package_key: Hash128,
    root_settings: Hash128,
    check_package: Hash128,
    host_reads: HostReads,
    pipeline: Hash128,
    /// The pipeline: its body passes, which collection applies, and the
    /// flags and knobs of its instance and link passes.
    planner: &'static hd_opt::passes::Pipeline,
    features: HostTargets<WasmFeatures>,
    /// Every gate input of the build, read by step
    /// ([`hd_opt::steps::Gates`]); its key is in every owned body's and
    /// unit's key.
    gates: hd_opt::steps::Gates,
    /// The ported optimizer's instances, when `HD_SELFHOST` names it.
    opt: opt_stage::Instances,
    /// The build profile emitted code follows ([`Packages::build_profile`]).
    build_profile: BuildProfile,
    /// Whether a checked build links the report's hooks ([`Packages::report`]).
    checked_report: bool,
    /// Whether validated cache hits are audited again in this build.
    cache_verification: CacheVerification,
    /// Checked-body verification policy captured for this run.
    verify_tir: bool,
    /// The release summaries of the bodies the passes ran over
    /// (`own.rs`); `None` in a dev build, which computes none.
    summaries: Option<Box<own::Summaries>>,
    /// Each type's `canon` digest, for the instance store keys
    /// (`own::Run::instance_owned_key`): a type shared by many instances'
    /// arguments is digested once per run.
    own_canons: Mutex<hd_mono::layout::CanonMemo>,
    /// The root package's per-body fuel, when a test sets it
    /// ([`Packages::body_fuel`]).
    body_fuel: Option<u64>,
    /// Per package, in the table's order: whether it is fetched, so not
    /// the user's own code (`module.dbg.own-code`).
    fetched: Vec<bool>,
    /// Each module's text skim, std's from the toolchain's `depfiles` entry.
    files: skims::FileSkims<'a>,
    /// Module checks, unit fingerprints and headers in one source-set record.
    rows: rows::Rows<'a>,
    /// Per unit: its closure digests ([`Run::digest`]), set once.
    digests: Vec<OnceLock<Option<Arc<Digest>>>>,
    /// Per unit: what a check of one of its modules reads of the units
    /// ([`Run::check_reads`]), set once.
    check_reads: Vec<OnceLock<Option<Hash128>>>,
    /// Per unit: what a check reads of its interface by naming it
    /// ([`Run::named_reads`]), set once.
    named_reads: Vec<OnceLock<Option<Hash128>>>,
    /// One completed skim per module, supplied by `module_graph`.
    skim: Vec<SkimOut>,
    parse: Vec<OnceLock<Parse>>,
    /// The module graph and its units, built before the run
    /// ([`module_graph`]).
    graph: ModuleGraph,
    contexts: contexts::Contexts,
    metadata_contexts: contexts::MetadataContexts,
    iface: Vec<OnceLock<Option<Arc<UnitIface>>>>,
    /// Per unit: what its uses report, found by the interface build this
    /// run, taken by its `HeaderCheck` (#2626), so a cold build builds
    /// each module scope once.
    use_found: Vec<Mutex<Option<DiagBuf>>>,
    /// Per module: what the ported check stage gave of it and of those it is
    /// checked with, whose first it is ([`Run::ported_bodies`]).
    ported: Vec<OnceLock<Result<Vec<Ported>, NotImplemented>>>,
    /// Per module: what its text is known by to the stages ([`Run::file_key`]).
    file_keys: Vec<OnceLock<String>>,
    /// Per unit: its modules that one job checks ([`Run::checked_together`]).
    together: Vec<OnceLock<Vec<ModuleId>>>,
    /// The first body found to hold poison when no error was reported yet
    /// ([`Run::settle_poison`]).
    unexplained_poison: Mutex<Option<String>>,
    /// Per module, a form of its bodies that the checker does not support,
    /// until every error is known ([`Run::settle_unsupported`]).
    unsupported: Mutex<std::collections::BTreeMap<usize, NotImplemented>>,
    /// With [`Packages::resolve_trace`], each built unit's trace, and a
    /// front stage that builds no unit.
    resolve_traces: Option<(Mutex<Vec<ResolveTrace>>, selfhost::Session)>,
    /// Per module, the member steps of the tuple templates that it declares
    /// ([`Self::tuple_plan`]), made when a proof first goes through one.
    template_plans: Vec<OnceLock<Plans>>,
    /// Per unit: the templates outside std that its interface holds, as
    /// (declaring module path, trait), found on first use; the trait is
    /// `None` for a tuple template.
    unit_templates: Vec<OnceLock<Vec<UnitTemplate>>>,
    body: Vec<OnceLock<Option<BodyOut>>>,
    check: Vec<OnceLock<Option<CheckOut>>>,
    /// Per module, in a test run: the checked `tests:` blocks (a miss).
    tests: Vec<OnceLock<TestsOut>>,
    /// Per module, in a test run: the registrations its check entry holds.
    regs: Vec<OnceLock<Vec<crate::check::tests::TestReg>>>,
    /// Each module's references to `dbg` (`module.dbg.release`).
    dbg_refs: Vec<OnceLock<Vec<crate::check::DbgRef>>>,
    /// Per unit: `InitOrder`'s runs, one list per module cycle of the
    /// unit whose statements sit in several modules.
    init_runs: Vec<OnceLock<Vec<Vec<InitRun>>>>,
    /// The price a test program's chunks are cut at, when it may split
    /// ([`Packages::test_chunks`]).
    test_chunks: Option<ChunkPrice>,
    map_instructions: bool,
    /// The session this run links one more module of ([`Packages::session`]).
    session: Option<&'a Session>,
    /// The interfaces an earlier build left in [`Packages::reuse`], which
    /// this run takes where their keys still hold.
    reused: Option<&'a Reused>,
    /// What this run leaves in an empty [`Packages::reuse`], by `reads_key`.
    reusing: Option<Mutex<HashMap<Hash128, ReusedIface>>>,
    /// The item records the reused interfaces had decoded before this run
    /// took them, which its counters leave out.
    reused_records: Mutex<(usize, usize)>,
    /// The REPL input modules of the root package.
    repl_inputs: ReplInputs,
    /// For a REPL input's build, per module: whether the run read it, as
    /// the input reaches it ([`repl_texts`]); `None` for every other run,
    /// which reads them all.
    reached: Option<Vec<bool>>,
    /// The files a check is narrowed to ([`Packages::check_roots`]).
    check_roots: Option<Vec<String>>,
    check_output: CheckOutput,
    /// [`Packages::query`].
    query: Option<ide::Query>,
    /// Only a references query allocates per-module resolution records.
    written: Vec<OnceLock<Vec<ide::ResolvedUse>>>,
    /// For a query of what names refer to, per module: what the check of
    /// a queried one told of the names in it.
    told: Vec<OnceLock<ide::Told>>,
    /// Per REPL input: its input interface's top-level bindings, read from
    /// its `check` entry (`cli.repl.declarations.bindings`).
    input_bindings: Vec<OnceLock<Vec<InputBinding>>>,
    /// Per module: the bindings only their statement stores, read from
    /// its init summary once ([`Run::module_constants`]), with a digest
    /// of the set that a fold's recorded reads compare across builds.
    constants: Vec<OnceLock<(HashSet<DefId>, Hash128)>>,
    report: Mutex<PipelineReport>,
    own_text: Mutex<std::collections::BTreeMap<String, OwnText>>,
    /// The checks a test armed on the thread that started this run,
    /// which every thread of the run reads (`own::test_hooks`).
    #[cfg(feature = "testing")]
    armed: std::sync::Arc<own::test_hooks::Armed>,
    /// The run's tables that start empty and fill as its tasks run, on
    /// the heap: `Run` derefs to them, as rustc's `TyCtxt` derefs to its
    /// `GlobalCtxt`. A `Run` is built once in a frame of the caller's
    /// thread, and every field it holds inline sits in that frame two or
    /// three times over (#2423).
    caches: Box<RunCaches>,
}

/// The fields of a [`Run`] that start empty: its memo tables, its
/// once-set results and its counters, built by `Default` on the heap.
#[derive(Default)]
struct RunCaches {
    host_selectors: OnceLock<HashMap<DefId, Vec<String>>>,
    /// Which unit declares what (`docs/compiler/type-checking.md` (trait solver) §3.2), built on first use.
    owners: OnceLock<OwnerMap>,
    /// Checked-body pass-through result facts, independent of summary order.
    own_return_shapes: Mutex<HashMap<DefId, Arc<OnceLock<Option<u8>>>>>,
    /// Each generic instance's body after the passes
    /// (`ProgramEnv::instance_body`), owned once by the bottom-up walk
    /// (`own::Run::owned_bottom_up`); `None` where the passes refused it.
    instances: Mutex<HashMap<own::Node, Option<Arc<Body>>>>,
    /// For the `own` view, the sub-bodies of the generic local functions an
    /// instance is the code of.
    lifted: Mutex<HashMap<own::Node, Vec<u32>>>,
    /// The roots only the entry calls (`Env::entry_root`): `main`, or the
    /// test cases. Collection sets them before it asks for a body.
    entry_roots: OnceLock<hd_base::HashSet<DefId>>,
    /// Whether each instance argument only names toolchain declarations.
    std_arguments: Mutex<HashMap<Ty, bool>>,
    language_metadata: OnceLock<Option<contexts::Metadata>>,
    iface_index: IfaceIndex,
    /// The package's `graph` entry this run fills on a miss.
    graph_parts: OnceLock<GraphParts>,
    program: OnceLock<Box<ProgramTables>>,
    collect: OnceLock<Box<CollectOut>>,
    fixture_notes: OnceLock<Vec<String>>,
    fixture_layouts: OnceLock<Vec<FixtureLayout>>,
    fixture_modules: OnceLock<HashSet<String>>,
    wasm: OnceLock<Vec<u8>>,
    /// A split test program: each chunk's collection, its number of
    /// running cases, and its program ([`Output::chunks`]).
    chunk_collects: OnceLock<Vec<CollectOut>>,
    chunk_cases: OnceLock<Vec<u32>>,
    chunk_wasm: OnceLock<Vec<Vec<u8>>>,
    instruction_origins: OnceLock<Vec<FunctionOrigins>>,
    /// What this run's module adds to that session ([`Output::session_added`]).
    session_added: OnceLock<Session>,
    /// The entries of each REPL input this run builds, by number, as it
    /// reads or writes them, for [`Session::inputs`].
    input_entries: Mutex<BTreeMap<u32, InputEntries>>,
    /// Per unit: whether it is an earlier REPL input's, read from the
    /// session ([`Run::read_kept`]), so it has no task.
    kept: OnceLock<Vec<bool>>,
    /// Per module: whether the run checks its bodies
    /// ([`TaskKind::ModulePrep`]), set with the run's tasks.
    prepared: OnceLock<Vec<bool>>,
    /// `src/lib.hd`'s scope, kinds and items, lowered once for the REPL
    /// inputs' session scopes (`cli.repl.package.lib`).
    lib_scope: OnceLock<Option<LibScope>>,
    /// For a completion query, the members of the probed receiver's type
    /// and the queried module's bindings, from its fresh check.
    probed: OnceLock<Vec<crate::check::comparison::Member>>,
    bindings: OnceLock<Vec<crate::check::comparison::Binding>>,
    /// For a narrowed check, once the skims are in: per module whether a
    /// check root reaches it, and the units of those modules' closures
    /// ([`Run::builds`], [`Run::builds_module`]).
    check_scope: OnceLock<Option<(Vec<bool>, Vec<bool>)>>,
    /// Real-use closure of the fixed implicit language providers, once per run.
    language_units: OnceLock<Vec<UnitId>>,
    language_context: OnceLock<contexts::UnitSet>,
    language_key: OnceLock<Option<Hash128>>,
    /// Std's import index as the store holds it, once the front stage asked.
    index_entry: OnceLock<Option<hd_iface::iface::ImportIndex>>,
    /// The job that builds it when neither the store nor an earlier run
    /// did.
    index_job: IndexJob,
    /// For a REPL input's build, per unit: whether the input's closure or
    /// the runtime's holds it ([`Run::builds`]); `None` for every other
    /// run.
    repl_scope: OnceLock<Option<Vec<bool>>>,
    diags: Mutex<DiagBuf>,
    source_error_reported: OnceLock<()>,
    counters: Mutex<Box<Counters>>,
    tir_text: Mutex<std::collections::BTreeMap<String, String>>,
    /// The items emitted glue calls by name ([`Run::glue_items`]).
    glue_items: OnceLock<hd_base::HashSet<DefId>>,
}

impl std::ops::Deref for Run<'_> {
    type Target = RunCaches;

    fn deref(&self) -> &RunCaches {
        &self.caches
    }
}

impl std::ops::DerefMut for Run<'_> {
    fn deref_mut(&mut self) -> &mut RunCaches {
        &mut self.caches
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub use host_declarations::HostPackage;

/// The traits that the packages' `[host]` tables list, by package and path,
/// each with the place of its package in `packages`. Cost: one pass over every
/// package's entries, once per run.
fn declared_hosts(packages: &[HostPackage]) -> HashMap<(u16, String), usize> {
    let mut declared = HashMap::default();
    for (at, p) in packages.iter().enumerate() {
        let listed = p.declarations.iter();
        for path in listed.flat_map(hd_project::HostDeclarations::trait_paths) {
            declared.entry((p.package, path.to_owned())).or_insert(at);
        }
    }
    declared
}

/// Package provider inputs of a module check (#3348). Boundary checks
/// read the providers declared in that module. A C boundary can also
/// look up a returned handle's entry symbol across modules. Entry checks
/// read the profile's trait names, independent of provider kind.
/// Ordinary calls, imports and requirement rows read interfaces only.
#[derive(Default)]
struct HostReads {
    boundaries: HashMap<ModuleId, Hash128>,
    entry: Option<Hash128>,
}

/// A package the root package reaches through its requirements (§4.7).
pub struct Dependency<'a> {
    /// Its manifest name; its module paths start with its identifier form,
    /// unless an earlier package holds it (`ModuleTable::roots`).
    pub name: String,
    /// What tells it from another package of the same name
    /// (`module.dep.identity`): a fetched version's host path and
    /// compatibility line, or a local package's canonical directory. It
    /// keys the package's cached outputs.
    pub identity: String,
    /// Its files, package-relative; only its library is built.
    pub sources: &'a dyn SourceSet,
    /// Its own requirements, as in [`Packages::requires`].
    pub requires: Vec<(String, u16)>,
    /// Whether it is a package fetched for a version requirement. Every
    /// other dependency is the user's own code, which a release build
    /// holds to `module.dbg.release` (`module.dbg.own-code`).
    pub fetched: bool,
}

/// Rechecking an artifact whose key and dependency validation succeeded.
/// Fresh work keeps its ordinary verification policy in either mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheVerification {
    /// Recheck eligible hits whenever ownership verification is enabled,
    /// in checked builds too: the `hd` command's policy.
    #[default]
    Always,
    /// Trust validated hits, in checked builds too: the conformance
    /// harness outside its determinism quarter (#3130, amended by the
    /// owner on 2026-12-22). A checked build still verifies its fresh
    /// work and audits its counts at run time.
    TrustValidated,
}

pub use hd_wasm::WasmFeatures;

/// The three outcomes of engine selection (cli.host.package.native-cli-choice).
/// The CLI supplies engines for execution and their features for codegen.
/// Both make the same choice from the root interfaces alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostTargets<T> {
    /// No package host roots.
    pub default: T,
    /// Every package root has a C binding.
    pub native: T,
    /// At least one package root needs an external provider.
    pub external: T,
}

impl<T: Copy> HostTargets<T> {
    /// A fixed target, independent of the host declarations.
    #[must_use]
    pub const fn fixed(target: T) -> Self {
        Self {
            default: target,
            native: target,
            external: target,
        }
    }

    /// One pass over root C bindings, stopping at the first missing one.
    #[must_use]
    pub fn for_module(self, bindings: impl IntoIterator<Item = bool>) -> T {
        let mut selected = self.default;
        for bound in bindings {
            if !bound {
                return self.external;
            }
            selected = self.native;
        }
        selected
    }
}

impl HostTargets<WasmFeatures> {
    /// Link lookup precedes collection. Hash the possible feature sets
    /// alongside the existing module and host declaration keys. The unit
    /// cache sees only the selected set. Frontend keys see neither.
    fn key(self, pipeline: Hash128) -> Hash128 {
        let mut key = hd_base::StableHasher::new("wasm-target-features");
        key.hash(pipeline);
        self.hash_into(&mut key);
        key.finish()
    }

    pub(crate) fn hash_into(self, key: &mut hd_base::StableHasher) {
        for features in [self.default, self.native, self.external] {
            key.u8(features.bits());
        }
    }
}

/// What a check caller needs from freshly checked modules. Programs
/// always keep their entries for collection and linking.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CheckOutput {
    Diagnostics,
    /// Include the entries that back lazy instruction positions.
    #[default]
    DiagnosticsAndPositions,
}

/// The packages around a build's root package.
#[derive(Default)]
pub struct Packages<'a> {
    /// The Wasm target the build is for (`types.usize.targets`):
    /// the width of `usize` and of an address. The
    /// run's type pool carries it to every stage, and its name is in the
    /// toolchain key. The default is Wasm32.
    pub wasm_target: WasmTarget,
    /// Source/manifest host declaration metadata, with no authority implied.
    pub host_packages: Vec<HostPackage>,
    /// Complete package source trees used only to resolve `[host]` trait
    /// paths. A test program may otherwise contain only the modules its
    /// entry reaches.
    pub host_declaration_sources: Vec<&'a dyn SourceSet>,
    /// Expose checked root entry rows for manifest validation. This
    /// off-band metadata does not change modules or their cache keys.
    pub entry_capabilities: bool,
    /// Expose the C table of each root-package host trait bound to a C
    /// provider, from its checked signatures (`Output::c_tables`), for the
    /// header `hd build` writes (`cli.host.c.header`). A check that asks
    /// for them takes no stored package result; an artifact build's caller
    /// key still applies, since the header outlives the run.
    pub c_tables: bool,
    /// Development tooling: emit instruction origins without changing module bytes.
    /// Mapped builds bypass the linked-byte cache; checked bodies may still be cached.
    pub instruction_origins: bool,
    /// The price a `Goal::Tests` build splits its cases into chunks at
    /// ([`Output::chunks`], `docs/compiler/engines-and-test-runner.md`
    /// §19.1), or `None` for one program: set by a caller that runs each
    /// case in its chunk's program, as [`ChunkPrice::MEASURED`].
    pub test_chunks: Option<ChunkPrice>,
    /// Development tooling: a file of a root std that no other module uses. It
    /// stays out of the toolchain key, so builds that differ only in this file
    /// share what they check of the rest of std. Its own entries key on its text.
    pub std_leaf: Option<&'a str>,
    /// The root's requirements: each dependency key, as `hd.toml` spells
    /// it (source writes it after `dep.` with each `-` as `_`), and its
    /// package index: 0 is the root, `i + 1` is `deps[i]`.
    pub requires: Vec<(String, u16)>,
    pub deps: Vec<Dependency<'a>>,
    /// The root's executable entry modules, by their path below its source
    /// root (`cli.exe.entry-program`).
    pub entries: Vec<String>,
    /// The root's dev dependencies, as `requires` (`module.test.dev-dependency`).
    pub dev_requires: Vec<(String, u16)>,
    /// The host capability traits of the selected runtime profile, by item
    /// path (`app.Vault`), whose signatures are boundaries
    /// (`module.profile.definition`, `module.boundary.direction`); `None`
    /// selects the default profile, whose traits the host ABI table lists
    /// (`module.profile.default`).
    pub profile: Option<Vec<String>>,
    /// Whether the root package is a single-file program, whose
    /// declarations print under the file's stem instead of the package
    /// name (`trait.typeid.name.single-file`).
    pub single_file: bool,
    /// The build profile of a `Goal::Program` (`cli.profile.default`,
    /// `cli.profile.release`), and of a `Goal::Fixture`, whose views may
    /// show a release build. Every other goal is checked: a test run
    /// keeps the test profile (`cli.profile.test`, `cli.profile.test.release`).
    pub build_profile: BuildProfile,
    /// The engine the build is tuned for (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5). With
    /// `level` it selects the pipeline (`hd_opt::passes::pipeline`) and the
    /// code generation, whose content, not the target's
    /// name, is part of every code key. The default is the default engine's
    /// target, `V8` (Node).
    pub target: EngineTarget,
    /// Instruction sets by host binding. Omission uses the fixed target.
    pub features: Option<HostTargets<WasmFeatures>>,
    /// Whether the optimized pipeline runs instead of the dev one
    /// (`cli.profile.pipeline.one`). `--release` selects it for a program,
    /// and `hd test --release` for a test run, whose build profile stays
    /// checked.
    pub level: OptLevel,
    /// The pipeline, when not `target` and `level`'s
    /// ([`hd_opt::passes::pipeline`]): a test's one-flag pipeline.
    pub pipeline: Option<&'static hd_opt::passes::Pipeline>,
    /// Whether the output holds each root-package module's scope
    /// ([`Output::scopes`]), which `hd doc` resolves its links in.
    pub doc_scopes: bool,
    /// Whether the output holds the resolver's inputs and views of each
    /// unit whose interface the run builds ([`Output::resolve_traces`]),
    /// which the self-host harness gives to another build of it (#3384).
    pub resolve_trace: bool,
    /// Outputs requested for [`Goal::Analyze`] and [`Goal::CheckTests`].
    pub check_output: CheckOutput,
    /// For `Goal::Analyze` and `Goal::CheckTests`: the files whose modules
    /// are checked, with every module they use, deeply, and the units of
    /// those modules' closures (`hd check FILE`, `crates/hd_command/DESIGN.md`
    /// §7.2). `None` checks the whole package.
    pub check_roots: Option<Vec<String>>,
    /// A source position whose name the run resolves for an editor
    /// ([`Output::reference`], `ide.rs`). Its module reads its whole
    /// `check` entry instead of the compact row a warm check takes.
    pub query: Option<ide::Query>,
    /// Cached source/check entries and the linking ABI of earlier REPL
    /// inputs: the build links as one more module of that session.
    pub session: Option<&'a Session>,
    /// The unit interfaces an earlier build of the caller decoded or
    /// built ([`Reuse`]); an empty one is filled by this build.
    pub reuse: Option<&'a Reuse>,
    /// Where [`result_key`] leaves its table for this build, which takes
    /// it instead of discovering again: the caller passes one only to a
    /// result key and a build over the same sources and packages.
    pub discovered: Option<&'a Discovered>,
    /// For a `Goal::ReplInput { input }` with a session: build every input
    /// from this number to `input` as one module, for a rebuild that holds
    /// many inputs in one instance (`docs/compiler/live-execution.md`
    /// §5.4). The sources hold each one's `repl#K` file. Input `K`'s top
    /// level runs from the exports `hd.init.K` and `hd.poll.K`. A session's
    /// next input passes its own number: the inputs before it are read
    /// from the session ([`Session::inputs`]), so a build's work does not
    /// grow with the session (#2841). `None` builds `input` alone, whose
    /// exports are `hd.init` and `hd.poll`.
    pub inputs_from: Option<u32>,
    /// For a joined REPL build ([`Packages::inputs_from`]): the inputs that
    /// ran but did not end with status 0. Each is built and runs again
    /// when the host replays the session, so its changes to earlier values
    /// stay (`cli.repl.panic.mutations`), but no later input sees what it
    /// declares (`cli.repl.panic.binding`, `cli.repl.panic.declarations`),
    /// and its implementations are not checked against later ones.
    pub failed_inputs: &'a [u32],
    /// A test-only hook: the fuel of each body of the root package's
    /// modules, and of each of their items' header goals, smaller than
    /// `Fuel::BODY_DEFAULT`, so a small program reaches `item-too-complex`
    /// (`fn.limit.complexity.error`) fast. It is part of those modules'
    /// check keys and of their units' header-check keys. `None` keeps
    /// the default; every other package always does.
    pub body_fuel: Option<u64>,
    /// Enable allocation/count auditing for compiler conformance checks.
    /// Requires the default-enabled `checked-builds` crate feature.
    pub checked: bool,
    /// A checked build that also links the checked report's hooks
    /// (`std.rt.checked_report`: count sites, cycle and pair reports).
    /// Needs the `checked-report` feature; without it, or with this false,
    /// a build emits what a compiler without the feature emits (#2308).
    pub report: bool,
    /// Verify the ownership passes' output (`pkg.tir.owned.verify`)
    /// in a compiler built without debug assertions too, as debug and
    /// checked builds always do, so a release-built conformance run
    /// rejects a body a pass leaves broken. Requires the default-enabled
    /// `checked-builds` crate feature.
    pub verify_own: bool,
    /// Reverification of reused std owned bodies and emitted units.
    /// This policy changes no artifact key or fresh verification.
    pub cache_verification: CacheVerification,
    /// Verify checker-produced TIR in a compiler without debug assertions.
    /// Debug compilers and allocation/count-audit builds always verify it.
    /// Native clients set this for `HD_VERIFY`; the driver reads no environment.
    pub verify_tir: bool,
}

impl Packages<'_> {
    /// The pipeline this build runs.
    #[must_use]
    pub fn planner(&self) -> &'static hd_opt::passes::Pipeline {
        self.pipeline
            .unwrap_or_else(|| hd_opt::passes::pipeline(self.target, self.level))
    }

    /// A native build and a run of that build name the same artifact
    /// whenever no package provider can change the selected engine.
    fn wasm_features(&self) -> HostTargets<WasmFeatures> {
        let Some(mut targets) = self.features else {
            return HostTargets::fixed(WasmFeatures::for_target(self.target));
        };
        let mut native = false;
        let mut external = false;
        for entry in self
            .host_packages
            .iter()
            .filter_map(|p| p.declarations.as_ref())
            .flat_map(|d| d.providers.iter().flatten())
        {
            if entry.binds_c() {
                native = true;
            } else {
                external = true;
            }
        }
        if !native {
            targets.native = targets.default;
        }
        if !external {
            targets.external = targets.default;
        }
        targets
    }
}

/// What the modules a session built so far hold, for the build of its next
/// module ([`Packages::session`]), such as the inputs before a REPL input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// Each REPL input's entries, by number. The build of a later input
    /// reads an earlier input here instead of computing its keys over the
    /// inputs before it and reading the store, so it does not redo the
    /// session's earlier inputs (docs/compiler/live-execution.md).
    inputs: BTreeMap<u32, InputEntries>,
    /// Each name an input brings into the session scope, with the numbers
    /// of the inputs that bring it in, ascending: the session's name
    /// table, which a later input's build resolves its identifiers in
    /// ([`Session::reach`]) instead of nesting every earlier input's scope.
    names: BTreeMap<String, Vec<u32>>,
    /// The inputs that declare an implementation, which a later input
    /// reaches without naming it (method calls, operators, coherence).
    impls: BTreeSet<u32>,
    /// Private linking ABI for initialized REPL modules; absent in what a
    /// build adds without linking.
    linked: Option<hd_wasm::Session>,
}

/// The unit interfaces one build leaves for the caller's later builds
/// over the same store, such as the check and program builds of one
/// conformance case (#1423). The first build given an empty `Reuse` fills
/// it with its interners and each interface it read or built. A later
/// build adopts those interners and takes a unit's interface whenever
/// its `iface` key and the deep hashes of the units it names are
/// unchanged, so it neither reads nor decodes the entry again. Later
/// builds only read it.
///
/// Cost: one map insert and a copy of the encoded interface and header
/// per unit in the filling build. Later builds share the interface bytes
/// for publication and replay findings under the full header key. A reading build
/// pays a key and a map probe per unit, in place of the entry read, its
/// checksum and the decode. Its counters count no `iface` or `reads`
/// lookup for a reused unit.
#[derive(Default)]
pub struct Reuse {
    snapshot: OnceLock<Reused>,
    allow_package_result: bool,
}

impl Reuse {
    /// A CLI check only needs the stored package result on a hit. Leave
    /// the snapshot empty until a member actually needs a build. Callers
    /// that require a full Output keep the default behavior.
    #[must_use]
    pub fn for_checks() -> Self {
        Self {
            allow_package_result: true,
            ..Self::default()
        }
    }

    /// Give a workspace member a private slot for its library → test pair.
    /// The first member fills the shared snapshot directly. Later members
    /// share its interners and interfaces, retaining only their own root
    /// additions until the second role finishes.
    #[must_use]
    pub fn for_member(&self) -> Option<Self> {
        let seed = self.snapshot.get()?;
        Some(Self {
            snapshot: OnceLock::from(Reused {
                pool: Arc::clone(&seed.pool),
                paths: Arc::clone(&seed.paths),
                syms: Arc::clone(&seed.syms),
                known: Arc::clone(&seed.known),
                ifaces: Arc::clone(&seed.ifaces),
                member: Some(OnceLock::new()),
            }),
            allow_package_result: self.allow_package_result,
        })
    }

    /// Whether a run with this reuse may take a stored package result.
    pub(crate) fn allows_package_result(&self) -> bool {
        self.allow_package_result
    }
}

/// A table [`result_key`] discovered and stamped, with the texts the
/// stamps were read from, so the build keys each file by the text it
/// reads ([`Packages::discovered`]).
#[derive(Default)]
pub struct Discovered(Mutex<Option<Stamped>>);

/// A stamped table and, per module, its text if the stamping read it.
type Stamped = (ModuleTable, Vec<Option<Arc<str>>>);

/// What [`Reuse`] holds: the filling build's interners, which the reused
/// interfaces' items name, and the interfaces by their unit's `reads_key`.
struct Reused {
    pool: Arc<InternPool>,
    paths: Arc<PathTable>,
    syms: Arc<ShardedInterner>,
    known: Arc<hd_iface::KnownItems>,
    ifaces: Arc<HashMap<Hash128, ReusedIface>>,
    member: Option<OnceLock<HashMap<Hash128, ReusedIface>>>,
}

impl Reused {
    fn get(&self, key: &Hash128) -> Option<&ReusedIface> {
        self.member
            .as_ref()
            .and_then(OnceLock::get)
            .and_then(|local| local.get(key))
            .or_else(|| self.ifaces.get(key))
    }
}

/// One reused interface, with what decides whether a later build may take
/// it: the reads its key was computed over, the key, and the deep hash of
/// each unit it names. Its header findings re-emit against the reading
/// build's files, as on a cache hit.
struct ReusedIface {
    reads: Vec<(String, bool)>,
    key: Hash128,
    iface: Arc<UnitIface>,
    encoded: Arc<[u8]>,
    /// What its uses reported, which has a stricter key than the interface
    /// (in particular, body-only uses can change).
    header: Option<(Hash128, Vec<u8>)>,
    diags: IfaceDiags,
    mentions: Vec<(String, Hash128)>,
}

/// A validated cache payload that retains the store's backing allocation.
#[derive(Clone, Debug)]
struct CacheSection {
    bytes: Arc<[u8]>,
    range: std::ops::Range<usize>,
}

impl std::ops::Deref for CacheSection {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
    }
}

impl AsRef<[u8]> for CacheSection {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

/// Validate the framing once, then retain ranges instead of copying payloads.
fn cache_sections(
    bytes: &Arc<[u8]>,
    key: Hash128,
    toolchain: Hash128,
) -> Option<Vec<CacheSection>> {
    let (header, sections) = hd_cache::decode_entry(bytes).ok()?;
    if header.key != key || header.toolchain != toolchain || header.layout != LAYOUT {
        return None;
    }
    sections
        .into_iter()
        .map(|(_, payload)| {
            let start = payload.as_ptr().addr().checked_sub(bytes.as_ptr().addr())?;
            let end = start.checked_add(payload.len())?;
            bytes.get(start..end)?;
            Some(CacheSection {
                bytes: Arc::clone(bytes),
                range: start..end,
            })
        })
        .collect()
}

/// The sections of a REPL input's `iface`, header `graph` and `check`
/// entries, as its build read or wrote them ([`Session::inputs`]). An
/// input's entries never change in its session: its text, `src/lib.hd`
/// and the inputs before it are fixed until a rebuild starts a new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct InputEntries {
    /// The earlier inputs a build that reads this one needs too: those its
    /// interface mentions, those that declare its bindings' types, and,
    /// when it declares code or types a later build may instantiate or lay
    /// out, those its identifiers name. A binding's initializer is not
    /// among them: it ran in its own input's build.
    deps: Vec<u32>,
    /// A binding can outlive the input that imported its type. Retain
    /// the defining module for method lookup, without rerunning the initializer.
    providers: Vec<String>,
    /// Whether its session holds `src/lib.hd` (`cli.repl.package.lib`).
    lib: bool,
    /// The names it binds in the session's scope: what it declares and
    /// brings in with `use` (`hd_syntax::top_level_names`), which a
    /// completion offers ([`ide`]).
    scope: Vec<String>,
    iface: Option<Vec<Vec<u8>>>,
    /// The other units its interface names, with their deep hashes,
    /// which are fixed for the session too.
    mentions: Option<Vec<(String, Hash128)>>,
    header: Option<Vec<Vec<u8>>>,
    check: Option<Vec<Vec<u8>>>,
}

impl Session {
    /// Starts compilation of initialized base/extension REPL modules.
    #[must_use]
    pub fn linked() -> Session {
        Session {
            linked: Some(hd_wasm::Session::default()),
            ..Session::default()
        }
    }

    /// The session's entries without its linking ABI: what a build that
    /// checks the next input and links nothing reads, such as the REPL's
    /// completion ([`Packages::query`]).
    #[must_use]
    pub fn unlinked(&self) -> Session {
        Session {
            inputs: self.inputs.clone(),
            names: self.names.clone(),
            impls: self.impls.clone(),
            linked: None,
        }
    }

    /// Adds cached source/check entries from an input.
    pub fn add(&mut self, added: Session) {
        self.inputs.extend(added.inputs);
        for (name, numbers) in added.names {
            let at = self.names.entry(name).or_default();
            at.extend(numbers);
            at.sort_stable();
            at.dedup();
        }
        self.impls.extend(added.impls);
        if added.linked.is_some() {
            self.linked = added.linked;
        }
    }

    /// The earlier inputs the build of input `number`, of text `text`,
    /// reads: for each identifier of `text` the latest earlier input that
    /// brings that name into the session, each input that declares an
    /// implementation, and the inputs those need in turn
    /// ([`InputEntries::deps`]), none of them `failed`. Name lookup in the
    /// session scope takes the latest input that binds a name, so a scope
    /// over these inputs alone binds each name `text` names as the scope
    /// over every earlier input does. As `GHCi`'s interactive context
    /// (`GHC.Runtime.Context.InteractiveContext`, whose `ic_tythings` a
    /// statement is checked against), the session keeps a name table, and
    /// a build costs what its input names, not the session's length.
    /// Cost: one lexing of `text`, a lookup per identifier, and the
    /// closure's inputs and their `deps`.
    #[must_use]
    pub fn reach(&self, number: u32, text: &str, failed: &[u32]) -> BTreeSet<u32> {
        let failed: HashSet<u32> = failed.iter().copied().collect();
        let visible = |n: &u32| *n < number && !failed.contains(n);
        let mut stack: Vec<u32> = identifiers(text)
            .iter()
            .filter_map(|word| self.names.get(*word)?.iter().rev().copied().find(visible))
            .collect();
        stack.extend(self.impls.range(..number).copied().filter(visible));
        let mut reach = BTreeSet::new();
        while let Some(n) = stack.pop() {
            if reach.insert(n)
                && let Some(entries) = self.inputs.get(&n)
            {
                stack.extend(entries.deps.iter().copied().filter(visible));
            }
        }
        reach
    }
}

/// The root package's key: its name, and the traits of a runtime profile
/// other than the default one, whose boundary checks its entries hold.
fn root_package_key(package: &str, profile: Option<&[String]>) -> Hash128 {
    let base = hd_cache::package_key(package);
    let Some(traits) = profile else {
        return base;
    };
    let mut k = hd_base::StableHasher::new("pkg-profile");
    k.hash(base);
    for t in traits {
        k.str(t);
    }
    k.finish()
}

/// What a root decides of its dependencies' check entries: the traits of a
/// runtime profile other than the default one, and its host contract. Its name
/// decides nothing, so every program shares std's entries. Nor do the traits
/// of its own modules, below `root`, which no dependency can name.
fn root_settings_key(root: &str, profile: Option<&[String]>) -> Hash128 {
    let mut k = hd_base::StableHasher::new("root-settings");
    if let Some(traits) = profile {
        k.u64(1);
        for t in traits {
            let own = t.strip_prefix(root).is_some_and(|t| t.starts_with('.'));
            if !own {
                k.str(t);
            }
        }
    }
    k.finish()
}

/// One run with the caller's sources, store, executor and clock.
#[must_use]
pub fn build(host: &Host<'_>, package: &str, goal: &Goal) -> Output {
    build_packages(host, package, &Packages::default(), goal)
}

/// The property engine's module (`std.testing.engine`, [`Goal::Engine`]):
/// std alone, built once per toolchain, std and `level` and kept in
/// `host.store` under that key, so a later run reads it back. `hd` builds it
/// optimized; the playground's compiler makes dev builds alone. A failed
/// build is an error that names its diagnostics.
pub fn engine_wasm(host: &Host<'_>, level: OptLevel) -> Result<Arc<[u8]>, String> {
    // The property engine is a module of its own, which talks to the
    // program under test through the host, so it is Wasm32 for programs of
    // either target.
    let key = toolchain(
        WasmTarget::Wasm32,
        &format!("engine;std={:032x};{level:?}", host.std.hash.0),
    );
    if let Some(wasm) = host.store.get(EntryKind::Link, &key) {
        return Ok(wasm);
    }
    let packages = Packages {
        level,
        ..Packages::default()
    };
    let none = MemorySources::default();
    let alone = Host {
        sources: &none,
        ..*host
    };
    let out = build_packages(&alone, "engine", &packages, &Goal::Engine);
    let wasm = out.wasm.as_deref().ok_or_else(|| {
        format!(
            "the property engine did not build: {}",
            messages(&out).join("; ")
        )
    })?;
    host.store.put(EntryKind::Link, &key, wasm);
    Ok(Arc::from(wasm))
}

/// Reports a failed host-supplied std load without using incomplete metadata.
fn std_source_error(std: &StandardLibrary, diags: &mut DiagBuf) {
    let message = std.read_error().unwrap_or_else(|| {
        "std source could not be loaded; reinstall the release, or rebuild `hd_command` and repackage std".to_owned()
    });
    diags.error(
        Code::InvalidManifest,
        Span {
            file: FileId::NONE,
            lo: 0,
            hi: 0,
        },
        &message,
    );
}

/// `build`, for a root package with dependencies.
#[must_use]
pub fn build_packages(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
) -> Output {
    build_packages_inner(host, package, packages, goal, None, None).0
}

/// `build_packages`, with one optional post-verification analysis consumer.
// Only a lint client attaches a consumer; the web compiler has none.
#[cfg(feature = "analysis")]
#[must_use]
pub fn build_packages_with_analysis(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
    analysis: Option<&dyn analysis::AnalysisSink>,
) -> Output {
    build_packages_inner(host, package, packages, goal, analysis, None).0
}

type HostConsent<'a> = dyn Fn(&[String]) -> bool + 'a;

/// A C provider whose resolved public source paths the root grants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedCProvider {
    pub package: u16,
    pub trait_path: String,
    pub library: String,
}

/// Resolves the selected graph's interfaces without checking bodies or emitting.
/// `consent` is the caller's runtime consent preflight over the same selectors.
/// Existing interface records are reused by the subsequent check/build.
#[must_use]
pub fn granted_c_providers(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    consent: &HostConsent<'_>,
) -> (Output, Vec<GrantedCProvider>) {
    build_packages_inner(host, package, packages, &Goal::Analyze, None, Some(consent))
}

/// The packages a run lists: the root, its dependencies and std, last.
fn package_ins<'a>(
    host: &Host<'a>,
    package: &'a str,
    packages: &'a Packages<'_>,
    std: &'a dyn SourceSet,
) -> Vec<PackageIn<'a>> {
    let std_in = PackageIn {
        name: "std",
        identity: "std",
        sources: std,
        scope: Scope::All,
        requires: Vec::new(),
        entries: Vec::new(),
        dev_requires: Vec::new(),
    };
    if package == "std" {
        return vec![std_in];
    }
    std::iter::once(PackageIn {
        name: package,
        identity: package,
        sources: host.sources,
        scope: Scope::All,
        requires: packages.requires.clone(),
        entries: packages.entries.clone(),
        dev_requires: packages.dev_requires.clone(),
    })
    .chain(packages.deps.iter().map(|d| PackageIn {
        name: &d.name,
        identity: &d.identity,
        sources: d.sources,
        scope: Scope::Library,
        requires: d.requires.clone(),
        entries: Vec::new(),
        dev_requires: Vec::new(),
    }))
    .chain(std::iter::once(std_in))
    .collect()
}

/// The distinct identifiers of `text`: its identifier tokens, and each
/// `$name` its string pieces and format specs read (`lex.interp`), escaped
/// or not, so a few more than it names.
fn identifiers(text: &str) -> BTreeSet<&str> {
    use hd_syntax::TokenKind as T;
    let lexed = hd_syntax::lex(text.as_bytes());
    let tokens = &lexed.tokens;
    let mut out = BTreeSet::new();
    for i in 0..tokens.len() {
        let Some(piece) = text.get(tokens.start[i] as usize..tokens.end[i] as usize) else {
            continue;
        };
        let kind = tokens.kind[i];
        if matches!(kind, T::Ident) {
            out.insert(piece);
            continue;
        }
        // Only a string piece or a format spec reads names: its `$name`s.
        if !matches!(
            kind,
            T::String | T::StrHead | T::StrMid | T::StrTail | T::FormatSpec
        ) {
            continue;
        }
        for (at, _) in piece.match_indices('$') {
            let rest = &piece[at + 1..];
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            if end > 0 {
                out.insert(&rest[..end]);
            }
        }
    }
    out
}

/// A REPL session's source set as one input's build lists it: every file
/// but the inputs other than `input` and those it reaches.
struct SessionView<'a> {
    inner: &'a dyn SourceSet,
    input: u32,
    reach: BTreeSet<u32>,
}

impl SourceSet for SessionView<'_> {
    fn list(&self) -> Vec<SourceEntry> {
        let mut files = self.inner.list();
        files.retain(|e| {
            hd_project::repl_input(&e.path)
                .is_none_or(|n| n == self.input || self.reach.contains(&n))
        });
        files
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.inner.read(path)
    }
    fn precomputed_skim(&self, path: &str) -> Option<Arc<hd_syntax::FileSkim>> {
        self.inner.precomputed_skim(path)
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        self.inner.text(path)
    }
    fn identity(&self) -> Option<Hash128> {
        self.inner.identity()
    }
    fn partial(&self) -> bool {
        true
    }
    fn metadata_stamps(&self) -> bool {
        self.inner.metadata_stamps()
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        self.inner.detach()
    }
}

/// The key of what a caller derives from a run of `goal` alone, such as
/// the CLI's whole `hd check` report or `hd build`'s artifact (#1510): the
/// run's inputs as its package-result key ([`package_result`]) holds them,
/// or `None` when the run could not take one. It lists the packages and
/// hashes each path and content stamp; it reads only the files its sets'
/// stamp tables do not vouch for ([`stamps::resolve`]).
#[must_use]
pub fn result_key(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
) -> Option<ResultKey> {
    if package == "std" {
        return None;
    }
    let _span = phase("result key");
    let e = host.std;
    let ins = package_ins(host, package, packages, e);
    let mut table = ModuleTable::discover_all(&ins);
    let toolchain = toolchain(
        packages.wasm_target,
        &format!("a1=bounded;std={:032x}", e.hash.0),
    );
    let sets: Vec<&dyn SourceSet> = ins.iter().map(|p| p.sources).collect();
    let texts = Texts::lazy(&table.sources, &sets);
    stamps::resolve(
        &mut table,
        &sets,
        &texts,
        host.store,
        (toolchain, host.executor),
    );
    let key = package_result::key(
        true, goal, package, packages, host, None, &ins, &table, toolchain,
    );
    if let Some(d) = packages.discovered {
        *lock(&d.0) = Some((table, texts.read()));
    }
    Some(ResultKey {
        toolchain,
        key: key?,
    })
}

/// `f` of each of `items`, in their order, on the run's threads (#1802):
/// a cold run reads, hashes and skims every file before the task graph
/// starts, and each file's result is its own, so the results are the same
/// at any thread count.
fn par_files<R: Send>(
    executor: Executor,
    items: &[usize],
    f: impl Fn(usize) -> R + Sync + Send,
) -> Vec<R> {
    #[cfg(feature = "threads")]
    if let Executor::Pool(threads) = executor
        && items.len() > 1
    {
        let out = Mutex::new(Vec::new());
        let mut g = TaskGraph::default();
        g.add(TaskKind::UnitGraph, &[]);
        // One task maps the items: `par_map` is parallel inside a pool task.
        hd_sched::pool::run_pool(g, threads, &|_, _, _| {
            *lock(&out) = hd_sched::par_map(items, |&m| f(m));
        });
        return out
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
    let _ = executor;
    items.iter().map(|&m| f(m)).collect()
}

/// A named serial phase of the run in the timing trace (`hd_base::trace`).
fn phase(name: &'static str) -> hd_base::trace::Span {
    hd_base::trace::span("phase", || name.to_owned())
}

/// See [`result_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResultKey {
    toolchain: Hash128,
    key: Hash128,
}

impl ResultKey {
    /// The opaque build-input identity, including the caller's further inputs.
    #[must_use]
    pub fn entry(self, client: Hash128) -> Hash128 {
        hd_cache::depfiles_key(
            self.toolchain,
            &format!("client:{:032x}:{:032x}", self.key.0, client.0),
        )
    }

    /// The bytes a caller stored under this key and `client`, the hash of
    /// its own further inputs. One lookup.
    #[must_use]
    pub fn read(self, store: &dyn CacheStore, client: Hash128) -> Option<Vec<u8>> {
        let at = self.entry(client);
        let bytes = store.get(EntryKind::Depfiles, &at)?;
        let (h, sections) = hd_cache::decode_entry(&bytes).ok()?;
        (h.key == at && h.toolchain == self.toolchain && h.layout == LAYOUT)
            .then(|| sections.first().map(|s| s.1.to_vec()))
            .flatten()
    }

    /// Stores `bytes` under this key and `client`.
    pub fn write(self, store: &dyn CacheStore, client: Hash128, bytes: &[u8]) {
        let at = self.entry(client);
        let entry = hd_cache::encode_entry(
            EntryKind::Depfiles,
            LAYOUT,
            at,
            self.toolchain,
            0,
            &[(0, 0, bytes)],
        );
        store.put(EntryKind::Depfiles, &at, &entry);
    }
}

fn build_packages_inner(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
    analysis: Option<analysis::Sink<'_>>,
    consent: Option<&HostConsent<'_>>,
) -> (Output, Vec<GrantedCProvider>) {
    // The host-supplied std, or the root package itself when it is std.
    let supplied_std = (package != "std").then_some(host.std);
    let root_std;
    let std: &dyn SourceSet = if let Some(e) = supplied_std {
        e
    } else {
        root_std = with_entry(host.sources);
        &root_std
    };
    // A session's next input lists only the earlier inputs it reaches
    // (`Session::reach`): the rest are neither discovered, skimmed nor
    // read, so the build does not grow with the session (#2841).
    let view;
    let mut ins = package_ins(host, package, packages, std);
    if let (Goal::ReplInput { input }, Some(session), Some(from)) =
        (goal, packages.session, packages.inputs_from)
        && from == *input
        && package != "std"
        && let Some(text) = host.sources.text(&hd_project::repl_file(*input))
    {
        view = SessionView {
            inner: host.sources,
            input: *input,
            reach: session.reach(*input, &text, packages.failed_inputs),
        };
        ins[0].sources = &view;
    }
    // A table its result key discovered and stamped is taken as it is.
    let taken = packages.discovered.and_then(|d| lock(&d.0).take());
    let stamped = taken.is_some();
    let (mut table, read) = taken.unwrap_or_else(|| {
        let _span = phase("discover");
        (ModuleTable::discover_all(&ins), Vec::new())
    });
    // Texts are read on first use: a warm run takes an unchanged file's
    // skim from its set's last-run record and reads no text it does not
    // check (`crates/hd_cache/DESIGN.md` §5.5).
    let sets: Vec<&dyn SourceSet> = ins.iter().map(|p| p.sources).collect();
    let lazy = Texts::lazy(&table.sources, &sets).with_read(read);
    let std_hash = supplied_std.map_or_else(|| sources_hash(std, packages.std_leaf), |e| e.hash);
    let toolchain = toolchain(
        packages.wasm_target,
        &format!("a1=bounded;std={:032x}", std_hash.0),
    );
    if !stamped {
        let _span = phase("stamps");
        stamps::resolve(
            &mut table,
            &sets,
            &lazy,
            host.store,
            (toolchain, host.executor),
        );
    }
    if host.std.has_read_errors() {
        let mut diags = DiagBuf::default();
        std_source_error(host.std, &mut diags);
        let mut output = stored_output(
            &table,
            &lazy,
            package_result::Stored {
                entry_capabilities: Vec::new(),
                diags,
                analysis_diags: DiagBuf::default(),
                uses: Vec::new(),
            },
            package,
            packages,
            toolchain,
        );
        output.counters.hits.clear();
        return (output, Vec::new());
    }
    // A warm `hd check` whose every listed file kept its stamp takes the
    // stored package result: no record decode and no per-module lookup
    // (#1510).
    let stored = phase("package result");
    let result_key = if consent.is_some() {
        None
    } else {
        package_result::key(
            false,
            goal,
            package,
            packages,
            host,
            analysis.as_ref(),
            &ins,
            &table,
            toolchain,
        )
    };
    if let Some(key) = result_key
        && let Some(stored) = package_result::read(
            host.store,
            toolchain,
            key,
            table.modules.len(),
            analysis.as_ref(),
        )
    {
        return (
            stored_output(&table, &lazy, stored, package, packages, toolchain),
            Vec::new(),
        );
    }
    drop(stored);
    let run = run_setup(
        (host, package, packages, goal),
        (analysis, consent),
        &ins,
        &sets,
        table,
        &lazy,
        toolchain,
    );
    {
        let _span = phase("tasks");
        let mut g = TaskGraph::default();
        g.add(TaskKind::UnitGraph, &[]);
        let _graph_claim = GraphClaim(&run);
        let exec = |id: TaskId, kind: TaskKind, sp: &dyn Spawn| run.exec(id, kind, sp);
        let left = match host.executor {
            Executor::Serial(order) => SerialScheduler { order }.run(&mut g, &exec),
            #[cfg(feature = "threads")]
            Executor::Pool(threads) => hd_sched::pool::run_pool(g, threads, &exec).1,
        };
        // A task graph that leaves tasks behind is a scheduling bug.
        if left > 0 {
            run.stop(
                Stage::PackageResult,
                &NotImplemented::bug(
                    Stage::PackageResult,
                    format!("{left} tasks never became ready"),
                ),
            );
        }
    }
    let granted = consent.map_or_else(Vec::new, |consent| run.granted_c_providers(consent));
    (
        run_output(run, host, packages, result_key, toolchain),
        granted,
    )
}

/// The run of a build whose package result is not stored: its tables,
/// interners and settings, on the heap. A frame of its own, so its
/// temporaries never sit under the run's tasks or its output on the
/// caller's stack (#2423).
#[inline(never)]
fn run_setup<'r>(
    (host, package, packages, goal): (&'r Host<'r>, &str, &Packages<'r>, &Goal),
    (analysis, consent): (Option<analysis::Sink<'r>>, Option<&HostConsent<'_>>),
    ins: &[PackageIn<'_>],
    sets: &'r [&'r dyn SourceSet],
    mut table: ModuleTable,
    lazy: &Texts<'r>,
    toolchain: Hash128,
) -> Box<Run<'r>> {
    let mut text = |m: usize| -> Arc<str> { Arc::clone(&lazy[m]) };
    let setup = phase("run setup");
    // Every set keeps its rows, interfaces included, under a name: its
    // own, or its package's for a set with none, as a REPL session's, a
    // test's or a fixture's. Every row checks its own key (#2723). A REPL
    // input lists the session up to it, so the later inputs' rows stay.
    let session = matches!(goal, Goal::ReplInput { .. });
    let identities: Vec<(Hash128, bool)> = sets
        .iter()
        .zip(&table.identities)
        .map(|(source, package)| {
            let id = source.identity().unwrap_or_else(|| {
                let mut h = hd_base::StableHasher::new("unnamed-source-set");
                h.str(package);
                h.finish()
            });
            (id, session || source.partial())
        })
        .collect();
    let files = skims::FileSkims::new(
        host.store,
        toolchain,
        (package != "std").then_some(ins.len() - 1),
        sets,
        table.modules.len(),
        true,
        host.executor.threads(),
    );
    let repl_inputs = ReplInputs::new(
        &table,
        goal,
        (packages.inputs_from, packages.session),
        (
            packages.failed_inputs,
            packages
                .query
                .as_ref()
                .is_some_and(|q| q.ask == ide::Ask::Complete),
        ),
        &mut text,
    );
    // A REPL input reads only the modules it reaches; every other run reads
    // them all.
    let ModuleTexts {
        texts,
        skims,
        reached,
    } = repl_texts(&table, packages.session, &repl_inputs, lazy, &files).unwrap_or_else(|| {
        let n = table.modules.len();
        ModuleTexts {
            texts: lazy.clone(),
            skims: (0..n).map(|_| None).collect(),
            reached: None,
        }
    });
    let graph_phase = phase("module graph");
    let (graph, skims, module_cycles) = module_graph(
        &mut table,
        &texts,
        &files,
        &repl_inputs,
        skims,
        reached.as_deref(),
        host.executor,
    );
    drop(graph_phase);
    let n = table.modules.len();
    let nf = table.units.len();
    let planner = packages.planner();
    let pipeline = planner.key();
    // A build that reads a filled `Reuse` names its items through the
    // filling build's interners.
    // A pool sizes `usize` for one target, so only a filling build of
    // this build's target is reused.
    let reused = packages
        .reuse
        .and_then(|r| r.snapshot.get())
        .filter(|r| r.pool.target() == packages.wasm_target);
    let (pool, paths, syms, known) = if let Some(r) = reused {
        (
            Arc::clone(&r.pool),
            Arc::clone(&r.paths),
            Arc::clone(&r.syms),
            Arc::clone(&r.known),
        )
    } else {
        let paths = PathTable::new();
        let syms = paths.symbols();
        let known = hd_iface::KnownItems::new(&paths);
        (
            Arc::new(InternPool::for_target(packages.wasm_target)),
            Arc::new(paths),
            syms,
            Arc::new(known),
        )
    };
    let module_nodes = table
        .modules
        .iter()
        .enumerate()
        .map(|(i, module)| {
            let mut segments = module.path.split('.');
            let mut node = paths.intern(
                PathId::NONE,
                hd_intern::PathKind::Package,
                segments.next().unwrap_or(""),
            );
            for segment in segments {
                node = paths.intern(node, hd_intern::PathKind::Module, segment);
            }
            (node, ModuleId::from_raw(u32_of(i)))
        })
        .collect();
    let mut profile = packages.profile.clone().unwrap_or_else(|| {
        hd_host_abi::TABLE
            .iter()
            .map(|t| hd_host_abi::public_provider_path(t).to_owned())
            .collect()
    });
    // The packages' own traits follow these.
    let runtime_traits = profile.len();
    let mut host_key = hd_base::StableHasher::new("package-host-inputs-v1");
    // Cost: one contribution per provider, one digest per declaring
    // module. Share the C entry index digest across all its readers.
    let mut boundaries = HashMap::<ModuleId, (hd_base::StableHasher, bool)>::default();
    let mut c_entries = hd_base::StableHasher::new("host-c-entries");
    let mut entry_traits = hd_base::StableHasher::new("entry-host-traits");
    let mut has_hosts = false;
    for p in &packages.host_packages {
        let Some(declarations) = p.declarations.as_ref() else {
            continue;
        };
        let entries = declarations.providers.as_deref().unwrap_or_default();
        if entries.is_empty() {
            continue;
        }
        has_hosts = true;
        host_key.u16(p.package);
        host_key.str(&p.identity);
        host_key.str(p.versioned_source.as_deref().unwrap_or(""));
        for entry in entries {
            let t = entry.trait_path.as_str();
            host_key.str(t);
            // A C provider holds the trait to the C value table
            // (`module.host.package.c-types`), so binding one rechecks it
            // (`cli.host.declaration.map-recheck`).
            host_key.u8(u8::from(entry.binds_c()));
            let path = format!("{}.{t}", table.roots[usize::from(p.package)]);
            entry_traits.str(&path);
            // Even an unavailable module can reserve a C entry name.
            if let Some(library) = &entry.c {
                c_entries.str(&path);
                c_entries.str(library);
            }
            if let Some((owner, _)) = path.rsplit_once('.')
                && let Some(m) = table.module(owner)
            {
                let (read, c) = boundaries
                    .entry(m)
                    .or_insert_with(|| (hd_base::StableHasher::new("host-boundary"), false));
                read.str(&p.identity);
                read.str(p.versioned_source.as_deref().unwrap_or(""));
                read.str(t);
                read.u8(u8::from(entry.binds_c()));
                *c |= entry.binds_c();
            }
            // Profile membership is a set for both checks.
            profile.push(path);
        }
    }
    let host_contract_key = has_hosts.then(|| host_key.finish());
    let c_entries = c_entries.finish();
    let host_reads = HostReads {
        boundaries: boundaries
            .into_iter()
            .map(|(m, (mut read, c))| {
                if c {
                    read.hash(c_entries);
                }
                (m, read.finish())
            })
            .collect(),
        entry: has_hosts.then(|| entry_traits.finish()),
    };
    // Resolve each profile path once, not once per checked module.
    // Entry rows name the public capability; boundaries use the wire trait.
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let def = |path: &str| {
        let (module, name) = path.rsplit_once('.')?;
        Some(names.item(module, name))
    };
    let wire_path = |p: &'_ String| {
        hd_host_abi::provider_bridge(p).map_or_else(|| p.clone(), |b| b.wire_path.to_owned())
    };
    let bound: Vec<String> = profile.iter().map(wire_path).collect();
    let bound_rows = unit_stage::BoundRows::new(
        |path| table.module(path),
        bound.iter().map(String::as_str),
        packages.host_packages.iter().flat_map(|p| {
            let root = &table.roots[usize::from(p.package)];
            (p.declarations.iter())
                .flat_map(|d| d.providers.iter().flatten())
                .map(move |e| (format!("{root}.{}", e.trait_path), e.c.as_deref()))
        }),
    );
    let test_traits = (profile[..runtime_traits].iter())
        .filter_map(|p| def(p))
        .collect();
    let profile = profile.iter().filter_map(|p| def(p)).collect();
    let root_settings = root_settings_key(&table.roots[0], packages.profile.as_deref());
    let check_package = root_package_key(package, packages.profile.as_deref());
    let mut package_key = check_package;
    if let Some(hosts) = host_contract_key {
        let mut key = hd_base::StableHasher::new("package-host-profile-v1");
        key.hash(package_key);
        key.hash(hosts);
        package_key = key.finish();
    }
    // Root and module records distinguish the test role. Dependency
    // units use the library across roots and roles (Rows::new).
    let kind = {
        let mut k = hd_base::StableHasher::new("rows-kind");
        k.u8(u8::from(matches!(
            goal,
            Goal::CheckTests | Goal::Tests { .. }
        )));
        k.hash(package_key);
        k.finish()
    };
    let rows = rows::Rows::new(host.store, toolchain, &identities, kind, &table);
    let build_profile = match goal {
        // The engine keeps its state across `step`s, which a checked
        // case's end would reinitialize, so its caller picks a profile.
        Goal::Program { .. } | Goal::ReplInput { .. } | Goal::Fixture { .. } | Goal::Engine => {
            packages.build_profile
        }
        Goal::Tests { .. } | Goal::Scenario { .. } | Goal::Analyze | Goal::CheckTests => {
            BuildProfile::Checked
        }
    };
    // Whether the ownership passes' output is verified
    // ([`Packages::verify_own`]): always in a debug build, otherwise in a
    // checked or verifying build with the `checked-builds` feature.
    let gates = hd_opt::steps::Gates::new(
        planner,
        build_profile,
        cfg!(feature = "checked-builds") && packages.checked,
        cfg!(debug_assertions)
            || (cfg!(feature = "checked-builds") && (packages.checked || packages.verify_own)),
    );
    // A `Run` holds about 3 KiB inline and its caches about 3 KiB more,
    // each built in a frame of its own that holds it two or three times
    // over: the caller's stack pays for the larger, not their sum.
    let caches = hd_base::stack::on_heap(RunCaches::default);
    let run = hd_base::stack::on_heap(|| Run {
        caches,
        lint: analysis::Lint::new(analysis, n),
        host,
        package: package.to_owned(),
        single_file: packages.single_file,
        goal: goal.clone(),
        metadata_only: consent.is_some(),
        texts,
        span_indexes: (0..n).map(|_| OnceLock::new()).collect(),
        pool,
        paths,
        known,
        syms,
        unit_impls: (0..nf).map(|_| OnceLock::new()).collect(),
        toolchain,
        package_key,
        root_settings,
        check_package,
        host_reads,
        bound_rows,
        profile,
        test_traits,
        host_packages: packages.host_packages.clone(),
        host_index: declared_hosts(&packages.host_packages),
        host_contract_key,
        features: packages.wasm_features(),
        pipeline,
        planner,
        gates,
        opt: opt_stage::Instances::default(),
        build_profile,
        body_fuel: packages.body_fuel,
        checked_report: packages.report,
        cache_verification: packages.cache_verification,
        verify_tir: verifies_tir(
            cfg!(debug_assertions),
            packages.checked,
            packages.verify_tir,
        ),
        summaries: gates.runs(Step::Summarize).then(Box::default),
        own_canons: Mutex::new(hd_mono::layout::CanonMemo::default()),
        fetched: std::iter::once(false)
            .chain(packages.deps.iter().map(|d| d.fetched))
            .chain(std::iter::once(false))
            .collect(),
        files,
        rows,
        digests: (0..nf).map(|_| OnceLock::new()).collect(),
        check_reads: (0..nf).map(|_| OnceLock::new()).collect(),
        named_reads: (0..nf).map(|_| OnceLock::new()).collect(),
        skim: skims,
        parse: (0..n).map(|_| OnceLock::new()).collect(),
        contexts: contexts::Contexts::new(nf),
        metadata_contexts: contexts::MetadataContexts::new(nf),
        graph,
        iface: (0..nf).map(|_| OnceLock::new()).collect(),
        use_found: (0..nf).map(|_| Mutex::default()).collect(),
        ported: (0..n).map(|_| OnceLock::new()).collect(),
        file_keys: (0..n).map(|_| OnceLock::new()).collect(),
        together: (0..nf).map(|_| OnceLock::new()).collect(),
        unexplained_poison: Mutex::default(),
        unsupported: Mutex::default(),
        resolve_traces: packages.resolve_trace.then(Default::default),
        template_plans: (0..n).map(|_| OnceLock::new()).collect(),
        unit_templates: (0..nf).map(|_| OnceLock::new()).collect(),
        body: (0..n).map(|_| OnceLock::new()).collect(),
        check: (0..n).map(|_| OnceLock::new()).collect(),
        tests: (0..n).map(|_| OnceLock::new()).collect(),
        regs: (0..n).map(|_| OnceLock::new()).collect(),
        dbg_refs: (0..n).map(|_| OnceLock::new()).collect(),
        init_runs: (0..nf).map(|_| OnceLock::new()).collect(),
        // A mapped, session, or TIR-rendering build is one program.
        test_chunks: packages.test_chunks.filter(|_| {
            matches!(goal, Goal::Tests { .. })
                && !packages.instruction_origins
                && packages.session.is_none()
                && host.render_tir.is_empty()
        }),
        map_instructions: packages.instruction_origins,
        session: packages.session,
        reused,
        reusing: (packages.reuse.is_some()
            && reused.is_none_or(|seed| {
                matches!(goal, Goal::Analyze)
                    && seed.member.as_ref().is_some_and(|m| m.get().is_none())
            }))
        .then(|| Mutex::new(HashMap::default())),
        reused_records: Mutex::new((0, 0)),
        repl_inputs,
        reached,
        check_roots: packages.check_roots.clone(),
        check_output: packages.check_output,
        query: packages.query.clone(),
        told: if matches!(
            &packages.query,
            Some(q) if matches!(q.ask, ide::Ask::Refers | ide::Ask::Annotate | ide::Ask::Uses)
        ) {
            (0..n).map(|_| OnceLock::new()).collect()
        } else {
            Vec::new()
        },
        written: if matches!(&packages.query, Some(q) if q.ask == ide::Ask::Uses) {
            (0..n).map(|_| OnceLock::new()).collect()
        } else {
            Vec::new()
        },
        input_bindings: (0..n).map(|_| OnceLock::new()).collect(),
        constants: (0..n).map(|_| OnceLock::new()).collect(),
        report: Mutex::new(PipelineReport {
            package: package.to_owned(),
            ..PipelineReport::default()
        }),
        own_text: Mutex::new(std::collections::BTreeMap::new()),
        #[cfg(feature = "testing")]
        armed: own::test_hooks::armed(),
        table,
        module_nodes,
    });
    lock(&run.report).ok(Stage::Discover);
    // Without the feature a checked request would silently build an
    // unchecked program.
    #[cfg(not(feature = "checked-builds"))]
    if packages.checked || packages.verify_own {
        run.stage::<()>(
            Stage::Collect,
            Err(NotImplemented::new(
                Stage::Collect,
                "checked builds require hd_driver's checked-builds feature",
            )),
        );
    }
    for (span, message) in &module_cycles {
        lock(&run.diags).error(Code::ModuleCycle, *span, message);
    }
    for cycle in run.table.package_cycles() {
        let names: Vec<&str> = cycle
            .iter()
            .chain(cycle.first())
            .map(|p| run.table.packages[usize::from(*p)].as_str())
            .collect();
        let span = Span {
            file: FileId::from_raw(u32::MAX),
            lo: 0,
            hi: 0,
        };
        lock(&run.diags).error(
            Code::PackageCycle,
            span,
            &format!("packages depend on each other: {}", names.join(" -> ")),
        );
    }
    for (file, code, message) in &run.table.problems {
        let span = Span {
            file: *file,
            lo: 0,
            hi: 0,
        };
        lock(&run.diags).error(*code, span, message);
    }
    drop(setup);
    run
}

/// The output of a finished run, in a frame of its own: its temporaries
/// never sit under the run's tasks, which check on the caller's stack
/// (#2423).
#[inline(never)]
fn run_output(
    mut run: Box<Run<'_>>,
    host: &Host<'_>,
    packages: &Packages<'_>,
    result_key: Option<Hash128>,
    toolchain: Hash128,
) -> Output {
    run.stop_source_error();
    if let (Some(reuse), Some(left)) = (packages.reuse, &run.reusing) {
        let ifaces = std::mem::take(&mut *lock(left));
        if let Some(member) = run.reused.and_then(|r| r.member.as_ref()) {
            let _ = member.set(ifaces);
        } else {
            let _ = reuse.snapshot.set(Reused {
                pool: Arc::clone(&run.pool),
                paths: Arc::clone(&run.paths),
                syms: Arc::clone(&run.syms),
                known: Arc::clone(&run.known),
                ifaces: Arc::new(ifaces),
                member: None,
            });
        }
    }
    run.check_host_declarations(packages);
    let entry_capabilities = if packages.entry_capabilities {
        run.entry_capabilities()
    } else {
        Vec::new()
    };
    let c_tables = if packages.c_tables {
        run.c_header_tables()
    } else {
        Vec::new()
    };
    let records = phase("records");
    if !host.std.has_read_errors() {
        run.rows.finish(&run.table);
        if let Some(hit) = run.files.finish(&run.table) {
            let mut c = lock(&run.counters);
            let kind = EntryKind::Depfiles.as_str();
            *if hit {
                c.hits.entry(kind)
            } else {
                c.misses.entry(kind)
            }
            .or_default() += 1;
        }
    }
    drop(records);
    let _span = phase("output");
    let mut counters = *std::mem::take(&mut *lock(&run.counters));
    // The interface item records this run decoded from blobs (#213).
    counters.iface_records = run
        .iface
        .iter()
        .filter_map(|i| i.get().cloned().flatten())
        .map(|i| i.items.decoded())
        .sum();
    counters.iface_other_records = run
        .iface
        .iter()
        .filter_map(|i| i.get().cloned().flatten())
        .map(|i| i.items.decoded_other())
        .sum();
    // A reused interface's records an earlier build decoded are its.
    let (records, other) = *lock(&run.reused_records);
    counters.iface_records -= records;
    counters.iface_other_records -= other;
    counters.sort();
    let report = std::mem::take(&mut *lock(&run.report));
    let mut diags = std::mem::take(&mut *lock(&run.diags));
    // Tasks report independently: one item's header check and body each
    // report its fuel running out, on its header (`fn.limit.complexity.error`).
    diags.dedup_exact();
    // Compare allocations before any checked-report rewriting.
    #[cfg(feature = "testing")]
    let linked = run
        .wasm
        .get()
        .into_iter()
        .chain(run.chunk_wasm.get().into_iter().flatten())
        .map(Vec::as_ptr)
        .collect::<Vec<_>>();
    #[cfg(feature = "testing")]
    let origins = run.instruction_origins.get().map(Vec::as_ptr);
    let (wasm, chunks) = if diags.has_errors() {
        (None, Vec::new())
    } else {
        (run.wasm.take(), run.chunk_wasm.take().unwrap_or_default())
    };
    #[cfg(feature = "host-artifacts")]
    let (mut wasm, mut diags) = (wasm, diags);
    #[cfg(feature = "host-artifacts")]
    let host_artifacts = match wasm.as_deref().map(host_artifacts).transpose() {
        Ok(artifacts) => artifacts.flatten(),
        Err(why) => {
            diags.internal_error(
                Span {
                    file: FileId::NONE,
                    lo: 0,
                    hi: 0,
                },
                why,
            );
            wasm = None;
            None
        }
    };
    #[cfg(not(feature = "host-artifacts"))]
    let host_artifacts = None;
    let session_added = wasm.as_ref().and_then(|_| run.session_added.take());
    let ifaces = run
        .table
        .units
        .iter()
        .filter_map(|f| Some((f.path.clone(), run.iface_of(f.id)?.blob.clone())))
        .collect();
    let scopes = if packages.doc_scopes {
        run.doc_scopes()
    } else {
        Vec::new()
    };
    let cases = run.test_cases();
    // Each module's uses, and the module above each used one, whose
    // `pub use` lines decide whether it is visible.
    let uses = run
        .skim
        .iter()
        .map(|s| {
            s.uses
                .iter()
                .chain(&s.test_uses)
                .filter_map(|u| run.table.module_of_use(u))
                .flat_map(|m| [Some(m), module_above(&run.table, m.idx())])
                .flatten()
                .map(|m| run.table.modules[m.idx()].file.idx())
                .collect()
        })
        .collect();
    let mut position_inputs: Vec<_> = (0..run.table.modules.len())
        .map(|_| positions::ModuleInput {
            profile: run.build_profile,
            ..positions::ModuleInput::default()
        })
        .collect();
    // Keep only source columns, not the whole checked TIR. A cold build
    // already has them in BodyOut; a relink has its decoded raw bodies.
    // Never ask the lazy body table to decode solely for positions.
    // Analysis emits no program. If a client asks for positions, read
    // locations from the check entry as on a warm hit (#3214).
    if !run.analyze() {
        for (m, slot) in run.body.iter().enumerate() {
            let Some(Some(BodyOut {
                bodies, configured, ..
            })) = slot.get()
            else {
                continue;
            };
            if run.check[m]
                .get()
                .and_then(Option::as_ref)
                .is_none_or(|c| c.has_errors)
            {
                continue;
            }
            // BodyOut records configured indices in append order. Retain
            // only the active profile under the same key as write_bodies.
            let mut profiles = configured.iter().copied().peekable();
            for (index, body) in bodies.iter().enumerate() {
                let path = PathId::from_raw(body.item.raw());
                let mut hash = run.paths.hash(path);
                if let Some((_, profile)) = profiles.next_if(|&(i, _)| i == index) {
                    if profile != run.build_profile {
                        continue;
                    }
                    hash = cfg_body_key(hash, profile);
                }
                position_inputs[m].insert_written(hash, run.paths.display(path).to_string(), body);
            }
        }
    }
    if let Some(program) = run.program.get() {
        let std = program.items.std.read_entries().flat_map(|e| &e.bodies);
        for (&hash, lazy) in program.bodies.all.iter().chain(std) {
            let decoded = lazy.forms.get().and_then(|forms| forms.body.get());
            let (Some((m, entry, _)), Some(Some((body, _)))) = (&lazy.wire, decoded) else {
                continue;
            };
            // BodyOut already supplied cold modules. Fetched bodies may
            // have had dbg suppressed during decoding; use their wire form.
            if run.body[*m].get().is_some()
                || run.fetched[usize::from(run.table.modules[*m].package)]
                || !run.check[*m]
                    .get()
                    .and_then(Option::as_ref)
                    .and_then(|c| c.entry.as_ref())
                    .is_some_and(|e| Arc::ptr_eq(e, entry))
            {
                continue;
            }
            position_inputs[*m].insert(
                hash,
                run.paths
                    .display(PathId::from_raw(body.item.raw()))
                    .to_string(),
                body,
                &run.syms,
            );
        }
    }
    let mut output = Output {
        analysis_diags: if diags.has_errors() {
            DiagBuf::default()
        } else {
            run.lint_findings()
        },
        entry_capabilities,
        c_tables,
        tests: cases,
        wasm,
        chunks,
        host_artifacts,
        instruction_origins: run.instruction_origins.take().unwrap_or_default(),
        diags,
        files: run.table.files.clone(),
        texts: run.texts.detach(),
        uses,
        source_hashes: run.skim.iter().map(|s| Some(s.file.source_hash)).collect(),
        modules: run.table.modules.iter().map(|m| m.path.clone()).collect(),
        checks: run
            .check
            .iter()
            .map(|c| {
                c.get()
                    .and_then(Option::as_ref)
                    .and_then(|c| c.entry.clone())
            })
            .collect(),
        position_inputs: Vec::new(),
        printed: run
            .table
            .modules
            .iter()
            .map(|m| run.frame_module(&m.path))
            .collect(),
        test_bodies: run.test_bodies(),
        shown_roots: run.table.shown_roots(),
        counters,
        report,
        ifaces,
        resolve_traces: run
            .resolve_traces
            .as_ref()
            .map_or_else(Vec::new, |(t, _)| std::mem::take(&mut *lock(t))),
        doc_pages: if packages.doc_scopes {
            // Reuse the analyzed graph, including grouped child exports.
            // An empty importer is outside every named package. Cost:
            // one visibility query per documentable module.
            run.table
                .modules
                .iter()
                .filter(|m| m.package == 0 || run.table.packages[usize::from(m.package)] != "std")
                .filter(|m| {
                    hd_project::hidden_prefix(
                        "",
                        &m.path.split('.').collect::<Vec<_>>(),
                        |prefix| run.table.published(prefix),
                    )
                    .is_none()
                })
                .map(|m| m.path.clone())
                .collect()
        } else {
            Vec::new()
        },
        scopes,
        reference: run.reference(),
        completion: run.completion(),
        name_uses: run.uses(),
        annotations: run.annotations(),
        tir_text: std::mem::take(&mut *lock(&run.tir_text)),
        own_text: std::mem::take(&mut *lock(&run.own_text)),
        fixture_notes: run.fixture_notes.get().cloned().unwrap_or_default(),
        fixture_layouts: run.fixture_layouts.get().cloned().unwrap_or_default(),
        pool_items: run.pool.item_count(),
        session_added,
        target: packages.target,
        features: packages.features,
        level: packages.level,
        checked: packages.checked,
        toolchain: run.toolchain,
        pipeline: run.pipeline,
    };
    #[cfg(feature = "testing")]
    {
        for (ptr, bytes) in linked
            .into_iter()
            .zip(output.wasm.iter().chain(&output.chunks))
        {
            if ptr != bytes.as_ptr() {
                output.counters.copied_output_bytes += bytes.len();
            }
        }
        if origins.is_some_and(|ptr| ptr != output.instruction_origins.as_ptr()) {
            output.counters.copied_output_bytes +=
                std::mem::size_of_val(output.instruction_origins.as_slice());
        }
    }
    // The run is finished. Move its parses instead of cloning their trees.
    for (m, (input, parse)) in position_inputs.iter_mut().zip(run.parse).enumerate() {
        input.parse = parse.into_inner().map(Arc::new);
        input.code_lines = Some(Arc::from(run.skim[m].file.code_line_numbers.as_slice()));
    }
    output.position_inputs = position_inputs.into_iter().map(Arc::new).collect();
    #[cfg(feature = "checked-report")]
    if packages.checked && packages.report && (output.wasm.is_some() || !output.chunks.is_empty()) {
        // The CLI enables this Cargo feature, but ordinary run/test builds
        // do not enable the checked runtime. Even a checked fixture or
        // session may have no audit anchors: resolve positions only when
        // the metadata actually asks for a source line. A split test
        // program resolves each chunk's.
        let positions = std::cell::OnceCell::new();
        let label = own::count_report_label();
        let one = output.wasm.is_some();
        let mut programs: Vec<Vec<u8>> = (output.wasm.take().into_iter())
            .chain(std::mem::take(&mut output.chunks))
            .collect();
        let mut resolve = |wasm: &mut Vec<u8>| {
            hd_wasm::resolve_count_audit(wasm, |item, inst| {
                let positions =
                    positions.get_or_init(|| output.positions(&mut PositionPool::default()));
                positions
                    .line(item, inst)
                    .or_else(|| positions.entry_line(item))
                    .map(|(file, line)| {
                        (
                            if file == "main.hd" && !label.is_empty() {
                                label.clone()
                            } else {
                                file.to_owned()
                            },
                            line,
                        )
                    })
                    .or_else(|| (!label.is_empty()).then(|| (label.clone(), 0)))
            });
        };
        programs.iter_mut().for_each(&mut resolve);
        if one {
            output.wasm = programs.pop();
        } else {
            output.chunks = programs;
        }
    }
    if let Some(key) = result_key
        && !host.std.has_read_errors()
        && package_result::storable(&output.diags)
        && package_result::storable(&output.analysis_diags)
    {
        package_result::write(
            host.store,
            toolchain,
            key,
            &output,
            packages.check_roots.as_deref(),
        );
    }
    output
}

/// The output of a run that took its stored package result
/// ([`package_result`]): the stored check's diagnostics, findings, entry
/// rows and FILE closure, with the table's files and lazy texts, and no
/// file skimmed, parsed or checked this run. Each output left empty is one
/// a run that takes a stored result does not want
/// (`package_result::Wants::stored_result_satisfies`).
fn stored_output(
    table: &ModuleTable,
    texts: &Texts<'_>,
    stored: package_result::Stored,
    package: &str,
    packages: &Packages<'_>,
    toolchain: Hash128,
) -> Output {
    let n = table.modules.len();
    let mut counters = Counters::default();
    counters.hits.insert("package", 1);
    // The files the diagnostics are located in are read now, as the run
    // that stored them read them: a set that cannot detach keeps only the
    // texts read before the run returns. One read per such file; a clean
    // run reads none.
    let spans = [&stored.diags, &stored.analysis_diags]
        .into_iter()
        .flat_map(|d| d.primary.iter().chain(d.edits.iter().map(|e| &e.span)));
    for span in spans {
        if span.file.get().is_some() {
            let _ = texts.get(span.file.idx());
        }
    }
    Output {
        analysis_diags: stored.analysis_diags,
        entry_capabilities: stored.entry_capabilities,
        c_tables: Vec::new(),
        wasm: None,
        chunks: Vec::new(),
        host_artifacts: None,
        instruction_origins: Vec::new(),
        diags: stored.diags,
        files: table.files.clone(),
        texts: texts.detach(),
        uses: stored.uses,
        source_hashes: vec![None; n],
        modules: table.modules.iter().map(|m| m.path.clone()).collect(),
        checks: vec![None; n],
        // No parse is kept. The files share one empty input.
        position_inputs: {
            let empty = Arc::new(positions::ModuleInput::default());
            vec![empty; n]
        },
        printed: Vec::new(),
        test_bodies: Vec::new(),
        shown_roots: table.shown_roots(),
        counters,
        report: PipelineReport {
            package: package.to_owned(),
            ..PipelineReport::default()
        },
        ifaces: Vec::new(),
        resolve_traces: Vec::new(),
        doc_pages: Vec::new(),
        scopes: Vec::new(),
        reference: None,
        completion: None,
        name_uses: None,
        annotations: None,
        tir_text: std::collections::BTreeMap::new(),
        own_text: std::collections::BTreeMap::new(),
        fixture_notes: Vec::new(),
        fixture_layouts: Vec::new(),
        tests: Vec::new(),
        pool_items: 0,
        session_added: None,
        target: packages.target,
        features: packages.features,
        level: packages.level,
        checked: packages.checked,
        toolchain,
        pipeline: packages.planner().key(),
    }
}

/// The module graph of the run (`hd_project::ModuleGraph`): each module's
/// skim, read and made on the run's threads, its uses, the units it
/// groups `table` into, and the `module-cycle` diagnostic of each loop the
/// sibling rule forbids (`module.cycle.diagnostic.*`). A module a REPL
/// input's build does not reach (`reached`, [`repl_texts`]) holds
/// placeholder text and makes no edge. It is not skimmed through `files`,
/// which would keep the placeholder's skim as the file's in its source
/// set's record, and a later run that reaches the file would read it.
/// Cost: one skim per module, then `ModuleGraph::build`, linear in the
/// modules and uses.
#[inline(never)]
fn module_graph(
    table: &mut ModuleTable,
    texts: &Texts<'_>,
    files: &skims::FileSkims<'_>,
    repl: &ReplInputs,
    known: Vec<Option<SkimOut>>,
    reached: Option<&[bool]>,
    executor: Executor,
) -> (ModuleGraph, Vec<SkimOut>, Vec<(Span, String)>) {
    let modules: Vec<usize> = (0..table.modules.len()).collect();
    let mut known = known;
    let skims: Vec<SkimOut> = {
        let t = &*table;
        let empty = std::sync::OnceLock::new();
        let skim = |m: usize| {
            let file = if reached.is_some_and(|r| !r[m]) {
                Arc::clone(empty.get_or_init(|| Arc::new(skims::FileSkim::empty())))
            } else {
                files.get(t, m, || Arc::clone(&texts[m]))
            };
            skim_module(t, m, file, session_uses(t, repl, m))
        };
        let made = par_files(executor, &modules, |m| {
            known.get(m).is_none_or(Option::is_none).then(|| skim(m))
        });
        // Each module skipped above takes its known skim; one with neither
        // is skimmed here, so every module has a skim whatever `known` holds.
        made.into_iter()
            .enumerate()
            .map(|(m, made)| {
                made.or_else(|| known.get_mut(m).and_then(Option::take))
                    .unwrap_or_else(|| skim(m))
            })
            .collect()
    };
    let unread = |m: usize| reached.is_some_and(|r| !r[m]);
    let refs: Vec<Vec<hd_project::UseRef>> = skims
        .iter()
        .enumerate()
        .map(|(m, s)| {
            if unread(m) {
                Vec::new()
            } else {
                s.refs.clone()
            }
        })
        .collect();
    let declares: Vec<bool> = skims
        .iter()
        .enumerate()
        .map(|(m, s)| !unread(m) && !s.file.only_uses)
        .collect();
    let graph = ModuleGraph::build(table, &refs, &declares);
    let cycles = graph
        .loops
        .iter()
        .map(|l| describe_loop(table, texts, &skims, l))
        .collect();
    (graph, skims, cycles)
}

/// A forbidden loop's diagnostic (`module.cycle.diagnostic.*`): its span,
/// the reported edge's `use` line, and its message: each edge shown with
/// its `use` line, the group's size and the declarations to move.
fn describe_loop(
    table: &ModuleTable,
    texts: &Texts<'_>,
    skims: &[SkimOut],
    l: &hd_project::ModuleLoop,
) -> (Span, String) {
    // The whole `use` line, `pub` included.
    let line_of = |m: ModuleId, line: u32| {
        let text = &texts[m.idx()];
        let (lo, hi) = skims[m.idx()]
            .file
            .use_lines
            .get(line as usize)
            .copied()
            .unwrap_or((0, 0));
        let lo = text[..lo as usize].rfind('\n').map_or(0, |i| i + 1);
        (u32_of(lo), hi)
    };
    let mut message = "modules that are not siblings use each other".to_owned();
    for &(from, line, _) in &l.walk {
        let (lo, hi) = line_of(from, line);
        let text = &texts[from.idx()];
        let decl = text.get(lo as usize..hi as usize).unwrap_or("").trim();
        let (row, col) = line_col(text, lo);
        let file = &table.files[from.idx()];
        let _ = write!(message, "\n  {file}:{row}:{col}: {decl}");
    }
    let _ = write!(
        message,
        "\nloop of {} modules; only sibling modules may use each other in a loop",
        l.modules
    );
    let (module, names) = &l.help;
    let shown = {
        let m = &table.modules[module.idx()];
        let root = &table.roots[usize::from(m.package)];
        m.path
            .strip_prefix(root.as_str())
            .and_then(|p| p.strip_prefix('.'))
            .unwrap_or("pkg")
            .to_owned()
    };
    if names.is_empty() {
        let _ = write!(
            message,
            "\nhelp: move what the loop uses of `{shown}` into a module both use"
        );
    } else {
        let names: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        let _ = write!(
            message,
            "\nhelp: move {} out of `{shown}`, into a module both use",
            names.join(", ")
        );
    }
    let span = l.walk.last().map_or(
        Span {
            file: FileId::from_raw(u32::MAX),
            lo: 0,
            hi: 0,
        },
        |&(from, line, _)| {
            let (lo, hi) = line_of(from, line);
            Span {
                file: table.modules[from.idx()].file,
                lo,
                hi,
            }
        },
    );
    (span, message)
}

/// The module paths a `tests:` block's `use` lines name (`test_uses`, as
/// written), their roots replaced as test code resolves them, dev
/// dependencies included.
fn written_test_uses(paths: &[String], roots: &hd_project::UseRoots) -> Vec<String> {
    paths
        .iter()
        .filter_map(|path| {
            let segs: Vec<&str> = path.split('.').collect();
            roots.absolute_in_tests(&segs).ok().map(|abs| abs.join("."))
        })
        .collect()
}

/// The 1-based line and character column of byte `at` in `text`.
fn line_col(text: &str, at: u32) -> (usize, usize) {
    let at = (at as usize).min(text.len());
    let line = text[..at].bytes().filter(|b| *b == b'\n').count() + 1;
    let col = text[..at]
        .rsplit('\n')
        .next()
        .map_or(0, |s| s.chars().count())
        + 1;
    (line, col)
}

/// The files of a package that the module of `file` reaches through its
/// `use` lines, deeply, `file` first: the part of the package that
/// `hd test FILE` and `hd check FILE` link with FILE's module
/// (`cli.package.file`), and that `hd test --affected` maps an edit back
/// through. A `tests:` block's uses count, though they make no unit
/// edge: its cases read those modules. Only discovery and skims run, no
/// check.
#[must_use]
pub fn use_closure(
    package: &str,
    sources: &dyn SourceSet,
    file: &str,
    store: &dyn CacheStore,
) -> Vec<String> {
    let table = one_package(package, sources);
    let Some(start) = table.files.iter().position(|f| f == file) else {
        return vec![file.to_owned()];
    };
    let mut order = Vec::new();
    walk_uses(&table, sources, store, vec![start], |path| {
        order.push(path.to_owned());
    });
    order
}

fn walk_uses(
    table: &ModuleTable,
    sources: &dyn SourceSet,
    store: &dyn CacheStore,
    mut stack: Vec<usize>,
    mut visit: impl FnMut(&str),
) {
    let files = package_skims(store, sources, table);
    let mut seen = vec![false; table.modules.len()];
    while let Some(m) = stack.pop() {
        if std::mem::replace(&mut seen[m], true) {
            continue;
        }
        visit(&table.files[m]);
        let roots = table.use_roots(ModuleId::from_raw(u32_of(m)));
        let file = files.get(table, m, || read_text(sources, &table.sources[m].1));
        let uses = written_refs(&file, &roots).0;
        let mut child = String::new();
        for r in &uses {
            if let Some(id) = table.module_of_use(&r.path) {
                stack.push(id.idx());
            }
            // A grouped name may be a module: `pub use pkg.{tax}` publishes
            // the child `pkg.tax` (`module.use.facade.module`), and any
            // other `M.{child}` is resolved, and refused, knowing `M.child`
            // is a module. Either way resolution reads that the module
            // exists, so the closure keeps it, as the whole-package build
            // does.
            for (name, _) in r.names.iter().filter(|_| r.grouped) {
                child.clear();
                child.push_str(&r.path);
                child.push('.');
                child.push_str(name);
                if let Some(id) = table.module(&child) {
                    stack.push(id.idx());
                }
            }
        }
        for u in &written_test_uses(&file.test_uses, &roots) {
            if let Some(id) = table.module_of_use(u) {
                stack.push(id.idx());
            }
        }
        // The module above decides whether this one is visible.
        stack.extend(module_above(table, m).map(ModuleId::idx));
    }
    files.finish(table);
}

/// What a tool asks of a source file before it builds: whether the text
/// has a `tests:` block and whether it holds a fence (`` ``` ``), so may
/// hold a doc test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFlags {
    pub path: String,
    pub tests_block: bool,
    pub fences: bool,
    pub doc_includes: bool,
}

/// Each file's [`SourceFlags`], from its skim: an unchanged file's from
/// its set's last-run record, so only a changed file is read
/// (`crates/hd_cache/DESIGN.md` §5.5).
#[must_use]
pub fn source_flags(
    package: &str,
    sources: &dyn SourceSet,
    store: &dyn CacheStore,
) -> Vec<SourceFlags> {
    let table = one_package(package, sources);
    let files = package_skims(store, sources, &table);
    let out = (0..table.modules.len())
        .map(|m| {
            let skim = files.get(&table, m, || read_text(sources, &table.sources[m].1));
            SourceFlags {
                path: table.sources[m].1.clone(),
                tests_block: skim.has_tests_block,
                fences: skim.fences,
                doc_includes: skim.doc_includes,
            }
        })
        .collect();
    files.finish(&table);
    out
}

/// The module table of `sources` alone, as package `package`.
fn one_package(package: &str, sources: &dyn SourceSet) -> ModuleTable {
    ModuleTable::discover_all(&[PackageIn {
        name: package,
        identity: package,
        sources,
        scope: Scope::All,
        requires: Vec::new(),
        entries: Vec::new(),
        dev_requires: Vec::new(),
    }])
}

/// The skims of a one-package `table` over `sources`, through the set's
/// last-run record under the toolchain a run with that root package has.
fn package_skims<'a>(
    store: &'a dyn CacheStore,
    sources: &'a dyn SourceSet,
    table: &ModuleTable,
) -> skims::FileSkims<'a> {
    let std = STD_HASH;
    // A skim holds lexical facts alone, which no target changes.
    let toolchain = toolchain(
        WasmTarget::Wasm32,
        &format!("a1=bounded;std={:032x}", std.0),
    );
    skims::FileSkims::new(
        store,
        toolchain,
        None,
        &[sources],
        table.modules.len(),
        false,
        1,
    )
}

/// The text of `path` in `sources`, empty when it cannot be read.
fn read_text(sources: &dyn SourceSet, path: &str) -> Arc<str> {
    Arc::from(
        sources
            .read(path)
            .map_or_default(|b| String::from_utf8_lossy(&b).into_owned()),
    )
}

/// Runs every stage of the design over one package and counts how far
/// each gets (the same driver as `build`, in analysis mode).
pub fn analyze_package(
    package: &str,
    sources: &dyn SourceSet,
    std: &StandardLibrary,
) -> PipelineReport {
    let store = MemoryStore::default();
    let host = Host::serial(std, sources, &store);
    build(&host, package, &Goal::Analyze).report
}

fn u32_of(i: usize) -> u32 {
    u32::try_from(i).expect("run index")
}

/// The interface's span table from decoded anchor rows (item index, module
/// index, slot, anchor).
fn spans_of(
    items: &Items,
    rows: &[(u32, u32, u32, hd_iface::anchor::Anchor)],
) -> HashMap<(DefId, u32), (u32, hd_iface::anchor::Anchor)> {
    rows.iter()
        .filter_map(|(i, m, slot, a)| Some(((*items.defs().get(*i as usize)?, *slot), (*m, *a))))
        .collect()
}

impl Run<'_> {
    /// Whether the build links the linear backend's checked runtime
    /// (the internal allocation/count audit setting).
    fn checked(&self) -> bool {
        self.gates.checked()
    }

    /// Whether this checked build links the checked report's hooks.
    /// The stage report, its wait timed under `HD_TRACE`.
    fn report_lock(&self) -> std::sync::MutexGuard<'_, PipelineReport> {
        hd_base::trace::wait(hd_base::trace::Wait::Report, || lock(&self.report))
    }

    fn report(&self) -> bool {
        cfg!(feature = "checked-report") && self.checked() && self.checked_report
    }

    /// The runtime module whose inits run first: the report's, which
    /// starts its observer, when the build links it.
    fn init_runtime(&self) -> &'static str {
        if self.report() {
            hd_wasm::REPORT_MODULE
        } else {
            hd_wasm::runtime_module(self.checked())
        }
    }

    /// Whether the ownership passes' output is verified.
    fn verifies_own(&self) -> bool {
        self.gates.verifies()
    }

    /// A fresh fingerprint must use the same dictionary as a cache hit.
    /// Release stores whole ownership components with standalone bodies
    /// (`own::reuse`). Only independent dev entries name argument slots.
    fn fingerprint_args(&self, args: TyList) -> TyList {
        if self.summarizes() {
            TyList::EMPTY
        } else {
            args
        }
    }

    /// Whether the ownership summaries are made and read: the summary
    /// step's gate.
    fn summarizes(&self) -> bool {
        self.summaries.is_some()
    }

    /// Cache hits share the fresh artifact's key; the audit selection
    /// itself is not an input to compilation or dependency validation.
    fn verifies_cache_hits(&self) -> bool {
        self.verifies_own() && self.cache_verification == CacheVerification::Always
    }

    /// Whether the output renders the body with stable path `path`
    /// ([`Host::render_tir`]): a listed path, or one that starts with a
    /// listed prefix ending in `*`.
    fn renders_tir(&self, path: &str) -> bool {
        tir_view::PRINTS
            && self
                .host
                .render_tir
                .iter()
                .any(|p| match p.strip_suffix('*') {
                    Some(prefix) => path.starts_with(prefix),
                    None => *p == path,
                })
    }

    /// Whether the output renders a body of module `m`. An item's path is its
    /// module's, with `/` after the package, then `/` and the item.
    fn renders_module(&self, m: usize) -> bool {
        if !tir_view::PRINTS || self.host.render_tir.is_empty() {
            return false;
        }
        let dir = format!("{}/", self.table.modules[m].path.replacen('.', "/", 1));
        self.host.render_tir.iter().any(|p| {
            let p = p.strip_suffix('*').unwrap_or(p);
            dir.starts_with(p) || p.starts_with(&dir)
        })
    }

    /// Whether `def` is declared in a std module, whose declarations the
    /// toolchain's hash covers. A declaration in no module of the table
    /// is not.
    fn is_std_def(&self, def: DefId) -> bool {
        let node = self.paths.def_module(PathId::from_raw(def.raw()));
        self.module_nodes.get(&node).is_some_and(|m| {
            usize::from(self.table.modules[m.idx()].package) + 1 == self.table.packages.len()
        })
    }

    fn names(&self) -> Names<'_> {
        Names {
            pool: &self.pool,
            paths: &self.paths,
            syms: &self.syms,
            known: &self.known,
        }
    }

    /// A module's path as its declarations print (trait.typeid.name.*): a
    /// single-file program's module by the file's stem
    /// (trait.typeid.name.single-file), any other package's by its
    /// manifest name with `-` written `_` (trait.typeid.name.package),
    /// though its module root may be disambiguated
    /// (`module.package.identity-part`).
    fn printed_module(&self, module: &str) -> String {
        let table = &self.table;
        let (root, below) = module.split_once('.').unwrap_or((module, ""));
        let Some(package) = table.roots.iter().position(|r| r == root) else {
            return module.to_owned();
        };
        if package == 0 && self.single_file {
            return below.to_owned();
        }
        let ident = hd_project::package_ident(&table.packages[package]);
        if below.is_empty() {
            ident
        } else {
            format!("{ident}.{below}")
        }
    }

    /// A module's path as a panic frame names its functions
    /// (`cli.test.report.frame`): as its declarations print, without the
    /// `$tests` or `$tasks` segment of a test or task module, which no
    /// source spells, so `tests/cart.hd` is `shop.cart`.
    fn frame_module(&self, module: &str) -> String {
        self.printed_module(module)
            .split('.')
            .filter(|s| !matches!(*s, "$tests" | "$tasks"))
            .collect::<Vec<_>>()
            .join(".")
    }

    fn analyze(&self) -> bool {
        matches!(self.goal, Goal::Analyze | Goal::CheckTests)
    }

    /// Runs one scheduler task. The pool may run it inside another task's
    /// join on the same thread; [`hd_cache::task`] tells the cache so, and
    /// a claimed miss there does not wait while the outer task's claim is
    /// held (#2018).
    fn exec(&self, id: TaskId, kind: TaskKind, sp: &dyn Spawn) {
        hd_cache::task(|| self.exec_task(id, kind, sp));
    }

    /// A provider publishes its failed read before this flag. Healthy tasks
    /// do one constant-time probe; only the first failure copies a message.
    fn stop_source_error(&self) -> bool {
        if !self.host.std.has_read_errors() {
            return false;
        }
        self.source_error_reported.get_or_init(|| {
            std_source_error(self.host.std, &mut lock(&self.diags));
        });
        true
    }

    fn exec_task(&self, _id: TaskId, kind: TaskKind, sp: &dyn Spawn) {
        if self.stop_source_error() {
            return;
        }
        // A module's or unit's task is named by its path.
        let _span = hd_base::trace::span("task", || match kind {
            TaskKind::Parse(i) | TaskKind::ModulePrep(i) => {
                format!("{} {}", kind.name(), self.table.modules[i as usize].path)
            }
            TaskKind::UnitIface(i) | TaskKind::HeaderCheck(i) | TaskKind::InitOrder(i) => {
                format!("{} {}", kind.name(), self.table.units[i as usize].path)
            }
            _ => kind.name().to_owned(),
        });
        let t0 = self.host.clock.now_ns();
        let mut child_ns = 0;
        match kind {
            // module_graph has already completed every skim. UnitGraph
            // accounts for them together, so there is no per-file work.
            TaskKind::Skim(_) => {}
            TaskKind::UnitGraph => self.unit_graph(sp),
            TaskKind::UnitIface(f) => self.unit_iface(f as usize),
            TaskKind::HeaderCheck(f) => self.header_check(f as usize),
            TaskKind::InitOrder(f) => self.init_order(f as usize),
            TaskKind::Coherence => self.coherence(),
            TaskKind::ModulePrep(m) => child_ns = self.module_prep(m as usize),
            TaskKind::PackageResult => self.package_result(sp),
            TaskKind::Ext(ExtTask::Collect) => self.collect(sp),
            TaskKind::Ext(ExtTask::Link) => self.link(),
            // A file a `parse` entry says parses cleanly is not read for it.
            TaskKind::Parse(f) => {
                self.parses(f as usize);
            }
        }
        if self.host.std.has_read_errors() {
            // Do not mark a failed-input task complete: Rows owns and
            // abandons its unpublished phase claim when the run drops.
            return;
        }
        if let TaskKind::UnitIface(f) | TaskKind::HeaderCheck(f) = kind {
            self.rows.unit_done(&self.table, f as usize);
        }
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind.name()).or_default() += 1;
        *c.stage_ns.entry(kind.name()).or_default() += self
            .host
            .clock
            .now_ns()
            .saturating_sub(t0)
            .saturating_sub(child_ns);
    }

    /// Records a stage's answer. A "not implemented" answer is counted and
    /// reported as an internal `unsupported` diagnostic, in analysis too: a
    /// package whose checking stops at a construct is not a checked package.
    /// A failed internal check is counted the same way and reported as an
    /// internal error.
    fn stage<T>(&self, s: Stage, r: StageResult<T>) -> Option<T> {
        // A load failure is the input diagnostic, not an unsupported feature
        // or an internal failure caused by the missing input's metadata.
        if self.host.std.has_read_errors() {
            self.blocked(s);
            return None;
        }
        match r {
            Ok(v) => {
                self.report_lock().ok(s);
                Some(v)
            }
            Err(e) => {
                self.report_lock().not_implemented(s, &e.what);
                self.stop(s, &e);
                None
            }
        }
    }

    /// Poison in a body with no error to explain it is a compiler bug
    /// (invariant 3, `crates/hd_tir/DESIGN.md` §4.13.11). `PackageResult`
    /// asks: every header check and body of the run has reported by then,
    /// and nothing is lowered yet.
    fn settle_poison(&self) {
        let Some(path) = lock(&self.unexplained_poison).take() else {
            return;
        };
        if lock(&self.diags).has_errors() {
            return;
        }
        let what =
            format!("TIR verifier: invariant 3: poison in `{path}`, in a program without errors");
        self.stage::<()>(
            Stage::ModuleFinish,
            Err(NotImplemented::bug(Stage::ModuleFinish, what)),
        );
    }

    /// Reports the forms that the checker does not support, in a program
    /// without errors: with one, the form may be what an error left of a
    /// declaration. Asked where [`Run::settle_poison`] is.
    fn settle_unsupported(&self) {
        let left = std::mem::take(&mut *lock(&self.unsupported));
        if lock(&self.diags).has_errors() {
            return;
        }
        for e in left.into_values() {
            self.stage::<()>(Stage::Body, Err(e));
        }
    }

    /// Reports a stop at the construct, or at the sentinel span when the
    /// stage has no position: a construct this build does not support, or
    /// a compiler bug ([`NotImplemented::bug`]). A front stage's instance
    /// that failed stops every later job alike: that is one report, whose
    /// text names what failed, whichever caller it stopped first.
    fn stop(&self, s: Stage, e: &NotImplemented) {
        let ended;
        let (s, e) = match self.files.stages.ended_by(e) {
            None => (s, e),
            Some(true) => {
                ended = NotImplemented::bug(e.stage, e.what.clone());
                (e.stage, &ended)
            }
            Some(false) => return,
        };
        diagnostics::report_stop(&mut lock(&self.diags), s, e);
    }

    /// Reports collection's stop at an instantiation limit
    /// (`types.generic.instantiation-depth.error`) on the call that would
    /// exceed it, in the module that holds the calling body's source: a
    /// derive instance's is its template's ([`ProgramEnv::source_span`]).
    fn too_deep(&self, env: &Env<'_>, deep: &hd_mono::TooDeep) {
        let span = deep.at.and_then(|at| env.source_span(at)).unwrap_or(Span {
            file: FileId::from_raw(u32::MAX),
            lo: 0,
            hi: 0,
        });
        lock(&self.diags).error(Code::InstantiationTooDeep, span, &deep.message);
    }

    fn blocked(&self, s: Stage) {
        self.report_lock().blocked(s);
    }

    fn item_module(&self, item: DefId) -> Option<ModuleId> {
        self.module_nodes
            .get(&self.names().module_node(item))
            .copied()
    }

    /// Module `m`'s bindings that only their statement stores
    /// ([`crate::check::init::InitSummary::constants`]), and their digest:
    /// the summary is read once per module and run.
    ///
    /// cost: O(bindings of `m`) once, then O(1).
    fn module_constants(&self, m: usize) -> Option<&(HashSet<DefId>, Hash128)> {
        Some(self.constants.get(m)?.get_or_init(|| {
            let names = self.names();
            let set: HashSet<DefId> = match self.check[m].get() {
                Some(Some(c)) => summary_constants(&c.summary, &names)
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                _ => HashSet::default(),
            };
            let mut paths: Vec<Hash128> = set.iter().map(|&d| names.path_hash(d)).collect();
            paths.sort_stable_by_key(|h| h.0);
            let mut h = hd_base::StableHasher::new("module-constants");
            h.len(paths.len());
            for p in paths {
                h.hash(p);
            }
            (set, h.finish())
        }))
    }

    fn item_unit(&self, item: DefId) -> Option<UnitId> {
        self.item_module(item)
            .map(|m| self.table.modules[m.idx()].unit)
    }

    /// The runtime functions emitted code calls, from the table the emitter
    /// reads its calls from, and an entry's status functions.
    /// The std items a host boundary calls (`hd_mono::HostItems`).
    fn host_items(&self) -> HostItems {
        let known = self.names().known;
        HostItems {
            encode: known.host_encode,
            decode: known.host_decode,
            package_encode: known.package_encode,
            package_decode: known.package_decode,
            host_provider: known.host_provider,
            boundary: known.boundary,
        }
    }

    fn glue_items(&self) -> &hd_base::HashSet<DefId> {
        self.glue_items.get_or_init(|| {
            let names = self.names();
            let host = self.host_items();
            hd_wasm::runtime_items(self.checked(), self.report())
                .into_iter()
                .chain(ENTRY_STATUS_FNS.map(|name| (ENTRY_MODULE, name)))
                .map(|(module, name)| names.item(module, name))
                .chain([
                    host.encode,
                    host.decode,
                    host.package_encode,
                    host.package_decode,
                    host.host_provider,
                ])
                .collect()
        })
    }

    fn item_module_text(&self, item: DefId) -> std::borrow::Cow<'_, str> {
        self.item_module(item).map_or_else(
            || std::borrow::Cow::Owned(self.names().module_text(self.names().module_node(item))),
            |m| std::borrow::Cow::Borrowed(self.table.modules[m.idx()].path.as_str()),
        )
    }

    fn lookup(&self, kind: EntryKind, key: Hash128) -> Option<Vec<CacheSection>> {
        let sections = self.fetch(kind, key);
        self.count_lookup(kind, sections.is_some());
        sections
    }

    /// [`Self::lookup`]'s read, uncounted: a probe made ahead of the walk
    /// that asks for it counts when that walk takes it
    /// ([`Self::count_lookup`]), so the counts are a serial run's.
    fn fetch(&self, kind: EntryKind, key: Hash128) -> Option<Vec<CacheSection>> {
        self.host
            .store
            .get(kind, &key)
            .and_then(|bytes| cache_sections(&bytes, key, self.toolchain))
    }

    /// Counts one lookup of `kind`, a hit or a miss.
    fn count_lookup(&self, kind: EntryKind, hit: bool) {
        hd_base::work::add(hd_base::work::Counter::EntryLookups, 1);
        let mut c = lock(&self.counters);
        *if hit {
            c.hits.entry(kind.as_str())
        } else {
            c.misses.entry(kind.as_str())
        }
        .or_default() += 1;
    }

    /// [`Self::lookup`] for an entry this task computes and puts on a
    /// miss: the miss holds the store's claim, which the returned guard
    /// ends when it drops unless the entry was put by then
    /// ([`CacheStore::abandon`] keeps a completed entry's claim). So every
    /// return of the computation, an internal stop included, ends the
    /// claim (`crates/hd_cache/DESIGN.md` §5.4).
    fn lookup_owed(&self, kind: EntryKind, key: Hash128) -> Result<Vec<CacheSection>, Owed<'_>> {
        self.lookup(kind, key).ok_or(Owed {
            store: self.host.store,
            kind,
            key,
        })
    }

    fn put(&self, kind: EntryKind, key: Hash128, sections: &[&[u8]]) {
        if self.host.std.has_read_errors() {
            self.host.store.abandon(kind, &key);
            return;
        }
        let s: Vec<(u16, u32, &[u8])> = (0u16..).zip(sections).map(|(i, b)| (i, 0, *b)).collect();
        let bytes = hd_cache::encode_entry(kind, LAYOUT, key, self.toolchain, 0, &s);
        self.host.store.put(kind, &key, &bytes);
    }

    /// Decodes every module's items and TIR (a `prog_key` miss).
    fn program(&self) -> Option<&ProgramTables> {
        if let Some(p) = self.program.get() {
            return Some(p);
        }
        let names = self.names();
        let mut items = ProgramItems::default();
        items.std.cx = Some(EntryCx {
            pool: Arc::clone(&self.pool),
            paths: Arc::clone(&self.paths),
            syms: Arc::clone(&self.syms),
            known: Arc::clone(&self.known),
            build_profile: self.build_profile,
        });
        let mut bodies: HashMap<Hash128, LazyBody> = HashMap::default();
        let mut test_role_impls = Vec::new();
        for m in 0..self.table.modules.len() {
            let Some(Some(c)) = self.check[m].get() else {
                if self.table.modules[m].package != 0 || !self.builds_module(m) {
                    continue;
                }
                return None;
            };
            if c.has_errors {
                return None;
            }
            // A build takes no rows, so each checked module has its entry.
            let entry = c.entry.as_ref()?;
            if self.reads_on_first_use(m) {
                let at = u32_of(items.std.modules.len());
                items.std.by_node.insert(self.module_node(m), at);
                items.std.modules.push(StdModule {
                    m,
                    entry: Arc::clone(entry),
                    read: OnceLock::new(),
                });
                continue;
            }
            let range = item_section(entry)?;
            let test_role = self.role(m) == "test";
            let decoded = hd_iface::decode_lazy_in(&names, Arc::clone(entry), range)?.0;
            let configured = configured_bodies(&names, &decoded, self.build_profile);
            if test_role {
                for (i, def) in decoded.defs().iter().enumerate() {
                    if decoded.impl_kind(i).is_some() {
                        test_role_impls.push(*def);
                    }
                }
            }
            items.add_checked(decoded);
            // An earlier REPL input's bodies yield to this build's.
            let kept = self.is_kept(m);
            for (mut item, at) in body_index(entry)? {
                if let Some(selected) = configured.get(&item) {
                    let Some(canonical) = selected else { continue };
                    item = *canonical;
                }
                let lazy = LazyBody {
                    wire: Some((m, Arc::clone(entry), at)),
                    forms: OnceLock::new(),
                };
                if kept {
                    bodies.entry(item).or_insert(lazy);
                } else {
                    bodies.insert(item, lazy);
                }
            }
        }
        for f in 0..self.table.units.len() {
            if let Some(i) = self.iface_of(UnitId::from_raw(u32_of(f))) {
                items.add_interface(i);
            }
        }
        let mut listed = HashSet::default();
        if !test_role_impls.is_empty() {
            for f in 0..self.table.units.len() {
                if let Some(fi) = self.unit_impls(UnitId::from_raw(u32_of(f))) {
                    listed.extend(fi.table.def.iter().copied());
                }
            }
        }
        // A `tests:` block's impls are in its module's test-role entry but
        // in no unit interface, which is built without test code.
        let test_impls: Vec<&Item> = (test_role_impls.iter())
            .filter(|d| !listed.contains(*d))
            .filter_map(|d| items.get(*d))
            .collect();
        let test_impls = hd_iface::impl_table(&names, &test_impls);
        // A module cycle's runs that split a module's init: one body per
        // run (`module.init.cycle.step`).
        for cycles in self.init_runs.iter().filter_map(OnceLock::get) {
            for runs in cycles {
                let per_module = runs_per_module(runs);
                for r in runs {
                    let init = crate::check::init::default_body_def(
                        &names,
                        names.item(&r.module, "init"),
                        "init",
                    );
                    let alone = per_module.get(r.module.as_str()) == Some(&1);
                    let def = self.run_def(r, alone, &|_| init);
                    if def == init {
                        continue;
                    }
                    let Some(Some((whole, tir))) = bodies
                        .get(&names.path_hash(init))
                        .map(|b| self.decode_with(b, Some(&items)))
                    else {
                        continue;
                    };
                    let body = crate::check::init::init_segment(whole, def, r.insts.clone());
                    let mut k = hd_base::StableHasher::new("init-run");
                    k.hash(*tir);
                    k.u32(r.start);
                    k.u32(r.end);
                    bodies.insert(names.path_hash(def), LazyBody::ready(body, k.finish()));
                }
            }
        }
        items.std.known = (0..self.paths.len())
            .map(|_| std::sync::atomic::AtomicU32::new(0))
            .collect();
        let _ = self.program.set(Box::new(ProgramTables {
            items,
            supplied_rets: Mutex::new(HashMap::default()),
            supplied_families: Mutex::new(HashMap::default()),
            private_templates: OnceLock::new(),
            prelude_names: PreludeNames::default(),
            build_id: OnceLock::new(),
            bodies: Bodies {
                all: bodies,
                bad: std::sync::atomic::AtomicBool::new(false),
                own_error: Mutex::new(None),
            },
            test_impls,
            closure_reprs: Mutex::new(HashMap::default()),
            drop_impls: OnceLock::new(),
            templates: OnceLock::new(),
            probes: Mutex::default(),
            scans: Mutex::default(),
            wires: hd_base::sharded::Sharded::new(hd_sched::map_width()),
            decls: OnceLock::new(),
        }));
        self.program.get().map(AsRef::as_ref)
    }

    /// Whether module `module`'s `check` entry says it has an init body; a module with
    /// no entry may still have one in this run.
    fn entry_has_init(&self, module: &str) -> bool {
        let checked = self
            .table
            .module(module)
            .and_then(|m| self.check[m.idx()].get());
        checked.and_then(Option::as_ref).is_none_or(|c| c.has_init)
    }

    /// The path node of module `m`.
    fn module_node(&self, m: usize) -> PathId {
        let mut segments = self.table.modules[m].path.split('.');
        let package = segments.next().unwrap_or("");
        let mut node = self
            .paths
            .intern(PathId::NONE, hd_intern::PathKind::Package, package);
        for segment in segments {
            node = self
                .paths
                .intern(node, hd_intern::PathKind::Module, segment);
        }
        node
    }

    /// What keeps [`StdModules`] from finding everything in std module `m`'s entry: an
    /// item or body with a path under another module, or an impl outside the unit
    /// interface. A build reports this when it checks the module.
    fn std_entry_stray(&self, m: usize, items: &[Item], bodies: &[Written]) -> Option<String> {
        if !self.reads_on_first_use(m) {
            return None;
        }
        let node = self.module_node(m);
        let names = self.names();
        let defs = items
            .iter()
            .map(|i| i.def)
            .chain(bodies.iter().map(|b| b.item));
        for def in defs {
            if names.module_node(def) != node {
                return Some(format!("`{}`", names.path(def)));
            }
        }
        let iface = self.iface_of(self.table.modules[m].unit)?;
        for item in items
            .iter()
            .filter(|i| matches!(i.data, ItemData::Impl { .. }))
        {
            if !iface.items.defs().contains(&item.def) {
                return Some(format!("the impl `{}`", names.path(item.def)));
            }
        }
        None
    }

    /// Whether module `m`'s entry waits until something asks for it. A root module
    /// has diagnostics and tests to serve, and a session and a module-cycle init read
    /// bodies while the tables are built, so those are read at once.
    fn reads_on_first_use(&self, m: usize) -> bool {
        let module = &self.table.modules[m];
        usize::from(module.package) + 1 == self.table.packages.len()
            && module.package != 0
            && self.session.is_none()
            && self
                .init_runs
                .iter()
                .filter_map(OnceLock::get)
                .flatten()
                .flatten()
                .all(|r| r.module != module.path)
    }

    /// The TIR body of `def`, and its content hash, decoded on first use
    /// ([`Bodies`]).
    fn body_of<'p>(&self, p: &'p ProgramTables, def: DefId) -> Option<&'p (Body, Hash128)> {
        let b = self.lazy_body(p, def)?;
        // Every body the program reaches is the ownership passes' output
        // (`docs/compiler/tir-v2.md`, "Where and when the passes run"):
        // once per body, after decoding, or a std body's from the store.
        let out = match b.owned.get() {
            Some(owned) => owned.as_ref(),
            None => self.own_lazy(p, def, b),
        };
        if !self.host.render_tir.is_empty()
            && let Some((body, _)) = out
            && b.rendered.set(()).is_ok()
        {
            self.render_own(p, def, 0, body);
        }
        out
    }

    /// Body `b` of item `def` after the ownership passes, the first time a
    /// build asks: the bottom-up walk's (`own::Run::owned_bottom_up`), which
    /// owns it with its callees, or takes it from the store in dev. One the
    /// walk leaves unowned, an intrinsic's placeholder or a body the passes
    /// refuse, is decoded and owned here, and stored when owned.
    fn own_lazy<'p>(
        &self,
        p: &'p ProgramTables,
        def: DefId,
        b: &'p LazyBody,
    ) -> Option<&'p (Body, Hash128)> {
        self.owned_bottom_up(p, &[(def, TyList::EMPTY)]);
        if let Some(owned) = b.owned.get() {
            return owned.as_ref();
        }
        let Some((raw, hash)) = self.decode(b) else {
            p.bodies
                .bad
                .store(true, std::sync::atomic::Ordering::Relaxed);
            return None;
        };
        let key = self
            .owned_std_key(def, b)
            .or_else(|| self.package_owned_key(def, b));
        let mut named = None;
        let owned = b
            .owned
            .get_or_init(|| {
                let (owned, reads) = own::reading(|| self.own_body(p, raw, *hash));
                let (owned, callees) = owned?;
                if let Some(key) = key {
                    let store = own::Store {
                        key,
                        reads,
                        callees,
                    };
                    named = self.store_owned(p, (def, TyList::EMPTY), &owned, store);
                }
                Some(owned)
            })
            .as_ref();
        if let (Some((body, _)), Some(named)) = (owned, named) {
            own::keep_wire(p, body, None, named);
        }
        owned
    }

    /// The `own` fixture view's text of body `def` when `Host::render_tir`
    /// names it ([`Output::own_text`]), once: the body as collection reads
    /// it, after the ownership passes.
    /// A lifted generic local function's own body, sub-body `sub`
    /// (`pkg.tir.lift`), renders as `path#sub`.
    fn render_own(&self, p: &ProgramTables, def: DefId, sub: u16, body: &Body) {
        let item = self.names().path(def);
        if !self.renders_tir(&item) {
            return;
        }
        let path = if sub == 0 {
            item
        } else {
            format!("{item}#{sub}")
        };
        if lock(&self.own_text).contains_key(&path) {
            return;
        }
        let mut text = self.render_owned(p, body);
        if let Some(all) = &self.summaries {
            text.push_str(&own::summary_line(body, all));
        }
        let own = OwnText {
            text,
            syn: body.syn.clone(),
        };
        lock(&self.own_text).insert(path, own);
    }

    /// Body `body` after the ownership passes, as the `own` view reads it:
    /// locals and fields by name.
    fn render_owned(&self, p: &ProgramTables, body: &Body) -> String {
        let names = self.names();
        // A field by name, its type as the program's bodies hold it, with
        // no dependency map.
        let fields = |t: Ty, k: u32| -> Option<(String, Ty)> {
            let pool = names.pool;
            let (def, types) = pool.adt(t)?;
            let ItemData::Struct(fs, _) = &p.items.get(def)?.data else {
                return None;
            };
            let f = fs.get(k as usize)?;
            let argv = pool.list_items(types);
            let ft = pool.subst(f.ty, &|q: hd_types::ParamRef| {
                (q.owner == def)
                    .then(|| argv.get(q.index as usize).copied())
                    .flatten()
            });
            Some((names.text(f.name).to_owned(), pool.erase_fn_deps(ft)))
        };
        let bytes = hd_tir::wire::write_body(body, &self.pool, &self.paths, &self.syms);
        let text = tir_view::text(&names, bytes.unwrap_or_default(), &fields);
        // The function values each call may keep (`Env::kept_args`).
        let mut kept = (self.with_env(p, |env| self.stage(Stage::Collect, env.kept_args(body))))
            .unwrap_or_default();
        // The shared locals that may live in frame slots (`CaptureMode::Frame`).
        let cells: Vec<u32> = (body.cap_local.iter().zip(&body.cap_mode))
            .filter(|(_, m)| **m == hd_tir::ir::CaptureMode::Frame)
            .map(|(l, _)| l.raw())
            .collect();
        kept.retain(|&(_, v)| {
            matches!(
                names.pool.get(body.ty[v as usize]),
                TyData::Fn { .. } | TyData::Closure { .. }
            )
        });
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let call = line
                .trim_start()
                .strip_prefix('%')
                .and_then(|r| r.split_once(" = "))
                .and_then(|(k, _)| k.parse::<u32>().ok());
            if let Some(c) = call
                && kept.iter().any(|&(i, _)| i == c)
            {
                out.push_str(line);
                for &(_, v) in kept.iter().filter(|&&(i, _)| i == c) {
                    let _ = writeln!(out, "  %{c} keeps %{v}");
                }
                continue;
            }
            out.push_str(line);
            let local = line
                .strip_prefix("  local $")
                .and_then(|r| r.split(' ').next())
                .and_then(|k| k.parse::<u32>().ok());
            if let Some(k) = local.filter(|k| cells.contains(k)) {
                let _ = writeln!(out, "  frame cell [${k}]");
            }
        }
        out
    }

    /// A body, decoding its wire bytes on first use.
    fn decode<'p>(&self, b: &'p LazyBody) -> Option<&'p (Body, Hash128)> {
        self.decode_with(b, self.program.get().map(|p| &p.items))
    }

    /// [`Self::decode`] with the program's items, which say which callees
    /// take a call-site record (`fn.caller.root-package`).
    fn decode_with<'p>(
        &self,
        b: &'p LazyBody,
        items: Option<&ProgramItems>,
    ) -> Option<&'p (Body, Hash128)> {
        b.body
            .get_or_init(|| {
                let (m, entry, at) = b.wire.as_ref()?;
                let bytes = entry.get(at.clone())?;
                let mut body = hd_tir::wire::read_body(bytes, &self.pool, &self.paths, &self.syms)?;
                let mut hash = hd_tir::wire::tir_hash(bytes);
                hash = self.checked_room_calls(&mut body, hash);
                if self.fetched[usize::from(self.table.modules[*m].package)] {
                    let sites = items.is_some_and(|items| {
                        dbg::foreign_sites(&mut body, |def| {
                            items
                                .get(def)
                                .and_then(Item::fn_attrs)
                                .is_some_and(hd_iface::FnAttrs::takes_site)
                        })
                    });
                    if sites {
                        hash = dbg::key(hash);
                    }
                }
                let mut c = lock(&self.counters);
                c.bodies_decoded += 1;
                c.tir_decoded.push(self.table.modules[*m].path.clone());
                Some((body, hash))
            })
            .as_ref()
    }

    /// The scenario hold target: the held function's item, when the
    /// program checks its body. Held polls are stubbed at emission and
    /// never touch the code cache, so a held build shares nothing with
    /// an unheld one.
    fn scenario_hold(&self, p: &ProgramTables) -> Option<(DefId, bool)> {
        let (def, active) = self.scenario_hold_target()?;
        self.body_of(p, def).is_some().then_some((def, active))
    }

    /// The held declaration's identity, without querying or owning its body.
    /// The inliner asks this while ownership is already in progress.
    fn scenario_hold_target(&self) -> Option<(DefId, bool)> {
        let Goal::Scenario { entry, hold } = &self.goal else {
            return None;
        };
        let held = hold.as_ref()?;
        let def = self.names().item(
            &format!("{}.{entry}", hd_project::package_ident(&self.package)),
            &held.func,
        );
        Some((def, held.active))
    }

    /// `Collect` (`crates/hd_mono/DESIGN.md` §11.3): `prog_key`, then instances, then code
    /// keys; hits are looked up here, and only misses become `Emit` tasks.
    /// A program's roots are `main` (with its report), or for a test run
    /// each running case (`docs/compiler/engines-and-test-runner.md` §19.1).
    fn collect(&self, sp: &dyn Spawn) {
        // `InitOrder` may have found an initialization cycle.
        if lock(&self.diags).has_errors() {
            return;
        }
        let names = self.names();
        let (entry_key, roots) = match &self.goal {
            Goal::Fixture { modules } => (
                (modules.iter())
                    .map(|m| format!("{}.{m}", hd_project::package_ident(&self.package)))
                    .collect::<Vec<_>>()
                    .join(","),
                Vec::new(),
            ),
            Goal::Program { entry } | Goal::Scenario { entry, .. } => {
                let entry_module = format!("{}.{entry}", hd_project::package_ident(&self.package));
                let root = names.item(&entry_module, "main");
                (entry_module, vec![(root, String::new())])
            }
            // An input is a script: its init is the root.
            Goal::ReplInput { input } => {
                let entry_module =
                    hd_project::module_path(&self.package, &hd_project::repl_file(*input));
                let root = crate::check::init::default_body_def(
                    &names,
                    names.item(&entry_module, "init"),
                    "init",
                );
                (entry_module, vec![(root, String::new())])
            }
            Goal::Tests { module, filter } => {
                let cases: Vec<(DefId, String)> = self
                    .test_plan()
                    .into_iter()
                    .filter_map(|(m, r)| {
                        let body = r.body.as_ref().filter(|_| r.ignore.is_none())?;
                        let path = &self.table.modules[m].path;
                        Some((names.item(path, body), path.clone()))
                    })
                    .collect();
                if cases.is_empty() {
                    return;
                }
                let key = format!(
                    "test:{}:{}",
                    module.as_deref().unwrap_or("*"),
                    filter.as_deref().unwrap_or("")
                );
                (key, cases)
            }
            Goal::Engine => {
                let root = names.item(ENGINE_MODULE, "step");
                (
                    ENGINE_MODULE.to_owned(),
                    vec![(root, ENGINE_MODULE.to_owned())],
                )
            }
            Goal::Analyze | Goal::CheckTests => return,
        };
        if matches!(self.goal, Goal::Program { .. } | Goal::Scenario { .. })
            && let Some(m) = self
                .table
                .modules
                .iter()
                .position(|module| module.path == entry_key)
            && let Some((lo, hi)) = self.skim_of(m).file.private_main
        {
            let span = Span {
                file: self.table.modules[m].file,
                lo,
                hi,
            };
            lock(&self.diags).error(
                Code::MissingEntryPoint,
                span,
                &format!(
                    "`{entry_key}` has a private `main`; make it `pub` to use it as the entry point"
                ),
            );
            return;
        }
        let mut modules: Vec<(&str, Hash128)> = Vec::new();
        // std's content is in the toolchain key; a dependency's reached
        // modules count as the root's do.
        let std = self.table.packages.len() - 1;
        for (m, module) in self.table.modules.iter().enumerate() {
            let counted = module.package == 0 || usize::from(module.package) != std;
            match self.check[m].get() {
                Some(Some(c)) if counted => {
                    // A fetched module's code differs from the same module
                    // built as the user's own: its call sites are not in the
                    // root package (`fn.caller.root-package`), so its `dbg`
                    // calls print nothing (`module.dbg.dependency`).
                    let hash = if self.fetched[usize::from(module.package)] {
                        dbg::key(c.content)
                    } else {
                        c.content
                    };
                    modules.push((module.path.as_str(), hash));
                }
                _ if module.package == 0 && self.builds_module(m) => {
                    self.blocked(Stage::Collect);
                    return;
                }
                _ => {}
            }
        }
        // A scenario links different exports (`hd.cancel`) from a program
        // of the same entry, so its link key names the goal; a hold
        // changes the held call's code, so the key names it too, stub
        // variant included.
        let keyed_entry = match &self.goal {
            Goal::Scenario {
                hold: Some(held), ..
            } => format!(
                "scenario:hold={}:active={}:{}",
                held.func, held.active, entry_key
            ),
            Goal::Scenario { .. } => format!("scenario:{entry_key}"),
            Goal::Fixture { .. } => format!("fixture:{entry_key}"),
            _ => entry_key.clone(),
        };
        let keyed_entry = format!(
            "linear:checked={}:report={}:{}",
            self.checked(),
            self.report(),
            keyed_entry
        );
        let keyed_entry = self.host_contract_key.map_or_else(
            || keyed_entry.clone(),
            |k| format!("{keyed_entry}:package-host={:032x}", k.0),
        );
        // A test program that may split keys on the price it is cut at,
        // and its entry leads with the chunks' case counts.
        let keyed_entry = match self.test_chunks {
            Some(price) => format!("{keyed_entry}:chunks={}/{}", price.page, price.relink),
            None => keyed_entry,
        };
        let pkey = prog_key(
            self.toolchain,
            self.features.key(self.gates.key()),
            self.build_profile,
            &keyed_entry,
            &modules,
        );
        // A session module's link depends on the session: it is not cached.
        if !self.map_instructions
            && self.session.is_none()
            && !matches!(self.goal, Goal::Fixture { .. })
            && let Some(sections) = self.lookup(EntryKind::Link, pkey)
            && self.linked(&sections)
        {
            self.report_lock().ok(Stage::Collect);
            return;
        }
        let Some(p) = self.program() else {
            self.stage::<()>(
                Stage::Collect,
                Err(NotImplemented::bug(
                    Stage::Collect,
                    "a module's check entry did not decode",
                )),
            );
            return;
        };
        if let Goal::Fixture { modules } = &self.goal {
            self.collect_fixture(sp, p, pkey, modules);
            return;
        }
        if matches!(
            self.goal,
            Goal::Program { .. } | Goal::Scenario { .. } | Goal::Tests { .. }
        ) {
            let _ = (self.entry_roots).set(roots.iter().map(|(def, _)| *def).collect());
        }
        let init_of =
            |m: &str| crate::check::init::default_body_def(&names, names.item(m, "init"), "init");
        // A script has no `main`: its top-level statements are its module
        // initialization, and that is the whole entry behavior.
        let (main, _) = roots[0];
        // `module.entry.private-main`: only a `pub` main is the entry point.
        let public = self
            .table
            .modules
            .iter()
            .position(|module| module.path == entry_key)
            .is_none_or(|m| self.skim_of(m).file.public_main.is_some());
        let has_main = self.body_of(p, main).is_some()
            && (public || !matches!(self.goal, Goal::Program { .. } | Goal::Scenario { .. }));
        let script = match self.goal {
            Goal::Program { .. } | Goal::Scenario { .. } => !has_main,
            Goal::ReplInput { .. } => true,
            Goal::Tests { .. }
            | Goal::Engine
            | Goal::Fixture { .. }
            | Goal::Analyze
            | Goal::CheckTests => false,
        };
        let root = if script { init_of(&entry_key) } else { main };
        // A body the ownership passes refused reads as missing: say why.
        if let Some(what) = lock(&p.bodies.own_error).clone() {
            self.stage::<()>(
                Stage::Collect,
                Err(NotImplemented::bug(Stage::Collect, what)),
            );
            return;
        }
        if self.body_of(p, root).is_none() {
            let span = Span {
                file: FileId::from_raw(u32::MAX),
                lo: 0,
                hi: 0,
            };
            lock(&self.diags).error(
                Code::MissingEntryPoint,
                span,
                &format!("`{entry_key}` has no `fn main` or top-level statements"),
            );
            return;
        }
        self.with_env(p, |env| {
            let Some(mut out) =
                self.collect_roots(p, env, &entry_key, &roots, (script, root), pkey)
            else {
                return;
            };
            if let Some(price) = self.test_chunks
                && let Some((cases, chunks)) =
                    self.split_tests(p, env, &entry_key, &roots, &out, price)
            {
                let _ = self.chunk_cases.set(cases);
                let _ = self.chunk_collects.set(chunks);
            } else {
                if self.own_program(p, env, &mut out).is_none() {
                    return;
                }
                let _ = self.collect.set(Box::new(out));
            }
            sp.add(TaskKind::Ext(ExtTask::Link), &[]);
        });
    }

    /// The collection of a program whose roots are `roots` (and, for a
    /// script, its init `root`): every init their modules reach, their
    /// report functions, host providers and the runtime's items, collected
    /// from `root` (`pkg.mono.collect`). `None` once a stop is reported.
    fn collect_roots(
        &self,
        p: &ProgramTables,
        env: &Env<'_>,
        entry_key: &str,
        roots: &[(DefId, String)],
        (script, root): (bool, DefId),
        pkey: Hash128,
    ) -> Option<CollectOut> {
        let names = self.names();
        let init_of =
            |m: &str| crate::check::init::default_body_def(&names, names.item(m, "init"), "init");
        // An earlier REPL input's init ran in its own build, so it is
        // left out here (`Run::is_kept`), before its bodies are decoded.
        let kept_module = |m: &str| self.table.module(m).is_some_and(|k| self.is_kept(k.idx()));
        let has_init = |m: &str| {
            !kept_module(m) && self.entry_has_init(m) && self.body_of(p, init_of(m)).is_some()
        };
        // The init groups each root module reaches, in order, and their union.
        // Each list keeps first-reach order and a set answers membership,
        // so the groups cost the inits they list, not that times the
        // roots or the inits seen.
        let mut root_modules: Vec<String> = Vec::new();
        let mut seen_modules: HashSet<&str> = HashSet::default();
        for (_, m) in roots {
            let m: &str = if m.is_empty() { entry_key } else { m };
            if seen_modules.insert(m) {
                root_modules.push(m.to_owned());
            }
        }
        let mut all_inits: Vec<DefId> = Vec::new();
        let mut seen_inits: HashSet<DefId> = HashSet::default();
        // The entry module's own init bodies, in order: its whole init, or
        // one body per run when its module cycle's statements split it.
        // Only they may `block_on`, and a script runs them with its entry
        // providers.
        let mut own: Vec<DefId> = Vec::new();
        // A joined build's one root is its last input, whose init order
        // every input's inits are split from.
        let mut order: Vec<(DefId, &str)> = Vec::new();
        // The linear backend's runtime (crates/hd_wasm/DESIGN.md §23.16)
        // runs its module's inits first, in every root's group.
        let runtime = self.init_runtime();
        let graph = self.init_graph();
        let mut query = InitQuery::new(&graph);
        let runtime_inits: Vec<DefId> =
            match self.root_init_order(&graph, &mut query, runtime, &init_of, &has_init) {
                Ok(o) => o.into_iter().map(|(d, _)| d).collect(),
                Err(e) => {
                    self.stage::<()>(Stage::Collect, Err(e));
                    return None;
                }
            };
        all_inits.extend(&runtime_inits);
        seen_inits.extend(runtime_inits.iter().copied());
        // A test program names each unit's inits once and each group's
        // root units ([`Self::test_init_units`]); every other plan has one
        // root module.
        let tests_plan = match &self.goal {
            Goal::ReplInput { .. } if self.repl_inputs.joined => false,
            Goal::Program { .. } | Goal::ReplInput { .. } | Goal::Scenario { .. } => false,
            _ => true,
        };
        let mut test_units: Option<TestUnits<'_>> = None;
        if tests_plan {
            let units = match self.test_init_units(
                &graph,
                &mut query,
                runtime,
                &root_modules,
                &init_of,
                &has_init,
            ) {
                Ok(u) => u,
                Err(e) => {
                    self.stage::<()>(Stage::Collect, Err(e));
                    return None;
                }
            };
            for (d, module) in units.bodies.iter().flatten() {
                if seen_inits.insert(*d) {
                    all_inits.push(*d);
                    if *module == entry_key {
                        own.push(*d);
                    }
                }
            }
            test_units = Some(units);
        }
        for m in root_modules.iter().filter(|_| !tests_plan) {
            let defs = match self.root_init_order(&graph, &mut query, m, &init_of, &has_init) {
                Ok(o) => o,
                Err(e) => {
                    self.stage::<()>(Stage::Collect, Err(e));
                    return None;
                }
            };
            if self.repl_inputs.joined {
                order.clone_from(&defs);
            }
            for (d, module) in &defs {
                if seen_inits.insert(*d) {
                    all_inits.push(*d);
                    if *module == entry_key {
                        own.push(*d);
                    }
                }
            }
        }
        // A script's root is its first own body; the rest run after it.
        let root = match own.first() {
            Some(first) if script => *first,
            _ => root,
        };
        // Extra roots: the other cases, then each distinct report function.
        // `extra` keeps the order collection reports their instances in;
        // `ExtraRoots::at` maps each root to its position, so adding a root and
        // finding its instance are one probe each, not a scan of the roots.
        let mut extra = ExtraRoots::default();
        for (d, _) in &roots[1..] {
            extra.insert((*d, TyList::EMPTY));
        }
        // A scenario's cleanup function is an extra root, so its instance
        // is collected even though no case calls it.
        if matches!(self.goal, Goal::Scenario { .. }) {
            let def = names.item(entry_key, "cleanup_ran");
            if self.body_of(p, def).is_some() {
                extra.insert((def, TyList::EMPTY));
            }
        }
        let reports: Vec<Option<(DefId, TyList)>> = roots
            .iter()
            .enumerate()
            .map(|(i, (d, _))| {
                let d = if script && i == 0 { &root } else { d };
                // A REPL input reports no result. A script's result is
                // `Result[void, dyn Error]` when its top level uses `?`
                // (`module.init.script-try.reference-values`), else `void`: its entry is
                // its init.
                if matches!(self.goal, Goal::ReplInput { .. }) {
                    return None;
                }
                self.report_fn(env.ret(*d).unwrap_or(Ty::VOID))
            })
            .collect();
        for r in reports.iter().flatten() {
            extra.insert(*r);
        }
        // A host provider of a key whose trait has a `&self` or `&mut self`
        // method is installed behind a new object (req.ref.host.reference-values): one
        // `std.rt.host_provider` instance per such key of a root's row. A
        // script's or a REPL input's root is one of its init bodies.
        let mut host_refs: Vec<(Ty, (DefId, TyList))> = Vec::new();
        let mut host_ref_keys: HashSet<Ty> = HashSet::default();
        let host_provider = names.item(ENTRY_MODULE, "host_provider");
        let rooted: Vec<DefId> = std::iter::once(root)
            .chain(roots.iter().map(|(d, _)| *d))
            .chain(all_inits.iter().copied())
            .collect();
        for keys in env.root_keys(&rooted) {
            for key in keys {
                let TyData::TraitValue { .. } = self.pool.get(key) else {
                    continue;
                };
                work::root_lookup();
                if !host_ref_keys.insert(key) {
                    continue;
                }
                let r = env
                    .host_bridge(key)
                    .map_or((host_provider, self.pool.list(&[key])), |bridge| {
                        (bridge.adapter, self.pool.list(&[bridge.wire]))
                    });
                host_refs.push((key, r));
                extra.insert(r);
            }
        }
        for (module, name) in hd_wasm::runtime_items(self.checked(), self.report()) {
            let r = (names.item(module, name), TyList::EMPTY);
            if self.body_of(p, r.0).is_some() {
                extra.insert(r);
            }
        }
        let reach = phase("collect: reach");
        let collected = env.collect(collect_stage::Roots {
            entry: Some(root),
            inits: &all_inits,
            extra: &extra.roots,
            joined_inputs: self.session.is_some(),
            // A REPL input's tables serve later inputs' calls too, as
            // the link's open world does (`hd_wasm` `Facts::open_world`).
            open_world: self.session.is_some() || matches!(self.goal, Goal::ReplInput { .. }),
            held: self.scenario_hold(p).map(|(item, _)| item),
        });
        drop(reach);
        // Bodies decode as collection reaches them: a body whose bytes did
        // not decode fails the stage as a whole entry would.
        let collected = if p.bodies.bad.load(std::sync::atomic::Ordering::Relaxed) {
            Err(NotImplemented::bug(
                Stage::Collect,
                "a module's check entry did not decode",
            ))
        } else if let Some(what) = lock(&p.bodies.own_error).clone() {
            Err(NotImplemented::bug(Stage::Collect, what))
        } else {
            collected
        };
        let collected = self.stage(Stage::Collect, collected)?;
        let collected = match collected {
            Ok(c) => c,
            Err(deep) => {
                self.too_deep(env, &deep);
                return None;
            }
        };
        let key_of_extra = |r: &(DefId, TyList)| {
            extra
                .position(*r)
                .and_then(|i| collected.extra.get(i).copied())
        };
        // An init's instance, when this module runs it: a session leaves
        // out the inits earlier modules ran. The set is built once, so each
        // lookup is one probe, not a scan of every init.
        let run_inits: HashSet<Hash128> = collected.inits.iter().copied().collect();
        let key_of_init = |d: &DefId| {
            work::root_lookup();
            collected
                .table
                .get(*d, hd_mono::Sub::Body(0), TyList::EMPTY)
                .map(|id| collected.table.key[id.idx()])
                .filter(|k| run_inits.contains(k))
        };
        let entry_inits: Vec<Hash128> = own.iter().filter_map(key_of_init).collect();
        let host_refs: Vec<(Ty, Hash128)> = host_refs
            .iter()
            .filter_map(|(k, r)| key_of_extra(r).map(|h| (*k, h)))
            .collect();
        let plan = match &self.goal {
            Goal::ReplInput { .. } if self.repl_inputs.joined => {
                match self.joined_inputs(&order, &key_of_init) {
                    Ok(inputs) => Roots::Inputs(inputs),
                    Err(e) => {
                        self.stage::<()>(Stage::Collect, Err(e));
                        return None;
                    }
                }
            }
            Goal::Program { .. } | Goal::ReplInput { .. } | Goal::Scenario { .. } if script => {
                Roots::Script {
                    def: root,
                    key: collected.table.key[0],
                    own: entry_inits,
                    report: reports[0].as_ref().and_then(key_of_extra),
                }
            }
            Goal::Program { .. } => Roots::Main {
                def: root,
                key: collected.table.key[0],
                entry_inits,
                report: reports[0].as_ref().and_then(key_of_extra),
            },
            Goal::Scenario { .. } => Roots::Scenario {
                def: root,
                key: collected.table.key[0],
                entry_inits,
                report: reports[0].as_ref().and_then(key_of_extra),
                cleanup: {
                    let def = names.item(entry_key, "cleanup_ran");
                    if self.body_of(p, def).is_some() {
                        key_of_extra(&(def, TyList::EMPTY))
                    } else {
                        None
                    }
                },
            },
            _ => Roots::Tests {
                cases: roots
                    .iter()
                    .enumerate()
                    .map(|(i, (d, _))| {
                        let key = if i == 0 {
                            collected.table.key[0]
                        } else {
                            key_of_extra(&(*d, TyList::EMPTY)).unwrap_or(Hash128(0))
                        };
                        (*d, key, reports[i].as_ref().and_then(key_of_extra))
                    })
                    .collect(),
                units: test_units.as_ref().map_or_else(Vec::new, |u| {
                    u.bodies
                        .iter()
                        .map(|ds| ds.iter().filter_map(|(d, _)| key_of_init(d)).collect())
                        .collect()
                }),
                deps: test_units
                    .as_ref()
                    .map_or_else(Vec::new, |u| u.deps.clone()),
                groups: test_units.map_or_else(Vec::new, |u| u.groups),
            },
        };
        let order = collected.table.content_order();
        Some(CollectOut {
            collected,
            order,
            prog_key: pkey,
            roots: plan,
            host_refs,
        })
    }

    /// A test program's chunks (`docs/compiler/engines-and-test-runner.md`
    /// §19.1, `chunks::partition`): each chunk's number of running cases and
    /// its collection from its own cases' roots, or `None` when the cases
    /// stay one program. `full` is the collection of every case, whose reach
    /// graph places the cuts. The whole-program ownership pass runs once,
    /// over `full`'s instances, before any chunk links: its facts are the
    /// run's, which every chunk's emission reads at both ends of a call.
    /// Cost: the graph is linear in `full`, built only when the cases times
    /// its instances can pay for a chunk; the cuts are linear in the
    /// chunks' reach sets; each chunk collects from the owned bodies the run
    /// already holds.
    fn split_tests(
        &self,
        p: &ProgramTables,
        env: &Env<'_>,
        entry_key: &str,
        roots: &[(DefId, String)],
        full: &CollectOut,
        price: ChunkPrice,
    ) -> Option<(Vec<u32>, Vec<CollectOut>)> {
        let Roots::Tests {
            cases,
            units,
            deps,
            groups,
        } = &full.roots
        else {
            return None;
        };
        let table = &full.collected.table;
        if cases.len() != roots.len() || !price.may_split(cases.len(), table.key.len()) {
            return None;
        }
        let _span = phase("collect: chunks");
        let graph = chunks::Program::new(&full.collected, units, deps, groups);
        // Every chunk's runtime and host providers.
        let names = self.names();
        let base: Vec<u32> = hd_wasm::runtime_items(self.checked(), self.report())
            .into_iter()
            .filter_map(|(module, name)| {
                table.get(
                    names.item(module, name),
                    hd_mono::Sub::Body(0),
                    TyList::EMPTY,
                )
            })
            .map(|id| table.key[id.idx()])
            .chain(full.host_refs.iter().map(|(_, k)| *k))
            .filter_map(|k| graph.instance(k))
            .collect();
        // Each case's roots: its body, its report and its module's group,
        // numbered as `collect_roots` numbers the groups.
        let mut group_of: HashMap<&str, usize> = HashMap::default();
        let mut flat: Vec<u32> = Vec::with_capacity(3 * cases.len());
        let mut at: Vec<(u32, std::ops::Range<usize>)> = Vec::with_capacity(cases.len());
        for ((_, key, report), (_, module)) in cases.iter().zip(roots) {
            let module = if module.is_empty() { entry_key } else { module };
            let fresh = group_of.len();
            let j = *group_of.entry(module).or_insert(fresh);
            let lo = flat.len();
            flat.extend(graph.instance(*key));
            flat.extend(report.and_then(|r| graph.instance(r)));
            flat.push(graph.group(j));
            at.push((u32_of(j), lo..flat.len()));
        }
        let split: Vec<chunks::Case<'_>> = at
            .iter()
            .map(|(module, r)| chunks::Case {
                module: *module,
                roots: &flat[r.clone()],
            })
            .collect();
        let cuts = chunks::partition(&graph.reach, &base, &split, price);
        if cuts.is_empty() {
            return None;
        }
        {
            let c = &full.collected;
            let _span = phase("link: own program");
            env.own_program(
                full.order
                    .iter()
                    .filter_map(|&id| self.collected_body(p, c, id)),
            )
            // The program linked whole stops at the same calls, and says so.
            .ok()?;
        }
        let bounds: Vec<(usize, usize)> = std::iter::once(0)
            .chain(cuts.iter().copied())
            .zip(cuts.iter().copied().chain(std::iter::once(roots.len())))
            .collect();
        let collected = hd_sched::par_map(&bounds, |&(lo, hi)| {
            self.with_env(p, |env| {
                let roots = &roots[lo..hi];
                let mut c = self.collect_roots(
                    p,
                    env,
                    entry_key,
                    roots,
                    (false, roots[0].0),
                    full.prog_key,
                )?;
                // The whole program's pass ran over the full collection.
                c.collected
                    .decide_lending(&|item, args| env.program_lent(env.node(item, args)));
                Some(c)
            })
        });
        let collected: Vec<CollectOut> = collected.into_iter().collect::<Option<_>>()?;
        let counts = bounds.iter().map(|&(lo, hi)| u32_of(hi - lo)).collect();
        Some((counts, collected))
    }

    /// Roots the case's declarations at their declared types. It is not an
    /// executable: no Termination conversion or host providers are installed.
    #[cfg(feature = "fixtures")]
    fn collect_fixture(
        &self,
        sp: &dyn Spawn,
        p: &ProgramTables,
        pkey: Hash128,
        modules: &[String],
    ) {
        let names = self.names();
        let paths = self.fixture_modules();
        let module_nodes: HashSet<PathId> = paths.iter().map(|m| names.module(m)).collect();
        self.with_env(p, |env| {
            let mut heads = Vec::new();
            let mut types = Vec::new();
            for (m, data) in self
                .table
                .modules
                .iter()
                .enumerate()
                .filter(|(_, m)| paths.contains(&m.path))
            {
                let src = self.src(m);
                for (name, node) in src.declarations() {
                    let def = names.item(&data.path, name);
                    let Some(item) = p.items.get(def) else {
                        continue;
                    };
                    if !matches!(item.data, ItemData::Struct(_, _)) || !item.generics.is_empty() {
                        continue;
                    }
                    types.push(
                        (self.pool).intern_ty(&TyData::Adt(AdtId::Declared(def), TyList::EMPTY)),
                    );
                    let file = self.table.files[data.file.idx()].clone();
                    heads.push((names.path(def), file, src.span(node)));
                }
            }
            let Some(layouts) = self.stage(Stage::Collect, env.type_layouts(&types)) else {
                return;
            };
            let mut layouts: Vec<FixtureLayout> = (heads.into_iter().zip(layouts))
                .map(|((item, file, span), layout)| FixtureLayout {
                    item,
                    file,
                    lo: span.lo,
                    hi: span.hi,
                    layout,
                })
                .collect();
            layouts.sort_stable_by(|a, b| a.item.cmp(&b.item));
            let _ = self.fixture_layouts.set(layouts);
            // Every declaration the program holds, by its slot, without
            // reading a record first.
            let mut definitions: Vec<DefId> = (p.items.slots.iter().enumerate())
                .filter(|(_, slot)| slot.is_some())
                .map(|(def, _)| DefId::from_raw(u32_of(def)))
                .filter(|def| {
                    module_nodes.contains(&names.module_node(*def))
                        && p.items.get(*def).is_some_and(|item| item.sig().is_some())
                        && self
                            .body_of(p, *def)
                            .is_some_and(|b| b.0.kind == hd_tir::ir::BodyKind::Fn)
                })
                .collect();
            definitions.sort_stable_by_key(|d| names.path(*d));
            let generic = |d: DefId| {
                p.items
                    .get(d)
                    .expect("fixture definition")
                    .sig()
                    .is_some_and(|s| !s.generics.is_empty())
                    || env.parent(d).is_some_and(|(_, n)| n != 0)
            };
            let mut roots: Vec<(DefId, TyList)> = definitions
                .iter()
                .copied()
                .filter(|d| !generic(*d))
                .map(|d| (d, TyList::EMPTY))
                .collect();
            // Code generation can introduce allocator/count calls even when the
            // source has none. Their bodies are collected but retained only when
            // the emitted fixture reaches them.
            for (m, n) in hd_wasm::runtime_items(self.checked(), self.report()) {
                let d = names.item(m, n);
                if self.body_of(p, d).is_some() {
                    roots.push((d, TyList::EMPTY));
                }
            }
            let init_of = |m: &str| {
                crate::check::init::default_body_def(&names, names.item(m, "init"), "init")
            };
            let has_init =
                |m: &str| self.entry_has_init(m) && self.body_of(p, init_of(m)).is_some();
            // The runtime's inits first, then each module's; a set drops the
            // ones two reach.
            let graph = self.init_graph();
            let mut query = InitQuery::new(&graph);
            let mut inits = Vec::new();
            let mut seen: HashSet<DefId> = HashSet::default();
            let runtime = self.init_runtime();
            let package = hd_project::package_ident(&self.package);
            let own: Vec<String> = modules.iter().map(|m| format!("{package}.{m}")).collect();
            for m in std::iter::once(runtime).chain(own.iter().map(String::as_str)) {
                let Some(order) = self.stage(
                    Stage::Collect,
                    self.root_init_order(&graph, &mut query, m, &init_of, &has_init),
                ) else {
                    return;
                };
                inits.extend(
                    order
                        .into_iter()
                        .map(|(d, _)| d)
                        .filter(|d| seen.insert(*d)),
                );
            }
            let result = env.collect(collect_stage::Roots {
                entry: None,
                inits: &inits,
                extra: &roots,
                joined_inputs: false,
                open_world: false,
                held: None,
            });
            let result = if p.bodies.bad.load(std::sync::atomic::Ordering::Relaxed) {
                Err(NotImplemented::bug(
                    Stage::Collect,
                    "a module's check entry did not decode",
                ))
            } else if let Some(what) = lock(&p.bodies.own_error).clone() {
                Err(NotImplemented::bug(Stage::Collect, what))
            } else {
                result
            };
            let Some(result) = self.stage(Stage::Collect, result) else {
                return;
            };
            let collected = match result {
                Ok(c) => c,
                Err(deep) => {
                    self.too_deep(env, &deep);
                    return;
                }
            };
            // Which declaration slots have an instance: one pass over the
            // instances, then one read per definition. A std instance, as the
            // runtime's allocator, lies past the program's slots and is no
            // definition of the case.
            let mut present = vec![false; p.items.slots.len()];
            for d in &collected.table.item {
                crate::work::root_lookup();
                if let Some(x) = present.get_mut(d.raw() as usize) {
                    *x = true;
                }
            }
            let mut notes = Vec::new();
            for d in definitions {
                crate::work::root_lookup();
                if generic(d) && !present[d.raw() as usize] {
                    notes.push(format!(
                        "skipped {}: no concrete instantiation named by the case",
                        names.path(d)
                    ));
                }
                // A generic local function nothing instantiates has no
                // instance (`pkg.tir.lift`): its checker's body names it.
                // Cost: one pass over each definition's checker's body.
                if let Some((body, _)) = self.lazy_body(p, d).and_then(|b| self.decode(b)) {
                    let mut instantiated = vec![false; body.sub_root.len()];
                    for i in 0..body.len() {
                        if body.is_instantiation(i)
                            && let Some(x) = instantiated.get_mut(body.data[i][0] as usize)
                        {
                            *x = true;
                        }
                    }
                    for (sub, made) in instantiated.into_iter().enumerate() {
                        if body.sub_is_generic(sub) && !made {
                            notes.push(format!(
                                "skipped {}#{sub}: no concrete instantiation named by the case",
                                names.path(d)
                            ));
                        }
                    }
                }
            }
            notes.sort_stable();
            let _ = self.fixture_notes.set(notes);
            let keep = collected
                .table
                .item
                .iter()
                .enumerate()
                .filter(|(_, d)| module_nodes.contains(&names.module_node(**d)))
                .map(|(i, _)| collected.table.key[i])
                .collect();
            let order = collected.table.content_order();
            let mut out = CollectOut {
                collected,
                order,
                prog_key: pkey,
                roots: Roots::Fixture(keep),
                host_refs: Vec::new(),
            };
            if self.own_program(p, env, &mut out).is_none() {
                return;
            }
            let _ = self.collect.set(Box::new(out));
            sp.add(TaskKind::Ext(ExtTask::Link), &[]);
        });
    }

    #[cfg(not(feature = "fixtures"))]
    fn collect_fixture(&self, _: &dyn Spawn, _: &ProgramTables, _: Hash128, _: &[String]) {
        self.stage::<()>(
            Stage::Collect,
            Err(NotImplemented::new(
                Stage::Collect,
                "fixture emission requires hd_driver's fixtures feature",
            )),
        );
    }

    /// The `check` role of module `m`: a test run, and `hd check --tests`,
    /// check the package's modules with their `tests:` blocks, into
    /// separate entries when a block is present.
    fn role(&self, m: usize) -> &'static str {
        if matches!(self.goal, Goal::Tests { .. } | Goal::CheckTests)
            && self.table.modules[m].package == 0
        {
            "test"
        } else {
            ROLE
        }
    }

    /// The keys the runner binds for a test case of module `m`: the
    /// test profile's `TestRunner` for every case
    /// (`module.testing.runner-provider`), which is all a unit test case
    /// gets (`module.testing.unit-row.test-runner`); an integration test
    /// case also gets the host capability traits of the run's profile
    /// (`module.testing.integration-row`, `module.testing.profile`). The kind decides (`module.testing.kind-decides`).
    fn runner_keys(&self, m: usize) -> Vec<DefId> {
        let module = &self.table.modules[m];
        let integration = module.role == Role::Test
            && self
                .table
                .sources
                .get(module.file.idx())
                .is_some_and(|(_, file)| hd_project::Root::of(file).0 == hd_project::Root::Test);
        let names = self.names();
        let mut defs = vec![names.known.test_runner];
        if integration {
            defs.extend(&self.test_traits);
        }
        defs
    }

    /// The selected registrations of a test run, in content order: module
    /// order, then registration order (§19.2). `--filter` keeps the names
    /// that contain it (`cli.test.filter`), and an `it_each` call whose row
    /// names `name[i]` may contain it.
    fn test_plan(&self) -> Vec<(usize, crate::check::tests::TestReg)> {
        let Goal::Tests { module, filter } = &self.goal else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (m, md) in self.table.modules.iter().enumerate() {
            if md.package != 0 || module.as_ref().is_some_and(|x| *x != md.path) {
                continue;
            }
            for r in self.regs[m].get().into_iter().flatten() {
                // A row name `name[i]` selects its `it_each` case, whose
                // rows the runner selects by name.
                let row_of = |f: &str| {
                    r.kind == "it_each"
                        && f.rsplit_once('[').is_some_and(|(n, _)| r.name.ends_with(n))
                };
                if filter
                    .as_ref()
                    .is_none_or(|f| r.name.contains(f.as_str()) || row_of(f))
                {
                    out.push((m, r.clone()));
                }
            }
        }
        out
    }

    /// Each body of the test plan, by its stable item path, with its
    /// case's registered name: what a panic frame in the body names.
    fn test_bodies(&self) -> Vec<(String, String)> {
        let names = self.names();
        self.test_plan()
            .into_iter()
            .filter_map(|(m, r)| {
                let body = r.body.as_ref()?;
                let item = names.item(&self.table.modules[m].path, body);
                Some((names.path(item), r.name))
            })
            .collect()
    }

    /// The test plan as `Output::tests` lists it: running cases get their
    /// numbers for `hd.test(i, ctx)` and `hd.test.init(j)`, in the order
    /// `collect` roots them, each in its chunk's program.
    fn test_cases(&self) -> Vec<TestCase> {
        // Each chunk's running cases, which number from 0 in each.
        let counts = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
        let (mut chunk, mut left) = (0, counts.first().copied().unwrap_or(u32::MAX));
        // Each module's init number, by its first running case.
        let mut modules: HashMap<usize, u32> = HashMap::default();
        let mut next = 0u32;
        let mut out = Vec::new();
        for (m, r) in self.test_plan() {
            let run = if r.body.is_some() && r.ignore.is_none() {
                if left == 0 {
                    chunk += 1;
                    left = counts.get(chunk).copied().unwrap_or(u32::MAX);
                    modules.clear();
                    next = 0;
                }
                left -= 1;
                let fresh = u32_of(modules.len());
                let j = *modules.entry(m).or_insert(fresh);
                next += 1;
                Some((next - 1, j))
            } else {
                None
            };
            // The skim's newlines place the case without the text.
            let line = if let Some(lines) = &self.skim_of(m).file.newlines {
                lines.partition_point(|&n| n < r.at) + 1
            } else {
                let text = &self.texts[m];
                let upto = text.get(..r.at as usize).unwrap_or("");
                upto.matches('\n').count() + 1
            };
            out.push(TestCase {
                module: self.table.modules[m].path.clone(),
                file: self.table.files.get(m).cloned().unwrap_or_default(),
                line: u32_of(line),
                name: r.name,
                kind: r.kind,
                ignore: r.ignore,
                expect_panic: r.expect_panic,
                unsupported: r.unsupported,
                run,
                chunk: u32_of(chunk),
            });
        }
        out
    }

    /// The `std.rt.entry` function that turns a root's result into its exit
    /// status (module.entry.exit-report), or `None` for `void`: the
    /// `Error` form for a `Result` (its cause chain is printed; its error
    /// type implements `Error` by module.entry.termination.result).
    fn report_fn(&self, ret: Ty) -> Option<(DefId, TyList)> {
        let pool = &self.pool;
        let names = self.names();
        if ret == Ty::VOID || ret == Ty::NEVER {
            return None;
        }
        let rt = |n: &str| names.item(ENTRY_MODULE, n);
        let [status, status_error, status_dyn_ref] = ENTRY_STATUS_FNS;
        let known = &self.known;
        let Some((def, args)) = pool.adt(ret) else {
            return Some((rt(status), pool.list(&[ret])));
        };
        if def != known.result {
            return Some((rt(status), pool.list(&[ret])));
        }
        let a = pool.list_items(args);
        let (ok, err) = (a[0], a[1]);
        let error = known.error;
        let reference = match pool.get(err) {
            TyData::Ref { inner, .. } => Some(inner),
            _ => None,
        };
        if reference.is_some_and(
            |inner| matches!(pool.get(inner), TyData::TraitValue { def, .. } if def == error),
        ) {
            Some((rt(status_dyn_ref), pool.list(&[ok])))
        } else {
            Some((rt(status_error), args))
        }
    }

    /// The inputs a joined build runs ([`Packages::inputs_from`]). `order`
    /// is the init order its last input reaches. Each init goes to the
    /// first input whose uses reach its module, so it runs when it ran as
    /// the session first ran its inputs one at a time
    /// (`module.init.cycle.once`). Its place among that input's inits is
    /// the same too: an input's init order is the last one's, cut to the
    /// modules the input reaches.
    fn joined_inputs(
        &self,
        order: &[(DefId, &str)],
        key_of: &dyn Fn(&DefId) -> Option<Hash128>,
    ) -> hd_base::StageResult<Vec<JoinedInput>> {
        // Each module's first input, by its place in `inputs`: a module is
        // walked once, when the first input reaches it.
        let repl = &self.repl_inputs;
        let inputs: Vec<(u32, usize)> = repl
            .sorted
            .iter()
            .filter(|(n, _)| repl.builds(*n))
            .copied()
            .collect();
        let mut owner: Vec<Option<usize>> = vec![None; self.table.modules.len()];
        for (i, &(_, m)) in inputs.iter().enumerate() {
            let mut stack = vec![m];
            while let Some(x) = stack.pop() {
                if owner[x].is_none() {
                    owner[x] = Some(i);
                    stack.extend(self.use_edges(x));
                }
            }
        }
        // One pass over `order` deals each init to its module's input, so
        // the split costs the inits plus the inputs, not their product.
        let mut inits: Vec<Vec<Hash128>> = vec![Vec::new(); inputs.len()];
        let mut own: Vec<Vec<(DefId, Hash128)>> = vec![Vec::new(); inputs.len()];
        for (d, module) in order {
            let Some((m, i)) = self
                .table
                .module(module)
                .and_then(|k| Some((k.idx(), owner[k.idx()]?)))
            else {
                continue;
            };
            if let Some(k) = key_of(d) {
                inits[i].push(k);
                if m == inputs[i].1 {
                    own[i].push((*d, k));
                }
            }
        }
        crate::work::init_order_steps(order.len() + inputs.len());
        let mut out = Vec::with_capacity(inputs.len());
        for ((&(number, _), inits), own) in inputs.iter().zip(inits).zip(own) {
            let Some(&(def, key)) = own.first() else {
                return Err(NotImplemented::new(
                    Stage::Collect,
                    "a joined REPL input without its own init",
                ));
            };
            out.push(JoinedInput {
                number,
                def,
                key,
                inits,
                own: own.into_iter().map(|(_, k)| k).collect(),
            });
        }
        Ok(out)
    }

    /// The program's module cycles (`module.init.cycle`) and one global
    /// initialization order over them, built once per collect: each cycle
    /// after the cycles it uses (`module.init.cycle.once`), ties by the
    /// least module identity (`module.init.cycle.ready-order`). Every
    /// root's order is this one restricted to the cycles the root reaches:
    /// a cycle ready in the restriction is ready in the whole graph, since
    /// it uses only reached cycles, so the least-identity choice is the
    /// same in both. One pass over the use graph: Tarjan's components,
    /// then Kahn's order with a heap keyed by each cycle's least identity.
    /// Cost: O(modules + uses) for the edges and components, plus
    /// O(cycles log cycles + edges log edges) for the heap and the
    /// deduplicated cycle edges.
    fn init_graph(&self) -> InitGraph {
        let n = self.table.modules.len();
        let edges: Vec<Vec<usize>> = (0..n).map(|m| self.use_edges(m)).collect();
        let starts: Vec<usize> = (0..n).collect();
        let (cycles, comp) = strongly_connected(&edges, &starts);
        let mut steps = n + cycles.len();
        let deps: Vec<Vec<usize>> = cycles
            .iter()
            .enumerate()
            .map(|(c, ms)| {
                let mut d: Vec<usize> = ms
                    .iter()
                    .flat_map(|m| &edges[*m])
                    .map(|w| comp[*w])
                    .filter(|x| *x != c)
                    .collect();
                steps += d.len();
                d.sort_stable();
                d.dedup();
                d
            })
            .collect();
        let name: Vec<&str> = cycles
            .iter()
            .map(|ms| {
                ms.iter()
                    .map(|m| self.table.modules[*m].path.as_str())
                    .min()
                    .unwrap_or("")
            })
            .collect();
        // Each cycle's count of dependencies not yet ordered, and the
        // cycles that wait on it; the ready cycles by least identity.
        let mut waiting: Vec<usize> = deps.iter().map(Vec::len).collect();
        let mut users: Vec<Vec<usize>> = vec![Vec::new(); cycles.len()];
        for (c, ds) in deps.iter().enumerate() {
            for &d in ds {
                users[d].push(c);
            }
        }
        let mut ready: std::collections::BinaryHeap<std::cmp::Reverse<(&str, usize)>> = (0..cycles
            .len())
            .filter(|c| waiting[*c] == 0)
            .map(|c| std::cmp::Reverse((name[c], c)))
            .collect();
        let mut pos = vec![0; cycles.len()];
        let mut next_pos = 0;
        while let Some(std::cmp::Reverse((_, c))) = ready.pop() {
            pos[c] = next_pos;
            next_pos += 1;
            for &u in &users[c] {
                waiting[u] -= 1;
                if waiting[u] == 0 {
                    ready.push(std::cmp::Reverse((name[u], u)));
                }
            }
        }
        crate::work::init_order_steps(steps);
        InitGraph {
            comp,
            cycles,
            deps,
            pos,
        }
    }

    /// The init bodies a program root module `entry` reaches, in
    /// initialization order ([`reached_cycles`]). A test run also
    /// initializes the modules its `tests:` block uses
    /// (`module.init.tests`): those uses make no edge of the use graph
    /// (`module.cycle.test-code`), so they are further roots, and the union
    /// of what the roots reach runs in the one ready order
    /// (`module.init.cycle.ready-order`).
    fn root_init_order<'a>(
        &'a self,
        graph: &InitGraph,
        query: &mut InitQuery<'a>,
        entry: &str,
        init_of: &dyn Fn(&str) -> DefId,
        has_init: &dyn Fn(&str) -> bool,
    ) -> hd_base::StageResult<Vec<(DefId, &'a str)>> {
        let roots = self.init_roots(entry);
        let mut out = Vec::new();
        for c in reached_cycles(graph, query, &roots) {
            out.extend_from_slice(self.cycle_bodies_once(graph, query, c, init_of, has_init)?);
        }
        Ok(out)
    }

    /// The modules a root module `entry`'s initialization starts from:
    /// itself, and in a test run the modules its `tests:` block uses
    /// (`module.init.tests`; [`Self::root_init_order`]).
    fn init_roots(&self, entry: &str) -> Vec<usize> {
        let Some(m) = self.table.module(entry).map(ModuleId::idx) else {
            return Vec::new();
        };
        let mut roots = vec![m];
        // The runtime's inits include those of every module whose functions
        // emitted code calls (`hd_wasm::runtime_items`), as std.rt.loan,
        // which no hd code uses.
        if entry == self.init_runtime() {
            for (path, _) in hd_wasm::runtime_items(self.checked(), self.report()) {
                if let Some(id) = self.table.module(path).map(ModuleId::idx)
                    && !roots.contains(&id)
                {
                    roots.push(id);
                }
            }
        }
        if matches!(self.goal, Goal::Tests { .. }) && self.role(m) == "test" {
            roots.extend(
                self.skim_of(m)
                    .test_uses
                    .iter()
                    .filter_map(|u| self.table.module_of_use(u))
                    .map(ModuleId::idx),
            );
        }
        roots
    }

    /// The init bodies of cycle `c` ([`Self::cycle_bodies`]), computed
    /// once per collect.
    fn cycle_bodies_once<'q, 'a>(
        &'a self,
        graph: &InitGraph,
        query: &'q mut InitQuery<'a>,
        c: usize,
        init_of: &dyn Fn(&str) -> DefId,
        has_init: &dyn Fn(&str) -> bool,
    ) -> hd_base::StageResult<&'q [(DefId, &'a str)]> {
        if query.bodies[c].is_none() {
            let bodies = self.cycle_bodies(graph, query, c, init_of, has_init)?;
            query.bodies[c] = Some(bodies);
        }
        Ok(query.bodies[c].as_deref().unwrap_or_default())
    }

    /// A test program's init units ([`hd_wasm::Entry::Tests`]): every
    /// cycle some test module's group reaches, each once, the runtime's
    /// first (`crates/hd_wasm/DESIGN.md` §23.16) and then the rest in the
    /// global order, with each unit's direct dependencies and each group's
    /// root units. A group's run order is its reached units by number:
    /// the runtime's, then the global order restricted to the rest.
    /// Cost: O(cycles + edges + roots) plus a sort of the reached cycles,
    /// where a list per group cost O(groups x reached).
    fn test_init_units<'a>(
        &'a self,
        graph: &InitGraph,
        query: &mut InitQuery<'a>,
        runtime: &str,
        root_modules: &[String],
        init_of: &dyn Fn(&str) -> DefId,
        has_init: &dyn Fn(&str) -> bool,
    ) -> hd_base::StageResult<TestUnits<'a>> {
        let runtime_roots: Vec<usize> = self
            .table
            .module(runtime)
            .map(ModuleId::idx)
            .into_iter()
            .collect();
        let first = reached_cycles(graph, query, &runtime_roots);
        let group_roots: Vec<Vec<usize>> =
            root_modules.iter().map(|m| self.init_roots(m)).collect();
        let all: Vec<usize> = group_roots.iter().flatten().copied().collect();
        let rest = reached_cycles(graph, query, &all);
        let mut unit_of = vec![u32::MAX; graph.cycles.len()];
        let mut order: Vec<usize> = Vec::with_capacity(first.len() + rest.len());
        for c in first.into_iter().chain(rest) {
            if unit_of[c] == u32::MAX {
                unit_of[c] = u32_of(order.len());
                order.push(c);
            }
        }
        let deps = order
            .iter()
            .map(|c| graph.deps[*c].iter().map(|d| unit_of[*d]).collect())
            .collect();
        let groups = group_roots
            .iter()
            .map(|ms| {
                let mut g: Vec<u32> = runtime_roots
                    .iter()
                    .chain(ms)
                    .map(|m| unit_of[graph.comp[*m]])
                    .collect();
                g.sort_stable();
                g.dedup();
                g
            })
            .collect();
        let mut bodies = Vec::with_capacity(order.len());
        for c in order {
            bodies.push(
                self.cycle_bodies_once(graph, query, c, init_of, has_init)?
                    .to_vec(),
            );
        }
        Ok(TestUnits {
            bodies,
            deps,
            groups,
        })
    }

    /// The init bodies of cycle `c`, in order, each with its module's path.
    fn cycle_bodies<'a>(
        &'a self,
        graph: &InitGraph,
        query: &mut InitQuery<'a>,
        c: usize,
        init_of: &dyn Fn(&str) -> DefId,
        has_init: &dyn Fn(&str) -> bool,
    ) -> hd_base::StageResult<Vec<(DefId, &'a str)>> {
        let mut paths: Vec<&'a str> = graph.cycles[c]
            .iter()
            .map(|m| self.table.modules[*m].path.as_str())
            .filter(|p| has_init(p))
            .collect();
        paths.sort_stable();
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let unit = self.table.modules[graph.cycles[c][0]].unit.idx();
        if query.indexed.insert(unit) {
            // A unit's cycle runs, by the cycle of their first module.
            for runs in self.init_runs[unit].get().into_iter().flatten() {
                if let Some(m) = runs.first().and_then(|r| self.table.module(&r.module)) {
                    query.runs_of.insert(graph.comp[m.idx()], runs);
                }
            }
        }
        let Some(&runs) = query.runs_of.get(&c) else {
            // A cycle of one module runs its whole init in source order
            // (`module.init.source-order-single`).
            if let [p] = paths[..] {
                return Ok(vec![(init_of(p), p)]);
            }
            return Err(NotImplemented::new(
                Stage::Collect,
                "a module cycle without its init order",
            ));
        };
        let per_module = runs_per_module(runs);
        Ok(runs
            .iter()
            .map(|r| {
                let alone = per_module.get(r.module.as_str()) == Some(&1);
                (self.run_def(r, alone, init_of), r.module.as_str())
            })
            .collect())
    }

    /// The body that runs `r`, one of a cycle's runs: its module's whole
    /// init when it is the module's one run (`alone`), else the run's own
    /// body.
    fn run_def(&self, r: &InitRun, alone: bool, init_of: &dyn Fn(&str) -> DefId) -> DefId {
        let init = init_of(&r.module);
        if alone {
            return init;
        }
        self.names().member(
            init,
            hd_intern::PathKind::Hidden,
            &format!("run{}", r.start),
        )
    }

    /// Read checked signatures after the task graph on cold and warm runs.
    /// Manifest checks must not depend on imports that dead-code removal kept.
    fn entry_capabilities(&self) -> Vec<EntryCapability> {
        let names = self.names();
        let mut out = Vec::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            let Some(Some(checked)) = self.check[m].get() else {
                continue;
            };
            // Only an entry module or one with test bodies is parsed: a
            // warm run reads no other module's text (`crates/hd_cache/DESIGN.md` §5.5),
            // and decodes no other module's items.
            let regs = self.regs[m].get().map_or(&[][..], Vec::as_slice);
            if checked.has_errors || !self.capabilities_read(m, regs) {
                continue;
            }
            let entry = self.entry_module(m) && module.role != Role::Test;
            let Some(sections) = checked.entry.as_deref().and_then(split_sections) else {
                continue;
            };
            let Some(items) = sections
                .get(2)
                .and_then(|b| hd_iface::decode_items(&names, b))
            else {
                continue;
            };
            let at = |(lo, hi): (u32, u32)| Span {
                file: module.file,
                lo,
                hi,
            };
            let mut entries = Vec::new();
            if entry {
                let facts = self.entry_facts(m);
                let main = names.item(&module.path, "main");
                if let Some((head, row)) = facts.main {
                    let entry = if module.role == Role::Task {
                        CapabilityEntry::Task
                    } else {
                        CapabilityEntry::Main
                    };
                    entries.push((main, at(row.unwrap_or(head)), entry, row.is_some()));
                }
                if module.role == Role::Task {
                    let init = crate::check::init::default_body_def(
                        &names,
                        names.item(&module.path, "init"),
                        "init",
                    );
                    if let Some(statement) = facts.init {
                        self.capabilities_for_keys(
                            self.entry_init_keys(init),
                            at(statement),
                            &CapabilityEntry::Task,
                            false,
                            &mut out,
                        );
                    }
                }
            }
            for registration in self.regs[m].get().into_iter().flatten() {
                if let Some(body) = &registration.body {
                    let span = at((
                        registration.at,
                        registration.at + u32_of(registration.kind.len()),
                    ));
                    entries.push((
                        names.item(&module.path, body),
                        span,
                        CapabilityEntry::Test(registration.name.clone()),
                        false,
                    ));
                }
            }
            for (def, span, entry, written_row) in entries {
                if let Some(item) = items.0.iter().find(|i| i.def == def)
                    && let ItemData::Fn(sig, _) = &item.data
                {
                    self.capabilities_for_keys(
                        self.pool.row_data(sig.row).keys,
                        span,
                        &entry,
                        written_row,
                        &mut out,
                    );
                }
            }
        }
        out.sort_stable_by(|a, b| {
            (a.span.file.raw(), a.span.lo, &a.selectors).cmp(&(
                b.span.file.raw(),
                b.span.lo,
                &b.selectors,
            ))
        });
        out
    }

    /// Module `m`'s [`skims::EntryFacts`]: its skim's, else from its parse,
    /// kept in the skim for the next run.
    fn entry_facts(&self, m: usize) -> skims::EntryFacts {
        let skim = Arc::clone(&self.skim_of(m).file);
        if let Some(facts) = skim.entry.get() {
            return facts.clone();
        }
        let src = self.src(m);
        let span = |node| {
            let s = src.span(node);
            (s.lo, s.hi)
        };
        let facts = skims::EntryFacts {
            main: (src.declarations())
                .find(|(name, _)| *name == "main")
                .map(|(_, node)| {
                    let row = hd_iface::Src::child(node, hd_syntax::SyntaxKind::RequirementRow);
                    (span(node), row.map(span))
                }),
            init: crate::check::init::init_statements(&src)
                .first()
                .map(|s| span(*s)),
        };
        if skim.entry.set(facts.clone()).is_ok() {
            self.files.gained(&self.table, m);
        }
        facts
    }

    fn entry_init_keys(&self, def: DefId) -> Vec<Ty> {
        let Some(p) = self.program() else {
            return Vec::new();
        };
        self.with_env(p, |env| env.root_keys(&[def])).concat()
    }

    fn capabilities_for_keys(
        &self,
        keys: Vec<Ty>,
        span: Span,
        entry: &CapabilityEntry,
        written_row: bool,
        out: &mut Vec<EntryCapability>,
    ) {
        for key in keys {
            let TyData::TraitValue { def, .. } = self.pool.get(key) else {
                continue;
            };
            let Some((_, identity)) = self.package_trait_identity(def) else {
                continue;
            };
            let selectors = if identity.package == "std" {
                hd_host_abi::TABLE
                    .iter()
                    .find(|t| {
                        hd_host_abi::public_provider_path(t)
                            == format!("std.{}", identity.trait_path)
                            && hd_project::CAPABILITY_KEYS.contains(&t.key)
                    })
                    .map_or_else(Vec::new, |t| vec![t.key.to_owned()])
            } else if self.package_host_identity(def).is_some() {
                self.package_host_selectors(def)
            } else {
                Vec::new()
            };
            if !selectors.is_empty() {
                out.push(EntryCapability {
                    span,
                    selectors,
                    entry: entry.clone(),
                    written_row,
                });
            }
        }
    }

    fn package_trait_identity(&self, d: DefId) -> Option<(u16, hd_host_abi::schema::Identity)> {
        let (package, trait_path) = self.package_trait_path(d)?;
        let identity = if let Some(meta) = self.host_packages.iter().find(|p| p.package == package)
        {
            meta.trait_identity(&trait_path)?
        } else if self.table.identities[usize::from(package)] == "std" {
            hd_host_abi::schema::Identity {
                package: "std".to_owned(),
                version: format!("abi:{}", hd_host_abi::schema::VERSION),
                trait_path,
            }
        } else {
            return None;
        };
        Some((package, identity))
    }

    fn package_host_identity(&self, d: DefId) -> Option<hd_host_abi::schema::Identity> {
        let path = self.package_trait_path(d)?;
        let &at = self.host_index.get(&path)?;
        self.host_packages[at].trait_identity(&path.1)
    }

    /// `d`'s package and its path inside that package, as `[host]` names it.
    fn package_trait_path(&self, d: DefId) -> Option<(u16, String)> {
        let module = &self.table.modules[self.item_module(d)?.idx()];
        let package = module.package;
        let root = &self.table.roots[usize::from(package)];
        let full = self.names().path(d).replace('/', ".");
        Some((package, full.strip_prefix(&format!("{root}."))?.to_owned()))
    }

    fn granted_c_providers(&self, consent: &HostConsent<'_>) -> Vec<GrantedCProvider> {
        let names = self.names();
        let mut out = Vec::new();
        // cost: one pass over selected host entries and the memoized export
        // index. Match with the caller's runtime consent, never grant strings.
        for package in &self.host_packages {
            let root = &self.table.roots[usize::from(package.package)];
            for entry in package
                .declarations
                .iter()
                .flat_map(|d| d.providers.iter().flatten())
            {
                let Some(library) = &entry.c else { continue };
                let (module, name) = entry.trait_path.rsplit_once('.').map_or_else(
                    || (root.clone(), entry.trait_path.as_str()),
                    |(module, name)| (format!("{root}.{module}"), name),
                );
                let def = names.item(&module, name);
                if consent(&self.package_host_selectors(def)) {
                    out.push(GrantedCProvider {
                        package: package.package,
                        trait_path: entry.trait_path.clone(),
                        library: library.clone(),
                    });
                }
            }
        }
        out
    }

    fn package_host_selectors(&self, def: DefId) -> Vec<String> {
        let index = self.host_selectors.get_or_init(|| {
            let names = self.names();
            let mut prefixes = vec![Vec::new(); self.table.packages.len()];
            prefixes[0].push("pkg".to_owned());
            for (alias, package) in &self.table.requires[0] {
                prefixes[usize::from(*package)]
                    .push(format!("dep.{}", hd_project::package_ident(alias)));
            }
            let mut index: HashMap<DefId, BTreeSet<String>> = HashMap::default();
            // Entry modules have no public import index. Add their declared
            // root host traits' canonical selectors in the same index once.
            if let Some(root) = self.host_packages.iter().find(|p| p.package == 0) {
                for path in root
                    .declarations
                    .iter()
                    .flat_map(hd_project::HostDeclarations::trait_paths)
                {
                    let base = &self.table.roots[0];
                    let (module, name) = path.rsplit_once('.').map_or_else(
                        || (base.clone(), path),
                        |(module, name)| (format!("{base}.{module}"), name),
                    );
                    index
                        .entry(names.item(&module, name))
                        .or_default()
                        .insert(format!("pkg.{path}"));
                }
            }
            // cost: one pass over selected interfaces and public exports;
            // materialize each exposed alias once, shared with runtime preflight.
            // As rustc queries do, memoize resolved metadata, not a second parser.
            for unit in &self.table.units {
                let prefixes = &prefixes[usize::from(unit.package)];
                if prefixes.is_empty() {
                    continue;
                }
                let Some(iface) = self.iface_of(unit.id) else {
                    continue;
                };
                let root = &self.table.roots[usize::from(unit.package)];
                for export in &iface.exports {
                    let relative = export
                        .module
                        .strip_prefix(root)
                        .unwrap_or("")
                        .trim_start_matches('.');
                    for prefix in prefixes {
                        let name = names.text(export.name);
                        let path = if relative.is_empty() {
                            format!("{prefix}.{name}")
                        } else {
                            format!("{prefix}.{relative}.{name}")
                        };
                        index.entry(export.def).or_default().insert(path);
                    }
                }
            }
            index
                .into_iter()
                .map(|(def, paths)| (def, paths.into_iter().collect()))
                .collect()
        });
        index.get(&def).cloned().unwrap_or_default()
    }

    /// The TIR of instance `id`: its own body, the one supplied for it, or
    /// its item's. An adapter forwards to its target and has none, but
    /// where collection built its call: its item's would be a generic
    /// function's body with the parameters open, which has no layout.
    fn collected_body<'a>(
        &'a self,
        p: &'a ProgramTables,
        c: &'a hd_mono::Collected,
        id: hd_base::InstId,
    ) -> Option<&'a hd_tir::ir::Body> {
        let (item, args) = (c.table.item[id.idx()], c.table.args[id.idx()]);
        let of_item = || match c.table.sub[id.idx()] {
            hd_mono::Sub::Body(_) => self.body_of(p, item).map(|b| &b.0),
            hd_mono::Sub::Adapter => None,
        };
        (c.instance_bodies.get(&id).map(AsRef::as_ref))
            .or_else(|| c.supplied_body(&self.pool, item, args))
            .or_else(of_item)
    }

    /// The whole-program ownership pass over collection's output `out`
    /// (`Env::own_program`), then how each call passes its arguments,
    /// decided once and put on the call
    /// (`hd_mono::Collected::decide_lending`): the link reads nothing else.
    /// `None` once a stop is reported.
    fn own_program(&self, p: &ProgramTables, env: &Env<'_>, out: &mut CollectOut) -> Option<()> {
        {
            let c = &out.collected;
            let _span = phase("link: own program");
            let done = env.own_program(
                out.order
                    .iter()
                    .filter_map(|&id| self.collected_body(p, c, id)),
            );
            self.stage(Stage::Collect, done)?;
        }
        out.collected
            .decide_lending(&|item, args| env.program_lent(env.node(item, args)));
        Some(())
    }

    /// `link`: one linear-memory module
    /// from collection's output and every instance's TIR body.
    fn link(&self) {
        let Some(p) = self.program.get() else {
            return;
        };
        // A link of a session, a mapped build or a fixture is not stored.
        let stored = !self.map_instructions
            && self.session.is_none()
            && !matches!(self.goal, Goal::Fixture { .. });
        if let Some(chunks) = self.chunk_collects.get() {
            // Each chunk links its own copy of the code its cases share, from
            // the owned bodies the run holds once; the chunks link at once.
            let built = hd_sched::par_map(chunks, |c| self.link_program(p, c));
            let Some(wasm) = built.into_iter().collect::<Option<Vec<Vec<u8>>>>() else {
                return;
            };
            let cases = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
            let manifest: Vec<u8> = cases.iter().flat_map(|n| n.to_le_bytes()).collect();
            let mut sections: Vec<&[u8]> = vec![&manifest];
            sections.extend(wasm.iter().map(Vec::as_slice));
            if let Some(c) = chunks.first() {
                self.put(EntryKind::Link, c.prog_key, &sections);
            }
            let _ = self.chunk_wasm.set(wasm);
            return;
        }
        let Some(c) = self.collect.get() else {
            return;
        };
        let Some(wasm) = self.link_program(p, c) else {
            return;
        };
        if stored {
            // A test program that may split leads with its chunks' case
            // counts: none for one program.
            let sections: &[&[u8]] = if self.test_chunks.is_some() {
                &[&[], &wasm]
            } else {
                &[&wasm]
            };
            self.put(EntryKind::Link, c.prog_key, sections);
        }
        let _ = self.wasm.set(wasm);
    }

    /// A stored link `sections` ([`Self::link`]) as this run's program or
    /// chunks; false when they do not decode, and the program is linked.
    fn linked(&self, sections: &[CacheSection]) -> bool {
        if self.test_chunks.is_none() {
            let Some(w) = sections.first() else {
                return false;
            };
            let _ = self.wasm.set(w.to_vec());
            return true;
        }
        let Some((manifest, wasm)) = sections.split_first() else {
            return false;
        };
        let (counts, rest) = manifest.as_chunks::<4>();
        if !rest.is_empty() || (counts.is_empty() && wasm.len() != 1) {
            return false;
        }
        if counts.is_empty() {
            let _ = self.wasm.set(wasm[0].to_vec());
            return true;
        }
        if counts.len() != wasm.len() {
            return false;
        }
        let _ = self
            .chunk_cases
            .set(counts.iter().map(|c| u32::from_le_bytes(*c)).collect());
        let _ = self
            .chunk_wasm
            .set(wasm.iter().map(|w| w.to_vec()).collect());
        true
    }

    /// The program `c` links to, or `None` once a stop is reported. `whole`
    /// runs the whole-program ownership pass over its instances first; a
    /// chunk's ran over the whole test program's ([`Self::split_tests`]).
    fn link_program(&self, p: &ProgramTables, c: &CollectOut) -> Option<Vec<u8>> {
        self.with_env(p, |env| {
            let names = self.names();
            let path = |d: DefId| names.path(d);
            let body = |id| self.collected_body(p, &c.collected, id);
            let inits = &c.collected.inits;
            let entry = match &c.roots {
                #[cfg(feature = "fixtures")]
                Roots::Fixture(roots) => hd_wasm::Entry::Fixture {
                    roots: roots.clone(),
                },
                Roots::Main {
                    def,
                    key,
                    entry_inits,
                    report,
                } => hd_wasm::Entry::Main {
                    main: *def,
                    key: *key,
                    inits: inits
                        .iter()
                        .map(|k| (*k, !entry_inits.contains(k)))
                        .collect(),
                    report: *report,
                    worker: c.collected.worker,
                    step: c.collected.step,
                },
                // This whole-history build runs every
                // init, so the first own body is among them.
                Roots::Script {
                    def,
                    key,
                    own,
                    report,
                } => {
                    // The inits before the script's root body, then those after
                    // it: the later runs of its module cycle and the cycles
                    // after it. ruled out: the root is the entry's first own
                    // init body, and `pkg.mono.collect` pushes every init's
                    // instance into `inits` in order, so `key` is there. A `?`
                    // report ends the script, so no init may follow it; none
                    // does, as no module may use an entry module
                    // (`module.path.main-no-use`, `cli.exe.entry-no-use`,
                    // `cli.task.program-use`), so its cycle is itself alone and
                    // `init_graph`'s order puts it after every cycle it uses
                    // (`module.init.cycle.once`).
                    let before = inits.iter().take_while(|k| *k != key);
                    let after: Vec<_> = inits.iter().skip_while(|k| *k != key).skip(1).collect();
                    debug_assert!(inits.contains(key), "a script's init that is not run");
                    debug_assert!(
                        report.is_none() || after.is_empty(),
                        "a script using `?` whose module cycle runs inits after it"
                    );
                    hd_wasm::Entry::Script {
                        init: *def,
                        key: *key,
                        before: before.map(|k| (*k, true)).collect(),
                        after: after.into_iter().map(|k| (*k, !own.contains(k))).collect(),
                        report: *report,
                    }
                }
                Roots::Inputs(inputs) => {
                    // The inits no input reaches through its uses, as the
                    // linear runtime's, which the compiler roots: they run
                    // first, before the first input's.
                    let mut first: Vec<(Hash128, bool)> = inits
                        .iter()
                        .filter(|k| !inputs.iter().any(|i| i.inits.contains(k)))
                        .map(|k| (*k, true))
                        .collect();
                    let mut out = Vec::new();
                    for i in inputs {
                        // As `Roots::Script`'s split, over the input's own inits.
                        let Some(at) = i.inits.iter().position(|k| *k == i.key) else {
                            self.stage::<()>(
                                Stage::Link,
                                Err(NotImplemented::bug(
                                    Stage::Link,
                                    "a joined REPL input whose init is not run",
                                )),
                            );
                            return None;
                        };
                        out.push(hd_wasm::ReplInput {
                            number: i.number,
                            init: i.def,
                            key: i.key,
                            before: std::mem::take(&mut first)
                                .into_iter()
                                .chain(i.inits[..at].iter().map(|k| (*k, true)))
                                .collect(),
                            after: i.inits[at + 1..]
                                .iter()
                                .map(|k| (*k, !i.own.contains(k)))
                                .collect(),
                        });
                    }
                    hd_wasm::Entry::Inputs(out)
                }
                Roots::Tests {
                    cases,
                    units,
                    deps,
                    groups,
                } => hd_wasm::Entry::Tests {
                    cases: cases.clone(),
                    step: c.collected.step,
                    case_items: {
                        hd_wasm::work::entry_roots(cases.len());
                        cases.iter().map(|case| case.0).collect()
                    },
                    units: units.clone(),
                    graph: test_graph_words(groups, deps),
                    unit_offsets: u32_of(
                        groups.len() + groups.iter().map(Vec::len).sum::<usize>() + 1,
                    ),
                    runtime_inits: {
                        // One pass over the instance table for the inits the
                        // groups name, not a scan of it per init.
                        let table = &c.collected.table;
                        let runtime = names.module(hd_iface::known::RUNTIME_MODULE);
                        let wanted: HashSet<Hash128> = units.iter().flatten().copied().collect();
                        table
                            .key
                            .iter()
                            .zip(&table.item)
                            .filter(|(k, item)| {
                                wanted.contains(*k) && {
                                    let mut module = names.module_node(**item);
                                    let mut inside = false;
                                    while module.get().is_some() && !inside {
                                        inside = module == runtime;
                                        module = names.paths.parent(module);
                                    }
                                    inside
                                }
                            })
                            .map(|(k, _)| *k)
                            .collect()
                    },
                },
                Roots::Scenario {
                    def,
                    key,
                    entry_inits,
                    report,
                    cleanup,
                } => hd_wasm::Entry::Scenario {
                    main: *def,
                    key: *key,
                    inits: inits
                        .iter()
                        .map(|k| (*k, !entry_inits.contains(k)))
                        .collect(),
                    report: *report,
                    cleanup: *cleanup,
                    hold: self.scenario_hold(p),
                },
            };
            let runtime_keys: Vec<Option<Hash128>> =
                hd_wasm::runtime_items(self.checked(), self.report())
                    .into_iter()
                    .map(|(module, n)| {
                        let def = names.item(module, n);
                        let table = &c.collected.table;
                        table
                            .get(def, hd_mono::Sub::Body(0), TyList::EMPTY)
                            .map(|id| table.key[id.idx()])
                    })
                    .collect();
            let Some(runtime) = hd_wasm::Runtime::from_keys(&runtime_keys) else {
                self.stage::<()>(
                    Stage::Link,
                    Err(NotImplemented::bug(
                        Stage::Link,
                        "a rooted std runtime item was not collected",
                    )),
                );
                return None;
            };
            // A checked build never falls back to unchecked counts.
            if self.checked() && runtime.checked.is_none() {
                self.stage::<()>(
                    Stage::Link,
                    Err(NotImplemented::new(
                        Stage::Link,
                        "checked mode without std's checked runtime",
                    )),
                );
                return None;
            }
            let float_key = |name| {
                let def = names.item(hd_wasm::FLOAT_MODULE, name);
                let table = &c.collected.table;
                table
                    .get(def, hd_mono::Sub::Body(0), TyList::EMPTY)
                    .map(|id| table.key[id.idx()])
            };
            let float_ops = hd_wasm::FloatOps {
                pow: float_key(hd_wasm::FLOAT_POW_F64),
                rem: float_key(hd_wasm::FLOAT_REM_F64),
                pow_f32: float_key(hd_wasm::FLOAT_POW_F32),
            };
            // The root package is 0 and std the last (`HostPackage::package`).
            let packages = self.table.packages.len();
            let data_rank = |d| {
                use hd_wasm::DataRank;
                match self
                    .item_module(d)
                    .map(|m| usize::from(self.table.modules[m.idx()].package))
                {
                    Some(0) => DataRank::Root,
                    Some(p) if p + 1 < packages => DataRank::Dependency,
                    _ => DataRank::Toolchain,
                }
            };
            let c_tables = self.c_link_tables();
            // The entry poll creates the contract roots from its requirement
            // row. A returned handle and an unused declaration are not roots.
            // Resolve bridges exactly as `pkg.tables.program.key` does. One probe
            // per row key, no work for fixed targets or host-free packages.
            let features = if self.host_contract_key.is_some()
                && self.features != HostTargets::fixed(self.features.default)
            {
                let roots = entry.provider_roots();
                self.features.for_module(
                    roots
                        .into_iter()
                        .flat_map(|def| env.root_keys(&[def]))
                        .flatten()
                        .filter_map(|key| {
                            let wire = env.host_bridge(key).map_or(key, |bridge| bridge.wire);
                            let (def, _) = self.pool.trait_value_parts(wire);
                            self.host_index.get(&self.package_trait_path(def)?)?;
                            Some(c_tables.contains_key(&def))
                        }),
                )
            } else {
                self.features.default
            };
            let link_units = self.link_units(p, env, &body);
            let link_syms = self.paths.symbols();
            let ported = selfhost::Emit {
                env,
                c_tables: &c_tables,
                pool: &self.pool,
                paths: &self.paths,
                syms: &link_syms,
            };
            let input = hd_wasm::Input {
                pool: &self.pool,
                env,
                shim_items: (self.known.retain_value, self.known.release_value),
                path: &path,
                data_rank: &data_rank,
                collected: &c.collected,
                order: &c.order,
                body: &body,
                float_ops,
                result: self.known.result,
                entry,
                gates: self.gates,
                runtime,
                features,
                host_refs: &c.host_refs,
                body_calls: &|bodies, named, each| env.body_calls(bodies, named, each),
                units: link_units.as_ref().map(|u| u as &dyn hd_wasm::UnitStore),
                ported: &ported,
            };
            #[cfg(feature = "testing")]
            {
                let t = &c.collected.table;
                let bodies = || {
                    c.order
                        .iter()
                        .filter_map(|&id| match t.sub[id.idx()] {
                            hd_mono::Sub::Body(sub) => {
                                Some((format!("{}#{sub}", path(t.item[id.idx()])), body(id)?))
                            }
                            hd_mono::Sub::Adapter => None,
                        })
                        .collect()
                };
                own::test_hooks::observe_prices(env, bodies);
            }
            // A session's build always links: a REPL input over earlier
            // modules imports them.
            let base = hd_wasm::Session::default();
            let linked = self.session.map(|s| s.linked.as_ref().unwrap_or(&base));
            work::emission();
            let built = if let Some(previous) = linked {
                let built = if previous.is_empty() {
                    hd_wasm::build_session_base(&input, self.map_instructions)
                } else {
                    hd_wasm::build_session_extension(&input, previous, self.map_instructions)
                };
                built.map(|(mapped, linked)| {
                    // With the entries of the inputs it built, so the next
                    // input's build reads them instead of building them
                    // again (`Run::read_kept`).
                    let mut inputs = std::mem::take(&mut *lock(&self.input_entries));
                    let (names, impls) = self.session_names(&mut inputs);
                    let _ = self.session_added.set(Session {
                        linked: Some(linked),
                        inputs,
                        names,
                        impls,
                    });
                    if self.map_instructions {
                        let _ = self.instruction_origins.set(mapped.functions);
                    }
                    mapped.wasm
                })
            } else if self.map_instructions {
                hd_wasm::build_with_origins(&input).map(|mapped| {
                    let _ = self.instruction_origins.set(mapped.functions);
                    mapped.wasm
                })
            } else {
                hd_wasm::build(&input)
            };
            self.stage(Stage::Link, built)
        })
    }
}

/// The store of emitted units (#2423, `crates/hd_wasm/DESIGN.md` §23.41),
/// over this run's store: entry kind `unit`, sections the reads, the
/// types (`hd_types::wire` tables, as a TIR body's), the unit and what it
/// read of other bodies (`own::reuse`).
struct LinkUnits<'r, 'a, 'b> {
    run: &'r Run<'a>,
    p: &'r ProgramTables,
    env: &'r Env<'r>,
    body: &'b (dyn Fn(hd_base::InstId) -> Option<&'b hd_tir::ir::Body> + Sync),
    fingerprint: Hash128,
}

impl<'a> Run<'a> {
    /// The deep hash of each of program `p`'s non-std declarations
    /// (`unit_decls`), made once per program: a stored unit's key and a
    /// stored owned form's recorded declarations read them. std's are the
    /// toolchain's, in every key, but in a build whose root package is
    /// std: its std leaf (`Packages::std_leaf`) stays out of the
    /// toolchain key, so there std's declarations count as the
    /// program's, and two such builds that declare a type and its impls
    /// at one path record them apart (#3118).
    fn decls<'p>(&self, p: &'p ProgramTables) -> &'p unit_decls::Decls {
        p.decls.get_or_init(|| {
            let _span = phase("declarations: deep hashes");
            let std = |d| self.package != "std" && self.is_std_def(d);
            unit_decls::Decls::new(&self.names(), p.items.program_items(&std))
        })
    }

    /// The unit store a link of this run reads and fills. A release
    /// unit's emission reads callee summaries (what each lends, the
    /// return-loan layouts, `call_writes`), which it records with their
    /// answers (#2826). None for a REPL session, a fixture, and a build of
    /// std itself, whose std is not the toolchain's.
    fn link_units<'r, 'b>(
        &'r self,
        p: &'r ProgramTables,
        env: &'r Env<'r>,
        body: &'b (dyn Fn(hd_base::InstId) -> Option<&'b hd_tir::ir::Body> + Sync),
    ) -> Option<LinkUnits<'r, 'a, 'b>> {
        if self.session.is_some()
            || self.package == "std"
            || matches!(self.goal, Goal::Fixture { .. })
        {
            return None;
        }
        let mut k = hd_base::StableHasher::new("emit-unit-run-v3");
        self.hash_run_settings(&mut k);
        Some(LinkUnits {
            run: self,
            p,
            env,
            body,
            fingerprint: k.finish(),
        })
    }
}

impl LinkUnits<'_, '_, '_> {
    /// The types a stored section names, as `hd_types::wire` tables then
    /// a row per type; `known` are those the key pins
    /// ([`hd_wasm::UnitStore::get`]).
    fn read_tys(&self, section: &[u8], known: &[Ty]) -> Option<Vec<Ty>> {
        let r = self.run;
        let mut rd = Reader::new(section);
        let tables =
            hd_types::wire::Tables::read_knowing(&mut rd, &r.pool, &r.paths, &r.syms, known)?;
        let n = rd.count();
        let tys = (0..n)
            .map(|_| tables.ty(rd.u32()))
            .collect::<Option<Vec<_>>>()?;
        (rd.ok() && rd.at_end()).then_some(tys)
    }

    /// [`LinkUnits::read_tys`]'s section of `tys`; `None` when one has no
    /// wire form.
    fn write_tys(&self, tys: &[Ty], known: &[Ty]) -> Option<Vec<u8>> {
        let r = self.run;
        let mut t = hd_types::wire::TableWriter::new(&r.pool, &r.paths, &r.syms).knowing(known);
        // ruled out: a refusal. A unit's types are its shim requests',
        // laid out already, and a loan fact's are its body's layouts, so
        // each has a wire form, as a body's do.
        let rows = tys
            .iter()
            .map(|&ty| t.ty(ty))
            .collect::<StageResult<Vec<u32>>>()
            .ok()?;
        let mut w = Writer::default();
        t.write(&mut w);
        w.len_of(&rows);
        for &row in &rows {
            w.u32(row);
        }
        Some(w.bytes)
    }
}

impl hd_wasm::UnitStore for LinkUnits<'_, '_, '_> {
    fn fingerprint(&self) -> Hash128 {
        self.fingerprint
    }
    /// An owned form's comes with the bytes the store holds or was given
    /// (`own::Named`); a body the link changed or generated is encoded.
    fn body_hash(
        &self,
        id: hd_base::InstId,
        instance_args: TyList,
    ) -> Option<(Hash128, Vec<DefId>)> {
        let r = self.run;
        let body = (self.body)(id)?;
        let encoded = |args| {
            let (bytes, paths) = hd_tir::wire::write_body_knowing(
                body,
                &r.pool,
                &r.paths,
                &r.syms,
                r.pool.list_items(args),
            )
            .ok()?;
            let defs = paths.iter().map(|p| DefId::from_raw(p.raw())).collect();
            Some((hd_tir::wire::content_hash(&bytes), defs))
        };
        let at = std::ptr::from_ref(body).addr();
        let wired = (self.p.wires.read(at as u64))
            .get(&at)
            .map(|w| ((w.named.0, w.named.1.to_vec()), w.named.2));
        let Some((wired, args)) = wired else {
            return encoded(r.fingerprint_args(instance_args));
        };
        debug_assert!(
            encoded(args).as_ref() == Some(&wired),
            "an owned form's stored hash is not its encoding's"
        );
        Some(wired)
    }
    fn decls(&self, defs: &[DefId], tys: &[Ty]) -> Option<Hash128> {
        self.run.decls(self.p).of(&self.run.names(), defs, tys)
    }
    fn get(&self, key: Hash128, known: &[Ty]) -> Option<hd_wasm::StoredUnit> {
        let sections = self.run.lookup(EntryKind::Unit, key)?;
        let [reads, tys, bytes, summaries] = &sections[..] else {
            return None;
        };
        let reads = reads
            .as_chunks::<32>()
            .0
            .iter()
            .map(|row| {
                let k = u128::from_le_bytes(row[..16].try_into().ok()?);
                let c = u128::from_le_bytes(row[16..].try_into().ok()?);
                Some((Hash128(k), Hash128(c)))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(hd_wasm::StoredUnit {
            reads,
            tys: self.read_tys(tys, known)?,
            bytes: bytes.to_vec(),
            summaries: summaries.to_vec(),
        })
    }
    fn put(&self, key: Hash128, unit: &hd_wasm::StoredUnit, known: &[Ty]) {
        let Some(tys) = self.write_tys(&unit.tys, known) else {
            return;
        };
        let reads: Vec<u8> = unit
            .reads
            .iter()
            .flat_map(|(k, c)| [k.0.to_le_bytes(), c.0.to_le_bytes()])
            .flatten()
            .collect();
        let sections: [&[u8]; 4] = [&reads, &tys, &unit.bytes, &unit.summaries];
        self.run.put(EntryKind::Unit, key, &sections);
    }
    fn record(&self, f: &mut dyn FnMut()) -> hd_wasm::SummaryReads {
        self.run.record_link(self.p, f).map(Into::into)
    }
    fn absorb(&self, reads: Option<&[u8]>) {
        own::reuse::absorb(reads);
    }
    fn unchanged(&self, reads: &[u8]) -> bool {
        self.run.unchanged_link(self.p, self.env, reads)
    }
    fn verify(&self) -> bool {
        self.run.verifies_cache_hits()
    }
    fn report(&self, emitted: Vec<String>, reused: usize) {
        // A split test program's chunks each report theirs.
        let mut c = lock(&self.run.counters);
        c.units_emitted.extend(emitted);
        c.units_reused += reused;
        c.decl_rows = c.decl_rows.max(self.p.decls.get().map_or(0, |d| d.rows));
    }
}

impl Run<'_> {
    /// The member steps of tuple template `template`, computed once per
    /// template from its body and the walker bounds it names
    /// (`annot.limit.interfaces`).
    fn tuple_plan(&self, template: DefId) -> Option<Arc<[MemberStep]>> {
        let m = self.item_module(template)?.idx();
        (self.template_plans[m].get_or_init(|| self.template_plans(m)))
            .get(&template)
            .cloned()
    }
}

/// What the project tells the resolution of a unit about other modules
/// and units.
impl Run<'_> {
    /// Whether `module` is test-only code (a test module or an integration
    /// test module), which non-test code may not use
    /// (`module.test.non-test-use.test-module`).
    fn test_only(&self, module: &str) -> bool {
        self.table
            .module(module)
            .is_some_and(|m| self.table.modules[m.idx()].role == hd_project::Role::Test)
    }
    fn iface(&self, unit: u32) -> Option<Arc<UnitIface>> {
        // A use from outside the test unit never reads it: only test code
        // may use test code, and it is all in that one unit
        // (`module.test.non-test-use.test-module`). Whether it is built
        // yet must not decide the answer.
        let f = UnitId::from_raw(unit);
        let tests = self.table.units[f.idx()]
            .modules
            .first()
            .is_some_and(|m| self.table.modules[m.idx()].role == hd_project::Role::Test);
        if tests {
            return None;
        }
        self.iface_of(f)
    }
}

/// The cycles the modules `roots` reach, in initialization order
/// (spec/lang/10-modules.md, "Initialization Order"): the global order
/// of [`Self::init_graph`] restricted to them. Cost: O(r log r + e)
/// for the r cycles reached and their e edges.
fn reached_cycles(graph: &InitGraph, query: &mut InitQuery<'_>, roots: &[usize]) -> Vec<usize> {
    query.now += 1;
    let now = query.now;
    let mut stack: Vec<usize> = Vec::new();
    for &m in roots {
        let c = graph.comp[m];
        if query.mark[c] != now {
            query.mark[c] = now;
            stack.push(c);
        }
    }
    let mut reached: Vec<usize> = Vec::new();
    let mut edges = 0;
    while let Some(c) = stack.pop() {
        reached.push(c);
        edges += graph.deps[c].len();
        for &d in &graph.deps[c] {
            if query.mark[d] != now {
                query.mark[d] = now;
                stack.push(d);
            }
        }
    }
    crate::work::init_order_steps(reached.len() + edges);
    reached.sort_stable_by_key(|c| graph.pos[*c]);
    reached
}

/// How many of a cycle's `runs` each module has: a module with one run
/// runs its whole init. One pass, so a lookup per run is one probe.
fn runs_per_module(runs: &[InitRun]) -> HashMap<&str, usize> {
    let mut per_module: HashMap<&str, usize> = HashMap::default();
    for r in runs {
        *per_module.entry(r.module.as_str()).or_default() += 1;
    }
    per_module
}

/// A test program's unit graph as [`hd_wasm::Entry::Tests`] lays it out:
/// the group offsets, the groups' root units, the unit offsets and the
/// units' dependencies, each offset a word index. Linear in the groups,
/// roots, units and edges.
fn test_graph_words(groups: &[Vec<u32>], deps: &[Vec<u32>]) -> Vec<u32> {
    // `hd.test.init`'s descending sweep needs each dependency numbered first.
    debug_assert!((deps.iter().zip(0..)).all(|(d, u)| d.iter().all(|&x| x < u)));
    let roots: usize = groups.iter().map(Vec::len).sum();
    let edges: usize = deps.iter().map(Vec::len).sum();
    let mut words: Vec<u32> = Vec::with_capacity(groups.len() + roots + deps.len() + edges + 2);
    let mut next = groups.len() + 1;
    for g in groups {
        words.push(u32_of(next));
        next += g.len();
    }
    words.push(u32_of(next));
    words.extend(groups.iter().flatten());
    let mut next = words.len() + deps.len() + 1;
    for d in deps {
        words.push(u32_of(next));
        next += d.len();
    }
    words.push(u32_of(next));
    words.extend(deps.iter().flatten());
    words
}

/// A test program's init units ([`Run::test_init_units`]): each unit's
/// init bodies, its direct dependencies, and each group's root units.
struct TestUnits<'a> {
    bodies: Vec<Vec<(DefId, &'a str)>>,
    deps: Vec<Vec<u32>>,
    groups: Vec<Vec<u32>>,
}

/// A program's module cycles and their one initialization order
/// ([`Run::init_graph`]).
struct InitGraph {
    /// Each module's cycle.
    comp: Vec<usize>,
    /// Each cycle's modules.
    cycles: Vec<Vec<usize>>,
    /// The cycles each cycle uses directly, without repeats.
    deps: Vec<Vec<usize>>,
    /// Each cycle's position in the global initialization order.
    pos: Vec<usize>,
}

/// The state of the init order queries of one collect
/// ([`reached_cycles`]): a visit mark per cycle, so a query
/// costs what it reaches, and each cycle's bodies, computed once.
struct InitQuery<'a> {
    /// The query that last reached each cycle.
    mark: Vec<usize>,
    /// The current query.
    now: usize,
    /// Each cycle's init bodies, once computed.
    bodies: Vec<Option<Vec<(DefId, &'a str)>>>,
    /// The units whose cycle runs `runs_of` holds.
    indexed: HashSet<usize>,
    /// A multi-module cycle's runs, by the cycle.
    runs_of: HashMap<usize, &'a [InitRun]>,
}

impl InitQuery<'_> {
    fn new(graph: &InitGraph) -> Self {
        Self {
            mark: vec![0; graph.cycles.len()],
            now: 0,
            bodies: vec![None; graph.cycles.len()],
            indexed: HashSet::default(),
            runs_of: HashMap::default(),
        }
    }
}

/// Tarjan's strongly connected components of the graph `edges` reaches
/// from `starts`, each as it completes, so a component comes after every
/// component it reaches; and each node's component (`usize::MAX` when
/// unreached).
fn strongly_connected(edges: &[Vec<usize>], starts: &[usize]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let sccs = hd_base::scc::sccs_from(
        edges.len(),
        starts.iter().map(|&v| hd_base::scc::node(v)),
        |v, out| out.extend(edges[v as usize].iter().map(|&w| hd_base::scc::node(w))),
    );
    let groups = sccs
        .iter()
        .map(|members| members.iter().rev().map(|&v| v as usize).collect())
        .collect();
    let comp = sccs
        .comp
        .iter()
        .map(|&c| {
            if c == hd_base::scc::UNREACHED {
                usize::MAX
            } else {
                c as usize
            }
        })
        .collect();
    (groups, comp)
}

/// The program as collection and emission see it.
struct Env<'r> {
    run: &'r Run<'r>,
    p: &'r ProgramTables,
}

impl ProgramTables {
    /// The body table's entry for `def`, whose path hash is `hash`.
    fn body_entry(&self, hash: Hash128, def: DefId) -> Option<&LazyBody> {
        if let Some(entry) = self.items.std.entry_of(def)
            && let Some(body) = entry.bodies.get(&hash)
        {
            return Some(body);
        }
        self.bodies.all.get(&hash)
    }
}

impl Env<'_> {
    fn prelude_name(&self, def: DefId) -> Option<&'static str> {
        // Env exists only over the collected checked program. These published
        // interfaces stay immutable; no header query or invalidation is needed.
        self.p.prelude_names.get(def, |module, name| {
            let unit = self.run.table.unit_of_module(module)?;
            let iface = self.run.iface_of(unit)?;
            iface
                .export(module, self.run.syms.intern(name))
                .map(|export| export.def)
        })
    }
}

impl Env<'_> {
    fn drop_impls(&self) -> &HashSet<DefId> {
        self.p.drop_impls.get_or_init(|| {
            let mut found = HashSet::default();
            for item in self.p.items.impls(|_, inherent| !inherent) {
                if let ItemData::Impl {
                    trait_, self_ty, ..
                } = item.data
                    && trait_ == self.run.known.drop_trait
                    && let TyData::Adt(of, _) = self.run.pool.get(self_ty)
                {
                    found.extend(of.get());
                }
            }
            found
        })
    }
}

impl Env<'_> {
    /// Whether `def` implements `std.rt.Drop`, so that releasing one of
    /// its values has work even when it holds no counted reference
    /// (`module.rt.drop.glue`).
    fn has_drop(&self, def: DefId) -> bool {
        self.drop_impls().contains(&def)
    }
}

impl LayoutEnv for Env<'_> {
    fn vector(&self, def: DefId) -> Option<hd_mono::layout::Vector> {
        let k = &self.run.known;
        if def.get().is_none() {
            None
        } else if def == k.simd {
            Some(hd_mono::layout::Vector::Simd)
        } else if def == k.mask {
            Some(hd_mono::layout::Vector::Mask)
        } else {
            None
        }
    }
    /// [`Env::closure_tuple`] with nothing left for the program to settle.
    /// Cost: one pass over the body per closure type, memoized, and a job of
    /// the `opt` stage for one that names a projection.
    fn closure_repr(&self, t: Ty) -> Option<Ty> {
        if let Some(known) = lock(&self.p.closure_reprs).get(&t) {
            return *known;
        }
        let tuple = self.closure_tuple(t)?;
        let types = self.run.pool.types();
        let repr = if types.has_assoc(tuple) || types.has_opaque(tuple) {
            self.closed_type(tuple)
        } else {
            Some(tuple)
        };
        lock(&self.p.closure_reprs).insert(t, repr);
        repr
    }
    fn option(&self) -> DefId {
        self.run.known.option
    }
    fn newtype_base(&self, def: DefId) -> Option<Ty> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Newtype(inner, ..) => Some(self.low(*inner)),
            _ => None,
        }
    }
}

impl Env<'_> {
    fn sig(&self, def: DefId) -> Option<&hd_iface::FnSig> {
        self.p.items.get(def)?.sig()
    }

    /// The template method whose body the derive instance `instance`
    /// copies (`annot.template.instance`): the method of the same name of
    /// the one template (`annot.template.unique`) of the trait its
    /// derived implementation implements. `None` for a body that
    /// instantiates no template (a `Structure` method), whose nodes are
    /// `NodeIdx::NONE`. Cost: one probe, after one pass over the program's
    /// template records.
    fn template_method(&self, instance: DefId) -> Option<DefId> {
        let items = &self.p.items;
        let item = items.get(instance)?;
        let ItemData::Method { owner, .. } = item.data else {
            return None;
        };
        let ItemData::Impl { trait_, .. } = items.get(owner)?.data else {
            return None;
        };
        let templates = self.p.templates.get_or_init(|| {
            let mut found = HashMap::default();
            for template in items.impls(|kind, _| kind == hd_iface::ImplKind::Template) {
                if let ItemData::Impl { trait_, .. } = template.data {
                    found.entry(trait_).or_insert(template.def);
                }
            }
            found
        });
        let ItemData::Impl { methods, .. } = &items.get(*templates.get(&trait_)?)?.data else {
            return None;
        };
        methods
            .iter()
            .find(|(name, _)| *name == item.name)
            .map(|&(_, method)| method)
    }

    /// A declared type as the backend reads it: with no function type's
    /// dependency map (`hd_types::Types::erase_fn_deps`).
    fn low(&self, t: Ty) -> Ty {
        self.run.pool.erase_fn_deps(t)
    }

    /// A default body (`crates/hd_mono/DESIGN.md` §13.13): a body of its own, whose
    /// parameters are the earlier parameters and whose result is the
    /// parameter's or field's declared type. A facts body is one that takes
    /// no parameter.
    fn default_body(&self, def: DefId) -> Option<&Body> {
        // A declared item is never a default or facts body: the item table
        // answers for every function (`Env::ret` asks of each callee) with
        // no decode and no recorded read, as in `generics_owner`.
        if self.p.items.get(def).is_some() {
            return None;
        }
        // The kind is the checked body's: only a default's or a fact's
        // body is owned here.
        let (checked, _) = self.run.decode(self.run.lazy_body(self.p, def)?)?;
        if !matches!(
            checked.kind,
            hd_tir::BodyKind::Default | hd_tir::BodyKind::Fact
        ) {
            return None;
        }
        self.run.body_of(self.p, def).map(|b| &b.0)
    }

    /// Whether a module's `Init` body suspends: a REPL input's top level
    /// is a driver context, so it suspends where it awaits outside its
    /// closures. No other top level awaits.
    fn init_suspends(&self, def: DefId) -> bool {
        // Declaration queries also run while a recursive component's
        // ownership is pending. Read checked TIR rather than re-entering
        // that component through body_of (defaults/facts have no signature).
        let Some((b, _)) = self
            .run
            .lazy_body(self.p, def)
            .and_then(|b| self.run.decode(b))
        else {
            return false;
        };
        let awaits = |t: &hd_tir::Tag| {
            matches!(
                t,
                hd_tir::Tag::Await | hd_tir::Tag::AwaitValue | hd_tir::Tag::AwaitAll
            )
        };
        if b.kind != hd_tir::BodyKind::Init || !b.tags.iter().any(awaits) {
            return false;
        }
        let subs = b.inst_subs();
        b.tags
            .iter()
            .zip(subs)
            .any(|(t, sub)| awaits(t) && sub == 0)
    }
}

/// What collection asks of the program's tables (`collect_stage.rs`).
impl Env<'_> {
    /// The external keys that the row of each root in `defs` requires: its
    /// signature's, or for a module initializer, which has none, those its
    /// body reads (`module.init.script-profile`). The entry's capability
    /// checks read the same answer as collection and emission. None once a
    /// stop is noted.
    pub(crate) fn root_keys(&self, defs: &[DefId]) -> Vec<Vec<Ty>> {
        match self.told_types(defs, &[]) {
            Ok((keys, _)) => keys,
            Err(e) => {
                lock(&self.p.bodies.own_error).get_or_insert_with(|| e.to_string());
                Vec::new()
            }
        }
    }

    /// `ty` with its projections and hidden types replaced; none once a
    /// stop is noted.
    fn closed_type(&self, ty: Ty) -> Option<Ty> {
        match self.told_types(&[], &[ty]) {
            Ok((_, closed)) => closed.into_iter().next()?,
            Err(e) => {
                lock(&self.p.bodies.own_error).get_or_insert_with(|| e.to_string());
                None
            }
        }
    }

    /// The closure's `Closure` instruction in its item's body after the
    /// ownership passes, which add captures (a pointer's loan counter):
    /// each capture's type there, a shared one's cell
    /// as `*mut T` and a frame cell's slot as `&mut T`, after an `i32` for
    /// the code's table slot. The ownership passes read the signature's
    /// function value, which counts as the tuple does: the
    /// creator's own passes run before its tuple exists, and an answer
    /// that changed once the creator was owned would change a walk's
    /// output with what another thread owned first (#2485).
    ///
    /// A generic item's closure (`args` not empty) keeps the function
    /// value. Only a fixture build owns the generic body; a program owns
    /// its instances. An answer read from the generic body would change
    /// with what the goal owned first, but an owned instance's cache key
    /// holds only its arguments (#2479). A pure query answers the same in
    /// every goal, as rustc's queries depend on their key and recorded
    /// reads alone. Giving a generic creator the tuple needs the answer
    /// from its instance's own body.
    /// Cost: one pass over the body.
    pub(crate) fn closure_tuple(&self, t: Ty) -> Option<Ty> {
        let pool = &self.run.pool;
        let TyData::Closure {
            item, sub, args, ..
        } = pool.get(t)
        else {
            return None;
        };
        if args != TyList::EMPTY {
            return None;
        }
        let owned = self.run.lazy_body(self.p, item)?.owned.get()?;
        let (b, _) = owned.as_ref()?;
        let ci = (0..b.len()).find(|&i| {
            b.tags[i] == hd_tir::Tag::Closure && b.data[i][0] == sub && !b.is_instantiation(i)
        })?;
        let rec = b.record(b.data[ci][1]);
        let (start, n) = (rec[0] as usize, rec[1] as usize);
        let mut fields = vec![Ty::I32];
        for c in start..start + n {
            let ty = b.local_ty[b.cap_local[c].idx()];
            let mode = b.cap_mode.get(c).copied();
            fields.push(match mode {
                // A frame cell (#1449) is a slot of the creator's frame,
                // which outlives the value: its address counts nothing.
                Some(m) if m.shares() => {
                    pool.reference(ty, true, m != hd_tir::ir::CaptureMode::Frame)
                }
                _ => ty,
            });
        }
        Some(pool.intern_ty(&TyData::Adt(
            hd_types::AdtId::Product { rest: false },
            pool.list(&fields),
        )))
    }

    /// The body whose types and calls collection's analyses read (exact
    /// parameters, permission sharing): a generic item's body as checked,
    /// not owned, since each of its instances is owned on its own
    /// (`ProgramEnv::instance_body`); else [`ProgramEnv::body`]. The passes
    /// add counts and read modes only.
    pub(crate) fn shape_body(&self, def: DefId) -> Option<&Body> {
        let generic = self.parent(def).is_some_and(|(_, n)| n > 0)
            || self.sig(def).is_some_and(|s| !s.generics.is_empty());
        if !generic {
            return self.body(def);
        }
        let lazy = self.run.lazy_body(self.p, def)?;
        self.run.decode(lazy).map(|b| &b.0)
    }

    /// Release (#1118): the exclusive copy of `def`'s instance at `args`,
    /// which borrows through the parameters in its mask across calls that
    /// may write, and which a call may run where
    /// `pkg.mono.exclusive.exclusive_call` holds.
    pub(crate) fn exclusive_body(&self, def: DefId, args: TyList) -> Option<(u64, Arc<Body>)> {
        self.run
            .summaries
            .as_ref()?
            .exclusive(self.run, self.node(def, args))
    }

    /// The std items a host boundary calls: the host codecs of a
    /// private-field type and the handle reference wrapper.
    pub(crate) fn host_items(&self) -> HostItems {
        self.run.host_items()
    }

    /// The wire format of a root provider or a returned handle.
    pub(crate) fn host_boundary(&self, def: DefId, handle: bool) -> hd_mono::HostBoundary {
        use hd_mono::HostBoundary;
        // The same ABI lookups as rt::host_vtable and boundary::handle_of.
        let path = self.run.names().path(def).replace('/', ".");
        let row = if handle {
            hd_host_abi::handle_trait(&path)
        } else {
            hd_host_abi::host_trait(&path)
        };
        if row.is_some() {
            HostBoundary::Abi
        } else if self.run.package_host_identity(def).is_some() {
            HostBoundary::Package
        } else {
            HostBoundary::Profile
        }
    }

    /// The item's stable path, for diagnostics.
    pub(crate) fn describe(&self, def: DefId) -> String {
        self.run.names().path(def)
    }

    /// The methods and factories whose instances at `self_ty` run a body the
    /// compiler writes, `method`'s first, then the cached helpers it calls
    /// (a tuple's `Structure`, `crates/hd_mono/DESIGN.md` §13.6). Each
    /// signature is the trait method's with `Self` replaced, so an
    /// instance's arguments are the self type, then the trait's and the
    /// method's own; its body is an instance's ([`Env::instance_body`]).
    /// `None` when emission lowers the method itself
    /// (`docs/compiler/type-checking.md` (trait solver) §3.9).
    pub(crate) fn supplied_family(
        &self,
        method: DefId,
        self_ty: Ty,
    ) -> StageResult<Option<Vec<DefId>>> {
        let family = self.raw_supplied_family(method, self_ty)?;
        Ok(family
            .filter(|family| family.index.contains_key(&method))
            .map(|family| family.bodies.iter().map(|body| body.item).collect()))
    }

    /// `std.remote`'s `crossing_number`, `crossing_run` and `worker_serve`,
    /// and `Wire` (`fn.crossing.lift`); `None` without `std.remote`.
    pub(crate) fn crossing_items(&self) -> Option<(DefId, DefId, DefId, DefId)> {
        let names = self.run.names();
        let item = |name| names.item(hd_iface::known::REMOTE_MODULE, name);
        let items = (
            item("crossing_number"),
            item("crossing_run"),
            item("worker_serve"),
            self.run.known.wire,
        );
        (items.0 != DefId::NONE).then_some(items)
    }

    /// `std.remote`'s `step_pick` and `step_serve`: a step instance's
    /// dispatcher and root (`std-remote.steps.serve`); `None` without them.
    pub(crate) fn step_items(&self) -> Option<(DefId, DefId)> {
        let names = self.run.names();
        let item = |name| names.item(hd_iface::known::REMOTE_MODULE, name);
        let items = (item("step_pick"), item("step_serve"));
        (items.0 != DefId::NONE).then_some(items)
    }

    /// The private `by Structure` templates (`DbgStructural`,
    /// `WireStructural`), one row per method: the template's method, the
    /// trait's method and the trait; then the `Structure` trait, whose
    /// calls in those methods are the compiler's walk. No public
    /// conformance is added.
    pub(crate) fn private_templates(&self) -> (&[(DefId, DefId, DefId)], DefId) {
        let rows = self.p.private_templates.get_or_init(|| {
            let known = &self.run.names().known;
            let traits = [known.dbg_structural, known.wire_structural, known.clone];
            let template = |kind, _| kind == hd_iface::ImplKind::Template;
            let mut rows = Vec::new();
            for item in self.p.items.impls(template) {
                let ItemData::Impl {
                    trait_, methods, ..
                } = &item.data
                else {
                    continue;
                };
                let Some(ItemData::Trait(declared)) = traits
                    .contains(trait_)
                    .then(|| self.p.items.get(*trait_))
                    .flatten()
                    .map(|t| &t.data)
                else {
                    continue;
                };
                for &(name, own) in methods {
                    if let Some(&(_, of)) = declared.methods.iter().find(|m| m.0 == name) {
                        rows.push((own, of, *trait_));
                    }
                }
            }
            rows
        });
        (rows, self.run.known.structure)
    }

    /// `def`'s body at `args`, with its types substituted, its impls
    /// rechosen, its facts folded, then, in release, inlined; and owned.
    /// Collection and emission both use it in place of the ordinary body,
    /// and in release its summary decides how the instance takes its
    /// parameters ([`Collected::decide_lending`]). `None` keeps the ordinary body.
    pub(crate) fn instance_body(&self, def: DefId, args: TyList) -> StageResult<Option<Arc<Body>>> {
        // A non-generic item's own body is its one instance's.
        if args == TyList::EMPTY {
            return Ok(None);
        }
        let node = self.node(def, args);
        self.owned_instance(node)
    }
}

impl ProgramEnv for Env<'_> {
    fn source_span(&self, at: hd_tir::ir::SourceAt) -> Option<Span> {
        let module = self.run.item_module(at.item)?;
        if at.node == hd_base::NodeIdx::NONE {
            return Some(self.run.item_span(at.item, 0));
        }
        // A derive instance's nodes are its template method's.
        let module = if at.derived {
            self.run.item_module(self.template_method(at.item)?)?
        } else {
            module
        };
        let source = self.run.src(module.idx());
        Some(source.span(source.parse.tree.node(at.node)))
    }
    fn host_bridge(&self, key: Ty) -> Option<hd_mono::HostBridge> {
        let TyData::TraitValue { def, args, .. } = self.run.pool.get(key) else {
            return None;
        };
        if args != TyList::EMPTY {
            return None;
        }
        let names = self.run.names();
        let path = names.path(def).replace('/', ".");
        let bridge = hd_host_abi::provider_bridge(&path)?;
        let (module, name) = bridge.wire_path.rsplit_once('.')?;
        let wire = names.item(module, name);
        self.p.items.get(wire)?;
        let (module, name) = bridge.adapter.rsplit_once('.')?;
        let adapter = names.item(module, name);
        self.p.items.get(adapter)?;
        Some(hd_mono::HostBridge {
            wire: self.run.pool.bare_trait(wire),
            adapter,
        })
    }
    fn body(&self, def: DefId) -> Option<&Body> {
        self.run.body_of(self.p, def).map(|b| &b.0)
    }
    fn has_body(&self, def: DefId) -> bool {
        // Whether `def` has a body is a fact of the declarations, which
        // every owned key holds: no read of the body's content is noted.
        let path = self.run.paths.hash(hd_base::PathId::from_raw(def.raw()));
        self.p.body_entry(path, def).is_some_and(LazyBody::present)
    }
    fn bounded(&self, def: DefId) -> Option<Vec<bool>> {
        self.sig(def)
            .map(|s| s.generics.iter().map(|g| g.bound.is_some()).collect())
    }
    fn where_bounded(&self, def: DefId) -> bool {
        self.sig(def).is_some_and(|s| !s.wheres.is_empty())
    }
    fn generic_rows(&self, def: DefId) -> Vec<bool> {
        let own = self
            .sig(def)
            .map(|s| &s.generics)
            .or_else(|| self.p.items.get(def).map(|item| &item.generics));
        let parent = self.parent(def);
        let n = parent.map_or(0, |(_, n)| n);
        let mut rows = Vec::with_capacity(n + own.map_or(0, Vec::len));
        rows.resize(n, false);
        if let Some((parent, n)) = parent
            && let Some(item) = self.p.items.get(parent)
        {
            // A trait's implicit Self precedes its declared parameters.
            let start = n.saturating_sub(item.generics.len());
            for (index, generic) in item.generics.iter().enumerate() {
                if let Some(slot) = rows.get_mut(start + index) {
                    *slot = generic.row;
                }
            }
        }
        rows.extend(own.into_iter().flatten().map(|g| g.row));
        rows
    }
    fn ret(&self, def: DefId) -> Option<Ty> {
        if let Some(&ty) = lock(&self.p.supplied_rets).get(&def) {
            return Some(ty);
        }
        if let Some(b) = self.default_body(def) {
            return b.sub_root.first().map(|&r| b.ty[r as usize]);
        }
        if let Some(sig) = self.sig(def) {
            return Some(self.low(sig.ret));
        }
        // A script's init returns `Result[void, dyn Error]` when its top
        // level uses `?` (`module.init.script-try.reference-values`).
        if let Some((b, _)) = self.run.body_of(self.p, def)
            && b.kind == hd_tir::BodyKind::Init
        {
            return b.sub_root.first().map(|&r| b.ty[r as usize]);
        }
        None
    }
    fn parameter_names(&self, def: DefId) -> Option<Vec<String>> {
        self.sig(def).map(|s| {
            s.params
                .iter()
                .map(|(name, _)| {
                    let text = self.run.names().text(*name).to_owned();
                    if text.is_empty() {
                        "_".to_owned()
                    } else {
                        text
                    }
                })
                .collect()
        })
    }

    fn params(&self, def: DefId) -> Option<Vec<Ty>> {
        if let Some(b) = self.default_body(def) {
            return Some(
                (0..b.local_ty.len())
                    .filter(|&l| b.local_flags[l] & hd_tir::ir::local_flags::PARAM != 0)
                    .map(|l| b.local_ty[l])
                    .collect(),
            );
        }
        self.sig(def).map(|s| {
            (0..s.params.len())
                .map(|k| self.crossing_param(s, k, self.low(s.params[k].1)))
                .collect()
        })
    }

    fn suspends(&self, def: DefId) -> bool {
        match self.sig(def) {
            Some(s) => s.suspends,
            None => self.init_suspends(def),
        }
    }
    fn parent(&self, def: DefId) -> Option<(DefId, usize)> {
        let ItemData::Method { owner, .. } = &self.p.items.get(def)?.data else {
            return None;
        };
        let o = self.p.items.get(*owner)?;
        match &o.data {
            // A struct or enum owns its declaration `Structure`'s
            // hidden methods (`crates/hd_mono/DESIGN.md` §12.3).
            ItemData::Impl { .. } | ItemData::Struct(_, _) | ItemData::Enum { .. } => {
                Some((*owner, o.generics.len()))
            }
            ItemData::Trait(_) => Some((*owner, 1 + o.generics.len())),
            _ => None,
        }
    }
    fn generics_owner(&self, def: DefId) -> DefId {
        // A declared item is never a default or facts body: the item
        // table answers for every function, with no decode.
        if self.p.items.get(def).is_some() {
            return def;
        }
        // Else the decoded body's kind, not the owned body: the inliner
        // substitutes a callee's types while its caller's passes wait
        // (`own.rs`), and owning a body there would start another walk.
        // The kind follows from the body's path (a hidden default or
        // facts member), so it is no read of the body's content: an owned
        // form that asks records no read (`own::reading`), and an edit to
        // the body leaves its callers' owned forms in the store (#2637).
        let hash = self.run.paths.hash(hd_base::PathId::from_raw(def.raw()));
        let default = (self.p.body_entry(hash, def))
            .and_then(|b| self.run.decode(b))
            .is_some_and(|(b, _)| {
                matches!(b.kind, hd_tir::BodyKind::Default | hd_tir::BodyKind::Fact)
            });
        if default {
            let p = self
                .run
                .names()
                .paths
                .parent(hd_base::PathId::from_raw(def.raw()));
            return DefId::from_raw(p.raw());
        }
        def
    }
    fn impl_head(&self, impl_: DefId) -> Option<(Ty, TyList, usize)> {
        let it = self.p.items.get(impl_)?;
        match &it.data {
            ItemData::Impl {
                self_ty,
                trait_args,
                ..
            } => Some((
                self.run.pool.erase_fn_deps(*self_ty),
                self.run.pool.erase_fn_deps_list(*trait_args),
                it.generics.len(),
            )),
            _ => None,
        }
    }
    fn impl_method(&self, impl_: DefId, method: DefId) -> Option<DefId> {
        let item = self.p.items.get(method)?;
        if !matches!(item.data, ItemData::Method { .. })
            || !matches!(self.p.items.get(impl_)?.data, ItemData::Impl { .. })
        {
            return None;
        }
        // cost: one existing path-index lookup, independent of impl width.
        // Written and generated methods are interned children of their owner.
        let path = self.run.paths.find(
            hd_base::PathId::from_raw(impl_.raw()),
            hd_intern::PathKind::Member,
            self.run.syms.resolve(item.name),
        )?;
        let def = DefId::from_raw(path.raw());
        matches!(self.p.items.get(def)?.data, ItemData::Method { owner, .. } if owner == impl_)
            .then_some(def)
    }
    fn trait_arity(&self, trait_: DefId) -> usize {
        self.p.items.get(trait_).map_or(0, |i| i.generics.len())
    }
    fn cold(&self, def: DefId) -> bool {
        self.p
            .items
            .get(def)
            .is_some_and(|i| i.inline() == hd_iface::iface::COLD)
    }
    fn never_inline(&self, def: DefId) -> bool {
        self.p.items.get(def).is_some_and(|i| {
            matches!(
                i.inline(),
                hd_iface::iface::INLINE_NEVER | hd_iface::iface::COLD
            )
        })
    }
    fn builtin_reads(&self, def: DefId) -> Option<u64> {
        let reads = self.p.items.get(def)?.builtin_reads(&self.run.pool)?;
        (!self.has_body(def)).then_some(reads)
    }
    fn intrinsic(&self, def: DefId) -> Option<String> {
        let k = self.p.items.get(def)?.intrinsic()?;
        Some(self.run.syms.resolve(k).to_owned())
    }
    fn data_fields(&self, def: DefId) -> Option<Vec<Ty>> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Struct(fs, _) => Some(fs.iter().map(|f| self.low(f.ty)).collect()),
            // A newtype is a data value of its one inner value.
            ItemData::Newtype(inner, ..) => Some(vec![self.low(*inner)]),
            _ => None,
        }
    }
    fn enum_variant_names(&self, def: DefId) -> Option<Vec<(String, Vec<String>)>> {
        let ItemData::Enum { variants, .. } = &self.p.items.get(def.get()?)?.data else {
            return None;
        };
        let names = self.run.names();
        Some(
            variants
                .iter()
                .map(|v| {
                    (
                        names.text(v.name).to_owned(),
                        v.fields
                            .iter()
                            .map(|f| names.text(f.name).to_owned())
                            .collect(),
                    )
                })
                .collect(),
        )
    }
    fn data_field_names(&self, def: DefId) -> Option<Vec<String>> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Struct(fs, _) => {
                let names = self.run.names();
                Some(fs.iter().map(|f| names.text(f.name).to_owned()).collect())
            }
            _ => None,
        }
    }
    fn path_hash(&self, def: DefId) -> Hash128 {
        self.run.names().path_hash(def)
    }
    fn const_text(&self, p: hd_base::PathId) -> String {
        self.run.names().paths.segment(p).to_owned()
    }
    fn type_name(&self, def: DefId) -> String {
        if let Some(name) = self.prelude_name(def) {
            return name.to_owned();
        }
        let names = self.run.names();
        let (module, name) = (self.run.item_module_text(def), names.display_name(def));
        // A package name's `-` is written `_` (trait.typeid.name.package).
        // The name is also the identity a `TypeId` compares, so a package
        // that shares its name with an earlier one keeps its own module
        // root here (`module.package.identity-part`).
        format!("{}.{name}", module.replace('-', "_"))
    }
    fn source_type_name(&self, def: DefId) -> String {
        self.run.names().display_name(def).to_owned()
    }
    fn printed_name(&self, def: DefId) -> String {
        if let Some(name) = self.prelude_name(def) {
            return name.to_owned();
        }
        let names = self.run.names();
        let (module, name) = (self.run.item_module_text(def), names.display_name(def));
        format!("{}.{name}", self.run.printed_module(&module))
    }
}

impl Env<'_> {
    /// Trait `trait_`'s direct supertraits; none for any other item.
    fn supertraits(&self, trait_: DefId) -> &[Ty] {
        self.p.items.get(trait_).map_or(&[], Item::supertraits)
    }
}

/// Diagnostics of a run by stable module order, for tests.
#[must_use]
pub fn messages(o: &Output) -> Vec<String> {
    let mut v: Vec<String> = o
        .diags
        .content_order()
        .into_iter()
        .map(|i| o.diags.get_text(o.diags.message[i]).to_owned())
        .collect();
    v.dedup();
    v
}

/// Joins a module's derived methods to its items: each derived
/// implementation lists its derive instances among its methods; its
/// `Structure`'s methods stay hidden members, which `impl_method` finds
/// for a call of `Structure` (`crates/hd_mono/DESIGN.md` §12.3).
fn add_derived_methods(names: &Names<'_>, items: &mut Vec<Item>, derived: &[Item]) {
    for d in derived {
        let ItemData::Method { owner, .. } = d.data else {
            continue;
        };
        if d.def != names.member(owner, hd_intern::PathKind::Member, names.text(d.name)) {
            continue;
        }
        if let Some(ItemData::Impl { methods, .. }) = items
            .iter_mut()
            .find(|i| i.def == owner)
            .map(|i| &mut i.data)
            && !methods.iter().any(|(n, _)| *n == d.name)
        {
            methods.push((d.name, d.def));
        }
    }
    items.extend(derived.iter().cloned());
}

/// Constant-time policy; captured once and passed through every checking context.
const fn verifies_tir(debug: bool, checked: bool, requested: bool) -> bool {
    debug || checked || requested
}
