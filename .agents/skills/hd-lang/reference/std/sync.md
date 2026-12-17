# Module `std.sync`

Shared ownership and shared state across threads.

<a id="Arc"></a>
## `Arc`

```hd
pub struct Arc[T]:
    # private fields omitted
```

An owner of a `T` that several threads may hold at once. A clone shares the value and adds to its count; the drop of the last one drops the value.
See [std-sync.arc.new](spec/std/sync.md#r-std-sync.arc.new).

`impl Arc`

<h3 id="Arc.new"><code>pub fn new(value: T) -&gt; Arc[T]</code></h3>

A new `Arc` that owns `value`, with a strong count of one.
See [std-sync.arc.new](spec/std/sync.md#r-std-sync.arc.new).

<h3 id="Arc.get"><code>pub fn get(&amp;self) -&gt; &amp;T</code></h3>

The value, lent for as long as this `Arc` is.
See [std-sync.arc.get](spec/std/sync.md#r-std-sync.arc.get).

<h3 id="Arc.strong_count"><code>pub fn strong_count(this: &amp;Arc[T]) -&gt; usize</code></h3>

How many `Arc`s own the value; another thread may change it at any time.
See [std-sync.arc.counts](spec/std/sync.md#r-std-sync.arc.counts).

<h3 id="Arc.weak_count"><code>pub fn weak_count(this: &amp;Arc[T]) -&gt; usize</code></h3>

How many `Weak`s refer to the value; another thread may change it at any time.
See [std-sync.arc.counts](spec/std/sync.md#r-std-sync.arc.counts).

<h3 id="Arc.ptr_eq"><code>pub fn ptr_eq(a: &amp;Arc[T], b: &amp;Arc[T]) -&gt; bool</code></h3>

Whether `a` and `b` own the same value.
See [std-sync.arc.ptr-eq](spec/std/sync.md#r-std-sync.arc.ptr-eq).

<h3 id="Arc.downgrade"><code>pub fn downgrade(this: &amp;Arc[T]) -&gt; Weak[T]</code></h3>

A `Weak` to the value.
See [std-sync.weak.downgrade](spec/std/sync.md#r-std-sync.weak.downgrade).

<h3 id="Arc.get_mut"><code>pub fn get_mut(this: &amp;mut Arc[T]) -&gt; (&amp;mut T)?</code></h3>

The value to change, when no other `Arc` or `Weak` holds it.
See [std-sync.arc.get-mut](spec/std/sync.md#r-std-sync.arc.get-mut).

<h3 id="Arc.try_unwrap"><code>pub fn try_unwrap(this: Arc[T]) -&gt; Result[T, Arc[T]]</code></h3>

The value, when this is the only `Arc` that owns it; else `.Err` gives the `Arc` back.
See [std-sync.arc.try-unwrap](spec/std/sync.md#r-std-sync.arc.try-unwrap).

<a id="Weak"></a>
## `Weak`

```hd
pub struct Weak[T]:
    # private fields omitted
```

A reference to an `Arc`'s value that does not keep it alive.
See [std-sync.weak.downgrade](spec/std/sync.md#r-std-sync.weak.downgrade).

`impl Weak`

<h3 id="Weak.upgrade"><code>pub fn upgrade(&amp;self) -&gt; Arc[T]?</code></h3>

A new `Arc` to the value while an `Arc` still owns it, and `.None` after the value was dropped.
See [std-sync.weak.upgrade](spec/std/sync.md#r-std-sync.weak.upgrade).

<a id="Atomic"></a>
## `Atomic`

```hd
pub struct Atomic[T < AtomicValue]:
    # private fields omitted
```

A `T` that threads read and change in one step each.
See [std-sync.atomic.new](spec/std/sync.md#r-std-sync.atomic.new).

`impl Atomic`

<h3 id="Atomic.new"><code>pub fn new(value: T) -&gt; Atomic[T]</code></h3>

An atomic that holds `value`.
See [std-sync.atomic.new](spec/std/sync.md#r-std-sync.atomic.new).

<h3 id="Atomic.load"><code>pub fn load(&amp;self, order: LoadOrdering) -&gt; T</code></h3>

The value now.
See [std-sync.atomic.load](spec/std/sync.md#r-std-sync.atomic.load).

<h3 id="Atomic.store"><code>pub fn store(&amp;self, value: T, order: StoreOrdering) -&gt; void</code></h3>

Writes `value`.
See [std-sync.atomic.store](spec/std/sync.md#r-std-sync.atomic.store).

<h3 id="Atomic.swap"><code>pub fn swap(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Writes `value` and returns the value before.
See [std-sync.atomic.swap](spec/std/sync.md#r-std-sync.atomic.swap).

<h3 id="Atomic.compare_exchange"><code>pub fn compare_exchange(
    &amp;self,
    current: T,
    new: T,
    success: UpdateOrdering,
    failure: LoadOrdering,
) -&gt; Result[T, T]</code></h3>

Writes `new` when the value is `current`, as one step: `.Ok` of the value before, or `.Err` of the value found.
See [std-sync.atomic.compare-exchange](spec/std/sync.md#r-std-sync.atomic.compare-exchange).

<h3 id="Atomic.fetch_and"><code>pub fn fetch_and(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `&` with `value` (logical for `bool`); returns the value before.
See [std-sync.atomic.bits](spec/std/sync.md#r-std-sync.atomic.bits).

<h3 id="Atomic.fetch_or"><code>pub fn fetch_or(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `|` with `value` (logical for `bool`); returns the value before.
See [std-sync.atomic.bits](spec/std/sync.md#r-std-sync.atomic.bits).

<h3 id="Atomic.fetch_xor"><code>pub fn fetch_xor(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `^` with `value` (logical for `bool`); returns the value before.
See [std-sync.atomic.bits](spec/std/sync.md#r-std-sync.atomic.bits).

<h3 id="Atomic.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no other holder left.
See [std-sync.atomic.into-inner](spec/std/sync.md#r-std-sync.atomic.into-inner).

<h3 id="Atomic.fetch_add"><code>pub fn fetch_add(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Adds `value`, wrapping as `wrapping_add` does; returns the value before.
See [std-sync.atomic.add](spec/std/sync.md#r-std-sync.atomic.add).

<h3 id="Atomic.fetch_sub"><code>pub fn fetch_sub(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Subtracts `value`, wrapping as `wrapping_sub` does; returns the value before.
See [std-sync.atomic.add](spec/std/sync.md#r-std-sync.atomic.add).

<h3 id="Atomic.fetch_max"><code>pub fn fetch_max(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Stores the larger of the value and `value`; returns the value before.
See [std-sync.atomic.max](spec/std/sync.md#r-std-sync.atomic.max).

<h3 id="Atomic.fetch_min"><code>pub fn fetch_min(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Stores the smaller of the value and `value`; returns the value before.
See [std-sync.atomic.max](spec/std/sync.md#r-std-sync.atomic.max).

<a id="Mutex"></a>
## `Mutex`

```hd
pub struct Mutex[T < Send & Sync]:
    # private fields omitted
```

A `T` that one thread at a time reads and writes, inside `lock`. `T` holds no counted buffer: integers, `bool`, `char`, and structs and enums of them, `List` and `Map` among them.
See [std-sync.mutex.holds](spec/std/sync.md#r-std-sync.mutex.holds).

`impl Mutex`

<h3 id="Mutex.new"><code>pub fn new(value: T) -&gt; Mutex[T]</code></h3>

A mutex that owns `value`, unlocked.
See [std-sync.mutex.new](spec/std/sync.md#r-std-sync.mutex.new).

<h3 id="Mutex.lock"><code>pub fn lock[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R</code></h3>

Waits until no thread holds the lock, then calls `body` with the value and returns its result. The lock ends when `body` returns.
See [std-sync.mutex.lock](spec/std/sync.md#r-std-sync.mutex.lock).

<h3 id="Mutex.try_lock"><code>pub fn try_lock[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R?</code></h3>

Calls `body` as `lock` does when no thread holds the lock; else `.None` at once, without calling it.
See [std-sync.mutex.try-lock](spec/std/sync.md#r-std-sync.mutex.try-lock).

<h3 id="Mutex.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

The value, with no lock: `&mut self` already rules out every other holder.
See [std-sync.mutex.get-mut](spec/std/sync.md#r-std-sync.mutex.get-mut).

<h3 id="Mutex.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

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

`impl Condvar`

<h3 id="Condvar.new"><code>pub fn new() -&gt; Condvar</code></h3>

A condition variable with no waiter.
See [std-sync.condvar.new](spec/std/sync.md#r-std-sync.condvar.new).

<h3 id="Condvar.wait_while"><code>pub fn wait_while[T &lt; Send &amp; Sync, R](
    &amp;self,
    mutex: &amp;Mutex[T],
    condition: fn(&amp;mut T) -&gt; bool,
    body: fn(&amp;mut T) -&gt; R,
) -&gt; R</code></h3>

Locks `mutex`, waits while `condition` holds for its value, then calls `body` with the value and returns its result.
See [std-sync.condvar.wait-while](spec/std/sync.md#r-std-sync.condvar.wait-while).

<h3 id="Condvar.notify_one"><code>pub fn notify_one(&amp;self) -&gt; void</code></h3>

Wakes one thread that waits on this condition variable, if any.
See [std-sync.condvar.notify](spec/std/sync.md#r-std-sync.condvar.notify).

<h3 id="Condvar.notify_all"><code>pub fn notify_all(&amp;self) -&gt; void</code></h3>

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

`impl Barrier`

<h3 id="Barrier.new"><code>pub fn new(count: usize) -&gt; Barrier</code></h3>

A barrier for `count` threads.
See [std-sync.barrier.new](spec/std/sync.md#r-std-sync.barrier.new).

<h3 id="Barrier.wait"><code>pub fn wait(&amp;self) -&gt; BarrierWaitResult</code></h3>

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

`impl BarrierWaitResult`

<h3 id="BarrierWaitResult.is_leader"><code>pub fn is_leader(&amp;self) -&gt; bool</code></h3>

True for the one thread of each generation that arrived last.
See [std-sync.barrier.leader](spec/std/sync.md#r-std-sync.barrier.leader).

<a id="AsyncMutex"></a>
## `AsyncMutex`

```hd
pub struct AsyncMutex[T]:
    # private fields omitted
```

A `T` that one task at a time reads and writes, inside `lock!`, whose body may suspend. A waiting task suspends, and the waiters take the lock in the order they asked for it.
See [std-sync.async-mutex.lock](spec/std/sync.md#r-std-sync.async-mutex.lock).

`impl AsyncMutex`

<h3 id="AsyncMutex.new"><code>pub fn new(value: T) -&gt; AsyncMutex[T]</code></h3>

A lock that owns `value`, unlocked.
See [std-sync.async-mutex.new](spec/std/sync.md#r-std-sync.async-mutex.new).

<h3 id="AsyncMutex.lock"><code>pub fn lock![R, $ S](&amp;self, body: fn!(&amp;mut T) -&gt; R $ S) -&gt; R $ S</code></h3>

Suspends until the lock is this task's, then calls `body` with the value and returns its result. `body` may suspend; the lock ends when it returns or is cancelled.
See [std-sync.async-mutex.lock](spec/std/sync.md#r-std-sync.async-mutex.lock).

<h3 id="AsyncMutex.try_lock"><code>pub fn try_lock![R, $ S](&amp;self, body: fn!(&amp;mut T) -&gt; R $ S) -&gt; R? $ S</code></h3>

Calls `body` as `lock!` does when no task holds the lock; else `.None` at once, without calling it.
See [std-sync.async-mutex.try-lock](spec/std/sync.md#r-std-sync.async-mutex.try-lock).

<h3 id="AsyncMutex.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

The value, with no lock: `&mut self` already rules out every other holder.
See [std-sync.async-mutex.get-mut](spec/std/sync.md#r-std-sync.async-mutex.get-mut).

<h3 id="AsyncMutex.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no lock.
See [std-sync.async-mutex.get-mut](spec/std/sync.md#r-std-sync.async-mutex.get-mut).

<a id="OnceLock"></a>
## `OnceLock`

```hd
pub struct OnceLock[T]:
    # private fields omitted
```

A value set at most once, then read in place. `get_or_init` runs its function once, however many threads call it.
See [std-sync.once.new](spec/std/sync.md#r-std-sync.once.new).

`impl OnceLock`

<h3 id="OnceLock.new"><code>pub fn new() -&gt; OnceLock[T]</code></h3>

An empty cell.
See [std-sync.once.new](spec/std/sync.md#r-std-sync.once.new).

<h3 id="OnceLock.get"><code>pub fn get(&amp;self) -&gt; (&amp;T)?</code></h3>

The value, once a `set` or `get_or_init` stored one; it never changes after.
See [std-sync.once.get](spec/std/sync.md#r-std-sync.once.get).

<h3 id="OnceLock.set"><code>pub fn set(&amp;self, value: T) -&gt; Result[void, T]</code></h3>

Stores `value` when the cell is empty, and gives `.Ok`; else `.Err` gives `value` back. Waits while another thread's `get_or_init` runs.
See [std-sync.once.set](spec/std/sync.md#r-std-sync.once.set).

<h3 id="OnceLock.get_or_init"><code>pub fn get_or_init(&amp;self, init: fn() -&gt; T) -&gt; &amp;T</code></h3>

The value, calling `init` first when the cell is empty. One caller runs `init`; the others wait for it.
See [std-sync.once.get-or-init](spec/std/sync.md#r-std-sync.once.get-or-init).

<h3 id="OnceLock.into_inner"><code>pub fn into_inner(self) -&gt; T?</code></h3>

The value, if one was stored.
See [std-sync.once.into-inner](spec/std/sync.md#r-std-sync.once.into-inner).

<a id="LazyLock"></a>
## `LazyLock`

```hd
pub struct LazyLock[T]:
    # private fields omitted
```

A value that `init` makes on the first `get`. One thread only: it keeps a function value, which no thread may take.
See [std-sync.lazy.new](spec/std/sync.md#r-std-sync.lazy.new).

`impl LazyLock`

<h3 id="LazyLock.new"><code>pub fn new(init: fn() -&gt; T) -&gt; LazyLock[T]</code></h3>

A cell whose first `get` calls `init`.
See [std-sync.lazy.new](spec/std/sync.md#r-std-sync.lazy.new).

<h3 id="LazyLock.get"><code>pub fn get(&amp;self) -&gt; &amp;T</code></h3>

The value, made by `init` on the first call.
See [std-sync.lazy.get](spec/std/sync.md#r-std-sync.lazy.get).

<a id="RwLock"></a>
## `RwLock`

```hd
pub struct RwLock[T]:
    # private fields omitted
```

A `T` that many threads read at once, or one thread writes.
See [std-sync.rwlock.new](spec/std/sync.md#r-std-sync.rwlock.new).

`impl RwLock`

<h3 id="RwLock.new"><code>pub fn new(value: T) -&gt; RwLock[T]</code></h3>

A lock that owns `value`, unlocked.
See [std-sync.rwlock.new](spec/std/sync.md#r-std-sync.rwlock.new).

<h3 id="RwLock.read"><code>pub fn read[R](&amp;self, body: fn(&amp;T) -&gt; R) -&gt; R</code></h3>

Waits until no thread writes, then calls `body` with the value and returns its result; other readers run at the same time.
See [std-sync.rwlock.read](spec/std/sync.md#r-std-sync.rwlock.read).

<h3 id="RwLock.write"><code>pub fn write[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R</code></h3>

Waits until no thread reads or writes, then calls `body` with the value and returns its result.
See [std-sync.rwlock.write](spec/std/sync.md#r-std-sync.rwlock.write).

<h3 id="RwLock.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

The value, with no lock: `&mut self` already rules out every other holder.
See [std-sync.rwlock.get-mut](spec/std/sync.md#r-std-sync.rwlock.get-mut).

<h3 id="RwLock.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no lock.
See [std-sync.rwlock.get-mut](spec/std/sync.md#r-std-sync.rwlock.get-mut).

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

<h3 id="AtomicValue.to_atomic_bits"><code>fn to_atomic_bits(self) -&gt; u64</code></h3>

The value's bits, as the low bits of a `u64`.

<h3 id="AtomicValue.from_atomic_bits"><code>fn from_atomic_bits(bits: u64) -&gt; Self</code></h3>

The value whose bits are the low bits of `bits`.

<a id="AtomicInt"></a>
## `AtomicInt`

```hd
pub trait AtomicInt < AtomicValue & Integer
```

An `AtomicValue` that is an integer. Sealed: only std implements it.
See [std-sync.atomic.values](spec/std/sync.md#r-std-sync.atomic.values).

Reference: [std.sync](spec/std/sync.md)
