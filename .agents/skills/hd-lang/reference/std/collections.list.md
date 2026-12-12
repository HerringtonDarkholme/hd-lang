# Module `std.collections.list`

The `List` methods written in hd: sums, sorting, searching, grouping and `counts`.

- [`before`](#before)
- [`counts`](#counts): How many times each element occurs.
- [`ListDrain`](#ListDrain): A borrowed range drain that restores the unselected tail on drop.
- [`list_room`](#list_room)
- [`ListSplice`](#ListSplice): A borrowing splice cursor; replacement is consumed when it is dropped.
- [`ChunksExact`](#ChunksExact): A lazy cursor over full-sized snapshot views, with a separate short tail.
- [`List`](#List)

<a id="before"></a>
## `before`

```hd
pub fn before[T < Ord](left: T, right: T) -> bool
```

<a id="counts"></a>
## `counts`

```hd
pub fn counts[T < Eq & Hash](items: List[T]) -> Map[T, usize]
```

How many times each element occurs.
See [std-collections.counts.decl](../../../spec/std/collections.md#r-std-collections.counts.decl).

<a id="ListDrain"></a>
## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowed range drain that restores the unselected tail on drop.
See [std-collections.list.drain](../../../spec/std/collections.md#r-std-collections.list.drain).

<a id="ListDrain.rev"></a>
### `ListDrain.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="list_room"></a>
## `list_room`

```hd
pub fn list_room[T](items: &mut List[T], extra: usize, most: usize) -> void
```

<a id="ListSplice"></a>
## `ListSplice`

```hd
pub struct ListSplice[T, I < ?Copy & Iterable[T], 'a]:
    # private fields omitted
```

A borrowing splice cursor; replacement is consumed when it is dropped.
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
pub struct ChunksExact[T]:
    # private fields omitted
```

A lazy cursor over full-sized snapshot views, with a separate short tail.
See [std-collections.list.chunks-exact](../../../spec/std/collections.md#r-std-collections.list.chunks-exact).

<a id="ChunksExact.remainder"></a>
### `ChunksExact.remainder`

```hd
pub fn remainder(&self) -> ListView[T]
```

Returns the original incomplete tail, independently of cursor progress.
See [std-collections.list.chunks-exact-remainder](../../../spec/std/collections.md#r-std-collections.list.chunks-exact-remainder).

<a id="ChunksExact.rev"></a>
### `ChunksExact.rev`

```hd
pub fn rev(self) -> Rev[Self, ListView[T]]
```

Reverses only the full chunks, preserving their internal element order.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="List"></a>
## `List`

```hd
impl[T < Copy] List[T]
```

<a id="List.swap_remove"></a>
### `List.swap_remove`

```hd
pub fn swap_remove(&mut self, index: usize) -> T
```

Removes an element by replacing it with the last; order is not preserved.
See [std-collections.list.swap-remove](../../../spec/std/collections.md#r-std-collections.list.swap-remove).

<a id="List.splice"></a>
### `List.splice`

```hd
pub fn splice['a, I < ?Copy & Iterable[T]](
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
pub fn resize_with[F < ?Copy & FnMut() -> T](&mut self, len: usize, mut make: F) -> void
```

Grows by calling make for each appended element, or truncates to len.
See [std-collections.list.resize-with](../../../spec/std/collections.md#r-std-collections.list.resize-with).

<a id="List.binary_search_by"></a>
### `List.binary_search_by`

```hd
pub fn binary_search_by[F < ?Copy & FnMut(&T) -> Ordering](
    &self,
    mut compare: F,
) -> Result[usize, usize]
```

Finds a matching index or the insertion position, with logarithmic probes.
See [std-collections.list.binary-search-by](../../../spec/std/collections.md#r-std-collections.list.binary-search-by).

<a id="List.binary_search_by_key"></a>
### `List.binary_search_by_key`

```hd
pub fn binary_search_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](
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
pub fn partition_point[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> usize
```

Returns the boundary between a true prefix and a false suffix.
See [std-collections.list.partition-point](../../../spec/std/collections.md#r-std-collections.list.partition-point).

<a id="List.position"></a>
### `List.position`

```hd
pub fn position[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> usize?
```

Returns the first matching index, stopping at that element.
See [std-collections.list.position](../../../spec/std/collections.md#r-std-collections.list.position).

<a id="List.min_by"></a>
### `List.min_by`

```hd
pub fn min_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&self, mut compare: F) -> T?
```

Returns the first minimum under compare, or None for an empty list.
See [std-collections.list.min-by](../../../spec/std/collections.md#r-std-collections.list.min-by).

<a id="List.max_by"></a>
### `List.max_by`

```hd
pub fn max_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&self, mut compare: F) -> T?
```

Returns the last maximum under compare, or None for an empty list.
See [std-collections.list.max-by](../../../spec/std/collections.md#r-std-collections.list.max-by).

<a id="List.dedup_by_key"></a>
### `List.dedup_by_key`

```hd
pub fn dedup_by_key[K < Eq, F < ?Copy & FnMut(&T) -> K](&mut self, mut key: F) -> void
```

Keeps the first of each consecutive equal-key run, caching the last kept key.
See [std-collections.list.dedup-by-key](../../../spec/std/collections.md#r-std-collections.list.dedup-by-key).

<a id="List.is_sorted_by_key"></a>
### `List.is_sorted_by_key`

```hd
pub fn is_sorted_by_key[K < PartialOrd, F < ?Copy & FnMut(&T) -> K](&self, mut key: F) -> bool
```

True when successive keys are nondecreasing; unordered pairs are false.
See [std-collections.list.is-sorted-by-key](../../../spec/std/collections.md#r-std-collections.list.is-sorted-by-key).

<a id="List.chunks_exact"></a>
### `List.chunks_exact`

```hd
pub fn chunks_exact(&self, size: usize) -> ChunksExact[T]
```

Lazily yields full-sized snapshot views; remainder returns the short tail.
See [std-collections.list.chunks-exact](../../../spec/std/collections.md#r-std-collections.list.chunks-exact).

<a id="List.len"></a>
### `List.len`

```hd
pub fn len(self) -> usize
```

Returns the number of items.
See [std-collections.core.methods](../../../spec/std/collections.md#r-std-collections.core.methods).

<a id="List.push"></a>
### `List.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Appends `value` after the last item.
See [std-collections.core.changing-ref](../../../spec/std/collections.md#r-std-collections.core.changing-ref).

<a id="List.with_capacity"></a>
### `List.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> List[T]
```

Returns an empty list with room for at least `capacity` elements.
See [std-collections.list.with-capacity](../../../spec/std/collections.md#r-std-collections.list.with-capacity).

<a id="List.reserve"></a>
### `List.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for `additional` elements without changing the length.
See [std-collections.list.reserve](../../../spec/std/collections.md#r-std-collections.list.reserve).

<a id="List.capacity"></a>
### `List.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of elements this buffer can hold before growing.
See [std-collections.list.capacity](../../../spec/std/collections.md#r-std-collections.list.capacity).

<a id="List.shrink_to_fit"></a>
### `List.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Tries to release excess storage while preserving every element.
See [std-collections.list.shrink-to-fit](../../../spec/std/collections.md#r-std-collections.list.shrink-to-fit).

<a id="List.truncate"></a>
### `List.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Removes elements after `len`; a greater length has no effect.
See [std-collections.list.truncate](../../../spec/std/collections.md#r-std-collections.list.truncate).

<a id="List.split_off"></a>
### `List.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> List[T]
```

Splits off the suffix starting at `at` into a new list.
See [std-collections.list.split-off](../../../spec/std/collections.md#r-std-collections.list.split-off).

<a id="List.append"></a>
### `List.append`

```hd
pub fn append(&mut self, other: &mut List[T]) -> void
```

Appends every element of `other`, leaving `other` empty.
See [std-collections.list.append](../../../spec/std/collections.md#r-std-collections.list.append).

<a id="List.drain"></a>
### `List.drain`

```hd
pub fn drain['a](&'a mut self, range: Range[usize]) -> ListDrain[T, 'a]
```

Borrows this list and yields the selected range, restoring the tail on drop.
See [std-collections.list.drain](../../../spec/std/collections.md#r-std-collections.list.drain).

<a id="List.resize"></a>
### `List.resize`

```hd
pub fn resize(&mut self, len: usize, value: T) -> void
```

Changes the length to `len`, copying `value` into new elements.
See [std-collections.list.resize](../../../spec/std/collections.md#r-std-collections.list.resize).

<a id="List.fill"></a>
### `List.fill`

```hd
pub fn fill(&mut self, value: T) -> void
```

Replaces every element with a copy of `value`.
See [std-collections.list.fill](../../../spec/std/collections.md#r-std-collections.list.fill).

<a id="List.reverse"></a>
### `List.reverse`

```hd
pub fn reverse(&mut self) -> void
```

Reverses the elements in place.
See [std-collections.list.reverse](../../../spec/std/collections.md#r-std-collections.list.reverse).
Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="List.slice"></a>
### `List.slice`

```hd
pub fn slice(&self, start: usize, end: usize) -> List[T]
```

Returns a new list containing elements from `start` up to `end`.
See [std-collections.list.slice](../../../spec/std/collections.md#r-std-collections.list.slice).

<a id="List.pop"></a>
### `List.pop`

```hd
pub fn pop(&mut self) -> T?
```

Removes and returns the last item, or `.None` for an empty list.
See [std-collections.list.pop](../../../spec/std/collections.md#r-std-collections.list.pop).

<a id="List.insert"></a>
### `List.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Puts `value` at `index` and moves the later items up one place; `index == len()` appends.
See [std-collections.list.insert](../../../spec/std/collections.md#r-std-collections.list.insert).

<a id="List.remove"></a>
### `List.remove`

```hd
pub fn remove(&mut self, index: usize) -> T
```

Removes and returns the item at `index`, moving the later items down one place.
See [std-collections.list.remove-indexed](../../../spec/std/collections.md#r-std-collections.list.remove-indexed).

<a id="List.clear"></a>
### `List.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every item, so `len()` is 0 after it.
See [std-collections.list.clear](../../../spec/std/collections.md#r-std-collections.list.clear).

<a id="List.map"></a>
### `List.map`

```hd
pub fn map[U, F < ?Copy & FnMut(&T) -> U](&self, mut transform: F) -> List[U]
```

Returns a new list with `transform` applied to each element, in order.
See [std-iter.method.map](../../../spec/std/iter.md#r-std-iter.method.map).

<a id="List.filter"></a>
### `List.filter`

```hd
pub fn filter[F < ?Copy & FnMut(&T) -> bool](&self, mut keep: F) -> List[T]
```

Returns a new list of the elements for which `keep` is true, in list order.
See [std-collections.access.filter](../../../spec/std/collections.md#r-std-collections.access.filter).

<a id="List.get"></a>
### `List.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns `.Some` of a copy of the element at `index`, or `.None` when `index` is not less than `len()`. It never panics.
See [std-collections.access.get-copy](../../../spec/std/collections.md#r-std-collections.access.get-copy).

<a id="List.is_empty"></a>
### `List.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the list has no elements.
See [std-collections.access.is-empty](../../../spec/std/collections.md#r-std-collections.access.is-empty).

<a id="List.take"></a>
### `List.take`

```hd
pub fn take(&self, count: usize) -> List[T]
```

Returns a new list of the first `count` elements, or of every element when `count` is at least `len()`.
See [std-collections.access.take](../../../spec/std/collections.md#r-std-collections.access.take).

<a id="List.extend"></a>
### `List.extend`

```hd
pub fn extend(&mut self, other: List[T]) -> void
```

Appends each element of `other` to the list, in order, as `push` does.
See [std-collections.access.extend](../../../spec/std/collections.md#r-std-collections.access.extend).

<a id="List.first"></a>
### `List.first`

```hd
pub fn first(&self) -> T?
```

Returns a copy of the first element in `.Some`, or `.None` for an empty list.
See [std-collections.access.first-last-copy](../../../spec/std/collections.md#r-std-collections.access.first-last-copy).

<a id="List.last"></a>
### `List.last`

```hd
pub fn last(&self) -> T?
```

Returns a copy of the last element in `.Some`, or `.None` for an empty list.
See [std-collections.access.first-last-copy](../../../spec/std/collections.md#r-std-collections.access.first-last-copy).

<a id="List.reversed"></a>
### `List.reversed`

```hd
pub fn reversed(&self) -> List[T]
```

Returns a new list of the elements in reverse order.
See [std-collections.access.reversed](../../../spec/std/collections.md#r-std-collections.access.reversed).
Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="List.sort_by"></a>
### `List.sort_by`

```hd
pub fn sort_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void
```

Sorts the list in ascending order by `compare`, in place. The sort is stable.
See [std-collections.helper.sort-by](../../../spec/std/collections.md#r-std-collections.helper.sort-by).

<a id="List.sort_by_key"></a>
### `List.sort_by_key`

```hd
pub fn sort_by_key[K < Copy & Ord, F < ?Copy & FnMut(&T) -> K](&mut self, key: F) -> void
```

Sorts the list in ascending order of `key(element)` by `Ord`, in place, calling `key` once per element. The sort is stable.
See [std-collections.helper.sort-by-key](../../../spec/std/collections.md#r-std-collections.helper.sort-by-key).

<a id="List.retain"></a>
### `List.retain`

```hd
pub fn retain[F < ?Copy & FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements for which `keep` is true, in list order, in place; `keep` runs once per element, in order.
See [std-collections.helper.retain](../../../spec/std/collections.md#r-std-collections.helper.retain).

<a id="List.swap"></a>
### `List.swap`

```hd
pub fn swap(&mut self, a: usize, b: usize) -> void
```

Exchanges the elements at `a` and `b`; either index out of range panics with `index-out-of-bounds`.
See [std-collections.helper.swap](../../../spec/std/collections.md#r-std-collections.helper.swap).

<a id="List.chunks"></a>
### `List.chunks`

```hd
pub fn chunks(&self, size: usize) -> List[ListView[T]]
```

Returns read-only views in consecutive pieces of `size` elements; only the last may be shorter.
See [std-collections.list.chunks.views](../../../spec/std/collections.md#r-std-collections.list.chunks.views).

<a id="List.zip"></a>
### `List.zip`

```hd
pub fn zip[U](&self, other: List[U]) -> List[(T, U)]
```

Returns a new list of pairs `(self[i], other[i])` for each index `i` of both lists, stopping at the shorter one.
See [std-collections.access.zip](../../../spec/std/collections.md#r-std-collections.access.zip).

<a id="List.sorted_by_key"></a>
### `List.sorted_by_key`

```hd
pub fn sorted_by_key[K < Copy & Ord, F < ?Copy & FnMut(&T) -> K](&self, mut key: F) -> List[T]
```

Returns the elements in ascending order of `key(element)` by `Ord`, calling `key` once per element.
See [std-collections.helper.sorted-by-key](../../../spec/std/collections.md#r-std-collections.helper.sorted-by-key).

<a id="List.group_by"></a>
### `List.group_by`

```hd
pub fn group_by[K < Eq & Hash, F < ?Copy & FnMut(&T) -> K](
    &self,
    mut key: F,
) -> Map[K, List[T]]
```

Groups the elements by `key(element)`, each group in list order.
See [std-collections.helper.group-by](../../../spec/std/collections.md#r-std-collections.helper.group-by).

<a id="List.partition"></a>
### `List.partition`

```hd
pub fn partition[F < ?Copy & FnMut(&T) -> bool](&self, mut keep: F) -> (List[T], List[T])
```

Splits the list into the elements for which `keep` is true and the rest, each in list order.
See [std-collections.helper.partition](../../../spec/std/collections.md#r-std-collections.helper.partition).

<a id="List.any"></a>
### `List.any`

```hd
pub fn any[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> bool
```

True when `test` is true for at least one element, stopping at the first.
See [std-collections.helper.any-all](../../../spec/std/collections.md#r-std-collections.helper.any-all).

<a id="List.all"></a>
### `List.all`

```hd
pub fn all[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> bool
```

True when `test` is true for every element, stopping at the first false.
See [std-collections.helper.any-all](../../../spec/std/collections.md#r-std-collections.helper.any-all).

<a id="List.find"></a>
### `List.find`

```hd
pub fn find[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> T?
```

Returns a copy of the first element for which `test` is true, in `.Some`, or `.None`.
See [std-collections.helper.find-copy](../../../spec/std/collections.md#r-std-collections.helper.find-copy).

<a id="List.flat_map"></a>
### `List.flat_map`

```hd
pub fn flat_map[U, I < ?Copy & Iterable[U], F < ?Copy & FnMut(&T) -> I](
    &self,
    mut transform: F,
) -> List[U]
```

Applies `transform` to each element and concatenates the results, in order.
See [std-collections.helper.flat-map.iterable-borrow](../../../spec/std/collections.md#r-std-collections.helper.flat-map.iterable-borrow).

<a id="List.windows"></a>
### `List.windows`

```hd
pub fn windows(&self, size: usize) -> List[ListView[T]]
```

Returns read-only views of every run of `size` consecutive elements, each starting one index later.
See [std-collections.helper.windows.views](../../../spec/std/collections.md#r-std-collections.helper.windows.views).

<a id="List.iter"></a>
### `List.iter`

```hd
pub fn iter['a](&'a self) -> SpanIter[T, 'a]
```

Borrows the items in order, leaving the list usable after the cursor's last use.
See [std-iter.list.iter.borrow](../../../spec/std/iter.md#r-std-iter.list.iter.borrow).

<a id="List.enumerate"></a>
### `List.enumerate`

```hd
pub fn enumerate['a](&'a self) -> Enumerate[SpanIter[T, 'a], &'a T]
```

Borrows `(index, item)` pairs, starting at zero.
See [std-iter.list.enumerate.references](../../../spec/std/iter.md#r-std-iter.list.enumerate.references).

<a id="List.view"></a>
### `List.view`

```hd
pub fn view(&self, start: usize, end: usize) -> ListView[T]
```

A read-only window on the elements from `start` up to `end`, with no copy.
See [std-collections.view](../../../spec/std/collections.md#r-std-collections.view).

<a id="List.span"></a>
### `List.span`

```hd
pub fn span['a](&'a self) -> Span[T, 'a]
```

Returns a read-only live view of this list. The span cannot outlive the list.
See [std-collections.span.list](../../../spec/std/collections.md#r-std-collections.span.list).

<a id="List.span_mut"></a>
### `List.span_mut`

```hd
pub fn span_mut['a](&'a mut self) -> SpanMut[T, 'a]
```

Returns a mutable live view of this list. The span cannot outlive the list.
See [std-collections.span-mut.list](../../../spec/std/collections.md#r-std-collections.span-mut.list).

<a id="List.sorted_by"></a>
### `List.sorted_by`

```hd
pub fn sorted_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&self, compare: F) -> List[T]
```

Returns a new list in ascending order by `compare`. The sort is stable.
See [std-collections.access.sorted-by](../../../spec/std/collections.md#r-std-collections.access.sorted-by).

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

<a id="List.contains"></a>
### `List.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

True exactly when the list has an element equal to `value`.
See [std-collections.helper.contains-borrowed](../../../spec/std/collections.md#r-std-collections.helper.contains-borrowed).

<a id="List.index_of"></a>
### `List.index_of`

```hd
pub fn index_of(&self, value: T) -> usize?
```

Returns the index of the first element equal to `value` by `Eq`, in `.Some`, or `.None`.
See [std-collections.helper.contains-borrowed](../../../spec/std/collections.md#r-std-collections.helper.contains-borrowed).

<a id="List.dedup"></a>
### `List.dedup`

```hd
pub fn dedup(&mut self) -> void
```

Removes consecutive equal elements in place, keeping the first in each run.
See [std-collections.helper.dedup-in-place](../../../spec/std/collections.md#r-std-collections.helper.dedup-in-place).

<a id="List.sum"></a>
### `List.sum`

```hd
pub fn sum(&self) -> T
```

Returns the sum of the elements, left to right.
See [std-collections.helper.sum](../../../spec/std/collections.md#r-std-collections.helper.sum).

<a id="List.binary_search"></a>
### `List.binary_search`

```hd
pub fn binary_search(&self, value: &T) -> Result[usize, usize]
```

Returns a matching index, or the insertion position when absent.
See [std-collections.list.binary-search](../../../spec/std/collections.md#r-std-collections.list.binary-search).

<a id="List.sort"></a>
### `List.sort`

```hd
pub fn sort(&mut self) -> void
```

Sorts the list in ascending order by `Ord`, in place. The sort is stable.
See [std-collections.helper.sort](../../../spec/std/collections.md#r-std-collections.helper.sort).

<a id="List.min"></a>
### `List.min`

```hd
pub fn min(&self) -> T?
```

Returns a copy of the first smallest element by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.helper.min-max.copy-ties](../../../spec/std/collections.md#r-std-collections.helper.min-max.copy-ties).

<a id="List.max"></a>
### `List.max`

```hd
pub fn max(&self) -> T?
```

Returns a copy of the last largest element by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.helper.min-max.copy-ties](../../../spec/std/collections.md#r-std-collections.helper.min-max.copy-ties).

<a id="List.sorted"></a>
### `List.sorted`

```hd
pub fn sorted(&self) -> List[T]
```

Returns the elements in ascending order by `Ord`.
See [std-collections.helper.sorted](../../../spec/std/collections.md#r-std-collections.helper.sorted).

<a id="List.unique"></a>
### `List.unique`

```hd
pub fn unique(&self) -> List[T]
```

Returns the list with each element after its first occurrence dropped, in list order.
See [std-collections.helper.unique](../../../spec/std/collections.md#r-std-collections.helper.unique).

<a id="List.min_by_key"></a>
### `List.min_by_key`

```hd
pub fn min_by_key[K < Copy & Ord, F < ?Copy & FnMut(&T) -> K](&self, mut key: F) -> T?
```

Returns a copy of the first element with the smallest `key` by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.helper.by-key.copy-ties](../../../spec/std/collections.md#r-std-collections.helper.by-key.copy-ties).

<a id="List.max_by_key"></a>
### `List.max_by_key`

```hd
pub fn max_by_key[K < Copy & Ord, F < ?Copy & FnMut(&T) -> K](&self, mut key: F) -> T?
```

Returns a copy of the last element with the largest `key` by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.helper.by-key.copy-ties](../../../spec/std/collections.md#r-std-collections.helper.by-key.copy-ties).

<a id="List.join"></a>
### `List.join`

```hd
pub fn join(&self, separator: string) -> string
```

Joins each element's Display text with `separator` between elements.
See [std-text.join.list-home](../../../spec/std/text.md#r-std-text.join.list-home).

Reference: [std.collections.list](spec/std/collections.md)
