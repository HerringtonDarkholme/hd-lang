//! The host ABI's wasmtime codecs and method descriptors, generated from
//! the ABI model (`host/gen/abi.json`) by
//! `crates/hd_host_abi/tests/abi_model.rs`. Do not edit: `HD_BLESS=1
//! cargo test -p hd_host_abi --test abi_model` rewrites it. `codec.rs`
//! says how each value crosses.
//!
//! Each std type a host method crosses is a Rust type of the same name
//! and shape: a data type a struct, an enum an enum, a newtype a tuple
//! struct, a host handle a `Handle`; `T?` is `Option`, `List[T]` a
//! `Vec` and `string` a `String`.

use hd_host_abi::{Codec, ResourceArg, Scalar, Wait};

use crate::codec::{Handle, wire_enum, wire_struct};

wire_struct! {
    /// `BatchResult` of `lib/std/testing/engine.hd`.
    pub struct BatchResult {
        pub passed: usize,
        pub stopped: Option<CaseRecord>,
    }
}

wire_enum! {
    /// `BodyError` of `lib/std/http.hd`.
    pub enum BodyError {
        0 => Used,
        1 => Json { error: JsonError },
        2 => JsonWrite { error: JsonWriteError },
        3 => Form { error: FormError },
        4 => TooLarge { limit: usize },
        5 => Streamed,
    }
}

wire_enum! {
    /// `CancelReason` of `lib/std/http.hd`.
    pub enum CancelReason {
        0 => Disconnected,
        1 => Deadline,
        2 => Stopping,
    }
}

wire_struct! {
    /// `CaseRecord` of `lib/std/testing/engine.hd`.
    pub struct CaseRecord {
        pub request: Option<CaseRequest>,
        pub buffer: Option<Vec<u8>>,
        pub failed: bool,
        pub ended: bool,
        pub skipped: Option<String>,
        pub category: Option<String>,
        pub message: Option<String>,
        pub frames: Vec<i64>,
        pub shown: Option<String>,
        pub reused: bool,
    }
}

wire_struct! {
    /// `CaseRequest` of `lib/std/testing.hd`.
    pub struct CaseRequest {
        pub example: Option<usize>,
        pub seed: i64,
        pub size: i32,
        pub replay: Vec<i64>,
        pub mode: i32,
    }
}

/// `ChildOutput`, a host handle: its handle number.
pub type ChildOutput = Handle;

/// `ChildProcess`, a host handle: its handle number.
pub type ChildProcess = Handle;

/// `ChildStdin`, a host handle: its handle number.
pub type ChildStdin = Handle;

/// `Clock`, a host handle: its handle number.
pub type Clock = Handle;

wire_struct! {
    /// `Command` of `lib/std/process.hd`.
    pub struct Command {
        pub program: String,
        pub args: Vec<String>,
        pub env: Vec<(String, Option<String>)>,
        pub current_dir: Option<Path>,
        pub stdin: String,
        pub stdout: Option<Stdio>,
        pub stderr: Option<Stdio>,
        pub input: Option<Stdio>,
        pub env_cleared: bool,
        pub stdin_bytes: Option<Vec<u8>>,
    }
}

/// `Console`, a host handle: its handle number.
pub type Console = Handle;

wire_enum! {
    /// `ConsoleError` of `lib/std/console.hd`.
    pub enum ConsoleError {
        0 => Closed,
        1 => NotGranted { stream: ConsoleStream },
        2 => Other { code: i32 },
    }
}

wire_enum! {
    /// `ConsoleStream` of `lib/std/console.hd`.
    pub enum ConsoleStream {
        0 => Stdout,
        1 => Stderr,
        2 => Stdin,
    }
}

wire_enum! {
    /// `CrossError` of `lib/std/remote.hd`.
    pub enum CrossError {
        0 => Unreachable,
        1 => Unknown,
        2 => OtherBuild,
        3 => WrongHome,
    }
}

wire_struct! {
    /// `Datagram` of `lib/std/net.hd`.
    pub struct Datagram {
        pub bytes: Vec<u8>,
        pub host: String,
        pub port: u16,
    }
}

wire_struct! {
    /// `Duration` of `lib/std/time.hd`.
    pub struct Duration {
        pub nanos: i64,
    }
}

wire_enum! {
    /// `EngineInput` of `lib/std/testing/engine.hd`.
    pub enum EngineInput {
        0 => Start { spec: PropertySpec },
        1 => Ran { record: CaseRecord },
        2 => Batched { result: BatchResult },
    }
}

wire_enum! {
    /// `EngineStep` of `lib/std/testing/engine.hd`.
    pub enum EngineStep {
        0 => Run { run: RunRequest },
        1 => Batch { request: CaseRequest, count: usize },
        2 => Report { report: PropertyReport },
    }
}

wire_struct! {
    /// `Entry` of `lib/std/fs.hd`.
    pub struct Entry {
        pub path: Path,
        pub kind: EntryKind,
        pub size: u64,
        pub modified: Option<Timestamp>,
        pub mode: Option<u32>,
        pub name: String,
        pub changed: Option<Timestamp>,
        pub file_id: Option<FileId>,
        pub accessed: Option<Timestamp>,
        pub created: Option<Timestamp>,
        pub readonly: bool,
    }
}

wire_enum! {
    /// `EntryKind` of `lib/std/fs.hd`.
    pub enum EntryKind {
        0 => File,
        1 => Directory,
        2 => Symlink,
        3 => Fifo,
        4 => Socket,
        5 => BlockDevice,
        6 => CharDevice,
        7 => Other,
    }
}

