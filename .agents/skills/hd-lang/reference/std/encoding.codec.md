# Module `std.encoding.codec`

The parts that the hex and base64 decoders share.

This module is not used directly. Its `std.encoding.codec.DecodeError` is what `hex_decode` and
`Base64.decode` return, and it is available as `std.encoding.DecodeError`.

## Examples

```hd
use std.encoding.DecodeError
use std.encoding.hex.hex_decode

assert_equal(hex_decode("zz"), .Err(DecodeError.InvalidCharacter(0)))
```

## `DecodeError`

```hd
@error
pub enum DecodeError:
    @error("invalid character at position $position")
    InvalidCharacter(position: usize)
    @error("invalid length: the text ends at position $position")
    InvalidLength(position: usize)
    @error("invalid padding at position $position")
    InvalidPadding(position: usize)
```

Why hex or base64 text could not be decoded.

`InvalidCharacter` means a character outside the alphabet, `InvalidLength`
means the text stops in the middle of a unit, and `InvalidPadding` means a
misplaced `=` or leftover bits in the last symbol. Each carries the byte
position in the text. Printing the error gives a one-line message.

### Examples

```hd
use std.encoding.DecodeError
use std.encoding.hex.hex_decode

assert_equal(hex_decode("abc"), .Err(DecodeError.InvalidLength(3)))
assert_equal(hex_decode("ag"), .Err(DecodeError.InvalidCharacter(1)))
```

## `zeroes`

```hd
pub fn zeroes(count: usize) -> List[u8]
```

Returns a list of `count` zero bytes; used by the codecs, not for direct use.
