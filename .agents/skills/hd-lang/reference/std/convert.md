# Module `std.convert`

Conversion: the trait `From`, which postfix `?` uses, and `TryFrom`.

## Structs

- [`CharTryFromError`](#CharTryFromError): A scalar conversion failed because the number is not a Unicode scalar value.

## Traits

- [`From`](#From): The general conversion trait: `from(value)` builds a `Self` from a `T`, and postfix `?` finds it without an import.
- [`TryFrom`](#TryFrom): An explicit conversion that returns an error when the source cannot be represented.

<a id="From"></a>
## `From`

```hd
pub trait From[T]:
    fn from(value: T) -> Self
```

The general conversion trait: `from(value)` builds a `Self` from a `T`, and postfix `?` finds it without an import.
See [trait.from.module](spec/lang/09-traits.md#r-trait.from.module).

<a id="TryFrom"></a>
## `TryFrom`

```hd
pub trait TryFrom[T]:
    type Error
    fn try_from(value: T) -> Result[Self, Self::Error]
```

An explicit conversion that returns an error when the source cannot be represented.
See [std-convert.try-from.decl](spec/std/convert.md#r-std-convert.try-from.decl).

<a id="CharTryFromError"></a>
## `CharTryFromError`

```hd
pub struct CharTryFromError
```

A scalar conversion failed because the number is not a Unicode scalar value.
See [std-text.char.try-from-u32](spec/std/text.md#r-std-text.char.try-from-u32).

Reference: [std.convert](spec/std/convert.md)
