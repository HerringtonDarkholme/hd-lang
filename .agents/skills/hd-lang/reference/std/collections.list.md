# Module `std.collections.list`

`List`, a uniquely owned growable list that may hold non-copyable elements.

- [`List`](#List): A uniquely owned growable list that may hold non-copyable elements.
- [`counts`](#counts): The elements that occur in `items`, each with how many times it occurs.
- [`ListSplice`](#ListSplice): A cursor that drains a list range and, when dropped, puts the replacement items in its place.
- [`ChunksExact`](#ChunksExact): A cursor over full-sized spans of a list, with a separate short tail.
- [`ListIter`](#ListIter): A cursor that borrows a `List` and yields its elements by reference.
- [`ListIterMut`](#ListIterMut): A cursor that borrows a `List` mutably and yields a writable reference to each element.
- [`ListDrain`](#ListDrain): A borrowing cursor that moves a list range out and restores the remaining tail on drop.
- [`ListIntoIter`](#ListIntoIter): The consuming cursor of a `List`; it moves the elements out in order.
- [`list_extend_run`](#list_extend_run): Moves the run's items in at the end of `items` with one reservation and one copy.
- [`collection_capacity_sum`](spec/std/iter.md): re-export of `std.rt.bytes.collection_capacity_sum`

<a id="List"></a>
## `List`

```hd
pub struct List[T]:
    # private fields omitted
```

A uniquely owned growable list that may hold non-copyable elements.
See [std-collections.list.type](../../../spec/std/collections.md#r-std-collections.list.type).

<a id="List.new"></a>
### `List.new`

```hd
pub fn new() -> List[T]
```

Returns an empty list with no reserved element capacity.
See [std-collections.list.with-capacity](../../../spec/std/collections.md#r-std-collections.list.with-capacity).

<a id="List.with_capacity"></a>
### `List.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> List[T]
```

Returns an empty list with room for at least `capacity` elements before it grows.
See [std-collections.list.with-capacity](../../../spec/std/collections.md#r-std-collections.list.with-capacity).

<a id="List.len"></a>
### `List.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the list.
See [std-collections.list.len](../../../spec/std/collections.md#r-std-collections.list.len).

<a id="List.is_empty"></a>
### `List.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the list has no elements.
See [std-collections.list.len](../../../spec/std/collections.md#r-std-collections.list.len).

<a id="List.capacity"></a>
### `List.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of elements the current buffer can hold without growing.
See [std-collections.list.capacity](../../../spec/std/collections.md#r-std-collections.list.capacity).

<a id="List.reserve"></a>
### `List.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for at least `additional` more elements without changing the length.
See [std-collections.list.reserve](../../../spec/std/collections.md#r-std-collections.list.reserve).

<a id="List.extend"></a>
### `List.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Moves every item from `other` onto the end, in iteration order.
See [std-collections.access.extend](../../../spec/std/collections.md#r-std-collections.access.extend).

<a id="List.reverse"></a>
### `List.reverse`

```hd
pub fn reverse(&mut self) -> void
```

Reverses the order of the elements in place.
See [std-collections.list.reverse](../../../spec/std/collections.md#r-std-collections.list.reverse).
Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="List.split_off"></a>
### `List.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> List[T]
```

Moves the suffix starting at `at` into a new list, preserving this list's capacity.
See [std-collections.list.split-off](../../../spec/std/collections.md#r-std-collections.list.split-off).

<a id="List.append"></a>
### `List.append`

```hd
pub fn append(&mut self, other: &mut List[T]) -> void
```

Moves all of `other` after this list's elements, leaving `other` empty with its capacity.
See [std-collections.list.append](../../../spec/std/collections.md#r-std-collections.list.append).

<a id="List.drain"></a>
### `List.drain`

```hd
pub fn drain['a](&'a mut self, range: Range[usize]) -> ListDrain[T, 'a]
```

Borrows the list and moves the selected elements out through a cursor.
See [std-collections.list.drain](../../../spec/std/collections.md#r-std-collections.list.drain).

<a id="List.get_ref"></a>
### `List.get_ref`

```hd
pub fn get_ref['a](&'a self, index: usize) -> (&'a T)?
```

Returns a shared reference to the element at `index`, or `.None` outside the list.
See [std-collections.list.get-ref](../../../spec/std/collections.md#r-std-collections.list.get-ref).

<a id="List.get_mut"></a>
### `List.get_mut`

```hd
pub fn get_mut['a](&'a mut self, index: usize) -> (&'a mut T)?
```

Returns a mutable reference to the element at `index`, or `.None` outside the list.
See [std-collections.list.get-mut](../../../spec/std/collections.md#r-std-collections.list.get-mut).

<a id="List.first_ref"></a>
### `List.first_ref`

```hd
pub fn first_ref['a](&'a self) -> (&'a T)?
```

Returns a shared reference to the first element, or `.None` for an empty list.
See [std-collections.list.get-ref](../../../spec/std/collections.md#r-std-collections.list.get-ref).

<a id="List.first_mut"></a>
### `List.first_mut`

```hd
pub fn first_mut['a](&'a mut self) -> (&'a mut T)?
```

Returns a mutable reference to the first element, or `.None` for an empty list.
See [std-collections.list.get-mut](../../../spec/std/collections.md#r-std-collections.list.get-mut).

<a id="List.last_ref"></a>
### `List.last_ref`

```hd
pub fn last_ref['a](&'a self) -> (&'a T)?
```

Returns a shared reference to the last element, or `.None` for an empty list.
See [std-collections.list.get-ref](../../../spec/std/collections.md#r-std-collections.list.get-ref).

<a id="List.last_mut"></a>
### `List.last_mut`

```hd
pub fn last_mut['a](&'a mut self) -> (&'a mut T)?
```

Returns a mutable reference to the last element, or `.None` for an empty list.
See [std-collections.list.get-mut](../../../spec/std/collections.md#r-std-collections.list.get-mut).

<a id="List.iter"></a>
### `List.iter`

```hd
pub fn iter['a](&'a self) -> ListIter[T, 'a]
```

Returns a cursor that borrows and yields the list's elements in order.
See [std-collections.list.iter](../../../spec/std/collections.md#r-std-collections.list.iter).

<a id="List.iter_mut"></a>
### `List.iter_mut`

```hd
pub fn iter_mut['a](&'a mut self) -> ListIterMut[T, 'a]
```

Returns a cursor that borrows the list mutably and yields a writable reference to each element in order.
See [std-collections.list.iter-mut](../../../spec/std/collections.md#r-std-collections.list.iter-mut).

<a id="List.find_ref"></a>
### `List.find_ref`

```hd
pub fn find_ref[F < FnMut(&T) -> bool, 'a](&'a self, mut test: F) -> (&'a T)?
```

Returns a reference to the first element for which `test` is true, or `.None`.
See [std-collections.list.find-ref](../../../spec/std/collections.md#r-std-collections.list.find-ref).

<a id="List.any"></a>
### `List.any`

```hd
pub fn any[F < FnMut(&T) -> bool](&self, mut test: F) -> bool
```

True when `test` is true for at least one element, stopping at the first.
See [std-collections.helper.any-all](../../../spec/std/collections.md#r-std-collections.helper.any-all).

<a id="List.all"></a>
### `List.all`

```hd
pub fn all[F < FnMut(&T) -> bool](&self, mut test: F) -> bool
```

True when `test` is true for every element, stopping at the first false.
See [std-collections.helper.any-all](../../../spec/std/collections.md#r-std-collections.helper.any-all).

<a id="List.push"></a>
### `List.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Moves `value` onto the end of the list.
See [std-collections.list.push](../../../spec/std/collections.md#r-std-collections.list.push).

<a id="List.pop"></a>
### `List.pop`

```hd
pub fn pop(&mut self) -> T?
```

Moves and returns the last element, or `.None` for an empty list.
See [std-collections.list.push](../../../spec/std/collections.md#r-std-collections.list.push).

<a id="List.insert"></a>
### `List.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Moves `value` to `index` and shifts the later elements one place toward the end.
See [std-collections.list.insert](../../../spec/std/collections.md#r-std-collections.list.insert).

<a id="List.remove"></a>
### `List.remove`

```hd
pub fn remove(&mut self, index: usize) -> T
```

Moves and returns the element at `index`, shifting later elements one place toward the start.
See [std-collections.list.remove-indexed](../../../spec/std/collections.md#r-std-collections.list.remove-indexed).

<a id="List.swap"></a>
### `List.swap`

```hd
pub fn swap(&mut self, left: usize, right: usize) -> void
```

Exchanges the elements at `left` and `right` without copying either one.
See [std-collections.list.swap](../../../spec/std/collections.md#r-std-collections.list.swap).

<a id="List.truncate"></a>
### `List.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Drops every element at `len` and after; a larger `len` has no effect.
See [std-collections.list.truncate](../../../spec/std/collections.md#r-std-collections.list.truncate).

<a id="List.clear"></a>
### `List.clear`

```hd
pub fn clear(&mut self) -> void
```

Drops every element, leaving the list empty.
See [std-collections.list.truncate](../../../spec/std/collections.md#r-std-collections.list.truncate).

<a id="List.retain"></a>
### `List.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements for which `keep` is true, in order, and drops the rest.
See [std-collections.list.retain](../../../spec/std/collections.md#r-std-collections.list.retain).

<a id="List.sort_by"></a>
### `List.sort_by`

```hd
pub fn sort_by[F < FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void
```

Stably sorts the elements in ascending order by `compare`, in place.
See [std-collections.helper.sort](../../../spec/std/collections.md#r-std-collections.helper.sort).

<a id="List.sort_by_key"></a>
### `List.sort_by_key`

```hd
pub fn sort_by_key[K < Ord, F < FnMut(&T) -> K](&mut self, mut key: F) -> void
```

Stably sorts the elements by `key(element)`, calling `key` once per element.
See [std-collections.helper.sort](../../../spec/std/collections.md#r-std-collections.helper.sort).

<a id="List.contains"></a>
### `List.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

True exactly when an element equals `value`.
See [std-collections.helper.contains-borrowed](../../../spec/std/collections.md#r-std-collections.helper.contains-borrowed).

<a id="List.index_of"></a>
### `List.index_of`

```hd
pub fn index_of(&self, value: &T) -> usize?
```

Returns the index of the first equal element, or `.None`.
See [std-collections.helper.contains-borrowed](../../../spec/std/collections.md#r-std-collections.helper.contains-borrowed).

<a id="List.dedup"></a>
### `List.dedup`

```hd
pub fn dedup(&mut self) -> void
```

Removes consecutive equal elements, keeping the first in each run.
See [std-collections.helper.dedup-in-place](../../../spec/std/collections.md#r-std-collections.helper.dedup-in-place).

<a id="List.filled"></a>
### `List.filled`

```hd
pub fn filled(count: usize, value: T) -> List[T]
```

A new list of `count` copies of `value`: one allocation.
See [std-collections.list.filled.clone-elements](../../../spec/std/collections.md#r-std-collections.list.filled.clone-elements).

<a id="List.get"></a>
### `List.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns `.Some` of a copy of the element at `index`, or `.None` outside the list.
See [std-collections.access.get-copy.clone-elements](../../../spec/std/collections.md#r-std-collections.access.get-copy.clone-elements).

<a id="List.first"></a>
### `List.first`

```hd
pub fn first(&self) -> T?
```

Returns a copy of the first element, or `.None` for an empty list.
See [std-collections.access.first-last-copy.clone-elements](../../../spec/std/collections.md#r-std-collections.access.first-last-copy.clone-elements).

<a id="List.last"></a>
### `List.last`

```hd
pub fn last(&self) -> T?
```

Returns a copy of the last element, or `.None` for an empty list.
See [std-collections.access.first-last-copy.clone-elements](../../../spec/std/collections.md#r-std-collections.access.first-last-copy.clone-elements).

<a id="List.binary_search"></a>
### `List.binary_search`

```hd
pub fn binary_search(&self, value: &T) -> Result[usize, usize]
```

Searches a sorted list, returning a matching index or the insertion index.
See [std-collections.list.binary-search](../../../spec/std/collections.md#r-std-collections.list.binary-search).

<a id="List.sort"></a>
### `List.sort`

```hd
pub fn sort(&mut self) -> void
```

Stably sorts the elements in ascending order by `Ord`, in place.
See [std-collections.helper.sort](../../../spec/std/collections.md#r-std-collections.helper.sort).

<a id="List.swap_remove"></a>
### `List.swap_remove`

```hd
pub fn swap_remove(&mut self, index: usize) -> T
```

Removes an element by moving the last one into its place; order is not preserved.
See [std-collections.list.swap-remove](../../../spec/std/collections.md#r-std-collections.list.swap-remove).

<a id="List.splice"></a>
### `List.splice`

```hd
pub fn splice['a, I < Iterable[T]](
    &'a mut self,
    range: Range[usize],
    items: I,
) -> ListSplice[T, I, 'a]
```

Replaces a range on drop and yields the removed elements in either direction.
See [std-collections.list.splice](../../../spec/std/collections.md#r-std-collections.list.splice).

<a id="List.resize_with"></a>
### `List.resize_with`

```hd
pub fn resize_with[F < FnMut() -> T](&mut self, len: usize, mut make: F) -> void
```

Grows by calling make for each appended element, or truncates to len.
See [std-collections.list.resize-with](../../../spec/std/collections.md#r-std-collections.list.resize-with).

<a id="List.binary_search_by"></a>
### `List.binary_search_by`

```hd
pub fn binary_search_by[F < FnMut(&T) -> Ordering](
    &self,
    mut compare: F,
) -> Result[usize, usize]
```

Finds a matching index or the insertion position, with logarithmic probes.
See [std-collections.list.binary-search-by](../../../spec/std/collections.md#r-std-collections.list.binary-search-by).

<a id="List.binary_search_by_key"></a>
### `List.binary_search_by_key`

```hd
pub fn binary_search_by_key[K < Ord, F < FnMut(&T) -> K](
    &self,
    value: &K,
    mut key: F,
) -> Result[usize, usize]
```

Searches an ascending key sequence using logarithmic key probes.
See [std-collections.list.binary-search-by-key](../../../spec/std/collections.md#r-std-collections.list.binary-search-by-key).

<a id="List.partition_point"></a>
### `List.partition_point`

```hd
pub fn partition_point[F < FnMut(&T) -> bool](&self, mut test: F) -> usize
```

Returns the boundary between a true prefix and a false suffix.
See [std-collections.list.partition-point](../../../spec/std/collections.md#r-std-collections.list.partition-point).

<a id="List.position"></a>
### `List.position`

```hd
pub fn position[F < FnMut(&T) -> bool](&self, mut test: F) -> usize?
```

Returns the first matching index, stopping at that element.
See [std-collections.list.position](../../../spec/std/collections.md#r-std-collections.list.position).

<a id="List.dedup_by_key"></a>
### `List.dedup_by_key`

```hd
pub fn dedup_by_key[K < Eq, F < FnMut(&T) -> K](&mut self, mut key: F) -> void
```

Keeps the first of each consecutive equal-key run, caching the last kept key.
See [std-collections.list.dedup-by-key](../../../spec/std/collections.md#r-std-collections.list.dedup-by-key).

<a id="List.is_sorted_by_key"></a>
### `List.is_sorted_by_key`

```hd
pub fn is_sorted_by_key[K < PartialOrd, F < FnMut(&T) -> K](&self, mut key: F) -> bool
```

True when successive keys are nondecreasing; unordered pairs are false.
See [std-collections.list.is-sorted-by-key](../../../spec/std/collections.md#r-std-collections.list.is-sorted-by-key).

<a id="List.shrink_to_fit"></a>
### `List.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Tries to release excess storage while preserving every element.
See [std-collections.list.shrink-to-fit](../../../spec/std/collections.md#r-std-collections.list.shrink-to-fit).

<a id="List.map"></a>
### `List.map`

```hd
pub fn map[U, F < FnMut(&T) -> U](&self, mut transform: F) -> List[U]
```

Returns a new list with `transform` applied to each element, in order.
See [std-collections.list.map](../../../spec/std/collections.md#r-std-collections.list.map).

<a id="List.flat_map"></a>
### `List.flat_map`

```hd
pub fn flat_map[U, I < Iterable[U], F < FnMut(&T) -> I](&self, mut transform: F) -> List[U]
```

Applies `transform` to each element and concatenates the results, in order.
See [std-collections.list.flat-map](../../../spec/std/collections.md#r-std-collections.list.flat-map).

<a id="List.chunks"></a>
### `List.chunks`

```hd
pub fn chunks['a](&'a self, size: usize) -> List[Span[T, 'a]]
```

Returns read-only spans of consecutive pieces of `size` elements; only the last may be shorter.
See [std-collections.list.chunks-spans](../../../spec/std/collections.md#r-std-collections.list.chunks-spans).

<a id="List.windows"></a>
### `List.windows`

```hd
pub fn windows['a](&'a self, size: usize) -> List[Span[T, 'a]]
```

Returns read-only spans of every run of `size` consecutive elements, each starting one index later.
See [std-collections.list.windows](../../../spec/std/collections.md#r-std-collections.list.windows).

<a id="List.chunks_exact"></a>
### `List.chunks_exact`

```hd
pub fn chunks_exact['a](&'a self, size: usize) -> ChunksExact[T, 'a]
```

Lazily yields full-sized spans; `remainder` returns the short tail.
See [std-collections.list.chunks-exact](../../../spec/std/collections.md#r-std-collections.list.chunks-exact).

<a id="List.enumerate"></a>
### `List.enumerate`

```hd
pub fn enumerate['a](&'a self) -> Enumerate[ListIter[T, 'a], &'a T]
```

`(index, &item)` pairs, starting at zero.
See [std-collections.list.enumerate](../../../spec/std/collections.md#r-std-collections.list.enumerate).

<a id="List.span"></a>
### `List.span`

```hd
pub fn span['a](&'a self) -> Span[T, 'a]
```

Returns a read-only live view of this list. The span cannot outlive the list.
See [std-collections.list.span](../../../spec/std/collections.md#r-std-collections.list.span).

<a id="List.span_mut"></a>
### `List.span_mut`

```hd
pub fn span_mut['a](&'a mut self) -> SpanMut[T, 'a]
```

Returns a mutable live view of this list. The span cannot outlive the list.
See [std-collections.list.span-mut](../../../spec/std/collections.md#r-std-collections.list.span-mut).

<a id="List.resize"></a>
### `List.resize`

```hd
pub fn resize(&mut self, len: usize, value: T) -> void
```

Changes the length to `len`, copying `value` into new elements.
See [std-collections.list.resize.clone-elements](../../../spec/std/collections.md#r-std-collections.list.resize.clone-elements).

<a id="List.fill"></a>
### `List.fill`

```hd
pub fn fill(&mut self, value: T) -> void
```

Replaces every element with a copy of `value`.
See [std-collections.list.fill.clone-elements](../../../spec/std/collections.md#r-std-collections.list.fill.clone-elements).

<a id="List.slice"></a>
### `List.slice`

```hd
pub fn slice(&self, start: usize, end: usize) -> List[T]
```

Returns a new list of copies of the elements from `start` up to `end`.
See [std-collections.list.slice.clone-elements](../../../spec/std/collections.md#r-std-collections.list.slice.clone-elements).

<a id="List.filter"></a>
### `List.filter`

```hd
pub fn filter[F < FnMut(&T) -> bool](&self, mut keep: F) -> List[T]
```

Returns a new list of copies of the elements for which `keep` is true, in list order.
See [std-collections.list.filter.clone-elements](../../../spec/std/collections.md#r-std-collections.list.filter.clone-elements).

<a id="List.take"></a>
### `List.take`

```hd
pub fn take(&self, count: usize) -> List[T]
```

Returns a new list of copies of the first `count` elements, or of every element when `count` is at least `len()`.
See [std-collections.access.take.clone-elements](../../../spec/std/collections.md#r-std-collections.access.take.clone-elements).

<a id="List.reversed"></a>
### `List.reversed`

```hd
pub fn reversed(&self) -> List[T]
```

Returns a new list of copies of the elements in reverse order.
See [std-collections.access.reversed.clone-elements](../../../spec/std/collections.md#r-std-collections.access.reversed.clone-elements).

<a id="List.zip"></a>
### `List.zip`

```hd
pub fn zip[U < Clone](&self, other: &List[U]) -> List[(T, U)]
```

Returns a new list of pairs `(self[i], other[i])` for each index `i` of both lists, stopping at the shorter one.
See [std-collections.list.zip.clone-elements](../../../spec/std/collections.md#r-std-collections.list.zip.clone-elements).

<a id="List.sorted_by_key"></a>
### `List.sorted_by_key`

```hd
pub fn sorted_by_key[K < Ord, F < FnMut(&T) -> K](&self, mut key: F) -> List[T]
```

Returns copies of the elements in ascending order of `key(element)` by `Ord`, calling `key` once per element.
See [std-collections.list.sorted-by-key.clone-elements](../../../spec/std/collections.md#r-std-collections.list.sorted-by-key.clone-elements).

<a id="List.group_by"></a>
### `List.group_by`

```hd
pub fn group_by[K < Copy & Eq & Hash, F < FnMut(&T) -> K](&self, mut key: F) -> Map[K, List[T]]
```

Groups copies of the elements by `key(element)`, each group in list order.
See [std-collections.list.group-by.clone-elements](../../../spec/std/collections.md#r-std-collections.list.group-by.clone-elements).

<a id="List.partition"></a>
### `List.partition`

```hd
pub fn partition[F < FnMut(&T) -> bool](&self, mut keep: F) -> (List[T], List[T])
```

Splits copies of the elements into those for which `keep` is true and the rest, each in list order.
See [std-collections.list.partition.clone-elements](../../../spec/std/collections.md#r-std-collections.list.partition.clone-elements).

<a id="List.find"></a>
### `List.find`

```hd
pub fn find[F < FnMut(&T) -> bool](&self, mut test: F) -> T?
```

Returns a copy of the first element for which `test` is true, in `.Some`, or `.None`.
See [std-collections.list.find.clone-elements](../../../spec/std/collections.md#r-std-collections.list.find.clone-elements).

<a id="List.sorted_by"></a>
### `List.sorted_by`

```hd
pub fn sorted_by[F < FnMut(&T, &T) -> Ordering](&self, compare: F) -> List[T]
```

Returns a new list in ascending order by `compare`. The sort is stable.
See [std-collections.list.sorted-by.clone-elements](../../../spec/std/collections.md#r-std-collections.list.sorted-by.clone-elements).

<a id="List.min_by"></a>
### `List.min_by`

```hd
pub fn min_by[F < FnMut(&T, &T) -> Ordering](&self, mut compare: F) -> T?
```

Returns a copy of the first minimum under compare, or None for an empty list.
See [std-collections.list.min-by.clone-elements](../../../spec/std/collections.md#r-std-collections.list.min-by.clone-elements).

<a id="List.max_by"></a>
### `List.max_by`

```hd
pub fn max_by[F < FnMut(&T, &T) -> Ordering](&self, mut compare: F) -> T?
```

Returns a copy of the last maximum under compare, or None for an empty list.
See [std-collections.list.max-by.clone-elements](../../../spec/std/collections.md#r-std-collections.list.max-by.clone-elements).

<a id="List.min_by_key"></a>
### `List.min_by_key`

```hd
pub fn min_by_key[K < Ord, F < FnMut(&T) -> K](&self, mut key: F) -> T?
```

Returns a copy of the first element with the smallest `key` by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.min-by-key.clone-elements](../../../spec/std/collections.md#r-std-collections.list.min-by-key.clone-elements).

<a id="List.max_by_key"></a>
### `List.max_by_key`

```hd
pub fn max_by_key[K < Ord, F < FnMut(&T) -> K](&self, mut key: F) -> T?
```

Returns a copy of the last element with the largest `key` by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.max-by-key.clone-elements](../../../spec/std/collections.md#r-std-collections.list.max-by-key.clone-elements).

<a id="List.is_sorted"></a>
### `List.is_sorted`

```hd
pub fn is_sorted(&self) -> bool
```

True when adjacent elements are nondecreasing, including empty lists.
See [std-collections.list.is-sorted](../../../spec/std/collections.md#r-std-collections.list.is-sorted).

<a id="List.starts_with"></a>
### `List.starts_with`

```hd
pub fn starts_with(&self, prefix: &List[T]) -> bool
```

Tests the prefix in list order, stopping at the first difference.
See [std-collections.list.starts-with](../../../spec/std/collections.md#r-std-collections.list.starts-with).

<a id="List.ends_with"></a>
### `List.ends_with`

```hd
pub fn ends_with(&self, suffix: &List[T]) -> bool
```

Tests the suffix in list order, stopping at the first difference.
See [std-collections.list.ends-with](../../../spec/std/collections.md#r-std-collections.list.ends-with).

<a id="List.sum"></a>
### `List.sum`

```hd
pub fn sum(&self) -> T
```

Returns the sum of the elements, left to right.
See [std-collections.list.sum](../../../spec/std/collections.md#r-std-collections.list.sum).

<a id="List.min"></a>
### `List.min`

```hd
pub fn min(&self) -> T?
```

Returns a copy of the first smallest element by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.min.clone-elements](../../../spec/std/collections.md#r-std-collections.list.min.clone-elements).

<a id="List.max"></a>
### `List.max`

```hd
pub fn max(&self) -> T?
```

Returns a copy of the last largest element by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.max.clone-elements](../../../spec/std/collections.md#r-std-collections.list.max.clone-elements).

<a id="List.sorted"></a>
### `List.sorted`

```hd
pub fn sorted(&self) -> List[T]
```

Returns copies of the elements in ascending order by `Ord`.
See [std-collections.list.sorted.clone-elements](../../../spec/std/collections.md#r-std-collections.list.sorted.clone-elements).

<a id="List.unique"></a>
### `List.unique`

```hd
pub fn unique(&self) -> List[T]
```

Returns copies of the elements with each one after its first occurrence dropped, in list order.
See [std-collections.list.unique.clone-elements](../../../spec/std/collections.md#r-std-collections.list.unique.clone-elements).

<a id="List.join"></a>
### `List.join`

```hd
pub fn join(&self, separator: string) -> string
```

Joins each element's Display text with `separator` between elements.
See [std-collections.list.join](../../../spec/std/collections.md#r-std-collections.list.join).

<a id="counts"></a>
## `counts`

```hd
pub fn counts[T < Copy & Eq & Hash](items: List[T]) -> Map[T, usize]
```

The elements that occur in `items`, each with how many times it occurs.
See [std-collections.list.counts](../../../spec/std/collections.md#r-std-collections.list.counts).

<a id="ListSplice"></a>
## `ListSplice`

```hd
pub struct ListSplice[T, I < Iterable[T], 'a]:
    # private fields omitted
```

A cursor that drains a list range and, when dropped, puts the replacement items in its place.
See [std-collections.list.splice](../../../spec/std/collections.md#r-std-collections.list.splice).

<a id="ListSplice.rev"></a>
### `ListSplice.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the removed sequence without changing the replacement order.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ChunksExact"></a>
## `ChunksExact`

```hd
pub struct ChunksExact[T, 'a]:
    # private fields omitted
```

A cursor over full-sized spans of a list, with a separate short tail.
See [std-collections.list.chunks-exact](../../../spec/std/collections.md#r-std-collections.list.chunks-exact).

<a id="ChunksExact.remainder"></a>
### `ChunksExact.remainder`

```hd
pub fn remainder(&self) -> Span[T, 'a]
```

Returns the incomplete tail, independently of cursor progress.
See [std-collections.list.chunks-exact](../../../spec/std/collections.md#r-std-collections.list.chunks-exact).

<a id="ChunksExact.rev"></a>
### `ChunksExact.rev`

```hd
pub fn rev(self) -> Rev[Self, Span[T, 'a]]
```

Reverses only the full chunks, preserving their internal element order.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ListIter"></a>
## `ListIter`

```hd
pub struct ListIter[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `List` and yields its elements by reference.
See [std-collections.list.iter](../../../spec/std/collections.md#r-std-collections.list.iter).

<a id="ListIter.rev"></a>
### `ListIter.rev`

```hd
pub fn rev(self) -> Rev[Self, (&'a T)]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ListIterMut"></a>
## `ListIterMut`

```hd
pub struct ListIterMut[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `List` mutably and yields a writable reference to each element.
See [std-collections.list.iter-mut](../../../spec/std/collections.md#r-std-collections.list.iter-mut).

<a id="ListDrain"></a>
## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.
See [std-collections.list.drain](../../../spec/std/collections.md#r-std-collections.list.drain).

<a id="ListDrain.rev"></a>
### `ListDrain.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ListIntoIter"></a>
## `ListIntoIter`

```hd
pub struct ListIntoIter[T]:
    # private fields omitted
```

The consuming cursor of a `List`; it moves the elements out in order.
See [std-collections.list.into-iter](../../../spec/std/collections.md#r-std-collections.list.into-iter).

<a id="ListIntoIter.rev"></a>
### `ListIntoIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="list_extend_run"></a>
## `list_extend_run`

```hd
pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void
```

Moves the run's items in at the end of `items` with one reservation and one copy.
See [std-collections.list.literal](../../../spec/std/collections.md#r-std-collections.list.literal).

Reference: [std.collections.list](spec/std/collections.md)
