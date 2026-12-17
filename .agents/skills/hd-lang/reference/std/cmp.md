# Module `std.cmp`

Comparison: `PartialOrd`, `Ord` and `Ordering`, with `Eq` from `std.core`.

## Structs

- [`Reverse`](#Reverse): A wrapper whose order is the wrapped value's order reversed.
- [`Id`](#Id): A reference compared and hashed by the place it refers to, not by the value there, so a map keyed by `Id[T]` keys by identity.
- [`DeepVisits`](#DeepVisits): The pairs of references a `deep_equal` call is comparing; a pair met again counts as equal, which ends a walk around a cycle.

## Enums

- [`Ordering`](#Ordering): How two values order: `Less`, `Equal`, or `Greater`.

## Traits

- [`PartialOrd`](#PartialOrd): Partial ordering: `partial_cmp` answers `.None` when the two values are unordered, as NaN is.
- [`Ord`](#Ord): Total ordering: `cmp` always answers, and agrees with the type's `PartialOrd`.
- [`DeepEq`](#DeepEq): Values that `deep_equal` compares member by member, through references, ending on cycles; `@derive(DeepEq)` writes it.
- [`Eq`](spec/std/cmp.md): The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.

## Functions

- [`min`](#min): The smaller of the two; the first on a tie.
- [`max`](#max): The larger of the two; the second on a tie.
- [`clamp`](#clamp): `value` held between `low` and `high`.
- [`deep_equal`](#deep_equal): Whether `left` and `right` are equal member by member, through references; a pair of references met again while comparing counts as equal, so a comparison of cyclic structures ends.

<a id="Ordering"></a>
## `Ordering`

```hd
pub enum Ordering:
    Less
    Equal
    Greater
```

How two values order: `Less`, `Equal`, or `Greater`.
See [trait.cmp.ordering](spec/lang/09-traits.md#r-trait.cmp.ordering).

<a id="Ordering.then"></a>
### `Ordering.then`

```hd
pub fn then(self, other: Ordering) -> Ordering
```

`self` unless it is `.Equal`, and `other` for `.Equal`: chains the keys of a comparator.
See [std-cmp.ordering.then.result](spec/std/cmp.md#r-std-cmp.ordering.then.result).

<a id="PartialOrd"></a>
## `PartialOrd`

```hd
pub trait PartialOrd < Eq:
    fn partial_cmp(&self, other: &Self) -> Ordering?
```

Partial ordering: `partial_cmp` answers `.None` when the two values are unordered, as NaN is.
See [trait.cmp.partial-ordering](spec/lang/09-traits.md#r-trait.cmp.partial-ordering).

<a id="Ord"></a>
## `Ord`

```hd
pub trait Ord < PartialOrd:
    fn cmp(&self, other: &Self) -> Ordering
```

Total ordering: `cmp` always answers, and agrees with the type's `PartialOrd`.
See [trait.cmp.total-ordering](spec/lang/09-traits.md#r-trait.cmp.total-ordering).

<a id="min"></a>
## `min`

```hd
pub fn min[T < Ord](a: T, b: T) -> T
```

The smaller of the two; the first on a tie.
See [std-cmp.min-max.decl](spec/std/cmp.md#r-std-cmp.min-max.decl).

<a id="max"></a>
## `max`

```hd
pub fn max[T < Ord](a: T, b: T) -> T
```

The larger of the two; the second on a tie.
See [std-cmp.min-max.decl](spec/std/cmp.md#r-std-cmp.min-max.decl).

<a id="clamp"></a>
## `clamp`

```hd
pub fn clamp[T < Ord](value: T, low: T, high: T) -> T
```

`value` held between `low` and `high`.
See [std-cmp.clamp.decl](spec/std/cmp.md#r-std-cmp.clamp.decl).

<a id="Reverse"></a>
## `Reverse`

```hd
pub struct Reverse[T]:
    pub value: T
```

A wrapper whose order is the wrapped value's order reversed.
See [std-cmp.reverse.decl-struct](spec/std/cmp.md#r-std-cmp.reverse.decl-struct).

<a id="Reverse.value"></a>
### `Reverse.value`

```hd
pub value: T
```

The wrapped value.
See [std-cmp.reverse.decl-struct](spec/std/cmp.md#r-std-cmp.reverse.decl-struct).

<a id="Id"></a>
## `Id`

```hd
pub struct Id[T]:
    pub target: *T
```

A reference compared and hashed by the place it refers to, not by the value there, so a map keyed by `Id[T]` keys by identity.
See [std-cmp.id.decl](spec/std/cmp.md#r-std-cmp.id.decl).

<a id="Id.target"></a>
### `Id.target`

```hd
pub target: *T
```

The reference.
See [std-cmp.id.decl](spec/std/cmp.md#r-std-cmp.id.decl).

<a id="DeepVisits"></a>
## `DeepVisits`

```hd
pub struct DeepVisits:
    # private fields omitted
```

The pairs of references a `deep_equal` call is comparing; a pair met again counts as equal, which ends a walk around a cycle.
See [std-cmp.deep-equal.visits-ref](spec/std/cmp.md#r-std-cmp.deep-equal.visits-ref).

<a id="DeepEq"></a>
## `DeepEq`

```hd
pub trait DeepEq:
    fn deep_eq(&self, other: &Self, visits: &mut DeepVisits) -> bool
```

Values that `deep_equal` compares member by member, through references, ending on cycles; `@derive(DeepEq)` writes it.
See [std-cmp.deep-equal.trait-ref](spec/std/cmp.md#r-std-cmp.deep-equal.trait-ref).

<a id="deep_equal"></a>
## `deep_equal`

```hd
pub fn deep_equal[T < DeepEq](left: T, right: T) -> bool
```

Whether `left` and `right` are equal member by member, through references; a pair of references met again while comparing counts as equal, so a comparison of cyclic structures ends.
See [std-cmp.deep-equal.decl](spec/std/cmp.md#r-std-cmp.deep-equal.decl).

Reference: [std.cmp](spec/std/cmp.md)
