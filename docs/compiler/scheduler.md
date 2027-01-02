# New Compiler Design: Scheduler And Task Graph

Part of the [compiler design](ARCHITECTURE.md).

## 6. Scheduler And Task Graph

### 6.1 Tasks

A run has two halves. The front half is a graph of jobs that is not known
when the run starts, and its loop is hd (`selfhost/src/front/coordinator.hd`). The
back half is three tasks in a row, which `selfhost/src/driver/run.hd` does:
`PackageResult`, `Collect` and `Link`.

The loop is one job of the front stage, `graph run`, that ends when the
front half does. Its jobs, as a trace and the task counts name them:

| Task | Job | For each |
| --- | --- | --- |
| `Parse` | `parse M KEY` | file, for `hd check` |
| `UnitIface` | `iface U` | unit that the run builds an interface of |
| `HeaderCheck` | `uses U`, `paths U` | unit whose interface the run does not build |
| `ModulePrep` | `check M ...` | module that the run checks: in a build, those of the root package, and of a dependency or std those that a `use` leads to or the compiler calls into (`selfhost/src/graph/reach.hd`) |
| `Together` | the jobs of `selfhost/src/check/together.hd` | question about several modules |

- **What there is to do is found on the way.** The loop is told of each job
  that ended (`Run.told` in `selfhost/src/graph/run.hd`) and says what may
  start now. A key can be computed only when the hashes it names are known, so
  "compute key, look up, take or build" is a step of the loop. Work whose
  stored row still holds becomes no job; the loop takes the row and goes on in
  the same call. A `check M` whose row does not hold looks up the `check` entry
  under the key that the loop gave it, and checks the module, in the same job,
  only on a miss.
- **A job never waits for another.** It starts when all that it reads is
  there. Modules and independent bodies within a module still run in parallel.
- **The back half.** `Collect` looks up
  the program's `link` entry; on a miss it collects the instances, and `Link`
  links the whole module. Both are single
  tasks whose per-item work maps on the run's map pool and folds in a
  fixed order, so their output does not depend on the thread count:
  Collect's ownership walk probes the store for a body's callees at once,
  and Link settles, decides loans for and emits each instance there.
- **Jobs of several modules.** Some rules need more than one module's
  check: the errors of a unit's modules together, the order of the
  statements in a unit's module cycles, what the package's crossing
  closures reach, and the overlaps of units that do not name each other.
  The loop (`selfhost/src/graph/together.hd`) starts each as a
  `Together` job as soon as the last check or interface that it reads is
  there, so on several threads they run beside the checks that are left.
  Most programs need none: a look at what each check found decides that.
- **What a job makes** goes to the driver as bytes (`made`, `found`), which
  other instances ask for, and stays in the instance that made it.
