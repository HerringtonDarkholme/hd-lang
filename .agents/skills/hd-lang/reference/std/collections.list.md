# Module `std.collections.list`

A growable list of values, in order.

`List[T]` is the everyday collection: build it with a literal such as
`[1, 2, 3]`, add with [`List.push`], read by index with `xs[i]`, and loop with
`for x in &xs`. Use it when order matters or you mostly walk through all the
elements. Look things up by key in a `Map`, test membership in a [`Set`], and
use a `Deque` to take from the front as often as from the back. Reading a
position that is not there with `xs[i]` panics; use [`List.get`] for an `Option`.
Methods that change the list need `let mut`. Passing a list moves it, so
pass `&xs` to read it and `&mut xs` to change it, or call `clone` for a
copy.

Most code needs [`List.push`], [`List.get`], [`List.map`] and [`List.sort`]. For
lookup by key use `Map`, and for membership use [`Set`].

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

<a id="List"></a>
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

`impl[T] List[T]`

<h3 id="List.new"><code>pub fn new() -&gt; List[T]</code></h3>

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

<h3 id="List.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; List[T]</code></h3>

Returns an empty list with room for `capacity` elements, so pushing that
many causes no regrowth.

Use it when you know the final size in advance.

#### Examples

```hd
let mut xs: List[i32] = List::with_capacity(100)
xs.push(1)
assert(xs.capacity() >= 100)
```

<h3 id="List.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns how many elements the list holds.

#### Examples

```hd
assert_equal([10, 20, 30].len(), 3)
```

<h3 id="List.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the list has no elements.

#### Examples

```hd
let xs: List[i32] = []
assert(xs.is_empty())
assert(![1].is_empty())
```

<h3 id="List.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many elements the list can hold before it must grow.

Usually only a tuning tool; [`List.len`] is the number of elements.

<h3 id="List.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Makes room for `additional` more elements, so that many pushes cause no
regrowth.

#### Examples

```hd
let mut xs = [1]
xs.reserve(10)
assert(xs.capacity() >= 11)
assert_equal(xs.len(), 1)
```

<h3 id="List.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every item of `other` at the end of the list, in order.

Takes O(m) time for `m` incoming elements, plus any regrowth. Reserve
with [`List.with_capacity`] when the final size is known.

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

<h3 id="List.reverse"><code>pub fn reverse(&amp;mut self) -&gt; void</code></h3>

Reverses the order of the elements in place.

Takes O(n) time and no extra space.

