# Optimization Pipelines By Target And Level

Optimizations run as passes in a pipeline chosen by (target, level), not
as branches inside collection. `selfhost/src/opt` holds the passes; `selfhost/src/mono`
collects instances and applies plans by generic rules. Scalar code generation
and linear-memory layouts are shared by all engines.
Every build knows its target engine.

## 1. Crates And Boundaries

### 1.1 Who owns what

| Crate | Owns | Never |
| --- | --- | --- |
| `selfhost/src/mono` | Collection: the worklist, instance keys (`known_key` included), selection, vtables, witnesses, `Collected`. `pkg.mono.plan` holds what collection reads: `BodyPlan`, `Source` and the `Planner` trait (§2.2). Applying a plan is generic | Deciding *whether* to specialize or devirtualize; pass names; size or depth policy beyond its own instantiation limits |
| `selfhost/src/opt` | The pipelines (`pipeline.hd`: `Pipeline`, its flags and `Knobs`, and `pipeline`, which picks one). `pkg.opt.pipeline.plan`, which runs the body passes, and `ValueFlow` (`pkg.opt.value_flow`). The inliner's policy is `selfhost/src/inline/policy.hd` | Creating instances, emitting Wasm, choosing layouts |
| `selfhost/src/emit`, `selfhost/src/link` | Emission and link with shared scalar lowering (§4). It reads `Collected` targets (`KnownClosure` and the rest) | Reading pass names or the pipeline |
| `selfhost/src/driver`, `selfhost/src/program` | Wiring: they tell the stage the engine, the level and the profile, and key bodies by them (`Gates`), a dev build's without the engine, which changes only its link | Policy |
| `hd_base` | `EngineTarget { V8, Native, Browser }` and `OptLevel { Dev, Optimized }`, next to `BuildProfile` | Tables |

`EngineTarget` is not the output format (scalar Wasm), which stays in the
toolchain key. Every target emits standard scalar Wasm that every engine runs;
a target only tunes speed. A module that no other engine gets (`hd run`, `hd
test`, the REPL and a `.native` image on `native`) may also use what only `native`
has (`WasmFeatures`): wide arithmetic, and functions in hd's low-level IR
(`selfhost/src/low`), which become QBE's input without Wasm's instructions.

### 1.2 Dependency direction

`selfhost/src/opt` names, configures and runs the passes; collection defines the interface they consume and hands them a `*dyn
Planner`. The driver passes the profile's `release` bit, the pipeline's
`optimized` bit and selected link options; module-level rewrites stay in the
linker (`selfhost/src/wasm_opt`).

### 1.3 How instances flow

```text
TIR bodies ──► body-unit passes (selfhost/src/opt, per generic body)
                 │ BodyPlan, memoized in collection by (def, sub-body type)
                 ▼
collection (selfhost/src/mono): resolves each BodyPlan entry against the instance
                 being scanned → Target::KnownClosure, specialized
                 instances, carried known lists
                 ▼
emission (selfhost/src/emit) reads Collected
                 ▼
link (selfhost/src/link)
```

The **body unit** exists for decisions that change the instance set: such
a decision must be known while collection runs, and collection is the only
place instances are made. `ValueFlow` reads only the body's own TIR, so it
runs once per body, not once per instance.

