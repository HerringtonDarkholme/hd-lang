use hd_base::HashSet;
use hd_host_abi::messages;
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

use hd_engine::Memory;
use hd_run::Grants;

use super::Stop;
use crate::runtime::reactor::{Done, Reactor, Stream, Work};

/// The same logical directory is used by filesystem calls and Sys reads.
/// Only the first ordinary-instance call asks the OS; a test case has the
/// directory of its package and never changes the process-global cwd.
#[cfg(feature = "compiler")]
pub(crate) fn working_directory<'a>(
    environment: Option<&'a crate::test_engine::TestEnvironment>,
    cached: &'a mut Option<std::path::PathBuf>,
) -> std::io::Result<&'a std::path::Path> {
    Ok(match (environment, cached) {
        (Some(environment), _) => &environment.cwd,
        (None, Some(cwd)) => cwd,
        (None, cached @ None) => cached.insert(std::env::current_dir()?),
    })
}

#[cfg(not(feature = "compiler"))]
pub(crate) fn working_directory<'a>(
    _environment: Option<&'a ()>,
    cached: &'a mut Option<std::path::PathBuf>,
) -> std::io::Result<&'a std::path::Path> {
    Ok(match cached {
        Some(cwd) => cwd,
        cached @ None => cached.insert(std::env::current_dir()?),
    })
}

/// Where a run's standard streams go: the process's own, or buffers a
/// caller reads afterwards.
pub struct HostIo {
    pub out: Box<dyn Write + Send>,
    pub err: Box<dyn Write + Send>,
    /// Standard input, or `None` when it is closed (end of input at once).
    pub input: Option<Box<dyn BufRead + Send>>,
    /// Whether `out` and `err` are the process's own, which a native program may then
    /// write to itself.
    pub process: bool,
}

/// Standard input buffered lazily on first read so programs that never touch
/// stdin do not eagerly allocate an 8 KiB `BufReader` buffer at startup.
struct LazyStdin(Option<std::io::BufReader<std::io::Stdin>>);

impl LazyStdin {
    fn reader(&mut self) -> &mut std::io::BufReader<std::io::Stdin> {
        self.0
            .get_or_insert_with(|| std::io::BufReader::new(std::io::stdin()))
    }
}

impl std::io::Read for LazyStdin {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reader().read(buf)
    }
}

impl BufRead for LazyStdin {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.reader().fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        self.reader().consume(amt);
    }
}

impl HostIo {
    /// The process's standard output, error and input.
    #[must_use]
    pub fn process() -> HostIo {
        HostIo {
            out: super::output::process_stdout(),
            err: super::output::process_stderr(),
            input: Some(Box::new(LazyStdin(None))),
            process: true,
        }
    }
}

/// The most standard output held in memory between flushes: output past
/// this many bytes is queued for the writer, though the program has not waited.
pub(crate) const HELD_OUTPUT_BOUND: usize = 64 * 1024;

/// How a [`Host`] accesses guest memory and delivers host replies.
#[derive(Clone, Copy, Debug, Default)]
pub enum GuestMemory {
    /// Wasm linear memory (`hd.x` exchange buffer and `hd.heap` linear heap).
    #[default]
    Linear,
    /// Direct 64-bit process virtual addresses backed by a compact
    /// [`hd_engine::VmCtx`]. Guest arguments arrive as `(ptr, len)` pointers;
    /// host replies are written into `Host::reply_buf` and published to
    /// `VmCtx` (`REPLY_PTR` / `REPLY_LEN`).
    Native(hd_engine::Instance),
}

