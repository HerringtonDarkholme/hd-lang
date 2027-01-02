//! The instances that a program has beside its own, each on an OS thread: a worker of
//! `std.remote` and the threads of `std.thread`. Also a task's wait for such a thread.
//!
//! What a worker is sent and replies is hd's (`lib/std/workers_internal.hd`): the host
//! starts the instance (`hd:rt` `worker`), which runs `hd.init`, then `hd.worker`, and
//! has the two open files of their socket. Where hd does not make that socket, as for a
//! program in Wasm memory, on Windows and in a run that the host records, each
//! `Workers.send` has an instance of its own, which serves the one frame.
//!
//! Cost: one thread and one instance per start.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use hd_engine::{Caller, Val};

use crate::abi::{CrossError, HostMethod, Id};
use crate::codec::encode;
use crate::host::offload::{finished, not_completed};
use crate::host::{Host, HostIo, Ret, bytes};
use crate::native::Suspension;
use crate::runtime::reactor::Done;

/// What a worker is made of: the parent's engine and module.
#[derive(Clone)]
pub(crate) struct Spawn {
    pub(crate) config: crate::engine::EngineConfig,
    pub(crate) engine: Arc<hd_engine::Engine>,
    pub(crate) network: crate::Network,
    pub(crate) module: Arc<hd_engine::Module>,
    /// The module's package contract, which a step instance binds its C
    /// providers by (`cli.durable.step.host`).
    pub(crate) package: Option<Arc<crate::host::package::Package>>,
    /// A test program's host kind, whose imports its threads link too.
    #[cfg(feature = "compiler")]
    pub(crate) test: Option<crate::test_engine::TestHostKind>,
    pub(crate) linked: Linked,
}

/// The imports of a program's threads on the system's memory: those of its main instance,
/// or what the first thread found, if that one has a package's providers or a recorder. A
/// thread of the compiler lives for less than the search takes.
/// Those of a program in Wasm memory have its heap too, which a store owns.
pub(crate) type Linked = Arc<OnceLock<Result<hd_engine::InstancePre<Host>, String>>>;

/// What an instance has of those beside it.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) spawn: Option<Spawn>,
    /// The shared heap of a program in Wasm memory that spawned a thread, or of a
    /// thread: its instances run on one heap (`module.rt.thread.heap`).
    pub(crate) heap: Option<hd_engine::SharedMemory>,
    /// The `.rodata` mapping of a program on the system's memory, with its
    /// writable static tail. Every thread instance attaches it.
    pub(crate) rodata: Option<Arc<hd_engine::MappedRodata>>,
    /// Shared across native-pointer threads sharing the process address space;
    /// set once `thread_spawn` starts a native OS thread so host reads/writes
    /// switch to relaxed `AtomicU8` accesses.
    pub(crate) threaded: Arc<AtomicBool>,
    /// [`crate::RunOptions::ends_with_thread`], which each thread's threads share.
    pub(crate) ends_with_thread: Option<u8>,
    pub(crate) port: Port,
    /// This instance's end of the socket between a program and its worker.
    #[cfg(unix)]
    pub(crate) socket: Option<std::os::fd::OwnedFd>,
}

/// The one frame of an instance that serves one, and its reply (`WorkerPort`).
#[derive(Default)]
pub(crate) struct Port {
    pub(crate) frame: Option<Vec<u8>>,
    pub(crate) reply: Option<Vec<u8>>,
}

/// The `List[u8]` argument, as its codec wrote it.
fn frame(caller: &mut Caller<'_, Host>, params: &[Val]) -> hd_engine::Result<Vec<u8>> {
    let encoded = bytes(caller, params, 0)?;
    Ok(crate::codec::Dec::new(&encoded).bytes()?.to_vec())
}

/// `Workers.send`'s `.start` or `.finish`, or a `WorkerPort` method.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    match method.id {
        Id::WorkersSend if finish => match finished(caller, params)? {
            Done::Workers(reply) => Ok(Ret::encoded(reply)),
            _ => Err(not_completed()),
        },
        Id::WorkersSend => {
            let port = Port {
                frame: Some(frame(caller, params)?),
                reply: None,
            };
            let host = caller.data_mut();
            let (h, answer) = host.reactor.answered(None, |reply: Option<Vec<u8>>| {
                Done::Workers(encode(&reply.ok_or(CrossError::Unreachable)))
            });
            if let Some(spawn) = host.workers.spawn.clone() {
                // ruled out: a send whose thread does not start has lost its answer.
                let _ = spawn.worker(
                    move |host| host.workers.port = port,
                    |host| {
                        if let Some(reply) = host.workers.port.reply.take() {
                            answer.give(reply);
                        }
                    },
                );
            }
            Ok(Ret::pair(1, h))
        }
        Id::WorkerPortNext => {
            let next = caller.data_mut().workers.port.frame.take();
            Ok(Ret::value(&next))
        }
        Id::WorkerPortReply => {
            let reply = frame(caller, params)?;
            caller.data_mut().workers.port.reply = Some(reply);
            Ok(Ret::void())
        }
        _ => Err(crate::host::misrouted(method)),
    }
}

