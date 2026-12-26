# Compiler: Detailed Design

Part of the [compiler design](ARCHITECTURE.md).

## Terms

| Term | Meaning |
| --- | --- |
| file | one `.hd` source file |
| module | one file's module ([`module.path.name`](../../spec/lang/10-modules.md#r-module.path.name)); the **cache unit** |
| unit | a strongly connected group of modules of the module graph, in dependency order ([Module Graph](../../spec/lang/10-modules.md#module-graph)); the **interface unit** |
| package | a manifest's library, executables, tests and tasks |
| item | a declaration: function, method, data, enum, trait, impl, alias |
| body | the executable part of an item, a top-level statement group, or a `tests:` block |
| skim | what one file's tokens say of it: hashes, uses, code lines |
| interface blob | a unit's serialized interface |
| deep hash | a unit's interface hash folded with the deep hashes of every unit its blob mentions |
| key | a 128-bit content hash naming a cache entry |
| TIR | the one typed IR per body ([`crates/hd_tir/DESIGN.md`](../../crates/hd_tir/DESIGN.md)) |

## 1. Overview

### 1.1 The Pipeline

```text
 SourceSet ──► Skim(f), per file ──► UnitGraph (uses only; cycles)
                                          │
                     UnitIface(F) per unit, in DAG order ═══► [row: iface]
                       (resolve uses + headers, blob, deep hash)
                                          │ frozen interfaces + impl tables
              ┌───────────────────────────┼──────────────────────────────┐
     HeaderCheck(F) ═► [row: hdr]     ModulePrep(m)              overlaps apart ═► [row: apart]
                                          │ on a miss, in the same task:
                                          │ Body (every body), then Finish
                                          ═══════════════════════════► [check entry]
                                          │
                          jobs of several modules (order ═► [row: order])
                                          │
                                   PackageResult
                                          │
                                   Collect ─► Link: emit and link the whole program ═► [link]
```

`═══►` marks a cache boundary. Every boundary is content-addressed through
the `CacheStore` interface
([crates/hd_cache/DESIGN.md](../../crates/hd_cache/DESIGN.md)). Nothing
crosses a boundary by an in-memory ID. On a miss, `ModulePrep(m)` checks
the module's bodies and publishes its result before returning. Individual
bodies remain the logical units for determinism, fuel and TIR.

A warm run reads and hashes only the source files whose stamps changed
(the stat manifest, [crates/hd_cache/DESIGN.md §5.5](../../crates/hd_cache/DESIGN.md#55-the-stat-manifest-and-change-detection)).
A warm `hd check` reads a stored package result from `depfiles` when its
run-input key hits (`hd_driver/src/package_result.rs`).

### 1.2 Stages

| Stage | Input | Output | Unit | Cached | Key |
| --- | --- | --- | --- | --- | --- |
| Skim (header pass) | file bytes | `FileSkim` | file | dependency packages only, in `depfiles` | |
| Full parse | file bytes | `TokenBuf`, `GreenTree`, item index | file | a `parse` entry records that a source parses cleanly | `parse_key` |
| Module graph | use lists of every file | units (strongly connected module groups) in dependency order, `module-cycle` | package | no | |
| Unit interface | the unit's files, interfaces of used units | `UnitIface`, blob, deep hash, header diagnostics | unit | `iface` | [§5.3](../../crates/hd_cache/DESIGN.md#53-key-composition) |
| Header check | a unit's interface and its closure's interfaces | header bound, supertrait, newtype-base and delegation diagnostics | unit | one `graph` entry per unit | `hdr_key` |
| Module prep | module tree, interfaces of the unit's closure | module scope, inferred results | module | inside `check` | |
| Body check | body tree, frozen tables | TIR, diagnostics, facts | module (all its bodies) | inside `check` | |
| Module finish | the module's body results | the `check` entry | module | `check` | `check_key` |
| Test overlay | `tests:` block and doc tests of a module | TIR, diagnostics | module | `check`, role `test` | `check_key` |
| Overlaps apart | impl heads of units that do not name each other | `overlapping-impl` | one task | a row of the module record | every built interface |
| Init order | the flows of the modules of a unit's cycles | statement order, `top-level-read-before-initialization` | unit | a row of the module record | those flows |
| Unit errors, reach | a part of each module of a unit; the flows of the root package | errors that several modules make together | unit; package | no | |
| Package result | all of the above | sorted diagnostics, summary | package | no | |
| Collect, Link | TIR, interfaces | Wasm | program | `link` per program; `owned` per std or package body and per generic instance in a dev build, per walk component with its recorded summary reads in a release build | `prog_key`; `owned_std_key`, `package_owned_key`, `instance_owned_key` |

A unit's own check finds its overlaps with the impls its heads can name.
One job compares the rest (`apart` of `selfhost/src/check/coherence.hd`),
again when any interface changes (`crates/hd_iface/DESIGN.md` §4.12.3).

Under `hd test` and `hd check --tests`, the package's modules are checked
with their `tests:` blocks into `check` entries of role `test`.

### 1.3 The Task Graph

```text
Skim(f) ──► UnitGraph ──► UnitIface(F) ──► ModulePrep(m) ──────────────────────────────────┐
                │              │    └──► HeaderCheck(F) ─────────────────────────────────────────┤
                │              └──► overlaps apart ──────────────────────────────────────────────┤
                └── UnitIface(G) for each unit G that F uses                                 ▼
                             Collect ◄── PackageResult ◄── order, unit errors, reach
```

- `UnitGraph` creates the rest of the front half. A `UnitIface(F)`
  task waits for the interfaces of the units `F` uses, never for
  bodies, so a deep chain of units does not stall wide levels.
- A `HeaderCheck(F)` task waits for the interfaces of F's closure. No
  check waits for it; `PackageResult` does.
- A `ModulePrep(m)` task waits for the interfaces of its unit's
  closure, then checks and publishes the module on a cache miss.
- The driver interns one `ImplUniverseId` per solving context: the
  module's bodies, its test overlay, each `HeaderCheck(F)` and each
  derive instance ([crates/hd_sched/DESIGN.md §6.1](../../crates/hd_sched/DESIGN.md)).
  It adds no edge to the graph.
- Bodies never wait on each other, with one exception: a private
  function with an omitted result type, which `ModulePrep` infers first.
- A job that judges several modules (`Together`) starts when the last check
  or interface that it reads is there, beside the checks that are left.
- `PackageResult` waits for every header check, module finish and such job.
  For a program with no error it creates `Collect`.
  `Collect` creates one `Link`, which emits and links the whole program.
- A file is parsed on demand, by the task that first needs its tree,
  and at most once per run. `hd check` and `hd doc` also add a
  `Parse(f)` task per file.
- On a warm run a cache hit at a boundary skips the work below it.

### 1.4 What A Run Touches

| Situation | Files read | Tasks run | Entries written |
| --- | --- | --- | --- |
| private body edit in module `m` | every source file (hashing) | `UnitIface` is a key hit (api text unchanged); prep, bodies and finish of `m` | `check` of `m` |
| private header edit in `m` | as above | as above, plus `UnitIface` of `m`'s unit, which yields the same deep hash | `iface`, `check` of `m` |
| public signature edit in `m` | as above | `UnitIface` of the unit and of units whose deep hash changes; every module whose key includes a changed deep hash | those entries |

The first row is the `recheck-precision` target: one module. The count
is module `check` entries computed, the summary's `modules_checked`.
Other necessary work is reported separately:

- an edit to a top-level statement in a multi-module init group also
  orders that unit's cycles again;
- any interface change compares the overlaps apart again (§1.2).

The target holds for an edit that changes no exported semantic
information. Work that correctness needs is never skipped to meet it.

## 2. Crate Graph

### 2.1 Crates

The crates, their roles and their layers are in
[ARCHITECTURE.md](ARCHITECTURE.md); each crate's direct dependencies are
in its `Cargo.toml`. Small crates in a strict layer order mean most
compiler edits rebuild one crate. `hd_base` and `hd_sched` are leaf
crates, and the back half (`hd_mono`, `hd_opt`, `hd_wasm`) depends on
`hd_tir` and `hd_types`, never on the front half.

### 2.2 Rules

1. **Leaf crates off the hot path.** `wasmtime` and Cranelift sit only in
   `hd_run_wasmtime`; `rayon` only behind `hd_sched`'s `threads` feature.
   File-system access is in `hd_cache`'s `disk` feature, `hd_command`,
   `hd_deps`, `hd_run_wasmtime` and `hd_base::path`'s canonicalizing
   helpers. A front-half edit never rebuilds `hd_run_wasmtime`.
2. **Generated code is checked in.** The diagnostic code enum
   (`crates/hd_diag/src/codes.rs`) is generated from the spec's code list
   by `tools/tasks/diagnostic-codes.hd`. `hd_driver`'s `build.rs` generates
   an external native std manifest and a separate browser source bundle.
   Std sources are never embedded.
3. **The driver owns no host facilities.** `hd_driver` takes its sources,
   cache, executor and clock from the caller; it has no `std::fs`,
   `std::process` or `Instant`. Sources come through `SourceSet`, the
   cache through `CacheStore`, work through the executor, and time
   through the supplied clock. The browser build then needs no stubs.
4. **No `serde` in the compiler.** Blob and entry formats are
   hand-written over `hd_base::wire`. `hd_project`'s manifest types
   derive `serde` just for the package stage's messages;
   `serde_json` is used only by tools and runtimes: `hd_command`, `hd_deps`, `hd_run` and `hd_run_wasmtime`.
5. **The browser build compiles in CI:**
   `cargo build -p hd_syntax -p hd_web --target wasm32-unknown-unknown`.
