//! Thin Rust host support for the back half (`selfhost/src/program/`):
//! - opaque cross-worker byte tables (effects, settled summaries, shared
//!   inliner copies, declaration deep hashes, and deep type rows),
//! - zero-copy wire path-hash / type-hash readers (no Rust `PathTable`),
//! - owned body arena (`kept::Blobs`),
//! - settings fingerprint, body-declaration digest, and test hooks.
//!
//! All bottom-up walks, red-green cache verification, recollection,
//! declaration fingerprinting, fixture discovery, link packaging, and
//! component ownership orchestration live in `selfhost/src/program/`.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use crate::tir::{NONE, u32_of};
use hd_base::append::AppendVec;
use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, HashSet, SliceSort as _, StableHasher};
use hd_cache::EntryKind;

use super::{Env, LazyBody, ProgramTables, Run, lock};

pub(super) mod kept;
#[cfg(feature = "testing")]
pub(crate) mod test_hooks;

/// The tag of a type that a stage names by the hash of its row (`TAG_HASHED`).
const HASHED_TYPE_TAG: u8 = 29;

/// The stable hash of segment `seg` of `kind` under `parent` (`Hash128(0)` for
/// a package root), matching `Paths.under` in `selfhost/src/types/intern.hd`.
#[must_use]
pub(crate) fn child_path_hash(parent: Hash128, kind: u8, seg: &str) -> Hash128 {
    let mut h = StableHasher::new("path");
    h.hash(parent);
    h.u8(kind);
    h.str(seg);
    h.finish()
}

/// The stable path hash of dotted module path `pkg.mod.sub`.
#[must_use]
pub(crate) fn module_path_hash(module: &str) -> Hash128 {
    let mut segs = module.split('.');
    let mut h = child_path_hash(Hash128(0), 0, segs.next().unwrap_or(""));
    for seg in segs {
        h = child_path_hash(h, 1, seg);
    }
    h
}

/// The stable path hash of item `name` inside module `module_hash`.
#[must_use]
pub(crate) fn item_path_hash(module_hash: Hash128, name: &str) -> Hash128 {
    child_path_hash(module_hash, 2, name)
}

/// The stable path hash of module `module_hash`'s top-level initializer.
#[must_use]
pub(crate) fn init_path_hash(module_hash: Hash128) -> Hash128 {
    child_path_hash(item_path_hash(module_hash, "init"), 6, "init")
}

/// The stable hashes of the paths of the wire tables `r` starts at, reading
/// nothing past them and interning nothing. `None` when a row is malformed.
pub(crate) fn read_path_hashes(r: &mut Reader<'_>) -> Option<Vec<Hash128>> {
    let count = r.count();
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let parent = r.u32();
        let kind = r.u8();
        if kind >= 8 {
            return None;
        }
        let seg = r.str();
        let parent = if parent == NONE {
            Hash128(0)
        } else {
            *out.get(parent as usize)?
        };
        out.push(child_path_hash(parent, kind, seg));
    }
    r.ok().then_some(out)
}

/// For each path row in the wire tables `r` starts at, the stable path hash of
/// its declaring module (itself for a package or module node, else its parent's
/// declaring module). `None` when malformed.
#[cfg(all(feature = "fixtures", feature = "testing"))]
pub(crate) fn read_path_module_hashes(r: &mut Reader<'_>) -> Option<Vec<Hash128>> {
    let count = r.count();
    let mut hashes = Vec::with_capacity(count);
    let mut mods = Vec::with_capacity(count);
    for _ in 0..count {
        let parent = r.u32();
        let kind = r.u8();
        if kind >= 8 {
            return None;
        }
        let seg = r.str();
        let (parent_hash, parent_mod) = if parent == NONE {
            (Hash128(0), Hash128(0))
        } else {
            let idx = parent as usize;
            (*hashes.get(idx)?, *mods.get(idx)?)
        };
        let h = child_path_hash(parent_hash, kind, seg);
        let m = if kind <= 1 { h } else { parent_mod };
        hashes.push(h);
        mods.push(m);
    }
    r.ok().then_some(mods)
}

/// Skips the symbols and types sections of a wire `Tables` header.
pub(crate) fn skip_syms_and_tys(r: &mut Reader<'_>) -> Option<()> {
    for _ in 0..r.count() {
        r.blob();
    }
    for _ in 0..r.count() {
        r.u8();
        let words = r.count();
        r.skip(words.checked_mul(4)?);
    }
    r.ok().then_some(())
}

