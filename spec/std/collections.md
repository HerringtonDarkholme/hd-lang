# Collections

Status: standard library specification draft.

This chapter defines the part of `std.collections` that `lib/std` writes
in ordinary hd over the language tier:

- the core `List` and `Map` methods, such as `len`, `push`, `pop`, and
  a map's `get` and `remove`;
- the `List` methods `span` and `chunks`, and the access and building
  methods such as `get`, `take`, and `extend`;
- the borrowed `Span[T, 'a]` type returned by `span`, `chunks`, and `windows`;
- the uniquely owned `UniqList[T]`, which may hold non-copyable elements;
- the uniquely owned `UniqMap[K, V]`, which may hold non-copyable values;
- the `List` helpers, such as `sorted_by_key`, `group_by`, and `windows`,
  and the function `counts`;
- the `Map` methods `get_or_insert`, `contains_key`, `keys`,
  and `values`;
- the set `Set[T]`, the double-ended queue `Deque[T]`, and the max-heap
  `Heap[T]`, which are values as a list is.

The language tier keeps what the compiler knows about a list
([List Indexing](../lang/05-expressions.md#list-indexing),
[Built-In Methods](../lang/10-modules.md#built-in-methods),
[Consuming And Borrowing Loops](../lang/06-control-flow.md#consuming-and-borrowing-loops)):

| Item | Why it stays in the language tier |
| --- | --- |
| `items[i]` and `into_iter` | built-in indexing, and the cursor a `for` loop takes |

## UniqList

`UniqList[T]` is the uniquely owned counterpart of `List[T]`. It accepts
any element type and moves its elements when it grows or shifts them:

```text
use std.collections.UniqList

struct Socket:
    id: usize

impl !Copy for Socket

fn pool() -> UniqList[Socket]:
    let mut sockets = UniqList::[Socket].new()
    sockets.push(Socket { id: 1 })
    sockets
```

Its surface is:

| Item | Signature |
| --- | --- |
| construction | `new() -> UniqList[T]`; `with_capacity(capacity: usize) -> UniqList[T]` |
| size | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| append/remove | `push(&mut self, value: T) -> void`; `pop(&mut self) -> T?` |
| indexed change | `insert(&mut self, index: usize, value: T) -> void`; `remove(&mut self, index: usize) -> T`; `swap(&mut self, left: usize, right: usize) -> void` |
| shortening | `truncate(&mut self, len: usize) -> void`; `clear(&mut self) -> void` |
| copyable access, `T < Copy` | `get(&self, index: usize) -> T?`; `first(&self) -> T?`; `last(&self) -> T?` |
| element places | `Index[usize]` with `Out = T`; `IndexMut[usize]`; `IndexSet[usize, T]` |
| shared access | `get_ref['a](&'a self, index: usize) -> (&'a T)?`; `first_ref['a](&'a self) -> (&'a T)?`; `last_ref['a](&'a self) -> (&'a T)?` |
| mutable access | `get_mut['a](&'a mut self, index: usize) -> (&'a mut T)?`; `first_mut['a](&'a mut self) -> (&'a mut T)?`; `last_mut['a](&'a mut self) -> (&'a mut T)?` |
| borrowing cursor | `iter['a](&'a self) -> UniqListIter[T, 'a]`, whose item is `&'a T` |
| consuming cursor | `Iterable[T]` with `UniqListIntoIter[T]`, whose item is `T`; `FromIterator[T]` |
| copyable conversion, `T < Copy` | `from_list(items: List[T]) -> UniqList[T]`; `to_list(&self) -> List[T]` |
| looking | `find_ref[F < ?Copy & FnMut(&T) -> bool, 'a](&'a self, test: F) -> (&'a T)?`; `any[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> bool`; `all[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> bool` |
| changing | `retain[F < ?Copy & FnMut(&T) -> bool](&mut self, keep: F) -> void`; `sort_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void`; `sort_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&mut self, key: F) -> void` |
| capacity | `capacity(&self) -> usize`; `reserve(&mut self, additional: usize) -> void` |
| bulk changes | `extend[I < ?Copy & Iterable[T]](&mut self, other: I) -> void`; `append(&mut self, other: &mut UniqList[T]) -> void`; `split_off(&mut self, at: usize) -> UniqList[T]`; `reverse(&mut self) -> void`; `drain(&mut self, range: Range[usize]) -> UniqListDrain[T, '_]` |
| equality, `T < ?Copy & Eq` | `contains(&self, value: &T) -> bool`; `index_of(&self, value: &T) -> usize?`; `dedup(&mut self) -> void` |
| ordered, `T < Ord` | `sort(&mut self) -> void`; `binary_search(&self, value: &T) -> Result[usize, usize]` |
| value-looking traits | `Eq` for `T < ?Copy & Eq`; `Debug` for `T < ?Copy & Debug`; `Hash` for `T < ?Copy & Hash` |

1. r[std-collections.uniq-list.type] `std.collections` declares `UniqList[T < ?Copy]` with two private fields, a `Buffer[T]` and its length, and `impl[T < ?Copy] !Copy for UniqList[T]`. It is not a prelude name, so code that names it imports it. No count is kept of a list or of its buffer.
2. r[std-collections.uniq-list.new] `new()` returns an empty list. `with_capacity(capacity)` returns an empty list whose first `capacity` pushes need no growth.
3. r[std-collections.uniq-list.len] `len()` returns the number of elements, and `is_empty()` is true exactly when that number is zero.
4. r[std-collections.uniq-list.push] `push(value)` moves `value` after the former last element. `pop()` moves the last element out and returns it in `.Some`, or returns `.None` when the list is empty.
5. r[std-collections.uniq-list.insert] `insert(index, value)` moves `value` to `index` and moves each element formerly at or after `index` one place toward the end. `index` may equal `len()`; a greater index panics. Panic: `index-out-of-bounds`.
6. r[std-collections.uniq-list.remove-indexed] `remove(index)` moves the indexed element out, moves each later element one place toward the start, and returns the removed element. An index outside the list panics. Panic: `index-out-of-bounds`.
7. r[std-collections.uniq-list.swap] `swap(left, right)` exchanges the two elements without copying either one. An index outside the list panics. Panic: `index-out-of-bounds`.
8. r[std-collections.uniq-list.truncate] `truncate(len)` drops every element at `len` and after. A `len` at least the current length has no effect. `clear()` is `truncate(0)`.
9. r[std-collections.uniq-list.get] For `T < Copy`, `get(index)` returns `.Some` of a copy of the indexed element, or `.None` outside the list.
10. r[std-collections.uniq-list.first-last] For `T < Copy`, `first()` and `last()` return `.Some` of a copy of the first or last element, or `.None` when the list is empty.
11. r[std-collections.uniq-list.bulk-moves] Growth moves the buffer's room into a larger one with `Buffer.grow`, one `memory.copy`. `insert` and `remove` shift a contiguous byte range with one overlapping `memory.copy`. Each source range then counts as empty. No operation tests uniqueness or makes a copy-on-write clone.
12. r[std-collections.uniq-list.get-ref] `get_ref(index)` returns a shared reference to the indexed element in `.Some`, or `.None` outside the list. `first_ref()` and `last_ref()` return the first or last element by shared reference, or `.None` when the list is empty. Each reference lives for the receiver borrow and is the element's place in the buffer's room ([`module.rt.ptr.as-ref`](../lang/10-modules.md#r-module.rt.ptr.as-ref)).
13. r[std-collections.uniq-list.get-mut] `get_mut(index)` returns a mutable reference to the indexed element in `.Some`, or `.None` outside the list. `first_mut()` and `last_mut()` return the first or last element by mutable reference, or `.None` when the list is empty. Each reference lives for the mutable receiver borrow.
14. r[std-collections.uniq-list.index-places] `UniqList[T]` implements `Index[usize]`, `IndexMut[usize]`, and `IndexSet[usize, T]` for every `T`, with `Out = T`; an index outside the list panics. Panic: `index-out-of-bounds`.
15. r[std-collections.uniq-list.iter] `iter()` borrows the list and yields shared references to its elements in order. Its cursor is `UniqListIter[T, 'a]`, with private fields. The cursor and each yielded reference live for the list borrow.
16. r[std-collections.uniq-list.iter-mut] `iter_mut()` borrows the list mutably and yields a `&mut T` to each element in order. Its cursor is `UniqListIterMut[T, 'a]`, with private fields. No two yielded references overlap.
17. r[std-collections.uniq-list.iterable-ref] `&UniqList[T]` implements `Iterable[&T]` through `iter()`, and `&mut UniqList[T]` implements `Iterable[&mut T]` through `iter_mut()`. So `for x in &list` and `for x in &mut list` borrow the list for the loop and do not move it.
18. r[std-collections.uniq-list.find-ref] `find_ref(test)` returns a shared reference to the first element for which `test` is true in `.Some`, or `.None` when there is none.
19. r[std-collections.uniq-list.any-all.fn-mut] `any(test)` and `all(test)` have the behavior of [`std-collections.helper.any-all`](#r-std-collections.helper.any-all) and [`std-collections.helper.short-circuit`](#r-std-collections.helper.short-circuit), with generic `FnMut(&T) -> bool` callbacks.
20. r[std-collections.uniq-list.retain] `retain(keep)` drops each rejected element in place and preserves the order of those accepted.
21. r[std-collections.uniq-list.sort] `sort`, `sort_by`, and `sort_by_key` sort in place and are stable. They order as [`std-collections.helper.sort`](#r-std-collections.helper.sort), [`std-collections.helper.sort-by`](#r-std-collections.helper.sort-by), and [`std-collections.helper.sort-by-key`](#r-std-collections.helper.sort-by-key) do.
22. r[std-collections.uniq-list.sort-complexity] Each `UniqList` sort uses at most O(n log n) comparisons in the worst case.
23. r[std-collections.uniq-list.into-iter] `UniqList[T]` implements `Iterable[T]`. Its private `UniqListIntoIter[T]` cursor owns the list and moves its elements out in order. A `for` loop over a `UniqList` therefore consumes the list and each item.
24. r[std-collections.uniq-list.collect] `UniqList[T]` implements `FromIterator[T]` for every `T < ?Copy`, preserving item order. An explicitly targeted `collect`, including `let items: UniqList[_] = cursor.collect()`, may therefore collect non-copyable items.
25. r[std-collections.uniq-list.conversion] For `T < Copy`, `from_list(items)` copies the list's elements in order into a new `UniqList`, and `to_list()` copies a `UniqList`'s elements in order into a new `List`.
26. r[std-collections.uniq-list.eq] For `T < ?Copy & Eq`, two `UniqList[T]` values are equal exactly when they have the same length and equal elements at every position.
27. r[std-collections.uniq-list.debug] For `T < ?Copy & Debug`, `UniqList[T]` implements `Debug` with the same bracketed, comma-separated form as a `List[T]`.
28. r[std-collections.uniq-list.hash] For `T < ?Copy & Hash`, `UniqList[T]` hashes its length as a `u64`, then each element in order, as `List[T]` does.
29. r[std-collections.uniq-list.drop] `UniqList[T]` implements [`std.rt.Drop`](../lang/10-modules.md#r-module.rt.drop.decl): dropping a list drops its elements in order, then its buffer frees the room.


28. r[std-collections.uniq-list.capacity] `capacity()` returns the number of element slots reserved by the list's current buffer, including for zero-sized elements.
29. r[std-collections.uniq-list.reserve] `reserve(additional)` preserves the length and elements and reserves room for at least `len() + additional` elements without further growth.
30. r[std-collections.uniq-list.extend] `extend[I < ?Copy & Iterable[T]](other: I)` consumes `other`, moving its elements onto the list in iteration order.
31. r[std-collections.uniq-list.contains] For `T < ?Copy & Eq`, `contains(value: &T)` is true exactly when an element equals `value`.
32. r[std-collections.uniq-list.index-of] For `T < ?Copy & Eq`, `index_of(value: &T)` returns the first equal element's index in `.Some`, or `.None` when absent.
33. r[std-collections.uniq-list.reverse] `reverse()` reverses the elements in place without copying them or changing the length or capacity.
34. r[std-collections.uniq-list.dedup] For `T < ?Copy & Eq`, `dedup()` drops every element equal to its preceding retained neighbour, keeping each run's first element and the capacity.
35. r[std-collections.uniq-list.split-off] `split_off(at)` moves the suffix starting at `at` into a new list, preserving both parts' order and the original capacity; `at > len()` panics. Panic: `index-out-of-bounds`.
36. r[std-collections.uniq-list.append] `append(other: &mut UniqList[T])` moves every element of `other` after the receiver's elements, leaving `other` empty with its capacity unchanged.
37. r[std-collections.uniq-list.drain] `drain(range: Range[usize])` returns a non-copyable `UniqListDrain[T, 'a]` that holds the mutable receiver borrow and moves selected elements out in order.
38. r[std-collections.uniq-list.drain-bounds] The drain range selects its half-open bounds, or includes its upper bound when `inclusive` is true; reversed or out-of-bounds ranges panic. Panic: `index-out-of-bounds`.
39. r[std-collections.uniq-list.drain-drop] Dropping the drain cursor drops every unvisited selected element and restores the unselected tail after the prefix, preserving order and capacity.
40. r[std-collections.uniq-list.binary-search] For `T < Ord`, `binary_search(value: &T)` searches an ascending list, returning `.Ok(index)` for any equal element or `.Err(index)` for its insertion point.
41. r[std-collections.uniq-list.reserve-overflow] A `reserve` whose length sum exceeds the address space panics in every build profile. Panic: `heap-exhausted`.
42. r[std-collections.uniq-list.into-iter.release-rest] Releasing the consuming cursor drops every element it has not yielded.
43. r[std-collections.uniq-list.into-iter.linear] Consuming a `UniqList` takes O(n) time, excluding element cleanup; each `next()` moves one element without shifting the rest.
44. r[std-collections.uniq-list.pinned-moves] `append`, `drain`, `extend`, `insert`, `reserve`, and `push` can move the list's elements, so each holds the whole list, by [`ref.excl.alias.conflict`](../lang/13-values-and-references.md#r-ref.excl.alias.conflict); `append` also holds `other`. Called through an alias while a reference into an element of a held list is live, each panics. Panic: `borrow-conflict`.
45. r[std-collections.uniq-list.filled] For `T < Copy`, `UniqList::[T]::filled(count, value)` returns a new list of `count` elements, each `value`, in one allocation.
46. r[std-collections.uniq-list.into-list] For `T < Copy`, `into_list(self)` consumes the list and returns a `List` of its elements in order. The elements move: one allocation of the list's buffer and one copy of their `len * size_of(T)` bytes, with no element counted or dropped.
47. r[std-collections.uniq-list.clone] For `T < ?Copy & Clone`, `UniqList[T]` implements [`Clone`](../lang/13-values-and-references.md#clone): `clone` returns a list of the same length with each element cloned, in order, in one allocation.
48. r[std-collections.uniq-list.literal] `UniqList[T]` implements [`FromListLiteral[T]`](iter.md#what-literals-build), so `let list: UniqList[T] = [a, b, xs...]` reserves room for the written elements, then pushes each element and extends with each spread, in order.
49. r[std-collections.uniq-list.as-span] `UniqList[T]` implements [`std.rt.AsSpan[T]`](../lang/10-modules.md#r-module.rt.as-span.decl) for every `T < ?Copy`: `span_base()` is its buffer's first place and `span_len()` is `len()`. Its `literal_extend_run` reserves once and moves the run's values in with one `memory.copy`, so a host boundary decodes a list with no per-element push.

> Note: hd's `Range[usize]` also represents inclusive bounds, as in `drain(1..=3)`.
> As with [`Span.slice`](#r-std-collections.span.slice), open bounds are written explicitly: `drain(0..items.len())` drains the whole list.
> Unlike Rust's zero-sized `Vec` capacity sentinel, capacity reports the existing `Buffer`'s reserved slot count.
> `Ord` does not imply `Copy` ([`ref.copy.trait.explicit`](../lang/13-values-and-references.md#r-ref.copy.trait.explicit)), so sorting, equality queries and deduplication also accept non-copyable elements.

This surface has no literal construction.

> **Why.** Indexed removal uses Rust's `Vec::remove` name and moves the removed element without copying it.

## UniqMap

`UniqMap[K, V]` is the uniquely owned counterpart of `Map[K, V]`. Keys
stay copyable so lookup can take them by value, while values may be
non-copyable and move into and out of the table.

```text
use std.collections.UniqMap

fn positive_stock() -> UniqMap[string, i32]:
    let mut stock = UniqMap::[string, i32].with_capacity(3)
    stock.extend([("apples", +2), ("pears", +0)])
    stock.retain(fn(key: &string, value: &mut i32) -> bool: *value > +0)
    stock
```

| Item | Signature |
| --- | --- |
| construction | `new() -> UniqMap[K, V]`; `with_capacity(capacity: usize) -> UniqMap[K, V]` |
| size | `len(&self) -> usize`; `is_empty(&self) -> bool` |
| lookup | `contains_key(&self, key: K) -> bool` |
| change | `insert(&mut self, key: K, value: V) -> V?`; `remove(&mut self, key: K) -> V?`; `clear(&mut self) -> void` |
| copyable access, `V < Copy` | `get(&self, key: K) -> V?` |
| element places | `Index[K]` with `Out = V`; `IndexMut[K]`; `IndexSet[K, V]` |
| reference access | `get_ref(&self, key: K) -> (&V)?`; `get_mut(&mut self, key: K) -> (&mut V)?`; `get_or_insert(&mut self, key: K, default: V) -> &mut V` |
| borrowed iteration | `iter(&self) -> UniqMapIter[K, V, '_]`; `keys(&self) -> UniqMapKeys[K, V, '_]`; `values(&self) -> UniqMapValues[K, V, '_]` |
| bulk changes | `reserve(&mut self, additional: usize) -> void`; `retain[F < ?Copy & FnMut(&K, &mut V) -> bool](&mut self, keep: F) -> void`; `extend[I < ?Copy & Iterable[(K, V)]](&mut self, other: I) -> void`; `drain(&mut self) -> UniqMapDrain[K, V, '_]` |

1. r[std-collections.uniq-map.type] `std.collections` declares `UniqMap[K < Eq & Hash, V < ?Copy]` with private fields and `impl[K < Eq & Hash, V < ?Copy] !Copy for UniqMap[K, V]`. It is not a prelude name, so code that names it imports it.
2. r[std-collections.uniq-map.new] `new()` returns an empty map.
3. r[std-collections.uniq-map.len] `len()` returns the number of entries, and `is_empty()` is true exactly when that number is zero.
4. r[std-collections.uniq-map.contains-key] `contains_key(key)` is true exactly when the map has an entry whose key is equal to `key`.
5. r[std-collections.uniq-map.insert] `insert(key, value)` moves `value` into the entry for `key`. It returns the former value in `.Some` when an equal key was present, or `.None` when the entry is new. Replacing a value does not change `len()`.
6. r[std-collections.uniq-map.remove] `remove(key)` removes the entry whose key equals `key` and moves its value out in `.Some`, or returns `.None` when there is no such entry.
7. r[std-collections.uniq-map.clear] `clear()` removes every entry and drops every value.
8. r[std-collections.uniq-map.get] For `V < Copy`, `get(key)` returns `.Some` of a copy of the value whose key equals `key`, or `.None` when absent.
9. r[std-collections.uniq-map.storage-seeded-bulk] The hash table stores one `Buffer`, its entry count, and a 64-bit seed. Occupied and removed entries occupy the buffer's start, followed by a compact probe index at twice the entry capacity. Probing borrows entries. Rehashing moves each occupied entry into its new place with one `memory.copy`; the old buffer then holds none. No operation tests uniqueness or makes a copy-on-write clone. Dropping a map drops each entry in use, through `std.rt.Drop`, then its buffer frees the room.
10. r[std-collections.uniq-map.get-ref] `get_ref(key)` returns a shared reference to the value whose key equals `key` in `.Some`, or `.None` when absent. The reference lives for the receiver borrow.
11. r[std-collections.uniq-map.get-mut] `get_mut(key)` returns a mutable reference to the value whose key equals `key` in `.Some`, or `.None` when absent. The reference lives for the mutable receiver borrow.
12. r[std-collections.uniq-map.get-or-insert] `get_or_insert(key, default)` returns a mutable reference to the value whose key equals `key`. When the key is absent, it first inserts `default`; when the key is present, it drops `default` without replacing the value. The reference lives for the mutable receiver borrow.
13. r[std-collections.uniq-map.iter] `iter()` borrows the map and yields `(K, &V)` pairs in table order. Its cursor is `UniqMapIter[K, V, 'a]`, with private fields, and implements `ExactSizeIterator`. The cursor and each yielded value reference live for the map borrow.
14. r[std-collections.uniq-map.iter-mut] `iter_mut()` borrows the map mutably and yields `(K, &mut V)` pairs in table order. Its cursor is `UniqMapIterMut[K, V, 'a]`, with private fields. No two yielded references overlap.
15. r[std-collections.uniq-map.iterable-ref] `&UniqMap[K, V]` implements `Iterable[(K, &V)]` through `iter()`, and `&mut UniqMap[K, V]` implements `Iterable[(K, &mut V)]` through `iter_mut()`. So `for (k, v) in &map` and `for (k, v) in &mut map` borrow the map and do not move it.
16. r[std-collections.uniq-map.keys] `keys()` borrows the map and yields copies of its keys in the same order as `iter()`. Its cursor is `UniqMapKeys[K, V, 'a]`, with private fields, and lives for the map borrow.
17. r[std-collections.uniq-map.into-iter] `UniqMap[K, V]` implements `Iterable[(K, V)]`. Its private `UniqMapIntoIter[K, V]` cursor owns the map and moves each key and value out in table order. A `for` loop over a `UniqMap` therefore consumes the map and each value.
18. r[std-collections.uniq-map.collect] `UniqMap[K, V]` implements `FromIterator[(K, V)]`. When equal keys occur more than once, the last value replaces and drops the former value. An explicitly targeted `collect`, including `let items: UniqMap[_, _] = cursor.collect()`, may therefore collect non-copyable values.


17. r[std-collections.uniq-map.with-capacity] `with_capacity(capacity)` returns an empty map whose first `capacity` new entries need no growth; zero capacity allocates no room.
18. r[std-collections.uniq-map.reserve] `reserve(additional)` preserves every entry and reserves room for at least `additional` new entries without growth, including after removals.
19. r[std-collections.uniq-map.retain.fn-mut] `retain[F < ?Copy & FnMut(&K, &mut V) -> bool](keep: F)` calls `keep` once per entry in table order, permits value changes, and drops rejected entries.
20. r[std-collections.uniq-map.values] `values()` returns `UniqMapValues[K, V, 'a]`, borrowing the map and yielding shared value references in the same order as `iter()`.
21. r[std-collections.uniq-map.extend] `extend[I < ?Copy & Iterable[(K, V)]](other: I)` consumes and inserts each pair in iteration order, replacing and dropping former values for equal keys.
22. r[std-collections.uniq-map.drain] `drain()` returns a non-copyable `UniqMapDrain[K, V, 'a]` that holds the mutable receiver borrow and moves every entry out in table order.
23. r[std-collections.uniq-map.drain-drop] Dropping the drain cursor drops every unvisited entry and leaves the map empty with its allocation available for reuse.
24. r[std-collections.uniq-map.reserve-overflow] A capacity request that exceeds the address space or cannot fit the table in the heap panics in every build profile. Panic: `heap-exhausted`.
25. r[std-collections.uniq-map.into-iter.release-rest] Releasing the consuming cursor drops every key and value it has not yielded.

> Note: like Rust's `HashMap.drain`, map draining takes no positional range; map entries have keys rather than list positions.
> The collection extensions consume `Iterable` sources; [`flow.for.iterator.iterable-not-implied`](../lang/06-control-flow.md#r-flow.for.iterator.iterable-not-implied) keeps cursors distinct from iterables.

This surface has no literal construction.

26. r[std-collections.uniq-map.index-places] `UniqMap[K, V]` implements `Index[K]` and `IndexMut[K]` for every supported `V`, with `Out = V`; a missing key panics. Panic: `index-out-of-bounds`.
27. r[std-collections.uniq-map.index-set] Its `IndexSet[K, V]` implementation inserts or replaces the key's value, moving `V` and dropping any previous value.
28. r[std-collections.uniq-map.pinned-bulk] `drain`, `retain`, and `reserve` hold the whole map, by [`ref.excl.alias.conflict`](../lang/13-values-and-references.md#r-ref.excl.alias.conflict). Called through an alias while a reference into an entry is live, each panics. Panic: `borrow-conflict`.
29. r[std-collections.uniq-map.pinned-insert] `insert`, `get_or_insert`, `extend`, and the `IndexSet` implementation (`map[key] = value`) can rehash the map's buffer, so each holds the whole map, by [`ref.excl.alias.conflict`](../lang/13-values-and-references.md#r-ref.excl.alias.conflict). Called through an alias while a reference into an entry is live, each panics. Panic: `borrow-conflict`.
30. r[std-collections.uniq-map.clone] For `V < ?Copy & Clone`, `UniqMap[K, V]` implements [`Clone`](../lang/13-values-and-references.md#clone): `clone` returns a map with the same entries, iteration order, capacity and seed, each value cloned, without rehashing a key.
31. r[std-collections.uniq-map.literal] `UniqMap[K, V]` implements [`FromMapLiteral[K, V]`](iter.md#what-literals-build), so `let map: UniqMap[K, V] = {k: v, ...}` reserves room for the written entries, then inserts each in order; a later equal key replaces the earlier value.

## List And Map Values

A list or a map is a value ([Collection Values](../lang/04-type-system.md#collection-values)),
and the `std` methods treat it as one.

```text
fn joined(first: List[i32], second: List[i32]) -> List[i32]:
    let mut all = first
    all.extend(second)  # both inputs have moved
    all
```

1. r[std-collections.value.receiver] A `std` method that changes a list or a map, as `extend` does, needs its receiver in a writable place, as `push` does ([`types.coll.writable`](../lang/04-type-system.md#r-types.coll.writable)).
2. r[std-collections.value.own-copy] Binding or passing a list or map by value moves it, and `clone()` explicitly makes an independent copy when supported.
3. r[std-collections.value.results] A method that returns a list or a map, as `keys`, `filter`, and `chunks` do, returns a new value, which the caller may bind with `let mut` and change.
4. r[std-collections.value.ref-receiver] Each changing method takes `&mut self`. On a map value or a list element, as in `groups[key].extend(more)`, it changes the collection where it is stored, as [`types.coll.nested`](../lang/04-type-system.md#r-types.coll.nested) states for every change through a path.
5. r[std-collections.list.literal] A list literal builds one list in source order, consuming each spread in turn, with amortized linear work in the resulting length.
6. r[std-collections.map.literal] A map literal inserts entries in source order, replacing earlier values for equal keys, with expected linear work in the entry count.
7. r[std-collections.value.iter-borrow] A constant-time `iter()` borrows the collection and yields `&T` for lists or `(K, &V)` for maps.
8. r[std-collections.value.iter-consume] A constant-time `into_iter()` on an owned collection moves it into a cursor yielding `T` or `(K, V)` respectively.

## Core List And Map Methods

`std.collections.list` and `std.collections.map` declare the core methods
of `List[T]` and `Map[K, V]`.

| Receiver | Methods |
| --- | --- |
| `List[T]` | `len(&self) -> usize` |
| `List[T]`, changing | `push(&mut self, value: T) -> void`; `pop(&mut self) -> T?`; `insert(&mut self, index: usize, value: T) -> void`; `remove(&mut self, index: usize) -> T`; `clear(&mut self) -> void` |
| `Map[K, V]` | `len(&self) -> usize`; `get(&self, key: K) -> V?` |
| `Map[K, V]`, changing | `remove(&mut self, key: K) -> V?` |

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

> **Note.** `push`, `insert`, `remove`, `pop` and `clear` change the
> list, not an iterator taken from it before the change, which iterates
> the list as `into_iter()` found it
> ([`flow.for.cursor.owns`](../lang/06-control-flow.md#r-flow.for.cursor.owns)).

## List Methods

`std` gives `List[T]` these methods, beside the [core ones](#core-list-and-map-methods):

| Receiver | Methods |
| --- | --- |
| `List[T]` | `chunks['a](&'a self, size: usize) -> List[Span[T, 'a]]` |

1. r[std-collections.list.chunks.views] Only the final span of `chunks(size)` may contain fewer than `size` elements.
2. r[std-collections.list.chunks.size] A `size` below 1 panics. Panic: `explicit-panic`.
3. r[std-collections.list.window-snapshot] The spans returned by `chunks` and `windows` borrow the source list for their lifetimes.
4. r[std-collections.list.window-cost] Both methods create one result list of views and should copy no elements.

```text
use std.collections.Span

fn pairs['a](items: &'a List[i32]) -> List[Span[i32, 'a]]:
    items.chunks(2)  # views of [1, 2] and [3] for [1, 2, 3]
```

> **Note.** `piece.to_list()` copies a returned view into a list.
> A copy of a run of elements is also a slice,
> `items[start..end]`, a new list
> ([Slicing](../lang/05-expressions.md#slicing)).

### List Capacity And Bulk Changes

These methods use the existing list primitives and preserve value copying:

| Item | Signature |
| --- | --- |
| construction | `with_capacity(capacity: usize) -> List[T]` |
| reservation | `reserve(&mut self, additional: usize) -> void`; `capacity(&self) -> usize`; `shrink_to_fit(&mut self) -> void` |
| shortening | `truncate(&mut self, len: usize) -> void`; `split_off(&mut self, at: usize) -> List[T]` |
| bulk change | `append(&mut self, other: &mut List[T]) -> void`; `resize(&mut self, len: usize, value: T) -> void`; `fill(&mut self, value: T) -> void`; `reverse(&mut self) -> void` |
| draining | `drain['a](&'a mut self, range: Range[usize]) -> ListDrain[T, 'a]` |
| ordered, `T < Ord` | `binary_search(&self, value: &T) -> Result[usize, usize]` |

1. r[std-collections.list.with-capacity] `with_capacity(capacity)` returns an empty list whose first `capacity` pushes need no growth.
2. r[std-collections.list.reserve] `reserve(additional)` leaves the elements unchanged and reserves room for at least `additional` more elements without growth.
3. r[std-collections.list.reserve-zero] Reserving zero has no effect.
4. r[std-collections.list.truncate] `truncate(len)` removes every element at an index at least `len`, and has no effect when `len` is at least the current length.
5. r[std-collections.list.split-off] `split_off(at)` removes the suffix beginning at `at` and returns it as a new list in the original order.
6. r[std-collections.list.split-off-bounds] A split index greater than the length panics. Panic: `index-out-of-bounds`.
7. r[std-collections.list.append] `append(other)` appends the elements of `other` in order and empties `other`.
8. r[std-collections.list.resize] `resize(len, value)` shortens the list by truncation or appends copies of `value` until its length is `len`.
9. r[std-collections.list.fill] `fill(value)` replaces each element with a copy of `value`, without changing the length.
10. r[std-collections.list.reverse] `reverse()` reverses the elements in place, without changing the length.
11. r[std-collections.list.binary-search] On an ascending sorted list, `binary_search(value)` returns `.Ok(index)` for an equal element or `.Err(index)` for its sorted insertion position.
12. r[std-collections.list.binary-search-duplicates] When several elements compare equal, any matching index may be returned.
13. r[std-collections.list.drain] `drain(range)` returns a non-copyable `ListDrain[T, 'a]` holding the mutable receiver borrow and yielding the selected elements in order.
14. r[std-collections.list.drain-bounds] The range selects half-open bounds, or includes its upper bound when `inclusive` is true; reversed or out-of-bounds ranges panic. Panic: `index-out-of-bounds`.
15. r[std-collections.list.drain-drop] Dropping the cursor discards unvisited selected elements and restores the unselected tail after the prefix in its original order.
16. r[std-collections.list.bulk-copy] Each bulk change leaves other copies of the list unchanged, including copies shared with `append`'s source.
17. r[std-collections.list.capacity] `capacity()` returns the number of elements the current buffer can hold without growing.
18. r[std-collections.list.shrink-to-fit] `shrink_to_fit()` attempts to reduce capacity to the current length without changing elements; allocator rounding may leave excess capacity.
19. r[std-collections.list.shrink-copy] Shrinking leaves other copies unchanged.
20. r[std-collections.list.shrink-empty] Shrinking an empty list releases its storage and gives capacity zero.

> **Note.** As with `UniqList.drain`, hd takes `Range[usize]`, including
> inclusive bounds; write `0..items.len()` for the whole list.
> The copying list drain retains a snapshot until the cursor is dropped.
> Unlike Rust's exclusive borrow, hd's mutable borrow can have aliases;
> `append` reads its source before clearing it, so two box aliases
> naming the same list leave that list empty.

### List Search And Range Helpers

These methods retain the borrowing callback and snapshot conventions of `List`:

| Item | Signature |
| --- | --- |
| unordered removal | `swap_remove(&mut self, index: usize) -> T` |
| replacement | `splice['a, I < ?Copy & Iterable[T]](&'a mut self, range: Range[usize], items: I) -> ListSplice[T, I, 'a]` |
| generated growth | `resize_with[F < ?Copy & FnMut() -> T](&mut self, len: usize, make: F) -> void` |
| sortedness, `T < PartialOrd` | `is_sorted(&self) -> bool` |
| keyed sortedness | `is_sorted_by_key[K < PartialOrd, F < ?Copy & FnMut(&T) -> K](&self, key: F) -> bool` |
| prefix and suffix, `T < Eq` | `starts_with(&self, prefix: &List[T]) -> bool`; `ends_with(&self, suffix: &List[T]) -> bool` |
| binary search | `binary_search_by[F < ?Copy & FnMut(&T) -> Ordering](&self, compare: F) -> Result[usize, usize]` |
| keyed binary search | `binary_search_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&self, value: &K, key: F) -> Result[usize, usize]` |
| partition boundary | `partition_point[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> usize` |
| first match | `position[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> usize?` |
| comparator extrema | `min_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&self, compare: F) -> T?`; `max_by` with the same signature |
| keyed compaction | `dedup_by_key[K < Eq, F < ?Copy & FnMut(&T) -> K](&mut self, key: F) -> void` |
| exact chunks | `chunks_exact(&self, size: usize) -> ChunksExact[T]` |

1. r[std-collections.list.swap-remove] `swap_remove(index)` returns the indexed element and replaces it with the last element, shortening the list without preserving order.
2. r[std-collections.list.swap-remove-bounds] An index at least the list length panics. Panic: `index-out-of-bounds`.
3. r[std-collections.list.swap-remove-cost] `swap_remove` takes constant time on unique storage; a shared list first copies its elements.
4. r[std-collections.list.splice] `splice(range, items)` returns a non-copyable `ListSplice` yielding the removed elements, with the same range bounds and panic as `drain`.
5. r[std-collections.list.splice-drop] Dropping the splice discards unvisited removed elements, consumes the replacement in order, and restores the original tail after the replacement.
6. r[std-collections.list.splice-borrow] `ListSplice` holds the mutable receiver borrow until dropped, and leaves other copies of the list unchanged.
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
22. r[std-collections.list.min-by] `min_by(compare)` returns the first minimum, or `.None` for an empty list, comparing the current best with each subsequent element.
23. r[std-collections.list.max-by] `max_by(compare)` returns the last maximum, or `.None` for an empty list, comparing the current best with each subsequent element.
24. r[std-collections.list.dedup-by-key] `dedup_by_key(key)` keeps each consecutive equal-key run's first element, comparing each key with the last kept key.
25. r[std-collections.list.dedup-key-once] Keyed compaction calls `key` exactly once per original element in list order and leaves other list copies unchanged.
26. r[std-collections.list.chunks-exact] `chunks_exact(size)` returns a lazy, copyable snapshot cursor yielding consecutive read-only `ListView[T]` values of exactly `size` elements.
27. r[std-collections.list.chunks-exact-size] A zero exact-chunk size panics. Panic: `explicit-panic`.
28. r[std-collections.list.chunks-exact-remainder] `ChunksExact.remainder()` returns the original incomplete tail as a snapshot view, independently of cursor progress; an exact division gives an empty view.
29. r[std-collections.list.chunks-exact-cursor] `ChunksExact` implements `Iterator[ListView[T]]`, `DoubleEndedIterator[ListView[T]]` and `ExactSizeIterator[ListView[T]]` over the remaining full chunks.
30. r[std-collections.list.as-span] `List[T]` implements [`std.rt.AsSpan[T]`](../lang/10-modules.md#r-module.rt.as-span.decl): `span_base()` is the place of its first element and `span_len()` is `len()`. It also overrides [`literal_extend_run`](iter.md#r-std-iter.literal.extend-run) with one `reserve` and one copy of the run's bytes.

> **Why.** Splicing reuses the existing borrowing drain and its tail restoration.
> Exact chunks reuse `ListView` snapshots, so later writes cannot change retained pieces.
> Keyed compaction keeps hd's read-only, once-per-element callback contract.
> Rust's mutable, repeated key calls are unnecessary for the same stateless result.

### List Slices

`List.slice` builds a new value from explicit element offsets:

| Rule | Signature |
| --- | --- |
| r[std-collections.list.slice] | `slice(&self, start: usize, end: usize) -> List[T]` |

1. r[std-collections.list.slice.elements] The result contains the elements from `start` up to, but not including, `end`, in order.
2. r[std-collections.list.slice.value] It is a new list value; changing either list leaves the other unchanged.
3. r[std-collections.list.slice.bounds] An offset greater than the list length, or `start > end`, panics. Panic: `index-out-of-bounds`.
4. r[std-collections.list.slice.empty] Equal start and end offsets return an empty list, including at the list's length.
5. r[std-collections.list.slice.hd] The method is ordinary hd and copies the selected elements.

> **Note.** A whole-list selection is `items.slice(0, items.len())`.
> A read-only window without an element copy is `view`.

### Views

`view` gives a read-only window on a run of a list's elements. It takes
`&self` and stores a copy of that list value, as Swift's `ArraySlice` does.
The view shares its storage, so taking it copies no element:

```text
use std.collections.ListView

fn window(items: List[i32]) -> ListView[i32]:
    items.view(1, 3)

fn total(view: ListView[i32]) -> i32:
    let sum: i32 = 0
    for item in view:
        sum = sum + item
    sum + view[view.len() - 1]
```

`ListView[T]` has this surface:

| Item | Signature |
| --- | --- |
| `len` | `len(&self) -> usize` |
| `to_list` | `to_list(&self) -> List[T]` |
| index read | `Index[usize]` with `Out = T` |
| iteration | `Iterable[T]` |

1. r[std-collections.view] `view(start, end)` returns a `ListView[T]` of the list's elements at indices `start` up to, not including, `end`.
2. r[std-collections.view.type] `std.collections` declares `ListView[T]` with private fields and the surface in the table above, and no other method or trait implementation.
3. r[std-collections.view.snapshot] `view` takes `&self` and stores a copy of that list value in the returned view.
4. r[std-collections.view.value-copy] A `ListView[T]` is a struct value. A copy of a view is an equal view.
5. r[std-collections.view.import] `ListView` is not a prelude name, so code that names it imports it, as in `use std.collections.ListView`.
6. r[std-collections.view.no-copy] Creating a view copies no element.
7. r[std-collections.view.range] A `start` or `end` that is greater than the list's length is a checked runtime panic. Panic: `index-out-of-bounds`.
8. r[std-collections.view.reversed] A `start` greater than `end` is a checked runtime panic. Panic: `index-out-of-bounds`.
9. r[std-collections.view.len] `len` returns the number of elements in the view, `end - start`.
10. r[std-collections.view.index] `view[i]` reads the list's element at index `start + i`.
11. r[std-collections.view.index.range] A view index that is not less than the view's `len` is a checked runtime panic, even when the list has an element there. Panic: `index-out-of-bounds`.
12. r[std-collections.view.iter] Iterating a view yields its elements in order, each as `T`.
13. r[std-collections.view.cursor] A view's cursor type is `ListViewIter[T]`, which `std.collections` declares with private fields.
14. r[std-collections.view.to-list-value] `to_list` returns a new list value that holds the view's elements in order, as the slice `items[start..end]` does, so `let mut copy = view.to_list()` may grow the copy.
15. r[std-collections.view.read-only] A view has no `IndexSet` implementation, so assigning to `view[i]` is an error. Error: `invalid-assignment-target`.
16. r[std-collections.view.snapshot-writes] An element write or a length change to the list after the view was taken, as `items[i] = v` or `items.push(v)`, does not show through the view.

```text
use std.collections.ListView

fn invalid(mut view: ListView[i32]) -> void:
    view[0] = 7  # error: invalid-assignment-target
```

```text
fn snapshot() -> i32:
    let mut items = [+1, +2, +3]
    window := items.view(0, 2)
    items[0] = +9
    items.push(+4)
    window[0]  # 1: the view kept the list it was taken from
```

> **Note.** A view keeps the whole list's storage, not only its run.
> Copy a run you keep for long with `to_list()`.

> **Why.** A view is a value, as Swift's `ArraySlice` is, so it can never
> go stale and no use of it needs a runtime check. A view that referred to
> the list's place would need a reference that outlives the call.

See also: [List Indexing](../lang/05-expressions.md#list-indexing),
[List And Optional Map](iter.md#list-and-optional-map).

### Spans

`span` gives a read-only live view of a list by borrowing it.


```text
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
18. r[std-collections.span.index-of-span] `index_of_span(needle)` returns `.Some` of the smallest relative index at which the span's elements equal `needle`'s, element by element with `Eq`, and `.None` when there is none. The span may hold any bytes, valid UTF-8 or not.
19. r[std-collections.span.index-of-span.empty] An empty needle is at `.Some(0)`, as in `string.find`, even in an empty span.
20. r[std-collections.span.index-of-span.longer] A needle longer than the span gives `.None`.
21. r[std-collections.span.index-of-span.cost] The search makes at most a number of comparisons linear in the span's length plus the needle's.

> **Why.** `Span` supports borrowed reads without a snapshot allocation.
> Its explicit lifetime makes retention beyond the source list a compile-time error.

#### Mutable Spans

`span_mut` gives an exclusive mutable view of a list. Its indices remain
relative to the view, and every mutation preserves the list's length.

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
14. r[std-collections.span-mut.slice-borrow] Mutable slicing reborrows the span for `'b` and returns another span over the same list, so the original span is unusable while the slice is live. Error: `conflicting-access`.
15. r[std-collections.span-mut.swap] `swap(left, right)` exchanges two indexed elements without changing the list's length.
16. r[std-collections.span-mut.swap-range] An out-of-range `swap` index is a checked runtime panic. Panic: `index-out-of-bounds`.
17. r[std-collections.span-mut.fill] `fill(value)` replaces every element in the mutable span with `value`.
18. r[std-collections.span-mut.lifetime] A mutable span cannot outlive its list. Error: `local-reference-escapes`.
19. r[std-collections.span-mut.receivers] `len`, `get`, `get_mut`, `slice_mut`, `swap` and `fill` borrow the span, with `&self` or `&mut self` as the table shows, so one span serves any number of calls in a row.
20. r[std-collections.span-mut.exclusive] While a mutable span is live, its source list may be used only through that span. Error: `conflicting-access`.
21. r[std-collections.span-mut.index-mut] `SpanMut` implements `IndexMut[usize]` and lends the indexed element mutably, with the same bounds check.

> **Why.** `SpanMut` exposes in-place element updates while the existing
> exclusive-borrow rules prevent changing the source list behind the view.

### Borrowing List Operations

These methods borrow their receiver, while the free function `counts` consumes its argument.
Costs count each callback, comparison, hash, and element copy as one operation.
Here `n` is the list length.

For example, `[3, 1, 3].unique()` gives `[3, 1]`.

1. r[std-collections.list.map] `map(f)` calls `f` on each borrowed element in order and builds a list of the results in linear time.
2. r[std-collections.list.filter] `filter(keep)` makes one linear pass, copying matching elements in order.
3. r[std-collections.list.flat-map] `flat_map(f)` consumes the iterables returned by `f` in order, taking time linear in input and output lengths together.
4. r[std-collections.list.find] `find(test)` examines elements through the first match, returning its copy in `.Some` or `.None` after an unsuccessful linear scan.
5. r[std-collections.list.enumerate] `enumerate()` creates a borrowing cursor in constant time, yielding each zero-based index paired with its element reference.
6. r[std-collections.list.zip] `zip(&other)` borrows both lists and copies corresponding pairs in time linear in the shorter length.
7. r[std-collections.list.span] `span()` borrows the entire list as a read-only `Span` in constant time.
8. r[std-collections.list.span-mut] `span_mut()` exclusively borrows the entire list as a writable `SpanMut` in constant time.
9. r[std-collections.list.chunks] `chunks(size)` partitions the list into consecutive spans in order, taking constant time per span.
10. r[std-collections.list.windows] `windows(size)` returns a span for each full run of `size` consecutive elements, taking constant time per span.
11. r[std-collections.list.partition] `partition(keep)` stably copies elements into matching and remaining lists in one linear pass.
12. r[std-collections.list.group-by] `group_by(key)` builds ordered lists of copies by key in expected linear time.
13. r[std-collections.list.counts] `counts(items)` consumes the list and tallies each distinct element in expected linear time.
14. r[std-collections.list.unique] `unique()` copies first occurrences in input order in expected linear time.
15. r[std-collections.list.join] `join(separator)` inserts the separator between consecutive strings in time linear in the element count plus output bytes.
16. r[std-collections.list.sum] `sum()` starts at zero and performs one addition per element in order.
17. r[std-collections.list.min] `min()` selects the first minimum in one linear scan.
18. r[std-collections.list.max] `max()` selects the last maximum in one linear scan.
19. r[std-collections.list.min-by-key] `min_by_key(key)` selects the first minimum key's element in one pass, evaluating each key once.
20. r[std-collections.list.max-by-key] `max_by_key(key)` selects the last maximum key's element in one pass, evaluating each key once.
21. r[std-collections.list.sorted] `sorted()` returns a stable ascending copy using O(n log n) comparisons.
22. r[std-collections.list.sorted-by] `sorted_by(compare)` returns a stable copy ordered by O(n log n) calls to `compare`.
23. r[std-collections.list.sorted-by-key] `sorted_by_key(key)` stably sorts a copy using one key evaluation per element and O(n log n) key comparisons.

## List Helpers

`std` also gives `List[T]` helpers that sort, group, split, and search a
list without a hand-written loop:

```text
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
| `List[T]` | `sorted_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&self, key: F) -> List[T]`; `group_by[K < Eq & Hash, F < ?Copy & FnMut(&T) -> K](&self, key: F) -> Map[K, List[T]]`; `partition[F < ?Copy & FnMut(&T) -> bool](&self, keep: F) -> (List[T], List[T])`; `any[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> bool`; `all[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> bool`; `find[F < ?Copy & FnMut(&T) -> bool](&self, test: F) -> T?`; `flat_map[U, I < Iterable[U], F < ?Copy & FnMut(&T) -> I](&self, transform: F) -> List[U]`; `windows['a](&'a self, size: usize) -> List[Span[T, 'a]]` |
| `List[T]` | `min_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&self, key: F) -> T?`; `max_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&self, key: F) -> T?` |
| `List[T]`, when `T < Eq` | `contains(&self, value: &T) -> bool`; `index_of(&self, value: T) -> usize?`; `dedup(&mut self) -> void` |
| `List[T]`, when `T < Eq & Hash` | `unique(&self) -> List[T]` |
| `List[T]`, when `T < Ord` | `sorted(&self) -> List[T]`; `sort(&mut self) -> void`; `min(&self) -> T?`; `max(&self) -> T?` |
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
17. r[std-collections.helper.min-max.copy-ties] `min` returns a copy of the first smallest element and `max` one of the last largest by `Ord`, each in `.Some`, as Rust's `Iterator::min` and `Iterator::max` do. An empty list gives `.None`.
18. r[std-collections.helper.sum] `sum` returns the total of the elements, added with `+` in list order from 0 of type `T`, so an empty list gives 0.
19. r[std-collections.helper.sum.overflow] An integer total that leaves the range of `T` panics, as `+` does. Panic: `integer-overflow`.
20. r[std-collections.helper.sum.iterator] `items.sum()` returns what `items.into_iter().sum()` returns.
21. r[std-collections.helper.by-key.copy-ties] `min_by_key(key)` returns a copy of the first element whose `key` is smallest by `Ord`. `max_by_key(key)` returns a copy of the last whose `key` is largest. Each returns `.Some`, so equal keys give the earlier element for `min_by_key` and the later one for `max_by_key`, as `min` and `max` do and as Rust's `Iterator::min_by_key` and `Iterator::max_by_key` do. An empty list gives `.None`.
22. r[std-collections.helper.dedup-in-place] `dedup(&mut self) -> void` removes consecutive equal elements in place, keeping the first in each run, as Rust's `Vec::dedup` does.
23. r[std-collections.helper.unique] `unique` returns the list without each element that equals an earlier element, so every distinct element stays once, at its first position.
24. r[std-collections.helper.callback-generic-ref] Each List closure parameter is generic over `F < ?Copy & FnMut(...)`, with borrowed `&T` elements and two borrowed elements for comparators. Each receiver is `&self`, or `&mut self` for a method that changes the list.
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

```text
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

```text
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
| `Map[K, V]` | `with_capacity(capacity: usize) -> Map[K, V]`; `capacity(&self) -> usize`; `shrink_to_fit(&mut self) -> void`; `reserve(&mut self, additional: usize) -> void`; `get_or_insert(&mut self, key: K, default: V) -> &mut V`; `get_mut['a](&'a mut self, key: K) -> (&'a mut V)?`; `contains_key(&self, key: K) -> bool`; `keys(&self) -> MapKeys[K, V]`; `values(&self) -> MapValues[K, V]`; `is_empty(&self) -> bool`; `entries(&self) -> List[(K, V)]` |
| `Map[K, usize]` | `most_common(&self, n: usize) -> List[(K, usize)]` |

> **Note.** Built-in map loops borrow entry slots: shared loops bind
> `(&K, &V)`, and mutable loops bind `(&K, &mut V)`
> ([Element Reference Loops](../lang/06-control-flow.md#element-reference-loops)).
> `keys` and `values` return lazy cursors of copied values; `.collect()` materializes a list.
> `entries` returns a list of copied pairs.

```text
use std.collections.counts

fn shelf_count(stock: &Map[string, List[string]], item: string) -> usize:
    match stock.get(item):  # List[string]?: one count of the list buffer
        .Some(shelves) => shelves.len()
        .None => 0

fn summary(stock: Map[string, i32]) -> string:
    if stock.contains_key("tea"):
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

1. r[std-collections.map.get] `get(key)` is the built-in copying lookup ([`expr.index.map.get`](../lang/05-expressions.md#r-expr.index.map.get)): it returns `.Some` of a copy of the stored value, or `.None` when the map has no equal key.
2. r[std-collections.map.get-or-insert] `get_or_insert(key, default)` returns a mutable reference to the stored value when the map has an equal key.
3. r[std-collections.map.get-or-insert.missing] When the map has no equal key, `get_or_insert` inserts `(key, default)` and returns a mutable reference to the inserted value.
4. r[std-collections.map.get-or-insert.reference] The reference that `get_or_insert` returns is dependent on its receiver by [`ref.dep.elide`](../lang/13-values-and-references.md#r-ref.dep.elide).
5. r[std-collections.map.get-or-insert.probe-once] Each `get_or_insert` call invokes the key's `Hash` implementation once and performs one map search, reusing a missing search position for insertion.
6. r[std-collections.map.contains-key] `contains_key(key)` is true exactly when the map has an entry whose key equals `key`.
7. r[std-collections.map.keys.cursor] `keys()` returns a `MapKeys[K, V]` cursor yielding the map's keys in its [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic).
8. r[std-collections.map.values.cursor] `values()` returns a `MapValues[K, V]` cursor yielding the map's values in the same order.
9. r[std-collections.map.cursor.snapshot] Each returned cursor holds a snapshot: a later change to the map does not change its remaining sequence.
10. r[std-collections.map.is-empty] `is_empty` is true exactly when `len()` is 0.
11. r[std-collections.map.entries] `entries` returns the map's `(key, value)` pairs in its [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic), which is the order of `keys` and `values`, as a snapshot like theirs.
12. r[std-collections.map.most-common] `most_common(n)` returns the `n` pairs of the map with the largest values, largest first, or every pair when `n` is at least `len()`. An `n` of 0 gives `[]`.
13. r[std-collections.map.most-common.tie-order] Pairs with equal values keep the map's [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic), which is the same in every run.

14. r[std-collections.map.keys.cursor-type] `std.collections` declares `MapKeys[K < Eq & Hash, V]` with private fields and implementing `Iterator[K]`.
15. r[std-collections.map.values.cursor-type] `std.collections` declares `MapValues[K < Eq & Hash, V]` with private fields and implementing `Iterator[V]`.

16. r[std-collections.map.with-capacity] `with_capacity(capacity)` returns an empty map whose first `capacity` new entries need no growth.
17. r[std-collections.map.reserve] `reserve(additional)` preserves every entry and reserves room for at least `additional` new entries without growth, including after removals.
18. r[std-collections.map.reserve-copy] `reserve` leaves other copies unchanged and makes shared storage unique before rebuilding.
19. r[std-collections.map.reserve-overflow] A capacity request exceeding the address space or heap panics in every build profile. Panic: `heap-exhausted`.
20. r[std-collections.map.capacity] `capacity()` returns the current length plus room for new entries before automatic growth, accounting for slots occupied by removed entries.
21. r[std-collections.map.shrink-to-fit] `shrink_to_fit()` rebuilds the smallest table for the current entries, preserving their order and other copies; an empty map has capacity zero.
22. r[std-collections.map.get-mut.optional] `get_mut(key)` returns a mutable reference to the existing value in `.Some`, or `.None` without inserting when no equal key exists.
23. r[std-collections.map.get-mut.copy] A nonempty shared map becomes unique before lookup, preserving every other copy's entries and order.
24. r[std-collections.map.get-mut.reference] The returned reference lives for the mutable receiver borrow.
25. r[std-collections.map.get-mut.probe-once] A nonempty `get_mut` invokes the key's `Hash` once and performs one search; an empty map returns `.None` without either.


> **Why.** `keys` and `values` follow Rust's lazy cursor shape, preserving hd's copying snapshot iteration.
> `entries` remains a list for sorting or indexing. `most_common` is
> Python's `Counter.most_common`; a stable sort over the map's order gives
> its tie rule with no extra bookkeeping. `get_or_insert` is Rust's
> `HashMap::entry(key).or_insert(default)` operation without exposing an
> entry object that holds a reference.

### Map Bulk Changes

| Item | Signature |
| --- | --- |
| retaining | `retain[F < ?Copy & FnMut(&K, &mut V) -> bool](&mut self, keep: F) -> void` |
| extending | `extend[I < ?Copy & Iterable[(K, V)]](&mut self, other: I) -> void` |
| draining | `drain['a](&'a mut self) -> MapDrain[K, V, 'a]` |

1. r[std-collections.map.retain] `retain(keep)` visits each entry once in iteration order, lets `keep` change its value, and removes entries for which it returns false.
2. r[std-collections.map.extend] `extend(other)` inserts each yielded pair in order, replacing the value of an equal key as indexed assignment does.
3. r[std-collections.map.extend-last-wins] When `other` yields equal keys more than once, the value of the last such pair stays.
4. r[std-collections.map.drain] `drain()` empties the map and returns a non-copyable `MapDrain[K, V, 'a]` that borrows its receiver mutably and yields entries in iteration order.
5. r[std-collections.map.drain-drop] Dropping the drain discards every unvisited entry and leaves the map empty.
6. r[std-collections.map.bulk-copy] These methods leave other copies of the map unchanged.

> **Note.** Map draining takes no positional range, as in Rust.
> The cursor retains an entry snapshot until it is dropped.

See also: [Map Key Types](../lang/04-type-system.md#map-key-types).

## Set, Deque, And Heap Values

`Set[T]`, `Deque[T]`, and `Heap[T]` are structs over a list or a map, so
each one is a value, as a list is:

```text
use std.collections.Deque

fn with_last(queue: Deque[string]) -> Deque[string]:
    let mut own = queue
    own.push_back("last")
    own

fn enqueue(queue: &mut Deque[string], name: string) -> void:
    queue.push_back(name)  # changes the caller's deque
```

1. r[std-collections.struct.value] Binding, assigning, passing, returning, or storing a `Set`, `Deque`, or `Heap` by value moves its backing collection.
2. r[std-collections.struct.cost] Moving one of these collections transfers its storage in constant time.
3. r[std-collections.struct.receiver-mut] Methods that change a collection, such as `push_back`, `insert`, and `pop`, take `&mut self`.
4. r[std-collections.struct.lend-or-box] A function that changes the caller's set, deque, or heap takes `&mut Set[T]`, `&mut Deque[T]`, or `&mut Heap[T]`, and a change through it changes the place it refers to. A collection that two holders keep is boxed, as `box(queue)`, which gives a `*mut Deque[T]`.

> **Why.** These types were shared objects. As values they follow the
> collection they wrap, so a move transfers ownership and a borrow permits temporary access.

See also: [Reference Receivers](../lang/07-functions.md#reference-receivers)
for temporary calls and `not-writable` on read-only places.

## Set

A `Set[T]` holds distinct elements, in a deterministic order:

```text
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
| `insert`, `remove` | `insert(&mut self, value: T) -> bool`, and the same for `remove` |
| `union`, `intersection` | `union['a](&'a self, other: &'a Set[T]) -> Union[T, 'a]`; `intersection['a](&'a self, other: &'a Set[T]) -> Intersection[T, 'a]` |
| changes | `clear(&mut self) -> void`; `retain[F < ?Copy & FnMut(&T) -> bool](&mut self, keep: F) -> void`; `extend[I < ?Copy & Iterable[T]](&mut self, other: I) -> void` |
| draining | `drain['a](&'a mut self) -> SetDrain[T, 'a]` |
| differences | `difference['a](&'a self, other: &'a Set[T]) -> Difference[T, 'a]`; `symmetric_difference['a](&'a self, other: &'a Set[T]) -> SymmetricDifference[T, 'a]` |
| relations | `is_subset(&self, other: &Set[T]) -> bool`; `is_superset(&self, other: &Set[T]) -> bool`; `is_disjoint(&self, other: &Set[T]) -> bool` |
| iteration | `iter['a](&'a self) -> SetIter[T, 'a]` and `Iterable[T]` for both `Set[T]` and `&Set[T]` |
| `collect` | `FromIterator[T]` |
| equality | `Eq` |
| `Debug` | when `T < Debug` |

1. r[std-collections.set.operation-surface.parity] `std.collections` declares `Set[T < Eq & Hash]` with private fields and exactly the listed surface; programs import it with `use std.collections.Set`.
2. r[std-collections.set.distinct] A set holds elements no two of which are equal by `Eq`. `new` returns an empty set.
3. r[std-collections.set.len] `len` returns the number of elements, and `is_empty` is true exactly when that number is 0.
4. r[std-collections.set.contains-borrowed] `contains(value: &T)` is true exactly when the set has an element equal to the borrowed value.
5. r[std-collections.set.insert] `insert(value)` adds `value` and returns `true` when the set has no element equal to it. Otherwise it changes nothing and returns `false`.
6. r[std-collections.set.remove] `remove(value)` removes the element equal to `value` and returns `true`. When there is none, it changes nothing and returns `false`.
7. r[std-collections.set.iter] Iterating a set yields its elements in the order that a map's keys would have after the same inserts and removes, by [`types.map.order.deterministic`](../lang/04-type-system.md#r-types.map.order.deterministic).
8. r[std-collections.set.cursor] `SetIter[T, 'a]` and `SetIntoIter[T]` both implement `Iterator[T]`.
9. r[std-collections.set.snapshot] To change the original set during traversal, iterate an explicit clone.
10. r[std-collections.set.eq] Two sets are equal when each element of one equals an element of the other, in any order.
11. r[std-collections.set.collect-distinct] A set implements `FromIterator[T]`. The collected set holds each distinct item once, and an empty iterator gives an empty set.
12. r[std-collections.set.with-capacity] `with_capacity(capacity)` returns an empty set whose first `capacity` distinct insertions need no growth.
13. r[std-collections.set.reserve] `reserve(additional)` preserves every element and other copies while reserving room for at least `additional` further distinct elements.
14. r[std-collections.set.capacity] `capacity()` returns the current size plus room for distinct insertions before growth, as the backing map does.
15. r[std-collections.set.clear.value] `clear()` removes all elements, leaving every other copy unchanged, as `Map.clear` does.
16. r[std-collections.set.retain.ordered] `retain(keep)` calls `keep` once per element in iteration order and keeps exactly the accepted elements in that order, preserving other copies.
17. r[std-collections.set.extend.iterable] `extend(other)` inserts each element of `other` in iteration order; equal existing elements keep their stored value and position.
18. r[std-collections.set.drain.borrowed] `drain()` empties the set and returns a non-copyable `SetDrain[T, 'a]` holding its mutable borrow and yielding removed elements in their original order.
19. r[std-collections.set.drain.type] `std.collections` declares `SetDrain[T < Eq & Hash, 'a]` with private fields and implementations of `Iterator[T]` and `ExactSizeIterator[T]`.
20. r[std-collections.set.drain.exact-size] A drain's `len()` is the number of unvisited removed elements; dropping it discards those elements and leaves other set copies unchanged.
21. r[std-collections.set.difference.type] `std.collections` declares `Difference[T < Eq & Hash, 'a]` with private fields, implementing `Iterator[T]`.
22. r[std-collections.set.difference.snapshots] `difference(other)` lazily yields elements belonging to this set but not `other`, in this set's order, while borrowing both sets.
23. r[std-collections.set.symmetric-difference.type] `std.collections` declares `SymmetricDifference[T < Eq & Hash, 'a]` with private fields, implementing `Iterator[T]`.
24. r[std-collections.set.symmetric-difference.snapshots] `symmetric_difference(other)` lazily yields this set's difference followed by the other set's difference, while borrowing both sets.
25. r[std-collections.set.relation.subset] `is_subset(other)` is true exactly when every element of this set belongs to `other`, including when this set is empty.
26. r[std-collections.set.relation.superset] `is_superset(other)` returns `other.is_subset(self)`.
27. r[std-collections.set.relation.disjoint] `is_disjoint(other)` is true exactly when no element belongs to both sets; it searches the smaller set first.
28. r[std-collections.set.iter.borrow] `set.iter()` and `(&set).into_iter()` create a borrowing cursor in constant time, yielding keys by value in set order.
29. r[std-collections.set.iter.consume] `set.into_iter()` moves the set into a cursor in constant time and yields its elements in set order.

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

```text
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
| `extend`, `append` | `extend[I < ?Copy & Iterable[T]](&mut self, other: I) -> void`; `append(&mut self, other: &mut Deque[T]) -> void` |
| `split_off`, `resize` | `split_off(&mut self, at: usize) -> Deque[T]`; `resize(&mut self, len: usize, value: T) -> void` |
| `retain`, `swap` | `retain[F < ?Copy & FnMut(&T) -> bool](&mut self, keep: F) -> void`; `swap(&mut self, a: usize, b: usize) -> void` |
| `drain` | `drain(&mut self, range: Range[usize]) -> DequeDrain[T]` |
| `contains` | `contains(&self, value: &T) -> bool` when `T < Eq` |
| iteration | `Iterable[T]` |
| borrowed iteration | `iter['a](&'a self) -> DequeBorrowIter[T, 'a]`; `Iterable[&'a T] for &'a Deque[T]` |
| equality | `Eq` when `T < Eq` |
| `Debug` | when `T < Debug` |
| `collect` | `FromIterator[T]` |

1. r[std-collections.deque.collect-surface] `std.collections` declares `Deque[T]` with private fields, the surface in the table above, and no other method or trait implementation. Code imports it, as in `use std.collections.Deque`.
2. r[std-collections.deque.order] A deque holds a sequence of elements from its front to its back. `new` returns an empty deque.
3. r[std-collections.deque.len] `len` returns the number of elements, and `is_empty` is true exactly when that number is 0.
4. r[std-collections.deque.push] `push_front(value)` adds `value` before the front, and `push_back(value)` adds it after the back.
5. r[std-collections.deque.pop] `pop_front` removes the front element and returns it in `.Some`, and `pop_back` does the same at the back. On an empty deque, each returns `.None` and changes nothing.
6. r[std-collections.deque.ends-copy] `front` and `back` return a copy of the front and the back element without removing it, or `.None` when the deque is empty.
7. r[std-collections.deque.get-copy] `get(i)` returns a copy of the element `i` places from the front in `.Some`, so `get(0)` is the front. An `i` that is not less than `len` gives `.None`.
8. r[std-collections.deque.iter] Iterating a deque yields its elements from front to back, each as `T`.
9. r[std-collections.deque.iter.borrow] The inherent `iter['a](&'a self) -> DequeBorrowIter[T, 'a]` borrows elements from front to back as `&'a T`.
10. r[std-collections.deque.iter.borrow.cost] Constructing or advancing this borrowed cursor takes constant time, without copying, retaining or releasing the deque.
11. r[std-collections.deque.iter.borrow.iterable] A borrowed `&'a Deque[T]` implements `Iterable[&'a T]` with `DequeBorrowIter[T, 'a]` as its cursor.
12. r[std-collections.deque.cursor] A deque's cursor type is `DequeIter[T]`, which `std.collections` declares with private fields.
13. r[std-collections.deque.snapshot] Iterating a deque walks the deque as it was when `into_iter` was called. A push or a pop while the loop runs changes the deque but not the loop, and never panics, as [`flow.for.consume`](../lang/06-control-flow.md#r-flow.for.consume) states for a list.
14. r[std-collections.deque.eq] Two deques are equal when they have the same length and equal elements in the same order from the front, as two lists are.
15. r[std-collections.deque.collect] A deque implements `FromIterator[T]`, collecting every element in source order.
16. r[std-collections.deque.with-capacity] `with_capacity(capacity)` returns an empty `Deque` whose first `capacity` pushes need no growth.
17. r[std-collections.deque.reserve] `reserve(additional)` preserves elements and their order, leaves other copies unchanged, and makes room for at least `additional` further pushes.
18. r[std-collections.deque.capacity] `capacity()` returns the number of elements the current storage can hold without growing.
19. r[std-collections.deque.insert] `insert(index, value)` puts `value` at `index`, so `get(index)` returns it, and the elements from `index` on each move one place toward the back. `insert(len(), value)` adds it after the back. An `index` greater than `len` panics with `index-out-of-bounds`.
20. r[std-collections.deque.remove] `remove(index)` removes the element at `index` and returns it in `.Some`; the elements after it each move one place toward the front. An `index` that is not less than `len` returns `.None` and changes nothing.
21. r[std-collections.deque.clear] `clear()` removes every element, so `len()` is 0 after it, and keeps the capacity.
22. r[std-collections.deque.truncate] `truncate(len)` keeps the first `len` elements and removes the rest. A `len` that is not less than the deque's length changes nothing.
23. r[std-collections.deque.extend] `extend(other)` adds each element of `other` after the back, in `other`'s iteration order, as `push_back` does. `other` is a value, so `queue.extend(queue)` doubles the deque.
24. r[std-collections.deque.append] `append(other)` adds every element of `other` after the back, front first, and leaves `other` empty.
25. r[std-collections.deque.split-off] `split_off(at)` returns a new deque of the elements from `at` on, front first, and keeps the first `at`. An `at` greater than `len` panics with `index-out-of-bounds`.
26. r[std-collections.deque.resize] `resize(len, value)` changes the length to `len`: a smaller `len` keeps the first `len` elements, and a greater one adds copies of `value` after the back.
27. r[std-collections.deque.retain] `retain(keep)` keeps, in their order, the elements for which `keep` returns true, and removes the rest. `keep` runs once per element, from the front.
28. r[std-collections.deque.swap] `swap(a, b)` exchanges the elements at `a` and `b`. Either index that is not less than `len` panics with `index-out-of-bounds`.
29. r[std-collections.deque.drain] `drain(range)` removes the elements at the indices in `range`, closing the gap, and returns a `DequeDrain[T]` cursor, which `std.collections` declares with private fields, that yields them front first; it is double-ended and knows its length. They are removed at the call, whether or not the cursor runs. A range whose start is past its end, or whose end is past `len`, panics with `index-out-of-bounds`.
30. r[std-collections.deque.contains] `contains(value)` is true exactly when an element equals `value` by `Eq`.
31. r[std-collections.deque.copy-on-write] A method that changes a deque changes only the deque it is called on: a copy that shares the deque's storage keeps its elements, as [`std-collections.struct.value`](#r-std-collections.struct.value) states.

```text
use std.collections.Deque

fn grow(queue: &mut Deque[i32]) -> void:
    for item in *queue:  # the deque as it was here
        queue.push_back(item)  # doubles the deque; the loop never panics
```

> **Note.** `lib/std` builds a deque as a ring buffer over a `List[T?]`.
> A push into a full buffer first copies the elements into a buffer
> twice its size. So each push and pop takes amortized constant time,
> and `get` takes constant time. `insert`, `remove` and `drain` move the
> elements on the shorter side of the change, as Rust's `VecDeque` does,
> so a change near either end is cheap.

> **Why.** `get` returns an optional, as Rust's `VecDeque::get` does: a
> queue's length changes often, so a missing element is an expected
> case. A deque is a value, so a loop walks a snapshot of it, as a loop
> over a list does.


## Heap

A `Heap[T]` is a binary max-heap, as Rust's `BinaryHeap` is: `pop`
removes its largest element.

```text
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
| `peek` | `peek(&self) -> T?` |
| `iter` | `iter['a](&'a self) -> SpanIter[T, 'a]` |
| `to_sorted_list` | `to_sorted_list(&self) -> List[T]` |
| `clear`, `retain` | `clear(&mut self) -> void`; `retain[F < ?Copy & FnMut(&T) -> bool](&mut self, keep: F) -> void` |
| `extend`, `append` | `extend[I < ?Copy & Iterable[T]](&mut self, other: I) -> void`; `append(&mut self, other: &mut Heap[T]) -> void` |
| `drain`, `into_list` | `drain(&mut self) -> HeapDrain[T]`; `into_list(self) -> List[T]` |
| `Debug` | when `T < Debug` |
| `collect` | `FromIterator[T]` |

1. r[std-collections.heap.collect-surface] `std.collections` declares `Heap[T < Ord]` with private fields, the surface in the table above, and no other method or trait implementation. Code imports it, as in `use std.collections.Heap`.
2. r[std-collections.heap.len] `new` returns an empty heap. `len` returns the number of elements, and `is_empty` is true exactly when that number is 0.
3. r[std-collections.heap.push] `push(value)` adds `value` to the heap.
4. r[std-collections.heap.pop] `pop` removes a largest element by `Ord` and returns it in `.Some`. On an empty heap, it returns `.None`.
5. r[std-collections.heap.peek-copy] `peek` returns a copy of a largest element without removing it, or `.None` when the heap is empty.
6. r[std-collections.heap.ties] When several elements are equal by `cmp`, which of them `pop` and `peek` return is not specified.
7. r[std-collections.heap.sorted] `to_sorted_list` returns a new list of every element in ascending order by `Ord`, and leaves the heap unchanged.
8. r[std-collections.heap.min] `std` has no separate min-heap: a `Heap[Reverse[T]]` pops the smallest `T` first, by [`std-cmp.reverse.order`](cmp.md#r-std-cmp.reverse.order).
9. r[std-collections.heap.collect] A heap implements `FromIterator[T]`, collecting every element into a max-heap.
10. r[std-collections.heap.collect.linear] Heapification of `n` collected elements performs O(n) comparisons, by sifting non-leaves from the bottom up.
11. r[std-collections.heap.with-capacity] `with_capacity(capacity)` returns an empty `Heap` whose first `capacity` pushes need no growth.
12. r[std-collections.heap.reserve] `reserve(additional)` preserves elements and their order, leaves other copies unchanged, and makes room for at least `additional` further pushes.
13. r[std-collections.heap.capacity] `capacity()` returns the number of elements the current storage can hold without growing.
14. r[std-collections.heap.clear] `clear()` removes every element, so `len()` is 0 after it, and keeps the capacity.
15. r[std-collections.heap.extend] `extend(other)` adds each element of `other` to the heap, as `push` does.
16. r[std-collections.heap.extend.cost] `extend` and `append` restore heap order with the fewer comparisons of two ways: sifting each added element up, O(k log n) for `k` added to `n`, or rebuilding the whole heap, O(n + k).
17. r[std-collections.heap.append] `append(other)` adds every element of `other` to the heap and leaves `other` empty.
18. r[std-collections.heap.retain] `retain(keep)` keeps the elements for which `keep` returns true and removes the rest. `keep` runs once per element, in an unspecified order.
19. r[std-collections.heap.drain] `drain()` removes every element, keeps the capacity, and returns a `HeapDrain[T]` cursor, which `std.collections` declares with private fields, that yields them in an unspecified order; it is double-ended and knows its length. They are removed at the call, whether or not the cursor runs.
20. r[std-collections.heap.into-list] `into_list()` returns a list of every element, in an unspecified order, as Rust's `into_vec` does.
21. r[std-collections.heap.copy-on-write] A method that changes a heap changes only the heap it is called on: a copy that shares the heap's storage keeps its elements, as [`std-collections.struct.value`](#r-std-collections.struct.value) states.

22. r[std-collections.heap.iter.borrowed] `iter` yields read-only references; the cursor and each yielded reference keep the heap read-borrowed for their lifetimes.
23. r[std-collections.heap.iter.order] `iter` yields each element once in storage order and leaves the heap unchanged.
24. r[std-collections.heap.iter.deterministic] For the same sequence of heap operations, iteration order is identical on every host, engine, and build mode.
25. r[std-collections.heap.iter.cursor] The returned `SpanIter[T, 'a]` implements `Iterator[&'a T]`, `DoubleEndedIterator[&'a T]`, and `ExactSizeIterator[&'a T]`.

> **Note.** `lib/std` keeps the elements in a `List[T]` in heap order,
> so `push` and `pop` take logarithmic time and `peek` constant time.
> `iter` borrows that list through a [span cursor](#r-std-collections.span.cursor);
> construction and advancing take constant time, with no sorting or element copies.

> **Why.** `to_sorted_list` copies, as `sorted_by` does, and its ascending
> order is that of Rust's `into_sorted_vec`; `into_list` takes the heap,
> as Rust's `into_vec` does, so it does not copy. A heap has no `Eq`:
> two heaps with the same elements may hold them in different orders.
> Iteration exposes that storage order, so replaying the same operations
> keeps the same order without sorting.

See also: [Reverse](cmp.md#reverse), [Debug For Standard Types](format.md#debug-for-standard-types).


## List Access And Building

`std` gives `List[T]` methods that read one element safely, copy part of
a list, and grow one list by another:

```text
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
| `List[T]` | `get(&self, index: usize) -> T?`; `is_empty(&self) -> bool`; `first(&self) -> T?`; `last(&self) -> T?`; `take(&self, count: usize) -> List[T]`; `filter[F < ?Copy & FnMut(&T) -> bool](&self, keep: F) -> List[T]`; `reversed(&self) -> List[T]`; `sorted_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&self, compare: F) -> List[T]`; `zip[U < Copy](&self, other: &List[U]) -> List[(T, U)]` |
| `List[T]`, changing | `extend(&mut self, other: List[T]) -> void`; `retain[F < ?Copy & FnMut(&T) -> bool](&mut self, keep: F) -> void`; `sort_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void`; `sort_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&mut self, key: F) -> void`; `swap(&mut self, a: usize, b: usize) -> void` |

1. r[std-collections.access.get-copy] `get(index)` returns `.Some` of a copy of the element at `index`, or `.None` when `index` is not less than `len()`. It never panics.
2. r[std-collections.access.is-empty] `is_empty` is true exactly when `len()` is 0.
3. r[std-collections.access.first-last-copy] `first` returns a copy of the element at index 0 and `last` one of the element at index `len() - 1`, each in `.Some`. An empty list gives `.None`.
4. r[std-collections.access.take] `take(count)` returns a new list of the first `count` elements, or of every element when `count` is at least `len()`.
5. r[std-collections.access.filter] `filter(keep)` returns a new list of the elements for which `keep` is true, in list order.
6. r[std-collections.access.reversed] `reversed` returns a new list of the elements in reverse order.
7. r[std-collections.access.sorted-by] `sorted_by(compare)` returns a new list in ascending order by `compare`. The sort is stable.
8. r[std-collections.access.zip] `zip(other)` returns a new list of pairs `(self[i], other[i])` for each index `i` of both lists, so it stops at the shorter one.
9. r[std-collections.access.extend] `extend(other)` appends each element of `other` to the receiver, in order, as `push` does.
10. r[std-collections.access.extend.self] `items.extend(items)` appends a copy of the elements `items` held before the call, so it doubles the list.
11. r[std-collections.access.helper-rules] The callbacks of `filter` and `sorted_by` follow [`std-collections.helper.callback-row`](#r-std-collections.helper.callback-row): each has the empty row.

```text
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

`Map.insert` returns a replaced value, while `clear` empties this map value without changing its snapshots.

```text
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
6. r[std-collections.map.insert-clear.copy] Both methods leave other copies of the map unchanged.
7. r[std-collections.map.insert-clear.cost] `insert` has the map's usual lookup and copy-on-write costs; `clear` takes constant time plus any final entry releases.

> **Why.** The insertion result and retained stored key follow Rust's `HashMap::insert`.
> `Map` has copy-on-write value semantics, so clearing replaces a nonempty value with an empty map.

## Set Operations

Both methods return lazy cursors over snapshots rather than building a result set.

```text
use std.collections.Set

fn combined(left: &Set[i32], right: &Set[i32]) -> Set[i32]:
    left.union(right).collect()
```

1. r[std-collections.set.union.value] `Set[T].union(&self, other: &Set[T]) -> Union[T]` yields each element present in either input, without duplicates.
2. r[std-collections.set.intersection.value] `Set[T].intersection(&self, other: &Set[T]) -> Intersection[T]` yields each element common to both inputs.
3. r[std-collections.set.union.type] `std.collections` declares `Union[T < Eq & Hash]`, with private fields, implementing `Iterator[T]`.
4. r[std-collections.set.intersection.type] `std.collections` declares `Intersection[T < Eq & Hash]`, with private fields, implementing `Iterator[T]`.
5. r[std-collections.set.operations.snapshot] Both returned cursors hold the inputs as they were at the call; later input mutations leave these snapshots unchanged.
6. r[std-collections.set.operations.lazy] Construction advances no cursor and performs no membership lookup.
7. r[std-collections.set.union.order] Union visits the larger snapshot first, left on ties, then the smaller's unseen elements, preserving each snapshot's iteration order.
8. r[std-collections.set.intersection.order] Intersection visits the smaller snapshot, left on ties, and yields that snapshot's representative of each common element, in its iteration order.
9. r[std-collections.set.operations.cost] Construction stores constant cursor state; traversal reuses map iteration costs and performs at most `min(n, m)` membership lookups for input sizes `n`, `m`.

> **Why.** Names, lazy cursors, and size-biased membership probing follow Rust's `HashSet` operations.
> The cursors yield snapshot values rather than borrowed elements, matching hd's existing `Set.iter` contract.
> The chosen source retains its deterministic order; neither method materializes a collection before the caller consumes it.
