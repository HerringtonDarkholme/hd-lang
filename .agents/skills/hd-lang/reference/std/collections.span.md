# Module `std.collections.span`

Views of a list's elements that copy nothing.

A `std.collections.span.Span` reads part of a list and a `std.collections.span.SpanMut` changes it in place. They come
from `List.span`, `List.span_mut`, `List.chunks` and `List.windows`. Use a
span to hand a function a piece of a list without allocating a new list.
While a span exists, its list cannot be changed or dropped.

Most code gets a `std.collections.span.Span` from `List.span` and reads it with `std.collections.span.Span.get` and
`std.collections.span.Span.iter`. Use `std.collections.span.SpanMut` to change the elements in place.

## Examples

```hd
let mut xs = [1, 2, 3, 4, 5]
whole := xs.span()
assert_equal(whole.slice(1..4).len(), 3)

let mut edit = xs.span_mut()
edit.fill(0)
assert_equal(&xs, &[0, 0, 0, 0, 0])
```

## `Span`

```hd
pub struct Span[T, 'a]:
    # private fields omitted
```

A read-only view of part of a list, without copying it.

Get one with `List.span`, `List.chunks` or `List.windows`, or narrow one
with `std.collections.span.Span.slice`. A span borrows its list, so the list cannot change or go away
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

### `Span.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the span.

### `Span.get`

```hd
pub fn get(self, index: usize) -> (&'a T)?
```

Returns a reference to the element at `index`, or `.None` when it is out of range.

### `Span.iter`

```hd
pub fn iter(self) -> SpanIter[T, 'a]
```

Iterates over references to the elements, in order.

#### Examples

```hd
xs := [1, 2, 3]
total := xs.span().iter().map(fn(x): *x).sum()
assert_equal(total, 6)
```

### `Span.slice`

```hd
pub fn slice(self, range: Range[usize]) -> Span[T, 'a]
```

Returns the part of this span inside `range`, without copying.

#### Panics

A range that does not fit panics.

#### Examples

```hd
xs := [1, 2, 3, 4]
assert_equal(xs.span().slice(2..4).len(), 2)
```

`impl[T < Eq, 'a] Span[T, 'a]`

### `Span.index_of_span`

```hd
pub fn index_of_span['b](&self, needle: Span[T, 'b]) -> usize?
```

Returns the index where `needle` first occurs inside this span, or
`.None`.

An empty `needle` is found at 0.

#### Examples

```hd
xs := [1, 2, 3, 2, 3]
needle := [2, 3]
assert_equal(xs.span().index_of_span(needle.span()), .Some(1))
```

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

### `SpanMut.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the span.

### `SpanMut.get`

```hd
pub fn get['b](&'b self, index: usize) -> (&'b T)?
```

Returns a reference to the element at `index`, or `.None` outside the span.

### `SpanMut.get_mut`

```hd
pub fn get_mut['b](&'b mut self, index: usize) -> (&'b mut T)?
```

Returns a mutable reference to the element at `index`, or `.None` outside the span.

### `SpanMut.slice_mut`

```hd
pub fn slice_mut['b](&'b mut self, range: Range[usize]) -> SpanMut[T, 'b]
```

Returns the part of this span inside `range` as a mutable view, without
copying.

#### Panics

A range that does not fit panics.

### `SpanMut.swap`

```hd
pub fn swap(&mut self, left: usize, right: usize) -> void
```

Exchanges the elements at two positions of the span.

#### Panics

A position outside the span panics.

`impl[T < Clone, 'a] SpanMut[T, 'a]`

### `SpanMut.fill`

```hd
pub fn fill(&mut self, value: T) -> void
```

Replaces every element of the span with a copy of `value`.

#### Examples

```hd
let mut xs = [1, 2, 3]
let mut view = xs.span_mut()
view.fill(0)
assert_equal(&xs, &[0, 0, 0])
```

## `SpanIter`

```hd
pub struct SpanIter[T, 'a]:
    # private fields omitted
```

The cursor of a span's `std.collections.span.Span.iter`: the span's elements in order, each borrowed from its list.

## `list_span`

```hd
pub fn list_span[T, 'a](items: &'a List[T]) -> Span[T, 'a]
```

Makes a read-only `std.collections.span.Span` of a whole list; `List.span` calls it, so call that instead.

## `list_span_mut`

```hd
pub fn list_span_mut[T, 'a](items: &'a mut List[T]) -> SpanMut[T, 'a]
```

Makes a mutable `std.collections.span.SpanMut` of a whole list; `List.span_mut` calls it, so call that instead.
