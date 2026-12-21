# Module `std.time`

Measure elapsed time, read the clock and work with calendar dates.

## Choosing a time type

| Type | When to use it |
|---|---|
| [`Duration`] | Represent a length of time such as `250ms`, `5s` or `1h30min`. |
| [`Instant`] | Measure elapsed time on the monotonic clock, which only moves forward. |
| [`Timestamp`] | Store, send or display a point in UTC wall time. |
| [`Date`], [`DateTime`] | Represent a calendar date, with or without a time. |

## Reading time and waiting

- Call [`monotonic`] before starting work and [`elapsed`] afterwards to get a [`Duration`].
- Pass a duration to [`sleep`] to wait.
- Read the wall clock with [`now`] and display it with [`Timestamp.to_rfc3339`].

## Clocks in tests

A function that reads the clock or sleeps declares `$ Clock`. A program
run by `hd` gets the real [`Clock`]. In a test, install [`ManualClock`].
It advances only when the code under test sleeps, keeping tests fast and
repeatable.

## Examples

```hd
use std.time.{Clock, Duration, ManualClock, Timestamp, elapsed, monotonic, now, s, sleep}

fn timed_pause!() -> (Duration, string) $ Clock:
    started := monotonic()
    sleep!(90s)
    (elapsed(started), now().to_rfc3339())

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    let (took, at) = timed_pause!()
    assert_equal(took, 90s)
    assert_equal(at, "1970-01-01T00:01:30Z")
```

<a id="Duration"></a>
## `Duration`

```hd
pub struct Duration:
    # private fields omitted
```

A length of time, counted in whole nanoseconds and never negative.

Write one with a literal suffix (`250ms`, `5s`, `90minutes`, `2h`) or with a
constructor such as `Duration::from_micros`. Durations add, subtract,
compare and scale, and they print in a short form such as `1h30min` or
`250ms`. Use `checked_sub`, [`Duration.saturating_sub`] or [`Duration.abs_diff`] when the order is
not certain.

### Panics

`Duration` has no negative values: subtracting a longer one from a shorter
one panics, and `-5s` is a type error.

### Examples

```hd
use std.time.{Duration, ms, s}

wait := 1500ms + 500ms
assert_equal(wait, 2s)
assert_equal("$wait", "2s")
assert_equal(wait * 3, 6s)
assert_equal("1h30m".parse::[Duration](), .Ok(5400s))
```

`impl Duration`

<h3 id="Duration.milliseconds"><code>pub fn milliseconds(count: i64) -&gt; Duration</code></h3>

Returns a [`Duration`] of `count` milliseconds.

Use it when the count is a variable. For a fixed length, the literal
`250ms` reads better.

#### Panics

#### Panics

A negative count panics, and so does a count too large to store.

#### Examples

```hd
use std.time.{Duration, ms}

assert_equal(Duration::milliseconds(250), 250ms)
```

<h3 id="Duration.seconds"><code>pub fn seconds(count: i64) -&gt; Duration</code></h3>

Returns a [`Duration`] of `count` seconds.

Use it when the count is a variable. For a fixed length, the literal
`5s` reads better.

#### Panics

#### Panics

A negative count panics, and so does a count too large to store.

#### Examples

```hd
use std.time.{Duration, s}

timeout := Duration::seconds(30)
assert_equal(timeout, 30s)
```

<h3 id="Duration.from_secs_f64"><code>pub fn from_secs_f64(secs: f64) -&gt; Duration</code></h3>

Returns the [`Duration`] nearest to `secs` seconds, rounded to a
nanosecond.

Use it when the length comes from a floating-point calculation. Ties
round to the even nanosecond.

#### Panics

#### Panics

A negative, NaN or too large value panics.

#### Examples

```hd
use std.time.{Duration, ms}

assert_equal(Duration::from_secs_f64(1.5), 1500ms)
```

<h3 id="Duration.checked_add"><code>pub fn checked_add(self, rhs: Duration) -&gt; Duration?</code></h3>

Adds two durations, or returns `.None` when the sum does not fit.

Use it when the lengths come from outside the program.

#### Panics

`+` panics on overflow instead.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(2s.checked_add(500ms), .Some(2500ms))
```

<h3 id="Duration.saturating_add"><code>pub fn saturating_add(self, rhs: Duration) -&gt; Duration</code></h3>

Adds two durations, stopping at the largest length a [`Duration`] can
hold.

#### Panics

Use it for a running total that should never panic.

#### Examples

```hd
use std.time.{s}
assert_equal(1s.saturating_add(1s), 2s)
```

<h3 id="Duration.checked_mul"><code>pub fn checked_mul(self, rhs: u32) -&gt; Duration?</code></h3>

Multiplies by a whole number, or returns `.None` when the result does
not fit.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(250ms.checked_mul(4), .Some(1s))
```

