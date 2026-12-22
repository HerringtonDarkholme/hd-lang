# Module `std.collections.heap`

A priority queue that gives the largest item first.

Use `std.collections.heap.Heap` when you repeatedly need the biggest or most urgent item out of a
changing collection: a scheduler, a top-N list, a best-first search. If you
only need everything in sorted order once, sort a `List`. The items must be
ordered, as numbers and strings are.

Most code needs `std.collections.heap.Heap.push` and `std.collections.heap.Heap.pop`, with `std.collections.heap.Heap.peek` to look at the
largest item first.

## Examples

```hd
use std.collections.Heap

let mut tasks: Heap[i32] = Heap::new()
tasks.push(2)
tasks.push(8)
tasks.push(5)
assert_equal(tasks.pop(), .Some(8))
assert_equal(tasks.peek().map(fn(task): *task), .Some(5))
```

## `Heap`

```hd
pub struct Heap[T < Ord]:
    # private fields omitted
```

A collection that always gives you its largest item first.

Use it for priority queues: schedulers, "top N" selection, and best-first
search. `std.collections.heap.Heap.push` adds an item, `std.collections.heap.Heap.pop` removes the largest, and `std.collections.heap.Heap.peek` looks at
it. Items come out by their order, not the order they went in. For the
smallest first, wrap the items so the order reverses, or negate numbers. To
get everything sorted at once, `std.collections.heap.Heap.to_sorted_list` is simpler than popping in a
loop.

### Examples

```hd
use std.collections.Heap

let mut jobs: Heap[i32] = Heap::new()
jobs.push(3)
jobs.push(10)
jobs.push(5)
assert_equal(jobs.pop(), .Some(10))
assert_equal(jobs.pop(), .Some(5))
assert_equal(jobs.len(), 1)
```

### `Heap.new`

```hd
pub fn new() -> Heap[T]
```

Returns an empty heap.

### `Heap.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Heap[T]
```

Returns an empty heap with room for `capacity` items.

### `Heap.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more items.

### `Heap.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many items the heap can hold before it must grow.

### `Heap.len`

```hd
pub fn len(&self) -> usize
```

Returns how many items the heap holds.

### `Heap.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the heap has no items.

### `Heap.push`

```hd
pub fn push(&mut self, value: T) -> void
```

Adds `value` to the heap.

Takes O(log n) time.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(1)
assert_equal(h.len(), 1)
```

### `Heap.pop`

```hd
pub fn pop(&mut self) -> T?
```

Removes the largest item and returns it, or returns `.None` when the
heap is empty.

Takes O(log n) time. Items that compare equal can come out in either
order.

Among equal items, which comes out first is not specified.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(2)
h.push(7)
assert_equal(h.pop(), .Some(7))
assert_equal(h.pop(), .Some(2))
assert_equal(h.pop(), .None)
```

### `Heap.peek`

```hd
pub fn peek(&self) -> (&T)?
```

Returns a reference to the largest item without removing it, or `.None`
when the heap is empty.

Takes O(1) time and does not remove the item.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(2)
h.push(7)
assert_equal(h.peek().map(fn(x): *x), .Some(7))
assert_equal(h.len(), 2)
```

`impl[T < Clone & Ord] Heap[T]`

### `Heap.to_sorted_list`

```hd
pub fn to_sorted_list(&self) -> List[T]
```

Returns a list of all items from smallest to largest and leaves the heap
unchanged.

Takes O(n log n) time and clones the items; the heap is unchanged.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.extend([3, 1, 2])
assert_equal(&h.to_sorted_list(), &[1, 2, 3])
assert_equal(h.len(), 3)
```

### `Heap.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every item.

### `Heap.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every item of `other` to the heap.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.extend([4, 9, 1])
assert_equal(h.pop(), .Some(9))
```

### `Heap.append`

```hd
pub fn append(&mut self, other: &mut Heap[T]) -> void
```

Moves every item of `other` into this heap, leaving `other` empty.

### `Heap.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the items for which `keep` is true and removes the rest.

`keep` is called once for each item, in no particular order.

### `Heap.drain`

```hd
pub fn drain(&mut self) -> HeapDrain[T]
```

Removes every item and iterates over them, in no particular order.

### `Heap.into_list`

```hd
pub fn into_list(self) -> List[T]
```

Turns the heap into a list of its items, in no particular order.

For a sorted list, use `std.collections.heap.Heap.to_sorted_list`.

### `Heap.iter`

```hd
pub fn iter['a](&'a self) -> SpanIter[T, 'a]
```

Iterates over references to the items without removing them, in no particular order.

The order is not sorted; use `std.collections.heap.Heap.to_sorted_list` for that.

## `HeapDrain`

```hd
pub struct HeapDrain[T]:
    # private fields omitted
```

The cursor `std.collections.heap.Heap.drain` returns: the removed elements, in an unspecified order.
