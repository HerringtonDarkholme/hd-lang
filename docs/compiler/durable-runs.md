# Durable Runs

Part of the [compiler design](ARCHITECTURE.md). The user's view is the
guide's [As a workflow](../../website/guide/USING_HD.md#as-a-workflow-steps-that-can-resume);
the rules are [Durable Runs](../../spec/cli/command-line.md#durable-runs)
and [std.durable](../../spec/std/durable.md).

A durable run records every host call its program makes, on disk, so a run
that stops resumes where it stopped. A resume replays the whole journal and
then continues live. Only work that was in flight at the stop is repaired:
a call is decided per call, a timer is set again for its saved deadline,
and a resource that was still open fails on its next use. A
step groups calls: its result is recorded once, and a resume returns it
without running the step again.

| Part | Where |
| --- | --- |
| Journal: synced rows, strict reader | `selfhost/src/durable/{rows,journal}.hd` |
| Engine on the import boundary, durable time | `selfhost/src/durable/engine.hd` |
| Recovery of an in-flight call | `selfhost/src/durable/decide.hd` |
| Resume: replay, then repair | `selfhost/src/durable/replay.hd` |
| Run directory | `selfhost/src/durable/runs.hd` |
| What a host and the engine say to each other | `hd_run::durable` (`Pipe`), the jobs of `selfhost/src/durable/jobs.hd`, and between them `crates/hd_command/src/asked/talk.rs` and `selfhost/src/command/serving.hd` |
| File system calls | `selfhost/src/durable/machine.hd`, over std's files `selfhost/src/command/run_disk.hd` |
| Interception in the native host | `hd_host::host::link::define` |
| Step instances | `std.remote` `step_run!` and `step_serve`, the `hd.step` export, `hd_host::host::state` |
| Command line | `selfhost/src/command/{run,resume,durable_run}.hd`, and the guest's run, `crates/hd_command/src/asked/durable.rs` |

## Why Replay Is Sound

A run depends only on its compiled program, its profile, its entry
arguments and the ordered host-call results, wakes and cancellations it
receives
([`req.determinism.depends`](../../spec/lang/11-requirements-and-suspension.md#r-req.determinism.depends)).
Serving the recorded results in order rebuilds the same memory and pending
work. Durable storage and runners are runtime work
([`req.runtime.library`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.library)),
so no language rule is added for them.

**Replay and recovery are separate.** Replay is the same for every call:
serve the recorded results in order, and compare each request with its
row. A mismatch stops the resume ("diverged at row N") and changes nothing.
Recovery runs once, at the resume boundary, only for calls recorded without
a result. Neither host traits nor user code declare anything for it.

## The Engine Is Orthogonal To The Host

Hosts and their providers (std's `Fs` and `Http`, every package) provide
capabilities and know nothing of durability. The engine sits on the import
boundary between the guest and the host. It sees each call as an import id
with request bytes in the boundary's encoding, and then its reply. It owns
the journal, replay, the divergence check and recovery. A host gives every
import call to its engine twice: `Engine::before` with the request, and
`Engine::after` with the reply, before the guest sees it.

```text
guest program    unchanged
   │ host import call: import id + request bytes
   ▼
durable engine   journal, replay, divergence check, probes, decide
   ▼
host providers   unchanged
```

At the resume boundary the engine decides each call recorded without a
result:

```text
decide(call) -> Resend | Deliver(result) | Fail(error) | Lost
call: import, op id, full request bytes, the engine's probes, enclosing step and its key
```

The engine reads what a decision needs from the request, or probes the
state itself through the host's ordinary imports, with the runtime's
authority rather than the program's grants. Replay never serves a probe to
the guest. Requests, replies and probes decode with `hd_host_abi::wire`,
the codec the hosts use. A package call is opaque bytes to the engine, so
it gets the default.

Who makes a call does not matter to the engine either. The sockets, the
child processes and the HTTP client of a recorded run are hd code in an instance of its own, which the host
passes those calls to
([Calls On `native`](../../crates/hd_host/DESIGN.md#172-import-shapes)). They may
not be in the program's instance, as they are in an ordinary run: the cycle
collector runs by the heap in use, and a replay, which makes no such call, would
drop values at other moments than the run did.

| Call | At the resume boundary |
| --- | --- |
| `hd:prim`, console output | not recorded: not an operation |
| `Args`' program and list | served from the run's pinned arguments |
| `FsWrite`'s `append_text!`, `append_bytes!`, `rename!`, `remove_file!`, `remove_dir!`, `remove!`, `remove_dir_all!`, `remove_temp_dir!`, `create_dir!`, `create_temp_dir!`, `hard_link!`, `symlink!` | the file check (below). Done: deliver what the call returned. Untouched: send again. Changed: `FsError.Other` naming the path |
| `Clock.sleep` | set again for the deadline in its intent |
| a call that returns a handle (an open file, a socket, a child, a stream) | lost: the next call on it fails: `NetError.Closed`, or `Other` naming what was lost where the domain has no closed variant |
| `step_do!` | a new attempt (below) |
| every other call, std's or a package's | send its recorded request again under the same op id |

A std function such as `write_atomic!` is recovered call by call, through
the host calls it makes.

**The engine is a part of the program `hd`.** The command that starts or
resumes a run holds it, from its publication or its opening to its end, while
the guest runs on a thread of the host. It decides everything, and the Rust
around the guest only carries bytes: `before` and `after` are each one question
to `hd`, which appends the row and syncs it through std's files before it
answers. One side waits for the other at every moment. The engine keeps one
byte a row and what is still live, not the rows. A recorded call costs its two
synced rows and two questions, about 2 microseconds each while both threads are
awake. A side sleeps after 50 microseconds, about what a sleep and a wake cost,
so a slow sync adds these to each question. An import that the engine does not
record asks it once in a run.

## The Run Directory

`.hd/runs/<id>/` is published before the first host call. hd writes it as
a temporary directory beside its final name, syncs its files and then the
directory, renames it into place, and syncs `.hd/runs` and each ancestor it
created. On Unix the directory is mode 0700 and its files 0600. It holds:

- `program.native`, the exact bytes that run;
- `run.json`: the journal format, the host ABI, the provider identities,
  the profile, engine, grant, limits, arguments, working directory and the
  run's origin time. Any hd that reads that journal format, serves that ABI and
  has that engine can resume the run, so an upgrade does not strand it. A file
  that names no engine is of a run on `native`;
- `journal`, append-only and never rewritten;
- `lock`, held by the running process, with its pid, which no other process can
  read on Windows while it is held.

## Recording

Every call that is not pure writes an `Intent` row, synced, before it is
dispatched: the operation's identity, its full request bytes (not a
digest), and the engine's probes. Its result is a second row, synced
before the result returns to the guest, whether the call finished inline
or returned a handle. A sleep's intent holds its absolute deadline.

Each row is one frame: magic, kind, index, length, a CRC-32 of the header,
the payload, and a CRC-32 over the whole row. The reader cuts a torn final
row, and refuses a bad row that has a valid row after it as corruption.

Under `--durable`, `Fs` syncs a write's bytes, and the directory entry for
a new or renamed file, before the result is recorded. On Windows no
directory is synced: Windows opens no directory for `FlushFileBuffers`
without backup semantics, so a new or renamed name relies on NTFS's
metadata journal, as SQLite's `winSync` does.

## The File Check

A durable run owns the paths it changes: no other writer may change them
while it runs. A check reports success only when the state proves this
call's effect, and never guesses. An identity is the device and inode on
Unix, and the volume serial and file index on Windows.

| Call | The intent records | Done when | Untouched when |
| --- | --- | --- | --- |
| `append_text!`, `append_bytes!` | the file's identity and length `L`, or its absence | same file, length `L + n`, and bytes `L..L + n` equal the request; or it was absent and is a file holding exactly the request | same file, length `L`; or still absent |
| `rename!(a, b)` | the identities of `a` and `b`, or their absence | `a` is gone and `b` has `a`'s identity | `a` and `b` as recorded |
| `remove_file!`, `remove_dir!`, `remove!` | the path's identity, or its absence | it was present and is gone | as recorded |
| `remove_dir_all!`, `remove_temp_dir!` | the path's identity, or its absence | it was present and is gone | absent as recorded, or anything left (sending again removes the rest) |
| `create_dir!`, `create_temp_dir!` | the path's state; for a temp directory, the name the host drew | it was absent and is a directory | as recorded |
| `hard_link!(a, b)` | `a`'s identity and `b`'s state | `b` was absent and has `a`'s identity | as recorded |
| `symlink!(t, l)` | `l`'s state | `l` was absent and is a link that reads `t` | as recorded |

An empty append is always sent again, since done and untouched look the
same. A partial write, such as a new file shorter than the request, is
neither, so it fails with `FsError.Other`. A call sent again keeps its
original errors: `create_dir!` on a directory that was already there still
returns `AlreadyExists`.

## Resume

```text
resume(id):
    take the lock, or fail naming the holder's pid
    rows = read(journal)              ;; a torn tail is cut; interior corruption refuses
    replay every row silently, through the end
        a step with no StepEnd stays Pending until here
        a handle a result created and no result closed is registered lost
        an Abort row, or a Cancel of its scope, ends an operation
    at the boundary, for every intent with no result and no abort:
        decide(call): Resend, Deliver, Fail or Lost
        an unfinished step starts a new attempt
    a lost handle's next operation fails as closed
    new handles start after the largest recorded one
    continue live, appending to the same journal
```

An aborted operation is finished. A `race!` loser or a timed-out request
whose abort was recorded is never dispatched again. Abort is one row,
synced before the provider is told to stop, so a stop after it leaves the
operation aborted, and a stop before it leaves the replayed program to
abort it again. No row is ever discarded, and an operation's identity, the
run id plus the row that started it, never changes.

A resume selects the package host providers again and refuses a run whose
provider identities changed. Its time limit counts from the end of its
replay.

## Steps

`std.durable.step_do!(name, body)` runs `body` as one step; `step_key()`
returns its key. `@step` on a `!` function checks its body as
`step_do!(NAME): BODY`, with `NAME` the function's path, so every call of
it runs the step (`selfhost/src/check/step.hd`). `hd lint` warns about a step called
by name inside a step (`nested-step`).

**Its own instance.** In a durable run, a step runs as a worker crossing
does: the captures are framed, a second instance of the same program runs
the lifted closure
([`fn.crossing.lift`](../../spec/lang/07-functions.md#r-fn.crossing.lift))
on a thread and reactor of its own, and the result is framed back
([`std-remote.steps.run.named`](../../spec/std/remote.md#r-std-remote.steps.run.named)).
A step changes nothing its caller sees except through its result: its
globals are its own, and its captures are copies. The run's host providers
serve its row, including the keys a provider supplies through supertraits.
A `$.with` provider is state the caller owns, so a step whose row needs one
ends the run with `durable-unsupported` naming the trait. Outside a durable
run the body runs in place, so tests keep their fakes. `hd test --durable`
runs each step in its own instance, with no journal, so a test catches what
changes.

**Recording.** To its caller a step is one operation. `StepBegin` is its
intent: its name and the captures' frame. `StepEnd` is its result, the
value or the panic, delivered as a wake like any other operation's. The
step instance's calls go into the same journal, through the main engine's
lock, tagged with the step and its attempt, and are never served to the
caller. Once the program drops a step's call, its instance records nothing
more.

**Replay.** A finished step stays `Pending` until replay reaches its
`StepEnd`, then wakes at its recorded poll. So a sibling in a `join!` that
ran while the step was suspended runs at the same point on replay. The
step's instance is never started. A step with no `StepEnd` and no abort is
unfinished: at the boundary a new attempt reruns the body from its start,
under the same key. The old attempt's rows are kept but never served, since
a rerun starts from the initial globals and its calls may differ. A file or
socket the step opened is opened again, so the lost-resource rule never
applies inside a step.

**Identity.** A step's key is the run id, its name, and the count of
earlier same-named steps in the run, joined by `/`. The attempt is not part
of it, so a retried step keeps its key. A provider key covers one request,
so a step with several requests builds one per request, such as
`"$key/create"`.

**No nested steps.** A step instance's host answers `step_mode` 2, so
`step_do!` in it panics with ``nested step `NAME` ``, however the call was
reached; the panic is the outer step's. Only the main instance starts
steps, and replay keeps their order. Restate refuses a nested `ctx.run`
the same way.

**Remote references.** The step instance answers as a home: a reference
in its result is encoded as its interface, object number and token. The
caller decodes it as a stub on the step's transport, which closes when the
step ends, and replay decodes it onto a closed transport. So a call through
it returns `CrossError.Unreachable`, live and after a resume alike. A
capture that holds a remote reference ends the run with
`durable-unsupported` before the step starts.

**Stops.**

| Stop | In a step | In `main` | A later resume |
| --- | --- | --- | --- |
| Normal return | `StepEnd` with the value | `End` | replays the value; a finished run is refused |
| A panic, including `heap-exhausted` and `stack-exhausted` | `StepEnd` with the panic; the caller panics with it | `End` with the panic | replays the panic; a finished run is refused |
| `time-limit` | no `StepEnd` | no `End` | starts a new attempt or continues live |
| The process is killed, or a host failure at the step frame | no `StepEnd` | no `End` | starts a new attempt or continues live |

Heap and stack exhaustion are final: in `main` they would repeat, since
the program, its limits and every recorded result are fixed.

Outside a step, a thread, a worker or a server `listen` starts runtime
structures rather than making one call, so it ends the run with
`durable-unsupported`. Inside a step they work, since a step reruns as a
whole and records only its `Wire` result.

## Durable Time

A run's time goes on while it is stopped, as Vercel, Cloudflare, Temporal,
DBOS and Restate count it. A sleep keeps its wall-clock deadline, recorded
in its intent, and a resume waits only what is left. `monotonic()` reads
the run's timeline: a resume computes a base once,
`max(last recorded reading, wall_now - run_origin)`, and each later reading
is that base plus the host's monotonic clock since the resume. It counts
downtime, never goes backwards, and a later wall-clock step does not move
it. `--time-limit` is different: it counts only live time after each
resume's replay, so a resume gets the limit afresh.

## Guarantees

- A call that completed and was recorded runs once.
- A call in flight at the stop may run twice. Nothing deduplicates it
  except a key the program sends itself, built from `step_key()` inside a
  step.
- File writes survive power loss, except a new or renamed name on Windows.
- Other external effects keep their provider's own persistence.
- Console output may repeat its last line: it is not recorded, and a line
  printed just before a wait has no row after it.
- A checked `Fs` call in flight at the stop returns what the original call
  returned. When another writer changed its paths, it returns
  `FsError.Other`; it never infers success.
