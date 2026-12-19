# Module `std.collections`

Collections: `List`, `Map`, `Set`, `Deque`, `Heap` and spans.

## Structs

- [`List`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#List): A uniquely owned growable list that may hold non-copyable elements.
- [`ListIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#ListIter): A cursor that borrows a `List` and yields its elements by reference.
- [`ListIterMut`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#ListIterMut): A cursor that borrows a `List` mutably and yields a writable reference to each element.
- [`ListDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#ListDrain): A borrowing cursor that moves a list range out and restores the remaining tail on drop.
- [`ListIntoIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#ListIntoIter): The consuming cursor of a `List`; it moves the elements out in order.
- [`Map`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Map): A uniquely owned hash map whose values may be non-copyable.
- [`MapIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#MapIter): A cursor that borrows a `Map` and yields its keys and value references.
- [`MapIterMut`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#MapIterMut): A cursor that borrows a `Map` mutably and yields its keys and writable value references.
- [`MapKeys`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#MapKeys): A cursor that borrows a `Map` and yields its keys.
- [`MapValues`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#MapValues): A cursor that borrows a `Map` and yields references to its values.
- [`MapDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#MapDrain): A borrowing cursor that moves all entries out and drops any unvisited entries.
- [`MapIntoIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#MapIntoIter): The consuming cursor of a `Map`; it moves each key and value out.
- [`Span`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Span): A read-only live view of a list.
- [`SpanMut`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#SpanMut): A mutable live view of a list.
- [`SpanIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#SpanIter): The cursor of a span's `iter`: the span's elements in order, each borrowed from its list.
- [`Deque`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Deque): A double-ended queue: pushes and pops at both ends, in amortized constant time.
- [`DequeBorrowIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#DequeBorrowIter): A cursor borrowing a deque's elements from front to back.
- [`DequeDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#DequeDrain): The cursor `Deque.drain` returns: the removed elements, front first.
- [`DequeIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#DequeIter): The cursor of a deque's `into_iter`: its elements front to back.
- [`Set`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Set): A set holds distinct elements, in the order they were inserted.
- [`SetIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#SetIter): The cursor of a borrowed set: its elements in the set's order.
- [`SetIntoIter`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#SetIntoIter): The consuming cursor of a set: its elements in the set's order.
- [`Union`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Union): The lazy union of two borrowed sets.
- [`Intersection`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Intersection): The lazy intersection of two borrowed sets.
- [`Difference`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Difference): The lazy difference of two borrowed sets.
- [`SymmetricDifference`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#SymmetricDifference): The lazy symmetric difference of two borrowed sets.
- [`SetDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#SetDrain): A borrowed cursor over all elements removed by `Set.drain`.
- [`Heap`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#Heap): A max-heap: `pop` and `peek` see a largest element.
- [`HeapDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#HeapDrain): The cursor `Heap.drain` returns: the removed elements, in an unspecified order.

## Functions

- [`counts`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#counts): The elements that occur in `items`, each with how many times it occurs.
- [`list_extend_run`](https://herringtondarkholme.github.io/hd-lang/std/collections.html#list_extend_run): Moves the run's items in at the end of `items` with one reservation and one copy.

Reference: [std.collections](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
