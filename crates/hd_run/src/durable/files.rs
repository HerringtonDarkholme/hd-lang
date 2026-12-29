//! The file system of the process that runs a durable run, as the run's
//! engine asks for it (`selfhost/src/durable/machine.hd`, which says what
//! each request holds). Which file, in what order, and what a failure means
//! are the engine's to decide: here is one system call, or the few that
//! make one step durable, for each request.
//!
//! Files are created with mode `0600` and directories `0700`. A file sync is
//! `fdatasync` (`F_FULLFSYNC` on Apple platforms), and a directory sync is
//! `fsync` of the directory (none on Windows).
//!
//! The lock leaves the holder's pid readable. On Unix it is `flock`
//! through `hd_cache::LockFile`, which is advisory. A Windows lock is
//! mandatory: another handle cannot read the bytes it covers. So there
//! the lock covers one byte far past the pid, as SQLite locks bytes at
//! 1 GiB (`PENDING_BYTE`), not the file. Both belong to the open file,
//! so a second open in the same process is refused too, and both unlock
//! when they drop and when the process dies.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use hd_base::wire::{Reader, Writer};

/// The first byte of a request.
pub const EXISTS: u8 = 1;
pub const MAKE_DIR: u8 = 2;
pub const WRITE: u8 = 3;
pub const WRITE_PROGRAM: u8 = 4;
pub const READ: u8 = 5;
pub const READ_PROGRAM: u8 = 6;
pub const LIST: u8 = 7;
pub const RENAME: u8 = 8;
pub const SYNC_DIR: u8 = 9;
pub const OPEN: u8 = 10;
pub const READ_AT: u8 = 11;
pub const APPEND: u8 = 12;
pub const CUT: u8 = 13;
pub const LOCK: u8 = 14;
pub const CLOSE: u8 = 15;
/// A call of the program's host ([`super::Probe`]), which is not a
/// machine's.
pub const PROBE: u8 = 16;

/// What a durable run needs of the machine it runs on.
pub trait Machine: Send {
    /// The answer to `request`: empty for a success with nothing to say, or 0
    /// and what it says, or 1 and the error's text.
    fn serve(&mut self, request: &[u8]) -> Vec<u8>;

    /// The run's program: the bytes it starts from, or, once a resume has
    /// opened it, those it holds.
    fn program(&mut self) -> &mut Vec<u8>;
}

#[cfg(unix)]
type Lock = hd_cache::LockFile;
#[cfg(windows)]
type Lock = windows::ByteLock;

enum Held {
    File(File),
    /// Held for its drop, which gives it back.
    Lock(#[expect(dead_code, reason = "unlocks when it drops")] Lock),
}

/// The operating system's file system, and the run's program.
#[derive(Default)]
pub struct Files {
    program: Vec<u8>,
    /// By number; the place of a closed one is free. A run holds two.
    held: Vec<Option<Held>>,
}

/// An answer to an engine's request, from what a call gave.
#[must_use]
pub fn answer(done: io::Result<Vec<u8>>) -> Vec<u8> {
    match done {
        Ok(said) if said.is_empty() => said,
        Ok(said) => [&[0], &said[..]].concat(),
        Err(why) => [&[1], why.to_string().as_bytes()].concat(),
    }
}

impl Machine for Files {
    fn serve(&mut self, request: &[u8]) -> Vec<u8> {
        answer(self.done(request))
    }

