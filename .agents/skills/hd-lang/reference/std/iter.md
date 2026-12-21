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

Implement [`Iterator.next`] for your type. Return one item at a time
and `.None` when finished. The other iterator methods come with it.

## Examples

```hd
use std.iter.{Iterable, Iterator}

evens := (0..10).into_iter().filter(fn(n): *n % 2 == 0).map(fn(n): n * 3).collect::[List[i32]]()
assert_equal(evens, [0, 6, 12, 18, 24])

lengths := ["a", "bb", "ccc"].iter().map(fn(word): word.len()).sum::[usize]()
assert_equal(lengths, 6)
```

<a id="ByRef"></a>
## `ByRef`

```hd
pub struct ByRef[I]:
    # private fields omitted
```

A cursor that borrows another cursor and shares its progress.

`impl[I] ByRef[I]`

<h3 id="ByRef.rev"><code>pub fn rev[T](self) -&gt; Rev[Self, T] where I &lt; DoubleEndedIterator[T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Peekable"></a>
## `Peekable`

```hd
pub struct Peekable[I < Iterator[T], T]:
    # private fields omitted
```

A cursor with one cached next result, including a cached exhausted result.

`impl[I < Iterator[T], T] Peekable[I, T]`

<h3 id="Peekable.peek"><code>pub fn peek(&amp;mut self) -&gt; (&amp;T)?</code></h3>

Returns a reference to the next item without consuming it, or `.None` at
the end.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = [5, 6].iter().copied().peekable()
assert_equal(source.peek().copied(), .Some(5))
assert_equal(source.peek().copied(), .Some(5))
```

<h3 id="Peekable.next_if"><code>pub fn next_if[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut predicate: F) -&gt; T?</code></h3>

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

<a id="DynIterator"></a>
## `DynIterator`

```hd
pub struct DynIterator[T]:
    # private fields omitted
```

A concrete cursor forwarding to an erased iterator reference.

<a id="StepBy"></a>
## `StepBy`

```hd
pub struct StepBy[I < Iterator[T], T]:
    # private fields omitted
```

A cursor yielding the first item of its source, then every `skip + 1`th.

<a id="Fuse"></a>
## `Fuse`

```hd
pub struct Fuse[I < Iterator[T], T]:
    # private fields omitted
```

A cursor that stays exhausted after its source's first `.None`.

<a id="Scan"></a>
## `Scan`

```hd
pub struct Scan[I < Iterator[T], T, S, U, F < FnMut(&mut S, T) -> U?]:
    # private fields omitted
```

A cursor threading a state through `step` for each source item.

<a id="SkipWhile"></a>
## `SkipWhile`

```hd
pub struct SkipWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

A cursor skipping a leading run of items its callback accepts.

<a id="MapWhile"></a>
## `MapWhile`

```hd
pub struct MapWhile[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]:
    # private fields omitted
```

A cursor mapping items while its callback returns `.Some`.

<a id="Inspect"></a>
## `Inspect`

```hd
pub struct Inspect[I < Iterator[T], T, F < FnMut(&T) -> void = fn(&T) -> void]:
    # private fields omitted
```

A cursor that shows each item to a callback before yielding it.

<a id="FromFn"></a>
## `FromFn`

```hd
pub struct FromFn[T, F < FnMut() -> T? = fn() -> T?]:
    # private fields omitted
```

An iterator built by [`from_fn`]: it calls a closure for each item.

<a id="Copied"></a>
## `Copied`

```hd
pub struct Copied[I < Iterator[R], R, U < Copy]:
    # private fields omitted
```

A lazy cursor returning owned copied values from borrowed items.

`impl[I < DoubleEndedIterator[R], R < CopyItem[U], U < Copy] Copied[I, R, U]`

<h3 id="Copied.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Cloned"></a>
## `Cloned`

```hd
pub struct Cloned[I < Iterator[R], R, U < Clone]:
    # private fields omitted
```

A lazy cursor returning owned cloned values from borrowed items.

`impl[I < DoubleEndedIterator[R], R < CloneItem[U], U < Clone] Cloned[I, R, U]`

<h3 id="Cloned.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="MapIter"></a>
## `MapIter`

```hd
pub struct MapIter[I < Iterator[T], T, U, F < FnMut(T) -> U = fn(T) -> U]:
    # private fields omitted
```

An iterator returned by [`Iterator.map`]: it applies a function to each item.

`impl[I < DoubleEndedIterator[T], T, U, F < FnMut(T) -> U] MapIter[I, T, U, F]`

<h3 id="MapIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="FilterMap"></a>
## `FilterMap`

```hd
pub struct FilterMap[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]:
    # private fields omitted
```

A lazy cursor yielding the present results of a value-consuming callback.

`impl[I < DoubleEndedIterator[T], T, U, F < FnMut(T) -> U?] FilterMap[I, T, U, F]`

<h3 id="FilterMap.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Filter"></a>
## `Filter`

```hd
pub struct Filter[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

An iterator returned by [`Iterator.filter`]: it yields the items a test accepts.

`impl[I < DoubleEndedIterator[T], T, F < FnMut(&T) -> bool] Filter[I, T, F]`

<h3 id="Filter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Take"></a>
## `Take`

```hd
pub struct Take[I < Iterator[T], T]:
    # private fields omitted
```

An iterator returned by [`Iterator.take`]: it yields at most a number of items.

`impl[I < DoubleEndedIterator[T] & ExactSizeIterator[T], T] Take[I, T]`

<h3 id="Take.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Enumerate"></a>
## `Enumerate`

```hd
pub struct Enumerate[I < Iterator[T], T]:
    # private fields omitted
```

An iterator returned by [`Iterator.enumerate`]: it yields each item with its index.

`impl[I < DoubleEndedIterator[T] & ExactSizeIterator[T], T] Enumerate[I, T]`

<h3 id="Enumerate.rev"><code>pub fn rev(self) -&gt; Rev[Self, (usize, T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Skip"></a>
## `Skip`

```hd
pub struct Skip[I < Iterator[T], T]:
    # private fields omitted
```

An iterator returned by [`Iterator.skip`]: it drops a number of leading items.

`impl[I < DoubleEndedIterator[T] & ExactSizeIterator[T], T] Skip[I, T]`

<h3 id="Skip.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="TakeWhile"></a>
## `TakeWhile`

```hd
pub struct TakeWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

An iterator returned by [`Iterator.take_while`]: it yields items until a test first fails.

<a id="Zip"></a>
## `Zip`

```hd
pub struct Zip[I < Iterator[T], T, U, J < Iterable[U]]:
    # private fields omitted
```

An iterator returned by [`Iterator.zip`]: it yields pairs from two sources.

`impl[
    I < DoubleEndedIterator[T] & ExactSizeIterator[T],
    T,
    U,
    J < Iterable[U, IntoIter = R],
    R < DoubleEndedIterator[U] & ExactSizeIterator[U],
] Zip[I, T, U, J]`

<h3 id="Zip.rev"><code>pub fn rev(self) -&gt; Rev[Self, (T, U)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Chain"></a>
## `Chain`

```hd
pub struct Chain[I < Iterator[T], T, J < Iterable[T]]:
    # private fields omitted
```

An iterator returned by [`Iterator.chain`]: it yields one source and then another.

`impl[
    I < DoubleEndedIterator[T],
    T,
    J < Iterable[T, IntoIter = R],
    R < DoubleEndedIterator[T],
] Chain[I, T, J]`

<h3 id="Chain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="FlatMap"></a>
## `FlatMap`

```hd
pub struct FlatMap[I < Iterator[T], T, U, J < Iterable[U], F < FnMut(T) -> J = fn(T) -> J]:
    # private fields omitted
```

An iterator returned by [`Iterator.flat_map`]: it yields every item of each mapped collection.

`impl[
    I < DoubleEndedIterator[T],
    T,
    U,
    J < Iterable[U, IntoIter = R],
    R < DoubleEndedIterator[U],
    F < FnMut(T) -> J,
] FlatMap[I, T, U, J, F]`

<h3 id="FlatMap.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Rev"></a>
## `Rev`

```hd
pub struct Rev[I, T]:
    # private fields omitted
```

A lazy reversal of a double-ended cursor.

`impl[I < DoubleEndedIterator[T], T] Rev[I, T]`

<h3 id="Rev.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="DynDoubleEndedIterator"></a>
## `DynDoubleEndedIterator`

```hd
pub struct DynDoubleEndedIterator[T]:
    # private fields omitted
```

An iterator that runs from either end, behind a `dyn` reference.

`impl[T] DynDoubleEndedIterator[T]`

<h3 id="DynDoubleEndedIterator.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="OptionIter"></a>
## `OptionIter`

```hd
pub struct OptionIter[T]:
    # private fields omitted
```

A cursor yielding an optional's payload once, if present.

`impl[T] OptionIter[T]`

<h3 id="OptionIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Iterator"></a>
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

A source of items, produced one at a time by [`Iterator.next`].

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

<h3 id="Iterator.next"><code>fn next(&amp;mut self) -&gt; T?</code></h3>

<h3 id="Iterator.size_hint"><code>fn size_hint(&amp;self) -&gt; (usize, usize?)</code></h3>

Returns bounds on how many items remain: a lower bound and an upper
bound that may be unknown.

Use it only to reserve capacity; do not rely on it for correctness.

#### Examples

```hd
use std.iter.{Iterator}

let source = [1, 2, 3].iter()
assert_equal(source.size_hint(), (3, .Some(3)))
```

<h3 id="Iterator.sum"><code>fn sum[S &lt; Sum[T]](self) -&gt; S</code></h3>

Adds up the items.

Name the result type: `sum::[i32]()`. An empty iterator sums to zero.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal([1, 2, 3].iter().copied().sum::[i32](), 6)
assert_equal((1..5).into_iter().sum::[i32](), 10)
```

<h3 id="Iterator.product"><code>fn product[P &lt; Product[T]](self) -&gt; P</code></h3>

Multiplies the items together.

An empty iterator gives one.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..5).into_iter().product::[i32](), 24)
```

<h3 id="Iterator.by_ref"><code>fn by_ref(*mut self) -&gt; ByRef[Self]</code></h3>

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

<h3 id="Iterator.peekable"><code>fn peekable(self) -&gt; Peekable[Self, T]</code></h3>

Returns an iterator that can look at the next item without consuming it.

Use it for parsers that decide what to do from the upcoming item.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = [1, 2].iter().copied().peekable()
assert_equal(source.peek().copied(), .Some(1))
assert_equal(source.next(), .Some(1))
```

<h3 id="Iterator.map"><code>fn map[U, F &lt; FnMut(T) -&gt; U](self, transform: F) -&gt; MapIter[Self, T, U, F]</code></h3>

Returns an iterator of `transform(item)` for each item.

It is lazy: nothing runs until the result is consumed. To keep only some
items as well, use [`Iterator.filter_map`].

#### Examples

```hd
use std.iter.{Iterable, Iterator}

doubled := (1..4).into_iter().map(fn(n): n * 2).collect::[List[i32]]()
assert_equal(doubled, [2, 4, 6])
```

<h3 id="Iterator.copied"><code>fn copied[U &lt; Copy](self) -&gt; Copied[Self, T, U] where T &lt; CopyItem[U]</code></h3>

Returns an iterator that copies each borrowed item into an owned value.

Use it after `iter()` on a list of copyable values such as numbers.

#### Examples

```hd
use std.iter.{Iterator}

assert_equal([1, 2].iter().copied().sum::[i32](), 3)
```

<h3 id="Iterator.cloned"><code>fn cloned[U &lt; Clone](self) -&gt; Cloned[Self, T, U] where T &lt; CloneItem[U]</code></h3>

Returns an iterator that clones each borrowed item into an owned value.

Use it after `iter()` on a list of strings or other values that need a
clone.

#### Examples

```hd
use std.iter.{Iterator}

names := ["a", "b"].iter().cloned().collect::[List[string]]()
assert_equal(names, ["a", "b"])
```

<h3 id="Iterator.filter"><code>fn filter[F &lt; FnMut(&amp;T) -&gt; bool](self, keep: F) -&gt; Filter[Self, T, F]</code></h3>

Returns an iterator of the items that `keep` accepts.

The test receives a reference to each item. It is lazy.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

big := (1..8).into_iter().filter(fn(n): *n > 5).collect::[List[i32]]()
assert_equal(big, [6, 7])
```

<h3 id="Iterator.filter_map"><code>fn filter_map[U, F &lt; FnMut(T) -&gt; U?](self, transform: F) -&gt; FilterMap[Self, T, U, F]</code></h3>

Returns an iterator of the values `transform` produces, skipping the
items for which it gives `.None`.

Use it to parse or look up items and drop the failures in one step.

#### Examples

```hd
use std.iter.{Iterator}

numbers := ["1", "x", "3"].iter().filter_map(fn(text): text.parse::[i32]().ok()).collect::[List[i32]]()
assert_equal(numbers, [1, 3])
```

<h3 id="Iterator.take"><code>fn take(self, count: usize) -&gt; Take[Self, T]</code></h3>

Returns an iterator of at most the first `count` items.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..100).into_iter().take(3).collect::[List[i32]](), [0, 1, 2])
```

<h3 id="Iterator.enumerate"><code>fn enumerate(self) -&gt; Enumerate[Self, T]</code></h3>

Returns an iterator of `(index, item)` pairs, counting from zero.

#### Examples

```hd
use std.iter.{Iterator}

