# Module `std.collections.heap`

`Heap`, a binary max-heap, as Rust's `BinaryHeap`.

## Structs

- [`Heap`](#Heap): A max-heap: `pop` and `peek` see a largest element.
- [`HeapDrain`](#HeapDrain): The cursor `Heap.drain` returns: the removed elements, in an unspecified order.

<a id="Heap"></a>
## `Heap`

```hd
pub struct Heap[T < Ord]:
    # private fields omitted
```

A max-heap: `pop` and `peek` see a largest element.
See [std-collections.heap.surface-borrowed](../../../spec/std/collections.md#r-std-collections.heap.surface-borrowed).

<a id="Heap.new"></a>
### `Heap.new`

```hd
pub fn new() -> Heap[T]
```

Returns an empty heap.
See [std-collections.heap.len](../../../spec/std/collections.md#r-std-collections.heap.len).

<a id="Heap.with_capacity"></a>
### `Heap.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Heap[T]
```

Returns an empty heap with room for at least `capacity` elements.
See [std-collections.heap.with-capacity](../../../spec/std/collections.md#r-std-collections.heap.with-capacity).

<a id="Heap.reserve"></a>
### `Heap.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for `additional` elements, preserving heap order.
See [std-collections.heap.reserve](../../../spec/std/collections.md#r-std-collections.heap.reserve).

<a id="Heap.capacity"></a>
### `Heap.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of elements this storage can hold before growing.
See [std-collections.heap.capacity](../../../spec/std/collections.md#r-std-collections.heap.capacity).

<a id="Heap.len"></a>
### `Heap.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements.
See [std-collections.heap.len](../../../spec/std/collections.md#r-std-collections.heap.len).

<a id="Heap.is_empty"></a>
### `Heap.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the heap has no elements.
See [std-collections.heap.len](../../../spec/std/collections.md#r-std-collections.heap.len).

<a id="Heap.push"></a>
### `Heap.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Adds `value` to the heap.
See [std-collections.heap.push](../../../spec/std/collections.md#r-std-collections.heap.push).

<a id="Heap.pop"></a>
### `Heap.pop`

```hd
pub fn pop(&mut self) -> T?
```

Removes a largest element by `Ord` and returns it in `.Some`. On an empty heap, it returns `.None`.
See [std-collections.heap.pop](../../../spec/std/collections.md#r-std-collections.heap.pop).

<a id="Heap.peek"></a>
### `Heap.peek`

```hd
pub fn peek(&self) -> (&T)?
```

Returns a reference to a largest element without removing it, or `.None` when the heap is empty.
See [std-collections.heap.peek-ref](../../../spec/std/collections.md#r-std-collections.heap.peek-ref).

<a id="Heap.to_sorted_list"></a>
### `Heap.to_sorted_list`

```hd
pub fn to_sorted_list(&self) -> List[T]
```

Returns a new list of every element in ascending order by `Ord`, and leaves the heap unchanged.
See [std-collections.heap.sorted-clone](../../../spec/std/collections.md#r-std-collections.heap.sorted-clone).

<a id="Heap.clear"></a>
### `Heap.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every element, keeping the storage.
See [std-collections.heap.clear](../../../spec/std/collections.md#r-std-collections.heap.clear).

<a id="Heap.extend"></a>
### `Heap.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds each element of `other`, in O(added * log(len)) or O(len)
comparisons, whichever is fewer.
See [std-collections.heap.extend](../../../spec/std/collections.md#r-std-collections.heap.extend).

<a id="Heap.append"></a>
### `Heap.append`

```hd
pub fn append(&mut self, other: &mut Heap[T]) -> void
```

Moves every element of `other` into this heap, leaving `other` empty;
the smaller heap's elements are the ones added.
See [std-collections.heap.append](../../../spec/std/collections.md#r-std-collections.heap.append).

<a id="Heap.retain"></a>
### `Heap.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the elements for which `keep` is true and removes the rest;
`keep` runs once per element, in an unspecified order.
See [std-collections.heap.retain](../../../spec/std/collections.md#r-std-collections.heap.retain).

<a id="Heap.drain"></a>
### `Heap.drain`

```hd
pub fn drain(&mut self) -> HeapDrain[T]
```

Removes every element and returns a cursor over them, in an
unspecified order; the heap keeps its capacity.
See [std-collections.heap.drain](../../../spec/std/collections.md#r-std-collections.heap.drain).

<a id="Heap.into_list"></a>
### `Heap.into_list`

```hd
pub fn into_list(self) -> List[T]
```

Returns the heap's elements as a list, in an unspecified order.
See [std-collections.heap.into-list](../../../spec/std/collections.md#r-std-collections.heap.into-list).

<a id="Heap.iter"></a>
### `Heap.iter`

```hd
pub fn iter['a](&'a self) -> SpanIter[T, 'a]
```

Borrows every element in deterministic storage order, without removing it.
See [std-collections.heap.iter.borrowed](../../../spec/std/collections.md#r-std-collections.heap.iter.borrowed).

<a id="HeapDrain"></a>
## `HeapDrain`

```hd
pub struct HeapDrain[T]:
    # private fields omitted
```

The cursor `Heap.drain` returns: the removed elements, in an unspecified order.
See [std-collections.heap.drain](../../../spec/std/collections.md#r-std-collections.heap.drain).

<a id="HeapDrain.rev"></a>
### `HeapDrain.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.collections.heap](spec/std/collections.md)
