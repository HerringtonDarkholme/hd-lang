# Compress

Status: standard library specification draft.

This chapter defines `std.compress`, which `lib/std` writes in ordinary hd
over the language tier:

- `Format`, the container around DEFLATE data;
- `CompressError`, why data could not be decoded;
- `decompress`, which decodes a whole buffer under the caller's size bound;
- `Decompressor`, the same decoder fed in pieces.

Both are pure: no requirement, no `!`, and no capability. The data is
DEFLATE as [RFC 1951](https://www.rfc-editor.org/rfc/rfc1951) defines it.

```text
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

1. r[std-compress.import] `std.compress` declares `Format`, `CompressError`, `decompress` and `Decompressor`. None is a prelude name; code imports them, as in `use std.compress.decompress`.
2. r[std-compress.format] `Format` is an enum with the variant `Deflate`: raw DEFLATE data, with no header and no checksum, as zip entries and WebSocket's permessage-deflate carry it.
3. r[std-compress.error] `CompressError` is an `@error` enum with the variants `Corrupt(offset: u64)`, `UnexpectedEnd` and `TooLarge(limit: usize)`, whose messages are `corrupt compressed data at byte {offset}`, `compressed data ends early` and `decompressed data exceeds {limit} bytes`.

## Decompress

1. r[std-compress.decompress] `decompress(bytes: List[u8], format: Format, max_size: usize) -> Result[List[u8], CompressError]` returns the bytes that the one stream in `bytes` encodes.
2. r[std-compress.decompress.bound] When the stream encodes more than `max_size` bytes, `decompress` returns `.Err(.TooLarge(max_size))`. It decodes at most `max_size + 1` bytes first, so its time and memory follow the bound, not the stream's claim.
3. r[std-compress.decompress.end] When `bytes` ends before the stream's final block ends, `decompress` returns `.Err(.UnexpectedEnd)`. When bytes follow the end of the stream, it returns `.Err(.Corrupt(offset))` with the offset of the first of them.
4. r[std-compress.decompress.corrupt] Data that breaks a rule of RFC 1951 is `.Err(.Corrupt(offset))`, where `offset` is the number of input bytes the decoder had read. These are corrupt: block type 3; a stored block whose length and its complement disagree; more than 286 literal or 30 distance codes; an over-subscribed or incomplete code; a repeat with no previous length, or past the last length; a code the block does not define; a distance past the start of the output.
5. r[std-compress.decompress.degenerate] As in zlib and Go, a code with one symbol of length 1 is complete. A distance code with no symbols is valid until a match uses it.
6. r[std-compress.inflate.codes] Literal, length and distance codes are decoded by table lookup, whose tables the decoder builds once per block. A match's bytes are copied inside the decoder's window, and a match that does not overlap its source is one `memory.copy`.
7. r[std-compress.decompress.cost] `decompress` takes time linear in its input and output. It holds one copy of the input, a 96 KiB window, and the output.

## Decompressor

`Decompressor` decodes one stream fed in pieces, as Python's
`zlib.decompressobj` does. Each call returns at most the bytes the caller
asks for and keeps the rest of its input.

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

See also: [Hash](hash.md#checksums), [IO](io.md).
