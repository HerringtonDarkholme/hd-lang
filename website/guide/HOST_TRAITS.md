# Host Traits: Calling JavaScript And C From hd

A host trait lets hd code call code written in another language: a
JavaScript library on Node, or a C library on the engine `native`. You declare the
interface in hd, and a *provider* outside hd implements it. hd code calls
it like any other trait, and tests swap in a fake.

This page builds one small package, `greeter`, whose trait has both a
JavaScript provider and a C provider. Every command and output on this
page comes from running it.

## The Package

```text
greeter/
  hd.toml
  src/
    clock.hd              the host trait
    main.hd               the program that uses it
  providers/
    ticks.mjs             the JavaScript provider
  native/
    include/greeter.h     written by `hd build`
    src/ticks.c           the C provider's source
    aarch64-apple-darwin/
      libhd_ticks.dylib   the C provider, built for this machine
```

## 1. Declare The Trait

Mark a public trait `@host`. Its methods are what the provider must
implement:

```text
# src/clock.hd
## Counts the host's ticks; the host owns the counter.
@host
pub trait Ticks:
    fn tick(&mut self, by: i32) -> i64
    fn later!(&mut self, value: i32) -> i32
```

`later!` ends in `!`, so it may wait: the provider can answer it later.

A host trait has no type parameters and no associated types: the host binds
one provider for it, and a generic trait would not say which.

## 2. Map Its Providers And Grant It

The package's `[host]` table names each provider, and `[capabilities]`
grants the trait to the program:

```toml
[package]
name = "greeter"

[host]
"clock.Ticks" = { c = "hd_ticks", js = "providers/ticks.mjs" }

[capabilities]
Console = true
"pkg.clock.Ticks" = true
```

- **The key** is the trait's path inside the package: module `clock`,
  trait `Ticks`.
- **The value** is a provider file (`"providers/ticks.mjs"`), or a table
  with a C library, a JavaScript file, or both. With only one, the package
  runs only on that engine.
- **The grant** is separate. A provider loads only when the application's
  `hd.toml` grants its trait, as `"pkg.MODULE.Trait" = true` for its own
  package, or `"dep.NAME.MODULE.Trait"` for a dependency's. Without it, the
  run stops before any code runs:

  ```text
  error: denied-capability: the program needs pkg.clock.Ticks, which `pkg.clock.Ticks = false` in hd.toml denies, so it does not start
  ```

## 3. Use It From hd

Code that needs the trait lists it in its row and reaches it with
`$.use`, like a standard capability:

```text
# src/main.hd
use pkg.clock.Ticks

## Ticks twice and reports the total.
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

The test installs a fake with `$.with`, so `hd test` needs no provider at
all.

## 4. A JavaScript Provider (Node)

The provider file default-exports a plain object with one function per
method:

```js
// providers/ticks.mjs
let count = 0n;
export default {
    tick(by) {
        count += BigInt(by);
        return count;
    },
    later(value) {
        return new Promise((resolve) => setTimeout(() => resolve(value * 2), 10));
    },
};
```

```text
$ hd run --engine node
ticks: 5
```

- **Values cross as JavaScript values**, not text. A 64-bit integer is a
  `BigInt`, and a narrower one a `Number`, so `tick` returns `count` as a
  `BigInt`.
- **A waiting method** (`later!`) may return a value at once, or a
  Promise. If the call is cancelled, a later result is ignored.
- **Generated glue does the rest.** `hd build` writes
  `build/debug/greeter.host.mjs` beside the module. It converts values and
  checks the provider's methods against the trait before the program
  starts.

## 5. A C Provider (`native`)

A C provider is a shared library the package ships, for the engine `native`. `c = "hd_ticks"`
names it.

**Write the library against the generated header.** `hd build` writes
`native/include/greeter.h`, with one function table per trait:

```c
/* native/include/greeter.h, written by `hd build` (excerpt) */
typedef struct hd_Ticks {
    uint32_t abi_version; /* HD_HOST_ABI_VERSION */
    uint8_t contract_hash[16]; /* HD_CONTRACT_HASH_hd_ticks_Ticks */
    void *(*create)(void); /* at instance start */
    void (*destroy)(void *self); /* at instance close, trap or not */
    int64_t (*tick)(void *self, int32_t by);
    void (*later)(void *self, hd_token token, int32_t value); /* returns at once; complete the token */
    void (*later_abort)(void *self, hd_token token, bool completed); /* completed: a completed result was discarded */
} hd_Ticks;

/* The library's one entry symbol for clock.Ticks. */
const hd_Ticks *hd_ticks_Ticks(void);
```

The library exports that entry symbol, `LIBRARY_TRAIT`, and returns its
table:

```c
/* native/src/ticks.c */
#include <stdlib.h>
#include "greeter.h"

static void *create(void) { return calloc(1, sizeof(int64_t)); }
static void destroy(void *self) { free(self); }

static int64_t tick(void *self, int32_t by) {
    int64_t *count = self;
    *count += by;
    return *count;
}

/* Completes at once here. A real library would keep the token and call
 * hd_complete_i32 later, from any thread. */
static void later(void *self, hd_token token, int32_t value) {
    (void)self;
    hd_complete_i32(token, value * 2);
}

/* The call was cancelled: forget the token. */
static void later_abort(void *self, hd_token token, bool completed) {
    (void)self; (void)token; (void)completed;
}

static const hd_Ticks TABLE = {
    .abi_version = HD_HOST_ABI_VERSION,
    .contract_hash = HD_CONTRACT_HASH_hd_ticks_Ticks,
    .create = create,
    .destroy = destroy,
    .tick = tick,
    .later = later,
    .later_abort = later_abort,
};

