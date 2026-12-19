# Module `std.collections.set`

A set of distinct values.

Use [`Set`] to remove duplicates, to check "have I seen this before", or to
compare two groups of values with [`Set.union`], [`Set.intersection`] and [`Set.difference`].
Values are kept in the order they were first added. They must be comparable
and hashable, as strings and numbers are. For values with data attached, use
a `Map`; to keep duplicates and order, use a `List`.

Most code needs [`Set.insert`] and [`Set.contains`], and [`Set.union`] or
[`Set.intersection`] to combine sets.

## Examples

```hd
use std.collections.Set

let mut words: Set[string] = Set::new()
words.extend(["b", "a", "b"])
assert_equal(words.len(), 2)

let mut other: Set[string] = Set::new()
other.extend(["a", "z"])
common := words.intersection(&other).map(fn(word): *word).collect::[List[string]]()
assert_equal(&common, &["a"])
```

<a id="Set"></a>
## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A collection of distinct values, kept in the order they were first added.

Use it to ask "have I seen this?", to remove duplicates, or to compare
groups of values. Adding a value that is already there does nothing. Each
lookup is fast, unlike [`Set.contains`] on a `List`. The values must be comparable
and hashable, as strings and numbers are.

### Examples

```hd
use std.collections.Set

let mut seen: Set[string] = Set::new()
assert(seen.insert("a"))
assert(seen.insert("b"))
assert(!seen.insert("a"))
assert_equal(seen.len(), 2)
assert(seen.contains(&"b"))
```

`impl[T < Eq & Hash] Set[T]`

<h3 id="Set.new"><code>pub fn new() -&gt; Set[T]</code></h3>

Returns an empty set.

#### Examples

```hd
use std.collections.Set

let seen: Set[i32] = Set::new()
assert(seen.is_empty())
```

<h3 id="Set.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Set[T]</code></h3>

Returns an empty set with room for `capacity` values, so adding that many does not regrow it.

<h3 id="Set.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Makes room for `additional` more values, so adding that many does not regrow the set.

<h3 id="Set.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many values the set can hold before it must grow.

<h3 id="Set.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every value.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
_ := s.insert(1)
s.clear()
assert(s.is_empty())
```

<h3 id="Set.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the values for which `keep` is true and removes the rest.

Visits each value once, in iteration order.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
s.extend([1, 2, 3, 4])
s.retain(fn(x): *x % 2 == 0)
assert_equal(s.len(), 2)
assert(!s.contains(&1))
```

<h3 id="Set.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every value of `other`, in order, skipping those already present.

Use it to remove duplicates from a list: extend an empty set with it.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
s.extend([3, 1, 3, 2, 1])
assert_equal(s.len(), 3)
```

<h3 id="Set.drain"><code>pub fn drain['a](&amp;'a mut self) -&gt; SetDrain[T, 'a]</code></h3>

Removes every value and iterates over the values removed.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
s.extend([1, 2])
moved := s.drain().collect::[List[i32]]()
assert_equal(&moved, &[1, 2])
assert(s.is_empty())
```

