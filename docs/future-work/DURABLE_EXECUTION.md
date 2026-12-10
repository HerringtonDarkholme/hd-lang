# Durable Execution

Domain: runtime, host and CLI.
Built in #2961–#2970.

## The Proposal

A program that uses only std's host capabilities becomes a durable
workflow, with no code change. hd records every result its host import
dispatch returns; durable execution keeps that journal on disk. A resume
replays the whole journal and then continues live. Only work that was in
flight at the crash is repaired:
- an operation in progress is started again under its original identity;
- a timer is set again for its saved deadline;
- a resource that was still open fails with its domain's existing error.

A completed call is never made again. `@step` on a function, or a
`step_do!("name"):` block, groups calls into one step: a completed step's
result is recorded once, and a resume returns it without running it again.

- **Tier 1, make it work.** `hd --durable FILE`, `hd run --durable` and `hd resume` keep an
  append-only file journal on one machine. `std.durable` adds `@step`
  and `step_do!`. The one compiler change rewrites an `@step`
  function's body into a `step_do!`.
- **Tier 2, production.** An hd workflow host keeps the same journal
  contract in a database. It adds checkpoints at safe points, suspended
  runs that use no memory, and injected providers for timers, HTTP
  idempotency and signals.

```hd
pub fn main!() -> Result[void, OrderError] $ Console + Http + Clock:
    _ := post!("charge", "order 42")? # completed: never sent again
    sleep!(h(24)) # the deadline is saved; a resume waits only the time left
    _ := post!("remind", "order 42")?
    println("order 42 done")
    .Ok(())
```

```hd
# A payment is two requests that repeat together; the step records the receipt.
@step
fn charge!(order: string, cents: i64) -> Result[Receipt, string] $ Http:
    intent := post!("intents", "$order $cents", "create")?
    _ := post!("intents/$intent/confirm", "", "confirm")?
    .Ok(Receipt { id: intent, cents: cents })

# Part of a function as a step: one per model turn.
for turn in 0..10:
    answer := step_do!("turn $turn"):
        post!("model", context)
```

```text
$ hd --durable order.hd
durable run 7f3a2c...; continue it with `hd resume 7f3a2c...`
^C                                   # or kill -9; see "Guarantees" for power loss
$ hd resume 7f3a2c...                # replays the charge from the journal,
order 42 done                        # waits the hours left, then reminds
```

## Decisions

Every host call is recorded by default, and a block can be a step as
well as a whole function.

