# Module `std.collections.list`

`List`, a uniquely owned growable list that may hold non-copyable elements.

<a id="List"></a>
## `List`

```hd
pub struct List[T]:
    # private fields omitted
```

A uniquely owned growable list that may hold non-copyable elements.
See [std-collections.list.type](spec/std/collections.md#r-std-collections.list.type).

`impl List`

<h3 id="List.new"><code>pub fn new() -&gt; List[T]</code></h3>

Returns an empty list with no reserved element capacity.
See [std-collections.list.with-capacity](spec/std/collections.md#r-std-collections.list.with-capacity).

<h3 id="List.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; List[T]</code></h3>

Returns an empty list with room for at least `capacity` elements before it grows.
See [std-collections.list.with-capacity](spec/std/collections.md#r-std-collections.list.with-capacity).

<h3 id="List.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements in the list.
See [std-collections.list.len](spec/std/collections.md#r-std-collections.list.len).

<h3 id="List.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the list has no elements.
See [std-collections.list.len](spec/std/collections.md#r-std-collections.list.len).

<h3 id="List.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements the current buffer can hold without growing.
See [std-collections.list.capacity](spec/std/collections.md#r-std-collections.list.capacity).

<h3 id="List.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for at least `additional` more elements without changing the length.
See [std-collections.list.reserve](spec/std/collections.md#r-std-collections.list.reserve).

<h3 id="List.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Moves every item from `other` onto the end, in iteration order.
See [std-collections.access.extend](spec/std/collections.md#r-std-collections.access.extend).

<h3 id="List.reverse"><code>pub fn reverse(&amp;mut self) -&gt; void</code></h3>

Reverses the order of the elements in place.
See [std-collections.list.reverse](spec/std/collections.md#r-std-collections.list.reverse).
Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<h3 id="List.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; List[T]</code></h3>

Moves the suffix starting at `at` into a new list, preserving this list's capacity.
See [std-collections.list.split-off](spec/std/collections.md#r-std-collections.list.split-off).

<h3 id="List.append"><code>pub fn append(&amp;mut self, other: &amp;mut List[T]) -&gt; void</code></h3>

Moves all of `other` after this list's elements, leaving `other` empty with its capacity.
See [std-collections.list.append](spec/std/collections.md#r-std-collections.list.append).

<h3 id="List.drain"><code>pub fn drain['a](&amp;'a mut self, range: Range[usize]) -&gt; ListDrain[T, 'a]</code></h3>

Borrows the list and moves the selected elements out through a cursor.
See [std-collections.list.drain](spec/std/collections.md#r-std-collections.list.drain).

<h3 id="List.get_ref"><code>pub fn get_ref['a](&amp;'a self, index: usize) -&gt; (&amp;'a T)?</code></h3>

Returns a shared reference to the element at `index`, or `.None` outside the list.
See [std-collections.list.get-ref](spec/std/collections.md#r-std-collections.list.get-ref).

<h3 id="List.get_mut"><code>pub fn get_mut['a](&amp;'a mut self, index: usize) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the element at `index`, or `.None` outside the list.
See [std-collections.list.get-mut](spec/std/collections.md#r-std-collections.list.get-mut).

<h3 id="List.first_ref"><code>pub fn first_ref['a](&amp;'a self) -&gt; (&amp;'a T)?</code></h3>

Returns a shared reference to the first element, or `.None` for an empty list.
See [std-collections.list.get-ref](spec/std/collections.md#r-std-collections.list.get-ref).

<h3 id="List.first_mut"><code>pub fn first_mut['a](&amp;'a mut self) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the first element, or `.None` for an empty list.
See [std-collections.list.get-mut](spec/std/collections.md#r-std-collections.list.get-mut).

<h3 id="List.last_ref"><code>pub fn last_ref['a](&amp;'a self) -&gt; (&amp;'a T)?</code></h3>

Returns a shared reference to the last element, or `.None` for an empty list.
See [std-collections.list.get-ref](spec/std/collections.md#r-std-collections.list.get-ref).

<h3 id="List.last_mut"><code>pub fn last_mut['a](&amp;'a mut self) -&gt; (&amp;'a mut T)?</code></h3>

Returns a mutable reference to the last element, or `.None` for an empty list.
See [std-collections.list.get-mut](spec/std/collections.md#r-std-collections.list.get-mut).

<h3 id="List.iter"><code>pub fn iter['a](&amp;'a self) -&gt; ListIter[T, 'a]</code></h3>

Returns a cursor that borrows and yields the list's elements in order.
See [std-collections.list.iter](spec/std/collections.md#r-std-collections.list.iter).

<h3 id="List.iter_mut"><code>pub fn iter_mut['a](&amp;'a mut self) -&gt; ListIterMut[T, 'a]</code></h3>

Returns a cursor that borrows the list mutably and yields a writable reference to each element in order.
See [std-collections.list.iter-mut](spec/std/collections.md#r-std-collections.list.iter-mut).

<h3 id="List.find_ref"><code>pub fn find_ref[F &lt; FnMut(&amp;T) -&gt; bool, 'a](&amp;'a self, mut test: F) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the first element for which `test` is true, or `.None`.
See [std-collections.list.find-ref](spec/std/collections.md#r-std-collections.list.find-ref).

<h3 id="List.any"><code>pub fn any[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; bool</code></h3>

True when `test` is true for at least one element, stopping at the first.
See [std-collections.helper.any-all](spec/std/collections.md#r-std-collections.helper.any-all).

<h3 id="List.all"><code>pub fn all[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; bool</code></h3>

True when `test` is true for every element, stopping at the first false.
See [std-collections.helper.any-all](spec/std/collections.md#r-std-collections.helper.any-all).

<h3 id="List.push"><code>pub fn push(&amp;mut self, value: T) -&gt; void</code></h3>

Moves `value` onto the end of the list.
See [std-collections.list.push](spec/std/collections.md#r-std-collections.list.push).

<h3 id="List.pop"><code>pub fn pop(&amp;mut self) -&gt; T?</code></h3>

Moves and returns the last element, or `.None` for an empty list.
See [std-collections.list.push](spec/std/collections.md#r-std-collections.list.push).

<h3 id="List.insert"><code>pub fn insert(&amp;mut self, index: usize, value: T) -&gt; void</code></h3>

Moves `value` to `index` and shifts the later elements one place toward the end.
See [std-collections.list.insert](spec/std/collections.md#r-std-collections.list.insert).

<h3 id="List.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; T</code></h3>

Moves and returns the element at `index`, shifting later elements one place toward the start.
See [std-collections.list.remove-indexed](spec/std/collections.md#r-std-collections.list.remove-indexed).

<h3 id="List.swap"><code>pub fn swap(&amp;mut self, left: usize, right: usize) -&gt; void</code></h3>

Exchanges the elements at `left` and `right` without copying either one.
See [std-collections.list.swap](spec/std/collections.md#r-std-collections.list.swap).

<h3 id="List.truncate"><code>pub fn truncate(&amp;mut self, len: usize) -&gt; void</code></h3>

Drops every element at `len` and after; a larger `len` has no effect.
See [std-collections.list.truncate](spec/std/collections.md#r-std-collections.list.truncate).

<h3 id="List.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Drops every element, leaving the list empty.
See [std-collections.list.truncate](spec/std/collections.md#r-std-collections.list.truncate).

<h3 id="List.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements for which `keep` is true, in order, and drops the rest.
See [std-collections.list.retain](spec/std/collections.md#r-std-collections.list.retain).

<h3 id="List.sort_by"><code>pub fn sort_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;mut self, compare: F) -&gt; void</code></h3>

Stably sorts the elements in ascending order by `compare`, in place.
See [std-collections.helper.sort](spec/std/collections.md#r-std-collections.helper.sort).

<h3 id="List.sort_by_key"><code>pub fn sort_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;mut self, mut key: F) -&gt; void</code></h3>

Stably sorts the elements by `key(element)`, calling `key` once per element.
See [std-collections.helper.sort](spec/std/collections.md#r-std-collections.helper.sort).

<h3 id="List.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

True exactly when an element equals `value`.
See [std-collections.helper.contains-borrowed](spec/std/collections.md#r-std-collections.helper.contains-borrowed).

<h3 id="List.index_of"><code>pub fn index_of(&amp;self, value: &amp;T) -&gt; usize?</code></h3>

Returns the index of the first equal element, or `.None`.
See [std-collections.helper.contains-borrowed](spec/std/collections.md#r-std-collections.helper.contains-borrowed).

<h3 id="List.dedup"><code>pub fn dedup(&amp;mut self) -&gt; void</code></h3>

Removes consecutive equal elements, keeping the first in each run.
See [std-collections.helper.dedup-in-place](spec/std/collections.md#r-std-collections.helper.dedup-in-place).

<h3 id="List.filled"><code>pub fn filled(count: usize, value: T) -&gt; List[T]</code></h3>

A new list of `count` copies of `value`: one allocation.
See [std-collections.list.filled.clone-elements](spec/std/collections.md#r-std-collections.list.filled.clone-elements).

<h3 id="List.get"><code>pub fn get(&amp;self, index: usize) -&gt; T?</code></h3>

Returns `.Some` of a copy of the element at `index`, or `.None` outside the list.
See [std-collections.access.get-copy.clone-elements](spec/std/collections.md#r-std-collections.access.get-copy.clone-elements).

<h3 id="List.first"><code>pub fn first(&amp;self) -&gt; T?</code></h3>

Returns a copy of the first element, or `.None` for an empty list.
See [std-collections.access.first-last-copy.clone-elements](spec/std/collections.md#r-std-collections.access.first-last-copy.clone-elements).

<h3 id="List.last"><code>pub fn last(&amp;self) -&gt; T?</code></h3>

Returns a copy of the last element, or `.None` for an empty list.
See [std-collections.access.first-last-copy.clone-elements](spec/std/collections.md#r-std-collections.access.first-last-copy.clone-elements).

<h3 id="List.binary_search"><code>pub fn binary_search(&amp;self, value: &amp;T) -&gt; Result[usize, usize]</code></h3>

Searches a sorted list, returning a matching index or the insertion index.
See [std-collections.list.binary-search](spec/std/collections.md#r-std-collections.list.binary-search).

<h3 id="List.sort"><code>pub fn sort(&amp;mut self) -&gt; void</code></h3>

Stably sorts the elements in ascending order by `Ord`, in place.
See [std-collections.helper.sort](spec/std/collections.md#r-std-collections.helper.sort).

<h3 id="List.swap_remove"><code>pub fn swap_remove(&amp;mut self, index: usize) -&gt; T</code></h3>

Removes an element by moving the last one into its place; order is not preserved.
See [std-collections.list.swap-remove](spec/std/collections.md#r-std-collections.list.swap-remove).

<h3 id="List.splice"><code>pub fn splice['a, I &lt; Iterable[T]](
    &amp;'a mut self,
    range: Range[usize],
    items: I,
) -&gt; ListSplice[T, I, 'a]</code></h3>

Replaces a range on drop and yields the removed elements in either direction.
See [std-collections.list.splice](spec/std/collections.md#r-std-collections.list.splice).

<h3 id="List.resize_with"><code>pub fn resize_with[F &lt; FnMut() -&gt; T](&amp;mut self, len: usize, mut make: F) -&gt; void</code></h3>

Grows by calling make for each appended element, or truncates to len.
See [std-collections.list.resize-with](spec/std/collections.md#r-std-collections.list.resize-with).

<h3 id="List.binary_search_by"><code>pub fn binary_search_by[F &lt; FnMut(&amp;T) -&gt; Ordering](
    &amp;self,
    mut compare: F,
) -&gt; Result[usize, usize]</code></h3>

Finds a matching index or the insertion position, with logarithmic probes.
See [std-collections.list.binary-search-by](spec/std/collections.md#r-std-collections.list.binary-search-by).

<h3 id="List.binary_search_by_key"><code>pub fn binary_search_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](
    &amp;self,
    value: &amp;K,
    mut key: F,
) -&gt; Result[usize, usize]</code></h3>

Searches an ascending key sequence using logarithmic key probes.
See [std-collections.list.binary-search-by-key](spec/std/collections.md#r-std-collections.list.binary-search-by-key).

<h3 id="List.partition_point"><code>pub fn partition_point[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; usize</code></h3>

Returns the boundary between a true prefix and a false suffix.
See [std-collections.list.partition-point](spec/std/collections.md#r-std-collections.list.partition-point).

<h3 id="List.position"><code>pub fn position[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; usize?</code></h3>

Returns the first matching index, stopping at that element.
See [std-collections.list.position](spec/std/collections.md#r-std-collections.list.position).

<h3 id="List.dedup_by_key"><code>pub fn dedup_by_key[K &lt; Eq, F &lt; FnMut(&amp;T) -&gt; K](&amp;mut self, mut key: F) -&gt; void</code></h3>

Keeps the first of each consecutive equal-key run, caching the last kept key.
See [std-collections.list.dedup-by-key](spec/std/collections.md#r-std-collections.list.dedup-by-key).

<h3 id="List.is_sorted_by_key"><code>pub fn is_sorted_by_key[K &lt; PartialOrd, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; bool</code></h3>

True when successive keys are nondecreasing; unordered pairs are false.
See [std-collections.list.is-sorted-by-key](spec/std/collections.md#r-std-collections.list.is-sorted-by-key).

<h3 id="List.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Tries to release excess storage while preserving every element.
See [std-collections.list.shrink-to-fit](spec/std/collections.md#r-std-collections.list.shrink-to-fit).

<h3 id="List.map"><code>pub fn map[U, F &lt; FnMut(&amp;T) -&gt; U](&amp;self, mut transform: F) -&gt; List[U]</code></h3>

Returns a new list with `transform` applied to each element, in order.
See [std-collections.list.map](spec/std/collections.md#r-std-collections.list.map).

<h3 id="List.flat_map"><code>pub fn flat_map[U, I &lt; Iterable[U], F &lt; FnMut(&amp;T) -&gt; I](&amp;self, mut transform: F) -&gt; List[U]</code></h3>

Applies `transform` to each element and concatenates the results, in order.
See [std-collections.list.flat-map](spec/std/collections.md#r-std-collections.list.flat-map).

<h3 id="List.chunks"><code>pub fn chunks['a](&amp;'a self, size: usize) -&gt; List[Span[T, 'a]]</code></h3>

Returns read-only spans of consecutive pieces of `size` elements; only the last may be shorter.
See [std-collections.list.chunks-spans](spec/std/collections.md#r-std-collections.list.chunks-spans).

<h3 id="List.windows"><code>pub fn windows['a](&amp;'a self, size: usize) -&gt; List[Span[T, 'a]]</code></h3>

Returns read-only spans of every run of `size` consecutive elements, each starting one index later.
See [std-collections.list.windows](spec/std/collections.md#r-std-collections.list.windows).

<h3 id="List.chunks_exact"><code>pub fn chunks_exact['a](&amp;'a self, size: usize) -&gt; ChunksExact[T, 'a]</code></h3>

Lazily yields full-sized spans; `remainder` returns the short tail.
See [std-collections.list.chunks-exact](spec/std/collections.md#r-std-collections.list.chunks-exact).

<h3 id="List.enumerate"><code>pub fn enumerate['a](&amp;'a self) -&gt; Enumerate[ListIter[T, 'a], &amp;'a T]</code></h3>

`(index, &item)` pairs, starting at zero.
See [std-collections.list.enumerate](spec/std/collections.md#r-std-collections.list.enumerate).

<h3 id="List.span"><code>pub fn span['a](&amp;'a self) -&gt; Span[T, 'a]</code></h3>

Returns a read-only live view of this list. The span cannot outlive the list.
See [std-collections.list.span](spec/std/collections.md#r-std-collections.list.span).

<h3 id="List.span_mut"><code>pub fn span_mut['a](&amp;'a mut self) -&gt; SpanMut[T, 'a]</code></h3>

Returns a mutable live view of this list. The span cannot outlive the list.
See [std-collections.list.span-mut](spec/std/collections.md#r-std-collections.list.span-mut).

<h3 id="List.resize"><code>pub fn resize(&amp;mut self, len: usize, value: T) -&gt; void</code></h3>

Changes the length to `len`, copying `value` into new elements.
See [std-collections.list.resize.clone-elements](spec/std/collections.md#r-std-collections.list.resize.clone-elements).

<h3 id="List.fill"><code>pub fn fill(&amp;mut self, value: T) -&gt; void</code></h3>

Replaces every element with a copy of `value`.
See [std-collections.list.fill.clone-elements](spec/std/collections.md#r-std-collections.list.fill.clone-elements).

<h3 id="List.slice"><code>pub fn slice(&amp;self, start: usize, end: usize) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements from `start` up to `end`.
See [std-collections.list.slice.clone-elements](spec/std/collections.md#r-std-collections.list.slice.clone-elements).

<h3 id="List.filter"><code>pub fn filter[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut keep: F) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements for which `keep` is true, in list order.
See [std-collections.list.filter.clone-elements](spec/std/collections.md#r-std-collections.list.filter.clone-elements).

<h3 id="List.take"><code>pub fn take(&amp;self, count: usize) -&gt; List[T]</code></h3>

Returns a new list of copies of the first `count` elements, or of every element when `count` is at least `len()`.
See [std-collections.access.take.clone-elements](spec/std/collections.md#r-std-collections.access.take.clone-elements).

<h3 id="List.reversed"><code>pub fn reversed(&amp;self) -&gt; List[T]</code></h3>

Returns a new list of copies of the elements in reverse order.
See [std-collections.access.reversed.clone-elements](spec/std/collections.md#r-std-collections.access.reversed.clone-elements).

<h3 id="List.zip"><code>pub fn zip[U &lt; Clone](&amp;self, other: &amp;List[U]) -&gt; List[(T, U)]</code></h3>

Returns a new list of pairs `(self[i], other[i])` for each index `i` of both lists, stopping at the shorter one.
See [std-collections.list.zip.clone-elements](spec/std/collections.md#r-std-collections.list.zip.clone-elements).

<h3 id="List.sorted_by_key"><code>pub fn sorted_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; List[T]</code></h3>

Returns copies of the elements in ascending order of `key(element)` by `Ord`, calling `key` once per element.
See [std-collections.list.sorted-by-key.clone-elements](spec/std/collections.md#r-std-collections.list.sorted-by-key.clone-elements).

<h3 id="List.group_by"><code>pub fn group_by[K &lt; Copy &amp; Eq &amp; Hash, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; Map[K, List[T]]</code></h3>

Groups copies of the elements by `key(element)`, each group in list order.
See [std-collections.list.group-by.clone-elements](spec/std/collections.md#r-std-collections.list.group-by.clone-elements).

<h3 id="List.partition"><code>pub fn partition[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut keep: F) -&gt; (List[T], List[T])</code></h3>

Splits copies of the elements into those for which `keep` is true and the rest, each in list order.
See [std-collections.list.partition.clone-elements](spec/std/collections.md#r-std-collections.list.partition.clone-elements).

<h3 id="List.find"><code>pub fn find[F &lt; FnMut(&amp;T) -&gt; bool](&amp;self, mut test: F) -&gt; T?</code></h3>

Returns a copy of the first element for which `test` is true, in `.Some`, or `.None`.
See [std-collections.list.find.clone-elements](spec/std/collections.md#r-std-collections.list.find.clone-elements).

<h3 id="List.sorted_by"><code>pub fn sorted_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, compare: F) -&gt; List[T]</code></h3>

Returns a new list in ascending order by `compare`. The sort is stable.
See [std-collections.list.sorted-by.clone-elements](spec/std/collections.md#r-std-collections.list.sorted-by.clone-elements).

<h3 id="List.min_by"><code>pub fn min_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, mut compare: F) -&gt; T?</code></h3>

Returns a copy of the first minimum under compare, or None for an empty list.
See [std-collections.list.min-by.clone-elements](spec/std/collections.md#r-std-collections.list.min-by.clone-elements).

<h3 id="List.max_by"><code>pub fn max_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering](&amp;self, mut compare: F) -&gt; T?</code></h3>

Returns a copy of the last maximum under compare, or None for an empty list.
See [std-collections.list.max-by.clone-elements](spec/std/collections.md#r-std-collections.list.max-by.clone-elements).

<h3 id="List.min_by_key"><code>pub fn min_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; T?</code></h3>

Returns a copy of the first element with the smallest `key` by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.min-by-key.clone-elements](spec/std/collections.md#r-std-collections.list.min-by-key.clone-elements).

<h3 id="List.max_by_key"><code>pub fn max_by_key[K &lt; Ord, F &lt; FnMut(&amp;T) -&gt; K](&amp;self, mut key: F) -&gt; T?</code></h3>

Returns a copy of the last element with the largest `key` by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.max-by-key.clone-elements](spec/std/collections.md#r-std-collections.list.max-by-key.clone-elements).

<h3 id="List.is_sorted"><code>pub fn is_sorted(&amp;self) -&gt; bool</code></h3>

True when adjacent elements are nondecreasing, including empty lists.
See [std-collections.list.is-sorted](spec/std/collections.md#r-std-collections.list.is-sorted).

<h3 id="List.starts_with"><code>pub fn starts_with(&amp;self, prefix: &amp;List[T]) -&gt; bool</code></h3>

Tests the prefix in list order, stopping at the first difference.
See [std-collections.list.starts-with](spec/std/collections.md#r-std-collections.list.starts-with).

<h3 id="List.ends_with"><code>pub fn ends_with(&amp;self, suffix: &amp;List[T]) -&gt; bool</code></h3>

Tests the suffix in list order, stopping at the first difference.
See [std-collections.list.ends-with](spec/std/collections.md#r-std-collections.list.ends-with).

<h3 id="List.sum"><code>pub fn sum(&amp;self) -&gt; T</code></h3>

Returns the sum of the elements, left to right.
See [std-collections.list.sum](spec/std/collections.md#r-std-collections.list.sum).

<h3 id="List.min"><code>pub fn min(&amp;self) -&gt; T?</code></h3>

Returns a copy of the first smallest element by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.min.clone-elements](spec/std/collections.md#r-std-collections.list.min.clone-elements).

<h3 id="List.max"><code>pub fn max(&amp;self) -&gt; T?</code></h3>

Returns a copy of the last largest element by `Ord` in `.Some`, or `.None` for an empty list.
See [std-collections.list.max.clone-elements](spec/std/collections.md#r-std-collections.list.max.clone-elements).

<h3 id="List.sorted"><code>pub fn sorted(&amp;self) -&gt; List[T]</code></h3>

Returns copies of the elements in ascending order by `Ord`.
See [std-collections.list.sorted.clone-elements](spec/std/collections.md#r-std-collections.list.sorted.clone-elements).

<h3 id="List.unique"><code>pub fn unique(&amp;self) -&gt; List[T]</code></h3>

Returns clones of first occurrences, in list order.
See [std-collections.list.unique.clone-elements](spec/std/collections.md#r-std-collections.list.unique.clone-elements).

<h3 id="List.join"><code>pub fn join(&amp;self, separator: string) -&gt; string</code></h3>

Joins each element's Display text with `separator` between elements.
See [std-collections.list.join](spec/std/collections.md#r-std-collections.list.join).

<a id="counts"></a>
## `counts`

```hd
pub fn counts[T < Copy & Eq & Hash](items: List[T]) -> Map[T, usize]
```

The elements that occur in `items`, each with how many times it occurs.
See [std-collections.list.counts](spec/std/collections.md#r-std-collections.list.counts).

<a id="ListSplice"></a>
## `ListSplice`

```hd
pub struct ListSplice[T, I < Iterable[T], 'a]:
    # private fields omitted
```

A cursor that drains a list range and, when dropped, puts the replacement items in its place.
See [std-collections.list.splice](spec/std/collections.md#r-std-collections.list.splice).

`impl ListSplice`

<h3 id="ListSplice.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the removed sequence without changing the replacement order.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ChunksExact"></a>
## `ChunksExact`

```hd
pub struct ChunksExact[T, 'a]:
    # private fields omitted
```

A cursor over full-sized spans of a list, with a separate short tail.
See [std-collections.list.chunks-exact](spec/std/collections.md#r-std-collections.list.chunks-exact).

`impl ChunksExact`

<h3 id="ChunksExact.remainder"><code>pub fn remainder(&amp;self) -&gt; Span[T, 'a]</code></h3>

Returns the incomplete tail, independently of cursor progress.
See [std-collections.list.chunks-exact](spec/std/collections.md#r-std-collections.list.chunks-exact).

<h3 id="ChunksExact.rev"><code>pub fn rev(self) -&gt; Rev[Self, Span[T, 'a]]</code></h3>

Reverses only the full chunks, preserving their internal element order.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ListIter"></a>
## `ListIter`

```hd
pub struct ListIter[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `List` and yields its elements by reference.
See [std-collections.list.iter](spec/std/collections.md#r-std-collections.list.iter).

`impl ListIter`

<h3 id="ListIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, (&amp;'a T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ListIterMut"></a>
## `ListIterMut`

```hd
pub struct ListIterMut[T, 'a]:
    # private fields omitted
```

A cursor that borrows a `List` mutably and yields a writable reference to each element.
See [std-collections.list.iter-mut](spec/std/collections.md#r-std-collections.list.iter-mut).

<a id="ListDrain"></a>
## `ListDrain`

```hd
pub struct ListDrain[T, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.
See [std-collections.list.drain](spec/std/collections.md#r-std-collections.list.drain).

`impl ListDrain`

<h3 id="ListDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="ListIntoIter"></a>
## `ListIntoIter`

```hd
pub struct ListIntoIter[T]:
    # private fields omitted
```

The consuming cursor of a `List`; it moves the elements out in order.
See [std-collections.list.into-iter](spec/std/collections.md#r-std-collections.list.into-iter).

`impl ListIntoIter`

<h3 id="ListIntoIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="list_extend_run"></a>
## `list_extend_run`

```hd
pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void
```

Moves the run's items in at the end of `items` with one reservation and one copy.
See [std-collections.list.literal](spec/std/collections.md#r-std-collections.list.literal).

## Functions

- [`collection_capacity_sum`](spec/std/iter.md)

Reference: [std.collections.list](spec/std/collections.md)