/// `hd:rt` `worker` ([`std.rt.sys.host_worker`]): starts the worker that has the open
/// file `theirs`. The program's own, `ours`, is the host's too.
///
/// [`std.rt.sys.host_worker`]: ../../../lib/std/rt/sys.hd
#[cfg(unix)]
#[allow(unsafe_code)]
pub(crate) fn start(host: &mut Host, ours: i32, theirs: i32) {
    use std::os::fd::{FromRawFd as _, OwnedFd};
    if ours < 0 || theirs < 0 {
        return;
    }
    // SAFETY: only `std.workers_internal` calls this, with the ends of a socket that it
    // has made for this call and closes itself no more.
    let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) };
    host.workers.socket = Some(ours);
    if let Some(spawn) = host.workers.spawn.clone() {
        // ruled out: without a thread the file is closed, which says so.
        let _ = spawn.worker(move |host| host.workers.socket = Some(theirs), |_| ());
    }
}

impl Spawn {
    /// The engine and module that an instance with providers starts from.
    pub(crate) fn instantiator(&self) -> (crate::engine::NativeEngine, crate::engine::Module) {
        let engine = crate::engine::NativeEngine {
            config: self.config,
            engine: Arc::clone(&self.engine),
        };
        let module = crate::engine::Module(Arc::clone(&self.module), self.package.clone());
        (engine, module)
    }

    /// The host of an instance with no provider.
    fn host(&self) -> Host {
        Host::new(
            HostIo::process(),
            Vec::new(),
            String::new(),
            hd_run::Grants::default(),
            None,
            self.network,
        )
    }

    /// A new OS thread that an instance has to itself.
    fn thread(&self, name: &str) -> std::thread::Builder {
        std::thread::Builder::new()
            .name(name.into())
            .stack_size(crate::engine::thread_stack(&self.config))
    }

    /// Runs a worker instance to its end on a thread of its own, a trap included.
    /// `before` gives its host what it serves, and `after` takes what it left there.
    ///
    /// cost: one thread and one instance.
    fn worker(
        self,
        before: impl FnOnce(&mut Host) + Send + 'static,
        after: impl FnOnce(&mut Host) + Send + 'static,
    ) -> std::io::Result<()> {
        let thread = self.thread("hd-worker");
        // cost: one OS thread per started worker
        let run = move || {
            use hd_run::Instance as _;
            let mut host = self.host();
            before(&mut host);
            let (engine, module) = self.instantiator();
            if let Ok(mut inst) = engine.instantiate_worker(&module, host)
                && inst.init() == hd_run::RunEnd::Exit(0)
            {
                hd_run::drive(&mut inst, usize::MAX);
                after(inst.store.data_mut());
            }
        };
        thread.spawn(run).map(drop)
    }
}

type Started = (
    hd_engine::Store<Host>,
    hd_engine::Func,
    Option<hd_engine::Global>,
);

/// What the threads of a program import, but for its heap. Cost: a step for each import.
fn imports_of(spawn: &Spawn) -> Result<hd_engine::Linker<Host>, String> {
    let module = &spawn.module;
    let mut linker = hd_engine::Linker::new(&spawn.engine);
    #[cfg(feature = "compiler")]
    if let Some(kind) = spawn.test {
        crate::host::define_test(&mut linker, module, kind)?;
        return Ok(linker);
    }
    // The package's provider imports link as the main instance's do, with no
    // provider behind them.
    let mut defined = hd_base::HashSet::default();
    crate::host::package::define_absent(
        &mut linker,
        module,
        spawn.package.as_deref(),
        &mut defined,
    )?;
    crate::host::define(&mut linker, module, &mut defined)?;
    Ok(linker)
}

/// A module whose imports `linker` gives.
fn ready(
    linker: &hd_engine::Linker<Host>,
    module: &hd_engine::Module,
) -> Result<hd_engine::InstancePre<Host>, String> {
    let ready = linker.instantiate_pre(module);
    ready.map_err(|e| format!("{e:#}"))
}

/// What each thread of a program in the system's memory makes its instance from.
/// Cost: [`imports_of`] once for a program.
fn linked(spawn: &Spawn) -> &Result<hd_engine::InstancePre<Host>, String> {
    let made = || imports_of(spawn).and_then(|linker| ready(&linker, &spawn.module));
    spawn.linked.get_or_init(made)
}