pairs := ["a", "b"].iter().enumerate().map(fn(pair): "${pair._0}${pair._1}").collect::[List[string]]()
assert_equal(pairs, ["0a", "1b"])
```

<h3 id="Iterator.skip"><code>fn skip(self, count: usize) -&gt; Skip[Self, T]</code></h3>

Returns an iterator that drops the first `count` items.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..5).into_iter().skip(3).collect::[List[i32]](), [3, 4])
```

<h3 id="Iterator.take_while"><code>fn take_while[F &lt; FnMut(&amp;T) -&gt; bool](self, keep: F) -&gt; TakeWhile[Self, T, F]</code></h3>

Returns an iterator of the items until `keep` first rejects one.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..10).into_iter().take_while(fn(n): *n < 4).collect::[List[i32]](), [1, 2, 3])
```

<h3 id="Iterator.zip"><code>fn zip[U, J &lt; Iterable[U]](self, other: J) -&gt; Zip[Self, T, U, J]</code></h3>

Returns an iterator of pairs from this iterator and `other`, ending when
either ends.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

pairs := (1..4).into_iter().zip(["a", "b"]).collect::[List[(i32, string)]]()
assert_equal(pairs, [(1, "a"), (2, "b")])
```

<h3 id="Iterator.chain"><code>fn chain[J &lt; Iterable[T]](self, other: J) -&gt; Chain[Self, T, J]</code></h3>