<h3 id="Duration.checked_div"><code>pub fn checked_div(self, rhs: u32) -&gt; Duration?</code></h3>

Divides by a whole number, or returns `.None` when dividing by zero.

Whole nanoseconds are divided, so the result rounds down.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(1s.checked_div(4), .Some(250ms))
assert_equal(1s.checked_div(0), .None)
```

<h3 id="Duration.abs_diff"><code>pub fn abs_diff(self, rhs: Duration) -&gt; Duration</code></h3>

Returns the gap between two durations, whichever is longer.

Use it when you want the distance and the order does not matter.

#### Examples

```hd
use std.time.{s}
assert_equal(2s.abs_diff(5s), 3s)
assert_equal(5s.abs_diff(2s), 3s)
```

<h3 id="Duration.as_secs_f64"><code>pub fn as_secs_f64(self) -&gt; f64</code></h3>

Returns the length in seconds as a floating-point number.

Use it for display or for math with other floats. Very long durations
lose the lowest digits.

#### Examples

```hd
use std.time.{ms}
assert_equal(1500ms.as_secs_f64(), 1.5)
```

<h3 id="Duration.div_duration"><code>pub fn div_duration(self, rhs: Duration) -&gt; f64</code></h3>

Returns how many times `rhs` fits in this duration, as a float.

Use it for ratios such as progress.

#### Panics

Dividing by a zero duration gives infinity or NaN, as float division
does, and does not panic.

#### Examples

```hd
use std.time.{s}
assert_equal(3s.div_duration(2s), 1.5)
```

<h3 id="Duration.checked_sub"><code>pub fn checked_sub(self, rhs: Duration) -&gt; Duration?</code></h3>

Subtracts `rhs`, or returns `.None` when `rhs` is longer.

#### Panics

Use it where `-` would panic because the result would be negative.

#### Examples

```hd
use std.time.{s}
assert_equal(5s.checked_sub(2s), .Some(3s))
assert_equal(2s.checked_sub(5s), .None)
```

<h3 id="Duration.saturating_sub"><code>pub fn saturating_sub(self, rhs: Duration) -&gt; Duration</code></h3>

Subtracts `rhs`, or returns zero when `rhs` is longer.

Use it for "time left" values that should stop at zero.

#### Examples

```hd
use std.time.{s}
assert_equal(5s.saturating_sub(2s), 3s)
assert_equal(2s.saturating_sub(5s), 0s)
```

<h3 id="Duration.as_milliseconds"><code>pub fn as_milliseconds(self) -&gt; i64</code></h3>

Returns the whole milliseconds in the duration, dropping any smaller
part.

Use it when an API wants a millisecond count.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_micros(1999).as_milliseconds(), 1)
```

`impl Duration`

<h3 id="Duration.from_micros"><code>pub fn from_micros(count: i64) -&gt; Duration</code></h3>

Returns a [`Duration`] of `count` microseconds.

#### Panics

#### Panics

A negative count panics, and so does a count too large to store.

#### Examples

```hd
use std.time.{Duration, ms}

assert_equal(Duration::from_micros(1500), 1500ms.checked_div(1000).unwrap())
```

<h3 id="Duration.from_nanos"><code>pub fn from_nanos(count: i64) -&gt; Duration</code></h3>

Returns a [`Duration`] of `count` nanoseconds.

#### Panics

#### Panics

A negative count panics.

#### Examples

```hd
use std.time.{Duration, ms}

assert_equal(Duration::from_nanos(1_000_000), 1ms)
```

<h3 id="Duration.as_micros"><code>pub fn as_micros(self) -&gt; i64</code></h3>

Returns the whole microseconds in the duration, dropping any smaller
part.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_nanos(2500).as_micros(), 2)
```

<h3 id="Duration.as_nanos"><code>pub fn as_nanos(self) -&gt; i64</code></h3>

Returns the whole length in nanoseconds.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_micros(2).as_nanos(), 2000)
```

<h3 id="Duration.subsec_millis"><code>pub fn subsec_millis(self) -&gt; u32</code></h3>

Returns the whole milliseconds past the last whole second.

#### Examples

```hd
use std.time.{ms}
assert_equal(2750ms.subsec_millis(), 750)
```

<h3 id="Duration.subsec_micros"><code>pub fn subsec_micros(self) -&gt; u32</code></h3>

