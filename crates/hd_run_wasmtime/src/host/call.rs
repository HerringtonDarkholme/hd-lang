//! The one dispatch from an import to its provider. Each host trait's
//! provider has one entry point in its own module; this file only routes
//! to it, and checks the deadline before and after every call. Host
//! methods are matched on their `Id`, so a method the ABI model adds does
//! not compile until it is routed here.

use wasmtime::{Caller, Val};

use super::kind::Kind;
use super::reply::Ret;
use super::{Host, rt};
use crate::abi::{HostMethod, Id};
use crate::{console, fs, http, net, process, profiles, sys, testing, workers};

pub(crate) fn call(
    kind: Kind,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    caller.data().check_deadline()?;
    let result = match kind {
        Kind::Host { method, finish } => host(method, finish, caller, params)?,
        Kind::Fixture { method, finish } => profiles::call(method, finish, caller, params)?,
        Kind::Rt(import) => rt::rt(import, caller, params)?,
        Kind::Prim(import) => rt::prim(import, caller, params)?,
    };
    caller.data().check_deadline()?;
    Ok(result)
}

/// A host method of the ABI model: its one import, or its `.start`, or its
/// `.finish` when `finish`.
fn host(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    match method.id {
        Id::ConsoleStdout
        | Id::ConsoleStderr
        | Id::ConsoleWriteWrite
        | Id::ConsoleWriteFlush
        | Id::ConsoleIsTerminal
        | Id::ConsoleTerminalSize
        | Id::ConsoleWriteSync
        | Id::ConsoleWriteErrorSync
        | Id::ConsoleInputReadLine
        | Id::ConsoleInputReadAll
        | Id::ConsoleInputStdin
        | Id::ConsoleInputStdinHandleRead => console::call(method, finish, caller, params),
        Id::ClockNow
        | Id::ClockMonotonic
        | Id::ClockSleep
        | Id::SignalsWait
        | Id::SysOs
        | Id::SysArch
        | Id::SysHostname
        | Id::SysCpuCount
        | Id::SysCurrentDir
        | Id::SysCurrentExe
        | Id::SysAbsolute
        | Id::RandomNextU64
        | Id::RandomFill
        | Id::ArgsProgram
        | Id::ArgsList
        | Id::EnvGet
        | Id::EnvNames
        | Id::EnvVars => sys::call(method, finish, caller, params),
        Id::FsReadReadBytes
        | Id::FsReadReadText
        | Id::FsReadListDir
        | Id::FsReadStat
        | Id::FsReadLstat
        | Id::FsReadReadLink
        | Id::FsReadCanonicalize
        | Id::FsReadOpen
        | Id::FsReadFileHostHandle
        | Id::FsReadFileRead
        | Id::FsReadFileReadAt
        | Id::FsReadFileSize
        | Id::FsReadFileWrite
        | Id::FsReadFileSeek
        | Id::FsReadFileMetadata
        | Id::FsReadFileSetTimes
        | Id::FsReadFileSetLen
        | Id::FsReadFileSyncAll
        | Id::FsReadFileSyncData
        | Id::FsReadFileFlush
        | Id::FsReadFileDispose
        | Id::FsWriteWriteBytes
        | Id::FsWriteWriteText
        | Id::FsWriteAppendText
        | Id::FsWriteAppendBytes
        | Id::FsWriteCreateDir
        | Id::FsWriteRemoveFile
        | Id::FsWriteRemoveDir
        | Id::FsWriteCreateDirAll
        | Id::FsWriteRemove
        | Id::FsWriteRename
        | Id::FsWriteCreateTempDir
        | Id::FsWriteRemoveTempDir
        | Id::FsWriteRemoveDirAll
        | Id::FsWriteCopy
        | Id::FsWriteCreate
        | Id::FsWriteOpenOptions
        | Id::FsWriteSymlink
        | Id::FsWriteHardLink
        | Id::FsWriteSetReadonly
        | Id::FsWriteSetPermissions
        | Id::FsWriteFileWriterWrite
        | Id::FsWriteFileWriterFlush
        | Id::FsWriteFileWriterDispose => fs::call(method, finish, caller, params),
        Id::ProcessId
        | Id::ProcessRun
        | Id::ProcessOutputBytes
        | Id::ProcessStatus
        | Id::ProcessSpawn
        | Id::ProcessWhich
        | Id::ProcessChildProcessId
        | Id::ProcessChildProcessKill
        | Id::ProcessChildProcessTerminate
        | Id::ProcessChildProcessWait
        | Id::ProcessChildProcessTryWait
        | Id::ProcessChildProcessTakeStdin
        | Id::ProcessChildProcessTakeStdout
        | Id::ProcessChildProcessTakeStderr
        | Id::ProcessChildProcessRelease
        | Id::ProcessChildStdinHostHandle
        | Id::ProcessChildOutputHostHandle
        | Id::ProcessChildStdinWrite
        | Id::ProcessChildStdinFlush
        | Id::ProcessChildStdinClose
        | Id::ProcessChildOutputRead => process::call(method, finish, caller, params),
        Id::WorkersSend | Id::WorkerPortNext | Id::WorkerPortReply => {
            workers::call(method, finish, caller, params)
        }
        Id::HttpServerStart
        | Id::HttpServerAccept
        | Id::HttpServerRead
        | Id::HttpServerRespond
        | Id::HttpServerWrite
        | Id::HttpServerCancelled
        | Id::HttpServerFinish
        | Id::HttpServerClient
        | Id::HttpServerClock
        | Id::HttpServerConsole
        | Id::HttpServerHttpSend
        | Id::HttpServerClockNow
        | Id::HttpServerClockMonotonic
        | Id::HttpServerClockSleep
        | Id::HttpServerConsoleWriteSync
        | Id::HttpServerConsoleWriteErrorSync
        | Id::HttpServerConsoleStdout
        | Id::HttpServerConsoleStderr
        | Id::HttpServerConsoleIsTerminal
        | Id::HttpServerConsoleTerminalSize => {
            crate::server::provider::call(method, finish, caller, params)
        }
        Id::HttpSend => http::call(method, finish, caller, params),
        Id::NetLookup
        | Id::NetConnect
        | Id::NetListen
        | Id::NetBindUdp
        | Id::NetTcpStreamRead
        | Id::NetTcpStreamWrite
        | Id::NetTcpStreamSetTimeout
        | Id::NetTcpStreamSetNodelay
        | Id::NetTcpStreamSetKeepalive
        | Id::NetTcpStreamClose
        | Id::NetTcpStreamDispose
        | Id::NetTcpListenerAccept
        | Id::NetTcpListenerSetTimeout
        | Id::NetTcpListenerLocalAddress
        | Id::NetTcpListenerClose
        | Id::NetTcpListenerDispose
        | Id::NetUdpSocketSendTo
        | Id::NetUdpSocketReceive
        | Id::NetUdpSocketSetTimeout
        | Id::NetUdpSocketLocalAddress
        | Id::NetUdpSocketClose
        | Id::NetUdpSocketDispose => {
            let input = (Kind::Host { method, finish }).input();
            net::call(method, finish, input, caller, params)
        }
        Id::TestRunnerRow
        | Id::TestRunnerReportTimeout
        | Id::TestRunnerSnapshotCheck
        | Id::TestRunnerTempDir
        | Id::TestRunnerSkip
        | Id::TestExecutionRequest
        | Id::TestExecutionBuffer
        | Id::TestExecutionShow
        | Id::TestEngineInput
        | Id::TestEngineAnswer => testing::provider::call(method, caller, params),
    }
}