Returns an iterator of this iterator's items followed by those of
`other`.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..3).into_iter().chain(5..7).collect::[List[i32]](), [1, 2, 5, 6])
```

<h3 id="Iterator.flat_map"><code>fn flat_map[U, J &lt; Iterable[U], F &lt; FnMut(T) -&gt; J](
    self,
    transform: F,
) -&gt; FlatMap[Self, T, U, J, F]</code></h3>

<h3 id="Iterator.any"><code>fn any[F &lt; FnMut(&amp;T) -&gt; bool](self, mut test: F) -&gt; bool</code></h3>

Tells whether `test` accepts at least one item, stopping at the first.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert((1..5).into_iter().any(fn(n): *n == 3))
assert(!(1..5).into_iter().any(fn(n): *n == 9))
```

<h3 id="Iterator.all"><code>fn all[F &lt; FnMut(&amp;T) -&gt; bool](self, mut test: F) -&gt; bool</code></h3>

Tells whether `test` accepts every item, stopping at the first it
rejects.

An empty iterator gives true.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert((1..5).into_iter().all(fn(n): *n > 0))
assert(!(1..5).into_iter().all(fn(n): *n > 1))
```

<h3 id="Iterator.find"><code>fn find[F &lt; FnMut(&amp;T) -&gt; bool](self, mut test: F) -&gt; T?</code></h3>

Returns the first item `test` accepts, or `.None`.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..9).into_iter().find(fn(n): *n * *n > 20), .Some(5))
```