/// `File`, a host handle: its handle number.
pub type File = Handle;

wire_struct! {
    /// `FileId` of `lib/std/fs.hd`.
    pub struct FileId {
        pub volume: u64,
        pub index: u64,
    }
}

wire_struct! {
    /// `FileTimes` of `lib/std/fs.hd`.
    pub struct FileTimes {
        pub accessed: Option<Timestamp>,
        pub modified: Option<Timestamp>,
    }
}

/// `FileWriter`, a host handle: its handle number.
pub type FileWriter = Handle;

wire_enum! {
    /// `FormError` of `lib/std/url_internal.hd`.
    pub enum FormError {
        0 => Unsupported { field: String },
        1 => Missing { field: String },
        2 => Invalid { field: String, text: String },
    }
}

wire_enum! {
    /// `FsError` of `lib/std/fs.hd`.
    pub enum FsError {
        0 => NotFound { path: Path },
        1 => PermissionDenied { path: Path },
        2 => NotGranted { path: Path },
        3 => AlreadyExists { path: Path },
        4 => NotADirectory { path: Path },
        5 => IsADirectory { path: Path },
        6 => InvalidUtf8 { path: Path },
        7 => Other { message: String },
    }
}

wire_enum! {
    /// `HostError` of `lib/std/host.hd`.
    pub enum HostError {
        0 => NotGranted { subject: String },
        1 => Unsupported { name: String },
        2 => Other { message: String },
        3 => InvalidValue { name: String, reason: String },
        4 => Missing { name: String },
    }
}

/// `Http`, a host handle: its handle number.
pub type Http = Handle;

wire_struct! {
    /// `Instant` of `lib/std/time.hd`.
    pub struct Instant {
        pub seconds: i64,
        pub nanos: u32,
    }
}

wire_enum! {
    /// `IoError` of `lib/std/io.hd`.
    pub enum IoError {
        0 => Closed,
        1 => NotGranted { subject: String },
        2 => InvalidUtf8,
        3 => Other { message: String },
        4 => InvalidData { message: String },
        5 => UnexpectedEof,
        6 => NotFound { message: String },
        7 => PermissionDenied { message: String },
        8 => Interrupted { message: String },
        9 => WouldBlock { message: String },
        10 => TimedOut { message: String },
    }
}

wire_enum! {
    /// `JsonError` of `lib/std/encoding/json.hd`.
    pub enum JsonError {
        0 => UnexpectedEnd { position: usize },
        1 => UnexpectedCharacter { position: usize },
        2 => InvalidEscape { position: usize },
        3 => LoneSurrogate { position: usize },
        4 => ControlCharacter { position: usize },
        5 => NumberOutOfRange { position: usize },
        6 => NestingTooDeep { position: usize },
        7 => WrongType { path: String, expected: String },
        8 => MissingField { path: String },
        9 => DuplicateField { path: String },
        10 => UnknownVariant { path: String, name: String },
    }
}

wire_enum! {
    /// `JsonWriteError` of `lib/std/encoding/json.hd`.
    pub enum JsonWriteError {
        0 => DuplicateKey { path: String },
        1 => InvalidTaggedPayload { path: String },
        2 => InvalidFlatten { path: String },
        3 => InvalidCall { path: String, expected: String },
    }
}

wire_enum! {
    /// `Method` of `lib/std/http.hd`.
    pub enum Method {
        0 => Get,
        1 => Head,
        2 => Post,
        3 => Put,
        4 => Patch,
        5 => Delete,
        6 => Options,
        7 => Other { name: String },
    }
}

wire_enum! {
    /// `NetError` of `lib/std/net.hd`.
    pub enum NetError {
        0 => NotGranted { address: String },
        1 => InvalidAddress { address: String },
        2 => Dns { host: String },
        3 => Refused { address: String },
        4 => Timeout,
        5 => Closed,
        6 => Other { message: String },
    }
}

wire_struct! {
    /// `OpenOptions` of `lib/std/fs.hd`.
    pub struct OpenOptions {
        pub read_access: bool,
        pub write_access: bool,
        pub append_access: bool,
        pub truncate_file: bool,
        pub create_file: bool,
        pub create_new_file: bool,
    }
}

wire_struct! {
    /// `Path` of `lib/std/path.hd`.
    pub struct Path(pub String);
}

wire_enum! {
    /// `ProcessError` of `lib/std/process.hd`.
    pub enum ProcessError {
        0 => NotFound { program: String },
        1 => PermissionDenied { program: String },
        2 => NotGranted,
        3 => Other { message: String },
        4 => Exited { output: ProcessOutput },
        5 => OutputNotGranted { path: String },
    }
}

wire_struct! {
    /// `ProcessOutput` of `lib/std/process.hd`.
    pub struct ProcessOutput {
        pub stdout: String,
        pub stderr: String,
        pub status: i32,
        pub signal: Option<i32>,
        pub program: String,
    }
}

wire_struct! {
    /// `ProcessOutputBytes` of `lib/std/process.hd`.
    pub struct ProcessOutputBytes {
        pub stdout: Vec<u8>,
        pub stderr: Vec<u8>,
        pub status: i32,
        pub signal: Option<i32>,
        pub program: String,
    }
}