/// The hashes that the wire tables `r` starts at name deep types by, interning
/// nothing; `None` when malformed or cut short.
pub(crate) fn type_hashes(r: &mut Reader<'_>) -> Option<Vec<Hash128>> {
    for _ in 0..r.count() {
        r.u32();
        r.u8();
        r.blob();
    }
    for _ in 0..r.count() {
        r.blob();
    }
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let tag = r.u8();
        let n = r.count();
        if tag == HASHED_TYPE_TAG && n == 4 {
            out.push(r.hash());
        } else {
            r.skip(n.checked_mul(4)?);
        }
    }
    r.ok().then_some(out)
}

thread_local! {
    /// What a checked count report names the program being built by: a
    /// test harness sets it before each build ([`copy_report_label`]).
    static COPY_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Names the builds this thread runs next in a checked count report: a
/// conformance case's path.
pub fn copy_report_label(label: &str) {
    COPY_LABEL.with(|l| label.clone_into(&mut l.borrow_mut()));
}

/// The harness's source label also resolves a virtual `main.hd` in a
/// checked count report; it never participates in ownership decisions.
#[cfg(feature = "checked-report")]
pub(super) fn count_report_label() -> String {
    COPY_LABEL.with(|l| l.borrow().clone())
}

/// Summary sections published by the coordinator for `OWN` workers and `Link`.
#[derive(Clone, Default)]
pub(super) struct SummarySlots {
    pub(super) settled: bool,
    pub(super) memory: Option<Arc<[u8]>>,
    /// `[exclusive, fields, lent]` once settled.
    pub(super) rest: Option<[Arc<[u8]>; 3]>,
}

impl SummarySlots {
    /// Digest of summary section `kind` (`0=Memory, 1=Fields, 2=Exclusive, 3=Lent`).
    pub(super) fn hash(&self, kind: u8) -> Hash128 {
        let bytes = match kind {
            0 => self.memory.as_deref(),
            1 => self.rest.as_ref().map(|r| &*r[1]),
            2 => self.rest.as_ref().map(|r| &*r[0]),
            3 => self.rest.as_ref().map(|r| &*r[2]),
            _ => None,
        };
        match bytes {
            None => Hash128(0),
            Some(bytes) => {
                let mut h = StableHasher::new("summary-section");
                h.bytes(bytes);
                h.finish()
            }
        }
    }
}

/// Opaque cross-worker shared inliner copies (`selfhost/src/program/copies.hd`).
/// Rust never parses the payload or read bytes; it stores them by instance
/// `Hash128` and hands out `place: u32` handles for `R_SHARED` rows.
/// Mirrors `copies.rs` (`AppendVec` + `made: Mutex<HashMap<Hash128, Given>>`):
/// non-recursive copies have `cycle = NONE`, and recursive cycles are only
/// published once the whole cycle has writable payloads.
struct CopyEntry {
    id: Hash128,
    payload: Box<[u8]>,
    reads: Box<[u8]>,
}

#[derive(Clone, Copy)]
struct GivenCopy {
    place: u32,
    cycle: u32,
}

pub(super) struct OpaqueCopies {
    pub(super) shared: bool,
    told: AppendVec<CopyEntry>,
    made: Mutex<HashMap<Hash128, GivenCopy>>,
}

impl OpaqueCopies {
    pub(super) fn new(threads: usize) -> Self {
        Self {
            shared: threads > 1,
            told: AppendVec::new(),
            made: Mutex::default(),
        }
    }

    pub(super) fn get(&self, id: Hash128) -> Option<(u32, u32, bool, &[u8])> {
        let GivenCopy { place, cycle } = lock(&self.made).get(&id).copied()?;
        let entry = self.told.get(place)?;
        Some((place, cycle, !entry.reads.is_empty(), &entry.payload))
    }

    pub(super) fn put(
        &self,
        id: Hash128,
        reads: &[u8],
        cycle_members: Option<&[u32]>,
        payload: &[u8],
    ) -> u32 {
        let place = self.told.push(CopyEntry {
            id,
            payload: payload.into(),
            reads: reads.into(),
        });
        if let Some(members) = cycle_members {
            let cycle = if members.is_empty() { NONE } else { place };
            let mut whole = Vec::with_capacity(members.len() + 1);
            whole.extend_from_slice(members);
            whole.push(place);
            let all: Option<Vec<&CopyEntry>> = whole.iter().map(|&p| self.told.get(p)).collect();
            if let Some(all) = all
                && all.iter().all(|c| !c.payload.is_empty())
            {
                let mut made = lock(&self.made);
                for (entry, p) in all.into_iter().zip(whole) {
                    made.entry(entry.id)
                        .or_insert(GivenCopy { place: p, cycle });
                }
            }
        }
        place
    }

    pub(super) fn on_cycle(&self, cycle: u32, ids: &[Hash128]) -> u32 {
        let made = lock(&self.made);
        ids.iter()
            .position(|id| made.get(id).is_some_and(|g| g.cycle == cycle))
            .map_or(NONE, u32_of)
    }

    pub(super) fn reads_of(&self, place: u32) -> Option<&[u8]> {
        Some(&self.told.get(place)?.reads)
    }
}

/// Thin cross-worker shared byte tables for the back half of one program.
pub(super) struct SharedBackHalf {
    pub(super) effects: Mutex<HashMap<Hash128, Arc<[u8]>>>,
    pub(super) summaries: Mutex<HashMap<Hash128, SummarySlots>>,
    pub(super) copies: OpaqueCopies,
    /// Non-generic owned item `BlobId`s keyed by item path hash, for `c_owned`.
    pub(super) owned_items: Mutex<HashMap<Hash128, u32>>,
}

impl SharedBackHalf {
    pub(super) fn new(threads: usize) -> Self {
        Self {
            effects: Mutex::default(),
            summaries: Mutex::default(),
            copies: OpaqueCopies::new(threads),
            owned_items: Mutex::default(),
        }
    }
}

impl Env<'_> {
    /// Whether `item_hash` is a root of the entry that only the entry calls:
    /// `main`, or a test case.
    pub(super) fn entry_root(&self, item_hash: Hash128) -> bool {
        self.run
            .entry_roots
            .get()
            .is_some_and(|roots| roots.contains(&item_hash))
    }
}

