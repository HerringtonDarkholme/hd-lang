# Sync

Status: standard library specification draft.

This chapter defines `std.sync`, shared ownership across threads. It is
ordinary std code over the [atomic intrinsics](../lang/10-modules.md#r-module.rt.memory.atomic)
of `std.rt.memory`. The compiler's own counts are never atomic
([`module.marker.send.counts`](../lang/10-modules.md#r-module.marker.send.counts)),
so a value that several threads own at once is held by an `Arc`.

## Arc

An `Arc[T]` owns a `T` that several threads may hold. Its counts change
by atomic operations:

```hd complete
use std.sync.Arc

fn shared() -> usize:
    first := Arc::new(41)
    second := first.clone()
    *second.get() + Arc::strong_count(&first)
```

1. r[std-sync.arc.new] `Arc::new(value)` returns a new `Arc[T]` that owns `value`, with a strong count of one.
2. r[std-sync.arc.clone] `arc.clone()` returns another `Arc[T]` that owns the same value, and adds one to its strong count.
3. r[std-sync.arc.drop] Dropping an `Arc[T]` subtracts one from the strong count. The drop that ends the last strong count drops the value. The room for the value is freed when the last `Arc` or `Weak` that refers to it is dropped.
4. r[std-sync.arc.get] `arc.get()` returns a `&T` to the owned value.
5. r[std-sync.arc.counts] `Arc::strong_count(&arc)` returns how many `Arc`s own the value, and `Arc::weak_count(&arc)` how many `Weak`s refer to it, as `usize`. Another thread may change either at any time.
6. r[std-sync.arc.ptr-eq] `Arc::ptr_eq(&a, &b)` is true when `a` and `b` own the same value.
7. r[std-sync.arc.get-mut] `Arc::get_mut(&mut arc)` returns `.Some` of a `&mut T` to the value when no other `Arc` or `Weak` refers to it, and `.None` otherwise.
8. r[std-sync.arc.try-unwrap] `Arc::try_unwrap(arc)` returns `.Ok` of the value when `arc` is its only `Arc`, which ends the value's strong count. Otherwise it returns `.Err(arc)`.
9. r[std-sync.arc.not-copy] `Arc[T]` is not `Copy`. A copy would share the count without adding to it.
10. r[std-sync.arc.send] `Arc[T]` is `Send` and `Sync` when `T` is both, by explicit implementations ([`module.marker.explicit.only`](../lang/10-modules.md#r-module.marker.explicit.only)). It is never `Wire`.

> **Why.** Rust's `alloc::sync::Arc` increments with `Relaxed` on clone and decrements with `Release` on drop.
> Only the last drop uses an `Acquire` fence before dropping the value.
> Wasm atomics all use sequential consistency, so these orderings coincide here.
> `get_mut` tests uniqueness by locking the weak count.
>
> `Arc[T]` requires `Sync` because holders may read the same `T` concurrently.
> It requires `Send` because any holder may drop it last.

## Weak

A `Weak[T]` refers to an `Arc`'s value without keeping it alive:

```hd complete
use std.sync.Arc

fn outlived() -> bool:
    first := Arc::new(7)
    weak := Arc::downgrade(&first)
    before := weak.upgrade().is_some()
    _ := first
    before && weak.upgrade().is_none()
```

1. r[std-sync.weak.downgrade] `Arc::downgrade(&arc)` returns a `Weak[T]` to the value, and adds one to its weak count.
2. r[std-sync.weak.upgrade] `weak.upgrade()` returns `.Some` of a new `Arc[T]` while an `Arc` owns the value, and `.None` after the value was dropped.
3. r[std-sync.weak.clone] `weak.clone()` returns another `Weak[T]` and adds one to the weak count. Dropping a `Weak[T]` subtracts one.
4. r[std-sync.weak.send] `Weak[T]` is not `Copy`. It is `Send` and `Sync` when `T` is both, as `Arc[T]` is, and never `Wire`.

## Atomic

An `Atomic[T]` holds a `bool` or an integer that threads read and change
in one step each, through a shared reference:

```hd complete
use std.sync.Atomic
use std.thread.{Scope, scope}

fn count(rounds: u32) -> u64:
    hits := Atomic::[u64]::new(0)
    counter := &hits
    scope(fn(s: &mut Scope) -> void:
        for _ in 0..2:
            _ := s.spawn(fn() -> void:
                for _ in 0..rounds:
                    _ := counter.fetch_add(1, .Relaxed)
            )
    )
    hits.into_inner()
```

1. r[std-sync.atomic.values] `Atomic[T]` takes a `T` that implements `AtomicValue`: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`. Its integer subtrait `AtomicInt` holds the five integer types. Both traits are sealed ([`trait.sealed.atomic-value`](../lang/09-traits.md#r-trait.sealed.atomic-value)).
2. r[std-sync.atomic.new] `Atomic::new(value)` returns an `Atomic[T]` that holds `value`.
3. r[std-sync.atomic.step] Each method below that reads or writes the value takes one indivisible step. Every thread sees all steps on all atomics in the same order.
4. r[std-sync.atomic.load] `a.load(order)` returns the value.
5. r[std-sync.atomic.store] `a.store(value, order)` writes `value`.
6. r[std-sync.atomic.swap] `a.swap(value, order)` writes `value` and returns the value before.
7. r[std-sync.atomic.compare-exchange] `a.compare_exchange(current, new, success, failure)` writes `new` when the value equals `current` and returns `.Ok` of the value before. Otherwise it writes nothing and returns `.Err` of the value it found.
8. r[std-sync.atomic.bits] `fetch_and`, `fetch_or` and `fetch_xor` combine the stored value and argument by bitwise AND, OR and XOR respectively. For `bool` these operations are logical. Each stores the result and returns the previous value.
9. r[std-sync.atomic.add] On an `Atomic[T]` with `T < AtomicInt`, `fetch_add` and `fetch_sub` write the sum or difference, wrapped as `wrapping_add` and `wrapping_sub` wrap it, and return the value before. They never panic.
10. r[std-sync.atomic.max] `fetch_max` and `fetch_min` write the larger or the smaller of the value and their argument, and return the value before.
11. r[std-sync.atomic.into-inner] `a.into_inner()` returns the value.
12. r[std-sync.atomic.not-copy] `Atomic[T]` is not `Copy`. A copy would be a second value that the first one's steps do not change.
13. r[std-sync.atomic.send] `Atomic[T]` is `Send` and `Sync`, by explicit implementations ([`module.marker.explicit.only`](../lang/10-modules.md#r-module.marker.explicit.only)), and never `Wire`. So a thread may borrow one, and a crossing closure may reach a top-level one.

> **Why.** This is Rust's `std::sync::atomic`, as one generic type, as
> Swift's `Atomic<Value>`, Zig's `std.atomic.Value(T)` and Rust nightly's
> `Atomic<T>` are. `fetch_max` and `fetch_min` are a compare-exchange
> loop, as Rust lowers them on Wasm. A program that never starts a
> thread ([`module.rt.thread.reachable`](../lang/10-modules.md#r-module.rt.thread.reachable))
> builds each step as a plain load and store.

## Orderings

Every atomic method names its memory ordering, from Rust's five:

```hd complete
use std.sync.Atomic

fn publish(ready: &Atomic[bool], seen: &Atomic[u32]) -> u32:
    ready.store(true, .Release)
    seen.load(.Acquire)
```

1. r[std-sync.ordering] A load takes a `LoadOrdering`: `.Relaxed`, `.Acquire` or `.SeqCst`. A store takes a `StoreOrdering`: `.Relaxed`, `.Release` or `.SeqCst`. A read-modify-write takes an `UpdateOrdering`: `.Relaxed`, `.Release`, `.Acquire`, `.AcqRel` or `.SeqCst`. `compare_exchange` takes an `UpdateOrdering` for its write and a `LoadOrdering` for a failed compare.
2. r[std-sync.ordering.invalid] An ordering that its operation's enum lacks, such as a `.Release` load or an `.Acquire` store, is an error. Error: `unknown-variant`.
3. r[std-sync.ordering.strongest] Each ordering is at least as strong as it says: every step is sequentially consistent ([`module.rt.memory.atomic`](../lang/10-modules.md#r-module.rt.memory.atomic)).

> **Why.** The names and rules follow Rust: a load cannot release and a
> store cannot acquire. Rust checks this at run time. A separate enum per
> operation lets hd check it at compile time, as Swift's
> `AtomicLoadOrdering`, `AtomicStoreOrdering` and `AtomicUpdateOrdering`
> do. Wasm runs every atomic as sequentially consistent, as Rust's
> `wasm32` atomics do for every ordering. The argument stays for a
> backend with weaker orderings.

## Mutex

A `Mutex[T]` holds a `T` that one thread at a time reads and writes,
inside `lock`:

```hd complete
use std.sync.Mutex

struct Totals:
    hits: u64
    peak: u32

TOTALS := Mutex::[Totals]::new(Totals { hits: 0, peak: 0 })

fn visit(size: u32) -> u64:
    TOTALS.lock(fn(t: &mut Totals) -> u64:
        t.hits += 1
        if size > t.peak:
            t.peak = size
        t.hits
    )

fn keep(seen: &Mutex[List[u32]], page: u32) -> usize:
    seen.lock(fn(pages: &mut List[u32]) -> usize:
        pages.push(page)
        pages.len()
    )
```

1. r[std-sync.mutex.holds] `Mutex[T]` takes a `T` that is `Send` and `Sync`: it holds no counted buffer ([`module.marker.sync.meaning`](../lang/10-modules.md#r-module.marker.sync.meaning)). So it holds integers, `bool`, `char`, and structs and enums of them, and a `List` or a `Map` of them. Another `T` is an error that names the field holding the counted buffer ([`module.marker.unsatisfied.part`](../lang/10-modules.md#r-module.marker.unsatisfied.part)). Error: `unsatisfied-trait-bound`.
2. r[std-sync.mutex.new] `Mutex::new(value)` returns an unlocked `Mutex[T]` that owns `value`.
3. r[std-sync.mutex.lock] `m.lock(body)` waits for the lock and acquires it exclusively. It calls `body` with a `&mut T` to the value, releases the lock and returns the result. Waiting blocks the thread without suspending.
4. r[std-sync.mutex.lock.order] Every write `body` makes happens before what a later holder's `body` reads.
5. r[std-sync.mutex.reentry] A thread that holds the lock and locks it again never returns from that `lock`. In a program that may start no thread ([`module.rt.thread.reachable`](../lang/10-modules.md#r-module.rt.thread.reachable)), it panics instead. Panic: `borrow-conflict`.
6. r[std-sync.mutex.try-lock] If the lock is free, `m.try_lock(body)` calls `body` as `lock` does and returns `.Some` of the result. Otherwise it returns `.None` immediately without calling `body`.
7. r[std-sync.mutex.get-mut] `m.get_mut()` returns a `&mut T` to the value without locking: a `&mut Mutex[T]` rules out every other holder.
8. r[std-sync.mutex.into-inner] `m.into_inner()` returns the value.
9. r[std-sync.mutex.not-copy] `Mutex[T]` is not `Copy`.
10. r[std-sync.mutex.stop] A thread that stops while `body` runs, by a panic or any other stop, stops the whole program, by [`module.rt.thread.stop.held`](../lang/10-modules.md#r-module.rt.thread.stop.held). No later `lock` waits forever or sees the value `body` left half written.
11. r[std-sync.mutex.send] `Mutex[T]` is `Send` and `Sync`, by explicit implementations, and never `Wire`. So threads may lend one, and a crossing closure may reach a top-level one.

> **Why.** Rust's `Mutex` returns a guard and a `Result` that a panicking holder poisons.
> hd uses a closure like Swift's `Mutex.withLock`.
> No `&mut T` outlives the lock, and no lock spans a `!`.
>
> The value holds no counted buffer because counts are never atomic
> ([`module.marker.send.counts`](../lang/10-modules.md#r-module.marker.send.counts)).
> Copying out a counted value could change its count concurrently with another thread.
>
> The lock word is Drepper's three states, as Rust's `futex` mutex on
> Linux and `wasm32`. An uncontended lock uses one compare-exchange to lock
> and one swap to unlock. A waiter reads the word 100 times, then waits on it.

## AsyncMutex

An `AsyncMutex[T]` holds a `T` that one task at a time reads and writes,
inside `lock!`, whose body may suspend. A task that waits for it
suspends instead of blocking its thread:

```hd complete
use std.sync.AsyncMutex
use std.time.{Clock, ms, sleep}

struct Conn:
    sent: u32

LINE := AsyncMutex::[Conn]::new(Conn { sent: 0 })

fn send!(frame: u32) -> u32 $ Clock:
    LINE.lock!(fn!(c: &mut Conn) -> u32 $ Clock:
        sleep!(ms(1))
        c.sent += frame
        c.sent
    )
```

1. r[std-sync.async-mutex.new] `AsyncMutex::new(value)` returns an unlocked `AsyncMutex[T]` that owns `value`. `T` may be any type.
2. r[std-sync.async-mutex.lock] `m.lock!(body)` suspends until its task acquires the lock. As in [`std-sync.mutex.lock`](#r-std-sync.mutex.lock), the callback receives a `&mut T` to the value. The task releases the lock before returning the callback result. The callback has type `fn!(&mut T) -> R $ S`, may suspend and requires `S`. While a task waits, the other tasks of its thread run.
3. r[std-sync.async-mutex.lock.order] Writes by the `lock!` callback happen before reads by a later holder's callback, as in [`std-sync.mutex.lock.order`](#r-std-sync.mutex.lock.order).
4. r[std-sync.async-mutex.fifo] Waiting tasks take the lock in the order they began to wait. A `lock!` that starts while a task waits waits behind it, even when the lock is between two holders.
5. r[std-sync.async-mutex.cancel-wait] Cancelling or abandoning a task waiting in `lock!` removes it from the queue without running its `body`. The remaining waiters keep their order. If the task already received the lock, it passes to the next waiter.
6. r[std-sync.async-mutex.cancel-body] Cancelling or abandoning a task while its `body` runs unwinds `body` by [Cancellation](../lang/11-requirements-and-suspension.md#cancellation), then ends the lock, so the next waiter takes it. The value keeps every write `body` made before the suspension point where the cancel reached it.
7. r[std-sync.async-mutex.dropped] A started `lock!` dropped without a cancel runs no cleanup, by [`req.discard.dropped`](../lang/11-requirements-and-suspension.md#r-req.discard.dropped), so it keeps the lock or its place in line.
8. r[std-sync.async-mutex.reentry] A task that holds the lock and calls `lock!` on it again never returns from that `lock!`.
9. r[std-sync.async-mutex.try-lock] `m.try_lock!(body)` calls `body` as `lock!` does and returns `.Some` of its result when no task holds the lock. Otherwise it returns `.None` at once, without calling `body` or waiting.
10. r[std-sync.async-mutex.get-mut] `m.get_mut()` returns a `&mut T` to the value without locking, and `m.into_inner()` returns the value.
11. r[std-sync.async-mutex.stop] A thread that stops while one of its tasks holds the lock or waits for it stops the whole program, by [`module.rt.thread.stop.held`](../lang/10-modules.md#r-module.rt.thread.stop.held). So no waiter waits forever for a holder that is gone. A cancel is no stop: it ends the lock by rule 6.
12. r[std-sync.async-mutex.send] `AsyncMutex[T]` is not `Copy`. It is `Send` and `Sync` when `T` is both, by explicit implementations, and never `Wire`. So threads share one only of a value with no counted buffer; the tasks of one thread share one of any value.

> **Why.** This follows `tokio::sync::Mutex` with a closure body like `Mutex.lock`.
> Waiters queue in arrival order, as in Tokio and Kotlin.
> The holder hands the lock directly to the first waiter, preventing newcomers from passing it.
> Cancellation follows Kotlin's prompt cancellation and Tokio's dropped `Acquire`.
>
> An uncontended `lock!` adds one compare-exchange on entry and one on exit, without allocating.
> Each waiter needs one 16-byte node and one wait on its word.
> Node uses `Atomics.waitAsync` and the native host uses a waiter thread ([`module.rt.thread.running`](../lang/10-modules.md#r-module.rt.thread.running)).
> A program with no thread uses a wait cell. Each hand-off wakes one waiter.

## OnceLock

A `OnceLock[T]` holds a value that is set at most once, then read in
place:

```hd complete
use std.sync.OnceLock

LIMIT := OnceLock::[u64]::new()

fn limit() -> u64:
    *LIMIT.get_or_init(fn() -> u64: 4096)

fn configure(value: u64) -> bool:
    LIMIT.set(value).is_ok()
```

1. r[std-sync.once.new] `OnceLock::new()` returns an empty `OnceLock[T]`.
2. r[std-sync.once.get] `cell.get()` returns `.Some` of a `&T` to the value once one was stored, and `.None` before. A stored value never changes.
3. r[std-sync.once.set] `cell.set(value)` stores `value` and returns `.Ok(())` when the cell is empty. Otherwise it returns `.Err(value)`, after any `get_or_init` that another thread runs has stored its value.
4. r[std-sync.once.get-or-init] `cell.get_or_init(init)` returns a `&T` to the value, and calls `init` first to make it when the cell is empty. When several threads call it on an empty cell, one calls `init`, and the others wait until it stored its value.
5. r[std-sync.once.reentry] An `init` that calls `get_or_init` or `set` on its own cell never returns. When the program cannot start a thread ([`module.rt.thread.reachable`](../lang/10-modules.md#r-module.rt.thread.reachable)), this recursive initialization panics instead. Panic: `borrow-conflict`.
6. r[std-sync.once.stop] A thread that stops while its `init` runs, or while its `set` stores, stops the whole program, by [`module.rt.thread.stop.held`](../lang/10-modules.md#r-module.rt.thread.stop.held), so no waiter waits forever.
7. r[std-sync.once.into-inner] `cell.into_inner()` returns `.Some` of the value, or `.None` when none was stored.
8. r[std-sync.once.send] `OnceLock[T]` is neither `Copy` nor `Wire`. Explicit implementations give the cell `Send` and `Sync` when `T` implements both. Threads can therefore share a cell only if its value contains no counted buffer. On one thread it holds any value.

> **Why.** This is Rust's `std::sync::OnceLock`, with its contract that a
> lost `set` gives the value back. Threads read a stored value at once,
> so it must hold no non-atomic count ([`module.marker.sync.meaning`](../lang/10-modules.md#r-module.marker.sync.meaning)).
> The state word has Rust's `Once` states: empty, running, running with
> waiters, done. `get` is one atomic load.

## LazyLock

A `LazyLock[T]` makes its value on the first `get`:

```hd complete
use std.sync.LazyLock

PRIMES := LazyLock::new(fn() -> List[u32]: [2, 3, 5, 7, 11])

fn prime(index: usize) -> u32:
    PRIMES.get()[index]
```

1. r[std-sync.lazy.new] `LazyLock::new(init)` returns a `LazyLock[T]` that holds no value yet.
2. r[std-sync.lazy.get] `lazy.get()` returns a `&T` to the value, and calls `init` first to make it on the first call, as `get_or_init` does.
3. r[std-sync.lazy.one-thread] `LazyLock[T]` is neither `Send` nor `Sync`, since it keeps a function value ([`fn.crossing.fn-value`](../lang/07-functions.md#r-fn.crossing.fn-value)). So no other thread may reach one: threads use `OnceLock.get_or_init`.

> **Why.** Rust's `LazyLock` is `Sync`; hd's keeps `init` as a function
> value, which no thread may take, so it is one thread's.

## RwLock

A `RwLock[T]` lets many threads read its value at once, or one thread
write it:

```hd complete
use std.sync.RwLock

struct Limits:
    soft: u32
    hard: u32

LIMITS := RwLock::[Limits]::new(Limits { soft: 10, hard: 20 })

fn soft() -> u32:
    LIMITS.read(fn(l: &Limits) -> u32: l.soft)

fn raise(by: u32) -> void:
    LIMITS.write(fn(l: &mut Limits) -> void:
        l.soft += by
        l.hard += by
    )
```

1. r[std-sync.rwlock.new] `RwLock::new(value)` returns an unlocked `RwLock[T]` that owns `value`.
2. r[std-sync.rwlock.read] `lock.read(body)` waits until no thread writes and no writer waits, then calls `body` with a `&T` to the value and returns what it returned. Readers hold the lock at the same time.
3. r[std-sync.rwlock.write] `lock.write(body)` waits until no thread reads or writes, then calls `body` with a `&mut T` to the value and returns what it returned. Every write `body` makes happens before what a later reader or writer reads.
4. r[std-sync.rwlock.writer-first] Once a writer waits, a thread that starts to read waits for it, so readers never keep a writer waiting forever.
5. r[std-sync.rwlock.reentry] A thread holding a write lock never returns from another read or write on that lock. The same applies to writing while holding a read lock. These attempts panic instead if the program cannot start a thread ([`module.rt.thread.reachable`](../lang/10-modules.md#r-module.rt.thread.reachable)). Panic: `borrow-conflict`. A read inside another read on one thread returns.
6. r[std-sync.rwlock.stop] A thread that stops while a `read` or `write` body of its runs stops the whole program, by [`module.rt.thread.stop.held`](../lang/10-modules.md#r-module.rt.thread.stop.held).
7. r[std-sync.rwlock.get-mut] `lock.get_mut()` returns a `&mut T` to the value without locking, and `lock.into_inner()` returns the value.
8. r[std-sync.rwlock.send] `RwLock[T]` is never `Copy` or `Wire`. It explicitly implements `Send` and `Sync` when `T` implements both. Since readers can copy values out concurrently, sharing across threads requires a value without counted buffers. A single thread may store any value.

> **Why.** This follows Rust's `RwLock` with a closure body like `Mutex.lock`.
> A waiting writer turns away new readers, as in Rust's futex `RwLock`.
> An uncontended `read` takes one load and one compare-exchange, then one subtraction on release.
> A `write` takes one compare-exchange and one store.
>
> A waiter sleeps on the state word unless the lock is free and a writer is waiting.
> In that case it sleeps on the waiting writer count.
> This avoids lost wakes and polling.

## Condvar

A `Condvar` lets a thread wait, with a `Mutex` locked, until another
thread changes the value and notifies it:

```hd complete std/sync/condvar/threads-wait-for-a-condition-and-notify.hd
use std.sync.{Condvar, Mutex}

QUEUE := Mutex::[u32]::new(0)
READY := Condvar::new()

fn produce() -> void:
    QUEUE.lock(fn(jobs: &mut u32) -> void: *jobs += 1)
    READY.notify_one()

fn consume() -> u32:
    READY.wait_while(&QUEUE, fn(jobs: &mut u32) -> bool: *jobs == 0, fn(jobs: &mut u32) -> u32:
        *jobs -= 1
        *jobs
    )
```

1. r[std-sync.condvar.new] `Condvar::new()` returns a condition variable that no thread waits on.
2. r[std-sync.condvar.wait-while] `c.wait_while(mutex, condition, body)` locks `mutex` as [`lock`](#r-std-sync.mutex.lock) does. While `condition` returns `true` for the value, it unlocks `mutex`, waits for a notify, and locks it again. It then calls `body` with the value, ends the lock, and returns what `body` returned.
3. r[std-sync.condvar.wait-while.no-miss] A notify that comes after `condition` returned `true` ends that wait, so no notify between the check and the wait is lost. `condition` may run again with no notify, as after Rust's spurious wake-up.
4. r[std-sync.condvar.notify] `c.notify_one()` wakes one thread that waits on `c`, and `c.notify_all()` wakes every one. With no waiter, each does nothing.
5. r[std-sync.condvar.no-thread] In a program that may start no thread ([`module.rt.thread.reachable`](../lang/10-modules.md#r-module.rt.thread.reachable)), a `wait_while` whose `condition` returns `true` panics, since no notify can come. Panic: `borrow-conflict`.
6. r[std-sync.condvar.send] `Condvar` is `Send` and `Sync`, and not `Copy`.

> **Why.** Rust's `Condvar::wait` takes the mutex's guard and returns
> it, and hd's `lock` has no guard. So the wait is the closure form of
> Rust's `wait_while`, which also rechecks the condition after each wake.
> As in Rust's futex condition variable, the word holds a sequence number.
> A notification increments the number and wakes waiters.
> A waiter reads the number before unlocking and waits only while it remains unchanged.

## Barrier

A `Barrier` is a point that a fixed number of threads reach before any
of them goes on:

```hd complete std/sync/barrier/threads-meet-at-a-reused-barrier-with-one-leader-each-time.hd
use std.sync.Barrier

GATE := Barrier::new(3)

fn step(round: u32) -> bool:
    GATE.wait().is_leader()
```

1. r[std-sync.barrier.new] `Barrier::new(count)` returns a barrier for `count` threads.
2. r[std-sync.barrier.wait] `b.wait()` returns once `count` threads have called it in the current generation. The last of them starts the next generation, so the barrier may be used again. With a `count` of 0 or 1, every `wait` returns at once.
3. r[std-sync.barrier.leader] `wait` returns a `BarrierWaitResult` whose `is_leader()` is `true` in exactly one thread of each generation, the last to arrive.
4. r[std-sync.barrier.no-thread] In a program that may start no thread, a `wait` that must wait for another thread panics. Panic: `borrow-conflict`.
5. r[std-sync.barrier.send] `Barrier` is `Send` and `Sync`, and not `Copy`.

> **Why.** Rust's `Barrier` is a mutex over the arrival count and a
> condition variable, and so is this one. Go's `sync.WaitGroup` waits for
> a count of other tasks instead; `std.thread`'s `scope` and `join` cover
> that.
