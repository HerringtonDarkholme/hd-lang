# Module `std.thread`

Scoped threads on one heap.

<a id="Scope"></a>
## `Scope`

```hd
pub struct Scope['s]:
    # private fields omitted
```

The threads of one `scope` call, whose closures may borrow for `'s`.
See [std-thread.scope](spec/std/thread.md#r-std-thread.scope).

`impl Scope`

<h3 id="Scope.spawn"><code>pub fn spawn[T &lt; Send](&amp;mut self, code: fn() -&gt; T + Send &amp; 's) -&gt; Handle[T]</code></h3>

Starts a thread that runs `code`, which may borrow for `'s`, and gives its handle.
See [std-thread.spawn](spec/std/thread.md#r-std-thread.spawn).

<a id="Handle"></a>
## `Handle`

```hd
pub struct Handle[T < Send]:
    # private fields omitted
```

A thread a `Scope` started, which gives the value its closure returned.
See [std-thread.join](spec/std/thread.md#r-std-thread.join).

`impl Handle`

<h3 id="Handle.join"><code>pub fn join(self) -&gt; T</code></h3>

Waits for the thread to end and gives the value its closure returned.
See [std-thread.join](spec/std/thread.md#r-std-thread.join).

<a id="scope"></a>
## `scope`

```hd
pub fn scope['s, R](mut code: impl FnMut(&mut Scope['s]) -> R) -> R
```

Calls `code` with a new `Scope`, then waits for every thread it started, and gives what `code` returned.
See [std-thread.scope](spec/std/thread.md#r-std-thread.scope).

<a id="background"></a>
## `background`

```hd
pub fn background![T < Send](code: fn() -> T + Send) -> T
```

Runs `code` on a new thread and gives the value it returned: the task waits for the thread, not the thread it runs on. A cancel returns at once, and the thread drops the value when it ends.
See [std-thread.background](spec/std/thread.md#r-std-thread.background).

Reference: [std.thread](spec/std/thread.md)
