# Module `std.iter`

Iterators: `Iterator`, user-defined cursors, and lazy, named adapters.

- [`Iterator`](#Iterator): A cursor that yields its next item, or None when exhausted.
- [`ByRef`](#ByRef): A cursor that borrows another cursor and shares its progress.
- [`Peekable`](#Peekable): A cursor with one cached next result, including a cached exhausted result.
- [`Sum`](#Sum): A total built from the items of a cursor.
- [`Product`](#Product): A product built from the items of a cursor.
- [`DynIterator`](#DynIterator): A concrete cursor forwarding to an erased iterator reference.
- [`StepBy`](#StepBy): A cursor yielding the first item of its source, then every `skip + 1`th.
- [`Fuse`](#Fuse): A cursor that stays exhausted after its source's first `.None`.
- [`Scan`](#Scan): A cursor threading a state through `step` for each source item.
- [`SkipWhile`](#SkipWhile): A cursor skipping a leading run of items its callback accepts.
- [`MapWhile`](#MapWhile): A cursor mapping items while its callback returns `.Some`.
- [`Inspect`](#Inspect): A cursor that shows each item to a callback before yielding it.
- [`FromFn`](#FromFn)
- [`from_fn`](#from_fn)
- [`MapIter`](#MapIter)
- [`FilterMap`](#FilterMap): A lazy cursor yielding the present results of a value-consuming callback.
- [`Filter`](#Filter)
- [`Take`](#Take)
- [`Enumerate`](#Enumerate)
- [`Skip`](#Skip)
- [`TakeWhile`](#TakeWhile)
- [`Zip`](#Zip)
- [`Chain`](#Chain)
- [`FlatMap`](#FlatMap)
- [`FromIterator`](#FromIterator): What `collect` builds: a target that gathers items of `T`.
- [`FromListLiteral`](#FromListLiteral): A type a list literal builds: an empty value with room for the written items, then each item and each spread in order.
- [`FromMapLiteral`](#FromMapLiteral): A type a map literal builds: an empty value with room for the written entries, then each entry in order.
- [`Iterable`](#Iterable): What `for` iterates: a type whose `into_iter` returns its cursor type `IntoIter`, an iterator of its items.
- [`ListIter`](#ListIter): The cursor of a list's `into_iter`: its elements in order.
- [`MapEntries`](#MapEntries): The cursor of a map's `into_iter`: its `(key, value)` entries in iteration order.
- [`DoubleEndedIterator`](#DoubleEndedIterator): A cursor whose front and back share the same remaining sequence.
- [`ExactSizeIterator`](#ExactSizeIterator): A cursor with a constant-time exact remaining item count.
- [`Rev`](#Rev): A lazy reversal of a double-ended cursor.
- [`DynDoubleEndedIterator`](#DynDoubleEndedIterator)
- [`OptionIter`](#OptionIter): A cursor yielding an optional's payload once, if present.

<a id="Iterator"></a>
## `Iterator`

```hd
pub trait Iterator[T < ?Copy] < ?Copy:
    fn next(&mut self) -> T?
    fn sum[S < Sum[T]](self) -> S
    fn product[P < Product[T]](self) -> P
    fn by_ref(*mut self) -> ByRef[Self]
    fn peekable(self) -> Peekable[Self, T]
    fn map[U < ?Copy, F < FnMut(T) -> U](self, transform: F) -> MapIter[Self, T, U, F]
    fn filter[F < FnMut(&T) -> bool](self, keep: F) -> Filter[Self, T, F]
    fn filter_map[U < ?Copy, F < ?Copy & FnMut(T) -> U?](
        self,
        transform: F,
    ) -> FilterMap[Self, T, U, F]
    fn take(self, count: usize) -> Take[Self, T]
    fn enumerate(self) -> Enumerate[Self, T]
    fn skip(self, count: usize) -> Skip[Self, T]
    fn take_while[F < FnMut(&T) -> bool](self, keep: F) -> TakeWhile[Self, T, F]
    fn zip[U < ?Copy, J < ?Copy & Iterable[U]](self, other: J) -> Zip[Self, T, U, J]
    fn chain[J < ?Copy & Iterable[T]](self, other: J) -> Chain[Self, T, J]
    fn flat_map[U < ?Copy, J < ?Copy & Iterable[U], F < FnMut(T) -> J](
        self,
        transform: F,
    ) -> FlatMap[Self, T, U, J, F]
    fn any[F < ?Copy & FnMut(&T) -> bool](self, mut test: F) -> bool
    fn all[F < ?Copy & FnMut(&T) -> bool](self, mut test: F) -> bool
    fn find[F < ?Copy & FnMut(&T) -> bool](self, mut test: F) -> T?
    fn last(self) -> T?
    fn position[F < ?Copy & FnMut(T) -> bool $ R, $ R](&mut self, mut test: F) -> usize? $ R
    fn for_each[F < ?Copy & FnMut(T) -> void $ R, $ R](self, mut visit: F) -> void $ R
    fn count(self) -> usize
    fn min(self) -> T? where T < Ord
    fn max(self) -> T? where T < Ord
    fn fold[A, F < ?Copy & FnMut(A, T) -> A $ R, $ R](self, initial: A, mut step: F) -> A $ R
    fn collect[C < ?Copy & FromIterator[T]](self) -> C
    fn step_by(self, step: usize) -> StepBy[Self, T]
    fn fuse(self) -> Fuse[Self, T]
    fn scan[S, U < ?Copy, F < FnMut(&mut S, T) -> U?](
        self,
        initial: S,
        step: F,
    ) -> Scan[Self, T, S, U, F]
    fn skip_while[F < FnMut(&T) -> bool](self, skip: F) -> SkipWhile[Self, T, F]
    fn map_while[U < ?Copy, F < FnMut(T) -> U?](self, transform: F) -> MapWhile[Self, T, U, F]
    fn inspect[F < FnMut(&T) -> void](self, observe: F) -> Inspect[Self, T, F]
    fn nth(&mut self, n: usize) -> T?
    fn min_by[F < ?Copy & FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
    fn max_by[F < ?Copy & FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
    fn partition[C < ?Copy & FromIterator[T], F < ?Copy & FnMut(&T) -> bool $ R, $ R](
        self,
        mut keep: F,
    ) -> (C, C) $ R
    fn unzip[A < ?Copy, B < ?Copy, CA < ?Copy & FromIterator[A], CB < ?Copy & FromIterator[B]](
        self,
    ) -> (CA, CB) where T < PairItem[A, B]
    fn try_fold[A, E, F < ?Copy & FnMut(A, T) -> Result[A, E] $ R, $ R](
        &mut self,
        initial: A,
        mut step: F,
    ) -> Result[A, E] $ R
    fn find_map[U < ?Copy, F < ?Copy & FnMut(T) -> U? $ R, $ R](
        &mut self,
        mut transform: F,
    ) -> U? $ R
    fn reduce[F < ?Copy & FnMut(T, T) -> T $ R, $ R](self, mut step: F) -> T? $ R
    fn eq[J < ?Copy & Iterable[T]](self, other: J) -> bool where T < Eq
    fn cmp[J < ?Copy & Iterable[T]](self, other: J) -> Ordering where T < Ord
    fn is_sorted(self) -> bool where T < PartialOrd
```

A cursor that yields its next item, or None when exhausted.

<a id="Iterator.peekable"></a>
### `Iterator.peekable`

```hd
fn peekable(self) -> Peekable[Self, T]
```

Buffers the next result for borrowed lookahead, including an exhausted result.
See [std-iter.peekable.method](spec/std/iter.md#r-std-iter.peekable.method).

<a id="Iterator.filter_map"></a>
### `Iterator.filter_map`

```hd
fn filter_map[U < ?Copy, F < ?Copy & FnMut(T) -> U?](
    self,
    transform: F,
) -> FilterMap[Self, T, U, F]
```

Lazily yields each present result of `transform`, in source order.
See [std-iter.filter-map.value](spec/std/iter.md#r-std-iter.filter-map.value).

<a id="Iterator.any"></a>
### `Iterator.any`

```hd
fn any[F < ?Copy & FnMut(&T) -> bool](self, mut test: F) -> bool
```

True when `test` accepts an item; it stops at the first one.
See [std-iter.adapter.any.fn-mut](spec/std/iter.md#r-std-iter.adapter.any.fn-mut).

<a id="Iterator.all"></a>
### `Iterator.all`

```hd
fn all[F < ?Copy & FnMut(&T) -> bool](self, mut test: F) -> bool
```

True when `test` accepts every item; it stops at the first one it rejects.
See [std-iter.adapter.all.fn-mut](spec/std/iter.md#r-std-iter.adapter.all.fn-mut).

<a id="Iterator.find"></a>
### `Iterator.find`

```hd
fn find[F < ?Copy & FnMut(&T) -> bool](self, mut test: F) -> T?
```

The first item that `test` accepts, in `.Some`, or `.None`.
See [std-iter.adapter.find.fn-mut](spec/std/iter.md#r-std-iter.adapter.find.fn-mut).

<a id="Iterator.last"></a>
### `Iterator.last`

```hd
fn last(self) -> T?
```

The final remaining item, or `.None` when there is none.
See [std-iter.last.value](spec/std/iter.md#r-std-iter.last.value).

<a id="Iterator.position"></a>
### `Iterator.position`

```hd
fn position[F < ?Copy & FnMut(T) -> bool $ R, $ R](&mut self, mut test: F) -> usize? $ R
```

The first matching item's remaining index; keeps this cursor after that item.
See [std-iter.position.value](spec/std/iter.md#r-std-iter.position.value).

<a id="Iterator.for_each"></a>
### `Iterator.for_each`

```hd
fn for_each[F < ?Copy & FnMut(T) -> void $ R, $ R](self, mut visit: F) -> void $ R
```

Calls `visit` once for each remaining item, in order.
See [std-iter.for-each.value](spec/std/iter.md#r-std-iter.for-each.value).

<a id="Iterator.count"></a>
### `Iterator.count`

```hd
fn count(self) -> usize
```

The number of remaining items; it drains the iterator.
See [std-iter.adapter.count.owned-drain](spec/std/iter.md#r-std-iter.adapter.count.owned-drain).

<a id="Iterator.min"></a>
### `Iterator.min`

```hd
fn min(self) -> T? where T < Ord
```

The smallest remaining item, the first of equal ones, or `.None`; it drains the iterator.
See [std-iter.adapter.min.value](spec/std/iter.md#r-std-iter.adapter.min.value).

<a id="Iterator.max"></a>
### `Iterator.max`

```hd
fn max(self) -> T? where T < Ord
```

The largest remaining item, the last of equal ones, or `.None`; it drains the iterator.
See [std-iter.adapter.max.value](spec/std/iter.md#r-std-iter.adapter.max.value).

<a id="Iterator.fold"></a>
### `Iterator.fold`

```hd
fn fold[A, F < ?Copy & FnMut(A, T) -> A $ R, $ R](self, initial: A, mut step: F) -> A $ R
```

Folds the remaining items into `initial`: `step(accumulator, item)` per item, in order.
See [std-iter.adapter.fold.fn-mut](spec/std/iter.md#r-std-iter.adapter.fold.fn-mut).

<a id="Iterator.collect"></a>
### `Iterator.collect`

```hd
fn collect[C < ?Copy & FromIterator[T]](self) -> C
```

A `C` built from the remaining items of `self`; the target is named by the expected type or the type argument, as `List[_]`.
See [std-iter.adapter.collect.value-target](spec/std/iter.md#r-std-iter.adapter.collect.value-target).

<a id="Iterator.step_by"></a>
### `Iterator.step_by`

```hd
fn step_by(self, step: usize) -> StepBy[Self, T]
```

Yields the first item, then every `step`th item after it; a zero `step` panics.
See [std-iter.step-by](spec/std/iter.md#r-std-iter.step-by).

<a id="Iterator.fuse"></a>
### `Iterator.fuse`

```hd
fn fuse(self) -> Fuse[Self, T]
```

Yields the items of `self` until its first `.None`, and `.None` from then on.
See [std-iter.fuse](spec/std/iter.md#r-std-iter.fuse).

<a id="Iterator.scan"></a>
### `Iterator.scan`

```hd
fn scan[S, U < ?Copy, F < FnMut(&mut S, T) -> U?](
    self,
    initial: S,
    step: F,
) -> Scan[Self, T, S, U, F]
```

Yields `step(&mut state, item)` for each item until a step returns `.None`.
See [std-iter.scan](spec/std/iter.md#r-std-iter.scan).

<a id="Iterator.skip_while"></a>
### `Iterator.skip_while`

```hd
fn skip_while[F < FnMut(&T) -> bool](self, skip: F) -> SkipWhile[Self, T, F]
```

Skips items while `skip` accepts them, then yields every item from the first one it rejects.
See [std-iter.skip-while](spec/std/iter.md#r-std-iter.skip-while).

<a id="Iterator.map_while"></a>
### `Iterator.map_while`

```hd
fn map_while[U < ?Copy, F < FnMut(T) -> U?](self, transform: F) -> MapWhile[Self, T, U, F]
```

Yields `transform(item)` while it is `.Some`.
See [std-iter.map-while](spec/std/iter.md#r-std-iter.map-while).

<a id="Iterator.inspect"></a>
### `Iterator.inspect`

```hd
fn inspect[F < FnMut(&T) -> void](self, observe: F) -> Inspect[Self, T, F]
```

Yields the items of `self`, calling `observe` with a reference to each first.
See [std-iter.inspect](spec/std/iter.md#r-std-iter.inspect).

<a id="Iterator.nth"></a>
### `Iterator.nth`

```hd
fn nth(&mut self, n: usize) -> T?
```

The item `n` places ahead, consuming it and the items before it; `.None` when fewer remain.
See [std-iter.nth](spec/std/iter.md#r-std-iter.nth).

<a id="Iterator.min_by"></a>
### `Iterator.min_by`

```hd
fn min_by[F < ?Copy & FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
```

The least item by `compare`, the first of equal ones, or `.None`.
See [std-iter.min-by](spec/std/iter.md#r-std-iter.min-by).

<a id="Iterator.max_by"></a>
### `Iterator.max_by`

```hd
fn max_by[F < ?Copy & FnMut(&T, &T) -> Ordering $ R, $ R](self, mut compare: F) -> T? $ R
```

The greatest item by `compare`, the last of equal ones, or `.None`.
See [std-iter.max-by](spec/std/iter.md#r-std-iter.max-by).

<a id="Iterator.partition"></a>
### `Iterator.partition`

```hd
fn partition[C < ?Copy & FromIterator[T], F < ?Copy & FnMut(&T) -> bool $ R, $ R](
    self,
    mut keep: F,
) -> (C, C) $ R
```

Two collections: the items `keep` accepts, and the rest, each in order.
See [std-iter.partition](spec/std/iter.md#r-std-iter.partition).

<a id="Iterator.unzip"></a>
### `Iterator.unzip`

```hd
fn unzip[A < ?Copy, B < ?Copy, CA < ?Copy & FromIterator[A], CB < ?Copy & FromIterator[B]](
    self,
) -> (CA, CB) where T < PairItem[A, B]
```

Two collections: the first and the second halves of each pair item, in order.
See [std-iter.unzip](spec/std/iter.md#r-std-iter.unzip).

<a id="Iterator.try_fold"></a>
### `Iterator.try_fold`

```hd
fn try_fold[A, E, F < ?Copy & FnMut(A, T) -> Result[A, E] $ R, $ R](
    &mut self,
    initial: A,
    mut step: F,
) -> Result[A, E] $ R
```

Folds items with `step` until it returns `.Err`, which it returns at once; the rest stay unread.
See [std-iter.try-fold](spec/std/iter.md#r-std-iter.try-fold).

<a id="Iterator.find_map"></a>
### `Iterator.find_map`

```hd
fn find_map[U < ?Copy, F < ?Copy & FnMut(T) -> U? $ R, $ R](
    &mut self,
    mut transform: F,
) -> U? $ R
```

The first `.Some` that `transform` returns; the rest stay unread.
See [std-iter.find-map](spec/std/iter.md#r-std-iter.find-map).

<a id="Iterator.reduce"></a>
### `Iterator.reduce`

```hd
fn reduce[F < ?Copy & FnMut(T, T) -> T $ R, $ R](self, mut step: F) -> T? $ R
```

Folds the items with `step`, starting from the first; `.None` for no items.
See [std-iter.reduce](spec/std/iter.md#r-std-iter.reduce).

<a id="Iterator.eq"></a>
### `Iterator.eq`

```hd
fn eq[J < ?Copy & Iterable[T]](self, other: J) -> bool where T < Eq
```

True when `self` and `other` yield equal items, as many of each.
See [std-iter.eq](spec/std/iter.md#r-std-iter.eq).

<a id="Iterator.cmp"></a>
### `Iterator.cmp`

```hd
fn cmp[J < ?Copy & Iterable[T]](self, other: J) -> Ordering where T < Ord
```

The lexicographic order of the items of `self` against those of `other`.
See [std-iter.cmp](spec/std/iter.md#r-std-iter.cmp).

<a id="Iterator.is_sorted"></a>
### `Iterator.is_sorted`

```hd
fn is_sorted(self) -> bool where T < PartialOrd
```

True when each item is less than or equal to the next; `false` at an unordered pair.
See [std-iter.is-sorted](spec/std/iter.md#r-std-iter.is-sorted).

<a id="ByRef"></a>
## `ByRef`

```hd
pub struct ByRef[I < ?Copy]:
    # private fields omitted
```

A cursor that borrows another cursor and shares its progress.

<a id="ByRef.rev"></a>
### `ByRef.rev`

```hd
pub fn rev[T < ?Copy](self) -> Rev[Self, T] where I < DoubleEndedIterator[T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Peekable"></a>
## `Peekable`

```hd
pub struct Peekable[I < ?Copy & Iterator[T], T < ?Copy]:
    # private fields omitted
```

A cursor with one cached next result, including a cached exhausted result.

<a id="Peekable.peek"></a>
### `Peekable.peek`

```hd
pub fn peek(&mut self) -> (&T)?
```

Borrows the next item without consuming it from this cursor.
See [std-iter.peekable.peek](spec/std/iter.md#r-std-iter.peekable.peek).

<a id="Peekable.next_if"></a>
### `Peekable.next_if`

```hd
pub fn next_if[F < ?Copy & FnMut(&T) -> bool](&mut self, mut predicate: F) -> T?
```

Consumes the next item only when `predicate` accepts a reference to it.
See [std-iter.peekable.next-if](spec/std/iter.md#r-std-iter.peekable.next-if).

<a id="Sum"></a>
## `Sum`

```hd
pub trait Sum[T < ?Copy]:
    fn sum[I < ?Copy & Iterator[T]](items: I) -> Self
```

A total built from the items of a cursor.

<a id="Product"></a>
## `Product`

```hd
pub trait Product[T < ?Copy]:
    fn product[I < ?Copy & Iterator[T]](items: I) -> Self
```

A product built from the items of a cursor.

<a id="DynIterator"></a>
## `DynIterator`

```hd
pub struct DynIterator[T < ?Copy]:
    # private fields omitted
```

A concrete cursor forwarding to an erased iterator reference.

<a id="StepBy"></a>
## `StepBy`

```hd
pub struct StepBy[I < ?Copy & Iterator[T], T < ?Copy]:
    # private fields omitted
```

A cursor yielding the first item of its source, then every `skip + 1`th.
See [std-iter.step-by](spec/std/iter.md#r-std-iter.step-by).

<a id="Fuse"></a>
## `Fuse`

```hd
pub struct Fuse[I < ?Copy & Iterator[T], T < ?Copy]:
    # private fields omitted
```

A cursor that stays exhausted after its source's first `.None`.
See [std-iter.fuse](spec/std/iter.md#r-std-iter.fuse).

<a id="Scan"></a>
## `Scan`

```hd
pub struct Scan[I < ?Copy & Iterator[T], T < ?Copy, S, U < ?Copy, F < FnMut(&mut S, T) -> U?]:
    # private fields omitted
```

A cursor threading a state through `step` for each source item.
See [std-iter.scan](spec/std/iter.md#r-std-iter.scan).

<a id="SkipWhile"></a>
## `SkipWhile`

```hd
pub struct SkipWhile[I < ?Copy & Iterator[T], T < ?Copy, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

A cursor skipping a leading run of items its callback accepts.
See [std-iter.skip-while](spec/std/iter.md#r-std-iter.skip-while).

<a id="MapWhile"></a>
## `MapWhile`

```hd
pub struct MapWhile[
    I < ?Copy & Iterator[T],
    T < ?Copy,
    U < ?Copy,
    F < FnMut(T) -> U? = fn(T) -> U?,
]:
    # private fields omitted
```

A cursor mapping items while its callback returns `.Some`.
See [std-iter.map-while](spec/std/iter.md#r-std-iter.map-while).

<a id="Inspect"></a>
## `Inspect`

```hd
pub struct Inspect[I < ?Copy & Iterator[T], T < ?Copy, F < FnMut(&T) -> void = fn(&T) -> void]:
    # private fields omitted
```

A cursor that shows each item to a callback before yielding it.
See [std-iter.inspect](spec/std/iter.md#r-std-iter.inspect).

<a id="FromFn"></a>
## `FromFn`

```hd
pub struct FromFn[T < ?Copy, F < FnMut() -> T? = fn() -> T?]:
    # private fields omitted
```

<a id="from_fn"></a>
## `from_fn`

```hd
pub fn from_fn[T < ?Copy, F < FnMut() -> T?](step: F) -> FromFn[T, F]
```

<a id="MapIter"></a>
## `MapIter`

```hd
pub struct MapIter[I < ?Copy & Iterator[T], T < ?Copy, U < ?Copy, F < FnMut(T) -> U = fn(T) -> U]:
    # private fields omitted
```

<a id="MapIter.rev"></a>
### `MapIter.rev`

```hd
pub fn rev(self) -> Rev[Self, U]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="FilterMap"></a>
## `FilterMap`

```hd
pub struct FilterMap[
    I < ?Copy & Iterator[T],
    T < ?Copy,
    U < ?Copy,
    F < ?Copy & FnMut(T) -> U? = fn(T) -> U?,
]:
    # private fields omitted
```

A lazy cursor yielding the present results of a value-consuming callback.

<a id="FilterMap.rev"></a>
### `FilterMap.rev`

```hd
pub fn rev(self) -> Rev[Self, U]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Filter"></a>
## `Filter`

```hd
pub struct Filter[I < ?Copy & Iterator[T], T < ?Copy, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

<a id="Filter.rev"></a>
### `Filter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Take"></a>
## `Take`

```hd
pub struct Take[I < ?Copy & Iterator[T], T < ?Copy]:
    # private fields omitted
```

<a id="Take.rev"></a>
### `Take.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Enumerate"></a>
## `Enumerate`

```hd
pub struct Enumerate[I < ?Copy & Iterator[T], T < ?Copy]:
    # private fields omitted
```

<a id="Enumerate.rev"></a>
### `Enumerate.rev`

```hd
pub fn rev(self) -> Rev[Self, (usize, T)]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Skip"></a>
## `Skip`

```hd
pub struct Skip[I < ?Copy & Iterator[T], T < ?Copy]:
    # private fields omitted
```

<a id="Skip.rev"></a>
### `Skip.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="TakeWhile"></a>
## `TakeWhile`

```hd
pub struct TakeWhile[I < ?Copy & Iterator[T], T < ?Copy, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

<a id="Zip"></a>
## `Zip`

```hd
pub struct Zip[I < ?Copy & Iterator[T], T < ?Copy, U < ?Copy, J < ?Copy & Iterable[U]]:
    # private fields omitted
```

<a id="Zip.rev"></a>
### `Zip.rev`

```hd
pub fn rev(self) -> Rev[Self, (T, U)]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Chain"></a>
## `Chain`

```hd
pub struct Chain[I < ?Copy & Iterator[T], T < ?Copy, J < ?Copy & Iterable[T]]:
    # private fields omitted
```

<a id="Chain.rev"></a>
### `Chain.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="FlatMap"></a>
## `FlatMap`

```hd
pub struct FlatMap[
    I < ?Copy & Iterator[T],
    T < ?Copy,
    U < ?Copy,
    J < ?Copy & Iterable[U],
    F < FnMut(T) -> J = fn(T) -> J,
]:
    # private fields omitted
```

<a id="FlatMap.rev"></a>
### `FlatMap.rev`

```hd
pub fn rev(self) -> Rev[Self, U]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="FromIterator"></a>
## `FromIterator`

```hd
pub trait FromIterator[T < ?Copy] < ?Copy:
    fn from_iter[I < ?Copy & Iterator[T]](items: I) -> Self
```

What `collect` builds: a target that gathers items of `T`.
See [std-iter.collect.generic-noncopy-cursor](spec/std/iter.md#r-std-iter.collect.generic-noncopy-cursor).

<a id="FromListLiteral"></a>
## `FromListLiteral`

```hd
pub trait FromListLiteral[T < ?Copy] < ?Copy:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_push(&mut self, item: T) -> void
    fn literal_extend[I < ?Copy & Iterable[T]](&mut self, items: I) -> void
    fn literal_extend_run(&mut self, run: Run[T]) -> void
```

A type a list literal builds: an empty value with room for the written
items, then each item and each spread in order.
See [expr.list.builder](spec/lang/05-expressions.md#r-expr.list.builder).

<a id="FromListLiteral.literal_with_capacity"></a>
### `FromListLiteral.literal_with_capacity`

```hd
fn literal_with_capacity(capacity: usize) -> Self
```

An empty value with room for `capacity` written items.

<a id="FromListLiteral.literal_push"></a>
### `FromListLiteral.literal_push`

```hd
fn literal_push(&mut self, item: T) -> void
```

Adds one written item at the end.

<a id="FromListLiteral.literal_extend"></a>
### `FromListLiteral.literal_extend`

```hd
fn literal_extend[I < ?Copy & Iterable[T]](&mut self, items: I) -> void
```

Adds a spread's items at the end, in order: by default, one
`literal_push` each.

<a id="FromListLiteral.literal_extend_run"></a>
### `FromListLiteral.literal_extend_run`

```hd
fn literal_extend_run(&mut self, run: Run[T]) -> void
```

Moves a run's items in at the end, in order: by default, one
`literal_push` each. A host boundary builds a decoded sequence
through it, so a contiguous collection moves them in one copy.
See [std-iter.literal.extend-run](spec/std/iter.md#r-std-iter.literal.extend-run).

<a id="FromMapLiteral"></a>
## `FromMapLiteral`

```hd
pub trait FromMapLiteral[K, V < ?Copy] < ?Copy:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_insert(&mut self, key: K, value: V) -> void
```

A type a map literal builds: an empty value with room for the written
entries, then each entry in order.
See [expr.map.builder](spec/lang/05-expressions.md#r-expr.map.builder).

<a id="FromMapLiteral.literal_with_capacity"></a>
### `FromMapLiteral.literal_with_capacity`

```hd
fn literal_with_capacity(capacity: usize) -> Self
```

An empty value with room for `capacity` written entries.

<a id="FromMapLiteral.literal_insert"></a>
### `FromMapLiteral.literal_insert`

```hd
fn literal_insert(&mut self, key: K, value: V) -> void
```

Adds one written entry; a later entry with an equal key wins.

<a id="Iterable"></a>
## `Iterable`

```hd
pub trait Iterable[T < ?Copy] < ?Copy:
    type IntoIter < Iterator[T]
    fn into_iter(self) -> Self::IntoIter
```

What `for` iterates: a type whose `into_iter` returns its cursor type `IntoIter`, an iterator of its items.
See [flow.for.iterable.cursor](spec/lang/06-control-flow.md#r-flow.for.iterable.cursor).

<a id="ListIter"></a>
## `ListIter`

```hd
pub struct ListIter[T]:
    # private fields omitted
```

The cursor of a list's `into_iter`: its elements in order.
See [std-iter.cursor.list](spec/std/iter.md#r-std-iter.cursor.list).

<a id="ListIter.rev"></a>
### `ListIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="MapEntries"></a>
## `MapEntries`

```hd
pub struct MapEntries[K < Eq & Hash, V]:
    # private fields omitted
```

The cursor of a map's `into_iter`: its `(key, value)` entries in iteration order.
See [std-iter.cursor.map](spec/std/iter.md#r-std-iter.cursor.map).

<a id="DoubleEndedIterator"></a>
## `DoubleEndedIterator`

```hd
pub trait DoubleEndedIterator[T < ?Copy] < ?Copy & Iterator[T]:
    fn next_back(&mut self) -> T?
    fn rev(self) -> Rev[Self, T]
```

A cursor whose front and back share the same remaining sequence.

<a id="DoubleEndedIterator.rev"></a>
### `DoubleEndedIterator.rev`

```hd
fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.

<a id="ExactSizeIterator"></a>
## `ExactSizeIterator`

```hd
pub trait ExactSizeIterator[T < ?Copy] < ?Copy & Iterator[T]:
    fn len(&self) -> usize
```

A cursor with a constant-time exact remaining item count.

<a id="Rev"></a>
## `Rev`

```hd
pub struct Rev[I < ?Copy, T < ?Copy]:
    # private fields omitted
```

A lazy reversal of a double-ended cursor.

<a id="Rev.rev"></a>
### `Rev.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="DynDoubleEndedIterator"></a>
## `DynDoubleEndedIterator`

```hd
pub struct DynDoubleEndedIterator[T < ?Copy]:
    # private fields omitted
```

<a id="DynDoubleEndedIterator.rev"></a>
### `DynDoubleEndedIterator.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="OptionIter"></a>
## `OptionIter`

```hd
pub struct OptionIter[T < ?Copy]:
    # private fields omitted
```

A cursor yielding an optional's payload once, if present.
See [std-iter.option.iterable-cursor](spec/std/iter.md#r-std-iter.option.iterable-cursor).

<a id="OptionIter.rev"></a>
### `OptionIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

Reference: [std.iter](spec/std/iter.md)