/// The instance of a program's thread that has `state`: its store, `hd.thread` and how
/// many locks it holds.
fn thread_instance(spawn: &Spawn, state: State) -> Result<Started, String> {
    let (engine, module) = (&spawn.engine, &spawn.module);
    let rodata = state.rodata.clone();
    let mut host = spawn.host();
    host.workers = state;
    let mut store = crate::engine::new_store(engine, host, spawn.config.epochs)
        .map_err(|e| format!("{e:?}"))?;
    if let Some(rodata) = rodata {
        store.set_shared_rodata(rodata);
    }
    let instance = if module.is_native_mem() {
        let linked = linked(spawn).as_ref();
        linked.map_err(String::clone)?.instantiate(&mut store)
    } else {
        let mut linker = imports_of(spawn)?;
        crate::engine::link_heap(&mut linker, &mut store, module)?;
        ready(&linker, module)?.instantiate(&mut store)
    }
    .map_err(|e| format!("{e:#}"))?;
    if instance.vmctx_ptr(&store).is_some() {
        store.data_mut().attach_native(instance);
    } else {
        store.data_mut().memory = instance.get_memory(&mut store, "hd.x");
    }
    let start = instance
        .get_func(&mut store, "hd.thread")
        .ok_or_else(|| "the module exports no `hd.thread`".to_owned())?;
    let held = instance.get_global(&mut store, "hd.held_locks");
    Ok((store, start, held))
}

/// Starts a thread of the program of `host` (`module.rt.thread.spawn`): an OS thread with
/// an instance of its module on the same memory, which runs `hd.thread(block, 0)`, or
/// `hd.thread(block, 2)` once that stopped, so the threads that wait for it wake. Whether
/// its instance started.
///
/// Cost: one thread and one instance. In the system's memory the new thread makes its
/// instance while the caller goes on, since only a system that has no memory left can
/// refuse one there, and that ends the process. In a Wasm memory the caller waits for it.
pub(crate) fn start_thread(host: &Host, block: usize) -> bool {
    let Some(spawn) = host.workers.spawn.clone() else {
        return false;
    };
    let native = host.is_native_memory();
    if native {
        if let Err(error) = linked(&spawn) {
            eprintln!("hd: a thread's instance did not start: {error}");
            return false;
        }
        host.workers.threaded.store(true, Ordering::Release);
    }
    let state = State {
        spawn: Some(spawn.clone()),
        heap: host.workers.heap.clone(),
        rodata: host.workers.rodata.clone(),
        threaded: Arc::clone(&host.workers.threaded),
        ends_with_thread: host.workers.ends_with_thread,
        ..State::default()
    };
    let (tx, rx) = mpsc::channel();
    let counted = spawn.engine.counts().then(Counted::new);
    // cost: one OS thread per program thread_spawn call
    let run = {
        let spawn = spawn.clone();
        move || {
            let _counted = counted;
            let (mut store, start, held) = match thread_instance(&spawn, state) {
                Ok(started) => started,
                Err(error) => {
                    // This host starts threads, so a thread whose instance
                    // does not start is a host error: say so, rather than
                    // let `std.thread` run the closure here unannounced.
                    eprintln!("hd: a thread's instance did not start: {error}");
                    if native {
                        std::process::exit(3);
                    }
                    // ruled out: the parent stopped waiting only when it ended.
                    let _ = tx.send(false);
                    return;
                }
            };
            let _ = tx.send(true);
            // An address crosses back as the bits of its class: an `i32`
            // on Wasm32, an `i64` on Wasm64 and on the system's memory.
            let wide = (start.ty(&store).params().next())
                .is_some_and(|t| matches!(t, hd_engine::ValType::I64));
            let at = if wide {
                Val::I64((block as u64).cast_signed())
            } else {
                Val::I32(u32::try_from(block).unwrap_or_default().cast_signed())
            };
            let call = |store: &mut hd_engine::Store<_>, stopped: i32| {
                start.call(store, &[at, Val::I32(stopped)], &mut [])
            };
            if let Err(error) = call(&mut store, 0) {
                end_with_thread(&mut store, held, &error);
                // ruled out: a trap here leaves its waiters as they were.
                let _ = call(&mut store, 2);
                if native {
                    // The state word is the fifth of the block
                    // (`thread_start` in `selfhost/src/emit/rt/entry.hd`).
                    let state = block + 4 * size_of::<u64>();
                    let _ = hd_engine::os_notify(state as *const AtomicU32);
                }
            }
            if spawn.engine.counts() {
                crate::engine::count_fuel(&mut store);
            }
        }
    };
    spawn.thread("hd-thread").spawn(run).is_ok() && (native || rx.recv() == Ok(true))
}

