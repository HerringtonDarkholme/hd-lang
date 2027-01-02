# TIR: Places And Explicit Ownership

TIR's places, read modes and ownership statements, the ownership passes
and the inliner. What a backend reads is
[Lowered TIR](#lowered-tir-what-a-backend-reads).

TIR itself, its columns, catalog and invariants are
[docs/compiler/tir.md](tir.md) §4.13.11
([selfhost/src/tir/body.hd](../../selfhost/src/tir/body.hd)). The
ownership passes are hd, in `selfhost/src/own/`; the inliner
is `selfhost/src/inline/`; the driver runs both
(`selfhost/src/driver/run.hd`, and `selfhost/src/program/` for the code stage).

## Contents

1. [Summary](#summary)
2. [Decisions](#decisions)
3. [The IR](#the-ir)
4. [What the checker lowers](#what-the-checker-lowers)
5. [What the checker emits](#what-the-checker-emits)
6. [The ownership passes](#the-ownership-passes)
7. [Lowered TIR: what a backend reads](#lowered-tir-what-a-backend-reads)
8. [The inliner](#the-inliner)

## Summary

TIR has one idea and one duty beyond a typed IR.

The idea is the **place**: a root (a local, a top-level binding, an
instruction's value, a pointer value, or a reserved frame slot) followed
by projections (dereference, field, list element, enum variant), as in
Rust's MIR. A place is an operand, not a value. Three instructions use
it: `Read` gives the value at a place, `Store` replaces it, and `Ref`
takes its address. A field write through `&mut Body` is one instruction,
`Store [*$0 .x] 1.0`, and a field read through a reference is one
`Read`. Struct field writes do not rebuild their parents.

The duty is **visible ownership**. Each `Read` says how it reads: `copy`
(takes a count), `move` (takes the place's count and leaves it empty)
or `borrow` (no count). Drops, retains, releases and drop flags are
statements. The checker marks every read `copy`, `move` or `borrow`
from types and use sites. The ownership passes keep those marks
(one exception, below), add the counts and drops, and move a `copy` to
`move` at its last use, per instance, after the folds and the inliner.

- **Steps.** [The pipeline source](../../selfhost/src/own/run.hd)
  lists the complete order. Cleanup scopes and cancel exits are lowered
  to blocks first (`own/scopes.hd`). Then come returned-loan places,
  local references, struct copies, temporaries, value aliases and
  forwarding, late reads, and insertion. Borrow, move, capture moves,
  known-null and arm drops share one batch. Self-store
  narrowing and copied-parameter lending consume that result.
  Plain-reference ends precede overwritten-value releases,
  borrowed-result retains and operation and boundary counts, which share
  the final splice. Anchors and the copy verifier finish the
  pipeline. Empty batches do not rebuild.
- **Only weakening holds up to the splice.** Insertion to arm drops only
  weaken, delete or move what insertion wrote. The steps after the
  splice add statements (`LoanEnd`, `Release`, `Retain`, boundary
  counts), so "correct after any prefix" covers the first part only.
- **Per instance.** The driver instantiates each instance from its
  item's checked body (`pkg.mono.instance.instantiate`: types substituted, bound
  calls chosen as impl or builtin calls), runs the structure folds and
  the inliner at its type arguments, in the order of
  `selfhost/src/opt/steps.hd`, then the passes, so `OwnCx::counted` answers
  on concrete types. Dev and release builds run these stages in the same
  order. A generic local function is lifted to its own instance
  (`selfhost/src/tir/lift.hd`), so no instance body holds a generic
  sub-body.
- **One job per component.** The driver sends the inlined bodies to the optimizer
  stage (`selfhost/src/program/job.hd`), which runs the passes, the proofs,
  the selects, the verifier, elaboration, the SIMD legalization, the
  arithmetic's modes and the tail marks on it and returns the owned body.
  The stage asks the driver for a
  layout, signature or summary fact the first time a body needs it
  (`selfhost/src/program/back_host.hd` over `selfhost/src/unified/host.hd`) and keeps the answer. `HD_WORK`'s
  `stage_fuel` counts the instructions a stage runs, the same on every
  machine, so a test can bound its growth
  (`crates/hd_command/tests/command/tests/stage_work.hd`).
- **`OwnCx` has about 70 methods.** They include release summaries of
  callees, promoted arguments and exclusive copies, so the passes read
  facts of other bodies.
- **Cross-function and whole-program work.** The inliner copies callees
  into callers before the passes in every build (`selfhost/src/inline`).
  Release adds per-instance summaries with a fixed point over recursive
  groups, exclusive copies of bodies with reference parameters and
  argument promotion ([docs/compiler/optimizer.md §9](optimizer.md#9-release-summaries)).
  Pointer-loan decisions are a whole-program link pass in every build
  (`selfhost/src/own/pointer`). The owner allows whole-program and
  cross-function analysis.
- **Boundary ownership is planned once per instance.** The driver's type-indexed
  `ParameterMode` query supplies the declaration and function-value
  conventions, and the link sends the emitter what each call takes,
  keeps and leaves quiet. From those and the body, `pkg.memory.borrows`
  plans once per instance which parameters and captures it borrows,
  keeps or takes, and `pkg.memory.lent` which values and locals hold no
  count, short loans among them, and takes their counts out.
- **Counts lower through per-type shims.** A count of a value that is
  not one address calls its type's retain or release shim, a lowered TIR
  body per type (`pkg.layout.shims`); a `Drop` hook runs in place, where
  the value lives.

## Decisions

**Fixed by the owner.** RC on Wasm linear memory with the cycle
collector, never Wasm GC. A reference is one thin address. Interior
references carry no tag: a counted reference always refers to a whole
object, so a `*T`'s counts read the header (docs/compiler/wasm.md
§23.30). Bounds-check elimination is separate.
Compile time, memory, compiler size and cognitive load count as much as
run time.

**Decided by the owner: the checker does not do reference
counting.** It emits places, marked reads, stores and references. All
count work (retains, releases, drops and known-null) is done by passes over the same TIR in `selfhost/src/own`. There is no
second IR, and the checker holds no count rule.
[The checker marks every read](#the-checker-marks-every-read)
gives the marks and the one case where the passes change one.

## The IR

Most of TIR keeps its documentation in docs/compiler/tir.md
§4.13.11: the flat columns of `Body`, values as instructions,
structured control, calls, closures, suspension, providers, coercions
and constructions. This section covers places and ownership.

### Places

A place names where a value lives. It is a **root** and zero or more
**projections**, read left to right (`PlaceRoot`, `Proj`).

| Root | Written | Meaning |
| --- | --- | --- |
| local | `$3` | a parameter, binding or hidden local of the body |
| global | `@app.main.counter` | a top-level binding, with its type |
| value | `%7` | an instruction's value: a temporary, read-only unless a dereference follows |
| pointer | `ptr %7` | the value a `std.rt.memory.Ptr[T]` addresses: a `Read` moves it out, a `Store` drops nothing (`module.rt.ptr.read`, `module.rt.ptr.write.over`) |
| frame slot | `^2` | reserved: a slot of the function's frame; no stage writes it |

| Projection | Written | Meaning |
| --- | --- | --- |
| dereference | `*` before the root or after a projection | the place a reference value refers to |
| field | `.x` | a struct field or tuple element, by declaration index; embedded fields are explicit steps |
| variant | `as .Circle` | the payload of an enum value known to be that variant, before its fields |

Examples, with the source they come from:

| Source | Place |
| --- | --- |
| `body.x` where `body: &mut Body` | `[*$0 .x]` |
| `nested.body.x` on a local | `[$1 .body .x]` |
| `bodies[i].vx` where `bodies: &mut List[Body]` | `[*%5 .vx]`, `%5` the `index` call's `&Body` |
| `f().x` where `f` returns `&Point` | `[*%3 .x]` |
| the payload `r` of `.Circle(r)` matched in `$0` | `[$0 as .Circle .r]` |

Two places **overlap** when one's projection list is a prefix of the
other's after their roots match. Overlap is the one aliasing test the
passes use; a dereference of a reference that came from elsewhere
overlaps every place of its referent type that a reference can reach.
A reference reaches a local only when one outlives the one call it
lends to, or a closure shares the local: a local reference that one call
takes, and whose result holds none, is dead outside that call, so a
store into the local elsewhere overlaps no dereference.

A place's intermediate types are not stored. The instruction's `ty` is
the place's type; each step's type is the base type's declared field
type, substituted.

### Reads, stores and references

| Tag | Operands | Type | Meaning |
| --- | --- | --- | --- |
| `Read` | a: place, b: mode | the place's type | the value at the place. The checker marks it `copy`, `move` or `borrow`; mode `use` is its unmarked state before marking, which the passes refuse |
| `Store` | a: place, b: value | `void` | replaces the value at the place: the new value moves in, and a `Release` after it drops the old one. A store known to find its place empty drops nothing (`own/overwrites.hd`) |
| `Ref` | a: place, b: `0` shared or `1` mutable | `&T` or `&mut T` | the address of the place. A local root makes the local addressable: a frame slot or a cell, as the storage pass decides |

**Read modes.** A value produced by `copy` or `move` owns one count of
each counted leaf it holds; a `borrow` value owns none and is valid
while its place is unchanged.

| Mode | Count | The place afterwards | Who writes it |
| --- | --- | --- | --- |
| `use` | undecided | unchanged | the checker, before it marks the read |
| `copy` | one more of each counted leaf, stated as a `Retain` | unchanged | the checker; insertion adds the `Retain` |
| `move` | the place's own | empty: zeroed, or known dead | the checker; the move pass at a last use |
| `borrow` | none | must not change while the value lives | the checker |

For a type with no counted leaf every mode costs nothing, and the
emitter emits the same loads for all four.

**Where values are owned.** A call's result, a construction, a `copy` or
`move` read, a `Ref` of a celled local and a `Closure` produce
owned values. A use of a value either **consumes** it (a `Store`, an
owned argument, a construction part, a `Return` or `Break` value, a
capture, a coercion that keeps its operand's values) or **lends** it (a
borrowed argument, an operand of `Prim`, the root of a place). After the passes, every owned value has exactly one consumer or
one `Drop`. A coercion that keeps its operand's values (`Weaken`,
`Variance`, `RowSubsume`, `SuspendFnToCtor`, `Identity`,
`ProviderAsRef`) is its operand under another type: it takes the
operand's count, and a coercion of a `borrow` read is a borrow too.

### Ownership statements

The passes write these; the checker writes none but the pointer loans.

| Tag | Operands | Meaning |
| --- | --- | --- |
| `Drop` | a: place | releases the value at the place and leaves it empty. A drop of an empty place does nothing |
| `Retain`, `Release` | a: the instruction whose value they count, b: a shared count record | a count the passes state: a copy's retain, an overwritten value's release, a borrowed result's retain, an operation's or a boundary's count (`own/counts.hd`) |
| `FlagSet`, `FlagClear` | a: place, b: local | set and clear the drop flag local b of move path a, a part of a local or a value in place (`selfhost/src/own/drop_flags.hd`). Every init of a path sets the flags at and under it, a move or a repeated drop clears them; a `Drop` hook runs when its nearest flag and every flag under it hold. A cell's or frame slot's statement writes the flag slots of its layout instead of b |
| `Box` | a: local, b: a box word | makes local a's cell where its scope starts (`own::storage::boxes`) |
| `LoanBegin`, `LoanClose` | a: the loan's site or `LoanBegin` | run-time pointer loans, which the checker places from its lifetime regions (`selfhost/src/tir/loans.hd`; docs/compiler/ownership.md); what each takes and which accesses check is decided at the link (`own/pointer/enforce.hd`) |
| `LoanEnd` | a: place | ends the pointer loans a whole value or local holds, with no release: the `Drop` of a value that holds only references that can own nothing (`own/loan_ends.hd`) |
| `OwnLoans` | a: place of a counter local | a use of the own-loan counter a closure shares (`selfhost/src/own/share_counters.hd`) |

**The exit set.** A body has one exit (`Return` branches to it). Its
`exit_drops` column lists the owned locals that may still hold a value
there; the exit drops them. Insertion fills it, and known-null removes
the locals that are empty on every path to the exit, and notes, per way
out, those empty there (`exit_empty`), which that way out neither
releases nor tests. Each other way out than the root's end shares the
exit set's code (`exit_tree`, `exits`, as rustc's `DropTree`): a node
releases one local and runs an older one next, and a `Return` or
cancelled return branches to the youngest local named before it that is
not empty there, with nodes keyed by (local, next) so ways in that skip
the same locals share them. The code is O(locals) per sub-body for
straight-line code, not O(ways out × locals). A sub-body with one such
way out keeps its copy there. A `Break` or `Continue` that leaves a block gets explicit `Drop`s of what that block
still owns, before the jump. Each suspension point's cancel block
(`Body::cancel`) releases what the point holds, runs the cleanup suites
around it and returns cancelled.

### Encoding, wire format and caching

**The place word.** A place operand is one data word. With bit 31 set,
it is a bare local `$n` (bits 0 to 30), with no record, so a plain local
read costs one word. With bit 31 clear, it is the offset of a place
record in `extra` (`pkg.tir.body.Place`):

```text
[len, root kind, root word, (root word 2), projection word ...]
  root kind 0 local     root word: LocalId
  root kind 1 global    root words: DefId, Ty         (ID words, remapped by the wire)
  root kind 2 value     root word: Ref
  root kind 3 frame     root word: slot               (reserved)
projection word: top 2 bits the kind
  00 field     bits 0..29: field index
  01 deref     no payload
  10 element   the next word is the index Ref
  11 variant   bits 0..29: variant declaration index
```

`Read` keeps its mode in data word b. `Point.shift`'s `self.x += dx`:

```text
local $0 self: &mut Point [param]   local $1 dx: i32 [param]
extra:  @0 [4, 0, 0, 1<<30, 0]       # $0, deref, field 0 (x)
%0 = Read      a=@0       b=use : i32
%1 = Read      a=$1|bit31 b=use : i32
%2 = Prim Add  [%0 %1]          : i32
%3 = Store     a=@0  b=%2       : ()
```

The read and the store share one record: a place record is immutable
data, and a place's root and indices are values evaluated once.

**Wire format.** `write_body` and `read_body` write per-body tables,
then the columns, with ID words of `extra` remapped by `id_words`: a
place record's global root has its `DefId` and `Ty` as ID words, every
other word is copied. Since instructions share place records, a body's
ID words are collected once per `extra` position before they are
remapped. The `check` entry stores the checker's TIR (every read marked, no
ownership statements). An owned body's pass columns (`exit_drops`,
`cancel` and the rest) go in an owned section after the locations,
which only the dev build's stored `owned` entries carry
([where and when the passes run](#where-and-when-the-passes-run);
docs/compiler/tir.md, "The wire form").

### Invariants

The verifier's invariants are numbered in docs/compiler/tir.md
§4.13.11's list. The ones about places and ownership:

1. **Places are well formed.** A local root names a local of the body;
   a value root precedes its user and is visible there; an element
   index precedes its user; no stage writes a frame root.
2. **Stores and mutable references reach writable places.** A `Store`
   or a `Ref` with `b = 1` has a local, global or pointer root, or a
   dereference or an element in its projections. A value root is never
   written in place.
3. **Checker output has no ownership.** Before the passes every `Read`
   has the checker's mark, `copy`, `move` or `borrow` (docs/compiler/tir.md
   invariant 26; the passes refuse `use`), and there is no `Drop`, flag statement,
   `exit_drops`, `cancel` or stable-list row. The checker does write the
   run-time pointer loans, `LoanBegin` and `LoanClose`
   (`selfhost/src/check`), from its lifetime regions; the passes copy
   them as any statement, and the first one names a counter local and
   adds its `OwnLoans` uses where a closure shares a pointer's own loans
   (`selfhost/src/own/share_counters.hd`).
4. **After the passes, ownership balances** (checked by `pkg.tir.owned.verify`
   in debug and checked builds): every owned value has exactly one
   consumer or one `Drop` on each path; no `Read` of a place follows its
   `move` on any path without a `Store` in between; no `borrow` value is
   live across a write to an overlapping place or a suspension point.

## What the checker lowers

The checker type-checks and emits TIR in one walk, as Zig's Sema does,
rather than building a typed tree that a later pass lowers (Rust's THIR,
Swift's SILGen). That keeps one walk and one IR. The cost of fusing is
that representation decisions leak into the type checker, so the rule
is (owner):

**The checker lowers only what needs type information.** Method and
trait resolution, coercions, match decision trees, and sugar whose
meaning depends on types (`?`, interpolation, `for` over an `Iterable`)
stay in the checker. Representation and ownership do not: copies,
drops and reference forms belong to passes over
TIR or to the emitter. A checker change that adds representation work
is a design violation.

## What the checker emits

The checker's forms, as the `tir` stage view prints them. Notation: `$n`
a local, `%n` a value, `[...]` a place. Ownership appears only after the
passes (the `own` view).

### Locals and `let mut`

A `let` binding, `:=` and a `let mut` are all locals; `mut` matters only
to the checker's writability rules. `let i = n; i = i - 1` is
`Store [$1] (Read [$0])`, then `Store [$1] (Prim Sub [Read [$1] 1])`. A
local declared with no initializer is not stored until its first
`Store`, which finds its place empty and so releases nothing.

### Field reads

`p.x` on a local is `Read [$0 .x]`; through a reference,
`fn by_ref(p: &Point) -> i32: p.x` is one `Read [*$0 .x]`. The emitter
loads only `x` (docs/compiler/wasm.md §23.31).

### Field writes

`nested.body.x = 1.0` on a local is `Store [$1 .body .x] 1.0:f64`: no
parent is rebuilt. Through `&mut self`, `self.x += dx` is
`Read [*$0 .x]`, `Read [$1]`, `Prim Add`, `Store [*$0 .x] %2`. A
top-level binding: `Store [@app.main.total .count] v`.

### Element reads and writes

`List` and `Map` are std structs, so an element access is a call of
their `Index`, `IndexMut` or `IndexSet` implementation
([Indexing](../../spec/lang/05-expressions.md#indexing)).
`bodies[i].x = bodies[i].x + dt * bodies[i].vx` through
`bodies: &mut List[Body]` calls `index` for each read, whose `&Body`
result `%r` roots `Read [*%r .x]`, and `index_mut` for the write, whose
`&mut Body` result `%w` roots `Store [*%w .x] %8`. Inlined, each call
bounds-checks `i` and returns the address of its buffer's slot, so each
read loads one field and the store writes one. A whole-element store
`xs[i] = v` is a call of `index_set`, and so is `m[k] = v`, since a new
key adds an entry. `p[k] op= e` evaluates `e` before `index_mut` lends
the place (`expr.assign.compound.once`).

### `&` and `&mut`

`r := &mut x; *r = 5` on a `let mut x` is:

```text
%0 = Store [$0] 1:i32 : ()
%1 = Ref mut [$0] : &mut i32
%2 = Store [$3] %1 : ()
%3 = Read [$3] : &mut i32
%4 = Store [*%3] 5:i32 : ()
```

`&e` on a value that is no place makes a new object: the checker binds
the value to a hidden local and takes `Ref [$k]` of it. An element
reference `&xs[i]` is the result of a call of `index`, and `&mut xs[i]`
of `index_mut`, each with the index evaluated once. `*r` as a whole value
is `Read [*$0]`; `*r = v` is `Store [*$0] v`.

Identity (`is`, `identity_of`) needs nothing in the IR: the backend
compares addresses (docs/compiler/wasm.md §23.20).

### Calls and pass modes

The pass mode of an argument is its parameter's type, which the passes
read from the callee's signature. The checker emits the argument values
in order.

| Parameter | The checker passes | After the passes |
| --- | --- | --- |
| `p: T` (an owned copy) | `Read [place]` or any value | a `copy` read, or `move` at the place's last use; a temporary moves in |
| `mut p: T` (the callee's changeable copy) | the same | the same; the callee owns and may write its local |
| `p: &T` | `Ref [place]`, or a reference value | the reference is lent: neither side counts it |
| `p: &mut T` | `Ref mut [place]` | lent; the place must be writable (the checker's rule) |
| `&self`, `&mut self` method on a place | `Ref [place]` (auto-address) | lent |
| `&self` method on a temporary | a hidden local and `Ref [$k]` (a new object) | lent; the hidden local is dropped after the call |

A bound method reference `counter::bump` is a `Closure` over a hidden
local holding the receiver.

### Closures and captures

A closure is a sub-body in the same columns; its captures and their
modes (`Copy`, `Move`, `Shared`) are the capture columns, and reads
inside the sub-body name the outer local. A `Shared` capture lives in a
cell, as an addressed local does. The passes run per sub-body, with the
captures as locals that hold a value on entry.

### Match and patterns

The decision tree reads payloads as places: `.Circle(r) => r * r` on
`s: Shape` is `%8 = Read [$0 as .Circle .r]` and `Store [$1] %8`.
`Unwrap` of an optional is `Read [$0 as .Some .0]`. A match on an owned
temporary (`match parse(text):`) roots its payload reads at the
temporary, `[%3 as .Ok .0]`, which is what lets the move pass move one
payload out and drop only the rest.

### `for` and `while`

`while` is a `Loop` whose body is `If c then body else Break`. The
checker expands a counted `for` into ordinary control flow
(docs/compiler/back-half.md §12.5): a range keeps a cursor, end and
inclusive flag; a list or map loop reads indexed elements or live
entries, holding its source value (`flow.for.consume`); anything else
calls `into_iter` and `next` and matches the optional item.

### `defer` and `using`

A cleanup `Scope` lists its suites, and a `Defer` registers one.
`using x = e` is a `Scope` whose suite calls `dispose` (or `dispose!`)
on the binding; the checker takes a reference to the
binding, so it gets `Ref` and `Read` like every other site. The first
ownership pass lowers each cleanup scope to blocks
(`selfhost/src/own/scopes.hd`): the scope's end runs a copy of each suite
registered so far, last in, first out, and each way out breaks to a
chain that runs them before the jump. The later passes see those copies
as ordinary code.

### Suspension

A bang call is `Await`, `s!()` is `AwaitValue`, and `join!` is cold
`Call`s then `AwaitAll`; `race!` is a bang call of std's
`std.task.race!`. The passes treat a suspension point as a barrier: no
`borrow` value is live across one, since another task may change the
place while this one waits, and each point has a cancel block.

### Providers

`With`, `ProviderGet`, `ContextNew`. A provider of a key
whose trait has a `&self` method is a trait value reference;
`$.use(Mailer)` is `ProviderGet` then `Coerce ProviderAsRef`. A method
call through it reads the trait value through the reference,
`Read [*$1]`. A `With` block lends its providers.

### String interpolation

`"hi $name #$n"` is ordinary calls of `StringBuilder`'s private
helpers (`lib/std/text.hd`): each piece's width is measured first, then
one `value_new` allocates the result and `room_text`, `room_signed`,
`room_unsigned` or `room_char` writes each piece at its offset from
`value_at`, in source order (`expr.interp.builder.sized`, `expr.interp.write.measured`;
`Ck::string_expr`). When the first piece is a string value, as in
`"$text, $n"`, `value_after` allocates instead: the result starts with that
string's bytes, in its own buffer when there is room behind them, and
`room_first` stands where the piece's write would. A constant interpolation is a string constant. There
is no `Interp` instruction.

`b.push("x $y")` is checked as a string build and an ordinary push. In
the optimized pipeline, `selfhost/src/opt/cleanup.hd` moves a closed byte producer
into the builder's own room where it can
(`selfhost/src/own/full_copy`), as LLVM's `MemCpyOpt` call-slot
optimization does
([`expr.interp.builder.push`](../../spec/lang/05-expressions.md#r-expr.interp.builder.push)).

## The ownership passes

`pkg.own.run` runs the passes over one body in the order
[the summary](#summary) gives. Each pass reads the body and rewrites
read modes or adds and removes ownership statements; none changes what
the program computes. The core is insertion, borrow, move and
known-null, described below; before insertion, late operand reads
reorder a few pure reads ([Late operand reads](#late-operand-reads)).

### Where and when the passes run

The passes run once per instance, on its substituted, folded and
inlined body (`selfhost/src/program/coordinator.hd`), on every body the program
reaches: a decoded body, and one collection generates (a supplied or a
`dbg` body, a function reference's call body). A std body's owned form
in a dev build is the same in every program, so the driver stores it
and later builds decode it instead of running the passes again. A package body's owned form is stored
too, keyed by the body, the program's declarations and the build's
settings, with the bodies the folds and the inliner read, each by TIR
hash; a later dev build takes it while each still hashes the same. A generic instance's owned form is
stored the same way, keyed by its instance key and its generic body's
TIR hash (a compiler-supplied member's by its family's hash), with the
bodies its instance's folded and inlined form read
(`selfhost/src/program/stored.hd` has the keys). A release build stores each
component of the walk instead, keyed by its members' identities, keys
and inlined hashes, with the callee-summary queries its passes made and
their answers, as rustc's dep graph records a query's reads; a later
release build takes it while every answer is the same and replays what
the passes wrote (`selfhost/src/program/red_green.hd`). After a body edit, the passes
run on the edited bodies, the bodies that read them or their summaries,
and the instances of either.

Dev and release run the passes from one coordinator
(`selfhost/src/program/coordinator.hd`): the first time collection asks for a body, the walk owns it and what it
calls. One stage job (`pkg.program.walk`) runs the walk: it asks for the
bodies of each round, which the driver makes on the build's threads, and
says which to own at once. Release records each body's summary for its
callers, so the walk makes every body it reaches first, works out what each
writes, and owns callees' strongly connected components first, one level of
components at a time. Dev records none, so its bodies are owned in one
round, and it takes each body it meets from the store when it is current,
without inlining it, owning it or walking its callees.

- **Why after decoding, not in `ModuleFinish`.** At decode the program's
  layout facts are at hand (whether a type has counted leaves), and the passes run only on the bodies a program reaches, a small share
  of the checked ones. In `ModuleFinish` they would run
  on every body of every checked module.
- **Fixtures.** The `tir` view of a stage case shows checker output, and
  the `own` view shows a body after the passes, so every
  pass's decisions are reviewable as baseline diffs.

### What the passes read

The passes read the body and a trait that the stage implements from
the program's tables (`OwnCx` in `selfhost/src/own/cx.hd`). Its core, abridged:

```rust
pub trait OwnCx {
    /// Whether a value of `ty` holds a counted leaf.
    fn counted(&self, ty: Ty) -> bool;
    /// How argument `k` of `n` of a call of `callee` is passed: owned or
    /// lent.
    fn pass(&self, callee: &Callee, k: usize, n: usize) -> Pass;
    /// Whether a call of `callee` may reach memory outside its
    /// arguments: false only for the few std functions known pure.
    fn may_write(&self, callee: &Callee) -> bool;
    // ...
}
```

Most are signature and layout facts; in release they include callee
summaries ([the summary](#summary)).

### Data layout of the passes

The passes follow the body's own layout: flat columns indexed by `u32`
instruction and local numbers, no pointers between nodes.

- **Dense tables, reused.** Per-instruction and per-local facts are
  lists indexed by instruction or local. A pass allocates nothing per
  instruction; only places, which are paths, are hashed.
- **Bit sets for dataflow.** Liveness, "moved" and "borrowed" are bit
  sets over locals and values, kept at block boundaries and branch
  targets only, in one flat `points x words` array. Inside a block the
  pass carries one working set forward or backward.
- **One linear walk per pass.** Each pass walks the columns once (twice
  for a fixed point across loops, bounded by the loop depth). No pass
  restarts from the top after an edit.
- **Edits in side tables.** A pass records its results in side columns
  (read modes in the data word, `exit_drops`, a `gone` bit set, an
  insertion list of `(before Inst, statement)`), and the body is
  rebuilt at a batch's end with its statements spliced in
  (`selfhost/src/tir/splice.hd`). Instructions are never inserted one at a time.

### The checker marks every read

The checker marks each `Read` from its type and its use sites
(`mark_reads` in `selfhost/src/check/moves.hd`), in this order:

1. A read through a pointer is `move`.
2. A read of a `Copy` type is `copy`.
3. A read whose value moves where it is used, or a called crossing
   value, is `move`.
4. Every other read is `borrow`.

Generated bodies name each mark through `TirBuilder` (`get`, `field`,
`payload` and `read_global` take a `ReadMode`). Mode `use` is only the
state before `mark_reads` runs; the passes refuse it
(invariant 3). The checker also emits the two source forms that are not
reads: `&p` and `&mut p` (a `Ref`), and `*r = v` and other writes (a
`Store`).

The checker's mark is where the passes start, not their answer. They
rewrite read modes in this order (`pkg.own.run`):

1. `own/copy_modes.hd`: a `borrow` of a value the instance
   copies becomes `copy`.
2. `own/lent_moves.hd`: a `borrow` of a local's or an owned value's
   place that no path touches again becomes `move`.
3. `own/insert.hd`: a `move` of a non-`Copy` value whose only uses are
   lent arguments (`Pass::Lent`) becomes `copy`, as does a `move` of a
   `Copy` value. Whether a by-value parameter is lent or owned is the
   passes' choice, as with Swift's guaranteed and owned conventions;
   keeping the `move` would leave a callee that does not own its
   parameter moving out of it (invariant 23).
4. `own/place_moves.hd`: a `copy` of a place behind a `&mut T` parameter
   that every path overwrites whole becomes `move`.
5. `own/derive.hd`: a read borrows when its value only lends and
   nothing changes its source while it lives.
6. `own/moves.hd`: a `copy` whose place no path reads again becomes
   `move`.

Before the passes, `selfhost/src/opt/clone_copy.hd` turns the builtin `clone` of a
`Copy` type into a read of its place. `own/nested_takes.hd` then gives a value
that no instance copies, and that a block inside its own takes, a local to own
it. The folding of a known `match` leaves such a value. A local moves at its
last read on each path, and a value ends in its own block.

The checker reports a read after a move of a non-`Copy` place as a
source error (`ref.move.holds`), so the passes never see a second read
of a moved place.

### Late operand reads

A call's or a construction's operand that reads a local's place, or
takes a reference to it, moves to just before its consumer when a later
operand reads an overlapping place of the same local and nothing in
between can change the local. In `m.at(m.infos[i].position)` the
receiver read is then the local's last access, so move takes it, or a
reference takes the local's own count (`Ref take`), as in
`p := m.infos[i].position; m.at(p)`. Read first, it would copy `m`.

Nothing between may store to the local, move an overlapping place out
of it, take a `&mut` to it, capture it other than by copy, change a
collection, or suspend; when a reference or a shared capture elsewhere
may reach the local, no call or store may stand between either. The
place is the local or a field path of it: an element's index check may
panic, and a dereference reads memory a call may change. A move leaves
its place empty, so in `f(a.name, a)`, where `a` is not copied, the
name is copied first. A read has no effect, so the program computes
the same values. The pass rebuilds a body only when it moves a read.

### Insertion

Insertion is the naive, correct ownership of docs/compiler/wasm.md
§23.16 plus last-use release, made explicit.

1. **Modes.** The checker's marks stay, except the one exception above.
   For a type with no counted leaf, every mode is free.
2. **Temporaries.** An owned value used by more than one consumer gets
   a `copy` for each extra consumer (`Read copy [%v]`), so each owned
   value has one consumer. An owned value with no consumer gets a
   `Drop [%v]` after the statement of its own block that holds its
   last use.
3. **Locals.** An owned local gets a `Drop [$l]` after the statement of
   the innermost block holding all its accesses that holds the last one.
   A frame local's accesses include each use of a value that may point
   into it (`docs/compiler/wasm.md` §23.38), and so do a cell local's
   (one a closure captures), since a reference into what the cell holds,
   as a `List` element's, takes no count of the cell
   (`pkg.own.frame` rule 4). Parameters and captures live
   in the sub-body's root block. A `Break` or `Continue` that leaves that block
   before the drop gets a `Drop` before it; the function's exit drops
   the rest through `exit_drops`.
4. **Cleanup suites.** `pkg.own.scopes` has already copied each suite to
   every way out of its scope, so a suite's reads are ordinary uses
   there.
5. **Collections.** A collection is a std struct, so a change of one is
   a call and its elements are reached through call results. No
   statement counts or checks a collection's buffer; `.clone()` is the
   one copy, and it is std code.

Why it is sound: every owned value and local is dropped exactly once on
every path. On the normal path, by the drop after the last use; on a
jump out of the block, by the drop before the jump; at the exit, by the
exit set, where a place already moved or dropped is zero and drops as
nothing. That is the invariant the emitter relies on
(docs/compiler/wasm.md §23.16 "One exit", §23.20 "Releases at last
use"), visible.

### Borrow

Borrow turns `copy` reads (a `Copy` type's, or the exception's) into `borrow` reads where the value can live
on the place's count. The checker's own `borrow` marks stay. A read borrows when all of these hold over its
**span**, the statements from the read to its value's last use:

1. **Every use lends.** No consumer needs a count of its own (an owned
   argument, a store, a return). A borrowed value has no count to give.
   A coercion that keeps the value's values passes the read on: the
   coercion's uses must lend, and the span runs to its last use.
2. **Nothing writes an overlapping place.** No `Store`, `Drop`, `move`
   read or mutable `Ref` of a place that overlaps the read's
   place stands in the span.
3. **Nothing reaches the place behind the body's back.** For a local
   root: the local is never addressed (`Ref`), never captured, and lives
   in no cell, so only this body's own instructions change it. For a
   dereference of a `&T` or `&mut T` parameter: the caller keeps the
   referent alive for the call, and no call in the span may write
   (`OwnCx::may_write`). Any other dereference root borrows only over a
   span with no call at all.
4. **No suspension point** stands in the span.

Why it is sound: the place holds its own count across the whole span,
since rules 2 to 4 rule out every instruction that could drop or replace
its value, and rule 1 ensures nothing keeps the value past the span.

### Move

Move turns a `copy` read (a `Copy` type's, or the exception's) at its place's last use into a `move` and
deletes the place's `Drop`. The checker's own `move` marks stay:

1. **Locals.** A `copy` read of `[$l]` is `$l`'s last access, its
   `Drop` follows that statement, and its value is consumed. The read
   becomes `move`, the drop goes, and `$l` is empty afterwards.
2. **Temporaries.** A value whose one consumer consumes it already moves
   (insertion gave it no drop); a `copy` of a temporary at that
   temporary's last use becomes the temporary itself.
3. **Partial moves.** A `copy` read of a projection of an owned
   temporary or local, such as `[%3 as .Ok .0]` in the arm that matched,
   at the base's last use, becomes `move`, and the base's `Drop` stays
   whole and releases what the move left, the moved part being zero. A part
   whose type no instance copies is live per field: its read moves at
   that part's last use, while other parts of the local are still read
   (`ref.move.field`). Elaboration opens the whole `Drop` of a temporary
   where that is the better code: when the moves and part drops before it
   in its block left one counted part, it becomes `Drop` of that part with
   the reason `R_LAST_PART`, which says that it ends the value
   (`own::parts::last_parts`; rustc's open drop). A reference into the local keeps each field it may
   reach live until its last use. A field move from a cell empties that
   field; the cell's whole drop remains to release the others.
4. **References at last access.** A `Ref` of a celled local `$l` at its
   last access takes `$l`'s count of the cell, and `$l`'s drop goes.
   A frame local's never does. A frame local's last
   whole read moves its slot's value out when the local's drop follows
   it, or when no use of what may point into the slot follows it on any
   path, drops aside: a second walk counts those uses as reads.
5. **Forwarding.** A `copy` read of a whole binding local reads the
   place its binding borrowed, such as `[$s as .Some .0]` of the owned
   `$s` a match took apart. The walk sees it as a read of that place, so
   rule 3 moves the payload out at the place's last use, and the owned
   value hands its count on. With no move, the read reads its binding
   again. The binding is stored once, whole, and its chain of `borrow`
   reads to the local steps through fields and payloads only.

Why it is sound: the place is read nowhere after the move, so nothing
can see it empty; a jump past the move still drops the place, which
holds its value there, because the drop before a jump and the exit set
stay.

### Known-null

A forward pass over the structured control flow tracks, per local and
per temporary, whether it is certainly empty, certainly full, or
unknown. A place is empty before its first store, after a `move` and
after a `Drop`; full after a `Store`. It joins at the ends of `If` and
`Match` arms and at a loop head.

1. A `Drop` of a certainly empty place goes.
2. A `Store` into a certainly empty place becomes an initialization:
   no old value to drop.
3. A local empty on every path to the exit leaves `exit_drops`.
4. A `move` whose source is certainly never read or dropped again needs
   no zeroing.

`own/known.hd` builds rules 1 and 3. Rule 2 is `own/overwrites.hd`: a
store known to find its place empty gets no `Release`. Rule 4 applies
only to a place behind a `&mut` parameter (`own/place_moves.hd`,
[Moves Out Of A Place](ownership.md#moves-out-of-a-place)), whose
overwriting stores join rule 2's.

A celled local needs no rule: its `Box`, right before the statement that
declares it in the block holding every use (`own::storage::boxes`), makes
the cell on every path that reaches a use, so every use reads the cell
with no null test.

Why it is sound: each rule removes work only on a place whose state is
certain on every path; an unknown state keeps the drop, the zeroing or
the test.

### Why this order

Insertion makes every count explicit. Borrow runs next, because each
copy it removes is one that move need not look at. Known-null needs the
final moves and drops, so it runs after them. Up to the final splice every pass after
insertion only weakens or deletes, so stopping after any prefix of that
part still gives a correct program; the steps after the splice add
statements ([the summary](#summary)).

### List and Map buffers

A list or a map is a std struct that owns a `std.rt.memory.Buffer`
([ownership.md](ownership.md#raw-buffers)). It is not `Copy`: a read of
one moves or borrows it, and `.clone()` copies it through std code. No
statement counts its buffer or checks it for sharing. An element
reference is an address that counts nothing; the checker keeps the
collection from changing while one lives (`ref.excl.live`), and the
passes keep its holder alive until the reference's last use.

## Lowered TIR: what a backend reads

The owner asks for TIR to carry the program to the end, as Swift's SIL
does. A backend lowers TIR knowing no hd rule; the test for each
statement is that an LLVM backend could lower it as written.

- **Phases** (`Body.phase`). A checked body is the form the
  ownership passes take: the checker's output, which may name type
  parameters, and an instance body (`pkg.mono.instance.instantiate`) keeps it.
  `ELABORATED` is a body after its last lowering (`pkg.own.elaborate`):
  what a backend emits. `LOWERED` is a body built already lowered, a
  per-type count shim (`pkg.layout.shims`), on which no ownership pass
  runs.
- **The contract** (invariant 25, `owned::lowered`, one walk,
  O(instructions)). No cleanup scope or `Defer` is left: `pkg.own.scopes`
  turns them into blocks and chains. Every suspension point names its
  cancel block, which holds what cancelling there releases. Every drop
  flag is a `bool` local or cell slot that TIR reads (`own::drop_flags`);
  the backend reads none. Every move of a place is followed, past its
  counts, by its `Empty`, so the backend moves nothing.
- **The link's own copy** ([linked.hd](../../selfhost/src/emit/linked.hd)).
  A stored body is the same in every program, so it holds nothing that only
  a link knows, as which callee takes an argument by value. The link reads
  a copy of each body once, and runs its passes there with every function
  it makes from the body at hand. They keep instruction numbers and write
  their facts as TIR, as LLVM's link-time passes rewrite the merged module
  and not its files.
- **Arguments of function values** ([inputs.hd](../../selfhost/src/memory/inputs.hd),
  on the link's copy, before the conventions). A stored body cannot say
  which arguments a function value only borrows, as an instance's types
  decide it, so it has the call take each that does not copy and end what
  was lent. The link writes those ends out as the `Drop`s they are, and
  the call takes the rest. rustc's `ElaborateDrops` makes a conditional
  drop static in the same way, once it knows what a call moved.
- **Conventions** ([borrows.hd](../../selfhost/src/memory/borrows.hd), on
  the link's copy). A stored body states a count on entry for each
  parameter and each capture that it owns (`Retain root Entry local $l`),
  and may ask whether its function has one to release (`ParamOwned`): how a
  function is called is the link's to say. Where a parameter arrives with
  its count, or the body only borrows it, the statement goes; a borrowed
  one loses its drops too, and its reads are `borrow`s. A frame that no
  point waits in ends what its body borrows (`Release root FrameDrop local
  $l`). No `ParamOwned` is left, and a backend runs the entry statements
  it finds. Swift's `OwnershipModelEliminator` lowers a function's
  ownership to its final convention in the same way.
- **Environments** ([environments.hd](../../selfhost/src/memory/environments.hd),
  on the link's copy, after the conventions, which settle what each closure
  moves). A closure is an `EnvNew`: its fields, how each is filled and where
  the environment lies. Its code reads each field once, at its entry
  (`Capture`), and a call takes a closure of its own type as the image that an
  `EnvOf` makes. No `Closure` is left. OCaml's `Closure` and GHC's STG convert
  closures before they make code, for every backend at once, in the same way.
- **Layout** is `pkg.emit.layout`, shared by the passes and every backend:
  scalar leaves with offsets, rustc's field order and enum tag or niche
  choice ([layout.hd](../../selfhost/src/emit/layout.hd)).
- **Takes** (invariant 25, `owned::counted`): `Body::takes` lists each
  value whose one use takes its count, with that use: an instruction, or
  the block whose tail it is. A backend moves the count there, unless the
  instance's layout counts nothing in it, and adds none at any other use.
- **Tail calls** (`pkg.own.tail`, release only): `Body::tail_calls`
  lists the calls whose value the sub-body returns with nothing run
  after it and no argument into the frame; a backend lowers each as a
  jump where its own frame allows (`docs/compiler/wasm.md` §23.42).
- **What stays in the backend** (owner): the frame prefix,
  entry points and materialization, and the `ReadMode` facts it lowers.
  Exits share cleanup through exit chains.

## The inliner

Much of std's collection and iterator code is hd: an element access of
a `List` is a call of `index`, and a loop step through an iterator a
call of `next`. Without inlining, each is a call in the loop. The
inliner removes that cost.

**What it does.** Per instance, before the ownership passes, it replaces
a `Call` whose callee qualifies (the rules below) by a copy of that
body: its
locals renumbered into the caller's, its labels and sub-bodies offset,
its parameters bound with `Store`s of the arguments, each `Return` a
`Break` to a `Block` around the copy, its type parameters substituted
by the call's type arguments, which may themselves be the caller's
parameters, so a generic caller stays generic. A trait-method call
inlines only when its choice is an impl (`ChoiceKind::Impl`); a bound
or a trait value is resolved per instance and stays a call. A callee
that suspends, calls itself or is an intrinsic stays a call
(`OptEnv::inline_callee`). The inliner names each callee by one
`Key`, as rustc's `Instance`: an item at its type arguments, or a lifted
generic local function's instance. The ownership passes then run on the
combined body, so a `ListIter.next` inlined into a loop borrows its list
like a hand-written index loop.

Small requirement-row bodies use the same structural copy.
`With` remains a lexical scope and its provider operands are relocated;
`ProviderGet` carries its relocated key record into that scope. Known item
references become direct calls using the caller's providers. Known literals
can copy their provider lookups too.

This exposes the existing direct-provider ABI without a context allocation
or lookup.

A call of a generic local function is an ordinary call site too.
Its value is the `Closure` that instantiates the lifted function (Swift's
`function_ref`, the call its `apply`), directly or through a local stored
once with it, as an item reference's is. The inliner keys the copy by the
lifted instance, the item at the function's arguments
(`pkg.mono.program.lifted_args`), copies the function from that instance's
template with its captures as its first locals, and binds them to the
locals the instantiation captured, as a literal's copy does. The rules
below decide it as an undecorated function's call; an instantiation that
only copied calls used goes. A value that reaches the call through a
local captures nothing, since the local may outlive what it captures.

It adds no row-specialized function entry and changes no callable
ABI. Context construction, suspension and cleanup suites keep their call
boundaries. Escaping reusable contexts, closures and cold frames still own
their providers through existing machinery.

Row-bearing functions remain ineligible for the quiet-constant shortcut: their hidden providers are
inputs even when they have no ordinary arguments.

Automatic copies share
the literal consumer metadata budget, checked before decoding and again
after nested copies; wide provider records cannot multiply by call sites.
A folded constant keeps only its formal parameters and result metadata;
dead tables from its source cannot accumulate through enclosing copies and
prevent subsequent folding. The existing size and four-round budgets also
apply. Explicit hints keep
their specified copy limits. This follows the
same structural integration used by [rustc's MIR inliner](https://doc.rust-lang.org/nightly/nightly-rustc/rustc_mir_transform/inline/index.html).

One selection rule covers std, `std.rt` included (no
runtime exception, and no inline hints in `lib/std/rt/`), and user callees:
a non-recursive callee whose copy fits its site's threshold, as LLVM's
`InlineCost` decides. The price is the Wasm the backend emits for the
copy's rows (`selfhost/src/program/cost.hd`, LLVM's `getInstructionCost`), with
LLVM's call penalty on each call the copy keeps; a cold arm costs its
call alone. The thresholds are LLVM's 225, 325 for a hinted or derived
callee, 525 at a locally hot site (two loops deep, by the static
estimate of 32 trips a loop), 45 at a cold site and 75 inside a
`@cold` function, each scaled to Wasm by the measured 2 Wasm
instructions per LLVM IR instruction (`wasm_threshold` in
`selfhost/src/inline/policy.hd`). Each site prices its own copy after substituting
what the call gives: constant arguments, a known variant, and the
constant fields of a local it lends whole
(`FieldStores::lent_fields`), as LLVM's `CallAnalyzer` simplifies the
callee with the call's constants (argument promotion with IPSCCP); an
access through a lent slot costs what it costs on the slot
(`SROAArgValues`).
The estimate does not newly admit reference-carrying results: those keep
the existing raw-budget call boundary and its loan-end contract.
Reference getters and proved argument promotion also qualify. In release,
a small reader may keep shared references to unpromotable referents or
Drop owners when it only reads through them and has no reachable write
effect. It may also take a shared reference to a part of the referent
that it only lends to calls whose results are primitives or `void`, so
the result holds no reference (`match self: .Some(left) =>
left.eq(right)` in `T?`'s `eq`). The copy then lends the caller's place
itself, as LLVM's inline cost credits a pointer argument whose uses are
loads and calls that keep nothing (`SROAArgValues`). It may read on through their elements (`self.cells[self.at]`)
where its result holds no count (and is no open type, which may), or
in a `native` build, at a call whose argument lends a place no counted
pointer leads to: a local reference, or a local's own place. Through a counted pointer the
copy's element read would make the caller count that pointer as well
as the result (awfy-cd's `Vector.at` in a closure: +216,912 count
operations), so that call stays. There a call in a loop may copy such a
reader of local references up to its site's threshold, as LLVM's
inline cost model credits a call whose pointer argument is a caller's
own alloca. This is the `native` pipeline's `local_readers` flag, a
cost policy as LLVM's inliner asks TargetTransformInfo: V8 inlines
small Wasm calls itself and ran the larger loops 2 to 5% slower, so a V8
build keeps the call.

On `native`, `local_readers` also covers a function whose inputs
are all shared local references, with at least two inputs. It must
have no loop in the declaration and no reference in its declared
result. Calls in suspending functions keep their boundary because a
binding in the suspension frame can heap-box a stack argument.
A single input keeps the existing promotion path. A copied
loop can lose hoisting opportunities, and a returned borrow can
extend a caller's loan. Handwritten and derived functions qualify
on the same terms. The declaration must fit the metadata limit.
After specializing structure traversals and simplifying nested calls,
the copy must fit the candidate ceiling. Each site uses the hinted
threshold and credits the removed call instruction and penalty,
as in LLVM's `getCallsiteCost`. The address computations still cost
their full price. Generated factories remain visible to the facts
folds. The caller can then drop unread handle records
(`drop_unread_records` in `selfhost/src/opt/structures/specialize.hd`).

A weakened `&mut` parameter (`&self` called
through it) is that parameter's reference, and the ownership pass sees
through the weakening when it decides the parameter's exclusive mode.
A callee that takes `&mut` keeps its call boundary, with
one exception: at a call in a loop, in release, a callee up to the `@inline`
threshold of its site that returns nothing and whose copy only moves
scalars through plain memory, elements included, calling nothing but what
never returns and the compiler's own code. A list's own changes (`push`)
are not plain memory.
Such a copy can reach no alias, so its binding's loan ending at the last use
and not at the return changes nothing. The fallback
requires each reference parameter to be read through; an unused receiver
keeps its argument loan. Other
promotable referents keep their existing call-site checks. The outer
reference must be known; its generic referent need not have a concrete
layout. The copy substitutes the already evaluated reference argument
into its read-through places, without an intermediate reference local or
an owner copy. Those read-through uses
also keep the existing non-escaping proof of the original call. Normal
ownership lowering preserves the reference's lifetime.

The limit applies to a callee with its own calls copied, and a callee
over it with them is copied as written. In a release build the caller
then judges each call that copy brought and that stands in a loop as its
own, for up to four rounds, so `xs[i]` on a `List` in a loop copies
`index`, then its `len` and `Buffer.at`. Left as calls, they cost a loop over elements most of its speed. Outside
a loop the rounds are not run: copies there change what V8 inlines
itself.

A copy binds a reference parameter whose argument is a fresh local `Ref`
at the parameter's local reference type, as `let r: &mut T = &mut x` does.
The binding holds the loans of the `Ref`'s place, and a read through it runs
no loan check when that place crosses no object, as in a `&mut` of a frame
slot. A counted carrier would check the slot's zero count word on each read
and hold no loan on what the place does cross.

The build profile also selects which ordinary bodies are candidates:
a dev build copies only functions marked `@inline(.Auto)` or
`@inline(.Always)` and derived walks, in std and user code alike, so
other code stays as written for stepping, stack traces and `dbg`; a
release build copies every function the rules admit. A function marked
`@inline(.Never)` or `@cold` is copied nowhere
([`annot.inline.never`](../../spec/lang/14-annotations.md#r-annot.inline.never)),
and each direct call of a `@cold` function goes through the function
table, so V8 does not copy it either
([`annot.inline.cold`](../../spec/lang/14-annotations.md#r-annot.inline.cold)).

A release build inlines bottom-up: before a call's callee
is measured, its own calls are copied into it as far as their callees
allow, at the call's types, and the limit applies to the result. A
function that only wraps a call of a leaf is then a leaf too and is
copied in turn; a generic function and an impl method count at the
instance the call names, so `apply[Double]`, whose body is
`s.step(x)`, becomes `Double.step`'s arithmetic, and a loop over
`apply(double, x)` calls nothing (bench/programs/trait-dispatch).
A function on the way down is never copied into itself or into a callee
it reaches, and a function that calls itself, or that the walk finds on
a cycle of calls, is copied nowhere, so recursion stays a call. A callee that outgrows the
limit this way is copied as written, when that fits. Each instance is made
once per run. A copy inside a copy keeps its frame: its `Body::inlined`
row is called at an anchor in the outer copy's row, so a panic reports
each inlined frame.

An explicit hint is measured on the declaration as written. Once that declaration qualifies, explicit hints inside its copy
are honored even when their copies grow the outer copy past `@inline`'s
automatic limit. `@inline(.Always)` remains unlimited.

A copy's parameter bound from a binding local borrows it the way any
binding local does, and does not stop that local from borrowing in turn:
in `for part in parts: n += part.len()`, the copied
`len`'s `self` borrows `part` and `part` borrows the element, with no
count per element. It is the borrow pass's local rule for a binding local
read into another; the copy is not treated differently.

The copy's `Store`s and its root's `Break`s join the caller's values to
the callee's, so both sides must agree on types where a call lets them
differ. A call of a function returning `impl Trait`
has the opaque result type, while the copy, substituted by the call's
type arguments, has the hidden one; so once a copy goes in, the caller
opens its own opaque results too (`pkg.tir.opaque.reveal`), as an instance
would. A `mut self` parameter of a type with no changeable copy of its
own (a primitive, an enum, a collection) is a writable `T` in the callee, where
the call passes a `T`; the copy's local takes the argument's type. A
copy whose parameters or result still differ from the call's, or whose
types do not open, stays a call.

**What it costs.**

- **Caching.** The inlined body is part of the caller's code, so a
  caller's owned body depends on its callees' TIR hashes: a dev build's
  stored owned body records the bodies the folds and the inliner read,
  each by TIR hash ([where and when the passes run](#where-and-when-the-passes-run)).
- **Rule.** Inlining reads another body. It is cross-function work,
  which the owner allows.