It returns nothing; use [`List.reversed`] for a reversed copy.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.reverse()
assert_equal(&xs, &[3, 2, 1])
```

<h3 id="List.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; List[T]</code></h3>

Cuts the list at index `at` and returns the removed tail; the list keeps
the front.

#### Panics

`at` must not be greater than [`List.len`], or it panics.

#### Examples

```hd
let mut xs = [1, 2, 3, 4]
tail := xs.split_off(2)
assert_equal(&xs, &[1, 2])
assert_equal(&tail, &[3, 4])
```

<h3 id="List.append"><code>pub fn append(&amp;mut self, other: &amp;mut List[T]) -&gt; void</code></h3>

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

<h3 id="List.drain"><code>pub fn drain['a](&amp;'a mut self, range: Range[usize]) -&gt; ListDrain[T, 'a]</code></h3>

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

<h3 id="List.get_ref"><code>pub fn get_ref['a](&amp;'a self, index: usize) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the element at `index`, or `.None` when there is
no such element.

Use it for elements that cannot be copied. For copyable elements, [`List.get`]
returns the value itself.

#### Examples

```hd
names := ["ada".to_string(), "bob".to_string()]
assert_equal(names.get_ref(1).map(fn(name): name.len()), .Some(3))
assert(names.get_ref(5).is_none())
```

<h3 id="List.get_mut"><code>pub fn get_mut['a](&amp;'a mut self, index: usize) -&gt; (&amp;'a mut T)?</code></h3>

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

<h3 id="List.first_ref"><code>pub fn first_ref['a](&amp;'a self) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the first element, or `.None` for an empty list.

<h3 id="List.first_mut"><code>pub fn first_mut['a](&amp;'a mut self) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the first element, or `.None` for an empty list.

<h3 id="List.last_ref"><code>pub fn last_ref['a](&amp;'a self) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the last element, or `.None` for an empty list.

<h3 id="List.last_mut"><code>pub fn last_mut['a](&amp;'a mut self) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the last element, or `.None` for an empty list.

<h3 id="List.iter"><code>pub fn iter['a](&amp;'a self) -&gt; ListIter[T, 'a]</code></h3>

Iterates over references to the elements, front to back, without moving
them.

`for x in &xs` does the same. Chain [`List.map`], [`List.filter`] and the other
iterator methods, then `collect` into a list. Reverse with `.rev()`.

#### Examples

```hd
xs := [1, 2, 3, 4]
evens := xs.iter().filter(fn(x): *x % 2 == 0).map(fn(x): *x).collect::[List[i32]]()
assert_equal(&evens, &[2, 4])
```

<h3 id="List.iter_mut"><code>pub fn iter_mut['a](&amp;'a mut self) -&gt; ListIterMut[T, 'a]</code></h3>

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

<h3 id="List.find_ref"><code>pub fn find_ref[F &lt; FnMut(&amp;T) -&gt; bool, 'a](&amp;'a self, mut test: F) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the first element for which `test` is true, or
`.None`.

Use it for elements that cannot be copied; [`List.find`] returns a copy.

#### Examples

```hd
words := ["apple".to_string(), "fig".to_string()]
assert_equal(words.find_ref(fn(word): word.len() == 3).map(fn(word): word.len()), .Some(3))
```

<h3 id="List.any"><code>pub fn any[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; bool</code></h3>

Tells whether `test` is true for at least one element; it stops at the
first one.

An empty list gives false.

#### Examples

```hd
assert([1, 2, 3].any(fn(x): *x > 2))
assert(![1, 2, 3].any(fn(x): *x > 5))
```

<h3 id="List.all"><code>pub fn all[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; bool</code></h3>

Tells whether `test` is true for every element; it stops at the first
failure.

An empty list gives true.

#### Examples

```hd
assert([2, 4].all(fn(x): *x % 2 == 0))
assert(![2, 3].all(fn(x): *x % 2 == 0))
```

<h3 id="List.push"><code>pub fn push(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` at the end of the list.

Takes O(1) amortized time: the list grows its storage geometrically, so
an occasional push copies the elements.

#### Examples

```hd
let mut xs = [1]
xs.push(2)
assert_equal(&xs, &[1, 2])
```

<h3 id="List.pop"><code>pub fn pop(&amp;mut self) -&gt; T?</code></h3>

Removes the last element and returns it, or returns `.None` for an empty
list.

Takes O(1) time.

Together with [`List.push`] it makes the list a stack.

#### Examples

```hd
let mut stack = [1, 2]
assert_equal(stack.pop(), .Some(2))
assert_equal(stack.pop(), .Some(1))
assert_equal(stack.pop(), .None)
```

<h3 id="List.insert"><code>pub fn insert(&amp;mut self, index: usize, value: T) -&gt; void</code></h3>

Inserts `value` so that it ends up at `index`, moving the later elements
one place toward the end.

Takes O(n) time, because every later element shifts by one. To add at
the end use [`List.push`]; for a queue, use `std.collections.Deque`.

Inserting near the front of a long list is slow; consider a `Deque`.

#### Panics

`index` may equal [`List.len`] to add at the end, but a larger index panics.

#### Examples

```hd
let mut xs = [1, 3]
xs.insert(1, 2)
assert_equal(&xs, &[1, 2, 3])
```

<h3 id="List.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; T</code></h3>

Removes the element at `index` and returns it, moving the later elements
one place toward the start.

