# Future Work

These documents cover deferred, undecided, or not yet applied work outside
the accepted language specification. Accepted language behavior belongs in
the [formal specification](../../spec/README.md), which is authoritative. Once
a record is applied or superseded, it is deleted; git history keeps it.

## Direction

hd is written mostly by coding agents and read by humans. Tools answer
questions about a program by name and in machine-readable output. The
language prefers explicit, checked forms over inference, and forbids
action at a distance.

## What Remains

Parked work is labelled `parked` on its own GitHub issue; the old index #833
is closed.

### Language and library

- [Compile-Time Values](CONST_VALUES.md): typed const parameters and explicit `const fn`. Stage 1 (const generics) is built; stages 2 and 3 are parked (#875; owner, 2026-12-01: `const fn` is later) and reopen with the native backend.
- [Decimal](DECIMAL.md): parked by the owner on 2026-11-11 (#840); it reopens after the ticket push and the reference-counting work. The fixed 128-bit package proposal is kept as a dated record.
- [Execution Boundaries](EXECUTION_BOUNDARIES.md): accepted by the owner 2026-11-21: moving code and data between execution domains with `Send` and `Wire` bounds, `Remote` interfaces reached as `*mut dyn T`, `CrossError` kept apart as `E | CrossError`, and one build per target (#166, PR #1139; Appendix D holds parallelism and locality).
- [Execution Boundaries Plan](EXECUTION_BOUNDARIES_PLAN.md): the staged compiler plan for #2288. Stages 0 to 5 are built and stage 6 is part built; `Mutex[T]` waits on the owner.
- [Hegel Port](HEGEL_PORT.md): accepted 2026-12-02 (PR #2544): Hegel's property engine in `std.testing`, in hd. Stages 1 to 3 are built (#2551, #2557, #2563); #2565 and #2561 are open; stage 4 (in-instance panic recovery) waits on benchmarks; stage 5 (the database) is not started.
- [The Path To Returned Local References](RETURNED_REFERENCES_PATH.md): stages 1 to 9 are built (the checker's region solver is [crates/hd_check/DESIGN.md §15](../../crates/hd_check/DESIGN.md#15-lifetimes-one-region-solver)); view types for `&mut` parameters and phantom markers are parked (#1357 closed).
- [simd/](simd/hd.toml): the SIMD design's example package, kept because `the_simd_design_package_checks_against_std` (`crates/hd_command/tests/all/check_cmd.rs`) checks it against `std.simd`.
- [Standard Library](STDLIB.md): the #350 bar, the shared module convention, and the std decisions not yet in `lib/std`.

### Tooling

- [Releasing a package](RELEASE.md): a parked proposal (owner, 2026-11-13; #28 and #1820 closed): API comparison, SemVer advice and explicit local tagging. It reopens when the owner starts release tooling.

No native backend is planned (#188 closed), and no direct TLS streams are planned.
The owner's 2026-11-18 direction names LLVM as a later need; lowered TIR
([docs/compiler/tir-v2.md](../compiler/tir-v2.md#lowered-tir-what-a-backend-reads))
keeps TIR ready for it.

The compiler's design is in
[docs/compiler/ARCHITECTURE.md](../compiler/ARCHITECTURE.md). Built
designs leave this folder for it: counts per instance, pointer loans and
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
The JSON decode and native host binding designs are in git history at 10e74b76a.
The SIMD, backend-neutral TIR, warm check cost and streaming records are
in git history at d07db5771, 1586da9d4, 6250d24ee and d86c6e1ae.
