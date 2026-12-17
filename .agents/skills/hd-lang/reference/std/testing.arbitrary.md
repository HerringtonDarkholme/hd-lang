# Module `std.testing.arbitrary`

The fact that a derived `Arbitrary` reads.

## Structs

- [`With`](#With): The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.

## Functions

- [`with`](#with): Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.

<a id="With"></a>
## `With`

```hd
pub struct With[F]:
    pub gen: fn(&mut Choices) -> F
```

The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.
See [std-testing.arbitrary.with.module-typed-struct.generic](../../../spec/std/testing.md#r-std-testing.arbitrary.with.module-typed-struct.generic).

<a id="With.gen"></a>
### `With.gen`

```hd
pub gen: fn(&mut Choices) -> F
```

The generator that draws the member instead of its type's `Arbitrary`.
See [std-testing.arbitrary.with.capture-free](../../../spec/std/testing.md#r-std-testing.arbitrary.with.capture-free).

<a id="with"></a>
## `with`

```hd
pub fn with[F, G < Fn(&mut Choices) -> F & 'static](gen: G) -> With[F]
```

Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.
See [std-testing.arbitrary.with.capture-free](../../../spec/std/testing.md#r-std-testing.arbitrary.with.capture-free).

Reference: [std.testing.arbitrary](spec/std/testing.md)
