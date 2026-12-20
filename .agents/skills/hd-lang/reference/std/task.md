# Module `std.task`

Run waits together, with deadlines, retries and channels.

A function that waits ends in `!`, and everything in this module is about
combining such calls. `join!` runs several at once and gives all the
results, [`race!`] gives the first and cancels the rest, and [`map_join!`] runs
one call for each item of a list with a limit on how many wait at a time.
Wrap one call in a policy with [`apply!`]: [`retry`] tries again after a
failure, [`timeout`] gives up after a deadline, [`fallback`] tries a backup,
[`guarded`] stops calling a service that keeps failing, and [`hedged`] starts a
second copy when the first is slow. A [`channel`] hands values from one task
to another. Time comes from the [`Clock`], so a test installs `ManualClock`
and never really waits. For plain sleeping, use `std.time.sleep`.

Most programs need `join!` to run calls together and [`map_join!`] to run a
list of them. Use [`apply!`] with [`retry`] or [`timeout`] for failures and
deadlines, and `ManualClock` in tests.

## Examples

```hd
use std.task.{join, map_join, race}
use std.time.{Clock, ManualClock, Timestamp, s, sleep}

fn price!(item: string) -> i32:
    i32(item.len()) * 100

fn slow!() -> i32 $ Clock:
    sleep!(5s)
    0

fn quotes!() -> (i32, i32, List[i32], i32) $ Clock:
    # Both calls wait together.
    let (tea, cake) = join!(price("tea"), price("cake"))
    # At most two wait at a time; results keep the order of the items.
    all := map_join!(["a", "bb", "ccc"], 2, fn(item): price(item))
    # The first to finish wins and the other is cancelled.
    first := race!(slow(), price("tea"))
    (tea, cake, all, first)

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(quotes!(), (300, 400, [100, 200, 300], 300))
```

<a id="Backoff"></a>
## `Backoff`

```hd
pub struct Backoff:
    pub attempts: usize = 3
    pub initial: Duration = 100ms
    pub factor: u32 = 2
    pub max: Duration = 10s
```

How [`retry`] paces its tries: how many, the first wait, how fast the wait
grows, and its largest value.

The defaults are 3 attempts, 100 ms to start, doubling each time, never more
than 10 s. `attempts` counts the first try, so 3 means two retries. Set only
the fields you want to change.

### Examples

```hd
use std.task.Backoff
use std.time.{Duration, ms, s}

slow := Backoff { attempts: 5, initial: 250ms, max: 2s }
assert_equal(slow.attempts, 5)
assert_equal(slow.factor, 2)
assert_equal(Backoff {}.attempts, 3)
```

<a id="TimedOut"></a>
## `TimedOut`

```hd
pub struct TimedOut:
    pub limit: Duration
    pub cleanup: CleanupEnd
```

The error that a deadline returns: `limit` is the deadline that passed and `cleanup` says how the cancelled work's cleanup ended.

Give your error type a variant that holds it with `@from`, so [`timeout`] can
turn it into your error. Printing it gives `timed out after 1s`.

<a id="TimeLimit"></a>
## `TimeLimit`

```hd
pub struct TimeLimit:
    # private fields omitted
```

A deadline policy made by [`timeout`] or [`with_timeout`].

Wrapping `Result` work gives work that needs a [`Clock`] and returns
`.Err(TimedOut)` (converted into your error type) when the time passes first.

<a id="Retry"></a>
## `Retry`

```hd
pub struct Retry:
    # private fields omitted
```

A retry policy made by [`retry`]: it runs the work again after any `.Err`, up to the [`Backoff`] limits.

Use [`Retry.when`] to retry only some errors.

`impl Retry`

<h3 id="Retry.when"><code>pub fn when[E, F &lt; FnMut(&amp;E) -&gt; bool](self, predicate: F) -&gt; SelectiveRetry[E, F]</code></h3>

Limits retries to the errors for which `predicate` is true; any other
error is returned at once.

Use it so that a permanent failure, such as "not found", is not retried.

#### Examples

```hd
use std.task.{Backoff, apply, retry}
use std.time.{Clock, ManualClock, Timestamp, ms}

fn lookup!(calls: *mut i32) -> Result[i32, string]:
    *calls += 1
    .Err("not found")

fn find!(calls: *mut i32) -> Result[i32, string] $ Clock:
    policy := retry(Backoff { attempts: 5, initial: 10ms }).when(fn(error: &string): *error == "busy")
    apply!(policy):
        lookup!(calls)

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
calls := box(0)
$.with(Clock=clock):
    assert_equal(find!(calls), .Err("not found"))
assert_equal(*calls, 1)
```

<a id="SelectiveRetry"></a>
## `SelectiveRetry`

```hd
pub struct SelectiveRetry[E, F < FnMut(&E) -> bool = fn(&E) -> bool]:
    # private fields omitted
```

