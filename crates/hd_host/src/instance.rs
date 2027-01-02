use hd_host_abi::messages;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Poll;
use std::time::Instant;

use hd_run::durable::{op, tag};
use hd_run::journal::End;
use hd_run::{Instance, RunEnd, StartError};
const CANCELLED_END: i32 = -2;
use hd_engine::{Store, Trap, TypedFunc, WasmBacktrace};

use crate::cancel::{CancelStep, HostCancel};
use crate::host::boundary::with_engine;
use crate::host::{GuestMemory, Host, Stop, complete, deadlock, deliver_batch};
use crate::limits;

/// A running program.
pub struct NativeInstance {
    pub(crate) store: Store<Host>,
    /// Keep the ticker's weak registration alive for the entire instance.
    /// The store owns the engine's own clone, not this outer Arc; an
    /// embedding may drop `NativeEngine` while its instance is still running.
    engine: Arc<hd_engine::Engine>,
    init: Option<EntryInit>,
    instance: Option<hd_engine::Instance>,
    poll: Option<EntryPoll>,
    wake: Option<TypedFunc<i32, ()>>,
    /// `hd.cancel`, when the module links it: a stop request that arrives
    /// while the input waits on the host cancels its root suspension
    /// through it (`cli.repl.cancel`); scenario builds link it to cancel
    /// the entry instead.
    cancel: Option<TypedFunc<(), ()>>,
    /// `hd.abandon`, when the module links it: the host abandons the root
    /// through it (`req.entry.cancel.abandon`).
    abandon: Option<TypedFunc<(), ()>>,
    /// A run the host may cancel (`cancel.rs`): its cleanup bound and how
    /// far the cancel went. A stop request then cancels a waiting root
    /// instead of ending the run as a REPL input's does.
    pub(crate) host_cancel: Option<HostCancel>,
    /// Whether the root's last poll was pending, so a request has a root
    /// to cancel.
    root_pending: bool,
    /// Set when the next wake carries no completion, only the poll that a
    /// cancel request or a passed bound asks for.
    repoll: bool,
    /// A durable resume's replay reached the journal's `Cancel`: the next
    /// poll takes the host's cancel again, as the run did.
    replayed_cancel: bool,
    /// How the root ended cancelled, when it did: whether a part of its
    /// cleanup was cut short.
    pub(crate) cancelled: Option<bool>,
    /// A scenario's `hd.scenario.cleanup`, when the module links it.
    cleanup: Option<TypedFunc<(), i32>>,
    /// How the run ended, once it has.
    pub(crate) done: Option<RunEnd>,
    /// A property keeps successful instances and their host state between bodies.
    pub(crate) close_on_end: bool,
    pub(crate) last_trapped: bool,
    /// Whether a session's stop ended the run: `Stopped` while Wasm ran,
    /// `Cancelled` while it waited. For the input's `End` row.
    pub(crate) halt: Option<End>,
    /// The linker that defined the module's imports: a durable resume
    /// calls one to send a call in flight again.
    pub(crate) linker: Option<hd_engine::Linker<Host>>,
    /// An instance stays on its thread, as its providers do
    /// (`cli.host.package.native-thread`).
    _stays: std::marker::PhantomData<*const ()>,
}

impl NativeInstance {
    /// The engine the store belongs to.
    pub(crate) fn engine(&self) -> &Arc<hd_engine::Engine> {
        &self.engine
    }

    /// Runs every side-effecting host drop (stdout/stderr flush and writer
    /// join, reactor shutdown, open files, temp directories, child process
    /// groups, C/native provider handles, sockets, and signal/cancel cleanup),
    /// while leaving the OS virtual-memory mappings (guest heaps, fiber stack,
    /// tables, and executable code mapping) for immediate process exit to
    /// reclaim in one kernel teardown.
    pub(crate) fn finish_for_exit(self) {
        let Self {
            store,
            engine,
            init,
            instance,
            poll,
            wake,
            cancel,
            abandon,
            cleanup,
            linker,
            ..
        } = self;
        let mut host = store.into_data_leaking_vm();
        host.drain_output();
        drop(host);
        std::mem::forget((
            engine, init, instance, poll, wake, cancel, abandon, cleanup, linker,
        ));
    }

    pub(crate) fn stopped(store: Store<Host>, engine: Arc<hd_engine::Engine>) -> Self {
        Self {
            store,
            engine,
            init: None,
            instance: None,
            poll: None,
            wake: None,
            cancel: None,
            abandon: None,
            host_cancel: None,
            root_pending: false,
            repoll: false,
            replayed_cancel: false,
            cancelled: None,
            cleanup: None,
            done: None,
            close_on_end: true,
            last_trapped: false,
            halt: None,
            linker: None,
            _stays: std::marker::PhantomData,
        }
    }

