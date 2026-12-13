# Ownership per Rust: the checker marks moves, own/ elaborates drops

Proposal, 2026-12-13; domain: compiler internals (hd_check, hd_tir own/,
the owned-body verifier); not accepted. Issue
[#3095](https://github.com/HerringtonDarkholme/hd-lang/issues/3095).
It replaces the "Should the checker mark move, copy and borrow?" answer in
[docs/compiler/tir-v2.md](../compiler/tir-v2.md#should-the-checker-mark-move-copy-and-borrow).

## The proposal

The checker already decides every move, since #3059 made `List`, `Map`
and unbounded type parameters non-`Copy`. Today it throws that decision
away: it emits every read as `use`, and own/ proves moves again from
liveness and its own aliasing rules. When the two proofs differ, the
build fails with an internal error. This proposal makes the checker's
decision the only one, as rustc's MIR builder does:

- The checker writes one of three marks on every read: `copy`, `move` or `borrow`.
- own/ obeys those marks. It places drops, drop flags and counts, and it never proves a move or judges a borrow.
- A call result points only into what its signature's lifetimes name, as the checker already solves.
- The verifier checks the contract: no `copy` of a non-`Copy` type, no read of a place after its `move` on any path, and no move or change of a `borrow`'s place while its value lives.

The first example is the one #3088 met. Its `R` names no lifetime of
`&mut threads`, so `value` borrows nothing of `threads`:

```text
pub fn scope['s, R](mut code: impl FnMut(&mut Scope['s]) -> R) -> R:
    let mut threads = Scope { threads: [] }
    value := code(&mut threads)
    for thread in threads.threads:
        release(thread)
    value
```

```tir
today     %13 = Read copy [$2 .0] : List[usize]   -- internal error: copy of a non-copyable value
proposed  %13 = Read move [$2 .0] : List[usize]   -- the checker's mark; own/ adds no proof
```

## Open questions

1. Counted `Copy` values (`string`, `*T`): may own/ still turn a `copy` into a `move` or `borrow` under its own proof? **Recommendation:** yes, for `Copy` types only, as Swift's copy propagation does.
2. Where does a dropped local's last use come from? **Recommendation:** from the checker's loan live ranges, which its region solver already computes.
3. Must #3093 and #3094 land first? **Recommendation:** yes. Today own/ crashes on those checker holes; after this change they would miscompile.
4. Where does the verifier's move check run? **Recommendation:** wherever the owned-body verifier runs now (`verify_own` and checked builds).
5. Generic bodies: does a read of a `T` without a `Copy` bound stay `move` at an instance where `T` copies? **Recommendation:** yes, as in rustc; a `move` of a plain value costs nothing.

## Problems it solves

| Program | Today | Proposed |
| --- | --- | --- |
| `std.thread.scope` returning a reference (above, #3088) | own/ gives `value` the origins of every argument, so it cannot move `threads.threads` and copies a `List` | the checker's `move` stands; `R` names no lifetime of `threads` |
| `map_join!`'s worker reading `items[index]` of `T` without `Copy` (#3091) | `Read copy … : T`, an internal error in three cases | the checker reports `move-out-of-place`, or the code takes the item (`.take()`), as std does now |
| a field moved out while a call result that borrowed its owner lives (#3099) | own/ marks the stored value as an address and copies the field | the checker knows the result's lifetimes; the move stands |
| any mismatch the next feature brings | a new own/ special case per shape (#3099 added three) | none: own/ makes no move decision to mismatch |

Each row was an internal error at the build that found it. The thread
case is the open row in
[KNOWN_FAILURES.tsv](../../KNOWN_FAILURES.tsv); the others were patched
one shape at a time.

## How it works

**Marks.** `ReadMode` keeps its four values. The checker writes one of
three marks on each read, with the answers it already uses for
`use-of-moved-value`:

- `copy` when the read's type copies ([`ref.copy.structure`](../../spec/lang/13-values-and-references.md#r-ref.copy.structure)).
- `move` when the value moves where it is used ([`ref.move.sites`](../../spec/lang/13-values-and-references.md#r-ref.move.sites)). A body's result moves to its caller.
- `borrow` otherwise: every use only lends the value. Examples are a `&mut` read that reborrows, a match scrutinee, a switch tag and a callee value.

`borrow` is MIR's place use beside its `Copy` and `Move` operands, as in
`&mut *x` or `discriminant(place)`. A pattern's binding and a capture take
the same marks
([`ref.move.pattern`](../../spec/lang/13-values-and-references.md#r-ref.move.pattern)).
`Ref` stays as it is. `use` is gone.

**What own/ keeps.**

| Job | How, after the change |
| --- | --- |
| drop elaboration | move paths from the `move` marks, maybe-init dataflow, drop flags where a path is moved on some ways only (rustc's `ElaborateDrops`) |
| drop placement | after the last use of a local or of any loan of it, from the checker's loan live ranges |
| counts | `Retain` for each `copy` of a counted value, `Release` at its drop |
| storage | frame or cell, from what may point into a local; a call result points into what its signature names |
| counted-copy elision (Q1) | a `copy` of a `Copy` value may become `move` or `borrow` under its own proof; a `move` mark is never touched |

**What goes.** Every pass, or part of one, that proves a non-`Copy` read
can move: the move inference in `frame`, `moves`, `place_moves`,
`derive`, `promote`, `ref_copy` and known-null's move cases. The
`Uncopied` internal error becomes a verifier finding that cannot fire on
a checked body.

**Verifier.** One forward walk per body over the structured flow
(`own::flow`): a `move` empties its path, and a read, `Ref` or `move` of an
empty path is a finding. While a `borrow`'s value lives, its place stays
unmoved and unchanged: a `move` of it or a `Store` into it is a finding. It
is the same walk as `use-of-moved-value`.

## Cost

| Component | Change | Cost |
| --- | --- | --- |
| hd_check | write the mark it computes; export loan live ranges | about 150 lines added (estimate) |
| hd_tir own/ | delete the non-`Copy` move inference | 2,000 to 4,000 lines removed of 35,093 (an estimate from module headers; phase 3 measures it) |
| verifier | one move walk | O(N × P) bits per body, N instructions and P move paths; the existing flow walk |
| compile time | own/ runs fewer dataflow walks | lower; measured in phase 4 |
| runtime | non-`Copy` values: none. Counted `Copy` values: none with Q1's yes; one retain and release per elided copy with no | phase 0 counts both |
| Wasm size and web compiler gzip | less own/ code | smaller; the 2 MB cap is not at risk |

Cost per run stays proportional to the body: no new cache, no fixpoint
over bodies, no state that grows with the program.

## Appendix A: stress test

| Case | What happened | What the design does |
| --- | --- | --- |
| #3094: `r := f(&mut xs)` with `f: impl FnMut(&mut List[usize]) -> &usize`, then a move of `xs` | the checker accepts it; own/ crashes | without a fix this compiles silently: a use after free. Q3 puts the checker fix first, and phase 0 adds the case |
| #3093: a read-only loop element mutated | no diagnostic; own/ copies | same class as #3094: a checker hole becomes wrong code. Phase 0 |
| a partial move, then a drop of the rest (`p.name` moved, `p` dropped) | own/ drops by parts | move paths per field, as rustc; the existing `drop_flags` |
| a move on one branch inside a loop | own/ proves the move or copies | maybe-init dataflow and a drop flag; the checker already rejects a later read |
| a `!` function moving a `List` across a suspension | frame keeps it | the mark is a mark; the frame's storage decision is unchanged |
| the inliner copies a callee that moves its parameter | own/ recomputes the move | the inlined `move` moves the argument's temporary; the marks survive substitution |
| a string read 1,000 times in a loop (Q1 no) | moves at the last use | a retain and release per read: the reason Q1 recommends keeping counted-copy elision |
| a generic `T` read where `T = i32` | own/ proves a move or copies | `move` by declaration; free for a plain value |
| the REPL showing a non-`Copy` value | fixed in #3099 by a `Ref` | unchanged: a `Ref` is not a read |

The stress test found two blockers (#3093, #3094) and one cost question
(Q1). None of them changes the design; each orders its phases.

## Appendix B: prior art, with code

**rustc** decides `Copy` or `Move` by type when it builds MIR, and its
borrow checker runs on that MIR
([`consume_by_copy_or_move`](https://github.com/rust-lang/rust/blob/master/compiler/rustc_mir_build/src/builder/misc.rs)):

```rust
pub(crate) fn consume_by_copy_or_move(&self, place: Place<'tcx>) -> Operand<'tcx> {
    let ty = place.ty(&self.local_decls, self.tcx).ty;
    if self.infcx.type_is_copy_modulo_regions(self.param_env, ty) {
        Operand::Copy(place)
    } else {
        Operand::Move(place)
    }
}
```

Drop elaboration then reads those moves, with maybe-init dataflow and
drop flags
([`elaborate_drops.rs`](https://github.com/rust-lang/rust/blob/master/compiler/rustc_mir_transform/src/elaborate_drops.rs)).
hd takes both. It cannot take rustc's lexical drop point: hd drops
counted values at their last use (Q2).

**Swift** emits copies of copyable values in SILGen and removes them in
OSSA optimization. Noncopyable values get a move checker instead
([SIL ownership](https://github.com/swiftlang/swift/blob/main/docs/SIL/Ownership.md),
[SE-0390](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0390-noncopyable-structs-and-enums.md)):

```swift
struct FileDescriptor: ~Copyable { let fd: Int32 }
func use(_ f: consuming FileDescriptor) {}
let f = FileDescriptor(fd: 3)
use(f)        // a move the checker decides
// use(f)     // error: 'f' consumed more than once
```

hd takes the split: the checker decides non-`Copy` values, and an
optimizer may remove copies of counted `Copy` values (Q1).

**Koka and Lean 4 (Perceus)** insert `dup` and `drop` in one pass over an
IR with none, and a value's last use consumes it
([Perceus, PLDI 2021](https://www.microsoft.com/en-us/research/publication/perceus-garbage-free-reference-counting-with-reuse/)):

```koka
fun map(xs, f)            // after Perceus: f is duplicated where it is used twice
  match xs
    Cons(x, rest) -> { dup(f); Cons(f(x), map(rest, f)) }
    Nil -> { drop(f); Nil }
```

hd's counted-copy elision (Q1) is this rule for `Copy` values. Perceus
has no non-`Copy` values, so it has no checker to agree with.

## Appendix C: alternatives considered

- **#3088's side table.** The checker exports each call's result dependencies, and own/ reads them. It fixes one shape, and own/ still proves moves of its own. Rejected by #3095.
- **No counted-copy elision (Q1 no).** Simpler, but every counted read pays a retain and release. Phase 0 measures it before the owner picks.
- **Keep `use` and fix own/ shape by shape.** This is what #3088, #3091 and #3099 did. Each fix added code, and the next feature found the next shape.

## Appendix D: today in hd

- tir-v2.md's answer is "No": every read is a copy by meaning, and moves are an optimization. #3059 made that false for `List`, `Map` and unbounded type parameters.
- The checker's `moves.rs` (1,367 lines) computes every move to report `use-of-moved-value` and `move-out-of-place`, then drops it.
- own/ is 30,841 lines in `crates/hd_tir/src/own/` plus 4,252 in `own.rs`. Insertion makes every `use` a `copy`; later passes weaken copies under their own proofs.
- A non-`Copy` `copy` that survives is the `Uncopied` internal error in `hd_driver` (`own.rs`, "copy of a non-copyable value").
- One known row cites #3095: `std/thread/a-scopes-closure-returns-a-reference-its-threads-borrow.hd`.

## Appendix E: details

Compiler internals checklist:

- **Pipeline position:** the marks are written at TIR lowering in hd_check; own/ runs after, unchanged in order.
- **Invariants:** a `copy` read's type copies; no read after a `move` on any path; a `borrow`'s place is not moved or changed while its value lives; `use` never reaches own/.
- **Data layout:** none new; `ReadMode` already holds `copy`, `move` and `borrow`.
- **Worst case:** the verifier's walk is O(N × P) per body; drop elaboration is the existing walk. Generated tests at width 1000 and depth 20 count walk steps.
- **Caching and determinism:** the marks are part of the checked body, so its hash covers them; no new key.
- **Budgets:** none new.
- **Tests:** each phase adds stage cases in `own/` and conformance rows; the four issue cases are the done check.
- **Rollback:** each phase is one commit; reverting phase 2 restores own/'s proofs.

Phases, about an hour each:

| Phase | Work | Test |
| --- | --- | --- |
| 0 | fix #3094 and #3093 in the checker; count retains with counted-copy elision off | both issue cases rejected; a count table in the PR |
| 1 | the checker writes `copy`, `move` and `borrow`; the verifier checks them | every stage case and focused conformance pass with marks present |
| 2 | own/ insertion keeps the marks; drops follow loan live ranges | the thread-scope row and #3099's case pass in dev, optimized and checked |
| 3 | delete the non-`Copy` move inference, pass by pass | stage baselines unchanged except removed counts |
| 4 | rewrite tir-v2.md and ownership.md; measure compile time | docs build; a before and after table |

## Parse log

The one `text` block (`scope`) parses with `scripts/hd-conformance.sh
parse`; parsing checks syntax only. It is `lib/std/thread.hd`'s `scope`
with its comment and the `wait` bookkeeping cut.
