//! Source-set findings and canonical interface records share one row
//! format. Root and module records distinguish the checking role. Dependency
//! unit records belong to the dependency across consuming roots and roles.
//! Every set has two records: its module rows, and its unit rows, which
//! alone hold its units' interfaces and header findings. Unit rows are
//! separate from changing check findings, so a body edit never rewrites
//! unchanged interface blobs. Both use this one codec.
//! Runs that build the same unit rows together compute them once: each
//! claims the set's unit phase before its first unit task, and the holder
//! publishes the record when the set's last unit task ends ([`Rows::claim`]).
//! Cost: O(current modules + units) setup, two records read per source set,
//! binary search per row, and a changed set's bytes written once; one
//! claim key read per set with built units, and one empty entry put per
//! set whose unit phase was not yet published for its content.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, SliceSort as _};
use hd_cache::{CacheStore, EntryKind};
use hd_project::ModuleTable;

use crate::{CacheSection, ResultKey, lock};

const KEPT: [usize; 6] = [0, 1, 4, 5, 6, 8];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
enum Kind {
    Module,
    Iface,
    Header,
}

struct Row(Kind, Range<usize>, Hash128, Hash128, Range<usize>);
type Written<'r> = (Kind, &'r [u8], Hash128, Hash128, &'r [u8]);

struct Old {
    bytes: Arc<[u8]>,
    rows: Vec<Row>,
}

impl Old {
    fn read(store: &dyn CacheStore, set: &Set) -> Option<Self> {
        let bytes: Arc<[u8]> = set.at.read(store, set.kind)?.into();
        let mut r = Reader::new(&bytes);
        let blob = |r: &mut Reader<'_>| {
            let at = r.pos() + 4;
            at..at + r.blob().len()
        };
        let mut rows = Vec::new();
        for _ in 0..r.count() {
            let kind = match r.u8() {
                0 => Kind::Module,
                1 => Kind::Iface,
                2 => Kind::Header,
                _ => return None,
            };
            rows.push(Row(kind, blob(&mut r), r.hash(), r.hash(), blob(&mut r)));
        }
        (r.ok() && r.at_end()).then_some(Old { bytes, rows })
    }

    fn written(&self, row: &Row) -> Written<'_> {
        (
            row.0,
            &self.bytes[row.1.clone()],
            row.2,
            row.3,
            &self.bytes[row.4.clone()],
        )
    }
}

struct Set {
    at: ResultKey,
    kind: Hash128,
    partial: bool,
    old: OnceLock<Option<Old>>,
}

/// One set's unit phase in this run: its unit tasks, and the claim on
/// its unit rows' content that the run owes a put or an abandon.
#[derive(Default)]
struct Phase {
    left: AtomicUsize,
    owed: Mutex<Option<Hash128>>,
    published: AtomicBool,
}

/// Only rows promoted from another build need shared ownership.
enum Encoded {
    Fresh(Vec<u8>),
    Shared(Arc<[u8]>),
}

impl AsRef<[u8]> for Encoded {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Fresh(bytes) => bytes,
            Self::Shared(bytes) => bytes,
        }
    }
}

/// Module, interface and header rows, indexed once by their source set.
pub(crate) struct Rows<'a> {
    store: &'a dyn CacheStore,
    sets: Vec<Set>,
    phases: Vec<Phase>,
    packages: Vec<Vec<usize>>,
    modules: usize,
    units: usize,
    made: Vec<OnceLock<(Hash128, Hash128, Encoded)>>,
    found: Vec<OnceLock<Option<usize>>>,
}

/// Blob sections borrow the record's allocation.
fn sections_in(bytes: &Arc<[u8]>, range: &Range<usize>) -> Option<Vec<CacheSection>> {
    let mut r = Reader::new(&bytes[range.clone()]);
    let mut out = Vec::new();
    while !r.at_end() {
        let start = range.start + r.pos() + 4;
        let len = r.blob().len();
        if !r.ok() {
            return None;
        }
        out.push(CacheSection {
            bytes: Arc::clone(bytes),
            range: start..start + len,
        });
    }
    Some(out)
}

