//! `Console` and `ConsoleInput`. A write never suspends: it goes straight
//! to its stream when it can, and otherwise blocks until the ordered
//! writer thread has written it (`module.console.write-sync.never-suspends`).
//! `write_error_sync` uses that same queue after prior standard output
//! (`module.console.write-error-sync.raw`);
//! `read_line` and `read_all` are pending until the reactor's reader thread
//! has read the next line, or the rest, of standard input, so a program's
//! other operations go on while it waits for input. `stdin`'s handle reads
//! the next bytes the same way, as soon as any arrive.

use std::io::IsTerminal as _;

use hd_engine::{Caller, Val};

use crate::abi::{ConsoleError, ConsoleStream, HostMethod, Id, IoError, StdinHandle, TerminalSize};
use crate::codec::{Dec, Wire, encode};
use crate::host::{Host, OutputError, Ret, Stop, bytes, handle, int_arg, usize_arg};
use crate::runtime::native_io::io_error;
use crate::runtime::reactor::{Stream, Work};

/// The number of standard input's one handle (`ConsoleInput.stdin`).
const STDIN: u64 = 1;

/// A `Console.write_sync` or `Console.write_error_sync` call, or a
/// `ConsoleInput` `.start`, or its `.finish` when `finish`.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    Ok(match method.id {
        Id::ConsoleStdout | Id::ConsoleStderr => {
            let number = if method.id == Id::ConsoleStdout { 1 } else { 2 };
            Ret::value(&crate::codec::Handle(number))
        }
        Id::ConsoleWriteWrite | Id::ConsoleWriteFlush => {
            let number = int_arg(params, 0)?;
            let (to, subject) = match number {
                1 => (Stream::Out, "stdout"),
                2 => (Stream::Err, "stderr"),
                _ => return Err(Stop::Contract("invalid console writer handle".into()).into()),
            };
            if !caller.data().grants.allows("Console") {
                return Ret::ready(encode(&Err::<(), _>(IoError::NotGranted {
                    subject: subject.into(),
                })));
            }
            let data = if method.id == Id::ConsoleWriteWrite {
                let encoded = bytes(caller, params, 1)?;
                Vec::<u8>::dec(&mut Dec::new(&encoded))?
            } else {
                Vec::new()
            };
            // The ordered console writer flushes even an empty chunk. This
            // shares ordering and error propagation with existing text writes.
            let result = caller
                .data_mut()
                .write_console(to, data)
                .map_err(|error| match error {
                    OutputError::Closed => IoError::Closed,
                    OutputError::Other(code) => io_error(
                        &std::io::Error::from_raw_os_error(code),
                        format!("{subject} write error {code}"),
                    ),
                });
            Ret::ready(encode(&result))?
        }
        Id::ConsoleTerminalSize => {
            let data = bytes(caller, params, 0)?;
            let stream = ConsoleStream::dec(&mut Dec::new(&data))?;
            let result = if caller.data().grants.allows("Console") {
                if is_terminal(&stream) {
                    dimensions(&stream)
                        .map(|(columns, rows)| {
                            (columns != 0 && rows != 0).then_some(TerminalSize { columns, rows })
                        })
                        .map_err(|error| ConsoleError::Other {
                            code: error.raw_os_error().unwrap_or(0),
                        })
                } else {
                    Ok(None)
                }
            } else {
                Err(ConsoleError::NotGranted { stream })
            };
            Ret::value(&result)
        }
        Id::ConsoleIsTerminal => {
            let data = bytes(caller, params, 0)?;
            let stream = ConsoleStream::dec(&mut Dec::new(&data))?;
            let terminal = caller.data().grants.allows("Console")
                && match stream {
                    ConsoleStream::Stdout => std::io::stdout().is_terminal(),
                    ConsoleStream::Stderr => std::io::stderr().is_terminal(),
                    ConsoleStream::Stdin => std::io::stdin().is_terminal(),
                };
            Ret::value(&terminal)
        }
        Id::ConsoleWriteSync | Id::ConsoleWriteErrorSync => {
            let line = bytes(caller, params, 0)?;
            let out = method.id == Id::ConsoleWriteSync;
            if !caller.data().grants.allows("Console") {
                let stream = if out {
                    ConsoleStream::Stdout
                } else {
                    ConsoleStream::Stderr
                };
                return Ok(Ret::value(&Err::<(), _>(ConsoleError::NotGranted {
                    stream,
                })));
            }
            // Normalize invalid UTF-8 through the text boundary. A native program's text
            // is the rest of one whose start it wrote itself (`os_rest` of
            // `lib/std/console.hd`), and may begin inside a character.
            let line = if caller.data().is_native_memory() {
                line
            } else {
                String::from_utf8_lossy(&line).into_owned().into_bytes()
            };
            let to = if out { Stream::Out } else { Stream::Err };
            let result = caller
                .data_mut()
                .write_console(to, line)
                .map_err(|error| match error {
                    OutputError::Closed => ConsoleError::Closed,
                    OutputError::Other(code) => ConsoleError::Other { code },
                });
            Ret::value(&result)
        }
        // `Result[string?, ConsoleError]`: the line, `.None` at the end of
        // input, or `.Err(.Other(code))` when it cannot be read.
        Id::ConsoleInputReadLine | Id::ConsoleInputReadAll | Id::ConsoleInputStdinHandleRead
            if finish =>
        {
            let h = handle(int_arg(params, 0)?);
            let Some(Work::Read(Some(line))) =
                caller.data_mut().reactor.remove(h).map(|op| op.work)
            else {
                return Err(Stop::Contract(
                    "a finish of an operation that is not completed".into(),
                )
                .into());
            };
            let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
            match method.id {
                // `Result[List[u8], IoError]`: the bytes exactly as read,
                // empty at the end, or the host read error's code.
                Id::ConsoleInputStdinHandleRead => {
                    Ret::value(&line.map(Option::unwrap_or_default).map_err(|code| {
                        io_error(
                            &std::io::Error::from_raw_os_error(code),
                            format!("standard input read error {code}"),
                        )
                    }))
                }
                // `Result[string, ConsoleError]`: all the rest, or the host
                // read error's numeric code.
                Id::ConsoleInputReadAll => Ret::value(
                    &line
                        .map(|rest| text(rest.unwrap_or_default()))
                        .map_err(|code| ConsoleError::Other { code }),
                ),
                _ => Ret::value(
                    &line
                        .map(|found| found.map(text))
                        .map_err(|code| ConsoleError::Other { code }),
                ),
            }
        }
        // Make a completed prompt visible before asking the reader thread
        // for input. Pending until that thread delivers the line.
        Id::ConsoleInputReadLine => {
            let host = caller.data_mut();
            host.flush();
            Ret::pair(1, host.reactor.read_line())
        }
        Id::ConsoleInputReadAll => {
            let host = caller.data_mut();
            host.flush();
            Ret::pair(1, host.reactor.read_all())
        }
        // Standard input's one handle: its reads share the buffered input
        // with `read_line` and `read_all`, so none loses bytes another read.
        Id::ConsoleInputStdin => Ret::value::<StdinHandle>(&crate::codec::Handle(STDIN)),
        // `(handle, max)`: pending until any input is buffered, or it ends.
        Id::ConsoleInputStdinHandleRead => {
            if u64::try_from(int_arg(params, 0)?).ok() != Some(STDIN) {
                return Err(
                    Stop::Contract("a read of an unknown standard input handle".into()).into(),
                );
            }
            let max = usize_arg(params, 1)?;
            let host = caller.data_mut();
            host.flush();
            Ret::pair(1, host.reactor.read_bytes(max))
        }
        _ => return Err(crate::host::misrouted(method)),
    })
}

