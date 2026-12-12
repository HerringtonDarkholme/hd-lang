# Module `std.result`

The methods of `Result[T, E]`.

- [`Result`](#Result)

<a id="Result"></a>
## `Result`

```hd
impl[T < ?Copy, E < ?Copy] Result[T, E]
```

<a id="Result.map"></a>
### `Result.map`

```hd
pub fn map[U < ?Copy](self, transform: fn(T) -> U) -> Result[U, E]
```

`.Ok` of `transform(value)` for an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.map](spec/std/result.md#r-std-result.map).

<a id="Result.map_err"></a>
### `Result.map_err`

```hd
pub fn map_err[F < ?Copy](self, transform: fn(E) -> F) -> Result[T, F]
```

`.Err` of `transform(error)` for an `.Err`, and the value unchanged for an `.Ok`.
See [std-result.map-err](spec/std/result.md#r-std-result.map-err).

<a id="Result.and_then"></a>
### `Result.and_then`

```hd
pub fn and_then[U < ?Copy](self, transform: fn(T) -> Result[U, E]) -> Result[U, E]
```

For an `.Ok`, `transform(value)`; for an `.Err`, the error unchanged.
See [std-result.and-then](spec/std/result.md#r-std-result.and-then).

<a id="Result.ok"></a>
### `Result.ok`

```hd
pub fn ok(self) -> T?
```

The value of an `.Ok` in `.Some`, and `.None` for an `.Err`.
See [std-result.ok](spec/std/result.md#r-std-result.ok).

<a id="Result.err"></a>
### `Result.err`

```hd
pub fn err(self) -> E?
```

The error of an `.Err` in `.Some`, and `.None` for an `.Ok`.
See [std-result.err](spec/std/result.md#r-std-result.err).

<a id="Result.as_ref"></a>
### `Result.as_ref`

```hd
pub fn as_ref(&self) -> Result[&T, &E]
```

Borrows either payload in place without copying it or moving the result.
See [std-result.as-ref](spec/std/result.md#r-std-result.as-ref).

<a id="Result.as_mut"></a>
### `Result.as_mut`

```hd
pub fn as_mut(&mut self) -> Result[&mut T, &mut E]
```

Borrows either payload mutably in place without moving the result.
See [std-result.as-mut](spec/std/result.md#r-std-result.as-mut).

<a id="Result.is_ok"></a>
### `Result.is_ok`

```hd
pub fn is_ok(&self) -> bool
```

True for an `.Ok`.
See [std-result.is-ok](spec/std/result.md#r-std-result.is-ok).

<a id="Result.is_err"></a>
### `Result.is_err`

```hd
pub fn is_err(&self) -> bool
```

True for an `.Err`.
See [std-result.is-err](spec/std/result.md#r-std-result.is-err).

<a id="Result.unwrap_or"></a>
### `Result.unwrap_or`

```hd
pub fn unwrap_or(self, fallback: T) -> T
```

The value of an `.Ok`, and `fallback` for an `.Err`.
See [std-result.unwrap-or](spec/std/result.md#r-std-result.unwrap-or).

<a id="Result.expect"></a>
### `Result.expect`

```hd
pub fn expect(self, message: string) -> T
```

The value of an `.Ok`; for an `.Err` it panics with `message: error`.
See [std-result.expect](spec/std/result.md#r-std-result.expect).

<a id="Result.unwrap_or_else"></a>
### `Result.unwrap_or_else`

```hd
pub fn unwrap_or_else[F < ?Copy & FnMut(E) -> T $ R, $ R](self, mut fallback: F) -> T $ R
```

The successful payload, or one call of `fallback` with the error.
See [std-result.unwrap-or-else.value](spec/std/result.md#r-std-result.unwrap-or-else.value).

<a id="Result.or_else"></a>
### `Result.or_else`

```hd
pub fn or_else[E2 < ?Copy, F < ?Copy & FnMut(E) -> Result[T, E2] $ R, $ R](
    self,
    mut fallback: F,
) -> Result[T, E2] $ R
```

Keeps an `.Ok`, or replaces an `.Err` through `fallback`.
See [std-result.or-else.value](spec/std/result.md#r-std-result.or-else.value).

<a id="Result.unwrap"></a>
### `Result.unwrap`

```hd
pub fn unwrap(self) -> T
```

The successful payload; an error panics with its debug text.
See [std-result.unwrap.value](spec/std/result.md#r-std-result.unwrap.value).

<a id="Result.context"></a>
### `Result.context`

```hd
pub fn context(self, message: string) -> Result[T, *dyn Error]
```

For an `.Err`, wraps the error with `message` as its context; an `.Ok` is unchanged.
See [std-error.context.result-home](spec/std/error.md#r-std-error.context.result-home).

<a id="Result.is_ok_and"></a>
### `Result.is_ok_and`

```hd
pub fn is_ok_and[F < ?Copy & FnMut(T) -> bool $ R, $ R](self, mut predicate: F) -> bool $ R
```

True for an `.Ok` whose value `predicate` accepts; `false` for an `.Err`.
See [std-result.is-ok-and](spec/std/result.md#r-std-result.is-ok-and).

<a id="Result.is_err_and"></a>
### `Result.is_err_and`

```hd
pub fn is_err_and[F < ?Copy & FnMut(E) -> bool $ R, $ R](self, mut predicate: F) -> bool $ R
```

True for an `.Err` whose error `predicate` accepts; `false` for an `.Ok`.
See [std-result.is-err-and](spec/std/result.md#r-std-result.is-err-and).

<a id="Result.map_or"></a>
### `Result.map_or`

```hd
pub fn map_or[U < ?Copy, F < ?Copy & FnMut(T) -> U $ R, $ R](
    self,
    fallback: U,
    mut transform: F,
) -> U $ R
```

`transform(value)` for an `.Ok`, and `fallback` for an `.Err`.
See [std-result.map-or](spec/std/result.md#r-std-result.map-or).

<a id="Result.map_or_else"></a>
### `Result.map_or_else`

```hd
pub fn map_or_else[
    U < ?Copy,
    D < ?Copy & FnMut(E) -> U $ R,
    F < ?Copy & FnMut(T) -> U $ R,
    $ R,
](self, mut fallback: D, mut transform: F) -> U $ R
```

`transform(value)` for an `.Ok`, and `fallback(error)` for an `.Err`.
See [std-result.map-or-else](spec/std/result.md#r-std-result.map-or-else).

<a id="Result.inspect"></a>
### `Result.inspect`

```hd
pub fn inspect[F < ?Copy & FnMut(&T) -> void $ R, $ R](
    self,
    mut observe: F,
) -> Result[T, E] $ R
```

Calls `observe` with a reference to the value of an `.Ok`, and returns the result.
See [std-result.inspect](spec/std/result.md#r-std-result.inspect).

<a id="Result.inspect_err"></a>
### `Result.inspect_err`

```hd
pub fn inspect_err[F < ?Copy & FnMut(&E) -> void $ R, $ R](
    self,
    mut observe: F,
) -> Result[T, E] $ R
```

Calls `observe` with a reference to the error of an `.Err`, and returns the result.
See [std-result.inspect-err](spec/std/result.md#r-std-result.inspect-err).

<a id="Result.and"></a>
### `Result.and`

```hd
pub fn and[U < ?Copy](self, other: Result[U, E]) -> Result[U, E]
```

`other` for an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.and](spec/std/result.md#r-std-result.and).

<a id="Result.or"></a>
### `Result.or`

```hd
pub fn or[F < ?Copy](self, other: Result[T, F]) -> Result[T, F]
```

The value unchanged for an `.Ok`, and `other` for an `.Err`.
See [std-result.or](spec/std/result.md#r-std-result.or).

<a id="Result.unwrap_or_default"></a>
### `Result.unwrap_or_default`

```hd
pub fn unwrap_or_default(self) -> T
```

The value of an `.Ok`, and `T::default()` for an `.Err`.
See [std-result.unwrap-or-default](spec/std/result.md#r-std-result.unwrap-or-default).

<a id="Result.unwrap_err"></a>
### `Result.unwrap_err`

```hd
pub fn unwrap_err(self) -> E
```

The error of an `.Err`; an `.Ok` panics with its debug text.
See [std-result.unwrap-err](spec/std/result.md#r-std-result.unwrap-err).

<a id="Result.expect_err"></a>
### `Result.expect_err`

```hd
pub fn expect_err(self, message: string) -> E
```

The error of an `.Err`; for an `.Ok` it panics with `message: value`.
See [std-result.expect-err](spec/std/result.md#r-std-result.expect-err).

<a id="Result.into_iter"></a>
### `Result.into_iter`

```hd
pub fn into_iter(self) -> OptionIter[T]
```

An iterator over the value of an `.Ok`: one item, or none for an `.Err`.
See [std-result.into-iter](spec/std/result.md#r-std-result.into-iter).

<a id="Result.flatten"></a>
### `Result.flatten`

```hd
pub fn flatten(self) -> Result[T, E]
```

The inner result of an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.flatten](spec/std/result.md#r-std-result.flatten).

<a id="Result.transpose"></a>
### `Result.transpose`

```hd
pub fn transpose(self) -> Result[T, E]?
```

`.Some(.Ok(value))` for `.Ok(.Some(value))`, `.None` for `.Ok(.None)`, and `.Some(.Err(error))` for `.Err(error)`.
See [std-result.transpose](spec/std/result.md#r-std-result.transpose).

Reference: [std.result](spec/std/result.md)
