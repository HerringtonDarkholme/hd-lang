//! Module skims, cached under each stamped source set, including std.
//! A cold run reads only reached modules; a warm run reuses their skims.

use hd_base::HashMap;
use hd_base::SliceSort as _;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, NotImplemented, Stage};
use hd_cache::{CacheStore, EntryKind};
use hd_project::{ModuleTable, SourceSet};
use hd_syntax::columns::Syntax;

pub use hd_project::file_skim::{EntryFacts, FileSkim};

/// A record's rows: per path, the stamp and the skim.
type RecordRows = HashMap<String, (Hash128, Arc<FileSkim>)>;

/// Where the one parse of a module's file is in a run whose stages keep it
/// ([`FileSkims::parse`]).
#[derive(Default)]
enum Parsed {
    /// No instance has parsed it.
    #[default]
    Not,
    /// An instance parses it now. It waits for nothing meanwhile.
    Running,
    /// The text, and its syntax or the stage's stop, until the module's
    /// parse takes it, which reports the stop.
    Kept(Arc<str>, Box<Result<Syntax, NotImplemented>>),
    /// The module's parse has it.
    Taken,
}

/// A module's file: its parse, and the instance that made it.
#[derive(Default)]
struct FileParse {
    state: Mutex<(Parsed, Option<usize>)>,
    /// Told when the parse is no longer `Running`.
    ended: Condvar,
}

impl FileParse {
    fn lock(&self) -> MutexGuard<'_, (Parsed, Option<usize>)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state once no instance parses the file.
    fn settled(&self) -> MutexGuard<'_, (Parsed, Option<usize>)> {
        self.ended
            .wait_while(self.lock(), |(parsed, _)| matches!(parsed, Parsed::Running))
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, parsed: Parsed, by: Option<usize>) {
        *self.lock() = (parsed, by);
        self.ended.notify_all();
    }
}

/// The parse of a file that this thread's job makes. Dropping it unmade,
/// after a job that failed, lets another have it.
pub(crate) struct Parsing<'a> {
    file: &'a FileParse,
    text: Arc<str>,
    at: usize,
    ended: bool,
}

impl Parsing<'_> {
    /// Keeps the syntax `columns` holds, which the instance made, for the
    /// module's parse and for other instances.
    pub(crate) fn end(mut self, columns: &[u8]) -> Result<(), NotImplemented> {
        let syntax = hd_syntax::columns::read_file(self.text.as_bytes(), columns)
            .map_err(|e| NotImplemented::bug(Stage::Parse, format!("a file does not read: {e}")))?;
        self.ended = true;
        let kept = Parsed::Kept(Arc::clone(&self.text), Box::new(Ok(syntax)));
        self.file.set(kept, Some(self.at));
        Ok(())
    }
}

impl Drop for Parsing<'_> {
    fn drop(&mut self) {
        if !self.ended {
            self.file.set(Parsed::Not, None);
        }
    }
}

