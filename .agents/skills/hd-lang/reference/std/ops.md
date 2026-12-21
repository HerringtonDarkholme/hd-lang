# Module `std.ops`

Operators, indexing, ranges, defaults and cleanup guards: the traits behind
the language's syntax.

Each operator is a trait: `a + b` calls [`Add`], `-a` calls [`Neg`], `r[k]`
calls [`Index`], `v()` calls [`Apply`]. Implement the trait for your type to
give it the operator. Numbers already have theirs, and cannot be replaced.
[`Range`] is what `a..b` and `a..=b` build, and `for` loops and slicing use
it. [`Default`] gives a type a default value, which `@derive(Default)` writes
for most structs. [`defer`] runs an action when the scope exits, and
[`Disposable`] is what `using` calls at the end of a binding.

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

<a id="NumSuffix"></a>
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

<a id="StrPrefix"></a>
## `StrPrefix`

```hd
pub struct StrPrefix[F]
```

The marker of a prefix function, written `@str_prefix`: with it, the
string `sql"... $id"` is the call `sql(t)`, where `t` is a [`Template`]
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

As with [`NumSuffix`], it:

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

<a id="Template"></a>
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
[`StrPrefix`] for how to write a prefix function.

<a id="Template.raw_parts"></a>
### `Template.raw_parts`

```hd
pub raw_parts: List[string]
```

The literal's raw text pieces, in order.

<a id="Template.values"></a>
### `Template.values`

```hd
pub values: List[T]
```

The interpolated values between the raw parts, in order.

<a id="DeferGuard"></a>
## `DeferGuard`

```hd
pub struct DeferGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

The guard [`defer`] returns; its action runs when the calling scope exits.


<a id="ScopeGuard"></a>
## `ScopeGuard`

```hd
pub struct ScopeGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

A guard that runs its action when a `using` binding of it ends.


<a id="Range"></a>
## `Range`

```hd
pub struct Range[T]:
    pub start: T
    pub end: T
    pub inclusive: bool
```

The range `a..b` or `a..=b`: a start and an end.

It is a value with `start`, `end` and `inclusive`. For integers it is
iterable, and it slices lists and strings. `step_by` and [`RangeIter.rev`] work on
integer ranges. Iterating a range costs no allocation.

### Examples

```hd
r := 2..5
assert_equal(r.start, 2)
assert_equal(r.end, 5)
assert_equal((0..10).step_by(3).collect::[List[i32]](), [0, 3, 6, 9])
assert_equal((1..=3).into_iter().sum::[i32](), 6)
```

<a id="Range.start"></a>
### `Range.start`

```hd
pub start: T
```

The range's lower bound.

<a id="Range.end"></a>
### `Range.end`

```hd
pub end: T
```

The range's upper bound.

<a id="Range.inclusive"></a>
### `Range.inclusive`

```hd
pub inclusive: bool
```

True for the `..=` form, false for the `..` form.

`impl[T < Integer] Range[T]`

<h3 id="Range.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeStepBy[T]</code></h3>

Yields the start, then every `step`th integer up to the end.

#### Panics

Panics when `step` is zero.


<a id="RangeFrom"></a>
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

<a id="RangeFrom.start"></a>
### `RangeFrom.start`

```hd
pub start: T
```

The range's lower bound.

`impl[T < Integer] RangeFrom[T]`

<h3 id="RangeFrom.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeFromStepBy[T]</code></h3>

Yields the start, then every `step`th integer; zero panics.

<a id="RangeTo"></a>
## `RangeTo`

```hd
pub struct RangeTo[T]:
    pub end: T
    pub inclusive: bool
```

The range `..b` or `..=b`: an end and no start; it slices from the beginning.


<a id="RangeTo.end"></a>
### `RangeTo.end`

```hd
pub end: T
```

The range's upper bound.

<a id="RangeTo.inclusive"></a>
### `RangeTo.inclusive`

```hd
pub inclusive: bool
```

True for the `..=` form, false for the `..` form.

