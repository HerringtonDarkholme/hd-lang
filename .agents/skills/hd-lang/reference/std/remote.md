# Module `std.remote`

Call remote objects over a transport or run work in another program instance.

## Calling a remote object

A trait that extends `std.remote.Remote` can be called from another place.

1. Create a `std.remote.Home` with `std.remote.home` to serve objects in this program.
2. For HTTP, use `std.remote.http_handler` on the server and `std.remote.http_transport` on
   the client. Each frame travels in the body of an HTTP POST.
3. Call `std.remote.remote` to get a stub for the trait at the far end of a `std.remote.Transport`.

Each call crosses as one frame and returns `Result[T, E | CrossError]`.
`std.remote.CrossError` describes the failure and whether the call may have run.

## Running work elsewhere

Use `Workers.run!` to run a closure in another instance of the program.
Its captures and result move between instances and must implement `std.meta.Wire`.

A program run by `hd` gets real `std.remote.Workers`. In a test, install
`std.remote.LoopbackWorkers` to run in the same instance while still encoding
each crossing.

## Examples

```hd
use std.remote.{LoopbackWorkers, Workers}

let mut workers: *mut dyn Workers = box(LoopbackWorkers {})
n := 20
assert_equal(workers.run!(fn() -> i32: n + 1), .Ok(21))
```

## `Session`

```hd
pub struct Session:
    pub id: string
```

Who a call comes from, as the home verified it.


## `Rooted`

```hd
pub struct Rooted[S]:
    pub root: S
    pub session: Session
```

What a request factory returns: a root object and the session of its caller.


## `Refused`

```hd
pub struct Refused:
    pub reason: string
```

Why a home turned a caller away before any call; the caller sees a 403 over HTTP.


## `Home`

```hd
pub struct Home[S, C]:
    # private fields omitted
```

The objects one domain serves, and the factory that gives each incoming call record `C` a root and a session.

Build one with `std.remote.home` or `std.remote.per_request`, and serve it with `std.remote.http_handler`.


## `LoopbackWorkers`

```hd
pub struct LoopbackWorkers
```

Workers that answer in this instance, for tests.

Each crossing still encodes its captures, finds its closure by number and
decodes its result, so a capture that is not `std.meta.Wire` fails here as it would in
production.


- `impl Workers for LoopbackWorkers`

## `CrossError`

```hd
@error
pub enum CrossError:
    @error("unreachable")
    Unreachable
    @error("no answer")
    Unknown
    @error("another build")
    OtherBuild
    @error("not served here")
    WrongHome
```

How one crossing failed.

`Unreachable` means the call never left. `Unknown` means it left and no usable
answer came, so it may have run: retry only when the call is safe to repeat.
`OtherBuild` means the destination runs another build and refused. `WrongHome`
means the object is not served there.


### `CrossError.Unreachable`

```hd
@error("unreachable")
Unreachable
```

The call never left.

### `CrossError.Unknown`

```hd
@error("no answer")
Unknown
```

It left and no answer came, or the answer does not decode; it may have run.

### `CrossError.OtherBuild`

```hd
@error("another build")
OtherBuild
```

The destination runs another build and refused.

### `CrossError.WrongHome`

```hd
@error("not served here")
WrongHome
```

The call named an object its destination does not serve.

- `impl Display for CrossError`
- `impl Error for CrossError`
- `impl Debug for CrossError` (derived)
- `impl Eq for CrossError` (derived)

## `Reply`

```hd
pub enum Reply:
    Ran(payload: List[u8])
    Refused(error: CrossError)
```

Every answer a home sends, before any application payload: `Ran` with the encoded result, or `std.remote.Refused`.


### `Reply.Ran`

```hd
Ran(payload: List[u8])
```

The call ran: an encoded `Result[V, E]`.

### `Reply.Refused`

```hd
Refused(error: CrossError)
```

It did not run.

## `Remote`

```hd
pub trait Remote
```

A marker for interface traits whose methods another place may run.

Every type has it; a trait that extends it is a remote trait. Its methods are
`!` functions that return `Result[T, E | CrossError]`.


## `Transport`

