//! cost: O(1) per slot; the three standard streams bound validation and duplicate detection.
//! Resolve plain ids in the calling instance; no trait value crosses the ABI.
//! Validate all slots before claiming any resource. Width is fixed at three,
//! so duplicate detection and lookup do constant work per command.

use std::fs::File;
use std::io;
use std::sync::Arc;
use tokio::sync::Mutex;

use super::native;
use super::spawned::{self, Input, OUTPUT, Output, STDIN};
use super::streams::{Reader, Relays, Source, Writer};
use crate::abi::{Command, ProcessError, Stdio, StdioSource};
use crate::codec::{Dec, Enc, Wire as _, encode};
use crate::host::Host;
use crate::runtime::reactor::Done;

pub(crate) const STALE: &str = "stdio source is closed or already moved";

#[derive(Clone)]
enum Resource {
    File(Arc<File>),
    Input(Arc<Mutex<Option<Writer>>>),
    Output(Arc<Mutex<Option<Reader>>>),
}

/// The file that a native program holds itself (`OsProcess` in
/// `lib/std/process.hd`), which waits for this call: the host's own of it.
#[allow(unsafe_code)]
fn own_file(host: &Host, source: &StdioSource) -> Option<io::Result<File>> {
    let held = source.kind == 0 && source.id >> 32 == 1;
    if !held
        || !host.is_native_memory()
        || host.scope("FsRead").is_empty() && host.scope("FsWrite").is_empty()
    {
        return None;
    }
    #[cfg(unix)]
    {
        let number = i32::try_from(source.id & u64::from(u32::MAX)).ok()?;
        // SAFETY: the program closes the file only after this call.
        let file = unsafe { std::os::fd::BorrowedFd::borrow_raw(number) };
        Some(file.try_clone_to_owned().map(File::from))
    }
    #[cfg(not(unix))]
    None
}

/// What is sent of a command to the program that starts it for this host.
#[cfg(unix)]
pub(crate) enum Sent {
    /// It has no file of this host's.
    AsItIs,
    /// No child may have it: the encoded result.
    Refused(Enc),
    /// The command, whose files have the system's numbers, and those files, which
    /// the instance has no more.
    With(Vec<u8>, Vec<std::os::fd::OwnedFd>),
}

/// The command `bytes` for the program that starts it (`crate::served`), which
/// has the pipes of children, as `are_open` asks it, but not this host's files.
/// A command that is refused takes no file (`std-process.stdio.transfer`), so
/// one that has any is checked here, before that program checks it again.
///
/// cost: three streams at most, and one decoding of the command.
#[cfg(unix)]
pub(crate) fn send(
    host: &mut Host,
    bytes: &[u8],
    spawn: bool,
    are_open: impl FnOnce(&[i64]) -> hd_engine::Result<bool>,
) -> hd_engine::Result<Sent> {
    use std::os::fd::{AsRawFd as _, OwnedFd};
    let mut command = Command::dec(&mut Dec::new(bytes))?;
    if !spawn {
        // No other call gives its child an input.
        command.input = None;
    }
    let streams = |command: &Command| {
        let streams = [&command.input, &command.stdout, &command.stderr];
        streams.map(|to| match to {
            Some(Stdio::Handle { source }) => Some(source.clone()),
            _ => None,
        })
    };
    let sources: Vec<StdioSource> = streams(&command).into_iter().flatten().collect();
    if sources.iter().all(|source| source.kind != 0) {
        return Ok(Sent::AsItIs);
    }
    let refused = |message: &str| {
        let message = message.to_owned();
        Ok(Sent::Refused(native::failed(ProcessError::Other {
            message,
        })))
    };
    if let native::Start::Refused(encoded) = native::start(bytes, &host.grants, None)? {
        return Ok(Sent::Refused(encoded));
    }
    if spawn && let Some(why) = spawned::refused_input(&command) {
        return refused(why);
    }
    let pipes = sources.iter().filter(|source| source.kind != 0);
    let pipes: Vec<i64> = pipes.map(|pipe| pipe.id.cast_signed()).collect();
    if !pipes.is_empty() && !are_open(&pipes)? {
        return refused(STALE);
    }
    // Each file once, by its id.
    let mut files: Vec<(u64, OwnedFd)> = Vec::new();
    for source in sources.iter().filter(|source| source.kind == 0) {
        if files.iter().any(|(id, _)| *id == source.id) {
            continue;
        }
        let file = match (own_file(host, source), u32::try_from(source.id)) {
            (Some(file), _) => file.ok(),
            (None, Ok(id)) => {
                let open = crate::fs::file::stdio_source(host, id);
                open.and_then(|file| file.try_clone().ok())
            }
            (None, Err(_)) => None,
        };
        let Some(file) = file else {
            return refused(STALE);
        };
        files.push((source.id, file.into()));
    }
    for (id, _) in &files {
        // The program closes its own file when the child has it.
        if let Ok(id) = u32::try_from(*id) {
            crate::fs::file::claim_stdio_source(host, id);
        }
    }
    for to in [&mut command.input, &mut command.stdout, &mut command.stderr] {
        if let Some(Stdio::Handle { source }) = to
            && source.kind == 0
            && let Some((_, file)) = files.iter().find(|(id, _)| *id == source.id)
        {
            source.id = u64::from(file.as_raw_fd().cast_unsigned());
        }
    }
    let files = files.into_iter().map(|(_, file)| file).collect();
    Ok(Sent::With(encode(&command).into_bytes(), files))
}

