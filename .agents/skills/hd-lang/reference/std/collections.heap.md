# Module `std.collections.heap`

`Heap`, a binary max-heap, as Rust's `BinaryHeap`.

<a id="Heap"></a>
## `Heap`

```hd
pub struct Heap[T < Ord]:
    # private fields omitted
```

A max-heap: `pop` and `peek` see a largest element.
See [std-collections.heap.surface-borrowed](spec/std/collections.md#r-std-collections.heap.surface-borrowed).

`impl Heap`

<h3 id="Heap.new"><code>pub fn new() -&gt; Heap[T]</code></h3>

Returns an empty heap.
See [std-collections.heap.len](spec/std/collections.md#r-std-collections.heap.len).

<h3 id="Heap.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Heap[T]</code></h3>

Returns an empty heap with room for at least `capacity` elements.
See [std-collections.heap.with-capacity](spec/std/collections.md#r-std-collections.heap.with-capacity).

<h3 id="Heap.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for `additional` elements, preserving heap order.
See [std-collections.heap.reserve](spec/std/collections.md#r-std-collections.heap.reserve).

<h3 id="Heap.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements this storage can hold before growing.
See [std-collections.heap.capacity](spec/std/collections.md#r-std-collections.heap.capacity).

<h3 id="Heap.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements.
See [std-collections.heap.len](spec/std/collections.md#r-std-collections.heap.len).

<h3 id="Heap.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the heap has no elements.
See [std-collections.heap.len](spec/std/collections.md#r-std-collections.heap.len).

<h3 id="Heap.push"><code>pub fn push(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` to the heap.
See [std-collections.heap.push](spec/std/collections.md#r-std-collections.heap.push).

<h3 id="Heap.pop"><code>pub fn pop(&amp;mut self) -&gt; T?</code></h3>

Removes a largest element by `Ord` and returns it in `.Some`. On an empty heap, it returns `.None`.
See [std-collections.heap.pop](spec/std/collections.md#r-std-collections.heap.pop).

<h3 id="Heap.peek"><code>pub fn peek(&amp;self) -&gt; (&amp;T)?</code></h3>

Returns a reference to a largest element without removing it, or `.None` when the heap is empty.
See [std-collections.heap.peek-ref](spec/std/collections.md#r-std-collections.heap.peek-ref).

<h3 id="Heap.to_sorted_list"><code>pub fn to_sorted_list(&amp;self) -&gt; List[T]</code></h3>

Returns a new list of every element in ascending order by `Ord`, and leaves the heap unchanged.
See [std-collections.heap.sorted-clone](spec/std/collections.md#r-std-collections.heap.sorted-clone).

<h3 id="Heap.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element, keeping the storage.
See [std-collections.heap.clear](spec/std/collections.md#r-std-collections.heap.clear).

<h3 id="Heap.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds each element of `other`, in O(added * log(len)) or O(len)
comparisons, whichever is fewer.
See [std-collections.heap.extend](spec/std/collections.md#r-std-collections.heap.extend).

<h3 id="Heap.append"><code>pub fn append(&amp;mut self, other: &amp;mut Heap[T]) -&gt; void</code></h3>

Moves every element of `other` into this heap, leaving `other` empty;
the smaller heap's elements are the ones added.
See [std-collections.heap.append](spec/std/collections.md#r-std-collections.heap.append).

<h3 id="Heap.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements for which `keep` is true and removes the rest;
`keep` runs once per element, in an unspecified order.
See [std-collections.heap.retain](spec/std/collections.md#r-std-collections.heap.retain).

<h3 id="Heap.drain"><code>pub fn drain(&amp;mut self) -&gt; HeapDrain[T]</code></h3>

Removes every element and returns a cursor over them, in an
unspecified order; the heap keeps its capacity.
See [std-collections.heap.drain](spec/std/collections.md#r-std-collections.heap.drain).

<h3 id="Heap.into_list"><code>pub fn into_list(self) -&gt; List[T]</code></h3>

Returns the heap's elements as a list, in an unspecified order.
See [std-collections.heap.into-list](spec/std/collections.md#r-std-collections.heap.into-list).

<h3 id="Heap.iter"><code>pub fn iter['a](&amp;'a self) -&gt; SpanIter[T, 'a]</code></h3>

Borrows every element in deterministic storage order, without removing it.
See [std-collections.heap.iter.borrowed](spec/std/collections.md#r-std-collections.heap.iter.borrowed).

<a id="HeapDrain"></a>
## `HeapDrain`

```hd
pub struct HeapDrain[T]:
    # private fields omitted
```

The cursor `Heap.drain` returns: the removed elements, in an unspecified order.
See [std-collections.heap.drain](spec/std/collections.md#r-std-collections.heap.drain).

`impl HeapDrain`

<h3 id="HeapDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.collections.heap](spec/std/collections.md)
