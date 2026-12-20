# Module `std.option`

Methods for optional values: a `T?` that holds `.Some(value)` or `.None`.

Use an optional when a value may be absent in the normal course of things: a
lookup that finds nothing, the first item of an empty list, a field the user
left out. If the absence is a failure that the caller must understand, use a
`Result` with an error instead. These methods let you transform, combine and
unwrap optionals without writing a `match` each time. Take the value out
with `unwrap_or` or `unwrap_or_else` for a default, with `?` inside a
function that returns an optional, or with `match` when each case needs its
own code. `unwrap` and `expect` panic on `.None`, so keep them for cases
that cannot happen.

Most code needs only `map`, `and_then`, `unwrap_or` and `ok_or`.

## Examples

```hd
fn first_even(numbers: List[i32]) -> i32?:
    numbers.find(fn(n): n % 2 == 0)

assert_equal(first_even([1, 3, 4]).map(fn(n): n * 10), .Some(40))
assert_equal(first_even([1, 3]).unwrap_or(0), 0)
assert_equal(first_even([1, 3]).ok_or("no even number"), .Err("no even number"))
```

## Structs

- [`OptionIter`](https://herringtondarkholme.github.io/hd-lang/std/iter/struct.OptionIter.html): A cursor yielding an optional's payload once, if present.

Reference: [std.option](https://herringtondarkholme.github.io/hd-lang/std/option.html)
