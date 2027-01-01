#![forbid(unsafe_code)]
//! `hd_driver`: thin Rust facade over the self-hosted compiler driver
//! (`selfhost/src/driver/run.hd`, #3384) and the domain-agnostic [`host::DriverHost`].
//!
//! All front/back/link orchestration, cache lookups, REPL session indexing,
//! and span placement run in self-hosted hd stages (`driver` -> `front`, `opt`,
//! `code`, `tir_view`) over one shared `BlobArena` + `KvBoard`. Rust supplies
//! sources, the `CacheStore`, threads/clock, and public API types.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::sched::SerialOrder;
use crate::tir::u32_of;
pub use crate::wasm::views::{CountAction, CountOperation};
pub use crate::wasm::{FunctionOrigins, InstructionOrigin, StaticData, WasmFeatures};
use hd_base::diag::{Code, DiagBuf};
use hd_base::wire::{Reader, Writer};
pub use hd_base::{BuildProfile, EngineTarget, OptLevel, Stage, WasmTarget};
use hd_base::{FileId, Hash128, NodeIdx, NotImplemented, Span, StableHasher};
use hd_cache::{CacheStore, EntryKind, SectionEntry};
use hd_project::{
    MemorySources, Overlay, PackageIn, Role, Scope, ShownRoot, SourceEntry, SourceSet, role_of,
};
#[cfg(feature = "fixtures")]
pub use layouts::{FieldLayout, Niche, Place, TypeLayout};

mod chunks;
pub use chunks::ChunkPrice;
pub mod diagnostics;
pub mod host;
mod host_declarations;
pub mod ide;
#[cfg(feature = "fixtures")]
mod layouts;
mod positions;
mod report;
pub mod sched;
pub mod selfhost;
mod stdlib;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;
pub mod tir;
pub use stdlib::StandardLibrary;
mod toolchains;
mod values;
pub mod wasm;
pub use host_declarations::HostPackage;
pub use positions::{PositionPool, Positions};
pub use report::Counters;
pub use texts::Texts;
pub use toolchains::{Toolchains, compiler, toolchains_for};
pub use values::CachePlace;

/// The file of a test case, and how a manifest names a capability that it needs.
pub type CaseNeed = (String, Vec<String>);

pub(crate) const NOWHERE: Span = Span {
    file: FileId::from_raw(u32::MAX),
    lo: 0,
    hi: 0,
};

thread_local! {
    static COPY_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Names the builds this thread runs next in a checked count report: a
/// conformance case's path.
pub fn copy_report_label(label: &str) {
    COPY_LABEL.with(|l| label.clone_into(&mut l.borrow_mut()));
}

#[cfg(feature = "checked-report")]
fn count_report_label() -> String {
    COPY_LABEL.with(|l| l.borrow().clone())
}

include!(concat!(env!("OUT_DIR"), "/std_manifest.rs"));

/// The virtual file of `std.rt.entry` ([`RT_SOURCE`]): a unit of its own under `rt/`,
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

/// `sources` with the virtual [`ENTRY_PATH`] added when it is missing: a
/// run whose root package is std itself. The set keeps its name and the facts
/// that it holds of its files, so the run parses only the files that changed.
///
/// cost: one lookup, and one stamp of [`RT_SOURCE`] when it is missing.
fn with_entry(sources: &dyn SourceSet) -> Overlay<'_> {
    let missing = sources.read(ENTRY_PATH).is_none();
    Overlay::new(sources, missing.then_some((ENTRY_PATH, RT_SOURCE)))
}

/// The hash of a source set's paths and stamps, which are its texts' hashes
/// (the std part of the toolchain key, `crates/hd_cache/DESIGN.md` §5.3).
/// cost: one listing. It reads no text.
fn sources_hash(sources: &dyn SourceSet, leaf: Option<&str>) -> Hash128 {
    let mut h = StableHasher::new("std-sources");
    for e in sources.list() {
        if leaf != Some(e.path.as_str()) {
            h.str(&e.path);
            h.hash(e.stamp);
        }
    }
    h.finish()
}

/// What a program's toolchain key of this compiler with its own std holds, for
/// the compilers that a cache keeps (`selfhost/src/cache/retire.hd`).
#[must_use]
pub fn build_identity() -> Hash128 {
    hd_base::hash128(format!("{} std={:032x}", compiler(), NATIVE_STD_HASH.0).as_bytes())
}

const LAYOUT: u16 = hd_cache::LAYOUT_VERSION;

/// The caller's clock, for stage times only (never in an output).
pub trait Clock: Sync {
    fn now_ns(&self) -> u64;
}

/// A clock that reads zero: the browser and deterministic tests.
pub struct NoClock;

impl Clock for NoClock {
    fn now_ns(&self) -> u64 {
        0
    }
}

/// Which executor runs the graph (`docs/compiler/scheduler.md` §6.2).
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
    /// (`selfhost/src/bin/tir_view_stage.hd`).
    pub render_tir: &'a [&'a str],
    pub sources: &'a dyn SourceSet,
    pub store: &'a dyn CacheStore,
    pub clock: &'a dyn Clock,
    pub executor: Executor,
}

impl<'a> Host<'a> {
    /// A host that renders no bodies, reads no clock and runs the graph
    /// serially in priority order: what tests and the web compiler
    /// build on, varying a field with `..`.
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
    /// root. `modules` limits the cases to those modules (`hd test FILE`, `hd
    /// test --affected`), `filter` to the names that contain it
    /// (`cli.test.filter`). Without `link` the run only lists the cases, none
    /// of which has [`TestCase::run`], and collects and links nothing.
    Tests {
        modules: Option<Vec<String>>,
        filter: Option<String>,
        link: bool,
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

/// One program of a test run (`docs/compiler/engines-and-test-runner.md`
/// §19.1), built on its own: the unit tests', an integration test file's or a
/// doc test's (`selfhost/src/modules/test_programs.hd`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestProgram {
    /// Its own file; `None` for the unit tests'.
    pub file: Option<String>,
    /// The files that its build links, in the order of the package's list.
    pub keep: Vec<String>,
    /// The module whose cases it selects ([`Goal::Tests`]).
    pub module: Option<String>,
    /// Whether it has integration tests or a doc test, which run in the
    /// package's directory (`cli.test.env.cwd`).
    pub here: bool,
}

/// What a test run of a package tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tested<'a> {
    /// The one file of `hd test FILE`.
    pub only: Option<&'a str>,
    /// The files that hold a doc test each (`module.test.doc.program`).
    pub docs: &'a [String],
    /// Whether the integration tests are part of the unit tests' program.
    pub joined: bool,
}

/// The programs that a test run of `package` builds over `sources`, which hd
/// decides (`selfhost/src/modules/test_programs.hd`). Without a module table
/// one program has every file, and its build reports why.
///
/// cost: one job of the stage, and the skims of the files that it reads.
#[must_use]
pub fn test_programs(
    package: &str,
    sources: &dyn SourceSet,
    tested: &Tested<'_>,
    store: &dyn CacheStore,
) -> Vec<TestProgram> {
    let mut wanted = Writer::default();
    w_opt(&mut wanted, tested.only);
    w_strs(&mut wanted, tested.docs);
    wanted.u8(u8::from(tested.joined));
    let found = tool_answer(package, sources, store, b'e', &wanted.bytes, |r, files| {
        let name = |at: u32| Some(files.get(at as usize)?.path.clone());
        (0..r.count())
            .map(|_| {
                let (own, keep, named, module) =
                    (r.u32(), r_u32s(r), r.u8() == 1, r.str().to_owned());
                Some(TestProgram {
                    file: if own == u32::MAX {
                        None
                    } else {
                        Some(name(own)?)
                    },
                    keep: keep.into_iter().map(name).collect::<Option<_>>()?,
                    module: named.then_some(module),
                    here: r.u8() == 1,
                })
            })
            .collect()
    });
    found.unwrap_or_else(|_| {
        vec![TestProgram {
            file: None,
            keep: sources.list().into_iter().map(|e| e.path).collect(),
            module: None,
            here: false,
        }]
    })
}

/// A body as collection reads it, after the ownership passes
/// (`docs/compiler/tir-v2.md`, "Where and when the passes run"): its
/// readable text (`selfhost/src/bin/tir_view_stage.hd`) and each instruction's
/// syntax node, which the `own` fixture view places it by.
#[derive(Clone, Debug)]
pub struct OwnText {
    pub text: String,
    pub syn: Vec<NodeIdx>,
}

