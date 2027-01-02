//! The property engine's instance (`std.testing.engine`,
//! docs/compiler/engines-and-test-runner.md §19.4): one per worker, in a store
//! of its own outside the test pool, so a case's epoch deadline or trap
//! never reaches it. The host drives it one `step` at a time: it stores
//! the input, polls the engine's one case entry, and takes the answer
//! (`TestEngine.input`, `TestEngine.answer`).

use std::sync::{Arc, Mutex, PoisonError};

use crate::abi::{EngineInput, EngineStep};
use crate::host::{Host, HostIo};
use crate::test_engine::{Pre, PreparedTest};
use crate::{NativeInstance, Shared};
use hd_run::{Instance, Outcome};

/// The input of the engine's step under way, and its answer.
#[derive(Default)]
pub(crate) struct EngineIo {
    pub(crate) input: Option<EngineInput>,
    pub(crate) answer: Option<EngineStep>,
}

/// One engine instance, reset by each property's `Start`.
pub struct PropertyEngine {
    instance: NativeInstance,
    io: Arc<Mutex<EngineIo>>,
    err: Shared,
    initialized: bool,
}

impl PropertyEngine {
    /// An instance of the prepared engine module. Cost: one instantiate per
    /// worker, not per property.
    pub fn new(prepared: &PreparedTest) -> Result<Self, String> {
        let err = Shared::default();
        let mut host = Host::new(
            HostIo {
                out: Box::new(Shared::default()),
                err: Box::new(err.clone()),
                input: None,
                process: false,
            },
            Vec::new(),
            "hd-engine".into(),
            hd_run::Grants::default(),
            None,
            crate::Network::ALL,
        );
        let io = Arc::new(Mutex::new(EngineIo::default()));
        host.engine = Some(Arc::clone(&io));
        // A test engine's code has epoch checks (`TestEngine::new`).
        let mut store = crate::new_store(&prepared.engine.engine, host, true)
            .map_err(|error| format!("{error:?}"))?;
        let Pre::Shared(pre) = &prepared.pre else {
            return Err("the property engine starts no threads".into());
        };
        let instance = pre
            .instantiate(&mut store)
            .map_err(|error| format!("{error:#}"))?;
        let instance =
            NativeInstance::from_test(store, Arc::clone(&prepared.engine.engine), instance, 0, 0)
                .map_err(|error| format!("{error:?}"))?;
        Ok(Self {
            instance,
            io,
            err,
            initialized: false,
        })
    }

    /// One step: the engine reads `input` and answers. A trap in the engine
    /// is an engine fault, reported as an error, never as the property's.
    /// Cost: the input's and the answer's encoding plus the step's own work.
    pub(crate) fn step(&mut self, input: EngineInput) -> Result<EngineStep, String> {
        self.lock().input = Some(input);
        let instance = &mut self.instance;
        instance.done = None;
        instance.store.data_mut().reported = false;
        let outcome = if self.initialized {
            hd_run::drive(instance, usize::MAX)
        } else {
            self.initialized = true;
            match instance.init() {
                Outcome::Exit(0) => hd_run::drive(instance, usize::MAX),
                other => other,
            }
        };
        if outcome != Outcome::Exit(0) {
            let stderr = String::from_utf8_lossy(&self.err.take()).into_owned();
            return Err(format!(
                "the property engine failed ({outcome:?}); this is a bug in hd: {stderr}"
            ));
        }
        self.lock()
            .answer
            .take()
            .ok_or_else(|| "the property engine gave no answer; this is a bug in hd".into())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, EngineIo> {
        self.io.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
