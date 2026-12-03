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

use crate::codec::{Dec, Enc, Handle, Wire};

/// `BatchResult` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchResult {
    pub passed: usize,
    pub stopped: Option<CaseRecord>,
}

impl Wire for BatchResult {
    fn enc(&self, e: &mut Enc) {
        self.passed.enc(e);
        self.stopped.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            passed: Wire::dec(d)?,
            stopped: Wire::dec(d)?,
        })
    }
}

/// `BodyError` of `lib/std/http.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BodyError {
    Used,
    Json { error: JsonError },
    Form { error: FormError },
}

impl Wire for BodyError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Used => {
                e.leb(0);
            }
            Self::Json { error } => {
                e.leb(1);
                error.enc(e);
            }
            Self::Form { error } => {
                e.leb(2);
                error.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Used,
            1 => Self::Json {
                error: Wire::dec(d)?,
            },
            _ => Self::Form {
                error: Wire::dec(d)?,
            },
        })
    }
}

/// `CaseRecord` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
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

impl Wire for CaseRecord {
    fn enc(&self, e: &mut Enc) {
        self.request.enc(e);
        self.buffer.enc(e);
        self.failed.enc(e);
        self.ended.enc(e);
        self.skipped.enc(e);
        self.category.enc(e);
        self.message.enc(e);
        self.frames.enc(e);
        self.shown.enc(e);
        self.reused.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            request: Wire::dec(d)?,
            buffer: Wire::dec(d)?,
            failed: Wire::dec(d)?,
            ended: Wire::dec(d)?,
            skipped: Wire::dec(d)?,
            category: Wire::dec(d)?,
            message: Wire::dec(d)?,
            frames: Wire::dec(d)?,
            shown: Wire::dec(d)?,
            reused: Wire::dec(d)?,
        })
    }
}

/// `CaseRequest` of `lib/std/testing.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseRequest {
    pub example: Option<usize>,
    pub seed: i64,
    pub size: i32,
    pub replay: Vec<i64>,
    pub mode: i32,
}

impl Wire for CaseRequest {
    fn enc(&self, e: &mut Enc) {
        self.example.enc(e);
        self.seed.enc(e);
        self.size.enc(e);
        self.replay.enc(e);
        self.mode.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            example: Wire::dec(d)?,
            seed: Wire::dec(d)?,
            size: Wire::dec(d)?,
            replay: Wire::dec(d)?,
            mode: Wire::dec(d)?,
        })
    }
}

/// `ChildOutput`, a host handle: its handle number.
pub type ChildOutput = Handle;

/// `ChildProcess`, a host handle: its handle number.
pub type ChildProcess = Handle;

/// `ChildStdin`, a host handle: its handle number.
pub type ChildStdin = Handle;

/// `Command` of `lib/std/process.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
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

impl Wire for Command {
    fn enc(&self, e: &mut Enc) {
        self.program.enc(e);
        self.args.enc(e);
        self.env.enc(e);
        self.current_dir.enc(e);
        self.stdin.enc(e);
        self.stdout.enc(e);
        self.stderr.enc(e);
        self.input.enc(e);
        self.env_cleared.enc(e);
        self.stdin_bytes.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            program: Wire::dec(d)?,
            args: Wire::dec(d)?,
            env: Wire::dec(d)?,
            current_dir: Wire::dec(d)?,
            stdin: Wire::dec(d)?,
            stdout: Wire::dec(d)?,
            stderr: Wire::dec(d)?,
            input: Wire::dec(d)?,
            env_cleared: Wire::dec(d)?,
            stdin_bytes: Wire::dec(d)?,
        })
    }
}

/// `ConsoleError` of `lib/std/console.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleError {
    Closed,
    NotGranted { stream: ConsoleStream },
    Other { code: i32 },
}

impl Wire for ConsoleError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Closed => {
                e.leb(0);
            }
            Self::NotGranted { stream } => {
                e.leb(1);
                stream.enc(e);
            }
            Self::Other { code } => {
                e.leb(2);
                code.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Closed,
            1 => Self::NotGranted {
                stream: Wire::dec(d)?,
            },
            _ => Self::Other {
                code: Wire::dec(d)?,
            },
        })
    }
}

/// `ConsoleStream` of `lib/std/console.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleStream {
    Stdout,
    Stderr,
    Stdin,
}

impl Wire for ConsoleStream {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Stdout => {
                e.leb(0);
            }
            Self::Stderr => {
                e.leb(1);
            }
            Self::Stdin => {
                e.leb(2);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Stdout,
            1 => Self::Stderr,
            _ => Self::Stdin,
        })
    }
}

/// `CrossError` of `lib/std/remote.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrossError {
    Unreachable,
    Unknown,
    OtherBuild,
    WrongHome,
}

impl Wire for CrossError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Unreachable => {
                e.leb(0);
            }
            Self::Unknown => {
                e.leb(1);
            }
            Self::OtherBuild => {
                e.leb(2);
            }
            Self::WrongHome => {
                e.leb(3);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(4)? {
            0 => Self::Unreachable,
            1 => Self::Unknown,
            2 => Self::OtherBuild,
            _ => Self::WrongHome,
        })
    }
}

/// `Datagram` of `lib/std/net.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Datagram {
    pub bytes: Vec<u8>,
    pub host: String,
    pub port: u16,
}

impl Wire for Datagram {
    fn enc(&self, e: &mut Enc) {
        self.bytes.enc(e);
        self.host.enc(e);
        self.port.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            bytes: Wire::dec(d)?,
            host: Wire::dec(d)?,
            port: Wire::dec(d)?,
        })
    }
}

/// `Duration` of `lib/std/time.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Duration {
    pub millis: i64,
}

impl Wire for Duration {
    fn enc(&self, e: &mut Enc) {
        self.millis.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            millis: Wire::dec(d)?,
        })
    }
}

/// `EngineInput` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineInput {
    Start { spec: PropertySpec },
    Ran { record: CaseRecord },
    Batched { result: BatchResult },
}

impl Wire for EngineInput {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Start { spec } => {
                e.leb(0);
                spec.enc(e);
            }
            Self::Ran { record } => {
                e.leb(1);
                record.enc(e);
            }
            Self::Batched { result } => {
                e.leb(2);
                result.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Start {
                spec: Wire::dec(d)?,
            },
            1 => Self::Ran {
                record: Wire::dec(d)?,
            },
            _ => Self::Batched {
                result: Wire::dec(d)?,
            },
        })
    }
}

/// `EngineStep` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineStep {
    Run { run: RunRequest },
    Batch { request: CaseRequest, count: usize },
    Report { report: PropertyReport },
}

