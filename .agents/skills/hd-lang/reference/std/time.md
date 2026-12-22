# Module `std.time`

Measure elapsed time, read the clock and work with calendar dates.

## Choosing a time type

| Type | When to use it |
|---|---|
| `std.time.Duration` | Represent a length of time such as `250ms`, `5s` or `1h30min`. |
| `std.time.Instant` | Measure elapsed time on the monotonic clock, which only moves forward. |
| `std.time.Timestamp` | Store, send or display a point in UTC wall time. |
| `std.time.Date`, `std.time.DateTime` | Represent a calendar date, with or without a time. |

## Reading time and waiting

- Call `std.time.monotonic` before starting work and `std.time.elapsed` afterwards to get a `std.time.Duration`.
- Pass a duration to `std.time.sleep` to wait.
- Read the wall clock with `std.time.now` and display it with `std.time.Timestamp.to_rfc3339`.

## Clocks in tests

A function that reads the clock or sleeps declares `$ Clock`. A program
run by `hd` gets the real `std.time.Clock`. In a test, install `std.time.ManualClock`.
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

## `Duration`

```hd
pub struct Duration:
    # private fields omitted
```

A length of time, counted in whole nanoseconds and never negative.

Write one with a literal suffix (`250ms`, `5s`, `90minutes`, `2h`) or with a
constructor such as `Duration::from_micros`. Durations add, subtract,
compare and scale, and they print in a short form such as `1h30min` or
`250ms`. Use `checked_sub`, `std.time.Duration.saturating_sub` or `std.time.Duration.abs_diff` when the order is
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

### `Duration.milliseconds`

```hd
pub fn milliseconds(count: i64) -> Duration
```

Returns a `std.time.Duration` of `count` milliseconds.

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

### `Duration.seconds`

```hd
pub fn seconds(count: i64) -> Duration
```

Returns a `std.time.Duration` of `count` seconds.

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

### `Duration.from_secs_f64`

```hd
pub fn from_secs_f64(secs: f64) -> Duration
```

Returns the `std.time.Duration` nearest to `secs` seconds, rounded to a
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

### `Duration.checked_add`

```hd
pub fn checked_add(self, rhs: Duration) -> Duration?
```

Adds two durations, or returns `.None` when the sum does not fit.

Use it when the lengths come from outside the program.

#### Panics

`+` panics on overflow instead.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(2s.checked_add(500ms), .Some(2500ms))
```

### `Duration.saturating_add`

```hd
pub fn saturating_add(self, rhs: Duration) -> Duration
```

Adds two durations, stopping at the largest length a `std.time.Duration` can
hold.

#### Panics

Use it for a running total that should never panic.

#### Examples

```hd
use std.time.{s}
assert_equal(1s.saturating_add(1s), 2s)
```

### `Duration.checked_mul`

```hd
pub fn checked_mul(self, rhs: u32) -> Duration?
```

Multiplies by a whole number, or returns `.None` when the result does
not fit.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(250ms.checked_mul(4), .Some(1s))
```

### `Duration.checked_div`

```hd
pub fn checked_div(self, rhs: u32) -> Duration?
```

Divides by a whole number, or returns `.None` when dividing by zero.

