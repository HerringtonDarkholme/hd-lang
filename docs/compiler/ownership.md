# Ownership: Counts, Loans And Storage

Part of the [compiler design](ARCHITECTURE.md): ownership per instance,
pointer loans (model A), raw buffers and the refcount runtime.

The layouts, the runtime (allocator, release, cycle collector) and the
emission of counts and loans are
[docs/compiler/wasm.md §23](wasm.md#23-linear-memory-layout).
The ownership passes over TIR are [tir-v2.md](tir-v2.md#the-ownership-passes)
and `selfhost/src/own`. The language rules are spec chapter 13.

## Decisions On Record

- **Counting is the only backend.** Objects live in linear memory, freed
  by reference counting with a cycle collector for cycle-capable types.
  There is no Wasm GC backend.
- **Every count is decided per instance** (owner). Per-instance work
  costs little more than per-body work. The owner allows whole-program
  and cross-function analysis.
- **Aliasing through `*T` is model A, loans** (owner): the friction
  cases are loops over `&xs`, which the checker proves statically, so
  they take no loan. Keep-alive, a unique `*mut T` and call-scoped
  references only were turned down by the owner.
- **Raw buffers** (owner): `Buffer` is `!Copy`, owns its
  memory and frees it when dropped, as Rust's `RawVec`; a list drops its
  elements through `std.rt.Drop`, which only std implements; no value of
  a non-copyable type is ever copied, and a verifier checks it in every
  build. `List` and `Map` are std structs over a `Buffer`: not `Copy`, one
  owner, no count and no copy-on-write.
- **Not planned** (owner):
  - **Drop specialization:** a typed drop inline at the drop site. The
    engine's inliner already inlines the generic release, so it only adds
    bytes.
  - **Reuse (FBIP):** reusing a dead cell needs owned parameters, and a
    caller that keeps the value then pays a retain.
  - **Forward borrow inference:** explicit `&` already avoids the copies.
    This means inferring `&` parameters. A local copy that only lends
    borrows its source, which is the read rule below.
  - **Runtime counting schemes** (deferred, coalesced, biased): counts
    stay exact and non-atomic.

## Ownership Per Instance

Decide every count once per monomorphized instance, in the ownership
passes (`pkg.own.run`). Within them, never-addressed locals become
values and a storage pass picks where each remaining place lives. The
passes write every retain, release and loan as a TIR statement with a
reason, and a checked build verifies each reason. The emitter lowers
those statements as written. An elaborated body also names each value
whose count its one use takes (`Body::takes`), as an OSSA use in Swift's SIL
is a consuming one or not: any other use lends the value, or a `Retain`
states its count. The emitter still reads each read's `ReadMode` and decides
whether an exit's `Drop` of a local releases anything (`open_exit` in
`selfhost/src/emit/own.hd`).

The reasons are `crates/hd_driver/src/tir/own/reason.rs`, and the checked build's
verifier is `selfhost/src/tir/owned/verify.hd`. Pointer loans are `LoanBegin` and `LoanClose`
statements the checker places from its lifetime regions: a loan begins right after its
site (a `Ref`, a `*T` a call lends as `&T` or `&mut T`, or a call whose
result points into an object the callee reached through a pointer) and
closes where the last value or local whose region holds it dies, on every
path (`selfhost/src/tir/loans.hd`, a backward liveness walk over holders).
A return transfers the guards the result holds. The caller consumes
them at the call's result begin and releases them at last use, or passes
them on at its own return. Inlining and mono preserve these statements.
The guard carries the crossed headers, including intermediate pointers
whose replacement would invalidate the reference.
A whole-program link pass (`selfhost/src/own/pointer`) keeps the loans an
access in their statement range may meet. One exception (owner): a `Suspend` value holds no run-time loan, so a suspending
call's argument loans end with the call that makes the task
(`Gen::run_loans`, `task`). An awaited call's argument loans last the
whole call, against every task (`ref.excl.alias.await`, owner): tasks share mutable state through a `*mut T`.
Access checks are decided in the same link pass, per instance and access
instruction: the objects the place crosses (its root object, a shared
variable's cell or a top-level binding that is an object; a `*T`-only
local reference's referent; each dereference of the read its root value
is; each dereference of a thin counted pointer), with the root's binding.
[What A Backend Reads](#what-a-backend-reads) has the table.
There is no `Access` statement: the crossings can only be decided on the
final places, after inlining, which joins argument places onto a callee's
and makes an inlined `&T` parameter bound to a `*T` argument cross that
object, so a statement placed before it would carry stale steps, and one
placed after it would repeat the table (about 100 more lines, no decision
of its own). A check compares with the function's own loans through the
same pointer; where a closure captures the pointer and its creator takes
a loan through it, that count is a TIR counter local
(`own::loans::share_counters`) the loan statements name, the closure
captures shared, and `OwnLoans` statements use after each loan statement
and access through the pointer, so liveness keeps it, in suspending
frames too. Drop flags, cancelled-await releases and parameters' exit
counts are TIR statements after `pkg.own.elaborate`, checked by the
lowered-TIR contract ([tir-v2.md](tir-v2.md#lowered-tir-what-a-backend-reads)).

### Pipeline

```ir
check ─► decode ─► per instance (selfhost/src/program/job.hd):
           substitute types, rechoose impls (instance_body)
           builtin clone of a Copy type → read  opt/clone_copy.hd
           inline                               selfhost/src/inline
           ── the optimizer stage (selfhost/src/program/job.hd) ──
           ownership passes                     pkg.own.run
             values: never-addressed locals → SSA values
             storage: value | frame slot | heap cell, per place, env, frame
             read modes, then Retain/Release/Loan* with reasons
           proofs, then selection               pkg.opt.prove, pkg.opt.select
           verify (checked builds and CI)       pkg.tir.owned.verify
           exit sets as statements              pkg.own.elaborate
           appends that take their place's count pkg.own.appends
           counts of allocations' starts        pkg.own.starts
           tail calls (release)                 pkg.own.tail
         ─► emit: lowers the statements, reads ReadMode ─► Wasm cleanup (no count rules)
```

Each stage is a TIR-to-TIR pass; there is no second IR. The ownership
passes are in `selfhost/src/own/` (`values.hd` and `storage.hd`
for the first two). The driver sends each inlined body to the optimizer
stage as one job (`selfhost/src/driver/run.hd`, `selfhost/src/program/back_host.hd`). `pkg.opt.prove` and
`pkg.opt.select` run on the owned body there and only remove or
move counts; a checked build compares the counts before and after them.

**Values.** A local is a value when no `Ref` of it survives inlining, no
closure shares it through a cell, and no cleanup suite reads it. Its reads
are the stored value; stores more than once get join values by Braun et
al.'s construction on structured control flow.

**Storage.** For each place local, closure environment, `using` binding,
default argument and suspension frame: a Wasm value when nothing takes
its address after inlining; a frame slot when its addresses do not
outlive the function; a heap cell otherwise. Whether an address outlives
the function comes from def-use on values: a value derived from a `Ref`
extends the place's life to its own last use, as Swift's
`mark_dependence` records it. The checker has already proven that
such references stay in scope, so no new rule is needed.

### The One Place Each Count Is Decided

The ownership pass decides from four facts per value: its source is
owned or lent; each use consumes or lends; its last use on each path;
whether its source may change while it lives. It writes a statement only
when a reason holds:

| Statement | Reason | It holds when |
| --- | --- | --- |
| `Retain v` | stored | a use consumes `v` (a store, a return, an owned argument, a capture) and `v` is lent or used again later |
| `Retain v` | second owner | `v` is read from a place that a write may change while `v` lives (including through a call or a `*T` alias) |
| `Release v` | last use | `v` is owned and its last use on this path lends, or it has none |
| `Release p` | overwritten | a store replaces an owned value in a place not known to be empty |
| `Release v` | cancelled | a suspension point is cancelled while `v` is live across it |
| `LoanBegin`, `LoanClose` | pointer loan | a reference through a `*T` outlives its expression, and elision found a possible conflicting access |
| any | by design | a `*dyn`'s data count, a suspension's counted reference |
| any | conservative | a fact was not computed (a size cap); reported, and its budget may only fall |

Read modes come from the checker: `copy` for a `Copy` type, `move`
where the value moves, and `borrow` otherwise
([tir-v2.md](tir-v2.md#the-checker-marks-every-read)). The passes keep
them, with one exception. A `move` of a non-`Copy` value whose only uses
are lent arguments is read as `copy`. The passes then move a `copy` at
the place's last access, and borrow one that only lends while its source
does not change. This is Perceus's rule on owned and borrowed values,
with Swift's +0 convention for parameters.

A place behind a `&T` parameter the body never stores (through its
fields and elements, with no other dereference) changes through no call
and no write through another reference, in every build: the referent is
frozen for the call (`ref.excl.shared`), a `*mut` write to it panics
first (`ref.excl.alias.conflict`), and std's raw writes never reach it
(`module.rt.ptr.write.shared`). A read there borrows across both
(`selfhost/src/own/derive_source.hd`, `frozen`), as a load there leaves a loop that
writes.

**Elements of a room a local owns.** A buffer room owned by a local or
an owned value parameter is part of that local's storage. Its room
pointer is read with no dereference (`[$xs .buffer .ptr]`), and a room has
one owner (`module.rt.buffer.not-copyable`). So `key := keys[i]`, used
only by reference, borrows the element as `&keys[i]` would. These
change the room while the copy lives:

- a write, drop, move or `&mut` loan of the owner, which the read's
  source walk already sees at the owner's link;
- a write through memory, or any raw memory write;
- a call that may write and is given an address made from a room
  pointer, or a value that holds one.

`selfhost/src/own/rooms.hd` finds the last kind with one forward walk over
def-use. An address can go where the walk cannot follow: stored through a
reference, kept by a call, captured, or put in a context. Its owner is then
exposed, and its room is heap memory as before. The verifier's invariant 23
ends such a borrow at the same changes, with the same walk. Swift OSSA does
this with a `load_borrow` of a projection inside its owner's access scope,
and rustc reads `&v[i]` as a borrow of `v`. Lean 4 treats a projection of
a borrowed variable as borrowed. hd differs in the scope: it is the copy's
live range from the existing backward walk, not a lexical scope.

**What a write in a room, or to the frame, leaves alone.** Two writes that the
body shows to reach no field of a counted object end no borrow of one
(`room_store` and `confined` in `selfhost/src/own/derive_writes.hd`):

- a store through an address made from a buffer's room pointer, which writes
  an item of that room: `names.push(node.name)` leaves `node.next` as it is;
- a call whose writes all go through arguments that are addresses of this
  body's own locals: hashing a key into a local hasher leaves the key's holder.

What a parameter's own `&T` or `&mut T` refers to is the caller's. A call of
the second kind leaves it alone too, and a store of the first kind does where
the buffer is a local of this body, which holds no value of the caller's.

**Cursors.** A cursor is a local that several stores fill, each from a place: a
root, or a link that the local itself led to, as `at` below. Object by object,
the structure holds the count of what the local names. So while no write may
change a link or the root's place, the local owns nothing, and neither its
stores nor its end count (`selfhost/src/own/cursors.hd`):

```text
let at = list.next
while true:
    let .Some(n) = at else:
        break
    sum += n.value
    at = n.next
```

- The local is the body's own, of a `Copy` type that a read loads (a pointer,
  a string, an option of one), whose every store takes a `copy` read, or an
  `if` or `match` whose arms are such reads.
- Locals that read from one another walk the same structure. They are one
  **family**, which owns nothing as a whole or not at all: `before = at; at =
  n.next` takes no count for either.
- A family has one bit in the backward walk, live from the first store into it
  to the last use of it or of what was read through it. A write that reaches a
  link or a root while that bit is live makes the family own its counts, as
  does a store of anything but a borrow. A rule that names each link is not
  possible: the links of later rounds have no name in the body.
- A store into a cursor changes no object. What a read loaded from it before
  stays valid, so such a read lives on across the store. A read whose value is
  its place's address does not.

A use that keeps what the cursor names, as `return at` does, takes its own count
and leaves the walk alone. Swift turns a loop's owned phi into a guaranteed one
where each value that reaches it has a guaranteed base (`OwnershipOptUtils`).
hd asks the same of a loop's stores, and proves it of every link at once
instead of for one base. Cost: one bit a family, and what the bindings cost.

**Parameters.** A value parameter is lent in every build, as Swift's
normal parameters are; the callee retains what it consumes. The checker's `move` of an argument
to a lent parameter is read as `copy`. In release,
the existing per-SCC summaries mark a parameter owned when the callee
consumes it on every path, as Lean's borrow inference does in reverse.
Interprocedural facts stay release-only. The cost: in dev, a callee
that stores a parameter takes one retain, where a by-type convention
would move it. Dev is not a performance target.

**Defaults.** A default expression reads the earlier arguments as shared
borrows (`fn.default.earlier-borrows`). Its call lends each argument that
does not copy, in every build, and the default
body leaves those parameters unowned. The call consumes its arguments as
any call does: a default takes no count of an earlier argument.

A default's value may refer to a temporary that the default makes, as in
`t: &Part = make().part()`. The caller keeps that temporary: a local `$room` of
the caller, an empty `Option`, whose `&mut` the default takes as one more
argument and fills (`selfhost/src/tir/omitted.hd`). The rules for a local then
end it after its last use, in a suspending caller too. C++ keeps a default
argument's temporaries to the end of the caller's full expression, and Rust's
`super let` names the same place. The cost: one store before the call and one
drop after it, and none for a default whose value refers to no temporary.

A local function's default is a closure, and its value may also refer to a
local that the closure captured. So the call of a function value whose result
holds a local reference lends that function value too (`own/shape.hd`,
`lent_values`): the value, and what it captured, lives until the last use of
the result.

A call's receiver that is a counted temporary, as in `make().name()`, gets a
local of its own where the result may refer to it (`own/temporaries.hd`).

### Moves Out Of A Place

A counted `copy` read of a place behind a `&mut T` parameter (a field, a variant
payload, nested) whose value a use keeps, and that every
path overwrites whole before anything can see it again, is a `move`: no
`Retain`, and the overwriting `Store` releases nothing
(`selfhost/src/own/place_moves.hd`). It is the place form of the move at a
local's last use, and runs before the borrow derivation, which reads the
`move` as a write. `let mut block = self.block; block.push(b); self.block
= block` costs what an in-place change does. A read
only lent, or bound to a local nothing changes, stays a copy for the
derivation to borrow: `*s += t` and a store keeping fields of its place
change in place already.

Anything that could see the moved place ends the move: a read, reference,
drop or partial store of an overlapping place, a call or intrinsic
given a reference into it, a suspension, a `return` and the body's end. A call given the whole
reference touches only the fields its release summary names (the same
census, run over the callee's body); in dev it touches all of them.
Nothing else reaches the referent: `ref.excl.mut` makes the `&mut` the
only way to it, and any other path to an object holding it meets a
run-time loan that panics (`ref.excl.alias.conflict`).

No drop flag is needed: a panic runs no cleanup (`flow.cleanup.panic`)
and every other way out ends the move, so no cleanup or caller finds the
place moved, as rustc's drop elaboration needs no flag for a place
statically uninitialized at an assignment. Rust itself forbids the move
out of `*r` (E0507) because unwinding would drop it, and takes
`mem::take`; Swift's `modify` accessor lends the storage for the same
window. A `Store` that one path reaches moved and another not would need
a flag, so the place's moves stay copies. A local that holds the moved
value for the whole window and is changed only in parts becomes the
place itself, as `modify` does: `let mut c = self.pos; c.x += 1;
self.pos = c` writes `self.pos.x` alone. The place, not the count, decides: a struct with
no counted field has nothing to move, so its read takes part only when
it binds such a local, and stays a copy unless the local becomes the
place. A local changed as a collection (`block.push`)
stays a local, whose fields a loop of pushes keeps in registers. A
collection element is no place of the parameter: `xs[i]` is an `Index` or
`IndexMut` call whose result is a reference
([Indexing](../../spec/lang/05-expressions.md#indexing)), so
an element changes in place through it and needs no move.

### Appending To A String In Its Place

`p += t` is a read of `p`, a concatenation and a store to `p`. The read
only borrows the string, so the place still holds the one count, and the
append helper (`rt:str_append`) needs that count to grow the buffer where it
lies. The last ownership pass (`selfhost/src/own/appends.hd`) moves it there,
for any place a store reaches: a local, a field, a part behind a reference or a
pointer, an element, a captured variable or a top-level binding. It states a
`Release` of the concatenation, right after it, whose part is the place: the
concatenation takes the count that the place it is stored to holds. A backend
writes what the statement says and looks for nothing. The statement's index
says which of the ways below it is, and whether the store's loan check has to
wait for a loan that ends before the store. Invariant 28 of
[TIR](tir.md) checks it.

- **The read borrowed.** Nothing changes the place before the append, so
  its count moves and the store releases nothing (`left`). When the end of
  another value before the store may walk an object that holds the place, the
  place is emptied (`emptied`).
- **The read took a count.** Something between, such as a call on the
  right, may have written the place. Just before the append, a place that
  still holds the bytes that were read gives its count up, and the read's
  own is left. Otherwise the store releases what the place holds by then
  (`tested`).

The store's loan check runs before the append, so a store that a loan
forbids panics with the string still in its place. A chain, `p = p + a + b`,
would make `p + a` a new string that nothing holds. `selfhost/src/own/joins.hd`
joins nested additions into one before the read modes are chosen, as Go's
compiler does for `runtime.concatstrings`, and a chain stored where its first
operand was read appends `a + b`.

Every other form (`p = "$p$t"`, `f(p) + t`, a fold's `text + t`) only borrows
or keeps its left string, whose count then stays. `std.rt.tail.text_after`
writes the rest behind the left string's bytes when the buffer has room
there that no string shows, with one count more, so those forms copy linear
bytes too (`docs/compiler/wasm.md` §23.15).

### Proving No Redundant Count Remains

1. **One producer.** Only the ownership pass writes count statements.
   The emitter lowers each to one helper call or inline sequence. A
   checked build asserts every emitted retain and release call traces to
   one TIR statement.
2. **A reason is a proof obligation.** The verifier recomputes the four
   facts by a slow, uncapped method and checks each statement's reason.
   A `Retain` whose value is never consumed or a `Release` before a
   later use fails the checked build.
3. **Minimal relative to named facts.** Every remaining count traces to
   one fact. The facts are imprecise in two known places: a call not
   inlined and not summarized (dev) may write or keep its arguments; a
   write through a `*T` may reach any object of its type. The `own` view
   prints the fact behind each count, not the pattern that missed.
4. **A backstop.** A CI report lists every count by reason over the
   bench programs and std, and "conservative" has a budget that may only
   fall.

### With Ownership And Lifetimes

- **Model A loans** ([Conflicts Through Aliases](../../spec/lang/13-values-and-references.md#conflicts-through-aliases)).
  A loan is live until the last use of every holder. The checker
  gives each loan site and its holders; `selfhost/src/tir/loans.hd` places a
  `LoanBegin` after the site and a `LoanClose` wherever its last holder
  dies, on every path; a `Drop` does not end it. A whole-program link
  pass (`selfhost/src/own/pointer`) keeps only the loans that an access
  in range may meet. Same-root conflicts stay compile errors in the
  checker.
- **Views.** There are none. A local reference is a plain address that keeps nothing
  alive (`ref.count.local`); a counted reference keeps its object alive
  (`ref.box.lifetime`).
- **`Drop`, `Disposable` and `using`.** `std.rt.Drop` runs inside release
  glue ([Runtime Drop Hook](../../spec/lang/10-modules.md#runtime-drop-hook));
  no release moves later or earlier than the last-use rule
  (`docs/compiler/wasm.md` §23.20). `dispose` is a call in a cleanup suite
  ([Using Bindings](../../spec/lang/06-control-flow.md#using-bindings)),
  not a count, and keeps its lexical place. A cleanup suite's reads keep
  their locals as places.
- **Closures and `fn!`.** Captured immutable bindings are copied and
  variables are shared through a cell
  ([Copied And Shared Captures](../../spec/lang/07-functions.md#copied-and-shared-captures)).
  Where the cell lives is unobservable, so a cell no escaping closure
  shares is a frame slot or a value. A suspending closure's environment
  lives as long as the frame that holds it, so it escapes when the frame
  does. A copied capture lives in its environment, so a reference to it
  in the closure's body roots no storage of the creator's local. A
  crossing closure's body runs at most once, so it takes its captures
  from its environment, which then owns none (`sub_flags::ONCE`, as
  Rust's `FnOnce` takes its closure).
- **Suspension frames**
  ([Suspending Functions](../../spec/lang/11-requirements-and-suspension.md#suspending-functions)).
  A frame holds the live values at each point. By-value arguments move
  in. A suspension that retains a counted reference its call lends
  ([Dependent Results](../../spec/lang/13-values-and-references.md#dependent-results))
  keeps that retain, with a reason.
- **`List` and `Map`**
  ([Collection Values](../../spec/lang/04-type-system.md#collection-values),
  [List Ownership](../../spec/std/collections.md#list-ownership)). They
  are std structs and not `Copy`: moved, never retained, and never checked
  for sharing; `.clone()` is the copy. The verifier rejects any `Retain`
  of a non-`Copy` value, and checked builds trap on a retained buffer.
- **`&dyn` and `&mut dyn`**
  ([Trait Values And `Any`](../../spec/lang/04-type-system.md#trait-values-and-any)).
  A trait reference lends like any reference and counts nothing. A value
  made for one, as a `*dyn` call result, is held by a local of its own type.
- **Tier 2 lifetimes.** The lifetime solver proves where each local
  reference points and that it stays in scope; a local reference keeps
  nothing alive ([Local References](../../spec/lang/13-values-and-references.md#local-references)).
  The design relies on that proof and adds no check. It needs only the
  liveness extension above, which def-use on values gives.


### What A Backend Reads

`own/pointer/enforce.hd` decides per function what its loans do, and a
backend translates the rows (`Enforced`, `tir/enforced.hd`) with no
analysis of its own. Swift splits the work so: SIL's `begin_access` says
`[dynamic]` or `[static]`, the pass `AccessEnforcementSelection` decides
which, and IRGen lowers it. The rows name instructions, locals and steps of
places, and no word of a target.

| Row | Says |
| --- | --- |
| `Crossing` | an object that an access goes through or lends: how the place reaches it, and what it needs: no loan, no exclusive loan, or nothing with the reason (`Why`) |
| `Loan`, `Hold` | what a `LoanBegin` takes: a crossing's object, shared, exclusive or two-phase, or the loans that a call hands on; the `LoanClose`s of that begin end it |
| `Activation` | a `LoanBegin` that makes a two-phase loan exclusive, or that only checks for a receiver whose loan the program does not need; one whose loan is exclusive from its start has no row, and that loan's crossing names it |
| `cancels` | the loans that end where the cancelled way out of a suspension starts, on which no `LoanClose` is |
| `Key` | a pointer whose own loans are counted: in a local or in a counter that closures share, and whether the count has to be exact |

The body's facts are stored with it: what each access crosses, what each
loan lends and where it may be held, and which pointer each goes through
(`own/pointer/keys.hd`). `enforce` joins them with three answers that only
the link has: which loans are kept, which types they may hold, and which
top-level bindings are objects. So it runs there, among the passes over the
link's own copy of a body (`emit/linked.hd`), and leaves the rows in it
(`Body.enforced`, one a sub-body). Which two-phase loans may be exclusive
from their start is a question over these rows (`own/pointer/at_once.hd`). A stored body has none, since another
program may answer otherwise. A body that the link left without rows takes
no loan and checks no access.

A panic ends no loan: nothing catches it, so nothing runs after it.

The verifier has two parts. Of the body (`tir/owned/loans.hd`): a loan that
a path begins has ended on every way out, and an activation's loan is held.
Of the rows (`own/pointer/verify.hd`): every crossing has a row, a row that
checks nothing has a reason that holds, every kept loan is taken as strong
as it is, a receiver's loan is exclusive before its call only where nothing
in between can tell, and a suspension ends what the body's walk finds held
there.

## Pointer Loans (Model A)

Aliasing through a `*T`: two names that hold the same pointer. Paths with
no `*T` are checked statically at no cost. Every counted object
carries a borrow state, as a Rust `RefCell` does: an exclusive bit and a
shared count in six spare descriptor bits, so no object grows. A
reference through a `*T` takes a **loan** on each object it crosses until
its last use, unless nothing in its live range can write those types
through a pointer (**per-reference elision**). An alias's conflicting
access panics `borrow-conflict`. Every conflict the checker can see stays
a compile error.

```text
struct Team:
    lead: *mut User
    log: List[string]

struct User:
    name: string
    age: i32

fn rename(t: *mut Team, alias: *mut Team) -> string:
    n := &t.lead.name           # shared loans on the Team and the User
    t.log.push("renamed")       # runs: t's own path, a field the checker proves apart
    alias.lead.age += 1         # panics borrow-conflict
    *n

fn same_root(t: *mut Team) -> string:
    n := &t.lead.name
    t.lead = box(User { name: "b", age: +1 })  # conflicting-access at compile time
    *n

fn greet(u: *User) -> void $ Console:
    n := &u.name                # no loan: nothing in range writes a User
    println(*n)
```

The design: (1) model A; (2) per-reference elision by per-type release write
summaries; (3) object granularity: a write to another field of a borrowed
object through an alias panics, as `RefCell` does; (4) own loans: a write
through the loan's own pointer, to a field the checker proves apart, skips
the function's own loans, so `for x in &p.items: p.count += 1` runs;
(5) temporaries: every value that holds a site's loan is a holder, checked
statically until its last user; (6) a variable a closure shares is behind a `*mut`, its cell; (7) past 31
shared loans the count spills to a side table.

### How It Works

**Static first.** Every rule of
[Writes While Borrowed](../../spec/lang/13-values-and-references.md#writes-while-borrowed)
applies through pointers, since `ref.excl.place` covers fields and
dereferences of one root, and two more cases are compile errors:

- A pointer argument is an access to its whole pointee for the call's
  other arguments: `*mut T` a write, `*T` a read.
  `mutate(boxed, &boxed.field)` and `inspect(view, &mut view.field)` are
  `conflicting-access`; `inspect(view, &view.field)` is two reads. At
  run time passing a pointer is no access.
- A call result that depends on a `*T` argument is a local reference to
  that argument's root (`ref.dep.call`): `r := borrow(boxed)` then
  `boxed.change()` conflicts, and `r` cannot outlive the local `boxed`.

Only a second name for the same pointer (`alias := a`, a field, a call
result, a parameter) reaches the run-time model.

**State.** Descriptor bits 16 to 21 (§23.4 of
`docs/compiler/wasm.md`): bit 21 exclusive, bits 16 to 20 the
shared count. The release glue's slot keeps bits 0 to 15, room for
65,536 glue entries.

**Loans.** A reference that crosses `*T` objects `o1 … on` takes a
shared loan on `o1 … o(n-1)` and, on `on`, a shared loan for `&` or an
exclusive one for `&mut`. An argument's loans run from its evaluation to
the return; a `&mut self` receiver is shared until the call starts. A
loan ends after the last use of every value holding the reference.

A receiver's loan is exclusive from its start where nothing up to the call
can tell: no access that needs a check, no other loan taken or ended, no
call, release or suspension, no panic, and no other way out. Then one check
of the state and one write of it do, as rustc's `allow_two_phase_borrow`
leaves a borrow that needs no reservation mutable. An object that is lent
shared fails that one check, and panics at the call as the second step
does; one that is lent exclusively panics at the receiver.

**Checks.** Taking a shared loan checks the exclusive bit, an
exclusive one the whole state. A write through a `*T` checks the whole
state, a read the exclusive bit, each against the function's own loans
through the same pointer local.

**Per-reference elision.** A reference takes no loan, and needs no
matching check, when nothing between taking it and its last use can
write any type it crosses through a pointer: no write through a `*T` of
that type, and every call has a release write summary that writes none
(for `&mut`, neither reads nor writes). A function value, a trait call
whose implementations are not all known, a suspension point and an
erased body count as writing everything. A type none of whose loans
survive needs no check anywhere.

**Temporaries.** Every value that holds a site's loan is a holder,
live until its last user (`ref.excl.call`, `ref.excl.live`): an
`index_mut` result, a loop's cursor, a call result passed beside its
source. `call_conflicts` checks the sites the holders hold, as rustc's NLL
treats a two-phase borrow's temporaries, so `xs[0].push(bump(&mut xs))`
and a loop body that changes the collection its cursor borrows are
`conflicting-access`. Three order rules keep it precise:

- a temporary counts only after its site;
- a use inside a block its user runs does not conflict, except in a
  match's decision block, which TIR emits after its arms;
- a loop's cursor holds its loan only into an iteration that can follow:
  a return, a break of that loop or a never-returning call ends it.

`p[k] op= e` evaluates `e` before `index_mut` lends the place
(`expr.assign.compound.once`), so `a[0] += a[1]` is no conflict.

**Roots.** The local or parameter holding the first `*T` of a live
reference's path lives until the reference's last use; a suspending
body's frame owns its pointer parameters.

| Operation (`o` the payload address) | Code |
| --- | --- |
| shared loan begin / end | `s = load(o-4)`; `if s & X: panic`; `store(o-4, s + 1<<16)` / subtract |
| exclusive loan begin / end | `if load(o-4) & M != own: panic`; set `X` / clear it |
| write through `*T` | `if load(o-4) & M != own: panic`, then the store |
| read through `*T` | `if load(o-4) & X != own: panic`, then the load |

### `*T` Where `&T` Is Expected

```text
struct Shape:
    w: f64
    h: f64

impl Shape:
    fn area(&self) -> f64: self.w * self.h

fn total(p: *Shape) -> f64:
    p.area()                    # the receiver is &*p
```

`p.area()` lends `&*p` with a shared call loan for the call, and
elision removes it because `area` writes nothing through a pointer.

### The Mechanism In Detail

- **Header.** Descriptor bits 16 to 21: bit 21 exclusive, bits 16 to 20
  the shared count. The release glue's slot narrows to bits 0 to 15; the
  collector's colors and flags keep bits 22 to 31. Every loan update is a
  read-modify-write that keeps the other bits, as a count update is. A
  static object has the same header. A static cell (`docs/compiler/wasm.md` §23.20) has only a
  count word, so one that a closure shares gains a descriptor word: 4
  bytes of static data, no heap object.
- **Spill.** A shared begin at count 31 (`loan_share` in
  `lib/std/rt/loan.hd`) adds to a side table keyed by address and leaves
  the count at 31, so the inline check still sees a shared loan; the
  matching end (`loan_unshare`) consults the table first.
- **Own loans.** The checker counts, per pointer local and program point,
  the loans its references hold, and the emitted check compares the state
  with that constant, or with 0 through a pointer that no kept loan goes
  through. Where the count is not one constant (a loan taken
  on one branch), a local counter holds it. Where it may reach 31 (31 or
  more loan slots through the pointer), hold two exclusive loans (two
  `&mut` or two-phase slots, as `&mut p.a` and `&mut p.b`), or is a
  counter a closure shares, it is wide: an `i64`, exclusive loans
  counted in its high word and shared ones in its low word. The
  object's exclusive bit is then a flag that the first own exclusive
  loan sets and the last clears: every exclusive loan on an object is
  its holder's own through one pointer, since a second passes its check
  only so. A check compares the flag with a nonzero exclusive count and,
  for a write, the shared count with the object's, the inline one or,
  at 31, `loan_shared`'s (31 and the spill entry), so it is exact at
  every count. `RefCell` refuses a borrow at `isize::MAX`
  instead; a 5-bit field must spill. A narrow count emits the plain
  compare.
- **Suspension.** A loan held across a bang call stays set; the frame
  keeps the object's address for the end. Abandoning a task runs its
  loan ends, as it runs its drops.
- **Closures.** A closure passed directly to a parameter may hold a
  reference; its loan lasts the call that receives it. A write through a
  `*T` the closure captured is checked like any other, against the
  creator's own loans through the same pointer.
- **Erased generics and trait values.** The state is in the header, so an
  erased body or a vtable method takes loans and checks with no witness.
  A loan is taken where the reference crosses the pointer, usually the
  concrete caller; a `*mut dyn` receiver takes a call loan.
- **Cycles.** A borrowed object is reachable from the live root of its
  loan, so the collector never frees it; trace glue reads fields without
  checks.
- **Elision (release).** A type `T` drops its loans and checks when no
  reference through a `*T` to `T` outlives its expression and no call that
  lends one can reach a `T` through another pointer, or when no write
  through a `*T` reaches a `T`. Erased bodies count against every type
  they are instantiated at.

### References Count Nothing

Every local reference is a plain address that counts nothing, and the
ownership passes keep its root alive until its last use
(`ref.count.local`, `ref.box.root`). The new object `&e` makes belongs to
the reference that made it: a hidden local the passes keep alive, a
static cell in a top-level binding's initializer, or, for a default
argument's `&mut []`, a local of the caller that the default fills. A
`Buffer`'s room keeps no count.

A borrowed `&dyn` reference counts nothing too; an owned trait
value still releases the counted value it owns, as described above.
A suspending function's frame can keep reference parameters alive: its
cold constructor takes the required object counts and releases them when
that frame ends or is dropped. These keepalive counts do not make an
ordinary local reference or a `Buffer` room reference counted.

## Raw Buffers

`List[T]` and `Map[K, V]` are std structs: `!Copy`, one owner, no count
and no copy-on-write check. The storage under them:

- `std.rt.memory.Buffer[T]` is raw memory: an address and a capacity.
  It is `!Copy`, has one owner, and dropping it frees the memory and
  nothing else. It knows nothing about elements: no length, no element
  references, no element drops.
- `List[T]` is a buffer plus a length. It moves elements in and out
  through `at(i)`, gives element references through `Index` and
  `IndexMut`, and drops its first `len` elements before its buffer frees
  the memory. `Map[K, V]` is the same over a buffer of slots.
- One invariant holds in every build: **no value of a non-copyable type
  is ever copied**. The ownership pass never chooses a copy for one, and
  a verifier checks it after the pass.

```text
# std.rt.memory, abridged
pub struct Buffer[T]:                   # raw memory; dropping it frees the room, never an element
    ptr: Ptr[T]
    capacity: usize

impl[T] !Copy for Buffer[T]

# std.collections
pub struct List[T]:
    buffer: Buffer[T]
    len: usize

impl[T] !Copy for List[T]

impl[T] Drop for List[T]:               # std.rt.Drop: only std implements it
    fn drop(&mut self) -> void:
        let index: usize = 0
        while index < self.len:
            _ := self.buffer.at(index).read()   # moves the element out; its glue runs
            index += 1
        # then the buffer field's own drop frees the room
```

- **Buffer.** `Buffer::new(capacity)` allocates room for `capacity`
  values, `at(i)` is a `Ptr[T]`, and `grow(capacity)` moves the bytes to
  a larger room. Its glue frees the room and drops nothing; it is never
  counted.
- **Drop.** `std.rt.Drop` has one method, `fn drop(&mut self)`. A type
  that implements it gets glue that calls `drop`, then releases its
  fields. Only std may implement it; user code keeps `Disposable` and
  `using` for resources.
- **The rule.** The ownership pass decides each read's mode
  (`READ_NAMES` in `selfhost/src/tir/body.hd`). A read of a `!Copy` value starts as the checker's decision: a
  move at a move site ([`ref.move.sites`](../../spec/lang/13-values-and-references.md#r-ref.move.sites)),
  else a borrow. A use the checker accepted but that needs a copy is a
  compiler bug, reported as an internal error, never emitted.
- **The verifier.** After the ownership passes, no `Read` of a `!Copy` type has mode
  `Copy`, and no retain names a `!Copy` type. It runs on every body.
- **The collector.** A free during a trace is deferred to the `owned`
  list, which keeps the free order: a white holder's room is freed
  after `later` is released.
- **The test matrix.** One generated conformance family covers every
  erased call shape, reference kind (`&`, `&mut`, value), receiver
  (`&self`, `&mut self`, `self`) and element kind (`Copy`, counted,
  `!Copy`), each run in checked builds.