Returns the whole microseconds past the last whole second.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_micros(1500500).subsec_micros(), 500500)
```

<h3 id="Duration.subsec_nanos"><code>pub fn subsec_nanos(self) -&gt; u32</code></h3>

Returns the nanoseconds past the last whole second.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_nanos(1000000500).subsec_nanos(), 500)
```

<h3 id="Duration.is_zero"><code>pub fn is_zero(self) -&gt; bool</code></h3>

Tells whether the duration is zero.

#### Examples

```hd
use std.time.{Duration, s}
assert(0s.is_zero())
assert(!Duration::from_nanos(1).is_zero())
```

<h3 id="Duration.mul_f64"><code>pub fn mul_f64(self, factor: f64) -&gt; Duration</code></h3>

Multiplies by a float, rounding to the nearest nanosecond.

Use it for scaling by a fraction, such as a jitter or a backoff factor.

#### Panics

#### Panics

A negative, NaN or too large result panics.

#### Examples

```hd
use std.time.{s}
assert_equal(2s.mul_f64(1.5), 3s)
```

<h3 id="Duration.div_f64"><code>pub fn div_f64(self, divisor: f64) -&gt; Duration</code></h3>

Divides by a float, rounding to the nearest nanosecond.

#### Panics

#### Panics

A negative, NaN or too large result panics.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(3s.div_f64(2.0), 1500ms)
```

<a id="Timestamp"></a>
## `Timestamp`

```hd
pub struct Timestamp:
    # private fields omitted
```

A point on the UTC wall clock, kept to the nanosecond since the Unix epoch.

Use it for a time you store, send, compare or show, such as a file's change
time or the time of a log line. Subtracting two timestamps gives a
[`Duration`] through `since`, and adding a [`Duration`] moves one forward. Show
a timestamp with [`Timestamp.to_rfc3339`], or split it into calendar fields with
[`Timestamp.to_datetime`]. To measure how long something took, use [`Instant`], which does
not jump when the system time changes.

### Examples

```hd
use std.time.{Timestamp, s}

start := Timestamp::from_unix_milliseconds(1_700_000_000_000)
later := start + 90s
assert_equal(later.since(start), 90s)
assert_equal("$start", "2023-11-14T22:13:20Z")
```

`impl Timestamp`

<h3 id="Timestamp.from_unix_milliseconds"><code>pub fn from_unix_milliseconds(millis: i64) -&gt; Timestamp</code></h3>

Returns the [`Timestamp`] `millis` milliseconds after the Unix epoch.

A negative count gives a time before 1970-01-01.

#### Examples

```hd
use std.time.Timestamp

assert_equal(Timestamp::from_unix_milliseconds(0).to_rfc3339(), "1970-01-01T00:00:00Z")
assert_equal(Timestamp::from_unix_milliseconds(-1000).to_rfc3339(), "1969-12-31T23:59:59Z")
```

<h3 id="Timestamp.unix_milliseconds"><code>pub fn unix_milliseconds(self) -&gt; i64</code></h3>

Returns the whole milliseconds since the Unix epoch, rounding down.

Use it when an API wants an epoch count.

#### Examples

```hd
use std.time.Timestamp

assert_equal(Timestamp::from_unix_milliseconds(1234).unix_milliseconds(), 1234)
```

<h3 id="Timestamp.checked_since"><code>pub fn checked_since(self, earlier: Timestamp) -&gt; Duration?</code></h3>

Returns the time from `earlier` to this timestamp, or `.None` when
`earlier` is later.

Use it when you need to know that the order was wrong.
[`Timestamp.since`] gives zero instead.

#### Examples

```hd
use std.time.{Timestamp, ms}

a := Timestamp::from_unix_milliseconds(1000)
b := Timestamp::from_unix_milliseconds(3500)
assert_equal(b.checked_since(a), .Some(2500ms))
assert_equal(a.checked_since(b), .None)
```

<h3 id="Timestamp.since"><code>pub fn since(self, earlier: Timestamp) -&gt; Duration</code></h3>

Returns the time from `earlier` to this timestamp, or zero when
`earlier` is later.

The wall clock can step backwards, so a zero is a normal answer. Use
[`Timestamp.checked_since`] to tell zero apart from a reversed pair.

#### Examples

```hd
use std.time.{Timestamp, ms, s}

a := Timestamp::from_unix_milliseconds(1000)
b := Timestamp::from_unix_milliseconds(3500)
assert_equal(b.since(a), 2500ms)
assert_equal(a.since(b), 0s)
```

<h3 id="Timestamp.checked_add"><code>pub fn checked_add(self, duration: Duration) -&gt; Timestamp?</code></h3>

Returns the timestamp `duration` later, or `.None` if it is out of
range.

Use `+` when the timestamp is known to be near the present.

#### Examples

```hd
use std.time.{Timestamp, h}