/// The per-instance host state of the store.
pub struct Host {
    // Drop the reactor first: it cancels pending output before the writer joins.
    pub reactor: Reactor,
    output: super::output::Output,
    /// Whether `output` writes to the process's own streams ([`HostIo::process`]).
    own_streams: bool,
    /// Standard output not yet written.
    pub(crate) out: Vec<u8>,
    pub memory: Option<Memory>,
    /// Whether this host addresses Wasm linear memory or direct 64-bit OS
    /// pointers backed by a native [`hd_engine::VmCtx`].
    pub guest_memory: GuestMemory,
    /// Reusable host->guest reply buffer for [`GuestMemory::Native`] mode:
    /// `put_bytes` writes here and publishes `(ptr, len)` into `VmCtx`
    /// (`REPLY_PTR` / `REPLY_LEN`), removing `hd.x` growth and page caps.
    pub(crate) reply_buf: Vec<u8>,
    /// The labels of the facts bodies running, innermost last
    /// (`hd:rt` `fact`): a panic report names the innermost.
    pub(crate) facts: Vec<String>,
    /// Whether a panic report or any standard error was written, so a trap
    /// is not also an internal error.
    pub reported: bool,
    /// The panic report being written or written, after its `panic: `
    /// prefix: what a test runner reads the category and message of
    /// (`take_panic`), never the standard error text.
    panic: Option<String>,
    pub(crate) args: Vec<String>,
    pub(crate) program: String,
    pub(crate) grants: Grants,
    /// The handles of the granted directories that file operations
    /// resolve under (`fs::sandbox`).
    pub(crate) sandbox: crate::fs::Sandbox,
    pub(crate) noticed: HashSet<String>,
    /// The providers of `Http`, `HttpServer` and `Net`, if the run has them.
    pub(crate) network: crate::Network,
    #[cfg(windows)]
    pub(crate) net: crate::net::Client,
    /// The program that serves this instance's calls, once it made one.
    #[cfg(unix)]
    pub(crate) served: crate::served::Client,
    /// The calls of another instance that this one serves, if it is that
    /// program.
    #[cfg(unix)]
    pub(crate) serving: Option<std::sync::Arc<crate::served::Shared>>,
    #[cfg(windows)]
    pub(crate) server: crate::server::provider::State,
    /// What tells a native program that it is to stop ([`Host::tell_stop`]).
    #[cfg(unix)]
    stop: Option<hd_run::signals::Subscription>,
    deadline: Option<Instant>,
    pub(crate) fixture: crate::profiles::State,
    /// The embedder's native package providers, by contract interface
    /// (`host/package.rs`); empty for every other run.
    pub(crate) natives: Vec<Option<super::package::Native>>,
    /// The libraries the invoker selected for the module's C-bound root
    /// traits (`crate::native::c`); empty for every other run.
    pub(crate) c_libraries: std::sync::Arc<[crate::native::c::Library]>,
    /// The created C providers, by contract interface, which drop, and so
    /// `destroy`, with the instance, trap or not (`cli.host.c.create`).
    pub(crate) c_providers: Vec<Option<crate::native::c::Provider>>,
    /// The checked tables of the C-bound handle interfaces, by contract
    /// interface, which each returned C handle holds
    /// (`module.host.package.c-handles`).
    pub(crate) c_handles: Vec<Option<std::sync::Arc<crate::native::c::CTable>>>,
    /// The guest heap a C call's pointer arguments address
    /// (`module.host.package.c-references`), and a property case's draw
    /// buffer (`std-testing.runner.buffer`), once the instance exists.
    pub(crate) c_heap: Option<hd_engine::Extern>,
    /// Whether the call being dispatched waits for the instance to be
    /// resumed (`crate::native::Answer::Later`).
    pub(crate) parked: bool,
    /// What a metered stage had left when its fuel was last counted.
    pub(crate) fuel: u64,
    /// The returned native handles this instance issued
    /// (`module.host.package.native-handles`).
    pub(crate) handles: crate::native::Handles,
    /// The children that a native program started itself.
    #[cfg(unix)]
    children: crate::process::own::Children,
    #[cfg(feature = "compiler")]
    pub(crate) testing: Option<crate::testing::State>,
    #[cfg(feature = "compiler")]
    pub(crate) environment: Option<crate::test_engine::TestEnvironment>,
    #[cfg(not(feature = "compiler"))]
    pub(crate) environment: Option<()>,
    /// The process's working directory, read at the first filesystem call
    /// that has no test environment. macOS's `getcwd` opens, inspects and
    /// closes the directory, so reading it per call cost a third of a
    /// regular file read; nothing changes the directory while a guest runs.
    pub(crate) process_cwd: Option<std::path::PathBuf>,
    base_deadline: Option<Instant>,
    /// `--time-limit`: a durable resume arms it again where its replay
    /// ends, so the replay does not spend it.
    time_limit: Option<Duration>,
    /// A session's stop flag: set from another thread, read at every
    /// deadline check and epoch tick.
    pub(crate) interrupt: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The deadline of a cleanup that the host bounds (`cancel.rs`), for a
    /// program that waits itself ([`Host::idle`]).
    pub(crate) cleanup: Option<Instant>,
    timeout_millis: Option<i64>,
    /// A REPL session's journal (`docs/compiler/live-execution.md` §4), which every host
    /// call and driver event is recorded in; `None` for every other run.
    pub journal: Option<hd_run::journal::Recorder>,
    /// While a session's rebuild replays an input: the record its host
    /// calls and wakes are served from, instead of being made again
    /// (`cli.repl.host.once`).
    pub(crate) replay: Option<hd_run::journal::Replay>,
    /// The durable engine that wraps this host, which sees every import
    /// call (`boundary.rs`); `None` for an ordinary run.
    pub(crate) durable: Option<super::Wrapped>,
    /// Whether standard output and error are dropped: a replayed input's
    /// output was shown when it first ran.
    pub(crate) muted: bool,
    /// Whether a durable resume replays its journal: the output is muted
    /// until the boundary, since it was shown when it first ran.
    pub(crate) durable_replay: bool,
    /// A test case under `hd test --durable` (`cli.test.durable`): its
    /// steps run in step instances of this case, as a durable run's do,
    /// with no journal. A step instance's own host has none.
    #[cfg(feature = "compiler")]
    pub(crate) test_steps: Option<crate::test_engine::TestSteps>,
    /// A step instance's host, which starts no step of its own
    /// (`std-durable.step-do.nested`).
    pub(crate) in_step: bool,
    /// The durable engine's ticket of the call being dispatched, which a
    /// step's `.start` takes to ask for its identity.
    pub(crate) dispatching: Option<u64>,
    /// The names a durable engine drew for the next `create_temp_dir`
    /// calls, in order (`hd_run::durable::TEMP_NAME`): each such call
    /// makes the first, so its intent could record it.
    pub(crate) temp_names: std::collections::VecDeque<std::path::PathBuf>,
    /// The host calls made, not served from a replay's record, but for the
    /// `hd:prim` functions: what a session's tests count.
    pub(crate) calls: u64,
    /// `Workers` and `WorkerPort` (`std-remote.workers.host`).
    pub(crate) workers: crate::workers::State,
    #[cfg(feature = "compiler")]
    pub(crate) sampling: Option<crate::sampling::Collector>,
}