Takes O(n) time, because every later element shifts down. When order
does not matter you can instead overwrite the slot with the last element
and [`List.pop`].

To remove without keeping order, use [`List.swap_remove`], which is faster.

#### Panics

An index past the end panics.

#### Examples

```hd
let mut xs = ["a", "b", "c"]
assert_equal(xs.remove(1), "b")
assert_equal(&xs, &["a", "c"])
```

<h3 id="List.swap"><code>pub fn swap(&amp;mut self, left: usize, right: usize) -&gt; void</code></h3>

Exchanges the elements at two indexes.

#### Panics

Either index past the end panics.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.swap(0, 2)
assert_equal(&xs, &[3, 2, 1])
```

<h3 id="List.truncate"><code>pub fn truncate(&amp;mut self, len: usize) -&gt; void</code></h3>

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

<h3 id="List.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element.

#### Examples

```hd
let mut xs = [1, 2]
xs.clear()
assert(xs.is_empty())
```

<h3 id="List.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements for which `keep` is true, in order, and removes the
rest.

Takes O(n) time and keeps the relative order of the elements that stay.
The closure sees each element once, front to back.

Use it to filter in place. [`List.filter`] returns a new list instead.

#### Examples

```hd
let mut xs = [1, 2, 3, 4, 5]
xs.retain(fn(x): *x % 2 == 1)
assert_equal(&xs, &[1, 3, 5])
```

<h3 id="List.sort_by"><code>pub fn sort_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;mut self, compare: F) -&gt; void</code></h3>

Sorts the list in place by a comparison function.

The sort is stable: elements that compare equal keep their order.
`compare` returns an `Ordering`; get one from `cmp`. It returns nothing;
[`List.sorted_by`] returns a sorted copy.

#### Examples

```hd
let mut xs = [3, 1, 2]
xs.sort_by(fn(a, b): b.cmp(a))
assert_equal(&xs, &[3, 2, 1])
```

<h3 id="List.sort_by_key"><code>pub fn sort_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;mut self, mut key: F) -&gt; void</code></h3>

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

<h3 id="List.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

Tells whether some element equals `value`.

Takes O(n) time: it compares each element in turn. For many lookups,
build a [`Set`] first.

It checks each element in turn. For many lookups, use a [`Set`].

#### Examples

```hd
assert([1, 2, 3].contains(&2))
assert(![1, 2, 3].contains(&9))
```

<h3 id="List.index_of"><code>pub fn index_of(&amp;self, value: &amp;T) -&gt; usize?</code></h3>

Returns the index of the first element equal to `value`, or `.None`.

Takes O(n) time and returns the first match. For many lookups, build a
`Map` from value to position.

#### Examples

```hd
assert_equal(["a", "b", "a"].index_of(&"a"), .Some(0))
assert_equal(["a"].index_of(&"z"), .None)
```

<h3 id="List.dedup"><code>pub fn dedup(&amp;mut self) -&gt; void</code></h3>

Removes elements equal to the one before them, keeping the first of each
run.

Takes O(n) time and removes only runs of equal neighbours, as [`List.sort`]
followed by `dedup` does for a full unique list. Use [`List.unique`] to keep
first occurrences without sorting.

Only neighbors are compared, so sort first to remove all duplicates. Use
[`List.unique`] to get the distinct elements of an unsorted list.

#### Examples

```hd
let mut xs = [1, 1, 2, 2, 1]
xs.dedup()
assert_equal(&xs, &[1, 2, 1])
```

`impl[T < Clone] List[T]`

<h3 id="List.filled"><code>pub fn filled(count: usize, value: T) -&gt; List[T]</code></h3>

Returns a list of `count` copies of `value`.

#### Examples

```hd
zeros := List::filled(3, 0)
assert_equal(&zeros, &[0, 0, 0])
```

<h3 id="List.get"><code>pub fn get(&amp;self, index: usize) -&gt; T?</code></h3>

Returns a copy of the element at `index`, or `.None` when there is no
such element.

Takes O(1) time. Unlike `xs[i]`, it returns `.None` for an index past
the end instead of panicking.

For elements that cannot be copied, use [`List.get_ref`].

#### Panics

Use it instead of `xs[i]` when the index may be out of range, since
`xs[i]` panics.

#### Examples

```hd
xs := [10, 20]
assert_equal(xs.get(1), .Some(20))
assert_equal(xs.get(2), .None)
```

<h3 id="List.first"><code>pub fn first(&amp;self) -&gt; T?</code></h3>

Returns a copy of the first element, or `.None` for an empty list.

Takes O(1) time.

#### Examples

```hd
assert_equal([7, 8].first(), .Some(7))
let empty: List[i32] = []
assert_equal(empty.first(), .None)
```

<h3 id="List.last"><code>pub fn last(&amp;self) -&gt; T?</code></h3>

Returns a copy of the last element, or `.None` for an empty list.

Takes O(1) time.

#### Examples

```hd
assert_equal([7, 8].last(), .Some(8))
```

`impl[T < Ord] List[T]`

<h3 id="List.binary_search"><code>pub fn binary_search(&amp;self, value: &amp;T) -&gt; Result[usize, usize]</code></h3>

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

<h3 id="List.sort"><code>pub fn sort(&amp;mut self) -&gt; void</code></h3>

Sorts the list in place, smallest first.

Takes O(n log n) time. The sort is stable, so equal elements keep their
order.

It returns nothing; use [`List.sorted`] for a sorted copy.
Use [`List.sort_by`] or [`List.sort_by_key`] for another order.

#### Examples

```hd
let mut xs = [3, 1, 2]
xs.sort()
assert_equal(&xs, &[1, 2, 3])
```

`impl[T] List[T]`

<h3 id="List.swap_remove"><code>pub fn swap_remove(&amp;mut self, index: usize) -&gt; T</code></h3>

Removes the element at `index`, fills the gap with the last element, and
returns the removed one.

It is fast but changes the order. Use [`List.remove`] when order matters.

#### Panics

An index past the end panics.

#### Examples

```hd
let mut xs = [1, 2, 3, 4]
assert_equal(xs.swap_remove(0), 1)
assert_equal(&xs, &[4, 2, 3])
```

<h3 id="List.splice"><code>pub fn splice['a, I &lt; Iterable[T]](
    &amp;'a mut self,
    range: Range[usize],
    items: I,
) -&gt; ListSplice[T, I, 'a]</code></h3>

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

<h3 id="List.resize_with"><code>pub fn resize_with[F &lt; FnMut() -&gt; T](&amp;mut self, len: usize, mut make: F) -&gt; void</code></h3>

Makes the list `len` long: it cuts the end or adds elements made by
calling `make`.

#### Examples

```hd
let mut xs = [1]
xs.resize_with(3, fn(): 0)
assert_equal(&xs, &[1, 0, 0])
```

<h3 id="List.binary_search_by"><code>pub fn binary_search_by[F &lt; FnMut(&amp;T) -&gt; Ordering](
    &amp;self,
    mut compare: F,
) -&gt; Result[usize, usize]</code></h3>

Binary-searches a sorted list with a function that says how each element
compares with the target.

`probe` returns `Less` for elements before the target, `Greater` for
those after. The result is as in [`List.binary_search`].

#### Examples

```hd
xs := [1, 3, 5, 7]
assert_equal(xs.binary_search_by(fn(x): x.cmp(&5)), .Ok(2))
```

<h3 id="List.binary_search_by_key"><code>pub fn binary_search_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](
    &amp;self,
    value: &amp;K,
    mut key: F,
) -&gt; Result[usize, usize]</code></h3>

Binary-searches a list sorted by `key` for the element whose key equals
`target`.

The result is as in [`List.binary_search`].

#### Examples

```hd
struct Person:
    name: string
    age: i64

