# Module `std.prelude`

The prelude: the names every module has without a `use`.

## Structs

- [`List`](https://herringtondarkholme.github.io/hd-lang/std/prelude/struct.List.html): An ordered, growable list of `T` values.
- [`Map`](https://herringtondarkholme.github.io/hd-lang/std/prelude/struct.Map.html): A table from keys to values, with at most one value per key.

## Enums

- [`Ordering`](https://herringtondarkholme.github.io/hd-lang/std/cmp/enum.Ordering.html): How two values compare: `Less`, `Equal` or `Greater`.
- [`ConsoleError`](https://herringtondarkholme.github.io/hd-lang/std/console/enum.ConsoleError.html): Why a console call failed.

## Traits

- [`Display`](https://herringtondarkholme.github.io/hd-lang/std/format/trait.Display.html): The text of a value for people to read.
- [`Debug`](https://herringtondarkholme.github.io/hd-lang/std/format/trait.Debug.html): The developer-facing text of a value, which shows its structure.
- [`Eq`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Eq.html): The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
- [`PartialOrd`](https://herringtondarkholme.github.io/hd-lang/std/cmp/trait.PartialOrd.html): A partial order: [`PartialOrd.partial_cmp`] returns `.None` for values that cannot be compared.
- [`Ord`](https://herringtondarkholme.github.io/hd-lang/std/cmp/trait.Ord.html): A total order: [`Ord.cmp`] always returns an [`Ordering`], and agrees with [`PartialOrd.partial_cmp`].
- [`Hash`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Hash.html): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Iterator`](https://herringtondarkholme.github.io/hd-lang/std/iter/trait.Iterator.html): A source of items, produced one at a time by [`Iterator.next`].
- [`Iterable`](https://herringtondarkholme.github.io/hd-lang/std/iter/trait.Iterable.html): What `for` iterates: a type whose [`Iterable.into_iter`] returns its cursor type `IntoIter`, an iterator of its items.
- [`DoubleEndedIterator`](https://herringtondarkholme.github.io/hd-lang/std/iter/trait.DoubleEndedIterator.html): A cursor whose front and back share the same remaining sequence.
- [`ExactSizeIterator`](https://herringtondarkholme.github.io/hd-lang/std/iter/trait.ExactSizeIterator.html): A cursor with a constant-time exact remaining item count.
- [`Console`](https://herringtondarkholme.github.io/hd-lang/std/console/trait.Console.html): The capability to write standard output and standard error.
- [`Copy`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Copy.html): Marks a type whose values copy.
- [`Clone`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Clone.html): A type whose values `clone` duplicates.

## Functions

- [`debug`](https://herringtondarkholme.github.io/hd-lang/std/format/fn.debug.html): Returns the text [`Debug`] writes for `value`.
- [`dbg`](https://herringtondarkholme.github.io/hd-lang/std/format/fn.dbg.html): Prints each value's debug text with the file, line and source expression, for troubleshooting.
- [`println`](https://herringtondarkholme.github.io/hd-lang/std/console/fn.println.html): Prints `value` as text, followed by a newline, to standard output.

Reference: [std.prelude](https://herringtondarkholme.github.io/hd-lang/std/prelude.html)