A retry policy that retries only the errors a predicate accepts; [`Retry.when`] makes one.

<a id="Fallback"></a>
## `Fallback`

```hd
pub struct Fallback[F]:
    # private fields omitted
```

A backup policy made by [`fallback`]: when the work returns `.Err`, run the backup instead.

<a id="CircuitOpen"></a>
## `CircuitOpen`

```hd
pub struct CircuitOpen
```

The error a [`guarded`] call returns, converted into your error type with `@from`, when the breaker is open and the work was not called.

<a id="Breaker"></a>
## `Breaker`

```hd
pub struct Breaker:
    pub failures: usize
    pub limit: usize
    pub calls: usize
```

The counters a circuit breaker keeps: consecutive `failures`, the `limit` at which it opens, and the number of `calls` let through.

Create one with the limit you want and share it, boxed, across calls so the
count survives from one call to the next.

<a id="Guard"></a>
## `Guard`

```hd
pub struct Guard:
    # private fields omitted
```

A circuit-breaker policy made by [`guarded`]: after `limit` failures in a row it stops calling the work and returns [`CircuitOpen`].

A success resets the count.

<a id="Hedge"></a>
## `Hedge`

```hd
pub struct Hedge:
    # private fields omitted
```

A hedging policy made by [`hedged`]: if the work has not finished after the delay, a second copy starts, and the first result wins.

<a id="Sender"></a>
## `Sender`

```hd
pub struct Sender[T < 'static]:
    # private fields omitted
```

The sending end of a channel; copies send into the same channel.

`impl[T < Copy & 'static] Sender[T]`

<h3 id="Sender.send"><code>pub fn send!(&amp;self, value: T) -&gt; void</code></h3>

Puts `value` at the back of the channel, waiting while it is full.

#### Panics

Sending on a closed channel panics, so close it only when every sender
is done.

<h3 id="Sender.close"><code>pub fn close(&amp;self) -&gt; void</code></h3>

Closes the channel: receivers still get what it holds, then `.None`.

Close it when the last value has been sent, so the receiver knows to stop.
Closing twice is harmless.

<a id="Receiver"></a>
## `Receiver`

```hd
pub struct Receiver[T < 'static]:
    # private fields omitted
```

The receiving end of a channel; copies receive from the same channel.

`impl[T < Copy & 'static] Receiver[T]`

<h3 id="Receiver.recv"><code>pub fn recv!(&amp;self) -&gt; T?</code></h3>

Takes the value at the front of the channel, waiting while it is empty and open, and returns `.None` once it is closed and empty.

Loop on it until `.None` to read everything.

<a id="BlockOn"></a>
## `BlockOn`

```hd
pub enum BlockOn[T]:
    Completed(T)
    Cancelled
    Abandoned
```

How [`block_on`] ended: `Completed` with the value, or `Cancelled` or `Abandoned` when the work was cancelled and its cleanup finished or was cut short.

<a id="CleanupEnd"></a>
## `CleanupEnd`

```hd
pub enum CleanupEnd:
    Finished
    Abandoned
```

How a cancelled job's cleanup ended: `Finished` when it ran to the end, `Abandoned` when part of it was cut short.

<a id="Layer"></a>
## `Layer`

```hd
pub trait Layer[W]:
    type Wrapped
    fn wrap(self, work: W) -> Self::Wrapped
```

A policy that wraps a piece of work and returns new work with extra behaviour.

[`retry`], [`timeout`], [`fallback`], [`guarded`] and [`hedged`] are layers. Combine
them with `|>`, as in `retry(backoff) |> with_timeout(1s, _)`, and run the
result with [`apply!`]. You implement it only to write a policy of your own.

<h3 id="Layer.Wrapped"><code>type Wrapped</code></h3>

<h3 id="Layer.wrap"><code>fn wrap(self, work: W) -&gt; Self::Wrapped</code></h3>

<a id="apply"></a>
## `apply`

```hd
pub fn apply![T, U, $ R, $ S, P < Layer[fn!() -> T $ R, Wrapped = fn!() -> U $ S]](
    policy: P,
    work: fn!() -> T $ R,
) -> U $ S
```

Runs a block of work inside a policy, such as [`retry`] or [`timeout`], and
returns the result.

Write the work as the indented block after the call. The policy decides what
extra capabilities the call needs: [`retry`] and [`timeout`] need a [`Clock`]. The
work's `Result` error type must be able to hold the policy's own errors, for
example a [`TimedOut`], through `@from`.

### Examples

