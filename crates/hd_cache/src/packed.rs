//! One command's use of the compile cache, as the driver's store of entries.
//! The `cache` stage decides everything about it (`selfhost/src/cache/jobs.hd`,
//! `crates/hd_cache/DESIGN.md` §5.4): where an entry lies, who computes one
//! that several commands miss, and when it is published. This side does the
//! file calls that the stage asks for ([`machine`]), holds entries waiting for
//! publication, and reads pack bytes concurrently through [`packs`].
//!
//! One writer stage instance behind a mutex handles puts, claims, publishing
//! and collection. A pool of idle read-only stage instances (`readers`, as the
//! driver pools optimizer instances) answers index lookups and unclaimed misses
//! concurrently across worker threads without contending on the writer, while
//! [`places`] answers run-record hits without any stage call.
//!
//! A command's entries wait in memory, so that it prints its diagnostics
//! before any reaches the disk, and a killed run loses only those. One that
//! puts more than [`WAITING_BYTES`] publishes each time that many wait, and
//! holds them no longer.
//!
//! The module of a program is in parts ([`crate::parts`]), which the entries
//! that hold it share, and so do the program and its edit.
//!
//! cost: a hit where the last run had it is an O(log(rows)) search of its
//! record and one pooled pack read. Any other hit, or an unclaimed miss, is
//! one job of an idle reader stage (and one pack read on a hit). Only claimed
//! misses, writes and settlement take the single writer stage; a job that waits
//! for another command holds up nobody ([`Store::job`]).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{
    Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
use std::time::Duration;

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap};

use crate::parts::{self, Whole};
use crate::{CacheStore, EntryKind};

mod machine;
mod packs;
mod places;
#[cfg(test)]
mod tests;

use machine::Machine;
use packs::{PackPool, PackRead};
use places::Places;

/// How many bytes of entries wait in memory before they are published. Only a
/// cold run of a large program makes more, whose peak they are part of: a
/// check of the compiler's own sources puts 106 MB. `RocksDB`'s write buffer
/// has a bound for the same reason.
const WAITING_BYTES: usize = 16 << 20;

/// How many uses are told to the stage together.
const USES: usize = 1024;

/// Upper bound on vanished-pack retries in one lookup.
const MAX_RETRIES: usize = 16;

/// How many index lookups justify starting one additional read-only `cache`
/// stage instance (`1 + lookups / LOOKUPS_PER_READER` total instances,
/// counting the writer as the first). Keeps small incremental edits (a handful
/// of misses) from paying stage-startup cost for extra reader instances while
/// scaling up to all worker threads on large builds.
const LOOKUPS_PER_READER: usize = 1024;

/// The jobs of the stage, by number.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Job {
    Wake,
    Start,
    Get,
    Put,
    Publish,
    Abandon,
    Use,
    Held,
    Discard,
    Finish,
    Due,
    Places = 11,
    Saw = 12,
    Reader = 13,
    Lookup = 14,
}

type Entry = (EntryKind, Hash128);

