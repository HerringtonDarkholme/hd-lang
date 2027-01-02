//! `std.remote`'s host workers (`std-remote.workers.host`): the first
//! `Workers.send!` starts an OS thread with a second instance of the
//! program's module, which runs `hd.init`, then `hd.worker`
//! (`std.remote.worker_serve`). Its `WorkerPort.next` takes each frame
//! from a channel, and `reply` answers the send that frame came from, so
//! the program's other operations go on meanwhile. The worker skips a frame
//! whose send was cancelled, which wants no answer any more. Cost:
//! one thread and one instance per run; per send, one copy of the frame
//! and one of the reply each way.

use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::Duration;

use hd_engine::{Caller, Val};

use crate::abi::{CrossError, HostMethod, Id};
use crate::codec::{Enc, encode};
use crate::host::offload::{finished, not_completed};
use crate::host::{Host, HostIo, Ret, bytes};
use crate::native::Suspension;
use crate::runtime::reactor::{Answer, Done};

/// A frame for the worker, and where its reply goes.
type Job = (Vec<u8>, Answer<Vec<u8>>);
/// A worker's frames, and the reply of the one taken.
pub type Port = (mpsc::Receiver<Job>, Option<Answer<Vec<u8>>>);

impl Spawn {
    /// The engine and module a durable run's step instance starts from.
    pub(crate) fn instantiator(&self) -> (crate::engine::NativeEngine, crate::engine::Module) {
        let engine = crate::engine::NativeEngine {
            config: self.config,
            engine: Arc::clone(&self.engine),
            profile: self.profile,
        };
        let module = crate::engine::Module(Arc::clone(&self.module), None, self.package.clone());
        (engine, module)
    }
}

/// What a worker is made of: the parent's engine and module.
#[derive(Clone)]
pub(crate) struct Spawn {
    pub(crate) config: crate::engine::EngineConfig,
    pub(crate) engine: Arc<hd_engine::Engine>,
    pub(crate) profile: crate::profiles::RuntimeProfile,
    pub(crate) network: crate::Network,
    pub(crate) module: Arc<hd_engine::Module>,
    /// The module's package contract, which a step instance binds its C
    /// providers by (`cli.durable.step.host`).
    pub(crate) package: Option<Arc<crate::host::package::Package>>,
    /// A test program's host kind, whose imports its threads link too.
    #[cfg(feature = "compiler")]
    pub(crate) test: Option<crate::test_engine::TestHostKind>,
}

/// One instance's workers: in a parent, the running worker's channel; in
/// a worker, its frames and the reply of the one taken.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) spawn: Option<Spawn>,
    /// The heap a program that starts threads shares with them
    /// (`module.rt.thread.heap`); unused (`None`) in native-pointer mode.
    pub(crate) heap: Option<hd_engine::SharedMemory>,
    /// Shared `.rodata` mapping (including its writable static tail) shared
    /// across all threads of a native-pointer instance.
    pub(crate) rodata: Option<Arc<hd_engine::MappedRodata>>,
    /// Shared across native-pointer threads sharing the process address space;
    /// set once `thread_spawn` starts a native OS thread so host reads/writes
    /// switch to relaxed `AtomicU8` accesses.
    pub(crate) threaded: Arc<AtomicBool>,
    /// [`crate::RunOptions::ends_with_thread`], which each thread's threads share.
    pub(crate) ends_with_thread: Option<u8>,
    link: Option<mpsc::Sender<Job>>,
    pub(crate) port: Option<Port>,
}

/// The `List[u8]` argument, as its codec wrote it.
fn frame(caller: &mut Caller<'_, Host>, params: &[Val]) -> hd_engine::Result<Vec<u8>> {
    let encoded = bytes(caller, params, 0)?;
    Ok(crate::codec::Dec::new(&encoded).bytes()?.to_vec())
}