/// How a unit's instance gets a file it does not hold.
pub(crate) enum Source<'a> {
    /// It parses the file, and tells the parse back where one is wanted.
    Parse(Option<Parsing<'a>>),
    /// The parse another instance made, as an answer's bytes.
    Columns(Vec<u8>),
    /// The run's `Parse` has it.
    Taken,
}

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
    /// Per module, its file's parse, which the skim makes or whatever
    /// needs it first, so a text is parsed once per run (#2625). `None`
    /// for a tool that parses nothing it skims.
    parses: Option<Vec<FileParse>>,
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
    /// which parses what it skims, `keeps` the parses. The run is on
    /// `threads` threads.
    pub(crate) fn new(
        store: &'a dyn CacheStore,
        toolchain: Hash128,
        std: Option<usize>,
        sources: &[&'a dyn SourceSet],
        modules: usize,
        keeps: bool,
        threads: usize,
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
            parses: keeps.then(|| (0..modules).map(|_| FileParse::default()).collect()),
            failed: (0..modules).map(|_| AtomicBool::new(false)).collect(),
            stages: crate::selfhost::Session::holding(threads),
        }
    }

    /// The syntax of module `m`'s file, whose text is `text`, for the
    /// module's `Parse`, which takes it.
    pub(crate) fn parse(
        &self,
        m: usize,
        text: &Arc<str>,
        path: &str,
    ) -> Result<Syntax, NotImplemented> {
        self.with_syntax(m, text, path, |syntax| (Parsed::Taken, syntax))
    }

    /// `then` of the syntax of module `m`'s file, with what becomes of it.
    /// The file is parsed here unless an instance has parsed it, for its
    /// skim or for a unit.
    fn with_syntax<R>(
        &self,
        m: usize,
        text: &Arc<str>,
        path: &str,
        then: impl FnOnce(Result<Syntax, NotImplemented>) -> (Parsed, R),
    ) -> R {
        let instance = || self.stages.hold(None, None);
        let Some(file) = self.parses.as_ref().map(|parses| &parses[m]) else {
            return then(instance().and_then(|mut i| i.syntax(text, path))).1;
        };
        loop {
            let mut state = file.settled();
            let by = state.1;
            if matches!(&state.0, Parsed::Kept(of, _) if Arc::ptr_eq(of, text))
                && let Parsed::Kept(_, syntax) = std::mem::replace(&mut state.0, Parsed::Running)
            {
                drop(state);
                let (parsed, out) = then(*syntax);
                file.set(parsed, by);
                return out;
            }
            drop(state);
            // The instance first, so that a file which is `Running` waits
            // for nothing.
            let mut instance = match instance() {
                Ok(instance) => instance,
                Err(stop) => return then(Err(stop)).1,
            };
            let Some(mut parsing) = self.parsing(m, text, instance.at) else {
                continue;
            };
            let syntax = instance.syntax(text, path);
            let at = instance.at;
            // Free for the next job, which waits for nothing in `then`.
            drop(instance);
            let (parsed, out) = then(syntax);
            parsing.ended = true;
            file.set(parsed, Some(at));
            return out;
        }
    }

    /// Claims the parse of module `m`'s file for a job in instance `at`,
    /// unless another job has it or its parse is kept.
    fn parsing(&self, m: usize, text: &Arc<str>, at: usize) -> Option<Parsing<'_>> {
        let file = &self.parses.as_ref()?[m];
        let mut state = file.lock();
        let has = match &state.0 {
            Parsed::Running => true,
            Parsed::Kept(of, _) => Arc::ptr_eq(of, text),
            Parsed::Not | Parsed::Taken => false,
        };
        if has {
            return None;
        }
        *state = (Parsed::Running, Some(at));
        Some(Parsing {
            file,
            text: Arc::clone(text),
            at,
            ended: false,
        })
    }

    /// Which instance parsed module `m`'s file.
    pub(crate) fn parsed_by(&self, m: usize) -> Option<usize> {
        self.parses.as_ref()?[m].lock().1
    }

    /// How instance `at`, whose job asks for module `m`'s file, gets it.
    pub(crate) fn source(&self, m: usize, text: &Arc<str>, at: usize) -> Source<'_> {
        let Some(file) = self.parses.as_ref().map(|parses| &parses[m]) else {
            return Source::Parse(None);
        };
        loop {
            match &file.settled().0 {
                Parsed::Kept(of, syntax)
                    if let Ok(syntax) = &**syntax
                        && Arc::ptr_eq(of, text) =>
                {
                    return Source::Columns(crate::selfhost::parsed(|out| {
                        syntax.write_file(text, out);
                    }));
                }
                Parsed::Taken => return Source::Taken,
                Parsed::Not if self.stages.shares() => {}
                // One instance keeps what it parses. A stop ends the run.
                _ => return Source::Parse(None),
            }
            if let Some(parsing) = self.parsing(m, text, at) {
                return Source::Parse(Some(parsing));
            }
        }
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
            let skim = self.with_syntax(m, &text, path, |mut syntax| {
                let skim = if let Ok(syntax) = &mut syntax {
                    let skeleton = std::mem::take(&mut syntax.skeleton);
                    FileSkim::of_syntax(&text, &syntax.lexed, skeleton)
                } else {
                    // The parse reports the stop; the skim holds nothing.
                    self.failed[m].store(true, std::sync::atomic::Ordering::Relaxed);
                    FileSkim::empty()
                };
                (Parsed::Kept(Arc::clone(&text), Box::new(syntax)), skim)
            });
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
