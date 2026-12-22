# Module `std.ops`

Operators, indexing, ranges, defaults and cleanup guards: the traits behind
the language's syntax.

Each operator is a trait: `a + b` calls `std.ops.Add`, `-a` calls `std.ops.Neg`, `r[k]`
calls `std.ops.Index`, `v()` calls `std.ops.Apply`. Implement the trait for your type to
give it the operator. Numbers already have theirs, and cannot be replaced.
`std.ops.Range` is what `a..b` and `a..=b` build, and `for` loops and slicing use
it. `std.ops.Default` gives a type a default value, which `@derive(Default)` writes
for most structs. `std.ops.defer` runs an action when the scope exits, and
`std.ops.Disposable` is what `using` calls at the end of a binding.

Most programs use ranges and `defer`, and implement `Add`, `Index` or
`Default` for their own types.

## Examples

```hd
use std.ops.{Add, Neg}

struct V2:
    x: i32
    y: i32

impl Add for V2:
    type Out = V2
    fn add(self, rhs: V2) -> V2:
        V2 { x: self.x + rhs.x, y: self.y + rhs.y }

impl Neg for V2:
    type Out = V2
    fn neg(self) -> V2:
        V2 { x: -self.x, y: -self.y }

sum := V2 { x: 1, y: 2 } + V2 { x: 3, y: 4 }
assert_equal(sum.x, 4)
assert_equal((-sum).y, -6)
```

## `NumSuffix`

```hd
pub struct NumSuffix[F]
```

The marker of a suffix function, written `@num_suffix`: with it, the
literal `12px` is the call `px(12)`.

A suffix lets a number carry its unit, so `12px` is a `Pixels` and
`250ms` a `Duration`, with no new syntax. `std.time`'s `ms`, `s`,
`minutes` and `h` are suffix functions.

### The suffix function

- It takes one number and may return any type.
- It never suspends, because a literal has no place for a `!`.
- It may need a requirement row. Each of its literals then needs that
  row where it is written.

### The literal

- A literal is exactly the call, checked and evaluated where it is
  written. It infers type arguments and reports argument errors as any
  call does.
- A `use` of the suffix function alone makes its literals valid.
  Neither the marker nor this type needs an import.
- A minus sign is not part of the literal: `-5px` is `-(5px)`, which
  needs `Neg` on the result.

### Examples

```hd
use std.ops.{num_suffix}

struct Pixels:
    count: i32

@num_suffix
fn px(count: i32) -> Pixels:
    Pixels { count: count }

width := 12px
assert_equal(width.count, 12)
```

**Fact type.**

```hd
@annotate::[F](.Fn)
```

A value of this type is a fact: it annotates functions, written as a decorator on the target. `F` is inferred as the target's type.

- `impl Debug for NumSuffix[F]` (derived)

## `StrPrefix`

```hd
pub struct StrPrefix[F]
```

The marker of a prefix function, written `@str_prefix`: with it, the
string `sql"... $id"` is the call `sql(t)`, where `t` is a `std.ops.Template`
of its text and values.

The prefix function receives the literal's text pieces and its
interpolated values apart, and nothing joins them first. So it decides
what each value becomes: a query parameter, an escaped shell word, a
markup-safe string. `std.text`'s `r` is the standard prefix for raw
text.

### The literal

- The pieces are the text as written, with every backslash kept.
- The values are evaluated from left to right before the call.

### The prefix function

As with `std.ops.NumSuffix`, it:

- never suspends;
- may need a requirement row;
- is enough to `use` alone.

### Examples

```hd
use std.ops.{Template, str_prefix}

struct Query:
    text: List[string]
    params: List[i64]

@str_prefix
fn sql(t: Template[i64]) -> Query:
    Query { text: t.raw_parts, params: t.values }

let id: i64 = 7
query := sql"select * from users where id = $id"
assert_equal(query.text, ["select * from users where id = ", ""])
assert_equal(query.params, [7])
```

A prefix that transforms each value as it joins the pieces:

