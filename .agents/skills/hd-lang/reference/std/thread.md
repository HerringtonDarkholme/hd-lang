# Module `std.thread`

Scoped threads on one heap.

- [`Scope`](#Scope): The threads of one `scope` call, whose closures may borrow for `'s`.
- [`Handle`](#Handle): A thread a `Scope` started, which gives the value its closure returned.
- [`scope`](#scope): Calls `code` with a new `Scope`, then waits for every thread it started, and gives what `code` returned.
- [`background`](#background): Runs `code` on a new thread and gives the value it returned: the task waits for the thread, not the thread it runs on.

<a id="Scope"></a>
## `Scope`

```hd
pub struct Scope['s]:
    # private fields omitted
```

The threads of one `scope` call, whose closures may borrow for `'s`.
See [std-thread.scope](spec/std/thread.md#r-std-thread.scope).

<a id="Scope.spawn"></a>
### `Scope.spawn`

```hd
pub fn spawn[T < ?Copy & Send](&mut self, code: fn() -> T + Send & 's) -> Handle[T]
```

Starts a thread that runs `code`, which may borrow for `'s`, and gives its handle.
See [std-thread.spawn](spec/std/thread.md#r-std-thread.spawn).

<a id="Handle"></a>
## `Handle`

```hd
pub struct Handle[T < ?Copy & Send]:
    # private fields omitted
```

A thread a `Scope` started, which gives the value its closure returned.
See [std-thread.join](spec/std/thread.md#r-std-thread.join).

<a id="Handle.join"></a>
### `Handle.join`

```hd
pub fn join(self) -> T
```

Waits for the thread to end and gives the value its closure returned.
See [std-thread.join](spec/std/thread.md#r-std-thread.join).

<a id="scope"></a>
## `scope`

```hd
pub fn scope['s, R < ?Copy](mut code: impl FnMut(&mut Scope['s]) -> R) -> R
```

Calls `code` with a new `Scope`, then waits for every thread it started, and gives what `code` returned.
See [std-thread.scope](spec/std/thread.md#r-std-thread.scope).

<a id="background"></a>
## `background`

```hd
pub fn background![T < ?Copy & Send](code: fn() -> T + Send) -> T
```

Runs `code` on a new thread and gives the value it returned: the task waits for the thread, not the thread it runs on. A cancel returns at once, and the thread drops the value when it ends.
See [std-thread.background](spec/std/thread.md#r-std-thread.background).

Reference: [std.thread](spec/std/thread.md)
