# Module `std.collections.span`

`Span` and `SpanMut`, live views of a list's elements.

## Structs

- [`Span`](#Span): A read-only live view of a list.
- [`SpanMut`](#SpanMut): A mutable live view of a list.
- [`SpanIter`](#SpanIter): The cursor of a span's `iter`: the span's elements in order, each borrowed from its list.

## Functions

- [`list_span`](#list_span)
- [`list_span_mut`](#list_span_mut)

<a id="Span"></a>
## `Span`

```hd
pub struct Span[T, 'a]:
    # private fields omitted
```

A read-only live view of a list. It borrows the list, so it cannot outlive it.
See [std-collections.span.type](../../../spec/std/collections.md#r-std-collections.span.type).

<a id="Span.len"></a>
### `Span.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the span.
See [std-collections.span.len](../../../spec/std/collections.md#r-std-collections.span.len).

<a id="Span.get"></a>
### `Span.get`

```hd
pub fn get(self, index: usize) -> (&'a T)?
```

Returns the element at `index` by reference, or `.None` when the index is out of range.
See [std-collections.span.get](../../../spec/std/collections.md#r-std-collections.span.get).

<a id="Span.iter"></a>
### `Span.iter`

```hd
pub fn iter(self) -> SpanIter[T, 'a]
```

Returns a cursor that yields the span's elements by reference, in order.
See [std-collections.span.iter](../../../spec/std/collections.md#r-std-collections.span.iter).

<a id="Span.slice"></a>
### `Span.slice`

```hd
pub fn slice(self, range: Range[usize]) -> Span[T, 'a]
```

Returns the part of this span selected by `range`, without copying elements.
See [std-collections.span.slice](../../../spec/std/collections.md#r-std-collections.span.slice).

<a id="Span.index_of_span"></a>
### `Span.index_of_span`

```hd
pub fn index_of_span['b](&self, needle: Span[T, 'b]) -> usize?
```

Returns the offset of the first occurrence of `needle` in the span, or `.None`. An empty needle is at 0.
See [std-collections.span.index-of-span](../../../spec/std/collections.md#r-std-collections.span.index-of-span).

<a id="SpanMut"></a>
## `SpanMut`

```hd
pub struct SpanMut[T, 'a]:
    # private fields omitted
```

A mutable live view of a list. It borrows the list exclusively, so it cannot outlive it.
See [std-collections.span-mut.type](../../../spec/std/collections.md#r-std-collections.span-mut.type).

<a id="SpanMut.len"></a>
### `SpanMut.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the span.
See [std-collections.span-mut.len](../../../spec/std/collections.md#r-std-collections.span-mut.len).

<a id="SpanMut.get"></a>
### `SpanMut.get`

```hd
pub fn get['b](&'b self, index: usize) -> (&'b T)?
```

Returns a shared reference to the indexed element, or `.None` outside the span.
See [std-collections.span-mut.get](../../../spec/std/collections.md#r-std-collections.span-mut.get).

<a id="SpanMut.get_mut"></a>
### `SpanMut.get_mut`

```hd
pub fn get_mut['b](&'b mut self, index: usize) -> (&'b mut T)?
```

Returns a mutable reference to the indexed element, or `.None` outside the span.
See [std-collections.span-mut.get-mut](../../../spec/std/collections.md#r-std-collections.span-mut.get-mut).

<a id="SpanMut.slice_mut"></a>
### `SpanMut.slice_mut`

```hd
pub fn slice_mut['b](&'b mut self, range: Range[usize]) -> SpanMut[T, 'b]
```

Returns the part of this span selected by `range`, without copying elements.
See [std-collections.span-mut.slice](../../../spec/std/collections.md#r-std-collections.span-mut.slice).

<a id="SpanMut.swap"></a>
### `SpanMut.swap`

```hd
pub fn swap(&mut self, left: usize, right: usize) -> void
```

Exchanges the elements at `left` and `right`.
See [std-collections.span-mut.swap](../../../spec/std/collections.md#r-std-collections.span-mut.swap).

<a id="SpanMut.fill"></a>
### `SpanMut.fill`

```hd
pub fn fill(&mut self, value: T) -> void
```

Replaces every element in the span with `value`.
See [std-collections.span-mut.fill.clone-elements](../../../spec/std/collections.md#r-std-collections.span-mut.fill.clone-elements).

<a id="SpanIter"></a>
## `SpanIter`

```hd
pub struct SpanIter[T, 'a]:
    # private fields omitted
```

The cursor of a span's `iter`: the span's elements in order, each borrowed from its list.
See [std-collections.span.cursor](../../../spec/std/collections.md#r-std-collections.span.cursor).

<a id="SpanIter.rev"></a>
### `SpanIter.rev`

```hd
pub fn rev(self) -> Rev[Self, (&'a T)]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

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
