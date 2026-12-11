//! The host ABI's Rust codecs, generated from the ABI model
//! (`host/gen/abi.json`) by `crates/hd_host_abi/tests/abi_model.rs`.
//! Do not edit: `HD_BLESS=1 cargo test -p hd_host_abi --test abi_model`
//! rewrites it. `wire.rs` says how each value crosses.
//!
//! Each std type a host method crosses is a Rust type of the same name
//! and shape: a data type a struct, an enum an enum, a newtype a tuple
//! struct, a host handle a `Handle`; `T?` is `Option`, `List[T]` a
//! `Vec` and `string` a `String`.

use crate::wire::{Handle, wire_enum, wire_struct};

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
        pub overruns: Option<String>,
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

/// The std types whose value holds a host handle, itself or in a field:
/// a call that returns one returns a live resource.
pub const HOLDS_HANDLE: &[&str] = &[
    "ChildOutput",
    "ChildProcess",
    "ChildStdin",
    "Clock",
    "Console",
    "File",
    "FileWriter",
    "Http",
    "StdinHandle",
    "TcpListener",
    "TcpStream",
    "UdpSocket",
    "Write",
];
