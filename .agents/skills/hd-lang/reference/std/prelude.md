# Module `std.prelude`

The prelude: the names every module has without a `use`.

## Structs

- `std.prelude.List`: An ordered, growable list of `T` values.
- `std.prelude.Map`: A table from keys to values, with at most one value per key.

## Enums

- `std.prelude.Ordering`: How two values compare: `Less`, `Equal` or `Greater`.
- `std.prelude.ConsoleError`: Why a console call failed.

## Traits

- `std.prelude.Display`: The text of a value for people to read.
- `std.prelude.Debug`: The developer-facing text of a value, which shows its structure.
- `std.prelude.Eq`: The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
- `std.prelude.PartialOrd`: A partial order: `std.cmp.PartialOrd.partial_cmp` returns `.None` for values that cannot be compared.
- `std.prelude.Ord`: A total order: `std.cmp.Ord.cmp` always returns an `std.cmp.Ordering`, and agrees with `std.cmp.PartialOrd.partial_cmp`.
- `std.prelude.Hash`: A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- `std.prelude.Iterator`: A source of items, produced one at a time by `std.iter.Iterator.next`.
- `std.prelude.Iterable`: What `for` iterates: a type whose `std.iter.Iterable.into_iter` returns its cursor type `IntoIter`, an iterator of its items.
- `std.prelude.DoubleEndedIterator`: A cursor whose front and back share the same remaining sequence.
- `std.prelude.ExactSizeIterator`: A cursor with a constant-time exact remaining item count.
- `std.prelude.Console`: The capability to write standard output and standard error.
- `std.prelude.Copy`: Marks a type whose values copy.
- `std.prelude.Clone`: A type whose values `clone` duplicates.

## Functions

- `std.prelude.debug`: Returns the text `std.format.Debug` writes for `value`.
- `std.prelude.dbg`: Prints each value's debug text with the file, line and source expression, for troubleshooting.
- `std.prelude.println`: Prints `value` as text, followed by a newline, to standard output.
