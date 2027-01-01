//! `Process`: the children of a program (`std-process`). On Linux and macOS hd's own code
//! starts them (`lib/std/process.hd`): the program's, or the serving program's for one
//! that may not call the system itself (`crate::served`), whose commands this host checks
//! first where they name a file of its own or a program of a test case's package
//! (`sent.rs`, `command.rs`). On Windows the host starts them (`run.rs`).

use hd_engine::{Caller, Val};

use crate::abi::{HostMethod, Id};
use crate::codec::encode;
use crate::host::{Host, Ret, int_arg};

pub(crate) mod command;
#[cfg(windows)]
pub(crate) mod lookup;
#[cfg(windows)]
pub(crate) mod native;
#[cfg(unix)]
pub(crate) mod own;
#[cfg(windows)]
mod routing;
#[cfg(windows)]
mod run;
#[cfg(unix)]
pub(crate) mod sent;
#[cfg(windows)]
pub(crate) mod spawned;
#[cfg(windows)]
mod streams;

const STALE: &str = "stdio source is closed or already moved";

/// A call of `Process` that the serving program does not make.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    match method.id {
        // cost: one current-process query, with no command/child allocation.
        Id::ProcessId => Ok(Ret::int(i64::from(std::process::id()))),
        // An end of a child's pipe is a route by its own number.
        Id::ProcessChildStdinHostHandle | Id::ProcessChildOutputHostHandle => {
            let number = u64::try_from(int_arg(params, 0)?).unwrap_or(0);
            Ok(Ret::encoded(encode(&Some(number))))
        }
        #[cfg(windows)]
        _ => run::call(method, finish, caller, params),
        #[cfg(not(windows))]
        _ => {
            let _ = (finish, caller);
            Err(crate::network::unserved(method))
        }
    }
}
