//! Back-half compilation wiring over the unified [`crate::host::DriverHost`]
//! (#3384):
//! - [`op`]: back-half wire constants (`JOB_*`, `EXT_*`, `SLOT_*`, `CODE_*`,
//!   `NS_*`, `KIND_*`, `WORK_*`, `GOAL_*`, `BUILD_*`, `STOP_*`, `SPAN_*`,
//!   `WHY_*`, `LINK_*`), verified in lockstep against
//!   `selfhost/src/program/protocol.hd`, `selfhost/src/link/program.hd`, and
//!   `selfhost/src/emit/request.hd`.
//! - [`run`]: runs `selfhost/src/program/coordinator.hd` (`opt` on slot 0,
//!   `code` on slot 1 via `OP_STAGE_CALL` / `OP_PAR_MAP` / `OP_POOL_*`) over
//!   `DriverHost`, sharing the front half's `BlobArena` zero-copy with a fresh
//!   `KvBoard` and a 2-sub-op `OP_EXT` bridge (`EXT_TUPLE_PLANS`,
//!   `EXT_RENDER_OWN`).

use std::sync::Arc;

use hd_base::diag::Code;
use hd_base::wire::{Reader, Writer};
use hd_base::{
    BuildProfile, Hash128, NodeIdx, NotImplemented, Span, StableHasher, Stage, WasmTarget,
};
use hd_cache::EntryKind;

use crate::front::{NOWHERE, r_strs};
use crate::host::{DriverHost, ExtHandler, HostKeep};
use crate::selfhost::Session as StageSession;
use crate::tir::{NONE, u32_of};
use crate::{CacheSection, Goal, OwnText, Run, lock};