```hd
use std.task.{Backoff, apply, retry}
use std.time.{Clock, ManualClock, Timestamp, ms}

fn flaky!(calls: *mut i32) -> Result[i32, string]:
    *calls += 1
    if *calls < 3: .Err("busy") else: .Ok(42)

fn load!(calls: *mut i32) -> Result[i32, string] $ Clock:
    apply!(retry(Backoff { attempts: 5, initial: 10ms })):
        flaky!(calls)

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
calls := box(0)
$.with(Clock=clock):
    assert_equal(load!(calls), .Ok(42))
assert_equal(*calls, 3)
```

<a id="race"></a>
## `race`

```hd
pub fn race![T](tasks...: List[Suspend[T]]) -> T
```

Starts the calls together, returns the value of the first one to finish, and
cancels the others.

Use it for "whichever answers first": two mirrors, a result against a
deadline, or work against a shutdown signal. The cancelled calls run their
cleanup (`defer` and `using!`) before `race!` returns. When the calls can
finish at the same time, the earlier one in the list wins.

### Examples

```hd
use std.task.race
use std.time.{Clock, ManualClock, Timestamp, s, sleep}

fn slow!() -> string $ Clock:
    sleep!(5s)
    "slow"

fn quick!() -> string:
    "quick"

fn fastest!() -> string $ Clock:
    race!(slow(), quick())

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(fastest!(), "quick")
```

<a id="block_on"></a>
## `block_on`

```hd
pub fn block_on[T](s: Suspend[T]) -> BlockOn[T]
```

Runs a waiting call to the end from code that does not wait, such as a plain
`fn`, and returns how it ended.

Use it at the edge where blocking code must call waiting code. Inside a
function that ends in `!`, call the waiting function directly instead.

### Examples

```hd
use std.task.block_on

fn answer!() -> i32:
    42

value := match block_on(answer()):
    .Completed(value) => value
    _ => 0
assert_equal(value, 42)
```

<a id="retry"></a>
## `retry`

```hd
pub fn retry(backoff: Backoff) -> Retry
```

Makes a policy that runs the work again after an `.Err`, waiting as
`backoff` says.

Use it for calls that fail for a moment, such as a busy service. It needs a
[`Clock`] for the waits. The last error is returned when the attempts run out.
To retry only some errors, add `.when(...)`.

### Examples

```hd
use std.task.{Backoff, apply, retry}
use std.time.{Clock, ManualClock, Timestamp, ms}

fn flaky!(calls: *mut i32) -> Result[i32, string]:
    *calls += 1
    .Err("busy")

fn load!(calls: *mut i32) -> Result[i32, string] $ Clock:
    apply!(retry(Backoff { attempts: 3, initial: 10ms })):
        flaky!(calls)

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
calls := box(0)
$.with(Clock=clock):
    assert_equal(load!(calls), .Err("busy"))
assert_equal(*calls, 3)
```

<a id="timeout"></a>
## `timeout`

```hd
pub fn timeout(limit: Duration, cleanup: Duration? = .None) -> TimeLimit
```

Makes a policy that gives up when `limit` passes, returning
`.Err(TimedOut)`.

The work is cancelled and its cleanup runs. With `cleanup`, the wait for
that cleanup is itself limited, after which it is cut short. Your error type
must hold a [`TimedOut`] with `@from`.

### Examples

```hd
use std.task.{TimedOut, apply, timeout}
use std.time.{Clock, ManualClock, Timestamp, s, sleep}

fn slow!() -> Result[i32, TimedOut] $ Clock:
    sleep!(60s)
    .Ok(1)

fn bounded!() -> Result[i32, TimedOut] $ Clock:
    apply!(timeout(1s)):
        slow!()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(bounded!().err().map(fn(error: TimedOut): error.limit), .Some(1s))
```

<a id="with_timeout"></a>
## `with_timeout`

```hd
pub fn with_timeout[I](limit: Duration, inner: I, cleanup: Duration? = .None) -> (I, TimeLimit)
```

Adds a deadline around another policy, so the limit covers the whole of it.

`retry(..) |> with_timeout(1s, _)` bounds all the attempts together. Use
[`timeout`] alone for a single call.

### Examples

```hd
use std.task.{Backoff, retry, with_timeout}
use std.time.{ms, s}

policy := retry(Backoff { attempts: 3, initial: 10ms }) |> with_timeout(1s, _)
```

<a id="fallback"></a>
## `fallback`

```hd
pub fn fallback[T, E, $ S, F < Fn() -> Suspend[Result[T, E]] $ S & 'static, I](
    other: F,
    inner: I,
) -> (I, Fallback[F])
```

Adds a backup: when the work returns `.Err`, call `other` and return its
result.

Use it for a second source, such as a cache or a mirror. The backup's own
error is the final one.

### Examples

```hd
use std.task.{apply, fallback}

fn primary!() -> Result[i32, string]:
    .Err("down")

fn mirror!() -> Result[i32, string]:
    .Ok(7)

fn read!() -> Result[i32, string]:
    apply!(fallback(fn(): mirror(), ())):
        primary!()

assert_equal(read!(), .Ok(7))
```

