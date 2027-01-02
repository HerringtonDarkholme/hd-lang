# Compiler Design: Runtime And Host Interface

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

The ABI table is `hd_host_abi`; the engine-neutral embedding API, grants
and the test model are `hd_run`; the engine is `hd_engine`, and what runs a
program on it with the native providers is `hd_host`; the JS host is `host/*.ts`.

## 16. Runtime

### 16.1 Where Each Piece Lives

The rule is the repository's: library code is hd in `lib/std`; the
compiler emits only what the spec names as intrinsic or what only it can
build.

| Piece | Where | Notes |
| --- | --- | --- |
| `List`, `Map`, `Set`, `Deque`, `Heap`, string operations, formatting, `Debug`, `Display`, JSON, iterators | hd in `lib/std` | over `std.rt.memory` buffers and string intrinsics; `Map` is an insertion-ordered table, and `Deque` stores `T?` in `List` slots, laid out as in docs/compiler/wasm.md §15.2 |
| `Choices`, shrink-free generators | hd in `lib/std` (`std.testing`) | the runner shrinks on the host side |
| `block_on`, `join!`, `race!`'s frame, `Waker` | compiler intrinsics | the spec names them so ([Standard Combinators](../../spec/lang/11-requirements-and-suspension.md#standard-combinators)); `race!` itself is hd in `std.task` |
| the default profile's providers of std's capability traits (`Console`, `Args`, ...) | provider stubs `selfhost/src/emit` generates from the ABI table (§17.1) | each method is a host import; the trait is plain hd in `lib/std` |
| frames, `join!` and `race!` frames, vtables, closure environments, entry wrappers, init sequencing, panic stubs, check sequences | generated | §12 to §15 |
| boundary encoders and decoders | generated per boundary type | like a derive, from the type's structure (§17.4) |
| `std.rt.memory` operations, string byte access, `dbg`, panics | intrinsics (`selfhost/src/resolve/intrinsics.hd`) | a few Wasm instructions each |
| float text, float parsing, case mapping | host primitives (`hd:prim`, §17.2) | the spec makes them host work |
| capability methods, `hd:rt` (block, abort, stderr, stdout, panic), `TestRunner`, `TestExecution`, `TestEngine` | host | §17 |

`Hasher` supplies typed `write_u8` through `write_u64`, `write_usize`,
signed-integer and `write_str` methods in `lib/std/core/mod.hd`.

### 16.2 Panics And Exit Codes

- A panic traps (§15.5). The host reports the category, the message, the
  location and the backtrace on standard error.
