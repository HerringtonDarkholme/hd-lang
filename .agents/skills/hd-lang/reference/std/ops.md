# Module `std.ops`

Operators: the operator and index traits, and the range types.

- [`NumSuffix`](#NumSuffix)
- [`num_suffix`](#num_suffix): Returns the `@num_suffix` marker for a suffix function of that signature.
- [`StrPrefix`](#StrPrefix)
- [`str_prefix`](#str_prefix): Returns the `@str_prefix` marker for a prefix function of that signature.
- [`Template`](#Template): The pieces of a string prefix's literal: the raw parts and the values between them, which the compiler recognizes by its qualified name.
- [`Add`](#Add): The trait of the `+` operator: `a + b` is the call `Add::add(a, b)`.
- [`Sub`](#Sub): The trait of the binary `-` operator: `a - b` is the call `Sub::sub(a, b)`.
- [`Mul`](#Mul): The trait of the `*` operator: `a * b` is the call `Mul::mul(a, b)`.
- [`Div`](#Div): The trait of the `/` operator: `a / b` is the call `Div::div(a, b)`.
- [`Rem`](#Rem): The trait of the `%` operator: `a % b` is the call `Rem::rem(a, b)`.
- [`Neg`](#Neg): The trait of the unary `-` operator: `-a` is the call `Neg::neg(a)`.
- [`BitAnd`](#BitAnd): The trait of the `&` operator: `a & b` is the call `BitAnd::bitand(a, b)`.
- [`BitOr`](#BitOr): The trait of the `|` operator: `a | b` is the call `BitOr::bitor(a, b)`.
- [`BitXor`](#BitXor): The trait of the `^` operator: `a ^ b` is the call `BitXor::bitxor(a, b)`.
- [`Not`](#Not): The trait of the `!` operator: `!a` is the call `Not::not(a)`.
- [`Shl`](#Shl): The trait of the `<<` operator: `a << b` is the call `Shl::shl(a, b)`.
- [`Shr`](#Shr): The trait of the `>>` operator: `a >> b` is the call `Shr::shr(a, b)`.
- [`Index`](#Index): Lends the element place of `r[k]`.
- [`IndexMut`](#IndexMut): Lends a mutable element place for `&mut r[k]`, field writes, and compound assignment.
- [`IndexSet`](#IndexSet): The trait of assigning `r[k] = v`: it is the call `IndexSet::[K, V]::index_set(r, k, v)`.
- [`Apply`](#Apply): The trait of calling a value: `v()` is the call `Apply::apply(v)`.
- [`Update`](#Update): The trait of assigning to a call: `v() = x` is the call `Update::[V]::update(v, x)`.
- [`Disposable`](#Disposable): A value that releases what it holds synchronously when a `using` binding of it ends.
- [`AsyncDisposable`](#AsyncDisposable): A value that releases what it holds when a `using!` binding of it ends.
- [`AutoClosing`](#AutoClosing): Marks a guard-like value that an `@auto_closing` call registers immediately.
- [`DeferGuard`](#DeferGuard): A guard registered by `defer`; its action runs when the calling scope exits.
- [`defer`](#defer): Registers `action` to run when the calling scope exits.
- [`ScopeGuard`](#ScopeGuard): A guard that runs `action` when a `using` binding of it ends.
- [`on_exit`](#on_exit): Builds a scope guard whose cleanup runs `action`.
- [`Range`](#Range): The range `a..b` or `a..=b`: a lower and an upper bound.
- [`RangeFrom`](#RangeFrom): The range `a..`: a lower bound and no end.
- [`RangeTo`](#RangeTo): The range `..b` or `..=b`: an upper bound and no start.
- [`RangeFull`](#RangeFull): The range `..`: the whole extent.
- [`RangeIter`](#RangeIter): The cursor of a range's `into_iter`: the integers from its start up to its end.
- [`RangeFromIter`](#RangeFromIter): The cursor of an `a..` range's `into_iter`: the integers from its start on, with no end.
- [`RangeStepBy`](#RangeStepBy): The lazy cursor of `Range.step_by`: one value every `step` integers.
- [`RangeFromStepBy`](#RangeFromStepBy): The lazy cursor of `RangeFrom.step_by`, retaining unbounded overflow rules.
- [`Default`](#Default): A type's default value, which `T::default()` returns.
- [`DefaultVariant`](#DefaultVariant)
- [`default`](#default): The marker function of `@default`: it attaches a `DefaultVariant` fact to the variant.
- [`Tuple`](#Tuple): The empty sealed marker trait that every tuple type implements, `()` and `(A,)` included.
- [`FnMut`](#FnMut): The static-dispatch trait implemented by every function value, for a callee that may change its captures.
- [`Fn`](#Fn): The static-dispatch trait for a function value that changes none of its captures; it extends `FnMut`.
- [`Copy`](spec/std/ops.md): re-export of `std.core.Copy`
- [`Clone`](spec/std/ops.md): re-export of `std.core.Clone`

<a id="NumSuffix"></a>
## `NumSuffix`

```hd
pub struct NumSuffix[F]
```

<a id="num_suffix"></a>
## `num_suffix`

```hd
pub fn num_suffix[N < Num, R, $ Q]() -> NumSuffix[fn(N) -> R $ Q]
```

Returns the `@num_suffix` marker for a suffix function of that signature.
See [expr.literal-fn.fn-only](spec/lang/05-expressions.md#r-expr.literal-fn.fn-only).

<a id="StrPrefix"></a>
## `StrPrefix`

```hd
pub struct StrPrefix[F]
```

<a id="str_prefix"></a>
## `str_prefix`

```hd
pub fn str_prefix[T, R, $ Q]() -> StrPrefix[fn(Template[T]) -> R $ Q]
```

Returns the `@str_prefix` marker for a prefix function of that signature.
See [expr.literal-fn.fn-only](spec/lang/05-expressions.md#r-expr.literal-fn.fn-only).

<a id="Template"></a>
## `Template`

```hd
pub struct Template[T]:
    pub raw_parts: List[string]
    pub values: List[T]
```

The pieces of a string prefix's literal: the raw parts and the values between them, which the compiler recognizes by its qualified name.
See [expr.literal-fn.marker](spec/lang/05-expressions.md#r-expr.literal-fn.marker).

<a id="Template.raw_parts"></a>
### `Template.raw_parts`

```hd
pub raw_parts: List[string]
```

The literal's raw text pieces, in order.
See [expr.literal-fn.fn-only](spec/lang/05-expressions.md#r-expr.literal-fn.fn-only).

<a id="Template.values"></a>
### `Template.values`

```hd
pub values: List[T]
```

The interpolated values between the raw parts, in order.
See [expr.literal-fn.fn-only](spec/lang/05-expressions.md#r-expr.literal-fn.fn-only).

<a id="Add"></a>
## `Add`

```hd
pub trait Add[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn add(self, rhs: Rhs) -> Self::Out
```

The trait of the `+` operator: `a + b` is the call `Add::add(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Sub"></a>
## `Sub`

```hd
pub trait Sub[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn sub(self, rhs: Rhs) -> Self::Out
```

The trait of the binary `-` operator: `a - b` is the call `Sub::sub(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Mul"></a>
## `Mul`

```hd
pub trait Mul[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn mul(self, rhs: Rhs) -> Self::Out
```

The trait of the `*` operator: `a * b` is the call `Mul::mul(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Div"></a>
## `Div`

```hd
pub trait Div[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn div(self, rhs: Rhs) -> Self::Out
```

The trait of the `/` operator: `a / b` is the call `Div::div(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Rem"></a>
## `Rem`

```hd
pub trait Rem[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn rem(self, rhs: Rhs) -> Self::Out
```

The trait of the `%` operator: `a % b` is the call `Rem::rem(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Neg"></a>
## `Neg`

```hd
pub trait Neg < ?Copy:
    type Out
    fn neg(self) -> Self::Out
```

The trait of the unary `-` operator: `-a` is the call `Neg::neg(a)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="BitAnd"></a>
## `BitAnd`

```hd
pub trait BitAnd[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn bit_and(self, rhs: Rhs) -> Self::Out
```

The trait of the `&` operator: `a & b` is the call `BitAnd::bitand(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="BitOr"></a>
## `BitOr`

```hd
pub trait BitOr[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn bit_or(self, rhs: Rhs) -> Self::Out
```

The trait of the `|` operator: `a | b` is the call `BitOr::bitor(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="BitXor"></a>
## `BitXor`

```hd
pub trait BitXor[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn bit_xor(self, rhs: Rhs) -> Self::Out
```

The trait of the `^` operator: `a ^ b` is the call `BitXor::bitxor(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Not"></a>
## `Not`

```hd
pub trait Not < ?Copy:
    type Out
    fn not(self) -> Self::Out
```

The trait of the `!` operator: `!a` is the call `Not::not(a)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Shl"></a>
## `Shl`

```hd
pub trait Shl[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn shl(self, rhs: Rhs) -> Self::Out
```

The trait of the `<<` operator: `a << b` is the call `Shl::shl(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Shr"></a>
## `Shr`

```hd
pub trait Shr[Rhs < ?Copy = Self] < ?Copy:
    type Out
    fn shr(self, rhs: Rhs) -> Self::Out
```

The trait of the `>>` operator: `a >> b` is the call `Shr::shr(a, b)`.
See [expr.op.trait.std](spec/lang/05-expressions.md#r-expr.op.trait.std).

<a id="Index"></a>
## `Index`

```hd
pub trait Index[K < ?Copy] < ?Copy:
    type Out
    fn index(&self, key: K) -> &Self::Out
```

Lends the element place of `r[k]`. Reading copies its value; `&r[k]` borrows it.
See [expr.index.trait.std-places](spec/lang/05-expressions.md#r-expr.index.trait.std-places).

<a id="IndexMut"></a>
## `IndexMut`

```hd
pub trait IndexMut[K < ?Copy] < ?Copy & Index[K]:
    fn index_mut(&mut self, key: K) -> &mut Self::Out
```

Lends a mutable element place for `&mut r[k]`, field writes, and compound assignment.
See [expr.index.trait.mutable-place](spec/lang/05-expressions.md#r-expr.index.trait.mutable-place).

<a id="IndexSet"></a>
## `IndexSet`

```hd
pub trait IndexSet[K < ?Copy, V < ?Copy] < ?Copy:
    fn index_set(&mut self, key: K, value: V) -> void
```

The trait of assigning `r[k] = v`: it is the call `IndexSet::[K, V]::index_set(r, k, v)`.
See [expr.index.trait.std-places](spec/lang/05-expressions.md#r-expr.index.trait.std-places).

<a id="Apply"></a>
## `Apply`

```hd
pub trait Apply < ?Copy:
    type Out
    fn apply(self) -> Self::Out
```

The trait of calling a value: `v()` is the call `Apply::apply(v)`.
See [expr.call.apply.std-ref](spec/lang/05-expressions.md#r-expr.call.apply.std-ref).

<a id="Update"></a>
## `Update`

```hd
pub trait Update[V < ?Copy] < ?Copy:
    fn update(&mut self, value: V) -> void
```

The trait of assigning to a call: `v() = x` is the call `Update::[V]::update(v, x)`.
See [expr.call.apply.std-ref](spec/lang/05-expressions.md#r-expr.call.apply.std-ref).

<a id="Disposable"></a>
## `Disposable`

```hd
pub trait Disposable[$ R = $()]:
    fn dispose(&mut self) -> void $ R
```

A value that releases what it holds synchronously when a `using` binding of it ends. `dispose` is best-effort and reports nothing. Its cleanup may require the row `R`, which defaults to the empty row.
See [flow.using.disposable.row](spec/lang/06-control-flow.md#r-flow.using.disposable.row).

<a id="AsyncDisposable"></a>
## `AsyncDisposable`

```hd
pub trait AsyncDisposable[$ R = $()] < ?Copy:
    fn dispose!(&mut self) -> void $ R
```

A value that releases what it holds when a `using!` binding of it ends. `dispose!` may suspend, is best-effort, and reports nothing. Its cleanup may require the row `R`, which defaults to the empty row.
See [flow.using.async-disposable.row](spec/lang/06-control-flow.md#r-flow.using.async-disposable.row).

<a id="AutoClosing"></a>
## `AutoClosing`

```hd
pub trait AutoClosing
```

Marks a guard-like value that an `@auto_closing` call registers immediately. The type also implements `Disposable` or `AsyncDisposable` to select its cleanup protocol.
See [flow.auto-closing.marker](spec/lang/06-control-flow.md#r-flow.auto-closing.marker).

<a id="DeferGuard"></a>
## `DeferGuard`

```hd
pub struct DeferGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

A guard registered by `defer`; its action runs when the calling scope exits.
See [std-ops.defer.guard](spec/std/ops.md#r-std-ops.defer.guard).

<a id="defer"></a>
## `defer`

```hd
pub fn defer[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> DeferGuard[F, $ R, 'a]
```

Registers `action` to run when the calling scope exits.
See [std-ops.defer.decl](spec/std/ops.md#r-std-ops.defer.decl).

<a id="ScopeGuard"></a>
## `ScopeGuard`

```hd
pub struct ScopeGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]:
    # private fields omitted
```

A guard that runs `action` when a `using` binding of it ends. The action may require `R` and may capture references of lifetime `'a`.
See [std-ops.scope-guard.type.generic](spec/std/ops.md#r-std-ops.scope-guard.type.generic).

<a id="on_exit"></a>
## `on_exit`

```hd
pub fn on_exit[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> ScopeGuard[F, $ R, 'a]
```

Builds a scope guard whose cleanup runs `action`.
See [std-ops.scope-guard.on-exit.generic](spec/std/ops.md#r-std-ops.scope-guard.on-exit.generic).

<a id="Range"></a>
## `Range`

```hd
pub struct Range[T]:
    pub start: T
    pub end: T
    pub inclusive: bool
```

The range `a..b` or `a..=b`: a lower and an upper bound.
See [expr.range.declared.struct](spec/lang/05-expressions.md#r-expr.range.declared.struct).

<a id="Range.start"></a>
### `Range.start`

```hd
pub start: T
```

The range's lower bound.
See [expr.range.value.fields](spec/lang/05-expressions.md#r-expr.range.value.fields).

<a id="Range.end"></a>
### `Range.end`

```hd
pub end: T
```

The range's upper bound.
See [expr.range.value.fields](spec/lang/05-expressions.md#r-expr.range.value.fields).

<a id="Range.inclusive"></a>
### `Range.inclusive`

```hd
pub inclusive: bool
```

True for the `..=` form, false for the `..` form.
See [expr.range.inclusive-field](spec/lang/05-expressions.md#r-expr.range.inclusive-field).

<a id="Range.step_by"></a>
### `Range.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeStepBy[T]
```

Yields the start, then every `step`th integer; zero panics.

<a id="RangeFrom"></a>
## `RangeFrom`

```hd
pub struct RangeFrom[T]:
    pub start: T
```

The range `a..`: a lower bound and no end.
See [expr.range.declared.struct](spec/lang/05-expressions.md#r-expr.range.declared.struct).

<a id="RangeFrom.start"></a>
### `RangeFrom.start`

```hd
pub start: T
```

The range's lower bound.
See [expr.range.value.fields](spec/lang/05-expressions.md#r-expr.range.value.fields).

<a id="RangeFrom.step_by"></a>
### `RangeFrom.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeFromStepBy[T]
```

Yields the start, then every `step`th integer; zero panics.

<a id="RangeTo"></a>
## `RangeTo`

```hd
pub struct RangeTo[T]:
    pub end: T
    pub inclusive: bool
```

The range `..b` or `..=b`: an upper bound and no start.
See [expr.range.declared.struct](spec/lang/05-expressions.md#r-expr.range.declared.struct).

<a id="RangeTo.end"></a>
### `RangeTo.end`

```hd
pub end: T
```

The range's upper bound.
See [expr.range.value.fields](spec/lang/05-expressions.md#r-expr.range.value.fields).

<a id="RangeTo.inclusive"></a>
### `RangeTo.inclusive`

```hd
pub inclusive: bool
```

True for the `..=` form, false for the `..` form.
See [expr.range.inclusive-field](spec/lang/05-expressions.md#r-expr.range.inclusive-field).

<a id="RangeFull"></a>
## `RangeFull`

```hd
pub struct RangeFull
```

The range `..`: the whole extent.
See [expr.range.declared.struct](spec/lang/05-expressions.md#r-expr.range.declared.struct).

<a id="RangeIter"></a>
## `RangeIter`

```hd
pub struct RangeIter[T]:
    # private fields omitted
```

The cursor of a range's `into_iter`: the integers from its start up to its end.
See [flow.for.range.cursor](spec/lang/06-control-flow.md#r-flow.for.range.cursor).

<a id="RangeIter.step_by"></a>
### `RangeIter.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeStepBy[T]
```

Steps through the remaining range without visiting discarded integers.

<a id="RangeIter.rev"></a>
### `RangeIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="RangeFromIter"></a>
## `RangeFromIter`

```hd
pub struct RangeFromIter[T]:
    # private fields omitted
```

The cursor of an `a..` range's `into_iter`: the integers from its start on, with no end.
See [flow.for.range.cursor](spec/lang/06-control-flow.md#r-flow.for.range.cursor).

<a id="RangeFromIter.step_by"></a>
### `RangeFromIter.step_by`

```hd
pub fn step_by(self, step: usize) -> RangeFromStepBy[T]
```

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

<a id="Default"></a>
## `Default`

```hd
pub trait Default < ?Copy:
    fn default() -> Self
```

A type's default value, which `T::default()` returns.
See [std-ops.default.trait](spec/std/ops.md#r-std-ops.default.trait).

<a id="DefaultVariant"></a>
## `DefaultVariant`

```hd
pub struct DefaultVariant
```

<a id="default"></a>
## `default`

```hd
pub fn default() -> DefaultVariant
```

The marker function of `@default`: it attaches a `DefaultVariant` fact to the variant.
See [std-ops.default.derive.marker](spec/std/ops.md#r-std-ops.default.derive.marker).

<a id="Tuple"></a>
## `Tuple`

```hd
pub trait Tuple < ?Copy
```

The empty sealed marker trait that every tuple type implements, `()` and `(A,)` included.
See [fn.type.ctor.tuple-trait](spec/lang/07-functions.md#r-fn.type.ctor.tuple-trait).

<a id="FnMut"></a>
## `FnMut`

```hd
pub trait FnMut[I < ?Copy & Tuple, O < ?Copy, $ R = $()]:
    fn call_mut(&mut self, args: I) -> O $ R
```

The static-dispatch trait implemented by every function value, for a callee that may change its captures.
See [fn.trait.mut.decl](spec/lang/07-functions.md#r-fn.trait.mut.decl).

<a id="FnMut.call_mut"></a>
### `FnMut.call_mut`

```hd
fn call_mut(&mut self, args: I) -> O $ R
```

Calls this function with the parameter tuple `args`; the call may change its captures.

<a id="Fn"></a>
## `Fn`

```hd
pub trait Fn[I < ?Copy & Tuple, O < ?Copy, $ R = $()] < FnMut[I, O, $ R]:
    fn call(&self, args: I) -> O $ R
```

The static-dispatch trait for a function value that changes none of its captures; it extends `FnMut`.
See [fn.trait.decl](spec/lang/07-functions.md#r-fn.trait.decl).

<a id="Fn.call"></a>
### `Fn.call`

```hd
fn call(&self, args: I) -> O $ R
```

Calls this function with the parameter tuple `args`.

Reference: [std.ops](spec/std/ops.md)
