use std::sync::Arc;
use std::time::{Duration, Instant};

use super::engine::{Pre, PreparedTest, TestEnvironment};
use crate::host::{Host, HostIo, Stop};
use crate::testing::{BodyResult, BodyRunner, State, TestCase};
use crate::{NativeInstance, Shared};
use hd_run::{HostSetup, Instance, RunEnd};

pub struct NativeBodyRunner {
    prepared: PreparedTest,
    case: TestCase,
    environment: TestEnvironment,
    setup: HostSetup,
    pub(crate) instance: Option<NativeInstance>,
    out: Shared,
    err: Shared,
    deadline: Option<(u32, Option<Instant>)>,
    /// `hd test --durable` (`cli.test.durable`).
    isolated: bool,
}

/// What a test case's step instances are made of under `hd test
/// --durable` (`cli.test.durable`): the case's prepared program and its
/// numbers. A step instance runs `hd.test.init(init)`, then
/// `hd.test.step(case, ctx)`, as a durable run's runs `hd.init`, then
/// `hd.step`.
#[derive(Clone)]
pub(crate) struct TestSteps {
    pub(crate) prepared: PreparedTest,
    pub(crate) init: u32,
    pub(crate) case: u32,
}

impl TestSteps {
    /// A step instance of the case on `host`.
    pub(crate) fn instantiate(&self, host: Host) -> Result<NativeInstance, String> {
        let mut store = store(&self.prepared, host)?;
        let instance = instantiate(&self.prepared, &mut store).map_err(|e| format!("{e:#}"))?;
        let mut inst = NativeInstance::from_test_export(
            store,
            Arc::clone(&self.prepared.engine.engine),
            instance,
            (self.init, self.case),
            "hd.test.step",
        )
        .map_err(|error| format!("{error:?}"))?;
        inst.report.clone_from(&self.prepared.report);
        Ok(inst)
    }
}

/// A store of `prepared`'s engine for `host`, whose time limit the
/// host enforces while it computes (`report_timeout`, `--time-limit`).
fn store(prepared: &PreparedTest, host: Host) -> Result<hd_engine::Store<Host>, String> {
    let mut store = crate::new_store(&prepared.engine.engine, host, true)
        .map_err(|error| format!("{error:?}"))?;
    // Dynamic report_timeout works even when no CLI limit was supplied.
    store.epoch_deadline_callback(|cx| {
        cx.data().check_deadline()?;
        Ok(hd_engine::UpdateDeadline::Continue(1))
    });
    store.set_epoch_deadline(1);
    Ok(store)
}

/// An instance of `prepared`'s program in `store`; a program that starts
/// threads adds its heap, and its threads link as it does.
fn instantiate(
    prepared: &PreparedTest,
    store: &mut hd_engine::Store<Host>,
) -> hd_engine::Result<hd_engine::Instance> {
    match &prepared.pre {
        Pre::Shared(pre) => pre.instantiate(&mut *store),
        Pre::Heap(linker, module, kind) => {
            let engine = &prepared.engine;
            let network = store.data().network;
            store.data_mut().workers.spawn = Some(crate::workers::Spawn {
                config: engine.config,
                engine: Arc::clone(&engine.engine),
                profile: kind.profile(),
                network,
                module: Arc::clone(module),
                package: None,
                test: Some(*kind),
                linked: crate::workers::Linked::default(),
            });
            let mut linker = linker.clone();
            if !module.is_native_mem() {
                crate::engine::link_heap(&mut linker, &mut *store, module)
                    .map_err(hd_engine::Error::msg)?;
            }
            linker.instantiate(&mut *store, module)
        }
    }
}

impl NativeBodyRunner {
    #[must_use]
    pub fn new(
        prepared: PreparedTest,
        case: TestCase,
        environment: TestEnvironment,
        setup: HostSetup,
    ) -> Self {
        Self {
            prepared,
            case,
            environment,
            setup,
            instance: None,
            out: Shared::default(),
            err: Shared::default(),
            deadline: None,
            isolated: false,
        }
    }

    /// Runs each step of the case in a step instance of its own, as a
    /// durable run does, with no journal (`hd test --durable`,
    /// `cli.test.durable`).
    #[must_use]
    pub fn isolating_steps(mut self) -> Self {
        self.isolated = true;
        self
    }

