# Module `std.collections.set`

`Set`, a set of distinct elements in its map's deterministic order.

## Structs

- [`Set`](#Set): A set holds distinct elements, in the order they were inserted.
- [`SetIter`](#SetIter): The cursor of a borrowed set: its elements in the set's order.
- [`SetIntoIter`](#SetIntoIter): The consuming cursor of a set: its elements in the set's order.
- [`Union`](#Union): The lazy union of two borrowed sets.
- [`Intersection`](#Intersection): The lazy intersection of two borrowed sets.
- [`Difference`](#Difference): The lazy difference of two borrowed sets.
- [`SymmetricDifference`](#SymmetricDifference): The lazy symmetric difference of two borrowed sets.
- [`SetDrain`](#SetDrain): A borrowed cursor over all elements removed by `Set.drain`.

<a id="Set"></a>
## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A set holds distinct elements, in the order they were inserted.
See [std-collections.set.operation-surface.parity](../../../spec/std/collections.md#r-std-collections.set.operation-surface.parity).

<a id="Set.new"></a>
### `Set.new`

```hd
pub fn new() -> Set[T]
```

Returns an empty set.
See [std-collections.set.distinct](../../../spec/std/collections.md#r-std-collections.set.distinct).

<a id="Set.with_capacity"></a>
### `Set.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Set[T]
```

Returns an empty set with room for at least `capacity` distinct elements.
See [std-collections.set.with-capacity](../../../spec/std/collections.md#r-std-collections.set.with-capacity).

<a id="Set.reserve"></a>
### `Set.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for `additional` distinct elements without changing this set.
See [std-collections.set.reserve](../../../spec/std/collections.md#r-std-collections.set.reserve).

<a id="Set.capacity"></a>
### `Set.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of elements this storage can hold before growing.
See [std-collections.set.capacity](../../../spec/std/collections.md#r-std-collections.set.capacity).

<a id="Set.clear"></a>
### `Set.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every element, leaving other copies unchanged.
See [std-collections.set.clear.value](../../../spec/std/collections.md#r-std-collections.set.clear.value).

<a id="Set.retain"></a>
### `Set.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements selected by `keep`, in their existing order.
See [std-collections.set.retain.ordered](../../../spec/std/collections.md#r-std-collections.set.retain.ordered).

<a id="Set.extend"></a>
### `Set.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every element of `other`, in iteration order, ignoring duplicates.
See [std-collections.set.extend.iterable](../../../spec/std/collections.md#r-std-collections.set.extend.iterable).

<a id="Set.drain"></a>
### `Set.drain`

```hd
pub fn drain['a](&'a mut self) -> SetDrain[T, 'a]
```

Empties this set and yields its elements while borrowing it mutably.
See [std-collections.set.drain.borrowed](../../../spec/std/collections.md#r-std-collections.set.drain.borrowed).

<a id="Set.iter"></a>
### `Set.iter`

```hd
pub fn iter['a](&'a self) -> SetIter[T, 'a]
```

A cursor that borrows the set and yields its elements in the set's order.
See [std-collections.set.iter.borrow-refs](../../../spec/std/collections.md#r-std-collections.set.iter.borrow-refs).

<a id="Set.difference"></a>
### `Set.difference`

```hd
pub fn difference['a](&'a self, other: &'a Set[T]) -> Difference[T, 'a]
```

A lazy cursor over the elements in this set but not `other`; it borrows both.
See [std-collections.set.difference.borrows](../../../spec/std/collections.md#r-std-collections.set.difference.borrows).

<a id="Set.symmetric_difference"></a>
### `Set.symmetric_difference`

```hd
pub fn symmetric_difference['a](&'a self, other: &'a Set[T]) -> SymmetricDifference[T, 'a]
```

A lazy cursor over the elements belonging to exactly one of the sets; it borrows both.
See [std-collections.set.symmetric-difference.borrows](../../../spec/std/collections.md#r-std-collections.set.symmetric-difference.borrows).

<a id="Set.is_subset"></a>
### `Set.is_subset`

```hd
pub fn is_subset(&self, other: &Set[T]) -> bool
```

True when every element of this set belongs to `other`.
See [std-collections.set.relation.subset](../../../spec/std/collections.md#r-std-collections.set.relation.subset).

<a id="Set.is_superset"></a>
### `Set.is_superset`

```hd
pub fn is_superset(&self, other: &Set[T]) -> bool
```

True when every element of `other` belongs to this set.
See [std-collections.set.relation.superset](../../../spec/std/collections.md#r-std-collections.set.relation.superset).

<a id="Set.is_disjoint"></a>
### `Set.is_disjoint`

```hd
pub fn is_disjoint(&self, other: &Set[T]) -> bool
```

True when the two sets have no common element.
See [std-collections.set.relation.disjoint](../../../spec/std/collections.md#r-std-collections.set.relation.disjoint).

<a id="Set.union"></a>
### `Set.union`

```hd
pub fn union['a](&'a self, other: &'a Set[T]) -> Union[T, 'a]
```

A lazy cursor over the distinct elements in either set; it borrows both.
See [std-collections.set.union.value](../../../spec/std/collections.md#r-std-collections.set.union.value).

<a id="Set.intersection"></a>
### `Set.intersection`

```hd
pub fn intersection['a](&'a self, other: &'a Set[T]) -> Intersection[T, 'a]
```

A lazy cursor over the elements common to both sets; it borrows both.
See [std-collections.set.intersection.value](../../../spec/std/collections.md#r-std-collections.set.intersection.value).

<a id="Set.len"></a>
### `Set.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements.
See [std-collections.set.len](../../../spec/std/collections.md#r-std-collections.set.len).

<a id="Set.is_empty"></a>
### `Set.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the set has no elements.
See [std-collections.set.len](../../../spec/std/collections.md#r-std-collections.set.len).

<a id="Set.contains"></a>
### `Set.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

True exactly when the set has an element equal to `value`.
See [std-collections.set.contains-borrowed](../../../spec/std/collections.md#r-std-collections.set.contains-borrowed).

<a id="Set.insert"></a>
### `Set.insert`

```hd
pub fn insert(&mut self, value: T) -> bool
```

Adds `value` and returns `true` when the set has no element equal to it. Otherwise it changes nothing and returns `false`.
See [std-collections.set.insert](../../../spec/std/collections.md#r-std-collections.set.insert).

<a id="Set.remove"></a>
### `Set.remove`

```hd
pub fn remove(&mut self, value: &T) -> bool
```

Removes the element equal to `value` and returns `true`. When there is none, it changes nothing and returns `false`.
See [std-collections.set.remove](../../../spec/std/collections.md#r-std-collections.set.remove).

<a id="SetIter"></a>
## `SetIter`

```hd
pub struct SetIter[T < Eq & Hash, 'a]:
    # private fields omitted
```

The cursor of a borrowed set: its elements in the set's order.
See [std-collections.set.iter](../../../spec/std/collections.md#r-std-collections.set.iter).

<a id="SetIntoIter"></a>
## `SetIntoIter`

```hd
pub struct SetIntoIter[T < Eq & Hash]:
    # private fields omitted
```

The consuming cursor of a set: its elements in the set's order.
See [std-collections.set.iter.consume](../../../spec/std/collections.md#r-std-collections.set.iter.consume).

<a id="Union"></a>
## `Union`

```hd
pub struct Union[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy union of two borrowed sets.
See [std-collections.set.union.ref-type](../../../spec/std/collections.md#r-std-collections.set.union.ref-type).

<a id="Intersection"></a>
## `Intersection`

```hd
pub struct Intersection[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy intersection of two borrowed sets.
See [std-collections.set.intersection.ref-type](../../../spec/std/collections.md#r-std-collections.set.intersection.ref-type).

<a id="Difference"></a>
## `Difference`

```hd
pub struct Difference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy difference of two borrowed sets.
See [std-collections.set.difference.ref-type](../../../spec/std/collections.md#r-std-collections.set.difference.ref-type).

<a id="SymmetricDifference"></a>
## `SymmetricDifference`

```hd
pub struct SymmetricDifference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy symmetric difference of two borrowed sets.
See [std-collections.set.symmetric-difference.ref-type](../../../spec/std/collections.md#r-std-collections.set.symmetric-difference.ref-type).

<a id="SetDrain"></a>
## `SetDrain`

```hd
pub struct SetDrain[T < Eq & Hash, 'a]:
    # private fields omitted
```

A borrowed cursor over all elements removed by `Set.drain`.
See [std-collections.set.drain.type](../../../spec/std/collections.md#r-std-collections.set.drain.type).

Reference: [std.collections.set](spec/std/collections.md)
