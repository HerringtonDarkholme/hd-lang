# Module `std.collections.list`

`List`, a uniquely owned growable list that may hold non-copyable elements.

<a id="List"></a>
## `List`

```hd
pub struct List[T]:
    # private fields omitted
```

A uniquely owned growable list that may hold non-copyable elements.

`impl List`

<h3 id="List.new"><code>pub fn new() -&gt; List[T]</code></h3>

Returns an empty list with no reserved element capacity.

<h3 id="List.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; List[T]</code></h3>

Returns an empty list with room for at least `capacity` elements before it grows.

<h3 id="List.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements in the list.

<h3 id="List.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the list has no elements.

<h3 id="List.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements the current buffer can hold without growing.

<h3 id="List.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for at least `additional` more elements without changing the length.

<h3 id="List.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Moves every item from `other` onto the end, in iteration order.

<h3 id="List.reverse"><code>pub fn reverse(&amp;mut self) -&gt; void</code></h3>

Reverses the order of the elements in place.
Reverses the remaining sequence without advancing or buffering it.

<h3 id="List.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; List[T]</code></h3>

Moves the suffix starting at `at` into a new list, preserving this list's capacity.

<h3 id="List.append"><code>pub fn append(&amp;mut self, other: &amp;mut List[T]) -&gt; void</code></h3>

Moves all of `other` after this list's elements, leaving `other` empty with its capacity.

