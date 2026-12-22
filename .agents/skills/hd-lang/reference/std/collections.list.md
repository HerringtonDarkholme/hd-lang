# Module `std.collections.list`

A growable list of values, in order.

## Choosing a collection

Use `List[T]` when order matters or you usually visit every element.
Choose `Map` for lookup by key, `Set` for membership tests and `Deque`
when you take from the front as often as the back.

## Working with a list

- Start with a literal such as `[1, 2, 3]` and append with `std.collections.list.List.push`.
- Read a position with `xs[i]`. An out-of-bounds index panics.
  Use `std.collections.list.List.get` for an `Option` when the element may be missing.
- Loop with `for x in &xs`, transform elements with `std.collections.list.List.map` or
  put them in order with `std.collections.list.List.sort`.

## Ownership

Passing a list moves it. Pass `&xs` to read it or `&mut xs` to change it.
Methods that change the list need `let mut`. Call `clone` for a copy.

## Examples

```hd
let mut scores = [72, 95, 88]
scores.push(60)
scores.sort()
assert_equal(&scores, &[60, 72, 88, 95])
assert_equal(scores.max(), .Some(95))
assert_equal(scores.get(10), .None)

passing := scores.filter(fn(score): *score >= 80)
assert_equal(&passing, &[88, 95])
assert_equal(["a", "b", "c"].join("-"), "a-b-c")
```

## `List`

```hd
pub struct List[T]:
    # private fields omitted
```

An ordered, growable list of `T` values.

A list owns its elements and cannot be copied by accident: assigning or
passing it moves it, `clone()` copies it, and `&xs` and `&mut xs` borrow it.
Write one with a literal, `[1, 2, 3]`, or `List::new()`. Indexing starts at
0.

### Examples

```hd
let mut names: List[string] = []
names.push("ada")
names.push("grace")
assert_equal(names.len(), 2)
assert_equal(names[0], "ada")
copy := names.clone()
names.clear()
assert_equal(copy.len(), 2)
```

### `List.new`

```hd
pub fn new() -> List[T]
```

Returns an empty list.

An empty literal `[]` does the same when the element type is known from
the context.

#### Examples

```hd
let mut xs: List[i32] = List::new()
assert(xs.is_empty())
xs.push(1)
assert_equal(&xs, &[1])
```

### `List.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> List[T]
```

Returns an empty list with room for `capacity` elements, so pushing that
many causes no regrowth.

Use it when you know the final size in advance.

#### Examples

```hd
let mut xs: List[i32] = List::with_capacity(100)
xs.push(1)
assert(xs.capacity() >= 100)
```

### `List.len`

```hd
pub fn len(&self) -> usize
```

Returns how many elements the list holds.

#### Examples

```hd
assert_equal([10, 20, 30].len(), 3)
```

### `List.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the list has no elements.

#### Examples

```hd
let xs: List[i32] = []
assert(xs.is_empty())
assert(![1].is_empty())
```

### `List.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many elements the list can hold before it must grow.

Usually only a tuning tool; `std.collections.list.List.len` is the number of elements.

### `List.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more elements, so that many pushes cause no
regrowth.

#### Examples

```hd
let mut xs = [1]
xs.reserve(10)
assert(xs.capacity() >= 11)
assert_equal(xs.len(), 1)
```

### `List.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every item of `other` at the end of the list, in order.

Takes O(m) time for `m` incoming elements, plus any regrowth. Reserve
with `std.collections.list.List.with_capacity` when the final size is known.

`other` can be another list, which is moved in, or any iterable. Use it
to combine lists. To keep `other`, pass a clone or use `+` on copies.

#### Examples

```hd
let mut xs = [1, 2]
xs.extend([3, 4])
assert_equal(&xs, &[1, 2, 3, 4])
xs.extend([5, 6])
assert_equal(&xs, &[1, 2, 3, 4, 5, 6])
```

### `List.reverse`

```hd
pub fn reverse(&mut self) -> void
```

Reverses the order of the elements in place.

Takes O(n) time and no extra space.

