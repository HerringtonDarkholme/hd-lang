# Future Work

These documents cover designs that are not built yet. Language behavior
belongs in the [formal specification](../../spec/README.md), which is
authoritative. Once a record is built or dropped, it is deleted.

## Direction

hd is written mostly by coding agents and read by humans. Tools answer
questions about a program by name and in machine-readable output. The
language prefers explicit, checked forms over inference, and forbids
action at a distance.

## What Remains

Parked work is labelled `parked` on its own GitHub issue.

- [Standard Library](STDLIB.md): the bar std meets and the shared module convention.
- [Decimal](DECIMAL.md): the proposed `std.decimal` money type, with its checked package.
- [Native 64-Bit OS Memory Model](NATIVE_MEMORY_MODEL.md): direct 64-bit OS pointers and aligned-segment allocator for native builds, replacing Wasm linear memory.
- [Files Of Recorded Runs In hd](SERVED_FILES.md): why the host still makes the file calls of durable runs, sessions, test cases and Wasm programs, and when that should end.

Better native performance is a goal. Native code comes from QBE, which
reads what `low` makes of lowered TIR, with no Wasm between
([selfhost/src/low/DESIGN.md](../../selfhost/src/low/DESIGN.md)). Not planned: a general-purpose IR optimizer in
hd; direct TLS streams; compile-time evaluation (`const fn` or `comptime`),
which measured no gain that folding constant facts and inlining derived
walks can't reach (#3186).

The compiler's design is in
[docs/compiler/ARCHITECTURE.md](../compiler/ARCHITECTURE.md). Built
designs live there: counts per instance, pointer loans and
raw buffers are [docs/compiler/ownership.md](../compiler/ownership.md),
lowered TIR is [docs/compiler/tir-v2.md](../compiler/tir-v2.md#lowered-tir-what-a-backend-reads),
`std.simd`'s lowering is [docs/compiler/lowering-catalog.md](../compiler/lowering-catalog.md#simdt-n-and-maskt-n),
the lifetime solver is
[docs/compiler/type-checking.md §15](../compiler/type-checking.md#15-lifetimes-one-region-solver),
the enum layout decisions are [docs/compiler/wasm.md §23.14](../compiler/wasm.md#2314-inline-aggregate-layouts),
release summaries are [docs/compiler/optimizer.md §9](../compiler/optimizer.md#9-release-summaries),
the REPL and its journal are [docs/compiler/live-execution.md](../compiler/live-execution.md),
package host capabilities and their native bindings are [docs/compiler/package-host-capabilities.md](../compiler/package-host-capabilities.md),
C providers for host traits are [docs/compiler/native-ffi.md](../compiler/native-ffi.md),
and JSON decoding is [spec/std/json.md](../../spec/std/json.md) and [spec/std/serde.md](../../spec/std/serde.md#reading).