impl Wire for EngineStep {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Run { run } => {
                e.leb(0);
                run.enc(e);
            }
            Self::Batch { request, count } => {
                e.leb(1);
                request.enc(e);
                count.enc(e);
            }
            Self::Report { report } => {
                e.leb(2);
                report.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Run { run: Wire::dec(d)? },
            1 => Self::Batch {
                request: Wire::dec(d)?,
                count: Wire::dec(d)?,
            },
            _ => Self::Report {
                report: Wire::dec(d)?,
            },
        })
    }
}

/// `Entry` of `lib/std/fs.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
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

impl Wire for Entry {
    fn enc(&self, e: &mut Enc) {
        self.path.enc(e);
        self.kind.enc(e);
        self.size.enc(e);
        self.modified.enc(e);
        self.mode.enc(e);
        self.name.enc(e);
        self.changed.enc(e);
        self.file_id.enc(e);
        self.accessed.enc(e);
        self.created.enc(e);
        self.readonly.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            path: Wire::dec(d)?,
            kind: Wire::dec(d)?,
            size: Wire::dec(d)?,
            modified: Wire::dec(d)?,
            mode: Wire::dec(d)?,
            name: Wire::dec(d)?,
            changed: Wire::dec(d)?,
            file_id: Wire::dec(d)?,
            accessed: Wire::dec(d)?,
            created: Wire::dec(d)?,
            readonly: Wire::dec(d)?,
        })
    }
}

/// `EntryKind` of `lib/std/fs.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Fifo,
    Socket,
    BlockDevice,
    CharDevice,
    Other,
}

impl Wire for EntryKind {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::File => {
                e.leb(0);
            }
            Self::Directory => {
                e.leb(1);
            }
            Self::Symlink => {
                e.leb(2);
            }
            Self::Fifo => {
                e.leb(3);
            }
            Self::Socket => {
                e.leb(4);
            }
            Self::BlockDevice => {
                e.leb(5);
            }
            Self::CharDevice => {
                e.leb(6);
            }
            Self::Other => {
                e.leb(7);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(8)? {
            0 => Self::File,
            1 => Self::Directory,
            2 => Self::Symlink,
            3 => Self::Fifo,
            4 => Self::Socket,
            5 => Self::BlockDevice,
            6 => Self::CharDevice,
            _ => Self::Other,
        })
    }
}

/// `File`, a host handle: its handle number.
pub type File = Handle;

/// `FileId` of `lib/std/fs.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileId {
    pub volume: u64,
    pub index: u64,
}

impl Wire for FileId {
    fn enc(&self, e: &mut Enc) {
        self.volume.enc(e);
        self.index.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            volume: Wire::dec(d)?,
            index: Wire::dec(d)?,
        })
    }
}

/// `FileTimes` of `lib/std/fs.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTimes {
    pub accessed: Option<Timestamp>,
    pub modified: Option<Timestamp>,
}

impl Wire for FileTimes {
    fn enc(&self, e: &mut Enc) {
        self.accessed.enc(e);
        self.modified.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            accessed: Wire::dec(d)?,
            modified: Wire::dec(d)?,
        })
    }
}

/// `FileWriter`, a host handle: its handle number.
pub type FileWriter = Handle;

/// `FormError` of `lib/std/url_internal.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormError {
    Unsupported { field: String },
    Missing { field: String },
    Invalid { field: String, text: String },
}

impl Wire for FormError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Unsupported { field } => {
                e.leb(0);
                field.enc(e);
            }
            Self::Missing { field } => {
                e.leb(1);
                field.enc(e);
            }
            Self::Invalid { field, text } => {
                e.leb(2);
                field.enc(e);
                text.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Unsupported {
                field: Wire::dec(d)?,
            },
            1 => Self::Missing {
                field: Wire::dec(d)?,
            },
            _ => Self::Invalid {
                field: Wire::dec(d)?,
                text: Wire::dec(d)?,
            },
        })
    }
}

/// `FsError` of `lib/std/fs.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FsError {
    NotFound { path: Path },
    PermissionDenied { path: Path },
    NotGranted { path: Path },
    AlreadyExists { path: Path },
    NotADirectory { path: Path },
    IsADirectory { path: Path },
    InvalidUtf8 { path: Path },
    Other { message: String },
}

impl Wire for FsError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::NotFound { path } => {
                e.leb(0);
                path.enc(e);
            }
            Self::PermissionDenied { path } => {
                e.leb(1);
                path.enc(e);
            }
            Self::NotGranted { path } => {
                e.leb(2);
                path.enc(e);
            }
            Self::AlreadyExists { path } => {
                e.leb(3);
                path.enc(e);
            }
            Self::NotADirectory { path } => {
                e.leb(4);
                path.enc(e);
            }
            Self::IsADirectory { path } => {
                e.leb(5);
                path.enc(e);
            }
            Self::InvalidUtf8 { path } => {
                e.leb(6);
                path.enc(e);
            }
            Self::Other { message } => {
                e.leb(7);
                message.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(8)? {
            0 => Self::NotFound {
                path: Wire::dec(d)?,
            },
            1 => Self::PermissionDenied {
                path: Wire::dec(d)?,
            },
            2 => Self::NotGranted {
                path: Wire::dec(d)?,
            },
            3 => Self::AlreadyExists {
                path: Wire::dec(d)?,
            },
            4 => Self::NotADirectory {
                path: Wire::dec(d)?,
            },
            5 => Self::IsADirectory {
                path: Wire::dec(d)?,
            },
            6 => Self::InvalidUtf8 {
                path: Wire::dec(d)?,
            },
            _ => Self::Other {
                message: Wire::dec(d)?,
            },
        })
    }
}

/// `HostError` of `lib/std/host.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    NotGranted { subject: String },
    Unsupported { name: String },
    Other { message: String },
    InvalidValue { name: String, reason: String },
    Missing { name: String },
}

impl Wire for HostError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::NotGranted { subject } => {
                e.leb(0);
                subject.enc(e);
            }
            Self::Unsupported { name } => {
                e.leb(1);
                name.enc(e);
            }
            Self::Other { message } => {
                e.leb(2);
                message.enc(e);
            }
            Self::InvalidValue { name, reason } => {
                e.leb(3);
                name.enc(e);
                reason.enc(e);
            }
            Self::Missing { name } => {
                e.leb(4);
                name.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(5)? {
            0 => Self::NotGranted {
                subject: Wire::dec(d)?,
            },
            1 => Self::Unsupported {
                name: Wire::dec(d)?,
            },
            2 => Self::Other {
                message: Wire::dec(d)?,
            },
            3 => Self::InvalidValue {
                name: Wire::dec(d)?,
                reason: Wire::dec(d)?,
            },
            _ => Self::Missing {
                name: Wire::dec(d)?,
            },
        })
    }
}

