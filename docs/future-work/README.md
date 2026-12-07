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

- [Hegel Port](HEGEL_PORT.md): the property engine's chosen design, and its stages 4 (in-instance reuse) and 5 (database and health checks).
- [Durable Execution](DURABLE_EXECUTION.md): proposal; resume a crashed run from its journal (`hd run --durable`, `hd resume`), then a production workflow host.
- [Standard Library](STDLIB.md): the bar std meets and the shared module convention.

Better native performance is a goal; its route (wasm2c and clang, or
emitting C directly) is not chosen yet. Lowered TIR
([docs/compiler/tir-v2.md](../compiler/tir-v2.md#lowered-tir-what-a-backend-reads))
is what a backend reads. Not planned: a general-purpose IR optimizer in
hd; Cranelift as the native backend (rustc's Cranelift backend ran the
#2863 kernel 5.8× slower than LLVM); direct TLS streams.

The compiler's design is in
[docs/compiler/ARCHITECTURE.md](../compiler/ARCHITECTURE.md). Built
designs live there: counts per instance, pointer loans and
raw buffers are [docs/compiler/ownership.md](../compiler/ownership.md),
lowered TIR is [docs/compiler/tir-v2.md](../compiler/tir-v2.md#lowered-tir-what-a-backend-reads),
`std.simd`'s lowering is [docs/compiler/lowering-catalog.md](../compiler/lowering-catalog.md#simdt-n-and-maskt-n),
the lifetime solver is
[crates/hd_check/DESIGN.md §15](../../crates/hd_check/DESIGN.md#15-lifetimes-one-region-solver),
the enum layout decisions are [crates/hd_wasm/DESIGN.md §23.14](../../crates/hd_wasm/DESIGN.md#2314-inline-aggregate-layouts),
release summaries are [crates/hd_opt/DESIGN.md §9](../../crates/hd_opt/DESIGN.md#9-release-summaries),
the REPL and its journal are [docs/compiler/live-execution.md](../compiler/live-execution.md),
package host capabilities and their native bindings are [docs/compiler/package-host-capabilities.md](../compiler/package-host-capabilities.md),
C providers for host traits are [docs/compiler/native-ffi.md](../compiler/native-ffi.md),
and JSON decoding is [spec/std/json.md](../../spec/std/json.md) and [spec/std/serde.md](../../spec/std/serde.md#reading).
