//! The disk store (feature `disk`): ordinary data in immutable per-run
//! packs and a shared index, sharded by key, under `<root>/pack-v3/`; private native
//! code remains in `<root>/<kind>/<shard>/<key>`. See DESIGN.md §5.4 and
//! §5.7.
//! Only this module touches the file system (design-overview §2.2 rule 1).
//!
//! Pack readers take no lock. A separate marker leases a pending pack while
//! its writer runs; the writer lock covers index commits only, never a
//! directory walk or a pack copy. Every addressed range remains an
//! unchanged HDCE frame. Last-use marks are per entry, at most once an
//! hour, and compaction preserves them. The index and physical pack bytes
//! count toward the cap.
//! A command's settlement is O(entries written and marked) and never
//! walks (#1932). A total over the cap or unknown asks for a collection,
//! which runs at most once per [`GC_INTERVAL`] under `<root>/gc`'s lock,
//! detached when the caller installs a spawner, and evicts to 90%.
//! GC follows no links and deletes only recognized managed file names.
//! Private Clpack data, the only loose kind, is measured only by a
//! collection: a command that writes one asks for a collection, so loose
//! bytes may pass the cap by one [`GC_INTERVAL`]'s writes (#2672).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use hd_base::Hash128;

use crate::store::{CacheStore, EntryKind, EntryStat, plan_eviction, shard_of};

/// What this thread's stores did to the file system, for the cost tests
/// (Cost Model: a warm run's work does not grow with the cache). Counted
/// in test builds only; elsewhere [`count!`] expands to nothing.
#[cfg(test)]
mod cost {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(super) struct Counts {
        /// `read_dir` calls.
        pub dirs_listed: u64,
        /// Entries those calls yielded.
        pub entries_listed: u64,
        /// Bytes read from the packed index, headers included.
        pub index_read: u64,
        /// Bytes written to the packed index.
        pub index_written: u64,
        /// Pack files opened for reading.
        pub packs_opened: u64,
        /// Frames and payload bytes copied by pack merges.
        pub merge_frames: u64,
        pub merge_bytes: u64,
        /// Walks of the whole pack namespace: a collection makes two.
        pub walks: u64,
        /// Times a shard's writer lock was taken.
        pub writer_locks: u64,
        /// Times one was taken only after waiting for another holder.
        pub lock_waits: u64,
        /// Misses that waited for another run's claim.
        pub claim_waits: u64,
        /// Run-membership probes: one per claimable miss while alone.
        pub run_probes: u64,
        /// Times a lone run took the `solo` lock: once per run.
        pub solo_locks: u64,
        /// Joining runs that waited for a lone run to claim its misses.
        pub solo_waits: u64,
        /// A lone run's misses claimed when it found other runs.
        pub lone_claims: u64,
        /// Lone notes visited in the one-time transition to claims.
        pub lone_transfers: u64,
        /// Polls of a bounded cross-process wait, after its first try.
        pub wait_polls: u64,
        /// Waits that reached their deadline with no progress from the
        /// holder: the waiter computed the entry itself and logged it.
        pub stalls: u64,
        /// Contested misses a task computed instead of waiting, because a
        /// task suspended below it on the thread holds a claim.
        pub claim_nested: u64,
        /// Shard logs a reader read, each a view of its shard.
        pub views_read: u64,
        /// Index files written whole: pages, heads, pack tables, logs.
        pub index_files: u64,
        /// Index page files read.
        pub pages_read: u64,
        /// Index rows decoded or encoded.
        pub rows_visited: u64,
        /// Packs a settlement over the cap removed, least recently used
        /// first.
        pub packs_evicted: u64,
        /// Packs a read marked used, renewing their mtime.
        pub packs_marked: u64,
    }

    thread_local! {
        static COUNTS: Cell<Counts> = Cell::new(Counts::default());
    }

    pub(super) fn add(f: impl FnOnce(&mut Counts)) {
        COUNTS.with(|c| {
            let mut counts = c.get();
            f(&mut counts);
            c.set(counts);
        });
    }

    /// This thread's counts since the last call, which resets them.
    pub(super) fn take() -> Counts {
        COUNTS.with(Cell::take)
    }
}

/// Adds `n` to this thread's cost counter `field` in a test build.
macro_rules! count {
    ($field:ident, $n:expr) => {
        #[cfg(test)]
        cost::add(|c| c.$field += u64::try_from($n).unwrap_or(u64::MAX));
    };
}

/// The default size cap of the compiled entries, 10 GiB (`cli.cache.obj.cap`).
pub const DEFAULT_CAP: u64 = 10 << 30;

/// The open-file budget of a process that sets none: a quarter of macOS's
/// default soft limit of 256 descriptors.
const DEFAULT_OPEN_FILES: usize = 64;

/// The packs and segments every store of this process may hold open
/// together ([`set_open_file_budget`]).
static OPEN_FILES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(DEFAULT_OPEN_FILES);

/// Sets how many packs and segments the stores of this process hold open
/// together, at least one (DESIGN.md §5.4). A command sets it from its
/// open-file limit before it opens a store, leaving the rest of the
/// limit to the program; a store at the budget closes its least recently
/// used file before it opens another.
pub fn set_open_file_budget(files: usize) {
    OPEN_FILES.store(files.max(1), std::sync::atomic::Ordering::Relaxed);
}

/// The budget [`set_open_file_budget`] set.
fn open_file_budget() -> usize {
    OPEN_FILES.load(std::sync::atomic::Ordering::Relaxed)
}

/// How often automatic collection may run (#1932), as cargo's automatic
/// cache GC runs at most once per `gc.auto.frequency`. A smaller cap than
/// the last collection's collects again sooner.
pub const GC_INTERVAL: Duration = Duration::from_hours(1);

/// The sleeps between polls of a cross-process wait in the claim protocol,
/// in milliseconds: the busy handler of `SQLite` (`sqliteDefaultBusyCallback`,
/// `src/main.c`), whose last step repeats. A free lock is seen within 1 ms
/// of a short wait and within 100 ms of a long one.
const WAIT_STEPS_MS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];

/// How long a run waits for another run that shows no progress before it
/// computes the entry itself (#2056): a bounded duplicate, never a hang.
/// The holder may be blocked on this very run, as `hd test` is on the test
/// child it starts. Priced against an entry: waiting longer than computing
/// the entry costs only pays when the holder is about to finish, so the
/// deadline is the largest entry's time with headroom for a loaded CI
/// machine. A whole cold `hd check` of a std-using program takes 65 ms, and
/// of the race programs 0.3 s; one entry is part of that. 1 s is 19 polls
/// of [`WAIT_STEPS_MS`] (328 ms over the first 12, then 100 ms steps), and
/// a run waits it out at most once: after a stall it waits for no run.
pub(crate) const WAIT_DEADLINE: Duration = Duration::from_secs(1);

/// The last collection's start, in Unix seconds, and its cap, under
/// `<root>/gc`, whose lock one collector holds.
const GC: &str = "gc";
const GC_MAGIC: &[u8; 8] = b"HDGCRUN1";
const GC_LEN: usize = 24;

/// An entry used again within this age keeps its mtime.
const USE_MARK_AGE: Duration = Duration::from_hours(1);

const SHARDS: usize = 256;

/// The disk store over one `obj` directory.
pub struct DiskStore {
    root: PathBuf,
    packed: packed::Store,
    cap: u64,
    /// Set by a publish of a loose (`clpack`) entry: the drop then asks
    /// for a collection, which measures the loose store.
    wrote_loose: AtomicBool,
    /// Set by the first failed publish; the store writes nothing after it.
    write_failed: AtomicBool,
    /// Told of the first failed publish, with the store's root (§5.4).
    on_write_failure: Option<fn(&Path, &std::io::Error)>,
    /// Asked to collect `root` elsewhere when a collection is due; without
    /// one the dropping store collects itself.
    on_collection_due: Option<fn(&Path)>,
}

/// What [`DiskStore::collect`] found and left, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Collected {
    pub before: u64,
    pub after: u64,
}

/// One indexed data entry, as [`DiskStore::index_entries`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedEntry {
    pub kind: EntryKind,
    pub key: Hash128,
    /// The pack file that holds it.
    pub pack: PathBuf,
    /// The pack's length when the index was read, `None` when it was
    /// missing; the pack may go after the publication lock is released.
    pub pack_len: Option<u64>,
    pub offset: u64,
    pub len: u64,
    /// Last use, in Unix seconds.
    pub used: u64,
}

impl DiskStore {
    /// Locations of folded index pages under a store root. Logs and
    /// locks live beside these directories. Does no I/O.
    pub fn folded_index_dirs(root: &Path) -> impl Iterator<Item = PathBuf> {
        let packed = root.join(packed::NAMESPACE);
        (0..packed::SHARDS).map(move |shard| packed::index_dir(&packed, shard))
    }

    /// A store over `root` with the default cap.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            packed: packed::Store::new(&root),
            root,
            cap: DEFAULT_CAP,
            wrote_loose: AtomicBool::new(false),
            write_failed: AtomicBool::new(false),
            on_write_failure: None,
            on_collection_due: None,
        }
    }

    /// The same store, calling `spawn` with its root, instead of
    /// collecting itself, when its drop finds a collection due. The CLI
    /// starts a detached `hd cache gc` this way, so no command waits for
    /// a walk (#1932).
    #[must_use]
    pub fn on_collection_due(mut self, spawn: fn(&Path)) -> Self {
        self.on_collection_due = Some(spawn);
        self
    }

    /// The same store, calling `warn` on its first failed publish, such as
    /// one to a read-only or full disk. The run continues uncached
    /// (`crates/hd_cache/DESIGN.md` §5.4).
    #[must_use]
    pub fn on_write_failure(mut self, warn: fn(&Path, &std::io::Error)) -> Self {
        self.on_write_failure = Some(warn);
        self
    }

    /// The same store with the size cap `cap` in bytes.
    #[must_use]
    pub fn with_cap(mut self, cap: u64) -> Self {
        self.cap = cap;
        self
    }

    /// The same store, claiming the entries it misses beside other runs
    /// (#1932). The caller publishes a claimed entry as soon as it puts it,
    /// as `DeferredStore` does through [`CacheStore::wanted`]; a caller
    /// that keeps puts back, such as an `OverlayStore`, must not claim.
    #[must_use]
    pub fn with_claims(mut self) -> Self {
        self.packed.claiming = true;
        self
    }

    /// The same store, keeping a record of where each entry this run
    /// reads or writes lies, under `name`, and reading the last run's
    /// first (#3342): a warm run then reads index pages only for the keys
    /// it did not use last time. `name` is the caller's, the same for each
    /// run of one command in one place.
    #[must_use]
    pub fn with_record(mut self, name: Hash128) -> Self {
        self.packed.with_record(name);
        self
    }

    /// The store's directory. The Windows code cache checks its owner and
    /// DACL (`hd_run_wasmtime::code_cache`, `cfg(windows)`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A legacy/private entry's path; ordinary data is addressed by the
    /// packed index, so a logical data entry has no independent file path.
    #[must_use]
    pub fn path(&self, kind: EntryKind, key: &Hash128) -> PathBuf {
        self.root
            .join(kind.as_str())
            .join(format!("{:02x}", shard_of(*key)))
            .join(format!("{:032x}", key.0))
    }

    fn budget(&self) -> u64 {
        self.cap / SHARDS as u64
    }

    /// Every indexed data entry with its pack's length, both read under
    /// the publication lock. It reads the whole index: for tests and tools,
    /// never a command.
    #[doc(hidden)]
    #[must_use]
    pub fn index_entries(&self) -> Vec<IndexedEntry> {
        self.packed.entries()
    }

    /// Sets an indexed entry's last use to `unix_secs`, as a hit then
    /// would have; false when it is not indexed. For tests.
    #[doc(hidden)]
    pub fn set_last_use(&self, kind: EntryKind, key: &Hash128, unix_secs: u64) -> bool {
        self.packed.set_used(kind, key, unix_secs).unwrap_or(false)
    }

    /// `hd cache gc` (`cli.cache.gc`): collects now, with no time bound,
    /// after any collection another process is running.
    pub fn collect(&self) -> std::io::Result<Collected> {
        let claim = self.gc_file().and_then(|file| {
            file.lock().ok()?;
            Some(file)
        });
        if let Some(mut file) = claim {
            self.claim(&mut file);
            self.collect_now(false)
        } else {
            self.collect_now(false)
        }
    }

    /// The collection: every loose shard, then the packed store under
    /// the cap the loose bytes leave. Automatic collection tolerates an
    /// unreadable loose store, counting none of it; `hd cache gc` reports
    /// it before reclaiming packed data.
    fn collect_now(&self, automatic: bool) -> std::io::Result<Collected> {
        let loose = match self.clean() {
            Ok(loose) => loose,
            Err(_) if automatic => Collected {
                before: 0,
                after: 0,
            },
            Err(error) => return Err(error),
        };
        Ok(
            match self.packed.collect(self.cap.saturating_sub(loose.after)) {
                Ok(packed) => Collected {
                    before: loose.before.saturating_add(packed.before),
                    after: loose.after.saturating_add(packed.after),
                },
                // A collection that fails reports the bytes it left; one
                // that cannot take the writer lock removed none.
                Err(error) => {
                    self.warn(&error);
                    let left = loose.after.saturating_add(self.packed.bytes());
                    Collected {
                        before: left.max(loose.before),
                        after: left,
                    }
                }
            },
        )
    }

    /// `<root>/gc`, opened for its lock; `None` when the root is no
    /// directory, so a collection of a missing cache creates nothing.
    fn gc_file(&self) -> Option<LockFile> {
        if !self.root.is_dir() {
            return None;
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(GC))
            .ok()
            .map(LockFile)
    }

    /// The last collection's start, in Unix seconds, and its cap, as
    /// `<root>/gc` holds them; `None` for a torn or foreign record.
    fn record(mut file: impl Read) -> Option<(u64, u64)> {
        let mut bytes = Vec::with_capacity(GC_LEN);
        if file
            .by_ref()
            .take(u64::try_from(GC_LEN + 1).expect("small"))
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() != GC_LEN
            || &bytes[..8] != GC_MAGIC
        {
            return None;
        }
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"));
        Some((word(8), word(16)))
    }

    /// Whether the last collection, as `<root>/gc` holds it, still covers
    /// this store: it started less than [`GC_INTERVAL`] ago, under a cap
    /// no smaller than this one. A missing, torn or foreign record, or one
    /// from the future, does not.
    fn covered(&self, file: impl Read) -> bool {
        Self::record(file).is_some_and(|(at, cap)| {
            let now = unix_now();
            at <= now && now - at < GC_INTERVAL.as_secs() && self.cap >= cap
        })
    }

    /// The cap of the last collection that started, read from `<root>/gc`
    /// without its lock; `None` before any. A collector records it under
    /// the lock before it collects, so a test that sees its cap here can
    /// [`wait_for_collection`](Self::wait_for_collection) for the end of
    /// a detached collection without racing its start.
    #[doc(hidden)]
    #[must_use]
    pub fn last_collection_cap(&self) -> Option<u64> {
        let file = File::open(self.root.join(GC)).ok()?;
        Self::record(file).map(|(_, cap)| cap)
    }

    /// Blocks until no process holds `<root>/gc`'s lock, that is until the
    /// collection running now ends; for tests. Never call it before the
    /// collection records its start: holding the lock first makes a
    /// detached collector give up.
    #[doc(hidden)]
    pub fn wait_for_collection(&self) -> std::io::Result<()> {
        LockFile(File::open(self.root.join(GC))?).lock()
    }

    /// Records that a collection with this store's cap starts now.
    fn claim(&self, file: &mut File) {
        let mut bytes = Vec::with_capacity(GC_LEN);
        bytes.extend_from_slice(GC_MAGIC);
        bytes.extend_from_slice(&unix_now().to_le_bytes());
        bytes.extend_from_slice(&self.cap.to_le_bytes());
        let _ = file
            .seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(&bytes))
            .and_then(|()| file.set_len(GC_LEN as u64));
    }

    /// Automatic collection (#1932): at most once per [`GC_INTERVAL`], or
    /// sooner under a smaller cap, and never waiting for another process
    /// that is collecting. With a spawner installed it only asks for one,
    /// so the command itself never walks.
    fn collect_if_due(&self) {
        // cost: one 24-byte read when collection is requested.
        if std::fs::File::open(self.root.join(GC)).is_ok_and(|file| self.covered(file)) {
            return;
        }
        if let Some(spawn) = self.on_collection_due {
            // cost: one detached process per interval at most; the
            // command does not wait for it.
            spawn(&self.root);
            return;
        }
        self.collect_due();
    }

    /// Even a cache below the cap can contain obsolete toolchains.
    /// A full collection timestamps the GC record. Before the first one,
    /// the index directory dates the creation of the last shard.
    /// One metadata lookup (two before the first GC), no directory walk.
    fn aging_due(&self) -> bool {
        let (meta, interval) = if let Ok(meta) = std::fs::metadata(self.root.join(GC)) {
            (meta, Duration::from_hours(7 * 24))
        } else {
            let Ok(meta) = std::fs::metadata(self.root.join(packed::NAMESPACE).join("index"))
            else {
                return false;
            };
            (meta, packed::RETENTION)
        };
        meta.modified()
            .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > interval))
    }

    /// Collects when no other process is collecting and no collection
    /// covers this store; what a detached `hd cache gc` runs for a command
    /// that asked for one.
    pub fn collect_due(&self) {
        let Some(mut file) = self.gc_file() else {
            return;
        };
        if file.try_lock().is_err() || self.covered(&mut *file) {
            return;
        }
        self.claim(&mut file);
        let _ = self.collect_now(true);
    }

    /// Cleans every loose shard, each down to 90% of its budget when it is
    /// over it: the loose bytes before and after.
    fn clean(&self) -> std::io::Result<Collected> {
        let budget = self.budget();
        let mut total = Collected {
            before: 0,
            after: 0,
        };
        if !self.root.try_exists()? {
            return Ok(total);
        }
        for shard in 0..=u8::MAX {
            let (before, after) = self.clean_shard(shard, budget)?;
            total.before = total.before.saturating_add(before);
            total.after = total.after.saturating_add(after);
        }
        Ok(total)
    }

    /// The entries of one loose shard, with their total size.
    fn scan(&self, shard: u8) -> std::io::Result<(u64, Vec<EntryStat>)> {
        let mut out = Vec::new();
        for kind in [EntryKind::Clpack] {
            let kind_dir = self.root.join(kind.as_str());
            if !managed_dir(&kind_dir)? {
                continue;
            }
            let dir = kind_dir.join(format!("{shard:02x}"));
            if !managed_dir(&dir)? {
                continue;
            }
            // cost: only a collection lists a shard's entries.
            let list = std::fs::read_dir(&dir)?;
            count!(dirs_listed, 1);
            for e in list {
                let e = e?;
                count!(entries_listed, 1);
                let Some(key) = e.file_name().to_str().and_then(parse_key) else {
                    continue;
                };
                // `DirEntry::metadata` does not follow a symbolic link.
                let meta = e.metadata()?;
                if shard_of(key) != shard || !meta.file_type().is_file() {
                    continue;
                }
                out.push(EntryStat {
                    kind,
                    key,
                    bytes: meta.len(),
                    mtime_s: mtime_s(&meta),
                });
            }
        }
        Ok((out.iter().map(|e| e.bytes).sum(), out))
    }

    /// Scans one shard and evicts its oldest entries when it is over
    /// `budget`: its size before and after.
    fn clean_shard(&self, shard: u8, budget: u64) -> std::io::Result<(u64, u64)> {
        let (before, entries) = self.scan(shard)?;
        let mut after = before;
        for e in plan_eviction(&entries, budget) {
            // A file another process removed first, or one in use on
            // Windows, is skipped.
            if std::fs::remove_file(self.path(e.kind, &e.key)).is_ok() {
                after -= e.bytes;
            }
        }
        Ok((before, after))
    }
}

impl Drop for DiskStore {
    /// A command's settlement: O(entries written and marked), no walk
    /// (#1932). A packed total over the cap or unknown, or a loose entry
    /// written or an age sweep due, asks for a collection. Loose bytes are known only to a
    /// collection, so they may pass the cap by an interval's writes.
    fn drop(&mut self) {
        // Runs waiting for this one's claims compute what it left.
        self.packed.release_all();
        self.packed.write_record();
        let mut wanted = self.wrote_loose.load(Ordering::Relaxed);
        if self.packed.was_used() {
            match self.packed.settle(self.cap) {
                Ok(over) => wanted |= over || self.aging_due(),
                Err(error) => self.warn(&error),
            }
        }
        if wanted {
            self.collect_if_due();
        }
    }
}

impl DiskStore {
    /// Reads an entry whose open file `accept`s, marking its use. A
    /// missing, vanished, refused or unreadable entry is a miss.
    fn read(
        &self,
        kind: EntryKind,
        key: &Hash128,
        accept: impl FnOnce(&Path, &File, &std::fs::Metadata) -> bool,
    ) -> Option<Arc<[u8]>> {
        let path = self.path(kind, key);
        let mut file = File::open(&path).ok()?;
        let meta = file.metadata().ok()?;
        if !accept(&path, &file, &meta) {
            return None;
        }
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        file.read_to_end(&mut bytes).ok()?;
        if stale(&meta) {
            mark_used(&path);
        }
        Some(Arc::from(bytes))
    }

    /// Publishes an entry by write-then-rename, the temporary file made by
    /// `create`. A failed publish is reported once and turns later puts
    /// off, so the run continues uncached (§5.4).
    fn publish(
        &self,
        kind: EntryKind,
        key: &Hash128,
        bytes: &[u8],
        create: impl FnOnce(&Path) -> std::io::Result<File>,
    ) {
        /// Tells apart the temporary files of one process's threads.
        static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
        self.wrote_loose.store(true, Ordering::Relaxed);
        if self.write_failed.load(Ordering::Relaxed) {
            return;
        }
        let path = self.path(kind, key);
        let tmp = path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        let publish = || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let written = create(&tmp).and_then(|mut file| file.write_all(bytes));
            if let Err(e) = written {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
            // A lost publication race is no failure. On Windows an open
            // destination may prevent replacement.
            let renamed = std::fs::rename(&tmp, &path)
                .or_else(|error| if path.is_file() { Ok(()) } else { Err(error) });
            let _ = std::fs::remove_file(&tmp);
            renamed
        };
        if let Err(e) = publish()
            && !self.write_failed.swap(true, Ordering::Relaxed)
            && let Some(warn) = self.on_write_failure
        {
            warn(&self.root, &e);
        }
    }

    /// Reads a private entry: one that holds native code, such as a
    /// `clpack` (docs/compiler/engines-and-test-runner.md §18.2). Only a
    /// regular file at the entry's path, no symbolic link, owned by
    /// `owner` (the reader's user ID), with one link and mode 0600 (no
    /// permission for group or others), is read. No other user can plant or change one,
    /// whoever can write the directories above it.
    #[cfg(unix)]
    pub fn get_private(&self, kind: EntryKind, key: &Hash128, owner: u32) -> Option<Arc<[u8]>> {
        use std::os::unix::fs::MetadataExt;
        self.read(kind, key, |path, _, meta| {
            // The path names the opened file itself, not a link to it.
            let named = std::fs::symlink_metadata(path).is_ok_and(|m| {
                m.file_type().is_file() && m.dev() == meta.dev() && m.ino() == meta.ino()
            });
            named
                && meta.file_type().is_file()
                && meta.uid() == owner
                && meta.nlink() == 1
                && meta.mode() & 0o777 == 0o600
        })
    }

    /// Publishes a private entry, readable and writable by its owner only
    /// (mode 0600). The temporary file is created new, never opened
    /// through a link.
    #[cfg(unix)]
    pub fn put_private(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        use std::os::unix::fs::OpenOptionsExt;
        self.publish(kind, key, bytes, |tmp| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(tmp)
        });
    }

    /// Reads a private entry where ownership is an ACL the standard library
    /// cannot read (Windows): a regular file at the entry's path, no
    /// symbolic link, whose open handle `owned_alone` accepts.
    #[cfg(windows)]
    pub fn get_private(
        &self,
        kind: EntryKind,
        key: &Hash128,
        owned_alone: impl FnOnce(&File) -> bool,
    ) -> Option<Arc<[u8]>> {
        self.read(kind, key, |path, file, meta| {
            std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
                && meta.file_type().is_file()
                && owned_alone(file)
        })
    }

    /// Publishes a private entry through a temporary file that `create`
    /// makes new and owner-only (Windows: an owner and a protected DACL).
    #[cfg(windows)]
    pub fn put_private(
        &self,
        kind: EntryKind,
        key: &Hash128,
        bytes: &[u8],
        create: impl FnOnce(&Path) -> std::io::Result<File>,
    ) {
        self.publish(kind, key, bytes, create);
    }
}

impl CacheStore for DiskStore {
    /// A missing, corrupt, vanished or unreadable entry is a miss.
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if kind == EntryKind::Clpack {
            self.read(kind, key, |_, _, _| true)
        } else {
            self.packed.get_or_claim(kind, key)
        }
    }

    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        if kind == EntryKind::Clpack {
            self.publish(kind, key, bytes, |tmp| File::create(tmp));
        } else {
            self.put_many(&[(kind, *key, Arc::from(bytes))]);
        }
    }

    fn put_many(&self, entries: &[(EntryKind, Hash128, Arc<[u8]>)]) {
        if self.write_failed.load(Ordering::Relaxed) {
            return;
        }
        if entries
            .iter()
            .any(|(kind, _, _)| *kind == EntryKind::Clpack)
        {
            for (kind, key, bytes) in entries {
                self.put(*kind, key, bytes);
            }
        } else if let Err(error) = self.packed.publish(entries) {
            self.warn(&error);
        } else {
            // Runs waiting for these entries read them now.
            self.packed
                .release(entries.iter().map(|(kind, key, _)| (*kind as u16, key.0)));
        }
    }

    fn wanted(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.packed.put_wanted(kind, key)
    }

    fn flush_requested(&self) -> bool {
        self.packed.flush_requested()
    }

    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if kind == EntryKind::Clpack {
            self.read(kind, key, |_, _, _| true)
        } else {
            self.packed.get_or_claim_any(kind, key, true)
        }
    }

    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        self.packed.abandon(kind, key);
    }

    fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.packed.held(kind, key)
    }

    fn touch(&self, kind: EntryKind, key: &Hash128) {
        if kind == EntryKind::Clpack {
            self.touch_loose(kind, key);
        } else {
            self.packed.touch(kind, key);
        }
    }
}

impl DiskStore {
    #[cfg(test)]
    fn put_loose(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        self.publish(kind, key, bytes, |path| File::create(path));
    }
    #[cfg(test)]
    fn get_loose(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.read(kind, key, |_, _, _| true)
    }

    fn touch_loose(&self, kind: EntryKind, key: &Hash128) {
        let path = self.path(kind, key);
        if std::fs::metadata(&path).is_ok_and(|m| stale(&m)) {
            mark_used(&path);
        }
    }

    fn warn(&self, error: &std::io::Error) {
        if !self.write_failed.swap(true, Ordering::Relaxed)
            && let Some(warn) = self.on_write_failure
        {
            warn(&self.root, error);
        }
    }
}

/// An entry whose mtime is more than [`USE_MARK_AGE`] old.
fn stale(meta: &std::fs::Metadata) -> bool {
    stale_by(meta, USE_MARK_AGE)
}

/// A file whose mtime is more than `age` old.
fn stale_by(meta: &std::fs::Metadata, age: Duration) -> bool {
    meta.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|elapsed| elapsed > age)
}

/// Sets an existing entry's mtime to now; never creates one.
fn mark_used(path: &Path) {
    if let Ok(f) = OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn mtime_s(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Missing and foreign entries are outside the managed namespace; an
/// unreadable directory is an incomplete inventory, not an empty one.
fn managed_dir(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_dir()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// A file name of exactly 32 lowercase hex digits, as [`DiskStore::path`]
/// writes it.
fn parse_key(name: &str) -> Option<Hash128> {
    (name.len() == 32 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| u128::from_str_radix(name, 16).ok().map(Hash128))
        .flatten()
}

/// A locked file, and the workspace's only caller of std's file locks,
/// which are disallowed everywhere else (clippy.toml). Dropping it
/// unlocks before the close. A child that any thread spawns shares every
/// open file from its fork to its exec, and a lock (`flock` on Unix)
/// belongs to the open file, so a lock released by its close alone stays
/// held until that child execs. An unlock releases it at once, whatever
/// copies exist (#2055).
/// cost: one unlock call per drop, beside the close it precedes.
pub struct LockFile(File);

#[expect(
    clippy::disallowed_methods,
    reason = "the one place that calls std's file locks"
)]
impl LockFile {
    pub fn lock(&self) -> std::io::Result<()> {
        self.0.lock()
    }
    pub fn lock_shared(&self) -> std::io::Result<()> {
        self.0.lock_shared()
    }
    pub fn try_lock(&self) -> Result<(), std::fs::TryLockError> {
        self.0.try_lock()
    }
    pub fn try_lock_shared(&self) -> Result<(), std::fs::TryLockError> {
        self.0.try_lock_shared()
    }
}

impl From<File> for LockFile {
    fn from(file: File) -> Self {
        Self(file)
    }
}

impl std::ops::Deref for LockFile {
    type Target = File;
    fn deref(&self) -> &File {
        &self.0
    }
}

impl std::ops::DerefMut for LockFile {
    fn deref_mut(&mut self) -> &mut File {
        &mut self.0
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Immutable data packs and a paged index (DESIGN.md §5.4). The index is a
/// linear hash table per shard in `pack-v3/index/<shard>/`: a fixed head holds the level and
/// split pointer, and each bucket is one page file, so a lookup reads one
/// page and a write rewrites only the pages it changes. A pack's exclusive
/// file lock leases it until publication, or until its writer dies.
mod packed {
    use hd_base::SliceSort as _;
    use std::collections::btree_map::Entry as Slot;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::SystemTime;

    use hd_base::{Hash128, StableHasher};

    #[cfg(test)]
    use super::cost;
    use super::{
        Collected, EntryKind, IndexedEntry, LockFile, USE_MARK_AGE, is_real_dir, parse_key,
        unix_now,
    };

    /// The namespace of this format. The index is sharded by key (#1932),
    /// Version 3 moves writer exclusion off readable logs: old version 2
    /// writers must not share the new lock protocol. GC retires old data.
    pub(super) const NAMESPACE: &str = "pack-v3";
    /// Index shards, each with its own lock, by a key's top four bits.
    pub(super) const SHARDS: u8 = 16;

    pub(super) fn index_dir(root: &Path, shard: u8) -> PathBuf {
        root.join("index").join(format!("{shard:x}"))
    }
    /// The `stalls` log's size at which it starts over: about 600 lines,
    /// one per stalled run.
    const STALL_LOG_CAP: u64 = 64 << 10;
    const PAGE_MAGIC: &[u8; 8] = b"HDPAGE02";
    /// A run record's magic ([`Record`]).
    const RECORD_MAGIC: &[u8; 8] = b"HDRUNRC1";
    /// The kinds a run record holds (#3342): each one's bytes are fixed by
    /// its key, or its reader checks them against the run's own inputs, so
    /// a location another run has since replaced under the key costs a
    /// recompute, never wrong output.
    ///
    /// | kind | why a stale location is safe |
    /// | --- | --- |
    /// | `check`, `uses`, `lint` | keyed by the module's sources and the interfaces it reads |
    /// | `graph` | keyed by the rows and coherence inputs it holds |
    /// | `parse` | an empty marker under the file's content key |
    /// | `link` | keyed by every module's check entry, or the toolchain's std |
    /// | `depfiles` | a package result and a caller's result are keyed by content stamps; a source record holds each file's stamp, and a skim whose stamp differs is skimmed again |
    /// | `owned` | its reader checks the bodies and declarations it recorded (`own::owned_from`, the release ask log) |
    /// | `unit` | its reader checks the reads and summaries it recorded |
    /// | `scans` | its reader checks what the owned form it stands beside was made from, and the bodies it recorded |
    /// | `loans` | its reader checks every answer an entry read |
    ///
    /// `iface` has no reader or writer, and `clpack` is a loose file.
    const RECORDED: [EntryKind; 11] = [
        EntryKind::Check,
        EntryKind::Uses,
        EntryKind::Lint,
        EntryKind::Graph,
        EntryKind::Parse,
        EntryKind::Link,
        EntryKind::Depfiles,
        EntryKind::Owned,
        EntryKind::Unit,
        EntryKind::Loans,
        EntryKind::Scans,
    ];

    fn recorded(kind: u16) -> bool {
        RECORDED.iter().any(|&k| k as u16 == kind)
    }

    /// A run record (#3342): where each entry the last run of one command
    /// in one directory read or wrote lies, by key, as rustc's on-disk
    /// query cache keeps each result's position in one index
    /// (`OnDiskCache::query_result_index`) and ninja loads its deps log
    /// once per build. A lookup the record answers reads no index page and
    /// takes no shard lock, so a warm run opens index pages only for the
    /// keys it did not read last time: the changed units. Without it a
    /// warm run's keys, spread over the index's buckets, read a page per
    /// bucket, and the buckets grow with every entry the cache holds,
    /// other toolchains' included.
    ///
    /// A recorded location stays valid while its pack lives: packs are
    /// immutable, rows never move into an existing pack, and a frame is
    /// readable once its row committed. A pack a merge or collection
    /// removed is a miss of the record, and the index answers. A key
    /// another run wrote again lies elsewhere now; the record still reads
    /// the old bytes, which [`RECORDED`] admits only for kinds where that
    /// costs a recompute. Cost: one read of the record, its rows decoded
    /// once; one write at settlement when the run's set differs from it.
    pub(super) struct Record {
        dir: PathBuf,
        name: String,
        /// The shard whose running total counts the record's bytes
        /// ([`shard_of`] of its name), as a pack's home shard counts its.
        shard: u8,
        /// The record the last run left, read on the first lookup.
        loaded: std::sync::OnceLock<Entries>,
        /// Each key this run read or published, with its location.
        seen: Mutex<Entries>,
    }

    impl Record {
        fn loaded(&self) -> &Entries {
            self.loaded.get_or_init(|| {
                let path = self.dir.join(&self.name);
                // A record in use is marked so, as a pack is
                // ([`Store::mark_pack`]): a collection removes those no run
                // used for [`RECORD_AGE`].
                if let Ok(file) = File::options().write(true).open(&path)
                    && file
                        .metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t.elapsed().is_ok_and(|d| d > USE_MARK_AGE))
                {
                    let _ = file.set_modified(SystemTime::now());
                }
                read_small(&path, MAX_INDEX)
                    .ok()
                    .flatten()
                    .and_then(|bytes| unframe(*RECORD_MAGIC, &bytes, record_len).ok())
                    .map_or_else(Entries::new, |(rows, _)| rows)
            })
        }

        fn seen(&self) -> MutexGuard<'_, Entries> {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    }

    /// How long a run record no run used stays: a collection removes it
    /// after, so records of commands no longer run do not pile up.
    const RECORD_AGE: std::time::Duration = std::time::Duration::from_hours(7 * 24);

    /// A month without a hit expires a toolchain, or one program's
    /// replaceable data even when its compiler is still in use.
    pub(super) const RETENTION: std::time::Duration = std::time::Duration::from_hours(30 * 24);

    /// A run record's length for `count` rows.
    fn record_len(count: usize) -> Option<usize> {
        count.checked_mul(ROW)?.checked_add(HEADER)
    }
    const HEAD_MAGIC: &[u8; 8] = b"HDHEAD01";
    const TABLE_MAGIC: &[u8; 8] = b"HDPKTB01";
    const FOOT_MAGIC: &[u8; 8] = b"HDFOOT01";
    const HEADER: usize = 32;
    const ROW: usize = 58;
    /// Rows per page: the 32-byte header and 70 rows fill 4,092 bytes.
    /// At 35 rows per bucket on average, a bucket not yet split this round
    /// holds up to twice that, still one page.
    const SLOTS: usize = 70;
    /// A bucket split follows when the rows exceed this many per bucket,
    /// a merge when they fall under half of it.
    const LOAD: u64 = 35;
    const MAX_LEVEL: u32 = 24;
    const HEAD_LEN: usize = 64;
    const TABLE_ROW: usize = 24;
    const FOOT_ROW: usize = 34;
    const MAX_INDEX: usize = 64 * 1024 * 1024;
    const MAX_ENTRY: u64 = 64 * 1024 * 1024;
    /// Tracked packs of one power-of-two size class merge into one pack
    /// once there are this many.
    const FANOUT: usize = 4;
    /// A pack this large is never merged; compaction still reclaims it.
    /// One merge copies at most `FANOUT` times this.
    const FULL: u64 = 8 << 20;
    const LOG_MAGIC: &[u8; 8] = b"HDLOG001";
    /// A log header: magic, epoch, a head copy, the total, a checksum.
    const LOG_HEADER: usize = 112;
    /// A record batch's header: its op count and their checksum.
    const LOG_FRAME: usize = 20;
    /// One op: a tag and a page row.
    const OP: usize = 1 + ROW;
    /// A shard's log is folded into its pages once its records pass this
    /// many bytes, about one page: a reader reads at most that much more
    /// than the head it replaced.
    const FOLD_AT: u64 = 4096;
    const SEG_MAGIC: &[u8; 8] = b"HDSEG001";
    /// A segment's directory entry: its bucket's first and end op, a checksum.
    const SEG_ENTRY: usize = 16;
    /// A fold rewrites up to one page per bucket, so it waits until the
    /// rows it applies reach at least this many per bucket; until then a
    /// full log spills into a segment (#2458). A fold then writes at most one
    /// page per this many changed rows, as a cold publication fills a page
    /// per [`LOAD`] rows, at any index size. Shard `s` waits for
    /// `SPILL_RATIO * (1 + s / SHARDS)` rows per bucket: shards that grow
    /// together fold in different publications, not all in one.
    const SPILL_RATIO: u64 = LOAD;
    type Key = (u16, u128);
    type Entries = BTreeMap<Key, Location>;
    type Batch = [(EntryKind, Hash128, Arc<[u8]>)];
    /// Footer rows: key, offset and length of each frame in a pack.
    type Frames = Vec<(Key, u64, u64)>;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Location {
        pack: u128,
        offset: u64,
        len: u64,
        used: u64,
    }

    /// A pack open for reading. Shared, so a read holds it after the
    /// snapshot's lock is released, and a handle evicted meanwhile closes
    /// when its last read ends. Every read of it is positioned
    /// ([`files::read_exact_at`]): it has no cursor to share.
    /// What a reader has read of one shard: its head once (`None` when
    /// it has none), and the pages under it.
    #[derive(Default)]
    struct Snapshot {
        views: BTreeMap<u8, View>,
        /// Pages read under the views' heads, by shard and bucket, with
        /// the fold epoch that wrote each.
        pages: BTreeMap<(u8, u64), (Entries, u32)>,
        /// The segment buckets read under the views (#2458): only of
        /// segments a view names, so a store kept across runs holds what
        /// its views name, not every segment a spill or merge replaced.
        segments: SegmentCache,
        touched: BTreeMap<Key, u64>,
        /// Packs found missing after the index was read again: each one
        /// refreshes the view at most once per run.
        gone: BTreeSet<u128>,
    }

    impl Snapshot {
        /// Makes `view` shard `shard`'s view, or drops its view for `None`,
        /// forgetting the segments only the old view named.
        fn set_view(&mut self, shard: u8, view: Option<View>) {
            let old = match view {
                Some(view) => self.views.insert(shard, view),
                None => self.views.remove(&shard),
            };
            if let Some(old) = old {
                let new = self
                    .views
                    .get(&shard)
                    .map_or(&[][..], |v| &v.overlay.segments);
                self.segments.forget(&old.overlay.segments, new);
            }
        }

        /// Drops every view, and with them every segment bucket.
        fn clear_views(&mut self) {
            self.views.clear();
            self.segments.clear();
        }
    }

    pub(super) struct Store {
        root: PathBuf,
        /// Each shard's snapshot under its own lock, so lookups of
        /// different shards never wait for each other (rustc shards its
        /// query caches the same way).
        snapshot: [Mutex<Option<Snapshot>>; SHARDS as usize],
        /// The packs and segments open for reading, shared with the
        /// process's other stores and bounded by its budget
        /// ([`files::Window`]); taken after a shard's lock, never before.
        window: Arc<files::Window>,
        used: AtomicU64,
        /// The namespace directory was found or made.
        rooted: AtomicBool,
        /// The claims this store holds, by key: each a locked claim file and
        /// the thread computing the entry.
        claims: Mutex<BTreeMap<Key, Claim>>,
        /// `waits`, which a run appends a byte to before it waits for a
        /// claim, and its length before this store's first claim. A later
        /// wait keeps publication eager for the rest of this store's life.
        waits: Mutex<Option<(File, u64)>>,
        /// Claims are taken (`DiskStore::with_claims`): only for a caller
        /// that publishes a claimed entry as soon as it puts it.
        pub(super) claiming: bool,
        /// Portable run membership; a shared regular-file lock per store.
        runs: Mutex<Option<RunLocks>>,
        /// Another store ran beside this one once: it claims every miss.
        crowded: AtomicBool,
        /// The misses this store computes alone, unclaimed, until their
        /// publication (#2056). When it finds another run, it claims them
        /// before it lets that run on.
        lone: Mutex<BTreeMap<Key, LoneMiss>>,
        /// How long a wait for another run lasts with no progress
        /// ([`super::WAIT_DEADLINE`]; a test shortens it).
        pub(super) deadline: std::time::Duration,
        /// A wait of this store reached its deadline: the run it waited
        /// for is blocked, possibly on this one, so it waits for no run
        /// again and computes what it would have waited for.
        stalled: AtomicBool,
        /// The store became crowded since its caller last published.
        flush: AtomicBool,
        /// The threads whose contested miss asked their caller to publish
        /// and read again before they wait (#2053). Each request is the
        /// asking thread's own: another thread's put or read cannot take
        /// it, or the asking caller would compute the entry beside its
        /// claim holder. At most one per thread.
        flush_before_wait: Mutex<Vec<std::thread::ThreadId>>,
        /// The home shards of the packs this process published, a bit
        /// each: its settlement merges small packs there.
        published: AtomicU32,
        /// The one pack a store beside other runs appends each of its
        /// publications to (#2842), finished as the store settles.
        active: Mutex<Option<Active>>,
        /// When the store was made: a pack it reads that was last used
        /// before is marked used ([`Store::mark_pack`]).
        start: SystemTime,
        /// This run's record ([`Record`]), when the caller names the run.
        pub(super) record: Option<Record>,
        /// Called at a collection's walk and a rewrite's copy, so a test can
        /// act while one is in progress.
        #[cfg(test)]
        pub(super) on_pause: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
    }

    /// `run` is shared for the store's life. `run-lock` serializes only
    /// joining and probing membership, never entry computation or I/O.
    /// Explicit unlocks avoid Windows' stacking (rather than converting)
    /// overlapping locks on one handle. The gate prevents two probes from
    /// simultaneously dropping their membership and both seeing no peer.
    /// `solo` is held exclusively by a run that probed alone, from its
    /// first such probe until it has claimed the misses it computes
    /// alone (#2056): a run that finds another waits for it first.
    struct RunLocks {
        root: PathBuf,
        run: LockFile,
        gate: LockFile,
        solo: LockFile,
        solo_held: bool,
    }

    impl RunLocks {
        fn open(root: &Path) -> io::Result<Self> {
            let open = |name| {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(root.join(name))
                    .map(LockFile)
            };
            let gate = open("run-lock")?;
            let run = open("run")?;
            let solo = open("solo")?;
            gate.lock()?;
            let joined = run.lock_shared();
            gate.unlock()?;
            joined?;
            Ok(Self {
                root: root.to_path_buf(),
                run,
                gate,
                solo,
                solo_held: false,
            })
        }

        /// Whether no other run is a member. Alone, the run takes `solo`
        /// inside the gate, so a run joining after this probe finds it
        /// held: a joiner waits on `solo` only after the gate shows it a
        /// member, and no member holds `solo` while another run is alone.
        fn alone(&mut self) -> io::Result<bool> {
            count!(run_probes, 1);
            self.gate.lock()?;
            let probed = (|| {
                self.run.unlock()?;
                let mut alone = self.run.try_lock().is_ok();
                if alone {
                    self.run.unlock()?;
                }
                self.run.lock_shared()?;
                if alone && !self.solo_held {
                    alone = self.solo.try_lock().is_ok();
                    self.solo_held = alone;
                    count!(solo_locks, u64::from(alone));
                }
                if !alone {
                    self.begin_group();
                }
                Ok(alone)
            })();
            self.gate.unlock()?;
            probed
        }
    }

    impl RunLocks {
        /// Records when the runs that meet now began to: the first probe
        /// that finds another run, inside the gate, makes `group` with the
        /// time, so no pack a member makes beside another is older
        /// ([`Store::consolidate`]). It stays until the last of them
        /// leaves. Cost: one failed create per probe that finds a run.
        fn begin_group(&self) {
            let ms = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let fresh = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.root.join("group"));
            if let Ok(mut file) = fresh {
                let _ = file.write_all(&u64::try_from(ms).unwrap_or(u64::MAX).to_le_bytes());
            }
        }
    }

    /// A claim file this store has locked and found live, which it removes
    /// as it lets the claim go (#2842), as Nix's `PathLocks` deletes a lock
    /// file (`deleteLockFile`, `src/libstore/pathlocks.cc`): unlink the
    /// path, then write a byte into the file, then unlock. A run that
    /// opened the path before the unlink and locks it after finds the byte
    /// and opens the path again ([`Store::get_or_claim_any`]); one that opens
    /// after the unlink makes a new file. So a finished claim leaves no
    /// file, and no two runs hold one path's live file. A crash between
    /// the unlink and the byte lets one waiter hold the unlinked file
    /// beside a new claim: a bounded duplicate of one entry, as a stall's.
    /// Cost: one unlink and one one-byte write per claim released.
    struct Held {
        lock: LockFile,
        path: PathBuf,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = (&*self.lock).write_all(b"x");
            // `LockFile`'s drop unlocks, then closes.
        }
    }

    /// A claim this store holds: its locked file, the thread computing the
    /// entry, and whether the entry is computed, put but not yet published.
    struct Claim {
        _lock: Held,
        thread: std::thread::ThreadId,
        /// The thread's [`crate::task`] depth at the miss: a claim of a
        /// smaller depth belongs to a task suspended below this one.
        depth: u32,
        done: bool,
    }

    /// A miss a lone run computes without a claim: what its claim takes
    /// when the run finds another.
    struct LoneMiss {
        thread: std::thread::ThreadId,
        depth: u32,
        done: bool,
    }

    /// How often a miss opens its claim file again after finding it
    /// stale, removed by a holder that published nothing (#2842): past
    /// that, it computes the entry without a claim, a bounded duplicate.
    const CLAIM_TRIES: usize = 3;

    /// The kinds whose misses are claimed (#1932): entries a run computes
    /// right after it misses them, once everything they depend on is in
    /// memory, and publishes when it puts them. `depfiles` stays out: a run
    /// writes its aggregate entries as it ends, and claiming one would make
    /// other programs' runs wait for that whole command. The std skims,
    /// which their reader computes at once, are claimed through
    /// [`CacheStore::get_claimed`].
    const CLAIMED: [EntryKind; 4] = [
        EntryKind::Parse,
        EntryKind::Iface,
        EntryKind::Check,
        EntryKind::Graph,
    ];

    /// What a collection's walk found.
    #[derive(Default)]
    struct Inventory {
        /// Final packs and their lengths.
        packs: BTreeMap<u128, u64>,
        /// Lease markers and unpublished payloads, live or crashed.
        pending: Vec<PathBuf>,
        /// Claim files, held or left by a finished or crashed run.
        claims: Vec<PathBuf>,
        /// `.new` lease files an interval old: a crash between creating
        /// and locking one left them.
        abandoned: Vec<PathBuf>,
        /// Crashed writers' temporary index files, by shard.
        temps: Vec<(u8, PathBuf)>,
        /// Segment files, by shard: those no log names any more are a crashed
        /// spill's or fold's.
        segments: Vec<(u8, u128, PathBuf)>,
        /// The index's page files, by shard and bucket, and their bytes.
        pages: Vec<(u8, u64)>,
        page_bytes: [u64; SHARDS as usize],
        /// Each shard's index bytes.
        index: [u64; SHARDS as usize],
        /// The run records' bytes ([`Record`]), by the shard that counts
        /// each.
        records: [u64; SHARDS as usize],
        /// The run records no run used for [`RECORD_AGE`], by shard, with
        /// their bytes: a collection removes them.
        stale_records: Vec<(u8, u64, PathBuf)>,
        /// Managed bytes: final packs, the index's files and the run
        /// records.
        total: u64,
    }

    /// A pack a rewrite copies out of: the frames to copy, and every key
    /// whose row may name it.
    struct Source {
        id: u128,
        copy: Frames,
        keys: Vec<Key>,
    }

    /// A live writer owns a separate marker lock before its payload
    /// exists. The payload is never locked, including after publication.
    /// Errors clean up, and a crash releases the marker for orphan recovery.
    struct Lease {
        id: u128,
        path: PathBuf,
        file: File,
        marker: PathBuf,
        guard: Option<LockFile>,
        committed: bool,
    }

    impl Drop for Lease {
        fn drop(&mut self) {
            // The lease's lock ends before its marker goes.
            drop(self.guard.take());
            let _ = std::fs::remove_file(&self.marker);
            if !self.committed {
                // Windows may retain an open file; GC retries after close.
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    /// The pack a store beside other runs appends to (#2842): its lease,
    /// held until the store settles, its home shard, and the frames
    /// written so far. Each publication appends frames and commits their
    /// rows; the footer is written once, as the store settles.
    struct Active {
        lease: Lease,
        home: u8,
        len: u64,
        frames: Frames,
    }

    /// The index shard of a key, or the home shard of a pack ID.
    fn shard_of(key: u128) -> u8 {
        u8::try_from(key >> 124).expect("four bits")
    }

    fn invalid(why: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, why)
    }

    fn unique() -> u128 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut h = StableHasher::new("cache-storage-pack");
        h.bytes(
            &SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_le_bytes(),
        );
        h.u32(std::process::id());
        h.u64(NEXT.fetch_add(1, Ordering::Relaxed));
        h.finish().0
    }

    /// A new pack's ID (#2842): its home shard in the top four bits, the
    /// Unix milliseconds of its creation in the next 44, as a `UUIDv7` or a
    /// ULID leads with its time, then 80 unique bits. So a table lists a
    /// shard's packs oldest first, and the packs a group of runs made are
    /// known by their IDs alone ([`born`]). Zero is reserved for a
    /// single replaceable program frame: neither merge combines it with
    /// other keys. IDs stay storage addresses.
    fn pack_id(home: u8) -> u128 {
        let ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        (u128::from(home) << 124) | ((ms & BORN_MASK).max(1) << 80) | (unique() & ((1 << 80) - 1))
    }

    /// The Unix milliseconds pack `id` was made at ([`pack_id`]).
    fn born(id: u128) -> u128 {
        (id >> 80) & BORN_MASK
    }

    /// The 44 bits of a pack ID's creation time: Unix milliseconds for
    /// about 550 years.
    const BORN_MASK: u128 = (1 << 44) - 1;

    fn checksum(bytes: &[u8]) -> u128 {
        let mut h = StableHasher::new("cache-storage-index-v1");
        h.bytes(bytes);
        h.finish().0
    }

    fn u16_at(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(b[at..at + 2].try_into().expect("2 bytes"))
    }
    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
    }
    fn u64_at(b: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
    }
    fn u128_at(b: &[u8], at: usize) -> u128 {
        u128::from_le_bytes(b[at..at + 16].try_into().expect("16 bytes"))
    }

    fn put_row(out: &mut Vec<u8>, &(kind, key): &Key, loc: &Location) {
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&loc.pack.to_le_bytes());
        out.extend_from_slice(&loc.offset.to_le_bytes());
        out.extend_from_slice(&loc.len.to_le_bytes());
        out.extend_from_slice(&loc.used.to_le_bytes());
    }

    /// Sorted unique rows of a known kind and a bounded range.
    fn rows(bytes: &[u8]) -> io::Result<Entries> {
        let mut entries = Entries::new();
        let mut previous = None;
        count!(rows_visited, bytes.len() / ROW);
        for row in bytes.as_chunks::<ROW>().0 {
            let key = (u16_at(row, 0), u128_at(row, 2));
            if !EntryKind::ALL
                .iter()
                .any(|&k| k as u16 == key.0 && k != EntryKind::Clpack)
                || previous.is_some_and(|p| p >= key)
            {
                return Err(invalid("invalid or unordered cache index key"));
            }
            let loc = Location {
                pack: u128_at(row, 18),
                offset: u64_at(row, 34),
                len: u64_at(row, 42),
                used: u64_at(row, 50),
            };
            if loc.len > MAX_ENTRY || loc.offset.checked_add(loc.len).is_none() {
                return Err(invalid("invalid cache index range"));
            }
            previous = Some(key);
            entries.insert(key, loc);
        }
        Ok(entries)
    }

    /// A 32-byte header (magic, row count, zero flags, checksum of the
    /// rows) and the rows, the layout of the legacy index and of a page.
    fn frame(magic: [u8; 8], entries: &Entries, len: usize, epoch: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&magic);
        out.extend_from_slice(
            &u32::try_from(entries.len())
                .expect("bounded rows")
                .to_le_bytes(),
        );
        out.extend_from_slice(&epoch.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        for (key, loc) in entries {
            put_row(&mut out, key, loc);
        }
        let sum = checksum(&out[HEADER..]);
        out[16..HEADER].copy_from_slice(&sum.to_le_bytes());
        out.resize(len, 0);
        out
    }

    /// The rows and the fold epoch of a page when `bytes` is a whole frame
    /// of `magic` whose length `len_of(count)` gives.
    fn unframe(
        magic: [u8; 8],
        bytes: &[u8],
        len_of: impl Fn(usize) -> Option<usize>,
    ) -> io::Result<(Entries, u32)> {
        if bytes.len() < HEADER || bytes[..8] != magic {
            return Err(invalid("invalid cache index header"));
        }
        let count = usize::try_from(u32_at(bytes, 8)).map_err(io::Error::other)?;
        let end = count
            .checked_mul(ROW)
            .and_then(|n| n.checked_add(HEADER))
            .filter(|_| len_of(count) == Some(bytes.len()))
            .ok_or_else(|| invalid("invalid cache index length"))?;
        if checksum(&bytes[HEADER..end]) != u128_at(bytes, 16) {
            return Err(invalid("invalid cache index checksum"));
        }
        Ok((rows(&bytes[HEADER..end])?, u32_at(bytes, 12)))
    }

    /// A page file's length: whole pages of [`SLOTS`] rows, at least one.
    fn page_len(count: usize) -> usize {
        HEADER + count.div_ceil(SLOTS).max(1) * SLOTS * ROW
    }

    /// A page of `entries`, stamped with the fold `epoch` that wrote it.
    fn page_encode(entries: &Entries, epoch: u32) -> Vec<u8> {
        count!(rows_visited, entries.len());
        frame(*PAGE_MAGIC, entries, page_len(entries.len()), epoch)
    }

    fn page_decode(bytes: &[u8]) -> io::Result<(Entries, u32)> {
        unframe(*PAGE_MAGIC, bytes, |n| {
            Some(page_len(n)).filter(|&l| l <= MAX_INDEX)
        })
    }

    fn page_name(bucket: u64) -> String {
        format!("{bucket:016x}")
    }

    /// The index head: level `i` and split pointer `s` of the linear hash
    /// table (buckets `2^i + s`), the row count, and the fold epoch that
    /// wrote it (in `generation`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Head {
        level: u32,
        split: u64,
        rows: u64,
        generation: u128,
    }

    impl Head {
        fn buckets(self) -> u64 {
            (1_u64 << self.level) + self.split
        }

        /// The bucket of `key`: its low `i` bits, or `i + 1` bits once
        /// that bucket has split.
        fn bucket(self, key: u128) -> u64 {
            let hash = u64::try_from(key & u128::from(u64::MAX)).expect("low 64 bits");
            let low = hash & ((1_u64 << self.level) - 1);
            if low < self.split {
                hash & ((2_u64 << self.level) - 1)
            } else {
                low
            }
        }

        fn next(self) -> Head {
            let split = self.split + 1;
            if split == 1_u64 << self.level {
                Head {
                    level: self.level + 1,
                    split: 0,
                    ..self
                }
            } else {
                Head { split, ..self }
            }
        }

        fn previous(self) -> Head {
            if self.split == 0 {
                Head {
                    level: self.level - 1,
                    split: (1_u64 << (self.level - 1)) - 1,
                    ..self
                }
            } else {
                Head {
                    split: self.split - 1,
                    ..self
                }
            }
        }

        fn encode(self) -> Vec<u8> {
            let mut out = Vec::with_capacity(HEAD_LEN);
            out.extend_from_slice(HEAD_MAGIC);
            out.extend_from_slice(&self.level.to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(&self.split.to_le_bytes());
            out.extend_from_slice(&self.rows.to_le_bytes());
            out.extend_from_slice(&self.generation.to_le_bytes());
            let sum = checksum(&out);
            out.extend_from_slice(&sum.to_le_bytes());
            out
        }

        fn decode(bytes: &[u8]) -> io::Result<Head> {
            if bytes.len() != HEAD_LEN
                || &bytes[..8] != HEAD_MAGIC
                || u32_at(bytes, 12) != 0
                || checksum(&bytes[..48]) != u128_at(bytes, 48)
            {
                return Err(invalid("invalid cache index head"));
            }
            let head = Head {
                level: u32_at(bytes, 8),
                split: u64_at(bytes, 16),
                rows: u64_at(bytes, 24),
                generation: u128_at(bytes, 32),
            };
            if head.level > MAX_LEVEL || head.split >= 1_u64 << head.level {
                return Err(invalid("invalid cache index head"));
            }
            Ok(head)
        }
    }

    /// The pack table `index/packs`: every pack this index format wrote,
    /// with its length, so merging needs no directory walk.
    fn table_encode(packs: &BTreeMap<u128, u64>) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + packs.len() * TABLE_ROW);
        out.extend_from_slice(TABLE_MAGIC);
        out.extend_from_slice(
            &u32::try_from(packs.len())
                .expect("bounded packs")
                .to_le_bytes(),
        );
        out.extend_from_slice(&[0; 20]);
        for (id, len) in packs {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        let sum = checksum(&out[HEADER..]);
        out[16..HEADER].copy_from_slice(&sum.to_le_bytes());
        out
    }

    fn table_decode(bytes: &[u8]) -> io::Result<BTreeMap<u128, u64>> {
        let count = bytes
            .get(8..12)
            .map(|_| usize::try_from(u32_at(bytes, 8)).unwrap_or(usize::MAX));
        if bytes.len() < HEADER
            || &bytes[..8] != TABLE_MAGIC
            || bytes[12..16] != [0; 4]
            || count.and_then(|n| n.checked_mul(TABLE_ROW)) != Some(bytes.len() - HEADER)
            || checksum(&bytes[HEADER..]) != u128_at(bytes, 16)
        {
            return Err(invalid("invalid cache pack table"));
        }
        Ok(bytes[HEADER..]
            .as_chunks::<TABLE_ROW>()
            .0
            .iter()
            .map(|row| (u128_at(row, 0), u64_at(row, 16)))
            .collect())
    }

    /// A pack's footer: each frame's key, offset and length, then the row
    /// count, their checksum and a magic. Readers address frames by range
    /// and never see it; merging reads it instead of the whole index.
    fn footer(frames: &Frames) -> Vec<u8> {
        let mut out = Vec::with_capacity(frames.len() * FOOT_ROW + HEADER);
        for &((kind, key), offset, len) in frames {
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&key.to_le_bytes());
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        let sum = checksum(&out);
        out.extend_from_slice(&(frames.len() as u64).to_le_bytes());
        out.extend_from_slice(&sum.to_le_bytes());
        out.extend_from_slice(FOOT_MAGIC);
        out
    }

    fn read_footer(file: &File, len: u64) -> io::Result<Frames> {
        let trailer = u64::try_from(HEADER).expect("small");
        if len < trailer {
            return Err(invalid("cache pack has no footer"));
        }
        let mut tail = [0; HEADER];
        files::read_exact_at(file, &mut tail, len - trailer)?;
        let count = u64_at(&tail, 0);
        let rows_len = count
            .checked_mul(u64::try_from(FOOT_ROW).expect("small"))
            .filter(|&n| n <= len - trailer && n <= MAX_ENTRY)
            .ok_or_else(|| invalid("invalid cache pack footer"))?;
        if &tail[24..] != FOOT_MAGIC {
            return Err(invalid("cache pack has no footer"));
        }
        let start = len - trailer - rows_len;
        let mut bytes = vec![0; usize::try_from(rows_len).map_err(io::Error::other)?];
        files::read_exact_at(file, &mut bytes, start)?;
        if checksum(&bytes) != u128_at(&tail, 8) {
            return Err(invalid("invalid cache pack footer"));
        }
        bytes
            .as_chunks::<FOOT_ROW>()
            .0
            .iter()
            .map(|row| {
                let (offset, len) = (u64_at(row, 18), u64_at(row, 26));
                if offset.checked_add(len).is_none_or(|end| end > start) {
                    return Err(invalid("invalid cache pack footer range"));
                }
                Ok(((u16_at(row, 0), u128_at(row, 2)), offset, len))
            })
            .collect()
    }

    /// Reads a regular file of at most `limit` bytes; `None` when missing.
    fn read_small(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
        match files::metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(meta)
                if !meta.file_type().is_file()
                    || meta.len() > u64::try_from(limit).expect("limit") =>
            {
                return Err(invalid("cache index is not a bounded regular file"));
            }
            Ok(_) => {}
        }
        let mut bytes = Vec::new();
        match files::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(file) => (&*file)
                .take(u64::try_from(limit + 1).expect("limit"))
                .read_to_end(&mut bytes)?,
        };
        count!(index_read, bytes.len());
        Ok(Some(bytes))
    }

    fn read_head(dir: &Path) -> io::Result<Option<Head>> {
        read_small(&dir.join("head"), HEAD_LEN)?
            .map(|b| Head::decode(&b))
            .transpose()
    }

    /// A page's rows, its file length and its fold epoch; `None` when it
    /// has no file.
    fn read_page(dir: &Path, bucket: u64) -> io::Result<Option<(Entries, u64, u32)>> {
        let Some(bytes) = read_small(&dir.join(page_name(bucket)), MAX_INDEX)? else {
            return Ok(None);
        };
        count!(pages_read, 1);
        let len = bytes.len() as u64;
        let (rows, epoch) = page_decode(&bytes)?;
        Ok(Some((rows, len, epoch)))
    }

    /// Replaces `dir/name` with `bytes`, returning the published inode.
    fn replace_file(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<File> {
        let tmp = dir.join(format!("{name}.{:032x}.tmp", unique()));
        let result = (|| {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&tmp)?;
            file.write_all(bytes)?;
            count!(index_written, bytes.len());
            count!(index_files, 1);
            files::rename(&tmp, &dir.join(name))?;
            Ok(file)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }

    fn remove_missing_ok(path: &Path) -> io::Result<()> {
        match files::remove(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    /// The file operations whose Windows behaviour differs from Unix's
    /// (#2458), in one place, so a test can give them Windows' semantics on
    /// any host. On Windows a file removed while another handle holds it
    /// stays *delete pending*: its name stays until the last handle closes,
    /// and opening, querying, removing or renaming onto it fails with
    /// `ERROR_ACCESS_DENIED` (`PermissionDenied`). Unix frees the name at
    /// once. A reader holds packs and segments for its whole command, so
    /// another reader whose older log names one a merge removed meets that
    /// state, not `NotFound`.
    mod files {
        use std::collections::BTreeMap;
        use std::fs::{File, Metadata};
        use std::io;
        use std::path::{Path, PathBuf};
        use std::sync::atomic::AtomicU64;
        use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

        /// An open pack, segment or index file.
        pub(super) struct Handle {
            file: File,
            #[cfg(test)]
            _hold: Option<windows::Hold>,
        }

        impl std::ops::Deref for Handle {
            type Target = File;
            fn deref(&self) -> &File {
                &self.file
            }
        }

        impl std::ops::DerefMut for Handle {
            fn deref_mut(&mut self) -> &mut File {
                &mut self.file
            }
        }

        /// A reader of `file` from an offset that moves no cursor of the
        /// file's (`pread`), so reads of one shared handle need no lock, as
        /// git's pack reads share a mapped window.
        pub(super) struct At<'a>(pub &'a File, pub u64);

        impl io::Read for At<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                #[cfg(unix)]
                let n = std::os::unix::fs::FileExt::read_at(self.0, buf, self.1)?;
                #[cfg(windows)]
                let n = std::os::windows::fs::FileExt::seek_read(self.0, buf, self.1)?;
                self.1 += n as u64;
                Ok(n)
            }
        }

        /// Fills `buf` from `file` at `offset` ([`At`]).
        pub(super) fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
            io::Read::read_exact(&mut At(file, offset), buf)
        }

        /// Whether `error`, opening or querying a file an index named, says
        /// the file is gone: removed (`NotFound`), or removed on Windows
        /// while another handle holds it (delete pending, `PermissionDenied`).
        /// Packs and segments are removed only after the index stops naming
        /// them, so either way a later index no longer names it.
        pub(super) fn gone(error: &io::Error) -> bool {
            matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
            )
        }

        pub(super) fn open(path: &Path) -> io::Result<Handle> {
            #[cfg(test)]
            if let Some(opened) = windows::open(path) {
                return opened;
            }
            Ok(Handle {
                file: File::open(path)?,
                #[cfg(test)]
                _hold: None,
            })
        }

        /// The file's own metadata, not a link's target.
        pub(super) fn metadata(path: &Path) -> io::Result<Metadata> {
            #[cfg(test)]
            windows::query(path)?;
            std::fs::symlink_metadata(path)
        }

        pub(super) fn remove(path: &Path) -> io::Result<()> {
            #[cfg(test)]
            if let Some(removed) = windows::remove(path) {
                return removed;
            }
            std::fs::remove_file(path)
        }

        /// The waits before each retry of a rename another process blocks:
        /// git's for an unlink or rename a file in use fails
        /// (`retry_ask_yes_no` in `compat/mingw.c`), 71 ms in all. The
        /// names renamed onto are pages, heads, tables and logs, which
        /// readers hold only for one read, and a scanner's handle without
        /// `FILE_SHARE_DELETE` is as short.
        const IN_USE_MS: [u64; 5] = [0, 1, 10, 20, 40];

        /// Renames `from` onto `to`, retrying while `to` is in use: delete
        /// pending after a removal while a reader read it, or held by a
        /// process that denies its deletion. At most [`IN_USE_MS`] waits.
        pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
            let mut waits = IN_USE_MS.iter();
            loop {
                #[cfg(test)]
                let renamed =
                    windows::rename(from, to).unwrap_or_else(|| std::fs::rename(from, to));
                #[cfg(not(test))]
                let renamed = std::fs::rename(from, to);
                let error = match renamed {
                    Ok(()) => return Ok(()),
                    Err(error) => error,
                };
                // ERROR_SHARING_VIOLATION has no error kind of its own.
                let in_use = error.kind() == io::ErrorKind::PermissionDenied
                    || (cfg!(windows) && error.raw_os_error() == Some(32));
                match waits.next() {
                    Some(&ms) if in_use => {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                    }
                    _ => return Err(error),
                }
            }
        }

        /// An open pack or segment that a [`Window`] holds, with the
        /// length its readers last saw. A pack only grows (a run beside
        /// this one appends to its own), so the length only rises.
        pub(super) struct Shared {
            pub(super) file: Handle,
            pub(super) len: AtomicU64,
        }

        /// The packs and segments a process holds open for reading, shared
        /// by path between its stores and bounded by one budget: opening
        /// one more at the budget closes the least recently used, as git
        /// closes its least recently used pack (`close_one_pack`) when it
        /// meets `pack_max_fds`. A reader still holding a closed file's
        /// [`Arc`] keeps it until its read ends, so at most the budget plus
        /// the reads in flight are open. A file reopened after a merge or
        /// collection removed it is [`gone`]: the reader reads the index
        /// again, as for any vanished pack or segment.
        pub(super) struct Window {
            /// The budget, or `None` for the process's ([`super::super::open_file_budget`]).
            budget: Option<usize>,
            lru: Mutex<Lru>,
        }

        #[derive(Default)]
        struct Lru {
            open: BTreeMap<PathBuf, (Arc<Shared>, u64)>,
            /// The open paths by last use, oldest first.
            order: BTreeMap<u64, PathBuf>,
            tick: u64,
        }

        impl Lru {
            fn touch(&mut self, path: &Path) -> Option<Arc<Shared>> {
                let tick = self.tick + 1;
                let (shared, used) = self.open.get_mut(path)?;
                let shared = Arc::clone(shared);
                let old = std::mem::replace(used, tick);
                self.tick = tick;
                let path = self.order.remove(&old).unwrap_or_else(|| path.to_owned());
                self.order.insert(tick, path);
                Some(shared)
            }
        }

        impl Window {
            /// A window of its own with `budget` files, at least one: a
            /// test's store keeps one ([`Store::new`]).
            #[cfg(test)]
            pub(super) fn new(budget: usize) -> Self {
                Self {
                    budget: Some(budget),
                    lru: Mutex::new(Lru::default()),
                }
            }

            /// The window every store of the process shares.
            #[cfg(not(test))]
            pub(super) fn process() -> Arc<Self> {
                static PROCESS: std::sync::OnceLock<Arc<Window>> = std::sync::OnceLock::new();
                Arc::clone(PROCESS.get_or_init(|| {
                    Arc::new(Self {
                        budget: None,
                        lru: Mutex::new(Lru::default()),
                    })
                }))
            }

            fn lru(&self) -> MutexGuard<'_, Lru> {
                self.lru.lock().unwrap_or_else(PoisonError::into_inner)
            }

            /// The file at `path`, opened by `open` (its handle and length)
            /// when the window does not hold it, and whether this call
            /// opened it. The open runs without the window's lock, so
            /// lookups of other files never wait for it.
            /// Cost: a map lookup on a hit; on a miss one open, and at the
            /// budget one close.
            pub(super) fn get(
                &self,
                path: &Path,
                open: impl FnOnce() -> io::Result<(Handle, u64)>,
            ) -> io::Result<(Arc<Shared>, bool)> {
                if let Some(shared) = self.lru().touch(path) {
                    return Ok((shared, false));
                }
                let (file, len) = open()?;
                let shared = Arc::new(Shared {
                    file,
                    len: AtomicU64::new(len),
                });
                let budget = self
                    .budget
                    .unwrap_or_else(super::super::open_file_budget)
                    .max(1);
                let mut lru = self.lru();
                // Another reader opened it meanwhile: keep one.
                if let Some(held) = lru.touch(path) {
                    return Ok((held, false));
                }
                while lru.open.len() >= budget {
                    let Some((_, oldest)) = lru.order.pop_first() else {
                        break;
                    };
                    lru.open.remove(&oldest);
                }
                lru.tick += 1;
                let tick = lru.tick;
                lru.open
                    .insert(path.to_owned(), (Arc::clone(&shared), tick));
                lru.order.insert(tick, path.to_owned());
                Ok((shared, true))
            }

            /// Closes the window's handle of `path`, if it holds one; a
            /// reader still holding it keeps it until its read ends.
            pub(super) fn close(&self, path: &Path) {
                let mut lru = self.lru();
                if let Some((_, used)) = lru.open.remove(path) {
                    lru.order.remove(&used);
                }
            }

            /// How many files the window holds open.
            #[cfg(test)]
            pub(super) fn len(&self) -> usize {
                self.lru().open.len()
            }

            /// The files the window holds open.
            #[cfg(test)]
            pub(super) fn paths(&self) -> Vec<PathBuf> {
                self.lru().open.keys().cloned().collect()
            }
        }

        /// Windows' delete-pending semantics, on any host, for the files
        /// under the roots a test names: [`emulate`] (#2458).
        #[cfg(test)]
        pub(super) mod windows {
            use std::collections::BTreeMap;
            use std::io;
            use std::path::{Path, PathBuf};
            use std::sync::{Mutex, MutexGuard, PoisonError};

            use super::Handle;

            /// A name some handle holds: which opening of it, the handles
            /// open, and whether it is delete pending.
            struct Name {
                id: u64,
                open: usize,
                pending: bool,
            }

            struct State {
                roots: Vec<PathBuf>,
                names: BTreeMap<PathBuf, Name>,
                next: u64,
            }

            static STATE: Mutex<State> = Mutex::new(State {
                roots: Vec::new(),
                names: BTreeMap::new(),
                next: 0,
            });

            fn state() -> MutexGuard<'static, State> {
                STATE.lock().unwrap_or_else(PoisonError::into_inner)
            }

            /// Gives the files under `root` Windows' semantics.
            pub(in super::super) fn emulate(root: &Path) {
                state().roots.push(root.to_path_buf());
            }

            /// The emulation's state, when `path` is under an emulated root.
            fn under(path: &Path) -> Option<MutexGuard<'static, State>> {
                let state = state();
                state
                    .roots
                    .iter()
                    .any(|root| path.starts_with(root))
                    .then_some(state)
            }

            fn pending() -> io::Error {
                io::Error::new(io::ErrorKind::PermissionDenied, "delete pending")
            }

            /// One open handle of a name; the last one to close removes a
            /// delete-pending file.
            pub(super) struct Hold {
                path: PathBuf,
                id: u64,
            }

            impl Drop for Hold {
                fn drop(&mut self) {
                    let mut state = state();
                    let Some(name) = state.names.get_mut(&self.path) else {
                        return;
                    };
                    // A rename onto the name replaced the file this held.
                    if name.id != self.id {
                        return;
                    }
                    name.open -= 1;
                    if name.open == 0 {
                        let pending = name.pending;
                        state.names.remove(&self.path);
                        if pending {
                            let _ = std::fs::remove_file(&self.path);
                        }
                    }
                }
            }

            pub(super) fn open(path: &Path) -> Option<io::Result<Handle>> {
                let mut state = under(path)?;
                if state.names.get(path).is_some_and(|n| n.pending) {
                    return Some(Err(pending()));
                }
                let file = match std::fs::File::open(path) {
                    Ok(file) => file,
                    Err(e) => return Some(Err(e)),
                };
                let next = state.next;
                let name = state.names.entry(path.to_path_buf()).or_insert(Name {
                    id: next,
                    open: 0,
                    pending: false,
                });
                name.open += 1;
                let id = name.id;
                state.next += 1;
                Some(Ok(Handle {
                    file,
                    _hold: Some(Hold {
                        path: path.to_path_buf(),
                        id,
                    }),
                }))
            }

            pub(super) fn query(path: &Path) -> io::Result<()> {
                match under(path) {
                    Some(state) if state.names.get(path).is_some_and(|n| n.pending) => {
                        Err(pending())
                    }
                    _ => Ok(()),
                }
            }

            /// A removal: a name a handle holds becomes delete pending.
            pub(super) fn remove(path: &Path) -> Option<io::Result<()>> {
                let mut state = under(path)?;
                Some(match state.names.get_mut(path) {
                    Some(name) if name.pending => Err(pending()),
                    Some(name) => {
                        name.pending = true;
                        Ok(())
                    }
                    None => std::fs::remove_file(path),
                })
            }

            /// A rename onto a name that is not delete pending succeeds even
            /// while a handle holds it, as std's POSIX-semantics fallback does.
            pub(super) fn rename(from: &Path, to: &Path) -> Option<io::Result<()>> {
                let mut state = under(to)?;
                let busy = |p: &Path| state.names.get(p).is_some_and(|n| n.pending);
                if busy(from) || busy(to) {
                    return Some(Err(pending()));
                }
                if let Err(e) = std::fs::rename(from, to) {
                    return Some(Err(e));
                }
                // The handles of either name now hold files no name reaches.
                state.names.remove(to);
                state.names.remove(from);
                Some(Ok(()))
            }
        }
    }

    /// A segment as its shard's log names it (#2458): an immutable file of the
    /// changes a log spilled, `2^level` buckets by a key's low bits.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Segment {
        id: u128,
        level: u32,
        rows: u64,
        /// The file's length.
        len: u64,
    }

    /// Each key's last change, `None` for a removal.
    type Changes = BTreeMap<Key, Option<Location>>;

    fn segment_name(id: u128) -> String {
        format!("{id:032x}.seg")
    }

    /// The checksum of one segment bucket's directory entry and ops: it ties
    /// them to the segment and the bucket, so a stray or torn read is a miss.
    fn segment_sum(id: u128, bucket: u64, start: u32, end: u32, ops: &[u8]) -> u64 {
        let mut h = StableHasher::new("cache-storage-segment-v1");
        h.bytes(&id.to_le_bytes());
        h.u64(bucket);
        h.u64(u64::from(start));
        h.u64(u64::from(end));
        h.bytes(ops);
        // The low half of the 128-bit hash.
        u64_at(&h.finish().0.to_le_bytes(), 0)
    }

    /// Segment `id` of `changes`: a [`HEADER`]-byte header (magic, rows, level,
    /// zero), a directory of [`SEG_ENTRY`]-byte entries, one per bucket
    /// (its first and end op and their checksum), then the [`OP`]-byte
    /// ops bucket by bucket, each bucket in key order. About [`LOAD`] ops
    /// per bucket, so a reader reads one entry and about one page of ops.
    fn segment_encode(id: u128, changes: &Changes) -> (Segment, Vec<u8>) {
        let rows = changes.len() as u64;
        let level = rows
            .div_ceil(LOAD)
            .max(1)
            .next_power_of_two()
            .ilog2()
            .min(MAX_LEVEL);
        let buckets = 1_usize << level;
        let mask = (buckets as u128) - 1;
        // A counting sort by bucket keeps each bucket's keys in order.
        let mut starts = vec![0_u32; buckets + 1];
        for key in changes.keys() {
            starts[(key.1 & mask) as usize + 1] += 1;
        }
        for b in 0..buckets {
            starts[b + 1] += starts[b];
        }
        let ops_at = HEADER + buckets * SEG_ENTRY;
        let mut out = vec![0_u8; ops_at + changes.len() * OP];
        let mut next = starts.clone();
        let mut op = Vec::with_capacity(OP);
        for (&key, change) in changes {
            let b = (key.1 & mask) as usize;
            op.clear();
            match change {
                Some(loc) => Op::Set(key, *loc),
                None => Op::Remove(key),
            }
            .encode(&mut op);
            let at = ops_at + next[b] as usize * OP;
            out[at..at + OP].copy_from_slice(&op);
            next[b] += 1;
        }
        out[..8].copy_from_slice(SEG_MAGIC);
        out[8..12].copy_from_slice(&u32::try_from(rows).unwrap_or(u32::MAX).to_le_bytes());
        out[12..16].copy_from_slice(&level.to_le_bytes());
        for b in 0..buckets {
            let (start, end) = (starts[b], starts[b + 1]);
            let ops = &out[ops_at + start as usize * OP..ops_at + end as usize * OP];
            let sum = segment_sum(id, b as u64, start, end, ops);
            let at = HEADER + b * SEG_ENTRY;
            out[at..at + 4].copy_from_slice(&start.to_le_bytes());
            out[at + 4..at + 8].copy_from_slice(&end.to_le_bytes());
            out[at + 8..at + 16].copy_from_slice(&sum.to_le_bytes());
        }
        count!(rows_visited, changes.len());
        let segment = Segment {
            id,
            level,
            rows,
            len: out.len() as u64,
        };
        (segment, out)
    }

    /// The changes of one segment bucket, from its directory entry and the
    /// ops it names, each checked; `entry` and `ops` read the file.
    fn segment_bucket(
        segment: &Segment,
        bucket: u64,
        entry: &[u8],
        read_ops: impl FnOnce(u64, usize) -> io::Result<Vec<u8>>,
    ) -> io::Result<Changes> {
        if entry.len() != SEG_ENTRY {
            return Err(invalid("truncated cache segment"));
        }
        let (start, end) = (u32_at(entry, 0), u32_at(entry, 4));
        if start > end || u64::from(end) > segment.rows {
            return Err(invalid("invalid cache segment bucket"));
        }
        let ops_at = (HEADER as u64) + ((SEG_ENTRY as u64) << segment.level);
        let n = (end - start) as usize;
        let ops = read_ops(ops_at + u64::from(start) * OP as u64, n * OP)?;
        if ops.len() != n * OP
            || segment_sum(segment.id, bucket, start, end, &ops) != u64_at(entry, 8)
        {
            return Err(invalid("corrupt cache segment bucket"));
        }
        count!(rows_visited, n);
        let mut changes = Changes::new();
        let mask = (1_u128 << segment.level) - 1;
        for raw in ops.as_chunks::<OP>().0 {
            match Op::decode(raw) {
                Some(Op::Set(key, loc)) if key.1 & mask == u128::from(bucket) => {
                    changes.insert(key, Some(loc));
                }
                Some(Op::Remove(key)) if key.1 & mask == u128::from(bucket) => {
                    changes.insert(key, None);
                }
                _ => return Err(invalid("invalid cache segment op")),
            }
        }
        Ok(changes)
    }

    /// Reads one segment bucket from `file`: its directory entry, then its
    /// ops. Positioned reads ([`files::At`]) move no cursor, so readers of
    /// one shared handle need no lock.
    fn segment_read(file: &File, segment: &Segment, bucket: u64) -> io::Result<Changes> {
        let read_at = |at: u64, n: usize| -> io::Result<Vec<u8>> {
            let mut bytes = Vec::with_capacity(n);
            files::At(file, at).take(n as u64).read_to_end(&mut bytes)?;
            count!(index_read, bytes.len());
            Ok(bytes)
        };
        let entry = read_at(HEADER as u64 + bucket * SEG_ENTRY as u64, SEG_ENTRY)?;
        segment_bucket(segment, bucket, &entry, read_at)
    }

    /// Every change of segment `segment` in `dir`, read whole: for folds, merges
    /// and collections.
    fn segment_all(dir: &Path, segment: &Segment) -> io::Result<Changes> {
        let bytes = read_small(&dir.join(segment_name(segment.id)), MAX_INDEX)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cache segment is gone"))?;
        if bytes.len() as u64 != segment.len || bytes.get(..8) != Some(SEG_MAGIC.as_slice()) {
            return Err(invalid("invalid cache segment"));
        }
        let mut all = Changes::new();
        for bucket in 0..1_usize << segment.level {
            let at = HEADER + bucket * SEG_ENTRY;
            let entry = bytes.get(at..at + SEG_ENTRY).unwrap_or_default();
            let changes = segment_bucket(segment, bucket as u64, entry, |at, n| {
                let at = usize::try_from(at).map_err(io::Error::other)?;
                Ok(bytes.get(at..at + n).unwrap_or_default().to_vec())
            })?;
            all.extend(changes);
        }
        Ok(all)
    }

    /// The segment buckets a reader or writer has read. Their files are
    /// the window's ([`files::Window`]); a segment its view stops naming is
    /// closed there, so a removed one is not held delete pending (#2458).
    #[derive(Default)]
    struct SegmentCache {
        buckets: BTreeMap<(u128, u64), Changes>,
        /// The segments read through `window`, by id.
        opened: BTreeMap<u128, PathBuf>,
        window: Option<Arc<files::Window>>,
    }

    impl SegmentCache {
        /// `key`'s change in `segments`, newest first: `None` when no segment holds
        /// it. One directory entry and one bucket per segment, each read once,
        /// the segment's file from `window`.
        /// A segment gone from `dir` ([`files::gone`]: removed, or delete
        /// pending on Windows) was replaced by a later spill or fold.
        // Outer: whether a segment holds the key; inner: its change.
        #[allow(clippy::option_option)]
        fn change(
            &mut self,
            window: &Arc<files::Window>,
            dir: &Path,
            segments: &[Segment],
            key: Key,
        ) -> io::Result<Option<Option<Location>>> {
            for segment in segments.iter().rev() {
                let bucket = u64_at(&(key.1 & ((1_u128 << segment.level) - 1)).to_le_bytes(), 0);
                if !self.buckets.contains_key(&(segment.id, bucket)) {
                    let path = dir.join(segment_name(segment.id));
                    let (file, _) = window.get(&path, || Ok((files::open(&path)?, 0)))?;
                    self.window.get_or_insert_with(|| Arc::clone(window));
                    self.opened.insert(segment.id, path);
                    let changes = segment_read(&file.file, segment, bucket)?;
                    self.buckets.insert((segment.id, bucket), changes);
                }
                if let Some(change) = self
                    .buckets
                    .get(&(segment.id, bucket))
                    .and_then(|b| b.get(&key))
                {
                    return Ok(Some(*change));
                }
            }
            Ok(None)
        }

        /// Forgets the segments of `old` that `new`, the same shard's later
        /// list, no longer names.
        fn forget(&mut self, old: &[Segment], new: &[Segment]) {
            for segment in old.iter().filter(|r| !new.contains(r)) {
                self.buckets.retain(|(id, _), _| *id != segment.id);
                if let (Some(window), Some(path)) = (&self.window, self.opened.remove(&segment.id))
                {
                    window.close(&path);
                }
            }
        }

        /// Forgets every segment and bucket.
        fn clear(&mut self) {
            self.buckets.clear();
            if let Some(window) = &self.window {
                for path in std::mem::take(&mut self.opened).into_values() {
                    window.close(&path);
                }
            }
        }
    }

    /// One bucket as a writer holds it.
    struct Page {
        rows: Entries,
        /// The rows as read, for the superset a split writes first.
        disk: Entries,
        /// The file's length, 0 when it has none.
        len: u64,
        dirty: bool,
    }

    /// A writer's view of the index, under the publication lock. It reads
    /// the head and only the pages it touches; [`Txn::commit`] writes the
    /// changed pages, then the head, so readers taking no lock see each
    /// page whole and every key in the page the head names, or a miss.
    struct Txn {
        dir: PathBuf,
        head: Head,
        /// The head as on disk, `None` when there is none.
        stored: Option<Head>,
        pages: BTreeMap<u64, Page>,
        /// Pages a merge emptied, removed after the head commit.
        doomed: BTreeSet<u64>,
        table: Option<BTreeMap<u128, u64>>,
        table_len: u64,
        table_dirty: bool,
    }

    impl Txn {
        /// The index in `dir`. A corrupt head is derived data: the index
        /// starts again empty, and its stale pages are reclaimed by GC.
        fn open(dir: PathBuf) -> io::Result<Txn> {
            // Windows reports a child of a regular file as NotFound too;
            // reject the bad shard before treating its missing head as new.
            if std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.file_type().is_dir()) {
                return Err(invalid("cache index shard is not a directory"));
            }
            let stored = match read_head(&dir) {
                Ok(head) => head,
                Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
                Err(e) => return Err(e),
            };
            Ok(Txn {
                dir,
                head: stored.unwrap_or_default(),
                stored,
                pages: BTreeMap::new(),
                doomed: BTreeSet::new(),
                table: None,
                table_len: 0,
                table_dirty: false,
            })
        }

        fn page(&mut self, bucket: u64) -> io::Result<&mut Page> {
            match self.pages.entry(bucket) {
                Slot::Occupied(page) => Ok(page.into_mut()),
                Slot::Vacant(slot) => {
                    let (mut rows, len, dirty) = match read_page(&self.dir, bucket) {
                        Ok(Some((rows, len, _))) => (rows, len, false),
                        Ok(None) => (Entries::new(), 0, false),
                        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                            let len = std::fs::symlink_metadata(self.dir.join(page_name(bucket)))
                                .map_or(0, |m| m.len());
                            (Entries::new(), len, true)
                        }
                        Err(e) => return Err(e),
                    };
                    // Rows a split moved on before a crash are no longer
                    // this bucket's.
                    let head = self.head;
                    rows.retain(|key, _| head.bucket(key.1) == bucket);
                    Ok(slot.insert(Page {
                        disk: rows.clone(),
                        rows,
                        len,
                        dirty,
                    }))
                }
            }
        }

        fn get(&mut self, key: Key) -> io::Result<Option<Location>> {
            let bucket = self.head.bucket(key.1);
            Ok(self.page(bucket)?.rows.get(&key).copied())
        }

        /// Sets `key`'s location; a new key may split a bucket.
        fn set(&mut self, key: Key, loc: Location) -> io::Result<()> {
            let bucket = self.head.bucket(key.1);
            let page = self.page(bucket)?;
            page.dirty = true;
            if page.rows.insert(key, loc).is_none() {
                self.head.rows += 1;
                while self.head.rows > LOAD * self.head.buckets() && self.head.level < MAX_LEVEL {
                    self.split()?;
                }
            }
            Ok(())
        }

        fn remove(&mut self, key: Key) -> io::Result<()> {
            let bucket = self.head.bucket(key.1);
            let page = self.page(bucket)?;
            if page.rows.remove(&key).is_some() {
                page.dirty = true;
                self.head.rows = self.head.rows.saturating_sub(1);
            }
            Ok(())
        }

        /// Splits bucket `s` into `s` and `s + 2^i`.
        fn split(&mut self) -> io::Result<()> {
            let from = self.head.split;
            let to = from + (1_u64 << self.head.level);
            self.page(from)?;
            let next = self.head.next();
            let moved = self.pages.get_mut(&from).map_or_else(Entries::new, |page| {
                page.dirty = true;
                let (stay, moved): (Entries, Entries) = std::mem::take(&mut page.rows)
                    .into_iter()
                    .partition(|(key, _)| next.bucket(key.1) == from);
                page.rows = stay;
                moved
            });
            self.doomed.remove(&to);
            // A page beyond the buckets is a crashed writer's: replace it.
            let len = match self.pages.remove(&to) {
                Some(page) => page.len,
                None => {
                    std::fs::symlink_metadata(self.dir.join(page_name(to))).map_or(0, |m| m.len())
                }
            };
            self.pages.insert(
                to,
                Page {
                    rows: moved,
                    disk: Entries::new(),
                    len,
                    dirty: true,
                },
            );
            self.head = next;
            Ok(())
        }

        /// Keep the usual split/merge hysteresis on ordinary folds.
        /// After retiring toolchains, restore the bucket count a new
        /// index of the surviving rows would have. Each merge removes
        /// one bucket and visits only its rows and its buddy.
        fn shrink(&mut self, compact: bool) -> io::Result<()> {
            let keep = if compact {
                self.head.rows.div_ceil(LOAD).max(1)
            } else {
                self.head.rows * 2 / LOAD + 1
            };
            while self.head.buckets() > keep {
                let previous = self.head.previous();
                let (from, to) = (self.head.buckets() - 1, previous.split);
                self.page(from)?;
                self.page(to)?;
                let page = self.pages.get_mut(&from).expect("loaded");
                let moved = std::mem::take(&mut page.rows);
                page.dirty = false;
                let into = self.pages.get_mut(&to).expect("loaded");
                into.rows.extend(moved);
                into.dirty = true;
                self.doomed.insert(from);
                self.head = previous;
            }
            if self.head.rows == 0 && self.head.buckets() == 1 {
                self.page(0)?.dirty = false;
                self.doomed.insert(0);
            }
            Ok(())
        }

        /// Every row, reading every page: for collections and tools.
        fn all(&mut self) -> io::Result<Entries> {
            let mut entries = Entries::new();
            for bucket in 0..self.head.buckets() {
                entries.extend(self.page(bucket)?.rows.iter().map(|(k, l)| (*k, *l)));
            }
            // A crash can leave the head's count behind the pages.
            self.head.rows = entries.len() as u64;
            Ok(entries)
        }

        fn table(&mut self) -> io::Result<&mut BTreeMap<u128, u64>> {
            if self.table.is_none() {
                let path = self.dir.join("packs");
                let (table, len) = match read_small(&path, MAX_INDEX) {
                    Ok(Some(bytes)) => {
                        (table_decode(&bytes).unwrap_or_default(), bytes.len() as u64)
                    }
                    Ok(None) => (BTreeMap::new(), 0),
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => (BTreeMap::new(), 0),
                    Err(e) => return Err(e),
                };
                self.table = Some(table);
                self.table_len = len;
            }
            Ok(self.table.as_mut().expect("loaded"))
        }

        fn track(&mut self, id: u128, len: u64) -> io::Result<()> {
            self.table()?.insert(id, len);
            self.table_dirty = true;
            Ok(())
        }

        fn untrack(&mut self, id: u128) -> io::Result<()> {
            if self.table()?.remove(&id).is_some() {
                self.table_dirty = true;
            }
            Ok(())
        }

        /// Removes the pages a merge emptied, subtracting what it removed.
        fn remove_doomed(&mut self, delta: &mut i128) {
            for bucket in std::mem::take(&mut self.doomed) {
                let len = self.pages.remove(&bucket).map_or(0, |p| p.len);
                if remove_missing_ok(&self.dir.join(page_name(bucket))).is_ok() {
                    *delta -= i128::from(len);
                }
            }
        }

        fn head_dirty(&self) -> bool {
            match self.stored {
                None => self.head.rows > 0,
                Some(s) => {
                    Head {
                        generation: s.generation,
                        ..self.head
                    } != s
                }
            }
        }

        /// A fold's write (#1932): each changed page whole, stamped with
        /// `epoch`, a bucket that split still holding the rows it gave
        /// away, the pack table, the head, and last the split buckets
        /// without them and the removal of merged pages. `grow` is told
        /// the bytes this adds before any of it is written; the exact
        /// change is returned. A crash at any point leaves every key in the
        /// bucket the stored head names, or lost from this fold only, and
        /// the shard's log still holds what the fold applied.
        fn commit(
            &mut self,
            epoch: u32,
            grow: impl FnOnce(u64),
            headed: impl FnOnce(Option<Head>) -> io::Result<()>,
        ) -> io::Result<i128> {
            let head = self.head;
            let mut first = Vec::new();
            let mut last = Vec::new();
            // `delta` is the exact change, `growth` its increases alone.
            let mut delta = 0_i128;
            let mut growth = 0_i128;
            let mut change = |by: i128| {
                delta += by;
                growth += by.max(0);
            };
            for (&bucket, page) in &self.pages {
                if !page.dirty || self.doomed.contains(&bucket) {
                    continue;
                }
                let moved: Entries = page
                    .disk
                    .iter()
                    .filter(|(key, _)| head.bucket(key.1) != bucket && !page.rows.contains_key(key))
                    // A committed log can have replaced and removed the
                    // disk pack. Preserve the row's current destination,
                    // never its obsolete disk location. A disk-only row
                    // absent there was deleted or belongs to a superset
                    // from an older fold; it need not be preserved again.
                    .filter_map(|(key, _)| {
                        self.pages
                            .get(&head.bucket(key.1))
                            .and_then(|target| target.rows.get(key))
                            .map(|location| (*key, *location))
                    })
                    .collect();
                let bytes = if moved.is_empty() {
                    page_encode(&page.rows, epoch)
                } else {
                    let mut superset = page.rows.clone();
                    superset.extend(moved);
                    last.push(bucket);
                    page_encode(&superset, epoch)
                };
                change(i128::from(bytes.len() as u64) - i128::from(page.len));
                first.push((bucket, bytes));
            }
            let table = if self.table_dirty {
                let table = self.table.as_ref().expect("loaded");
                Some(if table.is_empty() {
                    Vec::new()
                } else {
                    table_encode(table)
                })
            } else {
                None
            };
            if let Some(bytes) = &table {
                change(i128::from(bytes.len() as u64) - i128::from(self.table_len));
            }
            // An index without rows has no files at all.
            let erase = self.doomed.contains(&0) && head.rows == 0;
            let head_bytes = if erase {
                self.head = Head::default();
                self.stored.map(|_| {
                    change(-(HEAD_LEN as i128));
                    Vec::new()
                })
            } else if self.head_dirty()
                || self
                    .stored
                    .is_some_and(|stored| stored.generation != u128::from(epoch))
            {
                // A location-only fold still advances page epochs. Torn
                // log headers recover this epoch from the head, so it
                // must advance even when row counts and buckets do not.
                self.head.generation = u128::from(epoch);
                change(i128::from(self.stored.map_or(HEAD_LEN as u64, |_| 0)));
                Some(self.head.encode())
            } else {
                None
            };
            // Count the bytes before they are final, and no decrease before
            // it happens.
            grow(u64::try_from(growth).unwrap_or(0));
            if !first.is_empty() || table.is_some() || head_bytes.is_some() {
                std::fs::create_dir_all(&self.dir)?;
            }
            for (bucket, bytes) in &first {
                replace_file(&self.dir, &page_name(*bucket), bytes)?;
            }
            if let Some(bytes) = table {
                if bytes.is_empty() {
                    remove_missing_ok(&self.dir.join("packs"))?;
                } else {
                    replace_file(&self.dir, "packs", &bytes)?;
                }
                self.table_len = bytes.len() as u64;
                self.table_dirty = false;
            }
            if erase {
                // Pages first: a head left behind finds no stale rows.
                self.remove_doomed(&mut delta);
            }
            if let Some(bytes) = head_bytes {
                if bytes.is_empty() {
                    remove_missing_ok(&self.dir.join("head"))?;
                    self.stored = None;
                } else {
                    replace_file(&self.dir, "head", &bytes)?;
                    self.stored = Some(self.head);
                }
            }
            // Readers learn the new head before split buckets lose the rows
            // they gave away.
            headed(self.stored)?;
            for (bucket, bytes) in &mut first {
                let page = self.pages.get_mut(bucket).expect("written");
                if last.contains(bucket) {
                    let exact = page_encode(&page.rows, epoch);
                    delta += i128::from(exact.len() as u64) - i128::from(bytes.len() as u64);
                    replace_file(&self.dir, &page_name(*bucket), &exact)?;
                    page.len = exact.len() as u64;
                } else {
                    page.len = bytes.len() as u64;
                }
                page.disk.clone_from(&page.rows);
                page.dirty = false;
            }
            self.remove_doomed(&mut delta);
            Ok(delta)
        }
    }

    /// One change a shard's log records.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Op {
        Set(Key, Location),
        Remove(Key),
        Track(u128, u64),
        Untrack(u128),
        /// A segment the log's earlier changes were spilled into (#2458).
        Segment(Segment),
    }

    impl Op {
        fn encode(self, out: &mut Vec<u8>) {
            let (tag, key, loc) = match self {
                Op::Set(key, loc) => (0_u8, key, loc),
                Op::Remove(key) => (1, key, Location::default()),
                Op::Track(id, len) => (
                    2,
                    (0, 0),
                    Location {
                        pack: id,
                        len,
                        ..Location::default()
                    },
                ),
                Op::Untrack(id) => (
                    3,
                    (0, 0),
                    Location {
                        pack: id,
                        ..Location::default()
                    },
                ),
                Op::Segment(segment) => (
                    4,
                    (0, 0),
                    Location {
                        pack: segment.id,
                        offset: u64::from(segment.level),
                        len: segment.rows,
                        used: segment.len,
                    },
                ),
            };
            out.push(tag);
            put_row(out, &key, &loc);
        }

        fn decode(b: &[u8]) -> Option<Op> {
            let key = (u16_at(b, 1), u128_at(b, 3));
            let loc = Location {
                pack: u128_at(b, 19),
                offset: u64_at(b, 35),
                len: u64_at(b, 43),
                used: u64_at(b, 51),
            };
            let known = EntryKind::ALL
                .iter()
                .any(|&k| k as u16 == key.0 && k != EntryKind::Clpack);
            match b[0] {
                0 if known && loc.len <= MAX_ENTRY && loc.offset.checked_add(loc.len).is_some() => {
                    Some(Op::Set(key, loc))
                }
                1 if known => Some(Op::Remove(key)),
                2 => Some(Op::Track(loc.pack, loc.len)),
                3 => Some(Op::Untrack(loc.pack)),
                4 if loc.offset <= u64::from(MAX_LEVEL) && loc.len > 0 && loc.used <= MAX_ENTRY => {
                    Some(Op::Segment(Segment {
                        id: loc.pack,
                        level: u32::try_from(loc.offset).ok()?,
                        rows: loc.len,
                        len: loc.used,
                    }))
                }
                _ => None,
            }
        }
    }

    /// A shard log's fixed header: its magic, the fold epoch its records
    /// extend, a copy of the head that fold wrote, the shard's running
    /// total, and a checksum of the rest.
    #[derive(Clone, Copy, Debug, Default)]
    struct LogHeader {
        epoch: u32,
        head: Option<Head>,
        total: Option<u64>,
    }

    impl LogHeader {
        fn encode(self) -> [u8; LOG_HEADER] {
            let mut out = [0_u8; LOG_HEADER];
            out[..8].copy_from_slice(LOG_MAGIC);
            out[8..12].copy_from_slice(&self.epoch.to_le_bytes());
            if let Some(head) = self.head {
                out[16..16 + HEAD_LEN].copy_from_slice(&head.encode());
            }
            if let Some(total) = self.total {
                out[80..88].copy_from_slice(&total.to_le_bytes());
                out[88] = 1;
            }
            let sum = checksum(&out[..96]);
            out[96..].copy_from_slice(&sum.to_le_bytes());
            out
        }

        fn decode(b: &[u8]) -> Option<LogHeader> {
            if b.len() < LOG_HEADER || &b[..8] != LOG_MAGIC || checksum(&b[..96]) != u128_at(b, 96)
            {
                return None;
            }
            let head = &b[16..16 + HEAD_LEN];
            Some(LogHeader {
                epoch: u32_at(b, 8),
                head: if head.iter().all(|&x| x == 0) {
                    None
                } else {
                    Some(Head::decode(head).ok()?)
                },
                total: (b[88] == 1).then(|| u64_at(b, 80)),
            })
        }
    }

    /// One appended batch: its op count, a checksum of its ops, the ops.
    fn log_frame(ops: &[Op]) -> Vec<u8> {
        let mut body = Vec::with_capacity(ops.len() * OP);
        for op in ops {
            op.encode(&mut body);
        }
        let mut out = Vec::with_capacity(LOG_FRAME + body.len());
        out.extend_from_slice(&u32::try_from(ops.len()).expect("bounded ops").to_le_bytes());
        out.extend_from_slice(&checksum(&body).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// A shard's log as read: its header, `None` when missing or torn; the
    /// ops of its whole frames, in order; and where they end. A torn or
    /// foreign frame ends the log.
    struct Log {
        header: Option<LogHeader>,
        ops: Vec<Op>,
        end: u64,
    }

    fn log_decode(bytes: &[u8]) -> Log {
        let header = LogHeader::decode(bytes);
        let mut ops = Vec::new();
        let mut at = LOG_HEADER.min(bytes.len());
        while let Some(head) = bytes.get(at..at + LOG_FRAME) {
            let count = usize::try_from(u32_at(head, 0)).unwrap_or(usize::MAX);
            let Some(body) = count
                .checked_mul(OP)
                .and_then(|n| bytes.get(at + LOG_FRAME..at + LOG_FRAME + n))
            else {
                break;
            };
            if count == 0 || checksum(body) != u128_at(head, 4) {
                break;
            }
            let Some(batch) = body
                .as_chunks::<OP>()
                .0
                .iter()
                .map(|raw| Op::decode(raw))
                .collect::<Option<Vec<_>>>()
            else {
                break;
            };
            ops.extend(batch);
            at += LOG_FRAME + body.len();
        }
        Log {
            header,
            ops,
            end: at as u64,
        }
    }

    /// What a shard's log adds over its pages: the segments it names, oldest
    /// first, then each key's last change since them (`None` for a
    /// removal) and each pack's tracking.
    #[derive(Clone, Default)]
    struct Overlay {
        segments: Vec<Segment>,
        rows: BTreeMap<Key, Option<Location>>,
        table: BTreeMap<u128, Option<u64>>,
    }

    impl Overlay {
        fn apply(&mut self, op: Op) {
            match op {
                Op::Set(key, loc) => {
                    self.rows.insert(key, Some(loc));
                }
                Op::Remove(key) => {
                    self.rows.insert(key, None);
                }
                Op::Track(id, len) => {
                    self.table.insert(id, Some(len));
                }
                Op::Untrack(id) => {
                    self.table.insert(id, None);
                }
                Op::Segment(segment) => self.segments.push(segment),
            }
        }

        /// The rows the log and its segments hold beyond the pages.
        fn pending_rows(&self) -> u64 {
            self.segments.iter().map(|r| r.rows).sum::<u64>() + self.rows.len() as u64
        }
    }

    /// A shard as a reader sees it, taking no lock: the head and epoch of
    /// the last fold its log names, and the log's overlay. A log whose
    /// header is torn takes its head and epoch from the head file.
    #[derive(Clone, Default)]
    struct View {
        epoch: u32,
        head: Option<Head>,
        overlay: Overlay,
        /// A view whose log names no fold has looked for a head file a
        /// fold since may have written.
        probed: bool,
        /// This process committed to the shard, leaving `total`.
        committed: bool,
        total: Option<u64>,
    }

    /// One shard under its separate writer lock (#1932): the readable
    /// log and its running total, the overlay it adds, the
    /// changes this writer appends, and the folded pages under them.
    struct Shard {
        id: u8,
        file: File,
        /// Off-data exclusion: Windows enforces locks against readers too.
        _lock: LockFile,
        header: LogHeader,
        end: u64,
        overlay: Overlay,
        pending: Vec<Op>,
        /// The folded pages, head and table, read when first needed: a
        /// publication that only appends reads none of them.
        txn: Option<Txn>,
        /// The segment buckets this writer read.
        segments: SegmentCache,
        /// Its store's window, which holds the segments' files.
        window: Arc<files::Window>,
        dir: PathBuf,
        #[cfg(test)]
        on_pause: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
    }

    impl Shard {
        fn txn(&mut self) -> io::Result<&mut Txn> {
            if self.txn.is_none() {
                self.txn = Some(Txn::open(self.dir.clone())?);
            }
            Ok(self.txn.as_mut().expect("opened"))
        }

        /// `key`'s location: the log's last change, else its segments',
        /// newest first, else the pages'. Under the shard's lock no other
        /// writer removes a segment this log names, so a segment that cannot be
        /// read is corrupt: its keys are misses, never an older location.
        fn get(&mut self, key: Key) -> io::Result<Option<Location>> {
            if let Some(change) = self.overlay.rows.get(&key) {
                return Ok(*change);
            }
            match self
                .segments
                .change(&self.window, &self.dir, &self.overlay.segments, key)
            {
                Ok(Some(change)) => Ok(change),
                Ok(None) => self.txn()?.get(key),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                    ) =>
                {
                    Ok(None)
                }
                Err(e) => Err(e),
            }
        }

        /// The changes of every segment, oldest first, then the log's: what
        /// the pages lack.
        fn changes(&self) -> io::Result<Changes> {
            let mut all = Changes::new();
            for segment in &self.overlay.segments {
                all.extend(self.segment_changes(segment)?);
            }
            all.extend(self.overlay.rows.iter().map(|(&k, &c)| (k, c)));
            Ok(all)
        }

        /// Every change of `segment`. A corrupt segment, its keys misses to readers,
        /// has none: a fold or merge loses its rows, as a corrupt page's.
        fn segment_changes(&self, segment: &Segment) -> io::Result<Changes> {
            match segment_all(&self.dir, segment) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                    ) =>
                {
                    Ok(Changes::new())
                }
                read => read,
            }
        }

        fn push(&mut self, op: Op) {
            self.overlay.apply(op);
            self.pending.push(op);
        }

        fn set(&mut self, key: Key, loc: Location) {
            self.push(Op::Set(key, loc));
        }

        fn remove(&mut self, key: Key) -> io::Result<()> {
            if self.get(key)?.is_some() {
                self.push(Op::Remove(key));
            }
            Ok(())
        }

        fn track(&mut self, id: u128, len: u64) {
            self.push(Op::Track(id, len));
        }

        fn untrack(&mut self, id: u128) -> io::Result<()> {
            if self.table()?.contains_key(&id) {
                self.push(Op::Untrack(id));
            }
            Ok(())
        }

        /// The packs this shard's table tracks, with the log applied.
        fn table(&mut self) -> io::Result<BTreeMap<u128, u64>> {
            let mut table = self.txn()?.table()?.clone();
            for (&id, &len) in &self.overlay.table {
                match len {
                    Some(len) => table.insert(id, len),
                    None => table.remove(&id),
                };
            }
            Ok(table)
        }

        /// Every row, the pages' with the log applied: for collections and
        /// tools.
        fn all(&mut self) -> io::Result<Entries> {
            let mut rows = self.txn()?.all()?;
            for (&key, change) in &self.changes()? {
                match change {
                    Some(loc) => rows.insert(key, *loc),
                    None => rows.remove(&key),
                };
            }
            Ok(rows)
        }

        fn dirty(&self) -> bool {
            !self.pending.is_empty()
        }

        fn write_header(&self) -> io::Result<()> {
            (&self.file).seek(SeekFrom::Start(0))?;
            (&self.file).write_all(&self.header.encode())
        }

        /// Sets the shard's running total, as a collection's walk found it.
        fn set_total(&mut self, total: u64) -> io::Result<()> {
            self.header.total = Some(total);
            self.write_header()
        }

        /// Lowers the running total by `bytes` a removal took.
        fn removed(&mut self, bytes: u64) -> io::Result<()> {
            if let Some(total) = &mut self.header.total {
                *total = total.saturating_sub(bytes);
            }
            self.write_header()
        }

        /// Appends this writer's changes as one record batch: one write, no
        /// temporary file, no rename (#1932). A home shard's total first
        /// grows by the `added` pack bytes `finish` then makes final; the
        /// log's records are not counted, as at most [`FOLD_AT`] bytes per
        /// shard. A log past [`FOLD_AT`] is folded into pages.
        fn commit(
            &mut self,
            added: u64,
            finish: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<()> {
            let frame = (!self.pending.is_empty()).then(|| log_frame(&self.pending));
            if added > 0 {
                if let Some(total) = &mut self.header.total {
                    *total = total.saturating_add(added);
                }
                self.write_header()?;
            }
            finish()?;
            if let Some(frame) = frame {
                (&self.file).seek(SeekFrom::Start(self.end))?;
                (&self.file).write_all(&frame)?;
                count!(index_written, frame.len());
                self.end += frame.len() as u64;
                self.pending.clear();
            }
            if self.end > (LOG_HEADER as u64) + FOLD_AT {
                // A fold rewrites up to every bucket's page: it waits until
                // its rows pay for them (#2458).
                let buckets = self.header.head.map_or(0, Head::buckets);
                let ratio = SPILL_RATIO + SPILL_RATIO * u64::from(self.id) / u64::from(SHARDS);
                if buckets.saturating_mul(ratio) <= self.overlay.pending_rows() {
                    self.fold()?;
                } else {
                    self.spill()?;
                }
            }
            Ok(())
        }

        /// Spills the log's changes into a new segment, then merges the newest
        /// segments while the older is no larger, as a binary counter carries
        /// (Bentley and Saxe's logarithmic method; LSM tiering), and
        /// replaces the log with one that names the segments. Pack tracking
        /// goes to the pack table. Cost: the spilled rows, and each row
        /// copied once per segment size it climbs, O(log) times in all; at
        /// most `log2` of the rows segments. The fold epoch stays: the pages
        /// are untouched, and a reader of the old log still holds its
        /// changes.
        fn spill(&mut self) -> io::Result<()> {
            debug_assert!(self.pending.is_empty());
            let base = self.header.total;
            let mut delta = 0_i128;
            let table = std::mem::take(&mut self.overlay.table);
            if !table.is_empty() {
                let epoch = self.header.epoch;
                let txn = self.txn()?;
                for (id, len) in table {
                    match len {
                        Some(len) => txn.track(id, len)?,
                        None => txn.untrack(id)?,
                    }
                }
                // No page or head changes at the same epoch: the table alone.
                delta += txn.commit(epoch, |_| {}, |_| Ok(()))?;
            }
            // The newest segments up to twice the spilled changes merge into
            // them first: each segment is over twice the next, so a shard has
            // at most `log2` of its rows segments.
            let mut segments = self.overlay.segments.clone();
            let mut gone = Vec::new();
            let mut fresh = std::mem::take(&mut self.overlay.rows);
            while let Some(&older) = segments.last()
                && older.rows <= 2 * fresh.len() as u64
            {
                segments.pop();
                let mut merged = self.segment_changes(&older)?;
                merged.append(&mut fresh);
                fresh = merged;
                gone.push(older);
            }
            if !fresh.is_empty() {
                let (segment, bytes) = segment_encode(unique(), &fresh);
                // Count the bytes before they are final.
                delta += i128::from(segment.len);
                if let Some(total) = &mut self.header.total {
                    *total =
                        u64::try_from((i128::from(base.unwrap_or(0)) + delta).max(0)).unwrap_or(0);
                }
                self.write_header()?;
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(self.dir.join(segment_name(segment.id)))?;
                file.write_all(&bytes)?;
                count!(index_written, bytes.len());
                count!(index_files, 1);
                segments.push(segment);
            }
            if let Some(total) = &mut self.header.total {
                *total = u64::try_from((i128::from(base.unwrap_or(0)) + delta).max(0)).unwrap_or(0);
            }
            let mut bytes = self.header.encode().to_vec();
            if !segments.is_empty() {
                bytes.extend(log_frame(
                    &segments
                        .iter()
                        .map(|&segment| Op::Segment(segment))
                        .collect::<Vec<_>>(),
                ));
            }
            let log_dir = self
                .dir
                .parent()
                .ok_or_else(|| invalid("cache shard has no parent"))?;
            self.file = replace_file(log_dir, &format!("{:x}.log", self.id), &bytes)?;
            self.end = bytes.len() as u64;
            self.segments.forget(&self.overlay.segments, &segments);
            self.overlay.segments = segments;
            // Readers of the old log find a merged segment gone and read the
            // log again.
            self.remove_segments(&gone)
        }

        /// Removes segments no log names any more, lowering the total.
        fn remove_segments(&mut self, segments: &[Segment]) -> io::Result<()> {
            let mut removed = 0;
            for segment in segments {
                if remove_missing_ok(&self.dir.join(segment_name(segment.id))).is_ok() {
                    removed += segment.len;
                }
            }
            if removed > 0 {
                self.removed(removed)?;
            }
            Ok(())
        }

        /// Folds the log into the pages: applies its changes, writes the
        /// changed pages, table and head stamped with the next epoch, then
        /// atomically replaces the log with their header. Existing readers
        /// retain the whole old log inode, never a truncated prefix. Cost:
        /// the pages the log's keys fall in, about one page per change at
        /// worst, once per [`FOLD_AT`] bytes appended.
        fn fold(&mut self) -> io::Result<()> {
            self.fold_pages(false)
        }

        fn fold_pages(&mut self, compact: bool) -> io::Result<()> {
            debug_assert!(self.pending.is_empty());
            let changes = self.changes()?;
            self.overlay.rows.clear();
            let segments = std::mem::take(&mut self.overlay.segments);
            for (&key, change) in &changes {
                match change {
                    Some(loc) => self.txn()?.set(key, *loc)?,
                    None => self.txn()?.remove(key)?,
                }
            }
            for (&id, len) in &std::mem::take(&mut self.overlay.table) {
                match len {
                    Some(len) => self.txn()?.track(id, *len)?,
                    None => self.txn()?.untrack(id)?,
                }
            }
            self.txn()?.shrink(compact)?;
            let epoch = self.header.epoch.wrapping_add(1);
            let base = self.header.total;
            #[cfg(test)]
            let on_pause = self.on_pause.clone();
            let file = &self.file;
            let log_dir = self
                .dir
                .parent()
                .ok_or_else(|| invalid("cache shard has no parent"))?;
            let log_name = format!("{:x}.log", self.id);
            let mut published = None;
            let header = std::cell::RefCell::new(self.header);
            let write = |header: &LogHeader| -> io::Result<()> {
                let mut f = file;
                f.seek(SeekFrom::Start(0))?;
                f.write_all(&header.encode())
            };
            let txn = self.txn.get_or_insert(Txn::open(self.dir.clone())?);
            let committed = txn.commit(
                epoch,
                |growth| {
                    let mut h = header.borrow_mut();
                    h.total = base.map(|t| t.saturating_add(growth));
                    let _ = write(&h);
                },
                |head| {
                    #[cfg(test)]
                    if let Some(pause) = &on_pause {
                        pause("paged");
                    }
                    // Pages/head first, then one index publication: a reader
                    // that opened the old log keeps its epoch and records.
                    // An in-place header rewrite followed by truncation can
                    // instead combine a new epoch with only old records.
                    let mut h = header.borrow_mut();
                    h.epoch = epoch;
                    h.head = head;
                    published = Some(replace_file(log_dir, &log_name, &h.encode())?);
                    #[cfg(test)]
                    if let Some(pause) = &on_pause {
                        pause("headed");
                    }
                    Ok(())
                },
            );
            if let Some(file) = published {
                self.file = file;
            }
            let delta = committed?;
            self.header = header.into_inner();
            self.end = LOG_HEADER as u64;
            self.header.total =
                base.map(|t| u64::try_from((i128::from(t) + delta).max(0)).unwrap_or(0));
            self.write_header()?;
            // The pages hold the segments now, and the log names none.
            self.segments.forget(&segments, &[]);
            self.remove_segments(&segments)
        }
    }

    impl Store {
        pub(super) fn new(root: &Path) -> Self {
            Self {
                root: root.join(NAMESPACE),
                snapshot: std::array::from_fn(|_| Mutex::new(None)),
                // A test's store keeps its own window, so tests beside it
                // never close its files.
                #[cfg(not(test))]
                window: files::Window::process(),
                #[cfg(test)]
                window: Arc::new(files::Window::new(super::DEFAULT_OPEN_FILES)),
                used: AtomicU64::new(0),
                published: AtomicU32::new(0),
                active: Mutex::new(None),
                start: SystemTime::now(),
                record: None,
                rooted: AtomicBool::new(false),
                claims: Mutex::new(BTreeMap::new()),
                claiming: false,
                runs: Mutex::new(None),
                crowded: AtomicBool::new(false),
                lone: Mutex::new(BTreeMap::new()),
                deadline: super::WAIT_DEADLINE,
                stalled: AtomicBool::new(false),
                flush: AtomicBool::new(false),
                flush_before_wait: Mutex::new(Vec::new()),
                waits: Mutex::new(None),
                #[cfg(test)]
                on_pause: None,
            }
        }

        #[cfg(test)]
        fn pause(&self, at: &'static str) {
            if let Some(pause) = &self.on_pause {
                pause(at);
            }
        }

        /// Shard `shard`'s snapshot.
        fn state(&self, shard: u8) -> MutexGuard<'_, Option<Snapshot>> {
            self.snapshot[usize::from(shard)]
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        fn path(&self, id: u128) -> PathBuf {
            self.root.join(format!("{id:032x}.pack"))
        }

        /// Shard `shard`'s directory of folded pages, head and table.
        fn index_dir(&self, shard: u8) -> PathBuf {
            index_dir(&self.root, shard)
        }

        /// Shard `shard`'s reader-visible log, never locked.
        fn log_path(&self, shard: u8) -> PathBuf {
            self.root.join("index").join(format!("{shard:x}.log"))
        }

        /// Writer exclusion lives beside the log. A lock on the log itself
        /// denies concurrent reads on Windows, producing false cache misses.
        fn lock_path(&self, shard: u8) -> PathBuf {
            self.root.join("index").join(format!("{shard:x}.lock"))
        }

        fn ensure_root(&self) -> io::Result<()> {
            if self.rooted.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::fs::create_dir_all(&self.root)?;
            if !is_real_dir(&self.root) {
                return Err(invalid("cache pack namespace is not a directory"));
            }
            self.rooted.store(true, Ordering::Relaxed);
            Ok(())
        }

        /// Shard `shard` under its writer lock, which covers that shard's
        /// commits only; a run takes one at a time. A new shard's log is
        /// created with a known total of zero, a torn tail is cut, and a
        /// torn header is rebuilt from the head file with the total unknown.
        fn open_shard(&self, shard: u8) -> io::Result<Shard> {
            self.ensure_root()?;
            let path = self.lock_path(shard);
            if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file()) {
                return Err(invalid("cache index shard lock is not a regular file"));
            }
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            let lock = LockFile::from(match options.open(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    std::fs::create_dir_all(self.root.join("index"))?;
                    options.open(&path)?
                }
                opened => opened?,
            });
            count!(writer_locks, 1);
            if lock.try_lock().is_err() {
                count!(lock_waits, 1);
                #[cfg(test)]
                self.pause("lock-wait");
                lock.lock()?;
            }
            let path = self.log_path(shard);
            if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file()) {
                return Err(invalid("cache index shard log is not a regular file"));
            }
            let file = options.open(&path)?;
            let mut bytes = Vec::new();
            (&file)
                .take(u64::try_from(MAX_INDEX).expect("limit"))
                .read_to_end(&mut bytes)?;
            count!(index_read, bytes.len());
            let log = log_decode(&bytes);
            let dir = self.index_dir(shard);
            let mut txn = None;
            let header = if let Some(header) = log.header {
                header
            } else {
                let fresh = bytes.is_empty() && !dir.exists();
                let stored = txn.insert(Txn::open(dir.clone())?).stored;
                LogHeader {
                    epoch: stored.map_or(0, |h| u32::try_from(h.generation).unwrap_or(0)),
                    head: stored,
                    total: fresh.then_some(0),
                }
            };
            let mut overlay = Overlay::default();
            // Records are absolute changes: replaying ones a fold already
            // applied changes nothing.
            for op in log.ops {
                overlay.apply(op);
            }
            let shard = Shard {
                id: shard,
                file,
                _lock: lock,
                header,
                end: log.end.max(LOG_HEADER as u64),
                overlay,
                pending: Vec::new(),
                txn,
                segments: SegmentCache::default(),
                window: Arc::clone(&self.window),
                dir,
                #[cfg(test)]
                on_pause: self.on_pause.clone(),
            };
            if log.header.is_none() {
                shard.write_header()?;
            }
            if bytes.len() as u64 > shard.end {
                shard.file.set_len(shard.end)?;
            }
            Ok(shard)
        }

        /// Shard `shard` as a reader sees it, taking no lock.
        fn read_view(&self, shard: u8) -> View {
            count!(views_read, 1);
            let Ok(Some(bytes)) = read_small(&self.log_path(shard), MAX_INDEX) else {
                return View::default();
            };
            #[cfg(test)]
            self.pause("view-read");
            let log = log_decode(&bytes);
            // A header read while a writer rewrites it is torn: the head
            // file names the last fold, and the batches, checksummed on
            // their own, still apply.
            let (epoch, head) = if let Some(header) = log.header {
                // A fold now rewrites the header before it shortens the
                // log (#2054), but an earlier hd shortened first, and a
                // crash in between left a log that names no head and
                // holds none of the changes its fold moved to the pages
                // (#1977). The head file names them. Cost: one
                // missing-file check per view of a shard never folded.
                let head = header
                    .head
                    .or_else(|| read_head(&self.index_dir(shard)).ok().flatten());
                (header.epoch, head)
            } else {
                let head = read_head(&self.index_dir(shard)).ok().flatten();
                let epoch = head.map_or(0, |h| u32::try_from(h.generation).unwrap_or(0));
                (epoch, head)
            };
            let mut overlay = Overlay::default();
            for op in log.ops {
                overlay.apply(op);
            }
            View {
                epoch,
                head,
                overlay,
                probed: false,
                committed: false,
                total: None,
            }
        }

        /// A file name the paged index writes.
        fn index_file(name: &str) -> bool {
            let base = name
                .strip_suffix(".tmp")
                .and_then(|n| n.rsplit_once('.'))
                .filter(|(_, id)| parse_key(id).is_some())
                .map_or(name, |(base, _)| base);
            base == "head"
                || base == "packs"
                || (base.len() == 16
                    && base.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        }

        /// A new payload is written as `.data`, with liveness protected by
        /// a separate marker. Lock `.new` before renaming it `.pending`, so
        /// GC never sees an unlocked live marker. The payload stays readable
        /// when it becomes `.pack`, while the lease spans all shard commits.
        fn lease(&self, home: u8) -> io::Result<Lease> {
            self.lease_pack(home, false)
        }

        fn lease_pack(&self, home: u8, program: bool) -> io::Result<Lease> {
            self.ensure_root()?;
            loop {
                let mut id = pack_id(home);
                if program {
                    id &= !(BORN_MASK << 80);
                }
                if self.path(id).try_exists()? {
                    continue;
                }
                let new = self.root.join(format!("{id:032x}.new"));
                let guard = match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&new)
                {
                    Ok(file) => LockFile::from(file),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                };
                guard.lock()?;
                let marker = self.root.join(format!("{id:032x}.pending"));
                std::fs::rename(&new, &marker)?;
                let path = self.root.join(format!("{id:032x}.data"));
                let file = match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(file) => file,
                    Err(error) => {
                        drop(guard);
                        let _ = std::fs::remove_file(marker);
                        return Err(error);
                    }
                };
                return Ok(Lease {
                    id,
                    path,
                    file,
                    marker,
                    guard: Some(guard),
                    committed: false,
                });
            }
        }

        /// Renames the completed immutable payload into place. Its separate
        /// marker remains locked until the last shard commit, so collection
        /// keeps the entire pack, including rows not yet indexed.
        fn finish(&self, lease: &mut Lease) -> io::Result<()> {
            let path = self.path(lease.id);
            if path.try_exists()? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "cache pack ID already exists",
                ));
            }
            std::fs::rename(&lease.path, &path)?;
            lease.path = path;
            // From here only a collection, checking every key of its
            // footer, removes it.
            lease.committed = true;
            Ok(())
        }

        /// Pack `id`, opened for one merge or compaction outside the
        /// window: its file and length.
        fn open(&self, id: u128) -> io::Result<files::Shared> {
            let path = self.path(id);
            if !files::metadata(&path)?.file_type().is_file() {
                return Err(invalid("cache pack is not a regular file"));
            }
            let file = files::open(&path)?;
            count!(packs_opened, 1);
            let len = file.metadata()?.len();
            Ok(files::Shared {
                file,
                len: AtomicU64::new(len),
            })
        }

        /// Pack `id` for a read, from the window, which opens it, and a
        /// read marks it used, when it holds none.
        fn pack(&self, id: u128) -> io::Result<Arc<files::Shared>> {
            let (shared, opened) = self.window.get(&self.path(id), || {
                let files::Shared { file, len } = self.open(id)?;
                Ok((file, len.into_inner()))
            })?;
            if opened {
                self.mark_pack(id, &shared.file);
            }
            Ok(shared)
        }

        /// `key`'s location in the snapshot, reading its shard's log once
        /// and its page once. The log's change wins over a page no later
        /// fold wrote; a page a later fold wrote already holds it.
        ///
        /// A page newer than the view, or gone, that lacks the key is
        /// checked as a seqlock reader checks its sequence (#2054): the
        /// shard's log is read again. A fold writes its pages, its head,
        /// then the log's header, and removes a merged page last. An epoch
        /// unchanged since the view means the fold that wrote the page has
        /// not rewritten the header: the view's log still holds every
        /// record it applies, and a split bucket still holds the rows it
        /// gives away, so the view's answer stands and the page is stamped
        /// as read under it. A changed epoch means a fold committed since:
        /// the read starts over on the new view. Cost: a hit or a miss on
        /// pages no newer than the view reads nothing more; otherwise one
        /// log read, plus one per fold another writer commits meanwhile.
        fn locate(&self, state: &mut Snapshot, key: Key) -> Option<Location> {
            let shard = shard_of(key.1);
            let dir = self.index_dir(shard);
            let Snapshot {
                views,
                pages,
                segments,
                ..
            } = state;
            loop {
                let view = views.entry(shard).or_insert_with(|| self.read_view(shard));
                // The log's change, else its segments', newest first (#2458). A
                // segment gone means a spill or fold replaced the log since: read
                // it again, as for a vanished pack. A log that still names
                // the segment it lacks, or a corrupt segment, is a miss: never an
                // older location of a key the segment replaced.
                let change = match view.overlay.rows.get(&key) {
                    Some(change) => Some(*change),
                    None => {
                        match segments.change(&self.window, &dir, &view.overlay.segments, key) {
                            Ok(change) => change,
                            Err(e) if files::gone(&e) => {
                                let fresh = self.read_view(shard);
                                if fresh.epoch == view.epoch
                                    && fresh.overlay.segments == view.overlay.segments
                                {
                                    return None;
                                }
                                if fresh.epoch != view.epoch {
                                    pages.retain(|(s, _), _| *s != shard);
                                }
                                segments.forget(&view.overlay.segments, &fresh.overlay.segments);
                                *view = fresh;
                                continue;
                            }
                            Err(_) => return None,
                        }
                    }
                };
                if view.head.is_none() && change.is_some() && !view.probed {
                    // A fold after this view was read leaves a head: its
                    // pages are newer than the view's changes.
                    view.probed = true;
                    view.head = read_head(&dir).ok().flatten();
                }
                let Some(head) = view.head else {
                    return change.flatten();
                };
                let bucket = head.bucket(key.1);
                let (rows, epoch) = pages.entry((shard, bucket)).or_insert_with(|| {
                    // A page the head names but no file holds was removed
                    // by a later merge: newer than any view.
                    read_page(&dir, bucket)
                        .ok()
                        .flatten()
                        .map_or((Entries::new(), u32::MAX), |(rows, _, epoch)| (rows, epoch))
                });
                let newer = *epoch > view.epoch;
                match (change, rows.get(&key)) {
                    (Some(change), _) if !newer => return change,
                    (_, Some(loc)) => return Some(*loc),
                    _ if !newer => return None,
                    _ => {}
                }
                let fresh = self.read_view(shard);
                if fresh.epoch == view.epoch {
                    // Appends can replace locations without advancing the
                    // fold epoch. The refreshed log, not this older view,
                    // supplies the changes while the next fold writes pages.
                    // The page lacks the key; it now reads as of this view,
                    // so the next pass answers from the refreshed changes.
                    *epoch = fresh.epoch;
                    segments.forget(&view.overlay.segments, &fresh.overlay.segments);
                    *view = fresh;
                    continue;
                }
                segments.forget(&view.overlay.segments, &fresh.overlay.segments);
                *view = fresh;
                pages.retain(|(s, _), _| *s != shard);
            }
        }

        fn snapshot<'a>(guard: &'a mut MutexGuard<'_, Option<Snapshot>>) -> &'a mut Snapshot {
            guard.get_or_insert_with(Snapshot::default)
        }

        /// Cost: the key's shard's lock held for the lookup (its pages
        /// and log read once per run), the packs' lock for a map lookup,
        /// then one positioned read of the entry with no lock held. So a
        /// hit waits only for a lookup in the same shard, and hits read
        /// in parallel, as git's pack reads share a mapped window without
        /// a lock. The entry is read straight into its shared buffer: no
        /// second copy.
        pub(super) fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
            use hd_base::trace::{Wait, wait};
            self.used.store(1, Ordering::Relaxed);
            let k = (kind as u16, key.0);
            if let Some(bytes) = self.recorded_get(k) {
                return Some(bytes);
            }
            let (loc, pack) = {
                let mut guard = wait(Wait::CacheGet, || self.state(shard_of(key.0)));
                let state = Self::snapshot(&mut guard);
                let (loc, pack) = self.opened(state, k)?;
                let at = unix_now();
                if at.saturating_sub(loc.used) > USE_MARK_AGE.as_secs() {
                    state.touched.insert(k, at);
                }
                (loc, pack)
            };
            let bytes = Self::read_at(&pack, loc)?;
            if let Some(record) = self.record.as_ref().filter(|_| recorded(k.0)) {
                record.seen().insert(k, loc);
            }
            Some(bytes)
        }

        /// `key`'s entry at the location this run's record holds for it,
        /// marking its use as [`Store::get`] does; `None` when the record
        /// has none, or its pack is gone or shorter.
        fn recorded_get(&self, k: Key) -> Option<Arc<[u8]>> {
            let record = self.record.as_ref().filter(|_| recorded(k.0))?;
            let loc = *record.loaded().get(&k)?;
            let pack = self.pack(loc.pack).ok()?;
            let bytes = Self::read_at(&pack, loc)?;
            let at = unix_now();
            if at.saturating_sub(loc.used) > USE_MARK_AGE.as_secs() {
                let mut guard = self.state(shard_of(k.1));
                Self::snapshot(&mut guard).touched.insert(k, at);
            }
            record.seen().insert(k, loc);
            Some(bytes)
        }

        /// The entry at `loc` in `pack`, read straight into its shared
        /// buffer.
        fn read_at(pack: &files::Shared, loc: Location) -> Option<Arc<[u8]>> {
            let end = loc.offset.checked_add(loc.len)?;
            let len = pack.len.load(Ordering::Relaxed);
            // A pack a run beside this one appends to (#2842) may have grown
            // since this store opened it: its length is read again, once
            // per row past it.
            let len = if end > len {
                let now = pack.file.metadata().ok()?.len();
                pack.len.fetch_max(now, Ordering::Relaxed);
                now
            } else {
                len
            };
            if loc.len > MAX_ENTRY || end > len {
                return None;
            }
            let mut bytes: Arc<[u8]> =
                std::iter::repeat_n(0, usize::try_from(loc.len).ok()?).collect();
            files::read_exact_at(&pack.file, Arc::get_mut(&mut bytes)?, loc.offset).ok()?;
            Some(bytes)
        }

        /// `key`'s location in its shard's snapshot, with its pack, opened
        /// from the window with its length. Packs are immutable and a merge or GC
        /// removes one only after committing an index that no longer
        /// names it, so a pack the snapshot names but cannot find means
        /// its pages predate another process's commit. The shard then
        /// reads its head and pages again, once per vanished pack, as git
        /// rescans its packs when one disappears (`reprepare_packed_git`).
        /// Cost: nothing on a hit or an ordinary miss; per vanished pack,
        /// the head and pages read after it.
        fn opened(&self, state: &mut Snapshot, key: Key) -> Option<(Location, Arc<files::Shared>)> {
            loop {
                let loc = self.locate(state, key)?;
                match self.pack(loc.pack) {
                    Ok(opened) => return Some((loc, opened)),
                    // A pack the index still names after a refresh is
                    // missing for good: a miss, left to the collection.
                    Err(e) if files::gone(&e) && state.gone.insert(loc.pack) => {
                        state.clear_views();
                        state.pages.clear();
                    }
                    Err(_) => return None,
                }
            }
        }

        /// Marks pack `id`, which a read just opened, used (#2842): its
        /// mtime, which [`Store::evict_packs`] orders packs by, as ccache
        /// renews a result's mtime on a hit. A pack last used before this
        /// store started, or over [`USE_MARK_AGE`] ago for a store kept
        /// across commands, is marked; the rest are already as recent as the
        /// eviction can tell. A cache this user cannot write is not marked.
        /// Cost: one `fstat` per pack opened, and one time update per pack
        /// a run opens first.
        fn mark_pack(&self, id: u128, file: &File) {
            let Ok(modified) = file.metadata().and_then(|meta| meta.modified()) else {
                return;
            };
            let now = SystemTime::now();
            if modified >= self.start
                && now
                    .duration_since(modified)
                    .is_ok_and(|age| age <= USE_MARK_AGE)
            {
                return;
            }
            count!(packs_marked, 1);
            // Windows sets times only through a handle opened for writing.
            if file.set_modified(now).is_err() {
                let _ = OpenOptions::new()
                    .write(true)
                    .open(self.path(id))
                    .and_then(|file| file.set_modified(now));
            }
        }

        pub(super) fn touch(&self, kind: EntryKind, key: &Hash128) {
            self.used.store(1, Ordering::Relaxed);
            let mut guard = self.state(shard_of(key.0));
            let state = Self::snapshot(&mut guard);
            let k = (kind as u16, key.0);
            let at = unix_now();
            if self
                .locate(state, k)
                .is_some_and(|l| at.saturating_sub(l.used) > USE_MARK_AGE.as_secs())
            {
                state.touched.insert(k, at);
            }
        }

        /// Applies the pending recency marks of `shard` to the rows they
        /// name.
        fn merge_touches(&self, shard: &mut Shard) -> io::Result<()> {
            let touched: Vec<(Key, u64)> =
                self.state(shard.id).as_mut().map_or_else(Vec::new, |s| {
                    std::mem::take(&mut s.touched).into_iter().collect()
                });
            for (key, used) in touched {
                if let Some(loc) = shard.get(key)?
                    && used > loc.used
                {
                    shard.set(key, Location { used, ..loc });
                }
            }
            Ok(())
        }

        /// The shards with pending recency marks.
        fn touched_shards(&self) -> BTreeSet<u8> {
            (0..SHARDS)
                .filter(|&shard| {
                    self.state(shard)
                        .as_ref()
                        .is_some_and(|s| !s.touched.is_empty())
                })
                .collect()
        }

        /// The snapshot after this process's commit to `shard`: its log as
        /// this writer left it, and the pages it folded; other pages are
        /// read again when needed.
        fn adopt(&self, shard: &Shard) {
            let mut guard = self.state(shard.id);
            let state = guard.get_or_insert_with(Snapshot::default);
            state.set_view(
                shard.id,
                Some(View {
                    epoch: shard.header.epoch,
                    head: shard.header.head,
                    overlay: shard.overlay.clone(),
                    probed: false,
                    committed: true,
                    total: shard.header.total,
                }),
            );
            state.pages.retain(|(s, _), _| *s != shard.id);
            for (&bucket, page) in shard.txn.iter().flat_map(|t| &t.pages) {
                if !page.dirty {
                    state
                        .pages
                        .insert((shard.id, bucket), (page.rows.clone(), shard.header.epoch));
                }
            }
        }

        /// One shard's commit: this run's marks there, then `apply`.
        fn commit_shard(
            &self,
            shard: u8,
            added: u64,
            finish: impl FnOnce() -> io::Result<()>,
            apply: impl FnOnce(&mut Shard) -> io::Result<()>,
        ) -> io::Result<()> {
            let mut shard = self.open_shard(shard)?;
            self.merge_touches(&mut shard)?;
            apply(&mut shard)?;
            // A home shard always adds its pack's bytes, so `finish` runs.
            if shard.dirty() || added > 0 {
                shard.commit(added, finish)?;
            }
            self.adopt(&shard);
            Ok(())
        }

        /// Publishes ordinary runs of `batch` together (#1932): written with no lock,
        /// then committed shard by shard, one shard lock at a time. The
        /// pack's home shard, where the pack table tracks it and which
        /// holds its first row, commits first, renaming the pack into
        /// place after recording its bytes. Runs whose keys lie in other
        /// shards never wait for this one. A store beside other runs, which
        /// publishes as each claimed entry is put, appends to one pack
        /// instead ([`Store::append`]). Cost: one appended batch of 59
        /// bytes per entry in each of at most min(entries, 16) shards, and
        /// a fold of a log that passes [`FOLD_AT`].
        pub(super) fn publish(&self, batch: &Batch) -> io::Result<()> {
            if batch.is_empty() {
                return Ok(());
            }
            self.used.store(1, Ordering::Relaxed);
            if (batch.iter()).any(|(kind, _, _)| *kind == EntryKind::Clpack) {
                return Err(invalid("a private cache entry in a shared pack"));
            }
            // An entry too large to keep is left out, a miss for its next
            // reader. The rest are kept: the linked image of a large program
            // once lost all that its build had compiled.
            let fits = |bytes: &[u8]| u64::try_from(bytes.len()).is_ok_and(|n| n <= MAX_ENTRY);
            if batch.iter().any(|(_, _, bytes)| !fits(bytes)) {
                let kept: Vec<_> = (batch.iter())
                    .filter(|(_, _, bytes)| fits(bytes))
                    .cloned()
                    .collect();
                return self.publish(&kept);
            }
            // Publish each replaceable frame separately. All adjoining
            // ordinary frames keep their existing batch and claim order.
            let mut start = 0;
            for (i, (kind, _, bytes)) in batch.iter().enumerate() {
                if *kind == EntryKind::Loans
                    && crate::store::decode_header(bytes)
                        .is_ok_and(|h| h.flags & crate::store::PROGRAM_PACK != 0)
                {
                    self.publish_pack(&batch[start..i], false)?;
                    self.publish_pack(&batch[i..=i], true)?;
                    start = i + 1;
                }
            }
            self.publish_pack(&batch[start..], false)
        }

        fn publish_pack(&self, batch: &Batch, program: bool) -> io::Result<()> {
            if batch.is_empty() {
                return Ok(());
            }
            if !program && self.crowded.load(Ordering::Relaxed) {
                return self.append(batch);
            }
            let home = shard_of(batch[0].1.0);
            let mut lease = self.lease_pack(home, program)?;
            let mut frames = Frames::with_capacity(batch.len());
            let (rows, offset) = Self::write_frames(&mut lease, batch, 0, &mut frames)?;
            let foot = footer(&frames);
            lease.file.write_all(&foot)?;
            let pack_len = offset + foot.len() as u64;
            self.commit_rows(&mut lease, home, rows, pack_len, Some(pack_len), true)?;
            // Every row is committed: a collection may judge the pack now.
            drop(lease);
            self.published.fetch_or(1 << home, Ordering::Relaxed);
            Ok(())
        }

        /// Writes `batch`'s frames into `lease` from `offset`, noting each
        /// in `frames`: their rows, by shard, and the frames' end.
        fn write_frames(
            lease: &mut Lease,
            batch: &Batch,
            mut offset: u64,
            frames: &mut Frames,
        ) -> io::Result<(BTreeMap<u8, Entries>, u64)> {
            lease.file.seek(SeekFrom::Start(offset))?;
            let mut rows = BTreeMap::<u8, Entries>::new();
            let at = unix_now();
            for (kind, key, bytes) in batch {
                lease.file.write_all(bytes)?;
                let len = u64::try_from(bytes.len()).map_err(io::Error::other)?;
                let k = (*kind as u16, key.0);
                rows.entry(shard_of(key.0)).or_default().insert(
                    k,
                    Location {
                        pack: lease.id,
                        offset,
                        len,
                        used: at,
                    },
                );
                frames.push((k, offset, len));
                offset = offset
                    .checked_add(len)
                    .ok_or_else(|| invalid("cache pack length overflow"))?;
            }
            Ok((rows, offset))
        }

        /// Commits rows into `lease`'s pack, its `home` shard first: there
        /// the total grows by the `added` bytes, the table tracks the pack
        /// at `len` when given, and a `new` pack is renamed into place.
        /// Then every other shard of the rows, one lock at a time.
        fn commit_rows(
            &self,
            lease: &mut Lease,
            home: u8,
            mut rows: BTreeMap<u8, Entries>,
            added: u64,
            len: Option<u64>,
            new: bool,
        ) -> io::Result<()> {
            let id = lease.id;
            let published: Vec<(Key, Location)> = match &self.record {
                Some(_) => (rows.values().flatten())
                    .filter(|(k, _)| recorded(k.0))
                    .map(|(k, l)| (*k, *l))
                    .collect(),
                None => Vec::new(),
            };
            let home_rows = rows.remove(&home).unwrap_or_default();
            let mut replaced = None;
            self.commit_shard(
                home,
                added,
                || if new { self.finish(lease) } else { Ok(()) },
                |shard| {
                    for (key, loc) in home_rows {
                        // Read under the publishing lock. A concurrent
                        // publisher can supersede us after this commit,
                        // but no writer can point back to the old pack.
                        if born(id) == 0
                            && let Some(old) = shard.get(key)?
                            && born(old.pack) == 0
                        {
                            replaced = Some((key, old.pack));
                        }
                        shard.set(key, loc);
                    }
                    if let Some(len) = len {
                        shard.track(id, len);
                    }
                    Ok(())
                },
            )?;
            if let Some((key, old)) = replaced
                && !self.leased(old)
                && self.footer_keys(old).as_deref() == Some(&[key])
            {
                // A failed removal leaves garbage for the next full GC.
                let _ = self.drop_packs(&[old]);
            }
            for (shard, rows) in rows {
                self.commit_shard(
                    shard,
                    0,
                    || Ok(()),
                    |shard| {
                        for (key, loc) in rows {
                            shard.set(key, loc);
                        }
                        Ok(())
                    },
                )?;
            }
            if let Some(record) = &self.record {
                record.seen().extend(published);
            }
            Ok(())
        }

        /// A store beside other runs publishes each claimed entry as it is
        /// put, so that the runs waiting for it read it (#1932). A pack per
        /// publication made one file per entry, about a hundred for one
        /// cold `hd check` (#2842). So such a store appends every
        /// publication to one pack, as a Bitcask writer appends to its
        /// active file: the frames go after the last ones, their rows are
        /// committed as for a new pack, and the table tracks the pack's
        /// new length. Readers read only committed ranges, and the lease,
        /// held until the store settles, keeps merges and collections off
        /// the growing pack. The footer is written once, at the end
        /// ([`Store::finish_active`]). Cost: as [`Store::publish`], less
        /// one lease, rename and table row per publication after the first.
        fn append(&self, batch: &Batch) -> io::Result<()> {
            let mut guard = self
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let new = guard.is_none();
            if new {
                let home = shard_of(batch[0].1.0);
                *guard = Some(Active {
                    lease: self.lease(home)?,
                    home,
                    len: 0,
                    frames: Frames::new(),
                });
            }
            let active = guard.as_mut().expect("leased above");
            let appended =
                Self::write_frames(&mut active.lease, batch, active.len, &mut active.frames)
                    .and_then(|(rows, end)| {
                        let added = end - active.len;
                        active.len = end;
                        // The table tracks the pack from its first publication
                        // and learns its length once, when it ends: an op per
                        // publication would fill the home shard's log. Until
                        // then the lease keeps every merge and collection off it.
                        let len = new.then_some(end);
                        self.commit_rows(&mut active.lease, active.home, rows, added, len, new)
                    });
            if appended.is_err() {
                // The store writes nothing more; a pack never renamed goes
                // with its lease.
                guard.take();
            }
            appended
        }

        /// Ends the store's appended pack, if any: its footer, the table's
        /// final length, then its lease.
        fn finish_active(&self) -> io::Result<()> {
            let Some(mut active) = self
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            else {
                return Ok(());
            };
            let foot = footer(&active.frames);
            active.lease.file.seek(SeekFrom::Start(active.len))?;
            active.lease.file.write_all(&foot)?;
            let len = active.len + foot.len() as u64;
            let foot_len = foot.len() as u64;
            self.commit_rows(
                &mut active.lease,
                active.home,
                BTreeMap::new(),
                foot_len,
                Some(len),
                false,
            )?;
            self.published.fetch_or(1 << active.home, Ordering::Relaxed);
            drop(active);
            Ok(())
        }

        /// Leaves the runs as the store settles (#2842). Under the gate it
        /// lets its shared lock on `run` go and tries `run` exclusively.
        /// Granted, no other run is a member: the runs that met since one
        /// last ran alone are over, and this one, the last of them, clears
        /// what they shared, `waits` and the `claims` directory, and takes
        /// `group`'s start time, for merging their packs. A run joining
        /// meanwhile waits for the gate, then starts a new group. Cost:
        /// three lock calls; for the last run, a read of 8 bytes and three
        /// removals.
        fn leave(&self) -> Option<u128> {
            let mut locks = self
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()?;
            locks.gate.lock().ok()?;
            let _ = locks.run.unlock();
            let last = locks.run.try_lock().is_ok();
            let start = if last {
                // The store's own handle goes first, so Windows frees the name.
                drop(
                    self.waits
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .take(),
                );
                let _ = std::fs::remove_file(self.root.join("waits"));
                let _ = std::fs::remove_dir(self.root.join("claims"));
                let path = self.root.join("group");
                let start = read_small(&path, 8)
                    .ok()
                    .flatten()
                    .and_then(|bytes| Some(u128::from(u64::from_le_bytes(bytes.try_into().ok()?))));
                let _ = std::fs::remove_file(&path);
                start
            } else {
                None
            };
            let _ = locks.run.unlock();
            let _ = locks.gate.unlock();
            locks.solo_held = false;
            drop(locks);
            start
        }

        fn claims(&self) -> MutexGuard<'_, BTreeMap<Key, Claim>> {
            self.claims
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        /// Joins the run membership once, on ordinary files on every OS.
        fn join(&self) -> MutexGuard<'_, Option<RunLocks>> {
            let mut runs = self
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if runs.is_none() {
                *runs = self
                    .ensure_root()
                    .and_then(|()| RunLocks::open(&self.root))
                    .ok();
            }
            runs
        }

        /// No claim files are needed while alone: a lone `miss` is noted
        /// in memory instead. Membership probes hold the gate for a
        /// constant number of lock calls, with no directory walk or entry
        /// I/O. Once crowded there are no further probes. On finding other
        /// runs, a store that was alone claims its noted misses and then
        /// lets go of `solo`; one that was not waits for `solo`, so no
        /// run computes what a lone run is computing (#2056). The note and
        /// the claims are made under the membership lock, so no miss
        /// noted alone escapes them.
        fn crowded(&self, miss: Option<Key>) -> bool {
            if self.crowded.load(Ordering::Relaxed) {
                return true;
            }
            let mut runs = self.join();
            let Some(locks) = runs.as_mut() else {
                return false;
            };
            if locks.alone().unwrap_or(false) {
                if let Some(k) = miss {
                    self.lone().insert(
                        k,
                        LoneMiss {
                            thread: std::thread::current().id(),
                            depth: crate::task_depth(),
                            done: false,
                        },
                    );
                }
                return false;
            }
            if locks.solo_held {
                self.claim_lone();
                let _ = locks.solo.unlock();
                locks.solo_held = false;
                drop(runs);
            } else {
                drop(runs);
                self.wait_for_lone_runs();
            }
            self.crowded.store(true, Ordering::Relaxed);
            self.flush.store(true, Ordering::Relaxed);
            true
        }

        fn lone(&self) -> MutexGuard<'_, BTreeMap<Key, LoneMiss>> {
            self.lone
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        /// Claims the misses this store computed alone and has not
        /// published, each as computed or not, as its own miss would have.
        /// The caller holds the run-membership lock, so no new lone note
        /// can enter: each step removes one original note. Cost: one file
        /// open and bounded B-tree work per note, once when another run joins.
        fn claim_lone(&self) {
            // The notification baseline goes before owning any claim.
            drop(self.waits());
            loop {
                // Release the lone lock before I/O or taking claims.
                let key = self.lone().first_key_value().map(|(&key, _)| key);
                let Some(k) = key else { break };
                count!(lone_transfers, 1);
                let file = self.try_claim(k);
                #[cfg(test)]
                self.pause("claim-lone-transfer");
                // Match release's lock order, claims -> lone. Keep the
                // source record visible until its destination is locked;
                // put/abandon/publication must observe one side of the move.
                let mut claims = self.claims();
                let Some(m) = self.lone().remove(&k) else {
                    continue;
                };
                if let Some(file) = file {
                    count!(lone_claims, 1);
                    claims.insert(
                        k,
                        Claim {
                            _lock: file,
                            thread: m.thread,
                            depth: m.depth,
                            done: m.done,
                        },
                    );
                }
            }
        }

        /// Waits until no run holds `solo`: a lone run claims what it
        /// computes before it lets go. This store holds no claim yet, so
        /// the wait closes no cycle. The lone run may never let go while
        /// this one runs (a parent blocked on this child): past the
        /// deadline this store goes on, and computes what the lone run
        /// computes too. An unopenable file does not wait.
        fn wait_for_lone_runs(&self) {
            let Ok(solo) = OpenOptions::new()
                .read(true)
                .write(true)
                .open(self.root.join("solo"))
                .map(LockFile)
            else {
                return;
            };
            if solo.try_lock_shared().is_err() {
                count!(solo_waits, 1);
                #[cfg(test)]
                self.pause("solo-wait");
                self.wait_for(
                    || "a lone run's unclaimed entries".to_owned(),
                    || solo.try_lock_shared().is_ok(),
                );
            }
        }

        /// Polls `take` until it succeeds or [`Store::deadline`] passes,
        /// sleeping [`super::WAIT_STEPS_MS`] between polls (#2056). Every
        /// cross-process wait of the claim protocol goes through here: a
        /// holder that shows no progress (keeps its lock) for the deadline
        /// may be blocked on this run, so this run stops waiting, logs the
        /// stall in `stalls` and computes the entry itself, a bounded
        /// duplicate. Cost: polls are a fixed count for a deadline, 19 for
        /// the default; a stall is logged once per run, since a stalled
        /// store waits for no run again.
        fn wait_for(&self, what: impl FnOnce() -> String, mut take: impl FnMut() -> bool) -> bool {
            let last = super::WAIT_STEPS_MS[super::WAIT_STEPS_MS.len() - 1];
            let steps = super::WAIT_STEPS_MS
                .into_iter()
                .chain(std::iter::repeat(last));
            let mut waited = std::time::Duration::ZERO;
            for ms in steps {
                if take() {
                    return true;
                }
                if waited >= self.deadline {
                    break;
                }
                let step =
                    std::time::Duration::from_millis(ms).min(self.deadline.saturating_sub(waited));
                std::thread::sleep(step);
                waited += step;
                count!(wait_polls, 1);
            }
            count!(stalls, 1);
            self.stalled.store(true, Ordering::Relaxed);
            self.log_stall(&what(), waited);
            false
        }

        /// Appends one line for a stall to `stalls`, which starts over
        /// past [`STALL_LOG_CAP`] bytes: a log of recent stalls, bounded.
        fn log_stall(&self, what: &str, waited: std::time::Duration) {
            let path = self.root.join("stalls");
            let line = format!(
                "{} pid {} waited {} ms for {what} with no progress and went on without it\n",
                unix_now(),
                std::process::id(),
                waited.as_millis()
            );
            let full = std::fs::metadata(&path).is_ok_and(|m| m.len() > STALL_LOG_CAP);
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(!full)
                .write(full)
                .truncate(full)
                .open(&path)
            {
                let _ = file.write_all(line.as_bytes());
            }
        }

        /// `claims/<kind><key>`, opened, made with its directory at the
        /// first claim, and its path. `None` when it cannot be opened: an
        /// unwritable cache, or, on Windows, a claim file its holder
        /// removed while a waiter still holds it open (delete pending).
        fn open_claim(&self, k: Key) -> Option<(LockFile, PathBuf)> {
            let dir = self.root.join("claims");
            let path = dir.join(format!("{:04x}{:032x}", k.0, k.1));
            let open = || {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
            };
            let file = match open() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    std::fs::create_dir_all(&dir).and_then(|()| open())
                }
                opened => opened,
            };
            Some((LockFile::from(file.ok()?), path))
        }

        /// A claim file this store has just locked, as a held claim when it
        /// is live; `None` when its holder removed it before letting go
        /// ([`Held`]): the byte it wrote says so, and the path names another
        /// file or none.
        fn live(lock: LockFile, path: PathBuf) -> Option<Held> {
            lock.metadata()
                .is_ok_and(|meta| meta.len() == 0)
                .then_some(Held { lock, path })
        }

        /// `k`'s claim when its file is free: a lone run's transfer
        /// ([`Store::claim_lone`]). A stale file is opened again, up to
        /// [`CLAIM_TRIES`] times in all, since
        /// its holder removed it; `None` when another run holds it.
        fn try_claim(&self, k: Key) -> Option<Held> {
            for _ in 0..CLAIM_TRIES {
                let (file, path) = self.open_claim(k)?;
                file.try_lock().ok()?;
                if let Some(held) = Self::live(file, path) {
                    return Some(held);
                }
            }
            None
        }

        /// Reads `key`; a miss of a [`CLAIMED`] kind, beside another run,
        /// claims it (#1932). The store locks `claims/<kind><key>`: if the
        /// lock is free, the miss stands, and the store computes the entry,
        /// publishes it as soon as it puts it, and lets go. If another run
        /// holds it, this one polls the lock ([`Store::wait_for`]),
        /// reads the index again and hits. When the holder died (the
        /// system releases its lock) or published nothing, it still misses
        /// and computes under the claim it now holds; when the holder keeps
        /// it past the deadline, it computes without one. A run holding a
        /// claim waits only for keys the claimed entry depends on, which
        /// are in memory before its key is formed, so waits follow the
        /// entries' dependency DAG and form no cycle (DESIGN.md §5.4, "Each
        /// entry computed once"); a holder blocked outside the cache, on a
        /// child process, is what the deadline ends. Cost: one claim file
        /// opened and locked per miss beside other runs; nothing alone.
        pub(super) fn get_or_claim(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
            self.get_or_claim_any(kind, key, CLAIMED.contains(&kind))
        }

        /// [`Store::get_or_claim`], claiming a miss of any kind when
        /// `claimed`: the caller computes and puts the entry at once.
        pub(super) fn get_or_claim_any(
            &self,
            kind: EntryKind,
            key: &Hash128,
            claimed: bool,
        ) -> Option<Arc<[u8]>> {
            // Join the runs at the first read, long before the first miss,
            // so runs that start together see each other at once.
            drop(self.join());
            if let Some(bytes) = self.get(kind, key) {
                return Some(bytes);
            }
            let k = (kind as u16, key.0);
            if !self.claiming || !claimed || !self.crowded(Some(k)) {
                return None;
            }
            // A key this store already holds: it is computing it.
            if self.claims().contains_key(&k) {
                return None;
            }
            // A claim file found stale was let go by a holder that removed
            // it: the path is opened again, a bounded number of times.
            for _ in 0..CLAIM_TRIES {
                // An unwritable cache computes without a claim.
                let Some((file, path)) = self.open_claim(k) else {
                    // A claim file being removed on Windows: its holder
                    // let go, so the entry may be published.
                    if let Some(bytes) = self.reread(kind, key) {
                        return Some(bytes);
                    }
                    continue;
                };
                // Establish the notification baseline before owning any claim:
                // a waiter can announce itself as soon as this lock is taken.
                drop(self.waits());
                if file.try_lock().is_err() {
                    // A store that waited out a stall waits for no run again:
                    // the run it waited for may still be blocked on it.
                    if self.stalled.load(Ordering::Relaxed) {
                        return None;
                    }
                    // A task that runs inside another's join on this thread
                    // computes the entry itself (#2018): waiting would hold the
                    // suspended task's claim, which another run may wait for.
                    if !self.before_waiting() {
                        count!(claim_nested, 1);
                        return None;
                    }
                    // Announce before checking completed entries. A concurrent
                    // put either sees this notification or precedes the check,
                    // which then requests publication before we can block.
                    self.signal_wait();
                    // Entries this store computed and has not published may be
                    // what the holder waits for: its caller publishes them, and
                    // asks again, before this run waits.
                    if self.claims().values().any(|c| c.done) {
                        let me = std::thread::current().id();
                        let mut asking = self.flush_asked();
                        if !asking.contains(&me) {
                            asking.push(me);
                        }
                        return None;
                    }
                    #[cfg(test)]
                    self.pause("claim-before-wait");
                    count!(claim_waits, 1);
                    // A holder that keeps its claim past the deadline may be
                    // blocked on this run: compute the entry beside it.
                    if !self.wait_for(
                        || format!("claim {:04x}{:032x}", k.0, k.1),
                        || file.try_lock().is_ok(),
                    ) {
                        return None;
                    }
                    for shard in 0..SHARDS {
                        if let Some(state) = self.state(shard).as_mut() {
                            state.clear_views();
                            state.pages.clear();
                        }
                    }
                } else {
                    // The snapshot may predate another run's publication of
                    // this entry, which let the claim go: read its shard again.
                    let shard = shard_of(key.0);
                    if let Some(state) = self.state(shard).as_mut() {
                        state.set_view(shard, None);
                        state.pages.retain(|(s, _), _| *s != shard);
                    }
                }
                // This store holds the file's lock. A hit lets a live claim
                // go at once, which removes its file.
                let held = Self::live(file, path);
                if let Some(bytes) = self.get(kind, key) {
                    return Some(bytes);
                }
                // A stale file: its holder published nothing and let go.
                let Some(held) = held else {
                    continue;
                };
                self.claims().insert(
                    k,
                    Claim {
                        _lock: held,
                        thread: std::thread::current().id(),
                        depth: crate::task_depth(),
                        done: false,
                    },
                );
                return None;
            }
            None
        }

        /// Reads `key` again from a fresh view of its shard: another run
        /// may have published it since this store read the shard.
        fn reread(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
            let shard = shard_of(key.0);
            if let Some(state) = self.state(shard).as_mut() {
                state.set_view(shard, None);
                state.pages.retain(|(s, _), _| *s != shard);
            }
            self.get(kind, key)
        }

        /// Before this thread waits for a claim: whether it may. The only
        /// unfinished claims its task may hold are `graph` keys: a
        /// package's, an ancestor of the coherence rows it reads, and a
        /// set's unit rows', claimed in key order (DESIGN.md §5.4, "Why
        /// claims cannot deadlock"). A claim of a task suspended below this
        /// one on the thread (a smaller [`crate::task`] depth: a pool ran
        /// this task inside that one's join) is no ancestor, but its task
        /// resumes only after this one returns, so this one must not wait:
        /// `false`, and the caller computes the entry. Any other claim was
        /// left by this task or a finished one; a debug build stops there,
        /// and a release build lets it go, so that no wait can close a
        /// cycle; another run may then compute that entry too. Cost: one
        /// pass over the claims this store holds, per contested miss.
        fn before_waiting(&self) -> bool {
            let me = std::thread::current().id();
            let depth = crate::task_depth();
            let mut claims = self.claims();
            let mut suspended = false;
            let mut off_path: Vec<Key> = Vec::new();
            for (k, c) in claims.iter() {
                if c.thread != me || c.done || k.0 == EntryKind::Graph as u16 {
                    continue;
                }
                if c.depth < depth {
                    suspended = true;
                } else {
                    off_path.push(*k);
                }
            }
            debug_assert!(
                off_path.is_empty(),
                "waiting for a claim while holding {off_path:x?}, which are not its ancestors"
            );
            for k in off_path {
                claims.remove(&k);
            }
            !suspended
        }

        /// Cancel only this unfinished key, with one indexed lookup. A
        /// completed deferred put still owes its publication to waiters.
        pub(super) fn abandon(&self, kind: EntryKind, key: &Hash128) {
            let k = (kind as u16, key.0);
            let emptied = {
                let mut lone = self.lone();
                lone.get(&k).is_some_and(|m| !m.done) && {
                    lone.remove(&k);
                    lone.is_empty()
                }
            };
            #[cfg(test)]
            self.pause("claim-lone-abandon");
            if emptied {
                self.let_solo_go();
            }
            let mut claims = self.claims();
            if let std::collections::btree_map::Entry::Occupied(claim) = claims.entry(k)
                && !claim.get().done
            {
                claim.remove();
            }
        }

        /// Whether this store holds `key`'s claim.
        pub(super) fn held(&self, kind: EntryKind, key: &Hash128) -> bool {
            self.claims().contains_key(&(kind as u16, key.0))
        }

        /// At the put of `key`: whether to publish now. A claimed entry is
        /// marked computed and waits for the caller's batch, unless a run
        /// waits for a claim (`waits` grew since this store first claimed)
        /// or the store found other runs beside it after running alone. A
        /// thread about to wait asks its own caller instead
        /// ([`Store::flush_requested`]). A run that no one waits for pays
        /// nothing more than its batch.
        pub(super) fn put_wanted(&self, kind: EntryKind, key: &Hash128) -> bool {
            // A miss computed alone probes again at its put, so a run that
            // joined meanwhile waits for one entry's computation at most.
            let k = (kind as u16, key.0);
            let lone = self.lone().get_mut(&k).map(|m| m.done = true).is_some();
            #[cfg(test)]
            self.pause("claim-lone-put");
            if lone {
                self.crowded(None);
            }
            let any = {
                let mut claims = self.claims();
                if let Some(claim) = claims.get_mut(&(kind as u16, key.0)) {
                    claim.done = true;
                }
                !claims.is_empty()
            };
            self.flush.swap(false, Ordering::Relaxed) || (any && self.waited())
        }

        /// Whether this store asks its caller to publish: it became
        /// crowded, or this thread's miss is about to wait. Cost: one pass
        /// over the asking threads, at most one per worker.
        pub(super) fn flush_requested(&self) -> bool {
            let me = std::thread::current().id();
            let mine = {
                let mut asking = self.flush_asked();
                let before = asking.len();
                asking.retain(|&t| t != me);
                asking.len() != before
            };
            self.flush.swap(false, Ordering::Relaxed) || mine
        }

        fn flush_asked(&self) -> MutexGuard<'_, Vec<std::thread::ThreadId>> {
            self.flush_before_wait
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        /// The `waits` file, opened once; `None` when it cannot be.
        fn waits(&self) -> MutexGuard<'_, Option<(File, u64)>> {
            let mut waits = self
                .waits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if waits.is_none() {
                *waits = OpenOptions::new()
                    .read(true)
                    .append(true)
                    .create(true)
                    .open(self.root.join("waits"))
                    .ok()
                    .map(|file| {
                        let baseline = file.metadata().map_or(0, |m| m.len());
                        (file, baseline)
                    });
            }
            waits
        }

        /// Tells holders a run waits: one more byte in `waits`.
        fn signal_wait(&self) {
            if let Some((file, _)) = self.waits().as_mut() {
                let _ = file.write_all(b"w");
            }
        }

        /// Whether a run announced a wait after this store could first
        /// own a claim. Keep that interest until the store ends: publishing
        /// one entry does not wake waiters on its other unfinished entries.
        fn waited(&self) -> bool {
            let waits = self.waits();
            let Some((file, baseline)) = waits.as_ref() else {
                return true;
            };
            file.metadata().map_or(true, |m| m.len() != *baseline)
        }

        /// Lets go of the claims on `keys`, once their entries are
        /// published.
        pub(super) fn release(&self, keys: impl Iterator<Item = Key>) {
            let emptied = {
                let mut claims = self.claims();
                let mut lone = self.lone();
                let noted = !lone.is_empty();
                for key in keys {
                    claims.remove(&key);
                    lone.remove(&key);
                }
                noted && lone.is_empty()
            };
            #[cfg(test)]
            self.pause("claim-lone-release");
            if emptied {
                self.let_solo_go();
            }
        }

        /// A lone run with no unpublished miss lets go of `solo`, so a run
        /// that joins now waits for nothing; its next lone miss takes
        /// `solo` again (#2056). A parent that published its build before
        /// it starts a child therefore never makes the child wait. Cost:
        /// one lock call, at the publication or abandon that empties the
        /// notes.
        fn let_solo_go(&self) {
            let mut runs = self
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(locks) = runs.as_mut()
                && locks.solo_held
                && self.lone().is_empty()
            {
                let _ = locks.solo.unlock();
                locks.solo_held = false;
            }
        }

        /// Lets go of every claim, as the store drops.
        pub(super) fn release_all(&self) {
            self.claims().clear();
        }

        fn pack_id(name: &str) -> Option<u128> {
            name.strip_suffix(".pack").and_then(parse_key).map(|k| k.0)
        }

        /// Walks the pack namespace and its index shards, taking no lock:
        /// the collection's inventory. A file another process removes
        /// meanwhile is skipped. It never follows a link or counts a
        /// foreign filename.
        fn walk(&self) -> io::Result<Inventory> {
            #[cfg(test)]
            self.pause("walk");
            count!(walks, 1);
            let mut inv = Inventory::default();
            let len = |e: &std::fs::DirEntry| match e.metadata() {
                Ok(meta) => Ok(Some(meta)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            };
            count!(dirs_listed, 1);
            // cost: O(files), in a collection only: once per interval or
            // `hd cache gc`.
            for e in std::fs::read_dir(&self.root)? {
                count!(entries_listed, 1);
                let e = e?;
                if !e.file_type()?.is_file() {
                    continue;
                }
                let name = e.file_name();
                let Some(name) = name.to_str() else { continue };
                if let Some(id) = Self::pack_id(name) {
                    if let Some(meta) = len(&e)? {
                        inv.total = inv.total.saturating_add(meta.len());
                        inv.packs.insert(id, meta.len());
                    }
                } else if name
                    .strip_suffix(".pending")
                    .or_else(|| name.strip_suffix(".data"))
                    .and_then(parse_key)
                    .is_some()
                {
                    inv.pending.push(e.path());
                } else if name.strip_suffix(".new").and_then(parse_key).is_some()
                    && len(&e)?.is_some_and(|meta| super::stale_by(&meta, super::GC_INTERVAL))
                {
                    // Only a crash between creating and locking a lease
                    // leaves one; a live writer renames it at once.
                    inv.abandoned.push(e.path());
                }
            }
            let runs = self.root.join("runs");
            if is_real_dir(&runs) {
                count!(dirs_listed, 1);
                // cost: O(run records), in a collection only.
                for e in std::fs::read_dir(runs)? {
                    count!(entries_listed, 1);
                    let e = e?;
                    let name = e.file_name();
                    let Some(id) = name.to_str().and_then(|n| u128::from_str_radix(n, 16).ok())
                    else {
                        continue;
                    };
                    if e.file_type()?.is_file()
                        && let Some(meta) = len(&e)?
                    {
                        let shard = shard_of(id);
                        inv.total = inv.total.saturating_add(meta.len());
                        inv.records[usize::from(shard)] += meta.len();
                        let stale = (meta.modified())
                            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d > RECORD_AGE));
                        if stale {
                            inv.stale_records.push((shard, meta.len(), e.path()));
                        }
                    }
                }
            }
            let claims = self.root.join("claims");
            if is_real_dir(&claims) {
                count!(dirs_listed, 1);
                // cost: O(claim files), in a collection only.
                for e in std::fs::read_dir(claims)? {
                    count!(entries_listed, 1);
                    let e = e?;
                    if e.file_type()?.is_file() {
                        inv.claims.push(e.path());
                    }
                }
            }
            for shard in 0..SHARDS {
                let index = self.index_dir(shard);
                if !is_real_dir(&index) {
                    continue;
                }
                count!(dirs_listed, 1);
                // cost: O(pages), in a collection only.
                for e in std::fs::read_dir(index)? {
                    count!(entries_listed, 1);
                    let e = e?;
                    let name = e.file_name();
                    let Some(name) = name.to_str() else { continue };
                    if let Some(id) = name.strip_suffix(".seg").and_then(parse_key)
                        && e.file_type()?.is_file()
                    {
                        let n = len(&e)?.map_or(0, |meta| meta.len());
                        inv.total = inv.total.saturating_add(n);
                        inv.index[usize::from(shard)] += n;
                        inv.segments.push((shard, id.0, e.path()));
                        continue;
                    }
                    if !Self::index_file(name) || !e.file_type()?.is_file() {
                        continue;
                    }
                    if name.rsplit_once('.').is_some_and(|(_, ext)| ext == "tmp") {
                        inv.temps.push((shard, e.path()));
                        continue;
                    }
                    let n = len(&e)?.map_or(0, |meta| meta.len());
                    inv.total = inv.total.saturating_add(n);
                    inv.index[usize::from(shard)] += n;
                    if let Ok(bucket) = u64::from_str_radix(name, 16)
                        && name.len() == 16
                    {
                        inv.pages.push((shard, bucket));
                        inv.page_bytes[usize::from(shard)] += n;
                    }
                }
            }
            Ok(inv)
        }

        /// Every row, read with no lock: each shard's pages under the head
        /// its log names, with the log's changes applied where no later
        /// fold wrote the page. True when no shard's log was folded during
        /// its read, so no split or merge moved a row past it. Up to three
        /// tries per shard.
        fn read_all(&self) -> io::Result<(Entries, bool)> {
            let mut all = Entries::new();
            let mut consistent = true;
            for shard in 0..SHARDS {
                if !self.log_path(shard).exists() {
                    continue;
                }
                let dir = self.index_dir(shard);
                let mut last = (Entries::new(), true);
                for _ in 0..3 {
                    let view = self.read_view(shard);
                    let mut rows = Entries::new();
                    let mut folded = BTreeSet::new();
                    if let Some(head) = view.head {
                        for bucket in 0..head.buckets() {
                            match read_page(&dir, bucket) {
                                Ok(Some((page, _, epoch))) => {
                                    if epoch > view.epoch {
                                        folded.extend(page.keys().copied());
                                    }
                                    rows.extend(
                                        page.into_iter()
                                            .filter(|(k, _)| head.bucket(k.1) == bucket),
                                    );
                                }
                                // A missing or corrupt page is empty to
                                // writers too; one a merge removed since is
                                // newer than the view, which the epoch check
                                // below finds.
                                Ok(None) => {}
                                Err(e)
                                    if e.kind() == io::ErrorKind::InvalidData
                                        || files::gone(&e) => {}
                                Err(e) => return Err(e),
                            }
                        }
                    }
                    // The segments' changes, oldest first, then the log's. A
                    // segment a spill merged or a fold applied since is gone:
                    // the read is tried again.
                    let mut changes = Changes::new();
                    let mut whole = true;
                    for segment in &view.overlay.segments {
                        match segment_all(&dir, segment) {
                            Ok(segment) => changes.extend(segment),
                            Err(e) if files::gone(&e) => whole = false,
                            // A corrupt segment is misses to readers too.
                            Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
                            Err(e) => return Err(e),
                        }
                    }
                    changes.extend(view.overlay.rows.iter().map(|(&k, &c)| (k, c)));
                    for (&key, change) in &changes {
                        if folded.contains(&key) {
                            continue;
                        }
                        match change {
                            Some(loc) => rows.insert(key, *loc),
                            None => rows.remove(&key),
                        };
                    }
                    #[cfg(test)]
                    self.pause("read");
                    let same = whole && self.read_view(shard).epoch == view.epoch;
                    last = (rows, same);
                    if same {
                        break;
                    }
                }
                consistent &= last.1;
                all.extend(last.0);
            }
            Ok((all, consistent))
        }

        /// The keys whose rows may name pack `id`: its footer's. `None` when
        /// it has no readable footer.
        fn footer_keys(&self, id: u128) -> Option<Vec<Key>> {
            let opened = self.open(id).ok()?;
            let frames = read_footer(&opened.file, opened.len.into_inner()).ok()?;
            Some(frames.into_iter().map(|(key, _, _)| key).collect())
        }

        /// Whether a run still holds pack `id`'s lease lock, committing
        /// its rows; a pack no run holds has all its rows committed.
        fn leased(&self, id: u128) -> bool {
            let marker = self.root.join(format!("{id:032x}.pending"));
            match File::open(marker) {
                Ok(file) => LockFile::from(file).try_lock_shared().is_err(),
                Err(error) => error.kind() != io::ErrorKind::NotFound,
            }
        }

        /// Removes the packs in `ids` from their home shards' tables, then
        /// their files, one shard lock at a time; the bytes removed.
        fn drop_packs(&self, ids: &[u128]) -> io::Result<u64> {
            let mut by_home = BTreeMap::<u8, Vec<u128>>::new();
            for &id in ids {
                by_home.entry(shard_of(id)).or_default().push(id);
            }
            let mut removed = 0;
            for (home, ids) in by_home {
                let mut shard = self.open_shard(home)?;
                for &id in &ids {
                    // Remove is idempotent at fold. Probing first would
                    // copy the entire pack directory for every replacement.
                    shard.push(Op::Untrack(id));
                }
                if shard.dirty() {
                    shard.commit(0, || Ok(()))?;
                }
                self.adopt(&shard);
                let mut gone = 0;
                for id in ids {
                    let path = self.path(id);
                    let size = std::fs::symlink_metadata(&path).map_or(0, |m| m.len());
                    // An open reader on Windows may postpone this; a later
                    // collection retries it.
                    if files::remove(&path).is_ok() {
                        gone += size;
                    }
                }
                if gone > 0 {
                    shard.removed(gone)?;
                }
                removed += gone;
            }
            Ok(removed)
        }

        /// Copies `sources`' frames into one new pack, taking no lock, then
        /// commits shard by shard, one lock at a time: each row still at
        /// its old range moves to the new pack. A source no key's row
        /// names any more is removed, as is the copy when no row took it.
        /// Rows never move into an existing pack, so a key found elsewhere
        /// in one shard stays elsewhere. Returns the bytes removed. Cost:
        /// the copied bytes, unlocked; the pages of the sources' keys.
        fn rewrite(&self, sources: &[Source]) -> io::Result<u64> {
            // A live publisher can still add indexed rows to this immutable
            // pack. Its unindexed frames are not dead space to compact away.
            if sources.iter().any(|source| self.leased(source.id)) {
                return Ok(0);
            }
            // The home of the first copied key, or of the first source when
            // nothing is live: the empty copy is then dropped with them.
            let home = sources
                .iter()
                .find_map(|s| s.copy.first())
                .map_or_else(|| shard_of(sources[0].id), |first| shard_of(first.0.1));
            let mut lease = self.lease(home)?;
            #[cfg(test)]
            self.pause("copy");
            let mut offset = 0_u64;
            let mut frames = Frames::new();
            let mut moved = BTreeMap::<u8, Vec<(Key, u128, u64, u64, u64)>>::new();
            for source in sources {
                let file = match self.open(source.id) {
                    Ok(opened) => opened.file,
                    // Another collection or merge took it first.
                    Err(e) if files::gone(&e) => return Ok(0),
                    Err(e) => return Err(e),
                };
                for &(key, from, len) in &source.copy {
                    let got = io::copy(&mut files::At(&file, from).take(len), &mut lease.file)?;
                    count!(merge_frames, 1);
                    count!(merge_bytes, got);
                    if got != len {
                        return Err(invalid("truncated cache pack during compaction"));
                    }
                    frames.push((key, offset, len));
                    moved
                        .entry(shard_of(key.1))
                        .or_default()
                        .push((key, source.id, from, len, offset));
                    offset += len;
                }
            }
            let foot = footer(&frames);
            lease.file.write_all(&foot)?;
            // The copy is as recently used as its newest source (#2842).
            if let Some(used) = sources
                .iter()
                .filter_map(|s| {
                    std::fs::symlink_metadata(self.path(s.id))
                        .ok()?
                        .modified()
                        .ok()
                })
                .max()
            {
                let _ = lease.file.set_modified(used);
            }
            let len = offset + foot.len() as u64;
            let new = lease.id;
            let mut keys = BTreeMap::<u8, Vec<(u128, Key)>>::new();
            let mut named = BTreeSet::new();
            for source in sources {
                for &key in &source.keys {
                    keys.entry(shard_of(key.1))
                        .or_default()
                        .push((source.id, key));
                }
            }
            let mut shards: Vec<u8> = moved.keys().chain(keys.keys()).copied().collect();
            shards.sort_stable();
            shards.dedup();
            shards.retain(|&s| s != home);
            shards.insert(0, home);
            let mut taken = false;
            for shard in shards {
                let moved = moved.remove(&shard).unwrap_or_default();
                let keys = keys.remove(&shard).unwrap_or_default();
                let apply = |txn: &mut Shard| -> io::Result<()> {
                    for (key, id, from, n, to) in moved {
                        if let Some(loc) = txn.get(key)?
                            && (loc.pack, loc.offset, loc.len) == (id, from, n)
                        {
                            txn.set(
                                key,
                                Location {
                                    pack: new,
                                    offset: to,
                                    ..loc
                                },
                            );
                            taken = true;
                        }
                    }
                    for (id, key) in keys {
                        if txn.get(key)?.is_some_and(|loc| loc.pack == id) {
                            named.insert(id);
                        }
                    }
                    if shard == home {
                        txn.track(new, len);
                    }
                    Ok(())
                };
                if shard == home {
                    // Readers holding pages from before may still name the
                    // old packs; they read the index again when one is gone.
                    self.commit_shard(shard, len, || self.finish(&mut lease), apply)?;
                } else {
                    self.commit_shard(shard, 0, || Ok(()), apply)?;
                }
            }
            drop(lease);
            let mut doomed: Vec<u128> = sources
                .iter()
                .map(|s| s.id)
                .filter(|id| !named.contains(id))
                .collect();
            if !taken {
                doomed.push(new);
            }
            self.drop_packs(&doomed)
        }

        /// Merges the smallest size class of tracked packs once it holds
        /// [`FANOUT`] packs, so their count stays bounded: about
        /// `FANOUT` per power of two up to [`FULL`]. Each frame is copied
        /// once per class it climbs. The tables, footers and pages are
        /// read with no lock and the copy is made with none (`rewrite`).
        /// Cost: the home shards' pack tables, the merged bytes, their
        /// footers and the pages of their rows; no directory walk.
        fn merge_small(&self, homes: u32) -> io::Result<()> {
            // What this run reads: its own snapshot, kept apart from the
            // one its reads use.
            let mut snapshot = Snapshot::default();
            let mut classes = BTreeMap::<u32, Vec<u128>>::new();
            for shard in 0..SHARDS {
                if homes & (1 << shard) == 0 || !self.log_path(shard).exists() {
                    continue;
                }
                let view = self.read_view(shard);
                let mut table = Txn::open(self.index_dir(shard))?.table()?.clone();
                for (&id, &len) in &view.overlay.table {
                    match len {
                        Some(len) => table.insert(id, len),
                        None => table.remove(&id),
                    };
                }
                for (id, len) in table {
                    if len < FULL && born(id) != 0 {
                        classes.entry(len.max(1).ilog2()).or_default().push(id);
                    }
                }
                snapshot.views.insert(shard, view);
            }
            // A leased pack is still being written: one a run beside others
            // appends to stays leased until that run ends (#2842).
            let Some(ids) = classes.into_values().find_map(|ids| {
                let free: Vec<u128> = ids
                    .into_iter()
                    .filter(|&id| !self.leased(id))
                    .take(FANOUT)
                    .collect();
                (free.len() >= FANOUT).then_some(free)
            }) else {
                return Ok(());
            };
            let mut sources = Vec::with_capacity(FANOUT);
            let mut lost = Vec::new();
            for id in ids {
                match self.source(&mut snapshot, id) {
                    Ok(source) => sources.push(source),
                    // A pack another merge removed, or one without a footer,
                    // leaves the table; a collection's walk still finds it.
                    Err(_) => lost.push(id),
                }
            }
            if sources.len() >= 2 {
                self.rewrite(&sources)?;
            }
            for id in lost {
                self.commit_shard(shard_of(id), 0, || Ok(()), |shard| shard.untrack(id))?;
            }
            Ok(())
        }

        /// Pack `id` as a merge's source: the frames its footer lists whose
        /// rows, as `snapshot` reads them, still name them, and every key of
        /// its footer.
        fn source(&self, snapshot: &mut Snapshot, id: u128) -> io::Result<Source> {
            let opened = self.open(id)?;
            let frames = read_footer(&opened.file, opened.len.into_inner())?;
            let mut copy = Frames::new();
            for &(key, from, len) in &frames {
                if self
                    .locate(snapshot, key)
                    .is_some_and(|l| (l.pack, l.offset, l.len) == (id, from, len))
                {
                    copy.push((key, from, len));
                }
            }
            let keys = frames.into_iter().map(|(key, _, _)| key).collect();
            Ok(Source { id, copy, keys })
        }

        /// The last run of a group merges the packs made since the group
        /// began, `start` in Unix milliseconds, into one (#2842). Runs that
        /// check one input together split its entries between them by
        /// their claims, each publishing its share into its own pack, so a
        /// later run of that input would open one pack per run that
        /// computed a part of it, where a run alone wrote one. As git's
        /// `repack -d` rolls a burst of small packs into one, and with the
        /// same copy as [`Store::merge_small`], their live frames go into
        /// one pack. A pack's ID says when it was made ([`pack_id`]), so the
        /// group's are found in the pack tables with no list. Packs of
        /// [`FULL`] size or more stay, as they do for that merge, and a
        /// leased one is still being written. Cost: the 16 pack tables; the
        /// live bytes the group's packs hold, copied once, by one run; their
        /// footers and the pages of their rows.
        fn consolidate(&self, start: u128) -> io::Result<()> {
            let mut snapshot = Snapshot::default();
            let mut sources = Vec::new();
            for (id, len) in self.tables()? {
                if born(id) == 0 || born(id) < start || len >= FULL || self.leased(id) {
                    continue;
                }
                // A pack merged or evicted since, or a crashed run's that
                // has no footer, is not merged.
                if let Ok(source) = self.source(&mut snapshot, id) {
                    sources.push(source);
                }
            }
            if sources.len() >= 2 {
                self.rewrite(&sources)?;
            }
            Ok(())
        }

        /// Every tracked pack and its length: each shard's pack table with
        /// its log applied, read with no lock.
        fn tables(&self) -> io::Result<BTreeMap<u128, u64>> {
            let mut all = BTreeMap::new();
            for shard in 0..SHARDS {
                if !self.log_path(shard).exists() {
                    continue;
                }
                let view = self.read_view(shard);
                let mut table = Txn::open(self.index_dir(shard))?.table()?.clone();
                for (&id, &len) in &view.overlay.table {
                    match len {
                        Some(len) => table.insert(id, len),
                        None => table.remove(&id),
                    };
                }
                all.extend(table);
            }
            Ok(all)
        }

        /// A command's settlement (#1932): this run's remaining recency
        /// marks, one shard at a time, the footer of a pack it appended to,
        /// and, after a publication, one small merge. Then it leaves the
        /// runs, and the last run of a group merges the group's packs
        /// ([`Store::consolidate`]). Then, reading the shards' running
        /// totals with no lock, a cache over `cap` has its least recently
        /// used packs removed ([`Store::evict_packs`]). Whether a collection
        /// is wanted: the total is unknown, or still over the cap. It never
        /// walks or reads the whole index. Cost: O(marks), one bounded merge,
        /// 112 bytes per shard, and the group's merge and the eviction when
        /// they happen.
        pub(super) fn settle(&self, cap: u64) -> io::Result<bool> {
            if !is_real_dir(&self.root) {
                return Ok(false);
            }
            for shard in self.touched_shards() {
                self.commit_shard(shard, 0, || Ok(()), |_| Ok(()))?;
            }
            self.finish_active()?;
            let published = self.published.swap(0, Ordering::Relaxed);
            if published != 0 {
                self.merge_small(published)?;
            }
            if let Some(start) = self.leave() {
                self.consolidate(start)?;
            }
            Ok(match self.total() {
                None => true,
                Some(total) if total > cap => self.evict_packs(cap, total)? > cap,
                Some(_) => false,
            })
        }

        /// Holds the cap as a command ends (#2842): the cache's `total` is
        /// over `cap`, so it removes whole packs, least recently used first,
        /// until the rest fit 90% of the cap, as `CacheLib`'s flash cache
        /// evicts whole regions in LRU order, and ccache cleans a directory
        /// down to `limit_multiple` by mtime. A pack's last use is its
        /// mtime: written at publication, kept by a merge as its sources'
        /// newest, and renewed by each run that reads it
        /// ([`Store::mark_pack`]). A victim's rows that still name it are
        /// removed shard by shard, under each shard's lock, before the file
        /// goes, so a reader finds a miss, never a lost pack. A leased pack
        /// stays: its run is still writing it. Rows of a merge's in-flight
        /// copy are moved only while they still name their source, so a
        /// copy of a victim takes none and is dropped. Unlike the
        /// collection, it compacts no surviving pack, finds no untracked
        /// one, and keeps no hot row of a cold pack. Cost: each shard's pack table and one
        /// `stat` per tracked pack, a bounded count (#1932, "Bounded pack
        /// count"); the victims' footers and the pages of their keys; one
        /// commit per shard those keys fall in and per home shard, and an
        /// unlink per victim. The 10% left free spreads that over the next
        /// tenth of the cap that runs write. The total left.
        fn evict_packs(&self, cap: u64, total: u64) -> io::Result<u64> {
            let low = cap / 10 * 9;
            let mut packs = Vec::new();
            for id in self.tables()?.into_keys() {
                if let Ok(meta) = std::fs::symlink_metadata(self.path(id)) {
                    let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    packs.push((used, id, meta.len()));
                }
            }
            packs.sort_stable();
            // The index and the logs, which no pack eviction shrinks: past
            // the low-water mark alone, only a collection's fold reaches it.
            let packed: u64 = packs.iter().map(|&(_, _, len)| len).sum();
            if total.saturating_sub(packed) > low {
                return Ok(total);
            }
            let mut victims = Vec::new();
            let mut rows = BTreeMap::<u8, Vec<(Key, u128)>>::new();
            let mut freed = 0_u64;
            for (_, id, len) in packs {
                if total.saturating_sub(freed) <= low {
                    break;
                }
                if self.leased(id) {
                    continue;
                }
                // A pack without a footer is the collection's to judge.
                let Some(keys) = self.footer_keys(id) else {
                    continue;
                };
                for key in keys {
                    rows.entry(shard_of(key.1)).or_default().push((key, id));
                }
                victims.push(id);
                freed = freed.saturating_add(len);
            }
            count!(packs_evicted, victims.len());
            // One commit per shard of the victims' keys, then one per home.
            for (shard, rows) in rows {
                self.commit_shard(
                    shard,
                    0,
                    || Ok(()),
                    |txn| {
                        for (key, id) in rows {
                            if txn.get(key)?.is_some_and(|loc| loc.pack == id) {
                                txn.remove(key)?;
                            }
                        }
                        Ok(())
                    },
                )?;
            }
            Ok(total.saturating_sub(self.drop_packs(&victims)?))
        }

        /// The cache's bytes: the sum of the shards' running totals, read
        /// from their logs' headers with no lock, but for those this process
        /// just wrote, and the logs themselves, which the totals leave out
        /// as at most [`FOLD_AT`] bytes each, but which a cap on the
        /// directory counts (#2842). `None` when a total is unknown or torn.
        /// Cost: 112 bytes and one `fstat` per shard.
        fn total(&self) -> Option<u64> {
            let mut total = 0_u64;
            // The shards this process just committed to: their totals as it
            // left them, with no read.
            let known: BTreeMap<u8, Option<u64>> = (0..SHARDS)
                .filter_map(|shard| {
                    let state = self.state(shard);
                    let view = state.as_ref()?.views.get(&shard)?;
                    view.committed.then_some((shard, view.total))
                })
                .collect();
            for shard in 0..SHARDS {
                let path = self.log_path(shard);
                let file = match File::open(&path) {
                    Ok(file) => file,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(_) => return None,
                };
                total = total.saturating_add(file.metadata().ok()?.len());
                if let Some(&known) = known.get(&shard) {
                    total = total.saturating_add(known?);
                    continue;
                }
                let mut bytes = Vec::with_capacity(LOG_HEADER);
                file.take(LOG_HEADER as u64).read_to_end(&mut bytes).ok()?;
                total = total.saturating_add(LogHeader::decode(&bytes)?.total?);
            }
            Some(total)
        }

        /// The collection (#1932): the only work that grows with the
        /// cache, run by `hd cache gc` and at most once per interval. It
        /// walks and reads the whole index with no lock, evicts the least
        /// recently used rows down to 90% of `cap`, removes packs no row
        /// names, compacts packs with dead bytes, sweeps crashed writers'
        /// files, and records each shard's total. Each shard lock covers
        /// that shard's commits only, never the walk or a copy.
        pub(super) fn collect(&self, cap: u64) -> io::Result<Collected> {
            if !is_real_dir(&self.root) {
                return Ok(Collected {
                    before: 0,
                    after: 0,
                });
            }
            // Eviction sees this run's marks.
            for shard in self.touched_shards() {
                self.commit_shard(shard, 0, || Ok(()), |_| Ok(()))?;
            }
            let mut inv = self.walk()?;
            let before = inv.total;
            // The run records no run used for [`RECORD_AGE`] go, so the
            // records of commands no longer run do not pile up; the walk's
            // one listing of `runs/` found them.
            for (shard, len, path) in std::mem::take(&mut inv.stale_records) {
                if files::remove(&path).is_ok() {
                    inv.total = inv.total.saturating_sub(len);
                    inv.records[usize::from(shard)] -= len;
                }
            }
            let (mut entries, consistent) = self.read_all()?;
            // A row past its walked pack is dead for good: packs are
            // immutable. One naming a pack the walk missed may be newer
            // than the walk; the commit looks again.
            let mut suspects = Vec::new();
            entries.retain(|&key, loc| {
                let fits = inv.packs.get(&loc.pack).is_some_and(|len| {
                    loc.offset
                        .checked_add(loc.len)
                        .is_some_and(|end| end <= *len)
                });
                if !fits {
                    suspects.push((key, *loc));
                }
                fits
            });
            // The run records stay until they age out: the rows fit what
            // they leave of the cap.
            let records = inv.records.iter().sum::<u64>();
            let mut victims = if consistent {
                self.expired(&entries)
            } else {
                Vec::new()
            };
            let retired = !victims.is_empty();
            for (key, _) in &victims {
                entries.remove(key);
            }
            let size = Self::victims(&entries, cap.saturating_sub(records), &inv.page_bytes);
            for (key, _) in &size {
                entries.remove(key);
            }
            victims.extend(size);
            let mut rows_of = BTreeMap::<u128, Frames>::new();
            for (&key, loc) in &entries {
                rows_of
                    .entry(loc.pack)
                    .or_default()
                    .push((key, loc.offset, loc.len));
            }
            // Footers are immutable: read them before taking a lock.
            let dead: Vec<(u128, Option<Vec<Key>>)> = inv
                .packs
                .keys()
                .filter(|id| !rows_of.contains_key(id))
                .map(|&id| {
                    (
                        id,
                        self.footer_keys(id).or_else(|| consistent.then(Vec::new)),
                    )
                })
                .collect();
            let doomed = self.evict(&inv, &suspects, &victims, &dead)?;
            // Packs no row names: no lock, as no row can name them again.
            for id in doomed {
                let _ = files::remove(&self.path(id));
            }
            let over = before > cap;
            for (id, copy) in rows_of {
                let physical = inv.packs.get(&id).copied().unwrap_or(0);
                let live = copy
                    .iter()
                    .map(|&(_, _, len)| len + FOOT_ROW as u64)
                    .sum::<u64>()
                    + HEADER as u64;
                if live < physical && (over || live.saturating_mul(4) < physical.saturating_mul(3))
                {
                    let keys = self.footer_keys(id).or_else(|| {
                        consistent.then(|| copy.iter().map(|&(key, _, _)| key).collect())
                    });
                    if let Some(keys) = keys {
                        self.rewrite(&[Source { id, copy, keys }])?;
                    }
                }
            }
            self.merge_small(u32::MAX)?;
            // A collection folds every log last: readers' logs start short,
            // and buckets its evictions emptied merge.
            for shard in 0..SHARDS {
                if self.log_path(shard).exists() {
                    let mut txn = self.open_shard(shard)?;
                    // A large retirement may already have folded the
                    // tombstones in commit, leaving an empty log.
                    if txn.end > LOG_HEADER as u64 || retired {
                        txn.fold_pages(retired)?;
                    }
                    // Segments are written and named under this lock: one the
                    // walk found that the log does not name is a crash's.
                    for (_, id, path) in inv.segments.iter().filter(|r| r.0 == shard) {
                        if !txn.overlay.segments.iter().any(|r| r.id == *id) {
                            let _ = remove_missing_ok(path);
                        }
                    }
                    self.adopt(&txn);
                }
            }
            let after = self.walk()?;
            let mut total = 0_u64;
            for shard in 0..SHARDS {
                let homes = after.packs.keys().any(|&id| shard_of(id) == shard)
                    || after.records[usize::from(shard)] > 0;
                if !homes && !self.log_path(shard).exists() {
                    continue;
                }
                let mut txn = self.open_shard(shard)?;
                // The shard's log and index, the packs it tracks or would,
                // the packs published into its table since the walk, and
                // the run records it counts.
                let mut bytes = after.index[usize::from(shard)] + after.records[usize::from(shard)];
                bytes += after
                    .packs
                    .iter()
                    .filter(|(id, _)| shard_of(**id) == shard)
                    .map(|(_, len)| len)
                    .sum::<u64>();
                bytes += txn
                    .table()?
                    .iter()
                    .filter(|(id, _)| !after.packs.contains_key(id))
                    .map(|(_, len)| len)
                    .sum::<u64>();
                txn.set_total(bytes)?;
                self.adopt(&txn);
                total = total.saturating_add(bytes);
            }
            Ok(Collected {
                before,
                after: total,
            })
        }

        /// Cargo's shared-storage GC marks recently used manifests before
        /// sweeping objects. Here a recent row keeps its whole toolchain.
        /// Only full collection with old rows reads headers, once per row,
        /// in pack order with one file open. O(n log n) time for n rows
        /// (as for LRU eviction), O(n) space. Never on the lookup path.
        fn expired(&self, entries: &Entries) -> Vec<(Key, Location)> {
            let cutoff = unix_now().saturating_sub(RETENTION.as_secs());
            if entries.values().all(|loc| loc.used >= cutoff) {
                return Vec::new();
            }
            let mut rows: Vec<_> = entries.iter().collect();
            rows.sort_stable_by_key(|(_, loc)| (loc.pack, loc.offset));
            let mut live = BTreeSet::new();
            let mut old = Vec::new();
            for pack in rows.chunk_by(|a, b| a.1.pack == b.1.pack) {
                let Ok(file) = self.open(pack[0].1.pack) else {
                    // An incomplete inventory cannot establish inactivity.
                    return Vec::new();
                };
                for &(&key, &loc) in pack {
                    let mut header = [0; crate::store::HEADER_LEN];
                    if loc.len < header.len() as u64 {
                        continue;
                    }
                    if files::read_exact_at(&file.file, &mut header, loc.offset).is_err() {
                        return Vec::new();
                    }
                    let Ok(h) = crate::store::decode_header(&header) else {
                        continue;
                    };
                    if (h.kind as u16, h.key.0) != key {
                        continue;
                    }
                    let id = h.toolchain.0;
                    if loc.used >= cutoff {
                        live.insert(id);
                    } else {
                        old.push((id, key, loc));
                    }
                }
            }
            old.into_iter()
                .filter_map(|(id, key, loc)| {
                    (born(loc.pack) == 0 || !live.contains(&id)).then_some((key, loc))
                })
                .collect()
        }

        /// The least recently used rows to evict, oldest first, ties by
        /// key, when the live set and the index it needs exceed `cap`: down
        /// to 90% of it. Dead bytes never evict a live set that fits.
        /// `pages` holds each shard's page bytes now.
        fn victims(
            entries: &Entries,
            cap: u64,
            pages: &[u64; SHARDS as usize],
        ) -> Vec<(Key, Location)> {
            let mut rows_per_pack = BTreeMap::<u128, usize>::new();
            let mut rows_per_shard = [0_usize; SHARDS as usize];
            for (key, loc) in entries {
                *rows_per_pack.entry(loc.pack).or_default() += 1;
                rows_per_shard[usize::from(shard_of(key.1))] += 1;
            }
            // What the live set keeps: each frame with its footer row, each
            // pack with its trailer and table row, and in each shard that
            // keeps a row, its head and the pages its fold leaves: one per
            // bucket, a bucket per half load at most, and never more pages
            // than its rows fill. A shard with no row has no files.
            let overhead = |shards: &[usize; SHARDS as usize], packs: usize| -> u64 {
                let index: u64 = shards
                    .iter()
                    .zip(pages)
                    .filter(|(n, _)| **n > 0)
                    .map(|(&n, &bytes)| {
                        let buckets = n.div_ceil(usize::try_from(LOAD / 2).expect("small"));
                        let fold = (n.div_ceil(SLOTS) * page_len(0)) as u64;
                        HEAD_LEN as u64 + bytes.max(fold).min((buckets * page_len(0)) as u64)
                    })
                    .sum();
                index + (packs * (TABLE_ROW + HEADER)) as u64
            };
            let mut live = entries
                .values()
                .map(|loc| loc.len + FOOT_ROW as u64)
                .sum::<u64>();
            let kept = |live: u64, shards: &[usize; SHARDS as usize], packs: usize| {
                live.saturating_add(overhead(shards, packs))
            };
            let mut victims = Vec::new();
            if kept(live, &rows_per_shard, rows_per_pack.len()) <= cap {
                return victims;
            }
            let mut order = entries
                .iter()
                .map(|(&key, loc)| (loc.used, key))
                .collect::<Vec<_>>();
            order.sort_stable();
            for (_, key) in order {
                if kept(live, &rows_per_shard, rows_per_pack.len()) <= cap.saturating_mul(9) / 10 {
                    break;
                }
                let loc = entries[&key];
                live -= loc.len + FOOT_ROW as u64;
                rows_per_shard[usize::from(shard_of(key.1))] -= 1;
                if let Some(rows) = rows_per_pack.get_mut(&loc.pack) {
                    *rows -= 1;
                    if *rows == 0 {
                        rows_per_pack.remove(&loc.pack);
                    }
                }
                victims.push((key, loc));
            }
            victims
        }

        /// The collection's eviction commits, one shard at a time: rows
        /// whose pack is gone or too short, unchanged victims, crashed
        /// temporary files and pages past the last bucket, whose writers
        /// would hold that shard's lock. Then the dead packs that no run
        /// holds and no key's row names leave their tables; the caller
        /// removes their files. Last, leases whose lock is free. Cost: the
        /// pages of those rows and keys, and the crashed files.
        fn evict(
            &self,
            inv: &Inventory,
            suspects: &[(Key, Location)],
            victims: &[(Key, Location)],
            dead: &[(u128, Option<Vec<Key>>)],
        ) -> io::Result<Vec<u128>> {
            let mut work = BTreeMap::<u8, Vec<(Key, Location, bool)>>::new();
            for &(key, loc) in suspects {
                work.entry(shard_of(key.1))
                    .or_default()
                    .push((key, loc, true));
            }
            for &(key, loc) in victims {
                work.entry(shard_of(key.1))
                    .or_default()
                    .push((key, loc, false));
            }
            // A pack a run still holds is committing rows: it stays. Every
            // other pack's rows are all committed, so a check after this
            // point sees them.
            let mut keys = BTreeMap::<u8, Vec<(u128, Key)>>::new();
            let mut named = BTreeSet::new();
            for (id, list) in dead {
                if self.leased(*id) {
                    named.insert(*id);
                    continue;
                }
                match list {
                    Some(list) => {
                        for &key in list {
                            keys.entry(shard_of(key.1)).or_default().push((*id, key));
                        }
                    }
                    None => {
                        named.insert(*id);
                    }
                }
            }
            for shard in 0..SHARDS {
                if !self.log_path(shard).exists() && !is_real_dir(&self.index_dir(shard)) {
                    continue;
                }
                let mut txn = self.open_shard(shard)?;
                for (key, loc, suspect) in work.remove(&shard).unwrap_or_default() {
                    // A row hit or replaced since the read stays.
                    if txn.get(key)? != Some(loc) {
                        continue;
                    }
                    // A pack that cannot be read is a miss: its row goes.
                    let gone = !suspect
                        || std::fs::symlink_metadata(self.path(loc.pack)).map_or(true, |meta| {
                            !meta.file_type().is_file()
                                || loc
                                    .offset
                                    .checked_add(loc.len)
                                    .is_none_or(|end| end > meta.len())
                        });
                    if gone {
                        txn.remove(key)?;
                    }
                }
                for (id, key) in keys.remove(&shard).unwrap_or_default() {
                    if txn.get(key)?.is_some_and(|loc| loc.pack == id) {
                        named.insert(id);
                    }
                }
                // Tracked packs that no longer exist leave the table.
                let tracked: Vec<u128> = txn.table()?.keys().copied().collect();
                for id in tracked {
                    if !inv.packs.contains_key(&id) && !self.path(id).try_exists()? {
                        txn.untrack(id)?;
                    }
                }
                if txn.dirty() {
                    txn.commit(0, || Ok(()))?;
                }
                for (_, path) in inv.temps.iter().filter(|(s, _)| *s == shard) {
                    let _ = std::fs::remove_file(path);
                }
                let buckets = txn.txn()?.head.buckets();
                for &(_, bucket) in inv.pages.iter().filter(|(s, _)| *s == shard) {
                    if bucket >= buckets {
                        let _ = files::remove(&self.index_dir(shard).join(page_name(bucket)));
                    }
                }
                self.adopt(&txn);
            }
            let doomed: Vec<u128> = dead
                .iter()
                .map(|(id, _)| *id)
                .filter(|id| !named.contains(id))
                .collect();
            let mut by_home = BTreeMap::<u8, Vec<u128>>::new();
            for &id in &doomed {
                by_home.entry(shard_of(id)).or_default().push(id);
            }
            for (home, ids) in by_home {
                self.commit_shard(
                    home,
                    0,
                    || Ok(()),
                    |shard| {
                        for id in ids {
                            shard.untrack(id)?;
                        }
                        Ok(())
                    },
                )?;
            }
            // Markers are locked before naming; payload creation follows
            // the marker. A free or absent marker proves its writer ended.
            for path in &inv.pending {
                let id = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| {
                        name.strip_suffix(".pending")
                            .or_else(|| name.strip_suffix(".data"))
                    })
                    .and_then(parse_key);
                if id.is_some_and(|id| !self.leased(id.0)) {
                    let _ = std::fs::remove_file(path);
                }
            }
            for path in &inv.abandoned {
                let _ = std::fs::remove_file(path);
            }
            // A claim whose lock is free has no run computing its entry: a
            // crashed holder's. It goes as a holder lets one go ([`Held`]),
            // so a run that opened it before reads the byte and opens the
            // path again.
            for path in &inv.claims {
                if let Ok(file) = OpenOptions::new().read(true).write(true).open(path) {
                    let lock = LockFile::from(file);
                    if lock.try_lock().is_ok() {
                        drop(Held {
                            lock,
                            path: path.clone(),
                        });
                    }
                }
            }
            Ok(doomed)
        }

        /// Best-effort physical accounting also works when no lock can be
        /// opened; a failed GC must not report zero data.
        pub(super) fn bytes(&self) -> u64 {
            if !is_real_dir(&self.root) {
                return 0;
            }
            self.walk().map_or(0, |inv| inv.total)
        }

        /// Names this run for its record ([`Record`]): `name` is the
        /// caller's, the same for each run of one command in one place.
        pub(super) fn with_record(&mut self, name: Hash128) {
            self.record = Some(Record {
                dir: self.root.join("runs"),
                name: format!("{:032x}", name.0),
                shard: shard_of(name.0),
                loaded: std::sync::OnceLock::new(),
                seen: Mutex::new(Entries::new()),
            });
        }

        /// Writes this run's record when its set of keys and locations
        /// differs from the one it read, so a warm run that changed
        /// nothing writes nothing. A failed write leaves the old record,
        /// which is only ever a hint. Cost: one file of a row per key the
        /// run used, written whole.
        pub(super) fn write_record(&self) {
            let Some(record) = &self.record else { return };
            let seen = std::mem::take(&mut *record.seen());
            if seen.is_empty() || record.loaded.get() == Some(&seen) {
                return;
            }
            let Some(len) = record_len(seen.len()).filter(|&l| l <= MAX_INDEX) else {
                return;
            };
            let bytes = frame(*RECORD_MAGIC, &seen, len, 0);
            let path = record.dir.join(&record.name);
            let old = std::fs::symlink_metadata(&path).map_or(0, |m| m.len());
            let written = replace_file(&record.dir, &record.name, &bytes).or_else(|e| {
                if e.kind() != io::ErrorKind::NotFound {
                    return Err(e);
                }
                std::fs::create_dir_all(&record.dir)?;
                replace_file(&record.dir, &record.name, &bytes)
            });
            if written.is_err() {
                return;
            }
            // The cap counts the record, so settlement and collection
            // hold the whole cache under it: its shard's total moves by
            // the bytes the write added or took. Two runs of one command
            // that write at once may count one write twice; the next
            // collection's walk sets the total from the files.
            let new = bytes.len() as u64;
            let (grew, shrank) = (new.saturating_sub(old), old.saturating_sub(new));
            let _ = self.commit_shard(
                record.shard,
                grew,
                || Ok(()),
                |shard| {
                    if shrank > 0 {
                        shard.removed(shrank)
                    } else {
                        Ok(())
                    }
                },
            );
        }

        pub(super) fn was_used(&self) -> bool {
            self.used.load(Ordering::Relaxed) != 0
        }

        /// Every indexed entry: kind, key, pack file, offset, length, last
        /// use and the pack's length, `None` when it is missing. It holds
        /// every shard's lock, taken in shard order, so no merge or GC
        /// moves a row or removes its pack between reading the row and the
        /// pack's length; nothing else holds two shard locks, so this
        /// cannot deadlock. Locks it cannot take, as in a read-only cache,
        /// it skips. It reads the whole index: for tests and tools.
        pub(super) fn entries(&self) -> Vec<IndexedEntry> {
            if !is_real_dir(&self.root) {
                return Vec::new();
            }
            let mut shards: Vec<Shard> = (0..SHARDS)
                .filter(|&s| self.log_path(s).exists())
                .filter_map(|s| self.open_shard(s).ok())
                .collect();
            let mut rows = Entries::new();
            for shard in &mut shards {
                if let Ok(all) = shard.all() {
                    rows.extend(all);
                }
            }
            let mut packs = BTreeMap::<u128, Option<u64>>::new();
            rows.into_iter()
                .filter_map(|((kind, key), l)| {
                    let pack = self.path(l.pack);
                    let pack_len = *packs.entry(l.pack).or_insert_with(|| {
                        std::fs::symlink_metadata(&pack)
                            .ok()
                            .filter(|m| m.file_type().is_file())
                            .map(|m| m.len())
                    });
                    Some(IndexedEntry {
                        kind: EntryKind::ALL.into_iter().find(|k| *k as u16 == kind)?,
                        key: Hash128(key),
                        pack,
                        pack_len,
                        offset: l.offset,
                        len: l.len,
                        used: l.used,
                    })
                })
                .collect()
        }

        /// Sets an entry's last use, as if hit then; false when absent.
        pub(super) fn set_used(
            &self,
            kind: EntryKind,
            key: &Hash128,
            used: u64,
        ) -> io::Result<bool> {
            let mut shard = self.open_shard(shard_of(key.0))?;
            let k = (kind as u16, key.0);
            let Some(loc) = shard.get(k)? else {
                return Ok(false);
            };
            shard.set(k, Location { used, ..loc });
            shard.commit(0, || Ok(()))?;
            self.adopt(&shard);
            Ok(true)
        }
    }
    #[cfg(test)]
    mod tests {
        use super::super::DiskStore;
        use super::*;
        use crate::store::CacheStore;
        use std::time::{Duration, Instant};

        fn scratch(label: &str) -> PathBuf {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/hd_cache-tests")
                .join(format!("packed-{label}-{:032x}", unique()));
            std::fs::create_dir_all(&path).unwrap();
            path
        }
        fn item(key: u128, bytes: &[u8]) -> (EntryKind, Hash128, Arc<[u8]>) {
            (EntryKind::Check, Hash128(key), Arc::from(bytes))
        }
        fn ages(store: &Store, times: &[(u128, u64)]) {
            for &(key, at) in times {
                assert!(store.set_used(EntryKind::Check, &Hash128(key), at).unwrap());
            }
        }
        /// Every indexed row of `store`.
        fn load(store: &Store) -> Entries {
            let mut all = Entries::new();
            for shard in 0..SHARDS {
                if store.log_path(shard).exists() {
                    all.extend(store.open_shard(shard).unwrap().all().unwrap());
                }
            }
            all
        }
        /// A pack of `frames` entries of `bytes` bytes, footer included.
        fn pack_len(frames: usize, bytes: usize) -> u64 {
            (frames * (bytes + FOOT_ROW) + HEADER) as u64
        }
        /// A folded index of one page and a table of `packs` packs.
        fn index_len(packs: usize) -> u64 {
            (HEAD_LEN + page_len(1) + HEADER + packs * TABLE_ROW) as u64
        }
        /// Makes shard 0's running total unknown, as a torn header leaves
        /// it.
        fn unrecorded(store: &Store) {
            let mut shard = store.open_shard(0).unwrap();
            shard.header.total = None;
            shard.write_header().unwrap();
            store.adopt(&shard);
        }

        #[test]
        fn an_entry_too_large_to_keep_loses_only_itself() {
            let root = scratch("too-large");
            let store = Store::new(&root);
            let large = vec![7; usize::try_from(MAX_ENTRY).unwrap() + 1];
            store
                .publish(&[item(1, b"before"), item(2, &large), item(3, b"after")])
                .unwrap();
            store.publish(&[item(4, b"later")]).unwrap();
            store.publish(&[item(5, &large)]).unwrap();
            let store = Store::new(&root);
            let get = |key| store.get(EntryKind::Check, &Hash128(key));
            assert_eq!(get(1).as_deref(), Some(b"before".as_slice()));
            assert_eq!(get(2), None);
            assert_eq!(get(3).as_deref(), Some(b"after".as_slice()));
            assert_eq!(get(4).as_deref(), Some(b"later".as_slice()));
            assert_eq!(get(5), None);
        }

        #[test]
        fn batch_and_same_key_updates_keep_the_final_complete_bytes() {
            let root = scratch("batch");
            let store = Store::new(&root);
            store
                .publish(&[item(1, b"first"), item(2, b"other"), item(1, b"last")])
                .unwrap();
            assert_eq!(
                store.get(EntryKind::Check, &Hash128(1)).as_deref(),
                Some(b"last".as_slice())
            );
            store.publish(&[item(1, b"replacement")]).unwrap();
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(1))
                    .as_deref(),
                Some(b"replacement".as_slice())
            );
            assert_eq!(load(&store).len(), 2);
        }

        #[test]
        fn independent_publishers_merge_without_lost_or_partial_entries() {
            let root = scratch("publishers");
            std::thread::scope(|scope| {
                for key in 0..16_u8 {
                    let root = &root;
                    scope.spawn(move || {
                        let store = Store::new(root);
                        for n in 0..4 {
                            store.publish(&[item(u128::from(key), &[key, n])]).unwrap();
                        }
                    });
                }
            });
            let reader = Store::new(&root);
            assert_eq!(reader.entries().len(), 16);
            for key in 0..16_u8 {
                assert_eq!(
                    reader
                        .get(EntryKind::Check, &Hash128(u128::from(key)))
                        .as_deref(),
                    Some([key, 3].as_slice())
                );
            }
        }

        /// Splits keep every key findable, by readers and writers, and a
        /// split that stopped after its first page write loses nothing.
        #[test]
        fn buckets_split_and_merge_without_losing_a_key() {
            let root = scratch("split");
            let store = Store::new(&root);
            for chunk in 0..20_u128 {
                let batch: Vec<_> = (chunk * 50..(chunk + 1) * 50)
                    .map(|k| item(k.wrapping_mul(0x9e37_79b9_7f4a_7c15), &k.to_le_bytes()))
                    .collect();
                store.publish(&batch).unwrap();
            }
            let reader = Store::new(&root);
            for k in 0..1000_u128 {
                let key = Hash128(k.wrapping_mul(0x9e37_79b9_7f4a_7c15));
                assert_eq!(
                    reader.get(EntryKind::Check, &key).as_deref(),
                    Some(k.to_le_bytes().as_slice())
                );
            }
            let mut shard = store.open_shard(0).unwrap();
            shard.fold().unwrap();
            assert_eq!(shard.txn().unwrap().head.rows, 1000);
            assert_eq!(shard.txn().unwrap().head.buckets(), 29);
            drop(shard);
            // A fold that crashed after its superset page writes, before
            // the head: the old head still finds every row.
            let mut shard = store.open_shard(0).unwrap();
            let epoch = shard.header.epoch;
            let txn = shard.txn().unwrap();
            let before = txn.head;
            for k in 1000..1100_u128 {
                txn.set(
                    (EntryKind::Check as u16, k),
                    Location {
                        pack: 1,
                        offset: 0,
                        len: 0,
                        used: 0,
                    },
                )
                .unwrap();
            }
            assert!(txn.head.buckets() > before.buckets());
            for (&bucket, page) in &txn.pages {
                let mut rows = page.rows.clone();
                rows.extend(
                    page.disk
                        .iter()
                        .filter(|(k, _)| !page.rows.contains_key(k))
                        .map(|(k, l)| (*k, *l)),
                );
                if bucket < before.buckets() {
                    replace_file(&txn.dir, &page_name(bucket), &page_encode(&rows, epoch)).unwrap();
                }
            }
            drop(shard);
            let reader = Store::new(&root);
            for k in 0..1000_u128 {
                let key = Hash128(k.wrapping_mul(0x9e37_79b9_7f4a_7c15));
                assert!(reader.get(EntryKind::Check, &key).is_some(), "{k}");
            }
            // Eviction merges buckets back and leaves no page, head or table.
            store.collect(0).unwrap();
            // cost: a test listing one small directory.
            assert!(
                std::fs::read_dir(store.index_dir(0))
                    .unwrap()
                    .next()
                    .is_none()
            );
        }

        #[test]
        fn a_partly_indexed_pack_stays_whole_until_every_shard_commits() {
            let root = scratch("partly-indexed-lease");
            let store = Store::new(&root);
            let a = (EntryKind::Check as u16, 1);
            let b = (EntryKind::Check as u16, (1_u128 << 124) | 2);
            let mut lease = store.lease(0).unwrap();
            let id = lease.id;
            lease.file.write_all(&[7; 4000]).unwrap();
            lease.file.write_all(&[9; 4000]).unwrap();
            let tail = footer(&vec![(a, 0, 4000), (b, 4000, 4000)]);
            lease.file.write_all(&tail).unwrap();
            store
                .commit_shard(
                    0,
                    8000 + tail.len() as u64,
                    || store.finish(&mut lease),
                    |shard| {
                        shard.set(
                            a,
                            Location {
                                pack: id,
                                offset: 0,
                                len: 4000,
                                used: unix_now(),
                            },
                        );
                        shard.track(id, 8000 + tail.len() as u64);
                        Ok(())
                    },
                )
                .unwrap();
            Store::new(&root).collect(u64::MAX).unwrap();
            assert!(
                store.path(id).exists(),
                "GC cannot compact a still-publishing pack"
            );
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(a.1))
                    .as_deref(),
                Some([7; 4000].as_slice())
            );
            store
                .commit_shard(
                    1,
                    0,
                    || Ok(()),
                    |shard| {
                        shard.set(
                            b,
                            Location {
                                pack: id,
                                offset: 4000,
                                len: 4000,
                                used: unix_now(),
                            },
                        );
                        Ok(())
                    },
                )
                .unwrap();
            drop(lease);
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(b.1))
                    .as_deref(),
                Some([9; 4000].as_slice())
            );
        }

        #[test]
        fn a_published_pack_is_readable_before_its_lease_ends() {
            let root = scratch("readable-live-lease");
            let store = Store::new(&root);
            let mut lease = store.lease(0).unwrap();
            lease.file.write_all(b"published bytes").unwrap();
            store.finish(&mut lease).unwrap();
            let data = LockFile::from(File::open(store.path(lease.id)).unwrap());
            data.try_lock_shared()
                .expect("lease exclusion must be off readable pack data");
            data.unlock().unwrap();
            assert_eq!(
                std::fs::read(store.path(lease.id)).unwrap(),
                b"published bytes"
            );
        }

        #[test]
        fn gc_respects_a_live_unpublished_lease_and_reclaims_a_crashed_one() {
            let root = scratch("lease");
            let store = Store::new(&root);
            let mut lease = { store.lease(0).unwrap() };
            lease.file.write_all(b"unpublished").unwrap();
            let collector = Store::new(&root);
            assert_eq!(collector.collect(0).unwrap().after, 0);
            assert!(
                lease.path.exists(),
                "GC must not delete an active writer's pack"
            );
            let path = lease.path.clone();
            // Model OS release at process death, without running Lease's
            // normal error cleanup; the file has never entered the index.
            lease.committed = true;
            drop(lease);
            // A pack renamed into place whose run still commits its rows
            // stays, though no row names it yet.
            let mut running = store.lease(0).unwrap();
            running.file.write_all(&footer(&Vec::new())).unwrap();
            store.finish(&mut running).unwrap();
            // Crashed writers' files: a lease never locked, an hour old; a
            // temporary index file; a page past the last bucket.
            let dir = store.index_dir(0);
            std::fs::create_dir_all(&dir).unwrap();
            let new = store.root.join(format!("{:032x}.new", unique()));
            let old = SystemTime::now() - Duration::from_hours(2);
            File::create(&new).unwrap().set_modified(old).unwrap();
            let fresh = store.root.join(format!("{:032x}.new", unique()));
            File::create(&fresh).unwrap();
            let temp = dir.join(format!("head.{:032x}.tmp", unique()));
            std::fs::write(&temp, b"partial").unwrap();
            let stale = dir.join(page_name(7));
            std::fs::write(&stale, b"split page").unwrap();
            assert_eq!(collector.collect(0).unwrap().after, HEADER as u64);
            assert!(!path.exists());
            assert!(running.path.exists(), "a running publication's pack stays");
            assert!(!new.exists() && fresh.exists());
            assert!(!temp.exists() && !stale.exists());
            drop(running);
            assert_eq!(collector.collect(0).unwrap().after, 0);
        }

        /// Runs that share a shard wait only for each other's commit there,
        /// counted. The holder lets go once the publisher has found the
        /// lock taken, so the wait does not hang on the scheduler.
        #[test]
        fn a_publisher_sharing_a_shard_waits_for_its_commit_only() {
            let root = scratch("shared-shard");
            let store = Store::new(&root);
            store.publish(&[item(1, b"first")]).unwrap();
            let held = store.open_shard(0).unwrap();
            let (waiting, waits) = std::sync::mpsc::channel();
            let mut other = Store::new(&root);
            other.on_pause = Some(Arc::new(move |at| {
                if at == "lock-wait" {
                    waiting.send(()).unwrap();
                }
            }));
            // cost: one test thread, one publication.
            let publisher = std::thread::spawn(move || {
                cost::take();
                other.publish(&[item(2, b"second")]).unwrap();
                cost::take()
            });
            waits.recv().unwrap();
            drop(held);
            let counts = publisher.join().unwrap();
            assert_eq!(
                (counts.writer_locks, counts.lock_waits),
                (1, 1),
                "{counts:?}"
            );
        }

        #[test]
        fn crashed_subprocess_lease_is_recoverable() {
            let root = scratch("killed-writer");
            let marker = root.join("ready");
            // cost: one test subprocess.
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "disk::packed::tests::crash_writer_fixture",
                    "--ignored",
                    "--skip",
                ])
                .arg(format!("cache-fixture:{}", root.display()))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                // cost: one child, this test's only one.
                .spawn()
                .expect("spawn a test child");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !marker.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            let started = marker.exists();
            let kept = if started {
                Store::new(&root).collect(0).unwrap();
                // cost: a test listing one small directory.
                std::fs::read_dir(root.join(NAMESPACE))
                    .unwrap()
                    .filter_map(Result::ok)
                    .any(|e| {
                        e.file_name()
                            .to_str()
                            .is_some_and(|name| name.ends_with(".pending"))
                    })
            } else {
                false
            };
            let _ = child.kill();
            child.wait().unwrap();
            assert!(started, "writer fixture started");
            assert!(kept, "a live subprocess lease survives GC");
            assert_eq!(Store::new(&root).collect(0).unwrap().after, 0);
        }

        #[test]
        #[ignore = "subprocess fixture invoked by crashed_subprocess_lease_is_recoverable"]
        fn crash_writer_fixture() {
            let root = std::env::args()
                .find_map(|a| a.strip_prefix("cache-fixture:").map(PathBuf::from))
                .unwrap();
            let store = Store::new(&root);
            let mut lease = { store.lease(0).unwrap() };
            lease.file.write_all(b"partial frame").unwrap();
            std::fs::write(root.join("ready"), []).unwrap();
            std::thread::sleep(Duration::from_mins(1));
        }

        #[test]
        fn missing_and_truncated_pack_ranges_are_misses_without_recreation() {
            let root = scratch("missing");
            let store = Store::new(&root);
            store.publish(&[item(1, b"one"), item(2, b"two")]).unwrap();
            let path = store.entries()[0].pack.clone();
            OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(2)
                .unwrap();
            assert!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(1))
                    .is_none()
            );
            std::fs::remove_file(&path).unwrap();
            let reader = Store::new(&root);
            assert!(reader.get(EntryKind::Check, &Hash128(2)).is_none());
            reader.touch(EntryKind::Check, &Hash128(2));
            assert_eq!(reader.collect(0).unwrap().after, 0);
            assert!(!path.exists());
        }

        #[test]
        fn index_validation_bounds_allocations_and_recovers_after_corruption() {
            let root = scratch("corrupt");
            let store = Store::new(&root);
            store.publish(&[item(1, b"value")]).unwrap();
            store.open_shard(0).unwrap().fold().unwrap();
            let dir = store.index_dir(0);
            let page = dir.join(page_name(0));
            let good = std::fs::read(&page).unwrap();
            // Byte 12 is the page's fold epoch, which any value may take.
            for at in [0, 8, 16, HEADER, HEADER + ROW - 1] {
                let mut bad = good.clone();
                bad[at] ^= 0xff;
                assert!(page_decode(&bad).is_err());
                std::fs::write(&page, bad).unwrap();
                assert!(
                    Store::new(&root)
                        .get(EntryKind::Check, &Hash128(1))
                        .is_none()
                );
            }
            std::fs::write(&page, &good).unwrap();
            let head = std::fs::read(dir.join("head")).unwrap();
            for at in [0, 8, 12, 16, 24, 32, 48] {
                let mut bad = head.clone();
                bad[at] ^= 0xff;
                assert!(Head::decode(&bad).is_err());
            }
            let (mut entries, _) = page_decode(&good).unwrap();
            entries.values_mut().next().unwrap().len = MAX_ENTRY + 1;
            assert!(page_decode(&page_encode(&entries, 0)).is_err());
            entries.values_mut().next().unwrap().len = 2;
            entries.values_mut().next().unwrap().offset = u64::MAX;
            assert!(page_decode(&page_encode(&entries, 0)).is_err());
            let file = OpenOptions::new().write(true).open(&page).unwrap();
            file.set_len(u64::try_from(MAX_INDEX + 1).unwrap()).unwrap();
            assert!(read_page(&dir, 0).is_err());
            assert!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(1))
                    .is_none()
            );
            store.publish(&[item(2, b"recovered")]).unwrap();
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(2))
                    .as_deref(),
                Some(b"recovered".as_slice())
            );
            assert_eq!(load(&store).len(), 1);
            // A corrupt head under a torn log header loses the pages; the
            // log's batches, checksummed on their own, still name key 2.
            std::fs::write(dir.join("head"), b"HDHEAD01 not a head").unwrap();
            let mut log = OpenOptions::new()
                .write(true)
                .open(store.log_path(0))
                .unwrap();
            log.write_all(b"torn").unwrap();
            drop(log);
            assert!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(2))
                    .is_some()
            );
            store.publish(&[item(3, b"again")]).unwrap();
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(3))
                    .as_deref(),
                Some(b"again".as_slice())
            );
        }

        #[test]
        fn entry_recency_and_compaction_preserve_the_survivors_ages() {
            let root = scratch("lru");
            let store = Store::new(&root);
            let data = [7; 4000];
            store
                .publish(&[item(1, &data), item(2, &data), item(3, &data)])
                .unwrap();
            ages(&store, &[(1, 1), (2, 2), (3, 3)]);
            assert!(store.get(EntryKind::Check, &Hash128(1)).is_some());
            let before = store.bytes();
            let result = store.collect(14_000).unwrap();
            assert_eq!(result.before, before);
            assert_eq!(result.after, pack_len(2, 4000) + index_len(1));
            let entries = load(&store);
            assert!(!entries.contains_key(&(EntryKind::Check as u16, 2)));
            assert_eq!(entries[&(EntryKind::Check as u16, 3)].used, 3);
            assert!(entries[&(EntryKind::Check as u16, 1)].used > 3);
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(3))
                    .as_deref(),
                Some(data.as_slice())
            );
        }

        /// Three dead packs put the cache over a cap its one live record
        /// fits. One collection reclaims them all, down to the cap,
        /// without evicting that record (#1932).
        #[test]
        fn one_collection_reclaims_garbage_without_evicting_a_fitting_live_set() {
            let root = scratch("bounded-progress");
            let store = Store::new(&root);
            for _ in 0..4 {
                store.publish(&[item(1, &[7; 4000])]).unwrap();
            }
            let cap = pack_len(1, 4000) + index_len(1);
            let run = store.collect(cap).unwrap();
            assert!(run.before > cap);
            assert!(store.get(EntryKind::Check, &Hash128(1)).is_some());
            assert_eq!(run.after, cap);
        }

        /// A command's settlement never walks (#1932). It reads the
        /// recorded total and wants a collection when it is over the cap or
        /// unknown. Only a collection walks, and it records the total that
        /// the commands after it read.
        #[test]
        fn a_recorded_total_under_the_cap_skips_the_walk_and_a_stale_one_rescans() {
            let root = scratch("total");
            let store = Store::new(&root);
            let settle = |cap| {
                cost::take();
                let wanted = store.settle(cap).unwrap();
                let counts = cost::take();
                assert_eq!((counts.walks, counts.dirs_listed), (0, 0), "{counts:?}");
                wanted
            };
            // A publication adds its pack, and the total counts the logs.
            let one = pack_len(1, 64);
            store.publish(&[item(1, &[7; 64])]).unwrap();
            // A namespace the store created starts at a known zero.
            assert!(!settle(one + logs(&store)));
            assert_eq!(store.total(), Some(one + logs(&store)));
            // An unindexed pack no writer recorded: only a walk sees it.
            let stray = store.path(unique());
            std::fs::write(&stray, [0; 100]).unwrap();
            store.publish(&[item(1, &[8; 64])]).unwrap();
            assert!(
                !settle(2 * one + logs(&store)),
                "a publication adds its pack"
            );
            assert!(stray.exists(), "a fitting total walks nothing");
            // The collection reclaims dead bytes without evicting the
            // fitting live set, folds the log, and records the exact total.
            let folded = pack_len(1, 64) + index_len(1);
            let run = store.collect(folded + 63).unwrap();
            assert_eq!((run.before, run.after), (2 * one + 100, folded));
            assert!(!stray.exists());
            assert_eq!(store.get(EntryKind::Check, &Hash128(1)).unwrap()[0], 8);
            assert!(!settle(folded + logs(&store)));
            // An unknown total wants a collection.
            ages(&store, &[(1, 5)]);
            unrecorded(&store);
            assert!(settle(u64::MAX), "an unknown total wants a collection");
            assert_eq!(store.collect(u64::MAX).unwrap().after, folded);
            assert!(!settle(u64::MAX));
            // A hit's recency mark appends one change and keeps the total.
            store.get(EntryKind::Check, &Hash128(1)).unwrap();
            assert!(!settle(u64::MAX));
            assert_eq!(store.total(), Some(folded + logs(&store)));
            assert!(load(&store).values().all(|loc| loc.used > 5));
            // A torn header is unknown, not a wrong total.
            let mut log = OpenOptions::new()
                .write(true)
                .open(store.log_path(0))
                .unwrap();
            log.seek(SeekFrom::Start(80)).unwrap();
            log.write_all(&[0xff; 4]).unwrap();
            // A run that has not written the shard reads its header.
            let other = Store::new(&root);
            other.published.store(1, Ordering::Relaxed);
            assert!(
                other.settle(u64::MAX).unwrap(),
                "a torn header wants a collection"
            );
        }

        /// The bytes of the shards' logs, which a store's total counts
        /// beside the running totals of their headers.
        fn logs(store: &Store) -> u64 {
            (0..SHARDS)
                .filter_map(|shard| std::fs::metadata(store.log_path(shard)).ok())
                .map(|meta| meta.len())
                .sum()
        }

        /// The index files' names, bytes and modification times.
        fn index_files(store: &Store) -> Vec<(std::ffi::OsString, Vec<u8>, SystemTime)> {
            // cost: a test listing one small directory.
            let mut files: Vec<_> = std::fs::read_dir(store.index_dir(0))
                .unwrap()
                // The lock holds the running total, which a collection
                // rewrites.
                .filter(|e| e.as_ref().unwrap().file_name() != "lock")
                .map(|e| {
                    let e = e.unwrap();
                    let modified = e.metadata().unwrap().modified().unwrap();
                    (e.file_name(), std::fs::read(e.path()).unwrap(), modified)
                })
                .collect();
            files.sort_stable_by(|a, b| a.0.cmp(&b.0));
            files
        }

        #[test]
        fn recent_hits_do_not_rewrite_the_index() {
            let root = scratch("recent");
            let store = Store::new(&root);
            store.publish(&[item(1, b"value")]).unwrap();
            ages(&store, &[(1, unix_now() - 60)]);
            store.open_shard(0).unwrap().fold().unwrap();
            let before = index_files(&store);
            assert!(store.get(EntryKind::Check, &Hash128(1)).is_some());
            store.touch(EntryKind::Check, &Hash128(1));
            store.collect(u64::MAX).unwrap();
            assert_eq!(index_files(&store), before);
        }

        #[test]
        fn open_readers_survive_compaction_and_pending_deletes_are_retried() {
            let root = scratch("open-reader");
            let store = Store::new(&root);
            let data = [5; 4000];
            store
                .publish(&[item(1, &data), item(2, &data), item(3, &data)])
                .unwrap();
            ages(&store, &[(1, 1), (2, 2), (3, 3)]);
            let path = store.entries()[0].pack.clone();
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // READ|WRITE, deliberately withholding FILE_SHARE_DELETE.
                options.share_mode(3);
            }
            let mut pinned = options.open(&path).unwrap();
            let cap = 14_000;
            let result = store.collect(cap).unwrap();

            #[cfg(windows)]
            {
                assert!(path.exists(), "a reader denied deletion");
                assert!(result.after > cap);
            }
            #[cfg(not(windows))]
            assert!(result.after <= cap);
            let mut old = Vec::new();
            pinned.read_to_end(&mut old).unwrap();
            assert_eq!(
                old[..12_000],
                [data.as_slice(), data.as_slice(), data.as_slice()].concat()
            );
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(3))
                    .as_deref(),
                Some(data.as_slice())
            );
            drop(pinned);
            assert!(store.collect(cap).unwrap().after <= cap);
            assert!(!path.exists());
        }

        #[test]
        fn readers_do_not_wait_for_the_publication_lock() {
            let root = scratch("unlocked-reader");
            let store = Store::new(&root);
            store.publish(&[item(1, b"readable")]).unwrap();
            let lock = store.open_shard(0).unwrap();
            // Even advisory-lock hosts prove that the writer lock is not
            // on the data file. Release this probe before the reader runs.
            let data = OpenOptions::new()
                .read(true)
                .write(true)
                .open(store.log_path(0))
                .map(LockFile::from)
                .unwrap();
            data.try_lock().expect("writer exclusion is off the log");
            data.unlock().unwrap();
            // The reader sends its read, or that it found a shard lock taken
            // and is about to wait: whichever comes first is the verdict,
            // with no clock. The lock drops after it, so a reader that
            // waits still ends.
            let (tx, rx) = std::sync::mpsc::channel();
            let mut reader = Store::new(&root);
            let waited = tx.clone();
            reader.on_pause = Some(Arc::new(move |at| {
                if at == "lock-wait" {
                    let _ = waited.send(Err(at));
                }
            }));
            // cost: one test thread, one read.
            let reading = std::thread::spawn(move || {
                let _ = tx.send(Ok(reader.get(EntryKind::Check, &Hash128(1))));
            });
            let first = rx.recv().unwrap();
            drop(lock);
            reading.join().unwrap();
            assert_eq!(
                first
                    .expect("a reader waited for the writer lock")
                    .as_deref(),
                Some(b"readable".as_slice())
            );
        }

        /// Asserts every row `root`'s index lists lies within its pack,
        /// and returns the distinct packs.
        fn indexed_packs(root: &Path) -> BTreeSet<PathBuf> {
            DiskStore::new(root.to_path_buf())
                .index_entries()
                .into_iter()
                .map(|e| {
                    let len = e.pack_len.expect("indexed pack");
                    assert!(e.offset + e.len <= len, "{e:?} past its pack");
                    e.pack
                })
                .collect()
        }

        /// A moved pack can disappear while the cached page still names
        /// it. One torn total-header read must recover the latest fold's
        /// epoch, rather than letting that old page hide the log overlay.
        #[test]
        fn a_torn_header_after_a_location_only_fold_keeps_a_merged_key_readable()
        -> Result<(), Box<dyn std::error::Error>> {
            let root = scratch("location-fold-torn-header");
            let writer = Store::new(&root);
            let key = (EntryKind::Check as u16, 1);
            writer.publish(&[item(1, b"first")])?;
            writer.open_shard(0)?.fold()?;
            writer.publish(&[item(1, b"replacement")])?;
            writer.open_shard(0)?.fold()?;
            let location = load(&writer).get(&key).copied().ok_or("published key")?;

            // Cache the old page without retaining an open pack descriptor.
            let mut reader = Store::new(&root);
            {
                let mut guard = reader.state(shard_of(key.1));
                let snapshot = Store::snapshot(&mut guard);
                assert_eq!(reader.locate(snapshot, key), Some(location));
            }
            writer.rewrite(&[Source {
                id: location.pack,
                copy: vec![(key, location.offset, location.len)],
                keys: vec![key],
            }])?;
            assert!(!writer.path(location.pack).try_exists()?);

            let log_path = writer.log_path(0);
            let bytes = read_small(&log_path, MAX_INDEX)?.ok_or("published log")?;
            let stable_header = bytes[..LOG_HEADER].to_vec();
            let mut torn_header = stable_header.clone();
            torn_header[LOG_HEADER - 1] ^= 1;
            OpenOptions::new()
                .write(true)
                .open(&log_path)?
                .write_all(&torn_header)?;
            let restored = Arc::new(AtomicBool::new(false));
            let restoring = Arc::clone(&restored);
            reader.on_pause = Some(Arc::new(move |at| {
                if at == "view-read" && !restoring.swap(true, Ordering::Relaxed) {
                    // Complete the header write after one reader captured
                    // its torn bytes, so every later read is consistent.
                    let written = (|| -> io::Result<()> {
                        OpenOptions::new()
                            .write(true)
                            .open(&log_path)?
                            .write_all(&stable_header)
                    })();
                    assert!(written.is_ok(), "restore stable log header: {written:?}");
                }
            }));
            cost::take();
            let got = reader.get(EntryKind::Check, &Hash128(1));
            let work = cost::take();
            assert!(
                restored.load(Ordering::Relaxed),
                "one torn read was captured"
            );
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(1))
                    .as_deref(),
                Some(b"replacement".as_slice()),
                "the committed pack and index remain intact",
            );
            assert_eq!(got.as_deref(), Some(b"replacement".as_slice()));
            assert_eq!(work.views_read, 1, "one vanished-pack refresh");
            assert_eq!(work.packs_opened, 1);
            assert_eq!(work.writer_locks, 0);
            assert_eq!(work.dirs_listed, 0);
            Ok(())
        }

        /// Appends do not change the fold epoch. A reader older than those
        /// appends must use the refreshed overlay while a split is publishing.
        #[test]
        fn a_reader_before_an_append_finds_its_key_during_the_next_split()
        -> Result<(), Box<dyn std::error::Error>> {
            let root = scratch("append-before-split");
            let mut writer = Store::new(&root);
            let batch = |from: u128, to: u128| -> Vec<_> {
                (from..to).map(|k| item(k, &k.to_le_bytes())).collect()
            };
            writer.publish(&batch(0, 30))?;
            writer.open_shard(0)?.fold()?;
            let reader = Store::new(&root);
            let view = reader.read_view(0);
            Store::snapshot(&mut reader.state(0)).views.insert(0, view);
            writer.publish(&batch(30, 60))?;
            let visited = Arc::new(AtomicBool::new(false));
            let visiting = Arc::clone(&visited);
            writer.on_pause = Some(Arc::new(move |at| {
                if at == "paged" {
                    visiting.store(true, Ordering::Relaxed);
                    cost::take();
                    assert_eq!(
                        reader.get(EntryKind::Check, &Hash128(31)).as_deref(),
                        Some(31_u128.to_le_bytes().as_slice()),
                        "the refreshed same-epoch log contains the published key",
                    );
                    let work = cost::take();
                    assert_eq!(work.views_read, 1);
                    assert_eq!(work.packs_opened, 1);
                    assert_eq!(work.writer_locks, 0);
                    assert_eq!(work.dirs_listed, 0);
                }
            }));
            writer.open_shard(0)?.fold()?;
            assert!(visited.load(Ordering::Relaxed));
            Ok(())
        }

        /// A split's old-head page must retain the moved row's current
        /// location, since a merge can already have removed its disk pack.
        #[test]
        fn a_split_retains_current_pack_locations_for_readers_of_its_old_head()
        -> Result<(), Box<dyn std::error::Error>> {
            for (before, after, key) in [(30_u128, 60, 1_u128), (60, 90, 18)] {
                let root = scratch("split-after-pack-move");
                let mut writer = Store::new(&root);
                let batch = |from: u128, to: u128| -> Vec<_> {
                    (from..to).map(|k| item(k, &k.to_le_bytes())).collect()
                };
                writer.publish(&batch(0, before))?;
                writer.open_shard(0)?.fold()?;
                let rows = load(&writer);
                let source = Source {
                    id: rows.values().next().ok_or("published pack")?.pack,
                    copy: rows.iter().map(|(k, l)| (*k, l.offset, l.len)).collect(),
                    keys: rows.keys().copied().collect(),
                };
                let old = source.id;
                writer.rewrite(&[source])?;
                assert!(!writer.path(old).try_exists()?);
                let visited = Arc::new(AtomicBool::new(false));
                let visiting = Arc::clone(&visited);
                let reader_root = root.clone();
                writer.on_pause = Some(Arc::new(move |at| {
                    if at == "paged" {
                        visiting.store(true, Ordering::Relaxed);
                        let reader = Store::new(&reader_root);
                        cost::take();
                        assert_eq!(
                            reader.get(EntryKind::Check, &Hash128(key)).as_deref(),
                            Some(key.to_le_bytes().as_slice()),
                            "the old-head bucket retains the committed replacement location",
                        );
                        let work = cost::take();
                        assert_eq!(work.views_read, 1);
                        assert_eq!(work.packs_opened, 1);
                        assert_eq!(work.writer_locks, 0);
                        assert_eq!(work.dirs_listed, 0);
                    }
                }));
                writer.publish(&batch(before, after))?;
                writer.open_shard(0)?.fold()?;
                assert!(visited.load(Ordering::Relaxed));
            }
            Ok(())
        }

        /// Cold, then warm with another process's merge between (#1538):
        /// every indexed pack exists after each step, and a reader whose
        /// page predates the merge reads the index again once and hits.
        #[test]
        fn a_reader_older_than_a_merge_reads_the_index_again_once() {
            let root = scratch("stale-reader");
            let data = [7; 100];
            let writer = Store::new(&root);
            for key in 1..=FANOUT as u128 {
                writer.publish(&[item(key, &data)]).unwrap();
            }
            assert_eq!(indexed_packs(&root).len(), FANOUT);
            let reader = Store::new(&root);
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(1)).as_deref(),
                Some(data.as_slice())
            );
            Store::new(&root).collect(u64::MAX).unwrap();
            assert_eq!(indexed_packs(&root).len(), 1, "the four packs merged");
            let _ = cost::take();
            for key in 2..=FANOUT as u128 {
                assert_eq!(
                    reader.get(EntryKind::Check, &Hash128(key)).as_deref(),
                    Some(data.as_slice()),
                    "key {key} after the merge"
                );
            }
            // One refresh for the vanished pack: the head and the one page,
            // then the merged pack, opened once for all three keys.
            let counts = cost::take();
            assert_eq!(counts.index_read, (LOG_HEADER + page_len(FANOUT)) as u64);
            assert_eq!(counts.packs_opened, 1);
            assert_eq!(counts.dirs_listed, 0);
        }

        /// Two writers share one cache (#1538). One publishes and then
        /// merges, as each hd process does on exit; the other publishes,
        /// reads back every key it published, and lists the index. No
        /// read misses, and every listed row lies within its pack.
        #[test]
        fn two_writers_merging_keep_every_indexed_pack_readable() {
            const N: u128 = 64;
            let root = scratch("two-writers");
            std::thread::scope(|scope| {
                let root = &root;
                // cost: one test thread, N publications and merges.
                scope.spawn(move || {
                    for key in 0..N {
                        let store = Store::new(root);
                        store.publish(&[item(1_000 + key, &[1; 64])]).unwrap();
                        store.settle(u64::MAX).unwrap();
                    }
                });
                let store = Store::new(root);
                for key in 0..N {
                    store.publish(&[item(key, &[2; 64])]).unwrap();
                    for k in 0..=key {
                        assert_eq!(
                            store.get(EntryKind::Check, &Hash128(k)).as_deref(),
                            Some([2; 64].as_slice()),
                            "key {k} after publishing {key}"
                        );
                    }
                    indexed_packs(root);
                }
            });
        }

        /// The keys a warm run reads, the same at every cache size.
        const READ: u128 = 8;
        const DEFAULT: u64 = super::super::DEFAULT_CAP;

        /// A cache of `n` entries that earlier runs published. With
        /// `stale`, every entry was last used two hours ago, so each hit is
        /// due a recency mark.
        fn cache(n: u128, stale: bool) -> PathBuf {
            let root = scratch(&format!("warm-{n}"));
            {
                let store = DiskStore::new(root.clone());
                let batch: Vec<_> = (0..n).map(|key| item(key, &[7; 16])).collect();
                store.put_many(&batch);
            }
            if stale {
                let store = Store::new(&root);
                {
                    let mut shard = store.open_shard(0).unwrap();
                    let at = unix_now() - 2 * 3600;
                    for (key, loc) in shard.all().unwrap() {
                        shard.set(key, Location { used: at, ..loc });
                    }
                    shard.commit(0, || Ok(())).unwrap();
                }
                // Record the total for the rewritten index, as the
                // command that wrote it would have.
                store.collect(super::super::DEFAULT_CAP).unwrap();
            }
            root
        }

        /// One warm run over a cache of `n` entries: a fresh store reads
        /// [`READ`] existing keys and is dropped, as a command ends. The
        /// run's file-system counts.
        fn warm_run(n: u128, stale: bool) -> cost::Counts {
            let root = cache(n, stale);
            cost::take();
            {
                let store = DiskStore::new(root);
                for key in 0..READ {
                    assert!(store.get(EntryKind::Check, &Hash128(key)).is_some());
                }
            }
            cost::take()
        }

        /// Cost Model: a warm run lists no directory and opens only the
        /// packs it reads, at any cache size.
        #[test]
        fn warm_runs_list_no_directory_and_open_the_same_packs_at_ten_times_the_entries() {
            for stale in [false, true] {
                let (small, large) = (warm_run(1000, stale), warm_run(10_000, stale));
                eprintln!("stale {stale}: {small:?} {large:?}");
                for run in [small, large] {
                    assert_eq!((run.dirs_listed, run.entries_listed), (0, 0), "{run:?}");
                }
                assert_eq!(
                    small.packs_opened, large.packs_opened,
                    "{small:?} {large:?}"
                );
                if !stale {
                    // Fresh hits mark nothing, so nothing is written.
                    assert_eq!((small.index_written, large.index_written), (0, 0));
                }
            }
        }

        /// The target of #1502: a warm run reads and writes index bytes in
        /// proportion to the keys it touches, not to the cache's size.
        #[test]
        fn warm_runs_read_and_write_index_bytes_flat_in_the_cache_size() {
            for stale in [false, true] {
                let (small, large) = (warm_run(1000, stale), warm_run(10_000, stale));
                assert_eq!(small.index_read, large.index_read, "stale {stale}");
                assert_eq!(small.index_written, large.index_written, "stale {stale}");
            }
        }

        /// A run that publishes one entry reads and writes a few pages, the
        /// head and the pack table, at any cache size, and walks nothing.
        #[test]
        fn a_publishing_run_writes_index_bytes_flat_in_the_cache_size() {
            let mut runs = Vec::new();
            for n in [1000, 10_000] {
                let root = cache(n, false);
                cost::take();
                {
                    let store = DiskStore::new(root);
                    assert!(store.get(EntryKind::Check, &Hash128(1)).is_some());
                    store.put_many(&[item(u128::MAX, b"new")]);
                }
                runs.push(cost::take());
            }
            eprintln!("{runs:?}");
            let bound = (6 * page_len(1) + 2 * HEAD_LEN + 2 * (HEADER + 2 * TABLE_ROW)) as u64;
            for run in &runs {
                assert_eq!((run.dirs_listed, run.entries_listed), (0, 0), "{run:?}");
                assert!(
                    run.index_read <= bound && run.index_written <= bound,
                    "{run:?}"
                );
            }
        }

        /// Commands that each publish the same change into one cache, as an
        /// edit-and-build loop does (#2458): it replaces [`REPLACED`] keys
        /// and adds [`ADDED`] new ones, spread over every shard, as a
        /// declaration edit re-emits a program's units under new keys. The
        /// counts of each command's publication, then of its settlement.
        const REPLACED: u128 = 4;
        const ADDED: u128 = 512;
        fn edit_loop(root: &Path, commands: u128) -> Vec<(cost::Counts, cost::Counts)> {
            // Hash-spread keys, as content hashes are.
            let spread = |n: u128| n.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835) | 1;
            let mut counts = Vec::new();
            cost::take();
            for run in 0..commands {
                let store = DiskStore::new(root.to_path_buf());
                let batch: Vec<_> = (0..REPLACED)
                    .map(|k| item(spread(k), &[3; 32]))
                    .chain((0..ADDED).map(|k| item(spread(1_000 + run * ADDED + k), &[5; 32])))
                    .collect();
                store.put_many(&batch);
                let publish = cost::take();
                drop(store);
                counts.push((publish, cost::take()));
            }
            let reader = Store::new(root);
            for k in (0..REPLACED).chain(1_000..1_000 + commands * ADDED) {
                assert!(
                    reader.get(EntryKind::Check, &Hash128(spread(k))).is_some(),
                    "{k}"
                );
            }
            counts
        }

        /// Rule (#2458): a command publishing the same change does no more
        /// index work as the cache grows. Averaged over the first 160
        /// commands, 4 times the index of the first 40, a command costs at
        /// most twice as much as over those 40, the logarithmic copies of
        /// segments: bytes and files written, pages and bytes read, rows
        /// visited. Averages span the periodic folds. A settlement's merges
        /// copy each frame once per size class it climbs, so its work is
        /// per copied frame, at most two page reads each. Before segments, a
        /// fold rewrote up to a page per changed row: 160 commands averaged
        /// 2.6 to 3.7 times the work of 40, on the way to 4.
        #[test]
        fn publishing_the_same_change_costs_the_same_at_four_times_the_index() {
            let root = scratch("edit-loop");
            let counts = edit_loop(&root, 160);
            let average = |n: usize, settle: bool| {
                let mut sum = [0_u64; 6];
                for (publish, settled) in &counts[..n] {
                    let c = if settle { settled } else { publish };
                    for (s, n) in sum.iter_mut().zip([
                        c.index_read,
                        c.index_written,
                        c.index_files,
                        c.pages_read,
                        c.rows_visited,
                        c.merge_frames,
                    ]) {
                        *s += n;
                    }
                }
                // Per command, or per copied frame for a settlement.
                let per = if settle { sum[5].max(1) } else { n as u64 };
                sum.map(|x| x * 100 / per)
            };
            for settle in [false, true] {
                let (early, late) = (average(40, settle), average(160, settle));
                eprintln!(
                    "settle {settle}, x100 per command or frame (read, written, files, pages \
                     read, rows, frames): {early:?} {late:?}"
                );
                // Reads per copied frame approach a bound: one page lookup
                // where the merge reads the frame's row, one where its commit
                // checks it.
                // Rows are bounded by the merge rule itself, below: as a
                // ratio of two averages they swing with where the folds fall
                // (1.3x to 2.1x across runs and platforms).
                let checked = if settle { 1..3 } else { 0..4 };
                for (what, (a, b)) in ["read", "written", "files", "pages read", "rows"]
                    .iter()
                    .zip(early.into_iter().zip(late))
                    .take(checked.end)
                    .skip(checked.start)
                {
                    assert!(
                        b <= 2 * a.max(100),
                        "{what}, settle {settle}: {early:?} {late:?}"
                    );
                }
                if !settle {
                    // Bentley-Saxe: each changed row is copied once per size
                    // class it climbs, at most log2 of the index's rows. A
                    // fold that rewrote a page per changed row (the #2458 bug)
                    // visited about 20,000 rows per command here; this allows
                    // about 8,800.
                    let changed = REPLACED + ADDED;
                    let index = REPLACED + 160 * ADDED;
                    let log = u128::from(index.bit_width());
                    assert!(
                        u128::from(late[4]) <= changed * log * 100,
                        "rows per command past {changed} x log2 {log}: {late:?}"
                    );
                }
                if settle {
                    assert!(late[3] <= 2 * 100, "pages read per frame: {late:?}");
                    assert!(
                        late[4] <= 4 * SLOTS as u64 * 100,
                        "rows per frame: {late:?}"
                    );
                }
            }
        }

        /// Shard 0 with 2,000 rows folded into pages, about 57 buckets, so
        /// a log of 80 changes spills into a segment rather than folding.
        fn paged(label: &str) -> (PathBuf, Store) {
            let root = scratch(label);
            let writer = Store::new(&root);
            let base: Vec<_> = (0..2000).map(|k| item(k, b"base")).collect();
            writer.publish(&base).unwrap();
            assert!(writer.open_shard(0).unwrap().overlay.segments.is_empty());
            (root, writer)
        }

        fn batch(
            keys: std::ops::Range<u128>,
            bytes: &[u8],
        ) -> Vec<(EntryKind, Hash128, Arc<[u8]>)> {
            keys.map(|k| item(k, bytes)).collect()
        }

        /// Spilled segments (#2458) are part of the log a reader read: a reader
        /// whose log names a segment a later spill merged away, or a later fold
        /// applied and removed, reads the log again once and finds every
        /// key, with no writer lock and no directory listing.
        #[test]
        fn a_reader_finds_keys_of_segments_merged_or_folded_since_its_view() {
            let (root, writer) = paged("segment-reader");
            writer.publish(&batch(10_000..10_080, b"one")).unwrap();
            let segments = |w: &Store| w.open_shard(0).unwrap().overlay.segments.clone();
            let first = segments(&writer);
            assert_eq!(first.len(), 1, "a spill, not a fold");
            // A change after the segment, which the reader finds in the log
            // alone: its view names the segment but has not opened it.
            writer.publish(&[item(20_000, b"tail")]).unwrap();
            let reader = Store::new(&root);
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(20_000)).as_deref(),
                Some(b"tail".as_slice())
            );
            // The next spill merges the two segments and removes the first.
            writer.publish(&batch(10_080..10_160, b"two")).unwrap();
            let merged = segments(&writer);
            assert_eq!(merged.len(), 1);
            assert_ne!(merged, first);
            assert_eq!(merged[0].rows, 161);
            cost::take();
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(10_001)).as_deref(),
                Some(b"one".as_slice())
            );
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(10_101)).as_deref(),
                Some(b"two".as_slice())
            );
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(7)).as_deref(),
                Some(b"base".as_slice())
            );
            let work = cost::take();
            assert_eq!(
                (work.views_read, work.writer_locks, work.dirs_listed),
                (1, 0, 0),
                "{work:?}"
            );
            // A fold applies the segments to the pages and removes them.
            writer.publish(&[item(20_001, b"tail")]).unwrap();
            let older = Store::new(&root);
            assert!(older.get(EntryKind::Check, &Hash128(20_001)).is_some());
            let mut shard = writer.open_shard(0).unwrap();
            shard.fold().unwrap();
            drop(shard);
            assert!(segments(&writer).is_empty());
            assert!(
                !root
                    .join(NAMESPACE)
                    .join("index/0")
                    .join(segment_name(merged[0].id))
                    .exists()
            );
            cost::take();
            for (key, bytes) in [(10_002, &b"one"[..]), (10_102, b"two"), (8, b"base")] {
                assert_eq!(
                    older.get(EntryKind::Check, &Hash128(key)).as_deref(),
                    Some(bytes)
                );
            }
            let work = cost::take();
            assert_eq!(
                (work.views_read, work.writer_locks, work.dirs_listed),
                (1, 0, 0),
                "{work:?}"
            );
            assert_eq!(load(&writer).len(), 2000 + 160 + 2);
        }

        /// Two writers spill, merge segments, fold and merge packs in one shard
        /// while a reader checks every key they published so far: a reader
        /// never misses a published key across segments replaced under it.
        /// With `windows`, under Windows' delete-pending semantics (#2458).
        /// A writer that fails, or no end within the deadline, fails the
        /// test rather than leave the reader polling.
        fn readers_race_spills_merges_and_folds(label: &str, windows: bool) {
            const BATCHES: u128 = 24;
            // A run takes about 0.5 s; this is the slowest CI host's margin.
            const DEADLINE: Duration = Duration::from_mins(2);
            let (root, _) = paged(label);
            if windows {
                files::windows::emulate(&root);
            }
            let done = [AtomicU64::new(0), AtomicU64::new(0)];
            let start = Instant::now();
            std::thread::scope(|scope| {
                let writers: Vec<_> = done
                    .iter()
                    .enumerate()
                    .map(|(w, done)| {
                        let root = &root;
                        // cost: two test threads, 24 publications of 80 keys each.
                        scope.spawn(move || {
                            for b in 0..BATCHES {
                                let from = 100_000 * (w as u128 + 1) + b * 80;
                                let store = Store::new(root);
                                store.publish(&batch(from..from + 80, b"segment")).unwrap();
                                store.settle(u64::MAX).unwrap();
                                done.store(u64::try_from(b + 1).unwrap(), Ordering::Release);
                            }
                        })
                    })
                    .collect();
                loop {
                    let seen = done
                        .each_ref()
                        .map(|d| u128::from(d.load(Ordering::Acquire)));
                    let reader = Store::new(&root);
                    for (w, &batches) in seen.iter().enumerate() {
                        let from = 100_000 * (w as u128 + 1);
                        for k in (from..from + batches * 80).step_by(7) {
                            assert_eq!(
                                reader.get(EntryKind::Check, &Hash128(k)).as_deref(),
                                Some(b"segment".as_slice()),
                                "key {k} after {batches} batches"
                            );
                        }
                    }
                    assert_eq!(
                        reader.get(EntryKind::Check, &Hash128(1_999)).as_deref(),
                        Some(b"base".as_slice())
                    );
                    if seen == [BATCHES; 2] {
                        break;
                    }
                    for (w, writer) in writers.iter().enumerate() {
                        // Its last store happens before it ends.
                        let ended = writer.is_finished();
                        let batches = u128::from(done[w].load(Ordering::Acquire));
                        assert!(
                            !ended || batches == BATCHES,
                            "writer {w} failed after {batches} batches"
                        );
                    }
                    assert!(start.elapsed() < DEADLINE, "no end after {seen:?} batches");
                }
            });
            assert_eq!(load(&Store::new(&root)).len(), 2000 + 2 * 24 * 80);
        }

        #[test]
        fn readers_find_every_key_while_writers_spill_merge_and_fold_segments() {
            readers_race_spills_merges_and_folds("segment-writers", false);
        }

        /// The same race under Windows' semantics (#2458): a reader holds the
        /// packs and segments it read until it ends, so merges leave them
        /// delete pending. Before #2458's fix a reader missed a key whose
        /// segment was pending, and a merge failed on a pending source.
        #[test]
        fn readers_find_every_key_while_writers_spill_merge_and_fold_on_windows() {
            readers_race_spills_merges_and_folds("segment-writers-windows", true);
        }

        /// Rule (#2841): a store kept across publications, as a REPL's is,
        /// holds segment buckets only of segments its view names. Each of
        /// 160 commands spills or merges a segment and reads keys through
        /// the segments; the bucket rows and segment files the store keeps
        /// stay within what its view names, and at 160 commands within
        /// twice their most at 40. Before, every replaced segment's file
        /// and buckets stayed open: 158 files and 7,511 rows at 160
        /// commands, against 39 and 1,799 at 40.
        #[test]
        fn a_store_kept_across_spills_holds_only_the_segments_its_view_names() {
            let (_root, store) = paged("segment-retained");
            let held = |store: &Store| {
                let mut guard = store.state(0);
                let snapshot = Store::snapshot(&mut guard);
                let named: Vec<u128> = snapshot.views.get(&0).map_or_else(Vec::new, |v| {
                    v.overlay.segments.iter().map(|r| r.id).collect()
                });
                let cache = &snapshot.segments;
                let files: Vec<u128> = store
                    .window
                    .paths()
                    .iter()
                    .filter_map(|p| {
                        p.file_name()?
                            .to_str()?
                            .strip_suffix(".seg")
                            .map(str::to_owned)
                    })
                    .filter_map(|name| u128::from_str_radix(&name, 16).ok())
                    .collect();
                for id in files.iter().chain(cache.buckets.keys().map(|(id, _)| id)) {
                    assert!(named.contains(id), "segment {id:032x} is not in the view");
                }
                let rows: usize = cache.buckets.values().map(BTreeMap::len).sum();
                (files.len(), rows)
            };
            let mut most = (0, 0);
            for command in 0..160_u128 {
                let first = 10_000 + command * 80;
                store.publish(&batch(first..first + 80, b"new")).unwrap();
                // A key of every tenth earlier command, and a page's: each
                // reads one bucket of every segment newer than its row.
                for k in (0..=command)
                    .step_by(10)
                    .map(|c| 10_000 + c * 80)
                    .chain([7])
                {
                    assert!(store.get(EntryKind::Check, &Hash128(k)).is_some(), "{k}");
                }
                let (files, rows) = held(&store);
                if command < 40 {
                    most = (most.0.max(files), most.1.max(rows));
                } else {
                    assert!(
                        files <= 2 * most.0.max(1) && rows <= 2 * most.1.max(80),
                        "command {command}: {files} files, {rows} rows; at most {most:?} by 40"
                    );
                }
            }
        }

        /// On Windows a segment a spill merged away while a reader held it
        /// stays delete pending (#2458): another reader whose older log names it
        /// cannot open it, and reads the log again as for a removed one: one
        /// log read, no writer lock, no directory listing.
        #[test]
        fn a_reader_finds_a_key_whose_segment_a_spill_removed_while_another_held_it() {
            let (root, writer) = paged("segment-pending");
            files::windows::emulate(&root);
            writer.publish(&batch(10_000..10_080, b"one")).unwrap();
            let first = writer.open_shard(0).unwrap().overlay.segments.clone();
            assert_eq!(first.len(), 1, "a spill, not a fold");
            writer.publish(&[item(20_000, b"tail")]).unwrap();
            // A reader whose log names the segment, which it has not opened.
            let stale = Store::new(&root);
            assert_eq!(
                stale.get(EntryKind::Check, &Hash128(20_000)).as_deref(),
                Some(b"tail".as_slice())
            );
            let holder = Store::new(&root);
            assert_eq!(
                holder.get(EntryKind::Check, &Hash128(10_001)).as_deref(),
                Some(b"one".as_slice())
            );
            // The next spill merges the segment into a new one and removes it.
            writer.publish(&batch(10_080..10_160, b"two")).unwrap();
            let pending = root
                .join(NAMESPACE)
                .join("index/0")
                .join(segment_name(first[0].id));
            assert!(pending.exists(), "delete pending while held");
            cost::take();
            assert_eq!(
                stale.get(EntryKind::Check, &Hash128(10_002)).as_deref(),
                Some(b"one".as_slice())
            );
            let work = cost::take();
            assert_eq!(
                (work.views_read, work.writer_locks, work.dirs_listed),
                (1, 0, 0),
                "{work:?}"
            );
            drop(holder);
            assert!(!pending.exists(), "removed at its last close");
        }

        /// On Windows a pack a merge removed while a reader held it stays
        /// delete pending (#2458): a second merge that chose it before then
        /// skips it, as a removed one, rather than fail its run's settlement.
        #[test]
        fn a_merge_skips_packs_another_merge_removed_while_a_reader_held_them() {
            let root = scratch("merge-pending");
            files::windows::emulate(&root);
            let keys = 0..FANOUT as u128;
            {
                let store = Store::new(&root);
                for key in keys.clone() {
                    store.publish(&[item(key, &[3; 64])]).unwrap();
                }
            }
            let holder = Store::new(&root);
            for key in keys.clone() {
                assert!(holder.get(EntryKind::Check, &Hash128(key)).is_some());
            }
            // This merge chose the packs; another merges them first.
            let mut late = Store::new(&root);
            let other = root.clone();
            let raced = Arc::new(AtomicBool::new(false));
            let once = Arc::clone(&raced);
            late.on_pause = Some(Arc::new(move |at| {
                if at == "copy" && !once.swap(true, Ordering::Relaxed) {
                    Store::new(&other).merge_small(1).unwrap();
                }
            }));
            late.merge_small(1).unwrap();
            assert!(raced.load(Ordering::Relaxed));
            let packs = || {
                // cost: a test listing one namespace of a handful of files.
                std::fs::read_dir(root.join(NAMESPACE))
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|e| {
                        Path::new(&e.file_name())
                            .extension()
                            .is_some_and(|x| x == "pack")
                    })
                    .count()
            };
            assert_eq!(packs(), FANOUT + 1, "the merged sources are delete pending");
            for key in keys.clone() {
                assert_eq!(
                    Store::new(&root)
                        .get(EntryKind::Check, &Hash128(key))
                        .as_deref(),
                    Some([3; 64].as_slice())
                );
                assert!(holder.get(EntryKind::Check, &Hash128(key)).is_some());
            }
            drop(holder);
            assert_eq!(packs(), 1);
        }

        /// A rename onto a delete-pending name retries within git's 71 ms, then
        /// fails; once the last handle closes it succeeds (#2458).
        #[test]
        fn a_rename_onto_a_delete_pending_name_is_retried_a_bounded_time() {
            let root = scratch("rename-pending");
            files::windows::emulate(&root);
            let name = page_name(1);
            let page = root.join(&name);
            std::fs::write(&page, b"old").unwrap();
            let held = files::open(&page).unwrap();
            files::remove(&page).unwrap();
            assert_eq!(
                files::open(&page).err().map(|e| e.kind()),
                Some(io::ErrorKind::PermissionDenied)
            );
            let start = Instant::now();
            let error = replace_file(&root, &name, b"new").err();
            assert_eq!(
                error.map(|e| e.kind()),
                Some(io::ErrorKind::PermissionDenied)
            );
            assert!(start.elapsed() >= Duration::from_millis(71));
            drop(held);
            replace_file(&root, &name, b"new").unwrap();
            assert_eq!(std::fs::read(&page).unwrap(), b"new");
            // cost: a test listing a directory of one file.
            assert_eq!(
                std::fs::read_dir(&root).unwrap().count(),
                1,
                "no temporary left"
            );
        }

        /// A segment that fails its checksum hides its keys: a reader and a
        /// writer miss them rather than find an older location in a page.
        #[test]
        fn a_corrupt_segment_is_a_miss_never_an_older_location() {
            let (root, writer) = paged("segment-corrupt");
            let mut changed = batch(10_000..10_079, b"x");
            changed.push(item(5, b"new"));
            writer.publish(&changed).unwrap();
            let segments = writer.open_shard(0).unwrap().overlay.segments.clone();
            assert_eq!(segments.len(), 1);
            let path = root
                .join(NAMESPACE)
                .join("index/0")
                .join(segment_name(segments[0].id));
            let mut bytes = std::fs::read(&path).unwrap();
            // Key 5's bucket fails its checksum; the others stay whole.
            let bucket = 5 & ((1 << segments[0].level) - 1);
            let entry = HEADER + bucket * SEG_ENTRY;
            let start = u32_at(&bytes, entry) as usize;
            let ops = HEADER + (SEG_ENTRY << segments[0].level);
            bytes[ops + start * OP + 1] ^= 0xff;
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(Store::new(&root).get(EntryKind::Check, &Hash128(5)), None);
            let other = 6 + u128::from(6 & ((1 << segments[0].level) - 1) == bucket);
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(other))
                    .as_deref(),
                Some(b"base".as_slice())
            );
            assert!(
                !Store::new(&root)
                    .set_used(EntryKind::Check, &Hash128(5), 1)
                    .unwrap()
            );
        }

        /// A collection folds the segments a log names, and removes a segment file
        /// no log names, as a crash between writing and naming it leaves;
        /// both count toward the running total until then.
        #[test]
        fn a_collection_folds_named_segments_and_removes_a_crashed_spills_segment() {
            let (root, writer) = paged("segment-collect");
            writer.publish(&batch(10_000..10_080, b"one")).unwrap();
            let dir = root.join(NAMESPACE).join("index/0");
            let stray = dir.join(segment_name(unique()));
            std::fs::write(&stray, b"crashed spill").unwrap();
            let segments = || {
                // cost: a test listing one shard directory, linear in its
                // entries: about 60 pages and two segment files.
                std::fs::read_dir(&dir)
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|e| {
                        Path::new(&e.file_name())
                            .extension()
                            .is_some_and(|x| x == "seg")
                    })
                    .count()
            };
            assert_eq!(segments(), 2);
            let collected = writer.collect(DEFAULT).unwrap();
            assert_eq!(segments(), 0);
            assert_eq!(writer.total(), Some(collected.after + logs(&writer)));
            assert_eq!(load(&writer).len(), 2080);
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(10_050))
                    .as_deref(),
                Some(b"one".as_slice())
            );
        }

        #[test]
        fn a_small_merge_copies_each_source_frame_once_at_ten_times_the_entries() {
            for n in [1000, 10_000] {
                let root = cache(n, false);
                let store = Store::new(&root);
                for key in 100_000..100_000 + FANOUT as u128 {
                    store.publish(&[item(key, &[2; 64])]).unwrap();
                }
                cost::take();
                store.merge_small(1).unwrap();
                let work = cost::take();
                assert_eq!(work.merge_frames, FANOUT as u64);
                assert_eq!(work.merge_bytes, FANOUT as u64 * 64);
                assert_eq!(work.packs_opened, FANOUT as u64 * 2);
                assert_eq!((work.dirs_listed, work.walks), (0, 0));
                for key in 100_000..100_000 + FANOUT as u128 {
                    assert_eq!(
                        store.get(EntryKind::Check, &Hash128(key)).as_deref(),
                        Some([2; 64].as_slice())
                    );
                }
            }
        }

        /// Publishing runs merge small packs as they go, so the pack count
        /// stays bounded with no directory walk.
        #[test]
        fn a_thousand_publishing_runs_leave_a_bounded_pack_count() {
            let root = scratch("pack-count");
            let packs = || {
                // cost: a test listing one small directory.
                std::fs::read_dir(root.join(NAMESPACE))
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|e| e.file_name().to_str().and_then(Store::pack_id).is_some())
                    .count()
            };
            let mut most = 0;
            for key in 0..1000_u128 {
                {
                    let store = DiskStore::new(root.clone());
                    store.put_many(&[item(key, &[7; 100])]);
                }
                most = most.max(packs());
            }
            eprintln!("packs: at most {most}, at the end {}", packs());
            assert!(most <= 24, "{most} packs");
            let reader = Store::new(&root);
            for key in 0..1000 {
                assert_eq!(
                    reader.get(EntryKind::Check, &Hash128(key)).as_deref(),
                    Some([7; 100].as_slice())
                );
            }
        }

        /// Stores of one process hold at most their shared budget of packs
        /// and segments open, however many they read (the REPL's session and
        /// completion stores met the open-file limit without one), share
        /// the files both read, and still find every key.
        #[test]
        fn stores_sharing_a_window_hold_at_most_its_budget_of_files() {
            let root = scratch("window");
            let writer = Store::new(&root);
            // One pack per publication, and enough rows to spill segments.
            for key in 0..40 {
                let batch: Vec<_> = (0..40).map(|n| item(key * 40 + n, b"value")).collect();
                writer.publish(&batch).unwrap();
            }
            let window = Arc::new(files::Window::new(8));
            let mut session = Store::new(&root);
            let mut completion = Store::new(&root);
            session.window = Arc::clone(&window);
            completion.window = Arc::clone(&window);
            for key in 0..1600 {
                for store in [&session, &completion] {
                    assert_eq!(
                        store.get(EntryKind::Check, &Hash128(key)).as_deref(),
                        Some(b"value".as_slice()),
                        "key {key}"
                    );
                    assert!(window.len() <= 8, "{} open", window.len());
                }
            }
            // The second store reads what the first just opened: no open.
            cost::take();
            assert!(session.get(EntryKind::Check, &Hash128(7)).is_some());
            let first = cost::take().packs_opened;
            assert!(completion.get(EntryKind::Check, &Hash128(7)).is_some());
            assert_eq!((first, cost::take().packs_opened), (1, 0));
        }

        #[test]
        fn growth_with_a_thousand_historical_packs() {
            let root = scratch("growth");
            let store = Store::new(&root);
            for key in 0..1000 {
                store.publish(&[item(key, b"history")]).unwrap();
            }
            assert_eq!(
                std::fs::read_dir(&store.root)
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|e| e.file_name().to_str().and_then(Store::pack_id).is_some())
                    .count(),
                1000
            );
            let at = Instant::now();
            let entries = load(&store);
            let load_time = at.elapsed();
            assert_eq!(entries.len(), 1000);
            let at = Instant::now();
            store.publish(&[item(500, b"new")]).unwrap();
            let merge = at.elapsed();
            assert_eq!(load(&store).len(), 1000);
            let reader = Store::new(&root);
            for key in 0..1000 {
                assert_eq!(
                    reader.get(EntryKind::Check, &Hash128(key)).as_deref(),
                    Some(if key == 500 {
                        b"new".as_slice()
                    } else {
                        b"history".as_slice()
                    })
                );
            }
            assert!(reader.window.len() <= crate::disk::DEFAULT_OPEN_FILES);
            let collected = store.collect(16 * 1024).unwrap();
            assert!(collected.after <= 16 * 1024, "{collected:?}");
            eprintln!(
                "1000 packs: load {load_time:?}, publication including merge {merge:?}, bytes {} -> {}",
                collected.before, collected.after
            );
        }

        /// A collection in another process never delays a publication
        /// (#1932). One store collects and stops at its walk, then at its
        /// compaction copy. At each stop the writer lock is free, and a
        /// second store over the same cache publishes and reads back. The
        /// stops end when the collection does: the collecting thread owns
        /// the collector, whose drop closes the channel, so no stop is
        /// awaited against the clock.
        #[test]
        fn publication_never_waits_for_a_collection() {
            let root = scratch("gc-beside-publish");
            let data = [3; 4000];
            let writer = Store::new(&root);
            writer
                .publish(&[item(1, &data), item(2, &data), item(3, &data)])
                .unwrap();
            ages(&writer, &[(1, 1), (2, 2), (3, 3)]);
            let (at, stopped) = std::sync::mpsc::channel::<&'static str>();
            let (resume, go) = std::sync::mpsc::channel::<()>();
            let go = Mutex::new(go);
            let mut collector = Store::new(&root);
            collector.on_pause = Some(Arc::new(move |stop| {
                // Its folds stop inside the writer lock.
                if matches!(stop, "paged" | "headed" | "view-read") {
                    return;
                }
                at.send(stop).unwrap();
                go.lock().unwrap().recv().unwrap();
            }));
            std::thread::scope(|scope| {
                // Evicting key 1 leaves its pack a third dead: compacted.
                // cost: one test thread, one collection of three entries.
                let collecting = scope.spawn(move || collector.collect(14_000).unwrap());
                let mut stops = Vec::new();
                for key in 10.. {
                    let Ok(stop) = stopped.recv() else {
                        break;
                    };
                    stops.push(stop);
                    let lock = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(Store::new(&root).lock_path(0))
                        .map(LockFile::from)
                        .unwrap();
                    assert!(lock.try_lock().is_ok(), "the writer lock is held at {stop}");
                    lock.unlock().unwrap();
                    let publisher = Store::new(&root);
                    publisher.publish(&[item(key, b"beside")]).unwrap();
                    if stop == "read" {
                        // A fold during the read moves rows between pages.
                        publisher.open_shard(0).unwrap().fold().unwrap();
                    }
                    assert_eq!(
                        Store::new(&root)
                            .get(EntryKind::Check, &Hash128(key))
                            .as_deref(),
                        Some(b"beside".as_slice())
                    );
                    resume.send(()).unwrap();
                }
                drop(resume);
                // A fold during each read of the shard changes its epoch:
                // the read is tried three times, then taken as inconsistent.
                // Then the compaction's copy, the merge of the published
                // packs, and the last walk.
                assert_eq!(
                    stops,
                    ["walk", "read", "read", "read", "copy", "copy", "walk"]
                );
                collecting.join().unwrap();
            });
            let rows = load(&writer);
            for key in [2, 3, 10, 11, 12, 13, 14, 15] {
                assert!(rows.contains_key(&(EntryKind::Check as u16, key)), "{key}");
            }
            assert!(!rows.contains_key(&(EntryKind::Check as u16, 1)));
            indexed_packs(&root);
        }

        /// One command: a fresh store reads [`READ`] keys, writes one new
        /// entry and is dropped; its counts, and whether it asked for a
        /// collection. Its spawner records the request, so the command
        /// never collects itself.
        fn command(root: &Path, cap: u64, new: u128) -> (cost::Counts, bool) {
            static ASKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
            fn ask(root: &Path) {
                ASKED.lock().unwrap().push(root.to_path_buf());
            }
            let asked = |root: &Path| ASKED.lock().unwrap().iter().filter(|r| *r == root).count();
            let before = asked(root);
            cost::take();
            {
                let store = DiskStore::new(root.to_path_buf())
                    .with_cap(cap)
                    .on_collection_due(ask);
                for key in 0..READ {
                    store.get(EntryKind::Check, &Hash128(key));
                }
                store.put_many(&[item(new, &[9; 16])]);
            }
            (cost::take(), asked(root) > before)
        }

        /// The cache's invariant (#1932): a command never does more work
        /// with the cache than with none. The same command runs on an
        /// empty cache, then under every state a cache can be in. No
        /// cached run lists a directory or walks; none takes the writer
        /// lock more often than the cold run, or reads or writes more
        /// index bytes beyond the pages of the entries it reads, writes
        /// and marks, and it opens only the packs of its hits.
        #[test]
        fn a_command_does_no_more_work_with_the_cache_than_without() {
            // The cache directory does not exist yet, as under a new HD_CACHE.
            let (cold, asked) = command(&scratch("no-cache").join("obj"), DEFAULT, u128::MAX);
            assert!(!asked, "an empty cache's total is known");
            assert_eq!((cold.dirs_listed, cold.walks), (0, 0), "{cold:?}");
            let mut states: Vec<(&str, PathBuf, u64, bool)> = Vec::new();
            for n in [1000, 10_000] {
                let under = cache(n, false);
                states.push(("under the cap", under, DEFAULT, false));
                // Its index alone passes a cap of one byte, so the command
                // evicts no pack and asks for a collection (#2842).
                states.push(("over the cap", cache(n, false), 1, true));
                let unknown = cache(n, false);
                unrecorded(&Store::new(&unknown));
                states.push(("total unknown", unknown, DEFAULT, true));
                let collecting = cache(n, false);
                unrecorded(&Store::new(&collecting));
                let gc = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(collecting.join("gc"))
                    .map(LockFile::from)
                    .unwrap();
                gc.lock().unwrap();
                std::mem::forget(gc);
                states.push(("another process collecting", collecting, DEFAULT, true));
                let crashed = cache(n, false);
                let store = Store::new(&crashed);
                let mut lease = { store.lease(0).unwrap() };
                lease.file.write_all(b"partial").unwrap();
                lease.committed = true;
                drop(lease);
                states.push(("crashed lease", crashed, DEFAULT, false));
            }
            // The head twice, the pages of the keys it reads and writes,
            // their pages again for the marks of stale hits, and a pack
            // table of a few rows, read and read again.
            let read = usize::try_from(READ).unwrap();
            let reads =
                (2 * HEAD_LEN + (2 * read + 1) * page_len(1) + 2 * (HEADER + 4 * TABLE_ROW)) as u64;
            let marks = (2 * read * page_len(1)) as u64;
            for (state, root, cap, wants) in states {
                let (run, asked) = command(&root, cap, u128::MAX);
                eprintln!("{state}: {run:?} cold {cold:?}");
                assert_eq!(asked, wants, "{state}");
                assert_eq!(
                    (run.dirs_listed, run.entries_listed, run.walks),
                    (0, 0, 0),
                    "{state}: {run:?}"
                );
                assert!(
                    run.writer_locks <= cold.writer_locks + 1,
                    "{state}: {run:?}"
                );
                assert!(run.packs_opened <= read as u64, "{state}: {run:?}");
                assert!(
                    run.index_read <= cold.index_read + reads,
                    "{state}: {run:?} {cold:?}"
                );
                assert!(
                    run.index_written <= cold.index_written + marks,
                    "{state}: {run:?} {cold:?}"
                );
            }
            // Readers never take the writer lock: a run of hits finishes
            // while another process holds it.
            let root = cache(1000, false);
            let held = Store::new(&root).open_shard(0).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            // cost: one test thread reading eight keys.
            let reader = std::thread::spawn(move || {
                cost::take();
                {
                    let store = DiskStore::new(root);
                    for key in 0..READ {
                        assert!(store.get(EntryKind::Check, &Hash128(key)).is_some());
                    }
                }
                tx.send(cost::take()).unwrap();
            });
            let run = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(run.writer_locks, 0, "{run:?}");
            drop(held);
            reader.join().unwrap();
        }

        /// Convergence (#1932): 10,000 packs, most of them dead, and a live
        /// set over the cap, whose index alone passes the low-water mark.
        /// No pack eviction can reach it, so commands evict nothing (#2842),
        /// keep listing nothing and ask for a collection; one collection
        /// brings the bytes on disk to the low-water mark, and the commands
        /// after it ask for none.
        #[test]
        fn an_over_cap_cache_of_ten_thousand_packs_reaches_the_low_water_mark_in_one_collection() {
            const PACKS: u128 = 10_000;
            const LIVE: u128 = 2_000;
            let root = scratch("converge");
            let store = Store::new(&root);
            {
                let mut txn = store.open_shard(0).unwrap();
                let mut published = 0;
                for key in 0..PACKS {
                    // Home shard 0, whose table tracks it.
                    let id = unique() & !(0xf << 124);
                    let frame = vec![u8::try_from(key % 251).unwrap(); 100];
                    let mut bytes = frame.clone();
                    bytes.extend(footer(&vec![((EntryKind::Check as u16, key), 0, 100)]));
                    std::fs::write(store.path(id), &bytes).unwrap();
                    txn.track(id, bytes.len() as u64);
                    published += bytes.len() as u64;
                    if key < LIVE {
                        let used = 1_000 + u64::try_from(key).unwrap();
                        let loc = Location {
                            pack: id,
                            offset: 0,
                            len: 100,
                            used,
                        };
                        txn.set((EntryKind::Check as u16, key), loc);
                    }
                }
                // The running total, as the publishers would have left it.
                txn.commit(published, || Ok(())).unwrap();
            }
            let physical = || DiskStore::new(root.clone()).packed.bytes();
            let cap = 200_000;
            assert!(physical() > 5 * cap);
            for new in 0..3 {
                let (run, asked) = command(&root, cap, PACKS + new);
                assert!(asked);
                assert_eq!(
                    (run.dirs_listed, run.walks, run.packs_evicted),
                    (0, 0, 0),
                    "{run:?}"
                );
            }
            cost::take();
            DiskStore::new(root.clone()).with_cap(cap).collect_due();
            assert_eq!(cost::take().walks, 2, "one collection walks twice");
            let after = physical();
            eprintln!("after one collection: {after} bytes, cap {cap}");
            assert!(after <= cap * 9 / 10 + page_len(1) as u64, "{after}");
            let (run, asked) = command(&root, cap, PACKS + 10);
            assert!(!asked);
            assert_eq!(
                (run.dirs_listed, run.walks, run.packs_evicted),
                (0, 0, 0),
                "{run:?}"
            );
            // The newest live entries survived.
            assert!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(LIVE - 1))
                    .is_some()
            );
        }

        /// A command over the cap evicts whole packs, least recently used
        /// first, before it ends (#2842). Three packs: `cold` and `read`,
        /// both last used two hours ago, and `large`, of `n` entries, used
        /// now. The command reads one entry of `read` and the first of
        /// `large`, so `cold` is the least recently used, and evicting it
        /// alone reaches the low-water mark. Counted: no listing or walk,
        /// one pack evicted, and the index read and written for it the
        /// same at ten times the entries.
        #[test]
        fn a_command_over_the_cap_evicts_the_least_recently_used_pack_at_a_cost_flat_in_the_cache()
        {
            let run = |n: u128| {
                let root = scratch(&format!("evict-lru-{n}"));
                let store = Store::new(&root);
                let big = vec![3; 64 << 10];
                // Keys of shard 0 above `n`, so `large` holds 0..n.
                let cold: Vec<_> = (0..64).map(|k| item(n + k, &big)).collect();
                let read: Vec<_> = (64..72).map(|k| item(n + k, &big[..4096])).collect();
                store.publish(&cold).unwrap();
                store.publish(&read).unwrap();
                let large: Vec<_> = (0..n).map(|k| item(k, &[7; 16])).collect();
                store.publish(&large).unwrap();
                let pack_of =
                    |key: u128| load(&Store::new(&root))[&(EntryKind::Check as u16, key)].pack;
                let old = SystemTime::now() - Duration::from_hours(2);
                for key in [n, n + 64] {
                    File::options()
                        .write(true)
                        .open(store.path(pack_of(key)))
                        .unwrap()
                        .set_modified(old)
                        .unwrap();
                }
                let total = Store::new(&root).total().unwrap();
                let size = |key: u128| std::fs::metadata(store.path(pack_of(key))).unwrap().len();
                // Over the cap, and within 90% of it once `cold` goes.
                let cap = total - size(n) / 2;
                assert!(total - size(n) + 4096 <= cap / 10 * 9, "{total} {cap}");
                cost::take();
                {
                    let disk = DiskStore::new(root.clone())
                        .with_cap(cap)
                        .on_collection_due(|root| {
                            panic!("{} asked for a collection", root.display())
                        });
                    assert!(disk.get(EntryKind::Check, &Hash128(n + 64)).is_some());
                    assert!(disk.get(EntryKind::Check, &Hash128(0)).is_some());
                }
                let counts = cost::take();
                let reader = Store::new(&root);
                assert!(reader.get(EntryKind::Check, &Hash128(n)).is_none());
                assert!(reader.get(EntryKind::Check, &Hash128(n + 64)).is_some());
                assert!(reader.get(EntryKind::Check, &Hash128(n - 1)).is_some());
                assert!(reader.total().unwrap() <= cap / 10 * 9);
                counts
            };
            let (small, large) = (run(1000), run(10_000));
            eprintln!("{small:?}\n{large:?}");
            for counts in [small, large] {
                assert_eq!(
                    (counts.dirs_listed, counts.walks, counts.packs_evicted),
                    (0, 0, 1),
                    "{counts:?}"
                );
            }
            // The victim's 64 keys and the two read: a page each at most.
            for counts in [small, large] {
                assert!(counts.pages_read <= 64 + 2, "{counts:?}");
            }
        }

        /// A run's record (#3342): a warm run that reads the `n` keys its
        /// last run read and `NEW` keys an edit made reads index pages for
        /// the new keys alone, at a program of 200 and 2,000 keys, beside
        /// no other entries and beside 20,000 of another toolchain. Without
        /// a record the same run reads a page per bucket its keys reach,
        /// which grows with the entries the cache holds.
        #[test]
        fn a_warm_run_reads_index_pages_only_for_keys_its_record_lacks() {
            const NEW: u128 = 3;
            // Keys spread over every shard and bucket, as content hashes are.
            let spread =
                |k: u128| Hash128(k.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835));
            let entry = |k: u128| (EntryKind::Check, spread(k), Arc::from(&[5_u8; 8][..]));
            let run = |n: u128, others: u128, record: bool| {
                let root = scratch(&format!("record-{n}-{others}-{record}"));
                let other: Vec<_> = (0..others).map(|k| entry(1 << 64 | k)).collect();
                for part in other.chunks(4096) {
                    Store::new(&root).publish(part).unwrap();
                }
                let program: Vec<_> = (0..n).map(entry).collect();
                Store::new(&root).publish(&program).unwrap();
                let open = || {
                    let disk = DiskStore::new(root.clone());
                    if record {
                        disk.with_record(Hash128(7))
                    } else {
                        disk
                    }
                };
                {
                    let disk = open();
                    for k in 0..n {
                        assert!(disk.get(EntryKind::Check, &spread(k)).is_some());
                    }
                }
                let edit: Vec<_> = (0..NEW).map(|k| entry(1 << 65 | k)).collect();
                Store::new(&root).publish(&edit).unwrap();
                cost::take();
                {
                    let disk = open();
                    for k in (0..n).chain((0..NEW).map(|k| 1 << 65 | k)) {
                        assert!(disk.get(EntryKind::Check, &spread(k)).is_some());
                    }
                }
                cost::take()
            };
            for (n, others) in [(200, 0), (200, 20_000), (2_000, 0), (2_000, 20_000)] {
                let counts = run(n, others, true);
                eprintln!("{n} keys, {others} others: {counts:?}");
                assert!(
                    counts.pages_read <= u64::try_from(NEW).unwrap(),
                    "{n} {others}: {counts:?}"
                );
            }
            let without = run(2_000, 20_000, false);
            eprintln!("no record: {without:?}");
            assert!(without.pages_read > 100, "{without:?}");
        }

        /// A collection removes the run records no run used for a week and
        /// keeps the rest; a run that reads an old record marks it used.
        #[test]
        fn a_collection_removes_run_records_no_run_used_for_a_week() {
            let root = scratch("record-age");
            Store::new(&root).publish(&[item(1, b"one")]).unwrap();
            let used = |name: u128| {
                let disk = DiskStore::new(root.clone()).with_record(Hash128(name));
                assert!(disk.get(EntryKind::Check, &Hash128(1)).is_some());
            };
            for name in [1, 2, 3] {
                used(name);
            }
            let runs = root.join(NAMESPACE).join("runs");
            let path = |name: u128| runs.join(format!("{name:032x}"));
            let old = SystemTime::now() - RECORD_AGE - Duration::from_hours(1);
            for name in [2, 3] {
                File::options()
                    .write(true)
                    .open(path(name))
                    .unwrap()
                    .set_modified(old)
                    .unwrap();
            }
            // Run 3 is used again before the collection.
            used(3);
            Store::new(&root).collect(u64::MAX).unwrap();
            assert!(path(1).exists());
            assert!(!path(2).exists());
            assert!(path(3).exists());
        }

        /// A run record counts in the total the cap holds: a run's write
        /// adds its bytes to its shard's running total, a rewrite that
        /// shrinks it takes them off, and a collection's walk counts the
        /// file. The running total also holds the shard logs, which the
        /// walk leaves out, so the two differ by the same bytes throughout.
        #[test]
        fn a_run_record_counts_in_the_total_the_cap_holds() {
            let root = scratch("record-total");
            Store::new(&root)
                .publish(&[item(1, b"one"), item(2, b"two")])
                .unwrap();
            // In the entries' shard, whose log exists already.
            let name = 7_u128;
            assert_eq!(shard_of(name), shard_of(1));
            let run = |keys: &[u128]| {
                let disk = DiskStore::new(root.clone()).with_record(Hash128(name));
                for &key in keys {
                    assert!(disk.get(EntryKind::Check, &Hash128(key)).is_some());
                }
            };
            let path = root
                .join(NAMESPACE)
                .join("runs")
                .join(format!("{name:032x}"));
            let walked = || Store::new(&root).walk().unwrap().total;
            let logs = || Store::new(&root).total().unwrap() - walked();
            let (bare, before) = (walked(), logs());
            run(&[1, 2]);
            let two = std::fs::metadata(&path).unwrap().len();
            assert_eq!(walked(), bare + two);
            assert_eq!(logs(), before);
            run(&[1]);
            let one = std::fs::metadata(&path).unwrap().len();
            assert!(one < two);
            assert_eq!(walked(), bare + one);
            assert_eq!(logs(), before);
            let collected = Store::new(&root).collect(u64::MAX).unwrap();
            assert_eq!(collected.before, bare + one);
            assert_eq!(logs(), Store::new(&root).total().unwrap() - collected.after);
        }

        /// Sixteen stores publish at once (#1932), each its own keys in
        /// its own shard, as runs of disjoint keys do. Counted: no
        /// publication waits for another's lock, each takes one shard lock
        /// per publish, and every entry reads back.
        #[test]
        fn sixteen_publishers_of_disjoint_keys_never_wait_for_each_other() {
            const RUNS: u128 = 20;
            let root = scratch("disjoint");
            let start = std::sync::Barrier::new(16);
            let counts: Vec<cost::Counts> = std::thread::scope(|scope| {
                let workers: Vec<_> = (0..16_u128)
                    .map(|shard| {
                        let (root, start) = (&root, &start);
                        // cost: one test thread of RUNS publications.
                        scope.spawn(move || {
                            let store = Store::new(root);
                            start.wait();
                            cost::take();
                            for run in 0..RUNS {
                                let batch: Vec<_> = (0..8)
                                    .map(|n| item((shard << 124) | (run * 8 + n), &[7; 64]))
                                    .collect();
                                store.publish(&batch).unwrap();
                            }
                            cost::take()
                        })
                    })
                    .collect();
                workers.into_iter().map(|w| w.join().unwrap()).collect()
            });
            for c in &counts {
                assert_eq!(
                    (c.lock_waits, c.writer_locks),
                    (0, u64::try_from(RUNS).unwrap()),
                    "{c:?}"
                );
            }
            let reader = Store::new(&root);
            for shard in 0..16_u128 {
                for n in 0..RUNS * 8 {
                    assert!(
                        reader
                            .get(EntryKind::Check, &Hash128((shard << 124) | n))
                            .is_some()
                    );
                }
            }
            indexed_packs(&root);
        }

        /// Sixteen stores publish the same key at once, again and again:
        /// every read finds one whole value, and the index holds one row
        /// for it, inside its pack.
        #[test]
        fn publishers_of_one_key_leave_one_whole_entry() {
            let root = scratch("same-key");
            let start = std::sync::Barrier::new(16);
            std::thread::scope(|scope| {
                for writer in 0..16_u8 {
                    let (root, start) = (&root, &start);
                    // cost: one test thread of ten publications.
                    scope.spawn(move || {
                        let store = Store::new(root);
                        start.wait();
                        for _ in 0..10 {
                            store.publish(&[item(1, &[writer; 4096])]).unwrap();
                            let got = Store::new(root).get(EntryKind::Check, &Hash128(1)).unwrap();
                            assert!(got.iter().all(|&b| b == got[0]), "a torn value");
                        }
                    });
                }
            });
            let rows = DiskStore::new(root.clone()).index_entries();
            assert_eq!(rows.len(), 1);
            indexed_packs(&root);
            let got = Store::new(&root)
                .get(EntryKind::Check, &Hash128(1))
                .unwrap();
            assert_eq!(got.len(), 4096);
            assert!(got.iter().all(|&b| b == got[0]));
        }

        #[test]
        fn a_fold_keeps_an_open_readers_log_snapshot_whole() {
            let root = scratch("fold-open-log");
            let store = Store::new(&root);
            store.publish(&[item(1, b"one"), item(2, b"two")]).unwrap();
            let path = store.log_path(0);
            let before = log_decode(&std::fs::read(&path).unwrap());
            assert!(!before.ops.is_empty());
            // The reader opens before publication but reads after it, as
            // a read_to_end split across the writer's fold can do.
            let mut reader = File::open(&path).unwrap();
            store.open_shard(0).unwrap().fold().unwrap();
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).unwrap();
            let held = log_decode(&bytes);
            assert_eq!(held.ops, before.ops, "an open snapshot retains its records");
            assert_eq!(held.header.unwrap().epoch, before.header.unwrap().epoch);
            let published = log_decode(&std::fs::read(path).unwrap());
            assert!(published.ops.is_empty());
            assert_eq!(
                published.header.unwrap().epoch,
                before.header.unwrap().epoch + 1
            );
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(1))
                    .as_deref(),
                Some(b"one".as_slice())
            );
        }

        /// A reader after the first fold publishes its log (#1977) sees
        /// the new head with the records already folded: it finds the key.
        #[test]
        fn a_reader_after_the_first_folds_log_publication_finds_the_key() {
            let root = scratch("fold-shortened");
            let mut writer = Store::new(&root);
            let reader_root = root.clone();
            let found = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&found);
            writer.on_pause = Some(Arc::new(move |stop| {
                if stop == "headed" {
                    let got = Store::new(&reader_root).get(EntryKind::Check, &Hash128(1));
                    seen.lock()
                        .unwrap()
                        .push(got.as_deref() == Some(b"one".as_slice()));
                }
            }));
            writer.publish(&[item(1, b"one")]).unwrap();
            writer.open_shard(0).unwrap().fold().unwrap();
            assert_eq!(*found.lock().unwrap(), [true]);
        }

        /// A reader whose view predates a fold that split a bucket finds a
        /// key the split moved: the newer page without it makes it read
        /// the shard again.
        #[test]
        fn a_reader_finds_a_key_a_later_fold_moved_to_a_new_bucket() {
            let root = scratch("fold-split");
            let writer = Store::new(&root);
            let key = |k: u128| k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let batch = |from: u128, to: u128| -> Vec<_> {
                (from..to).map(|k| item(key(k), &k.to_le_bytes())).collect()
            };
            writer.publish(&batch(0, 30)).unwrap();
            writer.open_shard(0).unwrap().fold().unwrap();
            // The reader has read the shard's log, one bucket, and no page.
            let reader = Store::new(&root);
            let view = reader.read_view(0);
            assert_eq!(view.head.map(Head::buckets), Some(1));
            Store::snapshot(&mut reader.state(0)).views.insert(0, view);
            writer.publish(&batch(30, 60)).unwrap();
            let mut shard = writer.open_shard(0).unwrap();
            shard.fold().unwrap();
            let head = shard.txn().unwrap().head;
            assert_eq!(head.buckets(), 2);
            let moved = (0..30)
                .find(|&k| head.bucket(key(k)) == 1)
                .expect("a key the split moved");
            drop(shard);
            cost::take();
            assert_eq!(
                reader
                    .get(EntryKind::Check, &Hash128(key(moved)))
                    .as_deref(),
                Some(moved.to_le_bytes().as_slice())
            );
            // One committed fold since the view: one more read of the log.
            assert_eq!(cost::take().views_read, 1);
        }

        /// A reader whose view predates a fold that merged a bucket away
        /// (#2054) finds a key the merge moved: the page its head names is
        /// gone, which a fold that committed since does, so it reads the
        /// shard again, once. Before, the missing page read as an old,
        /// empty one, and the key missed.
        #[test]
        fn a_reader_finds_a_key_a_later_fold_merged_out_of_a_removed_bucket() {
            let root = scratch("fold-merge");
            let writer = Store::new(&root);
            let key = |k: u128| k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let batch = |from: u128, to: u128| -> Vec<_> {
                (from..to).map(|k| item(key(k), &k.to_le_bytes())).collect()
            };
            writer.publish(&batch(0, 30)).unwrap();
            writer.open_shard(0).unwrap().fold().unwrap();
            writer.publish(&batch(30, 60)).unwrap();
            let mut shard = writer.open_shard(0).unwrap();
            shard.fold().unwrap();
            let head = shard.txn().unwrap().head;
            assert_eq!(head.buckets(), 2);
            drop(shard);
            let survivor = (0..60).find(|&k| head.bucket(key(k)) == 1).unwrap();
            let reader = Store::new(&root);
            let view = reader.read_view(0);
            Store::snapshot(&mut reader.state(0)).views.insert(0, view);
            let mut shard = writer.open_shard(0).unwrap();
            for k in (0..60).filter(|&k| k != survivor) {
                shard.remove((EntryKind::Check as u16, key(k))).unwrap();
            }
            shard.commit(0, || Ok(())).unwrap();
            shard.fold().unwrap();
            assert_eq!(shard.txn().unwrap().head.buckets(), 1, "the fold merged");
            drop(shard);
            cost::take();
            assert_eq!(
                reader
                    .get(EntryKind::Check, &Hash128(key(survivor)))
                    .as_deref(),
                Some(survivor.to_le_bytes().as_slice())
            );
            assert_eq!(cost::take().views_read, 1);
        }

        /// A reader between a splitting fold's pages and its log header
        /// (#2054) reads the old epoch, whose log still holds the keys
        /// the fold moves, and a page that fold wrote without them: the
        /// log, read again at the same epoch, shows no fold committed, so
        /// the log's change stands. Before, it read the log once more and
        /// missed every key the split moved. One more log read in all:
        /// the stale page is then taken as read under the view.
        #[test]
        fn a_reader_between_a_folds_pages_and_its_header_finds_every_key() {
            let root = scratch("fold-paged");
            let mut writer = Store::new(&root);
            let key = |k: u128| k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let batch = |from: u128, to: u128| -> Vec<_> {
                (from..to).map(|k| item(key(k), &k.to_le_bytes())).collect()
            };
            writer.publish(&batch(0, 30)).unwrap();
            writer.open_shard(0).unwrap().fold().unwrap();
            writer.publish(&batch(30, 60)).unwrap();
            let reader_root = root.clone();
            let found = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&found);
            writer.on_pause = Some(Arc::new(move |stop| {
                if stop == "paged" {
                    let reader = Store::new(&reader_root);
                    cost::take();
                    let hits = (0..60)
                        .filter(|&k| {
                            reader.get(EntryKind::Check, &Hash128(key(k))).as_deref()
                                == Some(k.to_le_bytes().as_slice())
                        })
                        .count();
                    seen.lock().unwrap().push((hits, cost::take().views_read));
                }
            }));
            let mut shard = writer.open_shard(0).unwrap();
            shard.fold().unwrap();
            assert_eq!(shard.txn().unwrap().head.buckets(), 2, "the fold split");
            assert_eq!(*found.lock().unwrap(), [(60, 2)]);
        }

        /// A torn tail of a shard's log is skipped by readers and cut by
        /// the next writer; a batch whose checksum fails ends the log
        /// there, so the batches after it are not read either.
        #[test]
        fn a_torn_log_tail_is_cut_and_a_bad_batch_ends_the_log() {
            let root = scratch("torn-log");
            let store = Store::new(&root);
            store.publish(&[item(1, b"one")]).unwrap();
            let log = store.log_path(0);
            let append = |bytes: &[u8]| {
                let mut file = OpenOptions::new().append(true).open(&log).unwrap();
                file.write_all(bytes).unwrap();
            };
            let len = || std::fs::metadata(&log).unwrap().len();
            let whole = len();
            append(&[1, 2, 3]);
            assert!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(1))
                    .is_some()
            );
            drop(store.open_shard(0).unwrap());
            assert_eq!(len(), whole, "the writer cut the torn tail");
            let loc = |n: u64| Location {
                pack: 1,
                offset: 0,
                len: n,
                used: 0,
            };
            let mut bad = log_frame(&[Op::Set((EntryKind::Check as u16, 3), loc(3))]);
            let last = bad.len() - 1;
            bad[last] ^= 0xff;
            append(&bad);
            append(&log_frame(&[Op::Set((EntryKind::Check as u16, 4), loc(4))]));
            let reader = Store::new(&root);
            assert!(reader.get(EntryKind::Check, &Hash128(1)).is_some());
            assert!(reader.get(EntryKind::Check, &Hash128(4)).is_none());
            store.publish(&[item(5, b"five")]).unwrap();
            assert_eq!(
                Store::new(&root)
                    .get(EntryKind::Check, &Hash128(5))
                    .as_deref(),
                Some(b"five".as_slice())
            );
            assert_eq!(load(&store).len(), 2);
        }

        /// A reader whose view of a log predates a fold takes the page the
        /// fold wrote, which is newer than the log's change it holds.
        #[test]
        fn a_page_a_later_fold_wrote_wins_over_an_older_log_view() {
            let root = scratch("fold-epoch");
            let writer = Store::new(&root);
            writer.publish(&[item(1, b"old")]).unwrap();
            let reader = Store::new(&root);
            // The reader reads shard 0's log, holding key 1's old change.
            assert!(reader.get(EntryKind::Check, &Hash128(2)).is_none());
            writer.publish(&[item(1, b"new")]).unwrap();
            writer.open_shard(0).unwrap().fold().unwrap();
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(1)).as_deref(),
                Some(b"new".as_slice())
            );
        }

        /// A holder removes its claim file as it lets the claim go
        /// (#2842), Nix's `PathLocks` way: a run that opened the file
        /// before and locks it after finds the byte the holder wrote, and
        /// the next miss of the key makes a new, live file. Counted: one
        /// claim file while a claim is held, none after.
        #[test]
        fn a_released_claim_leaves_no_file_and_a_late_locker_finds_it_stale() {
            let root = scratch("claim-stale");
            let store = |root: &Path| {
                let mut store = Store::new(root);
                store.claiming = true;
                store
            };
            let (holder, other) = (store(&root), store(&root));
            drop(holder.join());
            drop(other.join());
            let key = Hash128(5);
            let claims = root.join(NAMESPACE).join("claims");
            // cost: a test listing one small directory.
            let files = || std::fs::read_dir(&claims).map_or(0, Iterator::count);
            assert!(holder.get_or_claim(EntryKind::Check, &key).is_none());
            assert!(holder.held(EntryKind::Check, &key));
            assert_eq!(files(), 1);
            // A run opens the claim file while the holder computes.
            let (early, path) = other.open_claim((EntryKind::Check as u16, key.0)).unwrap();
            holder.abandon(EntryKind::Check, &key);
            assert_eq!(files(), 0, "the holder removed its claim file");
            early.try_lock().unwrap();
            assert_eq!(
                early.metadata().unwrap().len(),
                1,
                "the byte says it is stale"
            );
            assert!(Store::live(early, path).is_none());
            // The next miss makes a new, live claim file, and lets it go.
            assert!(other.get_or_claim(EntryKind::Check, &key).is_none());
            assert!(other.held(EntryKind::Check, &key));
            assert_eq!(files(), 1);
            other.abandon(EntryKind::Check, &key);
            assert_eq!(files(), 0);
        }

        /// Runs beside each other publish as each claimed entry is put; each
        /// appends its publications to one pack, which a reader that opened
        /// it before reads past its old end (#2842). The last run to leave
        /// merges the group's packs into one and removes `group`, `waits`
        /// and `claims`. Counted: one pack per run, then one in all.
        #[test]
        fn runs_beside_each_other_append_to_a_pack_each_and_the_last_merges_them() {
            let root = scratch("group");
            let ns = root.join(NAMESPACE);
            let packs = || {
                // cost: a test listing one small directory.
                std::fs::read_dir(&ns)
                    .unwrap()
                    .filter(|e| {
                        e.as_ref()
                            .unwrap()
                            .path()
                            .extension()
                            .is_some_and(|x| x == "pack")
                    })
                    .count()
            };
            let (a, b) = (Store::new(&root), Store::new(&root));
            drop(a.join());
            drop(b.join());
            assert!(a.crowded(None) && b.crowded(None), "each finds the other");
            assert!(ns.join("group").is_file());
            a.publish(&[item(1, b"one")]).unwrap();
            let reader = Store::new(&root);
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(1)).as_deref(),
                Some(&b"one"[..])
            );
            a.publish(&[item(2, b"two"), item(3, b"three")]).unwrap();
            b.publish(&[item(4, b"four")]).unwrap();
            b.publish(&[item(5, b"five")]).unwrap();
            assert_eq!(packs(), 2, "one pack per run");
            // The reader's pack handle predates the second append.
            if let Some(state) = reader.state(0).as_mut() {
                state.clear_views();
                state.pages.clear();
            }
            assert_eq!(
                reader.get(EntryKind::Check, &Hash128(3)).as_deref(),
                Some(&b"three"[..])
            );
            std::fs::write(ns.join("waits"), b"w").unwrap();
            assert!(!a.settle(u64::MAX).unwrap());
            assert_eq!(packs(), 2, "a run with another beside it merges nothing");
            assert!(ns.join("group").is_file());
            assert!(!b.settle(u64::MAX).unwrap());
            assert_eq!(packs(), 1, "the last run merges the group's packs");
            for name in ["group", "waits", "claims"] {
                assert!(!ns.join(name).exists(), "{name}");
            }
            let fresh = Store::new(&root);
            for (key, bytes) in [(1, &b"one"[..]), (3, b"three"), (5, b"five")] {
                assert_eq!(
                    fresh.get(EntryKind::Check, &Hash128(key)).as_deref(),
                    Some(bytes)
                );
            }
        }

        /// A run alone claims nothing (#1932): no claim file, no wait.
        #[test]
        fn a_lone_run_claims_nothing() {
            // A lone run's misses at n and 10n: one membership probe per
            // miss, one `solo` lock for the run, no claim file (#2056).
            for n in [8, 80] {
                let root = scratch(&format!("claim-lone-{n}"));
                let store = DiskStore::new(root.clone()).with_claims();
                cost::take();
                for key in 0..n {
                    assert!(store.get(EntryKind::Check, &Hash128(key)).is_none());
                }
                let counts = cost::take();
                assert_eq!(counts.run_probes, u64::try_from(n).unwrap());
                assert_eq!(counts.solo_locks, 1);
                assert_eq!(counts.claim_waits + counts.lone_claims, 0);
                assert!(!root.join(NAMESPACE).join("claims").exists());
            }
        }

        /// A run that joins while a lone run computes a miss waits for the
        /// lone run to claim it, then for the claim, and reads the entry
        /// (#2056): store A misses key 7 alone; B joins and misses 7, and
        /// waits on `solo`; A's next miss finds B, claims 7 and lets B on;
        /// A puts 7, which B reads.
        #[test]
        fn a_run_joining_a_lone_runs_computation_waits_for_its_entry() {
            let root = scratch("claim-lone-join");
            let a = DiskStore::new(root.clone()).with_claims();
            assert!(a.get(EntryKind::Check, &Hash128(7)).is_none());
            let mut b = DiskStore::new(root.clone()).with_claims();
            let (waiting, waits) = std::sync::mpsc::channel();
            b.packed.on_pause = Some(Arc::new(move |at| {
                if at != "view-read" {
                    let _ = waiting.send(at);
                }
            }));
            drop(b.packed.join());
            // cost: one test thread, one miss.
            let joiner = std::thread::spawn(move || {
                cost::take();
                let got = b.get(EntryKind::Check, &Hash128(7));
                (got, cost::take())
            });
            assert_eq!(waits.recv().unwrap(), "solo-wait");
            cost::take();
            assert!(a.get(EntryKind::Check, &Hash128(8)).is_none());
            assert_eq!(cost::take().lone_claims, 1);
            // B polls `solo`, finds it free and meets A's claim of 7.
            assert_eq!(waits.recv().unwrap(), "claim-before-wait");
            a.put(EntryKind::Check, &Hash128(7), b"computed");
            let (got, counts) = joiner.join().unwrap();
            assert_eq!(got.as_deref(), Some(&b"computed"[..]));
            assert_eq!(
                (counts.solo_waits, counts.claim_waits, counts.stalls),
                (1, 1, 0)
            );
        }

        /// A lone run's miss put before another run joins is claimed as
        /// computed, and the probe at its put asks for publication; an
        /// abandoned lone miss is forgotten, so nothing claims it.
        #[test]
        fn a_lone_runs_put_probes_and_its_abandoned_miss_is_not_claimed() {
            let root = scratch("claim-lone-put");
            let a = DiskStore::new(root.clone()).with_claims();
            assert!(a.get(EntryKind::Check, &Hash128(1)).is_none());
            assert!(a.get(EntryKind::Check, &Hash128(2)).is_none());
            a.abandon(EntryKind::Check, &Hash128(2));
            cost::take();
            assert!(!a.wanted(EntryKind::Check, &Hash128(1)));
            assert_eq!(cost::take().run_probes, 1);
            let b = DiskStore::new(root.clone()).with_claims();
            drop(b.packed.join());
            assert!(a.get(EntryKind::Check, &Hash128(3)).is_none());
            assert!(a.packed.held(EntryKind::Check, &Hash128(1)));
            assert!(!a.packed.held(EntryKind::Check, &Hash128(2)));
            assert!(a.wanted(EntryKind::Check, &Hash128(1)));
        }

        #[test]
        fn lone_handoff_visits_each_original_note_once() {
            for n in [8_u128, 80] {
                let root = scratch(&format!("claim-handoff-work-{n}"));
                let a = DiskStore::new(root.clone()).with_claims();
                for key in 0..n {
                    assert!(a.get(EntryKind::Check, &Hash128(key)).is_none());
                }
                let b = DiskStore::new(root).with_claims();
                drop(b.packed.join());
                cost::take();
                assert!(a.packed.crowded(None));
                let work = cost::take();
                assert_eq!(u128::from(work.lone_transfers), n);
                assert_eq!(u128::from(work.lone_claims), n);
                assert_eq!(a.packed.claims().len() as u128, n);
                assert!(a.packed.lone().is_empty());
            }
        }

        #[derive(Clone, Copy, Debug)]
        enum LoneFinish {
            Put,
            Abandon,
            Publish,
        }

        // The transition is paused after opening the claim file. A terminal
        // operation must not lose this key between the lone and claim maps.
        fn finish_during_lone_handoff(
            action: LoneFinish,
        ) -> Result<(), Box<dyn std::error::Error>> {
            let root = scratch(&format!("claim-handoff-{action:?}"));
            let (phases, phase) = std::sync::mpsc::channel();
            let (resume, resumed) = std::sync::mpsc::channel();
            let resumed = Mutex::new(resumed);
            let transitions = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = Arc::clone(&transitions);
            let mut a = DiskStore::new(root.clone()).with_claims();
            a.packed.on_pause = Some(Arc::new(move |at| {
                if at == "claim-lone-transfer" {
                    counted.fetch_add(1, Ordering::Relaxed);
                    assert!(phases.send(at).is_ok());
                    assert!(
                        resumed
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .recv_timeout(Duration::from_secs(5))
                            .is_ok()
                    );
                } else if matches!(
                    at,
                    "claim-lone-put" | "claim-lone-abandon" | "claim-lone-release"
                ) {
                    assert!(phases.send(at).is_ok());
                }
            }));
            let key = Hash128(7);
            // Kind 3 is Depfiles, matching the reported std-skim claim.
            assert!(a.get_claimed(EntryKind::Depfiles, &key).is_none());
            let b = DiskStore::new(root.clone()).with_claims();
            drop(b.packed.join());
            std::thread::scope(|scope| -> Result<(), Box<dyn std::error::Error>> {
                // cost: one transfer worker for the single noted miss.
                let transfer = scope.spawn(|| {
                    assert!(a.get(EntryKind::Check, &Hash128(9)).is_none());
                });
                assert_eq!(
                    phase.recv_timeout(Duration::from_secs(5))?,
                    "claim-lone-transfer"
                );
                // cost: one terminal-state worker for that same miss.
                let terminal = scope.spawn(|| match action {
                    LoneFinish::Put => {
                        a.wanted(EntryKind::Depfiles, &key);
                    }
                    LoneFinish::Abandon => a.abandon(EntryKind::Depfiles, &key),
                    LoneFinish::Publish => a.put(EntryKind::Depfiles, &key, b"computed"),
                });
                let expected = match action {
                    LoneFinish::Put => "claim-lone-put",
                    LoneFinish::Abandon => "claim-lone-abandon",
                    LoneFinish::Publish => "claim-lone-release",
                };
                assert_eq!(phase.recv_timeout(Duration::from_secs(5))?, expected);
                resume.send(())?;
                assert!(terminal.join().is_ok());
                assert!(transfer.join().is_ok());
                Ok(())
            })?;
            assert_eq!(transitions.load(Ordering::Relaxed), 1);
            // This is the exact invariant that the CLI failures hit. The
            // original handoff leaves an uncomputed off-path claim here.
            assert!(a.packed.before_waiting());
            if !matches!(action, LoneFinish::Put) {
                assert!(!a.packed.held(EntryKind::Depfiles, &key));
            }
            Ok(())
        }

        #[test]
        fn completion_during_lone_handoff_is_not_lost() -> Result<(), Box<dyn std::error::Error>> {
            finish_during_lone_handoff(LoneFinish::Put)
        }

        #[test]
        fn abandonment_during_lone_handoff_is_not_lost() -> Result<(), Box<dyn std::error::Error>> {
            finish_during_lone_handoff(LoneFinish::Abandon)
        }

        #[test]
        fn publication_during_lone_handoff_is_not_lost() -> Result<(), Box<dyn std::error::Error>> {
            finish_during_lone_handoff(LoneFinish::Publish)
        }

        /// The hang of #2056's first fix: a lone run that misses 7 and then
        /// blocks on its child, as `hd test` does on a test child, never
        /// misses again, so it never claims 7 or lets `solo` go. The child
        /// joins, misses 7, waits the default deadline (19 polls), logs
        /// the stall and computes 7 itself; the parent then goes on.
        #[test]
        fn a_lone_run_blocked_on_its_joiner_lets_it_compute_after_the_deadline() {
            let root = scratch("claim-lone-blocked");
            let parent = DiskStore::new(root.clone()).with_claims();
            assert!(parent.get(EntryKind::Check, &Hash128(7)).is_none());
            let child_root = root.clone();
            // The parent blocks on its child, with no miss in between.
            // cost: one test thread, one miss.
            let (got, counts) = std::thread::spawn(move || {
                let child = DiskStore::new(child_root).with_claims();
                cost::take();
                let got = child.get(EntryKind::Check, &Hash128(7));
                child.put(EntryKind::Check, &Hash128(7), b"child");
                (got, cost::take())
            })
            .join()
            .unwrap();
            assert!(got.is_none(), "the child computes 7 itself");
            assert_eq!(
                (counts.solo_waits, counts.wait_polls, counts.stalls),
                (1, 19, 1)
            );
            let log = std::fs::read_to_string(root.join(NAMESPACE).join("stalls")).unwrap();
            assert_eq!(log.lines().count(), 1, "{log}");
            assert!(
                log.contains("waited 1000 ms for a lone run's unclaimed entries"),
                "{log}"
            );
            // The parent's own put of 7 goes on beside the child's.
            parent.put(EntryKind::Check, &Hash128(7), b"parent");
            assert!(parent.get(EntryKind::Check, &Hash128(7)).is_some());
        }

        /// A claim holder blocked on the run that waits for it: the waiter
        /// computes after its deadline, and its later contested miss does
        /// not wait at all. A full `stalls` log starts over.
        #[test]
        fn a_claim_holder_blocked_on_its_waiter_lets_it_compute_after_the_deadline() {
            let root = scratch("claim-blocked");
            let holder = DiskStore::new(root.clone()).with_claims();
            let peer = DiskStore::new(root.clone()).with_claims();
            drop(peer.packed.join());
            for key in [7, 8] {
                assert!(holder.get(EntryKind::Check, &Hash128(key)).is_none());
                assert!(holder.packed.held(EntryKind::Check, &Hash128(key)));
            }
            let log = root.join(NAMESPACE).join("stalls");
            std::fs::write(
                &log,
                vec![b'x'; usize::try_from(STALL_LOG_CAP).unwrap() + 1],
            )
            .unwrap();
            let child_root = root.clone();
            // cost: one test thread, two misses.
            let counts = std::thread::spawn(move || {
                let mut child = DiskStore::new(child_root).with_claims();
                child.packed.deadline = std::time::Duration::from_millis(20);
                cost::take();
                assert!(child.get(EntryKind::Check, &Hash128(7)).is_none());
                assert!(!child.packed.held(EntryKind::Check, &Hash128(7)));
                assert!(child.get(EntryKind::Check, &Hash128(8)).is_none());
                cost::take()
            })
            .join()
            .unwrap();
            // 1 + 2 + 5 + 10 + 2 ms: five polls, one wait for two misses.
            assert_eq!(
                (counts.claim_waits, counts.wait_polls, counts.stalls),
                (1, 5, 1)
            );
            let log = std::fs::read_to_string(&log).unwrap();
            assert_eq!(log.lines().count(), 1, "the full log started over");
            assert!(log.contains("waited 20 ms for claim "), "{log}");
        }

        /// A lone run lets `solo` go once nothing it missed is unpublished,
        /// by a publication or an abandon, so a run that joins then waits
        /// for nothing.
        #[test]
        fn a_lone_run_with_nothing_unpublished_lets_a_joiner_on_at_once() {
            for publish in [true, false] {
                let root = scratch("claim-lone-done");
                let a = DiskStore::new(root.clone()).with_claims();
                assert!(a.get(EntryKind::Check, &Hash128(1)).is_none());
                if publish {
                    a.put(EntryKind::Check, &Hash128(1), b"one");
                } else {
                    a.abandon(EntryKind::Check, &Hash128(1));
                }
                let b = DiskStore::new(root.clone()).with_claims();
                cost::take();
                assert_eq!(b.get(EntryKind::Check, &Hash128(1)).is_some(), publish);
                assert_eq!(cost::take().solo_waits, 0, "publish: {publish}");
            }
        }

        /// Repeated sole-run probes must neither stack locks nor lose
        /// membership. A second independent handle then makes both peers
        /// visible, and its close releases membership without stale state.
        #[test]
        fn run_membership_survives_repeated_probes_and_peer_departure() {
            let root = scratch("run-membership");
            let a = Store::new(&root);
            for _ in 0..32 {
                assert!(!a.crowded(None));
            }
            assert!(a.root.join("run").is_file());
            let b = Store::new(&root);
            drop(b.join());
            assert!(a.crowded(None));
            assert!(b.crowded(None));
            drop(b);
            let mut runs = a.join();
            assert!(runs.as_mut().unwrap().alone().unwrap());
            assert_eq!(cost::take().claim_waits, 0);
        }

        /// Eight runs miss a key together. Publication follows all seven
        /// wait announcements, and the holder stays alive until every
        /// reader reports a hit. No sleep chooses the protocol order.
        #[test]
        fn runs_missing_one_key_compute_it_once_and_read_it_before_the_holder_ends()
        -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            let root = scratch("claim-once");
            // cost: 200 fresh keys, eight runs per key; only the final
            // index/claim checks enumerate the accumulated fixture state.
            for key in 0..200 {
                let computed = std::sync::atomic::AtomicUsize::new(0);
                let read = std::sync::atomic::AtomicUsize::new(0);
                let start = std::sync::Barrier::new(8);
                let (entered_tx, entered_rx) = std::sync::mpsc::channel();
                let entered_rx = Mutex::new(entered_rx);
                let (read_tx, read_rx) = std::sync::mpsc::channel();
                let read_rx = Mutex::new(read_rx);
                let (resume, paused): (Vec<_>, Vec<_>) =
                    (0..8).map(|_| std::sync::mpsc::channel()).unzip();
                let waits = std::thread::scope(|scope| {
                    let runs: Vec<_> = paused
                        .into_iter()
                        .map(|paused| {
                            let paused = Mutex::new(paused);
                            let entered_tx = entered_tx.clone();
                            let read_tx = read_tx.clone();
                            let (root, start, computed, read, resume, entered_rx, read_rx) = (
                                &root,
                                &start,
                                &computed,
                                &read,
                                &resume,
                                &entered_rx,
                                &read_rx,
                            );
                            // cost: one test thread, one command, one miss.
                            scope.spawn(
                                move || -> Result<u64, Box<dyn std::error::Error + Send + Sync>> {
                                    let mut disk = DiskStore::new(root.clone()).with_claims();
                                    // Stall escape is covered separately. Here the
                                    // channel timeouts bound fixture liveness, while
                                    // scheduling cannot select a duplicate compute.
                                    disk.packed.deadline = Duration::MAX;
                                    disk.packed.on_pause = Some(Arc::new(move |at| {
                                        if at == "claim-before-wait" {
                                            assert!(
                                                entered_tx.send(()).is_ok(),
                                                "holder receives wait announcements"
                                            );
                                            assert!(
                                                paused.lock().is_ok_and(|paused| {
                                                    paused
                                                        .recv_timeout(Duration::from_secs(10))
                                                        .is_ok()
                                                }),
                                                "holder publishes before releasing waiters"
                                            );
                                        }
                                    }));
                                    drop(disk.packed.join());
                                    let store = crate::DeferredStore::new(disk);
                                    start.wait();
                                    cost::take();
                                    if let Some(bytes) = store.get(EntryKind::Check, &Hash128(key))
                                    {
                                        assert_eq!(&bytes[..], b"computed");
                                        read.fetch_add(1, Ordering::Relaxed);
                                        read_tx.send(())?;
                                    } else {
                                        computed.fetch_add(1, Ordering::Relaxed);
                                        let entered = entered_rx
                                            .lock()
                                            .map_err(|_| "wait announcements poisoned")?;
                                        for _ in 0..7 {
                                            entered.recv_timeout(Duration::from_secs(10))?;
                                        }
                                        store.put(EntryKind::Check, &Hash128(key), b"computed");
                                        for resume in resume {
                                            resume.send(())?;
                                        }
                                        let finished = read_rx
                                            .lock()
                                            .map_err(|_| "read acknowledgments poisoned")?;
                                        for _ in 0..7 {
                                            finished.recv_timeout(Duration::from_secs(10))?;
                                        }
                                        assert_eq!(
                                            read.load(Ordering::Relaxed),
                                            7,
                                            "reads precede holder exit"
                                        );
                                    }
                                    drop(store);
                                    Ok(cost::take().claim_waits)
                                },
                            )
                        })
                        .collect();
                    let mut waits = 0;
                    for run in runs {
                        waits += run.join().map_err(|_| "claim test worker failed")??;
                    }
                    Ok::<u64, Box<dyn std::error::Error + Send + Sync>>(waits)
                })?;
                assert_eq!(computed.load(Ordering::Relaxed), 1, "key {key}");
                assert_eq!(read.load(Ordering::Relaxed), 7, "key {key}");
                assert_eq!(waits, 7, "key {key}");
            }
            assert_eq!(DiskStore::new(root.clone()).index_entries().len(), 200);
            // A holder removes its claim file as it lets go, and the last
            // run of each round removes the directory (#2842).
            assert!(!root.join(NAMESPACE).join("claims").exists());
            assert!(!root.join(NAMESPACE).join("waits").exists());
            Ok(())
        }

        /// Both runs finish an entry after their workers decide to wait,
        /// but before those workers block. The completed entries must be
        /// published without waiting for either command to end.
        #[test]
        fn completion_between_the_flush_check_and_wait_cannot_lose_a_wakeup() {
            struct Shared(Arc<DiskStore>);
            impl CacheStore for Shared {
                fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
                    self.0.get(kind, key)
                }
                fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
                    self.0.put(kind, key, bytes);
                }
                fn put_many(&self, entries: &[(EntryKind, Hash128, Arc<[u8]>)]) {
                    self.0.put_many(entries);
                }
                fn touch(&self, kind: EntryKind, key: &Hash128) {
                    self.0.touch(kind, key);
                }
                fn wanted(&self, kind: EntryKind, key: &Hash128) -> bool {
                    self.0.wanted(kind, key)
                }
                fn flush_requested(&self) -> bool {
                    self.0.flush_requested()
                }
            }
            let mut disks = Vec::new();
            let root = scratch("claim-lost-wakeup");
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let mut resume = Vec::new();
            let mut stores = Vec::new();
            for _ in 0..2 {
                let (tx, rx) = std::sync::mpsc::channel();
                resume.push(tx);
                let rx = Mutex::new(rx);
                let ready = ready_tx.clone();
                let mut disk = DiskStore::new(root.clone()).with_claims();
                disk.packed.on_pause = Some(Arc::new(move |at| {
                    if at == "claim-before-wait" {
                        ready.send(()).unwrap();
                        rx.lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(5))
                            .unwrap();
                    }
                }));
                drop(disk.packed.join());
                let disk = Arc::new(disk);
                disks.push(Arc::clone(&disk));
                stores.push(Arc::new(crate::DeferredStore::new(Shared(disk))));
            }
            for (i, store) in stores.iter().enumerate() {
                assert!(
                    store
                        .get(EntryKind::Check, &Hash128(i as u128 + 1))
                        .is_none()
                );
                assert!(!disks[i].packed.flush_requested());
                assert!(!disks[i].packed.waited());
            }
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let mut workers = Vec::new();
            for (i, store) in stores.iter().enumerate() {
                let store = Arc::clone(store);
                let done = done_tx.clone();
                // cost: two test workers, one blocked read each.
                workers.push(std::thread::spawn(move || {
                    done.send(store.get(EntryKind::Check, &Hash128(2 - i as u128)))
                        .unwrap();
                }));
            }
            for _ in 0..2 {
                ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            for (i, store) in stores.iter().enumerate() {
                store.put(EntryKind::Check, &Hash128(i as u128 + 1), b"complete");
            }
            // Both workers announced their wait before they paused, so each
            // put saw a waiter and published at once, letting its claim go:
            // no claim is left for a resumed worker to block on. A lost
            // wakeup fails here, before any worker blocks, with no clock.
            for (i, disk) in disks.iter().enumerate() {
                let key = Hash128(i as u128 + 1);
                assert!(
                    !disk.packed.held(EntryKind::Check, &key),
                    "entry {} still claimed after its put",
                    i + 1
                );
            }
            for tx in resume {
                tx.send(()).unwrap();
            }
            let first = done_rx.recv();
            let second = done_rx.recv();
            for disk in &disks {
                disk.packed.release_all();
            }
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(first.unwrap().as_deref(), Some(b"complete".as_slice()));
            assert_eq!(second.unwrap().as_deref(), Some(b"complete".as_slice()));
        }

        /// Publishing an unrelated completion must not consume the only
        /// notification for a waiter on an entry still being computed.
        #[test]
        fn a_waiter_keeps_publication_active_until_its_entry_is_complete() {
            let root = scratch("claim-wakeup-consumed");
            let mut holder = Store::new(&root);
            holder.claiming = true;
            let mut reader = Store::new(&root);
            reader.claiming = true;
            drop(reader.join());
            for key in 1..=2 {
                assert!(
                    holder
                        .get_or_claim(EntryKind::Check, &Hash128(key))
                        .is_none()
                );
            }
            assert!(holder.flush_requested());
            assert!(!holder.waited());
            let wanted = std::thread::scope(|scope| {
                // cost: one test reader waiting on one real claim lock.
                let worker = scope.spawn(|| reader.get_or_claim(EntryKind::Check, &Hash128(1)));
                wait_for_claim_fixture(|| {
                    std::fs::metadata(holder.root.join("waits")).is_ok_and(|m| m.len() > 0)
                });
                assert!(holder.put_wanted(EntryKind::Check, &Hash128(2)));
                holder.publish(&[item(2, b"unrelated")]).unwrap();
                holder.release(std::iter::once((EntryKind::Check as u16, 2)));
                let wanted = holder.put_wanted(EntryKind::Check, &Hash128(1));
                if wanted {
                    holder.publish(&[item(1, b"waited")]).unwrap();
                }
                // Release even on failure, so the scoped worker cannot hang.
                holder.release_all();
                let found = worker.join().unwrap();
                if wanted {
                    assert_eq!(found.as_deref(), Some(b"waited".as_slice()));
                }
                wanted
            });
            assert!(
                wanted,
                "an unrelated publication consumed the pending wakeup"
            );
        }

        #[test]
        fn historical_waits_do_not_make_a_new_run_publish_eagerly() {
            let root = scratch("claim-old-waits");
            let peer = Store::new(&root);
            drop(peer.join());
            std::fs::write(peer.root.join("waits"), b"old waits").unwrap();
            let mut store = Store::new(&root);
            store.claiming = true;
            assert!(store.get_or_claim(EntryKind::Check, &Hash128(1)).is_none());
            assert!(store.flush_requested());
            assert!(!store.put_wanted(EntryKind::Check, &Hash128(1)));
        }

        /// A failing computation releases its per-key lock while its
        /// process remains alive; another process computes and warms a
        /// different key before the failed command ends (#1981).
        #[test]
        fn an_abandoned_parse_releases_another_process_and_its_warm_check() {
            for round in 0..8 {
                let root = scratch(&format!("claim-abandoned-parse-{round}"));
                let waiting = DiskStore::new(root.clone()).with_claims();
                drop(waiting.packed.join());
                // cost: one subprocess using this same test binary.
                // cost: one child per round, eight fixed rounds in this test.
                let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "disk::packed::tests::abandoned_parse_holder_fixture",
                        "--ignored",
                        "--skip",
                    ])
                    .arg(format!("cache-fixture:{}", root.display()))
                    .stdout(std::fs::File::create(root.join("child.out")).unwrap())
                    .stderr(std::fs::File::create(root.join("child.err")).unwrap())
                    // cost: one child per round, eight rounds.
                    .spawn()
                    .expect("spawn a test child");
                wait_for_claim_fixture(|| root.join("claimed").exists());
                let (tx, rx) = std::sync::mpsc::channel();
                // cost: one test thread waits on the subprocess's real file lock.
                let waiter = std::thread::spawn(move || {
                    cost::take();
                    assert!(waiting.get(EntryKind::Parse, &Hash128(9)).is_none());
                    waiting.abandon(EntryKind::Parse, &Hash128(9));
                    waiting.put(EntryKind::Check, &Hash128(10), b"warm");
                    assert_eq!(
                        waiting.get(EntryKind::Check, &Hash128(10)).as_deref(),
                        Some(b"warm".as_slice())
                    );
                    tx.send(cost::take().claim_waits).unwrap();
                });
                wait_for_claim_fixture(|| {
                    std::fs::metadata(root.join(NAMESPACE).join("waits")).is_ok_and(|m| m.len() > 0)
                });
                std::fs::write(root.join("abandon"), []).unwrap();
                let result = rx.recv_timeout(Duration::from_secs(10));
                if result.is_err() {
                    let _ = child.kill();
                }
                // Ending the child on failure releases its lock before joining.
                if result.is_err() {
                    let _ = child.wait();
                }
                waiter.join().unwrap();
                assert_eq!(result.expect("waiter after failed parse"), 1);
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "claim released before holder exit"
                );
                std::fs::write(root.join("finish"), []).unwrap();
                wait_for_claim_fixture(|| child.try_wait().unwrap().is_some());
                assert!(
                    child.wait().unwrap().success(),
                    "{}",
                    std::fs::read_to_string(root.join("child.err")).unwrap()
                );
            }
        }

        /// Bounded fixture coordination; a regression fails rather than
        /// leaving an ignored test process waiting indefinitely.
        fn wait_for_claim_fixture(mut ready: impl FnMut() -> bool) {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while !ready() {
                assert!(std::time::Instant::now() < end, "claim fixture deadline");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        #[test]
        #[ignore = "subprocess fixture for an_abandoned_parse_releases_another_process_and_its_warm_check"]
        fn abandoned_parse_holder_fixture() {
            let root = std::env::args()
                .find_map(|a| a.strip_prefix("cache-fixture:").map(PathBuf::from))
                .unwrap();
            let mut store = Store::new(&root);
            store.claiming = true;
            assert!(store.get_or_claim(EntryKind::Parse, &Hash128(9)).is_none());
            assert!(store.held(EntryKind::Parse, &Hash128(9)));
            std::fs::write(root.join("claimed"), []).unwrap();
            wait_for_claim_fixture(|| root.join("abandon").exists());
            store.abandon(EntryKind::Parse, &Hash128(9));
            assert!(!store.held(EntryKind::Parse, &Hash128(9)));
            wait_for_claim_fixture(|| root.join("finish").exists());
            assert_eq!(
                store
                    .get_or_claim(EntryKind::Check, &Hash128(10))
                    .as_deref(),
                Some(b"warm".as_slice())
            );
        }

        #[test]
        fn abandon_keeps_completed_entries_claimed_until_deferred_publication() {
            let root = scratch("claim-abandon-done");
            let peer = Store::new(&root);
            drop(peer.join());
            let store = crate::DeferredStore::new(DiskStore::new(root).with_claims());
            assert!(store.get(EntryKind::Parse, &Hash128(9)).is_none());
            store.put(EntryKind::Parse, &Hash128(9), b"parsed");
            assert!(store.claims(EntryKind::Parse, &Hash128(9)));
            store.abandon(EntryKind::Parse, &Hash128(9));
            assert!(
                store.claims(EntryKind::Parse, &Hash128(9)),
                "the put is not published yet"
            );
            store.publish();
            assert!(!store.claims(EntryKind::Parse, &Hash128(9)));
        }

        /// A contested miss whose store holds computed, unpublished claims
        /// asks its own caller to publish and read again before it waits
        /// (#2053). Another thread's put cannot take that request: before,
        /// it did, the asking caller saw no request, took its miss as its
        /// own and computed the entry beside the run holding its claim.
        #[test]
        fn a_flush_asked_before_a_wait_reaches_the_thread_that_asked() {
            let root = scratch("claim-flush-thread");
            let (mut holder, mut store) = (Store::new(&root), Store::new(&root));
            holder.claiming = true;
            store.claiming = true;
            drop((holder.join(), store.join()));
            assert!(holder.get_or_claim(EntryKind::Check, &Hash128(1)).is_none());
            assert!(store.get_or_claim(EntryKind::Check, &Hash128(2)).is_none());
            let _ = store.put_wanted(EntryKind::Check, &Hash128(2));
            let _ = store.flush_requested();
            let (missed, asked) = (std::sync::Barrier::new(2), std::sync::Barrier::new(2));
            std::thread::scope(|scope| {
                // cost: one test thread, one contested miss.
                let reader = scope.spawn(|| {
                    let got = store.get_or_claim(EntryKind::Check, &Hash128(1));
                    missed.wait();
                    asked.wait();
                    (got.is_none(), store.flush_requested())
                });
                missed.wait();
                // Another worker of the same run puts an entry; it is
                // published now, as a run waits (the `waits` file grew).
                let published = store.put_wanted(EntryKind::Check, &Hash128(3));
                asked.wait();
                assert!(published);
                assert_eq!(reader.join().unwrap(), (true, true));
            });
            assert!(!store.flush_requested(), "a request is taken once");
            assert!(store.held(EntryKind::Check, &Hash128(2)));
            assert!(!store.held(EntryKind::Check, &Hash128(1)));
        }

        /// A deferred store's second read of a contested miss, made after
        /// it publishes, can hit an entry another run published in between.
        /// No put follows that hit, so the first read's claim ends there
        /// (#2037). Before, the finished task kept the claim, and the next
        /// wait on its thread held it: a debug `hd check` stopped at
        /// "waiting for a claim while holding ...".
        #[test]
        fn a_miss_that_hits_after_its_flush_ends_its_claim() {
            /// The disk store, with the peer publishing the key at the
            /// moment the deferred store asks whether to flush.
            struct PeerPublishesAtFlush {
                disk: DiskStore,
                peer: Store,
            }
            impl crate::CacheStore for PeerPublishesAtFlush {
                fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
                    self.disk.get(kind, key)
                }
                fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
                    self.disk.get_claimed(kind, key)
                }
                fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
                    self.disk.put(kind, key, bytes);
                }
                fn touch(&self, kind: EntryKind, key: &Hash128) {
                    self.disk.touch(kind, key);
                }
                fn flush_requested(&self) -> bool {
                    let asked = self.disk.flush_requested();
                    if asked {
                        self.peer.publish(&[item(1, b"peer")]).unwrap();
                    }
                    asked
                }
                fn abandon(&self, kind: EntryKind, key: &Hash128) {
                    self.disk.abandon(kind, key);
                }
                fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
                    self.disk.claims(kind, key)
                }
            }
            // Both reads that claim a miss: `get` and `get_claimed`.
            for claimed in [false, true] {
                let root = scratch(&format!("claim-hit-after-flush-{claimed}"));
                let peer = Store::new(&root);
                drop(peer.join());
                let store = crate::DeferredStore::new(PeerPublishesAtFlush {
                    disk: DiskStore::new(root).with_claims(),
                    peer,
                });
                // An entry waits for publication, so the flush publishes
                // and reads the index again. The first read finds the
                // peer, asks for that flush and claims the miss; the
                // second read hits the entry the peer published meanwhile.
                store.put(EntryKind::Check, &Hash128(2), b"own");
                let read = if claimed {
                    store.get_claimed(EntryKind::Check, &Hash128(1))
                } else {
                    store.get(EntryKind::Check, &Hash128(1))
                };
                assert_eq!(read.as_deref(), Some(b"peer".as_slice()));
                assert!(!store.claims(EntryKind::Check, &Hash128(1)));
            }
        }

        /// A holder killed before it publishes releases the run waiting for
        /// it: the system drops its lock, and the waiter computes.
        #[test]
        fn a_killed_holder_releases_its_waiter() {
            let root = scratch("claim-killed");
            let marker = root.join("claimed");
            // The waiter joins the runs first, so the holder is not alone.
            let waiting = DiskStore::new(root.clone()).with_claims();
            drop(waiting.packed.join());
            // cost: one test subprocess.
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "disk::packed::tests::claim_holder_fixture",
                    "--ignored",
                    "--skip",
                ])
                .arg(format!("cache-fixture:{}", root.display()))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            // cost: the same one subprocess.
            let mut child = command.spawn().expect("spawn a test child");
            let mut polls = 0;
            while !marker.exists() && polls < 2000 {
                std::thread::sleep(Duration::from_millis(5));
                polls += 1;
            }
            assert!(marker.exists(), "holder fixture started");
            let (tx, rx) = std::sync::mpsc::channel();
            // cost: one test thread, one miss.
            let waiter = std::thread::spawn(move || {
                cost::take();
                let got = waiting.get(EntryKind::Check, &Hash128(9));
                tx.send((got.is_none(), cost::take().claim_waits)).unwrap();
            });
            std::thread::sleep(Duration::from_millis(100));
            let _ = child.kill();
            child.wait().unwrap();
            let (computes, waits) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            waiter.join().unwrap();
            assert!(computes, "the waiter computes the entry itself");
            assert_eq!(waits, 1);
        }

        #[test]
        #[ignore = "subprocess fixture invoked by a_killed_holder_releases_its_waiter"]
        fn claim_holder_fixture() {
            let root = std::env::args()
                .find_map(|a| a.strip_prefix("cache-fixture:").map(PathBuf::from))
                .unwrap();
            let mut store = Store::new(&root);
            store.claiming = true;
            assert!(store.get_or_claim(EntryKind::Check, &Hash128(9)).is_none());
            assert!(store.held(EntryKind::Check, &Hash128(9)));
            std::fs::write(root.join("claimed"), []).unwrap();
            std::thread::sleep(Duration::from_mins(1));
        }

        /// A store does not wait for its own claim, and a kind written as a
        /// command ends is claimed only when its reader asks (the std
        /// skims, which it computes at once).
        #[test]
        fn a_store_never_waits_for_its_own_claim_and_claims_depfiles_only_when_asked() {
            let root = scratch("claim-own");
            let (mut a, b) = (Store::new(&root), Store::new(&root));
            a.claiming = true;
            drop(b.join());
            cost::take();
            assert!(a.get_or_claim(EntryKind::Check, &Hash128(1)).is_none());
            assert!(a.held(EntryKind::Check, &Hash128(1)));
            assert!(a.get_or_claim(EntryKind::Check, &Hash128(1)).is_none());
            assert!(a.get_or_claim(EntryKind::Depfiles, &Hash128(2)).is_none());
            assert!(!a.held(EntryKind::Depfiles, &Hash128(2)));
            assert!(
                a.get_or_claim_any(EntryKind::Depfiles, &Hash128(2), true)
                    .is_none()
            );
            assert!(a.held(EntryKind::Depfiles, &Hash128(2)));
            assert_eq!(cost::take().claim_waits, 0);
            a.release(std::iter::once((EntryKind::Check as u16, 1)));
            assert!(!a.held(EntryKind::Check, &Hash128(1)));
            // A cache whose claims cannot be made computes without one.
            let claims = root.join(NAMESPACE).join("claims");
            std::fs::remove_dir_all(&claims).unwrap();
            std::fs::write(&claims, b"not a directory").unwrap();
            assert!(a.get_or_claim(EntryKind::Check, &Hash128(3)).is_none());
            assert!(!a.held(EntryKind::Check, &Hash128(3)));
        }

        /// A task the pool runs inside a claim holder's join, on the same
        /// thread, computes a contested miss instead of waiting (#2018):
        /// the run it would wait for may be waiting for the suspended
        /// task's claim. The suspended task keeps its claim.
        #[test]
        fn a_task_nested_in_a_claim_holders_join_computes_instead_of_waiting() {
            let root = scratch("claim-nested");
            let (mut a, mut b) = (Store::new(&root), Store::new(&root));
            a.claiming = true;
            b.claiming = true;
            drop(a.join());
            drop(b.join());
            // Another run computes key 2.
            assert!(b.get_or_claim(EntryKind::Check, &Hash128(2)).is_none());
            assert!(b.held(EntryKind::Check, &Hash128(2)));
            cost::take();
            crate::task(|| {
                assert!(a.get_or_claim(EntryKind::Check, &Hash128(1)).is_none());
                assert!(a.held(EntryKind::Check, &Hash128(1)));
                crate::task(|| {
                    // Before #2018, this waited for `b` while holding key 1.
                    assert!(a.get_or_claim(EntryKind::Check, &Hash128(2)).is_none());
                    assert!(!a.held(EntryKind::Check, &Hash128(2)));
                });
                assert!(a.held(EntryKind::Check, &Hash128(1)));
            });
            let counts = cost::take();
            assert_eq!((counts.claim_waits, counts.claim_nested), (0, 1));
        }

        /// A claim a task left unfinished, at its own depth, is no
        /// suspended task's: a debug build stops before the wait. Only a
        /// build with debug assertions has the check; a release test run
        /// (CI's workspace job) would wait on the claim for ever.
        #[test]
        #[cfg(debug_assertions)]
        #[should_panic(expected = "which are not its ancestors")]
        fn a_claim_left_by_the_waiting_task_stops_a_debug_build() {
            let root = scratch("claim-left");
            let (mut a, mut b) = (Store::new(&root), Store::new(&root));
            a.claiming = true;
            b.claiming = true;
            drop(a.join());
            drop(b.join());
            assert!(b.get_or_claim(EntryKind::Check, &Hash128(2)).is_none());
            crate::task(|| {
                assert!(a.get_or_claim(EntryKind::Check, &Hash128(1)).is_none());
                a.get_or_claim(EntryKind::Check, &Hash128(2))
            });
        }

        #[test]
        fn write_failure_warns_once_without_panicking() {
            static WARNINGS: std::sync::atomic::AtomicUsize =
                std::sync::atomic::AtomicUsize::new(0);
            fn warning(_: &Path, _: &io::Error) {
                WARNINGS.fetch_add(1, Ordering::Relaxed);
            }
            let root = scratch("write-failure");
            std::fs::write(root.join(NAMESPACE), b"not a directory").unwrap();
            let store = DiskStore::new(root).on_write_failure(warning);
            store.put(EntryKind::Check, &Hash128(1), b"value");
            store.put(EntryKind::Check, &Hash128(2), b"value");
            assert_eq!(WARNINGS.load(Ordering::Relaxed), 1);
            assert!(store.get(EntryKind::Check, &Hash128(1)).is_none());
            // A shard of the index that is no directory fails the same way.
            let root = scratch("shard-failure");
            std::fs::create_dir_all(root.join(NAMESPACE).join("index")).unwrap();
            std::fs::write(root.join(NAMESPACE).join("index/0"), b"not a shard").unwrap();
            let store = DiskStore::new(root).on_write_failure(warning);
            store.put(EntryKind::Check, &Hash128(1), b"value");
            assert_eq!(WARNINGS.load(Ordering::Relaxed), 2);
        }

        #[test]
        fn failed_collection_reports_the_data_it_could_not_remove() -> std::io::Result<()> {
            let root = scratch("gc-write-failure");
            let store = DiskStore::new(root.clone()).with_cap(0);
            store.put(EntryKind::Check, &Hash128(1), b"data");
            let lock = Store::new(&root).log_path(0);
            std::fs::remove_file(&lock).unwrap();
            std::fs::create_dir(&lock).unwrap();
            let before = store.packed.bytes();
            assert!(before > 0);
            let collected = store.collect()?;
            assert_eq!(collected.before, before);
            assert_eq!(collected.after, before);
            Ok(())
        }

        #[test]
        fn a_fitting_cache_schedules_aging_only_after_the_grace_period() -> io::Result<()> {
            let root = scratch("age-schedule");
            let store = DiskStore::new(root.clone());
            store.put(EntryKind::Check, &Hash128(1), b"v");
            assert!(!store.aging_due());
            let record = File::create(root.join(super::super::GC))?;
            record.set_modified(SystemTime::now() - Duration::from_hours(8 * 24))?;
            assert!(store.aging_due());
            store.collect()?;
            assert!(!store.aging_due());
            Ok(())
        }

        #[test]
        fn collection_expires_a_toolchain_only_after_its_last_hit() -> std::io::Result<()> {
            use crate::store::encode_entry;
            let store = DiskStore::new(scratch("toolchain-age"));
            let kind = EntryKind::Check;
            let payload = vec![0; 128 * 1024];
            let (gone, old, recent) = (Hash128(1), Hash128(2), Hash128(3));
            for (k, build) in [(gone, 1), (old, 2), (recent, 2)] {
                store.put(
                    kind,
                    &k,
                    &encode_entry(
                        kind,
                        crate::LAYOUT_VERSION,
                        k,
                        Hash128(build),
                        0,
                        &[(0, 0, &payload)],
                    ),
                );
            }
            let stale = unix_now() - RETENTION.as_secs() - 1;
            for k in [gone, old] {
                assert!(store.set_last_use(kind, &k, stale));
            }
            let pack = store
                .index_entries()
                .into_iter()
                .find(|e| e.key == gone)
                .unwrap()
                .pack;
            let sizes = store.collect()?;
            assert!(sizes.after < sizes.before);
            assert!(!pack.exists());
            assert!(store.index_entries().iter().all(|e| e.key != gone));
            assert!(store.get(kind, &gone).is_none());
            for k in [old, recent] {
                assert!(store.get(kind, &k).is_some());
            }
            Ok(())
        }

        #[test]
        fn retiring_toolchains_restores_the_fresh_bucket_count() -> io::Result<()> {
            for n in [35_u32, 140] {
                let store = Store::new(&scratch(&format!("age-buckets-{n}")));
                let kind = EntryKind::Check;
                let rows: Vec<_> = (0..n * 4)
                    .map(|i| {
                        let k = Hash128(u128::from(i).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                        (
                            kind,
                            k,
                            Arc::from(crate::encode_entry(
                                kind,
                                crate::LAYOUT_VERSION,
                                k,
                                Hash128(u128::from(i / n)),
                                0,
                                &[],
                            )),
                        )
                    })
                    .collect();
                store.publish(&rows)?;
                let mut shard = store.open_shard(0)?;
                shard.fold()?;
                for &(_, k, _) in &rows[n as usize..] {
                    let key = (kind as u16, k.0);
                    let loc = shard.get(key)?.unwrap();
                    shard.set(key, Location { used: 1, ..loc });
                }
                shard.commit(0, || Ok(()))?;
                drop(shard);
                store.collect(u64::MAX)?;
                let mut shard = store.open_shard(0)?;
                assert_eq!(shard.txn()?.head.buckets(), u64::from(n) / LOAD);
                assert_eq!(shard.all()?.len(), n as usize);
            }
            Ok(())
        }

        #[test]
        fn replaceable_packs_leave_only_the_latest_frame_and_age_independently() -> io::Result<()> {
            let store = DiskStore::new(scratch("program-age"));
            let kind = EntryKind::Loans;
            let (objects, loans, other) = (Hash128(1), Hash128(2), Hash128(3));
            let frame = |k, byte, flags| {
                (
                    kind,
                    k,
                    Arc::from(crate::encode_entry(
                        kind,
                        crate::LAYOUT_VERSION,
                        k,
                        Hash128(9),
                        flags,
                        &[(0, 0, &[byte; 64])],
                    )),
                )
            };
            let program = crate::store::PROGRAM_PACK;
            store.put_many(&[
                frame(objects, 1, program),
                frame(other, 2, 0),
                frame(loans, 3, program),
            ]);
            for i in 1..=16 {
                let old = store
                    .index_entries()
                    .into_iter()
                    .find(|e| e.key == objects)
                    .unwrap()
                    .pack;
                store.put_many(&[frame(objects, i, program)]);
                assert!(!old.exists());
                assert_eq!(store.packed.walk()?.packs.len(), 3);
                assert_eq!(
                    store.get(kind, &objects),
                    Some(frame(objects, i, program).2)
                );
            }
            let stale = unix_now() - RETENTION.as_secs() - 1;
            for k in [objects, loans] {
                assert!(store.set_last_use(kind, &k, stale));
            }
            store.touch(kind, &loans);
            store.collect()?;
            assert!(store.get(kind, &objects).is_none());
            assert!(store.get(kind, &loans).is_some());
            assert!(store.get(kind, &other).is_some());
            Ok(())
        }

        #[test]
        fn collection_shares_the_cap_with_private_entries() -> std::io::Result<()> {
            let root = scratch("legacy-cap");
            let store = DiskStore::new(root).with_cap(256 * 1000);
            store.put(EntryKind::Clpack, &Hash128(1), &[2; 800]);
            store.put_many(&[item(3, &vec![3; 128 * 1024]), item(4, &vec![4; 128 * 1024])]);
            let result = store.collect()?;
            assert!(result.after <= 256 * 1000);
            assert!(store.get(EntryKind::Clpack, &Hash128(1)).is_some());
            assert!(store.get(EntryKind::Check, &Hash128(4)).is_some());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DiskStore, LockFile, parse_key};
    use crate::store::EntryKind;
    use hd_base::Hash128;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/hd_cache-tests"
        ))
        .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// A child any thread spawns shares each open file from its fork to
    /// its exec, as the copy made here does; a dropped `LockFile` frees
    /// its lock while that copy lives, for each of the four ways to take
    /// it (#2055).
    #[test]
    fn a_dropped_lock_is_free_while_a_copy_of_its_file_lives() {
        let root = scratch("lock-copy");
        let path = root.join("lock");
        let takes: [fn(&LockFile) -> bool; 4] = [
            |f| f.lock().is_ok(),
            |f| f.lock_shared().is_ok(),
            |f| f.try_lock().is_ok(),
            |f| f.try_lock_shared().is_ok(),
        ];
        for take in takes {
            let file = LockFile::from(std::fs::File::create(&path).unwrap());
            assert!(take(&file));
            let copy = file.try_clone().unwrap();
            let probe = LockFile::from(std::fs::File::open(&path).unwrap());
            assert!(probe.try_lock().is_err(), "the lock is held");
            drop(file);
            assert!(probe.try_lock().is_ok(), "the copy keeps no lock");
            drop((probe, copy));
        }
    }

    /// A key in shard `shard`, told apart by `n`.
    fn key(shard: u8, n: u128) -> Hash128 {
        Hash128((u128::from(shard) << 120) | n)
    }

    fn age(store: &DiskStore, kind: EntryKind, k: Hash128, days: u64) {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(store.path(kind, &k))
            .expect("entry");
        let t = SystemTime::now() - Duration::from_secs(days * 86_400);
        f.set_modified(t).expect("mtime");
    }

    fn total(store: &DiskStore) -> u64 {
        (0..=u8::MAX).fold(0_u64, |sum, shard| {
            sum.saturating_add(store.scan(shard).map_or(u64::MAX, |scan| scan.0))
        })
    }

    /// Warm work depends on the keys read, not the private store's size,
    /// whether those entries occupy one shard or every shard.
    #[cfg(unix)]
    #[test]
    fn private_warm_runs_list_nothing_at_ten_times_the_entries() -> std::io::Result<()> {
        use crate::store::CacheStore as _;
        use std::os::unix::fs::MetadataExt as _;
        for spread in [false, true] {
            for n in [1_000_u128, 10_000] {
                let root = scratch(&format!("private-warm-{spread}-{n}"));
                let read_key = key(0, 0);
                let owner;
                {
                    let store = DiskStore::new(root.clone());
                    for i in 0..n {
                        let shard = if spread { i.to_le_bytes()[0] } else { 0 };
                        store.put_private(EntryKind::Clpack, &key(shard, i), b"native code");
                    }
                    owner = std::fs::metadata(store.path(EntryKind::Clpack, &read_key))?.uid();
                    store.put(EntryKind::Check, &key(0, 99), b"packed data");
                    assert!(store.collect().is_ok());
                }
                for packed in [false, true] {
                    super::cost::take();
                    {
                        let store = DiskStore::new(root.clone());
                        if packed {
                            assert!(store.get(EntryKind::Check, &key(0, 99)).is_some());
                        } else {
                            assert!(
                                store
                                    .get_private(EntryKind::Clpack, &read_key, owner)
                                    .is_some()
                            );
                        }
                    }
                    let counts = super::cost::take();
                    assert_eq!(
                        (counts.dirs_listed, counts.entries_listed),
                        (0, 0),
                        "entries={n}, spread={spread}, packed={packed}: {counts:?}"
                    );
                }
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    fn replacement_and_lost_publication_keep_the_committed_entry() -> std::io::Result<()> {
        let root = scratch("replacement");
        let store = DiskStore::new(root.clone());
        assert!(store.collect().is_ok());
        let k = key(5, 1);
        for size in [100, 300, 40, 40] {
            store.put_loose(EntryKind::Clpack, &k, &vec![0; size]);
            assert_eq!(
                std::fs::metadata(store.path(EntryKind::Clpack, &k))?.len(),
                size as u64
            );
        }
        // An open temporary can disappear while its bytes are written.
        // The existing destination makes this a lost publication race.
        store.publish(EntryKind::Clpack, &k, &[0; 800], |tmp| {
            let file = std::fs::File::create(tmp)?;
            std::fs::remove_file(tmp)?;
            Ok(file)
        });
        assert_eq!(
            std::fs::metadata(store.path(EntryKind::Clpack, &k))?.len(),
            40
        );
        drop(store);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn private_publication_lands_through_a_selected_root_alias() -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt as _;
        let base = scratch("selected-root-alias");
        let root = base.join("objects");
        let alias = base.join("alias");
        std::fs::create_dir(&root)?;
        std::os::unix::fs::symlink(&root, &alias)?;
        let store = DiskStore::new(alias);
        store.collect()?;
        let k = key(5, 1);
        store.put_private(EntryKind::Clpack, &k, b"native code");
        assert!(
            !store
                .write_failed
                .load(std::sync::atomic::Ordering::Relaxed)
        );
        assert_eq!(
            std::fs::metadata(root.join(format!("clpack/05/{:032x}", k.0)))?.len(),
            11
        );
        let owner = std::fs::metadata(store.path(EntryKind::Clpack, &k))?.uid();
        assert_eq!(
            store.get_private(EntryKind::Clpack, &k, owner).as_deref(),
            Some(&b"native code"[..])
        );
        super::cost::take();
        drop(store);
        let counts = super::cost::take();
        assert_eq!((counts.dirs_listed, counts.entries_listed), (0, 0));
        std::fs::remove_dir_all(base)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn incomplete_loose_inventory_cannot_grant_packed_storage_a_fresh_cap() -> std::io::Result<()> {
        use crate::store::CacheStore as _;
        use std::os::unix::fs::PermissionsExt as _;
        let root = scratch("incomplete-inventory");
        let store = DiskStore::new(root.clone()).with_cap(0);
        store.put(EntryKind::Check, &key(0, 1), b"retained packed entry");
        store.put_loose(EntryKind::Clpack, &key(0, 2), b"retained private entry");
        let shard = root.join("clpack/00");
        std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o000))?;
        // A superuser lists the shard anyway: then there is nothing to test.
        // cost: one listing of one test shard.
        if std::fs::read_dir(&shard).is_err() {
            assert!(store.collect().is_err());
            assert!(store.get(EntryKind::Check, &key(0, 1)).is_some());
        }
        std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o700))?;
        assert!(store.path(EntryKind::Clpack, &key(0, 2)).is_file());
        drop(store);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_hit_marks_use_so_the_entry_survives_eviction() -> std::io::Result<()> {
        let root = scratch("lru");
        let store = DiskStore::new(root.clone()).with_cap(256 * 1000);
        let (a, b, c) = (key(7, 1), key(7, 2), key(7, 3));
        for (k, days) in [(a, 3), (b, 2), (c, 1)] {
            store.put_loose(EntryKind::Clpack, &k, &[0; 400]);
            age(&store, EntryKind::Clpack, k, days);
        }
        // `a` is the oldest, but a hit makes it the newest.
        assert!(store.get_loose(EntryKind::Clpack, &a).is_some());
        let got = store.collect()?;
        assert_eq!((got.before, got.after), (1200, 800));
        assert!(store.path(EntryKind::Clpack, &a).exists());
        assert!(!store.path(EntryKind::Clpack, &b).exists());
        assert!(store.path(EntryKind::Clpack, &c).exists());
        drop(store);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn a_recent_entry_keeps_its_mtime_on_a_hit() {
        let root = scratch("mark");
        let store = DiskStore::new(root.clone());
        let k = key(1, 1);
        store.put_loose(EntryKind::Clpack, &k, b"x");
        let path = store.path(EntryKind::Clpack, &k);
        let set = SystemTime::now() - Duration::from_mins(1);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("entry")
            .set_modified(set)
            .expect("mtime");
        store.touch_loose(EntryKind::Clpack, &k);
        assert!(store.get_loose(EntryKind::Clpack, &k).is_some());
        let now = std::fs::metadata(&path).and_then(|m| m.modified());
        assert_eq!(now.expect("mtime"), set);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_vanished_entry_is_a_miss_and_touch_never_recreates_it() {
        let root = scratch("vanish");
        let store = DiskStore::new(root.clone());
        let k = key(2, 9);
        store.put_loose(EntryKind::Clpack, &k, b"bytes");
        std::fs::remove_file(store.path(EntryKind::Clpack, &k)).expect("remove");
        assert!(store.get_loose(EntryKind::Clpack, &k).is_none());
        store.touch_loose(EntryKind::Clpack, &k);
        assert!(!store.path(EntryKind::Clpack, &k).exists());
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn eviction_deletes_only_entry_files_of_the_obj_tree() -> std::io::Result<()> {
        let base = scratch("scope");
        let root = base.join("obj");
        let pkg = base.join("pkg/github.com/acme/json@1.0.0");
        std::fs::create_dir_all(&pkg).expect("pkg");
        std::fs::write(pkg.join("hd.toml"), "[package]\nname = \"json\"\n").expect("manifest");
        let store = DiskStore::new(root.clone()).with_cap(0);
        let k = key(3, 1);
        store.put_loose(EntryKind::Clpack, &k, &[1; 64]);
        let shard = root.join("clpack/03");
        // A temporary file, a foreign name, and a key of another shard stay.
        for name in [
            "00000000000000000000000000000001.tmp42",
            "notes.txt",
            "04000000000000000000000000000001",
        ] {
            std::fs::write(shard.join(name), b"keep").expect("file");
        }
        std::fs::write(root.join("README"), b"keep").expect("file");
        #[cfg(unix)]
        {
            // A symbolic link named like a key is no entry, nor is its target.
            let target = base.join("target-file");
            std::fs::write(&target, b"keep").expect("target");
            let link = shard.join(format!("{:032x}", key(3, 2).0));
            std::os::unix::fs::symlink(&target, link).expect("link");
            std::os::unix::fs::symlink(&pkg, root.join("check")).expect("dir link");
        }
        let got = store.collect()?;
        assert_eq!((got.before, got.after), (64, 0));
        assert!(!store.path(EntryKind::Clpack, &k).exists());
        assert_eq!(
            std::fs::read_dir(&shard).expect("shard").count(),
            if cfg!(unix) { 4 } else { 3 }
        );
        assert!(pkg.join("hd.toml").exists());
        assert!(root.join("README").exists());
        assert!(base.join("target-file").exists() || cfg!(not(unix)));
        drop(store);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn a_store_that_wrote_loose_entries_asks_for_a_collection() {
        let root = scratch("auto");
        // A cap of 256 bytes is a budget of one byte per shard.
        let store = DiskStore::new(root.clone()).with_cap(256);
        for n in 0..8 {
            store.put_loose(EntryKind::Clpack, &key(n * 30, 1), &[0; 100]);
        }
        assert_eq!(total(&store), 800);
        drop(store);
        // No collection covered the cache, so the drop collected.
        assert_eq!(total(&DiskStore::new(root.clone())), 0);
        // Within the interval, writes may pass a shard's budget of 1000
        // bytes; the next collection cleans it to 90%, oldest first, ties
        // by key.
        let cap = 256 * 1000;
        for n in 1..=2 {
            let store = DiskStore::new(root.clone()).with_cap(cap);
            store.put_loose(EntryKind::Clpack, &key(9, n), &[0; 600]);
        }
        let store = DiskStore::new(root.clone()).with_cap(cap);
        assert_eq!(total(&store), 1200);
        assert_eq!(store.collect().map(|c| c.after).ok(), Some(600));
        assert!(!store.path(EntryKind::Clpack, &key(9, 1)).exists());
        assert!(store.path(EntryKind::Clpack, &key(9, 2)).exists());
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn readers_racing_eviction_see_whole_entries_or_misses() {
        let root = scratch("race");
        let store = DiskStore::new(root.clone()).with_cap(0);
        let keys: Vec<Hash128> = (0..64).map(|n| key(n, u128::from(n) + 1)).collect();
        let body: Vec<u8> = (0..=255).cycle().take(16 * 1024).collect();
        std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..10 {
                    for k in &keys {
                        store.put_loose(EntryKind::Clpack, k, &body);
                    }
                    assert!(store.collect().is_ok());
                }
            });
            s.spawn(|| {
                for _ in 0..200 {
                    for k in &keys {
                        if let Some(got) = store.get_loose(EntryKind::Clpack, k) {
                            assert_eq!(&got[..], &body[..]);
                        }
                    }
                }
            });
        });
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn only_thirty_two_lowercase_hex_digits_name_a_key() {
        assert_eq!(parse_key(&format!("{:032x}", 255)), Some(Hash128(255)));
        assert!(parse_key("0000000000000000000000000000000G").is_none());
        assert!(parse_key("000000000000000000000000000000AB").is_none());
        assert!(parse_key("00ab").is_none());
        assert!(parse_key("00000000000000000000000000000001.tmp7").is_none());
    }

    #[test]
    fn threads_writing_one_key_publish_whole_entries() {
        let root = scratch("same-key");
        let store = DiskStore::new(root.clone());
        assert!(store.collect().is_ok());
        let k = key(4, 1);
        let body: Vec<u8> = (0..64 * 1024_u32)
            .map(|i| u8::try_from(i % 251).expect("byte"))
            .collect();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..50 {
                        store.put_loose(EntryKind::Clpack, &k, &body);
                    }
                });
            }
        });
        assert_eq!(
            store.get_loose(EntryKind::Clpack, &k).as_deref(),
            Some(&body[..])
        );
        let dir = store.path(EntryKind::Clpack, &k);
        let left = std::fs::read_dir(dir.parent().expect("shard"))
            .expect("shard")
            .count();
        assert_eq!(left, 1, "no temporary file is left behind");
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_private_entry_is_read_only_when_its_owner_alone_can_use_it() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let root = scratch("private");
        let store = DiskStore::new(root.clone());
        let k = key(9, 1);
        store.put_private(EntryKind::Clpack, &k, b"code");
        let path = store.path(EntryKind::Clpack, &k);
        let meta = std::fs::metadata(&path).expect("entry");
        assert_eq!(meta.mode() & 0o777, 0o600);
        let me = meta.uid();
        assert_eq!(
            store.get_private(EntryKind::Clpack, &k, me).as_deref(),
            Some(&b"code"[..])
        );
        // Another owner, or a looser mode, is a miss.
        assert!(
            store
                .get_private(EntryKind::Clpack, &k, me.wrapping_add(1))
                .is_none()
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        assert!(store.get_private(EntryKind::Clpack, &k, me).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        // A second link to the file is a miss.
        let other = root.join("other");
        std::fs::hard_link(&path, &other).expect("link");
        assert!(store.get_private(EntryKind::Clpack, &k, me).is_none());
        std::fs::remove_file(&other).expect("unlink");
        assert!(store.get_private(EntryKind::Clpack, &k, me).is_some());
        // A symbolic link at the entry's path is a miss, even to an entry
        // the reader owns.
        let k2 = key(9, 2);
        store.put_private(EntryKind::Clpack, &k2, b"other code");
        std::fs::remove_file(&path).expect("remove");
        std::os::unix::fs::symlink(store.path(EntryKind::Clpack, &k2), &path).expect("symlink");
        assert!(store.get_private(EntryKind::Clpack, &k, me).is_none());
        // An ordinary entry, made with the default mode, is a miss too.
        let k3 = key(9, 3);
        store.put_loose(EntryKind::Clpack, &k3, b"code");
        let loose = std::fs::metadata(store.path(EntryKind::Clpack, &k3)).expect("entry");
        if loose.mode() & 0o777 != 0o600 {
            assert!(store.get_private(EntryKind::Clpack, &k3, me).is_none());
        }
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }
}
