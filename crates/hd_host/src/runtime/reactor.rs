//! The host's pending operations (`crates/hd_host/DESIGN.md` §17.2): each
//! `.start` that cannot finish at once
//! gets a handle and completes later, when its time comes (`Clock.sleep`,
//! `Console.write` and `write_error`) or when another thread delivers its result into
//! the inbox: a chunk of standard input (`ConsoleInput.read_line` and
//! `read_all`), or the `Done` of an operation that another thread answers
//! ([`Answer`]) or, on Windows, a task of the
//! `hd-io` runtime (`io.rs`). So the program never blocks inside a host call. The driver and `hd:rt` `block` wait here for the next
//! completion: a timer's deadline or a delivery, whichever comes first.
//! Standard input has a reader thread, but a wait that only input can end
//! reads it itself ([`Reactor::read_here`]): a program that reads, works
//! and prints starts no thread, as with libuv's loop, where a wait for one
//! descriptor is one system call.

use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[cfg(windows)]
use std::future::Future;
use std::io::BufRead;
#[cfg(windows)]
use std::pin::Pin;
#[cfg(not(unix))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::mpsc::Receiver;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
#[cfg(windows)]
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

#[cfg(windows)]
use tokio::task::AbortHandle;

/// Nanoseconds on the system's clock that only goes on, which `OsClock` of
/// `lib/std/time.hd` reads too: a program may compare the two.
#[cfg(unix)]
#[must_use]
#[allow(unsafe_code)]
pub fn now_ns() -> i128 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the pointer is valid, and every system has this clock. This is the C library's
    // call, so that no second reader of the kernel's vDSO is in a static executable.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
    i128::from(now.tv_sec) * 1_000_000_000 + i128::from(now.tv_nsec)
}

/// Nanoseconds since the host first started, the clock of
/// `performance.now()`.
#[cfg(not(unix))]
#[must_use]
pub fn now_ns() -> i128 {
    static START: OnceLock<Instant> = OnceLock::new();
    i128::try_from(START.get_or_init(Instant::now).elapsed().as_nanos()).unwrap_or(i128::MAX)
}

/// One read of standard input: a line without its ending, all the rest,
/// or the next bytes as read; `Ok(None)` at the end of input (and every
/// time after), `Err(code)` when it cannot be read.
pub type Line = Result<Option<Vec<u8>>, i32>;

/// What a read of standard input takes from the buffered input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// `read_line`: up to and without the next line ending.
    Line,
    /// `read_all`: all the rest, once the input ends, with `\r\n` as `\n`.
    All,
    /// `StdinHandle.read`: the bytes buffered, at most this many, exactly
    /// as read (`std-console.stdin.exact`).
    Bytes(usize),
}

/// What an offloaded operation delivers, for its `.finish` to encode.
/// Each capability whose calls do not end at once has its variant.
pub enum Done {
    /// A `WireServer` reply owns an undelivered listener or admitted lease.
    #[cfg(windows)]
    Server(crate::server::provider::Reply),
    /// Executable lookup's encoded optional path or error.
    #[cfg(windows)]
    ProcessLookup(crate::codec::Enc),
    /// A spawn's resolved request, before it owns any child.
    #[cfg(windows)]
    ProcessPrepared(crate::process::spawned::Prepared),
    /// `Process.run!`: how the child's run ended.
    #[cfg(windows)]
    Process(crate::process::native::Ran),
    /// A `Net` operation's result.
    #[cfg(windows)]
    Net(crate::net::Done),
    /// `Http.send!`: the response or the failure.
    #[cfg(windows)]
    Http(crate::http::client::Sent),
    /// An `Fs` call on a special file: its encoded result.
    Fs(crate::codec::Enc),
    /// `FsRead.open` or `FsWrite.create` of a special file: the file, or
    /// the encoded error, and what it was opened for.
    Opened(
        Result<std::fs::File, crate::codec::Enc>,
        crate::fs::file::Access,
        String,
    ),
    /// `File.read` of a special file: the bytes read.
    Read(std::io::Result<Vec<u8>>),
    /// A call that another instance served: its encoded result.
    #[cfg(unix)]
    Served(crate::served::Reply),
    /// `Workers.send!`: the encoded reply or `CrossError`.
    Workers(crate::codec::Enc),
    /// `hd:rt` `step`: how the step instance ended.
    Step(crate::steps::Stepped),
    /// The reactor tests' offloaded operation.
    #[cfg(feature = "testing")]
    Test(u32),
}

/// The standard stream a `Console` line goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    /// `write`'s standard output.
    Out,
    /// `write_error`'s standard error (`module.console.write-error-sync.raw`).
    Err,
}

/// What an operation does when it completes.
pub enum Work {
    /// `Clock.sleep`.
    Timer,
    /// `ConsoleInput.read_line` or `read_all`: the line, or all the rest
    /// of the input, once it is delivered.
    Read(Option<Line>),
    /// `disposed-file` `open!`: allocates its handle at `.finish`.
    FixtureOpen,
    /// `disposed-file` `read!` of the file handle: decided at `.finish`.
    FixtureRead { file: i32 },
    /// `pending-gate` `wait!`: never completes, dropped at cancel.
    Gate,
    /// A process signal subscription; dropping the operation releases it.
    Signal {
        _subscription: hd_run::signals::Subscription,
    },
    /// An operation that something else than this thread does: its result,
    /// once that delivers it.
    Offloaded(Option<Done>),
    /// A native provider's pending call, of the root method at `method`
    /// (interface and method index in the contract), until its `.finish`
    /// takes the value; dropping it undelivered aborts it.
    Native {
        call: crate::native::Suspension,
        method: (usize, usize),
    },
    /// A call a durable resume settled (`settle`): it completes at once,
    /// and the engine answers its `.finish`.
    Settled,
}