- `hd run` and `hd FILE` exit with the profile's panic status, which is
  never 101
  ([`module.profile.panic-status`](../../spec/lang/10-modules.md#r-module.profile.panic-status)).
- An entry that returns `.Err(e)` exits with status 1. The entry wrapper
  renders `e` and its cause chain in Wasm and writes them through the
  `hd:rt` stderr import. That import is not a capability, so a program
  whose row lacks `Console` can still report its error.
- A stack overflow is `stack-exhausted`, a refused heap allocation is
  `heap-exhausted`, and a passed wall deadline is `time-limit`.
- For an unreported trap, both hosts print `internal error: ...` and
  exit with the panic status.
- A test case's panic fails the case, or passes it under a matching
  `expect_panic` (§19.4).

### 16.3 Allocation

- Managed hd objects live in linear memory, with reference counts and
  cycle collection (`docs/compiler/wasm.md` §23).
- The exchange buffer (§17.3) shares linear memory with the RC heap;
  boundary encoders and decoders copy values through that buffer.

### 16.4 Metadata And The Import List

**The import list** is the only source of a module's capability needs
([`cli.cap.total.needs`](../../spec/cli/command-line.md#r-cli.cap.total.needs);
`Said.needs` of `selfhost/src/host_abi/module.hd`). Each capability trait's
methods are imported from module `hd:<Key>`, with `Key` as in the grant table
(`hd:Console`, `hd:FsRead`, `hd:Http`). Non-capability imports use `hd:rt`, `hd:prim`,
`hd:TestRunner`, `hd:TestExecution` and `hd:TestEngine`.

`hd FILE.wasm` treats a module with an import outside the ABI table
(`Said.unknown`, there) as not built by `hd`
([`cli.wasm.not-hd.detect`](../../spec/cli/command-line.md#r-cli.wasm.not-hd.detect)).

## 17. Host Interface And Embedding

### 17.1 One ABI Description

One table describes every host call. It is written in hd, in
`selfhost/src/host_abi/table.hd`:

```text
pub struct HostTrait:
    pub key: string
    pub std_path: string
    pub methods: List[HostMethod]

pub struct HostMethod:
    pub name: string                    # "read_text"
    pub params: List[Codec]             # Void | Scalar(I32 | I64 | F64) | Buffer(std type name)
    pub result: Codec
    pub waits: bool                     # start-and-poll
    pub resource: Resource?             # which argument the grant checks:
                                        # Path | Host | Addr | EnvName | Program | SysName

pub struct Table:
    pub traits: List[HostTrait]         # capability traits
    pub runners: List[HostTrait]        # WorkerPort, TestRunner, TestExecution, TestEngine
    pub handles: List[HostTrait]        # handle traits: Net's sockets, files, child processes,
                                        # standard input, a served request's Http, Clock and Console
```

Beside the table are the public capabilities that library code provides
over a wire trait (`BRIDGES`, for `std.http`), the runtime's own imports
and the `hd:prim` imports. `hd_host_abi::table` is the copy that the Rust
crates read, generated from it.

`selfhost/src/emit` generates the hd-side provider stubs from the table, and
`Said.unknown` reads the table's import names. Std's capability traits
remain declared in `lib/std`, and `selfhost/src/host_abi/agrees.hd` checks
the table against them: every row is a method of the trait it names, every
method a host must provide has a row, and no method takes a signed scalar.
Rust and JS codecs and method descriptors come from the ABI
model: `host/gen/abi.json` lists every method of the three tables with
the std types its values cross as, and each struct, enum and newtype
those types reach, read from `lib/std`'s declarations. From it:

- `host/gen/abi.ts` holds the JS codec of each of those std types and
  each method's descriptor (§17.10);
- `hd_host_abi/src/wire/types.rs` holds each of those std types as a
  Rust type of the same shape with its codec (`Wire`, built on
  `hd_host_abi::wire`'s `Enc` and `Dec`). The `wire` feature builds them, for this host
  and a durable engine, not for the web compiler;
- `hd_host/src/abi.rs` holds each method's descriptor
  (`METHODS`: import module and name, wait, resource argument,
  parameters and result), and `Id`, one variant per method (§17.5).

`selfhost/src/host_abi/model.hd` writes all of them, with
`hd_host_abi::table` and the texts both hosts print. It is the program
`abi_model` of `selfhost/STAGES`, which no build of `hd` runs: the test
`crates/hd_host_abi/tests/abi_model.rs` runs it on `lib/std` and fails when
the table or std change and the checked-in files do not. To add a host
call, add its row, run `bash scripts/build-stages.sh`, then the test with
`HD_BLESS=1`, which rewrites the files. Grant checks and providers stay
written by hand on both hosts, since each trait refuses in its own way
(§17.7).

**A runtime profile's own traits.** An entry row's trait that the table
does not list is a selected runtime profile's own, as a conformance
fixture's `Gauge`, `Sensor` or `Vault`
([Runtime Profiles](../../spec/conformance/README.md#runtime-profiles)).
`selfhost/src/emit` derives its row from the declaration: imports from
`hd:<Trait>` by method name, a wait when the method suspends, and every
argument and result in the exchange buffer, so each result gets the
checks of its declared type. Their providers are fixture code, never
enabled by the default host: `host/profiles.ts` on Node, and on `native`
`selfhost/src/suites/fixtures.hd`, in the suites' own process, which
`suite-engine` asks at each call (`hd_host/src/given.rs`).

### 17.2 Import Shapes

| Method kind | Import | Example |
| --- | --- | --- |
| scalars only, never waits | one function with Wasm parameters and results | `hd:Clock` `now() -> i64` |
| structured values, never waits | `(len: i32) -> i32`: arguments in the exchange buffer, result length back | `hd:Env` `get` |
| may wait | `name.start(len) -> (i32 status, i32 value)`, then `name.finish(h) -> i32` | `hd:FsRead` `read_text.start`, `read_text.finish` |
| runtime | `hd:rt` `block() -> i32`, `abort(h)`, `stderr(len)`, `stdout(len)`, `panic()`, `fact(len)`, `hash_seed() -> i64`, `path_is_windows`, `heap`, `thread_spawn`, `thread_watch.start`/`.finish`, `step_mode`, `step.start`/`.finish`, `idle(watch) -> i64`, `child`, `names`, `stop`, `served`, `worker(ours, theirs)` (`RUNTIME_IMPORTS` of `selfhost/src/host_abi/table.hd`) | |
| host primitive | `hd:prim` `name`, no receiver, never waits | `string_lower` |

An `i32` argument is unsigned on both hosts: a length, an address, a
count, a port or a handle number, a wasm32 `usize` past 2 GiB too. The
native host reads each with `usize_arg`, and the Node host with
`usize` (`host/core.ts`). Only `fact(len)`'s -1 is signed. No std host
method takes a signed 32-bit integer.

`hash_seed()` returns the 64-bit run seed. The instance asks once and
keeps the answer in runtime globals shared by a session's inputs.
`map_hash_seed` mixes that seed with a per-run counter to give each map
its own seed (`std-hash.map.seed-new`). A session's journal records the
host call as a `Call` row, so a rebuild reproduces the same seed sequence.
An emptying map takes a fresh seed; a `.clone()` keeps its source's
seed. Bucket placement uses foldhash 0.2 fast
(`std-hash.map.foldhash-fast`).

`fact(len)` marks where a facts body runs: it is called as the body
starts, with the body's label in the buffer, and with `-1` as it ends.
The host keeps the labels, innermost last, and every panic report, a
panic stub's or the host's own after a trap (`stack-exhausted`,
`time-limit`, `heap-exhausted`, `host-contract`), is
`fact-evaluation-failed` naming the innermost label and then the
original category while one runs (`annot.fact.eval.panic-runtime`). The host never calls into the
instance for it, so a trapped instance stays poisoned
(`flow.panic.poison`). On Node, a supervisor that stops a worker at its
time limit hears of each label from the worker, and names it the same
way. A journal does not record `fact`.

A `.start` call returns two values. Status `0` means the operation
finished at once: the result is in the buffer and `value` is its length.
Status `1` means it is pending and `value` is its handle. The leaf frame
registers its waker in the wake table under the handle and returns
Pending. When the handle appears in an `hd.wake(n)` batch, the next poll
calls `.finish(h)`, which writes the result into the buffer and returns
its length. The generated decoder checks every length against the
buffer's current size before reading. Imports use Wasm's module and
name fields (`hd:FsRead`, `read_text.start`), so the startup check reads
the module field alone.

**Handles.** A handle is instance-scoped and generation-tagged: 20 bits
of slot and 11 bits of generation, so it is never negative
(`hd_host_abi::Handle`). The host keeps one state per slot:

| State | Entered by | Then |
| --- | --- | --- |
| Pending | `.start` returning status 1 | completion moves it to Completed; `hd:rt/abort(h)` to Cancelled |
| Completed | the operation finishing | its handle is queued for the next `hd.wake` batch; `.finish(h)` frees the slot |
| Cancelled | `abort(h)` | a late completion is dropped; the slot is freed at once |

A freed slot's generation increments, so a stale handle never names a
new operation. The Wasm wake table stores the full handle and ignores a
wake whose generation does not match. `.finish` or `abort` on a stale
handle is a `host-contract` panic.

**Host primitives.** An intrinsic key in `PRIMITIVES`, `name`, is one
import `hd:prim` `name`. `selfhost/src/emit` lowers
its call as `Helper::HostPrim`: the one string argument is written in the
exchange buffer with its byte length as the parameter, a string result is
decoded from the buffer like a provider's, and a scalar result
(`snapshot_update`, `host_scope`) is the import's own result. A program
that never calls one has no such import. Four exist: `string_lower` and
`string_upper`, Unicode Default Case Conversion with full mappings as the
spec asks (`ß` gives `SS`, a final sigma by context), `snapshot_update` and
`host_scope`. Float text and parsing are std code
(`lib/std/float_text_internal.hd`), not primitives.

**Calls that std makes itself.** A native program calls C's functions
directly (`lib/std/rt/sys.hd`). The engine finds them by name, and in a static
executable of Linux, where no name is known, in a list that is linked in
(`crates/hd_engine/src/os/static_symbols.rs`). So the provider of a capability may be hd code:
`OWN_PROVIDERS` of `selfhost/src/host_abi/table.hd` names an adapter in
`lib/std` that the entry puts before the host's provider. At the start of a run
the adapter asks `host_scope` once. The answer is no scope, so that the host's
provider answers as before, on any system but Linux and macOS and if the run has
a journal, a replay or a test case's directory (`Host::scope`). Otherwise it is
everything, or the entries of the grant that limits the capability, which the
adapter then checks each call against. The files of Linux and macOS are such
calls (`OsReader`, `OsWriter` and `OsFile` of `lib/std/fs.hd`, over
`lib/std/rt/file.hd`). Under a limited grant `lib/std/fs_sandbox_internal.hd`
walks the path one open directory at a time, and the call acts on the last name
below the directory that the walk opened, following no link there. So nothing
that changes between the check and the call leads out of the grant. The
calls of a special file, such as a FIFO, may wait for another process: on Linux they are
the program's too, which waits for them in its reactor as for a pipe
(`lib/std/pipe_internal.hd`). The host has special files on macOS, whose FIFOs look ended
before anyone has opened them to write, and all files of Windows. A file that the
program holds itself goes to a child process of the host's as the system's number of it in
`StdioSource.id`, which the host opens once more before the program closes its own
(`OsProcess` of `lib/std/process.hd`). The sockets of Linux and macOS are such calls too (`OsNet`,
`OsStream`, `OsListener` and `OsUdp` of `lib/std/net.hd`, over
`lib/std/rt/socket.hd`), but the host looks names up, by the system's resolver on a
thread of its own. Several tasks may wait on one such handle, as on one of the host's,
so no loan of it is checked at run time: `OWN_HANDLES` beside `OWN_PROVIDERS` lists
these types. The child processes of Linux and macOS are such calls as well (`OsProcess`,
`OsChild`, `OsChildStdin` and `OsChildOutput` of `lib/std/process.hd`, over
`lib/std/rt/process.hd`): `posix_spawn`, pipes that do not wait, and `waitpid` once the
child's pidfd, or on macOS a `kqueue` with its process, says that it ended; on a Linux
that refuses `pidfd_open` the program looks every 5 ms. The program
tells the host of each child's start and end (`hd:rt/child`), since only the host
outlives the program's code: it kills the groups that are left when the program ends
or an interrupt does (`crates/hd_host/src/process/own.rs`). The host still starts a
child that has a file of the host's own, which only macOS has (a special file). The HTTP client of Linux and macOS is hd over those sockets (`OwnHttp` of `lib/std/http_client_internal.hd`, whose messages
`lib/std/http1_internal.hd` reads and writes), with TLS by rustls and Mozilla's roots, which hd holds
(`crates/hd_engine/src/os/tls.rs`). It checks each hop's host against the grant before it
looks the name up. An `Http` that a method of the host returns, such as the HTTP
server's `client`, stays the host's. So is the HTTP server (`OwnServer` of
`lib/std/http_server_internal.hd`): no task owns a connection, whose state goes on in calls of
the reactor (`Source.then`, `Alarm::calls`) and wakes the tasks that wait for it. The host only
says where to listen (`HD_SERVER_PORT`) and closes a pipe on SIGTERM (`host_stop`). The clocks, random bytes and console output are such calls too (`OsClock` of
`lib/std/time.hd`, `OsRandom` of `lib/std/random.hd`): console output only if it goes to
the process's own streams (`HostIo::process`). `OsConsole` of `lib/std/console.hd` writes
what a stream takes at once, and the host writes the rest, so only the host waits for a
full stream. An adapter that keeps the host's provider has it at an address (`kept` of
`lib/std/rt/memory.hd`), not behind a counted reference. Calls that wait at once, such as
two lookups of a name, would each have a loan on one object and conflict. A provider that
holds a reference may also be in a cycle, which links the cycle collector, 10 KB, into
the smallest program.

**Workers.** What a program of Linux or macOS sends its worker, and what that replies, is
hd too (`OwnWorkers` and `OwnPort` of `lib/std/workers_internal.hd`). The two instances
have a `socketpair` and nothing else: a message is a number, a size and a frame, and a
send that is cancelled says so by its number, so the worker leaves out what it has not
begun. Only the host can start an instance (`hd:rt/worker`, `crates/hd_host/src/workers.rs`):
it has both ends, and closes the worker's once its instance ends, a panic included, by
which the program learns that the worker is lost. Everywhere else the host serves
`Workers`, with one instance for each send.

**Calls that another program makes.** A run with a journal or a replay, a REPL session, a
test case and a Wasm program may not make such a call themselves: what their own heap
holds decides when the cycle collector runs, so a replay that makes fewer calls would
drop values at other moments, and Wasm memory has no address for the system. Their
sockets, child processes, HTTP client and HTTP server are hd all the same. The host gives the calls to a
second instance (`crates/hd_host/src/served.rs`), a small hd program that is
`std.remote.serve_calls` alone and runs on a thread of its own, `hd-serve`, with the
run's grants and its environment. It decodes each call, makes it with the providers above
and replies with the encoded result (`lib/std/served_internal.hd`), so what a journal
records is what it was, and the boundary's encoding does not change. A call that waits is
an operation of the reactor as any other (`Done::Served`); `abort` ends it in the other
program first, and a result that came too late goes back, so that the next read finds its
bytes (`std-net.cancel.read`). The first such call of a run starts the instance. `hd`
compiles the program the first time that a cache lacks it, in two or three seconds, and keeps
the image beside those of the stages (`crates/hd_command/src/engine/served.rs`); it then
starts in a millisecond. Each call costs two switches between threads, about 25
microseconds. The clients that a server's request hands out are the program's own
(`crates/hd_host/src/request_clients.rs`).

A command may name a file that the host has open. The host checks such a command as that
program will, since one that is refused takes no file, and lets go of the file: what it
sends has the system's number of a copy, which is that program's from when it takes the
message (`crates/hd_host/src/process/sent.rs`). The pipes of children are that program's own. It
reaps the children and its host kills what is left, so an interrupt and the end of the
run find them as in a native run. An `abort` returns once the call has ended there, and
with it the child that nobody waits for.

A test case starts the programs of its package, by name (`cli.test.process`), and each is
a process: `hd` itself, whose first word is `--run-pack` and whose second is a file with
the program's image, its grants and the places of its C libraries
(`appended` of `selfhost/src/native/executable.hd`), which `hd test` writes
once for each program and removes at its end. For a program of Node's engine it is Node.
The host looks the name up, checks the command in the case's directory, and sends one with
absolute paths (`crates/hd_host/src/process/command.rs`).

So the host has no sockets, HTTP client, HTTP server or children of its own on Linux and
macOS: `crates/hd_host/src/{net,http,server}` and most of `process`, with ureq, hyper and
rustls under them, are for Windows alone. A program that embeds the engine there and runs
a program that may not call the system itself has to offer the serving program
(`hd_host::served::offer`), or each of its calls of the network or of a child ends the run
with an internal error.

The files of these runs are the host's (`crates/hd_host/src/fs`): a call on a file waits for
nothing, and two switches between threads would take many times as long as the call
([docs/future-work/SERVED_FILES.md](../../docs/future-work/SERVED_FILES.md)).

**Who sleeps.** Where a native program waits for times or for its own open files, it
sleeps itself, in `epoll_wait` or `kevent` (`lib/std/rt/reactor.hd`), and not in
`hd:rt/block`. When every task waits, its idle hook asks `hd:rt/idle(watch)`
(`Host::idle`): 0 if the host has a delivery or a timer that is due, else the
nanoseconds until its next deadline (a timer of its own, the time limit, a
cleanup's limit), or a negative number for none. From then on the next delivery
writes 8 bytes to the open file `watch`, once, which wakes the program, and the
hook leaves the delivery to `hd:rt/block`. The program keeps the file until its process
ends, or until it has asked with a negative `watch` (`end_reactor`), as the program that
serves another's calls does. The clock is the system's own for both sides (`reactor::now_ns`). Each side takes its turn when both have something, so neither
waits for the other. Where the program waits for nothing of its own, the hook
returns at once and the host sleeps as before.

### 17.3 The Exchange Buffer

- One exported linear memory, `hd.x`, of one page at first, grown on
  demand. A module that crosses only scalars has none. The writer grows
  it: generated Wasm code before writing arguments, the host before
  writing a result. A refused growth, which `memory.grow` reports as
  `-1`, is the `heap-exhausted` panic on either side (§17.8).
- The caller writes encoded arguments at offset 0 and passes their length.
  The host writes the encoded result at offset 0 and returns its length.
- Calls do not nest: an instance runs on one thread, and no host call
  calls back into Wasm. `block` returns before any wake is processed, so
  one buffer is enough.
- **Strings and byte lists** cross as raw bytes, copied by a generated
  memory copy. A
  string crosses with no conversion
  ([`types.string.host-bytes`](../../spec/lang/04-type-system.md#r-types.string.host-bytes)).
  A string is a view (docs/compiler/wasm.md §15.2): Wasm to host
  copies only the viewed range, so a slice crosses at its own size,
  never its source's. Host to Wasm builds one exact-size array, viewed
  from start 0. The host reads the bytes in one slice. The loop reads
  and writes 8 bytes per step, then the tail one byte at a time.

### 17.4 Encoding Structured Values

A compact binary format, with both sides generated from the same type
description, so it needs no field names. `selfhost/src/tables/boundary.hd`
describes each boundary type as an `LTy` (its parts and Wasm layout, no
pool), and `selfhost/src/emit/rt/boundary.hd` generates one encoder `(off, values...) -> off'` and one decoder
`(off) -> (values..., off')` per `LTy`, as `rt` helpers, so methods that
cross the same type share them. The JS host writes the same bytes with
the codecs generated from the ABI model (`host/gen/abi.ts`), built on
`host/wire.ts`'s `Enc` and `Dec`, and the native host with those of
`hd_host_abi::wire::types`, built on `hd_host_abi::wire`.

| Value | Encoding |
| --- | --- |
| integers | LEB128; zigzag for signed; wider than 32 bits is an `i64` |
| floats | raw IEEE 754 little-endian bytes |
| `bool` | one byte, 0 or 1 |
| `char` | its scalar value |
| `string`, `List[u8]` | length, then bytes (for a string, the viewed range only) |
| list | count, then elements |
| struct, newtype | fields in declaration order; a newtype is a struct of one field, so `Path` is its string's bytes |
| enum | variant index, then payload fields |
| `Option` | 0, or 1 and the value |
| tuple | elements |
| host handle | its handle number, unsigned LEB128 |
| a struct with a field that is not `pub` | its JSON text, written by its `Serialize` and read by its `Deserialize` ([`module.boundary.serialize.exact`](../../spec/lang/10-modules.md#r-module.boundary.serialize.exact)) |

- Only boundary-safe types cross, as the spec defines them.
- **Arguments.** A method's structured arguments are encoded one after
  another at offset 0, with no count; the import's last parameter is
  their total length. Scalar arguments stay Wasm parameters, before it.
  A method whose only argument is a `string` passes the string's bytes
  alone, with no length prefix: the parameter is the length
  (`Console.write_sync`, `Env.get`, `TestRunner.snapshot_check`).
- **Results.** A waiting method's result is always in the buffer. A
  method that never waits returns a scalar as its Wasm result, a struct
  value of one `i64` field (`Timestamp`, `Instant`) as that `i64`, and a
  structured value in the buffer, with its length as the result.
- **An enum of tags** (each payload at most one payload-free enum) is read
  as one or two bytes, which are the general encoding's bytes for fewer
  than 128 variants.
- **Checks.** The encoder grows the buffer before it writes (a refused
  growth is `heap-exhausted`). The decoder checks every LEB128 byte and
  every length against the buffer's size, a variant index against the
  variant count, an option's tag against 1, and a narrow integer against
  its range; a failure is the `host-contract` panic.
- **Host handles.** A handle trait (`handles` in `selfhost/src/host_abi/table.hd`) becomes a
  trait value whose payload is a struct of the number and whose vtable's
  slots (`Helper::HandleSlot`) call `<Trait>.<method>` in the import
  module of the capability that made the handle, with the number first. The host keeps a closed handle's number, so every later
  call on it is `NetError.Closed`
  ([`std-net.handles.closed`](../../spec/std/net.md#r-std-net.handles.closed)).
  A supertrait's vtable, as `std.ops.AsyncDisposable`'s, is built the same
  way inside it: `AsyncDisposable.dispose!` calls `<Trait>.dispose`, which
  closes an open handle and does nothing for a closed one.
  A runtime profile's own trait that a profile method returns crosses
  the same way, its slots imported from `hd:<Trait>` by method name with
  the number first (the `disposed-file` profile's `FileHandle`).
- **Native package handles.** A native provider's returned handle trait
  object moves into its instance's registry (`native/handles.rs`) as the
  result is encoded, with its contract interface and its trait's
  generated dispatch. Its number has the operation handles' slot and
  generation layout plus one; a method call or `$release` checks slot,
  generation and trait in O(1), the call lends the object out of its slot
  so its result may issue more, and the release drops it with no provider
  call. A released slot's generation moves on, and a slot whose
  generations are spent retires, so no number is issued twice.
- **Recursion.** A recursive struct or enum crosses through one encoder
  and one decoder, each calling itself where the type recurs, so a
  value crosses at any depth. An hd value at the boundary has no cycle:
  boundary-safe types hold no reference, closure or trait value, and value
  edges never close one. A package
  provider's JS value can; its generated codec tracks the values on its
  path and fails `boundary-cycle`
  ([`module.boundary.cycle.tracked`](../../spec/lang/10-modules.md#r-module.boundary.cycle.tracked)).
  A package schema writes the type as a `Rec(id, body)` binder whose
  recurrences are `Ref(id)`.
  Maps, functions and other trait values do not cross; a host method
  over one stops at Link as unsupported.

Every type of the ABI table crosses by these rules. `host/gen/abi.json`
lists each one with its fields and variants in declaration order, which
is the byte order.

So `Result[string?, ConsoleError]` is `0 0` at the end of input, `0 1`
and the line for a line, `1 0` for `Closed`, or `1 2` and a zigzag code
for another host read failure;
`Result[List[Entry], FsError]` is `0`, the count and the entries, or `1`,
the variant index and the path.

### 17.5 Host Calls On `native`

- Host methods are plain synchronous Rust functions, defined per import
  with `Linker::func_new` (`host/link.rs`).
- **One interception point.** Every import, std's, the runtime's, a
  package's and a C provider's, is defined through `host/boundary.rs`
  `define`. A run that a durable engine wraps (`NativeInstance::wrap`,
  `RunOptions::engine`, `hd_run::durable::Engine`) sees each call's
  request before dispatch and its reply before delivery, and may serve or
  refuse it; providers know nothing about it. Without an engine a call
  pays one check. See
  [durable runs](../../docs/compiler/durable-runs.md).
  With start-and-poll no Wasm call ever waits inside the engine, so a task
  needs no stack of its own, and each call stays a plain native call.
- **Imports from the model.** An import of a host method is found in
  the generated `METHODS` (§17.1) by module and name: a method that never
  waits by its own name, one that may by `.start` and `.finish`. Its
  descriptor gives the shape of its results, which the linker checks
  before any effect, and which parameter holds its argument length, which
  a REPL journal records. `host/call.rs` routes on its `Id` to its
  trait's provider, so a method the model adds does not compile until a
  provider handles it. Each provider is one module with one `call` entry
  (`console`, `sys` for `Clock`, `Sys`, `Random`, `Args` and `Env`, `fs`,
  `process`, `http`, `net`, `server::provider` for `HttpServer`,
  `workers`, `testing::provider`, and `given` for what the host's embedder answers itself); the plumbing they share is `runtime/` (the reactor and its
  handles, the threads for calls that block, the epoch ticker) and
  `host/offload.rs` (the `.start` and `.finish` of what something else does). A provider decodes its arguments and encodes its result with the
  generated std types. It decodes every argument before any grant or
  handle check, as the JS host does, so a malformed argument is the
  `host-contract` panic on both engines whatever the grants.
- **The network's providers are a value.** `Http`, `HttpServer` and `Net`
  hold more than half of a standalone runtime's code (TLS, an HTTP client and
  server). Only `Network::ALL` (`network.rs`) names them, and a run is given
  it by its executable's `main`. `hd-runtime-offline` passes `Network::NONE`,
  so the linker drops them; `hd build --release` takes that runtime for a
  program that imports none of the three and needs nothing else of the other
  (`selfhost/src/unified/executables.hd`). Code that every runtime reaches
  must take the run's `Network` and never name `ALL`; a test looks for
  TLS in the stub. Only Windows has these providers in Rust. On Linux and macOS
  `ALL` holds TLS alone: a program calls the system itself, and the executable of
  one over a Wasm memory that imports any of the three, or `Process`, carries the
  serving program (§17.2).
- **The small runtime holds no second way to do a thing.** The host also
  runs programs over a Wasm memory, those of a package with `@host` traits,
  and those that are recorded, replayed or tested, whose files, children and
  sockets are then its own. On Linux and macOS nearly every executable needs
  none of that, so `hd-runtime-offline` is built with the feature `slim`:
  `crate::WHOLE` is false there, and a value of `Only<T>` cannot exist, so the
  linker drops what they guard (`src/whole.rs`). The code is compiled all the
  same. A program that needs more gets `hd-runtime`.
- **The runtime without the network is static on Linux.** A release links
  `hd-runtime-min-offline` with musl (`scripts/static-runtime.sh`): a dynamic
  linker, glibc and `libgcc_s` are most of what a small program's start
  takes. musl's allocator and its copies for x86-64 are slow, so the stub
  has its own (`src/bin/static_runtime/`). Linux maps code in windows of
  64 KiB, so the linker puts the functions that a start runs next to each
  other, by a list that `scripts/runtime-order.ts` makes from a profile;
  Chrome's and Android's order files do the same. The script builds Rust's
  standard library with it, for size and with a panic that is one illegal
  instruction: the texts of panics, their formatting and the reader of debug
  information were a third of the stub. Only a bug in hd reaches such a panic,
  and `static_runtime/stop.rs` then says where it was, with exit status 101.
  A static executable opens
  no library, so on Linux a program with a C provider has `hd-runtime`, as
  one with the network has. `cargo install` builds all of them with the host's C
  library.
- **What another thread does**: a `.start` that cannot finish at once
  returns a handle and gives an `Answer` (`runtime/reactor.rs`) to whoever
  has the result later: a worker, a step instance, the serving program, or a
  thread that blocks in the system, such as in the open of a FIFO
  (`runtime/pool.rs`; each call has a free thread or a new one, and idle
  threads end). It puts the result in its instance's reactor inbox. Timers
  and standard-input lines complete through the same inbox, but a wait that
  only input can end reads it on the program's own thread; a console
  write never waits (`host/output.rs` blocks until the stream takes it). On
  Windows the providers of the network and of children also run tasks on one
  tokio runtime, on a thread named `hd-io` that the first of them starts
  (`runtime/io.rs`). Linux and macOS have no such runtime.
- **The driver loop** (§14.4) runs in `hd_host`: poll, then wait
  on the reactor's condvar for the next completion (a timer's deadline or
  a delivery), then wake and poll again. **`hd:rt/block`** waits the
  same way inside a host call (§14.9).
- **Abort**: `hd:rt/abort(h)` ends the operation; HTTP requests and timers
  stop for real
  ([`req.cancel.external-abort`](../../spec/lang/11-requirements-and-suspension.md#r-req.cancel.external-abort)).
  A blocking special-file operation (a FIFO) only has its result dropped.
  Disposing a `File` completes the reads pending on it with `Closed` the
  same way (`std-io.read.pending-closed`), and its descriptor closes when
  the abandoned OS read returns.
- **Path sandbox.** Granted directories are opened once as `cap-std`
  directory handles, and every file operation resolves relative to them,
  which removes a check-then-use race on symbolic links, as the host
  capabilities spec asks (`fs/sandbox.rs`). A handle is opened at its
  first use, from the file system root without following any link, and
  kept for the run. An operation on a granted entry itself goes through
  the entry's parent by name and never follows a link there. A `remove`
  or `rename` that takes a granted directory away drops its handle, so a
  directory made again at that path is opened afresh. A trait with no
  limit acts by name with `std::fs`.

### 17.6 Host Calls In The Browser

`host/web.ts` runs the program in a dedicated worker. `Http.send` uses
a synchronous, same-origin `XMLHttpRequest` that finishes inside `.start`;
`Clock.sleep` completes later. HTTP holds the worker until the request
ends and cannot be cancelled from that worker. The browser path needs no
JSPI or `WebAssembly.promising` wrappers.

### 17.7 Capability Grants

- **Startup refusal.** Before instantiation, the host reads the import
  list, maps each `hd:<Key>` module to its trait, and refuses with status
  101 when a needed trait is totally denied, naming the setting
  ([Total Deny](../../spec/cli/command-line.md#total-deny);
  `selfhost/src/command/denied.hd`). Nothing runs before the check, not even init.
- **Partial deny.** The provider extracts the method's resource argument,
  checks it against the grant (`hd_run::Grants`), and on a refusal
  encodes the method's `NotGranted` variant as the result. The program
  sees an ordinary `.Err`
  ([`cli.cap.partial.refuse`](../../spec/cli/command-line.md#r-cli.cap.partial.refuse)).
  `Env.get` returns `.None` and the host prints the one-line notice once
  per name.
- Checks live in host providers only, never in hd code, as the host
  capabilities spec requires.
- **On Node,** `hd run` and `hd FILE` write the run's grant and its
  `Args.program` into the run host's configuration; `hd test` writes each
  case's grant into the test host's. Every provider of `host/core.ts`
  asks `createGrant`'s checks before it touches a resource, and `rename!`
  checks both paths
  ([`cli.cap.scope.rename`](../../spec/cli/command-line.md#r-cli.cap.scope.rename)).
  The test runner's `Process` provider starts the package's executables
  and tasks, built by `hd test` with the package's `[capabilities]` table
  ([`cli.cap.source.hd-run.entry`](../../spec/cli/command-line.md#r-cli.cap.source.hd-run.entry)),
  in the package directory.
- **`Http` on Node.** `send!` finishes inside its `.start`: the program's
  thread hands the request to a client thread (`host/http.ts`) and waits
  on a shared flag, so `block_on` never needs the event loop. The client
  checks the grant for the URL and for each redirect target
  ([`cli.cap.scope.redirect`](../../spec/cli/command-line.md#r-cli.cap.scope.redirect))
  before it connects.
- **`Net` on Node.** Each instance has a client thread of its own
  (`host/net.ts`) that holds its sockets and is stopped when the
  instance ends. Every operation finishes inside its `.start`: `read!`,
  `accept!` and `receive!` hold the program until data, a connection or a
  datagram arrives. The program's thread checks the host's form and the
  grant
  ([`cli.cap.scope.net`](../../spec/cli/command-line.md#r-cli.cap.scope.net),
  [`std-net.send-to.grant`](../../spec/std/net.md#r-std-net.send-to.grant))
  before it posts an operation.

### 17.8 Resource Limits

| Limit | Mechanism | Failure |
| --- | --- | --- |
| time (`--time-limit`, a test's `timeout`) | epoch interruption: one `hd-epochs` thread per process, started only when a store has a deadline, increments every registered engine's epoch every 10 ms; the store's epoch callback checks the wall clock, which stays authoritative. Only code compiled for it has the checks (`EngineConfig::epochs`): a run with a time limit or guest sampling, a test, a REPL session. A plain run's code, and its release image, have none; a release image is keyed by the choice, and a plain one refuses a run that needs them | `time-limit`; a pending host wait is cut at the same deadline |
| an embedder's cancel (`HostInterrupt`) | `cancel.rs`: the request sets a flag and wakes the reactor. A request found in a host wait becomes a repoll that calls `hd.cancel`, then `hd.abandon` at the next request or at the cleanup deadline, which the wait honors as a timer; a request found in Wasm stops it through the epoch callback, so the store needs epochs. `hd run` sets none: an unhandled Ctrl-C ends `hd` by the signal, after its handler kills the children's process groups (`hd_run::groups`, `cli.cancel.kill`) | the run ends cancelled or stopped, status 130 |
| linear memory and the exchange buffer | no limit of the host's own: what the module declares, and the machine. Each Wasm64 memory reserves 256 GiB of address space (`hd_engine/src/layout.rs`, `REACH_64`) and never moves to grow. A failed growth makes `memory.grow` return `-1`, which the writer turns into `heap-exhausted` (§17.3) | `heap-exhausted` |
| stack | `Config::max_wasm_stack`, 16 MiB by default | `stack-exhausted` |

**Test timeouts on Node.** A test case's `timeout` is evaluated first in
its instance and reported with `TestRunner.report_timeout`
([`std-testing.runner.timeout`](../../spec/std/testing.md#r-std-testing.runner.timeout)).
The JS host fails a body that ends after its deadline, and cuts a host
wait (`block`, the driver's wait) at the deadline, with `time-limit`. V8
cannot interrupt a Wasm loop from its own thread, so `host/test.ts` runs
the cases in a worker thread: its main thread stops a worker whose body
is still running 50 ms past the deadline, reports that run as a
`time-limit` panic, and starts a new worker at the next row or case.

### 17.9 The Embedding API

The CLI is a host on this API; the test runner and later embedders are
others. It lives in `hd_run`:

```rust
pub trait Instance {
    fn init(&mut self) -> RunEnd;                    // runs hd.init
    fn poll(&mut self) -> Poll<RunEnd>;              // runs hd.poll
    fn wake(&mut self, handles: &[u32]);
    fn completed(&mut self) -> Vec<u32>;
}
pub struct HostSetup { pub grants: Grants, pub limits: Limits, pub args: Vec<String>, pub program: String }
pub enum RunEnd {
    Exit(u8),
    Panic { category: String, message: String, frames: Vec<(u32, u32)>, reported: bool },
    Cancelled, Stopped, Diverged, Internal(String),
}
```

`native` loads and instantiates the module in the process. Node runs the
whole program in one child, whose host writes the status and the frames of a panic to
`end.json`.
`RunEnd::report` maps the result to a status and writes any pending
diagnostic. The CLI resolves panic frames to source locations. A guest
exit retains its meaning even when its code matches a host status.

- `hd run` builds a `HostSetup` from the package's grant. `hd test`
  builds one per test kind (§19.3).
- The native host binds its providers directly in the engine's linker
  (`hd_host/src/host/`). For package host traits, a Rust embedder
  registers `native::Bindings` through
  `NativeEngine::instantiate_with_bindings`; the generated `.host.rs`
  companion supplies typed provider traits and dispatch. Registration
  and the application grant are both required (`native.rs`, `host/package.rs`).
- Portable-Wasm compiled modules are cached in process, keyed by their
  bytes (`cache.rs`), and compiled whole. The program `hd` keeps machine code
  function by function in `clpack` entries (`selfhost/src/native/pack.hd`),
  which this crate reads and writes for it (`code_store.rs`). It
  publishes reusable `.native` native artifacts. Their loader maps the open
  image through `Module::deserialize_open_file`, confining the unsafe
  contract to that artifact boundary. See
  [compile caches](../../docs/compiler/engines-and-test-runner.md#182-compile-caches).

- A ported compiler stage (#3384, `stage.rs`) is a release image that
  `hd_driver::selfhost` calls per file. `Stage` links its imports once
  into an `InstancePre`, as the test engine does, and each call
  instantiates it afresh on a reused thread with a run's stack, with the
  native provider of the stage's own `@host` trait that the caller
  registers for the call. The source and each column cross as local
  references the call lends that provider
  (`module.host.package.native-references`): one copy each, between the
  guest heap and the provider's slice. A stage may import only its
  package host traits, `Console`, `hd:rt` and `hd:prim`; every other trait
  is refused when it loads.
- A lent reference is an import parameter, its address and a list's
  length, as a C reference is (`package.rs` `c_regions`), and the
  provider's dispatch takes it from `native::Borrowed` as `&[T]`,
  `&mut [T]`, `&T` or `&mut T`, whose lifetime ends with the call. The
  host checks each span lies in the guest heap and that a `&mut` one
  overlaps no other before it makes the slices.

### 17.10 The Generated JS Glue

Only codecs and method descriptors are
generated. `host/gen/abi.ts`, generated from the ABI model (§17.1), holds
each std type's codec, built on `host/wire.ts`'s encoding, and `METHODS`:
each method by import module and name, with its wait flag, its resource
argument, and its parameters and result (a scalar as its Wasm type, any
other value as its codec). `host/core.ts` makes the import object from
them around providers: each method a JS function that takes and returns
plain values (`traitImports`). It also holds the platform-neutral
providers and the entry driver; `host/node.ts` and `host/web.ts` add
platform providers; `host/run.ts`, `host/test.ts` and `host/cases.ts`
drive runs and tests. Grant checks stay in each provider, since each
trait refuses in its own way (§17.7).
