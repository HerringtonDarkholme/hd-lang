//! The `Http`, `Clock` and `Console` that a request of an HTTP server hands out
//! (`RequestProviders` of `std.http`). They are the program's own, under one
//! handle, so each of their calls is the ordinary one.

use hd_engine::{Caller, Val};

use crate::abi::{self, HostMethod, Id};
use crate::codec::{Dec, Wire};
use crate::host::{Host, Ret, Stop, bytes, int_arg};

/// The one handle.
const OWN: u32 = 1;

/// Whether `method` gives one of them, or is a call of one.
pub(crate) fn has(method: Id) -> bool {
    let gives = [
        Id::HttpServerClient,
        Id::HttpServerClock,
        Id::HttpServerConsole,
    ];
    gives.contains(&method) || root(method).is_some()
}

fn root(method: Id) -> Option<Id> {
    Some(match method {
        Id::HttpServerHttpSend => Id::HttpSend,
        Id::HttpServerClockNow => Id::ClockNow,
        Id::HttpServerClockMonotonic => Id::ClockMonotonic,
        Id::HttpServerClockSleep => Id::ClockSleep,
        Id::HttpServerConsoleWriteSync => Id::ConsoleWriteSync,
        Id::HttpServerConsoleWriteErrorSync => Id::ConsoleWriteErrorSync,
        Id::HttpServerConsoleStdout => Id::ConsoleStdout,
        Id::HttpServerConsoleStderr => Id::ConsoleStderr,
        Id::HttpServerConsoleIsTerminal => Id::ConsoleIsTerminal,
        Id::HttpServerConsoleTerminalSize => Id::ConsoleTerminalSize,
        _ => return None,
    })
}

/// A call of a method that [`has`] says is here.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    let Some(root) = root(method.id) else {
        if !caller.data().grants.allows("HttpServer") {
            return Err(Stop::Contract("capability not granted: HttpServer".into()).into());
        }
        let request = bytes(caller, params, 0)?;
        let _ = abi::RequestId::dec(&mut Dec::new(&request))?;
        return Ok(Ret::value(&OWN));
    };
    // Id and METHODS share the generator's row order: cost: O(1).
    let own = abi::METHODS
        .get(root as usize)
        .filter(|m| m.id == root)
        .ok_or_else(|| Stop::Internal("returned provider has no root method".into()))?;
    let params = if finish {
        params
    } else {
        if int_arg(params, 0)? != i64::from(OWN) {
            return Err(Stop::Contract("invalid default provider handle".into()).into());
        }
        &params[1..]
    };
    crate::host::call::host(own, finish, caller, params)
}
