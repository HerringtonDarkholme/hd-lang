//! `Process.run!` and its like on Windows: `.start` checks the command at once, and the
//! child runs off the program thread, so `.finish` takes its result from the reactor.

use hd_engine::{Caller, Val};

use super::command::{self, Checked, failed};
use super::{lookup, native, routing, spawned};
use crate::abi::{HostMethod, Id, ProcessError};
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, bytes};
use crate::runtime::reactor::Done;

pub(super) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    match method.id {
        Id::ProcessWhich => return lookup::call(finish, caller, params),
        Id::ProcessSpawn => return spawned::start(finish, caller, params),
        Id::ProcessRun | Id::ProcessStatus | Id::ProcessOutputBytes => {}
        _ => return spawned::call(method.id, finish, caller, params),
    }
    if finish {
        return match finished(caller, params)? {
            Done::Process(ran) if method.id == Id::ProcessOutputBytes => {
                Ok(Ret::encoded(native::finish_bytes(ran)))
            }
            Done::Process(ran) => Ok(Ret::encoded(native::finish(ran))),
            _ => Err(not_completed()),
        };
    }
    let b = bytes(caller, params, 0)?;
    let host = caller.data_mut();
    let accepted = match command::check(&b, host)? {
        Checked::Refused(encoded) => return Ret::ready(encoded),
        Checked::Accepted(accepted) => *accepted,
    };
    let sources = match routing::Sources::claim(host, &accepted.command, false) {
        Ok(sources) => sources,
        Err(message) => return Ret::ready(failed(ProcessError::Other { message })),
    };
    let mut request = native::Request::of(accepted);
    request.inherit = method.id == Id::ProcessStatus;
    request.sources = Some(sources);
    let name = request.name.clone();
    pending(host.reactor.offload(request.run()), |error| {
        native::not_run(&name, error)
    })
}
