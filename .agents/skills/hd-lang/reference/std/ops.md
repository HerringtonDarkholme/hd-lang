# Module `std.ops`

Operators: the operator and index traits, and the range types.

<a id="NumSuffix"></a>
## `NumSuffix`

```hd
pub struct NumSuffix[F]
```

<a id="StrPrefix"></a>
## `StrPrefix`

```hd
pub struct StrPrefix[F]
```

<a id="Template"></a>
## `Template`

```hd
pub struct Template[T]:
    pub raw_parts: List[string]
    pub values: List[T]
```

The pieces of a string prefix's literal: the raw parts and the values between them, which the compiler recognizes by its qualified name.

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

A guard registered by `defer`; its action runs when the calling scope exits.

<a id="ScopeGuard"></a>
## `ScopeGuard`

```hd
pub struct ScopeGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

A guard that runs `action` when a `using` binding of it ends. The action may require `R` and may capture references of lifetime `'a`.

<a id="Range"></a>
## `Range`

```hd
pub struct Range[T]:
    pub start: T
    pub end: T
    pub inclusive: bool
```

The range `a..b` or `a..=b`: a lower and an upper bound.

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

`impl Range`

<h3 id="Range.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeStepBy[T]</code></h3>

Yields the start, then every `step`th integer; zero panics.

<a id="RangeFrom"></a>
## `RangeFrom`

```hd
pub struct RangeFrom[T]:
    pub start: T
```

The range `a..`: a lower bound and no end.

<a id="RangeFrom.start"></a>
### `RangeFrom.start`

```hd
pub start: T
```

The range's lower bound.

`impl RangeFrom`

<h3 id="RangeFrom.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeFromStepBy[T]</code></h3>

Yields the start, then every `step`th integer; zero panics.

<a id="RangeTo"></a>
## `RangeTo`

```hd
pub struct RangeTo[T]:
    pub end: T
    pub inclusive: bool
```

The range `..b` or `..=b`: an upper bound and no start.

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

The range `..`: the whole extent.

<a id="RangeIter"></a>
## `RangeIter`

```hd
pub struct RangeIter[T]:
    # private fields omitted
```

The cursor of a range's `into_iter`: the integers from its start up to its end.

`impl RangeIter`

<h3 id="RangeIter.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeStepBy[T]</code></h3>

Steps through the remaining range without visiting discarded integers.

<h3 id="RangeIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="RangeFromIter"></a>
## `RangeFromIter`

```hd
pub struct RangeFromIter[T]:
    # private fields omitted
```

The cursor of an `a..` range's `into_iter`: the integers from its start on, with no end.

`impl RangeFromIter`

<h3 id="RangeFromIter.step_by"><code>pub fn step_by(self, step: usize) -&gt; RangeFromStepBy[T]</code></h3>

Steps through the remaining unbounded integers in constant work per item.

<a id="RangeStepBy"></a>
## `RangeStepBy`

```hd
pub struct RangeStepBy[T]:
    # private fields omitted
```

The lazy cursor of `Range.step_by`: one value every `step` integers.

<a id="RangeFromStepBy"></a>
## `RangeFromStepBy`

```hd
pub struct RangeFromStepBy[T]:
    # private fields omitted
```

The lazy cursor of `RangeFrom.step_by`, retaining unbounded overflow rules.

<a id="DefaultVariant"></a>
## `DefaultVariant`

```hd
pub struct DefaultVariant
```

<a id="Add"></a>
## `Add`

```hd
pub trait Add[Rhs = Self]:
    type Out
    fn add(self, rhs: Rhs) -> Self::Out
```

The trait of the `+` operator: `a + b` is the call `Add::add(a, b)`.

<a id="Sub"></a>
## `Sub`

```hd
pub trait Sub[Rhs = Self]:
    type Out
    fn sub(self, rhs: Rhs) -> Self::Out
```

The trait of the binary `-` operator: `a - b` is the call `Sub::sub(a, b)`.

<a id="Mul"></a>
## `Mul`

```hd
pub trait Mul[Rhs = Self]:
    type Out
    fn mul(self, rhs: Rhs) -> Self::Out
```

The trait of the `*` operator: `a * b` is the call `Mul::mul(a, b)`.

<a id="Div"></a>
## `Div`

```hd
pub trait Div[Rhs = Self]:
    type Out
    fn div(self, rhs: Rhs) -> Self::Out
```

The trait of the `/` operator: `a / b` is the call `Div::div(a, b)`.

<a id="Rem"></a>
## `Rem`

```hd
pub trait Rem[Rhs = Self]:
    type Out
    fn rem(self, rhs: Rhs) -> Self::Out
```

The trait of the `%` operator: `a % b` is the call `Rem::rem(a, b)`.

<a id="Neg"></a>
## `Neg`

```hd
pub trait Neg:
    type Out
    fn neg(self) -> Self::Out
```

The trait of the unary `-` operator: `-a` is the call `Neg::neg(a)`.

<a id="BitAnd"></a>
## `BitAnd`

```hd
pub trait BitAnd[Rhs = Self]:
    type Out
    fn bit_and(self, rhs: Rhs) -> Self::Out
```

The trait of the `&` operator: `a & b` is the call `BitAnd::bitand(a, b)`.

<a id="BitOr"></a>
## `BitOr`

```hd
pub trait BitOr[Rhs = Self]:
    type Out
    fn bit_or(self, rhs: Rhs) -> Self::Out
```

The trait of the `|` operator: `a | b` is the call `BitOr::bitor(a, b)`.

<a id="BitXor"></a>
## `BitXor`

