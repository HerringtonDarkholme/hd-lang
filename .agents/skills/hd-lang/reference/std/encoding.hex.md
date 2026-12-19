# Module `std.encoding.hex`

Bytes as hex text, and back.

<a id="hex_encode"></a>
## `hex_encode`

```hd
pub fn hex_encode(bytes: &List[u8]) -> string
```

The bytes as lowercase hex text, two digits per byte.

<a id="hex_decode"></a>
## `hex_decode`

```hd
pub fn hex_decode(text: string) -> Result[List[u8], DecodeError]
```

Reads hex text into bytes, or returns the first error.

Reference: [std.encoding.hex](https://herringtondarkholme.github.io/hd-lang/std/encoding/hex.html)
