# Module `std.prelude`

The prelude: the names every module has without a `use`.

## Structs

- [`List`](spec/std/collections.md#r-std-collections.list.type): A uniquely owned growable list that may hold non-copyable elements.
- [`Map`](spec/std/collections.md#r-std-collections.map.type): A uniquely owned hash map whose values may be non-copyable.

## Enums

- [`Ordering`](spec/std/cmp.md): How two values order: `Less`, `Equal`, or `Greater`.
- [`ConsoleError`](spec/std/console.md): The console's heap-free errors: closed, not granted, or another failure code.

## Traits

- [`Display`](spec/std/format.md): The canonical text trait: string interpolation writes a value through it.
- [`Debug`](spec/std/format.md): The debug-text trait: `debug(value)` and `dbg` write a value through it, field by field.
- `Eq`: The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
- [`PartialOrd`](spec/std/cmp.md): Partial ordering: `partial_cmp` answers `.None` when the two values are unordered, as NaN is.
- [`Ord`](spec/std/cmp.md): Total ordering: `cmp` always answers, and agrees with the type's `PartialOrd`.
- `Hash`: A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Iterator`](spec/std/iter.md): A cursor that yields its next item, or None when exhausted.
- [`Iterable`](spec/std/iter.md): What `for` iterates: a type whose `into_iter` returns its cursor type `IntoIter`, an iterator of its items.
- [`Console`](spec/std/console.md): The host capability to write unchanged output text and error text.
- `Copy`: Marks a type whose values copy.
- `Clone`: A type whose values `clone` duplicates.

## Functions

- [`debug`](spec/std/format.md#r-std-format.debug.render): Returns the text that `Debug` writes for `value`: stable, field by field, multi-line, and consistently indented.
- [`dbg`](spec/std/format.md): Prints each value's debug text with its call site, for troubleshooting.
- [`println`](spec/std/console.md): Writes `value`'s `Display` text and a line ending to the `Console` provider that covers the call; it panics when the write fails.

