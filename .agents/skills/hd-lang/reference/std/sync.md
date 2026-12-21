# Module `std.sync`

Share data between threads with [`Arc`], atomics, locks, condition
variables and one-time cells.

## Sharing and changing a value

Spawn threads with `std.thread.scope`. Clone an `Arc` to give each
thread a handle. The value drops when the last handle drops.

| Need | Use |
|---|---|
| One thread at a time inside `lock` | [`Mutex`] inside an `Arc` |
| Many readers or one writer | [`RwLock`] |
| A number or boolean read or changed in one step, such as a counter or flag | [`Atomic`] |
| A value set once | [`OnceLock`] or [`LazyLock`] |

Lock bodies are closures. The lock cannot be held past the end of the
body. For tasks whose lock body can suspend, use [`AsyncMutex`].

## Coordinating threads

- Use [`Condvar`] to wait for another thread to change a mutex's value.
- Use [`Barrier`] to bring threads together at the same point.

## Examples

```hd
use std.sync.{Arc, Mutex}
use std.thread.{Scope, scope}

counter := Arc::new(Mutex::new(0))
scope(fn(s: &mut Scope) -> void:
    for _ in 0..4:
        shared := counter.clone()
        s.spawn(fn() -> void:
            shared.get().lock(fn(n: &mut i32) -> void: *n += 1)
        )
)
assert_equal(counter.get().lock(fn(n: &mut i32) -> i32: *n), 4)
```

<a id="Arc"></a>
## `Arc`

```hd
pub struct Arc[T]:
    # private fields omitted
```

An owner of a `T` that several threads may hold at once.

A clone shares the value and adds to the count; the last drop drops the
value. Reading is shared, so to change the value put a [`Mutex`] or [`Atomic`]
inside. `T` must be both [`Send`] and [`Sync`]. Cloning costs one atomic add.

### Examples

```hd
use std.sync.Arc

a := Arc::new(5)
b := a.clone()
assert(Arc::ptr_eq(&a, &b))
assert_equal(Arc::strong_count(&a), 2)
assert_equal(*a.get(), 5)
assert_equal(*b.get(), 5)
```

`impl[T] Arc[T]`

<h3 id="Arc.new"><code>pub fn new(value: T) -&gt; Arc[T]</code></h3>

Returns an `Arc` that owns `value`, with a strong count of one.


<h3 id="Arc.get"><code>pub fn get(&amp;self) -&gt; &amp;T</code></h3>

Returns the value, lent for as long as this [`Arc`] is.


<h3 id="Arc.strong_count"><code>pub fn strong_count(this: &amp;Arc[T]) -&gt; usize</code></h3>

Returns how many [`Arc`]s own the value.

Another thread may change it at any moment, so use it for diagnostics, not
decisions.


<h3 id="Arc.weak_count"><code>pub fn weak_count(this: &amp;Arc[T]) -&gt; usize</code></h3>

Returns how many [`Weak`]s refer to the value.

Another thread may change it at any moment.


<h3 id="Arc.ptr_eq"><code>pub fn ptr_eq(a: &amp;Arc[T], b: &amp;Arc[T]) -&gt; bool</code></h3>

Tells whether `a` and `b` own the same value, by identity rather than by equality.


<h3 id="Arc.downgrade"><code>pub fn downgrade(this: &amp;Arc[T]) -&gt; Weak[T]</code></h3>

Returns a `Weak` to the value.


<h3 id="Arc.get_mut"><code>pub fn get_mut(this: &amp;mut Arc[T]) -&gt; (&amp;mut T)?</code></h3>

Returns the value for changing when no other [`Arc`] or [`Weak`] holds it, else `.None`.


<h3 id="Arc.try_unwrap"><code>pub fn try_unwrap(this: Arc[T]) -&gt; Result[T, Arc[T]]</code></h3>

Returns the value when this is the only [`Arc`] that owns it; otherwise `.Err` gives the `Arc` back.


