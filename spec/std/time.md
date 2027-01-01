# Time

Status: standard library specification draft.

This chapter defines the part of `std.time` that `lib/std` writes in
ordinary hd over the language tier:

- the `Duration` type, its public API, its arithmetic, and its `Display`
  text;
- the duration constructors `ms`, `s`, `minutes`, and `h`;
- `impl Parse for Duration`, which reads Go-style duration text, and `impl Parse for Timestamp`, which reads RFC 3339 text;
- the host capability trait `Clock`, the `Timestamp` and `Instant` types
  it returns, and the helpers `now`, `monotonic`, `elapsed`, and `sleep!`;
- `ManualClock`, the deterministic `Clock` provider;
- the UTC `Date` and fixed-offset `DateTime` of a `Timestamp`, RFC 3339
  and ISO 8601 text, strftime layouts, and time parse errors;
- the conversion of a `DateTime` to another fixed offset, and its calendar
  arithmetic;
- the ordinal, weekday, and ISO week of a `Date`;
- the serialization opt-in of `Duration`, `Timestamp`, `Instant`, and `Date`.

The language tier keeps the suffix mechanism
([Literal Suffixes](../lang/05-expressions.md#literal-suffixes)):

| Item | Why it stays in the language tier |
| --- | --- |
| `@num_suffix`, `std.ops.NumSuffix` | the compiler recognizes the marker by its qualified name |
| a suffixed literal as a call | [`expr.suffix.user-call`](../lang/05-expressions.md#r-expr.suffix.user-call), a language rule, turns `250ms` into `ms(250)` |
| suffix name lookup and typing | [Literal Suffix Names](../lang/03-names-and-scopes.md#literal-suffix-names) and [Suffixed Literals](../lang/04-type-system.md#suffixed-literals) hold for every suffix |
| `Duration?` in the test signature | `it` names it as its `timeout` type ([Test Cases](../lang/10-modules.md#test-cases)); the stdlib-tier `it_each`, `it_prop`, and `it_prop_with` name it too |

A duration literal such as `250ms` calls its suffix function, as
[Duration Literals](../lang/04-type-system.md#duration-literals) describes.
The constructors and the `timeout` option's behavior are described here:
[Test Timeout](testing.md#test-timeout).

## Duration

1. r[std-time.duration.nanosecond-storage] A `std.time.Duration` holds a nonnegative `i64` count of nanoseconds, at most `9223372036854775807ns` (about 292 years).
2. r[std-time.duration.non-negative] A `Duration` is never negative: no call builds one below zero, and `Duration` holds zero milliseconds at the least. It is modeled on Rust's `std::time::Duration`.
3. r[std-time.duration.api-checked] The public API of `Duration` is `Duration::milliseconds(n: i64)`, `Duration::seconds(n: i64)`, `d.as_milliseconds() -> i64`, `d.checked_sub(rhs: Duration) -> Duration?`, and `d.saturating_sub(rhs: Duration) -> Duration`, with the additional methods in [Checked Arithmetic And Scaling](#checked-arithmetic-and-scaling) and [Floating-point Seconds](#floating-point-seconds).
4. r[std-time.duration.negative-count] `Duration::milliseconds(n)` and `Duration::seconds(n)` with a negative `n` panic at run time, in every build. Panic: `explicit-panic`.
5. r[std-time.duration.constructor-overflow] A unit constructor whose nanoseconds exceed `i64::MAX` panics in every build, including `Duration::seconds(9223372037)`. Panic: `integer-overflow`.
6. r[std-time.duration.no-neg] `Duration` does not implement `std.ops.Neg`, so `-5s`, which is `-(5s)`, is rejected by the type check: `type-mismatch`.
7. r[std-time.duration.constructors] `std.time` declares `Duration` and the constructors `ms`, `s`, `minutes`, and `h`, which ordinary calls import, as in `use std.time.{Duration, s}`.
8. r[std-time.duration.eq-ord.nanoseconds] `Duration` implements `Eq` and `Ord`, which compare its nanoseconds.
9. r[std-time.duration.value.nanoseconds] `Duration` is a struct, a value with private fields, so copying one copies its nanoseconds.

10. r[std-time.duration.from-micros] `Duration::from_micros(count: i64)` constructs that many microseconds, panicking on a negative count or nanosecond overflow.
11. r[std-time.duration.from-nanos] `Duration::from_nanos(count: i64)` constructs that many nanoseconds, panicking on a negative count.
12. r[std-time.duration.small-constructor-panics] Negative microsecond or nanosecond counts panic with `explicit-panic`; microsecond overflow panics with `integer-overflow`, in every build.
13. r[std-time.duration.as-milliseconds] `Duration.as_milliseconds() -> i64` returns whole milliseconds, discarding a smaller fraction.
14. r[std-time.duration.as-micros] `Duration.as_micros() -> i64` returns whole microseconds, discarding a smaller fraction.
15. r[std-time.duration.as-nanos] `Duration.as_nanos() -> i64` returns its complete nanosecond count.
16. r[std-time.duration.subsec] `subsec_millis`, `subsec_micros`, and `subsec_nanos` return `u32` whole units within the duration’s final second.
17. r[std-time.duration.is-zero] `Duration.is_zero() -> bool` is true exactly for zero nanoseconds.

```text complete std/time/duration/duration-sub.hd|std/time/duration-suffixes/literal-suffix-duration.hd
use std.time.{Duration, s}

fn remaining(limit: Duration, used: Duration) -> Duration:
    limit.saturating_sub(used)  # zero when used is the longer
```

> **Why.** A wait, a timeout, or a backoff can then never be negative, so
> `sleep!` needs no rule for one. A signed difference is a question of
> order, which `checked_sub` and `since` answer with an absent value or
> zero, as Rust's `Duration` and `Instant` do.

### Duration Arithmetic

Durations add and subtract, and a duration moves a timestamp:

```text complete std/time/duration/duration-arithmetic.hd
use std.time.{Duration, Timestamp, ms, s}

fn total(first: Duration, second: Duration) -> Duration:
    first + second - 500ms

fn later(start: Timestamp) -> Timestamp:
    start + 2s
```

1. r[std-time.duration.add.nanoseconds] `Duration` implements `std.ops.Add` with `Out = Duration`. `a + b` holds the sum of the nanoseconds of `a` and `b`.
2. r[std-time.duration.sub-difference.nanoseconds] `Duration` implements `std.ops.Sub` with `Out = Duration`. When `a` is not shorter than `b`, `a - b` holds the nanoseconds of `a` minus those of `b`.
3. r[std-time.duration.sub.underflow] `a - b` with `a` shorter than `b` panics at run time, in every build. Panic: `explicit-panic`.
4. r[std-time.duration.checked-sub] `a.checked_sub(b)` is `.Some(a - b)` when `a` is not shorter than `b`, and `.None` otherwise. It never panics.
5. r[std-time.duration.saturating-sub] `a.saturating_sub(b)` is `a - b` when `a` is not shorter than `b`, and zero otherwise. It never panics.
6. r[std-time.duration.add-overflow.nanoseconds] A sum that does not fit in `i64` nanoseconds panics at run time, in every build. Panic: `integer-overflow`.
7. r[std-time.timestamp.add-nanoseconds] `Timestamp + Duration` shifts the point forward by the full nanosecond duration, returning `Timestamp`.
8. r[std-time.timestamp.add.seconds-overflow] A timestamp addition whose normalized seconds exceed `i64` panics in every build. Panic: `integer-overflow`.

> **Note.** `Timestamp` has no `Sub`: `t.since(earlier)` is the duration
> between two timestamps, by
> [`std-time.timestamp.since-nanoseconds`](#r-std-time.timestamp.since-nanoseconds).

### Duration Display

A duration displays as Go's `time.Duration` does, with hd's unit names.
That is hours, minutes, and seconds, as in `1h2min3.5s`, or smaller units
under one second, as in `500ms`, `1.5µs`, and `7ns`:

```text complete std/time/duration/duration-display.hd
use std.time.{Duration, minutes, s}

fn waited() -> string:
    "waited ${90s}, then ${60minutes}"  # "waited 1min30s, then 1h0min0s"
```

1. r[std-time.duration.text.nanosecond-units] `Duration` implements Go-style `Display`, using `h`, `min`, `s`, `ms`, `µs`, and `ns`.
2. r[std-time.duration.text.components] A duration of one second or more displays as components. Each is a whole count followed by its unit with no space: hours `h`, then minutes `min`, then seconds `s`.
3. r[std-time.duration.text.first] The first component is the largest unit whose count is not zero.
4. r[std-time.duration.text.lower] Every component after the first is written down to `s`, even when its count is zero, as in `1h0min5s` and `1min0s`.
5. r[std-time.duration.text.fraction.nanoseconds] The seconds component carries the remaining nanoseconds as a decimal fraction without trailing zeros, as in `3.5s` and `1.005s`. Whole seconds have no point.
6. r[std-time.duration.text.subsecond-precision] A positive duration below one second uses `ms`, `µs`, or `ns`, choosing the largest unit with a nonzero whole count.
7. r[std-time.duration.text.zero] A zero duration displays as `0s`.
8. r[std-time.duration.text.nanosecond-max] The longest duration displays as `2562047h47min16.854775807s`; displaying a duration never overflows.

| Milliseconds | Text |
| --- | --- |
| `0` | `0s` |
| `500` | `500ms` |
| `1500` | `1.5s` |
| `1005` | `1.005s` |
| `2000` | `2s` |
| `60000` | `1min0s` |
| `90000` | `1min30s` |
| `3600000` | `1h0min0s` |
| `3605000` | `1h0min5s` |
| `3723500` | `1h2min3.5s` |

> **Why.** Go's text is the most widely read duration format, so a log
> line needs no explanation. Writing every component below the first, as
> Go writes `1h0m0s`, keeps one spelling per duration and a shape that
> depends only on its largest unit.

### Duration Parsing

`impl Parse for Duration` reads the text form of Go's `time.ParseDuration`, so `"1h30m".parse::[Duration]()` calls it:

```text complete std/time/duration/duration-parse.hd
use std.time.{Duration, ParseTimeError}

fn timeout_of(text: string) -> Result[Duration, ParseTimeError]:
    text.parse::[Duration]()  # "1h30m" is 5400000 milliseconds
```

The text is an optional `+`, then one or more components. A component
is a number and a unit:

| Part | Form |
| --- | --- |
| sign | `+`, optional, once at the start |
| number | one or more digits, then optionally `.` and one or more digits |
| unit | `h`, `min`, `m`, `s`, `ms`, `us`, `µs`, `μs`, or `ns` |

1. r[std-time.duration.parse] `std.time` declares `impl Parse for Duration` with `type Error = ParseTimeError`, and no inherent parse function. `text.parse::[Duration]()` returns `.Ok` of the duration that `text` names, or `.Err` of the first error.
2. r[std-time.duration.parse.text-grammar] `text` must hold the optional `+`, then one or more components, each with the parts above in order, and nothing else. No space is allowed anywhere.
3. r[std-time.duration.parse.units] `h` is 3600 seconds. `min` and `m` are 60 seconds. `s` is one second, and `ms` is a millisecond. `us`, `µs` (U+00B5), and `μs` (U+03BC) are a microsecond. `ns` is a nanosecond.
4. r[std-time.duration.parse.components-sum] The duration is the sum of its components. A component's value is its number times its unit, with the fraction exact.
5. r[std-time.duration.parse.whole-nanoseconds] A component not equal to whole nanoseconds gives `Inexact`; nothing is rounded, so `0.5ns` fails and `1.5ms` succeeds.
6. r[std-time.duration.parse.zero-text] The text `0`, with an optional `+` and no unit, is the zero duration. No other number is valid without a unit.
7. r[std-time.duration.parse.nanosecond-range] A component or running total exceeding `i64::MAX` nanoseconds gives `OutOfRange`; `9223372036854775807ns` is in range.
8. r[std-time.duration.parse.no-sign] A `-` is not a duration character: no duration is negative, so `-5s` gives `InvalidCharacter` at 0, as does `-0`.
9. r[std-time.duration.parse.round-trip] For every duration `d`, `d.to_string().parse::[Duration]()` is `.Ok(d)`.
10. r[std-time.duration.parse.no-panic] The `Parse` impl of `Duration` never panics.

| Text | `parse` gives the milliseconds |
| --- | --- |
| `1h30m` | `5400000` |
| `1h0min5s` | `3605000` |
| `250ms` | `250` |
| `1.5s` | `1500` |
| `1.5h` | `5400000` |
| `2000us` | `2` |
| `0` | `0` |

> **Why.** Go's text is what config files and flags already hold. `min`
> is accepted next to Go's `m` so that the text `Display` writes parses
> back. A unit finer than the resolution is allowed when the value is
> whole, and rejected otherwise, so a duration never changes silently.

#### Duration Parse Errors

A failed duration parse reports a [`ParseTimeError`](#time-parse-errors),
the one error type of all time text, at a byte position.

```hd complete
use std.text.Parse
use std.time.Duration

fn missing_unit() -> bool:
    Duration::parse("30").is_err()  # MissingUnit at byte 2
```

1. r[std-time.duration.parse-error.too-short] Text that ends where a number is needed gives `TooShort` at the text's length. That is empty text, a `+` alone, or a `.` with no digit after it.
2. r[std-time.duration.parse-error.invalid-character] A character that is not a digit, where a number must start, gives `InvalidCharacter` at that character, as does a non-digit after a `.`. So a `-` gives it at its own position.
3. r[std-time.duration.parse-error.missing-unit] A number that is followed by the end of the text, or by a `.`, gives `MissingUnit` at the end of the number.
4. r[std-time.duration.parse-error.unknown-unit] The characters after a number, up to the next digit or `.`, that are not a unit give `UnknownUnit` at their start.
5. r[std-time.duration.parse-error.range-position] `Inexact` and `OutOfRange` are at the first digit of the component.
6. r[std-time.duration.parse-error.order] The text is read from the left, one component at a time. In a component the number and unit errors come first, then `OutOfRange`, then `Inexact`, and the first error wins.

| Text | `parse` gives |
| --- | --- |
| `""` | `.Err(TooShort(0))` |
| `"+"` | `.Err(TooShort(1))` |
| `"-5s"` | `.Err(InvalidCharacter(0))` |
| `"1"` | `.Err(MissingUnit(1))` |
| `"1x"` | `.Err(UnknownUnit(1))` |
| `"1 s"` | `.Err(UnknownUnit(1))` |
| `".5s"` | `.Err(InvalidCharacter(0))` |
| `"1.5ms"` | `.Err(Inexact(0))` |
| `"1h2.5ms"` | `.Err(Inexact(2))` |
| `"9223372036854775808ms"` | `.Err(OutOfRange(0))` |

## Duration Suffixes

The standard library declares these duration constructors in `std.time`:

| Rule | Constructor | Meaning |
| --- | --- | --- |
| r[std-time.suffix.std.ms] Milliseconds | `ms` | `Duration` of that many milliseconds |
| r[std-time.suffix.std.s] Seconds | `s` | `Duration` of that many seconds |
| r[std-time.suffix.std.minutes-suffix] Minutes | `minutes` | `Duration` of that many minutes, as in `90minutes` |
| r[std-time.suffix.std.h] Hours | `h` | `Duration` of that many hours |

1. r[std-time.suffix.std.marked] Each constructor is a suffix function that takes one `i64` and returns the standard `std.time.Duration`, so `250ms` calls `ms(250)`.
2. r[std-time.suffix.std.four-constructors] These four are the only standard duration constructors corresponding to literal units. `std` declares no `ns`, `us`, `m`, `d`, byte-size, or string suffix.
3. r[std-time.suffix.std.use] None is a prelude name; a call or a suffixed literal imports them, as in `use std.time.{ms, s}`.
4. r[std-time.suffix.std.nanosecond-overflow] A standard suffix call exceeding `i64::MAX` nanoseconds panics in every build, including `h(2562048)`. Panic: `integer-overflow`.

```text complete std/time/duration-suffixes/literal-suffix-duration.hd
use std.time.{Duration, ms, s}

enum Tier(limit: Duration):
    Fast -> Tier(limit=250ms)
    Slow -> Tier(limit=5s)
```

> **Why.** Every duration suffix returns `Duration`, so `5s` and `250ms`
> have one type and mix freely.

See also: [Literal Suffixes](../lang/05-expressions.md#literal-suffixes),
[Test Timeout](testing.md#test-timeout).

## Clock

`Clock` is the host capability trait that reads time and waits:

```text type-fragment
pub trait Clock:
    fn now(&self) -> Timestamp
    fn monotonic(&self) -> Instant
    fn sleep!(&mut self, duration: Duration) -> void
```

1. r[std-time.clock.decl-ref] `std.time` declares the host capability trait `Clock` with the methods above. Code imports it, as in `use std.time.Clock`.
2. r[std-time.clock.now] `now` returns the current wall-clock time as a `Timestamp`.
3. r[std-time.clock.monotonic] `monotonic` returns the current reading of a clock that never goes backwards, as an `Instant`.
4. r[std-time.clock.sleep] `sleep!(duration)` completes once `duration` has passed on the clock.
5. r[std-time.clock.sleep.zero] `sleep!` with a zero `duration` completes without waiting.
6. r[std-time.clock.plain-reads] `now` and `monotonic` are plain calls. Only `sleep!` suspends.
7. r[std-time.clock.mut-ref.reference-values] `sleep!` takes `&mut self`, so `Clock` is a mutable requirement trait, `$.use(Clock)` is a `&mut dyn Clock` by [`req.ref.use.reference-values`](../lang/11-requirements-and-suspension.md#r-req.ref.use.reference-values), and a provider may advance its own time.

> **Why.** A clock read is a value from the host, as an environment read
> is, so it needs no driver. Replay records it at the boundary either
> way. Waiting is the one operation that suspends.

### Timestamps And Instants

1. r[std-time.timestamp.normalized-parts] `Timestamp` privately stores signed `i64` Unix seconds and `u32` nanoseconds in `0..1000000000`, preserving the full old millisecond domain.
2. r[std-time.timestamp.api-checked] The public API of `Timestamp` is `Timestamp::from_unix_milliseconds(milliseconds: i64)`, `t.unix_milliseconds() -> i64`, `t.since(earlier: Timestamp) -> Duration`, `t.checked_since(earlier: Timestamp) -> Duration?`, the two methods of [Dates](#dates), `date` and `to_rfc3339`, and [checked time-point arithmetic](#checked-time-point-arithmetic). Its fixed-offset conversion is [`to_datetime`](#r-std-time.datetime.to-datetime), and RFC 3339 reading is [`impl Parse for Timestamp`](#parsing-rfc-3339).
3. r[std-time.timestamp.floor-milliseconds] `unix_milliseconds()` floors toward negative infinity; `Timestamp::from_unix_milliseconds(m).unix_milliseconds()` remains `m` for every `i64` value.
4. r[std-time.timestamp.since-nanoseconds] `t.since(earlier)` returns their nanosecond distance, clamping reversed points to zero and distances exceeding `Duration` to its maximum.
5. r[std-time.timestamp.checked-since-nanoseconds] `t.checked_since(earlier)` returns their nanosecond distance, or `.None` for reversed points or distances exceeding `Duration`.
6. r[std-time.instant.normalized-parts] `Instant` privately stores signed `i64` seconds from the provider’s origin and `u32` nanoseconds in `0..1000000000`.
7. r[std-time.instant.api-checked] The public API of `Instant` is `Instant::from_milliseconds(milliseconds: i64)`, `i.as_milliseconds() -> i64`, `i.since(earlier: Instant) -> Duration`, `i.checked_since(earlier: Instant) -> Duration?`, and [checked time-point arithmetic](#checked-time-point-arithmetic).
8. r[std-time.instant.since] `i.since(earlier)` measures the time from `earlier` to `i` under [`std-time.timestamp.since-nanoseconds`](#r-std-time.timestamp.since-nanoseconds). A later `earlier` gives zero. An interval too large to fit gives the longest duration.
9. r[std-time.instant.checked-since] `i.checked_since(earlier)` is `.Some` of that time, and `.None` in the cases of [`std-time.timestamp.checked-since-nanoseconds`](#r-std-time.timestamp.checked-since-nanoseconds).
10. r[std-time.instant.floor-milliseconds] `as_milliseconds()` floors toward negative infinity; `Instant::from_milliseconds(m).as_milliseconds()` remains `m` for every `i64` value.
11. r[std-time.time.eq-ord] `Timestamp` and `Instant` implement `Eq` and `Ord`, which order them by time.
12. r[std-time.timestamp.display] `Timestamp` implements `Display`, and its text is `t.to_rfc3339()`. `Instant` does not implement `Display`.
13. r[std-time.time.import] Code imports both, as in `use std.time.{Instant, Timestamp}`.
14. r[std-time.time.copy-parts] Copying a `Timestamp` or `Instant` copies its normalized seconds and nanoseconds.

```text complete std/time/clock/time-unix-milliseconds.hd
use std.time.{Instant, Timestamp}

fn epoch() -> Timestamp:
    Timestamp::from_unix_milliseconds(0)   # displays as 1970-01-01T00:00:00Z

fn same_milliseconds(m: i64) -> bool:
    Timestamp::from_unix_milliseconds(m).unix_milliseconds() == m && Instant::from_milliseconds(m).as_milliseconds() == m
```

### Clock Helpers

```text complete std/time/clock/clock-helpers.hd
use std.time.{Clock, Duration, Timestamp, now, sleep}

fn wait_and_stamp!(pause: Duration) -> Timestamp $ Clock:
    sleep!(pause)
    now()
```

```text complete std/time/clock/clock-elapsed.hd
use std.time.{Clock, Duration, elapsed, monotonic}

fn timed_sum() -> Duration $ Clock:
    start := monotonic()
    let total = 0
    for i in 0..1000:
        total = total + i
    elapsed(start)
```

1. r[std-time.helper.now] `std.time` declares `pub fn now() -> Timestamp $ Clock`, which returns `now()` of the `Clock` provider that covers the call.
2. r[std-time.helper.sleep] `std.time` declares `pub fn sleep!(duration: Duration) -> void $ Clock`, which calls `sleep!(duration)` on that provider.
3. r[std-time.helper.monotonic] `std.time` declares `pub fn monotonic() -> Instant $ Clock`, which returns `monotonic()` of the `Clock` provider that covers the call.
4. r[std-time.helper.elapsed] `std.time` declares `pub fn elapsed(since: Instant) -> Duration $ Clock`, which returns `monotonic().since(since)`: the time from `since` to the provider's monotonic reading now.
5. r[std-time.helper.elapsed.virtual] Under a `ManualClock`, `elapsed(start)` is the virtual time that passed since `start` was read. Concurrent sleeps overlap in it, by [`std-time.manual.sleep.idle`](#r-std-time.manual.sleep.idle).

> **Why.** Timing a block is two lines, as Go's `time.Since` and Rust's
> `Instant::elapsed` make it. The helpers take the provider from the
> requirement row, so the `Clock` trait is unchanged and a test times a
> block in virtual time.

### Manual Clock

`ManualClock` is the deterministic `Clock` provider. Its virtual time
moves only when every task is waiting: then it jumps to the earliest
deadline of a pending sleep. Concurrent sleeps overlap, so two 1 s sleeps
under `join!` take 1 s:

```text complete std/time/clock/manual-clock.hd|std/time/clock/manual-clock-join-overlap.hd|std/time/clock/manual-clock-race-overlap.hd
use std.task.{join, race}
use std.time.{Clock, ManualClock, Timestamp, s, sleep}

fn wait_twice!() -> Timestamp $ Clock:
    let mut clock = $.use(Clock)
    clock.sleep!(2s)
    clock.sleep!(3s)
    clock.now()

fn nap!(seconds: i64) -> i64 $ Clock:
    sleep!(s(seconds))
    seconds

tests:
    use std.testing.assert

    it("sleeps in virtual time"):
        clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
        $.with(Clock=clock):
            assert(wait_twice!() == Timestamp::from_unix_milliseconds(5000), reason="five virtual seconds")

    it("overlaps concurrent sleeps"):
        clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
        $.with(Clock=clock):
            _ := join!(nap(1), nap(1))
            assert(clock.now() == Timestamp::from_unix_milliseconds(1000), reason="one second, not two")
            assert(race!(nap(3), nap(1)) == 1, reason="the earlier deadline wins")
            assert(clock.now() == Timestamp::from_unix_milliseconds(2000), reason="one more second")
```

1. r[std-time.manual.decl-ref] `std.time` declares the struct `ManualClock`, which implements `Clock`, with private fields. Code imports it, as in `use std.time.ManualClock`. Its `sleep!` takes `&mut self`, as the trait's does, so a `ManualClock` serves as a provider through a reference to it.
2. r[std-time.manual.state.pending] A `ManualClock`'s state is its current time, a `Timestamp`, and its pending sleeps, each with a deadline.
3. r[std-time.manual.new-ref] `ManualClock::new(start: Timestamp) -> *mut ManualClock` creates a new clock set to `start`. A provider installed from the reference and all its copies share that clock. Sleeping through the provider advances the caller's clock.
4. r[std-time.manual.now] `now` returns the current time.
5. r[std-time.manual.monotonic-nanoseconds] `ManualClock.monotonic()` returns its current time’s seconds and nanoseconds as an `Instant`, without millisecond truncation.
6. r[std-time.manual.sleep.deadline] `sleep!(duration)` has the deadline of the current time plus `duration`. It is pending until the current time reaches its deadline, and then it completes.
7. r[std-time.manual.sleep.seconds-overflow] A manual sleep deadline whose normalized seconds overflow `i64` panics in every build. Panic: `integer-overflow`.
8. r[std-time.manual.sleep.zero] A zero `duration` leaves the current time unchanged.
9. r[std-time.manual.sleep.idle] When every task is waiting, time jumps to the earliest pending sleep deadline on the clock. Every sleep whose deadline is reached completes. A task awaiting a host operation counts as waiting.
10. r[std-time.manual.sleep.idle.nested] Inside `block_on`, all tasks count as waiting when nothing polled by the drive can run. This includes outside tasks blocked until the drive returns. A sleep inside `block_on` therefore completes even if a blocked outer task sleeps on the same clock.
11. r[std-time.manual.sleep.overlap] Concurrent sleeps on one clock overlap. Under `join!`, two one-second sleeps finish together after one virtual second. Under `race!`, the earlier deadline wins.
12. r[std-time.manual.sleep.cancel] A cancelled sleep is no longer pending.
13. r[std-time.manual.reads] `now` and `monotonic` never change the current time.
14. r[std-time.manual.no-host] A `ManualClock` reads nothing from the host's clock.

> **Why.** Virtual time advances automatically when idle, like Tokio's paused clock.
> Timeout and backoff tests need no real delay or extra call.
> Races between sleeps finish as on a real clock.
> To advance time alone, a test calls `sleep!`.
>
> Checking the deadline prevents a future sleep from becoming a past one in a release build.

See also: [Host Capabilities](../cli/command-line.md#host-capabilities),
[Mutable Providers](../lang/11-requirements-and-suspension.md#mutable-providers).

## Dates

A `Date` is a calendar day in UTC, and `t.date()` gives the day that a
timestamp falls on:

1. r[std-time.timestamp.calendar-range] `Timestamp.date()` and `to_datetime(offset)` panic with `integer-overflow` when the resulting year is outside `i32`, in every build.

```text complete std/time/dates/time-date-utc.hd
use std.time.{Date, Timestamp}

fn day_of(millis: i64) -> Date:
    Timestamp::from_unix_milliseconds(millis).date()  # 2000-02-29 for 951782400000
```

`std.time` declares it with three public fields:

```text type-fragment
pub struct Date:
    pub year: i32
    pub month: i32
    pub day: i32
```

1. r[std-time.date.decl-struct] `std.time` declares the struct `Date`, a value with the public fields `year`, `month`, and `day`, each an `i32`. Copying a `Date` copies its fields. Code imports it, as in `use std.time.Date`.
2. r[std-time.date.calendar] A `Date` names a day of the proleptic Gregorian calendar: the Gregorian leap-year rule holds for every year, including years before 1582.
3. r[std-time.date.year] `year` uses astronomical numbering: year 0 is 1 BC, and year -1 is 2 BC.
4. r[std-time.date.fields] `month` counts from 1, January, to 12, and `day` counts from 1.
5. r[std-time.date.of-timestamp] `t.date()` returns the UTC date of the day that contains `t`.
6. r[std-time.date.before-epoch] A timestamp before the epoch belongs to the day that contains it, so the timestamp of `-1` milliseconds falls on 1969-12-31.
7. r[std-time.date.traits] `Date` implements `Eq`, which compares the three fields, `Debug`, [`Display`](#r-std-time.date.display) and [`Parse`](#r-std-time.date.parse).
8. r[std-time.date.utc-only] `std.time` has no local time and no time-zone type. A fixed offset appears only in parsed text, by [`std-time.rfc3339.parse.offset`](#r-std-time.rfc3339.parse.offset).

| Milliseconds | `date()` |
| --- | --- |
| `0` | 1970-01-01 |
| `-1` | 1969-12-31 |
| `951782400000` | 2000-02-29 |
| `-2203891200000` | 1900-03-01 |
| `-12219379200000` | 1582-10-14 |
| `-62167219200000` | 0000-01-01 |

> **Note.** The fields are public, so a literal may hold a day that does
> not exist, such as month 13. Only `date()` and `Date::from_ordinal` promise
> a real day, and the [Date Helpers](#date-helpers) panic on one that does not exist.

> **Why.** The proleptic Gregorian calendar with a year 0 is the one ISO
> 8601 and RFC 3339 use. So a date needs no table of calendar reforms.
> Time zones need a database, and Rust, Kotlin, and Zig keep them out of
> their standard libraries too.

### Broken-down Time

`DateTime` holds calendar fields at a fixed offset, without consulting a host time zone.

```hd complete
use std.time.DateTime

fn local_hour() -> u8:
    DateTime::parse("09:15+0200", "%R%z").unwrap().hour  # 9
```

| Field | Type | Meaning |
| --- | --- | --- |
| `year` | `i32` | astronomical year, including zero |
| `month`, `day` | `u8` | month 1–12 and a valid day of that month |
| `hour`, `minute`, `second` | `u8` | hour 0–23, minute 0–59, second 0–59 |
| `nanosecond` | `u32` | the fractional second, 0–999,999,999 |
| `offset` | `UtcOffset` | seconds east of UTC |
| `zone` | `string?` | an optional zone name, default `.None` |

1. r[std-time.datetime.decl] `std.time` declares `DateTime` with the public fields in the table above, implementing `Eq` and `Debug`.
2. r[std-time.offset.decl] `UtcOffset` has a public `seconds: i32` field and implements `Eq` and `Debug`.
3. r[std-time.offset.from-seconds] `UtcOffset::from_seconds(seconds: i32) -> Result[UtcOffset, TimeError]` accepts −86,399 through 86,399, returning `InvalidField("offset")` otherwise.
4. r[std-time.datetime.calendar] `DateTime` uses the proleptic Gregorian calendar and astronomical years of [Dates](#dates).
5. r[std-time.datetime.to-datetime] `Timestamp.to_datetime(offset: UtcOffset) -> DateTime` splits the timestamp at that fixed offset, setting `zone` to `.None`.
6. r[std-time.datetime.nanosecond-parts] Converting a `Timestamp` to `DateTime` preserves its nanosecond fraction.
7. r[std-time.datetime.to-timestamp] `DateTime.to_timestamp() -> Result[Timestamp, TimeError]` applies its offset and checks every component before conversion, without normalizing invalid fields.
8. r[std-time.datetime.timestamp-seconds-range] Every valid `DateTime` converts within the timestamp’s signed `i64` seconds range, including both endpoints of its `i32` year range.
9. r[std-time.weekday.decl] `Weekday` declares `Monday`, `Tuesday`, `Wednesday`, `Thursday`, `Friday`, `Saturday`, and `Sunday`, in that order, implementing `Eq` and `Debug`.
10. r[std-time.datetime.weekday] `DateTime.weekday() -> Weekday` computes its calendar date's weekday.
11. r[std-time.datetime.day-of-year] `DateTime.day_of_year() -> u16` returns the date's ordinal day, from 1 through 366.
12. r[std-time.time-error.decl] `TimeError` implements `Eq`, `Debug`, `Display`, and `Error`, with `InvalidField(field: string)`, `OutOfRange`, and `Other(message: string)`.
13. r[std-time.datetime.invalid-field] An invalid month, day, hour, minute, second, nanosecond, or offset returns `InvalidField` naming that field during timestamp conversion.

14. r[std-time.offset.utc] `UtcOffset::utc() -> UtcOffset` returns the zero offset.
15. r[std-time.datetime.fraction-retained] Parsing `%f` keeps all its one through six microsecond digits in `DateTime.nanosecond`, padding the fraction on the right.
16. r[std-time.datetime.timestamp-fraction] `DateTime.to_timestamp()` preserves its complete nanosecond fraction, including times before the epoch.
17. r[std-time.datetime.microsecond-digits] `%f` prints six microsecond digits, discarding only `DateTime.nanosecond`’s final three digits.
18. r[std-time.time-error.general-range-text] `TimeError.OutOfRange` displays `the value is outside the supported range`, including calendar results whose year lies outside `i32`.

| DateTime text parsed with `%F %T.%f` at UTC | `to_timestamp().unix_milliseconds()` |
| --- | ---: |
| `1970-01-01 00:00:00.123456` | `123` |
| `1969-12-31 23:59:59.999999` | `-1` |

> **Why.** Fixed-offset values keep calendar code deterministic and ordinary hd.
> Calendar fields do not require a host clock or an implicit local zone.

### Parsing Layouts

```hd complete
use std.time.DateTime

fn leap_day() -> DateTime:
    DateTime::parse("2024-02-29", "%F").unwrap()
```

1. r[std-time.datetime.parse] `DateTime::parse(text: string, layout: string) -> Result[DateTime, ParseTimeError]` reads the directives of [Layouts](#layouts).
2. r[std-time.datetime.parse-defaults] Missing fields default to 1900-01-01 at midnight, with offset zero, nanosecond zero, and no zone name.
3. r[std-time.datetime.parse-offset] `%z` accepts `Z`, `±HHMM[SS]`, or `±HH:MM[:SS]`, setting the fixed offset; every numeric offset component has exactly two digits.
4. r[std-time.datetime.parse-zone] `%Z` accepts `UTC`, `GMT`, or `Z`, case-insensitively, storing the consumed spelling in `zone`.
5. r[std-time.datetime.parse-names] Month, weekday, and AM/PM names are matched case-insensitively against the fixed English tables.
6. r[std-time.datetime.parse-short-year] A `%y` or `%g` without a century maps 00–68 to 2000–2068 and 69–99 to 1969–1999.
7. r[std-time.datetime.parse-composites] Composite directives expand to the primitive layouts in the directive table.
8. r[std-time.datetime.parse-layout-error] An invalid layout returns `ParseTimeError.Other` naming its directive and layout byte position.
9. r[std-time.datetime.parse-complete] Parsing consumes the complete input; trailing unmatched bytes are errors.
10. r[std-time.datetime.parse-week-fields] `%j` resolves an ordinal date. A weekday with `%U` or `%W` resolves a week date. A weekday with `%V` and either `%G` or `%g` resolves an ISO week date.
11. r[std-time.datetime.parse-iso-complete] An ISO week requires its ISO year and weekday; an invalid ISO week or incomplete ISO combination is an error.
12. r[std-time.datetime.parse-year-width] Adjacent to another numeric directive, a year reads at most four digits and a century at most two. Delimited years accept expanded signed or unsigned text.

### RFC 3339 Text

`to_rfc3339` writes a timestamp as RFC 3339 text in UTC:

```text complete std/time/dates/time-rfc3339-text.hd
use std.time.Timestamp

fn stamp(millis: i64) -> string:
    Timestamp::from_unix_milliseconds(millis).to_rfc3339()  # "2023-11-14T22:13:20.500Z" for 1700000000500
```

The text is `YYYY-MM-DDThh:mm:ss`, an optional fractional second, then `Z`:

| Part | Text |
| --- | --- |
| `YYYY` | the year of `t.date()` |
| `MM`, `DD` | the month and day of `t.date()`, two digits each |
| `T` | the letter `T` |
| `hh`, `mm`, `ss` | the UTC hour `00` to `23`, minute `00` to `59`, and second `00` to `59`, two digits each |
| `.fff` | an optional point and three, six, or nine fraction digits |
| `Z` | the letter `Z` |

1. r[std-time.rfc3339.text] `t.to_rfc3339()` returns the text of `t` in UTC with the parts in the table above, in order, and nothing else.
2. r[std-time.rfc3339.text.nanosecond-fraction] A fractional second uses three, six, or nine digits, choosing the shortest width that preserves nanoseconds; zero omits the fraction.
3. r[std-time.rfc3339.text.year] A year from 0 to 9999 has exactly four digits. A later year has all its digits, and a negative year is `-` and at least four digits, as in `-0001`.
4. r[std-time.rfc3339.text.calendar-range] `to_rfc3339()` panics with `integer-overflow` when the calendar year is outside `i32`, in every build.

| Milliseconds | `to_rfc3339()` |
| --- | --- |
| `0` | `1970-01-01T00:00:00Z` |
| `1700000000500` | `2023-11-14T22:13:20.500Z` |
| `1700000000007` | `2023-11-14T22:13:20.007Z` |
| `-1` | `1969-12-31T23:59:59.999Z` |
| `-62198755200000` | `-0001-01-01T00:00:00Z` |
| `253402300800000` | `10000-01-01T00:00:00Z` |

> **Note.** RFC 3339 allows only the years 0000 to 9999. So the text of
> a year outside them is not RFC 3339, and parsing it as a `Timestamp` rejects it.
> Go's `time.Format` writes such a year the same way.

> **Why.** Whole seconds stay short, and a fraction shows every
> nanosecond fraction a `Timestamp` holds, using chrono-style 3/6/9 digit groups.

### ISO 8601 Dates

`to_iso8601` writes a date as the calendar form of ISO 8601:

```text complete std/time/dates/time-iso8601-format.hd
use std.time.Timestamp

fn day_text(millis: i64) -> string:
    Timestamp::from_unix_milliseconds(millis).date().to_iso8601()  # "2023-11-14" for 1700000000500
```

1. r[std-time.date.iso8601] `d.to_iso8601()` returns `YYYY-MM-DD`: the year, the month in two digits, and the day in two digits, joined by `-`.
2. r[std-time.date.iso8601.year] The year is written as [`std-time.rfc3339.text.year`](#r-std-time.rfc3339.text.year) writes it, so `-0001-01-01` is the first day of 2 BC.
3. r[std-time.date.iso8601.fields] The month and day are the fields, padded to two digits. A `Date` literal that holds a day that does not exist is written as it is. `to_iso8601` never panics.
4. r[std-time.date.iso8601.same-date] `t.date().to_iso8601()` is the first ten characters of `t.to_rfc3339()` for a year from 0 to 9999.
5. r[std-time.date.display] `Date` implements `Display`, and `"$d"` is `d.to_iso8601()`.

`impl Parse for Date` reads the same text:

```text complete std/time/dates/time-date-parse.hd
use std.time.{Date, ParseTimeError}

fn due(text: string) -> Result[Date, ParseTimeError]:
    text.parse::[Date]()  # "2026-10-03"
```

1. r[std-time.date.parse] `std.time` declares `impl Parse for Date` with `type Error = ParseTimeError`. `text` must hold the year, month and day of [Parsing RFC 3339](#parsing-rfc-3339), each in its range, and nothing before or after them.
2. r[std-time.date.parse.errors] The errors are those of a timestamp: the first from the left, by [`std-time.parse-error.order`](#r-std-time.parse-error.order). A character after the day gives `InvalidCharacter(10)`.
3. r[std-time.date.parse.round-trip] For every real day `d` whose year is 0 to 9999, `d.to_string().parse::[Date]()` is `.Ok(d)`.
4. r[std-time.date.parse.no-panic] The `Parse` impl of `Date` never panics.

### Layouts

`format` writes a timestamp in UTC by a layout of `%` specifiers, as
`strftime` does:

```text complete std/time/dates/time-iso8601-format.hd
use std.time.Timestamp

fn clock_text(millis: i64) -> string:
    Timestamp::from_unix_milliseconds(millis).format("%Y-%m-%d %H:%M")  # "2023-11-14 22:13"
```

| Specifier | Meaning | At 2015-03-05 23:51:47.123, offset +05:30:15, zone IST |
| --- | --- | --- |
| `%a` | abbreviated weekday name | `Thu` |
| `%A` | full weekday name | `Thursday` |
| `%b` | abbreviated month name | `Mar` |
| `%B` | full month name | `March` |
| `%c` | C-locale date and time | `Thu Mar  5 23:51:47 2015` |
| `%C` | century, using floor division by 100 | `20` |
| `%d` | day 01–31 | `05` |
| `%D` | month/day/two-digit year | `03/05/15` |
| `%e` | day, space-padded to two columns | ` 5` |
| `%F` | year-month-day | `2015-03-05` |
| `%g` | ISO week-year modulo 100, two digits | `15` |
| `%G` | full ISO week-year | `2015` |
| `%h` | same as %b | `Mar` |
| `%H` | hour 00–23 | `23` |
| `%I` | hour 01–12 | `11` |
| `%j` | ordinal day 001–366 | `064` |
| `%k` | hour 0–23, space-padded | `23` |
| `%l` | hour 1–12, space-padded | `11` |
| `%m` | month 01–12 | `03` |
| `%M` | minute 00–59 | `51` |
| `%n` | newline | `\n` |
| `%p` | AM or PM | `PM` |
| `%r` | 12-hour time with AM/PM | `11:51:47 PM` |
| `%R` | 24-hour hour:minute | `23:51` |
| `%s` | whole Unix seconds at the fixed offset | `1425579692` |
| `%S` | second 00–59 | `47` |
| `%t` | tab | `\t` |
| `%T` | 24-hour hour:minute:second | `23:51:47` |
| `%u` | weekday 1–7, Monday first | `4` |
| `%U` | week 00–53, first Sunday starts week 01 | `09` |
| `%V` | ISO week 01–53, week 01 contains January 4 | `10` |
| `%w` | weekday 0–6, Sunday first | `4` |
| `%W` | week 00–53, first Monday starts week 01 | `09` |
| `%x` | same as %D | `03/05/15` |
| `%X` | same as %T | `23:51:47` |
| `%y` | year modulo 100, two digits | `15` |
| `%Y` | full year as RFC 3339 writes it | `2015` |
| `%z` | numeric UTC offset | `+053015` |
| `%Z` | zone name | `IST` |
| `%f` | six microsecond digits | `123000` |
| `%%` | literal percent | `%` |

1. r[std-time.format.strftime] `DateTime.format(layout: string) -> string` replaces the directives in the table with the value’s fixed C-locale text, preserving literal characters.
2. r[std-time.format.utc] `Timestamp.format(layout: string) -> string` formats its UTC DateTime.
3. r[std-time.format.invalid-directive] An unknown directive or final `%` panics, naming the directive and its byte position. Panic: `explicit-panic`.
4. r[std-time.format.c-locale] Names and composite layouts use the fixed English C locale, independently of the host locale.
5. r[std-time.format.zone-name] `%Z` prints `zone` when present, otherwise `UTC` at offset zero and empty text at any other offset.
6. r[std-time.format.offset-seconds] `%z` writes `±HHMM`, adding two seconds digits when the offset has nonzero seconds.
7. r[std-time.format.composites] Composite directives expand to the primitive layouts below.
8. r[std-time.format.unix-seconds] `%s` applies the fixed offset and prints whole seconds since 1970-01-01 00:00 UTC.
9. r[std-time.format.rfc3339.whole-seconds] `t.format("%Y-%m-%dT%H:%M:%SZ")` equals `t.to_rfc3339()` when `t` has no fractional second.

| Composite | Primitive layout |
| --- | --- |
| `%c` | `%a %b %e %H:%M:%S %Y` |
| `%D`, `%x` | `%m/%d/%y` |
| `%F` | `%Y-%m-%d` |
| `%r` | `%I:%M:%S %p` |
| `%R` | `%H:%M` |
| `%T`, `%X` | `%H:%M:%S` |

> **Why.** Dates, times, and an offset cover log lines and file names.
> The specifiers are those of C, Python, and Rust's chrono, which agents
> already write, where Go's reference-date layouts are easy to misspell.
> The fixed locale and explicit offset keep results independent of host settings.

### Parsing RFC 3339

`impl Parse for Timestamp` reads the `date-time` form of RFC 3339,
section 5.6, the text its `Display` writes:

```text complete std/time/dates/time-rfc3339-parse.hd
use std.time.{ParseTimeError, Timestamp}

fn read_stamp(text: string) -> Timestamp?:
    match text.parse::[Timestamp]():  # "2026-10-03T12:34:56.789+05:30"
        .Ok(stamp) => .Some(stamp)
        .Err(_) => .None
```

| Part | Form | Range |
| --- | --- | --- |
| year | four digits | `0000` to `9999` |
| month | `-` and two digits | `01` to `12` |
| day | `-` and two digits | `01` to the last day of the month |
| separator | `T` or `t` | |
| hour | two digits | `00` to `23` |
| minute | `:` and two digits | `00` to `59` |
| second | `:` and two digits | `00` to `59` |
| fraction | optional: `.` and one or more digits | any |
| offset | `Z`, `z`, or `+` or `-`, two hour digits, `:`, and two minute digits | hours `00` to `23`, minutes `00` to `59` |

1. r[std-time.rfc3339.parse] `std.time` declares `impl Parse for Timestamp` with `type Error = ParseTimeError`, and no inherent parse function. `text.parse::[Timestamp]()` returns `.Ok` of the instant that `text` names, or `.Err` of the first error.
2. r[std-time.rfc3339.parse.grammar] `text` must hold the parts in the table above, in order, each in its range, and nothing before or after them.
3. r[std-time.rfc3339.parse.case] The separator may be `T` or `t`, and the UTC offset `Z` or `z`.
4. r[std-time.rfc3339.parse.offset] A numeric offset is the local time's offset from UTC, so the instant is the local time minus the offset. `-00:00` and `+00:00` mean UTC, as `Z` does.
5. r[std-time.rfc3339.parse.nanosecond-fraction] The parser preserves the first nine fraction digits, pads missing digits with zeros, and discards digits after the ninth.
6. r[std-time.rfc3339.parse.leap-day] February 29 is in range only in a leap year: a year divisible by 4, except one divisible by 100 but not by 400.
7. r[std-time.rfc3339.parse.leap-second] Second `60` is out of range.
8. r[std-time.rfc3339.parse.round-trip] For every timestamp `t` whose year is 0 to 9999, `t.to_string().parse::[Timestamp]()` is `.Ok(t)`.
9. r[std-time.rfc3339.parse.no-panic] The `Parse` impl of `Timestamp` never panics.

| Text | Parsed as a `Timestamp`, gives the milliseconds |
| --- | --- |
| `1970-01-01T00:00:00Z` | `0` |
| `2000-02-29t00:00:00z` | `951782400000` |
| `2026-10-03T12:34:56.789+05:30` | `1791011096789` |
| `1999-12-31T23:00:00-02:00` | `946688400000` |
| `1969-12-31T23:59:59.9999999Z` | `-1` |

> **Why.** A `Timestamp` counts Unix seconds and nanoseconds, which have no leap
> seconds, so `:60` has no instant to name; Go's `time.Parse` rejects it
> too. RFC 3339 allows a space for the `T` only in a note, so the parser
> keeps to its grammar.

### Time Parse Errors

One error type serves all time text: RFC 3339 timestamps and duration
text, as well as DateTime layouts. The six positioned errors retain their fields; `Other` carries a message:

```text type-fragment
pub enum ParseTimeError:
    InvalidCharacter(position: usize)
    OutOfRange(position: usize)
    TooShort(position: usize)
    MissingUnit(position: usize)
    UnknownUnit(position: usize)
    Inexact(position: usize)
    Other(message: string)
```

1. r[std-time.parse-error.declared-other] `std.time` declares the enum `ParseTimeError` with the variants above; `Other` carries `message: string`, and every other variant carries `position: usize`. Code imports it, as in `use std.time.ParseTimeError`.
2. r[std-time.parse-error.position-bytes] A time parse error's `position` counts UTF-8 bytes from zero, as [`slice`](../lang/10-modules.md#r-module.string.byte-offsets) does.
3. r[std-time.parse-error.invalid-character] A character that the grammar does not allow at its place gives `InvalidCharacter` at that character. So does a character after a complete timestamp.
4. r[std-time.parse-error.out-of-range] A field whose digits are well formed but whose value is out of its range gives `OutOfRange` at the field's first digit.
5. r[std-time.parse-error.too-short] Text that ends before the timestamp is complete gives `TooShort`, whose `position` is the text's length.
6. r[std-time.parse-error.order] The text is read from the left, and the first error found wins. A field's range is checked as soon as its last digit is read.
7. r[std-time.parse-error.traits] `ParseTimeError` implements `Eq`, `Debug`, `Display`, and `Error`.
8. r[std-time.parse-error.duration-variants] `MissingUnit`, `UnknownUnit`, and `Inexact` come only from duration text, as [Duration Parse Errors](#duration-parse-errors) says. A timestamp parse gives only `InvalidCharacter`, `OutOfRange`, and `TooShort`.

| Text | Parsed as a `Timestamp`, gives |
| --- | --- |
| `""` | `.Err(TooShort(0))` |
| `"2026-10-03"` | `.Err(TooShort(10))` |
| `"2026-10-03 12:00:00Z"` | `.Err(InvalidCharacter(10))` |
| `"2026-10-03T12:00:00+0530"` | `.Err(InvalidCharacter(22))` |
| `"2026-10-03T12:00:00Zx"` | `.Err(InvalidCharacter(20))` |
| `"2026-13-03T12:00:00Z"` | `.Err(OutOfRange(5))` |
| `"1900-02-29T12:00:00Z"` | `.Err(OutOfRange(8))` |
| `"2016-12-31T23:59:60Z"` | `.Err(OutOfRange(17))` |
| `"2026-02-30"` | `.Err(OutOfRange(8))`, not `TooShort` |

See also: [Decode Errors](encoding.md#decode-errors),
[Integer Parsing](num.md#integer-parsing).

## Serialization

`Duration` gives its [serialization opt-in](../lang/14-annotations.md#serialization)
as exact ISO 8601 duration text, `Instant` as whole milliseconds, and
`Timestamp` as RFC 3339 text. A `Date` is its ISO 8601 text:

```text complete std/time/serialization/time-serde-forms.hd
use std.encoding.json.{encode, JsonWriteError}
use std.encoding.{Serialize, Deserialize}
use std.time.{Duration, Timestamp}

@derive(Serialize, Deserialize)
struct Lease:
    holder: string
    granted_at: Timestamp
    term: Duration

fn record(lease: Lease) -> Result[string, JsonWriteError]:
    encode(lease)  # {"holder":"ada","granted_at":"2023-11-14T22:13:20Z","term":"PT30S"}
```

The ISO duration grammar uses ASCII digits and uppercase unit markers:

| Part | Grammar |
| --- | --- |
| Duration | `"PT" hours? minutes? seconds?` |
| Hours | `digits "H"` |
| Minutes | `digits "M"` |
| Seconds | `digits ("." digits)? "S"` |
| Digits | One or more ASCII decimal digits |

1. r[std-time.serde.impls] `Duration`, `Timestamp`, `Instant`, and `Date` each implement `std.encoding.Serialize` and `std.encoding.Deserialize`.
2. r[std-time.serde.duration-iso.write] A `Duration` writes ISO `PT` text using whole hours, remaining minutes, and remaining seconds, marked `H`, `M`, and `S`, in that order.
3. r[std-time.serde.duration-iso.fraction] Writing preserves all nanoseconds in the seconds' decimal fraction, omitting trailing fractional zeros and the decimal point for an integer second.
4. r[std-time.serde.duration-iso.zero] Writing omits zero components, except that a zero duration writes `PT0S`.
5. r[std-time.serde.instant-int-form] An `Instant` writes one `int` holding milliseconds, flooring any submillisecond fraction before writing.
6. r[std-time.serde.text-form.default] By default a `Timestamp` writes one UTC RFC 3339 text after flooring its submillisecond fraction. Whole-millisecond values keep their previous spelling.
7. r[std-time.serde.int-read] An `Instant` or a numeric `Duration` reads one `int` as a millisecond count. It uses the type name, such as `"Duration"`, for `expected`.
8. r[std-time.serde.negative-read] A `Duration` whose number is negative is a decode error naming `Duration`, as one the parser rejects is. No negative `Duration` is built.
9. r[std-time.serde.text-read.default] A `Timestamp` in its default serde form reads one text with `"Timestamp"` as `expected`, and holds what [`Parse` for `Timestamp`](#parsing-rfc-3339) accepts. A text the parser rejects is a decode error naming `Timestamp`.
10. r[std-time.serde.duration-iso.read] A `Duration` reads `PT` followed by at least one grammar component, with `"Duration"` as `expected`.
11. r[std-time.serde.duration-iso.exact] ISO duration text must be unsigned, grammatical, and exactly representable in `0..=i64::MAX` nanoseconds; violations are decode errors naming `Duration`.
12. r[std-time.serde.duration-go.read] A `Duration` also reads text accepted by its [Go-style `Parse`](#duration-parsing); other text is a decode error naming `Duration`.
13. r[std-time.serde.date-text] A `Date` writes the text of [`to_iso8601`](#r-std-time.date.iso8601), and reads the text that [`Parse` for `Date`](#r-std-time.date.parse) accepts, with `"Date"` as `expected`. A text the parser rejects is a decode error naming `Date`.

> **Why.** ISO text preserves every nanosecond when durations cross a
> serialization boundary. Only fixed time units appear; 48 hours writes
> `PT48H`. Existing integer-millisecond and Go-text inputs keep their
> meanings. `Display` and `Parse` retain their Go-style text.

> **Note.** The implementations let a `Clock` provider's `Timestamp` and
> `Instant` cross the host boundary into hd, and `sleep!`'s `Duration`
> cross out, by
> [`module.boundary.in`](../lang/10-modules.md#r-module.boundary.in).

> **Note.** [Scalar-form facts](serde.md#scalar-forms) select a timestamp field
> representation in one serde derivation without changing these defaults.

## Checked Arithmetic And Scaling

The additional operations retain whole, nonnegative nanoseconds.

1. r[std-time.time.millisecond-overflow] A `Timestamp` or `Instant` millisecond accessor exceeding `i64` panics with `integer-overflow`, in every build.

```text complete
use std.time.{Duration, Instant, DateTime}

fn scaled(value: Duration, factor: u32) -> Duration?:
    value.checked_mul(factor)

fn moved(point: Instant, delay: Duration) -> Instant?:
    point.checked_add(delay)

fn earlier(first: DateTime, second: DateTime) -> bool:
    first < second
```

1. r[std-time.duration.checked-add.nanoseconds] `Duration.checked_add(rhs: Duration) -> Duration?` returns the sum, or `.None` when its nanoseconds exceed `i64::MAX`.
2. r[std-time.duration.saturating-add.nanoseconds] `Duration.saturating_add(rhs: Duration) -> Duration` returns the sum, clamped to `i64::MAX` nanoseconds.
3. r[std-time.duration.checked-mul.nanoseconds] `Duration.checked_mul(rhs: u32) -> Duration?` returns the product, or `.None` when its nanoseconds exceed `i64::MAX`.
4. r[std-time.duration.checked-div.nanoseconds] `Duration.checked_div(rhs: u32) -> Duration?` returns the quotient truncated to whole nanoseconds, or `.None` for zero.
5. r[std-time.duration.abs-diff] `Duration.abs_diff(rhs: Duration) -> Duration` returns the nonnegative difference between the longer and shorter durations.
6. r[std-time.duration.scaling.nanoseconds] `Duration * u32`, `u32 * Duration`, and `Duration / u32` return `Duration`; division truncates to whole nanoseconds.
7. r[std-time.duration.mul-overflow.nanoseconds] A scalar multiplication exceeding `i64::MAX` nanoseconds panics in every build. Panic: `integer-overflow`.
8. r[std-time.duration.div-zero] Dividing a duration by a zero scalar panics in every build. Panic: `integer-division-by-zero`.
9. r[std-time.duration.div-duration.nanoseconds] `Duration.div_duration(rhs: Duration) -> f64` divides the nanosecond counts after converting each to `f64`.
10. r[std-time.duration.ratio-zero] Duration ratios follow floating-point division: a positive duration divided by zero yields positive infinity; zero divided by zero yields NaN.

> **Why.** Rust's `Duration` uses `u32` scaling and checked operations.
> hd truncates scalar division to its nanosecond representation.

## Checked Time-point Arithmetic

```hd complete
use std.time.{Duration, Timestamp}

fn later(start: Timestamp, wait: Duration) -> Timestamp?:
    start.checked_add(wait)  # .None on overflow
```

1. r[std-time.timestamp.checked-add.seconds-domain] `Timestamp.checked_add(duration: Duration) -> Timestamp?` adds the full duration, returning `.None` exactly when normalized seconds overflow `i64`.
2. r[std-time.timestamp.checked-sub.seconds-domain] `Timestamp.checked_sub(duration: Duration) -> Timestamp?` subtracts the full duration, returning `.None` exactly when normalized seconds overflow `i64`.
3. r[std-time.instant.checked-add.seconds-domain] `Instant.checked_add(duration: Duration) -> Instant?` adds the full duration, returning `.None` exactly when normalized seconds overflow `i64`.
4. r[std-time.instant.checked-sub.seconds-domain] `Instant.checked_sub(duration: Duration) -> Instant?` subtracts the full duration, returning `.None` exactly when normalized seconds overflow `i64`.
5. r[std-time.instant.duration-operators] `Instant + Duration` and `Instant - Duration` shift the instant by that duration, returning `Instant`.
6. r[std-time.instant.operator-seconds-overflow] An instant shift whose normalized seconds overflow `i64` panics in every build. Panic: `integer-overflow`.

## Hashing And Calendar Order

```hd complete
use std.time.Date

fn earlier(left: Date, right: Date) -> bool:
    left < right  # Compare year, then month, then day
```

1. r[std-time.values.hash] `Duration`, `Instant`, `Timestamp`, `Date`, `DateTime`, `UtcOffset`, and `Weekday` implement `Hash` consistently with their existing equality.
2. r[std-time.date.ord] `Date` implements `PartialOrd` and `Ord`, comparing `(year, month, day)` lexicographically.
3. r[std-time.datetime.ord] `DateTime` implements `PartialOrd` and `Ord`, comparing arithmetic UTC seconds, then nanoseconds, offset seconds, zone, and remaining fields in declaration order.
4. r[std-time.datetime.order-seconds] Arithmetic UTC seconds use the existing Gregorian day formula for the supplied fields, adding the time of day and subtracting the offset.
5. r[std-time.datetime.order-range] Ordering supports the full `i32` year range without timestamp conversion, nanosecond truncation, or field validation.
6. r[std-time.datetime.order-laws] Equal ordering keys correspond exactly to field equality; `partial_cmp` always returns `.Some(cmp)`.
7. r[std-time.datetime.order-malformed] Valid records are chronological; malformed records are ordered consistently but not meaningfully.

> **Why.** Public calendar fields can describe malformed records.
> The arithmetic key and field tie-breakers give every record a total order without a validity split.
> Calendar fractions and runtime time points both retain nanosecond precision.

## Floating-point Seconds

`as_secs_f64` reads a duration as seconds in an `f64`, and `Duration::from_secs_f64` converts seconds in an `f64` to the nearest whole nanoseconds.

```hd complete
use std.time.Duration

fn quarter_second() -> Duration:
    Duration::from_secs_f64(0.25)
```

| `secs` | Result |
| --- | --- |
| `1.5` | 1500 ms |
| `0.0009765625`, exactly 976562.5 ns | 976562 ns, the even neighbour |
| `0.0029296875`, exactly 2929687.5 ns | 2929688 ns, the even neighbour |
| `0.0005` | 500000 ns |
| `-0.0` | 0 ms |
| `-1e-300`, `NaN` | a panic |

1. r[std-time.duration.as-secs-f64.nanoseconds] `Duration.as_secs_f64(self) -> f64` returns seconds, including its nanosecond fraction.
2. r[std-time.duration.as-secs-f64.split-conversion] The result adds `f64` whole seconds to `f64` remaining nanoseconds divided by `1000000000.0`, with ordinary floating-point rounding.
3. r[std-time.duration.from-secs-f64.nanoseconds] `Duration::from_secs_f64(secs: f64) -> Duration` rounds the exact binary value to whole nanoseconds, ties to even.
4. r[std-time.duration.from-secs-f64.rounding] Rounding reads the exact binary value of `secs`, and a value exactly halfway between two counts takes the even count.
5. r[std-time.duration.from-secs-f64.subnanosecond-zero] Both zeros and positive values below half a nanosecond give a zero duration.
6. r[std-time.duration.from-secs-f64.negative] A `secs` below zero panics, including negative infinity and a value that would round to zero. Panic: `explicit-panic`.
7. r[std-time.duration.from-secs-f64.nan] A NaN `secs` panics. Panic: `explicit-panic`.
8. r[std-time.duration.from-secs-f64.nanosecond-overflow] Positive infinity and values whose rounded nanoseconds exceed `i64::MAX` panic. Panic: `integer-overflow`.

> **Why.** Seconds and nanoseconds are converted separately, following Rust’s Duration,
> while the constructor rounds the exact binary input once.
> `from_secs_f64` follows Rust’s exact binary rounding and panic categories.
> Rounding the exact value once, by integer arithmetic on the float's bits, avoids the double rounding of `secs * 1000.0`.

## Offset Conversion

`to_offset` gives the same instant at another fixed offset, and `to_utc` gives it at offset zero.

```text complete std/time/offset-conversion/to-offset.hd
use std.time.{DateTime, TimeError, UtcOffset}

fn in_tokyo(value: DateTime) -> Result[DateTime, TimeError]:
    value.to_offset(UtcOffset::from_seconds(32400)?)  # 2027-01-01T08:30:00+0900 for 2026-12-31T23:30:00Z
```

1. r[std-time.datetime.to-offset] `DateTime.to_offset(offset: UtcOffset) -> Result[DateTime, TimeError]` returns the fields of the same instant at `offset`, keeping `nanosecond`.
2. r[std-time.datetime.to-utc] `DateTime.to_utc() -> Result[DateTime, TimeError]` is `to_offset(UtcOffset::utc())`.
3. r[std-time.datetime.to-offset.zone] The result's `zone` is `.None`, even when `offset` equals the source offset.
4. r[std-time.datetime.to-offset.invalid] An invalid source field returns the `InvalidField` of [`std-time.datetime.invalid-field`](#r-std-time.datetime.invalid-field). An invalid target offset returns `InvalidField("offset")`.
5. r[std-time.datetime.to-offset.range] A result whose year lies outside `i32` returns `TimeError.OutOfRange`.

> **Why.** Without a time-zone database, a zone name describes only the source offset, so a converted value drops it.
> Rust's chrono `with_timezone` and Python's `astimezone` keep the instant the same way.

## Calendar Arithmetic

`add_days` and `add_months` move a `DateTime`'s local calendar date, and `days_until` counts the calendar days between two dates.

```text complete std/time/calendar-arithmetic/add-and-until.hd
use std.time.{DateTime, TimeError}

fn next_billing(last: DateTime) -> Result[DateTime, TimeError]:
    last.add_months(1)  # 2024-02-29 for 2024-01-31
```

1. r[std-time.datetime.add-days] `DateTime.add_days(days: i64) -> Result[DateTime, TimeError]` moves the calendar date by `days`, which may be negative. The clock fields, `nanosecond`, `offset`, and `zone` stay the same.
2. r[std-time.datetime.add-months] `DateTime.add_months(months: i64) -> Result[DateTime, TimeError]` moves the year and month by `months`, which may be negative. The other fields stay the same, except the day of [`std-time.datetime.add-months.clamp`](#r-std-time.datetime.add-months.clamp).
3. r[std-time.datetime.add-months.clamp] When the new month has fewer days than `day`, the result's day is the month's last day.
4. r[std-time.datetime.add.range] A result year outside `i32` returns `TimeError.OutOfRange`, and so does an amount whose arithmetic overflows `i64`.
5. r[std-time.datetime.days-until] `DateTime.days_until(other: DateTime) -> Result[i64, TimeError]` returns the number of days from `self`'s calendar date to `other`'s, negative when `other` is earlier.
6. r[std-time.datetime.days-until.local] `days_until` reads only the local date fields, ignoring the clock fields and both offsets. It is a calendar-day distance, not an elapsed duration.
7. r[std-time.datetime.calendar-invalid] An invalid field of `self`, or of `other` for `days_until`, returns the `InvalidField` of [`std-time.datetime.invalid-field`](#r-std-time.datetime.invalid-field).

| Start | Call | Result |
| --- | --- | --- |
| 2024-01-31 | `add_months(1)` | 2024-02-29 |
| 2023-01-31 | `add_months(1)` | 2023-02-28 |
| 2024-03-31 | `add_months(-1)` | 2024-02-29 |
| 2024-02-29 | `add_months(12)` | 2025-02-28 |
| 2024-02-28 | `add_days(1)` | 2024-02-29 |
| 2147483647-12-31 | `add_days(1)` | `OutOfRange` |
| 2026-12-31T23:00-01:00 | `days_until(2027-01-01T01:00+01:00)` | `1`, though both are the same instant |

> **Why.** Clamping is what chrono's `checked_add_months` and jiff's `Date::checked_add` do, so a monthly date never skips a short month.
> `days_until` reads as jiff's `until`: `a.days_until(b)` is `b` minus `a`, as Python's `(b - a).days` is.

## Date Helpers

`Date::from_ordinal` makes a date from a day of the year, and `weekday` and `iso_week` describe a date.

```text complete std/time/date-helpers/ordinal-weekday-iso-week.hd
use std.time.Date

fn week_label(date: Date) -> string:
    let (year, week) = date.iso_week()
    "$year-W$week"  # "2020-W53" for 2021-01-03
```

1. r[std-time.date.from-ordinal] `Date::from_ordinal(year: i32, ordinal: u16) -> Result[Date, TimeError]` returns day `ordinal` of `year`, where January 1 is day 1.
2. r[std-time.date.from-ordinal.invalid] An `ordinal` of 0, or past the year's 365 or 366 days, returns `InvalidField("ordinal")`.
3. r[std-time.date.weekday] `Date.weekday() -> Weekday` returns the weekday of the date.
4. r[std-time.date.iso-week] `Date.iso_week() -> (i64, u8)` returns the ISO 8601 week-numbering year and week, 1 through 53. Week 1 is the Monday-first week that holds the year's first Thursday.
5. r[std-time.date.iso-week.year] The ISO year is an `i64` because it can be one more or one less than `year` near January 1, past either end of `i32`.
6. r[std-time.date.helpers.invalid] `weekday` and `iso_week` panic when the date does not exist. Panic: `explicit-panic`.

| Date | `weekday()` | `iso_week()` |
| --- | --- | --- |
| 2019-12-30 | `Monday` | `(2020, 1)` |
| 2021-01-03 | `Sunday` | `(2020, 53)` |
| 2026-12-31 | `Thursday` | `(2026, 53)` |
| 2147483647-12-31 | `Tuesday` | `(2147483648, 1)` |

> **Why.** `DateTime` already had a weekday and the ISO week of `%G` and `%V`, and a `Date` alone has the same calendar facts.
> Rust's chrono offers `NaiveDate::from_yo_opt`, `weekday`, and `iso_week` on a date with no clock.

### Nanosecond Scaling And Host Precision

```hd complete
use std.time.Duration

fn half(delay: Duration) -> Duration:
    delay.div_f64(2.0)
```

1. r[std-time.duration.mul-f64] `Duration.mul_f64(factor: f64) -> Duration` is `Duration::from_secs_f64(factor * self.as_secs_f64())`, including its rounding and panics.
2. r[std-time.duration.div-f64] `Duration.div_f64(divisor: f64) -> Duration` is `Duration::from_secs_f64(self.as_secs_f64() / divisor)`, including its rounding and panics.
3. r[std-time.clock.host-precision] Both hosts preserve the precision their wall and monotonic clocks supply, without truncating their readings to milliseconds.
5. r[std-time.serde.duration-range] A numeric Duration input exceeding `9223372036854` milliseconds returns a decode error naming `Duration`.
6. r[std-time.serde.instant-millisecond-overflow] An `Instant` outside signed `i64` milliseconds returns `out.invalid("Instant milliseconds")` during serialization.