wire_struct! {
    /// `PropertyReport` of `lib/std/testing/engine.hd`.
    pub struct PropertyReport {
        pub keep: bool,
        pub failed: bool,
        pub run: Option<usize>,
        pub panicked: bool,
        pub stderr: String,
        pub input: Option<String>,
        pub skipped: Option<String>,
        pub failure: Option<String>,
        pub notice: Option<String>,
        pub regression: Option<String>,
        pub shrink: Option<String>,
    }
}

wire_struct! {
    /// `PropertySpec` of `lib/std/testing/engine.hd`.
    pub struct PropertySpec {
        pub cases: usize,
        pub shrink: usize,
        pub examples: usize,
        pub seed: i64,
        pub saved: Option<String>,
        pub expect_panic: Option<String>,
        pub classes: String,
        pub strict: bool,
    }
}

wire_enum! {
    /// `RequestEnd` of `lib/std/http.hd`.
    pub enum RequestEnd {
        0 => Completed,
        1 => Failed,
        2 => Abandoned,
    }
}

wire_struct! {
    /// `RequestId` of `lib/std/http.hd`.
    pub struct RequestId {
        pub generation: u64,
        pub sequence: u64,
    }
}

wire_struct! {
    /// `RunRequest` of `lib/std/testing/engine.hd`.
    pub struct RunRequest {
        pub request: CaseRequest,
        pub fresh: bool,
        pub keep: bool,
        pub fallback: Option<PropertyReport>,
    }
}

wire_enum! {
    /// `SeekFrom` of `lib/std/io.hd`.
    pub enum SeekFrom {
        0 => Start { position: u64 },
        1 => End { offset: i64 },
        2 => Current { offset: i64 },
    }
}

wire_enum! {
    /// `ServerError` of `lib/std/http.hd`.
    pub enum ServerError {
        0 => Listen { address: String, message: String },
        1 => NotGranted { address: String },
        2 => Closed,
        3 => Expired,
        4 => Other { message: String },
    }
}

wire_struct! {
    /// `ServerLimits` of `lib/std/http.hd`.
    pub struct ServerLimits {
        pub concurrency: usize,
        pub deadline: Duration,
        pub cleanup: Duration,
        pub after: Duration,
        pub drain: Duration,
        pub body: usize,
        pub headers: usize,
    }
}

wire_enum! {
    /// `Signal` of `lib/std/host.hd`.
    pub enum Signal {
        0 => Interrupt,
        1 => Terminate,
        2 => Hangup,
    }
}

/// `StdinHandle`, a host handle: its handle number.
pub type StdinHandle = Handle;

wire_enum! {
    /// `Stdio` of `lib/std/process.hd`.
    pub enum Stdio {
        0 => Inherit,
        1 => Null,
        2 => Append { path: Path },
        3 => Piped,
        4 => Stdout,
        5 => Handle { source: StdioSource },
    }
}

wire_struct! {
    /// `StdioSource` of `lib/std/process.hd`.
    pub struct StdioSource {
        pub kind: u32,
        pub id: u64,
    }
}

/// `TcpListener`, a host handle: its handle number.
pub type TcpListener = Handle;

/// `TcpStream`, a host handle: its handle number.
pub type TcpStream = Handle;

wire_struct! {
    /// `TerminalSize` of `lib/std/console.hd`.
    pub struct TerminalSize {
        pub columns: u16,
        pub rows: u16,
    }
}

wire_struct! {
    /// `Timestamp` of `lib/std/time.hd`.
    pub struct Timestamp {
        pub seconds: i64,
        pub nanos: u32,
    }
}

/// `UdpSocket`, a host handle: its handle number.
pub type UdpSocket = Handle;

wire_enum! {
    /// `WireHttpError` of `lib/std/http.hd`.
    pub enum WireHttpError {
        0 => NotGranted { host: String },
        1 => InvalidUrl { url: String },
        2 => Dns { host: String },
        3 => Connect { message: String },
        4 => Tls { message: String },
        5 => Timeout,
        6 => TooManyRedirects { url: String },
        7 => Other { message: String },
        8 => Status { response: WireResponse },
        9 => InvalidHeader { name: String },
        10 => Body { error: BodyError },
        11 => InvalidContentEncoding { encoding: String },
        12 => OutputTooLarge,
        13 => UnsupportedSetting { name: String },
    }
}

wire_struct! {
    /// `WireIdentity` of `lib/std/http.hd`.
    pub struct WireIdentity {
        pub certificate_chain: String,
        pub private_key: String,
    }
}

wire_struct! {
    /// `WireIncoming` of `lib/std/http.hd`.
    pub struct WireIncoming {
        pub id: RequestId,
        pub request: WireRequest,
        pub more: bool,
        pub client_address: String,
        pub budget: Duration,
        pub scoped: bool,
    }
}

wire_struct! {
    /// `WireRequest` of `lib/std/http.hd`.
    pub struct WireRequest {
        pub method: Method,
        pub url: String,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
        pub redirects: usize,
        pub dns_servers: Option<Vec<String>>,
        pub tls_roots: Vec<String>,
        pub tls_identity: Option<WireIdentity>,
        pub connect_timeout: Option<Duration>,
        pub tls_handshake_timeout: Option<Duration>,
        pub response_header_timeout: Option<Duration>,
        pub body_read_timeout: Option<Duration>,
    }
}

wire_struct! {
    /// `WireResponse` of `lib/std/http.hd`.
    pub struct WireResponse {
        pub status: u16,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
        pub url: String,
    }
}

/// `Write`, a host handle: its handle number.
pub type Write = Handle;

