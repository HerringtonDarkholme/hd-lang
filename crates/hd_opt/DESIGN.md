# Optimization Pipelines By Target And Level (#162)

Status: one linear-memory code generator; the code and the spec win.

Optimizations run as passes in a pipeline chosen by (target, level), not
as branches inside collection. `hd_opt` holds the passes; `hd_mono`
collects instances and applies plans by generic rules. Scalar code generation
and linear-memory layouts are shared by all engines.
Every build knows its target engine.

## 1. Crates And Boundaries

### 1.1 Who owns what

| Crate | Owns | Never |
| --- | --- | --- |
| `hd_mono` | Collection: the worklist, instance keys (`known_key` included), selection, vtables, witnesses, `Collected`. `hd_mono::plan` holds what collection reads: `BodyPlan`, `Source` and the `Planner` trait (§2.2). Applying a plan is generic | Deciding *whether* to specialize or devirtualize; pass names; size or depth policy beyond its own instantiation limits |
| `hd_opt` | The pass manager (`passes.rs`: `PassSpec`, `FactId`, gates, `DEV`, `OPTIMIZED`, `pipeline`, `validate`), the body passes, `ValueFlow` (`value_flow.rs`), `PipelinePlanner` (`planner.rs`), which implements `Planner`, the inliner (`inline.rs`), which reads the program through `InlineEnv`, and the mutation scan (`whole.rs`), which reads the backend's layout through `ObjectLayout` | Creating instances, emitting Wasm, choosing layouts |
| `hd_wasm` | Emission and link with shared scalar lowering (§4). It reads `Collected` targets (`KnownClosure` and the rest) | Reading pass names or the pipeline |
| `hd_run_wasmtime` | Engine options per level: `EngineConfig::pipeline(level)` gives Cranelift `None` or `Speed` | Code keys |
| `hd_driver` | Wiring: it picks (target, level), builds the planner, hashes pass content into the `pipeline` key part (`hd_driver::pipeline`), and passes the planner to collection | Policy |
| `hd_base` | `EngineTarget { V8, Wasmtime, Browser }` and `OptLevel { Dev, Optimized }`, next to `BuildProfile` | Tables |

`EngineTarget` is not the output format (scalar Wasm), which stays in the
toolchain key. Every target emits standard scalar Wasm that every engine runs;
a target only tunes speed.

### 1.2 Dependency direction

```text
hd_base <- hd_tir <- hd_mono (collection + plan types)
                        ^   ^
                        |   +-- hd_wasm (emission)
                        +------ hd_opt  (passes, pipelines; implements Planner)
hd_driver -> hd_opt, hd_wasm, hd_mono
```

`hd_opt` depends on `hd_mono`, not the reverse: collection defines the
interface it consumes, and the driver hands it a `&dyn Planner`. `hd_wasm`
and `hd_opt` never depend on each other. Module-level (link) passes work
on `hd_wasm`'s module form, so their bodies stay in `hd_wasm` as link
options, and the pipeline table only selects them.

Implementation differs: `hd_wasm::build` takes a `release` bool from the
build profile (`hd_driver` passes `build_profile == Release`), and the
pipeline's link pass names are only hashed; not judged, since
crates/hd_mono/DESIGN.md §13.10 ties the `hd.names` section to the profile.

### 1.3 How instances flow

```text
TIR bodies ──► body-unit passes (hd_opt, per generic body)
                 │ BodyPlan, memoized in collection by (def, sub-body type)
                 ▼
collection (hd_mono): resolves each BodyPlan entry against the instance
                 being scanned → Target::KnownClosure, specialized
                 instances, carried known lists
                 ▼
emission (hd_wasm) reads Collected
                 ▼
link (hd_wasm)
```

The **body unit** exists for decisions that change the instance set: such
a decision must be known while collection runs, and collection is the only
place instances are made. `ValueFlow` reads only the body's own TIR, so it
runs once per body, not once per instance.

