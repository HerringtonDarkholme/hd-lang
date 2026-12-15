# TIR v3: structured SSA with owned values

Proposal, 2026-12-15; domain: compiler internals; not accepted.
Supersedes #3156.

## The proposal

TIR keeps structured control (`Block`, `If`, `Loop`, `Match`) but values
cross it only as SSA. `If` and `Match` yield results, and a `Loop` takes
its loop-carried values as region arguments. A local that is never lent
past one call and never shared by a closure becomes a value, so its field
writes become inserts. Each value is owned, borrowed or trivial. Copies
and destroys are explicit, and a verifier checks every owned value is
consumed once on every path.

```text
# hd                          # TIR v3 (one body, promoted locals)
let mut cur = Cursor { at: 0 }      %0 = Record Cursor { 0 }            owned
while cur.at < n:                   %r = Loop iter(%c = %0) -> Cursor:
    step(&mut cur)                    %a = Extract %c .at
                                      %t = Prim Lt %a, %n
                                      If %t then:
                                        %c2 = Call step(inout %c)   # x in, x out
                                        Continue %c2
                                      else: Break %c
use(cur)                            Call use(%r)                        # consumes %r
```

The back edge is `Continue %c2`: the value the next trip sees is an
operand, not a place a pass must rediscover.

## Open questions

1. Adopt structured SSA with region arguments for promoted locals?
   **Recommended: yes.**
2. Treat a lend that ends with its call as a value in and out
   (`%c2 = step(inout %c)`)? **Recommended: yes**; without it, every local
   with a `&mut self` method call stays memory and the design gains little.
3. Promote by a pass after checking, not inside the checker?
   **Recommended: yes**; the checker learns a local is lent only at a
   later call.
4. Close #3156 (dataflow over places) as superseded?
   **Recommended: yes**; its memory half moves to phase 5 here.

## Problems it solves

