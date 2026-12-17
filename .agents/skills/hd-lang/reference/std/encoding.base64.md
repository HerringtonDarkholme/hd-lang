# Module `std.encoding.base64`

Bytes as base64 text, and back.

## Enums

- [`Base64`](#Base64): A base64 encoding: the standard or URL-safe alphabet, with or without `=` padding.

<a id="Base64"></a>
## `Base64`

```hd
pub enum Base64:
    Standard
    StandardNoPad
    Url
    UrlNoPad
```

A base64 encoding: the standard or URL-safe alphabet, with or without `=` padding.
See [std-encoding.base64.variants](../../../spec/std/encoding.md#r-std-encoding.base64.variants).

<a id="Base64.encode"></a>
### `Base64.encode`

```hd
pub fn encode(self, bytes: &List[u8]) -> string
```

The bytes as text in this encoding.
See [std-encoding.base64.encode](../../../spec/std/encoding.md#r-std-encoding.base64.encode).

<a id="Base64.decode"></a>
### `Base64.decode`

```hd
pub fn decode(self, text: string) -> Result[List[u8], DecodeError]
```

Reads text in this encoding into bytes, or returns the first error.
See [std-encoding.base64.decode](../../../spec/std/encoding.md#r-std-encoding.base64.decode).

Reference: [std.encoding.base64](spec/std/encoding.md)