/// Ends the process, with the report of `error`, if the thread that it stopped is not to
/// stop alone: one of a run with [`crate::RunOptions::ends_with_thread`], or one that holds
/// a lock, whose waiters would hang (`module.rt.thread.stop.held`, the panic status).
fn end_with_thread(
    store: &mut hd_engine::Store<Host>,
    held: Option<hd_engine::Global>,
    error: &hd_engine::Error,
) {
    let holds = held.is_some_and(|g| g.get(&mut *store).i32().is_some_and(|n| n > 0));
    let host = store.data_mut();
    if let Some(status) = host.workers.ends_with_thread.or(holds.then_some(3)) {
        crate::instance::report_stop(host, error);
        // The trapped run's end: it flushes, then waits until the output writer has given
        // every accepted byte, the report too, to the OS before the process exits.
        host.finish_run(true);
        std::process::exit(i32::from(status));
    }
}

/// How many threads of a metered program have yet to count what they ran.
static COUNTING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One of [`COUNTING`], until its drop.
struct Counted;

impl Counted {
    fn new() -> Self {
        *COUNTING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Self
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        *COUNTING.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        COUNTING.1.notify_all();
    }
}

/// Waits until the threads of a metered program have counted what they ran,
/// which they do just after the program sees their end. A thread that the
/// program did not wait for is not worth more than a second.
pub(crate) fn all_counted() {
    let counting = COUNTING.0.lock().unwrap_or_else(PoisonError::into_inner);
    // ruled out: a thread that still runs has no count to give.
    let _ = COUNTING
        .1
        .wait_timeout_while(counting, Duration::from_secs(1), |n| *n > 0);
}

/// The notifies that cancelled watches sent.
#[cfg(feature = "testing")]
pub static WATCH_NOTIFIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A task's wait for a thread of the program to end (`module.rt.thread.running`): a
/// pending call that one waiter thread completes once `wait` returns, which is when its
/// word no longer holds what the task saw, or `notify` woke it. The call's abort wakes
/// the waiter and blocks until it has left the wait, so it never sleeps on a word whose
/// block, which the task owns until the abort returns, was freed. An error when no
/// thread starts. Cost: one OS thread per pending wait, asleep in the wait; an abort
/// sends one notify, and one more each millisecond only while the waiter has yet to
/// enter the wait.
fn watch_by(
    wait: impl FnOnce() + Send + 'static,
    notify: impl Fn() + Send + 'static,
) -> std::io::Result<Suspension> {
    use std::sync::mpsc::RecvTimeoutError;
    let stop = Arc::new(AtomicBool::new(false));
    // The waiter holds `inside` until it has left the wait; dropping it
    // ends `left`.
    let (inside, left) = mpsc::channel::<()>();
    let (call, done) = crate::native::pending::<()>({
        let stop = Arc::clone(&stop);
        move || {
            stop.store(true, Ordering::SeqCst);
            // A waiter that read `stop` before the store can enter the wait
            // after a notify, so the notify repeats until it has left.
            loop {
                #[cfg(feature = "testing")]
                WATCH_NOTIFIES.fetch_add(1, Ordering::SeqCst);
                notify();
                let wait = left.recv_timeout(Duration::from_millis(1));
                if !matches!(wait, Err(RecvTimeoutError::Timeout)) {
                    break;
                }
            }
        }
    });
    let waiter = std::thread::Builder::new().name("hd-watch".into());
    // cost: one OS thread per pending wait for a thread's end
    waiter.spawn(move || {
        if !stop.load(Ordering::SeqCst) {
            wait();
        }
        done.complete(Ok(()));
        drop(inside);
    })?;
    Ok(Suspension::new(call, |(), _| Ok(Vec::new())))
}

/// [`watch_by`] for the word at `address` of the system's memory.
///
/// # Safety
/// `address` must point to a live, 4-byte-aligned [`AtomicU32`] that remains
/// valid until either the suspension completes or its abort returns.
#[allow(unsafe_code)]
pub unsafe fn watch_native(address: usize, seen: u32) -> std::io::Result<Suspension> {
    if address == 0 || !address.is_multiple_of(align_of::<AtomicU32>()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "watch_native address is null or misaligned",
        ));
    }
    watch_by(
        move || {
            // SAFETY: the caller's contract: an abort returns only after this.
            let _ = unsafe { hd_engine::os_wait_u32(address as *const AtomicU32, seen) };
        },
        move || {
            let _ = hd_engine::os_notify(address as *const AtomicU32);
        },
    )
}

/// [`watch_by`] for the word at `address` of `heap`.
pub fn watch(
    heap: hd_engine::SharedMemory,
    address: u64,
    seen: u32,
) -> std::io::Result<Suspension> {
    let waits = heap.clone();
    watch_by(
        move || {
            let _ = waits.atomic_wait32(address, seen, None);
        },
        move || {
            let _ = heap.atomic_notify(address, u32::MAX);
        },
    )
}
