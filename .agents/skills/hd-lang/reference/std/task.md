# Module `std.task`

Tasks: suspension, `join!`, `race!`, timeouts, retries, and channels.

<a id="Backoff"></a>
## `Backoff`

```hd
pub struct Backoff:
    pub attempts: usize = 3
    pub initial: Duration = 100ms
    pub factor: u32 = 2
    pub max: Duration = 10s
```

How many times to try, how long to wait, and the wait's cap.

<a id="TimedOut"></a>
## `TimedOut`

```hd
pub struct TimedOut:
    pub limit: Duration
    pub cleanup: CleanupEnd
```

The error when a TimeLimit deadline wins; cleanup says how the work’s cleanup ended.

<a id="TimeLimit"></a>
## `TimeLimit`

```hd
pub struct TimeLimit:
    # private fields omitted
```

A deadline configuration; wrapping Result work adds Clock and converts TimedOut into its error type.

<a id="Retry"></a>
## `Retry`

```hd
pub struct Retry:
    # private fields omitted
```

A retry configuration whose error type is selected when work is applied.

`impl Retry`

<h3 id="Retry.when"><code>pub fn when[E, F &lt; FnMut(&amp;E) -&gt; bool](self, predicate: F) -&gt; SelectiveRetry[E, F]</code></h3>

Selects which errors allow another attempt.

<a id="SelectiveRetry"></a>
## `SelectiveRetry`

```hd
pub struct SelectiveRetry[E, F < FnMut(&E) -> bool = fn(&E) -> bool]:
    # private fields omitted
```

A retry configuration with a predicate for one concrete error type.

<a id="Fallback"></a>
## `Fallback`

```hd
pub struct Fallback[F]:
    # private fields omitted
```

A backup configuration that retains its concrete work function and row.

<a id="CircuitOpen"></a>
## `CircuitOpen`

```hd
pub struct CircuitOpen
```

A marker converted into the work's error type when a guard refuses it.

<a id="Breaker"></a>
## `Breaker`

```hd
pub struct Breaker:
    pub failures: usize
    pub limit: usize
    pub calls: usize
```

Caller-owned state for a consecutive-failure circuit breaker.

<a id="Guard"></a>
## `Guard`

```hd
pub struct Guard:
    # private fields omitted
```

A guard retaining shared mutable breaker state across applications.

<a id="Hedge"></a>
## `Hedge`

```hd
pub struct Hedge:
    # private fields omitted
```

A delay configuration for racing an immediate invocation against a later copy.

<a id="Sender"></a>
## `Sender`

```hd
pub struct Sender[T < 'static]:
    # private fields omitted
```

The sending handle of a channel; copies send into the same channel.

`impl Sender`

<h3 id="Sender.send"><code>pub fn send!(&amp;self, value: T) -&gt; void</code></h3>

Puts `value` at the back of the channel, waiting while it is full.

<h3 id="Sender.close"><code>pub fn close(&amp;self) -&gt; void</code></h3>

Closes the channel: receivers drain what it holds, then get `.None`.

<a id="Receiver"></a>
## `Receiver`

```hd
pub struct Receiver[T < 'static]:
    # private fields omitted
```

The receiving handle of a channel; copies receive from the same channel.

`impl Receiver`

<h3 id="Receiver.recv"><code>pub fn recv!(&amp;self) -&gt; T?</code></h3>

The item at the front of the channel, waiting while it is empty and open; `.None` once it is closed and drained.

<a id="BlockOn"></a>
## `BlockOn`

```hd
pub enum BlockOn[T]:
    Completed(T)
    Cancelled
    Abandoned
```

How a `block_on` drive ended: `Completed` with the suspension's value, or `Cancelled` or `Abandoned` when the suspension was cancelled and its cleanup ran to its end or was cut short.

<a id="CleanupEnd"></a>
## `CleanupEnd`

```hd
pub enum CleanupEnd:
    Finished
    Abandoned
```

How a job's cleanup ended: `Finished` when it ran to its end, `Abandoned` when a part of it was cut short.

<a id="Layer"></a>
## `Layer`

```hd
pub trait Layer[W]:
    type Wrapped
    fn wrap(self, work: W) -> Self::Wrapped
```

A configuration that wraps work and declares the resulting type.

<a id="apply"></a>
## `apply`

```hd
pub fn apply![T, U, $ R, $ S, P < Layer[fn!() -> T $ R, Wrapped = fn!() -> U $ S]](
    policy: P,
    work: fn!() -> T $ R,
) -> U $ S
```

Wraps work with a policy and invokes the returned function once.

<a id="race"></a>
## `race`

```hd
pub fn race![T](tasks...: List[Suspend[T]]) -> T
```

Drives the tasks together and returns the first one's value; the losers are cancelled. A compiler intrinsic.

<a id="block_on"></a>
## `block_on`

```hd
pub fn block_on[T](s: Suspend[T]) -> BlockOn[T]
```

Drives `s` from code that does not suspend, and returns how the drive ended. A compiler intrinsic.

<a id="retry"></a>
## `retry`

```hd
pub fn retry(backoff: Backoff) -> Retry
```

Builds a retry configuration without acquiring a provider.

<a id="timeout"></a>
## `timeout`

```hd
pub fn timeout(limit: Duration, cleanup: Duration? = .None) -> TimeLimit
```

Builds a deadline configuration without starting work.

<a id="with_timeout"></a>
## `with_timeout`

```hd
pub fn with_timeout[I](limit: Duration, inner: I, cleanup: Duration? = .None) -> (I, TimeLimit)
```

Places a deadline outside an inner policy.

<a id="fallback"></a>
## `fallback`

```hd
pub fn fallback[T, E, $ S, F < Fn() -> Suspend[Result[T, E]] $ S & 'static, I](
    other: F,
    inner: I,
) -> (I, Fallback[F])
```

Places a backup outside an inner policy without starting work.

<a id="guarded"></a>
## `guarded`

```hd
pub fn guarded(state: *mut Breaker) -> Guard
```

Builds a guard retaining the caller's shared mutable breaker state.

<a id="hedged"></a>
## `hedged`

```hd
pub fn hedged(delay: Duration) -> Hedge
```

Builds a hedge configuration without acquiring a clock or starting work.

<a id="map_join"></a>
## `map_join`

```hd
pub fn map_join![T < 'static, U < 'static, F < Copy & Fn(T) -> Suspend[U] $ R, $ R](
    items: List[T],
    limit: usize,
    work: F,
) -> List[U] $ R
```

Runs `work` on every item, at most `limit` at a time, and returns the values in item order.

<a id="channel"></a>
## `channel`

```hd
pub fn channel[T < Copy & 'static](capacity: usize) -> (Sender[T], Receiver[T])
```

A new channel that holds at most `capacity` items, as its two handles.

<a id="Suspend"></a>
## `Suspend`

```hd
impl[T] Suspend[T]
```

<h3 id="Suspend.cancel"><code>pub fn cancel!(self) -&gt; CleanupEnd</code></h3>

Stops the job, waits until its cleanup has ended, and returns how it ended.

<h3 id="Suspend.abandon"><code>pub fn abandon(self) -&gt; void</code></h3>

Stops the job and unwinds it at once: its `defer` blocks run, and each `dispose!` is cut short at its suspension point.

Reference: [std.task](https://herringtondarkholme.github.io/hd-lang/std/task.html)
