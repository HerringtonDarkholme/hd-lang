# Module `std.testing.arbitrary`

The fact that a derived `Arbitrary` reads.

<a id="With"></a>
## `With`

```hd
pub struct With[F]:
    pub gen: fn(&mut Choices) -> F
```

The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.

**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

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

### Examples

```hd
use std.testing.{Arbitrary, Choices, assert, it_prop}
use std.testing.arbitrary

fn small(c: &mut Choices) -> i32:
    c.int(0..10)

@derive(Arbitrary, Clone, Debug)
struct Grid:
    @arbitrary.with(small)
    width: i32
    height: i16

tests:
    it_prop("a width comes from small", prop=fn!(grid: Grid):
        assert(grid.width >= 0 && grid.width < 10)
    )
```

Reference: [std.testing.arbitrary](https://herringtondarkholme.github.io/hd-lang/std/testing/arbitrary.html)