Whole nanoseconds are divided, so the result rounds down.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(1s.checked_div(4), .Some(250ms))
assert_equal(1s.checked_div(0), .None)
```

### `Duration.abs_diff`

```hd
pub fn abs_diff(self, rhs: Duration) -> Duration
```

Returns the gap between two durations, whichever is longer.

Use it when you want the distance and the order does not matter.

#### Examples

```hd
use std.time.{s}
assert_equal(2s.abs_diff(5s), 3s)
assert_equal(5s.abs_diff(2s), 3s)
```

### `Duration.as_secs_f64`

```hd
pub fn as_secs_f64(self) -> f64
```

Returns the length in seconds as a floating-point number.

Use it for display or for math with other floats. Very long durations
lose the lowest digits.

#### Examples

```hd
use std.time.{ms}
assert_equal(1500ms.as_secs_f64(), 1.5)
```

### `Duration.div_duration`

```hd
pub fn div_duration(self, rhs: Duration) -> f64
```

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

### `Duration.checked_sub`

```hd
pub fn checked_sub(self, rhs: Duration) -> Duration?
```

Subtracts `rhs`, or returns `.None` when `rhs` is longer.

#### Panics

Use it where `-` would panic because the result would be negative.

#### Examples

```hd
use std.time.{s}
assert_equal(5s.checked_sub(2s), .Some(3s))
assert_equal(2s.checked_sub(5s), .None)
```

### `Duration.saturating_sub`

```hd
pub fn saturating_sub(self, rhs: Duration) -> Duration
```

Subtracts `rhs`, or returns zero when `rhs` is longer.

Use it for "time left" values that should stop at zero.

#### Examples

```hd
use std.time.{s}
assert_equal(5s.saturating_sub(2s), 3s)
assert_equal(2s.saturating_sub(5s), 0s)
```

### `Duration.as_milliseconds`

```hd
pub fn as_milliseconds(self) -> i64
```

Returns the whole milliseconds in the duration, dropping any smaller
part.

Use it when an API wants a millisecond count.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_micros(1999).as_milliseconds(), 1)
```

### `Duration.from_micros`

```hd
pub fn from_micros(count: i64) -> Duration
```

Returns a `std.time.Duration` of `count` microseconds.

#### Panics

#### Panics

A negative count panics, and so does a count too large to store.

#### Examples

```hd
use std.time.{Duration, ms}

assert_equal(Duration::from_micros(1500), 1500ms.checked_div(1000).unwrap())
```

### `Duration.from_nanos`

```hd
pub fn from_nanos(count: i64) -> Duration
```

Returns a `std.time.Duration` of `count` nanoseconds.

#### Panics

#### Panics

A negative count panics.

#### Examples

```hd
use std.time.{Duration, ms}

assert_equal(Duration::from_nanos(1_000_000), 1ms)
```

### `Duration.as_micros`

```hd
pub fn as_micros(self) -> i64
```

Returns the whole microseconds in the duration, dropping any smaller
part.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_nanos(2500).as_micros(), 2)
```

### `Duration.as_nanos`

```hd
pub fn as_nanos(self) -> i64
```

Returns the whole length in nanoseconds.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_micros(2).as_nanos(), 2000)
```

### `Duration.subsec_millis`

```hd
pub fn subsec_millis(self) -> u32
```

Returns the whole milliseconds past the last whole second.

#### Examples

```hd
use std.time.{ms}
assert_equal(2750ms.subsec_millis(), 750)
```

### `Duration.subsec_micros`

```hd
pub fn subsec_micros(self) -> u32
```

Returns the whole microseconds past the last whole second.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_micros(1500500).subsec_micros(), 500500)
```

### `Duration.subsec_nanos`

```hd
pub fn subsec_nanos(self) -> u32
```

Returns the nanoseconds past the last whole second.

#### Examples

```hd
use std.time.{Duration}
assert_equal(Duration::from_nanos(1000000500).subsec_nanos(), 500)
```

### `Duration.is_zero`

```hd
pub fn is_zero(self) -> bool
```

Tells whether the duration is zero.

#### Examples

```hd
use std.time.{Duration, s}
assert(0s.is_zero())
assert(!Duration::from_nanos(1).is_zero())
```

### `Duration.mul_f64`

```hd
pub fn mul_f64(self, factor: f64) -> Duration
```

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

### `Duration.div_f64`

```hd
pub fn div_f64(self, divisor: f64) -> Duration
```

Divides by a float, rounding to the nearest nanosecond.

#### Panics

#### Panics

A negative, NaN or too large result panics.

#### Examples

```hd
use std.time.{ms, s}
assert_equal(3s.div_f64(2.0), 1500ms)
```

- `impl Cli for Duration`
- `impl Parse for Duration`
- `impl Add[Duration] for Duration`
- `impl Mul[u32] for Duration`
- `impl Div[u32] for Duration`
- `impl Sub[Duration] for Duration`
- `impl Display for Duration`
- `impl Debug for Duration`
- `impl Eq for Duration`
- `impl Hash for Duration`
- `impl PartialOrd for Duration`
- `impl Ord for Duration`
- `impl Serialize for Duration`
- `impl Deserialize for Duration`

## `Timestamp`

```hd
pub struct Timestamp:
    # private fields omitted