<a id="Weak"></a>
## `Weak`

```hd
pub struct Weak[T]:
    # private fields omitted
```

A reference to an [`Arc`]'s value that does not keep it alive.

Use it to break cycles, or to hold a cache entry that may go away. [`Weak.upgrade`]
returns an `Arc` while the value lives.

### Examples

```hd
use std.sync.Arc

a := Arc::new(5)
weak := Arc::downgrade(&a)
assert_equal(*weak.upgrade().unwrap().get(), 5)
assert_equal(Arc::try_unwrap(a).ok().unwrap(), 5)
assert(weak.upgrade().is_none())
```

`impl[T] Weak[T]`

<h3 id="Weak.upgrade"><code>pub fn upgrade(&amp;self) -&gt; Arc[T]?</code></h3>

Returns a new [`Arc`] while an `Arc` still owns the value, and `.None` after it was dropped.


<a id="Atomic"></a>
## `Atomic`

```hd
pub struct Atomic[T < AtomicValue]:
    # private fields omitted
```

A number or bool that threads read and change in one step each.

Use it for counters, flags and sequence numbers; it needs no lock. For
anything larger, use a [`Mutex`]. Pass `.SeqCst` for every ordering unless you
need the weaker ones.

### Examples

```hd
use std.sync.Atomic

hits := Atomic::new(0u32)
hits.fetch_add(5, .SeqCst)
assert_equal(hits.load(.SeqCst), 5)
assert_equal(hits.compare_exchange(5, 9, .SeqCst, .SeqCst), .Ok(5))
assert_equal(hits.load(.SeqCst), 9)
```

`impl[T < AtomicValue] Atomic[T]`

<h3 id="Atomic.new"><code>pub fn new(value: T) -&gt; Atomic[T]</code></h3>

An atomic that holds `value`.

<h3 id="Atomic.load"><code>pub fn load(&amp;self, order: LoadOrdering) -&gt; T</code></h3>

Returns the value now.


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

Writes `new` when the value is `current`, as one step.

Returns `.Ok` of the value before, or `.Err` of the value found. It is
the building block for lock-free updates.

#### Examples

```hd
use std.sync.Atomic

flag := Atomic::new(0u32)
assert_equal(flag.compare_exchange(0, 1, .SeqCst, .SeqCst), .Ok(0))
assert_equal(flag.compare_exchange(0, 2, .SeqCst, .SeqCst), .Err(1))
```

