# Control Flow

Status: language specification draft.

This chapter defines suites, conditionals, loops, `match`, `return`, cleanup
registration, and runtime panics.

1. r[flow.suites] hd-lang control-flow constructs use indentation-delimited suites and may produce values.
2. r[flow.condition.bool] Conditions are always `bool`: there is no truthiness conversion from numbers, strings, collections, or optional values.

```hd complete
fn sign(n: i32) -> i32:
    if n > 0: +1
    else if n < 0: -1
    else: +0
```

## Blocks And Completion

A suite evaluates its statements in order, and its final expression may give
it a value.

### Suite Values

1. r[flow.block.order] A suite evaluates statements in source order.
2. r[flow.block.value] If control reaches the final expression statement normally, that expression is the suite's value.
3. r[flow.block.void] A suite whose final statement is not a value expression has type `void`.
4. r[flow.block.abrupt] `return`, `break`, `continue`, optional or result propagation with `?`, and a runtime panic complete the current control path abruptly. They do not produce the suite's ordinary final value.
5. r[flow.block.non-empty] An indented suite must contain at least one statement.
6. r[flow.block.pass] `pass` supplies an explicit no-op expression when a body is intentionally empty.

```hd complete
fn demo(flag: bool) -> i32:
    x := if flag:
        +1
    else:
        +2
    x
```

### Must-Use Values

