# Module `std.thread`

Scoped threads on one heap.

<a id="Scope"></a>
## `Scope`

```hd
pub struct Scope['s]:
    # private fields omitted
```

The threads of one `scope` call, whose closures may borrow for `'s`.

`impl Scope`

<h3 id="Scope.spawn"><code>pub fn spawn[T &lt; Send](&amp;mut self, code: fn() -&gt; T + Send &amp; 's) -&gt; Handle[T]</code></h3>

Starts a thread that runs `code`, which may borrow for `'s`, and gives its handle.

<a id="Handle"></a>
## `Handle`

```hd
pub struct Handle[T < Send]:
    # private fields omitted
```

A thread a `Scope` started, which gives the value its closure returned.

`impl Handle`

<h3 id="Handle.join"><code>pub fn join(self) -&gt; T</code></h3>

Waits for the thread to end and gives the value its closure returned.

<a id="scope"></a>
## `scope`

```hd
pub fn scope['s, R](mut code: impl FnMut(&mut Scope['s]) -> R) -> R
```

Calls `code` with a new `Scope`, then waits for every thread it started, and gives what `code` returned.

<a id="background"></a>
## `background`

```hd
pub fn background![T < Send](code: fn() -> T + Send) -> T
```

Runs `code` on a new thread and gives the value it returned: the task waits for the thread, not the thread it runs on. A cancel returns at once, and the thread drops the value when it ends.

Reference: [std.thread](https://herringtondarkholme.github.io/hd-lang/std/thread.html)