    pub(crate) fn from_instance(
        store: Store<Host>,
        engine: Arc<hd_engine::Engine>,
        instance: hd_engine::Instance,
        init_name: &str,
        poll_name: &str,
    ) -> Result<Self, StartError> {
        let mut this = Self::stopped(store, engine);
        this.enter(instance, init_name, poll_name)?;
        Ok(this)
    }

    /// Creates a [`NativeInstance`] backed by a native-pointer `instance`
    /// (`Instance::make_native` + compact `VmCtx`), configuring its `Host` in
    /// [`GuestMemory::Native`] mode.
    pub(crate) fn from_native_instance(
        store: Store<Host>,
        engine: Arc<hd_engine::Engine>,
        instance: hd_engine::Instance,
        init_name: &str,
        poll_name: &str,
    ) -> Result<Self, StartError> {
        let mut this = Self::stopped(store, engine);
        this.attach_native(instance, init_name, poll_name)?;
        Ok(this)
    }

    /// Connects a native-pointer [`hd_engine::Instance`] (with compact
    /// `VmCtx`) to this [`NativeInstance`], switching `Host` into
    /// [`GuestMemory::Native`] mode and binding `init_name`, `poll_name`, and
    /// optional driver exports (`hd.wake`, `hd.cancel`, `hd.abandon`).
    pub fn attach_native(
        &mut self,
        instance: hd_engine::Instance,
        init_name: &str,
        poll_name: &str,
    ) -> Result<(), StartError> {
        if instance.vmctx_ptr(&self.store).is_none() {
            return Err(StartError::Engine(
                "attach_native requires a native-pointer instance with a VmCtx".into(),
            ));
        }
        let init = required::<(), ()>(&mut self.store, instance, init_name)?;
        let poll = required::<i32, i32>(&mut self.store, instance, poll_name)?;
        self.attach(instance, EntryInit::Root(init), EntryPoll::Root(poll))
    }

    /// A test program's case `case` of instance `instance`: `init` runs
    /// `hd.test.init(module)` and `poll` runs `hd.test(case, ctx)`, the
    /// two exports that dispatch by number (#1902).
    pub(crate) fn from_test(
        store: Store<Host>,
        engine: Arc<hd_engine::Engine>,
        instance: hd_engine::Instance,
        module: u32,
        case: u32,
    ) -> Result<Self, StartError> {
        Self::from_test_export(store, engine, instance, (module, case), "hd.test")
    }

    /// As [`Self::from_test`], with `poll` running `poll_name(case, ctx)`:
    /// `hd.test`, or a step instance's `hd.test.step` (`cli.test.durable`).
    pub(crate) fn from_test_export(
        mut store: Store<Host>,
        engine: Arc<hd_engine::Engine>,
        instance: hd_engine::Instance,
        (module, case): (u32, u32),
        poll_name: &str,
    ) -> Result<Self, StartError> {
        let init = required::<i32, ()>(&mut store, instance, "hd.test.init")?;
        let poll = required::<(i32, i32), i32>(&mut store, instance, poll_name)?;
        let mut this = Self::stopped(store, engine);
        this.attach(
            instance,
            EntryInit::Test(init, module.cast_signed()),
            EntryPoll::Test(poll, case.cast_signed()),
        )?;
        Ok(this)
    }

    /// Makes `instance`, in this store, the one that `init`, `poll` and
    /// `wake` drive, through its exports `init_name`, `poll_name` and
    /// `hd.wake`; the run it starts has not ended. A session enters each
    /// input this way.
    pub(crate) fn enter(
        &mut self,
        instance: hd_engine::Instance,
        init_name: &str,
        poll_name: &str,
    ) -> Result<(), StartError> {
        let init = required::<(), ()>(&mut self.store, instance, init_name)?;
        let poll = required::<i32, i32>(&mut self.store, instance, poll_name)?;
        self.attach(instance, EntryInit::Root(init), EntryPoll::Root(poll))
    }

