# Module `std.testing.arbitrary`

The fact that a derived `Arbitrary` reads.

<a id="With"></a>
## `With`

```hd
pub struct With[F]:
    pub gen: fn(&mut Choices) -> F
```

The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.

<a id="With.gen"></a>
### `With.gen`

```hd
pub gen: fn(&mut Choices) -> F
```

The generator that draws the member instead of its type's `Arbitrary`.

<a id="with"></a>
## `with`

```hd
pub fn with[F, G < Fn(&mut Choices) -> F & 'static](gen: G) -> With[F]
```

Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.

Reference: [std.testing.arbitrary](https://herringtondarkholme.github.io/hd-lang/std/testing/arbitrary.html)