```hd
use std.ops.{Template, str_prefix}

@str_prefix
fn shout(t: Template[string]) -> string:
    let mut out = t.raw_parts[0]
    for i in 0..t.values.len():
        out = out + t.values[i].upper() + t.raw_parts[i + 1]
    out

name := "ada"
assert_equal(shout"hi $name!", "hi ADA!")
```

**Fact type.**

```hd
@annotate::[F](.Fn)
```

A value of this type is a fact: it annotates functions, written as a decorator on the target. `F` is inferred as the target's type.

- `impl Debug for StrPrefix[F]` (derived)

## `Template`

```hd
pub struct Template[T]:
    pub raw_parts: List[string]
    pub values: List[T]
```

The argument of a prefix function: a prefixed string's text pieces and
the values interpolated between them.

`raw_parts` always has one more piece than `values`. The first piece is
the text before the first value and the last the text after the last
value; a piece is `""` where two values touch or where one starts or
ends the string. So `x"a $b c"` passes the pieces `["a ", " c"]` and the
values `[b]`, and `x"text"` passes `["text"]` and no values. See
`std.ops.StrPrefix` for how to write a prefix function.

### `Template.raw_parts`

```hd
pub raw_parts: List[string]
```

The literal's raw text pieces, in order.

### `Template.values`

```hd
pub values: List[T]
```

The interpolated values between the raw parts, in order.

- `impl Debug for Template[T]` (derived)

## `DeferGuard`

```hd
pub struct DeferGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

The guard `std.ops.defer` returns; its action runs when the calling scope exits.


- `impl Disposable[$ R] for DeferGuard[F, $ R]`
- `impl AutoClosing for DeferGuard[F, $ R]`

## `ScopeGuard`

```hd
pub struct ScopeGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

A guard that runs its action when a `using` binding of it ends.


- `impl Disposable[$ R] for ScopeGuard[F, $ R]`

## `Range`

```hd
pub struct Range[T]:
    pub start: T
    pub end: T
    pub inclusive: bool
```

The range `a..b` or `a..=b`: a start and an end.

It is a value with `start`, `end` and `inclusive`. For integers it is
iterable, and it slices lists and strings. `step_by` and `RangeIter.rev` work on
integer ranges. Iterating a range costs no allocation.

### Examples

```hd
r := 2..5
assert_equal(r.start, 2)
assert_equal(r.end, 5)
assert_equal((0..10).step_by(3).collect::[List[i32]](), [0, 3, 6, 9])
assert_equal((1..=3).into_iter().sum::[i32](), 6)
```

### `Range.start`

```hd
pub start: T
```

The range's lower bound.

### `Range.end`

```hd
pub end: T
```

The range's upper bound.

### `Range.inclusive`

```hd
pub inclusive: bool
```

True for the `..=` form, false for the `..` form.

`impl[T < Integer] Range[T]`

### `Range.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeStepBy[T]
```

Yields the start, then every `step`th integer up to the end.

#### Panics

Panics when `step` is zero.


- `impl Iterable[T] for Range[T]`
- `impl Debug for Range[T]` (derived)
- `impl Eq for Range[T]` (derived)

## `RangeFrom`

```hd
pub struct RangeFrom[T]:
    pub start: T
```

The range `a..`: a start and no end.

### Panics

Iterating it counts up until you stop, and panics on overflow past the
type's largest value.

### Examples

```hd
first := (5..).into_iter().take(3).collect::[List[i32]]()
assert_equal(first, [5, 6, 7])
```

### `RangeFrom.start`

```hd
pub start: T
```

The range's lower bound.

`impl[T < Integer] RangeFrom[T]`

### `RangeFrom.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeFromStepBy[T]
```

Yields the start, then every `step`th integer; zero panics.

- `impl Iterable[T] for RangeFrom[T]`
- `impl Debug for RangeFrom[T]` (derived)
- `impl Eq for RangeFrom[T]` (derived)

## `RangeTo`

```hd
pub struct RangeTo[T]:
    pub end: T
    pub inclusive: bool
