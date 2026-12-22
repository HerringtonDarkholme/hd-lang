# Module `std.sync`

Share data between threads with `std.sync.Arc`, atomics, locks, condition
variables and one-time cells.

## Sharing and changing a value

Spawn threads with `std.thread.scope`. Clone an `Arc` to give each
thread a handle. The value drops when the last handle drops.

| Need | Use |
|---|---|
| One thread at a time inside `lock` | `std.sync.Mutex` inside an `Arc` |
| Many readers or one writer | `std.sync.RwLock` |
| A number or boolean read or changed in one step, such as a counter or flag | `std.sync.Atomic` |
| A value set once | `std.sync.OnceLock` or `std.sync.LazyLock` |

Lock bodies are closures. The lock cannot be held past the end of the
body. For tasks whose lock body can suspend, use `std.sync.AsyncMutex`.

## Coordinating threads

- Use `std.sync.Condvar` to wait for another thread to change a mutex's value.
- Use `std.sync.Barrier` to bring threads together at the same point.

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

## `Arc`

```hd
pub struct Arc[T]:
    # private fields omitted
```

An owner of a `T` that several threads may hold at once.

A clone shares the value and adds to the count; the last drop drops the
value. Reading is shared, so to change the value put a `std.sync.Mutex` or `std.sync.Atomic`
inside. `T` must be both `std.meta.Send` and `std.meta.Sync`. Cloning costs one atomic add.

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

### `Arc.new`

```hd
pub fn new(value: T) -> Arc[T]
```

Returns an `Arc` that owns `value`, with a strong count of one.


### `Arc.get`

```hd
pub fn get(&self) -> &T
```

Returns the value, lent for as long as this `std.sync.Arc` is.


### `Arc.strong_count`

```hd
pub fn strong_count(this: &Arc[T]) -> usize
```

Returns how many `std.sync.Arc`s own the value.

Another thread may change it at any moment, so use it for diagnostics, not
decisions.


### `Arc.weak_count`

```hd
pub fn weak_count(this: &Arc[T]) -> usize
```

Returns how many `std.sync.Weak`s refer to the value.

Another thread may change it at any moment.


### `Arc.ptr_eq`

```hd
pub fn ptr_eq(a: &Arc[T], b: &Arc[T]) -> bool
```

Tells whether `a` and `b` own the same value, by identity rather than by equality.


### `Arc.downgrade`

```hd
pub fn downgrade(this: &Arc[T]) -> Weak[T]
```

Returns a `Weak` to the value.


### `Arc.get_mut`

```hd
pub fn get_mut(this: &mut Arc[T]) -> (&mut T)?
```

Returns the value for changing when no other `std.sync.Arc` or `std.sync.Weak` holds it, else `.None`.


### `Arc.try_unwrap`

```hd
pub fn try_unwrap(this: Arc[T]) -> Result[T, Arc[T]]
```

Returns the value when this is the only `std.sync.Arc` that owns it; otherwise `.Err` gives the `Arc` back.


- `impl Send for Arc[T]`
- `impl Sync for Arc[T]`
- `impl Clone for Arc[T]`
- `impl Drop for Arc[T]`

## `Weak`

```hd
pub struct Weak[T]:
    # private fields omitted
```

A reference to an `std.sync.Arc`'s value that does not keep it alive.

Use it to break cycles, or to hold a cache entry that may go away. `std.sync.Weak.upgrade`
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

### `Weak.upgrade`

```hd
pub fn upgrade(&self) -> Arc[T]?
```

Returns a new `std.sync.Arc` while an `Arc` still owns the value, and `.None` after it was dropped.


- `impl Send for Weak[T]`
- `impl Sync for Weak[T]`
- `impl Clone for Weak[T]`
- `impl Drop for Weak[T]`

## `Atomic`

```hd
pub struct Atomic[T < AtomicValue]:
    # private fields omitted
```

A number or bool that threads read and change in one step each.

Use it for counters, flags and sequence numbers; it needs no lock. For
anything larger, use a `std.sync.Mutex`. Pass `.SeqCst` for every ordering unless you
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

### `Atomic.new`

```hd
pub fn new(value: T) -> Atomic[T]
```

