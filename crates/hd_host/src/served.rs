//! The host calls of an instance that may not make them itself, served by a
//! program of std's own (`lib/std/served_internal.hd`) in a second instance, on
//! a thread of its own: of a run that is recorded or replayed, of a test case,
//! and of a program in Wasm memory. Its providers are hd's, as those of a plain
//! native run are, so the host needs none of its own.
//!
//! The instance's call is encoded as it crossed, so a journal holds the same
//! bytes as before: the encoded arguments in, the encoded result out. A call
//! that may wait is an operation of the instance's reactor, whose result the
//! serving thread puts in its inbox. Any other waits here for its reply.
//!
//! The first call that needs the program starts it, which takes the time to map
//! its image; the first ever compiles it (`offer`).
//!
//! Cost: a call is one message each way, a lock and a wake each, and two
//! switches between threads at most. A lone run has one more thread.

use std::collections::VecDeque;
use std::io::Write as _;
use std::os::fd::{AsRawFd as _, IntoRawFd as _, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use hd_engine::{Caller, Val};
use hd_run::artifact::Native;

use crate::abi::{self, HostMethod, Id, Output, Trait};
use crate::codec::{Dec, Enc, Wire as _};
use crate::host::offload::{finished, not_completed};
use crate::host::{Host, HostIo, Ret, Stop, bytes, int_arg};
use crate::process::environment::Environment;
use crate::process::routing::{self, Sent};
use crate::runtime::reactor::{Done, Inbox};

/// Gives the serving program's native image, which it makes if there is none yet.
pub type Offer = fn() -> Result<Native, String>;

static OFFER: OnceLock<Offer> = OnceLock::new();

/// Has each host of this process serve its calls by the program that `offer`
/// finds. A process that offers none has the host's own providers.
pub fn offer(offer: Offer) {
    // ruled out: a process offers one, when it starts.
    let _ = OFFER.set(offer);
}

/// What a message to the serving program says first.
mod kind {
    pub const CALL: u64 = 0;
    pub const ABORT: u64 = 1;
    pub const UNREAD: u64 = 2;
    pub const LOST: u64 = 3;
}

/// A call as it is sent, and sent back if the program ends it once it is done.
pub struct Call {
    method: &'static str,
    numbers: Vec<i64>,
    /// The open files that `numbers` names, which are the program's once it has
    /// taken the message.
    files: Vec<OwnedFd>,
}

/// A served call's encoded result, or why the serving program stopped.
pub struct Reply {
    call: Call,
    result: Result<Vec<u8>, String>,
}

/// What an instance and the one that serves it share.
#[derive(Default)]
pub struct Shared {
    /// The program's environment, which has a server's port.
    pub(crate) environment: Environment,
    state: Mutex<State>,
    /// The reply of a call that does not wait came, or the serving program ended.
    replied: Condvar,
}

#[derive(Default)]
struct State {
    messages: VecDeque<Message>,
    /// The program took its first message, which gives it the bell's other end.
    met: bool,
    /// What wakes the serving program, once it runs.
    bell: Option<std::io::PipeWriter>,
    /// The reply of the call that does not wait.
    reply: Option<Vec<u8>>,
    /// The calls under way, by operation, and where their results go.
    calls: hd_base::HashMap<i32, Under>,
    /// How many calls there were.
    started: u64,
    inbox: Option<Arc<Inbox>>,
    /// No call comes any more.
    ended: bool,
    /// Why the serving program stopped.
    stopped: Option<String>,
}

/// A message in the queue: the call that it starts, by operation and number, or
/// `(0, 0)`. One whose call is no longer under way is passed over.
struct Message {
    call: (i32, u64),
    bytes: Vec<u8>,
}

/// A call under way.
struct Under {
    number: u64,
    /// The program has its message.
    taken: bool,
    /// The instance no longer waits for it, so what it had done goes back.
    ended: bool,
    call: Call,
}

impl State {
    fn push(&mut self, call: (i32, u64), bytes: Vec<u8>) {
        if self.messages.is_empty()
            && let Some(bell) = &mut self.bell
        {
            // A program that stopped has closed its end, which `stopped` says.
            let _ = bell.write(&[1]);
        }
        self.messages.push_back(Message { call, bytes });
    }

    /// The next message, which is taken from now on, so that the end of its call
    /// is told. Those whose calls have ended are passed over.
    fn front(&mut self) -> Option<&Message> {
        // cost: constant per message, which leaves the queue once.
        while let Some(&Message {
            call: (h, number), ..
        }) = self.messages.front()
        {
            if h == 0 {
                break;
            }
            if let Some(under) = self.calls.get_mut(&h)
                && under.number == number
            {
                under.taken = true;
                break;
            }
            self.messages.pop_front();
        }
        self.messages.front()
    }
}

/// The encoding of `(u64, Call)` of `served_internal.hd`.
fn message(kind: u64, operation: i32, method: &str, numbers: &[i64], bytes: &[u8]) -> Vec<u8> {
    let mut out = Enc::default();
    out.leb(kind)
        .leb(u64::from(operation.cast_unsigned()))
        .str(method)
        .leb(numbers.len() as u64);
    for number in numbers {
        out.zz(*number);
    }
    out.bytes(bytes);
    out.into_bytes()
}

/// The message that gives a call's result back.
fn back(call: &Call, result: &[u8]) -> Vec<u8> {
    message(kind::UNREAD, 0, call.method, &call.numbers, result)
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts the call that the operation `h` waits for.
    fn start(&self, h: i32, call: Call, bytes: &[u8]) {
        let mut state = self.state();
        if let Some(why) = &state.stopped {
            deliver(&state, h, call, Err(why.clone()));
            return;
        }
        let sent = message(kind::CALL, h, call.method, &call.numbers, bytes);
        state.started += 1;
        let number = state.started;
        state.calls.insert(
            h,
            Under {
                number,
                taken: false,
                ended: false,
                call,
            },
        );
        state.push((h, number), sent);
    }

    /// Makes a call that does not wait, and gives its encoded result. `alive`
    /// says when the instance is to stop meanwhile.
    fn ask(
        &self,
        message: Vec<u8>,
        alive: impl Fn() -> hd_engine::Result<()>,
    ) -> hd_engine::Result<Vec<u8>> {
        let mut state = self.state();
        state.push((0, 0), message);
        loop {
            if let Some(reply) = state.reply.take() {
                return Ok(reply);
            }
            if let Some(why) = &state.stopped {
                return Err(stopped(why));
            }
            alive()?;
            state = self
                .replied
                .wait_timeout(state, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Ends the call that the operation `h` waits for: none of its result comes
    /// any more once this returns. What came before is the caller's.
    pub(crate) fn abort(&self, h: i32) {
        {
            let mut state = self.state();
            match state.calls.get_mut(&h) {
                Some(under) if under.taken => under.ended = true,
                // The program never sees a message that it has not taken.
                _ => {
                    state.calls.remove(&h);
                    return;
                }
            }
        }
        // A program that stopped has no call left to end.
        let _ = self.ask(message(kind::ABORT, h, "", &[], &[]), || Ok(()));
        self.state().calls.remove(&h);
    }

    fn end(&self, why: Option<String>) {
        let mut state = self.state();
        let why = why.unwrap_or_else(|| "it ended".into());
        state.stopped = Some(why.clone());
        for (h, under) in std::mem::take(&mut state.calls) {
            deliver(&state, h, under.call, Err(why.clone()));
        }
        state.bell = None;
        self.replied.notify_all();
    }
}

fn deliver(state: &State, h: i32, call: Call, result: Result<Vec<u8>, String>) {
    if let Some(inbox) = &state.inbox {
        inbox.deliver(h, Done::Served(Reply { call, result }));
    }
}

fn stopped(why: &str) -> hd_engine::Error {
    Stop::Internal(format!("the program that serves host calls stopped: {why}")).into()
}

/// `hd:rt` `served`, a call of the serving instance (`std.rt.served`).
pub(crate) fn served(caller: &mut Caller<'_, Host>, params: &[Val]) -> hd_engine::Result<i64> {
    let Some(shared) = caller.data().serving.clone() else {
        // An ordinary run serves nobody.
        return Ok(-2);
    };
    match int_arg(params, 0)? {
        0 => {
            let mut state = shared.state();
            if let Some(message) = state.front() {
                return Ok(i64::try_from(message.bytes.len()).unwrap_or(i64::MAX));
            }
            Ok(if state.ended { -2 } else { -1 })
        }
        1 => {
            let mut state = shared.state();
            let Some(message) = state.messages.pop_front() else {
                return Err(not_completed());
            };
            state.met = true;
            if let Some(under) = state.calls.get_mut(&message.call.0) {
                for file in under.call.files.drain(..) {
                    // The program closes it, as the message says.
                    let _ = file.into_raw_fd();
                }
            }
            drop(state);
            let to = crate::host::usize_arg(params, 1)?;
            crate::host::write_native_bytes(to, &message.bytes, false)?;
            Ok(0)
        }
        _ => {
            let reply = bytes(caller, params, 1)?;
            let mut read = Dec::new(&reply);
            let h = i32::try_from(read.leb()?).unwrap_or(0);
            let result = read.bytes()?.to_vec();
            let mut state = shared.state();
            if h == 0 {
                state.reply = Some(result);
                shared.replied.notify_all();
            } else if let Some(under) = state.calls.remove(&h) {
                if under.ended {
                    // It was done before the program heard that it need not be.
                    state.push((0, 0), back(&under.call, &result));
                } else {
                    deliver(&state, h, under.call, Ok(result));
                }
            }
            Ok(0)
        }
    }
}

/// The instance's side: the program that serves it, once it has made a call.
#[derive(Default)]
pub(crate) struct Client {
    running: Option<(Arc<Shared>, std::thread::JoinHandle<()>)>,
    /// The sockets that a resumed run had open, which are closed now.
    lost: Vec<i64>,
    /// The last number that a socket of the run got.
    last: i64,
}

impl Client {
    /// See [`Host::lose`].
    pub(crate) fn lose(&mut self, handle: u64) {
        let handle = i64::try_from(handle).unwrap_or(i64::MAX);
        self.lost.push(handle);
        self.last = self.last.max(handle);
    }

    fn start(
        &mut self,
        offer: Offer,
        setup: hd_run::HostSetup,
        environment: &Environment,
        inbox: Arc<Inbox>,
    ) -> Result<&Arc<Shared>, String> {
        if self.running.is_none() {
            let shared = Arc::new(Shared {
                environment: environment.clone(),
                ..Shared::default()
            });
            shared.state().inbox = Some(inbox);
            let lost = std::mem::take(&mut self.lost);
            let theirs = Arc::clone(&shared);
            let thread = std::thread::Builder::new()
                .name("hd-serve".into())
                .spawn(move || {
                    let why = serve(offer, &lost, &setup, &theirs).err();
                    theirs.end(why);
                })
                .map_err(|e| e.to_string())?;
            self.running = Some((shared, thread));
        }
        let (shared, _) = self.running.as_ref().ok_or("it did not start")?;
        Ok(shared)
    }

    /// What a call that the program ended had done is the next call's.
    pub(crate) fn unread(&self, reply: Reply) {
        if let (Some((shared, _)), Ok(result)) = (&self.running, reply.result) {
            shared.state().push((0, 0), back(&reply.call, &result));
        }
    }

    /// The handles still open, by kind (`cli.test.leak`).
    pub(crate) fn open_counts(&self) -> Vec<(String, u64)> {
        let Some((shared, _)) = &self.running else {
            return Vec::new();
        };
        let asked = message(kind::CALL, 0, "open", &[], &[]);
        let counts = || -> Option<Vec<(String, u64)>> {
            let reply = shared.ask(asked, || Ok(())).ok()?;
            let mut read = Dec::new(&reply);
            let n = read.leb().ok()?;
            (0..n)
                .map(|_| Some((read.str().ok()?, read.leb().ok()?)))
                .collect()
        };
        counts().unwrap_or_default()
    }

    /// Ends the serving program, and with it each socket that it has open.
    pub(crate) fn stop(&mut self) {
        if let Some((shared, thread)) = self.running.take() {
            {
                let mut state = shared.state();
                state.ended = true;
                // The first message holds the bell's other end, which is the
                // program's to close.
                let first = usize::from(state.bell.is_some() && !state.met);
                state.messages.truncate(first);
                state.inbox = None;
                if let Some(bell) = &mut state.bell {
                    let _ = bell.write(&[1]);
                }
            }
            // ruled out: `serve` says why it stopped and never panics.
            let _ = thread.join();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(unsafe_code)]
fn serve(
    offer: Offer,
    lost: &[i64],
    setup: &hd_run::HostSetup,
    shared: &Arc<Shared>,
) -> Result<(), String> {
    let native = offer()?;
    if !greet(lost, shared)? {
        return Ok(());
    }
    let said = crate::run::Shared::default();
    let io = HostIo {
        out: Box::new(std::io::sink()),
        err: Box::new(said.clone()),
        input: None,
        process: false,
    };
    // Its providers are hd's. Each field by name, as in `standalone.rs`: an
    // executable without the host's has this function too.
    let options = crate::RunOptions {
        profile: crate::RuntimeProfile::Default,
        cancel: None,
        #[cfg(feature = "compiler")]
        sample: None,
        network: crate::Network::NONE,
        c: &[],
        program: None,
        engine: None,
        bindings: None,
        of_hd: true,
        serving: Some(shared),
    };
    // SAFETY: the image is one that this hd made, and its writers replace it.
    let end = unsafe { crate::run_native(&native, setup, io, &options) }?;
    match end {
        hd_run::RunEnd::Exit(0) => Ok(()),
        end => {
            let said = said.take();
            let said = String::from_utf8_lossy(&said);
            Err(if said.trim().is_empty() {
                format!("{end:?}")
            } else {
                said.trim().to_owned()
            })
        }
    }
}

/// Puts the first messages before the calls that came meanwhile: the bell's
/// other end, and the handles that are lost. Whether any call can still come.
fn greet(lost: &[i64], shared: &Shared) -> Result<bool, String> {
    let (read, bell) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut state = shared.state();
    if state.ended {
        return Ok(false);
    }
    if !lost.is_empty() {
        let bytes = message(kind::LOST, 0, "", lost, &[]);
        state.messages.push_front(Message {
            call: (0, 0),
            bytes,
        });
    }
    let mut first = Enc::default();
    first.zz(i64::from(read.into_raw_fd()));
    first.zz(lost.iter().copied().max().unwrap_or(0));
    state.messages.push_front(Message {
        call: (0, 0),
        bytes: first.into_bytes(),
    });
    state.bell = Some(bell);
    Ok(true)
}

/// Refuses what no hd program asks for, as the host's own providers do: an
/// argument that does not decode, and a handle that no call gave.
///
/// cost: linear in the arguments, which it reads once.
fn check(method: &HostMethod, numbers: &[i64], bytes: &[u8], last: i64) -> hd_engine::Result<()> {
    fn is<T: crate::codec::Wire>(read: &mut Dec<'_>) -> hd_engine::Result<()> {
        T::dec(read)?;
        Ok(())
    }
    let mut read = Dec::new(bytes);
    match method.name {
        "send" => is::<abi::WireRequest>(&mut read)?,
        "start" => is::<abi::ServerLimits>(&mut read)?,
        "read" | "cancelled" => is::<abi::RequestId>(&mut read)?,
        "respond" => {
            is::<(abi::RequestId, abi::WireResponse)>(&mut read)?;
            is::<bool>(&mut read)?;
        }
        "write" => {
            let _ = abi::RequestId::dec(&mut read)?;
            let _ = read.bytes()?;
        }
        "finish" => is::<(abi::RequestId, abi::RequestEnd)>(&mut read)?,
        "run" | "output_bytes" | "status" | "spawn" => is::<abi::Command>(&mut read)?,
        "connect" | "listen" | "bind_udp" => drop(read.str()?),
        "TcpStream.write" | "ChildStdin.write" => {
            let _ = read.bytes()?;
        }
        "UdpSocket.send_to" => {
            let _ = read.str()?;
            let _ = read.bytes()?;
        }
        "TcpStream.set_timeout"
        | "TcpListener.set_timeout"
        | "UdpSocket.set_timeout"
        | "TcpStream.set_keepalive" => is::<Option<abi::Duration>>(&mut read)?,
        _ => {}
    }
    let has_handle = method.trait_ == Trait::Net && method.name.contains('.');
    if has_handle && !numbers.first().is_some_and(|n| (1..=last).contains(n)) {
        return Err(Stop::Contract("an operation on a handle the host never made".into()).into());
    }
    Ok(())
}

/// The number of the handle that the encoded result of `method` gives.
fn given(method: &str, result: &[u8]) -> Option<i64> {
    if !["connect", "listen", "bind_udp", "TcpListener.accept"].contains(&method) {
        return None;
    }
    let mut read = Dec::new(result);
    let number = Result::<u64, abi::NetError>::dec(&mut read).ok()?.ok()?;
    i64::try_from(number).ok()
}

/// Whether a program serves the calls of `method`, as far as hd has providers
/// that need nothing of this host. What a server's request hands out is the
/// program's own, and so are this process's number and the handles' numbers. A test
/// case's child may be a program of its package, which runs here.
pub(crate) fn serves(host: &Host, method: &HostMethod) -> bool {
    let has = match method.trait_ {
        Trait::Net | Trait::Http => true,
        Trait::Process => {
            host.environment.is_none()
                && !matches!(
                    method.id,
                    Id::ProcessId
                        | Id::ProcessChildStdinHostHandle
                        | Id::ProcessChildOutputHostHandle
                )
        }
        Trait::HttpServer => !crate::request_clients::has(method.id),
        _ => false,
    };
    has && host.serving.is_none() && OFFER.get().is_some()
}

/// A call of a method that the serving program makes: its one import, or its
/// `.start`, or its `.finish` when `finish`.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        let Done::Served(reply) = finished(caller, params)? else {
            return Err(not_completed());
        };
        return match reply.result {
            Ok(result) => {
                let client = &mut caller.data_mut().served;
                client.last = client.last.max(given(method.name, &result).unwrap_or(0));
                Ok(Ret::bytes(result))
            }
            Err(why) => Err(stopped(&why)),
        };
    }
    // The numbers come first, then the length of the encoded arguments.
    let scalars = method.input.map_or(params.len(), usize::from);
    let mut numbers = (0..scalars)
        .map(|i| int_arg(params, i))
        .collect::<hd_engine::Result<Vec<_>>>()?;
    let mut bytes = match method.input {
        Some(i) => bytes(caller, params, usize::from(i))?,
        None => Vec::new(),
    };
    let host = caller.data_mut();
    check(method, &numbers, &bytes, host.served.last)?;
    // The serving program has the program's grants, and checks each call by them.
    let offer = *OFFER
        .get()
        .ok_or_else(|| Stop::Internal("nothing serves the host's calls".into()))?;
    let setup = hd_run::HostSetup {
        grants: host.grants.clone(),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: "hd-serve".into(),
    };
    let inbox = host.reactor.inbox();
    let shared = Arc::clone(
        host.served
            .start(offer, setup, &host.env_overlay, inbox)
            .map_err(|why| stopped(&why))?,
    );
    let mut files = Vec::new();
    if matches!(
        method.id,
        Id::ProcessRun | Id::ProcessOutputBytes | Id::ProcessStatus | Id::ProcessSpawn
    ) {
        let spawn = method.id == Id::ProcessSpawn;
        match routing::send(host, &bytes, spawn, |pipes| {
            let asked = message(kind::CALL, 0, "are_open", pipes, &[]);
            Ok(shared.ask(asked, || Ok(()))? == [1])
        })? {
            Sent::AsItIs => {}
            Sent::Refused(why) => return Ret::ready(why),
            Sent::With(command, given) => {
                bytes = command;
                files = given;
                numbers.extend(files.iter().map(|file| i64::from(file.as_raw_fd())));
            }
        }
    }
    // Closing a handle waits for nothing.
    if method.waits && !method.name.ends_with(".dispose") {
        let h = host.reactor.served(Arc::clone(&shared));
        let name = method.name;
        shared.start(
            h,
            Call {
                method: name,
                numbers,
                files,
            },
            &bytes,
        );
        return Ok(Ret::pair(1, h));
    }
    let asked = message(kind::CALL, 0, method.name, &numbers, &bytes);
    let host = caller.data();
    let result = shared.ask(asked, || host.check_deadline())?;
    if method.waits {
        return Ret::ready_bytes(result);
    }
    Ok(match method.output {
        Output::Void => Ret::void(),
        // The one result that is a number and no bytes.
        _ if method.id == Id::ProcessChildProcessId => {
            Ret::int(i64::try_from(Dec::new(&result).leb()?).unwrap_or(0))
        }
        _ => Ret::bytes(result),
    })
}
