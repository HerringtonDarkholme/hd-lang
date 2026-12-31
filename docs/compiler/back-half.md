# Back Half, Codegen

Part of the [compiler design](ARCHITECTURE.md).

## Part D2: The Back Half

The back half monomorphizes, emits RC-managed Wasm and links. Suspension
lowering and the Wasm layouts are in docs/compiler/wasm.md, the
optimization passes in docs/compiler/optimizer.md. It consumes these
interfaces and does not reach around them:

| Interface | From | What the back half gets |
| --- | --- | --- |
| TIR per body (docs/compiler/tir.md §4.13.11) | the checker (`selfhost/src/check`) through `hd_driver::tir` | the one typed IR: desugared, generic bodies with explicit coercions, dispatch, decision trees, cleanup scopes, suspension and hook points; read from the `check` entry |
| the module's check result | the checker | init summary, fact records, diagnostics; whether the module has errors |
| unit interfaces (docs/compiler/resolution.md §4.10) | `selfhost/src/resolve/iface.hd` | signatures, impl tables, templates and hidden items, default and fact expressions, per-item hashes |
| types and rows | `selfhost/src/types` | the intern pool of each stage |
| stable paths | `selfhost/src/types/intern.hd` | one trie per stage instance, with a stable hash for every `DefId` |
| init order | an `order` job (`selfhost/src/check/together.hd`) | statement order per module cycle |
| test plan | `hd_driver` | test programs and their statically registered cases |
| cache | `hd_cache` | `CacheStore`, the key rules of crates/hd_cache/DESIGN.md §5.3, entry framing, eviction; the back half writes `link` and, in a dev build, `owned` for std bodies, package bodies and generic instances |
| threads | `hd_driver::sched` | `par_map`, the batched maps of a task |
| diagnostics | `hd_base::diag` | the `Diagnostic` record for the back half's own errors, such as instantiation depth |
| determinism | | content order, local counters, no IDs in output or keys |

## 11. Back-Half Overview

### 11.1 From TIR To A Running Program

```text
 ModulePrep(m), finish stage ══════════════════════► [check entry, TIR sections]  per module
                                  │ generic TIR, per-item TIR hashes, dependency lists
 program root(s) ─────────────────┤  (entry, test registrations, REPL input)
                                  ▼
                       Collect(P): reachability over TIR + impl tables
                                  │ instance set {(item, type args)}, content-ordered
                                  ▼
                       Link(P): emit every instance, choose layouts,
                                assign indices, build types/globals/data,
                                run the link-time cleanup ═══════════════► [link entry] = Wasm bytes
                                  │
            ┌─────────────────────┴──────────────────────────┐
            ▼ native (hd_host)                        ▼ browser (hd_web + generated JS glue)
   in-process module cache, clpack entries          program worker: WebAssembly.compile
   InstancePre                                      imports from the JS host
   Store per run / per test case                    poll/wake loop on the worker's event loop
   poll/wake driver + host reactor                  sync XHR for block_on        
```

`═══►` marks a cache boundary. Every boundary goes through `CacheStore`,
and every key follows crates/hd_cache/DESIGN.md §5.3's hygiene: no paths,
no IDs, no thread counts. Link folds byte-identical functions (§13.7).
`hd_host` compiles and runs outside the task graph.

`Link` emits every instance of the program in one task, on one thread
(`selfhost/src/link`).

### 11.2 Stages

| Stage | Input | Output | Unit | Parallel | Cached | Key |
| --- | --- | --- | --- | --- | --- | --- |
| Collect | program roots, TIR of reachable modules, impl tables | the instance set, the import set, the type set | program | one task; in release the ownership passes run one call-graph level of components at a time on the task's threads | inside `link` | none |
| Link | the instance set and its owned bodies | one Wasm module with its custom sections | program | one task: emission serial; the per-function cleanups of `Module::finish` on the task's threads | `link` | §13.10 |
| Compile (outside the task graph) | Wasm bytes, engine config | the engine's module | program and pipeline | no: one thread per module | QBE's code per function, in `clpack` entries (docs/compiler/engines-and-test-runner.md §18.2) | the module bytes and the engine's compatibility hash |
| Instantiate and run | precompiled module, host | outcome, output | run or test case | test cases in parallel | no | none |

There is no MIR stage: the checker's TIR is the input of `Collect` and
`Link`.

### 11.3 Tasks

The back half is two tasks in a row (`Run::goes` of `hd_driver`,
docs/compiler/scheduler.md §6.1), after the front half and `PackageResult`: so
every module is checked, and so are the headers of every unit.

- `Collect` looks up the program's `link` entry by the program fast key
  below. On a miss it collects the instance set, which `Link` emits and links.
- **The program fast key.** When the last check ended, the loop of the front
  half computes (`selfhost/src/graph/program.hd`)

  ```text
  prog_key            = H("prog", toolchain_key, body step settings, goal and link settings,
                          host contract,
                          [(module path, tir_content_hash(m), fetched)] of the checked modules
                          outside std)
  ```

  Each module's content hash is its bodies' TIR hashes, its init
  summary, its encoded items, and its test registrations without their
  positions. Linking reads all four. A trait's methods are a profile
  handle's imports, a struct's fields its boundary codec, and a
  registration's `ignore` drops a case, and an edit to any of them can
  leave every TIR hash as it was. The runtime profile's trait
  list is not in it: only checks read the list, under their own keys.

  A hit names the `link` entry directly. Collection, emission and
  linking are skipped, and a warm `hd run` or `hd test` reads one entry
  per program. Module-level reachability is coarser than item-level, so a
  hit is always sound.
  - **Content, not check keys.** A key over each module's check key
    would hold its source hash, so a comment, a blank line or a `tests:`
    edit would miss every program that reaches the module. With content
    hashes such an edit rechecks one module, which writes an equal
    content hash, and every program hits.
  - **Why positions may stay out.** A TIR hash excludes the span columns
    (docs/compiler/tir.md, "Lifetime And The `tir` Entry"), and code holds
    no source position: panic sites and statement lines are anchors to a
    TIR instruction, resolved against the current sources only when
    printed (§13.8, "Positions"). So moving code down a file changes no
    program byte that a run depends on.


### 11.4 Crates

TIR lives in `selfhost/src/tir`; there is no MIR. Collection, substitution,
instance keys, the depth limit, row parameters, the plan types and the loans
are `selfhost/src/mono`'s, layouts `selfhost/src/emit/layout.hd`'s, the body
passes `selfhost/src/opt`'s, and emission and linking `selfhost/src/emit`'s
and `selfhost/src/link`'s.

| Crate | Holds |
| --- | --- |
| `hd_driver` | the pipelines (`opt`, [optimizer.md](optimizer.md)), what tools read of a module (`wasm`), and the threads and store of a run |
| `hd_host_abi` | the host ABI description: traits, methods, codecs, wait flags, host primitive imports |
| `hd_run` | engine-independent runtime pieces: a module's sections, grants, import checks |
| `hd_host` | the host of `hd_engine`, providers of the default profile, the in-process module cache and the `clpack` code cache |
| `hd_web` | the compiler in the playground's worker |

The JS host's codecs and method descriptors (`host/gen/abi.ts`) are
generated from the ABI model by `selfhost/src/host_abi/model.hd`;
its providers and driver (`host/core.ts`) are written by hand.

## 12. Emitting From TIR

### 12.1 Owned Bodies, Then One Emission Walk

`Link` emits each instance from its owned body. The driver instantiates
the instance from its item's checked body, runs the structure folds and
the inliner at its type arguments, then the ownership passes, on that
copy (`selfhost/src/program/coordinator.hd`; docs/compiler/tiering.md §2.2). Facts that
need later instructions (last uses, which values are live across a loop
or a suspension point, where counts go) are decided over that body
before emission. `selfhost/src/emit` then writes Wasm in one walk over it.

The one instance pass, `liveness`, which suspension lowering owns, is
gated to bodies that suspend (`selfhost/src/opt/pipeline.hd`).

### 12.2 Lowering Rules

The lowering of each TIR form to linear-memory Wasm is
[docs/compiler/lowering-catalog.md](lowering-catalog.md),
with the layouts and the runtime in docs/compiler/wasm.md §23.

**Cleanup scopes** are lowered in TIR before the backend sees them, by
the first ownership pass (`selfhost/src/own/scopes.hd`). A `Scope` with
suites becomes a plain wrapper: its body's end runs a copy of each suite
registered so far, last in, first out, and each way out of it (`Break`,
`Continue`, `Return`, a failing `?` leaf) breaks to a chain shared per
target and registered count, a labelled block whose end runs the suites
and takes the jump, as rustc's drop tree shares a drop chain per target.
A `Defer` registers its suite where it stands, so no flag local is
needed. Each suspension point gets a cancel block (`Body::cancel`): the
suites around it, then a cancelled `Return`.