<a id="RangeFull"></a>
## `RangeFull`

```hd
pub struct RangeFull
```

The range `..`: the whole extent, as in `list[..]`.


<a id="RangeIter"></a>
## `RangeIter`

```hd
pub struct RangeIter[T]:
    # private fields omitted
```

The cursor of a range's `into_iter`: the integers from its start up to its end.

`impl[T < Integer] RangeIter[T]`

<h3 id="RangeIter.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeStepBy[T]</code></h3>

Yields the start, then every `step`th integer up to the end.

#### Panics

Panics when `step` is zero.


<a id="RangeFromIter"></a>
## `RangeFromIter`

```hd
pub struct RangeFromIter[T]:
    # private fields omitted
```

The cursor of an `a..` range's `into_iter`: the integers from its start on, with no end.

`impl[T < Integer] RangeFromIter[T]`

<h3 id="RangeFromIter.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeFromStepBy[T]</code></h3>

Steps through the remaining unbounded integers in constant work per item.

<a id="RangeStepBy"></a>
## `RangeStepBy`

```hd
pub struct RangeStepBy[T]:
    # private fields omitted
```

The lazy cursor of [`Range.step_by`]: one value every `step` integers.

<a id="RangeFromStepBy"></a>
## `RangeFromStepBy`

```hd
pub struct RangeFromStepBy[T]:
    # private fields omitted
```

The lazy cursor of [`RangeFrom.step_by`], retaining unbounded overflow rules.

<a id="DefaultVariant"></a>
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

<a id="Add"></a>
## `Add`

```hd
pub trait Add[Rhs = Self]:
    type Out
    fn add(self, rhs: Rhs) -> Self::Out
```

The `+` operator: `a + b` calls `Add::add(a, b)`.

Implement it to add values of your type. `Out` is the result type, and `Rhs`
the right operand's type, the same as `Self` by default. [`Sub`], [`Mul`], [`Div`]
and [`Rem`] work the same way for `-`, `*`, `/` and `%`. An operator on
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

<h3 id="Add.Out"><code>type Out</code></h3>

