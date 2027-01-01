# Minimal OS Interface

Status: accepted, 2027-01-01, with the answers below; domain: compiler internals, runtime and host. Addresses [#3384](https://github.com/HerringtonDarkholme/hd-lang/issues/3384).

## Proposal

Native hd programs call the operating system from hd. Four small surfaces are all that is not hd:

1. `@extern("c")`: a declaration in `std.rt` that is a C function. User code cannot write it.
2. A TLS shim in C, over the system's own TLS library. hd never has its own cryptography.
3. A trap shim in C, which notes a signal or a Windows exception and leaves the program. hd then says which trap it was.
4. A stack switch in assembly, for the JIT and the REPL. A standalone program needs none.

Files, sockets, processes, HTTP and the event loop above them are ordinary hd, and their Rust is deleted.
`@extern("c")` and its companion `host_scope` are new compiler-known names. The owner accepted both on 2027-01-01.

```text
# lib/std/rt/sys.hd, which only std can import
@extern("c")
fn munmap(address: usize, bytes: usize) -> i32:
    panic("extern")

# C's name differs, and C declares two parameters and then `...`
@extern("c", "open", fixed=2)
fn c_open(path: usize, flags: i32, mode: u32) -> i32:
    panic("extern")
```

A call is a load of the address and an indirect call, on the program's own stack.

## Questions

The owner gave each answer on 2027-01-01. Question 5 is asked again, and question 10 is new.

1. Accept `@extern("c")` as a std-only decorator? **Yes.** No ordinary hd can reach a C function, so no library can replace it. It adds one decorator and one low instruction.
2. Accept `host_scope(capability) -> string`, which tells std whether anything limits a capability and gives a limited grant's entries? **Yes.** Std can then skip the host without skipping a grant, a journal or a replay. It replaces `host_ambient`, which said only yes or no.
3. May std check grants inside the program's own process, once the Rust providers go? **Yes for hd code.** The type system keeps user code away from `std.rt`. A package with C providers must then count as holding every grant, as its C code can already do anything ([appendix A](#capability-enforcement)).
4. Which TLS library? **The system's own, everywhere:** OpenSSL on Linux, Secure Transport on macOS, Schannel on Windows. The runtime stays small and the system patches it. On macOS hd then cannot reach a server that speaks only TLS 1.3, and on Linux HTTPS needs `libssl` installed ([appendix A](#tls)). The trusted roots are the system's too.
5. Five functions over a socket, or seven over buffers? **Asked again; recommended: the five.** The owner accepted seven, for two faults that the brief's five seemed to have. The five that are built do not have them: a read or a write steps the handshake and says what failed.
6. May the trap shim pass the registers, and not four words alone? **Yes.** The built one notes them in the record of the running program. hd gets seven words, with the stack's bounds and the table of traps.
7. What gives `hd FILE.wasm` and `--target wasm32` files and sockets on the native engine? **Run them on Node.** Otherwise the Rust providers must stay for them.
8. How does a static musl runtime find C functions? **A linked table of name and address.** `dlsym` finds nothing there.
9. Is 300 to 500 KB the target for a program without TLS? **Yes, and TLS adds little to it.** The library is the system's, and the shim is about 11 KB.
10. May the compiler know `std.rt.trap.on_trap` by name, and export it from each native program as `hd.trap`? **Asked; recommended: yes.** The engine must find this one function in every native program. User code cannot name it, and a program for Wasm has neither the function nor the export.

## Problems it solves

| Program | Today | With this |
| --- | --- | --- |
| `hd build` of hello world | the full runtime is 4.57 MB, 2.33 MB of it HTTP, TLS and sockets | only the hd that the program calls is linked |
| reading 50,000 small pieces of a file | each read leaves the program for Rust: 27.0 ms | the program calls `read`: 12.3 ms |
| a change to how a file is opened | the rule is in Rust for native and in JavaScript for Node | native's half is hd, tested with `tests:` blocks |
| allocating a 64 KiB segment | a host request to Rust, which calls `mmap` | hd calls `mmap` |

Sizes are stripped Linux x86-64 `hd-runtime-min` and `hd-runtime-min-offline` at `dd30032a`. Times are from `lane/hd-fs-sys`, release, Linux x86-64.

## How it works

**The C call.** The declaration names a symbol and a signature of `bool`, integers and floats. An address is a `usize`.
Structures, strings and references cannot cross: std writes a structure's bytes itself and passes their address.
`low` keeps the call as one instruction. QBE gives it the C convention of the target, with `...` after `fixed` parameters.

```text
hd call  ->  low: call_c "munmap"  ->  QBE: call %address(l, l)  ->  C
                                        %address: a slot filled once at load
```

Each name is resolved once per module, when the program loads. A name that the system lacks stops the program only if it is called. On Wasm a call stops the instance, and std asks first.

**Who may call.** `std.rt` modules are invisible outside std ([`module.rt.std-only`](../../spec/lang/10-modules.md#r-module.rt.std-only)). `@extern` is an unknown name there too. The user's own C stays behind [C providers](../compiler/native-ffi.md).

**Where a grant is checked.** A user calls a capability trait such as `FsRead`. The std provider behind it asks once:

```text
host_scope("FsRead") says: nothing limits it     std calls C
                           a list of entries     std walks the path, checks it against them, calls C
                           the host must do it   the Rust provider: journal, replay, test directory
```

The [path walk](#phases) checks the grant and opens the file in one walk, so no link can change between the two.
User code cannot call `host_scope`, and std gives the entries to no one.

**TLS.** The shim puts TLS on a connected, non-blocking socket. hd owns the socket, the timeouts and the waiting.

```c
typedef struct hd_tls hd_tls;
hd_tls *hd_tls_connect(intptr_t socket, const uint8_t *host, size_t host_len,
        const uint8_t *alpn, size_t alpn_len, const uint8_t *ca, size_t ca_len);
        /* then a client's certificate and key, each with its length */
hd_tls *hd_tls_accept(intptr_t socket, const uint8_t *cert, size_t cert_len,
        const uint8_t *key, size_t key_len);
int64_t hd_tls_read(hd_tls *, uint8_t *to, size_t len);
int64_t hd_tls_write(hd_tls *, const uint8_t *from, size_t len);  /* len 0: the handshake alone */
void hd_tls_close(hd_tls *);
```

A result above 0 is bytes, and 0 is the end. Below 0 there is a code: wait to read, wait to write, or one fault with a name, such as an expired certificate.

**Traps.** The handler in C notes the kind of fault, the address, the instruction, the stack pointer and the registers. It then makes the thread go on at the way out of the program. **No hd runs inside a signal handler.** After that the engine calls one hd function, on a small stack of its own:

```text
# lib/std/rt/trap.hd; the link exports it as `hd.trap`
pub fn on_trap(
    kind: u32,
    address: usize,
    low: usize,
    high: usize,
    offset: u32,
    rows: usize,
    count: usize,
) -> u32:
    panic("the body is hd")
```

It gives the number of the trap. An instruction that stops has a row in the program's table, found by binary search. A fault of memory within `low` to `high`, the stack and its guard, is a full stack; any other is out of bounds.

**The stack switch.** `hd_ctx_switch(from, to)` stays assembly: about 35 lines on arm64, 45 on x86-64 and 60 on Windows. A standalone program suspends by stackless coroutines and has none.

## Cost

| Part | Removed (Rust code lines) | Added |
| --- | ---: | --- |
| C call (built on a lane) | 172 lines net in `crates/`, tests included | 327 lines `rt/sys.hd`, one decorator, one `low` instruction |
| Files | 2,814 | 1,096 lines and the path walk (879 with tests) built, Windows to come |
| Processes, sockets, event loop | 4,532 | about 3,500 lines of hd (estimate) |
| HTTP client and server | 2,609, with `ureq`, `hyper` and `tokio` | 720 lines of hd built, about 1,100 to come (estimate); about 2,050 of C built for three systems, where the brief had 150 to 250 |
| Traps, stacks and OS layer of the engine | 608 lines net, of 3,565 in all | 205 lines of C, `on_trap`, 235 bytes in each native program |
| One C call | a host request: 33 ns | 3 ns (a wait that returns at once) |
| Program start | | address lookup, about 5 µs in all |
| Wasm output and web compiler | | none: programs for Wasm do not change; the web compiler gains only the signature check |

Removing HTTP and TLS alone leaves 2.24 MB. Under 500 KB also needs Rust's standard library, its backtrace reader and the module loader to go. That is after phase C4, and no one has measured it.

## Appendix A. Stress test

### Calls of C

| Case | What happens | What the design does |
| --- | --- | --- |
| `open(path, flags, mode)` on Apple silicon | [arguments after `...` go on the stack](https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms); called as a plain function, `mode` is garbage | `fixed=2`, which QBE writes as `...` |
| `printf` with an `f32` | C promotes it to `double`, a fixed signature does not | an `f32` after `fixed` is refused |
| a structure by value on Win64 | passed by address if it is not 1, 2, 4 or 8 bytes; SysV splits it over registers | not expressible |
| a narrow result such as `u16` | C leaves the upper bits undefined | the result is cut to its bits |
| `errno` after another C call | any call may change it, and the clock and allocator are calls now | std reads it in the next statement: `last_error()` after the call, nothing between |
| `errno` across a suspension | the task may resume on another thread, whose `errno` it is not | no `!` function between the call and `last_error()`; a review rule, not a checked one |
| C on a small stack | C has no stack check and would run over the guard page | the caller touches the stack 64 KiB below its frame first |
| `getaddrinfo` | blocks for seconds, and NSS modules can use more than 64 KiB | runs on a worker thread with a system stack |
| glibc and `futex` | glibc exports no such function: a probe gives address 0 | std calls `syscall` with the number |
| a static musl runtime | `dlsym` gave 0 for `mmap`, `open`, `syscall` and `getaddrinfo`, and `dlopen` of `libssl` failed | main's offline runtime is such a binary, so the linker fills a list of names and addresses there (question 8) |
| a JIT page on Apple silicon | `pthread_jit_write_protect_np(0)` stops the calling thread from running any `MAP_JIT` page, so hd code of the JIT cannot make this call and go on | the switch stays in the engine; a standalone program has no such page |
| a signal in the middle of `read` | `EINTR` | std calls again, except for `close`, whose descriptor is gone on Linux |
| `SIGPIPE` on a closed socket | kills the process | Rust's start code ignores it today. hd's start must, or use `MSG_NOSIGNAL` |

### Signals

- **hd in a handler** could not allocate, lock, count a reference or suspend, and the compiler would have to prove it. So the handler is C alone, and hd runs after it.
- **The program stopped anywhere**, in its allocator too. So `on_trap` still allocates nothing, calls no host and reads no binding that changes.
- **The stack may be the fault.** The handler has an alternate stack, and `on_trap` has 16 KiB of its own.
- **A fault outside hd code** belongs to another handler. The shim passes it on if the stack pointer is not on a running program's stack.
- **Division by zero and overflow** raise the same `SIGFPE` on x86-64. hd tests each divisor itself, so only C can raise it.
- **Windows** has no signal stack. The vectored handler runs on the faulting stack, in the guard room that the engine reserves.
- **Modules on a linear memory** come from no hd compiler. A small decoder in Rust stays for them.

### TLS

| Case | What happens | What the design does |
| --- | --- | --- |
| `SSL_read` wants to write (TLS 1.2 renegotiation, 1.3 key update) | a task that waits to read hangs | a code for each direction |
| OpenSSL after "want write" | the same call [must be repeated with the same bytes](https://docs.openssl.org/3.2/man3/SSL_get_error/) | the caller asks again with the same bytes, which may have moved |
| a handshake that never ends | `connect` in one call would block the thread and the other tasks | `connect` sends nothing; a write of no bytes steps the handshake, and hd's timer ends it |
| an expired or wrong certificate | a null pointer cannot say why, but std reports the reason | the first read or write gives its code |
| no ALPN match | the client must see what was chosen | the handshake gives the place of the chosen protocol |
| a client certificate and extra roots | std has both: `tls(roots=…, identity=…)` | both are arguments |
| the peer closes TCP without `close_notify` | a truncated body looks complete | its own code, not 0. HTTP accepts it only where a length proves the body whole |
| macOS | Secure Transport [cannot use TLS 1.3](https://support.apple.com/guide/security/sec100a75d12), and [curl removed it in 8.15](https://github.com/curl/curl/blob/master/docs/DEPRECATE.md). Network.framework owns its connection and takes no socket | accepted by the owner: TLS 1.2 there. Today's rustls has 1.3, so this is a loss that the release notes must name |
| Windows 10 | Schannel has TLS 1.3 [only from Windows 11](https://learn.microsoft.com/en-us/windows/win32/secauthn/protocols-in-tls-ssl--schannel-ssp-) | TLS 1.2 there, likewise |
| Linux with no `libssl`, as in many small containers | no HTTPS, where Rust brought its own | its own code, whose text says what to install |
| a static musl binary | it cannot open `libssl` | only programs without the network are static; the others are linked to glibc |
| a machine with no certificates of its own | no server is trusted, where Mozilla's roots were built in | the refusal says so; `tls(roots=…)` adds some |

What a library inside the runtime would cost, linked with client, server and certificates, `-Os`, sections collected, Linux x86-64. The owner chose against it:

| Library | Size | TLS 1.3 |
| --- | ---: | --- |
| Mbed TLS 3.6.2, default build | 518 KB | yes |
| rustls, `ring` and webpki, inside today's runtime | about 790 KB of code | yes |
| OpenSSL 3.0.13, static | 5.0 MB above an empty static program | yes |

A later change of library on one system is a change of one file behind the same functions.

### Sandbox paths

The path walk runs against a model of a file system, and the tests change the tree between its steps.

| Case | What the walk does |
| --- | --- |
| `data/link/x`, where `link` goes to `/etc` | the target is checked against the grant before it is opened |
| `link` is replaced after the check | the walk holds the directory it checked and opens the name in it without following links |
| `a/../b`, where `a` is a link | `..` goes to the parent that the walk holds, as the kernel does, and not to the text's |
| a loop of links | stops after 40, as Linux does |
| `COM¹`, `NUL.txt`, `C:x`, `file:stream`, `name. ` on Windows | refused. `cap-std` missed the first: [CVE-2024-51756](https://nvd.nist.gov/vuln/detail/CVE-2024-51756) |
| a zero byte in a path | refused; C would cut the name there, after the check |
| a name that is not UTF-8 | refused, as an hd `string` cannot hold it. Rust's provider follows such a link today |

### Capability enforcement

- **hd code.** It cannot name `std.rt.sys`, forge an address, or declare `@extern`. Conformance cases hold this: `lang/modules/runtime-modules/extern-user.hd` and `std-only-use*.hd`.
- **The grants themselves** become data of the program. They must live where no safe hd code can write, and std must copy none of them into a value that it gives to users.
- **A bug in the compiler or in std's `unsafe` parts** is then a way around a grant. Today a Rust boundary is behind it, though C providers run in the same process as well.
- **Child processes** hold no grants of hd in either design. `Process` is as strong as the user.
- **Not a sandbox for hostile machine code.** Whoever needs that runs the program as Wasm on Node or under the system's own sandbox. This is question 3.
- **Journals.** Durable runs, the REPL's replay, `--trace` and test directories record calls at the host boundary. A direct C call passes them by. So `host_scope` leaves all of them to the host. Once no Rust provider is left, hd records at the trait, where the arguments still have types.

## Appendix B. Prior art

**Go, `runtime/sys_darwin.go`.** The runtime calls `libSystem` itself, by a trampoline for each function, and only the runtime may ([source](https://github.com/golang/go/blob/master/src/runtime/sys_darwin.go)).

```go
//go:nosplit
func mmap(addr unsafe.Pointer, n uintptr, prot, flags, fd int32, off uint32) (unsafe.Pointer, int) {
	args := struct { /* … */ }{addr, n, prot, flags, fd, off, nil, 0}
	libcCall(unsafe.Pointer(abi.FuncPCABI0(mmap_trampoline)), unsafe.Pointer(&args))
	return args.ret1, args.ret2
}
```

hd takes the rule that only the runtime may call. It needs no trampolines: QBE knows the C convention. Go calls the kernel directly on Linux; hd calls libc on every system, so one mechanism serves all.

**Go, `sigtramp` and `sigtrampgo`.** The assembly changes convention and nothing else. The decision is Go code that may not split its stack or write with a barrier ([assembly](https://github.com/golang/go/blob/master/src/runtime/sys_linux_amd64.s), [Go](https://github.com/golang/go/blob/master/src/runtime/signal_unix.go)).

```go
//go:nosplit
//go:nowritebarrierrec
func sigtrampgo(sig uint32, info *siginfo, ctx unsafe.Pointer) {
	if sigfwdgo(sig, info, ctx) {
		return
	}
	c := &sigctxt{info, ctx}
	// …
```

hd takes the split, and goes one step further. For a fault Go's handler makes the thread go on in `sigpanic`, outside the handler. hd does so for every trap, and needs no check like `nowritebarrierrec`, which Go's compiler follows through all callees.

**Zig, `std.c` and `std.posix`.** Any code may declare C functions. `std.posix` turns `errno` into an error set beside the call ([source](https://github.com/ziglang/zig/blob/0.14.1/lib/std/posix.zig)).

```zig
pub extern "c" fn open(path: [*:0]const u8, oflag: O, ...) c_int;

const rc = mmap_sym(ptr, length, prot, @bitCast(flags), fd, @bitCast(offset));
if (rc != std.c.MAP_FAILED) return /* the slice */;
switch (@as(E, @enumFromInt(system._errno().*))) {
    .NOMEM => return error.OutOfMemory,
    // …
}
```

hd takes the shape of a thin table of functions with error mapping above it. It rejects the open door: in hd this would be a way around every grant.

**Odin.** A `foreign` block names a library and its functions ([source](https://github.com/odin-lang/Odin/blob/master/core/sys/windows/kernel32.odin)).

```odin
foreign import kernel32 "system:Kernel32.lib"

@(default_calling_convention="system")
foreign kernel32 {
	GetLastError :: proc() -> DWORD ---
}
```

hd names no library: std uses libc and `kernel32` alone, and the TLS and trap shims are in the runtime.

**LuaJIT.** C declarations are parsed at run time and called from compiled traces with no wrapper ([tutorial](https://luajit.org/ext_ffi_tutorial.html)).

```lua
ffi.cdef[[
int poll(struct pollfd *fds, unsigned long nfds, int timeout);
]]
ffi.C.poll(nil, 0, s*1000)
```

It shows that a JIT can call C at the cost of a C call. Its manual also warns that the FFI is unsafe for untrusted code, which is why hd keeps it in std.

**Go, `os.Root`.** It opens one directory at a time and handles links itself ([source](https://github.com/golang/go/blob/master/src/os/root_openat.go)).

```go
if parts[i] == ".." {
	// Resolve one or more parent ("..") path components.
	// … remove them from the path and start over from the beginning.
	restarts++
```

hd's walk is the same idea. It keeps the handles above it, so a `..` is a step back and not a restart, and it checks a grant at each step, where Go has one root.

**rustls-ffi.** TLS as a machine over buffers, with the socket left to the caller ([header](https://github.com/rustls/rustls-ffi/blob/main/librustls/src/rustls.h)).

```c
rustls_io_result rustls_connection_read_tls(struct rustls_connection *conn,
                                            rustls_read_callback callback,
                                            void *userdata, size_t *out_n);
rustls_result rustls_connection_process_new_packets(struct rustls_connection *conn);
bool rustls_connection_wants_write(const struct rustls_connection *conn);
```

A shim over buffers would follow this model (question 5). The built one leaves the socket's bytes to the system's library, so C never calls hd either way.

## Appendix C. Alternatives

- **Keep the Rust providers.** No new compiler names. Every native program carries 2.3 MB of network code, and each rule is written in Rust and JavaScript, not in hd.
- **Let users write `@extern("c")`.** Any package could then pass every grant. C providers already serve users, and they are declared in `hd.toml`.
- **System calls by number, with no libc.** Linux alone promises stable numbers. macOS and Windows would need the C call anyway.
- **A list of intrinsics, one for each OS function.** About 150 names that the compiler must know, against one decorator.
- **WASI as the interface.** It has no `mmap`, no futex on a word and no process start, and would put a second layer under std.
- **Seven TLS functions over buffers.** hd would move each record itself. That fits Schannel, but adds a copy on Linux and two calls for each step, and gives nothing that the five lack.
- **One TLS library inside the runtime.** The same behavior on every system and TLS 1.3 on all, for 0.5 MB or more, and hd would ship each security fix itself. The owner chose the system's.
- **Write TLS in hd.** Rejected by the owner: constant time and audits are not ours to take on.
- **All traps as explicit checks.** No signal is needed, but each memory access pays for the check that the guard page does for nothing.

## Appendix D. Today in hd

Counted at main `dd30032a`, total lines and then lines without blanks and `//` comments, tests not included.

| Directory | Files | Lines | Code | What it does |
| --- | ---: | ---: | ---: | --- |
| `hd_host/src/fs` | 8 | 3,475 | 2,814 | files, grants by path (`sandbox.rs`, with `cap-std`), durable writes |
| `hd_host/src/process` | 8 | 2,976 | 2,482 | start, pipes, lookup in `PATH` |
| `hd_host/src/net` | 5 | 1,405 | 1,146 | TCP, UDP, names |
| `hd_host/src/runtime` | 5 | 1,245 | 904 | the event loop |
| `hd_host/src/http` | 6 | 1,597 | 1,332 | client: `ureq` 3 and `rustls` 0.23 with `ring` |
| `hd_host/src/server` | 2 | 1,341 | 1,277 | server: `hyper` 1 on a `tokio` thread |
| `hd_host/src/sys`, console, time, network | 9 | 728 | 594 | terminal, clock, grants of hosts |
| `hd_host/src/native` | 5 | 2,613 | 1,926 | C providers of packages; stays |
| `hd_engine/src/os` | 4 | 1,950 | 1,571 | memory, signals, exceptions |
| `hd_engine/src/arch`, `switch.rs`, `trap.rs` | 5 | 1,063 | 809 | registers, stack switch, trap codes |

The brief of #3384 had lower counts for the first rows and named `reqwest`. The client is `ureq`.

What fills the 4.57 MB runtime (symbols of an unstripped build, 3.42 MB of code): `hd_host` 853 KB, `rustls`, `ring` and `webpki` about 790 KB, `core`, `alloc` and `std` 770 KB, `tokio` 264 KB, `ureq`, `hyper` and `http` 239 KB. Without the network, 2.24 MB stay.

**`lane/native-std-sys`** (`39a17af3`) already has phase B, on the 64-bit memory lane that waits for its own answer. I read it and did not run it.

- `@extern("c")`, `"symbol"` and `fixed=N`, with the rules `module.rt.extern.*` in the spec and their conformance cases.
- `lib/std/rt/sys.hd`: platform, last error, `mmap`, `VirtualAlloc2`, futex, `__ulock_wait`, `WaitOnAddress`, clocks.
- The host requests for memory and the `OsAlloc` and `OsFree` instructions are deleted.
- C's functions are the first imports of the module, under `hd:c`. The engine fills their addresses by `dlsym` or `GetProcAddress`, and in a static runtime from a linked list of names.
- Panics keep their frames beside a C call, by a section `hd.c.functions`.
- Measured there: hello world 6.92 to 7.01 ms, 300,000 strings 18.16 to 17.92 ms. Linux x86-64 only.

**`lane/hd-fs-sys`** (`35066e21`) has most of phase C1: `lib/std/rt/file.hd`, the providers for `FsRead` and `FsWrite` in front of the Rust ones, `host_scope`, trees and temporary directories. A limited grant is checked by the path walk. Its author compared 33 operations on 85 paths with the Rust host, and hd allowed nothing that Rust refused. Rust keeps special files, Windows, and what is recorded or replayed. `Process` has an adapter only to hand over files that hd opened; it still starts processes in Rust.

The times without a limit are those of `e84f5af9`:

| Release, Linux x86-64, ms | Rust | hd |
| --- | ---: | ---: |
| write, read 2,000 small files | 16.9, 7.5 | 14.0, 5.1 |
| stat, list them | 4.2, 28.4 | 1.8, 14.9 |
| write 64 MB, read it 5 times | 100, 293 | 53, 114 |
| 50,000 small reads, writes | 27.0, 31.0 | 12.3, 13.6 |

**`lane/hd-proc-net-reactor`** (`69c78647`) has sockets, limited grants of `Net`, sleeping and child processes in hd for native programs.

**`lane/hd-http-native-tls`** (`bb6a9ffa`) has the five TLS functions of phase C3, over OpenSSL 1.1.1 to 4, Schannel and Secure Transport. Its author's 12 tests against rustls pass on Linux x86-64. On Windows 11 of 12 pass, under Wine only. The macOS part was never built with Apple's SDK or run. Nothing uses them yet.

**`lane/hd-trap-shim`** (`897e1928`) has phase C4. One C file of 205 lines takes the place of three handlers in Rust, and one stack switch that of five assembly routines. `os`, `arch`, `switch` and `trap` have 2,957 lines of Rust left, as mapping, futexes and the unwinder must work without hd code. A trap takes 9.8 µs, as before. Its author ran the engine's tests on Linux x86-64, on arm64 under QEMU and on Windows under Wine. macOS was compiled only.

**`lane/std-sandbox-http1`** has the path walk, `lib/std/fs_sandbox_internal.hd`, as plain hd that main's compiler builds. 13 test cases pass in the three profiles. It also has `lib/std/http1_internal.hd`, the HTTP/1.1 parser and encoder: 720 lines and 13 test cases, each message read whole, byte by byte and cut at every place. It takes 0.46 µs for a request of 5 lines (optimized Wasm, Node 26, Linux x86-64). The path walk is in use on `lane/hd-fs-sys`; nothing uses the parser yet.

## Appendix E. Details

**Compiler**

- Position: names and signatures are checked in `resolve`; `low` has one call instruction; `qbe` writes the C convention; `wasm` writes a stop.
- Invariant: a C call is an effect that no pass moves, joins or removes. It reads and writes any memory.
- Complexity: one table of names for each module, linear in the declarations used.
- Cache: the symbol, signature and `fixed` are part of the declaration's hash. Addresses are never cached.
- Diagnostics: `unknown-name` outside `std.rt`, `invalid-intrinsic` for a wrong signature or argument.
- Rollback: the host functions stay until each provider's replacement is verified, and go in the same commit.

**Runtime and host**

- Parity: the trait's conformance cases run on Node and native alike, and so decide whether a replacement is right.
- Suspension: a call that may block is made on a socket or pipe that does not block, or on a worker thread. A cancelled task leaves its event loop entry before its buffer goes.
- Failure: each handle closes in a `Drop`. `close` is called once, and its error is reported only by an explicit close.
- Platforms: Linux, macOS and Windows on x86-64 and arm64. Each phase names those it ran on.

### Phases

Each Rust provider is deleted in the commit that replaces it. Each step is one to a few hours.

| Phase | Lane | Work | Done when |
| --- | --- | --- | --- |
| A | `lane/minimal-os-design` | this document | done: the questions are answered |
| B | `lane/native-std-sys` | C calls, memory, waits, clocks | built, static musl too; then arm64, macOS, Windows |
| C1 | `lane/hd-fs-sys` | limited grants and trees are built; then special files, records and replay, Windows | `cap-std` and `hd_host/src/fs` are gone, and the three link-race tests pass |
| C2 | `lane/hd-proc-net-reactor` | `epoll`, `kqueue`, IOCP; sockets; names; processes | `process`, `net` and `runtime` are gone |
| C3 | `lane/hd-http-native-tls` | HTTP/1.1 in hd, the TLS shim (both built, not joined) | `ureq`, `hyper` and `tokio` are gone; smuggling and split-input cases pass |
| C4 | `lane/hd-trap-shim` | the trap shim, `on_trap`, `hd.trap` | built; then question 10, and every trap case on a real arm64, macOS and Windows |

C1 and C2 need B. C3 needs C2, but its parser needs nothing and is on `lane/std-sandbox-http1`.
