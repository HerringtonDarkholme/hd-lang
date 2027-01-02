//! Drives a program step by step where a run would drive it to its end, for the scenarios of
//! the conformance suite, which judges what the steps give
//! (`selfhost/src/suites/engines.hd`).

use hd_run::{HostSetup, Instance, RunEnd};

use crate::engine::{NativeEngine, thread_stack};
use crate::{EngineConfig, HostInterrupt, HostIo, RunOptions, Shared};

/// One step, after the program's `hd.init`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A poll by the driver of this number: -1 while it is pending.
    Poll(i32),
    /// The host's cancel, as a Ctrl-C makes it, and the drive of the cleanup: 1 if the
    /// run ends cancelled.
    Cancel,
    /// What `hd.scenario.cleanup` gives.
    Cleanup,
}

/// What the steps gave: as many values as were done, and the status of the trap that
/// ended them, if one did.
#[derive(Default)]
pub struct Stepped {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub values: Vec<i32>,
    pub trapped: Option<u8>,
}

/// The fixture runtime's cleanup bound for a host's cancellation of the
/// entry (`spec/conformance/README.md`, Runtime Scenarios), as
/// `host/conformance-worker.ts` has it.
const CLEANUP: std::time::Duration = std::time::Duration::from_millis(500);

/// Does `steps` in an instance of `wasm`: none if its `hd.init` fails.
pub fn drive_steps(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
    steps: &[Step],
) -> Result<Stepped, String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("hd-native-scenario".into())
            .stack_size(thread_stack(&config))
            .spawn_scoped(scope, move || drive(config, wasm, setup, steps))
            .map_err(|e| format!("a scenario drive did not start: {e}"))?
            .join()
            .map_err(|_| "a scenario drive panicked".to_owned())?
    })
}

fn drive(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
    steps: &[Step],
) -> Result<Stepped, String> {
    use hd_run::{LoadError, StartError};

    let (out, err) = (Shared::default(), Shared::default());
    let engine = NativeEngine::new(config)?;
    let module = engine.load(wasm).map_err(|e| match e {
        LoadError::NotHd(m) | LoadError::Engine(m) => m,
    })?;
    let io = HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
        process: false,
    };
    let interrupt = HostInterrupt::new();
    let options = RunOptions {
        cancel: (steps.contains(&Step::Cancel)).then_some((&interrupt, CLEANUP)),
        ..RunOptions::default()
    };
    let started = engine.instantiate_run(&module, setup, io, &options);
    let mut inst = started.map_err(|e| match e {
        StartError::Refused(m) | StartError::Engine(m) => m,
    })?;
    let mut did = Stepped::default();
    if matches!(inst.init(), RunEnd::Exit(0)) {
        for step in steps {
            let value = match step {
                Step::Poll(driver) => inst.poll_with(*driver),
                Step::Cancel => {
                    interrupt.request();
                    let end = hd_run::drive(&mut inst, usize::MAX);
                    Ok((end == RunEnd::Cancelled && inst.cancelled.is_some()).into())
                }
                Step::Cleanup => inst.cleanup_call(),
            };
            match value {
                Ok(value) => did.values.push(value),
                // The guest's report is on its standard error.
                Err(error) => {
                    did.trapped = Some(inst.trapped(&error).status());
                    break;
                }
            }
        }
    }
    (did.stdout, did.stderr) = (out.take(), err.take());
    Ok(did)
}