<h3 id="Add.add"><code>fn add(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Sub"></a>
## `Sub`

```hd
pub trait Sub[Rhs = Self]:
    type Out
    fn sub(self, rhs: Rhs) -> Self::Out
```

The trait of the binary `-` operator: `a - b` is the call `Sub::sub(a, b)`.

<h3 id="Sub.Out"><code>type Out</code></h3>

<h3 id="Sub.sub"><code>fn sub(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Mul"></a>
## `Mul`

```hd
pub trait Mul[Rhs = Self]:
    type Out
    fn mul(self, rhs: Rhs) -> Self::Out
```

The trait of the `*` operator: `a * b` is the call `Mul::mul(a, b)`.

<h3 id="Mul.Out"><code>type Out</code></h3>

<h3 id="Mul.mul"><code>fn mul(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Div"></a>
## `Div`

```hd
pub trait Div[Rhs = Self]:
    type Out
    fn div(self, rhs: Rhs) -> Self::Out
```

The trait of the `/` operator: `a / b` is the call `Div::div(a, b)`.

<h3 id="Div.Out"><code>type Out</code></h3>

<h3 id="Div.div"><code>fn div(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Rem"></a>
## `Rem`

```hd
pub trait Rem[Rhs = Self]:
    type Out
    fn rem(self, rhs: Rhs) -> Self::Out
```

The trait of the `%` operator: `a % b` is the call `Rem::rem(a, b)`.

<h3 id="Rem.Out"><code>type Out</code></h3>

<h3 id="Rem.rem"><code>fn rem(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Neg"></a>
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

<h3 id="Neg.Out"><code>type Out</code></h3>

<h3 id="Neg.neg"><code>fn neg(self) -&gt; Self::Out</code></h3>

<a id="BitAnd"></a>
## `BitAnd`

```hd
pub trait BitAnd[Rhs = Self]:
    type Out
    fn bit_and(self, rhs: Rhs) -> Self::Out
```

The trait of the `&` operator: `a & b` is the call `BitAnd::bitand(a, b)`.

<h3 id="BitAnd.Out"><code>type Out</code></h3>

<h3 id="BitAnd.bit_and"><code>fn bit_and(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="BitOr"></a>
## `BitOr`

```hd
pub trait BitOr[Rhs = Self]:
    type Out
    fn bit_or(self, rhs: Rhs) -> Self::Out
```

The trait of the `|` operator: `a | b` is the call `BitOr::bitor(a, b)`.

<h3 id="BitOr.Out"><code>type Out</code></h3>

<h3 id="BitOr.bit_or"><code>fn bit_or(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="BitXor"></a>
## `BitXor`

```hd
pub trait BitXor[Rhs = Self]:
    type Out
    fn bit_xor(self, rhs: Rhs) -> Self::Out
```

The trait of the `^` operator: `a ^ b` is the call `BitXor::bitxor(a, b)`.

<h3 id="BitXor.Out"><code>type Out</code></h3>

<h3 id="BitXor.bit_xor"><code>fn bit_xor(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Not"></a>
## `Not`

```hd
pub trait Not:
    type Out
    fn not(self) -> Self::Out
```

The trait of the `!` operator: `!a` is the call `Not::not(a)`.

<h3 id="Not.Out"><code>type Out</code></h3>

<h3 id="Not.not"><code>fn not(self) -&gt; Self::Out</code></h3>

<a id="Shl"></a>
## `Shl`

```hd
pub trait Shl[Rhs = Self]:
    type Out
    fn shl(self, rhs: Rhs) -> Self::Out
```

The trait of the `<<` operator: `a << b` is the call `Shl::shl(a, b)`.

<h3 id="Shl.Out"><code>type Out</code></h3>

<h3 id="Shl.shl"><code>fn shl(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Shr"></a>
## `Shr`

```hd
pub trait Shr[Rhs = Self]:
    type Out
    fn shr(self, rhs: Rhs) -> Self::Out
```

The trait of the `>>` operator: `a >> b` is the call `Shr::shr(a, b)`.

<h3 id="Shr.Out"><code>type Out</code></h3>

<h3 id="Shr.shr"><code>fn shr(self, rhs: Rhs) -&gt; Self::Out</code></h3>

<a id="Index"></a>
## `Index`

```hd
pub trait Index[K]:
    type Out
    fn index(&self, key: K) -> &Self::Out
```

The `r[k]` read: it lends the element at key `k`.

Reading copies the element, and `&r[k]` borrows it. `Out` is the element
type. Panic on a bad key, as lists do for an index out of bounds. Add
[`IndexMut`] so `&mut r[k]`, field writes and compound assignment work.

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

<h3 id="Index.Out"><code>type Out</code></h3>

<h3 id="Index.index"><code>fn index(&amp;self, key: K) -&gt; &amp;Self::Out</code></h3>

<a id="IndexMut"></a>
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

<h3 id="IndexMut.index_mut"><code>fn index_mut(&amp;mut self, key: K) -&gt; &amp;mut Self::Out</code></h3>

<a id="IndexSet"></a>
## `IndexSet`

```hd
pub trait IndexSet[K, V]:
    fn index_set(&mut self, key: K, value: V) -> void
```

The `r[k] = v` assignment, for a container that stores a value under a key.

It is how `Map` supports `m[key] = value`, where the key may be new.


<h3 id="IndexSet.index_set"><code>fn index_set(&amp;mut self, key: K, value: V) -&gt; void</code></h3>

<a id="Apply"></a>
## `Apply`

```hd
pub trait Apply:
    type Out
    fn apply(self) -> Self::Out
```

Calling a value: `v()` calls `Apply::apply(v)`.

Implement it to make a value usable like a function.


<h3 id="Apply.Out"><code>type Out</code></h3>

<h3 id="Apply.apply"><code>fn apply(self) -&gt; Self::Out</code></h3>

<a id="Update"></a>
## `Update`

```hd
pub trait Update[V]:
    fn update(&mut self, value: V) -> void
```

Assigning to a call: `v() = x` calls `Update::update(v, x)`.


<h3 id="Update.update"><code>fn update(&amp;mut self, value: V) -&gt; void</code></h3>

<a id="Disposable"></a>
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

<h3 id="Disposable.dispose"><code>fn dispose(&amp;mut self) -&gt; void $ R</code></h3>

<a id="AsyncDisposable"></a>
## `AsyncDisposable`

```hd
pub trait AsyncDisposable[$ R = $()]:
    fn dispose!(&mut self) -> void $ R
```

Like [`Disposable`], for cleanup that may suspend; `using!` calls [`AsyncDisposable.dispose`].


<h3 id="AsyncDisposable.dispose"><code>fn dispose!(&amp;mut self) -&gt; void $ R</code></h3>

<a id="AutoClosing"></a>
## `AutoClosing`

```hd
pub trait AutoClosing
```

Marks a guard that an `@auto_closing` function, such as [`defer`], registers at once.

Library code uses it; programs call `defer` or `ensure`.


<a id="Default"></a>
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

<h3 id="Default.default"><code>fn default() -&gt; Self</code></h3>

<a id="Tuple"></a>
## `Tuple`

```hd
pub trait Tuple
```

The marker of every tuple type, `()` and `(A,)` included.

It is sealed; use it as a bound for code that is generic over argument lists.


<a id="FnMut"></a>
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

<h3 id="FnMut.call_mut"><code>fn call_mut(&amp;mut self, args: I) -&gt; O $ R</code></h3>

Calls this function with the parameter tuple `args`; the call may change its captures.

<a id="Fn"></a>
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

<h3 id="Fn.call"><code>fn call(&amp;self, args: I) -&gt; O $ R</code></h3>

Calls this function with the parameter tuple `args`.

<a id="num_suffix"></a>
## `num_suffix`

```hd
pub fn num_suffix[N < Num, R, $ Q]() -> NumSuffix[fn(N) -> R $ Q]
```

Returns the `@num_suffix` marker for a suffix function of that signature.

Write it as `@num_suffix` before the function. The marker is checked
like a typed value: `@num_suffix` on `fn px(count: i32) -> Pixels`
checks like `let f: NumSuffix[fn(i32) -> Pixels] = num_suffix()`.

So a suffix function:

- has exactly one parameter, of a [`Num`] type;
- does not suspend;
- may give its parameter a default, which a literal never uses.

Any other shape is an error at the decorator.

<a id="str_prefix"></a>
## `str_prefix`

```hd
pub fn str_prefix[T, R, $ Q]() -> StrPrefix[fn(Template[T]) -> R $ Q]
```

Returns the `@str_prefix` marker for a prefix function of that signature.

Write it as `@str_prefix` before the function. The marker is checked
like a typed value: `@str_prefix` on `fn sql(t: Template[i64]) -> Query`
checks like `let f: StrPrefix[fn(Template[i64]) -> Query] = str_prefix()`.

So a prefix function:

- has exactly one parameter, a [`Template`];
- does not suspend.

Any other shape is an error at the decorator.

<a id="defer"></a>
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

<a id="on_exit"></a>
## `on_exit`

```hd
pub fn on_exit[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> ScopeGuard[F, $ R, 'a]
```

Returns a guard that runs `action` when a `using` binding of it ends.

Use it when the cleanup should be a named value, rather than registered with
[`defer`].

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

<a id="default"></a>
## `default`

```hd
pub fn default() -> DefaultVariant
```

The marker function of `@default`: it attaches a [`DefaultVariant`] fact to the variant.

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

- [`Copy`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Copy.html): Marks a type whose values copy.
- [`Clone`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Clone.html): A type whose values `clone` duplicates.

Reference: [std.ops](https://herringtondarkholme.github.io/hd-lang/std/ops.html)
