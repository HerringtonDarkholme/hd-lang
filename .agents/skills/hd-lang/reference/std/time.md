# Module `std.time`

Time: `Duration` and its suffixes, the capability `Clock`, `Timestamp`, `Instant`, and `Date`.

<a id="Duration"></a>
## `Duration`

```hd
pub struct Duration:
    # private fields omitted
```

A distance in time, as a count of whole nanoseconds, never negative.

`impl Duration`

<h3 id="Duration.milliseconds"><code>pub fn milliseconds(count: i64) -&gt; Duration</code></h3>

Returns a `Duration` of that many milliseconds. A negative count panics.

<h3 id="Duration.seconds"><code>pub fn seconds(count: i64) -&gt; Duration</code></h3>

Returns a `Duration` of that many seconds. A negative count panics.

<h3 id="Duration.from_secs_f64"><code>pub fn from_secs_f64(secs: f64) -&gt; Duration</code></h3>

Returns the nearest nanosecond to `secs` seconds, ties to even; a negative, NaN or out-of-range input panics.

<h3 id="Duration.checked_add"><code>pub fn checked_add(self, rhs: Duration) -&gt; Duration?</code></h3>

Adds two durations, returning none when their nanoseconds overflow.

<h3 id="Duration.saturating_add"><code>pub fn saturating_add(self, rhs: Duration) -&gt; Duration</code></h3>

Adds two durations, clamping at the maximum representable duration.

<h3 id="Duration.checked_mul"><code>pub fn checked_mul(self, rhs: u32) -&gt; Duration?</code></h3>

Multiplies by a nonnegative scalar, returning none on overflow.

<h3 id="Duration.checked_div"><code>pub fn checked_div(self, rhs: u32) -&gt; Duration?</code></h3>

Divides whole nanoseconds by a scalar, returning none for zero.

<h3 id="Duration.abs_diff"><code>pub fn abs_diff(self, rhs: Duration) -&gt; Duration</code></h3>

The nonnegative distance between two durations.

<h3 id="Duration.as_secs_f64"><code>pub fn as_secs_f64(self) -&gt; f64</code></h3>

The duration in floating-point seconds, including its nanosecond fraction.

<h3 id="Duration.div_duration"><code>pub fn div_duration(self, rhs: Duration) -&gt; f64</code></h3>

The floating-point ratio of two durations, including IEEE zero-divisor results.

<h3 id="Duration.checked_sub"><code>pub fn checked_sub(self, rhs: Duration) -&gt; Duration?</code></h3>

The duration minus `rhs`, or `.None` when `rhs` is the longer one.

<h3 id="Duration.saturating_sub"><code>pub fn saturating_sub(self, rhs: Duration) -&gt; Duration</code></h3>

The duration minus `rhs`, or zero when `rhs` is the longer one.

<h3 id="Duration.as_milliseconds"><code>pub fn as_milliseconds(self) -&gt; i64</code></h3>

Whole milliseconds in the duration, discarding a smaller fraction.

<h3 id="Duration.from_micros"><code>pub fn from_micros(count: i64) -&gt; Duration</code></h3>

Returns a duration of `count` microseconds; negative counts and overflow panic.

<h3 id="Duration.from_nanos"><code>pub fn from_nanos(count: i64) -&gt; Duration</code></h3>

Returns a duration of `count` nanoseconds; a negative count panics.

<h3 id="Duration.as_micros"><code>pub fn as_micros(self) -&gt; i64</code></h3>

Whole microseconds, discarding a smaller fraction.

<h3 id="Duration.as_nanos"><code>pub fn as_nanos(self) -&gt; i64</code></h3>

The complete nanosecond count.

<h3 id="Duration.subsec_millis"><code>pub fn subsec_millis(self) -&gt; u32</code></h3>

Whole milliseconds within the final second.

<h3 id="Duration.subsec_micros"><code>pub fn subsec_micros(self) -&gt; u32</code></h3>

Whole microseconds within the final second.

<h3 id="Duration.subsec_nanos"><code>pub fn subsec_nanos(self) -&gt; u32</code></h3>

Nanoseconds within the final second.

<h3 id="Duration.is_zero"><code>pub fn is_zero(self) -&gt; bool</code></h3>

True exactly for a zero duration.

<h3 id="Duration.mul_f64"><code>pub fn mul_f64(self, factor: f64) -&gt; Duration</code></h3>

Multiplies in floating-point seconds, rounding the result to nanoseconds.

<h3 id="Duration.div_f64"><code>pub fn div_f64(self, divisor: f64) -&gt; Duration</code></h3>