t := Timestamp::from_unix_milliseconds(0)
assert_equal(t.checked_add(1h).unwrap().to_rfc3339(), "1970-01-01T01:00:00Z")
```

<h3 id="Timestamp.checked_sub"><code>pub fn checked_sub(self, duration: Duration) -&gt; Timestamp?</code></h3>

Returns the timestamp `duration` earlier, or `.None` if it is out of
range.

#### Examples

```hd
use std.time.{Timestamp, h}

t := Timestamp::from_unix_milliseconds(3_600_000)
assert_equal(t.checked_sub(1h).unwrap().to_rfc3339(), "1970-01-01T00:00:00Z")
```

<h3 id="Timestamp.date"><code>pub fn date(self) -&gt; Date</code></h3>

Returns the calendar day of the timestamp in UTC.

#### Panics

Panics when the year does not fit in an `i32`.

#### Examples

```hd
use std.time.{Date, Timestamp}

t := Timestamp::from_unix_milliseconds(86_400_000)
assert_equal(t.date(), Date { year: 1970, month: 1, day: 2 })
```

<h3 id="Timestamp.to_rfc3339"><code>pub fn to_rfc3339(self) -&gt; string</code></h3>

Returns the timestamp as RFC 3339 text in UTC, such as
`2026-12-19T14:30:00Z`.

Use it for logs, JSON and APIs. A fraction appears only when the
timestamp has one, with 3, 6 or 9 digits. Parse it back with
`parse::[Timestamp]()`.

#### Examples

```hd
use std.time.Timestamp

assert_equal(Timestamp::from_unix_milliseconds(1500).to_rfc3339(), "1970-01-01T00:00:01.500Z")
assert_equal("1970-01-01T00:00:01.500Z".parse::[Timestamp](), .Ok(Timestamp::from_unix_milliseconds(1500)))
```

<h3 id="Timestamp.format"><code>pub fn format(self, layout: string) -&gt; string</code></h3>

Formats the timestamp in UTC with a strftime layout, such as
`%Y-%m-%d %H:%M`.

Directives are in the fixed C locale, so month and day names are
English. Use [`Timestamp.to_rfc3339`] for machine-readable text.

#### Examples

```hd
use std.time.Timestamp

t := Timestamp::from_unix_milliseconds(1_700_000_000_000)
assert_equal(t.format("%Y-%m-%d %H:%M"), "2023-11-14 22:13")
```

<h3 id="Timestamp.to_datetime"><code>pub fn to_datetime(self, offset: UtcOffset) -&gt; DateTime</code></h3>

Splits the timestamp into calendar fields at a fixed UTC offset.

Use it to show a time in a known offset, such as `+01:00`. hd has no
named time zones, so the offset is the caller's to supply.

#### Examples

```hd
use std.time.{Timestamp, UtcOffset}

t := Timestamp::from_unix_milliseconds(0)
plus_one := UtcOffset::from_seconds(3600).unwrap()
local := t.to_datetime(plus_one)
assert_equal(local.hour, 1)
assert_equal(local.day, 1)
```

<a id="Date"></a>
## `Date`

```hd
pub struct Date:
    pub year: i32
    pub month: i32
    pub day: i32
```

A calendar day in UTC, in the Gregorian calendar, with a year 0.

Use it for a day without a time, such as a birthday or a due date. It
compares by year, then month, then day. Build one from its fields.

### Panics

A date that does not exist, such as February 30, can be written but panics
when you ask its weekday.

### Examples

```hd
use std.time.Date

d := Date { year: 2026, month: 12, day: 19 }
assert_equal(d.to_iso8601(), "2026-12-19")
assert(d < Date { year: 2027, month: 1, day: 1 })
```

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

Returns the date as ISO 8601 text, such as `2026-10-17`.

#### Examples

```hd
use std.time.Date

assert_equal(Date { year: 2026, month: 10, day: 17 }.to_iso8601(), "2026-10-17")
```

<h3 id="Date.from_ordinal"><code>pub fn from_ordinal(year: i32, ordinal: u16) -&gt; Result[Date, TimeError]</code></h3>

Returns the date of day `ordinal` of `year`, where January 1 is day 1.

#### Errors

#### Errors

Returns `.Err(.InvalidField("ordinal"))` when the year has fewer days.

#### Examples

```hd
use std.time.{Date, TimeError}

