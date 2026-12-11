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
  method,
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
export const JsonWriteError = variants({
  DuplicateKey: { path: str },
  InvalidTaggedPayload: { path: str },
  InvalidFlatten: { path: str },
  InvalidCall: { path: str, expected: str },
});
export const FormError = variants({
  Unsupported: { field: str },
  Missing: { field: str },
  Invalid: { field: str, text: str },
});
export const BodyError = variants({
  Used: {},
  Json: { error: JsonError },
  JsonWrite: { error: JsonWriteError },
  Form: { error: FormError },
  TooLarge: { limit: unsigned },
  Streamed: {},
});
export const CancelReason = variants({
  Disconnected: {},
  Deadline: {},
  Stopping: {},
});
export const ChildOutput = handle;
export const ChildProcess = handle;
export const ChildStdin = handle;
export const Clock = handle;
export const Path = newtype(str);
export const StdioSource = data({
  kind: unsigned,
  id: unsigned64,
});
export const Stdio = variants({
  Inherit: {},
  Null: {},
  Append: { path: Path },
  Piped: {},
  Stdout: {},
  Handle: { source: StdioSource },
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
export const Console = handle;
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
  nanos: signed64,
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
  overruns: option(str),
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
  seconds: signed64,
  nanos: unsigned,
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
export const Http = handle;
export const Instant = data({
  seconds: signed64,
  nanos: unsigned,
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
export const RequestEnd = variants({
  Completed: {},
  Failed: {},
  Abandoned: {},
});
export const RequestId = data({
  generation: unsigned64,
  sequence: unsigned64,
});
export const SeekFrom = variants({
  Start: { position: unsigned64 },
  End: { offset: signed64 },
  Current: { offset: signed64 },
});
export const ServerError = variants({
  Listen: { address: str, message: str },
  NotGranted: { address: str },
  Closed: {},
  Expired: {},
  Other: { message: str },
});
export const ServerLimits = data({
  concurrency: unsigned,
  deadline: Duration,
  cleanup: Duration,
  after: Duration,
  drain: Duration,
  body: unsigned,
  headers: unsigned,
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
export const WireIncoming = data({
  id: RequestId,
  request: WireRequest,
  more: boolean,
  client_address: str,
  budget: Duration,
  scoped: boolean,
});
export const Write = handle;

// Each host method by import module and name (crates/hd_run_wasmtime/DESIGN.md
// §17.2): `wait` is "never" for one import or "may" for `.start` and
// `.finish`; `resource` names the argument a grant checks; a scalar
// parameter or result is its Wasm type, any other a codec over the
// exchange buffer.
export const METHODS = {
  "hd:Console": {
    write_sync: method("never", null, [str], result(unit, ConsoleError)),
    write_error_sync: method("never", null, [str], result(unit, ConsoleError)),
    stdout: method("never", null, [], Write),
    stderr: method("never", null, [], Write),
    is_terminal: method("never", null, [ConsoleStream], boolean),
    terminal_size: method(
      "never",
      null,
      [ConsoleStream],
      result(option(TerminalSize), ConsoleError),
    ),
    "Write.write": method("may", null, ["i32", bytes], result(unit, IoError)),
    "Write.flush": method("may", null, ["i32"], result(unit, IoError)),
  },
  "hd:ConsoleInput": {
    read_line: method("may", null, [], result(option(str), ConsoleError)),
    read_all: method("may", null, [], result(str, ConsoleError)),
    stdin: method("never", null, [], StdinHandle),
    "StdinHandle.read": method("may", null, ["i32", "i32"], result(bytes, IoError)),
  },
  "hd:Clock": {
    now: method("never", null, [], Timestamp),
    monotonic: method("never", null, [], Instant),
    sleep: method("may", null, ["i64"], "void"),
  },
  "hd:FsRead": {
    read_bytes: method("may", "path", [Path], result(bytes, FsError)),
    read_text: method("may", "path", [Path], result(str, FsError)),
    list_dir: method("may", "path", [Path], result(list(Entry), FsError)),
    stat: method("may", "path", [Path], result(option(Entry), FsError)),
    lstat: method("may", "path", [Path], result(option(Entry), FsError)),
    read_link: method("may", "path", [Path], result(option(Path), FsError)),
    canonicalize: method("may", "path", [Path], result(Path, FsError)),
    open: method("may", "path", [Path], result(File, FsError)),
    "File.host_handle": method("never", null, ["i32"], option(unsigned64)),
    "File.read": method("may", null, ["i32", "i32"], result(bytes, IoError)),
    "File.read_at": method("may", null, ["i32", "i64", "i32"], result(bytes, IoError)),
    "File.size": method("may", null, ["i32"], result(unsigned64, IoError)),
    "File.write": method("may", null, ["i32", bytes], result(unit, IoError)),
    "File.flush": method("may", null, ["i32"], result(unit, IoError)),
    "File.set_len": method("may", null, ["i32", "i64"], result(unit, IoError)),
    "File.sync_all": method("may", null, ["i32"], result(unit, IoError)),
    "File.sync_data": method("may", null, ["i32"], result(unit, IoError)),
    "File.seek": method("may", null, ["i32", SeekFrom], result(unsigned64, IoError)),
    "File.metadata": method("may", null, ["i32"], result(Entry, IoError)),
    "File.set_times": method("may", null, ["i32", FileTimes], result(unit, IoError)),
    "File.dispose": method("may", null, ["i32"], "void"),
  },
  "hd:FsWrite": {
    create_temp_dir: method("may", null, [str], result(Path, FsError)),
    remove_temp_dir: method("may", "path", [Path], result(unit, FsError)),
    remove_dir_all: method("may", "path", [Path], result(unit, FsError)),
    write_bytes: method("may", "path", [Path, bytes], result(unit, FsError)),
    write_text: method("may", "path", [Path, str], result(unit, FsError)),
    append_text: method("may", "path", [Path, str], result(unit, FsError)),
    append_bytes: method("may", "path", [Path, bytes], result(unit, FsError)),
    create_dir: method("may", "path", [Path], result(unit, FsError)),
    remove_file: method("may", "path", [Path], result(unit, FsError)),
    remove_dir: method("may", "path", [Path], result(unit, FsError)),
    create_dir_all: method("may", "path", [Path], result(unit, FsError)),
    remove: method("may", "path", [Path], result(unit, FsError)),
    rename: method("may", "path", [Path, Path], result(unit, FsError)),
    copy: method("may", "path", [Path, Path], result(unit, FsError)),
    symlink: method("may", "path", [Path, Path], result(unit, FsError)),
    hard_link: method("may", "path", [Path, Path], result(unit, FsError)),
    set_readonly: method("may", "path", [Path, boolean], result(unit, FsError)),
    set_permissions: method("may", "path", [Path, unsigned], result(unit, FsError)),
    open_options: method("may", "path", [Path, OpenOptions], result(File, FsError)),
    create: method("may", "path", [Path], result(option(FileWriter), FsError)),
    "FileWriter.write": method("may", null, ["i32", bytes], result(unit, IoError)),
    "FileWriter.flush": method("may", null, ["i32"], result(unit, IoError)),
    "FileWriter.dispose": method("may", null, ["i32"], "void"),
  },
  "hd:Random": {
    next_u64: method("never", null, [], "i64"),
    fill: method("never", null, ["i32"], bytes),
  },
  "hd:Http": {
    send: method("may", "host", [WireRequest], result(WireResponse, WireHttpError)),
  },
  "hd:HttpServer": {
    start: method("may", null, [ServerLimits], result(ServerLimits, ServerError)),
    accept: method("may", null, [], result(option(WireIncoming), ServerError)),
    read: method("may", null, [RequestId, "i32"], result(bytes, ServerError)),
    respond: method("may", null, [RequestId, WireResponse, boolean], result(unit, ServerError)),
    write: method("may", null, [RequestId, bytes], result(unit, ServerError)),
    cancelled: method("may", null, [RequestId], CancelReason),
    finish: method("never", null, [RequestId, RequestEnd], "void"),
    client: method("never", null, [RequestId], Http),
    clock: method("never", null, [RequestId], Clock),
    console: method("never", null, [RequestId], Console),
    "Http.send": method("may", "host", ["i32", WireRequest], result(WireResponse, WireHttpError)),
    "Clock.now": method("never", null, ["i32"], Timestamp),
    "Clock.monotonic": method("never", null, ["i32"], Instant),
    "Clock.sleep": method("may", null, ["i32", "i64"], "void"),
    "Console.write_sync": method("never", null, ["i32", str], result(unit, ConsoleError)),
    "Console.write_error_sync": method("never", null, ["i32", str], result(unit, ConsoleError)),
    "Console.stdout": method("never", null, ["i32"], Write),
    "Console.stderr": method("never", null, ["i32"], Write),
    "Console.is_terminal": method("never", null, ["i32", ConsoleStream], boolean),
    "Console.terminal_size": method(
      "never",
      null,
      ["i32", ConsoleStream],
      result(option(TerminalSize), ConsoleError),
    ),
  },
  "hd:Workers": {
    send: method("may", null, [bytes], result(bytes, CrossError)),
  },
  "hd:Net": {
    lookup: method("may", "host", [str], result(list(str), NetError)),
    connect: method("may", "addr", [str, "i32"], result(TcpStream, NetError)),
    listen: method("may", "addr", [str, "i32"], result(TcpListener, NetError)),
    bind_udp: method("may", "addr", [str, "i32"], result(UdpSocket, NetError)),
    "TcpStream.read": method("may", null, ["i32", "i32"], result(bytes, NetError)),
    "TcpStream.write": method("may", null, ["i32", bytes], result(unit, NetError)),
    "TcpStream.set_timeout": method(
      "never",
      null,
      ["i32", option(Duration)],
      result(unit, NetError),
    ),
    "TcpStream.set_nodelay": method("never", null, ["i32", "i32"], result(unit, NetError)),
    "TcpStream.set_keepalive": method(
      "never",
      null,
      ["i32", option(Duration)],
      result(unit, NetError),
    ),
    "TcpStream.close": method("never", null, ["i32"], result(unit, NetError)),
    "TcpStream.dispose": method("may", null, ["i32"], "void"),
    "TcpListener.accept": method("may", null, ["i32"], result(TcpStream, NetError)),
    "TcpListener.set_timeout": method(
      "never",
      null,
      ["i32", option(Duration)],
      result(unit, NetError),
    ),
    "TcpListener.local_address": method(
      "never",
      null,
      ["i32"],
      result(tuple(str, unsigned), NetError),
    ),
    "TcpListener.close": method("never", null, ["i32"], result(unit, NetError)),
    "TcpListener.dispose": method("may", null, ["i32"], "void"),
    "UdpSocket.send_to": method("may", "addr", ["i32", str, "i32", bytes], result(unit, NetError)),
    "UdpSocket.receive": method("may", null, ["i32", "i32"], result(Datagram, NetError)),
    "UdpSocket.set_timeout": method(
      "never",
      null,
      ["i32", option(Duration)],
      result(unit, NetError),
    ),
    "UdpSocket.local_address": method(
      "never",
      null,
      ["i32"],
      result(tuple(str, unsigned), NetError),
    ),
    "UdpSocket.close": method("never", null, ["i32"], result(unit, NetError)),
    "UdpSocket.dispose": method("may", null, ["i32"], "void"),
  },
  "hd:Process": {
    run: method("may", "program", [Command], result(ProcessOutput, ProcessError)),
    output_bytes: method("may", "program", [Command], result(ProcessOutputBytes, ProcessError)),
    status: method("may", "program", [Command], result(signed, ProcessError)),
    spawn: method("may", "program", [Command], result(ChildProcess, ProcessError)),
    which: method("may", "program", [str], result(option(Path), ProcessError)),
    id: method("never", null, [], "i32"),
    "ChildProcess.id": method("never", null, ["i32"], "i32"),
    "ChildProcess.kill": method("never", null, ["i32"], "void"),
    "ChildProcess.terminate": method("never", null, ["i32"], "void"),
    "ChildProcess.wait": method("may", null, ["i32"], result(ProcessOutput, ProcessError)),
    "ChildProcess.try_wait": method("may", null, ["i32"], result(option(signed), ProcessError)),
    "ChildProcess.take_stdin": method("never", null, ["i32"], option(ChildStdin)),
    "ChildProcess.take_stdout": method("never", null, ["i32"], option(ChildOutput)),
    "ChildProcess.take_stderr": method("never", null, ["i32"], option(ChildOutput)),
    "ChildProcess.release": method("never", null, ["i32"], "void"),
    "ChildStdin.host_handle": method("never", null, ["i32"], option(unsigned64)),
    "ChildStdin.write": method("may", null, ["i32", bytes], result(unit, IoError)),
    "ChildStdin.flush": method("may", null, ["i32"], result(unit, IoError)),
    "ChildStdin.close": method("never", null, ["i32"], "void"),
    "ChildOutput.host_handle": method("never", null, ["i32"], option(unsigned64)),
    "ChildOutput.read": method("may", null, ["i32", "i32"], result(bytes, IoError)),
  },
  "hd:Sys": {
    os: method("never", "sys-name", [], result(str, HostError)),
    arch: method("never", "sys-name", [], result(str, HostError)),
    hostname: method("never", "sys-name", [], result(str, HostError)),
    cpu_count: method("never", "sys-name", [], result(unsigned, HostError)),
    current_dir: method("never", "sys-name", [], result(Path, HostError)),
    current_exe: method("never", "sys-name", [], result(Path, HostError)),
    absolute: method("never", "sys-name", [Path], result(Path, HostError)),
  },
  "hd:Signals": {
    wait: method("may", null, [Signal], "void"),
  },
  "hd:Env": {
    get: method("never", "env-name", [str], option(str)),
    names: method("never", null, [], list(str)),
    vars: method("never", null, [], list(tuple(str, str))),
  },
  "hd:Args": {
    program: method("never", null, [], str),
    list: method("never", null, [], list(str)),
  },
  "hd:WorkerPort": {
    next: method("never", null, [], option(bytes)),
    reply: method("never", null, [bytes], "void"),
  },
  "hd:TestRunner": {
    row: method("never", null, ["i32"], "i32"),
    report_timeout: method("never", null, ["i64"], "void"),
    snapshot_check: method("never", null, [str], str),
    temp_dir: method("never", null, [], str),
    skip: method("never", null, [str], "void"),
  },
  "hd:TestExecution": {
    request: method("never", null, ["i32", "i32", "i32"], CaseRequest),
    buffer: method("never", null, ["i32"], "void"),
    show: method("never", null, [str], "void"),
  },
  "hd:TestEngine": {
    input: method("never", null, [], EngineInput),
    answer: method("never", null, [EngineStep], "void"),
  },
};
