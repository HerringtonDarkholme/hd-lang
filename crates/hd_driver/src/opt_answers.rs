//! Thin host answer dispatcher for the `opt` and `code` stages
//! (`selfhost/src/program/`): hash-keyed immutable program/body lookups,
//! opaque cache and blob primitives, shared cross-worker byte tables, and
//! coordinator dispatch (`par_opt_batch`, `link_programs`, `set_decls`,
//! `set_entry_roots`, `blobs_paths`, `render_own`, `note_prices`).
//!
//! Every wire opcode, flag, and tag in [`back_op`] mirrors
//! `selfhost/src/program/protocol.hd` verbatim and is verified by
//! `tests/unit/back.rs` so both sides cannot drift. Any unknown request,
//! coordinator-only request from a worker, or malformed payload records a
//! stage bug and stops the run rather than silently answering empty.
//!
//! No red-green verification, recollection, summary semantics, or read-set
//! tracking lives here: hd records and verifies all read rows itself
//! (`selfhost/src/program/red_green.hd`).
//!
//! Cost: O(1) dispatch per request, zero `PathTable` interning, and batched
//! parallel `par_map` for cache fetches, cache puts, and body path-hash
//! extraction.

use std::sync::Arc;

use crate::own::{SummarySlots, init_path_hash, read_path_hashes, skip_syms_and_tys};
use crate::tir::{NONE, u32_of};
use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, HashSet, ModuleId, SliceSort as _, StableHasher, UnitId};
use hd_cache::EntryKind;

use super::{Env, LazyBody, lock};

