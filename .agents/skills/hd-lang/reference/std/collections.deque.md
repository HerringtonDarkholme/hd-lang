# Module `std.collections.deque`

`Deque`, a double-ended queue in a ring buffer.

- [`Deque`](#Deque): A double-ended queue: pushes and pops at both ends, in amortized constant time.
- [`DequeIter`](#DequeIter): The cursor of a deque's `iter`: its elements front to back.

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
See [std-collections.deque.ends-copy](../../../spec/std/collections.md#r-std-collections.deque.ends-copy).

<a id="Deque.back"></a>
### `Deque.back`

```hd
pub fn back(&self) -> T?
```

Returns a copy of the back element without removing it, or `.None` when the deque is empty.
See [std-collections.deque.ends-copy](../../../spec/std/collections.md#r-std-collections.deque.ends-copy).

<a id="Deque.get"></a>
### `Deque.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns a copy of the element `index` places from the front in `.Some`, so `get(0)` is the front. An `index` that is not less than `len` gives `.None`.
See [std-collections.deque.get-copy](../../../spec/std/collections.md#r-std-collections.deque.get-copy).

<a id="DequeIter"></a>
## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `iter`: its elements front to back.
See [std-collections.deque.iter](../../../spec/std/collections.md#r-std-collections.deque.iter).

<a id="DequeIter.rev"></a>
### `DequeIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.collections.deque](spec/std/collections.md)
