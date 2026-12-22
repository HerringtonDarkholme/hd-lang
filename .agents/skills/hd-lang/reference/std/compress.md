# Module `std.compress`

Compression and decompression of DEFLATE data, as raw DEFLATE, zlib or gzip.

`compress(bytes, format)` and `decompress(bytes, format, max_size)` work on
whole buffers. The format picks the wrapper: `.Gzip` for `.gz` files and
HTTP `gzip`, `.Zlib` for PNG and git, and `.Deflate` for raw data such as
zip entries. `std.compress.decompress` takes a size limit, so a small hostile input
cannot expand to fill memory. For data that arrives in pieces, `std.compress.Compressor`
and `std.compress.Decompressor` take and return chunks. `std.compress.Encoder` and `std.compress.Decoder` plug the
same into `std.io.Write` and `std.io.Read`. A larger `std.compress.Level` gives smaller output and
takes longer.

Most programs need `std.compress.compress` and `decompress`. Always pass a limit you can
afford to `decompress`.

## Examples

```hd
use std.compress.{compress, decompress}

text := "hello hello hello hello".to_utf8()
packed := compress(text.clone(), .Gzip)
assert_equal(decompress(packed, .Gzip, 1000).unwrap(), text)
```

## `Level`

```hd
pub struct Level:
    # private fields omitted
```

How hard the encoder looks for matches, from 0 to 9.

0 stores without compressing, 1 is fastest, 9 gives the smallest output. The
default is 6, as in zlib, Go and Python. The level changes only speed and
size, never what `std.compress.decompress` returns.

### Examples

```hd
use std.compress.Level

assert_equal(Level::new(9).value(), 9)
assert_equal(Level::fast().value(), 1)
assert_equal(Level::best().value(), 9)
```

### `Level.new`

```hd
pub fn new(value: u8) -> Level
```

Returns the level `value`, from 0 to 9.

#### Panics

Panics when `value` is more than 9.


### `Level.fast`

```hd
pub fn fast() -> Level
```

Returns level 1, the fastest.


### `Level.best`

```hd
pub fn best() -> Level
```

Returns level 9, the smallest output.


### `Level.value`

```hd
pub fn value(&self) -> u8
```

Returns the level's number.


- `impl Default for Level`
- `impl Debug for Level` (derived)
- `impl Eq for Level` (derived)

## `Decompressor`

```hd
pub struct Decompressor:
    # private fields omitted
```

A decoder fed in pieces.

Give it input as it arrives with `decompress(input, max)`; it returns up to
`max` bytes and keeps input it has not used. Nothing waits. Check `std.compress.Decompressor.eof` to
see whether the stream ended, and `std.compress.Decompressor.unused_data` for bytes after it.

### Examples

```hd
use std.compress.{Decompressor, compress}

packed := compress("streamed".to_utf8(), .Zlib)
let mut decoder = Decompressor::new(.Zlib)
text := decoder.decompress(packed, 100).unwrap()
assert_equal(text, "streamed".to_utf8())
assert(decoder.eof())
```

### `Decompressor.new`

```hd
pub fn new(format: Format) -> Decompressor
```

Returns a decoder that has seen no input.

It decodes one stream: for gzip, one member.


### `Decompressor.decompress`

```hd
pub fn decompress(&mut self, input: List[u8], max: usize) -> Result[List[u8], CompressError]
```

Adds `input` and returns up to `max` decoded bytes.

Call again with `[]` while `needs_input()` is false, to collect more output.

#### Errors

Returns a `std.compress.CompressError` for invalid data; every later call returns it again.


### `Decompressor.needs_input`

```hd
pub fn needs_input(&self) -> bool
```

Tells whether all input so far is decoded and returned, so only more input gives more output.


### `Decompressor.eof`

```hd
pub fn eof(&self) -> bool
```

Tells whether the end of the stream was reached and its trailer checked.


### `Decompressor.unused_data`

```hd
pub fn unused_data(&self) -> List[u8]
```

Returns the input bytes after the end of the stream.


## `Compressor`

```hd
pub struct Compressor:
    # private fields omitted
```

An encoder fed in pieces.

`compress(input)` returns the compressed bytes it could finish, often none.
`std.compress.Compressor.flush` forces out everything owed so far, and `finish` ends the stream. It
suits data produced over time.

### Examples

```hd
use std.compress.{Compressor, decompress}

let mut encoder = Compressor::new(.Gzip)
let mut out = encoder.compress("part one, ".to_utf8())
out.extend(encoder.compress("part two".to_utf8()))
out.extend(encoder.finish())
assert_equal(decompress(out, .Gzip, 100).unwrap(), "part one, part two".to_utf8())
```

### `Compressor.new`

```hd
pub fn new(format: Format, level: Level = Level::default()) -> Compressor
```

Returns an encoder that has seen no input.


### `Compressor.compress`

```hd
pub fn compress(&mut self, input: List[u8]) -> List[u8]
```

Adds `input` and returns the compressed bytes ready so far, often none.


### `Compressor.flush`

```hd
pub fn flush(&mut self) -> List[u8]
```

Returns every byte owed for the input so far, ending on a byte boundary, so a reader can decode it all now.

Flushing often lowers the compression ratio.


### `Compressor.finish`

```hd
pub fn finish(&mut self) -> List[u8]
```