```

The range `..b` or `..=b`: an end and no start; it slices from the beginning.


### `RangeTo.end`

```hd
pub end: T
```

The range's upper bound.

### `RangeTo.inclusive`

```hd
pub inclusive: bool
```

True for the `..=` form, false for the `..` form.

- `impl Debug for RangeTo[T]` (derived)
- `impl Eq for RangeTo[T]` (derived)

## `RangeFull`

```hd
pub struct RangeFull
```

The range `..`: the whole extent, as in `list[..]`.


- `impl Debug for RangeFull` (derived)
- `impl Eq for RangeFull` (derived)

## `RangeIter`

```hd
pub struct RangeIter[T]:
    # private fields omitted
```

The cursor of a range's `into_iter`: the integers from its start up to its end.

`impl[T < Integer] RangeIter[T]`

### `RangeIter.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeStepBy[T]
```

Yields the start, then every `step`th integer up to the end.

#### Panics

Panics when `step` is zero.


- `impl Iterator[T] for RangeIter[T]`
- `impl DoubleEndedIterator[T] for RangeIter[T]`
- `impl ExactSizeIterator[i8] for RangeIter[i8]`
- `impl ExactSizeIterator[u8] for RangeIter[u8]`
- `impl ExactSizeIterator[i16] for RangeIter[i16]`
- `impl ExactSizeIterator[u16] for RangeIter[u16]`

## `RangeFromIter`

```hd
pub struct RangeFromIter[T]:
    # private fields omitted
```

The cursor of an `a..` range's `into_iter`: the integers from its start on, with no end.

`impl[T < Integer] RangeFromIter[T]`

### `RangeFromIter.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeFromStepBy[T]
```

Steps through the remaining unbounded integers in constant work per item.

- `impl Iterator[T] for RangeFromIter[T]`

## `RangeStepBy`

```hd
pub struct RangeStepBy[T]:
    # private fields omitted
```

The lazy cursor of `std.ops.Range.step_by`: one value every `step` integers.

- `impl Iterator[T] for RangeStepBy[T]`

## `RangeFromStepBy`

```hd
pub struct RangeFromStepBy[T]:
    # private fields omitted
```

The lazy cursor of `std.ops.RangeFrom.step_by`, retaining unbounded overflow rules.

- `impl Iterator[T] for RangeFromStepBy[T]`

## `DefaultVariant`

```hd
pub struct DefaultVariant
```

The `@default` variant marker's fact type: `@default` on a variant attaches `default()`.

**Fact type.**

```hd
@annotate(.Variant)
```

A value of this type is a fact: it annotates variants, written as a decorator on the target. Its values are not checked against the target's type.

- `impl Debug for DefaultVariant` (derived)

## `Add`

```hd
pub trait Add[Rhs = Self]:
    type Out
    fn add(self, rhs: Rhs) -> Self::Out
```

The `+` operator: `a + b` calls `Add::add(a, b)`.

Implement it to add values of your type. `Out` is the result type, and `Rhs`
the right operand's type, the same as `Self` by default. `std.ops.Sub`, `std.ops.Mul`, `std.ops.Div`
and `std.ops.Rem` work the same way for `-`, `*`, `/` and `%`. An operator on
built-in numbers never goes through the trait.

### Examples

```hd
use std.ops.{Add, Neg}

struct V2:
    x: i32
    y: i32

impl Add for V2:
    type Out = V2
    fn add(self, rhs: V2) -> V2:
        V2 { x: self.x + rhs.x, y: self.y + rhs.y }

impl Neg for V2:
    type Out = V2
    fn neg(self) -> V2:
        V2 { x: -self.x, y: -self.y }

total := V2 { x: 1, y: 1 } + V2 { x: 2, y: 3 }
assert_equal(total.y, 4)
```

## `Sub`

```hd
pub trait Sub[Rhs = Self]:
    type Out
    fn sub(self, rhs: Rhs) -> Self::Out
