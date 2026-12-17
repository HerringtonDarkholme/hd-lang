# Module `std.collections.deque`

`Deque`, a double-ended queue in a ring buffer.

## Structs

- [`Deque`](#Deque): A double-ended queue: pushes and pops at both ends, in amortized constant time.
- [`DequeDrain`](#DequeDrain): The cursor `Deque.drain` returns: the removed elements, front first.
- [`DequeIter`](#DequeIter): The cursor of a deque's `into_iter`: its elements front to back.
- [`DequeBorrowIter`](#DequeBorrowIter): A cursor borrowing a deque's elements from front to back.

<a id="Deque"></a>
## `Deque`

```hd
pub struct Deque[T]:
    # private fields omitted
```

A double-ended queue: pushes and pops at both ends, in amortized constant time.
See [std-collections.deque.collect-surface](../../../spec/std/collections.md#r-std-collections.deque.collect-surface).

<a id="Deque.new"></a>
### `Deque.new`

```hd
pub fn new() -> Deque[T]
```

Returns an empty deque.
See [std-collections.deque.order](../../../spec/std/collections.md#r-std-collections.deque.order).

<a id="Deque.with_capacity"></a>
### `Deque.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Deque[T]
```

Returns an empty deque with room for at least `capacity` elements.
See [std-collections.deque.with-capacity](../../../spec/std/collections.md#r-std-collections.deque.with-capacity).

<a id="Deque.reserve"></a>
### `Deque.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for `additional` elements without changing their order.
See [std-collections.deque.reserve](../../../spec/std/collections.md#r-std-collections.deque.reserve).

<a id="Deque.capacity"></a>
### `Deque.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of elements this ring can hold before growing.
See [std-collections.deque.capacity](../../../spec/std/collections.md#r-std-collections.deque.capacity).

<a id="Deque.len"></a>
### `Deque.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements.
See [std-collections.deque.len](../../../spec/std/collections.md#r-std-collections.deque.len).

<a id="Deque.is_empty"></a>
### `Deque.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the deque has no elements.
See [std-collections.deque.len](../../../spec/std/collections.md#r-std-collections.deque.len).

<a id="Deque.iter"></a>
### `Deque.iter`

```hd
pub fn iter['a](&'a self) -> DequeBorrowIter[T, 'a]
```

Borrows the elements from front to back without removing them.
See [std-collections.deque.iter.borrow](../../../spec/std/collections.md#r-std-collections.deque.iter.borrow).

<a id="Deque.push_back"></a>
### `Deque.push_back`

```hd
pub fn push_back(&mut self, value: T) -> void
```

Adds `value` after the back.
See [std-collections.deque.push](../../../spec/std/collections.md#r-std-collections.deque.push).

<a id="Deque.push_front"></a>
### `Deque.push_front`

```hd
pub fn push_front(&mut self, value: T) -> void
```

Adds `value` before the front.
See [std-collections.deque.push](../../../spec/std/collections.md#r-std-collections.deque.push).

<a id="Deque.pop_front"></a>
### `Deque.pop_front`

```hd
pub fn pop_front(&mut self) -> T?
```

Removes the front element and returns it in `.Some`, or `.None` when the deque is empty.
See [std-collections.deque.pop](../../../spec/std/collections.md#r-std-collections.deque.pop).

<a id="Deque.pop_back"></a>
### `Deque.pop_back`

```hd
pub fn pop_back(&mut self) -> T?
```

Removes the back element and returns it in `.Some`, or `.None` when the deque is empty.
See [std-collections.deque.pop](../../../spec/std/collections.md#r-std-collections.deque.pop).

<a id="Deque.front"></a>
### `Deque.front`

```hd
pub fn front(&self) -> T?
```

Returns a copy of the front element without removing it, or `.None` when the deque is empty.
See [std-collections.deque.ends-copy.clone-elements](../../../spec/std/collections.md#r-std-collections.deque.ends-copy.clone-elements).

<a id="Deque.back"></a>
### `Deque.back`

```hd
pub fn back(&self) -> T?
```

Returns a copy of the back element without removing it, or `.None` when the deque is empty.
See [std-collections.deque.ends-copy.clone-elements](../../../spec/std/collections.md#r-std-collections.deque.ends-copy.clone-elements).

<a id="Deque.get"></a>
### `Deque.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns a copy of the element `index` places from the front in `.Some`, so `get(0)` is the front. An `index` that is not less than `len` gives `.None`.
See [std-collections.deque.get-copy.clone-elements](../../../spec/std/collections.md#r-std-collections.deque.get-copy.clone-elements).

<a id="Deque.resize"></a>
### `Deque.resize`

```hd
pub fn resize(&mut self, len: usize, value: T) -> void
```

Changes the length to `len`: removes the elements after the first
`len`, or adds copies of `value` after the back.
See [std-collections.deque.resize.clone-elements](../../../spec/std/collections.md#r-std-collections.deque.resize.clone-elements).

<a id="Deque.insert"></a>
### `Deque.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Inserts `value` at `index`, so `get(index)` gives it, moving the
elements before it or those from it on, whichever are fewer, one
place. `index == len()` adds it after the back; a greater `index`
panics with `index-out-of-bounds`.
See [std-collections.deque.insert](../../../spec/std/collections.md#r-std-collections.deque.insert).

<a id="Deque.remove"></a>
### `Deque.remove`

```hd
pub fn remove(&mut self, index: usize) -> T?
```

Removes the element at `index` and returns it in `.Some`, moving
the elements before it or after it, whichever are fewer, one place;
an `index` that is not less than `len` gives `.None` and changes nothing.
See [std-collections.deque.remove](../../../spec/std/collections.md#r-std-collections.deque.remove).

<a id="Deque.clear"></a>
### `Deque.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every element, keeping the storage.
See [std-collections.deque.clear](../../../spec/std/collections.md#r-std-collections.deque.clear).

<a id="Deque.truncate"></a>
### `Deque.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Removes the elements after the first `len`; a `len` that is not less
than `len()` changes nothing.
See [std-collections.deque.truncate](../../../spec/std/collections.md#r-std-collections.deque.truncate).

<a id="Deque.extend"></a>
### `Deque.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds each element of `other` after the back, in iteration order.
See [std-collections.deque.extend](../../../spec/std/collections.md#r-std-collections.deque.extend).

<a id="Deque.append"></a>
### `Deque.append`

```hd
pub fn append(&mut self, other: &mut Deque[T]) -> void
```

Moves every element of `other` after the back, front first, leaving
`other` empty.
See [std-collections.deque.append](../../../spec/std/collections.md#r-std-collections.deque.append).

<a id="Deque.split_off"></a>
### `Deque.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> Deque[T]
```

Moves the elements from `at` on into a new deque, front first, and
keeps the first `at`; an `at` greater than `len` panics with
`index-out-of-bounds`.
See [std-collections.deque.split-off](../../../spec/std/collections.md#r-std-collections.deque.split-off).

<a id="Deque.retain"></a>
### `Deque.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements for which `keep` is true, front to back, and
removes the rest; `keep` runs once per element, from the front.
See [std-collections.deque.retain](../../../spec/std/collections.md#r-std-collections.deque.retain).

<a id="Deque.swap"></a>
### `Deque.swap`

```hd
pub fn swap(&mut self, a: usize, b: usize) -> void
```

Exchanges the elements at `a` and `b`; either index out of range
panics with `index-out-of-bounds`.
See [std-collections.deque.swap](../../../spec/std/collections.md#r-std-collections.deque.swap).

<a id="Deque.drain"></a>
### `Deque.drain`

```hd
pub fn drain(&mut self, range: Range[usize]) -> DequeDrain[T]
```

Removes the elements in `range` and returns a cursor over them,
front first. They are removed at the call, whether or not the cursor
runs; a range that does not fit panics with `index-out-of-bounds`.
See [std-collections.deque.drain](../../../spec/std/collections.md#r-std-collections.deque.drain).

<a id="Deque.contains"></a>
### `Deque.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

True exactly when the deque has an element equal to `value`.
See [std-collections.deque.contains](../../../spec/std/collections.md#r-std-collections.deque.contains).

<a id="DequeDrain"></a>
## `DequeDrain`

```hd
pub struct DequeDrain[T]:
    # private fields omitted
```

The cursor `Deque.drain` returns: the removed elements, front first.
See [std-collections.deque.drain](../../../spec/std/collections.md#r-std-collections.deque.drain).

<a id="DequeDrain.rev"></a>
### `DequeDrain.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="DequeIter"></a>
## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `into_iter`: its elements front to back.
See [std-collections.deque.iter](../../../spec/std/collections.md#r-std-collections.deque.iter).

<a id="DequeIter.rev"></a>
### `DequeIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="DequeBorrowIter"></a>
## `DequeBorrowIter`

```hd
pub struct DequeBorrowIter[T, 'a]:
    # private fields omitted
```

A cursor borrowing a deque's elements from front to back.
See [std-collections.deque.iter.borrow](../../../spec/std/collections.md#r-std-collections.deque.iter.borrow).

<a id="DequeBorrowIter.rev"></a>
### `DequeBorrowIter.rev`

```hd
pub fn rev(self) -> Rev[Self, &'a T]
```

Reverses the remaining borrowed elements without buffering them.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.collections.deque](spec/std/collections.md)
