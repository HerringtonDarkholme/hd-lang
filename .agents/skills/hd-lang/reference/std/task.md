# Module `std.task`

Tasks: suspension, `join!`, `race!`, timeouts, retries, and channels.

## Re-exports

- [`Suspend`](#Suspend)

## Structs

- [`Backoff`](#Backoff): How many times to try, how long to wait, and the wait's cap.
- [`TimedOut`](#TimedOut): The error when a TimeLimit deadline wins; cleanup says how the work’s cleanup ended.
- [`TimeLimit`](#TimeLimit): A deadline configuration; wrapping Result work adds Clock and converts TimedOut into its error type.
- [`Retry`](#Retry): A retry configuration whose error type is selected when work is applied.
- [`SelectiveRetry`](#SelectiveRetry): A retry configuration with a predicate for one concrete error type.
- [`Fallback`](#Fallback): A backup configuration that retains its concrete work function and row.
- [`CircuitOpen`](#CircuitOpen): A marker converted into the work's error type when a guard refuses it.
- [`Breaker`](#Breaker): Caller-owned state for a consecutive-failure circuit breaker.
- [`Guard`](#Guard): A guard retaining shared mutable breaker state across applications.
- [`Hedge`](#Hedge): A delay configuration for racing an immediate invocation against a later copy.
- [`Sender`](#Sender): The sending handle of a channel; copies send into the same channel.
- [`Receiver`](#Receiver): The receiving handle of a channel; copies receive from the same channel.

## Enums

- [`BlockOn`](#BlockOn): How a `block_on` drive ended: `Completed` with the suspension's value, or `Cancelled` or `Abandoned` when the suspension was cancelled and its cleanup ran to its end or was cut short.
- [`CleanupEnd`](#CleanupEnd): How a job's cleanup ended: `Finished` when it ran to its end, `Abandoned` when a part of it was cut short.

## Traits

- [`Layer`](#Layer): A configuration that wraps work and declares the resulting type.

## Functions

- [`apply`](#apply): Wraps work with a policy and invokes the returned function once.
- [`race`](#race): Drives the tasks together and returns the first one's value; the losers are cancelled.
- [`block_on`](#block_on): Drives `s` from code that does not suspend, and returns how the drive ended.
- [`retry`](#retry): Builds a retry configuration without acquiring a provider.
- [`timeout`](#timeout): Builds a deadline configuration without starting work.
- [`with_timeout`](#with_timeout): Places a deadline outside an inner policy.
- [`fallback`](#fallback): Places a backup outside an inner policy without starting work.
- [`guarded`](#guarded): Builds a guard retaining the caller's shared mutable breaker state.
- [`hedged`](#hedged): Builds a hedge configuration without acquiring a clock or starting work.
- [`map_join`](#map_join): Runs `work` on every item, at most `limit` at a time, and returns the values in item order.
- [`channel`](#channel): A new channel that holds at most `capacity` items, as its two handles.

<a id="Layer"></a>
## `Layer`

```hd
pub trait Layer[W]:
    type Wrapped
    fn wrap(self, work: W) -> Self::Wrapped
```

A configuration that wraps work and declares the resulting type.
See [std-task.layer.decl](spec/std/task.md#r-std-task.layer.decl).

<a id="apply"></a>
## `apply`

```hd
pub fn apply![T, U, $ R, $ S, P < Layer[fn!() -> T $ R, Wrapped = fn!() -> U $ S]](
    policy: P,
    work: fn!() -> T $ R,
) -> U $ S
```

Wraps work with a policy and invokes the returned function once.
See [std-task.apply.decl](spec/std/task.md#r-std-task.apply.decl).

<a id="race"></a>
## `race`

```hd
pub fn race![T](tasks...: List[Suspend[T]]) -> T
```

Drives the tasks together and returns the first one's value; the losers are cancelled. A compiler intrinsic.
See [req.combinator.race-signature](spec/lang/11-requirements-and-suspension.md#r-req.combinator.race-signature).

<a id="BlockOn"></a>
## `BlockOn`

```hd
pub enum BlockOn[T]:
    Completed(T)
    Cancelled
    Abandoned
```

How a `block_on` drive ended: `Completed` with the suspension's value, or `Cancelled` or `Abandoned` when the suspension was cancelled and its cleanup ran to its end or was cut short.
See [std-task.block-on.decl](spec/std/task.md#r-std-task.block-on.decl).

<a id="block_on"></a>
## `block_on`

```hd
pub fn block_on[T](s: Suspend[T]) -> BlockOn[T]
```

Drives `s` from code that does not suspend, and returns how the drive ended. A compiler intrinsic.
See [req.drive.block-on.signature](spec/lang/11-requirements-and-suspension.md#r-req.drive.block-on.signature).

<a id="CleanupEnd"></a>
## `CleanupEnd`

```hd
pub enum CleanupEnd:
    Finished
    Abandoned
```

How a job's cleanup ended: `Finished` when it ran to its end, `Abandoned` when a part of it was cut short.
See [std-task.cleanup-end.decl](spec/std/task.md#r-std-task.cleanup-end.decl).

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
See [std-task.backoff.decl.defaults](spec/std/task.md#r-std-task.backoff.decl.defaults).

<a id="TimedOut"></a>
## `TimedOut`

```hd
pub struct TimedOut:
    pub limit: Duration
    pub cleanup: CleanupEnd
```

The error when a TimeLimit deadline wins; cleanup says how the work’s cleanup ended.
See [std-task.timeout.fields-value](spec/std/task.md#r-std-task.timeout.fields-value).

<a id="TimeLimit"></a>
## `TimeLimit`

```hd
pub struct TimeLimit:
    # private fields omitted
```

A deadline configuration; wrapping Result work adds Clock and converts TimedOut into its error type.
See [std-task.policy.time-limit.decl](spec/std/task.md#r-std-task.policy.time-limit.decl).

<a id="Retry"></a>
## `Retry`

```hd
pub struct Retry:
    # private fields omitted
```

A retry configuration whose error type is selected when work is applied.
See [std-task.policy.retry.decl](spec/std/task.md#r-std-task.policy.retry.decl).

<a id="Retry.when"></a>
### `Retry.when`

```hd
pub fn when[E, F < FnMut(&E) -> bool](self, predicate: F) -> SelectiveRetry[E, F]
```

Selects which errors allow another attempt.
See [std-task.policy.retry.when.fn-mut-ref](spec/std/task.md#r-std-task.policy.retry.when.fn-mut-ref).

<a id="SelectiveRetry"></a>
## `SelectiveRetry`

```hd
pub struct SelectiveRetry[E, F < FnMut(&E) -> bool = fn(&E) -> bool]:
    # private fields omitted
```

A retry configuration with a predicate for one concrete error type.
See [std-task.policy.selective-retry.decl.fn-mut-ref](spec/std/task.md#r-std-task.policy.selective-retry.decl.fn-mut-ref).

<a id="Fallback"></a>
## `Fallback`

```hd
pub struct Fallback[F]:
    # private fields omitted
```

A backup configuration that retains its concrete work function and row.
See [std-task.policy.fallback.decl](spec/std/task.md#r-std-task.policy.fallback.decl).

<a id="CircuitOpen"></a>
## `CircuitOpen`

```hd
pub struct CircuitOpen
```

A marker converted into the work's error type when a guard refuses it.
See [std-task.policy.circuit-open.decl](spec/std/task.md#r-std-task.policy.circuit-open.decl).

<a id="Breaker"></a>
## `Breaker`

```hd
pub struct Breaker:
    pub failures: usize
    pub limit: usize
    pub calls: usize
```

Caller-owned state for a consecutive-failure circuit breaker.
See [std-task.policy.breaker.decl](spec/std/task.md#r-std-task.policy.breaker.decl).

<a id="Guard"></a>
## `Guard`

```hd
pub struct Guard:
    # private fields omitted
```

A guard retaining shared mutable breaker state across applications.
See [std-task.policy.guard.decl](spec/std/task.md#r-std-task.policy.guard.decl).

<a id="Hedge"></a>
## `Hedge`

```hd
pub struct Hedge:
    # private fields omitted
```

A delay configuration for racing an immediate invocation against a later copy.
See [std-task.policy.hedge.decl](spec/std/task.md#r-std-task.policy.hedge.decl).

<a id="retry"></a>
## `retry`

```hd
pub fn retry(backoff: Backoff) -> Retry
```

Builds a retry configuration without acquiring a provider.
See [std-task.policy.retry.builder](spec/std/task.md#r-std-task.policy.retry.builder).

<a id="timeout"></a>
## `timeout`

```hd
pub fn timeout(limit: Duration, cleanup: Duration? = .None) -> TimeLimit
```

Builds a deadline configuration without starting work.
See [std-task.policy.timeout.builder](spec/std/task.md#r-std-task.policy.timeout.builder).

<a id="with_timeout"></a>
## `with_timeout`

```hd
pub fn with_timeout[I](limit: Duration, inner: I, cleanup: Duration? = .None) -> (I, TimeLimit)
```

Places a deadline outside an inner policy.
See [std-task.policy.with-timeout.builder](spec/std/task.md#r-std-task.policy.with-timeout.builder).

<a id="fallback"></a>
## `fallback`

```hd
pub fn fallback[T, E, $ S, F < Fn() -> Suspend[Result[T, E]] $ S & 'static, I](
    other: F,
    inner: I,
) -> (I, Fallback[F])
```

Places a backup outside an inner policy without starting work.
See [std-task.policy.fallback.builder](spec/std/task.md#r-std-task.policy.fallback.builder).

<a id="guarded"></a>
## `guarded`

```hd
pub fn guarded(state: *mut Breaker) -> Guard
```

Builds a guard retaining the caller's shared mutable breaker state.
See [std-task.policy.guard.builder](spec/std/task.md#r-std-task.policy.guard.builder).

<a id="hedged"></a>
## `hedged`

```hd
pub fn hedged(delay: Duration) -> Hedge
```

Builds a hedge configuration without acquiring a clock or starting work.
See [std-task.policy.hedge.builder](spec/std/task.md#r-std-task.policy.hedge.builder).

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
See [std-task.map-all.generic](spec/std/task.md#r-std-task.map-all.generic).

<a id="Sender"></a>
## `Sender`

```hd
pub struct Sender[T < 'static]:
    # private fields omitted
```

The sending handle of a channel; copies send into the same channel.
See [std-task.channel.make](spec/std/task.md#r-std-task.channel.make).

<a id="Sender.send"></a>
### `Sender.send`

```hd
pub fn send!(&self, value: T) -> void
```

Puts `value` at the back of the channel, waiting while it is full.
See [std-task.channel.send](spec/std/task.md#r-std-task.channel.send).

<a id="Sender.close"></a>
### `Sender.close`

```hd
pub fn close(&self) -> void
```

Closes the channel: receivers drain what it holds, then get `.None`.
See [std-task.channel.close](spec/std/task.md#r-std-task.channel.close).

<a id="Receiver"></a>
## `Receiver`

```hd
pub struct Receiver[T < 'static]:
    # private fields omitted
```

The receiving handle of a channel; copies receive from the same channel.
See [std-task.channel.make](spec/std/task.md#r-std-task.channel.make).

<a id="Receiver.recv"></a>
### `Receiver.recv`

```hd
pub fn recv!(&self) -> T?
```

The item at the front of the channel, waiting while it is empty and open; `.None` once it is closed and drained.
See [std-task.channel.recv](spec/std/task.md#r-std-task.channel.recv).

<a id="channel"></a>
## `channel`

```hd
pub fn channel[T < Copy & 'static](capacity: usize) -> (Sender[T], Receiver[T])
```

A new channel that holds at most `capacity` items, as its two handles.
See [std-task.channel.make](spec/std/task.md#r-std-task.channel.make).

<a id="Suspend"></a>
## `Suspend`

```hd
impl[T] Suspend[T]
```

<a id="Suspend.cancel"></a>
### `Suspend.cancel`

```hd
pub fn cancel!(self) -> CleanupEnd
```

Stops the job, waits until its cleanup has ended, and returns how it ended.
See [req.cancel.bang.v2](spec/lang/11-requirements-and-suspension.md#r-req.cancel.bang.v2).

<a id="Suspend.abandon"></a>
### `Suspend.abandon`

```hd
pub fn abandon(self) -> void
```

Stops the job and unwinds it at once: its `defer` blocks run, and each `dispose!` is cut short at its suspension point.
See [req.abandon.unwind](spec/lang/11-requirements-and-suspension.md#r-req.abandon.unwind).

Reference: [std.task](spec/std/task.md)