1. r[flow.must-use.discard] An expression whose value is discarded and whose type is declared [`@must_use`](14-annotations.md#must-use-declarations) is a compile-time error. The standard library declares `Result[T, E]`, `T?`, and `Suspend[T]` that way. Error: `discarded-must-use-value`.
2. r[flow.must-use.call] So is a discarded direct call of a function declared `@must_use`, whatever its result type. Error: `discarded-must-use-value`.
3. r[flow.must-use.message] The diagnostic ends with the message of each `@must_use("...")` line that makes the value must-use, the function's first.
4. r[flow.must-use.statement] This includes a non-final expression statement.
5. r[flow.must-use.discarded-suite] It also includes the final expression of any suite whose value is discarded:
   - a loop body;
   - an `if` without `else`;
   - a statement-position `match` arm;
   - a module's top-level script.
6. r[flow.must-use.handled] Such a value must be propagated with `?`, inspected by `match`, returned, stored for later use, or explicitly discarded with `_ := expression` or `let _ = expression`.
7. r[flow.must-use.underscore] The `_` spelling does not bind a local name.
8. r[flow.must-use.void-body] The final expression of a function whose result type is `void` is discarded as well.
9. r[flow.must-use.auto-closing] A statement call of an `@auto_closing` function registers its result by [`flow.auto-closing.statement`](#r-flow.auto-closing.statement), so it discards nothing.

```text mixed lang/control-flow/blocks-and-completion/discarded-result.hd
struct SaveError:
    message: string

fn save() -> Result[i32, SaveError]:
    .Err(SaveError { message: "failed" })

fn save_all(values: List[i32]) -> void:
    for value in values:
        save()  # error: discarded-must-use-value
    _ := save()  # valid: an explicit discard
    let _ = save()  # valid: the same discard
```

> **Why.** The `_` spelling makes the discard visible in review.

### Unused Bindings

1. r[flow.unused.lint] An ordinary local binding that is never read produces a lint finding. Warning: `unused-local-binding`.
2. r[flow.unused.underscore] Names beginning with `_` suppress that warning.
3. r[flow.unused.must-use] The exception is an unread binding of a suspension, which is an error. A suspension counts however it is bound, with `:=`, `let`, or `let mut`. Error: `discarded-must-use-value`. An unread binding of any other must-use value, such as a `Result` or a `T?`, is the ordinary `unused-local-binding` warning. Binding a value to a name counts as using it.
4. r[flow.unused.discard-forms] The two discard forms, `_ := expression` and `let _ = expression`, each explicitly discard a must-use value without binding it. No other form discards one.

```hd complete
fn demo() -> i32:
    _unused := +1   # names that begin with _ need no read
    +2
```

## Conditional Expressions

`if`, `else if`, and `else` select exactly one suite:

```text fragment lang/control-flow/control-flow.hd
label := if score >= 90:
    "excellent"
else if score >= 70:
    "passing"
else:
    "needs work"
```

1. r[flow.if.select] `if`, `else if`, and `else` select exactly one suite.
2. r[flow.if.order] Conditions are evaluated from top to bottom until one is `true`.
3. r[flow.if.lazy] Later conditions and unselected suites are not evaluated.
4. r[flow.if.else-if] `else if` is one conditional-chain form. It is not parsed as an `else` suite containing an unrelated nested `if`.

### Conditional Values

1. r[flow.if.value.else] When an `if` is used where a value is required, it must have an `else`.
2. r[flow.if.value.branches] Every reachable branch must then produce a value, and those values must have one compatible result type.
3. r[flow.if.value.least-common] Without an expected type, that type is the [least common type](04-type-system.md#least-common-type) of the branch values.
4. r[flow.if.statement] In statement position, `else` may be omitted, and the conditional then has type `void`.

```hd complete
fn fee(rush: bool) -> i32:
    base := if rush: +10 else: +5
    base * 2
```

### Same-Line Conditionals

1. r[flow.if.same-line] A same-line `if` cannot be written directly inside another same-line suite.
2. r[flow.if.same-line.error] `if a: if b: 1 else: 2 else: 3` and `fn sign(x: i32) -> i32: if x < 0: -1 else: 1` are errors. Error: `syntax-error`.

```text mixed lang/grammar/statements/nested-same-line-if.hd|lang/grammar/statements/same-line-if-in-function-body.hd
fn pick(a: bool, b: bool) -> i32:
    v := if a: if b: 1 else: 2 else: 3  # error: syntax-error
    v

fn sign(x: i32) -> i32: if x < 0: -1 else: 1  # error: syntax-error
```

> **Why.** Each `else` on a line then has one owner.

> **Note.** Nest the inner conditional in parentheses, as in
> `if a: (if b: 1 else: 2) else: 3`, or give the outer suite an indented body.

See also: [Statements](02-grammar.md#statements).

### Let Conditions

`if let` runs its suite when a value matches a pattern, with the pattern's
names bound:

```text complete lang/control-flow/conditional-expressions/if-let.hd
enum Shape:
    Dot
    Circle(r: i32)
    Box(w: i32, h: i32)

fn size(shape: Shape) -> i32:
    if let .Circle(r) = shape:
        3 * r * r
    else if let .Box(w, h) = shape:
        w * h
    else:
        0
```

1. r[flow.if.let] `if` and `else if` may test a **let condition**, `let pattern = expression`, in place of a `bool` condition. It is `true` when the pattern matches the expression's value.
2. r[flow.if.let.match] The expression is evaluated once. Its value is matched, and the names bind, as a `let` pattern does in [`flow.let.match`](#r-flow.let.match).
3. r[flow.if.let.branches] Every other rule of this section applies unchanged. So an `if let` used as a value needs an `else`, and its branch values join.
4. r[flow.if.let.irrefutable] An [irrefutable](#r-flow.let.irrefutable) pattern in a let condition is an error, with or without `else`. Error: `unreachable-match-arm`.

```text mixed lang/control-flow/conditional-expressions/if-let-irrefutable.hd|lang/control-flow/conditional-expressions/if-let-on-a-bool.hd
struct Point:
    x: i32
    y: i32

fn sum(point: Point) -> i32:
    if let Point { x, y } = point:  # error: unreachable-match-arm
        return x + y
    0

fn read(ready: bool) -> i32:
    if let .Some(x) = ready:  # error: missing-contextual-enum-type
        return x
    0
```

> **Why.** A `match` whose last arm is `_ => pass` says twice that one shape
> matters. Rust and Swift have `if let` for it. A test that cannot fail
> hides a plain `let`, so it is rejected, as an `else` that never runs is.

See also: [Let Condition Scope](03-names-and-scopes.md#let-condition-scope)
for where the names are visible.

## For Loops

A `for` loop obtains an iterator from its iterable expression and repeatedly
advances that iterator:

```text fragment lang/control-flow/control-flow.hd
for value in values:
    println(value)
```

1. r[flow.for.iterable-once] The iterable expression is evaluated exactly once.
2. r[flow.for.fresh-iterator] A new iterator is obtained for each execution of the loop.
3. r[flow.for.binding] The binding pattern receives each yielded value before the body executes.
4. r[flow.for.pattern] The pattern of a `for` loop or a comprehension `for` clause matches each yielded value of type `T`. It matches as a `let` pattern matches an initializer of type `T`, under [Let Patterns](#let-patterns).
5. r[flow.for.pattern.irrefutable] The pattern must be irrefutable for `T`. A refutable pattern is an error, and a loop's `else` does not handle it. Error: `refutable-let-pattern`.
6. r[flow.for.binding.fresh] Each iteration makes a new binding of every name in the pattern. A closure made in the body captures that iteration's binding, and the closure's writes to that name reach that iteration only.

```text complete lang/control-flow/for-loops/for-patterns.hd
struct Point:
    x: i32
    y: i32

fn total(points: List[Point], scores: Map[string, i32]) -> i32:
    let sum = +0
    for Point { x, y } in points:
        sum = sum + x + y
    for (_, score) in scores:
        sum = sum + score
    sum
```

```text mixed lang/control-flow/for-loops/for-binding-arity.hd|lang/control-flow/for-loops/for-refutable-pattern.hd
fn bad(values: List[i32]) -> void:
    for (left, right) in values:  # error: type-mismatch
        pass

fn present(found: List[i32?]) -> void:
    for .Some(value) in found:  # error: refutable-let-pattern
        pass
```

> **Note.** A map yields `(K, V)` tuples, so `for (key, value) in entries`
> is a tuple pattern, and `for entry in entries` binds the whole tuple.

### Iteration Protocols

A `for` loop uses the prelude traits `Iterable[T]` and
`Iterator[T]`:

```text type-fragment
trait Iterator[T]:
    fn next(&mut self) -> T?

trait Iterable[T]:
    type IntoIter < Iterator[T]
    fn into_iter(self) -> Self::IntoIter
```

1. r[flow.for.iterator.noncopy-trait] `Iterator[T]` is a prelude trait, with no `Copy` supertrait, declaring `fn next(&mut self) -> T?`.
2. r[flow.for.iterator.user-impl] A user-defined type may implement `Iterator[T]` with its own traversal state.
3. r[flow.for.collection-cursor.private] `std.iter.FromFn[T]` is a concrete cursor with one private `step: fn() -> T?` field.
4. r[flow.for.iterator.next.trait] Calling `next` advances the cursor through its implementation of `Iterator[T]`.
5. r[flow.for.iterator.value-state] Iterator values follow ordinary value semantics; copying a mutable reference shares the referenced cursor and its progress.
6. r[flow.for.iter-independent] An ordinary iterable creates an independent iterator on every `into_iter()` call.
7. r[flow.for.iterator-exhausted] The iterator stores traversal progress. Once `next` has returned `.None`, the iterator is **exhausted**.
8. r[flow.for.iterator-after-none] What `next` returns when it is called again on an exhausted iterator is unspecified.
9. r[flow.for.iterable-collections] `List[T]` and `Map[K, V]` implement `Iterable`: a list yields `T`, and a map `(K, V)`.
10. r[flow.for.iterator.iterable-not-implied] Implementing `Iterator[T]` does not imply `Iterable[T]`.
11. r[flow.for.string-not-iterable] `string` does not implement `Iterable`, so a loop over a string is an error. Error: `unsatisfied-trait-bound`.
12. r[flow.for.string-explicit] A loop over a string's contents iterates `chars()`, `char_indices()`, or `bytes()`, which [String Methods](10-modules.md#string-methods) defines.
13. r[flow.for.accepts-owned-cursor] `for` accepts an `Iterable[T]`, a value implementing `Iterator[T]`, or a mutable reference to such a cursor.
14. r[flow.for.iterable.into-iter] When the iterable expression's type implements `Iterable[T]`, the loop calls `into_iter` once and advances the resulting cursor. A list or a map is no exception: the loop consumes it, as [Consuming And Borrowing Loops](#consuming-and-borrowing-loops) states.
15. r[flow.for.iterable.noncopy-cursor] `Iterable[T]`, with no `Copy` supertrait, declares the associated cursor type `IntoIter`, bounded by `Iterator[T]`, and `into_iter` returns a value of it. Each implementation names its cursor type, as in `type IntoIter = ListIter[T]`.
16. r[flow.for.iterable.static-cursor] The loop holds the `IntoIter` value `into_iter` returned as its own writable copy, as it holds an iterator source. It calls its `next` through that type's `Iterator[T]` implementation, with no trait value.
17. r[flow.for.iterator.owned-source] When the source is an iterator, the loop calls `next` on its owned binding without calling `into_iter`.
18. r[flow.for.iterator.owned-position] Iteration starts at the copied cursor's current position and exhausts that copy unless the loop exits early.
19. r[flow.for.iterator.shared-reference] A loop cannot advance a cursor through a shared reference. Error: `not-writable`.
20. r[flow.for.iterator.owned-binding] A loop copies its cursor value into a hidden writable binding, regardless of whether the source expression is a writable place.
21. r[flow.for.protocol-required] A source implementing neither `Iterable[T]` nor `Iterator[T]` is an error. Error: `unsatisfied-trait-bound`.
22. r[flow.for.comprehension] Comprehension `for` clauses accept the same values by the same rules.
23. r[flow.for.iterator.iterable-bound] An iterator without an `Iterable[T]` implementation does not satisfy an `Iterable[T]` bound. Error: `unsatisfied-trait-bound`.
24. r[flow.for.iterator.noncopy] Both protocols accept non-copyable item types, cursors, and iterable values. A loop consumes a non-copyable iterable expression when its `into_iter(self)` implementation takes ownership.
24. r[flow.for.iterator.evaluate-once] A loop evaluates its source expression once before iteration starts.
25. r[flow.for.iterator.copy-preserves-source] Advancing the loop's owned cursor value does not change the original value.
26. r[flow.for.iterator.reference-progress] Iterating a mutable cursor reference advances the referenced cursor's progress.
27. r[flow.for.iterator.item-origins] Each item is the result of a `next` call on the loop's cursor, so it depends on what the cursor holds, as [`ref.dep.call`](13-values-and-references.md#r-ref.dep.call) states. An item that borrows a local cannot outlive it. Error: `local-reference-outlives-local`.

> **Why.** The cursor type is the implementation's own, as Rust's
> `IntoIterator::IntoIter` is. Loops and adapter chains over lists or ranges advance concrete cursors.
> They call `next` directly, never through a trait value.

> **Why.** `Iterable[T]` promises a fresh, independent traversal on every
> `into_iter()` call. A function bounded by it may loop over its argument twice,
> or zip it with itself, and see every element each time. An iterator is a
> single cursor and cannot keep that promise. If it implemented `Iterable`,
> a second pass would silently see only what the first pass left, or
> nothing, as with Python generators. So iterators stay outside `Iterable`.
>
> `for` still consumes an iterator directly, by
> [`flow.for.iterator.owned-source`](#r-flow.for.iterator.owned-source):
> the loop owns the copied cursor. To pass an iterator where an
> `Iterable` is expected, collect it first (`let rest: List[T] =
> it.collect()`) or make it the receiver (`it.zip(other)`).

```text complete lang/control-flow/for-loops/user-defined-iterator-trait.hd
struct Countdown:
    left: i32

impl Iterator[i32] for Countdown:
    fn next(&mut self) -> i32?:
        if self.left <= 0:
            return .None
        self.left -= 1
        .Some(self.left + 1)

fn countdown(start: i32) -> Countdown:
    Countdown { left: start }
```

```text complete lang/control-flow/for-loops/for-over-mut-iterator.hd|lang/control-flow/for-loops/iterator-single-pass.hd
fn drain(source: &mut dyn Iterator[i32]) -> i32:
    let total = +0
    for value in source:
        total = total + value
    total

fn twice(values: List[i32]) -> i32:
    let total = +0
    for value in &values:
        total = total + *value
    for value in values.into_iter():
        total = total + value
    total
```

```text mixed lang/control-flow/for-loops/readonly-iterator-in-comprehension.hd|lang/control-flow/for-loops/for-over-non-iterable.hd|lang/control-flow/for-loops/iterator-step-private.hd|lang/control-flow/for-loops/for-over-string.hd|lang/control-flow/for-loops/readonly-iterator-iterable-bound.hd
use std.iter.FromFn

struct Countdown:
    left: i32

impl Iterator[i32] for Countdown:
    fn next(&mut self) -> i32?: .None

fn main(source: Countdown) -> List[i32]:
    [for value in source => value]

fn bad() -> void:
    for value in 1:  # error: unsatisfied-trait-bound
        pass

fn letters(text: string) -> void:
    for letter in text:  # error: unsatisfied-trait-bound
        pass

fn peek(source: FromFn[i32]) -> fn() -> i32?:
    source.step  # error: private-member

fn count[I < Iterable[i32]](source: I) -> i32:
    let total = +0
    for item in source:
        total = total + item
    total

fn from_iterator(source: Countdown) -> i32:
    count(source)  # error: unsatisfied-trait-bound
```

> **Note.** An iterator is single-pass, and there is no `clone` or `tee`
> of an iterator. To traverse the items twice, borrow the collection for
> the first pass and consume it in the last, as `twice` does. Alternatively, collect
> the iterator into a list first ([What Collect Builds](../std/iter.md#what-collect-builds)).

> **Why.** `next` changes its cursor through `&mut self`. A direct loop
> therefore requires a writable cursor place or a mutable reference.
> Named adapters store their source cursor as an ordinary value, and
> `by_ref` supplies a value cursor that borrows an existing cursor.

See also: [Iterators](../std/iter.md), the stdlib-tier chapter that specifies
the iterator adapters, `collect`, and `FromIterator`.

### Built-In Collection Iteration

1. r[flow.for.list] A loop over a `List[T]` value consumes it and yields each element as `T`. A loop over a `&List[T]` yields `&T`, and one over a `&mut List[T]` yields `&mut T` ([`flow.for.collection.reference`](#r-flow.for.collection.reference)).
2. r[flow.for.map.entry-types] A loop over `Map[K, V]` consumes the map and moves each entry as `(K, V)`. A loop over `&Map[K, V]` borrows `(&K, &V)`, and a loop over `&mut Map[K, V]` borrows `(&K, &mut V)`. All three follow the map's [iteration order](04-type-system.md#r-types.map.order.deterministic).
3. r[flow.for.list.no-root-grant] A by-value list loop gives no writable access to its item, even when its source is a writable binding. Changing a field of that item is an error. Writing through an item of a `*mut U` type is valid. Error: `not-writable`.
4. r[flow.for.library] Libraries may provide additional mutable-iteration APIs with separate aliasing rules.
5. r[flow.for.collection.reference] A `for` over a reference to a `List` or `Map` binds a reference into the collection. The source is written `&xs` or `&mut xs` ([Element Reference Loops](#element-reference-loops)) or supplied as a reference value, such as a `&mut List[T]` parameter. A list then yields `&T` or `&mut T`, and a map yields the entries of [`flow.for.map.entry-types`](#r-flow.for.map.entry-types). Changing an item through a `&T` is an error. Error: `not-writable`.

```hd complete
fn total(items: List[i32]) -> i32:
    let sum = +0
    for item in items:
        sum = sum + item
    sum

fn map_total(items: Map[string, i32]) -> i32:
    let sum = +0
    for (_, item) in items:
        sum = sum + item
    sum

fn borrowed_map_total(items: &Map[string, i32]) -> i32:
    let sum = +0
    for (_, item) in items:
        sum = sum + *item
    sum

fn raise_map_values(items: &mut Map[string, i32]) -> void:
    for (_, item) in &mut *items:
        *item += 1
```

> **Why.** A loop over a reference never copies the collection's items. A
> `&mut List[T]` parameter's loop changes the caller's elements in place,
> as Rust's `IntoIterator` for `&mut Vec<T>` does.

### Consuming And Borrowing Loops

`for x in xs` over a list or a map consumes it and binds each element by
value. `for x in &xs` borrows it and binds a reference to each element, and
`xs` stays usable after the loop.

```text complete lang/control-flow/for-loops/a-loop-may-borrow-a-list-then-consume-it.hd
fn total(values: List[i32]) -> i32:
    let sum = +0
    for value in &values:  # borrows values
        sum = sum + *value
    for value in values:   # consumes values
        sum = sum + value
    sum
```

1. r[flow.for.consume] A `for` loop over a `List` or `Map` value consumes it. The loop calls `into_iter`, which takes the value, and binds each element, or each `(key, value)` entry, by value in order. The source moves, so a later use of it is an error. Error: `use-of-moved-value`.
2. r[flow.for.consume.in-loop] A consuming loop over a binding inside another loop moves the binding in the first round. A later round's loop over it is an error by [`ref.move.use`](13-values-and-references.md#r-ref.move.use). Error: `use-of-moved-value`.
3. r[flow.for.borrow] `for x in &xs` and `for x in &mut xs` borrow `xs` for the loop and bind references to its elements, as [Element Reference Loops](#element-reference-loops) states. `xs` stays usable after the loop.

> **Note.** To walk a list while the body changes it, loop over a clone.
> `for value in values.clone():` visits the elements the list held when the
> loop began, whatever the body pushes.

> **Why.** A loop over a value owns what it walks, so nothing else can
> change it under the loop. A loop over a reference holds the borrow
> that keeps the source unchanged. Neither needs a hidden copy of the list.

### Element Reference Loops

`for p in &mut xs` and `for p in &xs` bind a reference to each element of
a list in turn; loops over map references borrow the key and value slots.

```hd complete
fn raised(prices: List[i32]) -> List[i32]:
    let mut out = prices
    for price in &mut out:
        *price += 1
    out
```

1. r[flow.for.ref] `for p in &mut xs` on a list binds the pattern to a `&mut T` [element reference](13-values-and-references.md#element-references) to each slot in order. The shared form `for p in &xs` binds a `&T` in the same order.
2. r[flow.for.ref.slots] `xs` is evaluated once. The loop visits the slots from 0 up to the list's length when the loop began.
3. r[flow.for.ref.access] The loop is one access to `xs`, as an element reference holds ([`ref.elem.access.live`](13-values-and-references.md#r-ref.elem.access.live)). It begins when the loop begins and ends when the loop ends or is left.
4. r[flow.for.ref.conflict] The [usual test](13-values-and-references.md#r-ref.elem.unaliased) determines whether `xs` is unaliased. A list reached through a `&mut` reference (parameter or `:=` binding) also counts as unaliased by [`ref.excl.mut`](13-values-and-references.md#r-ref.excl.mut). For such a list, `for p in &xs` holds shared access throughout the body ([`ref.elem.access.length`](13-values-and-references.md#r-ref.elem.access.length)). Changing `xs`, even by `xs[0] = 3`, is an error. `for p in &mut xs` holds an exclusive access, so any other use of `xs` in the body is an error too ([`ref.elem.access.exclusive`](13-values-and-references.md#r-ref.elem.access.exclusive)). Error: `conflicting-access`.
5. r[flow.for.ref.binding.local] The loop binding is an element reference to its slot for one step. It is a local reference value. The body may bind, assign, read and write through it, and pass it or use it as a dependent source. Every local-reference and dependent-result rule applies.
6. r[flow.for.ref.writable] `for p in &mut xs` needs `xs` in a writable place, as `&mut xs[i]` does. Error: `not-writable`.
7. r[flow.for.ref.map.entries] `for (k, v) in &mut m`, where `m` is a map, binds `k: &K` and `v: &mut V` to its entry slots.
8. r[flow.for.ref.map.borrowed] `for (k, v) in &m` binds `k: &K` and `v: &V` to the map's entry slots. The loop holds one shared access to `m` for its body, so a change to `m` in the body is an error. Error: `conflicting-access`.
9. r[flow.for.ref.map.key] A map reference loop always borrows each key through a shared reference.
10. r[flow.for.ref.map.local] Each map entry binding is a local reference to a slot in the source map and follows the local-reference and dependent-result rules. A result may borrow an entry from a reference parameter when those rules allow it.
11. r[flow.for.ref.map.exclusive] A mutable map loop holds one exclusive access for its whole body, including when its bindings are unused.
12. r[flow.for.ref.map.source] The body of a mutable map loop accesses the source map only through its loop bindings. Error: `conflicting-access`.
13. r[flow.for.ref.map.writable] A mutable map loop requires a writable map place. Error: `not-writable`.
14. r[flow.for.ref.through] `xs` may be a reference to a list. Both `for p in &mut r` and `for p in &r` loop over the slots of the list `r` refers to, as if `*r` were the place. Through `&T`, `for p in &mut r` is an error. Error: `not-writable`.

```text mixed lang/control-flow/for-loops/for-element-references-mut-short-binding.hd|lang/control-flow/for-loops/for-element-references-push-conflict.hd|lang/references/local-references/for-element-references-store.hd|lang/references/element-references/a-store-in-a-shared-element-loop-conflicts.hd
fn invalid(prices: Map[string, i32]) -> void:
    let fixed = [+1, 2]
    for x in &mut fixed:  # error: not-writable
        *x = 0
    let mut scores = [+1, 2]
    for score in &mut scores:
        *score += 1          # valid: through the loop binding
        scores.push(*score)  # error: conflicting-access
    for score in &scores:
        scores[0] = *score   # error: conflicting-access
    let mut kept: List[*i32] = []
    for score in &scores:
        kept.push(score)  # error: local-reference-escapes
```

> **Why.** A loop that changes each element in place needs a place per
> step. Holding the list for the whole loop keeps the body from changing
> it under the loop, as Rust's borrow of a `Vec` does. The loop never
> skips or repeats a slot and sees no element change but its own.

### Range Iteration

A `for` loop iterates the integers of a [range](05-expressions.md#range-expressions):

```text complete lang/control-flow/for-loops/range-iteration.hd
fn total(n: i32) -> i32:
    let sum: i32 = 0
    for i in 0..n:
        sum = sum + i
    for i in 1..=3:
        sum = sum + i
    sum

fn first_square_over(limit: usize) -> usize:
    let found = 0
    for i in 1..:
        if i * i > limit:
            found = i
            break
    found
```

1. r[flow.for.range.iterable-two] For each integer type `T`, `Range[T]` and `RangeFrom[T]` implement `Iterable[T]`.
2. r[flow.for.range.cursor] The cursor type of `Range[T]` is `std.ops.RangeIter[T]`, and that of `RangeFrom[T]` is `std.ops.RangeFromIter[T]`.
3. r[flow.for.range.half-open] Iterating `a..b` yields `a`, `a + 1`, and so on, up to but not including `b`. It yields nothing when `a >= b`.
4. r[flow.for.range.inclusive] Iterating `a..=b` yields `a` through `b`, and yields `b` even when it is the type's largest value. It yields nothing when `a > b`.
5. r[flow.for.range.from] Iterating `a..` yields `a`, `a + 1`, and so on, with no end, so `for i in 0..:` runs until the loop exits another way.
6. r[flow.for.range.from-overflow] An iterator over `a..` has no end. Asking it for the item after the type's largest value is a checked runtime panic in a debug or test build, as `a + 1` is. It wraps in a release build, again as `a + 1` does. Panic: `integer-overflow`.
7. r[flow.for.range.fresh] Each `into_iter()` call on a range starts from its start bound, and iterating never changes the range value.
8. r[flow.for.range.to] `RangeTo[T]` does not implement `Iterable`, since it has no start, so a loop over `..b` is an error. Error: `unsatisfied-trait-bound`.
9. r[flow.for.range.to-through] `..=b` is a `RangeTo[T]` too, so a loop over it is an error. Error: `unsatisfied-trait-bound`.
10. r[flow.for.range.full] `RangeFull` does not implement `Iterable` either, so a loop over `..` is an error. Error: `unsatisfied-trait-bound`.
11. r[flow.for.range.float] A range of a floating-point type does not implement `Iterable`, so a loop over `0.0..1.0` is an error. Error: `unsatisfied-trait-bound`.

```text mixed lang/control-flow/for-loops/range-to-not-iterable.hd|lang/control-flow/for-loops/range-full-not-iterable.hd|lang/control-flow/for-loops/for-float-range.hd
fn invalid(n: i32) -> void:
    for i in ..n:  # error: unsatisfied-trait-bound
        pass
    for i in ..:   # error: unsatisfied-trait-bound
        pass
    for x in 0.0..1.0:  # error: unsatisfied-trait-bound
        pass
```

> **Note.** `std` writes one implementation over `std.num.Integer`, so a
> range of literals whose type is still open, as in `(1..4).into_iter()`,
> already has its cursor type.

### Collection Cursors

`into_iter()` on a list or a map returns a cursor that owns the collection
and yields its elements in order.

1. r[flow.for.cursor.owns] The cursor that `into_iter()` returns for a `List` or a `Map` takes the collection. Its `next` yields each element, or each entry, once and in order, and moves it out. Dropping the cursor before the end drops the elements it has not yielded.
2. r[flow.for.cursor.not-copy] A list or map cursor holds its collection, so it is not `Copy`, and advancing it moves nothing but the elements it yields.

```hd complete
fn demo() -> i32:
    let items: List[i32] = [+1, +2, +3]
    let mut cursor = items.into_iter()
    first := cursor.next().unwrap_or(0)  # +1: the cursor owns the list now
    rest := cursor.next().unwrap_or(0)   # +2
    first + rest
```

> **Why.** A cursor made from a list owns the list, as Rust's `IntoIter`
> owns its `Vec`. Nothing else can change the elements it has left, so it
> needs no snapshot.

## While Loops

A `while` loop repeats its body under a `bool` condition:

```text fragment lang/control-flow/control-flow.hd
while index < names.len():
    index = index + 1
```

1. r[flow.while.condition] A `while` loop evaluates its `bool` condition before every iteration.
2. r[flow.while.initially-false] If the condition is initially `false`, the body does not execute.

### While Let

`while let` repeats its body for as long as a value matches a pattern:

```text complete lang/control-flow/while-loops/while-let.hd
fn total(items: List[i32]) -> i32:
    let mut left = items
    let sum = +0
    while let .Some(item) = left.pop():
        sum += item
        if item == 3:
            left.push(10)
    sum
```

1. r[flow.while.let] `while` may test a [let condition](#let-conditions) in place of a `bool` condition. Its expression is evaluated and matched before every iteration, and the loop ends normally at the first value that does not match.
2. r[flow.while.let.irrefutable] An irrefutable pattern there is an error, as [`flow.if.let.irrefutable`](#r-flow.if.let.irrefutable) states. Error: `unreachable-match-arm`.
3. r[flow.while.let.binds] Each iteration binds the pattern's names anew.

> **Note.** A `for` loop over a list visits the elements it had when the loop
> began. `while let` reads the list again each time, so the body may push
> more work onto it.

### Infinite Loops

A `while true` loop runs until its body leaves it, so a function may return
from inside it with nothing after it:

```text complete lang/control-flow/while-loops/infinite-loop-return.hd
fn try_connect(attempt: i32) -> bool:
    attempt >= 3

fn connect() -> i32:
    let attempt = +1
    while true:
        if try_connect(attempt):
            return attempt
        attempt = attempt + 1
```

1. r[flow.while.infinite] A `while` loop whose condition is the literal `true`, alone or in grouping parentheses, is an **infinite loop**.
2. r[flow.while.infinite.literal] No other condition makes a loop infinite: not a named constant, not `!false`, and not a variable that holds `true`.
3. r[flow.while.infinite.exit] An infinite loop completes normally only through a `break` that targets it.
4. r[flow.while.infinite.never] An infinite loop that no `break` targets has type `never`, with or without `else`.
5. r[flow.while.infinite.else] The `else` suite of an infinite loop is never evaluated. It is still type-checked, and it still joins the loop result type, as [`flow.loop.else.type`](#r-flow.loop.else.type) states.

> **Why.** hd has no `loop` keyword; `while true` takes its place, with the
> rule Java and Go use for reachability. Only the literal counts, so the loop
> head alone shows that the loop is infinite. A constant would make
> reachability depend on a value defined elsewhere.

> **Note.** A `break` exits the nearest enclosing loop, by
> [`flow.break`](#r-flow.break). So a `break` inside a nested loop targets
> that nested loop, and leaves the outer infinite loop running.

See also: [Unreachable Code](#unreachable-code),
[Bodies And Control Paths](07-functions.md#bodies-and-control-paths),
[The `never` Type](04-type-system.md#the-never-type).

## Break, Continue, And Loop Else

`break` and `continue` leave the current loop body, and a loop with `else`
produces a value.

### Break And Continue

1. r[flow.continue] `continue` skips the remainder of the current loop body and begins the next iteration.
2. r[flow.break] `break` exits the nearest enclosing loop.
3. r[flow.break.boundary] Neither operation targets a loop across a function or closure boundary.
4. r[flow.break.outside-loop] `break` and `continue` outside a loop are compile-time errors, including at module top level and directly in a test body. Error: `break-outside-loop`.

```text mixed lang/control-flow/while-loops/break-outside-loop.hd
fn main() -> void: break  # error: break-outside-loop
```

### Loop Values

A `for` or `while` loop with `else` is value-producing:

```text fragment lang/data/matching-enums/enums.hd
found := for value in values:
    if value > 100:
        break value
else:
    .None
```

1. r[flow.loop.void.type] A loop without `else` has type `void`, unless it is an infinite loop that no `break` targets, which has type `never` by [`flow.while.infinite.never`](#r-flow.while.infinite.never).
2. r[flow.loop.void.break] A loop without `else` permits plain `break` but not `break value`. A `break value` there is an error. Error: `break-value-context`.
3. r[flow.loop.else.value] A `for` or `while` loop with `else` is value-producing.
4. r[flow.loop.else.break-value] `break value` terminates the loop and supplies its value.
5. r[flow.loop.else.exhaustion] Normal exhaustion of a `for` loop, or a `false` `while` condition, evaluates the `else` suite and uses that suite's value.
6. r[flow.loop.else.plain-break] Plain `break` in a value-producing loop is an error. Error: `break-value-context`.
7. r[flow.loop.else.type] Every reachable `break value` and the `else` suite join by the [least common type](04-type-system.md#r-types.lct.sites), which is the loop result type.
8. r[flow.loop.else.continue] `continue` does not produce a loop value.
9. r[flow.loop.else.skipped] The `else` suite is not executed after any `break`, abrupt function return, propagation with `?`, cancellation, or runtime panic.

```text mixed lang/control-flow/break-continue-and-loop-else/break-value-without-else.hd|lang/control-flow/break-continue-and-loop-else/plain-break-in-value-loop.hd
fn invalid(values: List[i32]) -> void:
    for value in values:
        break value  # error: break-value-context

fn main() -> i32:
    while true:
        break  # error: break-value-context
    else:
        1
```

## Match Expressions

`match` evaluates its subject once and compares arms in source order:

```text fragment lang/data/matching-enums/enums.hd
message := match status:
    JobStatus.Queued => "waiting"
    JobStatus.Running => "working"
    _ => "unknown"
```

### Arms And Guards

1. r[flow.match.subject] `match` evaluates its subject once and compares arms in source order.
2. r[flow.match.guard] An arm may add `if` followed by a `bool` guard.
3. r[flow.match.guard.eval] After its pattern matches, the guard is evaluated using that arm's pattern bindings.
4. r[flow.match.guard.result] If the guard is false, matching continues with the next arm; if it is true, that arm is selected.
5. r[flow.match.guard.skipped] A guard is not evaluated when its pattern fails.
6. r[flow.match.guard.borrow] While the guard runs, a binding whose value is not copied reads the matched value in place. The arm's binding takes the value once the guard holds.
7. r[flow.match.guard.borrow.move] A guard that moves such a binding is an error. Error: `move-out-of-place`.
8. r[flow.match.guard.borrow.change] While the guard runs, assigning, mutably borrowing or moving a place that overlaps the value such a binding reads is an error. Error: `conflicting-access`.
9. r[flow.match.guard.borrow.capture] A closure that the guard makes may not capture such a binding, though it may capture a reference to it. Error: `move-out-of-place`.
10. r[flow.match.guard.borrow.matched] While any guard runs, assigning or mutably borrowing a place that overlaps the place the match reads is an error. This holds even if the value is copied. Passing on a `&mut` reference to that place borrows it mutably. A value the match makes itself, such as a tuple or a call's result, is not such a place. Error: `conflicting-access`.
11. r[flow.match.body] Only the selected arm's body is evaluated.
12. r[flow.match.result] All arm results must have one compatible type when the match value is used.
13. r[flow.match.result.least-common] Without an expected type, that type is the [least common type](04-type-system.md#least-common-type) of the arm results.

```hd complete
fn grade(score: i32) -> string:
    match score:
        90 => "top"
        s if s >= 70 => "passing"
        _ => "needs work"
```

```hd mixed lang/control-flow/match-expressions/arms-and-guards/a-guard-cannot-move-a-non-copy-binding.hd
struct Photo:
    width: u32
    pixels: List[u8]

impl !Copy for Photo

fn keep(photo: Photo) -> u32:
    photo.width

fn pick(small: Photo?) -> u32:
    match small:
        .Some(photo) if photo.width > 5 => keep(photo)
        .Some(photo) => keep(photo) + 1
        _ => 0

fn moved(small: Photo?) -> u32:
    match small:
        .Some(photo) if keep(photo) > 5 => 1  # error: move-out-of-place
        _ => 0
```

> **Why.** When the guard is false, the next arm matches the same value, so
> the guard cannot have taken or changed it. Rust's guards likewise bind by
> reference and borrow the matched place (E0510); the arm binds by value
> once the guard holds.

### Exhaustiveness

1. r[flow.match.exhaustive] A match must be exhaustive. Coverage is checked as the table below states. Error: `nonexhaustive-match`.

| Rule | Coverage |
| --- | --- |
| r[flow.match.cover.enum] Enum | A nominal enum, including `Option[T]` (written `T?`), requires every variant, accounting for payload constraints, or a catch-all pattern. A variant whose payload has type `never` still needs an arm, as `.Err(e) => e`. |
| r[flow.match.cover.bool] Bool | `bool` is covered by both `true` and `false`, or by a catch-all pattern. |
| r[flow.match.cover.tuple] Tuple | A tuple pattern covers the tuple values covered recursively by its element patterns. |
| r[flow.match.cover.unit] Unit | `void` is covered by the [unit pattern](#unit-pattern) `()`, or by a catch-all pattern. |
| r[flow.match.cover.data] Data | A data pattern covers its nominal struct type when every listed field pattern is irrefutable, while unlisted fields are unconstrained. |
| r[flow.match.cover.integer] Integer | An integer type is covered when its literal and [range patterns](#range-patterns) together hold every value of the type, or by a catch-all pattern. |
| r[flow.match.cover.other-values] Other values | Floating-point, `char`, `string`, and other value spaces require an irrefutable catch-all after any literal cases. |
| r[flow.match.cover.reference] Reference | A subject of type `&T` or `&mut T` is covered as a subject of type `T`, since its patterns [read through it](13-values-and-references.md#matching-through-a-reference). |

1. r[flow.match.guard.coverage] A guarded arm contributes no coverage to exhaustiveness, even when its pattern would be irrefutable without the guard.
2. r[flow.match.guard.later-arm] A later unguarded arm must cover its values.
3. r[flow.match.catch-all.final] An unguarded irrefutable catch-all must be the final arm.
4. r[flow.match.catch-all.guarded] A guarded catch-all may be followed by other arms.
5. r[flow.match.duplicate.guarded] Duplicate patterns are permitted when earlier occurrences are guarded.
6. r[flow.match.duplicate.covered] An arm already covered by an earlier unguarded arm is unreachable.
7. r[flow.match.unreachable] Duplicate unguarded literals, duplicate fully covered variants, arms after an unguarded catch-all, and other statically provable unreachable arms are errors. Error: `unreachable-match-arm`.
8. r[flow.match.unreachable.arm] The `unreachable-match-arm` error is reported on the unreachable arm.
9. r[flow.match.limit] An implementation may limit the work of checking one match's coverage and reachability. The limit is implementation-defined.
10. r[flow.match.limit.error] A match whose check exceeds that limit is an error, reported on the match. Error: `match-too-complex`.

```text mixed lang/control-flow/match-expressions/nonexhaustive-match.hd|lang/control-flow/match-expressions/match-arm-after-catch-all.hd
enum Status:
    Ready
    Waiting

enum Flag:
    On(value: i32)
    Off

fn invalid(status: Status) -> string:
    match status:  # error: nonexhaustive-match
        Status.Ready => "ready"

fn choose(flag: Flag) -> i32:
    match flag:
        _ => 1
        Flag.Off => 0  # error: unreachable-match-arm
```

> **Why.** An unguarded irrefutable catch-all must be the final arm because
> every later arm would be unreachable.

### Catch-All And Variant Patterns

1. r[flow.match.catch-all] `_` and a bare binding identifier are catch-all patterns for the subject type.
2. r[flow.match.bare-variant] If a bare identifier resolves to a variant of the subject enum, it is an error rather than a new catch-all binding. Write `.Variant` or a qualified variant name. Error: `bare-variant-pattern`.
3. r[flow.match.bare-payload] An unqualified identifier followed by a payload list, such as `Some(value)` or `Ok(value)`, is also an error. Error: `bare-variant-pattern`.
4. r[flow.match.optional] An optional is matched like any other enum.
5. r[flow.match.optional.some] For a subject of type `T?`, `.Some(value)` matches only the present case and binds `value` as `T`.
6. r[flow.match.optional.none] `.None` matches only absence.
7. r[flow.match.optional.qualified] `Option.Some(value)` and `Option.None` are the qualified forms.
8. r[flow.match.optional.bare] A bare `value` binds the entire `T?`.
9. r[flow.match.optional.bare-variant] A bare `None` or `Some(value)` is an error. Error: `bare-variant-pattern`.
10. r[flow.match.optional.nested] Matching `T??` with `.Some(value)` removes only the outer layer, so `value` has type `T?`. `.Some(.Some(value))` reaches the inner value.
11. r[flow.match.optional.no-pattern] There is no optional-specific pattern: `value?` is not a pattern.
12. r[flow.match.contextual] A `.Variant` pattern whose expected subject or nested payload type is not an enum is an error, as for `.Some(value)` against an `i32` subject. Error: `missing-contextual-enum-type`.
13. r[flow.match.union] A union subject uses its positional `._k(payload)` cases as ordinary enum variants for payload checking, reachability, and exhaustiveness.
14. r[flow.match.self-pattern] `Self` names a type, so a bare `Self` is no binding. Thus `Self` alone as a pattern, in a `match` arm or a `let`, is an error. `Self.Variant` and `Self { ... }` are patterns as usual. Error: `type-used-as-value`.

```text mixed lang/control-flow/match-expressions/bare-some-call-pattern.hd|lang/control-flow/match-expressions/some-pattern-nonoptional.hd
fn value_or_zero(value: i32?) -> i32:
    match value:
        Some(number) => number  # error: bare-variant-pattern
        .None => 0

fn nonoptional(value: i32) -> i32:
    match value:
        .Some(present) => present  # error: missing-contextual-enum-type
        _ => 0
```

### Payload Patterns

Enum payload patterns use call-style parentheses. Positional patterns come
first, and `field=pattern` names a payload field:

```text fragment lang/data/matching-enums/enums.hd
match expr:
    Expr.Add(l, r) => l + r
    Expr.Sub(left=l, right=r) => l - r
    Expr.Scale(left, factor=2) => left * 2
```

1. r[flow.match.payload.parentheses] Enum payload patterns use call-style parentheses.
2. r[flow.match.payload.order] Positional patterns come first, and `field=pattern` names a payload field.
3. r[flow.match.payload.required] A pattern for a variant that carries a payload must list that payload, with one pattern per payload field.
4. r[flow.match.payload.arity] A bare variant pattern for such a variant, or a payload list of a different length, is an error. Error: `pattern-arity`.
5. r[flow.match.payload.unknown] A named pattern that names no payload field of the variant is an error. Error: `unknown-field`.
6. r[flow.match.payload.binding] A bare identifier in payload position binds a new arm-local name. It does not need to match the payload field's declaration name.
7. r[flow.match.payload.name-mismatch.lint] A positional bare binding equal to another payload field’s name in the same variant produces a lint finding. Warning: `variant-binding-name-mismatch`.
8. r[flow.match.payload.name-mismatch.example] For example, binding `else_value` in the `then_value` position emits `variant-binding-name-mismatch`.
9. r[flow.match.literal] A literal pattern requires an equal value.
10. r[flow.match.variant.shorthand] An enum variant pattern may use `.Variant` when its subject or enclosing payload position fixes one enum type; otherwise it uses the qualified `Enum.Variant` form.
11. r[flow.match.variant.shorthand-exhaustive] The shorthand has the same exhaustiveness rules as the qualified form.

```text mixed lang/control-flow/match-expressions/variant-pattern-missing-payload.hd|lang/control-flow/match-expressions/variant-pattern-unknown-field.hd
enum Flag:
    On(value: i32)
    Off

enum Choice:
    Pair(left: i32, right: i32)

fn choose(flag: Flag) -> i32:
    match flag:
        Flag.On => 1  # error: pattern-arity
        Flag.Off => 0

fn bad(choice: Choice) -> i32:
    match choice:
        Choice.Pair(missing=value, right=other) => value  # error: unknown-field
```

> **Note.** Use named patterns to make an intentional reorder explicit.

### Payload Bindings

1. r[flow.match.no-ownership-copied] Matching does not transfer ownership, except that an arm binding a value that is not copied moves it, as [`ref.move.pattern`](13-values-and-references.md#r-ref.move.pattern) states.
2. r[flow.match.bind.primitive] Primitive payloads bind by value.
3. r[flow.match.bind.generic] A payload declared with a generic parameter binds its substituted type.
4. r[flow.match.bind.tuple] Tuple pattern elements retain their declared types.
5. r[flow.match.literal-payload] A literal-constrained payload pattern such as `Expr.Scale(value, factor=2)` covers only that subset of the variant.
6. r[flow.match.literal-payload.rest] Another arm must therefore cover the remaining `Scale` values unless a later catch-all does.

```hd complete
enum Event:
    Click(x: i32, y: i32)
    Key(key: string)

fn describe(event: Event) -> string:
    match event:
        Event.Click(x, y) => "click at $x,$y"
        Event.Key(key) => "key $key"
```

### Nested And Data Patterns

A data pattern destructures a struct value by field:

```text fragment lang/control-flow/match-expressions/data-pattern-colon-labels.hd
match value:
    Shape.Dot(Point { x: 0, y }) => y
    Shape.Dot(Point { x: px, y: _ }) => px
    Shape.Line(start=Point { x: 0 }, end=_) => 0
    Shape.Line(start=_, end=_) => 1
```

1. r[flow.match.nested] Nested variant and tuple patterns are permitted by the grammar.
2. r[flow.match.data] Data destructuring patterns are also permitted.
3. r[flow.match.data.bind] `User { name }` binds the `name` field, and `User { name: alias }` binds it as `alias`.
4. r[flow.match.data.literal] `User { age: 18 }` matches only values with that field value.
5. r[flow.match.data.unlisted] Unlisted fields are ignored.
6. r[flow.match.data.label] As in a data expression, a field label inside the braces is followed by `:`. The `=` label belongs to payload patterns in parentheses.
7. r[flow.match.data.fields] Listed fields must be distinct and exist on the named struct type.
8. r[flow.match.data.fields.unknown] A listed field that the struct type does not declare is an error. Error: `unknown-field`.
9. r[flow.match.data.fields.duplicate] A field listed twice is an error, in a data pattern and in an enum payload pattern alike. In `.Rect(w, w=1)` the positional pattern and `w=` both name the payload field `w`. Error: `duplicate-pattern-field`.
10. r[flow.match.data.public] A cross-module pattern may name only public fields.
11. r[flow.match.data.empty] An empty data pattern is irrefutable for that struct type.
12. r[flow.match.data.nominal] A named data pattern must match the subject's nominal type. It does not structurally match a different struct type with the same fields.
13. r[flow.match.data.bind-primitive] Primitive fields bind by value.
14. r[flow.match.data.generic] A generic field declared `field: P` binds as substituted `P`.
15. r[flow.match.tuple.arity] A tuple pattern without a spread pattern needs a tuple of the same arity. This applies in a `match` arm, a `let`, and a `for` loop or comprehension clause alike. Against any other value it is an error. Error: `type-mismatch`.

```text mixed lang/control-flow/match-expressions/data-pattern-unknown-field.hd|lang/control-flow/match-expressions/duplicate-pattern-field.hd
struct User:
    name: string
    age: i32

fn read(user: User) -> i32:
    match user:
        User { missing } => 1  # error: unknown-field

fn invalid(user: User) -> string:
    match user:
        User { name, name: alias } => alias  # error: duplicate-pattern-field
```

### Spread Patterns

A [spread pattern](02-grammar.md#r-grammar.pattern.tuple-spread) ends a
tuple pattern and binds the [rest element](04-type-system.md#rest-elements)
of a tuple to its list:

```text complete lang/control-flow/match-expressions/spread-patterns/spread-pattern.hd
fn total(t: (usize, usize, List[i32]...)) -> usize:
    let (a, b, xs...) = t
    a + b + xs.len()

fn lengths(rows: List[(string, List[i32]...)]) -> List[usize]:
    [for (_, xs...) in rows => xs.len()]

fn describe(t: (i32, List[i32]...)) -> string:
    match t:
        (0, _...) => "zero"
        (n, xs...) => "$n and ${xs.len()} more"
```

1. r[flow.match.spread.rest] A tuple pattern that ends in a spread pattern matches a tuple type with a rest element `List[T]...`. Its other subpatterns match the fixed elements one each, in order.
2. r[flow.match.spread.bind] The spread pattern `xs...` binds `xs` to the rest element's `List[T]`, so `xs` above is a `List[i32]`. The spread pattern `_...` binds nothing.
3. r[flow.match.spread.arity] The subpatterns before a spread pattern must be as many as the type's fixed elements. Error: `type-mismatch`.
4. r[flow.match.spread.fixed-tuple] A spread pattern against a tuple type without a rest element, or against any other type, is an error. Error: `type-mismatch`.
5. r[flow.match.spread.required] A tuple pattern without a spread pattern against a tuple type with a rest element is an error. Error: `type-mismatch`.
6. r[flow.match.spread.cover] A spread pattern covers every list, so a tuple pattern that ends in one is irrefutable when its other subpatterns are.

```text mixed lang/control-flow/match-expressions/spread-patterns/spread-pattern-fixed-tuple.hd|lang/control-flow/match-expressions/spread-patterns/spread-pattern-required.hd|lang/control-flow/match-expressions/spread-patterns/spread-pattern-arity.hd
fn fixed(pair: (i32, i32)) -> i32:
    let (first, rest...) = pair  # error: type-mismatch
    first

fn plain(t: (i32, List[i32]...)) -> i32:
    let (first, rest) = t  # error: type-mismatch
    first

fn short(t: (i32, i32, List[i32]...)) -> i32:
    let (first, rest...) = t  # error: type-mismatch
    first
```

> **Note.** A spread pattern stands wherever a tuple pattern does: in a
> `let`, a `for` loop or comprehension clause, and a `match` arm. There
> are no list patterns, so there is no `[a, rest...]` form.

> **Why.** The pattern mirrors the type `(i32, i32, List[i32]...)` and
> the expression `(a, b, xs...)`, so a rest tuple is built and taken apart
> in one shape.

### Unit Pattern

The unit pattern `()` matches the unit value, so a void success is matched
as it is built:

```text complete lang/control-flow/match-expressions/unit-pattern/unit-pattern-void-success.hd
fn save(ready: bool) -> Result[void, string]:
    if ready:
        return .Ok(())
    .Err("not ready")

fn report(ready: bool) -> string:
    match save(ready):
        .Ok(()) => "saved"
        .Err(message) => message
```

1. r[flow.match.unit] The [unit pattern](02-grammar.md#r-grammar.pattern.unit) `()` matches the unit value `()`, the one value of `void`.
2. r[flow.match.unit.irrefutable] It is irrefutable for `void`, so `.Ok(())` covers every success of a `Result[void, E]`.
3. r[flow.match.unit.binds] It binds no name.
4. r[flow.match.unit.type] A unit pattern against a value whose type is not `void` is an error. Error: `type-mismatch`.

```text mixed lang/control-flow/match-expressions/unit-pattern/unit-pattern-non-void.hd
fn read() -> Result[i32, string]:
    .Ok(1)

fn report() -> i32:
    match read():
        .Ok(()) => 0  # error: type-mismatch
        .Err(_) => 1
```

> **Why.** Rust and Swift match `()` with `()`. Construction and matching
> then read alike, and `.Ok(())` needs no `_` that hides what it matches.

### Range Patterns

A [range pattern](02-grammar.md#r-grammar.pattern.range) matches the
integers that the range of the same form holds:

```text complete lang/control-flow/match-expressions/range-patterns/range-pattern-coverage.hd|lang/control-flow/match-expressions/range-patterns/range-pattern-run.hd
fn bucket(n: u8) -> string:
    match n:
        0 => "zero"
        1..10 => "small"
        10..=99 => "medium"
        100.. => "large"

fn sign(n: i8) -> i32:
    match n:
        ..=-1 => -1
        0 => 0
        1.. => 1
```

| Rule | Pattern | Matches |
| --- | --- | --- |
| r[flow.match.range.half-open] Half-open | `a..b` | the integers from `a` up to, not including, `b` |
| r[flow.match.range.inclusive] Inclusive | `a..=b` | the integers from `a` through `b` |
| r[flow.match.range.from] From | `a..` | the integers from `a` through the type's largest value |
| r[flow.match.range.to-inclusive] To inclusive | `..=b` | the integers from the type's smallest value through `b` |
| r[flow.match.range.to] To | `..b` | the integers from the type's smallest value up to, not including, `b` |

1. r[flow.match.range.subject] A range pattern's subject must have an integer type. A range pattern against any other type is an error. Error: `type-mismatch`.
2. r[flow.match.range.bound-type] Each bound is checked with the subject's type as its expected type, so a bound outside that type is an error. Error: `integer-literal-range`.
3. r[flow.match.range.no-bind] A range pattern binds no name and builds no range value.
4. r[flow.match.range.cover] A range pattern covers exactly the values it matches, by [`flow.match.cover.integer`](#r-flow.match.cover.integer), so `..=-1`, `0`, and `1..` cover `i8`.
5. r[flow.match.range.empty] A range pattern that matches no value, as `5..5` or `3..=1`, is an unreachable arm. Error: `unreachable-match-arm`.
6. r[flow.match.range.covered] An arm whose every value earlier unguarded arms cover is unreachable, by [`flow.match.duplicate.covered`](#r-flow.match.duplicate.covered). Error: `unreachable-match-arm`.
7. r[flow.match.range.overlap] Arms that overlap only in part are not an error, and the first matching arm is selected.

```text mixed lang/control-flow/match-expressions/range-patterns/range-pattern-non-integer.hd|lang/control-flow/match-expressions/range-patterns/range-pattern-bound-range.hd|lang/control-flow/match-expressions/exhaustiveness/range-pattern-nonexhaustive.hd|lang/control-flow/match-expressions/range-patterns/range-pattern-covered.hd
fn invalid(name: string) -> string:
    match name:
        0..=9 => "digit"  # error: type-mismatch
        _ => "other"

fn too_wide(n: u8) -> string:
    match n:
        0..=300 => "byte"  # error: integer-literal-range

fn missing(n: u8) -> string:
    match n:  # error: nonexhaustive-match
        0..=127 => "low"
        129.. => "high"

fn covered(n: i32) -> string:
    match n:
        0..=9 => "digit"
        3..5 => "never"  # error: unreachable-match-arm
        _ => "other"
```

> **Note.** A pattern names no constant, so each bound is a literal.

> **Why.** An integer type is a finite range of values, so ranges can
> cover it without a catch-all, as Rust's checker does.

## Let Patterns

A `let` pattern matches its initializer as a `match` arm's pattern would,
and a let-else block handles the values it does not match:

```text complete lang/control-flow/let-patterns/let-pattern-read.hd
struct Point:
    x: i32
    y: i32

fn find(id: i32) -> Point?:
    if id == 0: .Some(Point { x: 1, y: 2 }) else: .None

fn read(id: i32) -> i32:
    let .Some(point) = find(id) else: return 0
    let Point { x, y } = point
    x + y
```

1. r[flow.let.match] A `let` pattern matches the initializer's value under the pattern rules of [Match Expressions](#match-expressions), as one unguarded arm would.
2. r[flow.let.bind] Its names bind as that arm's names would, as [Payload Bindings](#payload-bindings) and [Nested And Data Patterns](#nested-and-data-patterns) state.
3. r[flow.let.irrefutable] A pattern is **irrefutable** when it alone covers the initializer's type, under the coverage rules of [Exhaustiveness](#exhaustiveness). Any other pattern is **refutable**.
4. r[flow.let.irrefutable.no-else] A `let` with an irrefutable pattern needs no `else`.
5. r[flow.let.refutable.else] A `let` with a refutable pattern, such as a literal, an enum variant, or `.Some(v)`, must have an `else` block. A refutable pattern without one is an error. Error: `refutable-let-pattern`.
6. r[flow.let.else.order] A let-else evaluates its initializer once. When the pattern matches, it binds the names; otherwise the `else` block runs.
7. r[flow.let.else.diverge] The `else` block must diverge: control never reaches its end.
8. r[flow.let.else.diverge.forms] A block diverges when its final statement has type `never`, such as `return`, `break`, `continue`, or a call to `panic`. It also diverges when the final statement is an `if` or `match` whose every branch diverges.
9. r[flow.let.else.falls-through] An `else` block that may complete normally is an error. Error: `let-else-falls-through`.
10. r[flow.let.else.unreachable] An `else` block after an irrefutable pattern could never run, so it is an error. Error: `unreachable-match-arm`.

```text mixed lang/control-flow/let-patterns/let-refutable-without-else.hd|lang/control-flow/let-patterns/let-else-falls-through.hd|lang/control-flow/match-expressions/nested-and-data-patterns/tuple-binding-arity.hd|lang/control-flow/let-patterns/let-else-irrefutable.hd
fn find(id: i32) -> i32?:
    if id == 0: .Some(7) else: .None

fn missing_else(id: i32) -> i32:
    let .Some(value) = find(id)  # error: refutable-let-pattern
    value

fn falls_through(id: i32) -> i32:
    let .Some(value) = find(id) else:  # error: let-else-falls-through
        println("missing")
    value

fn arity() -> i32:
    let (first, second) = (1, 2, 3)  # error: type-mismatch
    first

fn always(pair: (i32, i32)) -> i32:
    let (low, high) = pair else: return 0  # error: unreachable-match-arm
    low + high
```

> **Why.** An `else` block that fell through would reach code that reads
> names the pattern never bound. Rust's let-else and Swift's `guard let`
> require the same divergence.
> An `else` that can never run tells the reader the pattern may fail. That
> is false, so it is rejected as an unreachable arm would be.

See also: [Let-Else Statements](02-grammar.md#let-else-statements), and
[Let-Else Scope](03-names-and-scopes.md#let-else-scope) for where the
names are visible.

## Return

`return` completes the nearest enclosing named function or closure.

1. r[flow.return.value] `return expression` immediately completes the nearest enclosing named function or closure with that value.
2. r[flow.return.type] The value must be assignable to the declared or inferred return type.
3. r[flow.return.bare] Bare `return` is valid only for a `void`-returning function or closure.
4. r[flow.return.outside] `return` outside a named function or closure is a compile-time error. Error: `return-outside-function`.
5. r[flow.return.script-only] A module script is not an implicit return target.
6. r[flow.return.fallthrough] Falling through a function body evaluates its final expression as the return value.
7. r[flow.return.void-drops] A function whose result type is `void` may fall through after any statement, and drops the value of a final expression by [`fn.body.void-drops`](07-functions.md#r-fn.body.void-drops).
8. r[flow.return.callback] Inside a trailing callback block, `return` completes the generated callback, not the function containing the call.
9. r[flow.return.non-local] hd-lang has no non-local return from a closure.

```text mixed lang/control-flow/return/top-level-return.hd
return 1  # error: return-outside-function
```

## Cleanup Registration

Using bindings and auto-closing calls register cleanup suites on executing
lexical blocks.

### Registration And Order

1. r[flow.cleanup.run] Registered cleanup suites run once in last-in, first-out order when their block exits normally, through `return`, `break`, or `continue`, or because postfix `?` propagates.
2. r[flow.cleanup.loop] Each loop iteration has its own body block, so its registered cleanup suites run before the next iteration begins.
3. r[flow.cleanup.result-saved] A value-producing block evaluates and saves its result before running its registered cleanup suites.
4. r[flow.cleanup.operands] Likewise, a `return` or `break` operand and a value being propagated by `?` are evaluated before cleanup begins.

```text complete lang/control-flow/using-bindings/using-dispose-order.hd
use std.ops.Disposable

struct Mark:
    log: *mut List[string]
    label: string

impl Disposable for Mark:
    fn dispose(&mut self) -> void:
        self.log.push(self.label)

fn work(log: *mut List[string]) -> void:
    using first = Mark { log: log, label: "first" }
    using second = Mark { log: log, label: "second" }
    log.push("work")  # work, then second, then first
```

### Cleanup Scopes

1. r[flow.cleanup.scopes] Cleanup scopes are function and closure bodies, loop bodies, each selected `if` or `else` suite, and match arms. Provider scopes and trailing callback blocks, including test bodies, are cleanup scopes too.
2. r[flow.cleanup.not-scopes] Module top level and declaration bodies that do not execute are not cleanup scopes.
3. r[flow.cleanup.outside] Cleanup registration at module top level is an error. Error: `cleanup-outside-scope`.

```text mixed lang/control-flow/using-bindings/top-level-using.hd
using lock = Lock { name: "a" }  # error: cleanup-outside-scope
```

### Panics

```hd complete
use std.ops.Disposable

struct Flag:
    closed: *mut bool

impl Disposable for Flag:
    fn dispose(&mut self) -> void:
        *self.closed = true

fn fail(closed: *mut bool) -> void:
    using flag = Flag { closed: closed }
    panic("stop")  # the flag stays unchanged
```

1. r[flow.cleanup.panic] A runtime panic does not run pending cleanup suites.
2. r[flow.cleanup.cleanup-panic] If a cleanup suite itself panics, the instance is poisoned and no remaining cleanup suite is guaranteed to run.

> **Why.** Core hd-lang has no panic unwinding.

## Using Bindings

A **`using` binding** releases synchronously at scope exit. A **`using!`
binding** may suspend while it releases:

```text complete lang/control-flow/using-bindings/using-sync-and-async-order.hd|lang/control-flow/using-bindings/using-transfer.hd|lang/control-flow/using-bindings/using-dispose-order.hd
use std.ops.{AsyncDisposable, Disposable}

struct Lock:
    held: *mut List[string]

impl Disposable for Lock:
    fn dispose(&mut self) -> void:
        self.held.push("released lock")

struct Socket:
    closing: Suspend[void]

impl AsyncDisposable for Socket:
    fn dispose!(&mut self) -> void:
        let mut closing = self.closing
        closing!()

fn ordinary(held: *mut List[string]) -> void:
    using lock = Lock { held: held }

fn network!(socket: Socket) -> void:
    using! open = socket
```

### Disposal Protocols

```text complete lang/control-flow/using-bindings/using-transfer.hd
pub trait Disposable[$ R = $()]:
    fn dispose(&mut self) -> void $ R

pub trait AsyncDisposable[$ R = $()]:
    fn dispose!(&mut self) -> void $ R
```

1. r[flow.using.protocols.rows] `std.ops` declares the two traits above, each with one requirement-row parameter. Code imports a trait to name it; `using` and `using!` need no import.
2. r[flow.using.protocol.default-row] Each protocol's row parameter defaults to `$()`. An implementation or trait use that omits it therefore has requirement-free cleanup, preserving the unparameterized spelling.
3. r[flow.using.disposable.row] `Disposable[$R].dispose` changes the value in place, cannot suspend, and requires `$R`.
4. r[flow.using.async-disposable.row] `AsyncDisposable[$R].dispose!` changes the value in place, may suspend, and requires `$R`.
5. r[flow.using.best-effort.v2] Both disposal methods return `void`, so a release that fails reports nothing. A type whose release can fail offers a separate method that returns a `Result`, which code calls before the scope ends.

### Binding And Registration

1. r[flow.using.forms.split] `using name = expression`, `using name: T = expression`, `using! name = expression`, and `using! name: T = expression` bind `name` to the value of `expression` for the rest of the suite.
2. r[flow.using.binding.v2] A `using` or `using!` binding is not reassignable. Error: `non-reassignable-binding`.
3. r[flow.using.protocol.required-row] A `using` binding's type must implement `Disposable[$R]` for some row `$R`; a `using!` binding's type must implement `AsyncDisposable[$R]` for some row `$R`. A type may implement both protocols: the binding spelling selects one, with no inferred priority. For a binding of `&mut T`, `T` must implement the selected protocol instead, or, for `&mut dyn Tr`, `Tr` must have it as a supertrait. Error: `unsatisfied-trait-bound`.
4. r[flow.using.cleanup-row.check] The selected implementation fixes `$R`. Its disposal call is checked at the `using` or `using!` statement as a direct call would be. The active requirement scope must supply every key of `$R`. Error: `missing-requirement`.
5. r[flow.using.access.v2] The binding has its annotation's type, or else its initializer's type.
6. r[flow.using.place.v2] A binding that holds its value is the place that the selected disposal method changes. The registered call takes the binding's address, as a `&mut self` call on a `let mut` binding does. No other `&mut self` call may change the binding. Error: `not-writable`.
7. r[flow.using.reference.v2] A binding of `&mut T` disposes the value it refers to. The registered call passes the reference, so every other reference to that value sees it disposed. A trait value reference `&mut dyn Tr` disposes through its trait value, by [`trait.dyn.ref.member`](09-traits.md#r-trait.dyn.ref.member).
8. r[flow.using.reference.read-only.v2] A binding of `&T` or `&dyn Tr` is an error, since both disposal protocols change the value. Error: `not-writable`.
9. r[flow.using.register.split] Once the initializer is evaluated and bound, `using` registers a cleanup suite that calls `name.dispose()`; `using!` registers one that calls `name.dispose!()`.
10. r[flow.using.dispose.v2] That suite runs by the rules of [Registration And Order](#registration-and-order). So a value is disposed when its block exits normally, through `return`, `break`, or `continue`, or because postfix `?` propagates.
11. r[flow.using.order.v2] Synchronous and asynchronous disposes of one block run in one last-in, first-out order.
12. r[flow.using.loop.v2] Each loop iteration disposes the values that its body bound with `using` or `using!` before the next iteration begins.
13. r[flow.using.unbound.v2] A statement whose initializer does not complete, because it propagates with `?` or panics, registers nothing.
14. r[flow.using.scopes.v2] A `using` or `using!` binding follows the [Cleanup Scopes](#cleanup-scopes) rules, so one at module top level is an error. Error: `cleanup-outside-scope`.
15. r[flow.using.async.driver] The registered call of `using!` is a bang call written at that statement, so `using!` outside a driver context is an error. `using` is accepted in ordinary and suspending functions. Error: `bang-call-outside-suspension`.
16. r[flow.using.async.suite-suspends] A `using!` dispose suite may suspend, and the scope exit goes on once `dispose!` returns. A `using` dispose suite runs inline.
17. r[flow.using.async.not-forbidden] An asynchronous dispose suite is not a forbidden context of [`req.drive.block-on.indirect`](11-requirements-and-suspension.md#r-req.drive.block-on.indirect).
18. r[flow.using.panic.v2] A runtime panic does not run pending synchronous or asynchronous disposes, as [`flow.cleanup.panic`](#r-flow.cleanup.panic) says of cleanup suites.
19. r[flow.using.cancel.v2] Cancellation unwinds a task as any exit does: its registered synchronous and asynchronous disposes run in last-in, first-out order.
20. r[flow.using.async.cancel.shielded] An asynchronous `dispose!` is shielded from the cancellation, and it takes no cancellation of its own. So each dispose runs to its end, unless it is cut short as the next rule says.
21. r[flow.using.async.cancel.cut-short] Only [`abandon()`](11-requirements-and-suspension.md#abandoning) and an await of a suspension cancelled elsewhere cut an asynchronous dispose short, by [`req.abandon.dispose`](11-requirements-and-suspension.md#r-req.abandon.dispose) and [`req.abandon.dependency`](11-requirements-and-suspension.md#r-req.abandon.dependency).
22. r[flow.using.async.cancel.wait] The cancellation of a task completes only once its asynchronous disposes have. A suspension whose cancellation reaches a child waits for the child's asynchronous disposes before it runs its own cleanups.

```text mixed lang/control-flow/using-bindings/using-reassigned.hd|lang/control-flow/using-bindings/using-not-disposable.hd|lang/control-flow/using-bindings/using-read-only-reference.hd|lang/control-flow/using-bindings/using-outside-bang-function.hd
use std.ops.{AsyncDisposable, Disposable}

struct Lock:
    name: string

impl Disposable for Lock:
    fn dispose(&mut self) -> void:
        pass

struct Session:
    id: i32

impl AsyncDisposable for Session:
    fn dispose!(&mut self) -> void:
        pass

fn swap() -> void:
    using lock = Lock { name: "a" }
    lock = Lock { name: "b" }  # error: non-reassignable-binding

fn wrong(note: string) -> void:
    using copy = note  # error: unsatisfied-trait-bound

fn plain(id: i32) -> void:
    using! session = Session { id: id }  # error: bang-call-outside-suspension
```

> **Why.** This follows C#'s `IDisposable` / `IAsyncDisposable` split while
> spelling suspension with hd's `!`. Ordinary cleanup needs no driver, and a
> reader can see at the binding whether scope exit may suspend.

> **Note.** `cancel!()` on a stored suspension waits for a `dispose!`
> that suspends, by
> [`req.cancel.wait`](11-requirements-and-suspension.md#r-req.cancel.wait).
> A cancel that arrives during a dispose takes it over, by
> [`req.cancel.takeover`](11-requirements-and-suspension.md#r-req.cancel.takeover).
> `abandon()` stops a waiting dispose instead, and a handle the dispose owns
> needs its own cleanup registration. Neither binding stops an alias of the
> value from outliving its scope.

## Auto-Closing Calls

An auto-closing function makes registration visible on the producer instead
of requiring `using` at every call:

```text complete lang/control-flow/auto-closing-calls/auto-closing-lifo.hd
use std.ops.{AutoClosing, Disposable}

struct Guard:
    log: *mut List[string]

impl Disposable for Guard:
    fn dispose(&mut self) -> void:
        self.log.push("closed")

impl AutoClosing for Guard:
    pass

@auto_closing
fn guard(log: *mut List[string]) -> Guard:
    Guard { log: log }

fn work(log: *mut List[string]) -> void:
    guard(log)  # registered here; dispose runs when work returns
```

### Marker And Protocol

For the `Guard` above, the marker accompanies the `Disposable` implementation.

```text fragment lang/control-flow/auto-closing-calls/auto-closing-lifo.hd
impl AutoClosing for Guard:
    pass
```

1. r[flow.auto-closing.marker] `std.ops` declares the compiler-known marker trait `AutoClosing`. Code imports the trait to name it in an implementation.
2. r[flow.auto-closing.protocol] An `AutoClosing` implementation refines either `Disposable[$R]` or `AsyncDisposable[$R]` for some row `$R`. The target must implement the refined protocol. Error: `missing-supertrait-implementation`.
3. r[flow.auto-closing.only-registration] An `AutoClosing` value exists only to be registered for cleanup; it cannot remain unregistered.

### Call And Registration

```hd complete
use std.ops.{AutoClosing, Disposable}

struct Entry:
    id: i32
    log: *mut List[i32]

impl Disposable for Entry:
    fn dispose(&mut self) -> void:
        self.log.push(self.id)

impl AutoClosing for Entry:
    pass

@auto_closing
fn record(id: i32, log: *mut List[i32]) -> Entry:
    Entry { id: id, log: log }

fn work(log: *mut List[i32]) -> void:
    record(1, log)
    record(2, log)  # appends 2 before 1
```

1. r[flow.auto-closing.statement] A direct call of an `@auto_closing` function is valid as an expression statement. The call evaluates its result into an unnameable local and immediately registers that local through its `AutoClosing` disposal protocol.
2. r[flow.auto-closing.order] That registration shares one cleanup stack with `using`, `using!`, and other auto-closing calls, in last-in, first-out order.
3. r[flow.auto-closing.cleanup] The registered entry follows the selected protocol's `using` or `using!` rules for requirements, suspension, scope exit, cancellation, and panic.
4. r[flow.auto-closing.uncompleted] A call that does not produce its result, because it propagates with `?` or panics, registers nothing.
5. r[flow.auto-closing.scope] A statement call at module top level is an error, because module top level is not a cleanup scope. Error: `cleanup-outside-scope`.

### Registered-Only Values

1. r[flow.auto-closing.call-value] Using an `@auto_closing` call as a value is an error. Error: `unregistered-auto-closing`.
2. r[flow.auto-closing.binding] Binding an `AutoClosing` value with `:=` or `let` is an error. Error: `unregistered-auto-closing`.
3. r[flow.auto-closing.storage] Storing an `AutoClosing` value in another binding, field, variant payload, newtype, or collection is an error. Error: `unregistered-auto-closing`.
4. r[flow.auto-closing.return] Returning an `AutoClosing` value from a function without `@auto_closing` is an error. Error: `unregistered-auto-closing`.

```text mixed lang/control-flow/auto-closing-calls/auto-closing-call-as-value.hd
use std.ops.{AutoClosing, Disposable}

struct Guard:
    label: string

impl Disposable for Guard:
    fn dispose(&mut self) -> void:
        pass

impl AutoClosing for Guard:
    pass

@auto_closing
fn guard() -> Guard:
    Guard { label: "temporary" }

fn invalid() -> void:
    kept := guard()  # error: unregistered-auto-closing
```

> **Why.** The marker is an explicit promise that a value is useful only as
> registered cleanup. Requiring statement position prevents a guard from
> silently remaining live without a cleanup entry.

## Unreachable Code

This section defines unreachable statements.

1. r[flow.unreachable.def] Statements following an unconditional `return`, `break`, or `continue` in the same suite are unreachable.
2. r[flow.unreachable.infinite-loop] Statements following an infinite loop that no `break` targets, in the same suite, are unreachable.
3. r[flow.unreachable.lint] Unreachable code produces a lint finding without changing program validity. Warning: `unreachable-code`.
4. r[flow.unreachable.checked] Unreachable code is still parsed and type-checked.
5. r[flow.unreachable.policy] Tooling may provide a package policy that promotes this warning to an error without changing language semantics.

```text mixed cli/lint-flow-advice/src/main.hd
fn accept(port: i32) -> void:
    pass

fn serve(port: i32) -> void:
    while true:
        accept(port)
    println("server stopped")  # warning: unreachable-code
```

## Runtime Panics

This section defines runtime panics.

1. r[flow.panic.def] A runtime panic is an abrupt, unrecoverable failure of the current program instance.
2. r[flow.panic.not-result] It is distinct from a recoverable `Result` error and is not catchable by core hd-lang source code.
3. r[flow.panic.sources] Integer overflow, division errors, invalid shifts, out-of-bounds indexing, and invalidated built-in iterators panic when their owning chapters require a checked runtime failure. Integer overflow and invalid shifts panic in a debug or test build only. Exhausting the call stack, the heap, or a time limit also panics, by the rules below.
4. r[flow.panic.stack-exhausted] Exhausting the call stack panics. The report gives a source location when one is available, as [`flow.panic.report`](#r-flow.panic.report) says. Panic: `stack-exhausted`.
5. r[flow.panic.heap-exhausted] An allocation that the heap cannot satisfy, within any heap limit the host sets, panics. Panic: `heap-exhausted`.
6. r[flow.panic.time-limit] A program instance that runs past a time limit the host sets panics. Panic: `time-limit`.

```hd complete
fn demo(a: i32, b: i32) -> i32:
    a / b   # b == 0 panics with integer-division-by-zero
```

### Panic Behavior

1. r[flow.panic.stop] When a panic occurs, ordinary evaluation stops immediately.
2. r[flow.panic.nothing-runs] No enclosing `else` suite, remaining expression, or caller statement executes.
3. r[flow.panic.runtime-cleanup] Runtime and library mechanisms may observe the complete exit and perform mandatory runtime cleanup.
4. r[flow.panic.no-handler] Core source has no panic handler or unwinding construct.
5. r[flow.panic.report] The runtime must report at least a stable failure category and source location when one is available.
6. r[flow.panic.encoding] Its Wasm trap, host error, and diagnostic encoding are ABI details.
7. r[flow.panic.report.fallback] When an operation that panics with `integer-overflow` has a type from the [`usize` default](04-type-system.md#r-types.literal.local.default), the report must say so. The category stays `integer-overflow`.
8. r[flow.panic.report.fallback.fix] That report must suggest a signed literal or a type annotation, and should name the binding whose type fell back when the operation reads one.

```hd complete
fn must(n: i32) -> i32:
    if n < 0: panic("negative")
    n
```

> **Note.** The report text is not normative. For `let balance = 100`
> followed by `balance = balance - 150`, one such message is
> "`balance` fell back to `usize` (no signed literal); write `+100` or
> `let balance: i32 = 100`".

### Program Instances

1. r[flow.panic.instance] One program instance is the instantiated module graph and execution state that [Module Initialization](10-modules.md#module-initialization) defines.
2. r[flow.panic.poison] A panic poisons that instance: the host must not invoke it again and must discard it after reporting the failure.
3. r[flow.panic.isolation] Hosts that require invocation isolation create a separate instance per invocation.

```hd complete
tests:
    it("one case"):
        _ := +1
    it("another"):
        _ := +2   # a fresh program instance; nothing carries over
```

### Panic Categories

1. r[flow.panic.known-categories] The stable panic categories form a closed set. The list begins with `assertion-failed`, `borrow-conflict`, `durable-unsupported`, `explicit-panic`, `fact-evaluation-failed`, `heap-exhausted`, `host-contract`, `integer-overflow`, `integer-division-by-zero`, `invalid-shift`, and `index-out-of-bounds`. The remaining categories are `iterator-invalidated`, `stack-exhausted`, `structure-variant-mismatch`, `suspension-competing-driver`, `suspension-deadlock`, `suspension-forbidden-context`, `suspension-invalid-state`, `suspension-reentrant-poll`, `thread-stopped`, and `time-limit`.
2. r[flow.panic.explicit] The prelude function `panic(message: string) -> never` explicitly causes an `explicit-panic` failure.
3. r[flow.panic.never] A panic or other abrupt expression is valid in any value-producing arm without affecting the compatible result type of reachable normal arms.

```hd complete
fn must(n: i32) -> i32:
    if n < 0: panic("negative")
    n
```

> **Why.** `never` is assignable to every type.
