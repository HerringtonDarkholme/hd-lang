# Result

Status: standard library specification draft.

This chapter defines the part of `std.result` that `lib/std` writes in
ordinary hd over the language tier. That is the inherent methods
`and_then`, `map_err`, `unwrap_or`, `unwrap_or_else`, `or_else`, `map`,
`ok`, `err`, `is_ok`, `is_err`, `as_ref`, `as_mut`, `unwrap`, and `expect` of `Result[T, E]`.

The language tier keeps what the compiler knows by name
([Result Types](../lang/04-type-system.md#result-types)):

| Item | Why it stays in the language tier |
| --- | --- |
| `Result[T, E]`, `.Ok`, and `.Err` | the prelude enum and its construction rules |
| postfix `?` on a `Result` | [Result Propagation](../lang/04-type-system.md#result-propagation), which may convert the error through `From` |
| invariance in `T` and `E` | [`types.option.invariant.result`](../lang/04-type-system.md#r-types.option.invariant.result) |
| a variant constructor as a function value | [`data.enum.fn-value.use`](../lang/08-data-and-enums.md#r-data.enum.fn-value.use), as in `map_err(ConfigError.Number)` |

> **Note.** `std.error` declares one more inherent method of
> `Result[T, E]`, for `E < Error`: `context`, which wraps an error with a
> message. See [Error Context](error.md#error-context).

## Result Methods

`std.result` gives every `Result[T, E]` these methods:

```text complete std/result/result-methods/result-and-then.hd
use std.num.{ParseNumberError}

enum ConfigError:
    Missing
    Number(error: ParseNumberError)

fn setting(settings: Map[string, string], key: string) -> Result[string, ConfigError]:
    match settings.get(&key).copied():
        .Some(text) => .Ok(text)
        .None => .Err(ConfigError.Missing)

fn number(text: string) -> Result[i32, ConfigError]:
    text.parse::[i32]().map_err(ConfigError.Number)

fn port(settings: Map[string, string]) -> i32:
    setting(settings, "port").and_then(number).unwrap_or(8080)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.and-then] `and_then` | `fn and_then[U](self, transform: fn(T) -> Result[U, E]) -> Result[U, E]` | `transform(value)` for `.Ok(value)`, and `.Err(error)` for `.Err(error)` |
| r[std-result.map-err] `map_err` | `fn map_err[F](self, transform: fn(E) -> F) -> Result[T, F]` | `.Ok(value)` for `.Ok(value)`, and `.Err(transform(error))` for `.Err(error)` |
| r[std-result.unwrap-or] `unwrap_or` | `fn unwrap_or(self, fallback: T) -> T` | `value` for `.Ok(value)`, and `fallback` for `.Err(_)` |

1. r[std-result.methods.inherent] The three are inherent methods that `std` declares on `Result[T, E]`, so every result has them without a `use`, by [`trait.own.inherent.std.no-use`](../lang/09-traits.md#r-trait.own.inherent.std.no-use).
2. r[std-result.and-then.once] `and_then` calls `transform` once for `.Ok`, and never for `.Err`.
3. r[std-result.map-err.once] `map_err` calls `transform` once for `.Err`, and never for `.Ok`.
4. r[std-result.and-then.same-error] `and_then` keeps the error type `E`, and converts no error. A `transform` whose result has another error type is an error. Error: `type-mismatch`.
5. r[std-result.methods.non-suspending] No method suspends. Each `transform` callback is a plain function type with the empty row.

```text mixed std/result/result-methods/result-and-then-error-type.hd
use std.num.{ParseNumberError}

enum ConfigError:
    Missing
    Number(error: ParseNumberError)

fn setting(settings: Map[string, string], key: string) -> Result[string, ConfigError]:
    match settings.get(&key).copied():
        .Some(text) => .Ok(text)
        .None => .Err(ConfigError.Missing)

fn parsed(text: string) -> Result[i32, ParseNumberError]:
    text.parse::[i32]()

fn port(settings: Map[string, string]) -> Result[i32, ConfigError]:
    setting(settings, "port").and_then(parsed)  # error: type-mismatch
```

> **Note.** A step with another error type is mapped first, as
> `and_then(number)` does above with `map_err`. Postfix `?` is the one
> place an error converts through `From` by itself.

> **Note.** `fallback` is an ordinary argument, so it is evaluated before
> the call, even when the result is `.Ok`.

> **Why.** Postfix `?` works only where the enclosing function or closure
> returns a `Result`. `and_then` chains two fallible steps in any
> expression, as Rust's `Result::and_then` does.

## Mapping The Value

`map` transforms the value of `.Ok`, as `map` on `T?` transforms the
value of `.Some`:

```text complete std/result/mapping-the-value/result-map.hd
use std.num.{ParseNumberError}

fn doubled(text: string) -> Result[i32, ParseNumberError]:
    text.parse::[i32]().map(fn(value: i32) -> i32: value * 2)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.map] `map` | `fn map[U](self, transform: fn(T) -> U) -> Result[U, E]` | `.Ok(transform(value))` for `.Ok(value)`, and `.Err(error)` for `.Err(error)` |

1. r[std-result.map.inherent] `map` is an inherent method that `std` declares on `Result[T, E]` as well, so it needs no `use` either.
2. r[std-result.map.once] `map` calls `transform` once for `.Ok`, and never for `.Err`.
3. r[std-result.map.non-suspending] `map` does not suspend. Its `transform` callback is a plain function type with the empty row.

> **Why.** One name, `map`, transforms the success value of every
> container: a list, an optional, and a result. `map_err` names the one
> transform of the other side.

## Variant Tests And Conversions

`std.result` also gives every `Result[T, E]` five methods that test the
variant, or turn it into a value:

```text complete std/result/variant-tests-and-conversions/result-tests-conversions.hd

fn port(text: string) -> i32?:
    text.parse::[i32]().ok()

fn invalid(text: string) -> bool:
    text.parse::[i32]().is_err()

fn configured_port(text: string) -> i32:
    text.parse::[i32]().expect("the configured port is a number")
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.ok] `ok` | `fn ok(self) -> T?` | `.Some(value)` for `.Ok(value)`, and `.None` for `.Err(_)` |
| r[std-result.err] `err` | `fn err(self) -> E?` | `.None` for `.Ok(_)`, and `.Some(error)` for `.Err(error)` |
| r[std-result.is-ok] `is_ok` | `fn is_ok(&self) -> bool` | `true` for `.Ok(_)`, and `false` for `.Err(_)` |
| r[std-result.is-err] `is_err` | `fn is_err(&self) -> bool` | `false` for `.Ok(_)`, and `true` for `.Err(_)` |
| r[std-result.expect] `expect` | `fn expect(self, message: string) -> T` for `E < Display` | `value` for `.Ok(value)`, and a panic for `.Err(error)` |

1. r[std-result.tests.inherent] The five are inherent methods that `std` declares on `Result[T, E]` as well, so they need no `use` either.
2. r[std-result.expect.bound] `expect` is available when `E < Display`, as `std` declares it in an impl with that bound. Every `Error` is `Display`, so every `Result[T, E]` with `E < Error` has it.
3. r[std-result.expect.panic] `expect` on `.Err(error)` panics with the text `message: error`: `message`, a colon and a space, then the `Display` text of `error`. Its category is `explicit-panic`. Panic: `explicit-panic`.
4. r[std-result.tests.non-suspending] None of the five suspends.

> **Note.** `message` is an ordinary argument, so it is evaluated before
> the call, even when the result is `.Ok`. The text of `error` is built on
> the panic path only.

> **Why.** `expect` shows the error beside the message, as Rust's
> `Result::expect` does, so a panic report names both what the caller
> assumed and what failed.

See also: [Option](option.md), [Error Context](error.md#error-context), [List And Optional Map](iter.md#list-and-optional-map), [Runtime Panics](../lang/06-control-flow.md#runtime-panics), [Variance](../lang/04-type-system.md#variance).

## Lazy Error Fallbacks

Lazy error fallbacks consume an error only when the result is `.Err`.

```text complete std/result/lazy-error-fallbacks/result-lazy-methods.hd
fn value_or_default(value: Result[i32, string]) -> i32:
    value.unwrap_or_else(fn(error: string) -> i32: 0)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.unwrap-or-else.value] `unwrap_or_else` | `fn unwrap_or_else[F < FnMut(E) -> T $ R, $ R](self, mut fallback: F) -> T $ R` | The payload of `.Ok`, or `fallback(error)` for `.Err(error)` |
| r[std-result.or-else.value] `or_else` | `fn or_else[E2, F < FnMut(E) -> Result[T, E2] $ R, $ R](self, mut fallback: F) -> Result[T, E2] $ R` | Keeps an `.Ok` payload, or returns `fallback(error)` for `.Err(error)` |

1. r[std-result.lazy.inherent] These inherent methods need no import and accept payloads, errors, and callbacks that are not copied.
2. r[std-result.lazy.once] Each fallback is called exactly once for `.Err`, receiving its error, and never for `.Ok`.
3. r[std-result.or-else.error-type] `or_else` may change the error type but keeps the success type.
4. r[std-result.lazy.row] `unwrap_or_else` and `or_else` propagate the fallback's requirement row without suspending.

> **Why.** These names and variant behavior follow Rust's `Result` methods.
> hd uses generic `FnMut` callbacks for mutable captures; each callback is invoked at most once.

## Unwrapping Without A Message

`unwrap` extracts a successful payload and includes an error's debug text in its standard panic message.

```text complete std/result/unwrapping-without-a-message/result-unwrap-err.hd
fn required(value: Result[i32, string]) -> i32:
    value.unwrap()
```

1. r[std-result.unwrap.value] The inherent `fn unwrap(self) -> T` returns the payload of `.Ok`, including a payload that is not copied.
2. r[std-result.unwrap.bound] `unwrap` requires `E < Debug` and does not require `Display`.
3. r[std-result.unwrap.panic] For `.Err(error)`, `unwrap` panics with category `explicit-panic` and includes `debug(error)` in its message. Panic: `explicit-panic`.

> **Note.** `expect(message)` remains the method for a caller-supplied message and an error implementing `Display`.

## Borrowed Payloads

`as_ref` lends either payload without moving the result.

```text complete std/result/borrowed-payloads/result-as-ref-copy-payloads.hd
fn positive(value: &Result[i32, string]) -> bool:
    match value.as_ref():
        .Ok(number) => *number > 0
        .Err(_) => false
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.as-ref] `as_ref` | `fn as_ref(&self) -> Result[&T, &E]` | `.Ok` of a reference to the success payload, or `.Err` of a reference to the error payload |

1. r[std-result.as-ref.in-place] `as_ref` leaves the original result in place, for payloads that are copied or not.
2. r[std-result.as-ref.borrow] The returned references borrow the receiver, following [Dependent Results](../lang/13-values-and-references.md#dependent-results).

> **Why.** The method follows Rust's `Result::as_ref` and the existing optional borrowing method, [Option `as_ref`](option.md#borrowed-payloads).

## Writable Payloads

`as_mut` lends either payload for writing without moving the result.

```text complete std/result/borrowed-payloads/result-as-mut-copy-payloads.hd
fn increment(value: &mut Result[i32, i32]):
    match value.as_mut():
        .Ok(number) => *number += 1
        .Err(error) => *error += 1
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.as-mut] `as_mut` | `fn as_mut(&mut self) -> Result[&mut T, &mut E]` | `.Ok` of a writable reference to the success payload, or `.Err` of a writable reference to the error payload |

1. r[std-result.as-mut.in-place] `as_mut` leaves the original result in place, for payloads that are copied or not.
2. r[std-result.as-mut.borrow] The returned writable references borrow the receiver, following [Dependent Results](../lang/13-values-and-references.md#dependent-results).

> **Why.** The method follows Rust's `Result::as_mut` and the existing optional borrowing method, [Option `as_mut`](option.md#borrowed-payloads).

## Predicates, Mapping And Inspection

These methods test or map a payload, observe it, or give a fallback, as
Rust's `Result` methods of the same names do:

```text complete std/result/predicates-mapping-and-inspection/result-mapped-methods.hd
fn width(text: Result[string, string]) -> usize:
    text.map_or_else(fn(error: string) -> usize: error.len(), fn(value: string) -> usize: value.len())
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.is-ok-and] `is_ok_and` | `fn is_ok_and[F < FnMut(T) -> bool $ R, $ R](self, mut predicate: F) -> bool $ R` | `predicate(value)` for `.Ok(value)`, and `false` for `.Err(_)` |
| r[std-result.is-err-and] `is_err_and` | `fn is_err_and[F < FnMut(E) -> bool $ R, $ R](self, mut predicate: F) -> bool $ R` | `false` for `.Ok(_)`, and `predicate(error)` for `.Err(error)` |
| r[std-result.map-or] `map_or` | `fn map_or[U, F < FnMut(T) -> U $ R, $ R](self, fallback: U, mut transform: F) -> U $ R` | `transform(value)` for `.Ok(value)`, and `fallback` for `.Err(_)` |
| r[std-result.map-or-else] `map_or_else` | `fn map_or_else[U, D < FnMut(E) -> U $ R, F < FnMut(T) -> U $ R, $ R](self, mut fallback: D, mut transform: F) -> U $ R` | `transform(value)` for `.Ok(value)`, and `fallback(error)` for `.Err(error)` |
| r[std-result.inspect] `inspect` | `fn inspect[F < FnMut(&T) -> void $ R, $ R](self, mut observe: F) -> Result[T, E] $ R` | the result itself, after `observe(&value)` for `.Ok(value)` |
| r[std-result.inspect-err] `inspect_err` | `fn inspect_err[F < FnMut(&E) -> void $ R, $ R](self, mut observe: F) -> Result[T, E] $ R` | the result itself, after `observe(&error)` for `.Err(error)` |
| r[std-result.unwrap-or-default] `unwrap_or_default` | `fn unwrap_or_default(self) -> T` for `T < Default` | `value` for `.Ok(value)`, and `T::default()` for `.Err(_)` |
| r[std-result.into-iter] `into_iter` | `fn into_iter(self) -> OptionIter[T]` | an iterator that yields `value` once for `.Ok(value)`, and nothing for `.Err(_)` |

1. r[std-result.mapped.inherent] All eight are inherent methods that `std` declares on `Result[T, E]`, so they need no `use`. Each but `unwrap_or_default` and `into_iter` accepts payloads that are not copied.
2. r[std-result.mapped.once] Each callback is called at most once, and only for the variant its row names.
3. r[std-result.mapped.row] None of these eight `Result` methods suspends. Each propagates the requirement row of its callbacks.
4. r[std-result.into-iter.by-value] `into_iter` takes the result by value and yields the value itself, as Rust's `into_iter` and [Option's iterator](iter.md#r-std-iter.option.iterable-cursor) do.

## Unwrapping The Error

`unwrap_err` and `expect_err` return the error of an `.Err`, and panic for
an `.Ok`:

```text complete std/result/unwrapping-the-error/result-error-unwrap.hd
fn failure(attempt: Result[i32, string]) -> string:
    attempt.expect_err("the attempt should fail")
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.unwrap-err] `unwrap_err` | `fn unwrap_err(self) -> E` for `T < Debug` | `error` for `.Err(error)`, and a panic for `.Ok(_)` |
| r[std-result.expect-err] `expect_err` | `fn expect_err(self, message: string) -> E` for `T < Display` | `error` for `.Err(error)`, and a panic for `.Ok(_)` |

1. r[std-result.unwrap-err.panic] For `.Ok(value)`, `unwrap_err` panics with message ``called `Result::unwrap_err()` on an `Ok` value: `` followed by `debug(&value)`. Panic: `explicit-panic`.
2. r[std-result.expect-err.panic] For `.Ok(value)`, `expect_err` panics with the text `message: value`, as [`expect`](#r-std-result.expect.panic) does for an error. Panic: `explicit-panic`.
3. r[std-result.expect-err.bound] `expect_err` requires `T < Display`, as `expect` requires `E < Display`; Rust requires `Debug` for both.

## Combining Results

These methods combine two results, or reshape a nested one:

```text complete std/result/combining-results/result-combine.hd
fn both(first: Result[i32, string], second: Result[i32, string]) -> Result[i32, string]:
    first.and(second)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-result.and] `and` | `fn and[U](self, other: Result[U, E]) -> Result[U, E]` | `other` for `.Ok(_)`, and `.Err(error)` for `.Err(error)` |
| r[std-result.or] `or` | `fn or[F](self, other: Result[T, F]) -> Result[T, F]` | `.Ok(value)` for `.Ok(value)`, and `other` for `.Err(_)` |
| r[std-result.flatten] `flatten` | `fn flatten(self) -> Result[T, E]` on `Result[Result[T, E], E]` | the inner result for `.Ok(inner)`, and `.Err(error)` for `.Err(error)` |
| r[std-result.transpose] `transpose` | `fn transpose(self) -> Result[T, E]?` on `Result[T?, E]` | `.Some(.Ok(value))` for `.Ok(.Some(value))`, `.None` for `.Ok(.None)`, and `.Some(.Err(error))` for `.Err(error)` |

1. r[std-result.combine.inherent] All four are inherent methods that `std` declares on the result type in the table, so they need no `use`.
2. r[std-result.combine.eager] `other` is an ordinary argument, evaluated before the call whichever variant the result holds.
3. r[std-result.or.error-type] `or` may change the error type, and keeps the success type.