    fn attach(
        &mut self,
        instance: hd_engine::Instance,
        init: EntryInit,
        poll: EntryPoll,
    ) -> Result<(), StartError> {
        let store = &mut self.store;
        if instance.vmctx_ptr(&*store).is_some() {
            let rodata = instance.shared_rodata(&*store);
            let host = store.data_mut();
            host.attach_native(instance);
            host.workers.rodata = rodata;
        } else {
            store.data_mut().guest_memory = GuestMemory::Linear;
            store.data_mut().memory = instance.get_memory(&mut *store, "hd.x");
        }
        // No facts body runs yet, whatever an earlier input left.
        store.data_mut().facts.clear();
        let wake = match instance.get_func(&mut *store, "hd.wake") {
            Some(f) => Some(
                f.typed::<i32, ()>(&*store)
                    .map_err(|e| StartError::Engine(format!("`hd.wake`: {e}")))?,
            ),
            None => None,
        };
        self.init = Some(init);
        self.instance = Some(instance);
        self.poll = Some(poll);
        self.wake = wake;
        // A scenario's further exports, when the module links them: only
        // scenario builds carry them, so their absence is not an error.
        self.cancel = optional_typed(store, instance, "hd.cancel")?;
        self.abandon = optional_typed(store, instance, "hd.abandon")?;
        self.cleanup = optional_typed(store, instance, "hd.scenario.cleanup")?;
        self.root_pending = false;
        self.repoll = false;
        self.cancelled = None;
        self.done = None;
        self.last_trapped = false;
        self.halt = None;
        Ok(())
    }
}

/// An entry's init: a root's `hd.init`, or a test program's
/// `hd.test.init` with its module's number.
enum EntryInit {
    Root(TypedFunc<(), ()>),
    Test(TypedFunc<i32, ()>, i32),
}

impl EntryInit {
    fn call(&self, store: &mut Store<Host>) -> Result<(), hd_engine::Error> {
        match self {
            Self::Root(f) => f.call(store, ()),
            Self::Test(f, module) => f.call(store, *module),
        }
    }
}

/// An entry's poll: a root's `hd.poll`, or a test program's `hd.test`
/// with its case's number.
enum EntryPoll {
    Root(TypedFunc<i32, i32>),
    Test(TypedFunc<(i32, i32), i32>, i32),
}

impl EntryPoll {
    fn call(&self, store: &mut Store<Host>, ctx: i32) -> Result<i32, hd_engine::Error> {
        match self {
            Self::Root(f) => f.call(store, ctx),
            Self::Test(f, case) => f.call(store, (*case, ctx)),
        }
    }
}

/// The export `name`, typed: an entry the driver needs.
fn required<Params, Results>(
    store: &mut Store<Host>,
    instance: hd_engine::Instance,
    name: &str,
) -> Result<TypedFunc<Params, Results>, StartError>
where
    Params: hd_engine::WasmParams,
    Results: hd_engine::WasmResults,
{
    optional_typed(store, instance, name)?
        .ok_or_else(|| StartError::Engine(format!("the module has no export `{name}`")))
}

/// An optional export, when the module links it: only a suspending entry
/// carries `hd.cancel` and `hd.abandon`, and only a scenario build
/// `hd.scenario.cleanup`, so absence is not an error here.
fn optional_typed<Params, Results>(
    store: &mut Store<Host>,
    instance: hd_engine::Instance,
    name: &str,
) -> Result<Option<TypedFunc<Params, Results>>, StartError>
where
    Params: hd_engine::WasmParams,
    Results: hd_engine::WasmResults,
{
    instance
        .get_func(&mut *store, name)
        .map(|f| {
            f.typed(&*store)
                .map_err(|e| StartError::Engine(format!("`{name}`: {e}")))
        })
        .transpose()
}

impl NativeInstance {
    /// One `hd.poll` with the driver's own context: the status, or the
    /// trap that ended the drive.
    /// The value of the module's exported `i32` global `name`, if it
    /// exports one.
    /// Wraps this instance's host in the durable engine `engine`, before
    /// the guest starts: from now on it sees every import call, wake and
    /// cancel (`host/boundary.rs`).
    pub fn wrap(&mut self, engine: crate::host::Wrapped) {
        self.store.data_mut().durable = Some(engine);
    }

