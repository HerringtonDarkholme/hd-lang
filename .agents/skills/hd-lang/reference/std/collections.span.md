# Module `std.collections.span`

Views of a list's elements that copy nothing.

std.collections.span.Span  pub struct Span[T, 'a]  A read-only view of part of a list, without copying it.
std.collections.span.SpanMut  pub struct SpanMut[T, 'a]  A view of part of a list that can change its elements, without copying.
std.collections.span.SpanIter  pub struct SpanIter[T, 'a]  The cursor of a span's `std.collections.span.Span.iter`: the span's elements in order, each borrowed from its list.
std.collections.span.list_span  pub fn list_span[T, 'a](items: &'a List[T]) -> Span[T, 'a]  Makes a read-only `std.collections.span.Span` of a whole list; `List.span` calls it, so call that instead.
std.collections.span.list_span_mut  pub fn list_span_mut[T, 'a](items: &'a mut List[T]) -> SpanMut[T, 'a]  Makes a mutable `std.collections.span.SpanMut` of a whole list; `List.span_mut` calls it, so call that instead.
