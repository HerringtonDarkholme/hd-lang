# Tiered Compilation And The Pass Architecture

Part of the [compiler design](ARCHITECTURE.md). The pipelines are
in `crates/hd_driver/src/opt` ([docs/compiler/optimizer.md](optimizer.md));
this file gives the model behind it and the two pipelines.

The owner asks for very fast dev compilation, where poor output is
allowed, and fast and lean release artifacts, which may compile slowly.
Each optimization is preferably a single pass, so that passes compose.

## Summary

- **Two pipelines.** The **dev** pipeline (`hd run`, `hd test`, the
  REPL) runs no planned body passes, and compiles with Cranelift
  `OptLevel::None` on wasmtime. It still runs the inliner and the
  structure folds before the ownership passes, the link-time Wasm
  cleanup, and the link's copies of small functions (§2.2). The **optimized** pipeline (`--release`) adds hd's own
  body passes and release summaries, then Cranelift `OptLevel::Speed`.
  Layouts are the same in both.
- **Profile and pipeline are separate.** The profile (checked or
  wrapping) is observable; the pipeline (dev or optimized) is not, as in
  Zig's `ReleaseSafe`. `hd test --release` keeps the test profile's checks
  and selects the optimized pipeline; on `hd build`, `hd run` and
  `hd FILE`, `--release` selects the release profile and the optimized
  pipeline together.
- **Some passes rewrite TIR.** The `hd_driver::opt` body passes write plans that
  collection applies. The inliner and the structure and fact folds copy
  callee bodies into their callers (`hd_driver::opt::inline`), and the ownership
  passes splice statements into each body (`hd_driver::tir::own`, `splice`).
- **Pass count is not where compile time goes; machine code is.** A
  linear pass over TIR is far cheaper than Cranelift on the same program.

## 1. Pass Architecture: What Passes Cost

### 1.1 Where Compile Time Goes In Other Compilers

