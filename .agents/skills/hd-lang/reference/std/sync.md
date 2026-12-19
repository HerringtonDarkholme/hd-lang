# Module `std.sync`

Shared ownership and shared state across threads.

<a id="Arc"></a>
## `Arc`

```hd
pub struct Arc[T]:
    # private fields omitted
```

An owner of a `T` that several threads may hold at once. A clone shares the value and adds to its count; the drop of the last one drops the value.

`impl Arc`

<h3 id="Arc.new"><code>pub fn new(value: T) -&gt; Arc[T]</code></h3>

A new `Arc` that owns `value`, with a strong count of one.

<h3 id="Arc.get"><code>pub fn get(&amp;self) -&gt; &amp;T</code></h3>

The value, lent for as long as this `Arc` is.

<h3 id="Arc.strong_count"><code>pub fn strong_count(this: &amp;Arc[T]) -&gt; usize</code></h3>

How many `Arc`s own the value; another thread may change it at any time.

<h3 id="Arc.weak_count"><code>pub fn weak_count(this: &amp;Arc[T]) -&gt; usize</code></h3>

How many `Weak`s refer to the value; another thread may change it at any time.

<h3 id="Arc.ptr_eq"><code>pub fn ptr_eq(a: &amp;Arc[T], b: &amp;Arc[T]) -&gt; bool</code></h3>

Whether `a` and `b` own the same value.

<h3 id="Arc.downgrade"><code>pub fn downgrade(this: &amp;Arc[T]) -&gt; Weak[T]</code></h3>

A `Weak` to the value.

<h3 id="Arc.get_mut"><code>pub fn get_mut(this: &amp;mut Arc[T]) -&gt; (&amp;mut T)?</code></h3>

The value to change, when no other `Arc` or `Weak` holds it.

<h3 id="Arc.try_unwrap"><code>pub fn try_unwrap(this: Arc[T]) -&gt; Result[T, Arc[T]]</code></h3>

The value, when this is the only `Arc` that owns it; else `.Err` gives the `Arc` back.

<a id="Weak"></a>
## `Weak`

```hd
pub struct Weak[T]:
    # private fields omitted
```

A reference to an `Arc`'s value that does not keep it alive.

`impl Weak`

<h3 id="Weak.upgrade"><code>pub fn upgrade(&amp;self) -&gt; Arc[T]?</code></h3>

A new `Arc` to the value while an `Arc` still owns it, and `.None` after the value was dropped.

<a id="Atomic"></a>
## `Atomic`

```hd
pub struct Atomic[T < AtomicValue]:
    # private fields omitted
```

A `T` that threads read and change in one step each.

`impl Atomic`

<h3 id="Atomic.new"><code>pub fn new(value: T) -&gt; Atomic[T]</code></h3>

An atomic that holds `value`.

<h3 id="Atomic.load"><code>pub fn load(&amp;self, order: LoadOrdering) -&gt; T</code></h3>

The value now.

<h3 id="Atomic.store"><code>pub fn store(&amp;self, value: T, order: StoreOrdering) -&gt; void</code></h3>

Writes `value`.

