//! Concurrent 16-way sharded pool of open compile-cache pack files
//! (`pack-v3/<id>.pack`), shared by [`super::places::Places`] and the pool of
//! read-only lookup stages in [`super::Store`].
//!
//! Packs are immutable once named (or append-only while a peer run leases one)
//! and are read concurrently by position (`pread` / `seek_read`) without moving
//! a file cursor or serializing through the `cache` stage. The pool holds at
//! most `budget` open files using Clock (second-chance) replacement — as
//! `RocksDB`'s `ClockCache` avoids a shared LRU counter — so hot reads take no
//! write lock and bounce no shared cache line, and never clear the whole pool.
//!
//! cost: O(1) sharded read-lock lookup and one positional read per entry;
//! O(budget) scan only when evicting a single handle past `budget`.

use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use hd_base::{Hash128, HashMap};

use super::machine;

/// An entry or pack used again within this age keeps its mtime
/// (`USE_MARK_AGE` in `selfhost/src/cache/store.hd`).
const USE_MARK_AGE: Duration = Duration::from_hours(1);

const SHARDS: usize = 16;

/// Outcome of reading an entry range from a pack.
pub(super) enum PackRead {
    Hit(Arc<[u8]>),
    /// The pack file does not exist or is delete-pending on Windows.
    Gone,
    /// The pack exists, but its bytes at this range were short or failed checksum.
    Miss,
}

#[derive(Clone)]
struct OpenPack {
    file: Arc<File>,
    len: u64,
}

struct CachedPack {
    /// `None` caches a vanished pack so repeated lookups skip `open`.
    open: Option<OpenPack>,
    /// Second-chance clock bit: set on read without a global counter.
    accessed: AtomicBool,
}

#[derive(Default)]
struct PackShard {
    packs: HashMap<Hash128, CachedPack>,
}

/// 16-way sharded pool of open pack files, keyed by pack ID's top 4 bits.
pub(super) struct PackPool {
    pack_dir: PathBuf,
    started: SystemTime,
    budget: usize,
    shards: [RwLock<PackShard>; SHARDS],
    open_count: AtomicUsize,
    clock_hand: AtomicUsize,
}

fn is_gone(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::PermissionDenied
    )
}

