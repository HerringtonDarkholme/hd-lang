# Module `std.iter`

Iterators: `Iterator`, user-defined cursors, and lazy, named adapters.

<a id="ByRef"></a>
## `ByRef`

```hd
pub struct ByRef[I]:
    # private fields omitted
```

A cursor that borrows another cursor and shares its progress.

`impl ByRef`

<h3 id="ByRef.rev"><code>pub fn rev[T](self) -&gt; Rev[Self, T] where I &lt; DoubleEndedIterator[T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Peekable"></a>
## `Peekable`

```hd
pub struct Peekable[I < Iterator[T], T]:
    # private fields omitted
```

A cursor with one cached next result, including a cached exhausted result.

`impl Peekable`

<h3 id="Peekable.peek"><code>pub fn peek(&amp;mut self) -&gt; (&amp;T)?</code></h3>

Borrows the next item without consuming it from this cursor.
See [std-iter.peekable.peek](spec/std/iter.md#r-std-iter.peekable.peek).

<h3 id="Peekable.next_if"><code>pub fn next_if[F &lt; FnMut(&amp;T) -&gt; bool](&amp;mut self, mut predicate: F) -&gt; T?</code></h3>

Consumes the next item only when `predicate` accepts a reference to it.
See [std-iter.peekable.next-if](spec/std/iter.md#r-std-iter.peekable.next-if).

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
See [std-iter.step-by](spec/std/iter.md#r-std-iter.step-by).

<a id="Fuse"></a>
## `Fuse`

```hd
pub struct Fuse[I < Iterator[T], T]:
    # private fields omitted
```

A cursor that stays exhausted after its source's first `.None`.
See [std-iter.fuse](spec/std/iter.md#r-std-iter.fuse).

<a id="Scan"></a>
## `Scan`

```hd
pub struct Scan[I < Iterator[T], T, S, U, F < FnMut(&mut S, T) -> U?]:
    # private fields omitted
```

A cursor threading a state through `step` for each source item.
See [std-iter.scan](spec/std/iter.md#r-std-iter.scan).

<a id="SkipWhile"></a>
## `SkipWhile`

```hd
pub struct SkipWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

A cursor skipping a leading run of items its callback accepts.
See [std-iter.skip-while](spec/std/iter.md#r-std-iter.skip-while).

<a id="MapWhile"></a>
## `MapWhile`

```hd
pub struct MapWhile[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]:
    # private fields omitted
```

A cursor mapping items while its callback returns `.Some`.
See [std-iter.map-while](spec/std/iter.md#r-std-iter.map-while).

<a id="Inspect"></a>
## `Inspect`

```hd
pub struct Inspect[I < Iterator[T], T, F < FnMut(&T) -> void = fn(&T) -> void]:
    # private fields omitted
```

A cursor that shows each item to a callback before yielding it.
See [std-iter.inspect](spec/std/iter.md#r-std-iter.inspect).

<a id="FromFn"></a>
## `FromFn`

```hd
pub struct FromFn[T, F < FnMut() -> T? = fn() -> T?]:
    # private fields omitted
```

<a id="Copied"></a>
## `Copied`

```hd
pub struct Copied[I < Iterator[R], R, U < Copy]:
    # private fields omitted
```

A lazy cursor returning owned copied values from borrowed items.

`impl Copied`

<h3 id="Copied.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.concrete-rev](spec/std/iter.md#r-std-iter.double-ended.concrete-rev).

<a id="Cloned"></a>
## `Cloned`

```hd
pub struct Cloned[I < Iterator[R], R, U < Clone]:
    # private fields omitted
```

A lazy cursor returning owned cloned values from borrowed items.

`impl Cloned`

<h3 id="Cloned.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.concrete-rev](spec/std/iter.md#r-std-iter.double-ended.concrete-rev).

<a id="MapIter"></a>
## `MapIter`

```hd
pub struct MapIter[I < Iterator[T], T, U, F < FnMut(T) -> U = fn(T) -> U]:
    # private fields omitted
```

`impl MapIter`

<h3 id="MapIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="FilterMap"></a>
## `FilterMap`

```hd
pub struct FilterMap[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]:
    # private fields omitted
```

A lazy cursor yielding the present results of a value-consuming callback.

`impl FilterMap`

<h3 id="FilterMap.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Filter"></a>
## `Filter`

```hd
pub struct Filter[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

`impl Filter`

<h3 id="Filter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Take"></a>
## `Take`

```hd
pub struct Take[I < Iterator[T], T]:
    # private fields omitted
```

`impl Take`

<h3 id="Take.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Enumerate"></a>
## `Enumerate`

```hd
pub struct Enumerate[I < Iterator[T], T]:
    # private fields omitted
```

`impl Enumerate`

<h3 id="Enumerate.rev"><code>pub fn rev(self) -&gt; Rev[Self, (usize, T)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Skip"></a>
## `Skip`

```hd
pub struct Skip[I < Iterator[T], T]:
    # private fields omitted
```

`impl Skip`

<h3 id="Skip.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="TakeWhile"></a>
## `TakeWhile`

```hd
pub struct TakeWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]:
    # private fields omitted
```

<a id="Zip"></a>
## `Zip`

```hd
pub struct Zip[I < Iterator[T], T, U, J < Iterable[U]]:
    # private fields omitted
```

`impl Zip`

<h3 id="Zip.rev"><code>pub fn rev(self) -&gt; Rev[Self, (T, U)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Chain"></a>
## `Chain`

```hd
pub struct Chain[I < Iterator[T], T, J < Iterable[T]]:
    # private fields omitted
```

`impl Chain`

<h3 id="Chain.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="FlatMap"></a>
## `FlatMap`

```hd
pub struct FlatMap[I < Iterator[T], T, U, J < Iterable[U], F < FnMut(T) -> J = fn(T) -> J]:
    # private fields omitted
```

`impl FlatMap`

<h3 id="FlatMap.rev"><code>pub fn rev(self) -&gt; Rev[Self, U]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Rev"></a>
## `Rev`

```hd
pub struct Rev[I, T]:
    # private fields omitted
```

A lazy reversal of a double-ended cursor.

`impl Rev`

<h3 id="Rev.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="DynDoubleEndedIterator"></a>
## `DynDoubleEndedIterator`

```hd
pub struct DynDoubleEndedIterator[T]:
    # private fields omitted
```

`impl DynDoubleEndedIterator`

<h3 id="DynDoubleEndedIterator.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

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

`impl OptionIter`

<h3 id="OptionIter.rev"><code>pub fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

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

A cursor that yields its next item, or None when exhausted.

<h3 id="Iterator.size_hint"><code>fn size_hint(&amp;self) -&gt; (usize, usize?)</code></h3>

Bounds on the remaining item count if nothing else advances the source.
The upper bound is absent when unknown. Aliases and callbacks can invalidate
either bound. Only use hints to reserve capacity.

<h3 id="Iterator.peekable"><code>fn peekable(self) -&gt; Peekable[Self, T]</code></h3>

Buffers the next result for borrowed lookahead, including an exhausted result.
See [std-iter.peekable.method](spec/std/iter.md#r-std-iter.peekable.method).

<h3 id="Iterator.copied"><code>fn copied[U &lt; Copy](self) -&gt; Copied[Self, T, U] where T &lt; CopyItem[U]</code></h3>

Lazily copies each borrowed item into an owned value.
See [std-iter.copied.value](spec/std/iter.md#r-std-iter.copied.value).

<h3 id="Iterator.cloned"><code>fn cloned[U &lt; Clone](self) -&gt; Cloned[Self, T, U] where T &lt; CloneItem[U]</code></h3>

Lazily clones each borrowed item into an owned value.
See [std-iter.cloned.value](spec/std/iter.md#r-std-iter.cloned.value).

<h3 id="Iterator.filter_map"><code>fn filter_map[U, F &lt; FnMut(T) -&gt; U?](self, transform: F) -&gt; FilterMap[Self, T, U, F]</code></h3>

Lazily yields each present result of `transform`, in source order.
See [std-iter.filter-map.value](spec/std/iter.md#r-std-iter.filter-map.value).

<h3 id="Iterator.any"><code>fn any[F &lt; FnMut(&amp;T) -&gt; bool](self, mut test: F) -&gt; bool</code></h3>

True when `test` accepts an item; it stops at the first one.
See [std-iter.adapter.any.fn-mut](spec/std/iter.md#r-std-iter.adapter.any.fn-mut).

<h3 id="Iterator.all"><code>fn all[F &lt; FnMut(&amp;T) -&gt; bool](self, mut test: F) -&gt; bool</code></h3>

True when `test` accepts every item; it stops at the first one it rejects.
See [std-iter.adapter.all.fn-mut](spec/std/iter.md#r-std-iter.adapter.all.fn-mut).

<h3 id="Iterator.find"><code>fn find[F &lt; FnMut(&amp;T) -&gt; bool](self, mut test: F) -&gt; T?</code></h3>

The first item that `test` accepts, in `.Some`, or `.None`.
See [std-iter.adapter.find.fn-mut](spec/std/iter.md#r-std-iter.adapter.find.fn-mut).

<h3 id="Iterator.last"><code>fn last(self) -&gt; T?</code></h3>

The final remaining item, or `.None` when there is none.
See [std-iter.last.value](spec/std/iter.md#r-std-iter.last.value).

<h3 id="Iterator.position"><code>fn position[F &lt; FnMut(T) -&gt; bool $ R, $ R](&amp;mut self, mut test: F) -&gt; usize? $ R</code></h3>

The first matching item's remaining index; keeps this cursor after that item.
See [std-iter.position.value](spec/std/iter.md#r-std-iter.position.value).

<h3 id="Iterator.for_each"><code>fn for_each[F &lt; FnMut(T) -&gt; void $ R, $ R](self, mut visit: F) -&gt; void $ R</code></h3>

Calls `visit` once for each remaining item, in order.
See [std-iter.for-each.value](spec/std/iter.md#r-std-iter.for-each.value).

<h3 id="Iterator.count"><code>fn count(self) -&gt; usize</code></h3>

The number of remaining items; it drains the iterator.
See [std-iter.adapter.count.owned-drain](spec/std/iter.md#r-std-iter.adapter.count.owned-drain).

<h3 id="Iterator.min"><code>fn min(self) -&gt; T? where T &lt; Ord</code></h3>

The smallest remaining item, the first of equal ones, or `.None`; it drains the iterator.
See [std-iter.adapter.min.value](spec/std/iter.md#r-std-iter.adapter.min.value).

<h3 id="Iterator.max"><code>fn max(self) -&gt; T? where T &lt; Ord</code></h3>

The largest remaining item, the last of equal ones, or `.None`; it drains the iterator.
See [std-iter.adapter.max.value](spec/std/iter.md#r-std-iter.adapter.max.value).

<h3 id="Iterator.fold"><code>fn fold[A, F &lt; FnMut(A, T) -&gt; A $ R, $ R](self, initial: A, mut step: F) -&gt; A $ R</code></h3>

Folds the remaining items into `initial`: `step(accumulator, item)` per item, in order.
See [std-iter.adapter.fold.fn-mut](spec/std/iter.md#r-std-iter.adapter.fold.fn-mut).

<h3 id="Iterator.collect"><code>fn collect[C &lt; FromIterator[T]](self) -&gt; C</code></h3>

A `C` built from the remaining items of `self`; the target is named by the expected type or the type argument, as `List[_]`.
See [std-iter.adapter.collect.value-target](spec/std/iter.md#r-std-iter.adapter.collect.value-target).

<h3 id="Iterator.step_by"><code>fn step_by(self, step: usize) -&gt; StepBy[Self, T]</code></h3>

Yields the first item, then every `step`th item after it; a zero `step` panics.
See [std-iter.step-by](spec/std/iter.md#r-std-iter.step-by).

<h3 id="Iterator.fuse"><code>fn fuse(self) -&gt; Fuse[Self, T]</code></h3>

Yields the items of `self` until its first `.None`, and `.None` from then on.
See [std-iter.fuse](spec/std/iter.md#r-std-iter.fuse).

<h3 id="Iterator.scan"><code>fn scan[S, U, F &lt; FnMut(&amp;mut S, T) -&gt; U?](self, initial: S, step: F) -&gt; Scan[Self, T, S, U, F]</code></h3>

Yields `step(&mut state, item)` for each item until a step returns `.None`.
See [std-iter.scan](spec/std/iter.md#r-std-iter.scan).

<h3 id="Iterator.skip_while"><code>fn skip_while[F &lt; FnMut(&amp;T) -&gt; bool](self, skip: F) -&gt; SkipWhile[Self, T, F]</code></h3>

Skips items while `skip` accepts them, then yields every item from the first one it rejects.
See [std-iter.skip-while](spec/std/iter.md#r-std-iter.skip-while).

<h3 id="Iterator.map_while"><code>fn map_while[U, F &lt; FnMut(T) -&gt; U?](self, transform: F) -&gt; MapWhile[Self, T, U, F]</code></h3>

Yields `transform(item)` while it is `.Some`.
See [std-iter.map-while](spec/std/iter.md#r-std-iter.map-while).

<h3 id="Iterator.inspect"><code>fn inspect[F &lt; FnMut(&amp;T) -&gt; void](self, observe: F) -&gt; Inspect[Self, T, F]</code></h3>

Yields the items of `self`, calling `observe` with a reference to each first.
See [std-iter.inspect](spec/std/iter.md#r-std-iter.inspect).

<h3 id="Iterator.nth"><code>fn nth(&amp;mut self, n: usize) -&gt; T?</code></h3>

The item `n` places ahead, consuming it and the items before it; `.None` when fewer remain.
See [std-iter.nth](spec/std/iter.md#r-std-iter.nth).

<h3 id="Iterator.min_by"><code>fn min_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering $ R, $ R](self, mut compare: F) -&gt; T? $ R</code></h3>

The least item by `compare`, the first of equal ones, or `.None`.
See [std-iter.min-by](spec/std/iter.md#r-std-iter.min-by).

<h3 id="Iterator.max_by"><code>fn max_by[F &lt; FnMut(&amp;T, &amp;T) -&gt; Ordering $ R, $ R](self, mut compare: F) -&gt; T? $ R</code></h3>

The greatest item by `compare`, the last of equal ones, or `.None`.
See [std-iter.max-by](spec/std/iter.md#r-std-iter.max-by).

<h3 id="Iterator.partition"><code>fn partition[C &lt; FromIterator[T], F &lt; FnMut(&amp;T) -&gt; bool $ R, $ R](
    self,
    mut keep: F,
) -&gt; (C, C) $ R</code></h3>

Two collections: the items `keep` accepts, and the rest, each in order.
See [std-iter.partition](spec/std/iter.md#r-std-iter.partition).

<h3 id="Iterator.unzip"><code>fn unzip[A, B, CA &lt; FromIterator[A], CB &lt; FromIterator[B]](
    self,
) -&gt; (CA, CB) where T &lt; PairItem[A, B]</code></h3>

Two collections: the first and the second halves of each pair item, in order.
See [std-iter.unzip](spec/std/iter.md#r-std-iter.unzip).

<h3 id="Iterator.try_fold"><code>fn try_fold[A, E, F &lt; FnMut(A, T) -&gt; Result[A, E] $ R, $ R](
    &amp;mut self,
    initial: A,
    mut step: F,
) -&gt; Result[A, E] $ R</code></h3>

Folds items with `step` until it returns `.Err`, which it returns at once; the rest stay unread.
See [std-iter.try-fold](spec/std/iter.md#r-std-iter.try-fold).

<h3 id="Iterator.find_map"><code>fn find_map[U, F &lt; FnMut(T) -&gt; U? $ R, $ R](&amp;mut self, mut transform: F) -&gt; U? $ R</code></h3>

The first `.Some` that `transform` returns; the rest stay unread.
See [std-iter.find-map](spec/std/iter.md#r-std-iter.find-map).

<h3 id="Iterator.reduce"><code>fn reduce[F &lt; FnMut(T, T) -&gt; T $ R, $ R](self, mut step: F) -&gt; T? $ R</code></h3>

Folds the items with `step`, starting from the first; `.None` for no items.
See [std-iter.reduce](spec/std/iter.md#r-std-iter.reduce).

<h3 id="Iterator.eq"><code>fn eq[J &lt; Iterable[T]](self, other: J) -&gt; bool where T &lt; Eq</code></h3>

True when `self` and `other` yield equal items, as many of each.
See [std-iter.eq](spec/std/iter.md#r-std-iter.eq).

<h3 id="Iterator.cmp"><code>fn cmp[J &lt; Iterable[T]](self, other: J) -&gt; Ordering where T &lt; Ord</code></h3>

The lexicographic order of the items of `self` against those of `other`.
See [std-iter.cmp](spec/std/iter.md#r-std-iter.cmp).

<h3 id="Iterator.is_sorted"><code>fn is_sorted(self) -&gt; bool where T &lt; PartialOrd</code></h3>

True when each item is less than or equal to the next; `false` at an unordered pair.
See [std-iter.is-sorted](spec/std/iter.md#r-std-iter.is-sorted).

<a id="Sum"></a>
## `Sum`

```hd
pub trait Sum[T]:
    fn sum[I < Iterator[T]](items: I) -> Self
```

A total built from the items of a cursor.

<a id="Product"></a>
## `Product`

```hd
pub trait Product[T]:
    fn product[I < Iterator[T]](items: I) -> Self
```

A product built from the items of a cursor.

<a id="FromIterator"></a>
## `FromIterator`

```hd
pub trait FromIterator[T]:
    fn from_iter[I < Iterator[T]](items: I) -> Self
```

What `collect` builds: a target that gathers items of `T`.
See [std-iter.collect.generic-noncopy-cursor](spec/std/iter.md#r-std-iter.collect.generic-noncopy-cursor).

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
See [expr.list.builder](spec/lang/05-expressions.md#r-expr.list.builder).

<h3 id="FromListLiteral.literal_with_capacity"><code>fn literal_with_capacity(capacity: usize) -&gt; Self</code></h3>

An empty value with room for `capacity` written items.

<h3 id="FromListLiteral.literal_push"><code>fn literal_push(&amp;mut self, item: T) -&gt; void</code></h3>

Adds one written item at the end.

<h3 id="FromListLiteral.literal_extend"><code>fn literal_extend[I &lt; Iterable[T]](&amp;mut self, items: I) -&gt; void</code></h3>

Adds a spread's items at the end, in order: by default, one
`literal_push` each.

<h3 id="FromListLiteral.literal_extend_run"><code>fn literal_extend_run(&amp;mut self, run: Run[T]) -&gt; void</code></h3>

Moves a run's items in at the end, in order: by default, one
`literal_push` each. A host boundary builds a decoded sequence
through it, so a contiguous collection moves them in one copy.
See [std-iter.literal.extend-run](spec/std/iter.md#r-std-iter.literal.extend-run).

<a id="FromMapLiteral"></a>
## `FromMapLiteral`

```hd
pub trait FromMapLiteral[K, V]:
    fn literal_with_capacity(capacity: usize) -> Self
    fn literal_insert(&mut self, key: K, value: V) -> void
```

A type a map literal builds: an empty value with room for the written
entries, then each entry in order.
See [expr.map.builder](spec/lang/05-expressions.md#r-expr.map.builder).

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

What `for` iterates: a type whose `into_iter` returns its cursor type `IntoIter`, an iterator of its items.
See [flow.for.iterable.into-iter](spec/lang/06-control-flow.md#r-flow.for.iterable.into-iter).

<a id="DoubleEndedIterator"></a>
## `DoubleEndedIterator`

```hd
pub trait DoubleEndedIterator[T] < Iterator[T]:
    fn next_back(&mut self) -> T?
    fn rev(self) -> Rev[Self, T]
```

A cursor whose front and back share the same remaining sequence.

<h3 id="DoubleEndedIterator.rev"><code>fn rev(self) -&gt; Rev[Self, T]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="ExactSizeIterator"></a>
## `ExactSizeIterator`

```hd
pub trait ExactSizeIterator[T] < Iterator[T]:
    fn len(&self) -> usize
```

A cursor with a constant-time exact remaining item count.

<a id="from_fn"></a>
## `from_fn`

```hd
pub fn from_fn[T, F < FnMut() -> T?](step: F) -> FromFn[T, F]
```

Reference: [std.iter](spec/std/iter.md)
