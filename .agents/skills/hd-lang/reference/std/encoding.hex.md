# Module `std.encoding.hex`

Bytes as hexadecimal text, and back.

Use hex to show or store bytes that people read or compare: hashes, ids,
colors and memory dumps. Each byte becomes two digits, so the text is twice
as long as the bytes. For binary data inside other text formats, base64 is
shorter.

Most code needs only [`hex_encode`] and [`hex_decode`].

## Examples

```hd
use std.encoding.hex.{hex_decode, hex_encode}

assert_equal(hex_encode(&[222, 173, 190, 239]), "deadbeef")
assert_equal(hex_decode("DEADBEEF"), .Ok([222, 173, 190, 239]))
```

<a id="hex_encode"></a>
## `hex_encode`

```hd
pub fn hex_encode(bytes: &List[u8]) -> string
```

Writes the bytes as lowercase hex text, two digits per byte.

An empty list gives an empty string.

### Examples

```hd
use std.encoding.hex.hex_encode

assert_equal(hex_encode(&[0, 15, 255]), "000fff")
```

<a id="hex_decode"></a>
## `hex_decode`

```hd
pub fn hex_decode(text: string) -> Result[List[u8], DecodeError]
```

Reads hex text into bytes, or returns the first error.

Both upper and lower case digits are accepted. The text must have an even
length and nothing but digits, so strip any `0x` prefix, spaces or colons
first. Errors carry the byte position: an `InvalidCharacter` for a bad
digit, or an `InvalidLength` for an odd length.

### Examples

```hd
use std.encoding.DecodeError
use std.encoding.hex.hex_decode

assert_equal(hex_decode("00ff"), .Ok([0, 255]))
assert_equal(hex_decode("0"), .Err(DecodeError.InvalidLength(1)))
assert_equal(hex_decode("0g"), .Err(DecodeError.InvalidCharacter(1)))
```

Reference: [std.encoding.hex](https://herringtondarkholme.github.io/hd-lang/std/encoding/hex.html)