pub struct Op {
    /// When a timed operation completes; `None` for one that completes on
    /// a delivery.
    at: Option<i128>,
    pub work: Work,
    completed: bool,
    /// A durable resume replayed this operation's wake already
    /// (`prewake`): its completion wakes no one, and its `.finish` waits
    /// for it (`complete`).
    woken: bool,
    /// What does an offloaded operation, until it delivers: aborted when
    /// the operation ends first.
    task: Option<Task>,
    /// The resource whose handle this operation is on, so closing it can
    /// end its pending operations (`dispose_owned`).
    owner: Option<Owner>,
}

/// A resource that owns pending operations: the capability's name and the
/// resource's handle.
pub type Owner = (&'static str, i64);

/// What does an offloaded operation.
enum Task {
    /// Whoever has the [`Answer`], which learns from this that one is wanted.
    Answer { _wanted: Arc<()> },
    #[cfg(windows)]
    Io {
        abort: AbortHandle,
        /// Disconnected once the task's work is dropped, when it ends or is
        /// aborted.
        ended: Receiver<()>,
    },
    /// The call `h` of an instance that another serves.
    #[cfg(unix)]
    Served {
        by: Arc<crate::served::Shared>,
        h: i32,
    },
}

impl Task {
    fn abort(&self) {
        match self {
            Task::Answer { .. } => {}
            #[cfg(windows)]
            Task::Io { abort, .. } => abort.abort(),
            #[cfg(unix)]
            Task::Served { .. } => {}
        }
    }

    /// Waits until the aborted task's work is dropped, so whatever its drop
    /// does (killing a child, for one) has happened when an abort returns.
    /// The `hd-io` thread never waits on a program thread, so this cannot
    /// deadlock.
    fn ended(&self) {
        match self {
            // A call that blocks cannot be ended, and its answer comes too late.
            Task::Answer { .. } => {}
            #[cfg(windows)]
            Task::Io { ended, .. } => {
                let _ = ended.recv();
            }
            #[cfg(unix)]
            Task::Served { by, h } => by.abort(*h),
        }
    }
}

/// A task's work, then the sender that `Task::ended` waits on: fields drop
/// in order, so the sender goes only after the work.
#[cfg(windows)]
struct Tracked<F> {
    work: Pin<Box<F>>,
    _ended: Sender<()>,
}

#[cfg(windows)]
impl<F: Future> Future for Tracked<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        self.work.as_mut().poll(cx)
    }
}

/// What gives an operation its result, once, from any thread. An operation whose
/// answer is dropped ends without one.
pub struct Answer<T> {
    wanted: Weak<()>,
    to: Option<Box<dyn FnOnce(Option<T>) + Send>>,
}

impl<T> Answer<T> {
    /// What gives `to` the answer, which is wanted while `wanted` is there.
    pub fn new(wanted: &Arc<()>, to: impl FnOnce(Option<T>) + Send + 'static) -> Answer<T> {
        Answer {
            wanted: Arc::downgrade(wanted),
            to: Some(Box::new(to)),
        }
    }

    /// Whether the operation still waits for it.
    #[must_use]
    pub fn is_wanted(&self) -> bool {
        self.wanted.strong_count() != 0
    }

    pub fn give(mut self, answer: T) {
        if let Some(to) = self.to.take() {
            to(Some(answer));
        }
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        if let Some(to) = self.to.take() {
            to(None);
        }
    }
}

/// What other threads delivered and the reactor has not taken yet.
#[derive(Default)]
pub struct Deliveries {
    /// Chunks of standard input, in order: empty at the end of input,
    /// `Err(())` when a read failed.
    chunks: VecDeque<Result<Vec<u8>, i32>>,
    /// Offloaded operations' results, by handle.
    pub done: Vec<(i32, Done)>,
    /// The native pending calls whose completion arrived, by handle.
    woken: Vec<i32>,
    /// The open file that the program's own wait watches ([`Reactor::idle`]),
    /// until something is written to it.
    #[cfg(unix)]
    watched: Option<i32>,
}

impl Deliveries {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty() && self.done.is_empty() && self.woken.is_empty()
    }
}

impl Deliveries {
    /// Ends the program's own wait, if it is in one: the 8 bytes that Linux's
    /// `eventfd` takes, or so many in a pipe. At most one write a wait.
    #[allow(unsafe_code)]
    fn end_idle(&mut self) {
        #[cfg(unix)]
        if let Some(file) = self.watched.take() {
            // SAFETY: the program keeps the file open until it has called
            // `hd:rt` `idle` again, which needs the lock that this holds.
            let file = unsafe { rustix::fd::BorrowedFd::borrow_raw(file) };
            // A full pipe wakes as well, so a failed write loses nothing.
            let _ = rustix::io::write(file, &1_u64.to_ne_bytes());
        }
    }
}

