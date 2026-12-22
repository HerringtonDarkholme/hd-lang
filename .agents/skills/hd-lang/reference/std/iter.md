# Module `std.iter`

Transform lazy sequences with iterators.

## Getting an iterator

- Call `iter()` on a collection to borrow its items or `into_iter()` to take them.
- Start with a range such as `(0..10)`.

## Building and running a chain

Adapters return a new iterator. They do no work until something consumes
it. A common chain uses `map` and `filter`, then `collect`, `sum` or `count`.

| Goal | Methods |
|---|---|
| Transform, select or limit items | `map`, `filter`, `take` |
| Pair, number or concatenate items | `zip`, `enumerate`, `chain` |
| Run a reversible iterator backwards | `rev` |
| Consume items to build a result | `collect`, `sum`, `count`, `fold` |
| Consume items to search or test a condition | `find`, `any`, `all` |

A `for` loop also consumes an iterator. Iterators make one pass.
Once exhausted, they are empty.

## Implementing an iterator

Implement `std.iter.Iterator.next` for your type. Return one item at a time
and `.None` when finished. The other iterator methods come with it.

## Examples

```hd
use std.iter.{Iterable, Iterator}

evens := (0..10).into_iter().filter(fn(n): *n % 2 == 0).map(fn(n): n * 3).collect::[List[i32]]()
assert_equal(evens, [0, 6, 12, 18, 24])

lengths := ["a", "bb", "ccc"].iter().map(fn(word): word.len()).sum::[usize]()
assert_equal(lengths, 6)
```

## `ByRef`

```hd
pub struct ByRef[I]:
    # private fields omitted
```

A cursor that borrows another cursor and shares its progress.

- `impl Iterator[T] for ByRef[I]`
- `impl DoubleEndedIterator[T] for ByRef[I]`
- `impl ExactSizeIterator[T] for ByRef[I]`

## `Peekable`

```hd
pub struct Peekable[I < Iterator[T], T]:
    # private fields omitted
```

A cursor with one cached next result, including a cached exhausted result.

### `Peekable.peek`

```hd
pub fn peek(&mut self) -> (&T)?
```

Returns a reference to the next item without consuming it, or `.None` at
the end.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = [5, 6].iter().copied().peekable()
assert_equal(source.peek().copied(), .Some(5))
assert_equal(source.peek().copied(), .Some(5))
```

### `Peekable.next_if`

```hd
pub fn next_if[F < FnMut(&T) -> bool](&mut self, mut predicate: F) -> T?
```

Consumes and returns the next item only when `predicate` accepts it.

Use it in a parser to read a run of matching items.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = [1, 2, 9].iter().copied().peekable()
assert_equal(source.next_if(fn(n): *n < 5), .Some(1))
assert_equal(source.next_if(fn(n): *n < 5), .Some(2))
assert_equal(source.next_if(fn(n): *n < 5), .None)
```

- `impl Iterator[T] for Peekable[I, T]`

## `DynIterator`

```hd
pub struct DynIterator[T]:
    # private fields omitted
```

A concrete cursor forwarding to an erased iterator reference.

- `impl Iterator[T] for DynIterator[T]`

## `StepBy`

```hd
pub struct StepBy[I < Iterator[T], T]:
    # private fields omitted
```

A cursor yielding the first item of its source, then every `skip + 1`th.

- `impl Iterator[T] for StepBy[I, T]`

## `Fuse`

```hd
pub struct Fuse[I < Iterator[T], T]:
    # private fields omitted
```

A cursor that stays exhausted after its source's first `.None`.

- `impl Iterator[T] for Fuse[I, T]`

## `Scan`

```hd
pub struct Scan[I < Iterator[T], T, S, U, F < FnMut(&mut S, T) -> U?]:
    # private fields omitted
```

A cursor threading a state through `step` for each source item.

- `impl Iterator[U] for Scan[I, T, S, U, F]`

## `SkipWhile`

```hd
pub struct SkipWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

A cursor skipping a leading run of items its callback accepts.

- `impl Iterator[T] for SkipWhile[I, T, F]`

## `MapWhile`

```hd
pub struct MapWhile[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]:
    # private fields omitted
```

A cursor mapping items while its callback returns `.Some`.

- `impl Iterator[U] for MapWhile[I, T, U, F]`

## `Inspect`

```hd
pub struct Inspect[I < Iterator[T], T, F < FnMut(&T) -> void = fn(&T) -> void]:
    # private fields omitted