It returns nothing; use `std.collections.list.List.reversed` for a reversed copy.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.reverse()
assert_equal(&xs, &[3, 2, 1])
```

### `List.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> List[T]
```

Cuts the list at index `at` and returns the removed tail; the list keeps
the front.

#### Panics

`at` must not be greater than `std.collections.list.List.len`, or it panics.

#### Examples

```hd
let mut xs = [1, 2, 3, 4]
tail := xs.split_off(2)
assert_equal(&xs, &[1, 2])
assert_equal(&tail, &[3, 4])
```

### `List.append`

```hd
pub fn append(&mut self, other: &mut List[T]) -> void
```

Moves all elements of `other` onto the end of this list, leaving `other`
empty.

#### Examples

```hd
let mut a = [1, 2]
let mut b = [3]
a.append(&mut b)
assert_equal(&a, &[1, 2, 3])
assert(b.is_empty())
```

### `List.drain`

```hd
pub fn drain['a](&'a mut self, range: Range[usize]) -> ListDrain[T, 'a]
```

Removes the elements in `range` and iterates over them.

Use it to take a block out of the middle of a list. The elements not
consumed are still removed when the iterator is dropped.

#### Examples

```hd
let mut xs = [1, 2, 3, 4, 5]
removed := xs.drain(1..3).collect::[List[i32]]()
assert_equal(&removed, &[2, 3])
assert_equal(&xs, &[1, 4, 5])
```

### `List.get_ref`

```hd
pub fn get_ref['a](&'a self, index: usize) -> (&'a T)?
```

Returns a reference to the element at `index`, or `.None` when there is
no such element.

Use it for elements that cannot be copied. For copyable elements, `std.collections.list.List.get`
returns the value itself.

#### Examples

```hd
names := ["ada".to_string(), "bob".to_string()]
assert_equal(names.get_ref(1).map(fn(name): name.len()), .Some(3))
assert(names.get_ref(5).is_none())
```

### `List.get_mut`

```hd
pub fn get_mut['a](&'a mut self, index: usize) -> (&'a mut T)?
```

Returns a mutable reference to the element at `index`, or `.None` when
there is no such element.

Use it to change an element in place.

#### Examples

```hd
let mut xs = [1, 2, 3]
match xs.get_mut(1):
    .Some(slot) => *slot = 20
    .None => pass
assert_equal(&xs, &[1, 20, 3])
```

### `List.first_ref`

```hd
pub fn first_ref['a](&'a self) -> (&'a T)?
```

Returns a reference to the first element, or `.None` for an empty list.

### `List.first_mut`

```hd
pub fn first_mut['a](&'a mut self) -> (&'a mut T)?
```

Returns a mutable reference to the first element, or `.None` for an empty list.

### `List.last_ref`

```hd
pub fn last_ref['a](&'a self) -> (&'a T)?
```

Returns a reference to the last element, or `.None` for an empty list.

### `List.last_mut`

```hd
pub fn last_mut['a](&'a mut self) -> (&'a mut T)?
```

Returns a mutable reference to the last element, or `.None` for an empty list.

### `List.iter`

```hd
pub fn iter['a](&'a self) -> ListIter[T, 'a]
```

Iterates over references to the elements, front to back, without moving
them.

`for x in &xs` does the same. Chain `std.collections.list.List.map`, `std.collections.list.List.filter` and the other
iterator methods, then `collect` into a list. Reverse with `.rev()`.

#### Examples

```hd
xs := [1, 2, 3, 4]
evens := xs.iter().filter(fn(x): *x % 2 == 0).map(fn(x): *x).collect::[List[i32]]()
assert_equal(&evens, &[2, 4])
```

### `List.iter_mut`

```hd
pub fn iter_mut['a](&'a mut self) -> ListIterMut[T, 'a]
```

Iterates over mutable references to the elements, so a loop can change
each one.

`for x in &mut xs` does the same.

#### Examples

```hd
let mut xs = [1, 2, 3]
for x in &mut xs:
    *x = *x * 2
assert_equal(&xs, &[2, 4, 6])
```

### `List.find_ref`

```hd
pub fn find_ref[F < FnMut(&T) -> bool, 'a](&'a self, mut test: F) -> (&'a T)?
```

Returns a reference to the first element for which `test` is true, or
`.None`.

Use it for elements that cannot be copied; `std.collections.list.List.find` returns a copy.

#### Examples

```hd
words := ["apple".to_string(), "fig".to_string()]
assert_equal(words.find_ref(fn(word): word.len() == 3).map(fn(word): word.len()), .Some(3))
```

### `List.any`

```hd
pub fn any[F < FnMut(&T) -> bool](&self, mut test: F) -> bool
```

Tells whether `test` is true for at least one element; it stops at the
first one.

An empty list gives false.

#### Examples

```hd
assert([1, 2, 3].any(fn(x): *x > 2))
assert(![1, 2, 3].any(fn(x): *x > 5))
```

### `List.all`

```hd
pub fn all[F < FnMut(&T) -> bool](&self, mut test: F) -> bool
```

Tells whether `test` is true for every element; it stops at the first
failure.

An empty list gives true.

#### Examples

```hd
assert([2, 4].all(fn(x): *x % 2 == 0))
assert(![2, 3].all(fn(x): *x % 2 == 0))
```

### `List.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Adds `value` at the end of the list.

Takes O(1) amortized time: the list grows its storage geometrically, so
an occasional push copies the elements.

#### Examples

```hd
let mut xs = [1]
xs.push(2)
assert_equal(&xs, &[1, 2])
```

### `List.pop`

```hd
pub fn pop(&mut self) -> T?
```

Removes the last element and returns it, or returns `.None` for an empty
list.

Takes O(1) time.

Together with `std.collections.list.List.push` it makes the list a stack.

#### Examples

```hd
let mut stack = [1, 2]
assert_equal(stack.pop(), .Some(2))
assert_equal(stack.pop(), .Some(1))
assert_equal(stack.pop(), .None)
```

### `List.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Inserts `value` so that it ends up at `index`, moving the later elements
one place toward the end.

Takes O(n) time in the worst case. Use `std.collections.list.List.push` to append.
For frequent insertions at the front, use `Deque`.

#### Panics

`index` may equal `std.collections.list.List.len` to add at the end, but a larger index panics.

#### Examples

```hd
let mut xs = [1, 3]
xs.insert(1, 2)
assert_equal(&xs, &[1, 2, 3])
```

### `List.remove`

```hd
pub fn remove(&mut self, index: usize) -> T
```

Removes the element at `index` and returns it, moving the later elements
one place toward the start.

Takes O(n) time, because every later element shifts down. When order
does not matter you can instead overwrite the slot with the last element
and `std.collections.list.List.pop`.

To remove without keeping order, use `std.collections.list.List.swap_remove`, which is faster.

#### Panics

An index past the end panics.

#### Examples

```hd
let mut xs = ["a", "b", "c"]
assert_equal(xs.remove(1), "b")
assert_equal(&xs, &["a", "c"])
```

### `List.swap`

```hd
pub fn swap(&mut self, left: usize, right: usize) -> void
```

Exchanges the elements at two indexes.

#### Panics

Either index past the end panics.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.swap(0, 2)
assert_equal(&xs, &[3, 2, 1])
```

### `List.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Keeps the first `len` elements and drops the rest; a larger `len` does
nothing.

Takes O(n) time in the number of elements dropped. It never shrinks the
allocated storage, and does nothing when `len` is already at least the
list length.

#### Examples

```hd
let mut xs = [1, 2, 3, 4]
xs.truncate(2)
assert_equal(&xs, &[1, 2])
```

### `List.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every element.

#### Examples

```hd
let mut xs = [1, 2]
xs.clear()
assert(xs.is_empty())
```

### `List.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements for which `keep` is true, in order, and removes the
rest.

Takes O(n) time and keeps the relative order of the elements that stay.
The closure sees each element once, front to back.

Use it to filter in place. `std.collections.list.List.filter` returns a new list instead.

#### Examples

```hd
let mut xs = [1, 2, 3, 4, 5]
xs.retain(fn(x): *x % 2 == 1)
assert_equal(&xs, &[1, 3, 5])
```

### `List.sort_by`

```hd
pub fn sort_by[F < FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void
```

Sorts the list in place by a comparison function.

The sort is stable: elements that compare equal keep their order.
`compare` returns an `Ordering`; get one from `cmp`. It returns nothing;
`std.collections.list.List.sorted_by` returns a sorted copy.

#### Examples

```hd
let mut xs = [3, 1, 2]
xs.sort_by(fn(a, b): b.cmp(a))
assert_equal(&xs, &[3, 2, 1])
```

### `List.sort_by_key`

```hd
pub fn sort_by_key[K < Ord, F < FnMut(&T) -> K](&mut self, mut key: F) -> void
```

Sorts the list in place by a key computed from each element.

The sort is stable and calls `key` once per element. Use it to sort
records by one field.

#### Examples

```hd
let mut words = ["pear", "fig", "banana"]
words.sort_by_key(fn(word): word.len())
assert_equal(&words, &["fig", "pear", "banana"])
```

`impl[T < Eq] List[T]`

### `List.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

Tells whether some element equals `value`.

Takes O(n) time: it compares each element in turn. For many lookups,
build a `Set` first.

It checks each element in turn. For many lookups, use a `Set`.

#### Examples

```hd
assert([1, 2, 3].contains(&2))
assert(![1, 2, 3].contains(&9))
```

### `List.index_of`

```hd
pub fn index_of(&self, value: &T) -> usize?
```

Returns the index of the first element equal to `value`, or `.None`.

Takes O(n) time and returns the first match. For many lookups, build a
`Map` from value to position.

#### Examples

```hd
assert_equal(["a", "b", "a"].index_of(&"a"), .Some(0))
assert_equal(["a"].index_of(&"z"), .None)
```

### `List.dedup`

```hd
pub fn dedup(&mut self) -> void
```

Removes elements equal to the one before them, keeping the first of each
run.

Takes O(n) time and removes only runs of equal neighbours, as `std.collections.list.List.sort`
followed by `dedup` does for a full unique list. Use `std.collections.list.List.unique` to keep
first occurrences without sorting.

Only neighbors are compared, so sort first to remove all duplicates. Use
`std.collections.list.List.unique` to get the distinct elements of an unsorted list.

#### Examples

```hd
let mut xs = [1, 1, 2, 2, 1]
xs.dedup()
assert_equal(&xs, &[1, 2, 1])
```

`impl[T < Clone] List[T]`

### `List.filled`

```hd
pub fn filled(count: usize, value: T) -> List[T]
```

Returns a list of `count` copies of `value`.

#### Examples

```hd
zeros := List::filled(3, 0)
assert_equal(&zeros, &[0, 0, 0])
```

### `List.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns a copy of the element at `index`, or `.None` when there is no
such element.

Takes O(1) time. Unlike `xs[i]`, it returns `.None` for an index past
the end instead of panicking.

For elements that cannot be copied, use `std.collections.list.List.get_ref`.

#### Panics

Use it instead of `xs[i]` when the index may be out of range, since
`xs[i]` panics.

#### Examples

```hd
xs := [10, 20]
assert_equal(xs.get(1), .Some(20))
assert_equal(xs.get(2), .None)
```

### `List.first`

```hd
pub fn first(&self) -> T?
```

Returns a copy of the first element, or `.None` for an empty list.

Takes O(1) time.

#### Examples

```hd
assert_equal([7, 8].first(), .Some(7))
let empty: List[i32] = []
assert_equal(empty.first(), .None)
```

### `List.last`

```hd
pub fn last(&self) -> T?
```

Returns a copy of the last element, or `.None` for an empty list.

Takes O(1) time.

#### Examples

```hd
assert_equal([7, 8].last(), .Some(8))
```

`impl[T < Ord] List[T]`

### `List.binary_search`

```hd
pub fn binary_search(&self, value: &T) -> Result[usize, usize]
```

Looks for `value` in a list that is already sorted, and returns where it
is or where it belongs.

`.Ok(index)` is the index of an equal element. On an unsorted list the
result is not meaningful.

#### Errors

`.Err(index)` is the place to insert `value` to keep the list sorted.

#### Examples

```hd
xs := [1, 3, 5, 7]
assert_equal(xs.binary_search(&5), .Ok(2))
assert_equal(xs.binary_search(&4), .Err(2))
```

### `List.sort`

```hd
pub fn sort(&mut self) -> void
```

Sorts the list in place, smallest first.

Takes O(n log n) time. The sort is stable, so equal elements keep their
order.

It returns nothing; use `std.collections.list.List.sorted` for a sorted copy.
Use `std.collections.list.List.sort_by` or `std.collections.list.List.sort_by_key` for another order.

#### Examples

```hd
let mut xs = [3, 1, 2]
xs.sort()
assert_equal(&xs, &[1, 2, 3])
```

### `List.swap_remove`

```hd
pub fn swap_remove(&mut self, index: usize) -> T
```

Removes the element at `index`, fills the gap with the last element, and
returns the removed one.

It is fast but changes the order. Use `std.collections.list.List.remove` when order matters.

#### Panics

An index past the end panics.

#### Examples

```hd
let mut xs = [1, 2, 3, 4]
assert_equal(xs.swap_remove(0), 1)
assert_equal(&xs, &[4, 2, 3])
```

### `List.splice`

```hd
pub fn splice['a, I < Iterable[T]](
    &'a mut self,
    range: Range[usize],
    items: I,
) -> ListSplice[T, I, 'a]
```

Replaces the elements in `range` with the items of `replacement`, and
iterates over the removed ones.

The replacement happens when the returned iterator is dropped.

#### Examples

```hd
let mut xs = [1, 2, 3, 4]
removed := xs.splice(1..3, [9, 9, 9]).collect::[List[i32]]()
assert_equal(&removed, &[2, 3])
assert_equal(&xs, &[1, 9, 9, 9, 4])
```

### `List.resize_with`

```hd
pub fn resize_with[F < FnMut() -> T](&mut self, len: usize, mut make: F) -> void
```

Makes the list `len` long: it cuts the end or adds elements made by
calling `make`.

#### Examples

```hd
let mut xs = [1]
xs.resize_with(3, fn(): 0)
assert_equal(&xs, &[1, 0, 0])
```

### `List.binary_search_by`

```hd
pub fn binary_search_by[F < FnMut(&T) -> Ordering](
    &self,
    mut compare: F,
) -> Result[usize, usize]
```

Binary-searches a sorted list with a function that says how each element
compares with the target.

`probe` returns `Less` for elements before the target, `Greater` for
those after. The result is as in `std.collections.list.List.binary_search`.

#### Examples

```hd
xs := [1, 3, 5, 7]
assert_equal(xs.binary_search_by(fn(x): x.cmp(&5)), .Ok(2))
```

### `List.binary_search_by_key`

```hd
pub fn binary_search_by_key[K < Ord, F < FnMut(&T) -> K](
    &self,
    value: &K,
    mut key: F,
) -> Result[usize, usize]
```

Binary-searches a list sorted by `key` for the element whose key equals
`target`.

The result is as in `std.collections.list.List.binary_search`.

#### Examples

```hd
struct Person:
    name: string
    age: i64

people := [Person { name: "ada", age: 36 }, Person { name: "bob", age: 41 }, Person { name: "cy", age: 50 }]
assert_equal(people.binary_search_by_key(&41, fn(person): person.age), .Ok(1))
```

### `List.partition_point`

```hd
pub fn partition_point[F < FnMut(&T) -> bool](&self, mut test: F) -> usize
```

Returns the index where `test` changes from true to false in a list
whose elements are all true, then all false.

Use it to find where a threshold falls in a sorted list.

#### Examples

```hd
xs := [1, 2, 3, 10, 20]
assert_equal(xs.partition_point(fn(x): *x < 5), 3)
```

### `List.position`

```hd
pub fn position[F < FnMut(&T) -> bool](&self, mut test: F) -> usize?
```

Returns the index of the first element for which `test` is true, or
`.None`.

#### Examples

```hd
assert_equal([1, 4, 6].position(fn(x): *x % 2 == 0), .Some(1))
```

### `List.dedup_by_key`

```hd
pub fn dedup_by_key[K < Eq, F < FnMut(&T) -> K](&mut self, mut key: F) -> void
```

Removes elements whose key equals the key of the element before them,
keeping the first of each run.

#### Examples

```hd
let mut words = ["apple", "avocado", "banana", "blueberry", "cherry"]
words.dedup_by_key(fn(word): word.slice(0, 1))
assert_equal(&words, &["apple", "banana", "cherry"])
```

### `List.is_sorted_by_key`

```hd
pub fn is_sorted_by_key[K < PartialOrd, F < FnMut(&T) -> K](&self, mut key: F) -> bool
```

Tells whether the keys of the elements never decrease from front to
back.

#### Examples

```hd
assert(["a", "bb", "cc"].is_sorted_by_key(fn(word): word.len()))
```

### `List.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Gives back unused room, so capacity is close to the length.

### `List.map`

```hd
pub fn map[U, F < FnMut(&T) -> U](&self, mut transform: F) -> List[U]
```

Returns a new list with `transform` applied to each element, in order.

The original list is unchanged. The callback gets a reference to the
element, so write `*x` to use a number. For a long chain, start from
`iter()`.

#### Examples

```hd
assert_equal([1, 2, 3].map(fn(x): *x * 10), [10, 20, 30])
assert_equal(["a", "bb"].map(fn(word): word.len()), [1, 2])
```

### `List.flat_map`

```hd
pub fn flat_map[U, I < Iterable[U], F < FnMut(&T) -> I](&self, mut transform: F) -> List[U]
```

Applies `transform` to each element, which returns a list, and joins all
the results into one list.

#### Examples

```hd
words := ["a b", "c"]
parts := words.flat_map(fn(line): line.split(" ").collect::[List[string]]())
assert_equal(&parts, &["a", "b", "c"])
```

### `List.chunks`

```hd
pub fn chunks['a](&'a self, size: usize) -> List[Span[T, 'a]]
```

Returns views of `size` consecutive elements each; only the last one may
be shorter.

Use it to process a list in batches.

#### Panics

A `size` of 0 panics.

#### Examples

```hd
xs := [1, 2, 3, 4, 5]
sizes := xs.chunks(2).map(fn(chunk): chunk.len())
assert_equal(&sizes, &[2, 2, 1])
```

### `List.windows`

```hd
pub fn windows['a](&'a self, size: usize) -> List[Span[T, 'a]]
```

Returns views of every run of `size` consecutive elements, each starting
one place after the last.

Use it to compare neighbors, such as finding rises in a series. A list
shorter than `size` gives none.

#### Panics

A `size` of 0 panics.

#### Examples

```hd
xs := [1, 3, 2, 5]
rises := xs.windows(2).filter(fn(pair): pair[1] > pair[0]).len()
assert_equal(rises, 2)
```

### `List.chunks_exact`

```hd
pub fn chunks_exact['a](&'a self, size: usize) -> ChunksExact[T, 'a]
```

Iterates over views of exactly `size` elements, skipping a shorter tail,
which `std.collections.list.ChunksExact.remainder` returns.

#### Examples

```hd
xs := [1, 2, 3, 4, 5]
chunks := xs.chunks_exact(2)
assert_equal(chunks.remainder().len(), 1)
```

### `List.enumerate`

```hd
pub fn enumerate['a](&'a self) -> Enumerate[ListIter[T, 'a], &'a T]
```

Iterates over `(index, element)` pairs, counting from 0.

#### Examples

```hd
let mut seen = 0
for (index, word) in ["a", "b"].enumerate():
    seen += index
assert_equal(seen, 1)
```

### `List.span`

```hd
pub fn span['a](&'a self) -> Span[T, 'a]
```

Returns a read-only view of the whole list, which cannot outlive the list.

Use it to pass part or all of a list to code that works on views.

### `List.span_mut`

```hd
pub fn span_mut['a](&'a mut self) -> SpanMut[T, 'a]
```

Returns a view of the whole list that can change its elements, which cannot outlive the list.

`impl[T < Clone] List[T]`

### `List.resize`

```hd
pub fn resize(&mut self, len: usize, value: T) -> void
```

Makes the list `len` long: it cuts the end, or adds copies of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.resize(5, 0)
assert_equal(&xs, &[1, 2, 3, 0, 0])
xs.resize(2, 0)
assert_equal(&xs, &[1, 2])
```

### `List.fill`

```hd
pub fn fill(&mut self, value: T) -> void
```

Replaces every element with a copy of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.fill(0)
assert_equal(&xs, &[0, 0, 0])
```

### `List.slice`

```hd
pub fn slice(&self, start: usize, end: usize) -> List[T]
```

Returns a new list of copies of the elements from index `start` up to
`end`.

#### Panics

Out-of-range or reversed bounds panic.

#### Examples

```hd
assert_equal([1, 2, 3, 4].slice(1, 3), [2, 3])
```

### `List.filter`

```hd
pub fn filter[F < FnMut(&T) -> bool](&self, mut keep: F) -> List[T]
```

Returns a new list of the elements for which `keep` is true, in order.

The original is unchanged; use `std.collections.list.List.retain` to filter in place.

#### Examples

```hd
assert_equal([1, 2, 3, 4].filter(fn(x): *x % 2 == 0), [2, 4])
```

### `List.take`

```hd
pub fn take(&self, count: usize) -> List[T]
```

Returns a new list of the first `count` elements, or all of them when
`count` is larger.

#### Examples

```hd
assert_equal([1, 2, 3].take(2), [1, 2])
assert_equal([1, 2, 3].take(9), [1, 2, 3])
```

### `List.reversed`

```hd
pub fn reversed(&self) -> List[T]
```

Returns a new list with the elements in reverse order.

#### Examples

```hd
assert_equal([1, 2, 3].reversed(), [3, 2, 1])
```

### `List.zip`

```hd
pub fn zip[U < Clone](&self, other: &List[U]) -> List[(T, U)]
```

Pairs the elements of two lists by position, stopping at the shorter
one.

#### Examples

```hd
assert_equal([1, 2, 3].zip(&["a", "b"]), [(1, "a"), (2, "b")])
```

### `List.sorted_by_key`

```hd
pub fn sorted_by_key[K < Ord, F < FnMut(&T) -> K](&self, mut key: F) -> List[T]
```

Returns a copy sorted by a key computed from each element; the sort is
stable.

#### Examples

```hd
words := ["pear", "fig", "banana"]
assert_equal(words.sorted_by_key(fn(word): word.len()), ["fig", "pear", "banana"])
assert_equal(&words, &["pear", "fig", "banana"])
```

### `List.group_by`

```hd
pub fn group_by[K < Copy & Eq & Hash, F < FnMut(&T) -> K](&self, mut key: F) -> Map[K, List[T]]
```

Groups the elements by a key and returns a map from each key to its
elements, which keep their list order.

Use it to bucket records. To only count them, use `std.collections.list.counts`.

#### Examples

```hd
groups := ["apple", "avocado", "banana"].group_by(fn(word): word.len())
assert_equal(&groups[&5], &["apple"])
assert_equal(&groups[&6], &["banana"])
assert_equal(&groups[&7], &["avocado"])
```

### `List.partition`

```hd
pub fn partition[F < FnMut(&T) -> bool](&self, mut keep: F) -> (List[T], List[T])
```

Splits the list into the elements for which `keep` is true and the rest,
each in list order.

#### Examples

```hd
let (even, odd) = [1, 2, 3, 4].partition(fn(x): *x % 2 == 0)
assert_equal(&even, &[2, 4])
assert_equal(&odd, &[1, 3])
```

### `List.find`

```hd
pub fn find[F < FnMut(&T) -> bool](&self, mut test: F) -> T?
```

Returns a copy of the first element for which `test` is true, or
`.None`.

To get its index, use `std.collections.list.List.position`.

#### Examples

```hd
assert_equal([1, 4, 6].find(fn(x): *x > 3), .Some(4))
assert_equal([1].find(fn(x): *x > 3), .None)
```

### `List.sorted_by`

```hd
pub fn sorted_by[F < FnMut(&T, &T) -> Ordering](&self, compare: F) -> List[T]
```

Returns a copy sorted by a comparison function; the sort is stable.

#### Examples

```hd
assert_equal([1, 3, 2].sorted_by(fn(a, b): b.cmp(a)), [3, 2, 1])
```

### `List.min_by`

```hd
pub fn min_by[F < FnMut(&T, &T) -> Ordering](&self, mut compare: F) -> T?
```

Returns a copy of the smallest element under `compare`, or `.None` for
an empty list.

With ties, the first is returned.

#### Examples

```hd
assert_equal(["pear", "fig", "kiwi"].min_by(fn(a, b): a.len().cmp(&b.len())), .Some("fig"))
```

### `List.max_by`

```hd
pub fn max_by[F < FnMut(&T, &T) -> Ordering](&self, mut compare: F) -> T?
```

Returns a copy of the largest element under `compare`, or `.None` for an
empty list.

With ties, the last is returned.

#### Examples

```hd
assert_equal(["fig", "pear", "kiwi"].max_by(fn(a, b): a.len().cmp(&b.len())), .Some("kiwi"))
```

### `List.min_by_key`

```hd
pub fn min_by_key[K < Ord, F < FnMut(&T) -> K](&self, mut key: F) -> T?
```

Returns a copy of the element with the smallest key, or `.None` for an
empty list.

With ties, the first is returned.

#### Examples

```hd
assert_equal(["pear", "fig"].min_by_key(fn(word): word.len()), .Some("fig"))
```

### `List.max_by_key`

```hd
pub fn max_by_key[K < Ord, F < FnMut(&T) -> K](&self, mut key: F) -> T?
```

Returns a copy of the element with the largest key, or `.None` for an
empty list.

With ties, the last is returned.

#### Examples

```hd
assert_equal(["pear", "fig"].max_by_key(fn(word): word.len()), .Some("pear"))
```

`impl[T < PartialOrd] List[T]`

### `List.is_sorted`

```hd
pub fn is_sorted(&self) -> bool
```

Tells whether the elements never decrease from front to back; an empty
list counts as sorted.

#### Examples

```hd
assert([1, 2, 2, 3].is_sorted())
assert(![2, 1].is_sorted())
```

`impl[T < Eq] List[T]`

### `List.starts_with`

```hd
pub fn starts_with(&self, prefix: &List[T]) -> bool
```

Tells whether the list begins with the elements of `prefix`.

#### Examples

```hd
assert([1, 2, 3].starts_with(&[1, 2]))
```

### `List.ends_with`

```hd
pub fn ends_with(&self, suffix: &List[T]) -> bool
```

Tells whether the list ends with the elements of `suffix`.

#### Examples

```hd
assert([1, 2, 3].ends_with(&[2, 3]))
```

`impl[T < Num] List[T]`

### `List.sum`

```hd
pub fn sum(&self) -> T
```

Adds up the elements.

An empty list gives 0.

#### Panics

A total too big for the type panics, as arithmetic does.

#### Examples

```hd
assert_equal([1, 2, 3].sum(), 6)
```

`impl[T < Clone & Ord] List[T]`

### `List.min`

```hd
pub fn min(&self) -> T?
```

Returns a copy of the smallest element, or `.None` for an empty list.

#### Examples

```hd
assert_equal([3, 1, 2].min(), .Some(1))
let empty: List[i32] = []
assert_equal(empty.min(), .None)
```

### `List.max`

```hd
pub fn max(&self) -> T?
```

Returns a copy of the largest element, or `.None` for an empty list.

#### Examples

```hd
assert_equal([3, 1, 2].max(), .Some(3))
```

### `List.sorted`

```hd
pub fn sorted(&self) -> List[T]
```

Returns a sorted copy, smallest first.

Takes O(n log n) time and O(n) extra space, because it copies the list
first. Use `std.collections.list.List.sort` to sort in place.

The original is unchanged. Use `std.collections.list.List.sort` to sort in place.

#### Examples

```hd
xs := [3, 1, 2]
assert_equal(xs.sorted(), [1, 2, 3])
assert_equal(&xs, &[3, 1, 2])
```

`impl[T < Clone & Eq & Hash] List[T]`

### `List.unique`

```hd
pub fn unique(&self) -> List[T]
```

Returns a copy with repeated values removed, keeping the first of each,
in list order.

It works on unsorted lists. To remove only neighbors, use `std.collections.list.List.dedup`.

#### Examples

```hd
assert_equal([3, 1, 3, 2, 1].unique(), [3, 1, 2])
```

`impl[T < Display] List[T]`

### `List.join`

```hd
pub fn join(&self, separator: string) -> string
```

Joins the text of every element into one string, with `separator`
between them.

Takes O(total length) time and builds the result once.

It works for any element that can be shown as text, such as strings and
numbers. An empty list gives an empty string.

#### Examples

```hd
assert_equal(["a", "b", "c"].join(", "), "a, b, c")
assert_equal([1, 2, 3].join("-"), "1-2-3")
```

## `ListSplice`

```hd
pub struct ListSplice[T, I < Iterable[T], 'a]:
    # private fields omitted
```

A cursor that drains a list range and, when dropped, puts the replacement items in its place.

## `ChunksExact`

```hd
pub struct ChunksExact[T, 'a]:
    # private fields omitted
```

A cursor over full-sized spans of a list, with a separate short tail.

### `ChunksExact.remainder`

```hd
pub fn remainder(&self) -> Span[T, 'a]
```

Returns the leftover elements that did not fill a whole chunk.

## `ListIter`

```hd
pub struct ListIter[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.list.List` and yields its elements by reference.

## `ListIterMut`

```hd
pub struct ListIterMut[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.list.List` mutably and yields a writable reference to each element.

## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.

## `ListIntoIter`

```hd
pub struct ListIntoIter[T]:
    # private fields omitted
```

The consuming cursor of a `std.collections.list.List`; it moves the elements out in order.

## `counts`

```hd
pub fn counts[T < Copy & Eq & Hash](items: List[T]) -> Map[T, usize]
```

Counts how often each distinct item occurs and returns a map from item to
count.

Import it with `use std.collections.counts`. Ask the map for
`most_common(n)` to rank the items.

### Examples

```hd
use std.collections.counts

tally := counts(["a", "b", "a"])
assert_equal(tally[&"a"], 2)
assert_equal(tally[&"b"], 1)
```

## `list_extend_run`

```hd
pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void
```

Moves the run's items in at the end of `items` with one reservation and one copy.

## Functions

- `std.collections.list.collection_capacity_sum`