/// A concrete type that a fixture's module declares, by its stable path.
#[cfg(feature = "fixtures")]
#[derive(Clone, Debug)]
pub struct FixtureLayout {
    pub item: String,
    pub layout: TypeLayout,
}

/// What the modules a session built so far hold, for the build of its next
/// module ([`Packages::session`]), such as the inputs before a REPL input.
/// Stored as opaque zero-copy delta blobs decoded by
/// `selfhost/src/driver/session.hd`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    linked: bool,
    deltas: Vec<Arc<[u8]>>,
}

impl Session {
    /// Starts compilation of initialized base/extension REPL modules.
    #[must_use]
    pub fn linked() -> Session {
        Session {
            linked: true,
            deltas: Vec::new(),
        }
    }

    /// Adds cached source/check entries and linker state from an input.
    pub fn add(&mut self, added: Session) {
        self.deltas.extend(added.deltas);
        if added.linked {
            self.linked = true;
        }
    }
}

/// The result of a run.
#[derive(Default)]
pub struct Output {
    /// What the linter found, before any policy ([`Packages::lints`]).
    pub analysis_diags: DiagBuf,
    /// With [`Packages::grants`]: the report of each capability that an entry
    /// point needs and the manifest does not list, used by the linked code or
    /// not (`cli.cap.total.needs`).
    pub ungranted: Vec<diagnostics::Diag>,
    /// And each need of a test case.
    pub case_needs: Vec<CaseNeed>,
    /// With [`Packages::c_tables`]: what the packages say of their host
    /// traits, with the C table of each that a C library provides
    /// (`selfhost/src/graph/owners.hd`). A trait whose check failed has none.
    pub c_tables: Vec<u8>,
    pub wasm: Option<Vec<u8>>,
    /// With [`Packages::test_chunks`], a test program split into chunks
    /// (`docs/compiler/engines-and-test-runner.md` §19.1): each chunk's
    /// program, which [`TestCase::chunk`] numbers, and `wasm` is `None`.
    /// Empty when the cases are one program.
    pub chunks: Vec<Vec<u8>>,
    /// Off-band instruction origins, when `Packages::instruction_origins` is enabled.
    pub instruction_origins: Vec<FunctionOrigins>,
    /// In content order, each once ([`Output::add`]).
    pub diags: DiagBuf,
    /// The report of each of `diags`.
    pub reports: Vec<diagnostics::Diag>,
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
    /// Per file, the hash of its text,
    /// from the skims this run made or its set's last-run record; `None`
    /// for a file it did not skim. A caller fingerprints sources with it
    /// instead of reading every text.
    pub source_hashes: Vec<Option<Hash128>>,
    /// Per file, its module's path.
    pub modules: Vec<String>,
    /// Per file, its module's `check` entry, which [`Output::positions`]
    /// reads.
    checks: Vec<Option<Entry>>,
    /// Per file, the line of each of its code lines, from its skim, which the
    /// places in a `check` entry count from.
    code_lines: Vec<Arc<[u8]>>,
    /// The profile that the run built.
    profile: BuildProfile,
    /// Per file, its module's path as a panic frame names it
    /// (`cli.test.report.frame`), which [`Output::positions`] reads.
    printed: Vec<String>,
    /// Each selected test case's body, by its stable item path
    /// (`shop/$test0`), with the case's registered name.
    test_bodies: Vec<(String, String)>,
    /// How user text shows the module roots that differ from their
    /// package's identifier or share its name (`ModuleTable::shown_roots`).
    pub shown_roots: Vec<ShownRoot>,
    pub counters: Counters,
    /// Each built unit interface's blob, by unit path.
    pub ifaces: Vec<(String, CacheSection)>,
    /// Public modules of the package and dependencies, as seen by
    /// an importer outside the package. Empty without `doc_scopes`.
    pub doc_pages: Vec<String>,
    /// With [`Packages::doc_scopes`], each module of the root package with
    /// the names its scope binds: its own declarations and its `use`s.
    /// Each scope is as `scope_names` of `selfhost/src/front/coordinator.hd`
    /// writes it.
    pub scopes: Vec<(String, Vec<u8>)>,
    /// With a [`Packages::query`], the front stage's answer to it, as
    /// `selfhost/src/ide/wire.hd` reads it.
    pub editor: Option<Vec<u8>>,
    /// Readable TIR of the bodies a `Host::render_tir` named, by item path.
    pub tir_text: BTreeMap<String, String>,
    /// The bodies a `Host::render_tir` named that collection read, after
    /// the ownership passes, by item path.
    pub own_text: BTreeMap<String, OwnText>,
    /// Deterministic development fixture notes, separate from language diagnostics.
    pub fixture_notes: Vec<String>,
    /// Actual backend layouts of a development fixture's concrete struct declarations.
    #[cfg(feature = "fixtures")]
    pub fixture_layouts: Vec<FixtureLayout>,
    /// A test run's selected cases, in content order.
    pub tests: Vec<TestCase>,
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
    /// The toolchain key of the run's program (`crates/hd_cache/DESIGN.md`
    /// §5.3): the compiler build and the std sources it built with.
    pub toolchain: Hash128,
    /// The content key of the pipeline that built this output
    /// (`docs/compiler/optimizer.md` (optimization pipelines) §3.2), for its `target` and `level`.
    pub pipeline: Hash128,
}

impl Output {
    /// Diagnostics as `severity: file:lo..hi: code: message`, for tests.
    #[must_use]
    pub fn render(&self) -> String {
        use std::fmt::Write as _;
        let at = |s: Span| format!("{}:{}..{}", self.file_name(s), s.lo, s.hi);
        let mut out = String::new();
        for (row, report) in self.diags.rows().zip(&self.reports) {
            let code = report
                .code
                .as_ref()
                .map_or(String::new(), |c| format!("{}: ", c.as_str()));
            let (severity, place) = (report.severity_word(), at(row.primary));
            let _ = writeln!(out, "{severity}: {place}: {code}{}", report.message);
            for (span, message) in row.labels {
                let _ = writeln!(out, "  note: {}: {message}", at(span));
            }
        }
        out
    }

    /// Adds what a caller found, such as a linter.
    pub fn add(&mut self, found: &DiagBuf) {
        self.diags.append(found);
        self.settle();
    }

    /// Puts what the lints found in the place of the diagnostics.
    pub fn show_findings(&mut self) {
        std::mem::swap(&mut self.diags, &mut self.analysis_diags);
        self.settle();
    }

    /// Orders the diagnostics and makes the report of each.
    fn settle(&mut self) {
        let files = diagnostics::Files {
            names: &self.files,
            modules: &self.modules,
            roots: &self.shown_roots,
            text: &|file| Arc::clone(&self.texts[file]),
        };
        self.reports = files.settle(&mut self.diags);
    }

    /// What says where the built program's code stands in its sources
    /// (`docs/compiler/wasm.md` §15.9), its modules kept in `pool`
    /// with those of the command's other programs.
    #[must_use]
    pub fn positions(&self, pool: &mut PositionPool) -> Positions {
        Positions::new(pool, self)
    }

    /// The bodies of the module at place `m` as its `check` entry stores them,
    /// each with its path; none when the run read no entry of it.
    #[must_use]
    pub fn bodies(&self, m: usize) -> Vec<(String, Vec<u8>)> {
        let Some([_, _, _, bodies, _, _, _, frames, ..]) =
            self.checks.get(m).and_then(Option::as_ref).map(|c| &c[..])
        else {
            return Vec::new();
        };
        let (mut br, mut fr) = (Reader::new(bodies), Reader::new(frames));
        fr.count();
        // The index of each, then the rest of each, after a row for each
        // (`selfhost/src/check/kept.hd`).
        let rows: Vec<(u8, usize, usize)> = (0..br.count())
            .map(|_| {
                br.hash();
                let of = br.u8();
                br.hash();
                (of, br.u32() as usize, br.u32() as usize)
            })
            .collect();
        let indexes: usize = rows.iter().map(|row| row.1).sum();
        let whole: usize = rows.iter().map(|row| row.1 + row.2).sum();
        let (mut index, mut rest) = bodies[bodies.len() - whole..].split_at(indexes);
        let want = match self.profile {
            BuildProfile::Checked => 2u8,
            BuildProfile::Release => 4u8,
        };
        let mut out = Vec::new();
        for (of, index_len, len) in rows {
            let (own_index, own_rest);
            (own_index, index) = index.split_at(index_len);
            (own_rest, rest) = rest.split_at(len);
            let path = fr.str().to_owned();
            fr.str();
            fr.u8();
            for _ in 0..fr.count() {
                fr.u32();
                fr.str();
            }
            fr.blob();
            if of == 0 || of == want {
                out.push((path, [own_rest, own_index].concat()));
            }
        }
        out
    }