Planned, not built: instance-unit passes such as use counts, an inline
plan and escape analysis; the pass table declares none of them until
something runs it. Scalar replacement is built: `sroa` (`sroa.rs`, #2365,
#2366) runs on each instance body right after the inliner, before the
ownership passes. It forwards a reference bound once to a local's field
path to that path, spills such a local around a cold call that keeps its
address, and deletes the bindings left unused, so the storage pass gives
the local no slot and its fields are Wasm locals. After it, `known_ctor`
(`known_ctor.rs`, #2367) sends an inlined body's enum constructors
straight to the arms of the `match` that reads them (case of known
constructor), so a `for` over a user iterator keeps no tag; `narrow`
(`narrow.rs`, lane 394) stores only the parts of a value that may differ
from what its place holds, so a copy out of a list, map or field that is
changed and stored back writes the changed fields, as an in-place write
does, with no count on the parts it leaves; and
`prove::loop_loads` (`prove/loop_loads.rs`, #2368) hoists a load through
a reference out of a loop that writes no memory (the loan rules
`ref.excl.*` stand in for alias analysis) and drops a bounds guard a
dominating `i < n` decides. `summaries` is declared, and the
driver does that work: it owns bodies
callees first, in `inline::bottom_up`'s order, and records their release
summaries ([§9](#9-release-summaries)); the inliner
(`inline.rs`) runs before the ownership passes, outside the pass table;
`liveness` is declared, and suspension lowering does that work. No build
runs an instance pass.

## 2. The Pass Interface

### 2.1 Units and declarations

`PassSpec` has `name`, `version`, `reads` and `writes` (facts),
`gate` (summary bits),
`required_by`, `run` and `params`. `run` is `Run::Body(fn(&BodyCx,
&mut BodyFacts, &mut Fuel))` for a pass per generic body, before and
during collection, or the `Run::Instance` declaration marker for work
outside that planner. Only body passes carry callbacks. `BodyCx` holds the
body, its `DefId`, `&dyn ProgramEnv` and the
pass's knob values. `params` declares each knob with its inclusive range;
the pipeline gives the values, and both are hashed (§3.3).

| Fact | Written by | Read by | Content |
| --- | --- | --- | --- |
| `ValueFlow` | `value_flow` | the two below | where each value is made, which parameters each sub-body calls |
| `KnownCallees` | `devirt_known` (A1) | collection | per `CallValue` whose callee is made in its own sub-body: `Source::Made(inst)` |
| `ClosureSpec` | `closure_spec` (A2) | collection | per `Call` of an item: each argument's source; per `Closure`: the parameters its sub-body calls; per `CallValue` of a parameter: `Source::Param(p)`; as a callee: `spec_params`, the parameters it calls, or none when the body is over `max_insts`, an intrinsic, suspends, or calls no parameter |

### 2.2 What collection consumes

`hd_mono::plan` defines `Source { Made(u32), Param(u32) }` (an
instruction, or an item parameter), `BodyPlan { direct, spec_args, carry,
spec_params }`, and `Planner { plan(def, body, env) -> Option<Arc<BodyPlan>>,
spec_depth() }`. `PipelinePlanner::plan` runs each body pass whose gate the
body passes and merges `KnownCallees` and the `Param` calls into `direct`.
A pass out of fuel leaves the body unplanned, which is plain code.

Collection applies a plan with rules that name no pass:

1. **Direct calls.** At a `CallValue` with `Made(m)`: if `calls[m]` is
   `Target::Closure(k)`, record `Target::KnownClosure(k)`. With
   `Param(p)` in the instance's own sub-body: if its known list has `p`,
   record that key (`hd_mono`'s `direct_calls`).
2. **Specialization.** At a `Call` whose callee's plan has `spec_params`:
   for each marked parameter, resolve the caller's `Source` (a `Made`
   through `calls`, a `Param` through the known list). A `Param` outside
   the instance's own sub-body skips the call. Collection checks that
   each value's type equals the parameter's (soundness, not policy),
   applies `spec_depth`, and pushes the specialized instance
   (`copy_target`).
3. **Carrying.** At a `Closure` of a specialized instance: carry the known
   entries whose parameter the plan lists for it, inside the own sub-body
   only.

The dev pipeline has no body pass, so its planner returns `None` and
collection does no plan work: `Counters::body_passes` is 0 in dev, since
the dev planner has no pass (`only_the_optimized_pipeline_has_body_passes`
in `planner.rs`). A new body pass that decides the same kinds
of things reuses these rules; a new kind becomes a new generic rule in
`hd_mono::plan`.

Planned, not built: one counter where rules 1 to 3 apply, giving
docs/compiler/tiering.md §4.3's `HD_OPT_BISECT` for every body-unit
decision.

### 2.3 Caching and incremental cost

- **The rule (docs/compiler/tiering.md §6.4).** A pass's output must
  follow from what the code key covers, or its effect must be hashed into
  `callee_reps`. A body plan reads the body's TIR (covered by the TIR
  hash) and the pass knobs (covered by the pipeline hash). The one
  cross-body read is the callee's `spec_params` at the caller; its effect
  is the copy's instance key (`known_key`), which `hash_target` hashes
  into the caller's `callee_reps`. A `KnownClosure` follows from the
  instance's own TIR, arguments and known list, all in its code key.
- **No cache entry.** Plans are memoized per run, not stored. The passes
  are linear in instructions and locals, an estimated 1 to 5 ms for a
  10k-line application, against about 640 ms of Cranelift. A disk entry is
  not worth it until a body pass costs more than about 10% of collection.
- **Per edit.** An edited body re-plans in microseconds. Callers re-emit
  only if a copy decision changed, because the copy's key moved.
- **Versions.** A pass `version` bump or a knob change misses only the
  pipelines that hold that pass.

## 3. Pipelines Keyed By (Target, Level)

### 3.1 The table

`hd_opt::passes::pipeline(target, level)` is a total `match`. V8 and the
browser use the two rows below; wasmtime uses `DEV_WASMTIME` and
`OPTIMIZED_WASMTIME`, the same rows with the link pass `inline_counts`
added, which emits the count fast paths inline
(`crates/hd_wasm/DESIGN.md` §23.30, #644). Each column is data in
the crate that reads it.

| Level | Passes (`tir`) | Link passes | Knobs | Engine |
| --- | --- | --- | --- | --- |
| `DEV` | `liveness` | none (wasmtime: `inline_counts`) | none | V8 tiers by itself; Cranelift `None` |
| `OPTIMIZED` | `value_flow`, `const_fold`, `sroa`, `devirt_known`, `closure_spec`, `summaries`, `arg_promote`, `liveness` | none (wasmtime: `inline_counts`) | `closure_spec`: `max_insts` 64, `max_depth` 2 (§8) | Cranelift `Speed` |

Code generation is shared by every target (§4), except that inlining:
Cranelift does not inline the small count helpers, while V8 does and ran
the inline form 4 to 6 per cent slower. Dev runs no A1 or A2 on any
target: specialization and devirtualization run in the optimized pipeline
only (docs/compiler/tiering.md §3.1 and §7.1). A target whose measured best
values differ would get its own `Pipeline` static.

### 3.2 Validation

The table is validated once per process (`hd_driver::pipeline`) and in
unit tests:

1. The table is total: the `match` has no wildcard, so a new target or
   level does not compile without a row.
2. `validate`: each fact is read only after a pass writes it, every
   non-optional pass is present, a body pass reads only body facts, and
   only body passes write them.
3. `check_knobs`: every knob belongs to a pass present, lies within its
   declared range, and every declared knob has exactly one value.
4. `check_distinct`: two rows have equal keys exactly when their passes,
   knobs are equal.

### 3.3 Hashing

`pipeline = H(pass hash)` (`hd_driver::pipeline::content_key`). The hash
covers pass names, knobs and order, never the engine target name. It is
part of the program's cache key.

## 4. Shared Code Generation

All engine targets use the same scalar functions, linear-memory layouts
and function-table closure calls in `hd_wasm`. There is no GC
lowering profile. Equal optimization passes and knobs share pipeline keys
across engines; changing a pass or knob changes the key.

## 5. How The Target Reaches Each Build Path

`Packages` and `Run` carry `target: EngineTarget` and `level: OptLevel`;
`build_profile` stays separate (docs/compiler/tiering.md §5.3: profile and
pipeline are different things). `Output` reports the target and level a
build used.

| Path | Target | Level |
| --- | --- | --- |
| `hd run`, `hd FILE`, standard input, `hd test`, `hd build` | the run's engine (`--engine`, else `HD_ENGINE`, else Node): Node builds for `V8`, wasmtime for `Wasmtime`. `hd build --engine wasmtime` without the feature is refused with `hd run`'s message | `--release` |
| `hd FILE.wasm` | none: runs a prebuilt module | none |
| REPL | `Wasmtime` (the REPL is wasmtime-only) | dev |
| playground, web compiler (`hd_web`) | `Browser` | dev |
| `hd check`, `hd doc` | never emitted | none |
| conformance | per engine: Node builds for `V8`, wasmtime for `Wasmtime`; compare mode builds each runnable program once per target | `HD_CONFORMANCE_PIPELINE` |

`HD_CONFORMANCE_WASM_DIGEST=record|check` writes or checks the hash of
every module a runtime case runs, one file per target and pipeline, so a
refactor can prove its output byte-identical.

## 7. Decisions

1. `hd build` resolves its target like `hd run`'s engine and takes
   `--engine`. A mismatch costs speed, never correctness.
2. `Browser` makes the same choices as `V8` until a measurement on another
   browser engine shows otherwise.
3. Conformance compare mode builds once per engine's target, since a
   the targets can select different pass content. Every artifact still
   runs on every engine.
4. A knob or pass list may differ per target when the E8 rule says so
   (crates/hd_mono/DESIGN.md §12.8); today it does not.

## 8. Knob Measurements (Job e)

Measured on the runtime suite (`bench/runtime/progs`, six programs) with
`hd build --release`; V8 through `node host/run.ts`, and wasmtime. Only `closures` changes with the knobs; the other five emit
byte-identical Wasm in every variant.

| Variant, `closures` | V8 release | Wasmtime release | Closures Wasm (V8 / wasmtime) |
| --- | ---: | ---: | ---: |
| A2 off | 323 ms | 1152 ms | 7774 / 7776 B |
| 32/1 | 331 ms | 1020 ms | 7781 / 7776 B |
| 64/2 | 292 ms | 781 ms | 7786 / 7767 B |
| 128/2 | 289 ms | 781 ms | same Wasm as 64/2 |

The E8 rule (crates/hd_mono/DESIGN.md §12.8) keeps a budget only if it
buys at least 5% speed per 10% size. A2 at 64/2 buys -9.6% on V8 for
+12 B and -32% on wasmtime, so it stays on both. 128/2 emits the same
suite Wasm, so the larger budget buys nothing. 32/1 loses most of A2's
gain. So every target keeps `max_insts` 64 and `max_depth` 2, and the
table keeps one shared `OPTIMIZED` row. A test in `hd_driver::pipeline`
retunes one row and checks that only that row's key moves.

## 9. Release Summaries

Interprocedural facts are release only (owner, 2026-10-24, #702: "plan
interproc optimization, but it will be only enabled in release
pipeline"). Built 2026-10-25: per-instance summaries over the call
graph's SCCs, which tell a caller which arguments it may lend
(binary_trees 133 to 88 ms then). Further slices (trait-method meets,
escape facts for frame slots) measured no gain and were not merged
(#681 closed; numbers on #165). The design record is in
git history at 7ccbb4ea8, `docs/future-work/RELEASE_INTERPROC.md`.

- **What a summary says** (`hd_tir::own::Summary`): facts of a body's
  code, never of its signature, which type checking never reads. `kept`
  marks the parameters the body may keep past the call, and every
  parameter that holds a `Drop` value, whose hooks then run at the
  callee's exit as in a dev build (#2068); `borrows` the
  value parameters that may hold a count and that the body keeps none
  of, so a caller passes them borrowed with no count on either side
  (#1289); `returns` the parameter every result is, unchanged; `writes`
  whether the body may write memory its caller can reach. Parameters
  past 63 are always kept; a suspending body has no summary.
- **Where they are computed** (`hd_driver/src/own.rs`, `Summaries`).
  The driver owns bodies callees first. A recursive component's members
  borrow by a fixed point (`Env::component_borrows`, Lean 4's borrow
  inference): each starts borrowing every value parameter that may hold
  a count, and one a member keeps leaves the assumption until none does.
  Complete write effects per instance are known before the passes run
  over a component (`hd_tir::own::memory_effects`).
- **Who reads them.** A direct call and an impl call chosen statically
  read the callee's summary; a call through a bound, a trait value, a
  function value or a bang call keeps the declared convention. Every
  caller and the callee agree through one answer per instance and
  parameter, and the first answer read stays (`Summaries::read`).
- **Returned parameters** (#681). When `returns` names a lent
  parameter, the callee takes no count of its result, and the caller
  holds the result as a borrow of that argument; a stored or returned
  result gets its copy right after the call.
- **Caching and determinism.** The program's `link` key already covers
  every body's TIR, so summaries add no key. A summary is a function of
  the body and its callees' summaries, so the result does not depend on
  the order collection demands bodies. Dev computes and reads none, and
  its output is byte-identical without them.

# Calling Known Closures Directly (#53)

`devirt_known` (A1) calls a literal or once-bound known closure directly.
`closure_spec` (A2) specializes a higher-order callee on a known closure
argument. Both are passes in the optimized pipeline.

A closure value is a function-table index and an environment address.
An ordinary indirect call passes the environment then the written
arguments through `call_indirect`. A known call names the concrete code
function and passes the same environment directly. No target uses a GC
closure base, `call_ref`, or a target-specific code-field layout.

### 3.1 Option A2 in detail

- **Detection.** An argument is a known closure if its value is a
  `Closure` or an `ItemRef` made in the call's sub-body, or a parameter
  passed on unchanged that the instance knows.
- **The key.** An instance is `(item, sub, args)`; a specialized one adds
  a sorted list of `(param index, closure key)` (`known_key`). The closure
  key is an identity (item path, sub index, type arguments), not a body
  hash, so an edit to a literal's body re-emits only the literal's own
  instance, plus copies whose key moved.
- **Inside the copy.** A `CallValue` on a known parameter records
  `Target::KnownClosure(key)`. A `Closure` in the copy that captures the
  parameter pushes its sub-body instance with that capture known. The
  code ABI is unchanged, so suspending closures and context rows need
  nothing new.
- **Bounds.** Only a callee of at most `max_insts` (64) TIR instructions,
  not an intrinsic and not suspending, is specialized. A specialized
  instance requested from inside `max_depth` (2) levels of specialized
  instances uses an existing one or the plain one. The depth bound ends
  recursion that wraps its own parameter (`fn f(g): f(fn(x): g(x) + 1)`).
  Past a bound the call uses the plain instance, never an error. A
  recursive call passing the parameter on unchanged has the same key.
- **Caching.** A copy's code key covers the callee's TIR, the literal's
  key and the layouts. An edit to a higher-order function re-emits each
  of its copies: one per literal passed to it, fewer than inlining's.