An atomic that holds `value`.

### `Atomic.load`

```hd
pub fn load(&self, order: LoadOrdering) -> T
```

Returns the value now.


### `Atomic.store`

```hd
pub fn store(&self, value: T, order: StoreOrdering) -> void
```

Writes `value`.


### `Atomic.swap`

```hd
pub fn swap(&self, value: T, order: UpdateOrdering) -> T
```

Writes `value` and returns the value before.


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

### `Atomic.fetch_and`

```hd
pub fn fetch_and(&self, value: T, order: UpdateOrdering) -> T
```

Bitwise `&` with `value` (logical for `bool`); returns the value before.


### `Atomic.fetch_or`

```hd
pub fn fetch_or(&self, value: T, order: UpdateOrdering) -> T
```

Bitwise `|` with `value` (logical for `bool`); returns the value before.


### `Atomic.fetch_xor`

```hd
pub fn fetch_xor(&self, value: T, order: UpdateOrdering) -> T
```

Bitwise `^` with `value` (logical for `bool`); returns the value before.


### `Atomic.into_inner`

```hd
pub fn into_inner(self) -> T
```

Returns the value with no lock.


`impl[T < AtomicInt] Atomic[T]`

### `Atomic.fetch_add`

```hd
pub fn fetch_add(&self, value: T, order: UpdateOrdering) -> T
```

Adds `value`, wrapping on overflow; returns the value before.


### `Atomic.fetch_sub`

```hd
pub fn fetch_sub(&self, value: T, order: UpdateOrdering) -> T
```

Subtracts `value`, wrapping on overflow; returns the value before.


### `Atomic.fetch_max`

```hd
pub fn fetch_max(&self, value: T, order: UpdateOrdering) -> T
```

Stores the larger of the value and `value`; returns the value before.


### `Atomic.fetch_min`

```hd
pub fn fetch_min(&self, value: T, order: UpdateOrdering) -> T
```

Stores the smaller of the value and `value`; returns the value before.


- `impl Send for Atomic[T]`
- `impl Sync for Atomic[T]`

## `Mutex`

```hd
pub struct Mutex[T < Send & Sync]:
    # private fields omitted
```

A `T` that one thread at a time reads and writes, inside `lock`.

The lock is held only while the body runs, so it cannot be held across a
suspension or leaked. Share a mutex between threads by putting it in an
`std.sync.Arc`. `T` holds no counted buffer: integers, `bool`, `char`, and structs
and enums of them. Use an `std.sync.AsyncMutex` for a value whose body must suspend.

### Examples

```hd
use std.sync.Mutex

total := Mutex::new(10)
total.lock(fn(n: &mut i32) -> void: *n += 5)
assert_equal(total.lock(fn(n: &mut i32) -> i32: *n), 15)
assert_equal(total.into_inner(), 15)
```

### `Mutex.new`

```hd
pub fn new(value: T) -> Mutex[T]
```

A mutex that owns `value`, unlocked.

### `Mutex.lock`

```hd
pub fn lock[R](&self, body: fn(&mut T) -> R) -> R
```

Waits until no thread holds the lock, calls `body` with the value, and returns its result.

The lock ends when `body` returns.


### `Mutex.try_lock`

```hd
pub fn try_lock[R](&self, body: fn(&mut T) -> R) -> R?
```

Calls `body` as `std.sync.Mutex.lock` does when no thread holds the lock; otherwise
returns `.None` at once without calling it.

#### Examples

```hd
use std.sync.Mutex

m := Mutex::new(1)
assert_equal(m.try_lock(fn(n: &mut i32) -> i32: *n), .Some(1))
```

### `Mutex.get_mut`

```hd
pub fn get_mut(&mut self) -> &mut T
```

Returns the value with no lock, since `&mut self` rules out every other holder.


### `Mutex.into_inner`

```hd
pub fn into_inner(self) -> T
```

Returns the value with no lock.


- `impl Send for Mutex[T]`
- `impl Sync for Mutex[T]`

## `Condvar`

```hd
pub struct Condvar:
    # private fields omitted
```

A condition that threads wait for, together with a `std.sync.Mutex`, until another
thread notifies it.

