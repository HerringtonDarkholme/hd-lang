# Module `std.thread`

Threads that share one heap: [`scope`] for parallel work that borrows,
[`background!`] for work off the main thread.

`scope` runs a closure with a [`Scope`]; each [`Scope.spawn`] starts a thread, and
`scope` waits for all of them before returning, so the closures may borrow
data that outlives the scope. [`Handle.join`] on a handle gives the thread's result.
Values that cross to a thread must be [`Send`]. Use `background!` from async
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

<a id="Scope"></a>
## `Scope`

```hd
pub struct Scope['s]:
    # private fields omitted
```

The threads of one [`scope`] call.

Closures started through it may borrow for `'s`, since `scope` waits for them.


`impl['s] Scope['s]`

<h3 id="Scope.spawn"><code>pub fn spawn[T &lt; Send](&amp;mut self, code: fn() -&gt; T + Send &amp; 's) -&gt; Handle[T]</code></h3>

Starts a thread that runs `code` and returns its handle.

`code` may borrow for `'s`. Its result type must be [`Send`].


<a id="Handle"></a>
## `Handle`

```hd
pub struct Handle[T < Send]:
    # private fields omitted
```

A thread a [`Scope`] started, which gives the value its closure returned.

It can go to another thread, but never to another memory. [`Handle.join`] waits for the
result.


`impl[T < Send] Handle[T]`

<h3 id="Handle.join"><code>pub fn join(self) -&gt; T</code></h3>

Waits for the thread to end and returns the value its closure returned.

#### Panics

Panics when the thread stopped before its closure returned.


<a id="scope"></a>
## `scope`

```hd
pub fn scope['s, R](mut code: impl FnMut(&mut Scope['s]) -> R) -> R
```

Calls `code` with a new [`Scope`], waits for every thread it started, and
returns what `code` returned.

Threads that you do not [`Handle.join`] are still waited for before `scope` returns.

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

<a id="background"></a>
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

Reference: [std.thread](https://herringtondarkholme.github.io/hd-lang/std/thread.html)
