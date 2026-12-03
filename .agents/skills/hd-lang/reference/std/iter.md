# Module `std.iter`

Iterators: `Iterator`, user-defined cursors, and lazy, named adapters.

- [`Iterator`](#Iterator): A cursor that yields its next item, or None when exhausted.
- [`ByRef`](#ByRef): A cursor that borrows another cursor and shares its progress.
- [`Peekable`](#Peekable): A cursor with one cached next result, including a cached exhausted result.
- [`Sum`](#Sum): A total built from the items of a cursor.
- [`Product`](#Product): A product built from the items of a cursor.
- [`DynIterator`](#DynIterator): A concrete cursor forwarding to an erased iterator reference.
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
- [`Iterable`](#Iterable): What `for` iterates: a type whose `iter` returns its cursor type `IntoIter`, an iterator of its items.
- [`ListIter`](#ListIter): The cursor of a list's `iter`: its elements in order.
- [`MapEntries`](#MapEntries): The cursor of a map's `iter`: its `(key, value)` entries in iteration order.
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

<a id="Iterable"></a>
## `Iterable`

```hd
pub trait Iterable[T < ?Copy] < ?Copy:
    type IntoIter < Iterator[T]
    fn iter(self) -> Self::IntoIter
```

What `for` iterates: a type whose `iter` returns its cursor type `IntoIter`, an iterator of its items.
See [flow.for.iterable.cursor](spec/lang/06-control-flow.md#r-flow.for.iterable.cursor).

<a id="ListIter"></a>
## `ListIter`

```hd
pub struct ListIter[T]:
    # private fields omitted
```

The cursor of a list's `iter`: its elements in order.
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

The cursor of a map's `iter`: its `(key, value)` entries in iteration order.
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
pub struct OptionIter[T]:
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