A waiter names the condition it needs to be false; a notifier changes the
value under the lock and calls `std.sync.Condvar.notify_one` or `std.sync.Condvar.notify_all`.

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

### `Condvar.new`

```hd
pub fn new() -> Condvar
```

A condition variable with no waiter.

### `Condvar.wait_while`

```hd
pub fn wait_while[T < Send & Sync, R](
    &self,
    mutex: &Mutex[T],
    condition: fn(&mut T) -> bool,
    body: fn(&mut T) -> R,
) -> R
```

Locks `mutex`, waits while `condition` is true for its value, then calls `body` with the value and returns its result.

The condition is checked again after every wake, so spurious wakes are safe.

#### Panics

Panics in a program with no other thread, where the wait would never end.


### `Condvar.notify_one`

```hd
pub fn notify_one(&self) -> void
```

Wakes one thread that waits on this condition variable, if any.


### `Condvar.notify_all`

```hd
pub fn notify_all(&self) -> void
```

Wakes every thread that waits on this condition variable.


- `impl Send for Condvar`
- `impl Sync for Condvar`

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

### `Barrier.new`

```hd
pub fn new(count: usize) -> Barrier
```

A barrier for `count` threads.

### `Barrier.wait`

```hd
pub fn wait(&self) -> BarrierWaitResult
```

Waits until `count` threads have called `wait` in this round, then returns in each.

Exactly one thread per round gets a result whose `std.sync.BarrierWaitResult.is_leader` is true.


- `impl Send for Barrier`
- `impl Sync for Barrier`

## `BarrierWaitResult`

```hd
pub struct BarrierWaitResult:
    # private fields omitted
```

What `std.sync.Barrier.wait` returns: whether this thread was the last to arrive.


### `BarrierWaitResult.is_leader`

```hd
pub fn is_leader(&self) -> bool
```

Tells whether this was the thread that arrived last, one thread per round.


## `AsyncMutex`

```hd
pub struct AsyncMutex[T]:
    # private fields omitted
```

A `T` that one task at a time reads and writes, inside `std.sync.AsyncMutex.lock`, whose body
may suspend.

A waiting task suspends instead of blocking its thread, and waiters take the
lock in the order they asked. Use it when the body awaits something, such as
a request; use `std.sync.Mutex` otherwise.

### Examples

```hd
use std.sync.AsyncMutex

fn bump!() -> i32:
    counter := AsyncMutex::new(0)
    counter.lock!(fn!(n: &mut i32) -> void: *n += 1)
    counter.lock!(fn!(n: &mut i32) -> i32: *n)

assert_equal(bump!(), 1)
```

### `AsyncMutex.new`

```hd
pub fn new(value: T) -> AsyncMutex[T]
```

A lock that owns `value`, unlocked.

### `AsyncMutex.lock`

```hd
pub fn lock![R, $ S](&self, body: fn!(&mut T) -> R $ S) -> R $ S
```

Suspends until the lock is this task's, then calls `body` with the value and returns its result.

`body` may suspend; the lock ends when it returns or the task is cancelled.


### `AsyncMutex.try_lock`

```hd
pub fn try_lock![R, $ S](&self, body: fn!(&mut T) -> R $ S) -> R? $ S
```

Calls `body` as `std.sync.AsyncMutex.lock` does when no task holds the lock; otherwise returns `.None` at once.


### `AsyncMutex.get_mut`

```hd
pub fn get_mut(&mut self) -> &mut T
```

Returns the value with no lock, since `&mut self` rules out every other holder.


### `AsyncMutex.into_inner`

```hd
pub fn into_inner(self) -> T
```

Returns the value with no lock.


- `impl Send for AsyncMutex[T]`
- `impl Sync for AsyncMutex[T]`

## `OnceLock`

```hd
pub struct OnceLock[T]:
    # private fields omitted
```

A value set at most once, then read in place.

`std.sync.OnceLock.get_or_init` runs its function once, however many threads call it, and the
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

### `OnceLock.new`

```hd
pub fn new() -> OnceLock[T]
```

Returns an empty cell.


### `OnceLock.get`

```hd
pub fn get(&self) -> (&T)?
```