Scalar replacement, `sroa` (`selfhost/src/opt/sroa.hd`), runs on each instance body right after the inliner, before the
ownership passes. It forwards a reference bound once to a local's field
path to that path, spills such a local around a cold call that keeps its
address, and deletes the bindings left unused, so the storage pass gives
the local no slot and its fields are Wasm locals. After it, `known_ctor`
(`pkg.opt.known_ctor`) sends an inlined body's enum constructors
straight to the arms of the `match` that reads them (case of known
constructor), so a `for` over a user iterator keeps no tag;
`pkg.opt.always_some` makes a call that always gives `.Some` that
constructor, by the range of its argument: `partial_cmp` of integers, and the
character of a byte, so a `for` over a text's characters tests none;
`pkg.opt.three_way` makes a comparison whose `Ordering` is only tested the
comparisons that the tests ask for (LLVM's fold of `llvm.scmp` with a tested
result), so the `a < b` of generic code, a call of `partial_cmp` and a test
for `.Less`, is the machine's `a < b` for every later step.
`known_variant` (`pkg.opt.known_variant`) folds each tag test, comparison and
bounds check that a dominating test decides. It runs on an instance and also on
the copy of a callee that the inliner prices, as LLVM prices a callee its
function passes have already simplified: a small method that tests its index
before each read pays for no check. Then
`pkg.opt.prove.loop_loads` (in the optimizer stage, after the ownership passes) hoists a load through
a reference out of a loop whose writes cannot reach it: any write leaves
what a `&T` parameter refers to alone, and `pkg.opt.prove.writes` tells
which leave a `&mut` one's fields (the loan rules `ref.excl.*` stand in
for alias analysis). A load that a check of an innermost loop guards, such as
the row `a[i]` of `a[i][k]`, runs in the loop's first trip, which
`pkg.opt.prove.peel` takes out in front of it. `pkg.opt.prove.fill` puts
one fill in front of a loop that only appends a value whose bytes are all
equal, for the trips that the list's room covers. In a loop whose test
is `size - at >= K`, `pkg.opt.prove.rooms` shows that `at` never passes the
length, so `pkg.opt.prove.table` clears the checks of the vector loads and
stores within the `K` items from it. `pkg.opt.prove.narrow` has a
loop whose test is `i < n` run only to the least of `n` and the lengths that it
checks `i` or `i + 1` against, with no check in it; where it ends below `n`, the
check that failed panics. `pkg.opt.prove.vectorize` then puts a vector loop
in front of an innermost loop over the elements of lists or the bytes of a
text, for as long as 16 trips are left below every bound: a sum of integers, a
count, a `&`, `|` or `^`, a search for an element, a comparison of two lists, or
elements computed into another list. `pkg.opt.prove.lanes` reads one trip and
refuses a loop whose trips could meet or panic: a stored element that a later
trip reads, two lists that `pkg.opt.prove.writes` cannot tell apart, a store
under a condition, a division, an unproven sum in a build that checks sums, a
sum of floats, or a way out that is likely after a few trips. The loop itself
stays as it was behind the vector loop and finishes the last trips, the one
that finds its element and the one that panics, as LLVM's `LoopVectorize` keeps
a scalar remainder. By the facts of `narrow`, `pkg.opt.prove.decided` drops a
comparison that an earlier one of the same two values or places decides. Under the `F_SUMMARIES` flag the walk owns
bodies callees first, in `pkg.program.walk`'s order, and records their
release summaries ([§9](#9-release-summaries)); the inliner (`selfhost/src/inline`)
runs before the ownership passes. Suspension lowering does liveness in
every pipeline, so no flag names it.

## 2. The Pass Interface

### 2.1 The body passes

`plan(def, body, env, knobs)` runs three passes over one generic body,
before and during collection, in order, and writes their decisions
straight into one `pkg.mono.plan.BodyPlan`. A body that calls nothing
skips them.

| Pass | Runs when | Decides |
| --- | --- | --- |
| `value_flow` | the body calls | where each value is made, which parameters each sub-body calls (`ValueFlow`), for the two below |
| `devirt_known` (A1) | the body calls a value | per `CallValue` whose callee is made in its own sub-body: `Source::Made(inst)`, into `direct` |
| `closure_spec` (A2) | the body calls | per `Call` of an item: each argument's source (`spec_args`); per `Closure`: the parameters its sub-body calls (`carry`); per `CallValue` of a parameter: `Source::Param(p)`, into `direct`; as a callee: `spec_params`, the parameters it calls, or none when the body is over `max_insts`, an intrinsic, suspends, or calls no parameter |

### 2.2 What collection consumes

`pkg.mono.plan` defines `Source { Made(u32), Param(u32) }` (an
instruction, or an item parameter), `BodyPlan { direct, spec_args, carry,
spec_params }`, and `Planner { plan(def, body, env) -> Option<Arc<BodyPlan>>,
spec_depth() }`. `Pipeline` is the `Planner`: when its `PLAN` flag is
set it calls `plan`, which sorts `direct` by instruction. A pass out of
fuel leaves the body unplanned, which is plain code.

Collection applies a plan with rules that name no pass:

1. **Direct calls.** At a `CallValue` with `Made(m)`: if `calls[m]` is
   `Target::Closure(k)`, record `Target::KnownClosure(k)`. With
   `Param(p)` in the instance's own sub-body: if its known list has `p`,
   record that key (`pkg.mono`'s `direct_calls`).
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
no plan work ("specializes only in the optimized pipelines" in `pipeline.hd`). A new
body pass that decides the same kinds
of things reuses these rules; a new kind becomes a new generic rule in
`pkg.mono.plan`.

### 2.3 Caching and incremental cost

- **The rule (docs/compiler/tiering.md §6.4).** A pass's output must
  follow from the body's TIR and arguments, or its effect must be hashed into
  the caller's key. A body plan reads the body's TIR (covered by the TIR
  hash) and the pass knobs (covered by the toolchain key and the gates). The one
  cross-body read is the callee's `spec_params` at the caller; its effect
  is the copy's instance key (`known_key`), which is hashed
  into the caller's key. A `KnownClosure` follows from the
  instance's own TIR, arguments and known list.
- **No cache entry.** Plans are memoized per run, not stored: the passes
  are linear in instructions and locals, small beside code generation.
- **Versions.** The passes and the pipelines are code of the stage, which the
  toolchain key covers, so a change to either misses every entry.

## 3. Pipelines Keyed By (Target, Level)

### 3.1 The table

`pipeline(native, optimized)` of `selfhost/src/opt/pipeline.hd` picks the row.
V8 and the browser use the two rows below; `native` uses the same rows with the
`INLINE_COUNTS` flag, which emits the count fast paths inline (`docs/compiler/wasm.md` §23.30).
The engine `native` limits `cold_spill` to an unconditional loop with one
candidate root among sibling loops. It keeps the address if a loop
using that root makes another returning call, excluding intrinsics.
The fields would compete for callee-saved registers across the call
and the epoch check on the back edge. Siblings can leave their results
live together. A conditional loop could skip the work that would repay
the frame setup. The optimized `native` row
also inlines readers
of lent local places and functions taking shared inputs with `LOCAL_READERS` (`docs/compiler/tir-v2.md`,
"The inliner"), and writes a float times 2.0 of a
local's value as an add with `DOUBLE_ADD`, all of which V8 runs
slower. The optimized V8 row has `REENTER`, which moves a loop that would
stay in Liftoff's code into a function that V8 can enter again
(`docs/compiler/wasm.md` §23.45); `native` compiles once.

The flags are the `F_` constants of `selfhost/src/opt/pipeline.hd`, written
here without that prefix.

| Level | Flags | Knobs | Engine |
| --- | --- | --- | --- |
| dev | none (`native`: `INLINE_COUNTS`) | none | V8 tiers by itself; QBE |
| optimized | `PLAN`, `CONST_FOLD`, `SROA`, `KNOWN_CTOR`, `SUMMARIES`, `ARG_PROMOTE`, `SELECT` (§10), `MUL_DIVIDE`, `RELEASE_PROOFS`, `TAIL_CALLS`, `FACT_PROOFS`, `EMIT_OPTIMIZED` (V8: and `REENTER`; `native`: and `INLINE_COUNTS`, `LOCAL_READERS`, `DOUBLE_ADD`) | `max_insts` 64, `max_depth` 2 (§8), `cold_spill` | the same |

Code generation is shared by every target (§4), except that inlining:
`native` runs the inline form of the count helpers faster than a call of
them, while V8 inlines them itself and runs the inline form slower. Dev runs no A1 or A2 on any
target: specialization and devirtualization run in the optimized pipeline
only (docs/compiler/tiering.md §3.1 and §7.1).

### 3.2 The key

The gates' key (`crates/hd_driver/src/lib.rs`, `Gates`) holds what picks the row: whether
the engine is `native`, and the level; then the profile, a checked build and the
owned verifier. V8 and the browser share every cache entry.

The steps from checked TIR to emitted code are one ordered table in hd,
`selfhost/src/opt/steps.hd`. Each row names its origin (instance, inliner,
cleanup, inliner site, ownership, collection, link), the inputs that gate
it, the inputs its output reads, and the body facts that make it worth
running. The driver and the link read a gate input only through
`steps::Gates`. The level only picks the pipeline: no step reads it.

`Gates::key` hashes every input: the flags, the knobs, the build profile,
a checked build and the owned verifier. It is in every owned body, unit
and program key. The table itself is code, so the store's toolchain key
covers it, and a new, moved or regated step changes that key. The test
`gate_flip` builds once per gate flipped in one store and asserts a miss
and a cold build's module.

rustc's queries and Zig's InternPool key a result by the inputs it read,
recorded as it runs, and validate them one by one. Here each row
declares its reads instead, and the key holds every input of every step,
not only the steps that ran: one key per build, no per-step recording.
The table orders the steps and gates them; the control flow between
them stays in code (docs/compiler/tiering.md §6.2).

The link's cleanup of emitted Wasm bodies is `selfhost/src/wasm_opt`
(docs/compiler/wasm.md §23.45), whose `module.hd` holds the order of its
passes. The link's request carries the flags that it reads:
`EMIT_OPTIMIZED`, `INLINE_COUNTS`, `DOUBLE_ADD` and `REENTER`.

## 4. Shared Code Generation

All engine targets use the same scalar functions, linear-memory layouts
and function-table closure calls in `selfhost/src/emit`. There is no GC
lowering profile. Equal optimization passes and knobs share pipeline keys
across engines; changing a pass or knob changes the key.

## 5. How The Target Reaches Each Build Path

`Packages` carries `target: EngineTarget` and `level: OptLevel`, which
pick the pipeline; `Run` keeps only its `Gates` (§3.2). `build_profile`
stays separate (docs/compiler/tiering.md §5.3: profile and pipeline are
different things). `Output` reports the target and level a build used.

| Path | Target | Level |
| --- | --- | --- |
| `hd run`, `hd FILE`, standard input, `hd test`, `hd build` | the run's engine (`--engine`, else `HD_ENGINE`, else the build's default): Node builds for `V8`, `native` for `Native`. `hd build --engine native` without the feature is refused with `hd run`'s message | `--release` |
| `hd FILE.wasm` | none: runs a prebuilt module | none |
| REPL | the session's engine: `Native` for the terminal REPL; for `hd --repl`, the selected engine's target | dev |
| playground, web compiler (`hd_web`) | `Browser` | dev |
| `hd check`, `hd doc` | never emitted | none |
| conformance | per engine: Node builds for `V8`, `native` for `Native`; compare mode builds each runnable program once per target | `HD_CONFORMANCE_PIPELINE` |

`HD_CONFORMANCE_WASM_DIGEST=record|check` writes or checks the hash of
every module a runtime case runs, one file per target and pipeline, so a
refactor can prove its output byte-identical.

## 7. Decisions

1. `hd build` resolves its target like `hd run`'s engine and takes
   `--engine`. A mismatch costs speed, never correctness.
2. `Browser` uses `V8`'s rows.
3. Conformance compare mode builds once per engine's target, since the
   targets can select different pass content. Every `.wasm` that `hd build`
   writes still runs on every engine.
4. A knob or pass list may differ per target when the E8 rule says so
   (docs/compiler/back-half.md §12.8); only V8's `REENTER` and `native`'s
   `INLINE_COUNTS`, `LOCAL_READERS`, `DOUBLE_ADD` and
   `cold_spill` differ.

## 8. Inline Budget

Every target uses `max_insts` 64 and `max_depth` 2, from the shared
`OPTIMIZED` knobs; the values pass the E8 rule
(docs/compiler/back-half.md §12.8). A larger budget emits the same Wasm,
and a smaller one loses most of A2's gain.

## 9. Release Summaries

Interprocedural facts run only in the optimized pipelines (the
`SUMMARIES` flag). Per-instance summaries over the call graph's SCCs tell a
caller which arguments it may lend. Trait-method meets and escape facts
for frame slots measured no gain.

- **What a summary says** (`pkg.program.owning`, `Summed`): facts of a body's
  code, never of its signature, which type checking never reads. `kept`
  marks the parameters the body may keep past the call, and every
  parameter that holds a `Drop` value, whose hooks then run at the
  callee's exit as in a dev build; `borrows` the
  value parameters that may hold a count and that the body keeps none
  of, so a caller passes them borrowed with no count on either side;
  `returns` the parameter every result is, unchanged; `writes`
  whether the body may write memory its caller can reach. Parameters
  past 63 are always kept; a suspending body has no summary.
- **Where they are computed** (`selfhost/src/program/coordinator.hd`, `NS_SUMMARIES`).
  The driver owns bodies callees first. A recursive component's members
  borrow by a fixed point (`pkg.program.component`, Lean 4's borrow
  inference): each starts borrowing every value parameter that may hold
  a count, and one a member keeps leaves the assumption until none does.
  Complete write effects per instance are known before the passes run
  over a component (`pkg.program.walk`).
- **Who reads them.** A direct call and an impl call chosen statically
  read the callee's summary; a call through a bound, a trait value, a
  function value or a bang call keeps the declared convention. Every
  caller and the callee agree, for a summary is final before any caller's
  passes read it, each read recorded as it is answered.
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
the branch mispredicts on irregular data.
`pkg.opt.select` (the `SELECT` flag) rewrites each owned body after the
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
Wasm's `select`, which QBE lowers to a conditional move.

Cost: one pass over the tags; per `If`, its arms' members, each
instruction in at most one arm; a binary search of the storage rows per
update; one rebuild of each touched block record and one renumbering.
Linear in the body.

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
