# Module `std.task`

Run waits together, with deadlines, retries and channels.

std.task.Layer  pub trait Layer[W]  A policy that wraps a piece of work and returns new work with extra behaviour.
std.task.apply  pub fn apply![T, U, $ R, $ S, P < Layer[fn!() -> T $ R, Wrapped = fn!() -> U $ S]]( policy: P, work: fn!() -> T $ R, ) -> U $ S  Runs a block of work inside a policy, such as `std.task.retry` or `std.task.timeout`, and returns the result.
std.task.race  pub fn race![T](tasks...: List[Suspend[T]]) -> T  Starts the calls together, returns the value of the first one to finish, and cancels the others.
std.task.BlockOn  pub enum BlockOn[T]  How `std.task.block_on` ended: `Completed` with the value, or `Cancelled` or `Abandoned` when the work was cancelled and its cleanup finished or was cut short.
std.task.block_on  pub fn block_on[T](s: Suspend[T]) -> BlockOn[T]  Runs a waiting call to the end from code that does not wait, such as a plain `fn`, and returns how it ended.
std.task.CleanupEnd  pub enum CleanupEnd  How a cancelled job's cleanup ended: `Finished` when it ran to the end, `Abandoned` when part of it was cut short.
std.task.Backoff  pub struct Backoff  How `std.task.retry` paces its tries: how many, the first wait, how fast the wait grows, and its largest value.
std.task.TimedOut  pub struct TimedOut  The error that a deadline returns: `limit` is the deadline that passed and `cleanup` says how the cancelled work's cleanup ended.
std.task.TimeLimit  pub struct TimeLimit  A deadline policy made by `std.task.timeout` or `std.task.with_timeout`.
std.task.Retry  pub struct Retry  A retry policy made by `std.task.retry`: it runs the work again after any `.Err`, up to the `std.task.Backoff` limits.
std.task.SelectiveRetry  pub struct SelectiveRetry[E, F < FnMut(&E) -> bool = fn(&E) -> bool]  A retry policy that retries only the errors a predicate accepts; `std.task.Retry.when` makes one.
std.task.Fallback  pub struct Fallback[F]  A backup policy made by `std.task.fallback`: when the work returns `.Err`, run the backup instead.
std.task.CircuitOpen  pub struct CircuitOpen  The error a `std.task.guarded` call returns, converted into your error type with `@from`, when the breaker is open and the work was not called.
std.task.Breaker  pub struct Breaker  The counters a circuit breaker keeps: consecutive `failures`, the `limit` at which it opens, and the number of `calls` let through.
std.task.Guard  pub struct Guard  A circuit-breaker policy made by `std.task.guarded`: after `limit` failures in a row it stops calling the work and returns `std.task.CircuitOpen`.
std.task.Hedge  pub struct Hedge  A hedging policy made by `std.task.hedged`: if the work has not finished after the delay, a second copy starts, and the first result wins.
std.task.retry  pub fn retry(backoff: Backoff) -> Retry  Makes a policy that runs the work again after an `.Err`, waiting as `backoff` says.
std.task.timeout  pub fn timeout(limit: Duration, cleanup: Duration? = .None) -> TimeLimit  Makes a policy that gives up when `limit` passes, returning `.Err(TimedOut)`.
std.task.with_timeout  pub fn with_timeout[I](limit: Duration, inner: I, cleanup: Duration? = .None) -> (I, TimeLimit)  Adds a deadline around another policy, so the limit covers the whole of it.
std.task.fallback  pub fn fallback[T, E, $ S, F < Fn() -> Suspend[Result[T, E]] $ S & 'static, I]( other: F, inner: I, ) -> (I, Fallback[F])  Adds a backup: when the work returns `.Err`, call `other` and return its result.
std.task.guarded  pub fn guarded(state: *mut Breaker) -> Guard  Makes a circuit breaker around the work, using `state` to remember failures between calls.
std.task.hedged  pub fn hedged(delay: Duration) -> Hedge  Makes a policy that starts a second copy of the work when the first has not finished after `delay`; whichever finishes first wins.
std.task.map_join  pub fn map_join![T < 'static, U < 'static, F < Copy & Fn(T) -> Suspend[U] $ R, $ R]( items: List[T], limit: usize, work: F, ) -> List[U] $ R  Calls `work` on every item, with at most `limit` waiting at the same time, and returns the results in the order of the items.
std.task.Sender  pub struct Sender[T < 'static]  The sending end of a channel; copies send into the same channel.
std.task.Receiver  pub struct Receiver[T < 'static]  The receiving end of a channel; copies receive from the same channel.
std.task.channel  pub fn channel[T < Copy & 'static](capacity: usize) -> (Sender[T], Receiver[T])  Makes a channel that holds at most `capacity` values, and returns its sending and receiving ends.
std.task.Suspend  impl[T] Suspend[T]
