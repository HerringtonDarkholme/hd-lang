#![forbid(unsafe_code)]
//! `hd_host_abi`: the one host ABI description (`crates/hd_run_wasmtime/DESIGN.md` §16.4,
//! §17.1, §17.2): capability traits, methods, codecs and wait flags; the
//! import names they produce; and operation handles.
//!
//! The table mirrors std's capability traits in `lib/std`. `hd_wasm`
//! generates the hd-side provider stubs of the default profile from it.
//! `tests/abi_model.rs` builds the ABI model from it and `lib/std`: every
//! method with the std types it crosses and the std declarations they
//! reach, checked in as `host/gen/abi.json`, and from the model both
//! hosts' codecs and method descriptors: the JS host's `host/gen/abi.ts`,
//! the Rust codecs' `src/wire/types.rs` (feature `wire`) and the wasmtime
//! host's `hd_run_wasmtime/src/abi.rs`.

pub mod c;
pub mod javascript;
pub mod messages;
#[cfg(feature = "native-rust")]
pub mod native_rust;
pub mod schema;
#[cfg(feature = "wire")]
pub mod wire;

/// Compatibility revision for installed Wasm programs. Bump this whenever
/// the core runtime or host wire ABI changes incompatibly; installation
/// records are checked before guest initialization (#823).
pub const RUNTIME_ABI_REVISION: u32 = 2;

/// Scalar Wasm types at the boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    I32,
    I64,
    F64,
}

/// How a value crosses the boundary (§17.2, §17.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Void,
    Scalar(Scalar),
    /// A structured value in the exchange buffer, named by its std type.
    Buffer(&'static str),
}

/// Whether a method may wait: start-and-poll, or one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    Never,
    May,
}

/// Which argument a grant checks (§17.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceArg {
    Path,
    Host,
    Addr,
    EnvName,
    Program,
    SysName,
}

#[derive(Debug)]
pub struct HostMethod {
    pub name: &'static str,
    pub params: &'static [Codec],
    pub result: Codec,
    pub wait: Wait,
    pub resource: Option<ResourceArg>,
}

#[derive(Debug)]
pub struct HostTrait {
    pub key: &'static str,
    pub std_path: &'static str,
    pub methods: &'static [HostMethod],
}

/// A public HD capability whose default provider is ordinary library code
/// over a separate host wire trait. The adapter is generic over the wire
/// trait value so both root providers and returned handles use one factory.
pub struct ProviderBridge {
    pub public_path: &'static str,
    pub wire_path: &'static str,
    pub adapter: &'static str,
}

pub static PROVIDER_BRIDGES: &[ProviderBridge] = &[
    ProviderBridge {
        public_path: "std.http.Http",
        wire_path: "std.http.WireHttp",
        adapter: "std.http.host_provider",
    },
    ProviderBridge {
        public_path: "std.http.HttpServer",
        wire_path: "std.http.WireServer",
        adapter: "std.http.server_provider",
    },
];

#[must_use]
pub fn provider_bridge(public_path: &str) -> Option<&'static ProviderBridge> {
    PROVIDER_BRIDGES
        .iter()
        .find(|bridge| bridge.public_path == public_path)
}

/// Grants and default requirement rows name the public library capability.
#[must_use]
pub fn public_provider_path(host: &HostTrait) -> &'static str {
    PROVIDER_BRIDGES
        .iter()
        .find(|bridge| bridge.wire_path == host.std_path)
        .map_or(host.std_path, |bridge| bridge.public_path)
}

const fn m(
    name: &'static str,
    params: &'static [Codec],
    result: Codec,
    wait: Wait,
    resource: Option<ResourceArg>,
) -> HostMethod {
    HostMethod {
        name,
        params,
        result,
        wait,
        resource,
    }
}

use Codec::{Buffer as B, Scalar as S, Void as V};

