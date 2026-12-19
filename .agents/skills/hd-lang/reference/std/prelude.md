# Module `std.prelude`

The prelude: the names every module has without a `use`.

## Structs

- [`List`](https://herringtondarkholme.github.io/hd-lang/std/prelude.html#List): A uniquely owned growable list that may hold non-copyable elements.
- [`Map`](https://herringtondarkholme.github.io/hd-lang/std/prelude.html#Map): A uniquely owned hash map whose values may be non-copyable.

## Enums

- [`Ordering`](https://herringtondarkholme.github.io/hd-lang/std/cmp.html#Ordering): How two values order: `Less`, `Equal`, or `Greater`.
- [`ConsoleError`](https://herringtondarkholme.github.io/hd-lang/std/console.html#ConsoleError): The console's heap-free errors: closed, not granted, or another failure code.

## Traits

- [`Display`](https://herringtondarkholme.github.io/hd-lang/std/format.html#Display): The canonical text trait: string interpolation writes a value through it.
- [`Debug`](https://herringtondarkholme.github.io/hd-lang/std/format.html#Debug): The debug-text trait: `debug(value)` and `dbg` write a value through it, field by field.
- [`Eq`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Eq): The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
- [`PartialOrd`](https://herringtondarkholme.github.io/hd-lang/std/cmp.html#PartialOrd): Partial ordering: `partial_cmp` answers `.None` when the two values are unordered, as NaN is.
- [`Ord`](https://herringtondarkholme.github.io/hd-lang/std/cmp.html#Ord): Total ordering: `cmp` always answers, and agrees with the type's `PartialOrd`.
- [`Hash`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Hash): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Iterator`](https://herringtondarkholme.github.io/hd-lang/std/iter.html#Iterator): A cursor that yields its next item, or None when exhausted.
- [`Iterable`](https://herringtondarkholme.github.io/hd-lang/std/iter.html#Iterable): What `for` iterates: a type whose `into_iter` returns its cursor type `IntoIter`, an iterator of its items.
- [`Console`](https://herringtondarkholme.github.io/hd-lang/std/console.html#Console): The host capability to write unchanged output text and error text.
- [`Copy`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Copy): Marks a type whose values copy.
- [`Clone`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Clone): A type whose values `clone` duplicates.

## Functions

- [`debug`](https://herringtondarkholme.github.io/hd-lang/std/format.html#debug): Returns the text that `Debug` writes for `value`: stable, field by field, multi-line, and consistently indented.
- [`dbg`](https://herringtondarkholme.github.io/hd-lang/std/format.html#dbg): Prints each value's debug text with its call site, for troubleshooting.
- [`println`](https://herringtondarkholme.github.io/hd-lang/std/console.html#println): Writes `value`'s `Display` text and a line ending to the `Console` provider that covers the call; it panics when the write fails.

Reference: [std.prelude](https://herringtondarkholme.github.io/hd-lang/std/prelude.html)