/// Sets an existing file's mtime to now; ignores errors on read-only caches.
fn mark_used(path: &Path) {
    if let Ok(file) = File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn shard_of(id: Hash128) -> usize {
    (id.0 >> 124) as usize
}

fn pack_path(pack_dir: &Path, id: Hash128) -> PathBuf {
    pack_dir.join(format!("{:032x}.pack", id.0))
}

impl PackPool {
    pub(super) fn new(root: &Path, budget: usize) -> Self {
        Self {
            pack_dir: root.join("pack-v3"),
            started: SystemTime::now(),
            budget: budget.max(1),
            shards: std::array::from_fn(|_| RwLock::default()),
            open_count: AtomicUsize::new(0),
            clock_hand: AtomicUsize::new(0),
        }
    }

    /// Reads and checksum-verifies `[offset..offset + len]` from pack `id`.
    pub(super) fn read(&self, id: Hash128, offset: u64, len: u64) -> PackRead {
        let read = self.open_to(id, offset, len).and_then(|pack| {
            let len = usize::try_from(len).map_err(|_| PackRead::Miss)?;
            machine::read_exact_at(&pack.file, len, offset).map_err(|_| PackRead::Miss)
        });
        match read {
            Ok(bytes) if crate::is_whole(&bytes) => PackRead::Hit(bytes),
            Ok(_) => PackRead::Miss,
            Err(read) => read,
        }
    }

    /// Fills `to` with the bytes of pack `id` at `offset`, whatever they are,
    /// if it has as many.
    pub(super) fn fill(&self, id: Hash128, offset: u64, to: &mut [u8]) -> Option<()> {
        let pack = self.open_to(id, offset, to.len() as u64).ok()?;
        (machine::read_at(&pack.file, to, offset).ok()? == to.len()).then_some(())
    }

    /// Pack `id`, which has the bytes `[offset..offset + len]`, or what
    /// hinders a read of them.
    fn open_to(&self, id: Hash128, offset: u64, len: u64) -> Result<OpenPack, PackRead> {
        let end = offset.checked_add(len).ok_or(PackRead::Miss)?;
        let pack = match self.get_or_open(id) {
            Ok(Some(pack)) => pack,
            Ok(None) => return Err(PackRead::Gone),
            Err(()) => return Err(PackRead::Miss),
        };
        // A peer run appending to its leased pack may have grown it since we
        // opened it. Refresh metadata when `end` passes the cached length.
        if end > pack.len {
            let meta = pack.file.metadata().map_err(|_| PackRead::Miss)?;
            if end > meta.len() {
                return Err(PackRead::Miss);
            }
            self.update_len(id, meta.len());
        }
        Ok(pack)
    }

    /// Whether the file of pack `id` is there. cost: one `open` for each pack.
    pub(super) fn has(&self, id: Hash128) -> bool {
        matches!(self.get_or_open(id), Ok(Some(_)))
    }

    /// Closes all cached pack handles (required before Windows eviction/GC
    /// or process exit).
    pub(super) fn clear(&self) {
        for shard in &self.shards {
            shard
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .packs
                .clear();
        }
        self.open_count.store(0, Ordering::Relaxed);
    }

    fn update_len(&self, id: Hash128, new_len: u64) {
        let mut shard = self.shards[shard_of(id)]
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(cached) = shard.packs.get_mut(&id)
            && let Some(open) = cached.open.as_mut()
            && new_len > open.len
        {
            open.len = new_len;
        }
    }

    fn get_or_open(&self, id: Hash128) -> Result<Option<OpenPack>, ()> {
        let shard_idx = shard_of(id);
        {
            let shard = self.shards[shard_idx]
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(cached) = shard.packs.get(&id) {
                if !cached.accessed.load(Ordering::Relaxed) {
                    cached.accessed.store(true, Ordering::Relaxed);
                }
                return Ok(cached.open.clone());
            }
        }
        let opened = self.open_pack(id)?;
        let mut shard = self.shards[shard_idx]
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = shard.packs.get(&id) {
            existing.accessed.store(true, Ordering::Relaxed);
            return Ok(existing.open.clone());
        }
        let is_open = opened.is_some();
        shard.packs.insert(
            id,
            CachedPack {
                open: opened.clone(),
                accessed: AtomicBool::new(true),
            },
        );
        drop(shard);
        if is_open {
            let count = self.open_count.fetch_add(1, Ordering::Relaxed) + 1;
            if count > self.budget {
                self.evict_one(id);
            }
        }
        Ok(opened)
    }

    fn open_pack(&self, id: Hash128) -> Result<Option<OpenPack>, ()> {
        let path = pack_path(&self.pack_dir, id);
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if is_gone(&err) => return Ok(None),
            Err(_) => return Err(()),
        };
        let meta = file.metadata().map_err(|_| ())?;
        if !meta.is_file() {
            return Err(());
        }
        if let Ok(modified) = meta.modified() {
            let stale = modified.elapsed().is_ok_and(|d| d > USE_MARK_AGE);
            if stale || modified < self.started {
                mark_used(&path);
            }
        }
        Ok(Some(OpenPack {
            file: Arc::new(file),
            len: meta.len(),
        }))
    }

    /// Clock (second-chance) eviction of one open pack handle, avoiding
    /// `keep_id`. cost: at most two passes over the 16 shards (O(budget)).
    fn evict_one(&self, keep_id: Hash128) {
        let start = self.clock_hand.fetch_add(1, Ordering::Relaxed) % SHARDS;
        for _pass in 0..2 {
            for step in 0..SHARDS {
                let idx = (start + step) % SHARDS;
                let mut shard = self.shards[idx]
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                let mut victim = None;
                for (&id, cached) in &shard.packs {
                    if id == keep_id || cached.open.is_none() {
                        continue;
                    }
                    if !cached.accessed.swap(false, Ordering::Relaxed) {
                        victim = Some(id);
                        break;
                    }
                }
                if let Some(victim) = victim {
                    if let Some(removed) = shard.packs.remove(&victim)
                        && removed.open.is_some()
                    {
                        self.open_count.fetch_sub(1, Ordering::Relaxed);
                    }
                    return;
                }
            }
        }
    }
}
