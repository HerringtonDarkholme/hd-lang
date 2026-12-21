# Module `std.compress`

Compression and decompression of DEFLATE data, as raw DEFLATE, zlib or gzip.

`compress(bytes, format)` and `decompress(bytes, format, max_size)` work on
whole buffers. The format picks the wrapper: `.Gzip` for `.gz` files and
HTTP `gzip`, `.Zlib` for PNG and git, and `.Deflate` for raw data such as
zip entries. [`decompress`] takes a size limit, so a small hostile input
cannot expand to fill memory. For data that arrives in pieces, [`Compressor`]
and [`Decompressor`] take and return chunks. [`Encoder`] and [`Decoder`] plug the
same into [`Write`] and [`Read`]. A larger [`Level`] gives smaller output and
takes longer.

Most programs need [`compress`] and `decompress`. Always pass a limit you can
afford to `decompress`.

## Examples

```hd
use std.compress.{compress, decompress}

text := "hello hello hello hello".to_utf8()
packed := compress(text.clone(), .Gzip)
assert_equal(decompress(packed, .Gzip, 1000).unwrap(), text)
```

<a id="Level"></a>
## `Level`

```hd
pub struct Level:
    # private fields omitted
```

How hard the encoder looks for matches, from 0 to 9.

0 stores without compressing, 1 is fastest, 9 gives the smallest output. The
default is 6, as in zlib, Go and Python. The level changes only speed and
size, never what [`decompress`] returns.

### Examples

```hd
use std.compress.Level

assert_equal(Level::new(9).value(), 9)
assert_equal(Level::fast().value(), 1)
assert_equal(Level::best().value(), 9)
```

`impl Level`

<h3 id="Level.new"><code>pub fn new(value: u8) -&gt; Level</code></h3>

Returns the level `value`, from 0 to 9.

#### Panics

Panics when `value` is more than 9.


<h3 id="Level.fast"><code>pub fn fast() -&gt; Level</code></h3>

Returns level 1, the fastest.


<h3 id="Level.best"><code>pub fn best() -&gt; Level</code></h3>

Returns level 9, the smallest output.


<h3 id="Level.value"><code>pub fn value(&amp;self) -&gt; u8</code></h3>

Returns the level's number.


<a id="Decompressor"></a>
## `Decompressor`

```hd
pub struct Decompressor:
    # private fields omitted
```

A decoder fed in pieces.

Give it input as it arrives with `decompress(input, max)`; it returns up to
`max` bytes and keeps input it has not used. Nothing waits. Check [`Decompressor.eof`] to
see whether the stream ended, and [`Decompressor.unused_data`] for bytes after it.

### Examples

```hd
use std.compress.{Decompressor, compress}

packed := compress("streamed".to_utf8(), .Zlib)
let mut decoder = Decompressor::new(.Zlib)
text := decoder.decompress(packed, 100).unwrap()
assert_equal(text, "streamed".to_utf8())
assert(decoder.eof())
```

`impl Decompressor`

<h3 id="Decompressor.new"><code>pub fn new(format: Format) -&gt; Decompressor</code></h3>

Returns a decoder that has seen no input.

It decodes one stream: for gzip, one member.


<h3 id="Decompressor.decompress"><code>pub fn decompress(&amp;mut self, input: List[u8], max: usize) -&gt; Result[List[u8], CompressError]</code></h3>

Adds `input` and returns up to `max` decoded bytes.

Call again with `[]` while `needs_input()` is false, to collect more output.

#### Errors

Returns a [`CompressError`] for invalid data; every later call returns it again.


<h3 id="Decompressor.needs_input"><code>pub fn needs_input(&amp;self) -&gt; bool</code></h3>

Tells whether all input so far is decoded and returned, so only more input gives more output.


<h3 id="Decompressor.eof"><code>pub fn eof(&amp;self) -&gt; bool</code></h3>

Tells whether the end of the stream was reached and its trailer checked.


<h3 id="Decompressor.unused_data"><code>pub fn unused_data(&amp;self) -&gt; List[u8]</code></h3>

