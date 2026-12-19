# Module `std.mem`

Moving values in and out of places: [`replace`], [`swap`] and [`take`].

Each works on a place you hold a `&mut` to, and moves values without copying
or cloning them. Use `replace` to put in a new value and keep the old one,
`swap` to exchange two places, and `take` to pull a value out and leave the
default behind. They are the safe way to move a non-copyable value out of a
struct field or list slot, which plain assignment would not allow.

Most code needs `take` and `replace`.

## Examples

```hd
use std.mem.{replace, swap, take}

let mut name = "old"
previous := replace(&mut name, "new")
assert_equal(previous, "old")
assert_equal(name, "new")
```

<a id="replace"></a>
## `replace`

```hd
pub fn replace[T](dest: &mut T, value: T) -> T
```

Puts `value` in the place `dest` refers to and returns the value it held.

### Examples

```hd
use std.mem.replace

let mut state = "idle"
before := replace(&mut state, "running")
assert_equal(before, "idle")
assert_equal(state, "running")
```

<a id="swap"></a>
## `swap`

```hd
pub fn swap[T](a: &mut T, b: &mut T) -> void
```

Exchanges the values of the two places.

### Examples

```hd
use std.mem.swap

let mut x = 1
let mut y = 2
swap(&mut x, &mut y)
assert_equal((x, y), (2, 1))
```

<a id="take"></a>
## `take`

```hd
pub fn take[T < Default](dest: &mut T) -> T
```

Returns the value of the place `dest` refers to, leaving `T::default()`
there.

Use it to move a `List` or `string` out of a field you only have `&mut` to.

### Examples

```hd
use std.mem.take

let mut items = [1, 2]
taken := take(&mut items)
assert_equal(&taken, &[1, 2])
assert(items.is_empty())
```

Reference: [std.mem](https://herringtondarkholme.github.io/hd-lang/std/mem.html)
