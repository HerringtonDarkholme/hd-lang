# Module `std.remote`

Call remote objects over a transport or run work in another program instance.

std.remote.Remote  pub trait Remote  A marker for interface traits whose methods another place may run.
std.remote.CrossError  pub enum CrossError  How one crossing failed.
std.remote.Transport  pub trait Transport  Carries call frames to one home.
std.remote.Session  pub struct Session  Who a call comes from, as the home verified it.
std.remote.Rooted  pub struct Rooted[S]  What a request factory returns: a root object and the session of its caller.
std.remote.Refused  pub struct Refused  Why a home turned a caller away before any call; the caller sees a 403 over HTTP.
std.remote.Reply  pub enum Reply  Every answer a home sends, before any application payload: `Ran` with the encoded result, or `std.remote.Refused`.
std.remote.Home  pub struct Home[S, C]  The objects one domain serves, and the factory that gives each incoming call record `C` a root and a session.
std.remote.per_request  pub fn per_request[ S < 'static, C < 'static, F < Fn(&C) -> Suspend[Result[Rooted[S], Refused]] & 'static, ](make: F) -> *mut Home[S, C] $ Random + Clock  Returns a home that builds a root and a session for each incoming call with `make`.
std.remote.home  pub fn home[S < Copy & 'static, C < 'static]( root: S, session: Session, ) -> *mut Home[S, C] $ Random + Clock  Returns a home with one root and one caller session, for a worker.
std.remote.Call  pub trait Call[A < Wire, T < Wire, E < Wire] < Remote  One served function, such as a server action, called with `call!`.
std.remote.action  pub fn action[ A < Wire & 'static, T < Wire & 'static, E < Wire & 'static, F < Fn(A) -> Suspend[Result[T, E]] & 'static, ](code: F) -> *mut dyn Call[A, T, E]  Serves `code` as a remote object of this domain's home, and returns it as a `std.remote.Call`.
std.remote.http_transport  pub fn http_transport(url: Url) -> *mut dyn Transport $ Http  Returns a transport that posts each frame to `url` through `Http`.
std.remote.http_handler  pub fn http_handler![S](request: Request, home: &mut Home[S, Request]) -> Response  Answers one HTTP request for `home`, as a server's handler.
std.remote.Workers  pub trait Workers  Separate instances of this program's module that run closures in another memory.
std.remote.worker_answer  pub fn worker_answer(frame: List[u8]) -> List[u8]  Answers one crossing's frame in this instance, and returns the encoded reply.
std.remote.WorkerPort  pub trait WorkerPort  A worker instance's side of its host: the frames its parent sends, and their replies.
std.remote.worker_serve  pub fn worker_serve() -> void $ WorkerPort  A worker instance's root: answers each frame its parent sends, in order, until there are none.
std.remote.LoopbackWorkers  pub struct LoopbackWorkers  Workers that answer in this instance, for tests.
std.remote.step_run  pub fn step_run![T < Wire, $ R](name: string, code: fn!() -> T + Wire $ R) -> T $ R  Runs `code`, the step named `name`, in a new instance of the program that the host starts for it, and returns its result.
std.remote.step_serve  pub fn step_serve![$ R]() -> void $ WorkerPort + R  A step instance's root: runs the frame its parent gives and replies with the encoded result.
std.remote.step_running_key  pub fn step_running_key() -> string  Returns the key of the step this instance runs, or an empty string outside one.
std.remote.remote  pub fn remote[T < Remote](transport: *mut dyn Transport) -> *mut T  Returns the root object at the far end of `transport`, as a stub of the remote trait `T`.
std.remote.handle_call  pub fn handle_call![S, C]( home: &mut Home[S, C], rooted: &mut Rooted[S], frame: List[u8], ) -> List[u8]  Answers one call frame for a home whose root type is `S`, and returns the encoded reply.