pub(crate) struct Sources {
    slots: [Option<(StdioSource, Resource)>; 3],
}

#[derive(Default)]
pub(crate) struct Prepared {
    pub(crate) slots: [Option<File>; 3],
    pub(crate) relays: Relays,
}

impl Sources {
    pub(crate) fn claim(host: &mut Host, command: &Command, spawn: bool) -> Result<Self, String> {
        let requested = [
            if spawn { command.input.as_ref() } else { None },
            command.stdout.as_ref(),
            command.stderr.as_ref(),
        ];
        let mut slots = [None, None, None];
        for (index, destination) in requested.into_iter().enumerate() {
            let Some(Stdio::Handle { source }) = destination else {
                continue;
            };
            if let Some(file) = own_file(host, source) {
                let resource = Resource::File(Arc::new(file.map_err(|_| STALE.to_owned())?));
                slots[index] = Some((source.clone(), resource));
                continue;
            }
            let id = u32::try_from(source.id).map_err(|_| STALE.to_owned())?;
            let resource = match source.kind {
                0 => crate::fs::file::stdio_source(host, id).map(Resource::File),
                1 => host
                    .handles
                    .host::<Input>(id, STDIN)
                    .map(|input| Resource::Input(Arc::clone(&input.0))),
                2 => host
                    .handles
                    .host::<Output>(id, OUTPUT)
                    .map(|output| Resource::Output(Arc::clone(&output.0))),
                _ => None,
            }
            .ok_or_else(|| STALE.to_owned())?;
            slots[index] = Some((source.clone(), resource));
        }
        for (index, slot) in slots.iter().enumerate() {
            let Some((source, _)) = slot else { continue };
            if slots[..index]
                .iter()
                .flatten()
                .any(|(prior, _)| prior.kind == source.kind && prior.id == source.id)
            {
                continue;
            }
            // The program closes its own file when the child has it.
            let Ok(id) = u32::try_from(source.id) else {
                continue;
            };
            match source.kind {
                0 => crate::fs::file::claim_stdio_source(host, id),
                kind => {
                    let (name, interface) = if kind == 1 {
                        ("ChildStdin", STDIN)
                    } else {
                        ("ChildOutput", OUTPUT)
                    };
                    host.reactor.dispose_owned(spawned::owner(name, id), || {
                        Done::Fs(crate::codec::encode(&Err::<(), _>(
                            crate::abi::IoError::Closed,
                        )))
                    });
                    let _ = host.handles.release(id, interface);
                }
            }
        }
        Ok(Self { slots })
    }

    pub(crate) async fn prepare(self) -> io::Result<Prepared> {
        let mut prepared = Prepared::default();
        let mut keys: [Option<(u32, u64)>; 3] = [None, None, None];
        for (index, slot) in self.slots.into_iter().enumerate() {
            let Some((source, resource)) = slot else {
                continue;
            };
            let key = (source.kind, source.id);
            if let Some(prior) = keys[..index].iter().position(|prior| *prior == Some(key)) {
                prepared.slots[index] = prepared.slots[prior]
                    .as_ref()
                    .map(File::try_clone)
                    .transpose()?;
                keys[index] = Some(key);
                continue;
            }
            let file = match resource {
                Resource::File(file) => file.try_clone()?,
                Resource::Input(pipe) => {
                    let writer = pipe
                        .lock()
                        .await
                        .take()
                        .ok_or_else(|| io::Error::other(STALE))?;
                    match writer.into_source()? {
                        #[cfg(unix)]
                        Source::File(file) => file,
                        Source::Stream(writer) => prepared.relays.writer(writer)?,
                    }
                }
                Resource::Output(pipe) => {
                    let reader = pipe
                        .lock()
                        .await
                        .take()
                        .ok_or_else(|| io::Error::other(STALE))?;
                    match reader.into_source()? {
                        #[cfg(unix)]
                        Source::File(file) => file,
                        Source::Stream(reader) => prepared.relays.reader(reader)?,
                    }
                }
            };
            keys[index] = Some(key);
            prepared.slots[index] = Some(file);
        }
        Ok(prepared)
    }
}