/// The deliveries and the condvar that announces them.
#[derive(Default)]
pub struct Inbox {
    pub queue: Mutex<Deliveries>,
    ready: Condvar,
    /// Set, under `queue`, while a wait sleeps on `ready`.
    parked: AtomicBool,
}

impl Inbox {
    /// The result of the operation `h`, from the thread that did its work.
    #[cfg(unix)]
    pub(crate) fn deliver(&self, h: i32, done: Done) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.done.push((h, done));
        self.announce(&mut queue);
    }

    /// Wakes whoever waits for a delivery, which `queue` has now.
    fn announce(&self, queue: &mut Deliveries) {
        self.ready.notify_all();
        queue.end_idle();
    }
}

/// Wakes a reactor's wait from another thread, for a session's stop
/// request: the waiter then reads the request's flag, which `wait_until`
/// checks under the same lock, so the wake is never lost.
#[derive(Clone)]
pub struct Waker(Arc<Inbox>);

impl Waker {
    pub fn wake(&self) {
        let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);
        self.0.announce(&mut queue);
    }

    /// Whether the reactor's thread sleeps in `wait_until` now, so a wake
    /// reaches it there: no Wasm runs and no host call is made.
    #[must_use]
    pub fn parked(&self) -> bool {
        self.0.parked.load(Ordering::SeqCst)
    }
}

/// Where a native pending call's completion lands: the inbox of the
/// reactor that registered the call, and its handle there. Another
/// instance's reactor has another inbox, so a handle number it reuses is
/// never woken by this call.
pub(crate) struct Wake {
    inbox: Arc<Inbox>,
    handle: i32,
}

impl Wake {
    /// Queues the call's handle and wakes the reactor's wait.
    pub(crate) fn wake(&self) {
        let mut queue = self
            .inbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        queue.woken.push(self.handle);
        self.inbox.announce(&mut queue);
    }
}

/// Input that arrived and no read has taken yet.
///
/// cost: each byte is copied and looked at for a line's end once, however
/// short the lines of a chunk are and however many chunks a line has.
#[derive(Default)]
struct Buffered {
    bytes: Vec<u8>,
    /// How many of `bytes` reads have taken.
    taken: usize,
    /// Where the search for the next line's end goes on: none is before it.
    searched: usize,
}

impl Buffered {
    fn rest(&self) -> &[u8] {
        &self.bytes[self.taken..]
    }

    fn add(&mut self, chunk: Vec<u8>) {
        if self.taken == self.bytes.len() {
            *self = Buffered {
                bytes: chunk,
                ..Buffered::default()
            };
            return;
        }
        // At most one part of a line, or what a read of bytes left, moves.
        self.bytes.drain(..self.taken);
        self.searched = self.searched.saturating_sub(self.taken);
        self.taken = 0;
        self.bytes.extend(chunk);
    }

    /// The next bytes, at most `most`: the buffer itself if that is all of it.
    fn take(&mut self, most: usize) -> Vec<u8> {
        if most < self.rest().len() {
            let some = self.rest()[..most].to_vec();
            self.taken += most;
            self.searched = self.searched.max(self.taken);
            return some;
        }
        let mut all = std::mem::take(self);
        all.bytes.drain(..all.taken);
        all.bytes
    }

    /// The next line without its ending, if its end has arrived.
    fn line(&mut self) -> Option<Vec<u8>> {
        let Some(length) = (self.bytes[self.searched..].iter()).position(|&b| b == b'\n') else {
            self.searched = self.bytes.len();
            return None;
        };
        let end = self.searched + length;
        let line = &self.bytes[self.taken..end];
        let line = line.strip_suffix(b"\r").unwrap_or(line).to_vec();
        self.taken = end + 1;
        self.searched = self.taken;
        Some(line)
    }
}

pub struct Reactor {
    ops: BTreeMap<i32, Op>,
    next_handle: i32,
    /// The handle the next operation takes instead: a durable resume's
    /// resend adopts the handle the program holds (`adopt`).
    adopted: Option<i32>,
    /// The operations not completed yet.
    open: usize,
    /// The timed operations not completed yet, by deadline.
    timers: BTreeSet<(i128, i32)>,
    /// The operations whose delivery was taken, with when, to complete at
    /// the next `due`: so `due` looks at these and the timers only, not at
    /// every pending operation.
    ready: Vec<(i128, i32)>,
    pub inbox: Arc<Inbox>,
    /// Standard input, until a reader thread takes it.
    input: Option<Box<dyn BufRead + Send>>,
    /// Asks the reader thread for one more chunk.
    requests: Option<Sender<()>>,
    /// The reads waiting for input, oldest first, with what each takes.
    reads: VecDeque<(i32, Want)>,
    /// What the reader thread delivered and no read has taken yet, so an
    /// aborted read loses no input.
    buffered: Buffered,
    /// Whether the input has ended (or is closed): no more chunks come.
    at_end: bool,
    /// Whether a chunk was asked of the reader thread and not delivered.
    asked: bool,
}

