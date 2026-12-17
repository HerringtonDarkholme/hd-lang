# Module `std.collections.span`

`Span` and `SpanMut`, live views of a list's elements.

<a id="Span"></a>
## `Span`

```hd
pub struct Span[T, 'a]:
    # private fields omitted
```

A read-only live view of a list. It borrows the list, so it cannot outlive it.
See [std-collections.span.type](spec/std/collections.md#r-std-collections.span.type).

`impl Span`

<h3 id="Span.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements in the span.
See [std-collections.span.len](spec/std/collections.md#r-std-collections.span.len).

<h3 id="Span.get"><code>pub fn get(self, index: usize) -&gt; (&amp;'a T)?</code></h3>

Returns the element at `index` by reference, or `.None` when the index is out of range.
See [std-collections.span.get](spec/std/collections.md#r-std-collections.span.get).

<h3 id="Span.iter"><code>pub fn iter(self) -&gt; SpanIter[T, 'a]</code></h3>

Returns a cursor that yields the span's elements by reference, in order.
See [std-collections.span.iter](spec/std/collections.md#r-std-collections.span.iter).

<h3 id="Span.slice"><code>pub fn slice(self, range: Range[usize]) -&gt; Span[T, 'a]</code></h3>

Returns the part of this span selected by `range`, without copying elements.
See [std-collections.span.slice](spec/std/collections.md#r-std-collections.span.slice).

<h3 id="Span.index_of_span"><code>pub fn index_of_span['b](&amp;self, needle: Span[T, 'b]) -&gt; usize?</code></h3>

Returns the offset of the first occurrence of `needle` in the span, or `.None`. An empty needle is at 0.
See [std-collections.span.index-of-span](spec/std/collections.md#r-std-collections.span.index-of-span).

<a id="SpanMut"></a>
## `SpanMut`

```hd
pub struct SpanMut[T, 'a]:
    # private fields omitted
```

A mutable live view of a list. It borrows the list exclusively, so it cannot outlive it.
See [std-collections.span-mut.type](spec/std/collections.md#r-std-collections.span-mut.type).

`impl SpanMut`

<h3 id="SpanMut.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements in the span.
See [std-collections.span-mut.len](spec/std/collections.md#r-std-collections.span-mut.len).

<h3 id="SpanMut.get"><code>pub fn get['b](&amp;'b self, index: usize) -&gt; (&amp;'b T)?</code></h3>

Returns a shared reference to the indexed element, or `.None` outside the span.
See [std-collections.span-mut.get](spec/std/collections.md#r-std-collections.span-mut.get).

<h3 id="SpanMut.get_mut"><code>pub fn get_mut['b](&amp;'b mut self, index: usize) -&gt; (&amp;'b mut T)?</code></h3>

Returns a mutable reference to the indexed element, or `.None` outside the span.
See [std-collections.span-mut.get-mut](spec/std/collections.md#r-std-collections.span-mut.get-mut).

<h3 id="SpanMut.slice_mut"><code>pub fn slice_mut['b](&amp;'b mut self, range: Range[usize]) -&gt; SpanMut[T, 'b]</code></h3>

Returns the part of this span selected by `range`, without copying elements.
See [std-collections.span-mut.slice](spec/std/collections.md#r-std-collections.span-mut.slice).

<h3 id="SpanMut.swap"><code>pub fn swap(&amp;mut self, left: usize, right: usize) -&gt; void</code></h3>

Exchanges the elements at `left` and `right`.
See [std-collections.span-mut.swap](spec/std/collections.md#r-std-collections.span-mut.swap).

<h3 id="SpanMut.fill"><code>pub fn fill(&amp;mut self, value: T) -&gt; void</code></h3>

Replaces every element in the span with `value`.
See [std-collections.span-mut.fill.clone-elements](spec/std/collections.md#r-std-collections.span-mut.fill.clone-elements).

<a id="SpanIter"></a>
## `SpanIter`

```hd
pub struct SpanIter[T, 'a]:
    # private fields omitted
```

The cursor of a span's `iter`: the span's elements in order, each borrowed from its list.
See [std-collections.span.cursor](spec/std/collections.md#r-std-collections.span.cursor).

`impl SpanIter`

<h3 id="SpanIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, (&amp;'a T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="list_span"></a>
## `list_span`

```hd
pub fn list_span[T, 'a](items: &'a List[T]) -> Span[T, 'a]
```

<a id="list_span_mut"></a>
## `list_span_mut`

```hd
pub fn list_span_mut[T, 'a](items: &'a mut List[T]) -> SpanMut[T, 'a]
```

Reference: [std.collections.span](spec/std/collections.md)