```

A cursor that shows each item to a callback before yielding it.

- `impl Iterator[T] for Inspect[I, T, F]`

## `FromFn`

```hd
pub struct FromFn[T, F < FnMut() -> T? = fn() -> T?]:
    # private fields omitted
```

An iterator built by `std.iter.from_fn`: it calls a closure for each item.

- `impl Iterator[T] for FromFn[T, F]`

## `Copied`

```hd
pub struct Copied[I < Iterator[R], R, U < Copy]:
    # private fields omitted
```

A lazy cursor returning owned copied values from borrowed items.

- `impl Iterator[U] for Copied[I, R, U]`
- `impl DoubleEndedIterator[U] for Copied[I, R, U]`
- `impl ExactSizeIterator[U] for Copied[I, R, U]`
- `impl Clone for Copied[I, R, U]`

## `Cloned`

```hd
pub struct Cloned[I < Iterator[R], R, U < Clone]:
    # private fields omitted
```

A lazy cursor returning owned cloned values from borrowed items.

- `impl Iterator[U] for Cloned[I, R, U]`
- `impl DoubleEndedIterator[U] for Cloned[I, R, U]`
- `impl ExactSizeIterator[U] for Cloned[I, R, U]`
- `impl Clone for Cloned[I, R, U]`

## `MapIter`

```hd
pub struct MapIter[I < Iterator[T], T, U, F < FnMut(T) -> U = fn(T) -> U]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.map`: it applies a function to each item.

- `impl Iterator[U] for MapIter[I, T, U, F]`
- `impl DoubleEndedIterator[U] for MapIter[I, T, U, F]`
- `impl ExactSizeIterator[U] for MapIter[I, T, U, F]`

## `FilterMap`

```hd
pub struct FilterMap[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]:
    # private fields omitted
