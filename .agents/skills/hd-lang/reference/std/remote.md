# Module `std.remote`

Execution boundaries: homes, served functions, workers, and the HTTP adapters.

- [`Remote`](#Remote): A marker for interface traits whose methods another target may run.
- [`CrossError`](#CrossError): How one crossing failed.
- [`Transport`](#Transport): Carries call frames to one home.
- [`Session`](#Session): Who a call comes from, as the home verified it.
- [`Rooted`](#Rooted): What a request factory returns: a root and the session of its caller.
- [`Refused`](#Refused): Why a home turned a caller away before any call.
- [`Reply`](#Reply): Every answer a home sends, before any application payload.
- [`Home`](#Home): The objects one domain serves, and the request factory that gives each incoming call record `C` a root and a session.
- [`per_request`](#per_request): A home that builds a root and a session for each incoming call record, as a server does, so a root can hold its verified caller.
- [`home`](#home): A home with one root and one peer, as a worker has.
- [`Call`](#Call): One served function, such as a server action.
- [`action`](#action): Serves `code` as a remote object of this domain's home.
- [`http_transport`](#http_transport): A transport that posts each frame to `url` through `Http`.
- [`http_handler`](#http_handler): Answers one HTTP request for `home`, as a server's handler: a caller its factory refuses is a 403, a body that cannot be read a 400, and every other request a 200 whose body is an encoded `Reply`.
- [`Workers`](#Workers): Separate instances of this program's module: each crossing runs a closure in another memory, so its captures and its result are `Wire`.
- [`worker_answer`](#worker_answer): Answers one crossing's frame in this instance: an encoded `Reply` that holds the closure's encoded result, or refuses another build (`OtherBuild`) and a frame naming no closure of this build or whose captures do not decode (`WrongHome`).
- [`WorkerPort`](#WorkerPort): A worker instance's side of its host: the frames its parent sends, and their replies.
- [`worker_serve`](#worker_serve): A worker instance's root, which its host runs from the export `hd.worker`: answers each frame its parent sends, in order.
- [`LoopbackWorkers`](#LoopbackWorkers): Workers that answer in this instance, for tests: each crossing still encodes its captures, finds its closure by number and decodes its result.
- [`step_run`](#step_run): Runs `code`, the step named `name`, in a new step instance, another instance of this program that the host starts for it, and returns its result.
- [`step_serve`](#step_serve): A step instance's root, which its host runs from the export `hd.step` after `hd.init`: runs the frame `next` gives, and replies with an encoded `Reply` that holds the closure's encoded result, as `worker_answer` does.
- [`step_running_key`](#step_running_key): The key of the step this instance runs, as its host gave it: empty outside a step instance, or where the host gives none.
- [`remote`](#remote): Returns the root object at the far end of `transport`, as a stub of the remote trait `T`.
- [`handle_call`](#handle_call): Answers one call frame for a home whose root type is `S`, and returns an encoded `Reply`.

<a id="Remote"></a>
## `Remote`

```hd
pub trait Remote < ?Copy
```

A marker for interface traits whose methods another target may run.
Every type has it; a trait that extends it is a remote trait.
See [module.remote.std](spec/lang/10-modules.md#r-module.remote.std).

<a id="CrossError"></a>
## `CrossError`

```hd
pub enum CrossError:
    Unreachable
    Unknown
    OtherBuild
    WrongHome
```

How one crossing failed.
See [module.cross.decl](spec/lang/10-modules.md#r-module.cross.decl).

<a id="CrossError.Unreachable"></a>
### `CrossError.Unreachable`

```hd
Unreachable
```

The call never left.

<a id="CrossError.Unknown"></a>
### `CrossError.Unknown`

```hd
Unknown
```

It left and no answer came, or the answer does not decode; it may have run.

<a id="CrossError.OtherBuild"></a>
### `CrossError.OtherBuild`

```hd
OtherBuild
```

The destination runs another build and refused.

<a id="CrossError.WrongHome"></a>
### `CrossError.WrongHome`

```hd
WrongHome
```

The call named an object its destination does not serve.

<a id="Transport"></a>
## `Transport`

```hd
pub trait Transport < ?Copy:
    fn call!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Carries call frames to one home.
See [module.remote.items](spec/lang/10-modules.md#r-module.remote.items).

<a id="Transport.call"></a>
### `Transport.call`

```hd
fn call!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Sends one call frame and returns the encoded reply.

<a id="Session"></a>
## `Session`

```hd
pub struct Session:
    pub id: string
```

Who a call comes from, as the home verified it.

<a id="Rooted"></a>
## `Rooted`

```hd
pub struct Rooted[S]:
    pub root: S
    pub session: Session
```

What a request factory returns: a root and the session of its caller.

<a id="Refused"></a>
## `Refused`

```hd
pub struct Refused:
    pub reason: string
```

Why a home turned a caller away before any call.

<a id="Reply"></a>
## `Reply`

```hd
pub enum Reply:
    Ran(payload: List[u8])
    Refused(error: CrossError)
```

Every answer a home sends, before any application payload.

<a id="Reply.Ran"></a>
### `Reply.Ran`

```hd
Ran(payload: List[u8])
```

The call ran: an encoded `Result[V, E]`.

<a id="Reply.Refused"></a>
### `Reply.Refused`

```hd
Refused(error: CrossError)
```

It did not run.

<a id="Home"></a>
## `Home`

```hd
pub struct Home[S, C < ?Copy]:
    # private fields omitted
```

The objects one domain serves, and the request factory that gives each
incoming call record `C` a root and a session.
See [module.remote.items](spec/lang/10-modules.md#r-module.remote.items).

<a id="per_request"></a>
## `per_request`

```hd
pub fn per_request[
    S < 'static,
    C < ?Copy & 'static,
    F < Fn(&C) -> Suspend[Result[Rooted[S], Refused]] & 'static,
](make: F) -> *mut Home[S, C] $ Random + Clock
```

A home that builds a root and a session for each incoming call record,
as a server does, so a root can hold its verified caller. The home
outlives the call, so `make` captures no local reference. It draws the
tokens of the objects it serves from `Random`, and times their leases
by `Clock`.
See [std-remote.home.per-request](spec/std/remote.md#r-std-remote.home.per-request).

<a id="home"></a>
## `home`

```hd
pub fn home[S < Copy & 'static, C < ?Copy & 'static](
    root: S,
    session: Session,
) -> *mut Home[S, C] $ Random + Clock
```

A home with one root and one peer, as a worker has. Each call gets a
copy of `root`, so state that outlives a call sits behind a box.
See [std-remote.home.fixed](spec/std/remote.md#r-std-remote.home.fixed).

<a id="Call"></a>
## `Call`

```hd
pub trait Call[A < Wire, T < Wire, E < Wire] < Remote:
    fn call!(&mut self, arg: A) -> Result[T, E | CrossError]
```

One served function, such as a server action.
See [std-remote.action.call](spec/std/remote.md#r-std-remote.action.call).

<a id="action"></a>
## `action`

```hd
pub fn action[
    A < Wire & 'static,
    T < Wire & 'static,
    E < Wire & 'static,
    F < Fn(A) -> Suspend[Result[T, E]] & 'static,
](code: F) -> *mut dyn Call[A, T, E]
```

Serves `code` as a remote object of this domain's home. Only a
reference to it leaves, so its captures need not be `Wire`; they hold
no local reference, since the object outlives the call.
See [std-remote.action.closure](spec/std/remote.md#r-std-remote.action.closure).

<a id="http_transport"></a>
## `http_transport`

```hd
pub fn http_transport(url: Url) -> *mut dyn Transport $ Http
```

A transport that posts each frame to `url` through `Http`.
See [std-remote.http.transport](spec/std/remote.md#r-std-remote.http.transport).

<a id="http_handler"></a>
## `http_handler`

```hd
pub fn http_handler![S](request: Request, home: &mut Home[S, Request]) -> Response
```

Answers one HTTP request for `home`, as a server's handler: a caller its
factory refuses is a 403, a body that cannot be read a 400, and every
other request a 200 whose body is an encoded `Reply`.
See [std-remote.http.handler](spec/std/remote.md#r-std-remote.http.handler).

<a id="Workers"></a>
## `Workers`

```hd
pub trait Workers < ?Copy:
    fn send!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Separate instances of this program's module: each crossing runs a
closure in another memory, so its captures and its result are `Wire`.
The host supplies one, whose workers run `worker_serve`;
`LoopbackWorkers` answers in this instance.
See [std-remote.workers.trait](spec/std/remote.md#r-std-remote.workers.trait).

<a id="Workers.send"></a>
### `Workers.send`

```hd
fn send!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]
```

Sends one crossing's frame to a worker and returns its encoded reply.

<a id="worker_answer"></a>
## `worker_answer`

```hd
pub fn worker_answer(frame: List[u8]) -> List[u8]
```

Answers one crossing's frame in this instance: an encoded `Reply` that
holds the closure's encoded result, or refuses another build
(`OtherBuild`) and a frame naming no closure of this build or whose
captures do not decode (`WrongHome`). A worker's host calls it.
See [std-remote.workers.answer](spec/std/remote.md#r-std-remote.workers.answer).

<a id="WorkerPort"></a>
## `WorkerPort`

```hd
pub trait WorkerPort < ?Copy:
    fn next(&mut self) -> List[u8]?
    fn reply(&mut self, frame: List[u8]) -> void
```

A worker instance's side of its host: the frames its parent sends,
and their replies. Only `worker_serve` uses it.
See [std-remote.workers.port](spec/std/remote.md#r-std-remote.workers.port).

<a id="WorkerPort.next"></a>
### `WorkerPort.next`

```hd
fn next(&mut self) -> List[u8]?
```

Waits for the next frame, or `.None` once the parent sends no more.

<a id="WorkerPort.reply"></a>
### `WorkerPort.reply`

```hd
fn reply(&mut self, frame: List[u8]) -> void
```

Sends the reply to the frame `next` gave.

<a id="worker_serve"></a>
## `worker_serve`

```hd
pub fn worker_serve() -> void $ WorkerPort
```

A worker instance's root, which its host runs from the export
`hd.worker`: answers each frame its parent sends, in order.
See [std-remote.workers.serve](spec/std/remote.md#r-std-remote.workers.serve).

<a id="LoopbackWorkers"></a>
## `LoopbackWorkers`

```hd
pub struct LoopbackWorkers
```

Workers that answer in this instance, for tests: each crossing still
encodes its captures, finds its closure by number and decodes its
result.
See [std-remote.workers.loopback](spec/std/remote.md#r-std-remote.workers.loopback).

<a id="step_run"></a>
## `step_run`

```hd
pub fn step_run![T < ?Copy & Wire, $ R](name: string, code: fn!() -> T + Wire $ R) -> T $ R
```

Runs `code`, the step named `name`, in a new step instance, another
instance of this program that the host starts for it, and returns its
result. The captures
cross as a worker crossing's do, the instance's host providers serve
its row, and it may suspend. `std.durable.step_do!` calls it where the
host runs steps in step instances.
See [std-remote.steps.run.named](spec/std/remote.md#r-std-remote.steps.run.named).

<a id="step_serve"></a>
## `step_serve`

```hd
pub fn step_serve![$ R]() -> void $ WorkerPort + R
```

A step instance's root, which its host runs from the export `hd.step`
after `hd.init`: runs the frame `next` gives, and replies with an
encoded `Reply` that holds the closure's encoded result, as
`worker_answer` does. The host's providers of the entry point's row
serve `R`.
See [std-remote.steps.serve](spec/std/remote.md#r-std-remote.steps.serve).

<a id="step_running_key"></a>
## `step_running_key`

```hd
pub fn step_running_key() -> string
```

The key of the step this instance runs, as its host gave it: empty
outside a step instance, or where the host gives none.
`std.durable.step_key` reads it.
See [std-remote.steps.key](spec/std/remote.md#r-std-remote.steps.key).

<a id="remote"></a>
## `remote`

```hd
pub fn remote[T < Remote](transport: *mut dyn Transport) -> *mut T
```

Returns the root object at the far end of `transport`, as a stub of the
remote trait `T`.
See [module.remote.builtin.remote](spec/lang/10-modules.md#r-module.remote.builtin.remote).

<a id="handle_call"></a>
## `handle_call`

```hd
pub fn handle_call![S, C < ?Copy](
    home: &mut Home[S, C],
    rooted: &mut Rooted[S],
    frame: List[u8],
) -> List[u8]
```

Answers one call frame for a home whose root type is `S`, and returns
an encoded `Reply`.
See [module.remote.handle-call](spec/lang/10-modules.md#r-module.remote.handle-call).

Reference: [std.remote](spec/std/remote.md)