    fn file_name(&self, s: Span) -> String {
        s.file
            .get()
            .and_then(|_| self.files.get(s.file.idx()).cloned())
            .unwrap_or_default()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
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
    /// The keys of the `[capabilities]` and of the `[dev-capabilities]` of the
    /// root's manifest, for a run that says what its entry points need beside
    /// them ([`Output::ungranted`]). No cache key has them.
    pub grants: Option<[Vec<String>; 2]>,
    /// Expose the C table of each root-package host trait bound to a C
    /// provider, from its checked signatures (`Output::c_tables`), for the
    /// header `hd build` writes (`cli.host.c.header`).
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
    /// The engine the build is tuned for (`docs/compiler/optimizer.md` (optimization pipelines) §5). With
    /// `level` it selects the pipeline (`selfhost/src/opt/pipeline.hd`) and the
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
    /// Whether the output holds each root-package module's scope
    /// ([`Output::scopes`]), which `hd doc` resolves its links in.
    pub doc_scopes: bool,
    /// Whether the linter runs over each module of the root package without
    /// an error, and over what a check says of fetched packages
    /// ([`Output::analysis_diags`]).
    pub lints: bool,
    /// Outputs requested for [`Goal::Analyze`] and [`Goal::CheckTests`].
    pub check_output: CheckOutput,
    /// For `Goal::Analyze` and `Goal::CheckTests`: the files whose modules
    /// are checked, with every module they use, deeply, and the units of
    /// those modules' closures (`hd check FILE`, `crates/hd_command/DESIGN.md`
    /// §7.2). `None` checks the whole package.
    pub check_roots: Option<Vec<String>>,
    /// A source position whose name the run resolves for an editor
    /// ([`Output::editor`], `ide.rs`). Its module reads its whole
    /// `check` entry instead of the compact row a warm check takes.
    pub query: Option<ide::Query>,
    /// Cached source/check entries and the linking ABI of earlier REPL
    /// inputs: the build links as one more module of that session.
    pub session: Option<&'a Session>,
    /// For a `Goal::ReplInput { input }` with a session: build every input
    /// from this number to `input` as one module, for a rebuild that holds
    /// many inputs in one instance (`docs/compiler/live-execution.md`
    /// §5.4). The sources hold each one's `repl#K` file. Input `K`'s top
    /// level runs from the exports `hd.init.K` and `hd.poll.K`. A session's
    /// next input passes its own number: the inputs before it are read
    /// from the session (`selfhost/src/driver/session.hd`), so a build's work
    /// does not grow with the session (#2841). `None` builds `input` alone,
    /// whose exports are `hd.init` and `hd.poll`.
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
    /// A native build and a run of that build name the same artifact
    /// whenever no package provider can change the selected engine.
    #[must_use]
    pub fn wasm_features(&self) -> HostTargets<WasmFeatures> {
        let Some(mut targets) = self.features else {
            return HostTargets::fixed(WasmFeatures::for_target(self.target));
        };
        let (mut native, mut external) = (false, false);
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

/// A validated cache payload that retains the store's backing allocation. Of
/// one that the entry has packed, each block is unpacked when a reader first
/// looks at it, and copies of the section share that: an edit reads the entries
/// of the whole program, and looks at little of them. Its length it tells
/// without that.
#[derive(Clone)]
pub struct CacheSection {
    bytes: SectionBytes,
    range: std::ops::Range<usize>,
}

#[derive(Clone)]
enum SectionBytes {
    Plain(Arc<[u8]>),
    Packed(Arc<PackedSection>),
}

struct PackedSection {
    entry: Arc<[u8]>,
    payload: std::ops::Range<usize>,
    len: usize,
    /// None for a section of one block, which is then the whole.
    blocks: Box<[std::sync::OnceLock<Vec<u8>>]>,
    whole: std::sync::OnceLock<Vec<u8>>,
}

/// So many plain bytes are worth the threads that wait: 0.1 ms of work.
const PARALLEL: usize = 128 << 10;

/// Unpacks the blocks that `parts` of sections are in, on several threads if
/// they are many. cost: these blocks, each once, and a look at each that one of
/// `parts` is in.
fn open_blocks<'a>(parts: impl Iterator<Item = (&'a CacheSection, std::ops::Range<usize>)>) {
    let mut closed: Vec<(&PackedSection, usize)> = Vec::new();
    let mut len = 0;
    for (section, range) in parts {
        let SectionBytes::Packed(packed) = &section.bytes else {
            continue;
        };
        if range.is_empty() || range.end > section.len() || packed.whole.get().is_some() {
            continue;
        }
        let (first, last) = (
            section.range.start + range.start,
            section.range.start + range.end - 1,
        );
        for n in SectionEntry::block_of(first)..=SectionEntry::block_of(last) {
            let open = (packed.blocks.get(n)).is_some_and(|block| block.get().is_some())
                || packed.plain_block(n).is_some();
            // The next part of a section is often in the same block.
            let same = |&(there, m): &(&PackedSection, usize)| {
                m == n && std::ptr::eq(there, Arc::as_ptr(packed))
            };
            if !open && !closed.last().is_some_and(same) {
                closed.push((packed, n));
                len += packed.block_len(n);
            }
        }
    }
    if len >= PARALLEL {
        sched::par_map(&closed, |(packed, n)| {
            packed.block(*n);
        });
    }
}

impl PackedSection {
    fn unpack(&self, n: usize, to: &mut [u8]) {
        let payload = &self.entry[self.payload.clone()];
        // ruled out: the store gave an entry whose sum is right.
        SectionEntry::unpack_block(payload, n, to).expect("a cache section that unpacks");
    }

    /// cost: its bytes, once.
    fn whole(&self) -> &[u8] {
        self.whole.get_or_init(|| {
            let mut plain = vec![0; self.len];
            if self.blocks.is_empty() {
                self.unpack(0, &mut plain);
                return plain;
            }
            let mut rest = &mut plain[..];
            let mut blocks = Vec::with_capacity(self.blocks.len());
            for at in SectionEntry::blocks(self.len) {
                let (block, after) = rest.split_at_mut(at.len());
                blocks.push(Mutex::new(block));
                rest = after;
            }
            let numbers: Vec<usize> = (0..blocks.len()).collect();
            let unpack = |&n: &usize| self.unpack(n, &mut lock(&blocks[n]));
            if self.len < PARALLEL {
                numbers.iter().for_each(unpack);
            } else {
                sched::par_map(&numbers, unpack);
            }
            drop(blocks);
            plain
        })
    }

    fn block_len(&self, n: usize) -> usize {
        SectionEntry::block_at(self.len, n).len()
    }

    /// Block `n`, if the entry has its plain bytes.
    fn plain_block(&self, n: usize) -> Option<&[u8]> {
        let block = SectionEntry::block(&self.entry[self.payload.clone()], n)?;
        (block.len() == self.block_len(n)).then_some(block)
    }

    /// The plain bytes of block `n`. cost: these, once.
    fn block(&self, n: usize) -> &[u8] {
        let Some(block) = self.blocks.get(n) else {
            return self.whole();
        };
        if let Some(plain) = self.plain_block(n) {
            return plain;
        }
        block.get_or_init(|| {
            let mut plain = vec![0; self.block_len(n)];
            self.unpack(n, &mut plain);
            plain
        })
    }

    /// The bytes `range`, which are in it. cost: the blocks that they are in,
    /// each once, and a copy if these are several.
    fn read(&self, range: std::ops::Range<usize>) -> Cow<'_, [u8]> {
        if self.blocks.is_empty() || self.whole.get().is_some() {
            return Cow::Borrowed(&self.whole()[range]);
        }
        let mut out = Cow::Borrowed(&[][..]);
        if range.is_empty() {
            return out;
        }
        let first = SectionEntry::block_of(range.start);
        for n in first..=SectionEntry::block_of(range.end - 1) {
            let at = SectionEntry::block_at(self.len, n);
            let block = self.block(n);
            let (from, to) = (range.start.max(at.start), range.end.min(at.end));
            let part = &block[from - at.start..to - at.start];
            if out.is_empty() {
                out = Cow::Borrowed(part);
            } else {
                out.to_mut().extend_from_slice(part);
            }
        }
        out
    }
}

impl CacheSection {
    fn whole(bytes: Arc<[u8]>) -> CacheSection {
        let (range, bytes) = (0..bytes.len(), SectionBytes::Plain(bytes));
        CacheSection { bytes, range }
    }

