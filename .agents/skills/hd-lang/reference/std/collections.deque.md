# Module `std.collections.deque`

A queue with fast access to both ends.

Use `std.collections.deque.Deque` as a work queue (`std.collections.deque.Deque.push_back` and `std.collections.deque.Deque.pop_front`), or when you add
and remove at the front as well as the back. A `List` is better for indexed
access and for sorting; taking from the front of a long `List` is slow.

Most code needs `std.collections.deque.Deque.push_back` and `std.collections.deque.Deque.pop_front` for a queue, and
`std.collections.deque.Deque.push_front` and `std.collections.deque.Deque.pop_back` to work at both ends.

## Examples

```hd
use std.collections.Deque

let mut queue: Deque[string] = Deque::new()
queue.push_back("first")
queue.push_back("second")
queue.push_front("urgent")
assert_equal(queue.pop_front(), .Some("urgent"))
assert_equal(queue.pop_front(), .Some("first"))
assert_equal(queue.len(), 1)
```

## `Deque`

```hd
pub struct Deque[T]:
    # private fields omitted
```

A queue you can add to and take from at both ends.

Use it for first-in-first-out work queues (`std.collections.deque.Deque.push_back`, `std.collections.deque.Deque.pop_front`), and
for stacks or sliding windows at the front or the back. Taking from the
front of a `List` is slow; a `Deque` does it quickly. Items can still be
read by position with `std.collections.deque.Deque.get`.

### Examples

```hd
use std.collections.Deque

let mut queue: Deque[i32] = Deque::new()
queue.push_back(1)
queue.push_back(2)
queue.push_front(0)
assert_equal(queue.pop_front(), .Some(0))
assert_equal(queue.pop_back(), .Some(2))
assert_equal(queue.len(), 1)
```

### `Deque.new`

```hd
pub fn new() -> Deque[T]
```

Returns an empty deque.

### `Deque.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Deque[T]
```

Returns an empty deque with room for `capacity` items.

### `Deque.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Makes room for `additional` more items, keeping the order.

### `Deque.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many items the deque can hold before it must grow.

### `Deque.len`

```hd
pub fn len(&self) -> usize
```

Returns how many items the deque holds.

### `Deque.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the deque has no items.

### `Deque.iter`

```hd
pub fn iter['a](&'a self) -> DequeBorrowIter[T, 'a]
```

Iterates over references to the items from front to back, without
removing them.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
let total: i32 = d.iter().map(fn(x): *x).sum()
assert_equal(total, 3)
```

### `Deque.push_back`

```hd
pub fn push_back(&mut self, value: T) -> void
```

Adds `value` after the last item.

Takes O(1) amortized time. The deque is a ring buffer, so it only copies
when its storage grows.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.back(), .Some(2))
```

### `Deque.push_front`

```hd
pub fn push_front(&mut self, value: T) -> void
```

Adds `value` before the first item.

Takes O(1) amortized time, which is what a `List` cannot do:
`List.insert(0, ..)` is O(n).

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_front(0)
assert_equal(d.front(), .Some(0))
```

### `Deque.pop_front`

```hd
pub fn pop_front(&mut self) -> T?
```

Removes the first item and returns it, or returns `.None` when the deque
is empty.

Takes O(1) time, which makes the deque a queue with no shifting.

Use it to take the oldest item from a queue.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[string] = Deque::new()
d.push_back("job1")
d.push_back("job2")
assert_equal(d.pop_front(), .Some("job1"))
assert_equal(d.pop_front(), .Some("job2"))
assert_equal(d.pop_front(), .None)
```

### `Deque.pop_back`

```hd
pub fn pop_back(&mut self) -> T?
```

Removes the last item and returns it, or returns `.None` when the deque
is empty.

