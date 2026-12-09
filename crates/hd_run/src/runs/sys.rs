//! The operating system's [`Storage`]: the run directory's only platform
//! code. Files are created with mode `0600` and directories `0700`.
//! A file sync is `fdatasync` (`F_FULLFSYNC` on Apple platforms), and a
//! directory sync is `fsync` of the directory (none on Windows).
//!
//! The lock leaves the holder's pid readable. On Unix it is `flock`
//! through `hd_cache::LockFile`, which is advisory. A Windows lock is
//! mandatory: another handle cannot read the bytes it covers. So there
//! the lock covers one byte far past the pid, as SQLite locks bytes at
//! 1 GiB (`PENDING_BYTE`), not the file. Both belong to the open file,
//! so a second open in the same process is refused too, and both unlock
//! when they drop and when the process dies.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use super::{RunFile, Storage};

#[cfg(unix)]
type Lock = hd_cache::LockFile;
#[cfg(windows)]
type Lock = windows::ByteLock;

/// The operating system's file system.
#[derive(Clone, Copy, Debug, Default)]
pub struct Os;

impl Storage for Os {
    type File = File;
    type Lock = Lock;

    fn exists(&mut self, path: &Path) -> bool {
        path.exists()
    }

    fn create_dir(&mut self, path: &Path) -> io::Result<()> {
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            let mut builder = builder;
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder
        };
        builder.create(path)
    }

    fn create_file(&mut self, path: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.append(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)
    }

    fn open_file(&mut self, path: &Path) -> io::Result<File> {
        OpenOptions::new().append(true).open(path)
    }

    fn read(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    /// On Windows, a no-op: NTFS logs a directory's changes in its
    /// metadata journal, and a directory handle opened to read cannot be
    /// flushed. SQLite skips the directory sync there too.
    fn sync_dir(&mut self, path: &Path) -> io::Result<()> {
        if cfg!(windows) {
            return Ok(());
        }
        File::open(path)?.sync_all()
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn list_dir(&mut self, path: &Path) -> io::Result<Vec<String>> {
        // cost: one read of `.hd/runs`, only for `hd resume --list` or a
        // bare `hd resume`; O(the runs), never per call.
        std::fs::read_dir(path)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect()
    }

    fn try_lock(&mut self, path: &Path, pid: u32) -> io::Result<Option<Lock>> {
        let file = OpenOptions::new().write(true).open(path)?;
        #[cfg(unix)]
        let lock = {
            let lock = hd_cache::LockFile::from(file);
            match lock.try_lock() {
                Ok(()) => lock,
                Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        };
        #[cfg(windows)]
        let Some(lock) = windows::ByteLock::try_lock(file)? else {
            return Ok(None);
        };
        lock.set_len(0)?;
        (&*lock).write_all(pid.to_string().as_bytes())?;
        Ok(Some(lock))
    }
}

impl RunFile for File {
    fn truncate(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)
    }
}

/// The run's lock on Windows.
#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle as _;

    use windows_sys::Win32::Foundation::ERROR_LOCK_VIOLATION;
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, UnlockFileEx,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    /// The locked byte: past any pid, and past the end of the file, which
    /// Windows allows to lock.
    const BYTE: u64 = 1 << 30;

    /// An exclusive lock of [`BYTE`] of a file, held by its handle,
    /// released when it drops.
    pub struct ByteLock(File);

    fn at_byte() -> OVERLAPPED {
        let mut at = OVERLAPPED::default();
        #[expect(clippy::cast_possible_truncation, reason = "the halves of a u64")]
        {
            at.Anonymous.Anonymous.Offset = BYTE as u32;
            at.Anonymous.Anonymous.OffsetHigh = (BYTE >> 32) as u32;
        }
        at
    }

    impl ByteLock {
        /// Locks [`BYTE`] of `file`, or answers `None` when another handle
        /// holds it.
        pub fn try_lock(file: File) -> io::Result<Option<ByteLock>> {
            let mut at = at_byte();
            let flags = LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY;
            // SAFETY: the handle is open for the call, and `at` outlives it;
            // the handle is synchronous, so the call completes before it
            // returns.
            #[allow(unsafe_code)]
            let locked = unsafe { LockFileEx(file.as_raw_handle(), flags, 0, 1, 0, &raw mut at) };
            if locked != 0 {
                return Ok(Some(ByteLock(file)));
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                #[expect(clippy::cast_possible_wrap, reason = "a Win32 error code")]
                Some(code) if code == ERROR_LOCK_VIOLATION as i32 => Ok(None),
                _ => Err(error),
            }
        }
    }

    impl std::ops::Deref for ByteLock {
        type Target = File;
        fn deref(&self) -> &File {
            &self.0
        }
    }

    impl Drop for ByteLock {
        /// Unlocks before the close, which alone releases the lock only
        /// when the system gets to it.
        fn drop(&mut self) {
            let mut at = at_byte();
            // SAFETY: as in `try_lock`.
            #[allow(unsafe_code)]
            let _ = unsafe { UnlockFileEx(self.0.as_raw_handle(), 0, 1, 0, &raw mut at) };
        }
    }
}
