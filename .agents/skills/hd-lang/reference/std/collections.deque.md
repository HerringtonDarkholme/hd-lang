# Module `std.collections.deque`

A queue with fast access to both ends.

Use [`Deque`] as a work queue ([`Deque.push_back`] and [`Deque.pop_front`]), or when you add
and remove at the front as well as the back. A `List` is better for indexed
access and for sorting; taking from the front of a long `List` is slow.

Most code needs [`Deque.push_back`] and [`Deque.pop_front`] for a queue, and
[`Deque.push_front`] and [`Deque.pop_back`] to work at both ends.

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

<a id="Deque"></a>
## `Deque`

```hd
pub struct Deque[T]:
    # private fields omitted
```

A queue you can add to and take from at both ends.

Use it for first-in-first-out work queues ([`Deque.push_back`], [`Deque.pop_front`]), and
for stacks or sliding windows at the front or the back. Taking from the
front of a `List` is slow; a `Deque` does it quickly. Items can still be
read by position with [`Deque.get`].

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

`impl[T] Deque[T]`

<h3 id="Deque.new"><code>pub fn new() -&gt; Deque[T]</code></h3>

Returns an empty deque.

<h3 id="Deque.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Deque[T]</code></h3>

Returns an empty deque with room for `capacity` items.

<h3 id="Deque.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Makes room for `additional` more items, keeping the order.

<h3 id="Deque.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many items the deque can hold before it must grow.

<h3 id="Deque.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns how many items the deque holds.

<h3 id="Deque.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the deque has no items.

<h3 id="Deque.iter"><code>pub fn iter['a](&amp;'a self) -&gt; DequeBorrowIter[T, 'a]</code></h3>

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

<h3 id="Deque.push_back"><code>pub fn push_back(&amp;mut self, value: T) -&gt; void</code></h3>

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

<h3 id="Deque.push_front"><code>pub fn push_front(&amp;mut self, value: T) -&gt; void</code></h3>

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

<h3 id="Deque.pop_front"><code>pub fn pop_front(&amp;mut self) -&gt; T?</code></h3>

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

<h3 id="Deque.pop_back"><code>pub fn pop_back(&amp;mut self) -&gt; T?</code></h3>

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

<h3 id="Deque.front"><code>pub fn front(&amp;self) -&gt; T?</code></h3>

Returns a copy of the first item without removing it, or `.None` when the deque is empty.

<h3 id="Deque.back"><code>pub fn back(&amp;self) -&gt; T?</code></h3>

Returns a copy of the last item without removing it, or `.None` when the deque is empty.

<h3 id="Deque.get"><code>pub fn get(&amp;self, index: usize) -&gt; T?</code></h3>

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

<h3 id="Deque.resize"><code>pub fn resize(&amp;mut self, len: usize, value: T) -&gt; void</code></h3>

Makes the deque `len` long: it removes items from the back, or adds copies of `value` there.

`impl[T] Deque[T]`

<h3 id="Deque.insert"><code>pub fn insert(&amp;mut self, index: usize, value: T) -&gt; void</code></h3>

Inserts `value` so that `get(index)` returns it, moving the items on the
shorter side.

Takes O(n) time, because the elements on one side shift.

#### Panics

`index` may equal [`Deque.len`] to add at the back; a larger index panics.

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

<h3 id="Deque.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; T?</code></h3>

Removes the item at `index` and returns it, or returns `.None` and
changes nothing when there is no such item.

Takes O(n) time, because the elements on one side shift. Prefer
[`Deque.pop_front`] and [`Deque.pop_back`] at the ends.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.push_back(1)
d.push_back(2)
assert_equal(d.remove(0), .Some(1))
assert_equal(d.remove(5), .None)
```

<h3 id="Deque.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element, keeping the storage.

<h3 id="Deque.truncate"><code>pub fn truncate(&amp;mut self, len: usize) -&gt; void</code></h3>

Keeps the first `len` items and removes the rest; a larger `len` does nothing.

<h3 id="Deque.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every item of `other` after the last, in order.

#### Examples

```hd
use std.collections.Deque

let mut d: Deque[i32] = Deque::new()
d.extend([1, 2, 3])
assert_equal(d.len(), 3)
```

<h3 id="Deque.append"><code>pub fn append(&amp;mut self, other: &amp;mut Deque[T]) -&gt; void</code></h3>

Moves every item of `other` after the last item of this deque, leaving `other` empty.

<h3 id="Deque.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; Deque[T]</code></h3>

Cuts the deque at `at` and returns the items from `at` on; this deque
keeps the first `at`.

Takes O(n) time in the number of elements moved.

#### Panics

An `at` larger than [`Deque.len`] panics.

<h3 id="Deque.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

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

<h3 id="Deque.swap"><code>pub fn swap(&amp;mut self, a: usize, b: usize) -&gt; void</code></h3>

Exchanges the items at two positions.

#### Panics

A position past the end panics.

<h3 id="Deque.drain"><code>pub fn drain(&amp;mut self, range: Range[usize]) -&gt; DequeDrain[T]</code></h3>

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

<h3 id="Deque.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

Tells whether some item equals `value`.

Takes O(n) time.

<a id="DequeDrain"></a>
## `DequeDrain`

```hd
pub struct DequeDrain[T]:
    # private fields omitted
```

The cursor [`Deque.drain`] returns: the removed elements, front first.

`impl[T] DequeDrain[T]`

<h3 id="DequeDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="DequeIter"></a>
## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `into_iter`: its elements front to back.

`impl[T] DequeIter[T]`

<h3 id="DequeIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="DequeBorrowIter"></a>
## `DequeBorrowIter`

```hd
pub struct DequeBorrowIter[T, 'a]:
    # private fields omitted
```

A cursor borrowing a deque's elements from front to back.

`impl[T, 'a] DequeBorrowIter[T, 'a]`

<h3 id="DequeBorrowIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, &amp;'a T]</code></h3>

Reverses the remaining borrowed elements without buffering them.

Reference: [std.collections.deque](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
