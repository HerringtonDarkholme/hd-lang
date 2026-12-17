# Module `std.compress.deflate`

The DEFLATE encoder (RFC 1951) behind `std.compress`.

## Structs

- [`Deflater`](#Deflater): The DEFLATE encoder: the window, the match finder's tables, the pending block's tokens and the output bits.

<a id="Deflater"></a>
## `Deflater`

```hd
pub struct Deflater:
    # private fields omitted
```

The DEFLATE encoder: the window, the match finder's tables, the pending block's tokens and the output bits.

<a id="Deflater.new"></a>
### `Deflater.new`

```hd
pub fn new(level: u8) -> Deflater
```

An encoder at `level`, 0 to 9, that has seen no input.

<a id="Deflater.write"></a>
### `Deflater.write`

```hd
pub fn write(&mut self, input: &List[u8]) -> void
```

Adds `input` and encodes every block it completes.

<a id="Deflater.flush"></a>
### `Deflater.flush`

```hd
pub fn flush(&mut self) -> void
```

Encodes every byte so far and ends on a byte boundary: the pending block, then an empty stored block (zlib's Z_SYNC_FLUSH).

<a id="Deflater.finish"></a>
### `Deflater.finish`

```hd
pub fn finish(&mut self) -> void
```

Encodes every byte so far as the last block and pads the last byte.

<a id="Deflater.take"></a>
### `Deflater.take`

```hd
pub fn take(&mut self) -> List[u8]
```

Moves the finished output bytes out.

