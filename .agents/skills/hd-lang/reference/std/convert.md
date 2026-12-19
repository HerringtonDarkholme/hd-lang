# Module `std.convert`

Conversion: the trait `From`, which postfix `?` uses, and `TryFrom`.

<a id="CharTryFromError"></a>
## `CharTryFromError`

```hd
pub struct CharTryFromError
```

A scalar conversion failed because the number is not a Unicode scalar value.

<a id="From"></a>
## `From`

```hd
pub trait From[T]:
    fn from(value: T) -> Self
```

The general conversion trait: `from(value)` builds a `Self` from a `T`, and postfix `?` finds it without an import.

<a id="TryFrom"></a>
## `TryFrom`

```hd
pub trait TryFrom[T]:
    type Error
    fn try_from(value: T) -> Result[Self, Self::Error]
```

An explicit conversion that returns an error when the source cannot be represented.

Reference: [std.convert](https://herringtondarkholme.github.io/hd-lang/std/convert.html)
