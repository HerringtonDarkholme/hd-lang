//! `Clock`: wall time, the monotonic clock of `performance.now()`, and
//! `sleep`, a reactor timer that completes when its duration has passed.

use std::time::SystemTime;

use hd_engine::{Caller, Val};

use crate::abi;
use crate::host::{Host, Ret, Stop, handle, int_arg};
use crate::runtime::reactor::now_ns;
use crate::time::{split_nanoseconds, system_parts};

/// `Clock.now`: the wall clock's full timestamp precision.
pub(super) fn now() -> hd_engine::Result<Ret> {
    let (seconds, nanos) = system_parts(SystemTime::now())
        .ok_or_else(|| Stop::Contract("wall clock exceeds the Timestamp seconds range".into()))?;
    Ok(Ret::value(&abi::Timestamp { seconds, nanos }))
}

/// `Clock.monotonic`: the reactor clock's full nanosecond precision.
pub(super) fn monotonic() -> hd_engine::Result<Ret> {
    let (seconds, nanos) = split_nanoseconds(now_ns()).ok_or_else(|| {
        Stop::Contract("monotonic clock exceeds the Instant seconds range".into())
    })?;
    Ok(Ret::value(&abi::Instant { seconds, nanos }))
}

/// `Clock.sleep`'s `.start`, a timer of its argument's nanoseconds, or
/// its `.finish`.
pub(super) fn sleep(
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        let h = int_arg(params, 0)?;
        caller.data_mut().reactor.remove(handle(h));
        return Ok(Ret::int(0));
    }
    let nanos = int_arg(params, 0)?;
    Ok(Ret::pair(1, caller.data_mut().reactor.sleep(nanos)))
}
