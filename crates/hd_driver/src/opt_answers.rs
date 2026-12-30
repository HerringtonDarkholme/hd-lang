//! Thin host answer dispatcher for the `opt` and `code` stages
//! (`selfhost/src/program/`): immutable program/body lookups, opaque cache and
//! blob primitives, shared cross-worker byte tables, and coordinator
//! `par_opt_batch` dispatch.
//!
//! No red-green verification, recollection, summary semantics, or read-set
//! tracking lives here: hd records and verifies all read rows itself
//! (`selfhost/src/program/red_green.hd`).

use std::sync::Arc;

use crate::tables::Tables;
use crate::tir::{NONE, u32_of};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, PathId, SliceSort as _};
use hd_cache::EntryKind;

use super::own::SummarySlots;
use super::{Env, LazyBody, lock};

/// `EntryKind` wire tags shared with `selfhost/src/program/coordinator.hd`.
const KIND_OWNED: u8 = 0;
const KIND_EFFECTS: u8 = 1;
const KIND_COLLECTED: u8 = 2;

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
        KIND_OWNED => Some(EntryKind::Owned),
        KIND_EFFECTS => Some(EntryKind::Effects),
        KIND_COLLECTED => Some(EntryKind::Collected),
        _ => None,
    }
}

fn optional_hash(v: Option<u64>) -> Hash128 {
    Hash128(v.map_or(0, |v| 1 << 64 | u128::from(v)))
}