    /// Before the guest starts, a durable resume's repairs
    /// (`hd_run::durable` replay docs): new handles start after the
    /// journal's, each call in flight is sent again under the handle the
    /// program holds or held settled for its `.finish`, and the output is
    /// muted while the journal replays.
    ///
    /// # Errors
    /// The engine could not plan or write the repair, or a resend failed.
    pub fn resume_durable(&mut self) -> Result<(), String> {
        let Some(engine) = self.store.data().durable.clone() else {
            return Ok(());
        };
        let ((handle_end, plans, lost), replaying) = {
            let mut guard = engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let repairs = guard
                .resume(&mut crate::host::boundary::HostProbe(self.store.data_mut()))
                .map_err(|e| format!("the durable resume: {e}"))?;
            (repairs, guard.replaying())
        };
        let host = self.store.data_mut();
        host.reactor.reserve(handle_end);
        // Before any resend, so a call in flight on a lost handle is
        // answered `Closed` too.
        host.lose(&lost)?;
        // Repair planning can finish a replay before the guest resumes.
        if replaying {
            host.begin_replay();
        } else {
            host.end_replay();
        }
        for (resend, handle, woken) in plans {
            let Some((module, name)) = resend else {
                self.store
                    .data_mut()
                    .reactor
                    .settle(handle.cast_signed(), woken);
                continue;
            };
            let h = handle.cast_signed();
            let func = self
                .linker
                .as_ref()
                .and_then(|l| l.get(&mut self.store, &module, &name).ok())
                .and_then(hd_engine::Extern::into_func)
                .ok_or_else(|| format!("the module does not import `{module}` `{name}`"))?;
            let ty = func.ty(&self.store);
            let zero = |t: hd_engine::ValType| match t {
                hd_engine::ValType::I64 => hd_engine::Val::I64(0),
                hd_engine::ValType::F32 => hd_engine::Val::F32(0),
                hd_engine::ValType::F64 => hd_engine::Val::F64(0),
                _ => hd_engine::Val::I32(0),
            };
            let params: Vec<hd_engine::Val> = ty.params().map(zero).collect();
            let mut results: Vec<hd_engine::Val> = ty.results().map(zero).collect();
            // The engine answers this call with the resend, whose
            // arguments the boundary makes from its request.
            self.store.data_mut().reactor.adopt(Some(h));
            let sent = func.call(&mut self.store, &params, &mut results);
            let host = self.store.data_mut();
            host.reactor.adopt(None);
            sent.map_err(|e| format!("the durable resume sent `{module}` `{name}` again: {e}"))?;
            // A resend that finished at once holds its reply in the
            // engine, for the `.finish`.
            if !host.reactor.has(h) {
                host.reactor.settle(h, woken);
            } else if woken {
                host.reactor.prewake(h);
            }
        }
        Ok(())
    }

    /// Writes the end of the run, `outcome`, to the engine that wraps the
    /// host: a panic the host reported, or the exit status. A run that
    /// ended in an internal error, or passed its time limit, has no end:
    /// it stays resumable, and a resume may give it more time.
    ///
    /// # Errors
    /// The engine could not write it.
    pub fn end_durable(&mut self, outcome: &RunEnd) -> Result<(), String> {
        let host = self.store.data();
        let panic = match outcome {
            RunEnd::Internal(_) | RunEnd::Diverged => return Ok(()),
            RunEnd::Panic { category, .. } if category == messages::TIME_LIMIT_CATEGORY => {
                return Ok(());
            }
            RunEnd::Panic {
                category, message, ..
            } => Some((category.as_str(), message.as_str())),
            _ => None,
        };
        with_engine(host, |pipe| {
            if !pipe.is_main() {
                return Ok(());
            }
            let early = pipe.check_end(op::END, |w| {
                if let Some((cat, msg)) = panic {
                    w.u8(tag::END_PANIC);
                    w.str(cat);
                    w.str(msg);
                } else {
                    w.u8(tag::END_EXIT);
                    w.u8(outcome.status());
                }
            })?;
            match early {
                Some(why) => Err(std::io::Error::other(why)),
                None => Ok(()),
            }
        })
        .map(drop)
        .map_err(|e| e.to_string())
    }

    pub(crate) fn poll_with(&mut self, ctx: i32) -> Result<i32, hd_engine::Error> {
        let status = self
            .poll
            .as_ref()
            .expect("a scenario module has hd.poll")
            .call(&mut self.store, ctx);
        self.root_pending = matches!(status, Ok(-1));
        status
    }

    /// One `hd.scenario.cleanup`: the cleanup result, or the end of a trap.
    pub(crate) fn cleanup_call(&mut self) -> Result<i32, hd_engine::Error> {
        self.cleanup
            .as_ref()
            .expect("a scenario module has hd.scenario.cleanup")
            .call(&mut self.store, ())
    }
}

/// V8's text of a trap, which the Node host prints as an internal error.
fn trap_text(trap: Trap) -> String {
    match trap {
        Trap::UnreachableCodeReached => "unreachable",
        Trap::MemoryOutOfBounds => "memory access out of bounds",
        Trap::IntegerDivisionByZero => "divide by zero",
        Trap::IntegerOverflow => "divide result unrepresentable",
        Trap::BadConversionToInteger => "float unrepresentable in integer range",
        Trap::NullReference => "dereferencing a null pointer",
        Trap::CastFailure => "illegal cast",
        Trap::ArrayOutOfBounds => "array element access out of bounds",
        Trap::AllocationTooLarge => "requested new array is too large",
        other => return other.to_string(),
    }
    .to_owned()
}

