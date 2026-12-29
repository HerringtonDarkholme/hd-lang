//! `FsRead.open` and the `std.fs.File` it returns
//! (`std-fs.open.decl`), and `FsWrite.create` and the `std.fs.FileWriter`
//! it returns (`std-fs.create.decl`). An open file lives in the instance's
//! handle registry (`native::Handles`) under [`FILE`], or [`FILE_WRITER`]
//! for a writer, so its number is checked in O(1) and never issued twice. Each `File.read` is one read of
//! at most `max` bytes: a regular file's runs inline on the program
//! thread, as `read_bytes` does; a special file's (a FIFO, a device) runs
//! on the blocking pool, so a slow writer never blocks other tasks
//! (`std-fs.special-file`). `File.dispose`, which a `using!` binding
//! calls, drops the file, which closes it (`std-fs.open.dispose-access`); the
//! number is dead from then on, so a later call through an alias is
//! `Closed`.
//!
//! A special file's read is an operation the file owns in the reactor
//! (`offload_for`), so a dispose completes every read still pending on it,
//! or answered and not yet taken, with `Closed` and drops what the read
//! got (`std-io.read.pending-closed`), as a socket's close does
//! (`net::ops::dispose`). The blocking `read` itself cannot be cancelled:
//! its thread holds the file until the OS read returns, at the writer's
//! next bytes or its close, and the descriptor closes then. Go does the
//! same for a FIFO on macOS, whose kqueue never reports a writer's close
//! (golang/go#24164), and Deno and libuv read files on a blocking pool
//! too. A readiness-driven read (Go's poller on Linux) would close the
//! descriptor at once, but would never see a FIFO's end on macOS.
//!
//! A `FileWriter.write` writes its whole chunk, inline for a regular file
//! and on the blocking pool for a special one, whose pending write a
//! dispose ends with `Closed` as it ends a read. `flush` has nothing to
//! do: a write returns once the OS has every byte, as Rust's `File` does.
//!
//! Cost: one host call and one `read` system call per chunk, and
//! O(min(max, the bytes left)) memory; nothing reads the whole file. A
//! write is one host call and `write_all`'s system calls for its chunk.
//! A dispose is O(the instance's pending operations), as a socket's is.

use std::io::{Read as _, Seek as _, Write as _};
use std::sync::Arc;

use hd_engine::{Caller, Val};

use crate::abi::{EntryKind, File, FileTimes, FileWriter, FsError, Id, IoError, SeekFrom};
use crate::codec::{Dec, Enc, Wire, encode};
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, Stop, bytes, int_arg, usize_arg};
use crate::runtime::native_io::io_error;
use crate::runtime::reactor::{Done, Owner};

/// The handle registry interface of an open file: a host number above
/// every contract's interfaces, which count from 0.
pub(crate) const FILE: u32 = u32::MAX;

/// The handle registry interface of a file open for writing, below
/// [`FILE`], so a reader's number is never a writer's.
pub(crate) const FILE_WRITER: u32 = u32::MAX - 1;

/// What a file was opened for, and so the interface its number lives under.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// `FsRead.open`: a `File`.
    Read,
    /// `FsWrite.create`: a `FileWriter`.
    Write,
    /// `FsWrite.open_options` returns `File` in its readable/writable mode.
    Options { read: bool, write: bool },
}

impl Access {
    fn interface(self) -> u32 {
        match self {
            Self::Read | Self::Options { .. } => FILE,
            Self::Write => FILE_WRITER,
        }
    }
}

/// The most bytes one read of a special file asks of the OS: the buffer
/// a pipe or device read fills at once, as `net::CHUNK` is for a socket.
/// A shorter chunk is a valid `read!` result (`std-io.read.at-most`).
const SPECIAL_CHUNK: usize = crate::net::CHUNK;

/// An open file and whether it is special.
struct Open {
    path: String,
    kind: Option<EntryKind>,
    file: Arc<std::fs::File>,
    special: bool,
    readable: bool,
    writable: bool,
}

