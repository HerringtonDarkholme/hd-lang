# Module `std.convert`

Converting one type to another: [`From`] for conversions that always work,
[`TryFrom`] for those that can fail.

Implement `From[T]` for your type when every `T` has a natural `Self`. Then
`Self::from(value)` builds it, and the `?` operator uses it to turn one
error type into another in a function that returns `Result`. Implement
`TryFrom[T]` when some inputs do not fit, such as a number out of range. It
returns a `Result`. The standard library provides `TryFrom` between all
integer types and from `u32` to `char`.

Most programs use `TryFrom` for narrowing numbers, and `From` to convert
errors for `?`.

## Examples

```hd
use std.convert.TryFrom

assert_equal(u8::try_from(200i32).unwrap(), 200u8)
assert(u8::try_from(300i32).is_err())
assert(u8::try_from(-1i32).is_err())
```

<a id="CharTryFromError"></a>
## `CharTryFromError`

```hd
@error("converted integer out of range for char")
pub struct CharTryFromError
```

The error of `char::try_from(u32)`: the number is not a Unicode scalar value.

Surrogates (0xD800 to 0xDFFF) and values above 0x10FFFF are rejected.


<a id="From"></a>
## `From`

```hd
pub trait From[T]:
    fn from(value: T) -> Self
```

A conversion from a `T` that always succeeds.

`Self::from(value)` builds the result. The `?` operator calls it to convert
an error into the function's error type, with no import needed. Use
[`TryFrom`] when a value can be unrepresentable.

### Examples

```hd
use std.convert.From

struct ParseFailed:
    reason: string

impl From[string] for ParseFailed:
    fn from(reason: string) -> ParseFailed:
        ParseFailed { reason: reason }

fn read(text: string) -> Result[i32, ParseFailed]:
    if text == "":
        return .Err(ParseFailed::from("empty"))
    .Ok(i32(text.len()))

let failure = read("")
assert_equal(failure.err().unwrap().reason, "empty")
```

<h3 id="From.from"><code>fn from(value: T) -&gt; Self</code></h3>

<a id="TryFrom"></a>
## `TryFrom`

```hd
pub trait TryFrom[T]:
    type Error
    fn try_from(value: T) -> Result[Self, Self::Error]
```

A conversion from a `T` that fails when the value cannot be represented.

`Self::try_from(value)` returns `Result[Self, Self::Error]`. Integer
conversions fail with [`TryFromIntError`] when the number is out of range, and
`char::try_from(u32)` fails with [`CharTryFromError`] when the number is not a
Unicode scalar value. Use it instead of `T(x)` when the input is not known
to fit.

### Errors

Returns the implementor's `Error` when the value does not fit.

### Examples

```hd
use std.convert.TryFrom

assert_equal(i8::try_from(100i64).unwrap(), 100i8)
assert(i8::try_from(200i64).is_err())
assert_equal(char::try_from(65u32).unwrap(), 'A')
assert(char::try_from(u32(0xD800)).is_err())
```

<h3 id="TryFrom.Error"><code>type Error</code></h3>

<h3 id="TryFrom.try_from"><code>fn try_from(value: T) -&gt; Result[Self, Self::Error]</code></h3>

Reference: [std.convert](https://herringtondarkholme.github.io/hd-lang/std/convert.html)
