//! The operating system's [`Storage`]: the run directory's only platform
//! code. Files are created with mode `0600` and directories `0700`.
//! A file sync is `fdatasync` (`F_FULLFSYNC` on Apple platforms), and a
//! directory sync is `fsync` of the directory (none on Windows). The lock
//! is the OS's advisory file lock through `hd_cache::LockFile`, which
//! unlocks when it drops, so a killed process never keeps it.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use hd_cache::LockFile;

use super::{RunFile, Storage};

/// The operating system's file system.
#[derive(Clone, Copy, Debug, Default)]
pub struct Os;

impl Storage for Os {
    type File = File;
    type Lock = LockFile;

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

    fn try_lock(&mut self, path: &Path, pid: u32) -> io::Result<Option<LockFile>> {
        let lock = LockFile::from(OpenOptions::new().write(true).open(path)?);
        match lock.try_lock() {
            Ok(()) => {
                lock.set_len(0)?;
                (&*lock).write_all(pid.to_string().as_bytes())?;
                Ok(Some(lock))
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

impl RunFile for File {
    fn truncate(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)
    }
}