/// A host method of the ABI model, by its trait key and name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    ConsoleWriteSync,
    ConsoleWriteErrorSync,
    ConsoleStdout,
    ConsoleStderr,
    ConsoleIsTerminal,
    ConsoleTerminalSize,
    ConsoleInputReadLine,
    ConsoleInputReadAll,
    ConsoleInputStdin,
    ClockNow,
    ClockMonotonic,
    ClockSleep,
    FsReadReadBytes,
    FsReadReadText,
    FsReadListDir,
    FsReadStat,
    FsReadLstat,
    FsReadReadLink,
    FsReadCanonicalize,
    FsReadOpen,
    FsWriteCreateTempDir,
    FsWriteRemoveTempDir,
    FsWriteRemoveDirAll,
    FsWriteWriteBytes,
    FsWriteWriteText,
    FsWriteAppendText,
    FsWriteAppendBytes,
    FsWriteCreateDir,
    FsWriteRemoveFile,
    FsWriteRemoveDir,
    FsWriteCreateDirAll,
    FsWriteRemove,
    FsWriteRename,
    FsWriteCopy,
    FsWriteSymlink,
    FsWriteHardLink,
    FsWriteSetReadonly,
    FsWriteSetPermissions,
    FsWriteOpenOptions,
    FsWriteCreate,
    RandomNextU64,
    RandomFill,
    HttpSend,
    HttpServerStart,
    HttpServerAccept,
    HttpServerRead,
    HttpServerRespond,
    HttpServerWrite,
    HttpServerCancelled,
    HttpServerFinish,
    HttpServerClient,
    HttpServerClock,
    HttpServerConsole,
    WorkersSend,
    NetLookup,
    NetConnect,
    NetListen,
    NetBindUdp,
    ProcessRun,
    ProcessOutputBytes,
    ProcessStatus,
    ProcessSpawn,
    ProcessWhich,
    ProcessId,
    SysOs,
    SysArch,
    SysHostname,
    SysCpuCount,
    SysCurrentDir,
    SysCurrentExe,
    SysAbsolute,
    SignalsWait,
    EnvGet,
    EnvNames,
    EnvVars,
    ArgsProgram,
    ArgsList,
    WorkerPortNext,
    WorkerPortReply,
    TestRunnerRow,
    TestRunnerReportTimeout,
    TestRunnerSnapshotCheck,
    TestRunnerTempDir,
    TestRunnerSkip,
    TestExecutionRequest,
    TestExecutionBuffer,
    TestExecutionShow,
    TestEngineInput,
    TestEngineAnswer,
    HttpServerHttpSend,
    HttpServerClockNow,
    HttpServerClockMonotonic,
    HttpServerClockSleep,
    HttpServerConsoleWriteSync,
    HttpServerConsoleWriteErrorSync,
    HttpServerConsoleStdout,
    HttpServerConsoleStderr,
    HttpServerConsoleIsTerminal,
    HttpServerConsoleTerminalSize,
    ConsoleWriteWrite,
    ConsoleWriteFlush,
    FsReadFileHostHandle,
    FsReadFileRead,
    FsReadFileReadAt,
    FsReadFileSize,
    FsReadFileWrite,
    FsReadFileFlush,
    FsReadFileSetLen,
    FsReadFileSyncAll,
    FsReadFileSyncData,
    FsReadFileSeek,
    FsReadFileMetadata,
    FsReadFileSetTimes,
    FsReadFileDispose,
    FsWriteFileWriterWrite,
    FsWriteFileWriterFlush,
    FsWriteFileWriterDispose,
    ProcessChildProcessId,
    ProcessChildProcessKill,
    ProcessChildProcessTerminate,
    ProcessChildProcessWait,
    ProcessChildProcessTryWait,
    ProcessChildProcessTakeStdin,
    ProcessChildProcessTakeStdout,
    ProcessChildProcessTakeStderr,
    ProcessChildProcessRelease,
    ProcessChildStdinHostHandle,
    ProcessChildStdinWrite,
    ProcessChildStdinFlush,
    ProcessChildStdinClose,
    ProcessChildOutputHostHandle,
    ProcessChildOutputRead,
    ConsoleInputStdinHandleRead,
    NetTcpStreamRead,
    NetTcpStreamWrite,
    NetTcpStreamSetTimeout,
    NetTcpStreamSetNodelay,
    NetTcpStreamSetKeepalive,
    NetTcpStreamClose,
    NetTcpStreamDispose,
    NetTcpListenerAccept,
    NetTcpListenerSetTimeout,
    NetTcpListenerLocalAddress,
    NetTcpListenerClose,
    NetTcpListenerDispose,
    NetUdpSocketSendTo,
    NetUdpSocketReceive,
    NetUdpSocketSetTimeout,
    NetUdpSocketLocalAddress,
    NetUdpSocketClose,
    NetUdpSocketDispose,
}

/// A host method (`crates/hd_run_wasmtime/DESIGN.md` §17.2): `wait` is
/// `Never` for one import or `May` for `.start` and `.finish`;
/// `resource` names the argument a grant checks; each parameter and the
/// result is a scalar or a value of the std type it names in the
/// exchange buffer.
#[derive(Debug)]
pub struct HostMethod {
    pub id: Id,
    pub module: &'static str,
    pub name: &'static str,
    pub wait: Wait,
    pub resource: Option<ResourceArg>,
    pub params: &'static [Codec],
    pub result: Codec,
}

