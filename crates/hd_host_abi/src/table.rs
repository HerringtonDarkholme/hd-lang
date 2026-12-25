//! The host call table, generated from `selfhost/src/host_abi/table.hd` by
//! `tests/abi_model.rs`. Do not edit: `HD_BLESS=1 cargo test -p hd_host_abi
//! --test abi_model` rewrites it, and the text there says what each part is.

use crate::{Codec, HostMethod, HostTrait, ProviderBridge, ResourceArg, Scalar, Wait};

/// Compatibility revision for installed Wasm programs.
pub const RUNTIME_ABI_REVISION: u32 = 2;

/// Std's capability traits.
pub static TABLE: &[HostTrait] = &[
    HostTrait { key: "Console", std_path: "std.console.Console", methods: &[
        HostMethod { name: "write_sync", params: &[Codec::Buffer("string")], result: Codec::Buffer("Result[void, ConsoleError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "write_error_sync", params: &[Codec::Buffer("string")], result: Codec::Buffer("Result[void, ConsoleError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "stdout", params: &[], result: Codec::Buffer("Write"), wait: Wait::Never, resource: None },
        HostMethod { name: "stderr", params: &[], result: Codec::Buffer("Write"), wait: Wait::Never, resource: None },
        HostMethod { name: "is_terminal", params: &[Codec::Buffer("ConsoleStream")], result: Codec::Buffer("bool"), wait: Wait::Never, resource: None },
        HostMethod { name: "terminal_size", params: &[Codec::Buffer("ConsoleStream")], result: Codec::Buffer("Result[TerminalSize?, ConsoleError]"), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "ConsoleInput", std_path: "std.console.ConsoleInput", methods: &[
        HostMethod { name: "read_line", params: &[], result: Codec::Buffer("Result[string?, ConsoleError]"), wait: Wait::May, resource: None },
        HostMethod { name: "read_all", params: &[], result: Codec::Buffer("Result[string, ConsoleError]"), wait: Wait::May, resource: None },
        HostMethod { name: "stdin", params: &[], result: Codec::Buffer("StdinHandle"), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Clock", std_path: "std.time.Clock", methods: &[
        HostMethod { name: "now", params: &[], result: Codec::Buffer("Timestamp"), wait: Wait::Never, resource: None },
        HostMethod { name: "monotonic", params: &[], result: Codec::Buffer("Instant"), wait: Wait::Never, resource: None },
        HostMethod { name: "sleep", params: &[Codec::Scalar(Scalar::I64)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "FsRead", std_path: "std.fs.FsRead", methods: &[
        HostMethod { name: "read_bytes", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[List[u8], FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "read_text", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[string, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "list_dir", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[List[Entry], FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "stat", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[Entry?, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "lstat", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[Entry?, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "read_link", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[Path?, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "canonicalize", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[Path, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "open", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[File, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
    ] },
    HostTrait { key: "FsWrite", std_path: "std.fs.FsWrite", methods: &[
        HostMethod { name: "create_temp_dir", params: &[Codec::Buffer("string")], result: Codec::Buffer("Result[Path, FsError]"), wait: Wait::May, resource: None },
        HostMethod { name: "remove_temp_dir", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "remove_dir_all", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "write_bytes", params: &[Codec::Buffer("Path"), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "write_text", params: &[Codec::Buffer("Path"), Codec::Buffer("string")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "append_text", params: &[Codec::Buffer("Path"), Codec::Buffer("string")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "append_bytes", params: &[Codec::Buffer("Path"), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "create_dir", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "remove_file", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "remove_dir", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "create_dir_all", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "remove", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "rename", params: &[Codec::Buffer("Path"), Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "copy", params: &[Codec::Buffer("Path"), Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "symlink", params: &[Codec::Buffer("Path"), Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "hard_link", params: &[Codec::Buffer("Path"), Codec::Buffer("Path")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "set_readonly", params: &[Codec::Buffer("Path"), Codec::Buffer("bool")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "set_permissions", params: &[Codec::Buffer("Path"), Codec::Buffer("u32")], result: Codec::Buffer("Result[void, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "open_options", params: &[Codec::Buffer("Path"), Codec::Buffer("OpenOptions")], result: Codec::Buffer("Result[File, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
        HostMethod { name: "create", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[FileWriter?, FsError]"), wait: Wait::May, resource: Some(ResourceArg::Path) },
    ] },
    HostTrait { key: "Random", std_path: "std.random.Random", methods: &[
        HostMethod { name: "next_u64", params: &[], result: Codec::Scalar(Scalar::I64), wait: Wait::Never, resource: None },
        HostMethod { name: "fill", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("List[u8]"), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Http", std_path: "std.http.WireHttp", methods: &[
        HostMethod { name: "send", params: &[Codec::Buffer("WireRequest")], result: Codec::Buffer("Result[WireResponse, WireHttpError]"), wait: Wait::May, resource: Some(ResourceArg::Host) },
    ] },
    HostTrait { key: "HttpServer", std_path: "std.http.WireServer", methods: &[
        HostMethod { name: "start", params: &[Codec::Buffer("ServerLimits")], result: Codec::Buffer("Result[ServerLimits, ServerError]"), wait: Wait::May, resource: None },
        HostMethod { name: "accept", params: &[], result: Codec::Buffer("Result[WireIncoming?, ServerError]"), wait: Wait::May, resource: None },
        HostMethod { name: "read", params: &[Codec::Buffer("RequestId"), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[List[u8], ServerError]"), wait: Wait::May, resource: None },
        HostMethod { name: "respond", params: &[Codec::Buffer("RequestId"), Codec::Buffer("WireResponse"), Codec::Buffer("bool")], result: Codec::Buffer("Result[void, ServerError]"), wait: Wait::May, resource: None },
        HostMethod { name: "write", params: &[Codec::Buffer("RequestId"), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, ServerError]"), wait: Wait::May, resource: None },
        HostMethod { name: "cancelled", params: &[Codec::Buffer("RequestId")], result: Codec::Buffer("CancelReason"), wait: Wait::May, resource: None },
        HostMethod { name: "finish", params: &[Codec::Buffer("RequestId"), Codec::Buffer("RequestEnd")], result: Codec::Void, wait: Wait::Never, resource: None },
        HostMethod { name: "client", params: &[Codec::Buffer("RequestId")], result: Codec::Buffer("Http"), wait: Wait::Never, resource: None },
        HostMethod { name: "clock", params: &[Codec::Buffer("RequestId")], result: Codec::Buffer("Clock"), wait: Wait::Never, resource: None },
        HostMethod { name: "console", params: &[Codec::Buffer("RequestId")], result: Codec::Buffer("Console"), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Workers", std_path: "std.remote.Workers", methods: &[
        HostMethod { name: "send", params: &[Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[List[u8], CrossError]"), wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "Net", std_path: "std.net.Net", methods: &[
        HostMethod { name: "lookup", params: &[Codec::Buffer("string")], result: Codec::Buffer("Result[List[string], NetError]"), wait: Wait::May, resource: Some(ResourceArg::Host) },
        HostMethod { name: "connect", params: &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[TcpStream, NetError]"), wait: Wait::May, resource: Some(ResourceArg::Addr) },
        HostMethod { name: "listen", params: &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[TcpListener, NetError]"), wait: Wait::May, resource: Some(ResourceArg::Addr) },
        HostMethod { name: "bind_udp", params: &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[UdpSocket, NetError]"), wait: Wait::May, resource: Some(ResourceArg::Addr) },
    ] },
    HostTrait { key: "Process", std_path: "std.process.Process", methods: &[
        HostMethod { name: "run", params: &[Codec::Buffer("Command")], result: Codec::Buffer("Result[ProcessOutput, ProcessError]"), wait: Wait::May, resource: Some(ResourceArg::Program) },
        HostMethod { name: "output_bytes", params: &[Codec::Buffer("Command")], result: Codec::Buffer("Result[ProcessOutputBytes, ProcessError]"), wait: Wait::May, resource: Some(ResourceArg::Program) },
        HostMethod { name: "status", params: &[Codec::Buffer("Command")], result: Codec::Buffer("Result[i32, ProcessError]"), wait: Wait::May, resource: Some(ResourceArg::Program) },
        HostMethod { name: "spawn", params: &[Codec::Buffer("Command")], result: Codec::Buffer("Result[ChildProcess, ProcessError]"), wait: Wait::May, resource: Some(ResourceArg::Program) },
        HostMethod { name: "which", params: &[Codec::Buffer("string")], result: Codec::Buffer("Result[Path?, ProcessError]"), wait: Wait::May, resource: Some(ResourceArg::Program) },
        HostMethod { name: "id", params: &[], result: Codec::Scalar(Scalar::I32), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Sys", std_path: "std.host.Sys", methods: &[
        HostMethod { name: "os", params: &[], result: Codec::Buffer("Result[string, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
        HostMethod { name: "arch", params: &[], result: Codec::Buffer("Result[string, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
        HostMethod { name: "hostname", params: &[], result: Codec::Buffer("Result[string, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
        HostMethod { name: "cpu_count", params: &[], result: Codec::Buffer("Result[u32, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
        HostMethod { name: "current_dir", params: &[], result: Codec::Buffer("Result[Path, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
        HostMethod { name: "current_exe", params: &[], result: Codec::Buffer("Result[Path, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
        HostMethod { name: "absolute", params: &[Codec::Buffer("Path")], result: Codec::Buffer("Result[Path, HostError]"), wait: Wait::Never, resource: Some(ResourceArg::SysName) },
    ] },
    HostTrait { key: "Signals", std_path: "std.host.Signals", methods: &[
        HostMethod { name: "wait", params: &[Codec::Buffer("Signal")], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "Env", std_path: "std.host.Env", methods: &[
        HostMethod { name: "get", params: &[Codec::Buffer("string")], result: Codec::Buffer("string?"), wait: Wait::Never, resource: Some(ResourceArg::EnvName) },
        HostMethod { name: "names", params: &[], result: Codec::Buffer("List[string]"), wait: Wait::Never, resource: None },
        HostMethod { name: "vars", params: &[], result: Codec::Buffer("List[(string, string)]"), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Args", std_path: "std.cli.Args", methods: &[
        HostMethod { name: "program", params: &[], result: Codec::Buffer("string"), wait: Wait::Never, resource: None },
        HostMethod { name: "list", params: &[], result: Codec::Buffer("List[string]"), wait: Wait::Never, resource: None },
    ] },
];

/// The test runner's host traits, and a worker instance's.
pub static RUNNERS: &[HostTrait] = &[
    HostTrait { key: "WorkerPort", std_path: "std.remote.WorkerPort", methods: &[
        HostMethod { name: "next", params: &[], result: Codec::Buffer("List[u8]?"), wait: Wait::Never, resource: None },
        HostMethod { name: "reply", params: &[Codec::Buffer("List[u8]")], result: Codec::Void, wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "TestRunner", std_path: "std.testing.TestRunner", methods: &[
        HostMethod { name: "row", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Scalar(Scalar::I32), wait: Wait::Never, resource: None },
        HostMethod { name: "report_timeout", params: &[Codec::Scalar(Scalar::I64)], result: Codec::Void, wait: Wait::Never, resource: None },
        HostMethod { name: "snapshot_check", params: &[Codec::Buffer("string")], result: Codec::Buffer("string"), wait: Wait::Never, resource: None },
        HostMethod { name: "temp_dir", params: &[], result: Codec::Buffer("string"), wait: Wait::Never, resource: None },
        HostMethod { name: "skip", params: &[Codec::Buffer("string")], result: Codec::Void, wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "TestExecution", std_path: "std.testing.TestExecution", methods: &[
        HostMethod { name: "request", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("CaseRequest"), wait: Wait::Never, resource: None },
        HostMethod { name: "buffer", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::Never, resource: None },
        HostMethod { name: "show", params: &[Codec::Buffer("string")], result: Codec::Void, wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "TestEngine", std_path: "std.testing.engine.TestEngine", methods: &[
        HostMethod { name: "input", params: &[], result: Codec::Buffer("EngineInput"), wait: Wait::Never, resource: None },
        HostMethod { name: "answer", params: &[Codec::Buffer("EngineStep")], result: Codec::Void, wait: Wait::Never, resource: None },
    ] },
];

/// Host handles (§17.4), named `<Trait>.<method>`.
pub static HANDLES: &[HostTrait] = &[
    HostTrait { key: "HttpServer", std_path: "std.http.Http", methods: &[
        HostMethod { name: "Http.send", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("WireRequest")], result: Codec::Buffer("Result[WireResponse, WireHttpError]"), wait: Wait::May, resource: Some(ResourceArg::Host) },
    ] },
    HostTrait { key: "HttpServer", std_path: "std.time.Clock", methods: &[
        HostMethod { name: "Clock.now", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Timestamp"), wait: Wait::Never, resource: None },
        HostMethod { name: "Clock.monotonic", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Instant"), wait: Wait::Never, resource: None },
        HostMethod { name: "Clock.sleep", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "HttpServer", std_path: "std.console.Console", methods: &[
        HostMethod { name: "Console.write_sync", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("string")], result: Codec::Buffer("Result[void, ConsoleError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "Console.write_error_sync", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("string")], result: Codec::Buffer("Result[void, ConsoleError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "Console.stdout", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Write"), wait: Wait::Never, resource: None },
        HostMethod { name: "Console.stderr", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Write"), wait: Wait::Never, resource: None },
        HostMethod { name: "Console.is_terminal", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("ConsoleStream")], result: Codec::Buffer("bool"), wait: Wait::Never, resource: None },
        HostMethod { name: "Console.terminal_size", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("ConsoleStream")], result: Codec::Buffer("Result[TerminalSize?, ConsoleError]"), wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Console", std_path: "std.io.Write", methods: &[
        HostMethod { name: "Write.write", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "Write.flush", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "FsRead", std_path: "std.fs.File", methods: &[
        HostMethod { name: "File.host_handle", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("u64?"), wait: Wait::Never, resource: None },
        HostMethod { name: "File.read", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[List[u8], IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.read_at", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[List[u8], IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.size", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[u64, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.write", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.flush", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.set_len", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.sync_all", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.sync_data", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.seek", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("SeekFrom")], result: Codec::Buffer("Result[u64, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.metadata", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[Entry, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.set_times", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("FileTimes")], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "File.dispose", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "FsWrite", std_path: "std.fs.FileWriter", methods: &[
        HostMethod { name: "FileWriter.write", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "FileWriter.flush", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "FileWriter.dispose", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "Process", std_path: "std.process.ChildProcess", methods: &[
        HostMethod { name: "ChildProcess.id", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Scalar(Scalar::I32), wait: Wait::Never, resource: None },
        HostMethod { name: "ChildProcess.kill", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::Never, resource: None },
        HostMethod { name: "ChildProcess.terminate", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::Never, resource: None },
        HostMethod { name: "ChildProcess.wait", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[ProcessOutput, ProcessError]"), wait: Wait::May, resource: None },
        HostMethod { name: "ChildProcess.try_wait", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[i32?, ProcessError]"), wait: Wait::May, resource: None },
        HostMethod { name: "ChildProcess.take_stdin", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("ChildStdin?"), wait: Wait::Never, resource: None },
        HostMethod { name: "ChildProcess.take_stdout", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("ChildOutput?"), wait: Wait::Never, resource: None },
        HostMethod { name: "ChildProcess.take_stderr", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("ChildOutput?"), wait: Wait::Never, resource: None },
        HostMethod { name: "ChildProcess.release", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Process", std_path: "std.process.ChildStdin", methods: &[
        HostMethod { name: "ChildStdin.host_handle", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("u64?"), wait: Wait::Never, resource: None },
        HostMethod { name: "ChildStdin.write", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "ChildStdin.flush", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, IoError]"), wait: Wait::May, resource: None },
        HostMethod { name: "ChildStdin.close", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::Never, resource: None },
    ] },
    HostTrait { key: "Process", std_path: "std.process.ChildOutput", methods: &[
        HostMethod { name: "ChildOutput.host_handle", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("u64?"), wait: Wait::Never, resource: None },
        HostMethod { name: "ChildOutput.read", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[List[u8], IoError]"), wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "ConsoleInput", std_path: "std.console.StdinHandle", methods: &[
        HostMethod { name: "StdinHandle.read", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[List[u8], IoError]"), wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "Net", std_path: "std.net.TcpStream", methods: &[
        HostMethod { name: "TcpStream.read", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[List[u8], NetError]"), wait: Wait::May, resource: None },
        HostMethod { name: "TcpStream.write", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::May, resource: None },
        HostMethod { name: "TcpStream.set_timeout", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpStream.set_nodelay", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpStream.set_keepalive", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpStream.close", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpStream.dispose", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "Net", std_path: "std.net.TcpListener", methods: &[
        HostMethod { name: "TcpListener.accept", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[TcpStream, NetError]"), wait: Wait::May, resource: None },
        HostMethod { name: "TcpListener.set_timeout", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpListener.local_address", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[(string, u16), NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpListener.close", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "TcpListener.dispose", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
    HostTrait { key: "Net", std_path: "std.net.UdpSocket", methods: &[
        HostMethod { name: "UdpSocket.send_to", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("string"), Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::May, resource: Some(ResourceArg::Addr) },
        HostMethod { name: "UdpSocket.receive", params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[Datagram, NetError]"), wait: Wait::May, resource: None },
        HostMethod { name: "UdpSocket.set_timeout", params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "UdpSocket.local_address", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[(string, u16), NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "UdpSocket.close", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Buffer("Result[void, NetError]"), wait: Wait::Never, resource: None },
        HostMethod { name: "UdpSocket.dispose", params: &[Codec::Scalar(Scalar::I32)], result: Codec::Void, wait: Wait::May, resource: None },
    ] },
];

/// The capabilities that library code provides over a host wire trait.
pub static PROVIDER_BRIDGES: &[ProviderBridge] = &[
    ProviderBridge { public_path: "std.http.Http", wire_path: "std.http.WireHttp", adapter: "std.http.host_provider" },
    ProviderBridge { public_path: "std.http.HttpServer", wire_path: "std.http.WireServer", adapter: "std.http.server_provider" },
];

/// Non-capability import modules (§16.4).
pub const RUNTIME_MODULES: &[&str] = &[
    "hd:rt",
    "hd:TestRunner",
    "hd:TestExecution",
    "hd:TestEngine",
];

/// The runtime's own imports, of module `hd:rt` (§17.2).
pub const RUNTIME_IMPORTS: &[&str] = &[
    "block",
    "abort",
    "stderr",
    "stdout",
    "panic",
    "fact",
    "hash_seed",
    "path_is_windows",
    "heap",
    "thread_spawn",
    "thread_watch.start",
    "thread_watch.finish",
    "step_mode",
    "step.start",
    "step.finish",
];

/// The host primitives, imports of module `hd:prim`.
pub const PRIMITIVES: &[&str] = &[
    "string_lower",
    "string_upper",
    "snapshot_update",
];