```

A lazy cursor yielding the present results of a value-consuming callback.

- `impl Iterator[U] for FilterMap[I, T, U, F]`
- `impl DoubleEndedIterator[U] for FilterMap[I, T, U, F]`

## `Filter`

```hd
pub struct Filter[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.filter`: it yields the items a test accepts.

- `impl Iterator[T] for Filter[I, T, F]`
- `impl DoubleEndedIterator[T] for Filter[I, T, F]`

## `Take`

```hd
pub struct Take[I < Iterator[T], T]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.take`: it yields at most a number of items.

- `impl Iterator[T] for Take[I, T]`
- `impl DoubleEndedIterator[T] for Take[I, T]`
- `impl ExactSizeIterator[T] for Take[I, T]`

## `Enumerate`

```hd
pub struct Enumerate[I < Iterator[T], T]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.enumerate`: it yields each item with its index.

- `impl Iterator[(usize, T)] for Enumerate[I, T]`
- `impl DoubleEndedIterator[(usize, T)] for Enumerate[I, T]`
- `impl ExactSizeIterator[(usize, T)] for Enumerate[I, T]`

## `Skip`

```hd
pub struct Skip[I < Iterator[T], T]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.skip`: it drops a number of leading items.

- `impl Iterator[T] for Skip[I, T]`
- `impl DoubleEndedIterator[T] for Skip[I, T]`
- `impl ExactSizeIterator[T] for Skip[I, T]`

## `TakeWhile`

```hd
pub struct TakeWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.take_while`: it yields items until a test first fails.

- `impl Iterator[T] for TakeWhile[I, T, F]`

## `Zip`

```hd
pub struct Zip[I < Iterator[T], T, U, J < Iterable[U]]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.zip`: it yields pairs from two sources.

- `impl Iterator[(T, U)] for Zip[I, T, U, J]`
- `impl DoubleEndedIterator[(T, U)] for Zip[I, T, U, J]`
- `impl ExactSizeIterator[(T, U)] for Zip[I, T, U, J]`

## `Chain`

```hd
pub struct Chain[I < Iterator[T], T, J < Iterable[T]]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.chain`: it yields one source and then another.

- `impl Iterator[T] for Chain[I, T, J]`
- `impl DoubleEndedIterator[T] for Chain[I, T, J]`

## `FlatMap`

```hd
pub struct FlatMap[I < Iterator[T], T, U, J < Iterable[U], F < FnMut(T) -> J = fn(T) -> J]:
    # private fields omitted
```

An iterator returned by `std.iter.Iterator.flat_map`: it yields every item of each mapped collection.

- `impl Iterator[U] for FlatMap[I, T, U, J, F]`
- `impl DoubleEndedIterator[U] for FlatMap[I, T, U, J, F]`

## `Rev`

```hd
pub struct Rev[I, T]:
    # private fields omitted
```

A lazy reversal of a double-ended cursor.

- `impl Iterator[T] for Rev[I, T]`
- `impl DoubleEndedIterator[T] for Rev[I, T]`
- `impl ExactSizeIterator[T] for Rev[I, T]`

## `DynDoubleEndedIterator`

```hd
pub struct DynDoubleEndedIterator[T]:
    # private fields omitted
```

An iterator that runs from either end, behind a `dyn` reference.

- `impl Iterator[T] for DynDoubleEndedIterator[T]`
- `impl DoubleEndedIterator[T] for DynDoubleEndedIterator[T]`

## `OptionIter`

```hd
pub struct OptionIter[T]:
    # private fields omitted
```

A cursor yielding an optional's payload once, if present.

- `impl Iterator[T] for OptionIter[T]`
- `impl DoubleEndedIterator[T] for OptionIter[T]`
- `impl ExactSizeIterator[T] for OptionIter[T]`

## `Iterator`

```hd
pub trait Iterator[T]:
    fn next(&mut self) -> T?
    fn size_hint(&self) -> (usize, usize?)
    fn sum[S < Sum[T]](self) -> S
    fn product[P < Product[T]](self) -> P
    fn by_ref(*mut self) -> ByRef[Self]
    fn peekable(self) -> Peekable[Self, T]
    fn map[U, F < FnMut(T) -> U](self, transform: F) -> MapIter[Self, T, U, F]
    fn copied[U < Copy](self) -> Copied[Self, T, U] where T < CopyItem[U]
    fn cloned[U < Clone](self) -> Cloned[Self, T, U] where T < CloneItem[U]
    fn filter[F < FnMut(&T) -> bool](self, keep: F) -> Filter[Self, T, F]
    fn filter_map[U, F < FnMut(T) -> U?](self, transform: F) -> FilterMap[Self, T, U, F]
    fn take(self, count: usize) -> Take[Self, T]
    fn enumerate(self) -> Enumerate[Self, T]
    fn skip(self, count: usize) -> Skip[Self, T]
    fn take_while[F < FnMut(&T) -> bool](self, keep: F) -> TakeWhile[Self, T, F]
    fn zip[U, J < Iterable[U]](self, other: J) -> Zip[Self, T, U, J]
    fn chain[J < Iterable[T]](self, other: J) -> Chain[Self, T, J]
    fn flat_map[U, J < Iterable[U], F < FnMut(T) -> J](
        self,
        transform: F,
    ) -> FlatMap[Self, T, U, J, F]
    fn any[F < FnMut(&T) -> bool](self, mut test: F) -> bool
    fn all[F < FnMut(&T) -> bool](self, mut test: F) -> bool
    fn find[F < FnMut(&T) -> bool](self, mut test: F) -> T?
    fn last(self) -> T?
    fn position[F < FnMut(T) -> bool $ R, $ R](&mut self, mut test: F) -> usize? $ R
    fn for_each[F < FnMut(T) -> void $ R, $ R](self, mut visit: F) -> void $ R
    fn count(self) -> usize
    fn min(self) -> T? where T < Ord
    fn max(self) -> T? where T < Ord
    fn fold[A, F < FnMut(A, T) -> A $ R, $ R](self, initial: A, mut step: F) -> A $ R
    fn collect[C < FromIterator[T]](self) -> C
    fn step_by(self, step: usize) -> StepBy[Self, T]
    fn fuse(self) -> Fuse[Self, T]
    fn scan[S, U, F < FnMut(&mut S, T) -> U?](self, initial: S, step: F) -> Scan[Self, T, S, U, F]
    fn skip_while[F < FnMut(&T) -> bool](self, skip: F) -> SkipWhile[Self, T, F]
    fn map_while[U, F < FnMut(T) -> U?](self, transform: F) -> MapWhile[Self, T, U, F]
    fn inspect[F < FnMut(&T) -> void](self, observe: F) -> Inspect[Self, T, F]
    fn nth(&mut self, n: usize) -> T?
    fn min_by[F < FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
    fn max_by[F < FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
    fn partition[C < FromIterator[T], F < FnMut(&T) -> bool $ R, $ R](
        self,
        mut keep: F,
    ) -> (C, C) $ R
    fn unzip[A, B, CA < FromIterator[A], CB < FromIterator[B]](
        self,
    ) -> (CA, CB) where T < PairItem[A, B]
    fn try_fold[A, E, F < FnMut(A, T) -> Result[A, E] $ R, $ R](
        &mut self,
        initial: A,
        mut step: F,
    ) -> Result[A, E] $ R
    fn find_map[U, F < FnMut(T) -> U? $ R, $ R](&mut self, mut transform: F) -> U? $ R
    fn reduce[F < FnMut(T, T) -> T $ R, $ R](self, mut step: F) -> T? $ R
    fn eq[J < Iterable[T]](self, other: J) -> bool where T < Eq
    fn cmp[J < Iterable[T]](self, other: J) -> Ordering where T < Ord
    fn is_sorted(self) -> bool where T < PartialOrd
```

A source of items, produced one at a time by `std.iter.Iterator.next`.

`next` returns `.Some(item)` until the iterator is exhausted, then `.None`.
Implement it for your own type and all the provided methods work on it. The
methods fall into three groups. Adapters such as `map`, `filter`, `take`,
`skip`, `zip`, `chain` and `enumerate` are lazy and return a new iterator.
Consumers such as `collect`, `sum`, `fold`, `count`, `find`, `any` and `all`
run it. Peeking and stepping helpers such as `peekable`, `step_by` and `nth`
control how it advances.

### Examples

```hd
use std.iter.Iterator

struct Countdown:
    left: i32

impl Iterator[i32] for Countdown:
    fn next(&mut self) -> i32?:
        if self.left == 0:
            return .None
        self.left -= 1
        .Some(self.left + 1)

assert_equal(Countdown { left: 3 }.collect::[List[i32]](), [3, 2, 1])
```

### `Iterator.next`

```hd
fn next(&mut self) -> T?
```

Advances the iterator and returns the next item, or `.None` if exhausted.

### `Iterator.size_hint`

```hd
fn size_hint(&self) -> (usize, usize?)
```

Returns bounds on how many items remain: a lower bound and an upper
bound that may be unknown.

Use it only to reserve capacity; do not rely on it for correctness.

#### Examples

```hd
use std.iter.{Iterator}

let source = [1, 2, 3].iter()
assert_equal(source.size_hint(), (3, .Some(3)))
```

### `Iterator.sum`

```hd
fn sum[S < Sum[T]](self) -> S
```

Adds up the items.

Name the result type: `sum::[i32]()`. An empty iterator sums to zero.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal([1, 2, 3].iter().copied().sum::[i32](), 6)
assert_equal((1..5).into_iter().sum::[i32](), 10)
```

### `Iterator.product`

```hd
fn product[P < Product[T]](self) -> P
```

Multiplies the items together.

An empty iterator gives one.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..5).into_iter().product::[i32](), 24)
```

### `Iterator.by_ref`

```hd
fn by_ref(*mut self) -> ByRef[Self]
```

Borrows the iterator, so an adapter can take some items and leave the
rest.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

source := box((1..6).into_iter())
firsts := source.by_ref().take(2).collect::[List[i32]]()
rest := source.collect::[List[i32]]()
assert_equal(firsts, [1, 2])
assert_equal(rest, [3, 4, 5])
```

### `Iterator.peekable`

```hd
fn peekable(self) -> Peekable[Self, T]
```

Returns an iterator that can look at the next item without consuming it.

Use it for parsers that decide what to do from the upcoming item.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = [1, 2].iter().copied().peekable()
assert_equal(source.peek().copied(), .Some(1))
assert_equal(source.next(), .Some(1))
```

### `Iterator.map`

```hd
fn map[U, F < FnMut(T) -> U](self, transform: F) -> MapIter[Self, T, U, F]
```

Returns an iterator of `transform(item)` for each item.

It is lazy: nothing runs until the result is consumed. To keep only some
items as well, use `std.iter.Iterator.filter_map`.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

doubled := (1..4).into_iter().map(fn(n): n * 2).collect::[List[i32]]()
assert_equal(doubled, [2, 4, 6])
```

### `Iterator.copied`

```hd
fn copied[U < Copy](self) -> Copied[Self, T, U] where T < CopyItem[U]
```

Returns an iterator that copies each borrowed item into an owned value.

Use it after `iter()` on a list of copyable values such as numbers.

#### Examples

```hd
use std.iter.{Iterator}

assert_equal([1, 2].iter().copied().sum::[i32](), 3)
```

### `Iterator.cloned`

```hd
fn cloned[U < Clone](self) -> Cloned[Self, T, U] where T < CloneItem[U]
```

Returns an iterator that clones each borrowed item into an owned value.

Use it after `iter()` on a list of strings or other values that need a
clone.

#### Examples

```hd
use std.iter.{Iterator}

names := ["a", "b"].iter().cloned().collect::[List[string]]()
assert_equal(names, ["a", "b"])
```

### `Iterator.filter`

```hd
fn filter[F < FnMut(&T) -> bool](self, keep: F) -> Filter[Self, T, F]
```

Returns an iterator of the items that `keep` accepts.

The test receives a reference to each item. It is lazy.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

big := (1..8).into_iter().filter(fn(n): *n > 5).collect::[List[i32]]()
assert_equal(big, [6, 7])
```

### `Iterator.filter_map`

```hd
fn filter_map[U, F < FnMut(T) -> U?](self, transform: F) -> FilterMap[Self, T, U, F]
```

Returns an iterator of the values `transform` produces, skipping the
items for which it gives `.None`.

Use it to parse or look up items and drop the failures in one step.

#### Examples

```hd
use std.iter.{Iterator}

numbers := ["1", "x", "3"].iter().filter_map(fn(text): text.parse::[i32]().ok()).collect::[List[i32]]()
assert_equal(numbers, [1, 3])
```

### `Iterator.take`

```hd
fn take(self, count: usize) -> Take[Self, T]
```

Returns an iterator of at most the first `count` items.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..100).into_iter().take(3).collect::[List[i32]](), [0, 1, 2])
```

### `Iterator.enumerate`

```hd
fn enumerate(self) -> Enumerate[Self, T]
```

Returns an iterator of `(index, item)` pairs, counting from zero.

#### Examples

```hd
use std.iter.{Iterator}

pairs := ["a", "b"].iter().enumerate().map(fn(pair): "${pair._0}${pair._1}").collect::[List[string]]()
assert_equal(pairs, ["0a", "1b"])
```

### `Iterator.skip`

```hd
fn skip(self, count: usize) -> Skip[Self, T]
```

Returns an iterator that drops the first `count` items.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..5).into_iter().skip(3).collect::[List[i32]](), [3, 4])
```

### `Iterator.take_while`

```hd
fn take_while[F < FnMut(&T) -> bool](self, keep: F) -> TakeWhile[Self, T, F]
```

Returns an iterator of the items until `keep` first rejects one.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..10).into_iter().take_while(fn(n): *n < 4).collect::[List[i32]](), [1, 2, 3])
```

