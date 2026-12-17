# Module `std.result`

The methods of `Result[T, E]`.

<a id="Result"></a>
## `Result`

```hd
impl[T, E] Result[T, E]
```

<h3 id="Result.map"><code>pub fn map[U](self, transform: fn(T) -&gt; U) -&gt; Result[U, E]</code></h3>

`.Ok` of `transform(value)` for an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.map](spec/std/result.md#r-std-result.map).

<h3 id="Result.map_err"><code>pub fn map_err[F](self, transform: fn(E) -&gt; F) -&gt; Result[T, F]</code></h3>

`.Err` of `transform(error)` for an `.Err`, and the value unchanged for an `.Ok`.
See [std-result.map-err](spec/std/result.md#r-std-result.map-err).

<h3 id="Result.and_then"><code>pub fn and_then[U](self, transform: fn(T) -&gt; Result[U, E]) -&gt; Result[U, E]</code></h3>

For an `.Ok`, `transform(value)`; for an `.Err`, the error unchanged.
See [std-result.and-then](spec/std/result.md#r-std-result.and-then).

<h3 id="Result.ok"><code>pub fn ok(self) -&gt; T?</code></h3>

The value of an `.Ok` in `.Some`, and `.None` for an `.Err`.
See [std-result.ok](spec/std/result.md#r-std-result.ok).

<h3 id="Result.err"><code>pub fn err(self) -&gt; E?</code></h3>

The error of an `.Err` in `.Some`, and `.None` for an `.Ok`.
See [std-result.err](spec/std/result.md#r-std-result.err).

<h3 id="Result.as_ref"><code>pub fn as_ref(&amp;self) -&gt; Result[&amp;T, &amp;E]</code></h3>

Borrows either payload in place without copying it or moving the result.
See [std-result.as-ref](spec/std/result.md#r-std-result.as-ref).

<h3 id="Result.as_mut"><code>pub fn as_mut(&amp;mut self) -&gt; Result[&amp;mut T, &amp;mut E]</code></h3>

Borrows either payload mutably in place without moving the result.
See [std-result.as-mut](spec/std/result.md#r-std-result.as-mut).

<h3 id="Result.is_ok"><code>pub fn is_ok(&amp;self) -&gt; bool</code></h3>

True for an `.Ok`.
See [std-result.is-ok](spec/std/result.md#r-std-result.is-ok).

<h3 id="Result.is_err"><code>pub fn is_err(&amp;self) -&gt; bool</code></h3>

True for an `.Err`.
See [std-result.is-err](spec/std/result.md#r-std-result.is-err).

<h3 id="Result.unwrap_or"><code>pub fn unwrap_or(self, fallback: T) -&gt; T</code></h3>

The value of an `.Ok`, and `fallback` for an `.Err`.
See [std-result.unwrap-or](spec/std/result.md#r-std-result.unwrap-or).

<h3 id="Result.expect"><code>pub fn expect(self, message: string) -&gt; T</code></h3>

The value of an `.Ok`; for an `.Err` it panics with `message: error`.
See [std-result.expect](spec/std/result.md#r-std-result.expect).

<h3 id="Result.unwrap_or_else"><code>pub fn unwrap_or_else[F &lt; FnMut(E) -&gt; T $ R, $ R](self, mut fallback: F) -&gt; T $ R</code></h3>

The successful payload, or one call of `fallback` with the error.
See [std-result.unwrap-or-else.value](spec/std/result.md#r-std-result.unwrap-or-else.value).

<h3 id="Result.or_else"><code>pub fn or_else[E2, F &lt; FnMut(E) -&gt; Result[T, E2] $ R, $ R](
    self,
    mut fallback: F,
) -&gt; Result[T, E2] $ R</code></h3>

Keeps an `.Ok`, or replaces an `.Err` through `fallback`.
See [std-result.or-else.value](spec/std/result.md#r-std-result.or-else.value).

<h3 id="Result.unwrap"><code>pub fn unwrap(self) -&gt; T</code></h3>

The successful payload; an error panics with its debug text.
See [std-result.unwrap.value](spec/std/result.md#r-std-result.unwrap.value).

<h3 id="Result.context"><code>pub fn context(self, message: string) -&gt; Result[T, *dyn Error]</code></h3>

For an `.Err`, wraps the error with `message` as its context; an `.Ok` is unchanged.
See [std-error.context.result-home](spec/std/error.md#r-std-error.context.result-home).

<h3 id="Result.is_ok_and"><code>pub fn is_ok_and[F &lt; FnMut(T) -&gt; bool $ R, $ R](self, mut predicate: F) -&gt; bool $ R</code></h3>

True for an `.Ok` whose value `predicate` accepts; `false` for an `.Err`.
See [std-result.is-ok-and](spec/std/result.md#r-std-result.is-ok-and).

<h3 id="Result.is_err_and"><code>pub fn is_err_and[F &lt; FnMut(E) -&gt; bool $ R, $ R](self, mut predicate: F) -&gt; bool $ R</code></h3>

True for an `.Err` whose error `predicate` accepts; `false` for an `.Ok`.
See [std-result.is-err-and](spec/std/result.md#r-std-result.is-err-and).

<h3 id="Result.map_or"><code>pub fn map_or[U, F &lt; FnMut(T) -&gt; U $ R, $ R](self, fallback: U, mut transform: F) -&gt; U $ R</code></h3>

`transform(value)` for an `.Ok`, and `fallback` for an `.Err`.
See [std-result.map-or](spec/std/result.md#r-std-result.map-or).

<h3 id="Result.map_or_else"><code>pub fn map_or_else[U, D &lt; FnMut(E) -&gt; U $ R, F &lt; FnMut(T) -&gt; U $ R, $ R](
    self,
    mut fallback: D,
    mut transform: F,
) -&gt; U $ R</code></h3>

`transform(value)` for an `.Ok`, and `fallback(error)` for an `.Err`.
See [std-result.map-or-else](spec/std/result.md#r-std-result.map-or-else).

<h3 id="Result.inspect"><code>pub fn inspect[F &lt; FnMut(&amp;T) -&gt; void $ R, $ R](self, mut observe: F) -&gt; Result[T, E] $ R</code></h3>

Calls `observe` with a reference to the value of an `.Ok`, and returns the result.
See [std-result.inspect](spec/std/result.md#r-std-result.inspect).

<h3 id="Result.inspect_err"><code>pub fn inspect_err[F &lt; FnMut(&amp;E) -&gt; void $ R, $ R](self, mut observe: F) -&gt; Result[T, E] $ R</code></h3>

Calls `observe` with a reference to the error of an `.Err`, and returns the result.
See [std-result.inspect-err](spec/std/result.md#r-std-result.inspect-err).

<h3 id="Result.and"><code>pub fn and[U](self, other: Result[U, E]) -&gt; Result[U, E]</code></h3>

`other` for an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.and](spec/std/result.md#r-std-result.and).

<h3 id="Result.or"><code>pub fn or[F](self, other: Result[T, F]) -&gt; Result[T, F]</code></h3>

The value unchanged for an `.Ok`, and `other` for an `.Err`.
See [std-result.or](spec/std/result.md#r-std-result.or).

<h3 id="Result.unwrap_or_default"><code>pub fn unwrap_or_default(self) -&gt; T</code></h3>

The value of an `.Ok`, and `T::default()` for an `.Err`.
See [std-result.unwrap-or-default](spec/std/result.md#r-std-result.unwrap-or-default).

<h3 id="Result.unwrap_err"><code>pub fn unwrap_err(self) -&gt; E</code></h3>

The error of an `.Err`; an `.Ok` panics with its debug text.
See [std-result.unwrap-err](spec/std/result.md#r-std-result.unwrap-err).

<h3 id="Result.expect_err"><code>pub fn expect_err(self, message: string) -&gt; E</code></h3>

The error of an `.Err`; for an `.Ok` it panics with `message: value`.
See [std-result.expect-err](spec/std/result.md#r-std-result.expect-err).

<h3 id="Result.into_iter"><code>pub fn into_iter(self) -&gt; OptionIter[T]</code></h3>

An iterator over the value of an `.Ok`: one item, or none for an `.Err`.
See [std-result.into-iter](spec/std/result.md#r-std-result.into-iter).

<h3 id="Result.flatten"><code>pub fn flatten(self) -&gt; Result[T, E]</code></h3>

The inner result of an `.Ok`, and the error unchanged for an `.Err`.
See [std-result.flatten](spec/std/result.md#r-std-result.flatten).

<h3 id="Result.transpose"><code>pub fn transpose(self) -&gt; Result[T, E]?</code></h3>

`.Some(.Ok(value))` for `.Ok(.Some(value))`, `.None` for `.Ok(.None)`, and `.Some(.Err(error))` for `.Err(error)`.
See [std-result.transpose](spec/std/result.md#r-std-result.transpose).

Reference: [std.result](spec/std/result.md)
