//! The machine code that the program `hd` makes and keeps for its next command
//! (`selfhost/src/native/pack.hd`), each program's in a file of its own under
//! `<root>/clpack/` (`docs/compiler/cache.md` §5.6), and the workspace's file locks. It
//! is no part of the packed store (`selfhost/src/cache/store.hd`), since the engine runs
//! what it holds: a file is written owner-only and read only when the reader owns it
//! alone. On Windows, that is the file's owner SID and DACL, in a directory checked the
//! same way ([`windows`], #2569).
//!
//! cost: a hit opens one file, and a write makes one and renames it. Nothing
//! here lists a directory; `hd cache gc` measures and removes the files
//! (`selfhost/src/cache/collect.hd`).

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use hd_base::Hash128;

#[cfg(any(windows, feature = "testing"))]
pub mod acl;
#[cfg(windows)]
pub mod windows;

/// The folder of the files below the cache's.
const FOLDER: &str = "clpack";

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
    /// DACL ([`windows`]).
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
    ) -> Option<Vec<u8>> {
        let path = self.path(key);
        let mut file = File::open(&path).ok()?;
        let meta = file.metadata().ok()?;
        if !accept(&path, &file, &meta) {
            return None;
        }
        let mut bytes = Vec::new();
        // Its reader may add a byte, and the read ends at once where there is room.
        bytes.reserve_exact(usize::try_from(meta.len()).unwrap_or(0) + 64);
        file.read_to_end(&mut bytes).ok()?;
        if stale(&meta) {
            mark_used(&path);
        }
        Some(bytes)
    }

    /// Publishes an entry by write-then-rename, the temporary file made by
    /// `create`. A failed publish is reported once and turns later puts
    /// off, so the run continues uncached (§5.4).
    pub fn publish(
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
    pub fn get_private(&self, key: &Hash128, owner: u32) -> Option<Vec<u8>> {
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
    ) -> Option<Vec<u8>> {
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

/// The entries of a store that only the running user can write.
pub struct PrivateCode {
    store: LooseStore,
    #[cfg(unix)]
    owner: u32,
    #[cfg(windows)]
    user: Vec<u8>,
}

impl PrivateCode {
    /// Those of `store`: none where the system or the directory does not keep others
    /// out.
    ///
    /// cost: on Windows, one directory open and ACL read.
    #[must_use]
    pub fn of(store: LooseStore) -> Option<PrivateCode> {
        #[cfg(unix)]
        {
            let owner = rustix::process::geteuid().as_raw();
            Some(PrivateCode { store, owner })
        }
        #[cfg(windows)]
        {
            let user = windows::user()?;
            let dir = store.root().join(FOLDER);
            windows::private_dir(&dir, &user).then_some(PrivateCode { store, user })
        }
        #[cfg(not(any(unix, windows)))]
        {
            drop(store);
            None
        }
    }

    /// cost: one read of a file.
    #[must_use]
    pub fn read(&self, key: &Hash128) -> Option<Vec<u8>> {
        #[cfg(unix)]
        {
            self.store.get_private(key, self.owner)
        }
        #[cfg(windows)]
        {
            let alone = |file: &File| windows::owned_alone(file, &self.user);
            self.store.get_private(key, alone)
        }
    }

    /// cost: one write of a file, and its rename.
    pub fn write(&self, key: &Hash128, bytes: &[u8]) {
        #[cfg(unix)]
        self.store.put_private(key, bytes);
        #[cfg(windows)]
        {
            let create = |tmp: &Path| windows::create_private(tmp, &self.user);
            self.store.put_private(key, bytes, create);
        }
    }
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

#[cfg(not(windows))]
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

/// Windows lets nobody read what another handle has locked, and a lock file says who has
/// it. So the lock is of one byte past the end, which a lock of the whole file, as an
/// older `hd` takes, still meets.
#[cfg(windows)]
impl LockFile {
    pub fn lock(&self) -> std::io::Result<()> {
        windows::lock_byte(&self.0, true, true).map_err(Into::into)
    }
    pub fn lock_shared(&self) -> std::io::Result<()> {
        windows::lock_byte(&self.0, false, true).map_err(Into::into)
    }
    pub fn try_lock(&self) -> Result<(), std::fs::TryLockError> {
        windows::lock_byte(&self.0, true, false)
    }
    pub fn try_lock_shared(&self) -> Result<(), std::fs::TryLockError> {
        windows::lock_byte(&self.0, false, false)
    }
    pub fn unlock(&self) -> std::io::Result<()> {
        windows::unlock_byte(&self.0)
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
        let _ = self.unlock();
    }
}