```

The trait of the binary `-` operator: `a - b` is the call `Sub::sub(a, b)`.

## `Mul`

```hd
pub trait Mul[Rhs = Self]:
    type Out
    fn mul(self, rhs: Rhs) -> Self::Out
```

The trait of the `*` operator: `a * b` is the call `Mul::mul(a, b)`.

## `Div`

```hd
pub trait Div[Rhs = Self]:
    type Out
    fn div(self, rhs: Rhs) -> Self::Out
```

The trait of the `/` operator: `a / b` is the call `Div::div(a, b)`.

## `Rem`

```hd
pub trait Rem[Rhs = Self]:
    type Out
    fn rem(self, rhs: Rhs) -> Self::Out
```

The trait of the `%` operator: `a % b` is the call `Rem::rem(a, b)`.

## `Neg`

```hd
pub trait Neg:
    type Out
    fn neg(self) -> Self::Out
```

The unary `-` operator: `-a` calls `Neg::neg(a)`.

### Examples

```hd
use std.ops.{Add, Neg}

struct V2:
    x: i32
    y: i32

impl Add for V2:
    type Out = V2
    fn add(self, rhs: V2) -> V2:
        V2 { x: self.x + rhs.x, y: self.y + rhs.y }

impl Neg for V2:
    type Out = V2
    fn neg(self) -> V2:
        V2 { x: -self.x, y: -self.y }

assert_equal((-V2 { x: 2, y: -3 }).y, 3)
```

## `BitAnd`

```hd
pub trait BitAnd[Rhs = Self]:
    type Out
    fn bit_and(self, rhs: Rhs) -> Self::Out
```

The trait of the `&` operator: `a & b` is the call `BitAnd::bitand(a, b)`.

## `BitOr`

```hd
pub trait BitOr[Rhs = Self]:
    type Out
    fn bit_or(self, rhs: Rhs) -> Self::Out
```

The trait of the `|` operator: `a | b` is the call `BitOr::bitor(a, b)`.

## `BitXor`

```hd
pub trait BitXor[Rhs = Self]:
    type Out
    fn bit_xor(self, rhs: Rhs) -> Self::Out
```

The trait of the `^` operator: `a ^ b` is the call `BitXor::bitxor(a, b)`.

## `Not`

```hd
pub trait Not:
    type Out
    fn not(self) -> Self::Out
```

The trait of the `!` operator: `!a` is the call `Not::not(a)`.

## `Shl`

```hd
pub trait Shl[Rhs = Self]:
    type Out
    fn shl(self, rhs: Rhs) -> Self::Out
```

The trait of the `<<` operator: `a << b` is the call `Shl::shl(a, b)`.

## `Shr`

```hd
pub trait Shr[Rhs = Self]:
    type Out
    fn shr(self, rhs: Rhs) -> Self::Out
```

The trait of the `>>` operator: `a >> b` is the call `Shr::shr(a, b)`.

## `Index`

```hd
pub trait Index[K]:
    type Out
    fn index(&self, key: K) -> &Self::Out
```

The `r[k]` read: it lends the element at key `k`.

Reading copies the element, and `&r[k]` borrows it. `Out` is the element
type. Panic on a bad key, as lists do for an index out of bounds. Add
`std.ops.IndexMut` so `&mut r[k]`, field writes and compound assignment work.

### Examples

```hd
use std.ops.Index

struct Grid:
    cells: List[i32]
    width: usize

impl Index[(usize, usize)] for Grid:
    type Out = i32
    fn index(&self, key: (usize, usize)) -> &i32:
        &self.cells[key._1 * self.width + key._0]

grid := Grid { cells: [1, 2, 3, 4], width: 2 }
assert_equal(grid[(1, 1)], 4)
assert_equal(grid[(0, 1)], 3)
```

## `IndexMut`

```hd
pub trait IndexMut[K] < Index[K]:
    fn index_mut(&mut self, key: K) -> &mut Self::Out
```

Mutable access for `r[k]`: it lends a place that `&mut r[k]` and compound
assignment write.

### Examples

```hd
use std.ops.{Index, IndexMut}

