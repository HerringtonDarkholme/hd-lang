//! Module skims, cached under each stamped source set, including std.
//! A cold run reads only reached modules; a warm run reuses their skims.

use hd_base::HashMap;
use hd_base::SliceSort as _;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, NotImplemented};
use hd_cache::{CacheStore, EntryKind};
use hd_project::{ModuleTable, SourceSet};
use hd_syntax::columns::Syntax;

pub use hd_project::file_skim::{EntryFacts, FileSkim};

/// A record's rows: per path, the stamp and the skim.
type RecordRows = HashMap<String, (Hash128, Arc<FileSkim>)>;

/// A text a skim lexed and its tokens, or the ported stage's stop, until
/// the module's parse, which reports the stop.
type KeptTokens = Mutex<Option<(Arc<str>, Result<Syntax, NotImplemented>)>>;

/// A source set's last-run record (`crates/hd_cache/DESIGN.md` §5.5): per
/// file listed with a stamp, the stamp and the file's skim, in one
/// `depfiles` entry keyed by the toolchain and the set's identity. A file
/// whose stamp the record holds is not read to be skimmed.
struct SourceRecord {
    key: Hash128,
    /// The entry's files once read; `None` on a miss.
    table: OnceLock<Option<RecordRows>>,
    /// Whether this run skimmed a stamped file the record did not hold.
    fresh: std::sync::atomic::AtomicBool,
    /// Whether the run lists only part of the set's files
    /// (`SourceSet::partial`).
    partial: bool,
}

impl SourceRecord {
    fn files(&self, store: &dyn CacheStore, toolchain: Hash128) -> Option<&RecordRows> {
        self.table
            .get_or_init(|| {
                let bytes = store.get(EntryKind::Depfiles, &self.key)?;
                let (h, sections) = hd_cache::decode_entry(&bytes).ok()?;
                if h.key != self.key || h.toolchain != toolchain || h.layout != super::LAYOUT {
                    return None;
                }
                let mut r = Reader::new(sections.first()?.1);
                let n = r.count();
                let mut table =
                    HashMap::with_capacity_and_hasher(n, hd_base::FixedState::default());
                for _ in 0..n {
                    let path = r.str().to_owned();
                    let stamp = r.hash();
                    table.insert(path, (stamp, Arc::new(FileSkim::read(&mut r))));
                }
                (r.ok() && r.at_end()).then_some(table)
            })
            .as_ref()
    }
}

/// Each module's skim, read lazily from its stamped source set's record.
pub(crate) struct FileSkims<'a> {
    store: &'a dyn CacheStore,
    toolchain: Hash128,
    sources: Vec<&'a dyn SourceSet>,
    /// Supplied std package index, for the aggregate cache hit counter.
    std: Option<usize>,
    /// Per package, the record of its source set, when it has an identity.
    records: Vec<Option<SourceRecord>>,
    cells: Vec<OnceLock<Arc<FileSkim>>>,
    /// Per module, the text a skim lexed and its tokens, kept for the
    /// module's parse ([`Self::take_lexed`]) so a text is lexed once per
    /// run (#2625). `None` when the set keeps no tokens, or for a skim
    /// read from a record or not yet made.
    lexed: Option<Vec<KeptTokens>>,
    /// Per module, whether its skim stands for a ported stage's stop: an
    /// empty skim, which the set's record never holds, so a later run
    /// asks the stage again and reports the stop again.
    failed: Vec<AtomicBool>,
    /// The run's ported stages, which its parses and resolutions share.
    pub(crate) stages: crate::selfhost::Session,
}