/// The `Result[File, FsError]` of an `open`, or the
/// `Result[FileWriter?, FsError]` of a `create`: `file` gets its number.
pub(crate) fn issue(
    host: &mut Host,
    opened: Result<std::fs::File, Enc>,
    special: bool,
    access: Access,
    path: String,
) -> Enc {
    let file = match opened {
        Ok(file) => file,
        Err(encoded) => return encoded,
    };
    // An inode's kind is immutable. Cache successful classification, not
    // errors, so seek rejects non-files at call time without another stat.
    let kind = file
        .metadata()
        .ok()
        .map(|m| super::sandbox::Stat::from(m).kind);
    let value = Box::new(Open {
        path,
        kind,
        file: Arc::new(file),
        special,
        readable: matches!(access, Access::Read | Access::Options { read: true, .. }),
        writable: matches!(access, Access::Write | Access::Options { write: true, .. }),
    });
    match (host.handles.insert_host(access.interface(), value), access) {
        (Ok(number), Access::Read | Access::Options { .. }) => encode(&Ok::<File, FsError>(
            crate::codec::Handle(u64::from(number)),
        )),
        // A host `create` always has its handle: `.Some`.
        (Ok(number), Access::Write) => encode(&Ok::<Option<FileWriter>, FsError>(Some(
            crate::codec::Handle(u64::from(number)),
        ))),
        (Err(error), _) => encode(&Err::<File, _>(FsError::Other { message: error.0 })),
    }
}

/// A `File.read`, `File.read_at`, `File.size`, `File.dispose`, `FileWriter.write`, `FileWriter.flush`
/// or `FileWriter.dispose` `.start`, or a read's or a write's `.finish`.
pub(crate) fn call(
    id: Id,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::Read(read) => Ok(Ret::encoded(chunk(read))),
            // A special file's write, or the `Closed` of a read or a
            // write its file's dispose ended.
            Done::Fs(encoded) => Ok(Ret::encoded(encoded)),
            _ => Err(not_completed()),
        };
    }
    let access = match id {
        Id::FsWriteFileWriterWrite | Id::FsWriteFileWriterFlush | Id::FsWriteFileWriterDispose => {
            Access::Write
        }
        _ => Access::Read,
    };
    let number = u32::try_from(int_arg(params, 0)?).unwrap_or(0);
    if id == Id::FsReadFileHostHandle {
        return Ok(Ret::encoded(encode(&Some(u64::from(number)))));
    }
    // The chunk a write takes, from the exchange buffer, before the host
    // is borrowed.
    let written = match id {
        Id::FsWriteFileWriterWrite | Id::FsReadFileWrite => {
            let encoded = bytes(caller, usize_arg(params, 1)?)?;
            Vec::<u8>::dec(&mut Dec::new(&encoded))?
        }
        _ => Vec::new(),
    };
    let seek_from = if id == Id::FsReadFileSeek {
        let encoded = bytes(caller, usize_arg(params, 1)?)?;
        Some(SeekFrom::dec(&mut Dec::new(&encoded))?)
    } else {
        None
    };
    let times = if id == Id::FsReadFileSetTimes {
        let encoded = bytes(caller, usize_arg(params, 1)?)?;
        Some(FileTimes::dec(&mut Dec::new(&encoded))?)
    } else {
        None
    };
    let host = caller.data_mut();
    // A durable run syncs a regular file after each change through its
    // handle (`super::durable`).
    let durable = host.durable.is_some();
    // A number that is not live was disposed: only unchecked code makes
    // one this instance never issued. Disposing it again does nothing.
    let open = host.handles.host::<Open>(number, access.interface());
    if matches!(id, Id::FsReadFileDispose | Id::FsWriteFileWriterDispose) {
        if let Some(open) = open {
            if open.special {
                host.reactor.dispose_owned(owner(number, access), || {
                    Done::Fs(encode(&Err::<Vec<u8>, _>(IoError::Closed)))
                });
            }
            host.handles
                .release(number, access.interface())
                .map_err(|error| Stop::Contract(error.0))?;
        }
        return Ret::ready(Enc::default());
    }
    let Some(open) = open else {
        return Ret::ready(encode(&Err::<Vec<u8>, _>(IoError::Closed)));
    };
    if let Some(times) = times {
        if !open.writable {
            return Ret::ready(encode(&Err::<(), _>(IoError::Other {
                message: "file was not opened for writing".into(),
            })));
        }
        let result = set_times(&open.file, times);
        return Ret::ready(encode(
            &result.map_err(|error| io_error(&error, error.to_string())),
        ));
    }
    if let Some(from) = seek_from {
        let kind = match &open.kind {
            Some(kind) => kind.clone(),
            None => match open.file.metadata() {
                Ok(metadata) => super::sandbox::Stat::from(metadata).kind,
                Err(error) => {
                    return Ret::ready(encode(&Err::<u64, _>(io_error(&error, error.to_string()))));
                }
            },
        };
        if !matches!(kind, EntryKind::File) {
            return Ret::ready(encode(&Err::<u64, _>(IoError::Other {
                message: format!("seek requires a regular File, got {kind:?}"),
            })));
        }
        let from = match from {
            SeekFrom::Start { position } => std::io::SeekFrom::Start(position),
            SeekFrom::End { offset } => std::io::SeekFrom::End(offset),
            SeekFrom::Current { offset } => std::io::SeekFrom::Current(offset),
        };
        let result = (&*open.file).seek(from);
        return Ret::ready(encode(
            &result.map_err(|error| io_error(&error, error.to_string())),
        ));
    }
    if id == Id::FsReadFileMetadata {
        // cap-primitives queries this open handle directly and supplies
        // Windows identity too; no pathname lookup, reopen or fd clone.
        let result = cap_std::fs::Metadata::from_file(&open.file)
            .map(super::sandbox::Stat::from)
            .map(|stat| super::api::entry(&open.path, &stat));
        return Ret::ready(encode(
            &result.map_err(|error| io_error(&error, error.to_string())),
        ));
    }
    if matches!(
        id,
        Id::FsReadFileSetLen | Id::FsReadFileSyncAll | Id::FsReadFileSyncData
    ) {
        if !open.writable {
            return Ret::ready(encode(&Err::<(), _>(IoError::Other {
                message: "file was not opened for writing".into(),
            })));
        }
        let result = match id {
            // Scalar i64 carries the complete u64 wire bit pattern.
            Id::FsReadFileSetLen => open
                .file
                .set_len(int_arg(params, 1)?.cast_unsigned())
                .and_then(|()| {
                    if durable && !open.special {
                        super::durable::handle(&open.file, &open.path)
                    } else {
                        Ok(())
                    }
                }),
            Id::FsReadFileSyncAll => open.file.sync_all(),
            Id::FsReadFileSyncData => open.file.sync_data(),
            _ => unreachable!("ruled out: the enclosing matches admits only these methods"),
        };
        return Ret::ready(encode(
            &result.map_err(|error| io_error(&error, error.to_string())),
        ));
    }
    if matches!(id, Id::FsWriteFileWriterFlush | Id::FsReadFileFlush) {
        return Ret::ready(encode(&Ok::<(), IoError>(())));
    }
    if matches!(id, Id::FsWriteFileWriterWrite | Id::FsReadFileWrite) {
        if !open.writable {
            return Ret::ready(encode(&Err::<(), _>(IoError::Other {
                message: "file was not opened for writing".into(),
            })));
        }
        let (file, special) = (Arc::clone(&open.file), open.special);
        let synced = (durable && !special).then(|| open.path.clone());
        return write(host, number, (file, special, synced), written, access);
    }
    if matches!(id, Id::FsReadFileRead | Id::FsReadFileReadAt) && !open.readable {
        return Ret::ready(encode(&Err::<Vec<u8>, _>(IoError::Other {
            message: "file was not opened for reading".into(),
        })));
    }
    // A positional read and the size answer inline, special file or not:
    // a pipe or device has neither, and its error comes back at once.
    if id == Id::FsReadFileReadAt {
        let offset = u64::try_from(int_arg(params, 1)?).unwrap_or(u64::MAX);
        let max = usize_arg(params, 2)?;
        return Ret::ready(chunk(read_at(&open.file, offset, max)));
    }
    if id == Id::FsReadFileSize {
        let size = open.file.metadata().map(|meta| meta.len());
        return Ret::ready(encode(
            &size.map_err(|error| io_error(&error, format!("size: {error}"))),
        ));
    }
    let max = usize_arg(params, 1)?;
    let (file, special) = (Arc::clone(&open.file), open.special);
    if !special {
        return Ret::ready(chunk(read_regular(&file, max)));
    }
    let work = async move {
        let read = tokio::task::spawn_blocking(move || read_once(&file, max)).await;
        Done::Read(read.unwrap_or_else(|error| Err(std::io::Error::other(error.to_string()))))
    };
    pending(
        host.reactor
            .offload_for(Some(owner(number, Access::Read)), work),
        |error| {
            encode(&Err::<Vec<u8>, _>(IoError::Other {
                message: error.to_owned(),
            }))
        },
    )
}