impl Reactor {
    #[must_use]
    pub fn new(input: Option<Box<dyn BufRead + Send>>) -> Reactor {
        Reactor {
            ops: BTreeMap::new(),
            next_handle: 1,
            adopted: None,
            open: 0,
            timers: BTreeSet::new(),
            ready: Vec::new(),
            inbox: Arc::default(),
            at_end: input.is_none(),
            input,
            requests: None,
            reads: VecDeque::new(),
            buffered: Buffered::default(),
            asked: false,
        }
    }

    /// The handle the next operation takes.
    fn next(&self) -> i32 {
        self.adopted.unwrap_or(self.next_handle)
    }

    fn start(&mut self, at: Option<i128>, work: Work) -> i32 {
        let h = self.adopted.take().unwrap_or_else(|| {
            let h = self.next_handle;
            self.next_handle = self.next_handle.wrapping_add(1);
            h
        });
        if let Some(at) = at {
            self.timers.insert((at, h));
        }
        self.open += 1;
        self.ops.insert(
            h,
            Op {
                at,
                work,
                completed: false,
                woken: false,
                task: None,
                owner: None,
            },
        );
        h
    }

    /// A sleep of `nanos` nanoseconds.
    pub fn sleep(&mut self, nanos: i64) -> i32 {
        self.start(Some(now_ns() + i128::from(nanos)), Work::Timer)
    }

    /// A durable resume's handles: the program holds every handle below
    /// `end` already, so a new operation takes one at or above it.
    pub fn reserve(&mut self, end: u32) {
        self.next_handle = self.next_handle.max(i32::try_from(end).unwrap_or(i32::MAX));
    }

    /// The next operation takes the handle `h`, which the program holds
    /// from before a resume; `None` takes the next new one again.
    pub fn adopt(&mut self, h: Option<i32>) {
        self.adopted = h;
    }

    /// Whether the operation `h` is pending: started and not finished.
    #[must_use]
    pub fn has(&self, h: i32) -> bool {
        self.ops.contains_key(&h)
    }

    /// The operation `h`, which a resume resent, was woken in the replay
    /// already: its completion wakes no one again.
    pub fn prewake(&mut self, h: i32) {
        if let Some(op) = self.ops.get_mut(&h) {
            op.woken = true;
        }
    }

    /// A call a durable resume settled, on the handle `h` the program
    /// holds: complete, for the engine's answer at its `.finish`. Its
    /// wake comes at the next `due`, unless the replay `woken` it.
    pub fn settle(&mut self, h: i32, woken: bool) {
        let op = Op {
            at: None,
            work: Work::Settled,
            completed: woken,
            woken,
            task: None,
            owner: None,
        };
        if !woken {
            self.open += 1;
            self.ready.push((now_ns(), h));
        }
        self.ops.insert(h, op);
    }

    /// Before the `.finish` of `h`: when it is prewoken, waits until it
    /// completes, and completes it alone, so every other completion stays
    /// for the next `due`. Any other operation returns at once.
    /// cost: per delivery until `h`'s, one map probe and one scan of the
    /// ready list.
    pub fn await_woken(&mut self, h: i32) {
        loop {
            self.take_delivered();
            if self.unasked() {
                self.request();
            }
            let Some(op) = self.ops.get_mut(&h) else {
                return;
            };
            if op.completed || !op.woken {
                return;
            }
            let now = now_ns();
            let timed_out = op.at.is_some_and(|at| at <= now);
            let ready = self.ready.iter().position(|&(_, r)| r == h);
            if timed_out || ready.is_some() {
                op.completed = true;
                if let Some(at) = op.at {
                    self.timers.remove(&(at, h));
                }
                self.open -= 1;
                if let Some(i) = ready {
                    self.ready.swap_remove(i);
                }
                return;
            }
            let limit = op
                .at
                .map(|at| Duration::from_nanos(u64::try_from(at - now).unwrap_or(u64::MAX)));
            let queue = self
                .inbox
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !queue.chunks.is_empty() || !queue.done.is_empty() || !queue.woken.is_empty() {
                continue;
            }
            let queue = match limit {
                Some(limit) => {
                    self.inbox
                        .ready
                        .wait_timeout(queue, limit)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .inbox
                    .ready
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner),
            };
            drop(queue);
        }
    }

    /// A `disposed-file` `open!` or `read!`: each completes at once, and
    /// its `.finish` decides the result from the provider state.
    pub fn fixture_open(&mut self) -> i32 {
        self.start(Some(now_ns()), Work::FixtureOpen)
    }

    /// A `disposed-file` `read!` of the file handle.
    pub fn fixture_read(&mut self, file: i32) -> i32 {
        self.start(Some(now_ns()), Work::FixtureRead { file })
    }

    /// A `pending-gate` `wait!`: pending until its cancel drops it, so it
    /// has no deadline and no delivery.
    pub fn gate(&mut self) -> i32 {
        self.start(None, Work::Gate)
    }

    /// A one-shot process notification uses the same inbox and wake path as
    /// native completions. Its lease is owned by the pending operation.
    pub fn signal(&mut self, kind: hd_run::signals::Kind) -> Result<i32, String> {
        let wake = Wake {
            inbox: Arc::clone(&self.inbox),
            handle: self.next(),
        };
        let subscription = hd_run::signals::wait(kind, move || wake.wake())?;
        Ok(self.start(
            None,
            Work::Signal {
                _subscription: subscription,
            },
        ))
    }