<h3 id="Iterator.last"><code>fn last(self) -&gt; T?</code></h3>

Returns the final item, or `.None` when there are none.

It reads every item to get there.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..4).into_iter().last(), .Some(3))
```

<h3 id="Iterator.position"><code>fn position[F &lt; FnMut(T) -&gt; bool $ R, $ R](&amp;mut self, mut test: F) -&gt; usize? $ R</code></h3>

Returns the index of the first item `test` accepts, counting from the
current position.

The iterator continues after that item.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut source = (10..20).into_iter()
assert_equal(source.position(fn(n): n == 13), .Some(3))
```

<h3 id="Iterator.for_each"><code>fn for_each[F &lt; FnMut(T) -&gt; void $ R, $ R](self, mut visit: F) -&gt; void $ R</code></h3>

Calls `visit` on every item, in order.

A `for` loop does the same and reads better when the body is long.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

let mut total = 0
(1..4).into_iter().for_each(fn(n): total += n)
assert_equal(total, 6)
```

<h3 id="Iterator.count"><code>fn count(self) -&gt; usize</code></h3>

Returns how many items there are, consuming the iterator.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..7).into_iter().filter(fn(n): *n % 2 == 0).count(), 4)
```

<h3 id="Iterator.min"><code>fn min(self) -&gt; T? where T &lt; Ord</code></h3>