    fn program(&mut self) -> &mut Vec<u8> {
        &mut self.program
    }
}

fn malformed() -> io::Error {
    io::Error::other("a durable run's request is malformed")
}

fn mode_0600(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

fn make_dir(path: &Path) -> io::Result<()> {
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut builder = builder;
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    builder.create(path)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    let mut file = mode_0600(&mut options).open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

/// On Windows, a no-op: NTFS logs a directory's changes in its metadata
/// journal, and a directory handle opened to read cannot be flushed. SQLite
/// skips the directory sync there too.
///
/// # Errors
/// Opening or syncing the directory failed on Unix.
pub fn sync_dir(path: &Path) -> io::Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    File::open(path)?.sync_all()
}

/// The lock of the file `path`, which then holds this process's id; none
/// while another holds it.
fn lock(path: &Path) -> io::Result<Option<Lock>> {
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
    (&*lock).write_all(std::process::id().to_string().as_bytes())?;
    Ok(Some(lock))
}

impl Files {
    fn done(&mut self, request: &[u8]) -> io::Result<Vec<u8>> {
        let mut r = Reader::new(request);
        let mut out = Writer::default();
        let op = r.u8();
        if matches!(op, READ_AT | APPEND | CUT | CLOSE) {
            let number = r.u32() as usize;
            if op == CLOSE {
                if let Some(held) = self.held.get_mut(number) {
                    *held = None;
                }
                return Ok(out.bytes);
            }
            let Some(Some(Held::File(file))) = self.held.get_mut(number) else {
                return Err(malformed());
            };
            match op {
                READ_AT => {
                    let (at, most) = (r.u64(), r.u64());
                    file.seek(SeekFrom::Start(at))?;
                    file.take(most).read_to_end(&mut out.bytes)?;
                }
                // The lock keeps every other writer away, so the end stays
                // where it is found.
                APPEND => {
                    file.seek(SeekFrom::End(0))?;
                    file.write_all(r.rest())?;
                    file.sync_data()?;
                }
                _ => {
                    file.set_len(r.u64())?;
                    file.sync_data()?;
                }
            }
            return if r.ok() {
                Ok(out.bytes)
            } else {
                Err(malformed())
            };
        }
        let path = Path::new(r.str());
        if !r.ok() {
            return Err(malformed());
        }
        match op {
            EXISTS => out.u8(path.exists().into()),
            MAKE_DIR => make_dir(path)?,
            WRITE => write(path, r.rest())?,
            WRITE_PROGRAM => write(path, &self.program)?,
            READ => return std::fs::read(path),
            READ_PROGRAM => {
                self.program = std::fs::read(path)?;
                out.hash(hd_base::hash128(&self.program));
            }
            // cost: one read of `.hd/runs`, only for `hd resume --list` or a
            // bare `hd resume`; O(the runs), never per call.
            LIST => {
                let names = std::fs::read_dir(path)?
                    .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                    .collect::<io::Result<Vec<_>>>()?;
                out.len_of(&names);
                for name in names {
                    out.str(&name);
                }
            }
            RENAME => std::fs::rename(path, r.str())?,
            SYNC_DIR => sync_dir(path)?,
            OPEN => {
                let file = OpenOptions::new().read(true).write(true).open(path)?;
                let len = file.metadata()?.len();
                out.u32(self.hold(Held::File(file)));
                out.u64(len);
            }
            LOCK => {
                if let Some(lock) = lock(path)? {
                    out.u32(self.hold(Held::Lock(lock)));
                }
            }
            _ => return Err(malformed()),
        }
        Ok(out.bytes)
    }

    /// The number of `held` from now on.
    ///
    /// cost: a look at each open file, two or three.
    fn hold(&mut self, held: Held) -> u32 {
        let free = self.held.iter().position(Option::is_none);
        let number = free.unwrap_or(self.held.len());
        if number == self.held.len() {
            self.held.push(None);
        }
        self.held[number] = Some(held);
        u32::try_from(number).unwrap_or(u32::MAX)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer that says nothing.
    const DONE: [u8; 0] = [];

    fn of(op: u8, path: &Path) -> Writer {
        let mut w = Writer { bytes: vec![op] };
        w.str(&path.to_string_lossy());
        w
    }

    fn at(op: u8, file: u32, rest: &[u8]) -> Vec<u8> {
        let mut w = Writer { bytes: vec![op] };
        w.u32(file);
        w.bytes.extend_from_slice(rest);
        w.bytes
    }

    #[test]
    fn a_file_grows_is_cut_and_is_read_in_parts() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let (run, file) = (dir.path().join("run"), dir.path().join("run/journal"));
        let mut files = Files::default();
        assert_eq!(files.serve(&of(MAKE_DIR, &run).bytes), DONE);
        assert_eq!(files.serve(&of(MAKE_DIR, &run).bytes)[0], 1);
        let mut write = of(WRITE, &file);
        write.bytes.extend_from_slice(b"head");
        assert_eq!(files.serve(&write.bytes), DONE);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&run)?.permissions().mode() & 0o777, 0o700);
            assert_eq!(
                std::fs::metadata(&file)?.permissions().mode() & 0o777,
                0o600
            );
        }
        let opened = files.serve(&of(OPEN, &file).bytes);
        let mut r = Reader::new(&opened);
        assert_eq!((r.u8(), r.u32(), r.u64()), (0, 0, 4));
        assert_eq!(files.serve(&at(APPEND, 0, b"tail")), DONE);
        let part = [2u64.to_le_bytes(), 4u64.to_le_bytes()].concat();
        assert_eq!(files.serve(&at(READ_AT, 0, &part)), b"\0adta");
        assert_eq!(files.serve(&at(CUT, 0, &3u64.to_le_bytes())), DONE);
        assert_eq!(files.serve(&at(APPEND, 0, b"x")), DONE);
        assert_eq!(files.serve(&at(CLOSE, 0, &[])), DONE);
        assert_eq!(files.serve(&at(APPEND, 0, b"x"))[0], 1);
        assert_eq!(std::fs::read(&file)?, b"heax");
        Ok(())
    }

    #[test]
    fn one_holder_has_a_lock_until_it_gives_it_back() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("lock");
        std::fs::write(&path, "123456789")?;
        let (mut one, mut other) = (Files::default(), Files::default());
        let lock = of(LOCK, &path).bytes;
        assert_eq!(one.serve(&lock), [0, 0, 0, 0, 0]);
        assert_eq!(
            std::fs::read_to_string(&path)?,
            std::process::id().to_string()
        );
        assert_eq!(other.serve(&lock), DONE);
        assert_eq!(one.serve(&at(CLOSE, 0, &[])), DONE);
        assert_eq!(other.serve(&lock), [0, 0, 0, 0, 0]);
        drop(other);
        assert_eq!(one.serve(&lock), [0, 0, 0, 0, 0]);
        Ok(())
    }
}
