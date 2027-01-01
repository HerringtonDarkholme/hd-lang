# Values And References

Status: language specification draft.

This chapter defines reference types and reference expressions: their syntax, their typing, and what they do at run time. A **reference type** is a counted reference type, `*T` or `*mut T`, or a local reference type, `&T` or `&mut T`. Its values refer to a `T` that lives elsewhere.

`*T` and `&T` read the `T` they refer to, and `*mut T` and `&mut T` also write it. A **counted reference** may be stored, returned, and captured. A **local reference** is lent to a call and never kept past it.

`&e` and `&mut e` make local references. A counted reference refers to an object that `box` makes, which holds a copy of a value.

```hd fragment
struct Body:
    pos: Point
    vel: Point

fn drift(body: &mut Body, step: &Point) -> void:
    body.pos = *step

fn spawn(pos: Point) -> *mut Body:
    box(Body { pos: pos, vel: Point { x: 0, y: 0 } })
```

## Reference Types

A reference type is `*`, `*mut`, `&`, or `&mut` followed by a type.

```hd fragment
fn first(items: List[*Point]) -> Option[*mut Point]:
    .None

fn each(f: fn(&Point) -> *mut Point, pending: *Point?) -> void: pass
```

1. r[ref.type.forms] `&T` is a local reference type, and `&mut T` is a writable local reference type. The operand `T` is a named, `dyn`, tuple, or grouped type, or a counted reference type with no parentheses: `&*T`, `&*mut T`, and `&mut *T`.
2. r[ref.type.counted-forms] `*T` is a counted reference type, and `*mut T` is a writable counted reference type. Their operand is a named, `dyn`, tuple, or grouped type.
3. r[ref.type.kinds] Counted and local are the two kinds of reference. A rule of this chapter that says "a reference" holds for both kinds.
4. r[ref.type.kinds.elsewhere] Other chapters use `&T` or `&mut T` in rules for reading, writing, matching, comparing and printing references. These rules also cover `*T` and `*mut T`.
5. r[ref.type.local-uncounted] A local reference counts nothing at run time: making, copying, or ending one changes no count. Only a counted reference holds a count of the object it refers to.
6. r[ref.type.position] A counted reference type may appear wherever a type may. This includes a parameter, a result, a field, a binding annotation, a type argument, and a function type's parameters and result.
7. r[ref.type.optional] `?` applies to the whole reference type: `*T?` is an optional `*T`.
8. r[ref.type.group] To refer to an optional, to a local reference, or from a counted reference to another reference, group the operand: `&(T?)`, `&(&T)`, and `*(*T)`. `&(*T)` is the same type as `&*T`.
9. r[ref.type.no-nesting] `&&T` is a syntax error, because `&&` is one token. So are `&mut mut T`, `mut &T`, and `*&T`. Error: `syntax-error`.
10. r[ref.type.counted-no-nesting] `**T` is a syntax error too, because `**` is one token, so a counted reference to one is written `*(*T)`. So are `*mut mut T` and `mut *T`. Error: `syntax-error`.
11. r[ref.type.no-function] `&` never directly precedes `fn`: `&fn() -> i32` and `&mut fn() -> i32` are errors. Error: `syntax-error`.
12. r[ref.type.counted-no-function] `*` never directly precedes `fn` either: `*fn() -> i32` and `*mut fn() -> i32` are errors. Error: `syntax-error`.
13. r[ref.type.distinct] `&T` and `&mut T` are distinct types. Each is invariant in `T`: `&A` is `&B` only when `A` is `B`.
14. r[ref.type.kind-distinct] `*T` and `*mut T` are distinct types, and distinct from `&T` and `&mut T`. Each is invariant in `T`.
15. r[ref.type.kind-impl] An implementation for a reference type covers that kind only. One for `*T` does not cover `&T`, and one for `&T` does not cover `*T`; so too for `*mut T` and `&mut T`. Using a `&T` where only `*T` implements a bound is an error. Error: `unsatisfied-trait-bound`.
16. r[ref.type.any-ref] A reference type implements `AnyRef`.
17. r[ref.type.dyn] `&dyn Tr` and `&mut dyn Tr` are trait value references, whose conversions and members [Trait Value References](09-traits.md#trait-value-references) states.
18. r[ref.type.dyn-counted] For the counted trait value references `*dyn Tr` and `*mut dyn Tr`, see [`trait.dyn.ref.counted`](09-traits.md#r-trait.dyn.ref.counted). They have the same members and conversions, with `*` replacing `&` on both sides of each conversion.
19. r[ref.type.dyn.no-fn] `Fn` has no trait-value reference form, so local and counted `dyn Fn` references are errors. Error: `invalid-dyn-type`.
20. r[ref.type.dyn.no-fn-mut] `FnMut` has no trait-value reference form either. Error: `invalid-dyn-type`.

> **Why.** A counted `*T` holds a count and a local `&T` holds none, so
> one compiled body cannot serve both kinds. As in Rust, an implementation
> for one reference type covers that type alone, and code that needs both
> kinds writes both implementations.

```text error-fragment lang/references/reference-types/reference-impl-covers-only-its-kind.hd|lang/references/reference-types/reference-type-and-and.hd|lang/references/reference-types/reference-type-mut-before-reference.hd|lang/references/reference-types/reference-type-function.hd|lang/references/reference-types/counted-reference-type-power.hd|lang/references/reference-types/fn-trait-dyn.hd|lang/references/reference-types/fn-mut-dyn.hd
use std.ops.{Fn, FnMut}

trait Named:
    fn name(&self) -> string

impl Named for *Point:
    fn name(&self) -> string: "point"

fn label[T < Named](value: T) -> string: value.name()

fn bad_kind(p: &Point) -> string: label(p)  # error: unsatisfied-trait-bound
fn bad_and(p: &&Point) -> void: pass  # error: syntax-error
fn bad_mut(p: mut &Point) -> void: pass  # error: syntax-error
fn bad_fn(f: &fn() -> i32) -> void: pass  # error: syntax-error
fn bad_power(p: **Point) -> void: pass  # error: syntax-error
fn bad_dyn(f: &dyn Fn(i32) -> i32) -> void: pass  # error: invalid-dyn-type
fn bad_dyn_mut(f: &mut dyn FnMut(i32) -> i32) -> void: pass  # error: invalid-dyn-type
```

See also: [Modifiers, Optionality, And Grouping](02-grammar.md#modifiers-optionality-and-grouping).

## Reference Expressions

A reference expression is a prefix operator and its operand. `&e` and `&mut e` make a reference, and `*e` reads through one.

```hd fragment
fn demo(r: &mut Point, items: List[Point], i: i32) -> void:
    inspect(&items[i])
    edit := &mut r.x
    copy := *r
    *r = Point { x: 1, y: 2 }
    made := &Point { x: 3, y: 4 }
```

1. r[ref.expr.make] `&e` and `&mut e` are prefix expressions. Their operand is a `unary_expression`.
2. r[ref.expr.literal] A data expression is an ordinary operand, so `&Point { x: 1, y: 2 }` and `&mut Box::[i32] { value: 1 }` are reference expressions around a literal.
3. r[ref.expr.deref-operand] `*e` is a prefix expression. Its operand is a postfix expression, another `*e`, or a prefix expression such as `&x` or `-x`.
4. r[ref.expr.deref.target] `*e` may be the left side of `=` and of a compound assignment, as in `*r = v` and `*r += 1`.
5. r[ref.expr.star-binary] `*` is a prefix operator only. Between two operands it stays multiplication, and `*=` stays compound assignment.

## Precedence

The prefix `&` and `&mut` bind like the prefix `!` and the unary `-`. The prefix `*` binds like a postfix suffix, tighter than `**`.

1. r[ref.prec.binary-tighter] `&` and `&mut` are `unary_expression` operators. They bind more tightly than every binary operator except `**`, and less tightly than every postfix suffix.
2. r[ref.prec.deref] `*` binds more tightly than every binary operator, `**` included, and less tightly than every postfix suffix.
3. r[ref.prec.postfix] The operand includes the postfix suffixes after it. `&a.b[i]` is `&(a.b[i])`, and `*r.x` is `*(r.x)`.
4. r[ref.prec.group] To dereference before a suffix, group the operand: `(*r).x`.
5. r[ref.prec.power-ref] The operand of `&` and `&mut` includes `**`, as for unary `-`. `&x ** 2` is `&(x ** 2)`.
6. r[ref.prec.power-deref] The operand of `**` may be a dereference. `*r ** 2` is `(*r) ** 2`, and `2 ** *r` is `2 ** (*r)`.
7. r[ref.prec.nested] Prefix operators nest from the right. `&*r` is `&(*r)`, `*&x` is `*(&x)`, and `-*r` is `-(*r)`.
8. r[ref.prec.operand-position] A `&` or `*` that begins an operand is a prefix operator. After an operand it is the binary bitwise and or multiplication, so `a & &b` is `a & (&b)`.

```hd fragment lang/references/precedence/reference-precedence.hd
fn precedence(r: &mut Point, items: List[Point], i: i32, a: i32, b: i32) -> void:
    inspect(&items[i].x)  # inspect(&(items[i].x))
    two := *r.x         # *(r.x)
    three := (*r).x     # a field of the value
    four := a & &b      # bitwise and of a with a reference
    five := a * *b      # multiplication of a by a dereference
    six := *r ** 2      # (*r) ** 2
    seven := &r ** 2    # &(r ** 2)
```

> **Why.** A reader who knows `-a.b` and `!a.b` already knows `&a.b`. A
> dereference reads a value, so `*r ** 2` squares the value `*r`, as
> `r.x ** 2` squares a field.

## Operator Tokens

1. r[ref.token.and-and] `&&` is the logical and operator and nothing else. `&&x` is a syntax error, so a reference to a reference is written `& &x` or `&(&x)`. Error: `syntax-error`.
2. r[ref.token.caret] `^` is only the exclusive-or operator. It has no prefix form and no meaning in a type. Error: `syntax-error`.
3. r[ref.token.and-bound] In a generic bound list, `&` still joins bounds, as in `T < Display & Debug`.

```hd complete
fn tokens(a: bool, b: bool, x: i32, y: i32) -> void:
    both := a && b
    bits := x & y
    flip := x ^ y
```

```text mixed lang/references/operator-tokens/reference-expression-and-and.hd|lang/references/operator-tokens/caret-prefix-expression.hd
fn bad_expr(x: i32) -> void:
    r := &&x  # error: syntax-error
    s := ^x  # error: syntax-error
```

See also: [Unary And Binary Operators](05-expressions.md#unary-and-binary-operators).

## Places And New Objects

`&e` and `&mut e` make a local reference: to `e` when `e` is a place, and to a new object holding a copy of `e` otherwise.

```hd complete
struct Point:
    x: i32
    y: i32

fn make() -> Point:
    Point { x: 1, y: 2 }

fn demo() -> i32:
    let mut p = Point { x: 0, y: 0 }
    r := &mut p        # refers to p, as a local &mut Point
    r.x = 5            # p.x is now 5
    q := &mut p.y      # refers to the field y of p
    *q = 7             # p.y is now 7
    n := &make()       # a new object holding the result
    m := &mut Point { x: 3, y: 4 }  # a new object
    p.x + n.y + m.x
```

1. r[ref.place.forms] Locals and parameters of any binding form, and top-level bindings, are places for `&` and `&mut`. A struct field of a place and a value reached through a reference are places too.
2. r[ref.place.through] `*r` with a reference `r` is a place, and so is a field read through `r`, such as `r.x`. The reference `r` is evaluated once, when the reference to the place is taken.
3. r[ref.place.element] A list element and a map value are places too. A reference to one is an [element reference](#element-references), which lives for one call.
4. r[ref.expr.place] `&e` and `&mut e` on a place refer to that place. A later write to the place, through any path, is seen through the reference.
5. r[ref.expr.allocate] `&e` and `&mut e` on any other expression evaluate `e` and refer to a new object that holds the value. Each evaluation makes a new object.
6. r[ref.expr.allocate.writable] A new object is writable, so `&mut T { ... }` and `&mut make()` are valid.
7. r[ref.expr.kind.always-local] `&e` is always a local reference `&T`, and `&mut e` a `&mut T`, where `T` is the type of `e`. The expected type never makes it counted.
8. r[ref.expr.kind.no-counted] `&e` or `&mut e` where a counted reference type is expected is an error, as [`ref.local.escape.counted`](#r-ref.local.escape.counted) states. Error: `local-reference-escapes`.
9. r[ref.expr.kind.no-counted.advice] The diagnostic tells the writer to box the value at its declaration, as `p := box(Point { x: 0 })`. It offers no fix-it, since boxing at the use would copy the value.
10. r[ref.place.alias] Two references to one place, or two copies of one reference, see each other's writes.
11. r[ref.place.receiver.local] A call of a `&self` or `&mut self` method on a place takes a local reference to it, as `&` and `&mut` would.
12. r[ref.place.receiver.counted] A call of a `*self` or `*mut self` method on a place is an error, as [`fn.method.counted-self.place`](07-functions.md#r-fn.method.counted-self.place) states. [Reference Receivers](07-functions.md#reference-receivers) states the rules of both calls.
13. r[ref.place.tuple-element] A tuple element of a place is a place for `&` and `&mut`, as a struct field is: `&mut pair._1` refers to the element inside `pair`. The rules this chapter states for a field reference apply to it.

```text mixed lang/references/places-and-new-objects/reference-expression-to-counted-parameter.hd|lang/references/places-and-new-objects/reference-expression-counted-result.hd
struct Point:
    x: i32

fn keep(p: *mut Point) -> void: pass

fn invalid() -> *Point:
    let mut p = Point { x: 0 }
    keep(&mut p)  # error: local-reference-escapes
    &p  # error: local-reference-escapes
```

> **Why.** A reference to a value that is not a place still needs storage
> to refer to. It gets a new object, as Go's `&T{...}` does. Sharing
> beyond one call starts with [`box`](#boxes), so `&` never decides between
> a local and a counted reference.

## Boxes

`box(e)` makes a new object that holds a copy of the value of `e`, and returns a counted reference to it.

```hd complete
struct Point:
    x: i32
    y: i32

struct Holder:
    point: *mut Point

fn demo() -> i32:
    shared := box(Point { x: 0, y: 0 })  # a new object, as a *mut Point
    holder := Holder { point: shared }    # the holder shares the object
    shared.x = 5                          # holder.point.x is now 5
    let view: *Point = shared             # the same object, read-only
    let mut p = Point { x: 1, y: 1 }
    copy := box(p)                        # a new object holding a copy of p
    p.x = 9                               # copy.x is still 1
    holder.point.x + view.x + copy.x      # 11
```

1. r[ref.box.declaration] `std.core` declares `box` as `@intrinsic pub fn box[T](value: T) -> *mut T`, and the prelude supplies it. The declaration is ordinary hd, and the compiler supplies only its body.
2. r[ref.box.check] A `box` call is checked by the plain call rules. Thus `T` is inferred from the argument and the expected type as for any generic call.
3. r[ref.box.new] `box(e)` evaluates `e` once and returns a `*mut T` to a new object that holds the value. Each call makes a new object.
4. r[ref.box.value] The new object holds the value: a copy when its type is `Copy`, and the moved value otherwise. When `e` is a place of a `Copy` type, a later write to that place is not seen through the result. A write through the result does not change the place.
5. r[ref.box.weaken] The result converts by the rules of [Conversions](#conversions) and [Trait Value References](09-traits.md#trait-value-references), so it may be used where `*T` or `*mut dyn Tr` is expected.
6. r[ref.box.local] When the type of `e` holds a local reference, so does the type of `box(e)`, by [`ref.local.holding.counted`](#r-ref.local.holding.counted). The result is then local: it follows every rule of [Local References](#local-references), as a `List[&T]` does.
7. r[ref.box.object] Every counted reference refers to a whole object: one that `box` made, or one that another rule names as a new object. No expression makes a counted reference to a local, a parameter, a top-level binding, a field, or an element.
8. r[ref.box.lifetime] A counted reference keeps the object it refers to alive. It may outlive the block that made it, and may be returned.
9. r[ref.box.root] Follow a live local reference's place to the first counted reference. The local or parameter holding it is the **root** and stays alive until the local reference's last use. Its release, or a move of its value, waits for that use, in a suspending function's frame too.
10. r[ref.count.pointer] A local reference whose place passes through a counted reference keeps nothing alive. Its root keeps the object alive ([`ref.box.root`](#r-ref.box.root)), and a replacement through another alias panics ([`ref.excl.alias.conflict`](#r-ref.excl.alias.conflict)).
11. r[ref.count.local] A local reference is an address that keeps nothing alive. The local, parameter, field, element or object it points into outlives it ([Local Scope](#local-scope)).
12. r[ref.count.new-object] The new object that `&e` makes ([`ref.expr.allocate`](#r-ref.expr.allocate)) lives until the last use of the reference that made it and of every copy of that reference.

```text mixed lang/references/boxes/box-local-reference.hd|lang/modules/prelude/box-prelude-shadow.hd
struct Point:
    x: i32

struct Holder:
    point: *(&Point)  # error: local-reference-escapes

fn shadow() -> void:
    box := Point { x: 1 }  # error: prelude-name-shadow
```

> **Note.** No counted reference refers to a field, so no function hands
> out a writable reference into a field of its parameter. The reference `&mut pair.left`
> is local and cannot be returned. A field that several holders share is
> declared `*mut T` and holds a box, as a Swift class field holds a
> reference. `&mut pair.left` still lends the field for one call.

> **Why.** Every counted reference starts at an object. The runtime
> counts and frees whole objects and never follows a reference into the
> middle of one. A box copies, as Go's `new` and OCaml's `ref` do, so
> sharing starts where the value is boxed, not where it is used.

See also: [Prelude Functions](10-modules.md#prelude-functions),
[Captured References](#captured-references).

## Writable Places Of References

`&mut e` on a place needs the place to be writable.

1. r[ref.place.writable] `&mut e` on a place requires a writable place. A `let mut` local, a `mut` parameter, `mut self`, and a value reached through a writable reference, `*mut` or `&mut`, are writable. A struct field of a writable place is writable too.
2. r[ref.place.writable.top-level] A top-level binding is writable when it is bound with `let mut`.
3. r[ref.place.writable.collection] `&mut` of a list or a map value in a writable place is valid. A change through the reference changes that place.
4. r[ref.place.writable.enum] `&mut` of an enum value in a writable place is valid: a `let mut` local, a `mut` parameter, or a struct field of one. `*r = v` through `&mut E` replaces the whole value. A copied payload binding is no place (`ref.match.copy`), so `&mut` of one is an error by the rows below.
5. r[ref.place.shared-any] `&e` needs no writable place: it may refer to a `:=` binding, a plain `let` binding, or a value parameter.

`&mut` of a place that is not writable is an error, by what holds the place:

| Rule | The place is held by | Error |
| --- | --- | --- |
| r[ref.place.not-writable.using-split] Short binding | a `:=`, `using`, or `using!` binding | `non-reassignable-binding` |
| r[ref.place.not-writable.param] Parameter | a value parameter or `self` that is not `mut` | `non-reassignable-parameter-binding` |
| r[ref.place.not-writable.let] Plain `let` | a `let` binding without `mut` | `not-writable` |
| r[ref.place.not-writable.shared-referent] Read-only reference | the value directly referred to by a read-only reference, `*T` or `&T` | `not-writable` |

6. r[ref.place.not-writable.fix] For a plain `let` binding and a value parameter, the diagnostic's fix-it writes `mut` before the binding's name.

```text mixed lang/references/writable-places-of-references/reference-mut-from-plain-let.hd|lang/references/writable-places-of-references/reference-mut-from-short-binding.hd|lang/references/writable-places-of-references/reference-mut-from-value-parameter.hd
fn invalid(count: i32) -> void:
    let total = 0
    r := &mut total  # error: not-writable
    fixed := 1
    s := &mut fixed  # error: non-reassignable-binding
    t := &mut count  # error: non-reassignable-parameter-binding
```

See also: [Writable Places](04-type-system.md#writable-places).

## Conversions

A writable reference converts to a read-only one, and a counted reference lends itself as a local one.

1. r[ref.convert.weaken] A writable reference converts implicitly to the read-only one of its kind: `*mut T` to `*T`, and `&mut T` to `&T`. A `*mut T` also converts to `*T?` where an optional is expected. The conversion makes no new reference: both refer to the same place.
2. r[ref.convert.lend] A counted reference converts implicitly to a local one where a local reference is expected: `*T` to `&T`, and `*mut T` to `&mut T` or `&T`. Both refer to the same place.
3. r[ref.convert.lend.loan] Converting a `*mut T` to `&mut T` takes an exclusive run-time loan on the whole object it refers to, for the `&mut`'s lifetime. Converting it to `&T` takes a shared loan. Each holds as a dereference in a reference's path does under [`ref.excl.alias.call-loan`](#r-ref.excl.alias.call-loan), so a conflicting access through another `*mut` panics. Panic: `borrow-conflict`.
4. r[ref.convert.no-upgrade] A read-only reference, `*T` or `&T`, never converts to a writable one, `*mut T` or `&mut T`. Using one where a writable reference is expected is an error. Error: `mutable-upgrade`.
5. r[ref.convert.no-counted] A local reference never converts to a counted one, as [`ref.local.escape.counted`](#r-ref.local.escape.counted) states.
6. r[ref.convert.listed-only] Reference conversions are limited to this section and [Trait Value References](09-traits.md#trait-value-references).
7. r[ref.convert.readonly-covariant] A readonly container reference permits `*mut U` to `*U` weakening through covariant container arguments and tuple elements.
8. r[ref.convert.readonly-payload] The same weakening enters an enum argument beneath a readonly reference when every field mentioning that type parameter is exactly the parameter. That parameter is a whole payload or shared field, as `T` is in `Option[T]`. A parameter inside a field's type, as in `*mut T` or `List[T]`, keeps its declared variance.
9. r[ref.convert.readonly-invariant] The conversion preserves invariant arguments and the operands of mutable references retained in the target.
10. r[ref.convert.readonly-representation] The conversion preserves representation and reference identity, without copying elements or inserting wrappers.

```text mixed lang/references/conversions/reference-shared-to-mut-argument.hd|lang/references/conversions/reference-shared-to-mut-result.hd
fn edit(r: &mut i32) -> void:
    *r += 1

fn view(r: &i32) -> i32:
    *r

fn invalid(r: *i32) -> *mut i32:
    edit(r)  # error: mutable-upgrade
    r        # error: mutable-upgrade
```

## Local References

A local reference, `&T` or `&mut T`, is lent to a call. A function may read and write through it, and pass it on, but never keep it.

```hd complete
struct Point:
    x: i32
    y: i32

struct Holder:
    point: *mut Point

fn nudge(p: &mut Point) -> void:
    p.x += 1

fn bump(p: &mut Point) -> void:
    q := p              # a local binding of a local reference
    nudge(q)            # passed on to a &mut parameter

fn demo(h: Holder) -> i32:
    let mut origin = Point { x: 0, y: 0 }
    nudge(&mut origin)  # a local reference argument
    let r: &mut Point = &mut origin  # local: the annotation expects &mut
    bump(r)
    nudge(h.point)      # a *mut Point lends itself as a &mut Point
    origin.x
```

1. r[ref.local.uses] A local reference may be the value of a parameter, a local binding, a call argument, or a receiver.
2. r[ref.local.argument] Passing a local reference to a `&T` or `&mut T` parameter is valid, so a function may pass on what it was lent.
3. r[ref.local.holding] A local reference type **holds** a local reference. A tuple, optional, generic instance or type alias also holds one if its type or a type argument holds one.
4. r[ref.local.holding.counted] A counted reference type, `*T` or `*mut T`, holds a local reference when `T` holds one.
5. r[ref.local.self.keep] A `&self` or `&mut self` receiver is a local reference, so these rules apply to `self` in such a method. A method that keeps `self` takes `*self` or `*mut self` ([Reference Receivers](07-functions.md#reference-receivers)). A `&self` method may still return a value that depends on `self` ([Dependent Results](#dependent-results)).
6. r[ref.local.escape.counted] A local reference never converts to a counted one. Using one where a counted reference is expected, as for a `*T` parameter or field, is an error. Error: `local-reference-escapes`.
7. r[ref.local.pointer-root] A reference made through a `*T` or `*mut T` borrows the place the pointer was read from. This includes a pointer lent as a `&T` or `&mut T`. A function may return the reference when that place has the result's source ([`ref.dep.return`](#r-ref.dep.return)). The result holds each run-time loan on the path until its last use ([`ref.excl.alias.loan`](#r-ref.excl.alias.loan)).

   The function may neither store the reference into a place the caller reaches nor capture it in a closure that outlives the call. Error: `local-reference-escapes`.

```text complete
struct Node:
    v: i32

struct Holder:
    item: *mut Node

impl Holder:
    fn get(&self) -> &mut Node:
        &mut *self.item    # the result holds the exclusive loan
    fn get_ptr(&self) -> *mut Node:
        self.item          # valid: the caller takes its own loan
```

> **Why.** The source keeps the pointer alive. Another pointer may still
> reach the same object. The loan travels with the result so a conflicting
> access through that alias panics until the result's last use.

A local reference escapes when it reaches one of these positions, and each is an error:

| Rule | A local reference | Example | Error |
| --- | --- | --- | --- |
| r[ref.local.escape.field] Field | is stored in a struct field or an enum payload field, or a field's declared type holds one | `point: &Point` | `local-reference-escapes` |
| r[ref.local.escape.element] Collection element | is stored as an element of a list, a map, or a set whose element type holds no local reference, by a literal or a method such as `push` | `points.push(p)` | `local-reference-escapes` |
| r[ref.local.escape.top-level] Top-level binding | is bound by a top-level binding | `let origin_ref: &Point = &origin` | `local-reference-escapes` |
| r[ref.local.escape.fn-value-result] Function value result | is the result of a function value whose type gives it no source among the inputs, as for a method bound to its receiver | `p::x_ref` for `fn x_ref(&self) -> &i32` | `local-reference-escapes` |
| r[ref.local.escape.fn-capture] Function value capture | is captured by a closure or a bound method reference whose value is a `fn(...)` value, a captured `self` included | `keep(fn() -> i32: p.x)` | `local-reference-escapes` |
| r[ref.local.escape.trait-argument] Trait argument | is a type argument of a trait or a trait value, written or inferred | `dyn Store[&Point]` | `local-reference-escapes` |

8. r[ref.local.escape.position-message] The diagnostic's message names the position the reference escapes to, a row of the table above or a counted reference.
9. r[ref.local.fn-static] A `fn(...)` value holds no local reference, so it may be stored, returned and copied wherever its type may.
10. r[ref.local.escape.fn-capture.fix] The diagnostic offers two fix-its: the callee's parameter as `impl Fn(...)`, and a copy of the referent bound before the closure.
11. r[ref.local.escape.fn-capture.fix-callee] The callee fix-it is offered only when the callee is declared in the checked package.
12. r[ref.local.escape.fn-capture.fix-copy] The copy fix-it is offered only when the closure does not write through the reference.

```text mixed lang/references/local-references/local-reference-escapes-field.hd|lang/references/local-references/local-reference-escapes-top-level.hd|lang/references/local-references/local-reference-escapes-element.hd|lang/references/local-references/local-reference-escapes-bound-method-result.hd|lang/references/local-references/local-reference-escapes-capture.hd|lang/references/local-references/local-reference-escapes-trait-argument.hd
use std.ops.Fn

struct Point:
    x: i32

struct Holder:
    point: &Point  # error: local-reference-escapes

origin := Point { x: 0 }
let origin_ref: &Point = &origin  # error: local-reference-escapes

fn keep(points: &mut List[*Point], p: &Point) -> void:
    points.push(p)  # error: local-reference-escapes

impl Point:
    fn x_ref(&self) -> &i32:
        &self.x

fn bound(p: Point) -> i32:
    f := p::x_ref  # error: local-reference-escapes
    *f()

fn reader(p: &Point) -> fn() -> i32:
    fn() -> i32: p.x  # error: local-reference-escapes

fn hold(f: fn() -> i32) -> fn() -> i32:
    f  # valid: a `fn(...)` value holds no local reference

fn call_now(f: impl Fn() -> i32) -> i32:
    f()

fn borrowed(p: &Point) -> i32:
    call_now(fn() -> i32: p.x)  # valid: an `impl Fn` parameter may borrow

fn copied(p: &Point) -> fn() -> i32:
    p := *p  # the copy fix-it
    hold(fn() -> i32: p.x)  # valid: the closure captures a copy
```

> **Why.** Most references are lent for one call, as Swift's `inout`
> parameters are. A counted reference is a separate ownership choice, not
> a mechanical repair for a local reference that escapes. A `fn(...)` value
> may be stored anywhere its type may. A borrowing closure therefore goes to
> a type parameter instead, as Rust's `impl Fn` and Swift's non-escaping
> closures do. A function type needs no lifetime for its captures.

See also: [Captured References](#captured-references),
[Reference Receivers](07-functions.md#reference-receivers).

## Dependent Results

A function's result may hold a local reference that it borrows from its receiver or a parameter, its **source**. Such a result is a **dependent result**.

```hd complete
struct User:
    name: string
    tags: List[string]

impl User:
    fn name(&self) -> &string:          # depends on self
        &self.name

    fn tags_mut(&mut self) -> &mut List[string]:
        &mut self.tags

    fn named(&mut self, name: string) -> &mut User:
        self.name = name
        self

fn tagged(u: &User) -> &List[string]?:  # one reference position: depends on u
    if u.tags.len() > 0: .Some(&u.tags) else: .None

fn demo(u: &mut User) -> void:
    n := u.name()        # n borrows all of u while it is used
    t := u.tags_mut()
    t.push("x")          # writes u.tags in place
```

1. r[ref.dep.result] A function's or a method's result type may hold a local reference. Examples include `&T`, `&mut T`, a tuple of them, or an instance of a generic struct or enum, such as `&T?` or `Result[&T, E]`.
2. r[ref.dep.result.opaque] An opaque result type that borrows is a dependent result too, and its hidden value follows these rules ([Opaque Results That Borrow](04-type-system.md#opaque-results-that-borrow)).
3. r[ref.dep.position] Each `&` or `&mut` in a parameter's type is one **reference position**: in `&self`, in `p: &T`, in `opt: &T?`, and in each element of `pair: (&A, &B)`. A `&` inside a function type is none.
4. r[ref.dep.elide] In a signature that writes no lifetime, a dependent result's source is `self` when the receiver is `&self` or `&mut self`. Otherwise it is the parameter of the one reference position.
5. r[ref.dep.elide.none] In a signature that writes no lifetime, a dependent result with no reference receiver and no reference position is an error. Error: `reference-result-without-source`.
6. r[ref.dep.elide.ambiguous] In a signature that writes no lifetime, a dependent result with no reference receiver and two or more reference positions is an error. Error: `ambiguous-reference-source`.
7. r[ref.dep.return] Every value a function returns, by `return` or as its body's value, may depend only on its source. Error: `local-reference-escapes`.
8. r[ref.dep.return.message] The diagnostic's message names the root the value depends on, as a local, a parameter's own storage, or another parameter. It has no fix-it.
9. r[ref.dep.call] A call's dependent result depends on what its source argument depends on.
10. r[ref.dep.call.local] The result is a local reference value of the caller, so every rule of [Local References](#local-references) applies to it. The caller may return it only as [`ref.dep.return`](#r-ref.dep.return) allows.
11. r[ref.dep.call.pointer] A dependent result whose source argument is a `*T` or `*mut T` is a local reference to that argument's root, like `&*p`. The root is the local or parameter the pointer came from. So after `r := boxed.slot()` or `r := borrow(boxed)`, a write through `boxed` while `r` is in use is an error ([`ref.excl.call`](#r-ref.excl.call)). So is a use of `r` outside the scope of the local `boxed` ([`ref.dep.scope`](#r-ref.dep.scope)). Error: `conflicting-access` for the write, `local-reference-outlives-local` for the use.
12. r[ref.dep.trait] An impl's method has the source of the trait method it implements. A call through a bound, an impl, or a trait value reference takes its source from the trait's signature.
13. r[ref.dep.store] A value that holds a local reference, stored through a reference, must land in a place of the function. A store into a place the caller owns, as through `out: &mut (&T)`, is an error, unless the place's type names the value's lifetime ([`ref.lifetime.store`](#r-ref.lifetime.store)). Error: `local-reference-escapes`.
14. r[ref.dep.caller] While a dependent result is in use, the caller may read its source. It may write the source only as [Writes While Borrowed](#writes-while-borrowed) allows. A read through the result sees the source's current value.
15. r[ref.dep.temporary] A dependent result of a call on a temporary, as in `make().name()`, keeps the temporary alive while the result is in use.
16. r[ref.dep.suspension] A suspension, the `Suspend[R]` of a bang call made without `!`, holds every reference that its call's arguments hold, the receiver's included. It holds them in one position of its own, after the positions of `R`.
17. r[ref.dep.suspension.local] A suspension that holds a local reference is a local reference value of the caller. Thus every rule of [Local References](#local-references) and [`ref.dep.return`](#r-ref.dep.return) applies to it. Error: `local-reference-escapes`.
18. r[ref.dep.suspension.output] Each position of `R` depends on what the call's result would depend on with `!`, by [`ref.dep.call`](#r-ref.dep.call).
19. r[ref.dep.suspension.counted] A suspension retains a counted reference that its call lends, by itself or as the trait value behind it, by [`ref.box.lifetime`](#r-ref.box.lifetime). So it holds no origin for that argument.
20. r[ref.dep.suspension.result] A `Suspend[R]` in a declared result type has that position too. It depends on the one lifetime of the parameters' positions, or on every parameter under two or more. With no parameter position, it depends on nothing.
21. r[ref.dep.suspension.lifetime] `Suspend` takes one optional lifetime argument after its result type, as in `Suspend[R, 'a]`. It names the suspension's own position, as a lifetime struct's argument names one of the struct's positions ([`ref.lifetime.struct.position`](#r-ref.lifetime.struct.position)). More than one is an error. Error: `argument-count`.
22. r[ref.dep.suspension.lifetime.field] A field typed `Suspend[R, 'a]` in a lifetime struct may hold a suspension that holds `'a` data. A field that writes no lifetime for its suspension holds one that holds no local reference.
23. r[ref.dep.suspension.store] A suspension that holds a local reference never reaches a box, a provider, a host call or a top-level binding. Nor can it reach a struct field that is neither of a type parameter nor written with a lifetime. A list, a map, a tuple, or an optional keeps it in its own positions. Error: `local-reference-escapes`.

```hd complete
fn count!(s: &string) -> usize:
    s.len()

fn later(s: &string) -> Suspend[usize]:  # holds what s refers to
    count(s)

fn now!() -> usize:
    local := "x"
    count!(&local)

struct Pending['a]:
    task: Suspend[usize, 'a]

fn soon(s: &string) -> Pending:  # holds what s refers to
    Pending { task: count(s) }
```

```text mixed lang/references/dependent-results/dependent-result-without-source.hd|lang/references/dependent-results/dependent-result-ambiguous.hd|lang/references/dependent-results/dependent-result-value-parameter.hd|lang/references/dependent-results/dependent-result-store-caller-place.hd|lang/references/dependent-results/suspension-holds-local-argument.hd
struct User:
    name: string

fn bad_local() -> &string:  # error: reference-result-without-source
    u := User { name: "a" }
    &u.name

fn bad_pick(a: &User, b: &User) -> &User:  # error: ambiguous-reference-source
    a

fn compose(f: fn(i32) -> i32, g: fn(i32) -> i32) -> fn(i32) -> i32:  # valid: neither holds a local reference
    fn(x: i32) -> i32: g(f(x))

fn bad_value(u: User, other: &User) -> &string:
    &u.name  # error: local-reference-escapes

fn bad_store(out: &mut (&User), u: &User) -> void:
    *out = u  # error: local-reference-escapes

fn hold!(r: &string) -> usize:
    r.len()

fn bad_suspension() -> Suspend[usize]:
    local := "x"
    hold(&local)  # error: local-reference-escapes
```

> **Why.** These are Rust's elision rules for a result's lifetime, with no
> lifetime written. [Lifetime Variables](#lifetime-variables) gives the
> rules for a signature that writes one. A write to the source replaces the value in its place,
> and the place stays where it is, so the caller needs no exclusive access.
> A suspension holds its arguments as a Rust `async fn` future captures
> every input lifetime.

### Origins

An **origin** is a storage root that a local reference may point into. It is what a parameter refers to, which the caller owns, or a local of the function. The hidden local of `&e` on a value is included. It may also be a parameter's own storage, which the call owns.

1. r[ref.dep.origin.set] Each value that holds a local reference has an origin set. The checker solves the sets once per function, per binding, regardless of the order of statements.
2. r[ref.dep.origin.least] The sets are the least solution of the constraints in the table below. A reassignment adds origins and never removes them.
3. r[ref.dep.origin.position] A value has one origin set per reference position outside another reference, so the positions of `(&A, &B)` and of `Result[&A, &B]` have separate sets.
4. r[ref.dep.origin.position.parts] A construction and a projection keep each part in its own positions. This applies to a tuple element, an optional's payload, and a field whose declared type is a type parameter. So does a lifetime struct's field of one lifetime ([`ref.lifetime.struct.read`](#r-ref.lifetime.struct.read)).
5. r[ref.dep.origin.position.union] Every position takes the union of all of them for any other part and for the hidden local of `&e`. A reborrow of a part, shared or `&mut`, is not such a part: `r := &t.x` and `r := &mut t.inner` keep that part's own positions. Nor is a store through a reference: `*r = v` and `r.x = v` put each position of `v` into its own position of the place.

| Rule | Expression | Origins |
| --- | --- | --- |
| r[ref.dep.origin.param] Parameter | `p`, for a parameter whose type holds a local reference | what `p` refers to |
| r[ref.dep.origin.place] Place | `&x` or `&x.f.g`, or the automatic address a method call takes of such a place, for a local or a parameter `x` | `x`'s own storage |
| r[ref.dep.origin.element] Element place | `&xs[i]`, `&m[k]`, or an element reference loop binding | the origin of the collection's root place |
| r[ref.dep.origin.reborrow] Reborrow | `&r.f`, `&*r`, or an automatic address through a reference value `r` | the origins of `r` |
| r[ref.dep.origin.pointer-root] Counted crossing | a place reached through a counted reference, as `&h.p.x` with `p: *mut P` | the origins of the place the counted reference was read from ([`ref.local.pointer-root`](#r-ref.local.pointer-root)) |
| r[ref.dep.origin.lent-root] Lent counted reference | a counted reference read from a place and lent as a source argument | that place's origins ([`ref.local.pointer-root`](#r-ref.local.pointer-root)) |
| r[ref.dep.origin.temporary] Temporary | `&e` on a value, and a `&self` call on a temporary | a hidden local |
| r[ref.dep.origin.binding] Binding | a read of a binding `b` | the union of every value stored into `b` anywhere in the function |
| r[ref.dep.origin.parts] Construction | a tuple, `.Some(a)`, or a struct or enum literal | the union of its parts, each in its positions |
| r[ref.dep.origin.projection] Projection | `t._0`, or a pattern binding of a scrutinee `s` | the origins of the positions of `t`, or of `s`, that it reaches |
| r[ref.dep.origin.branch] Branch | `if` or `match` as a value | the union of its arms |
| r[ref.dep.origin.call] Call | a call with a dependent result, whose source argument is `a` | the origins of `a` |
| r[ref.dep.origin.try] Wrap | `x?`, and an implicit `.Some` | the origins of `x` |

```text mixed lang/references/dependent-results/origins/dependent-result-reassigned-binding.hd|lang/references/dependent-results/origins/dependent-result-optional-match.hd
struct User:
    name: string

fn walk(u: &User) -> &string:
    let mut r = &u.name            # r gets what u refers to
    spare := User { name: "x" }
    if r.len() == 0:
        r = &spare.name            # r also gets spare
    r  # error: local-reference-escapes

fn optional(u: &User) -> &string?:
    let o: &string? = .Some(&u.name)
    match o:
        .Some(n) => .Some(n)       # valid: n has the origins of o
        .None => .None
```

> **Why.** Per-binding sets are the regions of Rust's non-lexical
> lifetimes without their flow sensitivity. A later stage may make them
> flow-sensitive and accept more programs.

### Local Scope

A local reference may point into a local of the function only while that local exists.

1. r[ref.dep.scope] Every use of a value whose origin set holds a local of the function, other than a parameter, must lie in that local's scope. Error: `local-reference-outlives-local`.
2. r[ref.dep.scope.binding] A binding is in scope from the end of the statement that declares it to the end of the suite that holds that statement. A `match` arm's binding is in scope in its arm, and a `for` loop's binding in the loop's body.
3. r[ref.dep.scope.let-condition] The bindings of a let condition are in scope in the suite that runs when its pattern matches.
4. r[ref.dep.scope.temporary] The hidden local of `&e` is in scope from its enclosing statement's start to its enclosing suite's end.
5. r[ref.dep.scope.loop] A local declared in a loop's body is out of scope in the loop's later iterations. Origin sets ignore statement order. Suppose a binding outside the loop has such a local in its origin set. Reading that binding inside the loop counts as a use in a later iteration.
6. r[ref.dep.scope.message] The diagnostic's message names the binding and the local, as in "`a` may point into `c`, whose block has ended". It has no fix-it.

```text mixed lang/references/dependent-results/local-scope/local-reference-outlives-block.hd|lang/references/dependent-results/local-scope/local-reference-outlives-loop.hd|lang/references/dependent-results/local-scope/local-reference-outlives-loop-before-declaration.hd
fn pick(x: i32, b: bool) -> i32:
    let a: &i32 = &x
    if b:
        c := +123
        a = &c
    *a  # error: local-reference-outlives-local

fn last(x: i32) -> i32:
    let a: &i32 = &x
    for i in 0..3:
        c := +4
        a = &c
    *a  # error: local-reference-outlives-local

fn total(x: i32) -> i32:
    let a: &i32 = &x
    let sum = +0
    for i in 0..3:
        sum += *a  # error: local-reference-outlives-local
        c := +4
        a = &c
    sum
```

Storage that must outlive its block is boxed at its declaration, and the binding holds a `*T`.

> **Why.** This is Rust's E0597. Without it, such a local would need counted
> storage that no `box` made, and `&` would not be truly local.

See also: [Element References](#element-references),
[Reference Receivers](07-functions.md#reference-receivers).

### Writes While Borrowed

While a shared reference to a place is in use, the place may be read but not changed or moved. While a `&mut` reference to it is in use, the place may not be used at all except through that reference.

```text mixed lang/references/dependent-results/writes-while-borrowed/shared-reference-write-while-live.hd|lang/references/dependent-results/writes-while-borrowed/shared-reference-disjoint-field-write.hd|lang/references/dependent-results/writes-while-borrowed/shared-reference-write-after-last-use.hd|lang/references/dependent-results/writes-while-borrowed/dependent-result-write-source-while-live.hd|lang/references/dependent-results/writes-while-borrowed/dependent-result-write-after-last-use.hd|lang/references/dependent-results/writes-while-borrowed/mut-result-read-source-while-live.hd|lang/references/dependent-results/writes-while-borrowed/mut-result-use-after-last-use.hd|lang/references/dependent-results/writes-while-borrowed/call-mut-argument-shared-borrow.hd|lang/references/dependent-results/writes-while-borrowed/call-mut-argument-disjoint-fields.hd|lang/references/dependent-results/writes-while-borrowed/global-field-arguments-overlap.hd
struct User:
    name: string
    age: i32

impl User:
    fn name(&self) -> &string:
        &self.name
    fn age_mut(&mut self) -> &mut i32:
        &mut self.age

fn rename(u: &mut User) -> void $ Console:
    n := &u.name
    u.age += 1    # valid: another field
    u.name = "b"  # error: conflicting-access
    println(*n)   # the last use of n
    u.name = "c"  # valid

fn birthday(u: &mut User) -> void $ Console:
    n := u.name() # n borrows all of u
    println(u.age) # valid: a read
    u.age += 1    # error: conflicting-access
    println(*n)   # the last use of n
    u.age += 1    # valid

fn tag(u: &mut User) -> void $ Console:
    a := u.age_mut() # a borrows all of u exclusively
    println(u.age)   # error: conflicting-access
    *a += 1          # valid: through a, its last use
    println(u.age)   # valid

fn set_name(to: &mut string, from: &string) -> void:
    *to = *from

fn copy_name(u: &mut User, v: &User) -> void:
    set_name(&mut u.name, &u.name) # error: conflicting-access
    set_name(&mut u.name, &v.name) # valid: another place

let mut GLOBAL_USER = User { name: "Ada", age: +1 }
set_name(&mut GLOBAL_USER.name, &GLOBAL_USER.name) # error: conflicting-access
```

1. r[ref.excl.shared] While a shared reference `&p` is live, a write to `p` or to a place that overlaps it is an error. Error: `conflicting-access`.
2. r[ref.excl.mut] While a `&mut p` is live, a use of `p` or of a place that overlaps it is an error, except through that reference. A use is a read, a write, a `&p`, another `&mut p`, or a closure that captures it. Error: `conflicting-access`.
3. r[ref.excl.place] Explicit references and implicit counted-to-local conversions follow these rules for local or parameter places, including fields and dereferences. Two places of one local overlap unless their paths name two different fields at the same depth.
4. r[ref.excl.write] A write assigns to the place or part of it. Also counted are a `&mut` of it kept by a binding and a call that takes `&mut` of it or a `&mut` binding to it. A `&mut self` method call is such a call, a list's `push` or a map's `remove` included. An element store `xs[i] = v` is the call `IndexSet.index_set(&mut xs, i, v)`, and a change through `xs[i]` takes `IndexMut.index_mut(&mut xs, i)` ([`expr.index.trait.write-ref`](05-expressions.md#r-expr.index.trait.write-ref)). Both write `xs`. A call's `&mut` writes when the call runs, after its other arguments.
5. r[ref.excl.move] While a reference to `p` is live, a move of `p` or of a place that overlaps it is an error. A move is a read that [`ref.move.sites`](#r-ref.move.sites), [`ref.move.field`](#r-ref.move.field) or [`ref.move.pattern`](#r-ref.move.pattern) makes a move. A copied value does not move, so reading it is valid. Error: `conflicting-access`.
6. r[ref.excl.live] A reference stays live until the last use of a binding or temporary holding it in its origin set. Ignore uses unreachable from the write or move, including other branch arms and code after `return`. Earlier loop uses count for bindings declared outside the loop. Ignore a use if every path from the write first assigns or declares the binding.

   For example, a loop can reassign the binding at the start of each iteration. A subsequent use reads the new value.
   - A call result that holds a reference ([`ref.excl.call`](#r-ref.excl.call)) is such a temporary when no binding keeps it. It is live until the call or method that uses it runs.
   - So in `xs[0].push(i32(xs.len()))`, the `&mut` that `index_mut` returns for the receiver is live while the argument reads `xs`. That read is an error, as in Rust's non-lexical lifetimes.
7. r[ref.excl.reassign] Assigning the binding a value whose origin set does not hold the reference ends the reference's use through it.
8. r[ref.excl.declare] A `let` or `:=` makes a new local, so it writes no place a reference from an earlier iteration of its loop points into.
9. r[ref.excl.call] The `&` a call takes for a `&self` receiver or a `&` parameter is a shared reference to the whole place it was taken from. A `&mut` binding that a call takes as `&` lends the place it refers to in the same way. A `&mut` a call takes, a passed-on `&mut` binding included, lends the whole place as a `&mut` reference.

   A call's result that depends on that reference holds it ([`ref.dep.call`](#r-ref.dep.call)), even for a single field, unless its signature names that field ([`ref.result.path.caller`](#r-ref.result.path.caller)). The result holds the reference with the kind the call took it. It is shared for a `&self` receiver or a `&` parameter, exclusive for a `&mut` one. A result type `&mut T` says only how long the result may live and that it is never copied.
10. r[ref.excl.args] While a call takes a `&mut` of a place, its other arguments and its receiver may not hold a reference to an overlapping place. An element reference refers to its whole collection here ([`ref.elem.access.index`](#r-ref.elem.access.index)), so `record(&mut scores, &mut scores[0])` is such a call. Error: `conflicting-access`.
11. r[ref.excl.args.after] An argument after a written `&mut p` argument may not use `p` or an overlapping place. The arguments of a `&mut self` method call may read the receiver's place, as in `xs.push(xs.len())`, since the call takes the receiver's `&mut` when it runs. A receiver that is itself a call result, as `xs[0]` is, took its reference before the arguments ([`ref.excl.live`](#r-ref.excl.live)). Error: `conflicting-access`.
12. r[ref.excl.args.shared] Suppose a call borrows `p` with an explicit `&` or for a `&self` receiver. Later arguments may neither write nor move `p` or an overlapping place. Thus `referred(&ys, ys.pop())` is an error, and `referred(&ys, ys.len())` is valid. The same holds for an element reference, which refers to its whole collection ([`ref.elem.access.index`](#r-ref.elem.access.index)). Error: `conflicting-access`.
13. r[ref.excl.args.pointer] A `*T` or `*mut T` argument accesses its whole pointee for the call's other arguments: a `*mut` writes it and a `*T` reads it. So `inspect(view, &mut view.n)` and `mutate(boxed, &boxed.n)` are errors, and `look(view, &view.n)` is valid. Passing a pointer is no access at run time. Error: `conflicting-access`.
14. r[ref.excl.args.pointer.opaque] A pointer passed to a parameter whose declared type is a type parameter whose bounds, supertraits included, declare no method is no access. The callee can only move, store or drop such a value, so `root.children.push(root)` is valid. A lifetime bound or a marker trait such as `Copy` declares no method. A bound such as `T < Display` does, so the pointer reads its pointee there. Error: `conflicting-access`.
15. r[ref.excl.args.storage] The rules for overlapping call arguments also cover top-level bindings and their paths, with the overlap test of [`ref.excl.place`](#r-ref.excl.place).
16. r[ref.excl.params.disjoint] The places lent to distinct `&` or `&mut` parameters never overlap when either parameter is `&mut`.

```text mixed lang/references/dependent-results/writes-while-borrowed/move-while-reference-live.hd|lang/references/dependent-results/writes-while-borrowed/move-after-last-use-of-reference.hd|lang/references/dependent-results/writes-while-borrowed/copied-value-read-while-reference-live.hd
struct Bag:
    labels: List[string]

impl !Copy for Bag

fn consume(bag: Bag) -> usize:
    bag.labels.len()

fn count(bag: Bag, names: List[string]) -> usize:
    r := &bag
    s := &names
    copy := names.clone()  # valid: clone reads names
    k := r.labels.len() + s.len() + copy.len()
    n := consume(bag) # valid: after the last use of r
    n + k

fn early(bag: Bag) -> usize:
    r := &bag
    n := consume(bag) # error: conflicting-access
    n + r.labels.len()
```

> **Why.** This is Rust's E0506, E0503, E0499 and E0505 with non-lexical
> lifetimes. A write while a shared reference is live would change what the
> reader sees behind its back. A `&mut` holder expects the same of its
> place. A move would leave the reference pointing at a value that another
> owner may free.
>
> The parameter guarantee follows from the caller's overlap checks, including
> checks of top-level arguments. It does not separate a parameter from a
> global, a counted-pointer pointee or a closure-shared variable.
>
> A call's result locks its whole source, as in Rust, unless its
> signature names the field the result points into ([Result Paths](#result-paths)). Rust's fixes apply here.
> Make the change after the last use, copy the value out first
> (`name := *u.name()`), or borrow only the field the code reads (`&u.name`).
>
> A `&mut T` result of a `&self` call keeps its source shared. When it
> reaches the object through a `*mut` field, the exclusive run-time loan
> on that object catches a conflicting access through another pointer.

### Conflicts Through Aliases

Another `*mut` to the same object is a path the compile-time rules do not see. Through it, a conflicting access to an object that a binding borrows panics at run time, as Rust's `RefCell` does.

```text mixed lang/references/dependent-results/conflicts-through-aliases/alias-write-under-shared-loan-panics.hd|lang/references/dependent-results/conflicts-through-aliases/alias-write-to-other-field-panics.hd|lang/references/dependent-results/conflicts-through-aliases/alias-write-after-loan-last-use-passes.hd|lang/references/dependent-results/conflicts-through-aliases/alias-read-under-mut-loan-panics.hd|lang/references/dependent-results/conflicts-through-aliases/alias-mut-self-call-under-shared-loan-panics.hd|lang/references/dependent-results/conflicts-through-aliases/alias-write-under-copied-loan-panics.hd|lang/references/dependent-results/conflicts-through-aliases/alias-write-under-call-result-loan-panics.hd|lang/references/dependent-results/conflicts-through-aliases/alias-write-beside-call-result-loan-panics.hd
struct Team:
    lead: *mut User

fn rename(t: &Team, alias: *mut User) -> void $ Console:
    n := &t.lead.name
    alias.age += 1     # panics borrow-conflict when alias is t.lead: n holds all of it
    println(*n)        # the last use of n
    alias.name = "c"   # valid
    m := t.lead.name() # a result of `fn name(&self) -> &string`
    alias.age += 1     # panics borrow-conflict: m holds all of t.lead
    println(*m)
```

1. r[ref.excl.alias.loan] A **run-time loan** is a `&p` or `&mut p` held by one of the following. Its holder is a `:=` or `let` binding of type `&T` or `&mut T`, an optional, a tuple or a struct. It holds it directly, through a call's result that depends on it ([`ref.excl.call`](13-values-and-references.md#r-ref.excl.call)), or from another such holder by a copy or a move.

   The loan holds each object that a dereference of a `*mut` or a `*T` in `p`'s path reaches. A `&mut p` holds the last such object exclusively; every other object, and every object of a `&p`, is held shared.

   A `*mut` that a call takes for a `&self` or `&mut self` receiver lends the whole object it refers to. The loan is live until the last use of every binding that holds it and the release of every value that contains it ([`ref.excl.live`](#r-ref.excl.live)). When the function returns a reference through a counted pointer, the caller holds the loan for the lifetime of the result. Returning that result again passes the loan on.
2. r[ref.excl.alias.counted-access] An **access through a counted reference** is a use of a place whose path dereferences a `*mut` or a `*T`. An assignment, a `&mut` and a built-in change of the place write the object its last dereference reaches; a read and a `&` read it. Every earlier object on the path is read. Passing a `*mut` or a `*T` to a call is no access at run time; the callee's uses of it are.
3. r[ref.excl.alias.conflict] An access through a counted reference panics when it writes an object a live run-time loan holds. It also panics when it reads an object a live loan holds exclusively. A loan that the accessing function took through the same pointer, with the same root and path, does not conflict with it. [`ref.excl.place`](#r-ref.excl.place) already checks that pair. Panic: `borrow-conflict`.

4. r[ref.excl.alias.shared-counted-loan] Places reached through `*T` and `*mut` take the same run-time loan. This applies to references held directly or through call results.
5. r[ref.excl.alias.shared-variable] A local variable that a closure shares is an object, as a `*mut` pointee is. A reference whose place starts at the variable holds that object. Each use of the variable, in the closure or in its own function, is an access through a counted reference.
6. r[ref.excl.alias.global] A top-level binding is an object. A reference whose place starts at the binding holds that object. Each use of the binding, from any function, is an access through a counted reference.
7. r[ref.excl.alias.call-loan] A `&` or `&mut` argument or auto-ref receiver whose path dereferences a `*mut` or a `*T` takes a run-time loan. It lasts from evaluation until the call returns. A `&mut self` receiver's loan is shared until the call begins, then exclusive. A closure argument holds the run-time loans of the references it captures until its call returns.
8. r[ref.excl.alias.path-pointer] A run-time loan holds each object its place's path reads a `*mut` or a `*T` from. Thus replacing such a pointer slot conflicts until the loan ends, in every build.
9. r[ref.excl.alias.untracked-path] A reference whose place passes through no `*T`, no variable a closure shares and no top-level binding a reference reaches takes no run-time loan. An alias reads or writes its place in place.
10. r[ref.excl.alias.await] An awaited call's argument loan lasts until the awaited call returns, across every suspension point in it.
11. r[ref.excl.alias.await.tasks] An access from another task checks against that loan as an access from the same task does. Panic: `borrow-conflict`.

```text fragment
fn hold!(c: &mut Counter) -> i32 $ Clock:
    sleep!(ms(10))
    c.value

fn first!(p: *mut Counter) -> i32 $ Clock:
    hold!(p)             # p's loan lasts the whole wait

fn poke!(alias: *mut Counter) -> i32:
    alias.value = 99     # panics borrow-conflict when alias is p
    0

fn shared!(p: *mut Counter) -> i32 $ Clock:
    p.value += 1         # valid: tasks share state through a `*mut`
    sleep!(ms(10))
    p.value
```

> **Why.** A `&` or `&mut` an awaited call holds must stay valid while its
> task waits, and other tasks run during that wait. Tasks that change one
> object take it as a `*mut T`, whose accesses check loans at each use. They avoid holding it as a `&mut T` across a `!` call.

See also: [`ref.convert.lend.loan`](#r-ref.convert.lend.loan), the loan a `*mut T` takes where it converts to `&mut T` or `&T`.

### Frozen Loans

A local reference that a crossing closure captures is a **frozen loan**.
Until its crossing's lifetime ends, nothing writes the place it refers
to, not even an element store:

```text complete
use std.meta.Send

struct Player:
    score: i32

fn total['s](players: &'s List[Player], code: fn() -> i32 + Send & 's) -> i32:
    code()

fn demo(players: List[Player]) -> i32:
    first := &players[0]
    total(&players, fn() -> i32: first.score)   # first is frozen until 's ends
```

1. r[ref.frozen.definition] A local reference that a crossing closure captures is a frozen loan of the place it refers to.
2. r[ref.frozen.lifetime] A frozen loan is live until the lifetime that its crossing parameter's marker bound names ends, whatever its last use.
3. r[ref.frozen.no-lifetime] A crossing closure for a parameter whose marker bound names no lifetime captures no local reference. Error: `local-reference-escapes`.
4. r[ref.frozen.write] While a frozen loan is live, a write to its place or to an overlapping place is an error. A store to an element counts, as it does for any shared reference ([`ref.elem.access.length`](#r-ref.elem.access.length)). Error: `conflicting-access`.
5. r[ref.frozen.alias] Where the place is reached through a counted reference, the frozen loan holds that object's run-time loan as a shared loan until the lifetime ends. A write through an alias then panics. Panic: `borrow-conflict`.
6. r[ref.frozen.alias.lender] That run-time loan stays with the thread that lent the reference: it begins and ends there, never on the thread that runs the closure.

```text mixed lang/references/dependent-results/frozen-loans/frozen-loan-blocks-element-store.hd|lang/references/dependent-results/frozen-loans/frozen-loan-needs-a-lifetime.hd
use std.meta.Send

struct Player:
    score: i32

struct Scope['s]:
    done: &'s mut List[i32]

impl['s] Scope['s]:
    fn spawn(&mut self, code: fn() -> i32 + Send & 's) -> void:
        self.done.push(code())

fn keep(code: fn() -> i32 + Send) -> i32:
    code()

fn demo(players: List[Player]) -> usize:
    let mut all = players
    let mut done: List[i32] = []
    let mut s = Scope { done: &mut done }
    first := &all[0]
    s.spawn(fn() -> i32: first.score)
    all[0].score = 9                        # error: conflicting-access
    s.spawn(fn() -> i32: 0)
    _ := keep(fn() -> i32: first.score)     # error: local-reference-escapes
    done.len()
```

> **Why.** A thread that reads a place while another writes it races.
> Rust's `thread::scope` lends the place for the scope, and the join ends
> the loan; a frozen loan is that loan. Only a `&T` whose `T` is `Send`
> crosses ([Markers](10-modules.md#markers)), and no box is `Send`, so a
> thread never meets a run-time loan's state.

See also: [Crossing Closures](07-functions.md#crossing-closures),
[Element References](#element-references).

### Lifetime Variables

A **lifetime variable** `'a`, written after `&`, names the lifetime of a local reference. The reference positions that write one variable share its lifetime:

```text mixed lang/references/dependent-results/lifetime-variables/lifetime-shared-either-source.hd|lang/references/dependent-results/lifetime-variables/lifetime-return-unshared-parameter.hd|lang/references/dependent-results/lifetime-variables/lifetime-call-outlives-argument.hd|lang/references/dependent-results/lifetime-variables/lifetime-parameter-not-checked.hd|lang/references/dependent-results/lifetime-variables/lifetime-in-body-not-checked.hd
struct User:
    name: string

fn choose['a](a: &'a User, b: &'a User, first: bool) -> &'a User:
    if first: a else: b  # valid: a and b both have 'a

fn third['a](a: &'a User, b: &'a User, c: &User) -> &'a User:
    c  # error: local-reference-escapes

fn pick(x: &User, first: bool) -> usize:
    let mut r = x
    if first:
        local := User { name: "local" }
        r = choose(x, &local, first)
    r.name.len()  # error: local-reference-outlives-local

trait Named['a]:
    fn name(&self) -> usize
    fn borrowed_name(&'a self) -> &'a string

fn view(u: User) -> i32:
    let r: &'a User = &u  # error: references-not-yet-checked
    0
```

1. r[ref.lifetime.form] A local reference type may write a lifetime variable after `&`: `&'a T` and `&'a mut T`.
2. r[ref.lifetime.receiver] A reference receiver may write one too: `&'a self` and `&'a mut self`.
3. r[ref.lifetime.counted] A counted reference takes no lifetime variable, so `*'a T` is an error. Error: `syntax-error`.
4. r[ref.lifetime.declared] A lifetime variable names a lifetime parameter in scope, as [Lifetime Parameters](04-type-system.md#lifetime-parameters) states.
5. r[ref.lifetime.position] Each reference position of a signature has a lifetime: the variable it writes, or else a lifetime of its own.
6. r[ref.lifetime.shared] Positions that write one variable share its lifetime, so a result position with that variable may depend on any of them.
7. r[ref.lifetime.elide] A result position that writes no lifetime takes a `&self` or `&mut self` receiver's lifetime, or else the parameters' one lifetime.
8. r[ref.lifetime.elide.none] Such a position with no reference receiver and no parameter reference position is an error. Error: `reference-result-without-source`.
9. r[ref.lifetime.elide.ambiguous] Such a position with no reference receiver, under two or more lifetimes of the parameters' positions, is an error. Error: `ambiguous-reference-source`.
10. r[ref.lifetime.return] Each reference position of a returned value may depend only on the parameter positions of its lifetime, and on references reached through them. Error: `local-reference-escapes`.
11. r[ref.lifetime.return.message] The diagnostic's message names the root, the lifetime, and the parameters with that lifetime. It has no fix-it.
12. r[ref.lifetime.call] A call's result position depends on what every argument in a parameter position of its lifetime depends on.
13. r[ref.lifetime.declarations] A top-level function, an implementation, and a method of an implementation or a trait may declare lifetime parameters.
14. r[ref.lifetime.not-yet.local-or-newtype-owner] Any other lifetime parameter is not checked yet, so it is an error. This includes a newtype's, a local function's, a local struct's, a local enum's, or a local alias's. A top-level struct's follows [Lifetime Structs](#lifetime-structs), a top-level enum's [Lifetime Enums](#lifetime-enums), a trait's [Lifetime Traits](#lifetime-traits), and a top-level alias's [Lifetime Aliases](#lifetime-aliases). Error: `references-not-yet-checked`.
15. r[ref.lifetime.alias-in-order] A type alias passes on the lifetimes written in its arguments under two conditions. Its type uses each parameter once, in order, outside function types. It writes no `&` of its own. So `Option[&'a T]` is `&'a T?`.
16. r[ref.lifetime.not-yet.alias] A lifetime written in the arguments of any other type alias is an error too. Error: `references-not-yet-checked`.
17. r[ref.lifetime.not-yet.body] A lifetime variable written inside a function body is an error too, but in a closure parameter's type, as [`fn.type.lifetime.call.written.closure`](07-functions.md#r-fn.type.lifetime.call.written.closure) states. There it is still an error inside a function type, a union, an opaque type or a projection. So is one in a trait value's binding, a context or rest type, or a type alias that holds a reference. Error: `references-not-yet-checked`.

```hd complete
struct User:
    name: string

fn swap['a, 'b](x: &'a User, y: &'b User) -> (&'b User, &'a User):
    (y, x)  # (x, y) is an error: each position keeps its own origins

fn either['a](a: &'a User, b: &'a User, first: bool) -> &User:  # the result takes 'a
    if first: a else: b
```

> **Why.** These are Rust's lifetime rules for functions: elision fills
> only the positions that write no lifetime, and a reference's referent
> outlives it. A lifetime is only checked; it adds nothing at run time.

See also: [Lifetimes In Function Types](07-functions.md#lifetimes-in-function-types),
[Method Generic Parameters](09-traits.md#method-generic-parameters),
[Lifetime Traits](#lifetime-traits), [Lifetime Aliases](#lifetime-aliases),
[Lifetime Implementation Targets](#lifetime-implementation-targets),
[Lifetime Structs](#lifetime-structs).

### Result Paths

A result reference may name the field of a reference parameter it points into, written after the `&` where a lifetime goes: `&'self.name string`. The result still has that parameter's lifetime. The body may return only a reference into that field.

```text mixed lang/references/dependent-results/result-paths/result-path-inside.hd|lang/references/dependent-results/result-paths/result-path-outside.hd|lang/references/dependent-results/result-paths/result-path-whole-source.hd|lang/references/dependent-results/result-paths/result-path-call-result.hd|lang/references/dependent-results/result-paths/result-path-other-parameter.hd|lang/references/dependent-results/result-paths/result-path-in-parameter.hd|lang/references/dependent-results/result-paths/result-path-value-parameter.hd|lang/references/dependent-results/result-paths/result-path-unknown-field.hd|lang/references/dependent-results/result-paths/result-path-through-reference.hd|lang/references/dependent-results/result-paths/result-path-private-field.hd|lang/references/dependent-results/result-paths/result-path-trait-method.hd|lang/references/dependent-results/result-paths/result-path-trait-impl.hd|lang/references/dependent-results/result-paths/result-path-caller-locks-path.hd|lang/references/dependent-results/result-paths/result-path-caller-path-write.hd|lang/references/dependent-results/result-paths/result-path-caller-mut.hd|lang/references/dependent-results/result-paths/a-result-path-follows-the-arguments-own-place.hd|lang/references/dependent-results/result-paths/a-write-of-the-place-a-result-path-holds-conflicts.hd
struct Name:
    first: string
    last: string

struct User:
    name: Name
    age: i32
    tags: List[string]

impl User:
    fn first(&self) -> &'self.name string:
        &self.name.first           # valid: inside self.name
    fn tags_mut(&mut self) -> &'self.tags mut List[string]:
        &mut self.tags             # valid
    fn wrong(&self) -> &'self.name List[string]:
        &self.tags                 # error: local-reference-escapes
    fn whole(&self) -> &'self.name User:
        self                       # error: local-reference-escapes

fn lead(a: &User, b: &User) -> &'b.name Name:
    &b.name                        # valid: the result depends only on b

fn copy(u: User) -> &'u.name Name:  # error: unknown-lifetime
    &u.name

trait Named:
    fn first(&self) -> &'self.name string  # error: trait-method-signature

struct Team:
    lead: User
    size: i32

struct Crew:
    lead: *mut User
    size: i32

fn lead_name(c: &Crew) -> &'c.lead.name Name:
    &c.lead.name                   # holds the loan on the lead

fn birthday(u: &mut User, t: &mut Team) -> void $ Console:
    n := u.first()     # n borrows only u.name
    u.age += 1         # valid: another field
    u.tags.push("x")   # valid
    u.name.last = "b"  # error: conflicting-access
    println(*n)
    tags := u.tags_mut()  # tags borrows only u.tags, as `&mut`
    println(u.age)        # valid
    tags.push("y")
    m := t.lead.first()   # m borrows only t.lead.name
    t.size += 1           # valid
    t.lead = *u           # error: conflicting-access
    println(*m)
```

1. r[ref.result.path.form] A **result path** is a tick, a parameter's name, and one or more `.field` steps. Write it in the lifetime position of a local reference type: `&'p.f T` and `&'p.f mut T`. Without a step, `'p` is a lifetime variable ([`ref.lifetime.declared`](#r-ref.lifetime.declared)).
2. r[ref.result.path.position] A result path is written only in a function's result type. Anywhere else it is an error. Error: `unknown-lifetime`.
3. r[ref.result.path.param] The name is a `&` or `&mut` parameter's, `self` included. A result path naming anything else is an error. Error: `unknown-lifetime`.
4. r[ref.result.path.fields] Each step names a field of the struct the previous step reaches, starting from the parameter's referent. Any other step is an error. Error: `unknown-field`.
5. r[ref.result.path.pointer] A step across a `*T` or `*mut T` field dereferences the pointer, as in `'c.lead.name` with `lead: *mut User`. The result borrows the field on the path and holds the loan on its referent ([`ref.local.pointer-root`](#r-ref.local.pointer-root)).
6. r[ref.result.path.not-yet] Two forms remain unchecked and are errors. One steps through a local reference (`&T` or `&mut T`). The other puts a result path on a reference nested inside another result reference. Error: `references-not-yet-checked`.
7. r[ref.result.path.visible] Each field must be visible where the signature is written. Error: `private-member`.
8. r[ref.result.path.public] A `pub` signature names only public fields, so private layout never enters an API. Error: `private-type-leak`.
9. r[ref.result.path.lifetime] The result position has the parameter's lifetime, as if the signature wrote one variable on both.
10. r[ref.result.path.callee] A returned value in that position must point into the path's place. It is a `&` or `&mut` of a place that starts with the parameter and the path's fields, returned directly or through a binding. A value that may point elsewhere in the parameter's referent is an error. A call's result counts as pointing anywhere in its source. Error: `local-reference-escapes`.
11. r[ref.result.path.trait] A trait's method names the whole `self`, so its signature writes no result path. An implementation's method of a trait writes none either, since a bound or `&dyn` caller sees only the trait. Error: `trait-method-signature`.
12. r[ref.result.path.caller] A call's result in a result path's position holds only that part of the place its argument was taken from. This is the place followed by the path's fields ([`ref.excl.call`](#r-ref.excl.call)). For `u.first()` the result holds `u.name`, and for `t.lead.first()` it holds `t.lead.name`. A `&mut` result holds its part as `&mut`.
13. r[ref.result.path.caller.whole] Suppose another parameter or a result reference naming no path of the parameter also uses its lifetime. The result then holds the whole place, as without a path. When several result references name paths of one parameter, the result holds the fields those paths share.
14. r[ref.result.path.tuple-element] A step may name an element of the tuple the previous step reaches, as in `-> &'t._1 string` with `t: &(i32, string)`.

> **Why.** A signature that says which field a result points into lets a
> caller lock only that field, as a written `&u.name` does. Private fields stay out of public signatures,
> so a layout change never breaks a caller. Only the body is checked against
> the path; a caller never depends on a callee's body.

### Lifetime Traits

A **lifetime trait** declares lifetimes which its methods may write:

```hd complete
struct Parser[T, 'src]:
    src: &'src T

trait Source[T, 'src]:
    fn source(&self) -> &'src T

impl[T, 'src] Source[T, 'src] for Parser[T, 'src]:
    fn source(&self) -> &'src T:
        self.src
```

1. r[ref.lifetime.trait] Each lifetime argument of a trait instantiates that lifetime in its methods for implementations, bounds, and trait values.
2. r[ref.lifetime.trait.impl-target] A trait implementation's target may write lifetimes which the implementation passes as the trait's lifetime arguments.
3. r[ref.lifetime.trait.position] A trait value holds one reference position for each lifetime argument, after the positions of its type arguments.
4. r[ref.lifetime.trait.bound-argument] A bound's trait arguments may write `&'a T` or `&'a mut T` with a lifetime in scope, as in `S < Store[&'a Point]`. Such an argument is no escape to a trait argument.

   A call through the bound passes that argument at `'a`. With `s: &mut S`, `s.put(v)` stores `v` into a place the caller owns at `'a` ([`ref.lifetime.store.call`](#r-ref.lifetime.store.call)). The value `v` must depend only on what a result of `'a` may depend on.

   The call checks each argument it passes at a bound's lifetime where it is made, whatever its result holds. With `S < Mk['a, U]` and `fn make(&self, v: &'b Point) -> U` in `Mk['b, U]`, `s.make(&q)` of a local `q` is an error. So is `s.pick(p, x)` with `x` of a lifetime that need not outlive `'a`.

   A result of type `T` is at `'a` too ([`ref.lifetime.return`](#r-ref.lifetime.return)). A call that instantiates such a parameter relates each slot of its type argument to `'a`. Where the argument is a type parameter whose bound writes a lifetime for the same slot, the call also relates that lifetime to `'a`.

   An associated type's bound writes its trait's lifetimes, which the bound of the projection's base gives. With `trait Shelf['b]: type Item < Store[&'b Point]` and `S < Shelf['a]`, a call through `S::Item`'s bound passes at `'a`. Each slot of an argument of type `S::Item` is at `'a` as well.

   A projection is also at each lifetime its trait's arguments name. For example, `S::Item` of `trait Plain['b]: type Item` with `S < Plain['a]` is at `'a`, and a value of a projection type returns as that type. A result of a projection type writes no reference, so no lifetime elides to it ([`ref.dep.elide`](#r-ref.dep.elide)).

   With `fn make(&self, v: &'b Point) -> Self::Item` in `Shelf['b]`, the result is at `'b`, which `v` is passed at, and not at the receiver's lifetime.

   A bound's lifetime arguments are passed the same way. With `S < Store['a]` and `fn put(&mut self, v: &'b Point)` in `Store['b]`, `s.put(v)` stores `v` at `'a`. A trait's own bodies see `Self` bounded by the trait over its own parameters. Thus in `Shelf['b]`'s default methods `Self::Item` is at `'b` and `self.put(v)` stores at `'b`. Error: `local-reference-escapes`.
5. r[ref.lifetime.trait.bound-unnamed] A `&T` or `&mut T` that writes no lifetime in a bound's trait arguments escapes to a trait argument, as [`ref.local.escape.trait-argument`](#r-ref.local.escape.trait-argument) states. A type parameter's bound, a supertrait, and an associated type's bound are each a bound. Error: `local-reference-escapes`.
6. r[ref.lifetime.trait.impl-argument] A trait implementation's trait arguments may write `&'a T` or `&'a mut T` with a lifetime the implementation declares, as in `impl['a] Store[&'a Point] for Tally`. As in [`ref.lifetime.trait.bound-argument`](#r-ref.lifetime.trait.bound-argument), this does not count as an escape. The trait's methods take that argument at `'a`, as they take the target's lifetimes. With `impl['b] Id[&'b Point] for Sh`, `fn get(&self, v: V) -> V` is implemented by a `get` that returns its `v: &'b Point`. A call through the implementation passes each slot of one such lifetime as one. Thus with `impl['b] Put[&'b Point] for Cell['b]`, `c.put(v)` stores `v` into `c`'s `'b` place ([`ref.lifetime.store.call`](#r-ref.lifetime.store.call)). Error: `local-reference-escapes`.
7. r[ref.lifetime.trait.impl-unnamed] A `&T` or `&mut T` that writes no lifetime there has a fresh lifetime parameter of the implementation, so `impl Store[&Point] for Tally` means `impl['a] Store[&'a Point] for Tally`. It is no escape to a trait argument either.

> **Why.** This is Rust's rule. A bound states what a caller passes, so an
> unnamed reference there would say nothing about how long it lives. An
> implementation's header holds for every lifetime, so an unnamed reference
> there is general.

See also: [Generic Traits](09-traits.md#generic-traits),
[Lifetime Parameters](04-type-system.md#lifetime-parameters).

### Lifetime Aliases

A top-level type alias may name and pass its declared lifetimes:

```hd complete
type Borrowed[T, 'src] = &'src T
type OptionalBorrowed[T, 'src] = Option[Borrowed[T, 'src]]
```

1. r[ref.lifetime.alias] Each lifetime argument of a type alias instantiates that lifetime wherever the alias's body writes or passes it.

See also: [Lifetime Parameters](04-type-system.md#lifetime-parameters),
[Transparent Aliases](04-type-system.md#transparent-aliases-and-newtypes).

### Lifetime Implementation Targets

An implementation target may write a declared lifetime inside any reference position:

```hd complete
struct Wrap[T]:
    value: T

trait Identity:
    fn identity(self) -> Self

impl['a] Identity for Wrap[&'a string]:
    fn identity(self) -> Self:
        self
```

1. r[ref.lifetime.impl-target] An implementation target may write any lifetime declared by the implementation, including in a type argument, and every method's `self` and `Self` have those lifetimes.
2. r[ref.lifetime.impl-target.assoc] A trait implementation's trait arguments and associated types may name a lifetime its target writes. A method whose trait result is built from such a trait argument or associated type may return a reference of that lifetime. Examples include `Item?` in `impl['a] Iterator[&'a T] for RefIter[T, 'a]` or `Self::Out`. A call's result in that position depends on `self`'s positions of it.

See also: [Lifetime Parameters](04-type-system.md#lifetime-parameters),
[Lifetime Traits](#lifetime-traits), [Lifetime Structs](#lifetime-structs).

### Lifetime Structs

A **lifetime struct** declares lifetime parameters, and its fields may hold local references of those lifetimes:

```text mixed lang/references/dependent-results/lifetime-structs/lifetime-struct-field-elided.hd|lang/references/dependent-results/lifetime-structs/lifetime-struct-field-read-other.hd|lang/references/dependent-results/lifetime-structs/lifetime-struct-elided-parameter-ambiguous.hd|lang/references/dependent-results/lifetime-structs/lifetime-struct-impl-elided.hd|lang/references/dependent-results/lifetime-structs/lifetime-struct-outlives-local.hd|lang/references/dependent-results/lifetime-structs/lifetime-struct-box.hd
struct Parser[T, 'src]:
    src: &'src T
    pos: usize

struct Holder:
    parser: Parser[string]  # error: local-reference-escapes

fn source['a](p: &Parser[string, 'a]) -> &'a string:
    p.src

struct Two['a, 'b]:
    x: &'a string
    y: &'b string

fn left['a, 'b](t: &Two['a, 'b]) -> &'a string:
    t.y  # error: local-reference-escapes

fn src(p: &Parser[string]) -> &string:  # error: ambiguous-reference-source
    p.src

impl[T] Parser[T]:  # error: references-not-yet-checked
    fn position(&self) -> usize: self.pos

fn scan(fallback: &string) -> usize:
    let mut p = Parser { src: fallback, pos: 0 }
    if fallback.len() > 0:
        text := "hello"
        p = Parser { src: &text, pos: 0 }
    p.pos  # error: local-reference-outlives-local
```

1. r[ref.lifetime.struct] A top-level struct may declare lifetime parameters, as in `struct Parser[T, 'src]`.
2. r[ref.lifetime.struct.field] A field of a lifetime struct may write `&'a T` or `&'a mut T` with one of the struct's lifetimes. Such a field is no escape to a field.
3. r[ref.lifetime.struct.argument] A type names a lifetime struct with one lifetime argument per lifetime parameter, as in `Parser[string, 'a]`. The lifetime arguments take the lifetime parameters in order.
4. r[ref.lifetime.struct.argument.count] A struct type with lifetime arguments, but not one per lifetime parameter of the struct, is an error. Error: `argument-count`.
5. r[ref.lifetime.struct.holds] A lifetime struct holds a local reference ([`ref.local.holding`](#r-ref.local.holding)), so every rule of [Local References](#local-references) applies to its values.
6. r[ref.lifetime.struct.position] Each lifetime parameter is one reference position of the struct's type, after the positions of its type arguments. A written lifetime argument names that position's lifetime ([`ref.lifetime.position`](#r-ref.lifetime.position)).
7. r[ref.lifetime.struct.construct] A struct literal adds the origins of a field typed `&'a T` to the value's `'a` position only.
8. r[ref.lifetime.struct.read] Reading a field typed `&'a T` gives a reference whose origins are the origins of the value's `'a` position.
9. r[ref.lifetime.struct.read.one-lifetime] A field of another type whose reference positions all name one lifetime, as `Option[&'a T]` or `Parser[T, 'a]`, is constructed and read the same way.
10. r[ref.lifetime.struct.read.mixed] A field whose reference positions name two or more lifetimes, as `inner: Two['b, 'a]`, is constructed and read position by position. Each position has the origins of the lifetime it names. A field nested inside such a field follows the same rule.
11. r[ref.lifetime.struct.field-elided] A field whose type names a lifetime struct without lifetime arguments holds a local reference, so it is an error. Error: `local-reference-escapes`.
12. r[ref.lifetime.struct.elide] A signature may name a lifetime struct without lifetime arguments. Each elided argument is a reference position that writes no lifetime ([`ref.lifetime.position`](#r-ref.lifetime.position)).
13. r[ref.lifetime.struct.elide.parameter] In a parameter's type, each elided argument has a lifetime of its own, so `p: &Parser[string]` has two reference positions.
14. r[ref.lifetime.struct.elide.result] In the result type, each elided argument takes its lifetime as [`ref.lifetime.elide`](#r-ref.lifetime.elide) states, as in `fn make(s: &string) -> Parser[string]`.
15. r[ref.lifetime.struct.elide.ambiguous] So a result that writes no lifetime, with no reference receiver and two lifetimes among the parameters' positions, is an error, as in `fn src(p: &Parser[string]) -> &string`. Error: `ambiguous-reference-source`.
16. r[ref.lifetime.struct.impl] An inherent implementation's target may write the implementation's lifetimes, as in `impl[T, 'a] Parser[T, 'a]`. Its methods' `self` and `Self` have those lifetimes.
17. r[ref.lifetime.struct.impl.elided] An implementation's target that names a lifetime struct without lifetime arguments is not checked yet, so it is an error. Error: `references-not-yet-checked`.
18. r[ref.lifetime.struct.body] A function body names a lifetime struct without lifetime arguments, as in `let p: Parser[string] = q`.

```hd complete
struct Parser[T, 'src]:
    src: &'src T
    pos: usize

fn parser['a](src: &'a string) -> Parser[string, 'a]:
    Parser { src: src, pos: 0 }

fn make(src: &string) -> Parser[string]:  # the result takes src's lifetime
    Parser { src: src, pos: 0 }

fn position(p: &Parser[string]) -> usize:  # two lifetimes of its own
    p.pos

impl[T, 'a] Parser[T, 'a]:
    fn source(&self) -> &'a T:
        self.src

fn length(text: string) -> usize:
    p := parser(&text)
    q := make(&text)
    p.src.len() - position(&q) + q.source().len()  # valid: text is in scope

struct Two['a, 'b]:
    x: &'a string
    y: &'b string

fn left['a, 'b](t: &Two['a, 'b]) -> &'a string:
    t.x  # valid: the `'a` position only

fn first(outer: string) -> usize:
    let mut kept = &outer
    if outer.len() > 0:
        inner := "hello"
        kept = left(&Two { x: &outer, y: &inner })
    kept.len()  # valid: kept does not point into inner
```

> **Why.** These are Rust's struct lifetimes, as in `struct Parser<'a>`.
> A lifetime struct has the representation of the same struct without
> lifetimes; only the checker tells its lifetimes apart.
> Elision is Rust's too: `&Parser<'_, T>` has two input lifetimes, so a
> result needs one named.

> **Note.** Lifetime arguments elided in an implementation's target come
> in a later stage.

See also: [Lifetime Parameters](04-type-system.md#lifetime-parameters),
[Fields](08-data-and-enums.md#fields), [Lifetime Enums](#lifetime-enums).

### Lifetime Enums

A **lifetime enum** declares lifetime parameters, and its variants' payloads may hold local references of those lifetimes:

```text mixed lang/references/dependent-results/lifetime-enums/lifetime-enum-wrong-lifetime.hd|lang/references/dependent-results/lifetime-enums/lifetime-enum-outlives-local.hd|lang/references/dependent-results/lifetime-enums/lifetime-enum-box.hd
enum Token[T, 'src]:
    Word(&'src T)
    End

enum Pair['a, 'b]:
    Left(&'a string)
    Right(&'b string)

fn right['a, 'b](p: Pair['a, 'b], fallback: &'a string) -> &'a string:
    match p:
        Pair.Right(y) => y  # error: local-reference-escapes
        _ => fallback

fn count(fallback: &string) -> usize:
    let mut t = Token.Word(fallback)
    if fallback.len() > 0:
        text := "hello"
        t = Token.Word(&text)
    match t:  # error: local-reference-outlives-local
        Token.Word(w) => w.len()
        Token.End => 0
```

1. r[ref.lifetime.enum] A top-level enum may declare lifetime parameters, as in `enum Token[T, 'src]`.
2. r[ref.lifetime.enum.payload] A variant's payload field may write `&'a T` or `&'a mut T` with one of the enum's lifetimes. This payload does not count as an escape to a field.
3. r[ref.lifetime.enum.type] A type names a lifetime enum as it names a lifetime struct: [`ref.lifetime.struct.argument`](#r-ref.lifetime.struct.argument), [`.argument.count`](#r-ref.lifetime.struct.argument.count), [`.position`](#r-ref.lifetime.struct.position) and [`.field-elided`](#r-ref.lifetime.struct.field-elided) apply.
4. r[ref.lifetime.enum.holds] A lifetime enum holds a local reference ([`ref.local.holding`](#r-ref.local.holding)), so every rule of [Local References](#local-references) applies to its values.
5. r[ref.lifetime.enum.construct] A variant construction adds the origins of a payload field typed `&'a T` to the value's `'a` position only.
6. r[ref.lifetime.enum.match] A match binding of a payload field typed `&'a T` has the origins of the value's `'a` position. It is a copy of the payload ([`ref.match.copy`](#r-ref.match.copy)).
7. r[ref.lifetime.enum.other-payload] A payload field of another type is constructed and bound as [`ref.lifetime.struct.read.one-lifetime`](#r-ref.lifetime.struct.read.one-lifetime) and [`.read.mixed`](#r-ref.lifetime.struct.read.mixed) state for a field.
8. r[ref.lifetime.enum.fn-value] A variant constructor as a function value has a result whose lifetimes take the payload's lifetime, as an elided result does ([`ref.lifetime.struct.elide.result`](#r-ref.lifetime.struct.elide.result)). So `Token.Word` is a `fn(&T) -> Token[T]`.
9. r[ref.lifetime.enum.signature] A signature, an implementation's target and a function body name a lifetime enum without lifetime arguments as they name a lifetime struct. The rules [`ref.lifetime.struct.elide`](#r-ref.lifetime.struct.elide) to [`.body`](#r-ref.lifetime.struct.body) apply.

```hd complete
enum Token[T, 'src]:
    Word(&'src T)
    End

fn word['a](t: Token[string, 'a], fallback: &'a string) -> &'a string:
    match t:
        Token.Word(w) => w
        Token.End => fallback

fn make(src: &string) -> Token[string]:  # the result takes src's lifetime
    Token.Word(src)

impl[T, 'a] Token[T, 'a]:
    fn or(self, fallback: &'a T) -> &'a T:
        match self:
            Token.Word(w) => w
            Token.End => fallback

enum Pair['a, 'b]:
    Left(&'a string)
    Right(&'b string)

fn left['a, 'b](p: Pair['a, 'b], fallback: &'a string) -> &'a string:
    match p:
        Pair.Left(x) => x  # valid: the `'a` position only
        Pair.Right(_) => fallback

fn first(outer: string) -> usize:
    let mut kept = &outer
    if outer.len() > 0:
        inner := "hello"
        kept = left(Pair.Right(&inner), &outer)
    kept.len() + word(make(&outer), &outer).len()  # valid: kept does not point into inner
```

> **Why.** These are Rust's enum lifetimes, as in `enum Token<'a>`. A
> payload is a copy, so a match binding holds the payload's references
> with their origins, as reading a struct's field does.

See also: [Variant Payloads](08-data-and-enums.md#variant-payloads).

### Lifetime Stores

A function may store a local reference into a place its caller owns when the place's type names the reference's lifetime:

```text mixed lang/references/dependent-results/lifetime-stores/lifetime-store-other-lifetime.hd|lang/references/dependent-results/lifetime-stores/lifetime-store-unnamed-lifetime.hd|lang/references/dependent-results/lifetime-stores/lifetime-store-field-other-lifetime.hd|lang/references/dependent-results/lifetime-stores/lifetime-store-outlives-local.hd
struct User:
    name: string

fn bad['a, 'b](seen: &mut List[&'a User], u: &'b User) -> void:
    seen.push(u)  # error: local-reference-escapes

struct Two['a, 'b]:
    x: &'a string
    y: &'b string

fn bad_x['a, 'b](t: &mut Two['a, 'b], s: &'b string) -> void:
    t.x = s  # error: local-reference-escapes

fn remember['a](seen: &mut List[&'a User], u: &'a User) -> void:
    seen.push(u)

fn count(b: bool) -> usize:
    let mut seen: List[&User] = []
    if b:
        local := User { name: "local" }
        remember(&mut seen, &local)
    seen.len()  # error: local-reference-outlives-local
```

1. r[ref.lifetime.store] Consider a store through a parameter's reference into a caller-owned place. Check each reference position of the stored value against the lifetime named at that position of the place. So `*t = Two { x: a, y: b }` is valid with `t: &mut Two['a, 'b]`, `a: &'a string` and `b: &'b string`. A store into a field checks the field's positions only ([`ref.lifetime.store.field`](#r-ref.lifetime.store.field)). The value in each position must depend only on what a result of that position's lifetime may depend on ([`ref.lifetime.return`](#r-ref.lifetime.return)). Any other such store of a value that holds a local reference is an error ([`ref.dep.store`](#r-ref.dep.store)). Error: `local-reference-escapes`.
2. r[ref.lifetime.store.collection] A list's `push` and a map's index assignment store their value into the list's or the map's place. Thus `seen.push(u)` follows [`ref.lifetime.store`](#r-ref.lifetime.store) when `seen` is such a parameter.
3. r[ref.lifetime.store.call] A `&mut` parameter whose referent has a reference position of a lifetime variable, as `seen: &mut List[&'a T]`, is a place the call may store into. So the argument's place takes what the call's arguments in that lifetime's positions depend on, as for a type parameter ([`ref.generic.store`](#r-ref.generic.store)).

   A referent can hold references without reference positions of its own. Treat it as one position at its projection's lifetimes, such as `'a` for `d: &mut S::Item` with `S < Shelf['a]`. Consider `set(d, v)` for `fn set[T](dst: &mut T, x: T)`, `*d = v`, or storing into a field of `*d`. Each restricts `v` to the dependencies allowed for a result of `'a`.

   Through a bound, a trait method's `&mut Self::Item` parameter stands for the caller's place: with `S < Mk[&'a Point]`, `s.fill(d, v)` stores `v` into `*d` at `'a`.
4. r[ref.lifetime.store.argument] A type argument of a generic type may hold a local reference wherever the instance may hold one, by [`ref.local.holding`](#r-ref.local.holding). This includes a function body, a parameter's type, and a function's result. A list and a map follow this rule as any generic struct does, so `xs: List[&User]` and `seen: &mut List[&User]` are valid parameter types.
5. r[ref.lifetime.store.element] A value read from a list or a map, as `seen[0]` or the result of `get`, has the origins of the collection's elements.
6. r[ref.lifetime.store.field] Consider `t.x = s` with `t: &mut Two['a, 'b]`. A field store through such a reference checks each reference position of the field against the lifetime that position names. This holds at any depth, as `t.inner.x = s`. It also holds through a `&mut` of a part, as `r := &mut t.inner` then `r.x = s`. It also applies to fields with several lifetimes, as for field reads ([`ref.lifetime.struct.read.mixed`](#r-ref.lifetime.struct.read.mixed)). The value in each position must depend only on what a result of that position's lifetime may depend on.
7. r[ref.lifetime.store.field.call] At a call, each position of a `&mut` argument's place takes only what the arguments in that position's lifetime depend on. So after `set_x(&mut t, &s)`, `t`'s `'a` position holds `s`'s origins and its `'b` position does not.

```hd complete
struct User:
    name: string

fn remember[T, 'a](seen: &mut List[&'a T], u: &'a T) -> void:
    seen.push(u)  # u has 'a, as the list's elements do

fn index['a](by: &mut Map[string, &'a User], u: &'a User) -> void:
    by[u.name] = u

fn set['a](out: &mut (&'a User), u: &'a User) -> void:
    *out = u

struct Two['a, 'b]:
    x: &'a string
    y: &'b string

fn set_x['a, 'b](t: &mut Two['a, 'b], s: &'a string) -> void:
    t.x = s  # s has 'a, as x does

fn other(outer: string) -> usize:
    let mut kept = &outer
    if outer.len() > 0:
        inner := "inner"
        let mut t = Two { x: &outer, y: &outer }
        set_x(&mut t, &inner)
        kept = t.y
    kept.len()  # valid: t.y never held inner

fn total(a: User, b: User) -> usize:
    let mut seen: List[&User] = []
    remember(&mut seen, &a)
    remember(&mut seen, &b)
    let mut by: Map[string, &User] = {}
    index(&mut by, &a)
    seen[0].name.len() + seen[1].name.len() + by.len()  # valid: a and b are in scope
```

> **Why.** This is Rust's `fn remember<'a>(seen: &mut Vec<&'a User>, u:
> &'a User)`. The place's type says which references it may hold. The
> caller's list holds what the call stores, and its uses stay in their
> sources' scopes.

See also: [Generic Calls](#generic-calls), [Local Scope](#local-scope).

## Generic Locality

The bound `'static` marks a type parameter whose values may be kept past the call, because the type it stands for holds no local reference:

```hd complete
struct User:
    name: string

fn keep[T < 'static](value: T) -> *mut T:
    box(value)         # valid: T holds no local reference

fn later[T < Copy & 'static](value: T) -> fn() -> T:
    fn() -> T: value   # valid: the capture holds no local reference

fn demo(u: User) -> string:
    kept := keep(u)    # User meets 'static
    later(kept)().name
```

1. r[ref.generic.static] A type parameter bounded by `'static`, as in `T < 'static` or `W < Display & 'static`, stands only for a type that meets `'static`.
2. r[ref.generic.static.no-local] A type meets `'static` under two conditions. It holds no local reference other than a [static reference](#static-references), by [`ref.local.holding`](#r-ref.local.holding) and [`ref.local.holding.counted`](#r-ref.local.holding.counted). Each type parameter it names must be bounded by `'static`. A function type always meets it, since a closure captures no local reference.
3. r[ref.generic.static.error] At a call, a written or inferred type argument that does not meet `'static`, for a parameter bounded by it, is an error. Error: `local-reference-escapes`.
4. r[ref.generic.static.impl] An implementation whose type parameter is bounded by `'static` applies only where that parameter's argument meets `'static`, as for any other bound.
5. r[ref.generic.static.capture] A closure's capture whose type names a type parameter must meet `'static`, unless the closure may capture local references by [`ref.generic.outlives.argument`](#r-ref.generic.outlives.argument). Error: `local-reference-escapes`.
6. r[ref.generic.static.capture.scoped] A closure that [`ref.generic.outlives.argument`](#r-ref.generic.outlives.argument) lets capture local references may capture a value of any type parameter. For instance, a `require` block in a generic method reads the method's `T` arguments. The callee cannot keep such a closure past the call, so its captures reach no place that outlives the call.
7. r[ref.generic.static.no-fix] Neither diagnostic has a fix-it.
8. r[ref.generic.static.fn-conjunction] A generic callback that is kept past its call is bounded by both `'static` and `Fn(...)`. The bounds join with `&` in either order: `F < 'static & Fn(A) -> R` and `F < Fn(A) -> R & 'static` are equivalent.

```text mixed lang/references/generic-locality/static-bound-box-unbounded-parameter.hd|lang/references/generic-locality/static-bound-capture-unbounded-parameter.hd|lang/references/generic-locality/static-bound-local-reference-argument.hd
struct User:
    name: string

fn later[T](value: T) -> fn() -> T:
    fn() -> T: value  # error: local-reference-escapes

fn hold[T < 'static](value: T) -> void:
    pass

fn wrap(u: &User) -> void:
    hold(box(u))  # error: local-reference-escapes
```

> **Why.** This is Rust's `T: 'static`. A function value carries no
> lifetime, so a value kept in one must hold no local reference. A counted
> reference carries its referent's, as Rust's `Rc<&'a T>` does.

### Static References

A **static reference** `&'static T` refers to a value that lives for the whole program and never changes. It is made from a top-level binding, a constant literal, or data the compiler places in static memory, and it reads like a `&T`:

```hd complete lang/references/static-references/static-reference-sources-and-coercion.hd
struct Point:
    x: i32
    y: i32

let origin = Point { x: 3, y: 4 }

fn home() -> &'static Point:
    &origin  # valid: a top-level binding bound without `mut`

fn sum(p: &Point) -> i32:
    p.x + p.y

fn demo() -> i32:
    p := home()
    let x: &'static i32 = &origin.x
    let one: &'static i32 = &1
    sum(p) + *x + *one  # p coerces to &Point
```

1. r[ref.static.form] `&'static T` is a static reference type. Its operand takes the forms of `&T`'s, by [`ref.type.forms`](#r-ref.type.forms), and it may be written wherever a `&T` may.
2. r[ref.static.distinct] `&'static T` is distinct from `&T` and from `*T`, and invariant in `T`.
3. r[ref.static.coerce] A static reference coerces to `&T` where a `&T` is expected: an argument, a binding, a result, or the receiver of a `&self` method. The `&T` it gives depends on no local, so it may be returned from any function.
4. r[ref.static.place] `&e` makes a static reference when `e` is a top-level binding bound without `mut`. The same holds for a struct or tuple field reached from one through no reference.
5. r[ref.static.literal] `&e` makes a static reference when `e` is a constant literal: an integer, float, boolean, character, or string literal. The value lives in static memory, made once for the program.
6. r[ref.static.value] A parameter, a call result, or a binding of a static reference type is a static reference. So is a value the compiler places in static memory and gives that type.
7. r[ref.static.source.error] Any other expression where a static reference is expected is an error. That covers `&` of a local, a parameter, a `box`, a `let mut` top-level binding, or a call result. It covers `&` of a value reached through a `*T` or a `&T`, or of a field of any of them. It covers a `&T` or a `*T` value too. Error: `static-reference-source`.
8. r[ref.static.source.message] The diagnostic's message names the source and the three it may be. It has no fix-it.
9. r[ref.static.no-mut] `&'static mut T` is an error, since a source that can change would need a count. Error: `static-reference-mut`.
10. r[ref.static.not-local] A static reference is not a local reference, so the rules of [Local References](#local-references) do not hold for it. It may be stored in a field, an element, a box, or a top-level binding, and captured by any closure.
11. r[ref.static.no-count] Making, copying, or ending a static reference changes no count. Neither does a read through one, including a read of a counted reference or a function value the referent holds. The referent holds it for the whole program.

```text mixed lang/references/static-references/static-reference-from-a-local.hd|lang/references/static-references/static-reference-from-a-counted-reference.hd|lang/references/static-references/static-reference-through-a-counted-reference.hd|lang/references/static-references/static-reference-from-a-plain-reference.hd|lang/references/static-references/static-reference-from-a-mut-binding.hd|lang/references/static-references/static-reference-from-a-call-result.hd|lang/references/static-references/static-reference-from-a-parameter.hd|lang/references/static-references/static-reference-mut.hd
struct Point:
    x: i32

let origin = Point { x: 0 }
let mut moving = Point { x: 0 }
let shared: *Point = box(Point { x: 0 })

fn from_local() -> &'static Point:
    p := Point { x: 1 }
    &p  # error: static-reference-source

fn from_mut() -> &'static Point:
    &moving  # error: static-reference-source

fn from_counted() -> &'static Point:
    shared  # error: static-reference-source

fn from_plain(p: &Point) -> &'static Point:
    p  # error: static-reference-source

fn writable(p: &'static mut Point) -> void:  # error: static-reference-mut
    pass
```

> **Why.** hd follows Rust's `&'static T` for the type and its coercion
> to a shorter-lived `&T`. It follows Swift's immortal objects for the
> cost. A referent that is never freed needs no count, so a read through
> it takes no retain or release. Unlike Rust, hd has no `&'static mut T`, since
> Rust's `static mut` is `unsafe` and a writable source would need a
> count. Rust promotes any constant expression; hd takes only a literal or
> a top-level binding, so the source is visible where it is written.

### Lifetime Bounds

A type parameter bounded by a declared lifetime stands for a type whose values may hold local references of that lifetime. Thus a struct may store a closure that captures one:

```hd complete
use std.ops.FnMut

struct Counter:
    n: i32

struct Button[F < FnMut() -> void & 'a, 'a]:
    on_click: F

fn press[F < FnMut() -> void & 'a, 'a](mut b: Button[F, 'a]) -> void:
    (b.on_click)()

fn bump(c: &mut Counter) -> void:
    b := Button { on_click: fn(): c.n += 1 }  # captures the local reference c
    press(b)

fn twice[F < FnMut() -> void](mut f: F) -> void:
    f()
    f()

fn bump_twice(c: &mut Counter) -> void:
    twice(fn(): c.n += 1)  # captures c for the call

struct Plain[F < FnMut() -> void]:
    on_click: F

fn click(c: &mut Counter) -> void:
    let mut p = Plain { on_click: fn(): c.n += 1 }  # p holds c
    (p.on_click)()

struct Shift:
    offset: i32

impl Shift:
    fn apply(&self, xs: List[i32]) -> List[i32]:
        xs.into_iter().map(fn(x: i32) -> i32: x + self.offset).collect()  # the adapter holds self
```

1. r[ref.generic.outlives] A type parameter may be bounded by one lifetime that is in scope, as in `F < FnMut() -> void & 'a`. Its argument may hold local references of that lifetime.
2. r[ref.generic.outlives.one] A second lifetime bound on one type parameter is not checked yet, so it is an error. Error: `references-not-yet-checked`.
3. r[ref.generic.outlives.field] A struct literal may give a function value with captured origins to a field whose type is a type parameter that `'static` does not bound. A closure written there may capture local references. The struct value holds the captured origins in that parameter's positions, as [`ref.generic.outlives.instance`](#r-ref.generic.outlives.instance) states. Error: `local-reference-escapes`.
4. r[ref.generic.outlives.position] A field whose type parameter has a lifetime bound lies in that lifetime's position. A literal adds the closure's captured origins to that position, and reading the field gives a function value with that position's origins.
5. r[ref.generic.outlives.read] Returning a function value with captured origins where the result has no source for those origins is an error. Error: `local-reference-escapes`.
6. r[ref.generic.outlives.box] Boxing a function value with captured origins, or passing it for a type parameter bounded by `'static`, is an error. Error: `local-reference-escapes`.
7. r[ref.generic.outlives.read-only] A store through a captured `&mut` reference, as `c.n += 1` above, changes a capture. Such a closure needs an `FnMut` bound, as [`fn.trait.read-only`](07-functions.md#r-fn.trait.read-only) states. Error: `not-writable`.
8. r[ref.generic.outlives.argument] A closure written as a call argument for a parameter of a bare type parameter `F`, as `mut f: F`, may capture local references. The callee's signature must not name `F` inside a function type or an opaque type, and `'static` must not bound `F`. Error: `local-reference-escapes`.
9. r[ref.generic.outlives.argument-origins] The call's result holds the captured origins in `F`'s positions, as [`ref.generic.call`](#r-ref.generic.call) states. A lifetime bound on `F` puts them in that lifetime's positions too.
10. r[ref.generic.outlives.argument-result] What such a closure returns may borrow its captured origins, by [`fn.closure.lifetime.return.scoped`](07-functions.md#r-fn.closure.lifetime.return.scoped). The closure's value holds those origins in its own positions.
11. r[ref.generic.outlives.argument-result.param] A type parameter that `F`'s bound names in its result, as `R` of `F < Fn(T) -> R`, holds the captured origins too. So do its positions in the call's result and in its arguments, as `*out` of `out: &mut R`.
12. r[ref.generic.outlives.argument-result.own] A position of the bound's result that no type parameter fills, as the suspension of `Suspend[U]`, may go anywhere the callee puts one. Each such position in the call's result, or behind a `&mut` argument, holds the captured origins.
13. r[ref.generic.outlives.argument-result.static] A value the closure returns at a position of a type parameter bounded by `'static` must hold no local reference. Error: `local-reference-escapes`.
14. r[ref.generic.outlives.argument-result.call] A call of a function value holds, in each result position with no source, what the value captured. With `g := same(f)`, `g()` holds what `f` captured.
15. r[ref.generic.outlives.instance] A function type that a type argument puts inside another type, as `F` in `MapIter[I, T, U, F]` or `Plain[F]`, is a position of that type. It holds what its closure captured, so a result such as `xs.into_iter().map(...)` carries the captures and follows [`ref.generic.outlives.read`](#r-ref.generic.outlives.read).
16. r[ref.generic.outlives.written] A function type written inside another type of a parameter, as in `Option[fn() -> void]` or `MapIter[ListIter[i32], i32, i32]`, holds no captured origins. Passing a value whose function value there captures local references is an error. Error: `local-reference-escapes`.

```text error-fragment lang/references/generic-locality/lifetime-bound-two-lifetimes.hd|lang/references/generic-locality/fn-bound-literal-outlives.hd|lang/references/generic-locality/fn-bound-lifetime-box.hd|lang/references/generic-locality/fn-bound-lifetime-return.hd|lang/references/generic-locality/fn-bound-lifetime-read-only.hd|lang/references/generic-locality/fn-bound-argument-nested.hd|lang/references/generic-locality/fn-bound-argument-return.hd|lang/references/generic-locality/fn-bound-argument-outlives.hd
struct Plain[F < FnMut() -> void]:
    on_click: F

struct Label[F < Fn() -> void & 'a, 'a]:
    on_show: F

fn view['a, 'b, T < 'a & 'b](value: T) -> void:  # error: references-not-yet-checked
    pass

fn plain(flag: bool) -> void:
    let mut p = Plain { on_click: fn(): pass }
    if flag:
        let mut inner = Counter { n: +2 }
        r := &mut inner
        p = Plain { on_click: fn(): r.n += 1 }
    (p.on_click)()  # error: local-reference-outlives-local

fn show(c: &mut Counter) -> void:
    l := Label { on_show: fn(): c.n += 1 }  # error: not-writable

fn keep(c: &mut Counter) -> void:
    b := Button { on_click: fn(): c.n += 1 }
    kept := box(b.on_click)  # error: local-reference-escapes

fn make() -> fn() -> void:
    let mut x = Counter { n: +0 }
    r := &mut x
    b := Button { on_click: fn(): r.n += 1 }
    b.on_click  # error: local-reference-escapes

fn wrap[F < FnMut() -> void](f: F) -> Plain[F]:
    Plain { on_click: f }

fn same[F < FnMut() -> void](f: F) -> F:
    f

fn first[F < Fn() -> i32 & 'a, 'a](c: &'a Counter, f: F) -> &'a Counter:
    c

fn nested(c: &mut Counter) -> Plain[fn() -> void]:
    wrap(fn(): c.n += 1)  # error: local-reference-escapes

fn escape() -> fn() -> void:
    let mut x = Counter { n: +0 }
    r := &mut x
    same(fn(): r.n += 1)  # error: local-reference-escapes

fn pick(outer: &Counter) -> i32:
    let mut r: &Counter = outer
    if outer.n > 0:
        inner := Counter { n: +2 }
        p := &inner
        r = first(outer, fn() -> i32: p.n)
    r.n  # error: local-reference-outlives-local
```

> **Why.** This is Rust's `F: FnMut() + 'a`. A `fn(...)` type carries no
> lifetime, so the struct's lifetime holds what its closure captures. A
> closure argument for a bare `F` is Rust's inferred closure lifetime: the
> call's result carries its captures, also inside an adapter such as
> `Map<I, F>`. A struct literal infers `F` as such a call does. A `fn(...)` type written in a parameter's type is Rust's
> function pointer, which captures nothing.

See also: [Static Fn Bounds](07-functions.md#static-fn-bounds),
[Lifetime Structs](#lifetime-structs).

### Generic Calls

A type argument may hold a local reference, so a generic function or method works on references as on any other value:

```hd complete
struct User:
    name: string

struct Pair:
    left: User
    right: User

fn id[T](value: T) -> T:
    value

fn left_or_right(pair: &Pair, left: bool) -> &User:
    let o: (&User)? = if left: .Some(&pair.left) else: .None
    o.unwrap_or(&pair.right)  # borrows from pair

fn demo(u: &User) -> usize:
    n := id(&u.name)          # n borrows from u
    n.len()
```

1. r[ref.generic.local] A written or inferred type argument of a function, a method, or an implementation may hold a local reference.
2. r[ref.generic.local.local-function] A type argument of a local function never holds one yet. Error: `local-reference-escapes`.
3. r[ref.generic.call] Consider a reference position added to a call's result by a type argument. It depends on the corresponding positions in arguments where the same type parameter occurs. This follows the lifetime-variable rule ([`ref.lifetime.call`](#r-ref.lifetime.call)). It depends on no other argument but those [`ref.generic.call.function`](#r-ref.generic.call.function) adds. With `fn pick[T](x: T) -> T` and `T = (&'a A, &'b B)`, `pick(t)._0` depends on `t._0` and not on `t._1`. A position the type parameter adds to no argument depends on nothing.

   A type argument with no reference position of its own that still holds references, as a projection `S::Item` does, passes them whole. A result of type `T`, as of `fn id[T](x: T) -> T`, holds what the argument for `T` held, and no lifetime elides to it ([`ref.dep.elide`](#r-ref.dep.elide)). Through a bound that fixes the type argument, as `S < Put[T::Item]`, the argument is at that type's lifetimes.
4. r[ref.generic.call.function] Consider a function value passed for a function type or an `Fn`-bounded type parameter. It may return what the callee passes it at another type parameter's positions, as its own map says ([`fn.type.lifetime.result.param.position.shared`](07-functions.md#r-fn.type.lifetime.result.param.position.shared)). Suppose a type parameter in that function's result adds a position to the call's result or behind a `&mut` argument. That position then also depends on the other type parameter's argument positions. A nested function type whose value the call does not pass directly depends on all of them. Error: `local-reference-outlives-local`.

   Thus `opt.and_then(fn(v): v.first_child())` depends on what `opt` holds. Using it after the block of what `opt` points into has ended is an error. With `first[T, U](f: fn(T, U) -> T, x: T, y: U) -> T`, `first(right, p, q)` depends on `q` when `right` returns its second input. The call `first(left, p, q)` does not when `left` returns its first.
5. r[ref.generic.call.line-up] Each argument lines up with its parameter's type instantiated at the call. A trait value given for `&T` lines up with that reference, and a position of a projection such as `P::Out` is a position of `P`.
6. r[ref.generic.store] A parameter `&mut P`, whose `P` names a type parameter, is a place the call may store into. So the argument's place takes what that type parameter's other argument positions depend on, as `*p = v` does ([`ref.dep.store`](#r-ref.dep.store)).
7. r[ref.generic.body] A generic body treats a value of a type parameter as one that may hold a local reference. It may return it or pass it on, and keeps it past the call only under `'static`.

```text mixed lang/references/generic-locality/generic-call-result-local.hd|lang/references/generic-locality/generic-store-outlives-local.hd|lang/references/generic-locality/generic-store-caller-place.hd|lang/references/generic-locality/generic-local-function-reference-argument.hd
struct User:
    name: string

struct Holder[T]:
    value: T

fn id[T](value: T) -> T:
    value

fn put[T](h: &mut Holder[T], value: T) -> void:
    h.value = value

fn bad_id(u: &User) -> &string:
    local := User { name: "x" }
    id(&local.name)  # error: local-reference-escapes

fn bad_put(u: &User) -> usize:
    let mut h = Holder { value: u }
    if u.name.len() > 0:
        local := User { name: "y" }
        put(&mut h, &local)
    h.value.name.len()  # error: local-reference-outlives-local

fn bad_store(h: &mut Holder[&User], u: &User) -> void:
    put(h, u)  # error: local-reference-escapes

fn bad_local(u: &User) -> void:
    fn same[T](value: T) -> T:
        value
    _ := same(u)  # error: local-reference-escapes
```

> **Why.** This is Rust's model: a type argument's lifetimes travel with
> it, so a call's result borrows what its arguments in that parameter's
> positions borrow.

## Reading Through A Reference

Field access and method calls read through a reference automatically, and `*r` reads the whole value.

```hd complete
struct Vec2:
    x: f64
    y: f64

impl Vec2:
    fn len2(self) -> f64:
        self.x * self.x + self.y * self.y

fn demo(r: &Vec2) -> f64:
    copy := *r     # a copy of the whole value
    r.x + r.len2() + copy.y
```

1. r[ref.read.auto] A field read or a method call on a reference applies to the value it refers to. Thus `r.x` reads the field `x` of that value, and `r.len2()` calls `len2` on it.
2. r[ref.read.auto.levels] The read goes through every reference level, `&`, `&mut`, `*`, and `*mut` alike: with `x: &*mut User`, `x.name` reads `(*(*x)).name`, and `x.describe()` calls `describe` on the `User`.
3. r[ref.read.auto.method-level] A method call stops at the first level whose referent has the method itself, as Rust's auto-deref does. With `x: &*T` and an `impl Display for *T`, `x.to_string()` calls that impl's method.
4. r[ref.read.auto.by-value] Before it reads through a reference of type `R`, a method call takes a method of `R`'s own whose receiver is `self`. The exception is when the referent's method of that name has the receiver type `R` itself. These receiver types are `&self` for `&T`, `&mut self` for `&mut T`, `*self` for `*T`, and `*mut self` for `*mut T`.

   This is Rust's probe order, which tries the receiver's type by value before it reads through it. With an `impl Walk for &mut Cursor` whose `rest(self)` walks the cursor, `(&mut c).rest()` calls that method on the reference and walks `c` itself, not a copy of it.
5. r[ref.read.auto.write] A field write or a `&mut self` call through several levels needs only the last level to be writable, as `(*x).f = v` does by [`ref.read.shallow`](#r-ref.read.shallow). Thus `x.age = 1` is valid with `x: &*mut User` and an error with `x: &mut *User`. Error: `not-writable`.
6. r[ref.read.auto.explicit] Only field access and method calls read through every level. A condition, a cast, a range bound, `?`, a spread, and a call of a function value keep an explicit `*`.
7. r[ref.deref.read] `*r` reads the whole value `r` refers to. The result is a copy.
8. r[ref.deref.kinds] `*r` reads through a counted and a local reference alike.
9. r[ref.deref.not-reference] `*e` on a value that is not a reference is an error. Error: `type-mismatch`.
10. r[ref.read.type] A read through a writable reference, `*mut T` or `&mut T`, has type `T`, and the value it reaches is a writable place.
11. r[ref.read.shallow] A read through a read-only reference, `*T` or `&T`, keeps its declared type; the reference makes only the value it refers to read-only.
12. r[ref.read.index.declared] An index on a reference to a list, map, or string reads an element of the referenced value.

With `Team { name: string, lead: *mut User }` and `t: &Team`:

| Expression | Result |
| --- | --- |
| `t.name = "x"` | Error: `not-writable`; the referenced value is read-only. |
| `t.lead.age = +1` | Valid; `lead` retains `*mut User`. |
| `t.lead.birthday()` | Valid for a `&mut self` method. |
| `x := t.lead` | `x` has type `*mut User`. |
| `*t` | A copy of type `Team`, with its declared field types. |

```text complete lang/references/reading-through-a-reference/reference-copy-out.hd
struct User:
    age: i32

struct Team:
    name: string
    lead: *mut User

fn copy(t: &Team) -> Team:
    *t

fn dup[T < Copy](t: &T) -> T:
    *t

fn edit(t: &Team) -> void:
    x := t.lead
    x.age = +1
```

## Matching Through A Reference

A pattern that tests a value reads through a reference, as a field access does, so a recursive enum is matched through its `*` links.

```hd complete
enum Expr:
    Num(n: i64)
    Add(left: *Expr, right: *Expr)

fn eval(e: &Expr) -> i64:
    match e:
        .Num(n) => n
        .Add(.Num(a), r) => a + eval(r)
        .Add(l, r) => eval(l) + eval(r)
```

1. r[ref.match.read] Variant, tuple, data, literal and range patterns match the referent when applied to a reference. This covers `*T`, `*mut T`, `&T` and `&mut T`.
2. r[ref.match.nested] The rule applies at every depth: a nested pattern reads through a payload field, a tuple element, or a struct field of reference type.
3. r[ref.match.binding] A binding or `_` matched against a reference takes the reference itself, so `whole => whole is e` is `true`.
4. r[ref.match.copy] A copied payload or field that a pattern binds below such a read is a copy of it, read at the time of the match.
5. r[ref.match.declared-type] A binding copied by a pattern through a reference keeps its declared type.
6. r[ref.match.borrow] Below a `&T` or `&mut T`, a pattern binds a payload or field whose type is not copied as a reference to it. The binding has type `&F` below a `&T`, and `&mut F` below a `&mut T` with no `&` above it. Error: `type-mismatch` where an `F` is expected.
7. r[ref.match.borrow.excl] Such a binding is a reference to the matched place, like `&*r` or `&mut *r`. [`ref.excl.mut`](#r-ref.excl.mut) and [`ref.excl.shared`](#r-ref.excl.shared) apply to it while it is live. Error: `conflicting-access`.

```text complete lang/references/matching-through-a-reference/match-reference-declared-payload.hd
enum Holder:
    Empty
    Cell(value: *mut i64)

fn reset(h: &Holder) -> void:
    match h:
        .Cell(value) =>
            *value = 0
        .Empty => pass
```

```text mixed lang/references/matching-through-a-reference/match-reference-payload-borrow.hd|lang/references/matching-through-a-reference/match-reference-payload-borrow-type.hd|lang/references/matching-through-a-reference/match-reference-payload-borrow-conflict.hd
struct Photo:
    width: i32

impl !Copy for Photo

enum Slot:
    Empty
    Full(Photo)

fn widen(r: &mut Slot) -> void:
    match r:
        .Full(p) => p.width += 1   # p: &mut Photo
        .Empty => pass
```

> **Why.** A copied binding is a value, so a later write to the matched
> place does not change it. A payload that is not copied cannot be read
> out of a place behind a reference. The pattern therefore lends it instead.
> The exclusivity rules keep the enum's variant fixed while the loan is live.

See also: [Payload Bindings](06-control-flow.md#payload-bindings),
[Exhaustiveness](06-control-flow.md#exhaustiveness).

## Writing Through A Reference

`*r = v` replaces the value `r` refers to, and a field assignment through a writable reference writes the referenced value's field.

```hd complete
struct Point:
    x: i32
    y: i32

fn reset(r: &mut Point) -> void:
    *r = Point { x: 0, y: 0 }
    r.x += 1
```

1. r[ref.deref.write] `*r = v` and `*r op= v` replace the value `r` refers to. `r` must be a writable reference, `*mut` or `&mut`. Error: `not-writable`.
2. r[ref.write.field] Assigning a field through a reference, as in `r.x = v`, writes the field of the referenced value. The reference must be a writable one, `*mut` or `&mut`. Error: `not-writable`.
3. r[ref.write.seen] The write is seen through every reference to the place, and through the place itself.
4. r[ref.write.no-exclusivity] A counted writable reference, `*mut T`, is not exclusive: other references to the same place may exist and be used. A `&mut T` is exclusive while it is live, as [Writes While Borrowed](#writes-while-borrowed) states.
5. r[ref.write.index] Through a list or map reference, `r[i] = v` and `r[i] op= v` store into the referenced value. A change of that value through a method call, as in `r.push(x)`, changes it in place as well. These changes require a writable `*mut` or `&mut` reference. Error: `not-writable`.

```text mixed lang/references/writing-through-a-reference/reference-deref-write-shared.hd|lang/references/writing-through-a-reference/reference-write-through-shared-field.hd
struct Point:
    x: i32
    y: i32

fn invalid(r: &Point) -> void:
    *r = Point { x: 0, y: 0 }  # error: not-writable
    r.x = 1                    # error: not-writable
```

> **Why.** A counted reference never dangles, so a write through another
> path cannot free what a reference reads. Exclusivity would forbid only
> aliasing that is safe.

## Identity

`r is s` is true when the references `r` and `s` refer to the same place.

```hd complete
@derive(Eq)
struct Point:
    x: i32
    y: i32

fn demo() -> bool:
    p := Point { x: 1, y: 2 }
    q := Point { x: 1, y: 2 }
    r := &p
    s := &p
    t := &q
    r is s && !(s is t) && *s == *t
```

1. r[ref.identity.same-place] `r is s` with two references is true when both refer to the same place, and false otherwise. Two places that hold equal values are different places.
2. r[ref.identity.places] Two references refer to the same place when they start at the same root and read the same struct fields from it. A root is one execution of a local's declaration, one call's parameter, a top-level binding, or one new object.
3. r[ref.identity.copies] Copying a reference, converting it to another kind or making it read-only preserves its place. Passing or returning a reference also preserves that place.
4. r[ref.identity.mutability] `is` compares references of either kind and either mutability, such as a `&T` with a `*mut T`, since all may refer to one place.
5. r[ref.identity.incompatible] `is` between references to different types is an error. Error: `incompatible-identity-operands`.
6. r[ref.identity.non-reference] `is` between a reference and a value without identity, such as a struct, is an error. Error: `identity-requires-references`.
7. r[ref.identity.values] A struct, tuple, or enum value has no identity, even when it holds references, so `is` on one is an error. Error: `identity-requires-references`.
8. r[ref.identity.optional] An optional reference, `*T?`, holds one reference or none. The reference matched out of `.Some(r)` refers to the place `r` refers to.

```text mixed lang/references/identity/reference-identity-different-types.hd|lang/references/identity/reference-identity-value-operand.hd
struct Point:
    x: i32

fn same(a: &i32, b: &i64, p: &Point, v: Point) -> void:
    one := a is b  # error: incompatible-identity-operands
    two := p is v  # error: identity-requires-references
```

> **Why.** A counted reference in hd never dangles, so code may
> keep one in a field or a list. Code that keeps references needs to ask
> whether two of them are the same object, as a graph walk or an
> observer list does. The operator `is` answers without reading the values.

### Equality Of References

`==` between two counted references is an error, because `is` and `*r == *s`
say which comparison is meant. Between two local references it compares
values.

1. r[ref.identity.no-equality] `==` and `!=` with two counted reference operands, of types `*T` or `*mut T`, are an error. Error: `reference-equality`.
2. r[ref.identity.no-equality.fix] The diagnostic has two fix-its: one writes `r is s`, or `!(r is s)` for `!=`, and compares places; the other writes `*r == *s`, or `*r != *s`, and compares values.
3. r[ref.identity.generic-eq] A reference type implements `Eq` when its value type does, and `Hash` when its value type does. They compare and hash the values the references refer to, as [Reference Equality](../std/cmp.md#reference-equality) states. So generic code and a derived `Eq` compare through references.
4. r[ref.identity.local-equality] `==` and `!=` with two local reference operands, of types `&T` or `&mut T`, compare the values they refer to, by [`expr.op.ref-read.equal-values`](05-expressions.md#r-expr.op.ref-read.equal-values).

```text mixed lang/references/identity/reference-equality.hd|lang/references/identity/reference-inequality.hd|lang/references/identity/reference-equality-local-values.hd
fn same(a: *i32, b: *i32) -> bool:
    a == b  # error: reference-equality

fn equal(a: &i32, b: &i32) -> bool:
    a == b  # valid: compares the values
```

> **Why.** Go's `==` on pointers compares addresses, and Rust's compares
> contents. A counted reference is a shared object, where an author from
> either language would guess wrong half the time, so neither guess
> compiles. A local reference lends a value to one call, so it compares as
> that value, as in Rust.

See also: [Derived Implementations](09-traits.md#derived-implementations),
[Identity](05-expressions.md#identity).

## Element References

`&xs[i]` and `&mut xs[i]` refer to the slot `i` of the list `xs`. The references `&m[k]` and `&mut m[k]` refer to the value of the key `k` in the map `m`. An element reference lives until its last use, including when a binding or dependent result holds it.

```hd complete
struct Player:
    name: string
    score: i32

fn reward(player: &mut Player, points: i32) -> void:
    player.score += points

fn rewarded(players: List[Player], best: usize) -> List[Player]:
    let mut out = players
    reward(&mut out[best], 10)  # changes out[best] during the call
    out[best].score += 1        # the element is a place without a reference too
    out.push(Player { name: "new", score: 0 })  # the call's access has ended
    out
```

1. r[ref.elem.place] `&xs[i]` and `&mut xs[i]`, where `xs` is a list, are **element references**: they refer to the slot `i` of the list. A struct field read from the element extends the place, as in `&mut xs[i].pos`. An element of an inner list is a slot of that list, as in `&mut grid[r][c]`.
2. r[ref.elem.map] `&m[k]` and `&mut m[k]`, where `m` is a map, are element references too: they refer to the value of the key `k` in `m`. Each rule of this section holds for them, with the key in place of the index.
3. r[ref.elem.index] The index is evaluated and checked once, when the reference is taken. An index that is not less than the list's length is a checked runtime panic. Panic: `index-out-of-bounds`.
4. r[ref.elem.map.key] A key that the map does not hold is a checked runtime panic when the reference is taken, as a read of `m[k]` is. Panic: `index-out-of-bounds`.
5. r[ref.elem.slot] An element reference names a slot, never the value in it. A read through it sees whatever value its slot holds, and a write replaces that value. After elements move between slots, as a sort or a swap moves them, it sees the element in its slot.
6. r[ref.elem.writable] `&mut xs[i]` needs `xs` in a writable place, as an element store does ([`types.coll.writable.store`](04-type-system.md#r-types.coll.writable.store)). Its fix-it makes the binding writable. Error: `not-writable`.
7. r[ref.elem.writable.shared] `&xs[i]` needs no writable place, so it may refer into a `:=` list or a value parameter.
8. r[ref.elem.through-reference] `xs` may be a reference to a list: `&r[i]` and `&mut r[i]` refer to the slot `i` of the list `r` refers to. Through a read-only reference, `*T` or `&T`, `&mut r[i]` is an error. Error: `not-writable`.
9. r[ref.elem.identity] Two element references denote the same place when they read the same struct fields from the same slot of the same list.
10. r[ref.elem.trait-accessors] A reference returned by `Index.index` or `IndexMut.index_mut` is an element reference and follows the same lifetime and access rules as a built-in element reference.

```text mixed lang/references/element-references/element-reference-mut-short-binding.hd
fn bump(score: &mut i32) -> void:
    *score += 1

fn invalid() -> void:
    xs := [+1, 2]
    bump(&mut xs[0])  # error: not-writable
```

> **Why.** A list grows by moving its elements. Go keeps the old array
> alive, so a write through an old pointer silently stops reaching the
> slice. An element reference instead holds its collection while it
> lives, so nothing can move or detach its slot. A handle that survives a
> sort is a reference stored in the list, `List[*mut Player]`, or an ID.

### Call-Scoped Access

An element reference is a local reference value. `&xs[i]` is the result of
`Index.index(&xs, i)` and `&mut xs[i]` the result of
`IndexMut.index_mut(&mut xs, i)`. The reference holds the whole
collection until its last use, as any call result holds what its call
borrowed.

```text mixed lang/references/element-references/element-access-conflict-reference.hd|lang/references/element-references/element-binding-push-while-live.hd|lang/references/element-references/element-reference-binding.hd|lang/references/element-references/a-store-to-another-element-while-a-mut-element-reference-is-live-conflicts.hd|lang/references/element-references/a-push-on-a-list-element-reading-its-list-conflicts.hd
fn bump(score: &mut i32) -> void:
    *score += 1

fn record(scores: &mut List[i32], score: &mut i32) -> void:
    scores.push(*score)

fn demo() -> void:
    let mut scores = [+1, 2]
    bump(&mut scores[0])                 # valid: the access ends after this use
    record(&mut scores, &mut scores[0])  # error: conflicting-access
    best := &mut scores[1]
    scores.push(3)                       # error: conflicting-access
    n := scores.len()                    # error: conflicting-access
    scores[0] = 5                        # error: conflicting-access
    *best += 1
    scores.push(4)                       # valid: after best's last use

fn nested() -> void:
    let mut rows: List[List[i32]] = [[+1], [2]]
    rows[0].push(i32(rows.len()))        # error: conflicting-access
    n := i32(rows.len())
    rows[0].push(n)                      # valid: the read ends first
```

1. r[ref.elem.local-value] An element reference is a local reference value. It may be bound, assigned, passed, and used as the source or result of a dependent call. It follows every rule of [Local References](#local-references) and [Dependent Results](#dependent-results).
2. r[ref.elem.access.live] The reference's **access** to its collection begins when the reference is taken and ends after its last use, by [`ref.excl.live`](#r-ref.excl.live).
3. r[ref.elem.access.index] `&xs[i]` is the reference `Index.index(&xs, i)` returns. The expression `&mut xs[i]`, or a change through `xs[i]` such as `xs[i].push(v)`, takes the one `IndexMut.index_mut(&mut xs, i)` returns ([`expr.index.trait.mutable-place`](05-expressions.md#r-expr.index.trait.mutable-place)). Each holds the reference its call took, by [`ref.excl.call`](#r-ref.excl.call). A `&` element reference is a shared reference to the whole collection, and a `&mut` one an exclusive reference to it.
4. r[ref.elem.access.length] While a `&` element reference lives, writing or moving its collection or a containing place is an error. See [`ref.excl.shared`](#r-ref.excl.shared) and [`ref.excl.move`](#r-ref.excl.move). A store to any element, the referenced one included, is such a write, as is a `&mut` of an element. Reads of the collection stay valid. Error: `conflicting-access`.
   - The collection is a place that [`ref.excl.place`](#r-ref.excl.place) covers, so it may be reached through a `&mut` parameter.
   - A change is a call that takes `&mut` of the collection or of a place that holds it. These calls include `push`, `insert`, `remove`, `pop`, `clear`, `reserve`, an element store, and a map store of any key. Assigning a whole value to it, as in `xs = []`, is also such a change.
5. r[ref.elem.access.exclusive] A live `&mut` element reference permits access to its collection or a containing place only through that reference. Other uses violate [`ref.excl.mut`](#r-ref.excl.mut). A read of any element, a `len()` or another method call, a store, and another element reference are such uses. Error: `conflicting-access`.
6. r[ref.elem.access.temporary] A change through an element place, as in `xs[i].push(v)` or `m[k].count += 1`, takes its `&mut` element reference before its arguments run. The reference stays live until the change runs ([`ref.excl.live`](#r-ref.excl.live)). A change through a pointer read from an element, as in `nodes[0].value += 1` where the element is a `*mut Node`, reads the element slot only. It takes the `&` element reference `Index` gives, which ends once the pointer is read. An argument that uses the collection, as in `xs[0].push(i32(xs.len()))`, is an error. Error: `conflicting-access`.
7. r[ref.elem.unaliased] A collection is **unaliased** when it is a local binding or a value parameter. It can also be a struct field or element reached from one through no reference.
8. r[ref.elem.access.alias] Where a `*T` or a variable a closure shares reaches the collection, the element reference holds that object as [Conflicts Through Aliases](#conflicts-through-aliases) says. A change through another path panics. Panic: `borrow-conflict`.

> **Why.** This is Rust's borrow rule for `Index` and `IndexMut`, which
> Swift's Law of Exclusivity matches for an `inout` element. An element
> reference is an ordinary call result, so the rules for references,
> calls and temporaries cover it with no rule of its own. A conflict
> is caught at compile time where every path to the collection is in
> view. A pointer loan catches it where a pointer or a shared variable may
> reach it.

See also: [Element Reference Loops](06-control-flow.md#element-reference-loops),
[Collection Values](04-type-system.md#collection-values),
[Map Values](04-type-system.md#map-values).

## Captured References

A closure that captures a counted reference copies the reference, so the closure and its scope refer to the same place:

```hd complete
struct Point:
    x: i32
    y: i32

fn bump(p: *mut Point) -> fn() -> void:
    fn() -> void: p.x = p.x + 1

fn demo() -> i32:
    origin := box(Point { x: 0, y: 0 })
    step := bump(origin)
    step()
    step()
    origin.x
```

1. r[ref.capture.copy] Capturing a counted reference copies the reference. The copy and the original refer to the same place, as any two copies of a reference do ([`ref.place.alias`](#r-ref.place.alias)).
2. r[ref.capture.write-through] A write through a captured `*mut T` changes the place it refers to, and every other path to that place sees the write.
3. r[ref.capture.variable] A captured `let` variable that holds a counted reference is shared like any variable. Assigning it another reference changes the place that the closure and its scope both use.

> **Why.** A reference already names a place, so copying it shares that
> place.

See also: [Copied And Shared Captures](07-functions.md#copied-and-shared-captures),
[`ref.read.shallow`](#r-ref.read.shallow).

## Moves

A `&mut T` value is never copied. A binding that gives its value away **moves** it, and the binding may not be used again until it is assigned. A call that expects `&mut` **reborrows** the binding instead: it lends what the binding refers to for the call.

```hd complete
struct Counter:
    count: i32

fn bump(c: &mut Counter) -> void:
    c.count += 1

fn keep[T](x: T) -> void: pass

fn demo(c: &mut Counter) -> void:
    bump(c)        # a reborrow: c stays usable
    bump(c)
    keep(&mut *c)  # an explicit reborrow
    d := c         # c moves into d
    bump(d)
```

1. r[ref.move.mut] A `&mut T` value is moved, not copied. A `*mut T` or `&T` value is copied.
2. r[ref.move.holds] A value whose type holds a `&mut` is moved, not copied. A type holds a `&mut` when it is `&mut T`. It also holds one when a struct's field, an enum's payload, a newtype's base, or a tuple's, optional's, or union's member holds one. `SpanMut[T, 'a]` holds one. [Copy](#copy) names the other types whose values move.
3. r[ref.move.sites] A read of a whole binding that is not copied moves its value at each site in the table below. No `&mut` type is expected at these sites.
4. r[ref.move.field] At each site below, reading a binding's field moves it out if its type is not copied. The binding is then partly moved. A site that expects a `&mut` type reborrows the field instead, as for a binding. A field of a field moves the same way.
5. r[ref.move.pattern] A `match` arm or `let` pattern that binds a value whose type is not copied moves that value out of the matched value. When the matched value is a binding, or a field of one, a bound payload or field moves out as a field does. This leaves a partial move as in [`ref.move.field`](#r-ref.move.field). A `_` pattern moves nothing, and neither does binding only copied parts. A pattern matched through a reference binds as [Matching Through A Reference](#matching-through-a-reference) states.
6. r[ref.move.out-of-place] Consider a place behind `&T`, `&mut T`, `*T` or `*mut T`. At each site below, reading a non-copied value from that place is an error. Such a place is `*r`, or a field reached through `r`, such as `r.target`. A site that expects a `&mut` type reborrows instead. Error: `move-out-of-place`.
7. r[ref.move.out-of-place.capture] Consider a binding captured by the enclosing closure. At each site below, reading a non-copied value from that binding or its fields is an error. The closure may be called any number of times ([`fn.capture.call.any`](07-functions.md#r-fn.capture.call.any)). Borrowing the binding and calling a `&self` method on it read nothing out. Error: `move-out-of-place`.
8. r[ref.move.out-of-place.cell] After the closure escapes, that read also fails in the binding's own scope. The binding lives in the cell it shares with the closure ([`fn.capture.cell`](07-functions.md#r-fn.capture.cell)), and the closure may read it later. A closure escapes unless it is written for a parameter that [`ref.generic.outlives.argument`](#r-ref.generic.outlives.argument) names. Such a closure escapes when a value holding it is stored behind a reference or in a top-level binding. It escapes too when that value goes to a call beside a `&mut` to no binding of the scope. Error: `move-out-of-place`.
9. r[ref.move.capture.live] Otherwise the closure captures the binding until the last use of a value that holds the closure. Such a value is the closure, a binding or part that holds it, or a call result that may hold it. A closure that captures one of these holds it too. The binding may move in its own scope, as a Rust closure's borrow ends at its last use. A use of such a value after the move is a use of the binding. Error: `use-of-moved-value`.
10. r[ref.move.out-of-place.global] At each site below, reading a non-copied value from a top-level binding or its field is an error. Every function may read the binding, so no read takes its value. When the type implements [`Clone`](#clone), the diagnostic offers a fix-it that writes `.clone()` after the read. Error: `move-out-of-place`.
11. r[ref.move.reborrow] An argument whose parameter is declared `&mut T` reborrows the binding for the call and does not move it. A `&mut self` receiver is such an argument.
12. r[ref.move.reborrow.explicit] `&mut *r` reborrows `r` explicitly. It makes a new `&mut` to the place `r` refers to, and `r` stays usable.
13. r[ref.move.reborrow.typed] A site that expects a written `&mut T` type reborrows the value instead of moving it. These sites include a `let` that writes the type and an assignment to a place of a `&mut` type. They also include a struct field or variant payload declared `&mut`. Only a `&mut` value reborrows. A value of another type that is not copied moves at a `let` that writes its type, at an assignment, and into a field.
14. r[ref.move.reborrow.shared] Converting a `&mut T` value to `&T`, as in `let t: &T = r`, reborrows it as a shared reference and does not move it.
15. r[ref.move.reborrow.excl] A reborrow that a `let`, an assignment, a field or a payload keeps is a reference to the place `r` refers to. It behaves like `&mut *r` or `&*r`. [`ref.excl.mut`](#r-ref.excl.mut) and [`ref.excl.shared`](#r-ref.excl.shared) govern the live reborrow. An argument's reborrow lasts as [`ref.excl.call`](#r-ref.excl.call) states, so `bump(c); bump(c)` is valid. Error: `conflicting-access`.
16. r[ref.move.use] A use of a binding whose value moved on some path to the use is an error. The path may run through an earlier iteration of a loop. Error: `use-of-moved-value`.
17. r[ref.move.use.partial] A use of a partly moved binding is an error when it reaches a moved field. This includes a use of the whole binding, of the moved field, or of a place inside that field. Its other fields stay usable. A moved payload counts as a moved field, so matching the binding again is such a use. Error: `use-of-moved-value`.
18. r[ref.move.use.forms] A use is reading the binding or a place through it, writing through it, referencing it or capturing it in a closure. A closure captures the whole binding.
19. r[ref.move.reassign] Assigning the binding a new value makes it usable again. Assigning a moved field a new value makes that field usable again, and the binding whole when no other field is moved.
20. r[ref.move.use.clone-fix] When the whole binding's type implements [`Clone`](#clone), and one site other than the use moves it, the diagnostic offers a fix-it. It writes `.clone()` after that site, so the binding is not moved. A loop's move that reaches its own next iteration is that site. A field shorthand takes no fix-it.

| Site | Example |
| --- | --- |
| A `:=` binding, or a `let` without a written type | `d := c`, `let d = c` |
| An argument for a parameter not declared `&mut`, such as a `T` without a `Copy` bound | `keep(c)` |
| A tuple element, a list element, or an optional's payload | `(c, 1)`, `.Some(c)` |
| A struct field or variant payload whose declared type is a type parameter | `Wrap { value: c }` |
| A returned value, or the value of a `break` | `return c` |

```text mixed lang/references/moves/mut-reference-use-after-let.hd|lang/references/moves/mut-reference-use-after-generic-argument.hd|lang/references/moves/mut-reference-use-after-move-in-branch.hd|lang/references/moves/mut-reference-use-after-move-in-loop.hd|lang/references/moves/mut-reference-typed-let-reborrow-conflict.hd
struct Counter:
    count: i32

fn bump(c: &mut Counter) -> void:
    c.count += 1

fn keep[T](x: T) -> void: pass

fn after_let(c: &mut Counter) -> void:
    d := c
    bump(c)  # error: use-of-moved-value

fn after_generic(c: &mut Counter) -> void:
    keep(c)
    c.count = 1  # error: use-of-moved-value

fn after_branch(c: &mut Counter, early: bool) -> void:
    if early:
        keep(c)
    bump(c)  # error: use-of-moved-value

fn in_loop(c: &mut Counter) -> void:
    for i in 0..3:
        keep(c)  # error: use-of-moved-value

fn after_typed_let(c: &mut Counter) -> void:
    let d: &mut Counter = c
    c.count = 1  # error: conflicting-access
    d.count += 1
```

```text mixed lang/references/moves/mut-holder-use-after-field-move.hd|lang/references/moves/mut-holder-field-moves-out.hd
struct Holder['a]:
    target: &'a mut i32
    count: i32

fn take(h: Holder) -> void:
    pass

fn moved(x: &mut i32) -> void:
    h := Holder { target: x, count: 1 }
    t := h.target  # moves the field out
    n := h.count   # another field stays usable
    take(h)        # error: use-of-moved-value

fn demo(x: &mut i32, y: &mut i32) -> void:
    let mut h = Holder { target: x, count: 1 }
    t := h.target
    h.target = y   # h is whole again
    take(h)
```

```text mixed lang/references/moves/mut-holder-match-moves-payload.hd|lang/references/moves/mut-holder-match-moves-nothing.hd
struct Holder['a]:
    target: &'a mut i32

fn take(h: Holder) -> void:
    pass

fn twice(x: &mut i32) -> void:
    let o: Holder? = .Some(Holder { target: x })
    match o:
        .Some(h) => take(h)  # moves the payload out of o
        .None => pass
    match o:  # error: use-of-moved-value
        .Some(h) => take(h)
        .None => pass

fn refill(x: &mut i32, y: &mut i32) -> void:
    let o: Holder? = .Some(Holder { target: x })
    match o:
        .Some(_) => pass  # `_` moves nothing
        .None => pass
    let .Some(h) = o else: return
    take(h)
    o = .Some(Holder { target: y })  # o is whole again
    match o:
        .Some(g) => take(g)
        .None => pass
```

```text mixed lang/references/moves/move-out-of-shared-reference.hd|lang/references/moves/move-out-of-mut-reference-argument.hd|lang/references/moves/move-field-out-of-mut-reference.hd|lang/references/moves/deref-borrow-passed-on.hd
struct Holder['a]:
    target: &'a mut i32
    count: i32

fn peek(h: &Holder) -> i32:
    h.count

fn keep[T](x: T) -> void: pass

fn twice['a, 'b](r: &'b Holder['a]) -> (Holder['a], Holder['a]):
    (*r, *r)  # error: move-out-of-place

fn whole(r: &mut Holder) -> i32:
    n := (*r).count   # an i32 is copied
    keep(*r)          # error: move-out-of-place
    peek(&*r) + peek(r)

fn field(r: &mut Holder) -> void:
    t := r.target     # error: move-out-of-place
    let u: &mut i32 = r.target  # a reborrow
```

```text mixed lang/references/moves/move-field-out-of-counted-reference.hd|lang/references/moves/move-field-out-of-counted-mut-reference.hd|lang/references/moves/a-counted-reference-field-is-copied-or-borrowed-not-moved.hd
struct Photo:
    width: u32

impl !Copy for Photo

struct Pair:
    a: Photo

fn shared(r: *Pair) -> Photo:
    r.a  # error: move-out-of-place

fn mutable(r: *mut Pair) -> Photo:
    r.a  # error: move-out-of-place

fn copied(r: *Pair) -> Photo:
    Photo { width: r.a.width }  # a new value from copied fields
```

> **Why.** A reference lends a place but does not own the value there.
> Moving a value that holds a `&mut` out of it would leave two values
> that write one place. Rust reports the same read as "cannot move out of
> `*r`" (E0507). Borrow the place with `&*r` or `&mut *r`, or pass `r` on.
> A counted reference shares its object, so the other references to it
> still read the field. Rust's `Rc` refuses the same move (E0507).

> **Why.** This is Rust's rule (E0382) for `&mut`. Two copies of one
> `&mut` would both write the same place, which the exclusivity rules
> forbid. The implicit reborrow keeps the common case, `bump(c); bump(c)`,
> valid.

A value that holds a `&mut` moves the same way. Its `&mut self` methods
borrow it for the call, as with any `let mut` binding:

```text mixed lang/references/moves/span-mut-use-after-move.hd|lang/references/moves/mut-holder-moves-once.hd
use std.collections.SpanMut

fn spans(items: &mut List[i32]) -> void:
    let mut span = items.span_mut()
    span.swap(0, 1)      # a `&mut self` receiver: span stays usable
    let mut part = span  # span moves into part
    part.fill(0)
    span.fill(1)         # error: use-of-moved-value
```

> **Why.** Rust's rule: a type is `Copy` only when all its
> fields are, and `&mut T` is not. Copying a span would give two views
> that write one list.

See also: [Writes While Borrowed](#writes-while-borrowed).

### Copy

`Copy` is the prelude's marker for a type whose values are copied. Every
type is `Copy` unless it holds a `&mut`, is declared `impl !Copy`, or is a
type parameter without a `Copy` bound. A value of any other type moves.

```hd complete
struct Photo:
    width: u32
    pixels: List[u8]

impl !Copy for Photo

fn keep[T < Copy](x: T) -> void: pass

fn hold[T](x: T) -> T: x

fn export(photo: Photo) -> Photo:
    keep(photo.width)  # a `u32` is copied
    hold(photo)        # photo moves
```

1. r[ref.copy.marker] `Copy` is a sealed marker trait that [`std.core`](10-modules.md#core-layer) declares and `std.ops` re-exports, in the prelude. It has no members, and the compiler supplies its implementations.
2. r[ref.copy.structure] A type is `Copy` unless it is `&mut T`, a type declared `impl !Copy` or a type parameter that is not `Copy`. The exception extends to any type holding one in a field, payload, member, or newtype base ([`ref.move.holds`](#r-ref.move.holds)).
3. r[ref.copy.moves] A value whose type is not `Copy` is moved, not copied, at each site of [`ref.move.sites`](#r-ref.move.sites).
4. r[ref.copy.opt-out] `impl !Copy for T` declares that the struct, enum, or newtype `T` is not `Copy`. It has no body and belongs in the module that declares `T`. A type with a `Drop` implementation must not be `Copy` in any instance ([`module.rt.drop.not-copy`](10-modules.md#r-module.rt.drop.not-copy)).
5. r[ref.negative.invalid] Negative implementations are errors for traits other than `Copy` or `Clone` and targets other than structs, enums or newtypes. Giving one a body or declaring it outside the target's module is also an error. Error: `invalid-negative-impl`.
6. r[ref.copy.no-impl] `impl Copy for T` is an error, as for every sealed trait. Error: `sealed-trait-implementation`.
7. r[ref.copy.generic.explicit] A type parameter is `Copy` only when a bound says so: `T < Copy`, or a bound on a trait that implies `Copy` ([`ref.copy.trait.explicit`](#r-ref.copy.trait.explicit)). This holds for every type parameter. That includes a function's, a method's, a struct's, an enum's, an alias's, an implementation's, a trait's, and the one an `impl Trait` parameter type declares. A body moves a value of any other type parameter.
8. r[ref.copy.generic.argument] A type argument for a `Copy` parameter must be `Copy`. This holds for the inferred arguments of a call, a struct literal, and a variant construction. Error: `unsatisfied-trait-bound`.
9. r[ref.copy.generic.fix] For values of type parameters, `use-of-moved-value` and `move-out-of-place` offer an exact fix adding `Copy` to the parameter's bounds. The exception is when the error offers the `.clone()` of [`ref.move.use.clone-fix`](#r-ref.move.use.clone-fix). For a trait's `Self`, the fix adds `Copy` to the trait's supertraits.
10. r[ref.copy.trait.explicit] A trait's `Self` is `Copy` only when the trait names `Copy` among its supertraits, directly or through another supertrait. A bound on such a trait implies `Copy`, and an implementation of it for a type that is not `Copy` is an error. Error: `missing-supertrait-implementation`.
11. r[ref.copy.trait.reference] A `&mut dyn` value meets no bound on a trait that implies `Copy`. Error: `unsatisfied-trait-bound`.
12. r[ref.copy.list-map] [`std.core`](10-modules.md#core-layer) declares `impl !Copy` for `List[T]` and `Map[K, V]`, so a list, a map, and every type that holds one are not `Copy` ([`types.coll.move`](04-type-system.md#r-types.coll.move)). `Set`, `Deque`, and `Heap` hold one, so they are not `Copy` either.
13. r[ref.keys.owned-insert-borrowed-query] `Map[K, V]` and `Set[T]` accept every key or item type implementing `Eq` and `Hash`, without `Copy`. Insertion moves an owned key; lookups borrow a key. Borrowed iteration lends keys and values, and owned iteration moves them. A list, deque, heap or map value may contain non-copyable elements.
14. r[ref.keys.index-set-moves] A store `m[k] = v` moves the key and value into `Map` through `IndexSet[K, V]`. Neither needs `Copy`.
15. r[ref.copy.opaque] An [opaque result type](04-type-system.md#opaque-result-types) is `Copy` only when its trait implies `Copy` ([`ref.copy.trait.explicit`](#r-ref.copy.trait.explicit)). Its hidden type's `Copy` does not leak ([`types.opaque.no-leakage`](04-type-system.md#r-types.opaque.no-leakage)), so a result of `impl Iterator[T]` moves.

```text mixed lang/references/moves/copy-negative-impl-other-trait.hd|lang/references/moves/copy-opt-out-trait-with-copy-supertrait.hd|lang/references/moves/copy-generic-parameter-used-twice-moves.hd|lang/references/moves/copy-generic-argument-holds-mut.hd|lang/references/moves/copy-list-literal-of-mut-holder.hd|lang/references/moves/copy-opt-out-struct-reuse.hd|lang/references/moves/a-newtype-over-a-not-copy-type-moves.hd
struct Photo:
    width: u32

struct Writer['a]:
    target: &'a mut List[i32]

struct Holder['a]:
    target: &'a mut i32

impl !Copy for Photo

impl !Eq for Photo  # error: invalid-negative-impl

trait Sized2D < Copy:
    fn area(&self) -> u32

impl Sized2D for Photo:  # error: missing-supertrait-implementation
    fn area(&self) -> u32: self.width

fn keep[T](photo: T) -> void:
    pass

fn twice[T](x: T) -> (T, T):
    (x, x)  # error: use-of-moved-value

fn dup[T < Copy](x: T) -> (T, T): (x, x)

fn demo(items: &mut List[i32], x: &mut i32) -> void:
    writer := Writer { target: items }
    pair := dup(writer)  # error: unsatisfied-trait-bound
    held := dup(Holder { target: x })  # error: unsatisfied-trait-bound
    photo := Photo { width: 2 }
    keep(photo)
    w := photo.width  # error: use-of-moved-value

type Album(Photo)

fn shelve(album: Album) -> (Album, Album):
    (album, album)  # error: use-of-moved-value
```

```text complete lang/references/moves/copy-plain-trait-implemented-by-opt-out.hd
struct Photo:
    width: u32
    pixels: List[u8]

impl !Copy for Photo

trait Stored:
    fn size(&self) -> u32

impl Stored for Photo:
    fn size(&self) -> u32: self.width

fn handed[T < Stored](item: T) -> (T, u32):
    size := item.size()
    (item, size)
```

> **Why.** A type parameter is `Copy` only when its bounds say so, as in
> Rust. A generic body that copies a value then states it in its
> signature. A caller sees from the signature alone whether it may pass
> a value that moves. A type that is not `Copy` meets every bound that
> does not name `Copy`.

See also: [Sealed Traits](09-traits.md#sealed-traits),
[Generic Bounds And Static Dispatch](09-traits.md#generic-bounds-and-static-dispatch).

### Clone

`Clone` duplicates a value on request. A `Copy` value copies on every
use; a value that moves copies only through an explicit `clone()`.

```hd complete
struct Draft:
    title: string
    parts: Parts

struct Parts:
    count: i32

impl !Copy for Parts

impl Clone for Parts:
    fn clone(&self) -> Parts:
        Parts { count: self.count }

fn branch(draft: &Draft) -> (Draft, usize):
    copy := draft.clone()
    n := 3.clone()
    (copy, n)
```

1. r[ref.clone.trait] `Clone` is a trait that [`std.core`](10-modules.md#core-layer) declares and `std.ops` re-exports, in the prelude. Its `Self` need not be `Copy`, and its one method is `fn clone(&self) -> Self`.
2. r[ref.clone.copy] A `Copy` type that no implementation of `Clone` names implements `Clone`. Its `clone` returns a copy of the value.
3. r[ref.clone.copy.parameter] So a type parameter that is `Copy` meets a `Clone` bound.
4. r[ref.clone.written] A type may implement `Clone` itself, whether or not it is `Copy`. A `Copy` type with its own implementation clones through that implementation.
5. r[ref.clone.copy.std] The standard library may duplicate a value of a `Copy` type by copying it wherever it would call `clone`. A written implementation of `Clone` on a `Copy` type need not run there. Such an implementation should return a copy of the value, as Rust's `Clone` contract asks.
6. r[ref.clone.auto] A struct, enum, or newtype automatically implements `Clone` when all its member types implement `Clone`, subject to the exceptions below. When checking a member repeats the same `Clone` requirement through an automatic implementation, that requirement holds for the recursive step. Every other member must still satisfy `Clone`.
7. r[ref.clone.auto.members] For a type that moves, the automatic implementation clones the active variant's members, the struct's fields, or the newtype's base in declaration order.
8. r[ref.clone.auto.copy] For a `Copy` type, the automatic implementation copies the whole value without calling its members' `clone` methods.
9. r[ref.clone.auto.written] A written implementation of `Clone` replaces the automatic implementation.
10. r[ref.clone.auto.drop] A type that implements `Drop` has no automatic implementation of `Clone`.
11. r[ref.clone.opt-out] `impl !Clone for T` excludes the struct, enum, or newtype `T` from automatic cloning.
12. r[ref.clone.opt-out.conflict] A negative implementation of `Clone` for a type with any `Copy` instance or a written implementation of `Clone` is an error. Error: `invalid-negative-impl`.
13. r[ref.clone.deprecated] Naming `Clone` in a derive list has no effect and produces a warning . The fix removes the entry or the whole decorator if it is the only entry. Warning: `deprecated-derive-clone`.
14. r[ref.clone.tuple] Every tuple type whose element types implement `Clone` implements it, cloning each element in order. A rest element clones as its list.
15. r[ref.clone.union] Every anonymous union whose member types implement `Clone` implements it, cloning the active member.
16. r[ref.clone.std] `T?` implements `Clone` when `T` does, and `Result[T, E]` when `T` and `E` do. Each clones its payload.
17. r[ref.clone.mut-reference] A `&mut T` is not `Copy` and does not implement `Clone`. Error: `unsatisfied-trait-bound`.

```text mixed lang/references/clone/an-opted-out-member-prevents-clone.hd|lang/references/clone/an-unbounded-parameter-has-no-clone.hd|lang/references/clone/a-mut-reference-is-not-clone.hd
struct Parts:
    count: i32

impl !Copy for Parts
impl !Clone for Parts

struct Draft:
    parts: Parts

fn duplicate[T](value: &T) -> T:
    value.clone()  # error: unknown-method

fn keep[T < Clone](value: &T) -> T:
    value.clone()

fn save(draft: &Draft) -> Draft:
    keep(draft)  # error: unsatisfied-trait-bound

fn edit(target: &mut i32) -> void:
    other := keep(&target)  # error: unsatisfied-trait-bound
```

> **Why.** A field-wise clone can duplicate a resource handle without
> acquiring another resource. A type that owns such a handle can opt out
> or implement the operation itself. Every `Copy` value must still satisfy
> a generic `Clone` requirement.

See also: [Copy](#copy), [Typed Derivation](14-annotations.md#typed-derivation).

## Not Yet Checked

2. r[ref.check.formatter] `hd fmt` formats a file that writes references. It keeps each reference token as written, `&mut` and `*mut` included, and a second run changes nothing.

```text mixed lang/expressions/postfix-expressions/indexing/reference-slice-not-checked.hd
fn slice(items: List[i32]) -> void:
    part := &items[0..1]  # error: type-mismatch
```
