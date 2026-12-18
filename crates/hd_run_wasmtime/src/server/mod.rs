//! The `WireServer` provider (spec/std/http.md#wire-host-contract): HTTP/1.1 on the existing hd-io runtime.
//! Follows hyper's server guide (`service_fn` + `TokioIo`) and hd-server-sdk
//! a5edc9132cdd's admitted request identities and Lease acknowledgement.
//! Std owns the retained worker loops; this engine owns sockets and bytes.
pub(crate) mod provider;

use hd_base::{HashMap, HashSet};
use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::future::{Future, poll_fn};
use std::io;
use std::net::SocketAddr;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll};
use std::time::Duration;

use hyper::body::{Body as HttpBody, Bytes, Frame, Incoming, SizeHint};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::net::socket::{Bound, bind};
use crate::runtime::io::handle;

#[derive(Clone, Debug)]
pub struct Limits {
    pub concurrency: usize,
    pub deadline: Duration,
    pub cleanup: Duration,
    pub after: Duration,
    pub drain: Duration,
    pub body: usize,
    pub headers: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestId {
    pub generation: u64,
    pub sequence: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CancelReason {
    Disconnected,
    Deadline,
    Stopping,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestEnd {
    Completed,
    Failed,
    Abandoned,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    Expired,
    Listen {
        address: SocketAddr,
        message: String,
    },
    Other(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}
impl std::error::Error for Error {}
#[derive(Debug)]
pub struct WireRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
#[derive(Debug)]
pub struct WireIncoming {
    pub id: RequestId,
    pub request: WireRequest,
    pub more: bool,
    pub client_address: String,
    pub budget: Duration,
}
pub struct WireResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
enum Either<Left, Right> {
    Left(Left),
    Right(Right),
}
async fn race<Left: Future, Right: Future>(
    left: Left,
    right: Right,
) -> Either<Left::Output, Right::Output> {
    let mut left = pin!(left);
    let mut right = pin!(right);
    poll_fn(|context| {
        if let Poll::Ready(value) = left.as_mut().poll(context) {
            return Poll::Ready(Either::Left(value));
        }
        right.as_mut().poll(context).map(Either::Right)
    })
    .await
}
async fn changed<Value: Clone + Send + Sync>(receiver: &mut watch::Receiver<Value>) {
    let _ = receiver.changed().await;
}

struct Input {
    body: Incoming,
    unread: Bytes,
}
impl Input {
    async fn read(&mut self, max: usize) -> Result<Bytes, Error> {
        if max == 0 {
            return Ok(Bytes::new());
        }
        loop {
            if !self.unread.is_empty() {
                return Ok(self.unread.split_to(max.min(self.unread.len())));
            }
            match poll_fn(|cx| Pin::new(&mut self.body).poll_frame(cx)).await {
                Some(Ok(frame)) => {
                    if let Ok(bytes) = frame.into_data() {
                        self.unread = bytes;
                    }
                }
                Some(Err(error)) => return Err(Error::Other(error.to_string())),
                None => return Ok(Bytes::new()),
            }
        }
    }
    fn more(&self) -> bool {
        !self.unread.is_empty() || !self.body.is_end_stream()
    }
}
struct Chunk {
    data: Bytes,
    sent: oneshot::Sender<()>,
}
struct StreamBody {
    receiver: mpsc::Receiver<Chunk>,
    previous: Option<oneshot::Sender<()>>,
    job: Weak<Job>,
    ended: bool,
    /// The bytes still to come of a body sent whole (`more` unset), so
    /// hyper frames it with `Content-Length`, as an HTTP/1.0 keep-alive
    /// client needs; a streamed body has none and is chunked.
    length: Option<u64>,
}
impl StreamBody {
    fn end(&mut self) {
        self.ended = true;
        if let Some(job) = self.job.upgrade() {
            lock(&job.state).response_ended = true;
        }
    }
}
impl HttpBody for StreamBody {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let body = self.get_mut();
        if let Some(sent) = body.previous.take() {
            let _ = sent.send(());
        }
        match body.receiver.poll_recv(cx) {
            Poll::Ready(Some(chunk)) => {
                if let Some(left) = &mut body.length {
                    *left = left.saturating_sub(chunk.data.len() as u64);
                    if *left == 0 {
                        // hyper polls no more once the length is reached, so
                        // the last chunk is delivered as it is handed over.
                        let _ = chunk.sent.send(());
                        body.end();
                        return Poll::Ready(Some(Ok(Frame::data(chunk.data))));
                    }
                }
                body.previous = Some(chunk.sent);
                Poll::Ready(Some(Ok(Frame::data(chunk.data))))
            }
            Poll::Ready(None) => {
                body.end();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
    fn is_end_stream(&self) -> bool {
        self.ended
    }
    fn size_hint(&self) -> SizeHint {
        self.length
            .map_or_else(SizeHint::default, SizeHint::with_exact)
    }
}
// Generic transport errors have no guest-owned lease/body channel.
enum Body {
    Stream(StreamBody),
    Bytes(Option<Bytes>),
    Empty,
}
impl HttpBody for Body {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        match self.get_mut() {
            Self::Stream(body) => Pin::new(body).poll_frame(cx),
            Self::Bytes(bytes) => Poll::Ready(bytes.take().map(|bytes| Ok(Frame::data(bytes)))),
            Self::Empty => Poll::Ready(None),
        }
    }
    fn is_end_stream(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Bytes(bytes) => bytes.is_none(),
            Self::Stream(body) => body.is_end_stream(),
        }
    }
    fn size_hint(&self) -> SizeHint {
        match self {
            Self::Empty => SizeHint::with_exact(0),
            Self::Bytes(bytes) => {
                SizeHint::with_exact(bytes.as_ref().map_or(0, |b| b.len() as u64))
            }
            Self::Stream(body) => body.size_hint(),
        }
    }
}
fn generic(status: StatusCode) -> Response<Body> {
    let body = if status == StatusCode::GATEWAY_TIMEOUT {
        Body::Bytes(Some(Bytes::from_static(b"request timed out")))
    } else {
        Body::Empty
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    if status == StatusCode::GATEWAY_TIMEOUT {
        response.headers_mut().insert(
            hyper::header::CONTENT_TYPE,
            hyper::header::HeaderValue::from_static("text/plain; charset=utf-8"),
        );
    }
    if status == StatusCode::SERVICE_UNAVAILABLE {
        response
            .headers_mut()
            .insert("retry-after", hyper::header::HeaderValue::from_static("1"));
    }
    response
}

fn close_unread(job: &Job, response: &mut Response<Body>) {
    // Hyper must not drain an ignored, unbounded upload to reuse this
    // HTTP/1.1 connection after the response has completed.
    let unfinished = job.input.try_lock().map_or(true, |input| {
        !input.body.is_end_stream() || !input.unread.is_empty()
    });
    if unfinished {
        response.headers_mut().insert(
            hyper::header::CONNECTION,
            hyper::header::HeaderValue::from_static("close"),
        );
    }
}

struct Connection {
    kill: watch::Sender<bool>,
    jobs: Mutex<HashMap<u64, Weak<Job>>>,
}
#[derive(Clone, Copy, Default)]
struct Stage {
    head: bool,
    finished: bool,
}
struct JobState {
    head: Option<oneshot::Sender<Response<Body>>>,
    sender: Option<mpsc::Sender<Chunk>>,
    receiver: Option<mpsc::Receiver<Chunk>>,
    responded: bool,
    response_ended: bool,
    streaming: bool,
    writing: bool,
    no_body: bool,
    cancelled: Option<CancelReason>,
}
struct Job {
    id: RequestId,
    shared: Weak<Shared>,
    connection: Arc<Connection>,
    state: Mutex<JobState>,
    input: AsyncMutex<Input>,
    cancel: watch::Sender<Option<CancelReason>>,
    stage: watch::Sender<Stage>,
}
struct State {
    stopping: bool,
    sequence: u64,
    waiter: u64,
    waiters: BTreeMap<u64, oneshot::Sender<Result<WireIncoming, Error>>>,
    /// Admitted requests no accept has taken yet, oldest first. They count
    /// against `concurrency` as jobs, so at most that many wait here.
    ready: VecDeque<(Arc<Job>, Result<WireIncoming, Error>)>,
    jobs: HashMap<u64, Arc<Job>>,
}
struct Shared {
    generation: u64,
    address: SocketAddr,
    limits: Limits,
    state: Mutex<State>,
    stop: watch::Sender<bool>,
}
#[derive(Clone)]
pub struct Server(Arc<Shared>);
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
struct Waiting {
    shared: Weak<Shared>,
    key: u64,
}
impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            lock(&shared.state).waiters.remove(&self.key);
        }
    }
}
impl Server {
    pub fn start(address: SocketAddr, mut limits: Limits) -> Result<Self, Error> {
        // Match the SDK's zero-worker control: there is always one loop.
        limits.concurrency = limits.concurrency.max(1);
        let listener = match bind(false, address).map_err(|error| Error::Listen {
            address,
            message: error.to_string(),
        })? {
            Bound::Listener(listener) => listener,
            Bound::Udp(_) => {
                return Err(Error::Other("TCP bind returned a datagram socket".into()));
            }
        };
        let local = listener.local_addr().map_err(|error| Error::Listen {
            address,
            message: error.to_string(),
        })?;
        let shared = Arc::new(Shared {
            generation: GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
            address: local,
            limits,
            state: Mutex::new(State {
                stopping: false,
                sequence: 0,
                waiter: 0,
                waiters: BTreeMap::new(),
                ready: VecDeque::new(),
                jobs: HashMap::default(),
            }),
            stop: watch::channel(false).0,
        });
        let mut stopped = shared.stop.subscribe();
        let owner = Arc::downgrade(&shared);
        // cost: one listener task per server and one HTTP/1.1 task per live
        // connection, all on the existing current-thread hd-io runtime.
        handle().map_err(Error::Other)?.spawn(async move {
            loop {
                let accepted = match race(listener.accept(), changed(&mut stopped)).await {
                    Either::Left(Ok(accepted)) => accepted,
                    Either::Left(Err(_)) | Either::Right(()) => break,
                };
                let Some(shared) = owner.upgrade() else {
                    break;
                };
                let (stream, peer) = accepted;
                let connection = Arc::new(Connection {
                    kill: watch::channel(false).0,
                    jobs: Mutex::default(),
                });
                // cost: one task per live connection, released when its socket closes.
                tokio::spawn(connection_task(shared, connection, stream, peer));
            }
        });
        Ok(Self(shared))
    }
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.0.address
    }
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn active(&self) -> usize {
        lock(&self.0.state).jobs.len()
    }
    pub async fn accept(&self) -> Result<Option<WireIncoming>, Error> {
        let (send, receive) = oneshot::channel();
        let key = {
            let mut state = lock(&self.0.state);
            if state.stopping {
                return Ok(None);
            }
            if let Some((_, parked)) = state.ready.pop_front() {
                return parked.map(Some);
            }
            state.waiter += 1;
            let key = state.waiter;
            state.waiters.insert(key, send);
            key
        };
        let _waiting = Waiting {
            shared: Arc::downgrade(&self.0),
            key,
        };
        match receive.await {
            Ok(result) => result.map(Some),
            Err(_) => Ok(None),
        }
    }
    fn job(&self, id: RequestId) -> Result<Arc<Job>, Error> {
        if id.generation != self.0.generation {
            return Err(Error::Expired);
        }
        lock(&self.0.state)
            .jobs
            .get(&id.sequence)
            .cloned()
            .ok_or(Error::Expired)
    }
    pub async fn read(&self, id: RequestId, max: usize) -> Result<Vec<u8>, Error> {
        let job = self.job(id)?;
        let mut cancelled = job.cancel.subscribe();
        if cancelled.borrow().is_some() {
            return Err(Error::Expired);
        }
        let mut input = job
            .input
            .try_lock()
            .map_err(|_| Error::Other("concurrent request body read".into()))?;
        match race(input.read(max), changed(&mut cancelled)).await {
            Either::Left(result) => result.map(|bytes| bytes.to_vec()),
            Either::Right(()) => Err(Error::Expired),
        }
    }
    pub async fn cancelled(&self, id: RequestId) -> CancelReason {
        let Ok(job) = self.job(id) else {
            return CancelReason::Stopping;
        };
        let mut receiver = job.cancel.subscribe();
        loop {
            if let Some(reason) = *receiver.borrow_and_update() {
                return reason;
            }
            if receiver.changed().await.is_err() {
                return CancelReason::Stopping;
            }
        }
    }
    pub async fn respond(
        &self,
        id: RequestId,
        head: WireResponse,
        more: bool,
    ) -> Result<(), Error> {
        let job = self.job(id)?;
        let mut response = Response::new(Body::Empty);
        *response.status_mut() =
            StatusCode::from_u16(head.status).map_err(|error| Error::Other(error.to_string()))?;
        if !(200..=599).contains(&head.status) {
            return Err(Error::Other("invalid response status".into()));
        }
        response_headers(&mut response, head.headers)?;
        close_unread(&job, &mut response);
        let no_body = {
            let mut state = lock(&job.state);
            if state.cancelled.is_some() {
                return Err(Error::Expired);
            }
            if state.responded {
                return Err(Error::Other("duplicate response".into()));
            }
            state.no_body |= [204, 205, 304].contains(&head.status);
            let length = (!more && !state.no_body).then_some(head.body.len() as u64);
            // An empty whole body is never polled: it ends with its head.
            state.response_ended |= state.no_body || length == Some(0);
            let receiver = state.receiver.take().ok_or(Error::Expired)?;
            *response.body_mut() = Body::Stream(StreamBody {
                receiver,
                previous: None,
                job: Arc::downgrade(&job),
                ended: false,
                length,
            });
            state.responded = true;
            state.streaming = more;
            let sender = state.head.take().ok_or(Error::Expired)?;
            sender.send(response).map_err(|_| Error::Expired)?;
            state.no_body
        };
        job.stage.send_modify(|stage| stage.head = true);
        if !no_body && !head.body.is_empty() {
            send(&job, Bytes::from(head.body)).await?;
        }
        if !more {
            lock(&job.state).sender.take();
            arm(&job, self.0.limits.after, CancelReason::Stopping, false);
        }
        Ok(())
    }
    pub async fn write(&self, id: RequestId, bytes: Vec<u8>) -> Result<(), Error> {
        let job = self.job(id)?;
        {
            let state = lock(&job.state);
            if !state.responded || !state.streaming {
                return Err(Error::Other("response is not streaming".into()));
            }
            if state.no_body {
                return Ok(());
            }
        }
        send(&job, Bytes::from(bytes)).await
    }
    pub fn finish(&self, id: RequestId, end: RequestEnd) {
        let Ok(job) = self.job(id) else {
            return;
        };
        finish(&job, end);
    }
    pub fn stop(&self) {
        let parked = {
            let mut state = lock(&self.0.state);
            if state.stopping {
                return;
            }
            state.stopping = true;
            state.waiters.clear();
            std::mem::take(&mut state.ready)
        };
        // std-http.limits.stopping-answer: a request no handler took gets 503.
        for (job, _) in parked {
            cancel(&job, CancelReason::Stopping);
            finish(&job, RequestEnd::Abandoned);
        }
        self.0.stop.send_replace(true);
        let shared = Arc::downgrade(&self.0);
        let drain = self.0.limits.drain;
        if let Ok(runtime) = handle() {
            // cost: one drain timer per server; visits at most concurrency live jobs.
            runtime.spawn(async move {
                tokio::time::sleep(drain).await;
                if let Some(shared) = shared.upgrade() {
                    // cost: one pass over at most concurrency admitted jobs.
                    let jobs: Vec<_> = lock(&shared.state).jobs.values().cloned().collect();
                    for job in jobs {
                        cancel(&job, CancelReason::Stopping);
                    }
                }
            });
        }
    }
    pub fn close(&self) {
        self.stop();
        let jobs: Vec<_> = lock(&self.0.state).jobs.values().cloned().collect();
        for job in jobs {
            finish(&job, RequestEnd::Abandoned);
        }
    }
}

async fn connection_task(
    shared: Arc<Shared>,
    control: Arc<Connection>,
    mut stream: tokio::net::TcpStream,
    peer: SocketAddr,
) {
    let completed = serve(&shared, &control, &mut stream, peer).await;
    // cost: only jobs of this connection, each visited once on close.
    let jobs: Vec<_> = lock(&control.jobs)
        .values()
        .filter_map(Weak::upgrade)
        .collect();
    for job in jobs {
        if !lock(&job.state).response_ended {
            cancel(&job, CancelReason::Disconnected);
        }
    }
    if completed {
        linger(stream, &shared.limits).await;
    }
}

// Hyper flushes and shuts down writes before reporting even a pending
// parse error (h1::Dispatcher::poll_inner). Keep the read half alive like
// nginx's lingering close: dropping unread uploads can reset the connection
// and erase the response on Windows. Never delay a forced cancellation.
async fn linger(stream: tokio::net::TcpStream, limits: &Limits) {
    // Reuse the server's drain window and one header plus body allowance.
    // The scratch size controls read granularity only, not request size.
    const READ_BYTES: usize = 4096;
    let mut remaining = limits.headers.saturating_add(limits.body);
    let _ = tokio::time::timeout(limits.drain, async {
        // cost: at most remaining bytes, one absolute timer. Keep scratch
        // on the stack between awaits, out of every live connection future.
        while remaining > 0 && stream.readable().await.is_ok() {
            let mut buffer = [0; READ_BYTES];
            match stream.try_read(&mut buffer[..remaining.min(READ_BYTES)]) {
                Ok(0) => break,
                Ok(n) => remaining -= n,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        }
    })
    .await;
}

async fn serve(
    shared: &Arc<Shared>,
    control: &Arc<Connection>,
    stream: &mut tokio::net::TcpStream,
    peer: SocketAddr,
) -> bool {
    let mut stopped = shared.stop.subscribe();
    let mut killed = control.kill.subscribe();
    let service_shared = Arc::clone(shared);
    let service_control = Arc::clone(control);
    let mut builder = http1::Builder::new();
    // A field needs at least four bytes ("a:\r\n"); this derived count
    // adds no independent header-count limit. Hyper enforces exact bytes.
    builder
        .max_header_size(shared.limits.headers)
        .max_headers(shared.limits.headers / 4)
        .max_buf_size(shared.limits.headers.max(8192))
        .timer(TokioTimer::new());
    let connection = builder.serve_connection(
        TokioIo::new(stream),
        service_fn(move |request| {
            incoming(
                Arc::clone(&service_shared),
                Arc::clone(&service_control),
                request,
                peer,
            )
        }),
    );
    let mut connection = pin!(connection);
    if *stopped.borrow_and_update() {
        connection.as_mut().graceful_shutdown();
    }
    let ending = race(
        race(connection.as_mut(), changed(&mut stopped)),
        changed(&mut killed),
    )
    .await;
    match ending {
        Either::Left(Either::Left(_)) => true,
        Either::Left(Either::Right(())) => {
            connection.as_mut().graceful_shutdown();
            matches!(
                race(connection.as_mut(), changed(&mut killed)).await,
                Either::Left(_)
            )
        }
        Either::Right(()) => false,
    }
}
async fn incoming(
    shared: Arc<Shared>,
    connection: Arc<Connection>,
    request: Request<Incoming>,
    peer: SocketAddr,
) -> Result<Response<Body>, Infallible> {
    let admitted = Instant::now();
    let (head, response) = oneshot::channel();
    let (sender, receiver) = mpsc::channel(1);
    let (parts, body) = request.into_parts();
    let job = {
        let mut state = lock(&shared.state);
        // std-http.limits.admission: only `concurrency` unfinished requests
        // refuse one. A free slot admits even when no accept is waiting yet.
        if state.stopping || state.jobs.len() >= shared.limits.concurrency {
            let mut response = generic(StatusCode::SERVICE_UNAVAILABLE);
            if !body.is_end_stream() {
                response.headers_mut().insert(
                    hyper::header::CONNECTION,
                    hyper::header::HeaderValue::from_static("close"),
                );
            }
            return Ok(response);
        }
        state.sequence += 1;
        let id = RequestId {
            generation: shared.generation,
            sequence: state.sequence,
        };
        let job = Arc::new(Job {
            id,
            shared: Arc::downgrade(&shared),
            connection: Arc::clone(&connection),
            state: Mutex::new(JobState {
                head: Some(head),
                sender: Some(sender),
                receiver: Some(receiver),
                responded: false,
                response_ended: false,
                streaming: false,
                writing: false,
                no_body: parts.method == hyper::Method::HEAD,
                cancelled: None,
            }),
            input: AsyncMutex::new(Input {
                body,
                unread: Bytes::new(),
            }),
            cancel: watch::channel(None).0,
            stage: watch::channel(Stage::default()).0,
        });
        state.jobs.insert(id.sequence, Arc::clone(&job));
        job
    };
    lock(&connection.jobs).insert(job.id.sequence, Arc::downgrade(&job));
    arm(&job, shared.limits.deadline, CancelReason::Deadline, true);
    match initial(&job, parts, peer, admitted).await {
        Ok(request) => deliver(&shared, &job, Ok(request)),
        // No guest received an id, so no lease can acknowledge this job.
        Err(_) => finish(&job, RequestEnd::Abandoned),
    }
    Ok(response
        .await
        .unwrap_or_else(|_| generic(StatusCode::INTERNAL_SERVER_ERROR)))
}
/// Hands an admitted request to the longest-waiting accept, or parks it for
/// the next one.
// cost: tries each waiting accept at most once; the queue holds at most
// concurrency requests.
fn deliver(shared: &Shared, job: &Arc<Job>, mut request: Result<WireIncoming, Error>) {
    let mut state = lock(&shared.state);
    while let Some((_, waiter)) = state.waiters.pop_first() {
        match waiter.send(request) {
            Ok(()) => return,
            Err(returned) => request = returned,
        }
    }
    if !state.stopping {
        state.ready.push_back((Arc::clone(job), request));
        return;
    }
    drop(state);
    cancel(job, CancelReason::Stopping);
    finish(job, RequestEnd::Abandoned);
}
async fn initial(
    job: &Arc<Job>,
    parts: hyper::http::request::Parts,
    peer: SocketAddr,
    admitted: Instant,
) -> Result<WireIncoming, Error> {
    let shared = job.shared.upgrade().ok_or(Error::Expired)?;
    let mut body = Vec::new();
    let mut input = job.input.lock().await;
    let mut cancelled = job.cancel.subscribe();
    while body.len() < shared.limits.body {
        let bytes = match race(
            input.read(shared.limits.body - body.len()),
            changed(&mut cancelled),
        )
        .await
        {
            Either::Left(result) => result?,
            Either::Right(()) => return Err(Error::Expired),
        };
        if bytes.is_empty() {
            break;
        }
        body.extend_from_slice(&bytes);
    }
    let authority = parts
        .headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .map_or_else(|| shared.address.to_string(), str::to_owned);
    let url = if parts.uri.scheme().is_some() {
        parts.uri.to_string()
    } else {
        format!("http://{authority}{}", parts.uri)
    };
    Ok(WireIncoming {
        id: job.id,
        request: WireRequest {
            method: parts.method.to_string(),
            url,
            headers: parts
                .headers
                .iter()
                .map(|(name, value)| {
                    (
                        name.to_string(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect(),
            body,
        },
        more: input.more(),
        client_address: peer.ip().to_string(),
        budget: shared.limits.deadline.saturating_sub(admitted.elapsed()),
    })
}
fn response_headers(
    response: &mut Response<Body>,
    headers: Vec<(String, String)>,
) -> Result<(), Error> {
    let mut omitted: HashSet<String> = [
        "connection",
        "content-length",
        "transfer-encoding",
        "date",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "upgrade",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for (name, value) in &headers {
        if name.eq_ignore_ascii_case("connection") {
            omitted.extend(
                value
                    .split(',')
                    .map(|token| token.trim().to_ascii_lowercase()),
            );
        }
    }
    for (name, value) in headers {
        if omitted.contains(&name.to_ascii_lowercase()) {
            continue;
        }
        let name = hyper::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| Error::Other(error.to_string()))?;
        let value = hyper::header::HeaderValue::from_str(&value)
            .map_err(|error| Error::Other(error.to_string()))?;
        response.headers_mut().append(name, value);
    }
    Ok(())
}
struct Writing(Arc<Job>);
impl Drop for Writing {
    fn drop(&mut self) {
        lock(&self.0.state).writing = false;
    }
}
async fn send(job: &Arc<Job>, bytes: Bytes) -> Result<(), Error> {
    let sender = {
        let mut state = lock(&job.state);
        if state.cancelled.is_some() {
            return Err(Error::Expired);
        }
        if state.writing {
            return Err(Error::Other("concurrent response body write".into()));
        }
        let sender = state.sender.clone().ok_or(Error::Expired)?;
        state.writing = true;
        sender
    };
    let _writing = Writing(Arc::clone(job));
    let shared = job.shared.upgrade().ok_or(Error::Expired)?;
    let mut cancelled = job.cancel.subscribe();
    let work = async {
        let (sent, received) = oneshot::channel();
        sender
            .send(Chunk { data: bytes, sent })
            .await
            .map_err(|_| Error::Expired)?;
        received.await.map_err(|_| Error::Expired)
    };
    match tokio::time::timeout(shared.limits.deadline, race(work, changed(&mut cancelled))).await {
        Ok(Either::Left(result)) => result,
        Ok(Either::Right(())) => Err(Error::Expired),
        Err(_) => {
            cancel(job, CancelReason::Deadline);
            Err(Error::Expired)
        }
    }
}
fn arm(job: &Arc<Job>, duration: Duration, reason: CancelReason, until_head: bool) {
    let mut stage = job.stage.subscribe();
    let owned = Arc::downgrade(job);
    if let Ok(runtime) = handle() {
        // cost: one timer/watcher per request phase, woken only by head/finish.
        runtime.spawn(async move {
            let stopped = async {
                loop {
                    let current = *stage.borrow_and_update();
                    if current.finished || (until_head && current.head) {
                        break;
                    }
                    if stage.changed().await.is_err() {
                        break;
                    }
                }
            };
            if matches!(
                race(tokio::time::sleep(duration), stopped).await,
                Either::Left(())
            ) && let Some(job) = owned.upgrade()
            {
                cancel(&job, reason);
            }
        });
    }
}
fn cancel(job: &Arc<Job>, reason: CancelReason) {
    {
        let mut state = lock(&job.state);
        if state.cancelled.is_some() || job.stage.borrow().finished {
            return;
        }
        state.cancelled = Some(reason);
        if let Some(head) = state.head.take() {
            let status = if reason == CancelReason::Deadline {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            let mut response = generic(status);
            close_unread(job, &mut response);
            let _ = head.send(response);
        } else if !state.response_ended {
            job.connection.kill.send_replace(true);
        }
    }
    job.cancel.send_replace(Some(reason));
    let cleanup = job
        .shared
        .upgrade()
        .map_or(Duration::ZERO, |shared| shared.limits.cleanup);
    let owned = Arc::downgrade(job);
    if let Ok(runtime) = handle() {
        // cost: one cleanup timer per cancelled job; cancellation is idempotent.
        runtime.spawn(async move {
            tokio::time::sleep(cleanup).await;
            if let Some(job) = owned.upgrade() {
                finish(&job, RequestEnd::Abandoned);
            }
        });
    }
}
fn finish(job: &Arc<Job>, end: RequestEnd) {
    let Some(shared) = job.shared.upgrade() else {
        return;
    };
    if lock(&shared.state).jobs.remove(&job.id.sequence).is_none() {
        return;
    }
    lock(&job.connection.jobs).remove(&job.id.sequence);
    let mut state = lock(&job.state);
    state.sender.take();
    if end != RequestEnd::Completed && state.responded && !state.response_ended {
        job.connection.kill.send_replace(true);
    }
    if let Some(head) = state.head.take() {
        let _ = head.send(generic(StatusCode::INTERNAL_SERVER_ERROR));
    }
    job.stage.send_modify(|stage| stage.finished = true);
    job.cancel
        .send_replace(Some(state.cancelled.unwrap_or(CancelReason::Stopping)));
}