| Compiler | Share of compile time | Source |
| --- | --- | --- |
| Cranelift (wasmtime) | register allocation dominates; the mid-end optimizer is about 10%; Wasm-to-CLIF translation about 9% (derived from TPDE) | [Fallin 2022](https://cfallin.org/blog/2022/06/09/cranelift-regalloc2/), [Fallin 2026](https://cfallin.org/blog/2026/04/09/aegraph/), [TPDE](https://arxiv.org/html/2505.22610) |
| LLVM `-O0` | "15–20 passes to prepare LLVM IR for back-end … for many functions, these do nothing"; "LLVM's fundamental performance problem: incremental IR rewriting" | [Engelke, EuroLLVM 2025](https://llvm.org/devmtg/2025-04/slides/technical_talk/engelke_faster.pdf) |
| Go (`cmd/compile`) | 51 SSA passes, each linear over a compact per-function IR; register allocation up to 20% | [`ssa/compile.go`](https://github.com/golang/go/blob/release-branch.go1.24/src/cmd/compile/internal/ssa/compile.go), [Makarov 2024](https://developers.redhat.com/articles/2024/09/24/go-compiler-register-allocation) |
| Binaryen | `-O1` adds about 8 CPU-s and `-O2` about 15 CPU-s per MB of code (derived) | [binaryen#4619](https://github.com/WebAssembly/binaryen/issues/4619) |

From the TPDE paper's Fig. 9, normalized to Cranelift's default
(backtracking allocator): the single-pass allocator compiles in about
0.63 of the time and its code runs about 2.15x slower; Winch compiles in
about 0.13 and runs about 1.87x slower. These benchmarks use linear memory.

### 1.3 When Fusing Pays

Fusing passes into one walk pays when each pass does little per node,
when passes enable each other (phase ordering), or when the IR is
expensive to rewrite. Separate passes are fine when they are analyses over
an immutable IR, run nested per unit for locality (MLIR, Binaryen), are
gated so a pass that cannot apply is skipped by one test, and need no
fixed point.

**For hd:** the `hd_driver::opt` analyses and decisions are separate passes over
immutable TIR, and every pass has a gate. The inliner and the ownership
passes do rewrite TIR (Summary), and local rewrites run on the emitted
Wasm (`selfhost/src/wasm_opt/`). That is the shape of Go's and Cranelift's fast paths, not of LLVM's
rewriting pipeline. A dev tier gains by cutting Cranelift's work, not by
fusing passes; a release tier can afford many passes of its own.

## 2. The Dev Tier

### 2.1 Goal

The cheapest correct path from TIR to runnable Wasm. "Correct" means the
spec's debug or test profile: every overflow, shift and bounds check is
kept ([`types.arith.checked`](../../spec/lang/04-type-system.md#r-types.arith.checked),
[`cli.profile.test`](../../spec/cli/command-line.md#r-cli.profile.test)).

### 2.2 What It Runs

- No planned body passes: the dev pipeline (`hd_driver::opt::passes::DEV`) sets
  no pass flags, so collection does no plan work.
- The TIR rewrites every build runs, in release's order: each instance
  is instantiated from its item's checked body, then the generated
  structure folds and the inliner run at its type arguments
  (`Env::fold_and_inline` in `hd_driver/src/own.rs`), then the ownership
  passes. The dev inliner considers hinted functions, including derived
  walks; release considers every ordinary function
  (`hd_driver::opt::inline`).
- Only the link passes valid code needs (`selfhost/src/link/link.hd`). The fold of `std.rt` init constants
  runs in every link, because the checked
  report's count audit reads them before the allocator's init runs. So
  does `coalesce`, because frame size bounds stack depth. The rest of the
  module-level cleanup (`Module::optimize`: `constants`, branch folds,
  `static_values`, `count_tests::lower`, the
  `locals` fixpoints, `tables::lower`) runs only in optimized builds.
  A dev build trades a larger, slower `.wasm` for less compile time.
- The link's copies of small functions (`selfhost/src/link/tiny.hd`), as
  in release: `xs[i]` is otherwise three calls. A copy costs Cranelift
  about what the call and its function do, so this takes no longer to
  compile. The emitter runs the `locals` passes on the functions that
  are small enough to be copied, and on no other. The page's compiler
  has no copies (`opt/dev_builds.hd`).
- Cranelift `OptLevel::None` with the backtracking register allocator
  (`hd_run_wasmtime::EngineConfig::pipeline`). On V8, Liftoff and tier-up
  already give a fast first tier. V8 tiers a function up at its next call
  only, so a release build moves a loop that would never see one into a
  function that is called again (`docs/compiler/wasm.md` §23.45).
- The same layouts as release, so `is`, `TypeId` and output never depend
  on the pipeline.

### 2.3 Winch

Winch is wasmtime's baseline compiler, about 7x faster to compile than
Cranelift. It does not support `gc`, `function-references`,
`exception-handling` or `tail-call` ([wasmtime proposals](https://docs.wasmtime.dev/stability-wasm-proposals.html)).
hd's dev output needs none of them: it uses linear memory, and the engine
turns GC off (`wasm_gc(false)`, `hd_run_wasmtime/src/engine.rs`). Release
output lowers marked calls to `return_call`, so Winch could take dev
modules only.

`hd_run_wasmtime` has no Winch setting.

### 2.4 Lazy Compilation

wasmtime compiles every function of a module eagerly; V8 compiles each
function in Liftoff on its first call. hd's coarse form of laziness is
that collection compiles only what the roots reach, and `--filter` narrows
a test program's roots to the selected cases.

## 3. The Release Tier

### 3.1 hd's Own Passes

The optimized pipeline runs:

| Pass | Unit | What it buys |
| --- | --- | --- |
| `value_flow` | generic body | the body's data flow, which the next two read |
| `devirt_known` | generic body | a `CallValue` whose closure is made in the same sub-body calls its code directly |
| `closure_spec` | generic body | a small callee that calls a parameter gets one instance per closure literal passed for it, with those calls direct |
| `CONST_FOLD` | instance body | folds branches decided by the instance's values after inlining |
| `SROA` | instance body | forwards references to local fields and removes unused storage |
| `KNOWN_CTOR` | instance body | sends known enum constructors to the match arms reading them |
| `SUMMARIES` | call-graph component | records parameter borrowing, results and write effects |
| `ARG_PROMOTE` | instance | passes small read-only referenced arguments by value |

`hd_driver::opt::passes` selects these transformations. Generic-body plans run
before and during collection; instance transformations run after inlining
and before ownership. The driver owns release bodies in call-graph order
for summaries ([docs/compiler/optimizer.md](optimizer.md)).
Link merges byte-identical functions (docs/compiler/back-half.md §13.7).
Release builds write `hd.names` instead of `name`.

### 3.2 Binaryen

Binaryen is not part of the emitted-program pipeline. The web compiler asset build applies its pinned Binaryen passes
(`tools/src/web_build.hd`); that changes the compiler download, not hd
program compilation.

### 3.4 Cranelift In Release

Cranelift `OptLevel::Speed` with the backtracking allocator. wasmtime's own inliner (off by default, cross-module first) is not used; hd inlines with hd types in view.

## 4. Divergence Between Tiers

### 4.1 What May Differ

| Behaviour | Differs? | Why |
| --- | --- | --- |
| integer overflow, invalid shift | yes, by profile | spec: [`types.arith.checked`](../../spec/lang/04-type-system.md#r-types.arith.checked) and [`types.arith.release`](../../spec/lang/04-type-system.md#r-types.arith.release); the profile decides, not the pipeline |
| debug-only checks (closed handles, deadlock frame lists) | yes, by profile | docs/compiler/back-half.md §12.6 |
| the depth at which `stack-exhausted` fires | yes, by pipeline | inlining and specialization change frame sizes |
| the point at which `heap-exhausted` fires | yes, by pipeline | scalar replacement removes allocations |
| timing, and so `time-limit` | yes | always |
| backtrace frame lists | yes, by pipeline | inlining changes which calls have frames; `hd.inlined` records inlined ones beside `hd.lines` |
| program output, panic category, panic site, effect order | **never** | every release pass must preserve them |
| `is`, `TypeId`, `Debug` of a type | **never** | layouts are the same in both pipelines |
| `MIN / -1`, division by zero, bounds checks | **never** | [`types.arith.always`](../../spec/lang/04-type-system.md#r-types.arith.always) |

### 4.2 Rules For A Release Pass

1. **A possible panic is an effect.** No pass deletes, duplicates or
   reorders a possible panic relative to output or host calls.
2. **Evaluation order.** Inlining binds arguments to locals in source
   order before the callee body runs. Closure specialization keeps
   collection checks at the same points.
3. **Folding uses Wasm semantics.** Integer folding follows the profile.
   A folded operation that would panic emits the panic, not a compile
   error. Float folding is IEEE-exact.
4. **Scalar replacement keeps identity.** A value whose identity is
   observed (`is`, `ref.identity.same-place`, a host crossing) escapes.
5. **Sites travel with code.** An inlined instruction keeps its stable
   span.

### 4.3 Testing Both Tiers

- **Conformance.** Check-phase fixtures do not depend on the tier. Every
  runtime fixture runs on both pipelines, and outputs must match, except
  fixtures whose expectation names an overflow or shift panic, which run
  in their profile. `HD_CONFORMANCE_PIPELINE=optimized` builds the suite
  through the optimized pipeline; CI runs the driver tier once per
  pipeline, the optimized run on both Node and wasmtime.
## 5. Tests And Tiers

- `hd test` runs in the dev pipeline with the test profile, as the spec
  says ([`cli.profile.test`](../../spec/cli/command-line.md#r-cli.profile.test)).
- `hd test --release` keeps the test profile's checks and selects the
  optimized pipeline
  ([`cli.profile.test.release`](../../spec/cli/command-line.md#r-cli.profile.test.release)).
- **No automatic mid tier.** A tier chosen by heuristics makes test
  timing unpredictable, and a miscompile would appear only sometimes.
  wasmtime cannot tier up at run time anyway.

Most unit tests are dominated by instantiation and init, so slow code
costs them little. Property tests over heavy code and tests that sort or
parse large inputs feel the full slowdown; `--release` is their escape.

## 6. Pipelines For hd

### 6.1 Units

| Level | Unit | Runs in | Examples |
| --- | --- | --- | --- |
| body pass | generic body | collection, through `plan` | `value_flow`, `devirt_known`, `closure_spec` |
| instance pass | instance | the driver, under a pipeline flag | the folds, `sroa`, the summaries, argument promotion |
| engine | function | the engine | Cranelift level |

A body pass never rewrites TIR: it writes its decisions into one
`pkg.mono.plan.BodyPlan` that collection reads. The rewrites (the folds,
the inliner and the ownership passes) run per instance in the driver, on
a copy of the instance's body (§2.2). Suspension lowering does liveness
in every pipeline.

### 6.2 The Plan Function

`pkg.opt.pipeline.plan` runs `value_flow`, then
`devirt_known` where the body calls a value, then `closure_spec`, and
returns their `BodyPlan`. A body that calls nothing skips them. The
order is fixed in code, so no pass declares what it reads or writes and
nothing validates an order (owner).

- **Facts never go stale.** TIR is immutable and every decision is a new
  table, so there is no invalidation.

### 6.3 Pipelines As Data

A `Pipeline` holds a name, `flags` (`PLAN` for the body passes, one flag
per instance pass the driver runs, and `INLINE_COUNTS` for the link) and
typed `Knobs` (`max_insts`, `max_depth`, `cold_spill`).
`hd_driver::opt::passes::pipeline(target, level)` is a total `match` over the
engine target (`V8`, `Wasmtime`, `Browser`) and the level (`Dev`,
`Optimized`). V8 and the browser share two rows, because the knob
measurements found one best value for both engines
([docs/compiler/optimizer.md](optimizer.md) §8); wasmtime's
rows add `INLINE_COUNTS` and drop `cold_spill`, and its optimized row
adds `LOCAL_READERS`
and `DOUBLE_ADD`, where V8's adds `REENTER`. Keying by target, not by
level alone, gives lowering that depends on the engine (the closure code
field) one place to live.

### 6.4 Keys And Determinism

- **The gate key** (`hd_driver::opt::steps::Gates::key`) is part of every
  back-half key: the flags, the knobs, the
  profile, a checked build and the owned verifier
  ([docs/compiler/optimizer.md](optimizer.md) §3.2). The
  pipeline's name, its target and its level are not hashed, so two rows
  with equal content share cache entries. A flag or knob change misses
  only the pipelines that hold it.
- **Deterministic output.** Passes iterate in instruction order, never
  over hash maps, and read no time, thread count or address.

### 6.5 Fuel And Limits

Each body gets `BODY_FUEL` (`selfhost/src/types/fuel.hd`); a body pass pays one step per
instruction it walks. Running out of fuel leaves the body unplanned,
which is plain code, never an error. Fuel counts steps, never time, so
output stays deterministic. `closure_spec` is bounded by its knobs:
callees of at most 64 TIR instructions (`max_insts`), and a specialized
instance requested inside a specialized instance is the last
(`max_depth` 2).

## 7. The Pipelines

| | Dev (`hd run`, `hd test`, REPL) | Optimized (`--release`, including `hd test --release`) |
| --- | --- | --- |
| profile | debug or test: checks on | release (wrapping) or test (checks on) |
| hd passes | structure folds and hinted inlining, including derived walks | body plans, instance transforms and release summaries |
| layouts | the same as release | the same as dev |
| names | the `name` section | `hd.names` |
| engine | Cranelift `None`, backtracking | Cranelift `Speed`, backtracking |

## Sources

- [TPDE](https://arxiv.org/html/2505.22610) (2025): Fig. 9, Cranelift, its single-pass allocator, Winch and TPDE on Wasm.
- [The acyclic e-graph](https://cfallin.org/blog/2026/04/09/aegraph/) (Fallin, 2026) and [regalloc2](https://cfallin.org/blog/2022/06/09/cranelift-regalloc2/) (Fallin, 2022).
- [Faster Compilation in LLVM 20 and Beyond](https://llvm.org/devmtg/2025-04/slides/technical_talk/engelke_faster.pdf) (Engelke, EuroLLVM 2025).
- [MLIR pass management](https://mlir.llvm.org/docs/PassManagement/) and Binaryen's `src/passes/pass.cpp`: passes nested per function for locality.
- [Go `ssa/compile.go`](https://github.com/golang/go/blob/release-branch.go1.24/src/cmd/compile/internal/ssa/compile.go) and [Register allocation in the Go compiler](https://developers.redhat.com/articles/2024/09/24/go-compiler-register-allocation).
- [binaryen#4619](https://github.com/WebAssembly/binaryen/issues/4619), the [GC Optimization Guidebook](https://github.com/WebAssembly/binaryen/wiki/GC-Optimization-Guidebook) and the [Optimizer Cookbook](https://github.com/WebAssembly/binaryen/wiki/Optimizer-Cookbook).
- [wasmtime Wasm proposals](https://docs.wasmtime.dev/stability-wasm-proposals.html) and [A function inliner for Wasmtime](https://bytecodealliance.org/articles/inliner).
- [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) and Zig's `ReleaseSafe`: the profile kept apart from optimization.
