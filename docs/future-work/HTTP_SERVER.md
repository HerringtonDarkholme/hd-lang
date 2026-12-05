# The Built-In HTTP Server

Status: built through phase 7, 2026-12-05, including hd-server-sdk.
The owner's decisions of 2026-12-05 are implemented in
[`std.http`](../../lib/std/http.hd) and both hosts. The authoritative API,
rules and checked examples are in [spec/std/http.md](../../spec/std/http.md);
listen addresses and grants are in [Server Address](../../spec/cli/command-line.md#server-address).
The SDK migration is merged in [PR #2](https://github.com/HerringtonDarkholme/hd-server-sdk/pull/2)
and [PR #3](https://github.com/HerringtonDarkholme/hd-server-sdk/pull/3), following its
[design record](https://github.com/HerringtonDarkholme/hd-server-sdk/blob/main/docs/SERVER_APPLICATIONS.md).

## The Proposal

`std.http` provides `serve!`, which runs a handler for every request until the
host stops. Node and Wasmtime provide the server, so `hd run` serves on
either engine. Shared state is an effect provided in `main`. Request context
is the `RequestInfo` effect, which `serve!` provides per request. A `Body` can
be a pipe that the response streams. hd-server-sdk keeps its Vercel and
Cloudflare adapters, implementing std's `WireServer`; its duplicated
server code is deleted.

```text
use std.http.{HttpServer, Request, Response, serve}

fn hello!(_request: Request) -> Response:
    Response::status(.Ok).set_text("hello")

pub fn main!() -> void $ HttpServer:
    serve!(hello).expect("server")
```

With the default grant, `hd run` serves on `127.0.0.1:8080` until Ctrl-C
or SIGTERM. The SDK supplies the Vercel and Cloudflare deployment adapters.
Complete checked examples now live beside the rules in the
[HTTP chapter](../../spec/std/http.md#serving), and the implementation is
[`lib/std/http.hd`](../../lib/std/http.hd). The excerpts below link to those
complete examples.

## Owner Decisions

Owner, 2026-12-05:

1. Wasmtime's HTTP: `hyper` with HTTP/1.1 only. HTTP/2 comes with TLS,
   as in Go, where it is negotiated during the TLS handshake.
2. TLS: none at first; a proxy terminates it.
3. Routing: later; a `match` routes today.
4. Handlers return `Response` only.

The handler row `$ R + RequestInfo` is accepted with the design.

## Problems It Solves

| Program | Before the std server | Built std server |
| --- | --- | --- |
| a JSON API run with `hd run` | needs hd-server-sdk, its host trait grant and Node: Wasmtime refuses a package host trait with no C provider | `serve!(todos)` on either engine (`run_todos!`) |
| state shared by requests | `serve!(4, box(state), handle)` with `&mut S`; the deployed copy has another state that the type hides | `$ Store`: memory locally, KV when deployed, a fake in tests (`MemoryStore`) |
| server-sent events, a large download | none: bodies are whole `List[u8]` capped at 1 MiB | `Body::pipe` written by `wait_until` work (`events!`, `download!`) |
| an upload larger than 1 MiB | 413 before the handler | `request.body.reader()` streams it (`checksum!`) |
| a test of a handler | an hd fake of the SDK's wire trait, 40 lines | `ScriptedServer`: `send`, `serve!`, `responses` |

## How It Works

| Item | For |
| --- | --- |
| `serve![$ R](handler: fn!(Request) -> Response $ R + RequestInfo)` | the loop, with row `$ R + HttpServer` |
| `RequestInfo` | `client_address()`, `deadline()`, `wait_until(work)` |
| `HttpServer`, `ServerLimits` | the capability; `with_limits` derives a configured provider |
| `ScriptedServer` | the fake: queued requests in, whole responses out |
| `Body::pipe`, `BodySink`, `Body.reader()`, `BodyReader` | streamed bodies, out and in |

**The handler row.** `serve!` provides `RequestInfo` around each call, so
`main` provides only `R`. A handler with a smaller row still matches the
[declared handler type](../../spec/std/http.md#r-std-http.serve.decl).

**State is an effect.** The JSON API names `$ Store`; `main` installs one.
The [complete example](../../spec/std/http.md#state-as-an-effect) includes
both routes, the memory provider and its test:

```text
fn todos!(request: Request) -> Response $ Store + Console + RequestInfo:
    let segments: List[string] = request.url.path.split("/").collect()
    match (request.method, segments.get(1), segments.get(2)):
        (.Get, .Some("todos"), .Some(id)) =>
            match $.use(Store).get!(id):
                .Some(todo) => Response::status(.Ok).set_json(todo)
                .None => Response::status(.NotFound)
        _ => Response::status(.NotFound)   # POST /todos: see the complete example

pub fn run_todos!() -> Result[void, ServerError] $ HttpServer + Console:
    server := $.use(HttpServer).with_limits(ServerLimits { concurrency: 16 })
    $.with(Store=box(MemoryStore {}), HttpServer=server):
        serve!(todos)
```

Requests interleave only at `!` calls, so each `Store` call is atomic in one
instance; a read, a wait and a write are not.

**Streaming out.** A suspension binds its providers when it is made
([`req.bind.construction`](../../spec/lang/11-requirements-and-suspension.md#r-req.bind.construction)),
so the handler makes the producer and hands it to `wait_until`. This is the
Workers idiom of a `TransformStream` written under `ctx.waitUntil`.
The [streaming example](../../spec/std/http.md#streamed-bodies) includes the
producer and a test of the finished body:

```text
fn events!(request: Request) -> Response $ Clock + RequestInfo:
    let (sink, body) = Body::pipe(16)
    $.use(RequestInfo).wait_until(ticks(sink, 60))   # ticks! writes, sleeps, closes
    Response { status: .Ok, body: body }.set_header(.ContentType, "text/event-stream")
```

A pipe ends when its sink closes or every `wait_until` work has ended, so a
forgotten `close` never hangs a client. `write!` waits while `capacity`
chunks are unsent. `bytes()` on an unfinished pipe is `BodyError.Streamed`.

**Streaming in.** The host reads up to `limits.body` (1 MiB) before the
handler. Past that, `bytes`, `text`, `json` and `form` return the new
`BodyError.TooLarge(limit)`, and `reader()` streams the whole upload. The
[upload and download example](../../spec/std/http.md#streamed-bodies) hashes
an upload and feeds a download from a file.

**Testing.** `ScriptedServer` admits queued requests in order and stops
when the queue is empty, so `serve!` returns. This excerpt is from the
[state-and-test example](../../spec/std/http.md#state-as-an-effect):

```text
it("creates a todo, then reads it back"):
    server := ScriptedServer::new()
    server.send(post("/todos", "{\"title\":\"milk\"}"), client_address=.Some("203.0.113.7"))
    server.send(Request::get(Url::parse("http://localhost/todos/1").expect("fixture URL")))
    $.with(HttpServer=server, Store=box(MemoryStore {}), Console=MemoryConsole::new()):
        assert(serve!(todos).is_ok(), reason="the queue ends, so the server stops")
    assert_equal(server.responses()[0].status.code(), 201, reason="created")
```

**The host contract.** `serve!` runs `limits.concurrency` worker loops with
`map_join!`, as the SDK does now. A worker accepts a request, runs the
handler under `apply!(timeout(deadline, cleanup))` raced against
`cancelled!(id)`, responds while `wait_until` work runs, and calls `finish`
once. Underneath, `WireServer` is a `@host` trait over wire messages, as
`WireHttp` is for the client: `start!`, `accept!`, `read!`, `respond!`,
`write!`, `cancelled!`, `finish` ([Appendix E](#appendix-e-details)). A
private hd adapter makes it an `HttpServer`, as `host_provider` does for `Http`.

| Host | Provides `WireServer` with |
| --- | --- |
| Wasmtime (`hd run`) | [Rust provider](../../crates/hd_run_wasmtime/src/server/mod.rs), on the current-thread tokio runtime, with hyper HTTP/1.1 |
| Node (`--engine node`) | [`node:http` binding](../../host/node-server.ts) over the [server engine](../../host/server.ts) |
| Vercel (SDK) | the SDK's Node function and its supervisor: one request per worker |
| Cloudflare (SDK) | the SDK's Fetch adapter: eight per isolate, `ctx.waitUntil`, `scoped` handles |

**Limits.** The host enforces each one, and each is a stdlib-tier rule:

| Limit | Default | When it bites |
| --- | --- | --- |
| `concurrency` | 64 (Cloudflare 8, Vercel 1 per worker) | a request arriving while this many are unfinished gets 503 with `Retry-After: 1`; one under the limit waits for `accept!` |
| `deadline` | 20 s | the handler is cancelled and the client gets 504; a body `write!` stalled this long fails |
| `cleanup` | 100 ms | a cancelled handler's cleanup is abandoned |
| `after` | 30 s | `wait_until` work still running this long after the last byte is cancelled |
| `drain` | 10 s | on SIGTERM, admitted requests still running are cancelled with `Stopping` |
| `body` | 1 MiB | whole-body readers return `TooLarge` |
| `headers` | 64 KiB | the client gets 431 before the handler |

The built rules are [admission](../../spec/std/http.md#r-std-http.limits.admission),
[request deadlines](../../spec/std/http.md#r-std-http.serve.deadline), and
[whole-body limits](../../spec/std/http.md#r-std-http.body.too-large). Other
checked examples show [remaining request time](../../spec/std/http.md#a-request-deadline)
and [a provider that adds an access log](../../spec/std/http.md#wrapping-a-provider).

## Cost

These are the design-time probes and estimates from 2026-12-05.

Apple M3 Max, load about 5, three runs each. Sizes: a scratch probe in
hd's `dist` profile over the same tokio. Throughput: `ab -k -c 16`, hello.

| Component | Lines | Dependencies | Size or time |
| --- | --- | --- | --- |
| std: `serve!`, lease, adapter, fake, pipes | about 450 hd | none | zero for a program that does not serve |
| Node provider | about 550 TS moved from the SDK | `node:http` | `node:http` alone: 67,000 req/s |
| Wasmtime provider, `hyper` HTTP/1.1 (recommended) | about 350 Rust | `hyper`, `http-body`, `http-body-util`, `httpdate`, `atomic-waker` | +275 KB (+0.6% of `hd`'s 43 MB); 131,000 to 164,000 req/s native |
| Wasmtime provider, hand-written HTTP/1.1 | about 800 Rust | none (`httparse` is already linked) | +17 KB; 122,000 to 124,000 req/s native |
| SDK | deletes `src/server.hd` (133), `providers/node.ts` (407), `tests/serve.hd` (455) | none | |

Per request, `serve!` makes three waiting host calls and one plain one. An
hd probe with two per request (`read!`, `write!` over `std.net`) serves
98,000 to 104,000 req/s on Wasmtime: a few microseconds over native. On Node it serves 9,100 to 10,200: Node's waiting host
call costs ten times `node:http` itself, a perf ticket of its own. Memory
is at most `concurrency × body`, 64 MiB at the defaults.

## Appendix A. Stress Test

| Case (real shape) | What happens | Design answer |
| --- | --- | --- |
| Hono CRUD on Workers: `app.get("/todos/:id")`, `c.json(todo)` | `todos!` with a `match` and `$ Store` | works; routing is Question 3 |
| Go SSE with `http.Flusher` in a `for` loop | needs the producer in `wait_until`: two lines more than Go | works; Appendix C says why not a callback body |
| axum upload hashed as it arrives (`BodyStream`) | `reader()` plus `Sha256` as a `Write` sink | works (`checksum!`) |
| Express `res.sendFile` | the file opens with `using!` inside the work, so it closes when the work ends | works (`download!`) |
| Workers `ctx.waitUntil(logHit())` | `wait_until(audit(...))` | works; bounded by `after` |
| Go `r.Context()` cancelling an upstream call on disconnect | `cancelled!` wins the race; the handler's `send!` is cancelled with it | works, as the SDK today |
| a client sends 1 GiB and the handler ignores it | the host reads 1 MiB and closes the connection after the response | defined; no unbounded read |
| a client reads an SSE stream never | `write!` waits; after `deadline` it fails and the request ends `Failed` | **found**: needed a write bound; reuses `deadline`, no new knob |
| a pipe with no writer at all | no `wait_until` work, so the body ends at once | defined; no hang |
| `wait_until` work that calls `wait_until` | the new work joins the same set | bounded by `after` |
| a handler panics | the instance is gone; in-flight requests get 500 and `hd run` exits non-zero | **differs from Go**, which recovers per request; hd has no `catch_panic` ([`flow.panic.def`](../../spec/lang/06-control-flow.md#r-flow.panic.def)); a process manager restarts it |
| a handler loops on the CPU | the Wasmtime provider sets an epoch deadline at `deadline`, which traps as a panic does | Node cannot preempt; Vercel's supervisor replaces the worker |
| a read, a wait, a write of one counter | lost update, as with the SDK's `&mut S` (its `shared-state` control) | documented; a store offers an atomic update |
| `Content-Length` and `Transfer-Encoding` together | `Transfer-Encoding` frames the body and the connection closes after the response, RFC 9112 §6.3 (hyper's behaviour) | the host's parser rule |
| HEAD, 204 or 304 with a body | the host drops the body | host rule, as the SDK maps it |
| two `Set-Cookie` values | kept apart | [`std-http.headers.cookies-separate`](../../spec/std/http.md#r-std-http.headers.cookies-separate) |
| SIGTERM with two requests running | admission closes, both finish within `drain` | kept from the SDK, now bounded |

## Appendix B. Prior Art

**Fetch handler (WinterTC: Cloudflare Workers, Deno, Bun, Hono).**

```js
export default {
  async fetch(request, env, ctx) {
    const { readable, writable } = new TransformStream();
    ctx.waitUntil(writeEvents(writable));   // runs on after the return
    return new Response(readable, { headers: { "content-type": "text/event-stream" } });
  },
};
```

One function from request to response, and the platform owns the listener
([Workers context](https://developers.cloudflare.com/workers/runtime-apis/context/),
[Deno.serve](https://docs.deno.com/api/deno/~/Deno.serve),
[Bun.serve](https://bun.sh/docs/api/http), [Hono](https://hono.dev/docs/api/context)).
hd takes the shape, `waitUntil`, and the pipe idiom. It rejects passing
`env` and `ctx` as arguments: they are effects.

**wasi:http incoming-handler.**

```wit
interface incoming-handler {
  handle: func(request: incoming-request, response-out: response-outparam);
}
```

The host owns the connection and calls an export per request
([handler.wit](https://github.com/WebAssembly/wasi-http/blob/main/wit/handler.wit)).
hd keeps an ordinary `main!` instead (#806) and pulls requests with
`accept!`, so state outlives a request without host-owned instances.

**Go net/http.**

```go
srv := &http.Server{Addr: ":8080", ReadTimeout: 5 * time.Second, Handler: mux}
mux.HandleFunc("GET /todos/{id}", func(w http.ResponseWriter, r *http.Request) {
    r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
    json.NewEncoder(w).Encode(todos[r.PathValue("id")])
})
go srv.ListenAndServe()
srv.Shutdown(ctx)   // drain
```

Settings live on the server value; `Shutdown` drains; bodies are readers
the handler bounds ([net/http](https://pkg.go.dev/net/http)). hd takes
settings on the provider, drain then cancel, and streaming bodies. It
differs on panics: Go's server recovers them per request.

**axum and hyper.**

```rust
let app = Router::new()
    .route("/todos/:id", get(show))
    .layer(DefaultBodyLimit::max(1 << 20));
async fn show(Path(id): Path<String>, State(db): State<Db>) -> Result<Json<Todo>, ApiError> { .. }
```

Buffering extractors stop at a body limit and answer 413; the raw body
streams without one
([DefaultBodyLimit](https://docs.rs/axum/latest/axum/extract/struct.DefaultBodyLimit.html)).
Handlers return anything that is
[`IntoResponse`](https://docs.rs/axum/latest/axum/response/trait.IntoResponse.html).
hd takes the limit split. `IntoResponse` is Question 4; `State` is an effect.

**Node http.**

```js
http.createServer((req, res) => {
  if (!res.write(chunk)) res.once("drain", next);   // backpressure
  res.end();
}).listen(8080);
```

The callback API, with backpressure on `write`
([node:http](https://nodejs.org/api/http.html)). The Node provider is built
on it; `BodySink.write!` waits for `drain`.

## Appendix C. Alternatives Considered

- **A body made from a callback, `Body::stream(fn!(sink))`.** A function
  value's row is part of its type, and `Body` has no row parameter. The
  producer could not sleep or reach `Store` without passing providers by
  hand. A suspension binds them when made, so the pipe and `wait_until` need
  no new rule.
- **`Body::from_reader(*mut dyn Read)`.** `Read.read!` has the empty row, so
  the same problem; a file download is a pipe fed by a copy loop.
- **HTTP/1.1 in hd over `std.net`.** Both hosts already serve TCP, and one
  hd parser gives parity. But keep-alive connections outnumber requests, and
  a fixed set of loops leaves idle connections holding slots. Connection
  handling is transport, which the hosts own.
- **Limits in `hd.toml`, a `[server]` table.** A new CLI-tier table and host
  plumbing. Settings on the provider follow the accepted transport settings
  of the client (#950), and tests can set them.
- **One trait, as in the SDK.** Tests would then build wire messages; the
  `Http` and `WireHttp` split keeps tests typed and the host trait small.
- **413 from the host when a body is too long.** The host cannot know which
  handler streams an upload; axum leaves it to the reader as well.

## Appendix D. Today In hd

This comparison records the SDK before phases 1–7. The historical API
below has been replaced by std and the migrated deployment adapters.

- hd-server-sdk's `serve!(workers, state, handler)` ran `workers` loops
  with `map_join!` over its `@host HttpServer` (`accept!`, `respond!`,
  `cancelled!`, `finish`, `client`, `clock`, `console`). It enforced 504 at
  20 s, 100 ms cleanup, 413 over 1 MiB, 503 with `Retry-After` when busy,
  and a SIGTERM drain.
- Its Node provider was `node:http` on `127.0.0.1:$HD_SERVER_PORT`. Wasmtime
  refuses a package host trait with no C provider
  ([`cli.host.package.native-cli-choice`](../../spec/cli/command-line.md#r-cli.host.package.native-cli-choice)),
  so those SDK servers ran only on Node.
- Before this work, `std.http` already had whole read-once bodies and
  public wire conversions for the SDK
  ([`std-http.wire.response-to`](../../spec/std/http.md#r-std-http.wire.response-to)).
- `std.net` listens and accepts on both hosts; the probe in Cost runs on it.
- #806 decided an application is an ordinary `main!` with no handler entry;
  #266 built the Vercel and Cloudflare adapters on it.

**Built in std and hd's hosts:** `serve!`, the lease and timeout logic,
pipes, `WireServer`, and the Node and Wasmtime providers. Their behavior is
in the [HTTP chapter](../../spec/std/http.md#serving).

**Phase 7, built in the SDK:** `Deployment` tasks, `packaging/`, the Fetch
mapping, Cloudflare's lease dispatcher, and the Vercel function and
supervisor are retained. The adapters implement `WireServer`, and the
SDK's duplicated server code is deleted. The combined migration passes
193 JavaScript tests and five hd tests on each engine with released
hd-lang v0.0.9; packaged platform tests do not establish hosted deployment
acceptance.

**Migration from the SDK API**, recorded in [BREAKING.md](../../BREAKING.md):
`serve!` loses `workers` and `state`; `BodyError` gains `TooLarge` and
`Streamed`; a long body reaches the handler instead of 413; `finish` takes
`RequestEnd` instead of `abandoned: bool`; the drain gets a bound.

## Appendix E. Details

The host contract, `WireServer`, method by method:

| Method | Does |
| --- | --- |
| `start!(limits) -> Result[ServerLimits, ServerError]` | listens; returns the limits in force, lowered by the platform |
| `accept!() -> Result[WireIncoming?, ServerError]` | the next admitted request; `.None` once a stop begins |
| `read!(id, max)`, `write!(id, chunk)` | request body chunks; response body chunks, waiting on backpressure |
| `respond!(id, head, more)` | the status, headers and first bytes; `more` says chunks follow |
| `cancelled!(id) -> CancelReason` | `Disconnected`, `Deadline` or `Stopping` |
| `finish(id, end)` | releases the lease; `Failed` cuts a streamed body short |
| `client`, `clock`, `console` `(id)` | request-scoped providers, when `scoped` is set (Cloudflare) |

- **Host ABI parity:** both providers use the
  [HTTP conformance cases](../../spec/conformance/std/http/). The
  [wire contract example](../../spec/std/http.md#wire-server-contract) includes
  the adapter round-trip and disconnect checks.
- **Suspension and cancellation:** the SDK's race and `Lease` disposable
  move unchanged; `finish` runs once, after cleanup or abandonment.
- **Hop-by-hop headers and framing:** the host owns `Content-Length`,
  `Transfer-Encoding`, `Connection` and `Date`; `respond!` drops any the
  handler set.
- **Grants and address:** `HttpServer = true` listens on `127.0.0.1` and
  `HD_SERVER_PORT` (8080), as the SDK does; a scoped grant lists the
  addresses allowed, `HttpServer = ["0.0.0.0:8080"]`. Deploy adapters ignore
  it: the platform owns ingress.
- **Client address:** the peer address on Node and Wasmtime; Cloudflare
  fills it from `CF-Connecting-IP`, Vercel from `x-forwarded-for`.
- **WebSocket, later:** a `Response` that carries an upgrade value instead
  of a body. `respond!` hands its connection to the value, as
  `Deno.upgradeWebSocket` and hyper's upgrade do. The handler signature
  stays.
- **Client streaming, later:** `Http.send!` may return a pipe body too.
- **Checked examples:** the [HTTP chapter](../../spec/std/http.md) contains
  the complete examples, checked against real std and indexed in
  [examples.tsv](../../spec/conformance/examples.tsv). The excerpts in this
  record are explanatory; historical alternatives are marked hypothetical.
- **Phases 1–6 are built:** (1) `RequestInfo`,
  `ServerLimits` and `serve!` over the SDK's loop, with `ScriptedServer`;
  (2) pipes and readers, with backpressure tests; (3) `WireServer` and its hd
  adapter; (4) the Node provider moved from the SDK; (5) the Wasmtime
  provider; (6) grants and `hd run`. **Phase 7 is built:** the SDK adapters
  implement `WireServer` and its duplicated server code is deleted.

## Questions For The Owner

All four questions were decided on 2026-12-05 in Owner Decisions above.
The alternatives remain as design context.

### 1. Wasmtime's HTTP: `hyper` or hand-written

The Node provider uses `node:http`; Wasmtime needs its own HTTP. The choice
sets how much protocol code hd maintains, and what a proxied deployment
trusts for request framing.

- **A. `hyper` 1.x, HTTP/1.1 only.** About 350 lines; +275 KB and five
  crates: `hyper`, `http-body`, `http-body-util`, `httpdate`,
  `atomic-waker` (`http`, `httparse` and tokio are already linked).
  Its framing rules have years of request-smuggling fixes behind them, and
  smuggling is a proxy-to-backend attack: the deployment this design
  targets.
- **B. Hand-written HTTP/1.1 over `httparse`.** About 800 lines; +17 KB, no
  new crate. Keep-alive, pipelining, chunked both ways, limits and timeouts
  are hd's code to keep correct.
- **C. `hyper` with HTTP/1.1 and 2.** +775 KB and ten crates. Browsers use
  HTTP/2 only over TLS, which Question 2 leaves out, so it serves little now.

**Recommendation:** A. Turning on HTTP/2 later is one feature flag.

```text
pub fn main!() -> void $ HttpServer:
    _ := serve!(hello)   # the same on every option; only the host differs
```

### 2. TLS

- **A. None at first.** Vercel, Cloudflare and any reverse proxy terminate
  TLS and speak HTTP/1.1 to the program. The repo plans no direct TLS
  streams ([README](README.md#what-remains)).
- **B. Built in.** A certificate setting on the provider, rustls on
  Wasmtime, `node:https` on Node; deploy adapters ignore it.

**Recommendation:** A. Add B as a provider setting if users run without a
proxy.

```text
server := $.use(HttpServer).with_limits(ServerLimits {})
_ := server.tls(certificate, key)   # B only; hypothetical API
```

### 3. Routing

- **A. In std now:** a `Router` of method and path patterns that is itself
  a handler, with `request.param("id")`, as Go 1.22's `ServeMux`.
- **B. Later.** A `match` on the method and path segments routes today.

**Recommendation:** B. Shared rules settle the core first, and the core is
open. A router would also need one row for all its handlers, a question of
its own.

```text
router := Router::new().get("/todos/{id}", show).post("/todos", create)   # A; hypothetical API
match (request.method, segments.get(1), segments.get(2)):                 # B; works today
    (.Get, .Some("todos"), .Some(id)) => show!(id)
    _ => Response::status(.NotFound)
```

### 4. Handler errors

- **A. Also accept `Result[Response, E]`**, where `E` implements a new
  `IntoResponse`, as axum does. `?` then works in handlers, and
  `BodyError.TooLarge` could answer 413 by itself. `serve!` gains a type
  parameter and a trait.
- **B. `Response` only**, as decided. A handler that wants `?` wraps an
  inner function in one `match`.

**Recommendation:** B. It keeps one signature and one mechanism; A can be
added later without breaking B's handlers.

```text
fn create!(request: Request) -> Result[Response, ApiError] $ Store:
    input := request.json::[NewTodo]()?
    .Ok(Response::status(.Created).set_json(save!(input)))

_ := serve!(create)   # A: ApiError implements IntoResponse; hypothetical API

fn handle!(request: Request) -> Response $ Store:   # B: one match
    match create!(request):
        .Ok(response) => response
        .Err(error) => error.response()
```