assert_equal(Date::from_ordinal(2024, 60), .Ok(Date { year: 2024, month: 2, day: 29 }))
assert_equal(Date::from_ordinal(2023, 366), .Err(TimeError.InvalidField("ordinal")))
```

<h3 id="Date.weekday"><code>pub fn weekday(self) -&gt; Weekday</code></h3>

Returns the day of the week, Monday first.

#### Panics

Panics when the date does not exist.

#### Examples

```hd
use std.time.{Date, Weekday}

assert_equal(Date { year: 2026, month: 12, day: 3 }.weekday(), Weekday.Thursday)
```

<h3 id="Date.iso_week"><code>pub fn iso_week(self) -&gt; (i64, u8)</code></h3>

Returns the ISO 8601 week-numbering year and week number, from 1 to 53.

The ISO year can differ from the calendar year near January 1.

#### Panics

Panics when the date does not exist.

#### Examples

```hd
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

A fixed number of seconds east of UTC, such as `+01:00` or `-05:00`.

Use it with [`Timestamp.to_datetime`] and [`DateTime`]. It is a fixed offset,
not a zone: it does not know about daylight saving time.

### Examples

```hd
use std.time.UtcOffset

assert_equal(UtcOffset::utc().seconds, 0)
assert_equal(UtcOffset::from_seconds(-18000).unwrap().seconds, -18000)
```

`impl UtcOffset`

<h3 id="UtcOffset.utc"><code>pub fn utc() -&gt; UtcOffset</code></h3>

Returns the zero offset.

#### Examples

```hd
use std.time.UtcOffset

assert_equal(UtcOffset::utc().seconds, 0)
```

<h3 id="UtcOffset.from_seconds"><code>pub fn from_seconds(seconds: i32) -&gt; Result[UtcOffset, TimeError]</code></h3>

Returns an offset of `seconds` east of UTC; negative is west.

#### Errors

#### Errors

Returns `.Err(.InvalidField("offset"))` when the offset is one day or
more in either direction.

#### Examples

```hd
use std.time.{TimeError, UtcOffset}

assert(UtcOffset::from_seconds(19800).is_ok())
assert_equal(UtcOffset::from_seconds(86400), .Err(TimeError.InvalidField("offset")))
```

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

A calendar date and clock time with a fixed UTC offset, split into fields.

Use it to read or change calendar parts: the hour, the day of the month, or
"the same time next month". Get one from [`Timestamp.to_datetime`] or by
parsing text with [`DateTime.parse`]. Compare two with `<`; the order follows
the instant they name. To store or send a point in time, convert it back
with [`DateTime.to_timestamp`].

### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2026-01-31 09:00", "%F %R").unwrap()
next := start.add_months(1).unwrap()
assert_equal(next.format("%F %R"), "2026-02-28 09:00")
```

`impl DateTime`

<h3 id="DateTime.parse"><code>pub fn parse(text: string, layout: string) -&gt; Result[DateTime, ParseTimeError]</code></h3>

Parses text with a strftime layout, such as `%Y-%m-%d %H:%M`.

Use it for dates in a known, fixed shape. For RFC 3339 text, parse a
[`Timestamp`] instead.

#### Errors

Returns a [`ParseTimeError`] with the byte position of the first mismatch.

#### Examples

```hd
use std.time.DateTime

parsed := DateTime::parse("2026-12-19 14:30", "%F %R").unwrap()
assert_equal(parsed.hour, 14)
assert_equal(parsed.minute, 30)
assert(DateTime::parse("not a date", "%F").is_err())
```

<h3 id="DateTime.to_timestamp"><code>pub fn to_timestamp(self) -&gt; Result[Timestamp, TimeError]</code></h3>

Converts the fields to a [`Timestamp`], keeping the nanoseconds.

#### Errors

Returns a [`TimeError`] when a field is invalid, such as day 31 of April.

#### Examples

```hd
use std.time.DateTime

moment := DateTime::parse("1970-01-01T01:00:00+0100", "%FT%T%z").unwrap()
assert_equal(moment.to_timestamp().unwrap().unix_milliseconds(), 0)
```

<h3 id="DateTime.weekday"><code>pub fn weekday(self) -&gt; Weekday</code></h3>

Returns the day of the week of the date, Monday first.

#### Examples

```hd
use std.time.{DateTime, Weekday}

assert_equal(DateTime::parse("2026-12-19", "%F").unwrap().weekday(), Weekday.Saturday)
```

<h3 id="DateTime.day_of_year"><code>pub fn day_of_year(self) -&gt; u16</code></h3>

Returns the day of the year, where January 1 is day 1.

#### Examples

```hd
use std.time.DateTime