<h3 id="Atomic.swap"><code>pub fn swap(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Writes `value` and returns the value before.

<h3 id="Atomic.compare_exchange"><code>pub fn compare_exchange(
    &amp;self,
    current: T,
    new: T,
    success: UpdateOrdering,
    failure: LoadOrdering,
) -&gt; Result[T, T]</code></h3>

Writes `new` when the value is `current`, as one step: `.Ok` of the value before, or `.Err` of the value found.

<h3 id="Atomic.fetch_and"><code>pub fn fetch_and(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `&` with `value` (logical for `bool`); returns the value before.

<h3 id="Atomic.fetch_or"><code>pub fn fetch_or(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `|` with `value` (logical for `bool`); returns the value before.

<h3 id="Atomic.fetch_xor"><code>pub fn fetch_xor(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `^` with `value` (logical for `bool`); returns the value before.

<h3 id="Atomic.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no other holder left.

<h3 id="Atomic.fetch_add"><code>pub fn fetch_add(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Adds `value`, wrapping as `wrapping_add` does; returns the value before.

<h3 id="Atomic.fetch_sub"><code>pub fn fetch_sub(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Subtracts `value`, wrapping as `wrapping_sub` does; returns the value before.

<h3 id="Atomic.fetch_max"><code>pub fn fetch_max(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Stores the larger of the value and `value`; returns the value before.

<h3 id="Atomic.fetch_min"><code>pub fn fetch_min(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Stores the smaller of the value and `value`; returns the value before.

<a id="Mutex"></a>
## `Mutex`

```hd
pub struct Mutex[T < Send & Sync]:
    # private fields omitted
```

A `T` that one thread at a time reads and writes, inside `lock`. `T` holds no counted buffer: integers, `bool`, `char`, and structs and enums of them, `List` and `Map` among them.

`impl Mutex`

<h3 id="Mutex.new"><code>pub fn new(value: T) -&gt; Mutex[T]</code></h3>

A mutex that owns `value`, unlocked.

<h3 id="Mutex.lock"><code>pub fn lock[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R</code></h3>

Waits until no thread holds the lock, then calls `body` with the value and returns its result. The lock ends when `body` returns.

<h3 id="Mutex.try_lock"><code>pub fn try_lock[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R?</code></h3>

Calls `body` as `lock` does when no thread holds the lock; else `.None` at once, without calling it.

<h3 id="Mutex.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

The value, with no lock: `&mut self` already rules out every other holder.

<h3 id="Mutex.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no lock.

<a id="Condvar"></a>
## `Condvar`

```hd
pub struct Condvar:
    # private fields omitted
```

A condition that threads wait for with a `Mutex`, until another thread notifies it.

`impl Condvar`

<h3 id="Condvar.new"><code>pub fn new() -&gt; Condvar</code></h3>

A condition variable with no waiter.

<h3 id="Condvar.wait_while"><code>pub fn wait_while[T &lt; Send &amp; Sync, R](
    &amp;self,
    mutex: &amp;Mutex[T],
    condition: fn(&amp;mut T) -&gt; bool,
    body: fn(&amp;mut T) -&gt; R,
) -&gt; R</code></h3>

Locks `mutex`, waits while `condition` holds for its value, then calls `body` with the value and returns its result.

<h3 id="Condvar.notify_one"><code>pub fn notify_one(&amp;self) -&gt; void</code></h3>

Wakes one thread that waits on this condition variable, if any.

<h3 id="Condvar.notify_all"><code>pub fn notify_all(&amp;self) -&gt; void</code></h3>

Wakes every thread that waits on this condition variable.

<a id="Barrier"></a>
## `Barrier`

```hd
pub struct Barrier:
    # private fields omitted
```

A point that `count` threads reach before any of them goes on.

`impl Barrier`

<h3 id="Barrier.new"><code>pub fn new(count: usize) -&gt; Barrier</code></h3>

A barrier for `count` threads.

<h3 id="Barrier.wait"><code>pub fn wait(&amp;self) -&gt; BarrierWaitResult</code></h3>

Waits until `count` threads have called `wait` in this generation, then returns in each.

<a id="BarrierWaitResult"></a>
## `BarrierWaitResult`

```hd
pub struct BarrierWaitResult:
    # private fields omitted
```

What `Barrier.wait` tells a thread: whether it was the last to arrive.

`impl BarrierWaitResult`

<h3 id="BarrierWaitResult.is_leader"><code>pub fn is_leader(&amp;self) -&gt; bool</code></h3>

True for the one thread of each generation that arrived last.

<a id="AsyncMutex"></a>
## `AsyncMutex`

```hd
pub struct AsyncMutex[T]:
    # private fields omitted
```

A `T` that one task at a time reads and writes, inside `lock!`, whose body may suspend. A waiting task suspends, and the waiters take the lock in the order they asked for it.

`impl AsyncMutex`

<h3 id="AsyncMutex.new"><code>pub fn new(value: T) -&gt; AsyncMutex[T]</code></h3>

A lock that owns `value`, unlocked.

<h3 id="AsyncMutex.lock"><code>pub fn lock![R, $ S](&amp;self, body: fn!(&amp;mut T) -&gt; R $ S) -&gt; R $ S</code></h3>

Suspends until the lock is this task's, then calls `body` with the value and returns its result. `body` may suspend; the lock ends when it returns or is cancelled.

<h3 id="AsyncMutex.try_lock"><code>pub fn try_lock![R, $ S](&amp;self, body: fn!(&amp;mut T) -&gt; R $ S) -&gt; R? $ S</code></h3>

Calls `body` as `lock!` does when no task holds the lock; else `.None` at once, without calling it.

<h3 id="AsyncMutex.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

The value, with no lock: `&mut self` already rules out every other holder.

<h3 id="AsyncMutex.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no lock.

<a id="OnceLock"></a>
## `OnceLock`

```hd
pub struct OnceLock[T]:
    # private fields omitted
```

A value set at most once, then read in place. `get_or_init` runs its function once, however many threads call it.

`impl OnceLock`

<h3 id="OnceLock.new"><code>pub fn new() -&gt; OnceLock[T]</code></h3>

An empty cell.

<h3 id="OnceLock.get"><code>pub fn get(&amp;self) -&gt; (&amp;T)?</code></h3>

The value, once a `set` or `get_or_init` stored one; it never changes after.

<h3 id="OnceLock.set"><code>pub fn set(&amp;self, value: T) -&gt; Result[void, T]</code></h3>

Stores `value` when the cell is empty, and gives `.Ok`; else `.Err` gives `value` back. Waits while another thread's `get_or_init` runs.

<h3 id="OnceLock.get_or_init"><code>pub fn get_or_init(&amp;self, init: fn() -&gt; T) -&gt; &amp;T</code></h3>

The value, calling `init` first when the cell is empty. One caller runs `init`; the others wait for it.

<h3 id="OnceLock.into_inner"><code>pub fn into_inner(self) -&gt; T?</code></h3>

The value, if one was stored.

<a id="LazyLock"></a>
## `LazyLock`

```hd
pub struct LazyLock[T]:
    # private fields omitted
```

A value that `init` makes on the first `get`. One thread only: it keeps a function value, which no thread may take.

`impl LazyLock`

<h3 id="LazyLock.new"><code>pub fn new(init: fn() -&gt; T) -&gt; LazyLock[T]</code></h3>

A cell whose first `get` calls `init`.

<h3 id="LazyLock.get"><code>pub fn get(&amp;self) -&gt; &amp;T</code></h3>

The value, made by `init` on the first call.

<a id="RwLock"></a>
## `RwLock`

```hd
pub struct RwLock[T]:
    # private fields omitted
```

A `T` that many threads read at once, or one thread writes.

`impl RwLock`

<h3 id="RwLock.new"><code>pub fn new(value: T) -&gt; RwLock[T]</code></h3>

A lock that owns `value`, unlocked.

<h3 id="RwLock.read"><code>pub fn read[R](&amp;self, body: fn(&amp;T) -&gt; R) -&gt; R</code></h3>

Waits until no thread writes, then calls `body` with the value and returns its result; other readers run at the same time.

<h3 id="RwLock.write"><code>pub fn write[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R</code></h3>

Waits until no thread reads or writes, then calls `body` with the value and returns its result.

<h3 id="RwLock.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

The value, with no lock: `&mut self` already rules out every other holder.

<h3 id="RwLock.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

The value, with no lock.

<a id="LoadOrdering"></a>
## `LoadOrdering`

```hd
pub enum LoadOrdering:
    Relaxed
    Acquire
    SeqCst
```

The ordering of an atomic load: `Relaxed`, `Acquire` or `SeqCst`, as Rust's `Ordering` for a load.

<a id="StoreOrdering"></a>
## `StoreOrdering`

```hd
pub enum StoreOrdering:
    Relaxed
    Release
    SeqCst
```

The ordering of an atomic store: `Relaxed`, `Release` or `SeqCst`, as Rust's `Ordering` for a store.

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

<a id="AtomicValue"></a>
## `AtomicValue`

```hd
pub trait AtomicValue < Copy:
    fn to_atomic_bits(self) -> u64
    fn from_atomic_bits(bits: u64) -> Self
```

A type an `Atomic` holds: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`. Sealed: only std implements it.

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

Reference: [std.sync](https://herringtondarkholme.github.io/hd-lang/std/sync.html)
