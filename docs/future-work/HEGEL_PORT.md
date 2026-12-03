# Porting Hegel's Engine Into `std.testing`

Status: **accepted 2026-12-02** by the owner after eight
external reviews; domain: `std.testing` property engine, runtime and host.
**Stage order and Q1 to Q11 decided by the owner** (see Owner Decisions). Stages 1 to 3 are built (#2551, #2557, #2563): typed choices, origins and replay, one std-only engine in hd with the Rust and TS shrinkers deleted, and Hegel's span passes, scheduler and execution cache. Its follow-ups are built: threaded shrinking (#2554), the stored engine image (#2561), and one node per integer with Hegel's `redistribute_integers` (#2565). Stage 4 waits on benchmarks; stage 5 is not started. Rules it changes:
[spec/std/testing.md#property-tests](../../spec/std/testing.md#property-tests),
[#draw-limit](../../spec/std/testing.md#draw-limit),
[#runner-capabilities](../../spec/std/testing.md#runner-capabilities).
[`flow.panic.def`](../../spec/lang/06-control-flow.md#r-flow.panic.def)
is not changed before stage 4.

## Owner Decisions

Owner, 2026-12-01 and 2026-12-02, each question asked on its own (PR
#2544); the owner's words in quotes:

1. "The review's order": (1) typed choices, outcomes, replay semantics and
   failure identity; (2) today's engine ported into hd, keeping
   fresh-instance isolation, deleting the Rust and TS shrinkers; (3)
   Hegel's span shrinker, scheduler and execution cache; (4) in-instance
   reuse, later, as its own design with a recovery contract; (5) the
   database and health checks.
2. Panic rule "unchanged for now": `flow.panic.def` stays, and there is no
   `catch_panic` before stage 4.
3. `shrink=` counts "attempts", the public budget. Internally there are
   also max improvements, max stall and a deadline.
4. "Shrink deterministic traps; timeouts opt-in": a trap shrinks through a
   restart; a timeout does not unless the test opts in.
5. "One logical integer, no BigInt": one integer choice covers the full
   `i64` and `u64` domains, with no two-half encoding.
6. "A continue bit per element" in every collection.
7. "Typed entries keyed by origin, versioned", plus a secondary corpus.
   **Amended 2026-12-02, "drop with a notice":** stage 1 adds a format
   version header. A file with no header is ignored, with the notice
   "Ignoring a regression entry from an unsupported format. The property
   will run with normal generation." Nothing promises the failure is found
   again: generation itself changes. No legacy decoder and
   no migration.
8. "Growth-OK for the core engine; ancillary features later": state
   machines, targeting, regex, grammar and date draws wait for their own
   decisions.
9. `assume(false)` **returns** (2026-12-02). Re-asked the same day with the
   third review's evidence and kept: "Returns, never mask fatal". After a
   discard, only an ordinary panic counts as a discard. A timeout, heap
   exhaustion, stack overflow or engine fault reports as itself.
10. A case that tries to draw past its limit is **`DrawLimitExceeded`**
    (2026-12-02): its body is skipped and it does not count toward `cases`.

11. A shrink attempt that **passes keeps its instance**, in stage 2
    (2026-12-02); only a failing attempt gets a fresh one. A would-be
    improvement that was not first in its instance is rerun fresh before it
    is accepted. A passing attempt then costs 7.5 µs instead of 78 on
    Wasmtime and 11.9 instead of 283 on Node.

## The Proposal

The property engine moves into `std.testing`, written in hd. Both hosts run
the same engine, and the Rust and TypeScript planners and shrinkers go.
Choices become typed nodes with spans; every case ends in a typed outcome;
a failure is identified by its origin, and shrinking keeps that origin.
The engine is a std-only Wasm module, compiled once per toolchain and
cached, instantiated once per worker and reused across properties. It
never runs user code and never shares the program's memory. Each request
runs in a disposable instance of the test module, so a failure never takes
the engine with it. Passing cases share an instance, as today. Every failing case and
failing shrink attempt runs fresh; a passing shrink attempt keeps its
instance (Q11, a heuristic). Hegel's
shrinker, scheduler and cache follow; reuse after a panic comes later.

```text
# lib/std/testing/engine.hd, stage 2: a std-only module, one instance per
# worker; each request runs in a disposable instance of the test module.
fn run_engine(spec: PropertySpec) -> void $ TestEngine:
    engine := Engine.start(spec, $.use(TestEngine).log())
    while engine.next_request():
        outcome := $.use(TestEngine).execute(engine.request())
        engine.consume(outcome)   # each outcome exactly once
    engine.report()

# The execution instance runs one request against the property.
fn run_request![T < Debug, R, $ Q](
    gen: fn(&mut Choices) -> T,
    prop: fn!(T) -> R $ Q,
) -> void $ Q + TestExecution:
    request := $.use(TestExecution).request()
    while request.next_case():
        c := request.choices()    # draws land in the host-readable buffer
        value := gen(c)
        if c.valid():             # not discarded, draw limit not exceeded
            prop!(value)          # a panic or trap ends this instance only
        request.conclude(c)       # Passed, Discarded or DrawLimitExceeded
```

## Problems It Solves

**1. Shrinking cannot delete a list element.** A list draws its length
first, so deleting an element's draw shifts every later one.
`assert(total(xs) < 3000)` over `List[i64]` in `0..=1000` shrinks to
`[0, 0, 0, 0, 0, 1000, 1000, 1000]` with the default budget of 500. The
minimal input is `[1000, 1000, 1000]`. With a continue bit and a span per
element (stage 1), Hegel's `delete_spans` (`shrinker/spans.rs:68`, stage 3)
deletes an element and its bit together.

**2. Shrinking stops short on numbers.** A list of 0 to 60 integers fails
when it has 30 or more items and an odd sum. Shrinking ends at
`[0, …, 0, 601]` after 250 attempts, and needs about 1,300 to reach
`[0, …, 0, 1]`. Stage 3 brings Hegel's pass scheduler
(`shrinker/scheduling.rs:126`), execution cache (`exec_cache.rs`) and
integer search (`shrinker/integers.rs:187`).

**3. Shrinking can slip to a different bug.** A property that fails at one
`assert` for large inputs and at another for small ones shrinks today into
the second failure, because any failure counts. With failure identity
(stage 1), a candidate counts only if it fails at the same origin.

**4. The engine exists twice**, in `testing/property.rs` and
`host/cases.ts:404-700`, kept in step by hand. Stage 2 leaves one, in hd.

## How It Works

**Outcomes and failure identity (stage 1).** Every case ends in one of
`Passed`, `Discarded`, `InvalidReplay`, `DrawLimitExceeded`,
`Failed(origin)` or `Trapped(origin)`. `Failed` is a panic; `Trapped` is a
trap with no panic. An origin is `{category, site, caller: Option<site>}`,
compared as raw Wasm frames within a run; resource exhaustion uses the
outermost body frame ([Failure Origins](#failure-origins)). With
`expect_panic=`, a `Failed` of that category passes, unshrunk and unsaved.
Shrinking accepts a candidate only if its outcome has the target origin and
its recorded nodes are strictly simpler.

**Typed choices (stage 1).** A choice is a node: a kind (integer, bool,
float, bytes, string), its constraint and a value. One integer kind covers
every `i64` and `u64` range. Each collection element is a span after a
continue bit. Exact replay (reproduction, validation, saved entries) turns
any mismatch into `InvalidReplay`; guided replay (shrink candidates) takes
the simplest value or drops the extra ([Typed Choices](#typed-choices)).

**The draw protocol.** Draws go into a byte-bounded buffer in the
execution instance's memory, each node written before the length moves,
so a trap leaves a readable prefix, as after `choose([])`. A node that does
not fit makes the case `DrawLimitExceeded`. The header holds the status.

**Outcome precedence**, highest first, the same on both hosts:
(1) an engine fault; (2) a fatal trap or resource exhaustion (Q9: never
masked); (3) the first of `InvalidReplay`, `Discarded` and
`DrawLimitExceeded` set during the case, so draws past the limit after a
discard leave it `Discarded`; (4) an ordinary failure, `Failed` or
`Trapped`; (5) `Passed`. So an exact replay that runs out of nodes and
then panics on its fallback value stays `InvalidReplay`. Replay validity
is also kept apart from the outcome: each execution yields
`{outcome, replay_valid, trace}`. A fatal outcome is always reported, but
an exact replay counts as a reproduction or validation only when
`replay_valid` holds. An invalid replay that then exhausts the heap reports
the exhaustion and validates nothing.

**`assume` returns `bool`.** `c.assume(false)` sets the status to
`Discarded`, spends the draw limit
([`std-testing.limit`](../../spec/std/testing.md#r-std-testing.limit)), and
returns `false`, so a generator can return early; the body is skipped.
After a discard an ordinary panic is still a discard, and anything fatal
reports as itself (Q9; accepted costs in
[Appendix A](#appendix-a-stress-test)).

```text
fn positive(c: &mut Choices) -> i64:
    n := c.int(-100..=100)
    if !c.assume(n > 0):
        return 0   # the case is discarded; this value is never used
    1000 / n
```

**Where the engine lives (stages 2 and 3).** In a standalone std-only
engine module (option (c)), beside disposable instances of the test
module: about 1 µs per attempt, with passes ported as Hegel writes them.
The engine handles only nodes and outcomes; values of type `T` exist only
in the execution instance, so it needs no user types. Unlike a second copy
of the test module (option (b)), it runs no user initialization, never
shares a threaded program's imported heap, and takes no slot from the
test pool. A serialized continuation (option (a)) costs 2 to 5 µs per
attempt and about 370 more lines. Estimates, priced in
[Engine Placement](#engine-placement); no owner decision changes.

**Attempts are transactions.** A panic can come before any checkpoint.
Each attempt: *prepare* (select, advance the scheduler), *commit* the
pending attempt to the host, *execute* (the instance may die), *complete*
(the host records the outcome), *resume* (consumed exactly once). The
continuation, a pass's local state included, is the engine's live memory
([Attempts And Traps](#attempts-and-traps)).

**Traps by kind.** After a synchronous trap (Wasmtime's epoch timeout
included) the host reads the buffer, and the engine lives on. Without
`shrink_timeouts=true`, a timeout during shrinking ends the shrink on
both hosts, so both report the same counterexample. On Node a
timeout stops the whole worker, engine included. Shrinking then **stops**
and reports the best validated counterexample: no rebuild of the engine
from logs. **Timeout shrinking on Node is deferred**: `shrink_timeouts=true`
shrinks timeouts on Wasmtime, whose epoch trap leaves the buffer
readable. On Node it acts like the default until the execution worker
publishes its draw buffer outside itself (a `SharedArrayBuffer`), so that
a timed-out candidate's trace survives. A process-level failure keeps nothing.

**Validation boundaries.**

1. *Discover:* batches of cases share an execution instance, as today
   (`std-testing.prop.shared-instance`); the host reads a failure's buffer.
2. *Reproduce:* exact replay in a fresh instance. A pass is reported
   state-dependent (`std-testing.prop.state-dependent-failure`). A failure
   at another origin B gets a second fresh replay. If B shows again, the
   discovery origin A is reported state-dependent and B is shrunk.
   **Nondeterminism** is reported only when the two fresh replays
   disagree. The target is never retargeted silently.
3. *Shrink:* a failing candidate runs fresh, and a passing one keeps the
   instance (Q11). The chain keeps each improvement's recorded nodes, not
   the candidate. **Q11 is a heuristic, not an isolation guarantee.** A
   reported counterexample is always validated fresh, so it is never
   fabricated. But leftover state can make a failing candidate pass in a
   reused instance, so a stateful property may shrink less well. The
   cache contract: a fresh outcome holds for the whole shrink session; a
   reused outcome is a heuristic observation, marked *reused*, which a
   later pass may retry; a reused outcome never suppresses a fresh run.
   When step 2 has found state dependence, that test shrinks **strictly**,
   with every attempt fresh, as today. So does a failed confirmation:
   a provisional improvement that failed in a reused instance and passes
   fresh is direct evidence of state dependence, and the rest of the
   shrink runs strict. State dependence may never be found, so `hd test --shrink-fresh` forces strict shrinking for a run
   (owner, 2026-12-02: a CLI flag, not a per-test option). It is the
   baseline for benchmarking shrink quality.
4. *Validate:* exact replay of the final improvement, fresh. On a miss the
   host walks back the chain; before stage 4 the only cause is
   nondeterminism.

**Budgets.** `shrink=` caps shrink attempts (default 500). The engine also
stops at 500 improvements, a stall limit and a 300 s deadline, as Hegel
does (`core/mod.rs:114`, `:121`, `shrinker/mod.rs:532`). A timeout shrinks
only with `shrink_timeouts=true`. A case that uses exactly its draw limit
runs its body. `DrawLimitExceeded` counts against the 10 × `cases` discard
limit until stage 5, so a generator that always overruns ends.

## Stages

Each stage lands on its own, with Growth-OK for its feature list. Lines are
estimates; detail and phases are in [Appendix E](#stages-in-detail).

| Stage | Deliverable | Lines | Deletes | Tests |
| --- | --- | --- | --- | --- |
| 1 | typed nodes, spans, continue bits, outcomes, origins, byte-bounded draw buffer, versioned regression file; host shrinkers work on node indexes and check origin | +630, −210 | `Choices.next`, `next_edge`, `fresh`, `offset`, the two-half `u64` path, the old-format reader | exact replay requesting an extra draw is `InvalidReplay`; full `i64`/`u64` ranges; float order; slipping-bug keeps origin; a generator trapping before its first draw reproduces from the empty prefix; over the draw limit, the body never runs; exactly the limit, it runs; a different reproduction origin gets a second fresh replay: agreeing replays shrink the reproduced origin, disagreeing ones report nondeterminism; a headerless regression file is ignored with a notice |
| 2 | engine in hd, a std-only module: plan, three passes, budgets, transactional attempts, validation boundaries, `TestEngine` capability | +820, −930 | Rust and TS runners and shrinkers: `property.rs`, `runner.rs` property path, `cases.ts` planner and shrinker, `PropertyRunner` | every property fixture unchanged; every shrink attempt panics and the scheduler still progresses; a timeout ends the Node context and shrinking stops with the best validated counterexample; a stateful property (`counter += 1; assert(x >= 10 || counter > 1)`) shows Q11's missed improvement and shrinks strictly once state dependence is found; a fixture whose state dependence first appears as a failed confirmation during shrinking switches to strict; outcome precedence on both hosts (exact replay out of nodes then panic stays `InvalidReplay`; discard then heap exhaustion reports exhaustion); walk-back fixture; `expect_panic` property |
| 3 | Hegel's span passes, scheduler, execution cache | +920, −120 | stage 2's three passes | list-sum probe reaches `[1000, 1000, 1000]`; body runs equal distinct candidates plus fresh confirmations; a guided candidate that normalizes to a known trace is no new improvement |
| 4 | in-instance reuse, its own design | about +350 | none known | see its section |
| 5 | database keyed by origin plus secondary corpus; health checks | +380, −70 | stage 1's one-entry file path; the 10 × `cases` discard rule | FilterTooMuch thresholds; primary and secondary replay |

## Stage 4: In-Instance Reuse

Stage 4 catches a panic as a Wasm exception, so failing cases and shrink
attempts reuse their execution instance; the engine instance is never
inside the catch. It is its own design, after stage 3, and must cover
([Appendix E](#stage-4-in-detail)):

- **Three checks, kept apart:** runtime integrity (loans, tasks, scopes,
  handles), case isolation and shrink validity; final replay answers only
  the last. Equal loan counts are not equal state, and an interrupted
  mutation can break invariants a completed one keeps.
- **A recovery contract** for each: prove it untouched, restore it, or
  restart. `heap-exhausted` stays a trap, under a hard heap limit.
- **Async, failure surfacing, and a re-measurement** on hd's real stack
  before any speedup claim.

## Cost

Per discovery case: generator and body, O(choices) buffer writes, a
share of one crossing per batch. Per shrink attempt: one fresh instance,
O(choices) copied each way, one cache lookup. Per validation: one replay,
plus at most one per improvement on a walk-back. Under Q11, each
provisional improvement costs one fresh confirmation, whether or not it is
confirmed. `shrink=` counts every execution, confirmations included. The
report keeps four counters: `attempts` (executions, confirmations
included), `improvements` (validated), `cache_hits` (not executed) and
`validation_runs` (reproduction and final validation). Per run: O(attempts) log
and cache entries for one shrink session. Nothing scales with the package.

| Component | Lines | Runtime | Size |
| --- | --- | --- | --- |
| Stages 1, 2, 3, 5 (core engine) | +2,750, −1,330; net +1,420 | attempts fall; attempt cost below | none |
| Stage 4 | about +350 | to be measured | `hd` binary +197 KB (Wasmtime `gc`, `gc-drc`) |
| End state | net about +1,770 | | web compiler unchanged; the playground fetches the prebuilt engine module with the std bundle; the only compiler gap (Wasm exceptions, a TIR catch) is stage 4's |

**Cost before stage 4.** Is the port faster without catching panics? Per
attempt, no: a failing case or shrink attempt still costs a fresh
instance, 78 µs on Wasmtime and 283 µs on Node, plus about 1 µs for the
engine crossing. Three things get faster in stages 1 to 3:

- *Fewer attempts,* from span shrinking, pass ranking and the cache.
  Unmeasured; the metric below measures it.
- *Discards stop costing an instance* (Q9): 7.5 µs instead of 78 on
  Wasmtime, 11.9 instead of 283 on Node.
- *Passing shrink attempts keep their instance,* by Q11. With
  a share p of passing attempts, a mean attempt is p × 7.5 + (1 − p) × 78
  µs on Wasmtime. At p = 0.8 that is 22 µs instead of 78, and 66 instead
  of 283 on Node, before the fresh confirmations (one per provisional
  improvement, confirmed or not). The mix is unmeasured: lane 399 counted attempts, not their outcomes.
  Stage 2 logs it.

**The metric.** Each stage reports *time to a counterexample of comparable
quality*: wall time until the engine holds a counterexample whose sort key
is at or below a reference, with attempts beside it. The references are
today's final results on the two probes, `bench/metrics/fixtures/proptest-perf`
and `examples/dogfood/calc.hd`. Today the parity probe needs about 1,300
attempts, about 105 ms on Wasmtime (derived: 1,300 × 81 µs).

## Appendix A. Stress Test

Each row is a case the engine must handle, with what happens today
(measured or read in the code) and what the design does, by stage.

| Case | Today | Design |
| --- | --- | --- |
| Probe: odd sum of 30+ items | about 1,300 attempts to `[0,…,0,1]`; 109 ms Wasmtime, 381 ms Node | stage 3: fewer attempts through the scheduler and integer search; projected, not measured |
| Probe: list sum ≥ 3000, budget 500 | `[0,0,0,0,0,1000,1000,1000]` | stage 3: `[1000,1000,1000]` |
| `assert` A fails for big inputs, `assert` B for small | shrinks into B | stage 1: candidates failing at B are rejected; reports A |
| Discovery fails at A, the fresh reproduction at B | shrinks whatever fails | a second fresh replay: if it fails at B again, A is reported state-dependent and B is shrunk; nondeterminism only when the two fresh replays disagree |
| Shared `check(x)` helper asserts for two callers | one site | `caller` tells the two failures apart |
| `choose([])` panics inside a generator | trap; each draw was a `record` host call, so the prefix survives | the buffer holds the prefix with no host call per draw |
| A generator traps before its first draw | trap | the empty prefix replays exactly and reproduces |
| Recursive function overflows the stack for big inputs | trap, fresh instance per attempt | origin: category plus outermost body frame; shrinks through restarts |
| `timeout=` expires mid-case | epoch trap (Wasmtime), worker stopped (Node) | `Trapped(time-limit)`, unshrunk unless `shrink_timeouts=true` |
| A shrink candidate hangs and Node stops the worker | worker stopped | shrinking stops and reports the best validated counterexample; Node timeout shrinking is deferred |
| Every shrink attempt panics | each in a fresh instance | each outcome consumed once; the scheduler moves on |
| Generator divides by a value `assume` just rejected | `assume`'s panic ends the case first | `assume` returns `false`; the division's panic is ordinary, so a discard |
| `c.assume(false)` then `while true` | the panic ends the case | accepted cost: runs to `timeout=` and reports a timeout; with no `timeout=` and no `--time-limit` it hangs (`cli.limit.none`) |
| `c.assume(n > 0)` then a loop on `n` | the panic ends the case | accepted cost, as above; `if !c.assume(n > 0): return 0` avoids it |
| `c.assume(false)` then a huge allocation | the panic ends the case | accepted cost: `heap-exhausted`, reported as itself |
| Nested or derived `Arbitrary` hands a rejected value to its parent | the panic ends the case | accepted cost: the parent runs on it; an ordinary panic is a discard, a fatal one reports |
| `assume(false)` in 90% of cases | each discard a panic and a fresh instance | returns; no instance lost; FilterTooMuch in stage 5 |
| Generator uses exactly its draw limit | body runs | body runs |
| Generator loops `while c.bool()` past its limit | simplest `false` ends it; body runs | `DrawLimitExceeded`, body skipped; counts against 10 × `cases` until stage 5 |
| `it_prop(..., expect_panic="explicit-panic")` (`derived-arbitrary-no-finite-*`) | passes on the panic | `Failed` of that category passes; no shrinking, no regression file |
| `int(0..=18446744073709551615)` on `u64` | two halves; a value moves between halves | one node, index = value; shrinks to 0 |
| `float()` returns `-0.0`, NaN or `-inf` | fixed specials | Hegel order; `0.0` simpler than `-0.0`; one canonical NaN |
| `c.int(0..=n)` after `n` shrinks below the saved value | the stream value is clamped | guided replay takes the simplest; exact replay is `InvalidReplay` |
| Guided candidate normalizes to a trace already seen | not applicable | a fresh observation supersedes a reused one and may become an improvement; only an already accepted improvement is deduplicated unconditionally |
| Saved entry after the generator changed shape | replays whatever it reads | exact replay; `InvalidReplay` moves it to the secondary corpus (stage 5) |
| Saved file in today's headerless format | replayed first | ignored with a notice (Q7, amended); the property runs with normal generation, with no promise the old failure recurs |
| Property mutates a `*mut` counter captured before the loop | earlier cases' state leaks (`std-testing.prop.shared-instance`) | same in discovery; reproduction and failing attempts are fresh, but a reused passing attempt can hide a smaller failure (Q11); strict shrinking once state dependence is found, or with `--shrink-fresh` |
| Engine bug: a trap in the engine instance | trap | reported as an engine bug; no restart, never shrunk |

## Appendix B. Prior Art, With Code

**Hypothesis** runs every case and shrink attempt in-process. The test
wrapper turns an exception into a status on the case
([`core.py:1245`](https://github.com/HypothesisWorks/hypothesis/blob/b1841830afc2504199a6f7d2519f6b9db03742d7/hypothesis/src/hypothesis/core.py#L1245)):

```python
def _execute_once_for_engine(self, data):
    try:
        result = self.execute_once(data)
    except UnsatisfiedAssumption as e:
        data.mark_invalid(e.reason, location=e.location)
    except StopTest:
        raise
    except failure_exceptions_to_catch() as e:
        ...  # becomes data.mark_interesting(origin)
```

Its shrinker runs fifteen passes to a fixed point, re-sorted by success
([`shrinker.py:358`](https://github.com/HypothesisWorks/hypothesis/blob/b1841830afc2504199a6f7d2519f6b9db03742d7/hypothesis/src/hypothesis/internal/conjecture/shrinker.py#L358),
`fixate_shrink_passes` at `:883`). hd takes the pass design and origin
keying. Its in-process loop waits for stage 4; Python has no instance to
lose.

**Hegel** is the engine to port. A frontend pulls cases and reports each
status; the C example has no exceptions at all
([`examples/failing.c`](https://github.com/hegeldev/hegel/blob/5f62a97077fc0dbad2917871edc6551c6407fd9c/libhegel/examples/failing.c)):

```c
while (true) {
    hegel_test_case_t *tc;
    HEGEL_CHECK(hegel_next_test_case, ctx, run, &tc);
    if (tc == NULL) break;
    int64_t n;
    hegel_generate_integer(ctx, tc, 0, 100, &n);
    hegel_mark_complete(ctx, tc, n < 5 ? HEGEL_STATUS_VALID
                                       : HEGEL_STATUS_INTERESTING, ...);
}
```

The Rust frontend catches the panic with `catch_unwind` and keys failures
by panic location
([`run_lifecycle.rs:296`](https://github.com/hegeldev/hegel/blob/5f62a97077fc0dbad2917871edc6551c6407fd9c/frontends/rust/src/run_lifecycle.rs#L296)).
A replayed value that does not fit its draw puns to the simplest value
while shrinking and stops the case otherwise (`core/state.rs:3452`); hd's
guided and exact replay follow it. hd takes the engine and the origin
keys. Its engine-and-frontend split is the shape of hd's engine instance
and execution instances, with the host between them.

**proptest** catches each case's panic in-process; a `fork` feature runs
cases in child processes instead
([`runner.rs:258`](https://github.com/proptest-rs/proptest/blob/70cf37d46b7d83393b6ed94c611f8c52209f585d/proptest/src/test_runner/runner.rs#L258)):

```rust
let mut result = unwrap_or!(
    super::scoped_panic_hook::with_hook(
        |_| { /* Silence out panic backtrace */ },
        || panic::catch_unwind(AssertUnwindSafe(|| test(case)))
    ),
    what => Err(TestCaseError::Fail(...)));
```

A stack overflow aborts the process, so it is not shrunk unless `fork` is
on. hd shrinks it through the restart instead (Q4).

**quickcheck** does the same in one function
([`tester.rs:415`](https://github.com/BurntSushi/quickcheck/blob/eb00091c62db13b350253a5e8109b8667364117a/src/tester.rs#L415)):

```rust
fn safe<T, F>(fun: F) -> Result<T, String> where F: FnOnce() -> T {
    panic::catch_unwind(panic::AssertUnwindSafe(fun)).map_err(|any_err| ...)
}
```

Rust's unwinding runs drops, so these leak nothing. hd's panic skips drops
by rule (`flow.cleanup.panic`), which is why stage 4 needs a recovery
contract.

## Appendix C. Alternatives Considered

- **Recoverable panics first (lane 399's stage 1).** Faster attempts sooner,
  but a caught panic leaves loan flags, tasks, scopes and half-changed
  objects behind, and the first review found no contract for them. Moved
  to stage 4 by the owner's order.
- **A serialized engine continuation per attempt (option (a)).** Priced in
  [Engine Placement](#engine-placement): 2 to 5 µs per attempt and about
  370 more lines, with every pass rewritten as a resumable state machine.
- **Rebuilding a dead engine from a host-side attempt log** after a Node
  timeout. Rejected (sixth review): it recreates the continuation problem
  the engine module avoids. A Node timeout stops shrinking instead.
- **Migrating old regression files through execution** (third review).
  The owner chose to drop them with a notice (Q7, amended).
- **BigInt or a two-half integer encoding.** Owner Q5. A `u64` index
  covers every range hd has.
- **One length draw per collection.** Owner Q6; it blocks element deletion.
- **Running drops on unwind.** A cleanup landing pad in every function with
  owned locals: much larger code and a new path in every backend.
- **A region reset in `std.rt.alloc`.** The engine and the case share one
  size-class heap (`lib/std/rt/alloc.hd`); resetting the case's pages needs
  a second allocation mode.
- **Restoring a memory snapshot on Node.** O(heap size) per attempt, work
  proportional to total state.
- **Linking libhegel or keeping the engine on the host.** Ruled out by the
  owner's decision to port into hd.

## Appendix D. Today In hd

**Measurements (lane 399).** hd release build at `ddc010caf4` with
`--features wasmtime`, Wasmtime 49.0.2, Node 26.13.1 (V8 14.6.202.34),
Apple M-series, macOS. Each row is the median of 21 `hyperfine` runs of
`hd test --release --seed 1`, warm `HD_CACHE`, `__regressions__` removed
before each run. Per-item costs are differences between runs that differ
only in the count. The second probe, `fail<budget>.hd`, is this file with
`shrink=` set to 0, 250, 1,000 or 2,000; the first replaces the assertion
with `total(xs) < 3000`, items `0..=1000`, at most 20 of them:

```text
use std.testing.{Choices, it_prop_with}

fn ints(c: &mut Choices) -> List[i64]:
    c.list(60, fn(inner: &mut Choices) -> i64: inner.int(0..=1000000))

fn total(xs: List[i64]) -> i64:
    let s: i64 = 0
    for x in xs:
        s += x
    s

tests:
    it_prop_with("fail250", gen=ints, cases=100, shrink=250, prop=fn!(xs: List[i64]):
        assert(xs.len() < 30 || total(xs) % 2 == 0)
    )
```

| Cost | Wasmtime | Node |
| --- | --- | --- |
| Passing case, same instance (1 vs 2,001 cases) | 7.5 µs | 11.9 µs |
| Shrink attempt, fresh instance (budget 0 vs 250) | 83 µs | 298 µs |
| Shrink attempt (budget 250 vs 1,000) | 81 µs | 271 µs |
| Shrink attempt, brief's shape: 100 cases, budget 0 vs 50 | 78 µs | 283 µs |
| Fresh-instance overhead (attempt minus passing case) | about 75 µs | about 275 µs |
| A failing test's report, once per failing test | 15.3 ms | 14.0 ms |
| Throw and catch at stack depth 1, 20, 100 (not hd's stack) | 0.22, 0.82, 2.7 µs | 0.08, 0.17, 0.55 µs |
| Trap and new instance, one-function module | not measured | 44 µs |

The failure report's 15 ms is the same for a plain failing `it` case (24.8
against 9.8 ms), so it is not the property engine's. Throw costs come from
a hand-written module run under Wasmtime 50.0.1's CLI with `-W
exceptions=y` and under Node with no flags; stage 4 re-measures them on
hd's stack. V8 14.6 enables `--experimental-wasm-exnref` by default. Lane
399 did not count how many shrink attempts pass and how many fail.

**Projections, not measurements.** Lane 399 projected a shrink attempt at
about 10 µs on Wasmtime and 13 µs on Node with in-instance reuse (a passing
case plus a throw), so 1,000 attempts at about 10 ms and 13 ms instead of
81 ms and 271 ms. These add costs measured on different stacks. No stage
claims them until stage 4's re-measurement.

**Exceptions in hd's runtimes (stage 4 only).** Node: hd already requires
Node 26.13.1 (`crates/hd_command/src/node.rs`), which needs no flag.
Wasmtime 49.0.2: `Config::wasm_exceptions` exists only with the `gc` cargo
feature (`config.rs:1407`); without it, validation fails with "exceptions
support requires garbage collection (GC) to be enabled in the build"
(`config.rs:2647`). The exception object needs a collector, so add
`gc-drc` and set `PoolingAllocationConfig::total_gc_heaps`. Built here, the
two features add 196,944 bytes (0.47%) to the `hd` binary and 20 s to an
incremental release build. `wasm_gc(false)` stays.

**The gap, area by area.**

| Area | hd today | Hegel |
| --- | --- | --- |
| Where cases run | host plans; one instance per failing case and attempt (`host/cases.ts:277`, `runner.rs:108`) | in-process loop (`test_runner.rs:366`) |
| Choices | every draw an `i64` in `0..=bound` (`lib/std/testing.hd:116`) | typed: integer, bool, float, bytes, string (`core/choices.rs:905`) |
| Integers | `u64` offsets, two halves past `i64` (`testing.hd:167`) | BigInt bounds and shrink target (`core/choices.rs:26`) |
| Floats | 10^6-step grid plus fixed specials (`testing.hd:221`, `:485`) | float-aware order (`core/float_index.rs`, `choices.rs:773`) |
| Strings | eight fixed characters (`testing.hd:294`, `:518`) | Unicode intervals (`core/choices.rs:444`) |
| Spans | none | start/stop with labels, depth, discard (`core/state.rs:1726`) |
| Outcomes | pass, discard by panic, fail (`testing.hd:319`) | `EarlyStop`, `Invalid`, `Valid`, `Interesting` (`core/choices.rs:1924`) |
| Failure identity | any failure counts; trap frames kept, `(function, offset)` (`crates/hd_run_wasmtime/src/instance.rs:61-64`, `host/cases.ts:85`) | origin by panic location (`run_lifecycle.rs:296`) |
| Generation | examples, saved, random; edge values in four cases (`spec/std/testing.md#edge-values`) | simplest first, random batches, span and grammar mutation (`test_runner.rs:564`, `:600`, `:3489`) |
| Shrinker | 3 passes, budget 500, twice (`property.rs:146`, `cases.ts:579`) | 33 passes (`shrinker/mod.rs:698`) |
| Scheduling | fixed order | re-sorted by success, stall limit (`shrinker/scheduling.rs:126`) |
| Execution cache | none | `exec_cache.rs` |
| Database | one stream per test, one number per line (`files.rs:132`) | per-origin primary plus secondary, content-addressed (`database.rs`, `test_runner.rs:1400`) |
| Health checks | discard limit 10 × cases ([`std-testing.prop.discard-limit`](../../spec/std/testing.md#r-std-testing.prop.discard-limit)) | FilterTooMuch, TooSlow, TestCasesTooLarge, LargeInitial (`test_runner.rs:172-200`) |
| Printer | input's `Debug` text (`testing.hd:654`) | Oppen pretty printer (`printer.rs`) |
| State machines | `commands` (`testing.hd:858`) | `core/state_machine.rs` |
| Targeting | none | `targeting.rs` |
| Draw library | int, float, bool, choose, list, map, string | regex, grammar, dates, time zones, Unicode (`draws/`, `lark/`, `re/`) |
| Nondeterminism | replay once in a fresh instance (`runner.rs:134`) | evidence batches and graphs ([`libhegel/docs/nondeterminism.md`](https://github.com/hegeldev/hegel/blob/5f62a97077fc0dbad2917871edc6551c6407fd9c/libhegel/docs/nondeterminism.md)) |

Hegel paths are under `libhegel/src/native/` at
[`5f62a97`](https://github.com/hegeldev/hegel/tree/5f62a97077fc0dbad2917871edc6551c6407fd9c/libhegel/src/native).
hd paths are from this repository at `ddc010caf4`.

**Spec rules this changes.** Stage 1: `std-testing.choices.from-case`,
`.choices.assume` (returns `bool`; Q9), `std-testing.runner.discard-panic`,
`std-testing.limit` (Q10), `.prop.discard-limit` (counts
`DrawLimitExceeded`), `.prop.regression-format` (version header; Q7),
`.prop.generate-and-shrink` (origin). Stage 2:
`std-testing.prop.shrink-fresh` (wording, and Q11), and the
`PropertyRunner` rules under
[Runner Capabilities](../../spec/std/testing.md#runner-capabilities),
replaced by `TestEngine`. Stage 5: `.prop.regression-file`,
`.prop.discard-limit`. Stage 4, if accepted: `flow.panic.def`.

## Appendix E. Details

### Typed Choices

- **Integer domains.** One kind, `Int { min, max, signed }`, with `min` and
  `max` stored as 64-bit patterns. The simplest value is `0`, or the bound
  nearest `0` (`std-testing.limit.simplest.int`). The index orders values by
  distance from the simplest, positive before negative at equal distance.
  It fits a `u64` because a range holds at most 2^64 values: the full `u64`
  range has index = value; the full `i64` range has 0, 1, −1, 2, −2, ….
  A range stores its largest index, never its size, so 2^64 never needs a
  `u64`.
- **Values and indexes.** A node records its semantic value and the
  constraint it was drawn under. Replay matches values: a replayed value
  is kept when its kind matches and the current constraint permits it,
  even if that constraint changed. Shrink operations work on indexes under
  the constraint in force. Improvements compare recorded traces by
  shortlex over each node's index under its recorded constraint, a
  deterministic order.
- **Float order.** Hegel's float index (`core/float_index.rs`,
  `choices.rs:773`): the simplest is `0.0`, or the bound nearest `0.0`
  (`std-testing.limit.simplest.float`); then non-negative integral values,
  then other finite values by exponent and mantissa, each positive before
  its negative. `0.0` is simpler than `-0.0`; nodes compare by bits, so the
  two are different values. `inf` then `-inf` come after every finite
  value. NaN is last, only where the constraint allows it. The kind is
  `Float { width }`: an `f32` node keeps its native 32 bits and its own
  index, so no value outside `f32` is ever proposed.
- **Canonical NaN, a limitation.** NaN is recorded as the one quiet NaN,
  `0x7fc00000` for `f32` and `0x7ff8000000000000` for `f64`. No other
  payload and no signaling NaN is drawn, so a bug that depends on a NaN's
  payload is not found.
- **Replay mismatches.** *Missing choice* (the generator asks past the
  record's end): exact replay gives `InvalidReplay`; guided replay gives
  the simplest value. *Extra choice* (the generator ends before the
  record): exact gives `InvalidReplay`; guided drops it. *Incompatible
  kind* or *out-of-range value*: exact gives `InvalidReplay` (Hegel
  `Rescue::Stop`); guided gives the simplest value (`Rescue::Pun`). A
  changed constraint that still accepts the value is kept in both. An
  `InvalidReplay` case never runs its body. Saved failures end at their
  trap or at the body's panic, and never overrun the limit (Q10), so exact
  replay never needs a filled tail.
- **Collection minimums and termination.** Before each element, a continue
  bit; no bit at `max`. A minimum, where an API has one, writes forced bits
  that shrinking leaves alone. The bit's simplest value is *stop*, so a
  guided replay's missing node or a spent limit ends the collection. Its
  probability gives Hypothesis's average size for `many`.
- **Span nesting.** The buffer records span starts (with a `u64` label) and
  stops (with a discard flag) as entries. Each collection element and each
  `draw[T]` is a span; spans nest without a depth cap. A label is a hash
  of a const string per generator, which derived `Arbitrary` writes. Spans
  still open at a trap are closed at the buffer's end by the reader.
- **Buffer bound.** The buffer has a fixed capacity in bytes per instance
  (a default to set in stage 1 against the probes), since a string or
  bytes node has no fixed size. The header, the nodes and the span
  entries all count. A node that does not fit ends the case as
  `DrawLimitExceeded`, the same outcome as drawing past the limit.
- **The cache (stage 3).** Scoped to one shrink session and dropped at its
  end. It keeps two maps: the *requested candidate* to its outcome and
  *normalized recorded trace*, and the recorded trace to its outcome. A
  guided candidate whose recorded trace is the current best or one already
  seen is no new improvement. Keys are 64-bit hashes of the canonical node
  sequence (kind tag and value bits). A hit only skips a run: improvements
  come from runs, so a collision can lose a candidate but never report a
  wrong one. A guided result is never reused for exact validation, and the
  final validation always executes.

### Failure Origins

- **Shape.** `{category, site, caller: Option<site>}`. `site` is the first
  frame outside runtime and `@track_caller` frames, as the report picks it
  ([`cli.test.report.frame`](../../spec/cli/command-line.md#r-cli.test.report.frame)).
  `caller` is the next such frame. **Equality:** two origins are equal
  when their categories and sites are equal and, if `site` lies in a std
  or runtime function (`lib/std` or a runtime helper), their callers are
  equal too. Otherwise `caller` is ignored. So two callers of one std
  assertion stay apart, and user code compares by site alone.
- **Raw frames within a run.** Sites compare as `(function index, byte
  offset)`. Wasmtime keeps them on a trap
  (`crates/hd_run_wasmtime/src/instance.rs:61-64`); the Node host keeps the
  same pairs in its result records (`host/cases.ts:85`, `:303`). Frames
  are symbolized only for the report and the database key.
- **Resource exhaustion.** For `stack-exhausted`, `heap-exhausted` and an
  opted-in `time-limit`, the origin is the category plus the outermost
  frame inside the property body, or the category alone when no body frame
  is on the stack. The innermost site moves with the input, which would
  stall Q4's trap shrinking.
- **Across edits.** `FILE:LINE` moves when lines above the assert change,
  so a saved origin is a hint. Loading an entry replays it exactly and
  takes the origin this build reports.
- **A different origin on reproduction.** Discovery ran in a shared
  instance, so the usual cause is earlier cases' state. A second fresh
  replay decides it. If it gives the same origin B, A is reported
  state-dependent and B is shrunk. Nondeterminism, with both origins
  unshrunk, is reported only when the two fresh replays disagree.
- **`expect_panic`.** A property test with `expect_panic=` passes when a
  case ends `Failed` with that category, as the
  `derived-arbitrary-no-finite-*` fixtures do. Nothing is shrunk or saved.

### Engine Placement

Stages 2 and 3 run each failing case and shrink attempt in a fresh
instance, so the engine needs a home that outlives them. Both options were
priced at a 60-node best candidate (about 1 KB), the probes' size.
Estimates, not measurements:

| | (a) serialized continuation | (b) second test-module instance | (c) std-only engine module (chosen) |
| --- | --- | --- | --- |
| Per attempt | encode and decode engine state, pass-local state included: about 2 to 5 µs; Node commits it to a `SharedArrayBuffer` | candidate in, recorded nodes out: two host crossings, about 1 µs | as (b), about 1 µs |
| Share of a 78 µs attempt | 3% to 6% | about 1% | about 1% |
| Share of a 7.5 µs passing attempt (Q11) | 27% to 67%, since every attempt commits first | about 13% | about 13% |
| hd lines | codec +150; every pass a resumable state machine, about +300 of stage 3's 900 | no codec; passes ported as written | as (b) |
| Host and driver lines | commit cell Rust +40, TS +60 | second instance Rust +80, TS +100 | engine instance Rust +80, TS +100; build and cache the engine module +60 Rust |
| User code in the engine | none | the module's initialization runs | none |
| Threaded programs (Node) | n/a | shares the lazily created imported heap (`host/core.ts`, `heap ??=`) unless the imports are split | own memory, nothing shared |
| Wasmtime pool | unchanged | two slots per running property; `workers + shrink_spares` (`test_engine/engine.rs:77-92`) must grow | outside the test pool; one small instance per worker |
| Reuse | n/a | one per property | one per worker, reset between properties (engine code only) |
| Net against (c) | about +310 lines | about −60 lines | |
| Complexity | each pass names and saves its loop state; a missed field reruns candidates | split memories and imports, pool sizing | a second build artifact, versioned with std |

(c) needs one engine instance per worker. On Wasmtime the execution
instance has its own store, called from a host import, so its epoch
deadline and traps never reach the engine's store. On Node both
instances share the worker, and the call is synchronous. Discovery sends a
batch of seeds per crossing, so a passing case pays a share of one crossing
plus its own trace copy. The reason for (c) over (b): for about 60 more lines it
runs no user code, shares no memory with a threaded program, and leaves the
test pool's sizing alone. Over (a), it is cheaper per attempt and keeps
Hegel's passes line for line; Q11 makes (a)'s per-attempt commit
dominate. All three are estimates; stage 2's first step measures (c). Neither option changes an owner decision.

### Attempts And Traps

**The five steps under (c).** *Prepare* happens in the engine's memory.
*Commit* is the `execute` call: the host stores the pending attempt
(candidate, attempt id, budget consumed). *Execute* runs in an execution instance.
*Complete:* the host records the outcome against the pending attempt,
and each validated improvement's nodes in the chain. The host keeps only
the pending request, the budget consumed and the deadline, the last
validated counterexample, and the chain for walk-back. The scheduler, the
cache and attempt history stay in the engine. A per-attempt log is
optional diagnostics (`--shrink-log`), not execution state. *Resume:* `execute` returns the outcome
once, and the pending slot is cleared.

**When the engine instance dies.** Only on Node, when a timeout stops the
worker. Shrinking stops and reports the best validated counterexample.
There is no rebuild from logs, so the continuation never has to be
serialized. Node timeout shrinking is deferred (see Traps by kind). A trap inside the engine itself is an engine fault,
reported as an engine bug.

**Execution traces.** After an attempt the host holds one of
`Complete(nodes)`, `Partial(nodes)` (a trap with a readable prefix) or
`Unavailable` (Node's execution worker stopped). An `Unavailable` trace
never becomes an improvement, even when a fresh replay reproduces the
timeout: the replay's trace is unavailable too. A
timed-out candidate is not proposed again as a search step, but mandatory
fresh validation may run it.

**Traps by kind.**

| Kind | Example | What survives | Input rebuilt from |
| --- | --- | --- | --- |
| Synchronous Wasm trap | a panic, stack or heap exhausted, a Wasmtime epoch timeout | everything but the execution instance | its buffer, read after the trap |
| Context-ending timeout | Node's supervisor stops the worker | the host's chain and best counterexample | not rebuilt: shrinking stops and reports the best validated counterexample; a discovery case is reported unshrunk with its seed |
| Process-level failure | the host process is killed or out of memory | nothing | nothing: the run reports the crash, with no shrink and no database write |

Timeout inputs that cannot be rebuilt: a Node discovery case whose
generator itself hangs, or whose generator is nondeterministic. It is
reported unshrunk with its seed and case index. On Wasmtime every timeout
input is in the buffer.

**No endless restarts.** A context-ending timeout ends the shrink, so there
is nothing to restart. A timeout during reproduction or validation is
reported, never retried. Under `shrink_timeouts=true` a timing-out
candidate counts as one attempt against `shrink=`.

**Bounded retries for invalid cases.** `DrawLimitExceeded` and `Discarded`
cases count against the 10 × `cases` discard limit
([`std-testing.prop.discard-limit`](../../spec/std/testing.md#r-std-testing.prop.discard-limit))
until stage 5's TestCasesTooLarge and FilterTooMuch replace it.

### The Engine's Parts

Each part is a port of Hegel's:

| Part | hd file | Hegel source | Stage |
| --- | --- | --- | --- |
| Choice nodes, kinds, index, sort keys | `testing/choice.hd` | `core/choices.rs`, `core/float_index.rs` | 1 |
| Spans, draw buffer | `testing/choice.hd` | `core/state.rs:1726` | 1 |
| Plan, budgets, attempts, validation | `testing/engine.hd` | `test_runner.rs:366-1125` | 2 |
| Shrinker, 12 passes first | `testing/shrink.hd` | `shrinker/*.rs` | 3 |
| Pass scheduler | `testing/shrink.hd` | `shrinker/scheduling.rs` | 3 |
| Execution cache | `testing/engine.hd` | `exec_cache.rs` | 3 |
| Database | `testing/database.hd` | `database.rs`, `test_runner.rs:1400` | 5 |
| Health checks | `testing/engine.hd` | `test_runner.rs:1137-1222` | 5 |

**Shrink passes to port first, in order (stage 3).** `remove_discarded`,
`delete_spans`, `try_trivial_spans`, `pass_to_descendant` and
`reorder_spans` (`shrinker/spans.rs:188`, `:68`, `:225`, `:289`, `:348`);
`delete_chunks` and `minimize_individual_choices` (`deletion.rs:20`,
`:161`); `zero_choices`, `binary_search_integer_towards_zero`,
`shrink_duplicates` and `lower_integers_together` (`integers.rs:121`,
`:187`, `:459`, `:392`); `sort_values` (`sequence.rs:19`). Later:
`shrink_floats`, string, bytes and `mutate_and_shrink` passes.

**Scheduler (stage 3).** Hegel's: deterministic passes fixate after one
non-improving step; stochastic ones get six failures; the list re-sorts by
deletions, then shrinks; a stall limit grows with the slowest failing step
(`scheduling.rs:126-200`). The ranking is committed to the host with each
improvement.

**Regression file (stage 1).** One file per test, as today, in the typed
format: a header `hd-choices 1 <origin>`, then one node per line: `i -12`,
`b 1`, `f 0x400921fb54442d18`, `s "é"`, `y 0a0b`. A file without the
header is today's format: it is ignored with the notice "Ignoring a
regression entry from an unsupported format. The property will run with
normal generation." (Q7, amended). Writes are atomic
renames, as in `files.rs:153`.

**Database (stage 5).** `__regressions__/<module>/<slug>/<hash>` holds one
primary entry per failure origin; `secondary/<hash>` holds superseded ones
and entries that replay as `InvalidReplay`, capped at 50 (Hegel
`SECONDARY_CORPUS_CAP`, `test_runner.rs:205`). Entries keep stage 1's
header and version. Reuse replays every primary entry exactly, then a
sample of secondary (Hypothesis `engine.py:1045`). Writes are atomic
renames, as in Hegel `database.rs:111`.

**Health checks (stage 5).** FilterTooMuch with Hegel's thresholds (50
invalid under 10 valid; give up after 459) replaces the 10 × `cases` rule.
TestCasesTooLarge counts `DrawLimitExceeded` cases. LargeInitial checks
the simplest case. TooSlow is left to `timeout=`.

**Later, each its own decision (Q8).** The Oppen printer, state machines on
spans, targeting (`targeting.rs`), regex and grammar draws
(`draws/regex.rs`, `lark/`), dates and time zones.

### Stage 4 In Detail

**The recovery contract.** For each invariant a caught panic can break,
and which of the three checks it serves:

| Invariant | Check | After a caught panic | Contract to design |
| --- | --- | --- | --- |
| loan flags (`*T` loans) | runtime integrity | a flag set mid-case stays set | in test builds, check each flag set since the case's mark is clear; a matching count is not enough |
| scheduler queues, suspended tasks | runtime integrity | tasks the case spawned stay queued | restart if any task newer than the case's mark is alive |
| capability scopes (`$.with`) | runtime integrity | the provider stack stays pushed | truncate to the case's mark |
| host handles | runtime integrity | stay open | the host closes handles opened since the case began |
| objects reachable from before the case, interrupted mid-mutation | case isolation | an invariant a completed mutation keeps, such as a list's length within its capacity, can be broken | restart unless no such object was written; final replay cannot see it |
| leaked objects | case isolation | drops do not run (`flow.cleanup.panic`) | growth past the restart threshold restarts; allocation counted per failed case |
| the final candidate | shrink validity | not affected | fresh final replay, as in stages 2 and 3 |

**`heap-exhausted`.** It reaches `panic_with` at `lib/std/rt/alloc.hd:533`
and `:605` and `lib/std/rt/memory.hd:330`, and `Helper::Panic`, which calls
`PanicWith`, at `crates/hd_wasm/src/rt.rs` 3061, 3308 and 4081. A throwing
`PanicWith` would make all six catchable.

**Heap limits.** The hard limit uses Wasmtime store limits and the Node
memory maximum; a breach is `Trapped`. The restart threshold, min(64 MiB, a
fraction of the hard limit), is separate. Today the only bound is the 4 GiB
memory (`host/core.ts:1191`, `test_engine/engine.rs:103`).

**Async.** One `try_table` per resume of the body's poll, in test builds
only, priced in the stage 4 design. A panic in a spawned task ends the case.

**Library code inside the catch.** The engine stays in its own instance,
but `choices()`, the draws and `conclude` run in the execution instance.
Either a panic there is documented as an engine bug, or the host checks the
buffer's invariants (length, open spans) after every catch.

**How failures surface.** Wasmtime returns `ThrownException` and keeps the
exception on the store (`runtime/exception.rs:43`,
`Store::take_pending_exception`). Node throws `WebAssembly.Exception`.
Host callbacks must pass both through untouched. Epoch and timeout
interrupts stay traps, never caught, classified `Trapped(time-limit)`. The
origin's frames are taken per failing attempt by the host's `panic`
import, which runs before the throw. Measure that cost.

**Re-measurement.** Wasmtime `=49.0.2` with `gc`, `gc-drc` and pooling
(`total_gc_heaps`), through the real `PanicWith` path, its host `panic`
import and message formatting (`rt.rs:3023-3034`), and Node 26.13.1, on
the two probes and the proptest-perf fixtures. Lane 399's 0.08 to 2.7 µs
came from a hand-written module on Wasmtime 50.0.1's CLI.

### Stages In Detail

| Stage | Adds | Deletes | Net |
| --- | --- | --- | --- |
| 1 | hd 470 (nodes, index, spans, continue bits, outcomes, origins, buffer, file header); host Rust 80 and TS 80 (buffer read, raw-frame origins, origin check in today's shrinkers, headerless-file notice) | `Choices.next`, `next_edge`, `fresh`, `offset`, two-half path 150; old-format reader Rust 30, TS 30 | +420 |
| 2 | hd 300 (plan, three passes, budgets, attempts, validation, Node timeout stop); host Rust 290 and TS 230 (`TestEngine` and `TestExecution`: the engine module built and cached (Rust 60), engine and execution instances, pending attempt, chain, walk-back) | `property.rs` 217; `runner.rs` property path 150; `state.rs`, `provider.rs`, `abi.rs` property parts 100; `files.rs` regression 40 (to hd); `cases.ts` 330; `core.ts` 25; `testing.hd` `PropertyRunner`, `PropertyCase`, plumbing 70 | −110 |
| 3 | hd 920 (passes, scheduler, cache) | stage 2's three passes 120 | +800 |
| 4 | compiler 90, Wasmtime config 10, hosts 100, hd 150 (its own design) | none known | +350 |
| 5 | hd 180 database, 200 health checks | stage 1's one-entry file path 40, discard-limit code 30 | +310 |

**Phases of stage 1, about an hour each.** (1) Node kinds, index and sort
keys; test: unit cases for full `i64` and `u64` ranges and the float
order. (2) Spans and continue bits in `list`, `map` and `draw`; test: a
stage fixture of a list's node sequence. (3) The draw buffer, its header
and its byte bound; tests: a CLI fixture where `choose([])` traps and the
report shows the drawn prefix, and one that traps before its first draw
and reproduces from the empty prefix. (4) Outcomes and origins on both
hosts; tests: the slipping-bug fixture reports assert A on Wasmtime and
Node, a fixture whose discovery origin differs but whose two fresh replays agree
shrinks the reproduced origin, and one whose two fresh replays disagree
reports nondeterminism. (5) Guided and exact replay; tests:
fixtures for missing, extra and incompatible nodes in both modes. (6)
`assume` returns `bool`, and Q10; tests: a discard-heavy property runs
with no instance restarts, a generator past its limit never runs the body,
one at exactly its limit does. (7) The versioned regression file; test: a
headerless file is ignored with the notice.

**Phases of stage 2.** (1) `TestEngine` capability with engine and
execution instances on both hosts; test: a CLI fixture for a trapping
case. (2) Transactional attempts; tests: a property
whose every attempt panics still shrinks and the scheduler progresses, and
a Node timeout that ends the context stops within `shrink=`. (3) The hd
plan and three passes; test: every property conformance fixture
unchanged. (4) Validation and walk-back; test: a fixture whose final
candidate fails validation reports the last reproducing improvement. (5)
`expect_panic` on properties; test: `derived-arbitrary-no-finite-*` pass
with no regression file. (6) Delete the Rust and TS property paths; test:
`property-stateful-replay` and `commands-shrink-replay` pass.

**Runtime and host checklist.** Parity: both hosts run the same engine, so
plans no longer diverge. One timeout rule on both hosts: without
`shrink_timeouts=true` a timeout during shrinking ends the shrink, with
the best validated counterexample. Wasmtime could go on; it stops anyway,
so both hosts report the same result. The one accepted difference is
`shrink_timeouts=true` on Node, deferred (see Traps by kind). Browser: the
playground runs property tests too (`hd_web/src/wire.rs:306-311`,
`host/test-run.ts:225`, `host/web.ts:298`). Stage 2 deletes its `cases.ts`
runner, so `host/web.ts` gets the engine-instance path, and the prebuilt
engine `.wasm` ships beside the std bundle, hashed with it at build time.
Version: the draw buffer's header carries a format version. The engine
checks it, and the engine module's cache key includes it, so a stale
engine never misreads nodes written by a newer `std.testing`. Suspension: unchanged until stage 4.
Cancellation: time limits stay epoch traps (Wasmtime) and supervisor stops
(Node), both `Trapped(time-limit)`. Footprint: one engine instance per
worker, outside the Wasmtime test pool, and one byte-bounded buffer per
execution instance. The pool keeps `workers + shrink_spares` slots
(`test_engine/engine.rs:77-92`).
Sandbox: two capabilities. `TestEngine` (instances, attempts, chain, log,
report, database files) is bound only in the engine instance.
`TestExecution` (read the request, expose draws, report the outcome) is
all an execution instance gets. Benchmarks: the two probes join
`bench/metrics/fixtures/proptest-perf`, reporting attempts, the share that
pass, and time to a counterexample of comparable quality.

**Parse log.** The `text` blocks parse with `hd fmt` (stage0 SDK v0.0.7),
which parses without type-checking and would change only comment spacing
and line breaks: block 1 (the engine sketch), block 2 (`assume`), block 3
(the probe). Block 3 also ran as the measured probe; blocks 1 and
2 use the proposed API and do not type-check today.