fn lost() -> Enc {
    encode(&Err::<Vec<u8>, _>(CrossError::Unreachable))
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
            let frame = frame(caller, params)?;
            let host = caller.data_mut();
            let (h, answer) = host.reactor.answered(None, |reply| {
                Done::Workers(reply.map_or_else(lost, |reply| encode(&Ok::<_, CrossError>(reply))))
            });
            // A worker that ended takes no job: the next one starts. With none, the
            // job's end is the send's.
            let mut job = (frame, answer);
            for _ in 0..2 {
                let Some(link) = host.workers.link() else {
                    break;
                };
                match link.send(job) {
                    Ok(()) => break,
                    Err(mpsc::SendError(back)) => {
                        job = back;
                        host.workers.link = None;
                    }
                }
            }
            Ok(Ret::pair(1, h))
        }
        Id::WorkerPortNext => {
            let next = caller.data_mut().workers.port.as_mut().and_then(take);
            Ok(Ret::value(&next))
        }
        Id::WorkerPortReply => {
            let frame = frame(caller, params)?;
            if let Some((_, reply)) = &mut caller.data_mut().workers.port
                && let Some(to) = reply.take()
            {
                to.give(frame);
            }
            Ok(Ret::void())
        }
        _ => Err(crate::host::misrouted(method)),
    }
}

/// The next frame whose send still waits, which `reply` then answers. A
/// frame whose send was cancelled before the worker took it is dropped
/// unrun (`std-host.op.cancel`); one already taken runs to its end, and its
/// reply comes too late. Cost: one check per frame.
#[must_use]
pub fn take((frames, reply): &mut Port) -> Option<Vec<u8>> {
    let (frame, to) = frames.iter().find(|(_, to)| to.is_wanted())?;
    *reply = Some(to);
    Some(frame)
}

impl State {
    /// The running worker's channel, after starting one if none runs.
    fn link(&mut self) -> Option<mpsc::Sender<Job>> {
        if self.link.is_none() {
            self.link = self.spawn.as_ref().and_then(start);
        }
        self.link.clone()
    }
}

/// Starts a worker thread on `spawn`'s module. Its channel closes when its
/// instance ends, a trap included.
fn start(spawn: &Spawn) -> Option<mpsc::Sender<Job>> {
    let (tx, rx) = mpsc::channel();
    let engine = crate::engine::NativeEngine {
        config: spawn.config,
        engine: Arc::clone(&spawn.engine),
        profile: spawn.profile,
    };
    let module = crate::engine::Module(Arc::clone(&spawn.module), None, spawn.package.clone());
    let network = spawn.network;
    std::thread::Builder::new()
        .name("hd-worker".into())
        .stack_size(crate::engine::thread_stack(&spawn.config))
        // cost: one OS thread per started worker (the first send, or one after a worker ended)
        .spawn(move || {
            use hd_run::Instance as _;
            let mut host = Host::new(
                HostIo::process(),
                Vec::new(),
                String::new(),
                hd_run::Grants::default(),
                None,
                network,
            );
            host.workers.port = Some((rx, None));
            if let Ok(mut inst) = engine.instantiate_worker(&module, host)
                && inst.init() == hd_run::RunEnd::Exit(0)
            {
                hd_run::drive(&mut inst, usize::MAX);
            }
        })
        .ok()?;
    Some(tx)
}

