# Expressions

Status: language specification draft.

This chapter defines expressions, which compute values.

1. r[expr.static-type] Every expression has a static type.
2. r[expr.evaluated] Every expression is evaluated according to the order defined here and in the relevant feature chapter.

```hd complete
fn demo(x: i32) -> i32:
    x * 2 + 1
```

## Evaluation Order

This section defines the default order in which subexpressions are evaluated.

1. r[expr.order.left-to-right] Unless a construct states otherwise, subexpressions are evaluated from left to right and exactly once.
2. r[expr.order.applies] This rule applies to tuple and collection elements, struct fields, call arguments, operands, and indexing expressions.
3. r[expr.order.conditional] `&&`, `||`, `if`, `match`, loops, optional or result propagation with `?`, and comprehension filters evaluate conditionally as described below.
4. r[expr.order.reorder] A compiler may reorder only when it can prove that the program's observable behavior is unchanged.

```hd complete
fn demo() -> string:
    let mut log: List[string] = []
    fn mark(s: string) -> string:
        log.push(s)
        s
    _ := "${mark("a")}${mark("b")}"
    log.join(",")   # "a,b": left to right
```

## Expression Categories

This section defines value expressions and place expressions.

1. r[expr.category.value] A **value expression** produces a value.
2. r[expr.category.place] A **place expression** identifies a storage location and may be read or, when it is writable, assigned.

```hd complete
fn demo() -> void:
    let x = +1   # x is a place expression; x * 2 is a value expression
    _ := x * 2
```

### Places

The core place expressions are locals, fields, index operations, and
calls through a callable value that accepts a store:

