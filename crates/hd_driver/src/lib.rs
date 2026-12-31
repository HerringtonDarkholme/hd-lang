#![forbid(unsafe_code)]
//! `hd_driver`: thin Rust facade over the self-hosted compiler driver
//! (`selfhost/src/driver/run.hd`, #3384) and the domain-agnostic [`host::DriverHost`].
//!
//! All front/back/link orchestration, cache lookups, REPL session indexing,
//! and span placement run in self-hosted hd stages (`driver` -> `front`, `opt`,
//! `code`, `tir_view`) over one shared `BlobArena` + `KvBoard`. Rust supplies
//! sources, the `CacheStore`, threads/clock, and public API types.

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
use hd_cache::{CacheStore, EntryKind, toolchain_key};
use hd_project::{
    MemorySources, Overlay, PackageIn, Role, Scope, ShownRoot, SourceEntry, SourceSet, role_of,
};
#[cfg(feature = "fixtures")]
pub use layouts::{FieldLayout, Niche, Place, TypeLayout};

mod chunks;
pub use chunks::ChunkPrice;
pub mod diagnostics;
mod host;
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
mod values;
pub mod wasm;
pub use host_declarations::HostPackage;
pub use positions::{PositionPool, Positions};
pub use report::Counters;
pub use texts::Texts;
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

/// The virtual file of `std.rt.entry` ([`RT_SOURCE`]).
pub const ENTRY_PATH: &str = "rt/entry/mod.hd";

/// `std.rt.entry`: compiler-supplied entry-point and test-case exit wrapper.
pub const RT_SOURCE: &str = include_str!("rt_entry.hd");

fn with_entry(sources: &dyn SourceSet) -> Overlay<'_> {
    let missing = sources.read(ENTRY_PATH).is_none();
    Overlay::new(sources, missing.then_some((ENTRY_PATH, RT_SOURCE)))
}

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

/// The compiler build id: `build.rs` hashes the compiler crates' sources,
/// the workspace's lockfile and the build's configuration.
const COMPILER: &str = concat!("hd 0 ", env!("HD_BUILD_ID"));

/// What every toolchain key of this compiler with its own std holds.
#[must_use]
pub fn build_identity() -> Hash128 {
    hd_base::hash128(format!("{} std={:032x}", compiler(), NATIVE_STD_HASH.0).as_bytes())
}

fn toolchain(target: WasmTarget, options: &str) -> Hash128 {
    toolchain_key(&compiler(), target.name(), options)
}

/// What names this compiler among those that share a cache: its version, and
/// the stages that are written in hd.
#[must_use]
pub fn compiler() -> String {
    match selfhost::identity() {
        Some(stages) => format!("{COMPILER} {stages}"),
        None => COMPILER.to_owned(),
    }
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

/// Which executor runs the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Executor {
    Serial(SerialOrder),
    /// Needs the `threads` feature.
    #[cfg(feature = "threads")]
    Pool(usize),
}

impl Executor {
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
    pub std: &'a StandardLibrary,
    pub render_tir: &'a [&'a str],
    pub sources: &'a dyn SourceSet,
    pub store: &'a dyn CacheStore,
    pub clock: &'a dyn Clock,
    pub executor: Executor,
}

impl<'a> Host<'a> {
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

/// A scenario's held call (issue #56).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioHold {
    pub func: String,
    pub active: bool,
}

/// What a run is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goal {
    Program {
        entry: String,
    },
    Tests {
        module: Option<String>,
        filter: Option<String>,
    },
    Scenario {
        entry: String,
        hold: Option<ScenarioHold>,
    },
    Fixture {
        modules: Vec<String>,
    },
    Analyze,
    CheckTests,
    ReplInput {
        input: u32,
    },
    Engine,
}

/// A test case as the test plan lists it, in content order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    pub module: String,
    pub file: String,
    pub line: u32,
    pub name: String,
    pub kind: String,
    pub ignore: Option<String>,
    pub expect_panic: Option<String>,
    pub run: Option<(u32, u32)>,
    pub chunk: u32,
}

impl TestCase {
    /// A property test case's base seed (`cli.test.seed`).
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

/// One program of a test run (`selfhost/src/modules/test_programs.hd`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestProgram {
    pub file: Option<String>,
    pub keep: Vec<String>,
    pub module: Option<String>,
    pub here: bool,
}

/// What a test run of a package tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tested<'a> {
    pub only: Option<&'a str>,
    pub docs: &'a [String],
    pub joined: bool,
}

/// The programs that a test run of `package` builds over `sources`.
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

/// A body after the ownership passes (`Output::own_text`).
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