    /// An operation on `owner`, if it has one, that ends with what `done` makes of
    /// the answer, or of none if that is dropped.
    pub fn answered<T: 'static>(
        &mut self,
        owner: Option<Owner>,
        done: impl FnOnce(Option<T>) -> Done + Send + 'static,
    ) -> (i32, Answer<T>) {
        let h = self.start(None, Work::Offloaded(None));
        let wanted = Arc::new(());
        let inbox = Arc::clone(&self.inbox);
        let answer = Answer::new(&wanted, move |answer| {
            let done = done(answer);
            let mut queue = inbox.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.done.push((h, done));
            inbox.announce(&mut queue);
        });
        if let Some(op) = self.ops.get_mut(&h) {
            op.owner = owner;
            op.task = Some(Task::Answer { _wanted: wanted });
        }
        (h, answer)
    }

    /// An operation whose `work` blocks, on a thread of its own (`pool.rs`), and ends
    /// with `lost` if that panics. Ending the operation first leaves the thread to
    /// the end of its call, whose result is dropped.
    pub fn block(
        &mut self,
        owner: Option<Owner>,
        work: impl FnOnce() -> Done + Send + 'static,
        lost: impl FnOnce() -> Done + Send + 'static,
    ) -> Result<i32, String> {
        let (h, answer) = self.answered(owner, move |done: Option<Done>| done.unwrap_or_else(lost));
        if let Err(why) = super::pool::run(move || answer.give(work())) {
            self.remove(h);
            return Err(why);
        }
        Ok(h)
    }

    /// An operation whose work is `work`, run as a task on the `hd-io`
    /// runtime, which starts on the first call. The task delivers its
    /// `Done` into the inbox, to complete at the next `due`; ending the
    /// operation first (`remove`, `drop_all`) aborts the task, and a
    /// result it delivered too late is dropped. An abort returns once the
    /// task's work is dropped.
    #[cfg(windows)]
    pub fn offload<F>(&mut self, work: F) -> Result<i32, String>
    where
        F: Future<Output = Done> + Send + 'static,
    {
        self.offload_for(None, work)
    }

    /// `offload` for an operation on the resource `owner`.
    #[cfg(windows)]
    pub fn offload_for<F>(&mut self, owner: Option<Owner>, work: F) -> Result<i32, String>
    where
        F: Future<Output = Done> + Send + 'static,
    {
        let runtime = crate::runtime::io::handle()?;
        let h = self.start(None, Work::Offloaded(None));
        if let Some(op) = self.ops.get_mut(&h) {
            op.owner = owner;
        }
        let inbox = Arc::clone(&self.inbox);
        let (sender, ended) = channel();
        let task = runtime.spawn(Tracked {
            work: Box::pin(async move {
                let done = work.await;
                let mut queue = inbox.queue.lock().unwrap_or_else(PoisonError::into_inner);
                queue.done.push((h, done));
                inbox.announce(&mut queue);
            }),
            _ended: sender,
        });
        if let Some(op) = self.ops.get_mut(&h) {
            op.task = Some(Task::Io {
                abort: task.abort_handle(),
                ended,
            });
        }
        Ok(h)
    }

    /// An operation that the instance behind `by` serves, whose result it
    /// puts in [`Self::inbox`].
    #[cfg(unix)]
    pub(crate) fn served(&mut self, by: Arc<crate::served::Shared>) -> i32 {
        let h = self.start(None, Work::Offloaded(None));
        if let Some(op) = self.ops.get_mut(&h) {
            op.task = Some(Task::Served { by, h });
        }
        h
    }

    #[cfg(unix)]
    pub(crate) fn inbox(&self) -> Arc<Inbox> {
        Arc::clone(&self.inbox)
    }

    /// A native provider's pending call of the root method `method`,
    /// registered with this reactor's wake: one map insert, and its
    /// completion queues its handle alone. `None` when its provider
    /// aborted it before returning it, so it can never complete.
    pub fn native(
        &mut self,
        mut call: crate::native::Suspension,
        method: (usize, usize),
    ) -> Option<i32> {
        use crate::native::Bound;
        let wake = Wake {
            inbox: Arc::clone(&self.inbox),
            handle: self.next(),
        };
        let bound = call.bind(wake);
        if bound == Bound::Ended {
            return None;
        }
        let h = self.start(None, Work::Native { call, method });
        if bound == Bound::Done {
            // Queued as its completion would have queued it: whether the
            // provider's thread or this one was first changes neither the
            // path nor what it allocates, which `HD_WORK` counts.
            Wake {
                inbox: Arc::clone(&self.inbox),
                handle: h,
            }
            .wake();
        }
        Some(h)
    }

    /// The `.finish` of the native call `h` of `method`: its encoded
    /// value, once it completed, with any handle it holds issued in
    /// `handles`. `None` for any other handle, which the caller reports as
    /// a broken contract.
    pub fn finish_native(
        &mut self,
        h: i32,
        method: (usize, usize),
        handles: &mut crate::native::Handles,
    ) -> Option<Result<Vec<u8>, crate::native::Failure>> {
        let op = self.ops.get(&h)?;
        if !op.completed || !matches!(op.work, Work::Native { method: m, .. } if m == method) {
            return None;
        }
        let Work::Native { mut call, .. } = self.ops.remove(&h)?.work else {
            unreachable!("ruled out: matched as `Native` above")
        };
        call.finish(handles)
    }

    /// A read of the next line of standard input.
    pub fn read_line(&mut self) -> i32 {
        self.read(Want::Line)
    }

    /// A read of all the rest of standard input without newline translation.
    pub fn read_all(&mut self) -> i32 {
        self.read(Want::All)
    }

    /// A read of the next bytes of standard input, at most `max`, as soon
    /// as any are buffered. cost: O(the bytes taken) per read.
    pub fn read_bytes(&mut self, max: usize) -> i32 {
        self.read(Want::Bytes(max))
    }

    fn read(&mut self, want: Want) -> i32 {
        let h = self.start(None, Work::Read(None));
        self.reads.push_back((h, want));
        self.serve();
        h
    }

    /// Whether a read waits for input that nobody was asked for yet: the
    /// next wait reads it or asks the reader thread, and `due` asks that
    /// thread if another operation may keep the program from waiting.
    fn unasked(&self) -> bool {
        !self.reads.is_empty() && !self.asked && !self.at_end
    }

    /// Completes the oldest waiting reads that the buffered input answers.
    fn serve(&mut self) {
        while let Some(&(h, want)) = self.reads.front() {
            let line = if want == Want::All {
                if !self.at_end {
                    break;
                }
                Some(self.buffered.take(usize::MAX))
            } else if let Want::Bytes(max) = want {
                // Bytes as soon as any are buffered; empty only at the end.
                if self.buffered.rest().is_empty() && !self.at_end && max > 0 {
                    break;
                }
                Some(self.buffered.take(max))
            } else if let Some(line) = self.buffered.line() {
                Some(line)
            } else if self.at_end {
                // A last line with no ending, or the end of input.
                let rest = self.buffered.take(usize::MAX);
                (!rest.is_empty()).then_some(rest)
            } else {
                break;
            };
            self.reads.pop_front();
            self.deliver(h, Ok(line.or_else(|| (want == Want::All).then(Vec::new))));
        }
    }

    /// Reads the next chunk of input on this thread, if nothing but input can
    /// end the wait: each operation not completed is a read that waits, and no
    /// reader thread has the input. A thread of the program that the program
    /// waits for is an operation too (`Rt::ThreadWatch`). Whether it read.
    fn read_here(&mut self) -> bool {
        if self.open != self.reads.len() {
            return false;
        }
        let Some(input) = &mut self.input else {
            return false;
        };
        let chunk = read_chunk(&mut **input);
        self.take_chunk(chunk);
        self.serve();
        true
    }

    fn take_chunk(&mut self, chunk: Result<Vec<u8>, i32>) {
        match chunk {
            Ok(bytes) if bytes.is_empty() => self.at_end = true,
            Ok(bytes) => self.buffered.add(bytes),
            // A failed read fails the oldest waiting read only.
            Err(code) => {
                if let Some((h, _)) = self.reads.pop_front() {
                    self.deliver(h, Err(code));
                }
            }
        }
    }

    /// Asks the reader thread for one more chunk; it starts on the first
    /// request.
    fn request(&mut self) {
        if self.requests.is_none() {
            let Some(input) = self.input.take() else {
                self.at_end = true;
                return;
            };
            let (tx, rx) = channel::<()>();
            let inbox = Arc::clone(&self.inbox);
            // Detached: a read blocked on standard input must not hold the
            // program's end.
            std::thread::spawn(move || {
                let mut input = input;
                while rx.recv().is_ok() {
                    let chunk = read_chunk(&mut *input);
                    let mut queue = inbox.queue.lock().unwrap_or_else(PoisonError::into_inner);
                    queue.chunks.push_back(chunk);
                    inbox.announce(&mut queue);
                }
            });
            self.requests = Some(tx);
        }
        if let Some(tx) = &self.requests {
            // The thread only stops when this sender is dropped.
            let _ = tx.send(());
            self.asked = true;
        }
    }

    fn deliver(&mut self, h: i32, line: Line) {
        if let Some(op) = self.ops.get_mut(&h) {
            op.work = Work::Read(Some(line));
            self.ready.push((now_ns(), h));
        }
    }

    /// Takes the deliveries: each line for the oldest waiting read, and
    /// each result for its operation. A result whose operation has ended,
    /// aborted while its task ran, is dropped.
    fn take_delivered(&mut self) {
        let (chunks, done, woken) = {
            let mut queue = self
                .inbox
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let chunks: Vec<_> = queue.chunks.drain(..).collect();
            (
                chunks,
                std::mem::take(&mut queue.done),
                std::mem::take(&mut queue.woken),
            )
        };
        for chunk in chunks {
            self.asked = false;
            self.take_chunk(chunk);
        }
        self.serve();
        for (h, done) in done {
            if let Some(op) = self.ops.get_mut(&h)
                && matches!(op.work, Work::Offloaded(None))
            {
                op.task = None;
                op.work = Work::Offloaded(Some(done));
                self.ready.push((now_ns(), h));
            }
        }
        // A completion queues its handle only while its call is pending,
        // under the call's own lock, so each probe here finds the call:
        // one map probe per completion, never a scan of pending calls.
        for h in woken {
            if let Some(op) = self.ops.get(&h)
                && !op.completed
                && matches!(op.work, Work::Native { .. } | Work::Signal { .. })
            {
                self.ready.push((now_ns(), h));
            }
        }
    }

    /// Whether `h` has completed. One `due` call completes every ready
    /// operation, so a test waiting for several handles checks this first.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn is_completed(&self, h: i32) -> bool {
        self.ops.get(&h).is_some_and(|op| op.completed)
    }

    /// Completes every due operation, oldest first, and returns its handle.
    pub fn due(&mut self) -> Vec<i32> {
        if self.unasked() && self.open != self.reads.len() {
            self.request();
        }
        self.take_delivered();
        let now = now_ns();
        let mut due = std::mem::take(&mut self.ready);
        while let Some(&(at, h)) = self.timers.first()
            && at <= now
        {
            self.timers.pop_first();
            due.push((at, h));
        }
        due.sort_stable();
        for (_, h) in &due {
            if let Some(op) = self.ops.get_mut(h)
                && !op.completed
            {
                op.completed = true;
                self.open -= 1;
            }
        }
        // A replayed wake already woke the program for a prewoken one.
        due.into_iter()
            .map(|(_, h)| h)
            .filter(|h| !self.ops.get(h).is_some_and(|op| op.woken))
            .collect()
    }

    /// Whether an operation has not completed: something can still wake
    /// the program.
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.open > 0
    }

    /// Waits for the next timer deadline or delivery; `false` when nothing
    /// is pending, a deadlock.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn wait(&mut self) -> bool {
        self.wait_until(None, None)
    }

    /// The handle that wakes `wait_until` from another thread.
    #[must_use]
    pub fn waker(&self) -> Waker {
        Waker(Arc::clone(&self.inbox))
    }

    /// Sleeps until `limit`, or at once when `interrupt` is set, before or
    /// during the sleep, by a thread that then uses `waker`: the wait for
    /// a deadline of the host's own while no operation is pending. A
    /// spurious wakeup only makes the caller look again.
    pub fn park_until(&self, limit: Option<Instant>, interrupt: Option<&AtomicBool>) {
        let queue = self
            .inbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return;
        }
        self.inbox.parked.store(true, Ordering::SeqCst);
        let queue = match limit {
            Some(limit) => {
                let timeout = limit.saturating_duration_since(Instant::now());
                self.inbox
                    .ready
                    .wait_timeout(queue, timeout)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => self
                .inbox
                .ready
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner),
        };
        self.inbox.parked.store(false, Ordering::SeqCst);
        drop(queue);
    }

    /// Like `wait`, but wakes no later than the program's wall deadline,
    /// and at once when `interrupt` is set, before or during the wait, by
    /// a thread that then uses `waker`.
    pub fn wait_until(&mut self, limit: Option<Instant>, interrupt: Option<&AtomicBool>) -> bool {
        if !self.waiting() {
            return false;
        }
        if !self.ready.is_empty() {
            return true;
        }
        if self.unasked() {
            if limit.is_none() && interrupt.is_none() && self.read_here() {
                return true;
            }
            self.request();
        }
        let deadline = self.timers.first().map(|&(at, _)| at);
        let queue = self
            .inbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !queue.is_empty() || interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return true;
        }
        // The guard is dropped as soon as the wait ends; a spurious wakeup
        // only makes the caller look again.
        let timeout = deadline.map(|d| {
            let ns = u64::try_from((d - now_ns()).max(0)).unwrap_or(u64::MAX);
            Duration::from_nanos(ns)
        });
        let timeout = match (timeout, limit) {
            (Some(timeout), Some(limit)) => {
                Some(timeout.min(limit.saturating_duration_since(Instant::now())))
            }
            (None, Some(limit)) => Some(limit.saturating_duration_since(Instant::now())),
            (timeout, None) => timeout,
        };
        // Set under the lock: a waker that reads it as set takes the lock
        // only once this thread sleeps, so its wake is never lost.
        self.inbox.parked.store(true, Ordering::SeqCst);
        let queue = match timeout {
            Some(timeout) => {
                let (queue, _) = self
                    .inbox
                    .ready
                    .wait_timeout(queue, timeout)
                    .unwrap_or_else(PoisonError::into_inner);
                queue
            }
            None => self
                .inbox
                .ready
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner),
        };
        self.inbox.parked.store(false, Ordering::SeqCst);
        drop(queue);
        true
    }

    /// What the host has for a program that is about to wait for the system
    /// itself (`lib/std/rt/reactor.hd`): 0 if something is there now, else the
    /// nanoseconds until its next deadline, or -1 for none. A delivery or a stop
    /// request from then on writes to the open file `watch`, once, or to none if
    /// that is negative, as the program has it before it closes the file.
    ///
    /// Something is there only if the program hears of it: the late result of
    /// an aborted operation is dropped here, as `due` does, or a wait for
    /// nothing else would be taken for a deadlock.
    ///
    /// cost: a lock for each batch of deliveries and one more, and one clock
    /// reading if there is a deadline.
    #[cfg(unix)]
    pub fn idle(
        &mut self,
        watch: i32,
        limit: Option<Instant>,
        interrupt: Option<&AtomicBool>,
    ) -> i64 {
        // The program waits for more than the input here, or it had called `hd:rt/block`.
        if watch >= 0 && self.unasked() {
            self.request();
        }
        let inbox = Arc::clone(&self.inbox);
        let mut queue = loop {
            let mut queue = inbox.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.watched = None;
            if queue.is_empty() {
                break queue;
            }
            drop(queue);
            self.take_delivered();
        };
        let ops = &self.ops;
        self.ready.retain(|(_, h)| ops.contains_key(h));
        if !self.ready.is_empty() || interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return 0;
        }
        let timer = self.timers.first().map(|&(at, _)| (at - now_ns()).max(0));
        let limit = limit.map(|limit| {
            i128::try_from(limit.saturating_duration_since(Instant::now()).as_nanos())
                .unwrap_or(i128::MAX)
        });
        let left = match (timer, limit) {
            (Some(timer), Some(limit)) => timer.min(limit),
            (Some(left), None) | (None, Some(left)) => left,
            (None, None) => -1,
        };
        if left != 0 && watch >= 0 {
            queue.watched = Some(watch);
            inbox.parked.store(true, Ordering::SeqCst);
        }
        i64::try_from(left).unwrap_or(i64::MAX)
    }

    /// Ends an operation at its `.finish` or `abort`. A pending offloaded
    /// operation's task is aborted. A result its task delivered, before or
    /// while the abort ran, comes back in the operation, for a caller
    /// that keeps what it holds (`std-net.cancel.read`).
    pub fn remove(&mut self, h: i32) -> Option<Op> {
        let mut op = self.ops.remove(&h)?;
        // Only reads occupy the input FIFO. Other kinds never scan it.
        if matches!(op.work, Work::Read(_)) {
            self.reads.retain(|r| r.0 != h);
        }
        if !op.completed {
            self.open -= 1;
            if let Some(at) = op.at {
                self.timers.remove(&(at, h));
            }
            // These kinds can enter ready outside due(). Timers and
            // notifications enter it only while due() also completes them.
            if matches!(
                op.work,
                Work::Read(_) | Work::Native { .. } | Work::Offloaded(_) | Work::Settled
            ) {
                self.ready.retain(|&(_, r)| r != h);
            }
        }
        if let Some(task) = op.task.take() {
            task.abort();
            task.ended();
            let mut queue = self
                .inbox
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(i) = queue.done.iter().position(|(r, _)| *r == h) {
                op.work = Work::Offloaded(Some(queue.done.swap_remove(i).1));
            }
        }
        Some(op)
    }

    /// Completes every offloaded operation on `resource` that the program has
    /// not finished with the result `done` makes: each task is aborted and
    /// its work dropped before this returns, so whatever the work held (a
    /// socket) is released. A result a task delivered and the program has
    /// not taken is replaced.
    pub fn dispose_owned(&mut self, resource: Owner, mut done: impl FnMut() -> Done) {
        let ending: Vec<i32> = self
            .ops
            .iter()
            .filter(|(_, op)| op.owner == Some(resource))
            .map(|(h, _)| *h)
            .collect();
        for h in &ending {
            if let Some(task) = self.ops.get(h).and_then(|op| op.task.as_ref()) {
                task.abort();
                task.ended();
            }
        }
        let mut queue = self
            .inbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        queue.done.retain(|(h, _)| !ending.contains(h));
        drop(queue);
        for h in ending {
            if let Some(op) = self.ops.get_mut(&h) {
                op.task = None;
                op.work = Work::Offloaded(Some(done()));
                if !op.completed {
                    self.ready.push((now_ns(), h));
                }
            }
        }
    }

    /// Ends every operation, as `abort` ends one: a session's input that
    /// did not end with status 0 may leave some, and none of them may wake
    /// a later input or keep its wait from being a deadlock. A line already
    /// asked of the reader thread is kept for the next read; every
    /// offloaded task is aborted. Returns the results the tasks delivered,
    /// as `remove` does.
    pub fn drop_all(&mut self) -> Vec<Done> {
        self.abort_tasks();
        self.reads.clear();
        self.open = 0;
        self.timers.clear();
        self.ready.clear();
        let mut delivered: Vec<Done> = std::mem::take(&mut self.ops)
            .into_values()
            .filter_map(|op| match op.work {
                Work::Offloaded(done) => done,
                _ => None,
            })
            .collect();
        let mut queue = self
            .inbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        queue.woken.clear();
        delivered.extend(
            std::mem::take(&mut queue.done)
                .into_iter()
                .map(|(_, done)| done),
        );
        delivered
    }

    /// Aborts every pending task, then waits until each one's work is
    /// dropped.
    fn abort_tasks(&self) {
        let tasks = || self.ops.values().filter_map(|op| op.task.as_ref());
        for task in tasks() {
            task.abort();
        }
        for task in tasks() {
            task.ended();
        }
    }
}

impl Drop for Reactor {
    /// The runtime outlives every instance, so an instance's end aborts
    /// the tasks it left.
    fn drop(&mut self) {
        self.abort_tasks();
    }
}

/// The next chunk of input, as many bytes as the reader has at hand; empty
/// at the end of input.
fn read_chunk(input: &mut dyn BufRead) -> Result<Vec<u8>, i32> {
    loop {
        match input.fill_buf() {
            Ok(bytes) => {
                let chunk = bytes.to_vec();
                input.consume(chunk.len());
                return Ok(chunk);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.raw_os_error().unwrap_or(0)),
        }
    }
}