struct Row:
    cells: List[i32]

impl Index[usize] for Row:
    type Out = i32
    fn index(&self, key: usize) -> &i32:
        &self.cells[key]

impl IndexMut[usize] for Row:
    fn index_mut(&mut self, key: usize) -> &mut i32:
        &mut self.cells[key]

let mut row = Row { cells: [1, 2] }
row[1] += 10
assert_equal(row[1], 12)
```

## `IndexSet`

```hd
pub trait IndexSet[K, V]:
    fn index_set(&mut self, key: K, value: V) -> void
```

The `r[k] = v` assignment, for a container that stores a value under a key.

It is how `Map` supports `m[key] = value`, where the key may be new.


## `Apply`

```hd
pub trait Apply:
    type Out
    fn apply(self) -> Self::Out
```

Calling a value: `v()` calls `Apply::apply(v)`.

Implement it to make a value usable like a function.


## `Update`

```hd
pub trait Update[V]:
    fn update(&mut self, value: V) -> void
```

Assigning to a call: `v() = x` calls `Update::update(v, x)`.


## `Disposable`

```hd
pub trait Disposable[$ R = $()]:
    fn dispose(&mut self) -> void $ R
```

A value that releases what it holds when a `using` binding of it ends.

`dispose` runs at the end of the scope, once, and reports nothing, so it is
best effort. Use it for files, locks and other handles. Its cleanup may need
a capability, named by the `$ R` row.

### Examples

```hd
use std.ops.Disposable

struct Handle:
    log: *mut List[string]

impl Disposable for Handle:
    fn dispose(&mut self) -> void:
        self.log.push("released")

log := box(List::[string]::new())
fn work(log: *mut List[string]) -> void:
    using handle = Handle { log: log }
    log.push("using")

work(log)
assert_equal(&*log, &["using", "released"])
```

## `AsyncDisposable`

```hd
pub trait AsyncDisposable[$ R = $()]:
    fn dispose!(&mut self) -> void $ R
```

Like `std.ops.Disposable`, for cleanup that may suspend; `using!` calls `std.ops.AsyncDisposable.dispose`.


## `AutoClosing`

```hd
pub trait AutoClosing
```

Marks a guard that an `@auto_closing` function, such as `std.ops.defer`, registers at once.

Library code uses it; programs call `defer` or `ensure`.


## `Default`

```hd
pub trait Default:
    fn default() -> Self
```

A type's default value, which `T::default()` returns.

Numbers are zero, `bool` is false, strings, lists and maps are empty, and an
option is `.None`. Derive it with `@derive(Default)` for a struct whose
fields all have one, and mark an enum's default variant with `@default`. Use
it for configuration structs, with
`Config { port: 8080, ..Default::default() }` style construction.

### Examples

```hd
use std.ops.Default

let count: i32 = Default::default()
let name: string = Default::default()
let items: List[i32] = Default::default()
assert_equal(count, 0)
assert_equal(name, "")
assert(items.is_empty())
```

Derived, a field's default is its declared value, and an enum's is its `@default` variant:

```hd
use std.ops.{Default, default}

@derive(Default, Debug, Eq)
struct Config:
    host: string
    port: u16 = 8080
    verbose: bool

@derive(Default, Debug, Eq)
enum Level:
    Quiet
    @default
    Normal
    Loud

assert_equal(Config::default(), Config { host: "", port: 8080, verbose: false })
assert_equal(Level::default(), Level.Normal)
```

## `Tuple`

```hd
pub trait Tuple
```

The marker of every tuple type, `()` and `(A,)` included.

It is sealed; use it as a bound for code that is generic over argument lists.


## `FnMut`

```hd
pub trait FnMut[I < Tuple, O, $ R = $()]:
    fn call_mut(&mut self, args: I) -> O $ R
```

Every function value: callable, and allowed to change what it captured.

`I` is the tuple of parameter types, `O` the result, and `R` the
capabilities the body needs. Write a bound as `F < FnMut(A) -> B`.

### Examples

```hd
use std.ops.FnMut

