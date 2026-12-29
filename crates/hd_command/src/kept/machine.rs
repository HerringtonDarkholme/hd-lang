//! What the `cache` stage asks of the system (`selfhost/src/cache/machine.hd`
//! lists the questions): file calls, locks, the clock and random numbers. It
//! decides nothing.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hd_base::HashMap;
use hd_base::wire::{Reader, Writer};
use hd_cache::{EntryKind, LockFile};

use super::{Waiting, read_locked};

/// A file's writes are put together up to so many bytes.
const BUFFER: usize = 256 << 10;

pub(super) struct Machine {
    open: HashMap<u64, Open>,
    next: u64,
    waiting: Arc<RwLock<Waiting>>,
}

enum Open {
    Data(Data),
    Lock(LockFile),
}

struct Data {
    file: Arc<File>,
    /// Written, and not in the file yet.
    buffer: Vec<u8>,
}

impl Data {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.buffer.len() + bytes.len() > BUFFER {
            self.flush()?;
        }
        if bytes.len() > BUFFER {
            return (&*self.file).write_all(bytes);
        }
        self.buffer.extend_from_slice(bytes);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        let written = (&*self.file).write_all(&self.buffer);
        self.buffer.clear();
        written
    }
}

fn missing(what: &str) -> io::Error {
    io::Error::new(ErrorKind::NotFound, format!("the cache has no such {what}"))
}

/// A refusal, by the numbers of `machine.hd`'s `Refusal`.
fn refused(error: &io::Error) -> Vec<u8> {
    let mut out = Writer::default();
    out.u8(match error.kind() {
        ErrorKind::NotFound => 1,
        ErrorKind::PermissionDenied => 2,
        ErrorKind::AlreadyExists => 3,
        _ => 4,
    });
    out.str(&error.to_string());
    out.bytes
}

fn put_entry(out: &mut Writer, meta: &std::fs::Metadata) {
    let kind = meta.file_type();
    out.u8(if kind.is_file() {
        0
    } else if kind.is_dir() {
        1
    } else {
        2
    });
    out.u64(meta.len());
    let modified = meta.modified().ok();
    out.u8(modified.is_some().into());
    out.u64(modified.map_or(0, milliseconds));
}