```

A point on the UTC wall clock, kept to the nanosecond since the Unix epoch.

Use it for a time you store, send, compare or show, such as a file's change
time or the time of a log line. Subtracting two timestamps gives a
`std.time.Duration` through `since`, and adding a `std.time.Duration` moves one forward. Show
a timestamp with `std.time.Timestamp.to_rfc3339`, or split it into calendar fields with
`std.time.Timestamp.to_datetime`. To measure how long something took, use `std.time.Instant`, which does
not jump when the system time changes.

### Examples

```hd
use std.time.{Timestamp, s}

start := Timestamp::from_unix_milliseconds(1_700_000_000_000)
later := start + 90s
assert_equal(later.since(start), 90s)
assert_equal("$start", "2023-11-14T22:13:20Z")
```

### `Timestamp.from_unix_milliseconds`

```hd
pub fn from_unix_milliseconds(millis: i64) -> Timestamp
```

Returns the `std.time.Timestamp` `millis` milliseconds after the Unix epoch.

A negative count gives a time before 1970-01-01.

#### Examples

```hd
use std.time.Timestamp

assert_equal(Timestamp::from_unix_milliseconds(0).to_rfc3339(), "1970-01-01T00:00:00Z")
assert_equal(Timestamp::from_unix_milliseconds(-1000).to_rfc3339(), "1969-12-31T23:59:59Z")
```

### `Timestamp.unix_milliseconds`

```hd
pub fn unix_milliseconds(self) -> i64
```

Returns the whole milliseconds since the Unix epoch, rounding down.

Use it when an API wants an epoch count.

#### Examples

```hd
use std.time.Timestamp

assert_equal(Timestamp::from_unix_milliseconds(1234).unix_milliseconds(), 1234)
```

### `Timestamp.checked_since`

```hd
pub fn checked_since(self, earlier: Timestamp) -> Duration?
```

Returns the time from `earlier` to this timestamp, or `.None` when
`earlier` is later.

Use it when you need to know that the order was wrong.
`std.time.Timestamp.since` gives zero instead.

#### Examples

```hd
use std.time.{Timestamp, ms}

a := Timestamp::from_unix_milliseconds(1000)
b := Timestamp::from_unix_milliseconds(3500)
assert_equal(b.checked_since(a), .Some(2500ms))
assert_equal(a.checked_since(b), .None)
```

### `Timestamp.since`

```hd
pub fn since(self, earlier: Timestamp) -> Duration
```

Returns the time from `earlier` to this timestamp, or zero when
`earlier` is later.

The wall clock can step backwards, so a zero is a normal answer. Use
`std.time.Timestamp.checked_since` to tell zero apart from a reversed pair.

#### Examples

```hd
use std.time.{Timestamp, ms, s}

a := Timestamp::from_unix_milliseconds(1000)
b := Timestamp::from_unix_milliseconds(3500)
assert_equal(b.since(a), 2500ms)
assert_equal(a.since(b), 0s)
```

### `Timestamp.checked_add`

```hd
pub fn checked_add(self, duration: Duration) -> Timestamp?
```

Returns the timestamp `duration` later, or `.None` if it is out of
range.

Use `+` when the timestamp is known to be near the present.

#### Examples

```hd
use std.time.{Timestamp, h}

t := Timestamp::from_unix_milliseconds(0)
assert_equal(t.checked_add(1h).unwrap().to_rfc3339(), "1970-01-01T01:00:00Z")
```

### `Timestamp.checked_sub`

```hd
pub fn checked_sub(self, duration: Duration) -> Timestamp?
```

Returns the timestamp `duration` earlier, or `.None` if it is out of
range.

#### Examples

```hd
use std.time.{Timestamp, h}

t := Timestamp::from_unix_milliseconds(3_600_000)
assert_equal(t.checked_sub(1h).unwrap().to_rfc3339(), "1970-01-01T00:00:00Z")
```

### `Timestamp.date`

```hd
pub fn date(self) -> Date
```

Returns the calendar day of the timestamp in UTC.

#### Panics

Panics when the year does not fit in an `i32`.

#### Examples

```hd
use std.time.{Date, Timestamp}

