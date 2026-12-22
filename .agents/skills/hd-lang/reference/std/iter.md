# Module `std.iter`

Transform lazy sequences with iterators.

std.iter.Iterator  pub trait Iterator[T]  A source of items, produced one at a time by `std.iter.Iterator.next`.
std.iter.ByRef  pub struct ByRef[I]  A cursor that borrows another cursor and shares its progress.
std.iter.Peekable  pub struct Peekable[I < Iterator[T], T]  A cursor with one cached next result, including a cached exhausted result.
std.iter.Sum  pub trait Sum[T]  A total built from the items of a cursor.
std.iter.Product  pub trait Product[T]  A product built from the items of a cursor.
std.iter.DynIterator  pub struct DynIterator[T]  A concrete cursor forwarding to an erased iterator reference.
std.iter.StepBy  pub struct StepBy[I < Iterator[T], T]  A cursor yielding the first item of its source, then every `skip + 1`th.
std.iter.Fuse  pub struct Fuse[I < Iterator[T], T]  A cursor that stays exhausted after its source's first `.None`.
std.iter.Scan  pub struct Scan[I < Iterator[T], T, S, U, F < FnMut(&mut S, T) -> U?]  A cursor threading a state through `step` for each source item.
std.iter.SkipWhile  pub struct SkipWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]  A cursor skipping a leading run of items its callback accepts.
std.iter.MapWhile  pub struct MapWhile[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]  A cursor mapping items while its callback returns `.Some`.
std.iter.Inspect  pub struct Inspect[I < Iterator[T], T, F < FnMut(&T) -> void = fn(&T) -> void]  A cursor that shows each item to a callback before yielding it.
std.iter.FromFn  pub struct FromFn[T, F < FnMut() -> T? = fn() -> T?]  An iterator built by `std.iter.from_fn`: it calls a closure for each item.
std.iter.from_fn  pub fn from_fn[T, F < FnMut() -> T?](step: F) -> FromFn[T, F]  Returns an iterator that calls `step` for each item, ending at the first `.None`.
std.iter.Copied  pub struct Copied[I < Iterator[R], R, U < Copy]  A lazy cursor returning owned copied values from borrowed items.
std.iter.Cloned  pub struct Cloned[I < Iterator[R], R, U < Clone]  A lazy cursor returning owned cloned values from borrowed items.
std.iter.MapIter  pub struct MapIter[I < Iterator[T], T, U, F < FnMut(T) -> U = fn(T) -> U]  An iterator returned by `std.iter.Iterator.map`: it applies a function to each item.
std.iter.FilterMap  pub struct FilterMap[I < Iterator[T], T, U, F < FnMut(T) -> U? = fn(T) -> U?]  A lazy cursor yielding the present results of a value-consuming callback.
std.iter.Filter  pub struct Filter[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]  An iterator returned by `std.iter.Iterator.filter`: it yields the items a test accepts.
std.iter.Take  pub struct Take[I < Iterator[T], T]  An iterator returned by `std.iter.Iterator.take`: it yields at most a number of items.
std.iter.Enumerate  pub struct Enumerate[I < Iterator[T], T]  An iterator returned by `std.iter.Iterator.enumerate`: it yields each item with its index.
std.iter.Skip  pub struct Skip[I < Iterator[T], T]  An iterator returned by `std.iter.Iterator.skip`: it drops a number of leading items.
std.iter.TakeWhile  pub struct TakeWhile[I < Iterator[T], T, F < FnMut(&T) -> bool = fn(&T) -> bool]  An iterator returned by `std.iter.Iterator.take_while`: it yields items until a test first fails.
std.iter.Zip  pub struct Zip[I < Iterator[T], T, U, J < Iterable[U]]  An iterator returned by `std.iter.Iterator.zip`: it yields pairs from two sources.
std.iter.Chain  pub struct Chain[I < Iterator[T], T, J < Iterable[T]]  An iterator returned by `std.iter.Iterator.chain`: it yields one source and then another.
std.iter.FlatMap  pub struct FlatMap[I < Iterator[T], T, U, J < Iterable[U], F < FnMut(T) -> J = fn(T) -> J]  An iterator returned by `std.iter.Iterator.flat_map`: it yields every item of each mapped collection.
std.iter.FromIterator  pub trait FromIterator[T]  What `collect` builds: a target that gathers items of `T`.
std.iter.FromListLiteral  pub trait FromListLiteral[T]  A type a list literal builds: an empty value with room for the written items, then each item and each spread in order.
std.iter.FromMapLiteral  pub trait FromMapLiteral[K, V]  A type a map literal builds: an empty value with room for the written entries, then each entry in order.
std.iter.Iterable  pub trait Iterable[T]  What `for` iterates: a type whose `std.iter.Iterable.into_iter` returns its cursor type `IntoIter`, an iterator of its items.
std.iter.DoubleEndedIterator  pub trait DoubleEndedIterator[T] < Iterator[T]  A cursor whose front and back share the same remaining sequence.
std.iter.ExactSizeIterator  pub trait ExactSizeIterator[T] < Iterator[T]  A cursor with a constant-time exact remaining item count.
std.iter.Rev  pub struct Rev[I, T]  A lazy reversal of a double-ended cursor.
std.iter.DynDoubleEndedIterator  pub struct DynDoubleEndedIterator[T]  An iterator that runs from either end, behind a `dyn` reference.
std.iter.OptionIter  pub struct OptionIter[T]  A cursor yielding an optional's payload once, if present.