impl<'a> Rows<'a> {
    pub(crate) fn new(
        store: &'a dyn CacheStore,
        toolchain: Hash128,
        identities: &[(Hash128, bool)],
        kind: Hash128,
        table: &ModuleTable,
    ) -> Self {
        let kind = {
            let mut h = hd_base::StableHasher::new("check-rows-v4");
            h.hash(kind);
            h.finish()
        };
        let sets = identities
            .iter()
            .enumerate()
            .flat_map(|(p, &(key, partial))| {
                [false, true].map(move |interfaces| {
                    let mut record = hd_base::StableHasher::new("source-set-rows");
                    // A dependency supplies only its library. Key its unit
                    // record by the source set and its own package identity,
                    // like reads_key and hdr_key. Every row still checks
                    // its inputs, including alias resolution (#3214).
                    if interfaces && p != 0 {
                        record.str("dependency-units-v1");
                        record.str(&table.identities[p]);
                    } else {
                        record.hash(kind);
                    }
                    record.u8(u8::from(interfaces));
                    Set {
                        at: ResultKey { toolchain, key },
                        kind: record.finish(),
                        partial,
                        old: OnceLock::new(),
                    }
                })
            })
            .collect();
        let modules = table.modules.len();
        let units = table.units.len();
        let count = modules + 2 * units;
        let mut packages = vec![Vec::new(); identities.len() * 2];
        for (m, module) in table.modules.iter().enumerate() {
            packages[usize::from(module.package) * 2].push(m);
        }
        for (u, unit) in table.units.iter().enumerate() {
            let set = &mut packages[usize::from(unit.package) * 2 + 1];
            set.extend([modules + u, modules + units + u]);
        }
        Self {
            store,
            sets,
            phases: identities.iter().map(|_| Phase::default()).collect(),
            packages,
            modules,
            units,
            made: (0..count).map(|_| OnceLock::new()).collect(),
            found: (0..count).map(|_| OnceLock::new()).collect(),
        }
    }

