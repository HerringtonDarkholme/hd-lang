//! Native code that the engines compiled, each piece in a file of its own
//! under `<root>/clpack/` (`docs/compiler/cache.md` §5.6), the framing of such a
//! file, and the workspace's file locks. It is no part of the packed store, which is
//! hd's (`selfhost/src/cache/store.hd`): starting that needs native code first.
//!
//! cost: a hit opens one file, and a write makes one and renames it. Nothing
//! here lists a directory; `hd cache gc` measures and removes the files
//! (`selfhost/src/cache/collect.hd`).

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use hd_base::Hash128;

/// The folder of the files below the cache's.
pub(crate) const FOLDER: &str = "clpack";

/// An entry used again within this age keeps its mtime.
const USE_MARK_AGE: Duration = Duration::from_hours(1);

/// The native code kept under one `obj` directory.
pub struct LooseStore {
    root: PathBuf,
    /// Set by the first failed publish; the store writes nothing after it.
    write_failed: AtomicBool,
    on_write_failure: Option<fn(&Path, &std::io::Error)>,
}

impl LooseStore {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            write_failed: AtomicBool::new(false),
            on_write_failure: None,
        }
    }

    /// The same store, calling `warn` on its first failed publish, such as
    /// one to a read-only or full disk. The run continues uncached
    /// (`docs/compiler/cache.md` §5.4).
    #[must_use]
    pub fn on_write_failure(mut self, warn: fn(&Path, &std::io::Error)) -> Self {
        self.on_write_failure = Some(warn);
        self
    }

    /// The store's directory. The Windows code cache checks its owner and
    /// DACL (`hd_host::code_cache`, `cfg(windows)`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// An entry's file, in the folder of its key's first byte.
    #[must_use]
    pub fn path(&self, key: &Hash128) -> PathBuf {
        self.root
            .join(FOLDER)
            .join(format!("{:02x}", key.0 >> 120))
            .join(format!("{:032x}", key.0))
    }
}