assert_equal(DateTime::parse("2024-03-01", "%F").unwrap().day_of_year(), 61)
```

<h3 id="DateTime.to_offset"><code>pub fn to_offset(self, offset: UtcOffset) -&gt; Result[DateTime, TimeError]</code></h3>

Returns the same instant shown at another fixed offset.

#### Errors

Returns a [`TimeError`] when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.{DateTime, UtcOffset}

start := DateTime::parse("2026-12-31T23:30:00-0500", "%FT%T%z").unwrap()
moved := start.to_offset(UtcOffset::from_seconds(3600).unwrap()).unwrap()
assert_equal(moved.format("%FT%T%z"), "2027-01-01T05:30:00+0100")
```

<h3 id="DateTime.to_utc"><code>pub fn to_utc(self) -&gt; Result[DateTime, TimeError]</code></h3>

Returns the same instant shown in UTC.

#### Errors

Returns a [`TimeError`] when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2026-01-01T00:30:00+0100", "%FT%T%z").unwrap()
assert_equal(start.to_utc().unwrap().format("%FT%T%z"), "2025-12-31T23:30:00+0000")
```

<h3 id="DateTime.add_days"><code>pub fn add_days(self, days: i64) -&gt; Result[DateTime, TimeError]</code></h3>

Moves the calendar date by `days`, keeping the clock time and offset.

It moves by calendar days, not by 24-hour steps. Use
`Timestamp + Duration` for elapsed time.

#### Errors

Returns a [`TimeError`] when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2024-02-28 09:00", "%F %R").unwrap()
assert_equal(start.add_days(1).unwrap().format("%F %R"), "2024-02-29 09:00")
assert_equal(start.add_days(-59).unwrap().format("%F %R"), "2023-12-31 09:00")
```

<h3 id="DateTime.add_months"><code>pub fn add_months(self, months: i64) -&gt; Result[DateTime, TimeError]</code></h3>

Moves the calendar month by `months`, using the last day of the month
when the day does not exist.

#### Errors

Returns a [`TimeError`] when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2024-01-31 09:00", "%F %R").unwrap()
assert_equal(start.add_months(1).unwrap().format("%F"), "2024-02-29")
assert_equal(start.add_months(-2).unwrap().format("%F"), "2023-11-30")
```

<h3 id="DateTime.days_until"><code>pub fn days_until(self, other: DateTime) -&gt; Result[i64, TimeError]</code></h3>

Returns the calendar days from this date to `other`'s, ignoring clock
times and offsets.

It counts calendar days, not elapsed time: 23:59 to the next day's 00:00
is one day.

#### Errors

Returns a [`TimeError`] when either value has an invalid field.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2026-12-31 23:59", "%F %R").unwrap()
assert_equal(start.days_until(DateTime::parse("2027-01-01 00:00", "%F %R").unwrap()), .Ok(1))
assert_equal(start.days_until(DateTime::parse("2026-12-01 12:00", "%F %R").unwrap()), .Ok(-30))
```

<h3 id="DateTime.format"><code>pub fn format(self, layout: string) -&gt; string</code></h3>

Formats the fields with a strftime layout, such as `%Y-%m-%d %H:%M`.

Directives use the fixed C locale, so names are English.

#### Examples

```hd
use std.time.DateTime

moment := DateTime::parse("2026-12-19 14:30", "%F %R").unwrap()
assert_equal(moment.format("%d/%m/%Y"), "19/12/2026")
```

<a id="Instant"></a>
## `Instant`

```hd
pub struct Instant:
    # private fields omitted
```

A reading of the monotonic clock, used to measure how long something took.

An `Instant` only means something next to another one from the same clock;
it is not a date. Take one with `monotonic()`, then subtract with `since` or
call [`elapsed`]. It never goes backwards, unlike [`Timestamp`].

### Examples

```hd
use std.time.{Instant, ms, s}

a := Instant::from_milliseconds(1000)
b := a + 250ms
assert_equal(b.since(a), 250ms)
assert_equal(a.since(b), 0s)
```

`impl Instant`

<h3 id="Instant.from_milliseconds"><code>pub fn from_milliseconds(millis: i64) -&gt; Instant</code></h3>

Returns the [`Instant`] `millis` milliseconds from the clock's origin.

Use it in tests. Real readings come from `monotonic()`.

#### Examples

```hd
use std.time.Instant

assert_equal(Instant::from_milliseconds(5).as_milliseconds(), 5)
```

<h3 id="Instant.as_milliseconds"><code>pub fn as_milliseconds(self) -&gt; i64</code></h3>

Returns the whole milliseconds from the clock's origin, rounding down.

#### Examples