impl Run<'_> {
    /// Runs `f` with the passes' view of the program.
    pub(super) fn with_env<T>(&self, p: &ProgramTables, f: impl FnOnce(&Env<'_>) -> T) -> T {
        f(&Env { run: self, p })
    }

    /// What every package body's, instance's and unit's key holds besides the
    /// unit itself: the toolchain, the passes, the root package's key and
    /// settings, and the function that a scenario holds, whose body no caller
    /// copies there and any may in the ordinary program.
    pub(super) fn hash_run_settings(&self, k: &mut StableHasher) {
        k.hash(self.toolchain);
        k.hash(self.gates.steps);
        k.hash(self.decided.package);
        k.hash(self.decided.settings);
        if let Some(held) = self.scenario_hold_hash {
            k.str("held");
            k.hash(held);
        }
    }

    /// The digest of the declarations checked body `lazy`'s stored tables
    /// name, each by its deep hash (`p.decls`), once per run.
    pub(super) fn body_decls(p: &ProgramTables, lazy: &LazyBody) -> Option<Hash128> {
        *lazy.decls.get_or_init(|| {
            let (_, entry, at) = lazy.wire.as_ref()?;
            let mut paths = crate::tir::body::path_hashes(entry.get(at.clone())?)?;
            paths.sort_stable_by_key(|h| h.0);
            paths.dedup();
            let decls = p.decls.get();
            let rows: Vec<(Hash128, Hash128)> = paths
                .into_iter()
                .filter_map(|path| Some((path, *decls?.get(&path)?)))
                .collect();
            let mut k = StableHasher::new("body-declarations-v1");
            k.len(rows.len());
            for (path, deep) in rows {
                k.hash(path);
                k.hash(deep);
            }
            Some(k.finish())
        })
    }

    /// Stores deep type rows from a stage message into RAM and `EntryKind::Deep`.
    pub(super) fn deep_put(&self, r: &mut Reader<'_>) -> Option<()> {
        let mut fresh = Vec::new();
        for _ in 0..r.count() {
            let hash = r.hash();
            let row = r.blob();
            if hd_base::hash128(row) != hash {
                return None;
            }
            let row: Arc<[u8]> = row.into();
            if lock(&self.deep).insert(hash, Arc::clone(&row)).is_none() {
                fresh.push((hash, row));
            }
        }
        if !r.ok() {
            return None;
        }
        for (hash, row) in fresh {
            self.put(EntryKind::Deep, hash, &[&row]);
        }
        Some(())
    }

    /// Looks up deep type row `hash` in RAM or `EntryKind::Deep`.
    pub(super) fn deep_take(&self, hash: Hash128) -> Option<Arc<[u8]>> {
        if let Some(row) = lock(&self.deep).get(&hash).cloned() {
            return Some(row);
        }
        let sec = self.fetch(EntryKind::Deep, hash)?.into_iter().next()?;
        let row: Arc<[u8]> = Arc::from(&*sec);
        if hd_base::hash128(&row) != hash {
            return None;
        }
        lock(&self.deep).insert(hash, Arc::clone(&row));
        Some(row)
    }

    /// Whether every deep type row referenced by wire body `wire` (and
    /// transitively by those rows) is available in RAM or `EntryKind::Deep`.
    /// Cost: iterative worklist visiting each distinct deep hash at most once.
    pub(super) fn has_deep_wire(&self, wire: &[u8]) -> bool {
        let Some(tables) = wire.get(8..) else {
            return false;
        };
        let Some(mut stack) = type_hashes(&mut Reader::new(tables)) else {
            return false;
        };
        let mut seen = HashSet::default();
        while let Some(hash) = stack.pop() {
            if !seen.insert(hash) {
                continue;
            }
            let Some(row) = self.deep_take(hash) else {
                return false;
            };
            let Some(nested) = type_hashes(&mut Reader::new(&row)) else {
                return false;
            };
            stack.extend(nested);
        }
        true
    }
}