/// `IoError` of `lib/std/io.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IoError {
    Closed,
    NotGranted { subject: String },
    InvalidUtf8,
    Other { message: String },
    InvalidData { message: String },
    UnexpectedEof,
    NotFound { message: String },
    PermissionDenied { message: String },
    Interrupted { message: String },
    WouldBlock { message: String },
    TimedOut { message: String },
}

impl Wire for IoError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Closed => {
                e.leb(0);
            }
            Self::NotGranted { subject } => {
                e.leb(1);
                subject.enc(e);
            }
            Self::InvalidUtf8 => {
                e.leb(2);
            }
            Self::Other { message } => {
                e.leb(3);
                message.enc(e);
            }
            Self::InvalidData { message } => {
                e.leb(4);
                message.enc(e);
            }
            Self::UnexpectedEof => {
                e.leb(5);
            }
            Self::NotFound { message } => {
                e.leb(6);
                message.enc(e);
            }
            Self::PermissionDenied { message } => {
                e.leb(7);
                message.enc(e);
            }
            Self::Interrupted { message } => {
                e.leb(8);
                message.enc(e);
            }
            Self::WouldBlock { message } => {
                e.leb(9);
                message.enc(e);
            }
            Self::TimedOut { message } => {
                e.leb(10);
                message.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(11)? {
            0 => Self::Closed,
            1 => Self::NotGranted {
                subject: Wire::dec(d)?,
            },
            2 => Self::InvalidUtf8,
            3 => Self::Other {
                message: Wire::dec(d)?,
            },
            4 => Self::InvalidData {
                message: Wire::dec(d)?,
            },
            5 => Self::UnexpectedEof,
            6 => Self::NotFound {
                message: Wire::dec(d)?,
            },
            7 => Self::PermissionDenied {
                message: Wire::dec(d)?,
            },
            8 => Self::Interrupted {
                message: Wire::dec(d)?,
            },
            9 => Self::WouldBlock {
                message: Wire::dec(d)?,
            },
            _ => Self::TimedOut {
                message: Wire::dec(d)?,
            },
        })
    }
}

/// `JsonError` of `lib/std/encoding/json.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonError {
    UnexpectedEnd { position: usize },
    UnexpectedCharacter { position: usize },
    InvalidEscape { position: usize },
    LoneSurrogate { position: usize },
    ControlCharacter { position: usize },
    NumberOutOfRange { position: usize },
    NestingTooDeep { position: usize },
    WrongType { path: String, expected: String },
    MissingField { path: String },
    DuplicateField { path: String },
    UnknownVariant { path: String, name: String },
}

impl Wire for JsonError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::UnexpectedEnd { position } => {
                e.leb(0);
                position.enc(e);
            }
            Self::UnexpectedCharacter { position } => {
                e.leb(1);
                position.enc(e);
            }
            Self::InvalidEscape { position } => {
                e.leb(2);
                position.enc(e);
            }
            Self::LoneSurrogate { position } => {
                e.leb(3);
                position.enc(e);
            }
            Self::ControlCharacter { position } => {
                e.leb(4);
                position.enc(e);
            }
            Self::NumberOutOfRange { position } => {
                e.leb(5);
                position.enc(e);
            }
            Self::NestingTooDeep { position } => {
                e.leb(6);
                position.enc(e);
            }
            Self::WrongType { path, expected } => {
                e.leb(7);
                path.enc(e);
                expected.enc(e);
            }
            Self::MissingField { path } => {
                e.leb(8);
                path.enc(e);
            }
            Self::DuplicateField { path } => {
                e.leb(9);
                path.enc(e);
            }
            Self::UnknownVariant { path, name } => {
                e.leb(10);
                path.enc(e);
                name.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(11)? {
            0 => Self::UnexpectedEnd {
                position: Wire::dec(d)?,
            },
            1 => Self::UnexpectedCharacter {
                position: Wire::dec(d)?,
            },
            2 => Self::InvalidEscape {
                position: Wire::dec(d)?,
            },
            3 => Self::LoneSurrogate {
                position: Wire::dec(d)?,
            },
            4 => Self::ControlCharacter {
                position: Wire::dec(d)?,
            },
            5 => Self::NumberOutOfRange {
                position: Wire::dec(d)?,
            },
            6 => Self::NestingTooDeep {
                position: Wire::dec(d)?,
            },
            7 => Self::WrongType {
                path: Wire::dec(d)?,
                expected: Wire::dec(d)?,
            },
            8 => Self::MissingField {
                path: Wire::dec(d)?,
            },
            9 => Self::DuplicateField {
                path: Wire::dec(d)?,
            },
            _ => Self::UnknownVariant {
                path: Wire::dec(d)?,
                name: Wire::dec(d)?,
            },
        })
    }
}

/// `Method` of `lib/std/http.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Other { name: String },
}

impl Wire for Method {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Get => {
                e.leb(0);
            }
            Self::Head => {
                e.leb(1);
            }
            Self::Post => {
                e.leb(2);
            }
            Self::Put => {
                e.leb(3);
            }
            Self::Patch => {
                e.leb(4);
            }
            Self::Delete => {
                e.leb(5);
            }
            Self::Options => {
                e.leb(6);
            }
            Self::Other { name } => {
                e.leb(7);
                name.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(8)? {
            0 => Self::Get,
            1 => Self::Head,
            2 => Self::Post,
            3 => Self::Put,
            4 => Self::Patch,
            5 => Self::Delete,
            6 => Self::Options,
            _ => Self::Other {
                name: Wire::dec(d)?,
            },
        })
    }
}

/// `NetError` of `lib/std/net.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    NotGranted { address: String },
    InvalidAddress { address: String },
    Dns { host: String },
    Refused { address: String },
    Timeout,
    Closed,
    Other { message: String },
}

impl Wire for NetError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::NotGranted { address } => {
                e.leb(0);
                address.enc(e);
            }
            Self::InvalidAddress { address } => {
                e.leb(1);
                address.enc(e);
            }
            Self::Dns { host } => {
                e.leb(2);
                host.enc(e);
            }
            Self::Refused { address } => {
                e.leb(3);
                address.enc(e);
            }
            Self::Timeout => {
                e.leb(4);
            }
            Self::Closed => {
                e.leb(5);
            }
            Self::Other { message } => {
                e.leb(6);
                message.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(7)? {
            0 => Self::NotGranted {
                address: Wire::dec(d)?,
            },
            1 => Self::InvalidAddress {
                address: Wire::dec(d)?,
            },
            2 => Self::Dns {
                host: Wire::dec(d)?,
            },
            3 => Self::Refused {
                address: Wire::dec(d)?,
            },
            4 => Self::Timeout,
            5 => Self::Closed,
            _ => Self::Other {
                message: Wire::dec(d)?,
            },
        })
    }
}