<h3 id="Atomic.fetch_and"><code>pub fn fetch_and(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `&` with `value` (logical for `bool`); returns the value before.


<h3 id="Atomic.fetch_or"><code>pub fn fetch_or(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `|` with `value` (logical for `bool`); returns the value before.


<h3 id="Atomic.fetch_xor"><code>pub fn fetch_xor(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Bitwise `^` with `value` (logical for `bool`); returns the value before.


<h3 id="Atomic.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

Returns the value with no lock.


`impl[T < AtomicInt] Atomic[T]`

<h3 id="Atomic.fetch_add"><code>pub fn fetch_add(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Adds `value`, wrapping on overflow; returns the value before.


<h3 id="Atomic.fetch_sub"><code>pub fn fetch_sub(&amp;self, value: T, order: UpdateOrdering) -&gt; T</code></h3>

Subtracts `value`, wrapping on overflow; returns the value before.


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

A `T` that one thread at a time reads and writes, inside `lock`.

The lock is held only while the body runs, so it cannot be held across a
suspension or leaked. Share a mutex between threads by putting it in an
[`Arc`]. `T` holds no counted buffer: integers, `bool`, `char`, and structs
and enums of them. Use an [`AsyncMutex`] for a value whose body must suspend.

### Examples

```hd
use std.sync.Mutex

total := Mutex::new(10)
total.lock(fn(n: &mut i32) -> void: *n += 5)
assert_equal(total.lock(fn(n: &mut i32) -> i32: *n), 15)
assert_equal(total.into_inner(), 15)
```

`impl[T < Send & Sync] Mutex[T]`

<h3 id="Mutex.new"><code>pub fn new(value: T) -&gt; Mutex[T]</code></h3>

A mutex that owns `value`, unlocked.

<h3 id="Mutex.lock"><code>pub fn lock[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R</code></h3>

Waits until no thread holds the lock, calls `body` with the value, and returns its result.

The lock ends when `body` returns.


<h3 id="Mutex.try_lock"><code>pub fn try_lock[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R?</code></h3>

Calls `body` as [`Mutex.lock`] does when no thread holds the lock; otherwise
returns `.None` at once without calling it.

#### Examples

```hd
use std.sync.Mutex

m := Mutex::new(1)
assert_equal(m.try_lock(fn(n: &mut i32) -> i32: *n), .Some(1))
```

<h3 id="Mutex.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

Returns the value with no lock, since `&mut self` rules out every other holder.


<h3 id="Mutex.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

Returns the value with no lock.


<a id="Condvar"></a>
## `Condvar`

```hd
pub struct Condvar:
    # private fields omitted
```

A condition that threads wait for, together with a [`Mutex`], until another
thread notifies it.

A waiter names the condition it needs to be false; a notifier changes the
value under the lock and calls [`Condvar.notify_one`] or [`Condvar.notify_all`].

### Examples

```hd
use std.sync.{Arc, Condvar, Mutex}
use std.thread.{Scope, scope}

ready := Arc::new(Mutex::new(false))
signal := Arc::new(Condvar::new())
scope(fn(s: &mut Scope) -> void:
    flag := ready.clone()
    bell := signal.clone()
    s.spawn(fn() -> void:
        flag.get().lock(fn(r: &mut bool) -> void: *r = true)
        bell.get().notify_all()
    )
    signal.get().wait_while(ready.get(), fn(r: &mut bool) -> bool: !*r, fn(r: &mut bool) -> void: pass)
)
assert(ready.get().lock(fn(r: &mut bool) -> bool: *r))
```

`impl Condvar`

<h3 id="Condvar.new"><code>pub fn new() -&gt; Condvar</code></h3>

A condition variable with no waiter.

<h3 id="Condvar.wait_while"><code>pub fn wait_while[T &lt; Send &amp; Sync, R](
    &amp;self,
    mutex: &amp;Mutex[T],
    condition: fn(&amp;mut T) -&gt; bool,
    body: fn(&amp;mut T) -&gt; R,
) -&gt; R</code></h3>

Locks `mutex`, waits while `condition` is true for its value, then calls `body` with the value and returns its result.

The condition is checked again after every wake, so spurious wakes are safe.

#### Panics

Panics in a program with no other thread, where the wait would never end.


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

### Examples

```hd
use std.sync.{Arc, Barrier}
use std.thread.{Scope, scope}

gate := Arc::new(Barrier::new(2))
scope(fn(s: &mut Scope) -> void:
    other := gate.clone()
    s.spawn(fn() -> void:
        other.get().wait()
    )
    gate.get().wait()
)
```

`impl Barrier`

<h3 id="Barrier.new"><code>pub fn new(count: usize) -&gt; Barrier</code></h3>

A barrier for `count` threads.

<h3 id="Barrier.wait"><code>pub fn wait(&amp;self) -&gt; BarrierWaitResult</code></h3>

Waits until `count` threads have called `wait` in this round, then returns in each.

Exactly one thread per round gets a result whose [`BarrierWaitResult.is_leader`] is true.


<a id="BarrierWaitResult"></a>
## `BarrierWaitResult`

```hd
pub struct BarrierWaitResult:
    # private fields omitted
```

What [`Barrier.wait`] returns: whether this thread was the last to arrive.


`impl BarrierWaitResult`

<h3 id="BarrierWaitResult.is_leader"><code>pub fn is_leader(&amp;self) -&gt; bool</code></h3>

Tells whether this was the thread that arrived last, one thread per round.


<a id="AsyncMutex"></a>
## `AsyncMutex`

```hd
pub struct AsyncMutex[T]:
    # private fields omitted
```

A `T` that one task at a time reads and writes, inside [`AsyncMutex.lock`], whose body
may suspend.

A waiting task suspends instead of blocking its thread, and waiters take the
lock in the order they asked. Use it when the body awaits something, such as
a request; use [`Mutex`] otherwise.

### Examples

```hd
use std.sync.AsyncMutex

fn bump!() -> i32:
    counter := AsyncMutex::new(0)
    counter.lock!(fn!(n: &mut i32) -> void: *n += 1)
    counter.lock!(fn!(n: &mut i32) -> i32: *n)

assert_equal(bump!(), 1)
```

`impl[T] AsyncMutex[T]`

<h3 id="AsyncMutex.new"><code>pub fn new(value: T) -&gt; AsyncMutex[T]</code></h3>

A lock that owns `value`, unlocked.

<h3 id="AsyncMutex.lock"><code>pub fn lock![R, $ S](&amp;self, body: fn!(&amp;mut T) -&gt; R $ S) -&gt; R $ S</code></h3>

Suspends until the lock is this task's, then calls `body` with the value and returns its result.

`body` may suspend; the lock ends when it returns or the task is cancelled.


<h3 id="AsyncMutex.try_lock"><code>pub fn try_lock![R, $ S](&amp;self, body: fn!(&amp;mut T) -&gt; R $ S) -&gt; R? $ S</code></h3>

Calls `body` as [`AsyncMutex.lock`] does when no task holds the lock; otherwise returns `.None` at once.


<h3 id="AsyncMutex.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

Returns the value with no lock, since `&mut self` rules out every other holder.


<h3 id="AsyncMutex.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

Returns the value with no lock.


<a id="OnceLock"></a>
## `OnceLock`

```hd
pub struct OnceLock[T]:
    # private fields omitted
```

A value set at most once, then read in place.

[`OnceLock.get_or_init`] runs its function once, however many threads call it, and the
others wait for the result.

### Examples

```hd
use std.sync.OnceLock

cell := OnceLock::new()
assert(cell.get().is_none())
assert(cell.set(3).is_ok())
assert(cell.set(4).is_err())
assert_equal(*cell.get().unwrap(), 3)
```

`impl[T] OnceLock[T]`

<h3 id="OnceLock.new"><code>pub fn new() -&gt; OnceLock[T]</code></h3>

Returns an empty cell.


<h3 id="OnceLock.get"><code>pub fn get(&amp;self) -&gt; (&amp;T)?</code></h3>

Returns the value once [`OnceLock.set`] or [`OnceLock.get_or_init`] stored one; it never changes after.


<h3 id="OnceLock.set"><code>pub fn set(&amp;self, value: T) -&gt; Result[void, T]</code></h3>

Stores `value` when the cell is empty, and returns `.Ok`; otherwise `.Err` returns `value`.

It waits while another thread's [`OnceLock.get_or_init`] runs.


<h3 id="OnceLock.get_or_init"><code>pub fn get_or_init(&amp;self, init: fn() -&gt; T) -&gt; &amp;T</code></h3>

Returns the value, calling `init` first when the cell is empty.

One caller runs `init`; the others wait for it.

#### Examples

```hd
use std.sync.OnceLock

cell := OnceLock::new()
assert_equal(*cell.get_or_init(fn() -> i32: 7), 7)
assert_equal(*cell.get_or_init(fn() -> i32: 99), 7)
```

<h3 id="OnceLock.into_inner"><code>pub fn into_inner(self) -&gt; T?</code></h3>

Returns the value, if one was stored.


<a id="LazyLock"></a>
## `LazyLock`

```hd
pub struct LazyLock[T]:
    # private fields omitted
```

A value that `init` makes on the first `get`.

It is for one thread only, since it keeps a function value that no thread
may take. Use [`OnceLock`] to share across threads.

### Examples

```hd
use std.sync.LazyLock

lazy := LazyLock::new(fn() -> i32: 42)
assert_equal(*lazy.get(), 42)
```

`impl[T] LazyLock[T]`

<h3 id="LazyLock.new"><code>pub fn new(init: fn() -&gt; T) -&gt; LazyLock[T]</code></h3>

A cell whose first [`LazyLock.get`] calls `init`.

<h3 id="LazyLock.get"><code>pub fn get(&amp;self) -&gt; &amp;T</code></h3>

Returns the value, lent for as long as this [`Arc`] is.


<a id="RwLock"></a>
## `RwLock`

```hd
pub struct RwLock[T]:
    # private fields omitted
```

A `T` that many threads read at once, or one thread writes.

Use it over [`Mutex`] when reads are common and writes rare. Readers run in
the same time; a writer waits for all readers.

### Examples

```hd
use std.sync.RwLock

lock := RwLock::new(10)
lock.write(fn(v: &mut i32) -> void: *v += 1)
assert_equal(lock.read(fn(v: &i32) -> i32: *v), 11)
```

`impl[T] RwLock[T]`

<h3 id="RwLock.new"><code>pub fn new(value: T) -&gt; RwLock[T]</code></h3>

A lock that owns `value`, unlocked.

<h3 id="RwLock.read"><code>pub fn read[R](&amp;self, body: fn(&amp;T) -&gt; R) -&gt; R</code></h3>

Waits until no thread writes, then calls `body` with the value and returns its result.

Other readers run at the same time.


<h3 id="RwLock.write"><code>pub fn write[R](&amp;self, body: fn(&amp;mut T) -&gt; R) -&gt; R</code></h3>

Waits until no thread reads or writes, then calls `body` with the value and returns its result.


<h3 id="RwLock.get_mut"><code>pub fn get_mut(&amp;mut self) -&gt; &amp;mut T</code></h3>

Returns the value with no lock, since `&mut self` rules out every other holder.


<h3 id="RwLock.into_inner"><code>pub fn into_inner(self) -&gt; T</code></h3>

Returns the value with no lock.


<a id="LoadOrdering"></a>
## `LoadOrdering`

```hd
pub enum LoadOrdering:
    Relaxed
    Acquire
    SeqCst
```

How an atomic load is ordered against other memory operations: `Relaxed`, `Acquire` or `SeqCst`.

Use `SeqCst` unless you know the weaker orders suffice. The meaning is that of
Rust's `Ordering` for a load.


<a id="StoreOrdering"></a>
## `StoreOrdering`

```hd
pub enum StoreOrdering:
    Relaxed
    Release
    SeqCst
```

How an atomic store is ordered: `Relaxed`, `Release` or `SeqCst`.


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

How an atomic read-modify-write is ordered: `Relaxed`, `Release`, `Acquire`, `AcqRel` or `SeqCst`.


<a id="AtomicValue"></a>
## `AtomicValue`

```hd
pub trait AtomicValue < Copy:
    fn to_atomic_bits(self) -> u64
    fn from_atomic_bits(bits: u64) -> Self
```

A type an [`Atomic`] can hold: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`.

It is sealed; only std implements it.


<h3 id="AtomicValue.to_atomic_bits"><code>fn to_atomic_bits(self) -&gt; u64</code></h3>

The value's bits, as the low bits of a `u64`.

<h3 id="AtomicValue.from_atomic_bits"><code>fn from_atomic_bits(bits: u64) -&gt; Self</code></h3>

The value whose bits are the low bits of `bits`.

<a id="AtomicInt"></a>
## `AtomicInt`

```hd
pub trait AtomicInt < AtomicValue & Integer
```

An [`AtomicValue`] that is an integer. Sealed: only std implements it.

Reference: [std.sync](https://herringtondarkholme.github.io/hd-lang/std/sync.html)
