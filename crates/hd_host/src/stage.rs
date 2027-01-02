//! A compiler stage ported to hd, called in process (#3389,
//! `hd_driver::selfhost`): a release image linked once per process, then
//! an instance per [`Stage::start`]. It is one run of the stage's `main`,
//! which may serve many jobs, on a stack of its own in the thread that has
//! the job: what the stage asks is a call, and between jobs it waits inside
//! one ([`Resident`]).
//!
//! A stage reaches the compiler through its own package host trait
//! (`@host`, `module.host.package.*`), whose native provider the caller
//! registers for each instance. Its columns cross as local
//! references the call lends the provider
//! (`module.host.package.native-references`): the source is written once
//! into a guest list, and each output column is read once from the guest
//! heap, so each crosses with one copy, and no call crosses per token or
//! per node. No host function exists for stages alone.
//!
//! Prior art. Wasmtime's own guidance for a module run per request is an
//! `InstancePre`, which resolves the imports once, so an instantiation
//! only allocates the store and copies the data segments; the test
//! engine (`test_engine/engine.rs`) does the same per case. Zig's
//! bootstrap runs `zig1.wasm` through a small host whose WASI calls copy
//! file bytes in and out of guest memory (`stage1/wasi.c`). The component
//! model's canonical ABI lends a list as its address and length and
//! copies it once (`cabi_realloc`), as a lent reference does here. hd
//! differs in two ways: the stage is compiled to a cached
//! native image instead of being translated to C, and a trap poisons one
//! instance only. The stack of its own is what Wasmtime has in `call_async`, for
//! a host call that waits: on another thread, each question would take two
//! thread switches, and a build asks a hundred thousand.
//!
//! cost: instantiation is O(the module's data segments and imports'
//! table), paid per instance, with one provider preflight, O(the stage's
//! contract); the run's own work is the stage's; each column crosses
//! with one copy.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use hd_run::{Grants, RunEnd, artifact::Native};

use hd_engine::{AsContextMut, InstancePre, Linker, Store};

use crate::host::boundary::Parks;
use crate::host::{Host, HostIo, define};
use crate::instance::NativeInstance;
use crate::native::{Bindings, Dispatch};
use crate::run::Shared;
use crate::{Module, NativeEngine, RuntimeProfile};

/// The std host trait a stage may import besides its own package host
/// trait: `Console`, for what it reports on standard error. Every other
/// capability a stage asks for is refused when it loads.
const STAGE_TRAITS: [&str; 1] = ["Console"];

/// The registrations of a [`Resident`], whose provider moves between
/// threads with it.
pub struct SendBindings(Bindings);

impl SendBindings {
    /// `provider` serves the root trait `identity`, imported from `module`,
    /// of a stage of `contract`.
    #[must_use]
    pub fn new<P: Send + 'static>(
        contract: &'static [u8],
        (identity, module): (&'static str, &'static str),
        provider: P,
        dispatch: Dispatch,
    ) -> SendBindings {
        let mut bindings = Bindings::new(contract);
        bindings.register_dispatch(identity, module, Box::new(provider), dispatch);
        SendBindings(bindings)
    }
}

/// A loaded stage: its engine, module and resolved imports.
pub struct Stage {
    name: String,
    engine: NativeEngine,
    module: Module,
    linked: Linked,
    grants: Grants,
}

enum Linked {
    /// Every import, shared by each call's instance.
    Shared(InstancePre<Host>),
    /// A stage that starts threads: each call adds its own shared heap
    /// (`module.rt.thread.heap`).
    Heap(Linker<Host>),
}

/// A stage's run, to its end.
type Run = Pin<Box<dyn Future<Output = Result<RunEnd, String>> + Send>>;

/// A stage's instance on a stack of its own, which the thread that resumes
/// it runs on, until its `main` returns. Dropping one that waits unwinds
/// its stack and frees its heap.
pub struct Resident {
    name: String,
    err: Shared,
    /// Gone once it ended.
    run: Option<Run>,
}

impl Stage {
    /// Loads the release image `native` of stage `name` and links its
    /// imports once.
    ///
    /// # Safety
    /// As [`crate::load_native`]: the image is one hd built and keeps
    /// unchanged while its code is mapped.
    #[allow(unsafe_code)]
    pub unsafe fn load(name: &str, native: &Native) -> Result<Stage, String> {
        // SAFETY: the caller's contract.
        let (engine, module) = unsafe { crate::precompiled::load_stage(native)? };
        Self::link(name, engine, module)
    }

