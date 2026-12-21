# Optimization Pipelines By Target And Level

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
| `hd_opt` | The pipelines (`passes.rs`: `Pipeline`, its `flags` and `Knobs`, `DEV`, `OPTIMIZED`, `pipeline`, `Pipeline::key`), `plan`, which runs the body passes and which `Pipeline` serves as `Planner`, `ValueFlow` (`value_flow.rs`), the inliner (`inline.rs`), which reads the program through `OptEnv`, and the mutation scan (`whole.rs`), which reads the backend's layout through `OptEnv` | Creating instances, emitting Wasm, choosing layouts |
| `hd_wasm` | Emission and link with shared scalar lowering (§4). It reads `Collected` targets (`KnownClosure` and the rest) | Reading pass names or the pipeline |
| `hd_run_wasmtime` | Engine options per level: `EngineConfig::pipeline(level)` gives Cranelift `None` or `Speed` | |
| `hd_driver` | Wiring: it picks (target, level), puts the pipeline's key into the `pipeline` key part, reads its flags, and passes it to collection as the planner | Policy |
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
and `hd_opt` never depend on each other. The driver passes the profile's
`release` bit, the pipeline's `optimized` bit and selected link options
through `hd_wasm::Input`; module-level rewrites stay in `hd_wasm`.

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

