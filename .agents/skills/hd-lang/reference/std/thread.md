# Module `std.thread`

Threads that share one heap: `std.thread.scope` for parallel work that borrows,
`background!` for work off the main thread.

`scope` runs a closure with a `std.thread.Scope`; each `std.thread.Scope.spawn` starts a thread, and
`scope` waits for all of them before returning, so the closures may borrow
data that outlives the scope. `std.thread.Handle.join` on a handle gives the thread's result.
Values that cross to a thread must be `std.meta.Send`. Use `background!` from async
code to run blocking or heavy work on another thread while the task waits.
Threads share memory, so protect shared data with `std.sync`.

Most programs need `scope` and `spawn`; use `background!` to keep a task
responsive.

## Examples

```hd
use std.thread.{Scope, scope}

total := scope(fn(s: &mut Scope) -> i64:
    left := s.spawn(fn() -> i64: 1 + 2)
    right := s.spawn(fn() -> i64: 3 + 4)
    left.join() + right.join()
)
assert_equal(total, 10)
```

## `Scope`

```hd
pub struct Scope['s]:
    # private fields omitted
```

The threads of one `std.thread.scope` call.

Closures started through it may borrow for `'s`, since `scope` waits for them.


### `Scope.spawn`

```hd
pub fn spawn[T < Send](&mut self, code: fn() -> T + Send & 's) -> Handle[T]
```

Starts a thread that runs `code` and returns its handle.

`code` may borrow for `'s`. Its result type must be `std.meta.Send`.


## `Handle`

```hd
pub struct Handle[T < Send]:
    # private fields omitted
```

A thread a `std.thread.Scope` started, which gives the value its closure returned.

It can go to another thread, but never to another memory. `std.thread.Handle.join` waits for the
result.


### `Handle.join`

```hd
pub fn join(self) -> T
```

Waits for the thread to end and returns the value its closure returned.

#### Panics

Panics when the thread stopped before its closure returned.


- `impl Send for Handle[T]`
- `impl Drop for Handle[T]`

## `scope`

```hd
pub fn scope['s, R](mut code: impl FnMut(&mut Scope['s]) -> R) -> R
```

Calls `code` with a new `std.thread.Scope`, waits for every thread it started, and
returns what `code` returned.

Threads that you do not `std.thread.Handle.join` are still waited for before `scope` returns.

### Panics

Panics when a started thread stopped before its closure returned.

### Examples

```hd
use std.thread.{Scope, scope}

fn sum_parts(parts: &List[i64]) -> i64:
    scope(fn(s: &mut Scope) -> i64:
        left := s.spawn(fn() -> i64: 40)
        right := s.spawn(fn() -> i64: 2)
        left.join() + right.join() + i64(parts.len())
    )

assert_equal(sum_parts(&[]), 42)
```

## `background`

```hd
pub fn background![T < Send](code: fn() -> T + Send) -> T
```

Runs `code` on a new thread and returns its result, while the calling task
waits.

The task waits for the thread; the thread it runs on is free for other
tasks. If the task is cancelled it returns at once, and the thread drops its
value when it ends. Use it for blocking or heavy work inside async code.

### Examples

```hd
use std.thread.background

fn off_thread!() -> i64:
    background!(fn() -> i64: 6 * 7)

assert_equal(off_thread!(), 42)
```