/// `OpenOptions` of `lib/std/fs.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenOptions {
    pub read_access: bool,
    pub write_access: bool,
    pub append_access: bool,
    pub truncate_file: bool,
    pub create_file: bool,
    pub create_new_file: bool,
}

impl Wire for OpenOptions {
    fn enc(&self, e: &mut Enc) {
        self.read_access.enc(e);
        self.write_access.enc(e);
        self.append_access.enc(e);
        self.truncate_file.enc(e);
        self.create_file.enc(e);
        self.create_new_file.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            read_access: Wire::dec(d)?,
            write_access: Wire::dec(d)?,
            append_access: Wire::dec(d)?,
            truncate_file: Wire::dec(d)?,
            create_file: Wire::dec(d)?,
            create_new_file: Wire::dec(d)?,
        })
    }
}

/// `Path` of `lib/std/path.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path(pub String);

impl Wire for Path {
    fn enc(&self, e: &mut Enc) {
        self.0.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self(Wire::dec(d)?))
    }
}

/// `ProcessError` of `lib/std/process.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessError {
    NotFound { program: String },
    PermissionDenied { program: String },
    NotGranted,
    Other { message: String },
    Exited { output: ProcessOutput },
    OutputNotGranted { path: String },
}

impl Wire for ProcessError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::NotFound { program } => {
                e.leb(0);
                program.enc(e);
            }
            Self::PermissionDenied { program } => {
                e.leb(1);
                program.enc(e);
            }
            Self::NotGranted => {
                e.leb(2);
            }
            Self::Other { message } => {
                e.leb(3);
                message.enc(e);
            }
            Self::Exited { output } => {
                e.leb(4);
                output.enc(e);
            }
            Self::OutputNotGranted { path } => {
                e.leb(5);
                path.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(6)? {
            0 => Self::NotFound {
                program: Wire::dec(d)?,
            },
            1 => Self::PermissionDenied {
                program: Wire::dec(d)?,
            },
            2 => Self::NotGranted,
            3 => Self::Other {
                message: Wire::dec(d)?,
            },
            4 => Self::Exited {
                output: Wire::dec(d)?,
            },
            _ => Self::OutputNotGranted {
                path: Wire::dec(d)?,
            },
        })
    }
}

/// `ProcessOutput` of `lib/std/process.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOutput {
    pub stdout: String,
    pub stderr: String,
    pub status: i32,
    pub signal: Option<i32>,
    pub program: String,
}

impl Wire for ProcessOutput {
    fn enc(&self, e: &mut Enc) {
        self.stdout.enc(e);
        self.stderr.enc(e);
        self.status.enc(e);
        self.signal.enc(e);
        self.program.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            stdout: Wire::dec(d)?,
            stderr: Wire::dec(d)?,
            status: Wire::dec(d)?,
            signal: Wire::dec(d)?,
            program: Wire::dec(d)?,
        })
    }
}

/// `ProcessOutputBytes` of `lib/std/process.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOutputBytes {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: i32,
    pub signal: Option<i32>,
    pub program: String,
}

impl Wire for ProcessOutputBytes {
    fn enc(&self, e: &mut Enc) {
        self.stdout.enc(e);
        self.stderr.enc(e);
        self.status.enc(e);
        self.signal.enc(e);
        self.program.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            stdout: Wire::dec(d)?,
            stderr: Wire::dec(d)?,
            status: Wire::dec(d)?,
            signal: Wire::dec(d)?,
            program: Wire::dec(d)?,
        })
    }
}

/// `PropertyReport` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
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

impl Wire for PropertyReport {
    fn enc(&self, e: &mut Enc) {
        self.keep.enc(e);
        self.failed.enc(e);
        self.run.enc(e);
        self.panicked.enc(e);
        self.stderr.enc(e);
        self.input.enc(e);
        self.skipped.enc(e);
        self.failure.enc(e);
        self.notice.enc(e);
        self.regression.enc(e);
        self.shrink.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            keep: Wire::dec(d)?,
            failed: Wire::dec(d)?,
            run: Wire::dec(d)?,
            panicked: Wire::dec(d)?,
            stderr: Wire::dec(d)?,
            input: Wire::dec(d)?,
            skipped: Wire::dec(d)?,
            failure: Wire::dec(d)?,
            notice: Wire::dec(d)?,
            regression: Wire::dec(d)?,
            shrink: Wire::dec(d)?,
        })
    }
}

/// `PropertySpec` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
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

impl Wire for PropertySpec {
    fn enc(&self, e: &mut Enc) {
        self.cases.enc(e);
        self.shrink.enc(e);
        self.examples.enc(e);
        self.seed.enc(e);
        self.saved.enc(e);
        self.expect_panic.enc(e);
        self.classes.enc(e);
        self.strict.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            cases: Wire::dec(d)?,
            shrink: Wire::dec(d)?,
            examples: Wire::dec(d)?,
            seed: Wire::dec(d)?,
            saved: Wire::dec(d)?,
            expect_panic: Wire::dec(d)?,
            classes: Wire::dec(d)?,
            strict: Wire::dec(d)?,
        })
    }
}

/// `RunRequest` of `lib/std/testing/engine.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRequest {
    pub request: CaseRequest,
    pub fresh: bool,
    pub keep: bool,
    pub fallback: Option<PropertyReport>,
}

impl Wire for RunRequest {
    fn enc(&self, e: &mut Enc) {
        self.request.enc(e);
        self.fresh.enc(e);
        self.keep.enc(e);
        self.fallback.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            request: Wire::dec(d)?,
            fresh: Wire::dec(d)?,
            keep: Wire::dec(d)?,
            fallback: Wire::dec(d)?,
        })
    }
}

/// `SeekFrom` of `lib/std/io.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeekFrom {
    Start { position: u64 },
    End { offset: i64 },
    Current { offset: i64 },
}

impl Wire for SeekFrom {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Start { position } => {
                e.leb(0);
                position.enc(e);
            }
            Self::End { offset } => {
                e.leb(1);
                offset.enc(e);
            }
            Self::Current { offset } => {
                e.leb(2);
                offset.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Start {
                position: Wire::dec(d)?,
            },
            1 => Self::End {
                offset: Wire::dec(d)?,
            },
            _ => Self::Current {
                offset: Wire::dec(d)?,
            },
        })
    }
}

