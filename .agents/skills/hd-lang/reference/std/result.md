# Module `std.result`

Handle a success value or an error with `Result[T, E]`.

## Returning a result

Use a `Result` when the caller should handle a failure, such as a file
read, a parse or a network request. Return `.Ok(value)` on success or
`.Err(error)` on failure. Declare error types with `@error`.

Inside a function that returns a `Result`, use `?` to propagate an
error and continue with the value on success.

## Working with a result

You can convert between a `Result` and an optional value, or work with
either side without writing a `match`.

| Goal | Use |
|---|---|
| Transform the success value | [`Result.map`] |
| Transform the error | [`Result.map_err`] |
| Take the value or use a default | [`Result.unwrap_or`] |
| Add a message to an error in a script | [`Result.context`] |

[`Result.unwrap`] and [`Result.expect`] panic on `.Err`. Reserve them
for tests and operations that cannot fail.

## Examples

```hd
fn parse_port(text: string) -> Result[i32, string]:
    number := text.parse::[i32]().map_err(fn(e): "not a number")?
    if number < 1 || number > 65535:
        return .Err("out of range")
    .Ok(number)

assert_equal(parse_port("8080"), .Ok(8080))
assert_equal(parse_port("x"), .Err("not a number"))
assert_equal(parse_port("0"), .Err("out of range"))
```

<a id="Result"></a>
## `Result`

```hd
impl[T, E] Result[T, E]
```

<h3 id="Result.map"><code>pub fn map[U](self, transform: fn(T) -&gt; U) -&gt; Result[U, E]</code></h3>

Applies `transform` to the value of an `.Ok`, and leaves an `.Err` as it
is.

Use it to change a successful value while the error passes through.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(good().map(fn(n): n * 10), .Ok(20))
assert_equal(bad().map(fn(n): n * 10), .Err("bad"))
```

<h3 id="Result.map_err"><code>pub fn map_err[F](self, transform: fn(E) -&gt; F) -&gt; Result[T, F]</code></h3>

Applies `transform` to the error of an `.Err`, and leaves an `.Ok` as it
is.

Use it to convert an error into the type your function returns, or to
add detail. With `@from` on an `@error` enum, `?` does this for you.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(bad().map_err(fn(e): e.len()), .Err(3))
assert_equal(good().map_err(fn(e): e.len()), .Ok(2))
```

<h3 id="Result.and_then"><code>pub fn and_then[U](self, transform: fn(T) -&gt; Result[U, E]) -&gt; Result[U, E]</code></h3>

Calls `transform` on the value of an `.Ok`, which itself returns a
`Result`, and returns that.

Use it to chain steps that can each fail. The first error stops the
chain.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

fn halve(n: i32) -> Result[i32, string]:
    if n % 2 == 0: .Ok(n / 2) else: .Err("odd")

assert_equal(good().and_then(halve), .Ok(1))
assert_equal(bad().and_then(halve), .Err("bad"))
```

<h3 id="Result.ok"><code>pub fn ok(self) -&gt; T?</code></h3>

Turns the `Result` into an optional of the value, discarding any error.

Use it when you only care whether there is a value.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(good().ok(), .Some(2))
assert_equal(bad().ok(), .None)
```

<h3 id="Result.err"><code>pub fn err(self) -&gt; E?</code></h3>

Turns the `Result` into an optional of the error, discarding any value.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(bad().err(), .Some("bad"))
assert_equal(good().err(), .None)
```

<h3 id="Result.as_ref"><code>pub fn as_ref(&amp;self) -&gt; Result[&amp;T, &amp;E]</code></h3>

Returns a `Result` of references, so you can look inside without moving
the value out.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

result := good()
assert_equal(result.as_ref().map(fn(n): *n + 1), .Ok(3))
assert(result.is_ok())
```

<h3 id="Result.as_mut"><code>pub fn as_mut(&amp;mut self) -&gt; Result[&amp;mut T, &amp;mut E]</code></h3>

Returns a `Result` of writable references, to change the value or error
in place.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

let mut result = good()
match result.as_mut():
    .Ok(value) => *value += 1
    .Err(_) => pass
assert_equal(result, .Ok(3))
```

<h3 id="Result.is_ok"><code>pub fn is_ok(&amp;self) -&gt; bool</code></h3>

Tells whether the result is an `.Ok`.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert(good().is_ok())
assert(!bad().is_ok())
```