Returns the value once `std.sync.OnceLock.set` or `std.sync.OnceLock.get_or_init` stored one; it never changes after.


### `OnceLock.set`

```hd
pub fn set(&self, value: T) -> Result[void, T]
```

Stores `value` when the cell is empty, and returns `.Ok`; otherwise `.Err` returns `value`.

It waits while another thread's `std.sync.OnceLock.get_or_init` runs.


### `OnceLock.get_or_init`

```hd
pub fn get_or_init(&self, init: fn() -> T) -> &T
```

Returns the value, calling `init` first when the cell is empty.

One caller runs `init`; the others wait for it.

#### Examples

```hd
use std.sync.OnceLock

cell := OnceLock::new()
assert_equal(*cell.get_or_init(fn() -> i32: 7), 7)
assert_equal(*cell.get_or_init(fn() -> i32: 99), 7)
```

### `OnceLock.into_inner`

```hd
pub fn into_inner(self) -> T?
```

Returns the value, if one was stored.


- `impl Send for OnceLock[T]`
- `impl Sync for OnceLock[T]`

## `LazyLock`

```hd
pub struct LazyLock[T]:
    # private fields omitted
```

A value that `init` makes on the first `get`.

It is for one thread only, since it keeps a function value that no thread
may take. Use `std.sync.OnceLock` to share across threads.

### Examples

```hd
use std.sync.LazyLock

lazy := LazyLock::new(fn() -> i32: 42)
assert_equal(*lazy.get(), 42)
```

### `LazyLock.new`

```hd
pub fn new(init: fn() -> T) -> LazyLock[T]
```

A cell whose first `std.sync.LazyLock.get` calls `init`.

### `LazyLock.get`

```hd
pub fn get(&self) -> &T
```

Returns the value, lent for as long as this `std.sync.Arc` is.


## `RwLock`

```hd
pub struct RwLock[T]:
    # private fields omitted
```

A `T` that many threads read at once, or one thread writes.

Use it over `std.sync.Mutex` when reads are common and writes rare. Readers run in
the same time; a writer waits for all readers.

### Examples

```hd
use std.sync.RwLock

lock := RwLock::new(10)
lock.write(fn(v: &mut i32) -> void: *v += 1)
assert_equal(lock.read(fn(v: &i32) -> i32: *v), 11)
```

### `RwLock.new`

```hd
pub fn new(value: T) -> RwLock[T]
```

A lock that owns `value`, unlocked.

### `RwLock.read`

```hd
pub fn read[R](&self, body: fn(&T) -> R) -> R
```

Waits until no thread writes, then calls `body` with the value and returns its result.

Other readers run at the same time.


### `RwLock.write`

```hd
pub fn write[R](&self, body: fn(&mut T) -> R) -> R
```

Waits until no thread reads or writes, then calls `body` with the value and returns its result.


### `RwLock.get_mut`

```hd
pub fn get_mut(&mut self) -> &mut T
```

Returns the value with no lock, since `&mut self` rules out every other holder.


### `RwLock.into_inner`

```hd
pub fn into_inner(self) -> T
```

Returns the value with no lock.


- `impl Send for RwLock[T]`
- `impl Sync for RwLock[T]`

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


## `StoreOrdering`

```hd
pub enum StoreOrdering:
    Relaxed
    Release
    SeqCst
```

How an atomic store is ordered: `Relaxed`, `Release` or `SeqCst`.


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


## `AtomicValue`

```hd
pub trait AtomicValue < Copy:
    fn to_atomic_bits(self) -> u64
    fn from_atomic_bits(bits: u64) -> Self
```

A type an `std.sync.Atomic` can hold: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`.

It is sealed; only std implements it.


### `AtomicValue.to_atomic_bits`

```hd
fn to_atomic_bits(self) -> u64
```

The value's bits, as the low bits of a `u64`.

### `AtomicValue.from_atomic_bits`

```hd
fn from_atomic_bits(bits: u64) -> Self
```

The value whose bits are the low bits of `bits`.

## `AtomicInt`

```hd
pub trait AtomicInt < AtomicValue & Integer
```

An `std.sync.AtomicValue` that is an integer. Sealed: only std implements it.
