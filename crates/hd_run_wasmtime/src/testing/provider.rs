//! The `TestRunner`, `TestExecution` and `TestEngine` providers, which only a test
//! binds: each call acts on the case's shared `State`, with the run's
//! deadline for its I/O.

use wasmtime::{Caller, Val};

use super::State;
use crate::abi::{EngineStep, HostMethod, Id};
use crate::codec::{Dec, Wire as _};
use crate::host::{Host, Ret, Stop, count_arg, int_arg, text};

/// A `TestRunner`, `TestExecution` or `TestEngine` call; none of them waits.
pub(crate) fn call(
    method: &'static HostMethod,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    Ok(match method.id {
        Id::TestRunnerRow => {
            let state = runner(caller)?;
            Ret::int(i64::from(
                state.row(
                    u32::try_from(int_arg(params, 0)?)
                        .map_err(|_| Stop::Contract("invalid row count".into()))?,
                ),
            ))
        }
        Id::TestRunnerReportTimeout => {
            let state = runner(caller)?;
            let millis = int_arg(params, 0)?;
            state.report_timeout(millis);
            caller.data_mut().report_timeout(millis);
            state.set_io_deadline(caller.data().deadline());
            wasmtime::AsContextMut::as_context_mut(caller).set_epoch_deadline(1);
            Ret::void()
        }
        Id::TestRunnerSnapshotCheck => {
            let state = runner(caller)?;
            let value = text(caller, int_arg(params, 0)?)?;
            let message = state.snapshot_check(&value);
            caller.data().check_deadline()?;
            Ret::value(&message.map_err(Stop::Internal)?)
        }
        Id::TestRunnerTempDir => {
            let state = runner(caller)?;
            Ret::value(&state.temp_dir().map_err(Stop::Internal)?)
        }
        Id::TestRunnerSkip => {
            let state = runner(caller)?;
            state.skip(text(caller, int_arg(params, 0)?)?);
            return Err(Stop::EndCase.into());
        }
        Id::TestExecutionRequest => {
            let state = runner(caller)?;
            let mut counts = [0; 3];
            for (index, count) in counts.iter_mut().enumerate() {
                *count = u32::try_from(int_arg(params, index)?)
                    .map_err(|_| Stop::Contract("invalid property count".into()))?;
            }
            let case = state.start(counts[0], counts[1], counts[2]);
            caller.data().check_deadline()?;
            Ret::value(&case.map_err(Stop::Internal)?.ok_or(Stop::EndCase)?)
        }
        Id::TestExecutionBuffer => {
            let state = runner(caller)?;
            // A `usize` address crosses as an `i32`, whose bits are the
            // address, past 2 GiB too.
            state.set_buffer(
                u32::try_from(count_arg(params, 0)?)
                    .map_err(|_| Stop::Contract("invalid draw buffer address".into()))?,
            );
            Ret::void()
        }
        Id::TestExecutionShow => {
            let state = runner(caller)?;
            let heap = caller.data().c_heap.clone();
            state
                .read_buffer(|address, length| {
                    crate::host::heap_bytes(&*caller, heap.as_ref(), address, length)
                })
                .map_err(Stop::Internal)?;
            state.show(&text(caller, int_arg(params, 0)?)?);
            Ret::void()
        }
        Id::TestEngineInput => {
            let io = engine(caller)?;
            let input = io
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .input
                .take();
            Ret::value(&input.ok_or_else(|| Stop::Contract("no engine input is waiting".into()))?)
        }
        Id::TestEngineAnswer => {
            let io = engine(caller)?;
            let data = crate::host::bytes(caller, int_arg(params, 0)?)?;
            let step = EngineStep::dec(&mut Dec::new(&data))?;
            io.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .answer = Some(step);
            Ret::void()
        }
        _ => return Err(crate::host::misrouted(method)),
    })
}

/// The step under way of the property engine whose instance this is.
fn engine(
    caller: &Caller<'_, Host>,
) -> wasmtime::Result<std::sync::Arc<std::sync::Mutex<super::engine::EngineIo>>> {
    Ok(caller
        .data()
        .engine
        .clone()
        .ok_or_else(|| Stop::Contract("no property engine binds this run".into()))?)
}

/// The test runner state a `TestRunner` or `TestExecution` call acts on,
/// with the run's deadline for its I/O.
fn runner(caller: &mut Caller<'_, Host>) -> wasmtime::Result<State> {
    let state = caller
        .data()
        .testing
        .clone()
        .ok_or_else(|| Stop::Contract("no test runner binds this run".into()))?;
    state.set_io_deadline(caller.data().deadline());
    Ok(state)
}