/// Starts a thread of a program on `heap` (`module.rt.thread.spawn`): an OS
/// thread with an instance of `spawn`'s module on `heap`, which runs
/// `hd.thread(block, 0)`, or `hd.thread(block, 2)` once that stopped, so
/// the threads that wait for it wake. Whether its instance started; the
/// caller waits for that. Cost: one thread and one instance per thread.
pub(crate) fn start_thread(
    spawn: &Spawn,
    heap: hd_engine::SharedMemory,
    block: usize,
    ends_with_thread: Option<u8>,
) -> bool {
    let (tx, rx) = mpsc::channel();
    let child_spawn = spawn.clone();
    let (engine, module, package) = (
        Arc::clone(&spawn.engine),
        Arc::clone(&spawn.module),
        spawn.package.clone(),
    );
    #[cfg(feature = "compiler")]
    let test = spawn.test;
    let (profile, network) = (spawn.profile, spawn.network);
    let epochs = spawn.config.epochs;
    let started = std::thread::Builder::new()
        .name("hd-thread".into())
        .stack_size(crate::engine::thread_stack(&spawn.config))
        // cost: one OS thread per program thread_spawn call
        .spawn(move || {
            let mut host = Host::new(
                HostIo::process(),
                Vec::new(),
                String::new(),
                hd_run::Grants::default(),
                None,
                network,
            );
            host.workers.spawn = Some(child_spawn);
            host.workers.heap = Some(heap);
            host.workers.ends_with_thread = ends_with_thread;
            let run = crate::engine::new_store(&engine, host, epochs)
                .map_err(|e| format!("{e:?}"))
                .and_then(|mut store| {
                    let mut linker = hd_engine::Linker::new(&engine);
                    #[cfg(feature = "compiler")]
                    let is_test = if let Some(kind) = test {
                        crate::host::define_test(&mut linker, &module, kind)?;
                        true
                    } else {
                        false
                    };
                    #[cfg(not(feature = "compiler"))]
                    let is_test = false;
                    if !is_test {
                        // The package's provider imports link as the main
                        // instance's do, with no provider behind them.
                        let mut defined = hd_base::HashSet::default();
                        crate::host::package::define_absent(
                            &mut linker,
                            &module,
                            package.as_deref(),
                            &mut defined,
                        )?;
                        crate::host::define(&mut linker, &module, profile, &mut defined)?;
                    }
                    crate::engine::link_heap(&mut linker, &mut store, &module)?;
                    let instance = linker
                        .instantiate(&mut store, &module)
                        .map_err(|e| format!("{e:#}"))?;
                    store.data_mut().memory = instance.get_memory(&mut store, "hd.x");
                    // `hd.thread(block, stopped)`: the block is the
                    // target's address class, an `i64` on Wasm64.
                    let start = instance
                        .get_func(&mut store, "hd.thread")
                        .ok_or_else(|| "the module exports no `hd.thread`".to_owned())?;
                    let held = instance.get_global(&mut store, "hd.held_locks");
                    Ok((store, start, held))
                });
            let (mut store, start, held) = match run {
                Ok(run) => run,
                Err(error) => {
                    // This host starts threads, so a thread whose instance
                    // does not start is a host error: say so, rather than
                    // let `std.thread` run the closure here unannounced.
                    eprintln!("hd: a thread's instance did not start: {error}");
                    // ruled out: the parent stopped waiting only when it ended.
                    let _ = tx.send(false);
                    return;
                }
            };
            let _ = tx.send(true);
            // An address crosses back as the bits of its class: an `i32`
            // on Wasm32, an `i64` on Wasm64.
            let wide = start
                .ty(&store)
                .params()
                .next()
                .is_some_and(|t| matches!(t, hd_engine::ValType::I64));
            let block = if wide {
                hd_engine::Val::I64(u64::try_from(block).unwrap_or_default().cast_signed())
            } else {
                hd_engine::Val::I32(u32::try_from(block).unwrap_or_default().cast_signed())
            };
            let call = |store: &mut hd_engine::Store<_>, stopped: i32| {
                start.call(store, &[block, hd_engine::Val::I32(stopped)], &mut [])
            };
            if let Err(error) = call(&mut store, 0) {
                end_with_thread(&mut store, held, &error);
                // ruled out: a trap here leaves its waiters as they were.
                let _ = call(&mut store, 2);
            }
        });
    started.is_ok() && rx.recv() == Ok(true)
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

/// Starts a native-pointer thread of a program (`module.rt.thread.spawn`)
/// sharing the process's 64-bit virtual address space with **zero**
/// `SharedMemory` and no `hd:rt` `heap` import.
///
/// Each OS thread instantiates `spawn.module` via `hd_engine`'s
/// `Instance::make_native` (fresh compact per-thread `VmCtx` + fiber stack),
/// attaches `Host` in [`crate::host::GuestMemory::Native`] mode, and passes
/// the real 64-bit `block` pointer directly to `hd.thread(block, stopped)`.
///
/// Cost: one OS thread and one compact `VmCtx` per thread.
pub(crate) fn start_native_thread(
    spawn: &Spawn,
    threaded: Arc<AtomicBool>,
    rodata: Option<Arc<hd_engine::MappedRodata>>,
    block: usize,
    ends_with_thread: Option<u8>,
) -> bool {
    let (tx, rx) = mpsc::channel();
    let counted = spawn.engine.counts().then(Counted::new);
    let child_spawn = spawn.clone();
    let (engine, module, package) = (
        Arc::clone(&spawn.engine),
        Arc::clone(&spawn.module),
        spawn.package.clone(),
    );
    #[cfg(feature = "compiler")]
    let test = spawn.test;
    let (profile, network) = (spawn.profile, spawn.network);
    let epochs = spawn.config.epochs;
    let started = std::thread::Builder::new()
        .name("hd-thread".into())
        .stack_size(crate::engine::thread_stack(&spawn.config))
        // cost: one OS thread per program thread_spawn call
        .spawn(move || {
            let _counted = counted;
            let mut host = Host::new(
                HostIo::process(),
                Vec::new(),
                String::new(),
                hd_run::Grants::default(),
                None,
                network,
            );
            host.workers.spawn = Some(child_spawn);
            host.workers.rodata.clone_from(&rodata);
            host.workers.threaded = threaded;
            host.workers.ends_with_thread = ends_with_thread;
            let run = crate::engine::new_store(&engine, host, epochs)
                .map_err(|e| format!("{e:?}"))
                .and_then(|mut store| {
                    if let Some(rodata) = rodata {
                        store.set_shared_rodata(rodata);
                    }
                    #[cfg(feature = "compiler")]
                    let is_test = test.is_some();
                    #[cfg(not(feature = "compiler"))]
                    let is_test = false;
                    // No `SharedMemory`, no `link_heap`: `module` uses
                    // `Instance::make_native` with a fresh compact `VmCtx`.
                    let instance = if is_test || crate::WHOLE && package.is_some() {
                        let mut linker = hd_engine::Linker::new(&engine);
                        #[cfg(feature = "compiler")]
                        if let Some(kind) = test {
                            crate::host::define_test(&mut linker, &module, kind)?;
                        }
                        if !is_test {
                            let mut defined = hd_base::HashSet::default();
                            crate::host::package::define_absent(
                                &mut linker,
                                &module,
                                package.as_deref(),
                                &mut defined,
                            )?;
                            crate::host::define(&mut linker, &module, profile, &mut defined)?;
                        }
                        linker.instantiate(&mut store, &module)
                    } else {
                        hd_engine::Linker::instantiate_direct(&mut store, &module, |ctx, import| {
                            crate::host::resolve_plain(ctx, &import, profile, true)
                        })
                    };
                    let instance = instance.map_err(|e| format!("{e:#}"))?;
                    if instance.vmctx_ptr(&store).is_none() {
                        return Err(
                            "start_native_thread requires a native-pointer module with VmCtx"
                                .to_owned(),
                        );
                    }
                    store.data_mut().attach_native(instance);
                    let start = instance
                        .get_func(&mut store, "hd.thread")
                        .ok_or_else(|| "the module exports no `hd.thread`".to_owned())?;
                    let held = instance.get_global(&mut store, "hd.held_locks");
                    Ok((store, start, held))
                });
            let (mut store, start, held) = match run {
                Ok(run) => run,
                Err(error) => {
                    eprintln!("hd: a native thread's instance did not start: {error}");
                    let _ = tx.send(false);
                    return;
                }
            };
            let _ = tx.send(true);
            let block_val =
                hd_engine::Val::I64(u64::try_from(block).unwrap_or_default().cast_signed());
            let call = |store: &mut hd_engine::Store<_>, stopped: i32| {
                start.call(store, &[block_val, hd_engine::Val::I32(stopped)], &mut [])
            };
            if let Err(error) = call(&mut store, 0) {
                end_with_thread(&mut store, held, &error);
                let _ = call(&mut store, 2);
                // The state word is the fifth of the block
                // (`thread_start` in `selfhost/src/emit/rt/entry.hd`).
                let _ = hd_engine::os_notify((block + 4 * size_of::<u64>()) as *const AtomicU32);
            }
            if engine.counts() {
                crate::engine::count_fuel(&mut store);
            }
        });
    started.is_ok() && rx.recv() == Ok(true)
}

/// The notifies that cancelled watches sent.
#[cfg(feature = "testing")]
pub static WATCH_NOTIFIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A task's wait for a native-pointer thread to end (`module.rt.thread.running`):
/// calls [`hd_engine::os_wait_u32`] and [`hd_engine::os_notify`] directly on
/// `address as *const AtomicU32` with **zero** `SharedMemory`.
///
/// The abort hook wakes the waiter via `os_notify` and blocks until the waiter
/// exits `os_wait_u32`, guaranteeing the waiter never touches `address` after
/// abort returns.
///
/// # Safety
/// `address` must point to a live, 4-byte-aligned [`AtomicU32`] that remains
/// valid until either the suspension completes or its abort returns.
///
/// Cost: one OS waiter thread asleep in `os_wait_u32`; abort sends one
/// `os_notify` (plus at most one per ms if racing waiter entry).
#[allow(unsafe_code)]
pub unsafe fn watch_native(address: usize, seen: u32) -> std::io::Result<Suspension> {
    use std::sync::atomic::Ordering::SeqCst;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    if address == 0 || !address.is_multiple_of(align_of::<AtomicU32>()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "watch_native address is null or misaligned",
        ));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (inside, left) = channel::<()>();
    let (call, done) = crate::native::pending::<()>({
        let stop = Arc::clone(&stop);
        move || {
            stop.store(true, SeqCst);
            loop {
                #[cfg(feature = "testing")]
                WATCH_NOTIFIES.fetch_add(1, SeqCst);
                let _ = hd_engine::os_notify(address as *const AtomicU32);
                let wait = left.recv_timeout(std::time::Duration::from_millis(1));
                if !matches!(wait, Err(RecvTimeoutError::Timeout)) {
                    break;
                }
            }
        }
    });
    let waiter = std::thread::Builder::new().name("hd-watch".into());
    // cost: one OS thread per pending wait for a native thread's end
    waiter.spawn(move || {
        if !stop.load(SeqCst) {
            // SAFETY: caller's contract — `address` stays live until `inside`
            // drops after `os_wait_u32` returns.
            let _ = unsafe { hd_engine::os_wait_u32(address as *const AtomicU32, seen) };
        }
        done.complete(Ok(()));
        drop(inside);
    })?;
    Ok(Suspension::new(call, |(), _| Ok(Vec::new())))
}

