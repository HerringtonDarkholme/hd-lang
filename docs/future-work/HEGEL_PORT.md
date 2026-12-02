# Porting Hegel's Engine Into `std.testing`

Status: proposal, 2026-12-01; domain: `std.testing` property engine,
runtime and host; not accepted. Nothing here is specification. It builds on
the owner's 2026-12-01 decisions: port Hegel's engine into hd, evaluate the
gap first, and run cases in-process in a loop instead of one fresh Wasm
instance per case. Under review:
[spec/std/testing.md#property-tests](../../spec/std/testing.md#property-tests),
[#runner-capabilities](../../spec/std/testing.md#runner-capabilities) and
[spec/lang/06-control-flow.md `flow.panic.def`](../../spec/lang/06-control-flow.md#r-flow.panic.def).

## The Proposal

The property engine moves into the test module, written in hd in
`std.testing`. It calls the generator and the property body in a loop, in
one instance. A panic inside a case becomes a Wasm exception that the
engine's loop catches, so a failing case and every shrink attempt cost
about what a passing case costs. A fresh instance stays only for failures
the module cannot survive: stack or heap exhausted, a time limit, a host
trap, or leaked memory past a bound. The Rust and TypeScript runners and shrinkers
are deleted.

```text
# lib/std/testing/engine.hd: the case loop. `catch_panic` is a new
# std-only intrinsic (needs approval): it runs `body` and returns a panic
# as a value instead of ending the instance.
fn run_property![T < Debug, R, $ Q](
    engine: &mut Engine,
    gen: fn(&mut Choices) -> T,
    prop: fn!(T) -> R $ Q,
) -> void $ Q + TestEngine:
    while engine.next_case():
        outcome := catch_panic!(fn!():
            value := gen(engine.choices())
            engine.drawn()
            prop!(value)
        )
        engine.conclude(outcome)
        if engine.leaked_past_bound():
            return engine.hand_off()
    engine.report()
```

Measured today ([Appendix D](#appendix-d-today-in-hd)): a shrink attempt
costs 78 to 83 µs on Wasmtime and 271 to 298 µs on Node. A passing case
costs 7.5 µs and 11.9 µs. A Wasm throw and catch costs 0.08 to 2.7 µs.

## Open Questions

1. Recoverable panics by Wasm exceptions (Option A) or trap plus fast
   re-instantiation (Option B)? **Recommendation:** A, keeping B's restart
   for failures the module cannot survive.
2. `flow.panic.def` says a panic ends the instance. Narrow it: inside a
   property case run by `std.testing`, a panic ends the case. Source keeps
   no handler (`flow.panic.no-handler`). **Recommendation:** yes, through
   one std-only intrinsic.
3. Memory a failed case leaks: accept it up to a bound, then restart, or
   add a region reset to `std.rt.alloc`? **Recommendation:** bounded leak,
   restart past 64 MiB.
4. Failures that trap (stack exhausted, time limit): shrink them through
   the restart, or report them unshrunk as proptest does?
   **Recommendation:** shrink through the restart.
5. Integer choices without a BigInt: hd's widest integer is 64-bit, so
   choices hold `i64` bounds and `u64` offsets. **Recommendation:** no
   BigInt until hd has a wider integer.
6. Collections draw a continue bit per element (Hypothesis's `many`)
   instead of one count. **Recommendation:** yes; it is what makes element
   deletion work.
7. The regression format: typed text lines, one entry file per origin
   under `__regressions__/<module>/<slug>/`, plus a secondary corpus.
   **Recommendation:** yes, and read the old one-number-per-line file once.
8. Stages 2 to 5 add features and grow the code by about 1,540 lines net.
   **Recommendation:** grant Growth-OK per stage against its feature list.

## Problems It Solves

**1. Shrinking is slow because every attempt is a new instance.** The
probe property draws a list of 0 to 60 integers. It fails when the list
has 30 or more items and an odd sum. It runs 100 cases, then about 1,300 shrink attempts
(estimated from its time at 81 µs each).

| Phase, Wasmtime release | Today | Proposed |
| --- | --- | --- |
| 100 passing cases | 0.75 ms | 0.75 ms or less |
| 1,000 shrink attempts | 81 ms | about 10 ms (passing-case cost plus a throw) |
| Same on Node 26 | 271 ms | about 13 ms |

**2. The shrinker cannot delete a list element.** Today a list draws its
length first, so deleting an element's draw shifts every later element.
`assert(total(xs) < 3000)` over `List[i64]` in `0..=1000` shrinks to
`[0, 0, 0, 0, 0, 1000, 1000, 1000]` with the default budget of 500. The
minimal input is `[1000, 1000, 1000]`. With spans and a continue bit per
element, Hegel's `delete_spans` (`shrinker/spans.rs:68`) deletes an
element and its bit together.

**3. Shrinking stops short on numbers.** The parity probe above ends at
`[0, …, 0, 601]` after 250 attempts and reaches `[0, …, 0, 1]` only after
about 1,300. The three passes (delete blocks, zero blocks, halve each
draw) run in a fixed order and keep no record of tried candidates.
Hegel's scheduler re-sorts passes by success
(`shrinker/scheduling.rs:126`). Its execution cache skips a
candidate already run (`exec_cache.rs`). Its integer search moves
toward the simplest value per draw (`shrinker/integers.rs:187`).

**4. The engine exists twice.**
`crates/hd_run_wasmtime/src/testing/property.rs` and
`host/cases.ts:404-700` implement the same plan and shrinker, kept in
step by hand. The proposal has one engine, in hd, that both hosts run.

## How It Works

**The case loop.** `prop_case!` and `prop_with_case!` call
`run_property!` instead of asking the host for a plan. The engine owns the
plan: examples, then saved entries, then the simplest case, then random
batches (Hegel `test_runner.rs:564`, `:600`). Draws go to a preallocated
choice buffer, with no host call per draw. One host call per case hands
the host the case's encoded choices, so a trap can still name its input.

**Recoverable panics (Option A).** In a test build, the runtime's two
panic helpers end in `throw $hd.panic` instead of `unreachable`
(`Helper::PanicStr` and `Helper::PanicWith`,
`crates/hd_wasm/src/rt.rs:3014`, `:3023`). `catch_panic!` lowers to a
`try_table` with a `catch` of that tag around the case. It is a TIR
primitive that the Wasm backend lowers, per the backend-neutral TIR
rule. The host's `panic` import still records category and message; it
takes a backtrace only on the final replay, as Hegel's `wants_detail`
does (`frontends/rust/src/run_lifecycle.rs:287`).

**What a caught panic leaves behind.** Drops and cleanup suites do not
run (`flow.cleanup.panic`), so the case's objects leak. Leaking is safe:
counts only stay high, nothing is freed twice. The engine reads the heap
size after each caught panic and restarts past 64 MiB of growth. Host
handles the case opened are closed by the host at the case's end. The
`Choices` a case borrows is plain `&mut`, never a `*mut` loan, so no loan
flag outlives a caught panic.

**The restart.** The host keeps the last case's choices and the best
failing choices, which the engine sends on each improvement. When the
instance dies, the host makes a fresh one and calls the engine's resume
entry with both. The engine continues shrinking from the simpler of the
two. The final counterexample is replayed once in a fresh instance, as
`std-testing.prop.state-dependent-failure` requires today.

The engine's parts map file by file to Hegel's; the table, the shrink
passes, the scheduler, the database and the stages are in
[Appendix E](#appendix-e-details).

## Cost

Per case: the generator and body, O(choices) to record, one host call.
Per shrink attempt: the same plus one throw and catch (0.08 to 2.7 µs).
Per restart: one fresh instance (75 µs Wasmtime, 275 µs Node) plus
O(best choices) to resume. Per run: the execution cache holds O(attempts)
hashes; the database reads only this test's entries. No step scales with
the package or with other tests.

| Component | Lines | Runtime | Size |
| --- | --- | --- | --- |
| Stage 1: case loop, catch, restart | +580, −930 | attempt 81 µs → about 10 µs | `hd` binary +197 KB (Wasmtime `gc`, `gc-drc`) |
| Stage 2: typed choices, spans | +450, −150 | per case O(choices), unchanged | none |
| Stage 3: core shrinker | +900, −120 | fewer attempts per shrink | none |
| Stage 4: database | +200, −60 | O(this test's entries) per run | none |
| Stage 5: health checks, printer | +350, −30 | per case O(1) counters | none |
| End state | +2,480 (2,160 in hd), −1,290; net +1,190 | | web compiler: unchanged |

The web compiler is unaffected: Wasmtime is native only. Test modules gain
one tag and two `throw` sites. The compiler gaps are the `catch_panic`
intrinsic and Wasm exceptions in test builds; neither exists today. Other
traps in the runtime, such as a bad dispatch index, stay unrecoverable.

## Appendix A. Stress Test

Each row is a case the engine must handle, with what happens today
(measured or read in the code) and what the design does.

| Case | Today | Design |
| --- | --- | --- |
| Probe: odd sum of 30+ items, 1,300 attempts | 109 ms Wasmtime, 381 ms Node | about 8× and 20× less shrink time |
| Probe: list sum ≥ 3000, budget 500 | `[0,0,0,0,0,1000,1000,1000]` | spans and continue bits give `[1000,1000,1000]` |
| `choose([])` panics inside a generator | trap, fresh instance | caught; the case's prefix is in the buffer; interesting |
| Recursive function overflows the stack for big inputs | trap, fresh instance per attempt | uncatchable; restart and resume, so it still shrinks |
| Each failing case allocates 2 MB, 500 attempts | every attempt starts clean | 1 GB would leak; restart every 32 failing cases |
| Property mutates a `*mut` counter captured before the loop | earlier cases' state already leaks (`std-testing.prop.shared-instance`) | same; a panic mid-loan can also leave a loan flag; final fresh replay reports state dependence |
| Property opens a file, panics before `using` closes it | instance dropped, handles closed | host closes handles opened since the case began |
| `timeout=` expires mid-case | epoch trap, fresh instance | same trap; restart and resume |
| `commands` model test (`commands-shrink-replay` fixture) | shrinks the count draw first | span per command; `delete_spans` removes one command |
| Async body `fn!` suspends between draws | each poll in the same instance | `try_table` wraps each resume of the body's poll |
| `assume(false)` in 90% of cases | each discard is a trap and a fresh instance | caught; small leak; Hegel's FilterTooMuch thresholds |
| Saved stream from today's format | replayed first | read once as integer choices, rewritten in the new format |
| Panic inside the engine itself, not the case | trap | not inside `catch_panic`; ends the instance; reported as an engine bug |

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
`fixate_shrink_passes` at `:883`). hd takes the in-process loop and the
pass design. It rejects nothing here; Python has no instance to lose.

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
The engine itself is an async state machine that yields each case
([`exchange.rs`](https://github.com/hegeldev/hegel/blob/5f62a97077fc0dbad2917871edc6551c6407fd9c/libhegel/src/exchange.rs)).
hd takes the engine and the origin keys. It inverts the control: the hd
engine calls the body, since both are in one module.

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
on. hd shrinks it through the restart instead.

**quickcheck** does the same in one function
([`tester.rs:415`](https://github.com/BurntSushi/quickcheck/blob/eb00091c62db13b350253a5e8109b8667364117a/src/tester.rs#L415)):

```rust
fn safe<T, F>(fun: F) -> Result<T, String> where F: FnOnce() -> T {
    panic::catch_unwind(panic::AssertUnwindSafe(fun)).map_err(|any_err| ...)
}
```

Rust's unwinding runs drops, so these leak nothing. hd's panic skips drops
by rule, hence the leak bound.

## Appendix C. Alternatives Considered

The two ways to recover a failing case, compared:

| | A: exception, caught in place | B: trap, fresh instance |
| --- | --- | --- |
| Cost per failing attempt | +0.08 to 2.7 µs (measured throw) | +75 µs Wasmtime, +275 µs Node (measured) |
| Soundness | a failed case's leaks and loan flags stay; the final fresh replay checks | every attempt starts clean |
| Memory | leak bounded at 64 MiB, then a restart | nothing leaks |
| Engine state | stays in memory | lost on each failing attempt; resumed from the host |
| Spec | narrows `flow.panic.def` | unchanged |
| Runtime needs | Wasmtime `gc`, `gc-drc` (+197 KB); Node nothing | nothing |

- **Option B: trap plus fast re-instantiation.** Wasmtime already uses a
  pooling allocator and `InstancePre`
  (`crates/hd_run_wasmtime/src/test_engine/engine.rs:88`); an attempt
  still costs 75 µs over a passing case. Node has no copy-on-write
  instance; a trap plus `new WebAssembly.Instance` of a one-function module
  costs 44 µs, and hd's costs 275 µs. With the engine in hd, each failing
  attempt would also lose the engine's state and resume from the host. It
  keeps `flow.panic.def` unchanged, which is its one advantage.
- **Running drops on unwind.** A cleanup landing pad in every function
  with owned locals: much larger code and a new path in every backend, to
  save a leak that a restart bounds.
- **A region reset in `std.rt.alloc`.** The engine and the case share one
  size-class heap (`lib/std/rt/alloc.hd`); resetting the case's pages needs
  a second allocation mode and care for objects freed during the case.
- **Restoring a memory snapshot on Node.** Copying the post-init heap back
  costs O(heap size) per attempt, work proportional to total state.
- **Linking libhegel or keeping the engine on the host.** Ruled out by the
  owner's decision.

## Appendix D. Today In hd

**Measurements.** hd release build at `ddc010caf4` with `--features
wasmtime`, Wasmtime 49.0.2, Node 26.13.1 (V8 14.6.202.34), Apple M-series,
macOS. Each row is the median of 21 `hyperfine` runs of `hd test --release
--seed 1`, warm `HD_CACHE`, `__regressions__` removed before each run.
Per-item costs are differences between runs that differ only in the count.
The second probe, `fail<budget>.hd`, is this file with `shrink=` set to 0,
250, 1,000 or 2,000; the first replaces the assertion with `total(xs) <
3000`, items `0..=1000`, at most 20 of them:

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
| Throw and catch at stack depth 1, 20, 100 | 0.22, 0.82, 2.7 µs | 0.08, 0.17, 0.55 µs |
| Trap and new instance, one-function module | not measured | 44 µs |

The failure report's 15 ms is the same for a plain failing `it` case (24.8
against 9.8 ms), so it is not the property engine's. Throw costs come from
a hand-written module run under Wasmtime 50.0.1's CLI with `-W
exceptions=y` and under Node with no flags. V8 14.6 enables
`--experimental-wasm-exnref` by default.

**Exceptions in hd's runtimes.** Node: hd already requires Node 26.13.1
(`crates/hd_command/src/node.rs`), which needs no flag. Wasmtime 49.0.2:
`Config::wasm_exceptions` exists only with the `gc` cargo feature
(`config.rs:1407`); without it, validation fails with "exceptions support
requires garbage collection (GC) to be enabled in the build"
(`config.rs:2646`). The exception object needs a collector, so add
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

**Spec rules this changes.** `std-testing.prop.generate-and-shrink`,
`.shared-instance`, `.shrink-fresh`, `.regression-file`,
`.regression-format`, `.discard-limit`; the `PropertyRunner` rules under
[Runner Capabilities](../../spec/std/testing.md#runner-capabilities); and
`flow.panic.def` in the language tier.

## Appendix E. Details

**The engine's parts**, each a port of Hegel's:

| Part | hd file | Hegel source |
| --- | --- | --- |
| Choice nodes, kinds, sort keys | `testing/choice.hd` | `core/choices.rs`, `core/float_index.rs` |
| Spans | `testing/choice.hd` | `core/state.rs:1726` |
| Generation phases | `testing/engine.hd` | `test_runner.rs:366-1125` |
| Shrinker, 12 passes first | `testing/shrink.hd` | `shrinker/*.rs` |
| Pass scheduler | `testing/shrink.hd` | `shrinker/scheduling.rs` |
| Execution cache | `testing/engine.hd` | `exec_cache.rs` |
| Database | `testing/database.hd` | `database.rs`, `test_runner.rs:1400` |
| Health checks | `testing/engine.hd` | `test_runner.rs:1137-1222` |
| Printer | `testing/print.hd` | `printer.rs` |

**Data model (stage 2).** A `ChoiceNode` is a kind with its constraint
and a value: `Int { min, max, towards }`, `Bool { p }`, `Float { min, max,
nan, inf }`, `Bytes { min_len, max_len }`, `Str { intervals, min_len,
max_len }`. The sort key is shortlex over per-node keys (Hegel
`choices.rs:130`, `:773`). A span is `{ start, end, label, depth, parent,
discarded }`. Labels are `u64` hashes of the generator's name.
`Choices` keeps its public members; their draws become typed nodes.

**Shrink passes to port first, in order (stage 3).** `remove_discarded`,
`delete_spans`, `try_trivial_spans`, `pass_to_descendant` and
`reorder_spans` (`shrinker/spans.rs:188`, `:68`, `:225`, `:289`, `:348`);
`delete_chunks` and `minimize_individual_choices` (`deletion.rs:20`,
`:161`); `zero_choices`, `binary_search_integer_towards_zero`,
`shrink_duplicates` and `lower_integers_together` (`integers.rs:121`,
`:187`, `:459`, `:392`); `sort_values` (`sequence.rs:19`). Later:
`shrink_floats`, string, bytes and `mutate_and_shrink` passes.

**Scheduler.** Hegel's: deterministic passes fixate after one
non-improving step; stochastic ones get six failures; the list re-sorts
by deletions, then shrinks; a stall limit grows with the slowest failing
step (`scheduling.rs:126-200`). Improvements stop at 500 (`core/mod.rs`
`MAX_SHRINKS`); hd's `shrink=` option becomes that cap.

**Database (stage 4).** `__regressions__/<module>/<slug>/<hash>` holds one
primary entry per failure origin (panic location and category);
`secondary/<hash>` holds superseded ones, capped at 50 (Hegel
`SECONDARY_CORPUS_CAP`, `test_runner.rs:205`). An entry starts
`hd-choices 1`, then one choice per line: `i -12`, `b 1`,
`f 0x400921fb54442d18`, `s "é"`, `y 0a0b`. Reuse replays every primary
entry, then a sample of secondary (Hypothesis `engine.py:1045`). Writes
are atomic renames, as in `files.rs:153` and Hegel `database.rs:111`.

**Health checks and printer (stage 5).** FilterTooMuch with Hegel's
thresholds (50 invalid under 10 valid; give up after 459) replaces the
10 × cases rule. TestCasesTooLarge counts cases that spend the draw limit
(`std-testing.limit`). LargeInitial checks the simplest case. TooSlow is
left to `timeout=`. The printer breaks the `Debug` text at 100 columns
with a port of Hegel's Oppen core only.

**Features hd lacks.** Wasm exceptions in test builds and the
`catch_panic` intrinsic (stage 1). No BigInt; a range of the full `u64`
keeps today's two-halves offset. No region allocator; the leak bound
replaces it. Labels need a stable hash of a function name: a const string
per generator, written by derived `Arbitrary`.

**Stages, with deletion lists.**

| Stage | Adds | Deletes | Net |
| --- | --- | --- | --- |
| 1 | compiler 90, Wasmtime config 10, host Rust 120 and TS 100, hd 260 | `property.rs` 217; `runner.rs` property path 150; `state.rs`, `provider.rs`, `abi.rs` property parts 100; `files.rs` regression 40 (to hd); `cases.ts` 330; `core.ts` 25; `testing.hd` `PropertyRunner`, `PropertyCase`, plumbing 70 | −350 |
| 2 | hd 450 | `Choices.next`, `next_edge`, `fresh`, `offset` 150 | +300 |
| 3 | hd 900 | stage 1's three passes 120 | +780 |
| 4 | hd 200 | stage 1's old-format reader and writer in hd, after one release of migration, 60 | +140 |
| 5 | hd 350 | discard-limit code 30 | +320 |

Later: state machines on spans, targeting (`targeting.rs`), regex and
grammar draws (`draws/regex.rs`, `lark/`), dates and time zones. Each is
its own design.

**Runtime and host checklist.** Parity: both hosts run the same engine,
so plans no longer diverge. Suspension: the catch wraps each resume of
the body's poll. Cancellation: time limits stay epoch traps (Wasmtime)
and supervisor stops (Node). Footprint: the leak bound caps growth at 64
MiB over the post-init heap. Sandbox: the engine's host capability is
`TestEngine` (case, best, report, database files), bound only for
property cases. Benchmarks: the two probes above become `hd test` timing
fixtures, counted in attempts, not seconds.

**Implementation phases of stage 1, about an hour each.** (1) Wasmtime
`gc`, `gc-drc`, `wasm_exceptions`; test: a hand-written throw module runs.
(2) Test-build panic helpers throw; test: an uncaught panic still reports
its category on both hosts. (3) `catch_panic` TIR primitive and Wasm
lowering; test: a stage fixture shows one `try_table`. (4) `TestEngine`
host capability on both hosts; test: CLI fixture for a trapping case.
(5) The hd case loop with today's three passes; test: every property
conformance fixture unchanged. (6) Delete the Rust and TS property paths;
test: `property-stateful-replay` and `commands-shrink-replay` pass.

**Parse log.** Both `text` blocks parse with
`scripts/hd-conformance.sh parse` (block 1: parse; block 2: parse).
Parsing checks syntax only. Block 2 also ran as the measured probe; block
1 uses the proposed intrinsic and does not type-check today.
