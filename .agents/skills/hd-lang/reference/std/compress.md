# Module `std.compress`

DEFLATE data, raw or in its zlib or gzip container: whole buffers or streamed.

## Structs

- [`Level`](#Level): How hard the encoder looks for matches: 0 stores, 1 is fastest, 9 is smallest.
- [`Decompressor`](#Decompressor): A DEFLATE decoder fed in pieces.
- [`Compressor`](#Compressor): A DEFLATE encoder fed in pieces.
- [`Encoder`](#Encoder): A `Write` sink that compresses into `inner`.
- [`Decoder`](#Decoder): A `Read` source that decompresses `inner`.

## Enums

- [`Format`](#Format): The container around the DEFLATE data: none, zlib (RFC 1950) or gzip (RFC 1952).
- [`CompressError`](#CompressError): Why compressed data could not be decoded.

## Functions

- [`compress`](#compress): `bytes` compressed in `format` at `level`.
- [`decompress`](#decompress): `bytes` decompressed from `format`; `.Err(.TooLarge(max_size))` once the output would pass `max_size` bytes.

<a id="Format"></a>
## `Format`

```hd
pub enum Format:
    Deflate
    Zlib
    Gzip
```

The container around the DEFLATE data: none, zlib (RFC 1950) or gzip (RFC 1952).
See [std-compress.format](spec/std/compress.md#r-std-compress.format).

<a id="Level"></a>
## `Level`

```hd
pub struct Level:
    # private fields omitted
```

How hard the encoder looks for matches: 0 stores, 1 is fastest, 9 is smallest. The default is 6, as in zlib, Go and Python.
See [std-compress.level](spec/std/compress.md#r-std-compress.level).

<a id="Level.new"></a>
### `Level.new`

```hd
pub fn new(value: u8) -> Level
```

The level `value`, from 0 to 9. A larger value panics, as an index past the end does.
See [std-compress.level](spec/std/compress.md#r-std-compress.level).

<a id="Level.fast"></a>
### `Level.fast`

```hd
pub fn fast() -> Level
```

Level 1: Go's `BestSpeed`.
See [std-compress.level](spec/std/compress.md#r-std-compress.level).

<a id="Level.best"></a>
### `Level.best`

```hd
pub fn best() -> Level
```

Level 9: Go's `BestCompression`.
See [std-compress.level](spec/std/compress.md#r-std-compress.level).

<a id="Level.value"></a>
### `Level.value`

```hd
pub fn value(&self) -> u8
```

The level's number.
See [std-compress.level](spec/std/compress.md#r-std-compress.level).

<a id="CompressError"></a>
## `CompressError`

```hd
pub enum CompressError:
    InvalidHeader(format: string)
    Corrupt(offset: u64)
    ChecksumMismatch
    UnexpectedEnd
    TooLarge(limit: usize)
    Io(@from error: IoError)
```

Why compressed data could not be decoded.
See [std-compress.error](spec/std/compress.md#r-std-compress.error).

<a id="compress"></a>
## `compress`

```hd
pub fn compress(bytes: List[u8], format: Format, level: Level = Level::default()) -> List[u8]
```

`bytes` compressed in `format` at `level`. The output is not fixed: only `decompress` of it giving `bytes` back is.
See [std-compress.compress](spec/std/compress.md#r-std-compress.compress).

<a id="decompress"></a>
## `decompress`

```hd
pub fn decompress(
    bytes: List[u8],
    format: Format,
    max_size: usize,
) -> Result[List[u8], CompressError]
```

`bytes` decompressed from `format`; `.Err(.TooLarge(max_size))` once the output would pass `max_size` bytes. Input after the end of the stream is an error, except more gzip members.
See [std-compress.decompress](spec/std/compress.md#r-std-compress.decompress).

<a id="Decompressor"></a>
## `Decompressor`

```hd
pub struct Decompressor:
    # private fields omitted
```

A DEFLATE decoder fed in pieces. It keeps input it has not used yet, and returns at most `max` bytes per call; nothing waits.
See [std-compress.decompressor](spec/std/compress.md#r-std-compress.decompressor).

<a id="Decompressor.new"></a>
### `Decompressor.new`

```hd
pub fn new(format: Format) -> Decompressor
```

A decoder that has seen no input. It decodes one stream: one gzip member.
See [std-compress.decompressor.new](spec/std/compress.md#r-std-compress.decompressor.new).

<a id="Decompressor.decompress"></a>
### `Decompressor.decompress`

```hd
pub fn decompress(&mut self, input: List[u8], max: usize) -> Result[List[u8], CompressError]
```

Adds `input` and returns up to `max` decoded bytes. Call again with `[]` while `needs_input()` is false.
See [std-compress.decompressor.decompress](spec/std/compress.md#r-std-compress.decompressor.decompress).

<a id="Decompressor.needs_input"></a>
### `Decompressor.needs_input`

```hd
pub fn needs_input(&self) -> bool
```

Whether every byte given so far is decoded and returned, so only more input gives more output.
See [std-compress.decompressor.needs-input](spec/std/compress.md#r-std-compress.decompressor.needs-input).

<a id="Decompressor.eof"></a>
### `Decompressor.eof`

```hd
pub fn eof(&self) -> bool
```

Whether the end of the stream, its trailer checked, was reached.
See [std-compress.decompressor.eof](spec/std/compress.md#r-std-compress.decompressor.eof).

<a id="Decompressor.unused_data"></a>
### `Decompressor.unused_data`

```hd
pub fn unused_data(&self) -> List[u8]
```

The input bytes after the end of the stream.
See [std-compress.decompressor.unused-data](spec/std/compress.md#r-std-compress.decompressor.unused-data).

<a id="Compressor"></a>
## `Compressor`

```hd
pub struct Compressor:
    # private fields omitted
```

A DEFLATE encoder fed in pieces. Each call returns the compressed bytes it could finish; nothing waits.
See [std-compress.compressor](spec/std/compress.md#r-std-compress.compressor).

<a id="Compressor.new"></a>
### `Compressor.new`

```hd
pub fn new(format: Format, level: Level = Level::default()) -> Compressor
```

An encoder that has seen no input.
See [std-compress.compressor](spec/std/compress.md#r-std-compress.compressor).

<a id="Compressor.compress"></a>
### `Compressor.compress`

```hd
pub fn compress(&mut self, input: List[u8]) -> List[u8]
```

Adds `input` and returns the compressed bytes ready so far, often none.
See [std-compress.compressor.compress](spec/std/compress.md#r-std-compress.compressor.compress).

<a id="Compressor.flush"></a>
### `Compressor.flush`

```hd
pub fn flush(&mut self) -> List[u8]
```

Returns every byte owed for the input so far, ending on a byte boundary (zlib's `Z_SYNC_FLUSH`), so the reader can decode all of it now.
See [std-compress.compressor.flush](spec/std/compress.md#r-std-compress.compressor.flush).

<a id="Compressor.finish"></a>
### `Compressor.finish`

```hd
pub fn finish(&mut self) -> List[u8]
```

Ends the stream: the last block, then the zlib or gzip trailer. A later call panics.
See [std-compress.compressor.finish](spec/std/compress.md#r-std-compress.compressor.finish).

<a id="Encoder"></a>
## `Encoder`

```hd
pub struct Encoder[W < Write]:
    # private fields omitted
```

A `Write` sink that compresses into `inner`. `finish!` ends the stream and returns `inner`; dropped unfinished, the stream is truncated and every decoder rejects it.
See [std-compress.encoder](spec/std/compress.md#r-std-compress.encoder).

<a id="Encoder.new"></a>
### `Encoder.new`

```hd
pub fn new(inner: W, format: Format, level: Level = Level::default()) -> Encoder[W]
```

A sink that writes `format` data at `level` into `inner`.
See [std-compress.encoder](spec/std/compress.md#r-std-compress.encoder).

<a id="Encoder.finish"></a>
### `Encoder.finish`

```hd
pub fn finish!(self) -> Result[W, IoError]
```

Writes the end of the stream, flushes `inner`, and returns it.
See [std-compress.encoder.finish](spec/std/compress.md#r-std-compress.encoder.finish).

<a id="Decoder"></a>
## `Decoder`

```hd
pub struct Decoder[R < Read]:
    # private fields omitted
```

A `Read` source that decompresses `inner`. A decode failure is a read error, `IoError.InvalidData`.
See [std-compress.decoder](spec/std/compress.md#r-std-compress.decoder).

<a id="Decoder.new"></a>
### `Decoder.new`

```hd
pub fn new(inner: R, format: Format) -> Decoder[R]
```

A source of the bytes `inner` holds in `format`.
See [std-compress.decoder](spec/std/compress.md#r-std-compress.decoder).

<a id="Decoder.into_inner"></a>
### `Decoder.into_inner`

```hd
pub fn into_inner(self) -> R
```

Returns `inner`; input the decoder read ahead is dropped.
See [std-compress.decoder](spec/std/compress.md#r-std-compress.decoder).

Reference: [std.compress](spec/std/compress.md)