<h3 id="Result.is_err"><code>pub fn is_err(&amp;self) -&gt; bool</code></h3>

Tells whether the result is an `.Err`.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

assert(bad().is_err())
```

<h3 id="Result.unwrap_or"><code>pub fn unwrap_or(self, fallback: T) -&gt; T</code></h3>

Returns the value of an `.Ok`, or `fallback` for an `.Err`.

The error is dropped. The fallback is computed even when unused; use
[`Result.unwrap_or_else`] when it is costly.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(good().unwrap_or(0), 2)
assert_equal(bad().unwrap_or(0), 0)
```

`impl[T, E < Display] Result[T, E]`

<h3 id="Result.expect"><code>pub fn expect(self, message: string) -&gt; T</code></h3>

Returns the value of an `.Ok`, and panics with `message` and the error
for an `.Err`.

Use it only where failure would be a bug, and say why in the message.

#### Panics

Panics when the result is an `.Err`.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

assert_equal(good().expect("always ok"), 2)
```

<h3 id="Result.unwrap_or_else"><code>pub fn unwrap_or_else[F &lt; FnMut(E) -&gt; T $ R, $ R](self, mut fallback: F) -&gt; T $ R</code></h3>

Returns the value of an `.Ok`, or computes one from the error for an
`.Err`.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(bad().unwrap_or_else(fn(e): i32(e.len())), 3)
```

<h3 id="Result.or_else"><code>pub fn or_else[E2, F &lt; FnMut(E) -&gt; Result[T, E2] $ R, $ R](
    self,
    mut fallback: F,
) -&gt; Result[T, E2] $ R</code></h3>

Keeps an `.Ok`, or replaces an `.Err` through `fallback`.

`impl[T, E < Debug] Result[T, E]`

<h3 id="Result.unwrap"><code>pub fn unwrap(self) -&gt; T</code></h3>

Returns the value of an `.Ok`, and panics for an `.Err`.

Prefer `?`, [`Result.unwrap_or`] or `match`. Use `unwrap` in tests and where
failure cannot happen.

#### Panics

Panics when the result is an `.Err`.

#### Panics

The panic message shows the error, so it must implement `Debug`.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

