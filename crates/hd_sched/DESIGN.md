# New Compiler Design: Scheduler And Task Graph

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

## 6. Scheduler And Task Graph

### 6.1 Tasks

```rust
pub enum TaskKind {                         // payloads: dense run IDs (file, unit, module, slot)
    Skim(u32), Parse(u32), UnitGraph,
    UnitIface(u32), HeaderCheck(u32),
    ModulePrep(u32),                        // prep, then on a miss the Body and Finish stages
    Together(u32),                          // a job over several checked modules
    PackageResult,
    Ext(ExtTask),                           // Collect, Link
}
struct TaskNode { kind, waiting_on: u32, successors: Vec<TaskId>, state, priority: u32, ready_seq: u64 }
pub struct TaskGraph { nodes: Vec<TaskNode>, ready: ReadyQueue, seq: u64, finished: usize, work: u64 }
enum ReadyQueue { Fifo(VecDeque<Entry>), Priority(BinaryHeap<(u32, Reverse<usize>, u64)>), Shuffled(u64, Vec<Entry>) }
```

`hd_sched` owns the graph and the executors; `hd_driver` (`Run::exec`)
owns what each task does.

- **Creation is dynamic.** The driver creates one `Skim` per file (and
  one `Parse` per file for `hd check`), then `UnitGraph` after the
  skims. A running task may add tasks and edges: `UnitGraph` adds a
  `UnitIface` and a `HeaderCheck` per built unit, one `ModulePrep`
  per built module and a held `PackageResult`; on a cache miss, `ModulePrep`
  checks the bodies and puts the result before returning.
  It cannot yield an unpublished check claim to an unrelated task. Modules
  and independent bodies within a module still run in parallel.
  `PackageResult` adds `Collect`, which looks up
  the program's `link` entry; on a miss it collects the instances and
  adds one `ExtTask::Link`, which links the whole module. Both are single
  tasks whose per-item work maps on the task's map pool and folds in a
  fixed order, so their output does not depend on the thread count:
  Collect's ownership walk probes the store for a body's callees at once,
  and Link settles, decides loans for and emits each instance there.
  An edge from a task that is already done counts as satisfied
  at once.
- **Jobs of several modules.** Some rules need more than one module's
  check: the errors of a unit's modules together, the order of the
  statements in a unit's module cycles, what the package's crossing
  closures reach, and the overlaps of units that do not name each other.
  The loop of the run (`selfhost/src/graph/together.hd`) starts each as a
  `Together` task as soon as the last check or interface that it reads is
  there, so on several threads they run beside the checks that are left.
  Most programs need none: a look at what each check found decides that.
  `PackageResult` waits for them.
- **The creation guard.** `add_held` creates a task with one extra wait
  count, dropped by `release`, so edges added after creation cannot race
  its start (docs/compiler/data-structures.md §3.21). An edge into a
  started task is a compiler bug and asserts.
- **Results** go to per-kind slot vectors (`OnceLock` indexed by the
  file, unit or module ID). A task reads only slots of tasks it depends
  on, so reads never race with writes.