const hd_Ticks *hd_ticks_Ticks(void) { return &TABLE; }
```

**Build it into the folder for your target.** The library goes in
`native/<target-triple>/`, named `libNAME.dylib` on macOS, `libNAME.so` on
Linux, or `NAME.dll` on Windows:

```sh
hd build                                   # writes native/include/greeter.h
T=$(rustc -vV | sed -n 's/host: //p')       # e.g. aarch64-apple-darwin
mkdir -p native/$T
cc -shared -fPIC -O2 -Inative/include native/src/ticks.c -o native/$T/libhd_ticks.dylib
```

```text
$ hd run
ticks: 5
```

`hd run` with no `--engine` picks `native` when every host trait the
program needs has a C provider, and Node otherwise. `--engine` forces one;
an engine with no provider for the trait refuses to start. It never falls
back to the other.

**Publish prebuilt libraries on GitHub.** A tagged GitHub dependency can
ship the library as a release asset instead of committing binaries.
Use the running target triple before the usual library filename:

| Platform | Release asset for `c = "hd_ticks"` |
| --- | --- |
| macOS | `aarch64-apple-darwin-libhd_ticks.dylib` |
| Linux | `x86_64-unknown-linux-gnu-libhd_ticks.so` |
| Windows | `x86_64-pc-windows-msvc-hd_ticks.dll` |

The release also carries `SHA256SUMS`, generated with `sha256sum` over the
asset files. During dependency fetching, hd downloads only the current
target's library, and only when the root grants its C-bound trait. It
checks the release checksum, then records the first download's hash in the
consumer's `hd.sum`. Commit that file: later downloads must match the pin,
even if the release and its `SHA256SUMS` change.

A pinned download fetches only the library and verifies it against that pin;
it needs no `SHA256SUMS`. Warm runs use the verified cache without network
access; `hd install` copies the same library.

A committed `native/<target-triple>/` library takes precedence. Local and
path packages, pseudo-versions, and repositories outside GitHub use only
committed libraries. A build of hd without the engine `native` never downloads them.

`hd release VERSION` creates only a local tag at HEAD. For a package in a
subdirectory, it includes that directory's tag prefix. Push the tag to
trigger your native build workflow; the command does not build or upload.

Use [nippo's Renderer workflow](https://github.com/HerringtonDarkholme/nippo/blob/main/.github/workflows/renderer.yml)
as the template. Its matrix builds each platform on tag push, tests the
library with hd, and names the artifacts with the target triple first.
Its publication job collects them, writes `SHA256SUMS`, and attaches both
to the release. Adapt its library paths, hd version, and build/test steps
to your package; for a subdirectory package, also match its prefixed tags.
See the [published nippo release](https://github.com/HerringtonDarkholme/nippo/releases/tag/v0.1.0)
for the resulting asset layout.

**What the host does with the table:**

- It calls `create` once before the program starts. Every method then gets
  that pointer as `self`, and `destroy` gets it when the instance closes,
  even after a trap.
- It checks `abi_version` and `contract_hash` first. A library built
  against an older version of the trait is refused, so a changed trait
  needs a rebuilt library:

  ```text
  error: the C provider `hd_ticks` of package `greeter` for target `aarch64-apple-darwin` (…/libhd_ticks.dylib) was built for another version of …/clock.Ticks: its contract hash is 8e2b…, the module's is 7005…; rebuild it against the header `hd build` writes
  ```

- It refuses to start if a method the program calls has a null slot.
- It calls every slot on the program's thread.

**Only C-shaped types cross.** A C-bound trait's methods take and return
these types; anything else is a `boundary-not-safe` error at `hd check`:

| hd type | C type |
| --- | --- |
| `bool`, integers, `f32`, `f64` | the C type of the same width; `usize` is `size_t` |
| `&T`, `&mut T`, `T` a number type | `const T *`, `T *`, valid only during the call |
| `&List[T]`, `&mut List[T]`, `T` a number type | `const T *`, `T *`, then a `size_t` length |
| `string` | `const uint8_t *` to its UTF-8 bytes, then a `size_t` length, with no NUL |
| a returned host handle | `void *`, the library's handle object |

A struct does not cross: pass its fields, or have a C shim flatten it.

**Waiting methods take a token.** A C-bound `!` method takes numbers and
`bool`, and returns a number, `List[u8]`, or a `Result` of one of them
with an `i32` error. Its slot returns at once with nothing; the library
completes the token later, from any thread, with `hd_complete_i32`,
`hd_complete_i64`, `hd_complete_f64`, `hd_complete_bytes` or
`hd_complete_error`. If the call is cancelled, the host calls the abort
slot once, and `completed` says whether it had already accepted a value.

**A method can return an object.** A method that returns
`*mut dyn Cursor`, where `Cursor` is another trait of the package, gets a
`void *` from the library. `Cursor`'s table comes from the same library's
`hd_ticks_Cursor` entry, and the host calls its `destroy` when hd releases
the last reference.

## 6. In Your Own Rust Application

To run the module inside your own program, not `hd run`, build it for
`native`:

```sh
hd build --engine native
```

That also writes `greeter.host.rs`, one Rust trait per host trait. Your
application implements them in Rust and registers them when it
instantiates the module. [Using hd](USING_HD.md#as-a-plugin-your-application-runs-hd-code)
covers that side.

## Rules

[Package Host Traits](../../spec/lang/10-modules.md#package-host-traits),
[C Value Table](../../spec/lang/10-modules.md#c-value-table),
[Package Host Declarations](../../spec/cli/command-line.md#package-host-declarations)
and [C Providers](../../spec/cli/command-line.md#c-providers).