Returns the input bytes after the end of the stream.


<a id="Compressor"></a>
## `Compressor`

```hd
pub struct Compressor:
    # private fields omitted
```

An encoder fed in pieces.

`compress(input)` returns the compressed bytes it could finish, often none.
[`Compressor.flush`] forces out everything owed so far, and `finish` ends the stream. It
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

`impl Compressor`

<h3 id="Compressor.new"><code>pub fn new(format: Format, level: Level = Level::default()) -&gt; Compressor</code></h3>

Returns an encoder that has seen no input.


<h3 id="Compressor.compress"><code>pub fn compress(&amp;mut self, input: List[u8]) -&gt; List[u8]</code></h3>

Adds `input` and returns the compressed bytes ready so far, often none.


<h3 id="Compressor.flush"><code>pub fn flush(&amp;mut self) -&gt; List[u8]</code></h3>

Returns every byte owed for the input so far, ending on a byte boundary, so a reader can decode it all now.

Flushing often lowers the compression ratio.


<h3 id="Compressor.finish"><code>pub fn finish(&amp;mut self) -&gt; List[u8]</code></h3>

Ends the stream: the last block, then the zlib or gzip trailer.

#### Panics

Panics when called again after the stream ended.


<a id="Encoder"></a>
## `Encoder`

```hd
pub struct Encoder[W < Write]:
    # private fields omitted
```

A [`Write`] sink that compresses into `inner`.

Call [`Encoder.finish`] to end the stream and get `inner` back. If it is dropped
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

`impl[W < Write] Encoder[W]`

<h3 id="Encoder.new"><code>pub fn new(inner: W, format: Format, level: Level = Level::default()) -&gt; Encoder[W]</code></h3>

Returns a sink that writes `format` data at `level` into `inner`.


<h3 id="Encoder.finish"><code>pub fn finish!(self) -&gt; Result[W, IoError]</code></h3>

Writes the end of the stream, flushes `inner`, and returns it.

#### Errors

Returns the [`IoError`] if `inner` fails.


<a id="Decoder"></a>
## `Decoder`

```hd
pub struct Decoder[R < Read]:
    # private fields omitted
```

A [`Read`] source that decompresses what `inner` holds.

A decode failure is a read error, `IoError.InvalidData`. Use it to read a
`.gz` file or response body as a stream, without holding it all in memory.


`impl[R < Read] Decoder[R]`

<h3 id="Decoder.new"><code>pub fn new(inner: R, format: Format) -&gt; Decoder[R]</code></h3>

Returns a source of the bytes `inner` holds in `format`.


<h3 id="Decoder.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

Returns `inner`; input the decoder read ahead is dropped.


<a id="Format"></a>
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


<a id="CompressError"></a>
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

<a id="compress"></a>
## `compress`

```hd
pub fn compress(bytes: List[u8], format: Format, level: Level = Level::default()) -> List[u8]
```

Returns `bytes` compressed in `format` at `level`.

The exact output may differ between toolchain versions; what is fixed is
that [`decompress`] of it gives `bytes` back. Use [`Compressor`] to compress in
pieces.

### Examples

```hd
use std.compress.{Level, compress, decompress}

text := "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_utf8()
small := compress(text.clone(), .Zlib, Level::best())
assert(small.len() < text.len())
assert_equal(decompress(small, .Zlib, 100).unwrap(), text)
```

<a id="decompress"></a>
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

Returns a [`CompressError`] for invalid or truncated data, a failed checksum,
or output past `max_size` (`TooLarge`).

### Examples

```hd
use std.compress.{CompressError, compress, decompress}

packed := compress("abcdefghij".to_utf8(), .Gzip)
assert_equal(decompress(packed.clone(), .Gzip, 100).unwrap(), "abcdefghij".to_utf8())
assert_equal(decompress(packed, .Gzip, 5), .Err(CompressError.TooLarge(5)))
```

Reference: [std.compress](https://herringtondarkholme.github.io/hd-lang/std/compress.html)
