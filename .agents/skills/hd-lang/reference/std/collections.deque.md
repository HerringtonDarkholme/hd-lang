# Module `std.collections.deque`

`Deque`, a double-ended queue in a ring buffer.

<a id="Deque"></a>
## `Deque`

```hd
pub struct Deque[T]:
    # private fields omitted
```

A double-ended queue: pushes and pops at both ends, in amortized constant time.

`impl Deque`

<h3 id="Deque.new"><code>pub fn new() -&gt; Deque[T]</code></h3>

Returns an empty deque.

<h3 id="Deque.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Deque[T]</code></h3>

Returns an empty deque with room for at least `capacity` elements.

<h3 id="Deque.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for `additional` elements without changing their order.

<h3 id="Deque.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of elements this ring can hold before growing.

<h3 id="Deque.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements.

<h3 id="Deque.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the deque has no elements.

<h3 id="Deque.iter"><code>pub fn iter['a](&amp;'a self) -&gt; DequeBorrowIter[T, 'a]</code></h3>

Borrows the elements from front to back without removing them.

<h3 id="Deque.push_back"><code>pub fn push_back(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` after the back.

<h3 id="Deque.push_front"><code>pub fn push_front(&amp;mut self, value: T) -&gt; void</code></h3>

Adds `value` before the front.

<h3 id="Deque.pop_front"><code>pub fn pop_front(&amp;mut self) -&gt; T?</code></h3>

Removes the front element and returns it in `.Some`, or `.None` when the deque is empty.

<h3 id="Deque.pop_back"><code>pub fn pop_back(&amp;mut self) -&gt; T?</code></h3>

Removes the back element and returns it in `.Some`, or `.None` when the deque is empty.

<h3 id="Deque.front"><code>pub fn front(&amp;self) -&gt; T?</code></h3>

Returns a copy of the front element without removing it, or `.None` when the deque is empty.

<h3 id="Deque.back"><code>pub fn back(&amp;self) -&gt; T?</code></h3>

Returns a copy of the back element without removing it, or `.None` when the deque is empty.

<h3 id="Deque.get"><code>pub fn get(&amp;self, index: usize) -&gt; T?</code></h3>

Returns a copy of the element `index` places from the front in `.Some`, so `get(0)` is the front. An `index` that is not less than `len` gives `.None`.

<h3 id="Deque.resize"><code>pub fn resize(&amp;mut self, len: usize, value: T) -&gt; void</code></h3>

Changes the length to `len`: removes the elements after the first
`len`, or adds copies of `value` after the back.

<h3 id="Deque.insert"><code>pub fn insert(&amp;mut self, index: usize, value: T) -&gt; void</code></h3>

Inserts `value` at `index`, so `get(index)` gives it, moving the
elements before it or those from it on, whichever are fewer, one
place. `index == len()` adds it after the back; a greater `index`
panics with `index-out-of-bounds`.

<h3 id="Deque.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; T?</code></h3>

Removes the element at `index` and returns it in `.Some`, moving
the elements before it or after it, whichever are fewer, one place;
an `index` that is not less than `len` gives `.None` and changes nothing.

<h3 id="Deque.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every element, keeping the storage.

<h3 id="Deque.truncate"><code>pub fn truncate(&amp;mut self, len: usize) -&gt; void</code></h3>

Removes the elements after the first `len`; a `len` that is not less
than `len()` changes nothing.

<h3 id="Deque.extend"><code>pub fn extend[I &lt; Iterable[T]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds each element of `other` after the back, in iteration order.

<h3 id="Deque.append"><code>pub fn append(&amp;mut self, other: &amp;mut Deque[T]) -&gt; void</code></h3>

Moves every element of `other` after the back, front first, leaving
`other` empty.

<h3 id="Deque.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; Deque[T]</code></h3>

Moves the elements from `at` on into a new deque, front first, and
keeps the first `at`; an `at` greater than `len` panics with
`index-out-of-bounds`.

<h3 id="Deque.retain"><code>pub fn retain[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the elements for which `keep` is true, front to back, and
removes the rest; `keep` runs once per element, from the front.

<h3 id="Deque.swap"><code>pub fn swap(&amp;mut self, a: usize, b: usize) -&gt; void</code></h3>

Exchanges the elements at `a` and `b`; either index out of range
panics with `index-out-of-bounds`.

<h3 id="Deque.drain"><code>pub fn drain(&amp;mut self, range: Range[usize]) -&gt; DequeDrain[T]</code></h3>

Removes the elements in `range` and returns a cursor over them,
front first. They are removed at the call, whether or not the cursor
runs; a range that does not fit panics with `index-out-of-bounds`.

<h3 id="Deque.contains"><code>pub fn contains(&amp;self, value: &amp;T) -&gt; bool</code></h3>

True exactly when the deque has an element equal to `value`.

<a id="DequeDrain"></a>
## `DequeDrain`

```hd
pub struct DequeDrain[T]:
    # private fields omitted
```

The cursor `Deque.drain` returns: the removed elements, front first.

`impl DequeDrain`

<h3 id="DequeDrain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="DequeIter"></a>
## `DequeIter`

```hd
pub struct DequeIter[T]:
    # private fields omitted
```

The cursor of a deque's `into_iter`: its elements front to back.

`impl DequeIter`

<h3 id="DequeIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="DequeBorrowIter"></a>
## `DequeBorrowIter`

```hd
pub struct DequeBorrowIter[T, 'a]:
    # private fields omitted
```

A cursor borrowing a deque's elements from front to back.

`impl DequeBorrowIter`

<h3 id="DequeBorrowIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, &amp;'a T]</code></h3>

Reverses the remaining borrowed elements without buffering them.

Reference: [std.collections.deque](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
