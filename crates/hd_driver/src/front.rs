//! Front-half compilation wiring over the unified [`crate::host::DriverHost`]
//! (#3384):
//! - [`op`]: front-only protocol constants (`SESS_*`, `FOUND_*`, `ORDER_*`,
//!   `NS_*`, `RUN_*`, `project::*`, `goal::*`), verified in lockstep against
//!   `selfhost/src/front/protocol.hd`, `selfhost/src/graph/project.hd`, and
//!   `selfhost/src/graph/about.hd`.
//! - [`run`]: runs `selfhost/src/front/coordinator.hd` over `DriverHost` with
//!   a lazy REPL `Session` extension hook and decodes `FrontDone`.
//! - [`Tool`]: `lex`-stage queries (`source_flags`, `test_programs`).
//! - [`wire`]: `encode_start`, `decode_front_done`, and test/body helpers.

mod wire;

use std::sync::Arc;

use hd_base::diag::DiagBuf;
use hd_base::wire::{Reader, Writer};
use hd_base::{
    BuildProfile, FileId, Hash128, ModuleId, NodeIdx, NotImplemented, Span, Stage, UnitId,
};
use hd_cache::CacheStore;
use hd_project::{ModuleTable, PackageIn, Scope, SourceEntry, SourceSet};

#[cfg(feature = "testing")]
pub use crate::host::pool::with_front_spawn_limit;
use crate::host::{DriverHost, ExtHandler, HostKeep};
#[cfg(feature = "testing")]
pub use wire::probe_corrupt_leaves;
pub(crate) use wire::{BuiltRepl, body_index, r_strs, rechunk, runs_in, w_u32s};
use wire::{decode_front_done, encode_start, listing, r_u32s, skim_key, write_packages};

use crate::session::Session;
use crate::values::CachePlace;
use crate::{
    CacheSection, CheckOut, Goal, Host, InitRun, Output, Packages, Plans, Run, SourceFlags,
    TestCase, TestProgram, Texts, lock, u32_of,
};