```hd
use std.time.Instant

assert_equal(Instant::from_milliseconds(1500).as_milliseconds(), 1500)
```

<h3 id="Instant.checked_since"><code>pub fn checked_since(self, earlier: Instant) -&gt; Duration?</code></h3>

Returns the time from `earlier`, or `.None` when `earlier` is later.

#### Examples

```hd
use std.time.{Instant, ms}

a := Instant::from_milliseconds(1000)
b := Instant::from_milliseconds(1750)
assert_equal(b.checked_since(a), .Some(750ms))
assert_equal(a.checked_since(b), .None)
```

<h3 id="Instant.since"><code>pub fn since(self, earlier: Instant) -&gt; Duration</code></h3>

Returns the time from `earlier`, or zero when `earlier` is later.

#### Examples

```hd
use std.time.{Instant, ms, s}

a := Instant::from_milliseconds(1000)
b := Instant::from_milliseconds(1750)
assert_equal(b.since(a), 750ms)
assert_equal(a.since(b), 0s)
```

<h3 id="Instant.checked_add"><code>pub fn checked_add(self, duration: Duration) -&gt; Instant?</code></h3>

Returns the instant `duration` later, or `.None` if it is out of range.

#### Examples

```hd
use std.time.{Instant, s}

assert_equal(Instant::from_milliseconds(0).checked_add(2s), .Some(Instant::from_milliseconds(2000)))
```

<h3 id="Instant.checked_sub"><code>pub fn checked_sub(self, duration: Duration) -&gt; Instant?</code></h3>

Returns the instant `duration` earlier, or `.None` if it is out of
range.

#### Examples

```hd
use std.time.{Instant, s}

assert_equal(Instant::from_milliseconds(2000).checked_sub(2s), .Some(Instant::from_milliseconds(0)))
```

<a id="ManualClock"></a>
## `ManualClock`

```hd
pub struct ManualClock:
    # private fields omitted
```

A clock for tests that moves only when the code under test sleeps.

Install it as the [`Clock`] and a test that waits for hours finishes at once.
Time jumps to the earliest wake-up time when every task is waiting, so
sleeps end in the order of their deadlines and every run gives the same
answer. Create one with `ManualClock::new` at a chosen start time.

### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, h, now, sleep}

fn hours_later!() -> string $ Clock:
    sleep!(48h)
    now().to_rfc3339()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(hours_later!(), "1970-01-03T00:00:00Z")
```

`impl ManualClock`

<h3 id="ManualClock.new"><code>pub fn new(start: Timestamp) -&gt; *mut ManualClock</code></h3>

Returns a [`ManualClock`] whose time starts at `start`.

#### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, now}

fn today!() -> string $ Clock:
    now().date().to_iso8601()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(1_800_000_000_000))
$.with(Clock=clock):
    assert_equal(today!(), "2027-01-15")
```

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

A day of the week, in Monday-first order.

### Examples

```hd
use std.time.{Date, Weekday}

d := Date { year: 2026, month: 12, day: 19 }
assert_equal(d.weekday(), Weekday.Saturday)
```

<a id="TimeError"></a>
## `TimeError`

```hd
@error
pub enum TimeError:
    @error("invalid time field $field")
    InvalidField(field: string)
    @error("the value is outside the supported range")
    OutOfRange
    @error("$message")
    Other(message: string)
```

Why calendar fields cannot be turned into a time.

`InvalidField` names the field that is wrong, `OutOfRange` means the result
does not fit, and `Other` carries a message.

### Examples

```hd
use std.time.{Date, TimeError}

assert_equal(Date::from_ordinal(2023, 400), .Err(TimeError.InvalidField("ordinal")))
```

<a id="ParseTimeError"></a>
## `ParseTimeError`

```hd
@error
pub enum ParseTimeError:
    @error("invalid character at position $position")
    InvalidCharacter(position: usize)
    @error("value out of range at position $position")
    OutOfRange(position: usize)
    @error("the text ends at position $position, before the value is complete")
    TooShort(position: usize)
    @error("missing unit at position $position")
    MissingUnit(position: usize)
    @error("unknown unit at position $position")
    UnknownUnit(position: usize)
    @error("not a whole number of nanoseconds at position $position")
    Inexact(position: usize)
    @error("$message")
    Other(message: string)
```

Why time text failed to parse, with the byte position of the problem.

Both [`Duration`] and [`Timestamp`] parsing, and [`DateTime.parse`], return it.

### Examples

```hd
use std.time.{Duration, ParseTimeError}

assert(match "5x".parse::[Duration]():
    .Err(_) => true
    .Ok(_) => false)
```

