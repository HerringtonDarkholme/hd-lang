# Module `std.collections.set`

A set of distinct values.

Use `std.collections.set.Set` to remove duplicates, to check "have I seen this before", or to
compare two groups of values with `std.collections.set.Set.union`, `std.collections.set.Set.intersection` and `std.collections.set.Set.difference`.
Values are kept in the order they were first added. They must be comparable
and hashable, as strings and numbers are. For values with data attached, use
a `Map`; to keep duplicates and order, use a `List`.

Most code needs `std.collections.set.Set.insert` and `std.collections.set.Set.contains`, and `std.collections.set.Set.union` or
`std.collections.set.Set.intersection` to combine sets.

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

## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A collection of distinct values, kept in the order they were first added.

Use it to ask "have I seen this?", to remove duplicates, or to compare
groups of values. Adding a value that is already there does nothing. Each
lookup is fast, unlike `std.collections.set.Set.contains` on a `List`. The values must be comparable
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

### `Set.new`

```hd
pub fn new() -> Set[T]
```

Returns an empty set.

#### Examples

```hd
use std.collections.Set

let seen: Set[i32] = Set::new()
assert(seen.is_empty())
```

### `Set.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Set[T]
```

Returns an empty set with room for `capacity` values, so adding that many does not regrow it.

### `Set.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more values, so adding that many does not regrow the set.

### `Set.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many values the set can hold before it must grow.

### `Set.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every value.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
_ := s.insert(1)
s.clear()
assert(s.is_empty())
```

### `Set.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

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

### `Set.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every value of `other`, in order, skipping those already present.

Use it to remove duplicates from a list: extend an empty set with it.

#### Examples

```hd
use std.collections.Set

let mut s: Set[i32] = Set::new()
s.extend([3, 1, 3, 2, 1])
assert_equal(s.len(), 3)
```

### `Set.drain`

```hd
pub fn drain['a](&'a mut self) -> SetDrain[T, 'a]
```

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

### `Set.iter`

```hd
pub fn iter['a](&'a self) -> SetIter[T, 'a]
```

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

### `Set.difference`

```hd
pub fn difference['a](&'a self, other: &'a Set[T]) -> Difference[T, 'a]
```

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

### `Set.symmetric_difference`

```hd
pub fn symmetric_difference['a](&'a self, other: &'a Set[T]) -> SymmetricDifference[T, 'a]
```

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

### `Set.is_subset`

```hd
pub fn is_subset(&self, other: &Set[T]) -> bool
```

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

### `Set.is_superset`

```hd
pub fn is_superset(&self, other: &Set[T]) -> bool
```

Tells whether every value of `other` is also in this set.

### `Set.is_disjoint`

```hd
pub fn is_disjoint(&self, other: &Set[T]) -> bool
```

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

### `Set.union`

```hd
pub fn union['a](&'a self, other: &'a Set[T]) -> Union[T, 'a]
```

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

### `Set.intersection`

```hd
pub fn intersection['a](&'a self, other: &'a Set[T]) -> Intersection[T, 'a]
```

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

### `Set.len`

```hd
pub fn len(&self) -> usize
```

Returns how many distinct values the set holds.

### `Set.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the set has no values.

### `Set.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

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

### `Set.insert`

```hd
pub fn insert(&mut self, value: T) -> bool
```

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

### `Set.remove`

```hd
pub fn remove(&mut self, value: &T) -> bool
```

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

## `SetIter`

```hd
pub struct SetIter[T < Eq & Hash, 'a]:
    # private fields omitted
```

The cursor of a borrowed set: its elements in the set's order.

## `SetIntoIter`

```hd
pub struct SetIntoIter[T < Eq & Hash]:
    # private fields omitted
```

The consuming cursor of a set: its elements in the set's order.

## `Union`

```hd
pub struct Union[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy union of two borrowed sets.

## `Intersection`

```hd
pub struct Intersection[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy intersection of two borrowed sets.

## `Difference`

```hd
pub struct Difference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy difference of two borrowed sets.

## `SymmetricDifference`

```hd
pub struct SymmetricDifference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy symmetric difference of two borrowed sets.

## `SetDrain`

```hd
pub struct SetDrain[T < Eq & Hash, 'a]:
    # private fields omitted
```

A borrowed cursor over all elements removed by `std.collections.set.Set.drain`.