impl LooseStore {
    /// Reads an entry whose open file `accept`s, marking its use. A
    /// missing, vanished, refused or unreadable entry is a miss.
    fn read(
        &self,
        key: &Hash128,
        accept: impl FnOnce(&Path, &File, &std::fs::Metadata) -> bool,
    ) -> Option<Arc<[u8]>> {
        let path = self.path(key);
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
        key: &Hash128,
        bytes: &[u8],
        create: impl FnOnce(&Path) -> std::io::Result<File>,
    ) {
        /// Tells apart the temporary files of one process's threads.
        static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
        if self.write_failed.load(Ordering::Relaxed) {
            return;
        }
        let path = self.path(key);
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
    pub fn get_private(&self, key: &Hash128, owner: u32) -> Option<Arc<[u8]>> {
        use std::os::unix::fs::MetadataExt;
        self.read(key, |path, _, meta| {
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
    pub fn put_private(&self, key: &Hash128, bytes: &[u8]) {
        use std::os::unix::fs::OpenOptionsExt;
        self.publish(key, bytes, |tmp| {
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
        key: &Hash128,
        owned_alone: impl FnOnce(&File) -> bool,
    ) -> Option<Arc<[u8]>> {
        self.read(key, |path, file, meta| {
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
        key: &Hash128,
        bytes: &[u8],
        create: impl FnOnce(&Path) -> std::io::Result<File>,
    ) {
        self.publish(key, bytes, create);
    }
}

/// An entry whose mtime is more than [`USE_MARK_AGE`] old.
fn stale(meta: &std::fs::Metadata) -> bool {
    meta.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|elapsed| elapsed > USE_MARK_AGE)
}

/// Sets an existing entry's mtime to now; never creates one.
fn mark_used(path: &Path) {
    if let Ok(f) = OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// A file's start: `HDCE`, what the file is as the cache numbers its kinds, the
/// layout of what is in it, its key, the engine's, how long the rest is and a
/// checksum of it, how many sections it has, and 0. A row for each section follows:
/// its kind, 0, a number of its own, and where it is, where its length is before
/// it. Each number is little-endian.
const MAGIC: &[u8; 4] = b"HDCE";
const CLPACK: u16 = 4;
const HEADER_LEN: usize = 64;
const SECTION_LEN: usize = 16;

/// A section of a file: its kind, its own number, and its bytes.
pub(crate) type Section<'a> = (u16, u32, &'a [u8]);

fn checksum(bytes: &[u8]) -> u64 {
    let h = hd_base::hash128(bytes).0;
    u64::try_from(h & u128::from(u64::MAX)).expect("low half")
}

/// The file of `sections`. cost: a copy of the bytes and a hash of them.
pub(crate) fn encode(
    layout: u16,
    key: Hash128,
    engine: Hash128,
    sections: &[Section<'_>],
) -> Vec<u8> {
    let table = sections.len() * SECTION_LEN;
    let payload: usize = sections.iter().map(|s| 4 + s.2.len()).sum();
    let word = |n: usize| u32::try_from(n).expect("under 4 GiB").to_le_bytes();
    let mut body = Vec::with_capacity(table + payload);
    let mut at = HEADER_LEN + table;
    for &(kind, rows, bytes) in sections {
        body.extend_from_slice(&kind.to_le_bytes());
        body.extend_from_slice(&[0; 2]);
        body.extend_from_slice(&rows.to_le_bytes());
        body.extend_from_slice(&(at as u64).to_le_bytes());
        at += 4 + bytes.len();
    }
    for (_, _, bytes) in sections {
        body.extend_from_slice(&word(bytes.len()));
        body.extend_from_slice(bytes);
    }
    [
        &MAGIC[..],
        &CLPACK.to_le_bytes(),
        &layout.to_le_bytes(),
        &key.0.to_le_bytes(),
        &engine.0.to_le_bytes(),
        &(body.len() as u64).to_le_bytes(),
        &checksum(&body).to_le_bytes(),
        &word(sections.len()),
        &[0; 4],
        &body,
    ]
    .concat()
}

/// The sections of the file of `key`, if `bytes` are one as it was made.
/// cost: one hash of the bytes.
pub(crate) fn decode(bytes: &[u8], layout: u16, key: Hash128) -> Option<Vec<Section<'_>>> {
    fn le<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
        bytes.get(at..)?.first_chunk().copied()
    }
    let word = |at| le(bytes, at).map(|b| u32::from_le_bytes(b) as usize);
    let (header, body) = bytes.split_at_checked(HEADER_LEN)?;
    let start = [
        &MAGIC[..],
        &CLPACK.to_le_bytes(),
        &layout.to_le_bytes(),
        &key.0.to_le_bytes(),
    ];
    let sums = [
        (body.len() as u64).to_le_bytes(),
        checksum(body).to_le_bytes(),
    ];
    if !header.starts_with(&start.concat()) || header[40..56] != *sums.as_flattened() {
        return None;
    }
    (0..word(56)?)
        .map(|n| {
            let row = HEADER_LEN + n * SECTION_LEN;
            let at = usize::try_from(u64::from_le_bytes(le(bytes, row + 8)?)).ok()?;
            let payload = bytes.get(at + 4..)?.get(..word(at)?)?;
            let kind = u16::from_le_bytes(le(bytes, row)?);
            Some((kind, u32::from_le_bytes(le(bytes, row + 4)?), payload))
        })
        .collect()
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
    pub fn unlock(&self) -> std::io::Result<()> {
        self.0.unlock()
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

#[cfg(test)]
mod tests {
    use super::{LockFile, LooseStore};
    use hd_base::Hash128;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    /// The bytes are as an `hd` of before this function wrote them.
    #[test]
    fn a_file_is_whole_or_a_miss() {
        let key = Hash128(7);
        let sections = [(1, 3, &b"abc"[..]), (3, 1, b"")];
        let file = super::encode(2, key, Hash128(9), &sections);
        assert_eq!(file.len(), 64 + 32 + 4 + 3 + 4);
        assert_eq!(file[..8], *b"HDCE\x04\0\x02\0");
        assert_eq!(
            file[64..80],
            [1, 0, 0, 0, 3, 0, 0, 0, 96, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(super::decode(&file, 2, key).as_deref(), Some(&sections[..]));
        assert_eq!(super::decode(&file, 3, key), None);
        assert_eq!(super::decode(&file, 2, Hash128(8)), None);
        for at in 0..file.len() {
            assert_eq!(super::decode(&file[..at], 2, key), None);
            // Nobody reads which engine it was.
            if !(24..40).contains(&at) && at < 56 {
                let mut other = file.clone();
                other[at] ^= 1;
                assert_eq!(super::decode(&other, 2, key), None, "{at}");
            }
        }
    }

    /// Entries that anybody may read, on every system.
    impl LooseStore {
        fn put_loose(&self, key: &Hash128, bytes: &[u8]) {
            self.publish(key, bytes, |path| std::fs::File::create(path));
        }
        fn get_loose(&self, key: &Hash128) -> Option<Arc<[u8]>> {
            self.read(key, |_, _, _| true)
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/hd_host-tests"
        ))
        .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// A key in shard `shard`, told apart by `n`.
    fn key(shard: u8, n: u128) -> Hash128 {
        Hash128((u128::from(shard) << 120) | n)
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

    #[test]
    fn replacement_and_lost_publication_keep_the_committed_entry() -> std::io::Result<()> {
        let root = scratch("replacement");
        let store = LooseStore::new(root.clone());
        let k = key(5, 1);
        for size in [100, 300, 40, 40] {
            store.put_loose(&k, &vec![0; size]);
            assert_eq!(std::fs::metadata(store.path(&k))?.len(), size as u64);
        }
        // An open temporary can disappear while its bytes are written.
        // The existing destination makes this a lost publication race.
        store.publish(&k, &[0; 800], |tmp| {
            let file = std::fs::File::create(tmp)?;
            std::fs::remove_file(tmp)?;
            Ok(file)
        });
        assert_eq!(std::fs::metadata(store.path(&k))?.len(), 40);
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
        let store = LooseStore::new(alias);
        let k = key(5, 1);
        store.put_private(&k, b"native code");
        assert!(
            !store
                .write_failed
                .load(std::sync::atomic::Ordering::Relaxed)
        );
        assert_eq!(
            std::fs::metadata(root.join(format!("clpack/05/{:032x}", k.0)))?.len(),
            11
        );
        let owner = std::fs::metadata(store.path(&k))?.uid();
        assert_eq!(
            store.get_private(&k, owner).as_deref(),
            Some(&b"native code"[..])
        );
        drop(store);
        std::fs::remove_dir_all(base)?;
        Ok(())
    }

    #[test]
    fn a_recent_entry_keeps_its_mtime_on_a_hit() {
        let root = scratch("mark");
        let store = LooseStore::new(root.clone());
        let k = key(1, 1);
        store.put_loose(&k, b"x");
        let path = store.path(&k);
        let set = SystemTime::now() - Duration::from_mins(1);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("entry")
            .set_modified(set)
            .expect("mtime");
        assert!(store.get_loose(&k).is_some());
        let now = std::fs::metadata(&path).and_then(|m| m.modified());
        assert_eq!(now.expect("mtime"), set);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_vanished_entry_is_a_miss() {
        let root = scratch("vanish");
        let store = LooseStore::new(root.clone());
        let k = key(2, 9);
        store.put_loose(&k, b"bytes");
        std::fs::remove_file(store.path(&k)).expect("remove");
        assert!(store.get_loose(&k).is_none());
        assert!(!store.path(&k).exists());
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn readers_racing_eviction_see_whole_entries_or_misses() {
        let root = scratch("race");
        let store = LooseStore::new(root.clone());
        let keys: Vec<Hash128> = (0..64).map(|n| key(n, u128::from(n) + 1)).collect();
        let body: Vec<u8> = (0..=255).cycle().take(16 * 1024).collect();
        std::thread::scope(|s| {
            // cost: a fixed number of threads, for this test.
            s.spawn(|| {
                for _ in 0..10 {
                    for k in &keys {
                        store.put_loose(k, &body);
                    }
                    for k in &keys {
                        std::fs::remove_file(store.path(k)).expect("evict");
                    }
                }
            });
            // cost: a fixed number of threads, for this test.
            s.spawn(|| {
                for _ in 0..200 {
                    for k in &keys {
                        if let Some(got) = store.get_loose(k) {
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
    fn threads_writing_one_key_publish_whole_entries() {
        let root = scratch("same-key");
        let store = LooseStore::new(root.clone());
        let k = key(4, 1);
        let body: Vec<u8> = (0..64 * 1024_u32)
            .map(|i| u8::try_from(i % 251).expect("byte"))
            .collect();
        std::thread::scope(|s| {
            for _ in 0..4 {
                // cost: a fixed number of threads, for this test.
                s.spawn(|| {
                    for _ in 0..50 {
                        store.put_loose(&k, &body);
                    }
                });
            }
        });
        assert_eq!(store.get_loose(&k).as_deref(), Some(&body[..]));
        let dir = store.path(&k);
        // cost: the entries of one shard.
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
        let store = LooseStore::new(root.clone());
        let k = key(9, 1);
        store.put_private(&k, b"code");
        let path = store.path(&k);
        let meta = std::fs::metadata(&path).expect("entry");
        assert_eq!(meta.mode() & 0o777, 0o600);
        let me = meta.uid();
        assert_eq!(store.get_private(&k, me).as_deref(), Some(&b"code"[..]));
        // Another owner, or a looser mode, is a miss.
        assert!(store.get_private(&k, me.wrapping_add(1)).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        assert!(store.get_private(&k, me).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        // A second link to the file is a miss.
        let other = root.join("other");
        std::fs::hard_link(&path, &other).expect("link");
        assert!(store.get_private(&k, me).is_none());
        std::fs::remove_file(&other).expect("unlink");
        assert!(store.get_private(&k, me).is_some());
        // A symbolic link at the entry's path is a miss, even to an entry
        // the reader owns.
        let k2 = key(9, 2);
        store.put_private(&k2, b"other code");
        std::fs::remove_file(&path).expect("remove");
        std::os::unix::fs::symlink(store.path(&k2), &path).expect("symlink");
        assert!(store.get_private(&k, me).is_none());
        // An ordinary entry, made with the default mode, is a miss too.
        let k3 = key(9, 3);
        store.put_loose(&k3, b"code");
        let loose = std::fs::metadata(store.path(&k3)).expect("entry");
        if loose.mode() & 0o777 != 0o600 {
            assert!(store.get_private(&k3, me).is_none());
        }
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }
}
