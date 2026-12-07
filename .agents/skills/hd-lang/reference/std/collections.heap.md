# Module `std.collections.heap`

`Heap`, a binary max-heap, as Rust's `BinaryHeap`.

- [`Heap`](#Heap): A max-heap: `pop` and `peek` see a largest element.

<a id="Heap"></a>
## `Heap`

```hd
pub struct Heap[T < Ord]:
    # private fields omitted
```

A max-heap: `pop` and `peek` see a largest element.
See [std-collections.heap.collect-surface](../../../spec/std/collections.md#r-std-collections.heap.collect-surface).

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
pub fn peek(&self) -> T?
```

Returns a copy of a largest element without removing it, or `.None` when the heap is empty.
See [std-collections.heap.peek-copy](../../../spec/std/collections.md#r-std-collections.heap.peek-copy).

<a id="Heap.to_sorted_list"></a>
### `Heap.to_sorted_list`

```hd
pub fn to_sorted_list(&self) -> List[T]
```

Returns a new list of every element in ascending order by `Ord`, and leaves the heap unchanged.
See [std-collections.heap.sorted](../../../spec/std/collections.md#r-std-collections.heap.sorted).

Reference: [std.collections.heap](spec/std/collections.md)
