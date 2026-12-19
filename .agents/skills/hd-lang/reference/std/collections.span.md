# Module `std.collections.span`

Views of a list's elements that copy nothing.

A [`Span`] reads part of a list and a [`SpanMut`] changes it in place. They come
from `List.span`, `List.span_mut`, `List.chunks` and `List.windows`. Use a
span to hand a function a piece of a list without allocating a new list.
While a span exists, its list cannot be changed or dropped.

Most code gets a [`Span`] from `List.span` and reads it with [`Span.get`] and
[`Span.iter`]. Use [`SpanMut`] to change the elements in place.

## Examples

```hd
let mut xs = [1, 2, 3, 4, 5]
whole := xs.span()
assert_equal(whole.slice(1..4).len(), 3)

let mut edit = xs.span_mut()
edit.fill(0)
assert_equal(&xs, &[0, 0, 0, 0, 0])
```

<a id="Span"></a>
## `Span`

```hd
pub struct Span[T, 'a]:
    # private fields omitted
```

A read-only view of part of a list, without copying it.

Get one with `List.span`, `List.chunks` or `List.windows`, or narrow one
with [`Span.slice`]. A span borrows its list, so the list cannot change or go away
while the span is in use. Use it to give a function a piece of a list
without allocating.

### Examples

```hd
xs := [10, 20, 30, 40]
view := xs.span().slice(1..3)
assert_equal(view.len(), 2)
assert_equal(view[0], 20)
assert_equal(view.get(5).is_none(), true)
```

`impl[T, 'a] Span[T, 'a]`

<h3 id="Span.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements in the span.

<h3 id="Span.get"><code>pub fn get(self, index: usize) -&gt; (&amp;'a T)?</code></h3>

Returns a reference to the element at `index`, or `.None` when it is out of range.

<h3 id="Span.iter"><code>pub fn iter(self) -&gt; SpanIter[T, 'a]</code></h3>

Iterates over references to the elements, in order.

#### Examples

```hd
xs := [1, 2, 3]
total := xs.span().iter().map(fn(x): *x).sum()
assert_equal(total, 6)
```

<h3 id="Span.slice"><code>pub fn slice(self, range: Range[usize]) -&gt; Span[T, 'a]</code></h3>

Returns the part of this span inside `range`, without copying.

#### Panics

A range that does not fit panics.

#### Examples

```hd
xs := [1, 2, 3, 4]
assert_equal(xs.span().slice(2..4).len(), 2)
```

`impl[T < Eq, 'a] Span[T, 'a]`

<h3 id="Span.index_of_span"><code>pub fn index_of_span['b](&amp;self, needle: Span[T, 'b]) -&gt; usize?</code></h3>

Returns the index where `needle` first occurs inside this span, or
`.None`.

An empty `needle` is found at 0.

#### Examples

```hd
xs := [1, 2, 3, 2, 3]
needle := [2, 3]
assert_equal(xs.span().index_of_span(needle.span()), .Some(1))
```

<a id="SpanMut"></a>
## `SpanMut`

```hd
pub struct SpanMut[T, 'a]:
    # private fields omitted
```

A view of part of a list that can change its elements, without copying.

Get one with `List.span_mut`. It borrows the list exclusively, so nothing
else can use the list while it is alive. Use it to let a function edit a
piece of a list in place.

### Examples

```hd
let mut xs = [1, 2, 3, 4]
let mut view = xs.span_mut()
view[0] = 10
view.swap(1, 3)
assert_equal(&xs, &[10, 4, 3, 2])
```

`impl[T, 'a] SpanMut[T, 'a]`

<h3 id="SpanMut.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of elements in the span.

<h3 id="SpanMut.get"><code>pub fn get['b](&amp;'b self, index: usize) -&gt; (&amp;'b T)?</code></h3>

Returns a reference to the element at `index`, or `.None` outside the span.

<h3 id="SpanMut.get_mut"><code>pub fn get_mut['b](&amp;'b mut self, index: usize) -&gt; (&amp;'b mut T)?</code></h3>

Returns a mutable reference to the element at `index`, or `.None` outside the span.

<h3 id="SpanMut.slice_mut"><code>pub fn slice_mut['b](&amp;'b mut self, range: Range[usize]) -&gt; SpanMut[T, 'b]</code></h3>

Returns the part of this span inside `range` as a mutable view, without
copying.

#### Panics

A range that does not fit panics.

<h3 id="SpanMut.swap"><code>pub fn swap(&amp;mut self, left: usize, right: usize) -&gt; void</code></h3>

Exchanges the elements at two positions of the span.

#### Panics

A position outside the span panics.

`impl[T < Clone, 'a] SpanMut[T, 'a]`

<h3 id="SpanMut.fill"><code>pub fn fill(&amp;mut self, value: T) -&gt; void</code></h3>

Replaces every element of the span with a copy of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
let mut view = xs.span_mut()
view.fill(0)
assert_equal(&xs, &[0, 0, 0])
```

<a id="SpanIter"></a>
## `SpanIter`

```hd
pub struct SpanIter[T, 'a]:
    # private fields omitted
```

The cursor of a span's [`Span.iter`]: the span's elements in order, each borrowed from its list.

`impl[T, 'a] SpanIter[T, 'a]`

<h3 id="SpanIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, (&amp;'a T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="list_span"></a>
## `list_span`

```hd
pub fn list_span[T, 'a](items: &'a List[T]) -> Span[T, 'a]
```

Makes a read-only [`Span`] of a whole list; `List.span` calls it, so call that instead.

<a id="list_span_mut"></a>
## `list_span_mut`

```hd
pub fn list_span_mut[T, 'a](items: &'a mut List[T]) -> SpanMut[T, 'a]
```

Makes a mutable [`SpanMut`] of a whole list; `List.span_mut` calls it, so call that instead.

Reference: [std.collections.span](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