people := [Person { name: "ada", age: 36 }, Person { name: "bob", age: 41 }, Person { name: "cy", age: 50 }]
assert_equal(people.binary_search_by_key(&41, fn(person): person.age), .Ok(1))
```

<h3 id="List.partition_point"><code>pub fn partition_point[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; usize</code></h3>

Returns the index where `test` changes from true to false in a list
whose elements are all true, then all false.

Use it to find where a threshold falls in a sorted list.

#### Examples

```hd
xs := [1, 2, 3, 10, 20]
assert_equal(xs.partition_point(fn(x): *x < 5), 3)
```

<h3 id="List.position"><code>pub fn position[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; usize?</code></h3>

Returns the index of the first element for which `test` is true, or
`.None`.

#### Examples

```hd
assert_equal([1, 4, 6].position(fn(x): *x % 2 == 0), .Some(1))
```

<h3 id="List.dedup_by_key"><code>pub fn dedup_by_key[K &lt; Eq, F &lt; FnMut(&amp;T) -&gt; K](&amp;mut self, mut key: F) -&gt; void</code></h3>

Removes elements whose key equals the key of the element before them,
keeping the first of each run.

#### Examples

```hd
let mut words = ["apple", "avocado", "banana", "blueberry", "cherry"]
words.dedup_by_key(fn(word): word.slice(0, 1))
assert_equal(&words, &["apple", "banana", "cherry"])
```

<h3 id="List.is_sorted_by_key"><code>pub fn is_sorted_by_key[K &lt; PartialOrd, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; bool</code></h3>

Tells whether the keys of the elements never decrease from front to
back.

#### Examples

```hd
assert(["a", "bb", "cc"].is_sorted_by_key(fn(word): word.len()))
```

<h3 id="List.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Gives back unused room, so capacity is close to the length.

<h3 id="List.map"><code>pub fn map[U, F &lt; FnMut(&amp;T) -&gt; U](&amp;self, mut transform: F) -&gt; List[U]</code></h3>

Returns a new list with `transform` applied to each element, in order.

The original list is unchanged. The callback gets a reference to the
element, so write `*x` to use a number. For a long chain, start from
`iter()`.

#### Examples

```hd
assert_equal([1, 2, 3].map(fn(x): *x * 10), [10, 20, 30])
assert_equal(["a", "bb"].map(fn(word): word.len()), [1, 2])
```

<h3 id="List.flat_map"><code>pub fn flat_map[U, I &lt; Iterable[U], F &lt; FnMut(&amp;T) -&gt; I](&amp;self, mut transform: F) -&gt; List[U]</code></h3>

Applies `transform` to each element, which returns a list, and joins all
the results into one list.

#### Examples

```hd
words := ["a b", "c"]
parts := words.flat_map(fn(line): line.split(" ").collect::[List[string]]())
assert_equal(&parts, &["a", "b", "c"])
```

<h3 id="List.chunks"><code>pub fn chunks['a](&amp;'a self, size: usize) -&gt; List[Span[T, 'a]]</code></h3>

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

<h3 id="List.windows"><code>pub fn windows['a](&amp;'a self, size: usize) -&gt; List[Span[T, 'a]]</code></h3>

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

<h3 id="List.chunks_exact"><code>pub fn chunks_exact['a](&amp;'a self, size: usize) -&gt; ChunksExact[T, 'a]</code></h3>

Iterates over views of exactly `size` elements, skipping a shorter tail,
which [`ChunksExact.remainder`] returns.

#### Examples

```hd
xs := [1, 2, 3, 4, 5]
chunks := xs.chunks_exact(2)
assert_equal(chunks.remainder().len(), 1)
```

<h3 id="List.enumerate"><code>pub fn enumerate['a](&amp;'a self) -&gt; Enumerate[ListIter[T, 'a], &amp;'a T]</code></h3>

Iterates over `(index, element)` pairs, counting from 0.

#### Examples

```hd
let mut seen = 0
for (index, word) in ["a", "b"].enumerate():
    seen += index
