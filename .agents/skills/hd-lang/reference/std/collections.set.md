# Module `std.collections.set`

`Set`, a set of distinct elements in its map's deterministic order.

- [`Set`](#Set): A set holds distinct elements, in the order they were inserted.
- [`SetIter`](#SetIter): The cursor of a set's `iter`: its elements in the set's order.
- [`Union`](#Union): The lazy union of two set snapshots.
- [`Intersection`](#Intersection): The lazy intersection of two set snapshots.

<a id="Set"></a>
## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A set holds distinct elements, in the order they were inserted.
See [std-collections.set.operation-surface](../../../spec/std/collections.md#r-std-collections.set.operation-surface).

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

<a id="Set.union"></a>
### `Set.union`

```hd
pub fn union(&self, other: &Set[T]) -> Union[T]
```

A lazy snapshot of the distinct elements in either set.
See [std-collections.set.union.value](../../../spec/std/collections.md#r-std-collections.set.union.value).

<a id="Set.intersection"></a>
### `Set.intersection`

```hd
pub fn intersection(&self, other: &Set[T]) -> Intersection[T]
```

A lazy snapshot of the elements common to both sets.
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
pub fn remove(&mut self, value: T) -> bool
```

Removes the element equal to `value` and returns `true`. When there is none, it changes nothing and returns `false`.
See [std-collections.set.remove](../../../spec/std/collections.md#r-std-collections.set.remove).

<a id="SetIter"></a>
## `SetIter`

```hd
pub struct SetIter[T < Eq & Hash]:
    # private fields omitted
```

The cursor of a set's `iter`: its elements in the set's order.
See [std-collections.set.iter](../../../spec/std/collections.md#r-std-collections.set.iter).

<a id="Union"></a>
## `Union`

```hd
pub struct Union[T < Eq & Hash]:
    # private fields omitted
```

The lazy union of two set snapshots.
See [std-collections.set.union.type](../../../spec/std/collections.md#r-std-collections.set.union.type).

<a id="Intersection"></a>
## `Intersection`

```hd
pub struct Intersection[T < Eq & Hash]:
    # private fields omitted
```

The lazy intersection of two set snapshots.
See [std-collections.set.intersection.type](../../../spec/std/collections.md#r-std-collections.set.intersection.type).

Reference: [std.collections.set](spec/std/collections.md)