Returns the smallest item, or `.None` when empty; among equals, the
first.

#### Examples

```hd
use std.iter.{Iterator}

assert_equal([3, 1, 2].iter().copied().min(), .Some(1))
```

<h3 id="Iterator.max"><code>fn max(self) -&gt; T? where T &lt; Ord</code></h3>

Returns the largest item, or `.None` when empty; among equals, the last.

#### Examples

```hd
use std.iter.{Iterator}

assert_equal([3, 1, 2].iter().copied().max(), .Some(3))
```

<h3 id="Iterator.fold"><code>fn fold[A, F &lt; FnMut(A, T) -&gt; A $ R, $ R](self, initial: A, mut step: F) -&gt; A $ R</code></h3>

Combines the items into one value, starting from `initial` and applying
`step(accumulator, item)`.

Use it for any reduction that [`Iterator.sum`] and [`Iterator.count`] do not cover.

#### Examples

```hd
use std.iter.{Iterator}

text := ["a", "b", "c"].iter().fold("", fn(acc, item): acc + *item)
assert_equal(text, "abc")
```

<h3 id="Iterator.collect"><code>fn collect[C &lt; FromIterator[T]](self) -&gt; C</code></h3>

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

<h3 id="Iterator.step_by"><code>fn step_by(self, step: usize) -&gt; StepBy[Self, T]</code></h3>

Returns an iterator of the first item, then every `step`th item after
it.

#### Panics

Panics when `step` is zero.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((0..10).into_iter().step_by(3).collect::[List[i32]](), [0, 3, 6, 9])
```

<h3 id="Iterator.fuse"><code>fn fuse(self) -&gt; Fuse[Self, T]</code></h3>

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

<h3 id="Iterator.scan"><code>fn scan[S, U, F &lt; FnMut(&amp;mut S, T) -&gt; U?](self, initial: S, step: F) -&gt; Scan[Self, T, S, U, F]</code></h3>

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

<h3 id="Iterator.skip_while"><code>fn skip_while[F &lt; FnMut(&amp;T) -&gt; bool](self, skip: F) -&gt; SkipWhile[Self, T, F]</code></h3>

Returns an iterator that drops the leading items `skip` accepts, then
yields the rest.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert_equal((1..7).into_iter().skip_while(fn(n): *n < 4).collect::[List[i32]](), [4, 5, 6])
```

<h3 id="Iterator.map_while"><code>fn map_while[U, F &lt; FnMut(T) -&gt; U?](self, transform: F) -&gt; MapWhile[Self, T, U, F]</code></h3>

Returns an iterator of `transform(item)` that ends at the first `.None`.

#### Examples

```hd
use std.iter.{Iterator}

numbers := ["1", "2", "x", "4"].iter().map_while(fn(t): t.parse::[i32]().ok()).collect::[List[i32]]()
assert_equal(numbers, [1, 2])
```

