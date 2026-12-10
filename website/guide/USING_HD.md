# Using hd

hd compiles to a WebAssembly module, and the module reaches the world only
through the capabilities its signatures name. That makes it a good fit for
code you embed, code you don't trust, and code that waits.

This page covers four uses. Plugins, sandboxes and serializable closures
work today. Resumable workflows are partly built: the pause points and
replay rule exist; durable storage and a resuming runner do not.

## As a plugin: your application runs hd code

A host application loads an hd module, supplies the capabilities it needs,
and runs it. The host stays in control of what the plugin can reach.

**How the plugin and the host meet.** A package declares the host API as an
ordinary trait marked `@host`, and the plugin calls it like any other trait.
The host implements that trait as a *provider*:

- **On Node,** the provider is a JavaScript module the package names in its
  `hd.toml`. Generated glue handles the Wasm ABI, so the provider exports
  plain methods.
- **On Wasmtime,** `hd build --engine wasmtime` writes the module and a
  generated Rust companion beside it:

  ```sh
  hd build --engine wasmtime
  # main.wasm       the plugin
  # main.host.rs    one Rust trait per host interface, with its codecs
  ```

  Your application implements those Rust traits and registers them when it
  instantiates the module, through `hd_run_wasmtime::native`.

**What the host controls.**

- **Two keys.** A provider runs only when the host registered it *and* the
  application's manifest consents to its trait. Registering a provider grants
  the plugin nothing by itself.
- **Checked before it starts.** The host's registrations are checked against
  the module's contract (identity, method schemas, suspension, codecs)
  before the module links. A mismatch refuses to start and names the trait.
- **No dynamic loading by Rust providers.** The host passes its Rust
  providers in by value. The one library hd loads itself is a C provider
  a package's `[host]` table names, from its `native/<target-triple>/`
  folder.
- **Waiting calls.** A host method can answer at once or return a pending
  call. Aborting a call or closing the instance runs its abort hook at most
  once, and a late answer is ignored.

