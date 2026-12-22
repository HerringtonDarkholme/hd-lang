# Module `std.prelude`

The prelude: the names every module has without a `use`.

std.prelude.List  pub struct List[T]  An ordered, growable list of `T` values.
std.prelude.Map  pub struct Map[K < Eq & Hash, V]  A table from keys to values, with at most one value per key.
std.prelude.Display  pub trait Display  The text of a value for people to read.
std.prelude.Debug  pub trait Debug  The developer-facing text of a value, which shows its structure.
std.prelude.debug  pub fn debug[T < Debug](value: T) -> string  Returns the text `std.prelude.Debug` writes for `value`.
std.prelude.dbg  pub fn dbg[Args < Tuple](values...: Args) -> void  Prints each value's debug text with the file, line and source expression, for troubleshooting.
std.prelude.Eq  pub trait Eq  The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
std.prelude.PartialOrd  pub trait PartialOrd < Eq  A partial order: `std.prelude.PartialOrd.partial_cmp` returns `.None` for values that cannot be compared.
std.prelude.Ord  pub trait Ord < PartialOrd  A total order: `std.prelude.Ord.cmp` always returns an `std.cmp.Ordering`, and agrees with `std.prelude.PartialOrd.partial_cmp`.
std.prelude.Ordering  pub enum Ordering  How two values compare: `Less`, `Equal` or `Greater`.
std.prelude.Hash  pub trait Hash  A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
std.prelude.Iterator  pub trait Iterator[T]  A source of items, produced one at a time by `std.prelude.Iterator.next`.
std.prelude.Iterable  pub trait Iterable[T]  What `for` iterates: a type whose `std.prelude.Iterable.into_iter` returns its cursor type `IntoIter`, an iterator of its items.
std.prelude.DoubleEndedIterator  pub trait DoubleEndedIterator[T] < Iterator[T]  A cursor whose front and back share the same remaining sequence.
std.prelude.ExactSizeIterator  pub trait ExactSizeIterator[T] < Iterator[T]  A cursor with a constant-time exact remaining item count.
std.prelude.Console  pub trait Console  The capability to write standard output and standard error.
std.prelude.ConsoleError  pub enum ConsoleError  Why a console call failed.
std.prelude.println  pub fn println[T < Display](value: T) -> void $ Console  Prints `value` as text, followed by a newline, to standard output.
std.prelude.Suspend  impl[T] Suspend[T]
std.prelude.Copy  pub trait Copy  Marks a type whose values copy.
std.prelude.Clone  pub trait Clone  A type whose values `clone` duplicates.