/// `FileWriter.write` of `chunk` to the open file `number`: inline for a
/// regular file; on the blocking pool for a special one, which a reader
/// may leave full.
/// `synced` is the path of a regular file a durable run syncs after the
/// write.
fn write(
    host: &mut Host,
    number: u32,
    (file, special, synced): (Arc<std::fs::File>, bool, Option<String>),
    chunk: Vec<u8>,
    access: Access,
) -> hd_engine::Result<Ret> {
    if !special {
        let result = (&*file).write_all(&chunk).and_then(|()| match &synced {
            Some(path) => super::durable::handle(&file, path),
            None => Ok(()),
        });
        return Ret::ready(wrote(result));
    }
    let work = async move {
        let result = tokio::task::spawn_blocking(move || (&*file).write_all(&chunk)).await;
        Done::Fs(wrote(result.unwrap_or_else(|error| {
            Err(std::io::Error::other(error.to_string()))
        })))
    };
    pending(
        host.reactor.offload_for(Some(owner(number, access)), work),
        |error| {
            encode(&Err::<(), _>(IoError::Other {
                message: error.to_owned(),
            }))
        },
    )
}

/// `Result[void, IoError]` of a write.
fn wrote(result: std::io::Result<()>) -> Enc {
    encode(&result.map_err(|error| io_error(&error, format!("write: {error}"))))
}