Divides in floating-point seconds, rounding the result to nanoseconds.

<a id="Timestamp"></a>
## `Timestamp`

```hd
pub struct Timestamp:
    # private fields omitted
```

A point in UTC time, preserving nanoseconds since the Unix epoch.

`impl Timestamp`

<h3 id="Timestamp.from_unix_milliseconds"><code>pub fn from_unix_milliseconds(millis: i64) -&gt; Timestamp</code></h3>

Returns the timestamp holding `millis` milliseconds since the Unix epoch.

<h3 id="Timestamp.unix_milliseconds"><code>pub fn unix_milliseconds(self) -&gt; i64</code></h3>

Whole milliseconds since the epoch, flooring a smaller fraction.

<h3 id="Timestamp.checked_since"><code>pub fn checked_since(self, earlier: Timestamp) -&gt; Duration?</code></h3>

The distance from `earlier`, or none when reversed or outside Duration's range.

<h3 id="Timestamp.since"><code>pub fn since(self, earlier: Timestamp) -&gt; Duration</code></h3>

The distance from `earlier`, clamped to zero or Duration's maximum.

<h3 id="Timestamp.checked_add"><code>pub fn checked_add(self, duration: Duration) -&gt; Timestamp?</code></h3>

Moves forward, returning none only if the seconds field overflows.

<h3 id="Timestamp.checked_sub"><code>pub fn checked_sub(self, duration: Duration) -&gt; Timestamp?</code></h3>

Moves backward, returning none only if the seconds field overflows.

<h3 id="Timestamp.date"><code>pub fn date(self) -&gt; Date</code></h3>

The calendar day of the timestamp in UTC.

<h3 id="Timestamp.to_rfc3339"><code>pub fn to_rfc3339(self) -&gt; string</code></h3>

RFC 3339 text in UTC, preserving fractional precision.

<h3 id="Timestamp.format"><code>pub fn format(self, layout: string) -&gt; string</code></h3>

The timestamp in UTC, using a strftime layout.

<h3 id="Timestamp.to_datetime"><code>pub fn to_datetime(self, offset: UtcOffset) -&gt; DateTime</code></h3>

Splits the timestamp into calendar fields without losing nanoseconds.

<a id="Date"></a>
## `Date`

```hd
pub struct Date:
    pub year: i32
    pub month: i32
    pub day: i32
```

A calendar day in UTC, in the proleptic Gregorian calendar.

<a id="Date.year"></a>
### `Date.year`

```hd
pub year: i32
```

The year, with a year 0.

<a id="Date.month"></a>
### `Date.month`

```hd
pub month: i32
```

The month, from 1 to 12.

<a id="Date.day"></a>
### `Date.day`

```hd
pub day: i32
```

The day of the month.

`impl Date`

<h3 id="Date.to_iso8601"><code>pub fn to_iso8601(self) -&gt; string</code></h3>

The date as ISO 8601 text, as `2026-10-17`.

<h3 id="Date.from_ordinal"><code>pub fn from_ordinal(year: i32, ordinal: u16) -&gt; Result[Date, TimeError]</code></h3>

The date of day `ordinal` of `year`, where January 1 is day 1.

Example `doc std.time.Date.from_ordinal[0]`:
```hd
use std.testing.assert_equal
use std.time.{Date, TimeError}

assert_equal(Date::from_ordinal(2024, 60), .Ok(Date { year: 2024, month: 2, day: 29 }))
assert_equal(Date::from_ordinal(2023, 366), .Err(TimeError.InvalidField("ordinal")))
```

<h3 id="Date.weekday"><code>pub fn weekday(self) -&gt; Weekday</code></h3>

The weekday of this date, with Monday first; panics when the date does not exist.

Example `doc std.time.Date.weekday[0]`:
```hd
use std.testing.assert_equal
use std.time.{Date, Weekday}

assert_equal(Date { year: 2026, month: 12, day: 3 }.weekday(), Weekday.Thursday)
```

<h3 id="Date.iso_week"><code>pub fn iso_week(self) -&gt; (i64, u8)</code></h3>

The ISO 8601 week-numbering year and week, from 1 to 53; panics when the date does not exist.

Example `doc std.time.Date.iso_week[0]`:
```hd
use std.testing.assert_equal
use std.time.Date

assert_equal(Date { year: 2021, month: 1, day: 3 }.iso_week(), (2020, 53))
assert_equal(Date { year: 2019, month: 12, day: 30 }.iso_week(), (2020, 1))
```