impl HostMethod {
    const fn new(
        id: Id,
        module: &'static str,
        name: &'static str,
        wait: Wait,
        resource: Option<ResourceArg>,
        params: &'static [Codec],
        result: Codec,
    ) -> Self {
        Self {
            id,
            module,
            name,
            wait,
            resource,
            params,
            result,
        }
    }
}

/// Each host method by import module and name: its id, module, name,
/// wait, resource, parameters and result.
#[rustfmt::skip]
pub static METHODS: &[HostMethod] = &[
    HostMethod::new(Id::ConsoleWriteSync, "hd:Console", "write_sync", Wait::Never, None,
        &[Codec::Buffer("string")], Codec::Buffer("Result[void, ConsoleError]")),
    HostMethod::new(Id::ConsoleWriteErrorSync, "hd:Console", "write_error_sync", Wait::Never, None,
        &[Codec::Buffer("string")], Codec::Buffer("Result[void, ConsoleError]")),
    HostMethod::new(Id::ConsoleStdout, "hd:Console", "stdout", Wait::Never, None,
        &[], Codec::Buffer("Write")),
    HostMethod::new(Id::ConsoleStderr, "hd:Console", "stderr", Wait::Never, None,
        &[], Codec::Buffer("Write")),
    HostMethod::new(Id::ConsoleIsTerminal, "hd:Console", "is_terminal", Wait::Never, None,
        &[Codec::Buffer("ConsoleStream")], Codec::Buffer("bool")),
    HostMethod::new(Id::ConsoleTerminalSize, "hd:Console", "terminal_size", Wait::Never, None,
        &[Codec::Buffer("ConsoleStream")], Codec::Buffer("Result[TerminalSize?, ConsoleError]")),
    HostMethod::new(Id::ConsoleInputReadLine, "hd:ConsoleInput", "read_line", Wait::May, None,
        &[], Codec::Buffer("Result[string?, ConsoleError]")),
    HostMethod::new(Id::ConsoleInputReadAll, "hd:ConsoleInput", "read_all", Wait::May, None,
        &[], Codec::Buffer("Result[string, ConsoleError]")),
    HostMethod::new(Id::ConsoleInputStdin, "hd:ConsoleInput", "stdin", Wait::Never, None,
        &[], Codec::Buffer("StdinHandle")),
    HostMethod::new(Id::ClockNow, "hd:Clock", "now", Wait::Never, None,
        &[], Codec::Buffer("Timestamp")),
    HostMethod::new(Id::ClockMonotonic, "hd:Clock", "monotonic", Wait::Never, None,
        &[], Codec::Buffer("Instant")),
    HostMethod::new(Id::ClockSleep, "hd:Clock", "sleep", Wait::May, None,
        &[Codec::Scalar(Scalar::I64)], Codec::Void),
    HostMethod::new(Id::FsReadReadBytes, "hd:FsRead", "read_bytes", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[List[u8], FsError]")),
    HostMethod::new(Id::FsReadReadText, "hd:FsRead", "read_text", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[string, FsError]")),
    HostMethod::new(Id::FsReadListDir, "hd:FsRead", "list_dir", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[List[Entry], FsError]")),
    HostMethod::new(Id::FsReadStat, "hd:FsRead", "stat", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[Entry?, FsError]")),
    HostMethod::new(Id::FsReadLstat, "hd:FsRead", "lstat", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[Entry?, FsError]")),
    HostMethod::new(Id::FsReadReadLink, "hd:FsRead", "read_link", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[Path?, FsError]")),
    HostMethod::new(Id::FsReadCanonicalize, "hd:FsRead", "canonicalize", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[Path, FsError]")),
    HostMethod::new(Id::FsReadOpen, "hd:FsRead", "open", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[File, FsError]")),
    HostMethod::new(Id::FsWriteCreateTempDir, "hd:FsWrite", "create_temp_dir", Wait::May, None,
        &[Codec::Buffer("string")], Codec::Buffer("Result[Path, FsError]")),
    HostMethod::new(Id::FsWriteRemoveTempDir, "hd:FsWrite", "remove_temp_dir", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteRemoveDirAll, "hd:FsWrite", "remove_dir_all", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteWriteBytes, "hd:FsWrite", "write_bytes", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteWriteText, "hd:FsWrite", "write_text", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("string")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteAppendText, "hd:FsWrite", "append_text", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("string")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteAppendBytes, "hd:FsWrite", "append_bytes", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteCreateDir, "hd:FsWrite", "create_dir", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteRemoveFile, "hd:FsWrite", "remove_file", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteRemoveDir, "hd:FsWrite", "remove_dir", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteCreateDirAll, "hd:FsWrite", "create_dir_all", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteRemove, "hd:FsWrite", "remove", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteRename, "hd:FsWrite", "rename", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteCopy, "hd:FsWrite", "copy", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteSymlink, "hd:FsWrite", "symlink", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteHardLink, "hd:FsWrite", "hard_link", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("Path")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteSetReadonly, "hd:FsWrite", "set_readonly", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("bool")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteSetPermissions, "hd:FsWrite", "set_permissions", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("u32")], Codec::Buffer("Result[void, FsError]")),
    HostMethod::new(Id::FsWriteOpenOptions, "hd:FsWrite", "open_options", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path"), Codec::Buffer("OpenOptions")], Codec::Buffer("Result[File, FsError]")),
    HostMethod::new(Id::FsWriteCreate, "hd:FsWrite", "create", Wait::May, Some(ResourceArg::Path),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[FileWriter?, FsError]")),
    HostMethod::new(Id::RandomNextU64, "hd:Random", "next_u64", Wait::Never, None,
        &[], Codec::Scalar(Scalar::I64)),
    HostMethod::new(Id::RandomFill, "hd:Random", "fill", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("List[u8]")),
    HostMethod::new(Id::HttpSend, "hd:Http", "send", Wait::May, Some(ResourceArg::Host),
        &[Codec::Buffer("WireRequest")], Codec::Buffer("Result[WireResponse, WireHttpError]")),
    HostMethod::new(Id::HttpServerStart, "hd:HttpServer", "start", Wait::May, None,
        &[Codec::Buffer("ServerLimits")], Codec::Buffer("Result[ServerLimits, ServerError]")),
    HostMethod::new(Id::HttpServerAccept, "hd:HttpServer", "accept", Wait::May, None,
        &[], Codec::Buffer("Result[WireIncoming?, ServerError]")),
    HostMethod::new(Id::HttpServerRead, "hd:HttpServer", "read", Wait::May, None,
        &[Codec::Buffer("RequestId"), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[List[u8], ServerError]")),
    HostMethod::new(Id::HttpServerRespond, "hd:HttpServer", "respond", Wait::May, None,
        &[Codec::Buffer("RequestId"), Codec::Buffer("WireResponse"), Codec::Buffer("bool")], Codec::Buffer("Result[void, ServerError]")),
    HostMethod::new(Id::HttpServerWrite, "hd:HttpServer", "write", Wait::May, None,
        &[Codec::Buffer("RequestId"), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, ServerError]")),
    HostMethod::new(Id::HttpServerCancelled, "hd:HttpServer", "cancelled", Wait::May, None,
        &[Codec::Buffer("RequestId")], Codec::Buffer("CancelReason")),
    HostMethod::new(Id::HttpServerFinish, "hd:HttpServer", "finish", Wait::Never, None,
        &[Codec::Buffer("RequestId"), Codec::Buffer("RequestEnd")], Codec::Void),
    HostMethod::new(Id::HttpServerClient, "hd:HttpServer", "client", Wait::Never, None,
        &[Codec::Buffer("RequestId")], Codec::Buffer("Http")),
    HostMethod::new(Id::HttpServerClock, "hd:HttpServer", "clock", Wait::Never, None,
        &[Codec::Buffer("RequestId")], Codec::Buffer("Clock")),
    HostMethod::new(Id::HttpServerConsole, "hd:HttpServer", "console", Wait::Never, None,
        &[Codec::Buffer("RequestId")], Codec::Buffer("Console")),
    HostMethod::new(Id::WorkersSend, "hd:Workers", "send", Wait::May, None,
        &[Codec::Buffer("List[u8]")], Codec::Buffer("Result[List[u8], CrossError]")),
    HostMethod::new(Id::NetLookup, "hd:Net", "lookup", Wait::May, Some(ResourceArg::Host),
        &[Codec::Buffer("string")], Codec::Buffer("Result[List[string], NetError]")),
    HostMethod::new(Id::NetConnect, "hd:Net", "connect", Wait::May, Some(ResourceArg::Addr),
        &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[TcpStream, NetError]")),
    HostMethod::new(Id::NetListen, "hd:Net", "listen", Wait::May, Some(ResourceArg::Addr),
        &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[TcpListener, NetError]")),
    HostMethod::new(Id::NetBindUdp, "hd:Net", "bind_udp", Wait::May, Some(ResourceArg::Addr),
        &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[UdpSocket, NetError]")),
    HostMethod::new(Id::ProcessRun, "hd:Process", "run", Wait::May, Some(ResourceArg::Program),
        &[Codec::Buffer("Command")], Codec::Buffer("Result[ProcessOutput, ProcessError]")),
    HostMethod::new(Id::ProcessOutputBytes, "hd:Process", "output_bytes", Wait::May, Some(ResourceArg::Program),
        &[Codec::Buffer("Command")], Codec::Buffer("Result[ProcessOutputBytes, ProcessError]")),
    HostMethod::new(Id::ProcessStatus, "hd:Process", "status", Wait::May, Some(ResourceArg::Program),
        &[Codec::Buffer("Command")], Codec::Buffer("Result[i32, ProcessError]")),
    HostMethod::new(Id::ProcessSpawn, "hd:Process", "spawn", Wait::May, Some(ResourceArg::Program),
        &[Codec::Buffer("Command")], Codec::Buffer("Result[ChildProcess, ProcessError]")),
    HostMethod::new(Id::ProcessWhich, "hd:Process", "which", Wait::May, Some(ResourceArg::Program),
        &[Codec::Buffer("string")], Codec::Buffer("Result[Path?, ProcessError]")),
    HostMethod::new(Id::ProcessId, "hd:Process", "id", Wait::Never, None,
        &[], Codec::Scalar(Scalar::I32)),
    HostMethod::new(Id::SysOs, "hd:Sys", "os", Wait::Never, Some(ResourceArg::SysName),
        &[], Codec::Buffer("Result[string, HostError]")),
    HostMethod::new(Id::SysArch, "hd:Sys", "arch", Wait::Never, Some(ResourceArg::SysName),
        &[], Codec::Buffer("Result[string, HostError]")),
    HostMethod::new(Id::SysHostname, "hd:Sys", "hostname", Wait::Never, Some(ResourceArg::SysName),
        &[], Codec::Buffer("Result[string, HostError]")),
    HostMethod::new(Id::SysCpuCount, "hd:Sys", "cpu_count", Wait::Never, Some(ResourceArg::SysName),
        &[], Codec::Buffer("Result[u32, HostError]")),
    HostMethod::new(Id::SysCurrentDir, "hd:Sys", "current_dir", Wait::Never, Some(ResourceArg::SysName),
        &[], Codec::Buffer("Result[Path, HostError]")),
    HostMethod::new(Id::SysCurrentExe, "hd:Sys", "current_exe", Wait::Never, Some(ResourceArg::SysName),
        &[], Codec::Buffer("Result[Path, HostError]")),
    HostMethod::new(Id::SysAbsolute, "hd:Sys", "absolute", Wait::Never, Some(ResourceArg::SysName),
        &[Codec::Buffer("Path")], Codec::Buffer("Result[Path, HostError]")),
    HostMethod::new(Id::SignalsWait, "hd:Signals", "wait", Wait::May, None,
        &[Codec::Buffer("Signal")], Codec::Void),
    HostMethod::new(Id::EnvGet, "hd:Env", "get", Wait::Never, Some(ResourceArg::EnvName),
        &[Codec::Buffer("string")], Codec::Buffer("string?")),
    HostMethod::new(Id::EnvNames, "hd:Env", "names", Wait::Never, None,
        &[], Codec::Buffer("List[string]")),
    HostMethod::new(Id::EnvVars, "hd:Env", "vars", Wait::Never, None,
        &[], Codec::Buffer("List[(string, string)]")),
    HostMethod::new(Id::ArgsProgram, "hd:Args", "program", Wait::Never, None,
        &[], Codec::Buffer("string")),
    HostMethod::new(Id::ArgsList, "hd:Args", "list", Wait::Never, None,
        &[], Codec::Buffer("List[string]")),
    HostMethod::new(Id::WorkerPortNext, "hd:WorkerPort", "next", Wait::Never, None,
        &[], Codec::Buffer("List[u8]?")),
    HostMethod::new(Id::WorkerPortReply, "hd:WorkerPort", "reply", Wait::Never, None,
        &[Codec::Buffer("List[u8]")], Codec::Void),
    HostMethod::new(Id::TestRunnerRow, "hd:TestRunner", "row", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Scalar(Scalar::I32)),
    HostMethod::new(Id::TestRunnerReportTimeout, "hd:TestRunner", "report_timeout", Wait::Never, None,
        &[Codec::Scalar(Scalar::I64)], Codec::Void),
    HostMethod::new(Id::TestRunnerSnapshotCheck, "hd:TestRunner", "snapshot_check", Wait::Never, None,
        &[Codec::Buffer("string")], Codec::Buffer("string")),
    HostMethod::new(Id::TestRunnerTempDir, "hd:TestRunner", "temp_dir", Wait::Never, None,
        &[], Codec::Buffer("string")),
    HostMethod::new(Id::TestRunnerSkip, "hd:TestRunner", "skip", Wait::Never, None,
        &[Codec::Buffer("string")], Codec::Void),
    HostMethod::new(Id::TestExecutionRequest, "hd:TestExecution", "request", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("CaseRequest")),
    HostMethod::new(Id::TestExecutionBuffer, "hd:TestExecution", "buffer", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::TestExecutionShow, "hd:TestExecution", "show", Wait::Never, None,
        &[Codec::Buffer("string")], Codec::Void),
    HostMethod::new(Id::TestEngineInput, "hd:TestEngine", "input", Wait::Never, None,
        &[], Codec::Buffer("EngineInput")),
    HostMethod::new(Id::TestEngineAnswer, "hd:TestEngine", "answer", Wait::Never, None,
        &[Codec::Buffer("EngineStep")], Codec::Void),
    HostMethod::new(Id::HttpServerHttpSend, "hd:HttpServer", "Http.send", Wait::May, Some(ResourceArg::Host),
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("WireRequest")], Codec::Buffer("Result[WireResponse, WireHttpError]")),
    HostMethod::new(Id::HttpServerClockNow, "hd:HttpServer", "Clock.now", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Timestamp")),
    HostMethod::new(Id::HttpServerClockMonotonic, "hd:HttpServer", "Clock.monotonic", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Instant")),
    HostMethod::new(Id::HttpServerClockSleep, "hd:HttpServer", "Clock.sleep", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64)], Codec::Void),
    HostMethod::new(Id::HttpServerConsoleWriteSync, "hd:HttpServer", "Console.write_sync", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("string")], Codec::Buffer("Result[void, ConsoleError]")),
    HostMethod::new(Id::HttpServerConsoleWriteErrorSync, "hd:HttpServer", "Console.write_error_sync", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("string")], Codec::Buffer("Result[void, ConsoleError]")),
    HostMethod::new(Id::HttpServerConsoleStdout, "hd:HttpServer", "Console.stdout", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Write")),
    HostMethod::new(Id::HttpServerConsoleStderr, "hd:HttpServer", "Console.stderr", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Write")),
    HostMethod::new(Id::HttpServerConsoleIsTerminal, "hd:HttpServer", "Console.is_terminal", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("ConsoleStream")], Codec::Buffer("bool")),
    HostMethod::new(Id::HttpServerConsoleTerminalSize, "hd:HttpServer", "Console.terminal_size", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("ConsoleStream")], Codec::Buffer("Result[TerminalSize?, ConsoleError]")),
    HostMethod::new(Id::ConsoleWriteWrite, "hd:Console", "Write.write", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::ConsoleWriteFlush, "hd:Console", "Write.flush", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileHostHandle, "hd:FsRead", "File.host_handle", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("u64?")),
    HostMethod::new(Id::FsReadFileRead, "hd:FsRead", "File.read", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[List[u8], IoError]")),
    HostMethod::new(Id::FsReadFileReadAt, "hd:FsRead", "File.read_at", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[List[u8], IoError]")),
    HostMethod::new(Id::FsReadFileSize, "hd:FsRead", "File.size", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[u64, IoError]")),
    HostMethod::new(Id::FsReadFileWrite, "hd:FsRead", "File.write", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileFlush, "hd:FsRead", "File.flush", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileSetLen, "hd:FsRead", "File.set_len", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileSyncAll, "hd:FsRead", "File.sync_all", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileSyncData, "hd:FsRead", "File.sync_data", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileSeek, "hd:FsRead", "File.seek", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("SeekFrom")], Codec::Buffer("Result[u64, IoError]")),
    HostMethod::new(Id::FsReadFileMetadata, "hd:FsRead", "File.metadata", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[Entry, IoError]")),
    HostMethod::new(Id::FsReadFileSetTimes, "hd:FsRead", "File.set_times", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("FileTimes")], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsReadFileDispose, "hd:FsRead", "File.dispose", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::FsWriteFileWriterWrite, "hd:FsWrite", "FileWriter.write", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsWriteFileWriterFlush, "hd:FsWrite", "FileWriter.flush", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::FsWriteFileWriterDispose, "hd:FsWrite", "FileWriter.dispose", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::ProcessChildProcessId, "hd:Process", "ChildProcess.id", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Scalar(Scalar::I32)),
    HostMethod::new(Id::ProcessChildProcessKill, "hd:Process", "ChildProcess.kill", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::ProcessChildProcessTerminate, "hd:Process", "ChildProcess.terminate", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::ProcessChildProcessWait, "hd:Process", "ChildProcess.wait", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[ProcessOutput, ProcessError]")),
    HostMethod::new(Id::ProcessChildProcessTryWait, "hd:Process", "ChildProcess.try_wait", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[i32?, ProcessError]")),
    HostMethod::new(Id::ProcessChildProcessTakeStdin, "hd:Process", "ChildProcess.take_stdin", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("ChildStdin?")),
    HostMethod::new(Id::ProcessChildProcessTakeStdout, "hd:Process", "ChildProcess.take_stdout", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("ChildOutput?")),
    HostMethod::new(Id::ProcessChildProcessTakeStderr, "hd:Process", "ChildProcess.take_stderr", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("ChildOutput?")),
    HostMethod::new(Id::ProcessChildProcessRelease, "hd:Process", "ChildProcess.release", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::ProcessChildStdinHostHandle, "hd:Process", "ChildStdin.host_handle", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("u64?")),
    HostMethod::new(Id::ProcessChildStdinWrite, "hd:Process", "ChildStdin.write", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::ProcessChildStdinFlush, "hd:Process", "ChildStdin.flush", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, IoError]")),
    HostMethod::new(Id::ProcessChildStdinClose, "hd:Process", "ChildStdin.close", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::ProcessChildOutputHostHandle, "hd:Process", "ChildOutput.host_handle", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("u64?")),
    HostMethod::new(Id::ProcessChildOutputRead, "hd:Process", "ChildOutput.read", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[List[u8], IoError]")),
    HostMethod::new(Id::ConsoleInputStdinHandleRead, "hd:ConsoleInput", "StdinHandle.read", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[List[u8], IoError]")),
    HostMethod::new(Id::NetTcpStreamRead, "hd:Net", "TcpStream.read", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[List[u8], NetError]")),
    HostMethod::new(Id::NetTcpStreamWrite, "hd:Net", "TcpStream.write", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpStreamSetTimeout, "hd:Net", "TcpStream.set_timeout", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpStreamSetNodelay, "hd:Net", "TcpStream.set_nodelay", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpStreamSetKeepalive, "hd:Net", "TcpStream.set_keepalive", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpStreamClose, "hd:Net", "TcpStream.close", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpStreamDispose, "hd:Net", "TcpStream.dispose", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::NetTcpListenerAccept, "hd:Net", "TcpListener.accept", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[TcpStream, NetError]")),
    HostMethod::new(Id::NetTcpListenerSetTimeout, "hd:Net", "TcpListener.set_timeout", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpListenerLocalAddress, "hd:Net", "TcpListener.local_address", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[(string, u16), NetError]")),
    HostMethod::new(Id::NetTcpListenerClose, "hd:Net", "TcpListener.close", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetTcpListenerDispose, "hd:Net", "TcpListener.dispose", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
    HostMethod::new(Id::NetUdpSocketSendTo, "hd:Net", "UdpSocket.send_to", Wait::May, Some(ResourceArg::Addr),
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("string"), Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetUdpSocketReceive, "hd:Net", "UdpSocket.receive", Wait::May, None,
        &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[Datagram, NetError]")),
    HostMethod::new(Id::NetUdpSocketSetTimeout, "hd:Net", "UdpSocket.set_timeout", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetUdpSocketLocalAddress, "hd:Net", "UdpSocket.local_address", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[(string, u16), NetError]")),
    HostMethod::new(Id::NetUdpSocketClose, "hd:Net", "UdpSocket.close", Wait::Never, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Buffer("Result[void, NetError]")),
    HostMethod::new(Id::NetUdpSocketDispose, "hd:Net", "UdpSocket.dispose", Wait::May, None,
        &[Codec::Scalar(Scalar::I32)], Codec::Void),
];
