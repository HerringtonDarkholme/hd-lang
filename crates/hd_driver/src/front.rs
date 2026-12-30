//! Thin Rust host for the front half of a compilation run (#3384), split into
//! three focused submodules:
//! - [`host`]: named binary protocol opcodes (`op`), unified request
//!   dispatcher (`FrontKeep::serve`), `run`, and `lex`-stage tool queries.
//! - [`pool`]: zero-copy opaque blob arena (`Blobs`), parse/index
//!   deduplication, `SharedBoard`, and parallel worker pool (`Board`).
//! - [`wire`]: coordinator start encoding (`encode_start`) and direct-to-
//!   `Output` result decoding (`decode_front_done`).
//!
//! All module discovery, red-green scheduling, diagnostic placement, host
//! declaration checks, capability checks, editor queries, doc scopes, test
//! planning, and REPL session leaves run in `selfhost/src/front/coordinator.hd`.

mod host;
mod pool;
mod wire;

use std::sync::Arc;

use hd_base::diag::DiagBuf;
use hd_base::wire::{Reader, Writer};
use hd_base::{
    DefId, FileId, Hash128, HashSet, ModuleId, NodeIdx, NotImplemented, Span, Stage, UnitId,
};
use hd_project::ModuleTable;

pub use host::op;
pub(crate) use host::{FrontKeep, Tool, run};
#[cfg(feature = "testing")]
pub use host::{probe_front_request, probe_session_ended_by};
#[cfg(feature = "testing")]
pub use pool::with_front_spawn_limit;
pub(crate) use pool::{Blobs, write_sections};
#[cfg(feature = "testing")]
pub use wire::probe_corrupt_leaves;
pub(crate) use wire::{BuiltRepl, body_index, r_strs, rechunk, runs_in, w_u32s};

use crate::session::Session;
use crate::{
    CacheSection, CheckOut, Goal, InitRun, Output, Plans, Run, TestCase, Texts, lock, u32_of,
};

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
    pub(crate) keep: Arc<FrontKeep>,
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

    pub(crate) fn fixture_modules(&self) -> &HashSet<String> {
        self.fixture_modules.get_or_init(|| {
            let Goal::Fixture { modules } = &self.goal else {
                return HashSet::default();
            };
            let pkg = hd_project::package_ident(&self.package);
            modules.iter().map(|m| format!("{pkg}.{m}")).collect()
        })
    }

    pub(crate) fn template_plans(&self, m: usize) -> Plans {
        let module = &self.table.modules[m];
        let job = format!("goal plans {} 0 {m}", module.unit.idx()).into_bytes();
        let given = self
            .front
            .keep
            .post_job(self.host, self.toolchain, &self.texts, |i, s| {
                i.plans(&self.paths, &module.path, job, s)
            });
        self.stage(Stage::Body, given)
            .map_or_default(|p| p.into_iter().collect())
    }

    pub(crate) fn declaration(&self, def: DefId) -> Option<Span> {
        let (mut tables, mut head, mut slot) = (self.blank(), Writer::default(), Writer::default());
        let row = tables.def(def);
        tables.write(&mut head);
        slot.u32(0);
        slot.blob(&head.bytes);
        slot.u32(row);
        self.place(op::FOUND_DECLARATION, 0, &slot.bytes)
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
        let ans = self
            .front
            .keep
            .post_job(self.host, self.toolchain, &self.texts, |i, s| {
                i.does(job.bytes, s, |why| {
                    NotImplemented::bug(
                        Stage::PackageResult,
                        format!("the front stage failed on the job `report`: {why}"),
                    )
                })
            });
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

    pub(crate) fn count_task(&self, kind: &'static str, started: u64) {
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind).or_default() += 1;
        *c.stage_ns.entry(kind).or_default() += self.host.clock.now_ns().saturating_sub(started);
    }
}

impl crate::Env<'_> {
    pub(crate) fn build_id(&self) -> u64 {
        self.run.front.build_id
    }
}