### `Iterator.zip`

```hd
fn zip[U, J < Iterable[U]](self, other: J) -> Zip[Self, T, U, J]
```

Returns an iterator of pairs from this iterator and `other`, ending when
either ends.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

pairs := (1..4).into_iter().zip(["a", "b"]).collect::[List[(i32, string)]]()
assert_equal(pairs, [(1, "a"), (2, "b")])
```

### `Iterator.chain`

```hd
fn chain[J < Iterable[T]](self, other: J) -> Chain[Self, T, J]
```

Returns an iterator of this iterator's items followed by those of
`other`.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..3).into_iter().chain(5..7).collect::[List[i32]](), [1, 2, 5, 6])
```

### `Iterator.flat_map`

```hd
fn flat_map[U, J < Iterable[U], F < FnMut(T) -> J](
    self,
    transform: F,
) -> FlatMap[Self, T, U, J, F]
```

Transforms each item into an iterable and yields its items in order.

Each call to `next` draws from the current iterable until it runs out.
Empty iterables are skipped. The next source item is transformed only
when another result is needed.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal(
    [[1, 2], [], [3]].into_iter()
        .flat_map(fn(row: List[usize]) -> List[usize]: row)
        .collect::[List[usize]](),
    [1, 2, 3],
)
```

### `Iterator.any`

```hd
fn any[F < FnMut(&T) -> bool](self, mut test: F) -> bool
```

Tells whether `test` accepts at least one item, stopping at the first.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert((1..5).into_iter().any(fn(n): *n == 3))
assert(!(1..5).into_iter().any(fn(n): *n == 9))
```

