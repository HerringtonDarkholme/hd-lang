# Module `std.collections`

The collection types: `std.collections.List`, `std.collections.Map`, `std.collections.Set`, `std.collections.Deque`, `std.collections.Heap`, and the views
`std.collections.Span` and `std.collections.SpanMut`.

## Choosing one

Most programs use `List` and `Map`. Pick by how you use the data:

| Type | Use it to |
|---|---|
| `std.collections.List` | keep items in order; the default |
| `std.collections.Map` | find a value by key |
| `std.collections.Set` | hold each value once and ask "is it in there" |
| `std.collections.Deque` | take and give items at both ends, as a queue |
| `std.collections.Heap` | always take the largest item first |
| `std.collections.Span`, `std.collections.SpanMut` | borrow part of a list |

## Ownership

Each collection has one owner:

- assigning or passing it moves it;
- `.clone()` copies it;
- `&c` and `&mut c` borrow it.

## Imports

`List`, `Map` and `Set` literals need no import. Import the others from
`std.collections`.

## Examples

```hd
use std.collections.{Deque, Heap, Set, counts}

# Work queue: take from the front, add at the back.
let mut queue: Deque[string] = Deque::new()
queue.push_back("a")
queue.push_back("b")
assert_equal(queue.pop_front(), .Some("a"))

# Seen-set: each value once.
let mut seen: Set[i32] = Set::new()
assert(seen.insert(3))
assert(!seen.insert(3))

# Priority: the largest comes out first.
let mut jobs: Heap[i32] = Heap::new()
jobs.push(2)
jobs.push(9)
assert_equal(jobs.pop(), .Some(9))

# Tally: how often each value occurs.
assert_equal(counts(["x", "y", "x"])[&"x"], 2)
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

Usually only a tuning tool; `std.collections.List.len` is the number of elements.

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
with `std.collections.List.with_capacity` when the final size is known.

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

It returns nothing; use `std.collections.List.reversed` for a reversed copy.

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

`at` must not be greater than `std.collections.List.len`, or it panics.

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

Use it for elements that cannot be copied. For copyable elements, `std.collections.List.get`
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

`for x in &xs` does the same. Chain `std.collections.List.map`, `std.collections.List.filter` and the other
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

Use it for elements that cannot be copied; `std.collections.List.find` returns a copy.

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

Together with `std.collections.List.push` it makes the list a stack.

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

Takes O(n) time in the worst case. Use `std.collections.List.push` to append.
For frequent insertions at the front, use `Deque`.

#### Panics

`index` may equal `std.collections.List.len` to add at the end, but a larger index panics.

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
and `std.collections.List.pop`.

To remove without keeping order, use `std.collections.List.swap_remove`, which is faster.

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

Use it to filter in place. `std.collections.List.filter` returns a new list instead.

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
`std.collections.List.sorted_by` returns a sorted copy.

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
build a `std.collections.Set` first.

It checks each element in turn. For many lookups, use a `std.collections.Set`.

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

Takes O(n) time and removes only runs of equal neighbours, as `std.collections.List.sort`
followed by `dedup` does for a full unique list. Use `std.collections.List.unique` to keep
first occurrences without sorting.

Only neighbors are compared, so sort first to remove all duplicates. Use
`std.collections.List.unique` to get the distinct elements of an unsorted list.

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

For elements that cannot be copied, use `std.collections.List.get_ref`.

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

It returns nothing; use `std.collections.List.sorted` for a sorted copy.
Use `std.collections.List.sort_by` or `std.collections.List.sort_by_key` for another order.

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

It is fast but changes the order. Use `std.collections.List.remove` when order matters.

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
those after. The result is as in `std.collections.List.binary_search`.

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

The result is as in `std.collections.List.binary_search`.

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
which `ChunksExact.remainder` returns.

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

The original is unchanged; use `std.collections.List.retain` to filter in place.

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

Use it to bucket records. To only count them, use `std.collections.counts`.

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

To get its index, use `std.collections.List.position`.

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
first. Use `std.collections.List.sort` to sort in place.

The original is unchanged. Use `std.collections.List.sort` to sort in place.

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

It works on unsorted lists. To remove only neighbors, use `std.collections.List.dedup`.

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

- `impl Cli for List[T]`
- `impl PartialOrd for List[T]`
- `impl Ord for List[T]`
- `impl DeepEq for List[T]`
- `impl Drop for List[T]`
- `impl TextSink for List[u8]`
- `impl ByteBuffer for List[u8]`
- `impl Index[I] for List[T]`
- `impl IndexMut[I] for List[T]`
- `impl IndexSet[I, T] for List[T]`
- `impl Iterable[T] for List[T]`
- `impl FromIterator[T] for List[T]`
- `impl AsSpan[T] for List[T]`
- `impl Clone for List[T]`
- `impl Eq for List[T]`
- `impl Debug for List[T]`
- `impl Hash for List[T]`
- `impl Serialize for List[T]`
- `impl Deserialize for List[T]`
- `impl FromListLiteral[T] for List[T]`
- `impl Default for List[T]`
- `impl HashBytes for List[u8]`
- `impl Arbitrary for List[T]`
- `impl Validate for List[T]`
- `impl HasLength for List[T]`

## `ListIter`

```hd
pub struct ListIter[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.List` and yields its elements by reference.

- `impl Iterator[&T] for ListIter[T]`
- `impl DoubleEndedIterator[&T] for ListIter[T]`
- `impl ExactSizeIterator[&T] for ListIter[T]`

## `ListIterMut`

```hd
pub struct ListIterMut[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.List` mutably and yields a writable reference to each element.

- `impl Iterator[&mut T] for ListIterMut[T]`

## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.

- `impl Iterator[T] for ListDrain[T]`
- `impl Drop for ListDrain[T]`
- `impl DoubleEndedIterator[T] for ListDrain[T]`
- `impl ExactSizeIterator[T] for ListDrain[T]`

## `ListIntoIter`

```hd
pub struct ListIntoIter[T]:
    # private fields omitted
```

The consuming cursor of a `std.collections.List`; it moves the elements out in order.

- `impl Drop for ListIntoIter[T]`
- `impl Iterator[T] for ListIntoIter[T]`
- `impl DoubleEndedIterator[T] for ListIntoIter[T]`
- `impl ExactSizeIterator[T] for ListIntoIter[T]`

## `Map`

```hd
pub struct Map[K < Eq & Hash, V]:
    # private fields omitted
```

A table from keys to values, with at most one value per key.

The map owns its keys and values. Assigning or passing it moves it, and
`clone()` copies it. Iteration follows the order the keys were first
inserted.

### Panics

Write `m[key] = value` to add or replace, and `m[&key]` to read; reading a
missing key panics, so use `std.collections.Map.get` when the key may be absent.

### Examples

```hd
let mut stock: Map[string, i32] = {}
stock["apples"] = 3
stock["pears"] = 5
stock["apples"] = 4
assert_equal(stock.len(), 2)
assert_equal(stock[&"apples"], 4)
```

### `Map.new`

```hd
pub fn new() -> Map[K, V]
```

Returns an empty map.

The literal `{}` does the same when the type is declared.

#### Examples

```hd
let mut m: Map[string, i32] = Map::new()
assert(m.is_empty())
m["a"] = 1
assert_equal(m.len(), 1)
```

### `Map.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Map[K, V]
```

Returns an empty map with room for `capacity` entries, so adding that many does not regrow it.

### `Map.len`

```hd
pub fn len(&self) -> usize
```

Returns how many entries the map holds.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.len(), 1)
```

### `Map.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the map has no entries.

#### Examples

```hd
let m: Map[string, i32] = {}
assert(m.is_empty())
```

### `Map.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every entry.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m.clear()
assert(m.is_empty())
```

### `Map.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many entries the map can hold before it must grow.

### `Map.get_ref`

```hd
pub fn get_ref['a](&'a self, key: &K) -> (&'a V)?
```

Returns a reference to the value for `key`, or `.None` when the key is
absent.

Takes O(1) time on average.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.get_ref(&"a").map(fn(value): *value), .Some(1))
assert(m.get_ref(&"b").is_none())
```

### `Map.get_mut`

```hd
pub fn get_mut['a](&'a mut self, key: &K) -> (&'a mut V)?
```

Returns a mutable reference to the value for `key`, or `.None` when the
key is absent.

Takes O(1) time on average.

Use it to change a value in place without replacing the entry.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
match m.get_mut(&"a"):
    .Some(value) => *value += 10
    .None => pass
assert_equal(m[&"a"], 11)
```

### `Map.get_or_insert`

```hd
pub fn get_or_insert['a](&'a mut self, key: K, default: V) -> &'a mut V
```

Returns a mutable reference to the value for `key`, first adding
`default` when the key is missing.

Use it to count or accumulate per key with no separate check.

#### Examples

```hd
let mut counts: Map[string, i32] = {}
for word in ["a", "b", "a"]:
    *counts.get_or_insert(word, 0) += 1
assert_equal(counts[&"a"], 2)
assert_equal(counts[&"b"], 1)
```

### `Map.iter`

```hd
pub fn iter['a](&'a self) -> MapIter[K, V, 'a]
```

Iterates over `(key, value)` references in insertion order.

`for (key, value) in &m` does the same.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m["b"] = 2
let mut sum = 0
for (key, value) in m.iter():
    sum += *value
assert_equal(sum, 3)
```

### `Map.iter_mut`

```hd
pub fn iter_mut['a](&'a mut self) -> MapIterMut[K, V, 'a]
```

Iterates over each key with a mutable reference to its value, so a loop
can change values in place.

`for (key, value) in &mut m` does the same.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
for (key, value) in &mut m:
    *value *= 10
assert_equal(m[&"a"], 10)
```

### `Map.values`

```hd
pub fn values['a](&'a self) -> MapValues[K, V, 'a]
```

Iterates over references to the values, in insertion order.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m["b"] = 2
let total: i32 = m.values().map(fn(value): *value).sum()
assert_equal(total, 3)
```

### `Map.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more entries, so adding that many does not regrow the map.

Call it before a bulk insert of known size to avoid rehashing along the
way.

### `Map.retain`

```hd
pub fn retain[F < FnMut(&K, &mut V) -> bool](&mut self, mut keep: F) -> void
```

Keeps the entries for which `keep` is true and removes the rest.

Takes O(n) time. Entries are
visited in insertion order.

`keep` gets the key and a mutable reference to the value, so it can
change values while it filters.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m["b"] = 2
m["c"] = 3
m.retain(fn(key, value): *value != 2)
assert_equal(m.len(), 2)
assert(!m.contains_key(&"b"))
```

### `Map.extend`

```hd
pub fn extend[I < Iterable[(K, V)]](&mut self, other: I) -> void
```

Adds every `(key, value)` pair of `other`; a later pair replaces an
earlier one with the same key.

Takes O(m) time on average for `m` incoming pairs. A pair whose key
already exists replaces the stored value.

`other` can be another map, which is moved in, or a list of pairs.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m.extend([("b", 2), ("a", 9)])
assert_equal(m[&"a"], 9)
assert_equal(m.len(), 2)
```

### `Map.drain`

```hd
pub fn drain['a](&'a mut self) -> MapDrain[K, V, 'a]
```

Removes every entry and iterates over the `(key, value)` pairs removed.

Use it to move the contents out and leave the map empty.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
pairs := m.drain().collect::[List[(string, i32)]]()
assert_equal(&pairs, &[("a", 1)])
assert(m.is_empty())
```

### `Map.keys`

```hd
pub fn keys['a](&'a self) -> MapKeys[K, V, 'a]
```

Iterates over references to the keys, in insertion order.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["x"] = 1
m["y"] = 2
names := m.keys().map(fn(key): *key).collect::[List[string]]()
assert_equal(&names, &["x", "y"])
```

### `Map.insert`

```hd
pub fn insert(&mut self, key: K, value: V) -> V?
```

Stores `value` under `key` and returns the value it replaced, or `.None`
for a new key.

Takes O(1) time on average. When the key already exists, the old value
is replaced and returned, and the key keeps its original place in the
iteration order.

The returned value must be used, so write `_ := m.insert(k, v)` when you
do not need it. `m[key] = value` is the same without the result.

#### Examples

```hd
let mut m: Map[string, i32] = {}
assert_equal(m.insert("a", 1), .None)
assert_equal(m.insert("a", 2), .Some(1))
assert_equal(m[&"a"], 2)
```

### `Map.contains_key`

```hd
pub fn contains_key(&self, key: &K) -> bool
```

Tells whether the map has an entry for `key`.

Takes O(1) time on average.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert(m.contains_key(&"a"))
assert(!m.contains_key(&"b"))
```

### `Map.remove`

```hd
pub fn remove(&mut self, key: &K) -> V?
```

Removes the entry for `key` and returns its value, or `.None` when the
key is absent.

Takes O(1) time on average. The other entries keep their relative order.

The returned value must be used, so write `_ := m.remove(&k)` to ignore
it.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.remove(&"a"), .Some(1))
assert_equal(m.remove(&"a"), .None)
```

### `Map.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Gives back unused room, so capacity is close to the number of entries.

Takes O(n) time, because it rehashes every entry.

### `Map.get`

```hd
pub fn get['a](&'a self, key: &K) -> (&'a V)?
```

Returns a reference to the value for `key`, or `.None` when the key is
absent.

Takes O(1) time on average, and the key is hashed once.

Copy the value out with `.map(fn(value): *value)`.

#### Panics

Use it instead of `m[&key]` when the key may be missing, since indexing
panics.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.get(&"a").map(fn(value): *value), .Some(1))
assert_equal(m.get(&"z").map(fn(value): *value), .None)
```

`impl[K < Clone & Eq & Hash, V < Clone] Map[K, V]`

### `Map.entries`

```hd
pub fn entries(&self) -> List[(K, V)]
```

Returns a list of copies of the `(key, value)` pairs, in insertion
order.

Takes O(n) time and clones every key and value. To only read, iterate
with `std.collections.Map.iter`.

Use it to sort or index the contents. To only loop, borrow the map with
`for (key, value) in &m`.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["b"] = 2
m["a"] = 1
let mut pairs = m.entries()
pairs.sort()
assert_equal(&pairs, &[("a", 1), ("b", 2)])
```

`impl[K < Clone & Eq & Hash] Map[K, usize]`

### `Map.most_common`

```hd
pub fn most_common(&self, n: usize) -> List[(K, usize)]
```

Returns the `n` entries with the largest counts, largest first.

Takes O(n log n) time. Ties keep the map's insertion order.

It is for a map of counts, such as the result of `counts`. Entries with
equal counts keep the map's order.

#### Examples

```hd
use std.collections.counts

tally := counts(["a", "b", "a", "c", "a", "b"])
assert_equal(&tally.most_common(2), &[("a", 3), ("b", 2)])
```

- `impl DeepEq for Map[K, V]`
- `impl Drop for Map[K, V]`
- `impl Clone for Map[K, V]`
- `impl Iterable[(K, V)] for Map[K, V]`
- `impl FromIterator[(K, V)] for Map[K, V]`
- `impl Index[&K] for Map[K, V]`
- `impl IndexMut[&K] for Map[K, V]`
- `impl IndexSet[K, V] for Map[K, V]`
- `impl Eq for Map[K, V]`
- `impl Serialize for Map[K, V]`
- `impl Deserialize for Map[K, V]`
- `impl Debug for Map[K, V]`
- `impl FromMapLiteral[K, V] for Map[K, V]`
- `impl Default for Map[K, V]`
- `impl Arbitrary for Map[K, V]`
- `impl Validate for Map[K, V]`
- `impl HasLength for Map[K, V]`

## `MapIter`

```hd
pub struct MapIter[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.Map` and yields its keys and value references.

- `impl Iterator[(&K, &V)] for MapIter[K, V]`
- `impl ExactSizeIterator[(&K, &V)] for MapIter[K, V]`

## `MapIterMut`

```hd
pub struct MapIterMut[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.Map` mutably and yields its keys and writable value references.

- `impl Iterator[(&K, &mut V)] for MapIterMut[K, V]`

## `MapKeys`

```hd
pub struct MapKeys[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.Map` and yields its keys.

- `impl Iterator[&K] for MapKeys[K, V]`

## `MapValues`

```hd
pub struct MapValues[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `std.collections.Map` and yields references to its values.

- `impl Iterator[&V] for MapValues[K, V]`

## `MapDrain`

```hd
pub struct MapDrain[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A borrowing cursor that moves all entries out and drops any unvisited entries.

- `impl Iterator[(K, V)] for MapDrain[K, V]`
- `impl Drop for MapDrain[K, V]`

## `MapIntoIter`

```hd
pub struct MapIntoIter[K < Eq & Hash, V]:
    # private fields omitted
```

The consuming cursor of a `std.collections.Map`; it moves each key and value out.

- `impl Iterator[(K, V)] for MapIntoIter[K, V]`

## `Span`

```hd
pub struct Span[T, 'a]:
    # private fields omitted
```

A read-only view of part of a list, without copying it.

Get one with `List.span`, `List.chunks` or `List.windows`, or narrow one
with `std.collections.Span.slice`. A span borrows its list, so the list cannot change or go away
while the span is in use. Use it to give a function a piece of a list
without allocating.

### Examples

```hd
xs := [10, 20, 30, 40]
view := xs.span().slice(1..3)
assert_equal(view.len(), 2)
assert_equal(view[0], 20)
assert_equal(view.get(5).is_none(), true)
```

### `Span.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the span.

### `Span.get`

```hd
pub fn get(self, index: usize) -> (&'a T)?
```

Returns a reference to the element at `index`, or `.None` when it is out of range.

### `Span.iter`

```hd
pub fn iter(self) -> SpanIter[T, 'a]
```

Iterates over references to the elements, in order.

#### Examples

```hd
xs := [1, 2, 3]
total := xs.span().iter().map(fn(x): *x).sum()
assert_equal(total, 6)
```

### `Span.slice`

```hd
pub fn slice(self, range: Range[usize]) -> Span[T, 'a]
```

Returns the part of this span inside `range`, without copying.

#### Panics

A range that does not fit panics.

#### Examples

```hd
xs := [1, 2, 3, 4]
assert_equal(xs.span().slice(2..4).len(), 2)
```

`impl[T < Eq, 'a] Span[T, 'a]`

### `Span.index_of_span`

```hd
pub fn index_of_span['b](&self, needle: Span[T, 'b]) -> usize?
```

Returns the index where `needle` first occurs inside this span, or
`.None`.

An empty `needle` is found at 0.

#### Examples

```hd
xs := [1, 2, 3, 2, 3]
needle := [2, 3]
assert_equal(xs.span().index_of_span(needle.span()), .Some(1))
```

- `impl Index[usize] for Span[T]`

## `SpanMut`

```hd
pub struct SpanMut[T, 'a]:
    # private fields omitted
```

A view of part of a list that can change its elements, without copying.

Get one with `List.span_mut`. It borrows the list exclusively, so nothing
else can use the list while it is alive. Use it to let a function edit a
piece of a list in place.

### Examples

```hd
let mut xs = [1, 2, 3, 4]
let mut view = xs.span_mut()
view[0] = 10
view.swap(1, 3)
assert_equal(&xs, &[10, 4, 3, 2])
```

### `SpanMut.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the span.

### `SpanMut.get`

```hd
pub fn get['b](&'b self, index: usize) -> (&'b T)?
```

Returns a reference to the element at `index`, or `.None` outside the span.

### `SpanMut.get_mut`

```hd
pub fn get_mut['b](&'b mut self, index: usize) -> (&'b mut T)?
```

Returns a mutable reference to the element at `index`, or `.None` outside the span.

### `SpanMut.slice_mut`

```hd
pub fn slice_mut['b](&'b mut self, range: Range[usize]) -> SpanMut[T, 'b]
```

Returns the part of this span inside `range` as a mutable view, without
copying.

#### Panics

A range that does not fit panics.

### `SpanMut.swap`

```hd
pub fn swap(&mut self, left: usize, right: usize) -> void
```

Exchanges the elements at two positions of the span.

#### Panics

A position outside the span panics.

`impl[T < Clone, 'a] SpanMut[T, 'a]`

### `SpanMut.fill`

```hd
pub fn fill(&mut self, value: T) -> void
```

Replaces every element of the span with a copy of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
let mut view = xs.span_mut()
view.fill(0)
assert_equal(&xs, &[0, 0, 0])
```

- `impl Index[usize] for SpanMut[T]`
- `impl IndexMut[usize] for SpanMut[T]`
- `impl IndexSet[usize, T] for SpanMut[T]`

## `SpanIter`

```hd
pub struct SpanIter[T, 'a]:
    # private fields omitted
```

The cursor of a span's `std.collections.Span.iter`: the span's elements in order, each borrowed from its list.

- `impl Iterator[&T] for SpanIter[T]`
- `impl DoubleEndedIterator[&T] for SpanIter[T]`
- `impl ExactSizeIterator[&T] for SpanIter[T]`

## `Deque`

```hd
pub struct Deque[T]:
    # private fields omitted
```

A queue you can add to and take from at both ends.

Use it for first-in-first-out work queues (`std.collections.Deque.push_back`, `std.collections.Deque.pop_front`), and
for stacks or sliding windows at the front or the back. Taking from the
front of a `List` is slow; a `Deque` does it quickly. Items can still be
read by position with `std.collections.Deque.get`.

### Examples

```hd
use std.collections.Deque

let mut queue: Deque[i32] = Deque::new()
queue.push_back(1)
queue.push_back(2)
queue.push_front(0)
assert_equal(queue.pop_front(), .Some(0))
assert_equal(queue.pop_back(), .Some(2))
assert_equal(queue.len(), 1)
```

### `Deque.new`

```hd
pub fn new() -> Deque[T]
```

Returns an empty deque.

### `Deque.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Deque[T]
```

Returns an empty deque with room for `capacity` items.

### `Deque.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more items, keeping the order.

### `Deque.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many items the deque can hold before it must grow.

### `Deque.len`

```hd
pub fn len(&self) -> usize
```

Returns how many items the deque holds.

### `Deque.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the deque has no items.

### `Deque.iter`

```hd
pub fn iter['a](&'a self) -> DequeBorrowIter[T, 'a]
```

Iterates over references to the items from front to back, without
removing them.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
let total: i32 = d.iter().map(fn(x): *x).sum()
assert_equal(total, 3)
```

### `Deque.push_back`

```hd
pub fn push_back(&mut self, value: T) -> void
```

Adds `value` after the last item.

Takes O(1) amortized time. The deque is a ring buffer, so it only copies
when its storage grows.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.back(), .Some(2))
```

### `Deque.push_front`

```hd
pub fn push_front(&mut self, value: T) -> void
```

Adds `value` before the first item.

Takes O(1) amortized time, which is what a `List` cannot do:
`List.insert(0, ..)` is O(n).

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_front(0)
assert_equal(d.front(), .Some(0))
```

### `Deque.pop_front`

```hd
pub fn pop_front(&mut self) -> T?
```

Removes the first item and returns it, or returns `.None` when the deque
is empty.

Takes O(1) time, which makes the deque a queue with no shifting.

Use it to take the oldest item from a queue.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[string] = Deque::new()
d.push_back("job1")
d.push_back("job2")
assert_equal(d.pop_front(), .Some("job1"))
assert_equal(d.pop_front(), .Some("job2"))
assert_equal(d.pop_front(), .None)
```

### `Deque.pop_back`

```hd
pub fn pop_back(&mut self) -> T?
```

Removes the last item and returns it, or returns `.None` when the deque
is empty.

Takes O(1) time.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.pop_back(), .Some(2))
```

`impl[T < Clone] Deque[T]`

### `Deque.front`

```hd
pub fn front(&self) -> T?
```

Returns a copy of the first item without removing it, or `.None` when the deque is empty.

### `Deque.back`

```hd
pub fn back(&self) -> T?
```

Returns a copy of the last item without removing it, or `.None` when the deque is empty.

### `Deque.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns a copy of the item `index` places from the front, or `.None`
when there is no such item.

Takes O(1) time. Index 0 is the front.

`get(0)` is the front.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(10)
d.push_back(20)
assert_equal(d.get(1), .Some(20))
assert_equal(d.get(2), .None)
```

### `Deque.resize`

```hd
pub fn resize(&mut self, len: usize, value: T) -> void
```

Makes the deque `len` long: it removes items from the back, or adds copies of `value` there.

### `Deque.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Inserts `value` so that `get(index)` returns it, moving the items on the
shorter side.

Takes O(n) time, because the elements on one side shift.

#### Panics

`index` may equal `std.collections.Deque.len` to add at the back; a larger index panics.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(3)
d.insert(1, 2)
assert_equal(d.get(1), .Some(2))
assert_equal(d.len(), 3)
```

### `Deque.remove`

```hd
pub fn remove(&mut self, index: usize) -> T?
```

Removes the item at `index` and returns it, or returns `.None` and
changes nothing when there is no such item.

Takes O(n) time, because the elements on one side shift. Prefer
`std.collections.Deque.pop_front` and `std.collections.Deque.pop_back` at the ends.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.remove(0), .Some(1))
assert_equal(d.remove(5), .None)
```

### `Deque.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every element, keeping the storage.

### `Deque.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Keeps the first `len` items and removes the rest; a larger `len` does nothing.

### `Deque.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every item of `other` after the last, in order.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3])
assert_equal(d.len(), 3)
```

### `Deque.append`

```hd
pub fn append(&mut self, other: &mut Deque[T]) -> void
```

Moves every item of `other` after the last item of this deque, leaving `other` empty.

### `Deque.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> Deque[T]
```

Cuts the deque at `at` and returns the items from `at` on; this deque
keeps the first `at`.

Takes O(n) time in the number of elements moved.

#### Panics

An `at` larger than `std.collections.Deque.len` panics.

### `Deque.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the items for which `keep` is true, in order, and removes the
rest.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3, 4])
d.retain(fn(x): *x % 2 == 0)
assert_equal(d.len(), 2)
```

### `Deque.swap`

```hd
pub fn swap(&mut self, a: usize, b: usize) -> void
```

Exchanges the items at two positions.

#### Panics

A position past the end panics.

### `Deque.drain`

```hd
pub fn drain(&mut self, range: Range[usize]) -> DequeDrain[T]
```

Removes the items in `range` and iterates over them, front first.

The items are removed as soon as you call it.

#### Panics

A range that does not fit panics.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3, 4])
taken := d.drain(1..3).collect::[List[i32]]()
assert_equal(&taken, &[2, 3])
assert_equal(d.len(), 2)
```

`impl[T < Eq] Deque[T]`

### `Deque.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

Tells whether some item equals `value`.

Takes O(n) time.

- `impl Iterable[T] for Deque[T]`
- `impl FromIterator[T] for Deque[T]`
- `impl Eq for Deque[T]`
- `impl Debug for Deque[T]`
- `impl Validate for Deque[T]`

## `DequeBorrowIter`

```hd
pub struct DequeBorrowIter[T, 'a]:
    # private fields omitted
```

A cursor borrowing a deque's elements from front to back.

- `impl Iterator[&T] for DequeBorrowIter[T]`
- `impl DoubleEndedIterator[&T] for DequeBorrowIter[T]`
- `impl ExactSizeIterator[&T] for DequeBorrowIter[T]`

## `DequeDrain`

```hd
pub struct DequeDrain[T]:
    # private fields omitted
```

The cursor `std.collections.Deque.drain` returns: the removed elements, front first.

- `impl Iterator[T] for DequeDrain[T]`
- `impl DoubleEndedIterator[T] for DequeDrain[T]`
- `impl ExactSizeIterator[T] for DequeDrain[T]`

## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `into_iter`: its elements front to back.

- `impl Iterator[T] for DequeIter[T]`
- `impl DoubleEndedIterator[T] for DequeIter[T]`
- `impl ExactSizeIterator[T] for DequeIter[T]`

## `Set`

```hd
pub struct Set[T < Eq & Hash]:
    # private fields omitted
```

A collection of distinct values, kept in the order they were first added.

Use it to ask "have I seen this?", to remove duplicates, or to compare
groups of values. Adding a value that is already there does nothing. Each
lookup is fast, unlike `std.collections.Set.contains` on a `List`. The values must be comparable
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

- `impl Clone for Set[T]`
- `impl Iterable[T] for Set[T]`
- `impl FromIterator[T] for Set[T]`
- `impl Eq for Set[T]`
- `impl Debug for Set[T]`
- `impl Serialize for Set[T]`
- `impl Deserialize for Set[T]`
- `impl Validate for Set[T]`

## `SetIter`

```hd
pub struct SetIter[T < Eq & Hash, 'a]:
    # private fields omitted
```

The cursor of a borrowed set: its elements in the set's order.

- `impl Iterator[&T] for SetIter[T]`

## `SetIntoIter`

```hd
pub struct SetIntoIter[T < Eq & Hash]:
    # private fields omitted
```

The consuming cursor of a set: its elements in the set's order.

- `impl Iterator[T] for SetIntoIter[T]`

## `Union`

```hd
pub struct Union[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy union of two borrowed sets.

- `impl Iterator[&T] for Union[T]`

## `Intersection`

```hd
pub struct Intersection[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy intersection of two borrowed sets.

- `impl Iterator[&T] for Intersection[T]`

## `Difference`

```hd
pub struct Difference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy difference of two borrowed sets.

- `impl Iterator[&T] for Difference[T]`

## `SymmetricDifference`

```hd
pub struct SymmetricDifference[T < Eq & Hash, 'a]:
    # private fields omitted
```

The lazy symmetric difference of two borrowed sets.

- `impl Iterator[&T] for SymmetricDifference[T]`

## `SetDrain`

```hd
pub struct SetDrain[T < Eq & Hash, 'a]:
    # private fields omitted
```

A borrowed cursor over all elements removed by `std.collections.Set.drain`.

- `impl Iterator[T] for SetDrain[T]`
- `impl ExactSizeIterator[T] for SetDrain[T]`

## `Heap`

```hd
pub struct Heap[T < Ord]:
    # private fields omitted
```

A collection that always gives you its largest item first.

Use it for priority queues: schedulers, "top N" selection, and best-first
search. `std.collections.Heap.push` adds an item, `std.collections.Heap.pop` removes the largest, and `std.collections.Heap.peek` looks at
it. Items come out by their order, not the order they went in. For the
smallest first, wrap the items so the order reverses, or negate numbers. To
get everything sorted at once, `std.collections.Heap.to_sorted_list` is simpler than popping in a
loop.

### Examples

```hd
use std.collections.Heap

let mut jobs: Heap[i32] = Heap::new()
jobs.push(3)
jobs.push(10)
jobs.push(5)
assert_equal(jobs.pop(), .Some(10))
assert_equal(jobs.pop(), .Some(5))
assert_equal(jobs.len(), 1)
```

### `Heap.new`

```hd
pub fn new() -> Heap[T]
```

Returns an empty heap.

### `Heap.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Heap[T]
```

Returns an empty heap with room for `capacity` items.

### `Heap.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more items.

### `Heap.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many items the heap can hold before it must grow.

### `Heap.len`

```hd
pub fn len(&self) -> usize
```

Returns how many items the heap holds.

### `Heap.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the heap has no items.

### `Heap.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Adds `value` to the heap.

Takes O(log n) time.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(1)
assert_equal(h.len(), 1)
```

### `Heap.pop`

```hd
pub fn pop(&mut self) -> T?
```

Removes the largest item and returns it, or returns `.None` when the
heap is empty.

Takes O(log n) time. Items that compare equal can come out in either
order.

Among equal items, which comes out first is not specified.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(2)
h.push(7)
assert_equal(h.pop(), .Some(7))
assert_equal(h.pop(), .Some(2))
assert_equal(h.pop(), .None)
```

### `Heap.peek`

```hd
pub fn peek(&self) -> (&T)?
```

Returns a reference to the largest item without removing it, or `.None`
when the heap is empty.

Takes O(1) time and does not remove the item.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(2)
h.push(7)
assert_equal(h.peek().map(fn(x): *x), .Some(7))
assert_equal(h.len(), 2)
```

`impl[T < Clone & Ord] Heap[T]`

### `Heap.to_sorted_list`

```hd
pub fn to_sorted_list(&self) -> List[T]
```

Returns a list of all items from smallest to largest and leaves the heap
unchanged.

Takes O(n log n) time and clones the items; the heap is unchanged.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.extend([3, 1, 2])
assert_equal(&h.to_sorted_list(), &[1, 2, 3])
assert_equal(h.len(), 3)
```

### `Heap.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every item.

### `Heap.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every item of `other` to the heap.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.extend([4, 9, 1])
assert_equal(h.pop(), .Some(9))
```

### `Heap.append`

```hd
pub fn append(&mut self, other: &mut Heap[T]) -> void
```

Moves every item of `other` into this heap, leaving `other` empty.

### `Heap.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the items for which `keep` is true and removes the rest.

`keep` is called once for each item, in no particular order.

### `Heap.drain`

```hd
pub fn drain(&mut self) -> HeapDrain[T]
```

Removes every item and iterates over them, in no particular order.

### `Heap.into_list`

```hd
pub fn into_list(self) -> List[T]
```

Turns the heap into a list of its items, in no particular order.

For a sorted list, use `std.collections.Heap.to_sorted_list`.

### `Heap.iter`

```hd
pub fn iter['a](&'a self) -> SpanIter[T, 'a]
```

Iterates over references to the items without removing them, in no particular order.

The order is not sorted; use `std.collections.Heap.to_sorted_list` for that.

- `impl FromIterator[T] for Heap[T]`
- `impl Debug for Heap[T]`

## `HeapDrain`

```hd
pub struct HeapDrain[T]:
    # private fields omitted
```

The cursor `std.collections.Heap.drain` returns: the removed elements, in an unspecified order.

- `impl Iterator[T] for HeapDrain[T]`
- `impl DoubleEndedIterator[T] for HeapDrain[T]`
- `impl ExactSizeIterator[T] for HeapDrain[T]`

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