The [server SDK](https://github.com/HerringtonDarkholme/hd-server-sdk) is a complete example:
the host owns the HTTP listener and hands each request to the hd
application, which answers through `std.http` values.

**Planned.** Today the host runs the module's entry point and the plugin
calls back through host traits. A host calling arbitrary exported hd
functions directly is not designed yet.

[Host Traits](HOST_TRAITS.md) walks through a JavaScript provider and a C
provider for one trait, step by step.

The rules are in [Native Package Providers](../../spec/cli/command-line.md#native-package-providers)
and [package host traits](../../spec/lang/10-modules.md#package-host-traits).

## As a sandbox: run code you didn't write

Every effect a function can have is in its signature, after `$`: printing is
`Console`, reading files is `FsRead`, the network is `Net`. Code an agent
generates can't reach anything its signature doesn't name, and you can see
what it asks for before you run it.

This program reads a file:

```hd
use std.fs.{FsRead, read_text}
use std.path.Path

fn count_lines!(path: string) -> usize $ FsRead:
    match read_text!(Path(path)):
        .Ok(text) => text.lines().count()
        .Err(_) => 0

pub fn main!() -> void $ Console + FsRead:
    println("${count_lines!("hd.toml")} lines")
```

Its package grants only `Console`:

```toml
[package]
name = "sandboxed"

[capabilities]
Console = true
```

So `hd run` refuses before any code runs:

```text
error: src/main.hd:9:24: missing-capability: `main` requires `FsRead` in `$ Console + FsRead`, but `[capabilities]` in hd.toml does not list it
    fix: list the missing capabilities in hd.toml
```

Adding `FsRead = true` grants it, and the program prints its count.

What keeps the sandbox closed:

- **Capabilities are explicit.** A grant names one of `Console`,
  `ConsoleInput`, `Args`, `Env`, `Clock`, `Random`, `FsRead`, `FsWrite`,
  `Process`, `Http`, `Net` or `Sys`. Anything else is a manifest error.
- **Refusal comes first.** A missing capability stops the run before the
  module starts, not halfway through.
- **WebAssembly isolation.** The module has its own linear memory, and it
  reaches the host only through the capabilities it was granted. On Wasmtime
  it runs in process; on Node it runs on V8.
- **Fakes for tests.** Each standard capability has a fake, so a test can fix
  the clock, the random source or the files a program sees.

## As a workflow: steps that can resume

A function that waits ends in `!`, and so does every call that waits. Each
`!` call is a point where the computation can pause and continue later:

```hd
use std.time.{Clock, ms, sleep}

fn fetch_order!(id: i32) -> string $ Clock:
    sleep!(1ms)
    "order ${id}"

fn charge!(order: string) -> string $ Clock:
    sleep!(1ms)
    "charged ${order}"

pub fn main!() -> void $ Clock + Console:
    order := fetch_order!(42)
    println(charge!(order))
```

It prints `charged order 42`.

Suspension compiles to a state machine. Every pause point is visible in
the source, every effect is a capability, and a run given the same inputs
in the same order reproduces the same instance
([`req.determinism.replay`](../../spec/lang/11-requirements-and-suspension.md)).

### Durable runs

A durable run records every host call its program makes, so a run that
stops early resumes where it stopped instead of starting over:

```sh
hd --durable order.hd       # prints the run's id, then runs
# ... Ctrl-C, a crash, kill -9 or the time limit stops it
hd resume                   # continues the run that stopped last
hd resume ID                # continues one run
hd resume --list            # lists the runs: id, program, start, status, rows
hd resume --cancel ID       # ends a stopped run without running it
```

`hd run --durable [NAME]` starts a package's executable the same way, and
`--format json` gives the id and the list as JSON lines. Durable runs need
the Wasmtime engine
([Durable Runs](../../spec/cli/command-line.md#durable-runs)).

**What a run keeps.** Each run is a directory under `.hd/runs/` of the
package. It holds the compiled module, the grant, the arguments, the
working directory, the time limit and the identities of the package's host
providers. `hd resume` runs that copy, so an edit or an `hd` upgrade
applies to new runs, and a resume never meets code its record did not come
from. The journal holds each call's request and result, such as HTTP
bodies and file contents. On Unix the directory is readable only by you
(mode 0700, its files 0600). `hd clean` keeps it.

**What a resume does.**

- A call with a recorded result returns that result without reaching the
  host. Its effect, such as a printed line or a sent request, does not
  repeat.
- A call recorded without its result, because the run stopped while it was
  in flight, is made again: at least once. A checked file operation, such
  as `rename!` or `append_text!`, looks at its paths first and returns its
  original result when its effect is already there.
- Past the recorded calls, the program runs live.
- A program that makes another call than its record has at that point is
  refused, and the record stays as it was.

**Steps.** `@step` makes every call of a `!` function one step, and
`std.durable.step_do!` runs a block as one. A step's result is recorded
once; a resume returns it without running the step. A step that stopped
before it finished runs again from its start:

```hd
use std.durable.{step, step_key}
use std.time.{Clock, ms, sleep}

@step
fn charge!(cents: u32) -> string $ Clock:
    sleep!(ms(1))
    # The same key on every attempt, so a payment API can deduplicate.
    key := step_key().unwrap_or("local")
    "${key} charged ${cents}"

pub fn main!() -> void $ Clock + Console:
    println(charge!(1200))
```

A step function's parameters and result are `Wire`, and its step is named
by its path, here `order.charge`. `hd lint` warns about a step called
inside another step.

In a durable run, a step runs in an instance of its own, on a thread of its
own. It starts from the program's initial globals, its changes to a global
`box` stay in its instance, and a `$.with` provider it uses ends the run
with `durable-unsupported`. Outside
a durable run it runs in place, so tests keep their fakes.
`hd test --durable` runs each step in its own instance, as a durable run
does, to catch those differences. A step inside a step panics with
`nested step` in a durable run
([std.durable](../../spec/std/durable.md)).

**Limits.**

- A call in flight when the run stopped may run twice. An HTTP `POST` or
  `PATCH` without an idempotency key repeats. Make such a call inside a
  step, and send a key built from `step_key()`, which stays the same on
  every attempt of that step.
- The last line printed before a stop may print again.
- A socket, file or child process opened before the stop is closed after
  a resume: its next use fails, with `NetError.Closed` for a socket and an
  `Other` error that says what was lost for a file or a child. Inside a
  step, the step runs again and opens it again.
- Outside a step, starting a thread or a worker, or listening as a server,
  ends the run with `durable-unsupported`. Inside a step they work.
- `sleep!` keeps its wall-clock deadline, so the time a run was stopped
  counts toward it. The time limit counts only time spent running after a
  resume's replay.
- A file write is synced before it is recorded, so it survives power loss.
  On Windows a new or renamed file's name may not.
- `hd resume --cancel` does not run the program's cleanup.

Durable runs are single-machine. A workflow host that suspends sleeping
runs, injects idempotency keys and takes outside signals is not built; the
requirements are in
[Use Scenarios](../../docs/use-scenarios.md#durable-workflows-and-recovery).

## Serializable closures

A serializable closure is code you can send somewhere else and run there,
with the values it captured. Three uses motivate it:

- **As RPC.** Call a method of the service that holds the data, rather than
  pulling the data back to the caller; only the call's arguments travel.
- **As a thread.** Run a closure on another thread, with the type checker
  making sure what it captured is safe to move.
- **As a worker script.** Ship a closure to a worker, such as a browser Web
  Worker or an edge function, as its program.

A closure written for a crossing parameter,
`fn!() -> T + Wire` or `+ Send`, copies or moves what it captures
([Crossing Closures](../../spec/lang/07-functions.md#crossing-closures)).
`std.thread` runs one on another thread ([spec](../../spec/std/thread.md)),
and a service another target calls is a `Remote` trait in `std.remote`
([spec](../../spec/std/remote.md),
[Execution Domains](../../spec/lang/10-modules.md#execution-domains)).
A durable store of closures run later is not built.