macro_rules! back_protocol_ops {
    (
        u8 { $( $(#[$m8:meta])* $n8:ident = $v8:expr, )* }
        u32 { $( $(#[$m32:meta])* $n32:ident = $v32:expr, )* }
    ) => {
        /// Shared wire constants for the back half (`opt` + `code` stages),
        /// mirrored verbatim in `selfhost/src/program/protocol.hd`,
        /// `selfhost/src/link/host.hd`, and `selfhost/src/link/program.hd`.
        #[allow(dead_code)]
        pub mod back_op {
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
        JOB_OWN = 1, JOB_PRICE = 4, JOB_COLLECT = 5, JOB_SITES = 9,
        JOB_LAYOUTS = 12, JOB_FINGERPRINTS = 15, JOB_DEEP = 16, JOB_REACH = 18,
        JOB_COORDINATOR_BUILD = 22,

        // `hd_cache::EntryKind` wire tags for back-half `cache_*` calls.
        KIND_OWNED = 0, KIND_EFFECTS = 1, KIND_COLLECTED = 2, KIND_DECLS = 3, KIND_LINK = 4,

        // `cache_get` flags bits.
        CG_COUNTED_PAR = 1, CG_DEV_SUMMARY_BLOB = 2, CG_OMIT_FACTS = 4, CG_REL_SCANS_BLOB = 8,

        // Back-half build goal tags (`JOB_COORDINATOR_BUILD`).
        GOAL_FIXTURE = 0, GOAL_PROGRAM = 1, GOAL_REPL_SINGLE = 2, GOAL_SCENARIO = 3,
        GOAL_TESTS = 4, GOAL_REPL_JOINED = 5, GOAL_ENGINE = 6,

        // Top-level status tags of a `JOB_COORDINATOR_BUILD` reply.
        BUILD_OK = 0, BUILD_REFUSED = 1, BUILD_STOP = 2,

        // Stop reason tags in `BUILD_STOP` and `Stage.stopped`.
        STOP_BUG = 1, STOP_REFUSED = 2, STOP_LIMIT = 3, STOP_UNWRITTEN = 5,
        STOP_EMIT_BUG = 6, STOP_LINK_BUG = 7, STOP_EMIT_LIMIT = 8, STOP_EMIT_VECTOR = 9,

        // Source-span resolution tags in `BUILD_REFUSED` / `BUILD_STOP`.
        SPAN_NONE = 0, SPAN_DECL = 1, SPAN_NODE = 2,

        // Link host question tags (`pkg.link.host`, trailing byte of request).
        LH_PARTS = 1, LH_GET = 2, LH_PUT = 3, LH_EMIT = 4, LH_REQUEST = 5,
        LH_KEEP = 6, LH_INNER = 7, LH_ASKED = 8, LH_MADE = 9, LH_KEEP_MADE = 10,

        // Link refusal reason tags (`pkg.link.program` / `pkg.link.units`).
        WHY_EMITTER = 0, WHY_LINKER = 1, WHY_LIMIT = 2, WHY_VECTOR = 3,
    }
    u32 {
        // Link job and emitter request versions and flags (`pkg.link.program`).
        LINK_JOB_VERSION = 4, LINK_REQUEST_VERSION = 25,
        LINK_OPEN = 1, LINK_TOOLS = 2, LINK_AUDITS = 4, LINK_INPUT = 8,
        LINK_NATIVE = 16, LINK_STORES = 32, LINK_COMPARES = 64,
    }
}

/// One word, a bit for each of `bits` in order.
pub(super) fn flags(bits: &[bool]) -> u32 {
    (bits.iter().enumerate()).fold(0, |all, (k, &on)| all | (u32::from(on) << k))
}

/// Writes whether there is a `value`, and gives it back.
pub(super) fn opt<T>(value: Option<T>, w: &mut Writer) -> Option<T> {
    w.u8(u8::from(value.is_some()));
    value
}

/// A question of a stage (`pkg.program.asker`).
#[derive(Clone, Copy)]
pub(super) struct Question<'a> {
    pub(super) kind: &'a str,
    pub(super) bytes: &'a [u8],
}

impl<'a> Question<'a> {
    /// The question that `request` is: its kind, a space and its bytes.
    pub(super) fn read(request: &'a [u8]) -> Option<Self> {
        let at = request.iter().position(|&b| b == b' ')?;
        Some(Self {
            kind: str::from_utf8(&request[..at]).ok()?,
            bytes: &request[at + 1..],
        })
    }
}

fn entry_kind(tag: u8) -> Option<EntryKind> {
    match tag {
        back_op::KIND_OWNED => Some(EntryKind::Owned),
        back_op::KIND_EFFECTS => Some(EntryKind::Effects),
        back_op::KIND_COLLECTED => Some(EntryKind::Collected),
        back_op::KIND_DECLS => Some(EntryKind::Decls),
        back_op::KIND_LINK => Some(EntryKind::Link),
        _ => None,
    }
}

fn optional_hash(v: Option<u64>) -> Hash128 {
    Hash128(v.map_or(0, |v| 1 << 64 | u128::from(v)))
}

const WORKER_KINDS: &[&str] = &[
    "deep_take",
    "deep_put",
    "blob_put",
    "blob_get",
    "blob_outline",
    "cache_get",
    "cache_put",
    "cache_count",
    "raw_facts",
    "summary_hashes",
    "effects_get",
    "effects_put",
    "copies_get",
    "copies_put",
    "copies_cycle",
    "copies_reads",
    "own_summaries",
    "note_error",
    "section",
    "docs",
    "sections",
    "body",
    "body_raw",
    "guards",
    "loan",
    "sole_caller",
    "constant",
    "sources",
    "item",
    "untyped",
    "impls",
    "plans",
    "c_owned",
    "start",
    "c_hosts",
    "c_build",
    "c_sections",
];

const COORD_KINDS: &[&str] = &[
    "par_opt_batch",
    "set_summaries",
    "set_decls",
    "set_entry_roots",
    "blobs_paths",
    "link_programs",
    "render_own",
    "note_prices",
];

fn validate_kind(kind: &str, is_coordinator: bool) -> Result<(), String> {
    if WORKER_KINDS.contains(&kind) {
        return Ok(());
    }
    if COORD_KINDS.contains(&kind) {
        return if is_coordinator {
            Ok(())
        } else {
            Err(format!(
                "a back-half worker sent coordinator-only host request `{kind}`"
            ))
        };
    }
    Err(format!(
        "the back-half stage sent an unknown host request `{kind}`"
    ))
}

/// Validates a raw back-half host request framing and opcode permission without
/// requiring a live build (`tests/unit/back.rs`).
#[cfg(feature = "testing")]
pub fn probe_back_request(request: &[u8], is_coordinator: bool) -> Result<(), String> {
    let asked = Question::read(request)
        .ok_or_else(|| "the back-half stage sent an unreadable host request".to_owned())?;
    validate_kind(asked.kind, is_coordinator)
}

impl Env<'_> {
    /// Answers a worker or linker question, recording a stage bug on any
    /// unknown, unauthorized, or malformed request.
    pub(super) fn worker_answer(&self, asked: Question<'_>) -> Vec<u8> {
        self.dispatch_or_note(asked, false)
    }

    /// Answers a coordinator question (includes `par_opt_batch`,
    /// `set_summaries`, `set_decls`, `set_entry_roots`, `blobs_paths`,
    /// `link_programs`, `render_own`, `note_prices`).
    pub(super) fn coordinator_answer(&self, asked: Question<'_>) -> Vec<u8> {
        self.dispatch_or_note(asked, true)
    }

    fn dispatch_or_note(&self, asked: Question<'_>, is_coordinator: bool) -> Vec<u8> {
        if let Err(msg) = validate_kind(asked.kind, is_coordinator) {
            self.p.note_own_error(msg);
            return Vec::new();
        }
        if let Some(reply) = self.dispatch_answer(asked) {
            reply
        } else {
            self.p.note_own_error(format!(
                "the back-half stage sent a malformed `{}` host request",
                asked.kind
            ));
            Vec::new()
        }
    }

    fn dispatch_answer(&self, asked: Question<'_>) -> Option<Vec<u8>> {
        let bytes = asked.bytes;
        match asked.kind {
            "note_error" => {
                self.p
                    .note_own_error(str::from_utf8(bytes).ok()?.to_owned());
                return Some(Vec::new());
            }
            "link_programs" => return self.link_programs(bytes),
            "cache_get" => return self.cache_get(bytes),
            "cache_put" => return self.cache_put(bytes),
            _ => {}
        }

        let mut r = Reader::new(bytes);
        let mut w = Writer::default();
        match asked.kind {
            "deep_take" => {
                let hash = r.hash();
                return (r.ok() && r.at_end())
                    .then(|| self.run.deep_take(hash).map_or_default(|b| b.to_vec()));
            }
            "deep_put" => self.run.deep_put(&mut r)?,
            "blob_put" => self.blob_put(&mut r, &mut w),
            "blob_get" => {
                for _ in 0..r.count() {
                    match self.run.blobs.get(r.u32()) {
                        Some(blob) => w.blob(&blob),
                        None => w.u32(0),
                    }
                }
            }
            "blob_outline" => {
                let blob = self.run.blobs.get(r.u32())?;
                return (r.ok() && r.at_end()).then(|| {
                    crate::tir::body::outline_bytes(&blob)
                        .unwrap_or_default()
                        .to_vec()
                });
            }
            "blobs_paths" => self.blobs_paths(&mut r, &mut w)?,
            "cache_count" => {
                let (kind, hits, misses) = (entry_kind(r.u8())?, r.u32(), r.u32());
                if !r.ok() || !r.at_end() {
                    return None;
                }
                for _ in 0..hits {
                    self.run.count_lookup(kind, true);
                }
                for _ in 0..misses {
                    self.run.count_lookup(kind, false);
                }
            }
            "raw_facts" => self.raw_facts_answer(&mut r, &mut w),
            "summary_hashes" => {
                let sums = lock(&self.p.back.summaries);
                let has = self.run.gates.optimized;
                for _ in 0..r.count() {
                    let (kind, id) = (r.u8(), r.hash());
                    w.u8(u8::from(has));
                    if has {
                        w.hash(sums.get(&id).map_or(Hash128(0), |s| s.hash(kind)));
                    }
                }
            }
            "effects_get" => {
                let map = lock(&self.p.back.effects);
                for _ in 0..r.count() {
                    if let Some(b) = opt(map.get(&r.hash()), &mut w) {
                        w.blob(b);
                    }
                }
            }
            "effects_put" => {
                let pairs: Vec<_> = (0..r.count())
                    .map(|_| (r.hash(), Arc::<[u8]>::from(r.blob())))
                    .collect();
                if !r.ok() || !r.at_end() {
                    return None;
                }
                let mut map = lock(&self.p.back.effects);
                for (id, b) in pairs {
                    map.entry(id).or_insert(b);
                }
            }
            "copies_get" => {
                if let Some((place, cycle, has_reads, payload)) =
                    opt(self.p.back.copies.get(r.hash()), &mut w)
                {
                    w.u8(u8::from(has_reads));
                    w.u32(place);
                    w.u32(cycle);
                    w.blob(payload);
                }
            }
            "copies_put" => {
                let (id, reads) = (r.hash(), r.blob());
                let cycle =
                    (r.u8() != 0).then(|| (0..r.count()).map(|_| r.u32()).collect::<Vec<_>>());
                let payload = r.blob();
                if !r.ok() || !r.at_end() {
                    return None;
                }
                w.u32(self.p.back.copies.put(id, reads, cycle.as_deref(), payload));
            }
            "copies_cycle" => {
                let cycle = r.u32();
                let ids: Vec<Hash128> = (0..r.count()).map(|_| r.hash()).collect();
                w.u32(self.p.back.copies.on_cycle(cycle, &ids));
            }
            "copies_reads" => {
                for _ in 0..r.count() {
                    w.blob(self.p.back.copies.reads_of(r.u32()).unwrap_or_default());
                }
            }
            "own_summaries" => self.own_summaries_answer(&mut r, &mut w),
            "set_summaries" => self.set_summaries(&mut r)?,
            "par_opt_batch" => {
                let jobs: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
                if !r.ok() || !r.at_end() {
                    return None;
                }
                let answers = self.par_opt_batch(&jobs);
                w.len_of(&answers);
                for ans in answers {
                    w.blob(&ans);
                }
            }
            "set_decls" => {
                let count = r.count();
                let mut map = HashMap::default();
                map.reserve(count);
                for _ in 0..count {
                    let path = r.hash();
                    map.insert(path, r.hash());
                }
                if !r.ok() || !r.at_end() {
                    return None;
                }
                let _ = self.p.decls.set(map);
            }
            "set_entry_roots" => {
                let count = r.count();
                let mut roots = HashSet::default();
                roots.reserve(count);
                for _ in 0..count {
                    roots.insert(r.hash());
                }
                if !r.ok() || !r.at_end() {
                    return None;
                }
                let _ = self.run.entry_roots.set(roots);
            }
            "render_own" => {
                let (item, sub, blob_id, view) = (
                    r.str(),
                    u16::try_from(r.u32()).unwrap_or(u16::MAX),
                    r.u32(),
                    r.str(),
                );
                if !r.ok() || !r.at_end() {
                    return None;
                }
                if let Some(blob) = self.run.blobs.get(blob_id) {
                    self.run.render_own(self.p, item, sub, &blob, view);
                }
            }
            "note_prices" => self.note_prices(&mut r)?,

            // Hash-keyed program queries (no `Tables` header, no `PathTable`).
            "section" => w.blob(self.p.items.section(r.u32())?),
            "docs" => w.blob(self.p.items.docs(r.u32())?),
            "sections" => {
                for _ in 0..r.count() {
                    w.blob(self.p.items.section(r.u32())?);
                }
            }
            "body" => self.body_answer(r.hash(), r.hash(), &mut w),
            "body_raw" => {
                let wire = self
                    .p
                    .body_entry(r.hash(), r.hash())
                    .and_then(|b| Some(b.code()?.1));
                w.blob(wire.unwrap_or_default());
            }
            "guards" => self.guards_answer(r.hash(), r.hash(), &mut w),
            "loan" => self.loan_answer(r.hash(), r.hash(), &mut w),
            "sole_caller" => {
                if let Some((_, caller_bytes)) = opt(self.unique_caller(r.hash()), &mut w) {
                    w.blob(caller_bytes);
                }
            }
            "constant" => self.constant_answer(r.hash(), r.hash(), &mut w),
            "sources" => {
                for _ in 0..r.count() {
                    self.write_source(r.hash(), r.hash(), &mut w);
                }
            }
            "item" => self.items_answer(false, &mut r, &mut w)?,
            "untyped" => self.items_answer(true, &mut r, &mut w)?,
            "impls" => self.impls_of(&mut r, &mut w),
            "plans" => {
                for _ in 0..r.count() {
                    if let Some(plan) = opt(self.run.tuple_plan(r.hash(), r.hash()), &mut w) {
                        w.blob(&plan);
                    }
                }
            }
            "c_owned" => self.c_owned_answer(&mut r, &mut w)?,

            // Empty-tables-prefixed queries from `selfhost/src/{mono,emit}/`.
            "start" | "c_hosts" | "c_build" | "c_sections" => {
                if r.u32() != 0 || r.u32() != 0 || r.u32() != 0 {
                    return None;
                }
                match asked.kind {
                    "start" => self.write_start(&mut w),
                    "c_hosts" => w.blob(self.run.host_owners()),
                    "c_build" => w.u64(self.build_id()),
                    "c_sections" => {
                        let numbers: Vec<u32> = self.p.items.listed().map(|(n, _)| n).collect();
                        w.len_of(&numbers);
                        for n in numbers {
                            w.u32(n);
                        }
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        (r.ok() && r.at_end()).then_some(w.bytes)
    }

    fn c_owned_answer(&self, r: &mut Reader<'_>, w: &mut Writer) -> Option<()> {
        let hashes = read_path_hashes(r)?;
        skip_syms_and_tys(r)?;
        let def_hash = *hashes.get(r.u32() as usize)?;
        let blob_id = lock(&self.p.back.owned_items).get(&def_hash).copied();
        w.u32(0);
        if let Some(id) = blob_id
            && let Some(blob) = self.run.blobs.get(id)
            && let Some(outline) = crate::tir::body::outline_bytes(&blob)
        {
            w.blob(outline);
        } else {
            w.u32(0);
        }
        Some(())
    }

    /// What the build says once (`pkg.mono.asked.read_start`).
    fn write_start(&self, w: &mut Writer) {
        let run = self.run;
        // Leading empty tables header expected by `pkg.mono.asked.read_start`.
        w.u32(0);
        w.u32(0);
        w.u32(0);
        w.u8(u8::from(run.checked()));
        w.u8(u8::from(run.report()));
        w.len_of(&run.table.roots);
        for (root, package) in run.table.roots.iter().zip(&run.table.packages) {
            w.str(root);
            w.str(&hd_project::package_ident(package));
        }
        w.u8(u8::from(run.single_file));
    }

    fn passes_loan(&self, b: &LazyBody, id: Hash128) -> bool {
        (b.wire.as_ref())
            .and_then(|(m, ..)| self.run.body_facts(*m))
            .is_none_or(|facts| facts.guards.contains(&id))
    }

    fn forwards(&self, body: &LazyBody, id: Hash128) -> Option<u32> {
        self.run
            .body_facts(body.wire.as_ref()?.0)?
            .returned
            .get(&id)
            .copied()
    }

    fn unique_caller(&self, id: Hash128) -> Option<(Hash128, &[u8])> {
        let m = self.p.bodies.all.get(&id)?.wire.as_ref()?.0;
        if usize::from(self.run.table.modules[m].package) + 1 == self.run.table.packages.len() {
            return None;
        }
        let (hash, bytes) = self.run.body_facts(m)?.callers.get(&id)?;
        Some((*hash, bytes))
    }

    fn body_answer(&self, def_hash: Hash128, mod_hash: Hash128, w: &mut Writer) {
        let run = self.run;
        let lazy = self.p.body_entry(def_hash, mod_hash);
        let record = !run.is_std_mod_hash(mod_hash) && lazy.is_some();
        let code = lazy.and_then(|b| Some((b, b.code()?)));
        w.u8(u8::from(code.is_some()) | (u8::from(record) << 1));
        let Some((b, (m, bytes))) = code else {
            return;
        };
        run.count_read(b);
        w.hash(
            b.tir_hash()
                .unwrap_or_else(|| crate::tir::body::tir_hash(bytes)),
        );
        w.u8(u8::from(run.foreign(m))
            | u8::from(run.checked()) << 1
            | u8::from(b.step.is_some()) << 2);
        if let Some(step) = &b.step {
            w.str(&step.module);
            w.u32(step.start);
            w.u32(step.insts.start);
            w.u32(step.insts.end);
        }
        w.blob(bytes);
    }

    fn guards_answer(&self, def_hash: Hash128, mod_hash: Hash128, w: &mut Writer) {
        let Some(body) = self.p.body_entry(def_hash, mod_hash) else {
            w.u8(1);
            return;
        };
        let passes = self.passes_loan(body, def_hash);
        w.u8(u8::from(passes) | (u8::from(!self.run.is_std_mod_hash(mod_hash)) << 1));
    }

    fn loan_answer(&self, def_hash: Hash128, mod_hash: Hash128, w: &mut Writer) {
        let Some(body) = self.p.body_entry(def_hash, mod_hash) else {
            w.u8(0);
            w.u32(NONE);
            return;
        };
        w.u8(u8::from(!self.run.is_std_mod_hash(mod_hash)));
        w.u32(self.forwards(body, def_hash).unwrap_or(NONE));
    }

    fn constant_answer(&self, def_hash: Hash128, mod_hash: Hash128, w: &mut Writer) {
        let run = self.run;
        let Some(m) = run
            .module_by_hash
            .get(&mod_hash)
            .copied()
            .map(ModuleId::idx)
        else {
            w.u8(0);
            return;
        };
        let Some((constants, digest)) = run.body_facts(m).map(|f| &f.constants) else {
            w.u8(0);
            return;
        };
        let non_std_mod = usize::from(run.table.modules[m].package) + 1 != run.table.packages.len();
        let is_const = constants.contains(&def_hash);
        let init_body = (is_const && non_std_mod)
            .then(|| self.p.body_entry(init_path_hash(mod_hash), mod_hash))
            .flatten();
        w.u8(u8::from(non_std_mod)
            | (u8::from(is_const) << 1)
            | (u8::from(init_body.is_some()) << 2));
        if non_std_mod {
            w.hash(*digest);
        }
        if let Some(body) = init_body {
            w.hash(body.tir_hash().unwrap_or_default());
        }
    }

    fn items_answer(&self, untyped: bool, r: &mut Reader<'_>, w: &mut Writer) -> Option<()> {
        for _ in 0..r.count() {
            let (def_hash, mod_hash) = (r.hash(), r.hash());
            let body = self.p.body_entry(def_hash, mod_hash);
            if untyped {
                let code = body.and_then(|b| Some((b, b.code()?.1)));
                let record = code.is_some() && !self.run.is_std_mod_hash(mod_hash);
                let bits = [
                    false,
                    false,
                    self.init_suspends(def_hash, mod_hash),
                    code.is_some(),
                    false,
                    false,
                    false,
                    record,
                ];
                w.u8(u8::try_from(flags(&bits)).ok()?);
                if let Some((body, bytes)) = code {
                    self.run.count_read(body);
                    w.blob(bytes);
                }
            } else {
                let section = self.p.items.module_section(mod_hash);
                let fetched = body.and_then(|b| b.wire.as_ref()).is_some_and(|(m, ..)| {
                    self.run.fetched[usize::from(self.run.table.modules[*m].package)]
                });
                let bits = [
                    section.is_some(),
                    body.is_some_and(LazyBody::present),
                    false,
                    false,
                    self.run.scenario_hold_hash == Some(def_hash),
                    self.entry_root(def_hash),
                    fetched,
                ];
                w.u8(u8::try_from(flags(&bits)).ok()?);
                if let Some(number) = section {
                    w.u32(number);
                }
            }
        }
        Some(())
    }

    fn impls_of(&self, r: &mut Reader<'_>, w: &mut Writer) {
        let count = r.count();
        let mut units: Vec<UnitId> = (0..count)
            .filter_map(|_| {
                let m = self.run.module_by_hash.get(&r.hash())?;
                Some(self.run.table.modules[m.idx()].unit)
            })
            .collect();
        let table = &self.run.table;
        let sections = |id: UnitId| self.p.items.sections_of(id, &table.units[id.idx()].modules);
        if count == 0 {
            units.extend((table.units.iter()).map(|u| u.id).filter(|&id| {
                sections(id)
                    .into_iter()
                    .any(|n| self.p.items.reaches_out(n))
            }));
        }
        units.sort_stable_by_key(|u| u.idx());
        units.dedup();
        w.len_of(&units);
        for id in units {
            w.u32(u32_of(id.idx()));
            let modules = &table.units[id.idx()].modules;
            w.len_of(modules);
            for module in modules {
                w.str(&table.modules[module.idx()].path);
            }
            let secs = sections(id);
            w.len_of(&secs);
            for s in secs {
                w.u32(s);
            }
        }
    }

    /// Where item `(def_hash, mod_hash)`'s checked body is from
    /// (`pkg.program.stored.read_source_entry`).
    fn write_source(&self, def_hash: Hash128, mod_hash: Hash128, w: &mut Writer) {
        let run = self.run;
        let entry = self.entry_root(def_hash);
        let source = self
            .p
            .body_entry(def_hash, mod_hash)
            .and_then(|b| Some((b.wire.as_ref()?, b.tir_hash()?)));
        let Some(((module, entry_bytes, at), hash)) = source else {
            w.u8(u8::from(entry) << 2);
            return;
        };
        let package = usize::from(run.table.modules[*module].package);
        let views = !run.host.render_tir.is_empty();
        let std = package + 1 == run.table.packages.len();
        let bits = [true, std, entry, run.fetched[package], views];
        w.u8(u8::try_from(flags(&bits)).unwrap_or_default());
        w.hash(hash);
        if views {
            let mut shown = StableHasher::new("shown-body");
            shown.bytes(entry_bytes.get(at.clone()).unwrap_or_default());
            w.hash(shown.finish());
        }
    }

    fn blob_put(&self, r: &mut Reader<'_>, w: &mut Writer) {
        for _ in 0..r.count() {
            let wire = r.blob();
            if let Some((kind, len)) = opt(crate::tir::body::outline(wire), w) {
                w.u32(self.run.blobs.put_made(wire.into()));
                w.hash(crate::tir::body::tir_hash(wire));
                w.u8(kind as u8);
                w.u32(u32_of(len));
            }
        }
    }

    fn blobs_paths(&self, r: &mut Reader<'_>, w: &mut Writer) -> Option<()> {
        let ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        if !r.ok() || !r.at_end() {
            return None;
        }
        let found: Vec<Vec<Hash128>> = crate::sched::par_map(&ids, |&id| {
            self.run
                .blobs
                .get(id)
                .and_then(|b| crate::tir::body::path_hashes(&b))
                .unwrap_or_default()
        });
        for paths in found {
            w.len_of(&paths);
            for p in paths {
                w.hash(p);
            }
        }
        Some(())
    }

    fn cache_get(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let (kind_tag, cg_flags) = (r.u8(), r.u8());
        let counted_par = cg_flags & back_op::CG_COUNTED_PAR != 0;
        let dev_summary_blob = cg_flags & back_op::CG_DEV_SUMMARY_BLOB != 0;
        let omit_facts = cg_flags & back_op::CG_OMIT_FACTS != 0;
        let rel_scans_blob = cg_flags & back_op::CG_REL_SCANS_BLOB != 0;
        let kind = entry_kind(kind_tag)?;
        let keys: Vec<Hash128> = (0..r.count()).map(|_| r.hash()).collect();
        if !r.ok() || !r.at_end() {
            return None;
        }
        let fetch_one = |&key: &Hash128| {
            if counted_par || kind == EntryKind::Collected {
                self.run.lookup(kind, key)
            } else {
                self.run.fetch(kind, key)
            }
        };
        let found: Vec<_> = if counted_par && keys.len() > 1 {
            crate::sched::par_map(&keys, fetch_one)
        } else {
            keys.iter().map(fetch_one).collect()
        };
        let mut w = Writer::default();
        for sections in found {
            match kind_tag {
                back_op::KIND_OWNED => {
                    let Some(sections) = sections.filter(|s| s.len() >= 2) else {
                        w.u8(0);
                        continue;
                    };
                    let Some(bodies) = sections[2..]
                        .iter()
                        .map(|sec| {
                            let (bkind, inst_len) = crate::tir::body::outline(sec)?;
                            Some((
                                self.run.blobs.put_stored(sec.clone()),
                                crate::tir::body::tir_hash(sec),
                                bkind as u8,
                                u32_of(inst_len),
                                self.run.has_deep_wire(sec),
                            ))
                        })
                        .collect::<Option<Vec<_>>>()
                    else {
                        w.u8(0);
                        continue;
                    };
                    if dev_summary_blob {
                        // Dev entry `told` is `[facts_blob][summary_blob]`; keep
                        // `summary_blob` in Rust's `Blobs` arena so scans bytes
                        // never cross Worker Wasm or `par_opt_batch`.
                        let mut tr = Reader::new(&sections[0]);
                        let (facts, summary) = (tr.blob(), tr.blob());
                        if !tr.ok() || !tr.at_end() {
                            w.u8(0);
                            continue;
                        }
                        let has_copy = summary
                            .get(..4)
                            .is_some_and(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != 0);
                        w.u8(1);
                        w.blob(if omit_facts { &[] } else { facts });
                        w.u32(self.run.blobs.put_made(summary.into()));
                        w.u8(u8::from(has_copy));
                        w.blob(&sections[1]);
                    } else if rel_scans_blob {
                        // Release component `told` is a sequence of encoded
                        // `Summary` blobs (`[excl, fields, lent, view, takes,
                        // scans]`). Keep `scans` in Rust's `Blobs` arena so
                        // `own_round` never copies scans bytes into Coordinator.
                        let Some(compact) = self.compact_rel_told(&sections[0]) else {
                            w.u8(0);
                            continue;
                        };
                        w.u8(1);
                        w.blob(&compact);
                        w.blob(&sections[1]);
                    } else {
                        w.u8(1);
                        w.blob(&sections[0]);
                        w.blob(&sections[1]);
                    }
                    w.len_of(&bodies);
                    for (blob_id, th, bkind, inst_len, deep_ok) in bodies {
                        w.u32(blob_id);
                        w.hash(th);
                        w.u8(bkind);
                        w.u32(inst_len);
                        w.u8(u8::from(deep_ok));
                    }
                }
                back_op::KIND_EFFECTS | back_op::KIND_DECLS => {
                    let want = if kind_tag == back_op::KIND_DECLS {
                        1
                    } else {
                        3
                    };
                    if let Some(sections) = opt(sections.filter(|s| s.len() == want), &mut w) {
                        for sec in sections {
                            w.blob(&sec);
                        }
                    }
                }
                back_op::KIND_COLLECTED => {
                    let Some(sections) = opt(sections.filter(|s| s.len() == 3), &mut w) else {
                        continue;
                    };
                    // Keep `result` and full `steps` in Rust's `Blobs` arena:
                    // send only the first 4 KiB of `steps` inline so an edit
                    // that misses on step 0 never copies megabytes of `steps`.
                    let steps = &sections[1];
                    let head_len = steps.len().min(4096);
                    let steps_blob = if head_len < steps.len() {
                        self.run.blobs.put_stored(steps.clone())
                    } else {
                        NONE
                    };
                    w.blob(if dev_summary_blob { &[] } else { &sections[0] });
                    w.blob(&steps[..head_len]);
                    w.u32(u32_of(steps.len()));
                    w.u32(steps_blob);
                    w.u32(self.run.blobs.put_stored(sections[2].clone()));
                }
                _ => w.u8(0),
            }
        }
        Some(w.bytes)
    }

    fn compact_rel_told(&self, told: &[u8]) -> Option<Vec<u8>> {
        let mut tr = Reader::new(told);
        let mut compact = Writer::default();
        while tr.ok() && !tr.at_end() {
            let mut sr = Reader::new(tr.blob());
            let parts = [sr.blob(), sr.blob(), sr.blob(), sr.blob(), sr.blob()];
            let scans = sr.blob();
            if !sr.ok() || !sr.at_end() {
                return None;
            }
            let scans_id = if scans.is_empty() {
                NONE
            } else {
                self.run.blobs.put_made(scans.into())
            };
            let start = compact.bytes.len();
            compact.u32(0);
            for p in parts {
                compact.blob(p);
            }
            compact.u32(scans_id);
            let len = u32_of(compact.bytes.len() - start - 4);
            compact.bytes[start..start + 4].copy_from_slice(&len.to_le_bytes());
        }
        tr.ok().then_some(compact.bytes)
    }

    fn cache_put(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let kind_tag = r.u8();
        let kind = entry_kind(kind_tag)?;
        let count = r.count();
        match kind_tag {
            back_op::KIND_OWNED => {
                let entries: Vec<_> = (0..count)
                    .map(|_| {
                        (
                            r.hash(),
                            r.blob(),
                            r.blob(),
                            (0..r.count()).map(|_| r.u32()).collect::<Vec<_>>(),
                        )
                    })
                    .collect();
                if !r.ok() || !r.at_end() {
                    return None;
                }
                let put_one = |(key, told, reads, blob_ids): &(Hash128, &[u8], &[u8], Vec<u32>)| {
                    let Some(held): Option<Vec<_>> =
                        blob_ids.iter().map(|&id| self.run.blobs.get(id)).collect()
                    else {
                        return;
                    };
                    let mut secs: Vec<&[u8]> = Vec::with_capacity(2 + held.len());
                    secs.extend([*told, *reads]);
                    secs.extend(held.iter().map(|b| &**b));
                    self.run.put(EntryKind::Owned, *key, &secs);
                };
                if entries.len() > 1 {
                    crate::sched::par_map(&entries, put_one);
                } else {
                    for e in &entries {
                        put_one(e);
                    }
                }
                Some(Vec::new())
            }
            back_op::KIND_EFFECTS | back_op::KIND_COLLECTED | back_op::KIND_DECLS => {
                let entries: Vec<_> = (0..count)
                    .map(|_| {
                        (
                            r.hash(),
                            (0..r.count()).map(|_| r.blob()).collect::<Vec<_>>(),
                        )
                    })
                    .collect();
                if !r.ok() || !r.at_end() {
                    return None;
                }
                let mut out = Writer::default();
                for (key, secs) in &entries {
                    self.run.put(kind, *key, secs);
                    if kind_tag == back_op::KIND_COLLECTED && secs.len() == 3 {
                        out.u32(self.run.blobs.put_made(secs[2].into()));
                    }
                }
                Some(out.bytes)
            }
            _ => None,
        }
    }

    fn raw_facts_answer(&self, r: &mut Reader<'_>, w: &mut Writer) {
        for _ in 0..r.count() {
            let (kind, id) = (r.u8(), r.hash());
            let found = match kind {
                // R_RETURN_LOAN
                4 => self
                    .p
                    .bodies
                    .all
                    .get(&id)
                    .map(|b| optional_hash(self.forwards(b, id).map(u64::from))),
                // R_BODY
                5 => self.p.bodies.all.get(&id).and_then(LazyBody::tir_hash),
                // R_CONSTANTS
                6 => self
                    .p
                    .bodies
                    .all
                    .get(&id)
                    .and_then(|b| b.wire.as_ref())
                    .and_then(|(m, ..)| self.run.body_facts(*m))
                    .map(|f| f.constants.1),
                // R_CALLER
                7 => Some(self.unique_caller(id).map_or_default(|(h, _)| h)),
                // R_DECL
                8 => self.p.decls.get().and_then(|d| d.get(&id).copied()),
                // R_BODY_DECLS
                9 => {
                    match self.p.bodies.all.get(&id).filter(|b| b.wire.is_some()) {
                        None => w.u8(0),
                        Some(lazy) => match crate::Run::body_decls(self.p, lazy) {
                            Some(h) => {
                                w.u8(1);
                                w.hash(h);
                            }
                            None => w.u8(2),
                        },
                    }
                    continue;
                }
                // R_LOAN_GUARD
                10 => self
                    .p
                    .bodies
                    .all
                    .get(&id)
                    .map(|b| optional_hash(Some(u64::from(self.passes_loan(b, id))))),
                _ => None,
            };
            if let Some(h) = opt(found, w) {
                w.hash(h);
            }
        }
    }

    fn own_summaries_answer(&self, r: &mut Reader<'_>, w: &mut Writer) {
        let sums = lock(&self.p.back.summaries);
        for _ in 0..r.count() {
            let (id, has_body, suspends) = (r.hash(), r.u8() != 0, r.u8() != 0);
            let slot = sums.get(&id);
            let settled = !has_body || slot.is_some_and(|s| s.settled);
            w.u8(u8::from(settled));
            if let Some(mem) = opt(
                slot.and_then(|s| (!suspends).then_some(s.memory.as_deref())?),
                w,
            ) {
                w.blob(mem);
            }
            if settled {
                if let Some(rest) = slot.and_then(|s| s.rest.as_ref()) {
                    for part in rest {
                        w.u8(1);
                        w.blob(part);
                    }
                } else {
                    w.bytes.extend([0, 0, 0]);
                }
            }
        }
    }

    fn set_summaries(&self, r: &mut Reader<'_>) -> Option<()> {
        let updates: Vec<_> = (0..r.count())
            .map(|_| {
                let (id, settled) = (r.hash(), r.u8() != 0);
                let memory = (r.u8() != 0).then(|| Arc::<[u8]>::from(r.blob()));
                let rest = (r.u8() != 0).then(|| {
                    [
                        Arc::<[u8]>::from(r.blob()),
                        Arc::<[u8]>::from(r.blob()),
                        Arc::<[u8]>::from(r.blob()),
                    ]
                });
                (
                    id,
                    SummarySlots {
                        settled,
                        memory,
                        rest,
                    },
                )
            })
            .collect();
        if !r.ok() || !r.at_end() {
            return None;
        }
        lock(&self.p.back.summaries).extend(updates);
        Some(())
    }

    fn note_prices(&self, r: &mut Reader<'_>) -> Option<()> {
        let count = r.count();
        #[cfg(feature = "testing")]
        let mut prices = Vec::with_capacity(count);
        for _ in 0..count {
            let (name, cost) = (r.str(), r.u64());
            #[cfg(feature = "testing")]
            prices.push(super::own::test_hooks::Price {
                name: name.to_owned(),
                price: usize::try_from(cost).unwrap_or(usize::MAX),
            });
            #[cfg(not(feature = "testing"))]
            let _ = (name, cost);
        }
        if !r.ok() || !r.at_end() {
            return None;
        }
        #[cfg(feature = "testing")]
        super::own::test_hooks::record_prices(self.run, prices);
        Some(())
    }
}