/// The host of a step instance, before its thread builds it: the run's
/// arguments, program, grants, C libraries, deadline, stop flag, working
/// directory and test environment, and writers on its standard streams.
/// Its input is closed. In a durable run, the step's engine wraps it
/// (`cli.durable.step.calls`).
pub(crate) struct StepHost {
    output: super::output::Output,
    args: Vec<String>,
    program: String,
    grants: Grants,
    deadlines: (Option<Instant>, Option<Instant>),
    interrupt: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    c_libraries: std::sync::Arc<[crate::native::c::Library]>,
    network: crate::Network,
    process_cwd: Option<std::path::PathBuf>,
    #[cfg(feature = "compiler")]
    environment: Option<crate::test_engine::TestEnvironment>,
    #[cfg(not(feature = "compiler"))]
    environment: Option<()>,
    /// In a durable run, the engine of the step attempt that the instance
    /// runs, whose rows go in the run's journal (`cli.durable.step.calls`).
    pub(crate) step: Option<super::Wrapped>,
}

impl StepHost {
    /// The step instance's host.
    pub(crate) fn host(self) -> Host {
        let closed = HostIo {
            out: Box::new(std::io::sink()),
            err: Box::new(std::io::sink()),
            input: None,
            process: false,
        };
        let mut host = Host::new(
            closed,
            self.args,
            self.program,
            self.grants,
            None,
            self.network,
        );
        host.output = self.output;
        (host.deadline, host.base_deadline) = self.deadlines;
        host.interrupt = self.interrupt;
        host.c_libraries = self.c_libraries;
        host.process_cwd = self.process_cwd;
        host.environment = self.environment;
        host.in_step = true;
        host.durable = self.step;
        host
    }
}

