# Module `std.collections.deque`

`Deque`, a double-ended queue in a ring buffer.

<a id="Deque"></a>
## `Deque`

```hd
pub struct Deque[T]:
    # private fields omitted
```

A double-ended queue: pushes and pops at both ends, in amortized constant time.
See [std-collections.deque.collect-surface](spec/std/collections.md#r-std-collections.deque.collect-surface).

`impl Deque`

<h3 id="Deque.new"><code>pub fn new() -&gt; Deque[T]</code></h3>

Returns an empty deque.
See [std-collections.deque.order](spec/std/collections.md#r-std-collections.deque.order).

<h3 id="Deque.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Deque[T]</code></h3>

Returns an empty deque with room for at least `capacity` elements.
See [std-collections.deque.with-capacity](spec/std/collections.md#r-std-collections.deque.with-capacity).

<h3 id="Deque.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for `additional` elements without changing their order.
See [std-collections.deque.reserve](spec/std/collections.md#r-std-collections.deque.reserve).

<h3 id="Deque.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements this ring can hold before growing.
See [std-collections.deque.capacity](spec/std/collections.md#r-std-collections.deque.capacity).

<h3 id="Deque.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements.
See [std-collections.deque.len](spec/std/collections.md#r-std-collections.deque.len).

<h3 id="Deque.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the deque has no elements.
See [std-collections.deque.len](spec/std/collections.md#r-std-collections.deque.len).

<h3 id="Deque.iter"><code>pub fn iter['a](&amp;'a self) -&gt; DequeBorrowIter[T, 'a]</code></h3>

Borrows the elements from front to back without removing them.
See [std-collections.deque.iter.borrow](spec/std/collections.md#r-std-collections.deque.iter.borrow).

<h3 id="Deque.push_back"><code>pub fn push_back(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` after the back.
See [std-collections.deque.push](spec/std/collections.md#r-std-collections.deque.push).

<h3 id="Deque.push_front"><code>pub fn push_front(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` before the front.
See [std-collections.deque.push](spec/std/collections.md#r-std-collections.deque.push).

<h3 id="Deque.pop_front"><code>pub fn pop_front(&amp;mut self) -&gt; T?</code></h3>

Removes the front element and returns it in `.Some`, or `.None` when the deque is empty.
See [std-collections.deque.pop](spec/std/collections.md#r-std-collections.deque.pop).

<h3 id="Deque.pop_back"><code>pub fn pop_back(&amp;mut self) -&gt; T?</code></h3>

Removes the back element and returns it in `.Some`, or `.None` when the deque is empty.
See [std-collections.deque.pop](spec/std/collections.md#r-std-collections.deque.pop).

<h3 id="Deque.front"><code>pub fn front(&amp;self) -&gt; T?</code></h3>

Returns a copy of the front element without removing it, or `.None` when the deque is empty.
See [std-collections.deque.ends-copy.clone-elements](spec/std/collections.md#r-std-collections.deque.ends-copy.clone-elements).

<h3 id="Deque.back"><code>pub fn back(&amp;self) -&gt; T?</code></h3>

Returns a copy of the back element without removing it, or `.None` when the deque is empty.
See [std-collections.deque.ends-copy.clone-elements](spec/std/collections.md#r-std-collections.deque.ends-copy.clone-elements).

<h3 id="Deque.get"><code>pub fn get(&amp;self, index: usize) -&gt; T?</code></h3>

Returns a copy of the element `index` places from the front in `.Some`, so `get(0)` is the front. An `index` that is not less than `len` gives `.None`.
See [std-collections.deque.get-copy.clone-elements](spec/std/collections.md#r-std-collections.deque.get-copy.clone-elements).

<h3 id="Deque.resize"><code>pub fn resize(&amp;mut self, len: usize, value: T) -&gt; void</code></h3>

Changes the length to `len`: removes the elements after the first
`len`, or adds copies of `value` after the back.
See [std-collections.deque.resize.clone-elements](spec/std/collections.md#r-std-collections.deque.resize.clone-elements).

<h3 id="Deque.insert"><code>pub fn insert(&amp;mut self, index: usize, value: T) -&gt; void</code></h3>

Inserts `value` at `index`, so `get(index)` gives it, moving the
elements before it or those from it on, whichever are fewer, one
place. `index == len()` adds it after the back; a greater `index`
panics with `index-out-of-bounds`.
See [std-collections.deque.insert](spec/std/collections.md#r-std-collections.deque.insert).

<h3 id="Deque.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; T?</code></h3>

Removes the element at `index` and returns it in `.Some`, moving
the elements before it or after it, whichever are fewer, one place;
an `index` that is not less than `len` gives `.None` and changes nothing.
See [std-collections.deque.remove](spec/std/collections.md#r-std-collections.deque.remove).

<h3 id="Deque.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element, keeping the storage.
See [std-collections.deque.clear](spec/std/collections.md#r-std-collections.deque.clear).

<h3 id="Deque.truncate"><code>pub fn truncate(&amp;mut self, len: usize) -&gt; void</code></h3>

Removes the elements after the first `len`; a `len` that is not less
than `len()` changes nothing.
See [std-collections.deque.truncate](spec/std/collections.md#r-std-collections.deque.truncate).

<h3 id="Deque.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds each element of `other` after the back, in iteration order.
See [std-collections.deque.extend](spec/std/collections.md#r-std-collections.deque.extend).

<h3 id="Deque.append"><code>pub fn append(&amp;mut self, other: &amp;mut Deque[T]) -&gt; void</code></h3>

Moves every element of `other` after the back, front first, leaving
`other` empty.
See [std-collections.deque.append](spec/std/collections.md#r-std-collections.deque.append).

<h3 id="Deque.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; Deque[T]</code></h3>

Moves the elements from `at` on into a new deque, front first, and
keeps the first `at`; an `at` greater than `len` panics with
`index-out-of-bounds`.
See [std-collections.deque.split-off](spec/std/collections.md#r-std-collections.deque.split-off).

<h3 id="Deque.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements for which `keep` is true, front to back, and
removes the rest; `keep` runs once per element, from the front.
See [std-collections.deque.retain](spec/std/collections.md#r-std-collections.deque.retain).

<h3 id="Deque.swap"><code>pub fn swap(&amp;mut self, a: usize, b: usize) -&gt; void</code></h3>

Exchanges the elements at `a` and `b`; either index out of range
panics with `index-out-of-bounds`.
See [std-collections.deque.swap](spec/std/collections.md#r-std-collections.deque.swap).

<h3 id="Deque.drain"><code>pub fn drain(&amp;mut self, range: Range[usize]) -&gt; DequeDrain[T]</code></h3>

Removes the elements in `range` and returns a cursor over them,
front first. They are removed at the call, whether or not the cursor
runs; a range that does not fit panics with `index-out-of-bounds`.
See [std-collections.deque.drain](spec/std/collections.md#r-std-collections.deque.drain).

<h3 id="Deque.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

True exactly when the deque has an element equal to `value`.
See [std-collections.deque.contains](spec/std/collections.md#r-std-collections.deque.contains).

<a id="DequeDrain"></a>
## `DequeDrain`

```hd
pub struct DequeDrain[T]:
    # private fields omitted
```

The cursor `Deque.drain` returns: the removed elements, front first.
See [std-collections.deque.drain](spec/std/collections.md#r-std-collections.deque.drain).

`impl DequeDrain`

<h3 id="DequeDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="DequeIter"></a>
## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `into_iter`: its elements front to back.
See [std-collections.deque.iter](spec/std/collections.md#r-std-collections.deque.iter).

`impl DequeIter`

<h3 id="DequeIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="DequeBorrowIter"></a>
## `DequeBorrowIter`

```hd
pub struct DequeBorrowIter[T, 'a]:
    # private fields omitted
```

A cursor borrowing a deque's elements from front to back.
See [std-collections.deque.iter.borrow](spec/std/collections.md#r-std-collections.deque.iter.borrow).

`impl DequeBorrowIter`

<h3 id="DequeBorrowIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, &amp;'a T]</code></h3>

Reverses the remaining borrowed elements without buffering them.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.collections.deque](spec/std/collections.md)
