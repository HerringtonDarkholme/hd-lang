# Collections

Status: standard library specification draft.

This chapter defines the part of `std.collections` that `lib/std` writes
in ordinary hd over the language tier:

- the core `List` and `Map` methods, such as `len`, `push`, `pop`, and
  a map's `get` and `remove`;
- the `List` methods `span` and `chunks`, and the access and building
  methods such as `get`, `take`, and `extend`;
- the borrowed `Span[T, 'a]` type returned by `span`, `chunks`, and `windows`;
- the ownership surface of `List[T]` and `Map[K, V]`, which hold any
  element or value type and move what they hold;
- the `List` helpers, such as `sorted_by_key`, `group_by`, and `windows`,
  and the function `counts`;
- the `Map` methods `get_or_insert`, `contains_key`, `keys`,
  and `values`;
- the set `Set[T]`, the double-ended queue `Deque[T]`, and the max-heap
  `Heap[T]`, which are unique values as a list is.

The language tier keeps what the compiler knows about a list
([List Indexing](../lang/05-expressions.md#list-indexing),
[Built-In Methods](../lang/10-modules.md#built-in-methods),
[Consuming And Borrowing Loops](../lang/06-control-flow.md#consuming-and-borrowing-loops)):

| Item | Why it stays in the language tier |
| --- | --- |
| `items[i]` and `into_iter` | built-in indexing, and the cursor a `for` loop takes |

## List Ownership

`List[T]` owns its elements. It accepts any element type and moves its
elements when it grows or shifts them:

```text complete std/collections/uniqlist/uniq-list-moves-noncopyable-elements.hd
struct Socket:
    id: usize

impl !Copy for Socket

fn pool() -> List[Socket]:
    let mut sockets = List::[Socket].new()
    sockets.push(Socket { id: 1 })
    sockets
```

Its ownership surface is:

| Item | Signature |
| --- | --- |
| construction | `new() -> List[T]`; `with_capacity(capacity: usize) -> List[T]`; `filled(count: usize, value: T) -> List[T]` when `T < Clone` |
| size | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| append/remove | `push(&mut self, value: T) -> void`; `pop(&mut self) -> T?` |
| indexed change | `insert(&mut self, index: usize, value: T) -> void`; `remove(&mut self, index: usize) -> T`; `swap(&mut self, left: usize, right: usize) -> void` |
| element places | `Index[usize]` with `Out = T`; `IndexMut[usize]`; `IndexSet[usize, T]` |
| shared access | `get_ref['a](&'a self, index: usize) -> (&'a T)?`; `first_ref['a](&'a self) -> (&'a T)?`; `last_ref['a](&'a self) -> (&'a T)?` |
| mutable access | `get_mut['a](&'a mut self, index: usize) -> (&'a mut T)?`; `first_mut['a](&'a mut self) -> (&'a mut T)?`; `last_mut['a](&'a mut self) -> (&'a mut T)?` |
| borrowing cursors | `iter['a](&'a self) -> ListIter[T, 'a]`, whose item is `&'a T`; `iter_mut['a](&'a mut self) -> ListIterMut[T, 'a]`, whose item is `&'a mut T` |
| consuming cursor | `Iterable[T]` with `ListIntoIter[T]`, whose item is `T`; `FromIterator[T]` |
| looking | `find_ref[F < FnMut(&T) -> bool, 'a](&'a self, test: F) -> (&'a T)?` |
| value-looking traits | `Eq` for `T < Eq`; `Debug` for `T < Debug`; `Hash` for `T < Hash`; `Clone` for `T < Clone` |

1. r[std-collections.list.type] `std.collections` declares `List[T]` with two private fields, a `Buffer[T]` and its length, and `impl[T] !Copy for List[T]`. It is a prelude name. No count is kept of a list or of its buffer.
2. r[std-collections.list.len] `len()` returns the number of elements, and `is_empty()` is true exactly when that number is zero.
3. r[std-collections.list.push] `push(value)` moves `value` after the former last element.
4. r[std-collections.list.swap] `swap(left, right)` exchanges the two elements without copying either one. An index outside the list panics. Panic: `index-out-of-bounds`.
5. r[std-collections.list.bulk-moves] Growth moves the buffer's room into a larger one with `Buffer.grow`, one `memory.copy`. `insert` and `remove` shift a contiguous byte range with one overlapping `memory.copy`. Each source range then counts as empty. No operation copies an element.
6. r[std-collections.list.get-ref] `get_ref(index)` returns a shared reference to the indexed element in `.Some`, or `.None` outside the list. `first_ref()` and `last_ref()` return the first or last element by shared reference, or `.None` when the list is empty. Each reference lives for the receiver borrow and is the element's place in the buffer's room ([`module.rt.ptr.as-ref`](../lang/10-modules.md#r-module.rt.ptr.as-ref)).
7. r[std-collections.list.get-mut] `get_mut(index)` returns a mutable reference to the indexed element in `.Some`, or `.None` outside the list. `first_mut()` and `last_mut()` return the first or last element by mutable reference, or `.None` when the list is empty. Each reference lives for the mutable receiver borrow.
8. r[std-collections.list.index-places] `List[T]` implements `Index[usize]`, `IndexMut[usize]`, and `IndexSet[usize, T]` for every `T`, with `Out = T`; an index outside the list panics. Panic: `index-out-of-bounds`.
9. r[std-collections.list.iter] `iter()` borrows the list and yields shared references to its elements in order. Its cursor is `ListIter[T, 'a]`, with private fields. The cursor and each yielded reference live for the list borrow.
10. r[std-collections.list.iter-mut] `iter_mut()` borrows the list mutably and yields a `&mut T` to each element in order. Its cursor is `ListIterMut[T, 'a]`, with private fields. No two yielded references overlap.
11. r[std-collections.list.iterable-ref] `&List[T]` implements `Iterable[&T]` through `iter()`, and `&mut List[T]` implements `Iterable[&mut T]` through `iter_mut()`. So `for x in &list` and `for x in &mut list` borrow the list for the loop and do not move it.
12. r[std-collections.list.find-ref] `find_ref(test)` returns a shared reference to the first element for which `test` is true in `.Some`, or `.None` when there is none.
13. r[std-collections.list.retain] `retain(keep)` drops each rejected element in place and preserves the order of those accepted.
14. r[std-collections.list.sort-complexity] Each in-place `List` sort, `sort`, `sort_by` and `sort_by_key`, uses at most O(n log n) comparisons in the worst case.
15. r[std-collections.list.into-iter] `List[T]` implements `Iterable[T]`. Its `ListIntoIter[T]` cursor owns the list and moves its elements out in order. A `for` loop over a `List` therefore consumes the list and each item.
16. r[std-collections.list.collect] `List[T]` implements `FromIterator[T]` for every `T`, preserving item order. An explicitly targeted `collect`, including `let items: List[_] = cursor.collect()`, may therefore collect non-copyable items.
17. r[std-collections.list.eq] For `T < Eq`, two `List[T]` values are equal exactly when they have the same length and equal elements at every position.
18. r[std-collections.list.debug] For `T < Debug`, `List[T]` implements `Debug` in a bracketed, comma-separated form, as `[1, 2, 3]`.
19. r[std-collections.list.drop] `List[T]` implements [`std.rt.Drop`](../lang/10-modules.md#r-module.rt.drop.decl): dropping a list drops its elements in order, then its buffer frees the room.
20. r[std-collections.list.reserve-overflow] A `reserve` whose length sum exceeds the address space panics in every build profile. Panic: `heap-exhausted`.
21. r[std-collections.list.into-iter.release-rest] Releasing the consuming cursor drops every element it has not yielded.
22. r[std-collections.list.into-iter.linear] Consuming a `List` takes O(n) time, excluding element cleanup; each `next()` moves one element without shifting the rest.
23. r[std-collections.list.pinned-moves] `append`, `drain`, `extend`, `insert`, `reserve`, and `push` can move the list's elements, so each holds the whole list, by [`ref.excl.alias.conflict`](../lang/13-values-and-references.md#r-ref.excl.alias.conflict); `append` also holds `other`. Called through an alias while a reference into an element of a held list is live, each panics. Panic: `borrow-conflict`.
24. r[std-collections.list.filled.clone-elements] For `T < Clone`, `List::[T]::filled(count, value)` returns a new list of `count` independent elements in one allocation, cloning `value` except when moving it into the final element.
25. r[std-collections.list.clone] For `T < Clone`, `List[T]` implements [`Clone`](../lang/13-values-and-references.md#clone): `clone` returns a list of the same length with each element cloned, in order, in one allocation.

> Note: unlike Rust's zero-sized `Vec` capacity sentinel, capacity reports the existing `Buffer`'s reserved slot count.

> **Why.** Indexed removal uses Rust's `Vec::remove` name and moves the removed element without copying it.

## Map Ownership

`Map[K, V]` owns its keys and values, which move into and out of the
table:

```text complete std/collections/uniqmap/uniq-map-basic-api.hd
fn positive_stock() -> Map[string, i32]:
    let mut stock = Map::[string, i32].with_capacity(3)
    stock.extend([("apples", +2), ("pears", +0)])
    stock.retain(fn(key: &string, value: &mut i32) -> bool: *value > +0)
    stock
```

| Item | Signature |
| --- | --- |
| size | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| change | `remove(&mut self, key: &K) -> V?` |
| element places | `Index[&K]` with `Out = V`; `IndexMut[&K]`; `IndexSet[K, V]` |
| reference access | `get_ref['a](&'a self, key: &K) -> (&'a V)?` |
| borrowed iteration | `iter['a](&'a self) -> MapIter[K, V, 'a]`; `iter_mut['a](&'a mut self) -> MapIterMut[K, V, 'a]` |
| consuming cursor | `Iterable[(K, V)]` with `MapIntoIter[K, V]`; `FromIterator[(K, V)]` |
| `Clone` | when `K < Clone` and `V < Clone` |

1. r[std-collections.map.type] `std.collections` declares `Map[K < Eq & Hash, V]` with private fields and `impl[K < Eq & Hash, V] !Copy for Map[K, V]`. It is a prelude name.
2. r[std-collections.map.len] `len()` returns the number of entries, and `is_empty()` is true exactly when that number is zero.
3. r[std-collections.map.remove] `remove(key)` removes the entry whose key equals `key` and moves its value out in `.Some`, or returns `.None` when there is no such entry.
4. r[std-collections.map.storage] The hash table stores one `Buffer`, its entry count, and a 64-bit seed. Occupied and removed entries occupy the buffer's start, followed by a compact probe index at twice the entry capacity. Probing borrows entries. Rehashing moves each occupied entry into its new place with one `memory.copy`; the old buffer then holds none. No operation copies an entry. Dropping a map drops each entry in use, through `std.rt.Drop`, then its buffer frees the room.
5. r[std-collections.map.get-ref] `get_ref(key)` returns a shared reference to the value whose key equals `key` in `.Some`, or `.None` when absent. The reference lives for the receiver borrow.
6. r[std-collections.map.iter-key-refs] `iter()` borrows the map and yields `(&K, &V)` pairs in table order. Its cursor is `MapIter[K, V, 'a]`, with private fields, and implements `ExactSizeIterator`. The cursor and each yielded value reference live for the map borrow.
7. r[std-collections.map.iter-mut-key-refs] `iter_mut()` borrows the map mutably and yields `(&K, &mut V)` pairs in table order. Its cursor is `MapIterMut[K, V, 'a]`, with private fields. No two yielded references overlap.
8. r[std-collections.map.iterable-key-refs] `&Map[K, V]` implements `Iterable[(&K, &V)]` through `iter()`, and `&mut Map[K, V]` implements `Iterable[(&K, &mut V)]` through `iter_mut()`. So `for (k, v) in &map` and `for (k, v) in &mut map` borrow the map and do not move it.
9. r[std-collections.map.into-iter] `Map[K, V]` implements `Iterable[(K, V)]`. Its `MapIntoIter[K, V]` cursor owns the map and moves each key and value out in table order. A `for` loop over a `Map` therefore consumes the map and each value.
10. r[std-collections.map.collect] `Map[K, V]` implements `FromIterator[(K, V)]`. When equal keys occur more than once, the last value replaces and drops the former value. An explicitly targeted `collect`, including `let items: Map[_, _] = cursor.collect()`, may therefore collect non-copyable values.
11. r[std-collections.map.into-iter.release-rest] Releasing the consuming cursor drops every key and value it has not yielded.
12. r[std-collections.map.borrowed-index-places] `Map[K, V]` implements `Index[&K]` and `IndexMut[&K]` for every supported `V`, with `Out = V`; a missing key panics. Panic: `index-out-of-bounds`.
13. r[std-collections.map.index-set] Its `IndexSet[K, V]` implementation inserts or replaces the key's value, moving `V` and dropping any previous value.
14. r[std-collections.map.pinned-bulk] `drain`, `retain`, and `reserve` hold the whole map, by [`ref.excl.alias.conflict`](../lang/13-values-and-references.md#r-ref.excl.alias.conflict). Called through an alias while a reference into an entry is live, each panics. Panic: `borrow-conflict`.
15. r[std-collections.map.pinned-insert] `insert`, `get_or_insert`, `extend` and `IndexSet` (`map[key] = value`) can rehash the buffer. Each holds the whole map under [`ref.excl.alias.conflict`](../lang/13-values-and-references.md#r-ref.excl.alias.conflict). Invoking any of these through an alias panics while an entry reference is live. Panic: `borrow-conflict`.
16. r[std-collections.map.clone-members] For `K < Clone` and `V < Clone`, `Map[K, V]` implements [`Clone`](../lang/13-values-and-references.md#clone). It clones each key and value without rehashing keys. The new map preserves the entries, iteration order, capacity and seed.

> Note: the collection extensions consume `Iterable` sources; [`flow.for.iterator.iterable-not-implied`](../lang/06-control-flow.md#r-flow.for.iterator.iterable-not-implied) keeps cursors distinct from iterables.

## List And Map Values

A list or a map is a value ([Collection Values](../lang/04-type-system.md#collection-values)),
and the `std` methods treat it as one.

```text complete std/collections/list-and-map-values/std-list-extend-own-copy.hd
fn joined(first: List[i32], second: List[i32]) -> List[i32]:
    let mut all = first
    all.extend(second)  # both inputs have moved
    all
```

1. r[std-collections.value.receiver] A `std` method that changes a list or a map, as `extend` does, needs its receiver in a writable place, as `push` does ([`types.coll.writable`](../lang/04-type-system.md#r-types.coll.writable)).
2. r[std-collections.value.own-copy] Binding or passing a list or map by value moves it, and `clone()` explicitly makes an independent copy when supported.
3. r[std-collections.value.results] Methods returning lists or maps, such as `keys`, `filter` and `chunks`, produce new values. Callers can bind these with `let mut` and change them.
4. r[std-collections.value.ref-receiver] Each changing method takes `&mut self`. On a map value or list element, the method changes the collection in place, as in `groups[key].extend(more)`. This follows [`types.coll.nested`](../lang/04-type-system.md#r-types.coll.nested) for changes through a path.
5. r[std-collections.list.literal] A list literal builds one list in source order, consuming each spread in turn, with amortized linear work in the resulting length.
6. r[std-collections.map.literal] A map literal inserts entries in source order, replacing earlier values for equal keys, with expected linear work in the entry count.
7. r[std-collections.value.iter-borrow] A constant-time `iter()` borrows the collection and yields `&T` for lists or `(&K, &V)` for maps.
8. r[std-collections.value.iter-consume] A constant-time `into_iter()` on an owned collection moves it into a cursor yielding `T` or `(K, V)` respectively.

## Core List And Map Methods

```hd complete
fn add(items: &mut List[i32]) -> void:
    items.push(3)
```

`std.collections.list` and `std.collections.map` declare the core methods
of `List[T]` and `Map[K, V]`.

| Receiver | Methods |
| --- | --- |
| `List[T]` | `len(&self) -> usize` |
| `List[T]`, changing | `push(&mut self, value: T) -> void`; `pop(&mut self) -> T?`; `insert(&mut self, index: usize, value: T) -> void`; `remove(&mut self, index: usize) -> T`; `clear(&mut self) -> void` |
| `Map[K, V]` | `len(&self) -> usize`; `get['a](&'a self, key: &K) -> (&'a V)?` |
| `Map[K, V]`, changing | `remove(&mut self, key: &K) -> V?` |

1. r[std-collections.core.methods] The methods in the table are normative.
2. r[std-collections.core.changing-ref] The methods of the changing rows take `&mut self` and change the collection. Calling one needs the list or map in a writable place, or a list element or a map value of one, as [Collection Values](../lang/04-type-system.md#collection-values) states. Error: `not-writable`.
3. r[std-collections.list.pop] `pop` removes the last element of the list and returns it as `.Some`.
4. r[std-collections.list.pop.empty] `pop` on an empty list returns `.None` and leaves the list unchanged.
5. r[std-collections.list.insert] `insert(index, value)` puts `value` at `index` and moves each element from `index` on one place up.
6. r[std-collections.list.insert.end] `insert` at `len()` appends `value`, as `push` does.
7. r[std-collections.list.insert.range] An `insert` index greater than `len()` is a checked runtime panic. Panic: `index-out-of-bounds`.
8. r[std-collections.list.remove-indexed] `remove(index)` removes the element at `index`, moves each later element one place down, and returns the removed element.
9. r[std-collections.list.remove-indexed.range] A `remove` index that is not less than `len()` is a checked runtime panic. Panic: `index-out-of-bounds`.
10. r[std-collections.list.clear] `clear` removes every element, so `len()` is 0 after it.

| Call on `[1, 2, 3]` | List after |
| --- | --- |
| `insert(1, 9)` | `[1, 9, 2, 3]` |
| `insert(3, 9)` | `[1, 2, 3, 9]` |
| `remove(0)`, which returns `1` | `[2, 3]` |
| `clear()` | `[]` |

> **Why.** The name follows Rust's `Vec::remove`: indexed removal returns the removed element and preserves the remaining order.

> **Note.** `push`, `insert`, `remove`, `pop` and `clear` change the list.
> An existing iterator still sees the list as `into_iter()` found it
> ([`flow.for.cursor.owns`](../lang/06-control-flow.md#r-flow.for.cursor.owns)).

## List Methods

`std` gives `List[T]` these methods, beside the [core ones](#core-list-and-map-methods):

| Receiver | Methods |
| --- | --- |
| `List[T]` | `chunks['a](&'a self, size: usize) -> List[Span[T, 'a]]` |

1. r[std-collections.list.chunks.views] Only the final span of `chunks(size)` may contain fewer than `size` elements.
2. r[std-collections.list.chunks.size] A `size` below 1 panics. Panic: `explicit-panic`.
3. r[std-collections.list.window-borrow] Each span returned by `chunks` or `windows` borrows the source list for its lifetime. Modifying the list while such a span lives violates [`ref.excl.shared`](../lang/13-values-and-references.md#r-ref.excl.shared). Error: `conflicting-access`.
4. r[std-collections.list.window-cost] Both methods create one result list of spans and copy no element.

```text complete std/collections/list-methods/list-chunks.hd
use std.collections.Span

fn pairs['a](items: &'a List[i32]) -> List[Span[i32, 'a]]:
    items.chunks(2)  # views of [1, 2] and [3] for [1, 2, 3]
```

> **Note.** `piece.to_list()` copies a returned view into a list.
> A copy of a run of elements is also a slice,
> `items[start..end]`, a new list
> ([Slicing](../lang/05-expressions.md#slicing)).

### List Capacity And Bulk Changes

```hd complete
fn grow(items: &mut List[i32]) -> void:
    items.reserve(2)
    items.extend([3, 4])
```

These methods use the existing list primitives:

| Item | Signature |
| --- | --- |
| construction | `with_capacity(capacity: usize) -> List[T]` |
| reservation | `reserve(&mut self, additional: usize) -> void`; `capacity(&self) -> usize`; `shrink_to_fit(&mut self) -> void` |
| shortening | `truncate(&mut self, len: usize) -> void`; `split_off(&mut self, at: usize) -> List[T]` |
| bulk change | `append(&mut self, other: &mut List[T]) -> void`; `resize(&mut self, len: usize, value: T) -> void`; `fill(&mut self, value: T) -> void`; `reverse(&mut self) -> void` |
| draining | `drain['a](&'a mut self, range: Range[usize]) -> ListDrain[T, 'a]` |
| ordered, `T < Ord` | `binary_search(&self, value: &T) -> Result[usize, usize]` |

1. r[std-collections.list.with-capacity] `new()` returns an empty list. `with_capacity(capacity)` returns an empty list whose first `capacity` pushes need no growth.
2. r[std-collections.list.reserve] `reserve(additional)` leaves the elements unchanged and reserves room for at least `additional` more elements without growth.
3. r[std-collections.list.reserve-zero] Reserving zero has no effect.
4. r[std-collections.list.truncate] `truncate(len)` removes every element at an index at least `len`, and has no effect when `len` is at least the current length.
5. r[std-collections.list.split-off] `split_off(at)` removes the suffix beginning at `at` and returns it as a new list in the original order.
6. r[std-collections.list.split-off-bounds] A split index greater than the length panics. Panic: `index-out-of-bounds`.
7. r[std-collections.list.append] `append(other)` appends the elements of `other` in order and empties `other`.
8. r[std-collections.list.resize.clone-elements] For `T < Clone`, `resize(len, value)` truncates a longer list or appends independent elements until the length reaches `len`. It clones `value` for all new slots except the last, into which it moves `value`.
9. r[std-collections.list.fill.clone-elements] For `T < Clone`, `fill(value)` replaces each element without changing the length, cloning `value` except when moving it into the final slot.
10. r[std-collections.list.reverse] `reverse()` reverses the elements in place, without changing the length.
11. r[std-collections.list.binary-search] On an ascending sorted list, `binary_search(value)` returns `.Ok(index)` for an equal element or `.Err(index)` for its sorted insertion position.
12. r[std-collections.list.binary-search-duplicates] When several elements compare equal, any matching index may be returned.
13. r[std-collections.list.drain] `drain(range)` returns a non-copyable `ListDrain[T, 'a]` holding the mutable receiver borrow and yielding the selected elements in order.
14. r[std-collections.list.drain-bounds] The range selects half-open bounds, or includes its upper bound when `inclusive` is true; reversed or out-of-bounds ranges panic. Panic: `index-out-of-bounds`.
15. r[std-collections.list.drain-drop] Dropping the cursor discards unvisited selected elements and restores the unselected tail after the prefix in its original order.
16. r[std-collections.list.capacity] `capacity()` returns the number of elements the current buffer can hold without growing.
17. r[std-collections.list.shrink-to-fit] `shrink_to_fit()` attempts to reduce capacity to the current length without changing elements; allocator rounding may leave excess capacity.
18. r[std-collections.list.shrink-empty] Shrinking an empty list releases its storage and gives capacity zero.

> **Note.** `drain` takes `Range[usize]`, including inclusive bounds, as
> in `drain(1..=3)`. Write `0..items.len()` for the whole list.
> hd permits aliases of mutable borrows, unlike Rust's exclusive borrow.
> `append` reads the source before clearing it.
> Two box aliases naming the same list therefore leave it empty.

### List Search And Range Helpers

```hd complete
fn sorted(items: &List[i32]) -> bool:
    items.is_sorted()
```

These methods follow the borrowing callback conventions of `List`:

| Item | Signature |
| --- | --- |
| unordered removal | `swap_remove(&mut self, index: usize) -> T` |
| replacement | `splice['a, I < Iterable[T]](&'a mut self, range: Range[usize], items: I) -> ListSplice[T, I, 'a]` |
| generated growth | `resize_with[F < FnMut() -> T](&mut self, len: usize, make: F) -> void` |
| sortedness, `T < PartialOrd` | `is_sorted(&self) -> bool` |
| keyed sortedness | `is_sorted_by_key[K < PartialOrd, F < FnMut(&T) -> K](&self, key: F) -> bool` |
| prefix and suffix, `T < Eq` | `starts_with(&self, prefix: &List[T]) -> bool`; `ends_with(&self, suffix: &List[T]) -> bool` |
| binary search | `binary_search_by[F < FnMut(&T) -> Ordering](&self, compare: F) -> Result[usize, usize]` |
| keyed binary search | `binary_search_by_key[K < Ord, F < FnMut(&T) -> K](&self, value: &K, key: F) -> Result[usize, usize]` |
| partition boundary | `partition_point[F < FnMut(&T) -> bool](&self, test: F) -> usize` |
| first match | `position[F < FnMut(&T) -> bool](&self, test: F) -> usize?` |
| comparator extrema | `min_by[F < FnMut(&T, &T) -> Ordering](&self, compare: F) -> T?`; `max_by` with the same signature |
| keyed compaction | `dedup_by_key[K < Eq, F < FnMut(&T) -> K](&mut self, key: F) -> void` |
| exact chunks | `chunks_exact['a](&'a self, size: usize) -> ChunksExact[T, 'a]` |

1. r[std-collections.list.swap-remove] `swap_remove(index)` returns the indexed element and replaces it with the last element, shortening the list without preserving order.
2. r[std-collections.list.swap-remove-bounds] An index at least the list length panics. Panic: `index-out-of-bounds`.
3. r[std-collections.list.swap-remove-cost] `swap_remove` takes constant time.
4. r[std-collections.list.splice] `splice(range, items)` returns a non-copyable `ListSplice` yielding the removed elements, with the same range bounds and panic as `drain`.
5. r[std-collections.list.splice-drop] Dropping the splice discards unvisited removed elements, consumes the replacement in order, and restores the original tail after the replacement.
6. r[std-collections.list.splice-borrow] `ListSplice` holds the mutable receiver borrow until dropped.
7. r[std-collections.list.splice-cursor] `ListSplice` implements `Iterator[T]`, `DoubleEndedIterator[T]` and `ExactSizeIterator[T]` over the remaining removed elements.
8. r[std-collections.list.resize-with] `resize_with(len, make)` truncates when shortening, or calls `make()` once per appended element until the length is `len`.
9. r[std-collections.list.is-sorted] `is_sorted()` returns whether every adjacent pair is nondecreasing under `PartialOrd`; an empty or singleton list returns true.
10. r[std-collections.list.is-sorted-by-key] `is_sorted_by_key(key)` tests successive keys for nondecreasing order, calling `key` once per visited element from left to right.
11. r[std-collections.list.is-sorted-unordered] Both sortedness methods return false at an unordered pair and stop at the first failing pair.
12. r[std-collections.list.starts-with] `starts_with(prefix)` returns whether the list begins with every element of `prefix`, using `Eq` in list order.
13. r[std-collections.list.ends-with] `ends_with(suffix)` returns whether the list ends with every element of `suffix`, using `Eq` in list order.
14. r[std-collections.list.prefix-suffix-empty] An empty prefix or suffix matches every list, and a longer prefix or suffix cannot match.
15. r[std-collections.list.binary-search-by] On a list ordered by `compare(element)`, `binary_search_by` returns `.Ok(index)` at equality or `.Err(index)` at the insertion position.
16. r[std-collections.list.binary-search-by-key] `binary_search_by_key(value, key)` searches an ascending key sequence by comparing each probed `key(element)` with `value`.
17. r[std-collections.list.search-probe-order] Binary searches and `partition_point` call callbacks in search order, at most once per probe, with O(log n) probes.
18. r[std-collections.list.search-duplicates] A binary search may return any matching index when keys compare equal.
19. r[std-collections.list.partition-point] For a true prefix followed by a false suffix, `partition_point(test)` returns the length of the true prefix.
20. r[std-collections.list.search-precondition] A search whose ordering or partition precondition is false may return an incorrect result, but remains within the list bounds.
21. r[std-collections.list.position] `position(test)` returns the first matching index in `.Some`, stopping there, or `.None` when no element matches.
22. r[std-collections.list.min-by.clone-elements] For `T < Clone`, `min_by(compare)` returns the first minimum, or `.None` for an empty list, comparing the current best with each subsequent element.
23. r[std-collections.list.max-by.clone-elements] For `T < Clone`, `max_by(compare)` returns the last maximum, or `.None` for an empty list, comparing the current best with each subsequent element.
24. r[std-collections.list.dedup-by-key] `dedup_by_key(key)` keeps each consecutive equal-key run's first element, comparing each key with the last kept key.
25. r[std-collections.list.dedup-key-once] Keyed compaction calls `key` exactly once per original element in list order.
26. r[std-collections.list.chunks-exact] `chunks_exact(size)` returns a lazy `ChunksExact[T, 'a]` cursor that borrows the list shared and yields consecutive read-only `Span[T, 'a]` values of exactly `size` elements. A change to the list while the cursor or a yielded span lives is an error, by [`ref.excl.shared`](../lang/13-values-and-references.md#r-ref.excl.shared). Error: `conflicting-access`.
27. r[std-collections.list.chunks-exact-size] A zero exact-chunk size panics. Panic: `explicit-panic`.
28. r[std-collections.list.chunks-exact-remainder] `ChunksExact.remainder()` returns the incomplete tail as a span, independently of cursor progress; an exact division gives an empty span.
29. r[std-collections.list.chunks-exact-cursor] `ChunksExact` implements `Iterator[Span[T, 'a]]`, `DoubleEndedIterator[Span[T, 'a]]` and `ExactSizeIterator[Span[T, 'a]]` over the remaining full chunks.
30. r[std-collections.list.as-span] `List[T]` implements [`std.rt.AsSpan[T]`](../lang/10-modules.md#r-module.rt.as-span.decl): `span_base()` is the place of its first element and `span_len()` is `len()`. It also overrides [`literal_extend_run`](iter.md#r-std-iter.literal.extend-run) with one `reserve` and one copy of the run's bytes.

> **Why.** Splicing reuses the existing borrowing drain and its tail restoration.
> Exact chunks are spans, as `chunks` returns, so a retained piece holds its list borrowed.
> Keyed compaction keeps hd's read-only, once-per-element callback contract.
> Rust's mutable, repeated key calls are unnecessary for the same stateless result.

### List Slices

`List.slice` builds a new value from explicit element offsets.

```hd complete
fn middle() -> List[i32]:
    [1, 2, 3].slice(1, 2)  # [2]
```

| Rule | Signature |
| --- | --- |
| r[std-collections.list.slice.clone-elements] | `slice(&self, start: usize, end: usize = self.len) -> List[T]` when `T < Clone` |

1. r[std-collections.list.slice.elements] The result contains the elements from `start` up to, but not including, `end`, in order.
2. r[std-collections.list.slice.value] It is a new list value; changing either list leaves the other unchanged.
3. r[std-collections.list.slice.bounds] An offset greater than the list length, or `start > end`, panics. Panic: `index-out-of-bounds`.
4. r[std-collections.list.slice.empty] Equal start and end offsets return an empty list, including at the list's length.
5. r[std-collections.list.slice.hd.clone-elements] For `T < Clone`, the method is ordinary hd and clones the selected elements.
6. r[std-collections.list.slice.default-end] `slice(start)` has the list's length as its `end`, so it holds the elements from `start` on.

> **Note.** A whole-list selection is `items.slice(0)`.
> A read-only window without an element copy is a [span](#spans).

### Spans

`span` gives a read-only live view of a list by borrowing it.


```text complete std/collections/list-methods/list-span.hd
use std.collections.Span

fn middle['a](items: &'a List[i32]) -> Span[i32, 'a]:
    items.span().slice(1..3)
```

`Span[T, 'a]` has this surface:

| Item | Signature |
| --- | --- |
| construction | `span['a](&'a self) -> Span[T, 'a]` on `List[T]` |
| `len` | `len(&self) -> usize` |
| `get` | `get(self, index: usize) -> (&'a T)?` |
| `slice` | `slice(self, range: Range[usize]) -> Span[T, 'a]` |
| index read | `Index[usize]` with `Out = T` |
| `iter` | `iter(self) -> SpanIter[T, 'a]` |
| `index_of_span` | `index_of_span['b](&self, needle: Span[T, 'b]) -> usize?` with `T < Eq` |

1. r[std-collections.span.type] `std.collections` declares `Span[T, 'a]` with private fields and the surface above.
2. r[std-collections.span.list] `list.span()` borrows the list for `'a` and returns a span covering every element.
3. r[std-collections.span.no-copy] Creating a span copies no element.
4. r[std-collections.span.import] `Span` is not a prelude name, so code that names it imports `std.collections.Span`.
5. r[std-collections.span.len] `len` returns the number of elements in the span.
6. r[std-collections.span.get] `get(index)` returns the indexed element as `&'a T` in `.Some`, or `.None` when the index is outside the span.
7. r[std-collections.span.index-copy] `span[index]` copies the indexed element; `&span[index]` borrows its place.
8. r[std-collections.span.index-range] An index outside the span is a checked runtime panic, even when the list has an element there. Panic: `index-out-of-bounds`.
9. r[std-collections.span.slice] `slice(start..end)` returns the elements at relative indices `start` up to, not including, `end`.
10. r[std-collections.span.slice-inclusive] `slice(start..=end)` includes the element at relative index `end`.
11. r[std-collections.span.slice-range] A slice bound outside the span, or a start after its exclusive end, is a checked runtime panic. Panic: `index-out-of-bounds`.
12. r[std-collections.span.slice-borrow] Slicing copies no element and returns another span that borrows the same list for `'a`.
13. r[std-collections.span.lifetime] A span cannot outlive its list; returning a span of a local list is an error. Error: `local-reference-escapes`.
14. r[std-collections.span.read-only] A span has no `IndexSet` implementation, so assigning through `span[index]` is an error. Error: `invalid-assignment-target`.
15. r[std-collections.span.iter] `iter()` returns a cursor that yields each element in span order as `&'a T`.
16. r[std-collections.span.cursor] A span's cursor type is `SpanIter[T, 'a]`, which `std.collections` declares with private fields.
17. r[std-collections.span.iter-lifetime] A span cursor retains the span's borrow for `'a`, so it cannot outlive the borrowed list. Error: `local-reference-outlives-local`.
18. r[std-collections.span.index-of-span] `index_of_span(needle)` compares elements with `Eq`. It returns `.Some` of the smallest relative index where all elements of `needle` match, or `.None` if none match. The span may hold arbitrary bytes, including invalid UTF-8.
19. r[std-collections.span.index-of-span.empty] An empty needle is at `.Some(0)`, as in `string.find`, even in an empty span.
20. r[std-collections.span.index-of-span.longer] A needle longer than the span gives `.None`.
21. r[std-collections.span.index-of-span.cost] The search makes at most a number of comparisons linear in the span's length plus the needle's.

> **Why.** `Span` supports borrowed reads without copying the list.
> Its explicit lifetime makes retention beyond the source list a compile-time error.

#### Mutable Spans

`span_mut` gives an exclusive mutable view of a list. Its indices remain
relative to the view, and every mutation preserves the list's length.

```hd complete
fn fill_zero(items: &mut List[i32]) -> void:
    let mut view = items.span_mut()
    view.fill(0)
```

| Operation | Signature or trait |
| --- | --- |
| whole-list view | `span_mut['a](&'a mut self) -> SpanMut[T, 'a]` |
| `len` | `len(&self) -> usize` |
| `get` | `get['b](&'b self, index: usize) -> (&'b T)?` |
| `get_mut` | `get_mut['b](&'b mut self, index: usize) -> (&'b mut T)?` |
| `slice_mut` | `slice_mut['b](&'b mut self, range: Range[usize]) -> SpanMut[T, 'b]` |
| index read | `Index[usize]` with `Out = T` |
| mutable element place | `IndexMut[usize]` |
| index write | `IndexSet[usize, T]` |
| `swap` | `swap(&mut self, left: usize, right: usize) -> void` |
| `fill` | `fill(&mut self, value: T) -> void` |

1. r[std-collections.span-mut.type] `std.collections` declares `SpanMut[T, 'a]` with private fields and the surface above.
2. r[std-collections.span-mut.list] `list.span_mut()` borrows the list mutably for `'a` and returns a mutable span covering every element.
3. r[std-collections.span-mut.no-copy] Creating or slicing a mutable span copies no element.
4. r[std-collections.span-mut.import] `SpanMut` is not a prelude name, so code that names it imports `std.collections.SpanMut`.
5. r[std-collections.span-mut.len] `len` returns the number of elements in the mutable span.
6. r[std-collections.span-mut.get] `get(index)` returns the indexed element as `&'b T` in `.Some`, or `.None` outside the span. It borrows the span for `'b`, so the span stays usable after the last use of the result.
7. r[std-collections.span-mut.get-mut] `get_mut(index)` returns the indexed element as `&'b mut T` in `.Some`, or `.None` outside the span. It borrows the span mutably for `'b`.
8. r[std-collections.span-mut.index] `span[index]` returns a copy of the indexed element, as a list's `items[i]` does. The read borrows the span only for the call, so the span stays usable; `get` gives a reference.
9. r[std-collections.span-mut.index-set] `span[index] = value` replaces the indexed element without changing the list's length.
10. r[std-collections.span-mut.index-range] An index read or write outside the span is a checked runtime panic. Panic: `index-out-of-bounds`.
11. r[std-collections.span-mut.slice] `slice_mut(start..end)` returns the elements at relative indices `start` up to, not including, `end`.
12. r[std-collections.span-mut.slice-inclusive] `slice_mut(start..=end)` includes the element at relative index `end`.
13. r[std-collections.span-mut.slice-range] An invalid mutable slice range is a checked runtime panic. Panic: `index-out-of-bounds`.
14. r[std-collections.span-mut.slice-borrow] Mutable slicing reborrows the span for `'b` and returns another span over the same list. The original span is unusable while the slice is live. Error: `conflicting-access`.
15. r[std-collections.span-mut.swap] `swap(left, right)` exchanges two indexed elements without changing the list's length.
16. r[std-collections.span-mut.swap-range] An out-of-range `swap` index is a checked runtime panic. Panic: `index-out-of-bounds`.
17. r[std-collections.span-mut.fill.clone-elements] For `T < Clone`, `fill(value)` replaces every element in the mutable span, cloning `value` except when moving it into the final slot.
18. r[std-collections.span-mut.lifetime] A mutable span cannot outlive its list. Error: `local-reference-escapes`.
19. r[std-collections.span-mut.receivers] `len`, `get`, `get_mut`, `slice_mut`, `swap` and `fill` borrow the span through `&self` or `&mut self` as shown in the table. One span can therefore serve any number of successive calls.
20. r[std-collections.span-mut.exclusive] While a mutable span is live, its source list may be used only through that span. Error: `conflicting-access`.
21. r[std-collections.span-mut.index-mut] `SpanMut` implements `IndexMut[usize]` and lends the indexed element mutably, with the same bounds check.

> **Why.** `SpanMut` exposes in-place element updates while the existing
> exclusive-borrow rules prevent changing the source list behind the view.

### Borrowing List Operations

These methods borrow their receiver, while the free function `counts` consumes its argument.
Costs count each callback, comparison, hash, and element copy as one operation.
Here `n` is the list length.

For `unique`, first occurrences determine the order.

```hd complete
fn distinct() -> List[i32]:
    [3, 1, 3].unique()  # [3, 1]
```

1. r[std-collections.list.map] `map(f)` calls `f` on each borrowed element in order and builds a list of the results in linear time.
2. r[std-collections.list.filter.clone-elements] For `T < Clone`, `filter(keep)` makes one linear pass, cloning matching elements in order.
3. r[std-collections.list.flat-map] `flat_map(f)` consumes the iterables returned by `f` in order, taking time linear in input and output lengths together.
4. r[std-collections.list.find.clone-elements] For `T < Clone`, `find(test)` examines elements through the first match, returning its clone in `.Some` or `.None` after an unsuccessful linear scan.
5. r[std-collections.list.enumerate] `enumerate()` creates a borrowing cursor in constant time, yielding each zero-based index paired with its element reference.
6. r[std-collections.list.zip.clone-elements] For `T < Clone` and `U < Clone`, `zip(&other)` borrows both lists and clones corresponding pairs in time linear in the shorter length.
7. r[std-collections.list.span] `span()` borrows the entire list as a read-only `Span` in constant time.
8. r[std-collections.list.span-mut] `span_mut()` exclusively borrows the entire list as a writable `SpanMut` in constant time.
9. r[std-collections.list.chunks-spans] `chunks(size)` partitions the list into consecutive spans in order, taking constant time per span.
10. r[std-collections.list.windows] `windows(size)` returns a span for each full run of `size` consecutive elements, taking constant time per span.
11. r[std-collections.list.partition.clone-elements] For `T < Clone`, `partition(keep)` stably clones elements into matching and remaining lists in one linear pass.
12. r[std-collections.list.group-by.clone-elements] For `T < Clone`, `group_by(key)` builds ordered lists of copies by key in expected linear time.
13. r[std-collections.list.counts] `counts(items)` consumes the list and tallies each distinct element in expected linear time.
14. r[std-collections.list.unique.clone-elements] For `T < Clone & Eq & Hash`, `unique()` clones first occurrences in input order in expected linear time.
15. r[std-collections.list.join] `join(separator)` inserts the separator between consecutive strings in time linear in the element count plus output bytes.
16. r[std-collections.list.sum] `sum()` starts at zero and performs one addition per element in order.
17. r[std-collections.list.min.clone-elements] For `T < Clone & Ord`, `min()` selects the first minimum in one linear scan.
18. r[std-collections.list.max.clone-elements] For `T < Clone & Ord`, `max()` selects the last maximum in one linear scan.
19. r[std-collections.list.min-by-key.clone-elements] For `T < Clone`, `min_by_key(key)` selects the first minimum key's element in one pass, evaluating each key once.
20. r[std-collections.list.max-by-key.clone-elements] For `T < Clone`, `max_by_key(key)` selects the last maximum key's element in one pass, evaluating each key once.
21. r[std-collections.list.sorted.clone-elements] For `T < Clone & Ord`, `sorted()` returns a stable ascending clone using O(n log n) comparisons.
22. r[std-collections.list.sorted-by.clone-elements] For `T < Clone`, `sorted_by(compare)` returns a stable clone ordered by O(n log n) calls to `compare`.
23. r[std-collections.list.sorted-by-key.clone-elements] For `T < Clone`, `sorted_by_key(key)` stably sorts a clone using one key evaluation per element and O(n log n) key comparisons.

## List Helpers

`std` also gives `List[T]` helpers that sort, group, split, and search a
list without a hand-written loop:

```text complete std/collections/list-helpers/list-sorted-by-key.hd|std/collections/list-helpers/list-group-by.hd|std/collections/list-helpers/list-partition-search.hd|std/collections/list-helpers/list-flat-map-windows.hd|std/collections/list-helpers/list-by-key-dedup.hd
use std.collections.Span

struct Task:
    name: string
    owner: string
    hours: i32

fn plan(tasks: List[Task]) -> List[Task]:
    tasks.sorted_by_key(fn(task: &Task) -> i32: task.hours)

fn by_owner(tasks: List[Task]) -> Map[string, List[Task]]:
    tasks.group_by(fn(task: &Task) -> string: task.owner)

fn has_long(tasks: List[Task]) -> bool:
    tasks.any(fn(task: &Task) -> bool: task.hours > 8)

fn steps['a](readings: &'a List[i32]) -> List[Span[i32, 'a]]:
    readings.windows(2)  # views of [1, 4] and [4, 9] for [1, 4, 9]

fn shortest(tasks: List[Task]) -> Task?:
    tasks.min_by_key(fn(task: &Task) -> i32: task.hours)  # the first of equal hours

fn owners(tasks: List[Task]) -> List[string]:
    tasks.map(fn(task: &Task) -> string: task.owner).unique()  # ["bo", "al"] for bo, al, bo
```

| Receiver | Methods |
| --- | --- |
| `List[T]` | `sorted_by_key[K < Ord, F < FnMut(&T) -> K](&self, key: F) -> List[T]`; `group_by[K < Eq & Hash, F < FnMut(&T) -> K](&self, key: F) -> Map[K, List[T]]`; `partition[F < FnMut(&T) -> bool](&self, keep: F) -> (List[T], List[T])`; `any[F < FnMut(&T) -> bool](&self, test: F) -> bool`; `all[F < FnMut(&T) -> bool](&self, test: F) -> bool`; `find[F < FnMut(&T) -> bool](&self, test: F) -> T?`; `flat_map[U, I < Iterable[U], F < FnMut(&T) -> I](&self, transform: F) -> List[U]`; `windows['a](&'a self, size: usize) -> List[Span[T, 'a]]` |
| `List[T]` | `min_by_key[K < Ord, F < FnMut(&T) -> K](&self, key: F) -> T?`; `max_by_key[K < Ord, F < FnMut(&T) -> K](&self, key: F) -> T?` |
| `List[T]`, when `T < Eq` | `contains(&self, value: &T) -> bool`; `index_of(&self, value: T) -> usize?`; `dedup(&mut self) -> void` |
| `List[T]`, when `T < Clone & Eq & Hash` | `unique(&self) -> List[T]` |
| `List[T]`, when `T < Clone & Ord` | `sorted(&self) -> List[T]`; `sort(&mut self) -> void`; `min(&self) -> T?`; `max(&self) -> T?` |
| `List[T]`, when `T < Num` | `sum(&self) -> T` |

1. r[std-collections.helper.unchanged] Each helper but `retain`, `sort`, `sort_by`, `sort_by_key`, and `swap` leaves its receiver unchanged, and each one that returns a list returns a new list.
2. r[std-collections.helper.callback-sequence-order] A sequential helper with a unary element callback calls it in list order, at most once per visited element.
3. r[std-collections.helper.callback-row] Each callback has the empty row, as `Iterator.filter`'s `keep` does. A function value whose row lists a requirement key does not fit it. Error: `type-mismatch`.
4. r[std-collections.helper.sorted-by-key] `sorted_by_key(key)` returns the elements in ascending order of `key(element)` by `Ord`, and calls `key` once per element.
5. r[std-collections.helper.sorted] `sorted` returns the elements in ascending order by `Ord`.
6. r[std-collections.helper.stable] Both sorts are stable: elements that compare equal keep their order.
7. r[std-collections.helper.group-by] `group_by(key)` maps each key that `key` returns to the list of the elements that gave it, in list order.
8. r[std-collections.helper.partition] `partition(keep)` returns the elements for which `keep` is true, then the rest, each in list order.
9. r[std-collections.helper.any-all] `any(test)` is true when `test` is true for some element, and `all(test)` when it is true for every element. So on an empty list `any` is false and `all` is true.
10. r[std-collections.helper.find-copy] `find(test)` returns a copy of the first element for which `test` is true in `.Some`, or `.None` when there is none.
11. r[std-collections.helper.short-circuit] `any`, `all`, and `find` call `test` on no element after the first one that decides the result.
12. r[std-collections.helper.flat-map.iterable-borrow] `flat_map(transform)` borrows each source element for `transform` and appends every returned iterable's item into one result list, in source order.
13. r[std-collections.helper.windows.views] `windows(size)` orders its read-only spans by increasing starting index.
14. r[std-collections.helper.windows.short] A list with fewer than `size` elements gives `[]`.
15. r[std-collections.helper.windows.size] A `size` below 1 panics, as it does for `chunks`. Panic: `explicit-panic`.
16. r[std-collections.helper.contains-borrowed] `contains(value: &T)` is true when an element equals the borrowed value by `Eq`. `index_of(value)` returns the index of the first such element in `.Some`, or `.None`.
17. r[std-collections.helper.min-max.copy-ties] Under `Ord`, `min` returns a copy of the first smallest element and `max` a copy of the last largest. Both use `.Some`, matching Rust's `Iterator::min` and `Iterator::max`. An empty list gives `.None`.
18. r[std-collections.helper.sum] `sum` returns the total of the elements, added with `+` in list order from 0 of type `T`, so an empty list gives 0.
19. r[std-collections.helper.sum.overflow] An integer total that leaves the range of `T` panics, as `+` does. Panic: `integer-overflow`.
20. r[std-collections.helper.sum.iterator] `items.sum()` returns what `items.into_iter().sum()` returns.
21. r[std-collections.helper.by-key.copy-ties] `min_by_key(key)` copies the first element with the smallest key under `Ord`. `max_by_key(key)` copies the last element with the largest key. Each returns the copy in `.Some` or gives `.None` for an empty list. Ties follow `min` and `max`, as in Rust's `Iterator::min_by_key` and `Iterator::max_by_key`.
22. r[std-collections.helper.dedup-in-place] `dedup(&mut self) -> void` removes consecutive equal elements in place, keeping the first in each run, as Rust's `Vec::dedup` does.
23. r[std-collections.helper.unique] `unique` returns the list without each element that equals an earlier element, so every distinct element stays once, at its first position.
24. r[std-collections.helper.callback-generic-ref] Each List closure parameter is generic over `F < FnMut(...)`, with borrowed `&T` elements and two borrowed elements for comparators. Each receiver is `&self`, or `&mut self` for a method that changes the list.
25. r[std-collections.helper.retain] `retain(keep)` keeps the elements for which `keep` is true, in list order, and drops the rest, in place.
26. r[std-collections.helper.sort] `sort` puts the elements in ascending order by `Ord`, in place.
27. r[std-collections.helper.sort-by] `sort_by(compare)` puts the elements in ascending order by `compare`, in place.
28. r[std-collections.helper.sort-by-key] `sort_by_key(key)` puts the elements in ascending order of `key(element)` by `Ord`, in place, and calls `key` once per element.
29. r[std-collections.helper.sort.stable] `sort`, `sort_by`, and `sort_by_key` are stable, as `sorted_by` is: elements that compare equal keep their order.
30. r[std-collections.helper.swap] `swap(a, b)` exchanges the elements at `a` and `b`. An index that is not less than `len()` panics. Panic: `index-out-of-bounds`.

| Call | Result |
| --- | --- |
| `[3, 1, 2].partition(fn(n: &i32) -> bool: n > 1)` | `([3, 2], [1])` |
| `[1, 2].flat_map(fn(n: &i32) -> List[i32]: [*n, *n])` | `[1, 1, 2, 2]` |
| `[1, 2, 3].windows(2)` | views of `[1, 2]` and `[2, 3]` |
| `[1, 2].windows(3)` | `[]` |
| `[5, 7, 5].index_of(5)` | `.Some(0)` |
| `[2, 9, 4].max()` | `.Some(9)` |
| `["bb", "a", "cc"].max_by_key(fn(w: &string) -> usize: w.len())` | `.Some("cc")` |
| `xs.dedup()` on mutable `xs = [1, 1, 2, 1]` | `()`; `xs` becomes `[1, 2, 1]` |
| `[1, 1, 2, 1].unique()` | `[1, 2]` |
| `[1, 2, 3].sum()` | `6` |
| `[0.5, 0.25].sum()` | `0.75` |
| `[]` of `i64`, `.sum()` | `0` |

```text mixed std/collections/list-helpers/list-windows-size.hd
fn paged(items: List[i32]) -> List[List[i32]]:
    items.windows(0)  # panics with explicit-panic
```

> **Why.** The names are Rust's (`sort_by_key`, `partition`, `windows`,
> `any`, `all`, `find`, `flat_map`, `contains`, `min`, `max`), Kotlin's
> `groupBy`, and Python's `list.index`. A sort copies, as `sorted_by`
> does, since hd has no consuming methods. `min` picks the first of equal
> elements and `max` the last, as Rust's `Iterator::min` and
> `Iterator::max` do, and as `std.cmp` and `Iterator` do here. `sum` is Python's `sum` and Rust's `Iterator::sum`; a list
> has it as a method beside `min` and `max`, since a list is not an
> iterator.
>
> `dedup` is `Vec::dedup`, which removes every duplicate only
> from a sorted list; `unique` is what Python's `dict.fromkeys` gives for
> a list that is not sorted. The names differ because the results differ.

### Counts

`counts` tallies how often each element occurs:

```text complete std/collections/list-helpers/list-counts.hd
use std.collections.counts

fn tally(words: List[string]) -> Map[string, usize]:
    counts(words)  # {"a": 2, "b": 1} for ["a", "b", "a"]
```

1. r[std-collections.counts.decl] `std.collections` declares `pub fn counts[T < Eq & Hash](items: List[T]) -> Map[T, usize]`. Code imports it, as in `use std.collections.counts`.
2. r[std-collections.counts.value] The map has one entry per distinct element of `items`, and its value is the number of elements equal to that one.
3. r[std-collections.counts.empty] An empty list gives an empty map.

> **Why.** `counts` is Python's `collections.Counter` as a plain map, so
> the `Map` methods read it.

## Map Methods

`std` gives `Map[K, V]` these methods, beside the [core ones](#core-list-and-map-methods):

| Receiver | Methods |
| --- | --- |
| `Map[K, V]` | `with_capacity(capacity: usize) -> Map[K, V]`; `capacity(&self) -> usize`; `shrink_to_fit(&mut self) -> void`; `reserve(&mut self, additional: usize) -> void`; `get_or_insert(&mut self, key: K, default: V) -> &mut V`; `get_mut['a](&'a mut self, key: &K) -> (&'a mut V)?`; `contains_key(&self, key: &K) -> bool`; `keys(&self) -> MapKeys[K, V]`; `values(&self) -> MapValues[K, V]`; `is_empty(&self) -> bool`; `entries(&self) -> List[(K, V)]` |
| `Map[K, usize]` | `most_common(&self, n: usize) -> List[(K, usize)]` |

> **Note.** A loop over a map value consumes its `(K, V)` entries. Loops
> over `&Map` borrow `(&K, &V)`, and loops over `&mut Map` borrow `(&K, &mut V)`
> ([Element Reference Loops](../lang/06-control-flow.md#element-reference-loops)).
> `keys` and `values` return lazy cursors of shared references; `.collect()` materializes a list.
> `entries` returns a list of cloned pairs.

```text complete std/collections/map-methods/map-keys-values.hd|std/collections/map-methods/map-entries-most-common.hd
use std.collections.counts

fn shelf_count(stock: &Map[string, List[string]], item: string) -> usize:
    match stock.get_ref(&item):  # &List[string]?: borrows the stored list
        .Some(shelves) => shelves.len()
        .None => 0

fn summary(stock: Map[string, i32]) -> string:
    if stock.contains_key(&"tea"):
        return "${stock.keys().count()} items"
    "no tea"

fn top_words(words: List[string]) -> List[(string, usize)]:
    counts(words).most_common(2)  # [("a", 3), ("b", 2)] for ["a", "b", "a", "c", "b", "a"]

fn pairs(stock: Map[string, i32]) -> List[(string, i32)]:
    stock.entries()  # ("tea", 3) and ("milk", 1), in the map's order

fn tally(words: List[string]) -> Map[string, usize]:
    let mut found: Map[string, usize] = {}
    for word in words:
        *found.get_or_insert(word, 0) += 1
    found
```

1. r[std-collections.map.get-borrowed] `get(key: &K)` returns `.Some` of a shared reference to the stored value or `.None` if no key compares equal. The map's receiver borrow determines the reference lifetime. The lookup requires `Copy` on neither `K` nor `V`.
2. r[std-collections.map.get-or-insert] `get_or_insert(key, default)` returns a mutable reference to the stored value when the map has an equal key, and drops `default` without replacing the value.
3. r[std-collections.map.get-or-insert.missing] When the map has no equal key, `get_or_insert` inserts `(key, default)` and returns a mutable reference to the inserted value.
4. r[std-collections.map.get-or-insert.reference] The reference that `get_or_insert` returns is dependent on its receiver by [`ref.dep.elide`](../lang/13-values-and-references.md#r-ref.dep.elide).
5. r[std-collections.map.get-or-insert.probe-once] Each `get_or_insert` call invokes the key's `Hash` implementation once and performs one map search, reusing a missing search position for insertion.
6. r[std-collections.map.contains-key] `contains_key(key)` is true exactly when the map has an entry whose key equals `key`.
7. r[std-collections.map.keys.ref-cursor] `keys()` borrows the map and returns a `MapKeys[K, V, 'a]` cursor yielding shared references to the map's keys in its [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic).
8. r[std-collections.map.values.cursor] `values()` borrows the map and returns a `MapValues[K, V, 'a]` cursor yielding a `&'a V` for each value, in the same order.
9. r[std-collections.map.cursor.borrow] Each returned cursor holds a shared borrow of the map. Changing the map while any cursor lives violates [`ref.excl.shared`](../lang/13-values-and-references.md#r-ref.excl.shared). Error: `conflicting-access`.
10. r[std-collections.map.is-empty] `is_empty` is true exactly when `len()` is 0.
11. r[std-collections.map.entries.clone-elements] For `V < Clone`, `entries` returns the map's `(key, value)` pairs in its [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic), which is the order of `keys` and `values`, as a new list.
12. r[std-collections.map.most-common] `most_common(n)` returns the `n` pairs of the map with the largest values, largest first, or every pair when `n` is at least `len()`. An `n` of 0 gives `[]`.
13. r[std-collections.map.most-common.tie-order] Pairs with equal values keep the map's [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic), which is the same in every run.

14. r[std-collections.map.keys.ref-cursor-type] `std.collections` declares `MapKeys[K < Eq & Hash, V, 'a]` with private fields and implementing `Iterator[&'a K]`.
15. r[std-collections.map.values.cursor-type] `std.collections` declares `MapValues[K < Eq & Hash, V, 'a]` with private fields and implementing `Iterator[&'a V]`.

16. r[std-collections.map.with-capacity] `new()` returns an empty map. `with_capacity(capacity)` returns an empty map whose first `capacity` new entries need no growth.
17. r[std-collections.map.reserve] `reserve(additional)` preserves every entry and reserves room for at least `additional` new entries without growth, including after removals.
18. r[std-collections.map.reserve-overflow] A capacity request exceeding the address space or heap panics in every build profile. Panic: `heap-exhausted`.
19. r[std-collections.map.capacity] `capacity()` returns the current length plus room for new entries before automatic growth, accounting for slots occupied by removed entries.
20. r[std-collections.map.shrink-to-fit] `shrink_to_fit()` rebuilds the smallest table for the current entries, preserving their order; an empty map has capacity zero.
21. r[std-collections.map.get-mut.optional] `get_mut(key)` returns a mutable reference to the existing value in `.Some`, or `.None` without inserting when no equal key exists.
22. r[std-collections.map.get-mut.reference] The returned reference lives for the mutable receiver borrow.
23. r[std-collections.map.get-mut.probe-once] A nonempty `get_mut` invokes the key's `Hash` once and performs one search; an empty map returns `.None` without either.


> **Why.** `keys` and `values` borrow the map, as Rust's `HashMap::keys` and `values` do.
> `entries` remains a list for sorting or indexing. `most_common` is
> Python's `Counter.most_common`; a stable sort over the map's order gives
> its tie rule with no extra bookkeeping. `get_or_insert` is Rust's
> `HashMap::entry(key).or_insert(default)` operation without exposing an
> entry object that holds a reference.

### Map Bulk Changes

```hd complete
fn add_entry(values: &mut Map[string, i32]) -> void:
    values.extend([("one", 1)])
```

| Item | Signature |
| --- | --- |
| retaining | `retain[F < FnMut(&K, &mut V) -> bool](&mut self, keep: F) -> void` |
| extending | `extend[I < Iterable[(K, V)]](&mut self, other: I) -> void` |
| draining | `drain['a](&'a mut self) -> MapDrain[K, V, 'a]` |

1. r[std-collections.map.retain] `retain(keep)` visits each entry once in iteration order, lets `keep` change its value, and removes entries for which it returns false.
2. r[std-collections.map.extend] `extend(other)` inserts each yielded pair in order, replacing the value of an equal key as indexed assignment does.
3. r[std-collections.map.extend-last-wins] When `other` yields equal keys more than once, the value of the last such pair stays.
4. r[std-collections.map.drain] `drain()` empties the map and returns a non-copyable `MapDrain[K, V, 'a]` that borrows its receiver mutably and yields entries in iteration order.
5. r[std-collections.map.drain-drop] Dropping the drain discards every unvisited entry and leaves the map empty.

> **Note.** Map draining takes no positional range, as in Rust.

See also: [Map Key Types](../lang/04-type-system.md#map-key-types).

## Set, Deque, And Heap Values

`Set[T]`, `Deque[T]` and `Heap[T]` are structs over a list or map.
Each is a unique value. Binding, assigning or passing one moves it.
Use `.clone()` to copy a set or deque.

```text complete std/collections/set-deque-and-heap-values/collection-structs-copy-and-share.hd
use std.collections.Deque

fn with_last(queue: Deque[string]) -> Deque[string]:
    let mut own = queue
    own.push_back("last")
    own

fn enqueue(queue: &mut Deque[string], name: string) -> void:
    queue.push_back(name)  # changes the caller's deque

fn both(queue: Deque[string]) -> (Deque[string], Deque[string]):
    (queue.clone(), queue)
```

1. r[std-collections.struct.value] Binding, assigning, passing, returning, or storing a `Set`, `Deque`, or `Heap` by value moves its backing collection.
2. r[std-collections.struct.cost] Moving one of these collections transfers its storage in constant time.
3. r[std-collections.struct.clone] `clone()` returns an independent copy of a `Set` or a `Deque` whose elements implement `Clone`, as [`types.coll.clone`](../lang/04-type-system.md#r-types.coll.clone) states for a list.
4. r[std-collections.struct.receiver-mut] Methods that change a collection, such as `push_back`, `insert`, and `pop`, take `&mut self`.
5. r[std-collections.struct.lend-or-box] To change the caller's collection, a function takes `&mut Set[T]`, `&mut Deque[T]` or `&mut Heap[T]`. Changes through that reference affect the original place. For two holders, box the collection. For example, `box(queue)` gives a `*mut Deque[T]`.

> **Why.** These types were shared objects. As values they follow the
> collection they wrap, so a move transfers ownership and a borrow permits temporary access.

See also: [Reference Receivers](../lang/07-functions.md#reference-receivers)
for temporary calls and `not-writable` on read-only places.

## Set

A `Set[T]` holds distinct elements, in a deterministic order:

```text complete std/collections/set/set-basics.hd|std/collections/set/set-collect.hd
use std.collections.Set

fn unique(words: List[string]) -> List[string]:
    let mut seen: Set[string] = Set::new()
    let mut kept: List[string] = []
    for word in words:
        if seen.insert(word):
            kept.push(word)
    kept  # ["b", "a"] for ["b", "a", "b"]

fn distinct(words: List[string]) -> Set[string]:
    words.into_iter().collect()
```

`Set[T < Eq & Hash]` has this surface:

| Item | Signature |
| --- | --- |
| `new` | `Set::new() -> Set[T]` |
| capacity | `with_capacity(capacity: usize) -> Set[T]`; `reserve(&mut self, additional: usize) -> void`; `capacity(&self) -> usize` |
| `len`, `is_empty` | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| `contains` | `contains(&self, value: &T) -> bool` |
| `insert`, `remove` | `insert(&mut self, value: T) -> bool`; `remove(&mut self, value: &T) -> bool` |
| `union`, `intersection` | `union['a](&'a self, other: &'a Set[T]) -> Union[T, 'a]`; `intersection['a](&'a self, other: &'a Set[T]) -> Intersection[T, 'a]` |
| changes | `clear(&mut self) -> void`; `retain[F < FnMut(&T) -> bool](&mut self, keep: F) -> void`; `extend[I < Iterable[T]](&mut self, other: I) -> void` |
| draining | `drain['a](&'a mut self) -> SetDrain[T, 'a]` |
| differences | `difference['a](&'a self, other: &'a Set[T]) -> Difference[T, 'a]`; `symmetric_difference['a](&'a self, other: &'a Set[T]) -> SymmetricDifference[T, 'a]` |
| relations | `is_subset(&self, other: &Set[T]) -> bool`; `is_superset(&self, other: &Set[T]) -> bool`; `is_disjoint(&self, other: &Set[T]) -> bool` |
| iteration | `iter['a](&'a self) -> SetIter[T, 'a]` and `Iterable[T]` for `Set[T]`, `Iterable[&'a T]` for `&'a Set[T]` |
| `collect` | `FromIterator[T]` |
| literal | `FromListLiteral[T]` |
| equality | `Eq` |
| `Debug` | when `T < Debug` |

1. r[std-collections.set.operation-surface.parity] `std.collections` declares `Set[T < Eq & Hash]` with private fields and exactly the listed surface; programs import it with `use std.collections.Set`.
2. r[std-collections.set.distinct] A set holds elements no two of which are equal by `Eq`. `new` returns an empty set.
3. r[std-collections.set.len] `len` returns the number of elements, and `is_empty` is true exactly when that number is 0.
4. r[std-collections.set.contains-borrowed] `contains(value: &T)` is true exactly when the set has an element equal to the borrowed value.
5. r[std-collections.set.insert] `insert(value)` adds `value` and returns `true` when the set has no element equal to it. Otherwise it changes nothing and returns `false`.
6. r[std-collections.set.remove] `remove(value)` removes the element equal to `value` and returns `true`. When there is none, it changes nothing and returns `false`.
7. r[std-collections.set.iter] Iterating a set yields its elements in the order that a map's keys would have after the same inserts and removes, by [`types.map.order.deterministic`](../lang/04-type-system.md#r-types.map.order.deterministic).
8. r[std-collections.set.ref-cursor] `SetIter[T, 'a]` implements `Iterator[&'a T]`; `SetIntoIter[T]` implements `Iterator[T]`.
9. r[std-collections.set.cursor.borrow] The cursor from `iter()` or `&set` borrows the set shared for its lifetime. Mutating the set during this borrow violates [`ref.excl.shared`](../lang/13-values-and-references.md#r-ref.excl.shared). To change the set during traversal, iterate a clone. Error: `conflicting-access`.
10. r[std-collections.set.eq] Two sets are equal when each element of one equals an element of the other, in any order.
11. r[std-collections.set.collect-distinct] A set implements `FromIterator[T]`. The collected set holds each distinct item once, and an empty iterator gives an empty set.
12. r[std-collections.set.with-capacity] `with_capacity(capacity)` returns an empty set whose first `capacity` distinct insertions need no growth.
13. r[std-collections.set.reserve] `reserve(additional)` preserves every element while reserving room for at least `additional` further distinct elements.
14. r[std-collections.set.capacity] `capacity()` returns the current size plus room for distinct insertions before growth, as the backing map does.
15. r[std-collections.set.clear.value] `clear()` removes all elements, as `Map.clear` does.
16. r[std-collections.set.retain.ordered] `retain(keep)` calls `keep` once per element in iteration order and keeps exactly the accepted elements in that order.
17. r[std-collections.set.extend.iterable] `extend(other)` inserts each element of `other` in iteration order; equal existing elements keep their stored value and position.
18. r[std-collections.set.drain.borrowed] `drain()` empties the set and returns a non-copyable `SetDrain[T, 'a]` holding its mutable borrow and yielding removed elements in their original order.
19. r[std-collections.set.drain.type] `std.collections` declares `SetDrain[T < Eq & Hash, 'a]` with private fields and implementations of `Iterator[T]` and `ExactSizeIterator[T]`.
20. r[std-collections.set.drain.exact-size] A drain's `len()` is the number of unvisited removed elements; dropping it discards those elements.
21. r[std-collections.set.difference.ref-type] `std.collections` declares `Difference[T < Eq & Hash, 'a]` with private fields, implementing `Iterator[&'a T]`.
22. r[std-collections.set.difference.borrows] `difference(other)` lazily yields elements belonging to this set but not `other`, in this set's order, while borrowing both sets.
23. r[std-collections.set.symmetric-difference.ref-type] `std.collections` declares `SymmetricDifference[T < Eq & Hash, 'a]` with private fields, implementing `Iterator[&'a T]`.
24. r[std-collections.set.symmetric-difference.borrows] `symmetric_difference(other)` lazily yields this set's difference followed by the other set's difference, while borrowing both sets.
25. r[std-collections.set.relation.subset] `is_subset(other)` is true exactly when every element of this set belongs to `other`, including when this set is empty.
26. r[std-collections.set.relation.superset] `is_superset(other)` returns `other.is_subset(self)`.
27. r[std-collections.set.relation.disjoint] `is_disjoint(other)` is true exactly when no element belongs to both sets; it searches the smaller set first.
28. r[std-collections.set.iter.borrow-refs] `set.iter()` and `(&set).into_iter()` create a borrowing cursor in constant time, yielding shared references to keys in set order.
29. r[std-collections.set.iter.consume] `set.into_iter()` moves the set into a cursor in constant time and yields its elements in set order.
30. r[std-collections.set.literal] A set implements [`FromListLiteral[T]`](iter.md#r-std-iter.literal.traits), so a list literal or comprehension builds a set where one is expected. It inserts the items in order, as `insert` does, and `[]` is an empty set.

> **Note.** `lib/std` builds a set over a `Map` whose values carry no
> meaning, so `insert`, `remove`, and `contains` take expected constant
> time, by [`module.map.complexity`](../lang/10-modules.md#r-module.map.complexity).

> **Why.** `insert` and `remove` report whether they changed the set, as
> Rust's `HashSet` methods do, so a loop that skips duplicates needs no
> second lookup. A set iterates in a map's deterministic order, so its
> iteration and `Debug` text are the same in every run.

## Deque

A `Deque[T]` is a double-ended queue: a sequence that grows and shrinks
at both ends.

```text complete std/collections/deque/deque-ends.hd
use std.collections.Deque

fn rotate(items: List[i32]) -> List[i32]:
    let mut queue: Deque[i32] = Deque::new()
    for item in items:
        queue.push_back(item)
    match queue.pop_front():
        .Some(first) => queue.push_back(first)
        .None => pass
    let mut rotated: List[i32] = []
    for item in queue:
        rotated.push(item)
    rotated  # [2, 3, 1] for [1, 2, 3]
```

`Deque[T]` has this surface:

| Item | Signature |
| --- | --- |
| `new` | `Deque::new() -> Deque[T]` |
| capacity | `with_capacity(capacity: usize) -> Deque[T]`; `reserve(&mut self, additional: usize) -> void`; `capacity(&self) -> usize` |
| `len`, `is_empty` | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| `push_front`, `push_back` | `push_front(&mut self, value: T) -> void`, and the same for `push_back` |
| `pop_front`, `pop_back` | `pop_front(&mut self) -> T?`, and the same for `pop_back` |
| `front`, `back` | `front(&self) -> T?`, and the same for `back` |
| `get` | `get(&self, index: usize) -> T?` |
| `insert`, `remove` | `insert(&mut self, index: usize, value: T) -> void`; `remove(&mut self, index: usize) -> T?` |
| `clear`, `truncate` | `clear(&mut self) -> void`; `truncate(&mut self, len: usize) -> void` |
| `extend`, `append` | `extend[I < Iterable[T]](&mut self, other: I) -> void`; `append(&mut self, other: &mut Deque[T]) -> void` |
| `split_off`, `resize` | `split_off(&mut self, at: usize) -> Deque[T]`; `resize(&mut self, len: usize, value: T) -> void` |
| `retain`, `swap` | `retain[F < FnMut(&T) -> bool](&mut self, keep: F) -> void`; `swap(&mut self, a: usize, b: usize) -> void` |
| `drain` | `drain(&mut self, range: Range[usize]) -> DequeDrain[T]` |
| `contains` | `contains(&self, value: &T) -> bool` when `T < Eq` |
| iteration | `Iterable[T]` |
| borrowed iteration | `iter['a](&'a self) -> DequeBorrowIter[T, 'a]`; `Iterable[&'a T] for &'a Deque[T]` |
| equality | `Eq` when `T < Eq` |
| `Debug` | when `T < Debug` |
| `collect` | `FromIterator[T]` |
| literal | `FromListLiteral[T]` |

1. r[std-collections.deque.collect-surface] `std.collections` declares `Deque[T]` with private fields, the surface in the table above, and no other method or trait implementation. Code imports it, as in `use std.collections.Deque`.
2. r[std-collections.deque.order] A deque holds a sequence of elements from its front to its back. `new` returns an empty deque.
3. r[std-collections.deque.len] `len` counts the elements in the deque. `is_empty` reports whether the deque holds zero elements.
4. r[std-collections.deque.push] `push_front(value)` adds `value` before the front, and `push_back(value)` adds it after the back.
5. r[std-collections.deque.pop] `pop_front` removes the front element and returns it in `.Some`, and `pop_back` does the same at the back. On an empty deque, each returns `.None` and changes nothing.
6. r[std-collections.deque.ends-copy.clone-elements] For `T < Clone`, `front` and `back` return a clone of the front and the back element without removing it, or `.None` when the deque is empty.
7. r[std-collections.deque.get-copy.clone-elements] For `T < Clone`, `get(i)` returns a clone of the element `i` places from the front in `.Some`, so `get(0)` is the front. An `i` that is not less than `len` gives `.None`.
8. r[std-collections.deque.iter] Iterating a deque yields its elements from front to back, each as `T`.
9. r[std-collections.deque.iter.borrow] The inherent `iter['a](&'a self) -> DequeBorrowIter[T, 'a]` borrows elements from front to back as `&'a T`.
10. r[std-collections.deque.iter.borrow.cost] Constructing or advancing this borrowed cursor takes constant time, without copying, retaining or releasing the deque.
11. r[std-collections.deque.iter.borrow.iterable] A borrowed `&'a Deque[T]` implements `Iterable[&'a T]` with `DequeBorrowIter[T, 'a]` as its cursor.
12. r[std-collections.deque.cursor] A deque's cursor type is `DequeIter[T]`, which `std.collections` declares with private fields.
13. r[std-collections.deque.iter.consume] A loop over a deque value consumes it. As for lists ([`flow.for.consume`](../lang/06-control-flow.md#r-flow.for.consume)), `into_iter` moves the deque into its `DequeIter[T]`. The iterator owns the elements and yields them front first. A `DequeBorrowIter` holds a shared borrow, so changing the deque while it lives violates [`ref.excl.shared`](../lang/13-values-and-references.md#r-ref.excl.shared). Error: `conflicting-access`.
14. r[std-collections.deque.eq] Two deques are equal when they have the same length and equal elements in the same order from the front, as two lists are.
15. r[std-collections.deque.collect] A deque implements `FromIterator[T]`, collecting every element in source order.
16. r[std-collections.deque.with-capacity] `with_capacity(capacity)` returns an empty `Deque` whose first `capacity` pushes need no growth.
17. r[std-collections.deque.reserve] `reserve(additional)` preserves elements and their order, and makes room for at least `additional` further pushes.
18. r[std-collections.deque.capacity] `capacity()` returns the number of elements the current storage can hold without growing.
19. r[std-collections.deque.insert] `insert(index, value)` puts `value` at `index`, so `get(index)` returns it, and the elements from `index` on each move one place toward the back. `insert(len(), value)` adds it after the back. An `index` greater than `len` panics with `index-out-of-bounds`.
20. r[std-collections.deque.remove] `remove(index)` removes the element at `index` and returns it in `.Some`; the elements after it each move one place toward the front. An `index` that is not less than `len` returns `.None` and changes nothing.
21. r[std-collections.deque.clear] `clear()` removes every element, so `len()` is 0 after it, and keeps the capacity.
22. r[std-collections.deque.truncate] `truncate(len)` keeps the first `len` elements and removes the rest. A `len` that is not less than the deque's length changes nothing.
23. r[std-collections.deque.extend] `extend(other)` adds each element of `other` after the back, in `other`'s iteration order, as `push_back` does, and consumes `other`.
24. r[std-collections.deque.append] `append(other)` adds every element of `other` after the back, front first, and leaves `other` empty.
25. r[std-collections.deque.split-off] `split_off(at)` returns a new deque of the elements from `at` on, front first, and keeps the first `at`. An `at` greater than `len` panics with `index-out-of-bounds`.
26. r[std-collections.deque.resize.clone-elements] For `T < Clone`, `resize(len, value)` truncates to a shorter `len` or appends until `len`, cloning `value` except when moving it into the final slot.
27. r[std-collections.deque.retain] `retain(keep)` keeps, in their order, the elements for which `keep` returns true, and removes the rest. `keep` runs once per element, from the front.
28. r[std-collections.deque.swap] `swap(a, b)` exchanges the deque elements at `a` and `b`. If either index reaches or exceeds the deque length, the call panics with `index-out-of-bounds`.
29. r[std-collections.deque.drain] `drain(range)` removes the indexed elements immediately and closes the gap, even if the cursor never runs. It returns a `DequeDrain[T]` cursor declared by `std.collections` with private fields. This double-ended cursor knows its length and yields elements front first. A start past the end or an end past `len` panics with `index-out-of-bounds`.
30. r[std-collections.deque.contains] `contains(value)` is true exactly when an element equals `value` by `Eq`.
31. r[std-collections.deque.literal] A deque implements [`FromListLiteral[T]`](iter.md#r-std-iter.literal.traits): a list literal where a deque is expected holds the written items, front to back.

```text mixed std/collections/deque/a-deque-or-set-loop-owns-or-clones-its-collection.hd|std/collections/deque/a-push-to-a-deque-while-its-borrowing-cursor-lives-conflicts.hd
use std.collections.Deque

fn grow(queue: &mut Deque[i32]) -> void:
    for item in queue.clone():  # a copy the loop owns
        queue.push_back(item)   # doubles the deque
    for item in queue.iter():
        queue.push_back(*item)  # error: conflicting-access
```

> **Note.** `lib/std` builds a deque as a ring buffer over a `List[T?]`.
> A push into a full buffer first copies the elements into a buffer
> twice its size. So each push and pop takes amortized constant time,
> and `get` takes constant time.
> Like Rust's `VecDeque`, `insert`, `remove` and `drain` move the shorter side of the change.
> Changes near either end are therefore cheap.

> **Why.** `get` returns an optional, as Rust's `VecDeque::get` does: a
> queue's length changes often, so a missing element is an expected
> case. A deque is a unique value, so a loop consumes it or borrows it,
> as a loop over a list does.


## Heap

A `Heap[T]` is a binary max-heap, as Rust's `BinaryHeap` is: `pop`
removes its largest element.

```text complete std/collections/heap/heap-order.hd|std/collections/heap/heap-reverse.hd
use std.cmp.Reverse
use std.collections.Heap

fn largest(items: List[i32]) -> i32?:
    let mut heap: Heap[i32] = Heap::new()
    for item in items:
        heap.push(item)
    heap.pop()  # .Some(9) for [5, 9, 2]

fn smallest(items: List[i32]) -> i32?:
    let mut heap: Heap[Reverse[i32]] = Heap::new()
    for item in items:
        heap.push(Reverse { value: item })
    heap.pop().map(fn(top: Reverse[i32]) -> i32: top.value)  # .Some(2) for [5, 9, 2]
```

`Heap[T < Ord]` has this surface:

| Item | Signature |
| --- | --- |
| `new` | `Heap::new() -> Heap[T]` |
| capacity | `with_capacity(capacity: usize) -> Heap[T]`; `reserve(&mut self, additional: usize) -> void`; `capacity(&self) -> usize` |
| `len`, `is_empty` | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| `push` | `push(&mut self, value: T) -> void` |
| `pop` | `pop(&mut self) -> T?` |
| `peek` | `peek(&self) -> (&T)?` |
| `iter` | `iter['a](&'a self) -> SpanIter[T, 'a]` |
| `to_sorted_list` | `to_sorted_list(&self) -> List[T]` when `T < Clone` |
| `clear`, `retain` | `clear(&mut self) -> void`; `retain[F < FnMut(&T) -> bool](&mut self, keep: F) -> void` |
| `extend`, `append` | `extend[I < Iterable[T]](&mut self, other: I) -> void`; `append(&mut self, other: &mut Heap[T]) -> void` |
| `drain`, `into_list` | `drain(&mut self) -> HeapDrain[T]`; `into_list(self) -> List[T]` |
| `Debug` | when `T < Debug` |
| `Clone` | when `T < Clone` |
| `collect` | `FromIterator[T]` |
| literal | `FromListLiteral[T]` when `T < Ord` |

1. r[std-collections.heap.surface-borrowed] `std.collections` declares `Heap[T < Ord]` with private fields, the surface in the table above, and no other method or trait implementation. Code imports it, as in `use std.collections.Heap`.
2. r[std-collections.heap.len] `new` creates an empty heap. The heap's `len` counts its elements and `is_empty` tests whether this count is zero.
3. r[std-collections.heap.push] `push(value)` adds `value` to the heap.
4. r[std-collections.heap.pop] `pop` removes a largest element by `Ord` and returns it in `.Some`. On an empty heap, it returns `.None`.
5. r[std-collections.heap.peek-ref] `peek` returns a local reference to a largest element without removing it, or `.None` when the heap is empty.
6. r[std-collections.heap.ties] When several elements are equal by `cmp`, which of them `pop` and `peek` return is not specified.
7. r[std-collections.heap.sorted-clone] For `T < Clone`, `to_sorted_list` returns a new list of every element in ascending order by `Ord`, and leaves the heap unchanged.
8. r[std-collections.heap.min] `std` has no separate min-heap: a `Heap[Reverse[T]]` pops the smallest `T` first, by [`std-cmp.reverse.order`](cmp.md#r-std-cmp.reverse.order).
9. r[std-collections.heap.collect] A heap implements `FromIterator[T]`, collecting every element into a max-heap.
10. r[std-collections.heap.collect.linear] Heapification of `n` collected elements performs O(n) comparisons, by sifting non-leaves from the bottom up.
11. r[std-collections.heap.pop.cost] `pop` performs at most 2 ⌊log2 n⌋ comparisons on a heap of `n` elements. It follows the larger child to a leaf, one comparison per level. It then raises the former last element from that leaf, as Floyd's method does. A typical `pop` performs about ⌊log2 n⌋ + 2 comparisons.
12. r[std-collections.heap.with-capacity] `with_capacity(capacity)` returns an empty `Heap` whose first `capacity` pushes need no growth.
13. r[std-collections.heap.reserve] `reserve(additional)` makes room for at least `additional` more heap pushes without disturbing the elements or their order.
14. r[std-collections.heap.capacity] The heap's `capacity()` gives the maximum element count its current storage supports without growth.
15. r[std-collections.heap.clear] `clear()` empties the heap while preserving its capacity. Its resulting `len()` is zero.
16. r[std-collections.heap.extend] `extend(other)` adds each element of `other` to the heap, as `push` does.
17. r[std-collections.heap.extend.cost] `extend` and `append` restore heap order using the strategy with fewer comparisons. Adding `k` elements to `n` by sifting each up costs O(k log n). Rebuilding the heap costs O(n + k).
18. r[std-collections.heap.append] `append(other)` adds every element of `other` to the heap and leaves `other` empty.
19. r[std-collections.heap.retain] `retain(keep)` keeps the elements for which `keep` returns true and removes the rest. `keep` runs once per element, in an unspecified order.
20. r[std-collections.heap.drain] `drain()` empties the heap immediately, even if nobody advances the returned cursor. Capacity stays unchanged. The `HeapDrain[T]` cursor has private fields declared by `std.collections`. It is double-ended, knows its length and yields the elements in unspecified order.
21. r[std-collections.heap.into-list] `into_list()` returns a list of every element, in an unspecified order, as Rust's `into_vec` does.

22. r[std-collections.heap.iter.borrowed] `iter` yields read-only references; the cursor and each yielded reference keep the heap read-borrowed for their lifetimes.
23. r[std-collections.heap.iter.order] `iter` yields each element once in storage order and leaves the heap unchanged.
24. r[std-collections.heap.iter.deterministic] For the same sequence of heap operations, iteration order is identical on every host, engine, and build mode.
25. r[std-collections.heap.iter.cursor] The returned `SpanIter[T, 'a]` implements `Iterator[&'a T]`, `DoubleEndedIterator[&'a T]`, and `ExactSizeIterator[&'a T]`.
26. r[std-collections.heap.literal] A heap implements [`FromListLiteral[T]`](iter.md#r-std-iter.literal.traits): a list literal where a heap is expected holds the written items, as after one `push` each.

> **Note.** `lib/std` keeps the elements in a `List[T]` in heap order,
> so `push` and `pop` take logarithmic time and `peek` constant time.
> `iter` borrows that list through a [span cursor](#r-std-collections.span.cursor);
> construction and advancing take constant time, with no sorting or element copies.

> **Why.** `to_sorted_list` copies like `sorted_by` and uses the ascending order of Rust's `into_sorted_vec`.
> Like Rust's `into_vec`, `into_list` consumes the heap without copying.
> Heaps lack `Eq` because equal elements can occupy different storage orders.
> Iteration exposes storage order, so replaying the same operations reproduces the order without sorting.

See also: [Reverse](cmp.md#reverse), [Debug For Standard Types](format.md#debug-for-standard-types).


## List Access And Building

`std` gives `List[T]` methods that read one element safely, copy part of
a list, and grow one list by another:

```text complete std/collections/list-access-and-building/list-access-building.hd
fn second(items: List[string]) -> string?:
    items.get(1)

fn preview(lines: List[string]) -> List[string]:
    if lines.is_empty():
        return ["(empty)"]
    lines.take(3)

fn merged(head: List[i32], tail: List[i32]) -> List[i32]:
    let mut all: List[i32] = []
    all.extend(head.filter(fn(n: &i32) -> bool: n > 0))
    all.extend(tail)
    all.sorted_by(fn(a: &i32, b: &i32) -> Ordering: b.cmp(a))
```

| Receiver | Methods |
| --- | --- |
| `List[T]` | `get(&self, index: usize) -> T?`; `is_empty(&self) -> bool`; `first(&self) -> T?`; `last(&self) -> T?`; `take(&self, count: usize) -> List[T]`; `filter[F < FnMut(&T) -> bool](&self, keep: F) -> List[T]`; `reversed(&self) -> List[T]`; `sorted_by[F < FnMut(&T, &T) -> Ordering](&self, compare: F) -> List[T]`; `zip[U < Clone](&self, other: &List[U]) -> List[(T, U)]` |
| `List[T]`, changing | `extend(&mut self, other: List[T]) -> void`; `retain[F < FnMut(&T) -> bool](&mut self, keep: F) -> void`; `sort_by[F < FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void`; `sort_by_key[K < Ord, F < FnMut(&T) -> K](&mut self, key: F) -> void`; `swap(&mut self, a: usize, b: usize) -> void` |

1. r[std-collections.access.get-copy.clone-elements] For `T < Clone`, `get(index)` returns `.Some` of a clone of the element at `index`, or `.None` when `index` is not less than `len()`. It never panics.
2. r[std-collections.access.is-empty] A list's `is_empty` returns true exactly when its `len()` is zero.
3. r[std-collections.access.first-last-copy.clone-elements] For `T < Clone`, `first` returns a clone of the element at index 0 and `last` one of the element at index `len() - 1`, each in `.Some`. An empty list gives `.None`.
4. r[std-collections.access.take.clone-elements] For `T < Clone`, `take(count)` returns a new list of the first `count` elements, or of every element when `count` is at least `len()`.
5. r[std-collections.access.filter.clone-elements] For `T < Clone`, `filter(keep)` returns a new list of the elements for which `keep` is true, in list order.
6. r[std-collections.access.reversed.clone-elements] For `T < Clone`, `reversed` returns a new list of the elements in reverse order.
7. r[std-collections.access.sorted-by.clone-elements] For `T < Clone`, `sorted_by(compare)` returns a new list in ascending order by `compare`. The sort is stable.
8. r[std-collections.access.zip] `zip(other)` returns a new list of pairs `(self[i], other[i])` for each index `i` of both lists, so it stops at the shorter one.
9. r[std-collections.access.extend] `extend(other)` appends each element of `other` to the receiver, in order, as `push` does.
10. r[std-collections.access.helper-rules] The callbacks of `filter` and `sorted_by` follow [`std-collections.helper.callback-row`](#r-std-collections.helper.callback-row): each has the empty row.

```text complete std/collections/map-methods/collection-in-place-element-accessors.hd
fn adjust(items: &mut List[i32], stock: &mut Map[string, i32]) -> void:
    items[1] += 10
    *stock.get_or_insert("tea", 0) += 1
```

| Call | Result |
| --- | --- |
| `[4, 5].get(1)` | `.Some(5)` |
| `[4, 5].get(2)` | `.None` |
| `[1, 2, 3].take(2)` | `[1, 2]` |
| `[1, 2].take(5)` | `[1, 2]` |
| `[1, 2, 3].zip(["a", "b"])` | `[(1, "a"), (2, "b")]` |

> **Why.** `get` is the checked, copying read beside `items[i]`.
> `take` is Kotlin's `List.take`: like `List.map`, the list
> method is eager and returns a list, while `Iterator.take` stays lazy.
> `extend` is Rust's `Vec::extend`, and replaces `items = items + more`.

See also: [Core List And Map Methods](#core-list-and-map-methods),
[Iterator Adapters](iter.md#iterator-adapters).

## Map Insertion And Clearing

`Map.insert` returns a replaced value, and `clear` empties the map.

```text complete std/collections/map-insertion-and-clearing/map-insert-clear.hd
fn visits() -> Map[string, usize]:
    let mut found: Map[string, usize] = {}
    _ := found.insert("tea", 1)
    _ := found.insert("tea", 2)
    found
```

1. r[std-collections.map.insert.value] The inherent `fn insert(&mut self, key: K, value: V) -> V?` stores `value` for `key`.
2. r[std-collections.map.insert.result] It returns `.Some` of the previous value when an equal key existed, and `.None` otherwise.
3. r[std-collections.map.insert.order] Replacing a value keeps the stored key and its position in iteration order; a new key is appended.
4. r[std-collections.map.insert.probe] Each insertion invokes the key's `Hash` implementation once and reuses one search for either result.
5. r[std-collections.map.clear.value] The inherent `fn clear(&mut self) -> void` removes every entry and leaves the map empty.

> **Why.** The insertion result and retained stored key follow Rust's `HashMap::insert`.

## Set Operations

Both methods return lazy cursors that borrow both sets, rather than building a result set.

```text complete std/collections/set-operations/set-operations.hd
use std.collections.Set

fn combined(left: &Set[i32], right: &Set[i32]) -> Set[i32]:
    left.union(right).map(fn(value): *value).collect()
```

1. r[std-collections.set.union.value] `Set[T].union['a](&'a self, other: &'a Set[T]) -> Union[T, 'a]` yields each element present in either input, without duplicates.
2. r[std-collections.set.intersection.value] `Set[T].intersection['a](&'a self, other: &'a Set[T]) -> Intersection[T, 'a]` yields each element common to both inputs.
3. r[std-collections.set.union.ref-type] `std.collections` declares `Union[T < Eq & Hash, 'a]`, with private fields, implementing `Iterator[&'a T]`.
4. r[std-collections.set.intersection.ref-type] `std.collections` declares `Intersection[T < Eq & Hash, 'a]`, with private fields, implementing `Iterator[&'a T]`.
5. r[std-collections.set.operations.borrow] Both cursors borrow both inputs shared throughout their lifetimes. Changing either input while either cursor lives violates [`ref.excl.shared`](../lang/13-values-and-references.md#r-ref.excl.shared). Error: `conflicting-access`.
6. r[std-collections.set.operations.lazy] Construction advances no cursor and performs no membership lookup.
7. r[std-collections.set.union.order] Union visits the larger set first, left on ties, then the smaller's unseen elements, preserving each set's iteration order.
8. r[std-collections.set.intersection.order] Intersection visits the smaller set, left on ties, and yields that set's representative of each common element, in its iteration order.
9. r[std-collections.set.operations.cost] Construction stores constant cursor state; traversal reuses map iteration costs and performs at most `min(n, m)` membership lookups for input sizes `n`, `m`.

> **Why.** Names, lazy cursors, and size-biased membership probing follow Rust's `HashSet` operations.
> The cursors yield copies of elements rather than references, as `Set.iter` does.
> The chosen source retains its deterministic order; neither method materializes a collection before the caller consumes it.
