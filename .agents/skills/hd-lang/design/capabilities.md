# Capabilities: What A Program May Reach

The row of `main` says which host capabilities a program uses
([effects](effects.md#the-host-capabilities)). `hd.toml` says which it may
have. This page covers grants, scopes, flags, refusals, untrusted code and
plugins.

## When

| You want to | Write |
| --- | --- |
| let it read one folder only | `FsRead = ["data/"]` |
| forbid a capability, or allow some variables | `Process = false`, `Env = ["APP_*"]` |
| give tests or tasks more than the program has | `[dev-capabilities]` |
| change a grant for one run | `hd run --cap Http=localhost:8080` |
| call a JavaScript or C library | a `@host` trait with a provider ([host traits](#host-traits-call-javascript-or-c)) |

A single file outside a package needs no table.

## `[capabilities]`

Every host capability in `main`'s row must be listed:

```text
error: src/main.hd:5:24: missing-capability: `main` requires `FsRead` in `$ Console + FsRead`, but `[capabilities]` in hd.toml does not list it
```

`hd check --fix` adds the line with `true`; narrow it. The names are the host capabilities of [effects](effects.md#the-host-capabilities);
any other name is an error.

A value is `true` (no limit), `false` ([refusal](#refusal)), or a list.

## Scopes

A list grants only what its entries cover. It is an error on a capability
with no scope entries: `Console`, `ConsoleInput`, `Clock`, `Random`,
`Args`, `Signals` and `Workers` take only `true` or `false`.

| Key | An entry names |
| --- | --- |
| `FsRead`, `FsWrite` | a file, or a directory with everything under it |
| `Http` | a host, with an optional `:port`; `*.example.com` matches subdomains |
| `Net` | `host:port`, or a host for every port |
| `Env` | a variable, or a prefix ending in `*` |
| `Process` | a program name, as written in the call |
| `Sys` | a method of `Sys`: `os`, `arch`, `hostname`, `cpu_count` |

- Table paths are relative to the package folder, flag paths to the
  working directory.
- `..` and symbolic links are resolved first, so no path escapes a granted
  folder.
- An `FsWrite` entry grants no read.
- `Http` checks each redirect target as a new request.

A call outside the list returns an error and the program goes on.
`FsRead` and `FsWrite` return `.Err(FsError.NotGranted(path))`. `Http`,
`Net`, `Process` and `Sys` return their own error type's `NotGranted`. A
refusal by the grant is never `PermissionDenied`, which is the operating
system's. `Env` returns `.None` from `env(name)`, and `hd` prints one line
to standard error per name: `hd: env PATH is set but not granted; run with
--cap Env=PATH`.

### Example

<!-- file: scoped/hd.toml -->
```toml
[package]
name = "scoped"

[capabilities]
Console = true
FsRead = ["data/"]
```

<!-- file: scoped/src/main.hd -->
```hd
use std.fs.{FsRead, read_text}
use std.path.Path

fn show!(path: string) -> void $ Console + FsRead:
    match read_text!(Path(path)):
        .Ok(text) => println("$path: ${text.trim()}")
        .Err(.NotGranted(_)) => println("$path: not granted")
        .Err(_) => println("$path: unreadable")

pub fn main!() -> void $ Console + FsRead:
    show!("data/a.txt")
    show!("secrets/key.txt")
    show!("data/../secrets/key.txt")
```

With `data/a.txt` present, `hd run` prints:

```text
data/a.txt: hello
secrets/key.txt: not granted
data/../secrets/key.txt: not granted
```

## `--cap`

`--cap NAME=VALUE` sets one grant for one run: `true`, `false`, or entries
separated by commas. `hd FILE`, `hd run` and `hd test` accept it any number
of times, before `--`.

```sh
hd run --cap FsRead=out/                    # out/ alone
hd run --cap Env=HOME --cap Env=PATH        # flags add
```

A flag never replaces the manifest line that `main` needs. `hd` never asks
at run time: a call outside its grant fails at once.

## Precedence

The first rule that applies decides:

| Rule | When | Grant |
| --- | --- | --- |
| deny | the table or any `--cap` flag says `false` | refusal at start |
| flags | a `--cap` flag names it | the flags' entries, replacing the table's |
| table | the table names it | the table's value |
| default | nothing names it | no limit |

So `--cap Process=true` cannot undo `Process = false`, and `--cap
FsRead=out/` replaces `["data/"]`.

## Refusal

A capability set to `false` stops the program before its first line runs,
with status 101:

```text
error: denied-capability: the program needs FsRead, which `FsRead = false` in hd.toml denies, so it does not start
```


## `[dev-capabilities]`

Tests and tasks may need more than the shipped program, such as writing
to `out/`. List those under `[dev-capabilities]`, with the same keys.

- Tasks and integration tests get both tables together. `true` in either
  gives no limit, `false` in either denies, and scopes are joined.
- `main` uses `[capabilities]` alone, and a dependency's dev grants never
  count. A capability in neither table is `missing-capability`, and
  `hd check --fix` adds it to `[dev-capabilities]`.
- Unit tests get no host capabilities. They install fakes
  ([testing](testing.md)).

## Running code you did not write

Code an agent or a stranger wrote reaches only what its row names, and
`hd.toml` can grant less. Put it in a package and write `[capabilities]`
with scoped entries. `hd check` reports what it needs but lacks as
`missing-capability`, before it runs. Use `false` for what it must never
touch.

## Host traits: call JavaScript or C

When hd code must call a library written in another language, declare
the interface as a public trait marked `@host`. A *provider* outside hd
implements it: a JavaScript file on Node, a C library on the engine `native`, or
both. hd code uses it like any capability, and tests swap in a fake.
The [Host Traits guide](https://github.com/HerringtonDarkholme/hd-lang/blob/main/website/guide/HOST_TRAITS.md)
walks through a full package.

```text
# hd.toml
[package]
name = "greeter"

[host]
"clock.Ticks" = { c = "hd_ticks", js = "providers/ticks.mjs" }   # or just "providers/ticks.mjs"

[capabilities]
Console = true
"pkg.clock.Ticks" = true          # the grant: without it the program does not start

# src/clock.hd
@host
pub trait Ticks:
    fn tick(&mut self, by: i32) -> i64
    fn later!(&mut self, value: i32) -> i32     # may answer later

# src/main.hd
use pkg.clock.Ticks

fn report() -> string $ Ticks:
    ticks := $.use(Ticks)
    _ := ticks.tick(2)
    "ticks: ${ticks.tick(3)}"

pub fn main() -> void $ Console + Ticks:
    println(report())

tests:
    struct FakeTicks:
        count: i64

    impl Ticks for FakeTicks:
        fn tick(&mut self, by: i32) -> i64:
            self.count += i64(by)
            self.count

        fn later!(&mut self, value: i32) -> i32:
            value

    it("adds up the ticks"):
        $.with(Ticks=box(FakeTicks { count: 10 })):
            assert_equal(report(), "ticks: 15")
```

**A JavaScript provider** default-exports a plain object, one function
per method. Values cross as JavaScript values: a 64-bit integer is a
`BigInt`, a narrower one a `Number`. A `!` method may return a Promise.

```js
// providers/ticks.mjs
let count = 0n;
export default {
    tick(by) { count += BigInt(by); return count; },
    later(value) { return new Promise((resolve) => setTimeout(() => resolve(value * 2), 10)); },
};
```

**A C provider** is a shared library the package ships:

1. `hd build` writes `native/include/<package>.h`: one function table per
   trait (`hd_Ticks`), its entry symbol (`hd_ticks_Ticks`, library name
   then trait name) and its contract hash.
2. Write the library against it. The entry function returns a static
   table with `abi_version = HD_HOST_ABI_VERSION`,
   `contract_hash = HD_CONTRACT_HASH_hd_ticks_Ticks`, `create` (its result
   is every method's `self`), `destroy`, and one slot per method.
3. Build it into `native/<target-triple>/` as `libNAME.dylib`,
   `libNAME.so` or `NAME.dll`:
   `cc -shared -fPIC -Inative/include native/src/ticks.c -o native/aarch64-apple-darwin/libhd_ticks.dylib`
   (`rustc -vV` prints the triple as `host:`).

```c
#include <stdlib.h>
#include "greeter.h"

static void *create(void) { return calloc(1, sizeof(int64_t)); }
static void destroy(void *self) { free(self); }
static int64_t tick(void *self, int32_t by) { int64_t *n = self; *n += by; return *n; }
static void later(void *self, hd_token token, int32_t value) { hd_complete_i32(token, value * 2); }
static void later_abort(void *self, hd_token token, bool completed) {}
static const hd_Ticks TABLE = {
    .abi_version = HD_HOST_ABI_VERSION, .contract_hash = HD_CONTRACT_HASH_hd_ticks_Ticks,
    .create = create, .destroy = destroy, .tick = tick, .later = later, .later_abort = later_abort,
};
const hd_Ticks *hd_ticks_Ticks(void) { return &TABLE; }
```

- **Only C-shaped types cross**: `bool`, integers, floats, `&`/`&mut` to a
  number or a `List` of numbers (pointer, then a `size_t` length),
  `string` (UTF-8 pointer and length, no NUL), and a returned
  `*mut dyn Trait` handle (`void *`). Anything else, a struct included, is
  `boundary-not-safe` at `hd check`: pass fields instead.
- **A `!` method** takes numbers and `bool` and gets a `hd_token`: return
  at once, then complete it once, from any thread, with
  `hd_complete_i32`/`_i64`/`_f64`/`_bytes`/`_error`. Its `_abort` slot
  runs if the call is cancelled.
- **A changed trait needs a rebuilt library.** The host checks the
  contract hash and refuses a stale library, naming the trait.

**Which engine runs it.** `hd run` picks `native` when every host trait
the program needs has a C provider, and Node otherwise. `--engine node`
or `--engine native` forces one, and an engine with no provider for the
trait refuses to start: it never falls back. To embed the module in your
own Rust program instead, `hd build --engine native` also writes
`NAME.host.rs`, one Rust trait per host trait, for the program to
implement and register.

The exact `"temp"` entry for `FsRead` or `FsWrite` grants the host OS temporary
directory, independent of the package or working directory. Use `"./temp"`
for a relative directory literally named `temp`.
