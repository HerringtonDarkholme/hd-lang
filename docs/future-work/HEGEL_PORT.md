# Hegel's Engine In `std.testing`

The property engine in `std.testing` is Hegel's, ported into hd. Its rules
are [property tests](../../spec/std/testing.md#property-tests),
[draw limit](../../spec/std/testing.md#draw-limit) and
[runner capabilities](../../spec/std/testing.md#runner-capabilities).
This record keeps the owner's choices and the two stages left to build.

## Chosen

1. Stage order: typed choices and replay; the engine in hd with fresh
   instances; Hegel's span shrinker, scheduler and execution cache;
   in-instance reuse as its own design; the database and health checks.
2. Panics are unchanged: [`flow.panic.def`](../../spec/lang/06-control-flow.md#r-flow.panic.def)
   stays, and there is no `catch_panic` before stage 4.
3. `shrink=` counts attempts, the public budget. Internally there are also
   max improvements, max stall and a deadline.
4. A deterministic trap shrinks through a restart; a timeout shrinks only
   when the test opts in (`shrink_timeouts=true`).
5. One integer choice covers the full `i64` and `u64` domains.
6. A continue bit per element in every collection.
7. Regression entries are typed, keyed by origin and versioned, with a
   secondary corpus. A file with no version header is ignored with the
   notice "Ignoring a regression entry from an unsupported format. The
   property will run with normal generation."
8. Growth-OK covers the core engine only. State machines, targeting, regex,
   grammar and date draws wait for their own decisions.
9. `assume(false)` returns. After a discard only an ordinary panic counts
   as a discard; a timeout, heap exhaustion, stack overflow or engine fault
   reports as itself.
10. A case that draws past its limit is `DrawLimitExceeded`: its body is
    skipped and it does not count toward `cases`.
11. A passing shrink attempt keeps its instance; only a failing attempt
    gets a fresh one. A would-be improvement that was not first in its
    instance is rerun fresh before it is accepted.

## Stage 4: In-Instance Reuse

A panic is caught as a Wasm exception, so failing cases and shrink
attempts reuse their execution instance; the engine instance is never
inside the catch. Runtime integrity, case isolation and shrink validity
are separate checks; final replay answers only the last.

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
| the final candidate | shrink validity | not affected | fresh final replay |

**`heap-exhausted`.** It reaches `panic_with` at `lib/std/rt/alloc.hd:533`
and `:605` and `lib/std/rt/memory.hd:330`, and `Helper::Panic`, which calls
`PanicWith`, at `crates/hd_wasm/src/rt.rs` 3061, 3308 and 4081. A throwing
`PanicWith` would make all six catchable.

**Heap limits.** The hard limit uses Wasmtime store limits and the Node
memory maximum; a breach is `Trapped`. The restart threshold, min(64 MiB, a
fraction of the hard limit), is separate.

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

**Measure first.** Through the real `PanicWith` path, its host `panic`
import and message formatting, on Wasmtime and Node, before any speedup
claim.

## Stage 5: Database And Health Checks

A database keyed by origin plus the secondary corpus, and health checks
with FilterTooMuch thresholds. It deletes stage 1's one-entry file path and
the 10 × `cases` discard rule. Tests: the thresholds, and primary and
secondary replay.

## Not Doing

- **Recoverable panics before stage 4:** a caught panic leaves loan flags,
  tasks, scopes and half-changed objects with no recovery contract.
- **A serialized engine continuation per attempt:** every pass would become
  a resumable state machine.
- **Rebuilding a dead engine from a host-side attempt log after a Node
  timeout:** it recreates the continuation problem; shrinking stops instead.
- **Migrating old regression files:** they are dropped with a notice.
- **BigInt or a two-half integer encoding:** one `u64` index covers every range.
- **One length draw per collection:** it blocks element deletion.
- **Running drops on unwind:** a cleanup landing pad in every function with
  owned locals, and a new path in every backend.
- **A region reset in `std.rt.alloc`:** the engine and the case share one
  heap; a reset needs a second allocation mode.
- **Restoring a memory snapshot on Node:** O(heap size) per attempt.
- **Linking libhegel or keeping the engine on the host:** the engine is hd.