t := Timestamp::from_unix_milliseconds(86_400_000)
assert_equal(t.date(), Date { year: 1970, month: 1, day: 2 })
```

### `Timestamp.to_rfc3339`

```hd
pub fn to_rfc3339(self) -> string
```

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

### `Timestamp.format`

```hd
pub fn format(self, layout: string) -> string
```

Formats the timestamp in UTC with a strftime layout, such as
`%Y-%m-%d %H:%M`.

Directives are in the fixed C locale, so month and day names are
English. Use `std.time.Timestamp.to_rfc3339` for machine-readable text.

#### Examples

```hd
use std.time.Timestamp

t := Timestamp::from_unix_milliseconds(1_700_000_000_000)
assert_equal(t.format("%Y-%m-%d %H:%M"), "2023-11-14 22:13")
```

### `Timestamp.to_datetime`

```hd
pub fn to_datetime(self, offset: UtcOffset) -> DateTime
```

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

- `impl Add[Duration] for Timestamp`
- `impl Parse for Timestamp`
- `impl Display for Timestamp`
- `impl Debug for Timestamp`
- `impl Eq for Timestamp`
- `impl Hash for Timestamp`
- `impl PartialOrd for Timestamp`
- `impl Ord for Timestamp`
- `impl Serialize for Timestamp`
- `impl Deserialize for Timestamp`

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

### `Date.year`

```hd
pub year: i32
```

The year, with a year 0.

### `Date.month`

```hd
pub month: i32
```

The month, from 1 to 12.

### `Date.day`

```hd
pub day: i32
```

The day of the month.

### `Date.to_iso8601`

```hd
pub fn to_iso8601(self) -> string
```

Returns the date as ISO 8601 text, such as `2026-10-17`.

#### Examples

```hd
use std.time.Date

assert_equal(Date { year: 2026, month: 10, day: 17 }.to_iso8601(), "2026-10-17")
```

### `Date.from_ordinal`

```hd
pub fn from_ordinal(year: i32, ordinal: u16) -> Result[Date, TimeError]
```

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

### `Date.weekday`

```hd
pub fn weekday(self) -> Weekday
```

Returns the day of the week, Monday first.

#### Panics

Panics when the date does not exist.

#### Examples

```hd
use std.time.{Date, Weekday}

assert_equal(Date { year: 2026, month: 12, day: 3 }.weekday(), Weekday.Thursday)
```

### `Date.iso_week`

```hd
pub fn iso_week(self) -> (i64, u8)
```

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

- `impl Debug for Date` (derived)
- `impl Eq for Date` (derived)
- `impl Hash for Date` (derived)
- `impl PartialOrd for Date` (derived)
- `impl Ord for Date` (derived)

## `UtcOffset`

```hd
pub struct UtcOffset:
    pub seconds: i32
```

A fixed number of seconds east of UTC, such as `+01:00` or `-05:00`.

Use it with `std.time.Timestamp.to_datetime` and `std.time.DateTime`. It is a fixed offset,
not a zone: it does not know about daylight saving time.

### Examples

```hd
use std.time.UtcOffset

assert_equal(UtcOffset::utc().seconds, 0)
assert_equal(UtcOffset::from_seconds(-18000).unwrap().seconds, -18000)
```

### `UtcOffset.utc`

```hd
pub fn utc() -> UtcOffset
```

Returns the zero offset.

#### Examples

```hd
use std.time.UtcOffset

assert_equal(UtcOffset::utc().seconds, 0)
```

### `UtcOffset.from_seconds`

```hd
pub fn from_seconds(seconds: i32) -> Result[UtcOffset, TimeError]
```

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

- `impl Debug for UtcOffset` (derived)
- `impl Eq for UtcOffset` (derived)
- `impl Hash for UtcOffset` (derived)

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
"the same time next month". Get one from `std.time.Timestamp.to_datetime` or by
parsing text with `std.time.DateTime.parse`. Compare two with `<`; the order follows
the instant they name. To store or send a point in time, convert it back
with `std.time.DateTime.to_timestamp`.

### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2026-01-31 09:00", "%F %R").unwrap()
next := start.add_months(1).unwrap()
assert_equal(next.format("%F %R"), "2026-02-28 09:00")
```