<a id="guarded"></a>
## `guarded`

```hd
pub fn guarded(state: *mut Breaker) -> Guard
```

Makes a circuit breaker around the work, using `state` to remember failures
between calls.

Once `limit` calls in a row have failed, calls return [`CircuitOpen`] without
running the work, which gives a failing service time to recover. Your error
type must hold a [`CircuitOpen`] with `@from`.

### Examples

```hd
use std.convert.From
use std.task.{Breaker, CircuitOpen, apply, guarded}

struct Refused:
    open: bool

impl From[CircuitOpen] for Refused:
    fn from(error: CircuitOpen) -> Refused:
        Refused { open: true }

fn failing!() -> Result[i32, Refused]:
    .Err(Refused { open: false })

fn call!(state: *mut Breaker) -> Result[i32, Refused]:
    apply!(guarded(state)):
        failing!()

state := box(Breaker { failures: 0, limit: 2, calls: 0 })
let mut refused = 0
for _ in 0..4:
    match call!(state):
        .Err(error) if error.open => refused += 1
        _ => pass
# Two calls reached the work; the other two were refused.
assert_equal(state.calls, 2)
assert_equal(refused, 2)
```

<a id="hedged"></a>
## `hedged`

```hd
pub fn hedged(delay: Duration) -> Hedge
```

Makes a policy that starts a second copy of the work when the first has not finished after `delay`; whichever finishes first wins.

Use it to cut the slow tail of calls that are safe to repeat. It needs a
[`Clock`]. The work must be safe to run twice.

<a id="map_join"></a>
## `map_join`

```hd
pub fn map_join![T < 'static, U < 'static, F < Copy & Fn(T) -> Suspend[U] $ R, $ R](
    items: List[T],
    limit: usize,
    work: F,
) -> List[U] $ R
```

Calls `work` on every item, with at most `limit` waiting at the same time,
and returns the results in the order of the items.

Use it for many calls to one service, where starting them all at once would
flood it. For a fixed handful of different calls, `join!` is simpler. Pass a
named function or a closure that captures nothing.

### Examples

```hd
use std.task.map_join
use std.time.{Clock, ManualClock, Timestamp, ms, sleep}

fn double!(value: i32) -> i32 $ Clock:
    sleep!(10ms)
    value * 2

fn double_all!(values: List[i32]) -> List[i32] $ Clock:
    map_join!(values, 2, fn(value): double(value))

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(double_all!([1, 2, 3, 4]), [2, 4, 6, 8])
```

<a id="channel"></a>
## `channel`

```hd
pub fn channel[T < Copy & 'static](capacity: usize) -> (Sender[T], Receiver[T])
```

Makes a channel that holds at most `capacity` values, and returns its
sending and receiving ends.

Use it to pass values between tasks that run together, for example a
producer and a consumer. A sender waits while the channel is full, which
keeps a fast producer from outrunning a slow consumer. A capacity of 0 is
treated as 1. Values must be copyable.

### Examples

```hd
use std.task.{Receiver, Sender, channel, join}

fn produce!(tx: Sender[i32]) -> void:
    for value in 1..4:
        tx.send!(value)
    tx.close()

fn consume!(rx: Receiver[i32]) -> i32:
    let mut total = 0
    while true:
        match rx.recv!():
            .Some(value) => total += value
            .None => break
    total

let (tx, rx) = channel::[i32](2)
let (_, total) = join!(produce(tx), consume(rx))
assert_equal(total, 6)
```

<a id="Suspend"></a>
## `Suspend`

```hd
impl[T] Suspend[T]
```

<h3 id="Suspend.cancel"><code>pub fn cancel!(self) -&gt; CleanupEnd</code></h3>

Stops a job that has not finished, waits until its cleanup has run, and
says how that ended.

Cleanup is the job's `defer` blocks and `using!` disposal. A job that is
already finished, or was never started, reports `Finished` at once. To
stop without waiting for waiting cleanup, use [`Suspend.abandon`].

#### Examples

```hd
use std.task.CleanupEnd
use std.time.{Clock, ManualClock, Timestamp, s, sleep}

fn long_job!() -> i32 $ Clock:
    sleep!(60s)
    1

fn stop!() -> CleanupEnd $ Clock:
    let job: Suspend[i32] = long_job()
    job.cancel!()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(stop!(), CleanupEnd.Finished)
```

<h3 id="Suspend.abandon"><code>pub fn abandon(self) -&gt; void</code></h3>

Stops a job at once: its `defer` blocks run, but every cleanup that would wait is cut short where it waits.

Use it when waiting for cleanup is not acceptable. Prefer [`Suspend.cancel`], which
lets cleanup finish.

Reference: [std.task](https://herringtondarkholme.github.io/hd-lang/std/task.html)
