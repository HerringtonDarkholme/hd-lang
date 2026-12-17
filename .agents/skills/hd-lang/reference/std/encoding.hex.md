# Module `std.encoding.hex`

Bytes as hex text, and back.

## Functions

- [`hex_encode`](#hex_encode): The bytes as lowercase hex text, two digits per byte.
- [`hex_decode`](#hex_decode): Reads hex text into bytes, or returns the first error.

<a id="hex_encode"></a>
## `hex_encode`

```hd
pub fn hex_encode(bytes: &List[u8]) -> string
```

The bytes as lowercase hex text, two digits per byte.
See [std-encoding.hex.encode](../../../spec/std/encoding.md#r-std-encoding.hex.encode).

<a id="hex_decode"></a>
## `hex_decode`

```hd
pub fn hex_decode(text: string) -> Result[List[u8], DecodeError]
```

Reads hex text into bytes, or returns the first error.
See [std-encoding.hex.decode](../../../spec/std/encoding.md#r-std-encoding.hex.decode).

Reference: [std.encoding.hex](spec/std/encoding.md)