// SAFETY: what keeps `Host` from being `Send` is a package's native and C
// providers, the handles they return, pending calls and test state, each of
// which stays on its instance's thread. One owner of a store moves it
// between threads, `crate::Resident`, whose providers are all `Send`
// (`crate::SendBindings`) and which has none of the rest. Every other is a
// `NativeInstance`, which is not `Send`.
#[allow(unsafe_code)]
unsafe impl Send for Host {}

fn empty_c_libraries() -> std::sync::Arc<[crate::native::c::Library]> {
    static EMPTY: std::sync::OnceLock<std::sync::Arc<[crate::native::c::Library]>> =
        std::sync::OnceLock::new();
    std::sync::Arc::clone(EMPTY.get_or_init(|| std::sync::Arc::from(Vec::new())))
}

impl Host {
    #[must_use]
    pub fn new(
        io: HostIo,
        args: Vec<String>,
        program: String,
        grants: Grants,
        wall_ms: Option<u64>,
        network: crate::Network,
    ) -> Host {
        let time_limit = wall_ms.map(Duration::from_millis);
        let deadline = time_limit.and_then(|limit| Instant::now().checked_add(limit));
        Host {
            output: super::output::Output::new(io.out, io.err),
            own_streams: io.process,
            out: Vec::new(),
            memory: None,
            guest_memory: GuestMemory::Linear,
            reply_buf: Vec::new(),
            facts: Vec::new(),
            reported: false,
            panic: None,
            reactor: Reactor::new(io.input),
            args,
            program,
            grants,
            sandbox: crate::fs::Sandbox::default(),
            noticed: HashSet::default(),
            network,
            #[cfg(windows)]
            net: crate::net::Client::default(),
            #[cfg(unix)]
            served: crate::served::Client::default(),
            #[cfg(unix)]
            serving: None,
            #[cfg(windows)]
            server: crate::server::provider::State::default(),
            #[cfg(unix)]
            stop: None,
            deadline,
            fixture: crate::profiles::State::default(),
            natives: Vec::new(),
            c_libraries: empty_c_libraries(),
            c_providers: Vec::new(),
            c_handles: Vec::new(),
            c_heap: None,
            parked: false,
            fuel: u64::MAX,
            handles: crate::native::Handles::default(),
            #[cfg(unix)]
            children: crate::process::own::Children::default(),
            #[cfg(feature = "compiler")]
            testing: None,
            #[cfg(feature = "compiler")]
            environment: None,
            process_cwd: None,
            base_deadline: deadline,
            time_limit,
            interrupt: None,
            cleanup: None,
            timeout_millis: None,
            journal: None,
            replay: None,
            durable: None,
            muted: false,
            durable_replay: false,
            #[cfg(feature = "compiler")]
            test_steps: None,
            in_step: false,
            dispatching: None,
            temp_names: std::collections::VecDeque::new(),
            calls: 0,
            workers: crate::workers::State::default(),
            #[cfg(feature = "compiler")]
            sampling: None,
        }
    }

    /// A host with no streams, arguments or grant, which holds a store's
    /// place while its host moves to another store.
    #[must_use]
    pub fn placeholder() -> Host {
        let io = HostIo {
            out: Box::new(std::io::sink()),
            err: Box::new(std::io::sink()),
            input: None,
            process: false,
        };
        Host::new(
            io,
            Vec::new(),
            String::new(),
            Grants::default(),
            None,
            crate::Network::NONE,
        )
    }

    /// Switches this host to direct 64-bit native-pointer mode backed by
    /// `instance`'s compact [`hd_engine::VmCtx`].
    pub fn attach_native(&mut self, instance: hd_engine::Instance) {
        self.guest_memory = GuestMemory::Native(instance);
        self.memory = None;
        self.c_heap = None;
    }

