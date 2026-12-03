// The host ABI's JS codecs and method descriptors, generated from the
// ABI model (host/gen/abi.json) by crates/hd_host_abi/tests/abi_model.rs.
// Do not edit: `HD_BLESS=1 cargo test -p hd_host_abi --test
// abi_model` rewrites it. host/wire.ts says how each value crosses.
import {
  boolean,
  bytes,
  data,
  handle,
  list,
  newtype,
  option,
  result,
  signed,
  signed64,
  str,
  tuple,
  unit,
  unsigned,
  unsigned64,
  variants,
} from "../wire.ts";

// Each std type a host method crosses, from its declaration in lib/std.
export const CaseRequest = data({
  example: option(unsigned),
  seed: signed64,
  size: signed,
  replay: list(signed64),
  mode: signed,
});
export const CaseRecord = data({
  request: option(CaseRequest),
  buffer: option(bytes),
  failed: boolean,
  ended: boolean,
  skipped: option(str),
  category: option(str),
  message: option(str),
  frames: list(signed64),
  shown: option(str),
  reused: boolean,
});
export const BatchResult = data({
  passed: unsigned,
  stopped: option(CaseRecord),
});
export const JsonError = variants({
  UnexpectedEnd: { position: unsigned },
  UnexpectedCharacter: { position: unsigned },
  InvalidEscape: { position: unsigned },
  LoneSurrogate: { position: unsigned },
  ControlCharacter: { position: unsigned },
  NumberOutOfRange: { position: unsigned },
  NestingTooDeep: { position: unsigned },
  WrongType: { path: str, expected: str },
  MissingField: { path: str },
  DuplicateField: { path: str },
  UnknownVariant: { path: str, name: str },
});
export const FormError = variants({
  Unsupported: { field: str },
  Missing: { field: str },
  Invalid: { field: str, text: str },
});
export const BodyError = variants({
  Used: {},
  Json: { error: JsonError },
  Form: { error: FormError },
});
export const ChildOutput = handle;
export const ChildProcess = handle;
export const ChildStdin = handle;
export const Path = newtype(str);
export const Stdio = variants({
  Inherit: {},
  Null: {},
  Append: { path: Path },
  Piped: {},
});
export const Command = data({
  program: str,
  args: list(str),
  env: list(tuple(str, option(str))),
  current_dir: option(Path),
  stdin: str,
  stdout: option(Stdio),
  stderr: option(Stdio),
  input: option(Stdio),
  env_cleared: boolean,
  stdin_bytes: option(bytes),
});
export const ConsoleStream = variants({
  Stdout: {},
  Stderr: {},
  Stdin: {},
});
export const ConsoleError = variants({
  Closed: {},
  NotGranted: { stream: ConsoleStream },
  Other: { code: signed },
});
export const CrossError = variants({
  Unreachable: {},
  Unknown: {},
  OtherBuild: {},
  WrongHome: {},
});
export const Datagram = data({
  bytes: bytes,
  host: str,
  port: unsigned,
});
export const Duration = data({
  millis: signed64,
});
export const PropertySpec = data({
  cases: unsigned,
  shrink: unsigned,
  examples: unsigned,
  seed: signed64,
  saved: option(str),
  expect_panic: option(str),
  classes: str,
  strict: boolean,
});
export const EngineInput = variants({
  Start: { spec: PropertySpec },
  Ran: { record: CaseRecord },
  Batched: { result: BatchResult },
});
export const PropertyReport = data({
  keep: boolean,
  failed: boolean,
  run: option(unsigned),
  panicked: boolean,
  stderr: str,
  input: option(str),
  skipped: option(str),
  failure: option(str),
  notice: option(str),
  regression: option(str),
  shrink: option(str),
});
export const RunRequest = data({
  request: CaseRequest,
  fresh: boolean,
  keep: boolean,
  fallback: option(PropertyReport),
});
export const EngineStep = variants({
  Run: { run: RunRequest },
  Batch: { request: CaseRequest, count: unsigned },
  Report: { report: PropertyReport },
});
export const EntryKind = variants({
  File: {},
  Directory: {},
  Symlink: {},
  Fifo: {},
  Socket: {},
  BlockDevice: {},
  CharDevice: {},
  Other: {},
});
export const Timestamp = data({
  millis: signed64,
});
export const FileId = data({
  volume: unsigned64,
  index: unsigned64,
});
export const Entry = data({
  path: Path,
  kind: EntryKind,
  size: unsigned64,
  modified: option(Timestamp),
  mode: option(unsigned),
  name: str,
  changed: option(Timestamp),
  file_id: option(FileId),
  accessed: option(Timestamp),
  created: option(Timestamp),
  readonly: boolean,
});
export const File = handle;
export const FileTimes = data({
  accessed: option(Timestamp),
  modified: option(Timestamp),
});
export const FileWriter = handle;
export const FsError = variants({
  NotFound: { path: Path },
  PermissionDenied: { path: Path },
  NotGranted: { path: Path },
  AlreadyExists: { path: Path },
  NotADirectory: { path: Path },
  IsADirectory: { path: Path },
  InvalidUtf8: { path: Path },
  Other: { message: str },
});
export const HostError = variants({
  NotGranted: { subject: str },
  Unsupported: { name: str },
  Other: { message: str },
  InvalidValue: { name: str, reason: str },
  Missing: { name: str },
});
export const IoError = variants({
  Closed: {},
  NotGranted: { subject: str },
  InvalidUtf8: {},
  Other: { message: str },
  InvalidData: { message: str },
  UnexpectedEof: {},
  NotFound: { message: str },
  PermissionDenied: { message: str },
  Interrupted: { message: str },
  WouldBlock: { message: str },
  TimedOut: { message: str },
});
export const Method = variants({
  Get: {},
  Head: {},
  Post: {},
  Put: {},
  Patch: {},
  Delete: {},
  Options: {},
  Other: { name: str },
});
export const NetError = variants({
  NotGranted: { address: str },
  InvalidAddress: { address: str },
  Dns: { host: str },
  Refused: { address: str },
  Timeout: {},
  Closed: {},
  Other: { message: str },
});
export const OpenOptions = data({
  read_access: boolean,
  write_access: boolean,
  append_access: boolean,
  truncate_file: boolean,
  create_file: boolean,
  create_new_file: boolean,
});
export const ProcessOutput = data({
  stdout: str,
  stderr: str,
  status: signed,
  signal: option(signed),
  program: str,
});
export const ProcessError = variants({
  NotFound: { program: str },
  PermissionDenied: { program: str },
  NotGranted: {},
  Other: { message: str },
  Exited: { output: ProcessOutput },
  OutputNotGranted: { path: str },
});
export const ProcessOutputBytes = data({
  stdout: bytes,
  stderr: bytes,
  status: signed,
  signal: option(signed),
  program: str,
});
export const SeekFrom = variants({
  Start: { position: unsigned64 },
  End: { offset: signed64 },
  Current: { offset: signed64 },
});
export const Signal = variants({
  Interrupt: {},
  Terminate: {},
  Hangup: {},
});
export const StdinHandle = handle;
export const TcpListener = handle;
export const TcpStream = handle;
export const TerminalSize = data({
  columns: unsigned,
  rows: unsigned,
});
export const UdpSocket = handle;
export const WireResponse = data({
  status: unsigned,
  headers: list(tuple(str, str)),
  body: bytes,
  url: str,
});
export const WireHttpError = variants({
  NotGranted: { host: str },
  InvalidUrl: { url: str },
  Dns: { host: str },
  Connect: { message: str },
  Tls: { message: str },
  Timeout: {},
  TooManyRedirects: { url: str },
  Other: { message: str },
  Status: { response: WireResponse },
  InvalidHeader: { name: str },
  Body: { error: BodyError },
  InvalidContentEncoding: { encoding: str },
  OutputTooLarge: {},
  UnsupportedSetting: { name: str },
});
export const WireIdentity = data({
  certificate_chain: str,
  private_key: str,
});
export const WireRequest = data({
  method: Method,
  url: str,
  headers: list(tuple(str, str)),
  body: bytes,
  redirects: unsigned,
  dns_servers: option(list(str)),
  tls_roots: list(str),
  tls_identity: option(WireIdentity),
  connect_timeout: option(Duration),
  tls_handshake_timeout: option(Duration),
  response_header_timeout: option(Duration),
  body_read_timeout: option(Duration),
});
export const Write = handle;

