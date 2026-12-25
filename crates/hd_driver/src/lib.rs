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

use hd_base::wire::{Reader, Writer};
pub use hd_base::{BuildProfile, EngineTarget, OptLevel, WasmTarget};
use hd_base::{
    DefId, FileId, Hash128, ModuleId, NotImplemented, PathId, Span, StageResult, UnitId,
};
use hd_cache::{
    CacheStore, EntryKind, FileApi, MemoryStore, check_key, hdr_key, iface_key, init_key,
    parse_key, prog_key, reads_key, toolchain_key,
};
use hd_check::BodyCx;
use hd_check::init::InputBinding;
use hd_check::opt_ins::{self, Derived, HeadIndex, declaration_bodies, traitless, traitless_for};
use hd_check::ported::{Flow, Joint, Ported};
use hd_check::structure::FactBodies;
use hd_diag::{Code, DiagBuf, Severity};
use hd_intern::{PathTable, ShardedInterner};
pub use hd_layout::Niche;
use hd_mono::layout::{LayoutEnv, StdKind};
use hd_mono::{Collected, HostItems, ProgramEnv};
use hd_project::{
    MemorySources, ModuleGraph, ModuleTable, PackageIn, Role, Scope, SourceEntry, SourceSet,
};
use hd_resolve::iface::IfaceIndex;
use hd_resolve::{Item, ItemData, Items, Lookup, ModOut, Names, Src, UnitIface};
use hd_sched::{ExtTask, SerialOrder, SerialScheduler, Spawn, TaskGraph, TaskId, TaskKind};
use hd_syntax::Parse;
use hd_tir::Body;
use hd_types::solver::{
    Declarations, GlobalMemo, ImplRef, ImplUniverseId, ImplView, Impls, MemberStep, OWN_TABLE,
    OwnerMap, SealedTraits, TableSolver, TuplePlans, TypeDecl, UnitImpls, UniverseImpls,
    unit_table,
};
use hd_types::{InternPool, Ty, TyData, TyList};
pub use hd_wasm::views::{CountAction, CountOperation, CountedLeaf, FieldLayout, TypeLayout};
pub use hd_wasm::{FunctionOrigins, InstructionOrigin, StaticData};

// The web compiler builds without the analysis hook; `analysis_off.rs`
// holds the no-op twin of each hook the run calls.
#[cfg_attr(not(feature = "analysis"), path = "analysis_off.rs")]
pub mod analysis;
pub mod bench;
mod checked;
mod checked_rooms;
mod chunks;
pub use chunks::ChunkPrice;
mod contexts;
mod dbg;
mod diag_rows;
pub mod diagnostics;
pub mod ide;
#[cfg(feature = "rust-resolve")]
mod import_hints;
mod joint;
mod opt_answers;
pub mod opt_stage;
mod own;
mod package_result;
pub use own::copy_report_label;
mod positions;
mod reach;
mod remote;
mod report;
#[cfg(feature = "rust-resolve")]
mod resolve_trace;
#[cfg(not(feature = "rust-resolve"))]
#[path = "resolve_trace_off.rs"]
mod resolve_trace;
mod unit_stage;
pub use resolve_trace::ResolveTrace;
mod rows;
pub mod selfhost;
mod skims;
mod stamps;
mod stdlib;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;
pub use stdlib::StandardLibrary;
mod unit_decls;
pub mod work;
pub use hd_base::lines::count_indexed_bytes;
pub use texts::Texts;

include!(concat!(env!("OUT_DIR"), "/std_manifest.rs"));

/// The module of the entry and test-case result glue ([`RT_SOURCE`]).
pub const ENTRY_MODULE: &str = hd_resolve::known::ENTRY_MODULE;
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
        .module(hd_resolve::known::RUNTIME_MODULE)
        .into_iter()
        .chain(table.modules.iter().filter_map(|module| {
            let child = module
                .path
                .strip_prefix(hd_resolve::known::RUNTIME_MODULE)?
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
pub use report::{Counters, PipelineReport, Tally};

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

/// The extra roots of one collection, in the order `hd_mono::collect`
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

/// A function body of `Body(m)`: its item and declaration, and the body
/// M1 checked for it with that body's diagnostics.
type BodySlot<'a> = (
    DefId,
    hd_syntax::NodeRef<'a>,
    Option<(StageResult<Body>, DiagBuf)>,
);

/// A function body checked in a forked context: the body, its own
/// diagnostics, and what it added to the module's state.
type ForkedBody = (StageResult<Body>, DiagBuf, hd_check::fork::BodyLeft);

/// What the caller supplies.
pub struct Host<'a> {
    /// The installed std source tree or browser bundle, supplied by the host.
    pub std: &'a StandardLibrary,
    /// Item paths whose checked bodies the output renders (golden tests),
    /// and, when collection reads them, the bodies after the ownership
    /// passes ([`Output::own_text`]); a path ending in `*` renders every
    /// body whose path starts with what precedes it (`app/*`, the stage
    /// fixtures of `hd_testkit::stages`).
    /// Rendering is available with the default-enabled `fixtures` feature.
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
pub const ENGINE_MODULE: &str = hd_resolve::known::ENGINE_MODULE;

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
/// readable text (`hd_check::render`) and each instruction's syntax node,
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
    pub layout: hd_wasm::views::TypeLayout,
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
    pub scopes: Vec<(String, Vec<(String, hd_resolve::Named)>)>,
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
    /// The trait solver's memo hits and misses over the run (a counter;
    /// with several threads it varies from run to run).
    pub memo: hd_types::solver::MemoStats,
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

    /// The syntax tree for one output file, reusing the parse retained by
    /// this build when it has one. A warm cache hit may retain only source
    /// text; analysis clients then materialize syntax without rechecking a
    /// body or changing the ordinary Check entry.
    #[must_use]
    pub fn source_parse(&self, file: usize) -> Option<Arc<hd_syntax::Parse>> {
        let input = self.position_inputs.get(file)?;
        if let Some(parse) = &input.parse {
            return Some(Arc::clone(parse));
        }
        let text = self.texts.get(file)?;
        Some(Arc::new(hd_syntax::parse(text.as_bytes())))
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
    hd_resolve::anchor::Anchor,
    String,
    Vec<IfaceFix>,
    Vec<IfaceLabel>,
)>;

/// A secondary location anchored to its declaration, including other modules.
struct IfaceLabel {
    module: String,
    anchor: hd_resolve::anchor::Anchor,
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
    edits: Vec<(usize, hd_resolve::anchor::Anchor, u32, u32, String)>,
}

/// A module's TIR and body diagnostics after `Body(m)`, the hidden
/// methods its derivations add (`crates/hd_tir/DESIGN.md` §4.13.9), and the
/// results and rows inferred for its private callables (§4.13.1).
struct BodyOut {
    bodies: Vec<Body>,
    /// Those of `@cfg` functions, by index.
    configured: Vec<(usize, BuildProfile)>,
    diags: DiagBuf,
    derived: Vec<Item>,
    inferred: Vec<hd_check::results::Inferred>,
    summary: hd_check::init::InitSummary,
    dbg: Vec<hd_check::DbgRef>,
    bindings: Vec<InputBinding>,
    generic_edges: Vec<hd_check::inst_cycles::Edge>,
    /// What hd's checks of several modules read of it, in place of
    /// `generic_edges`, `summary` and `reach`: its part of its unit's, the
    /// bindings that only their statement stores, and its flow.
    joint: Joint,
    flow: Option<(Vec<DefId>, Flow)>,
    reach: hd_check::crossing::Reach,
}

/// A module's init body at its instance, its hash, and the value each
/// binding it stores once is given (`hd_opt::static_data::stored_globals`).
type InitSource = (Arc<Body>, Hash128, HashMap<DefId, u32>);

/// One cached body's diagnostic-only closure location query.
struct ClosureLocations {
    at: std::ops::Range<usize>,
    nodes: OnceLock<Option<Vec<hd_base::NodeIdx>>>,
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
    /// Diagnostic-only body index, allocated only when an origin is queried.
    closure_sources: OnceLock<HashMap<Hash128, ClosureLocations>>,
    /// The init summary (the entry's section 5), which `InitOrder` reads.
    summary: Box<[u8]>,
    content: Hash128,
    has_errors: bool,
    generic_edges: Vec<hd_check::inst_cycles::Edge>,
    joint: Joint,
    /// The module's part of the package's crossing reach graph
    /// (`fn.crossing.global`), which the package join reads.
    reach: hd_check::crossing::Reach,
    has_opaque: bool,
    /// The module has an init body, known without reading the entry's bodies.
    has_init: bool,
    /// Offset of the promise locations in check metadata, zero if absent.
    inline_offset: usize,
}

/// One cached generated traversal and its immutable handle dependencies.
struct SuppliedFamily {
    bodies: Vec<Body>,
    index: HashMap<DefId, usize>,
    hash: Hash128,
    inlineable: bool,
    factories_read_only: bool,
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
    /// Where each impl's row lives: its unit's table.
    impl_rows: HashMap<DefId, ImplRef>,
    /// The program's impl universe: every unit of the program. A build
    /// sees the whole program, so the universe is not narrowed to a
    /// closure (`crates/hd_check/DESIGN.md` (trait solver) §3.2).
    universe: ImplUniverseId,
    extra: Arc<UniverseImpls>,
    /// A test program's impls that no unit table holds: those of the
    /// `tests:` blocks, which only the test role checks
    /// (`names.tests.module-items`, `module.test.code`). The program view
    /// reads them as its own table, so a memo entry that probed one is
    /// never shared with a library-role context, nor one of theirs used
    /// here. Empty outside a test run.
    test_impls: hd_types::solver::ImplTable,
    /// Each closure type's run-time tuple (`LayoutEnv::closure_repr`),
    /// made once from its item's decoded body.
    closure_reprs: Mutex<HashMap<Ty, Option<Ty>>>,
    /// The declarations with a `std.rt.Drop` implementation, found once
    /// on the first layout that asks.
    drop_defs: OnceLock<hd_base::HashSet<DefId>>,
    /// The dev ownership walks' store probes (`own::Run::owned_bottom_up`):
    /// each node probed or walked, and the probes no walk has taken yet.
    probes: Mutex<own::Probes>,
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
                for &(module, bindings) in hd_resolve::PRELUDE {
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
    known: Arc<hd_resolve::KnownItems>,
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
    items: hd_resolve::Items,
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
        let items = hd_resolve::decode_lazy_in(&names, entry.clone(), range)?.0;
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
    items: &hd_resolve::Items,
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
    Check(Box<hd_resolve::Items>),
    Interface(Arc<UnitIface>),
}

impl ItemSource {
    fn items(&self) -> &hd_resolve::Items {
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
    fn impls(&self, want: fn(hd_resolve::ImplKind, bool) -> bool) -> impl Iterator<Item = &Item> {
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
    fn add_checked(&mut self, items: hd_resolve::Items) {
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
        .module_of_use(hd_resolve::known::TESTING_MODULE)
        .is_some_and(|t| table.modules[t.idx()].package != package);
    if testing_elsewhere {
        if table.modules[m].role == hd_project::Role::Test {
            uses.push(hd_resolve::known::TESTING_MODULE.to_owned());
            refs.push(namespace_ref(hd_resolve::known::TESTING_MODULE));
        } else if file.has_tests_block {
            test_uses.push(hd_resolve::known::TESTING_MODULE.to_owned());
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
    if module != hd_resolve::known::CORE_MODULE {
        for (row, names) in hd_resolve::known::prelude_rows(module) {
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
    let paths = hd_resolve::known::PRELUDE
        .iter()
        .map(|(p, _)| *p)
        .chain(hd_resolve::known::item_modules().iter().map(String::as_str))
        .chain(hd_resolve::known::BUILTIN_HOMES.iter().map(|(_, p)| *p));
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
type TestsOut = (Vec<Item>, Vec<hd_check::tests::TestReg>);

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

/// One tuple template's member steps, computed once (`crates/hd_check/DESIGN.md` (trait solver)
/// §3.9); `None` for a template whose body does not check.
type PlanCell = Arc<OnceLock<Option<Arc<[MemberStep]>>>>;

/// `src/lib.hd` lowered for a REPL session: its scope, its kinds, and its
/// private items, which no interface carries.
struct LibScope {
    scope: hd_resolve::ModuleScope,
    #[cfg(feature = "rust-resolve")]
    kinds: hd_resolve::Kinds,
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
fn repl_texts(
    table: &ModuleTable,
    session: Option<&Session>,
    repl: &ReplInputs,
    text: &mut dyn FnMut(usize) -> Arc<str>,
    files: &skims::FileSkims<'_>,
) -> Option<ModuleTexts<'static>> {
    let start = repl.input?;
    let n = table.modules.len();
    let mut texts: Vec<Arc<str>> = vec![Arc::from(""); n];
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
        texts[m] = text(m);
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
        texts: Texts::ready(texts),
        skims,
        reached,
    })
}

/// The module texts a run reads, by module: an unread module's is empty.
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

/// A lifted generic local function's template, or `None` where its copy
/// failed (`hd_tir::ir::function_template`).
type LiftedTemplate = Option<Arc<Body>>;
/// How each type counts and its shape ([`hd_wasm::Input::shim`]), by the
/// portion counted.
type ShimAnswers = HashMap<(Ty, hd_layout::shims::Portion), (hd_layout::shims::Count, Hash128)>;

type ContextUniverse = (contexts::UnitSet, ImplUniverseId, Arc<UniverseImpls>);
type ContextUniverses = HashMap<Option<usize>, ContextUniverse>;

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
    boundary_traits: HashSet<DefId>,
    bound_rows: unit_stage::BoundRows,
    host_packages: Vec<HostPackage>,
    /// Each `[host]` entry that names a C provider, built once from
    /// `host_packages` ([`HostIndex`]).
    host_index: HostIndex,
    host_contract_key: Option<Hash128>,
    table: ModuleTable,
    /// The run's module trie nodes mapped to project rows. Never cast between
    /// `PathId` and `ModuleId`: the tables have unrelated insertion orders.
    module_nodes: HashMap<PathId, ModuleId>,
    texts: Texts<'a>,
    span_indexes: Vec<OnceLock<hd_resolve::anchor::SpanIndex>>,
    pool: Arc<InternPool>,
    paths: Arc<PathTable>,
    /// The compiler-known std items, resolved once for the run.
    known: Arc<hd_resolve::KnownItems>,
    syms: Arc<ShardedInterner>,
    /// Per unit: its impl table and `arg_impls` section, built once per
    /// run from its interface on first use.
    unit_impls: Vec<OnceLock<Option<Arc<UnitImpls>>>>,
    toolchain: Hash128,
    package_key: Hash128,
    /// Which program this is across runs ([`hd_wasm::UnitStore::program`]):
    /// its root source set's identity and its goal's entry.
    program_identity: Hash128,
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
    /// The run's key for the layout cache its bodies share on each
    /// thread outside a link (`hd_layout::cached_for_run`): unique per
    /// run in the process, so no body reads another run's layouts.
    layout_key: u64,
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
    /// Per unit: what the ported check stage gave of each of its modules
    /// ([`Run::ported_bodies`]).
    ported: Vec<OnceLock<Result<Option<Vec<Ported>>, NotImplemented>>>,
    /// Per module: the same of one that is checked with its `tests:` block,
    /// alone ([`Run::checked_with_tests`]).
    ported_tests: Vec<OnceLock<Result<Option<Vec<Ported>>, NotImplemented>>>,
    /// The first body found to hold poison when no error was reported yet
    /// ([`Run::settle_poison`]).
    unexplained_poison: Mutex<Option<String>>,
    /// With [`Packages::resolve_trace`], each built unit's trace.
    resolve_traces: Option<Mutex<Vec<ResolveTrace>>>,
    /// Per module that declares a derivation template: its items and scope,
    /// lowered once per run for the opt-ins that instantiate it.
    template_mods: Vec<OnceLock<Option<ModOut>>>,
    /// Per unit: the templates outside std that its interface holds, as
    /// (declaring module path, trait), found on first use; the trait is
    /// `None` for a tuple template.
    unit_templates: Vec<OnceLock<Vec<UnitTemplate>>>,
    body: Vec<OnceLock<Option<BodyOut>>>,
    check: Vec<OnceLock<Option<CheckOut>>>,
    /// Per module, in a test run: the checked `tests:` blocks (a miss).
    tests: Vec<OnceLock<TestsOut>>,
    /// Per module, in a test run: the registrations its check entry holds.
    regs: Vec<OnceLock<Vec<hd_check::tests::TestReg>>>,
    /// Each module's references to `dbg` (`module.dbg.release`).
    dbg_refs: Vec<OnceLock<Vec<hd_check::DbgRef>>>,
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
    /// Per REPL input: the session scope its own scope is nested in.
    #[cfg(feature = "rust-resolve")]
    session_scopes: Vec<OnceLock<Arc<hd_resolve::SessionScope>>>,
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
    /// Per REPL input: its input interface's top-level bindings, read from
    /// its `check` entry (`cli.repl.declarations.bindings`).
    input_bindings: Vec<OnceLock<Vec<InputBinding>>>,
    /// Per module: the bindings only their statement stores, read from
    /// its init summary once ([`Run::module_constants`]), with a digest
    /// of the set that a fold's recorded reads compare across builds;
    /// and its init body at its instance, made once for the optimizer to
    /// read their values from (`hd_opt::static_data`).
    constants: Vec<OnceLock<(HashSet<DefId>, Hash128)>>,
    init_sources: Vec<OnceLock<Option<InitSource>>>,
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
    memo: Box<GlobalMemo>,
    /// Which unit declares what (`crates/hd_check/DESIGN.md` (trait solver) §3.2), built on first use.
    owners: OnceLock<OwnerMap>,
    /// The units whose impls were built, in id order: the program view's
    /// walk (`Run::with_env`), built once per run.
    built_units: OnceLock<Vec<u32>>,
    /// The run's layout memo, keyed by type id (`own::TypeFacts`): the
    /// facts the ownership passes ask of a type, each computed once per run
    /// from its parts' entries. Whether it holds a counted leaf, whether
    /// it is a local reference or a counted owning reference, and what
    /// references it may hold.
    own_types: Mutex<own::TypeTable>,
    /// Lazily indexed type edges used to find shared reference fields.
    own_place_parts: Mutex<HashMap<own::PlacePart, Option<Ty>>>,
    own_place_substs: Mutex<own::PlaceSubstitutions>,
    /// Whether a value of a type may be copied, per run (`own.rs`,
    /// `OwnCx::copies`).
    copy_types: Mutex<own::CopyFacts>,
    /// Whether a value of a type holds a `std.rt.Drop` value, per run
    /// (`Env::holds_drop_value`): each type and its parts answered once,
    /// however many bodies ask.
    drop_types: Mutex<HashMap<Ty, bool>>,
    /// How each parameter of a callee passes its argument, by the
    /// callee's item, the parameter and the argument count (`own.rs`).
    own_params: Mutex<HashMap<(DefId, u32, u32), hd_tir::own::Pass>>,
    /// Selected cold parameter types and whether the slot lends its receiver,
    /// keyed by the fixed-width callee record.
    own_cold: Mutex<HashMap<Vec<u32>, Option<own::ColdSignature>>>,
    /// Checked-body pass-through result facts, independent of summary order.
    own_return_shapes: Mutex<HashMap<DefId, Arc<OnceLock<Option<u8>>>>>,
    /// Borrowed-result layout eligibility at a concrete instance, queried once.
    own_return_layouts: Mutex<HashMap<own::Node, Arc<OnceLock<Option<u8>>>>>,
    /// Each generic instance's body after the passes
    /// (`ProgramEnv::instance_body`), owned once by the bottom-up walk
    /// (`own::Run::owned_bottom_up`); `None` where the passes refused it.
    instances: Mutex<HashMap<own::Node, Option<Arc<Body>>>>,
    /// Each lifted generic local function's own template
    /// (`hd_tir::ir::function_template`), once per item and function.
    lifted: Mutex<HashMap<(DefId, usize), LiftedTemplate>>,
    /// Each template's generic local functions (`hd_tir::ir::Lifting`),
    /// once per item.
    liftings: Mutex<HashMap<DefId, Arc<hd_tir::ir::Lifting>>>,
    /// The roots only the entry calls (`OwnCx::entry_root`): `main`, or the
    /// test cases. Collection sets them before it asks for a body.
    entry_roots: OnceLock<hd_base::HashSet<DefId>>,
    /// Whether each instance argument only names toolchain declarations.
    std_arguments: Mutex<HashMap<Ty, bool>>,
    /// [`hd_mono::facts::SourceEnv::fact_start_forwards`], once per run.
    fact_forwards: OnceLock<Arc<[(DefId, TyList)]>>,
    language_metadata: OnceLock<Option<contexts::Metadata>>,
    context_universes: Mutex<ContextUniverses>,
    iface_index: IfaceIndex,
    /// Per tuple template: its member steps (`crates/hd_check/DESIGN.md` (trait solver) §3.9),
    /// computed once per run from its body on first use.
    tuple_plans: Mutex<HashMap<DefId, PlanCell>>,
    /// Definition sites recorded while nominal closure types are created.
    closure_sources: Mutex<HashMap<(DefId, u32), (FileId, hd_base::NodeIdx)>>,
    /// The root package's modules, package-relative, that declare a host
    /// trait its manifest binds to a C provider: their entries stay whole
    /// for the C tables (`Run::c_tables_read`). Found on first use.
    c_modules: OnceLock<BTreeSet<String>>,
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
    probed: OnceLock<Vec<hd_check::comparison::Member>>,
    bindings: OnceLock<Vec<hd_check::comparison::Binding>>,
    /// For a narrowed check, once the skims are in: per module whether a
    /// check root reaches it, and the units of those modules' closures
    /// ([`Run::builds`], [`Run::builds_module`]).
    check_scope: OnceLock<Option<(Vec<bool>, Vec<bool>)>>,
    /// Real-use closure of the fixed implicit language providers, once per run.
    language_units: OnceLock<Vec<UnitId>>,
    language_context: OnceLock<contexts::UnitSet>,
    language_key: OnceLock<Option<Hash128>>,
    /// Std's import index as the store holds it, once the front stage asked.
    index_entry: OnceLock<Option<hd_resolve::iface::ImportIndex>>,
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

pub use hd_check::host::HostPackage;

/// All declared `[host]` paths and the C providers indexed for [`Run`]'s
/// C-bound queries: each one's library by (package, trait path), and each
/// one's trait path by (package, library, trait name), the entry symbol's
/// parts. Cost: one pass over every package's entries, once per run; a
/// query is one hash probe.
#[derive(Default)]
struct HostIndex {
    declared: HashMap<(u16, String), usize>,
    library: HashMap<(u16, String), String>,
    by_entry: HashMap<(u16, String, String), String>,
}

impl HostIndex {
    fn new(packages: &[HostPackage]) -> Self {
        let mut index = Self::default();
        for (at, p) in packages.iter().enumerate() {
            for e in p
                .declarations
                .iter()
                .flat_map(|d| d.providers.iter().flatten())
            {
                index
                    .declared
                    .entry((p.package, e.trait_path.clone()))
                    .or_insert(at);
                let Some(library) = e.c.as_ref() else {
                    continue;
                };
                index
                    .library
                    .insert((p.package, e.trait_path.clone()), library.clone());
                let name = e.trait_path.rsplit('.').next().unwrap_or_default();
                // The first entry wins, as a scan in entry order found it;
                // a second is `cli.host.c.entry-unique`'s error.
                index
                    .by_entry
                    .entry((p.package, library.clone(), name.to_owned()))
                    .or_insert_with(|| e.trait_path.clone());
            }
        }
        index
    }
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

/// The C table of trait `def` from its checked items, which `item_of`
/// finds by definition, and the handle traits its methods return
/// (`module.host.package.c-handles`); `None` when a row is refused, whose
/// error stops the build. The table's `module` is left for the caller.
/// Cost: one item lookup per method, one visit per parameter.
fn c_table_of_items(
    names: &hd_resolve::Names<'_>,
    def: DefId,
    item_of: &dyn Fn(DefId) -> Option<hd_resolve::Item>,
    handle: bool,
) -> Option<(hd_host_abi::c::Table, Vec<DefId>)> {
    let item = item_of(def)?;
    let ItemData::Trait(t) = &item.data else {
        return None;
    };
    let path = names.path(def);
    let mut handles = Vec::new();
    let mut methods = Vec::with_capacity(t.methods.len());
    for &(name, m) in &t.methods {
        let method = item_of(m)?;
        let sig = method.sig()?;
        let span = |k: usize| {
            let k = u16::try_from(k).ok()?;
            sig.spans.iter().find(|(p, _)| *p == k).map(|&(_, e)| e)
        };
        let params = sig
            .params
            .iter()
            .enumerate()
            .skip(usize::from(sig.receiver))
            .map(|(k, p)| {
                let row = hd_check::header::c_param(names, p.1, sig.suspends, span(k)).ok()?;
                Some((names.text(p.0).to_owned(), row))
            })
            .collect::<Option<Vec<_>>>()?;
        let result = hd_check::header::c_result(names, sig.ret, sig.suspends).ok()?;
        if let hd_host_abi::c::Ret::Handle(_) = result {
            handles.extend(hd_check::header::c_handle(names, sig.ret));
        }
        methods.push(hd_host_abi::c::Method {
            name: names.text(name).to_owned(),
            params,
            result,
            suspends: sig.suspends,
        });
    }
    Some((
        hd_host_abi::c::Table {
            module: String::new(),
            trait_name: path.rsplit(['.', '/']).next().unwrap_or("").to_owned(),
            handle,
            methods,
        },
        handles,
    ))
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
    /// Whether the output holds the resolve stage's inputs and scope view
    /// of each unit whose interface the run builds
    /// ([`Output::resolve_traces`]), which the self-host harness compares
    /// with the ported stage's (#3384).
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
    /// Verify the ownership passes' output (`hd_tir::ir::verify_owned`)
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
    known: Arc<hd_resolve::KnownItems>,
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
    /// Header findings and use diagnostics have a stricter key than the
    /// interface (in particular, body-only uses can change).
    header: Option<(Hash128, [Vec<u8>; 2])>,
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
/// decides nothing, so every program shares std's entries.
fn root_settings_key(profile: Option<&[String]>) -> Hash128 {
    let mut k = hd_base::StableHasher::new("root-settings");
    if let Some(traits) = profile {
        k.u64(1);
        for t in traits {
            k.str(t);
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
/// std alone, optimized, built once per toolchain and std and kept in
/// `host.store` under that key, so a later run reads it back. A failed
/// build is an error that names its diagnostics.
pub fn engine_wasm(host: &Host<'_>) -> Result<Arc<[u8]>, String> {
    // The property engine is a module of its own, which talks to the
    // program under test through the host, so it is Wasm32 for programs of
    // either target.
    let key = toolchain(
        WasmTarget::Wasm32,
        &format!("engine;std={:032x}", host.std.hash.0),
    );
    if let Some(wasm) = host.store.get(EntryKind::Link, &key) {
        return Ok(wasm);
    }
    let packages = Packages {
        level: OptLevel::Optimized,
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
    fn precomputed_skim(&self, path: &str) -> Option<Arc<hd_project::file_skim::FileSkim>> {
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
    } = repl_texts(&table, packages.session, &repl_inputs, &mut text, &files).unwrap_or_else(
        || {
            let n = table.modules.len();
            ModuleTexts {
                texts: lazy.clone(),
                skims: (0..n).map(|_| None).collect(),
                reached: None,
            }
        },
    );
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
        let known = hd_resolve::KnownItems::new(&paths);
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
    let boundary_traits = bound.iter().filter_map(|p| def(p)).collect();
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
    let profile = profile.iter().filter_map(|p| def(p)).collect();
    let root_settings = root_settings_key(packages.profile.as_deref());
    let check_package = root_package_key(package, packages.profile.as_deref());
    let identity = program_identity(identities[0].0, goal);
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
        program_identity: identity,
        root_settings,
        check_package,
        host_reads,
        boundary_traits,
        bound_rows,
        profile,
        host_packages: packages.host_packages.clone(),
        host_index: HostIndex::new(&packages.host_packages),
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
        layout_key: {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        },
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
        ported: (0..nf).map(|_| OnceLock::new()).collect(),
        ported_tests: (0..n).map(|_| OnceLock::new()).collect(),
        unexplained_poison: Mutex::default(),
        resolve_traces: packages.resolve_trace.then(Mutex::default),
        template_mods: (0..n).map(|_| OnceLock::new()).collect(),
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
        #[cfg(feature = "rust-resolve")]
        session_scopes: (0..n).map(|_| OnceLock::new()).collect(),
        repl_inputs,
        reached,
        check_roots: packages.check_roots.clone(),
        check_output: packages.check_output,
        query: packages.query.clone(),
        written: if matches!(&packages.query, Some(q) if q.ask == ide::Ask::Uses) {
            (0..n).map(|_| OnceLock::new()).collect()
        } else {
            Vec::new()
        },
        input_bindings: (0..n).map(|_| OnceLock::new()).collect(),
        constants: (0..n).map(|_| OnceLock::new()).collect(),
        init_sources: (0..n).map(|_| OnceLock::new()).collect(),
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

/// Which program a build makes, across runs: its root source set's
/// identity (`SourceSet::identity`; an unnamed set's is its package
/// name, as its rows' is) and its goal's entry. Two programs whose
/// exports agree, as every `main` program's do, keep their objects apart
/// (#3342), as rustc keeps an incremental directory per crate.
fn program_identity(root: Hash128, goal: &Goal) -> Hash128 {
    let mut h = hd_base::StableHasher::new("program-identity-v1");
    h.hash(root);
    match goal {
        Goal::Program { entry } => {
            h.u8(0);
            h.str(entry);
        }
        Goal::Tests { module, filter } => {
            h.u8(1);
            h.str(module.as_deref().unwrap_or(""));
            h.str(filter.as_deref().unwrap_or(""));
        }
        Goal::Scenario { entry, .. } => {
            h.u8(2);
            h.str(entry);
        }
        Goal::Fixture { modules } => {
            h.u8(3);
            h.u32(u32_of(modules.len()));
            for module in modules {
                h.str(module);
            }
        }
        Goal::ReplInput { input } => {
            h.u8(4);
            h.u32(*input);
        }
        Goal::Analyze => h.u8(5),
        Goal::CheckTests => h.u8(6),
        Goal::Engine => h.u8(7),
    }
    h.finish()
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
    hd_check::host::check_host_declarations(
        &run.table,
        &run.texts,
        &|m| run.skim_of(m).file.host_marker,
        &run.parse,
        &packages.host_packages,
        &packages.host_declaration_sources,
        &mut lock(&run.diags),
    );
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
                position_inputs[m].insert(
                    hash,
                    run.paths.display(path).to_string(),
                    body,
                    &run.syms,
                );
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
            .map_or_else(Vec::new, |t| std::mem::take(&mut *lock(t))),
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
        memo: run.memo.stats(),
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
        // No parse is kept: a caller that needs one parses the text
        // (`Output::source_parse`). The files share one empty input.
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
        memo: hd_types::solver::MemoStats::default(),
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
    rows: &[(u32, u32, u32, hd_resolve::anchor::Anchor)],
) -> HashMap<(DefId, u32), (u32, hd_resolve::anchor::Anchor)> {
    rows.iter()
        .filter_map(|(i, m, slot, a)| Some(((*items.defs().get(*i as usize)?, *slot), (*m, *a))))
        .collect()
}

impl Run<'_> {
    fn simd_reference_calls(
        &self,
        body: &mut Body,
        hash: Hash128,
        items: Option<&ProgramItems>,
    ) -> Hash128 {
        use hd_intern::PathKind;
        let names = self.names();
        if items.is_none_or(|items| items.get(names.known.simd).is_none()) {
            return hash;
        }
        let module = hd_resolve::known::SIMD_MODULE;
        let owner = names.member(
            DefId::from_raw(names.module(module).raw()),
            PathKind::Impl,
            "impl[T < Lane, N < const usize] Simd[T, N]",
        );
        let from_fn = names.member(owner, PathKind::Member, "from_fn");
        let from_list = names.member(owner, PathKind::Member, "from_list");
        let b = &names.known.boundary;
        let items = (from_fn, from_list, b.push, b.list_with_capacity);
        let changed = hd_tir::replay::pass(
            || Some((&self.pool, &self.paths, &self.syms)),
            "simd_reference",
            body,
            |body, rec| {
                rec.given("items", items);
                let (from_fn, from_list, push, with_capacity) = items;
                hd_opt::simd_reference::fold(
                    &self.pool,
                    body,
                    from_fn,
                    from_list,
                    push,
                    with_capacity,
                )
            },
        );
        if !changed {
            return hash;
        }
        let mut digest = hd_base::StableHasher::new("simd-from-fn-v1");
        digest.hash(hash);
        digest.hash(names.path_hash(from_fn));
        digest.hash(names.path_hash(from_list));
        digest.finish()
    }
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
        cfg!(feature = "fixtures")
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
        if !cfg!(feature = "fixtures") || self.host.render_tir.is_empty() {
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

    /// Reports a stop at the construct, or at the sentinel span when the
    /// stage has no position: a construct this build does not support, or
    /// a compiler bug ([`NotImplemented::bug`]).
    fn stop(&self, s: Stage, e: &NotImplemented) {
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
    /// ([`hd_check::init::InitSummary::constants`]), and their digest:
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
        self.put_flagged(kind, key, sections, 0);
    }

    fn put_flagged(&self, kind: EntryKind, key: Hash128, sections: &[&[u8]], flags: u32) {
        if self.host.std.has_read_errors() {
            self.host.store.abandon(kind, &key);
            return;
        }
        let s: Vec<(u16, u32, &[u8])> = (0u16..).zip(sections).map(|(i, b)| (i, 0, *b)).collect();
        let bytes = hd_cache::encode_entry(kind, LAYOUT, key, self.toolchain, flags, &s);
        self.host.store.put(kind, &key, &bytes);
    }

    fn skim_of(&self, m: usize) -> &SkimOut {
        &self.skim[m]
    }

    /// The full parse, on demand (the "full parse if needed" of M1). Its
    /// diagnostics are the user's.
    fn parse_of(&self, m: usize) -> &Parse {
        self.parse[m].get_or_init(|| {
            // The skim's tokens when it lexed this text (#2625): held from
            // the skim to here, then owned by the parse.
            let text = &self.texts[m];
            let syntax = self
                .files
                .take_lexed(m, text)
                .unwrap_or_else(|| self.files.stages.syntax(text, &self.table.sources[m].1));
            let syntax = match syntax {
                Ok(syntax) => syntax,
                Err(stop) => {
                    // A ported stage's bug: reported once, here, at the
                    // file; the file reads as holding nothing.
                    let stop = stop.at(Span {
                        file: FileId::from_raw(u32_of(m)),
                        lo: 0,
                        hi: 0,
                    });
                    self.report_lock().not_implemented(Stage::Parse, &stop.what);
                    self.stop(Stage::Parse, &stop);
                    lock(&self.counters)
                        .parsed
                        .push(self.table.modules[m].path.clone());
                    return Parse::stopped();
                }
            };
            let mut p = syntax.into_parse();
            p.tokens.intern_symbols(&self.texts[m], &self.syms);
            // A query reads the queried module as written, a line half
            // typed included: an item whose parse errors left its tree
            // whole (a delimiter left open, a member name missing after a
            // `.`) is checked for it (`cli.lsp.documents`). The run
            // reports nothing, and a module that does not parse is never
            // cached, so a check never sees the item.
            if self.queried(m) && !p.whole.is_empty() {
                let whole = std::mem::take(&mut p.whole);
                p.broken.retain(|n| !whole.contains(n));
            }
            {
                let mut c = lock(&self.counters);
                c.parsed.push(self.table.modules[m].path.clone());
                *c.tasks.entry("Parse").or_default() += 1;
            }
            if p.is_ok() {
                self.report_lock().ok(Stage::Parse);
            } else {
                let code = p.diagnostics[0].code.as_str();
                self.report_lock()
                    .not_implemented(Stage::Parse, &format!("full parser reports {code}"));
                let mut d = lock(&self.diags);
                for x in &p.diagnostics {
                    let span = Span {
                        file: FileId::from_raw(u32_of(m)),
                        ..x.primary
                    };
                    d.push(x.code, x.severity, span, &x.message, None);
                    for fix in &x.fixes {
                        // Parse spans are local to this module; the buffer
                        // already has fix columns for their remapped edits.
                        let edits: Vec<_> = fix
                            .edits
                            .iter()
                            .map(|(edit, text)| {
                                (
                                    Span {
                                        file: span.file,
                                        ..*edit
                                    },
                                    text.as_str(),
                                )
                            })
                            .collect();
                        d.add_fix(&fix.message, fix.safety, &edits);
                    }
                }
            }
            p
        })
    }

    fn src(&self, m: usize) -> Src<'_> {
        Src {
            parse: self.parse_of(m),
            text: &self.texts[m],
            file: FileId::from_raw(u32_of(m)),
        }
    }

    /// Whether module `m` of the root package is an entry module that the
    /// entry-point rules cover (`module.entry.private-main.lint`,
    /// `module.entry.parameters`): a root file other than the library
    /// root, an executable's module, or the file of a single-file program.
    fn entry_module(&self, m: usize) -> bool {
        if matches!(self.goal, Goal::Fixture { .. }) {
            return false;
        }
        let module = &self.table.modules[m];
        let single_file = self
            .table
            .sources
            .get(module.file.idx())
            .is_some_and(|(_, file)| hd_project::Root::of(file).0 == hd_project::Root::Flat);
        module.package == 0 && (module.entry || single_file)
    }

    /// What the check of module `m` reads of the program that this run
    /// starts.
    fn entering(&self, m: usize) -> unit_stage::Entering {
        let module = &self.table.modules[m];
        let prints = self.printed_module(&module.path);
        unit_stage::Entering {
            runs: self.runs_entry_behavior(m),
            module: self.entry_module(m) && module.role != Role::Test,
            prints: (prints != module.path).then_some(prints),
            file: self.table.files[m].clone(),
        }
    }

    /// The full paths of a fixture's modules, made once per run, as each
    /// module of the package asks for its own; none for another goal.
    fn fixture_modules(&self) -> &HashSet<String> {
        self.fixture_modules.get_or_init(|| {
            let Goal::Fixture { modules } = &self.goal else {
                return HashSet::default();
            };
            let package = hd_project::package_ident(&self.package);
            modules.iter().map(|m| format!("{package}.{m}")).collect()
        })
    }

    /// Whether module `m` runs in its entry context in this run. A script
    /// may use the default profile's row (`module.init.script-profile`);
    /// an entry with `main` still has requirement-free initialization
    /// (`module.init.requirement-free.non-script`) but keeps its row-free
    /// `block_on` permission (`module.init.entry.row-free-block-on`). Every
    /// REPL input runs in an entry context too. `hd check` checks each entry module
    /// as running it does: a single-file program as `hd FILE` runs it
    /// (`cli.package.no-root`, `cli.file.check-test`), and the executables
    /// and tasks as `hd run` does (`cli.check.default`, `cli.check.all`).
    /// A test run runs no entry behavior (`module.init.tests.no-entry`),
    /// so neither a test build nor `hd check --tests` on a module with a
    /// `tests:` block, which it checks as a test run does, gives one.
    ///
    /// The answer depends on the goal, and the module's `check` entry
    /// holds what it decided, so `check_key` hashes it: one command's
    /// entry never answers another's.
    fn runs_entry_behavior(&self, m: usize) -> bool {
        if self.repl_number(m).is_some() {
            return true;
        }
        let module = &self.table.modules[m];
        if module.package != 0 {
            return false;
        }
        match &self.goal {
            Goal::Program { entry } | Goal::Scenario { entry, .. } => {
                module.path == format!("{}.{entry}", hd_project::package_ident(&self.package))
            }
            Goal::Fixture { .. } => self.fixture_modules().contains(&module.path),
            Goal::Tests { .. } | Goal::ReplInput { .. } | Goal::Engine => false,
            Goal::Analyze => self.entry_module(m) && module.role != Role::Test,
            Goal::CheckTests => {
                self.entry_module(m)
                    && module.role != Role::Test
                    && !self.skim_of(m).file.has_tests_block
            }
        }
    }

    /// `UnitGraph`: schedules the run's tasks over the units the module
    /// graph grouped before the run ([`module_graph`]). An interface task
    /// waits for the interface tasks of the units its unit uses, so for its
    /// whole closure; a header check and a module's prep wait only for the
    /// interfaces they read directly and the fixed language providers.
    /// Provider closure is computed once; each check adds O(L) prerequisite
    /// edges for the L provider units, independent of program size. Other
    /// work is O(units + unit edges), plus kept REPL closure walks.
    ///
    /// Every task is added held, ranked by its critical path
    /// ([`Spawn::rank`], [`Self::task_cost`]), then released, so a long
    /// chain such as `std.http`'s check starts before short tasks that
    /// became ready earlier (#2631).
    #[inline(never)]
    fn unit_graph(&self, sp: &dyn Spawn) {
        let g = &self.graph;
        let held = std::cell::RefCell::new(Vec::new());
        let add = |kind: TaskKind, deps: &[TaskId]| {
            let t = sp.add_held(kind, deps);
            held.borrow_mut().push(t);
            t
        };
        {
            // cost: module_graph already skimmed all modules in parallel.
            // Count those successes once, without a task and edge per file.
            let mut report = self.report_lock();
            report.stages.entry(Stage::Skim).or_default().ok += self.skim.len();
            report.ok(Stage::UnitGraph);
        }
        // `hd check FILE` checks only what FILE reaches (`Run::check_scope`).
        let _ = self.check_scope.set(self.check_scope());
        let checked = self.check_scope.get().and_then(Option::as_ref);
        let pr = add(TaskKind::PackageResult, &[]);
        // The earlier REPL inputs are the session's, read here: they get
        // no task, so a build's tasks do not grow with the session.
        let kept = self.kept.get_or_init(|| {
            (0..self.table.units.len())
                .map(|fi| self.read_kept(fi))
                .collect()
        });
        let nf = self.table.units.len();
        let mut built = vec![false; nf];
        for f in &g.order {
            built[f.idx()] = !kept[f.idx()] && self.builds(*f);
        }
        // Before any unit task: other runs building the same unit rows
        // wait here for this one's, or this one for theirs.
        self.rows
            .claim(&self.table, &built, |m| self.skim_of(m).file.source_hash);
        // Each parse a stage reads runs as its own task first: every
        // module analysis reports on (the supplied std always parses, so
        // analysis parses it only where a later stage reads it), and each
        // module of a built unit that no row says parses. A unit's
        // interface waits for its modules' parses, so a unit of many
        // modules (std's cycle through `std.cmp`) parses on every thread,
        // not inside its one interface task (#2627). Cost: one task per
        // module parsed, none for a module a row certifies.
        let supplied_std = self.package != "std";
        let parse_task: Vec<Option<TaskId>> = (self.table.modules.iter().enumerate())
            .map(|(m, module)| {
                let std =
                    supplied_std && usize::from(module.package) + 1 == self.table.packages.len();
                let read = built[module.unit.idx()]
                    && !self
                        .rows
                        .parsed(&self.table, m, self.skim_of(m).file.source_hash);
                ((self.analyze() && !std) || read).then(|| add(TaskKind::Parse(u32_of(m)), &[]))
            })
            .collect();
        let mut iface_task: Vec<Option<TaskId>> = vec![None; nf];
        // The tasks building `units`: a unit read from the session has no
        // task, so one that uses it waits for the tasks of its closure.
        let tasks_of = |units: &[UnitId], iface_task: &[Option<TaskId>]| {
            let mut deps: Vec<TaskId> = Vec::new();
            for &u in units {
                if kept[u.idx()] {
                    deps.extend(
                        self.closure(u)
                            .iter()
                            .filter_map(|c| iface_task[c as usize]),
                    );
                } else {
                    deps.extend(iface_task[u.idx()]);
                }
            }
            deps.sort_stable_by_key(|t| t.0);
            deps.dedup();
            deps
        };
        for &f in g.order.iter().filter(|f| built[f.idx()]) {
            let mut deps = tasks_of(&g.uses[f.idx()], &iface_task);
            let modules = &self.table.units[f.idx()].modules;
            deps.extend(modules.iter().filter_map(|m| parse_task[m.idx()]));
            let t = add(TaskKind::UnitIface(f.raw()), &deps);
            iface_task[f.idx()] = Some(t);
        }
        if self.metadata_only {
            // cost: the existing selected-interface tasks only; no body,
            // coherence, collection, emission or extra source traversal.
            let held = held.into_inner();
            sp.rank(&held, &|kind| self.task_cost(kind));
            for task in held {
                sp.release(task);
            }
            return;
        }
        let language_deps = tasks_of(self.language_units(), &iface_task);
        for &f in g.order.iter().filter(|f| built[f.idx()]) {
            let mut deps = language_deps.clone();
            deps.extend(iface_task[f.idx()]);
            let hc = add(TaskKind::HeaderCheck(f.raw()), &deps);
            sp.edge(hc, pr);
        }
        // A program's collection crosses packages (`crates/hd_mono/DESIGN.md` §13.2): the
        // std modules its units reach are checked to TIR too. The
        // compiler roots `std.rt.entry`'s result functions after an entry
        // or a test case (`RT_SOURCE`), and the runtime that emitted code
        // calls, whatever the program uses.
        let mut starts: Vec<UnitId> = Vec::new();
        let program = matches!(self.goal, Goal::Program { .. } | Goal::Scenario { .. });
        let mut broken_paths: BTreeSet<usize> = BTreeSet::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            // Declarations are skimmed even outside body reach. Retain
            // structural root and missing-module errors without parsing interfaces.
            // A built unit's HeaderCheck reports these itself.
            if program && module.package == 0 && !self.builds(module.unit) {
                let skim = self.skim_of(m);
                let missing = |r: &hd_project::UseRef| self.missing_module(r).is_some();
                if !skim.root_errors.is_empty() || skim.refs.iter().any(missing) {
                    broken_paths.insert(module.unit.idx());
                }
            }
            if module.package == 0 && self.builds_module(m) {
                starts.extend(self.module_units(m));
            }
        }
        for unit in broken_paths {
            let found = self.unit_use_diags(unit, unit_stage::UnitGoal::Paths);
            if let Some(found) = self.stage(Stage::HeaderCheck, found) {
                lock(&self.diags).append(&found);
            }
        }
        for rt in rt_roots(&self.table, self.checked(), self.report()) {
            starts.extend(self.module_units(rt.idx()));
        }
        // The engine's entry is a std module ([`Goal::Engine`]).
        if matches!(self.goal, Goal::Engine)
            && let Some(m) = self.table.module(ENGINE_MODULE)
        {
            starts.extend(self.module_units(m.idx()));
        }
        starts.extend_from_slice(self.language_units());
        let reached = self.reach_mask(starts);
        let mut prep_task: Vec<Option<TaskId>> = vec![None; self.table.modules.len()];
        for (m, module) in self.table.modules.iter().enumerate() {
            // `hd check` needs fetched bodies too, to report their `dbg`
            // references. Local and std dependency bodies remain deferred
            // until a program needs them.
            if (module.package != 0
                && (!reached[module.unit.idx()]
                    || (self.analyze() && !self.fetched[usize::from(module.package)])))
                || !self.builds_module(m)
                || kept[module.unit.idx()]
            {
                continue;
            }
            // In the test role, its `tests:` block's lowering and check
            // read the interfaces of the units it uses too.
            let mut deps = tasks_of(&self.module_units(m), &iface_task);
            deps.extend_from_slice(&language_deps);
            deps.sort_stable_by_key(|t| t.0);
            deps.dedup();
            let prep = add(TaskKind::ModulePrep(u32_of(m)), &deps);
            sp.edge(prep, pr);
            prep_task[m] = Some(prep);
        }
        let _ = checked;
        let _ = (self.prepared).set(prep_task.iter().map(Option::is_some).collect());
        // A REPL input's bodies read the earlier inputs' bindings from their
        // `check` entries: its `ModulePrep` waits for theirs to finish
        // checking and publishing. An edge from the input
        // just before is enough, since that one waits for the one before
        // it; an input read from the session has no task.
        let preps: Vec<TaskId> = self
            .repl_inputs()
            .sorted
            .iter()
            .filter_map(|&(_, m)| prep_task[m])
            .collect();
        for pair in preps.windows(2) {
            sp.edge(pair[0], pair[1]);
        }
        // Each input whose session holds `src/lib.hd` reads its bindings
        // the same way (`cli.repl.package.lib`).
        if let Some(lib) = self.lib_module().and_then(|l| prep_task[l]) {
            for &(_, m) in &self.repl_inputs().sorted {
                if let Some(prep) = prep_task[m].filter(|_| self.with_lib(m)) {
                    sp.edge(lib, prep);
                }
            }
        }
        let held = held.into_inner();
        sp.rank(&held, &|kind| self.task_cost(kind));
        for t in held {
            sp.release(t);
        }
    }

    /// A task's estimated work for [`Spawn::rank`], in units of 16 bytes
    /// of the source it reads, plus one. Per byte, measured over std on a
    /// cold build: a module's check costs about ten times its parse, and a
    /// unit's interface about twice and its header check about once the
    /// parse of its modules. Cost: one sum over a unit's modules.
    fn task_cost(&self, kind: TaskKind) -> u32 {
        let bytes = |m: usize| u64::from(self.skim_of(m).file.len);
        let unit = |f: u32| {
            let modules = &self.table.units[f as usize].modules;
            modules.iter().map(|m| bytes(m.idx())).sum::<u64>()
        };
        let work = match kind {
            TaskKind::Parse(m) => bytes(m as usize),
            TaskKind::UnitIface(f) => 2 * unit(f),
            TaskKind::HeaderCheck(f) => unit(f),
            TaskKind::ModulePrep(m) => 10 * bytes(m as usize),
            _ => 0,
        };
        u32::try_from(work / 16)
            .unwrap_or(u32::MAX)
            .saturating_add(1)
    }

    /// Shared reach of a unit, without a materialized closure vector.
    fn closure(&self, unit: UnitId) -> contexts::UnitSet {
        self.contexts.closure(&self.graph, [unit])
    }

    /// Unit `f`'s [`Digest`]: `None` while a unit of its closure has no
    /// interface. Folded in post order with an explicit stack, so the
    /// depth of the unit graph never sets a native stack depth; each
    /// unit's digest is set once and shared. Cost: O(the units and edges
    /// not yet folded).
    fn digest(&self, f: UnitId) -> Option<Arc<Digest>> {
        if let Some(d) = self.digests[f.idx()].get() {
            return d.clone();
        }
        let mut seen: HashSet<UnitId> = HashSet::default();
        let mut stack = vec![(f, false)];
        seen.insert(f);
        while let Some((u, ready)) = stack.pop() {
            if self.digests[u.idx()].get().is_some() {
                continue;
            }
            let uses = &self.graph.uses[u.idx()];
            if !ready {
                stack.push((u, true));
                for &v in uses {
                    if self.digests[v.idx()].get().is_none() && seen.insert(v) {
                        stack.push((v, false));
                    }
                }
                continue;
            }
            let d = self.fold_digest(u, uses);
            let _ = self.digests[u.idx()].set(d);
        }
        self.digests[f.idx()].get().cloned().flatten()
    }

    /// Unit `u`'s digest over its own interface and the digests of `uses`,
    /// each set already.
    fn fold_digest(&self, u: UnitId, uses: &[UnitId]) -> Option<Arc<Digest>> {
        lock(&self.counters).key_steps += 1 + uses.len();
        let iface = self.iface_of(u)?;
        let mut deps: Vec<Arc<Digest>> = Vec::with_capacity(uses.len());
        let mut order: Vec<UnitId> = uses.iter().copied().filter(|v| *v != u).collect();
        order.sort_stable_by_key(|v| v.raw());
        order.dedup();
        for v in &order {
            deps.push(self.digests[v.idx()].get().cloned().flatten()?);
        }
        let mut deep = hd_base::StableHasher::new("closure-deep");
        deep.str(&self.table.units[u.idx()].path);
        deep.hash(iface.deep_hash);
        let mut visible = hd_base::StableHasher::new("closure-visible");
        visible.str(&self.table.units[u.idx()].path);
        visible.hash(iface.visible_hash);
        let mut names = hd_base::StableHasher::new("closure-names");
        names.hash(iface.names_hash);
        for d in &deps {
            deep.hash(d.deep);
            visible.hash(d.visible);
            names.hash(d.names);
        }
        let own = self.own_templates(u, &iface);
        let templates = match (
            own.is_empty(),
            deps.iter().find(|d| !d.templates.is_empty()),
        ) {
            (true, None) => Arc::from([]),
            (true, Some(only))
                if deps.iter().all(|d| {
                    d.templates.is_empty() || Arc::ptr_eq(&d.templates, &only.templates)
                }) =>
            {
                Arc::clone(&only.templates)
            }
            _ => {
                let mut all: Vec<UnitTemplate> = own.to_vec();
                for d in &deps {
                    all.extend(d.templates.iter().cloned());
                }
                all.sort_stable_by(|a, b| {
                    (&a.0, a.1.map(DefId::raw)).cmp(&(&b.0, b.1.map(DefId::raw)))
                });
                all.dedup();
                Arc::from(all)
            }
        };
        Some(Arc::new(Digest {
            deep: deep.finish(),
            visible: visible.finish(),
            names: names.finish(),
            templates,
        }))
    }

    /// The units `starts` reach, as a mask over the units: for the few
    /// whole-run scopes. Cost: O(units + the reached edges).
    fn reach_mask(&self, starts: impl IntoIterator<Item = UnitId>) -> Vec<bool> {
        let mut mask = vec![false; self.table.units.len()];
        let mut stack: Vec<UnitId> = Vec::new();
        for s in starts {
            if !std::mem::replace(&mut mask[s.idx()], true) {
                stack.push(s);
            }
        }
        while let Some(f) = stack.pop() {
            for &u in &self.graph.uses[f.idx()] {
                if !std::mem::replace(&mut mask[u.idx()], true) {
                    stack.push(u);
                }
            }
        }
        mask
    }

    /// The units module `m`'s check reads directly: its own, and in the
    /// test role the units of the modules its `tests:` block uses. A
    /// `tests:` block's use makes no edge (`module.cycle.test-code`), so
    /// only this widens to it.
    fn module_units(&self, m: usize) -> Vec<UnitId> {
        let mut units = vec![self.table.modules[m].unit];
        if self.role(m) == "test" {
            for u in &self.skim_of(m).test_uses {
                if let Some(t) = self.table.module_of_use(u) {
                    units.push(self.table.modules[t.idx()].unit);
                }
            }
        }
        units
    }

    /// The fixed implicit-provider context, shared by all checks.
    fn language_context(&self) -> &contexts::UnitSet {
        self.language_context.get_or_init(|| {
            self.contexts.closure(
                &self.graph,
                language_modules(&self.table)
                    .into_iter()
                    .map(|m| self.table.modules[m].unit),
            )
        })
    }

    /// The ordered provider slice for readers that still require one.
    fn language_units(&self) -> &[UnitId] {
        self.language_units.get_or_init(|| {
            self.language_context()
                .iter()
                .map(UnitId::from_raw)
                .collect()
        })
    }

    /// One key for the implicit interfaces every header and body can read.
    /// Cost: O(L) once for the provider closure; O(1) per checking key.
    fn language_key(&self) -> Option<Hash128> {
        *self.language_key.get_or_init(|| {
            let mut key = hd_base::StableHasher::new("language-providers");
            for &unit in self.language_units() {
                let iface = self.iface_of(unit)?;
                key.str(&self.table.units[unit.idx()].path);
                key.hash(iface.deep_hash);
                key.hash(iface.heads_hash);
                key.hash(iface.names_hash);
            }
            Some(key.finish())
        })
    }

    fn iface_of(&self, f: UnitId) -> Option<Arc<UnitIface>> {
        self.iface
            .get(f.idx())
            .and_then(|s| s.get())
            .cloned()
            .flatten()
    }

    /// The package key of a unit's package: the root's, or another
    /// package's identity, so two packages of one name never share an
    /// entry (`module.dep.identity`).
    fn package_key_of(&self, package: u16) -> Hash128 {
        if package == 0 {
            self.package_key
        } else {
            hd_cache::package_key(&self.table.identities[usize::from(package)])
        }
    }

    /// The other units an interface names, with their deep hashes
    /// (§4.11.3): `None` when one of them is not built.
    fn mentions<'a>(
        &self,
        fid: UnitId,
        items: impl IntoIterator<Item = &'a Item>,
        exports: &[hd_resolve::Export],
    ) -> Option<Vec<(String, Hash128)>> {
        let mut units = std::collections::BTreeSet::new();
        for d in hd_resolve::mentioned_defs(&self.pool, items, exports) {
            if let Some(f) = self.item_unit(d)
                && f != fid
            {
                units.insert(f.raw());
            }
        }
        units
            .into_iter()
            .map(|f| {
                let f = UnitId::from_raw(f);
                Some((
                    self.table.units[f.idx()].path.clone(),
                    self.iface_of(f)?.deep_hash,
                ))
            })
            .collect()
    }

    /// The internal error for an interface of `fid` that names unit
    /// `named`, which `fid` does not reach: `named` may be built later, or
    /// wait for `fid`, so the run stops here instead. `None` when `fid`
    /// reaches it, and its own build is what stopped.
    ///
    /// ruled out: `module-cycle` for a user's program. Every name of an
    /// interface comes through a `use` or a `pub use`, which are edges of
    /// the unit graph, or from a language unit, which is built first. Only
    /// a language unit of std that names a later one gets here.
    fn out_of_order(&self, fid: UnitId, named: &str) -> Option<NotImplemented> {
        let f = self.table.unit_at(named)?;
        if f == fid || self.closure(fid).contains(f.raw()) {
            return None;
        }
        let path = &self.table.units[fid.idx()].path;
        Some(selfhost::resolve_bug(
            path,
            &format!("its interface names an item of unit {named}, which it does not use"),
        ))
    }

    /// Reports each unit that `fid`'s interface names but does not reach:
    /// its interface can never be built after that unit's, so the two
    /// form a loop the unit graph does not show, and every unit that
    /// reaches either is blocked.
    #[cfg(feature = "rust-resolve")]
    fn unordered_mentions<'a>(
        &self,
        fid: UnitId,
        items: impl IntoIterator<Item = &'a Item>,
        exports: &[hd_resolve::Export],
    ) {
        let reach = self.closure(fid);
        let names = self.names();
        let mut seen = HashSet::default();
        for d in hd_resolve::mentioned_defs(&self.pool, items, exports) {
            let Some(f) = self.item_unit(d) else {
                continue;
            };
            if f == fid || reach.contains(f.raw()) || !seen.insert(f) {
                continue;
            }
            let span = Span {
                file: FileId::from_raw(u32::MAX),
                lo: 0,
                hi: 0,
            };
            let msg = format!(
                "units form a cycle: the interface of {} names `{}.{}` of unit {}, which it does not use",
                self.table.units[fid.idx()].path,
                self.item_module_text(d),
                names.display_name(d),
                self.table.units[f.idx()].path,
            );
            lock(&self.diags).error(Code::ModuleCycle, span, &msg);
        }
    }

    /// The units an interface entry's mention section names, with this
    /// run's deep hashes: `None` when one is not built or is gone.
    fn mentioned(&self, b: &[u8]) -> Option<Vec<(String, Hash128)>> {
        let mut r = Reader::new(b);
        let mut out = Vec::new();
        for _ in 0..r.count() {
            let path = r.str();
            let f = self.table.unit_at(path)?;
            out.push((path.to_owned(), self.iface_of(f)?.deep_hash));
        }
        r.ok().then_some(out)
    }

    /// Re-emits a unit's stage-A diagnostics against this run's files,
    /// with the severity each was reported with.
    fn emit_iface_diags(&self, fi: usize, diags: &IfaceDiags) {
        self.place_iface_diags(fi, diags, &mut lock(&self.diags));
    }

    /// `diags` of unit `fi`, each placed in this run's files, onto `d`.
    fn place_iface_diags(&self, fi: usize, diags: &IfaceDiags, d: &mut DiagBuf) {
        self.place_module_diags(&self.table.units[fi].modules, diags, d);
    }

    /// [`Self::place_iface_diags`] of diagnostics that count their modules
    /// in `modules`.
    fn place_module_diags(&self, modules: &[ModuleId], diags: &IfaceDiags, d: &mut DiagBuf) {
        // A replayed interface is of a unit whose modules all parse
        // (`unit_iface`), so each anchor names a declaration of this run.
        let place = |m: usize, anchor: &hd_resolve::anchor::Anchor| {
            let mid = modules.get(m)?;
            self.span_index(mid.idx())
                .resolve(&self.src(mid.idx()), anchor)
        };
        for (m, code, severity, anchor, msg, fixes, labels) in diags {
            let Some(mid) = modules.get(*m) else {
                continue;
            };
            let span = place(*m, anchor).unwrap_or(Span {
                file: FileId::from_raw(mid.raw()),
                lo: 0,
                hi: 0,
            });
            d.push(*code, *severity, span, msg, None);
            for label in labels {
                if let Some(span) = self.place_label(label) {
                    d.add_label(span, &label.message);
                }
            }
            for fix in fixes {
                // A fix-it with an edit this run cannot place is left out.
                let edits: Option<Vec<(Span, &str)>> = fix
                    .edits
                    .iter()
                    .map(|(m, anchor, lo, hi, text)| {
                        let at = place(*m, anchor)?;
                        let (lo, hi) = (at.lo.wrapping_add(*lo), at.lo.wrapping_add(*hi));
                        Some((Span { lo, hi, ..at }, text.as_str()))
                    })
                    .collect();
                if let Some(edits) = edits {
                    let safety = if fix.exact {
                        hd_diag::FixSafety::Exact
                    } else {
                        hd_diag::FixSafety::Suggestion
                    };
                    d.add_fix(&fix.title, safety, &edits);
                }
            }
        }
    }

    /// `UnitIface(F)` (`crates/hd_resolve/DESIGN.md` §4.10). Its key
    /// is F's own source and what F's header lowering read last time
    /// (`crates/hd_cache/DESIGN.md` §5.3): the read list, an entry under
    /// `reads_key`, names the modules it asked about and the units whose
    /// interfaces it opened, and `iface_key` adds the run's answer for
    /// each. A unit it never read, such as one a dependency uses
    /// privately, stays out of the key.
    fn unit_iface(&self, fi: usize) {
        let unit = &self.table.units[fi];
        let fid = unit.id;
        // A unit whose direct uses all have a digest has every interface
        // of its closure: O(direct uses), not O(closure).
        if self.graph.uses[fi]
            .iter()
            .any(|&c| c != fid && self.digest(c).is_none())
        {
            self.blocked(Stage::UnitIface);
            let _ = self.iface[fi].set(None);
            return;
        }
        // A REPL input's interface carries every item it declares, for
        // later inputs, which see them whatever their `pub`. Its session
        // scope reads the earlier inputs outside the world, so its key
        // keeps every unit of its closure.
        let input = unit
            .modules
            .iter()
            .any(|m| self.repl_number(m.idx()).is_some());
        let mut reach_hashes = Vec::new();
        if input {
            for c in self
                .closure(fid)
                .iter()
                .map(UnitId::from_raw)
                .filter(|c| *c != fid)
            {
                let Some(i) = self.iface_of(c) else {
                    self.blocked(Stage::UnitIface);
                    let _ = self.iface[fi].set(None);
                    return;
                };
                reach_hashes.push((self.table.units[c.idx()].path.as_str(), i.deep_hash));
            }
        }
        let own = self.reads_key(fi);
        // A module that does not parse leaves out its broken declarations
        // (`grammar.recovery.item`). Its interface is built every run and
        // never stored, so a warm run reports what a clean one does (#310):
        // the key ignores comments, which can break the parse. An
        // unchanged module's clean parse is a `parse` entry, so this
        // parses only edited modules.
        let broken = !self.unit_parses(fi);
        if self.stop_source_error() {
            let _ = self.iface[fi].set(None);
            return;
        }
        if !input && !broken && self.take_reused(fi, own) {
            return;
        }
        let key_of = |reads: &[(String, bool)]| {
            if input {
                iface_key(own, &reach_hashes)
            } else {
                let answers = self.read_answers(fid, reads);
                let rows: Vec<(&str, Hash128)> =
                    answers.iter().map(|(m, h)| (m.as_str(), *h)).collect();
                iface_key(own, &rows)
            }
        };
        // The unit's row of its source set's record (`rows`), checked
        // against the key its read list answers to in this run.
        if !broken
            && let Some((key, row)) = self.rows.iface(&self.table, fi, own)
            && let Some(reads) = decode_reads(&row[0])
            && key_of(&reads) == key
            && let sections = &row[1..]
            && let Some(mentions) = self.iface_hit(fi, sections, None, None)
        {
            let m = unit.modules[0].idx();
            self.keep_input(
                m,
                |e| &mut e.iface,
                || sections.iter().map(|section| section.to_vec()).collect(),
            );
            self.keep_input(m, |e| &mut e.mentions, || mentions.clone());
            if !input && let Some(diags) = sections.get(1).and_then(|d| decode_iface_diags(d)) {
                self.leave_reused(fi, own, reads, key, diags, &mentions);
            }
            return;
        }
        let mut unbuilt: Option<String> = None;
        let entry = self.front(
            &unit.path,
            || self.unit_job(fi, unit_stage::UnitGoal::Entry),
            &mut |request| {
                let answer = self.unit_answer(fi, request);
                if let Some(named) = request.strip_prefix("deep ")
                    && answer == b"-"
                {
                    unbuilt.get_or_insert_with(|| named.to_owned());
                }
                answer
            },
        );
        let entry = entry.and_then(|columns| {
            let bug = |why: String| selfhost::resolve_bug(&unit.path, &why);
            columns
                .map(|c| selfhost::UnitEntry::of(c).map_err(bug))
                .transpose()
        });
        match entry {
            #[cfg(feature = "rust-resolve")]
            Ok(None) => self.build_iface(fi, own, (input, broken), key_of),
            #[cfg(not(feature = "rust-resolve"))]
            Ok(None) => {
                let bug = selfhost::resolve_bug(&unit.path, "it gave no result");
                self.stage::<()>(Stage::UnitIface, Err(bug));
                let _ = self.iface[fi].set(None);
            }
            // As `mentions` for the Rust stage: a named unit has no
            // interface. Its own build stopped, or it is out of order.
            Ok(Some(_)) if let Some(named) = &unbuilt => {
                if let Some(bug) = self.out_of_order(fid, named) {
                    self.stage::<()>(Stage::UnitIface, Err(bug));
                } else {
                    self.blocked(Stage::UnitIface);
                }
                let _ = self.iface[fi].set(None);
            }
            Ok(Some(entry)) => {
                if self.stop_source_error() {
                    let _ = self.iface[fi].set(None);
                } else if let Err(e) = self.take_entry(fi, own, (input, broken), &entry, key_of) {
                    self.stage::<()>(Stage::UnitIface, Err(e));
                    let _ = self.iface[fi].set(None);
                }
            }
            Err(e) => {
                self.stage::<()>(Stage::UnitIface, Err(e));
                let _ = self.iface[fi].set(None);
            }
        }
    }

    /// Sets unit `fi`'s interface from the Rust resolver, and stores the
    /// entry. `own` and `key_of` are the parts of its key, and `input` and
    /// `broken` whether it holds a REPL input or a module that does not
    /// parse, whose interface no later run reads.
    #[cfg(feature = "rust-resolve")]
    fn build_iface(
        &self,
        fi: usize,
        own: Hash128,
        (input, broken): (bool, bool),
        key_of: impl FnOnce(&[(String, bool)]) -> Hash128,
    ) {
        let unit = &self.table.units[fi];
        let fid = unit.id;
        let names = self.names();
        let mods: Vec<hd_resolve::ModIn<'_>> =
            unit.modules.iter().map(|m| self.mod_in(m.idx())).collect();
        let world = hd_resolve::Recorded::new(self);
        let cx = hd_resolve::Cx {
            names,
            unit: fid.raw(),
            world: &world,
        };
        let mut diags = DiagBuf::default();
        let mut out = hd_resolve::build_unit(&cx, &mods, None, &mut diags);
        if self.stop_source_error() {
            let _ = self.iface[fi].set(None);
            return;
        }
        if let Some(traces) = &self.resolve_traces {
            let unit_path = |u: u32| self.table.units[u as usize].path.clone();
            let entering: Vec<_> = (unit.modules.iter())
                .map(|m| self.entering(m.idx()))
                .collect();
            let trace = resolve_trace::trace(
                names,
                (fid.raw(), &unit.path),
                (&mods, &entering, &self.profile),
                self,
                &unit_path,
            );
            lock(traces).push(trace);
        }
        *lock(&self.use_found[fi]) = Some(std::mem::take(&mut out.use_diags));
        let reads = self.read_list(fid, &world.reads());
        let key = key_of(&reads);
        let mut anchored = Vec::new();
        for (mi, m) in out.modules.iter().enumerate() {
            for (def, slot, a) in &m.anchors {
                anchored.push((*def, u32_of(mi), *slot, *a));
            }
        }
        let all: Vec<Item> = out.modules.into_iter().flat_map(|m| m.items).collect();
        for item in &all {
            names.record_params(item);
        }
        let hidden = if input {
            hd_base::HashSet::default()
        } else {
            hd_resolve::private_impl_items(&self.pool, &all)
        };
        let items = if input {
            all
        } else {
            hd_resolve::interface_items(&self.pool, all)
        };
        let blob = match hd_resolve::encode_items(&names, &items, &out.exports, &out.module_marks) {
            Ok(b) => b,
            Err(e) => {
                self.stage::<()>(Stage::UnitIface, Err(e));
                let _ = self.iface[fi].set(None);
                return;
            }
        };
        // What a dependent reads leaves out the impls of private types
        // (`crates/hd_resolve/DESIGN.md` §4.10, "Two hashes, two readers").
        let api_read = items.iter().filter(|item| !hidden.contains(&item.def));
        let api_blob = if hidden.is_empty() {
            Ok(None)
        } else {
            hd_resolve::encode_items(&names, api_read.clone(), &out.exports, &out.module_marks)
                .map(|b| Some(hd_base::hash128(&b)))
        };
        // The part of that a unit reads without naming this one (#2986).
        let transitive =
            hd_resolve::transitive_hash(&names, api_read, &out.exports, &out.module_uses);
        let (api_blob, transitive) = match (api_blob, transitive) {
            (Ok(a), Ok(t)) => (a, t),
            (Err(e), _) | (_, Err(e)) => {
                self.stage::<()>(Stage::UnitIface, Err(e));
                let _ = self.iface[fi].set(None);
                return;
            }
        };
        let docs = hd_resolve::encode_docs(&items);
        let hsec = api_blob.map_or_else(Vec::new, |h| h.0.to_le_bytes().to_vec());
        // The units whose functions or bindings the interface names, which
        // a check that reads it reads whole (#2986).
        let mut value_units: Vec<String> =
            hd_resolve::named_values(&self.pool, &items, &out.exports)
                .into_iter()
                .filter_map(|d| self.item_unit(d))
                .filter(|f| *f != fid)
                .map(|f| self.table.units[f.idx()].path.clone())
                .collect();
        value_units.sort_stable();
        value_units.dedup();
        let tsec = encode_transitive(transitive, &value_units);
        let idiags = self.anchored_diags(fi, &diags);
        let dsec = encode_iface_diags(&idiags);
        let by_def: HashMap<DefId, u32> = items
            .iter()
            .enumerate()
            .map(|(i, it)| (it.def, u32_of(i)))
            .collect();
        let rows: Vec<(u32, u32, u32, hd_resolve::anchor::Anchor)> = anchored
            .into_iter()
            .filter_map(|(d, m, slot, a)| Some((*by_def.get(&d)?, m, slot, a)))
            .collect();
        let asec = hd_resolve::anchor::encode(&rows);
        let psec = hd_resolve::encode_private_names(&names, &out.private_names);
        let lsec = hd_resolve::encode_private_names(&names, &out.loop_names);
        let usec = hd_resolve::encode_module_uses(&out.module_uses);
        let nhash = names_hash(&psec, &lsec);
        let Some(mentions) = self.mentions(fid, &items, &out.exports) else {
            self.unordered_mentions(fid, &items, &out.exports);
            self.blocked(Stage::UnitIface);
            let _ = self.iface[fi].set(None);
            return;
        };
        // The units the interface names, so a hit finds them without
        // decoding its items (#213).
        let msec = encode_mentioned(&mentions);
        let sections = [
            &blob, &dsec, &asec, &psec, &lsec, &usec, &hsec, &msec, &docs, &tsec,
        ];
        let traced = self.resolve_traces.is_some().then(|| {
            [
                ("reads", encode_reads(&reads)),
                ("diags", dsec.clone()),
                ("private", psec.clone()),
                ("loops", lsec.clone()),
                ("uses", usec.clone()),
                ("mentions", msec.clone()),
                ("items", blob.clone()),
                ("hidden", hsec.clone()),
                ("transitive", tsec.clone()),
                ("anchors", asec.clone()),
                ("documentation", docs.clone()),
            ]
        });
        // The source set's record is published when the run finishes.
        if !broken {
            self.rows
                .record_iface(fi, (own, key), &encode_reads(&reads), &sections);
        }
        self.keep_input(
            unit.modules[0].idx(),
            |e| &mut e.iface,
            || {
                vec![
                    blob.clone(),
                    dsec,
                    asec,
                    psec,
                    lsec,
                    usec.clone(),
                    hsec,
                    msec,
                    docs,
                    tsec,
                ]
            },
        );
        self.keep_input(
            unit.modules[0].idx(),
            |e| &mut e.mentions,
            || mentions.clone(),
        );
        let mut own_items = Items::new(items);
        own_items.set_module_marks(out.module_marks);
        let mut iface = hd_resolve::unit_iface(
            &unit.path,
            own_items,
            out.exports,
            Arc::from(blob),
            api_blob,
            &mentions,
            out.module_uses,
        );
        iface.spans = spans_of(&iface.items, &rows);
        iface.private_names = out.private_names.into_iter().collect();
        iface.loop_names = out.loop_names.into_iter().collect();
        iface.names_hash = nhash;
        iface.visible_hash = transitive;
        iface.value_units = value_units;
        iface.set_broken(&names, out.broken_names, &mentions);
        if let (Some(traces), Some(traced)) = (&self.resolve_traces, &traced)
            && let Some(trace) = lock(traces).iter_mut().rev().find(|t| t.unit == unit.path)
        {
            let sections: Vec<(&str, &[u8])> =
                traced.iter().map(|(n, b)| (*n, b.as_slice())).collect();
            let ranks: Vec<(String, u32)> = mentions
                .iter()
                .filter_map(|(path, _)| {
                    let id = self.table.units.iter().find(|u| u.path == *path)?.id;
                    Some((path.clone(), id.raw()))
                })
                .collect();
            trace.set_iface(&sections, &iface, &ranks);
        }
        lock(&self.diags).append(&diags);
        self.note_iface(&unit.path, &iface, true);
        self.report_lock().ok(Stage::UnitIface);
        self.iface_index.insert(unit.id, &iface);
        let iface = Arc::new(iface);
        let _ = self.iface[fi].set(Some(Arc::clone(&iface)));
        self.trace_modules(fi, &iface);
        if !input && !broken {
            self.leave_reused(fi, own, reads, key, idiags, &mentions);
        }
    }

    /// With [`Packages::resolve_trace`], adds what `lower_module` makes of
    /// each module of unit `fi`, over its interface `iface`, to its trace.
    #[cfg(feature = "rust-resolve")]
    fn trace_modules(&self, fi: usize, iface: &Arc<UnitIface>) {
        let Some(traces) = &self.resolve_traces else {
            return;
        };
        let unit = &self.table.units[fi];
        let unit_path = |u: u32| self.table.units[u as usize].path.clone();
        let diags = |k: usize, d: &DiagBuf| {
            encode_iface_diags(&self.anchored_module_diags(&unit.modules[k..=k], d))
        };
        let mods = |k: usize, tests: bool| hd_resolve::ModIn {
            tests,
            uses: true,
            imports: true,
            ..self.mod_in(unit.modules[k].idx())
        };
        if let Some(trace) = lock(traces).iter_mut().rev().find(|t| t.unit == unit.path) {
            trace.set_modules(
                self.names(),
                (unit.id.raw(), iface),
                self,
                &unit_path,
                (unit.modules.len(), &mods, &diags),
            );
        }
    }

    /// The front stage's job for unit `fi`, for `goal`
    /// (`crates/hd_resolve/DESIGN.md` §4.13): its modules, each by the
    /// key of its text. No module is parsed for it.
    fn unit_job(&self, fi: usize, goal: unit_stage::UnitGoal) -> Vec<u8> {
        self.modules_job(fi, &self.table.units[fi].modules, goal, false, &[])
    }

    /// [`Self::unit_job`] of only the modules `mods` of unit `fi`, their
    /// `tests:` blocks too with `tests`. A job for bodies has what it asks of
    /// each module.
    fn modules_job(
        &self,
        fi: usize,
        mods: &[ModuleId],
        goal: unit_stage::UnitGoal,
        tests: bool,
        checks: &[unit_stage::Checking],
    ) -> Vec<u8> {
        // The jobs that build a unit, and those that take one module.
        match goal {
            unit_stage::UnitGoal::Entry => {
                hd_base::work::add(hd_base::work::Counter::StageUnits, 1);
            }
            unit_stage::UnitGoal::Module => {
                hd_base::work::add(hd_base::work::Counter::StageModules, 1);
            }
            unit_stage::UnitGoal::Uses
            | unit_stage::UnitGoal::Paths
            | unit_stage::UnitGoal::Bodies
            | unit_stage::UnitGoal::Hints => {}
        }
        let unit = &self.table.units[fi];
        let mods: Vec<_> = mods
            .iter()
            .map(|&m| {
                let roots = self.table.use_roots(m);
                let session = self.session_outer(m.idx());
                let key = unit_stage::file_key(&self.texts[m.idx()]);
                (m, roots, session, key, self.entering(m.idx()))
            })
            .collect();
        let lines = mods
            .iter()
            .enumerate()
            .map(
                |(k, (m, roots, session, key, entering))| unit_stage::ModLines {
                    path: &self.table.modules[m.idx()].path,
                    tests,
                    roots,
                    session: session.as_deref().map(unit_stage::Session::Nest),
                    source: unit_stage::Source::Key {
                        key,
                        asked: self.queried(m.idx()),
                    },
                    entering,
                    check: checks.get(k),
                },
            );
        let mut job = format!("goal {}\n", goal.word()).into_bytes();
        job.extend(unit_stage::bundle(&unit.path, lines));
        if mods.iter().any(|m| m.4.module) {
            job.extend(unit_stage::host_rows(&self.names(), &self.profile).into_bytes());
        }
        if goal == unit_stage::UnitGoal::Bodies {
            job.extend(self.bound_rows.of(mods.iter().map(|m| m.0)).into_bytes());
        }
        job.extend_from_slice(b"end\n");
        job
    }

    /// The answer to a request the front stage makes while it resolves
    /// unit `fi` (`crates/hd_resolve/DESIGN.md` §4.13): what the Rust stage
    /// reads through [`hd_resolve::World`].
    fn unit_answer(&self, fi: usize, request: &str) -> Vec<u8> {
        use hd_resolve::World as _;
        let (question, key) = request.split_once(' ').unwrap_or((request, ""));
        let path = |u: u32| self.table.units[u as usize].path.clone();
        let flag = |on: bool| u8::from(on).to_string();
        let none = || "-".to_owned();
        let unit = || self.table.unit_at(key);
        // A module's job reads its own unit's interface, which an import
        // of a test unit from outside never does ([`World::iface`]).
        let iface = |u: UnitId| {
            if u.idx() == fi {
                self.iface_of(u)
            } else {
                self.iface(u.raw())
            }
        };
        let answer = match question {
            // The bundle named the module's file by its key, so the text
            // is not hashed again to find it.
            "source" => {
                return self
                    .table
                    .module(key)
                    .map_or_default(|m| selfhost::source(&self.texts[m.idx()]));
            }
            "interface" => {
                return unit()
                    .and_then(|u| Some((u, iface(u)?)))
                    .map_or_default(|(u, iface)| {
                        let modules: Vec<&str> = self.table.units[u.idx()]
                            .modules
                            .iter()
                            .map(|m| self.table.modules[m.idx()].path.as_str())
                            .collect();
                        unit_stage::dependency(&self.names(), &iface, &modules)
                    });
            }
            "unit" => self.module_unit(key).map_or_else(none, path),
            "usable" => flag(self.usable(key)),
            "test" => flag(self.test_only(key)),
            "published" => self.published(key).map_or_else(none, flag),
            "outside" => self.outside_source(key).unwrap_or_else(none),
            "iface" => flag(unit().is_some_and(|u| iface(u).is_some())),
            "rank" => unit().map_or_else(none, |u| u.raw().to_string()),
            "deep" => unit()
                .and_then(|u| self.iface_of(u))
                .map_or_else(none, |i| format!("{:032x}", i.deep_hash.0)),
            "hints" => self
                .held_index()
                .map_or_else(|| "?".to_owned(), |index| unit_stage::hint_rows(index, key)),
            "std" => return self.std_job(),
            // The bindings of a module of a REPL input's session, which its
            // check gave before the input's.
            "earlier" => {
                return self
                    .table
                    .module(key)
                    .and_then(|m| self.input_bindings[m.idx()].get())
                    .and_then(|b| encode_bindings(b, &self.names()).ok())
                    .unwrap_or_default();
            }
            // `src/lib.hd`, whose scope a REPL input's is nested in.
            "module" => {
                return self.table.module(key).map_or_default(|m| {
                    let unit = self.table.modules[m.idx()].unit;
                    self.modules_job(unit.idx(), &[m], unit_stage::UnitGoal::Uses, false, &[])
                });
            }
            // The units whose implementations neither their trait nor their
            // type leads to, in the closure of a unit under check. A unit
            // whose closure does not read is not checked.
            //
            // Or every unit of the closure, for a rule over all the traits a
            // type implements.
            "universe" | "closure" => unit().map_or_default(|u| self.closure_answer(question, [u])),
            _ => String::new(),
        };
        answer.into_bytes()
    }

    /// One job of the front stage (`Session::resolve`). An import index it
    /// built for a hint is kept.
    fn front(
        &self,
        path: &str,
        bundle: impl FnOnce() -> Vec<u8>,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Option<selfhost::UnitColumns>, NotImplemented> {
        let (columns, hints) = self.files.stages.resolve(path, bundle, serve)?;
        if let Some(rows) = hints {
            let index = Self::read_index(&rows)?;
            self.host.std.import_index(|| index);
            self.put(EntryKind::Graph, self.index_key(), &[&rows]);
        }
        Ok(columns)
    }

    /// The front stage's job for std's import index: every module of std
    /// that is no test, as one unit.
    fn std_job(&self) -> Vec<u8> {
        let std = self.table.packages.len() - 1;
        let mods: Vec<_> = (self.table.modules.iter().enumerate())
            .filter(|(_, m)| usize::from(m.package) == std && m.role != Role::Test)
            .map(|(m, module)| {
                let roots = self.table.use_roots(ModuleId::from_raw(u32_of(m)));
                (module, roots, unit_stage::file_key(&self.texts[m]))
            })
            .collect();
        let entering = unit_stage::Entering::default();
        let lines = mods
            .iter()
            .map(|(module, roots, key)| unit_stage::ModLines {
                path: &module.path,
                tests: false,
                roots,
                session: None,
                source: unit_stage::Source::Key { key, asked: false },
                entering: &entering,
                check: None,
            });
        let mut job = format!("goal {}\n", unit_stage::UnitGoal::Hints.word()).into_bytes();
        job.extend(unit_stage::bundle("std", lines));
        job.extend_from_slice(b"end\n");
        job
    }

    /// Where the store keeps std's import index.
    fn index_key(&self) -> Hash128 {
        let mut key = hd_base::StableHasher::new("import-index");
        key.hash(self.host.std.hash);
        key.finish()
    }

    fn read_index(rows: &[u8]) -> Result<hd_resolve::iface::ImportIndex, NotImplemented> {
        std::str::from_utf8(rows)
            .ok()
            .and_then(hd_resolve::iface::ImportIndex::from_rows)
            .ok_or_else(|| selfhost::resolve_bug("std", "its import index does not read"))
    }

    /// The import index a run or the store holds. The front stage asks
    /// while its own job runs, so this starts no job and never waits for
    /// [`Self::make_index`], whose job waits for that one. The stage builds
    /// a missing index itself.
    fn held_index(&self) -> Option<&hd_resolve::iface::ImportIndex> {
        self.host.std.held_import_index().or_else(|| {
            self.index_entry
                .get_or_init(|| self.stored_index())
                .as_ref()
        })
    }

    fn stored_index(&self) -> Option<hd_resolve::iface::ImportIndex> {
        let key = self.index_key();
        let Some(sections) = self.fetch(EntryKind::Graph, key) else {
            // No other build waits for this one's: each makes its own.
            self.host.store.abandon(EntryKind::Graph, &key);
            return None;
        };
        Self::read_index(sections.first()?.as_ref()).ok()
    }

    /// Std's import index for the Rust checker's hints: the front stage's,
    /// when it runs.
    fn make_index(&self) -> hd_resolve::iface::ImportIndex {
        #[cfg(feature = "rust-resolve")]
        if !selfhost::Session::resolves() {
            return import_hints::build(self.host.std);
        }
        if let Some(index) = self.stored_index() {
            return index;
        }
        let job = self
            .files
            .stages
            .resolve("std", || self.std_job(), &mut |request| {
                self.unit_answer(0, request)
            });
        let index = job.and_then(|(_, hints)| {
            let rows =
                hints.ok_or_else(|| selfhost::resolve_bug("std", "it gave no import index"))?;
            let index = Self::read_index(&rows)?;
            self.put(EntryKind::Graph, self.index_key(), &[&rows]);
            Ok(index)
        });
        index.unwrap_or_else(|e| {
            self.stage::<()>(Stage::Body, Err(e));
            hd_resolve::iface::ImportIndex::default()
        })
    }

    /// The module a use names that does not exist. `None` for a single use
    /// of a name with no parent, which only its interface can judge.
    fn missing_module<'a>(&self, r: &'a hd_project::UseRef) -> Option<&'a str> {
        let gone = |path: &str| self.table.module(path).is_none();
        r.line?;
        if !gone(&r.path) {
            return None;
        }
        let missing = if r.grouped {
            r.path.as_str()
        } else {
            r.path.rsplit_once('.')?.0
        };
        gone(missing).then_some(missing)
    }

    /// The uses of module `m` whose root is wrong or whose module does not
    /// exist, from its skim.
    #[cfg(feature = "rust-resolve")]
    fn rust_use_paths(&self, m: usize, found: &mut DiagBuf) {
        let skim = self.skim_of(m);
        for &(line, error) in &skim.root_errors {
            let path: Vec<_> = skim.file.use_paths[line as usize].split('.').collect();
            let (code, message) = hd_resolve::lower::use_root_diagnostic(error, &path);
            let (lo, hi) = skim.file.use_lines[line as usize];
            found.error(
                code,
                Span {
                    file: FileId::from_raw(u32_of(m)),
                    lo,
                    hi,
                },
                &message,
            );
        }
        for use_ref in &skim.refs {
            let Some(line) = use_ref.line else { continue };
            let Some(missing) = self.missing_module(use_ref) else {
                continue;
            };
            let written = &skim.file.use_paths[line as usize];
            let message = hd_resolve::lower::missing_module_diagnostic(
                missing,
                written,
                false,
                "",
                self.table.outside_source(missing),
            );
            let (lo, hi) = skim.file.use_lines[line as usize];
            found.error(
                Code::UnknownModule,
                Span {
                    file: FileId::from_raw(u32_of(m)),
                    lo,
                    hi,
                },
                &message,
            );
        }
    }

    /// What the uses of unit `fi` report when they name nothing
    /// (`hd_resolve::use_diags`), for an interface this run reused: from
    /// the ported resolve stage, when it runs.
    /// Or which of its paths name no module, for a unit it does not build
    /// ([`unit_stage::UnitGoal::Paths`]).
    fn unit_use_diags(
        &self,
        fi: usize,
        goal: unit_stage::UnitGoal,
    ) -> Result<DiagBuf, NotImplemented> {
        let unit = &self.table.units[fi];
        let mut found = DiagBuf::default();
        let ported = self.front(&unit.path, || self.unit_job(fi, goal), &mut |request| {
            self.unit_answer(fi, request)
        })?;
        if let Some([.., uses, _]) = ported {
            let uses = uses
                .and_then(|bytes| decode_iface_diags(&bytes))
                .ok_or_else(|| {
                    selfhost::resolve_bug(&unit.path, "its use diagnostics do not read")
                })?;
            self.place_iface_diags(fi, &uses, &mut found);
            return Ok(found);
        }
        #[cfg(feature = "rust-resolve")]
        if matches!(goal, unit_stage::UnitGoal::Paths) {
            for m in &unit.modules {
                self.rust_use_paths(m.idx(), &mut found);
            }
        } else {
            self.rust_use_diags(fi, &mut found);
        }
        Ok(found)
    }

    #[cfg(feature = "rust-resolve")]
    fn rust_use_diags(&self, fi: usize, found: &mut DiagBuf) {
        let unit = &self.table.units[fi];
        let mods: Vec<hd_resolve::ModIn<'_>> =
            unit.modules.iter().map(|m| self.mod_in(m.idx())).collect();
        let cx = hd_resolve::Cx {
            names: self.names(),
            unit: unit.id.raw(),
            world: self,
        };
        hd_resolve::use_diags(&cx, &mods, found);
    }

    /// Sets unit `fi`'s interface from the entry a ported resolve stage
    /// gave, as a stored entry's is set, and stores the entry. An entry
    /// that does not read is a bug of the stage.
    fn take_entry(
        &self,
        fi: usize,
        own: Hash128,
        (input, broken): (bool, bool),
        entry: &selfhost::UnitEntry,
        key_of: impl FnOnce(&[(String, bool)]) -> Hash128,
    ) -> Result<(), NotImplemented> {
        let unit = &self.table.units[fi];
        let bug =
            |what: &str| selfhost::resolve_bug(&unit.path, &format!("its {what} does not read"));
        let reads = decode_reads(&entry.reads).ok_or_else(|| bug("read list"))?;
        let uses = decode_iface_diags(&entry.use_diags).ok_or_else(|| bug("use diagnostics"))?;
        let mut found = DiagBuf::default();
        self.place_iface_diags(fi, &uses, &mut found);
        *lock(&self.use_found[fi]) = Some(found);
        let key = key_of(&reads);
        let mentions = self
            .iface_hit(fi, &entry.sections, None, Some(&entry.broken))
            .ok_or_else(|| bug("interface entry"))?;
        let m = unit.modules[0].idx();
        self.keep_input(m, |e| &mut e.iface, || entry.sections.to_vec());
        self.keep_input(m, |e| &mut e.mentions, || mentions.clone());
        if broken {
            return Ok(());
        }
        let sections: [&Vec<u8>; 10] = entry.sections.each_ref();
        self.rows
            .record_iface(fi, (own, key), &entry.reads, &sections);
        if !input && let Some(diags) = decode_iface_diags(&entry.sections[1]) {
            self.leave_reused(fi, own, reads, key, diags, &mentions);
        }
        Ok(())
    }

    /// Sets unit `fi`'s interface from what an earlier build left in
    /// [`Packages::reuse`] under its `reads_key` `own`, when the reads its
    /// key was computed over answer the same in this run and each unit
    /// it names has the same deep hash. Whether it did.
    fn take_reused(&self, fi: usize, own: Hash128) -> bool {
        let Some(kept) = self.reused.and_then(|r| r.get(&own)) else {
            return false;
        };
        let unit = &self.table.units[fi];
        let answers = self.read_answers(unit.id, &kept.reads);
        let rows: Vec<(&str, Hash128)> = answers.iter().map(|(m, h)| (m.as_str(), *h)).collect();
        if iface_key(own, &rows) != kept.key {
            return false;
        }
        let same_deep = |(path, deep): &(String, Hash128)| {
            self.table
                .unit_at(path)
                .and_then(|id| self.iface_of(id))
                .is_some_and(|i| i.deep_hash == *deep)
        };
        if !kept.mentions.iter().all(same_deep) {
            return false;
        }
        self.rows.promote_iface(fi, own, kept.key, &kept.encoded);
        let iface = &kept.iface;
        {
            let mut seen = lock(&self.reused_records);
            seen.0 += iface.items.decoded();
            seen.1 += iface.items.decoded_other();
        }
        self.emit_iface_diags(fi, &kept.diags);
        self.note_iface(&unit.path, iface, false);
        self.report_lock().ok(Stage::UnitIface);
        self.iface_index.insert(unit.id, iface);
        let _ = self.iface[fi].set(Some(Arc::clone(iface)));
        true
    }

    /// Leaves unit `fi`'s interface, as this run read or built it, for
    /// the later builds of an empty [`Packages::reuse`] this run fills.
    fn leave_reused(
        &self,
        fi: usize,
        own: Hash128,
        reads: Vec<(String, bool)>,
        key: Hash128,
        diags: IfaceDiags,
        mentions: &[(String, Hash128)],
    ) {
        let Some(left) = &self.reusing else {
            return;
        };
        // A member-local addition is only for the root whose role changes.
        if self.reused.is_some() && self.table.units[fi].package != 0 {
            return;
        }
        let Some(iface) = self.iface_of(self.table.units[fi].id) else {
            return;
        };
        let Some(encoded) = self.rows.keep_iface(&self.table, fi) else {
            return;
        };
        lock(left).insert(
            own,
            ReusedIface {
                reads,
                key,
                iface,
                encoded,
                header: None,
                diags,
                mentions: mentions.to_vec(),
            },
        );
    }

    /// `diags`, reported in unit `fi`'s files, with each span as a
    /// declaration-relative anchor, as an entry stores them.
    fn anchored_diags(&self, fi: usize, diags: &DiagBuf) -> IfaceDiags {
        self.anchored_module_diags(&self.table.units[fi].modules, diags)
    }

    /// [`Self::anchored_diags`] that count their modules in `modules`.
    fn anchored_module_diags(&self, modules: &[ModuleId], diags: &DiagBuf) -> IfaceDiags {
        let module_of = |file: FileId| modules.iter().position(|x| x.raw() == file.raw());
        (0..diags.len())
            .map(|i| {
                let sp = diags.primary[i];
                let m = module_of(sp.file).unwrap_or(0);
                let fixes = diags.fixes[i];
                let fixes = (fixes.start..fixes.start + fixes.len)
                    .filter_map(|f| {
                        let f = f as usize;
                        let edits = diags.edits[diags.fix_edits[f].range()]
                            .iter()
                            .map(|e| {
                                let m = module_of(e.span.file)?;
                                let idx = modules[m].idx();
                                let (anchor, lo, hi) =
                                    edit_anchor(self.span_index(idx), &self.src(idx), e.span);
                                Some((m, anchor, lo, hi, diags.get_text(e.text).to_owned()))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Some(IfaceFix {
                            title: diags.get_text(diags.fix_title[f]).to_owned(),
                            exact: diags.fix_safety[f] == hd_diag::FixSafety::Exact,
                            edits,
                        })
                    })
                    .collect();
                (
                    m,
                    diags.code[i],
                    diags.severity[i],
                    self.span_index(modules[m].idx()).of_span(
                        &self.src(modules[m].idx()),
                        sp.lo,
                        sp.hi,
                    ),
                    diags.get_text(diags.message[i]).to_owned(),
                    fixes,
                    self.anchor_labels(diags, i),
                )
            })
            .collect()
    }

    fn span_index(&self, m: usize) -> &hd_resolve::anchor::SpanIndex {
        self.span_indexes[m].get_or_init(|| hd_resolve::anchor::SpanIndex::new(&self.src(m)))
    }

    fn anchor_labels(&self, diags: &DiagBuf, row: usize) -> Vec<IfaceLabel> {
        diags
            .labels(row)
            .iter()
            .map(|(span, message)| IfaceLabel {
                module: self.table.modules[span.file.idx()].path.clone(),
                anchor: self.span_index(span.file.idx()).of_span(
                    &self.src(span.file.idx()),
                    span.lo,
                    span.hi,
                ),
                message: message.clone(),
            })
            .collect()
    }

    fn place_label(&self, label: &IfaceLabel) -> Option<Span> {
        let module = self.table.module(&label.module)?;
        self.span_index(module.idx())
            .resolve(&self.src(module.idx()), &label.anchor)
    }

    /// The modules and units a header lowering of unit `fid` read, as
    /// its read list: each module path it asked about, and whether it
    /// opened the interface of that module's unit. A unit opened
    /// through no module it asked about is listed by its first module.
    #[cfg(feature = "rust-resolve")]
    fn read_list(&self, fid: UnitId, reads: &hd_resolve::Reads) -> Vec<(String, bool)> {
        // `reads.modules` is sorted, so `out` is, by path.
        let mut out: Vec<(String, bool)> = Vec::new();
        let mut covered = Vec::new();
        for m in &reads.modules {
            let f = self.table.unit_of_module(m).map(UnitId::raw);
            let opened = f.is_some_and(|f| f != fid.raw() && reads.units.contains(&f));
            if opened {
                covered.extend(f);
            }
            out.push((m.clone(), opened));
        }
        for f in reads.units.iter().filter(|f| !covered.contains(*f)) {
            let first = self
                .table
                .units
                .get(*f as usize)
                .and_then(|g| g.modules.first());
            if let Some(m) = first {
                let path = &self.table.modules[m.idx()].path;
                match out.binary_search_by(|(p, _)| p.cmp(path)) {
                    Ok(at) => out[at].1 = true,
                    Err(at) => out.insert(at, (path.clone(), true)),
                }
            }
        }
        out
    }

    /// The run's answer for each read of a read list, for `iface_key`:
    /// the module's unit, whether a use may name it and whether it is
    /// test-only code, and, when the lowering opened its unit's
    /// interface, that interface's deep hash and names hash.
    fn read_answers(&self, fid: UnitId, reads: &[(String, bool)]) -> Vec<(String, Hash128)> {
        use hd_resolve::World as _;
        reads
            .iter()
            .map(|(m, opened)| {
                let mut k = hd_base::StableHasher::new("iface-read");
                match self.table.unit_of_module(m) {
                    Some(f) => {
                        k.u8(1);
                        k.str(&self.table.units[f.idx()].path);
                        if *opened {
                            match self.iface_of(f).filter(|_| f != fid) {
                                Some(i) => {
                                    k.u8(1);
                                    k.hash(i.deep_hash);
                                    k.hash(i.names_hash);
                                }
                                None => k.u8(0),
                            }
                        }
                    }
                    None => k.u8(0),
                }
                k.u8(u8::from(self.usable(m)));
                k.u8(u8::from(self.test_only(m)));
                k.u8(self.published(m).map_or(2, u8::from));
                (m.clone(), k.finish())
            })
            .collect()
    }

    /// `reads_key(F)` (`crates/hd_cache/DESIGN.md` §5.3): what unit
    /// `fi`'s own source decides of its interface and its uses.
    fn reads_key(&self, fi: usize) -> Hash128 {
        let unit = &self.table.units[fi];
        let apis: Vec<FileApi<'_>> = unit
            .modules
            .iter()
            .map(|m| FileApi {
                module: &self.table.modules[m.idx()].path,
                role: ROLE,
                api_text_hash: self.skim_of(m.idx()).file.api_text_hash,
            })
            .collect();
        let semantic = reads_key(
            self.toolchain,
            self.package_key_of(unit.package),
            &unit.path,
            &apis,
            self.roots_hash(fi),
        );
        let mut key = hd_base::StableHasher::new("iface-own-derivation-facts-v1");
        key.hash(semantic);
        for m in &unit.modules {
            key.hash(self.doc_hash(m.idx()));
        }
        key.finish()
    }

    /// Only attached documentation affects generated metadata
    /// (`FileSkim::doc_hash`).
    fn doc_hash(&self, m: usize) -> Hash128 {
        self.skim_of(m).file.doc_hash
    }

    /// The hash of the use roots of unit `fi`'s modules (`UseRoots`):
    /// what a use's root names, which no read records.
    fn roots_hash(&self, fi: usize) -> Hash128 {
        let mut k = hd_base::StableHasher::new("use-roots");
        for m in &self.table.units[fi].modules {
            let r = self.table.use_roots(*m);
            k.str(&r.pkg);
            k.str(&r.base);
            k.str(&r.floor);
            k.u32(u32_of(r.deps.len()));
            for (name, root) in &r.deps {
                k.str(name);
                k.str(root);
            }
            k.u32(u32_of(r.dev.len()));
            for (name, root, back) in &r.dev {
                k.str(name);
                k.str(root);
                k.u8(u8::from(*back));
            }
            k.u8(r.access as u8);
            self.hash_publication(m.idx(), &mut k);
        }
        k.finish()
    }

    /// Hashes the publication facts module `m`'s uses read
    /// (`module.vis.parent`): for each module of three or more segments
    /// that a use path passes through, or a grouped use names, whether its
    /// parent re-exports it. They decide `private-module`, and no
    /// interface hash holds them: the parent's own text does. Cost:
    /// O(segments) table lookups per use.
    fn hash_publication(&self, m: usize, k: &mut hd_base::StableHasher) {
        let skim = self.skim_of(m);
        let mut fact = |path: &str| {
            if let Some(published) = self.table.published(path) {
                k.str(path);
                k.u8(u8::from(published));
            }
        };
        let paths = skim.refs.iter().map(|r| r.path.as_str());
        for path in paths.chain(skim.test_uses.iter().map(String::as_str)) {
            let ends = path.match_indices('.').map(|(i, _)| i).skip(1);
            for end in ends.chain([path.len()]) {
                fact(&path[..end]);
            }
        }
        // A use of another package's root binds a name through which a body
        // path reaches that package's top-level modules
        // (`module.vis.parent`): each one's fact, O(the package's
        // modules) per such use.
        for r in skim
            .refs
            .iter()
            .filter(|r| !r.grouped && !r.path.contains('.'))
        {
            let Some(root) = self.table.module(&r.path) else {
                continue;
            };
            if self.table.modules[root.idx()].package == self.table.modules[m].package {
                continue;
            }
            for below in self.table.modules_below(&r.path) {
                if !below[r.path.len() + 1..].contains('.') {
                    fact(below);
                }
            }
        }
        let mut child = String::new();
        for r in skim.refs.iter().filter(|r| r.grouped) {
            for (name, _) in &r.names {
                child.clear();
                child.push_str(&r.path);
                child.push('.');
                child.push_str(name);
                fact(&child);
            }
        }
    }

    /// Sets unit `fi`'s interface from the sections of its `iface`
    /// entry and the deep hashes of the units it names: `mentions`, or
    /// else this run's interfaces'. Returns those, if the sections decode.
    /// `built` marks an entry a ported stage gave in this run, and holds
    /// the unit's broken names, which a stored entry never has.
    fn iface_hit(
        &self,
        fi: usize,
        sections: &[impl AsRef<[u8]>],
        mentions: Option<&[(String, Hash128)]>,
        built: Option<&[u8]>,
    ) -> Option<Vec<(String, Hash128)>> {
        let unit = &self.table.units[fi];
        let names = self.names();
        let (blob, dsec) = (sections.first()?.as_ref(), sections.get(1)?.as_ref());
        let blob: Arc<[u8]> = Arc::from(blob);
        // Each item record decodes on first use (#213).
        let (mut items, exports) = hd_resolve::decode_lazy(&names, blob.clone())?;
        items.attach_docs(sections.get(8)?.as_ref())?;
        let (Some(diags), Some(rows), Some(private), Some(looped), Some(module_uses)) = (
            decode_iface_diags(dsec),
            sections
                .get(2)
                .and_then(|b| hd_resolve::anchor::decode(b.as_ref())),
            sections
                .get(3)
                .and_then(|b| hd_resolve::decode_private_names(&names, b.as_ref())),
            sections
                .get(4)
                .and_then(|b| hd_resolve::decode_private_names(&names, b.as_ref())),
            sections
                .get(5)
                .and_then(|b| hd_resolve::decode_module_uses(b.as_ref())),
        ) else {
            return None;
        };
        let mentions = match mentions {
            Some(m) => m.to_vec(),
            None => match sections.get(7) {
                Some(b) => self.mentioned(b.as_ref())?,
                None => self.mentions(unit.id, &items, &exports)?,
            },
        };
        // The hash of the blob without the impls of private types, when
        // it has any: sixteen bytes, or none.
        let api_blob = sections
            .get(6)
            .and_then(|b| <[u8; 16]>::try_from(b.as_ref()).ok())
            .map(|b| Hash128(u128::from_le_bytes(b)));
        // The part a unit reads without naming this one, and the units
        // whose functions it names: a section every entry has.
        let (transitive, value_units) = decode_transitive(sections.get(9)?.as_ref())?;
        let mut iface = hd_resolve::unit_iface(
            &unit.path,
            items,
            exports,
            blob,
            api_blob,
            &mentions,
            module_uses,
        );
        iface.spans = spans_of(&iface.items, &rows);
        iface.private_names = private.into_iter().collect();
        iface.loop_names = looped.into_iter().collect();
        iface.names_hash = names_hash(sections.get(3)?.as_ref(), sections.get(4)?.as_ref());
        iface.visible_hash = transitive;
        iface.value_units = value_units;
        if let Some(broken) = built {
            let broken = hd_resolve::decode_private_names(&names, broken)?;
            iface.set_broken(&names, broken, &mentions);
        }
        self.emit_iface_diags(fi, &diags);
        self.note_iface(&unit.path, &iface, built.is_some());
        self.report_lock().ok(Stage::UnitIface);
        self.iface_index.insert(unit.id, &iface);
        let _ = self.iface[fi].set(Some(Arc::new(iface)));
        Some(mentions)
    }

    /// Reads unit `fi` from the session when it is an earlier REPL
    /// input's ([`Session::inputs`]): its interface, its header findings,
    /// its init order (one module, so no cycle) and its module's check,
    /// with no task, no key and no store read. Whether it did.
    fn read_kept(&self, fi: usize) -> bool {
        let Some(kept) = self.kept_unit(fi) else {
            return false;
        };
        let (Some(iface), Some(mentions), Some(header), Some(uses), Some(check)) = (
            kept.iface.as_deref(),
            kept.mentions.as_deref(),
            kept.header.as_ref().and_then(|h| h.first()),
            kept.header
                .as_ref()
                .and_then(|h| h.get(1))
                .and_then(|b| decode_iface_diags(b)),
            kept.check.as_deref(),
        ) else {
            return false;
        };
        if self.iface_hit(fi, iface, Some(mentions), None).is_none() {
            return false;
        }
        let fid = self.table.units[fi].id;
        let Some(found) = self
            .iface_of(fid)
            .and_then(|own| decode_header_findings(header, &own.items))
        else {
            return false;
        };
        self.report_lock().ok(Stage::HeaderCheck);
        self.emit_iface_diags(fi, &uses);
        self.emit_findings(&found);
        let _ = self.init_runs[fi].set(Vec::new());
        self.report_lock().ok(Stage::InitOrder);
        let m = self.table.units[fi].modules[0].idx();
        self.report_lock().ok(Stage::ModulePrep);
        self.read_check(m, check, CheckInput::Full);
        true
    }

    fn note_iface(&self, path: &str, iface: &UnitIface, built: bool) {
        let mut c = lock(&self.counters);
        if built {
            c.ifaces_built.push(path.to_owned());
        }
        c.deep_hashes.insert(path.to_owned(), iface.deep_hash);
        c.iface_blobs
            .insert(path.to_owned(), hd_base::hash128(&iface.blob));
    }

    #[cfg(feature = "rust-resolve")]
    fn mod_in(&self, m: usize) -> hd_resolve::ModIn<'_> {
        let path = self.table.modules[m].path.clone();
        let seeds = hd_resolve::seed::items(&self.names(), &path);
        hd_resolve::ModIn {
            path,
            roots: self.table.use_roots(ModuleId::from_raw(u32_of(m))),
            src: self.src(m),
            seeds,
            tests: false,
            session: self.session_scope(m),
            uses: false,
            imports: false,
        }
    }

    /// The number of the REPL input module `m` is, if it is one
    /// ([`Goal::ReplInput`]).
    fn repl_number(&self, m: usize) -> Option<u32> {
        self.repl_inputs().numbers[m]
    }

    fn repl_inputs(&self) -> &ReplInputs {
        &self.repl_inputs
    }

    /// The root package's `src/lib.hd`, if it has one.
    fn lib_module(&self) -> Option<usize> {
        self.repl_inputs.lib
    }

    /// Whether REPL input `m`'s session holds `src/lib.hd`
    /// ([`ReplInputs::with_lib`]): only then is the library built for it,
    /// and only then does it see the library's names.
    fn with_lib(&self, m: usize) -> bool {
        self.repl_inputs.with_lib[m]
    }

    /// The library, for REPL input `m`, when its session holds it.
    fn session_lib(&self, m: usize) -> Option<usize> {
        self.lib_module().filter(|_| self.with_lib(m))
    }

    /// Whether this run builds unit `f`: a REPL input's build builds the
    /// units the input's closure holds (`cli.repl.uses.other`), so a
    /// broken module it never reaches does not stop it, and those of
    /// the runtime's, which the compiler roots after an entry
    /// (`RT_SOURCE`); every other run builds them all.
    fn builds(&self, f: UnitId) -> bool {
        let scoped = self
            .check_scope
            .get()
            .and_then(Option::as_ref)
            .is_none_or(|(_, units)| units[f.idx()]);
        scoped
            && self
                .repl_scope
                .get_or_init(|| {
                    let m = self.repl_inputs.input?;
                    Some(
                        self.reach_mask(
                            std::iter::once(self.table.modules[m].unit)
                                .chain(self.rt_units())
                                .chain(self.language_units().iter().copied()),
                        ),
                    )
                })
                .as_ref()
                .is_none_or(|s| s[f.idx()])
    }

    /// The units of [`rt_roots`], the hd the compiler roots after an
    /// entry, when the run's std has them.
    fn rt_units(&self) -> impl Iterator<Item = UnitId> + '_ {
        rt_roots(&self.table, self.checked(), self.report())
            .map(|m| self.table.modules[m.idx()].unit)
    }

    /// Whether this run builds module `m`: a module of a unit it builds,
    /// which a REPL input's build also reached ([`repl_texts`]). A module
    /// of such a unit that the input does not reach is empty for the run,
    /// as are its items.
    fn builds_module(&self, m: usize) -> bool {
        self.builds(self.table.modules[m].unit)
            && self.reached.as_ref().is_none_or(|r| r[m])
            && self
                .check_scope
                .get()
                .and_then(Option::as_ref)
                .is_none_or(|(reach, _)| reach[m])
    }

    /// A narrowed run's scope: per module, whether the run reaches it, and
    /// the units it builds. `None` when the run checks the whole package.
    /// `hd check FILE` ([`Packages::check_roots`]) reaches through `use`s
    /// from FILE's modules, `tests:` blocks included, as it filters its
    /// output, and builds the reached modules' unit closures. A program
    /// checks only the root package's modules its entry reaches through
    /// `use`s (`cli.exe.reach`). Dependency interfaces are limited to the
    /// real-use closure plus fixed language providers and runtime roots;
    /// unscoped checks still include every module of the root package.
    /// Cost: one walk over reached modules' uses, including fixed implicit roots.
    fn check_scope(&self) -> Option<(Vec<bool>, Vec<bool>)> {
        let n = self.table.modules.len();
        let file_of = |m: usize| &self.table.files[self.table.modules[m].file.idx()];
        let program = match &self.goal {
            Goal::Program { entry } | Goal::Scenario { entry, .. } => {
                let path = format!("{}.{entry}", hd_project::package_ident(&self.package));
                Some(
                    self.table
                        .modules
                        .iter()
                        .position(|module| module.path == path)?,
                )
            }
            // The engine's entry is a std module, whose units reach the rest.
            Goal::Engine => Some(
                self.table
                    .modules
                    .iter()
                    .position(|module| module.path == ENGINE_MODULE)?,
            ),
            _ => None,
        };
        let mut stack: Vec<usize> = if let Some(entry) = program {
            vec![entry]
        } else {
            match self.check_roots.as_ref().filter(|_| self.analyze()) {
                Some(roots) => (0..n).filter(|&m| roots.contains(file_of(m))).collect(),
                None => (0..n)
                    .filter(|&m| self.table.modules[m].package == 0)
                    .collect(),
            }
        };
        // These are implicit program roots even when std is the root
        // package itself. No package needs an all-interfaces exception.
        if program.is_some() {
            stack.extend(language_modules(&self.table));
            stack.extend(rt_roots(&self.table, self.checked(), self.report()).map(ModuleId::idx));
        }
        let mut reach = vec![false; n];
        while let Some(m) = stack.pop() {
            if std::mem::replace(&mut reach[m], true)
                || (program.is_some() && self.table.modules[m].package != 0)
            {
                continue;
            }
            let s = self.skim_of(m);
            let tests = if program.is_some() {
                &[][..]
            } else {
                &s.test_uses[..]
            };
            stack.extend(
                s.uses
                    .iter()
                    .chain(tests)
                    .filter_map(|u| self.table.module_of_use(u))
                    .map(ModuleId::idx),
            );
        }
        let starts: Vec<UnitId> = (0..n)
            .filter(|&m| reach[m])
            .flat_map(|m| self.module_units(m))
            .chain(self.rt_units())
            .chain(self.language_units().iter().copied())
            .collect();
        let units = self.reach_mask(starts);
        for (m, module) in self.table.modules.iter().enumerate() {
            reach[m] |= module.package != 0;
        }
        Some((reach, units))
    }

    /// The inputs before REPL input `m` that it sees, in order: not the
    /// failed ones ([`Packages::failed_inputs`]); none for any other
    /// module.
    fn earlier_inputs(&self, m: usize) -> &[(u32, usize)] {
        let visible = &self.repl_inputs().visible;
        let n = self
            .repl_number(m)
            .map_or(0, |n| visible.partition_point(|(k, _)| *k < n));
        &visible[..n]
    }

    /// What the inputs this run built bring into the session
    /// ([`Session::names`], [`Session::impls`]), and what each needs of
    /// the earlier ones and of the library ([`InputEntries::deps`],
    /// [`InputEntries::lib`]), from their interfaces and identifiers. An
    /// identifier names the latest earlier input, of the session or built
    /// here, that brings its name in and did not fail. Cost: each built
    /// input's exports, items and identifiers.
    fn session_names(
        &self,
        inputs: &mut BTreeMap<u32, InputEntries>,
    ) -> (BTreeMap<String, Vec<u32>>, BTreeSet<u32>) {
        let repl = &self.repl_inputs;
        let mut names: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let mut impls = BTreeSet::new();
        for (&number, entries) in inputs.iter_mut() {
            let Ok(at) = repl.sorted.binary_search_by_key(&number, |(n, _)| *n) else {
                continue;
            };
            let k = repl.sorted[at].1;
            let module = &self.table.modules[k];
            let Some(iface) = self.iface_of(module.unit) else {
                continue;
            };
            let visible = |n: &u32| *n < number && !repl.failed.contains(n);
            let latest = |word: &str| {
                let here = names
                    .get(word)
                    .and_then(|v| v.iter().rev().copied().find(visible));
                let kept = (self.session)
                    .and_then(|s| s.names.get(word)?.iter().rev().copied().find(visible));
                here.max(kept)
            };
            let mut deps: BTreeSet<u32> = BTreeSet::new();
            // What it declares beyond bindings, a later build may call,
            // instantiate or lay out, and that reads what it names.
            let code = (0..iface.items.len())
                .filter_map(|i| iface.items.get(i))
                .any(|item| !matches!(item.data, ItemData::Binding(_)));
            if code {
                deps.extend(identifiers(&self.texts[k]).into_iter().filter_map(latest));
            }
            for (path, _) in entries.mentions.iter().flatten() {
                let unit = self.table.unit_at(path);
                let first = unit.and_then(|u| self.table.units[u.idx()].modules.first());
                deps.extend(first.and_then(|m| self.repl_number(m.idx())));
            }
            // The declarations its bindings' types name, which a later
            // input reads the bindings by: the paths a type's wire table
            // holds, each with its ancestors, so each input module among
            // them.
            let tables = self.names();
            let mut written =
                hd_types::wire::TableWriter::new(tables.pool, tables.paths, tables.syms);
            for b in self.input_bindings[k].get().into_iter().flatten() {
                let _ = written.ty(b.ty);
                // Include each checked binder, even in destructuring patterns.
                let name = tables
                    .paths
                    .segment(hd_base::PathId::from_raw(b.def.raw()))
                    .to_owned();
                names.entry(name).or_default().push(number);
            }
            for path in written.paths() {
                let Some(m) = self.module_nodes.get(&path) else {
                    continue;
                };
                if let Some(n) = self.repl_number(m.idx()) {
                    deps.insert(n);
                } else {
                    entries
                        .providers
                        .push(self.table.modules[m.idx()].path.clone());
                }
            }
            deps.remove(&number);
            entries.deps = deps.into_iter().collect();
            entries.lib = repl.with_lib[k];
            entries.scope = hd_syntax::top_level_names(&self.texts[k]);
            if iface.items.impls().next().is_some() {
                impls.insert(number);
            }
            // Each name it declares, binds or brings in with `use`, as the
            // library's names are read (`lib_names`): a superset of what its
            // scope binds, so a later build never leaves out a binder. A
            // trait it binds also brings in its methods' names, since a
            // method call finds a trait by its method's name, not its own
            // (`trait.avail.concrete`).
            let syms = &self.names().syms;
            let own = || iface.exports.iter().filter(|e| e.module == module.path);
            let methods = own()
                .filter(|e| e.kind == hd_resolve::iface::HeadKind::Trait)
                .filter_map(|e| {
                    let declared = self.iface_of(self.item_unit(e.def)?)?;
                    let item = declared.items.get(*declared.by_def.get(&e.def)?)?;
                    let ItemData::Trait(data) = &item.data else {
                        return None;
                    };
                    Some(
                        data.methods
                            .iter()
                            .map(|(name, _)| *name)
                            .collect::<Vec<_>>(),
                    )
                })
                .flatten();
            let exported = (own().map(|e| e.name).chain(methods))
                .map(|name| syms.resolve(name).to_owned())
                .chain(lib_names(&self.texts[k]));
            for name in exported {
                names.entry(name).or_default().push(number);
            }
        }
        for numbers in names.values_mut() {
            numbers.sort_stable();
            numbers.dedup();
        }
        (names, impls)
    }

    /// The modules REPL input `m` sees through its session scope:
    /// `src/lib.hd`, when its session holds it, then the earlier inputs in
    /// order. None for any other module.
    fn session_modules(&self, m: usize) -> Vec<String> {
        if self.repl_number(m).is_none() {
            return Vec::new();
        }
        let earlier = self.earlier_inputs(m).iter().map(|(_, k)| *k);
        self.session_lib(m)
            .into_iter()
            .chain(earlier)
            .map(|k| self.table.modules[k].path.clone())
            .collect()
    }

    /// What a REPL input's session is made of, in the order its scopes
    /// nest: `src/lib.hd`, when it holds it, then the earlier inputs, the
    /// newest last. `None` for any other module.
    fn session_outer(&self, m: usize) -> Option<Vec<unit_stage::Nested>> {
        self.repl_number(m)?;
        let nested = |by: String, k: usize| unit_stage::Nested {
            by,
            module: self.table.modules[k].path.clone(),
            unit: self.table.units[self.table.modules[k].unit.idx()]
                .path
                .clone(),
        };
        let lib = self
            .session_lib(m)
            .map(|l| nested("src/lib.hd".to_owned(), l));
        let earlier = self.earlier_inputs(m).iter();
        Some(
            lib.into_iter()
                .chain(earlier.map(|&(n, k)| nested(format!("repl#{n}"), k)))
                .collect(),
        )
    }

    /// The entries REPL input `m` left in the session, when it is an input
    /// before the one this run builds ([`Session::inputs`]).
    fn kept_input(&self, m: usize) -> Option<&InputEntries> {
        let n = self.repl_number(m)?;
        match self.goal {
            Goal::ReplInput { .. } if !self.repl_inputs.builds(n) => self.session?.inputs.get(&n),
            _ => None,
        }
    }

    /// [`Run::kept_input`] for unit `fi`, which an input has to itself.
    fn kept_unit(&self, fi: usize) -> Option<&InputEntries> {
        match self.table.units[fi].modules.as_slice() {
            [m] => self.kept_input(m.idx()),
            _ => None,
        }
    }

    /// Whether module `m` is an earlier REPL input read from the session
    /// ([`Run::read_kept`]).
    fn is_kept(&self, m: usize) -> bool {
        self.kept
            .get()
            .is_some_and(|k| k[self.table.modules[m].unit.idx()])
    }

    /// Records an entry of a REPL input this run builds, when module `m`
    /// is one ([`Session::inputs`]).
    fn keep_input<T>(
        &self,
        m: usize,
        part: fn(&mut InputEntries) -> &mut Option<T>,
        value: impl FnOnce() -> T,
    ) {
        if let Some(n) = self.repl_number(m).filter(|n| self.repl_inputs.builds(*n)) {
            *part(lock(&self.input_entries).entry(n).or_default()) = Some(value());
        }
    }

    /// The trie nodes of the modules of REPL input `m`'s session
    /// ([`hd_check::BodyCx::session`]): the input, `src/lib.hd` and the
    /// earlier inputs. Never another module of the package or a
    /// dependency's, whose private members stay private
    /// (`cli.repl.package.lib` names only `src/lib.hd`). Empty for any
    /// other module.
    fn session_nodes(&self, m: usize) -> Vec<hd_base::PathId> {
        if self.repl_number(m).is_none() {
            return Vec::new();
        }
        let names = self.names();
        let own = &self.table.modules[m].path;
        std::iter::once(own)
            .chain(&self.session_modules(m))
            .map(|p| names.module(p))
            .collect()
    }

    /// `src/lib.hd` lowered against its frozen interface, once per run.
    /// Only the tasks of a REPL input whose session holds the library call
    /// it ([`Run::with_lib`]): the input's closure holds the library's
    /// unit, so its interface is built first. Another module's task may
    /// run before that interface and would fix the result at `None` for the
    /// whole run.
    fn lib_scope(&self) -> Option<&LibScope> {
        self.lib_scope
            .get_or_init(|| {
                let lib = self.lib_module()?;
                let o = self.lower_module(lib, &mut DiagBuf::default())?;
                let private = o
                    .items
                    .into_iter()
                    .filter(|i| !i.public && !matches!(i.data, ItemData::Impl { .. }))
                    .collect();
                Some(LibScope {
                    scope: o.scope,
                    #[cfg(feature = "rust-resolve")]
                    kinds: o.kinds,
                    private,
                })
            })
            .as_ref()
    }

    /// The session scope of REPL input `m` (`cli.repl.package.lib`):
    /// `src/lib.hd`'s scope, with the top-level names of each earlier input
    /// nested in it, the newest last. An input exports every top-level
    /// name it declares or uses (`hd_resolve::ModIn::session`), so its
    /// interface's exports are those names.
    #[cfg(feature = "rust-resolve")]
    fn session_scope(&self, m: usize) -> Option<Arc<hd_resolve::SessionScope>> {
        self.repl_number(m)?;
        let scope = self.session_scopes[m].get_or_init(|| {
            let lib = if self.with_lib(m) {
                self.lib_scope()
            } else {
                None
            };
            let mut out = lib.map_or_else(hd_resolve::SessionScope::default, |lib| {
                hd_resolve::SessionScope {
                    scope: lib.scope.clone(),
                    kinds: lib.kinds.clone(),
                    declared_by: lib
                        .scope
                        .name
                        .iter()
                        .zip(&lib.scope.origin)
                        .filter(|(_, o)| **o != hd_resolve::Origin::Prelude)
                        .map(|(&n, _)| (n, "src/lib.hd".to_owned()))
                        .collect(),
                    modules: Vec::new(),
                }
            });
            out.modules = self.session_modules(m);
            for &(number, k) in self.earlier_inputs(m) {
                let module = &self.table.modules[k];
                let Some(iface) = self.iface_of(module.unit) else {
                    continue;
                };
                let mut inner = hd_resolve::ModuleScope::default();
                for e in iface.exports.iter().filter(|e| e.module == module.path) {
                    let b = hd_resolve::Binding {
                        kind: hd_resolve::BindingKind::Item,
                        value: e.def.raw(),
                    };
                    inner.bind(e.name, b, hd_resolve::Origin::Use, u32::MAX);
                    out.kinds.insert(e.def, e.kind);
                    out.declared_by.insert(e.name, format!("repl#{number}"));
                }
                let names = self.names();
                for (_, local, path) in &iface.module_uses {
                    let name = names.syms.intern(local);
                    let value = u32::try_from(inner.modules.len()).unwrap_or(u32::MAX);
                    inner.modules.push(path.clone());
                    let b = hd_resolve::Binding {
                        kind: hd_resolve::BindingKind::Module,
                        value,
                    };
                    inner.bind(name, b, hd_resolve::Origin::Use, u32::MAX);
                    out.declared_by.insert(name, format!("repl#{number}"));
                }
                out.scope.nest(&inner);
            }
            Arc::new(out)
        });
        Some(Arc::clone(scope))
    }

    /// One module's items (private ones included), scope and kinds,
    /// against its unit's frozen interface. Header diagnostics are the
    /// unit interface's and use diagnostics its `HeaderCheck`'s, so
    /// `diags` here is the caller's to drop.
    fn lower_module(&self, m: usize, diags: &mut DiagBuf) -> Option<ModOut> {
        let module = &self.table.modules[m];
        self.iface_of(module.unit)?;
        match self.ported_module(m, diags) {
            #[cfg(feature = "rust-resolve")]
            Ok(None) => self.build_module(m, diags),
            Ok(ported) => ported,
            Err(e) => {
                self.stage::<()>(Stage::ModulePrep, Err(e));
                None
            }
        }
    }

    /// [`Self::lower_module`] from the Rust resolver.
    #[cfg(feature = "rust-resolve")]
    fn build_module(&self, m: usize, diags: &mut DiagBuf) -> Option<ModOut> {
        let module = &self.table.modules[m];
        let own = self.iface_of(module.unit)?;
        let cx = hd_resolve::Cx {
            names: self.names(),
            unit: module.unit.raw(),
            world: self,
        };
        // In the test role, its `tests:` block's items are its items too.
        let mods = [hd_resolve::ModIn {
            tests: self.role(m) == "test",
            uses: self.lint_reads_uses(m) || self.records_uses(m),
            imports: self.records_uses(m),
            ..self.mod_in(m)
        }];
        let out = hd_resolve::lower::build_unit(&cx, &mods, Some(own), diags);
        out.modules.into_iter().next()
    }

    /// [`Self::lower_module`] from the front stage: the module its unit's
    /// build made, or the one module lowered over the unit's interface.
    /// `None` when the stage is not selected, or declines it.
    /// cost: the module's sections, written, copied and read once.
    fn ported_module(
        &self,
        m: usize,
        diags: &mut DiagBuf,
    ) -> Result<Option<ModOut>, NotImplemented> {
        let module = &self.table.modules[m];
        let fi = module.unit.idx();
        let mid = [ModuleId::from_raw(u32_of(m))];
        let tests = self.role(m) == "test";
        let columns = self.front(
            &module.path,
            || self.modules_job(fi, &mid, unit_stage::UnitGoal::Module, tests, &[]),
            &mut |request| self.unit_answer(fi, request),
        )?;
        let Some([items, docs, facts, uses, tested, ..]) = columns else {
            return Ok(None);
        };
        let sections = [&items, &docs, &facts].map(|s| s.as_deref().unwrap_or_default());
        let read = |bytes: Option<Vec<u8>>| decode_iface_diags(&bytes?);
        let out = hd_resolve::module_wire::decode_module(&self.names(), module.file, sections)
            .zip(read(uses))
            .zip(read(tested));
        let Some(((mut out, uses), tested)) = out else {
            let why = "the module it gave does not read";
            return Err(selfhost::resolve_bug(&module.path, why));
        };
        self.place_module_diags(&mid, &uses, diags);
        self.place_module_diags(&mid, &tested, &mut out.test_diags);
        Ok(Some(out))
    }

    /// The scope of each module of the root package, as text (`hd doc`
    /// links): the module's own declarations and the names its `use`s bind.
    fn doc_scopes(&self) -> Vec<(String, Vec<(String, hd_resolve::Named)>)> {
        let names = self.names();
        let mut out = Vec::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            if module.package != 0 || !self.parse_of(m).is_ok() {
                continue;
            }
            if let Some(o) = self.lower_module(m, &mut DiagBuf::default()) {
                out.push((module.path.clone(), o.scope.named(&names)));
            }
        }
        out
    }

    /// Where an item, or one of its written types (`slot`), sits in its
    /// file: resolved from the interface's declaration-relative anchors
    /// against this run's parse. Falls back to the start of the module file.
    fn item_span(&self, d: DefId, slot: u32) -> Span {
        let Some(mid) = self.item_module(d) else {
            return Span {
                file: FileId::from_raw(u32::MAX),
                lo: 0,
                hi: 0,
            };
        };
        let module = &self.table.modules[mid.idx()];
        let fallback = Span {
            file: module.file,
            lo: 0,
            hi: 0,
        };
        let Some(iface) = self.iface_of(module.unit) else {
            return fallback;
        };
        let Some((m, anchor)) = iface
            .spans
            .get(&(d, slot))
            .or_else(|| iface.spans.get(&(d, 0)))
        else {
            return fallback;
        };
        let Some(target) = self.table.units[module.unit.idx()].modules.get(*m as usize) else {
            return fallback;
        };
        // The anchors of a unit with a broken module are this run's:
        // its interface is never stored (`unit_iface`).
        self.span_index(target.idx())
            .resolve(&self.src(target.idx()), anchor)
            .unwrap_or(fallback)
    }

    /// Strict lookup: an older/missing anchor never falls back to deleting
    /// the whole header when a visibility edit is proposed.
    fn visibility_span(&self, def: DefId) -> Option<Span> {
        let mid = self.item_module(def)?;
        let module = &self.table.modules[mid.idx()];
        let iface = self.iface_of(module.unit)?;
        let (m, anchor) = iface
            .spans
            .get(&(def, hd_resolve::anchor::VISIBILITY_SLOT))?;
        let target = self.table.units[module.unit.idx()]
            .modules
            .get(*m as usize)?;
        let src = self.src(target.idx());
        let first = self.span_index(target.idx()).resolve(&src, anchor)?;
        let (end_module, end_anchor) = iface
            .spans
            .get(&(def, hd_resolve::anchor::VISIBILITY_END_SLOT))?;
        if end_module != m {
            return None;
        }
        let keyword = self.span_index(target.idx()).resolve(&src, end_anchor)?;
        Some(Span {
            hi: keyword.lo,
            ..first
        })
    }

    /// `HeaderCheck(F)`: stage B (§4.10.1) over F's interface, its goals
    /// asked through the solver with the impls of `closure(F)` and its
    /// impl universe, taken when the task starts (`crates/hd_check/DESIGN.md` (trait solver) §3.2).
    fn header_check(&self, fi: usize) {
        let fid = self.table.units[fi].id;
        // The digest is `None` while a unit of the closure has no interface.
        let (Some(own), Some(digest)) = (self.iface_of(fid), self.digest(fid)) else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        let unit = &self.table.units[fi];
        // A tuple template's member steps come from its body, which no
        // interface carries (`crates/hd_check/DESIGN.md` (trait solver) §3.9): its source is a
        // dependency of the findings, as it is of a module's check.
        let Some(templates) = self.tuple_template_sources(fid) else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        let Some(language_key) = self.language_key() else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        // What the unit reads of its closure's interfaces, as a module
        // check reads it ([`Self::check_reads`]): a signature edit two
        // uses away stops at the unchanged interface between (#2986).
        let Some(reads) = self.check_reads(fid) else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        let reach: Vec<(&str, Hash128)> = std::iter::once(("$reads", reads))
            .chain(std::iter::once(("$language", language_key)))
            .chain(templates.iter().map(|(p, h)| (p.as_str(), *h)))
            .collect();
        // A test's fuel budget for the root package ([`Packages::body_fuel`])
        // bounds each item's goals too, so it is part of the key.
        let test_fuel = self.body_fuel.filter(|_| unit.package == 0);
        let fuel = test_fuel.unwrap_or(hd_base::Fuel::BODY_DEFAULT);
        // The unit's own impls of private types are in its findings.
        // Its uses' diagnostics read its own uses, which a body-only use
        // edit changes and no interface hash sees (`reads_key`), and the
        // private names of the units they reach.
        let identity = self.reads_key(fi);
        let own_hash = {
            let mut k = hd_base::StableHasher::new("hdr-own");
            k.hash(own.deep_hash);
            k.hash(own.heads_hash);
            k.hash(identity);
            k.hash(digest.names);
            if let Some(fuel) = test_fuel {
                k.u64(fuel);
            }
            k.finish()
        };
        let key = hdr_key(
            self.toolchain,
            self.package_key_of(unit.package),
            &unit.path,
            own_hash,
            &reach,
        );
        // A unit with a module that does not parse is checked every
        // run and never stored (`unit_iface`, #310).
        let parses = self.unit_parses(fi);
        // A different root or test role can have no disk row yet. Replay
        // only under the full header key, with the current item's anchors.
        if parses
            && let Some(kept) = self.reused.and_then(|r| r.get(&identity))
            && Arc::ptr_eq(&own, &kept.iface)
            && let Some((saved, sections)) = &kept.header
            && *saved == key
            && self.header_hit(fi, &own, sections)
        {
            self.rows.record_header(fi, key, sections);
            return;
        }
        if parses
            && let Some(sections) = self.rows.header(&self.table, fi, key)
            && self.header_hit(fi, &own, &sections)
        {
            self.leave_header(identity, key, &sections);
            return;
        }
        self.computed(Stage::HeaderCheck);
        let Some(context) = self.check_view([fid]).filter(|c| !c.metadata.missing) else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        let names = self.names();
        // The uses' diagnostics (#248), reported whatever stage B finds:
        // the interface build's when it ran this run, else built here.
        let found = lock(&self.use_found[fi]).take();
        let found_uses =
            match found.map_or_else(|| self.unit_use_diags(fi, unit_stage::UnitGoal::Uses), Ok) {
                Ok(found) => found,
                Err(e) => {
                    self.stage::<()>(Stage::HeaderCheck, Err(e));
                    return;
                }
            };
        let uses = encode_iface_diags(&self.anchored_diags(fi, &found_uses));
        lock(&self.diags).append(&found_uses);
        let lookup = Lookup::new(
            &[],
            &context,
            &self.iface_index,
            hd_resolve::iface::ImportHints::Lazy(self),
        );
        let (universe, extra) = self.context_universe(&context);
        let arity = |d: DefId| lookup.item(d).map_or(0, |i| i.generics.len());
        let impls = ImplView {
            paths: &self.paths,
            owners: self.owners(),
            own: None,
            units: &context,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: hd_types::lookup::Unseen::default(),
            plans: Some(self),
        };
        let session = match unit.modules.as_slice() {
            [m] => self.session_nodes(m.idx()),
            _ => Vec::new(),
        };
        let cx = hd_check::header::HeaderCx {
            names,
            lookup: &lookup,
            impls: &impls,
            global: &self.memo,
            solver: &TableSolver,
            session: &session,
            fuel,
        };
        let r = hd_check::header::stage_b(&cx, &own.items);
        let Some(findings) = self.stage(Stage::HeaderCheck, r) else {
            return;
        };
        // Indexed as `header_hit` decodes them: by the interface's items.
        let index: HashMap<DefId, usize> = own
            .items
            .defs()
            .iter()
            .enumerate()
            .map(|(i, d)| (*d, i))
            .collect();
        let bytes = encode_header_findings(&findings, &index);
        if parses {
            self.rows.record_header(fi, key, &[&bytes, &uses]);
            self.leave_header(identity, key, &[&bytes, &uses]);
        }
        self.keep_input(
            unit.modules[0].idx(),
            |e| &mut e.header,
            || vec![bytes, uses],
        );
        self.emit_findings(&findings);
    }

    /// Only the first run fills the snapshot. Copy the two validated
    /// sections once, without pinning their entire source-set record.
    fn leave_header(&self, identity: Hash128, key: Hash128, sections: &[impl AsRef<[u8]>]) {
        if let Some(left) = &self.reusing
            && let Some(kept) = lock(left).get_mut(&identity)
            && let [found, uses] = sections
        {
            kept.header = Some((key, [found.as_ref().to_vec(), uses.as_ref().to_vec()]));
        }
    }

    /// Replays unit `fi`'s stored header findings, the sections of its
    /// `graph` entry or of its row. Whether they decoded.
    fn header_hit(&self, fi: usize, own: &UnitIface, sections: &[impl AsRef<[u8]>]) -> bool {
        let (Some(found), Some(uses)) = (
            sections
                .first()
                .and_then(|b| decode_header_findings(b.as_ref(), &own.items)),
            sections.get(1).and_then(|b| decode_iface_diags(b.as_ref())),
        ) else {
            return false;
        };
        self.report_lock().ok(Stage::HeaderCheck);
        self.emit_iface_diags(fi, &uses);
        self.emit_findings(&found);
        self.keep_input(
            self.table.units[fi].modules[0].idx(),
            |e| &mut e.header,
            || {
                sections
                    .iter()
                    .map(|section| section.as_ref().to_vec())
                    .collect()
            },
        );
        true
    }

    fn emit_findings(&self, findings: &[hd_check::header::Finding]) {
        let findings: Vec<_> = (findings.iter())
            .filter(|f| !self.judges_item(f.item))
            .collect();
        let mut d = lock(&self.diags);
        for f in findings {
            emit_finding(
                &mut d,
                f,
                |slot| self.item_span(f.item, slot),
                |def| self.visibility_span(def),
            );
        }
    }

    /// The init summaries `InitOrder(F)` reads: one list per module cycle
    /// of unit `fi` whose statements sit in several modules, and their
    /// part key, `init_key` over the summaries. `None` until every module
    /// of a cycle is checked.
    fn init_inputs(&self, fi: usize) -> Option<InitInputs<'_>> {
        let unit = &self.table.units[fi];
        let mut cycles: Vec<Vec<(usize, &[u8])>> = Vec::new();
        for cycle in self.unit_cycles(fi) {
            let mut sums = Vec::new();
            for m in cycle {
                let Some(Some(c)) = self.check[m].get() else {
                    return None;
                };
                // A module with errors stops the build before collection.
                if c.has_errors {
                    sums.clear();
                    break;
                }
                sums.push((m, &*c.summary));
            }
            if !sums.is_empty() {
                cycles.push(sums);
            }
        }
        let summaries: Vec<(&str, Hash128)> = cycles
            .iter()
            .flatten()
            .map(|(m, b)| {
                let mut k = hd_base::StableHasher::new("init-summary");
                k.bytes(b);
                (self.table.modules[*m].path.as_str(), k.finish())
            })
            .collect();
        let key = init_key(self.toolchain, &unit.path, &summaries);
        Some((cycles, key))
    }

    /// `InitOrder(F)` (§4.13.10; spec 10 "Order Inside A Cycle"): the
    /// statement order of each module cycle of the unit whose statements
    /// sit in several modules, from the modules' init summaries, or
    /// `top-level-read-before-initialization` where the statements wait on
    /// each other (`module.init.cycle.stuck`). The order is a part of the
    /// package's `graph` entry (`crates/hd_cache/DESIGN.md`, "Graph parts").
    fn init_order(&self, fi: usize) {
        let part = self.init_order_part(fi);
        self.part_done(1 + self.graph_slot(fi), part);
    }

    /// [`Self::init_order`]'s runs as the part's bytes; `None` when it is
    /// blocked or reports a cycle, which every run reports again.
    fn init_order_part(&self, fi: usize) -> Option<Vec<u8>> {
        let names = self.names();
        let Some((cycles, _)) = self.init_inputs(fi) else {
            self.blocked(Stage::InitOrder);
            return None;
        };
        self.computed(Stage::InitOrder);
        let mut out = Vec::new();
        let mut stuck = false;
        for cycle in &cycles {
            if selfhost::checks() {
                match self.cycle_runs(cycle) {
                    Ok(runs) => out.push(runs),
                    Err(true) => stuck = true,
                    Err(false) => return None,
                }
                continue;
            }
            let mut sums = Vec::new();
            for (m, b) in cycle {
                let Some(sum) = decode_summary(b, &names, &self.lines(*m)) else {
                    self.stage::<()>(
                        Stage::InitOrder,
                        Err(NotImplemented::bug(
                            Stage::InitOrder,
                            "a module's init summary did not decode",
                        )),
                    );
                    return None;
                };
                sums.push(sum);
            }
            let refs: Vec<&hd_check::init::InitSummary> = sums.iter().collect();
            match hd_check::stages::cycle_order(&refs) {
                hd_check::stages::CycleOrder::Steps(steps) => {
                    let runs = hd_check::stages::runs(&steps)
                        .into_iter()
                        .map(|(i, r)| {
                            let stmts = &sums[i].stmts;
                            let lo = if r.start == 0 {
                                0
                            } else {
                                stmts[r.start].first_inst
                            };
                            let hi = stmts.get(r.end).map_or(u32::MAX, |s| s.first_inst);
                            InitRun {
                                module: self.table.modules[cycle[i].0].path.clone(),
                                start: u32_of(r.start),
                                end: u32_of(r.end),
                                insts: lo..hi,
                            }
                        })
                        .collect();
                    out.push(runs);
                }
                hd_check::stages::CycleOrder::Stuck {
                    at: (i, k),
                    waits_on,
                } => {
                    stuck = true;
                    let st = &sums[i].stmts[k];
                    let late = names
                        .paths
                        .segment(hd_base::PathId::from_raw(waits_on.raw()))
                        .to_owned();
                    let msg = format!(
                        "this statement reads `{late}` before its initialization: the statements of its module cycle wait on each other"
                    );
                    let span = Span {
                        file: self.table.modules[cycle[i].0].file,
                        lo: st.lo,
                        hi: st.hi,
                    };
                    lock(&self.diags).error(Code::TopLevelReadBeforeInitialization, span, &msg);
                }
            }
        }
        let bytes = if out.is_empty() {
            Vec::new()
        } else {
            encode_runs(&out)
        };
        let _ = self.init_runs[fi].set(out);
        self.report_lock().ok(Stage::InitOrder);
        // An initialization cycle is reported again by every run.
        (!stuck).then_some(bytes)
    }

    /// The modules module `m` depends on, by index, itself left out: the
    /// module graph's dependency edges, which order initialization
    /// (`module.init.use-graph`).
    fn use_edges(&self, m: usize) -> Vec<usize> {
        self.graph.deps[m].iter().map(|d| d.idx()).collect()
    }

    /// The module cycles of unit `fi` of several modules, any of which has
    /// statements, each in module identity order (`module.init.cycle`): a
    /// statement may read its own module's binding through another
    /// module's function (`module.init.cycle.dependency`). A cycle never
    /// leaves its unit (`module.init.use-graph`), and only a checked
    /// module's summary counts its statements.
    fn unit_cycles(&self, fi: usize) -> Vec<Vec<usize>> {
        let unit = UnitId::from_raw(u32_of(fi));
        let mods = &self.table.units[fi].modules;
        if mods.len() < 2 {
            return Vec::new();
        }
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); self.table.modules.len()];
        for m in mods {
            edges[m.idx()] = self
                .use_edges(m.idx())
                .into_iter()
                .filter(|w| self.table.modules[*w].unit == unit)
                .collect();
        }
        let starts: Vec<usize> = mods.iter().map(|m| m.idx()).collect();
        let (groups, _) = strongly_connected(&edges, &starts);
        let initializes = |m: usize| match self.check[m].get() {
            Some(Some(c)) => summary_statements(&c.summary) > 0,
            _ => false,
        };
        groups
            .into_iter()
            .filter(|g| g.len() > 1 && g.iter().any(|m| initializes(*m)))
            .map(|mut g| {
                g.sort_stable_by(|a, b| {
                    self.table.modules[*a]
                        .path
                        .cmp(&self.table.modules[*b].path)
                });
                g
            })
            .collect()
    }

    /// Counts a `graph` part this run computed instead of reading.
    fn computed(&self, s: Stage) {
        *lock(&self.counters)
            .parts_computed
            .entry(s.name())
            .or_default() += 1;
    }

    /// The interfaces `Coherence` reads, every unit the run builds (a
    /// REPL input's program is its closure, [`Run::builds`]), and their
    /// part key; `None` while one is not built. The key is coarser than
    /// the per-trait `coh_key`s, which only `Coherence` computes: it
    /// decides whether `Coherence` runs, and that run checks again only
    /// the traits whose `coh_key` changed (`crates/hd_cache/DESIGN.md`,
    /// "Coherence runs per changed trait").
    fn coherence_inputs(&self) -> Option<(Vec<Arc<UnitIface>>, Hash128)> {
        // A failed REPL input adds no implementation to the session
        // (`cli.repl.panic.declarations`): a later one may repeat it.
        let repl = self.repl_inputs();
        let failed = |f: &UnitId| {
            repl.sorted.iter().any(|&(n, m)| {
                self.table.modules[m].unit == *f && !repl.visible.iter().any(|(v, _)| *v == n)
            })
        };
        let built: Vec<UnitId> = (0..self.table.units.len())
            .map(|f| UnitId::from_raw(u32_of(f)))
            .filter(|f| self.builds(*f) && !failed(f))
            .collect();
        let mut all = Vec::new();
        for &f in &built {
            all.push(self.iface_of(f)?);
        }
        let mut k = hd_base::StableHasher::new("coh");
        k.hash(self.toolchain);
        for (f, i) in built.iter().zip(&all) {
            k.str(&self.table.units[f.idx()].path);
            k.hash(i.deep_hash);
            k.hash(i.heads_hash);
        }
        Some((all, k.finish()))
    }

    /// `Coherence`: the overlap check (§4.12.3) over the impl heads of
    /// every interface of the program graph, std's included, per trait:
    /// a trait whose `coh_key` the package's coherence rows hold reads its
    /// findings there. The findings are a part of the package's `graph`
    /// entry.
    #[inline(never)]
    fn coherence(&self) {
        let part = self.coherence_part();
        self.part_done(0, part);
    }

    /// [`Self::coherence`]'s findings as the part's bytes; `None` when it
    /// is blocked or its findings cannot be cached.
    fn coherence_part(&self) -> Option<Vec<u8>> {
        let Some((all, _)) = self.coherence_inputs() else {
            self.blocked(Stage::Coherence);
            return None;
        };
        self.computed(Stage::Coherence);
        let names = self.names();
        let u = hd_resolve::Universe::new(names, all.iter().flat_map(|i| i.items.impls()));
        // A REPL session is one module whose content runs `src/lib.hd`
        // first, then the inputs by number (`cli.repl.redefine.impl`), so
        // input 10 sorts after input 9.
        let inputs: HashMap<&str, u32> = self
            .repl_inputs()
            .sorted
            .iter()
            .map(|&(n, k)| (self.table.modules[k].path.as_str(), n))
            .collect();
        // The interfaces that carry each impl, in unit order, so a key
        // reads those instead of every interface of the program.
        let mut holders: HashMap<DefId, Vec<&UnitIface>> = HashMap::default();
        for i in &all {
            for it in &i.items {
                if matches!(it.data, ItemData::Impl { .. }) {
                    holders.entry(it.def).or_default().push(i);
                }
            }
        }
        let carrying = |d: DefId| -> Vec<&UnitIface> {
            holders
                .get(&d)
                .cloned()
                .unwrap_or_else(|| all.iter().map(AsRef::as_ref).collect())
        };
        // Content order (§4.12.3): the later impl is the one reported. What
        // `@error` generates ranks first, so a hand-written impl beside it
        // is the one reported (spec 14 `annot.error.hand-written`); a
        // `@derive` ranks after written impls, a derivation block after both.
        let order = |d: DefId| {
            let carriers = carrying(d);
            let rank = carriers
                .iter()
                .find_map(|i| i.item(d))
                .map_or(1, |it| match &it.data {
                    ItemData::Impl {
                        kind: hd_resolve::ImplKind::Error,
                        ..
                    } => 0,
                    ItemData::Impl {
                        kind: hd_resolve::ImplKind::Derived,
                        ..
                    } => 2,
                    ItemData::Impl {
                        kind: hd_resolve::ImplKind::Derivation,
                        ..
                    } => 3,
                    _ => 1,
                });
            let at = carriers
                .iter()
                .find_map(|i| i.spans.get(&(d, 0)))
                .map_or((0, 0, 0), |(_, a)| (a.decl, a.member, a.tok));
            let mut module = self.item_module_text(d).into_owned();
            if let Some(n) = inputs.get(module.as_str())
                && let Some(stem) = module.strip_suffix(&n.to_string())
            {
                module = format!("{stem}{n:010}");
            }
            // std first: its impls are the earlier ones.
            let package = u8::from(!module.starts_with("std."));
            format!(
                "{package}{rank}\0{module}\0{:010}{:010}{:010}\0{}",
                at.0,
                at.1,
                at.2,
                names.path(d)
            )
        };
        // Per trait, `coh_key` over the head hashes of its impls; a trait
        // whose key the package's coherence rows hold reads its findings
        // there (`crates/hd_cache/DESIGN.md`, "Coherence runs per changed
        // trait"). The head hashes come per unit, read from the rows
        // while the unit's impl records and their ranks are unchanged.
        let (old, _owed) = self.coherence_rows();
        let old_units: HashMap<Hash128, &CohUnit> =
            old.units.iter().rev().map(|r| (r.key, r)).collect();
        let old_traits: HashMap<Hash128, &CohRow> =
            old.traits.iter().rev().map(|r| (r.key, r)).collect();
        let trait_of: HashMap<Hash128, DefId> =
            u.impls.keys().map(|t| (names.path_hash(*t), *t)).collect();
        let mut parts: HashMap<DefId, Vec<Hash128>> = HashMap::default();
        let (mut units, mut hashed) = (Vec::new(), 0_usize);
        let mut cacheable = true;
        for iface in &all {
            let impls: Vec<&Item> = iface
                .items
                .impls()
                .filter(|it| {
                    matches!(it.data, ItemData::Impl { trait_, kind, .. }
                        if trait_ != DefId::NONE && kind.is_impl())
                })
                .collect();
            if impls.is_empty() {
                continue;
            }
            let key = coherence_unit_key(iface, &impls, &holders, &inputs, &order);
            let row = if let Some(r) = old_units.get(&key) {
                (*r).clone()
            } else {
                hashed += 1;
                let Some(row) = coherence_unit(&u, iface, &impls, key, &order) else {
                    cacheable = false;
                    break;
                };
                row
            };
            for (t, h) in &row.parts {
                if let Some(t) = trait_of.get(t) {
                    parts.entry(*t).or_default().push(*h);
                }
            }
            units.push(row);
        }
        let part_of = |t: DefId| Some(parts.get(&t).cloned().unwrap_or_default());
        let (mut found, mut rows, mut ran) = (Vec::new(), Vec::new(), Vec::new());
        let mut tried = 0;
        for tr in u.traits() {
            let key = if cacheable {
                u.coh_key(tr, &part_of)
            } else {
                None
            };
            // The key holds each impl's stable path, so a stored path names
            // the same impl of `tr`.
            let reused = key.and_then(|k| old_traits.get(&k)).and_then(|row| {
                if row.found.is_empty() {
                    return Some(Vec::new());
                }
                let by_path: HashMap<_, _> = u.impls[&tr]
                    .iter()
                    .map(|i| (names.path(i.def), i.def))
                    .collect();
                row.found
                    .iter()
                    .map(|(path, other, msg)| {
                        Some((*by_path.get(path)?, *by_path.get(other)?, msg.clone()))
                    })
                    .collect::<Option<Vec<_>>>()
            });
            let part: Vec<(DefId, DefId, String)> = if let Some(part) = reused {
                part
            } else {
                let (overlaps, n) = u.trait_overlaps(tr, &order);
                tried += n;
                ran.push(names.path(tr));
                overlaps
                    .into_iter()
                    .map(|(a, b, witness)| {
                        let trait_name = names.display_name(tr);
                        let msg = format!(
                            "conflicting `{trait_name}` implementations for {witness}; remove one implementation"
                        );
                        (b, a, msg)
                    })
                    .collect()
            };
            if let Some(key) = key {
                rows.push(CohRow {
                    key,
                    trait_: names.path(tr),
                    found: part
                        .iter()
                        .map(|(b, a, msg)| (names.path(*b), names.path(*a), msg.clone()))
                        .collect(),
                });
            }
            found.extend(part);
        }
        if cacheable && (hashed > 0 || !ran.is_empty()) {
            let rows = CohRows {
                traits: keep_previous(rows, &old.traits, |r| (&r.trait_, r.key)),
                units: keep_previous(units, &old.units, |r| (&r.unit, r.key)),
            };
            self.put(
                EntryKind::Graph,
                self.coherence_rows_key(),
                &[&encode_coh_rows(&rows)],
            );
        }
        {
            let mut c = lock(&self.counters);
            c.overlap_pairs += tried;
        }
        self.report_lock().ok(Stage::Coherence);
        let bytes = if found.is_empty() {
            Some(Vec::new())
        } else {
            encode_overlaps(&found, &all)
        };
        self.say_overlaps(&found);
        bytes
    }

    /// Reports the overlaps `found`: the implementation at fault, the one it
    /// conflicts with, and the message.
    fn say_overlaps(&self, found: &[(DefId, DefId, String)]) {
        let found: Vec<_> = (found.iter())
            .filter(|(item, ..)| !self.judges_item(*item))
            .collect();
        let mut d = lock(&self.diags);
        for (item, other, msg) in found {
            d.error(Code::OverlappingImpl, self.item_span(*item, 0), msg);
            d.add_label(self.item_span(*other, 0), "conflicting implementation");
        }
    }

    /// The key of the package's coherence rows: one `graph` entry per
    /// package, rewritten when `Coherence` hashes a unit or checks a
    /// trait.
    fn coherence_rows_key(&self) -> Hash128 {
        let mut k = hd_base::StableHasher::new("coh-rows");
        k.hash(self.toolchain);
        k.hash(self.package_key);
        k.finish()
    }

    /// The package's coherence rows, newest first; empty when there are
    /// none, with the miss's guard: `Coherence` rewrites the rows only
    /// when it hashed a unit or checked a trait.
    fn coherence_rows(&self) -> (CohRows, Option<Owed<'_>>) {
        match self.lookup_owed(EntryKind::Graph, self.coherence_rows_key()) {
            Ok(s) => (
                s.first()
                    .and_then(|b| decode_coh_rows(b))
                    .unwrap_or_default(),
                None,
            ),
            Err(owed) => (CohRows::default(), Some(owed)),
        }
    }

    /// The slot of unit `fi`'s init order among the graph parts after
    /// coherence's.
    fn graph_slot(&self, fi: usize) -> usize {
        self.graph_parts
            .get()
            .and_then(|g| g.units.iter().position(|f| *f == fi))
            .unwrap_or(usize::MAX - 1)
    }

    /// Records graph part `slot`'s bytes; the last part to finish writes
    /// the package's `graph` entry, unless a part has none.
    fn part_done(&self, slot: usize, part: Option<Vec<u8>>) {
        let Some(g) = self.graph_parts.get() else {
            return;
        };
        if let Some(s) = g.slots.get(slot) {
            let _ = s.set(part);
        }
        if g.left.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) != 1 {
            return;
        }
        let _owed = g
            .claimed
            .swap(false, std::sync::atomic::Ordering::AcqRel)
            .then(|| Owed {
                store: self.host.store,
                kind: EntryKind::Graph,
                key: g.key,
            });
        let Some(parts) = g
            .slots
            .iter()
            .map(|s| s.get().cloned().flatten())
            .collect::<Option<Vec<Vec<u8>>>>()
        else {
            return;
        };
        let sections = encode_graph(&parts);
        let sections: Vec<&[u8]> = sections.iter().map(Vec::as_slice).collect();
        self.put(EntryKind::Graph, g.key, &sections);
    }

    /// The package's `graph` entry (`crates/hd_cache/DESIGN.md`, "Graph
    /// parts"), keyed by its parts' keys: coherence's, then each built
    /// unit's init order's. On a hit, applies every part and returns
    /// `true`; on a miss, starts the entry the part tasks fill.
    fn graph_hit(&self, units: &[usize]) -> bool {
        let Some((all, coh)) = self.coherence_inputs() else {
            return false;
        };
        let mut keys = vec![coh];
        for &f in units {
            let Some((_, k)) = self.init_inputs(f) else {
                return false;
            };
            keys.push(k);
        }
        let mut k = hd_base::StableHasher::new("graph");
        k.hash(self.toolchain);
        k.u32(u32_of(keys.len()));
        for x in &keys {
            k.hash(*x);
        }
        let key = k.finish();
        let mut owed = None;
        let hit = self
            .lookup_owed(EntryKind::Graph, key)
            .map_err(|o| owed = Some(o))
            .ok()
            .and_then(|s| {
                let parts = decode_graph(&s, keys.len())?;
                let found = if parts[0].is_empty() {
                    Vec::new()
                } else {
                    decode_overlaps(&parts[0], &all)?
                };
                let runs = parts[1..]
                    .iter()
                    .map(|b| {
                        if b.is_empty() {
                            Some(Vec::new())
                        } else {
                            decode_runs(b)
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((found, runs))
            });
        let Some((found, runs)) = hit else {
            let _ = self.graph_parts.set(GraphParts {
                key,
                units: units.to_vec(),
                slots: (0..keys.len()).map(|_| OnceLock::new()).collect(),
                left: std::sync::atomic::AtomicUsize::new(keys.len()),
                claimed: std::sync::atomic::AtomicBool::new(owed.map(std::mem::forget).is_some()),
            });
            return false;
        };
        self.report_lock().ok(Stage::Coherence);
        self.say_overlaps(&found);
        for (&f, r) in units.iter().zip(runs) {
            let _ = self.init_runs[f].set(r);
            self.report_lock().ok(Stage::InitOrder);
        }
        true
    }

    /// The overlap check (`trait.overlap.definition`,
    /// `trait.overlap.error`) for the impls of module `m`'s `tests:` block,
    /// which are module items in the test role (`names.tests.module-items`)
    /// but in no unit interface, so [`Self::coherence`] never sees them.
    /// Each is checked against the impls of `ifaces`, the test role's
    /// closure (`test_closure(m)`), and the block's other impls. The
    /// findings go into the module's test-role `check` entry, whose key
    /// holds those interfaces; the library role never runs this.
    fn test_overlaps(
        &self,
        m: usize,
        ifaces: &hd_resolve::iface::Interfaces<'_>,
        (items, anchors): (&[Item], &hd_resolve::anchor::Anchors),
        src: &Src<'_>,
        diags: &mut DiagBuf,
    ) {
        let Some(own) = self.iface_of(self.table.modules[m].unit) else {
            return;
        };
        let test_impls: Vec<&Item> = items
            .iter()
            .filter(|i| matches!(i.data, ItemData::Impl { .. }) && own.item(i.def).is_none())
            .collect();
        if test_impls.is_empty() {
            return;
        }
        let test_only: HashSet<DefId> = test_impls.iter().map(|i| i.def).collect();
        let names = self.names();
        let u = hd_resolve::Universe::new(
            names,
            ifaces
                .iter()
                .flat_map(|i| i.items.iter())
                .chain(test_impls.iter().copied()),
        );
        let mut by_def = HashMap::default();
        for &(def, slot, anchor) in anchors {
            if slot == 0 {
                by_def.entry(def).or_insert(anchor);
            }
        }
        let anchor = |d: DefId| by_def.get(&d).copied();
        let positions = hd_resolve::anchor::SpanIndex::new(src);
        // Content order: the block's impls come after every impl the test
        // code sees, in source order, so the later impl reported is the
        // block's.
        let order = |d: DefId| {
            let at = anchor(d).map_or((0, 0, 0), |a| (a.decl, a.member, a.tok));
            format!(
                "{}\0{:010}{:010}{:010}\0{}",
                u8::from(test_only.contains(&d)),
                at.0,
                at.1,
                at.2,
                names.path(d)
            )
        };
        let fallback = Span {
            file: src.file,
            lo: 0,
            hi: 0,
        };
        for tr in u.traits() {
            for (a, b, witness) in u.trait_overlaps(tr, &order).0 {
                if !test_only.contains(&b) {
                    continue;
                }
                let span = anchor(b)
                    .and_then(|at| positions.resolve(src, &at))
                    .unwrap_or(fallback);
                let trait_name = names.display_name(tr);
                let msg = format!(
                    "conflicting `{trait_name}` implementations for {witness}; remove one implementation"
                );
                diags.error(Code::OverlappingImpl, span, &msg);
                let other = anchor(a)
                    .and_then(|at| positions.resolve(src, &at))
                    .unwrap_or_else(|| self.item_span(a, 0));
                diags.add_label(other, "conflicting implementation");
            }
        }
    }

    /// The fuel of each body of module `m`: the test's budget for the
    /// root package ([`Packages::body_fuel`]), else `Fuel::BODY_DEFAULT`.
    fn fuel_of(&self, m: usize) -> u64 {
        self.body_fuel
            .filter(|_| self.table.modules[m].package == 0)
            .unwrap_or(hd_base::Fuel::BODY_DEFAULT)
    }

    fn check_key(&self, m: usize) -> Option<Hash128> {
        let module = &self.table.modules[m];
        let templates = self.template_sources(m)?;
        // The units the check reads directly, each with what a check reads
        // of its closure: O(those units), not O(their closures).
        let mut units = self.module_units(m);
        units.sort_stable_by_key(|u| u.raw());
        units.dedup();
        let mut closure = Vec::new();
        for c in units {
            closure.push((
                self.table.units[c.idx()].path.as_str(),
                self.check_reads(c)?,
            ));
        }
        closure.push(("$language", self.language_key()?));
        closure.extend(templates.iter().map(|(p, h)| (p.as_str(), *h)));
        // A REPL input sees `src/lib.hd`'s private declarations, which no
        // interface carries (`cli.repl.package.lib`).
        if let Some(lib) = self.session_lib(m) {
            closure.push(("$lib", self.skim_of(lib).file.token_hash));
        }
        // Nor does one carry an earlier input's bindings, whose types come
        // from its statements (`cli.repl.declarations.bindings`).
        for &(_, k) in self.earlier_inputs(m) {
            closure.push(("$input", self.skim_of(k).file.token_hash));
        }
        // A dependency's module is checked against the root's profile, so its
        // key holds that and its own package.
        let package = if module.package == 0 {
            self.check_package
        } else {
            let mut k = hd_base::StableHasher::new("pkg-dep");
            k.hash(self.root_settings);
            k.hash(self.package_key_of(module.package));
            k.finish()
        };
        // An entry module's check holds its entry-point findings, and a
        // module's check holds whether its top level ran as entry
        // behavior, which the goal decides.
        // Outside test files the only extra input in the test role is
        // the module's tests block. Without one, either command can use
        // the other's Check entry. Entry behavior stays keyed separately.
        let mut role = if module.role == Role::Test || self.skim_of(m).file.has_tests_block {
            self.role(m)
        } else {
            ROLE
        }
        .to_owned();
        if matches!(self.goal, Goal::Fixture { .. }) {
            role.push_str("+fixture");
        }
        if self.entry_module(m) {
            role.push_str("+entry");
        }
        if self.runs_entry_behavior(m) {
            role.push_str("+entry-behavior");
        }
        if let Some(fuel) = self.body_fuel.filter(|_| module.package == 0) {
            role.push_str("+fuel=");
            role.push_str(&fuel.to_string());
        }
        // Keep fixed-callee summaries and invalidate serialized main and
        // derivation advice. Ephemeral lint facts remain off-band.
        let mut key = hd_base::StableHasher::new("check-main-derivation-facts-v1");
        // CI must not reuse an unchecked result from an ordinary compiler run.
        key.u8(u8::from(self.verify_tir));
        // A body path may name a module another module's text publishes.
        self.hash_publication(m, &mut key);
        if let Some(read) = self
            .host_reads
            .boundaries
            .get(&ModuleId::from_raw(u32_of(m)))
        {
            key.str("boundary");
            key.hash(*read);
        }
        if self.entry_module(m)
            && module.role != Role::Test
            && let Some(read) = self.host_reads.entry
        {
            key.str("entry");
            key.hash(read);
        }
        key.hash(check_key(
            self.toolchain,
            package,
            &module.path,
            &role,
            self.skim_of(m).file.token_hash,
            &closure,
        ));
        Some(key.finish())
    }

    /// What a check of a module of unit `c` reads of the units' interfaces
    /// (#2986), in two parts. The named part is [`Run::named_reads`] of
    /// `c` and of each unit it uses: whatever its modules can name. A
    /// namespace root gives its closure's whole digest instead, since a
    /// qualified path through it reaches every library module of its
    /// package. The unnamed part is the closure's [`Digest::visible`]: the
    /// types, traits and impls that method lookup, the solver, the
    /// trait-`use` hint, and a named signature's types read from any unit.
    /// A free function's signature edit in a unit that `c` does not use
    /// changes neither part, so the check is reused: early cutoff at the
    /// unchanged interface of the unit between, as rustc's red-green
    /// marking stops at a re-run query whose fingerprint is unchanged.
    /// Cost: O(uses(c)) once per unit, over the digests.
    fn check_reads(&self, c: UnitId) -> Option<Hash128> {
        *self.check_reads[c.idx()].get_or_init(|| {
            // Once the digest is set, every interface of the closure is.
            let digest = self.digest(c)?;
            let uses = &self.graph.uses[c.idx()];
            lock(&self.counters).key_steps += 1 + uses.len();
            let mut k = hd_base::StableHasher::new("check-reads");
            k.hash(self.named_reads(c)?);
            k.hash(digest.visible);
            for &v in uses.iter().filter(|v| **v != c) {
                k.str(&self.table.units[v.idx()].path);
                if self.graph.namespaces.get(v.idx()).copied().unwrap_or(false) {
                    k.hash(self.digest(v)?.deep);
                } else {
                    k.hash(self.named_reads(v)?);
                }
            }
            Some(k.finish())
        })
    }

    /// What a check reads of unit `u`'s interface by naming it (#2986):
    /// its `api_hash`, and the `deep_hash` of each unit whose function or
    /// binding it names ([`UnitIface::value_units`]). The types and traits
    /// it names are in the reader's [`Digest::visible`], since the unit
    /// that declares one is in the reader's closure. This is `deep_hash`
    /// with each type-only mention left to that part: GHC's per-entity
    /// fingerprints, where a user of `b` that reads `a.Item` through `b`
    /// is not rebuilt when `a.shape` changes. Cost: O(u's value units),
    /// once per unit.
    fn named_reads(&self, u: UnitId) -> Option<Hash128> {
        *self.named_reads[u.idx()].get_or_init(|| {
            let iface = self.iface_of(u)?;
            lock(&self.counters).key_steps += 1 + iface.value_units.len();
            let mut k = hd_base::StableHasher::new("named-reads");
            k.hash(iface.api_hash);
            for path in &iface.value_units {
                k.str(path);
                k.hash(self.iface_of(self.table.unit_at(path)?)?.deep_hash);
            }
            Some(k.finish())
        })
    }

    /// The template text hashes of the template modules a module's
    /// opt-ins may instantiate. An opt-in checks its template's body, which
    /// no interface carries yet (spec 14 `annot.limit.interfaces`), so an
    /// edit to that body, or to a header or inferred signature it reads,
    /// must reach the key of every module that opts in to it. A module opts
    /// in to a derivation template only when its text names `derive` or
    /// `Structure` and a name its trait goes by. Any module may use a
    /// tuple template, whose member steps come from its body
    /// (`crates/hd_check/DESIGN.md` (trait solver) §3.9). std's sources
    /// are in the toolchain key already.
    fn template_sources(&self, m: usize) -> Option<Vec<(String, Hash128)>> {
        // The text is read only for a module that may opt in and a
        // closure with a user template to opt in to.
        let opts_in = self.skim_of(m).file.derives;
        // The closure is walked only to find a trait's `pub use` names,
        // for a module that opts in to a derivation template.
        let closure = std::cell::OnceCell::new();
        self.template_hashes(&self.module_units(m), &|trait_| {
            opts_in
                && self.names_trait(
                    closure.get_or_init(|| {
                        self.contexts
                            .closure(&self.graph, self.module_units(m))
                            .union(self.language_context())
                    }),
                    &self.texts[m],
                    trait_,
                )
        })
    }

    /// Whether `text` holds a name the trait `trait_` goes by in
    /// `closure`: its declared name, or the name of a `pub use` of it.
    fn names_trait(&self, closure: &contexts::UnitSet, text: &str, trait_: DefId) -> bool {
        let names = self.names();
        text.contains(names.display_name(trait_))
            || closure
                .iter()
                .filter_map(|c| self.iface_of(UnitId::from_raw(c)))
                .any(|i| {
                    i.exports
                        .iter()
                        .any(|e| e.def == trait_ && text.contains(names.text(e.name)))
                })
    }

    /// The template text hashes of the user tuple-template modules in
    /// `closure(unit)`: what `HeaderCheck(unit)` reads through a
    /// template's member steps, which come from its body and from nothing
    /// an interface carries (`crates/hd_check/DESIGN.md` (trait solver) §3.9). The walkers' bounds
    /// are in the interfaces of the key's reach already, so the template
    /// modules' text is all that is missing. std's templates are in the
    /// toolchain key.
    fn tuple_template_sources(&self, unit: UnitId) -> Option<Vec<(String, Hash128)>> {
        self.template_hashes(&[unit], &|_| false)
    }

    /// The template text hashes (`HeaderSkeleton::template_text_hash`) of
    /// the user template modules in the closures of `units`, from their
    /// digests: every module with a tuple
    /// template, and every module with a derivation template whose trait
    /// `wanted` takes. A body edit outside the template and outside every
    /// function whose signature it infers keeps the hash.
    fn template_hashes(
        &self,
        units: &[UnitId],
        wanted: &dyn Fn(DefId) -> bool,
    ) -> Option<Vec<(String, Hash128)>> {
        let mut out = std::collections::BTreeMap::new();
        for &c in units {
            let digest = self.digest(c)?;
            for (p, trait_) in digest.templates.iter() {
                if trait_.is_some_and(|t| !wanted(t)) {
                    continue;
                }
                if let Some(tm) = self.table.module(p) {
                    out.insert(
                        format!("template {p}"),
                        self.skim_of(tm.idx()).file.template_text_hash,
                    );
                }
            }
        }
        Some(out.into_iter().collect())
    }

    /// The user template modules unit `c`'s own interface declares, read
    /// from its item index (only a template's record is read, #213).
    fn own_templates(&self, c: UnitId, iface: &UnitIface) -> &[UnitTemplate] {
        self.unit_templates[c.idx()].get_or_init(|| {
            let items = &iface.items;
            let mut ts: Vec<UnitTemplate> = (0..items.len())
                .filter_map(|i| {
                    let (kind, _) = items.impl_kind(i)?;
                    let template = match kind {
                        hd_resolve::ImplKind::Template => true,
                        hd_resolve::ImplKind::TupleTemplate
                        | hd_resolve::ImplKind::UnionTemplate => false,
                        _ => return None,
                    };
                    let p = self.item_module_text(*items.defs().get(i)?).into_owned();
                    if p.starts_with("std.") {
                        return None;
                    }
                    let trait_ = match items.get(i)?.data {
                        ItemData::Impl { trait_, .. } if template => Some(trait_),
                        _ => None,
                    };
                    Some((p, trait_))
                })
                .collect();
            ts.sort_stable_by(|a, b| (&a.0, a.1.map(DefId::raw)).cmp(&(&b.0, b.1.map(DefId::raw))));
            ts.dedup();
            ts
        })
    }

    /// A module's cache claim covers its complete check and put on this
    /// worker. Yielding between preparation, bodies and that put lets it
    /// wait for another module while holding this one's claim (#1981).
    /// Modules still run in parallel, as do independent bodies within one.
    /// Returns Body/Finish time to exclude from Prep's stage attribution.
    fn module_prep(&self, mi: usize) -> u64 {
        let Some(key) = self.check_key(mi) else {
            for s in [Stage::ModulePrep, Stage::Body, Stage::ModuleFinish] {
                self.blocked(s);
            }
            let _ = self.check[mi].set(None);
            return 0;
        };
        lock(&self.counters)
            .check_keys
            .insert(self.table.modules[mi].path.clone(), key);
        // A module whose key and text match its row takes the row and reads
        // no entry ([`Self::record_row`]).
        let source = self.skim_of(mi).file.source_hash;
        // Analysis rows omit TIR; executable/session builds need the complete
        // Check entry even when they share the canonical interface record.
        let row = self
            .analyze()
            .then(|| self.rows.get(&self.table, mi, key, source))
            .flatten()
            .filter(|_| !self.queried(mi));
        // A module that does not parse is checked every run, its broken
        // declarations left out (`grammar.recovery.item`), and never
        // stored: the key ignores comments and blank lines, which can
        // still break the parse (a detached documentation comment), so a
        // warm run reports what a clean one does (#310).
        let parses = self.parses(mi);
        if self.stop_source_error() {
            return 0;
        }
        // Typed analysis facts are deliberately off-band, not persisted in Check
        // entries. Recheck selected root bodies on a Lint miss; dependencies keep
        // ordinary cache hits, and a Lint hit skips the analysis walk entirely.
        let cached_analysis = if parses {
            self.lint_cached(mi, key)
        } else {
            None
        };
        let analysis_missing = cached_analysis.is_none() && self.lint_runs(mi);
        // Uses is independent of the check entry. Parse errors can
        // depend on trivia that the check key omits, so never cache them.
        if parses
            && self.records_uses(mi)
            && let Some(parts) = self.lookup(EntryKind::Uses, key)
            && let [bytes] = &parts[..]
            && let Some(index) = self.read_uses(mi, bytes)
        {
            let _ = self.written[mi].set(index);
        }
        let index_uses = self.records_uses(mi);
        let fresh_facts = self.probing(mi) || index_uses;
        let (cached, _owed) =
            if !parses || analysis_missing || self.renders_module(mi) || fresh_facts {
                (None, None)
            } else if let Some(sections) = row {
                (Some((sections, CheckInput::Row)), None)
            } else {
                match self.lookup_owed(EntryKind::Check, key) {
                    // An entry with errors holds no bodies, which a hover or
                    // references query reads: checked again.
                    Ok(sections)
                        if self.rechecks_queried(mi) && self.entry_has_errors(mi, &sections) =>
                    {
                        (None, None)
                    }
                    Ok(sections) => (Some((sections, CheckInput::Fetched(key))), None),
                    Err(owed) => (None, Some(owed)),
                }
            };
        if let Some((sections, entry)) = cached {
            if let Some(findings) = cached_analysis {
                self.lint_keep(mi, findings);
            }
            self.report_lock().ok(Stage::ModulePrep);
            self.read_check(mi, &sections, entry);
            return 0;
        }
        let mut scratch = DiagBuf::default();
        let lowered = self.lower_module(mi, &mut scratch);
        if self.stop_source_error() {
            return 0;
        }
        let Some(Some(lowered)) = self.stage(Stage::ModulePrep, Ok(lowered)) else {
            self.blocked(Stage::Body);
            self.blocked(Stage::ModuleFinish);
            let _ = self.check[mi].set(None);
            return 0;
        };
        // The scratch holds what the module's uses report, which the
        // unit's `HeaderCheck` reports to the user.
        let use_errors = (0..scratch.len()).any(|i| {
            scratch.severity[i] == Severity::Error
                && hd_resolve::USE_CODES.contains(&scratch.code[i])
        });
        // Both stages use the same frozen interface and role. Borrow the
        // scopes and anchors for checking, then transfer the declarations
        // to ModuleFinish for inferred signature updates.
        // REPL inputs already depend on the previous input's ModulePrep
        // and their library's ModulePrep. Those tasks now finish their
        // checks before returning, so all session bindings are ready here.
        // Preserve stage attribution although these stages no longer
        // need scheduler nodes. The caller excludes their time from Prep.
        let t0 = self.host.clock.now_ns();
        self.body(mi, &lowered, use_errors);
        if index_uses
            && parses
            && let Some(index) = self.written[mi].get()
        {
            self.put(EntryKind::Uses, key, &[&self.write_uses(mi, index)]);
        }
        let t1 = self.host.clock.now_ns();
        // Publish under the key we looked up. Its inputs are frozen
        // before ModulePrep, so avoid walking the module's uses twice.
        self.module_finish(mi, key, lowered.items, &lowered.inline_sites, use_errors);
        let t2 = self.host.clock.now_ns();
        let body_ns = t1.saturating_sub(t0);
        let finish_ns = t2.saturating_sub(t1);
        let mut counters = lock(&self.counters);
        *counters.stage_ns.entry("Body").or_default() += body_ns;
        *counters.stage_ns.entry("ModuleFinish").or_default() += finish_ns;
        body_ns.saturating_add(finish_ns)
    }

    /// Whether a module this run parsed has a parse diagnostic. A scan
    /// of the modules, for an error path only.
    fn parse_failed(&self) -> bool {
        self.parse
            .iter()
            .any(|p| p.get().is_some_and(|p| !p.is_ok()))
    }

    /// Whether every module of unit `fi` parses ([`Self::parses`]).
    fn unit_parses(&self, fi: usize) -> bool {
        self.table.units[fi]
            .modules
            .iter()
            .all(|m| self.parses(m.idx()))
    }

    /// Whether the module's bytes parse without a diagnostic: its row or a
    /// `parse` entry says so, else the parse runs and a clean one is
    /// recorded.
    fn parses(&self, m: usize) -> bool {
        // A rejected parse has no disk marker. Reuse its existing AST
        // result rather than reclaiming and cancelling the same key.
        if self.parse[m].get().is_some_and(|parsed| !parsed.is_ok()) {
            return false;
        }
        let source = self.skim_of(m).file.source_hash;
        if self.rows.parsed(&self.table, m, source) {
            return true;
        }
        let key = parse_key(self.toolchain, source);
        if self.lookup(EntryKind::Parse, key).is_some() {
            return true;
        }
        let ok = self.parse_of(m).is_ok();
        if ok {
            self.put(EntryKind::Parse, key, &[]);
        } else {
            // Parse entries certify a clean parse. A rejected source has
            // nothing to publish, so its claim must end with the parse.
            self.host.store.abandon(EntryKind::Parse, &key);
        }
        ok
    }

    /// The module's code lines, which place the `check` entry's positions.
    fn lines(&self, m: usize) -> Lines<'_> {
        Lines {
            starts: &self.skim_of(m).file.code_lines,
            len: self.skim_of(m).file.len,
        }
    }

    /// Which unit declares what: every module's path node.
    fn owners(&self) -> &OwnerMap {
        self.owners.get_or_init(|| {
            let names = self.names();
            let mut o = OwnerMap::default();
            for m in &self.table.modules {
                o.insert(names.module(&m.path), m.unit);
            }
            o
        })
    }

    /// A unit's impls, frozen with its interface (`crates/hd_check/DESIGN.md` (trait solver) §3.2,
    /// §3.3); `None` when the interface was not built.
    fn unit_impls(&self, f: UnitId) -> Option<&UnitImpls> {
        self.unit_impls[f.idx()]
            .get_or_init(|| {
                let iface = self.iface_of(f)?;
                // Only the impls' records are read (#213).
                let impls: Vec<&Item> = iface.items.impls().collect();
                let table = hd_resolve::impl_table(&self.names(), &impls);
                let fi = UnitImpls::new(f, table, self.pool.types(), &self.paths, self.owners());
                lock(&self.counters).view_units += 1;
                Some(Arc::new(fi))
            })
            .as_deref()
    }

    fn own_context_metadata(&self, unit: UnitId) -> Option<contexts::Metadata> {
        let Some(iface) = self.iface[unit.idx()].get()?.as_deref() else {
            return Some(contexts::Metadata {
                missing: true,
                reach: contexts::UnitSet::singleton(unit.raw()),
                ..contexts::Metadata::default()
            });
        };
        // One actual interface registration, not a closure-sized copy.
        work::context_item_step();
        let impls = self.unit_impls(unit)?;
        let mut owner_heads = hd_types::context_map::Map::default();
        for &code in &impls.owner_codes {
            owner_heads.insert(u128::from(code), contexts::UnitSet::singleton(unit.raw()).0);
        }
        Some(contexts::Metadata {
            missing: false,
            providers: false,
            reach: contexts::UnitSet::singleton(unit.raw()),
            owner_heads,
            universe: if impls.in_universe() {
                contexts::UnitSet::singleton(unit.raw())
            } else {
                contexts::UnitSet::default()
            },
            universe_data: if impls.in_universe() {
                let visible = self
                    .contexts
                    .closure(&self.graph, [unit])
                    .union(self.language_context());
                let names = |tr, emit: &mut dyn FnMut(hd_base::Symbol)| {
                    let Some((owner, slot)) = self.iface_index.unique_location(tr) else {
                        return false;
                    };
                    // Keep undeclared/invisible recovery targets unnamed.
                    if !visible.contains(owner.raw()) {
                        return false;
                    }
                    let Some(iface) = self
                        .iface
                        .get(owner.idx())
                        .and_then(|v| v.get())
                        .and_then(Option::as_deref)
                    else {
                        return false;
                    };
                    let Some(ItemData::Trait(data)) = iface.items.get(slot).map(|it| &it.data)
                    else {
                        return false;
                    };
                    for &(name, _) in &data.methods {
                        emit(name);
                    }
                    true
                };
                Arc::new(UniverseImpls::unit(unit, impls, &names))
            } else {
                Arc::default()
            },
            methods: Arc::new(hd_check::MethodIndex::unit(unit, iface, self.pool.types())),
        })
    }

    fn context_metadata(
        &self,
        starts: &[UnitId],
        providers: Option<&contexts::Metadata>,
    ) -> Option<contexts::Metadata> {
        self.metadata_contexts
            .closure(&self.graph, starts, providers, |u| {
                self.own_context_metadata(u)
            })
    }

    fn check_view(
        &self,
        starts: impl IntoIterator<Item = UnitId>,
    ) -> Option<contexts::View<'_, '_>> {
        let starts: Vec<_> = starts.into_iter().collect();
        let language = self
            .language_metadata
            .get_or_init(|| {
                let mut metadata = self.context_metadata(self.language_units(), None)?;
                metadata.providers = true;
                Some(metadata)
            })
            .as_ref()?;
        let metadata = self.context_metadata(&starts, Some(language))?;
        Some(contexts::View {
            run: self,
            units: metadata.reach.clone(),
            methods: vec![Arc::clone(&metadata.methods)],
            metadata,
        })
    }

    /// IDs for shared candidate directories, keyed by retained root identity.
    /// Independent equal roots may get distinct IDs; distinct sets never alias.
    fn context_universe(
        &self,
        context: &contexts::View<'_, '_>,
    ) -> (ImplUniverseId, Arc<UniverseImpls>) {
        self.metadata_universe(&context.metadata)
    }

    fn metadata_universe(
        &self,
        metadata: &contexts::Metadata,
    ) -> (ImplUniverseId, Arc<UniverseImpls>) {
        let set = &metadata.universe;
        let mut cache = lock(&self.context_universes);
        let key = set.0.identity();
        if let Some((_, id, extra)) = cache.get(&key) {
            return (*id, Arc::clone(extra));
        }
        let id = ImplUniverseId(u32_of(cache.len()));
        let extra = Arc::clone(&metadata.universe_data);
        // Retain the root: allocator address reuse cannot alias universes.
        // Independent equal roots may miss reuse, but never share wrong answers.
        cache.insert(key, (set.clone(), id, Arc::clone(&extra)));
        (id, extra)
    }

    /// Whether a module's file already has an error: its header errors are
    /// reported by the unit interface, before any body of it. Its uses'
    /// errors come from `HeaderCheck`, which no body waits for: a body
    /// reads them from its `ModulePrep` (the `use_errors` argument).
    fn file_has_errors(&self, m: usize) -> bool {
        let d = lock(&self.diags);
        let file = FileId::from_raw(u32_of(m));
        d.severity
            .iter()
            .zip(&d.primary)
            .any(|(s, at)| *s == Severity::Error && at.file == file)
    }

    fn method_index(
        &self,
        lookup: &Lookup<'_>,
        context: &contexts::View<'_, '_>,
    ) -> Arc<hd_check::MethodIndex> {
        Arc::new(hd_check::MethodIndex::with_contexts(
            lookup,
            self.pool.types(),
            &context.methods,
        ))
    }

    #[cold]
    #[inline(never)]
    fn body_failure(&self, name: &str, reason: &str, message: &str) {
        let mut report = self.report_lock();
        report.body_failed += 1;
        *report
            .body_reasons
            .entry(reason.chars().take(90).collect())
            .or_default() += 1;
        report.body_failures.push(format!("{name}: {message}"));
    }

    /// The bodies of module `m` that the ported check stage gives, when
    /// one is selected. The stage checks a unit's modules in one call, on
    /// the first module that asks: a module that waits here for another's
    /// call runs nothing meanwhile, and the call waits on no other task.
    fn ported_bodies(&self, m: usize) -> Result<Option<&Ported>, NotImplemented> {
        let fi = self.table.modules[m].unit.idx();
        let unit = &self.table.units[fi];
        // The modules of a unit do not see each other's `tests:` blocks, so
        // one with a block is checked alone.
        let alone = [ModuleId::from_raw(u32_of(m))];
        let with_tests = self.checked_with_tests(m);
        let (held, modules) = if with_tests {
            (&self.ported_tests[m], &alone[..])
        } else {
            (&self.ported[fi], unit.modules.as_slice())
        };
        let given = held.get_or_init(|| {
            let asks: Vec<_> = modules
                .iter()
                .map(|m| self.stage_asks(m.idx(), with_tests))
                .collect();
            let goal = unit_stage::UnitGoal::Bodies;
            self.files.stages.check(
                &self.names(),
                &unit.path,
                &asks,
                || self.modules_job(fi, modules, goal, with_tests, &asks),
                &mut |request| match request.split_once(' ') {
                    Some((question @ ("universe" | "closure"), key)) if key == unit.path => self
                        .closure_answer(question, self.module_units(m))
                        .into_bytes(),
                    _ => self.unit_answer(fi, request),
                },
            )
        });
        match given {
            Ok(None) => Ok(None),
            Ok(Some(given)) => {
                let at = modules.iter().position(|x| x.idx() == m);
                Ok(at.and_then(|k| given.get(k)))
            }
            Err(e) => Err(e.clone()),
        }
    }

    /// Whether the check stage checks module `m` alone, with its `tests:`
    /// block (`names.tests.module-items`).
    fn checked_with_tests(&self, m: usize) -> bool {
        self.role(m) == "test" && self.skim_of(m).file.has_tests_block
    }

    /// What the job for the bodies of module `m` asks of it: with its
    /// `tests:` block, or among those of its unit.
    fn stage_asks(&self, m: usize, with_tests: bool) -> unit_stage::Checking {
        // A test module registers its cases at its top level, in every role.
        let registers = with_tests || self.table.modules[m].role == Role::Test;
        let names = self.names();
        let binds = if registers {
            self.runner_keys(m)
                .into_iter()
                .map(|def| (names.module_of(def), names.display_name(def).to_owned()))
                .collect()
        } else {
            Vec::new()
        };
        unit_stage::Checking {
            file: FileId::from_raw(u32_of(m)),
            noted: self.stage_notes(m),
            binds,
            left_out: !with_tests && self.checked_with_tests(m),
        }
    }

    /// The units of a question about a closure of `units`, `universe` or
    /// `closure` ([`Self::unit_answer`]).
    fn closure_answer(&self, question: &str, units: impl IntoIterator<Item = UnitId>) -> String {
        self.check_view(units).map_or_default(|c| {
            let found = if question == "universe" {
                &c.metadata.universe
            } else {
                &c.metadata.reach
            };
            let paths: Vec<_> = (found.iter())
                .map(|u| self.table.units[u as usize].path.as_str())
                .collect();
            paths.join(",")
        })
    }

    /// Whether a check stage notes the linter's facts of module `m`: it gives
    /// neither a completion's members nor every written name.
    fn stage_notes(&self, m: usize) -> bool {
        self.collect_checked_facts(m) && !self.probing(m) && !self.records_uses(m)
    }

    /// Whether the check stage judges the declarations of the module of
    /// `item`, so that what the Rust checker finds there is not reported.
    /// Asked for a finding, so a unit without one costs nothing.
    ///
    /// A module without a [`TaskKind::ModulePrep`] reports nothing of its
    /// stage's: the Rust findings about it stand.
    fn judges_item(&self, item: DefId) -> bool {
        self.item_module(item).is_some_and(|m| {
            let m = m.idx();
            (self.prepared.get()).is_some_and(|prepared| prepared[m])
                && matches!(self.ported_bodies(m), Ok(Some(given)) if given.judged())
        })
    }

    /// `Body(m)`: every body of the module, in source order.
    fn body(&self, m: usize, lowered: &ModOut, use_errors: bool) {
        if self.stop_source_error() {
            return;
        }
        let module = &self.table.modules[m];
        let Some(context) = self.check_view(self.module_units(m)) else {
            self.blocked(Stage::Body);
            let _ = self.body[m].set(None);
            return;
        };
        let ported = match self.ported_bodies(m) {
            Ok(ported) => ported,
            Err(e) => {
                self.stage::<()>(Stage::Body, Err(e));
                let _ = self.body[m].set(None);
                return;
            }
        };
        if let Some(given) = ported.filter(|given| self.takes_whole(m, given)) {
            let out = match self.body_given(m, given, lowered) {
                Ok(out) => Some(out),
                Err(e) => {
                    self.stage::<()>(Stage::Body, Err(e));
                    None
                }
            };
            let _ = self.body[m].set(out);
            return;
        }
        // A REPL input also sees `src/lib.hd`'s private items
        // (`cli.repl.package.lib`), which no interface carries.
        // Only an input whose session holds the library asks: its closure
        // holds `src/lib.hd`'s unit, so that interface is built by now
        // ([`Self::lib_scope`]).
        let input = self.repl_number(m).is_some();
        let lib = if self.with_lib(m) {
            self.lib_scope()
        } else {
            None
        };
        let own: std::borrow::Cow<'_, [Item]> = match lib {
            Some(lib) => lowered.items.iter().chain(&lib.private).cloned().collect(),
            None => std::borrow::Cow::Borrowed(&lowered.items),
        };
        let lookup = Lookup::new(
            &own,
            &context,
            &self.iface_index,
            hd_resolve::iface::ImportHints::Lazy(self),
        );
        let names = self.names();
        // A rendered body's fields by name (`hd_check::render`).
        let field_names = |t: Ty, k: u32| -> Option<(String, Ty)> {
            let pool = names.pool;
            let (def, types) = pool.adt(t)?;
            let hd_resolve::ItemData::Struct(fs, _) = &lookup.item(def)?.data else {
                return None;
            };
            let f = fs.get(k as usize)?;
            let argv = pool.list_items(types);
            let ft = pool.subst_owner(f.ty, def, argv);
            Some((names.text(f.name).to_owned(), ft))
        };
        // The report and rendered text of bodies that checked.
        let note_bodies = |bs: &[Body]| {
            self.report_lock().body_ok += bs.len();
            for b in bs {
                let path = names.path(b.item);
                if self.renders_tir(&path) {
                    lock(&self.tir_text).insert(path, hd_check::render(&names, b, &field_names));
                }
            }
        };
        let own_impls: Vec<&Item> = lowered
            .items
            .iter()
            .filter(|i| matches!(i.data, ItemData::Impl { .. }))
            .collect();
        let own_table = hd_resolve::impl_table(&names, &own_impls);
        let (universe, extra) = self.context_universe(&context);
        let arity = |d: DefId| lookup.item(d).map_or(0, |i| i.generics.len());
        let impls = ImplView {
            paths: &self.paths,
            owners: self.owners(),
            own: Some(&own_table),
            units: &context,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: hd_types::lookup::Unseen::default(),
            plans: Some(self),
        };
        let src = self.src(m);
        // A test run checks the `tests:` block's items with the module's
        // (`names.tests.module-items`), each seeing the block's scope.
        let tests = self.role(m) == "test";
        let heads = hd_resolve::heads(&names, &src, &module.path, tests);
        let blocks: Vec<Span> = src
            .root()
            .children()
            .filter(|c| c.kind() == hd_syntax::SyntaxKind::TestsBlock)
            .map(|b| src.span(b))
            .collect();
        let solver = TableSolver;
        let locals = hd_resolve::local_items(&heads);
        let session = self.session_nodes(m);
        let printed = self.frame_module(&self.table.modules[m].path);
        let cx = hd_base::stack::on_heap(|| BodyCx {
            names,
            src,
            scope: &lowered.scope,
            lookup: &lookup,
            impls: &impls,
            global: &self.memo,
            solver: &solver,
            closure_sources: self,
            methods: self.method_index(&lookup, &context),
            init: std::cell::RefCell::new(hd_check::init::ModuleInit::after(
                self.earlier_bindings(m),
                self.declared_by(m),
            )),
            results: std::cell::RefCell::default(),
            dbg_refs: std::cell::RefCell::default(),
            source_facts: (self.collect_checked_facts(m)
                || self.probing(m)
                || self.records_uses(m))
            .then(|| {
                std::cell::RefCell::new(hd_check::comparison::SourceFacts {
                    probe: self.probe_node(m),
                    with_errors: self.probing(m) || self.records_uses(m),
                    all_uses: self.records_uses(m),
                    ..Default::default()
                })
            }),
            locals: &locals,
            enclosing: std::cell::OnceCell::new(),
            instantiations: std::cell::RefCell::default(),
            traits_in_scope: std::sync::Arc::default(),
            tests: lowered.tests.as_ref().map(|scope| hd_check::TestsView {
                blocks: &blocks,
                scope,
            }),
            file_name: &self.table.files[m],
            printed_module: &printed,
            session: &session,
            fuel: self.fuel_of(m),
            verify_tir: self.verify_tir,
            ported,
        });
        let mut diags = DiagBuf::default();
        if ported.is_none() {
            hd_check::init::earlier_binding_clashes(&cx, &heads, &mut diags);
        }
        // The errors of the module's declarations, which belong to no body.
        let mut declared = DiagBuf::default();
        // `ref.local.escape.*`: written local references that are kept.
        hd_check::local_ref_declarations(&cx.src, &mut declared);
        // The `tests:` block's use and header diagnostics, which no unit
        // interface reports.
        diags.append(&lowered.test_diags);
        if let Some(given) = ported {
            match given.left() {
                None => given.report_errors(&cx, &mut diags),
                Some(why) => {
                    let of = || format!("{} declarations", module.path);
                    hd_base::stage_log::left("check", of, why);
                }
            }
        }
        if tests && !ported.is_some_and(Ported::judged) {
            self.test_overlaps(
                m,
                lookup.ifaces,
                (&lowered.items, &lowered.anchors),
                &src,
                &mut diags,
            );
        }
        self.tests_blocks(m, &src, &mut diags);
        let mut bodies = Vec::new();
        let mut cfg_bodies = Vec::new();
        let mut failed = None;
        // M1 (`crates/hd_tir/DESIGN.md` §4.13.1 "Omitted result types"): the
        // private callables without a result type are checked before
        // their callers, from the top-level statements on.
        let methods = hd_resolve::body_nodes(&names, &src, &heads);
        let inference_methods: Vec<_> = methods
            .iter()
            .copied()
            .filter(|(_, node)| {
                hd_resolve::lower::cfg_profile(&src, *node)
                    .is_none_or(|profile| profile == BuildProfile::Checked)
            })
            .collect();
        hd_check::results::omitted_results(&cx, &inference_methods);
        // Top-level statements first: their bindings are visible to every
        // function body of the module (`crates/hd_tir/DESIGN.md` §4.13.10).
        let mut stmts = hd_check::init::init_statements(&src);
        // In test code, a top-level registration call is in test position
        // (`module.testing.test-position`): it registers a test case below,
        // and is not a module initialization statement.
        let mut test_stmts = Vec::new();
        if module.role == Role::Test {
            (test_stmts, stmts) = stmts
                .into_iter()
                .partition(|s| hd_check::tests::is_registration(&cx, *s));
        }
        let mut init_facts = Vec::new();
        let entry = self.runs_entry_behavior(m);
        // `module.init.script-empty`: an entry module with no public
        // `main` is a script even with no statements, and its empty init
        // is the whole program. A REPL input is always one. Every goal
        // gives it the same init, so a check's entry serves a run's.
        let empty_script =
            stmts.is_empty() && (input || (entry && self.skim_of(m).file.public_main.is_none()));
        if !stmts.is_empty() || empty_script {
            let item = hd_check::default_body_def(&names, names.item(&module.path, "init"), "init");
            let top = if input {
                hd_check::init::TopLevel::Input
            } else if entry && self.skim_of(m).file.public_main.is_none() {
                hd_check::init::TopLevel::Script
            } else if entry {
                hd_check::init::TopLevel::Entry
            } else {
                hd_check::init::TopLevel::Module
            };
            match hd_check::init::check_init(&cx, item, &module.path, &stmts, top, &mut diags) {
                Ok((b, facts)) => {
                    self.report_lock().body_ok += 1;
                    init_facts = facts;
                    bodies.push(b);
                }
                Err(e) => {
                    self.body_failure(&format!("{} init", module.path), &e.what, &e.what);
                    failed.get_or_insert(e);
                }
            }
        }
        // The rest of M1, in source order; each body it checks is final.
        hd_check::results::infer_results(&cx);
        diags.append(&hd_check::results::module_diags(&cx));
        let inferred_cfg: HashMap<DefId, hd_check::results::Inferred> =
            hd_check::results::inferred(&cx)
                .into_iter()
                .map(|inferred| (inferred.def, inferred))
                .collect();
        // A written implementation writes every required trait method
        // (spec 09 `trait.impl.required`), reported at its header.
        for h in heads
            .iter()
            .filter(|h| h.kind == hd_resolve::HeadKind::Impl)
        {
            let missing = hd_check::omitted_trait_methods(&names, &lookup, h.def);
            let faults = hd_check::assoc_faults(&lookup, h.def);
            let mut omitted = Vec::new();
            if !missing.is_empty() {
                omitted.push(format!("write `{}`", missing.join("`, `")));
            }
            if !faults.omitted.is_empty() {
                let types: Vec<&str> = faults
                    .omitted
                    .iter()
                    .map(|d| names.display_name(*d))
                    .collect();
                omitted.push(format!("bind `{}`", types.join("`, `")));
            }
            if !omitted.is_empty() {
                let msg = format!(
                    "the implementation does not {}",
                    omitted.join(" and does not ")
                );
                declared.error(Code::MissingTraitMethod, src.span(h.node), &msg);
            }
            // An associated type the trait does not declare
            // (spec 09 `trait.impl.extra-methods`), at its binding.
            for extra in faults.extra {
                let name = names.display_name(extra);
                let decl = hd_resolve::Src::child(h.node, hd_syntax::SyntaxKind::Block)
                    .into_iter()
                    .flat_map(hd_syntax::NodeRef::children)
                    .find(|c| {
                        c.kind() == hd_syntax::SyntaxKind::AssociatedTypeDecl
                            && c.name(&src.parse.tokens)
                                .is_some_and(|t| src.text(t) == name)
                    });
                let msg = format!("the trait does not declare an associated type `{name}`");
                let at = decl.map_or_else(|| src.span(h.node), |d| src.span(d));
                declared.error(Code::ExtraTraitMember, at, &msg);
            }
        }
        // Member promotion conflicts are declaration errors (spec 03
        // `names.conflict.error`), reported on the embedded field or on the
        // private member.
        let mut inherent = None;
        for h in heads
            .iter()
            .filter(|h| h.kind == hd_resolve::HeadKind::Struct)
        {
            let Some(item) = lookup.item(h.def) else {
                continue;
            };
            let embeds = matches!(&item.data, ItemData::Struct(fields, _) if fields.iter().any(|f| f.embedded));
            if !embeds {
                continue;
            }
            let inherent = inherent
                .get_or_insert_with(|| hd_check::conflicts::inherent_methods(&names, &lookup));
            for c in hd_check::conflicts::promotion_conflicts(&names, &lookup, inherent, item) {
                let node = match c.field {
                    Some(i) => hd_resolve::Src::child(h.node, hd_syntax::SyntaxKind::Block)
                        .into_iter()
                        .flat_map(hd_syntax::NodeRef::children)
                        .filter(|f| {
                            matches!(
                                f.kind(),
                                hd_syntax::SyntaxKind::DataField
                                    | hd_syntax::SyntaxKind::EmbeddedField
                            )
                        })
                        .nth(i),
                    None => methods.iter().find(|(d, _)| *d == c.item).map(|(_, n)| *n),
                };
                if let Some(node) = node {
                    declared.error(Code::AmbiguousPromotedMember, src.span(node), &c.message);
                }
            }
        }
        // The bodies to check, in source order, each with what M1 checked
        // of it.
        let mut slots: Vec<BodySlot<'_>> = Vec::new();
        for (def, node) in methods {
            // A body-less method of a built-in family (`impl[N < Num] Add
            // for N`) is the compiler's: there is no source to check.
            if hd_resolve::Src::child(node, hd_syntax::SyntaxKind::Block).is_none() {
                continue;
            }
            // A method whose impl header was rejected has no item
            // (`unknown-trait`), and a function whose name a later type or
            // trait declares again holds that declaration's item
            // (`duplicate-module-name`, which a `tests:` block reports in
            // this body's `diags`): that error is the answer, there is no
            // signature to check the body against. So is a parse error that
            // broke the trait it implements (`grammar.recovery.item`).
            if lookup.item(def).is_none_or(|i| i.sig().is_none())
                && (use_errors
                    || diags.has_errors()
                    || self.file_has_errors(m)
                    || self.parse_failed())
            {
                continue;
            }
            let profile = hd_resolve::lower::cfg_profile(&src, node);
            let taken = if profile.is_none_or(|p| p == BuildProfile::Checked) {
                hd_check::results::take(&cx, def)
            } else {
                None
            };
            slots.push((def, node, taken));
        }
        #[cfg(feature = "threads")]
        let mut early = self.bodies_in_parallel(&cx, &slots, diags.has_errors());
        for (k, (def, node, taken)) in slots.into_iter().enumerate() {
            #[cfg(feature = "threads")]
            let forked = early.get_mut(k).and_then(Option::take);
            #[cfg(not(feature = "threads"))]
            let forked: Option<ForkedBody> = {
                let _ = k;
                None
            };
            let profile = hd_resolve::lower::cfg_profile(&src, node);
            let checked = if let Some((checked, own)) = taken {
                diags.append(&own);
                checked
            } else if let Some((checked, own, left)) = forked {
                diags.append(&own);
                cx.join(left);
                checked
            } else if profile == Some(BuildProfile::Release) {
                let inferred = inferred_cfg.get(&def);
                hd_check::check_fn_with_inferred(
                    &cx,
                    def,
                    node,
                    inferred.and_then(|i| i.ret),
                    inferred.and_then(|i| i.row),
                    &mut diags,
                )
            } else {
                hd_check::check_fn(&cx, def, node, &mut diags)
            };
            match checked {
                Ok(b) => {
                    self.report_lock().body_ok += 1;
                    if let Some(profile) = profile {
                        cfg_bodies.push((bodies.len(), profile));
                    }
                    let path = names.path(def);
                    if self.renders_tir(&path) {
                        lock(&self.tir_text)
                            .insert(path, hd_check::render(&names, &b, &field_names));
                    }
                    bodies.push(b);
                }
                Err(e) => {
                    // Analysis counts every body; a build stops at the first.
                    self.body_failure(
                        &names.path(def),
                        e.what.split(" @").next().unwrap_or(""),
                        &e.what,
                    );
                    failed.get_or_insert(e);
                    if !self.analyze() {
                        break;
                    }
                }
            }
        }
        // Keep only the call graph summary for the unit join. Warm checks
        // read it from the check entry without decoding any cached TIR.
        let mut generic_edges = hd_check::inst_cycles::call_edges(&cx, &bodies);
        if self.table.modules[m].package != 0 {
            // Preserve the existing local check for dependencies. Their TIR
            // and summaries are not inputs to the user's unit graph.
            let edges: Vec<_> = generic_edges.iter().collect();
            hd_check::inst_cycles::growing_cycles(&edges, &mut diags);
            generic_edges.clear();
        }
        // The method bodies of the implementations `@error` generates
        // (spec 14 `annot.error.generates`, `crates/hd_mono/DESIGN.md` §13.14).
        for h in heads.iter().filter(|h| {
            matches!(
                h.kind,
                hd_resolve::HeadKind::Struct | hd_resolve::HeadKind::Enum
            )
        }) {
            if failed.is_some() && !self.analyze() {
                break;
            }
            let Some(shape) = hd_resolve::error_type::shape(&src, h.node) else {
                continue;
            };
            match hd_check::error::error_bodies(&cx, h.def, &shape, &mut diags) {
                Ok(bs) => {
                    note_bodies(&bs);
                    bodies.extend(bs);
                }
                Err(e) => {
                    self.body_failure(&format!("{} @error", names.path(h.def)), &e.what, &e.what);
                    failed.get_or_insert(e);
                }
            }
        }
        // The forwarding methods of the delegating implementations
        // (spec 09 `trait.by.generated-receiver`).
        for h in heads
            .iter()
            .filter(|h| h.kind == hd_resolve::HeadKind::Impl)
        {
            if failed.is_some() && !self.analyze() {
                break;
            }
            match hd_check::delegate::forwarder_bodies(&cx, h.def, h.node, &mut diags) {
                Ok(bs) => {
                    note_bodies(&bs);
                    bodies.extend(bs);
                }
                Err(e) => {
                    self.body_failure(&format!("{} by", names.path(h.def)), &e.what, &e.what);
                    failed.get_or_insert(e);
                }
            }
        }
        // Erased newtypes forward `@derive` methods to their base
        // implementation directly: only the position findings are
        // reported here, and no adapter bodies are built (spec 09
        // `trait.derive.newtype.base`).
        // The derived impls by the type they target, indexed once, so each
        // newtype reads its own (#1928).
        let mut derived_of: HashMap<DefId, Vec<&hd_resolve::Item>> = HashMap::default();
        hd_resolve::work::derive_work(cx.lookup.own.len());
        for it in cx.lookup.own {
            if let ItemData::Impl {
                self_ty,
                kind: hd_resolve::ImplKind::Derived,
                ..
            } = &it.data
                && let Some((def, _)) = names.pool.adt(*self_ty)
            {
                derived_of.entry(def).or_default().push(it);
            }
        }
        for h in heads
            .iter()
            .filter(|h| h.kind == hd_resolve::HeadKind::Newtype)
        {
            if failed.is_some() && !self.analyze() {
                break;
            }
            let derived = derived_of.get(&h.def).into_iter().flatten().copied();
            match hd_check::newtype::derived_newtype_findings(
                &cx,
                h.def,
                derived,
                h.node,
                &mut declared,
            ) {
                Ok(findings) => {
                    for f in findings {
                        declared.error(
                            Code::NewtypeDerivationSelf,
                            self.item_span(f.impl_, 0),
                            &f.message,
                        );
                    }
                }
                Err(e) => {
                    self.body_failure(&format!("{} derive", names.path(h.def)), &e.what, &e.what);
                    failed.get_or_insert(e);
                }
            }
        }
        // A test run checks the `tests:` blocks too, into the module's
        // test-role `check` entry (`check_key` role "test"). A test module
        // or an integration test module is test code throughout: its
        // top-level registrations are checked in every role.
        if self.role(m) == "test" {
            test_stmts.extend(hd_check::tests::tests_block_statements(&src));
        }
        if !test_stmts.is_empty() && failed.is_none() {
            let profile = self.test_profile(m);
            let given = match hd_check::ported::cases(&cx, &module.path, &mut diags) {
                Ok(None) => {
                    let stmts = &test_stmts;
                    hd_check::tests::check_tests(&cx, &module.path, stmts, profile, &mut diags)
                }
                given => given.map(Option::unwrap_or_default),
            };
            match given {
                Ok(t) => {
                    self.report_lock().body_ok += t.bodies.len();
                    bodies.extend(t.bodies);
                    let _ = self.tests[m].set((t.items, t.regs));
                }
                Err(e) => {
                    self.report_lock()
                        .body_failures
                        .push(format!("{} tests: {}", module.path, e.what));
                    failed.get_or_insert(e);
                }
            }
        }
        // Default bodies: struct field defaults and parameter defaults
        // (`crates/hd_tir/DESIGN.md` "Default calls").
        let mut defaults = Vec::new();
        for h in &heads {
            if h.kind == hd_resolve::HeadKind::Struct
                && let Some(ItemData::Struct(fields, _)) = cx.lookup.item(h.def).map(|i| &i.data)
            {
                for f in hd_resolve::Src::child(h.node, hd_syntax::SyntaxKind::Block)
                    .into_iter()
                    .flat_map(hd_syntax::NodeRef::children)
                {
                    if f.kind() == hd_syntax::SyntaxKind::DataField
                        && let Some(dv) =
                            hd_resolve::Src::child(f, hd_syntax::SyntaxKind::DefaultValue)
                        && let Some(e) = dv.children().next()
                        && let Some(t) = f.name(&src.parse.tokens)
                        && let Some(field) =
                            fields.iter().find(|f| names.text(f.name) == src.text(t))
                    {
                        let input = hd_check::DefaultInput {
                            slot: (field.name, field.ty),
                            earlier: &[],
                            later: &[],
                        };
                        defaults.push((h.def, input, e, None));
                    }
                }
            }
        }
        for (def, node) in hd_resolve::body_nodes(&names, &src, &heads) {
            let Some(sig) = cx.lookup.item(def).and_then(Item::sig) else {
                continue;
            };
            let Some(pl) = hd_resolve::Src::child(node, hd_syntax::SyntaxKind::ParameterList)
            else {
                continue;
            };
            for p in pl.children() {
                if let Some(dv) = hd_resolve::Src::child(p, hd_syntax::SyntaxKind::DefaultValue)
                    && let Some(e) = dv.children().next()
                    && let Some(t) = p.name(&src.parse.tokens)
                    && let Some(i) = sig
                        .params
                        .iter()
                        .position(|p| names.text(p.0) == src.text(t))
                {
                    let input = hd_check::DefaultInput {
                        slot: sig.params[i],
                        earlier: &sig.params[..i],
                        later: &sig.params[i..],
                    };
                    defaults.push((def, input, e, hd_resolve::lower::cfg_profile(&src, node)));
                }
            }
        }
        for (owner, input, e, profile) in defaults {
            match hd_check::check_default(&cx, owner, input, e, &mut diags) {
                Ok(b) => {
                    self.report_lock().body_ok += 1;
                    if let Some(profile) = profile {
                        cfg_bodies.push((bodies.len(), profile));
                    }
                    bodies.push(b);
                }
                Err(err) => {
                    let name =
                        format!("{} default {}", names.path(owner), names.text(input.slot.0));
                    self.body_failure(&name, &err.what, &err.what);
                    failed.get_or_insert(err);
                }
            }
        }
        // The facts body of each function whose decorators attach values,
        // which `facts_of` reads (spec 14 `annot.facts-of.result.compiler-decorators.v2`).
        for h in heads
            .iter()
            .filter(|h| h.kind == hd_resolve::HeadKind::Fn)
            .filter(|h| {
                (lookup.item(h.def))
                    .and_then(Item::fn_attrs)
                    .is_some_and(|a| a.has_facts)
            })
        {
            match hd_check::check_facts(&cx, h.def, h.node, &mut diags) {
                Ok(b) => {
                    self.report_lock().body_ok += 1;
                    if let Some(profile) = hd_resolve::lower::cfg_profile(&src, h.node) {
                        cfg_bodies.push((bodies.len(), profile));
                    }
                    bodies.push(b);
                }
                Err(err) => {
                    let name = format!("{} facts", names.path(h.def));
                    self.body_failure(&name, &err.what, &err.what);
                    failed.get_or_insert(err);
                }
            }
        }
        // The fact and metadata expressions of the declarations, their
        // members and their derivation blocks, checked though nothing reads
        // them (spec 14 `annot.metadata.eval-as-fact`).
        hd_check::check_enum_tagging_decls(&cx, &heads, &mut declared);
        for h in &heads {
            hd_check::check_decl_facts(&cx, h.def, h.node, &mut diags);
        }
        for h in &heads {
            hd_check::check_duplicate_facts(&cx, &heads, h, &mut declared);
            self.foreign_repeats(m, (&cx, &heads, &impls), h, &mut diags);
        }
        if !init_facts.is_empty() {
            hd_check::init::definite_init(&cx, &stmts, &init_facts, &mut diags);
        }
        let reach = hd_check::crossing::summary(&cx);
        // A template needs a body in which a method calls `walk`,
        // `describe` or `build` of `Structure` (`annot.template.body`). A
        // body that did not finish says nothing about its calls.
        if failed.is_none() {
            for h in heads
                .iter()
                .filter(|h| h.kind == hd_resolve::HeadKind::Impl)
            {
                let Some(it) = lookup.item(h.def) else {
                    continue;
                };
                if matches!(
                    &it.data,
                    ItemData::Impl {
                        kind: hd_resolve::ImplKind::Template
                            | hd_resolve::ImplKind::TupleTemplate
                            | hd_resolve::ImplKind::UnionTemplate,
                        ..
                    }
                ) && !hd_check::results::reads_structure(&cx, h.def)
                {
                    declared.error(
                        Code::MarkerTemplate,
                        src.span(h.node),
                        "a template must have a body that calls `walk`, `describe`, or `build`",
                    );
                }
            }
        }
        // The reports that template bodies left for the module: they are
        // checked after the first sweep took the module's reports.
        diags.append(&hd_check::results::module_diags(&cx));
        self.private_headers(&cx, &lowered.anchors, &mut declared);
        let c_spans = if let Some(hosts) = ported.and_then(Ported::hosts) {
            self.host_findings(src.file, hosts, &mut diags)
        } else {
            self.host_boundaries(&cx, &heads, &mut diags)
        };
        self.entry_points(m, &cx, &heads, &mut declared);
        // Each derivation opt-in checks its template's instance
        // (spec 14 `annot.template.checked`, `crates/hd_tir/DESIGN.md` §4.13.9),
        // whose bodies join the module's.
        let mut derived = Derived::default();
        if self.stop_source_error() {
            let _ = self.body[m].set(None);
            return;
        }
        if failed.is_none() {
            match hd_check::ported::derived(&cx) {
                Ok(Some(made)) => derived = made,
                Ok(None) => {
                    derived = self.derive_in_scopes(m, &cx, &heads, &impls, &mut declared);
                }
                Err(e) => failed = Some(e),
            }
        }
        // What the check stage judges is not said twice.
        if !ported.is_some_and(Ported::judged) {
            diags.append(&declared);
        }
        if self.probing(m)
            && let Some(facts) = &cx.source_facts
        {
            let mut facts = facts.borrow_mut();
            let _ = self.probed.set(std::mem::take(&mut facts.members));
            let _ = self.bindings.set(std::mem::take(&mut facts.bindings));
        }
        if let Some(e) = failed {
            // The module's other reports stand beside the stop.
            lock(&self.diags).append(&diags);
            self.stage::<()>(Stage::Body, Err(e));
            let _ = self.body[m].set(None);
            return;
        }
        if let (Some(facts), Some(noted)) = (&cx.source_facts, ported.and_then(Ported::noted)) {
            facts.borrow_mut().extend(noted.clone());
        }
        if !diags.has_errors() {
            let facts = cx.source_facts.as_ref().map(std::cell::RefCell::borrow);
            let of = analysis::Linted {
                src,
                names,
                scope: &lowered.scope,
                lookup: &lookup,
                facts: facts.as_deref(),
                blocks: &lowered.blocks,
                uses: &lowered.uses,
            };
            self.lint_module(m, &of);
        }
        if self.records_uses(m)
            && let Some(facts) = &cx.source_facts
        {
            self.keep_written(m, &facts.borrow().uses, lowered);
        }
        note_bodies(&derived.bodies);
        bodies.extend(derived.bodies);
        self.report_lock().ok(Stage::Body);
        let mut inferred = hd_check::results::inferred(&cx);
        inferred.extend(hd_check::remote::public_results(&cx));
        inferred.extend(c_spans);
        let unit = module.unit;
        let same_unit = |d: DefId| self.item_unit(d) == Some(unit);
        // A REPL input's interface carries its bindings for later inputs,
        // and `src/lib.hd`'s its private ones for the inputs whose session
        // holds it (`cli.repl.package.lib`): a later input may reassign
        // one, so none of its `let` bindings is constant.
        let shared = input || self.lib_module() == Some(m);
        let flow = selfhost::checks().then(|| hd_check::flow::of(&cx, &init_facts));
        let summary = hd_check::init::summary(&cx, init_facts, &same_unit, shared);
        let flow = flow.map(|flow| (summary.constants.clone(), flow));
        let joint = ported.map_or_default(|g| g.joint().clone());
        let dbg = cx.dbg_refs.take();
        let bindings = if shared {
            hd_check::init::input_bindings(&cx)
        } else {
            Vec::new()
        };
        let _ = self.body[m].set(Some(BodyOut {
            bodies,
            configured: cfg_bodies,
            diags,
            derived: derived.items,
            inferred,
            summary,
            dbg,
            bindings,
            generic_edges,
            joint,
            flow,
            reach,
        }));
    }

    /// The function bodies of `Body(m)` that can be checked on the pool,
    /// by slot (`crates/hd_tir/DESIGN.md` §4.13.1): each batch checks its
    /// bodies in order in a context forked from `cx`.
    ///
    /// A body sees whether the module already holds an error, which
    /// changes some of its reports (an error-recovery `never`,
    /// `cannot-infer-type`). So only the bodies before the module's first
    /// error are checked here, with the answer "no": the first body that
    /// reports an error, or fails in a build, ends the run, and the slots
    /// after it are `None`, for `Body(m)` to check in order as before.
    #[cfg(feature = "threads")]
    fn bodies_in_parallel(
        &self,
        cx: &BodyCx<'_>,
        slots: &[BodySlot<'_>],
        errors: bool,
    ) -> Vec<Option<ForkedBody>> {
        /// Below this many bodies, a module is checked on its own thread.
        const MIN_BODIES: usize = 32;
        /// The fewest bodies of a batch, which pays for one fork.
        const MIN_BATCH: usize = 8;
        let threads = hd_sched::task_threads();
        if threads < 2 || errors {
            return Vec::new();
        }
        let analyze = self.analyze();
        // The bodies before the first that M1 checked with an error.
        let mut todo = Vec::new();
        for (k, (def, node, taken)) in slots.iter().enumerate() {
            if hd_resolve::lower::cfg_profile(&cx.src, *node).is_some() {
                continue;
            }
            match taken {
                None => todo.push((k, *def, *node)),
                Some((checked, own)) if own.has_errors() || (checked.is_err() && !analyze) => {
                    break;
                }
                Some(_) => {}
            }
        }
        if todo.len() < MIN_BODIES {
            return Vec::new();
        }
        let fork = cx.fork();
        // The first slot known to end the run.
        let stop = std::sync::atomic::AtomicUsize::new(usize::MAX);
        let size = todo.len().div_ceil(threads * 4).max(MIN_BATCH);
        let batches: Vec<&[(usize, DefId, hd_syntax::NodeRef<'_>)]> = todo.chunks(size).collect();
        let done = hd_sched::par_map(&batches, |batch| {
            let bcx = fork.cx();
            let mut out = Vec::new();
            for &(k, def, node) in *batch {
                if k > stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let mut own = DiagBuf::default();
                let checked = hd_check::check_fn(&bcx, def, node, &mut own);
                if own.has_errors() || (checked.is_err() && !analyze) {
                    stop.fetch_min(k, std::sync::atomic::Ordering::Relaxed);
                }
                out.push((k, (checked, own, bcx.left())));
            }
            out
        });
        let mut early: Vec<Option<ForkedBody>> = (0..slots.len()).map(|_| None).collect();
        for (k, body) in done.into_iter().flatten() {
            let ends = body.1.has_errors() || (body.0.is_err() && !analyze);
            early[k] = Some(body);
            if ends {
                break;
            }
        }
        early
    }

    /// What declared each name REPL input `m` sees: `src/lib.hd`, or the
    /// earlier input that declared it, bindings included
    /// (`cli.repl.redeclare.binding`). Empty for any other module.
    fn declared_by(&self, m: usize) -> HashMap<hd_base::Symbol, String> {
        let names = self.names();
        let mut out = HashMap::default();
        if self.session_lib(m).is_some()
            && let Some(lib) = self.lib_scope()
        {
            for (&name, origin) in lib.scope.name.iter().zip(&lib.scope.origin) {
                if *origin != hd_resolve::Origin::Prelude {
                    out.insert(name, "src/lib.hd".to_owned());
                }
            }
        }
        for &(number, k) in self.earlier_inputs(m) {
            let module = &self.table.modules[k];
            let Some(iface) = self.iface_of(module.unit) else {
                continue;
            };
            let by = format!("repl#{number}");
            for e in iface.exports.iter().filter(|e| e.module == module.path) {
                out.insert(e.name, by.clone());
            }
            for (_, local, _) in &iface.module_uses {
                out.insert(names.syms.intern(local), by.clone());
            }
        }
        for b in self
            .session_lib(m)
            .and_then(|l| self.input_bindings[l].get())
            .into_iter()
            .flatten()
        {
            let name = names
                .paths
                .segment(hd_base::PathId::from_raw(b.def.raw()))
                .to_owned();
            out.insert(names.syms.intern(&name), "src/lib.hd".to_owned());
        }
        for &(number, k) in self.earlier_inputs(m) {
            for b in self.input_bindings[k].get().into_iter().flatten() {
                let name = names
                    .paths
                    .segment(hd_base::PathId::from_raw(b.def.raw()))
                    .to_owned();
                out.insert(names.syms.intern(&name), format!("repl#{number}"));
            }
        }
        out
    }

    /// The top-level bindings REPL input `m` reads, by name: `src/lib.hd`'s,
    /// private as they all are, when its session holds the library
    /// (`cli.repl.package.lib`), then those of the inputs before it, from
    /// their input interfaces; a newer input's name wins. Empty for any
    /// other module.
    fn earlier_bindings(&self, m: usize) -> HashMap<hd_base::Symbol, InputBinding> {
        let names = self.names();
        let mut out = HashMap::default();
        let earlier = self.earlier_inputs(m).iter().map(|&(_, k)| k);
        for k in self.session_lib(m).into_iter().chain(earlier) {
            for b in self.input_bindings[k].get().into_iter().flatten() {
                let name = names
                    .paths
                    .segment(hd_base::PathId::from_raw(b.def.raw()))
                    .to_owned();
                out.insert(names.syms.intern(&name), *b);
            }
        }
        out
    }

    /// Stage B (§4.10.1) over the module's items that `HeaderCheck` cannot
    /// see: its private items and the impls that name one, under the
    /// module's own lookup (`hd_check::header::private_items`).
    fn private_headers(
        &self,
        cx: &BodyCx<'_>,
        anchors: &hd_resolve::anchor::Anchors,
        diags: &mut DiagBuf,
    ) {
        let hcx = hd_check::header::HeaderCx {
            names: cx.names,
            lookup: cx.lookup,
            impls: cx.impls,
            global: cx.global,
            solver: cx.solver,
            session: cx.session,
            fuel: cx.fuel,
        };
        let Ok(findings) = hd_check::header::private_items(&hcx, cx.lookup.own) else {
            return;
        };
        if findings.is_empty() {
            return;
        }
        let spans = hd_resolve::anchor::ModuleSpans::from_anchors(anchors);
        for f in findings {
            emit_finding(
                diags,
                &f,
                |slot| {
                    spans
                        .span(&cx.src, (f.item, slot))
                        .unwrap_or_else(|| self.item_span(f.item, slot))
                },
                |def| {
                    spans
                        .visibility_span(&cx.src, def)
                        .or_else(|| self.visibility_span(def))
                },
            );
        }
    }

    /// The boundary checks of the host capability traits this module
    /// declares, the run's runtime profile's and the package's `@host`
    /// ones (`hd_check::header::boundary`, `module.boundary.error`,
    /// `module.boundary.not-safe.error`).
    fn host_boundaries(
        &self,
        cx: &BodyCx<'_>,
        heads: &[hd_resolve::Head<'_>],
        diags: &mut DiagBuf,
    ) -> Vec<hd_check::results::Inferred> {
        let hcx = hd_check::header::HeaderCx {
            names: cx.names,
            lookup: cx.lookup,
            impls: cx.impls,
            global: cx.global,
            solver: cx.solver,
            session: cx.session,
            fuel: cx.fuel,
        };
        // A returned trait value is a host handle when its trait is the
        // program's own, or a std trait the host provides: a handle trait, a
        // capability trait, or one bridged to a wire trait (`std.http.Http`).
        // A package host's handle also needs its package identity
        // (`package_value`).
        let returned = |def: DefId, package: bool| {
            use hd_check::header::Returned;
            let path = cx.names.path(def).replace('/', ".");
            if path.starts_with("std.") {
                if hd_host_abi::handle_trait(&path).is_some()
                    || hd_host_abi::host_trait(&path).is_some()
                    || hd_host_abi::provider_bridge(&path).is_some()
                {
                    Returned::StdHandle
                } else {
                    Returned::NotHandle
                }
            } else if !package || self.package_trait_identity(def).is_some() {
                Returned::Program
            } else {
                Returned::NotHandle
            }
        };
        let roots: Vec<(DefId, bool)> = cx
            .lookup
            .own
            .iter()
            .filter_map(|it| {
                if self.boundary_traits.contains(&it.def) {
                    Some((it.def, false))
                } else {
                    (matches!(it.data, ItemData::Trait(_))
                        && self.package_host_identity(it.def).is_some())
                    .then_some((it.def, true))
                }
            })
            .collect();
        if roots.is_empty() {
            return Vec::new();
        }
        let library = |def| self.package_host_library(def);
        let root_named = |near, library: &str, name: &str| self.c_root_named(near, library, name);
        let package_host = |def| self.package_host_identity(def).is_some();
        let c = hd_check::header::CLibraries {
            package_host: &package_host,
            library: &library,
            root_named: &root_named,
        };
        let mut lent = Vec::new();
        let Ok(findings) = hd_check::header::boundary(&hcx, &roots, &returned, &c, &mut lent)
        else {
            return Vec::new();
        };
        if findings.is_empty() {
            return lent;
        }
        let spans = hd_resolve::anchor::ModuleSpans::new(&cx.names, &cx.src, heads, cx.lookup.own);
        for f in findings {
            let span = spans
                .span(&cx.src, (f.item, f.slot))
                .unwrap_or_else(|| self.item_span(f.item, f.slot));
            diags.error(f.code, span, &f.message);
        }
        lent
    }

    /// The entry point of module `m`, when it is an entry module with a
    /// public top-level `main` or `main!`: its parameters, requirement row
    /// and result are checked once here, so `check` reports them
    /// (`hd_check::header::entry_point`, `module.entry.definition`).
    fn entry_points(
        &self,
        m: usize,
        cx: &BodyCx<'_>,
        heads: &[hd_resolve::Head<'_>],
        diags: &mut DiagBuf,
    ) {
        if !self.entering(m).module {
            return;
        }
        let hcx = hd_check::header::HeaderCx {
            names: cx.names,
            lookup: cx.lookup,
            impls: cx.impls,
            global: cx.global,
            solver: cx.solver,
            session: cx.session,
            fuel: cx.fuel,
        };
        for h in heads.iter().filter(|h| {
            h.kind == hd_resolve::HeadKind::Fn
                && h.public
                && h.local.is_none()
                && h.test.is_none()
                && cx.names.display_name(h.def) == "main"
        }) {
            let Some(it) = cx.lookup.own.iter().find(|i| i.def == h.def) else {
                continue;
            };
            let Ok(findings) = hd_check::header::entry_point(&hcx, it, &self.profile) else {
                continue;
            };
            for f in findings {
                let span = Self::entry_span(cx, h.node, &f);
                diags.error(f.code, span, &f.message);
            }
        }
    }

    /// Where an entry-point finding points: the function's name, its
    /// written result type, or the requirement key that names the trait.
    /// A key written under another name points at the name.
    fn entry_span(
        cx: &BodyCx<'_>,
        node: hd_syntax::NodeRef<'_>,
        f: &hd_check::header::EntryFinding,
    ) -> Span {
        use hd_check::header::EntryAt;
        let name = cx
            .src
            .name_after(node, hd_syntax::TokenKind::KwFn)
            .map_or_else(|| cx.src.span(node), |t| cx.src.token_span(t));
        match f.at {
            EntryAt::Name => name,
            EntryAt::Result => hd_resolve::Src::type_child(node).map_or(name, |t| cx.src.span(t)),
            EntryAt::Key(def) => {
                let wanted = cx.names.display_name(def);
                hd_resolve::Src::child(node, hd_syntax::SyntaxKind::RequirementRow)
                    .into_iter()
                    .flat_map(hd_syntax::NodeRef::children)
                    .filter(|c| c.kind().is_type())
                    .find(|c| {
                        cx.src
                            .tokens(*c)
                            .filter(|t| {
                                matches!(
                                    cx.src.tkind(*t),
                                    Some(
                                        hd_syntax::TokenKind::Ident
                                            | hd_syntax::TokenKind::RawIdent
                                    )
                                )
                            })
                            .last()
                            .is_some_and(|t| cx.src.text(t) == wanted)
                    })
                    .map_or(name, |c| cx.src.span(c))
            }
        }
    }

    /// Supply cross-module facts and check each group in its template scope.
    fn derive_in_scopes<'t>(
        &self,
        m: usize,
        cx: &BodyCx<'t>,
        heads: &[hd_resolve::Head<'t>],
        impls: &ImplView<'_>,
        diags: &mut DiagBuf,
    ) -> Derived {
        let (mut derived, groups) = opt_ins::opt_ins(
            cx,
            heads,
            self.repl_number(m).is_some(),
            |template| self.item_module(template),
            |opt, lines, state| self.foreign_facts(m, (cx, heads, impls), opt, lines, state),
            diags,
        );
        let mut found = Vec::new();
        for (tm, opts) in groups {
            if tm == m {
                found.extend(opt_ins::check_opt_ins(cx, heads, &opts, &mut derived));
                continue;
            }
            let own = cx.lookup.own;
            if let Some(f) = self.in_module(m, tm, (own, impls.own), |tcx, theads| {
                opt_ins::check_opt_ins(tcx, theads, &opts, &mut derived)
            }) {
                found.extend(f);
            }
        }
        opt_ins::finish(
            cx,
            derived,
            found,
            |def, slot| self.item_span(def, slot),
            diags,
        )
    }

    /// The facts bodies of a derivation whose target `opt.data` another
    /// module of the REPL session declares, as within one module: the
    /// type's declaration facts, built once per type into `decl` by
    /// [`Self::session_decl`]; and when the derivation's member `lines`
    /// edit them, the edited slots' own bodies, checked here in module
    /// `m`, whose context, heads and impl view are `cx`, `heads` and
    /// `impls`. `None` when a fact is not generated yet.
    fn foreign_facts<'t>(
        &self,
        m: usize,
        (cx, heads, impls): (&BodyCx<'t>, &[hd_resolve::Head<'t>], &ImplView<'_>),
        opt: &hd_check::derive::OptIn,
        lines: &[hd_check::derive::MemberLine<'t>],
        (decl, derived): (&mut HashMap<DefId, Option<FactBodies>>, &mut Derived),
    ) -> Option<FactBodies> {
        let data = opt.data;
        let base = decl
            .entry(data)
            .or_insert_with(|| self.session_decl(m, (cx, heads, impls), data, derived))
            .clone()?;
        if !opt.lines {
            return Some(base);
        }
        let pool = cx.names.pool;
        let item = cx.lookup.item(data)?;
        let TyData::Adt(_, args) = pool.get(opt.target) else {
            return None;
        };
        let (mut view, edited) = hd_check::structure::layered_facts(cx, item, (&base, args), lines);
        view.retarget(cx, data, pool.list_items(args));
        let block = heads.iter().find(|h| h.def == opt.impl_)?.node;
        let (own, bodies) = hd_check::structure::fact_bodies(
            cx,
            (opt.impl_, ""),
            (&view, block),
            Some((&edited, &base)),
        )?;
        derived.bodies.extend(bodies);
        Some(own)
    }

    /// The repeats that the member lines of the block `h` of module `m`
    /// make in a type that another module of the REPL session declares:
    /// the facts of its declaration, edited by the block with no trait
    /// when another module holds it, then by `h`, as within one module
    /// (`annot.line.duplicate`). Each earlier layer is typed in its own
    /// module, which `h`'s lines then repeat (`duplicate-fact`).
    fn foreign_repeats<'t>(
        &self,
        m: usize,
        (cx, heads, impls): (&BodyCx<'t>, &[hd_resolve::Head<'t>], &ImplView<'_>),
        h: &hd_resolve::Head<'t>,
        diags: &mut DiagBuf,
    ) {
        let names = self.names();
        let pool = cx.names.pool;
        let Some(ItemData::Impl {
            by: Some(_),
            self_ty,
            ..
        }) = cx.lookup.item(h.def).map(|i| &i.data)
        else {
            return;
        };
        let Some((data, _)) = pool.adt(*self_ty) else {
            return;
        };
        if heads.iter().any(|x| x.def == data)
            || !cx.session.contains(&names.module_node(data))
            || hd_check::derive::member_lines(&cx.src, h.node).is_empty()
        {
            return;
        }
        let Some(dm) = self.item_module(data).map(hd_base::ModuleId::idx) else {
            return;
        };
        let Some(mut prior) = self
            .in_module(m, dm, (&[], impls.own), |dcx, dheads| {
                let item = dcx.lookup.item(data)?;
                let dx = HeadIndex::new(dheads);
                let node = dx.first(data)?.node;
                let view = hd_check::structure::declaration_facts(
                    dcx,
                    item,
                    node,
                    traitless(dcx, &dx, data),
                );
                Some(hd_check::declaration_types(dcx, data, &view))
            })
            .flatten()
        else {
            return;
        };
        // The block with no trait is a layer of its own when it is another
        // module's, and not `h` itself.
        let block = cx
            .lookup
            .own
            .iter()
            .chain(cx.lookup.ifaces.iter().flat_map(|f| &f.items))
            .find(|it| {
                traitless_for(pool, it, data) && cx.session.contains(&names.module_node(it.def))
            })
            .filter(|it| it.def != h.def);
        if let Some(block) = block
            && let Some(bm) = self.item_module(block.def).map(hd_base::ModuleId::idx)
            && bm != dm
        {
            let layer = |bcx: &BodyCx<'_>, bheads: &[hd_resolve::Head<'_>]| {
                let bh = bheads.iter().find(|x| x.def == block.def)?;
                hd_check::layer_types(bcx, bh, &prior, None)
            };
            let layered = if bm == m {
                layer(cx, heads)
            } else {
                self.in_module(m, bm, (&[], impls.own), layer).flatten()
            };
            let Some(layered) = layered else {
                return;
            };
            prior = layered;
        }
        hd_check::layer_types(cx, h, &prior, Some(diags));
    }

    /// The declaration facts bodies of `data`, which another module of
    /// REPL input `m`'s session declares (`annot.fact.shared`): built in
    /// its own module, then edited by the type's block with no trait when
    /// another module of the session holds that block, as within one
    /// module (`annot.no-trait.declaration-facts`). That block's bodies
    /// are hidden methods of `data` too, apart from the declaration's own,
    /// which a derivation in the type's module already calls. `None` when
    /// a fact is not generated yet.
    fn session_decl<'t>(
        &self,
        m: usize,
        (cx, heads, impls): (&BodyCx<'t>, &[hd_resolve::Head<'t>], &ImplView<'_>),
        data: DefId,
        derived: &mut Derived,
    ) -> Option<FactBodies> {
        let names = self.names();
        let dm = self.item_module(data)?.idx();
        let base = self
            .in_module(m, dm, (&[], impls.own), |dcx, dheads| {
                declaration_bodies(dcx, &HeadIndex::new(dheads), data, derived)
            })
            .flatten()?;
        // The type has at most one block with no trait
        // (`annot.no-trait.unique`), in a module of the session
        // (`annot.no-trait.module`).
        let pool = cx.names.pool;
        let block = cx
            .lookup
            .own
            .iter()
            .chain(cx.lookup.ifaces.iter().flat_map(|f| &f.items))
            .find(|it| {
                traitless_for(pool, it, data) && cx.session.contains(&names.module_node(it.def))
            });
        let Some(block) = block else {
            return Some(base);
        };
        let bm = self.item_module(block.def)?.idx();
        if bm == dm {
            return Some(base);
        }
        let layer = |bcx: &BodyCx<'_>, bheads: &[hd_resolve::Head<'_>], derived: &mut Derived| {
            let node = bheads.iter().find(|h| h.def == block.def)?.node;
            let lines = hd_check::derive::member_lines(&bcx.src, node);
            let item = bcx.lookup.item(data)?;
            let args = hd_check::structure::own_args(bcx, data);
            let (view, edited) =
                hd_check::structure::layered_facts(bcx, item, (&base, args), &lines);
            let (b, bodies) = hd_check::structure::fact_bodies(
                bcx,
                (data, "block "),
                (&view, node),
                Some((&edited, &base)),
            )?;
            derived.bodies.extend(bodies);
            Some(b)
        };
        if bm == m {
            return layer(cx, heads, derived);
        }
        self.in_module(m, bm, (&[], impls.own), |bcx, bheads| {
            layer(bcx, bheads, derived)
        })
        .flatten()
    }

    /// Runs `f` in the context of module `tm`, as module `m` sees it: its
    /// scope, source and heads, with `own` (module `m`'s items and impls)
    /// and `tm`'s items as the items, and for a REPL input `tm`,
    /// `src/lib.hd`'s private items, as its own bodies see them
    /// (`cli.repl.package.lib`). `None` when `tm` does not lower.
    fn in_module<R>(
        &self,
        m: usize,
        tm: usize,
        (own, own_impls): (&[Item], Option<&hd_types::solver::ImplTable>),
        f: impl for<'a> FnOnce(&BodyCx<'a>, &[hd_resolve::Head<'a>]) -> R,
    ) -> Option<R> {
        let names = self.names();
        let tmod = self.template_mods[tm]
            .get_or_init(|| self.lower_module(tm, &mut DiagBuf::default()))
            .as_ref()?;
        let mut context = self.check_view(self.module_units(m))?;
        let starts = [self.table.modules[tm].unit];
        let later = self.context_metadata(&starts, None)?;
        context.metadata = context.metadata.union(&later);
        context.methods.push(later.methods);
        let lib = if self.with_lib(tm) {
            self.lib_scope().map_or(&[][..], |l| l.private.as_slice())
        } else {
            &[]
        };
        let held: HashSet<DefId> = own.iter().map(|o| o.def).collect();
        let items: Vec<Item> = own
            .iter()
            .chain(&tmod.items)
            .chain(lib.iter().filter(|i| !held.contains(&i.def)))
            .cloned()
            .collect();
        let lookup = Lookup::new(
            &items,
            &context,
            &self.iface_index,
            hd_resolve::iface::ImportHints::Lazy(self),
        );
        let (universe, extra) = self.context_universe(&context);
        let arity = |d: DefId| lookup.item(d).map_or(0, |i| i.generics.len());
        let view = ImplView {
            paths: &self.paths,
            owners: self.owners(),
            own: own_impls,
            units: &context,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: hd_types::lookup::Unseen::default(),
            plans: Some(self),
        };
        let src = self.src(tm);
        let theads = hd_resolve::heads(&names, &src, &self.table.modules[tm].path, false);
        let tlocals = hd_resolve::local_items(&theads);
        let session = self.session_nodes(tm);
        let tprinted = self.frame_module(&self.table.modules[tm].path);
        let tcx = BodyCx {
            names,
            src,
            scope: &tmod.scope,
            lookup: &lookup,
            impls: &view,
            global: &self.memo,
            solver: &TableSolver,
            closure_sources: self,
            methods: self.method_index(&lookup, &context),
            init: std::cell::RefCell::new(hd_check::init::ModuleInit::default()),
            results: std::cell::RefCell::default(),
            dbg_refs: std::cell::RefCell::default(),
            source_facts: None,
            locals: &tlocals,
            enclosing: std::cell::OnceCell::new(),
            instantiations: std::cell::RefCell::default(),
            traits_in_scope: std::sync::Arc::default(),
            tests: None,
            file_name: &self.table.files[tm],
            printed_module: &tprinted,
            session: &session,
            fuel: self.fuel_of(tm),
            verify_tir: self.verify_tir,
            ported: None,
        };
        Some(f(&tcx, &theads))
    }

    /// A tuple template's member steps (`crates/hd_check/DESIGN.md` (trait solver) §3.9): its
    /// methods checked once in its own module, with `T` its parameter,
    /// and the bounds of each walker, describer or source a `walk`,
    /// `describe` or `build` call there chose. That check sees no tuple
    /// template's plan and keeps a memo of its own, so it never asks the
    /// plan it computes and none of its answers reach the run's memo. A
    /// template whose body has an error, which its module reports, has no
    /// plan.
    fn compute_tuple_plan(&self, template: DefId) -> Option<Arc<[MemberStep]>> {
        let names = self.names();
        let tm = self.item_module(template)?.idx();
        let tmod = self.template_mods[tm]
            .get_or_init(|| self.lower_module(tm, &mut DiagBuf::default()))
            .as_ref()?;
        let context = self.check_view([self.table.modules[tm].unit])?;
        let lookup = Lookup::new(
            &tmod.items,
            &context,
            &self.iface_index,
            hd_resolve::iface::ImportHints::Lazy(self),
        );
        let own_impls: Vec<&Item> = tmod
            .items
            .iter()
            .filter(|i| matches!(i.data, ItemData::Impl { .. }))
            .collect();
        let own_table = hd_resolve::impl_table(&names, &own_impls);
        let (universe, extra) = self.context_universe(&context);
        let arity = |d: DefId| lookup.item(d).map_or(0, |i| i.generics.len());
        let view = ImplView {
            paths: &self.paths,
            owners: self.owners(),
            own: Some(&own_table),
            units: &context,
            universe,
            extra: &extra,
            arity: &arity,
            hidden: hd_types::lookup::Unseen::default(),
            plans: None,
        };
        let memo = GlobalMemo::default();
        let src = self.src(tm);
        let theads = hd_resolve::heads(&names, &src, &self.table.modules[tm].path, false);
        let tlocals = hd_resolve::local_items(&theads);
        let tprinted = self.frame_module(&self.table.modules[tm].path);
        let tcx = BodyCx {
            names,
            src,
            scope: &tmod.scope,
            lookup: &lookup,
            impls: &view,
            global: &memo,
            solver: &TableSolver,
            closure_sources: self,
            methods: self.method_index(&lookup, &context),
            init: std::cell::RefCell::new(hd_check::init::ModuleInit::default()),
            results: std::cell::RefCell::default(),
            dbg_refs: std::cell::RefCell::default(),
            source_facts: None,
            locals: &tlocals,
            enclosing: std::cell::OnceCell::new(),
            instantiations: std::cell::RefCell::default(),
            traits_in_scope: std::sync::Arc::default(),
            tests: None,
            file_name: &self.table.files[tm],
            printed_module: &tprinted,
            session: &[],
            fuel: self.fuel_of(tm),
            verify_tir: self.verify_tir,
            ported: None,
        };
        let ItemData::Impl { methods, .. } = &lookup.item(template)?.data else {
            return None;
        };
        let bodies = hd_resolve::body_nodes(&names, &tcx.src, &theads);
        let sink = std::cell::RefCell::new(Vec::new());
        for (_, d) in methods {
            let Some(&(def, node)) = bodies.iter().find(|b| b.0 == *d) else {
                continue;
            };
            let mut scratch = DiagBuf::default();
            hd_check::body::check_tuple_template_method(&tcx, def, node, &mut scratch, &sink)
                .ok()?;
            if scratch.has_errors() {
                return None;
            }
        }
        let mut steps = sink.into_inner();
        // Two calls through one walker ask the same of each member.
        let mut seen = hd_base::HashSet::default();
        steps.retain(|s| seen.insert(s.clone()));
        Some(Arc::from(steps))
    }

    /// `ModuleFinish(m)`: writes the `check` entry and, for an analysis
    /// run, the module's separate policy-free `lint` entry. Check sections: diagnostics;
    /// meta (the module's content hash, which `prog_key` reads); the
    /// module's items; TIR, one record per body; a test run's
    /// registrations; the init summary, which `InitOrder` reads; the `dbg`
    /// references; each body's frame name (`positions`); and the fixed-callee
    /// generic call edges the unit join reads without decoding TIR.
    fn module_finish(
        &self,
        m: usize,
        key: Hash128,
        mut all_items: Vec<Item>,
        inline_sites: &HashMap<DefId, Span>,
        use_errors: bool,
    ) {
        let Some(Some(BodyOut {
            bodies,
            configured: cfg_bodies,
            diags,
            derived,
            inferred,
            summary,
            dbg,
            bindings,
            generic_edges,
            joint,
            flow,
            reach,
        })) = self.body[m].get()
        else {
            self.blocked(Stage::ModuleFinish);
            let _ = self.check[m].set(None);
            return;
        };
        let names = self.names();
        let lines = self.lines(m);
        let mut dw = Writer::default();
        diag_rows::write_rows(&mut dw, diags, &lines, |w, i| {
            write_labels(w, &self.anchor_labels(diags, i));
        });
        // Invariant 3 (`crates/hd_tir/DESIGN.md` §4.13.11): `Hole` and
        // `Poison` only where something reported an error. The error may
        // be another unit's, whose `HeaderCheck` can finish after this
        // module, so with none yet `PackageResult` decides
        // ([`Run::settle_poison`]). The entry is not stored: a stored one
        // would hide a compiler bug from the next run.
        let unexplained = (!diags.has_errors() && !use_errors && !lock(&self.diags).has_errors())
            .then(|| {
                bodies
                    .iter()
                    .find(|b| !hd_tir::ir::poison_sites(b).is_empty())
            })
            .flatten();
        if let Some(b) = unexplained {
            lock(&self.unexplained_poison).get_or_insert_with(|| names.path(b.item));
        }
        let mut content = hd_base::StableHasher::new("tir-content");
        let keep: &[Body] = if diags.has_errors() { &[] } else { bodies };
        let cfg_bodies: HashMap<usize, BuildProfile> = cfg_bodies.iter().copied().collect();
        let tw = match self.write_bodies(keep, &cfg_bodies, Some(&mut content)) {
            Ok(tw) => tw,
            Err(e) => {
                self.stage::<()>(Stage::ModuleFinish, Err(e));
                let _ = self.check[m].set(None);
                return;
            }
        };
        // A module with errors has no TIR, so no statement to order.
        let empty = hd_check::init::InitSummary::default();
        let summary = match flow {
            Some((constants, flow)) => joint::encode_flow(constants, flow, &names, &lines),
            None => encode_summary(
                if diags.has_errors() { &empty } else { summary },
                &names,
                &lines,
            ),
        };
        // The init order of a module cycle reads the summary, and the
        // program runs that order: the summary is part of the content
        // `prog_key` reads.
        let mut sh = hd_base::StableHasher::new("init-summary");
        sh.bytes(&summary);
        content.hash(sh.finish());
        // A test run's case items join the module's items, and its
        // registrations are a fifth section.
        let (case_items, regs) = match self.tests[m].get() {
            Some((i, r)) => (i.as_slice(), r.as_slice()),
            None => (&[][..], &[][..]),
        };
        all_items.extend_from_slice(case_items);
        add_derived_methods(&names, &mut all_items, derived);
        // An omitted result type or row is the inferred one in the module's
        // items, which `Collect` and the program's emission read: a body's
        // code key and its callers' hold its row's keys (`crates/hd_mono/DESIGN.md` §12.4).
        let mut by_def: HashMap<DefId, Vec<&hd_check::results::Inferred>> = HashMap::default();
        for i in inferred {
            by_def.entry(i.def).or_default().push(i);
        }
        for it in &mut all_items {
            if let Some(infs) = by_def.get(&it.def)
                && let ItemData::Fn(sig, _) | ItemData::Method { sig, .. } = &mut it.data
            {
                for inf in infs {
                    if let Some(ret) = inf.ret {
                        sig.ret = ret;
                    }
                    if let Some(row) = inf.row {
                        sig.row = row;
                    }
                    if !inf.spans.is_empty() {
                        sig.spans.clone_from(&inf.spans);
                    }
                }
            }
        }
        let mut rw = Writer::default();
        encode_regs(regs, &mut rw, &lines);
        let items = match hd_resolve::encode_items(&names, &all_items, &[], &[]) {
            Ok(x) => x,
            Err(e) => {
                self.stage::<()>(Stage::ModuleFinish, Err(e));
                let _ = self.check[m].set(None);
                return;
            }
        };
        // The link reads the declarations as well as the bodies: a trait's
        // methods are a handle's imports and a struct's fields its
        // boundary codec, and a test run's registrations pick its cases.
        // An edit to them can leave every body's TIR as it was (#316).
        let mut ih = hd_base::StableHasher::new("items");
        ih.bytes(&items);
        let items_hash = ih.finish();
        content.hash(items_hash);
        content.hash(regs_hash(regs));
        let mut meta = Writer::default();
        meta.hash(content.finish());
        meta.u8(u8::from(
            all_items
                .iter()
                .any(|i| i.sig().is_some_and(|s| self.pool.has_opaque(s.ret)))
                || keep
                    .iter()
                    .any(|b| b.ty.iter().any(|&t| self.pool.has_opaque(t))),
        ));
        let init = hd_check::default_body_def(
            &names,
            names.item(&self.table.modules[m].path, "init"),
            "init",
        );
        meta.u8(u8::from(keep.iter().any(|b| b.item == init)));
        meta.hash(items_hash);
        // cost: one location per promise in item wire order. Positions
        // are outside the content hash like dbg references below.
        let mut promises = all_items
            .iter()
            .filter(|i| i.inline() == hd_resolve::iface::INLINE_ALWAYS)
            .peekable();
        meta.u8(u8::from(promises.peek().is_some()));
        for item in promises {
            let span = inline_sites
                .get(&item.def)
                .copied()
                .unwrap_or_else(|| self.item_span(item.def, 0));
            lines.write(&mut meta, span.lo);
            lines.write(&mut meta, span.hi);
        }
        // The references to `dbg`, whichever the profile: a release build
        // reads them (`module.dbg.release`), so they stay out of the TIR
        // content hash and the entry holds one answer for every profile.
        let mut gw = Writer::default();
        gw.len_of(dbg);
        for r in dbg {
            lines.write(&mut gw, r.span.lo);
            lines.write(&mut gw, r.span.hi);
            gw.u8(u8::from(r.call));
        }
        let mut fw = Writer::default();
        let body_items: Vec<DefId> = keep.iter().map(|b| b.item).collect();
        // `fn.caller.frames`: a `@track_caller` function's frames name its
        // caller instead. One pass over the items; most modules have none.
        let tracked: hd_base::HashSet<DefId> = all_items
            .iter()
            .filter(|i| i.fn_attrs().is_some_and(|a| a.track_caller))
            .map(|i| i.def)
            .collect();
        // Each method's frame names its impl's type: the impls by item,
        // indexed in the same pass, so a method finds its impl by one
        // probe, not a scan of the module's items (#1888).
        let mut impls: HashMap<DefId, (&[hd_resolve::Generic], hd_types::Ty)> = HashMap::default();
        for i in &all_items {
            if let ItemData::Impl { self_ty, .. } = &i.data {
                impls.entry(i.def).or_insert((&i.generics, *self_ty));
            }
        }
        positions::write_frame_names(
            &mut fw,
            &self.paths,
            &body_items,
            &cfg_bodies,
            &|d| {
                let &(generics, self_ty) = impls.get(&d)?;
                Some(positions::self_type_name(&names, generics, self_ty))
            },
            &|d| tracked.contains(&d),
        );
        // Where each body's frames stand, so a later run's positions read
        // no parse (`positions::write_frame_sites`).
        if let Some(parse) = self.parse[m].get() {
            let text = &self.texts[m];
            positions::write_frame_sites(&mut fw, keep, &|node| {
                let at = positions::site(parse, text, node)?;
                Some(positions::code_line_of(lines.starts, text, at))
            });
        }
        let generic_edges = encode_generic_edges((generic_edges, joint), reach, &lines);
        let mut sections: Vec<&[u8]> = vec![
            &dw.bytes,
            &meta.bytes,
            &items,
            &tw.bytes,
            &rw.bytes,
            &summary,
            &gw.bytes,
            &fw.bytes,
            &generic_edges,
        ];
        // A REPL input's interface: its top-level bindings, which later
        // inputs read and assign (`cli.repl.declarations.bindings`), and
        // `src/lib.hd`'s, which every input whose session holds it reads
        // (`cli.repl.package.lib`). A module with errors joins no session,
        // so it binds nothing.
        let input_iface;
        if self.repl_number(m).is_some() || self.lib_module() == Some(m) {
            let keep: &[InputBinding] = if diags.has_errors() { &[] } else { bindings };
            input_iface = match encode_bindings(keep, &names) {
                Ok(x) => x,
                Err(e) => {
                    self.stage::<()>(Stage::ModuleFinish, Err(e));
                    let _ = self.check[m].set(None);
                    return;
                }
            };
            sections.push(&input_iface);
        }
        if let Some(strayed) = self.std_entry_stray(m, &all_items, bodies) {
            self.stage::<()>(
                Stage::ModuleFinish,
                Err(NotImplemented::bug(
                    Stage::ModuleFinish,
                    format!("a std module's entry holds {strayed}, which a lookup would not find"),
                )),
            );
            let _ = self.check[m].set(None);
            return;
        }
        let parses = self.parses(m) && unexplained.is_none();
        if parses {
            self.put(EntryKind::Check, key, &sections);
            self.lint_store(m, key, &lines);
        }
        lock(&self.counters)
            .modules_checked
            .push(self.table.modules[m].path.clone());
        self.report_lock().ok(Stage::ModuleFinish);
        let input = if parses {
            CheckInput::Fresh(key)
        } else {
            CheckInput::Full
        };
        // A hover or references run reads the queried module's bodies,
        // which an entry with errors leaves out: this run's copy holds
        // them, poison and all, while the stored entry stays as it is.
        if diags.has_errors() && self.rechecks_queried(m) {
            match self.write_bodies(bodies, &cfg_bodies, None) {
                Ok(all) => {
                    sections[3] = &all.bytes;
                    self.read_check(m, &sections, CheckInput::Full);
                }
                Err(e) => {
                    self.stage::<()>(Stage::ModuleFinish, Err(e));
                    let _ = self.check[m].set(None);
                }
            }
            return;
        }
        self.read_check(m, &sections, input);
    }

    /// Whether the diagnostics of module `m`'s `check` entry `sections`
    /// hold an error. Cost: one decode of that section.
    fn entry_has_errors(&self, m: usize, sections: &[impl AsRef<[u8]>]) -> bool {
        let Some(d) = sections.first() else {
            return false;
        };
        let lines = self.lines(m);
        diag_rows::read_rows(
            &mut Reader::new(d.as_ref()),
            &lines,
            FileId::from_raw(u32_of(m)),
            Code::from_name,
            |r, _| {
                let _ = read_labels(r);
            },
        )
        .is_none_or(|buf| buf.has_errors())
    }

    /// The TIR section of a `check` entry: each of `bodies` under its
    /// item's path hash, which `Collect` indexes and decodes only the
    /// ones it reaches (#49), a configured body's under its profile's.
    /// `content` hashes each key and body. Cost: one write per body.
    fn write_bodies(
        &self,
        bodies: &[Body],
        cfg_bodies: &HashMap<usize, BuildProfile>,
        mut content: Option<&mut hd_base::StableHasher>,
    ) -> Result<Writer, NotImplemented> {
        let names = self.names();
        let mut tw = Writer::default();
        tw.len_of(bodies);
        for (body_index, b) in bodies.iter().enumerate() {
            let bytes = hd_tir::wire::write_body(b, &self.pool, &self.paths, &self.syms)?;
            let canonical = names.path_hash(b.item);
            let item = cfg_bodies
                .get(&body_index)
                .map_or(canonical, |profile| cfg_body_key(canonical, *profile));
            if let Some(content) = content.as_deref_mut() {
                content.hash(item);
                content.hash(hd_tir::wire::tir_hash(&bytes));
            }
            tw.hash(item);
            tw.blob(&bytes);
        }
        Ok(tw)
    }

    /// `module.dbg.release`: a release build rejects each reference to
    /// `dbg` in the user's own code, with the call's statement deleted by
    /// the fix-it. The references are the same in every profile, so this
    /// reads them from the `check` entries here, where the profile is known,
    /// and no entry depends on it. Only a program goal builds in release
    /// (`Run::build_profile`); a test run keeps the test profile.
    fn dbg_in_release(&self) {
        if self.build_profile != BuildProfile::Release {
            return;
        }
        let std = self.table.packages.len() - 1;
        for (m, module) in self.table.modules.iter().enumerate() {
            let package = usize::from(module.package);
            if package == std || self.fetched.get(package).copied().unwrap_or(false) {
                continue;
            }
            let Some(refs) = self.dbg_refs[m].get() else {
                continue;
            };
            for r in refs {
                let what = if r.call { "call" } else { "use" };
                let msg =
                    format!("`dbg` is for debug builds; a release build rejects this {what} of it");
                let mut diags = lock(&self.diags);
                diags.error(Code::DbgInRelease, r.span, &msg);
                if r.call
                    && let Some(del) = self.statement_deletion(m, r.span)
                {
                    diags.add_fix(
                        "delete the `dbg` statement",
                        hd_diag::FixSafety::Suggestion,
                        &[(del, "")],
                    );
                }
            }
        }
    }

    /// The span to delete to remove the statement that is the call at
    /// `call`: the whole line when the statement is alone on it. `None` when
    /// the call is no statement of its own, so deleting it would change types.
    fn statement_deletion(&self, m: usize, call: Span) -> Option<Span> {
        let src = self.src(m);
        let stmt = src.root().descendants().find(|n| {
            n.kind() == hd_syntax::SyntaxKind::ExprStmt
                && n.children().next().is_some_and(|c| src.span(c) == call)
        })?;
        let span = src.span(stmt);
        let text = self.texts[m].as_bytes();
        let (mut lo, mut hi) = (span.lo as usize, span.hi as usize);
        let line = text[..lo]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let alone_before = text[line..lo].iter().all(|b| matches!(b, b' ' | b'\t'));
        let rest = text[hi..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(text.len() - hi);
        let alone_after = text[hi..hi + rest]
            .iter()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r'));
        if alone_before && alone_after {
            lo = line;
            hi = (hi + rest + 1).min(text.len());
        }
        Some(Span {
            file: span.file,
            lo: u32_of(lo),
            hi: u32_of(hi),
        })
    }

    /// Reads diagnostics and the meta section; the rest waits for `Collect`.
    fn read_check(&self, m: usize, sections: &[impl AsRef<[u8]>], input: CheckInput) {
        self.keep_input(
            m,
            |e| &mut e.check,
            || {
                sections
                    .iter()
                    .map(|section| section.as_ref().to_vec())
                    .collect()
            },
        );
        let (Some(d), Some(meta)) = (sections.first(), sections.get(1)) else {
            let _ = self.check[m].set(None);
            return;
        };
        let lines = self.lines(m);
        let file = FileId::from_raw(u32_of(m));
        let Some(buf) = diag_rows::read_rows(
            &mut Reader::new(d.as_ref()),
            &lines,
            file,
            Code::from_name,
            |r, buf| {
                for label in read_labels(r) {
                    if let Some(span) = self.place_label(&label) {
                        buf.add_label(span, &label.message);
                    }
                }
            },
        ) else {
            let _ = self.check[m].set(None);
            return;
        };
        // A module that does not parse has its parse errors besides.
        let has_errors = buf.has_errors() || !self.parses(m);
        lock(&self.diags).append(&buf);
        let regs = sections
            .get(4)
            .map_or_default(|b| decode_regs(&mut Reader::new(b.as_ref()), &lines));
        let _ = self.regs[m].set(regs);
        let mut dbg = Vec::new();
        if let Some(b) = sections.get(6) {
            let mut r = Reader::new(b.as_ref());
            for _ in 0..r.count() {
                let (lo, hi) = (lines.read(&mut r), lines.read(&mut r));
                let call = r.u8() != 0;
                dbg.push(hd_check::DbgRef {
                    span: Span { file, lo, hi },
                    call,
                });
            }
        }
        let _ = self.dbg_refs[m].set(dbg);
        if let Some(b) = sections.get(9) {
            let bindings = decode_bindings(b.as_ref(), &self.names()).unwrap_or_default();
            let _ = self.input_bindings[m].set(bindings);
        }
        let Some((generic_edges, joint, reach)) = sections
            .get(8)
            .and_then(|b| decode_generic_edges(b.as_ref(), &lines, file))
        else {
            let _ = self.check[m].set(None);
            return;
        };
        let mut meta_reader = Reader::new(meta.as_ref());
        let content = meta_reader.hash();
        let has_opaque = !meta_reader.at_end() && meta_reader.u8() != 0;
        let has_init = !meta_reader.at_end() && meta_reader.u8() != 0;
        // The items section's hash, which the content holds: no reader
        // past the content needs it (#3342).
        if !meta_reader.at_end() {
            meta_reader.hash();
        }
        let has_inline_always = !meta_reader.at_end() && meta_reader.u8() != 0;
        // Like rustc's should_codegen, gate the work on the requested output.
        // Fresh bodies recorded closure origins during checking. A fetched
        // entry still supplies those locations to other modules' diagnostics.
        // Cost: skip joining and retaining all section bytes for a fresh row.
        let retain = match input {
            CheckInput::Row => false,
            CheckInput::Full => true,
            CheckInput::Fresh(key) | CheckInput::Fetched(key) => {
                let row = self.record_row(m, key, sections, has_opaque, has_inline_always);
                !row || matches!(input, CheckInput::Fetched(_))
                    || self.check_output == CheckOutput::DiagnosticsAndPositions
                    || self.queried(m)
            }
        };
        let _ = self.check[m].set(Some(CheckOut {
            entry: retain.then(|| Arc::from(join_sections(sections))),
            closure_sources: OnceLock::new(),
            summary: sections.get(5).map_or(&[][..], AsRef::as_ref).into(),
            content,
            has_errors,
            generic_edges,
            joint,
            reach,
            has_opaque,
            has_init,
            inline_offset: if has_inline_always {
                meta_reader.pos()
            } else {
                0
            },
        }));
    }

    /// Records module `m`'s row from its stored entry's `sections`, unless
    /// a step after the module checks reads the whole entry: the
    /// `@inline(.Always)` and hidden-result checks read their modules'
    /// items and bodies, the entry capabilities an entry or test module's
    /// items. These facts are functions of the check key, so a module
    /// whose key matches a row needs no entry; a check run collects no
    /// program.
    fn record_row(
        &self,
        m: usize,
        key: Hash128,
        sections: &[impl AsRef<[u8]>],
        has_opaque: bool,
        has_inline_always: bool,
    ) -> bool {
        let regs = self.regs[m].get().map_or(&[][..], Vec::as_slice);
        if !self.analyze()
            || has_opaque
            || has_inline_always
            || self.capabilities_read(m, regs)
            || self.c_tables_read(m)
        {
            return false;
        }
        let source = self.skim_of(m).file.source_hash;
        self.rows.record(m, key, source, sections);
        true
    }

    /// Whether `hd build`'s C tables read module `m`'s items: a module of
    /// the root package that declares a host trait its manifest binds to a
    /// C provider ([`Run::c_header_tables`]). It holds on every run, not only
    /// one that asks for the tables, so no run leaves such a module only
    /// its row. Cost: the declaring modules once per run, then one lookup.
    fn c_tables_read(&self, m: usize) -> bool {
        let module = &self.table.modules[m];
        if module.package != 0 {
            return false;
        }
        let declaring = self.c_modules.get_or_init(|| {
            self.host_packages
                .iter()
                .find(|p| p.package == 0)
                .and_then(|p| p.declarations.as_ref())
                .and_then(|d| d.providers.as_deref())
                .unwrap_or_default()
                .iter()
                .filter(|e| e.binds_c())
                .map(|e| {
                    e.trait_path
                        .rsplit_once('.')
                        .map_or("", |(module, _)| module)
                        .to_owned()
                })
                .collect()
        });
        if declaring.is_empty() {
            return false;
        }
        let relative = module
            .path
            .strip_prefix(self.table.roots[0].as_str())
            .unwrap_or("")
            .trim_start_matches('.');
        declaring.contains(relative)
    }

    /// Whether the entry capabilities read module `m`'s items: an entry
    /// module's or one with test bodies, of the root package.
    fn capabilities_read(&self, m: usize, regs: &[hd_check::tests::TestReg]) -> bool {
        let module = &self.table.modules[m];
        module.package == 0
            && (self.entry_module(m) && module.role != Role::Test
                || regs.iter().any(|r| r.body.is_some()))
    }

    /// Checks the promises of `@inline(.Always)` after every module body is
    /// available, including cache hits. Local body restrictions and cycles
    /// are package facts rather than inputs to a module's cached check.
    fn inline_inputs(&self) {
        let mut items = HashMap::default();
        let mut bodies: HashMap<DefId, Body> = HashMap::default();
        let mut configured: HashMap<Hash128, Option<DefId>> = HashMap::default();
        for (m, checked) in self.check.iter().enumerate() {
            // std as a dependency: its own build checked these promises, and
            // nothing in std calls out of std, so no cycle passes through it.
            let package = self.table.modules[m].package;
            if package != 0 && self.table.identities[usize::from(package)] == "std" {
                continue;
            }
            let Some(Some(checked)) = checked.get() else {
                continue;
            };
            if checked.has_errors || checked.inline_offset == 0 {
                continue;
            }
            let Some((entry, sections)) = checked.entry.as_deref().and_then(entry_sections) else {
                continue;
            };
            let mut wanted: HashSet<Hash128> = HashSet::default();
            if let Some(decoded) = sections
                .get(2)
                .and_then(|bytes| hd_resolve::decode_items(&self.names(), bytes))
            {
                for item in decoded.0.iter().filter(|item| item.configured()) {
                    let canonical = self.names().path_hash(item.def);
                    configured.insert(
                        cfg_body_key(canonical, BuildProfile::Checked),
                        (self.build_profile == BuildProfile::Checked).then_some(item.def),
                    );
                    configured.insert(
                        cfg_body_key(canonical, BuildProfile::Release),
                        (self.build_profile == BuildProfile::Release).then_some(item.def),
                    );
                }
                let mut sites = Reader::new(&sections[1][checked.inline_offset..]);
                let lines = self.lines(m);
                for item in decoded
                    .0
                    .into_iter()
                    .filter(|item| item.inline() == hd_resolve::iface::INLINE_ALWAYS)
                {
                    let canonical = self.names().path_hash(item.def);
                    wanted.insert(canonical);
                    if item.configured() {
                        wanted.insert(cfg_body_key(canonical, BuildProfile::Checked));
                        wanted.insert(cfg_body_key(canonical, BuildProfile::Release));
                    }
                    let span = if sites.at_end() {
                        // Older cache entries lack the decorator location.
                        self.item_span(item.def, 0)
                    } else {
                        Span {
                            file: self.table.modules[m].file,
                            lo: lines.read(&mut sites),
                            hi: lines.read(&mut sites),
                        }
                    };
                    items.insert(item.def, (item, span));
                }
            }
            if wanted.is_empty() {
                continue;
            }
            let Some(index) = body_index(entry) else {
                continue;
            };
            for (key, at) in index {
                // Only the always-inline functions' bodies are read below.
                if !wanted.contains(&key) {
                    continue;
                }
                let selected = match configured.get(&key) {
                    Some(Some(def)) => Some(*def),
                    Some(None) => continue,
                    None => None,
                };
                if let Some(body) =
                    hd_tir::wire::read_body(&entry[at], &self.pool, &self.paths, &self.syms)
                {
                    bodies.insert(selected.unwrap_or(body.item), body);
                }
            }
        }

        hd_check::package::check_inline_always(&items, &bodies, &mut lock(&self.diags));
    }

    /// Recompute hidden-type equations after module checks, including cache
    /// hits, without adding body dependencies to any caller's check key.
    fn opaque_inputs(&self) {
        let mut facts = HashMap::default();
        for (m, checked) in self.check.iter().enumerate() {
            let Some(Some(checked)) = checked.get() else {
                continue;
            };
            if checked.has_errors || !checked.has_opaque {
                continue;
            }
            let Some((entry, sections)) = checked.entry.as_deref().and_then(entry_sections) else {
                continue;
            };
            let Some(items) = sections
                .get(2)
                .and_then(|b| hd_resolve::decode_items(&self.names(), b))
            else {
                continue;
            };
            let declared: HashMap<_, _> = items
                .0
                .iter()
                .filter_map(|i| i.sig().map(|s| (i.def, s.ret)))
                .collect();
            let Some(index) = body_index(entry) else {
                continue;
            };
            for (_, at) in index {
                let Some(body) =
                    hd_tir::wire::read_body(&entry[at], &self.pool, &self.paths, &self.syms)
                else {
                    continue;
                };
                for f in
                    hd_mono::opaque::facts(&self.pool, &body, declared.get(&body.item).copied())
                {
                    facts.insert(
                        (body.item, f.site),
                        (f, self.src(m).span(self.parse_of(m).tree.node(f.syn))),
                    );
                }
            }
        }
        hd_check::package::check_opaque_cycles(&self.pool, &facts, &mut lock(&self.diags));
    }

    /// The checks of several modules together, of what this checker found of
    /// each.
    fn rust_joins(&self) {
        self.inline_inputs();
        self.opaque_inputs();
        // Recompute the unit graph from current module summaries, including
        // cache hits. Its verdict is never cached under one module's key.
        let mut unit_edges: BTreeMap<usize, Vec<&hd_check::inst_cycles::Edge>> = BTreeMap::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            if module.package == 0
                && self.builds_module(m)
                && let Some(Some(check)) = self.check[m].get()
            {
                unit_edges
                    .entry(module.unit.idx())
                    .or_default()
                    .extend(&check.generic_edges);
            }
        }
        for edges in unit_edges.values() {
            hd_check::inst_cycles::growing_cycles(edges, &mut lock(&self.diags));
        }
        // The package's crossing closures against its whole call graph
        // (`fn.crossing.global`), cache hits included.
        let reach: Vec<&hd_check::crossing::Reach> = (0..self.table.modules.len())
            .filter(|&m| self.table.modules[m].package == 0 && self.builds_module(m))
            .filter_map(|m| self.check[m].get().and_then(Option::as_ref))
            .map(|c| &c.reach)
            .collect();
        hd_check::crossing::join(&reach, &mut lock(&self.diags));
    }

    #[inline(never)]
    fn package_result(&self, sp: &dyn Spawn) {
        self.report_lock().ok(Stage::PackageResult);
        if self.metadata_only {
            return;
        }
        self.settle_poison();
        if selfhost::checks() {
            self.unit_errors();
            self.crossing_errors();
        } else {
            self.rust_joins();
        }
        // `InitOrder(F)` reads the init summaries of the unit's modules,
        // so it runs once they are checked.
        let kept = self.kept.get();
        let units: Vec<usize> = (0..self.table.units.len())
            .filter(|f| !kept.is_some_and(|k| k[*f]) && self.builds(UnitId::from_raw(u32_of(*f))))
            .collect();
        // Coherence and every unit's init order are parts of one `graph`
        // entry: a hit runs neither. Coherence runs here, after every
        // interface and check, so the entry's key holds both kinds of part.
        let orders: Vec<TaskId> = if self.graph_hit(&units) {
            Vec::new()
        } else {
            let mut t = vec![sp.add(TaskKind::Coherence, &[])];
            t.extend(
                units
                    .iter()
                    .map(|f| sp.add(TaskKind::InitOrder(u32_of(*f)), &[])),
            );
            t
        };
        self.dbg_in_release();
        self.lint_dbg_in_dependencies();
        match &self.goal {
            Goal::Program { .. }
            | Goal::ReplInput { .. }
            | Goal::Tests { .. }
            | Goal::Scenario { .. }
            | Goal::Fixture { .. }
            | Goal::Engine => {
                // A run with a query (`hd lsp`, the REPL's completion)
                // answers it from the checks and builds no program.
                if !lock(&self.diags).has_errors() && self.query.is_none() {
                    sp.add(TaskKind::Ext(ExtTask::Collect), &orders);
                }
            }
            Goal::Analyze | Goal::CheckTests => {
                self.report_lock().not_implemented(
                    Stage::Collect,
                    "no program root: a library package needs a test plan (§13.1)",
                );
                for s in [Stage::Emit, Stage::Link, Stage::Precompile, Stage::Run] {
                    self.blocked(s);
                }
            }
        }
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
            let decoded = hd_resolve::decode_lazy_in(&names, Arc::clone(entry), range)?.0;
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
        let mut impl_rows = HashMap::default();
        let mut members = Vec::new();
        for f in 0..self.table.units.len() {
            let fid = UnitId::from_raw(u32_of(f));
            let Some(fi) = self.unit_impls(fid) else {
                continue;
            };
            for (row, d) in fi.table.def.iter().enumerate() {
                impl_rows.insert(
                    *d,
                    ImplRef {
                        module: unit_table(fid),
                        row: u32_of(row),
                    },
                );
            }
            if fi.in_universe() {
                members.push((fid, fi));
            }
        }
        // A `tests:` block's impls are in its module's test-role entry but
        // in no unit interface, which is built without test code.
        let test_impls: Vec<&Item> = test_role_impls
            .iter()
            .filter(|d| !impl_rows.contains_key(*d))
            .filter_map(|d| items.get(*d))
            .collect();
        let test_impls = hd_resolve::impl_table(&names, &test_impls);
        for (row, d) in test_impls.def.iter().enumerate() {
            impl_rows.insert(
                *d,
                ImplRef {
                    module: OWN_TABLE,
                    row: u32_of(row),
                },
            );
        }
        // A module cycle's runs that split a module's init: one body per
        // run (`module.init.cycle.step`).
        for cycles in self.init_runs.iter().filter_map(OnceLock::get) {
            for runs in cycles {
                let per_module = runs_per_module(runs);
                for r in runs {
                    let init =
                        hd_check::default_body_def(&names, names.item(&r.module, "init"), "init");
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
                    let body = hd_check::init::init_segment(whole, def, r.insts.clone());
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
        let roots: Vec<_> = members.iter().map(|(unit, _)| *unit).collect();
        let metadata = self.context_metadata(&roots, None)?;
        let (universe, extra) = self.metadata_universe(&metadata);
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
            impl_rows,
            universe,
            extra,
            test_impls,
            closure_reprs: Mutex::new(HashMap::default()),
            drop_defs: OnceLock::new(),
            probes: Mutex::default(),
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
    fn std_entry_stray(&self, m: usize, items: &[Item], bodies: &[Body]) -> Option<String> {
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
            self.render_own(p, def, 0, body, false);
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
        self.owned_bottom_up(p, (def, TyList::EMPTY));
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
                let (owned, reads) = own::reading(|| self.own_body(p, raw.clone(), *hash));
                if let (Some(key), Some(owned)) = (key, &owned) {
                    named = self.store_owned(p, (def, TyList::EMPTY), key, owned, reads);
                }
                owned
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
    /// (`hd_tir::ir::lift`), renders as `path#sub`.
    fn render_own(&self, p: &ProgramTables, def: DefId, sub: u16, body: &Body, settled: bool) {
        let item = self.names().path(def);
        if !self.renders_tir(&item) {
            return;
        }
        let path = if sub == 0 {
            item
        } else {
            format!("{item}#{sub}")
        };
        if !settled && lock(&self.own_text).contains_key(&path) {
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
        let text = hd_check::render(&names, body, &fields);
        // The function values each call may keep (`hd_tir::own::kept_args`).
        let mut kept = Vec::new();
        // The shared locals that may live in frame slots (`CaptureMode::Frame`).
        let cells: Vec<u32> = (body.cap_local.iter().zip(&body.cap_mode))
            .filter(|(_, m)| **m == hd_tir::ir::CaptureMode::Frame)
            .map(|(l, _)| l.raw())
            .collect();
        self.with_env(p, |cx| hd_tir::own::kept_args(body, cx, &mut kept));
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
                hash = self.simd_reference_calls(&mut body, hash, items);
                if self.fetched[usize::from(self.table.modules[*m].package)] {
                    let sites = items.is_some_and(|items| {
                        dbg::foreign_sites(&mut body, |def| {
                            items
                                .get(def)
                                .and_then(Item::fn_attrs)
                                .is_some_and(hd_resolve::FnAttrs::takes_site)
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
                let root =
                    hd_check::default_body_def(&names, names.item(&entry_module, "init"), "init");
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
        let init_of = |m: &str| hd_check::default_body_def(&names, names.item(m, "init"), "init");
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
                self.own_program(p, env, &mut out);
                let _ = self.collect.set(Box::new(out));
            }
            sp.add(TaskKind::Ext(ExtTask::Link), &[]);
        });
    }

    /// The collection of a program whose roots are `roots` (and, for a
    /// script, its init `root`): every init their modules reach, their
    /// report functions, host providers and the runtime's items, collected
    /// from `root` (`hd_mono::collect`). `None` once a stop is reported.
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
        let init_of = |m: &str| hd_check::default_body_def(&names, names.item(m, "init"), "init");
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
        for d in std::iter::once(root)
            .chain(roots.iter().map(|(d, _)| *d))
            .chain(all_inits.iter().copied())
        {
            for key in env.row_keys(d, TyList::EMPTY) {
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
        let collected = hd_mono::collect(
            &self.pool,
            env,
            &TableSolver,
            root,
            &all_inits,
            &extra.roots,
            self.session.is_some(),
            // A REPL input's tables serve later inputs' calls too, as
            // the link's open world does (`hd_wasm` `Facts::open_world`).
            self.session.is_some() || matches!(self.goal, Goal::ReplInput { .. }),
            self.planner,
        );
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
            let body = |id: hd_base::InstId| {
                let item = c.table.item[id.idx()];
                c.instance_bodies
                    .get(&id)
                    .map(AsRef::as_ref)
                    .or_else(|| c.supplied_body(&self.pool, item, c.table.args[id.idx()]))
                    .or_else(|| self.body_of(p, item).map(|b| &b.0))
            };
            let _span = phase("link: own program");
            env.own_program(&hd_opt::whole::Instances {
                table: &c.table,
                order: &full.order,
                body: &body,
            });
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
                    .decide_lending(&|item, args| env.decided_lent_mask(env.node(item, args)));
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
            let mut layouts = Vec::new();
            for (m, data) in self
                .table
                .modules
                .iter()
                .enumerate()
                .filter(|(_, m)| paths.contains(&m.path))
            {
                let src = self.src(m);
                for head in hd_resolve::heads(&names, &src, &data.path, false) {
                    let Some(item) = p.items.get(head.def) else {
                        continue;
                    };
                    if !matches!(item.data, ItemData::Struct(_, _)) || !item.generics.is_empty() {
                        continue;
                    }
                    let ty = self
                        .pool
                        .intern_ty(&TyData::Adt(AdtId::Declared(head.def), TyList::EMPTY));
                    let Some(layout) = self.stage(
                        Stage::Collect,
                        hd_wasm::views::inspect_layout(&self.pool, env, ty),
                    ) else {
                        return;
                    };
                    let span = src.span(head.node);
                    layouts.push(FixtureLayout {
                        item: names.path(head.def),
                        file: self.table.files[data.file.idx()].clone(),
                        lo: span.lo,
                        hi: span.hi,
                        layout,
                    });
                }
            }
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
            let init_of =
                |m: &str| hd_check::default_body_def(&names, names.item(m, "init"), "init");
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
            let result = hd_mono::collect_fixtures(
                &self.pool,
                env,
                &TableSolver,
                &inits,
                &roots,
                self.planner,
            );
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
                // instance (`hd_tir::ir::lift`): its checker's body names it.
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
            self.own_program(p, env, &mut out);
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
    /// case also gets the host capability traits of the default profile
    /// (`module.testing.integration-row`, `module.profile.default`), as the
    /// host ABI table lists them. The kind decides (`module.testing.kind-decides`).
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
            defs.extend(hd_host_abi::TABLE.iter().filter_map(|entry| {
                let path = hd_host_abi::public_provider_path(entry);
                let (owner, name) = path.rsplit_once('.')?;
                Some(names.item(owner, name))
            }));
        }
        defs
    }

    /// The row of [`Self::runner_keys`].
    fn test_profile(&self, m: usize) -> hd_types::RowId {
        let keys = (self.runner_keys(m).into_iter())
            .map(|def| self.pool.bare_trait(def))
            .collect();
        self.pool.row(&hd_types::RowData {
            keys,
            params: vec![],
        })
    }

    /// The selected registrations of a test run, in content order: module
    /// order, then registration order (§19.2). `--filter` keeps the names
    /// that contain it (`cli.test.filter`), and an `it_each` call whose row
    /// names `name[i]` may contain it.
    fn test_plan(&self) -> Vec<(usize, hd_check::tests::TestReg)> {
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
    /// The C table of each root-package host trait bound to a C provider,
    /// from the checked signatures of its module's items, through the
    /// mapping the checker held it to (`hd_check::header::c_param`,
    /// `c_result`). Only a root-package module that names such a trait in
    /// its manifest's `[host]` is decoded, and a trait with a refused row
    /// has no table.
    ///
    /// Cost: one decode of each such module's items, then one visit per
    /// method and parameter of each C-bound trait.
    fn c_header_tables(&self) -> Vec<(String, String, hd_host_abi::c::Table)> {
        let Some(declarations) = self
            .host_packages
            .iter()
            .find(|p| p.package == 0)
            .and_then(|p| p.declarations.as_ref())
        else {
            return Vec::new();
        };
        let bound: BTreeMap<&str, &str> = declarations
            .providers
            .iter()
            .flatten()
            .filter_map(|e| Some((e.trait_path.as_str(), e.c.as_deref()?)))
            .collect();
        if bound.is_empty() {
            return Vec::new();
        }
        let root = &self.table.roots[0];
        let names = self.names();
        let mut out = Vec::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            if module.package != 0 {
                continue;
            }
            let relative = module
                .path
                .strip_prefix(root.as_str())
                .unwrap_or("")
                .trim_start_matches('.');
            let prefix = if relative.is_empty() {
                String::new()
            } else {
                format!("{relative}.")
            };
            if !self.c_tables_read(m) {
                continue;
            }
            let Some(Some(checked)) = self.check[m].get() else {
                continue;
            };
            let Some(items) = checked
                .entry
                .as_deref()
                .and_then(split_sections)
                .and_then(|sections| sections.get(2).copied())
                .and_then(|b| hd_resolve::decode_items(&names, b))
            else {
                continue;
            };
            let by_def: HashMap<DefId, &hd_resolve::Item> =
                items.0.iter().map(|i| (i.def, i)).collect();
            // An item of this module, or of a root-package unit's
            // interface: a handle trait a C method returns is public, so
            // its unit exports it.
            let item_of = |def: DefId| -> Option<hd_resolve::Item> {
                if let Some(item) = by_def.get(&def) {
                    return Some((*item).clone());
                }
                self.table
                    .units
                    .iter()
                    .filter(|u| u.package == 0)
                    .find_map(|u| {
                        let iface = self.iface_of(u.id)?;
                        let &at = iface.by_def.get(&def)?;
                        iface.items.get(at).cloned()
                    })
            };
            for item in &items.0 {
                let ItemData::Trait(_) = &item.data else {
                    continue;
                };
                let trait_name = names.path(item.def);
                let trait_name = trait_name.rsplit(['.', '/']).next().unwrap_or("");
                let path = format!("{prefix}{trait_name}");
                let Some(&library) = bound.get(path.as_str()) else {
                    continue;
                };
                // The root, then each handle trait its methods return
                // (`module.host.package.c-handles`), from the same library.
                let mut todo = vec![(item.def, false)];
                let mut seen: HashSet<DefId> = [item.def].into_iter().collect();
                while let Some((def, handle)) = todo.pop() {
                    let Some(identity) = self.package_trait_identity(def).map(|(_, i)| i) else {
                        continue;
                    };
                    let Some((table, handles)) = c_table_of_items(&names, def, &item_of, handle)
                    else {
                        continue;
                    };
                    for h in handles {
                        if seen.insert(h) {
                            todo.push((h, true));
                        }
                    }
                    out.push((
                        identity.trait_path.clone(),
                        library.to_owned(),
                        hd_host_abi::c::Table {
                            module: hd_wasm::package_module(&identity, handle),
                            ..table
                        },
                    ));
                }
            }
        }
        out.sort_stable_by(|a, b| a.0.cmp(&b.0));
        out
    }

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
                .and_then(|b| hd_resolve::decode_items(&names, b))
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
                    let init = hd_check::default_body_def(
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
        let names = self.names();
        let module = &self.table.modules[m];
        let src = self.src(m);
        let span = |node| {
            let s = src.span(node);
            (s.lo, s.hi)
        };
        let main = names.item(&module.path, "main");
        let facts = skims::EntryFacts {
            main: hd_resolve::heads(&names, &src, &module.path, false)
                .into_iter()
                .find(|h| h.def == main)
                .map(|head| {
                    let row =
                        hd_resolve::Src::child(head.node, hd_syntax::SyntaxKind::RequirementRow);
                    (span(head.node), row.map(span))
                }),
            init: hd_check::init::init_statements(&src)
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
        self.with_env(p, |env| env.init_keys(def))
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
        let &at = self.host_index.declared.get(&path)?;
        self.host_packages[at].trait_identity(&path.1)
    }

    /// The `c` library of the package host trait `d`'s `[host]` entry, when
    /// it names one (`cli.host.c.file`). Cost: building `d`'s trait path,
    /// then one probe of the run's index.
    fn package_host_library(&self, d: DefId) -> Option<String> {
        let key = self.package_trait_path(d)?;
        self.host_index.library.get(&key).cloned()
    }

    /// The path of a C-bound root trait of `near`'s package whose entry
    /// symbol is `LIBRARY_NAME` (`cli.host.c.handle-entry`). Cost: one
    /// probe of the run's index.
    fn c_root_named(&self, near: DefId, library: &str, name: &str) -> Option<String> {
        let package = self.table.modules[self.item_module(near)?.idx()].package;
        self.host_index
            .by_entry
            .get(&(package, library.to_owned(), name.to_owned()))
            .cloned()
    }

    /// Whether the package host trait `d`'s `[host]` entry names a C
    /// provider (`module.host.package.c-types`). Cost: building `d`'s
    /// trait path, then one probe of the run's index (`host_index`).
    fn package_host_c(&self, d: DefId) -> bool {
        self.package_trait_path(d)
            .is_some_and(|key| self.host_index.library.contains_key(&key))
    }

    /// `d`'s package and its path inside that package, as `[host]` names it.
    fn package_trait_path(&self, d: DefId) -> Option<(u16, String)> {
        let module = &self.table.modules[self.item_module(d)?.idx()];
        let package = module.package;
        let root = &self.table.roots[usize::from(package)];
        let full = self.names().path(d).replace('/', ".");
        Some((package, full.strip_prefix(&format!("{root}."))?.to_owned()))
    }

    /// The C table of each package host trait whose `[host]` entry names a
    /// C provider, and of each handle trait such a trait returns
    /// (`module.host.package.c-handles`), by trait: each method in
    /// declaration order, with its C value table rows
    /// (`hd_check::header::c_param`, `c_result`, the mapping the checker
    /// held the trait to). A trait with a row the checker refused has none;
    /// its error stops the build. Cost: one pass over the host entries, then
    /// one visit per method and parameter of each table's trait.
    fn c_link_tables(
        &self,
        env: &dyn hd_mono::ProgramEnv,
    ) -> HashMap<DefId, hd_host_abi::c::Table> {
        let names = self.names();
        let name = |def: DefId| {
            let path = names.path(def);
            path.rsplit(['.', '/']).next().unwrap_or("").to_owned()
        };
        let mut todo: Vec<(DefId, bool)> = Vec::new();
        for package in &self.host_packages {
            let root = &self.table.roots[usize::from(package.package)];
            for entry in package
                .declarations
                .iter()
                .flat_map(|d| d.providers.iter().flatten())
                .filter(|e| e.binds_c())
            {
                let (module, trait_name) = match entry.trait_path.rsplit_once('.') {
                    Some((module, trait_name)) => (format!("{root}.{module}"), trait_name),
                    None => (root.clone(), entry.trait_path.as_str()),
                };
                let def = names.item(&module, trait_name);
                if self.package_host_c(def) {
                    todo.push((def, false));
                }
            }
        }
        let mut out = HashMap::default();
        while let Some((d, handle)) = todo.pop() {
            if out.contains_key(&d) {
                continue;
            }
            let Some((_, identity)) = self.package_trait_identity(d) else {
                continue;
            };
            let mut methods = Vec::new();
            let mut handles = Vec::new();
            let built = env.trait_methods(d).into_iter().try_for_each(|m| {
                let suspends = env.suspends(m);
                let params = env.params(m)?;
                let spans = env.c_spans(m);
                let names_of = env.parameter_names(m).unwrap_or_default();
                let params = params
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(k, t)| {
                        let span = spans
                            .iter()
                            .find(|(p, _)| usize::from(*p) == k)
                            .map(|&(_, e)| e);
                        let row = hd_check::header::c_param(&names, *t, suspends, span).ok()?;
                        Some((names_of.get(k).cloned().unwrap_or_else(|| "_".into()), row))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let ret = env.ret(m)?;
                let result = hd_check::header::c_result(&names, ret, suspends).ok()?;
                if let hd_host_abi::c::Ret::Handle(_) = result {
                    handles.extend(hd_check::header::c_handle(&names, ret));
                }
                methods.push(hd_host_abi::c::Method {
                    name: name(m),
                    params,
                    result,
                    suspends,
                });
                Some(())
            });
            if built.is_none() {
                continue;
            }
            todo.extend(handles.into_iter().map(|h| (h, true)));
            out.insert(
                d,
                hd_host_abi::c::Table {
                    module: hd_wasm::package_module(&identity, handle),
                    trait_name: name(d),
                    handle,
                    methods,
                },
            );
        }
        out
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

    /// The whole-program ownership pass over collection's output `out`
    /// (`Env::own_program`), then how each call passes its arguments,
    /// decided once and put on the call
    /// (`hd_mono::Collected::decide_lending`): the link reads nothing else.
    fn own_program(&self, p: &ProgramTables, env: &Env<'_>, out: &mut CollectOut) {
        {
            let c = &out.collected;
            let body = |id: hd_base::InstId| {
                let item = c.table.item[id.idx()];
                c.instance_bodies
                    .get(&id)
                    .map(AsRef::as_ref)
                    .or_else(|| c.supplied_body(&self.pool, item, c.table.args[id.idx()]))
                    .or_else(|| self.body_of(p, item).map(|b| &b.0))
            };
            let _span = phase("link: own program");
            env.own_program(&hd_opt::whole::Instances {
                table: &c.table,
                order: &out.order,
                body: &body,
            });
        }
        out.collected
            .decide_lending(&|item, args| env.decided_lent_mask(env.node(item, args)));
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
            let collected = |id: hd_base::InstId| {
                let item = c.collected.table.item[id.idx()];
                let args = c.collected.table.args[id.idx()];
                c.collected
                    .instance_bodies
                    .get(&id)
                    .map(AsRef::as_ref)
                    .or_else(|| c.collected.supplied_body(&self.pool, item, args))
                    .or_else(|| self.body_of(p, item).map(|b| &b.0))
            };
            // Each instance body with its final storage rows, once emission's
            // input exists (`hd_wasm::settled`).
            let settled = OnceLock::<hd_wasm::Settled>::new();
            let body = |id| {
                settled
                    .get()
                    .and_then(|s| s.bodies.get(&id).map(AsRef::as_ref))
                    .or_else(|| collected(id))
            };
            let boundary = |id| settled.get().and_then(|s| s.boundaries.get(&id)).cloned();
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
                    // init body, and `hd_mono::collect` pushes every init's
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
                        let runtime = names.module(hd_resolve::known::RUNTIME_MODULE);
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
            let package_trait = |d| self.package_trait_identity(d);
            let package_host = |d| self.package_host_identity(d);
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
            let package_trait = |d| package_trait(d).map(|(_, identity)| identity);
            let package_selectors = |d| self.package_host_selectors(d);
            let c_tables = self.c_link_tables(env);
            let package_c = |d| c_tables.get(&d).cloned();
            // The entry poll creates the contract roots from its requirement
            // row. A returned handle and an unused declaration are not roots.
            // Resolve bridges exactly as rt::root_provider does. One probe
            // per row key, no work for fixed targets or host-free packages.
            let features = if self.host_contract_key.is_some()
                && self.features != HostTargets::fixed(self.features.default)
            {
                let roots = entry.provider_roots();
                self.features.for_module(
                    roots
                        .into_iter()
                        .flat_map(|def| env.row_keys(def, TyList::EMPTY))
                        .filter_map(|key| {
                            let wire = env.host_bridge(key).map_or(key, |bridge| bridge.wire);
                            let (def, _) = self.pool.trait_value_parts(wire);
                            self.host_index
                                .declared
                                .get(&self.package_trait_path(def)?)?;
                            Some(c_tables.contains_key(&def))
                        }),
                )
            } else {
                self.features.default
            };
            let link_units = self.link_units(p, env, &body);
            let instances = hd_opt::whole::Instances {
                table: &c.collected.table,
                order: &c.order,
                body: &body,
            };
            let mutation_targets = || hd_opt::whole::mutation_targets(&self.pool, env, &instances);
            let coinductive_flags =
                hd_opt::whole::coinductive_flags(env, &instances, &c.collected.calls);
            let ready = hd_opt::whole::completes_at_once(env, &instances, &c.collected, &|item| {
                entry.held(item).is_some()
            });
            let ready = self.stage(Stage::Collect, ready)?;
            // How each type counts and its shape, once per run
            // (`hd_layout::shims`). The answers are read under a shared
            // lock; a miss computes under the memo's lock.
            let counts = Mutex::new(
                HashMap::<hd_layout::shims::Portion, hd_layout::shims::Counts>::default(),
            );
            let answers = std::sync::RwLock::new(ShimAnswers::default());
            let shim = |t: Ty, portion: hd_layout::shims::Portion| {
                let answer = || {
                    answers
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .get(&(t, portion))
                        .copied()
                };
                if let Some(got) = answer() {
                    return Ok(got);
                }
                let mut all = counts
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                // Another thread may have made it while this one waited.
                if let Some(got) = answer() {
                    return Ok(got);
                }
                let counts = all
                    .entry(portion)
                    .or_insert_with(|| hd_layout::shims::Counts::new(portion));
                let made = (
                    counts.of(&self.pool, env, t)?,
                    counts.shape(&self.pool, env, t)?,
                );
                answers
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert((t, portion), made);
                Ok(made)
            };
            let link_syms = self.paths.symbols();
            let ported = selfhost::Emit {
                pool: &self.pool,
                paths: &self.paths,
                syms: &link_syms,
            };
            let input = hd_wasm::Input {
                pool: &self.pool,
                env,
                shim: &shim,
                shim_items: (self.known.retain_value, self.known.release_value),
                path: &path,
                data_rank: &data_rank,
                package_host: &package_host,
                package_trait: &package_trait,
                package_selectors: &package_selectors,
                package_c: &package_c,
                collected: &c.collected,
                order: &c.order,
                body: &body,
                boundary: &boundary,
                float_ops,
                result: self.known.result,
                entry,
                gates: self.gates,
                runtime,
                features,
                host_refs: &c.host_refs,
                own_cx: env,
                mutation_targets: &mutation_targets,
                coinductive_flags: &coinductive_flags,
                ready: &ready.instances,
                ready_slots: &ready.slots,
                units: link_units.as_ref().map(|u| u as &dyn hd_wasm::UnitStore),
                ported: &ported,
            };
            // The `own` view shows an item's plain instance's final rows.
            let t = &c.collected.table;
            let span = phase("link: settle");
            let settled_now = settled.get_or_init(|| hd_wasm::settled(&input));
            drop(span);
            #[cfg(feature = "testing")]
            {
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
                own::test_hooks::observe_wire_reasons(env, bodies);
                own::test_hooks::observe_link_layouts(env, bodies);
            }
            for (id, b) in &settled_now.bodies {
                if !self.host.render_tir.is_empty()
                    && t.get(t.item[id.idx()], hd_mono::Sub::Body(0), TyList::EMPTY) == Some(*id)
                {
                    self.render_own(p, t.item[id.idx()], 0, b, true);
                }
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
            // The self-host harness's layout recordings, written with this
            // run's tables (`hd_layout::replay`).
            #[cfg(feature = "testing")]
            for link in hd_layout::replay::take_pending() {
                let syms = self.paths.symbols();
                let tw = hd_types::wire::TableWriter::new(&self.pool, &self.paths, &syms);
                if let Some(bytes) = link.encode(tw) {
                    hd_layout::replay::submit(bytes);
                }
            }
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
    /// unit's emission reads callee summaries (`lent_mask`, the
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
    fn loan_pack(&self, key: Hash128) -> Option<(Vec<u8>, Vec<Ty>)> {
        let sections = self.run.lookup(EntryKind::Loans, key)?;
        let [tys, bytes] = &sections[..] else {
            return None;
        };
        Some((bytes.to_vec(), self.read_tys(tys, &[])?))
    }
    fn put_loan_pack(&self, key: Hash128, bytes: &[u8], tys: &[Ty]) {
        let Some(tys) = self.write_tys(tys, &[]) else {
            return;
        };
        self.run.put_flagged(
            EntryKind::Loans,
            key,
            &[&tys, bytes],
            hd_cache::store::PROGRAM_PACK,
        );
    }
    fn report_loans(&self, derived: Vec<String>, reused: usize) {
        let mut c = lock(&self.run.counters);
        c.loans_derived.extend(derived);
        c.loans_reused += reused;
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
    fn program(&self) -> Hash128 {
        self.run.program_identity
    }
    fn report(&self, emitted: Vec<String>, reused: usize) {
        // A split test program's chunks each report theirs.
        let mut c = lock(&self.run.counters);
        c.units_emitted.extend(emitted);
        c.units_reused += reused;
        c.decl_rows = c.decl_rows.max(self.p.decls.get().map_or(0, |d| d.rows));
    }
}

impl TuplePlans for Run<'_> {
    fn tuple_plan(&self, template: DefId) -> Option<Arc<[MemberStep]>> {
        let cell = Arc::clone(lock(&self.tuple_plans).entry(template).or_default());
        cell.get_or_init(|| self.compute_tuple_plan(template))
            .clone()
    }
}

impl hd_resolve::iface::ImportIndexSource for Run<'_> {
    fn import_index(&self) -> &hd_resolve::iface::ImportIndex {
        self.host.std.import_index(|| self.make_index())
    }
}

impl hd_resolve::World for Run<'_> {
    fn import_hints(&self) -> hd_resolve::iface::ImportHints<'_> {
        hd_resolve::iface::ImportHints::Lazy(self)
    }
    fn module_path_node(&self, module: PathId) -> Option<&str> {
        self.module_nodes
            .get(&module)
            .map(|m| self.table.modules[m.idx()].path.as_str())
    }
    fn module_unit_node(&self, _names: &Names<'_>, module: PathId) -> Option<u32> {
        self.module_nodes
            .get(&module)
            .map(|m| self.table.modules[m.idx()].unit.raw())
    }
    fn module_unit(&self, module: &str) -> Option<u32> {
        self.table.unit_of_module(module).map(UnitId::raw)
    }
    fn usable(&self, module: &str) -> bool {
        self.table.usable(module)
    }
    fn test_only(&self, module: &str) -> bool {
        self.table
            .module(module)
            .is_some_and(|m| self.table.modules[m.idx()].role == hd_project::Role::Test)
    }
    fn published(&self, module: &str) -> Option<bool> {
        self.table.published(module)
    }
    fn outside_source(&self, module: &str) -> Option<String> {
        self.table.outside_source(module).map(str::to_owned)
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

/// A file's code lines (`HeaderSkeleton::code_lines`) and length. A `check`
/// entry stores a byte offset as `(code line, offset from its start)`,
/// which an edit of comments and blank lines keeps, since its key holds
/// the lines' contents; an offset before the first code line stays raw.
struct Lines<'a> {
    starts: &'a [u32],
    len: u32,
}

impl Lines<'_> {
    const RAW: u32 = u32::MAX;

    fn write(&self, w: &mut Writer, at: u32) {
        match self.starts.partition_point(|&s| s <= at) {
            0 => {
                w.u32(Self::RAW);
                w.u32(at);
            }
            k => {
                w.u32(u32_of(k - 1));
                w.u32(at - self.starts[k - 1]);
            }
        }
    }

    /// The offset in this file; one past its code line's content stays
    /// before the next code line.
    fn read(&self, r: &mut Reader<'_>) -> u32 {
        let (line, off) = (r.u32() as usize, r.u32());
        let first = self.starts.first().copied().unwrap_or(self.len);
        let Some(&start) = self.starts.get(line) else {
            return off.min(first);
        };
        let next = self.starts.get(line + 1).copied().unwrap_or(self.len);
        start.saturating_add(off).min(next)
    }
}

/// Stable call-edge identities and anchored source positions, without TIR.
fn encode_generic_edges(
    (edges, joint): (&[hd_check::inst_cycles::Edge], &Joint),
    reach: &hd_check::crossing::Reach,
    lines: &Lines<'_>,
) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(edges);
    for edge in edges {
        for (function, owner, index) in [edge.from, edge.to] {
            w.hash(function);
            w.hash(owner);
            w.u32(u32::from(index));
        }
        w.u8(u8::from(edge.grows));
        w.str(&edge.caller);
        w.str(&edge.callee);
        w.str(&edge.message);
        lines.write(&mut w, edge.span.lo);
        lines.write(&mut w, edge.span.hi);
    }
    w.len_of(&joint.places);
    for (lo, hi) in &joint.places {
        lines.write(&mut w, *lo);
        lines.write(&mut w, *hi);
    }
    w.blob(&joint.part);
    // The module's crossing reach part (`fn.crossing.global`).
    let hashes = |w: &mut Writer, hs: &[Hash128]| {
        w.len_of(hs);
        for h in hs {
            w.hash(*h);
        }
    };
    w.len_of(&reach.bad);
    for (h, v) in &reach.bad {
        w.hash(*h);
        w.u8(*v);
    }
    w.len_of(&reach.bodies);
    for (h, reads, calls) in &reach.bodies {
        w.hash(*h);
        hashes(&mut w, reads);
        hashes(&mut w, calls);
    }
    w.len_of(&reach.roots);
    for r in &reach.roots {
        hashes(&mut w, &r.reads);
        hashes(&mut w, &r.callees);
        w.u8(u8::from(r.send));
        lines.write(&mut w, r.span.lo);
        lines.write(&mut w, r.span.hi);
    }
    w.bytes
}

fn decode_generic_edges(
    bytes: &[u8],
    lines: &Lines<'_>,
    file: FileId,
) -> Option<(
    Vec<hd_check::inst_cycles::Edge>,
    Joint,
    hd_check::crossing::Reach,
)> {
    let mut r = Reader::new(bytes);
    let mut edges = Vec::new();
    for _ in 0..r.count() {
        let from = (r.hash(), r.hash(), u16::try_from(r.u32()).ok()?);
        let to = (r.hash(), r.hash(), u16::try_from(r.u32()).ok()?);
        let grows = r.u8() != 0;
        let caller_name = r.str().to_owned();
        let target_name = r.str().to_owned();
        let message = r.str().to_owned();
        let lo = lines.read(&mut r);
        let hi = lines.read(&mut r);
        edges.push(hd_check::inst_cycles::Edge {
            from,
            to,
            grows,
            caller: caller_name,
            callee: target_name,
            message,
            span: Span { file, lo, hi },
        });
    }
    let joint = Joint {
        places: (0..r.count())
            .map(|_| (lines.read(&mut r), lines.read(&mut r)))
            .collect(),
        part: r.blob().to_vec(),
    };
    let hashes = |r: &mut Reader<'_>| (0..r.count()).map(|_| r.hash()).collect::<Vec<_>>();
    let mut reach = hd_check::crossing::Reach::default();
    for _ in 0..r.count() {
        let h = r.hash();
        reach.bad.push((h, r.u8()));
    }
    for _ in 0..r.count() {
        let h = r.hash();
        let reads = hashes(&mut r);
        reach.bodies.push((h, reads, hashes(&mut r)));
    }
    for _ in 0..r.count() {
        let reads = hashes(&mut r);
        let callees = hashes(&mut r);
        let send = r.u8() != 0;
        let lo = lines.read(&mut r);
        let hi = lines.read(&mut r);
        reach.roots.push(hd_check::crossing::ReachRoot {
            reads,
            callees,
            send,
            span: Span { file, lo, hi },
        });
    }
    r.ok().then_some((edges, joint, reach))
}

/// A module's init summary in its `check` entry: the statement count
/// first, which `InitOrder` peeks, then the path table, then the rows.
/// Each set is written in the order of its paths' hashes, a stable id
/// that needs no text (a `DefId` follows interning order, which parallel
/// checking does not fix), so the bytes are a function of the summary.
fn encode_summary(
    sum: &hd_check::init::InitSummary,
    names: &Names<'_>,
    lines: &Lines<'_>,
) -> Vec<u8> {
    let mut t = hd_types::wire::TableWriter::new(names.pool, names.paths, names.syms);
    let mut body = Writer::default();
    let list = |t: &mut hd_types::wire::TableWriter<'_>,
                w: &mut Writer,
                s: &mut dyn Iterator<Item = DefId>| {
        let mut v: Vec<DefId> = s.collect();
        v.sort_stable_by_key(|d| names.paths.hash(hd_base::PathId::from_raw(d.raw())).0);
        w.len_of(&v);
        for d in v {
            w.u32(t.def(d));
        }
    };
    let facts =
        |t: &mut hd_types::wire::TableWriter<'_>, w: &mut Writer, f: &hd_check::init::InitFacts| {
            list(t, w, &mut f.reads.iter().copied());
            list(t, w, &mut f.calls.iter().copied());
            list(t, w, &mut f.dispatch.iter().copied());
        };
    // The constants first: [`summary_constants`] reads them with no
    // line table.
    list(&mut t, &mut body, &mut sum.constants.iter().copied());
    body.len_of(&sum.stmts);
    for st in &sum.stmts {
        body.u32(st.first_inst);
        lines.write(&mut body, st.lo);
        lines.write(&mut body, st.hi);
        facts(&mut t, &mut body, &st.facts);
    }
    body.len_of(&sum.globals);
    for (d, at) in &sum.globals {
        body.u32(t.def(*d));
        body.u32(*at);
    }
    body.len_of(&sum.fns);
    for (d, f) in &sum.fns {
        body.u32(t.def(*d));
        facts(&mut t, &mut body, f);
    }
    body.len_of(&sum.dispatch);
    for (k, methods) in &sum.dispatch {
        body.u32(t.def(*k));
        list(&mut t, &mut body, &mut methods.iter().copied());
    }
    let mut w = Writer::default();
    w.len_of(&sum.stmts);
    t.write(&mut w);
    w.bytes.extend_from_slice(&body.bytes);
    w.bytes
}

/// The `:=` bindings of an encoded init summary
/// ([`hd_check::init::InitSummary::constants`]); empty for none.
fn summary_constants(b: &[u8], names: &Names<'_>) -> Option<Vec<DefId>> {
    if b.is_empty() {
        return Some(Vec::new());
    }
    let mut r = Reader::new(b);
    let _ = r.count();
    if selfhost::checks() {
        // The crossing closures of a flow (`joint::encode_flow`).
        let _ = r.count();
    }
    let t = hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    (0..r.count()).map(|_| t.def(r.u32())).collect()
}

/// The statement count of an encoded init summary; 0 for none.
fn summary_statements(b: &[u8]) -> usize {
    if b.is_empty() {
        return 0;
    }
    Reader::new(b).count()
}

fn decode_summary(
    b: &[u8],
    names: &Names<'_>,
    lines: &Lines<'_>,
) -> Option<hd_check::init::InitSummary> {
    let mut r = Reader::new(b);
    let _ = r.count();
    let t = hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let set = |r: &mut Reader<'_>| -> Option<HashSet<DefId>> {
        (0..r.count()).map(|_| t.def(r.u32())).collect()
    };
    let facts = |r: &mut Reader<'_>| -> Option<hd_check::init::InitFacts> {
        Some(hd_check::init::InitFacts {
            reads: set(r)?,
            calls: set(r)?,
            dispatch: set(r)?,
            writes: HashSet::default(),
        })
    };
    let mut sum = hd_check::init::InitSummary {
        constants: (0..r.count())
            .map(|_| t.def(r.u32()))
            .collect::<Option<_>>()?,
        ..hd_check::init::InitSummary::default()
    };
    for _ in 0..r.count() {
        let first_inst = r.u32();
        let lo = lines.read(&mut r);
        let hi = lines.read(&mut r);
        let facts = facts(&mut r)?;
        sum.stmts.push(hd_check::init::StmtSummary {
            first_inst,
            lo,
            hi,
            facts,
        });
    }
    for _ in 0..r.count() {
        let d = t.def(r.u32())?;
        sum.globals.push((d, r.u32()));
    }
    for _ in 0..r.count() {
        let d = t.def(r.u32())?;
        sum.fns.push((d, facts(&mut r)?));
    }
    for _ in 0..r.count() {
        let k = t.def(r.u32())?;
        let methods = (0..r.count())
            .map(|_| t.def(r.u32()))
            .collect::<Option<Vec<DefId>>>()?;
        sum.dispatch.push((k, methods));
    }
    r.ok().then_some(sum)
}

/// A REPL input's top-level bindings in its `check` entry (its input
/// interface): the type tables, then each binding's item, type and flags
/// (bit 0 `:=`, bit 1 `let mut`), in statement order.
fn encode_bindings(bindings: &[InputBinding], names: &Names<'_>) -> StageResult<Vec<u8>> {
    let mut t = hd_types::wire::TableWriter::new(names.pool, names.paths, names.syms);
    let mut body = Writer::default();
    body.len_of(bindings);
    for b in bindings {
        body.u32(t.def(b.def));
        body.u32(t.ty(b.ty)?);
        body.u8(u8::from(b.short) | (u8::from(b.mutable) << 1));
    }
    let mut w = Writer::default();
    t.write(&mut w);
    w.bytes.extend_from_slice(&body.bytes);
    Ok(w.bytes)
}

fn decode_bindings(b: &[u8], names: &Names<'_>) -> Option<Vec<InputBinding>> {
    let mut r = Reader::new(b);
    let t = hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let def = t.def(r.u32())?;
        let ty = t.ty(r.u32())?;
        let flags = r.u8();
        out.push(InputBinding {
            def,
            ty,
            short: flags & 1 != 0,
            mutable: flags & 2 != 0,
        });
    }
    r.ok().then_some(out)
}

/// A module's test registrations, as its test-role `check` entry holds them.
fn encode_regs(regs: &[hd_check::tests::TestReg], w: &mut Writer, lines: &Lines<'_>) {
    let opt = |w: &mut Writer, s: &Option<String>| match s {
        Some(s) => {
            w.u8(1);
            w.str(s);
        }
        None => w.u8(0),
    };
    w.len_of(regs);
    for r in regs {
        w.str(&r.name);
        w.str(&r.kind);
        opt(w, &r.body);
        opt(w, &r.ignore);
        opt(w, &r.expect_panic);
        opt(w, &r.unsupported);
        lines.write(w, r.at);
    }
}

/// The registrations as a test run's link reads them: everything but
/// their positions, which the runner reads from the `check` entry.
fn regs_hash(regs: &[hd_check::tests::TestReg]) -> Hash128 {
    let mut h = hd_base::StableHasher::new("test-regs");
    let opt = |h: &mut hd_base::StableHasher, s: &Option<String>| match s {
        Some(s) => {
            h.u8(1);
            h.str(s);
        }
        None => h.u8(0),
    };
    h.u32(u32_of(regs.len()));
    for r in regs {
        h.str(&r.name);
        h.str(&r.kind);
        opt(&mut h, &r.body);
        opt(&mut h, &r.ignore);
        opt(&mut h, &r.expect_panic);
        opt(&mut h, &r.unsupported);
    }
    h.finish()
}

fn decode_regs(r: &mut Reader<'_>, lines: &Lines<'_>) -> Vec<hd_check::tests::TestReg> {
    let opt = |r: &mut Reader<'_>| (r.u8() == 1).then(|| r.str().to_owned());
    let n = r.count();
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(hd_check::tests::TestReg {
            name: r.str().to_owned(),
            kind: r.str().to_owned(),
            body: opt(r),
            ignore: opt(r),
            expect_panic: opt(r),
            unsupported: opt(r),
            at: lines.read(r),
        });
    }
    out
}

/// The init summaries of one unit's module cycles, by module, and their
/// part key ([`Run::init_inputs`]).
type InitInputs<'a> = (Vec<Vec<(usize, &'a [u8])>>, Hash128);

/// The package's `graph` entry while this run fills it: its key, the
/// units whose init orders are its parts after coherence's, each part's
/// bytes (`None` for one that is blocked or reports a cycle), and how many
/// parts are still running.
struct GraphParts {
    key: Hash128,
    units: Vec<usize>,
    slots: Vec<OnceLock<Option<Vec<u8>>>>,
    left: std::sync::atomic::AtomicUsize,
    /// Whether the entry's miss is claimed, which the last part ends:
    /// with the put, or, when a part has none, without it. A run that
    /// stops before then ends it as it unwinds ([`GraphClaim`]).
    claimed: std::sync::atomic::AtomicBool,
}

/// Ends the graph entry's claim of a run that stops before its last
/// part does (#2021): an internal stop in a part unwinds past it.
struct GraphClaim<'r, 'a>(&'r Run<'a>);

impl Drop for GraphClaim<'_, '_> {
    fn drop(&mut self) {
        if let Some(g) = self.0.graph_parts.get()
            && g.claimed.swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            self.0.host.store.abandon(EntryKind::Graph, &g.key);
        }
    }
}

/// The sections of a package's `graph` entry: an index holding, per
/// part, its section or 0, then each non-empty part. An empty part stores
/// nothing; its key in the entry's key is enough.
fn encode_graph(parts: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut index = Writer::default();
    index.u32(u32_of(parts.len()));
    let mut out = vec![Vec::new()];
    for p in parts {
        if p.is_empty() {
            index.u32(0);
        } else {
            index.u32(u32_of(out.len()));
            out.push(p.clone());
        }
    }
    out[0] = index.bytes;
    out
}

/// Reads what [`encode_graph`] wrote as `n` parts; an empty part is no
/// bytes.
fn decode_graph(sections: &[impl AsRef<[u8]>], n: usize) -> Option<Vec<Vec<u8>>> {
    let mut r = Reader::new(sections.first()?.as_ref());
    if r.u32() as usize != n {
        return None;
    }
    let parts = (0..n)
        .map(|_| match r.u32() as usize {
            0 => Some(Vec::new()),
            i => sections.get(i).map(|section| section.as_ref().to_vec()),
        })
        .collect::<Option<Vec<_>>>()?;
    r.ok().then_some(parts)
}

/// [`UnitIface::names_hash`] over the encoded private-name and loop-name
/// sections of an interface entry.
fn names_hash(private: &[u8], looped: &[u8]) -> Hash128 {
    let mut k = hd_base::StableHasher::new("iface-names");
    k.bytes(private);
    k.bytes(looped);
    k.finish()
}

/// A header lowering's read list ([`Run::read_list`]), as its entry
/// stores it: sorted rows of (module path, opened).
#[cfg(feature = "rust-resolve")]
fn encode_reads(reads: &[(String, bool)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(reads);
    for (m, opened) in reads {
        w.str(m);
        w.u8(u8::from(*opened));
    }
    w.bytes
}

fn decode_reads(b: &[u8]) -> Option<Vec<(String, bool)>> {
    let mut r = Reader::new(b);
    let reads = (0..r.count())
        .map(|_| (r.str().to_owned(), r.u8() != 0))
        .collect();
    (r.ok() && r.at_end()).then_some(reads)
}

/// `InitOrder`'s runs for one unit: one list per module cycle.
fn encode_runs(cycles: &[Vec<InitRun>]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(cycles);
    for runs in cycles {
        w.len_of(runs);
        for r in runs {
            w.str(&r.module);
            w.u32(r.start);
            w.u32(r.end);
            w.u32(r.insts.start);
            w.u32(r.insts.end);
        }
    }
    w.bytes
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

fn decode_runs(b: &[u8]) -> Option<Vec<Vec<InitRun>>> {
    let mut r = Reader::new(b);
    let cycles = (0..r.count())
        .map(|_| {
            (0..r.count())
                .map(|_| InitRun {
                    module: r.str().to_owned(),
                    start: r.u32(),
                    end: r.u32(),
                    insts: r.u32()..r.u32(),
                })
                .collect()
        })
        .collect();
    r.ok().then_some(cycles)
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

/// The package's coherence rows (`crates/hd_cache/DESIGN.md`, "Coherence
/// runs per changed trait"): per trait, its findings under its `coh_key`;
/// per unit, the head hashes of its impls under
/// [`coherence_unit_key`]. Each name keeps its newest row and one older
/// one.
#[derive(Default)]
struct CohRows {
    traits: Vec<CohRow>,
    units: Vec<CohUnit>,
}

/// One trait's row: its `coh_key`, its stable path, and its findings,
/// each as the reported impl's stable path and the message.
#[derive(Clone)]
struct CohRow {
    key: Hash128,
    trait_: String,
    found: Vec<(String, String, String)>,
}

/// One unit's row: its key, its path, and per trait it implements (by
/// stable path hash) the hash of the head hashes of its impls of it.
#[derive(Clone)]
struct CohUnit {
    key: Hash128,
    unit: String,
    parts: Vec<(Hash128, Hash128)>,
}

/// The key of a unit's [`CohUnit`] row: everything its head hashes
/// read. The unit's `heads_hash` covers its impl records (§4.10),
/// stable paths included. An impl's rank, which `order` builds, reads two
/// things outside the blob: the impl's anchor and, in a REPL session, its
/// input's number. An impl another interface also carries takes its rank
/// from the first carrier, so its rank itself goes into the key.
fn coherence_unit_key(
    iface: &UnitIface,
    impls: &[&Item],
    holders: &HashMap<DefId, Vec<&UnitIface>>,
    inputs: &HashMap<&str, u32>,
    order: &dyn Fn(DefId) -> String,
) -> Hash128 {
    let mut k = hd_base::StableHasher::new("coh-unit");
    k.str(&iface.unit);
    k.hash(iface.heads_hash);
    for it in impls {
        if holders.get(&it.def).is_some_and(|h| h.len() == 1) {
            let at = iface
                .spans
                .get(&(it.def, 0))
                .map_or([u32::MAX; 3], |(_, a)| [a.decl, a.member, a.tok]);
            for v in at {
                k.u32(v);
            }
            if !inputs.is_empty() {
                k.str(&order(it.def));
            }
        } else {
            k.str(&order(it.def));
        }
    }
    k.finish()
}

/// A unit's [`CohUnit`] row under `key`: per trait, the head hash of
/// the unit's impls of it, from their records and their ranks `order`.
/// `None` when an impl does not encode.
fn coherence_unit(
    u: &hd_resolve::Universe<'_>,
    iface: &UnitIface,
    impls: &[&Item],
    key: Hash128,
    order: &dyn Fn(DefId) -> String,
) -> Option<CohUnit> {
    let mut by_trait: BTreeMap<Hash128, Vec<&Item>> = BTreeMap::new();
    for it in impls {
        if let ItemData::Impl { trait_, .. } = it.data {
            by_trait
                .entry(u.names.path_hash(trait_))
                .or_default()
                .push(it);
        }
    }
    let parts = by_trait
        .into_iter()
        .map(|(t, group)| {
            let ranks: Vec<String> = group.iter().map(|i| order(i.def)).collect();
            let mut k = hd_base::StableHasher::new("coh-unit-trait");
            k.str(&iface.unit);
            k.hash(u.head_hash(&group, &ranks).ok()?);
            Some((t, k.finish()))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(CohUnit {
        key,
        unit: iface.unit.clone(),
        parts,
    })
}

/// `now`, then each name's newest row of `old` with another key, so
/// undoing an edit finds the rows of the state before it. A name `now`
/// lacks keeps no row.
fn keep_previous<T: Clone>(
    mut now: Vec<T>,
    old: &[T],
    name: impl Fn(&T) -> (&String, Hash128),
) -> Vec<T> {
    let current: HashMap<String, Hash128> = now
        .iter()
        .map(|r| {
            let (n, k) = name(r);
            (n.clone(), k)
        })
        .collect();
    let mut kept: HashSet<&str> = HashSet::default();
    let older: Vec<T> = old
        .iter()
        .filter(|r| {
            let (n, k) = name(r);
            current.get(n).is_some_and(|c| *c != k) && kept.insert(n.as_str())
        })
        .cloned()
        .collect();
    now.extend(older);
    now
}

fn encode_coh_rows(rows: &CohRows) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(&rows.traits);
    for r in &rows.traits {
        w.hash(r.key);
        w.str(&r.trait_);
        w.len_of(&r.found);
        for (path, other, msg) in &r.found {
            w.str(path);
            w.str(other);
            w.str(msg);
        }
    }
    w.len_of(&rows.units);
    for r in &rows.units {
        w.hash(r.key);
        w.str(&r.unit);
        w.len_of(&r.parts);
        for (t, h) in &r.parts {
            w.hash(*t);
            w.hash(*h);
        }
    }
    w.bytes
}

fn decode_coh_rows(b: &[u8]) -> Option<CohRows> {
    let mut r = Reader::new(b);
    let traits = (0..r.count())
        .map(|_| CohRow {
            key: r.hash(),
            trait_: r.str().to_owned(),
            found: (0..r.count())
                .map(|_| (r.str().to_owned(), r.str().to_owned(), r.str().to_owned()))
                .collect(),
        })
        .collect();
    let units = (0..r.count())
        .map(|_| CohUnit {
            key: r.hash(),
            unit: r.str().to_owned(),
            parts: (0..r.count()).map(|_| (r.hash(), r.hash())).collect(),
        })
        .collect();
    (r.ok() && r.at_end()).then_some(CohRows { traits, units })
}

/// The overlaps of a coherence run, each reported impl as its unit's
/// index and its item's index in that unit's interface.
fn encode_overlaps(found: &[(DefId, DefId, String)], all: &[Arc<UnitIface>]) -> Option<Vec<u8>> {
    // One index for both endpoints of every overlap, O(items + findings),
    // rather than scanning every interface for each endpoint.
    let locations: HashMap<_, _> = all
        .iter()
        .enumerate()
        .flat_map(|(f, iface)| {
            iface
                .items
                .iter()
                .enumerate()
                .map(move |(i, item)| (item.def, (f, i)))
        })
        .collect();
    let mut w = Writer::default();
    w.len_of(found);
    for (item, other, msg) in found {
        for def in [item, other] {
            // An absent endpoint leaves the graph uncached; the caller still
            // reports every finding from this run.
            let &(f, i) = locations.get(def)?;
            w.u32(u32_of(f));
            w.u32(u32_of(i));
        }
        w.str(msg);
    }
    Some(w.bytes)
}

fn decode_overlaps(b: &[u8], all: &[Arc<UnitIface>]) -> Option<Vec<(DefId, DefId, String)>> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let f = r.u32() as usize;
        let i = r.u32() as usize;
        let item = all.get(f)?.items.get(i)?.def;
        let f = r.u32() as usize;
        let i = r.u32() as usize;
        let other = all.get(f)?.items.get(i)?.def;
        out.push((item, other, r.str().to_owned()));
    }
    (r.ok() && r.at_end()).then_some(out)
}

/// An interface entry's transitive section (#2986): the hash of the part
/// a unit reads without naming this one ([`UnitIface::visible_hash`]),
/// then the paths of [`UnitIface::value_units`].
#[cfg(feature = "rust-resolve")]
fn encode_transitive(visible: Hash128, value_units: &[String]) -> Vec<u8> {
    let mut w = Writer::default();
    w.hash(visible);
    w.len_of(value_units);
    for path in value_units {
        w.str(path);
    }
    w.bytes
}

fn decode_transitive(b: &[u8]) -> Option<(Hash128, Vec<String>)> {
    let mut r = Reader::new(b);
    let visible = r.hash();
    let paths = (0..r.count()).map(|_| r.str().to_owned()).collect();
    (r.ok() && r.at_end()).then_some((visible, paths))
}

/// Stage-B findings by item index in the unit's interface.
/// The units an interface names, by path, for its entry.
#[cfg(feature = "rust-resolve")]
fn encode_mentioned(mentions: &[(String, Hash128)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(mentions);
    for (path, _) in mentions {
        w.str(path);
    }
    w.bytes
}

/// Reports a stage-B finding at the span `span_of` gives its slot, with
/// its fix-it: `*` written before the type at each of its `ref_fix` slots
/// (`data.struct.no-recursion.fix`, `data.enum.no-recursion.fix`,
/// `types.newtype.no-recursion.fix`), a counted reference, since a field
/// never holds a local one (`ref.local.escape.field`).
fn emit_finding(
    d: &mut DiagBuf,
    f: &hd_check::header::Finding,
    span_of: impl Fn(u32) -> Span,
    visibility_of: impl Fn(DefId) -> Option<Span>,
) {
    d.error(f.code, span_of(f.slot), &f.message);
    for &(item, expose) in &f.visibility_fix {
        if let Some(at) = visibility_of(item) {
            if expose {
                d.add_fix(
                    "make the signature's private type public",
                    hd_diag::FixSafety::Suggestion,
                    &[(at.before(), "pub ")],
                );
            } else {
                d.add_fix(
                    "make the public declaration private",
                    hd_diag::FixSafety::Suggestion,
                    &[(at, "")],
                );
            }
        }
    }
    if f.ref_fix.is_empty() {
        return;
    }
    let edits: Vec<(Span, &str)> = f
        .ref_fix
        .iter()
        .map(|&slot| {
            let at = span_of(slot);
            (at.before(), "*")
        })
        .collect();
    d.add_fix(
        "hold it through a reference",
        hd_diag::FixSafety::Suggestion,
        &edits,
    );
}

fn encode_header_findings(
    found: &[hd_check::header::Finding],
    index: &HashMap<DefId, usize>,
) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(found);
    for f in found {
        let Some(&at) = index.get(&f.item) else {
            return Vec::new();
        };
        w.u32(u32_of(at));
        w.u32(f.slot);
        w.str(f.code.as_str());
        w.str(&f.message);
        w.len_of(&f.ref_fix);
        for &slot in &f.ref_fix {
            w.u32(slot);
        }
        let visibility: Vec<_> = f
            .visibility_fix
            .iter()
            .filter_map(|(item, expose)| index.get(item).map(|&at| (at, *expose)))
            .collect();
        w.len_of(&visibility);
        for (item, expose) in visibility {
            w.u32(u32_of(item));
            w.u8(u8::from(expose));
        }
    }
    w.bytes
}

fn decode_header_findings(b: &[u8], items: &Items) -> Option<Vec<hd_check::header::Finding>> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let at = r.u32() as usize;
        let slot = r.u32();
        let code = Code::from_name(r.str())?;
        let message = r.str().to_owned();
        let ref_fix = (0..r.count()).map(|_| r.u32()).collect();
        let mut visibility_fix = Vec::new();
        for _ in 0..r.count() {
            let item = *items.defs().get(r.u32() as usize)?;
            visibility_fix.push((item, r.u8() != 0));
        }
        out.push(hd_check::header::Finding {
            item: *items.defs().get(at)?,
            slot,
            code,
            message,
            ref_fix,
            visibility_fix,
        });
    }
    r.ok().then_some(out)
}

/// Where a fix-it edit of `span` sits, without byte offsets: an anchor of
/// the token at its start, and its start and end as byte distances from
/// that token's start ([`IfaceFix`]). An empty edit is anchored by the
/// byte after it.
fn edit_anchor(
    index: &hd_resolve::anchor::SpanIndex,
    src: &Src<'_>,
    span: Span,
) -> (hd_resolve::anchor::Anchor, u32, u32) {
    let anchor = index.of_span(src, span.lo, span.hi.max(span.lo.saturating_add(1)));
    let base = index.resolve(src, &anchor).map_or(span.lo, |s| s.lo);
    (
        anchor,
        span.lo.wrapping_sub(base),
        span.hi.wrapping_sub(base),
    )
}

fn encode_anchor(w: &mut Writer, a: &hd_resolve::anchor::Anchor) {
    for v in [a.decl, a.member, a.tok, a.count] {
        w.u32(v);
    }
}

fn decode_anchor(r: &mut Reader<'_>) -> hd_resolve::anchor::Anchor {
    hd_resolve::anchor::Anchor {
        decl: r.u32(),
        member: r.u32(),
        tok: r.u32(),
        count: r.u32(),
    }
}

fn write_labels(w: &mut Writer, labels: &[IfaceLabel]) {
    w.len_of(labels);
    for label in labels {
        w.str(&label.module);
        encode_anchor(w, &label.anchor);
        w.str(&label.message);
    }
}

fn read_labels(r: &mut Reader<'_>) -> Vec<IfaceLabel> {
    (0..r.count())
        .map(|_| IfaceLabel {
            module: r.str().to_owned(),
            anchor: decode_anchor(r),
            message: r.str().to_owned(),
        })
        .collect()
}

fn encode_iface_diags(d: &IfaceDiags) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(d);
    for (m, code, severity, a, msg, fixes, labels) in d {
        w.u32(u32_of(*m));
        w.str(code.as_str());
        w.u8(u8::from(*severity == Severity::Warning));
        encode_anchor(&mut w, a);
        w.str(msg);
        w.len_of(fixes);
        for f in fixes {
            w.str(&f.title);
            w.u8(u8::from(f.exact));
            w.len_of(&f.edits);
            for (m, a, lo, hi, text) in &f.edits {
                w.u32(u32_of(*m));
                encode_anchor(&mut w, a);
                w.u32(*lo);
                w.u32(*hi);
                w.str(text);
            }
        }
        write_labels(&mut w, labels);
    }
    w.bytes
}

fn decode_iface_diags(b: &[u8]) -> Option<IfaceDiags> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let m = r.u32() as usize;
        let code = Code::from_name(r.str()).unwrap_or(Code::Unsupported);
        let severity = if r.u8() == 0 {
            Severity::Error
        } else {
            Severity::Warning
        };
        let a = decode_anchor(&mut r);
        let msg = r.str().to_owned();
        let mut fixes = Vec::new();
        for _ in 0..r.count() {
            let title = r.str().to_owned();
            let exact = r.u8() == 1;
            let mut edits = Vec::new();
            for _ in 0..r.count() {
                let m = r.u32() as usize;
                let a = decode_anchor(&mut r);
                let (lo, hi) = (r.u32(), r.u32());
                edits.push((m, a, lo, hi, r.str().to_owned()));
            }
            fixes.push(IfaceFix {
                title,
                exact,
                edits,
            });
        }
        let labels = read_labels(&mut r);
        out.push((m, code, severity, a, msg, fixes, labels));
    }
    r.ok().then_some(out)
}

/// Sections are kept joined (length-prefixed) as one `Arc`, so a slot
/// holds one allocation per module.
fn join_sections(sections: &[impl AsRef<[u8]>]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(sections);
    for s in sections {
        w.blob(s.as_ref());
    }
    w.bytes
}

/// Each TIR body of a `check` entry: its item's path hash, and where its
/// wire bytes are in the entry. Decodes no body; `None` when the entry is
/// malformed.
fn body_index(entry: &[u8]) -> Option<Vec<(Hash128, std::ops::Range<usize>)>> {
    let mut r = Reader::new(entry);
    let mut section = None;
    for i in 0..r.count() {
        let b = r.blob();
        if i == 3 {
            section = Some((r.pos() - b.len(), b));
            break;
        }
    }
    let (start, section) = section?;
    let mut r = Reader::new(section);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let item = r.hash();
        let bytes = r.blob();
        let end = start + r.pos();
        out.push((item, end - bytes.len()..end));
    }
    r.ok().then_some(out)
}

/// The profile-specific key of one checked configured body. Check entries
/// keep both keys; `Collect` aliases only the active one to `canonical`.
fn cfg_body_key(canonical: Hash128, profile: BuildProfile) -> Hash128 {
    let mut key = hd_base::StableHasher::new("cfg-body-v1");
    key.hash(canonical);
    key.str(profile.name());
    key.finish()
}

/// The canonical body keys owned by a configured callable: its function
/// body, parameter defaults, and function-facts body.
fn configured_body_keys(names: &Names<'_>, item: &Item) -> Vec<Hash128> {
    if !item.configured() {
        return Vec::new();
    }
    let mut defs = vec![item.def];
    if let Some(sig) = item.sig() {
        for ((name, _), has_default) in sig.params.iter().zip(&sig.defaults) {
            if *has_default {
                defs.push(hd_check::default_body_def(
                    names,
                    item.def,
                    names.text(*name),
                ));
            }
        }
    }
    if item.fn_attrs().is_some_and(|a| a.has_facts) {
        defs.push(names.member(item.def, hd_intern::PathKind::Hidden, "facts"));
    }
    defs.into_iter().map(|def| names.path_hash(def)).collect()
}

/// Where a check entry's items section lies in the entry.
fn item_section(entry: &[u8]) -> Option<std::ops::Range<usize>> {
    let bytes = *split_sections(entry)?.get(2)?;
    let start = bytes.as_ptr() as usize - entry.as_ptr() as usize;
    Some(start..start + bytes.len())
}

/// A joined entry with its sections ([`split_sections`]).
fn entry_sections(bytes: &[u8]) -> Option<(&[u8], Vec<&[u8]>)> {
    Some((bytes, split_sections(bytes)?))
}

fn split_sections(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut r = Reader::new(bytes);
    let n = r.count();
    let v: Vec<&[u8]> = (0..n).map(|_| r.blob()).collect();
    r.ok().then_some(v)
}

/// The program as collection and emission see it.
struct Env<'r> {
    run: &'r Run<'r>,
    p: &'r ProgramTables,
    impls: Impls<'r>,
    sealed: SealedTraits,
    /// What the owner of a component keeps while its passes run.
    task: &'r own::OwnTask,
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

    /// A trait's number of arguments, for owner lookup.
    fn arity(&self) -> impl Fn(DefId) -> usize + '_ {
        |d| self.items.get(d).map_or(0, |i| i.generics.len())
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

impl LayoutEnv for Env<'_> {
    fn std_kind(&self, def: DefId) -> StdKind {
        if def.get().is_none() {
            return StdKind::Other;
        }
        let k = &self.run.known;
        if def == k.suspend {
            StdKind::Suspend
        } else {
            StdKind::Other
        }
    }
    fn raw_buffer(&self, def: DefId) -> bool {
        def.get().is_some() && def == self.run.known.buffer
    }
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
    fn has_drop(&self, def: DefId) -> bool {
        let drop_trait = self.run.known.drop_trait;
        self.p
            .drop_defs
            .get_or_init(|| {
                self.p
                    .items
                    .impls(|_, inherent| !inherent)
                    .filter_map(|item| match &item.data {
                        ItemData::Impl {
                            trait_, self_ty, ..
                        } if *trait_ == drop_trait => match self.run.pool.get(*self_ty) {
                            TyData::Adt(def, _) => def.get(),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect()
            })
            .contains(&def)
    }
    fn enum_variants(&self, def: DefId, args: TyList) -> Option<Vec<Vec<Ty>>> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Enum { variants, .. } => Some(
                variants
                    .iter()
                    .map(|v| {
                        v.fields
                            .iter()
                            .map(|f| {
                                self.low(hd_mono::subst(&self.run.pool, self, def, args, f.ty))
                            })
                            .collect()
                    })
                    .collect(),
            ),
            _ => None,
        }
    }
    fn is_enum(&self, def: DefId) -> bool {
        // ruled out: an anonymous sum has no nominal declaration.
        if def.get().is_none() {
            return false;
        }
        self.p
            .items
            .get(def)
            .is_some_and(|i| matches!(i.data, ItemData::Enum { .. }))
    }
    fn enum_declared(&self, def: DefId) -> Option<Vec<Vec<Ty>>> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Enum { variants, .. } => Some(
                variants
                    .iter()
                    .map(|v| v.fields.iter().map(|f| self.low(f.ty)).collect())
                    .collect(),
            ),
            _ => None,
        }
    }
    /// The closure's `Closure` instruction in its item's body after the
    /// ownership passes, which add captures (a pointer's loan counter):
    /// each capture's type at the closure's arguments, a shared one's cell
    /// as `*mut T` and a frame cell's slot as `&mut T`, after an `i32` for
    /// the code's table slot. Ownership work (`own::OwnWork`) sees the
    /// signature's function value, which counts as the tuple does: the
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
    /// Cost: one pass over the body per closure type, memoized.
    fn closure_repr(&self, t: Ty) -> Option<Ty> {
        if own::OwnWork::active() {
            return None;
        }
        if let Some(known) = lock(&self.p.closure_reprs).get(&t) {
            return *known;
        }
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
        let repr = (|| {
            let (b, _) = owned.as_ref()?;
            let ci = (0..b.len()).find(|&i| {
                b.tags[i] == hd_tir::Tag::Closure && b.data[i][0] == sub && !b.is_instantiation(i)
            })?;
            let rec = b.record(b.data[ci][1]);
            let (start, n) = (rec[0] as usize, rec[1] as usize);
            let mut fields = vec![Ty::I32];
            for c in start..start + n {
                let ty = hd_mono::subst(pool, self, item, args, b.local_ty[b.cap_local[c].idx()]);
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
        })();
        lock(&self.p.closure_reprs).insert(t, repr);
        repr
    }
    fn option(&self) -> DefId {
        self.run.known.option
    }
    fn newtype_base(&self, def: DefId) -> Option<Ty> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Newtype(inner, _) => Some(self.low(*inner)),
            _ => None,
        }
    }
}

impl Env<'_> {
    fn sig(&self, def: DefId) -> Option<&hd_resolve::FnSig> {
        self.p.items.get(def)?.sig()
    }

    /// The template method whose body the derive instance `instance`
    /// copies (`annot.template.instance`): the method of the same name of
    /// the one template (`annot.template.unique`) of the trait its
    /// derived implementation implements. `None` for a body that
    /// instantiates no template (a `Structure` method), whose nodes are
    /// `NodeIdx::NONE`. Cost: one pass over the program's template
    /// records; only a diagnostic in a derive instance asks it.
    fn template_method(&self, instance: DefId) -> Option<DefId> {
        let items = &self.p.items;
        let item = items.get(instance)?;
        let ItemData::Method { owner, .. } = item.data else {
            return None;
        };
        let ItemData::Impl { trait_, .. } = items.get(owner)?.data else {
            return None;
        };
        items
            .impls(|kind, _| kind == hd_resolve::ImplKind::Template)
            .find_map(|template| match &template.data {
                ItemData::Impl {
                    trait_: t, methods, ..
                } if *t == trait_ => Some(methods),
                _ => None,
            })?
            .iter()
            .find(|(name, _)| *name == item.name)
            .map(|&(_, method)| method)
    }

    /// A declared type as the backend reads it: with no function type's
    /// dependency map (`hd_types::Types::erase_fn_deps`).
    fn low(&self, t: Ty) -> Ty {
        self.run.pool.erase_fn_deps(t)
    }

    /// Whether a declared trait method can use the receiver's dispatch table.
    fn trait_method_dispatches(&self, trait_: DefId, method: DefId) -> bool {
        self.p.items.get(method).is_none_or(|item| {
            item.intrinsic().is_none()
                && item.sig().is_some_and(|s| s.receiver)
                && !self.names_self(item, trait_)
                && item
                    .sig()
                    .is_none_or(|sig| !self.run.pool.has_opaque(sig.ret))
        })
    }

    /// Whether a method's signature names `Self` outside its receiver; such
    /// a method is unavailable on a trait value (trait.dyn.member.self).
    fn names_self(&self, item: &Item, trait_: DefId) -> bool {
        let Some(sig) = item.sig() else { return false };
        let pool = self.run.pool.types();
        let has_receiver = item.sig().is_some_and(|s| s.receiver);
        sig.params
            .iter()
            .skip(usize::from(has_receiver))
            .map(|p| p.1)
            .chain([sig.ret])
            .chain(sig.generics.iter().flat_map(|g| g.bounds.iter().copied()))
            .any(|t| pool.names_trait_self(t, trait_))
            || pool.row_names_trait_self(sig.row, trait_)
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

    /// The external keys used by a module initializer, which has no
    /// signature. Scripts infer their entry row under the default profile
    /// (`module.init.script-profile`); other initializers are requirement-free.
    /// Entry capability checks share this discovery with collection/emission.
    fn init_keys(&self, def: DefId) -> Vec<Ty> {
        // Required keys, like suspension, are checked declaration facts;
        // discovering them must not start ownership of the queried body.
        let Some((body, _)) = self
            .run
            .lazy_body(self.p, def)
            .and_then(|b| self.run.decode(b))
        else {
            return Vec::new();
        };
        if body.kind != hd_tir::BodyKind::Init {
            return Vec::new();
        }
        let pool = &self.run.pool;
        let topology = hd_tir::ir::Topology::new(body);
        let mut keys = Vec::new();
        for (i, tag) in body.tags.iter().enumerate() {
            if topology.sub[i] != 0 {
                continue;
            }
            let read = match tag {
                hd_tir::Tag::ProviderGet => vec![Ty(body.record(body.data[i][0])[0])],
                hd_tir::Tag::CallValue => {
                    let callee = hd_tir::ir::Ref(body.data[i][0]);
                    let ty = callee.as_inst().map(|inst| body.ty[inst.0 as usize]);
                    match ty.map(|ty| pool.get(pool.fn_view(self.low(ty)))) {
                        Some(TyData::Fn { row, .. }) => pool.row_data(row).keys,
                        _ => Vec::new(),
                    }
                }
                hd_tir::Tag::Call | hd_tir::Tag::Await => match body.callee(i) {
                    Some(hd_tir::Callee::Item { def, targs }) => self.row_keys(def, targs),
                    Some(hd_tir::Callee::TraitMethod { method, targs, .. }) => {
                        self.row_keys(method, targs)
                    }
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            for key in read {
                let key = self.low(key);
                // $.with supplies its block locally; it needs no host grant.
                // A context spread supplies every concrete key in its row.
                let bound = topology.enclosing(u32_of(i)).any(|block| {
                    let owner = topology.owner[block as usize];
                    if owner == hd_tir::ir::NONE || body.tags[owner as usize] != hd_tir::Tag::With {
                        return false;
                    }
                    body.record(body.data[owner as usize][0])
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .any(|pair| {
                            let provided = self.low(Ty(pair[0]));
                            match pool.get(provided) {
                                TyData::Context(row) => pool
                                    .row_data(row)
                                    .keys
                                    .into_iter()
                                    .any(|provided| self.low(provided) == key),
                                _ => provided == key,
                            }
                        })
                });
                if !bound {
                    keys.push(key);
                }
            }
        }
        let names = self.run.names();
        hd_mono::key_order(pool, &|d| names.path_hash(d), keys)
    }
}

impl ProgramEnv for Env<'_> {
    fn names(&self) -> Option<hd_tir::replay::Names<'_>> {
        Some(self.tables())
    }
    fn float_operator(&self, op: hd_tir::ir::PrimOp, ty: Ty) -> Option<DefId> {
        use hd_tir::ir::PrimOp;
        use hd_types::Prim;
        // Collection has substituted each generic/closure instance's type.
        // Remainder widens f32 to exact f64 fmod, then narrows the result.
        let name = match op {
            PrimOp::Pow if ty == Ty::prim(Prim::F32) => hd_wasm::FLOAT_POW_F32,
            PrimOp::Pow if ty == Ty::prim(Prim::F64) => hd_wasm::FLOAT_POW_F64,
            PrimOp::Rem if ty == Ty::prim(Prim::F32) || ty == Ty::prim(Prim::F64) => {
                hd_wasm::FLOAT_REM_F64
            }
            _ => return None,
        };
        Some(self.run.names().item(hd_wasm::FLOAT_MODULE, name))
    }

    fn source_is_std(&self, at: hd_tir::ir::SourceAt) -> bool {
        let item = if at.derived {
            self.template_method(at.item).unwrap_or(at.item)
        } else {
            at.item
        };
        self.run.is_std_def(item)
    }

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
    fn local_ref_receiver(&self, def: DefId) -> Option<bool> {
        let item = self.p.items.get(def)?;
        let (_, ty) = item.sig()?.params.first()?;
        match self.run.pool.get(*ty) {
            TyData::Ref {
                mutable,
                counted: false,
                ..
            } if item.sig().is_some_and(|s| s.receiver) => Some(mutable),
            _ => None,
        }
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
    fn shape_body(&self, def: DefId) -> Option<&Body> {
        let generic = self.parent(def).is_some_and(|(_, n)| n > 0)
            || self.sig(def).is_some_and(|s| !s.generics.is_empty());
        if !generic {
            return self.body(def);
        }
        let lazy = self.run.lazy_body(self.p, def)?;
        self.run.decode(lazy).map(|b| &b.0)
    }
    fn exclusive_body(&self, def: DefId, args: TyList) -> Option<(u64, Arc<Body>)> {
        self.run
            .summaries
            .as_ref()?
            .exclusive(self.run, self.node(def, args))
    }
    fn promoted_body(
        &self,
        def: DefId,
        args: TyList,
        exclusive: bool,
        want: (u64, u64),
    ) -> Option<(u64, Arc<Body>)> {
        self.promoted_copy(def, args, exclusive, want)
    }
    fn local_scopes(&self, def: DefId) -> Vec<Vec<(u32, u32)>> {
        let body = self
            .run
            .lazy_body(self.p, def)
            .and_then(|b| self.run.decode(b));
        body.map_or_else(Vec::new, |(b, _)| {
            hd_tir::ir::local_function_scopes(b, &self.run.pool)
        })
    }
    fn effect_store(&self, root: DefId) -> Option<Box<dyn hd_mono::effects::Store + '_>> {
        Some(Box::new(reach::Pack::new(self, root)))
    }
    fn instance_body(&self, def: DefId, args: TyList) -> StageResult<Option<Arc<Body>>> {
        // A non-generic item's own body is its one instance's.
        if args == TyList::EMPTY {
            return Ok(None);
        }
        let node = self.node(def, args);
        self.owned_instance(node)
    }
    fn is_fact_find(&self, def: DefId) -> bool {
        self.run.gates.runs(Step::FactProofs) && self.run.known.is_fact_lookup(def)
    }
    fn fact_proof_env(&self) -> Option<&dyn hd_mono::facts::SourceEnv> {
        self.run.gates.runs(Step::FactProofs).then_some(self)
    }
    fn fact_find_body(
        &self,
        def: DefId,
        args: TyList,
        slot: Option<usize>,
        promoted: u64,
    ) -> StageResult<Option<hd_mono::facts::Folded>> {
        self.folded_fact_find(def, args, slot, promoted & 1 != 0)
    }
    fn fact_context_body(
        &self,
        def: DefId,
        args: TyList,
        selected: &Body,
        context: &mut hd_mono::facts::Context<'_>,
    ) -> StageResult<Option<hd_mono::facts::Folded>> {
        if !(0..selected.len()).any(|i| matches!(hd_tir::inline::plain_call(selected, i), Some(hd_tir::ir::Callee::Item { def, .. }) if self.run.known.is_fact_lookup(def))) { return Ok(None); }
        self.folded_fact_context(def, args, context)
    }
    fn opaque_result(
        &self,
        pool: &hd_types::InternPool,
        owner: DefId,
        site: u32,
    ) -> Option<hd_mono::opaque::HiddenResult> {
        let lazy = self.run.lazy_body(self.p, owner)?;
        let (body, _) = self.run.decode(lazy)?;
        let fact = hd_mono::opaque::facts(pool, body, self.sig(owner).map(|s| s.ret))
            .into_iter()
            .find(|f| f.site == site)?;
        let TyData::Opaque { args, .. } = pool.get(fact.opaque) else {
            return None;
        };
        Some((args, fact.hidden))
    }
    fn opaque_trait(&self, method: DefId) -> Option<DefId> {
        let ItemData::Method { owner, .. } = &self.p.items.get(method)?.data else {
            return None;
        };
        matches!(self.p.items.get(*owner)?.data, ItemData::Trait(_)).then_some(*owner)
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
    fn cold_transfers(&self, def: DefId, ty: Ty) -> bool {
        self.cold_transfers_declared(def, ty)
    }
    fn parameter_mode(&self, ty: Ty, function: bool) -> hd_tir::own::ParameterMode {
        self.parameter_mode(ty, function)
    }
    fn function_input(&self, ty: Ty) -> hd_tir::own::FunctionInput {
        self.function_input(ty)
    }

    fn transfer_adapter(&self, def: DefId, _args: TyList) -> bool {
        // A summary lends no parameter that holds a `Drop` value
        // (`hd_tir::own::Summary::kept`), so only a cold convention needs
        // the owned call body.
        ProgramEnv::cold_transfer_adapter(self, def)
    }

    fn suspends(&self, def: DefId) -> bool {
        match self.sig(def) {
            Some(s) => s.suspends,
            None => self.init_suspends(def),
        }
    }
    fn row_keys(&self, def: DefId, args: TyList) -> Vec<Ty> {
        let Some(s) = self.sig(def) else {
            return self.init_keys(def);
        };
        let pool = &self.run.pool;
        let row = match pool.get(hd_mono::subst(
            pool,
            self,
            def,
            args,
            pool.intern_ty(&TyData::Row(s.row)),
        )) {
            TyData::Row(r) => r,
            _ => s.row,
        };
        let names = self.run.names();
        let keys: Vec<Ty> = pool
            .row_data(row)
            .keys
            .into_iter()
            .map(|k| self.low(k))
            .collect();
        hd_mono::key_order(pool, &|d| names.path_hash(d), keys)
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
    fn suspend_def(&self) -> DefId {
        self.run.known.suspend
    }
    fn drop_items(&self) -> Option<(DefId, DefId)> {
        Some((self.run.known.drop_trait, self.run.known.drop_method))
    }
    fn copy_clone(&self) -> DefId {
        self.run.known.copy_clone
    }
    fn is_derived_newtype_impl(&self, impl_: DefId) -> bool {
        let Some(it) = self.p.items.get(impl_) else {
            return false;
        };
        let ItemData::Impl { self_ty, kind, .. } = &it.data else {
            return false;
        };
        if *kind != hd_resolve::ImplKind::Derived {
            return false;
        }
        matches!(self.run.pool.get(*self_ty), TyData::Adt(AdtId::Declared(def), _) if self.p.items.get(def).is_some_and(|i| matches!(i.data, ItemData::Newtype(..))))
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
    fn trait_methods(&self, trait_: DefId) -> Vec<DefId> {
        match self.p.items.get(trait_).map(|i| &i.data) {
            // A method the compiler lowers at each call (`Inspectable`'s
            // `downcast`) has no slot, nor has an associated function: it
            // has no receiver to dispatch on, so it is unavailable on a
            // trait value (trait.dyn.member.assoc-function). A `&self` or
            // `&mut self` method has one: a trait value reference passes
            // its payload, and on a bare trait value the slot traps
            // (`hd_mono::SlotRecv`).
            Some(ItemData::Trait(t)) => t
                .methods
                .iter()
                .map(|m| m.1)
                .filter(|&method| self.trait_method_dispatches(trait_, method))
                .collect(),
            _ => Vec::new(),
        }
    }
    fn trait_arity(&self, trait_: DefId) -> usize {
        self.p.items.get(trait_).map_or(0, |i| i.generics.len())
    }
    fn trait_assocs(&self, trait_: DefId) -> Vec<DefId> {
        match self.p.items.get(trait_).map(|i| &i.data) {
            Some(ItemData::Trait(t)) => t.assoc.iter().map(|a| a.1).collect(),
            _ => Vec::new(),
        }
    }
    fn cold(&self, def: DefId) -> bool {
        self.p
            .items
            .get(def)
            .is_some_and(|i| i.inline() == hd_resolve::iface::COLD)
    }
    fn never_inline(&self, def: DefId) -> bool {
        self.p.items.get(def).is_some_and(|i| {
            matches!(
                i.inline(),
                hd_resolve::iface::INLINE_NEVER | hd_resolve::iface::COLD
            )
        })
    }
    fn builtin(&self, def: DefId) -> Option<hd_base::BuiltinOp> {
        self.p.items.get(def)?.builtin()
    }
    fn builtin_reads(&self, def: DefId) -> Option<u64> {
        let reads = self.p.items.get(def)?.builtin_reads(&self.run.pool)?;
        (!self.has_body(def)).then_some(reads)
    }
    fn intrinsic(&self, def: DefId) -> Option<String> {
        let k = self.p.items.get(def)?.intrinsic()?;
        Some(self.run.syms.resolve(k).to_owned())
    }
    fn host_intrinsic(&self, key: &str) -> bool {
        hd_resolve::intrinsics::crosses_host(key)
    }
    fn host_boundary(&self, def: DefId, handle: bool) -> hd_mono::HostBoundary {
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
    fn host_items(&self) -> HostItems {
        self.run.host_items()
    }
    fn c_spans(&self, def: DefId) -> Vec<(u16, Ty)> {
        let Some(item) = def.get().and_then(|d| self.p.items.get(d)) else {
            return Vec::new();
        };
        item.sig().map_or_else(Vec::new, |sig| {
            sig.spans.iter().map(|&(k, e)| (k, self.low(e))).collect()
        })
    }
    fn data_fields(&self, def: DefId) -> Option<Vec<Ty>> {
        match &self.p.items.get(def.get()?)?.data {
            ItemData::Struct(fs, _) => Some(fs.iter().map(|f| self.low(f.ty)).collect()),
            // A newtype is a data value of its one inner value.
            ItemData::Newtype(inner, _) => Some(vec![self.low(*inner)]),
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
    fn is_struct(&self, def: DefId) -> bool {
        // ruled out: an anonymous sum has no nominal declaration.
        if def.get().is_none() {
            return false;
        }
        self.p
            .items
            .get(def)
            .is_some_and(|i| self.run.names().known.is_struct(i))
    }
    fn has_private_field(&self, def: DefId) -> bool {
        // ruled out: an anonymous sum has no nominal declaration.
        if def.get().is_none() {
            return false;
        }
        self.p.items.get(def).is_some_and(
            |i| matches!(&i.data, ItemData::Struct(fs, _) if fs.iter().any(|f| !f.public)),
        )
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
    fn describe(&self, def: DefId) -> String {
        self.run.names().path(def)
    }
    fn impls(&self) -> Impls<'_> {
        self.impls
    }
    fn solving(&self) -> (ImplUniverseId, &GlobalMemo) {
        (self.p.universe, &self.run.memo)
    }
    fn impl_row(&self, impl_: DefId) -> Option<ImplRef> {
        self.p.impl_rows.get(&impl_).copied()
    }
    fn decls(&self) -> &dyn Declarations {
        self
    }
    fn supplied_body(&self, method: DefId, self_ty: Ty) -> StageResult<Option<Vec<Body>>> {
        let Some(family) = self.raw_supplied_family(method, self_ty)? else {
            return Ok(None);
        };
        if !family.index.contains_key(&method) {
            return Ok(None);
        }
        family
            .bodies
            .iter()
            .map(|body| self.owned_generated(body.clone()))
            .collect::<StageResult<Vec<_>>>()
            .map(Some)
    }

    fn build_profile(&self) -> BuildProfile {
        self.run.build_profile
    }
    fn dbg_body(&self, item: DefId, key: &str, ty: Ty, holds: bool) -> StageResult<Body> {
        // `dbg`'s printing bodies (spec/lang/10-modules.md "Debug Printing"):
        // the generator over the type's declaration.
        let names = self.run.names();
        let cx = hd_structure::Cx {
            names: &names,
            items: self.p,
            stage: Stage::Collect,
        };
        let u64_ = Ty::prim(hd_types::Prim::U64);
        let body = match key {
            "dbg_printer" => hd_structure::dbg_printer_body(&cx, item, ty, holds),
            "wire_put" | "wire_take" => {
                hd_structure::wire_codec_body(&cx, item, ty, key == "wire_take")
            }
            "crossing_unique" => hd_structure::unique_body(&cx, item, ty),
            "stub_as" => hd_structure::remote::stub_as_body(&cx, item, ty),
            "interface_of" => {
                // ruled out: std instantiates `interface_of` only at the
                // trait value of `remote::[T]` or of a remote reference.
                let TyData::TraitValue { def, args, .. } = self.run.pool.get(ty) else {
                    return Err(NotImplemented::bug(
                        Stage::Collect,
                        "an interface of no trait",
                    ));
                };
                hd_structure::constant_body(&cx, item, u64_, self.interface(def, args))
            }
            "type_number" => hd_structure::constant_body(&cx, item, u64_, self.type_number(ty)),
            "is_copy" => hd_structure::constant_body(&cx, item, Ty::BOOL, u64::from(holds)),
            "crossing_sent" | "step_sent" => {
                // The parameter's code (`fn.crossing.lift`); a step's row
                // stays open.
                let sig = self.sig(item).ok_or_else(|| {
                    NotImplemented::bug(Stage::Collect, "crossing code without a signature")
                })?;
                let crossing = self.crossing_param(sig, 0, sig.params[0].1);
                // `T` is `ty`; a step's `R`, its second parameter, is the
                // open row, so the code takes the caller's context.
                let open = hd_mono::open_row(&self.run.pool);
                let crossing = self.run.pool.subst(crossing, &|p: hd_types::ParamRef| {
                    (p.owner == item).then_some(if p.index == 0 { ty } else { open })
                });
                hd_structure::remote::crossing_sent_body(&cx, item, crossing)
            }
            "serve" => hd_structure::remote::serve_body(&cx, item, ty, &self.served(ty)),
            "build_id" => hd_structure::constant_body(&cx, item, u64_, self.build_id()),
            _ => hd_structure::debug_texts_body(&cx, item, ty),
        }?;
        // Written at the exact argument, it is its instance's body;
        // `build_id` has none.
        let mut body = body;
        if key == "step_sent" {
            let open = hd_mono::open_row(&self.run.pool);
            self.mark_instance(&mut body, self.run.pool.list(&[ty, open]));
        } else if key != "build_id" {
            self.mark_instance(&mut body, self.run.pool.list(&[ty]));
        }
        self.owned_generated(body)
    }
    fn own_generated(&self, body: Body) -> StageResult<Body> {
        self.owned_generated(body)
    }
    fn lends(&self, item: DefId, args: TyList) -> u64 {
        self.lent_mask(self.node(item, args))
    }
    fn pass_through_parameter(&self, item: DefId) -> Option<u8> {
        self.return_loan_shape(item)
    }
    fn return_loan_parameter(&self, item: DefId, args: TyList) -> Option<u8> {
        self.return_loan_layout(item, args)
    }
    fn stub_answers(&self, trait_: DefId, self_ty: Ty) -> bool {
        Env::stub_answers(self, trait_, self_ty)
    }
    fn debug_trait(&self) -> DefId {
        self.run.known.debug
    }
    fn crossing_items(&self) -> Option<(DefId, DefId, DefId, DefId)> {
        let names = self.run.names();
        let item = |name| names.item(hd_resolve::known::REMOTE_MODULE, name);
        let items = (
            item("crossing_number"),
            item("crossing_run"),
            item("worker_serve"),
            self.run.known.wire,
        );
        (items.0 != DefId::NONE).then_some(items)
    }
    fn crossing_run_body(&self, item: DefId, arms: &[Option<Ty>]) -> StageResult<Body> {
        let names = self.run.names();
        let cx = hd_structure::Cx {
            names: &names,
            items: self.p,
            stage: Stage::Collect,
        };
        self.owned_generated(hd_structure::remote::crossing_run_body(&cx, item, arms)?)
    }
    fn step_items(&self) -> Option<(DefId, DefId)> {
        let names = self.run.names();
        let item = |name| names.item(hd_resolve::known::REMOTE_MODULE, name);
        let items = (item("step_pick"), item("step_serve"));
        (items.0 != DefId::NONE).then_some(items)
    }
    fn step_pick_body(&self, item: DefId, arms: &[Option<Ty>]) -> StageResult<Body> {
        let names = self.run.names();
        let cx = hd_structure::Cx {
            names: &names,
            items: self.p,
            stage: Stage::Collect,
        };
        self.owned_generated(hd_structure::remote::step_pick_body(&cx, item, arms)?)
    }
    fn private_templates(&self) -> (&[(DefId, DefId, DefId)], DefId) {
        let rows = self.p.private_templates.get_or_init(|| {
            let known = &self.run.names().known;
            let traits = [known.dbg_structural, known.wire_structural, known.clone];
            let template = |kind, _| kind == hd_resolve::ImplKind::Template;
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
}

impl hd_structure::Items for ProgramTables {
    fn item(&self, def: DefId) -> Option<&Item> {
        self.items.get(def)
    }
}

impl Declarations for Env<'_> {
    fn sealed(&self) -> &SealedTraits {
        &self.sealed
    }
    fn is_const_slot(&self, def: DefId, index: usize) -> bool {
        self.p
            .items
            .get(def)
            .and_then(|i| i.generics.get(index))
            .is_some_and(|g| g.const_type.is_some())
    }
    fn type_decl(&self, def: DefId) -> TypeDecl {
        self.p
            .items
            .get(def)
            .map_or(TypeDecl::Builtin, Item::type_decl)
    }
    fn supertraits(&self, trait_: DefId) -> &[Ty] {
        self.p.items.get(trait_).map_or(&[], Item::supertraits)
    }
    fn has_unavailable_member(&self, trait_: DefId) -> bool {
        // A `&self` or `&mut self` method is available on a `dyn` value
        // (`trait.dyn.member.other-with-opaque`): a trait value meets its
        // trait's and supertraits' bounds whatever their receivers.
        hd_resolve::declares_assoc_function(|d| self.p.items.get(d), trait_)
    }
    fn is_local(&self, def: DefId) -> bool {
        self.run.names().is_local(def)
    }
    fn excludes_auto_clone(&self, def: DefId) -> bool {
        self.p.items.get(def).is_some_and(Item::excludes_auto_clone)
    }
    fn copy_decl(&self, def: DefId) -> hd_types::CopyDecl {
        self.p
            .items
            .get(def)
            .map_or(hd_types::CopyDecl::Copies, Item::copy_decl)
    }
    fn trait_requires_copy(&self, trait_: DefId) -> bool {
        hd_resolve::iface::trait_implies_copy(
            self.run.pool.types(),
            &|d| self.p.items.get(d),
            self.sealed.copy,
            trait_,
        )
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

impl hd_check::closure_sources::ClosureSources for Run<'_> {
    fn record(&self, item: DefId, sub: u32, file: FileId, node: hd_base::NodeIdx) {
        lock(&self.closure_sources).insert((item, sub), (file, node));
    }

    fn lookup(&self, item: DefId, sub: u32) -> Option<hd_check::closure_sources::ClosureSource> {
        let recorded = lock(&self.closure_sources).get(&(item, sub)).copied();
        let (m, node) = if let Some((file, node)) = recorded {
            (file.idx(), node)
        } else {
            let m = self.item_module(item)?.idx();
            // No checking query here: the source module must already be
            // complete. The body wire's location columns need no types.
            let checked = self.check[m].get()?.as_ref()?;
            let entry = checked.entry.as_deref()?;
            let origins = checked.closure_sources.get_or_init(|| {
                body_index(entry)
                    .into_iter()
                    .flatten()
                    .map(|(key, at)| {
                        (
                            key,
                            ClosureLocations {
                                at,
                                nodes: OnceLock::new(),
                            },
                        )
                    })
                    .collect()
            });
            let key = self.names().path_hash(item);
            let origin = origins
                .get(&key)
                .or_else(|| origins.get(&cfg_body_key(key, self.build_profile)))?;
            let nodes = origin
                .nodes
                .get_or_init(|| hd_tir::wire::read_closure_sources(&entry[origin.at.clone()]));
            (m, *nodes.as_ref()?.get(sub as usize)?)
        };
        let src = self.src(m);
        if node.idx() >= src.parse.tree.len() {
            return None;
        }
        hd_check::closure_sources::ClosureSource::new(
            &src,
            &self.table.files[m],
            src.parse.tree.node(node),
        )
    }
}