    /// What the program may reach by calls of the capability `key` that it makes
    /// itself, with the system's own functions (`lib/std/rt/file.hd`): `*` is
    /// everything, and `=` the entries after it, a NUL byte before each, which are
    /// absolute and resolved. Nothing says that every call is this host's: it has a
    /// journal or a replay to keep, or a test's directory, or the system's calls are
    /// not in hd yet. `HD_SERVER_PORT` is part of what `HttpServer` may: `=` and its
    /// text, if it is set.
    pub(crate) fn scope(&self, key: &str) -> String {
        if key == "HD_SERVER_PORT" {
            let port = crate::sys::env::variable(key);
            return port.map_or_else(String::new, |port| format!("={port}"));
        }
        let own = cfg!(any(target_os = "linux", target_os = "macos"))
            && self.durable.is_none()
            && !self.in_step
            && self.journal.is_none()
            && self.replay.is_none()
            && self.environment.is_none()
            && (self.own_streams || key != "Console");
        if !own {
            return String::new();
        }
        let entries = match self.grants.limit(key) {
            None => return "*".into(),
            Some(hd_run::Limit::Deny) => &[][..],
            Some(hd_run::Limit::Entries(entries)) => entries,
        };
        let mut text = String::from("=");
        for entry in entries {
            text.push('\0');
            text.push_str(entry);
        }
        text
    }

    /// Whether this host accesses guest memory via direct 64-bit OS pointers.
    #[must_use]
    pub fn is_native_memory(&self) -> bool {
        matches!(self.guest_memory, GuestMemory::Native(_))
    }

    /// Whether this instance (or a sibling thread sharing its address space)
    /// has spawned native OS threads, requiring atomic byte loads/stores.
    #[must_use]
    pub fn is_multithreaded(&self) -> bool {
        self.workers
            .threaded
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The latest host->guest reply bytes published in [`GuestMemory::Native`]
    /// mode.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn reply_bytes(&self) -> &[u8] {
        &self.reply_buf
    }

    /// Readies this host for a new store, as a session's rebuild makes one:
    /// the store's memory and heap are new, nothing is pending, and the
    /// journal starts again as `journal`. The streams, standard input and open
    /// sockets stay: they are the world outside the store.
    pub(crate) fn restart(&mut self, journal: hd_run::journal::Recorder) {
        self.flush();
        self.memory = None;
        self.c_heap = None;
        self.guest_memory = GuestMemory::Linear;
        self.reply_buf.clear();
        self.facts.clear();
        self.reported = false;
        self.panic = None;
        self.drop_pending();
        self.journal = Some(journal);
        self.replay = None;
        self.muted = false;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// A suspended replay deadline still needs epoch checks when live work
    /// begins. Keep the callback installed while its wall clock is unarmed.
    pub(crate) fn has_wall_limit(&self) -> bool {
        self.time_limit.is_some() || self.deadline.is_some()
    }

    pub(crate) fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
        self.base_deadline = deadline;
    }

    pub(crate) fn begin_test_body(&mut self) {
        self.deadline = self.base_deadline;
        self.timeout_millis = None;
    }

    /// Reports the `time-limit` panic.
    pub(crate) fn report_time_limit(&mut self) {
        match self.timeout_millis {
            Some(millis) => self.report_panic(
                messages::TEST_TIMEOUT_CATEGORY,
                &messages::test_timeout(millis),
            ),
            None => self.report_panic(messages::TIME_LIMIT_CATEGORY, messages::TIME_LIMIT),
        }
    }

    /// The start of every panic report after its `panic: `, the guest's
    /// and the host's own: a panic while a facts body runs is
    /// `fact-evaluation-failed`, naming the innermost one's facts before
    /// the original category (`annot.fact.eval.panic-runtime`); any other
    /// panic's report starts with its category.
    fn fact_head(&self) -> String {
        self.facts
            .last()
            .map_or_else(String::new, |fact| messages::fact_head(fact))
    }

    /// The guest's `hd:rt` `panic` import: writes `panic: ` and records the
    /// standard error that follows until the trap as the report.
    pub(crate) fn begin_panic(&mut self) {
        let head = self.fact_head();
        self.reported = true;
        self.err(&format!("panic: {head}"));
        self.panic = Some(head);
    }