1. `@step` marks a whole function as a step; `step_do!("name"):` makes a block one. Two names, because a decorator is a function call (`@step` calls `step()`), so one name cannot serve both.
2. Outside a step, a completed, recorded call is never sent again. A call in flight at the crash is recovered per call, not per method: the replay engine's `decide` reads its recorded request and chooses (below). Tier 1's engine sends it again (at least once). Resume never rewinds.
2a. A crash inside a step reruns the whole step from its start, under the same step key: "inner calls will not be resumed, when user uses step, it always retry from that step". This is what Vercel and Cloudflare do. Applied in [`cli.resume.step.again`](../../spec/cli/command-line.md#r-cli.resume.step.again) and [`std-durable.step-key.stable`](../../spec/std/durable.md#r-std-durable.step-key.stable).
2b. The step body is a `Wire` crossing closure (`body: fn!() -> T + Wire`). No new rule: the checker already rejects a capture written inside it ([`fn.crossing.no-write`](../../spec/lang/07-functions.md#r-fn.crossing.no-write), `crossing-capture-written`) and a captured `box` (`*mut T` is not `Wire`), and the closure shares no cell with its scope ([`fn.crossing.mode`](../../spec/lang/07-functions.md#r-fn.crossing.mode)).
3. A resource open across a crash outside any step (socket, stream, child) fails on its next use with its domain's existing error, `IoError.Closed`. Not `Interrupted`: std's readers retry that one (`read_to_end`, `read_exact`, `Bytes::next`, `BufReader::read_until`), so a lost socket would loop forever. Inside a step, the step reruns and reopens it.
4. Durable time counts the time spent crashed, as Vercel, Cloudflare, Temporal, DBOS and Restate do. Timers keep their wall-clock deadline, and `monotonic()` never goes backwards across a resume. Applied in [`cli.resume.time.monotonic`](../../spec/cli/command-line.md#r-cli.resume.time.monotonic) and [`cli.resume.time-limit.live`](../../spec/cli/command-line.md#r-cli.resume.time-limit.live).
5. Under `--durable`, `Fs` syncs file data, and the directory for a new or renamed file, before acknowledging a write, so a journaled write survives power loss. Applied in [`cli.durable.fs.sync`](../../spec/cli/command-line.md#r-cli.durable.fs.sync). Limit on Windows: directory entries are not synced, since Windows opens no directory for `FlushFileBuffers` without backup semantics; a new or renamed name relies on NTFS's metadata journal, as SQLite's `winSync` does, so it may be lost to power loss where the file's bytes are not.
6. Package providers (`@host`, JS or C) are journaled like std's host calls, inside or outside a step, with no annotation. Threads, workers and server `listen` start runtime structures rather than make one call, so they are allowed inside a step and refused outside one: a step reruns as a whole and records only its `Wire` result.
7. Each run is pinned to its program bytes; `hd resume` runs the pinned copy, and edits apply to new runs. The run also records its journal format, host ABI and provider identities, and any hd that serves those can resume it, so an hd upgrade does not strand a sleeping run. Vercel, void.cloud, Restate and Temporal's Pinned mode do the same.
8. `hd --durable FILE [-- ARGS]` and `hd run --durable [NAME]` start a run and print its id; Ctrl-C leaves it resumable; `hd resume [ID]` continues the most recent stopped run or the given one; `hd resume --list` lists the runs; `hd resume --cancel ID` ends one; `--format json` gives JSON lines. Applied in [Durable Runs](../../spec/cli/command-line.md#durable-runs).
9. **Parked:** where tier 2 runs (hd's own host, or a Temporal or Restate adapter) is asked again only when durable hd is a business ("ask this until this is a business"). Appendix C keeps the comparison.
10. Outside a durable run, a step runs in place, so tests keep their `$.with` fakes. In a durable run it runs in its own instance (owner: "approve"). Applied in [`std-durable.step-do.in-place`](../../spec/std/durable.md#r-std-durable.step-do.in-place), [`std-durable.step-do.isolated`](../../spec/std/durable.md#r-std-durable.step-do.isolated) and [`cli.durable.step`](../../spec/cli/command-line.md#r-cli.durable.step). `hd test` catches none of the four differences between the two:
    - In place, a step may use a `$.with` provider. In a durable run, the run ends with `durable-unsupported`.
    - In place, the caller sees the step's changes to a provider or a global `box`. In a durable run, they stay in the step's instance.
    - In place, a step sees the globals its caller set, such as a logger configured in `main`. In a durable run, it starts from the program's initial globals, since a worker runs `hd.init` before it serves a frame ([`std-remote.workers.serve`](../../spec/std/remote.md#r-std-remote.workers.serve)).
    - In place, a worker the step started outlives it, so a returned remote reference works. In a durable run, calls through it return `CrossError`.
11. `hd test --durable` runs each step in its own instance, as a durable run does, so tests catch the four differences in decision 10. It reuses the step instance and needs no journal. Applied in [`cli.test.durable`](../../spec/cli/command-line.md#r-cli.test.durable).
12. In a durable run, a step started inside a running step panics; in place it runs as plain code, and `hd test --durable` catches it. Nesting was the only way a retried step could rerun a finished step under its old identity with different work (it charged A, and the retry charges B under A's key). Temporal, DBOS, Vercel, Cloudflare, void and Inngest key a step by its position or name and compare no inputs; none nests steps.

## Problems It Solves

| Program | Today | With the proposal |
| --- | --- | --- |
| The order above crashes after the charge | A rerun charges again; `limitations.md` says to keep your own record of finished steps | The charge is served from the journal; resume waits the rest of the 24 h |
| A batch of 10,000 HTTP calls dies at 7,000 | Restart from 0, or hand-write a progress file | 7,000 replies are served from the journal; call 7,001 runs again. In tier 1 no key reaches the server, so it may run twice |
| An agent loop makes 30 model calls | A crash re-bills every call | Completed calls are never re-sent, even when a connection was open at the crash |
| A payment is "create intent, then confirm" | A crash between the two leaves the user to reconcile | `@step` on `charge!` records one receipt; a resume returns it. A crash inside it reruns both requests, each with its own key built from `step_key()` (`"$key/create"`, `"$key/confirm"`), so the provider deduplicates each |
| A `retry(Backoff { ... })` policy is on its third attempt | The attempt count and backoff are lost | Replay rebuilds the policy's state; the timer keeps its deadline |

## How It Works

**Why replay is sound.** A run depends only on its compiled program, its
profile, its entry arguments and the ordered host-call results, wakes and
cancellations it receives
([`req.determinism.depends`](../../spec/lang/11-requirements-and-suspension.md#r-req.determinism.depends)).
So serving the recorded results in order rebuilds the same memory and
pending work. The spec puts durable storage and runners in the runtime
([`req.runtime.library`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.library)).
No language rule is added.

**Replay and recovery are separate.** Replay is the same for every call:
serve the recorded results in order, and compare each request with its
row; a mismatch stops the resume with "diverged at row N". It needs no
knowledge of the call. Recovery runs once, at the resume boundary, only
for intents with no result. Neither host traits nor user code declare
anything for it.

**The engine is orthogonal to the host.** Hosts and their providers
(std's `Fs` and `Http`, every package) only provide capabilities and know
nothing about durability. The durable engine sits on the import boundary
between the guest and the host: it sees each call as an import id and
request bytes in the boundary's canonical encoding, and each result. It
owns the journal, replay, the divergence check and recovery. An embedder
picks an engine by wrapping a host (`engine.wrap(host)`), so one engine
serves Wasmtime and Node alike, and a tier 2 host or an adapter swaps the
engine without touching a provider.

```text
guest program    unchanged
   │ host import call: import id + request bytes
   ▼
durable engine   journal, replay, divergence check, probes, decide
   ▼
host providers   unchanged
```

The engine supplies one function, called per in-flight call:

```text
decide(call) -> Resend | Deliver(result) | Fail(error) | Lost
call: import, op id, full request bytes, the engine's probes, enclosing step and its key
```

What a decision needs, the engine reads from the request or probes itself
through the host's ordinary imports. Before an append it calls `lstat`
and records the answer in its own intent row; at resume it calls `lstat`
and reads the file to check. Probes run with the engine's runtime
authority, not the program's grants, and replay never serves them to the
guest. HTTP's "safe to send again" is read from the decoded request: an
idempotent method by RFC 9110, or an `Idempotency-Key` header. A package
call is opaque bytes to the engine, so it gets the engine's default. An
engine may decide differently for two calls to the same method, such as a
GET and a payment POST.

Tier 1's `decide`:

| Call | At the resume boundary |
| --- | --- |
| `hd:prim`, console output | not recorded: not an operation |
| `Args`' program and list | served from the run's pinned arguments in `run.json` |
| `FsWrite`'s `append_text!`, `append_bytes!`, `rename!`, `remove_file!`, `remove_dir!`, `remove!`, `remove_dir_all!`, `remove_temp_dir!`, `create_dir!`, `create_temp_dir!`, `hard_link!`, `symlink!` | the engine's file check against its probes (below). Done: deliver what the call returned. Untouched: resend. Changed: `FsError.Other` naming the path |
| `Clock.sleep` | set again for the deadline in its intent |
| a call that returns a handle (an open file, a socket, a child, a stream) | lost: the next call on it returns the domain's error |
| `step_do!`, and so every `@step` function | a new attempt (below) |
| every other call, std's or a package's | resend its recorded request under the same op id |

A std function such as `write_atomic!` is recovered call by call, through
the host calls it makes.

**The run directory.** `.hd/runs/<id>/` is published before any effect.
hd writes it as a temporary directory beside its final name, syncs its
files and then the directory, renames it into place, and syncs
`.hd/runs`, and each ancestor directory it created. Only then does the
first host call run. The rename alone is not durable until its parent
directory is synced. It holds:
- `program.wasm`, the exact bytes that run;
- `run.json`: the journal format version, the host ABI version, the provider identities, the profile, grants, limits, arguments and working directory. Any hd that reads that journal format and serves that ABI can resume the run, so upgrading hd does not strand it;
- `journal`, append-only, never rewritten;
- `lock`, an exclusive lock held by the running process.

**Recording.** Every call that is not Pure writes an `Intent` row, synced,
before it is dispatched: the operation's identity, its full request bytes
(not a digest), and the engine's probes, such as the file state its check needs. Its
result is a second row, synced before the result returns to the guest.
This holds for a call that finishes inline, with no handle, as for one
that returns a handle. A sleep's intent stores the absolute
deadline. The engine writes the deadline itself; replay serves the row and
ignores the deadline, and the guest makes no extra call.

**The file check.** A durable run owns the paths it changes: no other
writer may change them while it runs. A check reports success only when
the state proves this call's effect, and never guesses. An identity is
the device and inode on Unix, and the volume serial and file index on
Windows.

| Call | The intent records | Done when | Untouched when |
| --- | --- | --- | --- |
| `append_text!`, `append_bytes!` | the file's identity and length `L`, or its absence | same file, length `L + n`, and bytes `L..L + n` equal the request; or it was absent and is a file holding exactly the request | same file, length `L`; or still absent |
| `rename!(a, b)` | the identities of `a` and `b`, or their absence | `a` is gone and `b` has `a`'s identity | `a` and `b` as recorded |
| `remove_file!`, `remove_dir!`, `remove!` | the path's identity, or its absence | it was present and is gone | as recorded |
| `remove_dir_all!`, `remove_temp_dir!` | the path's identity, or its absence | it was present and is gone | absent as recorded, or anything left (sending again removes the rest) |
| `create_dir!`, `create_temp_dir!` | the path's state; for a temp directory, the name the host drew | it was absent and is a directory | as recorded |
| `hard_link!(a, b)` | `a`'s identity and `b`'s state | `b` was absent and has `a`'s identity | as recorded |
| `symlink!(t, l)` | `l`'s state | `l` was absent and is a link that reads `t` | as recorded |

An empty append (`n = 0`) is always sent again, since done and untouched
look the same and opening the file may fail. A partial write, such as a
new file shorter than the request, is neither, so it fails with
`FsError.Other`.
Sending an untouched call again keeps its original errors: `create_dir!`
on a directory that was already there still returns `AlreadyExists`.
Another writer's bytes in an append fail the byte comparison, so they are
an error, not a success. `create_temp_dir!` becomes std code over a recorded `Random` draw and
`create_dir!`, so a resent call creates the same directory, never a
second one.

**Resume.**

```text
resume(id):
    take the lock, or fail with the holder's pid
    rows = read(journal)
        a torn final row (bad bytes up to the end) is cut
        a bad row with any valid row after it is corruption: refuse, change nothing
    replay every row silently, through the end
        a step with no StepEnd stays Pending until here (below)
        a handle a result created and no result closed is registered lost
        an Abort row, or a Cancel of its scope, ends an operation:
            replay rebuilds the cancellation, as it does today
            Abort is one row, synced before the provider is told to stop,
            so the row is the program's decision: a crash after it
            leaves the operation aborted; a crash before it leaves the
            operation active, and the replayed program aborts it again
    at the boundary, for every intent still active (no result, no abort):
        the engine's decide(call): Resend, Deliver, Fail or Lost (above)
        an unfinished step starts a new attempt
    a lost handle's next operation returns its domain's closed error
        (`IoError.Closed`), never a host contract failure
    an intent with no handle finished inline: the guest's next call is
        that call again, by determinism; the host repairs it as above
    new handles start after the largest recorded one
    continue live, appending to the same journal
```

An aborted operation is finished, not unfinished. A `race!` loser or a
timed-out request whose abort was recorded is never dispatched again,
and neither is a cancelled step, which has an abort and no `StepEnd`.
No row is ever discarded. So every guest-visible handle at the boundary
is either live again or failed in a defined way. A logical operation's
identity, the run id plus the row that started it, never changes.

**Steps.** The signatures and examples are in
[durable/](durable/src/durable.hd); `hd check` and `hd fmt --check` pass in
`docs/future-work/durable`.

```hd
pub struct Step: pass
pub fn step() -> Step
pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R
pub fn step_key() -> string?
```

- **`@step`.** It attaches the `Step` fact, as
  [`annot.decorator.bare-call-defaults`](../../spec/lang/14-annotations.md#r-annot.decorator.bare-call-defaults)
  makes `@step` mean `@step()`. The compiler rewrites the function's own
  definition: its body becomes `step_do!(path of f, fn!(): body)`. So every
  call path is covered, including calls through a function value or
  `&dyn`, which a call-site rewrite would miss. The parameters must be
  `Wire`, since they are the closure's captures, the result too, and the
  function must be a `!` function. Both are checked at the declaration. This rewrite is the
  one compiler change; the owner approved it. Applied in
  [Step Functions](../../spec/lang/14-annotations.md#step-functions) and
  [`std-durable.step`](../../spec/std/durable.md#r-std-durable.step).
- **Its own instance.** In a durable run, a step runs as a worker crossing
  does ([`std-remote.workers.host`](../../spec/std/remote.md#r-std-remote.workers.host)).
  The captures are framed, a second instance of the same program runs the
  lifted closure ([`fn.crossing.lift`](../../spec/lang/07-functions.md#r-fn.crossing.lift)),
  and the result is framed back. So a step changes nothing its caller
  sees except through its result: its globals are its own, and its
  captures are copies. The run's host providers serve its row. A `$.with`
  provider is state the caller owns, so a step whose row names one ends
  the run before the step starts, with `durable-unsupported` naming the
  trait. The body builds such a provider itself, from its captures.
  Unlike `Workers.run!`, the body suspends and has a row, so this is a
  new host operation, approved by the owner. Outside a durable run, the body runs in place, as
  Vercel's steps do outside a workflow (decision 10).
- **Recording.** To its caller, a step is one operation. `StepBegin` is
  its intent (identity, attempt, the captures' frame). `StepEnd` is its
  result, delivered as a wake like any other operation's. The step
  instance's calls go into the same journal, tagged with the step's
  identity and attempt, and are never served to the caller.
- **Replay.** A completed step stays `Pending` until replay reaches its
  `StepEnd`, then wakes at its recorded poll, as any recorded completion
  does. So a sibling in a `join!` that ran while the step was suspended
  runs at the same point on replay, and the wake poll counts the replayer
  checks still match. The step's instance is never started. A step with
  no `StepEnd` and no abort is unfinished: at the boundary a new attempt
  reruns the body from its start (2a). The old attempt's rows are kept but never
  served; no row is ever discarded. Calls inside a step must therefore be
  idempotent or carry keys built from `step_key()`. A file or socket the
  step opened is reopened, so the lost-resource rule (decision 3) never
  applies inside a step.
- **No nested steps.** In a durable run, `step_do!` in a step's
  instance panics with "nested step": that instance's host serves a step,
  so it refuses another, however the call was reached. Restate refuses a
  nested `ctx.run` the same way. The panic is the outer step's result, by
  the panic rule below. So only the main instance starts steps, and
  replay keeps their order. In place, a nested step runs as plain code,
  and `hd test --durable` (decision 11) catches it. `hd lint` also flags
  the direct case before a run: an `@step` function or `step_do!` body
  that calls an `@step` function or `step_do!` by name. A call through a
  function value is left to the run-time check. The lint is a second,
  small compiler change; the owner approved it. Applied as
  [`cli.lint.nested-step`](../../spec/cli/command-line.md#r-cli.lint.nested-step).
- **Identity and attempts.** The identity is the run id, the name (an
  `@step` function's path), and the count of earlier same-named steps in
  the run. The attempt number is not part of it, so a retried step keeps
  its identity, and `step_key()` returns the same keys. A provider key
  covers one request, so a step with several requests builds one key per
  request, such as `"$key/create"`.
- **Rules.** The body is a `Wire` crossing closure (2b): its captures are
  copied or moved in, a write to one is `crossing-capture-written`, and a
  captured `box` is not `Wire`. The result is `Wire`, so the journal can
  store it as a self-contained tree. A remote reference is `Wire` too
  ([`module.remote.ref.wire`](../../spec/lang/10-modules.md#r-module.remote.ref.wire)):
  a stub of type `*mut dyn K` for a remote trait `K`
  ([`module.remote.builtin.remote`](../../spec/lang/10-modules.md#r-module.remote.builtin.remote)).
  Every call through one returns `Result[V, E | CrossError]`
  ([`module.remote.r2.result`](../../spec/lang/10-modules.md#r-module.remote.r2.result)),
  so a dead reference is a typed error its caller already handles, as
  for an expired lease ([`module.remote.lease`](../../spec/lang/10-modules.md#r-module.remote.lease)).
  The step's instance ends when the step returns, and the workers it
  started end with it. Today's worker frames cannot carry such a
  reference: a crossing's result has no home, and encoding a reference
  needs one, so the crossing fails with no answer. The step frame
  therefore differs from a worker's:
  - The step instance answers as a home. A reference in its result is
    encoded as its interface, object number and token, and the journal
    records those bytes.
  - The caller decodes it as a stub on the step's transport, which closes
    when the step ends. Replay decodes the recorded bytes onto a closed
    transport. So a call through it returns `CrossError.Unreachable`, in
    a live run and after a resume alike.
  - A capture holding a remote reference is refused, as the worker frame
    refuses it today: a live transport back would let the step change the
    caller's objects. The run ends with `durable-unsupported` before the
    step starts.
  - `step_do!` returns `T`, not a `Result`, so the frame failing at the
    boundary (the instance cannot start, or its answer cannot be decoded)
    is a host failure. The run stops and stays resumable.

  Applied in [`std-remote.steps.serve.home`](../../spec/std/remote.md#r-std-remote.steps.serve.home),
  [`.run.reference`](../../spec/std/remote.md#r-std-remote.steps.run.reference),
  [`.run.captures`](../../spec/std/remote.md#r-std-remote.steps.run.captures)
  and [`.run.providers`](../../spec/std/remote.md#r-std-remote.steps.run.providers).

  No language rule is added. Tier 2 can run the step's instance in another process.
- **Panics and traps.** The host classifies a stop before it writes
  any terminal row:

  | Stop | In a step | In `main` | A later resume |
  | --- | --- | --- | --- |
  | Normal return | `StepEnd` with the value | `End` | replays the value; a finished run is refused |
  | A panic, including `heap-exhausted` and `stack-exhausted` | `StepEnd` with the panic; the caller panics with it | `End` with the panic; `hd resume --list` shows it failed | replays the panic; a failed run is refused |
  | `time-limit` | no `StepEnd` | no `End` | starts a new attempt or continues live |
  | The process is killed, or a host failure at the step frame | no `StepEnd` | no `End` | starts a new attempt or continues live |

  Heap and stack exhaustion are final by policy. In `main` they would
  repeat, since the program, its limits and every recorded result are
  fixed. A step's new attempt makes live calls and might fit, but it is
  final there too. Under `--durable`,
  `--time-limit` counts the time each process spends running live past
  its boundary. Replay and downtime are not counted, unlike durable time
  (decision 4), which counts downtime. So a resume gets the same limit
  afresh, and a step that ran out of time waiting on a slow service gets
  another attempt. `hd resume --time-limit DURATION` replaces the pinned
  limit, so a step that needs longer than the limit can finish. Raising
  it changes nothing replayed, since replay is not counted.
- **Retries** compose: an `@step` function whose body is
  `apply!(retry(...)):` keeps the attempts inside one step.

**Naming the step.** `step` is the most common word today: Vercel
`"use step"`, Cloudflare and void `step.do`, Inngest `step.run`, AWS
durable functions, DBOS `@DBOS.step`. `step_do!` follows Cloudflare's
`step.do`. It has the shape of `apply!(policy):` in `std.task`: a bang call
with arguments, then a trailing block
([`grammar.call.trailing-block`](../../spec/lang/02-grammar.md#r-grammar.call.trailing-block)).
A bang call always has an argument list, so the block form takes the
step's name, which is also its identity. `@step` needs no name: the
function's path is its identity, which is stable because runs are pinned
(decision 7). Rejected: `activity` (Temporal: a separately scheduled task),
`run` (clashes with `hd run`), `once` (promises exactly-once).

**Durable time.** Under `--durable`, a resume computes a base once:
`max(last recorded reading, wall_now - run_origin)`, with the run's origin
saved in `run.json`. Each later `monotonic()` is that base plus the host's
monotonic clock since the resume. It counts downtime and never goes
backwards, and a wall-clock step by NTP after the resume does not affect
it (decision 4).

**Guarantees.** Durable control flow covers acknowledged provider results.
- Each external call that completed and was recorded runs once.
- A call in flight at the crash may run twice. In tier 1 nothing deduplicates it, except a key the program sends itself inside a step; tier 2 injects keys.
- File writes survive power loss (decision 5).
- Other external effects keep their provider's own persistence.
- Console output may repeat its last line.
- A checked `Fs` call in flight at the crash returns what the original call returned. When another writer changed its paths, it returns `FsError.Other`; it never infers success.

**Tier 2, the hd workflow host:**

| Part | What it does | Like |
| --- | --- | --- |
| Store | Journals and operation records in SQLite, later Postgres | DBOS, Obelisk |
| Group commit | One sync covers the rows of every run since the last sync | Postgres WAL |
| Checkpoints | Taken only when the entry's poll returned `Pending` (no Wasm stack; not inside `block_on`). One atomic record holds memories, globals, the pending operation table (ids, requests, deadlines, signal subscriptions), the clock state and the journal position. Other waits recover by replay. | Golem, Trigger.dev |
| Suspension | A run at a checkpoint that waits only on timers or signals is unloaded | Restate, Vercel |
| Injected providers | `Http` sends the operation's key as `Idempotency-Key`; a `Signals` capability delivers outside events | Restate awakeables, Vercel hooks |
| Package providers | A provider declares a durability contract: exchange-buffer arguments only, with no pointers into guest memory. A provider without one stays refused. | Golem custom durable operations |
| Multi-node | Leases with fencing tokens that are sent to providers too, since rejecting a stale executor's append does not undo a request it already sent | Obelisk, DBOS Conductor |

`Signals`, provider contracts and operation scopes are new API. Each gets
its own signature package when tier 2 is designed.

## Cost

Tier 1 estimates. These are revised up after review; recovery semantics
and provider coverage carry most of the uncertainty.

| Component | Change |
| --- | --- |
| Code removed | none |
| Code added | ≈1,200–1,800 lines: the engine on the import boundary, its `decide`, file check and probes; full request rows; the timer and clock providers; the boundary repair in the reactor (adopting a handle number); the strict journal reader; the run directory; the CLI; and the tests in Appendix E |
| Step instance | ≈700–1,100 lines more, its own milestone: a second instance that suspends and has a row, unlike `Workers.run!`'s plain `fn()` ([`std-remote.workers.run`](../../spec/std/remote.md#r-std-remote.workers.run)); a reactor and thread per step instance; the run's grants passed on; the panic result; a step frame that answers as a home, and the closed transport its returned references decode onto |
| Steps | ≈450–700 lines more: `std.durable`, step rows as operations with attempts, the boundary rerun, the `@step` definition rewrite with its `Wire` parameter check |
| Compile time, Wasm size, web compiler gzip | none for programs that don't use steps; one small std module for those that do |
| A run without `--durable` | none: `journal` stays `None` |
| A durable run | two writes and two syncs per host call (intent, then result), plus a file sync per write, and one instance per step attempt; deliberately unoptimized |
| Resume | replay of every row (compute only), then repair of the in-flight handles |
| Disk | the bytes the host delivered, plus full requests for operation starts, plus about 10–20 bytes a row ([live-execution §4.6](../compiler/live-execution.md#46-size-and-growth)) |

Resume grows with the whole journal; tier 1 accepts that (owner: "do not
optimize"). Tier 2 checkpoints bound it by the rows since the last
checkpoint. Every hd example passes `hd check`: the stress test with the
definitions in Appendix A, and `charge!` in [durable/src/examples.hd](durable/src/examples.hd).

## Appendix A. Stress Test

Shared definitions, then real workflows rewritten in hd. Each passes
`hd check` on main (`hd 0.0.11`).

```hd
use std.fs.{FsError, FsWrite, write_text}
use std.http.{BodyError, Http, HttpError, Request}
use std.path.Path
use std.time.{Clock, Timestamp, h, now, sleep}
use std.url.{Url, UrlError}

@error
pub enum ApiError:
    @error("request failed")
    Transport(@from error: HttpError)
    @error("bad address")
    Address(@from error: UrlError)
    @error("bad body")
    Body(@from error: BodyError)

fn post!(path: string, body: string) -> Result[string, ApiError] $ Http:
    url := Url::parse("https://api.example.com/$path")?
    response := Request::post(url).set_text(body).send!()?
    .Ok(response.text()?)

# Vercel's `welcome` workflow: three calls, each recorded once.
fn welcome!(user_id: string) -> Result[string, ApiError] $ Http:
    user := post!("users/get", user_id)?
    email := post!("llm/generate-email", user)?
    post!("email/send", email)

# Temporal's money transfer, with its compensation.
fn transfer!(from: string, to: string, cents: i64) -> Result[void, ApiError] $ Http:
    _ := post!("withdraw", "$from $cents")?
    match post!("deposit", "$to $cents"):
        .Ok(_) => .Ok(())
        .Err(error) =>
            _ := post!("refund", "$from $cents")?
            .Err(error)

# void.cloud's publish-post: wait until a time, then write.
fn publish!(slug: string, title: string, at: Timestamp) -> Result[void, FsError] $ Clock + FsWrite:
    wait := at.since(now())
    sleep!(wait)
    write_text!(Path("posts/$slug.txt"), title)
```

The proposal's `order.hd` uses the same `post!`, with `OrderError` in
place of `ApiError`.

| Case | What happens | What the design does |
| --- | --- | --- |
| `welcome`: crash during the email send | The user and LLM replies are served; the send is unfinished | The send is dispatched again under its key. The LLM is not re-billed. |
| `transfer`: crash after the bank applied `withdraw`, before its row synced | The withdraw is in flight at the crash | It runs again. In tier 1 no key reaches the bank unless `transfer` runs the withdraw in a step and sends a key built from `step_key()`; then a bank that deduplicates on keys rejects the duplicate. Without one, the bank sees two requests. Stripe keeps keys for at least 24 h ([docs](https://docs.stripe.com/api/idempotent_requests)), so a resume days later can repeat it even with a key. The doc and CLI state this. |
| A starts, B starts, A finishes, crash with B pending | All rows are kept | A's finish is replayed; B is dispatched again; no handle is left without a backing operation |
| A file opens, an async op starts, the file closes, crash | All rows are kept | The file's close is replayed; the async op is dispatched again; nothing is lost |
| A connection held for the whole run, crash mid-wait | The connection is open at the boundary | It is lost; its next read returns `IoError.Closed`. Earlier completed calls are not redone. |
| A and B concurrent; after resume, B finishes before A | Keys come from the start rows, which are never moved | A charge started after B keeps its key |
| `publish`: crash 3 h into a 10 h wait | The timer row holds the deadline | The wait is 7 h, even with other operations in flight |
| `elapsed(start)` read before and after the crash | The durable `monotonic()` | Continues from the run's origin and never goes backwards |
| A file written, its row synced, then power loss | Under `--durable`, `Fs` synced the file and its directory before acknowledging | The file is on disk when its row is (decision 5) |
| A package or C provider called inside `step_do!("resize"):`, then outside any step | Neither declares anything for durability | Inside: the step reruns on a crash. Outside: journaled like a std call; in flight at a crash, tier 1 resends it (decision 6) |
| Polls every second for a week | 604,800 clock and timer pairs | Tier 1 replays them all. Tier 2 checkpoints at each top-level wait. |
| A wait inside a nested `block_on` | A Wasm stack is active, so there is no checkpoint | Recovers by replay; checkpoints only at top-level waits |
| A corrupt row in the middle of the journal | Valid rows follow it | Refused before any call; the journal is untouched |
| A crash while the run directory is created | The temporary directory was never renamed | No run exists and no effect has happened |
| hd or a provider library upgraded between the crash and the resume | The identity in `run.json` differs | Refused, naming the journal format, ABI or provider identity the run needs |
| Two `hd resume` at once | One holds the lock | The other fails with the holder's pid |
| A secret in an HTTP reply, in `Env` or from `Random` | It is in the journal | Files are created `0600`, stated in the docs. Tier 2 encrypts at rest. |
| A line printed, then a crash before its row synced | The output call is in flight | The line may print twice |
| `step_do!("turn $i"):` in a loop, crash in turn 7 | Turns 0–6 have `StepEnd` rows | They return their recorded replies without running; turn 7 reruns from its start at the boundary, under the same step key |
| Two steps named `"fetch"` run in a `join!`, and finish in another order after resume | Each identity was fixed by its `StepBegin` row | Keys do not move |
| A step inside a step, such as an `@step` helper called from another step | Nesting would let a retried step rerun a finished one under its old identity with different work | In a durable run it panics with "nested step"; in place it runs as plain code; `hd test --durable` catches it |
| `join!(left: step S then call C, right: call B)`; S suspends, so B runs before C; S completes | Returning S at `StepBegin` would run C before B | S stays `Pending` until its `StepEnd` row, so B is served first, then C |
| A step increments a `Counter` installed with `$.with` | A replayed step would lose the change | Refused before the step starts: `durable-unsupported` naming `Counter` |
| A step changes a global `box` through a helper | The caller would see a change that replay loses | The change stays in the step's instance, live and on replay alike |
| A step body does `count += 1` on a captured variable, or writes through a captured `box` | A replayed step would lose the write | Rejected today: `crossing-capture-written`, and `*mut T` is not `Wire` (2b) |
| A step returns a type that is not `Wire` | Its result cannot be recorded | `unsatisfied-trait-bound` at the call |
| A step outside `--durable` | There is no journal | It runs the body; `step_key()` is `.None` |
| `charge!` runs with no crash | create and confirm are different requests | Each carries its own key (`"$key/create"`, `"$key/confirm"`); one shared key would make the provider reject the confirm |
| A `join!` of an unfinished step and a sibling, crash, resume | The sibling's rows follow the step's `StepBegin` | The step stays `Pending` through replay; the sibling is served in recorded order; the step reruns at the boundary |
| An `@step` function called through a function value | A call-site rewrite would miss it | The definition is rewritten, so the call is a step |
| A step that spawns a worker and returns its remote reference | The worker ends with the step's instance | Calls through the reference return `CrossError`, live and after a resume alike; the caller already handles it |
| `rename!` in flight, and it had already succeeded | Sending it again would return `NotFound` | Checked: `a` is gone and `b` has `a`'s recorded identity, so it succeeds |
| `rename!` finishes inline, crash before its result row | There is no handle | Its intent was synced; the guest makes the call again and the check answers it |
| `rename!(a, b)` where `a` was already absent and `b` existed | "Source gone, target exists" is not proof | The intent recorded both; untouched, so it is sent again and returns `NotFound` as before |
| `create_dir!`, `hard_link!` or `symlink!` onto a path that already existed | Existence is not proof | The intent recorded it; sent again, it returns `AlreadyExists` as before |
| `append_text!` in flight | Sending it again would duplicate the text | Checked: the length and the bytes at the recorded offset show whether it landed |
| Another writer appends to the same file during the crash | The length may match with other bytes | The bytes differ: `FsError.Other`, not success |
| Power loss between the run directory's rename and the parent sync | The directory entry may be lost | No host call runs before `.hd/runs` is synced |
| A socket lost at the crash, read with `read_to_end` | `Interrupted` would be retried forever | `IoError.Closed` ends the read |
| hd upgraded during a 24 h sleep | The program bytes are pinned, not the hd version | The new hd serves the same journal format and ABI and resumes it; if not, it names the journal format and ABI the run needs, and `--cancel` still works |
| A thread spawned outside a step at hour 23 | The pinned program cannot change | The run ends with `durable-unsupported`; `hd run --durable` warned at start |
| A wall-clock jump during a durable sleep | The deadline is wall time | The wait follows the jump, as Temporal's and Cloudflare's timers do |

## Appendix B. Prior Art, With Code

**Temporal** ([determinism](https://docs.temporal.io/workflow-definition), [limits](https://docs.temporal.io/workflow-execution/limits), [versioning](https://docs.temporal.io/worker-versioning), [local activities](https://docs.temporal.io/local-activity)).

```go
func Transfer(ctx workflow.Context, in TransferInput) error {
    ao := workflow.ActivityOptions{StartToCloseTimeout: time.Minute}
    ctx = workflow.WithActivityOptions(ctx, ao)
    if err := workflow.ExecuteActivity(ctx, Withdraw, in).Get(ctx, nil); err != nil {
        return err
    }
    _ = workflow.Sleep(ctx, 24*time.Hour) // a durable timer
    return workflow.ExecuteActivity(ctx, Deposit, in).Get(ctx, nil)
}
```

- Workflow code is replayed against an event history. A command that doesn't match the history is a non-determinism error.
- I/O lives in activities, which are retried. The recommended idempotency key is the workflow run id plus the activity id.
- Local activities run in the worker, and their results commit with the workflow task.
- History is capped at 51,200 events or 50 MB; past that, continue-as-new.
- Versions are Pinned or Auto-Upgrade with patching.
- hd takes replay with divergence checks, and a logical operation identity that is stable across retries.

**Vercel Workflow** ([vercel.com/workflows](https://vercel.com/workflows), [workflows and steps](https://useworkflow.dev/docs/foundations/workflows-and-steps), [directives](https://useworkflow.dev/docs/how-it-works/understanding-directives), [deploying](https://useworkflow.dev/docs/deploying)).

```ts
export async function welcome(userId: string) {
  "use workflow";
  const user = await getUser(userId);          // each a "use step" function
  const { subject, body } = await generateEmail({ name: user.name, plan: user.plan });
  return await sendEmail({ to: user.email, subject, body });
}
async function getUser(id: string) {
  "use step";                                  // full Node.js; retried 3 times by default
  return db.users.find(id);
}
```

- The workflow function re-runs against an event log of step results, in a sandbox that fixes `Math.random` and `Date`.
- Hooks with tokens deliver outside events. `sleep("1d")` suspends with no compute.
- Running workflows stay on their original deploy.
- Storage is a pluggable "World": a local `.workflow-data/` directory, Vercel, or community adapters.
- hd takes the World idea (one journal contract, several stores) and version pinning.

**void.cloud Workflows** ([guide](https://void.cloud/guide/workflows)), on Cloudflare Workflows ([rules](https://developers.cloudflare.com/workflows/build/rules-of-workflows/)).

```ts
export default defineWorkflow({
  params: z.object({ slug: z.string(), title: z.string(), publishAt: z.iso.datetime() }),
  async run({ payload: post }, step) {
    await step.sleepUntil('publication time', post.publishAt);
    await step.do('publish post', () => kv.put(`posts:${post.slug}`, post.title));
    return { slug: post.slug };
  },
});
```

- Named steps are memoized. The entrypoint runs again on resume, so its transforms must be deterministic.
- An instance stays on the deployment it started on.
- Limits: 1,024 steps on the free plan, 25,000 on paid; 30 days of retention.
- Steps should be idempotent.
- hd takes deadline timers and deployment pinning.

**Restate** ([durable execution](https://docs.restate.dev/concepts/durable_execution), [versioning](https://docs.restate.dev/operate/versioning), [context API](https://restatedev.github.io/sdk-typescript/interfaces/_restatedev_restate-sdk.Context)).

```ts
const orders = restate.service({
  name: "orders",
  handlers: {
    process: async (ctx: restate.Context, order: Order) => {
      const key = ctx.rand.uuidv4();           // deterministic; not allowed inside ctx.run
      await ctx.run("charge", () => charge(order, key));
      await ctx.sleep({ hours: 24 });          // durable timer; the handler suspends
      await ctx.run("remind", () => remind(order));
    },
  },
});
```

- The server journals each step's result. A retry replays the journal and skips completed steps.
- An idempotency key on a request dedupes invocations.
- Deployments are immutable endpoints; old ones drain their in-flight invocations.
- hd takes suspension while waiting, and draining old versions.

**DBOS** ([architecture](https://docs.dbos.dev/architecture)).

```python
@DBOS.step()
def charge(order): ...

@DBOS.workflow()
def process(order):
    charge(order)
    DBOS.sleep(86400)
    remind(order)
```

- Checkpoints go to Postgres: one write per step, two per workflow.
- About 1,000 steps a second per Postgres vCPU.
- Recovery resumes from the last completed step. With versioning, a workflow recovers only on compatible code.
- hd takes the store with no orchestration server, and the cost model of one write per step.

**Golem** ([durable execution](https://learn.golem.cloud/v1.6/concepts/durable-execution), [durability](https://learn.golem.cloud/v1.6/develop/durability), [snapshotting](https://learn.golem.cloud/v1.6/develop/snapshotting), [updating](https://learn.golem.cloud/v1.6/develop/updating)).

```rust
// A sketch, not Golem's SDK: an agent is ordinary code; every host call
// (HTTP, clock, random, calls to other agents) goes to the oplog with its
// result, with no step syntax.
fn review(&mut self, pr: String) -> String {
    let diff = http_get(&format!("https://git.example/{pr}.diff"));
    let verdict = call_model(&diff);           // recorded; not re-billed on recovery
    self.history.push(verdict.clone());
    verdict
}
```

- This is the closest design to hd's: an append-only oplog of a Wasm guest's host calls.
- Recovery retains completed outcomes and repairs an eligible incomplete call at its own start.
- Non-resumable handles become typed losses.
- Custom durable operations group host effects into one typed request.
- Snapshots are opt-in and bound replay.
- hd takes all of this: the boundary repair, typed loss, and operation scopes later as provider API.

**Obelisk** ([execution log](https://obeli.sk/docs/latest/concepts/execution-log/), [workflows](https://obeli.sk/docs/latest/concepts/workflows/)).

- A Wasm workflow engine. Workflows are replayed from an event log; activities are retried Wasm components.
- Each log append names the expected version, for optimistic concurrency.
- hd takes the append token for tier 2's leases, together with fencing for external calls.

**Trigger.dev** ([how it works](https://trigger.dev/docs/how-it-works)).

```ts
export const parent = task({ id: "parent", run: async () => {
  const result = await child.triggerAndWait({ n: 1 }); // the parent is checkpointed
  await wait.for({ minutes: 5 });                      // here too, with CRIU
  return result;
}});
```

- Process checkpoint and restore with CRIU while waiting, with no replay.
- hd's tier 2 checkpoint is the Wasm-level analogue, limited to top-level waits.

**AWS Lambda durable functions** ([guide](https://docs.aws.amazon.com/lambda/latest/dg/durable-functions.html)).

- Steps with retries and checkpoints, and waits that suspend with no compute, for up to one year.

**Azure Durable Functions** ([orchestrations](https://learn.microsoft.com/azure/azure-functions/durable/durable-functions-orchestrations), [code constraints](https://learn.microsoft.com/azure/azure-functions/durable/durable-functions-code-constraints)).

```js
df.app.orchestration("transfer", function* (context) {
  yield context.df.callActivity("withdraw", context.df.getInput());
  const due = new Date(context.df.currentUtcDateTime.getTime() + 86400000);
  yield context.df.createTimer(due);           // Date.now() is not allowed here
  return yield context.df.callActivity("deposit", context.df.getInput());
});
```

- Orchestrators replay from history, with `yield` at the points where they suspend.
- "Eternal" orchestrations continue-as-new.
- hd's `!` plays the role of `yield`, checked by the type checker.

## Appendix C. Alternatives Considered

- **Cutting the journal at the earliest unfinished operation (this proposal's first draft).** Review showed two problems:
  - replay can return a handle that the live host never re-creates, such as an operation finished in the discarded suffix or a file still open at the cut;
  - it re-executes completed calls and moves logical identities.

  Rejected for full replay with boundary repair.
- **Mandatory explicit steps** (Temporal activities, Restate `ctx.run`, Vercel `"use step"`, Cloudflare `step.do`). These frameworks need steps to find effects at all: Vercel's sandbox rejects `fetch` and Node modules outside a step. hd sees every effect at the host boundary, so steps are optional, for grouping and identity.
- **One name for both forms** (`@step` and `step!`). A decorator calls a function of its name, so the two would collide. **Only a block**: an `@step` function reads better when the whole function is the step, the common case. **Only `@step`**: part of a function would need a local function.
- **Snapshots only** (Trigger.dev's CRIU). A crash between snapshots loses the calls in between, so a journal is still needed. Snapshots become tier 2 checkpoints.
- **Postgres from day one** (DBOS). It adds a dependency on a single machine.
- **Patching running workflows** (Temporal's `patched`). It needs a versioning API; pinning needs none.

**Tier 2 route** (decision 9, parked):

| Concern | hd's own host | Temporal adapter (hd run inside one activity, or local activities) | Restate adapter (`ctx.run` per operation) |
| --- | --- | --- | --- |
| Recovery unit | host call, repaired per operation | the whole embedded run, or one local activity | one operation |
| Commit boundary | each row (group commit) | the workflow task completion | each `ctx.run` |
| Identity | run id plus start row | workflow run id plus activity id | invocation id plus step |
| Suspension | checkpoint at a top-level wait | the worker holds the run unless the run is split | built in |
| Operations | to build: UI, retention, cancel | provided | provided |
| Cost per host call | a local append | local inside one activity, but replay granularity is coarse | a round trip to the Restate server |
| History limits | none | 51,200 events per execution | none stated |

The recommendation is hd's own host first. It keeps per-operation repair
and costs only a local write. The adapters are not ruled out: an embedded
run inside one Temporal activity is worth a prototype once tier 1 exists.

## Appendix D. Today In hd

- **The journal** (`crates/hd_run/src/journal.rs`): rows with CRCs. `read` stops at the first bad row, without telling a torn tail from interior corruption. Arguments over 8 bytes are stored as a digest. Its header says "resume (§6) is not built". It stays the REPL's.
- **The durable journal** (`crates/hd_run/src/durable.rs`): the rows above (intent with its request and the engine's probes, result, abort, wake, cancel, step begin and end, end), each synced before its writer returns, and the strict reader that cuts a torn tail and refuses interior corruption.
- **The run directory** (`crates/hd_run/src/runs.rs`): `publish` and `open` of `.hd/runs/<id>` in the order above, with `run.json`, the pinned program's hash, the lock and the identity check, and `cancel` and `list`. `hd --durable FILE`, `hd run --durable` and `hd resume` (`crates/hd_command/src/durable_cmd.rs`) start, resume, list and cancel runs.
- **The engine on the import boundary** (`crates/hd_run/src/durable/engine.rs`, `crates/hd_run_wasmtime/src/host/boundary.rs`): every Wasmtime import, std's, a package's or a C provider's, is defined behind one interception point that gives a wrapping engine each call's request before dispatch and its reply before delivery. A C call's reference arguments are its request bytes, and its mutable ones after the call are part of its reply, which a served reply writes back. Tier 1's engine records intents, results, aborts, wakes, cancels and the end, and refuses threads, workers and server `listen` with `durable-unsupported`.
- **Tier 1's `decide` and the probes** (`crates/hd_run/src/durable/decide.rs`): before a file-checked `FsWrite` call, the engine probes the `lstat` of each path it names through the host's own `FsRead` provider, with the runtime's authority, and records the states in the intent. `decide` settles a call with no result: the file check of each covered method, `Lost` for a call whose result holds a handle, and resend for the rest. For a `create_temp_dir`, the engine first asks the host, through the probe `create_temp_dir.name`, to draw the name its next such call makes, and records it; a resend reserves the same name. Requests, replies and probes decode with `hd_host_abi::wire`, the codec both hosts' import code uses, built only where a host needs it, so the web compiler does not grow. A test engine that resends only idempotent HTTP requests needs no protocol or provider change. A resume applies `decide` to each call in flight.
- **Replay** (`crates/hd_run/src/replay.rs`, served from `crates/hd_run_wasmtime/src/host/link.rs`): a replayed call returns no live object.
- **The reactor** (`runtime/reactor.rs`): a fresh one starts with an empty operation map and handle 1, and `now_ns` measures from a per-process origin.
- **Durable time** (`crates/hd_run/src/durable/time.rs`): the engine answers a durable run's `monotonic()` from the run's timeline. A resume sets its base once, from the last reading in the journal and `run.json`'s origin. A sleep's intent records its wall-clock deadline, and a resume sets the timer for what is left. The host disarms `--time-limit` during a replay and arms it in full at the boundary (`crates/hd_run_wasmtime/src/host/state.rs`).
- **Package providers** (`crates/hd_run_wasmtime/src/host/package.rs`): linked before the ordinary imports, through the same interception point. C providers may take pointers into guest memory; the engine records those bytes (above).
- **`block_on`** waits inside `hd:rt.block` with a Wasm stack active (`hd_wasm/src/emit.rs`, `crates/hd_run_wasmtime/src/host/rt.rs`).
- **Checkpoints** (`session.rs`): memories, numeric globals and the table length, taken after a REPL input completes.
- **Files** (`fs/durable.rs`): an ordinary run's writes don't sync, and the spec promises no durability across a machine crash (`spec/std/fs.md`). A durable run syncs each write's file, and outside Windows each changed directory, before the result row (`cli.durable.fs.sync`).
- **Step instances** (`lib/std/durable.hd`, `lib/std/remote.hd`, [Steps](../../spec/std/remote.md#steps)): `step_do!` runs its body in place unless the host's `hd:rt` `step_mode` says it runs steps in step instances; then `step_run!` frames the body and awaits the host's `hd:rt` `step`. A program that can run a step exports `step_serve!` as `hd.step`, whose context holds the host providers of the entry point's row, and whose `step_pick` jumps through one table on the closure's number. A durable run's host answers `step_mode` with 1, and a step instance's host with 2, which refuses a nested step, (`crates/hd_run_wasmtime/src/steps.rs`): `step.start` starts a thread with a new instance whose host takes the run's arguments, grant, C libraries, deadline, stop flag and working directory, and writes to the run's own streams. The caller's wait is offloaded, `step.finish` gives the `Ran` payload, and a step's panic is the caller's panic, with the step's report and frames. The step does not share the main instance's reactor: a reactor belongs to one store and is polled by its own instance's driver, so a shared one would need a lock on every host call of both instances, and each step instance would have to wake the other's waits. A step's operations end with it, and its thread and reactor end when its instance does. The durable engine (`crates/hd_run/src/durable/engine.rs`) records `step.start` as the step's `StepBegin` and `step.finish` as its `StepEnd`, and gives the step instance's host an `InStep` engine that writes that instance's calls under the attempt's scope, through the main engine's lock, and serves none. The replay cursor passes over those rows and over later attempts' `StepBegin` rows, so a finished step is served from its own `StepEnd` at its recorded wake. A step with no `StepEnd` writes the next attempt's `StepBegin` and is sent again under its handle, or, with no handle, started again at its call. The host gives the step instance its key, `RUN/NAME/COUNT`, at the front of its frame, which `step_key()` returns.
- **Errors** (`lib/std/io.hd`): `IoError` already has `Closed`, used for a lost resource. `Interrupted` is retried by std's readers, so it is not used.
- **Design**: [live-execution §4–5](../compiler/live-execution.md#4-the-journal), which has no resume section.
- **Spec**:
  - [`req.determinism.*`](../../spec/lang/11-requirements-and-suspension.md#determinism);
  - [`req.runtime.library`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.library) and [`req.runtime.explicit-provider`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.explicit-provider): the host's entry configuration chooses providers;
  - [`std-time` monotonic](../../spec/std/time.md): never goes backwards.
- **Users are told** to keep their own record of finished steps (`limitations.md`).

## Appendix E. Details

**Runtime and host.**
- **Host ABI:** wasmtime. Node follows in tier 2.
- **Reactor:** gains "adopt handle N" for the boundary repair.
- **Suspension and cancellation:**
  - a `Cancel` row is recorded as today;
  - Ctrl-C exits with no `End` row;
  - `hd resume --cancel ID` takes the lock, failing while the run is running. It writes a new `run.json` marked cancelled, syncs it, renames it over the old one and syncs the directory. It does no replay, so it works after any upgrade. The program's cleanup does not run, as after `kill -9`.
- **Sandbox:** grants come from `run.json`, and `--cap` is refused on resume. Of the limits, only `--time-limit` may change on resume.

**CLI.**
- `hd --durable FILE [-- ARGS]` and `hd run --durable [NAME]` print the run id.
- `hd resume [ID]` resumes the given run, or the most recent stopped one. `hd resume --list` lists runs: id, program, started, status and rows.
- `--format json` is available, as JSON lines of `kind` `"run"`.
- A resume exits with the program's status. A refusal (locked, finished, identity mismatch, corruption, divergence) exits 1 with one diagnostic.
- Runs live in `.hd/runs/`. `hd clean` keeps them.
- The rules are [Durable Runs](../../spec/cli/command-line.md#durable-runs), with the `durable-*` CLI conformance cases.

**Tier 1 tests.** Each concurrency test asserts that every guest-visible
handle is live or failed in a defined way, not only the final output.

| Test | Required observation |
| --- | --- |
| Completed sequential HTTP calls, crash during the next one | Completed calls are not re-sent; the next one is sent again |
| Crash at dispatch, completion, row write and row sync (fault injection) | Behaviour matches the guarantees section |
| A starts, B starts, A finishes, crash with B pending | No handle without a backing operation |
| A file opens before an async op and closes after it | The replayed close is consistent; the async op is redone |
| A connection open at the crash | Its next read returns `IoError.Closed`, and `read_to_end` stops on it; earlier calls are not redone |
| A package or C provider, inside and outside a step | Journaled both ways; a crash with it in flight resends it |
| A GET and a POST in flight, under an engine whose `decide` resends only idempotent requests | The GET is resent, the POST fails; the protocol is unchanged |
| A different completion order after resume | Keys are unchanged |
| A 10 h sleep, crash at 3 h, with another operation in flight | 7 h left on the test host clock |
| A recorded `monotonic()`, then a process restart | Later readings do not go backwards |
| A machine-crash model: file written, row synced | The file is durable (storage fault injection, not `kill -9`) |
| A torn final row, and a corrupt interior row | The tail is cut; the interior corruption is refused untouched |
| A crash while the run directory is published, including between the rename and the parent sync (storage fault injection) | No run, no effect |
| A crash after each inline Checked call, before its result row | The check returns the original result; nothing runs twice |
| A completed step that suspended before a sibling's call | Replay serves the sibling's call first, as recorded |
| Two concurrent resumes | Only one runs live |
| A `race!` whose timer wins aborts request H; the program continues, then crashes during a later sleep | H is not sent again on resume; the sleep is reset for its deadline |
| A step is cancelled and its cancellation completes; the program continues, then crashes during unrelated work | The step does not start again on resume |
| A step passes `--time-limit` while the host is live | The host catches the `time-limit` panic: no `StepEnd`, no `End`; a resume starts a new attempt |
| `main` exhausts the heap | An `End` row records `heap-exhausted`; `hd resume` refuses the run |
| A step needs 50 s under `--time-limit 30s`; `hd resume --time-limit 60s` | The step's new attempt finishes; the replayed part is unchanged |
| A crash after an `Abort` row is synced, before the provider stops H | H is aborted on resume and never sent again |
| A run with `--time-limit 30s` resumed after a 2 h outage | The limit counts live time past the boundary, so the resume runs |
| A step that panics on every attempt | `StepEnd` records the panic; the caller panics at the step's call; a resume replays the same panic and makes no new attempt |
| `main` panics after three calls | An `End` row records it; `hd resume` refuses the run |
| Connect completes, a recorded sleep, crash, then the first read after resume | The handle is registered lost during replay; the read returns `IoError.Closed`, not a host contract failure |
| The first append to an absent `log.txt`, crash before its result row | The file holds exactly the request: done, and the call returns what it returned |
| The first append creates the file but writes only part, crash | `FsError.Other` naming the path |
| An empty append to a file that cannot be opened for writing, crash after the intent | Sent again; it returns `PermissionDenied` |
| A step returns a remote reference; then a resume | The caller's stub calls return `CrossError.Unreachable`, live and replayed alike |
| A step captures a remote reference | `durable-unsupported` before the step starts |
| The process is killed by an out-of-memory limit | No `End` row; the run stays resumable |

**Tier 1 phases** (re-estimated, each with its tests above):
1. Import classes and the refusal check;
2. Intent and result rows, timer deadlines and the strict reader;
3. The run directory and recording with sync;
4. Replay through the end and the boundary repair (reactor adoption, typed loss);
5. Durable `Clock` and `Fs`;
6. The step instance, as its own milestone: a second instance with a row and suspension, its own reactor, grants, and a panic as the step's result. Tests: the step stress rows that run live, including returned and captured remote references;
7. Steps: step rows with attempts, the boundary rerun, the nested-step panic, the `@step` rewrite. Tests: the remaining stress rows for steps;
8. The CLI;
9. Docs: the guide's workflow section, the limitations row and live-execution §6.

**Tier 2 phases** (each designed in detail after tier 1):
1. Store and group commit;
2. The checkpoint ABI and suspension;
3. `Http` keys and `Signals`;
4. Package provider contracts;
5. Postgres with leases and fencing;
6. A Temporal embedded-run prototype.