<a id="Clock"></a>
## `Clock`

```hd
pub trait Clock:
    fn now(&self) -> Timestamp
    fn monotonic(&self) -> Instant
    fn sleep!(&mut self, duration: Duration) -> void
```

The capability to read the time and to wait.

A function that calls [`now`], [`monotonic`], [`elapsed`] or [`sleep`]
declares `$ Clock`. Most code calls those free functions. Implement the
trait only to provide a different clock.

### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, now}

fn stamp!() -> string $ Clock:
    now().to_rfc3339()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(86_400_000))
$.with(Clock=clock):
    assert_equal(stamp!(), "1970-01-02T00:00:00Z")
```

<h3 id="Clock.now"><code>fn now(&amp;self) -&gt; Timestamp</code></h3>

<h3 id="Clock.monotonic"><code>fn monotonic(&amp;self) -&gt; Instant</code></h3>

<h3 id="Clock.sleep"><code>fn sleep!(&amp;mut self, duration: Duration) -&gt; void</code></h3>

<a id="ms"></a>
## `ms`

```hd
@num_suffix
pub fn ms(count: i64) -> Duration
```

The `ms` literal suffix: `250ms` is a `Duration` of 250 milliseconds.

### Examples

```hd
use std.time.{ms, s}
assert_equal(250ms, 250ms)
assert_equal(1000ms, 1s)
```

<a id="s"></a>
## `s`

```hd
@num_suffix
pub fn s(count: i64) -> Duration
```

The `s` literal suffix: `5s` is a `Duration` of 5 seconds.

### Examples

```hd
use std.time.{ms, s}
assert_equal(5s, 5000ms)
```

<a id="minutes"></a>
## `minutes`

```hd
@num_suffix
pub fn minutes(count: i64) -> Duration
```

The `minutes` literal suffix: `90minutes` is a [`Duration`] of 90 minutes.

### Examples

```hd
use std.time.{minutes, s}
assert_equal(2minutes, 120s)
```

<a id="h"></a>
## `h`

```hd
@num_suffix
pub fn h(count: i64) -> Duration
```

The `h` literal suffix: `2h` is a [`Duration`] of 2 hours.

### Examples

```hd
use std.time.{h, minutes}
assert_equal(2h, 120minutes)
```

<a id="now"></a>
## `now`

```hd
pub fn now() -> Timestamp $ Clock
```

Returns the current wall-clock time as a [`Timestamp`].

Use it for a time you store or show. The wall clock can jump when the system
time is changed, so do not use it to measure how long something took. Use
[`monotonic`] for that.

### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, now}

fn year!() -> i32 $ Clock:
    now().date().year

clock := ManualClock::new(Timestamp::from_unix_milliseconds(1_800_000_000_000))
$.with(Clock=clock):
    assert_equal(year!(), 2027)
```

<a id="monotonic"></a>
## `monotonic`

```hd
pub fn monotonic() -> Instant $ Clock
```

Returns the current reading of the monotonic clock as an [`Instant`].

Use it to mark the start of something you will time. Readings only mean
something compared with each other.

### Examples

```hd
use std.time.{Clock, Duration, ManualClock, Timestamp, monotonic, s, sleep}

fn pause!() -> Duration $ Clock:
    start := monotonic()
    sleep!(2s)
    monotonic().since(start)

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(pause!(), 2s)
```

<a id="elapsed"></a>
## `elapsed`

```hd
pub fn elapsed(since: Instant) -> Duration $ Clock
```

Returns how long ago `since` was read from the monotonic clock.

Use it to time a piece of work: take `monotonic()` first, then call
`elapsed`.

### Examples

```hd
use std.time.{Clock, Duration, ManualClock, Timestamp, elapsed, monotonic, ms, sleep}

fn timed!() -> Duration $ Clock:
    start := monotonic()
    sleep!(250ms)
    elapsed(start)

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(timed!(), 250ms)
```

<a id="sleep"></a>
## `sleep`

```hd
pub fn sleep!(duration: Duration) -> void $ Clock
```

Waits until `duration` has passed on the clock.

Only the calling task suspends. A zero duration returns at once.

When every task is waiting, a [`ManualClock`] jumps to the earliest
pending deadline. This task wakes only when the clock reaches its own
deadline. Other tasks may wake first.

### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, h, now, sleep}

fn nap!() -> string $ Clock:
    sleep!(1h)
    now().to_rfc3339()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Clock=clock):
    assert_equal(nap!(), "1970-01-01T01:00:00Z")
```

Reference: [std.time](https://herringtondarkholme.github.io/hd-lang/std/time.html)
