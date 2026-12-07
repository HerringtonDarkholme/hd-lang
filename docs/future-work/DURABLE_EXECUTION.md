# Durable Execution

Proposal, 2026-12-07; domain: runtime, host and CLI; not accepted.
Issue [#2901](https://github.com/HerringtonDarkholme/hd-lang/issues/2901).

## The Proposal

Any hd program becomes a durable workflow without code changes. hd
already records every host-call result in a journal and can replay a run
from it. Durable execution keeps that journal on disk, and resumes a
crashed run by replaying the journal and then continuing live.

- **Tier 1, make it work.** `hd run --durable` and `hd resume` use a
  file journal on one machine. Nothing changes in the language or std.
- **Tier 2, production.** An hd workflow host built on the same journal
  (the alternative runtime), with providers the host injects for timers,
  HTTP and signals (host capability injection), a database store,
  memory snapshots and suspended runs that use no memory.

```hd
pub fn main!() -> Result[void, OrderError] $ Console + Http + Clock:
    _ := post!("charge", "order 42")? # done once, even across a crash
    sleep!(h(24)) # resumes with the time left, not a new 24 hours
    _ := post!("remind", "order 42")?
    println("order 42 done")
    .Ok(())
```

```text
$ hd run --durable order.hd
run 7f3a2c started (.hd/runs/7f3a2c)
^C                                   # or a crash, a reboot, kill -9
$ hd resume 7f3a2c                   # replays the charge from the journal,
order 42 done                        # sleeps the hours left, then reminds
```

## Open Questions

1. Is every host call a step, with no step syntax? **Recommended: yes**, like Golem; hd sees every effect at the host boundary.
2. Is each external call at-least-once in tier 1, as in Golem, Cloudflare and Temporal activities? **Recommended: yes**; tier 2 adds an idempotency key.
3. Are the commands `hd run --durable FILE` and `hd resume [ID]`? **Recommended: yes.**
4. Does a durable `sleep!` wait for a wall-clock deadline that the journal keeps? **Recommended: yes**, as Temporal, Restate and Cloudflare timers do.
5. Does Ctrl-C stop the process and leave the run resumable, with `hd resume --cancel ID` to cancel it? **Recommended: yes.**
6. Is each run pinned to its program bytes and hd version, with no patching of a running workflow? **Recommended: yes**, as Vercel, void.cloud, Restate and Temporal's Pinned mode do.
7. Does tier 1 refuse programs that spawn threads or workers, or listen as a server? **Recommended: yes.**
8. Is tier 2's first route hd's own workflow host, with adapters to Temporal, Restate or Vercel later? **Recommended: yes**; Appendix C gives the reasons.

## Problems It Solves

| Program | Today | With the proposal |
| --- | --- | --- |
| The order above crashes after the charge | A rerun charges again; `limitations.md` says to keep your own record of finished steps | `hd resume` serves the charge from the journal and goes on |
| A batch of 10,000 HTTP calls dies at 7,000 | Restart from 0, or hand-write a progress file | Resume replays 7,000 recorded replies with no network calls and continues at 7,001 |
| A `retry(Backoff { ... })` policy is on its third attempt when the machine reboots | The attempt count and backoff are lost | Replay rebuilds the policy's state; the fourth attempt runs after the recorded backoff |
| An agent loop makes 30 model calls | A crash re-bills every call | Recorded calls are not sent again; only the call in flight is |

## How It Works

**Why replay is sound.** A run depends only on its compiled program, its
profile, its entry arguments and the ordered host-call results, wakes and
cancellations it receives
([`req.determinism.depends`](../../spec/lang/11-requirements-and-suspension.md#r-req.determinism.depends)).
Code between host calls has no other source of nondeterminism. So
serving the same results in the same order rebuilds the same memory, stack
and pending work. The spec already puts durable storage and runners in
the runtime
([`req.runtime.library`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.library)).
No new language rule is needed.

**The run directory** (tier 1): `.hd/runs/<id>/` holds:
- `program.wasm`: the exact bytes that run. A resume needs no source and no compile.
- `run.json`: the hd version, engine profile, grants, limits, entry arguments and working directory.
- `journal`: today's row format. Its header gains the program's hash.
- `lock`: an exclusive file lock held by the process that runs it.

**Recording.** The existing `Recorder` writes each row to the file and
syncs it before the program continues past that row. The only work a
crash can lose is one call that was made but not yet recorded. That call
is made again on resume (question 2).

**Resume.**

```text
resume(id):
    take the lock, or fail: "run <id> is running (pid N)"
    rows = read(journal)                      ;; a torn tail is cut
    if rows end with End: report the outcome; exit
    cut = the earliest of
          - the Call row of an operation that started but has no Finish or Abort
          - the Call row that opened a resource (file, socket, child) still open
    replay rows[..cut] silently, recording into journal.new  ;; as a REPL rebuild does
    sync journal.new; rename it over journal; sync the directory
    continue live, recording to journal
```

Replay never needs a live host object it cannot rebuild. An operation in
flight, or an open socket, is redone from the call that started it. A
divergence stops the resume and leaves the journal as it was. With the
same program bytes and hd version, that would be a host bug.

**Durable timers** (question 4). Under `--durable` the host injects a
`Clock` provider whose `sleep!(d)` reads the wall clock and waits until
`now + d`. The clock read is a recorded row before the timer's own call.
After a crash, the cut falls at the timer, replay serves the old clock
reading, and the live wait is only the time left.

**Refusals** (tier 1): a program that imports thread spawn, workers or a
server listener is refused at start with one diagnostic. Their host calls
are not in one journal. `--durable` is wasmtime only. Node already has the
recorder (`host/journal.ts`) and follows in tier 2.

**Tier 2: the hd workflow host.** It is a long-running wasmtime process
that hosts many runs:

| Part | What it does | Like |
| --- | --- | --- |
| Store | Journals, snapshots and timers in SQLite, later Postgres with leases | DBOS, Obelisk |
| Group commit | One sync covers the rows of every run that wrote since the last one | Postgres WAL |
| Snapshots | Memories and globals saved at quiet points (nothing in flight, no open resource); recovery loads one, then replays the tail | `session.rs` `Checkpoint`, Golem |
| Suspension | A run waiting only on timers or signals is saved and dropped from memory | Restate, Vercel, Trigger.dev |
| Injected providers | `Clock` (durable timers), `Http` (sends an `Idempotency-Key` derived from the run id and row), a new `Signals` capability for outside events | Restate awakeables, Vercel hooks |
| Versions | Each run keeps its program bytes; a deploy starts new runs on new code | Vercel, void.cloud, Restate |
| Retention | Finished runs are deleted after a set time; snapshots let old rows go | Temporal, Cloudflare |

`Signals` and the idempotency key are new std API. They get their own
signature package when tier 2 is designed in detail.

## Cost

Tier 1, by component (estimates before building):

| Component | Change |
| --- | --- |
| Code removed | none |
| Code added | ≈150 lines `hd_run` (file sink, cut), ≈300 `hd_run_wasmtime` (durable run, resume over the session's replay), ≈200 `hd_command` (flags, `hd resume`), plus tests |
| Compile time, Wasm size, web compiler gzip | none: no compiler, std or spec-language change |
| A run without `--durable` | none: `journal` stays `None` |
| A durable run | one write and one sync per host call; deliberately unoptimized |
| Resume | replay of every row (compute only, no I/O waits), plus one rewrite of the journal |
| Disk | the bytes the host delivered, plus about 10–20 bytes a row ([live-execution §4.6](../compiler/live-execution.md#46-size-and-growth)) |

Resume cost grows with the whole journal; tier 1 accepts that (owner:
"do not optimize"). Tier 2's snapshots bound it by the rows since the
last snapshot, plus the memory size. The per-row sync is replaced by
group commit. No compiler gap was hit: every example here passes
`hd check`.

## Appendix A. Stress Test

Real workflows rewritten in hd. Each one passes `hd check` on main
(`hd 0.0.11`); the shared `post!` helper is the one from the proposal.

```hd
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

| Case | What happens | What the design does |
| --- | --- | --- |
| `welcome`: crash during the email send | The user and the LLM replies are served from the journal; the send is redone | Fine. The LLM is not billed twice. |
| `transfer`: crash after the bank applied `withdraw` but before its row was synced | `withdraw` runs again: a double debit | At-least-once (question 2). Tier 1 documents it; tier 2's `Http` sends an idempotency key, which banks and Stripe dedupe. Temporal, Golem and Cloudflare all ask for the same thing. |
| `publish`: crash 3 hours into a 10-hour wait | The cut falls at the timer; replay serves the old `now()` | The wait is 7 hours (question 4) |
| `join!` of three fetches; crash with two done and one in flight | The cut falls at the earliest unfinished fetch's start | Fetches started after it are redone too. This is correct, but wasteful under heavy concurrency. Tier 2 can cut per operation. |
| A database connection held for the whole run | The cut falls at its open, near the start | Almost everything is redone. Tier 1 accepts this. The pattern to teach: a `using` scope per step. In tier 2, injected providers own connections. |
| Polls every second for a week | 604,800 clock and timer pairs; resume replays all of them | Slow in tier 1. Tier 2 snapshots cover it, like Temporal's continue-as-new or Golem's snapshots. |
| hd upgraded between the crash and the resume | The host ABI may differ | Refused, naming the version that can resume (question 6). Tier 2 keeps old host versions until their runs drain, as Restate drains old deployments. |
| `program.wasm` edited by hand | The hash differs from the journal header | Refused |
| Two `hd resume` at once | The second cannot take the lock | Refused, with the holder's pid |
| Disk full while writing a row | The row is not durable | The run stops with no `End`, and can be resumed once there is room |
| A secret in an HTTP reply or in `Env` | It is stored in the journal | Files are created `0600`, stated in the docs. Tier 2 encrypts at rest. |
| Reads stdin interactively | Earlier lines come from the journal; new reads come from the new stdin | Works |
| `Random` draws | Recorded, so replay gets the same values | Works; secrets drawn from random are also in the journal (as above) |
| A line printed, then a crash before its row synced | The line is printed again | At-least-once output, documented |
| Panics | Records `End(Trapped)`; resume reports it | No automatic whole-run retry, like Temporal's default |
| A thread or worker, or `listen` | Their calls are outside the main journal | Refused at start (question 7) |
| A wall-clock jump during a durable sleep | The deadline is wall time | The wait follows the jump. Temporal and Cloudflare timers behave the same. |

## Appendix B. Prior Art, With Code

**Temporal** ([determinism](https://docs.temporal.io/workflow-definition), [limits](https://docs.temporal.io/workflow-execution/limits), [versioning](https://docs.temporal.io/worker-versioning)).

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
- I/O lives in activities, which are retried.
- History is capped at 51,200 events or 50 MB (warning at 10,240 or 10 MB). Past that, continue-as-new.
- Versions are Pinned or Auto-Upgrade with patching.
- hd takes replay and the divergence check. It does not need the workflow/activity split, because hd's determinism comes from the language rather than from a sandbox.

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

- The workflow function re-runs from the start against an event log of step results, in a sandbox that fixes `Math.random` and `Date`.
- Hooks with tokens deliver outside events. `sleep("1d")` suspends with no compute.
- Running workflows stay on their original deploy.
- Storage is a pluggable "World": a local `.workflow-data/` directory, Vercel, or community adapters such as Postgres.
- hd takes the World idea (one journal contract, several stores) and version pinning. It doesn't need directives: hd sees every effect at the host boundary, where JavaScript code can reach effects that no runtime sees.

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

- Named steps are memoized; the entrypoint runs again on resume, so its transforms must be deterministic.
- An instance stays on the deployment it started on, through sleeps, deploys and rollbacks.
- Limits: 1,024 steps on the free plan, 25,000 on paid; 30 days of retention.
- Cloudflare's rules ask for idempotent steps, with the check done before the non-idempotent call.
- hd takes deadline timers (`sleepUntil`) and deployment pinning.

**Restate** ([durable execution](https://docs.restate.dev/concepts/durable_execution), [versioning](https://docs.restate.dev/operate/versioning)).

```ts
const orders = restate.service({
  name: "orders",
  handlers: {
    process: async (ctx: restate.Context, order: Order) => {
      await ctx.run("charge", () => charge(order, ctx.rand.uuidv4()));
      await ctx.sleep({ hours: 24 });          // durable timer; the handler suspends
      await ctx.run("remind", () => remind(order));
    },
  },
});
```

- The server journals each step's result. A retry replays the journal and skips completed steps.
- An idempotency key on the request dedupes duplicate invocations.
- Deployments are immutable endpoints; old ones drain their in-flight invocations.
- hd takes suspension while waiting, keys derived from the journal position, and draining old versions.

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
- About 1,000 steps a second per Postgres vCPU; 20K a second on 16 vCPUs.
- Recovery resumes from the last completed step. With versioning, a workflow recovers only on compatible code.
- hd takes the store with no orchestration server (SQLite, then Postgres) and the cost model of one write per step.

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

- This is the closest design to hd's. Golem keeps an append-only oplog of a Wasm guest's host calls.
- Recovery starts a fresh instance, replays the oplog and continues live. An incomplete call is repaired at its own start and may run twice. Golem says exactly-once needs duplicate-safe peers.
- Snapshots are opt-in, saved and loaded by the guest's code (JSON), and bound replay.
- Updates either replay on the new version, or load a snapshot.
- hd takes host-boundary journaling with no step syntax and the in-flight rule. hd's snapshots can be memory images instead, because hd owns the host.

**Obelisk** ([execution log](https://obeli.sk/docs/latest/concepts/execution-log/), [workflows](https://obeli.sk/docs/latest/concepts/workflows/)).

- A Wasm workflow engine. Workflows are deterministic and replayed from an event log; activities are Wasm components that are retried.
- Each log event has a version number used for optimistic concurrency: an executor must name the current version to append. Persistent sleep goes through join sets.
- hd takes the optimistic append token for tier 2's multi-node leases.

**Trigger.dev** ([how it works](https://trigger.dev/docs/how-it-works)).

```ts
export const parent = task({ id: "parent", run: async () => {
  const result = await child.triggerAndWait({ n: 1 }); // the parent is checkpointed
  await wait.for({ minutes: 5 });                      // here too, with CRIU
  return result;
}});
```

- Process-level checkpoint and restore with CRIU while waiting. There is no replay.
- hd's tier 2 suspension does the same at the Wasm level, with a memory image only, which is far smaller than a process image.

**AWS Lambda durable functions** ([guide](https://docs.aws.amazon.com/lambda/latest/dg/durable-functions.html)).

- Steps with built-in retries and progress checkpoints, and waits that suspend with no compute charge, for up to one year.
- This is the same model as Vercel's, inside Lambda.

**Azure Durable Functions** ([orchestrations](https://learn.microsoft.com/azure/azure-functions/durable/durable-functions-orchestrations)).

```js
df.app.orchestration("transfer", function* (context) {
  yield context.df.callActivity("withdraw", context.df.getInput());
  yield context.df.createTimer(new Date(Date.now() + 86400000));
  return yield context.df.callActivity("deposit", context.df.getInput());
});
```

- Orchestrators replay from history. `yield` marks the points where they can suspend.
- "Eternal" orchestrations use continue-as-new.
- hd's `!` plays the role of `yield`, and the type checker enforces it.

## Appendix C. Alternatives Considered

- **Explicit steps** (Temporal activities, Restate `ctx.run`, Vercel `"use step"`, Cloudflare `step.do`). These frameworks need step markers because they cannot see a JavaScript or Go program's effects. hd can see every effect at the host boundary, so markers would add syntax and make users responsible for wrapping effects correctly. This stays open only as a way to coarsen steps, if journals grow too large.
- **Snapshots only, no journal** (Trigger.dev's CRIU). A snapshot needs a quiet point. A crash between two snapshots loses the calls in between, so a journal is still needed. Snapshots are kept as a tier 2 optimization.
- **Injecting into Temporal, Restate or Vercel first.** Each hd host call would become one of their steps or events. A long hd run makes many host calls and would hit Temporal's 51,200-event cap or Cloudflare's 25,000 steps. Each step would also cost a network round trip instead of a local append. hd's own host keeps the journal in its native format and works offline. Its store interface stays open for an adapter later (question 8).
- **Postgres from day one** (DBOS). This adds a dependency on a single machine. Tier 1 uses a file; tier 2 uses SQLite, then Postgres.
- **Patching running workflows** (Temporal's `patched`, DBOS patching). This needs a versioning API in the language. Pinning needs none.

## Appendix D. Today In hd

- **The journal** (`crates/hd_run/src/journal.rs`): `Header`, `Input`, `Call`, `Finish`, `Wake`, `Block`, `Abort`, `Cancel` and `End` rows. Each row carries a CRC, and a torn tail is cut. Its header says "resume (§6) is not built".
- **Replay** (`crates/hd_run/src/replay.rs`): serves an input's calls and wakes, and stops at the first divergence. The wasmtime host calls it from the import dispatch (`host/link.rs`, `serve`). A served call returns no live directory or server object, which is why resume must cut before any open resource.
- **REPL rebuild and checkpoints** (`crates/hd_run_wasmtime/src/session.rs`): replays inputs with the recorder on. Its `Checkpoint` captures memories, numeric globals and the table length. Node has the same recorder in `host/journal.ts`.
- **The design**: [live-execution §4–5](../compiler/live-execution.md#4-the-journal). It has no resume section (§6).
- **Spec**:
  - [`req.determinism.*`](../../spec/lang/11-requirements-and-suspension.md#determinism);
  - [`req.runtime.library`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.library) and [`req.runtime.explicit-provider`](../../spec/lang/11-requirements-and-suspension.md#r-req.runtime.explicit-provider): the host's entry configuration chooses providers, so a durable host may inject its own `Clock`;
  - [`module.init.histories`](../../spec/lang/10-modules.md#r-module.init.histories).
- **Users are told**: the guide's "As a workflow (work in progress)", and the limitations row "write the steps as `!` functions, and keep your own record of finished steps". Goals are in [use-scenarios](../use-scenarios.md#durable-workflows-and-recovery).

## Appendix E. Details

**Runtime and host.**
- **Object layout:** unchanged.
- **Host ABI:** wasmtime first. Node already has the recorder and follows in tier 2. Native builds are out.
- **Suspension and cancellation:**
  - A `Cancel` row is recorded as today.
  - Ctrl-C under `--durable` exits without an `End` row (question 5).
  - `hd resume --cancel ID` replays the run, then delivers the cancel live.
- **Failure and cleanup:** a torn tail is cut. A resume that diverges keeps the old journal, because `journal.new` is renamed only after a full replay.
- **Footprint:** one open file per run.
- **Sandbox and grants:** grants come from `run.json`. `--cap` is refused on resume, so a resume cannot widen a run's grants.

**CLI.**
- `hd run --durable FILE [ARGS]` prints the run id and runs the program.
- `hd resume ID` resumes a run. `hd resume` with no id lists runs: id, program, started, status (running, interrupted, finished, cancelled) and rows.
- `--json` uses the same shape as other listings.
- Exit status: a resume exits with the program's status. A refused resume (locked, finished, wrong version, divergence) exits 1, with one diagnostic line.
- Runs live in `.hd/runs/` beside `hd.toml`, or beside the file for a single file. `hd clean` doesn't touch them.
- Conformance cases go in `spec/cli/command-line.md` (via `spec-update`, after approval).

**Tier 1 phases** (about an hour each, each with its test):
1. Header with the program hash; a file sink on `Recorder` that syncs each row. Test: a child killed by pid leaves a journal that decodes up to its last whole row.
2. `hd run --durable`: the run directory and the refusals. Test: a finished run's journal ends with `End`; a program that spawns a thread gets the refusal.
3. The cut (`hd_run::durable::cut`). Unit tests on rows: all finished; one pending; an open resource; a torn tail.
4. Resume: silent replay into `journal.new`, the rename, then live. Test:
   - a three-step program blocks on stdin after step 2, and is killed by pid;
   - after the resume, steps 1–2 are not redone and the output matches an uninterrupted run.
5. Durable `Clock`. Test: on the test host's clock, a 10 h sleep cut at 3 h resumes and waits 7 h.
6. `hd resume`: listing, the lock, a finished run, a wrong version and `--cancel`. CLI conformance cases.
7. Docs: the guide's workflow section, the limitations row and live-execution §6.

**Tier 2 phases** (each a lane task, designed in detail after tier 1):
1. A store interface, with SQLite;
2. group commit;
3. snapshots at quiet points;
4. suspending waiting runs, with a timer wheel;
5. the injected `Http` idempotency key and `Signals` (needs a std signature package);
6. Postgres with optimistic append tokens;
7. a Restate adapter prototype, if wanted.