Ends the stream: the last block, then the zlib or gzip trailer.

#### Panics

Panics when called again after the stream ended.


## `Encoder`

```hd
pub struct Encoder[W < Write]:
    # private fields omitted
```

A `std.io.Write` sink that compresses into `inner`.

Call `std.compress.Encoder.finish` to end the stream and get `inner` back. If it is dropped
unfinished, the stream is truncated and every decoder rejects it.

### Examples

```hd
use std.compress.{Decoder, Encoder}
use std.io.{Cursor, Read, Write}

fn roundtrip!() -> void:
    let mut encoder = Encoder::new(Cursor::new([]), .Gzip)
    encoder.write!("squeeze me".to_utf8()).unwrap()
    packed := encoder.finish!().unwrap().into_inner()
    let mut decoder = Decoder::new(Cursor::new(packed), .Gzip)
    text := decoder.read_to_end!().unwrap()
    assert_equal(text, "squeeze me".to_utf8())

roundtrip!()
```

### `Encoder.new`

```hd
pub fn new(inner: W, format: Format, level: Level = Level::default()) -> Encoder[W]
```

Returns a sink that writes `format` data at `level` into `inner`.


### `Encoder.finish`

```hd
pub fn finish!(self) -> Result[W, IoError]
```

Writes the end of the stream, flushes `inner`, and returns it.

#### Errors

Returns the `std.io.IoError` if `inner` fails.


- `impl Write for Encoder[W]`

## `Decoder`

```hd
pub struct Decoder[R < Read]:
    # private fields omitted
```

A `std.io.Read` source that decompresses what `inner` holds.

A decode failure is a read error, `IoError.InvalidData`. Use it to read a
`.gz` file or response body as a stream, without holding it all in memory.


### `Decoder.new`

```hd
pub fn new(inner: R, format: Format) -> Decoder[R]
```

Returns a source of the bytes `inner` holds in `format`.


### `Decoder.into_inner`

```hd
pub fn into_inner(self) -> R
```

Returns `inner`; input the decoder read ahead is dropped.


- `impl Read for Decoder[R]`

## `Format`

```hd
pub enum Format:
    Deflate
    Zlib
    Gzip
```

The container around DEFLATE data: `Deflate` (raw), `Zlib` or `Gzip`.

Use `Gzip` for `.gz` files and HTTP `gzip`, `Zlib` for PNG, git objects and
HTTP `deflate`, and `Deflate` for zip entries and WebSocket compression.
Decoding `Gzip` reads every member of a concatenated file.


- `impl Debug for Format` (derived)
- `impl Eq for Format` (derived)

## `CompressError`

```hd
@error
pub enum CompressError:
    @error("invalid ${format} header")
    InvalidHeader(format: string)
    @error("corrupt compressed data at byte $offset")
    Corrupt(offset: u64)
    @error("checksum mismatch")
    ChecksumMismatch
    @error("compressed data ends early")
    UnexpectedEnd
    @error("decompressed data exceeds $limit bytes")
    TooLarge(limit: usize)
    @error("$error")
    Io(@from error: IoError)
```

Why compressed data could not be decoded.

`InvalidHeader` and `Corrupt` mean the data is not valid for the format.
`ChecksumMismatch` means it decoded but a checksum failed. `UnexpectedEnd`
means the input stopped early. `TooLarge` means the output passed the limit
you gave.

### Examples

```hd
use std.compress.{CompressError, decompress}

assert(decompress([1u8, 2, 3], .Zlib, 100).is_err())
assert_equal(decompress([], .Gzip, 100), .Err(CompressError.UnexpectedEnd))
```

- `impl Display for CompressError`
- `impl Error for CompressError`
- `impl From[IoError] for CompressError`
- `impl Debug for CompressError` (derived)
- `impl Eq for CompressError` (derived)

## `compress`

```hd
pub fn compress(bytes: List[u8], format: Format, level: Level = Level::default()) -> List[u8]
```

Returns `bytes` compressed in `format` at `level`.

The exact output may differ between toolchain versions; what is fixed is
that `std.compress.decompress` of it gives `bytes` back. Use `std.compress.Compressor` to compress in
pieces.

### Examples

```hd
use std.compress.{Level, compress, decompress}

text := "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_utf8()
small := compress(text.clone(), .Zlib, Level::best())
assert(small.len() < text.len())
assert_equal(decompress(small, .Zlib, 100).unwrap(), text)
```

## `decompress`

```hd
pub fn decompress(
    bytes: List[u8],
    format: Format,
    max_size: usize,
) -> Result[List[u8], CompressError]
```

Returns the bytes decoded from `format` data, refusing to produce more than
`max_size`.

The limit protects against decompression bombs: a few bytes can expand to
gigabytes. Pass the largest size you will accept. Input after the end of the
stream is an error, except more gzip members.

### Errors

Returns a `std.compress.CompressError` for invalid or truncated data, a failed checksum,
or output past `max_size` (`TooLarge`).

### Examples

```hd
use std.compress.{CompressError, compress, decompress}

packed := compress("abcdefghij".to_utf8(), .Gzip)
assert_equal(decompress(packed.clone(), .Gzip, 100).unwrap(), "abcdefghij".to_utf8())
assert_equal(decompress(packed, .Gzip, 5), .Err(CompressError.TooLarge(5)))
```
