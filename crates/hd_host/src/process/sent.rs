//! A command on its way to the program that starts it for this host (`crate::served`).

use std::io;
use std::os::fd::{AsRawFd as _, BorrowedFd, OwnedFd};

use super::command::{self, Accepted, Checked, failed};
use crate::abi::{Command, ProcessError, Stdio, StdioSource};
use crate::codec::{Dec, Enc, Wire as _, encode};
use crate::host::Host;

/// What is sent of a command.
pub(crate) enum Sent {
    /// No child may have it: the encoded result.
    Refused(Enc),
    /// The command, whose files have the system's numbers, and those files, which the
    /// instance has no more.
    Command(Vec<u8>, Vec<OwnedFd>),
}

/// The file that a native program holds itself (`OsProcess` in
/// `lib/std/process.hd`), which waits for this call: the host's own of it.
#[allow(unsafe_code)]
fn own_file(host: &Host, source: &StdioSource) -> Option<io::Result<OwnedFd>> {
    let held = source.kind == 0 && source.id >> 32 == 1;
    if !held
        || !host.is_native_memory()
        || host.scope("FsRead").is_empty() && host.scope("FsWrite").is_empty()
    {
        return None;
    }
    let number = i32::try_from(source.id & u64::from(u32::MAX)).ok()?;
    // SAFETY: the program closes the file only after this call.
    let file = unsafe { BorrowedFd::borrow_raw(number) };
    Some(file.try_clone_to_owned())
}

/// The command `bytes` for the program that starts it, with the name that its output
/// has if that is not the program's (`std.served_internal`). That program has the pipes
/// of children, as `are_open` asks it, but not this host's files, nor what a test case
/// may start. So a command with either is checked here, before that program checks it
/// again; one that is refused takes no file (`std-process.stdio.transfer`).
///
/// cost: three streams at most, and one decoding of the command.
pub(crate) fn send(
    host: &mut Host,
    bytes: &[u8],
    spawn: bool,
    are_open: impl FnOnce(&[i64]) -> hd_engine::Result<bool>,
) -> hd_engine::Result<Sent> {
    let mut command = Command::dec(&mut Dec::new(bytes))?;
    if !spawn {
        // No other call gives its child an input.
        command.input = None;
    }
    let streams = [&command.input, &command.stdout, &command.stderr];
    let sources: Vec<StdioSource> = streams
        .into_iter()
        .filter_map(|to| match to {
            Some(Stdio::Handle { source }) => Some(source.clone()),
            _ => None,
        })
        .collect();
    if host.environment.is_none() && sources.iter().all(|source| source.kind != 0) {
        let mut sent = bytes.to_vec();
        sent.extend(encode(&None::<String>).into_bytes());
        return Ok(Sent::Command(sent, Vec::new()));
    }
    let refused = |message: &str| {
        let message = message.to_owned();
        Ok(Sent::Refused(failed(ProcessError::Other { message })))
    };
    let (accepted, name) = match command::check(bytes, host)? {
        Checked::Refused(encoded) => return Ok(Sent::Refused(encoded)),
        Checked::Accepted(accepted) => {
            let Accepted { command, name } = *accepted;
            (command, name)
        }
    };
    command = Command {
        input: command.input,
        ..accepted
    };
    if spawn && let Some(why) = command::refused_input(&command) {
        return refused(why);
    }
    let pipes = sources.iter().filter(|source| source.kind != 0);
    let pipes: Vec<i64> = pipes.map(|pipe| pipe.id.cast_signed()).collect();
    if !pipes.is_empty() && !are_open(&pipes)? {
        return refused(super::STALE);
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
                open.and_then(|file| file.try_clone().ok().map(OwnedFd::from))
            }
            (None, Err(_)) => None,
        };
        let Some(file) = file else {
            return refused(super::STALE);
        };
        files.push((source.id, file));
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
    Ok(Sent::Command(encode(&(command, name)).into_bytes(), files))
}