### `DateTime.parse`

```hd
pub fn parse(text: string, layout: string) -> Result[DateTime, ParseTimeError]
```

Parses text with a strftime layout, such as `%Y-%m-%d %H:%M`.

Use it for dates in a known, fixed shape. For RFC 3339 text, parse a
`std.time.Timestamp` instead.

#### Errors

Returns a `std.time.ParseTimeError` with the byte position of the first mismatch.

#### Examples

```hd
use std.time.DateTime

parsed := DateTime::parse("2026-12-19 14:30", "%F %R").unwrap()
assert_equal(parsed.hour, 14)
assert_equal(parsed.minute, 30)
assert(DateTime::parse("not a date", "%F").is_err())
```

### `DateTime.to_timestamp`

```hd
pub fn to_timestamp(self) -> Result[Timestamp, TimeError]
```

Converts the fields to a `std.time.Timestamp`, keeping the nanoseconds.

#### Errors

Returns a `std.time.TimeError` when a field is invalid, such as day 31 of April.

#### Examples

```hd
use std.time.DateTime

moment := DateTime::parse("1970-01-01T01:00:00+0100", "%FT%T%z").unwrap()
assert_equal(moment.to_timestamp().unwrap().unix_milliseconds(), 0)
```

### `DateTime.weekday`

```hd
pub fn weekday(self) -> Weekday
```

Returns the day of the week of the date, Monday first.

#### Examples

```hd
use std.time.{DateTime, Weekday}

assert_equal(DateTime::parse("2026-12-19", "%F").unwrap().weekday(), Weekday.Saturday)
```

### `DateTime.day_of_year`

```hd
pub fn day_of_year(self) -> u16
```

Returns the day of the year, where January 1 is day 1.

#### Examples

```hd
use std.time.DateTime

assert_equal(DateTime::parse("2024-03-01", "%F").unwrap().day_of_year(), 61)
```

### `DateTime.to_offset`

```hd
pub fn to_offset(self, offset: UtcOffset) -> Result[DateTime, TimeError]
```

Returns the same instant shown at another fixed offset.

#### Errors

Returns a `std.time.TimeError` when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.{DateTime, UtcOffset}

start := DateTime::parse("2026-12-31T23:30:00-0500", "%FT%T%z").unwrap()
moved := start.to_offset(UtcOffset::from_seconds(3600).unwrap()).unwrap()
assert_equal(moved.format("%FT%T%z"), "2027-01-01T05:30:00+0100")
```

### `DateTime.to_utc`

```hd
pub fn to_utc(self) -> Result[DateTime, TimeError]
```

Returns the same instant shown in UTC.

#### Errors

Returns a `std.time.TimeError` when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2026-01-01T00:30:00+0100", "%FT%T%z").unwrap()
assert_equal(start.to_utc().unwrap().format("%FT%T%z"), "2025-12-31T23:30:00+0000")
```

### `DateTime.add_days`

```hd
pub fn add_days(self, days: i64) -> Result[DateTime, TimeError]
```

Moves the calendar date by `days`, keeping the clock time and offset.

It moves by calendar days, not by 24-hour steps. Use
`Timestamp + Duration` for elapsed time.

#### Errors

Returns a `std.time.TimeError` when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2024-02-28 09:00", "%F %R").unwrap()
assert_equal(start.add_days(1).unwrap().format("%F %R"), "2024-02-29 09:00")
assert_equal(start.add_days(-59).unwrap().format("%F %R"), "2023-12-31 09:00")
```

### `DateTime.add_months`

```hd
pub fn add_months(self, months: i64) -> Result[DateTime, TimeError]
```

Moves the calendar month by `months`, using the last day of the month
when the day does not exist.

#### Errors

Returns a `std.time.TimeError` when the fields are invalid or the result is out
of range.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2024-01-31 09:00", "%F %R").unwrap()
assert_equal(start.add_months(1).unwrap().format("%F"), "2024-02-29")
assert_equal(start.add_months(-2).unwrap().format("%F"), "2023-11-30")
```