```hd
pub trait BitXor[Rhs = Self]:
    type Out
    fn bit_xor(self, rhs: Rhs) -> Self::Out
```

The trait of the `^` operator: `a ^ b` is the call `BitXor::bitxor(a, b)`.

<a id="Not"></a>
## `Not`

```hd
pub trait Not:
    type Out
    fn not(self) -> Self::Out
```

The trait of the `!` operator: `!a` is the call `Not::not(a)`.

<a id="Shl"></a>
## `Shl`

```hd
pub trait Shl[Rhs = Self]:
    type Out
    fn shl(self, rhs: Rhs) -> Self::Out
```

The trait of the `<<` operator: `a << b` is the call `Shl::shl(a, b)`.

<a id="Shr"></a>
## `Shr`

```hd
pub trait Shr[Rhs = Self]:
    type Out
    fn shr(self, rhs: Rhs) -> Self::Out
```

The trait of the `>>` operator: `a >> b` is the call `Shr::shr(a, b)`.

<a id="Index"></a>
## `Index`

```hd
pub trait Index[K]:
    type Out
    fn index(&self, key: K) -> &Self::Out
```

Lends the element place of `r[k]`. Reading copies its value; `&r[k]` borrows it.

<a id="IndexMut"></a>
## `IndexMut`

```hd
pub trait IndexMut[K] < Index[K]:
    fn index_mut(&mut self, key: K) -> &mut Self::Out
```

Lends a mutable element place for `&mut r[k]`, field writes, and compound assignment.

<a id="IndexSet"></a>
## `IndexSet`

```hd
pub trait IndexSet[K, V]:
    fn index_set(&mut self, key: K, value: V) -> void
```

The trait of assigning `r[k] = v`: it is the call `IndexSet::[K, V]::index_set(r, k, v)`.

<a id="Apply"></a>
## `Apply`

```hd
pub trait Apply:
    type Out
    fn apply(self) -> Self::Out
```

The trait of calling a value: `v()` is the call `Apply::apply(v)`.

<a id="Update"></a>
## `Update`

```hd
pub trait Update[V]:
    fn update(&mut self, value: V) -> void
```

The trait of assigning to a call: `v() = x` is the call `Update::[V]::update(v, x)`.

<a id="Disposable"></a>
## `Disposable`

```hd
pub trait Disposable[$ R = $()]:
    fn dispose(&mut self) -> void $ R
```

A value that releases what it holds synchronously when a `using` binding of it ends. `dispose` is best-effort and reports nothing. Its cleanup may require the row `R`, which defaults to the empty row.

<a id="AsyncDisposable"></a>
## `AsyncDisposable`

```hd
pub trait AsyncDisposable[$ R = $()]:
    fn dispose!(&mut self) -> void $ R
```

A value that releases what it holds when a `using!` binding of it ends. `dispose!` may suspend, is best-effort, and reports nothing. Its cleanup may require the row `R`, which defaults to the empty row.

<a id="AutoClosing"></a>
## `AutoClosing`

```hd
pub trait AutoClosing
```

Marks a guard-like value that an `@auto_closing` call registers immediately. The type also implements `Disposable` or `AsyncDisposable` to select its cleanup protocol.

<a id="Default"></a>
## `Default`

```hd
pub trait Default:
    fn default() -> Self
```

A type's default value, which `T::default()` returns.

<a id="Tuple"></a>
## `Tuple`

```hd
pub trait Tuple
```

The empty sealed marker trait that every tuple type implements, `()` and `(A,)` included.

<a id="FnMut"></a>
## `FnMut`

```hd
pub trait FnMut[I < Tuple, O, $ R = $()]:
    fn call_mut(&mut self, args: I) -> O $ R
```

The static-dispatch trait implemented by every function value, for a callee that may change its captures.

<h3 id="FnMut.call_mut"><code>fn call_mut(&amp;mut self, args: I) -&gt; O $ R</code></h3>

Calls this function with the parameter tuple `args`; the call may change its captures.

<a id="Fn"></a>
## `Fn`

```hd
pub trait Fn[I < Tuple, O, $ R = $()] < FnMut[I, O, $ R]:
    fn call(&self, args: I) -> O $ R
```

The static-dispatch trait for a function value that changes none of its captures; it extends `FnMut`.

<h3 id="Fn.call"><code>fn call(&amp;self, args: I) -&gt; O $ R</code></h3>

Calls this function with the parameter tuple `args`.

<a id="num_suffix"></a>
## `num_suffix`

```hd
pub fn num_suffix[N < Num, R, $ Q]() -> NumSuffix[fn(N) -> R $ Q]
```

Returns the `@num_suffix` marker for a suffix function of that signature.

<a id="str_prefix"></a>
## `str_prefix`

```hd
pub fn str_prefix[T, R, $ Q]() -> StrPrefix[fn(Template[T]) -> R $ Q]
```

Returns the `@str_prefix` marker for a prefix function of that signature.

<a id="defer"></a>
## `defer`

```hd
pub fn defer[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> DeferGuard[F, $ R, 'a]
```

Registers `action` to run when the calling scope exits.

<a id="on_exit"></a>
## `on_exit`

```hd
pub fn on_exit[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> ScopeGuard[F, $ R, 'a]
```

Builds a scope guard whose cleanup runs `action`.

<a id="default"></a>
## `default`

```hd
pub fn default() -> DefaultVariant
```

The marker function of `@default`: it attaches a `DefaultVariant` fact to the variant.

## Traits

- [`Copy`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Copy): Marks a type whose values copy.
- [`Clone`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Clone): A type whose values `clone` duplicates.

Reference: [std.ops](https://herringtondarkholme.github.io/hd-lang/std/ops.html)