    /// Writes the host's own panic report, `panic: CATEGORY: MESSAGE`.
    pub(crate) fn report_panic(&mut self, category: &str, message: &str) {
        let report = format!("{}{category}: {message}\n", self.fact_head());
        self.reported = true;
        self.err(&format!("panic: {report}"));
        self.panic = Some(report);
    }

    /// Writes `text`, a guest's standard error, which a panic report being
    /// written also records.
    pub(crate) fn guest_err(&mut self, text: &str) {
        self.reported = true;
        self.err(text);
        if let Some(report) = &mut self.panic {
            report.push_str(text);
        }
    }

    /// Takes `report`, which a step instance wrote, as this instance's
    /// panic, without writing it again (`cli.durable.step.panic`).
    pub(crate) fn adopt_panic(&mut self, report: &str) {
        self.reported = true;
        self.panic = Some(report.to_owned());
    }

    /// What a step instance's host takes from this run's
    /// (`cli.durable.step.host`), to build on the step's thread.
    pub(crate) fn step_host(&self) -> StepHost {
        StepHost {
            output: self.output.beside(),
            args: self.args.clone(),
            program: self.program.clone(),
            grants: self.grants.clone(),
            deadlines: (self.deadline, self.base_deadline),
            interrupt: self.interrupt.clone(),
            c_libraries: std::sync::Arc::clone(&self.c_libraries),
            network: self.network,
            process_cwd: self.process_cwd.clone(),
            #[cfg(feature = "compiler")]
            environment: self.environment.clone(),
            #[cfg(not(feature = "compiler"))]
            environment: self.environment,
            step: None,
        }
    }

    /// The category and message of the panic reported, if one was, and
    /// forgets it. Its report is the text after `panic: `: `CATEGORY: MESSAGE`
    /// and a newline, or `CATEGORY` alone. The category is the compiler's or
    /// the host's, never program text, so the first `: ` ends it; the message
    /// is the rest, whatever it holds.
    pub(crate) fn take_panic(&mut self) -> Option<(String, String)> {
        let report = self.panic.take()?;
        let report = report.strip_suffix('\n').unwrap_or(&report);
        let (category, message) = report.split_once(": ").unwrap_or((report, ""));
        Some((category.to_owned(), message.to_owned()))
    }

    /// Gives the instance `by` more time, after a wait that is not its own.
    pub(crate) fn extend_deadline(&mut self, by: Duration) {
        for deadline in [&mut self.deadline, &mut self.base_deadline] {
            *deadline = deadline.map(|at| at + by);
        }
    }

    /// The deadline that no `report_timeout` of its own code brought forward.
    pub(crate) fn base_deadline(&self) -> Option<Instant> {
        self.base_deadline
    }

    pub(crate) fn report_timeout(&mut self, millis: i64) {
        let millis = u64::try_from(millis).unwrap_or(0);
        let reported = Instant::now().checked_add(Duration::from_millis(millis));
        self.timeout_millis = reported
            .filter(|reported| self.base_deadline.is_none_or(|base| *reported <= base))
            .map(|_| i64::try_from(millis).unwrap_or(i64::MAX));
        self.deadline = match (self.base_deadline, reported) {
            (Some(base), Some(reported)) => Some(base.min(reported)),
            (base, reported) => base.or(reported),
        };
    }

