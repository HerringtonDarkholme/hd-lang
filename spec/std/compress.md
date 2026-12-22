# Compress

Status: standard library specification draft.

This chapter defines `std.compress`, which `lib/std` writes in ordinary hd
over the language tier:

- `Format`, the container around DEFLATE data, and `Level`, how hard the
  encoder works;
- `CompressError`, why data could not be decoded;
- `compress` and `decompress`, which take whole buffers, `decompress`
  under the caller's size bound;
- `Compressor` and `Decompressor`, the same encoder and decoder fed in
  pieces;
- `Encoder` and `Decoder`, the same machines behind `std.io.Write` and
  `std.io.Read`.

All but the streams are pure: no requirement, no `!`, and no
capability. The data is DEFLATE as
[RFC 1951](https://www.rfc-editor.org/rfc/rfc1951) defines it, raw or in
the zlib ([RFC 1950](https://www.rfc-editor.org/rfc/rfc1950)) or gzip
([RFC 1952](https://www.rfc-editor.org/rfc/rfc1952)) container.

```text complete std/compress/decompress/decompress-in-pieces.hd
use std.compress.{CompressError, Decompressor, decompress}

fn body_of(stream: List[u8]) -> Result[List[u8], CompressError]:
    decompress(stream, .Deflate, 64 * 1024 * 1024)

fn in_pieces(stream: List[u8], piece: usize) -> Result[List[u8], CompressError]:
    let mut decoder = Decompressor::new(.Deflate)
    let mut out: List[u8] = []
    let at: usize = 0
    while !decoder.eof():
        let input: List[u8] = []
        if decoder.needs_input():
            if at == stream.len():
                return .Err(.UnexpectedEnd)
            end := if at + piece < stream.len(): at + piece else: stream.len()
            input = stream.slice(at, end)
            at = end
        out.extend(decoder.decompress(input, 65536)?)
    .Ok(out)
```

1. r[std-compress.import] `std.compress` declares `Format`, `Level`, `CompressError`, `compress`, `decompress`, `Compressor`, `Decompressor`, `Encoder` and `Decoder`. None is a prelude name; code imports them, as in `use std.compress.decompress`.
2. r[std-compress.format] `Format` is an enum with `Debug` and `Eq` and the variants `Deflate`, `Zlib` and `Gzip`. `Deflate` is raw DEFLATE data, with no header and no checksum, as zip entries and WebSocket's permessage-deflate carry it. `Zlib` and `Gzip` wrap it as [Containers](#containers) states.
3. r[std-compress.error] `CompressError` is an `@error` enum with the variants `InvalidHeader(format: string)`, `Corrupt(offset: u64)`, `ChecksumMismatch`, `UnexpectedEnd`, `TooLarge(limit: usize)` and `Io(error: IoError)`, which converts from `IoError`. Their messages are `invalid {format} header`, `corrupt compressed data at byte {offset}`, `checksum mismatch`, `compressed data ends early`, `decompressed data exceeds {limit} bytes`, and the `IoError`'s.

## Compress

```text complete std/compress/compress/round-trips-at-every-level.hd
use std.compress.{Compressor, Level, compress}

fn packed(text: List[u8]) -> List[u8]:
    compress(text, .Deflate, Level::fast())

fn messages(parts: List[List[u8]]) -> List[List[u8]]:
    let mut encoder = Compressor::new(.Deflate)
    let mut out: List[List[u8]] = []
    for part in parts:
        let mut bytes = encoder.compress(part)
        bytes.extend(encoder.flush())
        out.push(bytes)
    out
```

1. r[std-compress.level] `Level` is a struct with a private `u8` field and `Debug` and `Eq`. `Level::new(value: u8) -> Level` returns level `value` for 0 to 9, and panics for a larger value. Panic: `explicit-panic`. `Level::fast()` is level 1, `Level::best()` level 9, `Level::default()` level 6, and `value(&self) -> u8` the level's number.
2. r[std-compress.compress] `compress(bytes: List[u8], format: Format, level: Level = Level::default()) -> List[u8]` returns one DEFLATE stream that encodes `bytes`.
3. r[std-compress.compress.round-trip] For every `bytes` and `level`, `decompress(compress(bytes, .Deflate, level), .Deflate, bytes.len())` returns `.Ok(bytes)`. The bytes of the stream are not part of the contract: a later toolchain may encode the same input differently.
4. r[std-compress.compress.levels] Level 0 writes stored blocks only. Levels 1 to 9 find repeated strings at most 32,768 bytes back, and a higher level may search longer for a longer match. Each block is a stored, fixed-code or dynamic-code block, whichever is shortest.
5. r[std-compress.compress.complete-codes] Every Huffman code that a dynamic-code block declares is complete and has at least two symbols of nonzero length, as zlib's encoder writes. When a block uses fewer than two distance or literal-length symbols, unused symbols fill the code. A block with no match still declares two distance codes.
6. r[std-compress.compress.cost] `compress` takes time linear in its input for each level. It holds a 96 KiB window, the match tables and the output.
7. r[std-compress.compressor] `Compressor` is a struct with private fields. It is not `Copy`. `Compressor::new(format: Format, level: Level = Level::default()) -> Compressor` returns an encoder that has seen no input.
8. r[std-compress.compressor.compress] `compress(&mut self, input: List[u8]) -> List[u8]` adds `input` and returns the stream bytes that are ready, often none.
9. r[std-compress.compressor.flush] `flush(&mut self) -> List[u8]` returns every stream byte owed for the input so far, ending with an empty stored block on a byte boundary, zlib's `Z_SYNC_FLUSH`. A decoder given every byte returned so far decodes all the input so far.
10. r[std-compress.compressor.finish] `finish(&mut self) -> List[u8]` ends the stream with its final block and returns the last bytes. A call of `compress`, `flush` or `finish` after `finish` panics. Panic: `explicit-panic`.
11. r[std-compress.compressor.pieces] The bytes all calls return, in order, form one stream that decodes to all the input in order, however the input is split.

> **Why.** The encoder follows Go and zlib. Level 1 is Go's
> `fastEncL1`, one hash table with no chains. Levels 2 to 9 follow hash
> chains with zlib's per-level limits. From level 7 a longer match must
> also save more bits, as in Go's `deflate.go`.

## Decompress

```hd complete
use std.compress.{compress, decompress}

fn limit_output() -> bool:
    packed := compress("hello".to_utf8(), .Gzip)
    decompress(packed, .Gzip, 4).is_err()  # Five bytes exceed the limit
```

1. r[std-compress.decompress] `decompress(bytes: List[u8], format: Format, max_size: usize) -> Result[List[u8], CompressError]` returns the bytes that the one stream in `bytes` encodes.
2. r[std-compress.decompress.bound] When the stream encodes more than `max_size` bytes, `decompress` returns `.Err(.TooLarge(max_size))`. It decodes at most `max_size + 1` bytes first, so its time and memory follow the bound, not the stream's claim.
3. r[std-compress.decompress.end] If `bytes` ends before the stream or its trailer is complete, `decompress` returns `.Err(.UnexpectedEnd)`. Bytes following a raw or zlib stream give `.Err(.Corrupt(offset))` at the first extra byte. Bytes following a gzip member start the next member.
4. r[std-compress.decompress.corrupt] Data that breaks a rule of RFC 1951 is `.Err(.Corrupt(offset))`, where `offset` is the number of input bytes the decoder had read. These are corrupt:
   - Block type 3.
   - A stored block whose length and its complement disagree.
   - More than 286 literal or 30 distance codes.
   - An over-subscribed or incomplete code.
   - A repeat with no previous length, or past the last length.
   - A code the block does not define.
   - A distance past the start of the output.
5. r[std-compress.decompress.degenerate] As in zlib and Go, a code with one symbol of length 1 is complete. A distance code with no symbols is valid until a match uses it.
6. r[std-compress.inflate.codes] Literal, length and distance codes are decoded by table lookup, whose tables the decoder builds once per block. A match's bytes are copied inside the decoder's window, and a match that does not overlap its source is one `memory.copy`.
7. r[std-compress.decompress.cost] `decompress` takes time linear in its input and output. It holds one copy of the input, a 96 KiB window, and the output.

## Containers

```hd complete
use std.compress.compress

fn zlib_header() -> u8:
    compress([], .Zlib)[0]  # 0x78
```

1. r[std-compress.zlib] A `Zlib` stream starts with a two-byte header followed by DEFLATE data. It ends with the Adler-32 of the uncompressed bytes, most significant byte first. The encoder writes `0x78` followed by a flag byte. Its level hint is 0 for levels 0–1, 1 for 2–5, 2 for 6 and 3 for 7–9.
2. r[std-compress.gzip] A `Gzip` member begins with a header of at least 10 bytes and the DEFLATE data. The uncompressed bytes' CRC-32 and count modulo 2³² follow, each least significant byte first. The encoder writes time 0, no name and OS 255. Extra flags are 2 for level 9, 4 for level 1 and 0 otherwise. The decoder skips the optional extra field, name and comment.
3. r[std-compress.gzip.members] `decompress` of `Gzip` data decodes every member in order, as `gzip -d` does, and `max_size` bounds them together. A `Decompressor` decodes one member and keeps the bytes after it as `unused_data`.
4. r[std-compress.header.invalid] A zlib header requires method 8, a window of at most 32 KiB, no preset dictionary and a valid check. Violations give `.Err(.InvalidHeader("zlib"))`. A gzip header must start with `1f 8b 08`, clear reserved flags and match any header CRC. Violations give `.Err(.InvalidHeader("gzip"))`. As in Go, zero padding after the last member gives the same gzip error.
5. r[std-compress.checksum] A trailer whose checksum or size differs from the decoded bytes is `.Err(.ChecksumMismatch)`.

## Decompressor

`Decompressor` decodes one stream fed in pieces, as Python's
`zlib.decompressobj` does. Each call returns at most the bytes the caller
asks for and keeps the rest of its input.

```hd complete
use std.compress.{compress, Decompressor}

fn first_byte() -> List[u8]:
    let mut decoder = Decompressor::new(.Zlib)
    decoder.decompress(compress([1u8, 2u8], .Zlib), 1).unwrap()
```

1. r[std-compress.decompressor] `Decompressor` is a struct with private fields. It is not `Copy`.
2. r[std-compress.decompressor.new] `Decompressor::new(format: Format) -> Decompressor` returns a decoder that has seen no input.
3. r[std-compress.decompressor.decompress] `decompress(&mut self, input: List[u8], max: usize) -> Result[List[u8], CompressError]` adds `input` after the input the decoder has kept, decodes, and returns at most `max` decoded bytes in stream order. Corrupt data returns `.Err(.Corrupt(offset))`, and so does every later call.
4. r[std-compress.decompressor.pieces] How the input is split across calls, and the `max` of each call, do not change the bytes the calls return together. A call that stops inside a symbol or a block header resumes there when more input comes.
5. r[std-compress.decompressor.needs-input] `needs_input(&self) -> bool` is true when every decoded byte has been returned and the decoder can decode no more without more input, or the stream has ended.
6. r[std-compress.decompressor.eof] `eof(&self) -> bool` is true once the stream's final block has ended.
7. r[std-compress.decompressor.unused-data] `unused_data(&self) -> List[u8]` returns the input bytes after the end of the stream, and an empty list before the end.
8. r[std-compress.decompressor.memory] Between calls the decoder holds the input it has not read, the 96 KiB window and its tables, whatever the stream's length. A caller that adds input only when `needs_input()` is true decodes any stream in that memory.

> **Why.** The bound on `decompress` is required: a 1 MiB DEFLATE stream
> can claim a gigabyte, and only the caller knows how much it expects. A
> stream that the caller decodes in pieces needs no bound, since its
> memory stays the same however long it runs.

## Streams

`Encoder` and `Decoder` wait only because their sink or source does.
Memory is the window and one chunk, whatever the stream's length.

```text complete std/compress/streams/encoder-and-decoder.hd
use std.compress.{Decoder, Encoder}
use std.io.{Cursor, IoError, Write, read_to_end}

fn round_trip!(data: List[u8]) -> Result[List[u8], IoError]:
    let mut encoder = Encoder::new(Cursor::new([]), .Gzip)
    encoder.write!(data)?
    packed := encoder.finish!()?.into_inner()
    let mut decoder = Decoder::new(Cursor::new(packed), .Gzip)
    read_to_end!(&mut decoder)
```

1. r[std-compress.encoder] `Encoder[W < Write]` is a struct with private fields that implements `Write`. `Encoder::new(inner: W, format: Format, level: Level = Level::default()) -> Encoder[W]` returns a sink whose `write!` compresses into `inner`, writing the bytes a `Compressor` returns. A copy of an encoder writes the same stream.
2. r[std-compress.encoder.flush] `flush!` writes what `Compressor.flush` returns to `inner`, then flushes `inner`.
3. r[std-compress.encoder.finish] `finish!(self) -> Result[W, IoError]` writes the end of the stream, flushes `inner`, and returns it. An encoder dropped without `finish!` leaves a stream that every decoder rejects as cut.
4. r[std-compress.decoder] `Decoder[R < Read]` is a struct with private fields that implements `Read`. `Decoder::new(inner: R, format: Format) -> Decoder[R]` decodes `inner` in `format`, including every gzip member. `into_inner(self) -> R` returns `inner`. Each `read!` reads `inner` in chunks of at most 64 KiB and returns at most `max` bytes. It returns an empty list at end of stream.
5. r[std-compress.decoder.invalid-data] A `Decoder` reports decoding failures as `.Err(IoError.InvalidData(message))` with the `CompressError` message. Truncation gives `compressed data ends early`. Trailing bytes after a raw or zlib stream give `data after the end of the compressed stream`. An `IoError` from `inner` passes through unchanged.

See also: [Hash](hash.md#checksums), [IO](io.md).