### `DateTime.days_until`

```hd
pub fn days_until(self, other: DateTime) -> Result[i64, TimeError]
```

Returns the calendar days from this date to `other`'s, ignoring clock
times and offsets.

It counts calendar days, not elapsed time: 23:59 to the next day's 00:00
is one day.

#### Errors

Returns a `std.time.TimeError` when either value has an invalid field.

#### Examples

```hd
use std.time.DateTime

start := DateTime::parse("2026-12-31 23:59", "%F %R").unwrap()
assert_equal(start.days_until(DateTime::parse("2027-01-01 00:00", "%F %R").unwrap()), .Ok(1))
assert_equal(start.days_until(DateTime::parse("2026-12-01 12:00", "%F %R").unwrap()), .Ok(-30))
```

### `DateTime.format`

```hd
pub fn format(self, layout: string) -> string
```

Formats the fields with a strftime layout, such as `%Y-%m-%d %H:%M`.

Directives use the fixed C locale, so names are English.

#### Examples

```hd
use std.time.DateTime

moment := DateTime::parse("2026-12-19 14:30", "%F %R").unwrap()
assert_equal(moment.format("%d/%m/%Y"), "19/12/2026")
```

- `impl Eq for DateTime`
- `impl Hash for DateTime`
- `impl PartialOrd for DateTime`
- `impl Ord for DateTime`
- `impl Debug for DateTime` (derived)

## `Instant`

```hd
pub struct Instant:
    # private fields omitted
```

A reading of the monotonic clock, used to measure how long something took.

An `Instant` only means something next to another one from the same clock;
it is not a date. Take one with `monotonic()`, then subtract with `since` or
call `std.time.elapsed`. It never goes backwards, unlike `std.time.Timestamp`.

### Examples

```hd
use std.time.{Instant, ms, s}

a := Instant::from_milliseconds(1000)
b := a + 250ms
assert_equal(b.since(a), 250ms)
assert_equal(a.since(b), 0s)
```

### `Instant.from_milliseconds`

```hd
pub fn from_milliseconds(millis: i64) -> Instant
```

Returns the `std.time.Instant` `millis` milliseconds from the clock's origin.

Use it in tests. Real readings come from `monotonic()`.

#### Examples

```hd
use std.time.Instant

assert_equal(Instant::from_milliseconds(5).as_milliseconds(), 5)
```

### `Instant.as_milliseconds`

```hd
pub fn as_milliseconds(self) -> i64
```

Returns the whole milliseconds from the clock's origin, rounding down.

#### Examples

```hd
use std.time.Instant

assert_equal(Instant::from_milliseconds(1500).as_milliseconds(), 1500)
```

### `Instant.checked_since`

```hd
pub fn checked_since(self, earlier: Instant) -> Duration?
```

Returns the time from `earlier`, or `.None` when `earlier` is later.

#### Examples

```hd
use std.time.{Instant, ms}

a := Instant::from_milliseconds(1000)
b := Instant::from_milliseconds(1750)
assert_equal(b.checked_since(a), .Some(750ms))
assert_equal(a.checked_since(b), .None)
```

### `Instant.since`

```hd
pub fn since(self, earlier: Instant) -> Duration
```

Returns the time from `earlier`, or zero when `earlier` is later.

#### Examples

```hd
use std.time.{Instant, ms, s}

a := Instant::from_milliseconds(1000)
b := Instant::from_milliseconds(1750)
assert_equal(b.since(a), 750ms)
assert_equal(a.since(b), 0s)
```

### `Instant.checked_add`

```hd
pub fn checked_add(self, duration: Duration) -> Instant?
```

Returns the instant `duration` later, or `.None` if it is out of range.

#### Examples

```hd
use std.time.{Instant, s}

assert_equal(Instant::from_milliseconds(0).checked_add(2s), .Some(Instant::from_milliseconds(2000)))
```

### `Instant.checked_sub`