impl ProgramTables {
    /// Notes an ownership/cache/host-protocol error for the back half to fail with.
    pub(super) fn note_own_error(&self, text: String) {
        lock(&self.bodies.own_error).get_or_insert(text);
    }
}

#[cfg(test)]
mod room_bytes_tests {
    /// The range proofs bound a list's length by `ROOM_BYTES` of
    /// `selfhost/src/layout/facts.hd`; std's `room_bytes`, which `room`
    /// compares with, is what enforces it.
    #[test]
    fn room_bytes_match_std() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/memory.hd");
        let text = std::fs::read_to_string(path).expect("std's memory module");
        let limit = text.find("pub fn room_bytes(").expect("its limit");
        let limits: Vec<u64> = (text[limit..].lines().skip(1).take(1))
            .filter_map(|l| l.trim().strip_prefix("0x"))
            .map(|hex| u64::from_str_radix(hex, 16).expect("a hexadecimal byte limit"))
            .collect();
        let proofs = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../selfhost/src/layout/facts.hd"
        );
        let proofs = std::fs::read_to_string(proofs).expect("the proofs' limit");
        let bound = proofs
            .split_once("pub let ROOM_BYTES: u64 = 0x")
            .and_then(|(_, rest)| rest.lines().next())
            .map(|hex| hex.replace('_', ""));
        let bound = bound.and_then(|hex| u64::from_str_radix(&hex, 16).ok());
        assert_eq!(limits, Vec::from_iter(bound), "std's room limit");
        let start = text.find("pub fn room(").expect("std.rt.memory has `room`");
        let tests: Vec<&str> = text[start..]
            .lines()
            .skip(1)
            .take_while(|l| l.is_empty() || l.starts_with(' '))
            .filter_map(|l| l.trim().strip_prefix("if bytes > "))
            .collect();
        assert_eq!(
            tests,
            ["room_bytes():"],
            "`room` must refuse more than room_bytes() bytes, in one test"
        );
    }

    /// The allocator's owner table has an entry for each page a shared heap
    /// may have, so `owner_entry` needs no bound check.
    #[test]
    fn shared_pages_match_the_declared_heap() {
        use hd_base::WasmTarget;
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/alloc.hd");
        let text = std::fs::read_to_string(path).expect("std's allocator");
        let start = text.find("fn shared_pages(").expect("its `shared_pages`");
        let body = text[start..].lines().nth(1).expect("a one-line body");
        let pages: Vec<u64> = body
            .split_whitespace()
            .filter_map(|word| u64::from_str_radix(word.strip_prefix("0x")?, 16).ok())
            .collect();
        assert_eq!(
            pages,
            [WasmTarget::Wasm64, WasmTarget::Wasm32].map(crate::wasm::shared_heap_pages),
            "a shared heap's pages on Wasm64, then on Wasm32: {body}"
        );
    }
}