/// Opaque REPL session state carried across incremental builds
/// (`selfhost/src/driver/session.hd`). Each build appends one zero-copy delta
/// blob containing its index header, linker session form, and packed sections.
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
    pub analysis_diags: DiagBuf,
    pub ungranted: Vec<diagnostics::Diag>,
    pub case_needs: Vec<CaseNeed>,
    pub c_tables: Vec<u8>,
    pub wasm: Option<Vec<u8>>,
    pub chunks: Vec<Vec<u8>>,
    pub instruction_origins: Vec<FunctionOrigins>,
    pub diags: DiagBuf,
    pub reports: Vec<diagnostics::Diag>,
    pub files: Vec<String>,
    pub texts: Texts<'static>,
    pub uses: Vec<Vec<usize>>,
    pub source_hashes: Vec<Option<Hash128>>,
    pub modules: Vec<String>,
    checks: Vec<Option<Entry>>,
    code_lines: Vec<Arc<[u8]>>,
    profile: BuildProfile,
    printed: Vec<String>,
    test_bodies: Vec<(String, String)>,
    pub shown_roots: Vec<ShownRoot>,
    pub counters: Counters,
    pub ifaces: Vec<(String, CacheSection)>,
    pub doc_pages: Vec<String>,
    pub scopes: Vec<(String, Vec<u8>)>,
    pub editor: Option<Vec<u8>>,
    pub tir_text: BTreeMap<String, String>,
    pub own_text: BTreeMap<String, OwnText>,
    pub fixture_notes: Vec<String>,
    #[cfg(feature = "fixtures")]
    pub fixture_layouts: Vec<FixtureLayout>,
    pub tests: Vec<TestCase>,
    pub session_added: Option<Session>,
    pub target: EngineTarget,
    pub features: Option<HostTargets<WasmFeatures>>,
    pub level: OptLevel,
    pub checked: bool,
    pub toolchain: Hash128,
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

    fn settle(&mut self) {
        let files = diagnostics::Files {
            names: &self.files,
            modules: &self.modules,
            roots: &self.shown_roots,
            text: &|file| Arc::clone(&self.texts[file]),
        };
        self.reports = files.settle(&mut self.diags);
    }

    #[must_use]
    pub fn positions(&self, pool: &mut PositionPool) -> Positions {
        Positions::new(pool, self)
    }

    /// The bodies of the module at place `m` as its `check` entry stores them,
    /// each with its path; none when the run read no entry of it.
    #[must_use]
    pub fn bodies(&self, m: usize) -> Vec<(String, &[u8])> {
        let Some([_, _, _, bodies, _, _, _, frames, ..]) =
            self.checks.get(m).and_then(Option::as_ref).map(|c| &c[..])
        else {
            return Vec::new();
        };
        let (mut br, mut fr) = (Reader::new(bodies), Reader::new(frames));
        fr.count();
        let want = match self.profile {
            BuildProfile::Checked => 2u8,
            BuildProfile::Release => 4u8,
        };
        let mut out = Vec::new();
        for _ in 0..br.count() {
            br.hash();
            let (of, bytes) = (br.u8(), br.blob());
            let path = fr.str().to_owned();
            fr.str();
            fr.u8();
            for _ in 0..fr.count() {
                fr.u32();
                fr.str();
            }
            fr.blob();
            if of == 0 || of == want {
                out.push((path, bytes));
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

/// A package the root package reaches through its requirements.
pub struct Dependency<'a> {
    pub name: String,
    pub identity: String,
    pub sources: &'a dyn SourceSet,
    pub requires: Vec<(String, u16)>,
    pub fetched: bool,
}

/// Rechecking an artifact whose key and dependency validation succeeded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheVerification {
    #[default]
    Always,
    TrustValidated,
}

/// The three outcomes of engine selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostTargets<T> {
    pub default: T,
    pub native: T,
    pub external: T,
}

impl<T: Copy> HostTargets<T> {
    #[must_use]
    pub const fn fixed(target: T) -> Self {
        Self {
            default: target,
            native: target,
            external: target,
        }
    }
}

/// What a check caller needs from freshly checked modules.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CheckOutput {
    Diagnostics,
    #[default]
    DiagnosticsAndPositions,
}

/// The packages around a build's root package.
#[derive(Default)]
pub struct Packages<'a> {
    pub wasm_target: WasmTarget,
    pub host_packages: Vec<HostPackage>,
    pub host_declaration_sources: Vec<&'a dyn SourceSet>,
    pub grants: Option<[Vec<String>; 2]>,
    pub c_tables: bool,
    pub instruction_origins: bool,
    pub test_chunks: Option<ChunkPrice>,
    pub std_leaf: Option<&'a str>,
    pub requires: Vec<(String, u16)>,
    pub deps: Vec<Dependency<'a>>,
    pub entries: Vec<String>,
    pub dev_requires: Vec<(String, u16)>,
    pub profile: Option<Vec<String>>,
    pub single_file: bool,
    pub build_profile: BuildProfile,
    pub target: EngineTarget,
    pub features: Option<HostTargets<WasmFeatures>>,
    pub level: OptLevel,
    pub doc_scopes: bool,
    pub lints: bool,
    pub check_output: CheckOutput,
    pub check_roots: Option<Vec<String>>,
    pub query: Option<ide::Query>,
    pub session: Option<&'a Session>,
    pub inputs_from: Option<u32>,
    pub failed_inputs: &'a [u32],
    pub body_fuel: Option<u64>,
    pub checked: bool,
    pub report: bool,
    pub verify_own: bool,
    pub cache_verification: CacheVerification,
    pub verify_tir: bool,
}