/// A running `cache` stage (`selfhost/src/bin/cache_stage.hd`): it takes a job
/// and what serves the job's questions, and gives the job's answer, or why the
/// stage failed. The host makes one of its stage's runner.
pub type Running =
    Box<dyn FnMut(Vec<u8>, &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Result<Vec<u8>, String> + Send>;

/// Starts one.
pub type Start = fn() -> Result<Running, String>;

/// How a command uses the cache.
pub struct Settings {
    pub root: PathBuf,
    /// Its size cap, as the user wrote it, or nothing.
    pub cap: String,
    /// The name of the command's run record.
    pub record: Option<Hash128>,
    /// The path of this program, and its build, whose entries replace those
    /// of the builds before.
    pub maker: Option<(String, Hash128)>,
    /// How many packs may be open at once.
    pub files: usize,
    /// Starts the stage.
    pub start: Start,
    /// Whether what the command read holds, so that its entries are true.
    pub valid: fn() -> bool,
    /// Told once why nothing is written from now on.
    pub warn: fn(&Path, &str),
    /// Collects the cache elsewhere.
    pub collect: fn(&Path),
}

struct Pending {
    /// The list of its parts, for an entry that is in parts.
    bytes: Arc<[u8]>,
    /// Whether the stage was told of these bytes and is still to publish
    /// them. Before that a publication may be of older bytes, or of none.
    waits: bool,
}

#[derive(Default)]
struct Waiting {
    entries: HashMap<Entry, Pending>,
    /// The bytes put since the last publication began.
    bytes: usize,
}

struct Instance {
    stage: Running,
    machine: Machine,
}

/// The writer stage and what it works on.
struct Stage {
    /// None once it failed.
    running: Option<Instance>,
    failed: Option<String>,
}

/// One read-only `cache` stage instance used for concurrent index lookups.
struct ReaderStage {
    running: Instance,
    /// The `Store::generation` this instance's cached shard views reflect.
    generation: u64,
}

/// The cache of a command, which its drop publishes and settles.
pub struct Store {
    settings: Settings,
    /// Single writer stage. The lock order is `stage`, then `waiting`.
    stage: Mutex<Option<Stage>>,
    /// Idle read-only stage instances, at most `lookups / LOOKUPS_PER_READER`
    /// and at most one per concurrent reader thread.
    readers: Mutex<Vec<ReaderStage>>,
    /// Index lookups (misses of `waiting` and `places`) seen by this store.
    lookups: AtomicUsize,
    /// Number of live reader stage instances started so far.
    readers_started: AtomicUsize,
    /// Bumped after each [`Store::publish`] before draining `waiting`, so
    /// readers with an older generation drop their cached shard views.
    generation: AtomicU64,
    waiting: Arc<RwLock<Waiting>>,
    /// Number of uncommitted entries currently in `waiting`; 0 skips the lock.
    waiting_count: AtomicUsize,
    /// Where the last run's entries lie, from the first read on.
    places: OnceLock<Places>,
    /// 16-shard concurrent pool of open pack files.
    packs: PackPool,
    used: Mutex<Vec<Entry>>,
    /// The parts that this command read or put, and those that it found gone.
    /// The place of a part in the record may be of bytes that the index names
    /// no more, and that a merge then left out.
    parts: Mutex<HashMap<Hash128, bool>>,
    /// The toolchains of the entries put.
    made: Mutex<Vec<Hash128>>,
    /// Those that a run read and wrote under. A build of the compiler that
    /// changes one stage writes nothing under the keys of those before it,
    /// whose entries another build made.
    runs: Mutex<Vec<Hash128>>,
    /// Whether the stage was told that what the command read was wrong.
    discarded: AtomicBool,
    /// Whether an entry failed to reach the disk.
    broken: AtomicBool,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_locked<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_locked<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

fn put_key(out: &mut Writer, (kind, key): Entry) {
    out.u32((kind as u16).into());
    out.hash(key);
}

fn about(entry: Entry) -> Writer {
    let mut out = Writer::default();
    put_key(&mut out, entry);
    out
}

/// This thread, as the stage tells the claims of one from another's.
fn thread() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    thread_local! {
        static THREAD: u64 = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    THREAD.with(|n| *n)
}

impl Instance {
    fn send(&mut self, job: Job, about: &[u8]) -> Result<Vec<u8>, String> {
        let mut told = Vec::with_capacity(about.len() + 1);
        told.push(job as u8);
        told.extend_from_slice(about);
        let machine = &mut self.machine;
        (self.stage)(told, &mut |question| machine.answer(question))
    }
}

impl Stage {
    fn start(settings: &Settings, waiting: &Arc<RwLock<Waiting>>) -> Stage {
        match (settings.start)() {
            Ok(stage) => Stage {
                running: Some(Instance {
                    stage,
                    machine: Machine::new(Arc::clone(waiting)),
                }),
                failed: None,
            },
            Err(why) => Stage {
                running: None,
                failed: Some(why),
            },
        }
    }

    /// Sends one job. None once the stage failed.
    fn send(&mut self, job: Job, about: &[u8]) -> Option<Vec<u8>> {
        let running = self.running.as_mut()?;
        match running.send(job, about) {
            Ok(answer) => Some(answer),
            Err(why) => self.fail(why),
        }
    }

    fn fail(&mut self, why: String) -> Option<Vec<u8>> {
        self.running = None;
        self.failed = Some(why);
        None
    }
}

impl ReaderStage {
    fn start(settings: &Settings, generation: u64) -> Option<ReaderStage> {
        let stage = (settings.start)().ok()?;
        let mut running = Instance {
            stage,
            machine: Machine::new(Arc::default()),
        };
        let mut out = Writer::default();
        out.str(&settings.root.to_string_lossy());
        out.u32(u32::try_from(settings.files).unwrap_or(u32::MAX));
        let answer = running.send(Job::Reader, &out.bytes).ok()?;
        // Done with no failure message.
        if answer.get(..2) != Some(&[1, 0]) {
            return None;
        }
        Some(ReaderStage {
            running,
            generation,
        })
    }
}

enum Lookup {
    Hit(Arc<[u8]>),
    UnclaimedMiss,
    ClaimedMiss,
}

impl Store {
    #[must_use]
    pub fn new(settings: Settings) -> Store {
        let packs = PackPool::new(&settings.root, settings.files);
        Store {
            settings,
            stage: Mutex::new(None),
            readers: Mutex::default(),
            lookups: AtomicUsize::new(0),
            readers_started: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
            waiting: Arc::default(),
            waiting_count: AtomicUsize::new(0),
            places: OnceLock::new(),
            packs,
            used: Mutex::default(),
            parts: Mutex::default(),
            made: Mutex::default(),
            runs: Mutex::default(),
            discarded: AtomicBool::new(false),
            broken: AtomicBool::new(false),
        }
    }

    /// The writer stage, started by its first job.
    fn stage(&self) -> MutexGuard<'_, Option<Stage>> {
        let mut stage = locked(&self.stage);
        if stage.is_none() {
            let started = stage.insert(Stage::start(&self.settings, &self.waiting));
            let mut out = Writer::default();
            out.str(&self.settings.root.to_string_lossy());
            out.u8(1);
            out.u32(std::process::id());
            out.u32(u32::try_from(self.settings.files).unwrap_or(u32::MAX));
            out.u8(self.settings.record.is_some().into());
            if let Some(name) = self.settings.record {
                out.hash(name);
            }
            started.send(Job::Start, &out.bytes);
            self.told(started, None);
        }
        stage
    }

    /// Does `job` on the writer stage; `take` reads its answer while no other
    /// writer job runs. None when the stage failed, as it is then told once.
    ///
    /// A job that has to wait for another command gives how long, and others
    /// go on meanwhile.
    fn job<T>(
        &self,
        job: Job,
        about: &[u8],
        take: impl FnOnce(&mut Reader<'_>, &Machine) -> T,
    ) -> Option<T> {
        let mut guard = self.stage();
        // ruled out: `stage` starts it.
        let mut stage = guard.as_mut().expect("a started stage");
        let mut answer = stage.send(job, about);
        loop {
            let Some(bytes) = answer else {
                self.told(stage, None);
                return None;
            };
            let mut r = Reader::new(&bytes);
            if r.u8() == 1 {
                let why = (r.u8() == 1).then(|| r.str());
                self.told(stage, why);
                let machine = &stage.running.as_ref()?.machine;
                return Some(take(&mut r, machine));
            }
            let (number, milliseconds) = (r.u32(), r.u32());
            drop(guard);
            std::thread::sleep(Duration::from_millis(milliseconds.into()));
            guard = locked(&self.stage);
            stage = guard.as_mut().expect("a started stage");
            answer = stage.send(Job::Wake, &number.to_le_bytes());
        }
    }

    /// Tells once why nothing is written from now on.
    fn told(&self, stage: &mut Stage, why: Option<&str>) {
        let failed = stage.failed.take();
        if let Some(why) = why.or(failed.as_deref()) {
            self.broken.store(true, Ordering::Relaxed);
            if !self.discarded.load(Ordering::Relaxed) {
                (self.settings.warn)(&self.settings.root, why);
            }
        }
    }

    /// Takes an idle reader stage, or starts a new one if the allowance
    /// (`1 + lookups / LOOKUPS_PER_READER`, counting the writer as the first)
    /// permits another instance. Returns `None` when the caller should ask the
    /// writer instead.
    fn take_reader(&self, current_gen: u64) -> Option<ReaderStage> {
        if let Some(reader) = locked(&self.readers).pop() {
            return Some(reader);
        }
        let allowed_readers = self.lookups.load(Ordering::Relaxed) / LOOKUPS_PER_READER;
        let mut started = self.readers_started.load(Ordering::Relaxed);
        while started < allowed_readers {
            match self.readers_started.compare_exchange_weak(
                started,
                started + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    if let Some(reader) = ReaderStage::start(&self.settings, current_gen) {
                        return Some(reader);
                    }
                    self.readers_started.fetch_sub(1, Ordering::Relaxed);
                    return None;
                }
                Err(actual) => started = actual,
            }
        }
        None
    }

    /// Looks up `entry` in a pooled read-only `cache` stage instance without
    /// acquiring the writer mutex. Reads pack bytes directly through
    /// [`PackPool`], retrying once per vanished pack.
    fn lookup(&self, entry: Entry, claimed: bool) -> Lookup {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        let mut lost_pack: Option<Hash128> = None;
        for _ in 0..MAX_RETRIES {
            let current_gen = self.generation.load(Ordering::Acquire);
            let Some(mut reader) = self.take_reader(current_gen) else {
                return Lookup::ClaimedMiss;
            };
            let reset = reader.generation != current_gen;
            let mut out = about(entry);
            out.u8(claimed.into());
            out.u8(reset.into());
            out.u8(lost_pack.is_some().into());
            if let Some(pack) = lost_pack {
                out.hash(pack);
            }
            let Ok(bytes) = reader.running.send(Job::Lookup, &out.bytes) else {
                self.readers_started.fetch_sub(1, Ordering::Relaxed);
                return Lookup::ClaimedMiss;
            };
            let mut r = Reader::new(&bytes);
            if r.u8() != 1 || r.u8() != 0 {
                self.readers_started.fetch_sub(1, Ordering::Relaxed);
                return Lookup::ClaimedMiss;
            }
            reader.generation = current_gen;
            let tag = r.u8();
            let found = if tag == 1 {
                Some((r.hash(), r.u64(), r.u64(), r.u8() == 1))
            } else {
                None
            };
            locked(&self.readers).push(reader);
            match (tag, found) {
                (1, Some((pack, offset, len, stale))) => match self.packs.read(pack, offset, len) {
                    PackRead::Hit(bytes) => {
                        if stale {
                            self.touch(entry.0, &entry.1);
                        }
                        return Lookup::Hit(bytes);
                    }
                    PackRead::Miss => return Lookup::UnclaimedMiss,
                    PackRead::Gone => {
                        lost_pack = Some(pack);
                    }
                },
                (2, _) => return Lookup::ClaimedMiss,
                _ => return Lookup::UnclaimedMiss,
            }
        }
        Lookup::UnclaimedMiss
    }

    /// What `entry` is kept as; one that is missing or unreadable is a miss.
    /// `claimed` says that the caller computes a missing one at once, as it
    /// does for some kinds always (`Kind.claimed` of `cache/key.hd`).
    fn read(&self, entry: Entry, claimed: bool) -> Option<Arc<[u8]>> {
        if self.waiting_count.load(Ordering::Acquire) != 0
            && let Some(pending) = read_locked(&self.waiting).entries.get(&entry)
        {
            return Some(Arc::clone(&pending.bytes));
        }
        if let Some(bytes) = self.places().read(self, entry) {
            return Some(bytes);
        }
        match self.lookup(entry, claimed) {
            Lookup::Hit(bytes) => return Some(bytes),
            Lookup::UnclaimedMiss => return None,
            Lookup::ClaimedMiss => {}
        }
        let mut out = about(entry);
        out.u8(claimed.into());
        out.u64(thread());
        out.u32(crate::task_depth());
        loop {
            let found = self.job(Job::Get, &out.bytes, |r, machine| match r.u8() {
                0 => Found::Miss,
                1 => machine
                    .file(r.u64())
                    .map_or(Found::Miss, |file| Found::Placed(file, r.u64(), r.u64())),
                _ => Found::Kept,
            })?;
            match found {
                Found::Miss => return None,
                Found::Placed(file, offset, len) => {
                    return stored(&file, offset, len);
                }
                // Another thread put it since the look above. When it also
                // published it since and let it go, the disk has it.
                Found::Kept => {
                    if let Some(pending) = read_locked(&self.waiting).entries.get(&entry) {
                        return Some(Arc::clone(&pending.bytes));
                    }
                }
            }
        }
    }

    /// Where the last run's entries lie; the first read asks for them when a
    /// run record is configured.
    fn places(&self) -> &Places {
        self.places.get_or_init(|| {
            let record = self
                .settings
                .record
                .and_then(|_| self.job(Job::Places, &[], |r, _| r.rest().to_vec()));
            Places::new(record.unwrap_or_default())
        })
    }

    /// The entry that is kept as `stored`. cost: a lookup for each of its
    /// parts, and their bytes. The parts of a program that one command put
    /// are beside each other, so a few reads have them.
    fn whole(&self, stored: Arc<[u8]>) -> Option<Arc<[u8]>> {
        if !parts::is_list(&stored) {
            return Some(stored);
        }
        let keys = parts::list(&stored)?;
        let mut whole = Whole::new(&stored)?;
        let placed = self.places().read_parts(self, &keys, &mut whole);
        if let Some(entry) = placed.and_then(|()| whole.done()) {
            return Some(entry);
        }
        let mut whole = Whole::new(&stored)?;
        for key in keys {
            let part = self.read((EntryKind::Link, key), false);
            let part = part.filter(|part| crate::is_whole(part));
            locked(&self.parts).insert(key, part.is_some());
            whole.add(key, &part?)?;
        }
        whole.done()
    }

    /// Keeps the entry `bytes`. cost: for one in parts, its bytes and a lookup
    /// in memory for each part.
    fn keep_whole(&self, entry: Entry, bytes: &[u8]) {
        let parts = parts::parts(entry.0, bytes);
        let Some((parts, toolchain)) = parts.zip(crate::entry_toolchain(bytes)) else {
            return self.keep(entry, &bytes.into());
        };
        let owner = self.settings.record.unwrap_or_default();
        let keys = parts.into_iter().map(|part| {
            let key = parts::part_key(owner, toolchain, part);
            if !self.has_part(key) {
                let part = parts::part(key, toolchain, part);
                self.keep((EntryKind::Link, key), &part.into());
                locked(&self.parts).insert(key, true);
            }
            key
        });
        let keys: Vec<_> = keys.collect();
        self.keep(entry, &parts::listed(bytes, &keys).into());
    }

    /// Whether the cache has the part `key`, as far as memory tells.
    fn has_part(&self, key: Hash128) -> bool {
        let known = locked(&self.parts).get(&key).copied();
        known.unwrap_or_else(|| self.places().has(self, (EntryKind::Link, key)))
    }

    fn keep(&self, entry: Entry, bytes: &Arc<[u8]>) {
        self.check_valid();
        if let Some(toolchain) = crate::entry_toolchain(bytes) {
            add_new(&mut locked(&self.made), &[toolchain]);
        }
        let mut out = about(entry);
        out.u64(bytes.len() as u64);
        let pending = Pending {
            bytes: Arc::clone(bytes),
            waits: false,
        };
        // Before the job, which may have the stage write it at once.
        {
            let mut waiting = write_locked(&self.waiting);
            waiting.entries.insert(entry, pending);
            self.waiting_count
                .store(waiting.entries.len(), Ordering::Release);
        }
        self.job(Job::Put, &out.bytes, |_, _| ());
        let full = {
            let mut waiting = write_locked(&self.waiting);
            waiting.bytes += bytes.len();
            let put = waiting.entries.get_mut(&entry);
            if let Some(put) = put.filter(|put| Arc::ptr_eq(&put.bytes, bytes)) {
                put.waits = true;
            }
            waiting.bytes > WAITING_BYTES
        };
        if full {
            self.publish();
        }
    }

    /// Has the stage keep nothing once an input of the command turned out to
    /// be wrong.
    fn check_valid(&self) {
        if !(self.settings.valid)() && !self.discarded.swap(true, Ordering::Relaxed) {
            self.job(Job::Discard, &[], |_, _| ());
        }
    }

    /// Publishes what waits, and forgets what the disk then has. An entry put
    /// again meanwhile stays. cost: two lookups for each entry in memory.
    pub fn publish(&self) {
        let _span = hd_base::trace::span("phase", || "publish".to_owned());
        let sent: Vec<(Entry, Arc<[u8]>)> = {
            let mut waiting = write_locked(&self.waiting);
            waiting.bytes = 0;
            let entries = waiting.entries.iter_mut().filter(|(_, p)| p.waits);
            entries
                .map(|(entry, pending)| (*entry, Arc::clone(&pending.bytes)))
                .collect()
        };
        self.job(Job::Publish, &[], |_, _| ());
        if self.broken.load(Ordering::Relaxed) || self.discarded.load(Ordering::Relaxed) {
            // Only memory has them. They are not sent again.
            for pending in write_locked(&self.waiting).entries.values_mut() {
                pending.waits = false;
            }
            return;
        }
        // Bump generation BEFORE removing published entries from `waiting` so
        // any reader stage with an older generation drops its cached views.
        if !sent.is_empty() {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        let mut waiting = write_locked(&self.waiting);
        for (entry, bytes) in sent {
            let same = waiting.entries.get(&entry);
            if same.is_some_and(|pending| Arc::ptr_eq(&pending.bytes, &bytes)) {
                waiting.entries.remove(&entry);
            }
        }
        self.waiting_count
            .store(waiting.entries.len(), Ordering::Release);
    }

    fn tell_uses(&self, used: &[Entry]) {
        if used.is_empty() {
            return;
        }
        let mut out = Writer::default();
        out.len_of(used);
        for entry in used {
            put_key(&mut out, *entry);
        }
        self.job(Job::Use, &out.bytes, |_, _| ());
    }

    /// Publishes, and settles the cache.
    fn finish(&self) {
        // Close all host-held pack handles and reader stage instances before
        // any eviction or GC.
        self.packs.clear();
        locked(&self.readers).clear();
        self.readers_started.store(0, Ordering::Relaxed);
        self.tell_uses(&std::mem::take(&mut *locked(&self.used)));
        if locked(&self.stage).is_none() {
            return;
        }
        self.check_valid();
        // On its own, so that a trace tells it from what settles the cache.
        self.publish();
        if let Some(places) = self.places.get()
            && places.has_rows()
        {
            self.job(Job::Saw, &places.end(), |_, _| ());
        }
        let mut out = Writer::default();
        out.str(&self.settings.cap);
        out.u8(self.settings.maker.is_some().into());
        if let Some((path, build)) = &self.settings.maker {
            out.str(path);
            out.hash(*build);
            let mut made = std::mem::take(&mut *locked(&self.made));
            if self.discarded.load(Ordering::Relaxed) {
                made.clear();
            }
            if !made.is_empty() {
                add_new(&mut made, &locked(&self.runs));
            }
            out.len_of(&made);
            for toolchain in &made {
                out.hash(*toolchain);
            }
        }
        let due = self.job(Job::Finish, &out.bytes, |r, _| r.u8() == 1);
        if due == Some(true) {
            (self.settings.collect)(&self.settings.root);
        }
    }
}

/// Whether a collection of the cache at `root`, which may hold `cap`, is due:
/// the last one does not count any more.
pub fn is_due(root: &Path, cap: &str, start: Start) -> Result<bool, String> {
    let mut out = Writer::default();
    out.u8(Job::Due as u8);
    out.str(&root.to_string_lossy());
    out.str(cap);
    let mut machine = Machine::new(Arc::default());
    let answer = start()?(out.bytes, &mut |question| machine.answer(question))?;
    // Done, no failure, and the answer.
    Ok(answer == [1, 0, 1])
}

/// The entry of `len` bytes at `at` in the pack `file`; none when they are not
/// what a run wrote there. cost: one read and one hash of them.
fn stored(file: &File, at: u64, len: u64) -> Option<Arc<[u8]>> {
    let bytes = machine::read_exact_at(file, usize::try_from(len).ok()?, at).ok()?;
    crate::is_whole(&bytes).then_some(bytes)
}

enum Found {
    Miss,
    /// In the file, from the offset, so many bytes.
    Placed(Arc<File>, u64, u64),
    /// It waits for its publication.
    Kept,
}

/// The stage's work is kept out of the counters
/// ([`hd_base::work::uncounted`]). It is not a function of the program: packs
/// are named by the clock and a random number, so a shape counted a few dozen
/// allocations more in one run than the next (#1969). What a command does with
/// the bytes, decoding and checking, stays counted.
impl CacheStore for Store {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        hd_base::work::uncounted(|| {
            looked_up(
                self.read((kind, *key), false)
                    .and_then(|stored| self.whole(stored)),
            )
        })
    }
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        hd_base::work::uncounted(|| {
            looked_up(
                self.read((kind, *key), true)
                    .and_then(|stored| self.whole(stored)),
            )
        })
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        hd_base::work::uncounted(|| self.keep_whole((kind, *key), bytes));
    }
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        hd_base::work::uncounted(|| {
            let mut used = locked(&self.used);
            used.push((kind, *key));
            if used.len() == USES {
                let told = std::mem::take(&mut *used);
                drop(used);
                self.tell_uses(&told);
            }
        });
    }
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        hd_base::work::uncounted(|| {
            self.job(Job::Abandon, &about((kind, *key)).bytes, |_, _| ());
        });
    }
    fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
        hd_base::work::uncounted(|| {
            let held = |r: &mut Reader<'_>, _: &Machine| r.u8() == 1;
            self.job(Job::Held, &about((kind, *key)).bytes, held) == Some(true)
        })
    }
    fn runs(&self, toolchains: &[Hash128]) {
        add_new(&mut locked(&self.runs), toolchains);
    }
}

/// Adds those of `more` that `to` does not have. cost: a command has a few,
/// three for each Wasm target and set of options.
fn add_new(to: &mut Vec<Hash128>, more: &[Hash128]) {
    for toolchain in more {
        if !to.contains(toolchain) {
            to.push(*toolchain);
        }
    }
}

/// Says in the trace what a lookup found, by its bytes.
fn looked_up(found: Option<Arc<[u8]>>) -> Option<Arc<[u8]>> {
    let len = || found.as_ref().map_or(0, |bytes| bytes.len());
    drop(hd_base::trace::span("read", || format!("entry {}", len())));
    found
}

impl Drop for Store {
    fn drop(&mut self) {
        let _span = hd_base::trace::span("phase", || "settle".to_owned());
        hd_base::work::uncounted(|| self.finish());
    }
}