```hd
pub fn checked_sub(self, duration: Duration) -> Instant?
```

Returns the instant `duration` earlier, or `.None` if it is out of
range.

#### Examples

```hd
use std.time.{Instant, s}

assert_equal(Instant::from_milliseconds(2000).checked_sub(2s), .Some(Instant::from_milliseconds(0)))
```

- `impl Add[Duration] for Instant`
- `impl Sub[Duration] for Instant`
- `impl Debug for Instant`
- `impl Eq for Instant`
- `impl Hash for Instant`
- `impl PartialOrd for Instant`
- `impl Ord for Instant`
- `impl Serialize for Instant`
- `impl Deserialize for Instant`

## `ManualClock`

```hd
pub struct ManualClock:
    # private fields omitted
```

A clock for tests that moves only when the code under test sleeps.

Install it as the `std.time.Clock` and a test that waits for hours finishes at once.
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

### `ManualClock.new`

```hd
pub fn new(start: Timestamp) -> *mut ManualClock
```

Returns a `std.time.ManualClock` whose time starts at `start`.

#### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, now}

fn today!() -> string $ Clock:
    now().date().to_iso8601()

clock := ManualClock::new(Timestamp::from_unix_milliseconds(1_800_000_000_000))
$.with(Clock=clock):
    assert_equal(today!(), "2027-01-15")
```

- `impl Debug for ManualClock`
- `impl Clock for ManualClock`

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

- `impl Debug for Weekday` (derived)
- `impl Eq for Weekday` (derived)
- `impl Hash for Weekday` (derived)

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

- `impl Display for TimeError`
- `impl Error for TimeError`
- `impl Debug for TimeError` (derived)
- `impl Eq for TimeError` (derived)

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

Both `std.time.Duration` and `std.time.Timestamp` parsing, and `std.time.DateTime.parse`, return it.

### Examples

```hd
use std.time.{Duration, ParseTimeError}

assert(match "5x".parse::[Duration]():
    .Err(_) => true
    .Ok(_) => false)
```

- `impl Display for ParseTimeError`
- `impl Error for ParseTimeError`
- `impl Debug for ParseTimeError` (derived)
- `impl Eq for ParseTimeError` (derived)

## `Clock`

```hd
pub trait Clock:
    fn now(&self) -> Timestamp
    fn monotonic(&self) -> Instant
    fn sleep!(&mut self, duration: Duration) -> void
```

The capability to read the time and to wait.

A function that calls `std.time.now`, `std.time.monotonic`, `std.time.elapsed` or `std.time.sleep`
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

## `minutes`

```hd
@num_suffix
pub fn minutes(count: i64) -> Duration
```

The `minutes` literal suffix: `90minutes` is a `std.time.Duration` of 90 minutes.

### Examples

```hd
use std.time.{minutes, s}
assert_equal(2minutes, 120s)
```

## `h`

```hd
@num_suffix
pub fn h(count: i64) -> Duration
```

The `h` literal suffix: `2h` is a `std.time.Duration` of 2 hours.

### Examples

```hd
use std.time.{h, minutes}
assert_equal(2h, 120minutes)
```

## `now`

```hd
pub fn now() -> Timestamp $ Clock
```

Returns the current wall-clock time as a `std.time.Timestamp`.

Use it for a time you store or show. The wall clock can jump when the system
time is changed, so do not use it to measure how long something took. Use
`std.time.monotonic` for that.

### Examples

```hd
use std.time.{Clock, ManualClock, Timestamp, now}

fn year!() -> i32 $ Clock:
    now().date().year

clock := ManualClock::new(Timestamp::from_unix_milliseconds(1_800_000_000_000))
$.with(Clock=clock):
    assert_equal(year!(), 2027)
```

## `monotonic`

```hd
pub fn monotonic() -> Instant $ Clock
```

Returns the current reading of the monotonic clock as an `std.time.Instant`.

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

## `sleep`

```hd
pub fn sleep!(duration: Duration) -> void $ Clock
```

Waits until `duration` has passed on the clock.

Only the calling task suspends. A zero duration returns at once.

When every task is waiting, a `std.time.ManualClock` jumps to the earliest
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