### `Iterator.all`

```hd
fn all[F < FnMut(&T) -> bool](self, mut test: F) -> bool
```

Tells whether `test` accepts every item, stopping at the first it
rejects.

An empty iterator gives true.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert((1..5).into_iter().all(fn(n): *n > 0))
assert(!(1..5).into_iter().all(fn(n): *n > 1))
```

### `Iterator.find`

```hd
fn find[F < FnMut(&T) -> bool](self, mut test: F) -> T?
```

Returns the first item `test` accepts, or `.None`.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..9).into_iter().find(fn(n): *n * *n > 20), .Some(5))
```

### `Iterator.last`

```hd
fn last(self) -> T?
```

Returns the final item, or `.None` when there are none.

It reads every item to get there.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..4).into_iter().last(), .Some(3))
```

### `Iterator.position`

```hd
fn position[F < FnMut(T) -> bool $ R, $ R](&mut self, mut test: F) -> usize? $ R
```

Returns the index of the first item `test` accepts, counting from the
current position.

The iterator continues after that item.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut source = (10..20).into_iter()
assert_equal(source.position(fn(n): n == 13), .Some(3))
```

### `Iterator.for_each`

```hd
fn for_each[F < FnMut(T) -> void $ R, $ R](self, mut visit: F) -> void $ R
```