- **`HeaderCheck(F)` (stage B of
  [docs/compiler/resolution.md §4.10.1](resolution.md#4101-header-validation-stages)).**
  The interface build of F does it, after the interfaces of the units F
  uses, so for F's whole closure; a run that reuses the interface has a job
  for it. It checks written header types against their bounds,
  impl supertraits and supertrait bindings, derived newtype bases and
  delegation targets, and reports F's use diagnostics. Nothing in
  body checking waits for it: a module's `ModulePrep` notes whether a
  use of the module reports an error, which is what its body and finish stages ask.
  `PackageResult` starts after the front half, and `Collect` after
  `PackageResult`, so no program is built over an unchecked header. Its
  findings and use diagnostics are a `graph` entry keyed by `hdr_key`
  (docs/compiler/cache.md §5.2), looked up before it runs.
- **Closures and impl universes.** A unit's closure is a fold over
  the module graph's unit edges (`Reaches` of `selfhost/src/graph/reach.hd`):
  each unit's reach is computed once, as a bitmap in chunks that shares
  each chunk that a unit it uses holds whole. Each solving
  context (a module's bodies, a `HeaderCheck`) interns the units of
  its closure that carry argument-owned impls into one impl universe
  ([docs/compiler/type-checking.md (trait solver) §3.2](type-checking.md#32-owner-units)).
  - Equal lists get one id, so most modules of a package share one.
  - The id is a run ID. It keys the solver memo and never reaches a
    cache key or output; the keys hash the closure lists instead.
  - Every unit in a context's closure has its interface before the context's
    job starts, so universes add no wait.
- **Test-role checks.** A test run uses the ordinary `ModulePrep` task with role `test` for the root
  package's modules. A module's closure is the fold over
  its own unit, and in the test role also the
  unit of each module its `tests:` block uses, dev dependencies and
  `std.testing` included (docs/compiler/cache.md §5.3). The check
  key, the body check and its impl universe all read it, so a `tests:`
  block solves over the argument-owned impls of units only test code
  reaches. The role's `check` entry holds the `tests:` block's items. A
  `tests:` block's uses make no unit edge, so the test role's
  `ModulePrep(m)` waits for the interfaces of that wider closure.
- **Parsing is on demand.** Outside `hd check`, no `Parse` task is
  created. The task that misses parses the file it reads through a
  per-run slot, so a file parsed once in a run is not parsed again.

### 6.2 Threads

A run is called with a number of threads: `--jobs N`, else
`HD_JOBS`, else the cores less the busy ones, at least 1 and at most 8
(`cli.jobs.default`): the one-minute load average, or on Linux the other threads
that run now, where those are fewer.

- **One thread**, as in the browser: the loop does each job itself, in its own
  instance of the front stage, between two steps. Of the jobs that may start,
  the one of the highest rank comes first. A test may ask for a seeded choice
  (`Probe.order_seed`), which finds order dependence without threads
  ([testing the compiler](testing-the-compiler.md)).
- **Several threads.** Each worker is a thread with an instance of its own,
  and the loop has one more, which does no long job. A worker's mailbox holds
  the one job that it does next (`selfhost/src/unified/board.hd`). The
  loop fills the boxes of idle workers, waits until a job ended, and takes the
  answers of all that did. The jobs and answers are bytes, so nothing
  but the driver's tables is shared. Precedent: rustc's codegen coordinator.
  One lock and one wakeup a message: at module granularity a run has hundreds
  to a few thousand jobs, so the lock is free almost always.
- **The back half** runs on one thread (`pool::run`), whose batched maps
  (`par_map`) run on a rayon pool of as many map workers as the run has
  threads. The thread enters the pool from outside and waits without running
  other work, so every task and every map item starts at the bottom of a
  stack of `WORKER_STACK`, however busy the machine is: a rayon worker
  waiting in a `join` runs queued jobs on its own frames.
- **Members of a workspace** (`pool::run_pool`): jobs known before the run
  starts, each of which waits until an earlier one says that it is ready or
  ends. Its threads and map workers keep at most `threads` threads busy: a job
  holds one turn, which its waiting map lends to the map pool, and a map
  borrows only the turns of idle threads. Two busy sets of `threads` cost CPU
  time in wakeups, spinning and preemption and saved no wall time. A run
  inside a job, or inside a map item, stays on its caller, maps included.
- **A panic** of a worker stops the run and resumes on the caller. When the
  threads cannot be made, the work runs on the caller.
- **Granularity: items are the logical unit, not the scheduling unit.**
  The graph is per module, never one node per item: a module's
  bodies are one `ModulePrep` job, on one thread. A task per body would cost spawn and
  completion work comparable to checking a small body, and would scatter
  a module's bodies away from their shared scope tables. Determinism, fuel, cache keys and TIR stay per item;
  only scheduling coarsens.

### 6.3 Priority

Priority only affects speed, never output. The loop gives each job its
critical path as its rank (`selfhost/src/graph/run.hd`), and
`selfhost/src/graph/turns.hd` picks for a worker the ready job with the
highest rank, the first asked for among equals.

A job is near the one whose instance has what it reads: a unit's interface
near the parse of its last module that was parsed, and the unit's other jobs
and the checks of its modules near its interface. When the first ready job is
near another worker, a worker takes the first one near itself instead, and the
other's only when it has none, so no worker waits while there is a job. Each
job has one entry in the queue of all and at most one in a worker's; the entry
left behind is dropped when met, so a pick is O(log n).

### 6.4 Budgets, Cancellation And The Memory Cap

- **Fuel** is per body (§4.15). A memo hit charges its stored steps.
- **Cancellation:** none; every executor runs a graph to the end.
  `--max-errors` does not cancel checking: output is in content order, and
  counts in the summary stay exact.
- **The memory cap** is opt-in (§4.15). `hd_command` counts compiler heap
  bytes and exits the process with a report when the cap is crossed,
  cancelling no task.

### 6.5 Deterministic Output Assembly

1. **Content order everywhere.** Anything printed, hashed or used to
   break a tie is ordered by stable paths, source positions and codes,
   never by IDs, pointers or hash-map order. IDs have no `Ord`
   (§3.1), and output maps are `BTreeMap`s keyed by content.
2. **Local counters.** Inference variables, closure indices and generated
   names are numbered per body or per item, never per session.
3. **Print at the end.** Diagnostics are collected, placed in their files by
   one job (`selfhost/src/check/reported.hd`), sorted and printed after
   every task that can produce one has finished. Unit, coherence
   and init diagnostics can finish after the module's own bodies, so a
   per-module release would need a barrier on each such producer.
4. **Test results do stream.** `hd test`'s `Cursor` (`selfhost/src/command/test_report.hd`) walks cases in
   content order and prints a case's result once it and every earlier
   case have finished (§19.3).
5. **Cycle diagnostics** name the cycle's first member in source or path
   order, whichever thread found it.
6. **The summary** comes last, with counts over the whole run.