<a id="UtcOffset"></a>
## `UtcOffset`

```hd
pub struct UtcOffset:
    pub seconds: i32
```

A fixed number of seconds east of UTC.

`impl UtcOffset`

<h3 id="UtcOffset.utc"><code>pub fn utc() -&gt; UtcOffset</code></h3>

The zero offset, with no local-zone lookup.

<h3 id="UtcOffset.from_seconds"><code>pub fn from_seconds(seconds: i32) -&gt; Result[UtcOffset, TimeError]</code></h3>

A fixed offset strictly less than one day in either direction.

<a id="DateTime"></a>
## `DateTime`

```hd
pub struct DateTime:
    pub year: i32
    pub month: u8
    pub day: u8
    pub hour: u8
    pub minute: u8
    pub second: u8
    pub nanosecond: u32
    pub offset: UtcOffset
    pub zone: string? = .None
```

A broken-down time in the proleptic Gregorian calendar.

`impl DateTime`

<h3 id="DateTime.parse"><code>pub fn parse(text: string, layout: string) -&gt; Result[DateTime, ParseTimeError]</code></h3>

Parses a broken-down time using a strftime layout.

<h3 id="DateTime.to_timestamp"><code>pub fn to_timestamp(self) -&gt; Result[Timestamp, TimeError]</code></h3>

Converts these fields to a timestamp without losing nanoseconds.

<h3 id="DateTime.weekday"><code>pub fn weekday(self) -&gt; Weekday</code></h3>

The weekday of this calendar date, with Monday first.

<h3 id="DateTime.day_of_year"><code>pub fn day_of_year(self) -&gt; u16</code></h3>

The ordinal day of the year, starting at one.

<h3 id="DateTime.to_offset"><code>pub fn to_offset(self, offset: UtcOffset) -&gt; Result[DateTime, TimeError]</code></h3>

The same instant at another fixed offset, with the nanosecond kept and no zone name.

Example `doc std.time.DateTime.to_offset[0]`:
```hd
use std.testing.assert_equal
use std.time.{DateTime, UtcOffset}

start := DateTime::parse("2026-12-31T23:30:00-0500", "%FT%T%z").unwrap()
moved := start.to_offset(UtcOffset::from_seconds(3600).unwrap()).unwrap()
assert_equal(moved.format("%FT%T%z"), "2027-01-01T05:30:00+0100")
```

<h3 id="DateTime.to_utc"><code>pub fn to_utc(self) -&gt; Result[DateTime, TimeError]</code></h3>

The same instant in UTC, with the nanosecond kept and no zone name.

Example `doc std.time.DateTime.to_utc[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2026-01-01T00:30:00+0100", "%FT%T%z").unwrap()
assert_equal(start.to_utc().unwrap().format("%FT%T%z"), "2025-12-31T23:30:00+0000")
```

<h3 id="DateTime.add_days"><code>pub fn add_days(self, days: i64) -&gt; Result[DateTime, TimeError]</code></h3>

Moves the local calendar date by `days`, keeping the clock, offset and zone name.

Example `doc std.time.DateTime.add_days[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2024-02-28 09:00", "%F %R").unwrap()
assert_equal(start.add_days(1).unwrap().format("%F %R"), "2024-02-29 09:00")
assert_equal(start.add_days(-59).unwrap().format("%F %R"), "2023-12-31 09:00")
```

<h3 id="DateTime.add_months"><code>pub fn add_months(self, months: i64) -&gt; Result[DateTime, TimeError]</code></h3>

Moves the local calendar month by `months`, using the month's last day when the day does not exist.

Example `doc std.time.DateTime.add_months[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2024-01-31 09:00", "%F %R").unwrap()
assert_equal(start.add_months(1).unwrap().format("%F"), "2024-02-29")
assert_equal(start.add_months(-2).unwrap().format("%F"), "2023-11-30")
```

<h3 id="DateTime.days_until"><code>pub fn days_until(self, other: DateTime) -&gt; Result[i64, TimeError]</code></h3>

The calendar days from this local date to `other`'s, ignoring clocks and offsets.
It counts calendar days, not elapsed time: 23:59 to the next day's 00:00 is one day.

Example `doc std.time.DateTime.days_until[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2026-12-31 23:59", "%F %R").unwrap()
assert_equal(start.days_until(DateTime::parse("2027-01-01 00:00", "%F %R").unwrap()), .Ok(1))
assert_equal(start.days_until(DateTime::parse("2026-12-01 12:00", "%F %R").unwrap()), .Ok(-30))
```

