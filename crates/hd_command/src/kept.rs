//! One command's use of the compile cache, as the driver's store of entries.
//! The `cache` stage decides everything about it (`selfhost/src/cache/jobs.hd`,
//! `crates/hd_cache/DESIGN.md` §5.4): where an entry lies, who computes one
//! that several commands miss, and when it is published. This side does the
//! file calls that the stage asks for ([`machine`]) and has the bytes: those
//! of the entries that wait for their publication, and those that it reads
//! from a pack where the stage says they lie, without the stage and by as many
//! threads as ask at once. Where the last run found an entry ([`places`]) it is
//! read without the stage at all.
//!
//! A command's entries wait in memory, so that it prints its diagnostics
//! before any reaches the disk, and a killed run loses only those. One that
//! puts more than [`WAITING_BYTES`] publishes each time that many wait, and
//! holds them no longer.
//!
//! cost: a hit where the last run had it is a search of its record and the
//! read of the bytes. Any other hit, or a miss, is also one job of the stage, a
//! few microseconds. The stage does one job at a time; one that waits for
//! another command holds up nobody ([`Store::job`]).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap};
use hd_cache::{CacheStore, EntryKind};
use hd_stages::Front;

mod machine;
mod places;
#[cfg(test)]
mod tests;

use machine::Machine;
use places::Places;

/// How many bytes of entries wait in memory before they are published. Only a
/// cold run of a large program makes more, whose peak they are part of: a
/// check of the compiler's own sources puts 106 MB. `RocksDB`'s write buffer
/// has a bound for the same reason.
const WAITING_BYTES: usize = 16 << 20;

/// How many uses are told to the stage together.
const USES: usize = 1024;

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
    #[cfg(feature = "wasmtime")]
    Due,
    Places = 11,
    Pack,
    Saw,
}

pub(crate) type Entry = (EntryKind, Hash128);

/// How a command uses the cache.
pub(crate) struct Settings {
    pub(crate) root: PathBuf,
    /// Its size cap, as the user wrote it, or nothing.
    pub(crate) cap: String,
    /// The name of the command's run record.
    pub(crate) record: Option<Hash128>,
    /// The path of this program, and its build, whose entries replace those
    /// of the builds before.
    pub(crate) maker: Option<(String, Hash128)>,
    /// How many packs may be open at once.
    pub(crate) files: usize,
    /// Starts the stage.
    pub(crate) start: fn() -> Result<Box<dyn Front>, String>,
    /// Whether what the command read holds, so that its entries are true.
    pub(crate) valid: fn() -> bool,
    /// Told once why nothing is written from now on.
    pub(crate) warn: fn(&Path, &str),
    /// Collects the cache elsewhere.
    pub(crate) collect: fn(&Path),
}

