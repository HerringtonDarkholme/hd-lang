# Module `std.time`

Measure elapsed time, read the clock and work with calendar dates.

std.time.Duration  pub struct Duration  A length of time, counted in whole nanoseconds and never negative.
std.time.ms  pub fn ms(count: i64) -> Duration  The `ms` literal suffix: `250ms` is a `Duration` of 250 milliseconds.
std.time.s  pub fn s(count: i64) -> Duration  The `s` literal suffix: `5s` is a `Duration` of 5 seconds.
std.time.minutes  pub fn minutes(count: i64) -> Duration  The `minutes` literal suffix: `90minutes` is a `std.time.Duration` of 90 minutes.
std.time.h  pub fn h(count: i64) -> Duration  The `h` literal suffix: `2h` is a `std.time.Duration` of 2 hours.
std.time.Clock  pub trait Clock  The capability to read the time and to wait.
std.time.now  pub fn now() -> Timestamp $ Clock  Returns the current wall-clock time as a `std.time.Timestamp`.
std.time.monotonic  pub fn monotonic() -> Instant $ Clock  Returns the current reading of the monotonic clock as an `std.time.Instant`.
std.time.elapsed  pub fn elapsed(since: Instant) -> Duration $ Clock  Returns how long ago `since` was read from the monotonic clock.
std.time.sleep  pub fn sleep!(duration: Duration) -> void $ Clock  Waits until `duration` has passed on the clock.
std.time.Timestamp  pub struct Timestamp  A point on the UTC wall clock, kept to the nanosecond since the Unix epoch.
std.time.Date  pub struct Date  A calendar day in UTC, in the Gregorian calendar, with a year 0.
std.time.UtcOffset  pub struct UtcOffset  A fixed number of seconds east of UTC, such as `+01:00` or `-05:00`.
std.time.Weekday  pub enum Weekday  A day of the week, in Monday-first order.
std.time.DateTime  pub struct DateTime  A calendar date and clock time with a fixed UTC offset, split into fields.
std.time.TimeError  pub enum TimeError  Why calendar fields cannot be turned into a time.
std.time.ParseTimeError  pub enum ParseTimeError  Why time text failed to parse, with the byte position of the problem.
std.time.Instant  pub struct Instant  A reading of the monotonic clock, used to measure how long something took.
std.time.ManualClock  pub struct ManualClock  A clock for tests that moves only when the code under test sleeps.
