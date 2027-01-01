# Iterators

Status: standard library specification draft.

This chapter defines the part of `std.iter` that `lib/std` writes in
ordinary hd over the language tier:

- the iterator adapters `filter`, `take`, `enumerate`, `map`, `fold`, and
  `collect`, with their laziness and ordering;
- the adapters `skip`, `take_while`, `zip`, `chain`, and `flat_map`, and
  the draining `any`, `all`, `find`, `count`, `min`, and `max`;
- the `FromIterator` trait and the collections `collect` builds:
  `List`, `Map`, `string`, `Result`, and `T?`;
- the literal traits `FromListLiteral` and `FromMapLiteral`;
- `map` on `List[T]` and on `T?`.

The language tier keeps what the compiler knows by name
([Iteration Protocols](../lang/06-control-flow.md#iteration-protocols)):

| Item | Why it stays in the language tier |
| --- | --- |
| `Iterator[T]` | the prelude cursor trait that `for` advances through `next` |
| `ListIter[T]` and `MapEntries[K, V]` | the cursor types of a list's and a map's `into_iter`, which [Built-In Methods](../lang/10-modules.md#built-in-methods) names |
| `Iterable[T]` and its impls | the lang item that drives `for` and comprehensions; `List`, `Map`, and the [iterable ranges](../lang/06-control-flow.md#range-iteration) implement it, not `Iterator` |
| `FromListLiteral[T]` and `FromMapLiteral[K, V]` | the traits a [list](../lang/05-expressions.md#r-expr.list.builder) and a [map](../lang/05-expressions.md#r-expr.map.builder) literal build through |

Nothing in the language tier names an adapter, `collect`, or
`FromIterator`. `collect` has no default target: the expected type or an
explicit list names it, with `_` for what inference fills, as `List[_]`.

## Iterator Size Hints

```hd complete
fn remaining() -> (usize, usize?):
    (1..4).into_iter().size_hint()  # (3, .Some(3))
```

1. r[std-iter.size-hint.method] `Iterator[T]` declares `fn size_hint(&self) -> (usize, usize?)` with default result `(0, .None)`.
2. r[std-iter.size-hint.lower] The first component is a lower bound on the number of remaining items, which may underestimate but must not exceed that number.
3. r[std-iter.size-hint.upper] The second component is `.None` when no finite `usize` upper bound is reported, or `.Some(n)` with `n` at least the number of remaining items.
4. r[std-iter.size-hint.advice] A consumer may use a hint only to reserve capacity. It must still advance the iterator to determine the number of items, check bounds and account for each initialized element. An incorrect hint is an iterator bug that can waste or miss a reservation and must never compromise memory safety.
5. r[std-iter.size-hint.exact-contract] For an `ExactSizeIterator`, `len()` agrees with both bounds of `size_hint()`, whose upper bound is `.Some` of its lower bound.
6. r[std-iter.size-hint.exact-default] The default `ExactSizeIterator.len` returns the hint's lower bound and, in a debug build, checks that its upper bound is `.Some` of that lower bound.
7. r[std-iter.size-hint.range] For a bounded `RangeIter[T]`, the lower bound is the remaining count saturated at `usize::max_value()`. The upper bound is `.Some` of that count if it fits in `usize`, otherwise `.None`. This applies to inclusive and exclusive ranges at every integer width.
8. r[std-iter.size-hint.range-exhausted] An exhausted bounded range reports `(0, .Some(0))`.
9. r[std-iter.size-hint.adapter-observation] A standard adapter's `size_hint` does not advance its source or invoke its item callback.
10. r[std-iter.size-hint.shared] The bounds describe the items remaining at the time of the call, assuming nothing else advances the source. A shared cursor, an alias or a callback can invalidate the hint. A wrapper may forward the bounds it observes without detecting sharing.
11. r[std-iter.size-hint.adapters] Standard adapters compute their hints from their current state and their sources' hints as follows, using saturated lower-bound addition and checked upper-bound addition.

| Adapter or cursor | Hint |
| --- | --- |
| `MapIter`, `Inspect`, `Enumerate`, `Rev`, `Copied`, `Cloned`, `ByRef`, `&mut I`, `*mut I`, and erased iterator wrappers | the source hint |
| `Filter`, `FilterMap`, `Scan`, `MapWhile`, `ResultItems`, `OptionItems` | lower zero, with the source upper bound while open |
| `TakeWhile` | lower zero and the source upper bound while open, then `(0, .Some(0))` after closing |
| `SkipWhile` | lower zero and the source upper bound while skipping, then the source hint |
| `Take` with `n` items left | lower `min(lower, n)` and upper `min(upper, n)`, treating an unknown upper as `n` |
| `Skip` with `n` items still to skip | both source bounds reduced by `n`, saturating at zero and preserving an unknown upper bound |
| `Zip` | the minimum lower bound, and the minimum known upper bound, or no upper bound if neither is known |
| `Chain` | the sum of active source lower bounds, saturated at `usize::max_value()`, and the checked sum of active upper bounds when both are known |
| `StepBy` | ceiling division by the stride before the first yielded item, and floor division thereafter, applied to each known bound |
| `Peekable` | the source hint when uncached, one added for a cached item, or `(0, .Some(0))` for a cached `.None` |
| `Fuse` | the source hint until exhaustion, then `(0, .Some(0))` |
| `FlatMap` | the sum of the active front and back cursors' lower bounds, with a checked sum of upper bounds only when the outer cursor has permanently closed or its upper bound is `.Some(0)` |
| `OptionIter` | `(1, .Some(1))` while holding a value and `(0, .Some(0))` otherwise |
| `FromFn` | the default `(0, .None)` |

> **Why.** Rust's `Iterator::size_hint` separates a conservative allocation
> estimate from the stronger `ExactSizeIterator` contract. Saturation lets
> a wide integer range report useful information without claiming that an
> unrepresentable count fits in `usize`.

## Collection Cursors

A list's `into_iter` returns a `ListIntoIter[T]` and a map's a
`MapIntoIter[K, V]`, as their `Iterable` implementations' `IntoIter`:

```text complete lang/control-flow/for-loops/iterable-cursor-types.hd
use std.collections.ListIntoIter

fn evens(values: List[i32]) -> List[i32]:
    let cursor: ListIntoIter[i32] = values.into_iter()
    cursor.filter(fn(value): value % 2 == 0).collect()
```

1. r[std-iter.cursor.list] `std.collections` declares `ListIntoIter[T]`, whose `next` yields the list's elements in order and moves each out.
2. r[std-iter.cursor.map] `std.collections` declares `MapIntoIter[K < Eq & Hash, V]`, whose `next` yields the map's entries as `(K, V)` tuples in the map's iteration order.
3. r[std-iter.cursor.private] Both have private fields, so only `into_iter` makes one, and each owns the collection it walks ([Collection Cursors](../lang/06-control-flow.md#collection-cursors)).

## Optional Cursors

Option iterates without building a list for its payload.

```hd complete
fn as_list(value: i32?) -> List[i32]:
    value.into_iter().collect::[List[i32]]()  # Empty for .None
```

1. r[std-iter.option.iterable-cursor] `Option[T]` implements `Iterable[T]`, with `std.option.OptionIter[T]` as its `IntoIter`.
2. r[std-iter.option.cursor.some] A `.Some(value)` cursor yields `value` once, then `.None` on every later call.
3. r[std-iter.option.cursor.none] A `.None` cursor yields `.None` on every call.
4. r[std-iter.option.cursor.independent] Each `into_iter` call returns an independent cursor and leaves the optional unchanged.

## Iterator Factory

`from_fn` wraps a step closure in a concrete cursor whose callback type is
kept for static dispatch.

```hd complete
use std.iter.from_fn

fn first() -> i32?:
    let mut source = from_fn(fn() -> i32?: .Some(7))
    source.next()
```

1. r[std-iter.from-fn.fn-mut-noncopy] `std.iter.from_fn[T, F < FnMut() -> T?](step: F) -> FromFn[T, F]` returns a cursor storing `F`; `FromFn[T, F < FnMut() -> T? = fn() -> T?]` defaults `F` so `FromFn[T]` remains the concrete dynamic-function spelling.
2. r[std-iter.from-fn.every-next] Each `next` call on `FromFn[T]` calls its stored closure, including calls after `.None`.

## Iterator Adapters

The prelude `Iterator[T]` also has **iterator adapters**: methods that wrap
an iterator in a new one, or drain it.

```text complete std/iter/iterator-adapters/iterator-adapters.hd
fn first_evens(values: List[i32]) -> List[(usize, i32)]:
    values.into_iter().filter(fn(value): value % 2 == 0).enumerate().take(2).collect()
```

| Rule | Method | Result |
| --- | --- | --- |
| `filter` | `fn filter[F < FnMut(&T) -> bool](self, keep: F) -> Filter[Self, T, F]` | a new iterator over the items of `self` for which `keep` returns `true` |
| `take` | `fn take(self, count: usize) -> Take[Self, T]` | a new iterator over the first `count` items of `self`, or fewer when `self` ends first |
| `enumerate` | `fn enumerate(self) -> Enumerate[Self, T]` | a new iterator over `(index, item)` pairs, with `usize` indices counting from `0` |
| `map` | `fn map[U, F < FnMut(T) -> U](self, transform: F) -> MapIter[Self, T, U, F]` | a new iterator over `transform(item)` for each item of `self`, in order |
| r[std-iter.adapter.fold.fn-mut] `fold` | `fn fold[A, F < FnMut(A, T) -> A $ R, $ R](self, initial: A, step: F) -> A $ R` | the accumulator after `step` has combined it with each remaining item of `self`, in order, starting from `initial` |
| r[std-iter.adapter.collect.value-target] `collect` | `fn collect[C < FromIterator[T]](self) -> C` | a `C` built from the remaining items of `self`, as [What Collect Builds](#what-collect-builds) specifies |

1. r[std-iter.adapter.filter.borrow-fn-mut] The `filter` default method stores its callback type with signature `fn filter[F < FnMut(&T) -> bool](self, keep: F) -> Filter[Self, T, F]`; `Filter[I, T, F < FnMut(&T) -> bool = fn(&T) -> bool]` defaults `F` for written type annotations.
2. r[std-iter.adapter.take.value] The `take` default method has signature `fn take(self, count: usize) -> Take[Self, T]`.
3. r[std-iter.adapter.enumerate.value] The `enumerate` default method has signature `fn enumerate(self) -> Enumerate[Self, T]`.
4. r[std-iter.adapter.map.fn-mut-noncopy] The `map` default method stores its callback type with signature `fn map[U, F < FnMut(T) -> U](self, transform: F) -> MapIter[Self, T, U, F]`; `MapIter[I, T, U, F < FnMut(T) -> U = fn(T) -> U]` defaults `F` for written type annotations.
5. r[std-iter.adapter.skip.value] The `skip` default method has signature `fn skip(self, count: usize) -> Skip[Self, T]`.
6. r[std-iter.adapter.take-while.borrow-fn-mut] The `take_while` default method stores its callback type with signature `fn take_while[F < FnMut(&T) -> bool](self, keep: F) -> TakeWhile[Self, T, F]`; `TakeWhile[I, T, F < FnMut(&T) -> bool = fn(&T) -> bool]` defaults `F` for written type annotations.
7. r[std-iter.adapter.zip.noncopy-iterable] `zip[U, J < Iterable[U]]` returns `Zip[Self, T, U, J]`, which stores `J::IntoIter` by value.
8. r[std-iter.adapter.chain.noncopy-iterable] `chain[J < Iterable[T]]` returns `Chain[Self, T, J]`, which stores `J::IntoIter` by value.
9. r[std-iter.adapter.flat-map.fn-mut-noncopy] The `flat_map` default method stores its callback type with signature `fn flat_map[U, J < Iterable[U], F < FnMut(T) -> J](self, transform: F) -> FlatMap[Self, T, U, J, F]`; `FlatMap[I, T, U, J, F < FnMut(T) -> J = fn(T) -> J]` defaults `F` for written type annotations.

1. r[std-iter.adapter.trait-defaults] Adapters are default methods of the prelude `Iterator[T]` trait and require no import.
2. r[std-iter.adapter.lazy] Calling `filter`, `take`, or `enumerate` does not advance `self`.
3. r[std-iter.adapter.lazy.map] Calling `map` does not advance `self` either.
4. r[std-iter.adapter.lazy.stored-source] An adapter advances its stored source only when its own `next` is called.
5. r[std-iter.adapter.take.limit] The iterator that `take` returns calls `next` on `self` at most `count` times.
6. r[std-iter.adapter.fold.owned-drain] `fold` advances `self` until `next` returns `.None`, which exhausts the owned cursor.
7. r[std-iter.adapter.owned-source] Lazy adapters take `self` by value and store that source value in their returned concrete adapter.
8. r[std-iter.adapter.mutable-reference-forwarding-noncopy] A mutable reference to an `I < Iterator[T]` implements `Iterator[T]` by forwarding `next` to the referenced cursor.
9. r[std-iter.adapter.owned-draining-value] `fold`, `collect`, `any`, `all`, `find`, and `count` take `self` by value and advance their cursor; passing a mutable cursor reference advances the referenced cursor instead.
10. r[std-iter.adapter.named-layout] Each adapter is a named generic struct holding its source and its callback or traversal state.
11. r[std-iter.adapter.dyn-bridge] `DynIterator[T]` is an ordinary concrete cursor storing an erased mutable iterator reference and forwarding `next` to it.
12. r[std-iter.adapter.dyn-forwarding] Inherent adapter and draining methods on `dyn Iterator[T]` take `&mut self` and delegate to a `DynIterator[T]` holding that reference.
13. r[std-iter.adapter.callback-row] `keep` requires a callback with an empty row. Passing a function whose row lists any requirement key to `keep` is an error. Error: `type-mismatch`.
14. r[std-iter.adapter.callback-row.map] The `transform` callback of `map` has the empty row too.
15. r[std-iter.adapter.fold.row] The `step` callback of `fold` may have a requirement row `R`, and `fold` then requires `R`.
16. r[std-iter.adapter.callback-row.capture] A `keep` or `transform` closure whose body uses a requirement key has that key in its row, even inside a `$.with` block. So it does not fit. Error: `type-mismatch`.
17. r[std-iter.protocol.noncopy] `Iterator[T]`, `Iterable[T]`, and `FromIterator[T]` accept non-copyable item types. No trait has a `Copy` supertrait, so a non-copyable cursor or collection may implement each.
18. r[std-iter.adapter.looking-borrow] A looking callback receives `&T` only for the call. `filter` and `take_while` may then move the same item onward, and `find` may return it.

```text mixed std/iter/iterator-adapters/iterator-filter-callback-row.hd|std/iter/iterator-adapters/iterator-owned-drain.hd|std/iter/iterator-adapters/adapter-callback-scope-key.hd
use std.iter.FromFn

trait Logger

fn noisy(value: &i32) -> bool $ Logger:
    value > 0

fn positives(values: List[i32]) -> List[i32] $ Logger:
    values.into_iter().filter(noisy).collect()  # error: type-mismatch

fn scoped(values: List[i32], logger: *dyn Logger) -> List[i32]:
    $.with(Logger=logger):
        values.into_iter().filter(fn(value): noisy(value)).collect()  # error: type-mismatch

fn drain(source: FromFn[i32]) -> List[i32]:
    source.collect()
```

A callback that needs a provider captures the provider value from `$.use`
outside the closure, so its row stays empty:

```text complete std/iter/iterator-adapters/adapter-callback-captured-provider.hd
trait Logger:
    fn level(&self) -> i32

fn above_level(values: List[i32]) -> List[i32] $ Logger:
    let logger: *dyn Logger = $.use(Logger)
    values.into_iter().filter(fn(value): value > logger.level()).collect()
```

> **Why.** A lazy adapter's iterator calls `keep` or `transform` from its
> `next`, whose row is empty, so a stored callback cannot wait for
> providers. `fold` calls `step` before it returns, so the row passes
> through.

### More Adapters

`Iterator[T]` also has adapters that skip, stop, pair, and join items,
and draining methods that search or count them:

```text complete std/iter/iterator-adapters/iterator-skip-take-while.hd|std/iter/iterator-adapters/iterator-zip-iterable.hd|std/iter/iterator-adapters/iterator-search-count.hd
fn body(lines: List[string]) -> List[string]:
    lines.into_iter().skip(1).take_while(fn(line: &string) -> bool: line != "").collect()

fn labeled(names: List[string]) -> List[(usize, string)]:
    [1, 2, 3].into_iter().zip(names).collect()

fn has_blank(lines: List[string]) -> bool:
    lines.into_iter().any(fn(line: &string) -> bool: line.trim() == "")
```

| Rule | Method | Result |
| --- | --- | --- |
| `skip` | `fn skip(self, count: usize) -> Skip[Self, T]` | a new iterator over the items of `self` after the first `count` |
| `take_while` | `fn take_while[F < FnMut(&T) -> bool](self, keep: F) -> TakeWhile[Self, T, F]` | a new iterator over the items of `self` before the first one for which `keep` returns `false` |
| `zip` | `fn zip[U, J < Iterable[U]](self, other: J) -> Zip[Self, T, U, J]` | a new iterator over pairs of the items of `self` and `other` at the same position, which ends when either ends |
| `chain` | `fn chain[J < Iterable[T]](self, other: J) -> Chain[Self, T, J]` | a new iterator over the items of `self`, then those of `other` |
| `flat_map` | `fn flat_map[U, J < Iterable[U], F < FnMut(T) -> J](self, transform: F) -> FlatMap[Self, T, U, J, F]` | a new iterator over the items of each iterable that `transform(item)` returns, in order |
| r[std-iter.adapter.any.fn-mut] `any` | `fn any[F < FnMut(&T) -> bool](self, test: F) -> bool` | whether `test` returns `true` for some remaining item of `self` |
| r[std-iter.adapter.all.fn-mut] `all` | `fn all[F < FnMut(&T) -> bool](self, test: F) -> bool` | whether `test` returns `true` for every remaining item of `self` |
| r[std-iter.adapter.find.fn-mut] `find` | `fn find[F < FnMut(&T) -> bool](self, test: F) -> T?` | the first remaining item of `self` for which `test` returns `true`, or `.None` |
| r[std-iter.adapter.count.value] `count` | `fn count(self) -> usize` | the number of remaining items of `self` |
| r[std-iter.adapter.min.value] `min` | `fn min(self) -> T? where T < Ord` | the smallest remaining item of `self` by `Ord`, or `.None` |
| r[std-iter.adapter.max.value] `max` | `fn max(self) -> T? where T < Ord` | the largest remaining item of `self` by `Ord`, or `.None` |
| r[std-iter.adapter.sum.numeric-target] `sum` | `fn sum[S < Sum[T]](self) -> S` | the target built from the remaining items |

1. r[std-iter.adapter.lazy.more] Calling `skip`, `take_while`, `zip`, `chain`, or `flat_map` advances no iterator. The returned iterator pulls only when its own `next` is called.
2. r[std-iter.adapter.skip.first-next] The first `next` call of `skip`'s iterator reads and drops up to `count` items of `self` before it reads the item it returns.
3. r[std-iter.adapter.take-while.stop] `take_while`'s iterator reads and drops the first item that `keep` rejects, and calls `next` on `self` no more after it.
4. r[std-iter.adapter.iterable-arg] `zip` and `chain` call `other.into_iter()` once, when they are called, and read the items of `other` from that iterator only.
5. r[std-iter.adapter.iterable-arg.iterator-bound] An iterator argument without an `Iterable[T]` implementation is an error, by [`flow.for.iterator.iterable-bound`](../lang/06-control-flow.md#r-flow.for.iterator.iterable-bound). Error: `unsatisfied-trait-bound`.
6. r[std-iter.adapter.zip-iterable.order] `zip`'s iterator calls `next` on `self` first, and on the iterator of `other` only when `self` gave an item. So when `self` ends first, `other` loses no item.
7. r[std-iter.adapter.chain-iterable.order] `chain`'s iterator calls `next` on the iterator of `other` only after `self` has returned `.None`, and on `self` no more after that.
8. r[std-iter.adapter.stop-early.borrowed] `any`, `all`, and `find` advance their owned cursor only until an item decides the result, and leave its remaining items unread.
9. r[std-iter.adapter.exhausted] On an exhausted iterator, `any` is `false`, `all` is `true`, `find` is `.None`, and `count` is 0.
10. r[std-iter.adapter.count.owned-drain] `count` advances `self` until `next` returns `.None`, which exhausts the owned cursor.
11. r[std-iter.adapter.callback-row.more] The callbacks of these methods have the empty row, as `filter`'s `keep` does. A function value whose row lists a requirement key does not fit. Error: `type-mismatch`.
12. r[std-iter.sum.numeric-order] The numeric `Sum[T]` implementation starts at `T::zero()` and adds each remaining item in order.
13. r[std-iter.sum.numeric-overflow] An integer numeric sum outside the range of `T` panics, as `+` does. Panic: `integer-overflow`.
14. r[std-iter.sum.owned-drain] The numeric sum implementation advances its owned cursor until `next` returns `.None`.
15. r[std-iter.sum.target-bound] `sum` requires a result type implementing `Sum[T]`. Error: `unsatisfied-trait-bound`.

16. r[std-iter.adapter.flat-map.open-once] `flat_map` calls `into_iter()` once on each transformed result, only when that result is reached.
17. r[std-iter.adapter.flat-map.drain-inner] It drains that cursor before transforming the next source item, skipping empty results.
18. r[std-iter.adapter.min-max.bound] `min` and `max` bound the item type with a method `where` clause ([`trait.where.clause`](../lang/09-traits.md#r-trait.where.clause)). An iterator over items that do not implement `Ord` still implements `Iterator[T]`, and calling `min` or `max` on it is an error at the call. Error: `unsatisfied-trait-bound`.
19. r[std-iter.adapter.min-max.tie] For items equal under `Ord`, `min` returns the first and `max` the last. Rust's `Iterator::min` and `Iterator::max` follow this convention. See [`std-cmp.min-max.tie.v2`](cmp.md#r-std-cmp.min-max.tie.v2) and [`std-collections.helper.min-max.copy-ties`](collections.md#r-std-collections.helper.min-max.copy-ties).
20. r[std-iter.adapter.min-max.drain] `min` and `max` advance `self` until `next` returns `.None`, which exhausts the owned cursor. On an exhausted iterator both are `.None`.
```text mixed std/iter/iterator-adapters/iterator-chain-iterator-arg.hd
fn joined(first: List[i32], rest: &mut dyn Iterator[i32]) -> List[i32]:
    first.into_iter().chain(rest).collect()  # error: unsatisfied-trait-bound

fn joined_eagerly(first: List[i32], rest: *mut dyn Iterator[i32]) -> List[i32]:
    let tail: List[i32] = rest.collect()
    first.into_iter().chain(tail).collect()
```

> **Note.** An iterator's remaining items pass as a list, collected first,
> as `joined_eagerly` shows. An iterator that may never end goes in the
> receiver position instead: `rest.zip(first)` pairs the same items in
> swapped order.

> **Note.** `[1, 2, 3].into_iter().sum()` is `6`, and `[0.5, 0.25].into_iter().sum()` is
> `0.75`. A list has the same method:
> [`std-collections.helper.sum`](collections.md#r-std-collections.helper.sum).

> **Why.** The names and the pulling order are Rust's, so `zip` and
> `take_while` drop the same items there and here. `min` and `max` break
> ties as Rust's do, so code moved from Rust picks the same item. `zip` and `chain` take
> any `Iterable`, as Rust's two take any `IntoIterator`, so a list, set,
> or range passes directly. `I` is a bounded type parameter, so `other.into_iter()`
> is dispatched statically, with no trait value.

## Borrowed Cursors

`by_ref` creates a value cursor that advances an existing cursor:

```text complete std/iter/iterator-adapters/iterator-trait-adapter-structs.hd
fn first_two[I < Iterator[i32]](source: *mut I) -> List[i32]:
    source.by_ref().take(2).collect()
```

1. r[std-iter.by-ref.method] `Iterator[T].by_ref(&mut self) -> ByRef[Self]` returns a borrowed cursor.
2. r[std-iter.by-ref.layout-noncopy] `ByRef[I]` stores one mutable reference to its source cursor.
3. r[std-iter.by-ref.next-noncopy] For `I < Iterator[T]`, `ByRef[I]` implements `Iterator[T]` by forwarding `next` to that source.
4. r[std-iter.by-ref.progress] Adapting or draining a `ByRef` value advances the original cursor.
5. r[std-iter.by-ref.permission] Calling `by_ref` requires a writable cursor place or a mutable reference. Error: `not-writable`.

## Buffered Lookahead

`peekable` adds one-item lookahead without collecting the remaining input:

```text complete std/iter/buffered-lookahead/peekable.hd
fn leading_digits(text: string) -> string:
    let mut cursor = text.chars().peekable()
    let mut digits: List[char] = []
    while true:
        match cursor.next_if(fn(character): character.is_ascii_digit()):
            .Some(character) => digits.push(character)
            .None => break
    digits.into_iter().collect()
```

1. r[std-iter.peekable.method] `Iterator[T]` provides `fn peekable(self) -> Peekable[Self, T]`, consuming its source without advancing it.
2. r[std-iter.peekable.type] `std.iter` declares `Peekable[I < Iterator[T], T]`, which implements `Iterator[T]`.
3. r[std-iter.peekable.storage] A `Peekable` stores its source and at most one result of that source's `next`, including a `.None` result.
4. r[std-iter.peekable.peek] `Peekable[I, T].peek(&mut self) -> Option[&T]` returns a local reference to the cached item, fetching one result only when uncached.
5. r[std-iter.peekable.next] `Peekable.next` consumes a cached result when present, or calls the source's `next` once otherwise.
6. r[std-iter.peekable.next-if] `Peekable[I, T].next_if[F < FnMut(&T) -> bool](&mut self, mut predicate: F) -> T?` consumes the next item only when `predicate` accepts it.
7. r[std-iter.peekable.rejected] `next_if` retains a rejected item for subsequent lookahead or consumption and returns `.None`.
8. r[std-iter.peekable.empty] When no item is present, `next_if` retains the `.None` result, returns `.None`, and does not call `predicate`.
9. r[std-iter.peekable.nonfused] Consuming a cached `.None` permits the next operation to query the source again, so `Peekable` does not fuse a non-fused source.
10. r[std-iter.peekable.cost] Each operation calls the source's `next` at most once, and `next_if` calls its predicate at most once.

> **Why.** These are Rust's cached-result semantics. Remembering `.None`
> keeps repeated peeks from advancing a non-fused source. Borrowing the
> cached item lets lookahead work for items that do not implement `Copy`.

## Numeric Aggregation

`Sum[T]` and `Product[T]` build an aggregate from cursor items.

1. r[std-iter.sum.trait-noncopy-cursor] `Sum[T]` declares `fn sum[I < Iterator[T]](items: I) -> Self`.
2. r[std-iter.product.trait-noncopy-cursor] `Product[T]` declares `fn product[I < Iterator[T]](items: I) -> Self`.
3. r[std-iter.sum.numeric] Every numeric `T` implements `Sum[T]`.
4. r[std-iter.product.numeric] Every numeric `T` implements `Product[T]`.
5. r[std-iter.sum.method] `Iterator[T]` provides `fn sum[S < Sum[T]](self) -> S`.
6. r[std-iter.product.method] `Iterator[T]` provides `fn product[P < Product[T]](self) -> P`.
7. r[std-iter.aggregate.target] The expected result type or an explicit type argument can determine the aggregate target.
8. r[std-iter.aggregate.inference] An aggregate target has no type-argument default and follows ordinary bound inference.
9. r[std-iter.aggregate.unsolved] An unsolved aggregate target requires an expected type or an explicit type argument. Error: `cannot-infer-type`.
10. r[std-iter.product.numeric-order] The numeric `Product[T]` implementation starts at `T::one()` and multiplies each remaining item in order.
11. r[std-iter.product.numeric-overflow] An integer numeric product outside the range of `T` panics, as `*` does. Panic: `integer-overflow`.
12. r[std-iter.product.owned-drain] The numeric product implementation advances its owned cursor until `next` returns `.None`.
13. r[std-iter.product.target-bound] `product` requires a result type implementing `Product[T]`. Error: `unsatisfied-trait-bound`.

```text complete std/iter/numeric-aggregation/iterator-numeric-targets.hd
fn total(values: List[i32]) -> i32:
    values.into_iter().sum::[i32]()

fn multiplied(values: List[i32]) -> i32:
    let result: i32 = values.into_iter().product()
    result
```

## What Collect Builds

`collect` builds the collection that the expected type names:

```text complete std/iter/what-collect-builds/collect-targets.hd
fn parse_port(text: string) -> Result[usize, string]:
    .Ok(text.len())

fn index(names: List[string]) -> Map[string, usize]:
    names.into_iter().map(fn(name): (name, name.len())).collect()

fn parse_all(lines: List[string]) -> Result[List[usize], string]:
    lines.into_iter().map(parse_port).collect()

fn count(values: List[i32]) -> usize:
    let copied: List[i32] = values.into_iter().collect()
    copied.len()
```

The collection being built implements the `std.iter` trait
`FromIterator[T]`:

```text type-fragment
trait FromIterator[T]:
    fn from_iter[I < Iterator[T]](items: I) -> Self
```

1. r[std-iter.collect.generic-noncopy-cursor] `FromIterator[T].from_iter[I < Iterator[T]](items: I) -> Self` builds a collection from the owned cursor.
2. r[std-iter.prelude.from-iterator] `std.iter` also declares `FromIterator`, which is not a prelude name. Code imports it to implement or name it, as in `use std.iter.FromIterator`, and a `collect` call needs no import.
3. r[std-iter.collect.call] `collect` returns `C::from_iter(self)`.
4. r[std-iter.collect.expected] `C` is solved like any call-site type argument: from the expected type, or from an explicit list such as `collect::[Map[string, i32]]()`. Its type arguments may be `_` ([`types.generic.placeholder.local`](../lang/04-type-system.md#r-types.generic.placeholder.local)): `let names: List[_] = words.into_iter().collect()`.
5. r[std-iter.collect.no-default] `C` has no default, so a `collect()` whose target nothing names is an error. Error: `cannot-infer-type`. A comprehension, `[for x in items => x]`, builds a `List` without one.
6. r[std-iter.collect.bound] A `C` that does not implement `FromIterator[T]` is an error. Error: `unsatisfied-trait-bound`.

The standard library implements `FromIterator` for these prelude types:

| Rule | Collection | Items | Result |
| --- | --- | --- | --- |
| r[std-iter.collect.list] List | `List[T]` | `T` | every remaining item, in order |
| [String collection](#r-std-iter.collect.string) | `string` | `char` | UTF-8 text, as specified below |
| r[std-iter.collect.map-last] Map | `Map[K, V]` | `(K, V)` | one entry per pair; for an equal key the later value wins |
| r[std-iter.collect.result] All results | `Result[C, E]`, where `C < FromIterator[T]` | `Result[T, E]` | `.Ok` of the `C` collected from the `.Ok` payloads, or the first `.Err` |
| r[std-iter.collect.option] All values | `C?`, where `C < FromIterator[T]` | `T?` | `.Some` of the `C` collected from the `.Some` payloads, or `.None` at the first `.None` |

1. r[std-iter.collect.owned-drain] Collecting into a `List` or a `Map` advances `self` until `next` returns `.None`, which exhausts the owned cursor.
2. r[std-iter.collect.owned-stop] Collecting into a `Result` or an optional stops at the first `.Err` or `.None` and leaves the rest of the owned cursor unread.
3. r[std-iter.collect.map-key] A `Map` collection needs `K < Eq & Hash`, as every map does.
4. r[std-iter.collect.result.static] Collecting into a `Result` needs `E < 'static`, since the adapter keeps the first error in a new object ([Generic Locality](../lang/13-values-and-references.md#generic-locality)).

```text mixed std/iter/what-collect-builds/collect-target-not-fromiterator.hd
fn total(values: List[i32]) -> i32:
    let size: i32 = values.into_iter().collect()  # error: unsatisfied-trait-bound
    size
```

> **Why.** The expected type already names the target, as Rust's
> `collect` does. A `Map` built by `collect` agrees with a map literal and
> a map comprehension on equal keys.

> **Note.** The standard library writes both of its `Map` implementations
> with that bound, as `impl[K < Eq & Hash, V] FromIterator[(K, V)] for Map[K, V]`
> and `impl[K < Eq & Hash, V] Iterable[(K, V)] for Map[K, V]`. Neither
> leaves the key unbounded.

## What Literals Build

A list or map literal builds the type its expected type names through
one of two `std.iter` traits, as
[`expr.list.builder`](../lang/05-expressions.md#r-expr.list.builder) and
[`expr.map.builder`](../lang/05-expressions.md#r-expr.map.builder) specify:

```text type-fragment
trait FromListLiteral[T]:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_push(&mut self, item: T) -> void
    fn literal_extend[I < Iterable[T]](&mut self, items: I) -> void
    fn literal_extend_run(&mut self, run: Run[T]) -> void

trait FromMapLiteral[K, V]:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_insert(&mut self, key: K, value: V) -> void
```

1. r[std-iter.literal.traits] `std.iter` declares `FromListLiteral` and `FromMapLiteral`, which are not prelude names. Code imports one to implement it; a literal needs no import.
2. r[std-iter.literal.extend-default] `literal_extend`'s default body calls `literal_push` once per item of `items`, in order. An implementation may override it, as with one reservation for the spread's length.
3. r[std-iter.literal.extend-run] `literal_extend_run` takes a [`Run[T]`](../lang/10-modules.md#r-module.rt.run.type) and moves its values in at the end, in order. Its default body calls `literal_push` once per value the run's `next()` moves out. An implementation whose elements sit one after another may instead reserve once, copy the run's bytes at `rest()` in one `memory.copy`, and call `hand_over()`.
4. r[std-iter.literal.defaults] `List[T]` implements `FromListLiteral[T]` and `Map[K, V]` implements `FromMapLiteral[K, V]`, each marked [`@literal_default`](../lang/14-annotations.md#literal-defaults), so a literal with no expected type is a `List` or a `Map`.

```hd complete
use std.iter.FromListLiteral

struct Total:
    sum: i32

impl FromListLiteral[i32] for Total:
    fn literal_with_capacity(capacity: usize) -> Total:
        Total { sum: 0 }

    fn literal_push(&mut self, item: i32) -> void:
        self.sum += item

fn demo() -> i32:
    let total: Total = [1, 2, 3]
    total.sum
```

> **Why.** Swift's `ExpressibleByArrayLiteral` and Rust's `FromIterator`
> with `Extend` let a library type take the collection syntax. A builder
> with a capacity reserves once and needs no intermediate list.

## List And Optional Map

`std` also gives `List[T]` and `T?` a `map` method:

| Receiver | Method |
| --- | --- |
| `List[T]` | `map[U, F < FnMut(&T) -> U](&self, transform: F) -> List[U]` |
| `T?` | `map[U, F < FnMut(T) -> U](self, transform: F) -> U?` |

1. r[std-iter.method.map] `List.map` and optional `map` are non-suspending and evaluate the transform in source order.
2. r[std-iter.option.map.fn-mut] Optional `map` accepts a generic mutable callback and moves a present payload into it exactly once; `.None` never invokes it.

```text complete std/iter/list-and-optional-map/list-and-optional-map.hd
tests:
    use std.testing.assert_equal

    it("map doubles each item, in order"):
        assert_equal([+3, 1, 2].map(fn(value: &i32) -> i32: *value * 2), [+6, 2, 4], reason="doubled")

    it("optional map keeps .None"):
        let absent: i32? = .None
        assert_equal(absent.map(fn(value: i32) -> i32: value * 2), .None, reason="kept")
```

See also: [Built-In Methods](../lang/10-modules.md#built-in-methods), which
lists the methods of the built-in types that stay in the language tier, and
[Core List And Map Methods](collections.md#core-list-and-map-methods).

## Value Consuming Methods

These operations consume each yielded item by value.
`position` borrows the cursor so the caller can resume after the match.

```text complete std/iter/value-consuming-methods/iterator-consumers.hd
fn selected(values: List[i32]) -> List[i32]:
    values.into_iter()
        .filter_map(fn(value):
            if value > 0: .Some(value * 2) else: .None
        )
        .collect()
```

1. r[std-iter.last.value] `Iterator.last(self) -> T?` returns the final remaining item in `.Some`, or `.None` when the cursor yields none.
2. r[std-iter.last.drain] `last` consumes its cursor through the first `.None`, retaining only its most recent item.
3. r[std-iter.position.value] `position[F < FnMut(T) -> bool $ R, $ R](&mut self, test: F) -> usize? $ R` returns the first matching item's zero-based remaining index.
4. r[std-iter.position.progress] `position` stops immediately after that item; without a match it stops at the first `.None` and returns `.None`.
5. r[std-iter.position.callback] Each visited item moves into `test` exactly once, and a later call continues from the cursor's current position.
6. r[std-iter.for-each.value] `for_each[F < FnMut(T) -> void $ R, $ R](self, visit: F) -> void $ R` moves each remaining item into `visit`, in order.
7. r[std-iter.for-each.drain] `for_each` consumes its cursor through the first `.None`; an empty cursor invokes no callback.
8. r[std-iter.filter-map.value] `filter_map[U, F < FnMut(T) -> U?](self, transform: F) -> FilterMap[Self, T, U, F]` stores its source and callback without advancing them.
9. r[std-iter.filter-map.next] Each `FilterMap.next` advances until `transform(item)` returns `.Some(value)`, which it yields, or the source returns `.None`.
10. r[std-iter.filter-map.order] Each visited item moves into `transform` exactly once, and present results retain source order.
11. r[std-iter.filter-map.row] The lazy callback has the empty row required by `Iterator.next`; a requirement-bearing callback is a `type-mismatch`.
12. r[std-iter.filter-map.resume] `FilterMap` stores no exhaustion flag; another `next` calls the source again after `.None`.
13. r[std-iter.value-methods.generic] These methods accept non-copyable items, cursors, and callbacks; `position` and `for_each` forward each callback's requirement row.
14. r[std-iter.value-methods.dyn] The inherent methods on `dyn Iterator[T]` use the existing `DynIterator` bridge and share its referenced cursor's progress.
15. r[std-iter.value-methods.cost] Each operation uses constant iterator state and linear work in the number of visited source items, excluding callback and item release costs.
16. r[std-iter.filter-map.type] The public `FilterMap[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]` names the adapter's stored types.

> **Why.** These signatures and stopping rules follow Rust's `Iterator` methods.
> hd uses direct `next` loops because its protocol has no `try_fold` hook.
> A lazy callback must fit the existing empty-row `next`; eager consumers can forward its row.

> **Note.** `Iterator::[i32]::last(&mut cursor)` explicitly selects the local-reference implementation.

## Text Collection And List Enumeration

Text collection writes Unicode scalars into one UTF-8 result.
List enumeration exposes the existing lazy indexed cursor directly.

```text complete std/iter/text-collection-and-list-enumeration/collection-and-enumeration.hd
fn rebuilt(text: string) -> string:
    text.chars().collect()

fn indexed(items: List[i32]) -> List[(usize, i32)]:
    items.enumerate().map(fn(pair): (pair._0, *pair._1)).collect()
```

1. r[std-iter.collect.string] `string` implements `FromIterator[char]`, encoding every yielded Unicode scalar in UTF-8, in source order.
2. r[std-iter.collect.string.empty] An empty character cursor collects to the empty string.
3. r[std-iter.collect.string.stop] String collection stops at the first `.None` and accepts any `I < Iterator[char]`.
4. r[std-iter.collect.string.cost] Collection takes amortized linear time in the emitted bytes and uses one growing output buffer, excluding source advancement costs.
5. r[std-iter.list.iter.borrow] The inherent `List[T].iter['a](&'a self) -> SpanIter[T, 'a]` borrows items as `&'a T`, without moving, copying or retaining the list.
6. r[std-iter.list.enumerate.references] The inherent `List[T].enumerate['a](&'a self) -> Enumerate[SpanIter[T, 'a], &'a T]` is equivalent to `self.iter().enumerate()`.
7. r[std-iter.list.enumerate.order] It yields `(usize, &'a T)` pairs in list order, starting with index zero.
8. r[std-iter.list.enumerate.lazy] Construction takes constant time and advances no cursor; subsequent calls use the existing `Enumerate` state.

> **Why.** String collection follows Rust's `FromIterator<char>` and writes through the existing UTF-8 builder without per-character strings.
> Its output buffer grows amortized.
> `List.enumerate` is the owner's requested convenience spelling for the existing iterator adapter, with identical laziness and costs.

## Double Ended Cursors

A **double ended cursor** yields from either end of one remaining sequence.

```text complete std/iter/double-ended-cursors/roots.hd
fn reversed(text: string) -> string:
    text.chars().rev().collect()
```

1. r[std-iter.double-ended.trait] `std.iter.DoubleEndedIterator[T] < Iterator[T]` declares `fn next_back(&mut self) -> T?`.
2. r[std-iter.double-ended.shared] `next` and `next_back` remove opposite ends of the same remaining sequence, without crossing or yielding an item twice.
3. r[std-iter.double-ended.empty] `next_back` returns `.None` when no remaining item exists.
4. r[std-iter.double-ended.rev] `DoubleEndedIterator.rev(self) -> Rev[Self, T]` stores its source without advancing, allocating, or buffering items.
5. r[std-iter.double-ended.rev-next] `Rev[I, T].next` delegates to `I.next_back`, and `Rev[I, T].next_back` delegates to `I.next`.
6. r[std-iter.double-ended.exact] `std.iter.ExactSizeIterator[T] < Iterator[T]` declares `fn len(&self) -> usize`, returning the exact remaining count in constant time.
7. r[std-iter.double-ended.roots] The following standard cursors implement `DoubleEndedIterator`, and implement `ExactSizeIterator` where the table states.

| Cursor | Exact remaining count |
| --- | --- |
| `ListIter`, `OptionIter`, `Bytes` | yes |
| `ListIter`, `ListIntoIter`, `ListDrain` | yes |
| `ListViewIter`, `SpanIter`, `DequeIter` | yes |
| `Chars`, `CharIndices` | no |
| `RangeIter[T]` for every integer type | only `i8`, `u8`, `i16`, `u16` |

8. r[std-iter.double-ended.range] Range reversal preserves inclusive bounds, handles empty and full-domain ranges, and never steps past a type's minimum or maximum.
9. r[std-iter.double-ended.text] Text reversal yields Unicode scalars rather than bytes, and `CharIndices` retains offsets in the original string.
10. r[std-iter.double-ended.drains] A partially consumed drain removes its entire selected range, drops unread owned items, and restores the original unselected tail.
11. r[std-iter.double-ended.forwarding] `&mut I`, `*mut I`, and `ByRef[I]` forward both traits when `I` implements them, sharing its progress.
12. r[std-iter.double-ended.erased] The inherent `by_ref` on a mutable erased double ended cursor returns a forwarding `DynDoubleEndedIterator[T]`. Both `by_ref` and the trait method `rev` share the original cursor’s progress.
13. r[std-iter.double-ended.adapters] Adapter implementations follow the table, preserving callback order in the requested direction and never buffering the sequence.

| Adapter | Double ended when | Exact when |
| --- | --- | --- |
| `Rev`, `MapIter` | source is double ended | source is exact |
| `Filter`, `FilterMap` | source is double ended | never |
| `Enumerate`, `Skip`, `Take` | source is double ended and exact | source is exact |
| `Zip` | both cursors are double ended and exact | both cursors are exact |
| `Chain` | both cursors are double ended | never |
| `FlatMap` | outer and produced cursors are double ended | never |

14. r[std-iter.double-ended.enumerate] Reverse enumeration yields each item's original forward index, including after mixed front and back advancement.
15. r[std-iter.double-ended.selection] Reversing `Skip`, `Take`, or `Zip` reverses the selected forward sequence, discarding unselected prefixes or tails only when advancement requires it.
16. r[std-iter.double-ended.flat-map] `FlatMap` retains partially consumed front and back inner cursors, joining them when the outer cursor ends.
17. r[std-iter.double-ended.cost] Reversal construction uses constant space and time; traversal work is proportional to advanced or discarded source items, with at most four bytes per scalar.
18. r[std-iter.double-ended.zip-advance] After aligning lengths, `Zip.next_back` calls `next_back` once on each cursor, left before right, even when exhausted.
19. r[std-iter.double-ended.noncopy-produced] Conditional adapter implementations accept non-copyable source and produced cursor types when they meet the required traits.

> **Why.** Rust's `DoubleEndedIterator` shares front and back progress without
> buffering. Exact counts let `take`, `skip`, and `zip` select the same
> sequence from either end. A wide inclusive range can exceed `usize`, so
> it cannot promise an exact representable count.

## Range Stepping

Integer ranges provide direct stepping without visiting skipped integers.

```text complete std/iter/range-stepping/range-step-by.hd
pub fn main() -> void $ Console:
    for index in (0..10).step_by(2):
        println(index)
```

1. r[std-iter.range-step.bounded-method] `Range[T]` and `RangeIter[T]`, for every `T < Integer`, have `step_by(self, step: usize) -> std.ops.RangeStepBy[T]`.
2. r[std-iter.range-step.from-method] `RangeFrom[T]` and `RangeFromIter[T]`, for every `T < Integer`, have `step_by(self, step: usize) -> std.ops.RangeFromStepBy[T]`.
3. r[std-iter.range-step.values] Each cursor implements `Iterator[T]`, yielding the source's first remaining item and then every `step`th item in source order.
4. r[std-iter.range-step.zero] A zero `step` panics when `step_by` is called, including on an empty range. Panic: `explicit-panic`.
5. r[std-iter.range-step.lazy] Calling `step_by` stores its source and stride without advancing the source or allocating a collection.
6. r[std-iter.range-step.bounded-end] Bounded and inclusive stepping yields only source items, stops at the source's end, and stays exhausted without overflowing or wrapping.
7. r[std-iter.range-step.unbounded-overflow] Unbounded stepping keeps the source's [overflow rule](../lang/06-control-flow.md#r-flow.for.range.from-overflow): stepping beyond the integer maximum panics in debug and test builds, and wraps in release. Panic: `integer-overflow`.
8. r[std-iter.range-step.work] Each `next` does constant work independent of the stride and numeric span, with constant-size cursor storage.
9. r[std-iter.range-rev] `Range[T]`, for every `T < Integer`, has `rev(self) -> Rev[RangeIter[T], T]`. `(a..b).rev()` is `(a..b).into_iter().rev()`: the range's integers from the last to the first.

> **Why.** The adapter selects every `step`th source item; it does not add
> an end to an unbounded range. Bounded ranges must stop without wrapping,
> while unbounded ranges retain their existing build-profile behavior.

## Stepping, Scanning And Inspecting

These lazy adapters follow Rust's `Iterator` methods of the same names.
Each returns a named struct holding its source and its state, as
[`std-iter.adapter.named-layout`](#r-std-iter.adapter.named-layout) states:

```text complete std/iter/stepping-scanning-and-inspecting/iter-lazy-adapters.hd
fn running_totals(values: List[i32]) -> List[i32]:
    values.into_iter().scan(0, fn(total: &mut i32, value: i32) -> i32?:
        *total += value
        .Some(*total)
    ).collect()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-iter.step-by] `step_by` | `fn step_by(self, step: usize) -> StepBy[Self, T]` | the first item, then every `step`th item after it |
| r[std-iter.fuse] `fuse` | `fn fuse(self) -> Fuse[Self, T]` | the items of `self` up to its first `.None`, and `.None` from then on |
| r[std-iter.scan] `scan` | `fn scan[S, U, F < FnMut(&mut S, T) -> U?](self, initial: S, step: F) -> Scan[Self, T, S, U, F]` | `step(&mut state, item)` for each item, with `state` starting at `initial`, until a step returns `.None` |
| r[std-iter.skip-while] `skip_while` | `fn skip_while[F < FnMut(&T) -> bool](self, skip: F) -> SkipWhile[Self, T, F]` | the items from the first one `skip` rejects onward |
| r[std-iter.map-while] `map_while` | `fn map_while[U, F < FnMut(T) -> U?](self, transform: F) -> MapWhile[Self, T, U, F]` | `transform(item)` for each item, until it returns `.None` |
| r[std-iter.inspect] `inspect` | `fn inspect[F < FnMut(&T) -> void](self, observe: F) -> Inspect[Self, T, F]` | the items of `self`, after `observe(&item)` for each |

1. r[std-iter.step-by.zero] A zero `step` panics when `step_by` is called. Panic: `explicit-panic`.
2. r[std-iter.step-by.range] A range's own `step_by`, in [Range Stepping](#range-stepping), takes precedence over this one.
3. r[std-iter.skip-while.once] `skip_while` calls `skip` only until it first returns `false`, and never again.
4. r[std-iter.scan.unfused] After a step or the source returns `.None`, a later `next` of `scan` or `map_while` reads the source again, as Rust's do. `fuse` makes any cursor stay exhausted.
5. r[std-iter.lazy-adapters.dyn] `dyn Iterator[T]` has each of these adapters too, forwarding as [`std-iter.adapter.dyn-forwarding`](#r-std-iter.adapter.dyn-forwarding) states.

## Searching, Reducing And Comparing

These methods drain or advance a cursor, as Rust's `Iterator` methods of
the same names do:

```text complete std/iter/searching-reducing-and-comparing/iter-search-reduce-compare.hd
fn first_error(values: List[i32]) -> Result[i32, string]:
    let mut cursor = values.into_iter()
    cursor.try_fold(0, fn(total: i32, value: i32) -> Result[i32, string]:
        if value < 0:
            return .Err("negative")
        .Ok(total + value)
    )
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-iter.nth] `nth` | `fn nth(&mut self, n: usize) -> T?` | the item `n` places ahead, after consuming it and the items before it; `.None` when fewer remain |
| r[std-iter.min-by] `min_by` | `fn min_by[F < FnMut(&T, &T) -> Ordering $ R, $ R](self, compare: F) -> T? $ R` | the least item by `compare`, the first of equal ones |
| r[std-iter.max-by] `max_by` | `fn max_by[F < FnMut(&T, &T) -> Ordering $ R, $ R](self, compare: F) -> T? $ R` | the greatest item by `compare`, the last of equal ones |
| r[std-iter.partition] `partition` | `fn partition[C < FromIterator[T], F < FnMut(&T) -> bool $ R, $ R](self, keep: F) -> (C, C) $ R` | a `C` of the items `keep` accepts and a `C` of the rest, each in order |
| r[std-iter.unzip] `unzip` | `fn unzip[A, B, CA < FromIterator[A], CB < FromIterator[B]](self) -> (CA, CB)` for pair items | a `CA` of the first halves and a `CB` of the second halves, in order |
| r[std-iter.try-fold] `try_fold` | `fn try_fold[A, E, F < FnMut(A, T) -> Result[A, E] $ R, $ R](&mut self, initial: A, step: F) -> Result[A, E] $ R` | `.Ok` of the folded total, or the first `.Err` a step returns |
| r[std-iter.find-map] `find_map` | `fn find_map[U, F < FnMut(T) -> U? $ R, $ R](&mut self, transform: F) -> U? $ R` | the first `.Some` that `transform` returns, or `.None` |
| r[std-iter.reduce] `reduce` | `fn reduce[F < FnMut(T, T) -> T $ R, $ R](self, step: F) -> T? $ R` | the items folded with `step`, starting from the first; `.None` for no items |
| r[std-iter.eq] `eq` | `fn eq[J < Iterable[T]](self, other: J) -> bool` for `T < Eq` | whether both yield equal items, as many of each |
| r[std-iter.cmp] `cmp` | `fn cmp[J < Iterable[T]](self, other: J) -> Ordering` for `T < Ord` | the lexicographic order of the items of `self` against those of `other` |
| r[std-iter.is-sorted] `is_sorted` | `fn is_sorted(self) -> bool` for `T < PartialOrd` | whether each item is less than or equal to the next |
| r[std-iter.join] `join` | `fn join(self, separator: string) -> string` for `T < Display` | the text of each item, in order, with `separator` between neighbours; `""` for no items |

1. r[std-iter.stops-early] `nth`, `try_fold`, and `find_map` take `&mut self` and stop at the item that decides the answer, so the items after it stay unread. `eq`, `cmp`, and `is_sorted` also stop at the first item that decides it.
2. r[std-iter.min-by.order] `min_by` and `max_by` call `compare(&best, &item)`, with the best item so far first, as Rust's do.
3. r[std-iter.collect-targets] `partition` and `unzip` build each target like [`collect`](#what-collect-builds), using an expected type or type arguments. hd has no `Extend` trait. Each side gathers items in one growing buffer that moves into its target.
4. r[std-iter.cmp.prefix] `cmp` orders a proper prefix before the longer sequence.
5. r[std-iter.is-sorted.unordered] `is_sorted` is `false` when some adjacent pair is unordered, as a NaN is. It is `true` for no items or one.
6. r[std-iter.search.row] Each method with a callback propagates that callback's requirement row and does not suspend.
7. r[std-iter.search.cost] Each method uses constant iterator state and linear work in the items it visits, apart from the buffers of `partition` and `unzip`.

> **Note.** `cycle`, `flatten`, and `rposition` are not provided. `cycle`
> and `rposition` need a bound on `Self`, which a `where` clause cannot
> state ([`trait.where.subject.error`](../lang/09-traits.md#r-trait.where.subject.error)).
> `flatten` needs the inner item type, which a call cannot infer from a
> `where` bound; `flat_map` with the identity function does the same work.

## Copying And Cloning Borrowed Items

```hd complete
fn copy_items(values: &List[i32]) -> List[i32]:
    values.iter().copied().collect::[List[i32]]()
```

1. r[std-iter.copied.value] For a cursor of shared references to `Copy` values, `copied()` consumes the cursor and returns a lazy `Copied` cursor yielding owned copies.
2. r[std-iter.cloned.value] For a cursor of shared references to `Clone` values, `cloned()` consumes the cursor and returns a lazy `Cloned` cursor yielding owned clones, including non-Copy values.
3. r[std-iter.ref-adapter.lazy] Constructing either adapter neither advances its source nor copies or clones an item.
4. r[std-iter.ref-adapter.next] Each `next` advances the source once: `.Some(reference)` yields its converted owned value, and `.None` remains `.None`.
5. r[std-iter.ref-adapter.double-ended] Each adapter implements `DoubleEndedIterator` when its source does; `next_back` converts the next back item.
6. r[std-iter.ref-adapter.exact-size] `ExactSizeIterator` is forwarded when the source implements it; `len` returns the remaining count without advancing or converting any item.
7. r[std-iter.ref-adapter.clone-cursor] When the source implements `Clone`, cloning the adapter clones only the source at its current position.