<h3 id="Set.iter"><code>pub fn iter['a](&amp;'a self) -&gt; SetIter[T, 'a]</code></h3>

Iterates over references to the values, in the order they were added.

`for x in &set` does the same.

#### Examples

```hd
use std.collections.Set

let mut s: Set[string] = Set::new()
s.extend(["b", "a"])
names := s.iter().map(fn(name): *name).collect::[List[string]]()
assert_equal(&names, &["b", "a"])
```

<h3 id="Set.difference"><code>pub fn difference['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Difference[T, 'a]</code></h3>

Iterates over the values in this set that are not in `other`.

Takes O(n) time in the size of `self` when fully consumed.

#### Examples

```hd
use std.collections.Set

let mut a: Set[i32] = Set::new()
a.extend([1, 2, 3])
let mut b: Set[i32] = Set::new()
b.extend([2])
rest := a.difference(&b).map(fn(x): *x).collect::[List[i32]]()
assert_equal(&rest, &[1, 3])
```

<h3 id="Set.symmetric_difference"><code>pub fn symmetric_difference['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; SymmetricDifference[T, 'a]</code></h3>

Iterates over the values that are in exactly one of the two sets.

#### Examples

```hd
use std.collections.Set

let mut a: Set[i32] = Set::new()
a.extend([1, 2])
let mut b: Set[i32] = Set::new()
b.extend([2, 3])
only := a.symmetric_difference(&b).map(fn(x): *x).collect::[List[i32]]()
assert_equal(&only, &[1, 3])
```

<h3 id="Set.is_subset"><code>pub fn is_subset(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

Tells whether every value of this set is also in `other`.

Takes O(n) time in the size of `self`.

#### Examples

```hd
use std.collections.Set

let mut small: Set[i32] = Set::new()
small.extend([1])
let mut big: Set[i32] = Set::new()
big.extend([1, 2])
assert(small.is_subset(&big))
assert(!big.is_subset(&small))
```

<h3 id="Set.is_superset"><code>pub fn is_superset(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

Tells whether every value of `other` is also in this set.

<h3 id="Set.is_disjoint"><code>pub fn is_disjoint(&amp;self, other: &amp;Set[T]) -&gt; bool</code></h3>

Tells whether the two sets have no value in common.

#### Examples

```hd
use std.collections.Set

let mut a: Set[i32] = Set::new()
a.extend([1, 2])
let mut b: Set[i32] = Set::new()
b.extend([3])
assert(a.is_disjoint(&b))
```

<h3 id="Set.union"><code>pub fn union['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Union[T, 'a]</code></h3>

Iterates over every value that is in either set, each once.

Takes O(n + m) time when fully consumed, and yields each value once.

Collect the result into a new set to keep it.

#### Examples

```hd
use std.collections.Set

let mut a: Set[i32] = Set::new()
a.extend([1, 2])
let mut b: Set[i32] = Set::new()
b.extend([2, 3])
all := a.union(&b).map(fn(x): *x).collect::[List[i32]]()
assert_equal(&all, &[1, 2, 3])
```

<h3 id="Set.intersection"><code>pub fn intersection['a](&amp;'a self, other: &amp;'a Set[T]) -&gt; Intersection[T, 'a]</code></h3>

Iterates over the values that are in both sets.

#### Examples

```hd
use std.collections.Set

let mut a: Set[i32] = Set::new()
a.extend([1, 2])
let mut b: Set[i32] = Set::new()
b.extend([2, 3])
both := a.intersection(&b).map(fn(x): *x).collect::[List[i32]]()
assert_equal(&both, &[2])
```

<h3 id="Set.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns how many distinct values the set holds.

<h3 id="Set.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the set has no values.

<h3 id="Set.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

Tells whether the set has a value equal to `value`.

Takes O(1) time on average.

#### Examples

```hd
use std.collections.Set

let mut s: Set[string] = Set::new()
_ := s.insert("a")
assert(s.contains(&"a"))
assert(!s.contains(&"b"))
```

<h3 id="Set.insert"><code>pub fn insert(&amp;mut self, value: T) -&gt; bool</code></h3>

Adds `value` and returns true when it was new, or returns false and
changes nothing when it was already there.

Takes O(1) time on average. Returns `false` when the value was already
present, and the stored value is left as it was.

The result makes a first-seen check one line: `if seen.insert(x):`.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
assert(s.insert(5))
assert(!s.insert(5))
```

<h3 id="Set.remove"><code>pub fn remove(&amp;mut self, value: &amp;T) -&gt; bool</code></h3>

Removes the value equal to `value` and returns true, or returns false
when there was none.

Takes O(1) time on average.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
_ := s.insert(5)
assert(s.remove(&5))
assert(!s.remove(&5))
```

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

A borrowed cursor over all elements removed by [`Set.drain`].

Reference: [std.collections.set](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