fn apply_twice[F < FnMut(i32) -> i32](mut step: F, start: i32) -> i32:
    step(step(start))

fn double(n: i32) -> i32:
    n * 2

assert_equal(apply_twice(double, 3), 12)
```

### `FnMut.call_mut`

```hd
fn call_mut(&mut self, args: I) -> O $ R
```

Calls this function with the parameter tuple `args`; the call may change its captures.

## `Fn`

```hd
pub trait Fn[I < Tuple, O, $ R = $()] < FnMut[I, O, $ R]:
    fn call(&self, args: I) -> O $ R
```

A function value that changes none of its captures; it can be called through
a shared reference.

Write a bound as `F < Fn(A) -> B`.

### Examples

```hd
use std.ops.Fn

fn twice[F < Fn(i32) -> i32](step: F, start: i32) -> i32:
    step(step(start))

fn plus_one(n: i32) -> i32:
    n + 1

assert_equal(twice(plus_one, 5), 7)
```

### `Fn.call`

```hd
fn call(&self, args: I) -> O $ R
```

Calls this function with the parameter tuple `args`.

## `num_suffix`

```hd
pub fn num_suffix[N < Num, R, $ Q]() -> NumSuffix[fn(N) -> R $ Q]
```

Returns the `@num_suffix` marker for a suffix function of that signature.

Write it as `@num_suffix` before the function. The marker is checked
like a typed value: `@num_suffix` on `fn px(count: i32) -> Pixels`
checks like `let f: NumSuffix[fn(i32) -> Pixels] = num_suffix()`.

So a suffix function:

- has exactly one parameter, of a `std.num.Num` type;
- does not suspend;
- may give its parameter a default, which a literal never uses.

Any other shape is an error at the decorator.

## `str_prefix`

```hd
pub fn str_prefix[T, R, $ Q]() -> StrPrefix[fn(Template[T]) -> R $ Q]
```

Returns the `@str_prefix` marker for a prefix function of that signature.

Write it as `@str_prefix` before the function. The marker is checked
like a typed value: `@str_prefix` on `fn sql(t: Template[i64]) -> Query`
checks like `let f: StrPrefix[fn(Template[i64]) -> Query] = str_prefix()`.

So a prefix function:

- has exactly one parameter, a `std.ops.Template`;
- does not suspend.

Any other shape is an error at the decorator.

## `defer`

```hd
@auto_closing
pub fn defer[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> DeferGuard[F, $ R, 'a]
```

Runs `action` when the calling scope exits, however it exits.

Call it right after acquiring something, so the cleanup sits next to it.
Several defers run in reverse order.

### Examples

```hd
use std.ops.defer

fn run(log: *mut List[string]) -> void:
    defer(fn(): log.push("closed"))
    log.push("working")

log := box(List::[string]::new())
run(log)
assert_equal(&*log, &["working", "closed"])
```

## `on_exit`

```hd
pub fn on_exit[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> ScopeGuard[F, $ R, 'a]
```

Returns a guard that runs `action` when a `using` binding of it ends.

Use it when the cleanup should be a named value, rather than registered with
`std.ops.defer`.

### Examples

```hd
use std.ops.on_exit

fn run(log: *mut List[string]) -> void:
    using guard = on_exit(fn(): log.push("done"))
    log.push("working")

log := box(List::[string]::new())
run(log)
assert_equal(&*log, &["working", "done"])
```

## `default`

```hd
pub fn default() -> DefaultVariant
```

The marker function of `@default`: it attaches a `std.ops.DefaultVariant` fact to the variant.

### Examples

```hd
use std.ops.{Default, default}

@derive(Default, Debug, Eq)
enum Level:
    Quiet
    @default
    Normal
    Loud

assert_equal(Level::default(), Level.Normal)
```

## Traits

- `std.ops.Copy`: Marks a type whose values copy.
- `std.ops.Clone`: A type whose values `clone` duplicates.