1. r[expr.place.local] A reassignable local introduced by `let` is a core place expression.
2. r[expr.place.index] An index operation whose receiver and indexing protocol expose mutable storage is a core place expression.
3. r[expr.place.receiver] The receiver of a field or index place may be any expression of a writable reference type, `*mut T` or `&mut T`. This includes a call that returns a `*mut T`.
4. r[expr.place.call-update] A call is a place only when its callee's type implements `Update`, as [Callable Values](#callable-values) defines.
5. r[expr.place.value-forms] `:=` bindings, literals, other calls, arithmetic, and temporary values are not places.
6. r[expr.place.tuple-field] A tuple element selection such as `pair._0` is a place, as a struct field is. It is writable when the tuple is in a writable place, as [Writable Places](04-type-system.md#writable-places) defines.
7. r[expr.place.enum-shared-field] A shared enum field such as `status.phrase` is a read-only place: enum values never change once built. `&` and a `&self` receiver refer to the variant's shared data itself, as [`data.shared.no-place`](08-data-and-enums.md#r-data.shared.no-place) defines.
8. r[expr.place.struct-field] A field of a struct value is a place when the struct is in a writable place, as [Writable Places](04-type-system.md#writable-places) defines.
9. r[expr.place.deref] `*r` with a writable reference `r`, `*mut` or `&mut`, is a place. So is a field read through one, such as `r.x`, as [Writing Through A Reference](13-values-and-references.md#writing-through-a-reference) defines.

```hd complete
fn demo() -> void:
    let x = +1
    x = x + 1   # x is a place: a reassignable local
```

### Assignment

1. r[expr.assign.statement] Assignment is a statement and requires a writable place on its left side.
2. r[expr.assign.target] Assigning to an expression that is not a place is an error. Error: `invalid-assignment-target`.
3. r[expr.assign.order] Assignment to one place evaluates the place before the right-hand side, then performs one store.
4. r[expr.assign.order.local] A local place requires no subexpression evaluation.
5. r[expr.assign.order.field] A field assignment evaluates its receiver, then the right-hand expression.
6. r[expr.assign.order.index] An indexed assignment evaluates the receiver, the index, and the right-hand expression in that order.
7. r[expr.assign.order.call] An assignment through a call evaluates the callee, then the right-hand expression.
8. r[expr.assign.abrupt] If any step completes abruptly, no store occurs.

```text mixed lang/expressions/expression-categories/assignment-to-non-place.hd
fn invalid() -> i32:
    let count = +0
    count + 1 = 2  # error: invalid-assignment-target
    count
```

#### Tuple Assignment

A **tuple assignment** `(p, q) = e` stores the elements of a tuple in
several places in one statement:

```hd complete lang/expressions/expression-categories/tuple-assignment-places.hd
fn swap(xs: &mut List[string], i: usize, j: usize) -> void:
    (xs[i], xs[j]) = (xs[j], xs[i])

fn halves(total: i32) -> (i32, i32):
    let low = 0
    let high = 0
    (low, (_, high)) = (total / 2, (total, total - total / 2))
    (low, high)
```

1. r[expr.assign.tuple.form] The left side of `=` may be a tuple expression whose elements are places, `_`, or tuples of the same form, nested to any depth.
2. r[expr.assign.tuple.leaf] Any other element is an error, reported on that element. Error: `invalid-assignment-target`.
3. r[expr.assign.tuple.type] The right side must be a tuple with one element for each element of the left side. Error: `type-mismatch`.
4. r[expr.assign.tuple.element] Each element must fit its place's type as the right side of an assignment to that place does. Error: `type-mismatch`.
5. r[expr.assign.tuple.order] A tuple assignment evaluates the whole right side first. It then assigns the elements to their places from left to right.
6. r[expr.assign.tuple.each] Each element's store `p = v` is an [assignment](#assignment): it evaluates `p`'s receiver and index, then stores and drops the old value. So a place sees the stores made before it.
7. r[expr.assign.tuple.skip] `_` stores nothing: its element is evaluated with the right side and dropped.
8. r[expr.assign.tuple.no-compound] A compound assignment takes no tuple on its left side. Error: `invalid-assignment-target`.

```text mixed lang/expressions/expression-categories/tuple-assignment-not-place.hd|lang/expressions/expression-categories/tuple-assignment-element-mismatch.hd|lang/expressions/expression-categories/tuple-assignment-arity.hd|lang/expressions/expression-categories/tuple-assignment-compound.hd
fn label() -> string: "x"

fn invalid() -> void:
    let count = 0
    let name = ""
    (count, label()) = (1, "y")  # error: invalid-assignment-target
    (count, name) = (1, 2)       # error: type-mismatch
    (count, name) = (1, "y", 2)  # error: type-mismatch
    (count, name) += (1, "y")    # error: invalid-assignment-target
```

> **Why.** This is Rust's destructuring assignment, which runs
> `(a, b) = e` as `let (x, y) = e; a = x; b = y`. Reading every value
> before the first store is what makes `(a, b) = (b, a)` swap, and each
> store stays an ordinary assignment, with no rule of its own.

#### Compound Assignment

A **compound assignment** `place op= value` combines an operator with a
store. For every type, `p op= e` means `p = p op e`:

```text complete lang/expressions/expression-categories/compound-assignment.hd|lang/expressions/expression-categories/compound-assignment-alias.hd
use std.ops.Add

type Meters(i64)

impl Add for Meters:
    type Out = Meters
    fn add(self, rhs: Meters) -> Meters:
        Meters(i64(self) + i64(rhs))

struct Tally:
    count: i64

fn record(tally: &mut Tally, hits: List[i64]) -> Meters:
    let log = ""
    let walked = Meters(0)
    for hit in hits:
        tally.count += hit
        walked += Meters(hit)
        log += "."
    walked
```

1. r[expr.assign.compound.form] Compound assignment is a statement, written with one of ten operators: `+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`, and `>>=`.
2. r[expr.assign.compound.no-others] There is no `**=`, `&&=`, or `||=`.
3. r[expr.assign.compound.place-form] The left side must have the form of a place. That is a name, a field selection, an index expression, or a call whose callee's type implements `Update`. Any other left side, such as a function call, is an error. Error: `invalid-assignment-target`.
4. r[expr.assign.compound.once] The receiver and index of the place are evaluated once, then the right-hand expression.
5. r[expr.assign.compound.meaning] For every type, `p op= e` means `p = p op e`: it reads the place, applies the operator to that value and `e`, and stores the result in the place.
6. r[expr.assign.compound.primitive] When the place and the right operand have primitive types, `p op= e` computes `p op e` by the built-in rules and stores the result in the place. The store follows the rules of `p = p op e`, so a name must be a reassignable local.
7. r[expr.assign.compound.operator] Otherwise the operator follows [Operator Traits](#operator-traits), so the place's type needs the operator's trait. Without a fitting implementation, the statement is an error. Error: `type-mismatch`.
8. r[expr.assign.compound.store-rules] The store follows the rules of assignment. So the place must be a reassignable local, a field of a writable place, or an index place that accepts a store. A call place also qualifies.
9. r[expr.assign.compound.index-place] A compound indexed assignment `r[k] op= e` reads and writes through the reference that `IndexMut.index_mut` returns. [Index Traits](#index-traits) applies equally to `List`, `Map` and other types. By [`expr.assign.compound.once`](#r-expr.assign.compound.once) the receiver, the index, and then `e` are evaluated before `index_mut` is called. Thus `e` may read the collection: `xs[i] += xs[j]` is valid. A receiver that is itself an index place calls its own `index_mut` after `e` too. The place's keys are evaluated left to right, then `e`, then each `index_mut` on the place's path. Thus `rows[i].cells[0] += rows[i].cells[1]` is valid.
10. r[expr.assign.compound.call-once] On a call place `v() op= e`, the callee `v` is evaluated once, then `e`.
11. r[expr.assign.compound.call-read-write] On a call place, the read is `v()` and the store is `v() = x`. So the callee's type needs both `Apply` and `Update`, as [Callable Values](#callable-values) defines.
12. r[expr.assign.compound.call-read-apply] A call place must also be readable through `Apply`. When the callee's type implements `Update` but not `Apply`, the read `v()` is an error, as in [`expr.call.apply.not-callable`](#r-expr.call.apply.not-callable). Error: `not-callable`.
13. r[expr.assign.compound.fresh-value] On a struct value, the store replaces the place's whole value with the operator's result. A copy made from the place before the store keeps the old value.
14. r[expr.assign.compound.no-assign-traits] `std.ops` declares no assign trait, and no operator changes a value in place.
15. r[expr.assign.compound.ref-read] A right side of type `&T` or `&mut T` reads its `T` by [`expr.op.ref-read`](#r-expr.op.ref-read), so `total += x` with `x: &i32` adds the value `x` refers to.
16. r[expr.assign.compound.ref-place] The place is not read through, so with `r: &mut i32`, `r += 1` applies `+` to the reference itself. That is an error; `*r += 1` changes the value. Error: `type-mismatch`.

```text mixed lang/expressions/expression-categories/compound-assign-readonly.hd|lang/expressions/expression-categories/compound-assign-data-no-operator.hd|lang/expressions/expression-categories/compound-assign-not-place.hd|lang/expressions/expression-categories/reference-operand-mut-compound-place.hd
struct Tally:
    count: i64

struct Score:
    points: i64

fn current() -> i64: 1

fn invalid(tally: &Tally, bonus: Score, count: &mut i64) -> void:
    let score = Score { points: 0 }
    tally.count += 1  # error: not-writable
    score += bonus    # error: type-mismatch
    current() += 1    # error: invalid-assignment-target
    let r = count
    r += 1            # error: type-mismatch
```

```text mixed lang/expressions/postfix-expressions/indexing/compound-assign-map-missing-key.hd|lang/expressions/postfix-expressions/indexing/compound-assign-map-run.hd
fn tally(counts: &mut Map[string, i32], word: string) -> void:
    counts[word] += 1  # panics with index-out-of-bounds when `word` is absent
```

> **Note.** A diagnostic that rejects `p op= e` may show `p = p op e` as a
> hint. That hint is not normative.

> **Why.** One meaning for every type means `+=` never changes a value in
> place: the place gets a new value. Accumulators and builders change
> themselves through ordinary methods, such as `sb.push(x)`.

See also: [Operator Traits](#operator-traits),
[Callable Values](#callable-values),
[Writable Places](04-type-system.md#writable-places).

## Primary Expressions

This section defines names, literals, and parenthesized, tuple, collection,
and data expressions, which build struct values.

### Names

This section defines identifier, qualified, and contextual variant names.

1. r[expr.name.identifier] An identifier expression evaluates the declaration or local binding selected by lexical name resolution.
2. r[expr.name.qualified] A qualified name selects a declaration or enum variant through a module or type namespace.
3. r[expr.name.qualified.private] A module path to a declaration that its module declares without `pub` is an error, as a use of it would be. Error: `private-import`.
4. r[expr.name.qualified.missing] A module path to a declaration that its module does not declare is an error, as a use of it would be. Error: `unknown-import`.
5. r[expr.name.contextual] `.Variant` selects a variant only when the expression has an expected type that fixes one nominal enum.
6. r[expr.name.contextual.rules] `.Variant` has the same construction and argument rules as `Enum.Variant`; a payload-bearing variant still requires a call.
7. r[expr.name.contextual.no-search] The compiler does not search all visible enums for a matching variant name.
8. r[expr.name.contextual.no-type] Without a unique expected enum type, `.Variant` is a type error. Error: `missing-contextual-enum-type`.
9. r[expr.name.union.contextual] For an expected union type, `._k` names its positional case `_k` under the same call rules as an enum variant.
10. r[expr.name.union.qualified] `Union._k` names a positional union constructor from its expected result type; name resolution does not search for a declaration named `Union`.
11. r[expr.name.union.function] `Union._k` without an argument clause is a function value only when its expected function result fixes the union type.
12. r[expr.name.union.no-result] If that result does not fix a union type, the constructor cannot be inferred. Error: `cannot-infer-type`.

```text mixed lang/expressions/primary-expressions/contextual-variant-without-type.hd
enum Status:
    Queued

fn invalid() -> void:
    status := .Queued  # error: missing-contextual-enum-type
    pass
```

```text error-fragment lang/expressions/primary-expressions/module-path-private-member.hd|lang/expressions/primary-expressions/module-path-missing-member.hd
use pkg.words

fn shout(word: string) -> string:
    words.squash(word)                # error: private-import

fn headline(titles: List[string]) -> string:
    words.join_wordz(titles, " ")     # error: unknown-import
```

> **Note.** A `std` module is no exception. A module path to a `std`
> declaration without `pub` is `private-import` by
> `expr.name.qualified.private`, as for a module of the package.

See also: [Enum Declarations](08-data-and-enums.md#enum-declarations),
[Union Construction And Matching](04-type-system.md#union-construction-and-matching),
[Use Forms](10-modules.md#use-forms), [Use Roots](10-modules.md#use-roots).

### Literals

1. r[expr.literal.defined] Boolean, integer, floating-point, string, and character literals are defined lexically in [Lexical Structure](01-lexical-structure.md) and typed in [Type System](04-type-system.md).
2. r[expr.literal.call] A suffixed literal or prefixed string is a call, as [Literal Suffixes](#literal-suffixes) specifies.
4. r[expr.literal.pass] `pass` is the no-op expression. It has type `void` and performs no operation.

```hd complete
use std.time.s

fn demo() -> void:
    _ := 5s   # a suffixed literal is a call of the suffix function s
```

#### String Interpolation

An interpreted string may embed expressions, which are written through the
`Display` trait ([Display Trait](09-traits.md#display-trait)). The canonical
declaration is:

```text fragment lang/traits/trait-implementations/display-trait/display-write-noncopy.hd
use std.text.StringBuilder

trait Display:
    fn to_string(&self) -> string

    fn write(&self, out: &mut StringBuilder) -> void:
        _ := out.push(self.to_string())
```

1. r[expr.interp.forms] Interpreted strings support `$name`, `$self`, and `${expression}` interpolation.
2. r[expr.interp.self] `"value: $self"` inside a method interpolates the receiver.
3. r[expr.interp.order] Embedded expressions are evaluated from left to right at the position of their segment.
4. r[expr.interp.display] Each embedded expression's type must implement the canonical `std.format.Display` trait.
5. r[expr.interp.builder.sized] A value interpolation gathers its pieces before allocating the result buffer, whose capacity must cover their combined byte length.
6. r[expr.interp.write.measured] Each segment uses its type's `Display.write` text; each override runs once and may have its output retained for assembly.
7. r[expr.interp.write.order] A segment's `write` runs after its expression is evaluated and before the next segment's expression.
8. r[expr.interp.builder.push] When the string is the one argument of `StringBuilder.push`, the receiver may serve as the string's builder. First evaluate every value other than names and field paths. Only then push the pieces and write the values directly to the receiver.
9. r[expr.interp.display.ref] `Display.write` takes the value by reference, so `"$x"` calls `Display::write(&x, out)`. An embedded expression that is a place, a list element or a map value included, passes its address, as a `&self` receiver does by [`fn.method.auto-address`](07-functions.md#r-fn.method.auto-address). Any other expression is held in a new local that the call refers to. So interpolation never moves its values.
10. r[expr.interp.no-display] An embedded expression whose type does not implement `Display` is an error. Error: `unsatisfied-trait-bound`.
11. r[expr.interp.no-fallback] There is no fallback conversion through `Any`, runtime reflection, or debug output.
12. r[expr.interp.std] The standard library provides `Display` implementations for ordinary printable primitive types and `string`.
13. r[expr.interp.std.tuple.template] It also declares a tuple template for `Display`, so every tuple whose elements implement `Display` implements it, at every size. It writes the elements' texts inside parentheses, separated by `, `, as in `(1, a)`.
14. r[expr.interp.std.tuple.rest-inline] For a tuple with a rest element `List[T]...`, `T` must implement `Display`. The rest's items are written inline after the fixed elements, as in `(1, 2, 3, 4)`.
15. r[expr.interp.std.tuple.one] A tuple of one element writes a comma after it, as its source syntax does: `(1,)`. A rest tuple counts each of its rest's items as an element.
16. r[expr.interp.user] Optional and user-defined values are displayable only when the corresponding type implements `Display`.
17. r[expr.interp.prefixed] A prefixed string does not append its values: they become the values of a template, as [Prefixed Strings](#prefixed-strings) specifies.
18. r[expr.interp.constant] A string with no interpolation segments is an ordinary constant value and performs no `Display` calls.
19. r[expr.interp.reference] A reference interpolates as the value it refers to, since `std` implements `Display` for `&T` when `T` has it ([References](../std/format.md#references)).

20. r[expr.interp.collection-debug-fix] For a simple name in braced interpolation, a missing `Display` diagnostic may offer exact `debug(name)` wrapping for `List` and `Map`.
21. r[expr.interp.collection-debug-fix.proof] This fix requires proven `Debug` support and an unshadowed prelude `debug`.

22. r[expr.interp.value-allocation] A value interpolation allocates its result buffer once and must not grow it while assembling the pieces.
23. r[expr.interp.value-width] Sizing includes literal bytes, string lengths, and exact formatted numeric widths, rather than maximum numeric widths.
24. r[expr.interp.value-snapshot] Each piece retains the text or primitive value it had at its segment position, despite later expressions changing its source.
25. r[expr.interp.builder.push.destination] When the string is pushed onto a builder, a `write` call may receive that destination builder, which may already hold text.
26. r[expr.interp.to-string] Suppose `x.to_string()` calls the standard `Display.to_string` of a printable primitive or `string`. An interpolation without a format spec may write `x` directly. So may `StringBuilder.push` when `x.to_string()` is its sole argument. Neither shortcut creates a string.

> **Why.** Measuring before assembly avoids a second allocation and copy
> for short literals containing numbers. Retaining a custom writer's output
> preserves its effects without invoking it twice. Streaming into an existing
> builder keeps the source-order writes of [`expr.interp.builder.push`](#r-expr.interp.builder.push).

> **Note.** The empty tuple writes `()`. A `void` value is that tuple, so
> `"${log()}"` writes `()` too.

> **Note.** Under [`expr.interp.builder.push`](#r-expr.interp.builder.push),
> a value that leaves the call early or reaches the receiver finds it
> as it was before the call. A name or a field path can do neither. The
> standard `write` of a primitive or a `string` has no effect but its
> text, so its value waits for the receiver. A custom `write` still runs
> at its value's position, into text of its own when a later value runs
> code. Only `write` sees which builder it writes to.

```text mixed lang/expressions/primary-expressions/interpolation-without-display.hd
struct Secret:
    value: i32

fn render(value: Secret) -> string:
    "secret=$value"  # error: unsatisfied-trait-bound
```

#### Format Specs

A format spec after a value, `${x:>8.2}`, sets how that value's text is
padded and how a number is written. Its grammar is in
[Format Specs](01-lexical-structure.md#format-specs).

```hd complete
fn report(name: string, width: usize, mean_ms: f64, bytes: u64) -> string:
    "${name:<$width} ${mean_ms:>8.2} ms ${bytes:>14,} B"
```

1. r[expr.interp.spec.static] A spec is checked at its use against the value's static type, through any reference. A generic `T` is checked against its bounds, never per instance, so it takes the last column below.
2. r[expr.interp.spec.types] Each option applies to the types this table names. Any other is an error. Error: `format-spec-type`.

| Option | Built-in integers | `f32`, `f64` | `string` | Any other `Display` |
| --- | --- | --- | --- | --- |
| r[expr.interp.spec.pad] Fill, align, width | yes, default `>` | yes, default `>` | yes, default `<` | yes, default `<` |
| r[expr.interp.spec.numeric] `+`, `0`, `,` | yes | yes | no | no |
| r[expr.interp.spec.precision] `.precision` | no | digits after the point | r[expr.interp.spec.precision.string] the first that many scalars | no |
| r[expr.interp.spec.radix] `#`, a letter | yes; a negative value writes its type's bit pattern | no | no | no |

3. r[expr.interp.spec.width] A width counts scalars. A shorter text gets fill, one space by default, and a longer text is not cut.
4. r[expr.interp.spec.center] Centring puts half the fill before the text, rounded down, and the rest after it.
5. r[expr.interp.spec.zero] `0` writes zeros after the sign and the prefix, up to the width, in place of any fill and align. The zeros are not grouped.
6. r[expr.interp.spec.group] `,` writes a comma between groups of three digits of the integer part, in decimal only. With a letter it is an error. Error: `format-spec-type`.
7. r[expr.interp.spec.prefix] `+` writes a sign on a value that is not negative. `#` writes `0x`, `0o` or `0b` before the digits, and `X` writes uppercase digits.
8. r[expr.interp.spec.open-class] An integer literal class still open at the spec is written as the type it settles to.
9. r[expr.interp.spec.count] `$name` as a width or precision reads that binding once, after the value and before the next piece.
10. r[expr.interp.spec.count.usize] Its type must be `usize`, and an open integer literal class settles to `usize`. Error: `type-mismatch`.
11. r[expr.interp.spec.precision-max] A `$name` precision above 100 panics. Panic: `explicit-panic`.
12. r[expr.interp.spec.template] A prefixed string takes no spec, since its function receives values, not text. Error: `format-spec-in-template`.
13. r[expr.interp.spec.lowering] A spec changes only how its piece is measured and written. The string still allocates its result once, as [`expr.interp.builder.sized`](#r-expr.interp.builder.sized) says, and nothing parses at run time.
14. r[expr.interp.spec.builder] Under [`expr.interp.builder.push`](#r-expr.interp.builder.push), a spec'd piece is measured the same way and pushed onto the receiver.
15. r[expr.interp.spec.plain] A value without a spec is written as if no spec existed in the language.
16. r[expr.interp.spec.no-debug] A spec has no `?` form, and no function formats by a spec at run time. Debug text pads as `${debug(x):<20}`.

```text mixed lang/expressions/format-specs/a-precision-on-an-integer-is-a-type-error.hd|lang/expressions/format-specs/a-radix-letter-on-a-float-is-a-type-error.hd|lang/expressions/format-specs/a-sign-on-a-string-is-a-type-error.hd|lang/expressions/format-specs/a-width-binding-must-be-usize.hd
fn shown(n: i64, x: f64, s: string, w: i32) -> string:
    "${n:.2}"  # error: format-spec-type
    "${x:x}"  # error: format-spec-type
    "${s:+}"  # error: format-spec-type
    "${n:>$w}"  # error: type-mismatch
```

> **Why.** Checking at compile time makes a wrong option a build error,
> as Rust's `format_args!` does, with no run-time interpreter. Any
> `Display` pads, unlike Rust, where a type pads only if its `fmt` calls
> `pad`; numeric options stay with the built-in numbers.

#### Literal Suffixes

A [suffixed literal](01-lexical-structure.md#literal-suffixes) or a
[prefixed string](01-lexical-structure.md#prefixed-strings) is a call of a
**literal function**. A literal function is marked `@num_suffix` for a
suffix, or
`@str_prefix` for a prefix. This section gives the rules both forms share,
then the suffix rules; [Prefixed Strings](#prefixed-strings) adds the
template.

```text complete lang/expressions/primary-expressions/literal-suffix-user.hd|lang/expressions/primary-expressions/literal-suffix-call.hd
use std.ops.num_suffix

struct Pixels:
    count: i32

@num_suffix
fn px(count: i32) -> Pixels:
    Pixels { count: count }

fn indent() -> Pixels:
    12px  # px(12)
```

`std.ops` declares the marker as a
[typed fact type](14-annotations.md#member-typed-facts):

```text type-fragment
use std.meta.annotate
use std.num.Num

@annotate::[F](.Fn)
pub struct NumSuffix[F]: pass

pub fn num_suffix[N < Num, R, $Q]() -> NumSuffix[fn(N) -> R $ Q]:
    NumSuffix::[fn(N) -> R $ Q] {}
```

Rules for every literal function:

1. r[expr.literal-fn.marker] A **suffix function** carries a `std.ops.NumSuffix` value, written `@num_suffix`, and a **prefix function** carries a `std.ops.StrPrefix` value, written `@str_prefix`. The compiler recognizes both types, and `std.ops.Template`, by their qualified names.
2. r[expr.literal-fn.fn-only] `std.ops` declares `NumSuffix`, `num_suffix`, `StrPrefix`, `str_prefix`, and `Template`. Both marker types list only `.Fn` in their `@annotate`, so either marker before anything but a function is an error. Error: `decorator-target-kind`.
3. r[expr.literal-fn.not-marked] A suffix or prefix that resolves to anything but a literal function of its form is an error at the literal. Error: `invalid-literal-suffix` for a suffix, `invalid-string-prefix` for a prefix.
4. r[expr.literal-fn.no-marker-import] The call needs no import of the marker, its type, or `Template`: a `use` of the literal function alone makes the literal valid.
5. r[expr.literal-fn.ordinary-call] A literal is exactly the call of its literal function wherever it appears, and it is checked and evaluated as an ordinary call there. So argument errors, inferred type arguments, and the rules of a [fact](14-annotations.md#r-annot.fact.eval.lazy) or [shared enum data](08-data-and-enums.md#r-data.shared.module-init) position all apply as for any call.
6. r[expr.literal-fn.row] A literal function may have a requirement row, and a literal of it needs that row where it appears, as any call does, by [`req.row.set.call`](11-requirements-and-suspension.md#r-req.row.set.call). Error: `missing-requirement`.

Each marker is a typed fact, checked by
[`annot.typed-fact.check`](14-annotations.md#r-annot.typed-fact.check):

| Function | `@num_suffix` checks like |
| --- | --- |
| `fn ms(n: i64) -> Millis` | `let f: NumSuffix[fn(i64) -> Millis] = num_suffix()` |
| `fn px(count: i32) -> Pixels $ Console` | `let f: NumSuffix[fn(i32) -> Pixels $ Console] = num_suffix()` |
| `fn k[N < Num](n: N) -> N` | `let f: NumSuffix[fn(Num) -> Num] = num_suffix()`, with one fixed `Num` type |

`num_suffix`'s signature then holds every shape constraint. A suffix
function takes one parameter of a `Num` type and never suspends. One that
does not fit is an error at its decorator. A generic one has its type
made monomorphic first, by
[`annot.typed-fact.monomorphic`](14-annotations.md#r-annot.typed-fact.monomorphic).

Its requirement row may be any row. `Q` is a
[row parameter](11-requirements-and-suspension.md#r-req.row.param.marked),
since it is declared `$Q`, and so a generic parameter
([`req.row.parameter`](11-requirements-and-suspension.md#r-req.row.parameter)).
The check infers it from the expected type, as it infers `N` and `R`, by
[`annot.typed-fact.check.inferred`](14-annotations.md#r-annot.typed-fact.check.inferred).
So for `fn px(count: i32) -> Pixels $ Console`, `Q` is `$ Console`.

Rules for suffixes:

7. r[expr.suffix.user-call] A user-suffixed literal `Nx` calls its suffix function `x(N)` with the numeric literal as its only argument.

```text mixed lang/expressions/primary-expressions/literal-suffix-unmarked.hd|lang/annotations/two-annotate-forms/literal-suffix-parameter-type.hd|lang/annotations/two-annotate-forms/literal-suffix-suspending.hd|lang/annotations/two-annotate-forms/literal-suffix-extra-parameter.hd|lang/expressions/primary-expressions/a-suffix-function-requirement-joins-the-callers-row.hd|lang/annotations/two-annotate-forms/literal-suffix-generic-unbounded.hd
use std.ops.num_suffix

pub struct Pixels:
    count: i32

fn pt(count: i32) -> Pixels:
    Pixels { count: count }

@num_suffix  # error: unsatisfied-trait-bound
fn em(label: string) -> Pixels:
    Pixels { count: 0 }

@num_suffix  # error: type-mismatch
fn later!(count: i64) -> i64:
    count

@num_suffix  # error: type-mismatch
fn kb(count: i64, unit: i64 = 1024) -> i64:
    count * unit

@num_suffix
fn px(count: i32) -> Pixels $ Console:
    Pixels { count: count }

@num_suffix  # error: unsatisfied-trait-bound
fn same[N](n: N) -> N:
    n

pub fn layout() -> Pixels:
    size := 12pt  # error: invalid-literal-suffix
    12px  # error: missing-requirement
```

> **Note.** The one parameter may have a default, since a default is not
> part of a [function type](07-functions.md#r-fn.type.no-names). A
> literal always passes its own value, so in
> `@num_suffix fn unit(count: i64 = 1)`, `5unit` passes `5`, and the
> ordinary call `unit()` uses the default. A second parameter does not
> fit, even with a default.

> **Note.** A suffix function may be generic, as in
> `@num_suffix fn k[N < Num](n: N) -> N`. A literal infers its type
> argument as any generic call does: `5k` takes `N` from the literal, or
> from the expected type, as in `let limit: i64 = 5k`. A unary minus is not part of the
> literal, so `-5s` is `-(5s)`.

A suffixed literal in shared enum data is a call there, as the position
rules say:

```text complete lang/expressions/primary-expressions/literal-suffix-compile-time.hd
use std.ops.num_suffix

struct Millis:
    count: i64

@num_suffix
fn ticks(count: i64) -> Millis:
    Millis { count: count }

enum Tier(limit: Millis):
    Fast -> Tier(limit=250ticks)
    Slow -> Tier(limit=5_000ticks)
```

> **Why.** A suffix is an ordinary function found through `use`, so
> libraries can add `12px` without new syntax. The literal's type is the
> function's result, so `12px` is a `Pixels`. A suspending function does
> not fit `num_suffix`'s result `NumSuffix[fn(N) -> R $ Q]`. hd marks
> every suspending call with `!`, and `5s` has no place to show it. A
> requirement row needs no mark at the call, so a literal function may
> have one. The marker is checked once, at the decorator, not at each
> literal.

> **Note.** A compiler may warn when a suffixed literal always overflows,
> as Rust's `unconditional_panic` lint does, but none is required.

> **Note.** The standard library's duration suffixes `ms`, `s`, `minutes`,
> and `h` of `std.time`, and its `Duration` type, are stdlib tier:
> [Time](../std/time.md).

See also: [Suffixed Literals](04-type-system.md#suffixed-literals),
[Literal Suffix Names](03-names-and-scopes.md#literal-suffix-names),
[Target Kinds](14-annotations.md#target-kinds).

#### Prefixed Strings

A [prefixed string](01-lexical-structure.md#prefixed-strings) is a call of
its prefix function, a function marked `@str_prefix`, with a template of its
text and values:

```text complete lang/expressions/primary-expressions/string-prefix-user.hd
use std.ops.{Template, str_prefix}

struct Query:
    text: List[string]
    params: List[i64]

@str_prefix
fn sql(t: Template[i64]) -> Query:
    Query { text: t.raw_parts, params: t.values }

fn by_id(id: i64) -> Query:
    sql"select * from users where id = $id"
```

`std.ops` declares the marker and the template:

```text type-fragment
use std.meta.annotate

@annotate::[F](.Fn)
pub struct StrPrefix[F]: pass

pub fn str_prefix[T, R, $Q]() -> StrPrefix[fn(Template[T]) -> R $ Q]:
    StrPrefix::[fn(Template[T]) -> R $ Q] {}

pub struct Template[T]:
    pub raw_parts: List[string]
    pub values: List[T]
```

The [rules for every literal function](#literal-suffixes) apply to a
prefix function. `@str_prefix` before `fn sql(t: Template[i64]) -> Query`
checks like `let f: StrPrefix[fn(Template[i64]) -> Query] = str_prefix()`,
and its row parameter `Q` takes the empty row. The rules for prefixes:

1. r[expr.prefix.fn-call] A prefixed string `x"..."` is the call `x(t)` of the prefix function `x`, with a `std.ops.Template` value `t` as its one argument. The compiler never joins the pieces and never calls `Display`.
2. r[expr.prefix.template] `t.values` holds the `n` interpolated values in source order, and `t.raw_parts` holds the `n + 1` pieces of text around them.
3. r[expr.prefix.parts] The first piece is the text before the first interpolation, and the last piece is the text after the last one. A piece is `""` where two interpolations touch, or where one begins or ends the string. So `x"a $b c"` passes the pieces `["a ", " c"]` and the values `[b]`, and `x"text"` passes `["text"]` and `[]`.
4. r[expr.prefix.raw-parts] Each piece is the text exactly as written, with every backslash kept, as [`lex.prefix.raw-text`](01-lexical-structure.md#r-lex.prefix.raw-text) says.
5. r[expr.prefix.order] The interpolated expressions are evaluated from left to right before the call, as arguments are.

```text mixed lang/expressions/primary-expressions/string-prefix-unmarked.hd|lang/annotations/two-annotate-forms/string-prefix-parameter-type.hd|lang/annotations/two-annotate-forms/string-prefix-suspending.hd|lang/annotations/two-annotate-forms/string-prefix-extra-parameter.hd|lang/expressions/primary-expressions/a-prefix-function-requirement-joins-the-callers-row.hd
use std.ops.{Template, str_prefix}

fn plain(t: Template[string]) -> string:
    "plain"

@str_prefix  # error: type-mismatch
fn count(n: i32) -> i32:
    n

@str_prefix  # error: type-mismatch
fn later!(t: Template[string]) -> string:
    "later"

@str_prefix  # error: type-mismatch
fn tagged(t: Template[string], tag: string = "x") -> string:
    tag

@str_prefix
fn logged(t: Template[string]) -> string $ Console:
    "logged"

pub fn render() -> string:
    first := plain"x"  # error: invalid-string-prefix
    logged"x"  # error: missing-requirement
```

> **Why.** A prefix is an ordinary function found through `use`, so a
> library adds `sql"..."` without new syntax. The template keeps text and
> values apart, so `sql` can send values as parameters instead of splicing
> them into the query text. As for a suffix, the string is plain call
> sugar and never suspends, because `sql"..."` has no place for `!`.

> **Note.** The standard library's one prefix, the raw-text `r` of
> `std.text`, is stdlib tier: [Raw Text Prefix](../std/text.md#raw-text-prefix).

See also: [Prefixed Strings](04-type-system.md#prefixed-strings),
[String Prefix Names](03-names-and-scopes.md#string-prefix-names),
[Prefixed Strings](01-lexical-structure.md#prefixed-strings).

### Parenthesized And Tuple Expressions

Parentheses group an expression, and a comma constructs a tuple:

```text fragment lang/traits/traits.hd
value := (a + b) * c
```

```text complete lang/expressions/comprehensions/collections.hd
empty := ()
single := (1,)
point := (10, 20)
```

1. r[expr.paren.group] Parentheses group one expression without changing its value.
2. r[expr.tuple.comma] A comma constructs a tuple.
3. r[expr.tuple.single] A one-element tuple requires a trailing comma.
4. r[expr.tuple.order] Tuple elements evaluate left to right.
5. r[expr.tuple.select-underscore] Tuple selection uses the member `_` followed by the zero-based element index, such as `point._0` and `point._1`. An index past the last element is an error. Error: `unknown-field`.
6. r[expr.tuple.select-underscore.identifier] That member name is an ordinary identifier, so `point._0._1` selects through a nested tuple like any other member chain.

> **Why.** An identifier removes the floating-point ambiguity of `t.0.1`, and
> works wherever a member does, as in `"${point._0}"`.

See also: [Bang And Dot Tokens](02-grammar.md#bang-and-dot-tokens), which
rejects the former spelling `point.0`.

#### Tuple Rest Elements

A tuple expression fills a [rest element](04-type-system.md#rest-elements)
as a call fills a vararg: it collects separate elements, or it spreads a
list:

```text complete lang/expressions/primary-expressions/tuple-rest-literal.hd
fn total(values: (usize, usize, List[i32]...)) -> usize:
    values._0 + values._1 + values._2.len()

fn run(xs: List[i32]) -> usize:
    let t: (usize, usize, List[i32]...) = (1, 2, 3, 4)
    total(t) + total((1, 2)) + total((1, 2, xs...))
```

1. r[expr.tuple.rest.collect] Against an expected tuple type with a rest element `List[T]...`, a tuple expression's elements fill the fixed elements one each, in order. The elements after them are collected into the rest element, each checked against `T`. So `()` against `(List[i32]...,)` is a tuple whose rest is empty. Too few elements is an error. Error: `type-mismatch`.
2. r[expr.tuple.rest.spread] A spread `xs...` that ends a tuple expression supplies the rest element. The elements before it are the fixed elements, and `xs` is the rest element's list. Against an expected type, both must match it. Error: `type-mismatch`.
3. r[expr.tuple.rest.spread.list] The spread operand must be a `List[T]`, which gives the rest element `List[T]...`. A tuple or any other operand is an error. Error: `type-mismatch`.
4. r[expr.tuple.rest.value] The resulting tuple's rest element is a `List[T]` that holds the collected elements in order, or the spread operand's list.

```text mixed lang/expressions/primary-expressions/tuple-rest-literal-short.hd|lang/expressions/primary-expressions/tuple-spread-tuple-operand.hd
fn short() -> (i32, i32, List[i32]...):
    (1,)  # error: type-mismatch

fn joined(pair: (i32, i32)) -> (i32, i32, i32):
    (1, pair...)  # error: type-mismatch
```

> **Why.** One collection rule serves calls and tuple expressions, so a
> value of a function's inputs tuple is written as its call's arguments
> are. A tuple is never spread into another: there is no tuple
> concatenation.

### List And Map Expressions

A list literal produces a list, and a map literal produces a map:

```text complete lang/expressions/comprehensions/collections.hd
names := ["Ada", "Grace"]
```

```text complete lang/expressions/comprehensions/collections.hd
scores := {"Ada": 10, "Grace": 12}
```

#### List Literals

1. r[expr.list.order] A list literal evaluates its elements left to right.
2. r[expr.list.type] A list literal produces `List[T]`, where every element is assignable to `T`, unless its expected type [builds it](#r-expr.list.builder).
3. r[expr.list.spread] A list element ending in `...` is a spread.
4. r[expr.list.spread.once] A spread's operand is evaluated once, in element order.
5. r[expr.list.spread.type] A spread's operand must have a list type `List[U]`. Error: `type-mismatch`.
6. r[expr.list.spread.insert] The spread's elements are inserted at its position, in order.
7. r[expr.list.spread.position] A literal may contain several spreads in any position, so `[0, xs...]` and `[xs..., ys...]` are valid.
8. r[expr.list.spread.expected] With an expected `List[T]`, `U` must be assignable to `T`.
9. r[expr.list.spread.inferred] Without an expected `List[T]`, a spread contributes `U` to the least common type of the elements.
10. r[expr.list.spread.convert] Each element a spread inserts converts to the literal's element type exactly as an element written at its position would. So `[xs...]` with `xs: List[*Sq]` and an expected `List[*dyn Shape]` converts each `*Sq` to `*dyn Shape`.
11. r[expr.list.builder] A list literal whose expected type `C`, or `C?`, is not a `List` and implements `std.iter.FromListLiteral[T]` produces a `C`. It is `C`'s `literal_with_capacity(n)` for its `n` written elements. In element order, call `literal_push` for each written element and `literal_extend` for each spread's operand on that value. Each element is that call's argument, checked against `T`, and a spread's operand implements `Iterable[T]`.
12. r[expr.list.builder.default] A list literal with no expected type, or with one inference has not decided, is the `FromListLiteral` implementation that [`@literal_default`](14-annotations.md#r-annot.literal-default.use) marks, std's `List[T]`.

```hd complete
use std.iter.FromListLiteral

struct Total:
    sum: i32

impl FromListLiteral[i32] for Total:
    fn literal_with_capacity(capacity: usize) -> Total:
        Total { sum: 0 }

    fn literal_push(&mut self, item: i32) -> void:
        self.sum += item

fn demo(more: List[i32]) -> Total:
    [1, 2, more...]
```

```text mixed lang/expressions/primary-expressions/list-spread-non-list.hd
fn numbers(count: i32) -> List[i32]:
    [0, count...]  # error: type-mismatch
```

#### Map Literals

1. r[expr.map.order] A map literal evaluates each key and then its value, processing entries from left to right.
2. r[expr.map.duplicate.last] If two evaluated entries have equal keys, the later value replaces the earlier value.
3. r[expr.map.iteration.order] Map iteration follows the map's [deterministic order](04-type-system.md#r-types.map.order.deterministic) and is not part of map equality.
4. r[expr.map.keys] Key validity and equality/hash requirements are defined in [Type System](04-type-system.md#map-key-types).
5. r[expr.collection.empty.map-constructor-fix] An unambiguous, empty type-qualified `Map.new()` call gets an exact `{}` fix when an expected map type determines both argument types.
6. r[expr.map.builder] A map literal whose expected type `C`, or `C?`, is not a `Map` and implements `std.iter.FromMapLiteral[K, V]` produces a `C`. It is `C`'s `literal_with_capacity(n)` for its `n` entries, then `literal_insert(key, value)` of each entry in order, on that value. Each key and value is that call's argument, checked against `K` and `V`.
7. r[expr.map.builder.default] A map literal with no expected type, or with one inference has not decided, is the `FromMapLiteral` implementation that [`@literal_default`](14-annotations.md#r-annot.literal-default.use) marks, std's `Map[K, V]`.

```hd complete
fn demo() -> Map[string, i32]:
    {"a": +1, "b": +2}
```

#### Element Types

1. r[expr.collection.empty] Empty `[]` and `{}` literals require an expected collection type.
2. r[expr.collection.empty.error] Without an expected collection type, an empty literal is an error. Error: `cannot-infer-type`.
3. r[expr.collection.expected] When an expected `List[T]` or `Map[K, V]` type is available, each literal element is checked directly against the corresponding expected type.
4. r[expr.collection.inferred] Without an expected type, a list's element type is the [least common type](04-type-system.md#least-common-type) of its elements. A map's key type and value type are the least common types of its keys and of its values.
5. r[expr.collection.inferred.rows] Function values with different rows take the union of their rows first, as [Row Union In Literals](11-requirements-and-suspension.md#row-union-in-literals) states.

```text mixed lang/expressions/primary-expressions/empty-list-without-context.hd|lang/expressions/primary-expressions/empty-map-without-context.hd
fn main() -> void:
    values := []  # error: cannot-infer-type
    others := {}  # error: cannot-infer-type
```

> **Why.** An empty literal contains no values from which to infer type
> arguments.

### Data Expressions

A data expression builds a struct value. It names its struct type and provides every required field:

```text fragment lang/data/construction-and-access/data-types.hd
user := User {
    id: "user_123",
    email: "ada@example.com",
}
```

1. r[expr.data.required] A data expression names its type and provides every required field.
2. r[expr.data.once] Every field may appear at most once.
3. r[expr.data.eval] Field initializers evaluate in source order, not declaration order.
4. r[expr.data.shorthand] A field written as its bare name, as in `Point { x, y }`, is field shorthand for `name: name`. Its initializer is a use of that value name, evaluated in its source position.

See also: [Data Literals](08-data-and-enums.md#data-literals) for field order and
unknown fields, and [Data Embedding](08-data-and-enums.md#data-embedding).

#### Copy-Update Expressions

Copy-update syntax begins with one spread followed by explicit replacements:

```text fragment lang/data/construction-and-access/data-types.hd
renamed := User {
    ...user,
    display_name: "Ada",
}
```

1. r[expr.update.form] Copy-update syntax begins with one spread followed by explicit replacements.
2. r[expr.update.one-spread] A data expression permits at most one spread, and it must precede every explicit field.
3. r[expr.update.spread-first] The spread expression is evaluated first.
4. r[expr.update.copy-time] Each field not explicitly replaced is read from the spread value when the spread is evaluated, before any explicit field expression runs.
5. r[expr.update.exact-type] The spread expression must have the exact struct type being constructed.
6. r[expr.update.copy-fields] Copy-update is shallow: each field not explicitly replaced is a copy of the spread value's field. A reference field's copy refers to the same object as the source's field. A kept field whose type is not copied moves out of the spread value instead ([`ref.move.field`](13-values-and-references.md#r-ref.move.field)). This leaves a spread binding partly moved.

See also: [Copy-Update Literals](08-data-and-enums.md#copy-update-literals).

## Postfix Expressions

1. r[expr.postfix.binding] Postfix operations bind more tightly than every infix operator.

```hd complete
fn demo(items: List[i32]) -> usize:
    items.len() + 1   # .len() binds tighter than +
```

### Member Access

`value.member` selects a member, and `tuple._0` selects a tuple element.

1. r[expr.member.select-identifier] `value.member` selects a member named by an identifier, and `tuple._0` selects a tuple element.
2. r[expr.member.field-read] Without an argument clause, `value.name` reads a field. A field the type does not declare is an error. Error: `unknown-field`.
3. r[expr.member.field-read.method] When a read or write names an undeclared field and the type has a method of that name, `unknown-field` says so and shows the call. For example, `` `contains` is a method: call it as `contains(…)` ``. A read of a method that needs no argument has an exact fix-it that adds `()`. Error: `unknown-field`.
4. r[expr.member.field-read.unknown-receiver] A field read whose receiver type is unknown there is an error, even if later context fixes it. Error: `cannot-infer-type`.
5. r[expr.member.lookup] [Member Resolution](03-names-and-scopes.md#member-resolution) defines field and method lookup, including promoted members and the declaration-time check `ambiguous-promoted-member`.
6. r[expr.member.enum-variant] `Enum.Variant` is not member access: it names an enum variant.
7. r[expr.member.variant-fn-value] A variant constructor with exactly one payload field is a function value.

```hd complete
struct Point:
    x: i32
    y: i32

fn demo(p: Point) -> i32:
    p.x + p.y
```

Later context does not determine a field receiver:

```text mixed lang/expressions/postfix-expressions/member-access/a-field-read-does-not-wait-for-a-later-receiver-type.hd
struct Point:
    x: i32

fn make[T]() -> T:
    panic("unused")

fn run() -> void:
    value := make()
    let x: i32 = value.x # error: cannot-infer-type
    let fixed: Point = value
```

See also: [Enum Declarations](08-data-and-enums.md#enum-declarations).

#### Method Calls

1. r[expr.member.method-call] When a member suffix is immediately followed by an argument clause, `value.name(arguments...)` is a method call. Member lookup selects a method, which is called with `value` as its receiver.
2. r[expr.member.no-field-call] A method call never reads a field.
3. r[expr.member.stored-fn] A function stored in a field is called by parenthesizing the field read, as in `(handler.callback)(event)`.
4. r[expr.member.stored-fn.error] `handler.callback(event)` looks for a method named `callback`, and is an error when there is none. Error: `unknown-method`.
5. r[expr.member.stored-fn.hint] When a field named `callback` exists, the `unknown-method` message should suggest `(handler.callback)(event)`.
6. r[expr.member.trait-available] A method call never finds a method of a trait that is not available at the call, even when the receiver's type implements it.
7. r[expr.member.trait-hint] When such a method is the only one with the name, the `unknown-method` message should suggest a use declaration for its trait.
8. r[expr.member.method-not-value] A method is not a value: `value.method` without an argument clause is a field read.
9. r[expr.member.method-references] A method is used as a value through a `::` [method reference](07-functions.md#method-references), `Type::name` or `value::name`.
10. r[expr.member.closure-adapt] Explicit closures can adapt method calls where a function value is needed.

```text mixed lang/expressions/postfix-expressions/member-access/function-typed-field-method-call.hd
struct Button:
    on_click: fn(i32) -> i32

fn invalid(button: Button) -> i32:
    button.on_click(41)  # error: unknown-method
```

See also: [Method References](07-functions.md#method-references).

### Indexing

1. r[expr.index.order] `receiver[index]` evaluates the receiver, then the index, and invokes the receiver type's indexing behavior.
2. r[expr.index.expected] For a `List` or `string` receiver, the index is checked with `usize` as its expected type, so an integer literal index is a `usize`.
3. r[expr.index.negative-element] A negated literal index, as in `items[-1]`, negates an unsigned value. It is an error. Error: `type-mismatch`.

```hd complete
fn demo(items: List[i32]) -> i32:
    items[0] + items[1]
```

#### List Indexing

1. r[expr.index.list.unsigned] For `List[T]`, an index must have an unsigned integer type, such as `usize`. A signed index is an error. Error: `type-mismatch`.
2. r[expr.index.list.range] A list index must be non-negative and less than the list length.
3. r[expr.index.list.panic] A failed check causes the standard checked runtime panic.
4. r[expr.index.list.read] Reading a list element yields its declared element type `T`, whether the list is reached directly or through a reference.
5. r[expr.index.list.assign] Assigning `items[index] = value` requires a list in a writable place or reached through a `&mut` reference, and an in-range index.

```text mixed lang/expressions/postfix-expressions/indexing/list-index-underflow.hd|lang/expressions/postfix-expressions/indexing/list-index-negative-literal.hd|lang/expressions/postfix-expressions/indexing/list-index-signed.hd
fn previous(items: List[i32], i: usize) -> i32:
    items[i - 1]  # in a debug or test build, panics with integer-overflow when i is 0

fn invalid(items: List[i32], i: i32) -> void:
    a := items[-1]  # error: type-mismatch
    b := items[i]   # error: type-mismatch
```

> **Why.** An index is unsigned, so no index counts from the end. With
> negative indices counting from the end, as in Python, `items[i - 1]` with
> `i == 0` would read the last element. Here the subtraction panics instead.

#### Map Indexing

1. r[expr.index.map.type] For `Map[K, V]`, the index must have type `K`.
2. r[expr.index.map.read-value] Reading `entries[key]` returns `V`. When the map holds no equal key, the read is a checked runtime panic. Panic: `index-out-of-bounds`.
3. r[expr.index.map.value-type] The read's type is the declared `V`, whether the map is reached directly or through a reference.
5. r[expr.index.map.assign] Assigning `entries[key] = value` requires a map in a writable place or reached through a `&mut` reference, and inserts or replaces the entry.
6. r[expr.index.map.library] Removal and entry APIs are standard-library methods rather than special syntax.

```text complete lang/expressions/postfix-expressions/indexing/map-index-reads-value.hd
fn score(scores: Map[string, i32], name: string) -> i32:
    match scores.get(&name).copied():
        .Some(value) => value
        .None => 0

fn strict(scores: Map[string, i32], name: string) -> i32:
    scores[&name]  # panics with index-out-of-bounds when `name` is absent
```

> **Why.** A map read means one thing everywhere: `m[k]`,
> `m[k] += v`, and `Index::index` all read `V`, as a list index reads `T`.
> Rust and Python also panic or raise on a missing key and offer `get` for
> the optional read.

See also: [Core List And Map Methods](../std/collections.md#core-list-and-map-methods).

#### String Indexing

A string index reads one byte:

```text mixed lang/expressions/postfix-expressions/indexing/string-index-assignment.hd|lang/expressions/postfix-expressions/indexing/string-index-signed.hd
fn first(text: string) -> u8:
    text[0]

fn invalid(text: string, i: i32) -> void:
    text[0] = 65  # error: invalid-assignment-target
    b := text[i]  # error: type-mismatch
```

1. r[expr.index.string.byte] For `string`, `text[index]` reads the byte at that byte offset, as a `u8`, in constant time.
2. r[expr.index.string.offset] The index counts bytes, not scalar values, so `"é"[0]` is `0xC3`, the first byte of its encoding.
3. r[expr.index.string.raw-byte] The read does not check for a scalar boundary: `text[index]` yields the raw byte, so `"é"[1]` is `0xA9`, a continuation byte.
4. r[expr.index.string.unsigned] A string index must have an unsigned integer type, such as `usize`. A signed string index is an error. Error: `type-mismatch`.
5. r[expr.index.string.range] The index must be non-negative and less than the string's length in bytes.
6. r[expr.index.string.panic] A failed check causes the standard checked runtime panic, as a failed list index does.
7. r[expr.index.string.no-assign] A string is immutable, so `text[index]` is not a place. Assigning to it is an error. Error: `invalid-assignment-target`.

See also: [Strings](04-type-system.md#strings).

#### Slicing

Substring and sublist selection use methods that return new values.
An index names an element place instead.

```text complete lang/modules/prelude/string-slice-method-types.hd
fn parts(text: string) -> (string, string, string):
    (text.slice(0, 3), text.slice(2, text.len()), text.slice(1, 3))
```

1. r[expr.index.range.unavailable] `List` and `string` implement no `Index` for `Range`, `RangeFrom`, `RangeTo`, or `RangeFull`. An index of one of those types is an error. Error: `type-mismatch`.
2. r[expr.index.range.no-store] A range index of a list or string is not an assignment target. Error: `invalid-assignment-target`.
3. r[expr.index.slice.no-map] `Map` has no slicing: an index on a map is a key of type `K`, whatever its type.

```text mixed lang/modules/prelude/string-slice-method-types.hd|lang/expressions/postfix-expressions/indexing/index-range-unavailable.hd|lang/expressions/postfix-expressions/indexing/slice-assignment.hd
fn whole(text: string) -> string:
    text.slice(0, text.len())

fn invalid(items: &mut List[i32]) -> void:
    part := items[0..2]        # error: type-mismatch
    items[0..2] = [7, 8]      # error: invalid-assignment-target
```

```text mixed lang/modules/prelude/string-slice-range-boundary.hd|lang/modules/prelude/string-slice-range-reversed.hd|lang/modules/prelude/string-slice-range-out-of-range.hd
fn panics(text: string) -> void:
    a := "héllo".slice(0, 2)  # panics with index-out-of-bounds: offset 2 is inside é
    b := text.slice(3, 1)     # panics with index-out-of-bounds: start after end
    c := "a".slice(0, 9)     # panics with index-out-of-bounds: end after length
```

```text mixed lang/modules/prelude/string-slice-negative-offset.hd|lang/modules/prelude/string-slice-signed-offset.hd
fn invalid(text: string, start: i32) -> void:
    a := text.slice(-1, 1)     # error: type-mismatch
    b := text.slice(start, 1)  # error: type-mismatch
```

> **Why.** A range or substring produces a new value, while `Index`
> lends an element place. Separate methods keep those contracts distinct
> until hd has slice types.

> **Note.** String selection is `string.slice(start, end)`
> ([String Methods](10-modules.md#string-methods)). List selection is
> `List.slice(start, end)` ([Collections](../std/collections.md#list-slices)).
> A read-only window without an element copy is `List.view`.

See also: [Range Expressions](#range-expressions).

#### Index Traits

`Index` lends a shared element place. `IndexMut` lends a mutable one,
and `IndexSet` stores a whole value, including insertion:

```text complete lang/expressions/postfix-expressions/indexing/index-traits.hd|lang/expressions/postfix-expressions/indexing/index-traits-run.hd
use std.ops.{Index, IndexMut, IndexSet}

struct Ring:
    items: *mut List[i32]

impl Index[usize] for Ring:
    type Out = i32
    fn index(&self, key: usize) -> &i32:
        &self.items[key % self.items.len()]

impl IndexMut[usize] for Ring:
    fn index_mut(&mut self, key: usize) -> &mut i32:
        &mut self.items[key % self.items.len()]

impl IndexSet[usize, i32] for Ring:
    fn index_set(&mut self, key: usize, value: i32) -> void:
        self.items[key % self.items.len()] = value

fn rotate(ring: &mut Ring) -> i32:
    ring[5] = ring[0]
    ring[1] += 2
    ring[5]
```

`std.ops` declares them in this shape:

```text type-fragment
pub trait Index[K]:
    type Out
    fn index(&self, key: K) -> &Self::Out

pub trait IndexMut[K] < Index[K]:
    fn index_mut(&mut self, key: K) -> &mut Self::Out

pub trait IndexSet[K, V]:
    fn index_set(&mut self, key: K, value: V) -> void
```

1. r[expr.index.trait.std-places] `std.ops` declares `Index`, `IndexMut`, and `IndexSet` as shown above, with no `Copy` bound on `Self` or on a parameter.
2. r[expr.index.trait.mutable-output] `IndexMut[K]` extends `Index[K]` and uses its associated type `Out`.
3. r[expr.index.trait.shared-place] For a non-built-in receiver, a type parameter included, `r[k]` names the place returned by `Index::[K]::index(&r, k)`.
4. r[expr.index.trait.read-copy] Reading `r[k]` copies the value from that place, with type `Out`; a non-copyable value cannot move out through the reference. Error: `move-out-of-place`.
5. r[expr.index.trait.borrow-place] `&r[k]` borrows that place without copying its value or allocating a separate value.
6. r[expr.index.trait.read-ref] The read takes the address of the place `r`, as a `&self` call does by [`fn.method.auto-address`](07-functions.md#r-fn.method.auto-address). When `r` is a reference, the call passes it. Any other receiver is held in a new local that the call refers to. So a read neither copies nor moves `r`.
7. r[expr.index.trait.mutable-place] `&mut r[k]`, a field write through `r[k]`, and a compound assignment through `r[k]` call `IndexMut::[K]::index_mut(&mut r, k)`.
8. r[expr.index.trait.mutable-receiver] Such a mutable access needs a writable receiver place or a writable reference to one. Error: `not-writable`.
9. r[expr.index.trait.mutable-required] A mutable element access with no fitting `IndexMut` implementation is an error. Error: `not-writable`.
10. r[expr.index.trait.write-ref] Assigning `r[k] = v` to such a receiver is the call `IndexSet::[K, V]::index_set(&mut r, k, v)`. The call takes the address of the place `r`, as a `&mut self` call does by [`fn.method.auto-address`](07-functions.md#r-fn.method.auto-address). When `r` is a `&mut` reference, the call passes it, so the store changes the value it refers to.
11. r[expr.index.trait.set-precedence] A whole-element assignment uses `IndexSet` even when `IndexMut` is also implemented.
12. r[expr.index.trait.choice] The candidates are chosen as for a binary operator, by the receiver's type, then by the key and, for a store, the value.
13. r[expr.index.trait.no-use.places] No index trait call needs a `use` of its trait.
14. r[expr.index.trait.mut-ref] Since `index_set` takes `&mut self`, the receiver must be a writable place or a `&mut` reference. A store into any other receiver, such as a `:=` binding, a value parameter, or a read-only reference, is an error. Error: `not-writable`.
15. r[expr.index.trait.store-required] A whole-element assignment with no fitting `IndexSet` implementation is an error. Error: `invalid-assignment-target`.
16. r[expr.index.trait.no-read] Reading `r[k]` when the receiver's type has no fitting `Index` implementation is an error. Error: `type-mismatch`.
17. r[expr.index.trait.builtin-direct] A receiver whose type is `string` keeps the built-in indexing above, even though it implements `Index`. A `List` or `Map` receiver indexes through these traits like any other type. The list and map rules above state what their implementations do ([Built-In Implementations](#built-in-implementations)).
18. r[expr.index.trait.independent-set] `IndexSet` is independent of `Index` and `IndexMut`, so a type may implement whole-value stores alone.
19. r[expr.index.trait.once] Each access evaluates its receiver and key once, including when it borrows or changes the element.
20. r[expr.index.trait.nested] The receiver `r` may itself be a trait-indexed place, or a field of one, as in `grid[i][j]` and `rows[i].cells[j] = v`. The inner access lends its place through `index` for a read and through `index_mut` for a change. No element is copied or moved. A change needs a writable outer receiver by [`expr.index.trait.mutable-receiver`](#r-expr.index.trait.mutable-receiver).

```text mixed lang/expressions/postfix-expressions/indexing/index-set-missing.hd|lang/expressions/postfix-expressions/indexing/index-missing.hd
use std.ops.Index

struct Row:
    cells: List[i32]

impl Index[usize] for Row:
    type Out = i32
    fn index(&self, key: usize) -> &i32:
        &self.cells[key]

struct Plain:
    value: i32

fn invalid(row: &mut Row, plain: Plain) -> i32:
    row[0] = 1  # error: invalid-assignment-target
    plain[0]    # error: type-mismatch
```

##### Built-In Implementations

The standard library implements the index traits for `List`, `Map`, and
`string`, so generic code bounded by them accepts these types:

```text complete lang/expressions/postfix-expressions/indexing/index-traits-builtin.hd
use std.ops.{Index, IndexSet}

fn first[T < Copy, C < Index[usize, Out = T]](items: C) -> T:
    items[0]

fn reset[C < IndexSet[usize, i32]](items: &mut C) -> void:
    items[0] = 0

fn lead(counts: &mut List[i32], text: string) -> u8:
    reset(counts)
    first(text)
```

| Rule | Type | Implementations |
| --- | --- | --- |
| r[expr.index.std.list.places] List | `List[T]` | `Index[usize]` with `Out = T`, `IndexMut[usize]`, and `IndexSet[usize, T]` |
| r[expr.index.std.map.places] Map | `Map[K, V]` | `Index[K]` with `Out = V`, `IndexMut[K]`, and `IndexSet[K, V]` |
| r[expr.index.std.string.usize] String | `string` | `Index[usize]` with `Out = u8`, and no `IndexSet` |

1. r[expr.index.std.hd-bodies] The implementations are ordinary hd over typed memory, with the indexing checks and panics of the list, map and string rules above.
2. r[expr.index.std.map-store] `Map`'s `index_set` inserts or replaces the entry, as `entries[key] = value` does.
3. r[expr.index.std.string-no-index-set] `string` implements no `IndexSet`, so a bound such as `IndexSet[usize, u8]` rejects it. Error: `unsatisfied-trait-bound`.

```text mixed lang/expressions/postfix-expressions/indexing/index-set-string.hd
use std.ops.IndexSet

fn store[C < IndexSet[usize, u8]](items: &mut C, byte: u8) -> void:
    items[0] = byte

fn invalid(text: string) -> void:
    let mut copy = text
    store(&mut copy, 65)  # error: unsatisfied-trait-bound
```

> **Note.** Through a bound, `items[k]` has type `Out`, the declared
> element or value type, as built-in indexing gives.

See also: [Operator Traits](#operator-traits),
[Compound Assignment](#compound-assignment).

### Calls

A call applies a callable to positional and named arguments:

```text fragment lang/functions/functions.hd
resize(640, height=480)
```

1. r[expr.call.order] A call evaluates the callable first, then arguments from left to right.
2. r[expr.call.callable] The callable may be any expression of function type, including a parenthesized field read such as `(handler.callback)(event)`.
3. r[expr.call.positional-first] Positional arguments must precede named arguments.
4. r[expr.call.callee-unknown] A call does not infer its callee's type. A callee whose type is not known where the call stands is an error. Consider `f(+1)` after `f := make()` for a generic `fn make[T]() -> T` that nothing else instantiates. Error: `cannot-infer-type`.

#### Named Arguments

1. r[expr.call.named] Each named argument identifies a parameter by its declared name.
2. r[expr.call.exactly-once] A parameter must receive exactly one argument after defaults are applied.
3. r[expr.call.duplicate] Supplying one parameter more than once, such as positionally and again by name, is an error. Error: `duplicate-argument`.
4. r[expr.call.source-order] Evaluation order follows source argument order, not parameter declaration order.

```text mixed lang/expressions/postfix-expressions/calls/unknown-named-argument.hd|lang/expressions/postfix-expressions/calls/duplicate-argument.hd
fn resize(width: i32, height: i32) -> i32: width * height

fn area() -> i32:
    unknown := resize(640, depth=480)  # error: unknown-named-argument
    twice := resize(640, width=480)    # error: duplicate-argument
    unknown + twice
```

See also: [`fn.arg.unknown-name`](07-functions.md#r-fn.arg.unknown-name), which makes an unknown
named argument an error.

#### Positional Spreads

A **positional spread** `x...` passes the value `x` in place of separate
arguments. A tuple fills the callee's remaining inputs, and a vararg takes a
value of its own type:

```text complete lang/expressions/postfix-expressions/calls/tuple-spread-fixed.hd|lang/functions/parameters/homogeneous-varargs.hd
fn add(a: i32, b: i32) -> i32: a + b
fn count(values...: List[i32]) -> usize: values.len()
fn g(a: usize, b: usize, xs...: List[i32]) -> usize: a + b + xs.len()

fn spreads(pair: (i32, i32), items: List[i32], t: (usize, usize, List[i32]...)) -> (i32, usize):
    (add(pair...), count(items...) + count(1, 2) + g(t...))
```

1. r[expr.call.spread] An argument ending in `...` is a positional spread.
2. r[expr.call.spread.position] A call has at most one positional spread; except for [`expr.call.spread.vararg-duplicate`](#r-expr.call.spread.vararg-duplicate), it must be the final positional argument and therefore precedes every named argument. Error: `nonfinal-positional-spread`.
3. r[expr.call.spread.fills] A spread operand of type `X` is evaluated once and fills what `X` describes, as the table below states.

| Rule | Where the spread stands | `X` must be | It fills |
| --- | --- | --- | --- |
| r[expr.call.spread.at-vararg] At a vararg | the next positional parameter is a [vararg](07-functions.md#varargs) | assignable to the vararg's type | the vararg, as its collected value |
| r[expr.call.spread.tuple-vararg-tail] After a tuple vararg's arguments | it follows one or more separate arguments of a tuple-typed or `Tuple`-bounded vararg | what a tuple expression's final spread needs | the rest element, as [`fn.vararg.collect.tuple-expr`](07-functions.md#r-fn.vararg.collect.tuple-expr) states |
| r[expr.call.spread.inputs] Before fixed parameters | any other position | the same type as the tuple of the callee's remaining inputs, which keeps a [rest element](04-type-system.md#rest-elements) | each remaining parameter with one element, in order, and a `List[T]` vararg with the rest element's list |

4. r[expr.call.spread.vararg-duplicate] A call that supplies a vararg through a positional spread and through any separate positional value supplies it twice. Error: `duplicate-argument`.
5. r[expr.call.spread.mismatch] An operand that does not meet the table's requirement is an error. Error: `type-mismatch`.
6. r[expr.call.spread.list-needs-vararg] A `List[T]` operand where the next positional parameter is not a vararg is an error. Error: `positional-spread-needs-vararg`.
7. r[expr.call.vararg-by-name.exclusive] A call that passes a vararg by name must not also supply positional values for that vararg.
8. r[expr.call.spread.inputs.only] A value of type `Fn[Args, O, $ R]` takes its inputs only as one spread. A call with separate arguments, a trailing block, or more positional values is an error. Error: `type-mismatch`.
9. r[expr.call.spread.unknown] A spread that fills the callee's remaining inputs gives its operand no expected type, so the operand's type must be known where the spread stands. An operand whose type is not is an error, as `add(make()...)` for a generic `fn make[T]() -> T`. Error: `cannot-infer-type`.

```text mixed lang/expressions/postfix-expressions/calls/tuple-spread-arity.hd|lang/expressions/postfix-expressions/calls/positional-spread-without-vararg.hd
fn add(a: i32, b: i32) -> i32: a + b
fn fixed(value: i32) -> i32: value
fn collect(values...: List[i32]) -> List[i32]: values

fn triple(values: (i32, i32, i32)) -> i32: add(values...)  # error: type-mismatch
fn total(values: List[i32]) -> i32: fixed(values...)       # error: positional-spread-needs-vararg
fn duplicate(nums: List[i32]) -> List[i32]: collect(nums..., 4)  # error: duplicate-argument
```

A function with a `List[T]` vararg takes a tuple whose rest element stands
for it. A function with a plain `List[T]` parameter takes a tuple
without one:

```text mixed lang/expressions/postfix-expressions/calls/tuple-spread-rest.hd|lang/expressions/postfix-expressions/calls/tuple-spread-plain-into-vararg.hd|lang/expressions/postfix-expressions/calls/tuple-spread-rest-into-plain.hd
fn g(a: usize, b: usize, xs...: List[i32]) -> usize: a + b + xs.len()
fn h(a: usize, b: usize, xs: List[i32]) -> usize: a + b + xs.len()

fn valid(t: (usize, usize, List[i32]...), u: (usize, usize, List[i32])) -> usize:
    g(t...) + h(u...)

fn crossed(t: (usize, usize, List[i32]...), u: (usize, usize, List[i32])) -> usize:
    g(u...)  # error: type-mismatch
    h(t...)  # error: type-mismatch
```

> **Note.** For a function value of type `Fn[Args, O, $ R]`, the remaining
> parameters are `Args`, so `f(args...)` with `args: Args` calls it. A
> suspending callee is written `f!(args...)`.

See also: [Varargs](07-functions.md#varargs).

#### Explicit Generic Arguments

Explicit generic arguments occur before the call argument list:

```text fragment lang/functions/functions.hd
first::[string](names)
```

1. r[expr.call.generic.position] Generic arguments, when explicit, occur before the call argument list.
2. r[expr.call.generic.trailing] An explicit list may omit trailing arguments, which are inferred or defaulted as [Explicit Type Arguments](07-functions.md#explicit-type-arguments) states.
3. r[expr.call.generic.targets] In hd-lang, explicit arguments may specialize a named module function or qualified function introduced by a use declaration.

See also: [Functions](07-functions.md), and
[Generic Methods And Qualified Calls](07-functions.md#generic-methods-and-qualified-calls)
for generic methods.

#### Callable Values

A **callable value** is a value whose type implements the `std.ops` trait
`Apply`: `v()` reads it. When the type also implements `Update`, `v()` is
a **call place**, and `v() = x` stores through it. This example declares a
live cell:

```text complete lang/expressions/postfix-expressions/calls/callable-values.hd|lang/expressions/postfix-expressions/calls/callable-values-run.hd
use std.ops.{Apply, Update}

struct Cell[T]:
    value: T

impl[T] Apply for Cell[T]:
    type Out = T
    fn apply(self) -> T: self.value

impl[T] Update[T] for Cell[T]:
    fn update(&mut self, value: T) -> void:
        self.value = value

fn live[T](value: T) -> Cell[T]:
    Cell { value: value }

struct Panel:
    count: Cell[i32]

fn parent(panel: &mut Panel) -> string:
    let mut count: Cell[i32] = live(0)
    count() = 1
    count() += 1
    (panel.count)() += 1
    badge(count)

fn badge(count: Cell[i32]) -> string:
    "clicked ${count()}"
```

`std.ops` declares them in this shape:

```text type-fragment
pub trait Apply:
    type Out
    fn apply(self) -> Self::Out

pub trait Update[V]:
    fn update(&mut self, value: V) -> void
```

1. r[expr.call.apply.std-ref] `std.ops` declares `Apply`, with an associated type `Out`, and `Update[V]`, whose `update` takes `&mut self`, as shown above.
2. r[expr.call.apply.zero-keys] Neither trait takes a key: a callable value is called with no arguments.
3. r[expr.call.apply.read] When the callee's type is not a function type and implements `Apply`, a type parameter included, the call `v()` is the call `Apply::apply(v)`.
4. r[expr.call.apply.read-type] The type of `v()` is that implementation's `Out`.
5. r[expr.call.apply.arguments] A call that passes a callable value any argument, positional or named, is an error. Error: `argument-count`.
6. r[expr.call.apply.write-ref] Assigning `v() = x` is the call `Update::[V]::update(&mut v, x)`. This takes the address of the place `v`, or passes `v` when it is a `&mut` reference. Index stores follow the same rule in [`expr.index.trait.write-ref`](#r-expr.index.trait.write-ref).
7. r[expr.call.apply.choice] The `Update` implementation is chosen by the callee's type, then by the type of `x`, as an index store's is. Error: `unsatisfied-trait-bound`.
8. r[expr.call.apply.no-use] Neither call needs a `use` of the trait.
9. r[expr.call.apply.place] `v()` is a place only when the callee's type implements `Update`. Assigning to any other call, including a function call, is an error. Error: `invalid-assignment-target`.
10. r[expr.call.apply.mut-ref] A store through `v()` changes `v` in place, so `v` must be a writable place or a `&mut` reference.
11. r[expr.call.apply.readonly-ref] A store through any other callee, such as a `:=` binding, a value parameter, or a read-only reference, is an error. Error: `not-writable`.
12. r[expr.call.apply.not-callable] Calling a value whose type is neither a function type nor implements `Apply` is an error. Error: `not-callable`.
13. r[expr.call.apply.independent] The two traits are independent: a type may implement either one alone.
14. r[expr.call.apply.field] A callable value in a field is called by parenthesizing the field read, as in `(panel.count)()`, as [`expr.member.stored-fn`](#r-expr.member.stored-fn) states for a stored function.

A value with `Apply` alone reads but does not store, and a callable value
takes no keys:

```text mixed lang/expressions/postfix-expressions/calls/callable-value-no-update.hd|lang/expressions/expression-categories/compound-assign-not-place.hd|lang/expressions/postfix-expressions/calls/callable-value-arguments.hd|lang/expressions/postfix-expressions/calls/list-call-not-callable.hd
use std.ops.Apply

struct Counter:
    hits: i32

impl Apply for Counter:
    type Out = i32
    fn apply(self) -> i32: self.hits

fn current() -> i32: 1

fn invalid(counter: Counter, tags: List[string]) -> void:
    counter() = 2  # error: invalid-assignment-target
    current() = 2  # error: invalid-assignment-target
    counter(1)     # error: argument-count
    tags(0)        # error: not-callable
```

A store needs a cell it can change. With `Cell` and `live` from the first
example, a `:=` binding never changes, and a parameter typed `Cell[i32]` is
the function's own copy:

```text error-fragment lang/expressions/postfix-expressions/calls/callable-value-short-binding-store.hd|lang/expressions/postfix-expressions/calls/callable-value-readonly-parameter.hd
fn invalid(count: Cell[i32]) -> void:
    view := live(0)
    view() = 1   # error: not-writable
    count() = 2  # error: not-writable
```

> **Note.** `let mut count = live(0)` is a writable place, so its stores
> change it. `view := live(0)` reads `view()` but does not store. A
> function that stores into its caller's cell takes it as `&mut Cell[i32]`.

> **Why.** Keyed reads have one syntax, `[]`, so `Apply` and `Update` take
> no keys, and a grid keeps `g[(0, 1)]`. `update` takes `&mut self`. A
> store through a cell changes a writable place or what a `&mut`
> reference refers to. Other `&mut self` calls behave the same way.

See also: [Index Traits](#index-traits),
[Compound Assignment](#compound-assignment),
[Operator Traits](#operator-traits).

#### Suspension Calls

1. r[expr.call.suspension] Suspension calls with `!` construct and drive a child suspension as specified in [Requirements and Suspension](11-requirements-and-suspension.md).
2. r[expr.call.suspension.order] The callee and arguments are evaluated left to right before the child begins execution.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo!() -> string:
    fetch!("a") + fetch!("b")   # left to right: "value of avalue of b"
```

### Propagation

Postfix `?` handles either an optional or a `Result` value:

| Rule | Operand | Value case | Early return |
| --- | --- | --- | --- |
| r[expr.try.option] Optional | `T?` | `.Some(value)` produces `value` as `T`. | `.None` immediately returns `.None` from the nearest function. |
| r[expr.try.result] Result | `Result[T, E]` | `.Ok(value)` produces the declared `T`. | `.Err(error)` immediately returns `.Err` from the nearest function, holding the error converted as [Error Conversion](#error-conversion) describes. |

1. r[expr.try.once] The operand is evaluated once.
2. r[expr.try.no-panic] `?` does not catch runtime panics and does not interact with suspension by itself.
3. r[expr.try.expected] When `x?` has an expected type `T`, its operand gets an expected type as an inference hint.
4. r[expr.try.expected.result] The hint is `Result[T, E]` when the nearest function returns `Result[U, E]`.
5. r[expr.try.expected.option] The hint is `T?` when the nearest function returns an optional.
6. r[expr.try.expected.hint-only] The hint only solves what the operand leaves open, such as a call's type arguments; it never coerces the operand.
7. r[expr.try.expected.inferred-kind] When an operand's kind is unknown, the nearest function's inferred result kind fixes it.

```text complete lang/expressions/postfix-expressions/propagation/try-operand-expected-type.hd
fn empty_ok[T]() -> Result[List[T], string]:
    .Ok([])

fn no_ports() -> Result[List[i32], string]:
    let ports: List[i32] = empty_ok()?
    .Ok(ports)
```

In `no_ports`, the hint `Result[List[i32], string]` solves `empty_ok`'s
open type argument `T` as `i32`.

The result kind may be fixed by a later return:

```text complete lang/expressions/postfix-expressions/propagation/a-later-result-return-fixes-an-unknown-propagation-kind.hd
fn make[T]() -> T:
    panic("unused")

fn run() -> void:
    job := fn():
        let a: i32 = make()?
        let final: Result[i32, string] = .Ok(a)
        final
    _ := job()
```

#### Error Conversion

1. r[expr.try.convert] Let the nearest enclosing named function or closure return `Result[U, F]`. The error of type `E` becomes the returned error by the first of these steps that applies.

The steps are:

1. r[expr.try.convert.assignable] **Assignability.** If `E` is assignable to `F` by one rule of [Assignability And Coercion](04-type-system.md#assignability-and-coercion), the returned error is the error converted by that rule.
2. r[expr.try.convert.erased-reference] An error implementing the referent trait propagates into a trait value reference error type . Propagation works by sharing an existing reference or copying a value into a new object. This step does not perform optional injection.
3. r[expr.try.convert.from] **Conversion.** Otherwise, if `F` implements `From[E]`, the returned error is the result of that implementation's `from` applied to the error.
4. r[expr.try.convert.none] Otherwise the `?` is an error. Error: `invalid-result-propagation`.

```text complete lang/expressions/postfix-expressions/propagation/propagation-from-two-domains.hd
use std.convert.From

enum FsError:
    NotFound(path: string)

enum HttpError:
    Timeout

enum SyncError:
    Fs(error: FsError)
    Http(error: HttpError)

impl From[FsError] for SyncError:
    fn from(value: FsError) -> SyncError: SyncError.Fs(value)

impl From[HttpError] for SyncError:
    fn from(value: HttpError) -> SyncError: SyncError.Http(value)

fn read_config(path: string) -> Result[string, FsError]:
    .Err(FsError.NotFound(path))

fn fetch(url: string) -> Result[string, HttpError]:
    .Err(HttpError.Timeout)

fn sync(path: string) -> Result[string, SyncError]:
    url := read_config(path)?
    body := fetch(url)?
    .Ok(body)
```

These rules refine the steps:

1. r[expr.try.convert.assignable.covers.reference-values] The assignability step covers identical types, reference weakening, variance, supertrait widening and optional injection.
2. r[expr.try.convert.no-import] The code using `?` does not need to import `From`.
3. r[expr.try.convert.message.reference-values] The failed propagation's message should name `E` and `F`. It should suggest an implementation of `From[E]` for `F` or an explicit mapping of the error.
4. r[expr.try.convert.one-step] Exactly one step converts the error.
5. r[expr.try.convert.no-combine] `?` never combines an assignability rule with a conversion, and it never chains conversions.
6. r[expr.try.convert.no-chain] With `impl From[A] for B` and `impl From[B] for C`, a `?` on `Result[T, A]` in a function returning `Result[U, C]` is an error. Error: `invalid-result-propagation`.
7. r[expr.try.convert.no-injection] With the same implementations, a `?` on `Result[T, A]` in a function returning `Result[U, B?]` is also an error. The conversion to `B` would need an optional injection after it. Error: `invalid-result-propagation`.
8. r[expr.try.convert.single-rule.reference-values] Assignability is itself one rule: an `A` that implements the trait `Tr` does not propagate into `Result[U, *dyn Tr?]`.
9. r[expr.try.convert.only-try] Only `?` calls a conversion. `return .Err(error)` and every other `.Err` construction use ordinary assignability.
10. r[expr.try.convert.before-cleanup] The conversion is part of the propagated value, so it runs before any registered cleanup.
11. r[expr.try.convert.pure] A conversion neither suspends nor uses a requirement, because `from` has neither.
12. r[expr.try.convert.inferred-closure] When the nearest function is a closure whose result type is neither written nor supplied by an expected function type, `?` performs no conversion. There, `E` itself contributes to the inferred result type.

See also: [Error Trait](09-traits.md#error-trait),
[Conversion Trait](09-traits.md#conversion-trait),
[Cleanup Registration](06-control-flow.md#cleanup-registration).

#### Propagation Targets

1. r[expr.try.target.nearest-function] Postfix `?` is an error when its nearest enclosing named function or closure does not provide the required optional or `Result` return type. Error: `invalid-result-propagation`.
2. r[expr.try.target.module-top-level] Module top-level statements do not provide an implicit propagation target.
3. r[expr.try.target.test-body] A test body is a closure, so it is the propagation target of its `?`, with the result type [Propagation In Test Blocks](#propagation-in-test-blocks) gives it.
4. r[expr.try.misuse] Every misuse of `?` is an error. Error: `invalid-result-propagation`.
5. r[expr.try.misuse.operand] An operand that is neither optional nor a `Result` is a misuse.
6. r[expr.try.misuse.target] A `?` whose enclosing function or closure does not return a compatible optional or a `Result` is a misuse.
7. r[expr.try.misuse.unconverted] A `Result` error that neither conversion step converts to the enclosing error type is a misuse.

```text mixed lang/expressions/postfix-expressions/propagation/propagation-without-target.hd
fn first(value: i32?) -> i32:
    value?  # error: invalid-result-propagation
```

#### Propagation In Test Blocks

A test body written as a trailing block has a fixed result type, and `?`
propagates to it by the ordinary rules:

```text complete lang/expressions/postfix-expressions/propagation/test-block-propagation.hd
use std.error.Error
enum DigitError:
    NotDigit(text: string)

impl Display for DigitError:
    fn to_string(&self) -> string:
        match *self:
            DigitError.NotDigit(text) => "not a digit: " + text

impl Error for DigitError

fn parse_digit(text: string) -> Result[i32, DigitError]:
    if text == "7": .Ok(7) else: .Err(DigitError.NotDigit(text))

tests:
    use std.testing.assert_equal

    it("parses a digit"):
        digit := parse_digit("7")?
        assert_equal(digit, 7, reason="the digit parses")
        .Ok(())

    it("a body without ? is void"):
        match parse_digit("x"):
            .Ok(_) => panic("x is not a digit")
            .Err(error) => assert_equal(error.to_string(), "not a digit: x", reason="the helper rejects x")
```

1. r[expr.try.test.fixed-result] When a trailing block is the body of an [`it` call](10-modules.md#test-cases), its result type is fixed rather than inferred.
2. r[expr.try.test.with-try.reference-values] If the block contains a `?` outside any nested closure, its result type is `Result[void, *dyn Error]`, where `*dyn Error` is the erased `std.error.Error`.
3. r[expr.try.test.without-try] Otherwise its result type is `void`.
4. r[expr.try.test.converts.reference-values] An error implementing `Error` propagates into the test block's `*dyn Error`, sharing an existing reference or copying a value into a new object. An error that does not implement `Error` is rejected. Error: `invalid-result-propagation`.
5. r[expr.try.test.final-value] The block's final value must be assignable to its result type. So a block that uses `?` usually ends in `.Ok(())`. Error: `type-mismatch`.
6. r[expr.try.test.final-value.dropped] A `void` test block does not drop a final value, as [`fn.body.void-drops`](07-functions.md#r-fn.body.void-drops) lets a function do. So a block that ends in `total == 3` is an error.
7. r[expr.try.test.explicit-closure] A body passed as an explicit closure keeps its written or inferred result type. That type must implement `std.process.Termination`, the bound on `it`. Error: `unsatisfied-trait-bound`.
8. r[expr.try.test.explicit-result-error] An explicit test body returning `Result[T, E]` requires `T < Termination` and `E < Error`. Error: `unsatisfied-trait-bound`.
9. r[expr.try.test.closure] Inside a closure nested in a test body, that closure is the nearest function, and these rules do not apply to it.

```text mixed lang/expressions/postfix-expressions/propagation/test-body-error-not-display.hd|lang/expressions/postfix-expressions/propagation/test-body-optional-result.hd|lang/expressions/postfix-expressions/propagation/test-body-string-error.hd
struct Hidden: pass

fn hidden() -> Result[void, Hidden]:
    .Err(Hidden {})

fn maybe() -> i32?:
    .None

fn lookup(key: i64) -> Result[i32, i64]:
    .Err(key)

tests:
    use std.testing.assert

    it("an error without Display", fn!() -> Result[void, Hidden]: hidden())  # error: unsatisfied-trait-bound
    it("an optional result", fn!() -> i32?: maybe())                         # error: unsatisfied-trait-bound

    it("an error that is not an Error does not convert"):
        value := lookup(80)?  # error: invalid-result-propagation
        assert(value > 0, reason="a positive port")
        .Ok(())
```

> **Why.** A fixed `Result[void, *dyn Error]` lets one test body use `?` on
> several error types, as Zig's inferred `anyerror!void` test bodies do.
> A test that ends in a comparison has most likely lost its `assert`, and
> would pass without testing anything.

> **Note.** The body closures of `it_each`, `it_prop`, and `it_prop_with`
> get their result types by rules 2 and 3, by
> [`module.testing.reg.body-closure-result.reference-values`](10-modules.md#r-module.testing.reg.body-closure-result.reference-values).

See also: [Error Trait](09-traits.md#error-trait),
[Standard Testing](10-modules.md#standard-testing).

## Unary And Binary Operators

This section defines operator precedence and the meaning of each operator.

### Precedence

1. r[expr.op.precedence] Operators are ordered from highest to lowest precedence as this table shows:

| Precedence | Operators | Associativity |
| --- | --- | --- |
| Postfix | `.`, `[]`, `()`, `!()`, postfix `?` | left |
| Power | `**` | right |
| Unary | `+`, `-`, `~`, prefix `!` | right |
| Multiplicative | `*`, `/`, `%` | left |
| Additive | `+`, `-` | left |
| Shift | `<<`, `>>` | left |
| Bitwise AND | `&` | left |
| Bitwise XOR | `^` | left |
| Bitwise OR | `\|` | left |
| Pipe | `\|>` | left |
| Comparison | `==`, `!=`, `<`, `<=`, `>`, `>=`, `is` | non-associative |
| Logical AND | `&&` | left, short-circuiting |
| Logical OR | `\|\|` | left, short-circuiting |
| Range | `..`, `..=` | non-associative |
| Control and closure | `if`, `match`, `for`, `while`, `fn` | structural |
| Binding | `:=` | right |

1. r[expr.op.suspension-call] Suspension-call postfix `!` has the same precedence as an ordinary call.
2. r[expr.op.not] Prefix `!` is logical negation.
3. r[expr.op.not.position] Prefix `!` is recognized only at the start of an operand. So it never conflicts with the suspension suffix `f!(args)` or the `fn!` type marker, which always follow a name or `fn`.
4. r[expr.op.not.combine] The two forms may combine: inside a suspending function, `!fetch!(id)` negates the `bool` result of the suspending call `fetch!(id)`.
5. r[expr.op.not-equal] By longest match, `f!=g` lexes as `f`, `!=`, `g` and is an inequality comparison, not a suspension call.
6. r[expr.op.complement] `~` remains bitwise complement on integers.
7. r[expr.op.not.grouping] `a && !b || c` groups as `(a && (!b)) || c`: prefix `!` binds tighter than every binary operator except `**`, and `&&` binds tighter than `||`.
8. r[expr.op.power.grouping] Exponentiation binds less tightly on its right than unary negation, following the grammar: `2 ** -3` parses as `2 ** (-3)`, while `-2 ** 2` means `-(2 ** 2)`.
9. r[expr.op.power.grouping.signed] With an integer base, `2 ** -3` is then rejected because its exponent is signed, as [Exponentiation](#exponentiation) describes.
10. r[expr.op.no-chain] Comparisons do not chain.
11. r[expr.op.prefix-reference] The prefix `&` and `&mut` are unary operators in the row of prefix `!`, and the prefix `*` binds tighter than `**`. [Precedence](13-values-and-references.md#precedence) states how they group.

> **Note.** Write `low <= value && value < high` rather than
> `low <= value < high`.

```hd complete
fn demo() -> i32:
    2 + 3 * 4   # 14: * binds tighter than +
```

### Reference Operands

An operator reads through a local reference operand, so code that holds a
`&T` computes with the value it refers to:

```text complete lang/expressions/unary-and-binary-operators/reference-operands/reference-operands-score.hd
fn score(points: &i32, best: &i32, name: &string) -> i32:
    let total = points * 2 + 1
    total += best
    if points > best && name == "ada":
        total = -points
    total

fn same_name(a: &string, b: &mut string) -> bool:
    a == b  # compares the two strings
```

1. r[expr.op.ref-read] An operand of type `&T` or `&mut T` of an arithmetic, bitwise, shift, equality, or ordering operator reads the `T` value it refers to. So with `x: &i32`, `x * 2` means `*x * 2`.
2. r[expr.op.ref-read.forms] The rule covers binary `+`, `-`, `*`, `/`, `%`, `**`, `&`, `|`, `^`, `<<`, `>>`, `==`, `!=`, `<`, `<=`, `>`, and `>=`. It also covers unary `+`, `-`, and `~`.
3. r[expr.op.ref-read.mixed] Either operand may be a reference, or both: `x + 1`, `1 + x`, and `x + y` each read every reference operand.
4. r[expr.op.ref-read.compare] When a comparison calls `Eq.eq` or `PartialOrd.partial_cmp`, a reference operand is passed as the address that [`expr.eq.trait.ref`](#r-expr.eq.trait.ref) takes, so its value is not copied.
5. r[expr.op.ref-read.equal-values] So `==` and `!=` between two local references compare the values they refer to.
6. r[expr.op.ref-read.counted] A counted reference operand, of type `*T` or `*mut T`, is not read through.
7. r[expr.op.ref-read.is] `is` does not read through a reference: it compares the places its operands refer to, by [`expr.is.references`](#r-expr.is.references).
8. r[expr.call.ref-read] A call whose callee has type `&F` or `&mut F`, where `F` is a function type, reads and calls the function value it refers to.
9. r[expr.call.callee-place] A call whose callee is a place holding a function value that is not `Copy` borrows that place for the call. The value is neither copied nor moved: the call reads it after its arguments are evaluated.

> **Why.** Rust reads through `&` for the same operators: its standard
> library implements them for `&i32` and implements `PartialEq` for `&A`.
> Accessors and loops hand out `&T`, so arithmetic on what they return
> needs no `*`.

See also: [Compound Assignment](#compound-assignment),
[Equality Of References](13-values-and-references.md#equality-of-references).

### Arithmetic Operators

1. r[expr.arith.primitive-numeric] Between primitive operands, arithmetic operators require compatible numeric operands. Other operands use [Operator Traits](#operator-traits).
2. r[expr.arith.non-numeric-no-impl] A binary `+`, `-`, `*`, `/`, `%`, or `**` is an error when an operand is a non-numeric primitive, as in `true + false`. It is also an error when no operator trait implementation fits, as in `[1] * [2]`. Error: `type-mismatch`.
3. r[expr.arith.string-primitive] `string + string` is the only arithmetic form on non-numeric primitives.
4. r[expr.arith.defined] Mixed-width result types, overflow, division, and shifts are defined in [Type System](04-type-system.md).
5. r[expr.arith.cast] Signed/unsigned and integer/floating mixing requires an explicit cast.
6. r[expr.arith.int.checked] For compatible integer operands, `+`, `-`, and `*` produce the common integer type. They are checked in a debug or test build and wrap in a release build, by [`types.arith.checked`](04-type-system.md#r-types.arith.checked).
7. r[expr.arith.int.divide] `/` truncates toward zero, `%` produces the corresponding remainder, and a zero divisor panics. Panic: `integer-division-by-zero`.
8. r[expr.arith.unary-plus] Unary `+` accepts all numeric types, preserves its operand's type and value, and evaluates the operand once. Any other operand is an error. Error: `type-mismatch`.
9. r[expr.arith.unary-minus] Unary `-` accepts signed integers and floating-point values, but not unsigned integers. Negating an unsigned operand is an error. Error: `type-mismatch`.

```text mixed lang/expressions/unary-and-binary-operators/arithmetic-on-bool.hd|lang/expressions/unary-and-binary-operators/arithmetic-on-list.hd
fn sum(a: bool, b: bool) -> bool: a + b                     # error: type-mismatch
fn product(a: List[i32], b: List[i32]) -> List[i32]: a * b  # error: type-mismatch
```

### Bitwise Operators

1. r[expr.bit.primitive-integer] Between primitive operands, `~`, `&`, `|`, and `^` accept integer values only and produce the operand common type. Other operands use [Operator Traits](#operator-traits).
2. r[expr.bit.non-integer-no-impl] A binary `&`, `|`, or `^` with a primitive operand that is not an integer is an error. `bool`, floating-point, and `string` operands are examples. One with a non-primitive operand is an error too when no operator trait implementation fits. Error: `type-mismatch`.

```text mixed lang/expressions/unary-and-binary-operators/bitwise-and-bool.hd|lang/expressions/unary-and-binary-operators/bitwise-or-float.hd|lang/expressions/unary-and-binary-operators/bitwise-xor-string.hd
fn both(a: bool, b: bool) -> bool: a & b          # error: type-mismatch
fn either(a: f64, b: f64) -> f64: a | b           # error: type-mismatch
fn toggle(a: string, b: string) -> string: a ^ b  # error: type-mismatch
```

### Shifts

A shift moves the left operand's bits by an unsigned integer count:

```text complete lang/expressions/unary-and-binary-operators/shifts/a-shift-count-may-have-any-unsigned-type.hd
fn mask(x: i64, n: u32) -> i64:
    (x << n) | (x >> 3)

fn indexed_mask(x: i64, i: usize) -> i64:
    x << i
```

1. r[expr.shift.unification] Shifts are the exception to ordinary binary numeric unification.
2. r[expr.shift.left-any] The left operand may have any integer type, and the result has the left operand's type.
3. r[expr.shift.count-unsigned] The right operand, the shift count, must have an unsigned integer type. Its type may be `u8`, `u16`, `u32`, `u64`, or `usize`.
4. r[expr.shift.count-literal] An unsuffixed integer literal count has type `u32`, so `x << 3` needs no suffix.
5. r[expr.shift.count-invalid] A signed integer count or a count of any non-integer type is an error. A numeric count's fix-it converts it, as in `u32(n)`. Error: `type-mismatch`.
6. r[expr.shift.count] A negative count or a count at least as large as the left operand's bit width is an invalid shift, by [`types.arith.shift-count`](04-type-system.md#r-types.arith.shift-count).
7. r[expr.shift.fixed-width] The shift itself is a fixed-width bit operation; left-shifted high bits are discarded rather than reported as arithmetic overflow.

```text mixed lang/expressions/unary-and-binary-operators/shifts/shift-count-signed.hd
fn scale(x: i64, n: i32) -> i64:
    x << n  # error: type-mismatch
```

> **Why.** Accepting every unsigned width lets an index or a compact count
> shift without a cast, while excluding negative counts statically. A literal
> still takes `u32`, the exponent type of `**` and the count type of Rust's
> `checked_shl`.

### Exponentiation

1. r[expr.power.int.exponent] For an integer base, `**` requires an exponent of an unsigned integer type, so a negative exponent cannot occur.
2. r[expr.power.int.literal] An unsuffixed integer literal in exponent position has type `u32`.
3. r[expr.power.int.signed] A signed integer exponent is an error. Error: `type-mismatch`.
4. r[expr.power.negated-literal] A negated literal is signed: in `2 ** -1` the literal `1` is the operand of unary `-`, not the exponent itself. So `-1` has a signed type, and the expression is a compile-time error. Error: `type-mismatch`.
5. r[expr.power.negated-literal.not-other] That error is not a runtime panic.
6. r[expr.power.checked] Integer exponentiation uses checked multiplication in the base's result type.
7. r[expr.power.float.same-type] For a floating-point base, the exponent must have the base's type, as for a [binary numeric operator](04-type-system.md#binary-numeric-operators). A floating-point literal exponent takes that type. Error: `type-mismatch`.
8. r[expr.power.float.special] For each special case of IEEE 754-2019 `pow` in clause 9.2, floating `x ** y` gives exactly the result in the table below.
9. r[expr.power.float.within-ulp] Every other floating `x ** y` is within 1 ULP of the exact value of `x` raised to `y`, in the operands' format. It need not be the correctly rounded value.
10. r[expr.power.float.f32-libm] Outside the special cases above, `f32` power returns musl libm 1.2.5's `powf` result.
11. r[expr.power.mixed] Integer and floating operands do not mix without an explicit cast; a mixed power expression is an error. Error: `type-mismatch`.
12. r[expr.power.type-parameter] For a base of a type parameter, its bound picks the rule: `T < Integer` takes the integer rules, and `T < Float` the float rules. Any other type parameter base is an error. Error: `type-mismatch`.

| `x` | `y` | `x ** y` |
| --- | --- | --- |
| any, NaN included | `±0` | `1` |
| `+1` | any, NaN included | `1` |
| `-1` | `±∞` | `1` |
| NaN | any nonzero | NaN |
| any other than `+1` | NaN | NaN |
| `±0` | an odd integer below 0 | `±∞`, with the sign of `x` |
| `±0` | `-∞`, or finite below 0 and not an odd integer | `+∞` |
| `±0` | an odd integer above 0 | `±0`, with the sign of `x` |
| `±0` | `+∞`, or finite above 0 and not an odd integer | `+0` |
| `\|x\|` below 1 | `+∞` | `+0` |
| `\|x\|` below 1 | `-∞` | `+∞` |
| `\|x\|` above 1, infinities included | `+∞` | `+∞` |
| `\|x\|` above 1, infinities included | `-∞` | `+0` |
| `+∞` | finite below 0 | `+0` |
| `+∞` | finite above 0 | `+∞` |
| `-∞` | an odd integer below 0 | `-0` |
| `-∞` | finite below 0 and not an odd integer | `+0` |
| `-∞` | an odd integer above 0 | `-∞` |
| `-∞` | finite above 0 and not an odd integer | `+∞` |
| finite below 0 | finite and not an integer | NaN |

```text mixed lang/expressions/unary-and-binary-operators/signed-integer-exponent.hd|lang/expressions/unary-and-binary-operators/negative-literal-exponent.hd|lang/expressions/unary-and-binary-operators/power-mixed-numeric-types.hd
fn power(exponent: i32) -> i32: 2 ** exponent  # error: type-mismatch
fn inverse() -> i32: 2 ** -1                   # error: type-mismatch
fn main() -> f64: 2 ** 2.0                     # error: type-mismatch
```

> **Why.** C's `pow`, Rust's `powf`, Go's `math.Pow`, and JavaScript's
> `Math.pow` do not round correctly. Correct rounding needs extended
> precision, which costs tens of times a fast `pow`.

### Floating-Point Arithmetic

1. r[expr.float.basic] Floating `+`, `-`, `*`, and `/` use the corresponding required IEEE 754 basic operation, including infinities, signed zero, and NaN.
2. r[expr.float.power] Floating `**` uses the `pow` rule of [Exponentiation](#exponentiation).
3. r[expr.float.remainder-truncated] Floating `%` returns the remainder of division truncated toward zero, as C `fmod` and Rust `%` do. The result is exact and has the dividend's sign.
4. r[expr.float.remainder-special] A zero divisor, an infinite dividend, or a NaN operand gives NaN. A finite dividend with an infinite divisor gives the dividend.

```hd complete
fn demo() -> f64:
    5.5 % 2.0   # 1.5: truncated toward zero, with the dividend's sign
```

### Logical Operators

1. r[expr.logic.not] Prefix `!` requires `bool`.
2. r[expr.logic.bool] `&&` and `||` require `bool` operands and produce `bool`.
3. r[expr.logic.short-circuit] `&&` and `||` evaluate the right operand only when needed.

```hd complete
fn demo(a: bool, b: bool) -> bool:
    a && !b   # b is read only when a is true
```

### Equality

1. r[expr.eq.calls-eq] `==` calls `Eq.eq` and `!=` negates that result.
2. r[expr.eq.trait.ref] `Eq.eq` takes both operands by reference, so `a == b` is `Eq::eq(&a, &b)`. An operand that is a place, a list element or a map value included, passes its address, as a `&self` receiver does by [`fn.method.auto-address`](07-functions.md#r-fn.method.auto-address). Any other operand is held in a new local that the call refers to. So `==` and `!=` never move their operands.
3. r[expr.eq.std] Standard-library implementations provide value equality for primitives, optional and result values, tuples, lists, and maps when their elements support equality.
4. r[expr.eq.map-order] Map equality is independent of entry order.
5. r[expr.eq.no-implicit] A user-defined struct or enum type has no implicit `Eq` implementation, even if all its members are comparable. Its author must explicitly implement or request derivation of the trait.
6. r[expr.eq.no-identity-fallback] Equality never silently falls back to reference identity.
7. r[expr.eq.float] Floating-point equality follows IEEE 754, so NaN is unequal even to itself, although floating-point types implement `Eq`.
8. r[expr.eq.std.intrinsic] The `Eq` implementations of the number types, `char`, and `bool` are [intrinsic methods](09-traits.md#intrinsic-methods). The one for `string` is not.
9. r[expr.eq.functions] Function and closure values do not implement `Eq`; applying `==` or `!=` to them is an error. Error: `type-mismatch`.
10. r[expr.eq.contextual-operand] In `==` and `!=`, a contextual variant operand, such as `.None`, `.Ok(1)`, or `.Some(x)`, takes the other operand's type as its expected type. This holds on either side.
11. r[expr.eq.contextual-both] When both operands are contextual variants, neither has an expected type, so `.None == .None` is an error. Error: `missing-contextual-enum-type`.
12. r[expr.eq.enum-hint] `==` or `!=` on an enum that does not implement `Eq` is an error whose message suggests adding `@derive(Eq)` to the enum. Error: `type-mismatch`.
13. r[expr.eq.enum-hint.fix] When the enum is declared in the same file as the comparison, the error has a fix-it. The fix-it inserts `@derive(Eq)` on its own line before the enum's declaration.
14. r[expr.eq.references] `==` and `!=` between two counted references are an error, by [`ref.identity.no-equality`](13-values-and-references.md#r-ref.identity.no-equality). Between two local references they compare values, by [`expr.op.ref-read.equal-values`](#r-expr.op.ref-read.equal-values). Error: `reference-equality`.

```text mixed lang/expressions/unary-and-binary-operators/function-equality.hd
fn invalid(left: fn() -> void, right: fn() -> void) -> bool:
    left == right  # error: type-mismatch
```

```text mixed lang/expressions/unary-and-binary-operators/equality/eq-contextual-right-operand.hd|lang/expressions/unary-and-binary-operators/equality/eq-contextual-left-operand.hd|lang/expressions/unary-and-binary-operators/equality/eq-contextual-both-operands.hd
fn absent(found: i32?) -> bool:
    found == .None

fn first(found: i32?) -> bool:
    .Some(1) != found

fn neither() -> bool:
    .None == .None  # error: missing-contextual-enum-type
```

> **Why.** Equality stays opt-in, by
> [`expr.eq.no-implicit`](#r-expr.eq.no-implicit), so the error names the
> one-line opt-in rather than leaving the reader to find it.

### Ordering

1. r[expr.ord.partial-cmp] `<`, `<=`, `>`, and `>=` use `PartialOrd.partial_cmp`.
2. r[expr.ord.trait.ref] `PartialOrd.partial_cmp` takes both operands by reference, so `a < b` tests `PartialOrd::partial_cmp(&a, &b)`. Operands pass as they do to `Eq.eq` by [`expr.eq.trait.ref`](#r-expr.eq.trait.ref). A place, a list element or a map value included, passes its address, and any other operand is held in a new local. So the relational operators never move their operands.
3. r[expr.ord.std] The standard library implements `PartialOrd.partial_cmp` for compatible numeric values, characters, strings, tuples, lists, and optionals.
4. r[expr.ord.std.char-scalar] Characters are ordered by Unicode scalar value.
5. r[expr.ord.std.string-bytes] Strings are ordered lexicographically by byte, which for valid UTF-8 is the order by scalar value.
6. r[expr.ord.std.sequences] Tuples and lists are ordered lexicographically.
7. r[expr.ord.std.optional] Optionals are ordered with `.None` before every present value.
8. r[expr.ord.composite] Composite ordering is available when the corresponding elements implement the comparison trait, and it stops at the first unequal or unordered element.
9. r[expr.ord.user] Users can implement comparison traits for their own types.
10. r[expr.ord.total] `Ord` is the total-order refinement; floating-point types have `PartialOrd` but not `Ord` because NaN is unordered.
11. r[expr.ord.unordered] An unordered comparison makes all four relational operators false.
12. r[expr.ord.std.intrinsic] The `PartialOrd` implementations of the number types and `char`, and the `Ord` implementations of the integer types and `char`, are [intrinsic methods](09-traits.md#intrinsic-methods). Those for `string` are not.

```hd complete
fn demo(names: List[string]) -> List[string]:
    names.sorted()   # byte order: "Zebra" before "apple"
```

#### Unsigned Comparisons With Zero

A comparison of an unsigned value with zero in one of four forms has a
result fixed by the type, so it gets a warning:

| Rule | Form | Result for an unsigned `t` |
| --- | --- | --- |
| r[expr.ord.unsigned-zero.at-least] At least zero | `t >= 0` | always true |
| r[expr.ord.unsigned-zero.at-most] Zero at most | `0 <= t` | always true |
| r[expr.ord.unsigned-zero.below] Below zero | `t < 0` | always false |
| r[expr.ord.unsigned-zero.above] Zero above | `0 > t` | always false |

1. r[expr.ord.unsigned-zero.lint] A comparison in the table whose `t` has an unsigned integer type produces a lint finding without changing program validity. Warning: `unsigned-comparison-always`.
2. r[expr.ord.unsigned-zero.literal] The `0` of a form is any unsuffixed integer literal whose value is zero, in any radix, such as `0` or `0x0`.
3. r[expr.ord.unsigned-zero.binding-type] The type of `t` is its type at the comparison. That is a declared unsigned type, or the [`usize` default](04-type-system.md#r-types.literal.local.default) of the literal its binding was initialized with.
5. r[expr.ord.unsigned-zero.message] The warning must name the operand and say whether the comparison is always true or always false. One phrasing is "`t` is unsigned, so `t >= 0` is always true". When `t` has the `usize` default, it should also suggest a signed literal such as `+10` or another condition.

```text mixed cli/lint-unsigned-comparisons/src/main.hd
fn countdown() -> void:
    let t = 10
    while t >= 0:  # warning: unsigned-comparison-always
        t = t - 1

fn below(value: u32) -> bool:
    value < 0  # warning: unsigned-comparison-always
```

> **Why.** With the `usize` default, `while t >= 0` never ends normally:
> `t - 1` panics at zero instead. A countdown that means to reach `-1`
> writes `let t = +10`.

### Identity

`is` compares identity without invoking user code.

1. r[expr.is.no-user-code] `is` compares identity without invoking user code.
2. r[expr.is.references] For two references, `is` compares the places they refer to, as [Identity](13-values-and-references.md#identity) defines.

```hd complete
struct Account:
    owner: string

fn demo(a: &Account, b: &Account) -> bool:
    a is b   # identity, not contents
```

#### Allocation Identity

1. r[expr.is.conversion] Converting a reference to a trait value reference preserves the identity of the place it refers to.
2. r[expr.is.function-none] A function value has no identity. This covers named functions, generic instantiations, one-payload variant constructors, and closures.
3. r[expr.is.function-sharing] An implementation may share one function value between evaluations or allocate a new one at each evaluation. No program can observe the choice.
6. r[expr.is.no-wrapper] A direct conversion of a reference does not allocate an identity wrapper.

```hd complete
trait Named:
    fn name(&self) -> string

struct User:
    name: string

impl Named for User:
    fn name(&self) -> string: self.name

fn demo(user: &mut User) -> bool:
    let first: &mut dyn Named = user
    let second: &mut dyn Named = user
    first is second   # one place, one identity
```

#### Identity Operands

1. r[expr.is.tuple] Tuples have no identity, and using `is` with a tuple is an error even if it contains references. Error: `identity-requires-references`.
2. r[expr.is.value-operand] Primitive values, strings, enum values, optionals included, and function values likewise cannot be compared with `is`: an operand type must implement `AnyRef`, not `AnyVal`. Error: `identity-requires-references`.
3. r[expr.is.compatible.referent] Both operands must otherwise have compatible types. Two reference types are compatible when the types they refer to are equal, whether each reference is `&` or `&mut`.
4. r[expr.is.compatible.trait-value] A trait value or `Any` type is also compatible with a type that converts to it.
5. r[expr.is.incompatible.data] Two operands that are not compatible, such as `&User` and `&Order`, are an error. Error: `incompatible-identity-operands`.
6. r[expr.is.function.operand] An `is` with an operand whose static type is a function type is an error, as for a value type. Error: `identity-requires-references`.
7. r[expr.is.function.bound] A function type does not implement `AnyRef`, so generic code over `T < AnyRef` never receives a function value. Error: `unsatisfied-trait-bound`.

```text mixed lang/expressions/unary-and-binary-operators/incompatible-identity-operands.hd|lang/expressions/unary-and-binary-operators/tuple-identity.hd|lang/expressions/unary-and-binary-operators/identity/enum-identity.hd
struct User:
    name: string

struct Order:
    total: i32

fn same(user: &User, order: &Order) -> bool:
    user is order  # error: incompatible-identity-operands

fn tuples(left: (i32, i32), right: (i32, i32)) -> bool:
    left is right  # error: identity-requires-references

enum Color:
    Red
    Green

fn colors(left: Color, right: Color) -> bool:
    left is right  # error: identity-requires-references
```

```text mixed lang/expressions/unary-and-binary-operators/identity/closure-identity.hd
fn aliases() -> bool:
    callback := fn() -> i32: 1
    alias := callback
    callback is alias  # error: identity-requires-references
```

> **Note.** Use `!(a is b)` for distinct identities. Code that must later
> remove a registered callback keeps a handle returned at registration
> instead of comparing function values.

> **Why.** Enum and function values have no identity, so an implementation
> may copy, share, or allocate them freely. A comparison would expose that
> choice. An enum never closes a reference cycle by itself, so cycle checks
> need no enum identity either.

See also: [Trait Values And `Any`](04-type-system.md#trait-values-and-any).

### Operator Traits

An **operator trait** is a `std.ops` trait that gives a type one operator. A
library type gets the operator by implementing the trait:

```text complete lang/expressions/unary-and-binary-operators/operator-traits/operator-traits.hd|lang/expressions/unary-and-binary-operators/operator-traits/operator-traits-run.hd
use std.ops.{Add, Mul, Neg}

struct Money:
    cents: i64

impl Add for Money:
    type Out = Money
    fn add(self, rhs: Money) -> Money:
        Money { cents: self.cents + rhs.cents }

impl Mul[i64] for Money:
    type Out = Money
    fn mul(self, rhs: i64) -> Money:
        Money { cents: self.cents * rhs }

impl Neg for Money:
    type Out = Money
    fn neg(self) -> Money:
        Money { cents: -self.cents }

fn net(price: Money, refund: Money) -> Money:
    price * 3 + -refund
```

`std.ops` declares each binary operator trait in this shape, and the two
unary ones without the argument:

```text type-fragment
pub trait Add[Rhs = Self]:
    type Out
    fn add(self, rhs: Rhs) -> Self::Out

pub trait Neg:
    type Out
    fn neg(self) -> Self::Out
```

| Rule | Operator | Trait | Method |
| --- | --- | --- | --- |
| r[expr.op.trait.add] Add | `a + b` | `Add[Rhs]` | `add` |
| r[expr.op.trait.sub] Subtract | `a - b` | `Sub[Rhs]` | `sub` |
| r[expr.op.trait.mul] Multiply | `a * b` | `Mul[Rhs]` | `mul` |
| r[expr.op.trait.div] Divide | `a / b` | `Div[Rhs]` | `div` |
| r[expr.op.trait.rem] Remainder | `a % b` | `Rem[Rhs]` | `rem` |
| r[expr.op.trait.neg] Negate | `-a` | `Neg` | `neg` |
| r[expr.op.trait.bit-and] Bitwise AND | `a & b` | `BitAnd[Rhs]` | `bit_and` |
| r[expr.op.trait.bit-or] Bitwise OR | `a \| b` | `BitOr[Rhs]` | `bit_or` |
| r[expr.op.trait.bit-xor] Bitwise XOR | `a ^ b` | `BitXor[Rhs]` | `bit_xor` |
| r[expr.op.trait.not] Complement | `~a` | `Not` | `not` |
| r[expr.op.trait.shl] Shift left | `a << b` | `Shl[Rhs]` | `shl` |
| r[expr.op.trait.shr] Shift right | `a >> b` | `Shr[Rhs]` | `shr` |

1. r[expr.op.builtin] Arithmetic and bitwise operators are built in for the numeric types specified by this chapter and [Type System](04-type-system.md).
2. r[expr.op.concat] `string + string` concatenates strings.
3. r[expr.op.trait.std] `std.ops` declares the twelve operator traits in the table above.
4. r[expr.op.trait.shape-default] A binary operator trait takes the right operand's type as its one argument `Rhs`, whose [default](04-type-system.md#type-argument-defaults) is `Self`. It declares an associated type `Out` and one method `fn m(self, rhs: Rhs) -> Self::Out`.
5. r[expr.op.trait.rhs-self] So `impl Add for Money` implements `Add[Money]`, and the bound `T < Add[Out = T]` means `T < Add[T, Out = T]`.
6. r[expr.op.trait.rhs-explicit] The explicit form, such as `impl Add[Money] for Money`, stays valid and names the same trait.
7. r[expr.op.trait.unary-shape] `Neg` and `Not` take no argument. Each declares `Out` and one method `fn m(self) -> Self::Out`.
8. r[expr.op.primitive.types] When every operand is primitive after literal typing, the built-in rules of this chapter and [Type System](04-type-system.md) type the operator. They accept operands of one type or reject them, never converting an operand, and no trait is searched.
9. r[expr.op.primitive.call] The operator then calls the trait method that [`expr.op.desugar`](#r-expr.op.desugar) names for it, with the operands. So `a + b`, with two `i64` operands, calls `Add::[i64]::add(a, b)`.
10. r[expr.op.desugar] Otherwise `a op b` is the trait-qualified call `Op::[R]::m(a, b)` of the operator's trait, as in `Add::[R]::add(a, b)`. Likewise `-a` is `Neg::neg(a)` and `~a` is `Not::not(a)`.
11. r[expr.op.no-use] The call needs no `use` of the trait.
12. r[expr.op.left-dispatch] The left operand's type selects the implementation. Its instantiations of the trait are the candidates, and [Instantiations Of One Generic Trait](09-traits.md#instantiations-of-one-generic-trait) chooses among them by the right operand.
13. r[expr.op.left-dispatch.example] So `price * 3` checks `3` against `i64` in `Mul[i64]`.
14. r[expr.op.left-dispatch.right-type] The right operand's own type decides which candidates it applies to, even while that type's arguments are still open. So with `impl Mul for Pair[f32]` and `impl Mul[f32] for Pair[f32]`, `pair * Pair::splat(2.0)` applies only to `Mul[Pair[f32]]`, and `2.0` is an `f32`.
15. r[expr.op.left-dispatch.right-type.tie] Two candidates whose `Rhs` is the same type with other arguments, such as `Mul[Scale[i64]]` and `Mul[Scale[f64]]`, leave the type of `gain * Scale::empty()`'s right operand unknown. Error: `cannot-infer-type`.
16. r[expr.op.left-dispatch.exact-function] A left operand of function type selects implementations by its own type. [Row subsumption](11-requirements-and-suspension.md#row-subsumption) does not apply, so an implementation for a function type with a wider row does not fit. Error: `type-mismatch`.
17. r[expr.op.left-dispatch.exact-function.message] That error's message should suggest a binding typed with the implementation's function type, as in `let handler: fn(i32) -> i32 $ Db = get`.
18. r[expr.op.generic] When an operand's type is a type parameter, the candidates come from its bounds and their supertraits.
19. r[expr.op.out] The operator's result type is the chosen implementation's `Out`. Implementations are unique per trait instantiation and target, so `a + b` has one type.
20. r[expr.op.order] The left operand is evaluated, then the right one, and then the method is called.
21. r[expr.op.left-literal.join] A literal left operand with a non-primitive right operand takes its width by [`types.literal.local.class.meet`](04-type-system.md#r-types.literal.local.class.meet). An implementation alone never names a width, so with only `impl Mul[Money] for i64`, write `i64(3) * price`.
22. r[expr.op.left-literal.no-fit] With only `impl Mul[i64] for Money`, no width of `3` lets `3 * price` type-check, so it is an error; write `price * 3`. Error: `type-mismatch`.
25. r[expr.op.no-impl] An operator for which no implementation fits is an error, and its message should name the missing trait. Error: `type-mismatch`.
26. r[expr.op.newtype] A newtype has only the operators its author implements. It inherits none from its base type, and no derivation supplies an operator trait.
27. r[expr.op.fixed] Operator traits never change precedence or associativity, and they add no operator symbols.
28. r[expr.op.not-overloaded] `&&`, `||`, prefix `!`, unary `+`, `**`, `is`, `=`, `:=`, and postfix `?` have no trait and keep their built-in meaning.
29. r[expr.op.comparison] `==`, `!=`, and the relational operators call `Eq` and `PartialOrd`, as [Equality](#equality) and [Ordering](#ordering) define. `std.ops` declares no comparison trait.

```text mixed lang/expressions/unary-and-binary-operators/operator-traits/operator-left-literal.hd|lang/expressions/unary-and-binary-operators/operator-traits/operator-newtype-no-inherit.hd
use std.ops.Mul

struct Money:
    cents: i64

impl Mul[i64] for Money:
    type Out = Money
    fn mul(self, rhs: i64) -> Money:
        Money { cents: self.cents * rhs }

type Meters(f64)

fn triple(price: Money) -> Money:
    3 * price  # error: type-mismatch

fn total(a: Meters, b: Meters) -> Meters:
    a + b  # error: type-mismatch
```

#### Primitive Implementations

The standard library implements the operator traits for the primitive number
types, and `Add` for `string`. So generic code bounded by an operator trait
accepts them:

```text complete lang/expressions/unary-and-binary-operators/operator-traits/operator-generic-primitive.hd|lang/expressions/unary-and-binary-operators/operator-traits/operator-generic-primitive-run.hd
use std.ops.Add

fn sum[T < Add[Out = T]](items: List[T], zero: T) -> T:
    let total = zero
    for item in items:
        total = total + item
    total

fn count(items: List[i32]) -> i32:
    sum(items, 0)
```

| Rule | Traits | Implementations, with `Out = T` |
| --- | --- | --- |
| r[expr.op.std.arith] Arithmetic | `Add`, `Sub`, `Mul`, `Div`, `Rem` | `impl Add for T` and the like, for every integer and floating-point type `T` |
| r[expr.op.std.neg] Negation | `Neg` | every signed integer and floating-point type |
| r[expr.op.std.bitwise] Bitwise | `BitAnd`, `BitOr`, `BitXor` | `impl BitAnd for T` and the like, for every integer type `T` |
| r[expr.op.std.not] Complement | `Not` | every integer type |
| r[expr.op.std.string-add] Concatenation | `Add` | `impl Add for string` |
| r[expr.op.std.shift-unsigned] Shifts | `Shl`, `Shr` | `impl Shl[C] for T` and `impl Shr[C] for T`, for every integer type `T` and every unsigned integer type `C` |

1. r[expr.op.std.intrinsic-method] Each method of the number types' implementations in the table is an [intrinsic method](09-traits.md#intrinsic-methods). It computes the operation that this chapter and [Type System](04-type-system.md) define for its type, including checked overflow and its panics.
2. r[expr.op.std.string-not-intrinsic] `impl Add for string` is an ordinary implementation, not an intrinsic method.
3. r[expr.op.std.one-type] The arithmetic and bitwise implementations are same-type only, as the built-in typing of primitive operands is, so neither generic nor primitive code widens an operand.
4. r[expr.op.std.string-generic] `impl Add for string` concatenates, as `string + string` does, so generic code such as `T < Add[Out = T]` accepts `string`.
5. r[expr.op.std.bool-char] The standard library declares no operator trait implementation for `bool` or `char`.

> **Note.** An implementation may compile an operator on primitive
> operands to inline code rather than a call, as
> [`trait.impl.intrinsic.inline`](09-traits.md#r-trait.impl.intrinsic.inline)
> allows. The result is the same.

> **Why.** This is Rust's shape. The right operand is a trait argument, so a
> type may scale by `i64` and add its own kind. As in Rust, the argument
> defaults to `Self`, so the common same-type case omits it. The output is an associated
> type that the operands fix, so `x := a + b` never becomes ambiguous when an
> implementation is added. Primitive operands skip trait search, so numeric
> code compiles as before. Type checking never searches across numeric
> types, the cost Swift pays for overloaded operators.

See also: [Compound Assignment](#compound-assignment),
[Index Traits](#index-traits),
[Numeric Traits](09-traits.md#numeric-traits).

## Pipe Expressions

A **pipe expression** `value |> step` passes a value to a step, so a chain
of calls reads left to right:

```text complete lang/expressions/pipe-expressions/pipe-steps.hd
fn tag(label: string, level: i32) -> string:
    "$label:$level"

fn clean(raw: string) -> string:
    "[$raw]"

fn label(raw: string) -> string:
    raw |> clean |> tag(_, 2)
```

1. r[expr.pipe.form] A pipe expression is a value, the `|>` token, and a step.
2. r[expr.pipe.left-assoc] `|>` is left-associative: `a |> f |> g` is `(a |> f) |> g`.
3. r[expr.pipe.precedence] `|>` binds more loosely than `|` and more tightly than comparison, so `n + 1 |> twice == 4` is `((n + 1) |> twice) == 4`.
4. r[expr.pipe.step-kinds] A step is either a **substitution step**, which contains `_`, or a **bare step**, which is a name or path without `_`.
5. r[expr.pipe.order] The piped value is evaluated first and exactly once, before any part of the step, including the step's callee.
6. r[expr.pipe.value] The pipe expression's type and value are those of its step.

### Substitution Steps

A substitution step marks the piped value's slot with `_`:

```text complete lang/expressions/pipe-expressions/pipe-steps.hd
struct Point:
    x: usize
    y: usize

fn shift(point: Point, by: usize) -> usize:
    point.x + by

fn measure(raw: string, start: usize) -> usize:
    width := raw |> _.len()
    moved := start |> Point { x: _, y: 0 } |> shift(_, 3)
    width + moved |> _ * 2
```

1. r[expr.pipe.slot.one] A substitution step contains exactly one `_`, which stands for the piped value.
2. r[expr.pipe.slot.any] The step may be any expression at its precedence, not only a call, such as `_.len()`, `_ * 2`, or `Point { x: _, y: 0 }`.
3. r[expr.pipe.slot.meaning] The step is evaluated as if `_` were a name bound to the piped value, with that value's type and access.
4. r[expr.pipe.slot.suffix] Suffixes in the step apply inside it: in `x |> parse(_)?`, `?` propagates from `parse(x)`, and `x |> load!(_)` is a suspension call.
5. r[expr.pipe.slot.duplicate] A step with two or more `_` is an error. Error: `duplicate-pipe-placeholder`.
6. r[expr.pipe.slot.closure] A `_` inside a closure nested in the step is an error. Error: `pipe-placeholder-in-closure`.
7. r[expr.pipe.slot.nested] A `_` belongs to the innermost pipe step that contains it, and the rules above count only a step's own `_`. In `x |> f(_, y |> g(_))`, the second `_` belongs to `g(_)`, so the outer step has one `_`.

```text mixed lang/expressions/pipe-expressions/pipe-duplicate-placeholder.hd|lang/expressions/pipe-expressions/pipe-placeholder-in-closure.hd
fn add(left: i32, right: i32) -> i32: left + right

fn apply(value: i32, f: fn(i32) -> i32) -> i32: f(value)

fn doubled(n: i32) -> i32:
    n |> add(_, _)  # error: duplicate-pipe-placeholder

fn later(n: i32) -> i32:
    n |> apply(1, fn(v): v + _)  # error: pipe-placeholder-in-closure
```

> **Why.** `_` always shows where the value goes. A closure may run later,
> or many times, so a `_` inside one would not say which value it means.

### Bare Steps

A bare step names the function to call, so `x |> f` means `f(x)`:

```text complete lang/expressions/pipe-expressions/pipe-steps.hd
fn clean(raw: string) -> string:
    "[$raw]"

fn tidy(raw: string) -> string:
    raw |> clean
```

1. r[expr.pipe.bare.form] A bare step is an identifier, or identifiers joined by `.`, with no suffix after it.
2. r[expr.pipe.bare.call] `value |> path` evaluates as the call `path(value)`, except that `value` is evaluated first.
3. r[expr.pipe.bare.method] When the path's prefix names a value, the call is a method call on that value: `x |> user.greet` means `user.greet(x)`.
4. r[expr.pipe.bare.no-suspend] A bare step whose callee is a suspending function is an error. Write a substitution step, as in `x |> load!(_)`. Error: `suspending-pipe-step`.
5. r[expr.pipe.bare.needs-placeholder] A step without `_` that is not a bare step is an error. Error: `pipe-step-needs-placeholder`.
6. r[expr.pipe.bare.needs-placeholder.forms] That covers a call such as `x |> f(y)`, an index such as `x |> f[0]`, type arguments such as `x |> parse::[i32]`, and a suffix such as `x |> f?`.
7. r[expr.pipe.bare.method-reference] A [method reference](07-functions.md#method-references) without type arguments, such as `Config::parse`, is also a bare step: `raw |> Config::parse` means `Config::parse(raw)`.

```text mixed lang/expressions/pipe-expressions/pipe-call-step-without-placeholder.hd|lang/expressions/pipe-expressions/pipe-suspending-bare-step.hd
fn scale(value: i32, by: i32) -> i32: value * by

fn fetch!(id: i32) -> i32: id

fn tripled(n: i32) -> i32:
    n |> scale(3)  # error: pipe-step-needs-placeholder

fn loaded!(n: i32) -> i32:
    n |> fetch  # error: suspending-pipe-step
```

> **Why.** Elixir reads `x |> f(y)` as `f(x, y)`, and F# reads it as
> `f(y)(x)`. Rejecting the form removes both readings. A bare step is only
> a name or path, so an index or type arguments after it need `_` too. A
> suspending bare step would suspend with no visible `!`.

### Pipe Layout

1. r[expr.pipe.single-line] A step must not contain an indented suite, such as a multi-line `match`, `if`, or closure body. Error: `multi-line-pipe-step`.
2. r[expr.pipe.single-line.inline] A same-line closure or conditional inside a step is valid.
3. r[expr.pipe.no-trailing-block] A step takes no trailing block, because a trailing block call must be a complete statement or right-hand side, as [`fn.trailing.position`](07-functions.md#r-fn.trailing.position) says.
4. r[expr.pipe.lines] A chain may continue on lines that start with `|>`. A leading-dot line inside a chain is an error, as [Leading-Pipe Continuation](01-lexical-structure.md#leading-pipe-continuation) specifies. Error: `syntax-error`.

```text mixed lang/expressions/pipe-expressions/pipe-multi-line-step.hd
fn apply(value: i32, f: fn(i32) -> i32) -> i32: f(value)

fn bumped(n: i32) -> i32:
    n |> apply(_, fn(v):  # error: multi-line-pipe-step
        v + 1
    )
```

> **Why.** One line per step keeps a chain readable as a list of steps. For
> a longer step, bind a name first or extract a function.

### The Placeholder Outside Pipes

1. r[expr.pipe.placeholder-only] `_` has an expression meaning only in a pipe step.
2. r[expr.pipe.placeholder-outside] `_` as an expression anywhere else is an error. Error: `placeholder-outside-pipe`.
3. r[expr.pipe.no-partial] hd has no function placeholder: the partial application `f(_, a)` does not create a function.

```text mixed lang/expressions/pipe-expressions/placeholder-outside-pipe.hd
fn format(value: i32, width: i32) -> string:
    "$value/$width"

fn apply(value: i32, f: fn(i32) -> string) -> string: f(value)

fn run() -> string:
    apply(3, format(_, 8))  # error: placeholder-outside-pipe
```

> **Note.** Write the callback as a closure, such as
> `fn(value): format(value, 8)`, or as a
> [method reference](07-functions.md#method-references).

See also: [Precedence](#precedence),
[Leading-Pipe Continuation](01-lexical-structure.md#leading-pipe-continuation).

## Range Expressions

A range expression builds a range value from its bounds:

```text complete lang/expressions/range-expressions/range-types.hd|lang/expressions/range-expressions/range-float-bounds.hd
use std.ops.{Range, RangeFrom}

fn halves(n: i32) -> (Range[i32], RangeFrom[i32]):
    middle := n / 2
    (0..middle, middle..)

fn wide(limit: i64) -> Range[i64]:
    0..limit

fn closed(limit: i64) -> Range[i64]:
    0..=limit

fn unit() -> Range[f64]:
    0.0..=1.0
```

| Rule | Form | Type | Holds |
| --- | --- | --- | --- |
| r[expr.range.form.half-open] Half-open | `a..b` | `Range[T]` | the values from `a` up to, not including, `b` |
| r[expr.range.form.from] From | `a..` | `RangeFrom[T]` | the values from `a` up, with no end |
| r[expr.range.form.to] To | `..b` | `RangeTo[T]` | the values below `b`, with no start |
| r[expr.range.form.through] Inclusive | `a..=b` | `Range[T]` | the values from `a` through `b` |
| r[expr.range.form.to-through] To inclusive | `..=b` | `RangeTo[T]` | the values up to and including `b`, with no start |
| r[expr.range.form.full] Full | `..` | `RangeFull` | every value, with no start and no end |

`std.ops` declares the range types in this shape:

```text type-fragment
pub struct Range[T]:
    pub start: T
    pub end: T
    pub inclusive: bool

pub struct RangeFrom[T]:
    pub start: T

pub struct RangeTo[T]:
    pub end: T
    pub inclusive: bool

pub struct RangeFull: pass
```

1. r[expr.range.declared.struct] `std.ops` declares the four range types as structs whose fields are public, as shown above. A range is a value, so copying one copies its fields, and a change to one copy leaves the other as it was.
2. r[expr.range.value.fields] A range expression builds the range type of its form, with its bounds as the fields: `a..b` is `Range { start: a, end: b, inclusive: false }`.
3. r[expr.range.inclusive-field] The `inclusive` field of a `Range` or `RangeTo` is `true` for a `..=` form and `false` for a `..` form, so `..=b` is `RangeTo { end: b, inclusive: true }`.
4. r[expr.range.not-prelude] The range types are not prelude names. Code that names one in a type imports it, as in `use std.ops.Range`, but a range expression needs no use.
5. r[expr.range.order] A range expression evaluates its start bound, then its end bound.
6. r[expr.range.no-check] Building a range never compares its bounds, so `5..2` is a valid, empty range.
7. r[expr.range.bound.numeric] Each bound must have an integer or a floating-point type, or be a type parameter bounded by `Integer` or `Float`. A bound of any other type is an error. Error: `type-mismatch`.
8. r[expr.range.bound.operands] The two bounds of `a..b` or `a..=b` are typed as the operands of a [binary numeric operator](04-type-system.md#binary-numeric-operators). A literal takes the other bound's type, and bounds of two types of one family are an error. Error: `type-mismatch`.
9. r[expr.range.bound.signedness] A signed and an unsigned bound are an error, as for a binary numeric operator. Error: `mixed-signedness`.
10. r[expr.range.element-type] The range's element type `T` is the bounds' common type, or the one bound's type for `a..`, `..b`, and `..=b`. `RangeFull` has no bound and no element type.
11. r[expr.range.expected] An expected range type gives each bound its element type as the bound's expected type, so `let r: Range[i64] = 0..10` has `i64` bounds.
12. r[expr.range.literal-bounds] With no expected type, literal bounds are one [literal class](04-type-system.md#r-types.literal.local.class): `0..3` is a `Range[usize]`, and `-3..3` is a `Range[i32]`.
13. r[expr.range.float-literal-bounds] Float literal bounds default as a float literal does, so `0.0..=1.0` and `0.5..2.0` are `Range[f64]`. Bounds of type `f32` make a `Range[f32]`.

```text mixed lang/expressions/range-expressions/range-bound-not-numeric.hd|lang/expressions/range-expressions/range-mixed-signedness.hd|lang/expressions/range-expressions/no-widening-range-bounds.hd
fn invalid(name: string, count: u32, limit: i32, large: i64) -> void:
    a := name..name    # error: type-mismatch
    b := count..limit  # error: mixed-signedness
    c := limit..large  # error: type-mismatch
```

> **Note.** `for` iterates `a..b`, `a..`, and `a..=b` of an integer type, as
> [Range Iteration](06-control-flow.md#range-iteration) states. A float range
> is not iterable. An index
> of a range type slices a string or a list with unsigned bounds, as
> [Slicing](#slicing) states. A `match` takes the range forms but `..b` and `..` as
> [range patterns](06-control-flow.md#range-patterns).

> **Why.** As in Rust, a range is an ordinary `std.ops` value. One syntax
> then serves loops, slicing, and any function that takes a range, with no
> separate `range` function.

> **Why.** Float bounds let a function that takes a range of floats read
> like one that takes integers, as `c.float(0.0..=1.0)` reads like
> `c.int(1..=6)`. Rust's range expressions also take float bounds and
> do not iterate them.

> **Why.** `a..b` and `a..=b` share one type, as `..b` and `..=b` do, so a
> function that takes a `Range[i64]` accepts both forms. The types still
> keep a range with no start, which is not iterable, apart from one with a
> start.

See also: [Range Syntax](02-grammar.md#range-syntax),
[Binary Numeric Operators](04-type-system.md#binary-numeric-operators).

## Binding Expressions

`:=` binds names inside an expression:

```text fragment lang/names/lexical-scopes/names-and-scopes.hd
if (size := input.len()) > 0:
    println(size)
```

1. r[expr.bind.one-name] `:=` introduces one inferred, non-reassignable name and evaluates to the initializer's value.
2. r[expr.bind.precedence] `:=` has the lowest precedence.
3. r[expr.bind.parens] Parentheses are required when a binding appears as an operand of another expression, as above.
> **Note.** Destructuring is a `let` statement, as in
> `let (a, b) = pair`, never a `:=` binding, as
> [`grammar.stmt.short-binding.let-only`](02-grammar.md#r-grammar.stmt.short-binding.let-only)
> states.

See also: [Binding Expressions](03-names-and-scopes.md#binding-expressions),
which defines the binding's scope.

## Comprehensions

A list comprehension builds a list from nested iteration:

```text fragment lang/expressions/comprehensions/collections.hd
pairs := [for x in xs for y in ys if x.id == y.owner_id => (x, y)]
```

1. r[expr.comp.list] A list comprehension evaluates clauses from left to right and appends one result for every path that reaches `=>`.
2. r[expr.comp.shape] A comprehension is equivalent in iteration shape to nested loops, with an `if` clause filtering at the exact point where it appears.
3. r[expr.comp.visibility] Names introduced by earlier clauses are visible to later clauses and the result.
4. r[expr.comp.capacity.source-hint] For a list comprehension with exactly one `for` and no `if`, the source cursor determines initial capacity. Use the lower bound from `Iterator.size_hint(&cursor)`.
5. r[expr.comp.capacity.hint-order] For that comprehension, the source is evaluated once. Then `into_iter` is called once when the source is iterable. Next `size_hint` is called once on the resulting cursor before its first `next` call.
6. r[expr.comp.capacity.hint-builder] The comprehension constructs its result once with `literal_with_capacity` of that lower bound, after the `size_hint` call and before the first `next` call. This also applies when a custom expected result type implements `FromListLiteral[T]`.
7. r[expr.comp.capacity.filtered-zero] A list comprehension with an `if` clause or more than one `for` clause constructs its result with initial capacity zero.

> **Why.** A size hint guides allocation. Each yielded item still goes through the builder.
> The same rule applies to user cursors and standard cursors, including
> cursors whose remaining count cannot fit in `usize`. A filter or
> another `for` clause may reduce the number of results to zero.

### Map Comprehensions

A map comprehension generates keys and values:

```text fragment lang/expressions/comprehensions/collections.hd
by_id := {for user in users if user.active => user.id: user}
```

1. r[expr.comp.map] A map comprehension evaluates the key and then the value for every successful path.
2. r[expr.comp.map.duplicate] Duplicate keys use the later generated value.

### Comprehension Restrictions

1. r[expr.comp.eager] Comprehensions are eager.
2. r[expr.comp.suspension] A comprehension follows the loops it abbreviates. So a bang call inside it is valid exactly where it would be valid in those loops: in a [driver context](11-requirements-and-suspension.md#r-req.bang.driver-forms). Outside one it is an error. Error: `bang-call-outside-suspension`.
3. r[expr.comp.suspension.sequential] The bang calls of a comprehension run one at a time, in the order the loops reach them. Each call completes before the comprehension evaluates any later clause, guard, key, or element.
4. r[expr.comp.no-jumps] `return`, `break`, and `continue` are not valid inside a comprehension.
5. r[expr.comp.no-let] There is no comprehension `let` clause.

```text mixed lang/expressions/comprehensions/bang-call-in-comprehension.hd|lang/expressions/comprehensions/comprehension-bang-calls.hd
fn fetch!(id: i32) -> string: "user"

fn names!(ids: List[i32]) -> List[string]:
    [for id in ids => fetch!(id)]

fn invalid(ids: List[i32]) -> List[string]:
    [for id in ids => fetch!(id)]  # error: bang-call-outside-suspension
```

> **Note.** Postfix `?` inside a comprehension returns from the nearest
> enclosing function or closure, as it would from the loop. The
> comprehension then stops: it evaluates no later clause, guard, or
> element.

In place of a `let` clause, use a parenthesized `:=` binding in a guard or
result expression:

```text fragment lang/expressions/comprehensions/collections.hd
sizes := [for user in users
          if (size := user.name.len()) > 0
          => size]
```

## Closures And Control Expressions

1. r[expr.closure] Closures are expressions described in [Functions](07-functions.md).
2. r[expr.control] `if`, `match`, and loops are value-capable expressions described in [Control Flow](06-control-flow.md).

```hd complete
fn demo(flag: bool) -> i32:
    let apply: fn(i32) -> i32 = fn(x: i32) -> i32: x * 2
    let f: fn(i32) -> i32 = if flag: apply else: fn(x: i32) -> i32: x
    f(+21)
```

## Unsupported Expression Extensions

1. r[expr.unsupported.custom-operators] hd-lang has no user-defined operator symbols, and no overloading of the operators that [`expr.op.not-overloaded`](#r-expr.op.not-overloaded) lists.
2. r[expr.unsupported.chaining] hd-lang has no comparison chaining.
3. r[expr.unsupported.any-fallback.reference-values] hd-lang has no fallback conversion of heterogeneous literals to `&dyn Any`.
4. r[expr.unsupported.try-mapping] Postfix `?` has no mapping clause.
5. r[expr.unsupported.try-mapping.explicit] A site that needs a different error conversion maps the `Result` explicitly before `?`. One way is a function that takes a single-payload variant constructor as its mapper.

```text mixed lang/grammar/expressions/chained-comparison.hd
fn inside(value: i32) -> bool:
    0 < value < 10   # error: comparison-chaining
```

See also: [Enum Declarations](08-data-and-enums.md#enum-declarations).
