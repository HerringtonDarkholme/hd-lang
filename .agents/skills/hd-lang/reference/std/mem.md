# Module `std.mem`

Moving values in and out of places: `replace`, `swap` and `take`.

<a id="replace"></a>
## `replace`

```hd
pub fn replace[T](dest: &mut T, value: T) -> T
```

Puts `value` in the place `dest` refers to and gives back the value it held.

<a id="swap"></a>
## `swap`

```hd
pub fn swap[T](a: &mut T, b: &mut T) -> void
```

Exchanges the values of the two places.

<a id="take"></a>
## `take`

```hd
pub fn take[T < Default](dest: &mut T) -> T
```

Gives back the value of the place `dest` refers to, leaving `T::default()` there.

Reference: [std.mem](https://herringtondarkholme.github.io/hd-lang/std/mem.html)