<h3 id="DateTime.format"><code>pub fn format(self, layout: string) -&gt; string</code></h3>

Formats these fields using the fixed C-locale strftime directives.

<a id="Instant"></a>
## `Instant`

```hd
pub struct Instant:
    # private fields omitted
```

A reading of the monotonic clock, for measuring intervals.

`impl Instant`

<h3 id="Instant.from_milliseconds"><code>pub fn from_milliseconds(millis: i64) -&gt; Instant</code></h3>

Returns the instant `millis` milliseconds from the provider's origin.

<h3 id="Instant.as_milliseconds"><code>pub fn as_milliseconds(self) -&gt; i64</code></h3>

Whole milliseconds from the origin, flooring a smaller fraction.

<h3 id="Instant.checked_since"><code>pub fn checked_since(self, earlier: Instant) -&gt; Duration?</code></h3>

The distance from `earlier`, or none when reversed or outside Duration's range.

<h3 id="Instant.since"><code>pub fn since(self, earlier: Instant) -&gt; Duration</code></h3>

The distance from `earlier`, clamped to zero or Duration's maximum.

<h3 id="Instant.checked_add"><code>pub fn checked_add(self, duration: Duration) -&gt; Instant?</code></h3>

Moves forward, returning none only if the seconds field overflows.

<h3 id="Instant.checked_sub"><code>pub fn checked_sub(self, duration: Duration) -&gt; Instant?</code></h3>

Moves backward, returning none only if the seconds field overflows.

<a id="ManualClock"></a>
## `ManualClock`

```hd
pub struct ManualClock:
    # private fields omitted
```

The deterministic `Clock` provider: virtual time that a test advances.

`impl ManualClock`

<h3 id="ManualClock.new"><code>pub fn new(start: Timestamp) -&gt; *mut ManualClock</code></h3>

Returns a `ManualClock` whose current time starts at `start`.

<a id="Weekday"></a>
## `Weekday`

```hd
pub enum Weekday:
    Monday
    Tuesday
    Wednesday
    Thursday
    Friday
    Saturday
    Sunday
```

A weekday in Monday-first order.

<a id="TimeError"></a>
## `TimeError`

```hd
pub enum TimeError:
    InvalidField(field: string)
    OutOfRange
    Other(message: string)
```

Why calendar components cannot be converted to a timestamp.

<a id="ParseTimeError"></a>
## `ParseTimeError`

```hd
pub enum ParseTimeError:
    InvalidCharacter(position: usize)
    OutOfRange(position: usize)
    TooShort(position: usize)
    MissingUnit(position: usize)
    UnknownUnit(position: usize)
    Inexact(position: usize)
    Other(message: string)
```

Why time text failed to parse: the kind, and the byte position.

<a id="Clock"></a>
## `Clock`

```hd
pub trait Clock:
    fn now(&self) -> Timestamp
    fn monotonic(&self) -> Instant
    fn sleep!(&mut self, duration: Duration) -> void
```

The host capability to read the clock and to wait: `now`, `monotonic`, and `sleep!`.

<a id="ms"></a>
## `ms`

```hd
pub fn ms(count: i64) -> Duration
```

The `ms` suffix: a `Duration` of that many milliseconds, as in `250ms`.

<a id="s"></a>
## `s`

```hd
pub fn s(count: i64) -> Duration
```

The `s` suffix: a `Duration` of that many seconds, as in `5s`.

<a id="minutes"></a>
## `minutes`

```hd
pub fn minutes(count: i64) -> Duration
```

A `Duration` of `count` minutes; the `90minutes` literal calls it.

<a id="h"></a>
## `h`

```hd
pub fn h(count: i64) -> Duration
```

The `h` suffix: a `Duration` of that many hours, as in `2h`.

<a id="now"></a>
## `now`

```hd
pub fn now() -> Timestamp $ Clock
```

Returns the current wall-clock time as a `Timestamp`.

<a id="monotonic"></a>
## `monotonic`

```hd
pub fn monotonic() -> Instant $ Clock
```

Returns the current reading of the monotonic clock as an `Instant`.

<a id="elapsed"></a>
## `elapsed`

```hd
pub fn elapsed(since: Instant) -> Duration $ Clock
```

Returns the time that has passed on the monotonic clock since `since`.

<a id="sleep"></a>
## `sleep`

```hd
pub fn sleep!(duration: Duration) -> void $ Clock
```

Completes once `duration` has passed on the clock.

Reference: [std.time](https://herringtondarkholme.github.io/hd-lang/std/time.html)
