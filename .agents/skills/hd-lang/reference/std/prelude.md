# Module `std.prelude`

The prelude: the names every module has without a `use`.

## Structs

- [`List`](https://herringtondarkholme.github.io/hd-lang/std/prelude.html#List): An ordered, growable list of `T` values.
- [`Map`](https://herringtondarkholme.github.io/hd-lang/std/prelude.html#Map): A table from keys to values, with at most one value per key.

## Enums

- [`Ordering`](https://herringtondarkholme.github.io/hd-lang/std/cmp.html#Ordering): How two values compare: `Less`, `Equal` or `Greater`.
- [`ConsoleError`](https://herringtondarkholme.github.io/hd-lang/std/console.html#ConsoleError): Why a console call failed.

## Traits

- [`Display`](https://herringtondarkholme.github.io/hd-lang/std/format.html#Display): The text of a value for people to read.
- [`Debug`](https://herringtondarkholme.github.io/hd-lang/std/format.html#Debug): The developer-facing text of a value, which shows its structure.
- [`Eq`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Eq): The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
- [`PartialOrd`](https://herringtondarkholme.github.io/hd-lang/std/cmp.html#PartialOrd): A partial order: [`PartialOrd.partial_cmp`] returns `.None` for values that cannot be compared.
- [`Ord`](https://herringtondarkholme.github.io/hd-lang/std/cmp.html#Ord): A total order: [`Ord.cmp`] always returns an [`Ordering`], and agrees with [`PartialOrd.partial_cmp`].
- [`Hash`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Hash): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Iterator`](https://herringtondarkholme.github.io/hd-lang/std/iter.html#Iterator): A source of items, produced one at a time by [`Iterator.next`].
- [`Iterable`](https://herringtondarkholme.github.io/hd-lang/std/iter.html#Iterable): What `for` iterates: a type whose [`Iterable.into_iter`] returns its cursor type `IntoIter`, an iterator of its items.
- [`Console`](https://herringtondarkholme.github.io/hd-lang/std/console.html#Console): The capability to write standard output and standard error.
- [`Copy`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Copy): Marks a type whose values copy.
- [`Clone`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Clone): A type whose values `clone` duplicates.

## Functions

- [`debug`](https://herringtondarkholme.github.io/hd-lang/std/format.html#debug): Returns the text [`Debug`] writes for `value`.
- [`dbg`](https://herringtondarkholme.github.io/hd-lang/std/format.html#dbg): Prints each value's debug text with the file, line and source expression, for troubleshooting.
- [`println`](https://herringtondarkholme.github.io/hd-lang/std/console.html#println): Prints `value` as text, followed by a newline, to standard output.

Reference: [std.prelude](https://herringtondarkholme.github.io/hd-lang/std/prelude.html)