<h3 id="Iterator.inspect"><code>fn inspect[F &lt; FnMut(&amp;T) -&gt; void](self, observe: F) -&gt; Inspect[Self, T, F]</code></h3>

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

<h3 id="Iterator.nth"><code>fn nth(&amp;mut self, n: usize) -&gt; T?</code></h3>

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

<h3 id="Iterator.min_by"><code>fn min_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering $ R, $ R](self, mut compare: F) -&gt; T? $ R</code></h3>

Returns the least item by `compare`, or `.None` when empty; among
equals, the first.

#### Examples

```hd
use std.iter.{Iterator}

shortest := ["bb", "a", "ccc"].iter().min_by(fn(a, b): a.len().cmp(&b.len()))
assert_equal(shortest.copied(), .Some("a"))
```

<h3 id="Iterator.max_by"><code>fn max_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering $ R, $ R](self, mut compare: F) -&gt; T? $ R</code></h3>

Returns the greatest item by `compare`, or `.None` when empty; among
equals, the last.

#### Examples

```hd
use std.iter.{Iterator}

longest := ["bb", "a", "ccc"].iter().max_by(fn(a, b): a.len().cmp(&b.len()))
assert_equal(longest.copied(), .Some("ccc"))
```

<h3 id="Iterator.partition"><code>fn partition[C &lt; FromIterator[T], F &lt; FnMut(&amp;T) -&gt; bool $ R, $ R](
    self,
    mut keep: F,
) -&gt; (C, C) $ R</code></h3>

Two collections: the items `keep` accepts, and the rest, each in order.

<h3 id="Iterator.unzip"><code>fn unzip[A, B, CA &lt; FromIterator[A], CB &lt; FromIterator[B]](
    self,
) -&gt; (CA, CB) where T &lt; PairItem[A, B]</code></h3>

Two collections: the first and the second halves of each pair item, in order.

<h3 id="Iterator.try_fold"><code>fn try_fold[A, E, F &lt; FnMut(A, T) -&gt; Result[A, E] $ R, $ R](
    &amp;mut self,
    initial: A,
    mut step: F,
) -&gt; Result[A, E] $ R</code></h3>

Folds items with `step` until it returns `.Err`, which it returns at once; the rest stay unread.

<h3 id="Iterator.find_map"><code>fn find_map[U, F &lt; FnMut(T) -&gt; U? $ R, $ R](&amp;mut self, mut transform: F) -&gt; U? $ R</code></h3>

Returns the first `.Some` that `transform` produces, without reading the
rest.

#### Examples

```hd
use std.iter.{Iterator}

let mut source = ["a", "7", "8"].iter()
assert_equal(source.find_map(fn(t): t.parse::[i32]().ok()), .Some(7))
```

<h3 id="Iterator.reduce"><code>fn reduce[F &lt; FnMut(T, T) -&gt; T $ R, $ R](self, mut step: F) -&gt; T? $ R</code></h3>

Combines the items with `step`, starting from the first; `.None` when
empty.

Use it instead of [`Iterator.fold`] when there is no natural starting value.

#### Examples

```hd
use std.iter.{Iterator}

fn larger(a: i32, b: i32) -> i32:
    if a > b: a else: b

assert_equal([3, 9, 4].iter().copied().reduce(larger), .Some(9))
```

<h3 id="Iterator.eq"><code>fn eq[J &lt; Iterable[T]](self, other: J) -&gt; bool where T &lt; Eq</code></h3>

Tells whether this iterator and `other` yield equal items, the same
number of them.

#### Examples

```hd
use std.iter.{Iterable, Iterator}

assert((1..4).into_iter().eq([1, 2, 3]))
```

<h3 id="Iterator.cmp"><code>fn cmp[J &lt; Iterable[T]](self, other: J) -&gt; Ordering where T &lt; Ord</code></h3>

The lexicographic order of the items of `self` against those of `other`.

<h3 id="Iterator.is_sorted"><code>fn is_sorted(self) -&gt; bool where T &lt; PartialOrd</code></h3>

Tells whether each item is less than or equal to the next.

#### Examples

```hd
use std.iter.{Iterator}

assert([1, 2, 2, 5].iter().copied().is_sorted())
assert(![2, 1].iter().copied().is_sorted())
```