impl<'a> FileSkims<'a> {
    /// `identities` holds each package's source-set identity
    /// (`SourceSet::identity`) and whether its listing is partial. A build,
    /// which parses what it skims, `keeps` the tokens a skim lexes.
    pub(crate) fn new(
        store: &'a dyn CacheStore,
        toolchain: Hash128,
        std: Option<usize>,
        sources: &[&'a dyn SourceSet],
        modules: usize,
        keeps: bool,
    ) -> Self {
        FileSkims {
            store,
            toolchain,
            std,
            sources: sources.to_vec(),
            records: sources
                .iter()
                .map(|source| {
                    source.identity().map(|id| SourceRecord {
                        key: hd_cache::depfiles_key(toolchain, &format!("src:{:032x}", id.0)),
                        table: OnceLock::new(),
                        fresh: std::sync::atomic::AtomicBool::new(false),
                        partial: source.partial(),
                    })
                })
                .collect(),
            cells: (0..modules).map(|_| OnceLock::new()).collect(),
            lexed: keeps.then(|| (0..modules).map(|_| Mutex::new(None)).collect()),
            failed: (0..modules).map(|_| AtomicBool::new(false)).collect(),
            stages: crate::selfhost::Session::default(),
        }
    }

    /// The tokens module `m`'s skim lexed from `text`, once: `None` when
    /// the skim lexed none, they were taken, or they are of another text.
    pub(crate) fn take_lexed(
        &self,
        m: usize,
        text: &Arc<str>,
    ) -> Option<Result<Syntax, NotImplemented>> {
        let (of, lexed) = self.lexed.as_ref()?[m]
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()?;
        Arc::ptr_eq(&of, text).then_some(lexed)
    }

    /// Module `m`'s skim; `text` gives its text, read only when neither
    /// its set's record holds the skim.
    pub(crate) fn get(
        &self,
        table: &ModuleTable,
        m: usize,
        text: impl FnOnce() -> Arc<str>,
    ) -> Arc<FileSkim> {
        Arc::clone(self.cells[m].get_or_init(|| {
            let path = &table.sources[m].1;
            let package = usize::from(table.modules[m].package);
            if let Some(skim) = self.sources[package].precomputed_skim(path) {
                return skim;
            }
            let record = self.records[usize::from(table.modules[m].package)].as_ref();
            if let (Some(record), Some(stamp)) = (record, table.stamps[m]) {
                let known = record
                    .files(self.store, self.toolchain)
                    .and_then(|files| files.get(path))
                    .filter(|(s, _)| *s == stamp);
                if let Some((_, skim)) = known {
                    return Arc::clone(skim);
                }
                record
                    .fresh
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let text = text();
            let Some(kept) = &self.lexed else {
                // A set that keeps no tokens serves a tool outside the
                // pipeline (`package_skims`), which has no diagnostics to
                // report a ported stage's stop in: it reads the Rust
                // stage's, as the other tools do (`crate::selfhost`).
                return Arc::new(FileSkim::of(&text));
            };
            let syntax = self.stages.syntax(&text, path);
            let skim = if let Ok(syntax) = &syntax {
                FileSkim::of_lexed(&text, &syntax.lexed)
            } else {
                // The parse reports the stop; the skim holds nothing.
                self.failed[m].store(true, std::sync::atomic::Ordering::Relaxed);
                FileSkim::of_lexed(&text, &hd_syntax::lex(b""))
            };
            *kept[m]
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((text, syntax));
            Arc::new(skim)
        }))
    }

    /// Notes that module `m`'s skim gained facts this run
    /// ([`FileSkim::entry`]), so its set's record is written again.
    pub(crate) fn gained(&self, table: &ModuleTable, m: usize) {
        if table.stamps[m].is_some()
            && let Some(record) = &self.records[usize::from(table.modules[m].package)]
        {
            record
                .fresh
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// After the run: records the `depfiles` entry if it was missed, and
    /// says whether it was read (`Some(true)` on a hit), or `None` when the
    /// run skimmed no std module. Writes each source set's record again
    /// when its files changed.
    pub(crate) fn finish(&self, table: &ModuleTable) -> Option<bool> {
        // cost: O(M+P) grouping for M modules and P packages; no scan per package.
        let mut by_package = vec![Vec::new(); self.records.len()];
        for (m, module) in table.modules.iter().enumerate() {
            by_package[usize::from(module.package)].push(m);
        }
        let std_hit = self.std.and_then(|p| {
            let used = by_package[p].iter().any(|&m| self.cells[m].get().is_some());
            let record = self.records[p].as_ref()?;
            used.then(|| record.files(self.store, self.toolchain).is_some())
        });
        for (p, record) in self.records.iter().enumerate() {
            if let Some(record) = record {
                self.record_package(table, &by_package[p], record);
            }
        }
        std_hit
    }

    /// Writes package `p`'s record when this run skimmed a stamped file it
    /// did not hold or a file it holds is gone: each stamped module's skim,
    /// this run's or the old record's for a module the run did not skim.
    /// A module listed without a stamp is left out, so it is read again.
    /// A partial listing keeps the old rows of the files it does not list.
    /// Cost: one write of every stamped file's skim, only on a run that
    /// changed the package's files.
    fn record_package(&self, table: &ModuleTable, modules: &[usize], record: &SourceRecord) {
        let old = record.files(self.store, self.toolchain);
        let mut rows: Vec<(&str, Hash128, &FileSkim)> = Vec::new();
        for &m in modules {
            let Some(stamp) = table.stamps[m] else {
                continue;
            };
            if self.failed[m].load(std::sync::atomic::Ordering::Relaxed) {
                continue;
            }
            let path = table.sources[m].1.as_str();
            let skim = self.cells[m].get().map(|s| &**s).or_else(|| {
                old.and_then(|o| o.get(path))
                    .filter(|(s, _)| *s == stamp)
                    .map(|(_, s)| &**s)
            });
            if let Some(skim) = skim {
                rows.push((path, stamp, skim));
            }
        }
        if record.partial
            && let Some(old) = old
        {
            let listed: hd_base::HashSet<&str> = modules
                .iter()
                .copied()
                .map(|m| table.sources[m].1.as_str())
                .collect();
            rows.extend(
                old.iter()
                    .filter(|(path, _)| !listed.contains(path.as_str()))
                    .map(|(path, (stamp, skim))| (path.as_str(), *stamp, &**skim)),
            );
            rows.sort_stable_by(|a, b| a.0.cmp(b.0));
        }
        let fresh = record.fresh.load(std::sync::atomic::Ordering::Relaxed);
        if !fresh && old.is_some_and(|o| o.len() == rows.len()) {
            return;
        }
        let mut w = Writer::default();
        w.len_of(&rows);
        for (path, stamp, skim) in &rows {
            w.str(path);
            w.hash(*stamp);
            skim.write(&mut w);
        }
        let bytes = hd_cache::encode_entry(
            EntryKind::Depfiles,
            super::LAYOUT,
            record.key,
            self.toolchain,
            0,
            &[(0, 0, &w.bytes)],
        );
        self.store.put(EntryKind::Depfiles, &record.key, &bytes);
    }
}
