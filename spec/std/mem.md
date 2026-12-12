# Mem

Status: standard library specification draft.

This chapter defines `std.mem`: moving a value into or out of a place
that a reference reaches, as Rust's `std::mem`. It is ordinary std code
over the [typed memory](../lang/10-modules.md#typed-memory) of
`std.rt.memory`.

## Replace, Swap and Take

A value that is not copied cannot be moved out through a reference. These
functions move it out and leave a value in its place, so the place is
never empty:

```hd
use std.mem.{replace, swap, take}

struct Table:
    rows: List[string]
    spare: List[string]

fn rotate(table: &mut Table) -> List[string]:
    swap(&mut table.rows, &mut table.spare)
    old := replace(&mut table.rows, ["fresh"])
    taken := take(&mut table.spare)
    [old..., taken...]
```

1. r[std-mem.replace] `std.mem` declares `pub fn replace[T < ?Copy](dest: &mut T, value: T) -> T`. It moves `value` into the place `dest` refers to and returns the value that place held.
2. r[std-mem.swap] `std.mem` declares `pub fn swap[T < ?Copy](a: &mut T, b: &mut T) -> void`. It exchanges the values of the two places.
3. r[std-mem.take] `std.mem` declares `pub fn take[T < ?Copy & Default](dest: &mut T) -> T`, with `Default` from `std.ops`. It returns the value of the place `dest` refers to and leaves `T::default()` there.
4. r[std-mem.moves] Each function moves values and copies none: a value it returns or stores is neither counted again nor dropped, and no other code runs between moving a place's value out and storing its new one.

> **Why.** These are Rust's `mem::replace`, `mem::swap` and `mem::take`.
> With them, a method that holds `&mut self` can move out a field that is
> not copied, such as a list it is about to rebuild, without a copy.
> The two exclusive references of `swap` cannot reach the same place
> ([`ref.excl.call`](../lang/13-values-and-references.md#r-ref.excl.call)).