/// The reactor owner of the reads or writes pending on the open file
/// `number`.
fn owner(number: u32, access: Access) -> Owner {
    match access {
        Access::Read | Access::Options { .. } => ("File", i64::from(number)),
        Access::Write => ("FileWriter", i64::from(number)),
    }
}

/// A regular file's next bytes, at most `max`: all that are left when
/// fewer, so a short chunk means the end is next. The buffer grows with
/// what is read, never to `max` ahead of it.
fn read_regular(file: &std::fs::File, max: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(max.min(SPECIAL_CHUNK));
    let limit = u64::try_from(max).unwrap_or(u64::MAX);
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// One read of a special file: the bytes it has now, at most `max`, or
/// none at its end.
fn read_once(file: &std::fs::File, max: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0; max.min(SPECIAL_CHUNK)];
    let n = loop {
        match (&*file).read(&mut bytes) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            result => break result?,
        }
    };
    bytes.truncate(n);
    Ok(bytes)
}

/// The most bytes one positioned read asks of the OS, so a large `max`
/// near the end of a file never allocates past what the file holds by
/// more than this.
const READ_AT_STEP: usize = 1 << 20;

/// `File.read_at`: at most `max` bytes from `offset`, fewer only at the
/// end, with `pread` on POSIX (`std-fs.open.read-at`); the file's position
/// stays, so a `File.read` after it continues where it was.
/// Cost: ceil(n / `READ_AT_STEP`) system calls for the n bytes read.
fn read_at(file: &std::fs::File, offset: u64, max: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while bytes.len() < max {
        let start = bytes.len();
        bytes.resize(start + (max - start).min(READ_AT_STEP), 0);
        let at = offset.saturating_add(start as u64);
        let n = loop {
            match positioned(file, &mut bytes[start..], at) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                result => break result?,
            }
        };
        bytes.truncate(start + n);
        if n == 0 {
            break;
        }
    }
    Ok(bytes)
}

#[cfg(unix)]
fn positioned(file: &std::fs::File, buffer: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buffer, at)
}

/// Windows' positioned read moves the file pointer, so it is put back:
/// a `File.read` after a `File.read_at` continues where it was.
#[cfg(windows)]
fn positioned(file: &std::fs::File, buffer: &mut [u8], at: u64) -> std::io::Result<usize> {
    use std::io::Seek as _;
    let mut handle = file;
    let position = handle.stream_position()?;
    let read = std::os::windows::fs::FileExt::seek_read(file, buffer, at);
    handle.seek(std::io::SeekFrom::Start(position))?;
    read
}

/// `Result[List[u8], IoError]` of a read.
fn chunk(read: std::io::Result<Vec<u8>>) -> Enc {
    encode(&read.map_err(|error| io_error(&error, format!("read: {error}"))))
}

// Rust FileTimes preserves each unset field. Convert canonical seconds and
// nanoseconds with checked SystemTime arithmetic on every platform.
fn set_times(file: &std::fs::File, times: FileTimes) -> std::io::Result<()> {
    fn time(stamp: &crate::abi::Timestamp) -> std::io::Result<std::time::SystemTime> {
        crate::time::parts_system(stamp.seconds, stamp.nanos).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "timestamp exceeds the host time range",
            )
        })
    }
    if times.accessed.is_none() && times.modified.is_none() {
        return Ok(());
    }
    let mut selected = std::fs::FileTimes::new();
    if let Some(stamp) = times.accessed {
        selected = selected.set_accessed(time(&stamp)?);
    }
    if let Some(stamp) = times.modified {
        selected = selected.set_modified(time(&stamp)?);
    }
    file.set_times(selected)
}

/// Borrow the already-open resource for process routing without reopening its
/// path or changing its cursor. Claim happens only after every slot is valid.
pub(crate) fn stdio_source(host: &mut Host, number: u32) -> Option<Arc<std::fs::File>> {
    host.handles
        .host::<Open>(number, FILE)
        .map(|open| Arc::clone(&open.file))
}

pub(crate) fn claim_stdio_source(host: &mut Host, number: u32) {
    host.reactor.dispose_owned(owner(number, Access::Read), || {
        Done::Fs(encode(&Err::<Vec<u8>, _>(IoError::Closed)))
    });
    let _ = host.handles.release(number, FILE);
}