impl Env<'_> {
    /// Answers a worker or linker question.
    pub(super) fn worker_answer(&self, asked: Question<'_>) -> Vec<u8> {
        self.dispatch_answer(asked, false).unwrap_or_default()
    }

    /// Answers a coordinator question (includes `par_opt_batch`,
    /// `set_summaries`, `render_own`).
    pub(super) fn coordinator_answer(&self, asked: Question<'_>) -> Vec<u8> {
        self.dispatch_answer(asked, true).unwrap_or_default()
    }

    fn dispatch_answer(&self, asked: Question<'_>, is_coordinator: bool) -> Option<Vec<u8>> {
        let bytes = asked.bytes;
        match asked.kind {
            // Raw-binary (no leading tables header) primitives.
            "deep_take" => {
                let mut r = Reader::new(bytes);
                let hash = r.hash();
                return r
                    .ok()
                    .then(|| self.run.deep_take(hash).map_or_default(|b| b.to_vec()));
            }
            "deep_put" => {
                self.run.deep_put(&mut Reader::new(bytes))?;
                return Some(Vec::new());
            }
            "blob_put" => return self.blob_put(bytes),
            "blob_get" => return self.blob_get(bytes),
            "blob_outline" => return self.blob_outline(bytes),
            "cache_get" => return self.cache_get(bytes),
            "cache_put" => return self.cache_put(bytes),
            "cache_count" => return self.cache_count(bytes),
            "raw_facts" => return self.raw_facts_answer(bytes),
            "summary_hashes" => return self.summary_hashes_answer(bytes),
            "effects_get" => return self.effects_get(bytes),
            "effects_put" => return self.effects_put(bytes),
            "copies_get" => return self.copies_get(bytes),
            "copies_put" => return self.copies_put(bytes),
            "copies_cycle" => return self.copies_cycle(bytes),
            "copies_reads" => return self.copies_reads(bytes),
            "own_summaries" => return self.own_summaries_answer(bytes),
            "set_summaries" if is_coordinator => return self.set_summaries(bytes),
            "par_opt_batch" if is_coordinator => return self.par_batch_answer(bytes),
            "note_error" => {
                if let Ok(msg) = str::from_utf8(bytes) {
                    self.p.note_own_error(msg.to_owned());
                }
                return Some(Vec::new());
            }
            "check_stored" => return self.check_stored_answer(bytes),
            "render_own" if is_coordinator => return self.render_own_answer(bytes),
            _ => {}
        }

        // Table-prefixed queries.
        let r = &mut Reader::new(bytes);
        let t = self.run.tables(r)?;
        let mut w = Writer::default();
        match asked.kind {
            "start" => self.rows(&mut w, |rows| self.start(rows)),
            "section" => w.blob(self.p.items.section(r.u32())?),
            "docs" => w.blob(self.p.items.docs(r.u32())?),
            "impls" => self.impls_of(r, &t, &mut w)?,
            "plans" => self.plans_of(r, &t, &mut w)?,
            "item" => self.items_answer(false, r, &t, &mut w)?,
            "untyped" => self.items_answer(true, r, &t, &mut w)?,
            "body" => self.body_answer(t.def(r.u32())?, &mut w),
            "guards" => self.guards_answer(t.def(r.u32())?, &mut w),
            "loan" => self.loan_answer(t.def(r.u32())?, &mut w),
            "sole_caller" => {
                let def = t.def(r.u32())?;
                let id = self.path_of(def);
                let caller = self.unique_caller(id);
                self.write_def(caller.unwrap_or(DefId::NONE), &mut w);
            }
            "constant" => self.constant_answer(t.def(r.u32())?, &mut w),
            "sources" => {
                for _ in 0..r.count() {
                    self.write_source(t.def(r.u32())?, &mut w);
                }
            }
            "c_hosts" => w.blob(self.run.host_owners()),
            "c_build" => w.u64(self.build_id()),
            "c_sections" => {
                let numbers: Vec<u32> = self.p.items.listed().map(|(n, _)| n).collect();
                w.len_of(&numbers);
                for n in numbers {
                    w.u32(n);
                }
            }
            "c_owned" => {
                let def = t.def(r.u32())?;
                let kept = lock(&self.p.back.owned_items).get(&def).cloned();
                let body = kept
                    .as_ref()
                    .and_then(|k| self.run.kept_body(self.p, k).map(|b| b.outline().to_vec()));
                w.u32(0);
                w.blob(body.as_deref().unwrap_or_default());
            }
            _ => return None,
        }
        r.ok().then_some(w.bytes)
    }

    pub(super) fn write_def(&self, def: DefId, w: &mut Writer) {
        let mut tables = self.run.blank();
        let row = tables.def(def);
        tables.write(w);
        w.u32(row);
    }

    fn path_of(&self, def: DefId) -> Hash128 {
        self.run.paths.hash(PathId::from_raw(def.raw()))
    }

    fn passes_loan(&self, b: &LazyBody, id: Hash128) -> bool {
        (b.wire.as_ref())
            .and_then(|(m, ..)| self.run.body_facts(*m))
            .is_none_or(|facts| facts.guards.contains(&id))
    }

    fn forwards(&self, body: &LazyBody, id: Hash128) -> Option<u32> {
        let (m, ..) = body.wire.as_ref()?;
        self.run.body_facts(*m)?.returned.get(&id).copied()
    }

    fn unique_caller(&self, id: Hash128) -> Option<DefId> {
        let m = self.p.bodies.all.get(&id)?.wire.as_ref()?.0;
        if usize::from(self.run.table.modules[m].package) + 1 == self.run.table.packages.len() {
            return None;
        }
        self.run.body_facts(m)?.callers.get(&id).copied()
    }

    fn body_answer(&self, def: DefId, w: &mut Writer) {
        let run = self.run;
        let lazy = run.lazy_body(self.p, def);
        let record = !run.is_std_def(def) && lazy.is_some();
        let code = lazy.and_then(|b| {
            let (m, bytes) = b.code()?;
            Some((b, m, bytes))
        });
        w.u8(u8::from(code.is_some()) | (u8::from(record) << 1));
        let Some((b, m, bytes)) = code else {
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
            self.write_def(step.item, w);
            w.u32(step.insts.start);
            w.u32(step.insts.end);
        }
        w.blob(bytes);
    }

    fn guards_answer(&self, def: DefId, w: &mut Writer) {
        let Some(body) = self.run.lazy_body(self.p, def) else {
            w.u8(1);
            return;
        };
        let id = self.path_of(def);
        let passes = self.passes_loan(body, id);
        let record = !self.run.is_std_def(def);
        w.u8(u8::from(passes) | (u8::from(record) << 1));
    }

    fn loan_answer(&self, def: DefId, w: &mut Writer) {
        let Some(body) = self.run.lazy_body(self.p, def) else {
            w.u8(0);
            w.u32(NONE);
            return;
        };
        let id = self.path_of(def);
        let param = self.forwards(body, id);
        w.u8(u8::from(!self.run.is_std_def(def)));
        w.u32(param.unwrap_or(NONE));
    }

    fn constant_answer(&self, def: DefId, w: &mut Writer) {
        let run = self.run;
        let Some(m) = run.item_module(def).map(hd_base::ModuleId::idx) else {
            w.u8(0);
            self.write_def(DefId::NONE, w);
            return;
        };
        let names = &run.paths;
        let path = &run.table.modules[m].path;
        let init = crate::check::init::default_body_def(names, names.item(path, "init"), "init");
        let Some((constants, digest)) = run.body_facts(m).map(|f| &f.constants) else {
            w.u8(0);
            self.write_def(DefId::NONE, w);
            return;
        };
        let non_std_mod = usize::from(run.table.modules[m].package) + 1 != run.table.packages.len();
        let is_const = constants.contains(&def);
        let init_body = if is_const && !run.is_std_def(init) {
            self.p.body_entry(self.path_of(init), init)
        } else {
            None
        };
        let bits = u8::from(non_std_mod)
            | (u8::from(is_const) << 1)
            | (u8::from(init_body.is_some()) << 2);
        w.u8(bits);
        self.write_def(init, w);
        if non_std_mod {
            w.hash(*digest);
        }
        if let Some(body) = init_body {
            w.hash(body.tir_hash().unwrap_or_default());
        }
    }

    fn items_answer(
        &self,
        untyped: bool,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Writer,
    ) -> Option<()> {
        let defs: Vec<DefId> = (0..r.count())
            .map(|_| t.def(r.u32()))
            .collect::<Option<_>>()?;
        for def in defs {
            if untyped {
                let body = self.run.lazy_body(self.p, def);
                let code = body.and_then(|body| Some((body, body.code()?.1)));
                let record = code.is_some() && !self.run.is_std_def(def);
                let bits = [
                    false,
                    false,
                    self.init_suspends(def),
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
                let section = self.p.items.module_section(def);
                let held = self
                    .run
                    .scenario_hold_target()
                    .is_some_and(|(h, _)| h == def);
                let fetched = (self.run.lazy_body(self.p, def))
                    .and_then(|b| b.wire.as_ref())
                    .is_some_and(|(m, ..)| {
                        self.run.fetched[usize::from(self.run.table.modules[*m].package)]
                    });
                let bits = [
                    section.is_some(),
                    self.has_body(def),
                    false,
                    false,
                    held,
                    self.entry_root(def),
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

    fn impls_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Writer) -> Option<()> {
        let mut units = Vec::new();
        let start = r.at_end();
        while !r.at_end() {
            let module = self.run.item_module(t.def(r.u32())?);
            units.extend(module.map(|m| self.run.table.modules[m.idx()].unit));
        }
        let table = &self.run.table;
        let sections =
            |id: hd_base::UnitId| self.p.items.sections_of(id, &table.units[id.idx()].modules);
        if start {
            let reaches = |id| {
                sections(id)
                    .into_iter()
                    .any(|number| self.p.items.reaches_out(number))
            };
            units.extend((table.units.iter()).map(|u| u.id).filter(|&id| reaches(id)));
        }
        units.sort_stable_by_key(|u| u.idx());
        units.dedup();
        let names = &self.run.paths;
        self.rows(w, |rows| {
            rows.count(units.len());
            for id in units {
                rows.count(id.idx());
                let modules = &table.units[id.idx()].modules;
                rows.count(modules.len());
                for module in modules {
                    let path = names.module(&table.modules[module.idx()].path);
                    rows.def(DefId::from_raw(path.raw()));
                }
                rows.column(&sections(id));
            }
            Some(())
        })
    }

    fn plans_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Writer) -> Option<()> {
        while !r.at_end() {
            if let Some(plan) = opt(self.run.tuple_plan(t.def(r.u32())?), w) {
                w.blob(&plan);
            }
        }
        Some(())
    }

    /// Where item `def`'s checked body is from (`pkg.program.stored.read_source_entry`).
    pub(crate) fn write_source(&self, def: DefId, w: &mut Writer) {
        let run = self.run;
        let entry = self.entry_root(def);
        let body = run.lazy_body(self.p, def);
        let source = body.and_then(|b| Some((b.wire.as_ref()?, b.tir_hash()?)));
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
            let mut shown = hd_base::StableHasher::new("shown-body");
            shown.bytes(entry_bytes.get(at.clone()).unwrap_or_default());
            w.hash(shown.finish());
        }
    }

    fn blob_put(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let wire = r.blob();
            if let Some((kind, len)) = crate::tir::body::outline(wire) {
                let hash = crate::tir::body::tir_hash(wire);
                let id = self.run.blobs.put_made(wire.into());
                w.u8(1);
                w.u32(id);
                w.hash(hash);
                w.u8(kind as u8);
                w.u32(u32_of(len));
            } else {
                w.u8(0);
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn blob_get(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let id = r.u32();
            match self.run.blobs.get(id) {
                Some(blob) => w.blob(&blob),
                None => w.u32(0),
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn blob_outline(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let id = r.u32();
        if !r.ok() {
            return None;
        }
        let blob = self.run.blobs.get(id)?;
        Some(
            crate::tir::body::outline_bytes(&blob)
                .unwrap_or_default()
                .to_vec(),
        )
    }

    fn cache_get(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let kind_tag = r.u8();
        let flags = r.u8();
        let counted_par = flags & 1 != 0;
        let dev_summary_blob = flags & 2 != 0;
        let omit_facts = flags & 4 != 0;
        let rel_scans_blob = flags & 8 != 0;
        let kind = entry_kind(kind_tag)?;
        let keys: Vec<Hash128> = (0..r.count()).map(|_| r.hash()).collect();
        if !r.ok() {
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
                KIND_OWNED => {
                    let Some(sections) = sections.filter(|s| s.len() >= 2) else {
                        w.u8(0);
                        continue;
                    };
                    let mut bodies = Vec::with_capacity(sections.len() - 2);
                    let mut valid = true;
                    for sec in &sections[2..] {
                        let Some((bkind, inst_len)) = crate::tir::body::outline(sec) else {
                            valid = false;
                            break;
                        };
                        let th = crate::tir::body::tir_hash(sec);
                        let deep_ok = self.run.has_deep_wire(sec);
                        let blob_id = self.run.blobs.put_stored(sec.clone());
                        bodies.push((blob_id, th, bkind as u8, u32_of(inst_len), deep_ok));
                    }
                    if !valid {
                        w.u8(0);
                        continue;
                    }
                    if dev_summary_blob {
                        // Dev entry `told` is `[facts_blob][summary_blob]`; keep
                        // `summary_blob` in Rust's `Blobs` arena so scans bytes
                        // never cross Worker Wasm or `par_opt_batch`.
                        let mut tr = Reader::new(&sections[0]);
                        let facts = tr.blob();
                        let summary = tr.blob();
                        if !tr.ok() || !tr.at_end() {
                            w.u8(0);
                            continue;
                        }
                        let has_copy = summary
                            .get(..4)
                            .is_some_and(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != 0);
                        let summary_id = self.run.blobs.put_made(summary.into());
                        w.u8(1);
                        w.blob(if omit_facts { &[] } else { facts });
                        w.u32(summary_id);
                        w.u8(u8::from(has_copy));
                        w.blob(&sections[1]);
                    } else if rel_scans_blob {
                        // Release component `told` is a sequence of encoded
                        // `Summary` blobs (`[excl, fields, lent, view, takes,
                        // scans]`). Keep `scans` in Rust's `Blobs` arena so
                        // `own_round` never copies scans bytes into Coordinator.
                        let mut tr = Reader::new(&sections[0]);
                        let mut compact = Writer::default();
                        let mut ok = true;
                        while tr.ok() && !tr.at_end() {
                            let sum = tr.blob();
                            let mut sr = Reader::new(sum);
                            let excl = sr.blob();
                            let fields = sr.blob();
                            let lent = sr.blob();
                            let view = sr.blob();
                            let takes = sr.blob();
                            let scans = sr.blob();
                            if !sr.ok() || !sr.at_end() {
                                ok = false;
                                break;
                            }
                            let scans_id = if scans.is_empty() {
                                NONE
                            } else {
                                self.run.blobs.put_made(scans.into())
                            };
                            let start = compact.bytes.len();
                            compact.u32(0);
                            compact.blob(excl);
                            compact.blob(fields);
                            compact.blob(lent);
                            compact.blob(view);
                            compact.blob(takes);
                            compact.u32(scans_id);
                            let len = u32_of(compact.bytes.len() - start - 4);
                            compact.bytes[start..start + 4].copy_from_slice(&len.to_le_bytes());
                        }
                        if !ok || !tr.ok() {
                            w.u8(0);
                            continue;
                        }
                        w.u8(1);
                        w.blob(&compact.bytes);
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
                KIND_EFFECTS => {
                    let Some(sections) = sections.filter(|s| s.len() == 3) else {
                        w.u8(0);
                        continue;
                    };
                    w.u8(1);
                    for sec in sections {
                        w.blob(&sec);
                    }
                }
                KIND_COLLECTED => {
                    let Some(sections) = sections.filter(|s| s.len() == 3) else {
                        w.u8(0);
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
                    let result_blob = self.run.blobs.put_stored(sections[2].clone());
                    w.u8(1);
                    w.blob(if dev_summary_blob { &[] } else { &sections[0] });
                    w.blob(&steps[..head_len]);
                    w.u32(u32_of(steps.len()));
                    w.u32(steps_blob);
                    w.u32(result_blob);
                }
                _ => w.u8(0),
            }
        }
        Some(w.bytes)
    }

    fn cache_put(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let kind_tag = r.u8();
        let kind = entry_kind(kind_tag)?;
        let count = r.count();
        match kind_tag {
            KIND_OWNED => {
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let key = r.hash();
                    let told = r.blob();
                    let reads = r.blob();
                    let blobs: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
                    entries.push((key, told, reads, blobs));
                }
                if !r.ok() {
                    return None;
                }
                let put_one = |(key, told, reads, blob_ids): &(Hash128, &[u8], &[u8], Vec<u32>)| {
                    let held: Option<Vec<_>> =
                        blob_ids.iter().map(|&id| self.run.blobs.get(id)).collect();
                    let Some(held) = held else {
                        return;
                    };
                    let mut secs: Vec<&[u8]> = Vec::with_capacity(2 + held.len());
                    secs.push(told);
                    secs.push(reads);
                    for b in &held {
                        secs.push(b);
                    }
                    self.run.put(EntryKind::Owned, *key, &secs);
                };
                if entries.len() > 1 {
                    crate::sched::par_map(&entries, put_one);
                } else {
                    for e in &entries {
                        put_one(e);
                    }
                }
            }
            KIND_EFFECTS | KIND_COLLECTED => {
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let key = r.hash();
                    let secs: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
                    entries.push((key, secs));
                }
                if !r.ok() {
                    return None;
                }
                let mut out = Writer::default();
                for (key, secs) in &entries {
                    self.run.put(kind, *key, secs);
                    if kind_tag == KIND_COLLECTED && secs.len() == 3 {
                        out.u32(self.run.blobs.put_made(secs[2].into()));
                    }
                }
                return Some(out.bytes);
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    fn cache_count(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let kind = entry_kind(r.u8())?;
        let hits = r.u32();
        let misses = r.u32();
        if !r.ok() {
            return None;
        }
        for _ in 0..hits {
            self.run.count_lookup(kind, true);
        }
        for _ in 0..misses {
            self.run.count_lookup(kind, false);
        }
        Some(Vec::new())
    }

    fn raw_facts_answer(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let mut w = Writer::default();
        let mut decls_map = None;
        for _ in 0..r.count() {
            let kind = r.u8();
            let id = r.hash();
            match kind {
                // R_RETURN_LOAN
                4 => match self.p.bodies.all.get(&id) {
                    Some(b) => {
                        w.u8(1);
                        w.hash(optional_hash(self.forwards(b, id).map(u64::from)));
                    }
                    None => w.u8(0),
                },
                // R_BODY
                5 => match self.p.bodies.all.get(&id).and_then(LazyBody::tir_hash) {
                    Some(h) => {
                        w.u8(1);
                        w.hash(h);
                    }
                    None => w.u8(0),
                },
                // R_CONSTANTS
                6 => {
                    let digest = self
                        .p
                        .bodies
                        .all
                        .get(&id)
                        .and_then(|b| b.wire.as_ref())
                        .and_then(|(m, ..)| self.run.body_facts(*m))
                        .map(|f| f.constants.1);
                    match digest {
                        Some(h) => {
                            w.u8(1);
                            w.hash(h);
                        }
                        None => w.u8(0),
                    }
                }
                // R_CALLER
                7 => {
                    let ans = self.unique_caller(id).map_or_default(|c| self.path_of(c));
                    w.u8(1);
                    w.hash(ans);
                }
                // R_DECL
                8 => {
                    let decls = *decls_map.get_or_insert_with(|| self.run.decls(self.p).deep());
                    match decls.get(&id) {
                        Some(&h) => {
                            w.u8(1);
                            w.hash(h);
                        }
                        None => w.u8(0),
                    }
                }
                // R_BODY_DECLS
                9 => match self.p.bodies.all.get(&id).filter(|b| b.wire.is_some()) {
                    None => w.u8(0),
                    Some(lazy) => match self.run.body_decls(self.p, lazy) {
                        Some(h) => {
                            w.u8(1);
                            w.hash(h);
                        }
                        None => w.u8(2),
                    },
                },
                // R_LOAN_GUARD
                10 => match self.p.bodies.all.get(&id) {
                    Some(b) => {
                        w.u8(1);
                        w.hash(optional_hash(Some(u64::from(self.passes_loan(b, id)))));
                    }
                    None => w.u8(0),
                },
                _ => w.u8(0),
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn summary_hashes_answer(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let sums = lock(&self.p.back.summaries);
        let has_summaries = self.run.gates.optimized;
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let kind = r.u8();
            let id = r.hash();
            if has_summaries {
                let digest = sums.get(&id).map_or(Hash128(0), |s| s.hash(kind));
                w.u8(1);
                w.hash(digest);
            } else {
                w.u8(0);
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn effects_get(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let map = lock(&self.p.back.effects);
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let id = r.hash();
            match map.get(&id) {
                Some(b) => {
                    w.u8(1);
                    w.blob(b);
                }
                None => w.u8(0),
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn effects_put(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let mut pairs = Vec::new();
        for _ in 0..r.count() {
            pairs.push((r.hash(), Arc::<[u8]>::from(r.blob())));
        }
        if !r.ok() {
            return None;
        }
        let mut map = lock(&self.p.back.effects);
        for (id, b) in pairs {
            map.entry(id).or_insert(b);
        }
        Some(Vec::new())
    }

    fn copies_get(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let id = r.hash();
        if !r.ok() {
            return None;
        }
        let mut w = Writer::default();
        match self.p.back.copies.get(id) {
            Some((place, cycle, has_reads, payload)) => {
                w.u8(1);
                w.u8(u8::from(has_reads));
                w.u32(place);
                w.u32(cycle);
                w.blob(payload);
            }
            None => w.u8(0),
        }
        Some(w.bytes)
    }

    fn copies_put(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let id = r.hash();
        let reads = r.blob();
        let cycle = if r.u8() != 0 {
            Some((0..r.count()).map(|_| r.u32()).collect::<Vec<_>>())
        } else {
            None
        };
        let payload = r.blob();
        if !r.ok() {
            return None;
        }
        let place = self.p.back.copies.put(id, reads, cycle.as_deref(), payload);
        let mut w = Writer::default();
        w.u32(place);
        Some(w.bytes)
    }

    fn copies_cycle(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let cycle = r.u32();
        let ids: Vec<Hash128> = (0..r.count()).map(|_| r.hash()).collect();
        if !r.ok() {
            return None;
        }
        let mut w = Writer::default();
        w.u32(self.p.back.copies.on_cycle(cycle, &ids));
        Some(w.bytes)
    }

    fn copies_reads(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let place = r.u32();
            match self.p.back.copies.reads_of(place) {
                Some(b) => w.blob(b),
                None => w.u32(0),
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn own_summaries_answer(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let sums = lock(&self.p.back.summaries);
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let id = r.hash();
            let has_body = r.u8() != 0;
            let suspends = r.u8() != 0;
            let slot = sums.get(&id);
            let settled = !has_body || slot.is_some_and(|s| s.settled);
            w.u8(u8::from(settled));
            match slot.and_then(|s| (!suspends).then_some(s.memory.as_deref())?) {
                Some(mem) => {
                    w.u8(1);
                    w.blob(mem);
                }
                None => w.u8(0),
            }
            if settled {
                if let Some([excl, fields, lent]) = slot.and_then(|s| s.rest.as_ref()) {
                    w.u8(1);
                    w.blob(excl);
                    w.u8(1);
                    w.blob(fields);
                    w.u8(1);
                    w.blob(lent);
                } else {
                    w.u8(0);
                    w.u8(0);
                    w.u8(0);
                }
            }
        }
        r.ok().then_some(w.bytes)
    }

    fn set_summaries(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let mut updates = Vec::new();
        for _ in 0..r.count() {
            let id = r.hash();
            let settled = r.u8() != 0;
            let memory = if r.u8() != 0 {
                Some(Arc::<[u8]>::from(r.blob()))
            } else {
                None
            };
            let rest = if r.u8() != 0 {
                Some([
                    Arc::<[u8]>::from(r.blob()),
                    Arc::<[u8]>::from(r.blob()),
                    Arc::<[u8]>::from(r.blob()),
                ])
            } else {
                None
            };
            updates.push((
                id,
                SummarySlots {
                    settled,
                    memory,
                    rest,
                },
            ));
        }
        if !r.ok() {
            return None;
        }
        let mut sums = lock(&self.p.back.summaries);
        for (id, slots) in updates {
            sums.insert(id, slots);
        }
        Some(Vec::new())
    }

    fn par_batch_answer(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let jobs: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
        if !r.ok() {
            return None;
        }
        let answers = self.par_opt_batch(&jobs);
        let mut w = Writer::default();
        w.len_of(&answers);
        for ans in answers {
            w.blob(&ans);
        }
        Some(w.bytes)
    }

    fn check_stored_answer(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        #[cfg(feature = "testing")]
        {
            let mut r = Reader::new(bytes);
            let t = self.run.tables(&mut r)?;
            let def = t.def(r.u32())?;
            let blob_id = r.u32();
            if !r.ok() {
                return None;
            }
            if let Some(blob) = self.run.blobs.get(blob_id)
                && let Some(body) = crate::tir::Body::of(def, &blob)
            {
                super::own::test_hooks::check_stored(self.run, self.p, &body);
            }
        }
        #[cfg(not(feature = "testing"))]
        let _ = bytes;
        Some(Vec::new())
    }

    fn render_own_answer(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let t = self.run.tables(&mut r)?;
        let def = t.def(r.u32())?;
        let sub = u16::try_from(r.u32()).unwrap_or(u16::MAX);
        let blob_id = r.u32();
        let summary_view = r.str();
        if !r.ok() {
            return None;
        }
        if let Some(blob) = self.run.blobs.get(blob_id)
            && let Some(body) = crate::tir::Body::of(def, &blob)
        {
            self.run.render_own(self.p, def, sub, &body, summary_view);
        }
        Some(Vec::new())
    }
}