/// The ABI table: std's capability traits (a test compares it with `lib/std`).
pub static TABLE: &[HostTrait] = &[
    HostTrait {
        key: "Console",
        std_path: "std.console.Console",
        methods: &[
            m(
                "write_sync",
                &[B("string")],
                B("Result[void, ConsoleError]"),
                Wait::Never,
                None,
            ),
            m(
                "write_error_sync",
                &[B("string")],
                B("Result[void, ConsoleError]"),
                Wait::Never,
                None,
            ),
            m("stdout", &[], B("Write"), Wait::Never, None),
            m("stderr", &[], B("Write"), Wait::Never, None),
            m(
                "is_terminal",
                &[B("ConsoleStream")],
                B("bool"),
                Wait::Never,
                None,
            ),
            m(
                "terminal_size",
                &[B("ConsoleStream")],
                B("Result[TerminalSize?, ConsoleError]"),
                Wait::Never,
                None,
            ),
        ],
    },
    HostTrait {
        key: "ConsoleInput",
        std_path: "std.console.ConsoleInput",
        methods: &[
            m(
                "read_line",
                &[],
                B("Result[string?, ConsoleError]"),
                Wait::May,
                None,
            ),
            m(
                "read_all",
                &[],
                B("Result[string, ConsoleError]"),
                Wait::May,
                None,
            ),
            m("stdin", &[], B("StdinHandle"), Wait::Never, None),
        ],
    },
    HostTrait {
        key: "Clock",
        std_path: "std.time.Clock",
        methods: &[
            m("now", &[], B("Timestamp"), Wait::Never, None),
            m("monotonic", &[], B("Instant"), Wait::Never, None),
            m("sleep", &[S(Scalar::I64)], V, Wait::May, None),
        ],
    },
    HostTrait {
        key: "FsRead",
        std_path: "std.fs.FsRead",
        methods: &[
            m(
                "read_bytes",
                &[B("Path")],
                B("Result[List[u8], FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "read_text",
                &[B("Path")],
                B("Result[string, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "list_dir",
                &[B("Path")],
                B("Result[List[Entry], FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "stat",
                &[B("Path")],
                B("Result[Entry?, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "lstat",
                &[B("Path")],
                B("Result[Entry?, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "read_link",
                &[B("Path")],
                B("Result[Path?, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "canonicalize",
                &[B("Path")],
                B("Result[Path, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "open",
                &[B("Path")],
                B("Result[File, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
        ],
    },
    HostTrait {
        key: "FsWrite",
        std_path: "std.fs.FsWrite",
        methods: &[
            m(
                "create_temp_dir",
                &[B("string")],
                B("Result[Path, FsError]"),
                Wait::May,
                None,
            ),
            m(
                "remove_temp_dir",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "remove_dir_all",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "write_bytes",
                &[B("Path"), B("List[u8]")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "write_text",
                &[B("Path"), B("string")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "append_text",
                &[B("Path"), B("string")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "append_bytes",
                &[B("Path"), B("List[u8]")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "create_dir",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "remove_file",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "remove_dir",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "create_dir_all",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "remove",
                &[B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "rename",
                &[B("Path"), B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "copy",
                &[B("Path"), B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "symlink",
                &[B("Path"), B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "hard_link",
                &[B("Path"), B("Path")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "set_readonly",
                &[B("Path"), B("bool")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "set_permissions",
                &[B("Path"), B("u32")],
                B("Result[void, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "open_options",
                &[B("Path"), B("OpenOptions")],
                B("Result[File, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
            m(
                "create",
                &[B("Path")],
                B("Result[FileWriter?, FsError]"),
                Wait::May,
                Some(ResourceArg::Path),
            ),
        ],
    },
    HostTrait {
        key: "Random",
        std_path: "std.random.Random",
        methods: &[
            m("next_u64", &[], S(Scalar::I64), Wait::Never, None),
            m("fill", &[S(Scalar::I32)], B("List[u8]"), Wait::Never, None),
        ],
    },
    HostTrait {
        key: "Http",
        std_path: "std.http.WireHttp",
        methods: &[m(
            "send",
            &[B("WireRequest")],
            B("Result[WireResponse, WireHttpError]"),
            Wait::May,
            Some(ResourceArg::Host),
        )],
    },
    HostTrait {
        key: "HttpServer",
        std_path: "std.http.WireServer",
        methods: &[
            m(
                "start",
                &[B("ServerLimits")],
                B("Result[ServerLimits, ServerError]"),
                Wait::May,
                None,
            ),
            m(
                "accept",
                &[],
                B("Result[WireIncoming?, ServerError]"),
                Wait::May,
                None,
            ),
            m(
                "read",
                &[B("RequestId"), S(Scalar::I32)],
                B("Result[List[u8], ServerError]"),
                Wait::May,
                None,
            ),
            m(
                "respond",
                &[B("RequestId"), B("WireResponse"), B("bool")],
                B("Result[void, ServerError]"),
                Wait::May,
                None,
            ),
            m(
                "write",
                &[B("RequestId"), B("List[u8]")],
                B("Result[void, ServerError]"),
                Wait::May,
                None,
            ),
            m(
                "cancelled",
                &[B("RequestId")],
                B("CancelReason"),
                Wait::May,
                None,
            ),
            m(
                "finish",
                &[B("RequestId"), B("RequestEnd")],
                V,
                Wait::Never,
                None,
            ),
            m("client", &[B("RequestId")], B("Http"), Wait::Never, None),
            m("clock", &[B("RequestId")], B("Clock"), Wait::Never, None),
            m(
                "console",
                &[B("RequestId")],
                B("Console"),
                Wait::Never,
                None,
            ),
        ],
    },
    HostTrait {
        key: "Workers",
        std_path: "std.remote.Workers",
        methods: &[m(
            "send",
            &[B("List[u8]")],
            B("Result[List[u8], CrossError]"),
            Wait::May,
            None,
        )],
    },
    HostTrait {
        key: "Net",
        std_path: "std.net.Net",
        methods: &[
            m(
                "lookup",
                &[B("string")],
                B("Result[List[string], NetError]"),
                Wait::May,
                Some(ResourceArg::Host),
            ),
            m(
                "connect",
                &[B("string"), S(Scalar::I32)],
                B("Result[TcpStream, NetError]"),
                Wait::May,
                Some(ResourceArg::Addr),
            ),
            m(
                "listen",
                &[B("string"), S(Scalar::I32)],
                B("Result[TcpListener, NetError]"),
                Wait::May,
                Some(ResourceArg::Addr),
            ),
            m(
                "bind_udp",
                &[B("string"), S(Scalar::I32)],
                B("Result[UdpSocket, NetError]"),
                Wait::May,
                Some(ResourceArg::Addr),
            ),
        ],
    },
    HostTrait {
        key: "Process",
        std_path: "std.process.Process",
        methods: &[
            m(
                "run",
                &[B("Command")],
                B("Result[ProcessOutput, ProcessError]"),
                Wait::May,
                Some(ResourceArg::Program),
            ),
            m(
                "output_bytes",
                &[B("Command")],
                B("Result[ProcessOutputBytes, ProcessError]"),
                Wait::May,
                Some(ResourceArg::Program),
            ),
            m(
                "status",
                &[B("Command")],
                B("Result[i32, ProcessError]"),
                Wait::May,
                Some(ResourceArg::Program),
            ),
            m(
                "spawn",
                &[B("Command")],
                B("Result[ChildProcess, ProcessError]"),
                Wait::May,
                Some(ResourceArg::Program),
            ),
            m(
                "which",
                &[B("string")],
                B("Result[Path?, ProcessError]"),
                Wait::May,
                Some(ResourceArg::Program),
            ),
            m("id", &[], S(Scalar::I32), Wait::Never, None),
        ],
    },
    HostTrait {
        key: "Sys",
        std_path: "std.host.Sys",
        methods: &[
            m(
                "os",
                &[],
                B("Result[string, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
            m(
                "arch",
                &[],
                B("Result[string, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
            m(
                "hostname",
                &[],
                B("Result[string, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
            m(
                "cpu_count",
                &[],
                B("Result[u32, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
            m(
                "current_dir",
                &[],
                B("Result[Path, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
            m(
                "current_exe",
                &[],
                B("Result[Path, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
            m(
                "absolute",
                &[B("Path")],
                B("Result[Path, HostError]"),
                Wait::Never,
                Some(ResourceArg::SysName),
            ),
        ],
    },
    HostTrait {
        key: "Signals",
        std_path: "std.host.Signals",
        methods: &[m("wait", &[B("Signal")], V, Wait::May, None)],
    },
    HostTrait {
        key: "Env",
        std_path: "std.host.Env",
        methods: &[
            m(
                "get",
                &[B("string")],
                B("string?"),
                Wait::Never,
                Some(ResourceArg::EnvName),
            ),
            m("names", &[], B("List[string]"), Wait::Never, None),
            m("vars", &[], B("List[(string, string)]"), Wait::Never, None),
        ],
    },
    HostTrait {
        key: "Args",
        std_path: "std.cli.Args",
        methods: &[
            m("program", &[], B("string"), Wait::Never, None),
            m("list", &[], B("List[string]"), Wait::Never, None),
        ],
    },
];

/// The test runner's host traits (§16.4, `docs/compiler/engines-and-test-runner.md` §19;
/// `std-testing.runner.declares-ref.reference-values`), and a worker instance's
/// (`std-remote.workers.port`): imported from `hd:<Key>` like a capability,
/// but no grant names them.
pub static RUNNERS: &[HostTrait] = &[
    HostTrait {
        key: "WorkerPort",
        std_path: "std.remote.WorkerPort",
        methods: &[
            m("next", &[], B("List[u8]?"), Wait::Never, None),
            m("reply", &[B("List[u8]")], V, Wait::Never, None),
        ],
    },
    HostTrait {
        key: "TestRunner",
        std_path: "std.testing.TestRunner",
        methods: &[
            m("row", &[S(Scalar::I32)], S(Scalar::I32), Wait::Never, None),
            m("report_timeout", &[S(Scalar::I64)], V, Wait::Never, None),
            m(
                "snapshot_check",
                &[B("string")],
                B("string"),
                Wait::Never,
                None,
            ),
            m("temp_dir", &[], B("string"), Wait::Never, None),
            m("skip", &[B("string")], V, Wait::Never, None),
        ],
    },
    HostTrait {
        key: "TestExecution",
        std_path: "std.testing.TestExecution",
        methods: &[
            m(
                "request",
                &[S(Scalar::I32), S(Scalar::I32), S(Scalar::I32)],
                B("CaseRequest"),
                Wait::Never,
                None,
            ),
            m("buffer", &[S(Scalar::I32)], V, Wait::Never, None),
            m("show", &[B("string")], V, Wait::Never, None),
        ],
    },
    // The property engine's (`std.testing.engine`), which only its own
    // instance imports.
    HostTrait {
        key: "TestEngine",
        std_path: "std.testing.engine.TestEngine",
        methods: &[
            m("input", &[], B("EngineInput"), Wait::Never, None),
            m("answer", &[B("EngineStep")], V, Wait::Never, None),
        ],
    },
];

/// Host handles (`crates/hd_run_wasmtime/DESIGN.md` §17.4): the traits of values that a
/// host method returns as a handle number, such as `Net`'s sockets. In hd
/// such a value is a trait value whose vtable's slots are host calls that
/// take the handle first, as an `i32`; they are imported from the module
/// of the capability that made the handle, named `<Trait>.<method>`. A
/// supertrait's methods are the handle trait's too, as `TcpStream.dispose`
/// for `std.ops.AsyncDisposable`.
pub static HANDLES: &[HostTrait] = &[
    HostTrait {
        key: "HttpServer",
        std_path: "std.http.Http",
        methods: &[m(
            "Http.send",
            &[S(Scalar::I32), B("WireRequest")],
            B("Result[WireResponse, WireHttpError]"),
            Wait::May,
            Some(ResourceArg::Host),
        )],
    },
    HostTrait {
        key: "HttpServer",
        std_path: "std.time.Clock",
        methods: &[
            m(
                "Clock.now",
                &[S(Scalar::I32)],
                B("Timestamp"),
                Wait::Never,
                None,
            ),
            m(
                "Clock.monotonic",
                &[S(Scalar::I32)],
                B("Instant"),
                Wait::Never,
                None,
            ),
            m(
                "Clock.sleep",
                &[S(Scalar::I32), S(Scalar::I64)],
                V,
                Wait::May,
                None,
            ),
        ],
    },
    HostTrait {
        key: "HttpServer",
        std_path: "std.console.Console",
        methods: &[
            m(
                "Console.write_sync",
                &[S(Scalar::I32), B("string")],
                B("Result[void, ConsoleError]"),
                Wait::Never,
                None,
            ),
            m(
                "Console.write_error_sync",
                &[S(Scalar::I32), B("string")],
                B("Result[void, ConsoleError]"),
                Wait::Never,
                None,
            ),
            m(
                "Console.stdout",
                &[S(Scalar::I32)],
                B("Write"),
                Wait::Never,
                None,
            ),
            m(
                "Console.stderr",
                &[S(Scalar::I32)],
                B("Write"),
                Wait::Never,
                None,
            ),
            m(
                "Console.is_terminal",
                &[S(Scalar::I32), B("ConsoleStream")],
                B("bool"),
                Wait::Never,
                None,
            ),
            m(
                "Console.terminal_size",
                &[S(Scalar::I32), B("ConsoleStream")],
                B("Result[TerminalSize?, ConsoleError]"),
                Wait::Never,
                None,
            ),
        ],
    },
    HostTrait {
        key: "Console",
        std_path: "std.io.Write",
        methods: &[
            m(
                "Write.write",
                &[S(Scalar::I32), B("List[u8]")],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "Write.flush",
                &[S(Scalar::I32)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
        ],
    },
    HostTrait {
        key: "FsRead",
        std_path: "std.fs.File",
        methods: &[
            m(
                "File.host_handle",
                &[S(Scalar::I32)],
                B("u64?"),
                Wait::Never,
                None,
            ),
            m(
                "File.read",
                &[S(Scalar::I32), S(Scalar::I32)],
                B("Result[List[u8], IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.read_at",
                &[S(Scalar::I32), S(Scalar::I64), S(Scalar::I32)],
                B("Result[List[u8], IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.size",
                &[S(Scalar::I32)],
                B("Result[u64, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.write",
                &[S(Scalar::I32), B("List[u8]")],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.flush",
                &[S(Scalar::I32)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.set_len",
                &[S(Scalar::I32), S(Scalar::I64)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.sync_all",
                &[S(Scalar::I32)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.sync_data",
                &[S(Scalar::I32)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.seek",
                &[S(Scalar::I32), B("SeekFrom")],
                B("Result[u64, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.metadata",
                &[S(Scalar::I32)],
                B("Result[Entry, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "File.set_times",
                &[S(Scalar::I32), B("FileTimes")],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m("File.dispose", &[S(Scalar::I32)], V, Wait::May, None),
        ],
    },
    HostTrait {
        key: "FsWrite",
        std_path: "std.fs.FileWriter",
        methods: &[
            m(
                "FileWriter.write",
                &[S(Scalar::I32), B("List[u8]")],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "FileWriter.flush",
                &[S(Scalar::I32)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m("FileWriter.dispose", &[S(Scalar::I32)], V, Wait::May, None),
        ],
    },
    HostTrait {
        key: "Process",
        std_path: "std.process.ChildProcess",
        methods: &[
            m(
                "ChildProcess.id",
                &[S(Scalar::I32)],
                S(Scalar::I32),
                Wait::Never,
                None,
            ),
            m("ChildProcess.kill", &[S(Scalar::I32)], V, Wait::Never, None),
            m(
                "ChildProcess.terminate",
                &[S(Scalar::I32)],
                V,
                Wait::Never,
                None,
            ),
            m(
                "ChildProcess.wait",
                &[S(Scalar::I32)],
                B("Result[ProcessOutput, ProcessError]"),
                Wait::May,
                None,
            ),
            m(
                "ChildProcess.try_wait",
                &[S(Scalar::I32)],
                B("Result[i32?, ProcessError]"),
                Wait::May,
                None,
            ),
            m(
                "ChildProcess.take_stdin",
                &[S(Scalar::I32)],
                B("ChildStdin?"),
                Wait::Never,
                None,
            ),
            m(
                "ChildProcess.take_stdout",
                &[S(Scalar::I32)],
                B("ChildOutput?"),
                Wait::Never,
                None,
            ),
            m(
                "ChildProcess.take_stderr",
                &[S(Scalar::I32)],
                B("ChildOutput?"),
                Wait::Never,
                None,
            ),
            m(
                "ChildProcess.release",
                &[S(Scalar::I32)],
                V,
                Wait::Never,
                None,
            ),
        ],
    },
    HostTrait {
        key: "Process",
        std_path: "std.process.ChildStdin",
        methods: &[
            m(
                "ChildStdin.host_handle",
                &[S(Scalar::I32)],
                B("u64?"),
                Wait::Never,
                None,
            ),
            m(
                "ChildStdin.write",
                &[S(Scalar::I32), B("List[u8]")],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m(
                "ChildStdin.flush",
                &[S(Scalar::I32)],
                B("Result[void, IoError]"),
                Wait::May,
                None,
            ),
            m("ChildStdin.close", &[S(Scalar::I32)], V, Wait::Never, None),
        ],
    },
    HostTrait {
        key: "Process",
        std_path: "std.process.ChildOutput",
        methods: &[
            m(
                "ChildOutput.host_handle",
                &[S(Scalar::I32)],
                B("u64?"),
                Wait::Never,
                None,
            ),
            m(
                "ChildOutput.read",
                &[S(Scalar::I32), S(Scalar::I32)],
                B("Result[List[u8], IoError]"),
                Wait::May,
                None,
            ),
        ],
    },
    HostTrait {
        key: "ConsoleInput",
        std_path: "std.console.StdinHandle",
        methods: &[m(
            "StdinHandle.read",
            &[S(Scalar::I32), S(Scalar::I32)],
            B("Result[List[u8], IoError]"),
            Wait::May,
            None,
        )],
    },
    HostTrait {
        key: "Net",
        std_path: "std.net.TcpStream",
        methods: &[
            m(
                "TcpStream.read",
                &[S(Scalar::I32), S(Scalar::I32)],
                B("Result[List[u8], NetError]"),
                Wait::May,
                None,
            ),
            m(
                "TcpStream.write",
                &[S(Scalar::I32), B("List[u8]")],
                B("Result[void, NetError]"),
                Wait::May,
                None,
            ),
            m(
                "TcpStream.set_timeout",
                &[S(Scalar::I32), B("Duration?")],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "TcpStream.set_nodelay",
                &[S(Scalar::I32), S(Scalar::I32)],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "TcpStream.set_keepalive",
                &[S(Scalar::I32), B("Duration?")],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "TcpStream.close",
                &[S(Scalar::I32)],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m("TcpStream.dispose", &[S(Scalar::I32)], V, Wait::May, None),
        ],
    },
    HostTrait {
        key: "Net",
        std_path: "std.net.TcpListener",
        methods: &[
            m(
                "TcpListener.accept",
                &[S(Scalar::I32)],
                B("Result[TcpStream, NetError]"),
                Wait::May,
                None,
            ),
            m(
                "TcpListener.set_timeout",
                &[S(Scalar::I32), B("Duration?")],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "TcpListener.local_address",
                &[S(Scalar::I32)],
                B("Result[(string, u16), NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "TcpListener.close",
                &[S(Scalar::I32)],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m("TcpListener.dispose", &[S(Scalar::I32)], V, Wait::May, None),
        ],
    },
    HostTrait {
        key: "Net",
        std_path: "std.net.UdpSocket",
        methods: &[
            m(
                "UdpSocket.send_to",
                &[S(Scalar::I32), B("string"), S(Scalar::I32), B("List[u8]")],
                B("Result[void, NetError]"),
                Wait::May,
                Some(ResourceArg::Addr),
            ),
            m(
                "UdpSocket.receive",
                &[S(Scalar::I32), S(Scalar::I32)],
                B("Result[Datagram, NetError]"),
                Wait::May,
                None,
            ),
            m(
                "UdpSocket.set_timeout",
                &[S(Scalar::I32), B("Duration?")],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "UdpSocket.local_address",
                &[S(Scalar::I32)],
                B("Result[(string, u16), NetError]"),
                Wait::Never,
                None,
            ),
            m(
                "UdpSocket.close",
                &[S(Scalar::I32)],
                B("Result[void, NetError]"),
                Wait::Never,
                None,
            ),
            m("UdpSocket.dispose", &[S(Scalar::I32)], V, Wait::May, None),
        ],
    },
];

/// The host trait, capability or runner, whose std path is `std_path`.
#[must_use]
pub fn host_trait(std_path: &str) -> Option<&'static HostTrait> {
    TABLE.iter().chain(RUNNERS).find(|t| t.std_path == std_path)
}

/// The host handle trait whose std path is `std_path` (`HANDLES`).
#[must_use]
pub fn handle_trait(std_path: &str) -> Option<&'static HostTrait> {
    HANDLES.iter().find(|t| t.std_path == std_path)
}

/// Non-capability import modules (§16.4).
pub const RUNTIME_MODULES: &[&str] = &[
    "hd:rt",
    "hd:TestRunner",
    "hd:TestExecution",
    "hd:TestEngine",
];

/// The runtime's own imports (§17.2).
pub const RUNTIME_IMPORTS: &[(&str, &str)] = &[
    ("hd:rt", "block"),
    ("hd:rt", "abort"),
    ("hd:rt", "stderr"),
    ("hd:rt", "stdout"),
    ("hd:rt", "panic"),
    ("hd:rt", "fact"),
    ("hd:rt", "hash_seed"),
    ("hd:rt", "path_is_windows"),
    // A program that starts threads (`module.rt.thread.heap`): its shared
    // heap, a memory, the start of each thread, and a task's wait for one
    // to end (`module.rt.thread.running`).
    ("hd:rt", "heap"),
    ("hd:rt", "thread_spawn"),
    ("hd:rt", "thread_watch.start"),
    ("hd:rt", "thread_watch.finish"),
    // A program that runs steps (`std-remote.steps.run.named`): how its host
    // runs each (`std-durable.step-do`), and a run in an instance of its
    // own.
    ("hd:rt", "step_mode"),
    ("hd:rt", "step.start"),
    ("hd:rt", "step.finish"),
];

/// The host primitives, imports of module `hd:prim`: the std intrinsics
/// whose body is the host's (the `hd_resolve::intrinsics` table lists every
/// intrinsic, and the linear backend's `host_prim` lowers these).
pub const PRIMITIVES: &[&str] = &["string_lower", "string_upper", "snapshot_update"];

/// A Wasm import: module and name fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub module: String,
    pub name: String,
}

/// The imports one method produces (§17.2): one function, or a
/// `.start`/`.finish` pair when it may wait.
#[must_use]
pub fn imports_of(t: &HostTrait, method: &HostMethod) -> Vec<Import> {
    let module = format!("hd:{}", t.key);
    match method.wait {
        Wait::Never => vec![Import {
            module,
            name: method.name.to_owned(),
        }],
        Wait::May => vec![
            Import {
                module: module.clone(),
                name: format!("{}.start", method.name),
            },
            Import {
                module,
                name: format!("{}.finish", method.name),
            },
        ],
    }
}

/// `hd FILE.wasm`'s check (§16.4): is this import in the ABI table?
#[must_use]
pub fn is_known_import(module: &str, name: &str) -> bool {
    RUNTIME_IMPORTS
        .iter()
        .any(|(m, n)| *m == module && *n == name)
        || (module == "hd:prim" && PRIMITIVES.contains(&name))
        || (RUNTIME_MODULES.contains(&module) && module != "hd:rt")
        || TABLE.iter().chain(HANDLES).any(|t| {
            t.methods.iter().any(|m| {
                imports_of(t, m)
                    .iter()
                    .any(|i| i.module == module && i.name == name)
            })
        })
}

/// An operation handle (§17.2): 20 bits of slot, 11 of generation; never negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(pub u32);

impl Handle {
    pub const SLOT_BITS: u32 = 20;
    pub const GEN_BITS: u32 = 11;
    #[must_use]
    pub fn new(slot: u32, generation: u32) -> Handle {
        assert!(slot < (1 << Self::SLOT_BITS), "slot over 20 bits");
        Handle(((generation & ((1 << Self::GEN_BITS) - 1)) << Self::SLOT_BITS) | slot)
    }
    #[must_use]
    pub fn slot(self) -> u32 {
        self.0 & ((1 << Self::SLOT_BITS) - 1)
    }
    #[must_use]
    pub fn generation(self) -> u32 {
        self.0 >> Self::SLOT_BITS
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HANDLES, Handle, HostMethod, HostTrait, RUNNERS, S, Scalar, TABLE, V, Wait, imports_of,
        is_known_import, m,
    };

    #[test]
    fn waiting_methods_import_a_start_finish_pair() {
        let fs = TABLE.iter().find(|t| t.key == "FsRead").expect("FsRead");
        let i = imports_of(fs, &fs.methods[1]);
        assert_eq!(i.len(), 2);
        assert_eq!(
            (i[0].module.as_str(), i[0].name.as_str()),
            ("hd:FsRead", "read_text.start")
        );
        assert!(is_known_import("hd:Clock", "now"));
        assert!(is_known_import("hd:rt", "block"));
        assert!(is_known_import("hd:rt", "path_is_windows"));
        assert!(!is_known_import("hd:rt", "path_is_windows.start"));
        assert!(!is_known_import("hd:Clock", "now.start"));
        assert!(!is_known_import("env", "x"));
    }

    #[test]
    fn server_bridge_returns_providers_with_their_root_wire_shapes() -> Result<(), String> {
        let bridge = super::provider_bridge("std.http.HttpServer")
            .ok_or("server provider bridge is registered")?;
        assert_eq!(bridge.wire_path, "std.http.WireServer");
        assert_eq!(bridge.adapter, "std.http.server_provider");
        let server = TABLE
            .iter()
            .find(|t| t.key == "HttpServer")
            .ok_or("server root is registered")?;
        assert_eq!(super::public_provider_path(server), bridge.public_path);
        assert_eq!(server.methods.len(), 10);
        for (name, public, root) in [
            ("client", "std.http.Http", "Http"),
            ("clock", "std.time.Clock", "Clock"),
            ("console", "std.console.Console", "Console"),
        ] {
            assert!(
                server
                    .methods
                    .iter()
                    .any(|m| m.name == name && m.result == super::B(root))
            );
            let handle = super::handle_trait(public)
                .ok_or_else(|| format!("returned {public} has a handle ABI"))?;
            assert_eq!(handle.key, "HttpServer");
            let provider = TABLE
                .iter()
                .find(|t| t.key == root)
                .ok_or_else(|| format!("root {root} is registered"))?;
            assert_eq!(handle.methods.len(), provider.methods.len());
            for (returned, ordinary) in handle.methods.iter().zip(provider.methods) {
                assert_eq!(returned.name, format!("{root}.{}", ordinary.name));
                assert_eq!(returned.params.first(), Some(&S(Scalar::I32)));
                assert_eq!(&returned.params[1..], ordinary.params);
                assert_eq!(returned.result, ordinary.result);
                assert_eq!(returned.wait, ordinary.wait);
                assert_eq!(returned.resource, ordinary.resource);
                assert!(
                    imports_of(handle, returned)
                        .iter()
                        .all(|i| i.module == "hd:HttpServer")
                );
            }
        }
        Ok(())
    }

    #[test]
    fn handles_pack_slot_and_generation() {
        let h = Handle::new(0xF_FFFF, 0x7FF);
        assert_eq!(h.slot(), 0xF_FFFF);
        assert_eq!(h.generation(), 0x7FF);
        assert!(i32::try_from(h.0).is_ok(), "never negative");
    }

    #[test]
    fn table_mirrors_std_capability_traits() {
        let std = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/std");
        for t in TABLE.iter().chain(RUNNERS).chain(HANDLES) {
            let (module, name) = t.std_path.rsplit_once('.').expect("path");
            let file = std.join(format!(
                "{}.hd",
                module.trim_start_matches("std.").replace('.', "/")
            ));
            let text = std::fs::read_to_string(&file).expect("std file");
            // A handle trait may list supertraits, as `< AsyncDisposable`.
            assert!(
                text.contains(&format!("pub trait {name}:"))
                    || text.contains(&format!("pub trait {name} <")),
                "{} not in {}",
                t.std_path,
                file.display()
            );
            let supers = supertraits(&std, &text, name);
            for m in t.methods {
                // A handle's method is named `<Trait>.<method>`, and may be
                // a supertrait's, as `FileWriter.flush` is `Write`'s.
                let method = m.name.rsplit('.').next().unwrap_or(m.name);
                let inherited = supers
                    .iter()
                    .any(|(sup, sup_text)| declared(sup_text, sup).any(|(d, _)| d == method));
                assert!(
                    text.contains(&format!("fn {method}")) || inherited,
                    "{}.{} missing",
                    t.key,
                    m.name
                );
            }
            // Every abstract method needs a host row. A local default,
            // like an inherited one, links its hd body without a row
            // unless the host explicitly overrides it.
            for (method, _) in declared(&text, name).filter(|(_, default)| !default) {
                assert!(
                    t.methods
                        .iter()
                        .any(|m| m.name.rsplit('.').next() == Some(method)),
                    "{}.{method} has no ABI row",
                    t.std_path
                );
            }
        }
        // A handle's supertraits' abstract methods are its host methods
        // too, each a `<Trait>.<method>` row (boundary's `HandleTree::slots`).
        for t in HANDLES {
            let (module, name) = t.std_path.rsplit_once('.').expect("path");
            let file = std.join(format!(
                "{}.hd",
                module.trim_start_matches("std.").replace('.', "/")
            ));
            let text = std::fs::read_to_string(&file).expect("std file");
            let missing = missing_inherited_rows(t, name, &supertraits(&std, &text, name));
            assert!(
                missing.is_empty(),
                "{}'s inherited {missing:?} have no ABI row",
                t.std_path
            );
        }
    }

    /// The rows `<name>.<method>` handle `t` lacks for the methods its
    /// supertraits `supers` (each with its std source) leave abstract. A
    /// method with a default body links that body unless the host has a
    /// row of its own for it, as `File.flush` over `Write.flush!`
    /// (`trait.decl.default`, boundary's `HandleTree::links_body`).
    fn missing_inherited_rows(
        t: &HostTrait,
        name: &str,
        supers: &[(String, String)],
    ) -> Vec<String> {
        supers
            .iter()
            .flat_map(|(sup, text)| declared(text, sup))
            .filter(|&(_, default)| !default)
            .map(|(method, _)| format!("{name}.{method}"))
            .filter(|row| !t.methods.iter().any(|m| m.name == *row))
            .collect()
    }

    #[test]
    fn an_inherited_default_needs_no_row_and_an_abstract_method_does() {
        // The host overrides `close!`, a default.
        static ROWS: [HostMethod; 2] = [
            m(
                "Pipe.pull",
                &[S(Scalar::I32)],
                S(Scalar::I32),
                Wait::May,
                None,
            ),
            m("Pipe.close", &[S(Scalar::I32)], V, Wait::May, None),
        ];
        let std = include_str!("../tests/fixtures/inherited_defaults.hd");
        let supers = [("Source".to_owned(), std.to_owned())];
        let pipe = |methods| HostTrait {
            key: "Pipe",
            std_path: "std.x.Pipe",
            methods,
        };
        let missing = missing_inherited_rows(&pipe(&[]), "Pipe", &supers);
        assert_eq!(missing, ["Pipe.pull"]);
        assert!(missing_inherited_rows(&pipe(&ROWS), "Pipe", &supers).is_empty());
    }

    /// The direct supertraits of trait `name` in std source `text`, each
    /// with the text of the std file that declares it.
    /// cost: one read of std's top-level files per supertrait of a handle
    /// trait, a handful in all.
    /// Every host reads an `i32` scalar argument unsigned, as a wasm32
    /// `usize` (an address, a length, a count, a port or a handle number):
    /// so no std host method takes a signed 32-bit or narrower integer.
    #[test]
    fn no_std_host_method_takes_a_signed_scalar() {
        let std = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/std");
        for t in TABLE.iter().chain(RUNNERS).chain(HANDLES) {
            let (module, name) = t.std_path.rsplit_once('.').expect("path");
            let file = std.join(format!(
                "{}.hd",
                module.trim_start_matches("std.").replace('.', "/")
            ));
            let text = std::fs::read_to_string(&file).expect("std file");
            let mut traits = vec![(name.to_owned(), text.clone())];
            traits.extend(supertraits(&std, &text, name));
            for m in t.methods {
                let method = m.name.rsplit('.').next().unwrap_or(m.name);
                let params = (traits.iter())
                    .find_map(|(tr, tx)| parameters(tx, tr, method))
                    .unwrap_or_else(|| panic!("{}.{} is not declared", t.key, m.name));
                for ty in params {
                    assert!(
                        !matches!(ty.as_str(), "i8" | "i16" | "i32"),
                        "{}.{} takes a signed `{ty}`, which a host reads unsigned",
                        t.key,
                        m.name
                    );
                }
            }
        }
    }

    /// The parameter types, `self` left out, of method `method` that trait
    /// `name` declares in std source `text`.
    fn parameters(text: &str, name: &str, method: &str) -> Option<Vec<String>> {
        let body = [":", "[", " <"]
            .iter()
            .find_map(|end| text.split_once(&format!("pub trait {name}{end}")))?
            .1;
        let lines = (body.lines().skip(1))
            .take_while(|l| l.is_empty() || l.starts_with(' ') || l.starts_with('#'));
        let mut signature = String::new();
        for l in lines {
            if signature.is_empty() {
                let Some(rest) = l.strip_prefix("    fn ") else {
                    continue;
                };
                if !rest
                    .strip_prefix(method)
                    .is_some_and(|r| r.starts_with(['(', '!', '[']))
                {
                    continue;
                }
            }
            signature.push_str(l.trim());
            if signature.contains(')') {
                break;
            }
        }
        let (_, list) = signature.split_once('(')?;
        let (list, _) = list.split_once(')')?;
        let mut depth = 0i32;
        let mut parts = vec![String::new()];
        for c in list.chars() {
            match c {
                '[' | '(' => depth += 1,
                ']' | ')' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(String::new());
                    continue;
                }
                _ => {}
            }
            parts.last_mut()?.push(c);
        }
        Some(
            parts
                .iter()
                .filter_map(|p| Some(p.split_once(':')?.1.trim().to_owned()))
                .collect(),
        )
    }

    fn supertraits(std: &std::path::Path, text: &str, name: &str) -> Vec<(String, String)> {
        let Some((_, supers)) = text.split_once(&format!("pub trait {name} <")) else {
            return Vec::new();
        };
        let supers = supers.lines().next().unwrap_or("").trim_end_matches(':');
        supers
            .split('&')
            .map(|s| s.split('[').next().unwrap_or(s).trim().to_owned())
            .map(|sup| {
                // cost: test-only, once per test run: one scan of lib/std's
                // top-level files per supertrait, two passes per handle trait.
                let text = std::fs::read_dir(std)
                    .expect("std dir")
                    .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
                    .find(|text| {
                        [":", "[", " <"]
                            .iter()
                            .any(|end| text.contains(&format!("pub trait {sup}{end}")))
                    })
                    .unwrap_or_else(|| panic!("the supertrait {sup} of {name} is not in std"));
                (sup, text)
            })
            .collect()
    }

    /// The methods trait `name` declares in std source `text`, each with
    /// whether it has a default body: its signature, which may wrap, ends
    /// in `:`.
    fn declared<'t>(text: &'t str, name: &str) -> impl Iterator<Item = (&'t str, bool)> {
        let body = [":", "[", " <"]
            .iter()
            .find_map(|end| text.split_once(&format!("pub trait {name}{end}")))
            .map_or("", |(_, rest)| rest);
        let lines: Vec<&str> = (body.lines().skip(1))
            .take_while(|l| l.is_empty() || l.starts_with(' ') || l.starts_with('#'))
            .collect();
        (0..lines.len()).filter_map(move |k| {
            let l = lines[k].strip_prefix("    fn ")?;
            let name = l
                .split(['(', '['])
                .next()
                .unwrap_or(l)
                .trim_end_matches('!');
            // A wrapped signature's last line closes its parameter list at
            // the method's indent.
            let last = if l.trim_end().ends_with('(') {
                (lines[k..].iter()).find(|s| s.starts_with("    )"))?
            } else {
                lines[k]
            };
            Some((name, last.trim_end().ends_with(':')))
        })
    }
}
