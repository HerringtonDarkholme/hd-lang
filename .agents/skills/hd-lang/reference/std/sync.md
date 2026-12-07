# Module `std.sync`

Shared ownership and shared state across threads.

- [`Arc`](#Arc): An owner of a `T` that several threads may hold at once.
- [`Weak`](#Weak): A reference to an `Arc`'s value that does not keep it alive.
- [`LoadOrdering`](#LoadOrdering): The ordering of an atomic load: `Relaxed`, `Acquire` or `SeqCst`, as Rust's `Ordering` for a load.
- [`StoreOrdering`](#StoreOrdering): The ordering of an atomic store: `Relaxed`, `Release` or `SeqCst`, as Rust's `Ordering` for a store.
- [`UpdateOrdering`](#UpdateOrdering): The ordering of an atomic read-modify-write: each of Rust's five.
- [`AtomicValue`](#AtomicValue): A type an `Atomic` holds: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`.
- [`AtomicInt`](#AtomicInt): An `AtomicValue` that is an integer.
- [`Atomic`](#Atomic): A `T` that threads read and change in one step each.
- [`Mutex`](#Mutex): A `T` that one thread at a time reads and writes, inside `lock`.
- [`Condvar`](#Condvar): A condition that threads wait for with a `Mutex`, until another thread notifies it.
- [`Barrier`](#Barrier): A point that `count` threads reach before any of them goes on.
- [`BarrierWaitResult`](#BarrierWaitResult): What `Barrier.wait` tells a thread: whether it was the last to arrive.
- [`AsyncMutex`](#AsyncMutex): A `T` that one task at a time reads and writes, inside `lock!`, whose body may suspend.
- [`OnceLock`](#OnceLock): A value set at most once, then read in place.
- [`LazyLock`](#LazyLock): A value that `init` makes on the first `get`.
- [`RwLock`](#RwLock): A `T` that many threads read at once, or one thread writes.

<a id="Arc"></a>
## `Arc`

```hd
pub struct Arc[T < ?Copy]:
    # private fields omitted
```

An owner of a `T` that several threads may hold at once. A clone shares the value and adds to its count; the drop of the last one drops the value.
See [std-sync.arc.new](spec/std/sync.md#r-std-sync.arc.new).

<a id="Arc.new"></a>
### `Arc.new`

```hd
pub fn new(value: T) -> Arc[T]
```

A new `Arc` that owns `value`, with a strong count of one.
See [std-sync.arc.new](spec/std/sync.md#r-std-sync.arc.new).

<a id="Arc.clone"></a>
### `Arc.clone`

```hd
pub fn clone(&self) -> Arc[T]
```

Another `Arc` that owns the same value.
See [std-sync.arc.clone](spec/std/sync.md#r-std-sync.arc.clone).

<a id="Arc.get"></a>
### `Arc.get`

```hd
pub fn get(&self) -> &T
```

The value, lent for as long as this `Arc` is.
See [std-sync.arc.get](spec/std/sync.md#r-std-sync.arc.get).

<a id="Arc.strong_count"></a>
### `Arc.strong_count`

```hd
pub fn strong_count(this: &Arc[T]) -> usize
```

How many `Arc`s own the value; another thread may change it at any time.
See [std-sync.arc.counts](spec/std/sync.md#r-std-sync.arc.counts).

<a id="Arc.weak_count"></a>
### `Arc.weak_count`

```hd
pub fn weak_count(this: &Arc[T]) -> usize
```

How many `Weak`s refer to the value; another thread may change it at any time.
See [std-sync.arc.counts](spec/std/sync.md#r-std-sync.arc.counts).

<a id="Arc.ptr_eq"></a>
### `Arc.ptr_eq`

```hd
pub fn ptr_eq(a: &Arc[T], b: &Arc[T]) -> bool
```

Whether `a` and `b` own the same value.
See [std-sync.arc.ptr-eq](spec/std/sync.md#r-std-sync.arc.ptr-eq).

<a id="Arc.downgrade"></a>
### `Arc.downgrade`

```hd
pub fn downgrade(this: &Arc[T]) -> Weak[T]
```

A `Weak` to the value.
See [std-sync.weak.downgrade](spec/std/sync.md#r-std-sync.weak.downgrade).

<a id="Arc.get_mut"></a>
### `Arc.get_mut`

```hd
pub fn get_mut(this: &mut Arc[T]) -> (&mut T)?
```

The value to change, when no other `Arc` or `Weak` holds it.
See [std-sync.arc.get-mut](spec/std/sync.md#r-std-sync.arc.get-mut).

<a id="Arc.try_unwrap"></a>
### `Arc.try_unwrap`

```hd
pub fn try_unwrap(this: Arc[T]) -> Result[T, Arc[T]]
```

The value, when this is the only `Arc` that owns it; else `.Err` gives the `Arc` back.
See [std-sync.arc.try-unwrap](spec/std/sync.md#r-std-sync.arc.try-unwrap).

<a id="Weak"></a>
## `Weak`

```hd
pub struct Weak[T < ?Copy]:
    # private fields omitted
```

A reference to an `Arc`'s value that does not keep it alive.
See [std-sync.weak.downgrade](spec/std/sync.md#r-std-sync.weak.downgrade).

<a id="Weak.upgrade"></a>
### `Weak.upgrade`

```hd
pub fn upgrade(&self) -> Arc[T]?
```

A new `Arc` to the value while an `Arc` still owns it, and `.None` after the value was dropped.
See [std-sync.weak.upgrade](spec/std/sync.md#r-std-sync.weak.upgrade).

<a id="Weak.clone"></a>
### `Weak.clone`

```hd
pub fn clone(&self) -> Weak[T]
```

Another `Weak` to the same value.
See [std-sync.weak.clone](spec/std/sync.md#r-std-sync.weak.clone).

<a id="LoadOrdering"></a>
## `LoadOrdering`

```hd
pub enum LoadOrdering:
    Relaxed
    Acquire
    SeqCst
```

The ordering of an atomic load: `Relaxed`, `Acquire` or `SeqCst`, as Rust's `Ordering` for a load.
See [std-sync.ordering](spec/std/sync.md#r-std-sync.ordering).

<a id="StoreOrdering"></a>
## `StoreOrdering`

```hd
pub enum StoreOrdering:
    Relaxed
    Release
    SeqCst
```

The ordering of an atomic store: `Relaxed`, `Release` or `SeqCst`, as Rust's `Ordering` for a store.
See [std-sync.ordering](spec/std/sync.md#r-std-sync.ordering).

<a id="UpdateOrdering"></a>
## `UpdateOrdering`

```hd
pub enum UpdateOrdering:
    Relaxed
    Release
    Acquire
    AcqRel
    SeqCst
```

The ordering of an atomic read-modify-write: each of Rust's five.
See [std-sync.ordering](spec/std/sync.md#r-std-sync.ordering).

<a id="AtomicValue"></a>
## `AtomicValue`

```hd
pub trait AtomicValue < Copy:
    fn to_atomic_bits(self) -> u64
    fn from_atomic_bits(bits: u64) -> Self
```

A type an `Atomic` holds: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`. Sealed: only std implements it.
See [std-sync.atomic.values](spec/std/sync.md#r-std-sync.atomic.values).

<a id="AtomicValue.to_atomic_bits"></a>
### `AtomicValue.to_atomic_bits`

```hd
fn to_atomic_bits(self) -> u64
```

The value's bits, as the low bits of a `u64`.

<a id="AtomicValue.from_atomic_bits"></a>
### `AtomicValue.from_atomic_bits`

```hd
fn from_atomic_bits(bits: u64) -> Self
```

The value whose bits are the low bits of `bits`.

<a id="AtomicInt"></a>
## `AtomicInt`

```hd
pub trait AtomicInt < AtomicValue & Integer
```

An `AtomicValue` that is an integer. Sealed: only std implements it.
See [std-sync.atomic.values](spec/std/sync.md#r-std-sync.atomic.values).

<a id="Atomic"></a>
## `Atomic`

```hd
pub struct Atomic[T < AtomicValue]:
    # private fields omitted
```

A `T` that threads read and change in one step each.
See [std-sync.atomic.new](spec/std/sync.md#r-std-sync.atomic.new).

<a id="Atomic.new"></a>
### `Atomic.new`

```hd
pub fn new(value: T) -> Atomic[T]
```

An atomic that holds `value`.
See [std-sync.atomic.new](spec/std/sync.md#r-std-sync.atomic.new).

<a id="Atomic.load"></a>
### `Atomic.load`

```hd
pub fn load(&self, order: LoadOrdering) -> T
```

The value now.
See [std-sync.atomic.load](spec/std/sync.md#r-std-sync.atomic.load).

<a id="Atomic.store"></a>
### `Atomic.store`

```hd
pub fn store(&self, value: T, order: StoreOrdering) -> void
```

Writes `value`.
See [std-sync.atomic.store](spec/std/sync.md#r-std-sync.atomic.store).

<a id="Atomic.swap"></a>
### `Atomic.swap`

```hd
pub fn swap(&self, value: T, order: UpdateOrdering) -> T
```

Writes `value` and returns the value before.
See [std-sync.atomic.swap](spec/std/sync.md#r-std-sync.atomic.swap).

<a id="Atomic.compare_exchange"></a>
### `Atomic.compare_exchange`

```hd
pub fn compare_exchange(
    &self,
    current: T,
    new: T,
    success: UpdateOrdering,
    failure: LoadOrdering,
) -> Result[T, T]
```

Writes `new` when the value is `current`, as one step: `.Ok` of the value before, or `.Err` of the value found.
See [std-sync.atomic.compare-exchange](spec/std/sync.md#r-std-sync.atomic.compare-exchange).

<a id="Atomic.fetch_and"></a>
### `Atomic.fetch_and`

```hd
pub fn fetch_and(&self, value: T, order: UpdateOrdering) -> T
```

Bitwise `&` with `value` (logical for `bool`); returns the value before.
See [std-sync.atomic.bits](spec/std/sync.md#r-std-sync.atomic.bits).

<a id="Atomic.fetch_or"></a>
### `Atomic.fetch_or`

```hd
pub fn fetch_or(&self, value: T, order: UpdateOrdering) -> T
```

Bitwise `|` with `value` (logical for `bool`); returns the value before.
See [std-sync.atomic.bits](spec/std/sync.md#r-std-sync.atomic.bits).

<a id="Atomic.fetch_xor"></a>
### `Atomic.fetch_xor`

```hd
pub fn fetch_xor(&self, value: T, order: UpdateOrdering) -> T
```

Bitwise `^` with `value` (logical for `bool`); returns the value before.
See [std-sync.atomic.bits](spec/std/sync.md#r-std-sync.atomic.bits).

<a id="Atomic.into_inner"></a>
### `Atomic.into_inner`

```hd
pub fn into_inner(self) -> T
```

The value, with no other holder left.
See [std-sync.atomic.into-inner](spec/std/sync.md#r-std-sync.atomic.into-inner).

<a id="Atomic.fetch_add"></a>
### `Atomic.fetch_add`

```hd
pub fn fetch_add(&self, value: T, order: UpdateOrdering) -> T
```

Adds `value`, wrapping as `wrapping_add` does; returns the value before.
See [std-sync.atomic.add](spec/std/sync.md#r-std-sync.atomic.add).

<a id="Atomic.fetch_sub"></a>
### `Atomic.fetch_sub`

```hd
pub fn fetch_sub(&self, value: T, order: UpdateOrdering) -> T
```

Subtracts `value`, wrapping as `wrapping_sub` does; returns the value before.
See [std-sync.atomic.add](spec/std/sync.md#r-std-sync.atomic.add).

<a id="Atomic.fetch_max"></a>
### `Atomic.fetch_max`

```hd
pub fn fetch_max(&self, value: T, order: UpdateOrdering) -> T
```

Stores the larger of the value and `value`; returns the value before.
See [std-sync.atomic.max](spec/std/sync.md#r-std-sync.atomic.max).

<a id="Atomic.fetch_min"></a>
### `Atomic.fetch_min`

```hd
pub fn fetch_min(&self, value: T, order: UpdateOrdering) -> T
```

Stores the smaller of the value and `value`; returns the value before.
See [std-sync.atomic.max](spec/std/sync.md#r-std-sync.atomic.max).

<a id="Mutex"></a>
## `Mutex`

```hd
pub struct Mutex[T < ?Copy & Send & Sync]:
    # private fields omitted
```

A `T` that one thread at a time reads and writes, inside `lock`. `T` holds no counted buffer: integers, `bool`, `char`, and structs and enums of them, `UniqList` and `UniqMap` among them.
See [std-sync.mutex.holds](spec/std/sync.md#r-std-sync.mutex.holds).

<a id="Mutex.new"></a>
### `Mutex.new`

```hd
pub fn new(value: T) -> Mutex[T]
```

A mutex that owns `value`, unlocked.
See [std-sync.mutex.new](spec/std/sync.md#r-std-sync.mutex.new).

<a id="Mutex.lock"></a>
### `Mutex.lock`

```hd
pub fn lock[R < ?Copy](&self, body: fn(&mut T) -> R) -> R
```

Waits until no thread holds the lock, then calls `body` with the value and returns its result. The lock ends when `body` returns.
See [std-sync.mutex.lock](spec/std/sync.md#r-std-sync.mutex.lock).

<a id="Mutex.try_lock"></a>
### `Mutex.try_lock`

```hd
pub fn try_lock[R < ?Copy](&self, body: fn(&mut T) -> R) -> R?
```

Calls `body` as `lock` does when no thread holds the lock; else `.None` at once, without calling it.
See [std-sync.mutex.try-lock](spec/std/sync.md#r-std-sync.mutex.try-lock).

<a id="Mutex.get_mut"></a>
### `Mutex.get_mut`

```hd
pub fn get_mut(&mut self) -> &mut T
```

The value, with no lock: `&mut self` already rules out every other holder.
See [std-sync.mutex.get-mut](spec/std/sync.md#r-std-sync.mutex.get-mut).

<a id="Mutex.into_inner"></a>
### `Mutex.into_inner`

```hd
pub fn into_inner(self) -> T
```

The value, with no lock.
See [std-sync.mutex.into-inner](spec/std/sync.md#r-std-sync.mutex.into-inner).

<a id="Condvar"></a>
## `Condvar`

```hd
pub struct Condvar:
    # private fields omitted
```

A condition that threads wait for with a `Mutex`, until another thread notifies it.
See [std-sync.condvar.new](spec/std/sync.md#r-std-sync.condvar.new).

<a id="Condvar.new"></a>
### `Condvar.new`

```hd
pub fn new() -> Condvar
```

A condition variable with no waiter.
See [std-sync.condvar.new](spec/std/sync.md#r-std-sync.condvar.new).

<a id="Condvar.wait_while"></a>
### `Condvar.wait_while`

```hd
pub fn wait_while[T < ?Copy & Send & Sync, R < ?Copy](
    &self,
    mutex: &Mutex[T],
    condition: fn(&mut T) -> bool,
    body: fn(&mut T) -> R,
) -> R
```

Locks `mutex`, waits while `condition` holds for its value, then calls `body` with the value and returns its result.
See [std-sync.condvar.wait-while](spec/std/sync.md#r-std-sync.condvar.wait-while).

<a id="Condvar.notify_one"></a>
### `Condvar.notify_one`

```hd
pub fn notify_one(&self) -> void
```

Wakes one thread that waits on this condition variable, if any.
See [std-sync.condvar.notify](spec/std/sync.md#r-std-sync.condvar.notify).

<a id="Condvar.notify_all"></a>
### `Condvar.notify_all`

```hd
pub fn notify_all(&self) -> void
```

Wakes every thread that waits on this condition variable.
See [std-sync.condvar.notify](spec/std/sync.md#r-std-sync.condvar.notify).

<a id="Barrier"></a>
## `Barrier`

```hd
pub struct Barrier:
    # private fields omitted
```

A point that `count` threads reach before any of them goes on.
See [std-sync.barrier.new](spec/std/sync.md#r-std-sync.barrier.new).

<a id="Barrier.new"></a>
### `Barrier.new`

```hd
pub fn new(count: usize) -> Barrier
```

A barrier for `count` threads.
See [std-sync.barrier.new](spec/std/sync.md#r-std-sync.barrier.new).

<a id="Barrier.wait"></a>
### `Barrier.wait`

```hd
pub fn wait(&self) -> BarrierWaitResult
```

Waits until `count` threads have called `wait` in this generation, then returns in each.
See [std-sync.barrier.wait](spec/std/sync.md#r-std-sync.barrier.wait).

<a id="BarrierWaitResult"></a>
## `BarrierWaitResult`

```hd
pub struct BarrierWaitResult:
    # private fields omitted
```

What `Barrier.wait` tells a thread: whether it was the last to arrive.
See [std-sync.barrier.leader](spec/std/sync.md#r-std-sync.barrier.leader).

<a id="BarrierWaitResult.is_leader"></a>
### `BarrierWaitResult.is_leader`

```hd
pub fn is_leader(&self) -> bool
```

True for the one thread of each generation that arrived last.
See [std-sync.barrier.leader](spec/std/sync.md#r-std-sync.barrier.leader).

<a id="AsyncMutex"></a>
## `AsyncMutex`

```hd
pub struct AsyncMutex[T < ?Copy]:
    # private fields omitted
```

A `T` that one task at a time reads and writes, inside `lock!`, whose body may suspend. A waiting task suspends, and the waiters take the lock in the order they asked for it.
See [std-sync.async-mutex.lock](spec/std/sync.md#r-std-sync.async-mutex.lock).

<a id="AsyncMutex.new"></a>
### `AsyncMutex.new`

```hd
pub fn new(value: T) -> AsyncMutex[T]
```

A lock that owns `value`, unlocked.
See [std-sync.async-mutex.new](spec/std/sync.md#r-std-sync.async-mutex.new).

<a id="AsyncMutex.lock"></a>
### `AsyncMutex.lock`

```hd
pub fn lock![R < ?Copy, $ S](&self, body: fn!(&mut T) -> R $ S) -> R $ S
```

Suspends until the lock is this task's, then calls `body` with the value and returns its result. `body` may suspend; the lock ends when it returns or is cancelled.
See [std-sync.async-mutex.lock](spec/std/sync.md#r-std-sync.async-mutex.lock).

<a id="AsyncMutex.try_lock"></a>
### `AsyncMutex.try_lock`

```hd
pub fn try_lock![R < ?Copy, $ S](&self, body: fn!(&mut T) -> R $ S) -> R? $ S
```

Calls `body` as `lock!` does when no task holds the lock; else `.None` at once, without calling it.
See [std-sync.async-mutex.try-lock](spec/std/sync.md#r-std-sync.async-mutex.try-lock).

<a id="AsyncMutex.get_mut"></a>
### `AsyncMutex.get_mut`

```hd
pub fn get_mut(&mut self) -> &mut T
```

The value, with no lock: `&mut self` already rules out every other holder.
See [std-sync.async-mutex.get-mut](spec/std/sync.md#r-std-sync.async-mutex.get-mut).

<a id="AsyncMutex.into_inner"></a>
### `AsyncMutex.into_inner`

```hd
pub fn into_inner(self) -> T
```

The value, with no lock.
See [std-sync.async-mutex.get-mut](spec/std/sync.md#r-std-sync.async-mutex.get-mut).

<a id="OnceLock"></a>
## `OnceLock`

```hd
pub struct OnceLock[T < ?Copy]:
    # private fields omitted
```

A value set at most once, then read in place. `get_or_init` runs its function once, however many threads call it.
See [std-sync.once.new](spec/std/sync.md#r-std-sync.once.new).

<a id="OnceLock.new"></a>
### `OnceLock.new`

```hd
pub fn new() -> OnceLock[T]
```

An empty cell.
See [std-sync.once.new](spec/std/sync.md#r-std-sync.once.new).

<a id="OnceLock.get"></a>
### `OnceLock.get`

```hd
pub fn get(&self) -> (&T)?
```

The value, once a `set` or `get_or_init` stored one; it never changes after.
See [std-sync.once.get](spec/std/sync.md#r-std-sync.once.get).

<a id="OnceLock.set"></a>
### `OnceLock.set`

```hd
pub fn set(&self, value: T) -> Result[void, T]
```

Stores `value` when the cell is empty, and gives `.Ok`; else `.Err` gives `value` back. Waits while another thread's `get_or_init` runs.
See [std-sync.once.set](spec/std/sync.md#r-std-sync.once.set).

<a id="OnceLock.get_or_init"></a>
### `OnceLock.get_or_init`

```hd
pub fn get_or_init(&self, init: fn() -> T) -> &T
```

The value, calling `init` first when the cell is empty. One caller runs `init`; the others wait for it.
See [std-sync.once.get-or-init](spec/std/sync.md#r-std-sync.once.get-or-init).

<a id="OnceLock.into_inner"></a>
### `OnceLock.into_inner`

```hd
pub fn into_inner(self) -> T?
```

The value, if one was stored.
See [std-sync.once.into-inner](spec/std/sync.md#r-std-sync.once.into-inner).

<a id="LazyLock"></a>
## `LazyLock`

```hd
pub struct LazyLock[T < ?Copy]:
    # private fields omitted
```

A value that `init` makes on the first `get`. One thread only: it keeps a function value, which no thread may take.
See [std-sync.lazy.new](spec/std/sync.md#r-std-sync.lazy.new).

<a id="LazyLock.new"></a>
### `LazyLock.new`

```hd
pub fn new(init: fn() -> T) -> LazyLock[T]
```

A cell whose first `get` calls `init`.
See [std-sync.lazy.new](spec/std/sync.md#r-std-sync.lazy.new).

<a id="LazyLock.get"></a>
### `LazyLock.get`

```hd
pub fn get(&self) -> &T
```

The value, made by `init` on the first call.
See [std-sync.lazy.get](spec/std/sync.md#r-std-sync.lazy.get).

<a id="RwLock"></a>
## `RwLock`

```hd
pub struct RwLock[T < ?Copy]:
    # private fields omitted
```

A `T` that many threads read at once, or one thread writes.
See [std-sync.rwlock.new](spec/std/sync.md#r-std-sync.rwlock.new).

<a id="RwLock.new"></a>
### `RwLock.new`

```hd
pub fn new(value: T) -> RwLock[T]
```

A lock that owns `value`, unlocked.
See [std-sync.rwlock.new](spec/std/sync.md#r-std-sync.rwlock.new).

<a id="RwLock.read"></a>
### `RwLock.read`

```hd
pub fn read[R < ?Copy](&self, body: fn(&T) -> R) -> R
```

Waits until no thread writes, then calls `body` with the value and returns its result; other readers run at the same time.
See [std-sync.rwlock.read](spec/std/sync.md#r-std-sync.rwlock.read).

<a id="RwLock.write"></a>
### `RwLock.write`

```hd
pub fn write[R < ?Copy](&self, body: fn(&mut T) -> R) -> R
```

Waits until no thread reads or writes, then calls `body` with the value and returns its result.
See [std-sync.rwlock.write](spec/std/sync.md#r-std-sync.rwlock.write).

<a id="RwLock.get_mut"></a>
### `RwLock.get_mut`

```hd
pub fn get_mut(&mut self) -> &mut T
```

The value, with no lock: `&mut self` already rules out every other holder.
See [std-sync.rwlock.get-mut](spec/std/sync.md#r-std-sync.rwlock.get-mut).

<a id="RwLock.into_inner"></a>
### `RwLock.into_inner`

```hd
pub fn into_inner(self) -> T
```

The value, with no lock.
See [std-sync.rwlock.get-mut](spec/std/sync.md#r-std-sync.rwlock.get-mut).

Reference: [std.sync](spec/std/sync.md)