macro_rules! back_protocol_ops {
    (
        u8 { $( $(#[$m8:meta])* $n8:ident = $v8:expr, )* }
        u32 { $( $(#[$m32:meta])* $n32:ident = $v32:expr, )* }
    ) => {
        /// Shared wire constants for the back half (`opt` + `code` stages),
        /// mirrored verbatim in `selfhost/src/program/protocol.hd`,
        /// `selfhost/src/link/program.hd`, and `selfhost/src/emit/request.hd`.
        pub mod op {
            $( $(#[$m8])* pub const $n8: u8 = $v8; )*
            $( $(#[$m32])* pub const $n32: u32 = $v32; )*

            /// Complete list of shared `u8` back-half protocol constants for
            /// drift tests (`tests/unit/back.rs`).
            #[cfg(feature = "testing")]
            pub const ALL_U8: &[(&str, u8)] = &[ $( (stringify!($n8), $n8), )* ];

            /// Complete list of shared `u32` back-half protocol constants for
            /// drift tests (`tests/unit/back.rs`).
            #[cfg(feature = "testing")]
            pub const ALL_U32: &[(&str, u32)] = &[ $( (stringify!($n32), $n32), )* ];
        }
    };
}

back_protocol_ops! {
    u8 {
        // Optimizer / coordinator job opcodes (`pkg.program.job`).
        #[cfg(feature = "testing")]
        JOB_OWN = 1,
        #[cfg(feature = "testing")]
        JOB_PRICE = 4,
        #[cfg(feature = "testing")]
        JOB_COLLECT = 5,
        #[cfg(feature = "testing")]
        JOB_SITES = 9,
        #[cfg(feature = "testing")]
        JOB_LAYOUTS = 12,
        #[cfg(feature = "testing")]
        JOB_FINGERPRINTS = 15,
        #[cfg(feature = "testing")]
        JOB_DEEP = 16,
        #[cfg(feature = "testing")]
        JOB_REACH = 18,
        JOB_COORDINATOR_BUILD = 22,
        #[cfg(feature = "testing")]
        JOB_BLOBS_PATHS = 23,

        // Back-half `OP_EXT` sub-opcodes.
        EXT_TUPLE_PLANS = 0,
        EXT_RENDER_OWN = 1,

        // Back-half opaque stage slots (`OP_STAGE_CONFIG` / `OP_STAGE_CALL` / `OP_STAGE_END`).
        #[cfg(feature = "testing")]
        SLOT_OPT = 0,
        SLOT_CODE = 1,

        // Code-stage job tags (trailing byte of `code_stage` payloads).
        #[cfg(feature = "testing")]
        CODE_LINK = 1,
        #[cfg(feature = "testing")]
        CODE_UNITS = 2,
        #[cfg(feature = "testing")]
        CODE_PART = 3,
        #[cfg(feature = "testing")]
        CODE_TRACE = 0x80,

        // Back-half `KvBoard` namespaces (opaque to Rust `KvBoard`; mirrored for lockstep).
        #[cfg(feature = "testing")]
        NS_CONFIG = 0,
        #[cfg(feature = "testing")]
        NS_MOD_BODIES = 1,
        #[cfg(feature = "testing")]
        NS_BODY_FACTS = 2,
        #[cfg(feature = "testing")]
        NS_BODY_DECLS = 3,
        #[cfg(feature = "testing")]
        NS_DECLS = 4,
        NS_DEEP = 5,
        #[cfg(feature = "testing")]
        NS_EFFECTS = 6,
        #[cfg(feature = "testing")]
        NS_SUMMARIES = 7,
        #[cfg(feature = "testing")]
        NS_SUMMARY_HASHES = 8,
        #[cfg(feature = "testing")]
        NS_COPY_SLOTS = 9,
        #[cfg(feature = "testing")]
        NS_COPY_MADE = 10,
        #[cfg(feature = "testing")]
        NS_OWNED_ITEMS = 11,
        #[cfg(feature = "testing")]
        NS_BODIES_DECODED = 12,
        #[cfg(feature = "testing")]
        NS_GLOBAL_BODIES = 13,
        #[cfg(feature = "testing")]
        NS_MOD_META = 14,
        #[cfg(feature = "testing")]
        NS_LINK_CHUNK = 15,
        #[cfg(feature = "testing")]
        NS_LINK_RESULT = 16,
        #[cfg(feature = "testing")]
        NS_LINK_DECODED = 17,

        // Back-half `hd_cache::EntryKind` discriminants (`EntryKind::* as u8`).
        #[cfg(feature = "testing")]
        KIND_LINK = hd_cache::EntryKind::Link as u8,
        #[cfg(feature = "testing")]
        KIND_OWNED = hd_cache::EntryKind::Owned as u8,
        #[cfg(feature = "testing")]
        KIND_UNIT = hd_cache::EntryKind::Unit as u8,
        #[cfg(feature = "testing")]
        KIND_DECLS = hd_cache::EntryKind::Decls as u8,
        #[cfg(feature = "testing")]
        KIND_EFFECTS = hd_cache::EntryKind::Effects as u8,
        #[cfg(feature = "testing")]
        KIND_LINKED = hd_cache::EntryKind::Linked as u8,
        #[cfg(feature = "testing")]
        KIND_DEEP = hd_cache::EntryKind::Deep as u8,
        #[cfg(feature = "testing")]
        KIND_COLLECTED = hd_cache::EntryKind::Collected as u8,

        // Back-half `hd_base::work::Counter::ALL` discriminants (`RT_WORK_ADD`).
        #[cfg(feature = "testing")]
        WORK_UNITS_EMITTED = hd_base::work::Counter::UnitsEmitted as u8,
        #[cfg(feature = "testing")]
        WORK_UNITS_REUSED = hd_base::work::Counter::UnitsReused as u8,
        #[cfg(feature = "testing")]
        WORK_LINKED_FUNCTIONS = hd_base::work::Counter::LinkedFunctions as u8,
        #[cfg(feature = "testing")]
        WORK_STAGE_UNITS = hd_base::work::Counter::StageUnits as u8,

        // Back-half build goal tags (`JOB_COORDINATOR_BUILD`).
        #[cfg(any(feature = "fixtures", feature = "testing"))]
        GOAL_FIXTURE = 0,
        GOAL_PROGRAM = 1,
        GOAL_REPL_SINGLE = 2,
        GOAL_SCENARIO = 3,
        GOAL_TESTS = 4,
        GOAL_REPL_JOINED = 5,
        GOAL_ENGINE = 6,

        // Top-level status tags of a `JOB_COORDINATOR_BUILD` reply.
        BUILD_OK = 0,
        BUILD_REFUSED = 1,
        BUILD_STOP = 2,

        // Stop reason tags in `BUILD_STOP` and `Stage.stopped`.
        #[cfg(feature = "testing")]
        STOP_BUG = 1,
        #[cfg(feature = "testing")]
        STOP_REFUSED = 2,
        #[cfg(feature = "testing")]
        STOP_LIMIT = 3,
        STOP_UNWRITTEN = 5,
        STOP_EMIT_BUG = 6,
        STOP_LINK_BUG = 7,
        STOP_EMIT_LIMIT = 8,
        STOP_EMIT_VECTOR = 9,

        // Source-span resolution tags in `BUILD_REFUSED` / `BUILD_STOP`.
        SPAN_NONE = 0,
        SPAN_DECL = 1,
        SPAN_NODE = 2,

        // Link refusal reason tags (`pkg.link.program` / `pkg.link.units`).
        #[cfg(feature = "testing")]
        WHY_EMITTER = 0,
        #[cfg(feature = "testing")]
        WHY_LINKER = 1,
        #[cfg(feature = "testing")]
        WHY_LIMIT = 2,
        #[cfg(feature = "testing")]
        WHY_VECTOR = 3,
    }
    u32 {
        // Link job and emitter request versions and flags (`pkg.link.program`).
        #[cfg(feature = "testing")]
        LINK_JOB_VERSION = 4,
        #[cfg(feature = "testing")]
        LINK_REQUEST_VERSION = 25,
        #[cfg(feature = "testing")]
        LINK_OPEN = 1,
        #[cfg(feature = "testing")]
        LINK_TOOLS = 2,
        #[cfg(feature = "testing")]
        LINK_AUDITS = 4,
        #[cfg(feature = "testing")]
        LINK_INPUT = 8,
        #[cfg(feature = "testing")]
        LINK_NATIVE = 16,
        #[cfg(feature = "testing")]
        LINK_STORES = 32,
        #[cfg(feature = "testing")]
        LINK_COMPARES = 64,
    }
}

/// Encodes `selfhost/src/program/settings.hd` for an `opt` or `code` stage.
pub(crate) fn settings_bytes(
    run: &Run<'_>,
    native: bool,
    shares: bool,
    verify_hits: bool,
) -> Vec<u8> {
    let gates = &run.gates;
    let mut program = StableHasher::new("stored-settings-v1");
    run.hash_run_settings(&mut program);
    let program_hash = program.finish();

    let mut tc_hash = StableHasher::new("stored-toolchain-v1");
    tc_hash.hash(run.toolchain);
    tc_hash.hash(gates.steps);
    let shared_toolchain = tc_hash.finish();

    #[cfg(feature = "testing")]
    let (verify_stored, forget_reads) = (
        crate::testing::verifies_stored(run),
        crate::testing::forget_bits(run),
    );
    #[cfg(not(feature = "testing"))]
    let (verify_stored, forget_reads) = (false, 0u16);

    let mut base = StableHasher::new("collection-base-v1");
    run.hash_run_settings(&mut base);
    base.u8(u8::from(run.target == WasmTarget::Wasm64));
    base.u8(u8::from(gates.release));
    base.u8(u8::from(gates.checked));
    base.u8(u8::from(run.report()));
    base.u8(u8::from(gates.verify));
    base.u8(u8::from(gates.native_steps));
    base.u8(u8::from(gates.optimized));
    base.str(&run.package);
    base.str(&format!("{:?}", run.goal));
    let collection_base = base.finish();

    let mut w = Writer::default();
    w.u8(u8::from(run.target == WasmTarget::Wasm64));
    w.u8(u8::from(gates.release));
    w.u8(u8::from(gates.checked));
    w.u8(u8::from(run.report()));
    w.u8(u8::from(gates.verify));
    w.u8(u8::from(native));
    w.u8(u8::from(gates.optimized));
    w.u8(u8::from(shares));
    w.hash(program_hash);
    w.u8(u8::from(verify_hits));
    w.u8(u8::from(verify_stored));
    w.u32(u32::from(forget_reads));
    w.u8(u8::from(!run.host.render_tir.is_empty()));
    w.u32(u32_of(crate::sched::map_width()));
    w.u8(u8::from(run.keeps_collections()));
    w.u8(u8::from(run.package == "std"));
    w.hash(shared_toolchain);
    w.hash(collection_base);
    w.bytes
}

fn stage_of(kind: &str) -> Stage {
    match kind {
        "Emit" => Stage::Emit,
        "Link" | "LinkPart" => Stage::Link,
        _ => Stage::Collect,
    }
}

impl Run<'_> {
    /// A stored link `sections` as this run's program or chunks; false when
    /// they do not decode, and the program is linked.
    pub(super) fn linked(&self, sections: &[CacheSection]) -> bool {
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
}

/// Runs collection, fixture discovery, declaration deep hashing, and linking
/// through the `opt` coordinator over [`DriverHost`].
pub(crate) fn run(run: &Run<'_>) {
    if lock(&run.diags).has_errors() {
        return;
    }
    let module = |path: &str| run.table.module(path).map_or(NONE, |m| u32_of(m.idx()));
    let (goal_kind, cases): (u8, Vec<(String, String, u32)>) = match &run.goal {
        Goal::Fixture { .. } => {
            #[cfg(not(feature = "fixtures"))]
            {
                run.stage::<()>(
                    Stage::Collect,
                    Err(NotImplemented::new(
                        Stage::Collect,
                        "fixture emission requires hd_driver's fixtures feature",
                    )),
                );
                return;
            }
            #[cfg(feature = "fixtures")]
            (op::GOAL_FIXTURE, Vec::new())
        }
        Goal::Program { entry } => {
            let path = format!("{}.{entry}", hd_project::package_ident(&run.package));
            let m = module(&path);
            (op::GOAL_PROGRAM, vec![(path, "main".to_owned(), m)])
        }
        Goal::Scenario { entry, .. } => {
            let path = format!("{}.{entry}", hd_project::package_ident(&run.package));
            let m = module(&path);
            (op::GOAL_SCENARIO, vec![(path, "main".to_owned(), m)])
        }
        Goal::ReplInput { input } => {
            let path = hd_project::module_path(&run.package, &hd_project::repl_file(*input));
            let m = module(&path);
            let kind = if run.repl_inputs.joined {
                op::GOAL_REPL_JOINED
            } else {
                op::GOAL_REPL_SINGLE
            };
            (kind, vec![(path, String::new(), m)])
        }
        Goal::Tests { .. } => {
            let cases: Vec<_> = run
                .test_plan()
                .into_iter()
                .filter(|p| p.case.run.is_some())
                .map(|p| (p.case.module, p.item, u32_of(p.module)))
                .collect();
            if cases.is_empty() {
                return;
            }
            (op::GOAL_TESTS, cases)
        }
        Goal::Engine => (op::GOAL_ENGINE, Vec::new()),
        Goal::Analyze | Goal::CheckTests => return,
    };
    let Some(pkey) = run.front.program_key else {
        return;
    };
    let fixture = matches!(run.goal, Goal::Fixture { .. });
    let session = run.session.is_some();
    let stored_link = !run.map_instructions && !session && !fixture;
    if stored_link
        && let Some(sections) = run.lookup(EntryKind::Link, pkey)
        && run.linked(&sections)
    {
        return;
    }
    // Check that every built root module has a complete, error-free check entry.
    for m in 0..run.table.modules.len() {
        let Some(c) = run.check[m].as_ref() else {
            if run.table.modules[m].package == 0 && run.builds_module(m) {
                run.stage::<()>(
                    Stage::Collect,
                    Err(NotImplemented::bug(
                        Stage::Collect,
                        "a module's check entry did not decode",
                    )),
                );
                return;
            }
            continue;
        };
        if c.has_errors() || !c.whole || c.sections.len() < 4 {
            run.stage::<()>(
                Stage::Collect,
                Err(NotImplemented::bug(
                    Stage::Collect,
                    "a module's check entry did not decode",
                )),
            );
            return;
        }
    }
    // Front half is done; drop its warm stage instances before `opt` starts.
    run.front.keep.end_stages();

    let threads = crate::sched::map_width();
    let opt_settings: Arc<[u8]> = settings_bytes(
        run,
        run.gates.native_steps,
        threads > 1,
        run.verifies_cache_hits(),
    )
    .into();
    let link_settings = settings_bytes(run, run.gates.native, false, false);
    let job = encode_build_request(run, goal_kind, pkey, stored_link, &cases, &link_settings);
    let keep = Arc::new(HostKeep::with_blobs(
        StageSession::holding_opt(threads, opt_settings),
        threads,
        Arc::clone(&run.front.keep.blobs),
    ));
    keep.register_slot(
        op::SLOT_CODE,
        Arc::new(|_init, width| StageSession::holding_code(width.max(1))),
    );
    let ext: Box<ExtHandler<'_>> =
        Box::new(move |driver: &DriverHost<'_>, r: &mut Reader<'_>| serve_ext(run, driver, r));
    let driver = DriverHost::new(
        run.host,
        run.toolchain,
        Arc::clone(&keep),
        Vec::new(),
        Vec::new(),
        "opt",
        stage_of,
        Some(ext),
    );
    let reach = crate::phase("collect: reach");
    let reply = driver.run_coordinator(job);
    drop(reach);
    keep.end_stages();
    merge_counters(run, &driver);

    if let Some((stage, bug)) = lock(&driver.stage_stop).take() {
        run.stop(stage, &bug);
        return;
    }
    let bytes = match reply {
        Ok(b) => b,
        Err(bug) => {
            run.stop(bug.stage, &bug);
            return;
        }
    };
    let mut r = Reader::new(&bytes);
    r.blob();
    match r.u8() {
        0 => {
            let msg = format!(
                "the `opt` stage did not build the program: it has no answer for {}",
                r.str()
            );
            run.stop(Stage::Collect, &NotImplemented::bug(Stage::Collect, msg));
            return;
        }
        1 => {}
        _ => {
            let msg = format!("the `opt` stage did not build the program: {}", r.str());
            run.stop(Stage::Collect, &NotImplemented::bug(Stage::Collect, msg));
            return;
        }
    }
    decode_build_reply(run, &driver, r.rest());
}

fn merge_counters(run: &Run<'_>, driver: &DriverHost<'_>) {
    let from = std::mem::take(&mut *lock(&driver.counters));
    let mut to = lock(&run.counters);
    for (k, v) in from.hits {
        *to.hits.entry(k).or_default() += v;
    }
    for (k, v) in from.misses {
        *to.misses.entry(k).or_default() += v;
    }
    for (k, v) in from.tasks {
        *to.tasks.entry(k).or_default() += v;
    }
    for (k, v) in from.stage_ns {
        *to.stage_ns.entry(k).or_default() += v;
    }
}

fn serve_ext(
    run: &Run<'_>,
    driver: &DriverHost<'_>,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    match r.u8() {
        op::EXT_TUPLE_PLANS => {
            let count = r.count();
            let reqs: Vec<(Hash128, u32)> = (0..count).map(|_| (r.hash(), r.u32())).collect();
            if !r.ok() || !r.at_end() {
                return Err("a malformed EXT_TUPLE_PLANS request".to_owned());
            }
            let mut w = Writer::default();
            for (template_hash, mod_idx) in reqs {
                if let Some(plan) = run.tuple_plan(template_hash, mod_idx as usize) {
                    w.u8(1);
                    w.blob(&plan);
                } else {
                    w.u8(0);
                }
            }
            Ok(w.bytes)
        }
        op::EXT_RENDER_OWN => {
            let item = r.str().to_owned();
            let sub = u16::try_from(r.u32()).unwrap_or(u16::MAX);
            let blob_id = r.u32();
            let summary_view = r.str().to_owned();
            let kept: Vec<(u32, u32)> = (0..r.count()).map(|_| (r.u32(), r.u32())).collect();
            let syn: Vec<NodeIdx> = (0..r.count()).map(|_| NodeIdx::from_raw(r.u32())).collect();
            let sec_map: Vec<(Hash128, u32)> =
                (0..r.count()).map(|_| (r.hash(), r.u32())).collect();
            if !r.ok() || !r.at_end() {
                return Err("a malformed EXT_RENDER_OWN request".to_owned());
            }
            render_own(
                run,
                driver,
                &item,
                sub,
                blob_id,
                &summary_view,
                &kept,
                syn,
                &sec_map,
            )?;
            Ok(Vec::new())
        }
        other => Err(format!("an unknown back OP_EXT sub-opcode {other}")),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_own(
    run: &Run<'_>,
    driver: &DriverHost<'_>,
    item: &str,
    sub: u16,
    blob_id: u32,
    summary_view: &str,
    kept: &[(u32, u32)],
    syn: Vec<NodeIdx>,
    sec_map: &[(Hash128, u32)],
) -> Result<(), String> {
    if !run.renders_tir(item) {
        return Ok(());
    }
    let path = if sub == 0 {
        item.to_owned()
    } else {
        format!("{item}#{sub}")
    };
    if lock(&run.own_text).contains_key(&path) {
        return Ok(());
    }
    let blob = driver.keep.blobs.get(blob_id)?;
    let mut wire = Writer::default();
    wire.u32(0);
    wire.bytes.extend_from_slice(blob.as_bytes());
    let sec_lookup: hd_base::HashMap<Hash128, u32> = sec_map.iter().copied().collect();
    let mut sec_cache: Vec<crate::host::blobs::Blob> = Vec::new();
    let mut sec_by_hash: hd_base::HashMap<Hash128, usize> = hd_base::HashMap::default();
    for (&mh, &bid) in &sec_lookup {
        if let Ok(b) = driver.keep.blobs.get(bid) {
            let idx = sec_cache.len();
            sec_cache.push(b);
            sec_by_hash.insert(mh, idx);
        }
    }
    let mut text = crate::tir_view::text(
        &wire.bytes,
        kept,
        &|mh| sec_by_hash.get(&mh).map(|&i| sec_cache[i].as_bytes()),
        &|h| {
            let mut req = Writer::default();
            req.u8(op::NS_DEEP);
            req.u32(1);
            req.hash(h);
            if let Ok(ans) = driver.keep.kv.op_hget(&mut Reader::new(&req.bytes)) {
                let mut ar = Reader::new(&ans);
                if ar.u8() != 0 {
                    return ar.blob().to_vec();
                }
            }
            run.fetch(EntryKind::Deep, h)
                .and_then(|s| s.into_iter().next())
                .map_or_default(|s| s.to_vec())
        },
    );
    text.push_str(summary_view);
    lock(&run.own_text).insert(path, OwnText { text, syn });
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn encode_build_request(
    run: &Run<'_>,
    goal_kind: u8,
    pkey: Hash128,
    stored_link: bool,
    cases: &[(String, String, u32)],
    link_settings: &[u8],
) -> Vec<u8> {
    let fixture = matches!(run.goal, Goal::Fixture { .. });
    let session = run.session.is_some();
    let open_world = session || matches!(run.goal, Goal::ReplInput { .. });
    let audits = cfg!(feature = "checked-report")
        && run.report()
        && !fixture
        && !session
        && !run.repl_inputs.joined;
    let allow_stores_units = !session && !fixture && run.package != "std";
    let bits = u8::from(stored_link)
        | (u8::from(run.test_chunks.is_some()) << 1)
        | (u8::from(session) << 2)
        | (u8::from(open_world) << 3)
        | (u8::from(run.repl_inputs.joined) << 4)
        | (u8::from(run.map_instructions) << 5)
        | (u8::from(audits) << 6)
        | (u8::from(allow_stores_units) << 7);

    let mut w = Writer::default();
    w.u8(op::JOB_COORDINATOR_BUILD);
    w.u8(goal_kind);
    w.str(&run.package);
    w.str(&format!("{:?}", run.goal));
    w.hash(pkey);
    w.u8(bits);
    #[cfg(feature = "testing")]
    let extra_bits =
        u8::from(crate::testing::prices_armed(run)) | (u8::from(hd_base::trace::on()) << 1);
    #[cfg(not(feature = "testing"))]
    let extra_bits = u8::from(hd_base::trace::on()) << 1;
    w.u8(extra_bits);
    for f in [
        run.features.default,
        run.features.native,
        run.features.external,
    ] {
        w.u8(u8::from(f.native));
    }
    w.blob(link_settings);
    for h in [
        run.toolchain,
        run.gates.steps,
        run.decided.package,
        run.decided.settings,
        run.gates.key,
    ] {
        w.hash(h);
    }
    let linked_sess = run.session.and_then(|s| s.linked.as_ref());
    let ran: Vec<_> = linked_sess
        .into_iter()
        .flat_map(crate::wasm::Session::ran)
        .collect();
    w.len_of(&ran);
    for k in ran {
        w.hash(k);
    }
    w.blob(linked_sess.map_or(&[][..], crate::wasm::Session::form));

    let tests = matches!(run.goal, Goal::Tests { .. } | Goal::Engine);
    if let Some(price) = run.test_chunks.filter(|_| tests) {
        w.u8(1);
        w.u64(price.page);
        w.u64(price.relink);
    } else {
        w.u8(0);
    }
    if let Goal::Scenario {
        entry,
        hold: Some(held),
    } = &run.goal
    {
        w.u8(1);
        w.str(&format!(
            "{}.{entry}",
            hd_project::package_ident(&run.package)
        ));
        w.str(&held.func);
        w.u8(u8::from(held.active));
    } else {
        w.u8(0);
    }

    // Start/build metadata (`start`, `c_hosts`, `c_build`, `profile`, `packages`).
    w.u8(u8::from(run.checked()));
    w.u8(u8::from(run.report()));
    w.u8(u8::from(run.single_file));
    w.u8(u8::from(run.build_profile == BuildProfile::Release));
    w.u8(u8::from(!run.host.render_tir.is_empty()));
    w.u8(u8::from(run.gates.optimized));
    w.u64(run.front.build_id);
    w.blob(run.host_owners());
    w.len_of(&run.table.roots);
    for (root, package) in run.table.roots.iter().zip(&run.table.packages) {
        w.str(root);
        w.str(&hd_project::package_ident(package));
    }

    // Modules with their `BlobArena` section handles (`[items, bodies, flow]`).
    let std_pkg = run.table.packages.len();
    let cycle_mods: hd_base::HashSet<&str> = run
        .init_runs
        .iter()
        .flatten()
        .flatten()
        .map(|r| r.module.as_str())
        .collect();
    w.len_of(&run.table.modules);
    for (m, info) in run.table.modules.iter().enumerate() {
        w.str(&info.path);
        w.u32(u32::from(info.package));
        w.u32(u32_of(info.unit.idx()));
        let c = run.check[m].as_ref();
        let has_check = c.is_some();
        let init_has = c.is_some_and(crate::CheckOut::initializes);
        let is_std = usize::from(info.package) + 1 == std_pkg;
        let is_fetched = run.fetched[usize::from(info.package)];
        let is_kept = run.is_kept(m);
        let first_use = is_std
            && info.package != 0
            && run.session.is_none()
            && !cycle_mods.contains(info.path.as_str());
        let m_bits = u8::from(init_has && !is_kept)
            | (u8::from(info.package == 0) << 1)
            | (u8::from(run.public_main(m)) << 2)
            | (u8::from(is_std) << 3)
            | (u8::from(is_fetched) << 4)
            | (u8::from(is_kept) << 5)
            | (u8::from(first_use) << 6)
            | (u8::from(has_check) << 7);
        w.u8(m_bits);
        let [items_b, bodies_b, flow_b] = run.front.check_blobs.get(m).copied().unwrap_or([0; 3]);
        let items_len = c
            .and_then(|co| co.sections.get(2))
            .map_or(0, |s| u32_of(s.len()));
        w.u32(items_b);
        w.u32(items_len);
        w.u32(bodies_b);
        w.u32(flow_b);
        for list in [&run.deps[m], &run.test_uses[m]] {
            w.len_of(list);
            for d in list {
                w.u32(u32_of(d.idx()));
            }
        }
    }

    // Units with their `BlobArena` interface handles (`(has_iface, items, items_len, docs)`).
    w.len_of(&run.table.units);
    for (u, unit) in run.table.units.iter().enumerate() {
        let held = run.held(unit.id);
        let (iface_items, iface_docs) = run.front.iface_blobs.get(u).copied().unwrap_or((0, 0));
        let iface_items_len = held
            .and_then(|h| h.sections.first())
            .map_or(0, |s| u32_of(s.len()));
        w.u8(u8::from(held.is_some()));
        w.u32(iface_items);
        w.u32(iface_items_len);
        w.u32(iface_docs);
        w.len_of(&unit.modules);
        for m in &unit.modules {
            w.u32(u32_of(m.idx()));
        }
    }

    // Module-cycle split initialization runs (`InitStep`s).
    let cycles: Vec<_> = run.init_runs.iter().flatten().collect();
    w.len_of(&cycles);
    for cycle in cycles {
        w.len_of(cycle);
        for r in cycle {
            w.str(&r.module);
            w.u32(r.start);
            w.u32(r.insts.start);
            w.u32(r.insts.end);
            w.u32(
                run.table
                    .module(&r.module)
                    .map_or(NONE, |m| u32_of(m.idx())),
            );
        }
    }

    w.len_of(cases);
    for (mp, item, m_idx) in cases {
        w.str(mp);
        w.str(item);
        w.u32(*m_idx);
    }

    let fixture_paths: Vec<String> = match &run.goal {
        Goal::Fixture { modules } => {
            let pkg = hd_project::package_ident(&run.package);
            modules.iter().map(|m| format!("{pkg}.{m}")).collect()
        }
        _ => Vec::new(),
    };
    let inputs: Vec<(u32, u32)> = if run.repl_inputs.joined {
        run.repl_inputs
            .sorted
            .iter()
            .filter(|(n, ..)| run.repl_inputs.builds(*n))
            .map(|&(n, m, _)| (n, u32_of(m)))
            .collect()
    } else {
        fixture_paths
            .iter()
            .filter_map(|path| Some((0, u32_of(run.table.module(path)?.idx()))))
            .collect()
    };
    w.len_of(&inputs);
    for (n, m) in inputs {
        w.u32(n);
        w.u32(m);
    }
    w.len_of(&fixture_paths);
    for mp in &fixture_paths {
        w.str(mp);
    }
    w.bytes
}

fn decode_build_reply(run: &Run<'_>, driver: &DriverHost<'_>, bytes: &[u8]) {
    if decode_build_reply_inner(run, driver, bytes).is_none() {
        run.stage::<()>(
            Stage::Collect,
            Err(NotImplemented::bug(
                Stage::Collect,
                "the coordinator build result does not read",
            )),
        );
    }
}

fn decode_build_reply_inner(run: &Run<'_>, driver: &DriverHost<'_>, bytes: &[u8]) -> Option<()> {
    let mut r = Reader::new(bytes);
    match r.u8() {
        op::BUILD_OK => {
            let wasm_blobs: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
            let chunk_cases: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
            let origins_blob = r.u32();
            let form = r.blob();
            let inits: Vec<Hash128> = (0..r.count()).map(|_| r.hash()).collect();
            let notes = r_strs(&mut r);
            let layouts_n = r.count();
            #[cfg(feature = "fixtures")]
            let mut layouts_out = Vec::with_capacity(layouts_n);
            for _ in 0..layouts_n {
                let (item, lbytes) = (r.str(), r.blob());
                #[cfg(feature = "fixtures")]
                if let Some(layout) = crate::layouts::read_layout(lbytes) {
                    layouts_out.push(crate::FixtureLayout {
                        item: item.to_owned(),
                        layout,
                    });
                }
                #[cfg(not(feature = "fixtures"))]
                let _ = (item, lbytes);
            }
            let decl_rows = r.u32() as usize;
            let (units_emitted, owned_decoded) = (r_strs(&mut r), r_strs(&mut r));
            let tir_decoded = r_strs(&mut r);
            let prices_n = r.count();
            #[cfg(feature = "testing")]
            let mut prices = Vec::with_capacity(prices_n);
            for _ in 0..prices_n {
                let (name, cost) = (r.str(), r.u64());
                #[cfg(feature = "testing")]
                prices.push(crate::testing::Price {
                    name: name.to_owned(),
                    price: usize::try_from(cost).unwrap_or(usize::MAX),
                });
                #[cfg(not(feature = "testing"))]
                let _ = (name, cost);
            }
            let linked_functions = r.u32() as usize;
            let units_reused = r.u32() as usize;
            let shims_emitted = r.u32() as usize;
            let link_bodies = r.u32() as usize;
            absorb_counters(run, &mut r);
            if !r.ok() || !r.at_end() {
                return None;
            }
            let mut to_free = Vec::with_capacity(wasm_blobs.len() + usize::from(origins_blob != 0));
            let mut wasms = Vec::with_capacity(wasm_blobs.len());
            for &bid in &wasm_blobs {
                let blob = driver.keep.blobs.get(bid).ok()?;
                wasms.push(blob.as_bytes().to_vec());
                if bid != 0 {
                    to_free.push(bid);
                }
            }
            if origins_blob != 0 {
                let ob = driver.keep.blobs.get(origins_blob).ok()?;
                if run.map_instructions {
                    let mut or = Reader::new(ob.as_bytes());
                    let functions = crate::wasm::read_origins(&mut or)?;
                    let _ = run.instruction_origins.set(functions);
                }
                to_free.push(origins_blob);
            }
            let _ = driver.keep.blobs.free(&to_free);
            if !chunk_cases.is_empty() {
                let _ = run.chunk_cases.set(chunk_cases);
                let _ = run.chunk_wasm.set(wasms);
            } else if let Some(wasm) = wasms.into_iter().next() {
                let _ = run.wasm.set(wasm);
            }
            #[cfg(feature = "testing")]
            if !prices.is_empty() {
                crate::testing::record_prices(run, prices);
            }
            {
                let mut c = lock(&run.counters);
                if decl_rows != 0 {
                    c.decl_rows = decl_rows;
                }
                c.linked_functions += linked_functions;
                c.units_reused += units_reused;
                c.shims_emitted += shims_emitted;
                c.link_bodies += link_bodies;
                c.bodies_decoded += tir_decoded.len();
                c.tir_decoded.extend(tir_decoded);
                c.units_emitted.extend(units_emitted);
                c.owned_decoded.extend(owned_decoded);
            }
            if !notes.is_empty() || matches!(run.goal, Goal::Fixture { .. }) {
                let _ = run.fixture_notes.set(notes);
            }
            #[cfg(feature = "fixtures")]
            if !layouts_out.is_empty() || matches!(run.goal, Goal::Fixture { .. }) {
                let _ = run.fixture_layouts.set(layouts_out);
            }
            if let Some(earlier) = run.session.and_then(|s| s.linked.as_ref())
                && let Some(added) = run.leaves(earlier.with(form.to_vec(), &inits))
            {
                let _ = run.session_added.set(added);
            }
            Some(())
        }
        op::BUILD_REFUSED => {
            let (code, msg, span) = (
                Code::named(r.str()),
                r.str().to_owned(),
                read_span(run, &mut r),
            );
            absorb_counters(run, &mut r);
            if !r.ok() || !r.at_end() {
                return None;
            }
            lock(&run.diags).error(&code, span.unwrap_or(NOWHERE), &msg);
            Some(())
        }
        op::BUILD_STOP => {
            let (tag, code, msg) = (r.u8(), r.str().to_owned(), r.str().to_owned());
            let (primary, layout) = (read_span(run, &mut r), read_span(run, &mut r));
            absorb_counters(run, &mut r);
            if !r.ok() || !r.at_end() {
                return None;
            }
            let (stage, mut err) = match tag {
                op::STOP_UNWRITTEN => (Stage::Collect, NotImplemented::new(Stage::Collect, msg)),
                op::STOP_EMIT_BUG => (Stage::Emit, NotImplemented::bug(Stage::Emit, msg)),
                op::STOP_LINK_BUG => (Stage::Link, NotImplemented::bug(Stage::Link, msg)),
                op::STOP_EMIT_LIMIT => (
                    Stage::Emit,
                    NotImplemented::limit(Stage::Emit, Code::named(&code), msg),
                ),
                op::STOP_EMIT_VECTOR => (Stage::Emit, NotImplemented::new(Stage::Emit, msg)),
                _ => (Stage::Collect, NotImplemented::bug(Stage::Collect, msg)),
            };
            if let Some(span) = primary {
                err = NotImplemented {
                    layout_span: layout.filter(|l| *l != span),
                    ..err.at(span)
                };
            }
            run.stop(stage, &err);
            Some(())
        }
        _ => None,
    }
}

fn absorb_counters(run: &Run<'_>, r: &mut Reader<'_>) {
    let mut c = lock(&run.counters);
    for _ in 0..r.count() {
        c.bodies_owned.push(r.str().to_owned());
    }
    for _ in 0..r.count() {
        c.instances_owned.push(r.str().to_owned());
    }
    for _ in 0..r.count() {
        c.bodies_inlined.push(r.str().to_owned());
    }
    for _ in 0..r.count() {
        c.inlined_decoded.push(r.str().to_owned());
    }
    c.collected_bodies += r.u32() as usize;
    c.collected_again += r.u32() as usize;
    c.owned_serial_probes += r.u32() as usize;
    c.batched_inlines += r.u32() as usize;
    c.elaborated_verified += r.u32() as usize;
    c.uncached_owned += r.u32() as usize;
    c.stored_verified += r.u32() as usize;
}

fn read_span(run: &Run<'_>, r: &mut Reader<'_>) -> Option<Span> {
    match r.u8() {
        op::SPAN_NONE => None,
        op::SPAN_DECL => run.declaration_slot(r.blob()),
        op::SPAN_NODE => {
            let m = r.u32() as usize;
            let node = NodeIdx::from_raw(r.u32());
            run.node(m, node)
        }
        _ => None,
    }
}
