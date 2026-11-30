# Sync Primitives, The hd Way

Status: accepted by the owner, 2026-11-29, with the changes in Owner
Decisions below; domain: `std.sync` (stdlib tier), plus one std-only runtime
type the compiler knows (language tier). Where the proposal below differs
from a decision, the decision wins.
It answers #2474 tier 2, design 1. Records under review:
[spec/std/sync.md](../../spec/std/sync.md),
[Markers](../../spec/lang/10-modules.md#markers),
[Memory Intrinsics](../../spec/lang/10-modules.md#memory-intrinsics) (#2456),
[Crossing Closures](../../spec/lang/07-functions.md#crossing-closures),
[EXECUTION_BOUNDARIES.md §3.3–3.5](EXECUTION_BOUNDARIES.md#33-sharing-objects-between-threads).

## Owner Decisions

Owner, 2026-11-29, on the eight questions (PR #2497):

1. **Globals:** a top-level `NAME := value` binding, with no new form, as
   proposed.
2. **What a lock holds:** no value with a non-atomic count. A `Mutex[T]`
   holds plain data: integers, and structs and enums of them. A shared list
   or map goes in as `UniqList` or `UniqMap`. This replaces the proposal's
   crossing-closure `unique` scheme. The lock's shape (closure body or
   guard) follows from this rule and is settled in implementation.
3. **Waiting:** both. A blocking `lock` (spin, then futex), and a separate
   suspending lock type beside it, as `tokio::sync::Mutex` sits beside
   std's.
4. **Atomics:** Rust's five orderings as an argument
   (`hits.fetch_add(1, .Relaxed)`), not sequentially consistent only.
5. **A holder that stopped (revised 2026-11-29, after Armin Ronacher's
   [Abolish Lock Poisoning](https://lucumr.pocoo.org/2026/11/25/poisoning/)):**
   a thread that stops while holding a lock **stops the whole program**, as
   Rust's guard would if its `Drop` called `process::abort()` when
   `thread::panicking()`. The first answer, where the next `lock` panics
   `thread-stopped`, cascaded: each locker died in turn, the outage the post
   calls the worst outcome. Mechanism: `lock` adds one to an instance-local
   `held_locks` word in `std.rt` and its unlock subtracts one. A stop
   already reaches the host (`rt.panic`, or the engine's trap). With
   `held_locks > 0` the host stops every instance, with that panic's report
   and status; at 0, `module.rt.thread.stop` applies as today. Waiters on
   the lock's futex stop with the program, so none hangs and none reads
   half-written data. Cost: one add and one subtract per lock, and one read
   on the stop path.
6. **Cost:** as stated in [Cost](#cost).
7. **Shared reads:** `OnceLock` and `RwLock` follow rule 2 across threads.
   On one thread, anything is allowed.
8. **`LazyLock`:** one thread only, as proposed. Threaded code uses
   `OnceLock.get_or_init`.

## The Proposal

`std.sync` gains `OnceLock`, `LazyLock`, `Mutex`, `RwLock` and one generic
`Atomic[T]`. A global is what it is today, a top-level `NAME := value`
binding; no new form. A lock never hands out a guard. Its body is a `Send`
crossing closure, so what enters or leaves the lock is made unique and the
non-atomic counts stay sound. Locks block their thread, never suspend, and
never poison. Atomics are sequentially consistent, with no ordering argument.

```text
use std.sync.{Atomic, Mutex}
use std.thread.{Scope, scope}

SERVED := Atomic::[u64]::new(0)                    # a global: a top-level binding
SEEN := Mutex::[Map[string, u32]]::new({})         # may hold counted data

fn visit(page: string) -> u32:
    _ := SERVED.fetch_add(1)
    SEEN.lock(fn(pages: &mut Map[string, u32]) -> u32:   # page moves in, unique
        count := pages.get_or_insert(page, 0)
        *count += 1
        *count                                            # the result moves out, unique
    )
```

The full signatures and examples are the checked package
[std-sync/](std-sync/) (`src/sync.hd`, `src/examples.hd`).

## Open Questions

1. **Global state.** Recommendation: no new form; a top-level `:=` binding
   holds the cell, as now (made before `main`, requirement-free, `Send` and
   `Sync` when a thread reaches it). Host-derived state stays in
   providers. [Appendix C](#question-1-in-code) shows all four options.
2. **Interior mutability.** Recommendation: a std-only
   `std.rt.UnsafeCell[T]` whose bytes are exempt from
   [`module.rt.memory.store.shared`](../../spec/lang/10-modules.md#r-module.rt.memory.store.shared)
   (#2456's rule), and a lock body that is a `Send` crossing closure.
3. **Waiting.** Recommendation: `lock` blocks the thread (spin, then a
   futex wait); no `!`, because a body cannot suspend. Re-entry panics.
4. **Atomics.** Recommendation: one `Atomic[T]` for `bool`, `i32`, `u32`,
   `i64`, `u64`, `usize`; Rust's method names; no orderings (all
   sequentially consistent); `fetch_add` wraps, unlike `+`.
5. **Poisoning.** Recommendation: none, as Go and Swift. A thread that
   stops inside a body makes the next `lock` panic `thread-stopped`
   instead of hanging.
6. **Cost.** Recommendation: accept: zero when unused; uncontended lock
   2.5 ns on Node and 5.0 ns on wasmtime; plain code when no thread is
   reachable.
7. **Shared read-only counted data** (a config with strings, a regex)
   cannot be `Sync` today, so `OnceLock` and `RwLock` take only `Sync`
   values across threads. Recommendation: accept for phase 1; the parked
   immortal-value design (EXECUTION_BOUNDARIES §3.3) lifts it later.
8. **`LazyLock` is one-thread only**, since it keeps a function value
   ([`fn.crossing.fn-value`](../../spec/lang/07-functions.md#r-fn.crossing.fn-value)).
   Recommendation: ship it so; threads use `OnceLock.get_or_init`.

## Problems It Solves

| Program | Today | With the proposal |
| --- | --- | --- |
| A parallel search stops every worker on the first match (ripgrep's walker) | no shared flag; each thread runs to its end | `found: Atomic[bool]`, `winner.fetch_min(index)` (`find_first`) |
| Threads merge word counts into one map | each returns its map and the parent merges, holding all maps at once | one `Mutex[Map[string, usize]]`, one lock per thread (`word_counts`) |
| A CLI uses a compiled regex in a hot helper | a top-level binding compiles it at start, used or not | `LazyLock::new(...)`, compiled on first `get` (`numbers`) |
| A library publishes a setting once (the `log` crate's `set_logger`) | not expressible | `OnceLock.set` returns `.Err(value)` to the loser (`configure`) |

## How It Works

| Type | For | Shared by threads when |
| --- | --- | --- |
| `OnceLock[T]` | `new`, `get`, `set`, `get_or_init`, `into_inner` | `T < Send & Sync` |
| `LazyLock[T]` | `new(init)`, `get` | never (question 8) |
| `Mutex[T]` | `new`, `lock`, `try_lock`, `get_mut`, `into_inner` | `T < Send` |
| `RwLock[T]` | `new`, `read`, `write`, `into_inner` | `T < Send & Sync` |
| `Atomic[T < AtomicValue]` | `new`, `load`, `store`, `swap`, `compare_exchange`, `fetch_and/or/xor`, `into_inner`; integers add `fetch_add/sub/max/min` | always |

- **The cell.** Each type keeps its state in `std.rt.UnsafeCell[T]`
  fields, inline. The compiler knows the type by name: a store, atomic or
  `Ptr` write into its bytes is allowed while a `&` to the outer value is
  live, and no load from them is reused across a call. A type holding
  one has markers only by explicit std implementations
  ([`module.marker.explicit.only`](../../spec/lang/10-modules.md#r-module.marker.explicit.only)).
- **The uniqueness invariant.** Counts are never atomic
  ([`module.marker.send.counts`](../../spec/lang/10-modules.md#r-module.marker.send.counts)),
  so every counted buffer a `Mutex` holds must be reachable from it alone.
  `new` calls `std.rt.unique` on its value. The body is a `Send` crossing
  closure, so its captures are made unique, it writes no capture, holds
  no box or function value, and cannot wait. Its result `R < Send` goes
  through `unique` before the lock ends. Every count change on the
  guarded buffers then happens under the lock, so `Mutex[T]` is `Sync`
  for `T < Send`, as in Rust.
- **Readers in parallel.** `RwLock.read` and `OnceLock.get` let threads
  read at once, and a copy out of the value changes a count. So both
  need `T < Sync` (question 7).
- **The lock word.** One `u32`: 0 free, else the holder's instance number
  times 2, plus 1 when someone waits (Drepper's three states, as Zig's
  `Io.Mutex`). The fast path is one compare-exchange and one swap. A
  holder that finds its own number panics `borrow-conflict` (re-entry).
  A waiter spins 100 times, then `atomic_wait_u32` with a 100 ms timeout.
  On timeout it checks whether the holder's instance stopped; if so it
  panics `thread-stopped`
  ([`flow.panic.runtime-cleanup`](../../spec/lang/06-control-flow.md#r-flow.panic.runtime-cleanup)).
- **`OnceLock`.** A state word: empty, running, waited on, done. `get` is
  one atomic load. `get_or_init` runs `init` in the first caller; the
  rest wait on the word.
- **One thread.** Under `threads_reachable()` false
  ([`module.rt.thread.reachable`](../../spec/lang/10-modules.md#r-module.rt.thread.reachable)),
  every atomic is a plain load or store and the wait path is not built.
  A host that starts no threads runs `spawn` here, so a lock never waits.
- **New intrinsics.** `u64` forms of the six atomic calls, and
  `atomic_swap`, `atomic_and`, `atomic_or`, `atomic_xor` in both widths.
  Wasm has each as one instruction.

Today's std is unchanged: `Arc`, `Weak`, `thread` and `task` stay as they
are. Nothing is dropped.

## Cost

| Component | Cost |
| --- | --- |
| Code added | std about 450 lines (`sync.hd`); spec/std/sync.md about 45 rules; compiler about 150 lines (`UnsafeCell` in `hd_opt` load reuse and markers, 10 intrinsics in `hd_wasm`); one language rule amended |
| Code removed | none |
| Compile time | none for a program that does not use them; std is checked per use |
| Runtime, unused | zero: no init, no hook, no table |
| Runtime, per op (measured) | atomic add 1.9 ns on Node 24 and wasmtime 50 (plain 1.3–1.6 and 0.4 ns); uncontended lock and unlock 2.5–2.7 ns on Node, 5.0 ns on wasmtime |
| Runtime, per lock | plus `unique` on captures and result: nothing for count-free types, one count test per buffer, one copy per shared buffer |
| Contended | one host futex wait and wake; not measured |
| Wasm size | only what a program calls: about 150 bytes per `lock` instance (estimate) |
| Web compiler gzip | std source about +4 KB of the 2 MB cap (estimate) |

Measured: a Rust `no_std` probe compiled to `wasm32` with `+atomics`,
50 M iterations under Node and 400 M under `wasmtime run -W threads=y`,
Apple M-series, minus a 1-iteration run. No per-run work scales with
program state; a lock's cost scales only with what crosses it.

## Suspending Lock

Decision 3's second half, decided here (lane 366). `AsyncMutex[T]` sits
in `std.sync` beside `Mutex[T]`, as `tokio::sync::Mutex` beside std's:

```text
use std.sync.AsyncMutex
use std.time.{Clock, ms, sleep}

struct Conn:
    sent: u32

LINE := AsyncMutex::[Conn]::new(Conn { sent: 0 })

fn send!(frame: u32) -> u32 $ Clock:
    LINE.lock!(fn!(c: &mut Conn) -> u32 $ Clock:
        sleep!(ms(1))            # the body may suspend: the reason it exists
        c.sent += frame
        c.sent
    )
```

| Item | Choice |
| --- | --- |
| Name | `AsyncMutex`: hd names a suspending twin with `Async`, as `AsyncDisposable` beside `Disposable`; tokio's own `Mutex` would clash with `std.sync.Mutex` |
| Methods | `new`, `lock!(body)`, `try_lock!(body)`, `get_mut`, `into_inner`; `body: fn!(&mut T) -> R $ S`, and the call requires `S` |
| `!` | only `lock!` and `try_lock!`, because the body may suspend and `lock!` may wait |
| Capability, fake, `@error` | none: no host authority; one thread is deterministic; nothing fails (`try_lock!` gives `.None`) |
| Holds | any `T`; `Send` and `Sync` when `T` is both, as `OnceLock` and `RwLock` (decision 7) |

- **Waiting is FIFO.** The lock word is 0 free, 1 held, 2 held with
  waiters. A waiter links a node at the tail of a doubly linked list. A
  holder that finds waiters hands the lock to the first one and never
  frees it, so no newcomer passes a waiter. This is tokio's semaphore
  (a waiter list under a lock, permits assigned to the front) and
  Kotlin's "suspended callers are resumed in first-in-first-out order".
  Go's normal mode lets a newcomer barge and turns to hand-off after a
  waiter waited 1 ms; a suspending body holds the lock for long spans,
  so barging buys little and costs tail latency. Hand-off always.
- **Cancelling a waiting `lock!`** unwinds it as any cancel does
  ([`req.cancel.await`](../../spec/lang/11-requirements-and-suspension.md#r-req.cancel.await),
  [`flow.using.cancel.v2`](../../spec/lang/06-control-flow.md#r-flow.using.cancel.v2)):
  a synchronous cleanup unlinks the node, so the task loses its place
  and the body never runs. When the lock was handed to it before the
  cancel reached it, the cleanup hands it on. This is Kotlin's prompt
  cancellation and tokio's `Acquire` drop. `abandon()` runs the same
  cleanup, since it is synchronous
  ([`req.abandon.registered-cleanup`](../../spec/lang/11-requirements-and-suspension.md#r-req.abandon.registered-cleanup)).
- **Cancelling inside the body** runs the body's own cleanups, then
  `lock!`'s, which releases the lock to the next waiter. Writes the body
  made before the `!` where it was cancelled stay, as in tokio. A body
  that must not leave a half update finishes it before its next `!`.
- **Dropping** a started `lock!` without a cancel runs no cleanup
  ([`req.discard.dropped`](../../spec/lang/11-requirements-and-suspension.md#r-req.discard.dropped)),
  so its lock or place stays taken; a driver must cancel first
  ([`req.discard.started`](../../spec/lang/11-requirements-and-suspension.md#r-req.discard.started)).
- **Re-entry:** a task that holds the lock and calls `lock!` again waits
  forever, as in tokio and Kotlin. No task identity is kept to detect it.
- **Crossings.** A thread reaches an `AsyncMutex` by `&` (a top-level
  binding or a scope's loan) only when `T < Send & Sync`; its holders on
  each thread change the value, so rule 2 applies. The body never
  crosses: it runs on the locking task's thread, so it may capture
  anything and return any `R`. Tasks of one thread share it by `&`, in
  `join!` or `race!`, with any `T`: counts change on that thread only.
- **Decision 5.** A task that holds the lock, or waits in its queue,
  counts one in its instance's `held_locks`. A thread whose instance
  stops with one stops the program, so no waiter hangs on a lock whose
  holder is gone, and no hand-off goes to a dead waiter. A cancel is no
  stop: its cleanup releases. On one thread, any stop already ends the
  program.
- **Waking.** One thread: each waiter's node has a wait cell, and the
  hand-off signals that one cell. Threads: the waiter suspends on its
  node's word through the host wait `background!` uses
  (`Atomics.waitAsync` on Node, a waiter thread on wasmtime), and the
  hand-off stores the word and notifies it once. The intrinsic
  `task_thread_frame` now takes the word's address instead of a thread
  block's, so no new intrinsic or host function is needed.

**Cost.** Unused: zero, a plain struct with no init and no allocation.
Uncontended: one compare-exchange in and one compare-exchange out, no
allocation, no guard; with no thread, one load and one store each way.
Measured (release, Apple M-series, 10 M uncontended locks of a `+= 1`
body, in a program that starts a thread): 37 to 39 ns per `lock!` on
Node 24 and 63 ns on wasmtime, where a bare call of the same `fn!` body
through a helper costs 36.5 and 65 ns; the `Mutex.lock` loop costs 4.0
and 5.5 ns. So the lock adds at most 2 ns; the rest is the call of a
`fn!` body, which any suspending call of a function value pays. `lock!`
runs on the stack and makes its frame only when it suspends, and its
`using` binding is a reference to the lock's own words, so it allocates
nothing. The out-step is a compare-exchange, not Mutex's swap: a plain
store cannot learn whether a waiter queued meanwhile, and a swap to free
would let a newcomer pass the waiters. Contended, per waiting `lock!`:
one 16-byte node, the frames of the waiting call, the queue guard twice
(O(1) links, never across a `!`), and one host wait (a `waitAsync`
promise on Node, one parked OS thread on wasmtime) or one wait cell with
no thread; each hand-off wakes exactly one waiter. No step scales with
the number of waiters. tokio's uncontended release takes its waiter
list's lock each time; this one does not.

**Prior art** (sources read for this section):

- tokio 1.54.1 `src/sync/mutex.rs`: "Tokio's Mutex operates on a
  guaranteed FIFO basis"; cancelling `lock` "makes you lose your place in
  the queue". `batch_semaphore.rs`: `waiters: Mutex<Waitlist>` with an
  intrusive `LinkedList`; `release` always locks it; `Acquire`'s `Drop`
  unlinks the node and gives back permits already assigned.
  `Mutex<T>` is `Sync` for `T: Send`.
- Swift 6.4 (`swiftc` probe): `Mutex.withLock` rejects an `async` body
  ("cannot pass function of type '(inout sending Int) async -> sending
  ()' to parameter expecting synchronous function type"). An actor is no
  lock across `await`: a probe of two calls to one actor method that
  sleeps printed `a in, b in, b out, a out`.
- kotlinx.coroutines `Mutex.kt` (master 7f4d6cf, 2026-11-18): "This
  function is fair; suspended callers are resumed in first-in-first-out
  order"; a "prompt cancellation guarantee" that releases a lock already
  acquired; "non-reentrant".
- Go 1.27.3 `src/internal/sync/mutex.go`: normal mode lets a woken
  waiter compete with newcomers; `starvationThresholdNs = 1e6` switches
  to hand-off.

## Appendix A. Stress Test

Real code, rewritten. Probes ran `hd check` on the current build.

| Case | What happened | What the design does |
| --- | --- | --- |
| ignore 0.4.33 `walk.rs` (ripgrep): `quit_now: Arc<AtomicBool>`, `active_workers.fetch_sub(1, Acquire) - 1` | ports to `Atomic[bool]`, `Atomic[usize]`; orderings drop | Wasm lowers every ordering to one instruction anyway (probe below) |
| ignore `Drop for Worker`: `if thread::panicking() { self.quit_now() }` | hd runs no drop when a thread stops | siblings run on until done; `scope` then panics `thread-stopped`; slower, not wrong |
| ignore `global_gitignores_relative_to: OnceLock<Result<PathBuf, Arc<io::Error>>>`, a field filled from `current_dir()` | `get_or_init`'s closure has no row, so it cannot ask `Sys` | `get`, then `set` in a function with `$ Sys`; a lost race returns `.Err(value)` |
| log 0.4.35 `set_logger_inner`: `STATE.compare_exchange(UNINITIALIZED, INITIALIZING, ..)` then `static mut LOGGER` | `OnceLock[*dyn Log]` is not `Send` | a logger is a provider (#2475), not a global |
| Go `crypto/x509/root.go`: `once.Do(initSystemRoots)` plus `RWMutex` around `*CertPool` | the pool holds lists, so not `Sync`; the init reads files | roots belong to the `Http` provider's `tls` setting; finding for question 7 |
| Python 3.14 `logging`: module `_lock = threading.RLock()`, re-entered while configuring | `Mutex` re-entry panics `borrow-conflict` | one body takes `&mut Manager` and calls helpers with it; no reentrant lock (Rust's is unstable) |
| Body writes a capture: `m.lock(fn(v) -> void: total = v.len())` | `crossing-capture-written` | return the value instead |
| Body returns its loan: `fn(v: &mut List[i32]) -> &mut List[i32]: v` | `type-mismatch`, message names no rule | finding: the diagnostic should say the result must be `Send` |
| Body waits: `sleep!(ms(1))` inside `lock` | `bang-call-outside-suspension` | as intended: no lock across a wait |
| Body captures `*mut List[string]` | `unsatisfied-trait-bound` | as intended |
| A thread reads a `LazyLock` global | `crossing-top-level-binding` | question 8 |
| A thread reads `OnceLock[string]`, then `OnceLock[u32]` | first `crossing-top-level-binding`, second ok | question 7 |
| A body returns a copy of a 1 M-element list | `unique` copies it: O(n) | equal to Rust's `clone()` there |
| Two threads lock A then B, and B then A | deadlock | as Rust, Go and Swift; not detected |
| A body calls `scope` whose thread locks the same mutex | deadlock with threads, `borrow-conflict` without | as Rust |
| Tests touch `SERVED` | each `it` starts with fresh globals | [`flow.panic.isolation`](../../spec/lang/06-control-flow.md#r-flow.panic.isolation) runs each case in a fresh instance |

## Appendix B. Prior Art

**Rust** `std::sync` (rustc 1.97.1 probe): `LazyLock` initialized on
first use; `OnceLock::set` returns `Err(value)`; a panic while locked
poisons, and nightly 1.99 has `std::sync::nonpoison::Mutex`. On
`wasm32` with `+atomics`, `Relaxed`, `Acquire` and `SeqCst` all emit
`i32.atomic.rmw.add` or `i32.atomic.load`; `fetch_max` is a
compare-exchange loop. Nightly also has a generic `Atomic<T>`.

```rust
static TABLE: LazyLock<Vec<u32>> = LazyLock::new(|| (0..4).collect());
static CONFIG: OnceLock<String> = OnceLock::new();
let m = Arc::new(Mutex::new(HashMap::new()));
m.lock().unwrap().insert("x", 1);      // Err(PoisonError) after a panic
COUNT.fetch_add(1, Ordering::Relaxed);
```

hd takes the names and `OnceLock`'s contract, and rejects the guard and
the poison `Result`. Sources: [std::sync](https://doc.rust-lang.org/std/sync/index.html),
[nonpoison](https://doc.rust-lang.org/nightly/std/sync/nonpoison/index.html).

**Swift** `Synchronization` (swiftc 6.4 probe; SIL shows
`(@sil_sending @inout Value) -> @sil_sending @out Result` and an inline
`_Cell<os_unfair_lock_s>`): a closure-scoped lock whose value and result
are `sending`. That is hd's design exactly, with `unique` as `sending`.

```swift
let hits = Mutex<[String: Int]>([:])
let n = hits.withLock { table in table["a", default: 0] += 1; return table.count }
let total = Atomic<Int>(0)
total.wrappingAdd(5, ordering: .relaxed)
```

Source: [Synchronization](https://developer.apple.com/documentation/synchronization).

**Go** `sync`, `sync/atomic` (go1.27.3 source): no poisoning, no
orderings (every atomic is sequentially consistent), `OnceValue(f)`
returns a function.

```go
var once sync.Once
var mu sync.RWMutex
func pool() *CertPool { once.Do(initRoots); mu.RLock(); defer mu.RUnlock(); return roots }
var served atomic.Int64
served.Add(1)
```

hd takes the single ordering and no poison. Source:
[sync/atomic](https://pkg.go.dev/sync/atomic).

**Zig** 0.17.1 ([std/Io.zig](https://github.com/ziglang/zig/blob/0.17.1/lib/std/Io.zig), probe ran): `Mutex` moved into
`std.Io`; `lock(m, io)` waits through the injected `Io` and is
cancelable; the word has three states; `std.atomic.Value(T)` is generic.

```zig
var mutex: std.Io.Mutex = .init;
try mutex.lock(io);            // futexWait through io's vtable
defer mutex.unlock(io);
var total = std.atomic.Value(u64).init(0);
_ = total.fetchAdd(5, .monotonic);
```

hd takes the three-state word and the generic atomic. It rejects the
`Io` argument, since an hd body cannot suspend (question 3).

**Kotlin** atomicfu (not probed; README): `atomic(0)` fields with
`incrementAndGet`, `compareAndSet`, `update { }`; sequentially consistent
only, on JVM, JS and Native.

```kotlin
private val count = atomic(0)
fun next() = count.incrementAndGet()
```

Source: [kotlinx-atomicfu](https://github.com/Kotlin/kotlinx-atomicfu).

**Java** `VarHandle` (javac probe ran): five access modes on one field.

```java
COUNT.getAndAdd(v, 1);            // volatile: sequentially consistent
COUNT.setRelease(v, 5);
int seen = (int) COUNT.getAcquire(v);
int op = (int) COUNT.getOpaque(v);
int plain = (int) COUNT.get(v);
```

hd rejects modes: Wasm has one, and Go and Kotlin ship without them.
Source: [VarHandle](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/lang/invoke/VarHandle.html).

## Appendix C. Alternatives Considered

### Question 1 In Code

The four ways a once-made value can exist, each in five lines:

```text
# (a) recommended: a top-level binding, as hd has today
TABLE := OnceLock::[List[u32]]::new()
fn table() -> &List[u32]:
    TABLE.get_or_init(fn() -> List[u32]: build_table())
```

```text
# (b) a `static` item, a new form: lazy init on first read
static TABLE: List[u32] = build_table()        # hypothetical syntax
fn table() -> &List[u32]:
    &TABLE
```

```text
# (c) a provider installed with $.with
trait Tables:
    fn table(&self) -> &List[u32]
fn lookup(i: usize) -> u32 $ Tables:
    $.use(Tables).table()[i]
```

```text
# (d) a cell owned by main and lent down
fn main() -> void:
    cache := OnceLock::[List[u32]]::new()
    serve(&cache)
```

(b) adds a declaration form, a laziness rule beside
[Module Initialization](../../spec/lang/10-modules.md#module-initialization),
and a once-check on each read from another module (Swift globals pay this).
(c) is right for host-derived state, but a memo table in every caller's
row is noise. (d) is always possible and needs nothing.

### Other Alternatives

- **Out-of-line state, as `Arc` keeps its counts.** Needs no language
  rule, but costs one allocation and one dependent load per lock and per
  atomic, and a `Drop` on each. Rust left boxed mutexes in 1.62.
- **A guard value with `using`.** Hands out `&mut T` for any span, so a
  copy can leave the lock and race on a count. It also allows holding
  the lock across `!`.
- **`lock!()` that suspends.** Needed only if a body could wait. A
  separate async lock can come later, as `tokio::sync::Mutex` did.
- **Rust's five orderings.** Untestable on Wasm, where all are one; an
  ordering argument can be added later as a new method.
- **Poisoning as `Result`.** Rust's own nonpoison module shows the cost.
- **Separate `AtomicU32`, `AtomicBool`, … types.** Six types, one
  behaviour; Swift, Zig and Rust nightly went generic.

## Appendix D. Today In hd

- `std.sync` has `Arc` and `Weak` over the `u32` atomic intrinsics of
  [`std.rt.memory`](../../spec/lang/10-modules.md#r-module.rt.memory.atomic);
  there is no mutex, atomic type or once cell.
- Top-level bindings exist: `:=` is immutable, `let` is not, and a thread
  may reach only immutable `Send` and `Sync` ones
  ([`fn.crossing.global.send`](../../spec/lang/07-functions.md#r-fn.crossing.global.send)).
- A `Send` crossing makes captures unique through `std.rt.unique`
  ([`fn.crossing.mode.unique`](../../spec/lang/07-functions.md#r-fn.crossing.mode.unique)).
- `string`, `List`, `Map`, `Set` are not `Sync`
  ([`module.marker.sync.leaf`](../../spec/lang/10-modules.md#r-module.marker.sync.leaf)),
  so `Arc` and `&T` already cannot share them across threads.
- `thread.scope` already blocks its thread on `wait`; `background!`
  suspends through `Atomics.waitAsync` on Node and a waiter thread on
  wasmtime.
- EXECUTION_BOUNDARIES §3.5 deferred "a mutex-protected object" to a
  separate study; this is that study.

## Appendix E. Details

- **Capability:** none. Locks and atomics hold no host authority.
  Host-derived values come through providers and `main`.
- **Fake:** none needed. Single-threaded tests are deterministic, and
  each test case gets fresh globals.
- **Errors:** no `@error` enum: `set` gives the value back, `try_lock`
  returns `.None`, misuse panics (`borrow-conflict`, `thread-stopped`),
  both existing categories.
- **Suspension:** none; no `!` anywhere.
- **Resources:** no `using!`; the closure scopes the lock.
- **Names:** Rust's, except one `Atomic[T]` (Swift, Zig, Rust nightly)
  and closure locks (Swift's `withLock`, named `lock` here).
- **Language rule:** amend `module.rt.memory.store.shared` with "outside
  a `std.rt.UnsafeCell`", and add one rule declaring the type. Every
  other item is stdlib tier.
- **Host parity:** Node uses `Atomics.wait` (allowed on Node's main
  thread); wasmtime uses `memory.atomic.wait32`; the browser starts no
  threads.
- **Parse log:** the five `text` blocks parse except (b), which is
  marked hypothetical syntax (`static` is no hd form). Parsing checks
  syntax only; the package is what type-checks.
- **Phases** (about an hour each, each with its test): (1) `UnsafeCell`
  and the amended rule, with a load-reuse baseline; (2) the 10 new
  intrinsics, with a WAT baseline per width; (3) `Atomic[T]`, with the
  cross-thread counter fixture; (4) `Mutex`, with re-entry and stopped-
  holder fixtures; (5) `OnceLock` and `LazyLock`; (6) `RwLock`; (7) spec
  rules and conformance in three modes.
