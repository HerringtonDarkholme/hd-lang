# Porting Hegel's Engine Into `std.testing`

Status: proposal, 2026-12-01, revised the same day for two external reviews
and the owner's answers; domain: `std.testing` property engine, runtime and
host; **stage order and Q1 to Q8 decided by the owner, 2026-12-01** (see
Owner Decisions); two new questions. Nothing here is specification. Under
review:
[spec/std/testing.md#property-tests](../../spec/std/testing.md#property-tests),
[#draw-limit](../../spec/std/testing.md#draw-limit),
[#runner-capabilities](../../spec/std/testing.md#runner-capabilities).
[`flow.panic.def`](../../spec/lang/06-control-flow.md#r-flow.panic.def)
is not changed before stage 4.

## Owner Decisions

Owner, 2026-12-01, each question asked on its own after the first external
review (PR #2544); the owner's words in quotes:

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
   The old `__regressions__/` format is read once.
8. "Growth-OK for the core engine; ancillary features later": state
   machines, targeting, regex, grammar and date draws wait for their own
   decisions.

## The Proposal

The property engine moves into `std.testing`, written in hd. Both hosts run
the same engine, and the Rust and TypeScript planners and shrinkers go.
Choices become typed nodes with spans; every case ends in a typed outcome;
a failure is identified by its origin, and shrinking keeps that origin.
Isolation stays as today: passing cases share an instance, and every failing
case and shrink attempt runs fresh. Hegel's shrinker, scheduler and cache
follow on that base. Reusing an instance after a panic is a later, separate
design.

```text
# lib/std/testing/engine.hd, stage 2. A failing case ends the instance; the
# host starts a fresh one and hands the engine's state back.
fn run_property![T < Debug, R, $ Q](
    gen: fn(&mut Choices) -> T,
    prop: fn!(T) -> R $ Q,
) -> void $ Q + TestEngine:
    engine := Engine.resume($.use(TestEngine).state())
    while engine.next_case():
        c := engine.choices()     # draws land in the host-readable buffer
        value := gen(c)
        if c.valid():             # not discarded, draw limit not spent
            prop!(value)          # a panic here ends the instance
        engine.conclude(c)        # Passed, Discarded or DrawLimitExceeded
        if engine.wants_fresh_instance():
            return $.use(TestEngine).restart(engine.state())
    engine.report()
```

## Decided, And New Questions

Q1 to Q8 are decided (Owner Decisions). Two new ones:

9. `assume(false)` returns instead of panicking. It marks the case
   discarded and spends its draw limit, so later draws give their simplest
   values and the body is skipped. Code after `assume` still runs.
   **Recommendation:** yes; it is ordinary control flow and needs no catch.
10. A case that spends its draw limit becomes `DrawLimitExceeded`: its body
    is skipped and it does not count toward `cases`, as Hypothesis treats an
    overrun. Today its body runs on simplest values. **Recommendation:** yes;
    a body run on a truncated input is a case nobody asked for.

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

Stages 1 to 3 cut the number of attempts, not their cost: an attempt is
81 µs on Wasmtime and 271 µs on Node, almost all fresh instance
([Appendix D](#appendix-d-today-in-hd)).

## How It Works

**Outcomes and failure identity (stage 1).** Every case ends in one of
`Passed`, `Discarded`, `InvalidReplay`, `DrawLimitExceeded`,
`Failed(origin)` or `Trapped(origin)`. An origin is the panic category
plus the stable source site: the first frame of the panic report, as
`FILE:LINE FUNCTION` ([`cli.test.report.frame`](../../spec/cli/command-line.md#r-cli.test.report.frame)).
`Failed` is a panic; `Trapped` is a trap with no panic (stack exhausted, a
host trap, a timeout). The host classifies each ending and hands the engine
the outcome. Shrinking accepts a candidate only if its outcome has the
target's origin and its choices are strictly simpler (shortlex over the
nodes' sort keys).

**Typed choices (stage 1).** A choice is a node with a kind (integer,
bool, float, bytes, string), its constraint and a value. One integer kind
covers every `i64` and `u64` range: a range has at most 2^64 values, so
each has a `u64` index by distance from the simplest. Collections draw a
continue bit per element, and each element is a span. Replay is exact (the
reproduction, the final validation, a database entry) or guided (shrink
candidates). The full specification is in [Appendix E](#typed-choices).

**The draw protocol.** Each case's draws go into a buffer in linear memory
whose address the host learns once per instance. The engine writes each
node's bytes, then advances the buffer's length, so a trap never exposes a
half-written node. When a generator traps, as `choose([])` does, the host
still reads the prefix it drew and replays that prefix. The buffer's
header also holds the case's status, so a trap after `assume(false)` stays
a discard.

**`assume(false)` is ordinary control flow.** It sets the status to
`Discarded` and spends the draw limit
([`std-testing.limit`](../../spec/std/testing.md#r-std-testing.limit)), so
every later draw returns its simplest value and every collection ends. The
generator returns; the engine skips the body. Nothing is caught.

**Validation boundaries.**

1. *Discover:* cases run in the shared instance, as today
   (`std-testing.prop.shared-instance`). A failing case ends the instance;
   the host reads its choices from the buffer.
2. *Reproduce:* an exact replay of those choices in a fresh instance. Its
   outcome fixes the target origin. If it passes, the failure is
   state-dependent and is reported unshrunk, as today
   (`std-testing.prop.state-dependent-failure`).
3. *Shrink:* each candidate runs in a fresh instance (stages 2 and 3). The
   engine sends each accepted improvement to the host, which keeps the
   chain from the reproduced failure onward.
4. *Validate:* an exact replay of the final candidate in a fresh instance.
   If it does not reproduce the origin, the host walks back the chain to
   the last improvement that does. The reproduced failure stays in the
   chain until the final one is validated.

**Restarts keep engine state.** The engine hands the host a small blob
with each restart request, and gets it back on resume: format version,
phase, budgets consumed, PRNG state, the scheduler's ranking and position,
the target origin and the best choices. The host adds the outcome of the
candidate that killed the instance. The blob is O(best choices + passes).
The execution cache (stage 3) grows with attempts, so the host stores its
entries and the engine looks one up per candidate; the logic stays in hd.

**Budgets and traps.** `shrink=` caps shrink attempts (default 500).
Internally the engine also stops at 500 improvements (Hegel `MAX_SHRINKS`,
`core/mod.rs:114`), at a stall limit that grows with the slowest failing
step (`shrinker/mod.rs:532`), and at a 300 s deadline
(`MAX_SHRINKING_SECONDS`, `core/mod.rs:121`). A deterministic trap
(`Trapped` with a site) shrinks through restarts. A timeout is reported
unshrunk unless the test sets `shrink_timeouts=true`.

## Stages

Each stage lands on its own, with Growth-OK for its feature list. Lines are
estimates; detail and phases are in [Appendix E](#stages-in-detail).

| Stage | Deliverable | Lines | Deletes | Tests |
| --- | --- | --- | --- | --- |
| 1 | typed nodes, spans, continue bits, outcomes, origins, draw buffer; host shrinkers work on node indexes and check origin | +570, −150 | `Choices.next`, `next_edge`, `fresh`, `offset`, the two-half `u64` path | replay mismatch fixtures; full `i64`/`u64` ranges; float order; slipping-bug fixture keeps origin |
| 2 | engine in hd: plan, three passes, budgets, blob restarts, validation boundaries, `TestEngine` capability | +600, −930 | Rust and TS runners and shrinkers: `property.rs`, `runner.rs` property path, `cases.ts` planner and shrinker, `PropertyRunner` | every property fixture unchanged; trapping generator shrinks; walk-back fixture |
| 3 | Hegel's span passes, scheduler, execution cache | +960, −120 | stage 2's three passes | list-sum probe reaches `[1000, 1000, 1000]`; body runs equal distinct candidates |
| 4 | in-instance reuse, its own design | about +350 | none known | see its section |
| 5 | typed, versioned database by origin plus secondary corpus; health checks | +400, −90 | old-format writer; the 10 × `cases` discard rule | one-time migration; FilterTooMuch thresholds |

## Stage 4: In-Instance Reuse

Stage 4 catches a panic as a Wasm exception, so failing cases and shrink
attempts reuse the instance. It is its own design, after stage 3, and must
cover ([Appendix E](#stage-4-in-detail)):

- **A recovery contract** for loan flags, scheduler queues, suspended
  tasks, capability scopes, host handles and half-changed objects: prove
  each untouched, restore it, or mark the instance unusable and restart.
- **`heap-exhausted` stays a trap**, by its own fatal helper or a category
  check. Six sites reach `PanicWith` today.
- **A hard heap limit** the host enforces, apart from the restart threshold
  of min(64 MiB, a fraction of that limit).
- **Async:** the catch wraps each poll resume; a panic in a spawned task
  fails the case with that task's origin.
- **Engine code inside the catch**, documented or moved out and checked.
- **How failures surface:** Wasmtime `ThrownException`, Node
  `WebAssembly.Exception`; timeouts and epoch interrupts stay traps.
- **A re-measurement on hd's real stack** (Wasmtime `=49.0.2`, `gc`,
  `gc-drc`, pooling, the real `PanicWith` path) before any speedup claim.
- **The alternative:** an engine instance apart from the execution
  instance, benchmarked against reuse.

## Cost

Per case: the generator and body, O(choices) to write the buffer, no host
call per draw. Per shrink attempt (stages 2 and 3): one fresh instance
(measured 75 µs on Wasmtime, 275 µs on Node), the blob decoded in O(best
choices + passes), one cache lookup. Per validation: one fresh replay, plus
at most one per improvement in the chain on a walk-back (at most 500). Per
run: the cache holds O(attempts) entries; the database reads only this
test's entries. No step scales with the package or with other tests.

| Component | Lines | Runtime | Size |
| --- | --- | --- | --- |
| Stages 1, 2, 3, 5 (core engine) | +2,530, −1,290; net +1,240 | attempts fall; attempt cost unchanged | none |
| Stage 4 | about +350 | to be measured | `hd` binary +197 KB (Wasmtime `gc`, `gc-drc`) |
| End state | net about +1,590 | | web compiler unchanged |

The web compiler is unaffected. The only compiler gap, Wasm exceptions
and a catch primitive in TIR, belongs to stage 4.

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
| `choose([])` panics inside a generator | trap; each draw was a `record` host call, so the prefix survives | the buffer holds the prefix with no host call per draw |
| Recursive function overflows the stack for big inputs | trap, fresh instance per attempt | `Trapped` with a site; shrinks through restarts |
| `timeout=` expires mid-case | epoch trap | `Trapped(timeout)`, reported unshrunk unless `shrink_timeouts=true` |
| Generator code divides by a value `assume` just rejected | `assume`'s panic ends the case first | `assume` returns, the division traps; the header says `Discarded`, so it is a discard (one fresh instance) |
| `assume(false)` in 90% of cases | each discard a panic and a fresh instance | returns; no instance lost; FilterTooMuch in stage 5 |
| Generator loops `while c.bool()` after its limit is spent | simplest `false` ends it | same; `DrawLimitExceeded`, body skipped (Q10) |
| `int(0..=18446744073709551615)` on `u64` | two halves; a value moves between halves | one node, index = value; shrinks to 0 |
| `float()` returns `-0.0`, NaN or `-inf` | fixed specials | Hegel order; `0.0` simpler than `-0.0`; one canonical NaN |
| `c.int(0..=n)` after `n` shrinks below the saved value | the stream value is clamped | guided replay puns to the simplest; exact replay is `InvalidReplay` |
| Saved entry after the generator changed shape | replays whatever it reads | exact replay; `InvalidReplay` drops it to the secondary corpus |
| Property mutates a `*mut` counter captured before the loop | earlier cases' state leaks (`std-testing.prop.shared-instance`) | same in discovery; reproduction is fresh, so shrinking is unaffected |
| Final candidate fails only after an earlier attempt's state | final fresh replay reports state dependence | walk back the chain to the last improvement that reproduces |
| `commands` model test (`commands-shrink-replay`) | shrinks the count draw first | span per command; `delete_spans` removes one command |
| Async body `fn!` suspends between draws | each poll in the same instance | unchanged until stage 4 |
| Saved stream from today's format | replayed first | read once as integer nodes, rewritten typed (stage 5) |
| Engine bug: a panic in engine code | trap | `Trapped` outside any case; reported as an engine bug, never shrunk |
| Blob from an older engine version after an upgrade | not applicable | version mismatch: the host starts the test over |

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
keys. It inverts the control: the hd engine calls the body, since both are
in one module.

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
- **Engine instance separate from execution instance.** Evaluated in stage
  4 against reuse. If stage 2's blob decode shows in profiles, it can
  replace the blob earlier.
- **The execution cache inside the blob.** O(attempts) bytes copied on
  every restart, so O(attempts²) per shrink. The host stores the entries
  instead.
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
hd's stack. V8 14.6 enables `--experimental-wasm-exnref` by default.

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
| Failure identity | any failure counts | origin by panic location (`run_lifecycle.rs:296`) |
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
| Nondeterminism | replay once in a fresh instance (`runner.rs:134`) | evidence batches and graphs (`docs/nondeterminism.md`) |

Hegel paths are under `libhegel/src/native/` at
[`5f62a97`](https://github.com/hegeldev/hegel/tree/5f62a97077fc0dbad2917871edc6551c6407fd9c/libhegel/src/native).
hd paths are from this repository at `ddc010caf4`.

**Spec rules this changes.** Stage 1: `std-testing.choices.from-case`,
`.choices.assume`, `std-testing.runner.discard-panic`, `std-testing.limit`
(Q10), `.prop.generate-and-shrink` (origin). Stage 2:
`std-testing.prop.shrink-fresh` wording, and the `PropertyRunner` rules under
[Runner Capabilities](../../spec/std/testing.md#runner-capabilities),
replaced by `TestEngine`. Stage 5: `.prop.regression-file`,
`.prop.regression-format`, `.prop.discard-limit`. Stage 4, if accepted:
`flow.panic.def`.

## Appendix E. Details

### Typed Choices

- **Integer domains.** One kind, `Int { min, max, signed }`, with `min` and
  `max` stored as 64-bit patterns. The simplest value is `0`, or the bound
  nearest `0` (`std-testing.limit.simplest.int`). The index orders values by
  distance from the simplest, positive before negative at equal distance.
  It fits a `u64` because a range holds at most 2^64 values: the full `u64`
  range has index = value; the full `i64` range has 0, 1, −1, 2, −2, ….
  Shrink passes work on indexes.
- **Float order.** Hegel's float index (`core/float_index.rs`,
  `choices.rs:773`): the simplest is `0.0`, or the bound nearest `0.0`
  (`std-testing.limit.simplest.float`); then non-negative integral values,
  then other finite values by exponent and mantissa, each positive before
  its negative. `0.0` is simpler than `-0.0`; nodes compare by bits, so the
  two are different values. `inf` then `-inf` come after every finite
  value. NaN is last, only where the constraint allows it, and is recorded
  as the one quiet NaN `0x7ff8000000000000`.
- **Dynamic ranges.** A node records the constraint it was drawn under. A
  replayed value is kept when its kind matches and the current constraint
  permits it.
- **Replay mismatches.** Missing nodes (the record ends early) take their
  simplest values in both modes, which is also how a spent draw limit's
  unrecorded tail replays. Extra nodes (the generator ends early) are
  dropped in guided replay; in exact replay they make the case
  `InvalidReplay`. An incompatible node (other kind, or a value the
  constraint rejects) puns to the simplest value in guided replay (Hegel
  `Rescue::Pun`) and makes the case `InvalidReplay` in exact replay
  (`Rescue::Stop`). An `InvalidReplay` case never runs its body.
- **Collection minimums and termination.** Before each element, a continue
  bit; no bit at `max`. A minimum, where an API has one, writes forced bits
  that shrinking leaves alone. The bit's simplest value is *stop*, so a
  missing node or a spent limit ends the collection. Its probability gives
  Hypothesis's average size for `many`.
- **Span nesting.** The buffer records span starts (with a `u64` label) and
  stops (with a discard flag) as entries. Each collection element and each
  `draw[T]` is a span; spans nest without a depth cap. A label is a hash
  of a const string per generator, which derived `Arbitrary` writes. Spans
  still open at a trap are closed at the buffer's end by the reader.
- **Cache keys.** A 64-bit hash of the canonical node sequence: kind tag and
  value bits, with spans and constraints left out. A hit can only skip a
  candidate. An accepted improvement always comes from a run, so a hash
  collision can lose a candidate but never report a wrong one.

### The Engine's Parts

Each part is a port of Hegel's:

| Part | hd file | Hegel source | Stage |
| --- | --- | --- | --- |
| Choice nodes, kinds, index, sort keys | `testing/choice.hd` | `core/choices.rs`, `core/float_index.rs` | 1 |
| Spans, draw buffer | `testing/choice.hd` | `core/state.rs:1726` | 1 |
| Plan, budgets, blob, validation | `testing/engine.hd` | `test_runner.rs:366-1125` | 2 |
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
(`scheduling.rs:126-200`). The ranking and position ride in the blob.

**Database (stage 5).** `__regressions__/<module>/<slug>/<hash>` holds one
primary entry per failure origin; `secondary/<hash>` holds superseded ones
and entries that replay as `InvalidReplay`, capped at 50 (Hegel
`SECONDARY_CORPUS_CAP`, `test_runner.rs:205`). An entry starts
`hd-choices 1 <origin>`, then one node per line: `i -12`, `b 1`,
`f 0x400921fb54442d18`, `s "é"`, `y 0a0b`. Reuse replays every primary
entry exactly, then a sample of secondary (Hypothesis `engine.py:1045`).
The old one-number-per-line file is read once as integer nodes, written in
the new format, and removed. Writes are atomic renames, as in
`files.rs:153` and Hegel `database.rs:111`.

**Health checks (stage 5).** FilterTooMuch with Hegel's thresholds (50
invalid under 10 valid; give up after 459) replaces the 10 × `cases` rule.
TestCasesTooLarge counts `DrawLimitExceeded` cases. LargeInitial checks
the simplest case. TooSlow is left to `timeout=`.

**Later, each its own decision (Q8).** The Oppen printer, state machines on
spans, targeting (`targeting.rs`), regex and grammar draws
(`draws/regex.rs`, `lark/`), dates and time zones.

### Stage 4 In Detail

**The recovery contract.** For each invariant a caught panic can break:

| Invariant | After a caught panic | Contract to design |
| --- | --- | --- |
| loan flags (`*T` loans) | a flag set mid-case stays set | count live loans in test builds; restart if the count differs from the case's start |
| scheduler queues, suspended tasks | tasks the case spawned stay queued | restart if any task newer than the case's mark is alive |
| capability scopes (`$.with`) | the provider stack stays pushed | truncate to the case's mark |
| host handles | stay open | the host closes handles opened since the case began |
| half-changed objects reachable from before the case | stay half-changed | today's shared-instance risk; the fresh validation detects it |
| leaked objects | drops do not run (`flow.cleanup.panic`) | growth past the restart threshold restarts; allocation counted per failed case |
| engine state | intact only if no engine code was inside the catch | as below |

**`heap-exhausted`.** It reaches `panic_with` at `lib/std/rt/alloc.hd:533`
and `:605` and `lib/std/rt/memory.hd:330`, and `Helper::Panic`, which calls
`PanicWith`, at `crates/hd_wasm/src/rt.rs` 3061, 3308 and 4081. A throwing
`PanicWith` would make all six catchable.

**Heap limits.** The hard limit uses Wasmtime store limits and the Node
memory maximum; a breach is `Trapped`. Today the only bound is the 4 GiB
memory (`host/core.ts:1191`, `test_engine/engine.rs:103`).

**Async.** One `try_table` per resume of the body's poll, in test builds
only, priced in the stage 4 design. A panic in a spawned task ends the case.

**Engine code inside the catch.** In lane 399's draft, `choices()`, the
draws and `drawn()` ran inside it. Either a panic there is documented as an
engine bug, or `drawn()` moves out and the engine checks its invariants
(buffer length, open spans) after every catch.

**How failures surface.** Wasmtime returns `ThrownException` and keeps the
exception on the store (`runtime/exception.rs:43`,
`Store::take_pending_exception`). Node throws `WebAssembly.Exception`.
Host callbacks must pass both through untouched. Epoch and timeout
interrupts stay traps, never caught, classified `Trapped(timeout)`. The
origin's site needs a backtrace per failing attempt; the host's `panic`
import runs before the throw and can take it there. Measure that cost.

**Re-measurement.** Wasmtime `=49.0.2` with `gc`, `gc-drc` and pooling
(`total_gc_heaps`), through the real `PanicWith` path, its host `panic`
import and message formatting (`rt.rs:3023-3034`), and Node 26.13.1, on
the two probes and the proptest-perf fixtures. Lane 399's 0.08 to 2.7 µs
came from a hand-written module on Wasmtime 50.0.1's CLI.

**Engine instance and execution instance.** Both are instances of the test
module; the host only carries candidates and outcomes. The engine never
dies with a case, so there is no blob and the cache stays in hd memory. It
costs two live instances and two host crossings per case, which the
passing-case loop (7.5 µs today) would feel. Benchmark it against reuse on
both loops.

### Stages In Detail

| Stage | Adds | Deletes | Net |
| --- | --- | --- | --- |
| 1 | hd 450 (nodes, index, spans, continue bits, outcomes, buffer); host Rust 60 and TS 60 (buffer read, origin capture, origin check in today's shrinkers) | `Choices.next`, `next_edge`, `fresh`, `offset`, two-half path 150 | +420 |
| 2 | hd 320 (plan, three passes, budgets, blob, validation); host Rust 150 and TS 130 (`TestEngine`: buffer, restart, chain, walk-back) | `property.rs` 217; `runner.rs` property path 150; `state.rs`, `provider.rs`, `abi.rs` property parts 100; `files.rs` regression 40 (to hd); `cases.ts` 330; `core.ts` 25; `testing.hd` `PropertyRunner`, `PropertyCase`, plumbing 70 | −330 |
| 3 | hd 900; host cache store Rust 30, TS 30 | stage 2's three passes 120 | +840 |
| 4 | compiler 90, Wasmtime config 10, hosts 100, hd 150 (its own design) | none known | +350 |
| 5 | hd 200 database, 200 health checks | old-format writer 60, discard-limit code 30 | +310 |

**Phases of stage 1, about an hour each.** (1) Node kinds, index and sort
keys; test: unit cases for full `i64` and `u64` ranges and the float
order. (2) Spans and continue bits in `list`, `map` and `draw`; test: a
stage fixture of a list's node sequence. (3) The draw buffer and its
header; test: a CLI fixture where `choose([])` traps and the report shows
the drawn prefix. (4) Outcomes and origins on both hosts; test: the
slipping-bug fixture reports assert A on Wasmtime and Node. (5) Guided and
exact replay; test: fixtures for missing, extra and incompatible nodes.
(6) `assume` returns; test: a discard-heavy property runs with no instance
restarts.

**Phases of stage 2.** (1) `TestEngine` capability on both hosts; test: a
CLI fixture for a trapping case. (2) The blob and resume; test: a property
whose every attempt traps still shrinks. (3) The hd plan and three passes;
test: every property conformance fixture unchanged. (4) Validation and
walk-back; test: a fixture whose final candidate fails validation reports
the last reproducing improvement. (5) Delete the Rust and TS property
paths; test: `property-stateful-replay` and `commands-shrink-replay` pass.

**Runtime and host checklist.** Parity: both hosts run the same engine, so
plans no longer diverge. Suspension: unchanged until stage 4. Cancellation:
time limits stay epoch traps (Wasmtime) and supervisor stops (Node), both
`Trapped(timeout)`. Footprint: one buffer per instance, sized by the draw
limit and string lengths. Sandbox: the engine's host capability is
`TestEngine` (buffer, restart, chain, cache, report, database files),
bound only for property cases. Benchmarks: the two probes join
`bench/metrics/fixtures/proptest-perf`, reporting attempts and time to a
counterexample of comparable quality.

**Parse log.** The two `text` blocks parse with the `hd_syntax`
`parse_check` example (the parser `scripts/hd-conformance.sh parse` runs):
block 1 clean, block 2 clean. Parsing checks syntax only. Block 2 also ran
as the measured probe; block 1 uses the proposed engine and does not
type-check today.
