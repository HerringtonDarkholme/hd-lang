# Module `std.collections`

Collections: `List`, `Map`, `Set`, `Deque`, `Heap` and spans.

## Structs

- [`List`](spec/std/collections.md#r-std-collections.list.type): A uniquely owned growable list that may hold non-copyable elements.
- [`ListIter`](spec/std/collections.md#r-std-collections.list.iter): A cursor that borrows a `List` and yields its elements by reference.
- [`ListIterMut`](spec/std/collections.md#r-std-collections.list.iter-mut): A cursor that borrows a `List` mutably and yields a writable reference to each element.
- [`ListDrain`](spec/std/collections.md#r-std-collections.list.drain): A borrowing cursor that moves a list range out and restores the remaining tail on drop.
- [`ListIntoIter`](spec/std/collections.md#r-std-collections.list.into-iter): The consuming cursor of a `List`; it moves the elements out in order.
- [`Map`](spec/std/collections.md#r-std-collections.map.type): A uniquely owned hash map whose values may be non-copyable.
- [`MapIter`](spec/std/collections.md#r-std-collections.map.iter-key-refs): A cursor that borrows a `Map` and yields its keys and value references.
- [`MapIterMut`](spec/std/collections.md#r-std-collections.map.iter-mut-key-refs): A cursor that borrows a `Map` mutably and yields its keys and writable value references.
- [`MapKeys`](spec/std/collections.md#r-std-collections.map.keys.ref-cursor): A cursor that borrows a `Map` and yields its keys.
- [`MapValues`](spec/std/collections.md#r-std-collections.map.values.cursor): A cursor that borrows a `Map` and yields references to its values.
- [`MapDrain`](spec/std/collections.md#r-std-collections.map.drain): A borrowing cursor that moves all entries out and drops any unvisited entries.
- [`MapIntoIter`](spec/std/collections.md#r-std-collections.map.into-iter): The consuming cursor of a `Map`; it moves each key and value out.
- [`Span`](spec/std/collections.md#r-std-collections.span.type): A read-only live view of a list.
- [`SpanMut`](spec/std/collections.md#r-std-collections.span-mut.type): A mutable live view of a list.
- [`SpanIter`](spec/std/collections.md#r-std-collections.span.cursor): The cursor of a span's `iter`: the span's elements in order, each borrowed from its list.
- [`Deque`](spec/std/collections.md#r-std-collections.deque.collect-surface): A double-ended queue: pushes and pops at both ends, in amortized constant time.
- [`DequeBorrowIter`](spec/std/collections.md#r-std-collections.deque.iter.borrow): A cursor borrowing a deque's elements from front to back.
- [`DequeDrain`](spec/std/collections.md#r-std-collections.deque.drain): The cursor `Deque.drain` returns: the removed elements, front first.
- [`DequeIter`](spec/std/collections.md#r-std-collections.deque.iter): The cursor of a deque's `into_iter`: its elements front to back.
- [`Set`](spec/std/collections.md#r-std-collections.set.operation-surface.parity): A set holds distinct elements, in the order they were inserted.
- [`SetIter`](spec/std/collections.md#r-std-collections.set.iter): The cursor of a borrowed set: its elements in the set's order.
- [`SetIntoIter`](spec/std/collections.md#r-std-collections.set.iter.consume): The consuming cursor of a set: its elements in the set's order.
- [`Union`](spec/std/collections.md#r-std-collections.set.union.ref-type): The lazy union of two borrowed sets.
- [`Intersection`](spec/std/collections.md#r-std-collections.set.intersection.ref-type): The lazy intersection of two borrowed sets.
- [`Difference`](spec/std/collections.md#r-std-collections.set.difference.ref-type): The lazy difference of two borrowed sets.
- [`SymmetricDifference`](spec/std/collections.md#r-std-collections.set.symmetric-difference.ref-type): The lazy symmetric difference of two borrowed sets.
- [`SetDrain`](spec/std/collections.md#r-std-collections.set.drain.type): A borrowed cursor over all elements removed by `Set.drain`.
- [`Heap`](spec/std/collections.md#r-std-collections.heap.surface-borrowed): A max-heap: `pop` and `peek` see a largest element.
- [`HeapDrain`](spec/std/collections.md#r-std-collections.heap.drain): The cursor `Heap.drain` returns: the removed elements, in an unspecified order.

## Functions

- [`counts`](spec/std/collections.md#r-std-collections.list.counts): The elements that occur in `items`, each with how many times it occurs.
- [`list_extend_run`](spec/std/collections.md#r-std-collections.list.literal): Moves the run's items in at the end of `items` with one reservation and one copy.