    /// Compiles `wasm` on the release engine, for a test that has no
    /// image on disk. The image `hd` keeps is [`crate::precompile_stage`]'s of
    /// the same bytes, so the code is the same.
    pub fn compile(name: &str, wasm: &[u8]) -> Result<Stage, String> {
        let engine = crate::precompiled::stage_engine(1, false)?;
        let compiled =
            hd_engine::Module::new(&engine.engine, wasm).map_err(|e| format!("{e:#}"))?;
        let package = engine.package(wasm).map_err(|e| match e {
            hd_run::LoadError::NotHd(m) | hd_run::LoadError::Engine(m) => m,
        })?;
        let module = Module(Arc::new(compiled), None, package);
        Self::link(name, engine, module)
    }

    fn link(name: &str, engine: NativeEngine, module: Module) -> Result<Stage, String> {
        for import in module.0.imports() {
            let m = import.module();
            let key = m.strip_prefix("hd:").unwrap_or(m);
            if key != "rt"
                && key != "prim"
                && !key.starts_with("pkg:")
                && !STAGE_TRAITS.contains(&key)
            {
                return Err(format!(
                    "the `{name}` stage imports `{m}` `{}`; a stage reaches the compiler only through its package host trait",
                    import.name()
                ));
            }
        }
        let _span = hd_base::trace::span("phase", || format!("stage {name} link"));
        let mut linker = Linker::new(&engine.engine);
        let mut defined = hd_base::HashSet::default();
        crate::host::package::define(
            &mut linker,
            &module.0,
            module.2.as_deref(),
            &mut defined,
            Parks::Resident,
        )
        .map_err(start_error)?;
        define(
            &mut linker,
            &module.0,
            RuntimeProfile::Default,
            &mut defined,
        )?;
        let heap = module.0.imports().any(|i| i.ty().memory().is_some());
        let prepared = if heap {
            Linked::Heap(linker)
        } else {
            Linked::Shared(
                linker
                    .instantiate_pre(&module.0)
                    .map_err(|e| format!("{e:#}"))?,
            )
        };
        // Every trait but the stage's streams is totally denied, so a
        // stage that reached one anyway sees `NotGranted`.
        let denied = crate::abi::CAPABILITIES
            .iter()
            .filter(|k| !STAGE_TRAITS.contains(k))
            .map(|k| ((*k).to_owned(), hd_run::Limit::Deny));
        let mut grants = Grants::with_limits(denied);
        // Its own host trait is the one the compiler provides, so the
        // stage consents to it, as an app's manifest does.
        grants.consent = module
            .2
            .iter()
            .flat_map(|p| &p.contract().interfaces)
            .filter(|i| !i.handle)
            .flat_map(|i| &i.selectors)
            .map(|s| (s.clone(), true))
            .collect();
        Ok(Stage {
            name: name.to_owned(),
            engine,
            module,
            linked: prepared,
            grants,
        })
    }

    /// An instance with the provider `bindings` registers, which its first
    /// [`Resident::resume`] starts.
    pub fn start(&self, bindings: SendBindings) -> Result<Resident, String> {
        let err = Shared::default();
        let io = HostIo {
            out: Box::new(std::io::sink()),
            err: Box::new(err.clone()),
            input: None,
            process: false,
        };
        let mut host = Host::new(
            io,
            Vec::new(),
            self.name.clone(),
            self.grants.clone(),
            None,
            crate::Network::ALL,
        );
        host.natives = crate::host::package::preflight(
            self.module.2.as_deref(),
            Some(bindings.0),
            &host.grants.consent,
        )
        .map_err(start_error)?;
        host.workers.spawn = Some(crate::workers::Spawn {
            config: self.engine.config,
            engine: Arc::clone(&self.engine.engine),
            profile: RuntimeProfile::Default,
            network: host.network,
            module: Arc::clone(&self.module.0),
            package: self.module.2.clone(),
            test: None,
        });
        let mut store = crate::new_store(&self.engine.engine, host, self.engine.config.epochs)
            .map_err(start_error)?;
        if self.engine.config.metered {
            store.set_fuel(u64::MAX).map_err(|e| format!("{e:#}"))?;
        }
        let (name, engine) = (self.name.clone(), Arc::clone(&self.engine.engine));
        let run: Run = match &self.linked {
            Linked::Shared(pre) => {
                let pre = pre.clone();
                Box::pin(async move {
                    let instance = pre.instantiate_async(&mut store).await;
                    run(&name, engine, store, instance).await
                })
            }
            Linked::Heap(linker) => {
                let mut linker = linker.clone();
                let module = Arc::clone(&self.module.0);
                crate::engine::link_heap(&mut linker, &mut store, &module)?;
                Box::pin(async move {
                    let instance = linker.instantiate_async(&mut store, &module).await;
                    run(&name, engine, store, instance).await
                })
            }
        };
        Ok(Resident {
            name: self.name.clone(),
            err,
            run: Some(run),
        })
    }

