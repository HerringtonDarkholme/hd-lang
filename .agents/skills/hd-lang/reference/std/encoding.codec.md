# Module `std.encoding.codec`

The parts the hex and base64 codecs share, such as `DecodeError`.

<a id="DecodeError"></a>
## `DecodeError`

```hd
pub enum DecodeError:
    InvalidCharacter(position: usize)
    InvalidLength(position: usize)
    InvalidPadding(position: usize)
```

Why decoding failed: the kind, and the byte position.

<a id="zeroes"></a>
## `zeroes`

```hd
pub fn zeroes(count: usize) -> List[u8]
```

Reference: [std.encoding.codec](https://herringtondarkholme.github.io/hd-lang/std/encoding.html)
