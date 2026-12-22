# Module `std.collections`

The collection types: `std.collections.List`, `std.collections.Map`, `std.collections.Set`, `std.collections.Deque`, `std.collections.Heap`, and the views `std.collections.Span` and `std.collections.SpanMut`.

std.collections.List  pub struct List[T]  An ordered, growable list of `T` values.
std.collections.ListIter  pub struct ListIter[T, 'a]  A cursor that borrows a `std.collections.List` and yields its elements by reference.
std.collections.ListIterMut  pub struct ListIterMut[T, 'a]  A cursor that borrows a `std.collections.List` mutably and yields a writable reference to each element.
std.collections.ListDrain  pub struct ListDrain[T, 'a]  A borrowing cursor that moves a list range out and restores the remaining tail on drop.
std.collections.ListIntoIter  pub struct ListIntoIter[T]  The consuming cursor of a `std.collections.List`; it moves the elements out in order.
std.collections.counts  pub fn counts[T < Copy & Eq & Hash](items: List[T]) -> Map[T, usize]  Counts how often each distinct item occurs and returns a map from item to count.
std.collections.list_extend_run  pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void  Moves the run's items in at the end of `items` with one reservation and one copy.
std.collections.Map  pub struct Map[K < Eq & Hash, V]  A table from keys to values, with at most one value per key.
std.collections.MapIter  pub struct MapIter[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.Map` and yields its keys and value references.
std.collections.MapIterMut  pub struct MapIterMut[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.Map` mutably and yields its keys and writable value references.
std.collections.MapKeys  pub struct MapKeys[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.Map` and yields its keys.
std.collections.MapValues  pub struct MapValues[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.Map` and yields references to its values.
std.collections.MapDrain  pub struct MapDrain[K < Eq & Hash, V, 'a]  A borrowing cursor that moves all entries out and drops any unvisited entries.
std.collections.MapIntoIter  pub struct MapIntoIter[K < Eq & Hash, V]  The consuming cursor of a `std.collections.Map`; it moves each key and value out.
std.collections.Span  pub struct Span[T, 'a]  A read-only view of part of a list, without copying it.
std.collections.SpanMut  pub struct SpanMut[T, 'a]  A view of part of a list that can change its elements, without copying.
std.collections.SpanIter  pub struct SpanIter[T, 'a]  The cursor of a span's `std.collections.Span.iter`: the span's elements in order, each borrowed from its list.
std.collections.Deque  pub struct Deque[T]  A queue you can add to and take from at both ends.
std.collections.DequeBorrowIter  pub struct DequeBorrowIter[T, 'a]  A cursor borrowing a deque's elements from front to back.
std.collections.DequeDrain  pub struct DequeDrain[T]  The cursor `std.collections.Deque.drain` returns: the removed elements, front first.
std.collections.DequeIter  pub struct DequeIter[T]  The cursor of a deque's `into_iter`: its elements front to back.
std.collections.Set  pub struct Set[T < Eq & Hash]  A collection of distinct values, kept in the order they were first added.
std.collections.SetIter  pub struct SetIter[T < Eq & Hash, 'a]  The cursor of a borrowed set: its elements in the set's order.
std.collections.SetIntoIter  pub struct SetIntoIter[T < Eq & Hash]  The consuming cursor of a set: its elements in the set's order.
std.collections.Union  pub struct Union[T < Eq & Hash, 'a]  The lazy union of two borrowed sets.
std.collections.Intersection  pub struct Intersection[T < Eq & Hash, 'a]  The lazy intersection of two borrowed sets.
std.collections.Difference  pub struct Difference[T < Eq & Hash, 'a]  The lazy difference of two borrowed sets.
std.collections.SymmetricDifference  pub struct SymmetricDifference[T < Eq & Hash, 'a]  The lazy symmetric difference of two borrowed sets.
std.collections.SetDrain  pub struct SetDrain[T < Eq & Hash, 'a]  A borrowed cursor over all elements removed by `std.collections.Set.drain`.
std.collections.Heap  pub struct Heap[T < Ord]  A collection that always gives you its largest item first.
std.collections.HeapDrain  pub struct HeapDrain[T]  The cursor `std.collections.Heap.drain` returns: the removed elements, in an unspecified order.
