# Module `std.collections.uniq_list`

`UniqList`, a uniquely owned growable list that may hold non-copyable elements.

- [`UniqList`](#UniqList): A uniquely owned growable list that may hold non-copyable elements.
- [`UniqListIter`](#UniqListIter): A cursor that borrows a `UniqList` and yields its elements by reference.
- [`UniqListIterMut`](#UniqListIterMut): A cursor that borrows a `UniqList` mutably and yields a writable reference to each element.
- [`UniqListDrain`](#UniqListDrain): A borrowing cursor that moves a list range out and restores the remaining tail on drop.
- [`UniqListIntoIter`](#UniqListIntoIter): The consuming cursor of a `UniqList`; it moves the elements out in order.
- [`collection_capacity_sum`](spec/std/iter.md): re-export of `std.rt.bytes.collection_capacity_sum`

<a id="UniqList"></a>
## `UniqList`

```hd
pub struct UniqList[T < ?Copy]:
    # private fields omitted
```

A uniquely owned growable list that may hold non-copyable elements.
See [std-collections.uniq-list.type](../../../spec/std/collections.md#r-std-collections.uniq-list.type).

<a id="UniqList.new"></a>
### `UniqList.new`

```hd
pub fn new() -> UniqList[T]
```

Returns an empty list with no reserved element capacity.
See [std-collections.uniq-list.new](../../../spec/std/collections.md#r-std-collections.uniq-list.new).

<a id="UniqList.with_capacity"></a>
### `UniqList.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> UniqList[T]
```

Returns an empty list with room for at least `capacity` elements before it grows.
See [std-collections.uniq-list.new](../../../spec/std/collections.md#r-std-collections.uniq-list.new).

<a id="UniqList.len"></a>
### `UniqList.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the list.
See [std-collections.uniq-list.len](../../../spec/std/collections.md#r-std-collections.uniq-list.len).

<a id="UniqList.is_empty"></a>
### `UniqList.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the list has no elements.
See [std-collections.uniq-list.len](../../../spec/std/collections.md#r-std-collections.uniq-list.len).

<a id="UniqList.capacity"></a>
### `UniqList.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of elements the current buffer can hold without growing.
See [std-collections.uniq-list.capacity](../../../spec/std/collections.md#r-std-collections.uniq-list.capacity).

<a id="UniqList.reserve"></a>
### `UniqList.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for at least `additional` more elements without changing the length.
See [std-collections.uniq-list.reserve](../../../spec/std/collections.md#r-std-collections.uniq-list.reserve).

<a id="UniqList.extend"></a>
### `UniqList.extend`

```hd
pub fn extend[I < ?Copy & Iterable[T]](&mut self, other: I) -> void
```

Moves every item from `other` onto the end, in iteration order.
See [std-collections.uniq-list.extend](../../../spec/std/collections.md#r-std-collections.uniq-list.extend).

<a id="UniqList.reverse"></a>
### `UniqList.reverse`

```hd
pub fn reverse(&mut self) -> void
```

Reverses the order of the elements in place.
See [std-collections.uniq-list.reverse](../../../spec/std/collections.md#r-std-collections.uniq-list.reverse).
Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="UniqList.split_off"></a>
### `UniqList.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> UniqList[T]
```

Moves the suffix starting at `at` into a new list, preserving this list's capacity.
See [std-collections.uniq-list.split-off](../../../spec/std/collections.md#r-std-collections.uniq-list.split-off).

<a id="UniqList.append"></a>
### `UniqList.append`

```hd
pub fn append(&mut self, other: &mut UniqList[T]) -> void
```

Moves all of `other` after this list's elements, leaving `other` empty with its capacity.
See [std-collections.uniq-list.append](../../../spec/std/collections.md#r-std-collections.uniq-list.append).

<a id="UniqList.drain"></a>
### `UniqList.drain`

```hd
pub fn drain['a](&'a mut self, range: Range[usize]) -> UniqListDrain[T, 'a]
```

Borrows the list and moves the selected elements out through a cursor.
See [std-collections.uniq-list.drain](../../../spec/std/collections.md#r-std-collections.uniq-list.drain).

<a id="UniqList.get_ref"></a>
### `UniqList.get_ref`

```hd
pub fn get_ref['a](&'a self, index: usize) -> (&'a T)?
```

Returns a shared reference to the element at `index`, or `.None` outside the list.
See [std-collections.uniq-list.get-ref](../../../spec/std/collections.md#r-std-collections.uniq-list.get-ref).

<a id="UniqList.get_mut"></a>
### `UniqList.get_mut`

```hd
pub fn get_mut['a](&'a mut self, index: usize) -> (&'a mut T)?
```

Returns a mutable reference to the element at `index`, or `.None` outside the list.
See [std-collections.uniq-list.get-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.get-mut).

<a id="UniqList.first_ref"></a>
### `UniqList.first_ref`

```hd
pub fn first_ref['a](&'a self) -> (&'a T)?
```

Returns a shared reference to the first element, or `.None` for an empty list.
See [std-collections.uniq-list.get-ref](../../../spec/std/collections.md#r-std-collections.uniq-list.get-ref).

<a id="UniqList.first_mut"></a>
### `UniqList.first_mut`

```hd
pub fn first_mut['a](&'a mut self) -> (&'a mut T)?
```

Returns a mutable reference to the first element, or `.None` for an empty list.
See [std-collections.uniq-list.get-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.get-mut).

<a id="UniqList.last_ref"></a>
### `UniqList.last_ref`

```hd
pub fn last_ref['a](&'a self) -> (&'a T)?
```

Returns a shared reference to the last element, or `.None` for an empty list.
See [std-collections.uniq-list.get-ref](../../../spec/std/collections.md#r-std-collections.uniq-list.get-ref).

<a id="UniqList.last_mut"></a>
### `UniqList.last_mut`

```hd
pub fn last_mut['a](&'a mut self) -> (&'a mut T)?
```

Returns a mutable reference to the last element, or `.None` for an empty list.
See [std-collections.uniq-list.get-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.get-mut).

<a id="UniqList.iter"></a>
### `UniqList.iter`

```hd
pub fn iter['a](&'a self) -> UniqListIter[T, 'a]
```

Returns a cursor that borrows and yields the list's elements in order.
See [std-collections.uniq-list.iter](../../../spec/std/collections.md#r-std-collections.uniq-list.iter).

<a id="UniqList.iter_mut"></a>
### `UniqList.iter_mut`

```hd
pub fn iter_mut['a](&'a mut self) -> UniqListIterMut[T, 'a]
```

Returns a cursor that borrows the list mutably and yields a writable reference to each element in order.
See [std-collections.uniq-list.iter-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.iter-mut).

<a id="UniqList.find_ref"></a>
### `UniqList.find_ref`

```hd
pub fn find_ref[F < ?Copy & FnMut(&T) -> bool, 'a](&'a self, mut test: F) -> (&'a T)?
```

Returns a reference to the first element for which `test` is true, or `.None`.
See [std-collections.uniq-list.find-ref](../../../spec/std/collections.md#r-std-collections.uniq-list.find-ref).

<a id="UniqList.any"></a>
### `UniqList.any`

```hd
pub fn any[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> bool
```

True when `test` is true for at least one element, stopping at the first.
See [std-collections.uniq-list.any-all.fn-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.any-all.fn-mut).

<a id="UniqList.all"></a>
### `UniqList.all`

```hd
pub fn all[F < ?Copy & FnMut(&T) -> bool](&self, mut test: F) -> bool
```

True when `test` is true for every element, stopping at the first false.
See [std-collections.uniq-list.any-all.fn-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.any-all.fn-mut).

<a id="UniqList.push"></a>
### `UniqList.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Moves `value` onto the end of the list.
See [std-collections.uniq-list.push](../../../spec/std/collections.md#r-std-collections.uniq-list.push).

<a id="UniqList.pop"></a>
### `UniqList.pop`

```hd
pub fn pop(&mut self) -> T?
```

Moves and returns the last element, or `.None` for an empty list.
See [std-collections.uniq-list.push](../../../spec/std/collections.md#r-std-collections.uniq-list.push).

<a id="UniqList.insert"></a>
### `UniqList.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Moves `value` to `index` and shifts the later elements one place toward the end.
See [std-collections.uniq-list.insert](../../../spec/std/collections.md#r-std-collections.uniq-list.insert).

<a id="UniqList.remove"></a>
### `UniqList.remove`

```hd
pub fn remove(&mut self, index: usize) -> T
```

Moves and returns the element at `index`, shifting later elements one place toward the start.
See [std-collections.uniq-list.remove-indexed](../../../spec/std/collections.md#r-std-collections.uniq-list.remove-indexed).

<a id="UniqList.swap"></a>
### `UniqList.swap`

```hd
pub fn swap(&mut self, left: usize, right: usize) -> void
```

Exchanges the elements at `left` and `right` without copying either one.
See [std-collections.uniq-list.swap](../../../spec/std/collections.md#r-std-collections.uniq-list.swap).

<a id="UniqList.truncate"></a>
### `UniqList.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Drops every element at `len` and after; a larger `len` has no effect.
See [std-collections.uniq-list.truncate](../../../spec/std/collections.md#r-std-collections.uniq-list.truncate).

<a id="UniqList.clear"></a>
### `UniqList.clear`

```hd
pub fn clear(&mut self) -> void
```

Drops every element, leaving the list empty.
See [std-collections.uniq-list.truncate](../../../spec/std/collections.md#r-std-collections.uniq-list.truncate).

<a id="UniqList.retain"></a>
### `UniqList.retain`

```hd
pub fn retain[F < ?Copy & FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements for which `keep` is true, in order, and drops the rest.
See [std-collections.uniq-list.retain](../../../spec/std/collections.md#r-std-collections.uniq-list.retain).

<a id="UniqList.sort_by"></a>
### `UniqList.sort_by`

```hd
pub fn sort_by[F < ?Copy & FnMut(&T, &T) -> Ordering](&mut self, compare: F) -> void
```

Stably sorts the elements in ascending order by `compare`, in place.
See [std-collections.uniq-list.sort](../../../spec/std/collections.md#r-std-collections.uniq-list.sort).

<a id="UniqList.sort_by_key"></a>
### `UniqList.sort_by_key`

```hd
pub fn sort_by_key[K < Ord, F < ?Copy & FnMut(&T) -> K](&mut self, mut key: F) -> void
```

Stably sorts the elements by `key(element)`, calling `key` once per element.
See [std-collections.uniq-list.sort](../../../spec/std/collections.md#r-std-collections.uniq-list.sort).

<a id="UniqList.contains"></a>
### `UniqList.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

True exactly when an element equals `value`.
See [std-collections.uniq-list.contains](../../../spec/std/collections.md#r-std-collections.uniq-list.contains).

<a id="UniqList.index_of"></a>
### `UniqList.index_of`

```hd
pub fn index_of(&self, value: &T) -> usize?
```

Returns the index of the first equal element, or `.None`.
See [std-collections.uniq-list.index-of](../../../spec/std/collections.md#r-std-collections.uniq-list.index-of).

<a id="UniqList.dedup"></a>
### `UniqList.dedup`

```hd
pub fn dedup(&mut self) -> void
```

Removes consecutive equal elements, keeping the first in each run.
See [std-collections.uniq-list.dedup](../../../spec/std/collections.md#r-std-collections.uniq-list.dedup).

<a id="UniqList.from_list"></a>
### `UniqList.from_list`

```hd
pub fn from_list(items: List[T]) -> UniqList[T]
```

Copies the elements of `items`, in order, into a new uniquely owned list.
See [std-collections.uniq-list.conversion](../../../spec/std/collections.md#r-std-collections.uniq-list.conversion).

<a id="UniqList.to_list"></a>
### `UniqList.to_list`

```hd
pub fn to_list(&self) -> List[T]
```

Copies the elements, in order, into a `List`.
See [std-collections.uniq-list.conversion](../../../spec/std/collections.md#r-std-collections.uniq-list.conversion).

<a id="UniqList.filled"></a>
### `UniqList.filled`

```hd
pub fn filled(count: usize, value: T) -> UniqList[T]
```

A new list of `count` copies of `value`: one allocation.
See [std-collections.uniq-list.filled](../../../spec/std/collections.md#r-std-collections.uniq-list.filled).

<a id="UniqList.into_list"></a>
### `UniqList.into_list`

```hd
pub fn into_list(self) -> List[T]
```

The elements, in order, as a `List`, consuming the list: one allocation and one copy of the elements' bytes.
See [std-collections.uniq-list.into-list](../../../spec/std/collections.md#r-std-collections.uniq-list.into-list).

<a id="UniqList.get"></a>
### `UniqList.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns `.Some` of a copy of the element at `index`, or `.None` outside the list.
See [std-collections.uniq-list.get](../../../spec/std/collections.md#r-std-collections.uniq-list.get).

<a id="UniqList.first"></a>
### `UniqList.first`

```hd
pub fn first(&self) -> T?
```

Returns a copy of the first element, or `.None` for an empty list.
See [std-collections.uniq-list.first-last](../../../spec/std/collections.md#r-std-collections.uniq-list.first-last).

<a id="UniqList.last"></a>
### `UniqList.last`

```hd
pub fn last(&self) -> T?
```

Returns a copy of the last element, or `.None` for an empty list.
See [std-collections.uniq-list.first-last](../../../spec/std/collections.md#r-std-collections.uniq-list.first-last).

<a id="UniqList.binary_search"></a>
### `UniqList.binary_search`

```hd
pub fn binary_search(&self, value: &T) -> Result[usize, usize]
```

Searches a sorted list, returning a matching index or the insertion index.
See [std-collections.uniq-list.binary-search](../../../spec/std/collections.md#r-std-collections.uniq-list.binary-search).

<a id="UniqList.sort"></a>
### `UniqList.sort`

```hd
pub fn sort(&mut self) -> void
```

Stably sorts the elements in ascending order by `Ord`, in place.
See [std-collections.uniq-list.sort](../../../spec/std/collections.md#r-std-collections.uniq-list.sort).

<a id="UniqListIter"></a>
## `UniqListIter`

```hd
pub struct UniqListIter[T < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `UniqList` and yields its elements by reference.
See [std-collections.uniq-list.iter](../../../spec/std/collections.md#r-std-collections.uniq-list.iter).

<a id="UniqListIter.rev"></a>
### `UniqListIter.rev`

```hd
pub fn rev(self) -> Rev[Self, (&'a T)]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="UniqListIterMut"></a>
## `UniqListIterMut`

```hd
pub struct UniqListIterMut[T < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `UniqList` mutably and yields a writable reference to each element.
See [std-collections.uniq-list.iter-mut](../../../spec/std/collections.md#r-std-collections.uniq-list.iter-mut).

<a id="UniqListDrain"></a>
## `UniqListDrain`

```hd
pub struct UniqListDrain[T < ?Copy, 'a]:
    # private fields omitted
```

A borrowing cursor that moves a list range out and restores the remaining tail on drop.
See [std-collections.uniq-list.drain](../../../spec/std/collections.md#r-std-collections.uniq-list.drain).

<a id="UniqListDrain.rev"></a>
### `UniqListDrain.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="UniqListIntoIter"></a>
## `UniqListIntoIter`

```hd
pub struct UniqListIntoIter[T < ?Copy]:
    # private fields omitted
```

The consuming cursor of a `UniqList`; it moves the elements out in order.
See [std-collections.uniq-list.into-iter](../../../spec/std/collections.md#r-std-collections.uniq-list.into-iter).

<a id="UniqListIntoIter.rev"></a>
### `UniqListIntoIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.collections.uniq_list](spec/std/collections.md)