```hd
pub trait Transport:
    fn call!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Carries call frames to one home.

Use `std.remote.http_transport` for HTTP; write your own to carry frames over another
channel.


### `Transport.call`

```hd
fn call!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Sends one call frame and returns the encoded reply.

## `Call`

```hd
pub trait Call[A < Wire, T < Wire, E < Wire] < Remote:
    fn call!(&mut self, arg: A) -> Result[T, E | CrossError]
```

One served function, such as a server action, called with `call!`.

The result is `Result[T, E | CrossError]`: `E` is the function's own error.


## `Workers`

```hd
@host
pub trait Workers:
    fn send!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Separate instances of this program's module that run closures in another memory.

Each crossing moves the closure's captures and result across, so both are
`std.meta.Wire`. The host supplies the workers; in a test, use `std.remote.LoopbackWorkers`. Call
`dyn.run` on a `*mut dyn Workers`.


### `Workers.send`

```hd
fn send!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Sends one crossing's frame to a worker and returns its encoded reply.

## `WorkerPort`

```hd
@host
pub trait WorkerPort:
    fn next(&mut self) -> List[u8]?
    fn reply(&mut self, frame: List[u8]) -> void
```

A worker instance's side of its host: the frames its parent sends, and their replies.

Only `std.remote.worker_serve` uses it.


### `WorkerPort.next`

```hd
fn next(&mut self) -> List[u8]?
```

Waits for the next frame, or `.None` once the parent sends no more.

### `WorkerPort.reply`

```hd
fn reply(&mut self, frame: List[u8]) -> void
```

Sends the reply to the frame `std.remote.WorkerPort.next` gave.

## `per_request`

```hd
pub fn per_request[
    S < 'static,
    C < 'static,
    F < Fn(&C) -> Suspend[Result[Rooted[S], Refused]] & 'static,
](make: F) -> *mut Home[S, C] $ Random + Clock
```

Returns a home that builds a root and a session for each incoming call with `make`.

Use it for a server, so a root can hold its verified caller; return `.Err` of
`std.remote.Refused` to turn a caller away. `make` captures no local reference. The home
needs `std.random.Random` and `std.time.Clock` to issue and expire object tokens.

### Examples

```hd
use std.http.Request
use std.random.{Random, SeededRandom}
use std.remote.{CrossError, Home, Refused, Remote, Rooted, Session, http_handler, per_request}
use std.time.{Clock, ManualClock, Timestamp}
use std.url.Url

trait Greeter < Remote:
    fn greet!(&mut self) -> Result[string, string | CrossError]

struct Hello:
    user: string

impl Greeter for Hello:
    fn greet!(&mut self) -> Result[string, string]:
        .Ok("hello ${self.user}")

# Each call's root greets the caller its request names, and a request
# with no credentials is refused before any call runs.
clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
let server: *mut Home[Hello, Request] = $.with(Random=SeededRandom::new(7), Clock=clock):
    per_request(fn!(request: &Request) -> Result[Rooted[Hello], Refused]:
        match request.header(.Authorization):
            .Some(user) => .Ok(Rooted { root: Hello { user }, session: Session { id: user } })
            .None => .Err(Refused { reason: "no credentials" })
    )
anonymous := Request::post(Url::parse("https://home.test/rpc").unwrap())
assert_equal(http_handler!(anonymous, &mut *server).status.code(), 403)
```

## `home`

```hd
pub fn home[S < Copy & 'static, C < 'static](
    root: S,
    session: Session,
) -> *mut Home[S, C] $ Random + Clock
```

Returns a home with one root and one caller session, for a worker.

Each call gets a copy of `root`, so state that must outlive a call sits
behind a box.

### Examples