<a id="Sum"></a>
## `Sum`

```hd
pub trait Sum[T]:
    fn sum[I < Iterator[T]](items: I) -> Self
```

A total built from the items of a cursor.

<h3 id="Sum.sum"><code>fn sum[I &lt; Iterator[T]](items: I) -&gt; Self</code></h3>

<a id="Product"></a>
## `Product`

```hd
pub trait Product[T]:
    fn product[I < Iterator[T]](items: I) -> Self
```

A product built from the items of a cursor.

<h3 id="Product.product"><code>fn product[I &lt; Iterator[T]](items: I) -&gt; Self</code></h3>

<a id="FromIterator"></a>
## `FromIterator`

```hd
pub trait FromIterator[T]:
    fn from_iter[I < Iterator[T]](items: I) -> Self
```

What `collect` builds: a target that gathers items of `T`.

<h3 id="FromIterator.from_iter"><code>fn from_iter[I &lt; Iterator[T]](items: I) -&gt; Self</code></h3>

<a id="FromListLiteral"></a>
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

<h3 id="FromListLiteral.literal_with_capacity"><code>fn literal_with_capacity(capacity: usize) -&gt; Self</code></h3>

An empty value with room for `capacity` written items.

<h3 id="FromListLiteral.literal_push"><code>fn literal_push(&amp;mut self, item: T) -&gt; void</code></h3>

Adds one written item at the end.

<h3 id="FromListLiteral.literal_extend"><code>fn literal_extend[I &lt; Iterable[T]](&amp;mut self, items: I) -&gt; void</code></h3>

Adds a spread's items at the end, in order: by default, one
[`FromListLiteral.literal_push`] each.

<h3 id="FromListLiteral.literal_extend_run"><code>fn literal_extend_run(&amp;mut self, run: Run[T]) -&gt; void</code></h3>

Moves a run's items in at the end, in order: by default, one
[`FromListLiteral.literal_push`] each. A host boundary builds a decoded sequence
through it, so a contiguous collection moves them in one copy.

<a id="FromMapLiteral"></a>
## `FromMapLiteral`

```hd
pub trait FromMapLiteral[K, V]:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_insert(&mut self, key: K, value: V) -> void
```

A type a map literal builds: an empty value with room for the written
entries, then each entry in order.

<h3 id="FromMapLiteral.literal_with_capacity"><code>fn literal_with_capacity(capacity: usize) -&gt; Self</code></h3>

An empty value with room for `capacity` written entries.

<h3 id="FromMapLiteral.literal_insert"><code>fn literal_insert(&amp;mut self, key: K, value: V) -&gt; void</code></h3>

Adds one written entry; a later entry with an equal key wins.

<a id="Iterable"></a>
## `Iterable`

```hd
pub trait Iterable[T]:
    type IntoIter < Iterator[T]
    fn into_iter(self) -> Self::IntoIter
```

What `for` iterates: a type whose [`Iterable.into_iter`] returns its cursor type `IntoIter`, an iterator of its items.

<h3 id="Iterable.IntoIter"><code>type IntoIter &lt; Iterator[T]</code></h3>

<h3 id="Iterable.into_iter"><code>fn into_iter(self) -&gt; Self::IntoIter</code></h3>

<a id="DoubleEndedIterator"></a>
## `DoubleEndedIterator`

```hd
pub trait DoubleEndedIterator[T] < Iterator[T]:
    fn next_back(&mut self) -> T?
    fn rev(self) -> Rev[Self, T]
```

A cursor whose front and back share the same remaining sequence.

<h3 id="DoubleEndedIterator.next_back"><code>fn next_back(&amp;mut self) -&gt; T?</code></h3>

<h3 id="DoubleEndedIterator.rev"><code>fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="ExactSizeIterator"></a>
## `ExactSizeIterator`

```hd
pub trait ExactSizeIterator[T] < Iterator[T]:
    fn len(&self) -> usize
```

A cursor with a constant-time exact remaining item count.

<h3 id="ExactSizeIterator.len"><code>fn len(&amp;self) -&gt; usize</code></h3>

<a id="from_fn"></a>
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

Reference: [std.iter](https://herringtondarkholme.github.io/hd-lang/std/iter.html)