- **`HeaderCheck(F)` (stage B of
  [crates/hd_iface/DESIGN.md §4.10.1](../hd_iface/DESIGN.md#4101-header-validation-stages)).**
  One per built unit. It depends on F's own `UnitIface`, which waits
  for the interfaces of the units F uses, so for F's whole closure. It checks written header types against their bounds,
  impl supertraits and supertrait bindings, derived newtype bases and
  delegation targets, and reports F's use diagnostics. Nothing in
  body checking waits for it: a module's `ModulePrep` notes whether a
  use of the module reports an error, which is what its body and finish stages ask.
  `PackageResult` waits for it, and `Collect` is created only after
  `PackageResult`, so no program is built over an unchecked header. Its
  findings and use diagnostics are a `graph` entry keyed by `hdr_key`
  (crates/hd_cache/DESIGN.md §5.2), looked up before it runs.
- **Closures and impl universes.** A unit's closure is a fold over
  the module graph's unit edges (`Reaches` of `selfhost/src/graph/reach.hd`):
  each unit's reach is computed once, as a bitmap in chunks that shares
  each chunk that a unit it uses holds whole. Each solving
  context (a module's bodies, a `HeaderCheck`) interns the units of
  its closure that carry argument-owned impls into one `ImplUniverseId`
  ([docs/compiler/type-checking.md (trait solver) §3.2](../../docs/compiler/type-checking.md#32-owner-units)).
  - Equal lists get one id, so most modules of a package share one.
  - The id is a run ID. It keys the solver memo and never reaches a
    cache key or output; the keys hash the closure lists instead.
  - Every unit in a context's closure is already a dependency of its
    task, so universes add no edge: through the `UnitIface` chain, or
    in the test role through `ModulePrep(m)`'s edges to the interfaces
    of the units its `tests:` block uses, whose own chains cover the rest.
- **Test-role checks.** A test run uses the ordinary `ModulePrep` task with role `test` for the root
  package's modules. A module's closure is the fold over
  `Run::module_units(m)`: its own unit, and in the test role also the
  unit of each module its `tests:` block uses, dev dependencies and
  `std.testing` included (crates/hd_cache/DESIGN.md §5.3). The check
  key, the body check and its impl universe all read it, so a `tests:`
  block solves over the argument-owned impls of units only test code
  reaches. The role's `check` entry holds the `tests:` block's items. A
  `tests:` block's uses make no unit edge, so the test role's
  `ModulePrep(m)` waits for the interfaces of that wider closure.
- **Cache checks are tasks too.** A key can be computed only when the
  deep hashes it names are known, so "compute key, look up, skip or run"
  is a step of the run's loop (`selfhost/src/graph/run.hd`), which is told
  each job that ended. Work whose stored row still holds becomes no task;
  the loop takes the row and goes on in the same call. A `ModulePrep(m)`
  whose row does not hold looks up the `check` entry under the key that
  the loop gave it, and runs the body and finish stages, in the same task, only on a miss.
- **Parsing is on demand.** Outside `hd check`, no `Parse` task is
  created. The task that misses parses the file it reads through a
  per-run slot, so a file parsed once in a run is not parsed again.

### 6.2 Executors

```rust
pub trait Spawn {
    fn add(&self, kind: TaskKind, deps: &[TaskId]) -> TaskId;
    fn edge(&self, from: TaskId, to: TaskId);
    fn add_held(&self, kind: TaskKind, deps: &[TaskId], priority: u32) -> TaskId;
    fn near(&self, task: TaskId, first: TaskId);
    fn release(&self, id: TaskId);
}
pub type Exec<'a> = dyn Fn(TaskId, TaskKind, &dyn Spawn) + Sync + 'a;
pub struct SerialScheduler { pub order: SerialOrder }   // Fifo | Priority | Shuffled(seed)
pub fn run_pool(graph: TaskGraph, threads: usize, exec: &Exec) -> (TaskGraph, usize) // feature "threads"
```

Every executor runs the one `Exec` task signature, so task code does not
depend on the executor. Each run returns the number of tasks that never
became ready; the driver reports a nonzero count as an internal error.

- **Serial.** One ready queue. `Fifo` takes tasks in the order they
  became ready, `Priority` takes the highest priority first, then
  creation order, and `Shuffled` picks by a seeded choice, which finds
  order dependence without threads
  ([testing the compiler](../../docs/compiler/testing-the-compiler.md)). The queue takes the shape of
  the order it is popped in: a deque, a binary heap on (priority,
  earliest creation), or a bag emptied by `swap_remove`. Each readiness
  pushes one entry stamped with its readiness number; an `edge` into a
  ready task returns it to waiting and leaves its entry dead, and a pop
  drops dead entries as it meets them (lazy deletion). So a pop costs
  O(1), or O(log n) for `Priority`, and an edge O(1). The CLI runs it for one
  thread; `hd_web` and the tests run it too.
- **Pool.** `run_pool` starts `threads` graph threads and a rayon pool
  of `threads` map workers, each with `WORKER_STACK`. The graph sits
  behind one mutex, held only to pop, add, edge, release or complete;
  each graph thread pops the next ready task, preferring its own
  (6.3). A
  task's batched map (`par_map`) runs on the map pool, which the graph
  thread enters from outside and waits on without running other work.
  The run keeps at most `threads` threads busy: a running task holds one
  turn, which its waiting map lends to the map pool, and a map borrows
  only the turns of idle graph threads: one map job per turn held, so one
  job on one worker when there are none. A cold build of `lib/std` keeps
  every graph thread busy, so its maps run one worker each; Collect and
  Link run alone and map on every turn. Two busy sets
  of `threads` cost CPU time in wakeups, spinning and preemption and
  saved no wall time. A change wakes one idle graph thread per
  task it made ready.
  So every task starts at the bottom of a graph thread's stack and every
  map item at the bottom of a map worker's, however busy the machine is:
  a rayon worker waiting in a `join` runs queued jobs on its own
  frames, so a task run as a rayon job would run other whole tasks on a
  waiting task's stack. A map item, a nested graph and any thread
  outside a run map in order; a nested `run_pool` runs on its caller. A
  caller on a rayon worker only waits, so the run's depth never depends
  on the caller's stack. A task's panic stops the run and resumes on the
  caller. One short-held lock serves the whole graph: at module
  granularity a run has hundreds of tasks, so it does not contend. If
  the pool cannot be built, the graph runs serially. The CLI uses it
  when the thread count is above 1: `--jobs N`, else `HD_JOBS`, else
  the cores less the one-minute load average, at least 1 and at most 8
  (`cli.jobs.default`).
- **Granularity: items are the logical unit, not the scheduling unit.**
  The task graph is per module, never one node per item: a module's
  bodies are the body stage of one `ModulePrep` task. Inside it, a large module's bodies run as
  one batched parallel iterator on the task's pool (`par_map`), and a
  small module's run in order. A task per body would cost spawn and
  completion work comparable to checking a small body, and would scatter
  a module's bodies away from their shared scope tables. Determinism, fuel, cache keys and TIR stay per item;
  only scheduling coarsens.

### 6.3 Priority

Priority only affects speed, never output. The run's loop
(`selfhost/src/graph/run.hd`) gives each job its critical path as its rank,
and `Run::spawn` adds the task held with that priority. The pool and serial `Priority`
order run the highest priority first, with creation order breaking ties.

`Spawn::near(task, first)` says that `task` reuses what `first` left on the
thread that ran it: a front stage's instance keeps the unit it built and
the modules it read. When the first ready task is at home on another pool
thread, a thread takes the first one at home on itself instead, and the
other's only when it has none, so no thread waits while work is ready.
The driver puts a unit's interface near the parse of
its first module, and the unit's header checks and module jobs near its
interface. Every task has one entry in the queue of all and at most one in
its home's queue; the entry left behind is dead and dropped when met, so a
pop stays O(log n).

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
4. **Test results do stream.** `hd test`'s `ReleaseCursor` walks cases in
   content order and prints a case's result once it and every earlier
   case have finished (§19.3).
5. **Cycle diagnostics** name the cycle's first member in source or path
   order, whichever thread found it.
6. **The summary** comes last, with counts over the whole run.
