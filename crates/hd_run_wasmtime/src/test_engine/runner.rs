use std::sync::Arc;
use std::time::{Duration, Instant};

use super::engine::{Pre, PreparedTest, TestEnvironment};
use crate::host::{Host, HostIo, Stop};
use crate::testing::{BodyResult, BodyRunner, State, TestCase};
use crate::{Shared, WasmtimeInstance};
use hd_run::{HostSetup, Instance, Outcome};

pub struct NativeBodyRunner {
    prepared: PreparedTest,
    case: TestCase,
    environment: TestEnvironment,
    setup: HostSetup,
    pub(crate) instance: Option<WasmtimeInstance>,
    out: Shared,
    err: Shared,
    deadline: Option<(u32, Option<Instant>)>,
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
        }
    }

    fn fresh(&self, state: State) -> Result<WasmtimeInstance, String> {
        let mut host = Host::new(
            HostIo {
                out: Box::new(self.out.clone()),
                err: Box::new(self.err.clone()),
                input: None,
            },
            self.setup.args.clone(),
            self.environment.program.clone(),
            self.setup.grants.clone(),
            None,
        );
        host.testing = Some(state);
        host.environment = Some(self.environment.clone());
        host.set_deadline(self.deadline.and_then(|(_, deadline)| deadline));
        let mut store = crate::new_store(&self.prepared.engine.engine, host, true)
            .map_err(|error| format!("{error:?}"))?;
        // Dynamic report_timeout works even when no CLI limit was supplied.
        store.epoch_deadline_callback(|cx| {
            cx.data().check_deadline()?;
            Ok(wasmtime::UpdateDeadline::Continue(1))
        });
        store.set_epoch_deadline(1);
        let instance = match &self.prepared.pre {
            Pre::Shared(pre) => pre.instantiate(&mut store),
            Pre::Heap(linker, module, kind) => {
                let engine = &self.prepared.engine;
                store.data_mut().workers.spawn = Some(crate::workers::Spawn {
                    config: engine.config,
                    engine: Arc::clone(&engine.engine),
                    profile: kind.profile(),
                    module: Arc::clone(module),
                    package: None,
                    test: Some(*kind),
                });
                let mut linker = linker.clone();
                crate::engine::link_heap(&mut linker, &mut store, module)
                    .map_err(wasmtime::Error::msg)
                    .and_then(|()| linker.instantiate(&mut store, module))
            }
        };
        let instance = match instance {
            Ok(instance) => instance,
            Err(error)
                if crate::limits::is_heap_exhausted(&error)
                    || matches!(error.downcast_ref::<Stop>(), Some(Stop::TimeLimit)) =>
            {
                let mut instance =
                    WasmtimeInstance::stopped(store, Arc::clone(&self.prepared.engine.engine));
                instance.trapped(&error);
                return Ok(instance);
            }
            Err(error) => return Err(format!("{error:#}")),
        };
        // A property case's draw buffer is in the heap, which the runner
        // reads at `show` and after a trap (`std-testing.runner.buffer`).
        store.data_mut().c_heap = instance.get_export(&mut store, "hd.heap");
        let mut instance = WasmtimeInstance::from_test(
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
                instance.done == Some(Outcome::Exit(0)) && !instance.last_trapped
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
        let outcome = if reusable || instance.init() == Outcome::Exit(0) {
            hd_run::drive(instance, usize::MAX)
        } else {
            instance
                .done
                .clone()
                .unwrap_or_else(|| Outcome::Internal("test init did not finish".into()))
        };
        instance.store.data_mut().drain_output();
        // A case that trapped before `show` leaves its nodes in its draw
        // buffer, written before the trap (`std-testing.runner.buffer`).
        let heap = instance.store.data().c_heap.clone();
        state.read_buffer(|address, length| {
            crate::host::heap_bytes(&instance.store, heap.as_ref(), address, length)
        })?;
        let mut trapped = instance.last_trapped;
        let frames = std::mem::take(&mut instance.last_frames);
        let status = match outcome {
            Outcome::Exit(status) => i64::from(status),
            Outcome::Panic(report) => {
                trapped = true;
                instance
                    .store
                    .data_mut()
                    .report_panic(&report.category, &report.message);
                3
            }
            Outcome::Internal(message) => return Err(message),
        };
        // The category and message the runner judges (`expect_panic`, a
        // property's discard), never the standard error text.
        let panic = instance.store.data_mut().take_panic().filter(|_| trapped);
        let ended = state.ended();
        let skipped = state.skipped();
        let mut stderr = String::from_utf8_lossy(&self.err.take()).into_owned();
        // A run that ends with a host handle still open fails, naming each
        // kind and its count; dropping the instance closes the handles
        // (`cli.test.leak`).
        let mut status = status;
        if !trapped && status == 0 && skipped.is_none() {
            let open: Vec<String> = instance
                .store
                .data()
                .net
                .open_counts()
                .iter()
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