/// `Signal` of `lib/std/host.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    Interrupt,
    Terminate,
    Hangup,
}

impl Wire for Signal {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Interrupt => {
                e.leb(0);
            }
            Self::Terminate => {
                e.leb(1);
            }
            Self::Hangup => {
                e.leb(2);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(3)? {
            0 => Self::Interrupt,
            1 => Self::Terminate,
            _ => Self::Hangup,
        })
    }
}

/// `StdinHandle`, a host handle: its handle number.
pub type StdinHandle = Handle;

/// `Stdio` of `lib/std/process.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stdio {
    Inherit,
    Null,
    Append { path: Path },
    Piped,
}

impl Wire for Stdio {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::Inherit => {
                e.leb(0);
            }
            Self::Null => {
                e.leb(1);
            }
            Self::Append { path } => {
                e.leb(2);
                path.enc(e);
            }
            Self::Piped => {
                e.leb(3);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(4)? {
            0 => Self::Inherit,
            1 => Self::Null,
            2 => Self::Append {
                path: Wire::dec(d)?,
            },
            _ => Self::Piped,
        })
    }
}

/// `TcpListener`, a host handle: its handle number.
pub type TcpListener = Handle;

/// `TcpStream`, a host handle: its handle number.
pub type TcpStream = Handle;

/// `TerminalSize` of `lib/std/console.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSize {
    pub columns: u16,
    pub rows: u16,
}

impl Wire for TerminalSize {
    fn enc(&self, e: &mut Enc) {
        self.columns.enc(e);
        self.rows.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            columns: Wire::dec(d)?,
            rows: Wire::dec(d)?,
        })
    }
}

/// `Timestamp` of `lib/std/time.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timestamp {
    pub millis: i64,
}

impl Wire for Timestamp {
    fn enc(&self, e: &mut Enc) {
        self.millis.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            millis: Wire::dec(d)?,
        })
    }
}

/// `UdpSocket`, a host handle: its handle number.
pub type UdpSocket = Handle;

/// `WireHttpError` of `lib/std/http.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireHttpError {
    NotGranted { host: String },
    InvalidUrl { url: String },
    Dns { host: String },
    Connect { message: String },
    Tls { message: String },
    Timeout,
    TooManyRedirects { url: String },
    Other { message: String },
    Status { response: WireResponse },
    InvalidHeader { name: String },
    Body { error: BodyError },
    InvalidContentEncoding { encoding: String },
    OutputTooLarge,
    UnsupportedSetting { name: String },
}

impl Wire for WireHttpError {
    fn enc(&self, e: &mut Enc) {
        match self {
            Self::NotGranted { host } => {
                e.leb(0);
                host.enc(e);
            }
            Self::InvalidUrl { url } => {
                e.leb(1);
                url.enc(e);
            }
            Self::Dns { host } => {
                e.leb(2);
                host.enc(e);
            }
            Self::Connect { message } => {
                e.leb(3);
                message.enc(e);
            }
            Self::Tls { message } => {
                e.leb(4);
                message.enc(e);
            }
            Self::Timeout => {
                e.leb(5);
            }
            Self::TooManyRedirects { url } => {
                e.leb(6);
                url.enc(e);
            }
            Self::Other { message } => {
                e.leb(7);
                message.enc(e);
            }
            Self::Status { response } => {
                e.leb(8);
                response.enc(e);
            }
            Self::InvalidHeader { name } => {
                e.leb(9);
                name.enc(e);
            }
            Self::Body { error } => {
                e.leb(10);
                error.enc(e);
            }
            Self::InvalidContentEncoding { encoding } => {
                e.leb(11);
                encoding.enc(e);
            }
            Self::OutputTooLarge => {
                e.leb(12);
            }
            Self::UnsupportedSetting { name } => {
                e.leb(13);
                name.enc(e);
            }
        }
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(match d.tag(14)? {
            0 => Self::NotGranted {
                host: Wire::dec(d)?,
            },
            1 => Self::InvalidUrl { url: Wire::dec(d)? },
            2 => Self::Dns {
                host: Wire::dec(d)?,
            },
            3 => Self::Connect {
                message: Wire::dec(d)?,
            },
            4 => Self::Tls {
                message: Wire::dec(d)?,
            },
            5 => Self::Timeout,
            6 => Self::TooManyRedirects { url: Wire::dec(d)? },
            7 => Self::Other {
                message: Wire::dec(d)?,
            },
            8 => Self::Status {
                response: Wire::dec(d)?,
            },
            9 => Self::InvalidHeader {
                name: Wire::dec(d)?,
            },
            10 => Self::Body {
                error: Wire::dec(d)?,
            },
            11 => Self::InvalidContentEncoding {
                encoding: Wire::dec(d)?,
            },
            12 => Self::OutputTooLarge,
            _ => Self::UnsupportedSetting {
                name: Wire::dec(d)?,
            },
        })
    }
}

/// `WireIdentity` of `lib/std/http.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireIdentity {
    pub certificate_chain: String,
    pub private_key: String,
}

impl Wire for WireIdentity {
    fn enc(&self, e: &mut Enc) {
        self.certificate_chain.enc(e);
        self.private_key.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            certificate_chain: Wire::dec(d)?,
            private_key: Wire::dec(d)?,
        })
    }
}

/// `WireRequest` of `lib/std/http.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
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

impl Wire for WireRequest {
    fn enc(&self, e: &mut Enc) {
        self.method.enc(e);
        self.url.enc(e);
        self.headers.enc(e);
        self.body.enc(e);
        self.redirects.enc(e);
        self.dns_servers.enc(e);
        self.tls_roots.enc(e);
        self.tls_identity.enc(e);
        self.connect_timeout.enc(e);
        self.tls_handshake_timeout.enc(e);
        self.response_header_timeout.enc(e);
        self.body_read_timeout.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            method: Wire::dec(d)?,
            url: Wire::dec(d)?,
            headers: Wire::dec(d)?,
            body: Wire::dec(d)?,
            redirects: Wire::dec(d)?,
            dns_servers: Wire::dec(d)?,
            tls_roots: Wire::dec(d)?,
            tls_identity: Wire::dec(d)?,
            connect_timeout: Wire::dec(d)?,
            tls_handshake_timeout: Wire::dec(d)?,
            response_header_timeout: Wire::dec(d)?,
            body_read_timeout: Wire::dec(d)?,
        })
    }
}