    fn fresh(&self, state: State) -> Result<NativeInstance, String> {
        let mut host = Host::new(
            HostIo {
                out: Box::new(self.out.clone()),
                err: Box::new(self.err.clone()),
                input: None,
                process: false,
            },
            self.setup.args.clone(),
            self.environment.program.clone(),
            self.setup.grants.clone(),
            None,
            crate::Network::ALL,
        );
        host.testing = Some(state);
        host.environment = Some(self.environment.clone());
        host.set_deadline(self.deadline.and_then(|(_, deadline)| deadline));
        host.test_steps = self.isolated.then(|| TestSteps {
            prepared: self.prepared.clone(),
            init: self.case.init,
            case: self.case.test,
        });
        let mut store = store(&self.prepared, host)?;
        let instance = match instantiate(&self.prepared, &mut store) {
            Ok(instance) => instance,
            Err(error)
                if crate::limits::is_heap_exhausted(&error)
                    || matches!(error.downcast_ref::<Stop>(), Some(Stop::TimeLimit)) =>
            {
                let mut instance =
                    NativeInstance::stopped(store, Arc::clone(&self.prepared.engine.engine));
                instance.trapped(&error);
                return Ok(instance);
            }
            Err(error) => return Err(format!("{error:#}")),
        };
        // A property case's draw buffer is in the heap (or direct 64-bit OS
        // memory in native mode), which the runner reads at `show` and after a
        // trap (`std-testing.runner.buffer`).
        if instance.vmctx_ptr(&store).is_none() {
            store.data_mut().c_heap = instance.get_export(&mut store, "hd.heap");
        }
        let mut instance = NativeInstance::from_test(
            store,
            Arc::clone(&self.prepared.engine.engine),
            instance,
            self.case.init,
            self.case.test,
        )
        .map_err(|error| format!("{error:?}"))?;
        instance.report.clone_from(&self.prepared.report);
        instance.close_on_end = false;
        Ok(instance)
    }
}

impl BodyRunner for NativeBodyRunner {
    fn run_body(&mut self, state: State, reuse: bool) -> Result<BodyResult, String> {
        let start = Instant::now();
        let row = state.current_row();
        if self.deadline.is_none_or(|(previous, _)| previous != row) {
            self.deadline = Some((
                row,
                self.setup
                    .limits
                    .wall_ms
                    .and_then(|millis| start.checked_add(Duration::from_millis(millis))),
            ));
        }
        state.set_io_deadline(self.deadline.and_then(|(_, deadline)| deadline));
        let reusable = reuse
            && self.instance.as_ref().is_some_and(|instance| {
                instance.done == Some(RunEnd::Exit(0)) && !instance.last_trapped
            });
        if reusable {
            let instance = self.instance.as_mut().expect("reusable instance");
            instance.done = None;
            instance.store.data_mut().reported = false;
            instance.store.data_mut().begin_test_body();
        } else {
            self.instance = None;
            self.instance = Some(self.fresh(state.clone())?);
        }
        let instance = self.instance.as_mut().expect("instance created");
        let outcome = if reusable || instance.init() == RunEnd::Exit(0) {
            hd_run::drive(instance, usize::MAX)
        } else {
            instance
                .done
                .clone()
                .unwrap_or_else(|| RunEnd::Internal("test init did not finish".into()))
        };
        instance.store.data_mut().drain_output();
        // A case that trapped before `show` leaves its nodes in its draw
        // buffer, written before the trap (`std-testing.runner.buffer`).
        state.read_buffer(|address, length| {
            crate::host::guest_heap_bytes(&instance.store, address, length)
        })?;
        let status = i64::from(outcome.report(|text| instance.store.data_mut().err(text))?);
        let (panic, frames) = match outcome {
            RunEnd::Panic {
                category,
                message,
                frames,
                ..
            } => (
                Some(crate::testing::PanicInfo { category, message }),
                frames,
            ),
            _ => (None, Vec::new()),
        };
        let trapped = instance.last_trapped || panic.is_some();
        let ended = state.ended();
        let skipped = state.skipped();
        let mut stderr = String::from_utf8_lossy(&self.err.take()).into_owned();
        // A run that ends with a host handle still open fails, naming each
        // kind and its count; dropping the instance closes the handles
        // (`cli.test.leak`).
        let mut status = status;
        if !trapped && status == 0 && skipped.is_none() {
            let host = instance.store.data();
            #[cfg(windows)]
            let counts = host
                .net
                .open_counts()
                .map(|(kind, n)| (kind.to_owned(), n as u64));
            #[cfg(unix)]
            let counts = host.served.open_counts();
            let open: Vec<String> = counts
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .map(|(kind, n)| format!("{n} {kind}"))
                .collect();
            if !open.is_empty() {
                status = 1;
                stderr.push_str("the test case ended with open handles: ");
                stderr.push_str(&open.join(", "));
                stderr.push('\n');
            }
        }
        let result = BodyResult {
            status,
            trapped,
            ended,
            skipped,
            stdout: String::from_utf8_lossy(&self.out.take()).into_owned(),
            stderr,
            us: u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX),
            panic,
            frames,
        };
        if trapped || status != 0 || ended {
            self.instance = None;
        }
        Ok(result)
    }

    fn finish(&mut self) {
        self.instance = None;
    }
}