fn is_terminal(stream: &ConsoleStream) -> bool {
    match stream {
        ConsoleStream::Stdout => std::io::stdout().is_terminal(),
        ConsoleStream::Stderr => std::io::stderr().is_terminal(),
        ConsoleStream::Stdin => std::io::stdin().is_terminal(),
    }
}

#[cfg(unix)]
fn dimensions(stream: &ConsoleStream) -> std::io::Result<(u16, u16)> {
    let size = match stream {
        ConsoleStream::Stdout => rustix::termios::tcgetwinsize(std::io::stdout()),
        ConsoleStream::Stderr => rustix::termios::tcgetwinsize(std::io::stderr()),
        ConsoleStream::Stdin => rustix::termios::tcgetwinsize(std::io::stdin()),
    }
    .map_err(std::io::Error::from)?;
    Ok((size.ws_col, size.ws_row))
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn dimensions(stream: &ConsoleStream) -> std::io::Result<(u16, u16)> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    match stream {
        ConsoleStream::Stdout => windows_dimensions(std::io::stdout().as_raw_handle()),
        ConsoleStream::Stderr => windows_dimensions(std::io::stderr().as_raw_handle()),
        ConsoleStream::Stdin => {
            // Console input belongs to the attached console; query its active
            // output buffer without reading or replacing the input handle.
            const CONOUT: &[u16] = &[67, 79, 78, 79, 85, 84, 36, 0];
            // SAFETY: static terminated UTF-16, null security/template pointers;
            // the successful returned handle is transferred to OwnedHandle.
            let handle = unsafe {
                CreateFileW(
                    CONOUT.as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: successful CreateFileW transfers this one live handle.
            let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
            windows_dimensions(owned.as_raw_handle())
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_dimensions(handle: std::os::windows::io::RawHandle) -> std::io::Result<(u16, u16)> {
    use windows_sys::Win32::Foundation::ERROR_INVALID_DATA;
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, GetConsoleScreenBufferInfo,
    };
    let mut info = std::mem::MaybeUninit::<CONSOLE_SCREEN_BUFFER_INFO>::uninit();
    // SAFETY: callers borrow a live standard/owned handle; info has exactly
    // the required output layout and is read only after OS success.
    if unsafe { GetConsoleScreenBufferInfo(handle, info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: successful GetConsoleScreenBufferInfo initialized every field.
    let info = unsafe { info.assume_init() };
    let columns = i32::from(info.srWindow.Right) - i32::from(info.srWindow.Left) + 1;
    let rows = i32::from(info.srWindow.Bottom) - i32::from(info.srWindow.Top) + 1;
    let bad = |_| std::io::Error::from_raw_os_error(ERROR_INVALID_DATA.cast_signed());
    Ok((
        u16::try_from(columns).map_err(bad)?,
        u16::try_from(rows).map_err(bad)?,
    ))
}