Panics run no suite: a panic is a trap
([`flow.cleanup.panic`](../../spec/lang/06-control-flow.md#r-flow.cleanup.panic)).

### 12.3 Facts, Defaults, Derives And Tests

- **Defaults run per call.** A default is a body of its own, and each
  call that omits the argument runs it through a `DefaultCall`, after
  the explicit arguments
  ([`fn.default.eval`](../../spec/lang/07-functions.md#r-fn.default.eval)),
  so no mutable default is shared between calls. Emission increments the forbidden-context counter around a
  `DefaultCall` whose body makes a call, so an indirect `block_on` or
  `println` there panics (docs/compiler/wasm.md §14.9).
- **Facts are lazily initialized globals.** A fact
  and a metadata expression are ordinary bodies, run once on first read
  ([`annot.fact.eval.lazy`](../../spec/lang/14-annotations.md#r-annot.fact.eval.lazy),
  [`annot.metadata.eval-as-fact`](../../spec/lang/14-annotations.md#r-annot.metadata.eval-as-fact)).
  Each read (`facts_of`, `T::facts()`, or a member handle's `info.facts`)
  is a getter: a mutable global plus an "initialized"
  flag, filled by the body's instance on the first read. Readers `call`
  the getter and never name the storage global, so a new fact elsewhere
  changes no reader's bytes (§13.10); a body calls each getter once on a
  dominating path and reuses the result. The getter runs
  the body inside the forbidden-context counter (docs/compiler/wasm.md §14.9), and
  a panic in it is reported as `fact-evaluation-failed` with the original
  category. The flag is three-valued (0, 1 done, 2 running), so a read
  during the fact's own evaluation panics at once, naming it
  ([`annot.fact.eval.reentrant`](../../spec/lang/14-annotations.md#r-annot.fact.eval.reentrant)). A fact that nothing reads is never collected, so it is never
  emitted. There is no compile-time evaluator, no evaluation budget, no
  `fact` cache entry and no value-graph serialization.
- **Shared enum data initializes with its module.**
  Each variant's constructor and defaults are requirement-free bodies in
  the declaring module's group init function
  ([`data.shared.module-init`](../../spec/lang/08-data-and-enums.md#r-data.shared.module-init)).
  They run once per program instance before entry behavior, never through
  a first-read getter.
- **Derives.** Derive instances, including the generated `walk`,
  `describe` and `build`, are ordinary bodies (§4.13.9). With the
  walker's type known at each instance, every `w.member(h, value)` call is
  direct, so a derived `encode` is straight-line code
  ([`annot.walk.enum-members`](../../spec/lang/14-annotations.md#r-annot.walk.enum-members)).
  Member handles are built once per owner instance and held in globals,
  like facts (see "The derivation's own `Structure`" below).
- **The derivation's own `Structure`.** Each derivation sees
  a `Structure` for its target, generated as ordinary TIR in the target
  module (`selfhost/src/check/derive.hd`): the bodies of those of `facts`,
  `name`, `walk`, `describe` and `build` that a checked instance calls,
  plus the hidden handle methods they reach. Instances record the methods
  they call, requests are joined per owner, and the bodies are generated
  in declaration order, as rustc's collector reaches only what is used. A
  handle's body has kind `Handle`: emission gives it the facts getter's
  storage (globals plus a flag, without the panic label or the
  forbidden-context counter), so the handle is built on the first call
  per owner instance and every later call returns the same value
  ([`annot.handle.constants`](../../spec/lang/14-annotations.md#r-annot.handle.constants)).
  A member's handle `Field[S, F]` is a reference to its `FieldRecord`,
  which the body stores in a local's cell; a handle body's cells live in
  static data, behind a zero count word, so the handle is one address no
  count changes. A variant's handle, a member directory and each of
  its keys are references to records built the same way.
  Building it reads its facts, so a member fact runs when its handle is
  first built ([`annot.fact.eval.lazy`](../../spec/lang/14-annotations.md#r-annot.fact.eval.lazy)).
  The owner is the struct or enum
  for the declaration's `Structure`, generated once per module and shared
  by every derivation without member lines; a derivation block with
  member lines owns its own (`annot.structure.per-derivation`). A derive
  instance calls the owner's methods directly, so one instance per
  (method, owner's arguments, walker) serves every derivation and call
  site that sees one `Structure`. Each `Facts` (type, variant, member) is
  a hidden body of the owner with no parameter that evaluates the slot's
  decorator values, then its trait-less block's line, then the
  derivation block's line, in source order; a slot the block does not
  edit reuses the declaration's body. `VariantInfo.shared` reads the
  variant's shared-data globals. The bodies are in the module's TIR, so
  a field edit changes the module's content hash and the program key (`rebuilds.hd` of the command's tests).
  Not carried, each a structured "not implemented" that stops a call
  at collection: a typed fact (`annot.typed-fact.check` needs the fact
  type's pattern), a member line whose list is not a list literal (a
  `List[dyn Any]` value has no conversion to `Facts`' `dyn Inspectable`
  items), and the shared data of a generic enum. Doc comments are not
  carried (`doc` is `.None`). A facts body runs at each read,
  as `facts_of`'s does, not through the first-read getter above, so a
  panic in it keeps its own category.
- **Test registrations.** A `TestCase` body evaluates its registration
  call's run-time arguments (`rows`, `timeout`, examples) and calls the
  std registration function, which drives the test body.
- **Entry reports (`std.rt.entry`).** The compiler supplies the
  virtual module `std.rt.entry`. Its ordinary hd functions turn
  `Termination` and `Result` values into statuses and rendered error chains;
  only its private `entry_write` operation is intrinsic. Collection roots
  the matching function after each entry point or test case.

### 12.4 Rows And Providers

`selfhost/src/mono/keys.hd` makes both. The driver's stores of owned forms and
of emitted units key a type by the hash of its wire form
(`pkg.types.wire`), which nothing compares with these.
Requirement rows never become type arguments
([`req.poly.one-body`](../../spec/lang/11-requirements-and-suspension.md#r-req.poly.one-body)).

- **One key order.** Every place that lists a row's
  keys positionally uses one comparator: the bytes of `canon(K)` (§13.3).
  That covers the parameters of a signature, the providers of a call,
  the key ids of a context, and the rows of the `check` entry. In-run sets
  sort keys by `Ty` value for fast merges, so positional data
  never relies on that order. TIR stores a call's providers as
  `(key, provider)` pairs (docs/compiler/tir.md, callee records), and
  emission sorts the pairs by this comparator once per call site.
- **A concrete row** (`$ Console + Clock`) adds one provider per key,
  in that key order. Each is a trait value of the key's trait. A call
  passes the providers TIR names for it, so a provider costs no
  allocation.
- **A row parameter** (`$R`) adds one **context** parameter: a list of
  `(key id, provider)` entries, looked up by key id, first match wins,
  which is how an inner `$.with` shadows an outer one. A key id is the
  first 64 bits of the key's content hash, so adding a key elsewhere
  changes no context-using body. Every instance of an item takes the
  open row as the argument of each of its own and inherited row
  parameters (`pkg.program.build.Build.node`), so one instance serves every row
  (`req.poly.one-body`). The open row is a reserved canonical
  placeholder (`CANON_MARKERS` of `selfhost/src/types/canon.hd`), a finished type that a cache
  entry stores (`pkg.types.wire`), so a row-polymorphic instance's owned
  body and emitted unit are stored as any other instance's are. Trait-owner arguments, including `Self`, stay
  in instance keys because they select the implementation.
- **Own providers.** A provider pair whose provider is `NONE` passes the
  enclosing sub-body's own provider for that key, exactly as
  `ProviderGet` would. The checker writes such pairs for calls to private
  callees whose rows were solved after checking (docs/compiler/tir.md,
  callee records).
- **Cold suspensions** capture their providers in the frame at
  construction ([`req.bind.construction`](../../spec/lang/11-requirements-and-suspension.md#r-req.bind.construction)).

The linear backend's contexts, the one callable ABI of function values,
`$.Context` values and their counts are docs/compiler/wasm.md §23.26.

### 12.5 Counted Loops And Checks

The checker expands counted loops into ordinary `Loop`, blocks, locals,
tests and intrinsics before monomorphization (`selfhost/src/check/iterate.hd`).
Numeric ranges keep a cursor, end and inclusive flag. Each round tests
whether the cursor is in range and advances it before running the body,
so `continue` needs no separate increment. At an inclusive endpoint it
clears the flag rather than overflowing the cursor.

A loop over a list, a map or any other `Iterable` calls `into_iter` and
then `next`, and matches the optional item. A loop over `xs` consumes
the list, and one over `&xs` or `&mut xs` borrows it for the whole loop
(`flow.for.consume`). No specialized counted-loop tags remain for
emission to interpret.

**Checks.** TIR holds no check sequences; emission adds them by profile.

| Check | Debug and test | Release |
| --- | --- | --- |
| integer overflow (`+`, `-`, `*`, `**`, unary `-`) | panics `integer-overflow` | wraps |
| `INT_MIN / -1` | panics `integer-overflow`; at 64 bits it is tested before `div_s`, which would trap | same |
| `INT_MIN % -1` | zero | same |
| division by zero | panics `integer-division-by-zero` | same |
| shift by the width or more | panics `invalid-shift` | masks the count to the width; Wasm masks at 32 and 64 bits, a sub-word width masks explicitly |
| list index | std's index method compares with the length, `index-out-of-bounds` | same; the backing array is longer than the list |
| string byte index | compares with the view's length, `index-out-of-bounds`; the array may be longer than the view, so the engine's check is not enough | same |
| use of a closed handle | panics with the use site | not emitted; the host provider still refuses a closed handle |

`i64` multiplication has no wide multiply in core Wasm, so its check
divides back. The `check-cost` metric
(the optimized pipeline, checks on against off) watches it.

### 12.6 Tiers And Optimizations

There are two pipelines ([docs/compiler/tiering.md](tiering.md)), and the pipeline is
separate from the profile:

- The **profile** is observable: checked (debug, test) or wrapping
  (release). It decides overflow and shift checks and the debug-only
  checks ([`cli.profile.test`](../../spec/cli/command-line.md#r-cli.profile.test)).
- The driver takes the profile as a build input (`Packages::build_profile`,
  checked for every goal but a program), and the emitter reads it through
  `ProgramEnv::build_profile`. `prog_key` holds it, so a
  debug and a release build never share code.
- The **pipeline** is not observable: dev or optimized. It decides which
  optimization passes run. A program's output,
  panic categories and sites, effect order, `is` and type ids are the
  same in both (docs/compiler/tiering.md §4).
- `hd run`, `hd test` and the REPL use the **dev pipeline**: structure
  folds and std/`@inline` inlining.
- `--release` selects the **optimized pipeline**: the hd passes of
  docs/compiler/optimizer.md §3.1. On `hd build`, `hd run` and `hd FILE` it also
  selects the release profile; `hd test --release` keeps the test
  profile.
- The optimized pipeline also inlines ordinary user functions and runs
  scalar replacement, closure specialization and known-call planning. The `runtime`
  and `allocations` targets measure optimized artifacts.
- What both pipelines share: the layouts (one per type), counted loops,
  `multi` layouts, the literal pool, stable numbering, folding during the
  walk and merging at link.

Each optimization in this table is a named pass with its inputs, outputs
and cost in [docs/compiler/lowering-catalog.md](lowering-catalog.md#optimization-passes);
the baseline emission without any pass is defined there too.

| Rule | Dev pipeline | Optimized pipeline |
| --- | --- | --- |
| counted loops (§12.5) | yes | yes |
| `multi` layouts for options, results, tuples and trait values | yes | yes |
| capture-free closures as constants | yes | yes |
| instance constant folding after inlining (`CONST_FOLD`) | no | yes |
| bounded inlining (`selfhost/src/inline`) | std and `@inline` callees | all eligible callees |
| scalar replacement (`SROA`) and known-constructor matches (`KNOWN_CTOR`) | no | yes |
| known closure calls (`devirt_known`, `closure_spec`) | no | yes |
| overflow and shift checks | by profile | by profile |
| hook points (§14.7) | dropped | dropped |

Inlining copies instance TIR before the ownership passes.
`closure_spec` specializes a higher-order callee on known closure
arguments, making calls of those parameters direct. Its defaults are
`max_insts=64` and `max_depth=2`
([optimizer budgets](optimizer.md#8-inline-budget)).
These bound callee instructions and specialized-instance nesting.

### 12.7 Emission-Time Checks

Emission consumes instance TIR produced by the ownership pipeline.
Configured TIR verification checks that form
(docs/compiler/tir.md §4.13.11); the emitter does not repeat those
assertions. A non-concrete layout, malformed callee record or
selection outside the impl tables is an internal error. Driver tests
validate linked modules with `wasmparser` (docs/compiler/wasm.md §15.7).

### 12.8 Size Versus Speed Policy

Runtime performance has two axes, code speed and code size. Speed scales with allocations, indirect calls, casts and
pointers per live object. Size scales with distinct instances, inlined
copies and constant-building code, and it feeds download, instantiation,
engine compile time, and the `size-startup-heap` and `dead-code` targets.
Rule 1 is representation and holds in every pipeline. Rules 2 to 4 say
how to set each pass's budget wherever it runs. Rule 5 says which
pipeline runs the passes (§12.6).

**Policy.**

1. **Layouts are the same in every pipeline.** A layout is part of every
   instance's code; two layouts would double the cache, make a dev run
   measure a different program, and break `check-cost` and `dev-speed`
   comparisons.
2. **Speed where it is hot, size everywhere else.** Specialize and inline
   inside loops and for closure literals; everything else is a shared,
   folded call.
3. **Fold always.** Folding costs no speed, and every reference element
   type has one Wasm layout, so instances over them fold.
4. **Budgets are per function**, local to the caller, so one hot spot
   cannot blow up a module and one function's bytes never depend on
   another's (§12.6).
5. **The optimized pipeline runs every pass; the dev pipeline runs the
   baseline emission** plus suspension liveness, folding during the walk
   and trivial inlining
   ([docs/compiler/tiering.md](tiering.md)). The budgets below apply in the optimized
   pipeline. `dev-speed` (dev at most 4x optimized, geomean, no case over
   10x) guards how slow dev code may get.

**Budgets.** `pkg.inline.policy` prices each site's copy by the Wasm it
lowers to (`selfhost/src/program/cost.hd`) against LLVM's thresholds scaled to Wasm
(`INLINE_THRESHOLD`, `HINT_THRESHOLD`, `LOCALLY_HOT_THRESHOLD`,
`COLD_SITE_THRESHOLD`, `OPT_SIZE_THRESHOLD`), with at most four copy
rounds; a `native` build's derived methods take `.Auto`, the hinted
threshold. `closure_spec` uses the
[optimizer defaults](optimizer.md#8-inline-budget).

## 13. Monomorphization And Merging

Code per concrete type, then merge byte-identical functions, in both
pipelines.
 Dictionaries exist only for
trait values (§13.5).

### 13.1 Roots

| Program | Roots |
| --- | --- |
| executable or task (`hd run`, `hd build`) | the entry wrapper of `main` or `main!` (§16.2), and the init function of every group the entry module reaches |
| `hd build FILE` | the same, for FILE's module |
| script: an entry module with top-level statements and no `main` | the module init (`Goal.Script`); its entry row (`module.init.script-profile`) is inferred from the init's direct item calls, and the linker gives it the exports of an `Entry.Script` (`selfhost/src/emit/entry.hd`) |
| unit test program (one per package, or one per chunk of its cases) | one `TestCase` body per registration and per doc test, in every module of the package (in a chunk, its cases'), and one init export per module with tests, which runs that module's reachable init groups |
| integration test program (one file) | its `TestCase` bodies, and its reachable init groups |
| REPL input | the input's top-level statements as an init body |

`selfhost/src/mono/starts.hd` works the roots out, with the init order, from
what the coordinator says of the modules (`selfhost/src/program/build_run.hd`).

Only reachable items are compiled, so dead std code never reaches the
binary, and the import list holds only reachable host methods
([`cli.cap.total.needs`](../../spec/cli/command-line.md#r-cli.cap.total.needs)).

### 13.2 Collection

Collection runs in the optimizer's stage (`pkg.mono.collect`, in
`selfhost/src/mono/collect.hd`), which asks the driver for bodies and
selections (`pkg.mono.asked`), many at a time. It gives the collected
program twice (`pkg.mono.told`): as one file, which each later job reads its
own rows of (`pkg.mono.file`), and as what the coordinator keeps
(`selfhost/src/program/build_run.hd`): of each instance its item, type
arguments, first request and which body it runs, and those bodies
(`pkg.mono.order`). The file holds the instances' keys and their order in the
module, the distinct call targets, the instances' digests for their unit keys
(`pkg.mono.unit_facts`), and which target and table each names.

A worklist walk, as rustc's collector does:

1. Push the roots with no type arguments.
   A module's init that only gives its module's bindings their values is
   no root (`pkg.mono.waiting`): the first instance that names a binding
   of the module pushes it, as LLVM's `GlobalDCE` keeps an internal
   global, and what its initializer names, only while something uses it.
   An operation that may panic, a call, a loop, a `Drop` and a write of
   another module's binding are effects, whose init is a root. So is the
   entry's, and each init of a REPL session, whose later inputs may read
   any binding.
2. Pop an instance. Map its module's TIR (a section of its `check`
   entry). Scan the body (`pkg.mono.effects`): a pure pass over the `tags`
   column that returns the body's ordered requests. They are its calls,
   closures, coercions and host calls, and each type's first live
   occurrence. The scan touches no collection state, as rustc's
   `items_of_instance` returns an instance's items. The drain applies the
   requests in order, substituting the instance's type arguments into
   each one's types. Cost: one scan per instance; a dev
   rebuild scans only the changed ones ("Scans between builds", below).
3. For each `Item` callee, push the callee with the substituted
   arguments.
4. For each `TraitMethod` callee, read its choice. An `Impl` choice
   names the impl; substitute its arguments. A `Bound` choice becomes a
   concrete trait reference under the substitution, and the solver's
   `select` finds the impl (table below). Push the impl method with the
   impl's type arguments, or the trait's default body with `Self` set
   when the impl does not write the method. A `TraitValue` choice
   pushes nothing; a `Builtin` choice pushes its generated body (§13.6).
5. For each coercion to a trait value, select the impl as in step 4,
   record the vtable `(type, trait)` and push every method of the trait
   at that type that some call through a trait value names,
   supertraits' vtables included. A method with its own type or row
   parameters has no slot. A method no such call names has no slot
   either (§13.5, "Only called methods keep a slot"): its slot waits,
   and the first call that names it pushes its implementation in every
   table built before.
6. For each `DefaultCall`, push the default body with the call's type
   arguments.
7. For each `Closure`, push the closure body with the parent's
   arguments.
8. Record every type whose layout an operation needs, and every fact
   getter the instance calls (§12.3). Host provider bodies lower directly to Wasm;
   host calls are emitted through their collected call targets.
9. Repeat until the worklist is empty.

**Body-less intrinsic impls.** A body-less impl method in a
compiler-known intrinsic family has no TIR body and therefore no body or
cache lookup. When collection selects it, it maps the intrinsic key plus
the substituted self and trait arguments to the compiler-generated body
and continues the same worklist from that body. A body-less method that
has no registered intrinsic mapping is an internal error
(`NotImplemented::bug`); it must not silently disappear from the reachable program. A body-less
inherent method of std, such as `f64.sqrt`, collects no instance: its
call target is the built-in lowering at the impl's self type, which the
backend emits inline, and the backend reports any self type and method it
has no lowering for.

**Derived newtype methods reuse the base implementation.** A derived
newtype impl has a head and no method bodies. Generate nothing: a newtype is erased to its base at runtime
([Newtypes](lowering-catalog.md#newtypes) — no wrapper, no allocation,
construction and unwrapping emit nothing, and instances over the
newtype and the base fold). When collection selects a method of a
derived newtype impl, it pushes the corresponding method of the base
type's implementation with the same type arguments — the same rule as
the intrinsic mapping above, with the base impl in place of a generated
body. Rewrapping `Self?`, `Result[Self, E]` and `List[Self]` positions
is a type-level fiction: at runtime those values already are base
values, so no adapter runs. Positions outside that set never reach
collection: any other `Self` position is a `newtype-derivation-self`
error at the opt-in. This is sound only where the method means the
same on both types — Eq, Hash, ordering, and Debug, whose derived form
renders the wrapped value as the base type's Debug does. `TypeId`
stays distinct (identity follows `canon`, not representation), and
`Structure` methods are out of scope: a newtype gets no `Structure`
(`trait.derive.newtype.templated`). Cost per derived newtype: no new
code — the instances fold with the base type's — only the impl
identity in the selection table.


**Representation classes at collection.** Each generic item carries a **representation summary** per type
parameter, computed at check time and stored with its TIR, so the item's
TIR hash covers it. The summary says whether instances need the
parameter's exact representation. An own type parameter stays exact
when a struct, tuple, function type, trait value or projection in
the item's signature or body holds it: those change their Wasm type
with it, and erasing one would cast a `Box[Point]` to `Box[REF]`. Only a
value of the parameter itself, `mut`, an optional, and the erased
storage of a `List`, `Map` or enum payload keep it movable. (Reading
only the body's own trait calls on `T` is not enough: `relay[T < Shape]`
passes `T` on to `total[T < Shape]`, which needs an impl at the exact
type.) When the parameter is not exact, the body
only moves `T`, and collection may replace the type argument in the
pushed instance with the `REF` class. The class has a boxed value's
single-address layout and owned parameter convention. A thin reference
passes as a loan, so its key keeps the concrete type. The ownership pass
and the emitter then agree on how a parameter of that instance takes its
argument. Move-only boxed types can still share one instance, emitted,
cached and compiled once. The callees of a class instance see the class
as their argument too. The rule reads only the item's signature, its own
body and the argument's layout, so it is type-only. With bounds decided
by the signature, only closure types still read the body. Reference
parameters of function types are not erased: that would put a cast in
every closure entry.

**Scans between builds.** A scan is a function of the instance's owned
form and of the declarations that form reaches, and the store proves both
unchanged when it gives the form back. So a build scans each body in the
job that owns it (`pkg.mono.scanning`), on the thread that has it, and keeps a
**trace** of each scan in the form's own entry (`pkg.mono.trace`,
`pkg.mono.scans`): the types whose glue, layout and data it asked for, the
calls with their resolved item and arguments, the tables, closures and
defaults, all in order. Collection plays the trace, of a new instance as of an
unchanged one: it pushes the same instances in the same order, so the program
is the one a scan of every body gives, and the body never reaches the
collecting job. A trace
says only what the scan asked for, not what the program made of it. What
instances share is worked out again in each build: release glue, tables and
their slots, boundary codecs, and the bodies the compiler writes.

A trace leaves out a type whose values hold no `Drop`, trait value or function
that takes a context, as most do not. Each declaration, type and type list it
names is there by a stable hash too (`pkg.mono.names`): once collection has met
all of a trace's names, it takes them by hash and does not read the trace's
tables.

A trace ends with the instance's **link** (`pkg.mono.links`): what the
questions over the whole program (`pkg.mono.whole`, `pkg.mono.loans`) read of
its code. The awaits, the calls through a trait value and those of a function
value are the instance's own. The pointer facts of the body and, in an
optimized release, the types it names are kept once, by the item's own code, for the closures beside it. So
those questions read no body of an unchanged instance either; the one
exception is a closure whose item no instance runs, whose body is read again.

What a scan reads of other bodies, as the maker of each closure type it names,
whose captures are that type's layout, is in the job's reads, which the
form's entry lists. An argument that a call omits is asked for as what the call
leaves out, and collection finds its default, whose value may name an
instance. A scan whose requests rest on more than that keeps no trace, and its
instance is scanned in every build:

- its body holds code under a `threads_reachable()` guard: whether a
  thread starts is the program's to say;
- it numbers a crossing literal or calls a dispatcher (`fn.crossing.lift`):
  a number counts the literals before it;
- it calls a generic function outside std at a type with a `&mut`: whether
  that function's body can tell the permission decides the instance;
- a value of it has a type that a function outside std hides;
- it is an adapter, whose one call is resolved again, or a dispatcher, whose
  arms are the program's literals;
- it is a copy that a release build makes of a body for its callers: an
  exclusive or promoted copy, or one that knows a closure, a default or a
  fact.

A body the compiler writes is written again in every build. A derived
traversal's methods are instances like any other. An intrinsic's body
(`is_copy`, a `dbg` body) and an adapter's call have their owned forms
stored too (`hd_driver`'s `own::made`), so the passes run only on a new one,
and it goes to the stage only where it has no trace.

Which exclusive or promoted copy of its callee a call runs in a release build
depends on both bodies. A trace holds the caller's part, which of the call's
arguments a copy may rely on (`pkg.mono.cx.Offer`), and who plays it asks what
the callee's copies rely on, so an edit of the callee keeps the caller's scan.
A copy for a closure that the caller makes is one more such choice: the trace
says which arguments hold one, and whether the callee has a parameter worth a
copy is asked where it is played.
Precedent: rustc's `items_of_instance` query, which runs on each of the
collector's threads and whose stored result a rebuild loads in place of the
MIR. Cost: linear in what the scans asked for.

**`select`.** At an instance every type is concrete. General trait
selection calls the solver on the concrete reference, including the
impl's bounds and tuple-template member steps
([docs/compiler/type-checking.md §3.9](type-checking.md#39-compiler-supplied-impls)).
The result names the impl and its concrete type arguments. Collection asks
the solver inside its own stage (`pkg.program.build`).

`select` and `normalize` keep their answers in one **selection
table** per run, keyed by the concrete trait reference, and shared
across programs. It is not the solver's proof memo: a selection assumes
a proof and does not make one, so a selection entry and a proof entry
never share a key.

The order of the walk never reaches output: the result is sorted by
instance key before anything is emitted. Collection is serial per
program; many programs (a test plan) collect in
parallel.

**Collecting again.** A collection is a function of its starts and of the
answers to its questions, so the store keeps the last one of each program: its
questions in their order, each with a hash of the answer, and the program. A
build asks the questions again and takes the stored program where every answer
is the same (`selfhost/src/program/coordinator.hd`), as rustc's `try_mark_green`
does with a query's reads. An edit of a constant, an operator or a text, or one
that moves code in its file, leaves every answer: a body that comes with its
trace is compared by the trace, and any other by its hash, neither with its
syntax nodes. The first answer that differs ends this, and the build collects
from the start. The origins of the instances are then those of an earlier build;
only the report of a link's limit names them, and it collects once more for
them. A build that checks its store compares the stored program with collecting
it. Cost: each answer once, on the driver's side, with no work in the stage.

### 13.3 Instance Keys

```text
canon(T)      = structural encoding of a type over stable paths, with no IDs
                (Prim | Adt(path, args) | Tuple(elems) | Optional(T) | Fn(params, result, row keys, suspends)
                 | ...)

instance_key  = H("inst", item stable path, sub-body index (closures),
                  [canon(arg) or its class for each type argument])
```

A type argument that the item's representation summary marks move-only
is keyed by its class (§13.2), so its instances share one key.

The instance key is the instance's **symbol**: its logical name, which no
body edit changes. Collection dedups by it, and folding and link order
sort by it.

### 13.4 The Instantiation Depth Limit

Polymorphic recursion (a generic call that instantiates itself at a
growing type) has no finite instance set.

- **Depth** is measured as growth by substitution: how much deeper an
  instance's deepest type argument nests than its chain's **base**. Its
  default limit is **32**. A request with closed arguments (from a root,
  or from an instance with no type arguments) starts a chain at its own
  depth; any other inherits its parent's base, raised to the deepest type
  the parent's source body writes closed. So a type the program writes,
  however deep (`List[List[...]]`, bounded only by the checker's type-size
  limit), costs no depth: its drop and method instances shrink level by
  level. Only a chain that substitutes a type into a larger one grows, as
  Swift's generic specializer stops a specialization whose substitutions
  grow past its caller's.
- **Chain length** counts consecutive generic requests. Its default
  limit is **256**. An instance with no type arguments starts a new
  chain, since no type passes through it. A call whose arguments nest
  less deep than its parent's consumes none, nor does drop glue reaching
  a part of a type no deeper than the parent's arguments: the drop and
  method instances of a written nest shrink level by level. Each instance
  caches its base, depth and count, so request chains cost constant work
  per instance. A complete normalized specialization key already in
  the instance table reuses that instance, including ordinary recursion.
  A raw reference permission erased by classification does not grow the key.
- The walk is breadth-first in content order, so the first instance over
  either limit is the same on every run.
- The diagnostic `instantiation-too-deep` points at the generic call that grows the type, and shows the first
  three and the last instance of the chain, with types printed in full.
  A derive instance's body is its template method's, so its call stands
  in the template's module, not the deriving one's.
- This is a build error, reported by `hd build`, `hd run` and `hd test`,
  with no boxed fallback. `hd check` does not report it, since it does
  not collect. Two checks report the same code earlier: a private row
  that grows by polymorphic recursion
  ([docs/compiler/type-checking.md (type checking) §5.5](type-checking.md#55-private-rows)),
  and a generic call cycle of one module whose type arguments grow
  (`types.generic.polymorphic-recursion`, `selfhost/src/check/grow.hd`). So the
  limit catches growing normalized instances reached through a bound or
  a trait value, and cycles that span files.

### 13.5 Dictionaries: Trait Values And GADT Evidence

- **Vtables follow the trait record's shape** (docs/compiler/type-checking.md (trait solver) §9.2).
  A vtable is static data: one function-table slot per method of the
  trait itself that keeps one (below), in declaration order, then the
  address of each direct supertrait's own vtable at the same type, in
  declared order
  (`selfhost/src/tables/slots.hd`; docs/compiler/wasm.md §23.8).
  Supertrait slots are never copied, so a diamond such as
  `Error < Display & Inspectable` shares one `Display` vtable. A
  coercion to a trait value never allocates a vtable.
- **Only called methods keep a slot**. A slot is read
  only by a call through a trait value (`Target::Dyn`, a function
  reference's adapter included), so a method that no such call in the
  program names gets no slot in any table of its trait, and no
  implementation or default body of it is collected for one.
  `Collected.slots` (`selfhost/src/mono/program.hd`) is the one list every table and every call numbers
  slots by; parent pointers and drive slots follow it
  (`DynPaths` of `dyn_graph.hd`, `selfhost/src/emit/signed.hd`). Collection is rapid
  type analysis (Bacon and Sweeney, OOPSLA 1996), as Go's linker
  `deadcode` pass keeps a converted type's method only once an
  interface call names it: a table built before the first call of `m`
  leaves `m`'s slot pending, and that call (`Cx::note_dyn`) resolves
  every pending slot of `m` once. Cost: one visit per slot of a built
  table, plus its target. After the worklist drains,
  `fold_slot_facts` (`vtables.hd`) hashes for each instance
  (`Collected.slot_facts`, which its unit's key holds) the kept slots of every trait whose table layout its code may read (a
  trait value type among its values, through references; its row keys;
  a function value's row keys), with their supertraits, and the final
  digest of every table it built. Cost: one visit per table, per trait
  (memoized), and per record. Kept anyway: every slot of a REPL input's
  tables, which later inputs call (`Collected::all_slots`), and every
  slot of a compiler-supplied trait, whose `runtime_type` slot the
  `runtime_type` and downcast intrinsics read with no call site. The
  method decides use, not the receiver's type: a call of `m` keeps `m`'s
  slot in every table of its trait, as LLVM's virtual function
  elimination (GlobalDCE over `llvm.type.checked.load` and
  `!vcall_visibility`; clang's `-fvirtual-function-elimination`,
  rustc's `-Zvirtual-function-elimination`) keeps the entry at a
  loaded offset in every vtable compatible with the call's static type.
  Unlike LLVM, which only drops the dead entry's function and keeps the
  layout, hd drops the slot and renumbers, since every table and every
  call is in one link.
  wasm-opt's `--remove-unused-module-elements` keeps every function a
  table segment names, so it cannot drop these bodies after the fact.
- **Trait values** are `(data, vtable)` pairs (docs/compiler/wasm.md
  §23.19). A call through a trait value loads the slot from the vtable
  and makes one `call_indirect`.
- **Bindings live in the vtable key.** A `dyn Tr[A,
  Item = T]` type keeps its bindings in the pool (`TraitValue.bindings`,
  interned in sorted order, so binding order never makes two types,
  `trait.dyn.binding.identity`). Emission lays a vtable out per *key*:
  the trait, its arguments, and the binding of every associated type the
  trait reaches. The value's own bindings join those its
  supertrait list fixes (`trait C < S[Out = U]`), so the key is the same
  however the bindings were spelled. A slot's signature substitutes the
  class `REF` for `Self` and then reads each projection of `REF`
  (`Self::Item`) from the key's bindings
  (`trait.dyn.binding.signatures`), so the slot of `get` in `dyn
  Supplier[Item = i32]` returns an `i32`, and `dyn Supplier[Item =
  string]` gets a vtable of its own. A parent field's key is the
  supertrait with its supertrait-list bindings plus those of the child's
  bindings it reaches (`trait.dyn.binding.widen.reference-values`), so widening still
  reads one parent field. Requirement-key vtables use the same key, so a
  `$ Store[Item = User]` provider's `load` returns a `User`. A trait's
  layout hash covers its supertrait list, whose bindings shape the key.
  A projection and a binding name the item of the trait that declares
  the associated type, which resolution finds through the supertraits
  (`selfhost/src/resolve/assoc.hd`, docs/compiler/type-checking.md (trait solver) §4.1): `dyn NamedSupplier[Item =
  i32]` binds `Supplier.Item`, the item `Self::Item` in `get` names, so
  the lookup is by item, never by name. A `dyn` type also takes the
  bindings its supertrait lists fix, so `dyn Count` under `Count <
  Supplier[Item = i32]` is `dyn Count[Item = i32]`.
- **Delegated implementations are ordinary ones.**
  Once a unit's items are lowered, `impl Tr for C by E` gets, for each
  associated type of `Tr`, the binding `<F as Tr[A]>::Name`, where `F` is
  the embedded field `E`'s type at `C`'s arguments (docs/compiler/type-checking.md (trait solver)
  §3.10), and, for each method of `Tr` with a receiver that its body does
  not write, a forwarding method item with the trait method's signature
  at `Self = C[...]` (`selfhost/src/resolve/delegate.hd`). The checker
  writes each forwarder's TIR as `Tr::m(self.E, arguments...)`, a
  trait-method call at the part's type with the part's evidence
  (`selfhost/src/check/delegate.hd`), as it writes `@error` bodies (§13.14). So
  selection, instances and vtable slots see a written impl: a slot
  points at the forwarder's instance, which calls the part's method; a
  rest parameter passes on as the list it is, and a default method runs
  the part's default with the part as receiver (no overriding). A part
  that does not implement `Tr` gets no forwarders; the header reports
  `invalid-delegation`.

- **A method with its own type or row parameters** has no slot and no
  call through a `dyn` value (`trait.dyn.member.type-param`). Under a bound
  at a trait value, its default body runs at the reference type.

### 13.6 Tuples, Arity And `join!`

There are no variadic generics. Tuples are ordinary types:

- `Args < Tuple` instantiates like any type parameter, so `f(args...)`
  is one instance per tuple type.
- Tuple `Eq`, `Ord`, `Hash` and `Debug` are instances of std's tuple
  templates. The checker records an `Impl`
  choice of the template, and collection instantiates the template's
  instance per tuple type, like any impl. A user library's tuple
  template works the same way. No body is generated per arity.
- Only sealed traits are `Builtin` (`Any`, `AnyVal`, `AnyRef`,
  `Inspectable`, `Tuple`, `Suspend`; `Num`, `Integer` and `Float` are
  std's written impls, docs/compiler/type-checking.md (trait solver) §3.9). Those with methods get a
  body that the emitter generates per primitive or shape, such as `type_id` and
  `downcast` for `Inspectable`.
- **A tuple's `Structure`.** A tuple template's
  body calls `Structure::walk` (and `describe`, `build`, `name`, `facts`)
  on its `T`, a `Bound` choice, and the spec has the compiler generate the
  tuple's `Structure` while it instantiates the template
  (`annot.tuple.structure`, `.members`, `.rest`, `.build`). Checking keeps
  the `Bound` choice; only codegen meets a concrete tuple. There, the
  trait-solver §3.9 `Structure` row answers a concrete tuple type with
  `Builtin(Structure)` (a declared type still gets its derivation's
  generated methods, §12.3). Collection lowers each `Builtin(Structure)`
  method per tuple type as a compiler-supplied instance, keyed by the
  tuple type like any instance and cached the same way. Its body comes from
  the same generator that writes a declared type's `Structure` at check
  time: the generator is a TIR builder over a target's member list, with
  no checker state, and a tuple's members are its
  elements `_0`, `_1`… (`annot.tuple.members`), and a rest element is its last member, of type `List[T]` (`annot.tuple.rest`). No body is
  generated per arity; one is generated per tuple type that a program's
  instances reach.
- **The tuple row.** It answers every tuple type, with no mode:
  rows read no context, so their memo entries must not depend on who
  asks. Checking never asks it at a concrete tuple, since `Structure` is
  named only inside a template (`annot.structure.named-positions`), where
  a tuple template's `T` is a parameter that the environment answers. The
  generator is `selfhost/src/structure`: a `Target` (type, `name()`,
  variants with their members and how each is read and built: fields,
  payloads or tuple elements) and a `Cx` (the run's names and an `Items`
  view of declarations). The checker builds a derivation's target and
  gets hidden methods of the derived implementation, handles included
  (§12.3). Collection asks the driver which methods and factories the
  compiler writes at a tuple with `method`'s, and then for each instance's
  body, as for any instance; the driver takes it from `supplied`: the body
  belongs to the trait method itself, its signature the trait's with
  `Self` replaced, so the instance is `(Structure.m, [tuple, own
  arguments])`, keyed like any instance. A tuple has no implementation to
  hold hidden handle methods, so its handles are built where the
  traversal passes them, and their closures are instantiated per walker.
  Both a `Builtin` callee choice and `select`'s `Builtin` answer go
  through it; a `None` keeps emission's own lowering (`Inspectable`).
  `Collected::supplied` holds only the bodies written for an intrinsic
  at one type, and emission reads them there. A rest member is read as the last element and
  passed to `w.rest` (`annot.walk.rest`); std's default `rest` panics
  instead of calling `member` (`annot.walk.rest.default`), and the checker
  builds no rest tuple value.
- `join!` is one intrinsic frame instance per tuple of child result types
  (§14.5). `race!` is an ordinary generic intrinsic over `T`.

### 13.7 Merging Byte-Identical Functions

`Link` folds two functions whose bodies would encode to
the same bytes, as a linker's safe identical-code folding does
(`selfhost/src/link/fold.hd`). Every reference to the other then
names the representative.

**Where equal bodies come from.** Each instance is emitted with exact
Wasm types (§15.2), so equal bytes come from type arguments with the same
Wasm layout (`List[u32].push` and `List[i32].push`), structs with the same
field layout, type parameters the body does not use, and identical small
helpers at different arguments (`rt:new/class-1` twins).

**The fold key.** A hash of the signature, the locals, the label lists,
a raw body's bytes and every instruction. A direct call hashes as the
callee's own key, or as a self call when it calls itself. A call to an
import, or into a cycle the walk below is still inside, hashes as the
callee's symbol. Table slots, descriptors, globals, statics and vtables
hash as themselves. The signature comes first: an `i32 -> i32` identity
and an `i64 -> i64` identity have equal instructions and must not fold.
A body with a call anchor also hashes its name and its inlined frames: a
panic's reported location reads the function's item and the anchor, and
that location is program output. Statement lines are not in the key.

**One walk, bottom up.** The keys are computed in one post-order walk of
the call graph, so a function's key is computed after its callees' keys.
`List[u32].push` and `List[i32].push` fold once their `Array` callees
have folded, with no rounds. Self-recursive twins fold. Mutually
recursive copies never fold, the pessimistic side.

**The representative** of a class is the member `Link` numbers first, so
it keeps its place and its name. The others get no body and take its
index. No section lists the aliases: a backtrace names the
representative.

A REPL session, which links against earlier inputs' numbering, and a
checked count audit, which reports each instance's counts by itself,
fold nothing. Every other build folds, in both pipelines (§12.6), with
or without origins, so both write the same bytes. The keys are content
hashes, so the result does not depend on threads.

Cost: one walk of every body and one map entry per function.

### 13.8 Positions

**Recursive descriptors.** A type naming a recursion group
([docs/compiler/wasm.md §15.3](wasm.md#153-recursive-types)) is
the group and a member index.

**Stable numbering.** An emitted body holds no
program-wide dense number that changes when something is added
elsewhere, apart from function indices in `call`, which the engine's
per-function cache abstracts, and the exceptions of
[docs/compiler/lowering-catalog.md](lowering-catalog.md#numbering) (type immediates,
direct constant globals, `ref.func`). Context key ids are content hashes written as
constants. An index space that leaves fewer than 95 percent of functions
hitting the engine's cache after one addition moves behind a getter.

**Positions.** A site or a statement line is an **anchor**: the item's stable
path and the index of a TIR instruction in its body. Instruction indices
do not move when a comment or a blank line is added, so the TIR hash
leaves the span columns out, and so do the fold key and
`prog_key`. A panic's reported location is still program output, so an
anchor is resolved against the current sources whenever a location is
printed:

- `hd run`, `hd test` and the playground keep the anchors in the linked
  module's `hd.lines` (§13.10). On a panic or a failing
  test, a job of the `driver` stage looks the anchors up in the modules' current
  `check` entries (`selfhost/src/diag/frames.hd`): one says which code line
  each instruction stands on, or how many newlines below it, and the file's
  skim says which line that is. That is one pass over the program's line
  table, once for a program and only when a location is printed.
- `hd build` keeps the written `hd.lines` rows anchored and adds an
  `hd.positions` section with each row's line and each function's file
  and printed name, without columns, which the same job writes.
  A tail lists the rows whose value a debug build would have named
  (`flow.panic.report.fallback`), each with its local, so a module that runs
  far from its sources gives the same advice.
  The cached `link` entry stays anchored.

So a comment edit above a panic changes the line it reports and nothing
that is compiled or cached.

### 13.9 What Instances Cost

| Cost | Control |
| --- | --- |
| number of instances | reachability; folding; rows are not type arguments |
| emission time | one walk of each instance's owned body |
| type section size | structural canonicalization and dedup at link (§15.3) |
| machine code | the engine's per-function cache |

No per-item instance budget exists: reachability and folding bound the
count.


### 13.10 The Link Step

`Link(P)` emits every instance of the program in one task, on one
thread (`selfhost/src/link/program.hd`), and links them into one module.

- **Order.** Instances, runtime helpers, imports and static data are
  numbered in content order, so the bytes do not depend on threads or
  task order (docs/compiler/wasm.md §15.8). The order does not keep
  indices stable: inserting a function with a smaller key renumbers every
  later one, which the engine's per-function cache abstracts for `call`.
- **Function table.** One active element segment fills the table with
  every function a closure value or a vtable slot names; `call_indirect`
  calls through it. A REPL session's table may grow; a program's has a
  fixed size.
- **Cleanup.** The link-time Wasm cleanup runs over every function
  (`selfhost/src/link/link.hd`; docs/compiler/tiering.md §2.2).
- **Exports**: `hd.init`, `hd.poll`, `hd.wake`, the exchange buffer, and
  test entries (docs/compiler/wasm.md §15.4). A package's unit-test
  program exports one init function per module with tests instead of one
  `hd.init`; each runs exactly the init groups its module reaches, in
  the module cycles' order (docs/compiler/engines-and-test-runner.md §19.1).
- **Custom sections**: `hd.lines`, then the compact `hd.names` in a
  release build, so release omits the standard `name` section, or `name`
  otherwise (docs/compiler/wasm.md §15.9).

The `link` entry is keyed by `prog_key` (§11.3). Link is serial per
program and linear in output size.

`prog_key` changes with every body of the program's modules, and the
collected program only with those that it runs. So a build whose link would
read what the program's last one read takes that module and starts no linker
(`selfhost/src/program/last_link.hd`).

### 13.11 Function References Become Adapters

Check builds an `ItemRef` node for a function used as a value
(`selfhost/src/check/fnref.hd`: the item plus its instantiated
type arguments). Emission turns every `ItemRef` into a value by
generating one adapter per instance, reusing the closure representation
(docs/compiler/wasm.md §23.19); no new runtime form.

For each reference kind of spec 07 (`fn.ref.*`, generic function
values):

| Kind | Example | TIR node | Adapter instance key | Adapter body | Receiver |
| --- | --- | --- | --- | --- | --- |
| plain function | `scaled`, `identity` as an argument | `ItemRef(item, args)`; args solved from the call/expected type, defaults applied, error if unsolved (`fn.type.generic.*`) | `H("adapter", item path, canon(args))` | forward `(args…, ctx)` to a `Call` of the item instance | none |
| unbound method | `Counter::bump` | `ItemRef` | as above | forward `(receiver, rest…, ctx)`; receiver first (`fn.ref.unbound.receiver`) | caller supplies it |
| bound method | `counter::bump` | a `Closure` node wrapping the adapter, capturing the receiver | as above (the receiver is data, not a type argument, so one key serves every receiver value) | read receiver from `env[0]`, forward `(rest…, ctx)`; a `&mut self` receiver is captured as its address, taken at creation, which needs a writable place (`fn.ref.bound.address`, `fn.ref.bound.address.writable`) | evaluated once at creation and captured (`fn.ref.bound.capture`) |
| associated function | `Counter::zero` | `ItemRef` | as above | plain forward | none |
| explicit type arguments | `Json::decode::[User]`, `Box::[i32]::get` | `ItemRef` with `b` = the written arguments | as above | plain forward | none |
| trait-qualified | `Trait::name` | `ItemRef` after `select` resolves `Self` from the expected type (`fn.ref.trait-self`; unsolved is `cannot-infer-type`) | as above | plain forward | none |
| suspending | `Store::load` | `ItemRef` of `fn!` type (`fn.ref.suspending`) | as above | plain forward; suspension is the caller's `CallValue` business, as for closures | none |
| variant constructor | `SyncError.Fs` as a value | `ItemRef` | as above | call the constructor (one lowering; no inline tag construction) | none |

Collection (§13.2) scans `ItemRef` like a call: it pushes the adapter
instance and the underlying item instance with the substituted
arguments. The adapter's TIR is synthetic (no source body): parameters
`(env, args…, ctx)`, one `Call` of the item instance, return its
result. Rows are not type arguments (§13.9), so one adapter serves
every caller row; the context passes through untouched (`RowSubsume`).
An adapter adds 1 to the instantiation chain (§13.4). A target emission
lowers at each call (an intrinsic, a built-in family's method, a trait
method at a trait-value `Self`) is called from a body collection builds
(`adapter_call_body`): the item's parameters as the operands of one
`Call`, returning its result. The driver runs the ownership passes over
it (`ProgramEnv::own_generated`), and it is the adapter's instance body.

Wasm shape: the reference value is a function value `(code,
environment)` whose code is the adapter's function-table slot and whose
environment holds the bound receiver, if any, or is 0. A call is one
`call_indirect`, or a direct call when collection knows the target
(docs/compiler/wasm.md §23.19).

Footprint per adapter: one Wasm function (a forwarder, tens of bytes;
its type section entry dedups at link) plus, for bound references, the
receiver already allocated by the creator. Merging (§13.7) folds
byte-identical adapters, and bounded inlining can inline an adapter at
a known-callee `CallValue` site. Per §13.9's table, adapters are bounded
by reachability: only (item, type arguments) pairs actually referenced
as values exist.

### 13.12 Maps

`Map[K, V]` is a std struct (`lib/std/collections/map.hd`): its hashing,
probing, insertion order, removal and cursors are hd, monomorphized as any
generic code is, so collection pushes no map target of its own. The one
primitive is `map_hash_seed`, which the emitter answers with the recorded
run seed mixed with a per-run counter (`std-hash.map.foldhash-fast`).

### 13.13 Omitted Arguments, Default Bodies And Derived Facts

Check emits one `DefaultCall` per omitted argument, carrying the default
body's `DefId`, type arguments and earlier argument values. Collection
uses `Target::ConstDefault` for a body containing one non-string scalar
constant, so emission pushes that value directly and creates no default
instance (`scalar_constant`). Other defaults have shared body instances;
the call feeds earlier arguments to them once, in declaration order
(`fn.default.eval`). It lends each earlier argument that does not copy
as a shared borrow (`fn.default.earlier-borrows`):
the default body owns none of them, and the call consumes its arguments
as any call does.

Footprint per function with D defaulted parameters, per distinct type
tuple that reaches it: one instance per default body (the default
expression's code, often a few instructions), plus one call sequence
per omitted argument at each omitting call site. Monomorphic
functions pay D small bodies total, shared by all callers; constants
pay nothing.

Derived defaults and facts use the same shapes. A derived
member's default body is an ordinary instance keyed by (default body,
substituted type arguments) and pushed by collection step 6. A
derived fact gets one lazy global per (fact, type arguments), since
its value can differ per instantiation, filled by its body's instance
on first read (§12.3); the getter is shared. Collection records fact
getters with their instance arguments (step 8), so each instantiation
resolves to its own global.

### 13.14 `@error` Derivation

`@error` is a compiler intrinsic, not an ordinary decorator
(`annot.error.intrinsic`), and for an error type `E` the compiler
generates `impl Display for E`, `impl Error for E`, and one
`impl From[P] for E` per `@from` member (`annot.error.generates`),
as ordinary implementations under ordinary coherence and overlap
(`annot.error.ordinary`, `annot.error.hand-written`).

No `std.error` template writes them: a template (§13.6) cannot see the
variant payload names, the shared fields, or the message scopes
(`annot.error.message.checked`), and compiler-supplied solver rows
answer only whether a sealed trait holds. So each `@error` site
generates its bodies:

- `Display::to_string`: a match over the variants. Each arm builds
  its interpolated message (`annot.error.message.*`); a transparent
  variant or struct forwards to its member
  (`annot.error.transparent.display`). Needs no imports
  (`annot.error.no-use`), as `error-without-import.hd` requires.
- `Error::cause`: a match returning the `@from`/`@source` member, or
  `.None` without one (`annot.error.cause.*`); an `E?` source matches
  `None`/`Some`; a transparent member returns its own `cause`
  (`annot.error.transparent.source`). The cause member's type must
  implement `Error`, checked as any bound
  (`annot.error.cause.type`).
- `From[P]::from` per `@from` member: construct the variant (or the
  data value) holding the payload. The `?` operator's conversions
  then dispatch through these impls ordinarily.

Resolve sees the generated impls exactly like hand-written ones, so
coherence and the hand-written overlap errors fall out with no extra
work. Collection instantiates each used body per type arguments, as
for any impl. Footprint per error type: one `Display` body, one
`Error` body, and one `From` body per `@from` member, each the size
of a small match, plus the pooled message literals — all shared
across call sites at the same instantiation and folded when identical
(§13.7).

Resolve lowers each error type's
headers as ordinary impls (`selfhost/src/resolve/item.hd`), and the
checker writes their bodies directly (`selfhost/src/check/error.hd`) rather
than instantiating a std template: a message needs its variant's scope
(named, `_N` and shared members, not `self`) and its source spans for
diagnostics, which the `@derive` template path cannot give. An error
type with no cause omits `cause` and takes the trait default.

### 13.15 Integer Widths

Values of sub-word integers live as `i32` scalars in
locals, packed `i8`/`i16` only in fields and array elements
(docs/compiler/wasm.md). Field and array loads sign- or zero-extend, so
every sequence below starts from a full-width exact value.

Per operation and width, with `w` the bit width and `m` the mask:

| Operation | 32/64-bit | Sub-word (`i8`/`u8`/`i16`/`u16`) |
| --- | --- | --- |
| `+`, `-`, `*`, `**`, unary `-`, checked (debug/test) | widen to 64 bits (`i64` ops), compare against the type range, panic `integer-overflow` outside it | same in 32 bits (exact: no two `w`-bit values overflow it), range-check against the type's range |
| same, release | the Wasm op (wraps natively) | the Wasm op, then mask to `w` bits and re-extend to canonical form |
| `wrapping_*` (every build) | the Wasm op | the Wasm op, then mask and re-extend, as release above |
| `saturating_add`/`sub` (never panics) | unsigned: wrapping op, carry/borrow test selects the bound; signed: sign analysis selects `MIN`/`MAX` | exact in 32 bits, then clamp to the type range with selects |
| `checked_*` | as checked, but the overflow flag selects `.None` instead of panicking | as checked, selecting `.None` |
| `abs_diff` | `(a > b) ? a - b : b - a` in unsigned arithmetic | same, on the extended values |
| narrowing cast (never panics) | `i32.wrap_i64` / extends | keep the low `w` bits (`types.cast.wrap`), re-extended: `300 as u8` is 44 |
| `count_ones` → `u32` | `i32.popcnt` / `i64` popcnt plus extend | mask to `w` bits first, then popcnt (`-1i8` counts 8, not 32) |
| `leading_zeros` → `u32` | `i32.clz` | mask, `clz`, subtract `32 - w` (zero gives `w`) |
| `rotate_left`/`right` | native `rotl`/`rotr` | `((x << n) \| (x >> (w - n))) & m`; shift counts masked to `w` in release, `invalid-shift` panic in debug unless valid |
| `<<`, `>>` | `shl`, `shr_s`/`shr_u`; count validated in debug (`invalid-shift`), masked to the width in release | same, on extended values, result masked and re-extended |
| `/`, `%` (every build, `types.arith.always`) | a zero divisor panics `integer-division-by-zero`; `MIN / -1` panics `integer-overflow` (`types.arith.min-division`), tested before `i64.div_s`, which would trap; `MIN % -1` is 0 (`types.arith.min-remainder`) | same, range-checked |

The checked/wrapping choice is selected by the build profile for the
operator forms (`types.arith.checked` vs `types.arith.release`): each
operation of an elaborated body states it, or that a proof made the check
needless, with the panics it tests for (docs/compiler/tir.md, invariant 19),
and `selfhost/src/emit/arith.hd` only picks the instructions. It is selected
by the method name for the explicit `checked_*`/`wrapping_*`/
`saturating_*` forms (identical in every build,
`types.arith.always`). Cache entries are per profile: debug-checked
and release-wrapped sequences never share a cache entry.

The operators carry the widths. Casts, `<<` and `~`
end canonical; a 64-bit `*` is checked by dividing the product back,
and a 64-bit `MIN / -1` is tested before `i64.div_s`. The `std.num`
methods stay ordinary hd over those operators, as
`spec/std/num.md` says, so they get no dedicated sequences above.

`Pow` is one `Prim`. An integer base runs
square-and-multiply over the exponent widened to 64 bits, with each
product the checked multiply above; a square is made only while exponent
bits remain, so no product exceeds the final magnitude and a result in
range never panics. A float base calls std's implementation of its own
width: `libm_powf(f32, f32) -> f32` or `float_pow_f64(f64, f64) -> f64`
in `lib/std/num.hd`, the same functions the inherent `powf` methods call.
Collection follows a reachable f32 power's implicit call to `libm_powf`,
so programs without one allocate none of its static table data. The Wasm
emitter calls the one of `Link.float_ops` it needs; f32 power does not widen
to f64 power and narrow. Both are the musl libm 1.2.5 ports, with
IEEE 754 clause 9.2 special cases and results within 1 ULP. No host import
is involved, so every host gives the same bits apart from NaN sign/payload.

Floats use the instructions of their own width, so
`f32` `+ - * /`, negation and the comparisons round once to `f32` and
follow IEEE 754 for NaN, infinities and signed zeros. Floating `%` is a
call of std's private `float_rem_f64` (`lib/std/num.hd`), C `fmod`:
exact, with the dividend's sign, and NaN for a zero divisor, an infinite
dividend or a NaN operand. A floating-point quotient does not give the
remainder (`a - b * trunc(a / b)` rounds twice), so the function works on
integers. It splits both operands into a 53-bit significand and an
exponent (subnormals normalized with `clz`), then subtracts the divisor's
significand from the dividend's where it fits, doubling once per step of
the exponent difference, as musl's `fmod` does. The loop runs at most
2045 times and every step is exact, so there is no rounding to argue
about. An `f32` operand pair is widened, remaindered, and narrowed: the
remainder of two `f32` values is an `f32` value, so the narrowing is
exact. Casts are one `convert` lowering: `f32` to `f64` is `promote`,
`f64` to `f32` is `demote`, integer to float is the `convert` instruction
(one rounding, ties to even, also at `i64`/`u64` to `f32`), and float to
integer is `trunc_sat` (`i32.trunc_sat_f64_s` and kin), which gives the bound for an overflow or an
infinity and 0 for NaN. The 8- and 16-bit targets saturate to `i32`
first and clamp to the type's range, which agrees with saturating
directly because the clamp is monotone.

### 13.16 Supertrait Calls Through A Trait Value

The spec exposes transitive supertrait methods on every dynamic value
(`trait.dyn.value-methods`, `trait.dyn.supertrait-methods`) and lets
a `dyn` child widen implicitly to a supertrait value
(`trait.dyn.widen`, bindings kept per `trait.dyn.binding.widen.reference-values`).

A child vtable holds its own methods' slots plus one vtable field
per direct supertrait (the `Supertrait` coercion reads the parent's
vtable field from the child's vtable). A supertrait method
call through a `dyn Sub` value is two loads — parent vtable, then
slot — and one `call_indirect`, reusing the ordinary trait-method call shape. No flattening: parent
method code is referenced once per (type, declaring trait), not once
per child trait.

Widening `dyn Sub` to `dyn Super` allocates nothing: it keeps the
payload and reads the parent's vtable address from the child's vtable,
one load per level (`Supertrait` coercion; `selfhost/src/emit/dyn_value.hd`, `widen`).
Reusing the child vtable as-is would need its method slots to match
the parent's layout, and this design does not flatten. Child-only
methods become unreachable (`trait.dyn.widen` drops them,
`trait.dyn.no-narrow` never returns).
Vtables exist per (concrete type, trait) pair (§13.2 step 5),
extended by the associated-type bindings the pair carries.

Footprint per trait value stays two words. Per (type, trait) in the
used hierarchies there is one vtable of own slots plus parent
fields; method bodies are shared with the direct-call instances.


### 13.17 Build Profiles And Pipelines

The spec has three profiles: debug (checked), release (wrapping) and
test (always checked), and a separate, unobservable pipeline choice (dev
or optimized). The driver takes the profile as a build input
(`Packages::build_profile`) and the pipeline as a target and level
(docs/compiler/optimizer.md §5); `hd test --release` stays checked and only
switches pipelines. The profile joins `prog_key`, and the
pipeline hash joins every key, so debug, release and test entries, and
dev and optimized ones, never share cache entries. Keying is enough: a
prebuilt module records nothing further, and a mismatch is a miss, never
a miscompile.

Per profile, at emission: debug and test bodies state checked arithmetic,
and release ones wrapping, which emission writes as §13.15 shows. `dbg` never
reaches emission in a release build: Check rejects it there
(`module.dbg.release`), while test builds, `hd test --release` included,
accept it. A dependency `dbg` call is accepted with `dbg-in-dependency`
(`module.dbg.dependency`); its call-site record's root-package bit is
clear, so `dbg` prints nothing at run time (`module.dbg.body.root`). Release link writes `hd.names`
in place of the `name` section; the line table is separate, so release
keeps panic frames.

### 13.18 Provider Keys Carry Their Type Arguments

The spec keys providers by the whole trait reference — a generic key is entailed only by an
identical key (`req.row.entail.generic`), and a key occurs at most
once per row (`req.row.set.once`), so `Repo[User]` and `Repo[Post]`
are two providers.

The key is the full canonical trait reference: trait plus type
arguments (and bindings), compared as interned `Ty` values — pointer
comparison, no hashing cost. It is compared in three places, all by
the full key:

- **Check** (`require_key`, row entailment): exact. Duplicate keys in one row stay a Check error, so lookup
  never faces an ambiguous key.
- **Collect**: callee-record `(key, provider)` pairs carry
  full keys; matching a call's providers into a callee instance —
  including one provider per instantiation of a generic
  `fn f[T](... $ Repo[T])` — compares full keys, which falls out of
  instance keys carrying the type arguments. A type parameter named by
  a requirement key (the item's own row, a function type's row, a
  `$.with` key) is exact in the representation summary (§13.2), or the
  key would be erased.
- **Emission**: the provider list keys by full key,
  so `ProviderGet` for `Repo[User]` never matches `Repo[Post]`.
- **Host**: host capabilities are never generic — a generic key
  cannot come from the host (`nonhost-entry-requirement`) — so the
  host lookup path is trait-keyed. A function
  value's context ids are the low bits of the key's content hash
  (`canon` of the whole key, as a row's content order uses), so
  they include the arguments.

Cost per call: zero at run time (the same locals and the same
context walk); at compile time, one interned-`Ty` comparison per
lookup.

### 13.19 Development Fixture Roots

Collection of a fixture shares ordinary collection's work queue, specialization,
layout planning and depth limits. It accepts zero or many explicit roots;
their keys are returned in `Collected.extra`. Module initialization bodies
are collected as usual. Ordinary calls supply any generic instantiations,
and ordinary closure instructions collect their sub-bodies.

There is no executable entry in this mode. In particular, the collector
does not discover host-boundary codecs from the roots' requirement rows:
those rows are ordinary declared parameters, not capabilities installed by
a host. Only `collect` has the executable root, boundary discovery and
joined REPL behavior. The driver selects the fixture's source-defined
functions and methods and reports uninstantiated generic definitions; the
collector does not know the fixture file format.
