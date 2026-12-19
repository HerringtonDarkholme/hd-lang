# Module `std.collections`

The collection types: [`List`], [`Map`], [`Set`], [`Deque`], [`Heap`], and the views
[`Span`] and [`SpanMut`].

Pick the one that matches how you use the data. A [`List`] keeps items in
order and is the default. A [`Map`] finds a value by key. A [`Set`] holds each
value once and answers "is it in there". A [`Deque`] takes and gives items at
both ends. A [`Heap`] always hands out the largest item first. A [`Span`] is a
borrowed view of part of a list. Each collection has one owner: assigning or
passing it moves it, `.clone()` copies it, and `&c` and `&mut c` borrow it.
`List`, `Map` and `Set` literals need no import; import the others from
`std.collections`.

Most programs use `List` and `Map`, which need no import. Reach for `Set`
for distinct values, `Deque` for a queue, and `Heap` to take the largest
first.

## Examples

```hd
use std.collections.{Deque, Heap, Set, counts}

# Work queue: take from the front, add at the back.
let mut queue: Deque[string] = Deque::new()
queue.push_back("a")
queue.push_back("b")
assert_equal(queue.pop_front(), .Some("a"))

# Seen-set: each value once.
let mut seen: Set[i32] = Set::new()
assert(seen.insert(3))
assert(!seen.insert(3))

# Priority: the largest comes out first.
let mut jobs: Heap[i32] = Heap::new()
jobs.push(2)
jobs.push(9)
assert_equal(jobs.pop(), .Some(9))

# Tally: how often each value occurs.
assert_equal(counts(["x", "y", "x"])[&"x"], 2)
```

## Structs

- [`List`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.List.html): An ordered, growable list of `T` values.
- [`ListIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.ListIter.html): A cursor that borrows a [`List`] and yields its elements by reference.
- [`ListIterMut`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.ListIterMut.html): A cursor that borrows a [`List`] mutably and yields a writable reference to each element.
- [`ListDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.ListDrain.html): A borrowing cursor that moves a list range out and restores the remaining tail on drop.
- [`ListIntoIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.ListIntoIter.html): The consuming cursor of a [`List`]; it moves the elements out in order.
- [`Map`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Map.html): A table from keys to values, with at most one value per key.
- [`MapIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.MapIter.html): A cursor that borrows a [`Map`] and yields its keys and value references.
- [`MapIterMut`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.MapIterMut.html): A cursor that borrows a [`Map`] mutably and yields its keys and writable value references.
- [`MapKeys`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.MapKeys.html): A cursor that borrows a [`Map`] and yields its keys.
- [`MapValues`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.MapValues.html): A cursor that borrows a [`Map`] and yields references to its values.
- [`MapDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.MapDrain.html): A borrowing cursor that moves all entries out and drops any unvisited entries.
- [`MapIntoIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.MapIntoIter.html): The consuming cursor of a [`Map`]; it moves each key and value out.
- [`Span`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Span.html): A read-only view of part of a list, without copying it.
- [`SpanMut`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.SpanMut.html): A view of part of a list that can change its elements, without copying.
- [`SpanIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.SpanIter.html): The cursor of a span's [`Span.iter`]: the span's elements in order, each borrowed from its list.
- [`Deque`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Deque.html): A queue you can add to and take from at both ends.
- [`DequeBorrowIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.DequeBorrowIter.html): A cursor borrowing a deque's elements from front to back.
- [`DequeDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.DequeDrain.html): The cursor [`Deque.drain`] returns: the removed elements, front first.
- [`DequeIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.DequeIter.html): The cursor of a deque's `into_iter`: its elements front to back.
- [`Set`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Set.html): A collection of distinct values, kept in the order they were first added.
- [`SetIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.SetIter.html): The cursor of a borrowed set: its elements in the set's order.
- [`SetIntoIter`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.SetIntoIter.html): The consuming cursor of a set: its elements in the set's order.
- [`Union`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Union.html): The lazy union of two borrowed sets.
- [`Intersection`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Intersection.html): The lazy intersection of two borrowed sets.
- [`Difference`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Difference.html): The lazy difference of two borrowed sets.
- [`SymmetricDifference`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.SymmetricDifference.html): The lazy symmetric difference of two borrowed sets.
- [`SetDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.SetDrain.html): A borrowed cursor over all elements removed by [`Set.drain`].
- [`Heap`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.Heap.html): A collection that always gives you its largest item first.
- [`HeapDrain`](https://herringtondarkholme.github.io/hd-lang/std/collections/struct.HeapDrain.html): The cursor [`Heap.drain`] returns: the removed elements, in an unspecified order.

## Functions

- [`counts`](https://herringtondarkholme.github.io/hd-lang/std/collections/fn.counts.html): Counts how often each distinct item occurs and returns a map from item to count.
- [`list_extend_run`](https://herringtondarkholme.github.io/hd-lang/std/collections/fn.list_extend_run.html): Moves the run's items in at the end of `items` with one reservation and one copy.

Reference: [std.collections](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