assert_equal(good().unwrap(), 2)
```

`impl[T, E < Error & 'static] Result[T, E]`

<h3 id="Result.context"><code>pub fn context(self, message: string) -&gt; Result[T, *dyn Error]</code></h3>

Turns any error into one with `message` that keeps the original as its
source.

Use it in a script or `main` that only reports and stops. The report
shows the message, then the cause.

#### Examples

```hd
result := "x".parse::[i32]().context("could not read the port")
assert_equal(result.is_err(), true)
assert_equal(result.err().unwrap().to_string(), "could not read the port")
```

<h3 id="Result.is_ok_and"><code>pub fn is_ok_and[F &lt; FnMut(T) -&gt; bool $ R, $ R](self, mut predicate: F) -&gt; bool $ R</code></h3>

Tells whether the result is an `.Ok` whose value `predicate` accepts.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert(good().is_ok_and(fn(n): n > 1))
assert(!bad().is_ok_and(fn(n): n > 1))
```

<h3 id="Result.is_err_and"><code>pub fn is_err_and[F &lt; FnMut(E) -&gt; bool $ R, $ R](self, mut predicate: F) -&gt; bool $ R</code></h3>

Tells whether the result is an `.Err` whose error `predicate` accepts.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

assert(bad().is_err_and(fn(e): e == "bad"))
```

<h3 id="Result.map_or"><code>pub fn map_or[U, F &lt; FnMut(T) -&gt; U $ R, $ R](self, fallback: U, mut transform: F) -&gt; U $ R</code></h3>

Applies `transform` to the value of an `.Ok`, or returns `fallback` for
an `.Err`.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(good().map_or(0, fn(n): n * 2), 4)
assert_equal(bad().map_or(0, fn(n): n * 2), 0)
```

<h3 id="Result.map_or_else"><code>pub fn map_or_else[U, D &lt; FnMut(E) -&gt; U $ R, F &lt; FnMut(T) -&gt; U $ R, $ R](
    self,
    mut fallback: D,
    mut transform: F,
) -&gt; U $ R</code></h3>

`transform(value)` for an `.Ok`, and `fallback(error)` for an `.Err`.

<h3 id="Result.inspect"><code>pub fn inspect[F &lt; FnMut(&amp;T) -&gt; void $ R, $ R](self, mut observe: F) -&gt; Result[T, E] $ R</code></h3>

Calls `observe` with a reference to the value of an `.Ok`, then returns
the result.

Use it to log a value in the middle of a chain.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

let mut seen = 0
result := good().inspect(fn(n): seen = *n)
assert_equal(result, .Ok(2))
assert_equal(seen, 2)
```

<h3 id="Result.inspect_err"><code>pub fn inspect_err[F &lt; FnMut(&amp;E) -&gt; void $ R, $ R](self, mut observe: F) -&gt; Result[T, E] $ R</code></h3>

Calls `observe` with a reference to the error of an `.Err`, then returns
the result.

Use it to log a failure and still pass it on.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

let mut seen = ""
result := bad().inspect_err(fn(e): seen = e.clone())
assert_equal(result, .Err("bad"))
assert_equal(seen, "bad")
```

<h3 id="Result.and"><code>pub fn and[U](self, other: Result[U, E]) -&gt; Result[U, E]</code></h3>

Returns `other` when the result is an `.Ok`, and the error when it is an
`.Err`.

#### Examples

```hd
fn good() -> Result[i32, string]:
    .Ok(2)

let next: Result[string, string] = .Ok("next")
assert_equal(good().and(next), .Ok("next"))
```

<h3 id="Result.or"><code>pub fn or[F](self, other: Result[T, F]) -&gt; Result[T, F]</code></h3>

The value unchanged for an `.Ok`, and `other` for an `.Err`.

`impl[T < Default, E] Result[T, E]`

<h3 id="Result.unwrap_or_default"><code>pub fn unwrap_or_default(self) -&gt; T</code></h3>

Returns the value of an `.Ok`, or the type's default for an `.Err`.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(bad().unwrap_or_default(), 0)
```

`impl[T < Debug, E] Result[T, E]`

<h3 id="Result.unwrap_err"><code>pub fn unwrap_err(self) -&gt; E</code></h3>

Returns the error of an `.Err`, and panics for an `.Ok`.

Use it in tests that expect a failure.

#### Panics

Panics when the result is an `.Ok`.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(bad().unwrap_err(), "bad")
```

`impl[T < Display, E] Result[T, E]`

<h3 id="Result.expect_err"><code>pub fn expect_err(self, message: string) -&gt; E</code></h3>

Returns the error of an `.Err`, and panics with `message` for an `.Ok`.

#### Panics

Panics when the result is an `.Ok`.

#### Examples

```hd
fn bad() -> Result[i32, string]:
    .Err("bad")

assert_equal(bad().expect_err("should fail"), "bad")
```

<h3 id="Result.into_iter"><code>pub fn into_iter(self) -&gt; OptionIter[T]</code></h3>

An iterator over the value of an `.Ok`: one item, or none for an `.Err`.

`impl[T, E] Result[Result[T, E], E]`

<h3 id="Result.flatten"><code>pub fn flatten(self) -&gt; Result[T, E]</code></h3>

Removes one level of nesting: `.Ok(.Ok(x))` becomes `.Ok(x)`, and an
error at either level is the error.

#### Examples

```hd
let nested: Result[Result[i32, string], string] = .Ok(.Ok(1))
assert_equal(nested.flatten(), .Ok(1))
```

`impl[T, E] Result[T?, E]`

<h3 id="Result.transpose"><code>pub fn transpose(self) -&gt; Result[T, E]?</code></h3>

Swaps the layers of a `Result` of an optional into an optional `Result`.

#### Errors

`.Ok(.Some(x))` becomes `.Some(.Ok(x))`, `.Ok(.None)` becomes `.None`,
and `.Err(e)` becomes `.Some(.Err(e))`.

#### Examples

```hd
let found: Result[i32?, string] = .Ok(.Some(1))
assert_equal(found.transpose(), .Some(.Ok(1)))
```

Reference: [std.result](https://herringtondarkholme.github.io/hd-lang/std/result.html)