Scalar replacement, `sroa` (`sroa.rs`), runs on each instance body right after the inliner, before the
ownership passes. It forwards a reference bound once to a local's field
path to that path, spills such a local around a cold call that keeps its
address, and deletes the bindings left unused, so the storage pass gives
the local no slot and its fields are Wasm locals. After it, `known_ctor`
(`known_ctor.rs`) sends an inlined body's enum constructors
straight to the arms of the `match` that reads them (case of known
constructor), so a `for` over a user iterator keeps no tag; and
`prove::loop_loads` (`prove/loop_loads.rs`) hoists a load through
a reference out of a loop that writes no memory (the loan rules
`ref.excl.*` stand in for alias analysis). Under the `SUMMARIES` flag the driver owns
bodies callees first, in `inline::bottom_up`'s order, and records their
release summaries ([§9](#9-release-summaries)); the inliner (`inline.rs`)
runs before the ownership passes. Suspension lowering does liveness in
every pipeline, so no flag names it.

## 2. The Pass Interface

### 2.1 The body passes

`plan(def, body, env, knobs)` runs three passes over one generic body,
before and during collection, in order, and writes their decisions
straight into one `hd_mono::plan::BodyPlan`. A body that calls nothing
skips them.

| Pass | Runs when | Decides |
| --- | --- | --- |
| `value_flow` | the body calls | where each value is made, which parameters each sub-body calls (`ValueFlow`), for the two below |
| `devirt_known` (A1) | the body calls a value | per `CallValue` whose callee is made in its own sub-body: `Source::Made(inst)`, into `direct` |
| `closure_spec` (A2) | the body calls | per `Call` of an item: each argument's source (`spec_args`); per `Closure`: the parameters its sub-body calls (`carry`); per `CallValue` of a parameter: `Source::Param(p)`, into `direct`; as a callee: `spec_params`, the parameters it calls, or none when the body is over `max_insts`, an intrinsic, suspends, or calls no parameter |

### 2.2 What collection consumes

`hd_mono::plan` defines `Source { Made(u32), Param(u32) }` (an
instruction, or an item parameter), `BodyPlan { direct, spec_args, carry,
spec_params }`, and `Planner { plan(def, body, env) -> Option<Arc<BodyPlan>>,
spec_depth() }`. `Pipeline` is the `Planner`: when its `PLAN` flag is
set it calls `plan`, which sorts `direct` by instruction. A pass out of
fuel leaves the body unplanned, which is plain code.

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

The dev pipeline does not plan, so it returns `None` and collection does
no plan work (`only_the_optimized_pipelines_plan` in `passes.rs`). A new
body pass that decides the same kinds
of things reuses these rules; a new kind becomes a new generic rule in
`hd_mono::plan`.

### 2.3 Caching and incremental cost

- **The rule (docs/compiler/tiering.md §6.4).** A pass's output must
  follow from the body's TIR and arguments, or its effect must be hashed into
  `callee_reps`. A body plan reads the body's TIR (covered by the TIR
  hash) and the pass knobs (covered by the pipeline hash). The one
  cross-body read is the callee's `spec_params` at the caller; its effect
  is the copy's instance key (`known_key`), which `hash_target` hashes
  into the caller's `callee_reps`. A `KnownClosure` follows from the
  instance's own TIR, arguments and known list.
- **No cache entry.** Plans are memoized per run, not stored. The passes
  are linear in instructions and locals, an estimated 1 to 5 ms for a
  10k-line application, against about 640 ms of Cranelift. A disk entry is
  not worth it until a body pass costs more than about 10% of collection.
- **Versions.** A change to what the passes decide bumps
  `passes::VERSION`, which misses every optimized pipeline; a knob or
  flag change misses only the pipelines that hold it.

## 3. Pipelines Keyed By (Target, Level)

### 3.1 The table

`hd_opt::passes::pipeline(target, level)` is a total `match`, so a new
target or level does not compile without a row. V8 and the browser use
the two rows below; wasmtime uses `DEV_WASMTIME` and
`OPTIMIZED_WASMTIME`, the same rows with the `INLINE_COUNTS` flag, which
emits the count fast paths inline (`crates/hd_wasm/DESIGN.md` §23.30).
Wasmtime limits `cold_spill` to an unconditional loop with one
candidate root among sibling loops. It keeps the address if a loop
using that root makes another returning call, excluding intrinsics.
The fields would compete for callee-saved registers across the call
and the epoch check on the back edge. Siblings can leave their results
live together. A conditional loop could skip the work that would repay
the frame setup. The optimized wasmtime row
also divides by a constant with `MUL_DIVIDE` and inlines readers
of lent local places and functions taking shared inputs with `LOCAL_READERS` (`docs/compiler/tir-v2.md`,
"The inliner"), and writes a float times 2.0 of a
local's value as an add with `DOUBLE_ADD` (#2934), all of which V8 ran
slower.

| Level | Flags | Knobs | Engine |
| --- | --- | --- | --- |
| `DEV` | none (wasmtime: `INLINE_COUNTS`) | none | V8 tiers by itself; Cranelift `None` |
| `OPTIMIZED` | `PLAN`, `CONST_FOLD`, `SROA`, `KNOWN_CTOR`, `SUMMARIES`, `ARG_PROMOTE`, `SELECT` (§10), `RELEASE_PROOFS`, `TAIL_CALLS`, `FACT_PROOFS`, `EMIT_OPTIMIZED` (wasmtime: and `INLINE_COUNTS`, `MUL_DIVIDE`, `LOCAL_READERS`, `DOUBLE_ADD`) | `max_insts` 64, `max_depth` 2 (§8), `cold_spill` | Cranelift `Speed` |

Code generation is shared by every target (§4), except that inlining:
Cranelift does not inline the small count helpers, while V8 does and ran
the inline form 4 to 6 per cent slower. Dev runs no A1 or A2 on any
target: specialization and devirtualization run in the optimized pipeline
only (docs/compiler/tiering.md §3.1 and §7.1). A target whose measured best
values differ would get its own `Pipeline` static.

### 3.2 The key

`Pipeline::key` hashes `passes::VERSION`, the flags and the knobs, never
the name or the engine target, so rows of equal content share every
cache entry (`equal_content_shares_a_key`).

The steps from checked TIR to emitted code are one ordered table,
`steps::STEPS` (#3300). Each row names its origin (instance, inliner,
cleanup, inliner site, ownership, collection, link), the inputs that gate
it, the inputs its output reads, and the body facts that make it worth
running. A build reads a gate input only through `steps::Gates`, by
step: `Gates::runs`, `runs_on` with the body's facts, and `reads`, which
checks in debug builds that the row declares the input. The level only
picks the pipeline: no step reads it.

`Gates::key` hashes the whole table and every input: the flags, the
knobs, the build profile, a checked build and the owned verifier. It is
in every owned body, unit and program key. So a new input is a `Gates`
field or a flag, and a new, moved or regated step changes the table;
both change the key. The test `gate_flip` builds once per gate flipped
in one store and asserts a miss and a cold build's module.

rustc's queries and Zig's InternPool key a result by the inputs it read,
recorded as it runs, and validate them one by one. Here each row
declares its reads instead, and the key holds every input of every step,
not only the steps that ran: one key per build, no per-step recording.
The table orders the steps and gates them; the control flow between
them stays in code (docs/compiler/tiering.md §6.2).

The link's cleanup of emitted Wasm bodies is a sub-table,
`steps::phases::PHASES` (#3299), hashed into the same key. Each phase
names its segment (the per-function segments of the link's memo, then
sharing locals, lowering, the final rewrites and tail calls), its gate,
the phases its change triggers and how many rounds it runs. It also
names the body properties it requires, forbids, establishes and clears:
`MARKERS_EXPANDED`, `COALESCED`, `WIDE_LOWERED`, `BULK_LOWERED` and
`FINAL`, after LLVM's MachineFunctionProperties. `phases::order`
simulates a build's gated rows and refuses an order that runs a phase
without what it requires. The segments run their phases from the table.
In a debug or checked build (`Gates::verifies`), `hd_wasm::verify`
checks each body at `Module::define` and after every phase. It checks
stack heights by the Wasm validation algorithm, that no emission marker
is left, local indices, and the properties established so far.

Binaryen's `--validate` and Cranelift's `enable_verifier` run a full
typed validator after each pass. The verifier here differs in three
ways:

- Its properties come from the table's order, computed once per build,
  not from flags each pass sets.
- It checks heights, not value types.
- A call of a function not yet defined leaves the rest of its frame
  unchecked, as code after an unconditional branch is.

A release build runs no verifier.

## 4. Shared Code Generation

All engine targets use the same scalar functions, linear-memory layouts
and function-table closure calls in `hd_wasm`. There is no GC
lowering profile. Equal optimization passes and knobs share pipeline keys
across engines; changing a pass or knob changes the key.

## 5. How The Target Reaches Each Build Path

`Packages` carries `target: EngineTarget` and `level: OptLevel`, which
pick the pipeline; `Run` keeps only its `Gates` (§3.2). `build_profile`
stays separate (docs/compiler/tiering.md §5.3: profile and pipeline are
different things). `Output` reports the target and level a build used.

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
   (crates/hd_mono/DESIGN.md §12.8); only wasmtime's `INLINE_COUNTS`,
   `MUL_DIVIDE`, `LOCAL_READERS`, `DOUBLE_ADD` and
   `cold_spill` differ.

## 8. Inline Budget

Every target uses `max_insts` 64 and `max_depth` 2, in one shared
`OPTIMIZED` row. On `closures`, the only runtime program the knobs change,
64/2 passes the E8 rule (crates/hd_mono/DESIGN.md §12.8: at least 5% speed
per 10% size): -9.6% on V8 and -32% on wasmtime for +12 B. 128/2 emits the
same Wasm; 32/1 loses most of the gain. A test in `hd_driver::pipeline`
retunes one row and checks that only that row's key moves.

## 9. Release Summaries

Interprocedural facts are release only (owner: "plan
interproc optimization, but it will be only enabled in release
pipeline"). Per-instance summaries over the call graph's SCCs tell a
caller which arguments it may lend. Trait-method meets and escape facts
for frame slots measured no gain.

- **What a summary says** (`hd_tir::own::Summary`): facts of a body's
  code, never of its signature, which type checking never reads. `kept`
  marks the parameters the body may keep past the call, and every
  parameter that holds a `Drop` value, whose hooks then run at the
  callee's exit as in a dev build; `borrows` the
  value parameters that may hold a count and that the body keeps none
  of, so a caller passes them borrowed with no count on either side;
  `returns` the parameter every result is, unchanged; `writes`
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
- **Returned parameters**. When `returns` names a lent
  parameter, the callee takes no count of its result, and the caller
  holds the result as a borrow of that argument; a stored or returned
  result gets its copy right after the call.
- **Caching and determinism.** The program's `link` key already covers
  every body's TIR, so summaries add no key. A summary is a function of
  the body and its callees' summaries, so the result does not depend on
  the order collection demands bodies. Dev computes and reads none, and
  its output is byte-identical without them.

## 10. Conditional Updates As Selects

`if c: n += k` in a counting loop branches on every iteration, and
Cranelift keeps the branch, which mispredicts on irregular data: sieve's
count loop runs 20% faster as `.cwasm` when it adds the flag (#2936).
`hd_opt::select` (the `SELECT` flag) rewrites each owned body after the
bounds proofs, which read a conditional step as written:

- **A conditional update**: one arm `n = n op v`, the other empty, where
  `n` is an integer local that lives in Wasm locals, the arm otherwise
  only reads locals, and `op` has a right identity `e` (`+ - | ^ << >>`:
  0, `*`: 1, `&`: all ones). It becomes `n = n op select(c, v, e)`.
- **A two-way value**: `if c: a else: b` of a scalar type whose arms only
  read locals becomes `select(c, a, b)`.

The reference is LLVM: SimplifyCFG's `FoldTwoEntryPHINode` speculates
the arms into `select(c, n op v, n)`, InstCombine's `foldSelectIntoOp`
moves the select into the operand, and `select c, 1, 0` becomes
`zext c`. hd differs in three ways. It speculates nothing but reads of
locals, which cost nothing and never panic, where LLVM speculates up to
a cost threshold; so an arm with a call, an element or field read, a
division or a second statement keeps its branch, and no cap is needed.
It does it in one step on the tree-shaped TIR, where the arm is a block.
And an operator a checked build checks (`+ - * << >>`) qualifies only in
the release profile, where it wraps: in a checked build `n + select(c,
v, 0)` would still panic at the same iteration, but it would pay the
check on every iteration instead of only on the taken ones. The
condition is evaluated before the `If` in both forms, so, as in LLVM, it
may be anything, a call or a checked element read among them
(langarena-life's neighbour count reads two elements in its condition).

The backend only lowers: a scalar `select` of an integer's 1 and 0 is
the condition zero-extended, of 0 and 1 its negation, anything else
Wasm's `select`, which Cranelift lowers to a conditional move.

Cost: one pass over the tags; per `If`, its arms' members, each
instruction in at most one arm; a binary search of the storage rows per
update; one rebuild of each touched block record and one renumbering.
Linear in the body (`every_update_becomes_a_select_and_the_work_is_linear`).

# Calling Known Closures Directly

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
