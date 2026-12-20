# Module `std.collections.heap`

A priority queue that gives the largest item first.

Use [`Heap`] when you repeatedly need the biggest or most urgent item out of a
changing collection: a scheduler, a top-N list, a best-first search. If you
only need everything in sorted order once, sort a `List`. The items must be
ordered, as numbers and strings are.

Most code needs [`Heap.push`] and [`Heap.pop`], with [`Heap.peek`] to look at the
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

<a id="Heap"></a>
## `Heap`

```hd
pub struct Heap[T < Ord]:
    # private fields omitted
```

A collection that always gives you its largest item first.

Use it for priority queues: schedulers, "top N" selection, and best-first
search. [`Heap.push`] adds an item, [`Heap.pop`] removes the largest, and [`Heap.peek`] looks at
it. Items come out by their order, not the order they went in. For the
smallest first, wrap the items so the order reverses, or negate numbers. To
get everything sorted at once, [`Heap.to_sorted_list`] is simpler than popping in a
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

`impl[T < Ord] Heap[T]`

<h3 id="Heap.new"><code>pub fn new() -&gt; Heap[T]</code></h3>

Returns an empty heap.

<h3 id="Heap.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Heap[T]</code></h3>

Returns an empty heap with room for `capacity` items.

<h3 id="Heap.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Makes room for `additional` more items.

<h3 id="Heap.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many items the heap can hold before it must grow.

<h3 id="Heap.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns how many items the heap holds.

<h3 id="Heap.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the heap has no items.

<h3 id="Heap.push"><code>pub fn push(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` to the heap.

Takes O(log n) time.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.push(1)
assert_equal(h.len(), 1)
```

<h3 id="Heap.pop"><code>pub fn pop(&amp;mut self) -&gt; T?</code></h3>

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

<h3 id="Heap.peek"><code>pub fn peek(&amp;self) -&gt; (&amp;T)?</code></h3>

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

<h3 id="Heap.to_sorted_list"><code>pub fn to_sorted_list(&amp;self) -&gt; List[T]</code></h3>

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

`impl[T < Ord] Heap[T]`

<h3 id="Heap.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every item.

<h3 id="Heap.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every item of `other` to the heap.

#### Examples

```hd
use std.collections.Heap

let mut h: Heap[i32] = Heap::new()
h.extend([4, 9, 1])
assert_equal(h.pop(), .Some(9))
```

<h3 id="Heap.append"><code>pub fn append(&amp;mut self, other: &amp;mut Heap[T]) -&gt; void</code></h3>

Moves every item of `other` into this heap, leaving `other` empty.

<h3 id="Heap.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the items for which `keep` is true and removes the rest.

`keep` is called once for each item, in no particular order.

<h3 id="Heap.drain"><code>pub fn drain(&amp;mut self) -&gt; HeapDrain[T]</code></h3>

Removes every item and iterates over them, in no particular order.

<h3 id="Heap.into_list"><code>pub fn into_list(self) -&gt; List[T]</code></h3>

Turns the heap into a list of its items, in no particular order.

For a sorted list, use [`Heap.to_sorted_list`].

`impl[T < Ord] Heap[T]`

<h3 id="Heap.iter"><code>pub fn iter['a](&amp;'a self) -&gt; SpanIter[T, 'a]</code></h3>

Iterates over references to the items without removing them, in no particular order.

The order is not sorted; use [`Heap.to_sorted_list`] for that.

<a id="HeapDrain"></a>
## `HeapDrain`

```hd
pub struct HeapDrain[T]:
    # private fields omitted
```

The cursor [`Heap.drain`] returns: the removed elements, in an unspecified order.

`impl[T] HeapDrain[T]`

<h3 id="HeapDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

Reference: [std.collections.heap](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