<h3 id="List.drain"><code>pub fn drain['a](&amp;'a mut self, range: Range[usize]) -&gt; ListDrain[T, 'a]</code></h3>

Borrows the list and moves the selected elements out through a cursor.

<h3 id="List.get_ref"><code>pub fn get_ref['a](&amp;'a self, index: usize) -&gt; (&amp;'a T)?</code></h3>

Returns a shared reference to the element at `index`, or `.None` outside the list.

<h3 id="List.get_mut"><code>pub fn get_mut['a](&amp;'a mut self, index: usize) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the element at `index`, or `.None` outside the list.

<h3 id="List.first_ref"><code>pub fn first_ref['a](&amp;'a self) -&gt; (&amp;'a T)?</code></h3>

Returns a shared reference to the first element, or `.None` for an empty list.

<h3 id="List.first_mut"><code>pub fn first_mut['a](&amp;'a mut self) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the first element, or `.None` for an empty list.

<h3 id="List.last_ref"><code>pub fn last_ref['a](&amp;'a self) -&gt; (&amp;'a T)?</code></h3>

Returns a shared reference to the last element, or `.None` for an empty list.

<h3 id="List.last_mut"><code>pub fn last_mut['a](&amp;'a mut self) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the last element, or `.None` for an empty list.

<h3 id="List.iter"><code>pub fn iter['a](&amp;'a self) -&gt; ListIter[T, 'a]</code></h3>

Returns a cursor that borrows and yields the list's elements in order.

<h3 id="List.iter_mut"><code>pub fn iter_mut['a](&amp;'a mut self) -&gt; ListIterMut[T, 'a]</code></h3>

Returns a cursor that borrows the list mutably and yields a writable reference to each element in order.

<h3 id="List.find_ref"><code>pub fn find_ref[F &lt; FnMut(&amp;T) -&gt; bool, 'a](&amp;'a self, mut test: F) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the first element for which `test` is true, or `.None`.

<h3 id="List.any"><code>pub fn any[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; bool</code></h3>

True when `test` is true for at least one element, stopping at the first.

<h3 id="List.all"><code>pub fn all[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; bool</code></h3>

True when `test` is true for every element, stopping at the first false.

<h3 id="List.push"><code>pub fn push(&amp;mut self, value: T) -&gt; void</code></h3>

Moves `value` onto the end of the list.

<h3 id="List.pop"><code>pub fn pop(&amp;mut self) -&gt; T?</code></h3>

Moves and returns the last element, or `.None` for an empty list.

<h3 id="List.insert"><code>pub fn insert(&amp;mut self, index: usize, value: T) -&gt; void</code></h3>

Moves `value` to `index` and shifts the later elements one place toward the end.

<h3 id="List.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; T</code></h3>

Moves and returns the element at `index`, shifting later elements one place toward the start.

<h3 id="List.swap"><code>pub fn swap(&amp;mut self, left: usize, right: usize) -&gt; void</code></h3>

Exchanges the elements at `left` and `right` without copying either one.

<h3 id="List.truncate"><code>pub fn truncate(&amp;mut self, len: usize) -&gt; void</code></h3>

Drops every element at `len` and after; a larger `len` has no effect.

<h3 id="List.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Drops every element, leaving the list empty.

<h3 id="List.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements for which `keep` is true, in order, and drops the rest.

<h3 id="List.sort_by"><code>pub fn sort_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;mut self, compare: F) -&gt; void</code></h3>

Stably sorts the elements in ascending order by `compare`, in place.

<h3 id="List.sort_by_key"><code>pub fn sort_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;mut self, mut key: F) -&gt; void</code></h3>

Stably sorts the elements by `key(element)`, calling `key` once per element.

<h3 id="List.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

True exactly when an element equals `value`.

<h3 id="List.index_of"><code>pub fn index_of(&amp;self, value: &amp;T) -&gt; usize?</code></h3>

Returns the index of the first equal element, or `.None`.

<h3 id="List.dedup"><code>pub fn dedup(&amp;mut self) -&gt; void</code></h3>

Removes consecutive equal elements, keeping the first in each run.

<h3 id="List.filled"><code>pub fn filled(count: usize, value: T) -&gt; List[T]</code></h3>

A new list of `count` copies of `value`: one allocation.

<h3 id="List.get"><code>pub fn get(&amp;self, index: usize) -&gt; T?</code></h3>

Returns `.Some` of a copy of the element at `index`, or `.None` outside the list.

<h3 id="List.first"><code>pub fn first(&amp;self) -&gt; T?</code></h3>

Returns a copy of the first element, or `.None` for an empty list.

<h3 id="List.last"><code>pub fn last(&amp;self) -&gt; T?</code></h3>

Returns a copy of the last element, or `.None` for an empty list.

<h3 id="List.binary_search"><code>pub fn binary_search(&amp;self, value: &amp;T) -&gt; Result[usize, usize]</code></h3>

Searches a sorted list, returning a matching index or the insertion index.

<h3 id="List.sort"><code>pub fn sort(&amp;mut self) -&gt; void</code></h3>

Stably sorts the elements in ascending order by `Ord`, in place.

<h3 id="List.swap_remove"><code>pub fn swap_remove(&amp;mut self, index: usize) -&gt; T</code></h3>

Removes an element by moving the last one into its place; order is not preserved.

<h3 id="List.splice"><code>pub fn splice['a, I &lt; Iterable[T]](
    &amp;'a mut self,
    range: Range[usize],
    items: I,
) -&gt; ListSplice[T, I, 'a]</code></h3>

Replaces a range on drop and yields the removed elements in either direction.

<h3 id="List.resize_with"><code>pub fn resize_with[F &lt; FnMut() -&gt; T](&amp;mut self, len: usize, mut make: F) -&gt; void</code></h3>

Grows by calling make for each appended element, or truncates to len.

<h3 id="List.binary_search_by"><code>pub fn binary_search_by[F &lt; FnMut(&amp;T) -&gt; Ordering](
    &amp;self,
    mut compare: F,
) -&gt; Result[usize, usize]</code></h3>

Finds a matching index or the insertion position, with logarithmic probes.

<h3 id="List.binary_search_by_key"><code>pub fn binary_search_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](
    &amp;self,
    value: &amp;K,
    mut key: F,
) -&gt; Result[usize, usize]</code></h3>

Searches an ascending key sequence using logarithmic key probes.

<h3 id="List.partition_point"><code>pub fn partition_point[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; usize</code></h3>

Returns the boundary between a true prefix and a false suffix.

<h3 id="List.position"><code>pub fn position[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; usize?</code></h3>

Returns the first matching index, stopping at that element.

<h3 id="List.dedup_by_key"><code>pub fn dedup_by_key[K &lt; Eq, F &lt; FnMut(&amp;T) -&gt; K](&amp;mut self, mut key: F) -&gt; void</code></h3>

Keeps the first of each consecutive equal-key run, caching the last kept key.

<h3 id="List.is_sorted_by_key"><code>pub fn is_sorted_by_key[K &lt; PartialOrd, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; bool</code></h3>

True when successive keys are nondecreasing; unordered pairs are false.

<h3 id="List.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Tries to release excess storage while preserving every element.

<h3 id="List.map"><code>pub fn map[U, F &lt; FnMut(&amp;T) -&gt; U](&amp;self, mut transform: F) -&gt; List[U]</code></h3>

Returns a new list with `transform` applied to each element, in order.

<h3 id="List.flat_map"><code>pub fn flat_map[U, I &lt; Iterable[U], F &lt; FnMut(&amp;T) -&gt; I](&amp;self, mut transform: F) -&gt; List[U]</code></h3>

Applies `transform` to each element and concatenates the results, in order.

<h3 id="List.chunks"><code>pub fn chunks['a](&amp;'a self, size: usize) -&gt; List[Span[T, 'a]]</code></h3>

Returns read-only spans of consecutive pieces of `size` elements; only the last may be shorter.

<h3 id="List.windows"><code>pub fn windows['a](&amp;'a self, size: usize) -&gt; List[Span[T, 'a]]</code></h3>

Returns read-only spans of every run of `size` consecutive elements, each starting one index later.

<h3 id="List.chunks_exact"><code>pub fn chunks_exact['a](&amp;'a self, size: usize) -&gt; ChunksExact[T, 'a]</code></h3>

Lazily yields full-sized spans; `remainder` returns the short tail.

<h3 id="List.enumerate"><code>pub fn enumerate['a](&amp;'a self) -&gt; Enumerate[ListIter[T, 'a], &amp;'a T]</code></h3>

`(index, &item)` pairs, starting at zero.

<h3 id="List.span"><code>pub fn span['a](&amp;'a self) -&gt; Span[T, 'a]</code></h3>

Returns a read-only live view of this list. The span cannot outlive the list.

<h3 id="List.span_mut"><code>pub fn span_mut['a](&amp;'a mut self) -&gt; SpanMut[T, 'a]</code></h3>

Returns a mutable live view of this list. The span cannot outlive the list.

<h3 id="List.resize"><code>pub fn resize(&amp;mut self, len: usize, value: T) -&gt; void</code></h3>

Changes the length to `len`, copying `value` into new elements.

<h3 id="List.fill"><code>pub fn fill(&amp;mut self, value: T) -&gt; void</code></h3>

Replaces every element with a copy of `value`.

<h3 id="List.slice"><code>pub fn slice(&amp;self, start: usize, end: usize) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements from `start` up to `end`.

<h3 id="List.filter"><code>pub fn filter[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut keep: F) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements for which `keep` is true, in list order.

<h3 id="List.take"><code>pub fn take(&amp;self, count: usize) -&gt; List[T]</code></h3>

Returns a new list of copies of the first `count` elements, or of every element when `count` is at least `len()`.

<h3 id="List.reversed"><code>pub fn reversed(&amp;self) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements in reverse order.

<h3 id="List.zip"><code>pub fn zip[U &lt; Clone](&amp;self, other: &amp;List[U]) -&gt; List[(T, U)]</code></h3>

Returns a new list of pairs `(self[i], other[i])` for each index `i` of both lists, stopping at the shorter one.

<h3 id="List.sorted_by_key"><code>pub fn sorted_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; List[T]</code></h3>

Returns copies of the elements in ascending order of `key(element)` by `Ord`, calling `key` once per element.

<h3 id="List.group_by"><code>pub fn group_by[K &lt; Copy &amp; Eq &amp; Hash, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; Map[K, List[T]]</code></h3>

Groups copies of the elements by `key(element)`, each group in list order.

<h3 id="List.partition"><code>pub fn partition[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut keep: F) -&gt; (List[T], List[T])</code></h3>

Splits copies of the elements into those for which `keep` is true and the rest, each in list order.

<h3 id="List.find"><code>pub fn find[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; T?</code></h3>

Returns a copy of the first element for which `test` is true, in `.Some`, or `.None`.

<h3 id="List.sorted_by"><code>pub fn sorted_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, compare: F) -&gt; List[T]</code></h3>

Returns a new list in ascending order by `compare`. The sort is stable.

<h3 id="List.min_by"><code>pub fn min_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, mut compare: F) -&gt; T?</code></h3>

Returns a copy of the first minimum under compare, or None for an empty list.

<h3 id="List.max_by"><code>pub fn max_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, mut compare: F) -&gt; T?</code></h3>

Returns a copy of the last maximum under compare, or None for an empty list.

<h3 id="List.min_by_key"><code>pub fn min_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; T?</code></h3>

Returns a copy of the first element with the smallest `key` by `Ord` in `.Some`, or `.None` for an empty list.

<h3 id="List.max_by_key"><code>pub fn max_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; T?</code></h3>

Returns a copy of the last element with the largest `key` by `Ord` in `.Some`, or `.None` for an empty list.

<h3 id="List.is_sorted"><code>pub fn is_sorted(&amp;self) -&gt; bool</code></h3>

True when adjacent elements are nondecreasing, including empty lists.

<h3 id="List.starts_with"><code>pub fn starts_with(&amp;self, prefix: &amp;List[T]) -&gt; bool</code></h3>

Tests the prefix in list order, stopping at the first difference.

<h3 id="List.ends_with"><code>pub fn ends_with(&amp;self, suffix: &amp;List[T]) -&gt; bool</code></h3>

Tests the suffix in list order, stopping at the first difference.

<h3 id="List.sum"><code>pub fn sum(&amp;self) -&gt; T</code></h3>

Returns the sum of the elements, left to right.

<h3 id="List.min"><code>pub fn min(&amp;self) -&gt; T?</code></h3>

Returns a copy of the first smallest element by `Ord` in `.Some`, or `.None` for an empty list.

<h3 id="List.max"><code>pub fn max(&amp;self) -&gt; T?</code></h3>

Returns a copy of the last largest element by `Ord` in `.Some`, or `.None` for an empty list.

<h3 id="List.sorted"><code>pub fn sorted(&amp;self) -&gt; List[T]</code></h3>

Returns copies of the elements in ascending order by `Ord`.

<h3 id="List.unique"><code>pub fn unique(&amp;self) -&gt; List[T]</code></h3>

Returns clones of first occurrences, in list order.

<h3 id="List.join"><code>pub fn join(&amp;self, separator: string) -&gt; string</code></h3>

Joins each element's Display text with `separator` between elements.

<a id="ListSplice"></a>
## `ListSplice`

```hd
pub struct ListSplice[T, I < Iterable[T], 'a]:
    # private fields omitted
```

A cursor that drains a list range and, when dropped, puts the replacement items in its place.

`impl ListSplice`

<h3 id="ListSplice.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the removed sequence without changing the replacement order.

<a id="ChunksExact"></a>
## `ChunksExact`

```hd
pub struct ChunksExact[T, 'a]:
    # private fields omitted
```

A cursor over full-sized spans of a list, with a separate short tail.

`impl ChunksExact`

<h3 id="ChunksExact.remainder"><code>pub fn remainder(&amp;self) -&gt; Span[T, 'a]</code></h3>

Returns the incomplete tail, independently of cursor progress.

<h3 id="ChunksExact.rev"><code>pub fn rev(self) -&gt; Rev[Self, Span[T, 'a]]</code></h3>

Reverses only the full chunks, preserving their internal element order.

<a id="ListIter"></a>
## `ListIter`

```hd
pub struct ListIter[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `List` and yields its elements by reference.

`impl ListIter`

<h3 id="ListIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, (&amp;'a T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="ListIterMut"></a>
## `ListIterMut`

```hd
pub struct ListIterMut[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `List` mutably and yields a writable reference to each element.

<a id="ListDrain"></a>
## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.

`impl ListDrain`

<h3 id="ListDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="ListIntoIter"></a>
## `ListIntoIter`

```hd
pub struct ListIntoIter[T]:
    # private fields omitted
```

The consuming cursor of a `List`; it moves the elements out in order.

`impl ListIntoIter`

<h3 id="ListIntoIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="counts"></a>
## `counts`

```hd
pub fn counts[T < Copy & Eq & Hash](items: List[T]) -> Map[T, usize]
```

The elements that occur in `items`, each with how many times it occurs.

<a id="list_extend_run"></a>
## `list_extend_run`

```hd
pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void
```

Moves the run's items in at the end of `items` with one reservation and one copy.

## Functions

- [`collection_capacity_sum`](https://herringtondarkholme.github.io/hd-lang/std/rt/bytes.html#collection_capacity_sum)

Reference: [std.collections.list](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
