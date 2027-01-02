# Engines And Test Runner

Part of the [compiler design](ARCHITECTURE.md). The runtime and host
interface are in [crates/hd_host/DESIGN.md](../../crates/hd_host/DESIGN.md).

## 18. Execution Engines And Tiers

Two engines run a built program: V8 through Node (`hd_command::node`), and
hd's own, `native`, in the process of `hd` (`hd_engine`, with the host in
`hd_host`; [Native Engine](../../crates/README.md#native-engine)).
`--engine NAME`, or else `HD_ENGINE`, picks one. A released `hd` runs programs
on `native` by default. It is the `native` cargo feature of `hd_command`, off
by default, so a developer build runs them on Node. The REPL runs on `native`
only.

### 18.1 The Configuration Of `native`

The engine makes the same machine code in both pipelines of
[docs/compiler/tiering.md](tiering.md), which differ in the module that they
give it. `hd_host::EngineConfig` holds these settings.

| Setting | Value |
| --- | --- |
| multi-value, bulk memory, extended-const, tail calls, wide arithmetic | on; release output emits `return_call`, dev output none |
| compiler | QBE, a function at a time |
| memory | direct 64-bit OS virtual memory (aligned OS segments and a 3-level radix directory) on `native`, or Wasm linear memory on `wasm32`/`wasm64`; reference counts and the cycle collector of docs/compiler/wasm.md §23 |
| `epochs` | on for tests, the REPL, `--time-limit` and `--profile`; off for a plain run |
| `metered` | off; on for the program `hd` under `HD_WORK` |
| `max_wasm_stack` | 16 MiB, on a thread with 8 MiB more native stack |
| `compilation_jobs` | caller-selected, within `--jobs` |

- **Input.** The engine takes a linked program (`selfhost/src/low/program.hd`):
  tables whose rows have a fixed width, then the code. hd's own link writes it
  (`selfhost/src/link/image.hd`), with the functions in the low-level IR, into
  the section `hd.program` of a file that has no Wasm code. Of a Wasm file from
  elsewhere, which the engine checks, its stage makes one. The translation to
  QBE's input and the engine read the same tables, and a `.native` image
  keeps them without the code.
- **Parallel compilation.** Single-program CLI runs and a package's
  single test-module compile use the `--jobs` budget. Conformance and
  fixture pools compile serially within each module, since their callers
  already parallelize across small programs. The caller chooses; module
  size does not. Compiler threads start only on an in-process
  module-cache miss.

### 18.2 Compile Caches

- **Modules, in process only.** `hd_host::cache` keeps compiled
  modules for the life of the process: a 128-entry LRU per engine, keyed
  by the module bytes, for dev and test execution.
- **Native release artifacts.** Builds and installs for `native` emit `.native`
  through `Engine::precompile_module`, which holds the output and one function
  per thread.
  Dev, Node, and explicit `--format wasm` builds retain portable Wasm.
  Native execution maps the open image through `Module::deserialize_open_file`,
  the open-handle form of `deserialize_file`, without translating Wasm.
  A fixed tail locates hd's import/export and custom-section metadata,
  including original function-body offsets for source-position lookup;
  code and data are not copied into that projection. Source frames and
  host registration use the readers a Wasm run uses. Writers publish a new file
  atomically, preserving already mapped images. The Rust loader's unsafe
  contract is confined to the explicit native-artifact boundary.
  Source positions retained in the artifact symbolize the frames the engine
  supplies, those of a body in place of a call too.
  Source/manifest/toolchain and engine compatibility keys determine reuse;
  no accumulated cache-directory scan or native-image hash is needed for a
  direct run. Installed commands keep an artifact hash check.
- **Per-function machine code** (`selfhost/src/native`), kept as
  `clpack` entries of the compiled cache. The key is a hash of QBE's input for
  the function (`selfhost/src/native/unit.hd`), which abstracts direct call
  targets but not global indices, type immediates or constants, so emitted
  bodies hold no program-wide dense number besides call targets
  ([Numbering](lowering-catalog.md#numbering)).
- **One pack per program.** The engine asks for one function at a time, so a
  `clpack` holds every function of one program, keyed by what names the
  program over its edits and by `Engine::precompile_compatibility_hash` (target,
  settings, and the sources of QBE, the engine and the program that makes
  images). `hd run` names it by its sources' root, entry, profile and pipeline,
  `hd FILE.wasm` by the file's path, and `hd test` by package directory, program
  path and chunk index, so a different chunk order can cost hits. The name says
  only where to look. Each function inside is found by its own key, so a wrong
  name costs time, never other code. A REPL input has no name, and a pack of its
  own bytes.
- **The same module again is only linked.** A pack lists the code that its last
  module was linked of, so a warm `hd run`, `hd test` or REPL session neither
  checks, translates nor compiles it. The in-process module cache compares the
  complete Wasm bytes.
- **Of an edited module, only what changed is translated**
  (`selfhost/src/native/kept.hd`). QBE's input for a function is made of its
  code with what that names, the codes of the bodies in place of its calls,
  what a call reads of each function that it calls (its type, and whether its
  body goes in place of the call), and facts of the whole module: types, globals,
  tables, memories and where they lie. A pack keeps a hash or the value of each.
  A function for which none changed keeps its machine code and gets its new
  place. rustc marks a query's result green by the same rule. The
  linker gives static data and table slots numbers that an edit elsewhere leaves
  (`docs/compiler/wasm.md`, "Numbers that stay"). `HD_TRACE` has a
  `native: compiled N, reused N, translated N` event for each compile.
- **A pack stays as large as its program.** Code that no compile used for eight
  writes of its pack is dropped.
- **One pack per release artifact.** `hd build --release` compiles
  its `.native` through a pack keyed by the output path instead, so a
  rebuild after an edit compiles only the functions whose QBE input changed.
  The body of a small function is in its callers too, so its edit compiles
  those again. The image is byte-identical to a cold compile's.
  `hd install` still compiles whole.
- **Private entries.** A pack is machine code that the engine runs, so it is
  published with mode 0600 and read only when the reader owns it, it has
  one link and no group or other permission, and the path is no symbolic
  link (`LooseStore::get_private`, `PrivateCode`). On Windows the same rule is the
  file's owner SID and DACL: owned by the running user, with no ACE
  letting another trustee write, append, delete or change the ACL, in a
  `clpack` directory made and checked the same way; a store that fails
  is not used (`code_store/windows.rs`).

### 18.3 Instantiation

- **An `InstancePre` per module and host kind** (`TestEngine::prepare`):
  imports resolved once, so each instantiation skips name lookup. The
  host kinds are unit, integration and doc (with its runtime profile).
- **A `Store` per run or per test case**, with its own epoch deadline.
  The host sets no heap limit of its own (`hd_host::limits`).
  Dropping the store unmaps its memories.

### 18.4 The Browser Runner

The playground's compiler worker (`website/playground/src/worker.ts`)
builds the module. The run worker (`run-worker.ts`) runs it:
`WebAssembly.compile`, `instantiate` with the JS host's imports
(`host/web.ts`), and the poll and wake loop on that worker's event loop.
V8 starts every function in Liftoff, which suits short programs.

**Stop** terminates the run worker alone, so the compiler stays warm, and
the next run loads a fresh run worker. A module that imports a trait the
browser does not provide is refused before it starts.


### 18.5 The Host Of `native`

- **Host traits.** The host has the default profile's `Console`,
  `ConsoleInput`, `Clock`, `Args`, `Env`, `FsRead`, `FsWrite`, `Process`,
  `Random`, `Sys`, `Http`, `Net` and their handle traits, the `hd:rt` and
  `hd:prim` imports, `TestRunner` and `TestExecution`, and those that its
  embedder gives (`given.rs`), as the suites give the conformance runtime
  profiles (`selfhost/src/suites/fixtures.hd`). A module that imports any other trait
  is refused at load with a message naming it, except a package host trait
  its `hd.capabilities` contract describes: instantiation refuses that one
  unless an embedder registered a native provider for it.
- **Output contract.** Standard output is held until standard error is
  written or the run ends. A panic prints its report and exits with
  status 3; an entry's `.Err` is status 1 and `ExitCode(n)` is n. A stack
  overflow is `stack-exhausted` and a refused allocation `heap-exhausted`,
  which Node cannot report.
- **Waiting (`runtime/reactor.rs`, `runtime/io.rs`).** No host call blocks. A
  `.start` that cannot finish at once returns a handle. Timers and console
  writes complete in the reactor; a reader thread delivers standard input;
  an operation that may wait on the system runs on a thread of a pool
  (`runtime/pool.rs`) and delivers into its instance's reactor inbox. On
  Linux and macOS a program does `Process`, `Net`, `Http` and, on Linux,
  special files itself (`crates/hd_host/DESIGN.md`). The driver loop
  and `hd:rt` `block` wait on a condition variable for the next timer or
  delivery.
- **Native behavior, not Node's.** Providers use Rust's native errors and
  keep the spec's error variants, grants and deadlines; they do not copy
  Node's messages. A UTF-8 BOM stays file content
  ([`std-fs.read.text`](../../spec/std/fs.md#r-std-fs.read.text)).
- **Conformance.** `HD_CONFORMANCE_ENGINE=native` runs each runtime
  entry program on both engines and judges the `native` run;
  `native-only` runs in-process alone, never falling back to Node. CI
  runs the `native` mode.

## 19. Test Runner

### 19.1 Building

1. `hd check --tests`, then the test plan: **one test program per
   package**, holding every module's `tests:` cases and every integration
   test file's (`selfhost/src/modules/test_programs.hd`, the driver modes
   `CMD_TEST_PROGRAMS` and `CMD_TEST_PROGRAM` that
   `selfhost/src/command/test_jobs.hd` asks for), and one program per doc test,
   since a compile-fail doc test passes only when its build fails.
   - **Init per module.** The unit-test program exports `hd.test.init(j)`,
     which runs exactly the init groups module `j` reaches, and
     `hd.test(i, ctx)`, which polls case `i` (`selfhost/src/emit`). Each
     dispatches by a `br_table`, so an instance holds two test exports
     however many cases and modules it has: an engine that builds an
     exports object per instantiate does constant work there. Over 256
     cases or modules the dispatch splits into a tree of functions of at
     most 256 arms each ([wasm.md](wasm.md) §23.12), so no function's
     optimizing compile grows with the suite.
   - **Node version.** The host refuses a Node older than the repository
     `package.json`'s `engines.node`, and `hd test` reports that alone. A case's
     instance calls its own module's init, so every case runs in a
     fresh instance after its module's initialization
     ([`module.testing.instance`](../../spec/lang/10-modules.md#r-module.testing.instance)).
   - **Why one program.** Each program collects, links and compiles its
     own copy of the shared code: std's collections, formatting, `Debug`
     and the `std.testing` harness. With one program, shared code is
     collected, linked and compiled once. A suite large enough that its
     cases' instances cost more than another program is split into
     chunks (below); a small suite stays one program.
   - **Integration test files join it.** A program per file would
     collect, link and compile the shared code once per file. Each file
     is still checked as its own module and sees only the package's
     public interfaces. The environment is a case's, not a program's
     ([Test Environments](../../spec/cli/command-line.md#test-environments)):
     an integration case gets the package directory, the test grant and
     its file as `Args.program`; a unit case's row holds `TestRunner`
     alone, so the providers the program also binds are out of its reach.
     A case's `--affected` record stays its file's (`test FILE`).
   - **A build error in one module's tests** (such as
     `instantiation-too-deep`) is reported for that module's cases;
     the other modules' cases are built and run.
2. The package's executables are built first
   ([`cli.test.builds-executables`](../../spec/cli/command-line.md#r-cli.test.builds-executables)),
   in the test profile ([`cli.profile.test`](../../spec/cli/command-line.md#r-cli.profile.test)).
3. **`--filter` builds only the selected cases.** The filter is matched
   against the test plan's registration names, known after checking and
   before collection. The program's roots are the selected cases plus
   their modules' init exports, so `hd test --filter one` builds about
   one module's worth of code, not the package's. A build error that only
   an unselected case reaches does not appear under that filter; a plain
   `hd test` still reports it. `--affected` selects whole modules' cases
   the same way (crates/hd_command/DESIGN.md §7.4).

**Chunks.** Every case's fresh instance pays for its whole
program. On Node, `WebAssembly.instantiate` allocates per-instance arrays
sized by the program's defined function count, and the instance's garbage
collection walks them. One program of K cases and F functions, with F
growing with K, costs K × F: quadratic in the suite. The `native`
engine's `InstancePre` instantiate has no per-function cost. So on Node `hd test`
builds the package's test program as chunks: programs whose defined
functions are close to what their own cases reach. On `native` it builds one
program: a chunk would save its cases nothing, and would collect, link and
compile its own copy of the code that the chunks share. For the compiler's
own package, a cold `hd test --release` takes 166 s as one program and 189 s
as chunks (4 cores).

- **The price.** A case costs b × F, for a cost b per defined function
  per instance (instantiation and garbage collection). One more chunk
  costs a fixed c (collect, link and a worker thread), and links its own
  copy of the code its cases share, from the run's cached `owned` bodies,
  at ℓ per shared function. A chunk of k cases that reach
  F functions, of which its first case alone reaches S, costs each case
  b × F + (c + ℓ × S) / k. `CHUNK_PAGE` and `CHUNK_RELINK` of `selfhost/src/driver/request.hd` are c / b
  and ℓ / b in function-instances.
- **The partition** (`selfhost/src/mono/chunks.hd`). The collection of every case
  also chooses the cuts. The reach graph has
  a node per collected instance, vtable, init unit, and module group (its
  init units). Its edges are the collected call targets, vtable slots, unit
  bodies and dependencies, in compressed rows. A case's roots are its body,
  its report and its module's group. The cases are walked in content
  order. Each walk marks the nodes it reaches with the chunk's stamp, so a
  case costs only what its chunk had not reached. The chunk closes once
  k × (F − S) ≥ c / b + (ℓ / b) × S, where the two per-case terms balance,
  as a page size does. It ends before the closing case's module, so a
  module's cases and its init stay in one chunk. A module that began the
  chunk and is larger than one is split after the closing case. Each
  chunk walks each node it reaches once and each case at most twice, so
  the partition is linear in the chunks' reach sets. A program whose
  cases × functions is below the price of one chunk is not partitioned:
  a small suite is one program.
- **Building.** The whole-program ownership pass runs once over the full
  collection. Each chunk is then collected from its cases' roots and
  linked in parallel, numbering its cases and module inits from 0
  (`TestCase::chunk`, `Output::chunks`). The link entry stores the chunks
  behind a manifest of their case counts, so a warm run reads them
  without collecting.
- **Running.** `hd test` makes each chunk its own program, and each case
  names its chunk. On Node, a batch's programs compile at once and each
  takes the share of the `--jobs` budget its cases have, at least one
  worker. `native` makes one `InstancePre` per program. Results go through
  the one release cursor in content order. Output, case order and
  `repro:` lines are those of one program.
- **Cost test.** Each instance's work is pinned by count:
  "exports two entries and defines a function for each case"
  (`crates/hd_command/tests/command/tests/test_plan.hd`).
- **Prior art.** Bazel's `shard_count`, nextest's `--partition` and Jest's
  workers all split one built test target. Bazel and nextest split by
  index or hash across processes or machines. Jest splits by test file,
  and each file gets its own module registry. hd differs in three ways.
  A chunk changes what is built: it links only what its cases reach.
  The count comes from the price, not a user setting. Chunks
  are contiguous in content order and cut at modules, so reports need no
  reordering and a module's init runs in one program. Every immutable
  constant global of a chunk is still built per instance. The dispatch
  tree above bounds each function's size; chunks bound the
  instance's.

### 19.2 Listing Cases

- The `hd.runtime` section lists each case's export, name, kind (`it`,
  `it_each`, `it_prop`, doc test), file and line. The
  test plan (`Plan` of `selfhost/src/command/test_jobs.hd`) lists the cases in content
  order, after `--filter`.
- **`it_each`** rows are evaluated at run time
  ([`std-testing.it-each.rows-at-run`](../../spec/std/testing.md#r-std-testing.it-each.rows-at-run)).
  The first instance of an `it_each` case runs row 0; its `row(count)`
  call tells the runner the count. The runner then runs rows 1 to
  `count - 1`, each in a fresh instance.

### 19.3 Running

```text
work queue: (program, case) in content order
workers (--jobs): pull a case, then
    store = new store (limits)
    inst  = from_test(store, instance_pre.instantiate(store), case.module, case)
    inst.init()                         ;; hd.test.init(j): the groups its module reaches
    outcome = drive(inst)               ;; each poll runs hd.test(case, ctx)
    drop(store)                         ;; its memories unmapped
results: printed by the release cursor in content order
```

On `native` the program `hd` has the state of every case
(`selfhost/src/command/test_bodies.hd`): the engine of its
property, its snapshot and regression files and its temporary directories.
The Rust (`crates/hd_host/src/test_engine/runner.rs`) makes an instance, runs
one body in it and says how it ended. Each worker talks to the program over a
channel (`crates/hd_host/src/testing/body.rs`): an ordinary case is one
message, which the worker does not wait for, and so is each row of a table. It
waits for an answer after each step of a property, and where a body calls
`snapshot_file` or `temp_dir`. That wait is no part of the case's time limit.
Passing cases of a property run as a range that one answer names, so none of
them waits. While the program waits, no thread of its own does: a worker's
message is the answer to its question. A worker keeps the stack of one instance
for the next.

On Node, one process supervises the command's test programs (`host/test.ts`).
It compiles each module once and sends the `WebAssembly.Module` to fresh
worker threads by structured clone. A single `--jobs` budget schedules
each program's cases in parts across workers; a part keeps its property cases together.
Results carry their program index to the CLI's existing release cursor.
The process runs in the package directory, while each case keeps its own
grants, arguments, seed, snapshot paths and temporary directory.

- **A fresh instance per case**
  ([`module.testing.instance`](../../spec/lang/10-modules.md#r-module.testing.instance)),
  made cheap by `InstancePre`.
- **Host setups.** A unit test gets `TestRunner` alone. An integration
  test or doc test gets the default profile, `TestRunner`, the test
  runner's `Process`, the test grant, the package directory as its working
  directory, no arguments and closed input
  ([Test Environments](../../spec/cli/command-line.md#test-environments)).
- **`temp_dir()`** makes the case's directory on first call, and the
  runner removes it when the run ends
  ([`cli.test.env.temp-dir`](../../spec/cli/command-line.md#r-cli.test.env.temp-dir)).
- **Budget.** At most 1 ms of overhead per test, and 1,000 unit tests in at most 1 s warm (`unit-test-perf`). A fresh instance
  repeats all reachable initialization.

### 19.4 Property Tests, Panics And Timeouts

**`it_prop`.** One property test is one test case:

- The property engine, `lib/std/testing/engine.hd`, plans the cases
  ([`std-testing.runner.engine.apart`](../../spec/std/testing.md#r-std-testing.runner.engine.apart)).
  The program `hd` has it linked in, and for `native` keeps an `Engine` for
  each property that runs (`Property` in `test_bodies.hd`). For Node `hd test`
  builds the module once per toolchain (the goal `REQ_GOAL_ENGINE`, kept in
  the cache), and each worker there runs one instance of it
  (`PropertyEngine` in `host/cases.ts`) through `TestEngine` (`input`,
  `answer`). Either takes one step at a time: a property's start, then each case's
  run's record (its draw buffer's bytes, panic, frames and input text);
  each step answers the next case, a batch of generated cases, or the
  report. Outcome precedence, origins, the draw-buffer format check,
  reproduction, shrinking, validation, the regression file's format and
  the report texts are the engine's; the hosts run cases and keep the runs
  the engine names.
- The runner implements `TestExecution` on the host (`provider.rs`).
  `request` returns the case's `CaseRequest` through the exchange buffer;
  `buffer` names the case's draw buffer in the heap, which the runner
  reads at `show` or after a trap; `show` sends the input's `Debug` text.
- **A pass keeps the instance** for the next generated case, and so does
  **a discard** (a status in the draw buffer,
  [`std-testing.runner.discard-read`](../../spec/std/testing.md#r-std-testing.runner.discard-read)).
  **A failure** poisons it, and the runner takes a fresh one. The engine
  reproduces it, runs the shrink session over the recorded node keys
  (three passes written as a resumable state machine) and validates the
  result, each run a `Run` answer with its `fresh` and `keep` flags; the
  runner runs it and keeps the runs the engine names. A passing attempt
  keeps its instance for the next one (Q11); a would-be improvement from a
  reused instance reruns fresh before it is kept, and one that passes
  fresh makes the rest of the session strict, every attempt fresh, as state
  dependence found in reproduction and `hd test --shrink-fresh` do. The
  last improvement replays exactly in a fresh instance before it is
  reported, walking back on a miss
  ([`std-testing.prop.validate`](../../spec/std/testing.md#r-std-testing.prop.validate)),
  and the report shows the session's counters
  ([`std-testing.prop.counters`](../../spec/std/testing.md#r-std-testing.prop.counters)).
  A timed-out
  attempt ends the session on both hosts; on Node each attempt carries the
  report a stop gives (`fallback`), which the supervisor holds, so a stop
  reports and saves it
  ([`std-testing.prop.shrink-timeout`](../../spec/std/testing.md#r-std-testing.prop.shrink-timeout)).
- **One property runs on one worker.** Its cases may share an instance,
  so splitting them across workers would change their history and so the
  outcome. Workers run different properties in parallel instead, and the
  result does not depend on `--jobs`.
- **Regression file.** Saved streams replay first, and a new failure's
  shrunk stream is written to `__regressions__/`
  ([`std-testing.prop.regression-file`](../../spec/std/testing.md#r-std-testing.prop.regression-file)).
  The write runs after the guest finishes, outside the body's deadline, as
  a new file renamed over the old one.

**Not doing.** Owner choices for the engine:
- No caught panics: a caught panic leaves loan flags, tasks, scopes and half-changed objects with no recovery contract. An instance is not reused
  after a failure.
- No serialized engine continuation per attempt, and no rebuilding a dead engine from a host-side log after a Node timeout; shrinking stops instead.
- No migration of old regression files; an entry without a version header is ignored with a notice.
- No BigInt or two-half integer encoding: one `u64` index covers every range. No single length draw per collection, since it blocks element deletion.
- No drops on unwind, no region reset in `std.rt.alloc`, no memory snapshot restore on Node, and no libhegel or host-side engine: the engine is hd.

**`expect_panic`.** A matching category passes the case. The emitter exports no category or message globals. A panic
stub calls the `hd:rt` `panic` import before it writes its report, and
the host records the report's text from that call to the trap; a host
panic (`time-limit`, `heap-exhausted`, a deadlock) records its own. A
result carries that category and message (the Node
record's `category` and `message`), and `expect_panic`, a property's
discard and the conformance harness judge them, never standard error,
so a message that looks like a report line keeps its own category.

**`timeout`.** `report_timeout(millis)` sets the store's epoch deadline
and a reactor timer, so a busy loop traps and a pending host wait is cut
at the same moment. Either fails the case with `time-limit`. A case
without a `timeout` has no deadline unless `--time-limit` sets one; with
both, the earlier wins.

### 19.5 Reports

`selfhost/src/command/test_report.hd` judges and prints the results.

- **Quiet passes.** Passing cases print nothing; a summary line ends the
  run. `--format json` writes one record per case.
- **Each failure** prints its name, the panic category and message, the
  frames from `hd.lines` (docs/compiler/wasm.md §15.9), and a **repro
  command**: `hd test src/billing.hd --filter "sums prices"`. A property
  failure adds its seed; rerunning the repro replays the saved stream.
- **Order.** Results are printed in content order by the release cursor,
  whatever order workers finish in.

A failed `assert_equal` shows both values as `debug` renders them
([`module.testing.assert-equal-debug`](../../spec/lang/10-modules.md#r-module.testing.assert-equal-debug)).

Runtime `std.testing.skip` ends the execution instance with an ignored
outcome and its reason. The HD property controller handles this outcome
in every phase, without saving a regression. Guest cleanups do not
unwind; dropping the execution instance releases its host resources.

### 19.6 Tests In The Browser

The playground runs a program's tests in its compiler worker with the same
case loop as `hd test` on Node (`host/cases.ts`). The JS host implements
`TestRunner` and `TestExecution`, and runs the property engine module
that the web build ships beside the std bundle
(`tools/tasks/build-web-compiler.hd`). A property reuses the preceding
instance after a successful run when the property engine permits it
(`host/cases.ts`, `runPropertyCases`).

## 22. Resource Limits

The spec's resource limits (`cli.limit.*`, `flow.panic.heap-exhausted`,
`flow.panic.time-limit`) on `native`:

- **`--time-limit`.** A shared 10 ms epoch ticker (`runtime/epochs.rs`) and an
  absolute wall deadline per store; a wall-clock check stops an early tick
  from expiring a fresh store. Init, polling and reactor waits share the
  deadline, as do Http, Net and Process waits. Expiry is
  `panic: time-limit`, status 3. In `hd test` it applies per case and
  composes with `report_timeout`. Epochs cannot interrupt one blocked
  kernel call, such as a file read.
- **Heap.** No flag and no limit of the host's own. A linear-memory
  growth that the engine cannot satisfy panics `heap-exhausted`.
- **Stack.** `max_wasm_stack` from the profile traps as `stack-exhausted`;
  there is no stack flag.
- **On Node,** `--time-limit` is enforced by the Node host.