/// `WireResponse` of `lib/std/http.hd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub url: String,
}

impl Wire for WireResponse {
    fn enc(&self, e: &mut Enc) {
        self.status.enc(e);
        self.headers.enc(e);
        self.body.enc(e);
        self.url.enc(e);
    }
    fn dec(d: &mut Dec<'_>) -> wasmtime::Result<Self> {
        Ok(Self {
            status: Wire::dec(d)?,
            headers: Wire::dec(d)?,
            body: Wire::dec(d)?,
            url: Wire::dec(d)?,
        })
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
    ConsoleWriteWrite,
    ConsoleWriteFlush,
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
    ProcessChildProcessWait,
    ProcessChildProcessTryWait,
    ProcessChildProcessTakeStdin,
    ProcessChildProcessTakeStdout,
    ProcessChildProcessTakeStderr,
    ProcessChildProcessRelease,
    ProcessChildStdinWrite,
    ProcessChildStdinFlush,
    ProcessChildStdinClose,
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

/// Each host method by import module and name.
pub static METHODS: &[HostMethod] = &[
    HostMethod {
        id: Id::ConsoleWriteSync,
        module: "hd:Console",
        name: "write_sync",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("Result[void, ConsoleError]"),
    },
    HostMethod {
        id: Id::ConsoleWriteErrorSync,
        module: "hd:Console",
        name: "write_error_sync",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("Result[void, ConsoleError]"),
    },
    HostMethod {
        id: Id::ConsoleStdout,
        module: "hd:Console",
        name: "stdout",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("Write"),
    },
    HostMethod {
        id: Id::ConsoleStderr,
        module: "hd:Console",
        name: "stderr",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("Write"),
    },
    HostMethod {
        id: Id::ConsoleIsTerminal,
        module: "hd:Console",
        name: "is_terminal",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("ConsoleStream")],
        result: Codec::Buffer("bool"),
    },
    HostMethod {
        id: Id::ConsoleTerminalSize,
        module: "hd:Console",
        name: "terminal_size",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("ConsoleStream")],
        result: Codec::Buffer("Result[TerminalSize?, ConsoleError]"),
    },
    HostMethod {
        id: Id::ConsoleInputReadLine,
        module: "hd:ConsoleInput",
        name: "read_line",
        wait: Wait::May,
        resource: None,
        params: &[],
        result: Codec::Buffer("Result[string?, ConsoleError]"),
    },
    HostMethod {
        id: Id::ConsoleInputReadAll,
        module: "hd:ConsoleInput",
        name: "read_all",
        wait: Wait::May,
        resource: None,
        params: &[],
        result: Codec::Buffer("Result[string, ConsoleError]"),
    },
    HostMethod {
        id: Id::ConsoleInputStdin,
        module: "hd:ConsoleInput",
        name: "stdin",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("StdinHandle"),
    },
    HostMethod {
        id: Id::ClockNow,
        module: "hd:Clock",
        name: "now",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Scalar(Scalar::I64),
    },
    HostMethod {
        id: Id::ClockMonotonic,
        module: "hd:Clock",
        name: "monotonic",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Scalar(Scalar::I64),
    },
    HostMethod {
        id: Id::ClockSleep,
        module: "hd:Clock",
        name: "sleep",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I64)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::FsReadReadBytes,
        module: "hd:FsRead",
        name: "read_bytes",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[List[u8], FsError]"),
    },
    HostMethod {
        id: Id::FsReadReadText,
        module: "hd:FsRead",
        name: "read_text",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[string, FsError]"),
    },
    HostMethod {
        id: Id::FsReadListDir,
        module: "hd:FsRead",
        name: "list_dir",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[List[Entry], FsError]"),
    },
    HostMethod {
        id: Id::FsReadStat,
        module: "hd:FsRead",
        name: "stat",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[Entry?, FsError]"),
    },
    HostMethod {
        id: Id::FsReadLstat,
        module: "hd:FsRead",
        name: "lstat",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[Entry?, FsError]"),
    },
    HostMethod {
        id: Id::FsReadReadLink,
        module: "hd:FsRead",
        name: "read_link",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[Path?, FsError]"),
    },
    HostMethod {
        id: Id::FsReadCanonicalize,
        module: "hd:FsRead",
        name: "canonicalize",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[Path, FsError]"),
    },
    HostMethod {
        id: Id::FsReadOpen,
        module: "hd:FsRead",
        name: "open",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[File, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteCreateTempDir,
        module: "hd:FsWrite",
        name: "create_temp_dir",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("Result[Path, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteRemoveDirAll,
        module: "hd:FsWrite",
        name: "remove_dir_all",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteWriteBytes,
        module: "hd:FsWrite",
        name: "write_bytes",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteWriteText,
        module: "hd:FsWrite",
        name: "write_text",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("string")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteAppendText,
        module: "hd:FsWrite",
        name: "append_text",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("string")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteAppendBytes,
        module: "hd:FsWrite",
        name: "append_bytes",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteCreateDir,
        module: "hd:FsWrite",
        name: "create_dir",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteRemoveFile,
        module: "hd:FsWrite",
        name: "remove_file",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteRemoveDir,
        module: "hd:FsWrite",
        name: "remove_dir",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteCreateDirAll,
        module: "hd:FsWrite",
        name: "create_dir_all",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteRemove,
        module: "hd:FsWrite",
        name: "remove",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteRename,
        module: "hd:FsWrite",
        name: "rename",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteCopy,
        module: "hd:FsWrite",
        name: "copy",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteSymlink,
        module: "hd:FsWrite",
        name: "symlink",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteHardLink,
        module: "hd:FsWrite",
        name: "hard_link",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("Path")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteSetReadonly,
        module: "hd:FsWrite",
        name: "set_readonly",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("bool")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteSetPermissions,
        module: "hd:FsWrite",
        name: "set_permissions",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("u32")],
        result: Codec::Buffer("Result[void, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteOpenOptions,
        module: "hd:FsWrite",
        name: "open_options",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path"), Codec::Buffer("OpenOptions")],
        result: Codec::Buffer("Result[File, FsError]"),
    },
    HostMethod {
        id: Id::FsWriteCreate,
        module: "hd:FsWrite",
        name: "create",
        wait: Wait::May,
        resource: Some(ResourceArg::Path),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[FileWriter?, FsError]"),
    },
    HostMethod {
        id: Id::RandomNextU64,
        module: "hd:Random",
        name: "next_u64",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Scalar(Scalar::I64),
    },
    HostMethod {
        id: Id::RandomFill,
        module: "hd:Random",
        name: "fill",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("List[u8]"),
    },
    HostMethod {
        id: Id::HttpSend,
        module: "hd:Http",
        name: "send",
        wait: Wait::May,
        resource: Some(ResourceArg::Host),
        params: &[Codec::Buffer("WireRequest")],
        result: Codec::Buffer("Result[WireResponse, WireHttpError]"),
    },
    HostMethod {
        id: Id::WorkersSend,
        module: "hd:Workers",
        name: "send",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[List[u8], CrossError]"),
    },
    HostMethod {
        id: Id::NetLookup,
        module: "hd:Net",
        name: "lookup",
        wait: Wait::May,
        resource: Some(ResourceArg::Host),
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("Result[List[string], NetError]"),
    },
    HostMethod {
        id: Id::NetConnect,
        module: "hd:Net",
        name: "connect",
        wait: Wait::May,
        resource: Some(ResourceArg::Addr),
        params: &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[TcpStream, NetError]"),
    },
    HostMethod {
        id: Id::NetListen,
        module: "hd:Net",
        name: "listen",
        wait: Wait::May,
        resource: Some(ResourceArg::Addr),
        params: &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[TcpListener, NetError]"),
    },
    HostMethod {
        id: Id::NetBindUdp,
        module: "hd:Net",
        name: "bind_udp",
        wait: Wait::May,
        resource: Some(ResourceArg::Addr),
        params: &[Codec::Buffer("string"), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[UdpSocket, NetError]"),
    },
    HostMethod {
        id: Id::ProcessRun,
        module: "hd:Process",
        name: "run",
        wait: Wait::May,
        resource: Some(ResourceArg::Program),
        params: &[Codec::Buffer("Command")],
        result: Codec::Buffer("Result[ProcessOutput, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessOutputBytes,
        module: "hd:Process",
        name: "output_bytes",
        wait: Wait::May,
        resource: Some(ResourceArg::Program),
        params: &[Codec::Buffer("Command")],
        result: Codec::Buffer("Result[ProcessOutputBytes, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessStatus,
        module: "hd:Process",
        name: "status",
        wait: Wait::May,
        resource: Some(ResourceArg::Program),
        params: &[Codec::Buffer("Command")],
        result: Codec::Buffer("Result[i32, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessSpawn,
        module: "hd:Process",
        name: "spawn",
        wait: Wait::May,
        resource: Some(ResourceArg::Program),
        params: &[Codec::Buffer("Command")],
        result: Codec::Buffer("Result[ChildProcess, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessWhich,
        module: "hd:Process",
        name: "which",
        wait: Wait::May,
        resource: Some(ResourceArg::Program),
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("Result[Path?, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessId,
        module: "hd:Process",
        name: "id",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Scalar(Scalar::I32),
    },
    HostMethod {
        id: Id::SysOs,
        module: "hd:Sys",
        name: "os",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[],
        result: Codec::Buffer("Result[string, HostError]"),
    },
    HostMethod {
        id: Id::SysArch,
        module: "hd:Sys",
        name: "arch",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[],
        result: Codec::Buffer("Result[string, HostError]"),
    },
    HostMethod {
        id: Id::SysHostname,
        module: "hd:Sys",
        name: "hostname",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[],
        result: Codec::Buffer("Result[string, HostError]"),
    },
    HostMethod {
        id: Id::SysCpuCount,
        module: "hd:Sys",
        name: "cpu_count",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[],
        result: Codec::Buffer("Result[u32, HostError]"),
    },
    HostMethod {
        id: Id::SysCurrentDir,
        module: "hd:Sys",
        name: "current_dir",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[],
        result: Codec::Buffer("Result[Path, HostError]"),
    },
    HostMethod {
        id: Id::SysCurrentExe,
        module: "hd:Sys",
        name: "current_exe",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[],
        result: Codec::Buffer("Result[Path, HostError]"),
    },
    HostMethod {
        id: Id::SysAbsolute,
        module: "hd:Sys",
        name: "absolute",
        wait: Wait::Never,
        resource: Some(ResourceArg::SysName),
        params: &[Codec::Buffer("Path")],
        result: Codec::Buffer("Result[Path, HostError]"),
    },
    HostMethod {
        id: Id::SignalsWait,
        module: "hd:Signals",
        name: "wait",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Buffer("Signal")],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::EnvGet,
        module: "hd:Env",
        name: "get",
        wait: Wait::Never,
        resource: Some(ResourceArg::EnvName),
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("string?"),
    },
    HostMethod {
        id: Id::EnvNames,
        module: "hd:Env",
        name: "names",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("List[string]"),
    },
    HostMethod {
        id: Id::EnvVars,
        module: "hd:Env",
        name: "vars",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("List[(string, string)]"),
    },
    HostMethod {
        id: Id::ArgsProgram,
        module: "hd:Args",
        name: "program",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("string"),
    },
    HostMethod {
        id: Id::ArgsList,
        module: "hd:Args",
        name: "list",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("List[string]"),
    },
    HostMethod {
        id: Id::WorkerPortNext,
        module: "hd:WorkerPort",
        name: "next",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("List[u8]?"),
    },
    HostMethod {
        id: Id::WorkerPortReply,
        module: "hd:WorkerPort",
        name: "reply",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("List[u8]")],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::TestRunnerRow,
        module: "hd:TestRunner",
        name: "row",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Scalar(Scalar::I32),
    },
    HostMethod {
        id: Id::TestRunnerReportTimeout,
        module: "hd:TestRunner",
        name: "report_timeout",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I64)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::TestRunnerSnapshotCheck,
        module: "hd:TestRunner",
        name: "snapshot_check",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("string")],
        result: Codec::Buffer("string"),
    },
    HostMethod {
        id: Id::TestRunnerTempDir,
        module: "hd:TestRunner",
        name: "temp_dir",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("string"),
    },
    HostMethod {
        id: Id::TestRunnerSkip,
        module: "hd:TestRunner",
        name: "skip",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("string")],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::TestExecutionRequest,
        module: "hd:TestExecution",
        name: "request",
        wait: Wait::Never,
        resource: None,
        params: &[
            Codec::Scalar(Scalar::I32),
            Codec::Scalar(Scalar::I32),
            Codec::Scalar(Scalar::I32),
        ],
        result: Codec::Buffer("CaseRequest"),
    },
    HostMethod {
        id: Id::TestExecutionBuffer,
        module: "hd:TestExecution",
        name: "buffer",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::TestExecutionShow,
        module: "hd:TestExecution",
        name: "show",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("string")],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::TestEngineInput,
        module: "hd:TestEngine",
        name: "input",
        wait: Wait::Never,
        resource: None,
        params: &[],
        result: Codec::Buffer("EngineInput"),
    },
    HostMethod {
        id: Id::TestEngineAnswer,
        module: "hd:TestEngine",
        name: "answer",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Buffer("EngineStep")],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::ConsoleWriteWrite,
        module: "hd:Console",
        name: "Write.write",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::ConsoleWriteFlush,
        module: "hd:Console",
        name: "Write.flush",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileRead,
        module: "hd:FsRead",
        name: "File.read",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[List[u8], IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileReadAt,
        module: "hd:FsRead",
        name: "File.read_at",
        wait: Wait::May,
        resource: None,
        params: &[
            Codec::Scalar(Scalar::I32),
            Codec::Scalar(Scalar::I64),
            Codec::Scalar(Scalar::I32),
        ],
        result: Codec::Buffer("Result[List[u8], IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileSize,
        module: "hd:FsRead",
        name: "File.size",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[u64, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileWrite,
        module: "hd:FsRead",
        name: "File.write",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileFlush,
        module: "hd:FsRead",
        name: "File.flush",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileSetLen,
        module: "hd:FsRead",
        name: "File.set_len",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I64)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileSyncAll,
        module: "hd:FsRead",
        name: "File.sync_all",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileSyncData,
        module: "hd:FsRead",
        name: "File.sync_data",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileSeek,
        module: "hd:FsRead",
        name: "File.seek",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("SeekFrom")],
        result: Codec::Buffer("Result[u64, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileMetadata,
        module: "hd:FsRead",
        name: "File.metadata",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[Entry, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileSetTimes,
        module: "hd:FsRead",
        name: "File.set_times",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("FileTimes")],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsReadFileDispose,
        module: "hd:FsRead",
        name: "File.dispose",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::FsWriteFileWriterWrite,
        module: "hd:FsWrite",
        name: "FileWriter.write",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsWriteFileWriterFlush,
        module: "hd:FsWrite",
        name: "FileWriter.flush",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::FsWriteFileWriterDispose,
        module: "hd:FsWrite",
        name: "FileWriter.dispose",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::ProcessChildProcessId,
        module: "hd:Process",
        name: "ChildProcess.id",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Scalar(Scalar::I32),
    },
    HostMethod {
        id: Id::ProcessChildProcessKill,
        module: "hd:Process",
        name: "ChildProcess.kill",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::ProcessChildProcessWait,
        module: "hd:Process",
        name: "ChildProcess.wait",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[ProcessOutput, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessChildProcessTryWait,
        module: "hd:Process",
        name: "ChildProcess.try_wait",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[i32?, ProcessError]"),
    },
    HostMethod {
        id: Id::ProcessChildProcessTakeStdin,
        module: "hd:Process",
        name: "ChildProcess.take_stdin",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("ChildStdin?"),
    },
    HostMethod {
        id: Id::ProcessChildProcessTakeStdout,
        module: "hd:Process",
        name: "ChildProcess.take_stdout",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("ChildOutput?"),
    },
    HostMethod {
        id: Id::ProcessChildProcessTakeStderr,
        module: "hd:Process",
        name: "ChildProcess.take_stderr",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("ChildOutput?"),
    },
    HostMethod {
        id: Id::ProcessChildProcessRelease,
        module: "hd:Process",
        name: "ChildProcess.release",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::ProcessChildStdinWrite,
        module: "hd:Process",
        name: "ChildStdin.write",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::ProcessChildStdinFlush,
        module: "hd:Process",
        name: "ChildStdin.flush",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, IoError]"),
    },
    HostMethod {
        id: Id::ProcessChildStdinClose,
        module: "hd:Process",
        name: "ChildStdin.close",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::ProcessChildOutputRead,
        module: "hd:Process",
        name: "ChildOutput.read",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[List[u8], IoError]"),
    },
    HostMethod {
        id: Id::ConsoleInputStdinHandleRead,
        module: "hd:ConsoleInput",
        name: "StdinHandle.read",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[List[u8], IoError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamRead,
        module: "hd:Net",
        name: "TcpStream.read",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[List[u8], NetError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamWrite,
        module: "hd:Net",
        name: "TcpStream.write",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("List[u8]")],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamSetTimeout,
        module: "hd:Net",
        name: "TcpStream.set_timeout",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamSetNodelay,
        module: "hd:Net",
        name: "TcpStream.set_nodelay",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamSetKeepalive,
        module: "hd:Net",
        name: "TcpStream.set_keepalive",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamClose,
        module: "hd:Net",
        name: "TcpStream.close",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpStreamDispose,
        module: "hd:Net",
        name: "TcpStream.dispose",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::NetTcpListenerAccept,
        module: "hd:Net",
        name: "TcpListener.accept",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[TcpStream, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpListenerSetTimeout,
        module: "hd:Net",
        name: "TcpListener.set_timeout",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpListenerLocalAddress,
        module: "hd:Net",
        name: "TcpListener.local_address",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[(string, u16), NetError]"),
    },
    HostMethod {
        id: Id::NetTcpListenerClose,
        module: "hd:Net",
        name: "TcpListener.close",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetTcpListenerDispose,
        module: "hd:Net",
        name: "TcpListener.dispose",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
    HostMethod {
        id: Id::NetUdpSocketSendTo,
        module: "hd:Net",
        name: "UdpSocket.send_to",
        wait: Wait::May,
        resource: Some(ResourceArg::Addr),
        params: &[
            Codec::Scalar(Scalar::I32),
            Codec::Buffer("string"),
            Codec::Scalar(Scalar::I32),
            Codec::Buffer("List[u8]"),
        ],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetUdpSocketReceive,
        module: "hd:Net",
        name: "UdpSocket.receive",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[Datagram, NetError]"),
    },
    HostMethod {
        id: Id::NetUdpSocketSetTimeout,
        module: "hd:Net",
        name: "UdpSocket.set_timeout",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32), Codec::Buffer("Duration?")],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetUdpSocketLocalAddress,
        module: "hd:Net",
        name: "UdpSocket.local_address",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[(string, u16), NetError]"),
    },
    HostMethod {
        id: Id::NetUdpSocketClose,
        module: "hd:Net",
        name: "UdpSocket.close",
        wait: Wait::Never,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Buffer("Result[void, NetError]"),
    },
    HostMethod {
        id: Id::NetUdpSocketDispose,
        module: "hd:Net",
        name: "UdpSocket.dispose",
        wait: Wait::May,
        resource: None,
        params: &[Codec::Scalar(Scalar::I32)],
        result: Codec::Void,
    },
];