| Program | Today | With the proposal |
| --- | --- | --- |
| A loop lends a struct local to a call (#3152) | `lent_fields` read the initializer as the field's value and missed the call's write on the back edge; release Wasm hung | the field is `Extract %c .at` of a region argument; nothing claims it is the initializer |
| `FoldHasher` lent to `write_num` (#3150) | pricing can't see `bits = 0` at the call, so the 128-bit path stays | `bits` is an operand of the record; constant folding sees it |
| `match parse(t): .Ok(v) => use(v)` | move paths and drop flags decide what to drop of `%3` | `Destructure %3` consumes it; the other variant's payload is destroyed on its path |
| Inlining a callee with owned locals (#3148) | counts were re-derived after inlining, and ordering them was a day-long dead end | the callee's ownership is already valid IR; inlining copies it |

## How it works

**Value kinds.** Each value has one kind: `owned` (consumed exactly once
on every path), `borrowed` (valid inside the scope of the owned value it
borrows, ended by `EndBorrow`) or `trivial` (Copy types). `Copy` makes an
owned value from a borrowed one; `Destroy` consumes one. This is Swift
OSSA's model.

**Regions.** `If`, `Match`, `Loop` and `Block` declare result types.
`Loop` declares arguments; `Continue` passes new values for them and
`Break` passes the loop's results. A `Scope` cleanup suite receives the
owned values live at its exit as arguments.

**Promotion (mem2reg).** After checking, one linear pass per body:
1. Mark each local as memory if a `Ref` of it outlives one call, a
   closure captures it `Shared` or `Frame`, or a `Read` goes through a
   pointer to it. All others are promoted.
2. Rewrite promoted locals with Braun et al.'s algorithm (sealed blocks,
   trivial-phi removal), giving region arguments instead of phis. A
   `Read [$x .f]` becomes `Extract`; a `Store [$x .f]` becomes `Insert`;
   a call lend becomes an `inout` operand and a new definition.

**Memory.** Memory locals, globals, the heap and pointers keep places,
`Read` and `Store`. Their facts use one MemorySSA-style chain built on
demand: each memory read names the store or call that last defined it.

**Ownership.** Promoted values need no drop flags: a conditional move
puts a `Destroy` on the other path. Drop flags, move paths and loans
remain only for memory locals. The verifier runs in checked builds after
every pass.

**Lowering.** Values live across a suspension point go to the frame,
from liveness (LLVM's coroutine split). Wasm emission maps region
arguments and results to locals, then runs `hd_wasm`'s existing
coalescing (`opt.rs`, `coalesce`).

**Encoding.** It stays data-oriented: the same flat columns, plus
`region_args` and `region_results` as CSR columns keyed by `Inst`, and one
`kind` byte per value. No new per-node allocation.

## Cost

| Component | Change | Basis |
| --- | --- | --- |
| Ownership passes (`hd_tir::own`, 43,395 lines) | shrink to memory locals; expected to fall well below half | estimate, not measured |
| Place tracking in `hd_opt` (`lent_fields`, `known_variant`, load reuse, `sroa`) | replaced by def-use on values | estimate |
| New code | promotion pass, region arguments, verifier, lowering of arguments | estimate: 4,000 to 6,000 lines |
| Compile time | promotion is linear in rows; the verifier runs only in checked builds | to be measured per phase |
| Runtime and Wasm size | must not regress; each phase lands with identical or better output on the 103 programs | gate |
| Web compiler gzip | measured per phase against the 2 MB cap | gate |

Per-run cost is linear in a body's rows and independent of the rest of
the program. Unchanged bodies keep their cached TIR.

## Appendix A. Stress test

| Case | What happens | What the design does |
| --- | --- | --- |
| `xs.push(1)` in a loop (`&mut self`) | the most common lend; forcing memory would cancel the design | a lend that ends with its call is `inout`: `%xs2 = push(inout %xs1)` (question 2) |
| `let r = &mut x` kept across statements | the reference outlives one call | `x` stays memory; MemorySSA serves it |
| `if c: &mut xs[0] else: &mut ys[0]` (#3147) | the result is a reference borrowed from one of two owners | a `borrowed` region result whose scope ends before either owner is consumed; the verifier rejects anything else |
| `match parse(text):` moving one payload | partial move | `Destructure`, then `Destroy` of the parts not moved |
| `if c: consume(s)` | conditional move | `Destroy %s` on the else path; no drop flag |
| a value live across `fetch!()` | SSA values can't survive suspension as locals | frame slots from liveness at lowering |
| a closure sharing `count` | shared mutable capture | `count` stays memory |
| `defer` cleanup reading a promoted local | cleanup runs at every exit | the suite takes the live values as arguments |
| 1000 locals in one body, loops 20 deep | promotion must stay linear | Braun's algorithm is linear in uses; a generated test counts the work at width 1000, depth 20 |
| the checker's lend information | it is complete only after the body is checked | promotion is a pass after checking (question 3) |

## Appendix B. Prior art

**Swift SIL, OSSA** ([docs](https://github.com/swiftlang/swift/blob/main/docs/SIL/Ownership.md)):

```text
%1 = load [copy] %0 : $*Klass        // owned
%2 = begin_borrow %1 : $Klass        // borrowed
apply %f(%2) : $(@guaranteed Klass) -> ()
end_borrow %2 : $Klass
destroy_value %1 : $Klass            // consumed exactly once
```

hd takes the three kinds and the verifier. It differs on `inout`: Swift
keeps `inout` as an address; hd turns a lend that ends with its call into
a value in and out.

**MLIR `scf.while`** ([docs](https://mlir.llvm.org/docs/Dialects/SCFDialect/)):

```text
%r = scf.while (%c = %init) : (i32) -> i32 {
  %t = arith.cmpi slt, %c, %n : i32
  scf.condition(%t) %c : i32
} do {
^bb0(%c: i32):
  %c2 = func.call @step(%c) : (i32) -> i32
  scf.yield %c2 : i32
}
```

hd takes structured regions with arguments and results. It keeps Wasm's
`Break`/`Continue` to labels rather than MLIR's two-region loop.

**Cranelift frontend, Braun et al.**
([cranelift-frontend](https://docs.rs/cranelift-frontend)):

```rust
let x = Variable::new(0);
builder.declare_var(x, types::I32);
builder.def_var(x, v0);
// ... later, in another block
let v = builder.use_var(x);   // inserts block params as needed
builder.seal_block(header);   // all predecessors known
```

hd uses the same algorithm, run as a pass after checking.

**Hylo (Val) `inout`** ([site](https://www.hylo-lang.org/)):
mutable value semantics, where `inout` is a value lent in and returned.
hd's lend that ends with its call is this.

**LLVM MemorySSA** ([docs](https://llvm.org/docs/MemorySSA.html)): each
load names its defining `MemoryDef`. hd uses it for memory locals only.

## Appendix C. Alternatives considered

- **Derived CFG and dataflow over places (#3156).** It fixes the back-edge
  bugs, but every analysis still tracks places itself.
- **A CFG IR like MIR.** It needs a stackifier to get back to Wasm and
  rewrites every pass, at #3148's risk scale or worse.
- **Sea of nodes.** V8 replaced it with Turboshaft, a CFG IR ([V8 blog, 2025](https://v8.dev/blog/leaving-the-sea-of-nodes)): scheduling
  and debugging cost more than they gained.

## Appendix D. Today in hd

- Values are instructions, but locals are mutable places: `Read`, `Store`
  and `Ref` appear 887 times in 112 files across `hd_tir`, `hd_opt`,
  `hd_wasm` and `hd_driver`.
- Control is structured (`crates/hd_tir/DESIGN.md` §4.13.11); joins pass
  values through block tails, `Break` values or `Store`s.
- Ownership is derived after inlining from places, with move paths and
  drop flags: `hd_tir::own`, 43,395 lines.
- `hd_wasm` already runs liveness and local coalescing.

## Appendix E. Details

- **Pipeline position:** promotion after checking and before `hd_opt`;
  ownership kinds are assigned by promotion; lowering to Wasm locals at
  emission.
- **Invariants:** every owned value is consumed once on every path; a
  borrowed value's uses lie in its borrow scope; region arguments match
  every `Continue`.
- **Data layout:** flat columns plus CSR `region_args` and
  `region_results`; one `kind` byte per value.
- **Complexity:** promotion and verification are linear in rows; memory
  chains linear in memory operations.
- **Caching and determinism:** TIR v3 is cached by body hash, like TIR
  today; promotion is deterministic.
- **Rollback:** each phase lands alone, with identical or better output;
  a bad phase is reverted without touching the others.

**Phases**, each landing on a green run with net lines deleted where it
replaces code:
1. Region arguments and results in TIR, with no producer yet; a stage
   test prints them.
2. Promotion pass for locals with no lend at all; identical Wasm on the
   103 programs.
3. Call lends as `inout`.
4. Value kinds and the verifier; drop flags limited to memory locals.
5. MemorySSA for memory locals; delete `lent_fields` and the place
   tracking in `known_variant` and load reuse.
6. Move each remaining ownership pass onto value kinds, deleting its
   place logic.