macro_rules! front_protocol_ops {
    (
        u8 { $( $(#[$m8:meta])* $n8:ident = $v8:expr, )* }
        u32 { $( $(#[$m32:meta])* $n32:ident = $v32:expr, )* }
        project_u32 { $( $pu32:ident = $pvu32:expr, )* }
        project_u8 { $( $pu8:ident = $pvu8:expr, )* }
        goal_u8 { $( $gu8:ident = $gvu8:expr, )* }
    ) => {
        /// Front-specific wire constants mirrored verbatim in
        /// `selfhost/src/front/protocol.hd`, `selfhost/src/graph/project.hd`,
        /// and `selfhost/src/graph/about.hd`.
        pub mod op {
            $( $(#[$m8])* pub const $n8: u8 = $v8; )*
            $( $(#[$m32])* pub const $n32: u32 = $v32; )*

            /// `Project.flags` and `ASKS_*` wire values mirrored in
            /// `selfhost/src/graph/project.hd`.
            pub mod project {
                $( pub const $pu32: u32 = $pvu32; )*
                $( pub const $pu8: u8 = $pvu8; )*

                #[cfg(feature = "testing")]
                pub const ALL_U32: &[(&str, u32)] = &[
                    $( (stringify!($pu32), $pu32), )*
                ];
                #[cfg(feature = "testing")]
                pub const ALL_U8: &[(&str, u8)] = &[
                    $( (stringify!($pu8), $pu8), )*
                ];
            }

            /// `Goal` wire tags mirrored in `selfhost/src/graph/about.hd`.
            pub mod goal {
                $( pub const $gu8: u8 = $gvu8; )*

                #[cfg(feature = "testing")]
                pub const ALL_U8: &[(&str, u8)] = &[
                    $( (stringify!($gu8), $gu8), )*
                ];
            }

            /// Complete list of shared `u8` front wire constants for drift tests.
            #[cfg(feature = "testing")]
            pub const ALL_U8: &[(&str, u8)] = &[
                $( (stringify!($n8), $n8), )*
            ];

            /// Complete list of shared `u32` front wire constants for drift tests.
            #[cfg(feature = "testing")]
            pub const ALL_U32: &[(&str, u32)] = &[
                $( (stringify!($n32), $n32), )*
            ];
        }
    };
}

front_protocol_ops! {
    u8 {
        // Sub-opcodes for REPL `Session` extension (`OP_EXT`).
        SESS_BINDS = 0,
        SESS_HELD = 1,
        SESS_BEFORE = 2,
        SESS_IMPLEMENTS = 3,
        SESS_NEEDS = 4,
        SESS_KEPT_INPUT = 5,
        SESS_LINES = 6,

        // `Found` entry kinds sent by Rust's post-front `report` queries.
        FOUND_DECLARATION = 6,
        FOUND_NODE = 7,

        // Task scheduling order tags passed in `encode_start`.
        ORDER_ASKED = 0,
        ORDER_RANK = 1,
        ORDER_SEEDED = 2,

        // KV / claim namespaces used by `selfhost/src/front/` (opaque to Rust
        // `KvBoard`; mirrored for lockstep and wire-spy tests).
        #[cfg(feature = "testing")]
        NS_PROJECT = 0,
        #[cfg(feature = "testing")]
        NS_IFACE = 1,
        #[cfg(feature = "testing")]
        NS_CHECK_SLOTS = 2,
        #[cfg(feature = "testing")]
        NS_ERRORS = 3,
        #[cfg(feature = "testing")]
        NS_LOOSE = 4,
        #[cfg(feature = "testing")]
        NS_SETTLED = 5,
        #[cfg(feature = "testing")]
        NS_PARSE = 6,
        #[cfg(feature = "testing")]
        NS_STD_INDEX = 7,

        // Front `EntryKind` discriminants (`hd_cache::EntryKind::* as u8`).
        #[cfg(feature = "testing")]
        KIND_CHECK = hd_cache::EntryKind::Check as u8,
        #[cfg(feature = "testing")]
        KIND_GRAPH = hd_cache::EntryKind::Graph as u8,
        #[cfg(feature = "testing")]
        KIND_PARSE = hd_cache::EntryKind::Parse as u8,
        #[cfg(feature = "testing")]
        KIND_LINT = hd_cache::EntryKind::Lint as u8,
        #[cfg(feature = "testing")]
        KIND_USES = hd_cache::EntryKind::Uses as u8,

        // Front `hd_base::work::Counter` indices (`Counter::* as u8`).
        #[cfg(feature = "testing")]
        WORK_DISCOVERED_FILES = hd_base::work::Counter::DiscoveredFiles as u8,
        #[cfg(feature = "testing")]
        WORK_LEXED_BYTES = hd_base::work::Counter::LexedBytes as u8,
        #[cfg(feature = "testing")]
        WORK_STAGE_JOBS = hd_base::work::Counter::StageJobs as u8,
        #[cfg(feature = "testing")]
        WORK_STAGE_IFACES = hd_base::work::Counter::StageIfaces as u8,
        #[cfg(feature = "testing")]
        WORK_STAGE_BODIES = hd_base::work::Counter::StageBodies as u8,
        #[cfg(feature = "testing")]
        WORK_STAGE_PARSES = hd_base::work::Counter::StageParses as u8,
        #[cfg(feature = "testing")]
        WORK_STAGE_INTERFACES = hd_base::work::Counter::StageInterfaces as u8,
    }
    u32 {
        // Run configuration bits passed in `encode_start`.
        RUN_METADATA_ONLY = 1,
        RUN_WANTS_POSITIONS = 2,
        RUN_DOC_SCOPES = 4,
        RUN_C_TABLES = 8,
        RUN_HAS_SESSION = 16,
        RUN_HAS_GRANTS = 32,
        RUN_HAS_QUERY = 64,
        RUN_PROGRAM_GOAL = 128,
        RUN_TESTS_GOAL = 256,
        RUN_HAS_HOSTS = 512,
        RUN_RENDER_TIR = 1024,
        RUN_IS_REPL = 2048,
    }
    project_u32 {
        INTERFACES = 2,
        VERIFY = 4,
        LINTS = 512,
        WASM64 = 1024,
        RELEASE = 2048,
    }
    project_u8 {
        ASKS_NOTHING = 0,
        ASKS_COMPLETION = 1,
        ASKS_NAMES = 2,
        ASKS_USES = 3,
        ASKS_ANNOTATE = 4,
    }
    goal_u8 {
        GOAL_PROGRAM = 0,
        GOAL_ENGINE = 1,
        GOAL_FIXTURE = 2,
        GOAL_TESTS = 3,
        GOAL_CHECK_TESTS = 4,
        GOAL_CHECK = 5,
        GOAL_INPUT = 6,
    }
}

pub(crate) const NOWHERE: Span = Span {
    file: FileId::from_raw(u32::MAX),
    lo: 0,
    hi: 0,
};
pub(crate) const NO_ROWS: [u8; 4] = [0; 4];

/// The file of a test case, and how a manifest names a capability that it needs.
pub type CaseNeed = (String, Vec<String>);

/// A test case of the plan, with its module and its body's item there.
#[derive(Clone)]
pub(crate) struct Planned {
    pub(crate) module: usize,
    pub(crate) item: String,
    pub(crate) case: TestCase,
}

impl CheckOut {
    pub(crate) const FLOW: usize = 5;
    pub(crate) fn has_errors(&self) -> bool {
        self.found & 2 != 0
    }
    pub(crate) fn initializes(&self) -> bool {
        self.found & 64 != 0
    }
}

/// A unit's interface as its row holds it. Zero-copy `CacheSection` slices.
#[derive(Clone, Debug)]
pub(crate) struct HeldIface {
    pub(crate) sections: Vec<CacheSection>,
    pub(crate) broken: Vec<u8>,
    pub(crate) deep: Hash128,
    pub(crate) loose: bool,
}

impl PartialEq for HeldIface {
    fn eq(&self, o: &Self) -> bool {
        (&self.sections, &self.broken, self.deep) == (&o.sections, &o.broken, o.deep)
    }
}

impl Eq for HeldIface {}

impl HeldIface {
    pub(crate) fn digest(&self) -> &[u8] {
        &self.sections[7]
    }
}

/// The two hashes that back-half keys read from the front half's settings.
#[derive(Clone, Copy, Default)]
pub(crate) struct Decided {
    pub(crate) package: Hash128,
    pub(crate) settings: Hash128,
}

/// Back-half inputs carried on `Run` only when `Collect` / `Link` or TIR render runs.
pub(crate) struct FrontBack {
    pub(crate) keep: Arc<HostKeep>,
    pub(crate) go_on: bool,
    pub(crate) decided: Decided,
    pub(crate) build_id: u64,
    pub(crate) program_key: Option<Hash128>,
    pub(crate) table: ModuleTable,
    pub(crate) mod_flags: Vec<u8>,
    pub(crate) test_uses: Vec<Vec<ModuleId>>,
    pub(crate) deps: Vec<Vec<ModuleId>>,
    pub(crate) iface: Vec<Option<HeldIface>>,
    pub(crate) check: Vec<Option<CheckOut>>,
    pub(crate) init_runs: Vec<Vec<Vec<InitRun>>>,
    pub(crate) repl_sorted: Vec<(u32, usize, bool)>,
    pub(crate) host_owners: Vec<u8>,
    pub(crate) test_plan: Vec<Planned>,
    pub(crate) tir_render: Vec<(usize, CacheSection, CacheSection, CacheSection)>,
    pub(crate) leaves: Option<Session>,
}

/// Decoded front-half output: `out` is ready for front-only callers; `back` is
/// populated only when the back half (`Collect` / `Link`) or TIR render runs.
pub(crate) struct FrontOut<'a> {
    pub(crate) out: Output,
    pub(crate) texts: Texts<'a>,
    pub(crate) host_owners: Vec<u8>,
    pub(crate) back: Option<FrontBack>,
}

pub(crate) fn stage_of(kind: &str) -> Stage {
    match kind {
        "Parse" => Stage::Parse,
        "UnitIface" => Stage::UnitIface,
        "HeaderCheck" => Stage::HeaderCheck,
        "ModulePrep" | "Body" => Stage::Body,
        "Together" | "PackageResult" => Stage::PackageResult,
        _ => Stage::UnitGraph,
    }
}

/// Runs the entire front half in one coordinator call over [`DriverHost`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn run<'a>(
    host: &'a Host<'a>,
    package: &str,
    packages: &Packages<'a>,
    goal: &Goal,
    metadata_only: bool,
    ins: &[PackageIn<'a>],
    sets: &[&'a dyn SourceSet],
    toolchain: Hash128,
    build_profile: BuildProfile,
    gates: &crate::opt::Gates,
) -> Result<FrontOut<'a>, DiagBuf> {
    let threads = host.executor.threads();
    let listed = listing(ins);
    let mut all_sets = sets.to_vec();
    all_sets.extend_from_slice(&packages.host_declaration_sources);
    let keep = Arc::new(HostKeep::new(threads));
    let session = packages.session;
    let failed_inputs = packages.failed_inputs;
    let ext: Box<ExtHandler<'a>> = Box::new(
        move |blobs: &crate::host::blobs::BlobArena, r: &mut Reader<'_>| {
            Session::serve(session, failed_inputs, blobs, r)
                .map_err(|sub| format!("an unknown OP_EXT session sub-opcode {sub}"))
        },
    );
    let start = encode_start(
        host,
        package,
        packages,
        goal,
        metadata_only,
        ins,
        sets,
        &listed,
        toolchain,
        build_profile,
        gates,
        threads,
    );
    let driver = DriverHost::new(
        host,
        toolchain,
        keep,
        all_sets,
        listed,
        "front",
        stage_of,
        Some(ext),
    );
    let started = host.clock.now_ns();
    let answer = {
        let _tasks = hd_base::trace::span("phase", || "tasks".to_owned());
        driver.run_coordinator(start)
    };
    driver.count_task("UnitGraph", started);

    let mut diags = DiagBuf::default();
    if let Some((stage, stop)) = lock(&driver.stage_stop).take() {
        crate::diagnostics::report_stop(&mut diags, stage, &stop);
    }
    let answer = match answer {
        Ok(b) => b,
        Err(stop) => {
            if !diags.has_errors() {
                crate::diagnostics::report_stop(&mut diags, stop.stage, &stop);
            }
            return Err(diags);
        }
    };
    if diags.has_errors() {
        return Err(diags);
    }
    let _records = hd_base::trace::span("phase", || "records".to_owned());
    let _package_result =
        (!metadata_only).then(|| hd_base::trace::span("task", || "PackageResult".to_owned()));
    let mut front = decode_front_done(
        &driver,
        packages,
        ins,
        toolchain,
        build_profile,
        gates.key,
        &answer,
    )
    .ok_or_else(|| {
        let mut d = DiagBuf::default();
        let bug = NotImplemented::bug(
            Stage::UnitGraph,
            "the front coordinator's result does not read",
        );
        crate::diagnostics::report_stop(&mut d, Stage::UnitGraph, &bug);
        d
    })?;
    if !diags.is_empty() {
        diags.append(&front.out.diags);
        front.out.diags = diags;
        if let Some(b) = &mut front.back {
            b.go_on = false;
        }
    }
    if driver.stop_err() {
        if let Some(why) = front
            .texts
            .changed()
            .filter(|_| !host.std.has_read_errors())
        {
            front.out.diags.internal_error(NOWHERE, why);
        } else {
            crate::std_source_error(host.std, &mut front.out.diags);
        }
        if let Some(b) = &mut front.back {
            b.go_on = false;
        }
    }
    if front
        .back
        .as_ref()
        .is_some_and(|b| !b.go_on && b.tir_render.is_empty())
    {
        front.back = None;
    }
    Ok(front)
}

/// Thin wrapper for `lex`-stage tool queries (`source_flags`, `test_programs`).
pub(crate) struct Tool<'a> {
    pub package: &'a str,
    pub sources: &'a dyn SourceSet,
    pub store: &'a dyn CacheStore,
    pub toolchain: Hash128,
}

impl Tool<'_> {
    fn answer<T>(
        &self,
        what: u8,
        rest: &[u8],
        read: impl FnOnce(&mut Reader<'_>, &[SourceEntry]) -> Option<T>,
    ) -> Result<T, String> {
        let alone = [PackageIn {
            name: self.package,
            identity: self.package,
            sources: self.sources,
            scope: Scope::All,
            requires: Vec::new(),
            entries: Vec::new(),
            dev_requires: Vec::new(),
        }];
        let (files, key) = (listing(&alone), skim_key(self.toolchain, self.sources));
        let mut job = Writer::default();
        job.u8(what);
        write_packages(&mut job, &alone, &files);
        job.bytes.extend_from_slice(rest);
        let ans = hd_base::syntax::modules(&job.bytes, &mut |asked| {
            let asked = String::from_utf8_lossy(asked);
            match asked.split_once(' ').unwrap_or((&asked, "")) {
                ("skims", _) => key
                    .and_then(|k| CachePlace::new(self.toolchain, k, false).read(self.store))
                    .unwrap_or_default(),
                (_, of) => of
                    .parse()
                    .ok()
                    .and_then(|k: usize| self.sources.read(&files[0].get(k)?.path))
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
                CachePlace::new(self.toolchain, key, false).write(self.store, rows);
            }
        }
        Ok(found)
    }

    pub(crate) fn flags(&self) -> Result<Vec<SourceFlags>, String> {
        self.answer(b'f', &[], |r, files| {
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
    }

    pub(crate) fn test_programs(&self, wanted: &Writer) -> Result<Vec<TestProgram>, String> {
        self.answer(b'e', &wanted.bytes, |r, files| {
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
        })
    }
}

impl Run<'_> {
    pub(crate) fn held(&self, f: UnitId) -> Option<&HeldIface> {
        self.iface.get(f.idx())?.as_ref()
    }

    pub(crate) fn check_part(&self, m: usize, n: usize) -> &[u8] {
        self.check
            .get(m)
            .and_then(Option::as_ref)
            .and_then(|c| c.sections.get(n))
            .map_or(&[], |s| s)
    }

    pub(crate) fn builds_module(&self, m: usize) -> bool {
        self.front.mod_flags.get(m).is_some_and(|f| f & 2 != 0)
    }

    pub(crate) fn is_kept(&self, m: usize) -> bool {
        self.front.mod_flags.get(m).is_some_and(|f| f & 4 != 0)
    }

    pub(crate) fn public_main(&self, m: usize) -> bool {
        self.front.mod_flags.get(m).is_some_and(|f| f & 1 != 0)
    }

    pub(crate) fn host_owners(&self) -> &[u8] {
        &self.front.host_owners
    }

    pub(crate) fn test_plan(&self) -> Vec<Planned> {
        let counts = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
        if counts.is_empty() {
            self.front.test_plan.clone()
        } else {
            rechunk(&self.front.test_plan, counts)
        }
    }

    pub(crate) fn leaves(&self, linked: crate::wasm::Session) -> Option<Session> {
        let mut s = self.front.leaves.clone()?;
        s.linked = Some(linked);
        Some(s)
    }

    pub(crate) fn template_plans(&self, m: usize) -> Plans {
        let module = &self.table.modules[m];
        let job = format!("goal plans {} 0 {m}", module.unit.idx()).into_bytes();
        let given = self.front.keep.post_job(
            self.host,
            self.toolchain,
            &self.texts,
            "front",
            stage_of,
            None,
            |i, s| i.plans(&module.path, job, s),
        );
        self.stage(Stage::Body, given)
            .map_or_default(|p| p.into_iter().collect())
    }

    pub(crate) fn declaration_slot(&self, slot: &[u8]) -> Option<Span> {
        self.place(op::FOUND_DECLARATION, 0, slot)
    }

    pub(crate) fn node(&self, m: usize, node: NodeIdx) -> Option<Span> {
        self.place(op::FOUND_NODE, m, &node.raw().to_le_bytes())
    }

    fn place(&self, what: u8, at: usize, bytes: &[u8]) -> Option<Span> {
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"report\n");
        job.u32(1);
        job.u8(what);
        job.u32(u32_of(at));
        job.blob(bytes);
        let ans = self.front.keep.post_job(
            self.host,
            self.toolchain,
            &self.texts,
            "front",
            stage_of,
            None,
            |i, s| {
                i.does(job.bytes, s, |why| {
                    NotImplemented::bug(
                        Stage::PackageResult,
                        format!("the front stage failed on the job `report`: {why}"),
                    )
                })
            },
        );
        let ans = self.stage(Stage::PackageResult, ans)?;
        let mut r = Reader::new(&ans);
        let placed = DiagBuf::read(&mut r);
        let ok = if r.ok() && r.at_end() {
            Ok(())
        } else {
            Err(NotImplemented::bug(
                Stage::PackageResult,
                "the placed rows do not read",
            ))
        };
        self.stage(Stage::PackageResult, ok)?;
        placed.rows().next().map(|row| row.primary)
    }

    pub(crate) fn count_task(&self, kind: &str, started: u64) {
        let elapsed = self.host.clock.now_ns().saturating_sub(started);
        let mut c = lock(&self.counters);
        if let Some(n) = c.tasks.get_mut(kind) {
            *n += 1;
        } else {
            c.tasks.insert(kind.to_owned(), 1);
        }
        if let Some(ns) = c.stage_ns.get_mut(kind) {
            *ns += elapsed;
        } else {
            c.stage_ns.insert(kind.to_owned(), elapsed);
        }
    }
}

impl crate::Env<'_> {
    pub(crate) fn build_id(&self) -> u64 {
        self.run.front.build_id
    }
}

/// Test-only probe exercising `selfhost::Session::ended_by` after a front
/// stage failure.
#[cfg(feature = "testing")]
#[must_use]
pub fn probe_session_ended_by(extra_calls: usize) -> Option<(usize, usize)> {
    let session = crate::selfhost::Session::holding(2);
    let first_err = {
        let mut held = session.hold().ok()?;
        held.does(
            b"parse bad 00000000000000000000000000000000".to_vec(),
            &mut |_| Vec::new(),
            |why| NotImplemented::bug(Stage::Parse, format!("probe trap: {why}")),
        )
        .expect_err("expected front trap")
    };
    let mut told = usize::from(session.ended_by(&first_err) == Some(true));
    let mut silenced = 0;
    for _ in 0..extra_calls {
        let err = session.hold().err()?;
        match session.ended_by(&err) {
            Some(true) => told += 1,
            Some(false) => silenced += 1,
            None => {}
        }
    }
    Some((told, silenced))
}

/// Test-only probe that sends one raw request `req` to [`DriverHost`] (with the
/// front `Session` extension installed) and returns `(recorded_bug, stopped)`.
#[cfg(feature = "testing")]
#[must_use]
pub fn probe_front_request(
    host: &Host<'_>,
    req: &[u8],
    with_coord: bool,
) -> (Option<String>, bool) {
    let ext: Box<ExtHandler<'_>> = Box::new(
        |blobs: &crate::host::blobs::BlobArena, r: &mut Reader<'_>| {
            Session::serve(None, &[], blobs, r)
                .map_err(|sub| format!("an unknown OP_EXT session sub-opcode {sub}"))
        },
    );
    crate::host::probe_request(host, req, with_coord, "front", stage_of, Some(ext))
}
