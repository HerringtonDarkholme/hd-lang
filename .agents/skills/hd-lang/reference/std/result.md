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
pub fn map[U](self, transform: fn(T) -> U) -> Result[U, E]
```

`.Ok` of `transform(value)` for an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.map](spec/std/result.md#r-std-result.map).

<a id="Result.map_err"></a>
### `Result.map_err`

```hd
pub fn map_err[F](self, transform: fn(E) -> F) -> Result[T, F]
```

`.Err` of `transform(error)` for an `.Err`, and the value unchanged for an `.Ok`.
See [std-result.map-err](spec/std/result.md#r-std-result.map-err).

<a id="Result.and_then"></a>
### `Result.and_then`

```hd
pub fn and_then[U](self, transform: fn(T) -> Result[U, E]) -> Result[U, E]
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

Reference: [std.result](spec/std/result.md)
