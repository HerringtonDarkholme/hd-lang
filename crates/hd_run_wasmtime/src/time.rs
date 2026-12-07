//! Canonical signed seconds and nonnegative nanoseconds, like Rust's Unix
//! Timespec. Cost: O(1), fixed-width arithmetic; no precision is discarded.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) const NANOS_PER_SECOND: i128 = 1_000_000_000;

pub(crate) fn split_nanoseconds(total: i128) -> Option<(i64, u32)> {
    Some((
        i64::try_from(total.div_euclid(NANOS_PER_SECOND)).ok()?,
        u32::try_from(total.rem_euclid(NANOS_PER_SECOND)).ok()?,
    ))
}

pub(crate) fn system_parts(time: SystemTime) -> Option<(i64, u32)> {
    let total = match time.duration_since(UNIX_EPOCH) {
        Ok(delta) => i128::try_from(delta.as_nanos()).ok()?,
        Err(error) => -i128::try_from(error.duration().as_nanos()).ok()?,
    };
    split_nanoseconds(total)
}

pub(crate) fn parts_system(seconds: i64, nanos: u32) -> Option<SystemTime> {
    if nanos >= 1_000_000_000 {
        return None;
    }
    let total = i128::from(seconds) * NANOS_PER_SECOND + i128::from(nanos);
    let magnitude = total.unsigned_abs();
    let delta = Duration::new(
        u64::try_from(magnitude / NANOS_PER_SECOND as u128).ok()?,
        u32::try_from(magnitude % NANOS_PER_SECOND as u128).ok()?,
    );
    if total >= 0 {
        UNIX_EPOCH.checked_add(delta)
    } else {
        UNIX_EPOCH.checked_sub(delta)
    }
}