/// A task's wait for a thread of the program to end
/// (`module.rt.thread.running`): a pending call that one waiter thread
/// completes once the word at `address` of `heap` no longer holds `seen`,
/// or a notify there wakes it. The call's abort wakes the waiter and
/// blocks until it has left the wait, so it never sleeps on a word whose
/// block, which the task owns until the abort returns, was freed. An
/// error when no thread starts. Cost: one OS thread per pending wait,
/// asleep in the wait; an abort sends one notify, and one more each
/// millisecond only while the waiter has yet to enter the wait.
pub fn watch(
    heap: hd_engine::SharedMemory,
    address: u64,
    seen: u32,
) -> std::io::Result<Suspension> {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let stop = Arc::new(AtomicBool::new(false));
    // The waiter holds `inside` until it has left the wait; dropping it
    // ends `left`.
    let (inside, left) = channel::<()>();
    let (call, done) = crate::native::pending::<()>({
        let (heap, stop) = (heap.clone(), Arc::clone(&stop));
        move || {
            stop.store(true, SeqCst);
            // A waiter that read `stop` before the store can enter the wait
            // after a notify, so the notify repeats until it has left.
            loop {
                #[cfg(feature = "testing")]
                WATCH_NOTIFIES.fetch_add(1, SeqCst);
                let _ = heap.atomic_notify(address, u32::MAX);
                let wait = left.recv_timeout(std::time::Duration::from_millis(1));
                if !matches!(wait, Err(RecvTimeoutError::Timeout)) {
                    break;
                }
            }
        }
    });
    let waiter = std::thread::Builder::new().name("hd-watch".into());
    // cost: one OS thread per pending wait for a thread's end
    waiter.spawn(move || {
        if !stop.load(SeqCst) {
            let _ = heap.atomic_wait32(address, seen, None);
        }
        done.complete(Ok(()));
        drop(inside);
    })?;
    Ok(Suspension::new(call, |(), _| Ok(Vec::new())))
}