Takes O(1) time.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.pop_back(), .Some(2))
```

`impl[T < Clone] Deque[T]`

### `Deque.front`

```hd
pub fn front(&self) -> T?
```

Returns a copy of the first item without removing it, or `.None` when the deque is empty.

### `Deque.back`

```hd
pub fn back(&self) -> T?
```

Returns a copy of the last item without removing it, or `.None` when the deque is empty.

### `Deque.get`

```hd
pub fn get(&self, index: usize) -> T?
```

Returns a copy of the item `index` places from the front, or `.None`
when there is no such item.

Takes O(1) time. Index 0 is the front.

`get(0)` is the front.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(10)
d.push_back(20)
assert_equal(d.get(1), .Some(20))
assert_equal(d.get(2), .None)
```

### `Deque.resize`

```hd
pub fn resize(&mut self, len: usize, value: T) -> void
```

Makes the deque `len` long: it removes items from the back, or adds copies of `value` there.

### `Deque.insert`

```hd
pub fn insert(&mut self, index: usize, value: T) -> void
```

Inserts `value` so that `get(index)` returns it, moving the items on the
shorter side.

Takes O(n) time, because the elements on one side shift.

#### Panics

`index` may equal `std.collections.deque.Deque.len` to add at the back; a larger index panics.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(3)
d.insert(1, 2)
assert_equal(d.get(1), .Some(2))
assert_equal(d.len(), 3)
```

### `Deque.remove`

```hd
pub fn remove(&mut self, index: usize) -> T?
```

Removes the item at `index` and returns it, or returns `.None` and
changes nothing when there is no such item.

Takes O(n) time, because the elements on one side shift. Prefer
`std.collections.deque.Deque.pop_front` and `std.collections.deque.Deque.pop_back` at the ends.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.remove(0), .Some(1))
assert_equal(d.remove(5), .None)
```

### `Deque.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every element, keeping the storage.

### `Deque.truncate`

```hd
pub fn truncate(&mut self, len: usize) -> void
```

Keeps the first `len` items and removes the rest; a larger `len` does nothing.

### `Deque.extend`

```hd
pub fn extend[I < Iterable[T]](&mut self, other: I) -> void
```

Adds every item of `other` after the last, in order.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3])
assert_equal(d.len(), 3)
```

### `Deque.append`

```hd
pub fn append(&mut self, other: &mut Deque[T]) -> void
```

Moves every item of `other` after the last item of this deque, leaving `other` empty.

### `Deque.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> Deque[T]
```

Cuts the deque at `at` and returns the items from `at` on; this deque
keeps the first `at`.

Takes O(n) time in the number of elements moved.

#### Panics

An `at` larger than `std.collections.deque.Deque.len` panics.

### `Deque.retain`

```hd
pub fn retain[F < FnMut(&T) -> bool](&mut self, mut keep: F) -> void
```

Keeps the items for which `keep` is true, in order, and removes the
rest.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3, 4])
d.retain(fn(x): *x % 2 == 0)
assert_equal(d.len(), 2)
```

### `Deque.swap`

```hd
pub fn swap(&mut self, a: usize, b: usize) -> void
```

Exchanges the items at two positions.

#### Panics

A position past the end panics.

### `Deque.drain`

```hd
pub fn drain(&mut self, range: Range[usize]) -> DequeDrain[T]
```

Removes the items in `range` and iterates over them, front first.

The items are removed as soon as you call it.

#### Panics

A range that does not fit panics.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3, 4])
taken := d.drain(1..3).collect::[List[i32]]()
assert_equal(&taken, &[2, 3])
assert_equal(d.len(), 2)
```

`impl[T < Eq] Deque[T]`

### `Deque.contains`

```hd
pub fn contains(&self, value: &T) -> bool
```

Tells whether some item equals `value`.

Takes O(n) time.

## `DequeDrain`

```hd
pub struct DequeDrain[T]:
    # private fields omitted
```

The cursor `std.collections.deque.Deque.drain` returns: the removed elements, front first.

## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `into_iter`: its elements front to back.

## `DequeBorrowIter`

```hd
pub struct DequeBorrowIter[T, 'a]:
    # private fields omitted
```

A cursor borrowing a deque's elements from front to back.
