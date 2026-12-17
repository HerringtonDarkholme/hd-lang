# Module `std.collections.set`

`Set`, a set of distinct elements in its map's deterministic order.

<a id="Set"></a>
## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A set holds distinct elements, in the order they were inserted.
See [std-collections.set.operation-surface.parity](spec/std/collections.md#r-std-collections.set.operation-surface.parity).

`impl Set`

<h3 id="Set.new"><code>pub fn new() -&gt; Set[T]</code></h3>

Returns an empty set.
See [std-collections.set.distinct](spec/std/collections.md#r-std-collections.set.distinct).

<h3 id="Set.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Set[T]</code></h3>

Returns an empty set with room for at least `capacity` distinct elements.
See [std-collections.set.with-capacity](spec/std/collections.md#r-std-collections.set.with-capacity).

<h3 id="Set.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for `additional` distinct elements without changing this set.
See [std-collections.set.reserve](spec/std/collections.md#r-std-collections.set.reserve).

<h3 id="Set.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements this storage can hold before growing.
See [std-collections.set.capacity](spec/std/collections.md#r-std-collections.set.capacity).

<h3 id="Set.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element, leaving other copies unchanged.
See [std-collections.set.clear.value](spec/std/collections.md#r-std-collections.set.clear.value).

<h3 id="Set.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements selected by `keep`, in their existing order.
See [std-collections.set.retain.ordered](spec/std/collections.md#r-std-collections.set.retain.ordered).

<h3 id="Set.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every element of `other`, in iteration order, ignoring duplicates.
See [std-collections.set.extend.iterable](spec/std/collections.md#r-std-collections.set.extend.iterable).

<h3 id="Set.drain"><code>pub fn drain['a](&amp;'a mut self) -&gt; SetDrain[T, 'a]</code></h3>

Empties this set and yields its elements while borrowing it mutably.
See [std-collections.set.drain.borrowed](spec/std/collections.md#r-std-collections.set.drain.borrowed).

<h3 id="Set.iter"><code>pub fn iter['a](&amp;'a self) -&gt; SetIter[T, 'a]</code></h3>

A cursor that borrows the set and yields its elements in the set's order.
See [std-collections.set.iter.borrow-refs](spec/std/collections.md#r-std-collections.set.iter.borrow-refs).

<h3 id="Set.difference"><code>pub fn difference['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Difference[T, 'a]</code></h3>

A lazy cursor over the elements in this set but not `other`; it borrows both.
See [std-collections.set.difference.borrows](spec/std/collections.md#r-std-collections.set.difference.borrows).

<h3 id="Set.symmetric_difference"><code>pub fn symmetric_difference['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; SymmetricDifference[T, 'a]</code></h3>

A lazy cursor over the elements belonging to exactly one of the sets; it borrows both.
See [std-collections.set.symmetric-difference.borrows](spec/std/collections.md#r-std-collections.set.symmetric-difference.borrows).

<h3 id="Set.is_subset"><code>pub fn is_subset(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

True when every element of this set belongs to `other`.
See [std-collections.set.relation.subset](spec/std/collections.md#r-std-collections.set.relation.subset).

<h3 id="Set.is_superset"><code>pub fn is_superset(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

True when every element of `other` belongs to this set.
See [std-collections.set.relation.superset](spec/std/collections.md#r-std-collections.set.relation.superset).

<h3 id="Set.is_disjoint"><code>pub fn is_disjoint(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

True when the two sets have no common element.
See [std-collections.set.relation.disjoint](spec/std/collections.md#r-std-collections.set.relation.disjoint).

<h3 id="Set.union"><code>pub fn union['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Union[T, 'a]</code></h3>

A lazy cursor over the distinct elements in either set; it borrows both.
See [std-collections.set.union.value](spec/std/collections.md#r-std-collections.set.union.value).

<h3 id="Set.intersection"><code>pub fn intersection['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Intersection[T, 'a]</code></h3>

A lazy cursor over the elements common to both sets; it borrows both.
See [std-collections.set.intersection.value](spec/std/collections.md#r-std-collections.set.intersection.value).

<h3 id="Set.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements.
See [std-collections.set.len](spec/std/collections.md#r-std-collections.set.len).

<h3 id="Set.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the set has no elements.
See [std-collections.set.len](spec/std/collections.md#r-std-collections.set.len).

<h3 id="Set.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

True exactly when the set has an element equal to `value`.
See [std-collections.set.contains-borrowed](spec/std/collections.md#r-std-collections.set.contains-borrowed).

<h3 id="Set.insert"><code>pub fn insert(&amp;mut self, value: T) -&gt; bool</code></h3>

Adds `value` and returns `true` when the set has no element equal to it. Otherwise it changes nothing and returns `false`.
See [std-collections.set.insert](spec/std/collections.md#r-std-collections.set.insert).

<h3 id="Set.remove"><code>pub fn remove(&amp;mut self, value: &amp;T) -&gt; bool</code></h3>

Removes the element equal to `value` and returns `true`. When there is none, it changes nothing and returns `false`.
See [std-collections.set.remove](spec/std/collections.md#r-std-collections.set.remove).

<a id="SetIter"></a>
## `SetIter`

```hd
pub struct SetIter[T < Eq & Hash, 'a]:
    # private fields omitted
```

The cursor of a borrowed set: its elements in the set's order.
See [std-collections.set.iter](spec/std/collections.md#r-std-collections.set.iter).

<a id="SetIntoIter"></a>
## `SetIntoIter`

```hd
pub struct SetIntoIter[T < Eq & Hash]:
    # private fields omitted
```

The consuming cursor of a set: its elements in the set's order.
See [std-collections.set.iter.consume](spec/std/collections.md#r-std-collections.set.iter.consume).

<a id="Union"></a>
## `Union`

```hd
pub struct Union[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy union of two borrowed sets.
See [std-collections.set.union.ref-type](spec/std/collections.md#r-std-collections.set.union.ref-type).

<a id="Intersection"></a>
## `Intersection`

```hd
pub struct Intersection[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy intersection of two borrowed sets.
See [std-collections.set.intersection.ref-type](spec/std/collections.md#r-std-collections.set.intersection.ref-type).

<a id="Difference"></a>
## `Difference`

```hd
pub struct Difference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy difference of two borrowed sets.
See [std-collections.set.difference.ref-type](spec/std/collections.md#r-std-collections.set.difference.ref-type).

<a id="SymmetricDifference"></a>
## `SymmetricDifference`

```hd
pub struct SymmetricDifference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy symmetric difference of two borrowed sets.
See [std-collections.set.symmetric-difference.ref-type](spec/std/collections.md#r-std-collections.set.symmetric-difference.ref-type).

<a id="SetDrain"></a>
## `SetDrain`

```hd
pub struct SetDrain[T < Eq & Hash, 'a]:
    # private fields omitted
```

A borrowed cursor over all elements removed by `Set.drain`.
See [std-collections.set.drain.type](spec/std/collections.md#r-std-collections.set.drain.type).

Reference: [std.collections.set](spec/std/collections.md)