    pub fn check_deadline(&self) -> hd_engine::Result<()> {
        if self
            .interrupt
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(Stop::Interrupted.into());
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(Stop::TimeLimit.into());
        }
        Ok(())
    }

    pub fn abort(&mut self, handle: i32) {
        if let Some(Work::Offloaded(Some(done))) = self.reactor.remove(handle).map(|op| op.work) {
            self.unread(done);
        }
    }

    /// No pending operation can finish after termination. Only reusable
    /// test instances keep their providers for another run.
    pub fn finish_run(&mut self, close: bool) {
        self.drop_pending();
        self.flush();
        if close {
            self.close();
        }
        self.output.drain();
    }

    /// Ends every pending operation (`Reactor::drop_all`). What completed
    /// reads and receives took stays for the next call on their sockets,
    /// which outlive a session's input (`std-net.cancel.read`).
    pub(crate) fn drop_pending(&mut self) {
        for done in self.reactor.drop_all() {
            self.unread(done);
        }
    }

    /// Keeps what an ended operation had read for the next call on its socket.
    fn unread(&mut self, done: Done) {
        match done {
            #[cfg(windows)]
            Done::Net(done) => self.net.unread(done),
            #[cfg(unix)]
            Done::Served(reply) => self.served.unread(reply),
            _ => {}
        }
    }

    /// Releases sockets even for a retained instance.
    fn close(&mut self) {
        #[cfg(unix)]
        self.served.stop();
        #[cfg(windows)]
        {
            self.net.stop();
            self.server.close();
        }
    }

    /// A durable resume's lost handles (`hd_run::durable::Repairs::lost`),
    /// by std type and number: each one's next use returns its domain's
    /// closed error, as a disposed one's does, and no new handle takes its
    /// number. The host's own handles, the console's output and input,
    /// are the resumed process's: they are not lost.
    ///
    /// # Errors
    /// A number is not one this host issues, or the table is in use.
    pub(crate) fn lose(&mut self, lost: &[(String, u64)]) -> Result<(), String> {
        #[cfg(windows)]
        use crate::process::spawned::{CHILD, OUTPUT, STDIN, lost_child};
        let mut held: Vec<crate::native::handles::Reserved> = Vec::new();
        for (kind, number) in lost {
            let number = *number;
            let n = || u32::try_from(number).map_err(|_| format!("`{kind}` {number} is no handle"));
            match kind.as_str() {
                "File" => held.push((n()?, crate::fs::file::FILE, None)),
                "FileWriter" => held.push((n()?, crate::fs::file::FILE_WRITER, None)),
                #[cfg(unix)]
                "ChildStdin" | "ChildOutput" | "ChildProcess" | "TcpStream" | "TcpListener"
                | "UdpSocket" => self.served.lose(number),
                #[cfg(windows)]
                "ChildStdin" => held.push((n()?, STDIN, None)),
                #[cfg(windows)]
                "ChildOutput" => held.push((n()?, OUTPUT, None)),
                #[cfg(windows)]
                "ChildProcess" => held.push((n()?, CHILD, Some(lost_child()))),
                #[cfg(windows)]
                "TcpStream" | "TcpListener" | "UdpSocket" => self.net.lose(number),
                "StdinHandle" | "Write" | "Console" | "Clock" | "Http" => {}
                other => return Err(format!("a durable resume cannot lose a `{other}`")),
            }
        }
        self.handles
            .reserve(held)
            .map_err(|e| format!("the durable resume's handles: {}", e.0))
    }

    /// A durable resume starts its replay: the output is muted, and the
    /// time limit waits for the boundary, since the replay runs no live
    /// call (`cli.resume.time-limit.live`).
    pub(crate) fn begin_replay(&mut self) {
        self.durable_replay = true;
        self.muted = true;
        self.set_deadline(None);
    }

    /// A durable resume's replay reached the boundary, or stopped: the
    /// output goes out again, and the whole time limit counts from here.
    pub(crate) fn end_replay(&mut self) {
        if std::mem::take(&mut self.durable_replay) {
            self.muted = false;
            let deadline = self
                .time_limit
                .and_then(|limit| Instant::now().checked_add(limit));
            self.set_deadline(deadline);
        }
    }

    /// Writes the held standard output once it passes `HELD_OUTPUT_BOUND`, so
    /// a program that prints without ever waiting cannot hold it all.
    pub(crate) fn flush_over_bound(&mut self) {
        if self.out.len() > HELD_OUTPUT_BOUND {
            self.flush();
        }
    }

    /// Queues held standard output without blocking the program thread.
    pub fn flush(&mut self) {
        if self.muted {
            self.out.clear();
        } else if !self.out.is_empty() {
            self.output
                .write(Stream::Out, std::mem::take(&mut self.out));
        }
    }

    /// Writes `text` to standard error, after the held output.
    pub fn err(&mut self, text: &str) {
        self.err_bytes(text.as_bytes());
    }

    fn err_bytes(&mut self, bytes: &[u8]) {
        self.flush();
        if self.muted {
            return;
        }
        self.output.write(Stream::Err, bytes.to_vec());
    }

    /// A guest console write: after the held output, it goes straight to
    /// the stream, or blocks until the writer thread has written it, so a
    /// write never suspends (`module.console.write-sync.never-suspends`).
    pub(crate) fn write_console(
        &mut self,
        to: Stream,
        line: Vec<u8>,
    ) -> Result<(), super::output::OutputError> {
        self.flush();
        if !self.muted {
            self.output.write_blocking(to, line)?;
        }
        Ok(())
    }

    pub(crate) fn drain_output(&mut self) {
        self.flush();
        self.output.drain();
    }

    /// Whether an operation is pending and not completed: something can
    /// still wake the program.
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.reactor.waiting() || self.check_deadline().is_err()
    }

    /// `hd:rt` `stop`: has SIGTERM close the open file `to`, which is the host's from
    /// now on, instead of ending the program.
    #[cfg_attr(unix, allow(unsafe_code))]
    pub(crate) fn tell_stop(&mut self, to: i32) -> hd_engine::Result<()> {
        #[cfg(unix)]
        if to >= 0 {
            use std::os::fd::{FromRawFd as _, OwnedFd};
            // SAFETY: only `std.rt.names` calls this, with an end of a pipe that it has
            // made for this call, and it uses that end no more.
            let to = unsafe { OwnedFd::from_raw_fd(to) };
            let signal = hd_run::signals::wait(hd_run::signals::Kind::Terminate, move || drop(to))
                .map_err(Stop::Internal)?;
            self.stop = Some(signal);
        }
        // No program asks on Windows (`Host::scope`).
        #[cfg(not(unix))]
        let _ = to;
        Ok(())
    }

    /// `hd:rt` `child`: the native program has started the child `process`, which
    /// `runs`, or has reaped it.
    pub(crate) fn own_child(&mut self, process: i32, runs: bool) -> hd_engine::Result<()> {
        #[cfg(unix)]
        if runs {
            self.children.started(process).map_err(Stop::Internal)?;
        } else {
            self.children.ended(process);
        }
        // No program starts one itself on Windows (`Host::scope`).
        #[cfg(not(unix))]
        let _ = (process, runs);
        Ok(())
    }

    /// `hd:rt` `idle` ([`Reactor::idle`]), with the run's own deadlines. Held
    /// output reaches its stream first, as before any wait.
    pub(crate) fn idle(&mut self, watch: i32) -> i64 {
        #[cfg(unix)]
        {
            self.flush();
            let limit = match (self.deadline, self.cleanup) {
                (Some(run), Some(cleanup)) => Some(run.min(cleanup)),
                (run, cleanup) => run.or(cleanup),
            };
            self.reactor.idle(watch, limit, self.interrupt.as_deref())
        }
        // No program waits itself on Windows (`Host::ambient`).
        #[cfg(not(unix))]
        {
            let _ = watch;
            0
        }
    }

    /// Waits for the next completion; `false` when nothing is pending.
    ///
    /// Held output reaches its stream first (`std-console.host.visible-text-sync`),
    /// so every park of the host, here, shows what the program printed.
    pub fn wait(&mut self) -> hd_engine::Result<bool> {
        self.wait_bounded(None)
    }

    /// [`Host::wait`], and no later than `cleanup`, the deadline of a
    /// cleanup the host bounds (`cancel.rs`). That deadline is a timer of
    /// the host's own: with nothing else pending, the host sleeps until it
    /// or a stop request, and reports that something is pending.
    pub fn wait_bounded(&mut self, cleanup: Option<Instant>) -> hd_engine::Result<bool> {
        self.check_deadline()?;
        self.flush();
        let limit = match (self.deadline, cleanup) {
            (Some(deadline), Some(cleanup)) => Some(deadline.min(cleanup)),
            (deadline, cleanup) => deadline.or(cleanup),
        };
        let interrupt = self.interrupt.as_deref();
        let waiting = if cleanup.is_some() && !self.reactor.waiting() {
            self.reactor.park_until(limit, interrupt);
            true
        } else {
            self.reactor.wait_until(limit, interrupt)
        };
        self.check_deadline()?;
        Ok(waiting)
    }
}