    fn old<'s>(&self, set: &'s Set) -> Option<&'s Old> {
        set.old.get_or_init(|| Old::read(self.store, set)).as_ref()
    }

    fn slot<'t>(&self, table: &'t ModuleTable, index: usize) -> (Kind, usize, &'t [u8]) {
        if index < self.modules {
            (
                Kind::Module,
                usize::from(table.modules[index].package) * 2,
                table.sources[index].1.as_bytes(),
            )
        } else {
            let (kind, u) = if index < self.modules + self.units {
                (Kind::Iface, index - self.modules)
            } else {
                (Kind::Header, index - self.modules - self.units)
            };
            let unit = &table.units[u];
            (
                kind,
                usize::from(unit.package) * 2 + 1,
                unit.path.as_bytes(),
            )
        }
    }

    fn row(&self, table: &ModuleTable, index: usize) -> Option<(&Old, usize)> {
        let (kind, package, path) = self.slot(table, index);
        let old = self.old(&self.sets[package])?;
        let find = || {
            old.rows
                .binary_search_by(|r| {
                    r.0.cmp(&kind)
                        .then_with(|| old.bytes[r.1.clone()].cmp(path))
                })
                .ok()
        };
        Some((old, (*self.found[index].get_or_init(find))?))
    }

    fn write(&self, index: usize, key: Hash128, source: Hash128, encode: impl FnOnce(&mut Writer)) {
        let mut w = Writer::default();
        encode(&mut w);
        let _ = self.made[index].set((key, source, Encoded::Fresh(w.bytes)));
    }

    pub(crate) fn get(
        &self,
        table: &ModuleTable,
        m: usize,
        key: Hash128,
        source: Hash128,
    ) -> Option<Vec<CacheSection>> {
        let (old, at) = self.row(table, m)?;
        let row = &old.rows[at];
        if (row.2, row.3) != (key, source) {
            return None;
        }
        let kept = sections_in(&old.bytes, &row.4)?;
        if kept.len() != KEPT.len() {
            return None;
        }
        let empty = CacheSection {
            bytes: Arc::clone(&old.bytes),
            range: 0..0,
        };
        let mut sections = vec![empty; KEPT[KEPT.len() - 1] + 1];
        for (index, section) in KEPT.into_iter().zip(kept) {
            sections[index] = section;
        }
        Some(sections)
    }

    pub(crate) fn parsed(&self, table: &ModuleTable, m: usize, source: Hash128) -> bool {
        self.row(table, m)
            .is_some_and(|(old, at)| old.rows[at].3 == source)
    }

    pub(crate) fn record(
        &self,
        m: usize,
        key: Hash128,
        source: Hash128,
        sections: &[impl AsRef<[u8]>],
    ) {
        self.write(m, key, source, |w| {
            for i in KEPT {
                w.blob(sections.get(i).map_or(&[][..], AsRef::as_ref));
            }
        });
    }

    pub(crate) fn iface(
        &self,
        table: &ModuleTable,
        u: usize,
        own: Hash128,
    ) -> Option<(Hash128, Vec<CacheSection>)> {
        let (old, at) = self.row(table, self.modules + u)?;
        let row = &old.rows[at];
        if row.2 != own {
            return None;
        }
        let sections = sections_in(&old.bytes, &row.4)?;
        (sections.len() == 11).then_some((row.3, sections))
    }

    /// Keep the validated row from the filling build, including its read
    /// list. A later root can have a different source-set record.
    pub(crate) fn keep_iface(&self, table: &ModuleTable, u: usize) -> Option<Arc<[u8]>> {
        let index = self.modules + u;
        if let Some((_, _, bytes)) = self.made[index].get() {
            return Some(Arc::from(bytes.as_ref()));
        }
        let (old, at) = self.row(table, index)?;
        Some(Arc::from(&old.bytes[old.rows[at].4.clone()]))
    }

    /// Like rustc query cache promotion, publish a reused answer just as
    /// a fresh build would. Share the encoding until this run publishes.
    pub(crate) fn promote_iface(&self, u: usize, own: Hash128, key: Hash128, bytes: &Arc<[u8]>) {
        let _ = self.made[self.modules + u].set((own, key, Encoded::Shared(Arc::clone(bytes))));
    }

    pub(crate) fn header(
        &self,
        table: &ModuleTable,
        u: usize,
        key: Hash128,
    ) -> Option<Vec<CacheSection>> {
        let (old, at) = self.row(table, self.modules + self.units + u)?;
        let row = &old.rows[at];
        (row.2 == key)
            .then(|| sections_in(&old.bytes, &row.4))
            .flatten()
    }

    pub(crate) fn record_iface(
        &self,
        u: usize,
        (own, key): (Hash128, Hash128),
        reads: &[u8],
        sections: &[impl AsRef<[u8]>],
    ) {
        self.write(self.modules + u, own, key, |w| {
            w.blob(reads);
            for section in sections {
                w.blob(section.as_ref());
            }
        });
    }

    pub(crate) fn record_header(&self, u: usize, key: Hash128, sections: &[impl AsRef<[u8]>]) {
        self.write(self.modules + self.units + u, key, Hash128(0), |w| {
            for section in sections {
                w.blob(section.as_ref());
            }
        });
    }

    /// Publishes every record not published yet.
    pub(crate) fn finish(&self, table: &ModuleTable) {
        for p in 0..self.sets.len() {
            if p % 2 == 0 || !self.phases[p / 2].published.load(Ordering::Acquire) {
                self.publish(table, p);
            }
        }
    }

    /// Keep unchanged rows and unlisted partial-set rows; publish one record.
    /// The per-package row index avoids a package-by-all-rows nested scan.
    fn publish(&self, table: &ModuleTable, p: usize) {
        let set = &self.sets[p];
        let old = self.old(set);
        let mut kept = vec![false; old.map_or(0, |o| o.rows.len())];
        let (mut rows, mut changed): (Vec<Written<'_>>, bool) = (Vec::new(), false);
        for &index in &self.packages[p] {
            let (kind, _, path) = self.slot(table, index);
            let prior = self
                .row(table, index)
                .map(|(o, at)| (o.written(&o.rows[at]), at));
            if let Some((_, at)) = prior {
                kept[at] = true;
            }
            if let Some((key, source, sections)) = self.made[index].get() {
                changed |= prior
                    .is_none_or(|(r, _)| (r.2, r.3) != (*key, *source) || r.4 != sections.as_ref());
                rows.push((kind, path, *key, *source, sections.as_ref()));
            } else if let Some((r, _)) = prior {
                rows.push(r);
            }
        }
        if let Some(o) = old {
            let mut left = o.rows.iter().zip(&kept).filter(|(_, k)| !**k);
            if set.partial {
                rows.extend(left.map(|(r, _)| o.written(r)));
            } else {
                changed |= left.next().is_some();
            }
        }
        if !changed {
            return;
        }
        rows.sort_stable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        let mut w = Writer::default();
        w.len_of(&rows);
        for (kind, path, key, source, sections) in &rows {
            w.u8(*kind as u8);
            w.blob(path);
            w.hash(*key);
            w.hash(*source);
            w.blob(sections);
        }
        set.at.write(self.store, set.kind, &w.bytes);
    }

    /// At `UnitGraph`, before any unit task: claims each set's unit phase
    /// for this run, so that runs building the same unit rows together
    /// compute them once (#1932). `built` marks the units this run builds;
    /// each gets an interface task and a header task, which call
    /// [`Self::unit_done`]. The claim key is the content of the set's
    /// built units (their paths and source hashes) with its dependency
    /// sets' and its record's key; std's content is in the toolchain. A run
    /// that misses it holds the claim, publishes the record at the set's
    /// last unit task and then puts the empty key; a run that finds it
    /// held waits for that put and reads the record. A key the holder
    /// never puts (a run that stops) ends at the drop. Keys are claimed in
    /// key order, so runs waiting for each other's sets form no cycle.
    /// The claim is a dedup hint only: every row still checks its own key.
    ///
    /// Design: in-flight action deduplication (Bazel's remote execution
    /// merges identical actions by action digest; here the action is a
    /// set's unit phase, its digest the content key), with two-phase
    /// locking in a global order for the sets a run claims at once. Cost:
    /// O(units + modules + package edges) to hash, one read per set with
    /// built units, one empty put per claimed set.
    pub(crate) fn claim(
        &self,
        table: &ModuleTable,
        built: &[bool],
        source: impl Fn(usize) -> Hash128,
    ) {
        let n = self.phases.len();
        let mut own: Vec<Option<hd_base::StableHasher>> = (0..n).map(|_| None).collect();
        for (unit, _) in table.units.iter().zip(built).filter(|(_, b)| **b) {
            let p = usize::from(unit.package);
            self.phases[p].left.fetch_add(2, Ordering::Relaxed);
            let h = own[p].get_or_insert_with(|| {
                let set = &self.sets[p * 2 + 1];
                let mut h = hd_base::StableHasher::new("unit-rows-claim");
                h.hash(set.at.entry(set.kind));
                h
            });
            h.str(&unit.path);
            for m in &unit.modules {
                h.str(&table.modules[m.idx()].path);
                h.hash(source(m.idx()));
            }
        }
        // A set's key is its own content's with its dependencies' keys,
        // each set hashed once, in post-order (a cycle's back edge hashes
        // nothing).
        let deps = |q: usize| {
            let deps = table.requires[q].iter().chain(&table.dev_requires[q]);
            deps.map(|(_, d)| usize::from(*d))
        };
        let mut full: Vec<Option<Hash128>> = vec![None; n];
        let mut entered = vec![false; n];
        for root in 0..n {
            let mut stack = vec![(root, false)];
            while let Some((q, done)) = stack.pop() {
                if !done {
                    if !std::mem::replace(&mut entered[q], true) {
                        stack.push((q, true));
                        stack.extend(deps(q).map(|d| (d, false)));
                    }
                    continue;
                }
                let mut h = hd_base::StableHasher::new("unit-rows-claim-deps");
                h.hash(own[q].take().map_or(Hash128(0), |own| own.finish()));
                for d in deps(q) {
                    h.hash(full[d].unwrap_or(Hash128(0)));
                }
                full[q] = Some(h.finish());
            }
        }
        let mut keys: Vec<(Hash128, usize)> = (0..n)
            .filter(|&p| self.phases[p].left.load(Ordering::Relaxed) > 0)
            .filter_map(|p| {
                let set = &self.sets[p * 2 + 1];
                Some((
                    hd_cache::rows_claim_key(set.at.entry(set.kind), full[p]?),
                    p,
                ))
            })
            .collect();
        keys.sort_stable();
        for (key, p) in keys {
            if self.store.get(EntryKind::Graph, &key).is_none() {
                *lock(&self.phases[p].owed) = Some(key);
            }
        }
    }

    /// After unit `u`'s interface or header task: at the set's last, a
    /// run that holds its claim publishes the unit record, then the
    /// claim key, in that order, so a waiter that finds the key reads the
    /// record ([`Self::claim`]).
    pub(crate) fn unit_done(&self, table: &ModuleTable, u: usize) {
        let p = usize::from(table.units[u].package);
        let phase = &self.phases[p];
        if phase
            .left
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            != Ok(1)
        {
            return;
        }
        let Some(key) = *lock(&phase.owed) else {
            return;
        };
        self.publish(table, p * 2 + 1);
        phase.published.store(true, Ordering::Release);
        let toolchain = self.sets[p * 2 + 1].at.toolchain;
        let entry = hd_cache::encode_entry(EntryKind::Graph, crate::LAYOUT, key, toolchain, 0, &[]);
        self.store.put(EntryKind::Graph, &key, &entry);
        // Owed until put: a stop before it ends the claim at the drop.
        *lock(&phase.owed) = None;
    }
}

/// A claim whose set's unit tasks did not all run ends with the run.
impl Drop for Rows<'_> {
    fn drop(&mut self) {
        for phase in &mut self.phases {
            let owed = phase.owed.get_mut();
            if let Some(key) = owed.unwrap_or_else(PoisonError::into_inner).take() {
                self.store.abandon(EntryKind::Graph, &key);
            }
        }
    }
}
