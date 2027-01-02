use std::sync::Arc;
use std::time::{Duration, Instant};

use super::engine::{Pre, PreparedTest, TestEnvironment};
use crate::abi::CaseRequest;
use crate::host::{Host, HostIo, Stop};
use crate::testing::{Cases, Next, Outcome, State, Talk, TestCase};
use crate::{NativeInstance, Shared};
use hd_run::{HostSetup, Instance, RunEnd};

/// Runs the bodies of one case, each in an instance of its own but for the
/// cases of a property, which keep theirs while they pass.
pub struct NativeBodyRunner {
    prepared: PreparedTest,
    case: TestCase,
    state: State,
    environment: TestEnvironment,
    setup: HostSetup,
    instance: Option<NativeInstance>,
    out: Shared,
    err: Shared,
    /// When the time of the row is over, or that of the whole property.
    deadline: Option<Instant>,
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
        talk: Box<dyn Talk>,
        environment: TestEnvironment,
        setup: HostSetup,
    ) -> Self {
        Self {
            prepared,
            case,
            state: State::new(case, talk),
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

    fn fresh(&self) -> Result<NativeInstance, String> {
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
        host.testing = Some(self.state.clone());
        host.environment = Some(self.environment.clone());
        host.set_deadline(self.deadline);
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

    /// Runs the case: its one body, each row of its table, or the cases of a
    /// property that the program `hd` names, and tells how each ended.
    ///
    /// cost: one message for each body but for the passing cases of a batch, and
    /// one wait for each step of a property, and for a table of more than one row.
    pub fn run(mut self) -> Result<(), String> {
        self.start_time();
        let first = self.body(0, None, false)?;
        let mut next = self.state.said(&first, 0, self.state.goes_on())?;
        loop {
            // The wait for the program is not the case's time.
            let waited = self.state.take_waited();
            self.deadline = self.deadline.map(|at| at + waited);
            next = match next {
                Next::Over => return Ok(()),
                Next::Rows(from, count) => {
                    for row in from..from.saturating_add(count) {
                        self.start_time();
                        let ended = self.body(row, None, false)?;
                        self.state.said(&ended, 0, false)?;
                    }
                    return Ok(());
                }
                Next::Cases(cases) => {
                    let (ended, passed) = self.cases(cases)?;
                    self.state.said(&ended, passed, true)?
                }
            };
        }
    }

    /// Runs `cases` until one does not pass: how the last of them ended, and how
    /// many passed before it.
    fn cases(&mut self, cases: Cases) -> Result<(Outcome, u32), String> {
        let (mut case, mut passed) = (cases.first, 0);
        loop {
            let ended = self.body(0, Some(case.clone()), cases.reuse || passed > 0)?;
            if passed + 1 >= cases.count || !self.state.passes(&ended) {
                return Ok((ended, passed));
            }
            passed += 1;
            case.seed = case.seed.wrapping_add(1);
            case.size = case.size.saturating_add(1);
        }
    }

    fn start_time(&mut self) {
        let limit = self.setup.limits.wall_ms.map(Duration::from_millis);
        self.deadline = limit.and_then(|limit| Instant::now().checked_add(limit));
    }

    /// Runs the body once, as `row` of its table or with the property's case
    /// `plan`, in the instance before if it may `reuse` that.
    fn body(
        &mut self,
        row: u32,
        plan: Option<CaseRequest>,
        reuse: bool,
    ) -> Result<Outcome, String> {
        let state = self.state.clone();
        state.begin(row, plan);
        let reusable = reuse
            && self.instance.as_ref().is_some_and(|instance| {
                instance.done == Some(RunEnd::Exit(0)) && !instance.last_trapped
            });
        if reusable {
            let instance = self.instance.as_mut().expect("reusable instance");
            instance.done = None;
            instance.store.data_mut().reported = false;
            instance.store.data_mut().set_deadline(self.deadline);
            instance.store.data_mut().begin_test_body();
        } else {
            self.instance = None;
            self.instance = Some(self.fresh()?);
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
        self.deadline = instance.store.data().base_deadline();
        instance.store.data_mut().drain_output();
        // A case that trapped before `show` leaves its nodes in its draw
        // buffer, written before the trap (`std-testing.runner.buffer`).
        state.read_buffer(|address, length| {
            crate::host::guest_heap_bytes(&instance.store, address, length)
        });
        let status = i64::from(outcome.report(|text| instance.store.data_mut().err(text))?);
        let (panic, frames) = match outcome {
            RunEnd::Panic {
                category,
                message,
                frames,
                ..
            } => (Some((category, message)), frames),
            _ => (None, Vec::new()),
        };
        let trapped = instance.last_trapped || panic.is_some();
        let ended = state.ended();
        let mut stderr = String::from_utf8_lossy(&self.err.take()).into_owned();
        // A run that ends with a host handle still open fails, naming each
        // kind and its count; dropping the instance closes the handles
        // (`cli.test.leak`).
        let mut status = status;
        if !trapped && status == 0 && !state.skipped() {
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
        let result = Outcome {
            status,
            trapped,
            stdout: String::from_utf8_lossy(&self.out.take()).into_owned(),
            stderr,
            panic,
            frames,
        };
        if trapped || status != 0 || ended {
            self.instance = None;
        }
        Ok(result)
    }
}