```hd
use std.http.{Http, HttpError, Request, Response}
use std.random.{Random, SeededRandom}
use std.remote.{CrossError, Home, Remote, Session, home, http_handler, http_transport, remote}
use std.time.{Clock, ManualClock, Timestamp}
use std.url.Url

trait Counter < Remote:
    fn bump!(&mut self) -> Result[i32, string | CrossError]

struct Count:
    value: i32

impl Counter for Count:
    fn bump!(&mut self) -> Result[i32, string]:
        self.value += 1
        .Ok(self.value)

struct Gateway:
    server: *mut Home[Count, Request]

impl Http for Gateway:
    fn send!(&mut self, request: &Request, redirects: usize) -> Result[Response, HttpError]:
        .Ok(http_handler!((*request).clone(), &mut *self.server))

fn demo!() -> void:
    random := SeededRandom::new(7)
    clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
    let server: *mut Home[Count, Request] = $.with(Random=random, Clock=clock):
        home(Count { value: 40 }, Session { id: "caller" })
    let transport = $.with(Http=box(Gateway { server })):
        http_transport(Url::parse("https://home.test/rpc").expect("URL"))
    let mut counter = remote::[Counter](transport)
    assert_equal(counter.bump!().expect("call"), 41)

demo!()
```

## `action`

```hd
pub fn action[
    A < Wire & 'static,
    T < Wire & 'static,
    E < Wire & 'static,
    F < Fn(A) -> Suspend[Result[T, E]] & 'static,
](code: F) -> *mut dyn Call[A, T, E]
```

Serves `code` as a remote object of this domain's home, and returns it as a
`std.remote.Call`.

Only a reference to it leaves, so its captures need not be `std.meta.Wire`.

### Examples

```hd
use std.remote.{Call, action}

fn run_action!() -> void:
    let mut double: *mut dyn Call[i32, i32, string] = action(fn!(arg: i32) -> Result[i32, string]:
        if arg < 0: .Err("negative") else: .Ok(arg * 2)
    )
    assert_equal(double.call!(21), .Ok(42))
    assert_equal(double.call!(-1), .Err(._0("negative")))

run_action!()
```

## `http_transport`

```hd
pub fn http_transport(url: Url) -> *mut dyn Transport $ Http
```

Returns a transport that posts each frame to `url` through `std.http.Http`.

A failure before the request leaves is `Unreachable`; a later failure is
`Unknown`. A 403 is `WrongHome`.


## `http_handler`

```hd
pub fn http_handler![S](request: Request, home: &mut Home[S, Request]) -> Response
```

Answers one HTTP request for `home`, as a server's handler.

A caller its factory refuses gets a 403, a body that cannot be read a 400, and
every other request a 200 whose body is the encoded reply. Call it from your
server's route for the path that carries frames.


## `worker_answer`

```hd
pub fn worker_answer(frame: List[u8]) -> List[u8]
```

Answers one crossing's frame in this instance, and returns the encoded reply.

It refuses another build with `OtherBuild`, and a frame that names no closure
of this build with `WrongHome`. A worker's host calls it; programs rarely do.


## `worker_serve`

```hd
pub fn worker_serve() -> void $ WorkerPort
```

A worker instance's root: answers each frame its parent sends, in order, until there are none.

The host runs it from the export `hd.worker`.


## `step_run`

```hd
pub fn step_run![T < Wire, $ R](name: string, code: fn!() -> T + Wire $ R) -> T $ R
```

Runs `code`, the step named `name`, in a new instance of the program that the host starts for it, and returns its result.

Call `std.durable.step_do!` instead; it uses this where the host runs steps
in their own instances.


## `step_serve`

```hd
pub fn step_serve![$ R]() -> void $ WorkerPort + R
```

A step instance's root: runs the frame its parent gives and replies with the encoded result.

The host runs it from the export `hd.step`.


## `step_running_key`

```hd
pub fn step_running_key() -> string
```

Returns the key of the step this instance runs, or an empty string outside one.

Call `std.durable.step_key` instead.


## `remote`

```hd
pub fn remote[T < Remote](transport: *mut dyn Transport) -> *mut T
```

Returns the root object at the far end of `transport`, as a stub of the remote trait `T`.

Calling a method sends one frame. Name the trait: `remote::[Counter](transport)`.


## `handle_call`

```hd
pub fn handle_call![S, C](
    home: &mut Home[S, C],
    rooted: &mut Rooted[S],
    frame: List[u8],
) -> List[u8]
```

Answers one call frame for a home whose root type is `S`, and returns the encoded reply.

`std.remote.http_handler` calls it; use it directly to serve over another transport.