impl Packages<'_> {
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

/// A validated cache payload that retains the store's backing allocation.
#[derive(Clone)]
pub struct CacheSection {
    bytes: Arc<[u8]>,
    range: std::ops::Range<usize>,
}

impl CacheSection {
    fn whole(bytes: Arc<[u8]>) -> CacheSection {
        let range = 0..bytes.len();
        CacheSection { bytes, range }
    }

    fn part(bytes: &Arc<[u8]>, part: &[u8]) -> Option<CacheSection> {
        let start = part.as_ptr().addr().checked_sub(bytes.as_ptr().addr())?;
        let range = start..start.checked_add(part.len())?;
        bytes.get(range.clone())?;
        Some(CacheSection {
            bytes: Arc::clone(bytes),
            range,
        })
    }
}

pub(crate) type Entry = Arc<[CacheSection]>;

impl std::ops::Deref for CacheSection {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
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
        .map(|(_, payload)| CacheSection::part(bytes, payload))
        .collect()
}

/// One run with the caller's sources, store, executor and clock.
#[must_use]
pub fn build(host: &Host<'_>, package: &str, goal: &Goal) -> Output {
    build_packages(host, package, &Packages::default(), goal)
}

/// The property engine's module (`std.testing.engine`, [`Goal::Engine`]).
pub fn engine_wasm(host: &Host<'_>, level: OptLevel) -> Result<Arc<[u8]>, String> {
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
#[must_use]
pub fn package_hosts(host: &Host<'_>, package: &str, packages: &Packages<'_>) -> (Output, Vec<u8>) {
    build_packages_inner(host, package, packages, &Goal::Analyze, true)
}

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
    let toolchain = toolchain(
        packages.wasm_target,
        &format!("a1=bounded;std={:032x}", std_hash.0),
    );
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
    let keep = Arc::new(host::HostKeep::new(
        selfhost::Session::holding_driver(1),
        threads,
    ));
    keep.register_session(1, selfhost::Session::holding(threads));
    keep.register_slot(
        2,
        Arc::new(|init, n| selfhost::Session::holding_opt(n, Arc::from(init))),
    );
    keep.register_slot(3, Arc::new(|_, n| selfhost::Session::holding_code(n)));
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
        toolchain,
        build_profile,
        checked,
        verify_own,
        threads,
        &session_deltas,
    );
    let driver = host::DriverHost::new(host, toolchain, Arc::clone(&keep), sets, listed, stage_of);
    let reply = driver.run_coordinator(req);
    keep.end_stages();

    if host.std.has_read_errors() {
        let mut diags = DiagBuf::default();
        std_source_error(host.std, &mut diags);
        return (failed_output(diags, packages, toolchain), Vec::new());
    }
    if let Some(why) = driver.sources.changed() {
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
    toolchain: Hash128,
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
    w.hash(toolchain);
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
        Goal::Tests { module, filter } => {
            w_opt(&mut w, module.as_deref());
            w_opt(&mut w, filter.as_deref());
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
        packages.wasm_target == WasmTarget::Wasm64,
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
        packages.target == EngineTarget::Native,
        packages.level == OptLevel::Optimized,
        render_tir,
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
        w.u8(u8::from(f.native));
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
                let db = driver.keep.blobs.get_section(delta_blob).ok()?;
                let delta: Arc<[u8]> = if db.range == (0..db.bytes.len()) {
                    Arc::clone(&db.bytes)
                } else {
                    Arc::from(&*db)
                };
                drop(db);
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

/// What a tool asks of a source file before it builds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFlags {
    pub path: String,
    pub tests_block: bool,
    pub fences: bool,
    pub doc_includes: bool,
}

/// Each file's [`SourceFlags`], from its skim.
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
    let tc = toolchain(
        WasmTarget::Wasm32,
        &format!("a1=bounded;std={:032x}", STD_HASH.0),
    );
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
    let key = sources
        .identity()
        .map(|id| hd_cache::depfiles_key(tc, &format!("src:{:032x}", id.0)));
    let mut job = Writer::default();
    job.u8(what);
    write_packages(&mut job, &alone, &files);
    job.bytes.extend_from_slice(rest);
    let ans = hd_base::syntax::modules(&job.bytes, &mut |asked| {
        let asked = String::from_utf8_lossy(asked);
        match asked.split_once(' ').unwrap_or((&asked, "")) {
            ("skims", _) => key
                .and_then(|k| CachePlace::new(tc, k, false).read(store))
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
    let rows: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
    let found = found
        .filter(|_| r.ok() && r.at_end())
        .ok_or_else(|| "the package of a run does not read".to_owned())?;
    if let Some(key) = key {
        for rows in rows {
            CachePlace::new(tc, key, false).write(store, rows);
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

const fn verifies_tir(debug: bool, checked: bool, requested: bool) -> bool {
    debug || checked || requested
}
