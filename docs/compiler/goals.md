# Goals, Metrics And Feature Triage

The owner's direction for the compiler and CLI. The
[specification](../../spec/README.md) stays authoritative: nothing here is
spec, and language decisions live there. Detailed design:
[ARCHITECTURE.md](ARCHITECTURE.md).

## Summary

**Goals (owner):**

1. **Fast.**
2. **Parallel.**
3. **Supports incremental builds.**

**Must-have features (owner):** parallel checking and incremental
checking.

**Decided architecture (owner):**

- The compiler moves to hd part by part (`selfhost/`, #3384); a part with an
  hd version has no Rust one. Incremental checking uses a per-module
  on-disk cache (`hd_cache`), with no salsa and no daemon.
- **The compiler runs in the web playground.** It is compiled to Wasm
  (`hd_web`) and checks, builds and tests in a browser tab, on one thread.
  So the cache has a storage interface without a file system, checking
  works on one thread, and the host interface has a JS implementation
  (`host/`). A threaded browser build is not planned.
- Generics are fully monomorphized. A method with its own type or row
  parameter has no `dyn` slot, so nothing is erased.
- Polymorphic recursion is a build error at the instantiation depth limit
  (`instantiation-too-deep`); there is no boxed fallback.
- Link merges byte-identical functions after monomorphization
  (docs/compiler/back-half.md §13.7).
- The host ABI is hd's own core-Wasm imports, not the Component Model.
- The browser host (`host/web.ts`) sends HTTP through a synchronous,
  same-origin XHR from its worker. It has no JSPI path.
- **Two pipelines** ([tiering.md](tiering.md)): a dev pipeline for
  `hd run`, `hd test` and the REPL, and an optimized pipeline for
  `--release`. Both instantiate each instance, run the structure folds
  and inliner, then run ownership in that order. Planned body passes
  and release summaries run in the optimized pipeline only. The dev
  inliner considers hinted functions, including derived walks; dev links run only the
  cleanup passes valid code needs, as [tiering.md](tiering.md#22-what-it-runs)
  records.
- A program is Wasm that runs on V8, or machine code that QBE makes for hd's
  own engine inside `hd` (`native`). The two backends share TIR and its
  optimizations.
- The compiler process has no memory cap. The shared cache defaults to
  10 GB with LRU eviction.
- Release builds omit the standard `name` section. A module `hd build`
  writes carries `hd.positions` for backtraces and drops `hd.names`;
  a module run in process keeps the compact `hd.names`.
- Resources use `using` with `Disposable`, `using!` with
  `AsyncDisposable`, and `@auto_closing` calls whose `AutoClosing`
  result is registered for cleanup (`flow.using.*`,
  `flow.auto-closing.*`), not ownership. `defer(action)` is the std auto-closing call `std.ops.defer` (`std-ops.defer.*`), and
  its action is a `FnMut() -> void`, which cannot make a bang call.
- Closures cross execution domains as crossing closures
  (`fn!() -> T + Wire` or `+ Send`,
  [Crossing Closures](../../spec/lang/07-functions.md#crossing-closures));
  there is no durable store of closures.
- Suspension lowering reserves no-op observability and replay hook points
  (docs/compiler/wasm.md §14.7).

## How It Is Judged: The Agentic Programming Language Arena

The owner's framework for comparing languages and toolchains for agentic
development. It has three pillars, compared on their **Pareto frontier**,
not collapsed into one score.

**1. Single-agent development cost.** The expected elapsed time and token
cost for one agent to obtain a correct solution. Iterations, retries and
debugging loops show up in those two numbers. Failed attempts count too:
a language that succeeds 95% of the time beats one that succeeds 60% even
if its successful runs cost the same.

**2. Agent scalability.** Given a fixed compute budget, how much useful
work N concurrent agents do. The resources are memory, CPU and disk.

**3. Artifact quality.** Observable properties of what the agents
produced: correctness (unit, integration, property-based and end-to-end
tests) and runtime performance (time, throughput, latency, memory,
executable size). Correctness is a gate: a faster wrong program is not a
better outcome.

## Goal Metrics

The controller runs each isolated metric group in its own process with
`tools/tasks/metrics-native.hd`
([bench/metrics/README.md](../../bench/metrics/README.md)). The owner's
rules: every metric is checked by a script, with no AI and no agent run;
a script only measures and reports, never writes to the repository or the
program under test; a script takes any `hd` binary.

[Daily results](https://github.com/HerringtonDarkholme/hd-lang/tree/metrics-data#readme)
show the current measurements, machine, changes since the previous run,
and links to recent runs. Within a pillar, each metric has one vote.
Any missed target fails the metric. Otherwise a missing measurement
makes the metric unknown. Trends count only measured metrics in the current
catalogue, using votes recorded at collection time. Earlier runs without
votes stay outside the trend. Cards and comparisons use the latest
snapshot, with absent targets shown apart.

### Pillar 1: Single-agent development cost (proxies)

Compile time is agent wait time, so the pathological compile cases belong
here.

| Script | Measures | Target |
|---|---|---|
| `edit-latency` | `hd check` on a generated 10k-line package, p50/p95 separately for 20 body and 20 public signature edits | p50 ≤ 50 ms, p95 ≤ 200 ms |
| `cold-check` | cold `hd check` of the 10k-line package | ≤ 1 s |
| `build-latency` | Pinned num-hd bench executable, dev build with two workers, cold, warm and after a main body edit | Record successful wall time |
| `test-latency` | Full num-hd workspace, cold, warm and after a test body edit, plus five generated filtered edits. Weekly release comparison | Record full suite wall time and passing count. Filtered median ≤ 300 ms |
| `proptest-perf` | a fixed property-test suite of user-style code: cases per second, time to shrink a known failure | e.g. ≥ 100k cases/s for simple generators; shrink ≤ 1 s |
| `unit-test-perf` | a generated suite of unit tests: time for `hd test` per 1,000 tests, warm, plus per-test overhead | e.g. ≤ 1 ms of overhead per test; 1,000 unit tests ≤ 1 s |
| `integration-test-perf` | Separate startup and marginal time fits for 0, 2 and 10 integration programs or doc tests, with passing counts checked | ≤ 20 ms per additional program or doc test |
| `mistakes` | corpus of single-mistake programs, each with its expected code: diagnostics per mistake, output bytes, and whether applying the `--format json` fix-it in a temporary copy makes `hd check` pass | 1 diagnostic in ≥ 95%; fix-it resolves ≥ 80%; diagnostic text and JSON each ≤ 240 B per program (provisional) |
| `answer-size` | bytes of `hd doc ITEM`, one failing `hd test`, `--format json` records on fixed inputs | fixed budgets, regression-gated |
| `determinism` | same inputs run 10 times | byte-identical output |
| `pathological` | compile-time stress cases, each with a time and memory budget: overlapping impls, deep nesting, long method and iterator chains, wide literals, large enums and matches, deep generic instantiation, long `?` chains, big files | each case within budget; time grows near-linearly with size |
| `scale` | correct programs generated per construct (items, statements, expressions, patterns, types, generics, rows, `use`, impls, matches, closures), repeated and nested, at n and 4n through `hd check`, `hd fmt` and `hd build`, a build for Node and then for `native` with QBE's own work, and the programs that a stage once met with a superlinear cost; work measured by deterministic counters (`hd_base::work`), not time | no counter grows over 5x per 4x of the program's bytes; every syntax node kind in some shape |
| `recheck-precision` | edit a private function body, count modules rechecked; edit a public signature, check only dependents recheck | 1 module for a private body edit; dependents only for a signature edit |
| `errors-per-run` | a file with N independent mistakes | all N reported, each once |
| `diag-location` | mistake corpus: share of diagnostics whose line is the mistake's line | ≥ 95% |
| `fixit-safety` | checking each alternative independently on the original program adds no new errors | 100% |
| `fmt` | `hd fmt` time on the 10k-line package, and idempotence | ≤ 200 ms; idempotent |
| `check-cost` | runtime cost of overflow and shift checks: the same suite in the optimized pipeline with checks on (`hd test --release`) vs off (the wrapping release profile) | checked ≤ 1.3x unchecked |
| `dev-speed` | the same suite in one profile, dev pipeline vs optimized pipeline, so tests don't crawl | ≤ 4x geomean; no case > 10x |

### Pillar 2: Agent scalability (compiler CPU and memory)

| Script | Measures | Target |
|---|---|---|
| `resources` | CPU-seconds and peak RSS for check, test and build on generated small, 10k- and 50k-line packages, cold and warm | warm check of 10k lines ≤ 0.2 CPU-s and ≤ 50 MB |
| `long-session` | weekly retained RSS from input 100 to 1,000, with peak growth reported separately | flat (no growth beyond a fixed bound) |
| `startup` | `hd --version` and checking an empty file: wall time, CPU, RSS | ≤ 20 ms, ≤ 10 MB |
| `concurrency` | Same and distinct edits in copies sharing a primed cache, N = 1, 4, 16 (64 with `--max`). Per-agent p95, completions/s and CPU per completion | p95 ≤ 1.5× solo, scaled above the core count |
| `disk` | private and shared bytes after one and four worktrees, with toolchain size recorded separately | ≤ 10 MB of artifacts |
| `parallel-speedup` | daily 50k cold check, weekly cold, warm and edited dev builds at 1, 2 and 4 workers on deep, independent and num-hd projects | ≥ 0.6 × physical cores speedup, up to 8 cores |
| `cache-contention` | concurrent pack payload bytes and total modules checked cold and warm, compared with one check | no corruption; each entry computed once |
| `cache-growth` | cache size after a scripted day of edits; eviction | bounded by a configured cap |
| `io-per-check` | files read per warm check; with no daemon, every source file is still stat'ed | reads proportional to what changed; stats proportional to the source file count |
| `fetch-dedup` | a dependency fetched by N worktrees | fetched once |

### Pillar 3: Artifact quality: the user's program, not the compiler

The artifact is the program built from the user's code.

| Script | Measures | Target |
|---|---|---|
| `runtime` | a daily sample of matched bench workloads on `native`'s `.native` against native Rust and Go ports of the same algorithm, written with each language's usual crates and std, not hand vectorized; each port reads its input at run time, as the others do; V8 is the second engine | each within 1.5x of native |
| `allocations` | guest allocations per iteration in counted loops and iterator chains (unknown until measured in the checked audit runtime) | 0 for counted loops; ≤ 1 for chains |
| `size-startup-heap` | release Wasm size of user programs, start to first output, peak RSS above an empty process as a proxy for heap | tiny ≤ 2 KB; ≤ 5 ms; ≤ 2x Node |
| `host-call-overhead` | cost per crossing for Console, Fs and serde-boundary calls | e.g. ≤ 1 µs for a scalar call |
| `suspension-overhead` | cost per `!` await; `join!`/`race!` task throughput | budget per await; tasks/s target |
| `serde-throughput` | JSON encode/decode MB/s on fixed documents | within 2x of Node's JSON |
| `text-throughput` | string building, splitting and regex MB/s on fixed inputs | within 2x of Node |
| `dead-code` | Wasm bytes per 1,000 lines; unused std excluded | no unused std in the binary |
| `long-run-memory` | weekly 10-minute service, sampled peak and retained RSS after warm-up | flat after warm-up |

Rules that shape runtime work:

- An API that forces a cost no implementation can remove is a design
  bug, not a tuning task.
- Strings are immutable UTF-8 values. `StringBuilder` and `join` build
  text linearly; `+` may reuse a uniquely held left allocation.
- Prefer ordinary hd, then optimizer support for the general pattern.
  Add an intrinsic only when neither suffices, with the owner's approval;
  never special-case a benchmark, function or type.
- A speed fix never grows hello.wasm. It may grow programs that use the
  feature when it gains at least 5% speed for each 10% of size.
- Float text and Unicode case mapping stay host primitives until a
  measurement says otherwise.

### Prerequisite: compiler correctness (a gate, not a pillar)

| Script | Measures | Target |
|---|---|---|
| `conformance` | pass rate per CI driver mode and CLI for this exact commit, unknown without matching results | 100% minus listed known failures; known failures → 0 |
| `incremental-soundness` | random edit sequences: the incremental result equals a clean build every time | 100% |

Reproducible builds across machines are parked by the owner.

## Features

Triaged with the owner. **Day 1** items shape the architecture. **v1**
items ship in the first release. **Later** items come after v1, with any
hook they need reserved now. Pillar 2 features are deprioritized and not
triaged.

### Pillar 1 Features: Agent Wait Time And Retries

**Day 1:** incremental checking on a per-module cache; parallel checking;
early cutoff, where an unchanged interface hash stops propagation;
dependency bodies skipped, since explicit signatures make them
unnecessary; a lossless CST parser with error recovery; checker recovery
per item with poison types; no exponential algorithms, and hard limits
(recursion, instantiation depth, impl-search steps) with their own
diagnostics instead of hangs; deterministic output; compact diagnostics
with details on request, JSON, and exact-edit fix-its.

**v1:** the fast dev pipeline; one diagnostic per root cause; `hd check --fix` and
`hd lint --fix`; `hd fmt`;
scoped `hd check FILE`; `hd test --affected`; `--max-errors` and
`--summary`; quiet passing tests, a repro command and the seed on every
failure; `hd doc`.

**Later:**

- LLVM for the optimizing tier.
- Deferred type errors, code-generating fix-its, diff-aware output, a
  notebook-style REPL, and a language server for human editors.

**Dropped** (owner): `hd explain`; `hd watch` / `hd dev`; background test
precompilation; tests started from a snapshot; a syntax-and-names
`hd check --fast` tier.

### Pillar 2 Features: Agent Scalability

Deprioritized; "probably too stretched" (owner). The ideas: share work
instead of repeating it (content-keyed caches, std checked once per
machine, shared compiled code, copy-on-write builds, shared fetches,
results cached by content, a remote cache later); don't oversubscribe (a
cross-process jobserver, priority classes, per-run caps); keep each
process small and cheap to start; batch and split work (`--roots`, test
sharding); hd's sandbox as a container substitute; and visibility (`hd
stats`, cache quotas, `hd cache gc`, which exists).

### Pillar 3 Features: Artifact Quality

**Day 1:** code generated per value layout (monomorphization), with an
enum layout chosen per enum; suspension lowered to state machines with
reserved hook points; every source of nondeterminism (time, random, I/O,
scheduling) behind a capability or the scheduler; only reachable items
compiled; the conformance suite on every engine.

**v1:** fast property tests (integrated shrinking, cases in one instance,
a regression file that replays first); unit and integration tests in
parallel on a pooled runner; counted range loops, capture-free closures
as constant globals, cheap `Option`; cheap host calls and host calls that
can suspend; a resource limit (`--time-limit`) with
capability grants; symbolized backtraces in release builds.

**Later:**

- Deterministic simulation testing, record and replay, structured
  tracing, generated recording fakes, `hd test --coverage`.
- Profile-guided optimization.
- Data parallelism; until then the runtime keeps no global mutable state.
- `hd bench`: not planned until real users.

**Dropped** (owner): `hd fuzz`; per-request arenas.

### Toolchain-Wide Features

**Day 1:** the `hd` CLI is itself a host on the embedding API, so
embedding packages come later without splitting the CLI.

**v1:** Wasm output run on its own engine inside `hd`; `hd app.wasm`; git
dependencies, `hd.sum` and workspaces; `hd add`, `hd remove`,
`hd update`.

**Later:** `hd build --target native | wasi | js`; embedding APIs for
native hosts (the JS host boundary is
[package host capabilities](package-host-capabilities.md)); hd
libraries as Wasm components; offline and vendored mode; plugins, which
need a design pass.

**Not planned:** runtime code loading.

**Deferred** (owner): an API compatibility checker, `migrate` codemods,
and a per-dependency capability audit.

## Implementation Notes

The spec decides behavior; these say how.

### Literal Inference

For the open literal variables of
[Open Literal Width](../../spec/lang/04-type-system.md#open-literal-width):

1. Check bidirectionally first. A literal with an expected type gets its concrete type on the spot, and a binary operator checks its non-literal operand first, on either side. Only a literal with no expected type gets a variable.
2. Keep variables as integer IDs in the body's flat inference table (`selfhost/src/types/unify.hd`): a union-find parent with union by rank, a binding, and a kind (integer literal, signed integer literal, float literal or general). Lookups never write, so every link and rank change is on the trail and rolls back exactly; that is simpler than path halving with the same log n bound.
3. Unify in near-constant time. Detect a conflict at union time.
4. Sweep only what is open at the end of the body.
5. For speculation, push changes on a trail (an undo log) and roll back by popping it; a failed trial also drops the variables it made. Never copy checker state.
6. Bodies are independent: an edit re-checks only its body.
7. Codegen sees only concrete types.

### Host Capability Limits

- HTTP bodies do not stream: `std.http` reads a whole `Body`
  ([spec/std/http.md](../../spec/std/http.md)). The HTTP server is the
  server SDK package ([package host capabilities](package-host-capabilities.md)).
- The native host resolves file operations relative to granted directory
  handles (`hd_host/src/fs/sandbox.rs`). The Node host
  (`host/node-fs.ts`) checks `coversPath`, then opens the path by name;
  Node has no `openat`. A symlink swapped between the check and open
  can escape the grant.
