# Module `std.time`

Time: `Duration` and its suffixes, the capability `Clock`, `Timestamp`, `Instant`, and `Date`.

## Structs

- [`Duration`](#Duration): A distance in time, as a count of whole nanoseconds, never negative.
- [`Timestamp`](#Timestamp): A point in UTC time, preserving nanoseconds since the Unix epoch.
- [`Date`](#Date): A calendar day in UTC, in the proleptic Gregorian calendar.
- [`UtcOffset`](#UtcOffset): A fixed number of seconds east of UTC.
- [`DateTime`](#DateTime): A broken-down time in the proleptic Gregorian calendar.
- [`Instant`](#Instant): A reading of the monotonic clock, for measuring intervals.
- [`ManualClock`](#ManualClock): The deterministic `Clock` provider: virtual time that a test advances.

## Enums

- [`Weekday`](#Weekday): A weekday in Monday-first order.
- [`TimeError`](#TimeError): Why calendar components cannot be converted to a timestamp.
- [`ParseTimeError`](#ParseTimeError): Why time text failed to parse: the kind, and the byte position.

## Traits

- [`Clock`](#Clock): The host capability to read the clock and to wait: `now`, `monotonic`, and `sleep!`.

## Functions

- [`ms`](#ms): The `ms` suffix: a `Duration` of that many milliseconds, as in `250ms`.
- [`s`](#s): The `s` suffix: a `Duration` of that many seconds, as in `5s`.
- [`minutes`](#minutes): A `Duration` of `count` minutes; the `90minutes` literal calls it.
- [`h`](#h): The `h` suffix: a `Duration` of that many hours, as in `2h`.
- [`now`](#now): Returns the current wall-clock time as a `Timestamp`.
- [`monotonic`](#monotonic): Returns the current reading of the monotonic clock as an `Instant`.
- [`elapsed`](#elapsed): Returns the time that has passed on the monotonic clock since `since`.
- [`sleep`](#sleep): Completes once `duration` has passed on the clock.

<a id="Duration"></a>
## `Duration`

```hd
pub struct Duration:
    # private fields omitted
```

A distance in time, as a count of whole nanoseconds, never negative.
See [std-time.duration.nanosecond-storage](spec/std/time.md#r-std-time.duration.nanosecond-storage).

<a id="Duration.milliseconds"></a>
### `Duration.milliseconds`

```hd
pub fn milliseconds(count: i64) -> Duration
```

Returns a `Duration` of that many milliseconds. A negative count panics.
See [std-time.duration.negative-count](spec/std/time.md#r-std-time.duration.negative-count).

<a id="Duration.seconds"></a>
### `Duration.seconds`

```hd
pub fn seconds(count: i64) -> Duration
```

Returns a `Duration` of that many seconds. A negative count panics.
See [std-time.duration.negative-count](spec/std/time.md#r-std-time.duration.negative-count).

<a id="Duration.from_secs_f64"></a>
### `Duration.from_secs_f64`

```hd
pub fn from_secs_f64(secs: f64) -> Duration
```

Returns the nearest nanosecond to `secs` seconds, ties to even; a negative, NaN or out-of-range input panics.
See [std-time.duration.from-secs-f64.nanoseconds](spec/std/time.md#r-std-time.duration.from-secs-f64.nanoseconds).

<a id="Duration.checked_add"></a>
### `Duration.checked_add`

```hd
pub fn checked_add(self, rhs: Duration) -> Duration?
```

Adds two durations, returning none when their nanoseconds overflow.
See [std-time.duration.checked-add.nanoseconds](spec/std/time.md#r-std-time.duration.checked-add.nanoseconds).

<a id="Duration.saturating_add"></a>
### `Duration.saturating_add`

```hd
pub fn saturating_add(self, rhs: Duration) -> Duration
```

Adds two durations, clamping at the maximum representable duration.
See [std-time.duration.saturating-add.nanoseconds](spec/std/time.md#r-std-time.duration.saturating-add.nanoseconds).

<a id="Duration.checked_mul"></a>
### `Duration.checked_mul`

```hd
pub fn checked_mul(self, rhs: u32) -> Duration?
```

Multiplies by a nonnegative scalar, returning none on overflow.
See [std-time.duration.checked-mul.nanoseconds](spec/std/time.md#r-std-time.duration.checked-mul.nanoseconds).

<a id="Duration.checked_div"></a>
### `Duration.checked_div`

```hd
pub fn checked_div(self, rhs: u32) -> Duration?
```

Divides whole nanoseconds by a scalar, returning none for zero.
See [std-time.duration.checked-div.nanoseconds](spec/std/time.md#r-std-time.duration.checked-div.nanoseconds).

<a id="Duration.abs_diff"></a>
### `Duration.abs_diff`

```hd
pub fn abs_diff(self, rhs: Duration) -> Duration
```

The nonnegative distance between two durations.
See [std-time.duration.abs-diff](spec/std/time.md#r-std-time.duration.abs-diff).

<a id="Duration.as_secs_f64"></a>
### `Duration.as_secs_f64`

```hd
pub fn as_secs_f64(self) -> f64
```

The duration in floating-point seconds, including its nanosecond fraction.
See [std-time.duration.as-secs-f64.nanoseconds](spec/std/time.md#r-std-time.duration.as-secs-f64.nanoseconds).

<a id="Duration.div_duration"></a>
### `Duration.div_duration`

```hd
pub fn div_duration(self, rhs: Duration) -> f64
```

The floating-point ratio of two durations, including IEEE zero-divisor results.
See [std-time.duration.div-duration.nanoseconds](spec/std/time.md#r-std-time.duration.div-duration.nanoseconds).

<a id="Duration.checked_sub"></a>
### `Duration.checked_sub`

```hd
pub fn checked_sub(self, rhs: Duration) -> Duration?
```

The duration minus `rhs`, or `.None` when `rhs` is the longer one.
See [std-time.duration.checked-sub](spec/std/time.md#r-std-time.duration.checked-sub).

<a id="Duration.saturating_sub"></a>
### `Duration.saturating_sub`

```hd
pub fn saturating_sub(self, rhs: Duration) -> Duration
```

The duration minus `rhs`, or zero when `rhs` is the longer one.
See [std-time.duration.saturating-sub](spec/std/time.md#r-std-time.duration.saturating-sub).

<a id="Duration.as_milliseconds"></a>
### `Duration.as_milliseconds`

```hd
pub fn as_milliseconds(self) -> i64
```

Whole milliseconds in the duration, discarding a smaller fraction.
See [std-time.duration.as-milliseconds](spec/std/time.md#r-std-time.instant.floor-milliseconds).

<a id="Duration.from_micros"></a>
### `Duration.from_micros`

```hd
pub fn from_micros(count: i64) -> Duration
```

Returns a duration of `count` microseconds; negative counts and overflow panic.
See [std-time.duration.from-micros](spec/std/time.md#r-std-time.duration.from-micros).

<a id="Duration.from_nanos"></a>
### `Duration.from_nanos`

```hd
pub fn from_nanos(count: i64) -> Duration
```

Returns a duration of `count` nanoseconds; a negative count panics.
See [std-time.duration.from-nanos](spec/std/time.md#r-std-time.duration.from-nanos).

<a id="Duration.as_micros"></a>
### `Duration.as_micros`

```hd
pub fn as_micros(self) -> i64
```

Whole microseconds, discarding a smaller fraction.
See [std-time.duration.as-micros](spec/std/time.md#r-std-time.duration.as-micros).

<a id="Duration.as_nanos"></a>
### `Duration.as_nanos`

```hd
pub fn as_nanos(self) -> i64
```

The complete nanosecond count.
See [std-time.duration.as-nanos](spec/std/time.md#r-std-time.duration.as-nanos).

<a id="Duration.subsec_millis"></a>
### `Duration.subsec_millis`

```hd
pub fn subsec_millis(self) -> u32
```

Whole milliseconds within the final second.
See [std-time.duration.subsec](spec/std/time.md#r-std-time.duration.subsec).

<a id="Duration.subsec_micros"></a>
### `Duration.subsec_micros`

```hd
pub fn subsec_micros(self) -> u32
```

Whole microseconds within the final second.
See [std-time.duration.subsec](spec/std/time.md#r-std-time.duration.subsec).

<a id="Duration.subsec_nanos"></a>
### `Duration.subsec_nanos`

```hd
pub fn subsec_nanos(self) -> u32
```

Nanoseconds within the final second.
See [std-time.duration.subsec](spec/std/time.md#r-std-time.duration.subsec).

<a id="Duration.is_zero"></a>
### `Duration.is_zero`

```hd
pub fn is_zero(self) -> bool
```

True exactly for a zero duration.
See [std-time.duration.is-zero](spec/std/time.md#r-std-time.duration.is-zero).

<a id="Duration.mul_f64"></a>
### `Duration.mul_f64`

```hd
pub fn mul_f64(self, factor: f64) -> Duration
```

Multiplies in floating-point seconds, rounding the result to nanoseconds.
See [std-time.duration.mul-f64](spec/std/time.md#r-std-time.duration.mul-f64).

<a id="Duration.div_f64"></a>
### `Duration.div_f64`

```hd
pub fn div_f64(self, divisor: f64) -> Duration
```

Divides in floating-point seconds, rounding the result to nanoseconds.
See [std-time.duration.div-f64](spec/std/time.md#r-std-time.duration.div-f64).

<a id="ms"></a>
## `ms`

```hd
pub fn ms(count: i64) -> Duration
```

The `ms` suffix: a `Duration` of that many milliseconds, as in `250ms`.
See [std-time.suffix.std.ms](spec/std/time.md#r-std-time.suffix.std.ms).

<a id="s"></a>
## `s`

```hd
pub fn s(count: i64) -> Duration
```

The `s` suffix: a `Duration` of that many seconds, as in `5s`.
See [std-time.suffix.std.s](spec/std/time.md#r-std-time.suffix.std.s).

<a id="minutes"></a>
## `minutes`

```hd
pub fn minutes(count: i64) -> Duration
```

A `Duration` of `count` minutes; the `90minutes` literal calls it.
See [std-time.suffix.std.minutes-suffix](spec/std/time.md#r-std-time.suffix.std.minutes-suffix).

<a id="h"></a>
## `h`

```hd
pub fn h(count: i64) -> Duration
```

The `h` suffix: a `Duration` of that many hours, as in `2h`.
See [std-time.suffix.std.h](spec/std/time.md#r-std-time.suffix.std.h).

<a id="Clock"></a>
## `Clock`

```hd
pub trait Clock:
    fn now(&self) -> Timestamp
    fn monotonic(&self) -> Instant
    fn sleep!(&mut self, duration: Duration) -> void
```

The host capability to read the clock and to wait: `now`, `monotonic`, and `sleep!`.
See [std-time.clock.decl-ref](spec/std/time.md#r-std-time.clock.decl-ref).

<a id="now"></a>
## `now`

```hd
pub fn now() -> Timestamp $ Clock
```

Returns the current wall-clock time as a `Timestamp`.
See [std-time.helper.now](spec/std/time.md#r-std-time.helper.now).

<a id="monotonic"></a>
## `monotonic`

```hd
pub fn monotonic() -> Instant $ Clock
```

Returns the current reading of the monotonic clock as an `Instant`.
See [std-time.helper.monotonic](spec/std/time.md#r-std-time.helper.monotonic).

<a id="elapsed"></a>
## `elapsed`

```hd
pub fn elapsed(since: Instant) -> Duration $ Clock
```

Returns the time that has passed on the monotonic clock since `since`.
See [std-time.helper.elapsed](spec/std/time.md#r-std-time.helper.elapsed).

<a id="sleep"></a>
## `sleep`

```hd
pub fn sleep!(duration: Duration) -> void $ Clock
```

Completes once `duration` has passed on the clock.
See [std-time.helper.sleep](spec/std/time.md#r-std-time.helper.sleep).

<a id="Timestamp"></a>
## `Timestamp`

```hd
pub struct Timestamp:
    # private fields omitted
```

A point in UTC time, preserving nanoseconds since the Unix epoch.
See [std-time.timestamp.normalized-parts](spec/std/time.md#r-std-time.timestamp.normalized-parts).

<a id="Timestamp.from_unix_milliseconds"></a>
### `Timestamp.from_unix_milliseconds`

```hd
pub fn from_unix_milliseconds(millis: i64) -> Timestamp
```

Returns the timestamp holding `millis` milliseconds since the Unix epoch.
See [std-time.timestamp.api-checked](spec/std/time.md#r-std-time.timestamp.api-checked).

<a id="Timestamp.unix_milliseconds"></a>
### `Timestamp.unix_milliseconds`

```hd
pub fn unix_milliseconds(self) -> i64
```

Whole milliseconds since the epoch, flooring a smaller fraction.
See [std-time.timestamp.floor-milliseconds](spec/std/time.md#r-std-time.timestamp.floor-milliseconds).

<a id="Timestamp.checked_since"></a>
### `Timestamp.checked_since`

```hd
pub fn checked_since(self, earlier: Timestamp) -> Duration?
```

The distance from `earlier`, or none when reversed or outside Duration's range.
See [std-time.timestamp.checked-since-nanoseconds](spec/std/time.md#r-std-time.timestamp.checked-since-nanoseconds).

<a id="Timestamp.since"></a>
### `Timestamp.since`

```hd
pub fn since(self, earlier: Timestamp) -> Duration
```

The distance from `earlier`, clamped to zero or Duration's maximum.
See [std-time.timestamp.since-nanoseconds](spec/std/time.md#r-std-time.timestamp.since-nanoseconds).

<a id="Timestamp.checked_add"></a>
### `Timestamp.checked_add`

```hd
pub fn checked_add(self, duration: Duration) -> Timestamp?
```

Moves forward, returning none only if the seconds field overflows.
See [std-time.timestamp.checked-add.seconds-domain](spec/std/time.md#r-std-time.timestamp.checked-add.seconds-domain).

<a id="Timestamp.checked_sub"></a>
### `Timestamp.checked_sub`

```hd
pub fn checked_sub(self, duration: Duration) -> Timestamp?
```

Moves backward, returning none only if the seconds field overflows.
See [std-time.timestamp.checked-sub.seconds-domain](spec/std/time.md#r-std-time.timestamp.checked-sub.seconds-domain).

<a id="Timestamp.date"></a>
### `Timestamp.date`

```hd
pub fn date(self) -> Date
```

The calendar day of the timestamp in UTC.
See [std-time.timestamp.api-checked](spec/std/time.md#r-std-time.timestamp.api-checked).

<a id="Timestamp.to_rfc3339"></a>
### `Timestamp.to_rfc3339`

```hd
pub fn to_rfc3339(self) -> string
```

RFC 3339 text in UTC, preserving fractional precision.
See [std-time.timestamp.api-checked](spec/std/time.md#r-std-time.timestamp.api-checked).

<a id="Timestamp.format"></a>
### `Timestamp.format`

```hd
pub fn format(self, layout: string) -> string
```

The timestamp in UTC, using a strftime layout.
See [std-time.format.utc](spec/std/time.md#r-std-time.format.utc).

<a id="Timestamp.to_datetime"></a>
### `Timestamp.to_datetime`

```hd
pub fn to_datetime(self, offset: UtcOffset) -> DateTime
```

Splits the timestamp into calendar fields without losing nanoseconds.
See [std-time.datetime.to-datetime](spec/std/time.md#r-std-time.datetime.to-datetime).

<a id="Date"></a>
## `Date`

```hd
pub struct Date:
    pub year: i32
    pub month: i32
    pub day: i32
```

A calendar day in UTC, in the proleptic Gregorian calendar.
See [std-time.date.decl-struct](spec/std/time.md#r-std-time.date.decl-struct).

<a id="Date.year"></a>
### `Date.year`

```hd
pub year: i32
```

The year, with a year 0.
See [std-time.date.decl-struct](spec/std/time.md#r-std-time.date.decl-struct).

<a id="Date.month"></a>
### `Date.month`

```hd
pub month: i32
```

The month, from 1 to 12.
See [std-time.date.decl-struct](spec/std/time.md#r-std-time.date.decl-struct).

<a id="Date.day"></a>
### `Date.day`

```hd
pub day: i32
```

The day of the month.
See [std-time.date.decl-struct](spec/std/time.md#r-std-time.date.decl-struct).

<a id="Date.to_iso8601"></a>
### `Date.to_iso8601`

```hd
pub fn to_iso8601(self) -> string
```

The date as ISO 8601 text, as `2026-10-17`.
See [std-time.date.iso8601](spec/std/time.md#r-std-time.date.iso8601).

<a id="Date.from_ordinal"></a>
### `Date.from_ordinal`

```hd
pub fn from_ordinal(year: i32, ordinal: u16) -> Result[Date, TimeError]
```

The date of day `ordinal` of `year`, where January 1 is day 1.

Example `doc std.time.Date.from_ordinal[0]`:
```hd
use std.testing.assert_equal
use std.time.{Date, TimeError}

assert_equal(Date::from_ordinal(2024, 60), .Ok(Date { year: 2024, month: 2, day: 29 }))
assert_equal(Date::from_ordinal(2023, 366), .Err(TimeError.InvalidField("ordinal")))
```
See [std-time.date.from-ordinal](spec/std/time.md#r-std-time.date.from-ordinal).

<a id="Date.weekday"></a>
### `Date.weekday`

```hd
pub fn weekday(self) -> Weekday
```

The weekday of this date, with Monday first; panics when the date does not exist.

Example `doc std.time.Date.weekday[0]`:
```hd
use std.testing.assert_equal
use std.time.{Date, Weekday}

assert_equal(Date { year: 2026, month: 12, day: 3 }.weekday(), Weekday.Thursday)
```
See [std-time.date.weekday](spec/std/time.md#r-std-time.date.weekday).

<a id="Date.iso_week"></a>
### `Date.iso_week`

```hd
pub fn iso_week(self) -> (i64, u8)
```

The ISO 8601 week-numbering year and week, from 1 to 53; panics when the date does not exist.

Example `doc std.time.Date.iso_week[0]`:
```hd
use std.testing.assert_equal
use std.time.Date

assert_equal(Date { year: 2021, month: 1, day: 3 }.iso_week(), (2020, 53))
assert_equal(Date { year: 2019, month: 12, day: 30 }.iso_week(), (2020, 1))
```
See [std-time.date.iso-week](spec/std/time.md#r-std-time.date.iso-week).

<a id="UtcOffset"></a>
## `UtcOffset`

```hd
pub struct UtcOffset:
    pub seconds: i32
```

A fixed number of seconds east of UTC.
See [std-time.offset.decl](spec/std/time.md#r-std-time.offset.decl).

<a id="UtcOffset.utc"></a>
### `UtcOffset.utc`

```hd
pub fn utc() -> UtcOffset
```

The zero offset, with no local-zone lookup.
See [std-time.offset.utc](spec/std/time.md#r-std-time.offset.utc).

<a id="UtcOffset.from_seconds"></a>
### `UtcOffset.from_seconds`

```hd
pub fn from_seconds(seconds: i32) -> Result[UtcOffset, TimeError]
```

A fixed offset strictly less than one day in either direction.
See [std-time.offset.from-seconds](spec/std/time.md#r-std-time.offset.from-seconds).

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
See [std-time.weekday.decl](spec/std/time.md#r-std-time.weekday.decl).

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
See [std-time.datetime.decl](spec/std/time.md#r-std-time.datetime.decl).

<a id="DateTime.parse"></a>
### `DateTime.parse`

```hd
pub fn parse(text: string, layout: string) -> Result[DateTime, ParseTimeError]
```

Parses a broken-down time using a strftime layout.
See [std-time.datetime.parse](spec/std/time.md#r-std-time.datetime.parse).

<a id="DateTime.to_timestamp"></a>
### `DateTime.to_timestamp`

```hd
pub fn to_timestamp(self) -> Result[Timestamp, TimeError]
```

Converts these fields to a timestamp without losing nanoseconds.
See [std-time.datetime.timestamp-fraction](spec/std/time.md#r-std-time.datetime.timestamp-fraction).

<a id="DateTime.weekday"></a>
### `DateTime.weekday`

```hd
pub fn weekday(self) -> Weekday
```

The weekday of this calendar date, with Monday first.
See [std-time.datetime.weekday](spec/std/time.md#r-std-time.datetime.weekday).

<a id="DateTime.day_of_year"></a>
### `DateTime.day_of_year`

```hd
pub fn day_of_year(self) -> u16
```

The ordinal day of the year, starting at one.
See [std-time.datetime.day-of-year](spec/std/time.md#r-std-time.datetime.day-of-year).

<a id="DateTime.to_offset"></a>
### `DateTime.to_offset`

```hd
pub fn to_offset(self, offset: UtcOffset) -> Result[DateTime, TimeError]
```

The same instant at another fixed offset, with the nanosecond kept and no zone name.

Example `doc std.time.DateTime.to_offset[0]`:
```hd
use std.testing.assert_equal
use std.time.{DateTime, UtcOffset}

start := DateTime::parse("2026-12-31T23:30:00-0500", "%FT%T%z").unwrap()
moved := start.to_offset(UtcOffset::from_seconds(3600).unwrap()).unwrap()
assert_equal(moved.format("%FT%T%z"), "2027-01-01T05:30:00+0100")
```
See [std-time.datetime.to-offset](spec/std/time.md#r-std-time.datetime.to-offset).

<a id="DateTime.to_utc"></a>
### `DateTime.to_utc`

```hd
pub fn to_utc(self) -> Result[DateTime, TimeError]
```

The same instant in UTC, with the nanosecond kept and no zone name.

Example `doc std.time.DateTime.to_utc[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2026-01-01T00:30:00+0100", "%FT%T%z").unwrap()
assert_equal(start.to_utc().unwrap().format("%FT%T%z"), "2025-12-31T23:30:00+0000")
```
See [std-time.datetime.to-utc](spec/std/time.md#r-std-time.datetime.to-utc).

<a id="DateTime.add_days"></a>
### `DateTime.add_days`

```hd
pub fn add_days(self, days: i64) -> Result[DateTime, TimeError]
```

Moves the local calendar date by `days`, keeping the clock, offset and zone name.

Example `doc std.time.DateTime.add_days[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2024-02-28 09:00", "%F %R").unwrap()
assert_equal(start.add_days(1).unwrap().format("%F %R"), "2024-02-29 09:00")
assert_equal(start.add_days(-59).unwrap().format("%F %R"), "2023-12-31 09:00")
```
See [std-time.datetime.add-days](spec/std/time.md#r-std-time.datetime.add-days).

<a id="DateTime.add_months"></a>
### `DateTime.add_months`

```hd
pub fn add_months(self, months: i64) -> Result[DateTime, TimeError]
```

Moves the local calendar month by `months`, using the month's last day when the day does not exist.

Example `doc std.time.DateTime.add_months[0]`:
```hd
use std.testing.assert_equal
use std.time.DateTime

start := DateTime::parse("2024-01-31 09:00", "%F %R").unwrap()
assert_equal(start.add_months(1).unwrap().format("%F"), "2024-02-29")
assert_equal(start.add_months(-2).unwrap().format("%F"), "2023-11-30")
```
See [std-time.datetime.add-months](spec/std/time.md#r-std-time.datetime.add-months).

<a id="DateTime.days_until"></a>
### `DateTime.days_until`

```hd
pub fn days_until(self, other: DateTime) -> Result[i64, TimeError]
```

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
See [std-time.datetime.days-until](spec/std/time.md#r-std-time.datetime.days-until).

<a id="DateTime.format"></a>
### `DateTime.format`

```hd
pub fn format(self, layout: string) -> string
```

Formats these fields using the fixed C-locale strftime directives.
See [std-time.format.strftime](spec/std/time.md#r-std-time.format.strftime).

<a id="TimeError"></a>
## `TimeError`

```hd
pub enum TimeError:
    InvalidField(field: string)
    OutOfRange
    Other(message: string)
```

Why calendar components cannot be converted to a timestamp.
See [std-time.time-error.decl](spec/std/time.md#r-std-time.time-error.decl).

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
See [std-time.parse-error.declared-other](spec/std/time.md#r-std-time.parse-error.declared-other).

<a id="Instant"></a>
## `Instant`

```hd
pub struct Instant:
    # private fields omitted
```

A reading of the monotonic clock, for measuring intervals.
See [std-time.instant.normalized-parts](spec/std/time.md#r-std-time.instant.normalized-parts).

<a id="Instant.from_milliseconds"></a>
### `Instant.from_milliseconds`

```hd
pub fn from_milliseconds(millis: i64) -> Instant
```

Returns the instant `millis` milliseconds from the provider's origin.
See [std-time.instant.api-checked](spec/std/time.md#r-std-time.instant.api-checked).

<a id="Instant.as_milliseconds"></a>
### `Instant.as_milliseconds`

```hd
pub fn as_milliseconds(self) -> i64
```

Whole milliseconds from the origin, flooring a smaller fraction.
See [std-time.instant.floor-milliseconds](spec/std/time.md#r-std-time.instant.floor-milliseconds).

<a id="Instant.checked_since"></a>
### `Instant.checked_since`

```hd
pub fn checked_since(self, earlier: Instant) -> Duration?
```

The distance from `earlier`, or none when reversed or outside Duration's range.
See [std-time.instant.checked-since](spec/std/time.md#r-std-time.instant.checked-since).

<a id="Instant.since"></a>
### `Instant.since`

```hd
pub fn since(self, earlier: Instant) -> Duration
```

The distance from `earlier`, clamped to zero or Duration's maximum.
See [std-time.instant.since](spec/std/time.md#r-std-time.instant.since).

<a id="Instant.checked_add"></a>
### `Instant.checked_add`

```hd
pub fn checked_add(self, duration: Duration) -> Instant?
```

Moves forward, returning none only if the seconds field overflows.
See [std-time.instant.checked-add.seconds-domain](spec/std/time.md#r-std-time.instant.checked-add.seconds-domain).

<a id="Instant.checked_sub"></a>
### `Instant.checked_sub`

```hd
pub fn checked_sub(self, duration: Duration) -> Instant?
```

Moves backward, returning none only if the seconds field overflows.
See [std-time.instant.checked-sub.seconds-domain](spec/std/time.md#r-std-time.instant.checked-sub.seconds-domain).

<a id="ManualClock"></a>
## `ManualClock`

```hd
pub struct ManualClock:
    # private fields omitted
```

The deterministic `Clock` provider: virtual time that a test advances.
See [std-time.manual.decl-ref](spec/std/time.md#r-std-time.manual.decl-ref).

<a id="ManualClock.new"></a>
### `ManualClock.new`

```hd
pub fn new(start: Timestamp) -> *mut ManualClock
```

Returns a `ManualClock` whose current time starts at `start`.
See [std-time.manual.decl-ref](spec/std/time.md#r-std-time.manual.decl-ref).

Reference: [std.time](spec/std/time.md)