Calls `visit` on every item, in order.

A `for` loop does the same and reads better when the body is long.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut total = 0
(1..4).into_iter().for_each(fn(n): total += n)
assert_equal(total, 6)
```

### `Iterator.count`

```hd
fn count(self) -> usize
```

Returns how many items there are, consuming the iterator.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..7).into_iter().filter(fn(n): *n % 2 == 0).count(), 4)
```

### `Iterator.min`

```hd
fn min(self) -> T? where T < Ord
```

Returns the smallest item, or `.None` when empty; among equals, the
first.

#### Examples

```hd
use std.iter.{Iterator}

assert_equal([3, 1, 2].iter().copied().min(), .Some(1))
```

### `Iterator.max`

```hd
fn max(self) -> T? where T < Ord
```

Returns the largest item, or `.None` when empty; among equals, the last.

#### Examples

```hd
use std.iter.{Iterator}

assert_equal([3, 1, 2].iter().copied().max(), .Some(3))
```

### `Iterator.fold`

```hd
fn fold[A, F < FnMut(A, T) -> A $ R, $ R](self, initial: A, mut step: F) -> A $ R
```

Combines the items into one value, starting from `initial` and applying
`step(accumulator, item)`.

Use it for any reduction that `std.iter.Iterator.sum` and `std.iter.Iterator.count` do not cover.

#### Examples

```hd
use std.iter.{Iterator}

text := ["a", "b", "c"].iter().fold("", fn(acc, item): acc + *item)
assert_equal(text, "abc")
```

### `Iterator.collect`

```hd
fn collect[C < FromIterator[T]](self) -> C
```

Gathers the items into a collection, such as a `List`, `Set` or `Map`.

Name the target type with `collect::[List[i32]]()`, or let an annotated
binding decide it.

#### Examples

```hd
use std.iter.{Iterable, Iterator}
use std.collections.Set

let squares: List[i32] = (1..4).into_iter().map(fn(n): n * n).collect()
assert_equal(squares, [1, 4, 9])
unique := [1, 1, 2].iter().copied().collect::[Set[i32]]()
assert_equal(unique.len(), 2)
```

### `Iterator.step_by`

```hd
fn step_by(self, step: usize) -> StepBy[Self, T]
```

Returns an iterator of the first item, then every `step`th item after
it.

#### Panics

Panics when `step` is zero.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..10).into_iter().step_by(3).collect::[List[i32]](), [0, 3, 6, 9])
```

### `Iterator.fuse`

```hd
fn fuse(self) -> Fuse[Self, T]
```

Returns an iterator that keeps returning `.None` once the source has.

Use it when the source may start producing items again after ending.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut source = (0..1).into_iter().fuse()
assert_equal(source.next(), .Some(0))
assert_equal(source.next(), .None)
assert_equal(source.next(), .None)
```

### `Iterator.scan`

```hd
fn scan[S, U, F < FnMut(&mut S, T) -> U?](self, initial: S, step: F) -> Scan[Self, T, S, U, F]
```

Returns an iterator of `step(&mut state, item)`, keeping a state between
items, until a step gives `.None`.

Use it for running totals.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

