# Module `std.cmp`

Comparison: `PartialOrd`, `Ord` and `Ordering`, with `Eq` from `std.core`.

<a id="Reverse"></a>
## `Reverse`

```hd
pub struct Reverse[T]:
    pub value: T
```

A wrapper whose order is the wrapped value's order reversed.

<a id="Reverse.value"></a>
### `Reverse.value`

```hd
pub value: T
```

The wrapped value.

<a id="Id"></a>
## `Id`

```hd
pub struct Id[T]:
    pub target: *T
```

A reference compared and hashed by the place it refers to, not by the value there, so a map keyed by `Id[T]` keys by identity.

<a id="Id.target"></a>
### `Id.target`

```hd
pub target: *T
```

The reference.

<a id="DeepVisits"></a>
## `DeepVisits`

```hd
pub struct DeepVisits:
    # private fields omitted
```

The pairs of references a `deep_equal` call is comparing; a pair met again counts as equal, which ends a walk around a cycle.

<a id="Ordering"></a>
## `Ordering`

```hd
pub enum Ordering:
    Less
    Equal
    Greater
```

How two values order: `Less`, `Equal`, or `Greater`.

`impl Ordering`

<h3 id="Ordering.then"><code>pub fn then(self, other: Ordering) -&gt; Ordering</code></h3>

`self` unless it is `.Equal`, and `other` for `.Equal`: chains the keys of a comparator.

<a id="PartialOrd"></a>
## `PartialOrd`

```hd
pub trait PartialOrd < Eq:
    fn partial_cmp(&self, other: &Self) -> Ordering?
```

Partial ordering: `partial_cmp` answers `.None` when the two values are unordered, as NaN is.

<a id="Ord"></a>
## `Ord`

```hd
pub trait Ord < PartialOrd:
    fn cmp(&self, other: &Self) -> Ordering
```

Total ordering: `cmp` always answers, and agrees with the type's `PartialOrd`.

<a id="DeepEq"></a>
## `DeepEq`

```hd
pub trait DeepEq:
    fn deep_eq(&self, other: &Self, visits: &mut DeepVisits) -> bool
```

Values that `deep_equal` compares member by member, through references, ending on cycles; `@derive(DeepEq)` writes it.

<a id="min"></a>
## `min`

```hd
pub fn min[T < Ord](a: T, b: T) -> T
```

The smaller of the two; the first on a tie.

<a id="max"></a>
## `max`

```hd
pub fn max[T < Ord](a: T, b: T) -> T
```

The larger of the two; the second on a tie.

<a id="clamp"></a>
## `clamp`

```hd
pub fn clamp[T < Ord](value: T, low: T, high: T) -> T
```

`value` held between `low` and `high`.

<a id="deep_equal"></a>
## `deep_equal`

```hd
pub fn deep_equal[T < DeepEq](left: T, right: T) -> bool
```

Whether `left` and `right` are equal member by member, through references; a pair of references met again while comparing counts as equal, so a comparison of cyclic structures ends.

## Traits

- [`Eq`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Eq): The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.

Reference: [std.cmp](https://herringtondarkholme.github.io/hd-lang/std/cmp.html)
