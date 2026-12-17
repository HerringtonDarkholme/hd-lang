# Module `std.encoding.codec`

The parts the hex and base64 codecs share, such as `DecodeError`.

## Enums

- [`DecodeError`](#DecodeError): Why decoding failed: the kind, and the byte position.

## Functions

- [`zeroes`](#zeroes)

<a id="DecodeError"></a>
## `DecodeError`

```hd
pub enum DecodeError:
    InvalidCharacter(position: usize)
    InvalidLength(position: usize)
    InvalidPadding(position: usize)
```

Why decoding failed: the kind, and the byte position.
See [std-encoding.error.declared](../../../spec/std/encoding.md#r-std-encoding.error.declared).

<a id="zeroes"></a>
## `zeroes`

```hd
pub fn zeroes(count: usize) -> List[u8]
```

Reference: [std.encoding.codec](spec/std/encoding.md)