impl NativeInstance {
    /// A durable resume diverged from its journal: the output it held is
    /// written, and the run ends with status 1. The engine keeps the
    /// message (`Tier1::diverged`), and the embedder reports it as its
    /// refusal of the resume (`cli.resume.diverged`), in its own format.
    fn diverged(&mut self) -> RunEnd {
        let host = self.store.data_mut();
        host.end_replay();
        host.flush();
        self.finish(RunEnd::Diverged)
    }

    /// The program ended as `how` says while a durable resume still
    /// replayed: the divergence's end of the run.
    fn ended_early(&mut self, how: &str) -> Option<RunEnd> {
        let engine = self.store.data().durable.clone()?;
        let mut guard = engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.replaying() {
            return None;
        }
        let early = match guard.check_end(op::ENDED_EARLY, |w| w.str(how)) {
            Ok(why) => why,
            Err(e) => Some(guard.stop(e.to_string())),
        };
        drop(guard);
        early.map(|_| self.diverged())
    }

    /// Ends the run with status `status`, writing the held output; a
    /// durable resume that ends before its journal does diverged, and
    /// ends with status 1.
    pub(crate) fn end(&mut self, status: i32) -> RunEnd {
        if let Some(outcome) = self.ended_early(&format!("ended with status {status}")) {
            return outcome;
        }
        self.finish(RunEnd::Exit(status.to_le_bytes()[0]))
    }

    /// What the collector of a checked build that counts it freed, which no other
    /// module exports: `id:count` of each descriptor with one, for the suites to word
    /// (`selfhost/src/suites/freed.hd`).
    #[cfg(feature = "compiler")]
    fn freed(&mut self) -> Option<String> {
        let store = &mut self.store;
        let instance = self.instance?;
        let mut exported = |name| {
            let mut answer = [hd_engine::Val::I32(0)];
            let asked = instance.get_func(&mut *store, name)?;
            asked.call(&mut *store, &[], &mut answer).ok()?;
            crate::host::usize_arg(&answer, 0).ok()
        };
        let start = exported("hd.cycles.pointer")?;
        let length = exported("hd.cycles.length")?.checked_mul(8)?;
        store.data_mut().c_heap = instance.get_export(&mut *store, "hd.heap");
        let counts = crate::host::guest_heap_bytes(&*store, start, length)?;
        let counts = counts.as_chunks().0.iter().map(|n| u64::from_le_bytes(*n));
        let counts = counts.enumerate().filter(|(_, n)| *n != 0);
        let counts: Vec<String> = counts.map(|(id, n)| format!("{id}:{n}")).collect();
        Some(format!("cycles freed: {}\n", counts.join(" ")))
    }

    fn finish(&mut self, o: RunEnd) -> RunEnd {
        #[cfg(feature = "compiler")]
        if let Some(text) = self.freed() {
            self.store.data_mut().err(&text);
        }
        self.store.data_mut().finish_run(self.close_on_end);
        self.done = Some(o.clone());
        o
    }

    /// Reports a trap as the Node host does and ends the run with status 3,
    /// or with 130 for a run the host may cancel that a request stopped
    /// while Wasm ran (`cancel.rs`).
    pub(crate) fn trapped(&mut self, e: &hd_engine::Error) -> RunEnd {
        if matches!(e.downcast_ref::<Stop>(), Some(Stop::EndCase)) {
            return self.end(0);
        }
        // A resume that diverged from its journal is no panic of the
        // program: it says where, and ends with status 1.
        if let Some(Stop::Resume(_)) = e.downcast_ref::<Stop>() {
            return self.diverged();
        }
        if let Some(outcome) = self.ended_early("stopped") {
            return outcome;
        }
        self.last_trapped = true;
        // A guest trap has frames; a host stop (a time limit, a broken host
        // contract, an exhausted heap) has none, as on the Node host.
        // A step's panic has the step instance's frames, in the same
        // module.
        let frames = match (e.downcast_ref::<Trap>(), e.downcast_ref::<WasmBacktrace>()) {
            _ if let Some(Stop::Step(_, frames)) = e.downcast_ref::<Stop>() => frames.clone(),
            (Some(_), Some(trace)) if !limits::is_heap_exhausted(e) => trace
                .frames()
                .iter()
                .filter_map(|f| Some((f.func_index(), u32::try_from(f.module_offset()?).ok()?)))
                .collect(),
            _ => Vec::new(),
        };
        let stopped = self.host_cancel.is_some()
            && matches!(e.downcast_ref::<Stop>(), Some(Stop::Interrupted));
        let host = self.store.data_mut();
        if report_stop(host, e) {
            self.halt = Some(End::Stopped);
        }
        let end = if stopped {
            RunEnd::Cancelled
        } else if let Some(info) = host.take_panic() {
            RunEnd::Panic {
                category: info.category,
                message: info.message,
                frames,
                reported: true,
            }
        } else {
            RunEnd::Stopped
        };
        self.finish(end)
    }

