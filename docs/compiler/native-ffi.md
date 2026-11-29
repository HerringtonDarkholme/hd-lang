# Native FFI: C Providers For Host Traits

A package's `@host` trait may be provided by a C library as well as by a
JavaScript file. This is the built design (#2388). The rules are in
[Package Host Traits](../../spec/lang/10-modules.md#package-host-traits),
the [C value table](../../spec/lang/10-modules.md#c-value-table) and
[C Providers](../../spec/cli/command-line.md#c-providers); the specification
is the source of truth. Package host traits in general are
[package-host-capabilities.md](package-host-capabilities.md). The proposal,
its stress test, prior art and the terminal package it was drafted for are
in git history at 0238d30bf, `docs/future-work/FFI.md`.

## Contents

- [Declaring](#declaring)
- [The C Side](#the-c-side)
- [Wasm](#wasm)
- [Binding On Wasmtime](#binding-on-wasmtime)
- [Completions](#completions)
- [Engines](#engines)
- [Cost](#cost)
- [The C Header](#the-c-header)

## Declaring

The manifest decides the provider kind; the trait source is an ordinary
`@host` trait. One entry may name both kinds:

```toml
[host]
"reader.ReaderHost" = { c = "hd_reader", js = "providers/reader.mjs" }
```

When `[host]` names `c`, `hd check` holds the trait's methods to this
table; anything else is `boundary-not-safe`.

| hd type | C type | Wasm import type |
| --- | --- | --- |
| `bool`, integers, `f32`, `f64` | the C type of the same width (`usize` is `size_t`) | `i32`, `i64`, `f32`, `f64` |
| `&T`, `&mut T`, T a number type | `const T *`, `T *` | `i32`, the address |
| `&List[T]`, `&mut List[T]`, T a number type | `const T *`, `T *`, then a `size_t` length | `i32`, `i32` |
| `string` | `const uint8_t *` to its UTF-8 bytes, then a `size_t` length, no NUL | `i32`, `i32` |
| a returned host handle | `void *`, the library's handle object | `i32`, a registry handle |
| `!` result: a number, `List[u8]`, or `Result[` one of them `, i32]` | completed through the token | the `.finish` result |

A pointer lives for the call, as any local loan
([pointer loans](ownership.md#pointer-loans-model-a)). A `!` method takes
scalars, because the instance runs on while C works. A C-bound trait
declares no supertraits: its table holds its own methods in source order.

A returned handle's trait is C-bound too. Its table comes from a second
entry, `NAME_HANDLETRAIT`, of the same library, with the same version and
hash checks, and its `destroy(self)` runs at the handle's last release
([`module.host.package.c-handles`](../../spec/lang/10-modules.md#r-module.host.package.c-handles)).

These conflicts are errors at check time:
- two `[host]` traits sharing `NAME_TRAIT` in one library;
- a handle trait from two libraries;
- a handle trait taking another trait's entry symbol.

A conflict between modules checked apart refuses the run at startup.

## The C Side

`hd build` in the declaring package writes `native/include/<package>.h`
from the trait. It writes the same bytes every time. Its table holds
`abi_version`, the 16-byte `contract_hash`, `create`, `destroy`, then the
methods in source order, each `!` method followed by its abort slot. A
changed trait changes the contract hash, so a stale library is refused at
startup.

The token carries the host's completion table, so `hd_complete_*` are
inline functions of the header, and a library links against nothing in
`hd`.

## Wasm

A C-bound trait's methods are package host imports under the same
contract, and a `!` method is the `.start` and `.finish` pair. Each
argument is an import parameter, with no exchange buffer, and a pointer
argument passes its address and length. A plain package method encodes
every argument in the buffer instead. The module records each C-bound
trait's slots and hash in an `hd.c` section beside the contract, which
JavaScript hosts do not read.

A reference to a number, or to a list of numbers, must lie in the guest
heap at a multiple of its number type's size. Otherwise the call fails
with `host-contract`, "misaligned C pointer argument"
([`module.host.package.c-aligned`](../../spec/lang/10-modules.md#r-module.host.package.c-aligned)).

## Binding On Wasmtime

Before the guest starts, the host:
1. opens each package library from `native/<triple>/`;
2. looks up its entry symbol;
3. checks the version and the hash;
4. calls `create` for each reachable trait.

Any miss refuses the run, naming the package, the triple and the trait.

Per call, the binder adds the memory's base to each pointer and calls the
slot with `self`, with no codec. Each distinct C signature gets one
Cranelift trampoline, compiled once per process, after Deno's FFI
turbocall (`native/c_trampoline.rs`). It takes the slot's address as its
first argument, so one trampoline serves every slot of its signature.
Trampolines are planned in preflight, so a host Cranelift cannot target
refuses the run before any `create`. There is no limit on arguments.
The base cannot move mid-call: a shared memory's never does, and only
the calling instance grows its own.

- **`hd test`:** a Wasmtime test run binds the C providers of the programs
  its tests run by name. A Node run, and a test case's own module, bind
  none.
- **Workers:** a worker instance gets no root consent, so it binds no
  package provider, C or Rust.

## Completions

A `!` slot gets `(self, token, args…)` and returns at once. Its call waits
in the instance's reactor, as a native provider's pending call does, and
`.finish` takes the completion. `hd_complete_*` may run on any thread and
wakes the reactor.

- **Accepted or refused:** a completion returns true when hd accepted the
  value. It returns false when the call was already aborting or completed,
  and then the library keeps the value
  ([`cli.host.c.complete`](../../spec/cli/command-line.md#r-cli.host.c.complete)).
- **Abort:** a cancel before the guest takes the result runs the abort slot
  at most once, even after C completed. Its `completed` flag says the
  result was discarded
  ([`cli.host.c.abort`](../../spec/cli/command-line.md#r-cli.host.c.abort)).
- **Token use:** a library completes a token at most once, and uses it only
  until that completion or its abort slot returns
  ([`cli.host.c.token`](../../spec/cli/command-line.md#r-cli.host.c.token)).
- **Bytes:** bytes are copied at once, then into a new `List[u8]` on the
  instance's thread.

A token is shared by two references: the library's (the token pointer)
and the host's (the call's abort hook). Its states:

| State | Library holds | Left by |
| --- | --- | --- |
| issued | yes | the library's completion, accepted (to completed); a cancel (to aborting) |
| completed | no | the guest's `.finish` (to taken); a cancel (to aborting, `completed` true) |
| aborting | until its completion or the abort slot returns | the abort slot's return (to dead) |
| taken, dead | no | none: the token is freed |

Each call is decided once, under the pending call's lock. Exactly one of
these happens:
- the guest takes an accepted completion;
- the abort slot sees `completed` true;
- the completion returns false, and the library keeps its value.

A completion releases the library's reference as its last step; the abort
slot's return releases it when no completion did. The model is Tokio's
task state (`tokio/src/runtime/task/state.rs`): a reference per party,
the last release frees, and one transition tells a racing party the
outcome. hd keeps the lifecycle under the pending call's mutex, where
Tokio uses one compare-and-swap word.

| Part | As built |
| --- | --- |
| memory per call | four fixed-size heap blocks whatever the arguments: the token, the slot it shares with the pending call, the abort hook, and the reactor's boxed call; plus the reactor's one map entry |
| a completion of the wrong kind | accepted, so it returns true; it fails the call at `.finish` with `host-contract` |
| completion widths | a narrow integer is cut to its width as C converts it; an `f32` is rounded from the `double` |
| instance close | cancels every pending call; the reactor drops before the providers and handles, so each abort slot runs before `destroy` |
| library lifetime | never unloaded before the process exits: a library thread may still run its code after `destroy`, as one its abort slot woke (#2482) |

## Engines

Wasmtime binds `c`; Node and the web load `js`, with pointers as
typed-array views
([`module.host.package.c-js-views`](../../spec/lang/10-modules.md#r-module.host.package.c-js-views)).
With no `--engine`, `hd` picks Wasmtime when every required trait has
`c`, else Node. A `c`-only trait is refused on Node and the web at
startup, with `native-provider-missing`.

## Cost

- **Per call:** one Wasmtime host call, one addition per pointer, and one
  indirect call. A `!` call adds a reactor wake and two copies of bytes.
- **Per run:** one `dlopen` and one entry lookup per package library, a
  `create` per reachable trait, and a trampoline per distinct signature.
- Nothing grows with heap, program size or stored state.

## The C Header

A table and its entry symbol, for a trait with two plain methods and one
`!` method:

```c
typedef struct hd_ReaderHost {
    uint32_t abi_version;                         /* HD_HOST_ABI_VERSION */
    uint8_t contract_hash[16];                    /* this trait's signatures */
    void *(*create)(void);                        /* at instance start */
    void (*destroy)(void *self);                  /* at instance close, trap or not */
    int32_t (*open)(void *self);
    int32_t (*close)(void *self);
    void (*read)(void *self, hd_token token);     /* returns at once */
    void (*read_abort)(void *self, hd_token token,
                       bool completed);       /* true: a completed result was discarded */
} hd_ReaderHost;

const hd_ReaderHost *hd_reader_ReaderHost(void);  /* the one entry symbol */
```

`hd_complete_i32`, `hd_complete_i64`, `hd_complete_f64`,
`hd_complete_bytes(t, ptr, len)` and `hd_complete_error(t, errno)` are
inline functions that call through the token's table. Each returns
whether the host accepted the value. The fixture
`spec/conformance/cli/host-c-header/expected.h` shows one whole header.

| Part | As built |
| --- | --- |
| token | `typedef struct hd_call *hd_token`, whose first field points to the host's `hd_completions` table |
| a `!` method's slot | the token comes second, after `self` and before the arguments, as in the abort slot |
| a list or string argument | the pointer, then `size_t NAME_len` |
| contract hash | `#define HD_CONTRACT_HASH_LIBRARY_TRAIT { ... }`, for the table's initializer |
| shared part | guarded by `HD_HOST_ABI_VERSION`, so two packages' headers can be included together |
| names | a C keyword or a table field name takes a trailing `_`; non-ASCII names are written as universal character names |