fn running(sum: &mut i32, n: i32) -> i32?:
    *sum += n
    .Some(*sum)

totals := (1..5).into_iter().scan(0, running).collect::[List[i32]]()
assert_equal(totals, [1, 3, 6, 10])
```

### `Iterator.skip_while`

```hd
fn skip_while[F < FnMut(&T) -> bool](self, skip: F) -> SkipWhile[Self, T, F]
```

Returns an iterator that drops the leading items `skip` accepts, then
yields the rest.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..7).into_iter().skip_while(fn(n): *n < 4).collect::[List[i32]](), [4, 5, 6])
```

### `Iterator.map_while`

```hd
fn map_while[U, F < FnMut(T) -> U?](self, transform: F) -> MapWhile[Self, T, U, F]
```

Returns an iterator of `transform(item)` that ends at the first `.None`.

#### Examples

```hd
use std.iter.{Iterator}

numbers := ["1", "2", "x", "4"].iter().map_while(fn(t): t.parse::[i32]().ok()).collect::[List[i32]]()
assert_equal(numbers, [1, 2])
```

### `Iterator.inspect`

```hd
fn inspect[F < FnMut(&T) -> void](self, observe: F) -> Inspect[Self, T, F]
```

Returns an iterator that shows each item to `observe` before yielding
it.

Use it to print or log in the middle of a chain.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut seen = 0
total := (1..4).into_iter().inspect(fn(n): seen += *n).sum::[i32]()
assert_equal(total, 6)
assert_equal(seen, 6)
```

### `Iterator.nth`

```hd
fn nth(&mut self, n: usize) -> T?
```

Returns the item `n` places ahead, using up that item and the ones
before it.

`nth(0)` is `next()`. Returns `.None` when fewer than `n + 1` items
remain.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut source = (10..20).into_iter()
assert_equal(source.nth(2), .Some(12))
assert_equal(source.next(), .Some(13))
```

### `Iterator.min_by`

```hd
fn min_by[F < FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
```

Returns the least item by `compare`, or `.None` when empty; among
equals, the first.

#### Examples

```hd
use std.iter.{Iterator}

shortest := ["bb", "a", "ccc"].iter().min_by(fn(a, b): a.len().cmp(&b.len()))
assert_equal(shortest.copied(), .Some("a"))
```

### `Iterator.max_by`

```hd
fn max_by[F < FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
```

Returns the greatest item by `compare`, or `.None` when empty; among
equals, the last.

#### Examples

```hd
use std.iter.{Iterator}

longest := ["bb", "a", "ccc"].iter().max_by(fn(a, b): a.len().cmp(&b.len()))
assert_equal(longest.copied(), .Some("ccc"))
```

### `Iterator.partition`

```hd
fn partition[C < FromIterator[T], F < FnMut(&T) -> bool $ R, $ R](
    self,
    mut keep: F,
) -> (C, C) $ R
```

Two collections: the items `keep` accepts, and the rest, each in order.

### `Iterator.unzip`

```hd
fn unzip[A, B, CA < FromIterator[A], CB < FromIterator[B]](
    self,
) -> (CA, CB) where T < PairItem[A, B]
```

Two collections: the first and the second halves of each pair item, in order.

### `Iterator.try_fold`

```hd
fn try_fold[A, E, F < FnMut(A, T) -> Result[A, E] $ R, $ R](
    &mut self,
    initial: A,
    mut step: F,
) -> Result[A, E] $ R
```

Folds items with `step` until it returns `.Err`, which it returns at once; the rest stay unread.

### `Iterator.find_map`

```hd
fn find_map[U, F < FnMut(T) -> U? $ R, $ R](&mut self, mut transform: F) -> U? $ R
```

Returns the first `.Some` that `transform` produces, without reading the
rest.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = ["a", "7", "8"].iter()
assert_equal(source.find_map(fn(t): t.parse::[i32]().ok()), .Some(7))
```

### `Iterator.reduce`

```hd
fn reduce[F < FnMut(T, T) -> T $ R, $ R](self, mut step: F) -> T? $ R
```

Combines the items with `step`, starting from the first; `.None` when
empty.

Use it instead of `std.iter.Iterator.fold` when there is no natural starting value.

#### Examples

```hd
use std.iter.{Iterator}

fn larger(a: i32, b: i32) -> i32:
    if a > b: a else: b