assert_equal(seen, 1)
```

<h3 id="List.span"><code>pub fn span['a](&amp;'a self) -&gt; Span[T, 'a]</code></h3>

Returns a read-only view of the whole list, which cannot outlive the list.

Use it to pass part or all of a list to code that works on views.

<h3 id="List.span_mut"><code>pub fn span_mut['a](&amp;'a mut self) -&gt; SpanMut[T, 'a]</code></h3>

Returns a view of the whole list that can change its elements, which cannot outlive the list.

`impl[T < Clone] List[T]`

<h3 id="List.resize"><code>pub fn resize(&amp;mut self, len: usize, value: T) -&gt; void</code></h3>

Makes the list `len` long: it cuts the end, or adds copies of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.resize(5, 0)
assert_equal(&xs, &[1, 2, 3, 0, 0])
xs.resize(2, 0)
assert_equal(&xs, &[1, 2])
```

<h3 id="List.fill"><code>pub fn fill(&amp;mut self, value: T) -&gt; void</code></h3>

Replaces every element with a copy of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
xs.fill(0)
assert_equal(&xs, &[0, 0, 0])
```

<h3 id="List.slice"><code>pub fn slice(&amp;self, start: usize, end: usize) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements from index `start` up to
`end`.

#### Panics

Out-of-range or reversed bounds panic.

#### Examples

```hd
assert_equal([1, 2, 3, 4].slice(1, 3), [2, 3])
```

<h3 id="List.filter"><code>pub fn filter[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut keep: F) -&gt; List[T]</code></h3>

Returns a new list of the elements for which `keep` is true, in order.

The original is unchanged; use [`List.retain`] to filter in place.

#### Examples

```hd
assert_equal([1, 2, 3, 4].filter(fn(x): *x % 2 == 0), [2, 4])
```

<h3 id="List.take"><code>pub fn take(&amp;self, count: usize) -&gt; List[T]</code></h3>

Returns a new list of the first `count` elements, or all of them when
`count` is larger.

#### Examples

```hd
assert_equal([1, 2, 3].take(2), [1, 2])
assert_equal([1, 2, 3].take(9), [1, 2, 3])
```

<h3 id="List.reversed"><code>pub fn reversed(&amp;self) -&gt; List[T]</code></h3>

Returns a new list with the elements in reverse order.

#### Examples

```hd
assert_equal([1, 2, 3].reversed(), [3, 2, 1])
```

<h3 id="List.zip"><code>pub fn zip[U &lt; Clone](&amp;self, other: &amp;List[U]) -&gt; List[(T, U)]</code></h3>

Pairs the elements of two lists by position, stopping at the shorter
one.

#### Examples

```hd
assert_equal([1, 2, 3].zip(&["a", "b"]), [(1, "a"), (2, "b")])
```

<h3 id="List.sorted_by_key"><code>pub fn sorted_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; List[T]</code></h3>

Returns a copy sorted by a key computed from each element; the sort is
stable.

#### Examples

```hd
words := ["pear", "fig", "banana"]
assert_equal(words.sorted_by_key(fn(word): word.len()), ["fig", "pear", "banana"])
assert_equal(&words, &["pear", "fig", "banana"])
```

<h3 id="List.group_by"><code>pub fn group_by[K &lt; Copy &amp; Eq &amp; Hash, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; Map[K, List[T]]</code></h3>

Groups the elements by a key and returns a map from each key to its
elements, which keep their list order.

Use it to bucket records. To only count them, use [`counts`].

#### Examples

```hd
groups := ["apple", "avocado", "banana"].group_by(fn(word): word.len())
assert_equal(&groups[&5], &["apple"])
assert_equal(&groups[&6], &["banana"])
assert_equal(&groups[&7], &["avocado"])
```

<h3 id="List.partition"><code>pub fn partition[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut keep: F) -&gt; (List[T], List[T])</code></h3>

Splits the list into the elements for which `keep` is true and the rest,
each in list order.

#### Examples

```hd
let (even, odd) = [1, 2, 3, 4].partition(fn(x): *x % 2 == 0)
assert_equal(&even, &[2, 4])
assert_equal(&odd, &[1, 3])
```

<h3 id="List.find"><code>pub fn find[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; T?</code></h3>

Returns a copy of the first element for which `test` is true, or
`.None`.

To get its index, use [`List.position`].

#### Examples

```hd
assert_equal([1, 4, 6].find(fn(x): *x > 3), .Some(4))
assert_equal([1].find(fn(x): *x > 3), .None)
```

<h3 id="List.sorted_by"><code>pub fn sorted_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, compare: F) -&gt; List[T]</code></h3>

Returns a copy sorted by a comparison function; the sort is stable.

#### Examples

```hd
assert_equal([1, 3, 2].sorted_by(fn(a, b): b.cmp(a)), [3, 2, 1])
```

<h3 id="List.min_by"><code>pub fn min_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, mut compare: F) -&gt; T?</code></h3>

Returns a copy of the smallest element under `compare`, or `.None` for
an empty list.

With ties, the first is returned.

#### Examples

```hd
assert_equal(["pear", "fig", "kiwi"].min_by(fn(a, b): a.len().cmp(&b.len())), .Some("fig"))
```

<h3 id="List.max_by"><code>pub fn max_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, mut compare: F) -&gt; T?</code></h3>

Returns a copy of the largest element under `compare`, or `.None` for an
empty list.

With ties, the last is returned.

#### Examples

```hd
assert_equal(["fig", "pear", "kiwi"].max_by(fn(a, b): a.len().cmp(&b.len())), .Some("kiwi"))
```

<h3 id="List.min_by_key"><code>pub fn min_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; T?</code></h3>

Returns a copy of the element with the smallest key, or `.None` for an
empty list.

With ties, the first is returned.

#### Examples

```hd
assert_equal(["pear", "fig"].min_by_key(fn(word): word.len()), .Some("fig"))
```

<h3 id="List.max_by_key"><code>pub fn max_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; T?</code></h3>

Returns a copy of the element with the largest key, or `.None` for an
empty list.

With ties, the last is returned.

#### Examples

```hd
assert_equal(["pear", "fig"].max_by_key(fn(word): word.len()), .Some("pear"))
```

`impl[T < PartialOrd] List[T]`

<h3 id="List.is_sorted"><code>pub fn is_sorted(&amp;self) -&gt; bool</code></h3>

Tells whether the elements never decrease from front to back; an empty
list counts as sorted.

#### Examples

```hd
assert([1, 2, 2, 3].is_sorted())
assert(![2, 1].is_sorted())
```

`impl[T < Eq] List[T]`

<h3 id="List.starts_with"><code>pub fn starts_with(&amp;self, prefix: &amp;List[T]) -&gt; bool</code></h3>

Tells whether the list begins with the elements of `prefix`.

#### Examples

```hd
assert([1, 2, 3].starts_with(&[1, 2]))
```

<h3 id="List.ends_with"><code>pub fn ends_with(&amp;self, suffix: &amp;List[T]) -&gt; bool</code></h3>

Tells whether the list ends with the elements of `suffix`.

#### Examples

```hd
assert([1, 2, 3].ends_with(&[2, 3]))
```

`impl[T < Num] List[T]`

<h3 id="List.sum"><code>pub fn sum(&amp;self) -&gt; T</code></h3>

Adds up the elements.

An empty list gives 0.

#### Panics

A total too big for the type panics, as arithmetic does.

#### Examples

```hd
assert_equal([1, 2, 3].sum(), 6)
```

`impl[T < Clone & Ord] List[T]`

<h3 id="List.min"><code>pub fn min(&amp;self) -&gt; T?</code></h3>

Returns a copy of the smallest element, or `.None` for an empty list.

#### Examples

```hd
assert_equal([3, 1, 2].min(), .Some(1))
let empty: List[i32] = []
assert_equal(empty.min(), .None)
```

<h3 id="List.max"><code>pub fn max(&amp;self) -&gt; T?</code></h3>

Returns a copy of the largest element, or `.None` for an empty list.

#### Examples

```hd
assert_equal([3, 1, 2].max(), .Some(3))
```

<h3 id="List.sorted"><code>pub fn sorted(&amp;self) -&gt; List[T]</code></h3>

Returns a sorted copy, smallest first.

Takes O(n log n) time and O(n) extra space, because it copies the list
first. Use [`List.sort`] to sort in place.

The original is unchanged. Use [`List.sort`] to sort in place.

#### Examples

```hd
xs := [3, 1, 2]
assert_equal(xs.sorted(), [1, 2, 3])
assert_equal(&xs, &[3, 1, 2])
```

`impl[T < Clone & Eq & Hash] List[T]`

<h3 id="List.unique"><code>pub fn unique(&amp;self) -&gt; List[T]</code></h3>

Returns a copy with repeated values removed, keeping the first of each,
in list order.

It works on unsorted lists. To remove only neighbors, use [`List.dedup`].

#### Examples

```hd
assert_equal([3, 1, 3, 2, 1].unique(), [3, 1, 2])
```

`impl[T < Display] List[T]`

<h3 id="List.join"><code>pub fn join(&amp;self, separator: string) -&gt; string</code></h3>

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

<a id="ListSplice"></a>
## `ListSplice`

```hd
pub struct ListSplice[T, I < Iterable[T], 'a]:
    # private fields omitted
```

A cursor that drains a list range and, when dropped, puts the replacement items in its place.

`impl[T, I < Iterable[T], 'a] ListSplice[T, I, 'a]`

<h3 id="ListSplice.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the removed sequence without changing the replacement order.

<a id="ChunksExact"></a>
## `ChunksExact`

```hd
pub struct ChunksExact[T, 'a]:
    # private fields omitted
```

A cursor over full-sized spans of a list, with a separate short tail.

`impl[T, 'a] ChunksExact[T, 'a]`

<h3 id="ChunksExact.remainder"><code>pub fn remainder(&amp;self) -&gt; Span[T, 'a]</code></h3>

Returns the leftover elements that did not fill a whole chunk.

<h3 id="ChunksExact.rev"><code>pub fn rev(self) -&gt; Rev[Self, Span[T, 'a]]</code></h3>

Reverses only the full chunks, preserving their internal element order.

<a id="ListIter"></a>
## `ListIter`

```hd
pub struct ListIter[T, 'a]:
    # private fields omitted
```

A cursor that borrows a [`List`] and yields its elements by reference.

`impl[T, 'a] ListIter[T, 'a]`

<h3 id="ListIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, (&amp;'a T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="ListIterMut"></a>
## `ListIterMut`

```hd
pub struct ListIterMut[T, 'a]:
    # private fields omitted
```

A cursor that borrows a [`List`] mutably and yields a writable reference to each element.

<a id="ListDrain"></a>
## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.

`impl[T, 'a] ListDrain[T, 'a]`

<h3 id="ListDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="ListIntoIter"></a>
## `ListIntoIter`

```hd
pub struct ListIntoIter[T]:
    # private fields omitted
```

The consuming cursor of a [`List`]; it moves the elements out in order.

`impl[T] ListIntoIter[T]`

<h3 id="ListIntoIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="counts"></a>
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

<a id="list_extend_run"></a>
## `list_extend_run`

```hd
pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void
```

Moves the run's items in at the end of `items` with one reservation and one copy.

## Functions

- [`collection_capacity_sum`](https://herringtondarkholme.github.io/hd-lang/std/rt/bytes/fn.collection_capacity_sum.html)

Reference: [std.collections.list](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