    /// The contract of the stage's package host traits, which a call's
    /// [`Bindings`] are made for.
    #[must_use]
    pub fn contract(&self) -> Option<&hd_host_abi::schema::Contract> {
        self.module
            .2
            .as_deref()
            .map(crate::host::package::Package::contract)
    }
}

/// Runs `instance` to the end of its `main`.
async fn run(
    name: &str,
    engine: Arc<hd_engine::Engine>,
    mut store: Store<Host>,
    instance: hd_engine::Result<hd_engine::Instance>,
) -> Result<RunEnd, String> {
    let instance = instance.map_err(|e| format!("cannot instantiate the `{name}` stage: {e:#}"))?;
    let entries = |store: &mut Store<Host>| -> hd_engine::Result<_> {
        let init = instance.get_typed_func::<(), ()>(&mut *store, "hd.init")?;
        let poll = instance.get_typed_func::<i32, i32>(&mut *store, "hd.poll")?;
        // The exchange buffer, and the heap that the references a call lends
        // its provider address (or compact VmCtx in native-pointer mode).
        if instance.vmctx_ptr(&*store).is_some() {
            store.data_mut().attach_native(instance);
        } else {
            store.data_mut().memory = instance.get_memory(&mut *store, "hd.x");
            store.data_mut().c_heap = instance.get_export(&mut *store, "hd.heap");
        }
        Ok((init, poll))
    };
    let (init, poll) = entries(&mut store).map_err(|e| format!("{e:#}"))?;
    let ended = match init.call_async(&mut store, ()).await {
        Ok(()) => poll.call_async(&mut store, 0).await,
        Err(error) => Err(error),
    };
    count_fuel(&mut store);
    let mut instance = NativeInstance::stopped(store, engine);
    match ended {
        // Its host has nothing to wake it for: a stage waits inside calls.
        Ok(-1) => Err(format!("the `{name}` stage suspended")),
        Ok(status) => Ok(instance.end(status)),
        Err(error) => Ok(instance.trapped(&error)),
    }
}

/// Counts the instructions a metered stage ran since the last count.
pub(crate) fn count_fuel(mut store: impl AsContextMut<Data = Host>) {
    let mut store = store.as_context_mut();
    // An engine that does not meter has none to give.
    if let Ok(left) = store.get_fuel() {
        let before = std::mem::replace(&mut store.data_mut().fuel, left);
        hd_base::work::add(hd_base::work::Counter::StageFuel, before - left);
    }
}

impl Resident {
    /// Runs the stage until it waits for a job, which is true, or returns;
    /// or why it did not end with status 0, with its standard error.
    pub fn resume(&mut self) -> Result<bool, String> {
        // Out of its place while it runs, so one that panics is gone.
        let Some(mut run) = self.run.take() else {
            return Err(format!("the `{}` stage has ended", self.name));
        };
        // Nothing wakes it: whoever has a job for it resumes it.
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(end) = run.as_mut().poll(&mut cx) else {
            self.run = Some(run);
            return Ok(true);
        };
        let end = end?;
        if end == RunEnd::Exit(0) {
            return Ok(false);
        }
        let mut stderr = self.err.take();
        let status = end.report(|text| stderr.extend_from_slice(text.as_bytes()))?;
        Err(format!(
            "the `{}` stage ended with status {status}: {}",
            self.name,
            String::from_utf8_lossy(&stderr).trim_end()
        ))
    }
}

/// A refused or failed start's message.
fn start_error(e: hd_run::StartError) -> String {
    match e {
        hd_run::StartError::Refused(m) | hd_run::StartError::Engine(m) => m,
    }
}
