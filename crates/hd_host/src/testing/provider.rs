//! The `TestRunner` and `TestExecution` providers, which only a test binds: each
//! call acts on the case's [`State`]. The property engine (`TestEngine`) is hd's,
//! in the program `hd`, and only the host on Node gives it an instance.

use hd_engine::{Caller, Val};

use super::State;
use crate::abi::{HostMethod, Id};
use crate::host::{Host, Ret, Stop, int_arg, text, usize_arg};

pub(crate) fn call(
    method: &'static HostMethod,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    let state = caller.data().testing.clone();
    let state = state.ok_or_else(|| Stop::Contract("no test runner binds this run".into()))?;
    let count = |index| {
        u32::try_from(usize_arg(params, index)?)
            .map_err(|_| hd_engine::Error::from(Stop::Contract("invalid count".into())))
    };
    Ok(match method.id {
        Id::TestRunnerRow => Ret::int(i64::from(state.row(count(0)?))),
        Id::TestRunnerReportTimeout => {
            caller.data_mut().report_timeout(int_arg(params, 0)?);
            hd_engine::AsContextMut::as_context_mut(caller).set_epoch_deadline(1);
            Ret::void()
        }
        Id::TestRunnerSnapshotCheck => {
            let value = text(caller, params, 0)?;
            answered(caller, &state, state.snapshot_check(&value))?
        }
        Id::TestRunnerTempDir => answered(caller, &state, state.temp_dir())?,
        Id::TestRunnerSkip => {
            state.skip(text(caller, params, 0)?);
            return Err(Stop::Ended(0).into());
        }
        Id::TestExecutionRequest => {
            let case = state.request([count(0)?, count(1)?, count(2)?]);
            let case = case.map(|case| case.ok_or(Stop::Ended(0)));
            waited(caller, &state);
            Ret::value(&case.map_err(Stop::Internal)??)
        }
        Id::TestExecutionBuffer => {
            state.set_buffer(usize_arg(params, 0)?);
            Ret::void()
        }
        Id::TestExecutionShow => {
            state.read_buffer(|address, length| {
                crate::host::guest_heap_bytes(&*caller, address, length)
            });
            state.show(text(caller, params, 0)?);
            Ret::void()
        }
        _ => return Err(crate::host::misrouted(method)),
    })
}

fn answered(
    caller: &mut Caller<'_, Host>,
    state: &State,
    said: Result<String, String>,
) -> hd_engine::Result<Ret> {
    waited(caller, state);
    Ok(Ret::value(&said.map_err(Stop::Internal)?))
}

/// The wait for the program `hd` is not the case's time.
fn waited(caller: &mut Caller<'_, Host>, state: &State) {
    caller.data_mut().extend_deadline(state.take_waited());
}