    /// Ends a session input that was already interrupted before it began
    /// executing (e.g. Ctrl-C arrived while the input compiled, #3413).
    /// A suspending input (`hd.cancel` present) is reported as `cancelled`
    /// (`cli.repl.cancel`); a non-suspending one as `stopped`
    /// (`cli.repl.stop`). Neither runs any guest code.
    pub(crate) fn interrupt_before_start(&mut self) -> RunEnd {
        if let Some(flag) = &self.store.data().interrupt {
            flag.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let (halt, message) = if self.cancel.is_some() {
            (End::Cancelled, messages::CANCELLED)
        } else {
            (End::Stopped, messages::STOPPED)
        };
        self.halt = Some(halt);
        self.last_trapped = true;
        self.store.data_mut().err(message);
        self.store.data_mut().drain_output();
        self.finish(RunEnd::Stopped)
    }

    /// Ends the run after `error` from the host wait, where the root
    /// suspension is pending and no Wasm runs. A session's stop request
    /// then cancels the root (`cli.repl.cancel`), so its `defer` suites
    /// run, and the input ends as a panicking input does, reported as
    /// `cancelled`. Any other error, or a stop of a module without
    /// `hd.cancel`, is a trap.
    fn interrupted(&mut self, error: &hd_engine::Error) -> RunEnd {
        let Some(cancel) = self
            .cancel
            .filter(|_| matches!(error.downcast_ref::<Stop>(), Some(Stop::Interrupted)))
        else {
            return self.trapped(error);
        };
        // The request is spent on this cancel: the `defer` suites it runs
        // may call the host. Another request during them stops them.
        if let Some(flag) = &self.store.data().interrupt {
            flag.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(journal) = self.store.data_mut().journal.as_mut() {
            journal.cancel();
        }
        if let Err(error) = with_engine(self.store.data(), |pipe| {
            pipe.tell_scope(op::CANCELLED, |_| {})
        }) {
            return self.trapped(&error);
        }
        self.halt = Some(End::Cancelled);
        if let Err(error) = cancel.call(&mut self.store, ()) {
            return self.trapped(&error);
        }
        self.last_trapped = true;
        self.store.data_mut().err(messages::CANCELLED);
        self.finish(RunEnd::Stopped)
    }

    /// The wake a replayed input's record holds where it waits now; a
    /// record that holds none there is a divergence, which ends the run.
    fn replayed_wake(&mut self) -> Vec<u32> {
        let host = self.store.data_mut();
        let woken = host
            .check_deadline()
            .and_then(|()| match host.replay.as_mut() {
                Some(replay) => replay.wake().map_err(|_| Stop::Diverged.into()),
                None => Err(Stop::Internal("a wake served with no replay".into()).into()),
            });
        match woken {
            Ok(handles) => handles,
            // The run is over; the next poll returns how.
            Err(error) => {
                self.trapped(&error);
                vec![0]
            }
        }
    }

    /// Acts on a cancel request that finds the root pending, or on a
    /// cleanup bound that has passed (`cancel.rs`): the request is taken
    /// from the stop flag, and `hd.cancel` or `hd.abandon` runs. Its error
    /// is the trap of that call.
    ///
    /// A durable run's cancel is a `Cancel` row, written before
    /// `hd.cancel` runs, and its resume's replay takes the step again
    /// there ([`Self::replayed_cancel`]); a request while the journal
    /// replays waits for the boundary. An abandon is not journaled: it
    /// follows the cleanup bound, and a resume after it finishes the
    /// cleanup live.
    fn host_cancel_step(&mut self) -> hd_engine::Result<()> {
        if !self.root_pending {
            return Ok(());
        }
        let replayed = std::mem::take(&mut self.replayed_cancel);
        let host = self.store.data();
        let replaying = host.durable.as_ref().is_some_and(|engine| {
            engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .replaying()
        });
        let asked = replayed
            || (!replaying
                && host
                    .interrupt
                    .as_ref()
                    .is_some_and(|flag| flag.swap(false, Ordering::Relaxed)));
        let step = match self.host_cancel.as_mut() {
            Some(cancel) => cancel.next(asked, Instant::now()),
            None if replayed => Some(CancelStep::Cancel),
            None => return Ok(()),
        };
        self.store.data_mut().cleanup = self.cleanup_deadline();
        let func = match step {
            Some(CancelStep::Cancel) => {
                with_engine(self.store.data(), |pipe| {
                    pipe.tell_scope(op::CANCELLED, |_| {})
                })?;
                self.cancel
            }
            Some(CancelStep::Abandon) => self.abandon,
            None => return Ok(()),
        };
        match func {
            Some(func) => func.call(&mut self.store, ()),
            None => Ok(()),
        }
    }

    /// Whether `error`, from a host wait, is a cancel request this run
    /// acts on rather than the end of the run.
    fn cancel_request(&self, error: &hd_engine::Error) -> bool {
        self.host_cancel.is_some()
            && self.root_pending
            && matches!(error.downcast_ref::<Stop>(), Some(Stop::Interrupted))
    }

    /// The deadline the host waits for while it bounds a cleanup.
    fn cleanup_deadline(&self) -> Option<Instant> {
        self.host_cancel.as_ref().and_then(HostCancel::deadline)
    }

    /// The batch that asks the driver for a poll with no completion:
    /// `wake` delivers nothing for it, and the poll takes the request.
    fn repoll_now(&mut self) -> Vec<u32> {
        self.repoll = true;
        vec![0]
    }

    /// One `hd.poll` as the run's driver, context 0: the status,
    /// pending, or the end of a trap. A root that ended cancelled ends the
    /// run with `cancelled` on standard error and status 130
    /// (`cli.cancel.cancelled`).
    fn step(&mut self) -> Poll<RunEnd> {
        if let Err(error) = self.host_cancel_step() {
            return Poll::Ready(self.trapped(&error));
        }
        if let Err(error) = self.store.data().check_deadline() {
            return Poll::Ready(self.trapped(&error));
        }
        let host = self.store.data_mut();
        if let Some(journal) = host.journal.as_mut() {
            journal.poll();
        }
        if let Some(replay) = host.replay.as_mut() {
            replay.poll();
        }
        if let Some(engine) = &host.durable {
            engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .polls += 1;
        }
        match self
            .poll
            .as_ref()
            .expect("a live instance has hd.poll")
            .call(&mut self.store, 0_i32)
        {
            Ok(-1) => {
                self.root_pending = true;
                // A replayed input waits when its record wakes it next. A
                // bounded cleanup waits for its deadline at least.
                let host = self.store.data();
                let waiting = host
                    .replay
                    .as_ref()
                    .map_or_else(|| host.waiting(), hd_run::journal::Replay::wake_next)
                    || self.cleanup_deadline().is_some()
                    // A durable resume's replay waits where its journal
                    // has the wake, or diverges there.
                    || host.durable.as_ref().is_some_and(|engine| {
                        engine
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .replaying()
                    });
                if waiting {
                    Poll::Pending
                } else {
                    let e = deadlock(self.store.data_mut());
                    Poll::Ready(self.trapped(&e))
                }
            }
            Ok(status) => {
                self.root_pending = false;
                if let Err(error) = self.store.data().check_deadline() {
                    return Poll::Ready(self.trapped(&error));
                }
                if status == CANCELLED_END || status == CANCELLED_END - 1 {
                    let abandoned = status != CANCELLED_END;
                    self.cancelled = Some(abandoned);
                    self.store.data_mut().err(if abandoned {
                        messages::ABANDONED
                    } else {
                        messages::CANCELLED
                    });
                    let end = RunEnd::Cancelled;
                    if let Some(diverged) =
                        self.ended_early(&format!("ended with status {}", end.status()))
                    {
                        return Poll::Ready(diverged);
                    }
                    return Poll::Ready(self.finish(end));
                }
                Poll::Ready(self.end(status))
            }
            Err(e) => Poll::Ready(self.trapped(&e)),
        }
    }
}

impl Instance for NativeInstance {
    fn init(&mut self) -> RunEnd {
        if let Some(outcome) = &self.done {
            return outcome.clone();
        }
        if let Err(error) = self.store.data().check_deadline() {
            return self.trapped(&error);
        }
        match self
            .init
            .as_ref()
            .expect("a live instance has hd.init")
            .call(&mut self.store)
        {
            Ok(()) => match self.store.data().check_deadline() {
                Ok(()) => RunEnd::Exit(0),
                Err(error) => self.trapped(&error),
            },
            Err(e) => self.trapped(&e),
        }
    }
    fn poll(&mut self) -> Poll<RunEnd> {
        if let Some(o) = &self.done {
            return Poll::Ready(o.clone());
        }
        self.step()
    }
    fn wake(&mut self, handles: &[u32]) {
        if std::mem::take(&mut self.repoll) {
            return;
        }
        let Some(wake) = self.wake.filter(|_| self.done.is_none()) else {
            return;
        };
        if let Some(journal) = self.store.data_mut().journal.as_mut() {
            journal.wake(handles);
        }
        if let Err(error) = with_engine(self.store.data(), |pipe| {
            pipe.tell_scope(op::WAKE, |w| {
                for handle in handles {
                    w.u32(*handle);
                }
            })
        }) {
            self.trapped(&error);
            return;
        }
        let n = match deliver_batch(&mut self.store, handles) {
            Ok(count) => count,
            Err(error) => {
                self.trapped(&error);
                return;
            }
        };
        if let Err(e) = wake.call(&mut self.store, n) {
            self.trapped(&e);
        }
    }
    /// Waits for at least one completion. The returned batch is delivered
    /// only by wake; no exchange-buffer preload is required or performed.
    fn completed(&mut self) -> Vec<u32> {
        if self.store.data().replay.is_some() {
            return self.replayed_wake();
        }
        if let Some(engine) = self.store.data().durable.clone() {
            let mut guard = engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.replaying() {
                let waited = guard.waited();
                let replaying = guard.replaying();
                drop(guard);
                if !replaying {
                    self.store.data_mut().end_replay();
                }
                return match waited {
                    Ok(Some(handles)) => handles,
                    // The host cancelled here: the next poll cancels the
                    // root, and the run goes on through its cleanup.
                    Ok(None) => {
                        self.replayed_cancel = true;
                        self.repoll_now()
                    }
                    Err(message) => {
                        self.trapped(&Stop::Resume(message).into());
                        vec![0]
                    }
                };
            }
        }
        loop {
            match complete(&mut self.store) {
                Ok(handles) if handles.is_empty() => {}
                Ok(handles) => return handles,
                Err(e) if self.cancel_request(&e) => return self.repoll_now(),
                // The run is over; the next poll returns how.
                Err(e) => {
                    self.interrupted(&e);
                    return vec![0];
                }
            }
            let bound = self.cleanup_deadline();
            if bound.is_some_and(|d| Instant::now() >= d) {
                return self.repoll_now();
            }
            match self.store.data_mut().wait_bounded(bound) {
                Ok(true) => {}
                Ok(false) => return Vec::new(),
                Err(error) if self.cancel_request(&error) => return self.repoll_now(),
                Err(error) => {
                    self.interrupted(&error);
                    return vec![0];
                }
            }
        }
    }
}

/// Writes the report of the stop `e` to `host`'s standard error, as a
/// panic report when the host knows its category, and flushes the
/// output before it; whether `e` was the host's interrupt. The main
/// instance's trap and a thread's stop that stops the program share it.
pub(crate) fn report_stop(host: &mut Host, e: &hd_engine::Error) -> bool {
    let mut interrupted = false;
    host.flush();
    if limits::is_heap_exhausted(e) {
        host.report_panic(messages::HEAP_CATEGORY, messages::HEAP);
    } else if let Some(error) = e.downcast_ref::<crate::codec::DecodeError>() {
        host.report_panic(messages::CONTRACT_CATEGORY, &error.to_string());
    } else if let Some(stop) = e.downcast_ref::<Stop>() {
        match stop {
            Stop::Contract(m) => host.report_panic(messages::CONTRACT_CATEGORY, m),
            Stop::Unsupported(m) => host.report_panic(messages::UNSUPPORTED_CATEGORY, m),
            Stop::Step(report, _) => host.adopt_panic(report),
            // The engine keeps the divergence's message for the
            // embedder's refusal, as `NativeInstance::diverged` says.
            Stop::Resume(_) => host.end_replay(),
            Stop::HeapExhausted => {
                host.report_panic(messages::EXCHANGE_CATEGORY, messages::EXCHANGE);
            }
            Stop::TimeLimit => host.report_time_limit(),
            Stop::Interrupted => {
                host.err(messages::STOPPED);
                interrupted = true;
            }
            Stop::Internal(m) => host.err(&format!("internal error: {m}\n")),
            Stop::Deadlock | Stop::Diverged => {}
            Stop::EndCase => unreachable!("handled before panic reporting"),
        }
    } else if let Some(Trap::StackOverflow) = e.downcast_ref::<Trap>() {
        host.report_panic(messages::STACK_CATEGORY, messages::STACK);
    } else if !host.reported {
        let text = match e.downcast_ref::<Trap>() {
            Some(t) => trap_text(*t),
            None => format!("{e:#}"),
        };
        host.err(&format!("internal error: {text}\n"));
    }
    interrupted
}