fn milliseconds(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

impl Machine {
    pub(super) fn new(waiting: Arc<RwLock<Waiting>>) -> Machine {
        Machine {
            open: HashMap::default(),
            next: 1,
            waiting,
        }
    }

    /// The open file `number`.
    pub(super) fn file(&self, number: u64) -> Option<Arc<File>> {
        match self.open.get(&number)? {
            Open::Data(data) => Some(Arc::clone(&data.file)),
            Open::Lock(_) => None,
        }
    }

    pub(super) fn answer(&mut self, question: &[u8]) -> Vec<u8> {
        let mut out = Writer::default();
        out.u8(0);
        match self.does(&mut Reader::new(question), &mut out) {
            Ok(()) => out.bytes,
            Err(error) => refused(&error),
        }
    }

    fn does(&mut self, r: &mut Reader<'_>, out: &mut Writer) -> io::Result<()> {
        match r.u8() {
            b'o' => {
                let (path, how) = (r.str(), r.u8());
                self.opened(out, options(how).open(path)?);
            }
            b'O' => self.opened(out, File::open(r.str())?),
            b's' => match std::fs::symlink_metadata(r.str()) {
                Ok(meta) => {
                    out.u8(1);
                    put_entry(out, &meta);
                }
                Err(error) if error.kind() == ErrorKind::NotFound => out.u8(0),
                Err(error) => return Err(error),
            },
            b'l' => list(Path::new(r.str()), out)?,
            b'd' => std::fs::create_dir_all(r.str())?,
            b'u' => std::fs::remove_file(r.str())?,
            b'D' => std::fs::remove_dir(r.str())?,
            b'r' => {
                let from = r.str();
                std::fs::rename(from, r.str())?;
            }
            b'L' => {
                let file = lockable(true).open(r.str())?;
                self.locks(out, file);
            }
            b'E' => match lockable(false).open(r.str()) {
                Ok(file) => {
                    out.u8(1);
                    self.locks(out, file);
                }
                Err(error) if error.kind() == ErrorKind::NotFound => out.u8(0),
                Err(error) => return Err(error),
            },
            b'x' => {
                let closed = self.open.remove(&r.u64());
                if let Some(Open::Data(mut data)) = closed {
                    data.flush()?;
                }
            }
            b'N' => out.u64(milliseconds(SystemTime::now())),
            b'Q' => {
                let mut bytes = [0; 8];
                getrandom::fill(&mut bytes).map_err(io::Error::other)?;
                out.u64(u64::from_le_bytes(bytes));
            }
            b'Z' => std::thread::sleep(Duration::from_millis(r.u64())),
            letter @ (b'T' | b'U' | b'R' | b'P') => self.lock(letter, r, out)?,
            letter => self.data(letter, r, out)?,
        }
        Ok(())
    }

    /// A question about an open file.
    fn data(&mut self, letter: u8, r: &mut Reader<'_>, out: &mut Writer) -> io::Result<()> {
        let Some(Open::Data(data)) = self.open.get_mut(&r.u64()) else {
            return Err(missing("file"));
        };
        if letter == b'w' {
            return data.write(r.rest());
        }
        if letter == b'c' {
            let kind = r.u32() as usize;
            let kind = *EntryKind::ALL.get(kind).ok_or_else(|| missing("kind"))?;
            let entry = (kind, r.hash());
            // The lock is not held while the disk writes.
            let bytes = read_locked(&self.waiting)
                .entries
                .get(&entry)
                .map(|pending| Arc::clone(&pending.bytes))
                .ok_or_else(|| missing("entry"))?;
            out.u64(bytes.len() as u64);
            return data.write(&bytes);
        }
        data.flush()?;
        let mut file = &*data.file;
        match letter {
            b'f' => {}
            b'a' => {
                let (at, len) = (r.u64(), r.u64());
                let len = usize::try_from(len).map_err(io::Error::other)?;
                let start = out.bytes.len();
                out.bytes.resize(start + len, 0);
                let read = read_at(file, &mut out.bytes[start..], at)?;
                out.bytes.truncate(start + read);
            }
            b'k' => {
                file.seek(SeekFrom::Start(r.u64()))?;
            }
            b'n' => file.set_len(r.u64())?,
            b'm' => put_entry(out, &file.metadata()?),
            b't' => file.set_modified(UNIX_EPOCH + Duration::from_millis(r.u64()))?,
            letter => return Err(missing(&format!("question: {}", char::from(letter)))),
        }
        Ok(())
    }

    /// A question about an open lock.
    fn lock(&mut self, letter: u8, r: &mut Reader<'_>, out: &mut Writer) -> io::Result<()> {
        let Some(Open::Lock(lock)) = self.open.get_mut(&r.u64()) else {
            return Err(missing("lock"));
        };
        match letter {
            b'T' => {
                let taken = if r.u8() == 1 {
                    lock.try_lock_shared()
                } else {
                    lock.try_lock()
                };
                out.u8(match taken {
                    Ok(()) => 1,
                    Err(TryLockError::WouldBlock) => 0,
                    Err(TryLockError::Error(error)) => return Err(error),
                });
            }
            b'U' => lock.unlock()?,
            b'R' => {
                lock.rewind()?;
                lock.read_to_end(&mut out.bytes)?;
            }
            _ => {
                lock.set_len(0)?;
                lock.rewind()?;
                lock.write_all(r.rest())?;
            }
        }
        Ok(())
    }

    fn opened(&mut self, out: &mut Writer, file: File) {
        let (file, buffer) = (Arc::new(file), Vec::new());
        self.add(out, Open::Data(Data { file, buffer }));
    }

    fn locks(&mut self, out: &mut Writer, file: File) {
        self.add(out, Open::Lock(file.into()));
    }

    fn add(&mut self, out: &mut Writer, open: Open) {
        out.u64(self.next);
        self.open.insert(self.next, open);
        self.next += 1;
    }
}

/// `How` of `selfhost/src/cache/locks.hd`, by number.
fn options(how: u8) -> OpenOptions {
    let mut options = File::options();
    match how {
        0 => options.write(true),
        1 => options.read(true).write(true).create(true).truncate(false),
        2 => options.read(true).write(true).create_new(true),
        3 => options.append(true).create(true),
        _ => options.write(true).create(true).truncate(true),
    };
    options
}

fn lockable(create: bool) -> OpenOptions {
    let mut options = File::options();
    options
        .read(true)
        .write(true)
        .create(create)
        .truncate(false);
    options
}

/// cost: one listing of the directory, and one `stat` for each file in it.
fn list(directory: &Path, out: &mut Writer) -> io::Result<()> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        // The cache writes no other name, and a file may go meanwhile.
        let (Ok(name), Ok(meta)) = (entry.file_name().into_string(), entry.metadata()) else {
            continue;
        };
        found.push((name, meta));
    }
    out.len_of(&found);
    for (name, meta) in &found {
        out.str(name);
        put_entry(out, meta);
    }
    Ok(())
}

/// One read at `at`, which moves no cursor that another thread uses.
#[cfg(unix)]
fn read_once(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buffer, at)
}

#[cfg(windows)]
fn read_once(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buffer, at)
}

/// Fills `buffer` from `at` on, or until the file ends.
pub(super) fn read_at(file: &File, buffer: &mut [u8], mut at: u64) -> io::Result<usize> {
    let mut read = 0;
    while read < buffer.len() {
        match read_once(file, &mut buffer[read..], at) {
            Ok(0) => break,
            Ok(n) => {
                read += n;
                at += n as u64;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            // Windows says so at the file's end.
            Err(error) if cfg!(windows) && error.raw_os_error() == Some(38) => break,
            Err(error) => return Err(error),
        }
    }
    Ok(read)
}

/// The `len` bytes of `file` from `at` on.
pub(super) fn read_exact_at(file: &File, len: usize, at: u64) -> io::Result<Arc<[u8]>> {
    let mut bytes: Arc<[u8]> = std::iter::repeat_n(0, len).collect();
    // ruled out: nobody else has it yet.
    let buffer = Arc::get_mut(&mut bytes).expect("new bytes");
    if read_at(file, buffer, at)? < len {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}