assert_equal([3, 9, 4].iter().copied().reduce(larger), .Some(9))
```

### `Iterator.eq`

```hd
fn eq[J < Iterable[T]](self, other: J) -> bool where T < Eq
```

Tells whether this iterator and `other` yield equal items, the same
number of them.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert((1..4).into_iter().eq([1, 2, 3]))
```

### `Iterator.cmp`

```hd
fn cmp[J < Iterable[T]](self, other: J) -> Ordering where T < Ord
```

The lexicographic order of the items of `self` against those of `other`.

### `Iterator.is_sorted`

```hd
fn is_sorted(self) -> bool where T < PartialOrd
```

Tells whether each item is less than or equal to the next.

#### Examples

```hd
use std.iter.{Iterator}

assert([1, 2, 2, 5].iter().copied().is_sorted())
assert(![2, 1].iter().copied().is_sorted())
```

## `Sum`

```hd
pub trait Sum[T]:
    fn sum[I < Iterator[T]](items: I) -> Self
```

A total built from the items of a cursor.

## `Product`

```hd
pub trait Product[T]:
    fn product[I < Iterator[T]](items: I) -> Self
```

A product built from the items of a cursor.

## `FromIterator`

```hd
pub trait FromIterator[T]:
    fn from_iter[I < Iterator[T]](items: I) -> Self
```

What `collect` builds: a target that gathers items of `T`.

## `FromListLiteral`

```hd
pub trait FromListLiteral[T]:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_push(&mut self, item: T) -> void
    fn literal_extend[I < Iterable[T]](&mut self, items: I) -> void
    fn literal_extend_run(&mut self, run: Run[T]) -> void
```

A type a list literal builds: an empty value with room for the written
items, then each item and each spread in order.

### `FromListLiteral.literal_with_capacity`

```hd
fn literal_with_capacity(capacity: usize) -> Self
```

An empty value with room for `capacity` written items.

### `FromListLiteral.literal_push`

```hd
fn literal_push(&mut self, item: T) -> void
```

Adds one written item at the end.

### `FromListLiteral.literal_extend`

```hd
fn literal_extend[I < Iterable[T]](&mut self, items: I) -> void
```

Adds a spread's items at the end, in order: by default, one
`std.iter.FromListLiteral.literal_push` each.

### `FromListLiteral.literal_extend_run`

```hd
fn literal_extend_run(&mut self, run: Run[T]) -> void
```

Moves a run's items in at the end, in order: by default, one
`std.iter.FromListLiteral.literal_push` each. A host boundary builds a decoded sequence
through it, so a contiguous collection moves them in one copy.

## `FromMapLiteral`

```hd
pub trait FromMapLiteral[K, V]:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_insert(&mut self, key: K, value: V) -> void
```

A type a map literal builds: an empty value with room for the written
entries, then each entry in order.

### `FromMapLiteral.literal_with_capacity`

```hd
fn literal_with_capacity(capacity: usize) -> Self
```

An empty value with room for `capacity` written entries.

### `FromMapLiteral.literal_insert`

```hd
fn literal_insert(&mut self, key: K, value: V) -> void
```

Adds one written entry; a later entry with an equal key wins.

## `Iterable`

```hd
pub trait Iterable[T]:
    type IntoIter < Iterator[T]
    fn into_iter(self) -> Self::IntoIter
```

What `for` iterates: a type whose `std.iter.Iterable.into_iter` returns its cursor type `IntoIter`, an iterator of its items.

## `DoubleEndedIterator`

```hd
pub trait DoubleEndedIterator[T] < Iterator[T]:
    fn next_back(&mut self) -> T?
    fn rev(self) -> Rev[Self, T]
```

A cursor whose front and back share the same remaining sequence.

### `DoubleEndedIterator.rev`

```hd
fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.

## `ExactSizeIterator`

```hd
pub trait ExactSizeIterator[T] < Iterator[T]:
    fn len(&self) -> usize
```

A cursor with a constant-time exact remaining item count.

## `from_fn`

```hd
pub fn from_fn[T, F < FnMut() -> T?](step: F) -> FromFn[T, F]
```

Returns an iterator that calls `step` for each item, ending at the first
`.None`.

Use it for a sequence a closure can produce, such as reading until empty.

### Examples

```hd
use std.iter.{Iterator, from_fn}

let mut n = 0
source := from_fn(fn() -> i32?:
    n += 1
    if n < 4: .Some(n) else: .None
)
assert_equal(source.collect::[List[i32]](), [1, 2, 3])
```