// Each host method by import module and name (crates/hd_run_wasmtime/DESIGN.md
// §17.2): `wait` is "never" for one import or "may" for `.start` and
// `.finish`; `resource` names the argument a grant checks; a scalar
// parameter or result is its Wasm type, any other a codec over the
// exchange buffer.
export const METHODS = {
  "hd:Console": {
    write_sync: {
      wait: "never",
      resource: null,
      params: [str],
      result: result(unit, ConsoleError),
    },
    write_error_sync: {
      wait: "never",
      resource: null,
      params: [str],
      result: result(unit, ConsoleError),
    },
    stdout: {
      wait: "never",
      resource: null,
      params: [],
      result: Write,
    },
    stderr: {
      wait: "never",
      resource: null,
      params: [],
      result: Write,
    },
    is_terminal: {
      wait: "never",
      resource: null,
      params: [ConsoleStream],
      result: boolean,
    },
    terminal_size: {
      wait: "never",
      resource: null,
      params: [ConsoleStream],
      result: result(option(TerminalSize), ConsoleError),
    },
    "Write.write": {
      wait: "may",
      resource: null,
      params: ["i32", bytes],
      result: result(unit, IoError),
    },
    "Write.flush": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unit, IoError),
    },
  },
  "hd:ConsoleInput": {
    read_line: {
      wait: "may",
      resource: null,
      params: [],
      result: result(option(str), ConsoleError),
    },
    read_all: {
      wait: "may",
      resource: null,
      params: [],
      result: result(str, ConsoleError),
    },
    stdin: {
      wait: "never",
      resource: null,
      params: [],
      result: StdinHandle,
    },
    "StdinHandle.read": {
      wait: "may",
      resource: null,
      params: ["i32", "i32"],
      result: result(bytes, IoError),
    },
  },
  "hd:Clock": {
    now: {
      wait: "never",
      resource: null,
      params: [],
      result: "i64",
    },
    monotonic: {
      wait: "never",
      resource: null,
      params: [],
      result: "i64",
    },
    sleep: {
      wait: "may",
      resource: null,
      params: ["i64"],
      result: "void",
    },
  },
  "hd:FsRead": {
    read_bytes: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(bytes, FsError),
    },
    read_text: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(str, FsError),
    },
    list_dir: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(list(Entry), FsError),
    },
    stat: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(option(Entry), FsError),
    },
    lstat: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(option(Entry), FsError),
    },
    read_link: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(option(Path), FsError),
    },
    canonicalize: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(Path, FsError),
    },
    open: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(File, FsError),
    },
    "File.read": {
      wait: "may",
      resource: null,
      params: ["i32", "i32"],
      result: result(bytes, IoError),
    },
    "File.read_at": {
      wait: "may",
      resource: null,
      params: ["i32", "i64", "i32"],
      result: result(bytes, IoError),
    },
    "File.size": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unsigned64, IoError),
    },
    "File.write": {
      wait: "may",
      resource: null,
      params: ["i32", bytes],
      result: result(unit, IoError),
    },
    "File.flush": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unit, IoError),
    },
    "File.set_len": {
      wait: "may",
      resource: null,
      params: ["i32", "i64"],
      result: result(unit, IoError),
    },
    "File.sync_all": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unit, IoError),
    },
    "File.sync_data": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unit, IoError),
    },
    "File.seek": {
      wait: "may",
      resource: null,
      params: ["i32", SeekFrom],
      result: result(unsigned64, IoError),
    },
    "File.metadata": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(Entry, IoError),
    },
    "File.set_times": {
      wait: "may",
      resource: null,
      params: ["i32", FileTimes],
      result: result(unit, IoError),
    },
    "File.dispose": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: "void",
    },
  },
  "hd:FsWrite": {
    create_temp_dir: {
      wait: "may",
      resource: null,
      params: [str],
      result: result(Path, FsError),
    },
    remove_dir_all: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(unit, FsError),
    },
    write_bytes: {
      wait: "may",
      resource: "path",
      params: [Path, bytes],
      result: result(unit, FsError),
    },
    write_text: {
      wait: "may",
      resource: "path",
      params: [Path, str],
      result: result(unit, FsError),
    },
    append_text: {
      wait: "may",
      resource: "path",
      params: [Path, str],
      result: result(unit, FsError),
    },
    append_bytes: {
      wait: "may",
      resource: "path",
      params: [Path, bytes],
      result: result(unit, FsError),
    },
    create_dir: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(unit, FsError),
    },
    remove_file: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(unit, FsError),
    },
    remove_dir: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(unit, FsError),
    },
    create_dir_all: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(unit, FsError),
    },
    remove: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(unit, FsError),
    },
    rename: {
      wait: "may",
      resource: "path",
      params: [Path, Path],
      result: result(unit, FsError),
    },
    copy: {
      wait: "may",
      resource: "path",
      params: [Path, Path],
      result: result(unit, FsError),
    },
    symlink: {
      wait: "may",
      resource: "path",
      params: [Path, Path],
      result: result(unit, FsError),
    },
    hard_link: {
      wait: "may",
      resource: "path",
      params: [Path, Path],
      result: result(unit, FsError),
    },
    set_readonly: {
      wait: "may",
      resource: "path",
      params: [Path, boolean],
      result: result(unit, FsError),
    },
    set_permissions: {
      wait: "may",
      resource: "path",
      params: [Path, unsigned],
      result: result(unit, FsError),
    },
    open_options: {
      wait: "may",
      resource: "path",
      params: [Path, OpenOptions],
      result: result(File, FsError),
    },
    create: {
      wait: "may",
      resource: "path",
      params: [Path],
      result: result(option(FileWriter), FsError),
    },
    "FileWriter.write": {
      wait: "may",
      resource: null,
      params: ["i32", bytes],
      result: result(unit, IoError),
    },
    "FileWriter.flush": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unit, IoError),
    },
    "FileWriter.dispose": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: "void",
    },
  },
  "hd:Random": {
    next_u64: {
      wait: "never",
      resource: null,
      params: [],
      result: "i64",
    },
    fill: {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: bytes,
    },
  },
  "hd:Http": {
    send: {
      wait: "may",
      resource: "host",
      params: [WireRequest],
      result: result(WireResponse, WireHttpError),
    },
  },
  "hd:Workers": {
    send: {
      wait: "may",
      resource: null,
      params: [bytes],
      result: result(bytes, CrossError),
    },
  },
  "hd:Net": {
    lookup: {
      wait: "may",
      resource: "host",
      params: [str],
      result: result(list(str), NetError),
    },
    connect: {
      wait: "may",
      resource: "addr",
      params: [str, "i32"],
      result: result(TcpStream, NetError),
    },
    listen: {
      wait: "may",
      resource: "addr",
      params: [str, "i32"],
      result: result(TcpListener, NetError),
    },
    bind_udp: {
      wait: "may",
      resource: "addr",
      params: [str, "i32"],
      result: result(UdpSocket, NetError),
    },
    "TcpStream.read": {
      wait: "may",
      resource: null,
      params: ["i32", "i32"],
      result: result(bytes, NetError),
    },
    "TcpStream.write": {
      wait: "may",
      resource: null,
      params: ["i32", bytes],
      result: result(unit, NetError),
    },
    "TcpStream.set_timeout": {
      wait: "never",
      resource: null,
      params: ["i32", option(Duration)],
      result: result(unit, NetError),
    },
    "TcpStream.set_nodelay": {
      wait: "never",
      resource: null,
      params: ["i32", "i32"],
      result: result(unit, NetError),
    },
    "TcpStream.set_keepalive": {
      wait: "never",
      resource: null,
      params: ["i32", option(Duration)],
      result: result(unit, NetError),
    },
    "TcpStream.close": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: result(unit, NetError),
    },
    "TcpStream.dispose": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: "void",
    },
    "TcpListener.accept": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(TcpStream, NetError),
    },
    "TcpListener.set_timeout": {
      wait: "never",
      resource: null,
      params: ["i32", option(Duration)],
      result: result(unit, NetError),
    },
    "TcpListener.local_address": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: result(tuple(str, unsigned), NetError),
    },
    "TcpListener.close": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: result(unit, NetError),
    },
    "TcpListener.dispose": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: "void",
    },
    "UdpSocket.send_to": {
      wait: "may",
      resource: "addr",
      params: ["i32", str, "i32", bytes],
      result: result(unit, NetError),
    },
    "UdpSocket.receive": {
      wait: "may",
      resource: null,
      params: ["i32", "i32"],
      result: result(Datagram, NetError),
    },
    "UdpSocket.set_timeout": {
      wait: "never",
      resource: null,
      params: ["i32", option(Duration)],
      result: result(unit, NetError),
    },
    "UdpSocket.local_address": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: result(tuple(str, unsigned), NetError),
    },
    "UdpSocket.close": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: result(unit, NetError),
    },
    "UdpSocket.dispose": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: "void",
    },
  },
  "hd:Process": {
    run: {
      wait: "may",
      resource: "program",
      params: [Command],
      result: result(ProcessOutput, ProcessError),
    },
    output_bytes: {
      wait: "may",
      resource: "program",
      params: [Command],
      result: result(ProcessOutputBytes, ProcessError),
    },
    status: {
      wait: "may",
      resource: "program",
      params: [Command],
      result: result(signed, ProcessError),
    },
    spawn: {
      wait: "may",
      resource: "program",
      params: [Command],
      result: result(ChildProcess, ProcessError),
    },
    which: {
      wait: "may",
      resource: "program",
      params: [str],
      result: result(option(Path), ProcessError),
    },
    id: {
      wait: "never",
      resource: null,
      params: [],
      result: "i32",
    },
    "ChildProcess.id": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: "i32",
    },
    "ChildProcess.kill": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: "void",
    },
    "ChildProcess.wait": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(ProcessOutput, ProcessError),
    },
    "ChildProcess.try_wait": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(option(signed), ProcessError),
    },
    "ChildProcess.take_stdin": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: option(ChildStdin),
    },
    "ChildProcess.take_stdout": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: option(ChildOutput),
    },
    "ChildProcess.take_stderr": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: option(ChildOutput),
    },
    "ChildProcess.release": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: "void",
    },
    "ChildStdin.write": {
      wait: "may",
      resource: null,
      params: ["i32", bytes],
      result: result(unit, IoError),
    },
    "ChildStdin.flush": {
      wait: "may",
      resource: null,
      params: ["i32"],
      result: result(unit, IoError),
    },
    "ChildStdin.close": {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: "void",
    },
    "ChildOutput.read": {
      wait: "may",
      resource: null,
      params: ["i32", "i32"],
      result: result(bytes, IoError),
    },
  },
  "hd:Sys": {
    os: {
      wait: "never",
      resource: "sys-name",
      params: [],
      result: result(str, HostError),
    },
    arch: {
      wait: "never",
      resource: "sys-name",
      params: [],
      result: result(str, HostError),
    },
    hostname: {
      wait: "never",
      resource: "sys-name",
      params: [],
      result: result(str, HostError),
    },
    cpu_count: {
      wait: "never",
      resource: "sys-name",
      params: [],
      result: result(unsigned, HostError),
    },
    current_dir: {
      wait: "never",
      resource: "sys-name",
      params: [],
      result: result(Path, HostError),
    },
    current_exe: {
      wait: "never",
      resource: "sys-name",
      params: [],
      result: result(Path, HostError),
    },
    absolute: {
      wait: "never",
      resource: "sys-name",
      params: [Path],
      result: result(Path, HostError),
    },
  },
  "hd:Signals": {
    wait: {
      wait: "may",
      resource: null,
      params: [Signal],
      result: "void",
    },
  },
  "hd:Env": {
    get: {
      wait: "never",
      resource: "env-name",
      params: [str],
      result: option(str),
    },
    names: {
      wait: "never",
      resource: null,
      params: [],
      result: list(str),
    },
    vars: {
      wait: "never",
      resource: null,
      params: [],
      result: list(tuple(str, str)),
    },
  },
  "hd:Args": {
    program: {
      wait: "never",
      resource: null,
      params: [],
      result: str,
    },
    list: {
      wait: "never",
      resource: null,
      params: [],
      result: list(str),
    },
  },
  "hd:WorkerPort": {
    next: {
      wait: "never",
      resource: null,
      params: [],
      result: option(bytes),
    },
    reply: {
      wait: "never",
      resource: null,
      params: [bytes],
      result: "void",
    },
  },
  "hd:TestRunner": {
    row: {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: "i32",
    },
    report_timeout: {
      wait: "never",
      resource: null,
      params: ["i64"],
      result: "void",
    },
    snapshot_check: {
      wait: "never",
      resource: null,
      params: [str],
      result: str,
    },
    temp_dir: {
      wait: "never",
      resource: null,
      params: [],
      result: str,
    },
    skip: {
      wait: "never",
      resource: null,
      params: [str],
      result: "void",
    },
  },
  "hd:TestExecution": {
    request: {
      wait: "never",
      resource: null,
      params: ["i32", "i32", "i32"],
      result: CaseRequest,
    },
    buffer: {
      wait: "never",
      resource: null,
      params: ["i32"],
      result: "void",
    },
    show: {
      wait: "never",
      resource: null,
      params: [str],
      result: "void",
    },
  },
  "hd:TestEngine": {
    input: {
      wait: "never",
      resource: null,
      params: [],
      result: EngineInput,
    },
    answer: {
      wait: "never",
      resource: null,
      params: [EngineStep],
      result: "void",
    },
  },
};
