# Module `std.collections.set`

`Set`, a set of distinct elements in its map's deterministic order.

<a id="Set"></a>
## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A set holds distinct elements, in the order they were inserted.

`impl Set`

<h3 id="Set.new"><code>pub fn new() -&gt; Set[T]</code></h3>

Returns an empty set.

<h3 id="Set.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Set[T]</code></h3>

Returns an empty set with room for at least `capacity` distinct elements.

<h3 id="Set.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for `additional` distinct elements without changing this set.

<h3 id="Set.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements this storage can hold before growing.

<h3 id="Set.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element, leaving other copies unchanged.

<h3 id="Set.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements selected by `keep`, in their existing order.

<h3 id="Set.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every element of `other`, in iteration order, ignoring duplicates.

<h3 id="Set.drain"><code>pub fn drain['a](&amp;'a mut self) -&gt; SetDrain[T, 'a]</code></h3>

Empties this set and yields its elements while borrowing it mutably.

<h3 id="Set.iter"><code>pub fn iter['a](&amp;'a self) -&gt; SetIter[T, 'a]</code></h3>

A cursor that borrows the set and yields its elements in the set's order.

<h3 id="Set.difference"><code>pub fn difference['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Difference[T, 'a]</code></h3>

A lazy cursor over the elements in this set but not `other`; it borrows both.

<h3 id="Set.symmetric_difference"><code>pub fn symmetric_difference['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; SymmetricDifference[T, 'a]</code></h3>

A lazy cursor over the elements belonging to exactly one of the sets; it borrows both.

<h3 id="Set.is_subset"><code>pub fn is_subset(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

True when every element of this set belongs to `other`.

<h3 id="Set.is_superset"><code>pub fn is_superset(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

True when every element of `other` belongs to this set.

<h3 id="Set.is_disjoint"><code>pub fn is_disjoint(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

True when the two sets have no common element.

<h3 id="Set.union"><code>pub fn union['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Union[T, 'a]</code></h3>

A lazy cursor over the distinct elements in either set; it borrows both.

<h3 id="Set.intersection"><code>pub fn intersection['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Intersection[T, 'a]</code></h3>

A lazy cursor over the elements common to both sets; it borrows both.

<h3 id="Set.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements.

<h3 id="Set.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the set has no elements.

<h3 id="Set.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

True exactly when the set has an element equal to `value`.

<h3 id="Set.insert"><code>pub fn insert(&amp;mut self, value: T) -&gt; bool</code></h3>

Adds `value` and returns `true` when the set has no element equal to it. Otherwise it changes nothing and returns `false`.

<h3 id="Set.remove"><code>pub fn remove(&amp;mut self, value: &amp;T) -&gt; bool</code></h3>

Removes the element equal to `value` and returns `true`. When there is none, it changes nothing and returns `false`.

<a id="SetIter"></a>
## `SetIter`

```hd
pub struct SetIter[T < Eq & Hash, 'a]:
    # private fields omitted
```

The cursor of a borrowed set: its elements in the set's order.

<a id="SetIntoIter"></a>
## `SetIntoIter`

```hd
pub struct SetIntoIter[T < Eq & Hash]:
    # private fields omitted
```

The consuming cursor of a set: its elements in the set's order.

<a id="Union"></a>
## `Union`

```hd
pub struct Union[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy union of two borrowed sets.

<a id="Intersection"></a>
## `Intersection`

```hd
pub struct Intersection[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy intersection of two borrowed sets.

<a id="Difference"></a>
## `Difference`

```hd
pub struct Difference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy difference of two borrowed sets.

<a id="SymmetricDifference"></a>
## `SymmetricDifference`

```hd
pub struct SymmetricDifference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy symmetric difference of two borrowed sets.

<a id="SetDrain"></a>
## `SetDrain`

```hd
pub struct SetDrain[T < Eq & Hash, 'a]:
    # private fields omitted
```

A borrowed cursor over all elements removed by `Set.drain`.

Reference: [std.collections.set](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