struct Pending {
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

struct Running {
    front: Box<dyn Front>,
    machine: Machine,
}

/// The stage and what it works on.
struct Stage {
    /// None once it failed.
    running: Option<Running>,
    failed: Option<String>,
}

/// The cache of a command, which its drop publishes and settles.
pub(crate) struct Store {
    settings: Settings,
    /// The lock order is the stage's, then `waiting`'s.
    stage: Mutex<Option<Stage>>,
    waiting: Arc<Mutex<Waiting>>,
    /// Where the last run's entries lie, from the first read on.
    places: OnceLock<Places>,
    used: Mutex<Vec<Entry>>,
    /// The toolchains of the entries put.
    made: Mutex<Vec<Hash128>>,
    /// Whether the stage was told that what the command read was wrong.
    discarded: AtomicBool,
    /// Whether an entry failed to reach the disk.
    broken: AtomicBool,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

impl Stage {
    fn start(settings: &Settings, waiting: &Arc<Mutex<Waiting>>) -> Stage {
        match (settings.start)() {
            Ok(front) => Stage {
                running: Some(Running {
                    front,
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
        let mut told = Vec::with_capacity(about.len() + 1);
        told.push(job as u8);
        told.extend_from_slice(about);
        let machine = &mut running.machine;
        let given = running
            .front
            .run(told, &mut |question| machine.answer(question));
        match given {
            Ok([Some(answer), ..]) => Some(answer),
            Ok(_) => self.fail("the `cache` stage gave no answer".to_owned()),
            Err(why) => self.fail(why),
        }
    }

    fn fail(&mut self, why: String) -> Option<Vec<u8>> {
        self.running = None;
        self.failed = Some(why);
        None
    }
}

impl Store {
    pub(crate) fn new(settings: Settings) -> Store {
        Store {
            settings,
            stage: Mutex::new(None),
            waiting: Arc::default(),
            places: OnceLock::new(),
            used: Mutex::default(),
            made: Mutex::default(),
            discarded: AtomicBool::new(false),
            broken: AtomicBool::new(false),
        }
    }

    /// The stage, started by its first job.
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

    /// Does `job`; `take` reads its answer while no other job runs. None when
    /// the stage failed, as it is then told once.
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

    /// The bytes of `entry`; one that is missing or unreadable is a miss.
    /// `claimed` says that the caller computes a missing one at once, as it
    /// does for some kinds always (`Kind.claimed` of `cache/key.hd`).
    fn read(&self, entry: Entry, claimed: bool) -> Option<Arc<[u8]>> {
        if let Some(pending) = locked(&self.waiting).entries.get(&entry) {
            return Some(Arc::clone(&pending.bytes));
        }
        if let Some(bytes) = self.places().read(self, entry) {
            return Some(bytes);
        }
        let mut out = about(entry);
        out.u8(claimed.into());
        out.u64(thread());
        out.u32(hd_cache::task_depth());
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
                    if let Some(pending) = locked(&self.waiting).entries.get(&entry) {
                        return Some(Arc::clone(&pending.bytes));
                    }
                }
            }
        }
    }

    /// Where the last run's entries lie; the first read asks for them.
    fn places(&self) -> &Places {
        self.places.get_or_init(|| {
            let record = self.job(Job::Places, &[], |r, _| r.rest().to_vec());
            Places::new(record.unwrap_or_default())
        })
    }

    fn keep(&self, entry: Entry, bytes: &Arc<[u8]>) {
        self.check_valid();
        if let Some(toolchain) = hd_cache::entry_toolchain(bytes) {
            let mut made = locked(&self.made);
            if !made.contains(&toolchain) {
                made.push(toolchain);
            }
        }
        let mut out = about(entry);
        out.u64(bytes.len() as u64);
        let pending = Pending {
            bytes: Arc::clone(bytes),
            waits: false,
        };
        // Before the job, which may have the stage write it at once.
        locked(&self.waiting).entries.insert(entry, pending);
        self.job(Job::Put, &out.bytes, |_, _| ());
        let full = {
            let mut waiting = locked(&self.waiting);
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
    pub(crate) fn publish(&self) {
        let _span = hd_base::trace::span("phase", || "publish".to_owned());
        let sent: Vec<(Entry, Arc<[u8]>)> = {
            let mut waiting = locked(&self.waiting);
            waiting.bytes = 0;
            let entries = waiting.entries.iter_mut().filter(|(_, p)| p.waits);
            entries
                .map(|(entry, pending)| (*entry, Arc::clone(&pending.bytes)))
                .collect()
        };
        self.job(Job::Publish, &[], |_, _| ());
        if self.broken.load(Ordering::Relaxed) || self.discarded.load(Ordering::Relaxed) {
            // Only memory has them. They are not sent again.
            for pending in locked(&self.waiting).entries.values_mut() {
                pending.waits = false;
            }
            return;
        }
        let mut waiting = locked(&self.waiting);
        for (entry, bytes) in sent {
            let same = waiting.entries.get(&entry);
            if same.is_some_and(|pending| Arc::ptr_eq(&pending.bytes, &bytes)) {
                waiting.entries.remove(&entry);
            }
        }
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
        self.tell_uses(&std::mem::take(&mut *locked(&self.used)));
        if locked(&self.stage).is_none() {
            return;
        }
        self.check_valid();
        // On its own, so that a trace tells it from what settles the cache.
        self.publish();
        if let Some(places) = self.places.get() {
            self.job(Job::Saw, &places.end(), |_, _| ());
        }
        let mut out = Writer::default();
        out.str(&self.settings.cap);
        out.u8(self.settings.maker.is_some().into());
        if let Some((path, build)) = &self.settings.maker {
            out.str(path);
            out.hash(*build);
            let made = locked(&self.made);
            let kept = !self.discarded.load(Ordering::Relaxed);
            let made = if kept { &made[..] } else { &[] };
            out.len_of(made);
            for toolchain in made {
                out.hash(*toolchain);
            }
        }
        let due = self.job(Job::Finish, &out.bytes, |r, _| r.u8() == 1);
        if due == Some(true) {
            (self.settings.collect)(&self.settings.root);
        }
    }
}

#[cfg(feature = "wasmtime")]
/// Whether a collection of the cache at `root`, which may hold `cap`, is due:
/// the last one does not count any more.
pub(crate) fn is_due(
    root: &Path,
    cap: &str,
    start: fn() -> Result<Box<dyn Front>, String>,
) -> Result<bool, String> {
    let mut out = Writer::default();
    out.u8(Job::Due as u8);
    out.str(&root.to_string_lossy());
    out.str(cap);
    let mut machine = Machine::new(Arc::default());
    let given = start()?.run(out.bytes, &mut |question| machine.answer(question))?;
    let answer = given[0].as_deref().unwrap_or_default();
    // Done, no failure, and the answer.
    Ok(answer == [1, 0, 1])
}

/// The entry of `len` bytes at `at` in the pack `file`; none when they are not
/// what a run wrote there. cost: one read and one hash of them.
fn stored(file: &File, at: u64, len: u64) -> Option<Arc<[u8]>> {
    let bytes = machine::read_exact_at(file, usize::try_from(len).ok()?, at).ok()?;
    hd_cache::is_whole(&bytes).then_some(bytes)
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
        hd_base::work::uncounted(|| looked_up(self.read((kind, *key), false)))
    }
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        hd_base::work::uncounted(|| looked_up(self.read((kind, *key), true)))
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        hd_base::work::uncounted(|| self.keep((kind, *key), &bytes.into()));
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