    /// The plain bytes of the section that it is of. cost: these, once, if that
    /// is packed.
    fn backing(&self) -> &[u8] {
        match &self.bytes {
            SectionBytes::Plain(bytes) => bytes,
            SectionBytes::Packed(packed) => packed.whole(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.range.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.range.is_empty()
    }

    /// The bytes `range` of these, or none when they end before it does. A
    /// reader of a part asks here and not for the whole.
    pub(crate) fn read(&self, range: std::ops::Range<usize>) -> Option<Cow<'_, [u8]>> {
        if range.start > range.end || range.end > self.len() {
            return None;
        }
        let range = self.range.start + range.start..self.range.start + range.end;
        Some(match &self.bytes {
            SectionBytes::Plain(bytes) => Cow::Borrowed(&bytes[range]),
            SectionBytes::Packed(packed) => packed.read(range),
        })
    }

    pub(crate) fn into_arc(self) -> Arc<[u8]> {
        match self.bytes {
            SectionBytes::Plain(bytes) if self.range == (0..bytes.len()) => bytes,
            _ => Arc::from(&*self),
        }
    }

    /// The bytes `range` of these, in the same allocation.
    fn slice(&self, range: std::ops::Range<usize>) -> CacheSection {
        let start = self.range.start;
        CacheSection {
            bytes: self.bytes.clone(),
            range: start + range.start..start + range.end,
        }
    }

    /// The section whose `payload` a reader of `entry` gave.
    fn part(entry: &Arc<[u8]>, section: SectionEntry, payload: &[u8]) -> Option<CacheSection> {
        let start = payload.as_ptr().addr().checked_sub(entry.as_ptr().addr())?;
        let range = start..start.checked_add(payload.len())?;
        entry.get(range.clone())?;
        let entry = Arc::clone(entry);
        if !section.is_packed() {
            let bytes = SectionBytes::Plain(entry);
            return Some(CacheSection { bytes, range });
        }
        let len = section.plain_len(payload)?;
        let blocks = SectionEntry::blocks(len).len();
        let blocks = if blocks > 1 { blocks } else { 0 };
        let packed = PackedSection {
            entry,
            payload: range,
            len,
            blocks: (0..blocks).map(|_| std::sync::OnceLock::new()).collect(),
            whole: std::sync::OnceLock::new(),
        };
        Some(CacheSection {
            bytes: SectionBytes::Packed(Arc::new(packed)),
            range: 0..len,
        })
    }
}

/// The sections of a module's `check` entry.
pub(crate) type Entry = Arc<[CacheSection]>;

impl std::ops::Deref for CacheSection {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.backing()[self.range.clone()]
    }
}

impl PartialEq for CacheSection {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for CacheSection {}

impl std::fmt::Debug for CacheSection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.len())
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
        .map(|(section, payload)| CacheSection::part(bytes, section, payload))
        .collect()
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
    let key = Toolchains::of(
        WasmTarget::Wasm32,
        &format!("engine;std={:032x};{level:?}", host.std.hash.0),
    )
    .program;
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
    diags.error(&Code::INVALID_MANIFEST, NOWHERE, &message);
}

/// `build`, for a root package with dependencies.
#[must_use]
pub fn build_packages(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
) -> Output {
    build_packages_inner(host, package, packages, goal, false).0
}

/// Resolves the selected graph's interfaces without checking bodies or emitting.
/// The bytes are what the packages say of their host traits
/// (`selfhost/src/graph/owners.hd`), by which the caller knows which it grants.
/// Existing interface records are reused by the subsequent check/build.
#[must_use]
pub fn package_hosts(host: &Host<'_>, package: &str, packages: &Packages<'_>) -> (Output, Vec<u8>) {
    build_packages_inner(host, package, packages, &Goal::Analyze, true)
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

fn listing(packages: &[PackageIn<'_>]) -> Vec<Vec<SourceEntry>> {
    packages
        .iter()
        .map(|p| {
            p.sources
                .list()
                .into_iter()
                .filter(|e| p.scope == Scope::All || role_of(&e.path) == Role::Lib)
                .collect()
        })
        .collect()
}

fn stage_of(kind: &str) -> Stage {
    match kind {
        "Parse" => Stage::Parse,
        "UnitIface" => Stage::UnitIface,
        "HeaderCheck" => Stage::HeaderCheck,
        "ModulePrep" | "Body" => Stage::Body,
        "Together" | "PackageResult" => Stage::PackageResult,
        "Collect" => Stage::Collect,
        "Emit" => Stage::Emit,
        "Link" => Stage::Link,
        _ => Stage::UnitGraph,
    }
}

fn pipeline_key(
    (target, level): (EngineTarget, OptLevel),
    profile: BuildProfile,
    checked: bool,
    verify: bool,
) -> Hash128 {
    let mut h = StableHasher::new("body-steps");
    for on in [
        target == EngineTarget::Native,
        level == OptLevel::Optimized,
        profile == BuildProfile::Release,
        checked,
        verify,
    ] {
        h.u8(u8::from(on));
    }
    h.finish()
}

#[allow(clippy::too_many_lines)]
fn build_packages_inner(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
    metadata_only: bool,
) -> (Output, Vec<u8>) {
    let supplied_std = (package != "std").then_some(host.std);
    let root_std;
    let std: &dyn SourceSet = if let Some(e) = supplied_std {
        e
    } else {
        root_std = with_entry(host.sources);
        &root_std
    };
    let ins = package_ins(host, package, packages, std);
    let sets: Vec<&dyn SourceSet> = ins.iter().map(|p| p.sources).collect();
    let std_hash = supplied_std.map_or_else(|| sources_hash(std, packages.std_leaf), |e| e.hash);
    let toolchains = Toolchains::of(
        packages.wasm_target,
        &format!("a1=bounded;std={:032x}", std_hash.0),
    );
    let toolchain = toolchains.program;
    host.store.runs(&toolchains.all());
    if host.std.has_read_errors() {
        let mut diags = DiagBuf::default();
        std_source_error(host.std, &mut diags);
        return (failed_output(diags, packages, toolchain), Vec::new());
    }
    let build_profile = match goal {
        Goal::Program { .. } | Goal::ReplInput { .. } | Goal::Fixture { .. } | Goal::Engine => {
            packages.build_profile
        }
        Goal::Tests { .. } | Goal::Scenario { .. } | Goal::Analyze | Goal::CheckTests => {
            BuildProfile::Checked
        }
    };
    let checked = cfg!(feature = "checked-builds") && packages.checked;
    let verify_own = cfg!(debug_assertions)
        || (cfg!(feature = "checked-builds") && (packages.checked || packages.verify_own));
    let pipeline = pipeline_key(
        (packages.target, packages.level),
        build_profile,
        checked,
        verify_own,
    );
    let threads = host.executor.threads();
    let listed = listing(&ins);

    // One unified DriverHost for all slots (0=driver, 1=front, 2=opt, 3=code, 4=tir_view).
    let keep = host::HostKeep::standard(threads);
    #[cfg(feature = "testing")]
    keep.register_session(4, selfhost::Session::holding_tir_view(threads));

    // Push REPL session deltas zero-copy into BlobArena.
    let session_deltas: Vec<u32> = packages.session.map_or_default(|s| {
        s.deltas
            .iter()
            .map(|d| keep.blobs.push(CacheSection::whole(Arc::clone(d))))
            .collect()
    });

    let req = encode_driver_request(
        host,
        package,
        packages,
        goal,
        metadata_only,
        &ins,
        &sets,
        &listed,
        &toolchains,
        build_profile,
        checked,
        verify_own,
        threads,
        &session_deltas,
    );
    // After the packages' sets: every source of a package that is on disk, by
    // which the check of `[host]` reads a module that this build leaves out.
    let mut sets = sets;
    sets.extend_from_slice(&packages.host_declaration_sources);
    let driver = host::DriverHost::new(host, toolchains, Arc::clone(&keep), sets, listed, stage_of);
    let reply = driver.run_coordinator(req);
    keep.end_stages();

    if host.std.has_read_errors() {
        let mut diags = DiagBuf::default();
        std_source_error(host.std, &mut diags);
        return (failed_output(diags, packages, toolchain), Vec::new());
    }
    if let Some(why) = driver.changed() {
        let mut diags = DiagBuf::default();
        diags.internal_error(NOWHERE, why);
        return (failed_output(diags, packages, toolchain), Vec::new());
    }
    if let Some((stage, bug)) = lock(&driver.stage_stop).take() {
        return (
            stop_output(&keep, stage, &bug, packages, toolchain),
            Vec::new(),
        );
    }
    let bytes = match reply {
        Ok(b) => b,
        Err(bug) => {
            return (
                stop_output(&keep, bug.stage, &bug, packages, toolchain),
                Vec::new(),
            );
        }
    };
    let _span = hd_base::trace::span("phase", || "output".to_owned());
    let Some((mut out, owners)) = decode_driver_done(
        &driver,
        packages,
        goal,
        metadata_only,
        toolchain,
        build_profile,
        pipeline,
        &bytes,
    ) else {
        let mut diags = DiagBuf::default();
        diagnostics::report_stop(
            &mut diags,
            Stage::UnitGraph,
            &NotImplemented::bug(Stage::UnitGraph, "the driver stage result does not read"),
        );
        return (failed_output(diags, packages, toolchain), Vec::new());
    };
    out.texts = driver
        .root_run
        .sources
        .texts
        .get()
        .cloned()
        .unwrap_or_default()
        .detach();
    out.settle();
    #[cfg(feature = "checked-report")]
    if packages.checked && packages.report && (out.wasm.is_some() || !out.chunks.is_empty()) {
        let positions = out.positions(&mut PositionPool::default());
        let label = count_report_label();
        let mut failed = DiagBuf::default();
        for wasm in out.wasm.iter_mut().chain(&mut out.chunks) {
            match positions.sites(wasm, &label) {
                Ok(sites) => wasm.extend(sites),
                Err(why) => failed.internal_error(NOWHERE, &why),
            }
        }
        if !failed.is_empty() {
            out.add(&failed);
        }
    }
    (out, if metadata_only { owners } else { Vec::new() })
}

fn stop_output(
    keep: &host::HostKeep,
    stage: Stage,
    bug: &NotImplemented,
    packages: &Packages<'_>,
    toolchain: Hash128,
) -> Output {
    let mut diags = DiagBuf::default();
    let s = if keep.ended_by(bug) == Some(true) {
        bug.stage
    } else {
        stage
    };
    diagnostics::report_stop(&mut diags, s, bug);
    failed_output(diags, packages, toolchain)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn encode_driver_request(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
    metadata_only: bool,
    ins: &[PackageIn<'_>],
    sets: &[&dyn SourceSet],
    listed: &[Vec<SourceEntry>],
    toolchains: &Toolchains,
    build_profile: BuildProfile,
    checked: bool,
    verify_own: bool,
    threads: usize,
    session_deltas: &[u32],
) -> Vec<u8> {
    let report = cfg!(feature = "checked-report") && checked && packages.report;
    let is_prog = matches!(
        goal,
        Goal::Program { .. }
            | Goal::ReplInput { .. }
            | Goal::Tests { .. }
            | Goal::Scenario { .. }
            | Goal::Fixture { .. }
            | Goal::Engine
    );
    let render_tir =
        cfg!(all(feature = "fixtures", feature = "testing")) && !host.render_tir.is_empty();
    let chunks = packages.test_chunks.filter(|_| {
        matches!(goal, Goal::Tests { .. })
            && !packages.instruction_origins
            && packages.session.is_none()
            && host.render_tir.is_empty()
    });
    let features = packages.wasm_features();
    let features_list = [features.default, features.native, features.external];

    let mut open_w = Writer::default();
    write_packages(&mut open_w, ins, listed);
    let hosts: BTreeMap<usize, &HostPackage> = packages
        .host_packages
        .iter()
        .map(|h| (usize::from(h.package), h))
        .collect();
    for p in 0..ins.len() {
        let hp = hosts.get(&p);
        open_w.u8(u8::from(hp.is_some()));
        if let Some(hp) = hp {
            open_w.str(&hp.identity);
            w_opt(&mut open_w, hp.versioned_source.as_deref());
            open_w.str(&hp.manifest);
            open_w.u32(hp.declarations.as_ref().map_or(1, |t| t.line));
            open_w.len_of(hp.listed());
            for e in hp.listed() {
                open_w.str(&e.trait_path);
                open_w.u32(e.line);
                w_opt(&mut open_w, e.c.as_deref());
            }
        }
    }

    let mut w = Writer::default();
    for key in toolchains.all() {
        w.hash(key);
    }
    w.hash(host.std.hash);
    w.str(package);
    w.str(&hd_project::package_ident(package));
    w.len_of(ins);
    for p in ins {
        w.str(&hd_project::package_ident(p.name));
    }
    let goal_kind: u8 = match goal {
        Goal::Program { .. } => 0,
        Goal::Tests { .. } => 1,
        Goal::Scenario { .. } => 2,
        Goal::Fixture { .. } => 3,
        Goal::Analyze => 4,
        Goal::CheckTests => 5,
        Goal::ReplInput { .. } => 6,
        Goal::Engine => 7,
    };
    w.u8(goal_kind);
    w.str(&format!("{goal:?}"));
    w.str(&format!(
        "{goal:?} {build_profile:?} {chunks:?} {checked} {report}"
    ));
    match goal {
        Goal::Program { entry } => w.str(entry),
        Goal::Tests {
            modules,
            filter,
            link,
        } => {
            w.u8(u8::from(modules.is_some()));
            if let Some(modules) = modules {
                w_strs(&mut w, modules);
            }
            w_opt(&mut w, filter.as_deref());
            w.u8(u8::from(*link));
        }
        Goal::Scenario { entry, hold } => {
            w.str(entry);
            w.u8(u8::from(hold.is_some()));
            if let Some(h) = hold {
                w.str(&h.func);
                w.u8(u8::from(h.active));
            }
        }
        Goal::Fixture { modules } => w_strs(&mut w, modules),
        Goal::ReplInput { input } => {
            w.u32(*input);
            w.u8(u8::from(packages.inputs_from.is_some()));
            if let Some(from) = packages.inputs_from {
                w.u32(from);
            }
            w_u32s(&mut w, packages.failed_inputs);
            let text = (packages.session.is_some()
                && packages.inputs_from == Some(*input)
                && package != "std")
                .then(|| host.sources.text(&hd_project::repl_file(*input)))
                .flatten();
            w_opt(&mut w, text.as_deref());
        }
        Goal::Analyze | Goal::CheckTests | Goal::Engine => {}
    }

    #[cfg(feature = "testing")]
    let (v_stored, arm_prices, forget) = (
        testing::verifies_stored(),
        testing::prices_armed(),
        testing::forget_bits(),
    );
    #[cfg(not(feature = "testing"))]
    let (v_stored, arm_prices, forget) = (false, false, 0u16);

    let flag_bits = [
        packages.single_file,
        metadata_only,
        packages.check_output == CheckOutput::DiagnosticsAndPositions || is_prog,
        packages.doc_scopes,
        packages.c_tables,
        packages.lints,
        packages.wasm_target.is_64(),
        build_profile == BuildProfile::Release,
        checked,
        report,
        verifies_tir(
            cfg!(debug_assertions),
            packages.checked,
            packages.verify_tir,
        ),
        verify_own,
        verify_own && packages.cache_verification == CacheVerification::Always,
        v_stored,
        arm_prices,
        hd_base::trace::on(),
        cfg!(feature = "fixtures"),
        cfg!(feature = "checked-builds"),
        packages.checked || packages.verify_own,
        packages.instruction_origins,
        packages.session.is_some(),
        packages.session.is_some_and(|s| s.linked),
        packages.grants.is_some(),
        packages.query.is_some(),
        packages.host_packages.iter().any(HostPackage::lists),
        packages.target == EngineTarget::Native || packages.wasm_target.is_os_memory(),
        packages.level == OptLevel::Optimized,
        render_tir,
        packages.wasm_target.is_os_memory(),
    ];
    let flags: u32 = flag_bits
        .into_iter()
        .enumerate()
        .fold(0, |acc, (i, on)| acc | (u32::from(on) << i));
    w.u32(flags);
    w.u8((forget & 0xFF) as u8);
    w.u8((forget >> 8) as u8);
    w.u32(u32_of(threads));
    let (order, seed) = match host.executor {
        Executor::Serial(SerialOrder::Fifo) => (0u8, 0u64),
        Executor::Serial(SerialOrder::Shuffled(s)) => (2u8, s),
        Executor::Serial(SerialOrder::Priority) => (1u8, 0u64),
        #[cfg(feature = "threads")]
        Executor::Pool(_) => (1u8, 0u64),
    };
    w.u8(order);
    if order == 2 {
        w.u64(seed);
    }
    for f in features_list {
        w.u8(u8::from(f.native || packages.wasm_target.is_os_memory()));
    }
    for f in features_list {
        w.u8(f.bits());
    }
    w.blob(&open_w.bytes);
    let fetched: Vec<bool> = std::iter::once(false)
        .chain(packages.deps.iter().map(|d| d.fetched))
        .chain(std::iter::once(false))
        .collect();
    w.len_of(ins);
    for (p, set) in sets.iter().enumerate() {
        if let Some(id) = set.identity() {
            w.u8(1);
            w.hash(id);
        } else {
            w.u8(0);
        }
        let mut h = StableHasher::new("unnamed-source-set");
        h.str(ins[p].identity);
        w.hash(h.finish());
        w.u8(u8::from(fetched[p]));
        w.u8(u8::from(set.partial()));
    }
    w.u8(u8::from(packages.profile.is_some()));
    if let Some(ps) = &packages.profile {
        w_strs(&mut w, ps);
    }
    w.u8(u8::from(packages.body_fuel.is_some()));
    if let Some(steps) = packages.body_fuel {
        w.u64(steps);
    }
    w.u8(u8::from(packages.check_roots.is_some()));
    if let Some(rs) = &packages.check_roots {
        w_strs(&mut w, rs);
    }
    if let Some(q) = &packages.query {
        let asks = match q.ask {
            ide::Ask::Complete => 1u8,
            ide::Ask::Refers => 2u8,
            ide::Ask::Uses => 3u8,
            ide::Ask::Annotate => 4u8,
        };
        w.u8(asks);
        w.u32(q.offset);
        w.str(&q.file);
    }
    if render_tir {
        w.len_of(host.render_tir);
        for pat in host.render_tir {
            w.str(pat);
        }
    } else {
        w.u32(0);
    }
    w.u8(u8::from(chunks.is_some()));
    if let Some(c) = chunks {
        w.u64(c.page);
        w.u64(c.relink);
    }
    if let Some(grants) = &packages.grants {
        for keys in grants {
            w_strs(&mut w, keys);
        }
    }
    w_u32s(&mut w, session_deltas);
    // Trailing `driver_stage` / `page_stage` job tag (`DRIVER = b'd'`).
    w.u8(b'd');
    w.bytes
}

struct Planned {
    module: usize,
    item: String,
    case: TestCase,
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn decode_driver_done(
    driver: &host::DriverHost<'_>,
    packages: &Packages<'_>,
    goal: &Goal,
    metadata_only: bool,
    toolchain: Hash128,
    profile: BuildProfile,
    pipeline: Hash128,
    bytes: &[u8],
) -> Option<(Output, Vec<u8>)> {
    let mut r = Reader::new(bytes);
    if r.u8() != 1 {
        return None;
    }
    let front_blob = r.u32();
    let front_sec = driver.keep.blobs.get(front_blob).ok()?;
    let (mut out, mut plan, host_owners) = {
        let _records = hd_base::trace::span("phase", || "records".to_owned());
        let _package_result =
            (!metadata_only).then(|| hd_base::trace::span("task", || "PackageResult".to_owned()));
        decode_front_done(
            driver,
            packages,
            toolchain,
            profile,
            pipeline,
            front_sec.as_bytes(),
        )?
    };
    drop(front_sec);
    let _ = driver.keep.blobs.free(&[front_blob]);

    let mut chunk_cases = Vec::new();
    match r.u8() {
        // BACK_NONE
        0 => {}
        // BACK_CACHED_LINK
        1 => {
            chunk_cases = r_u32s(&mut r);
            let wasm_blobs = r_u32s(&mut r);
            apply_wasms(&driver.keep.blobs, &wasm_blobs, &chunk_cases, &mut out)?;
        }
        // BACK_TIR_ONLY
        2 => {
            read_tir_texts(&mut r, &mut out.tir_text);
        }
        // BACK_OK
        3 => {
            let wasm_blobs = r_u32s(&mut r);
            chunk_cases = r_u32s(&mut r);
            let origins_blob = r.u32();
            let delta_blob = r.u32();
            let notes = r_strs(&mut r);
            let layouts_n = r.count();
            #[cfg(feature = "fixtures")]
            let mut layouts_out = Vec::with_capacity(layouts_n);
            for _ in 0..layouts_n {
                let (item, lbytes) = (r.str(), r.blob());
                #[cfg(feature = "fixtures")]
                if let Some(layout) = layouts::read_layout(lbytes) {
                    layouts_out.push(FixtureLayout {
                        item: item.to_owned(),
                        layout,
                    });
                }
                #[cfg(not(feature = "fixtures"))]
                let _ = (item, lbytes);
            }
            read_tir_texts(&mut r, &mut out.tir_text);
            read_own_texts(&mut r, &mut out.own_text);
            absorb_back_ok_counters(&mut r, &mut out.counters);
            apply_wasms(&driver.keep.blobs, &wasm_blobs, &chunk_cases, &mut out)?;
            if origins_blob != 0 {
                let ob = driver.keep.blobs.get(origins_blob).ok()?;
                if packages.instruction_origins {
                    let mut or = Reader::new(ob.as_bytes());
                    out.instruction_origins = wasm::read_origins(&mut or)?;
                }
                drop(ob);
                let _ = driver.keep.blobs.free(&[origins_blob]);
            }
            if delta_blob != 0 {
                let delta = driver.keep.blobs.read_arc(delta_blob).ok()?;
                let _ = driver.keep.blobs.free(&[delta_blob]);
                out.session_added = Some(Session {
                    linked: true,
                    deltas: vec![delta],
                });
            }
            if !notes.is_empty() || matches!(goal, Goal::Fixture { .. }) {
                out.fixture_notes = notes;
            }
            #[cfg(feature = "fixtures")]
            if !layouts_out.is_empty() || matches!(goal, Goal::Fixture { .. }) {
                out.fixture_layouts = layouts_out;
            }
        }
        // BACK_REFUSED
        4 => {
            let (code, msg, span) = (
                Code::named(r.str()),
                r.str().to_owned(),
                read_opt_span(&mut r),
            );
            read_tir_texts(&mut r, &mut out.tir_text);
            read_own_texts(&mut r, &mut out.own_text);
            absorb_opt_counters(&mut r, &mut out.counters);
            out.diags.error(&code, span.unwrap_or(NOWHERE), &msg);
        }
        // BACK_STOP
        5 => {
            let (stage_tag, kind_tag) = (r.u8(), r.u8());
            let (code, msg) = (r.str().to_owned(), r.str().to_owned());
            let (primary, layout) = (read_opt_span(&mut r), read_opt_span(&mut r));
            read_tir_texts(&mut r, &mut out.tir_text);
            read_own_texts(&mut r, &mut out.own_text);
            absorb_opt_counters(&mut r, &mut out.counters);
            let stage = match stage_tag {
                1 => Stage::Emit,
                2 => Stage::Link,
                3 => Stage::PackageResult,
                _ => Stage::Collect,
            };
            let mut err = match kind_tag {
                1 => NotImplemented::new(stage, msg),
                2 => NotImplemented::limit(stage, Code::named(&code), msg),
                _ => NotImplemented::bug(stage, msg),
            };
            if let Some(span) = primary {
                err = NotImplemented {
                    layout_span: layout.filter(|l| *l != span),
                    ..err.at(span)
                };
            }
            let report_stage = match driver.keep.ended_by(&err) {
                Some(true) => Some(err.stage),
                Some(false) => None,
                None => Some(stage),
            };
            if let Some(s) = report_stage {
                diagnostics::report_stop(&mut out.diags, s, &err);
            }
        }
        _ => return None,
    }
    if !r.ok() || !r.at_end() {
        return None;
    }

    if !chunk_cases.is_empty() {
        plan = rechunk(&plan, &chunk_cases);
    }
    if out.diags.has_errors() {
        out.wasm = None;
        out.chunks.clear();
        out.analysis_diags = DiagBuf::default();
    }
    if out.wasm.is_none() {
        out.session_added = None;
    }
    if packages.c_tables {
        out.c_tables.clone_from(&host_owners);
    }
    out.test_bodies = plan
        .iter()
        .map(|p| {
            (
                format!("{}/{}", p.case.module.replacen('.', "/", 1), p.item),
                p.case.name.clone(),
            )
        })
        .collect();
    out.tests = plan.into_iter().map(|p| p.case).collect();
    out.counters.sort();
    out.counters.trace();
    Some((out, host_owners))
}

#[allow(clippy::too_many_lines)]
fn decode_front_done(
    driver: &host::DriverHost<'_>,
    packages: &Packages<'_>,
    toolchain: Hash128,
    profile: BuildProfile,
    pipeline: Hash128,
    bytes: &[u8],
) -> Option<(Output, Vec<Planned>, Vec<u8>)> {
    let keep = &driver.keep;
    let mut r = Reader::new(bytes);
    let (_stopped, go_on, need_pos, depfiles_hit, has_tir, _has_running) = (
        r.u8() != 0,
        r.u8() != 0,
        r.u8() != 0,
        r.u8(),
        r.u8() != 0,
        r.u8() != 0,
    );
    let full_back = go_on || has_tir;
    let _decided_pkg = r.hash();
    let _decided_settings = r.hash();
    let _build_id = r.u64();
    let _has_pkey = r.u8();
    let _pkey = r.hash();
    let bug = r_opt(&mut r);
    let unsup: Vec<_> = (0..r.count())
        .map(|_| (r.u32() as usize, r.u32(), r.u32(), r.str().to_owned()))
        .collect();
    let poison = r.str().to_owned();
    let mut out = Output {
        diags: DiagBuf::read(&mut r),
        analysis_diags: DiagBuf::read(&mut r),
        profile,
        target: packages.target,
        features: packages.features,
        level: packages.level,
        checked: packages.checked,
        toolchain,
        pipeline,
        ..Output::default()
    };
    if let Some(what) = bug {
        diagnostics::report_stop(
            &mut out.diags,
            Stage::UnitIface,
            &NotImplemented::bug(Stage::UnitIface, what),
        );
    }
    for (m, lo, hi, what) in unsup {
        let stop = NotImplemented::new(Stage::Body, what).at(Span {
            file: FileId::from_raw(u32_of(m)),
            lo,
            hi,
        });
        diagnostics::report_stop(&mut out.diags, Stage::Body, &stop);
    }
    if !poison.is_empty() {
        let stop = NotImplemented::bug(
            Stage::ModuleFinish,
            format!("TIR verifier: invariant 3: poison in `{poison}`, in a program without errors"),
        );
        diagnostics::report_stop(&mut out.diags, Stage::ModuleFinish, &stop);
    }

    for _ in 0..r.count() {
        r.str();
    }
    for _ in 0..r.count() {
        out.files.push(r.str().to_owned());
        out.modules.push(r.str().to_owned());
        r.u32();
        r.u32();
        out.source_hashes.push(Some(r.hash()));
        r.u8();
        out.uses
            .push(r_u32s(&mut r).into_iter().map(|x| x as usize).collect());
        if go_on {
            let n_tu = r.count().checked_mul(4)?;
            r.skip(n_tu);
            let n_deps = r.count().checked_mul(4)?;
            r.skip(n_deps);
        }
        if need_pos {
            out.printed.push(r.str().to_owned());
            out.code_lines.push(Arc::from(r.blob()));
        }
    }
    let unit_paths: Vec<String> = (0..r.count())
        .map(|_| {
            let path = r.str().to_owned();
            r.u32();
            path
        })
        .collect();
    for _ in 0..r.count() {
        out.shown_roots.push(ShownRoot {
            root: r.str().to_owned(),
            ident: r.str().to_owned(),
            key: r_opt(&mut r),
        });
    }

    for u in 0..r.count() {
        if r.u8() == 0 {
            continue;
        }
        let sec0 = if full_back {
            r.hash();
            r.u8();
            let id0 = r.u32();
            for _ in 1..8 {
                r.u32();
            }
            r.u32();
            r.u32();
            keep.blobs.get_section(id0).ok()?
        } else {
            keep.blobs.get_section(r.u32()).ok()?
        };
        if let Some(path) = unit_paths.get(u) {
            out.ifaces.push((path.clone(), sec0));
        }
    }
    for _ in 0..r.count() {
        if r.u8() == 0 {
            out.checks.push(None);
            continue;
        }
        let (whole, _found) = (r.u8() != 0, r.u8());
        let ids = r_u32s(&mut r);
        if full_back {
            r.u32();
        }
        let entry = if whole {
            Some(
                ids.into_iter()
                    .map(|id| keep.blobs.get_section(id).ok())
                    .collect::<Option<Vec<_>>>()?
                    .into(),
            )
        } else {
            None
        };
        out.checks.push(entry);
    }

    // Skip init_runs, repl_sorted, leaves_blob, built_map (consumed inside driver_stage).
    for _ in 0..r.count() {
        r.u32();
        r.blob();
    }
    for _ in 0..r.count() {
        r.u32();
        r.u32();
        r.u8();
    }
    r.blob();
    for _ in 0..r.count() {
        r.u32();
        r.u32();
        r.u32();
        r.u32();
    }

    let ug = r.blob();
    if !ug.is_empty() {
        out.ungranted = diagnostics::decode(ug).unwrap_or_default();
    }
    out.case_needs = (0..r.count())
        .map(|_| {
            let m = r.u32() as usize;
            (
                out.files.get(m).cloned().unwrap_or_default(),
                r_strs(&mut r),
            )
        })
        .collect();
    let host_owners = r.blob().to_vec();
    out.editor = (r.u8() != 0).then(|| r.blob().to_vec());
    out.doc_pages = r_strs(&mut r);
    out.scopes = (0..r.count())
        .map(|_| (r.str().to_owned(), r.blob().to_vec()))
        .collect();
    let tp = r.blob();
    let plan = if tp.is_empty() {
        Vec::new()
    } else {
        decode_test_plan(tp, &out.modules, &out.files)?
    };
    for _ in 0..r.count() {
        r.u32();
        r.u32();
        r.u32();
        r.u32();
    }

    let mut counters = *std::mem::take(&mut *lock(&driver.counters));
    (
        counters.modules_checked,
        counters.ifaces_built,
        counters.parsed,
    ) = (r_strs(&mut r), r_strs(&mut r), r_strs(&mut r));
    for _ in 0..r.count() {
        counters.check_keys.insert(r.str().to_owned(), r.hash());
    }
    for _ in 0..r.count() {
        counters.deep_hashes.insert(r.str().to_owned(), r.hash());
    }
    for (stage, n) in [
        (Stage::HeaderCheck, r.u32()),
        (Stage::InitOrder, r.u32()),
        (Stage::Coherence, r.u32()),
    ] {
        if n > 0 {
            *counters.parts_computed.entry(stage.name()).or_default() += n as usize;
        }
    }
    if depfiles_hit != 0 {
        let k = EntryKind::Depfiles.as_str();
        *if depfiles_hit == 2 {
            counters.hits.entry(k)
        } else {
            counters.misses.entry(k)
        }
        .or_default() += 1;
    }
    if !r.ok() || !r.at_end() {
        return None;
    }
    out.counters = counters;
    Some((out, plan, host_owners))
}

fn apply_wasms(
    blobs: &host::blobs::BlobArena,
    wasm_blobs: &[u32],
    chunk_cases: &[u32],
    out: &mut Output,
) -> Option<()> {
    let mut to_free = Vec::with_capacity(wasm_blobs.len());
    let mut wasms = Vec::with_capacity(wasm_blobs.len());
    for &bid in wasm_blobs {
        wasms.push(blobs.get(bid).ok()?.as_bytes().to_vec());
        if bid != 0 {
            to_free.push(bid);
        }
    }
    let _ = blobs.free(&to_free);
    if !chunk_cases.is_empty() {
        out.chunks = wasms;
    } else if let Some(wasm) = wasms.into_iter().next() {
        out.wasm = Some(wasm);
    }
    Some(())
}

fn read_opt_span(r: &mut Reader<'_>) -> Option<Span> {
    (r.u8() != 0).then(|| Span {
        file: FileId::from_raw(r.u32()),
        lo: r.u32(),
        hi: r.u32(),
    })
}

fn read_tir_texts(r: &mut Reader<'_>, into: &mut BTreeMap<String, String>) {
    for _ in 0..r.count() {
        into.insert(r.str().to_owned(), r.str().to_owned());
    }
}

fn read_own_texts(r: &mut Reader<'_>, into: &mut BTreeMap<String, OwnText>) {
    for _ in 0..r.count() {
        let (path, text) = (r.str().to_owned(), r.str().to_owned());
        let syn = (0..r.count()).map(|_| NodeIdx::from_raw(r.u32())).collect();
        into.insert(path, OwnText { text, syn });
    }
}

fn absorb_back_ok_counters(r: &mut Reader<'_>, c: &mut Counters) {
    let decl_rows = r.u32() as usize;
    let (units_emitted, owned_decoded, tir_decoded) = (r_strs(r), r_strs(r), r_strs(r));
    let prices_n = r.count();
    #[cfg(feature = "testing")]
    let mut prices = Vec::with_capacity(prices_n);
    for _ in 0..prices_n {
        let (name, cost) = (r.str(), r.u64());
        #[cfg(feature = "testing")]
        prices.push(testing::Price {
            name: name.to_owned(),
            price: usize::try_from(cost).unwrap_or(usize::MAX),
        });
        #[cfg(not(feature = "testing"))]
        let _ = (name, cost);
    }
    #[cfg(feature = "testing")]
    if !prices.is_empty() {
        testing::record_prices(prices);
    }
    if decl_rows != 0 {
        c.decl_rows = decl_rows;
    }
    c.linked_functions += r.u32() as usize;
    c.units_reused += r.u32() as usize;
    c.shims_emitted += r.u32() as usize;
    c.link_bodies += r.u32() as usize;
    c.bodies_decoded += tir_decoded.len();
    c.tir_decoded.extend(tir_decoded);
    c.units_emitted.extend(units_emitted);
    c.owned_decoded.extend(owned_decoded);
    absorb_opt_counters(r, c);
}

fn absorb_opt_counters(r: &mut Reader<'_>, c: &mut Counters) {
    for target in [
        &mut c.bodies_owned,
        &mut c.instances_owned,
        &mut c.bodies_inlined,
        &mut c.inlined_decoded,
    ] {
        for _ in 0..r.count() {
            target.push(r.str().to_owned());
        }
    }
    c.collected_bodies += r.u32() as usize;
    c.collected_again += r.u32() as usize;
    c.owned_serial_probes += r.u32() as usize;
    c.batched_inlines += r.u32() as usize;
    c.elaborated_verified += r.u32() as usize;
    c.uncached_owned += r.u32() as usize;
    c.stored_verified += r.u32() as usize;
}

fn decode_test_plan(bytes: &[u8], modules: &[String], files: &[String]) -> Option<Vec<Planned>> {
    let mut r = Reader::new(bytes);
    let out = (0..r.count())
        .map(|_| {
            let (module, line) = (r.u32() as usize, r.u32());
            let (name, kind, item) = (r.str().to_owned(), r.str().to_owned(), r.str().to_owned());
            let (ignore, expect_panic) = (r_opt(&mut r), r_opt(&mut r));
            let (run, chunk) = ((r.u8() == 1).then(|| (r.u32(), r.u32())), r.u32());
            Planned {
                module,
                item,
                case: TestCase {
                    module: modules.get(module).cloned().unwrap_or_default(),
                    file: files.get(module).cloned().unwrap_or_default(),
                    line,
                    name,
                    kind,
                    ignore,
                    expect_panic,
                    run,
                    chunk,
                },
            }
        })
        .collect();
    (r.ok() && r.at_end()).then_some(out)
}

fn rechunk(plan: &[Planned], counts: &[u32]) -> Vec<Planned> {
    let (mut prog, mut left, mut mods, mut next) = (
        0usize,
        counts.first().copied().unwrap_or(u32::MAX),
        BTreeMap::new(),
        0u32,
    );
    plan.iter()
        .map(|p| {
            let mut case = p.case.clone();
            if case.ignore.is_none() {
                if left == 0 {
                    prog += 1;
                    left = counts.get(prog).copied().unwrap_or(u32::MAX);
                    mods.clear();
                    next = 0;
                }
                left -= 1;
                let fresh = u32_of(mods.len());
                case.run = Some((next, *mods.entry(p.module).or_insert(fresh)));
                next += 1;
            }
            case.chunk = u32_of(prog);
            Planned {
                module: p.module,
                item: p.item.clone(),
                case,
            }
        })
        .collect()
}

/// The output of a run that stopped before it checked anything: what stopped
/// it.
fn failed_output(diags: DiagBuf, packages: &Packages<'_>, toolchain: Hash128) -> Output {
    let mut output = Output {
        diags,
        profile: packages.build_profile,
        target: packages.target,
        features: packages.features,
        level: packages.level,
        checked: packages.checked,
        toolchain,
        ..Output::default()
    };
    output.settle();
    output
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
    tool_answer(package, sources, store, b'f', &[], |r, files| {
        (0..r.count())
            .map(|_| {
                Some(SourceFlags {
                    path: files.get(r.u32() as usize)?.path.clone(),
                    tests_block: r.u8() != 0,
                    fences: r.u8() != 0,
                    doc_includes: r.u8() != 0,
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

fn tool_answer<T>(
    package: &str,
    sources: &dyn SourceSet,
    store: &dyn CacheStore,
    what: u8,
    rest: &[u8],
    read: impl FnOnce(&mut Reader<'_>, &[SourceEntry]) -> Option<T>,
) -> Result<T, String> {
    // The place of a source set's skims, which a run's front stage shares.
    let tc = Toolchains::of(
        WasmTarget::Wasm32,
        &format!("a1=bounded;std={:032x}", STD_HASH.0),
    )
    .front;
    let alone = [PackageIn {
        name: package,
        identity: package,
        sources,
        scope: Scope::All,
        requires: Vec::new(),
        entries: Vec::new(),
        dev_requires: Vec::new(),
    }];
    let files = listing(&alone);
    // The place of the index of the set's record, or of its part in `slot`.
    let place = |slot: &str| {
        let id = sources.identity()?;
        let key = hd_cache::depfiles_key(tc, &format!("src:{:032x}{slot}", id.0));
        Some(CachePlace::new(tc, key, false))
    };
    let mut job = Writer::default();
    job.u8(what);
    write_packages(&mut job, &alone, &files);
    job.bytes.extend_from_slice(rest);
    let ans = hd_base::syntax::modules(&job.bytes, &mut |asked| {
        let asked = String::from_utf8_lossy(asked);
        match asked.split_once(' ').unwrap_or((&asked, "")) {
            ("skims", of) => place(of.split_once(' ').map_or("", |(_, slot)| slot))
                .and_then(|place| place.read(store))
                .unwrap_or_default(),
            (_, of) => of
                .parse()
                .ok()
                .and_then(|k: usize| sources.read(&files[0].get(k)?.path))
                .map_or_default(|b| String::from_utf8_lossy(&b).into_owned().into_bytes()),
        }
    })?;
    let mut r = Reader::new(&ans);
    let found = read(&mut r, &files[0]);
    let records: Vec<(&str, &[u8])> = (0..r.count()).map(|_| (r.str(), r.blob())).collect();
    let found = found
        .filter(|_| r.ok() && r.at_end())
        .ok_or_else(|| "the package of a run does not read".to_owned())?;
    for (slot, bytes) in records {
        if let Some(place) = place(slot) {
            place.write(store, bytes);
        }
    }
    Ok(found)
}

fn write_packages(w: &mut Writer, packages: &[PackageIn<'_>], files: &[Vec<SourceEntry>]) {
    let reqs = |w: &mut Writer, list: &[(String, u16)]| {
        w.len_of(list);
        for (k, p) in list {
            w.str(k);
            w.u32(u32::from(*p));
        }
    };
    w.len_of(packages);
    for (p, fs) in packages.iter().zip(files) {
        w.str(p.name);
        w.str(p.identity);
        w.u8(u8::from(p.scope == Scope::Library));
        reqs(w, &p.requires);
        w_strs(w, &p.entries);
        reqs(w, &p.dev_requires);
        w.len_of(fs);
        for f in fs {
            w.str(&f.path);
        }
        for f in fs {
            w.hash(f.stamp);
        }
        w.u8(u8::from(p.sources.identity().is_some()));
        w.u8(u8::from(p.sources.partial()));
    }
}

fn r_opt(r: &mut Reader<'_>) -> Option<String> {
    (r.u8() != 0).then(|| r.str().to_owned())
}

fn r_strs(r: &mut Reader<'_>) -> Vec<String> {
    (0..r.count()).map(|_| r.str().to_owned()).collect()
}

fn r_u32s(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

fn w_opt(w: &mut Writer, s: Option<&str>) {
    w.u8(u8::from(s.is_some()));
    if let Some(s) = s {
        w.str(s);
    }
}

fn w_strs(w: &mut Writer, xs: &[String]) {
    w.len_of(xs);
    for s in xs {
        w.str(s);
    }
}

fn w_u32s(w: &mut Writer, xs: &[u32]) {
    w.len_of(xs);
    for &x in xs {
        w.u32(x);
    }
}

/// Diagnostics of a run by stable module order, for tests.
#[must_use]
pub fn messages(o: &Output) -> Vec<String> {
    let mut v: Vec<String> = o.diags.rows().map(|row| row.message.to_owned()).collect();
    v.dedup();
    v
}

/// Constant-time policy; captured once and passed through every checking context.
const fn verifies_tir(debug: bool, checked: bool, requested: bool) -> bool {
    debug || checked || requested
}
