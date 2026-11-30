# Compression, Archives And Hashes, The hd Way

Status: proposal, 2026-11-30; domain: `std.compress`, `std.archive.tar`,
`std.archive.zip`, `std.crypto.md5`, `std.crypto.sha1`, `std.hash`, `std.io`
(stdlib tier); **accepted by the owner, 2026-11-30**, with every recommendation below. It answers #2474 tier 2, design 4, and checks
each module against the hd-way checklist of the
[2026-11-29T00:57 comment](https://github.com/HerringtonDarkholme/hd-lang/issues/2474).
Records under review: [spec/std/io.md](../../spec/std/io.md),
[spec/std/crypto.md](../../spec/std/crypto.md),
[spec/std/hash.md](../../spec/std/hash.md),
[spec/std/fs.md](../../spec/std/fs.md). Logging is out of scope (#2475).

## Owner Decisions

Owner, 2026-11-30: "Approve all", all seven [questions](#questions-for-the-owner) as recommended.

1. One `std.compress` module, with a `Format` value.
2. `decompress` and zip's `read!` require `max_size`, with no default.
3. A decode failure read through `Read` is a new `IoError.InvalidData(message)`.
4. Zip reads through a new `std.io.ReadAt`, which `fs.File` gains through `pread`.
5. Hashers implement `Write`, with no shared digest trait.
6. MD5 and SHA-1 live in `std.crypto`, marked not for security.
7. The spec does not fix the encoder's output bytes.

Implementation follows the [phases](#phases-each-about-one-to-two-hours-each-with-its-test) in Appendix E.

## The Proposal

- **DEFLATE in one module.** `std.compress` covers raw DEFLATE, zlib and
  gzip through one `Format` value. Each format has three layers over one
  state machine: whole buffers (`compress`, `decompress`), pieces
  (`Compressor`, `Decompressor`), and streams (`Encoder[W]`, `Decoder[R]`).
  The first two are pure and never wait. Only streams carry `!`, because
  their sink or source waits.
- **Archives.** `std.archive.tar` reads and writes a stream over `Read` and
  `Write`. `std.archive.zip` reads through a new `std.io.ReadAt` (Go's
  `io.ReaderAt`), so it reads one entry without reading the others.
- **Hashes.** `std.crypto.md5` and `std.crypto.sha1` take the shape of
  `sha256`. `std.hash` gains `crc32` and `adler32` as plain `u32` folds.
  Every hasher becomes a `std.io.Write` sink, as Go's `hash.Hash` is.
  Beside them: `sha256` and `sha512` exist already; Adler-32 comes with
  zlib as its trailer, and CRC-32 with gzip and zip. CRC-32C, xxHash and
  BLAKE3 stay out: no format in scope uses them.
- **Bombs.** No hidden cap. Whole-buffer decoding takes the caller's
  `max_size`. Streams hold one chunk and the 32 KiB window. Zip rejects
  overlapping entries and data that disagrees with its directory.

```text
use std.archive.tar
use std.compress.{Decoder, decompress}
use std.crypto.md5.Md5

# Pure: no `!`, no capability; the bound is the caller's.
fn body_of(response: List[u8]) -> Result[List[u8], CompressError]:
    decompress(response, .Gzip, 64 * 1024 * 1024)

# A stream: `!` because the file waits. Memory is one chunk and the window.
fn install!(tarball: Path, dest: Path) -> Result[void, TarError] $ FsRead + FsWrite:
    using! file = fs.open!(tarball)?
    let mut archive = tar.Archive::new(Decoder::new(file, .Gzip))
    archive.unpack!(dest)    # a `../` name stops it with .InsecurePath

# A hasher is a `Write` sink, so `copy!` streams a file into it.
fn md5sum!(file: *mut dyn File) -> Result[string, IoError]:
    hasher := Md5::new()
    let mut input = file
    _ := io.copy!(&mut input, hasher)?
    .Ok(hasher.finish().to_hex())
```

The full signatures and examples are the checked package
[std-compress/](std-compress/). Run `hd check --tests` and `hd fmt --check`
in that folder.

## Open Questions

Each is argued, with options and an example, in
[Questions For The Owner](#questions-for-the-owner) at the end.

1. One `std.compress` with a `Format` value, not Go's three packages.
   **Recommendation:** one module.
2. Bombs: `decompress` requires `max_size`, with no default.
   **Recommendation:** required.
3. A decode failure read through `Read` becomes a new
   `IoError.InvalidData(message)`, Rust's `ErrorKind::InvalidData`.
   **Recommendation:** add it.
4. Zip reads through `std.io.ReadAt`, which `fs.File` gains (`pread`).
   **Recommendation:** add it.
5. Hashers implement `Write`, with no shared digest trait.
   **Recommendation:** `Write` only.
6. MD5 and SHA-1 live in `std.crypto`, marked not for security.
   **Recommendation:** `std.crypto`.
7. The spec does not fix the encoder's output bytes, as Go does not.
   **Recommendation:** not fixed.

## Problems It Solves

| Program | Today | With the proposal |
| --- | --- | --- |
| An HTTP client gets `Content-Encoding: gzip` | no decoder; the port stops | `decompress(body, .Gzip, limit)` (`decode_body`) |
| An installer unpacks a `.tar.gz`, such as an npm `.tgz` | no tar, no gzip | `tar.Archive::new(Decoder::new(file, .Gzip)).unpack!(dest)` (`install!`) |
| A tool reads one part of a `.docx` or `.jar` | the whole zip must be parsed by hand | `zip.Archive::open!`, `by_name`, `read!` (`docx_content_types!`) |
| A sync tool checks an S3 ETag or a git blob id | MD5 and SHA-1 are absent (crypto.md "left out") | `md5(part) == etag`, `Sha1::new().update(...)` (`git_blob_id`) |

## How It Works

| Item | For | `!` | Capability |
| --- | --- | --- | --- |
| `compress`, `decompress` | whole buffers | no | none |
| `Compressor`, `Decompressor` | pieces the caller feeds: WebSocket, git packs | no | none |
| `Encoder[W < Write]`, `Decoder[R < Read]` | streams of any size | yes | none; the file's opener has it |
| `tar.Archive[R]`, `tar.Builder[W]` | read and write tar streams | yes | none |
| `Archive.unpack!`, `Builder.append_dir_all!` | paths on disk | yes | `FsRead + FsWrite`, `FsRead` |
| `zip.Archive` over `*mut dyn ReadAt` | random access by name | yes | none; `Archive::open!` has `FsRead` |
| `zip.Archive.extract!`, `zip.Writer[W]` | paths; streamed writing | yes | `FsRead + FsWrite`; none |
| `md5`, `sha1`, `Md5`, `Sha1` | digests other tools publish | no | none |
| `crc32(bytes, start)`, `adler32(bytes, start)` | checksums gzip, zip, zlib and PNG use | no | none |
| `std.io.ReadAt` | positional reads: `File`, `Cursor` | yes | none |

- **One state machine, three layers.** `Decompressor.decompress(input, max)`
  keeps unused input and returns at most `max` bytes, as Python's
  `decompressobj().decompress(data, max_length)`. `decompress` loops it;
  `Decoder.read!` feeds it from `inner.read!`. No algorithm is written twice.
- **Why both a whole buffer and a stream.** The costs differ. A whole
  buffer is pure, with no `!`, and holds the output in memory; an HTTP body
  or a cache entry fits. A stream holds 32 KiB plus one chunk, whatever the
  size, but waits on its file. The whole-buffer call is about 15 lines over
  the same machine.
- **Errors.** `CompressError`, `TarError` and `ZipError` are `@error` enums
  whose variants say what to do: `TooLarge`, `InsecurePath`, `Overlapping`,
  `Mismatch`, `UnexpectedEnd`. Each carries `Io(@from IoError)`.
- **Resources.** `zip.Archive::open!` holds the file, so it is bound with
  `using!`. Writers end with `finish!(self) -> Result[W, …]` (Rust's
  `finish`), because a dispose cannot report the trailer's write error.
- **The fake.** Codecs and hashes are pure, so tests need none. Path
  helpers run against the existing `MemoryFs`; `MemoryFile` implements
  `ReadAt` by slicing.
- **Zero cost when unused.** Each format is its own module, and tables
  (crc32's 8 KiB, DEFLATE's fixed codes) are built on first use in a
  `OnceLock`. A program that compresses nothing links none of it.
- **Names.** Python's for the pure layer (`compress`, `decompress`,
  `Compressor`, `unused_data`, `eof`, `needs_input`). Rust's for the rest
  (`Encoder`, `Decoder`, `tar::Archive`, `Builder`, `unpack`,
  `append_dir_all`, `ZipArchive` as `zip.Archive`, `by_name`,
  `start_file`). Differences are in [Appendix E](#appendix-e-details).

## Cost

Per-byte cost, measured with a Go probe (scratchpad `probe368/main.go`):
Go 1.27.3 on an Apple M3 Max. Native is `go build`; Wasm is
`GOOS=wasip1 GOARCH=wasm` on wasmtime 50.0.1. Hashes run over 14.2 MB
and DEFLATE over 3,552,786 bytes of this repo's spec and std text. The hd
target is 1.5 times Go's Wasm. hd's own `sha256` today is in the Note
column: 64 MiB in 0.62 s, the difference between `hd FILE` runs hashing
1 MiB once and 65 times (wasmtime, three runs each, 0.08 s and 0.70 s).

| Work | Go native ns/B | Go Wasm ns/B | hd target ns/B | Note |
| --- | --- | --- | --- | --- |
| crc32 | 0.105 | 0.519 | 0.8 | native uses arm64 CRC instructions; Wasm is slicing-by-8 |
| adler32 | 0.279 | 0.286 | 0.45 | |
| md5 | 1.30 | 1.98 | 3.0 | |
| sha1 | 0.356 | 2.56 | 3.8 | native uses SHA instructions |
| sha256 (exists) | 0.360 | 3.83 | 5.7 | hd today: 9.2 |
| deflate level 1 (32.9%) | 4.36 | 8.64 | 13 | output as a share of input in parentheses |
| deflate level 6 (27.9%) | 7.37 | 14.7 | 22 | |
| deflate level 9 (26.9%) | 33.5 | 80.6 | 120 | |
| inflate | 3.3–4.1 | 9.3–10.8 | 16 | |

hd's `sha256` is 2.4 times Go's Wasm because `update` pushes one byte at a
time into its block. The new hashers compress whole blocks straight from
the input, and phase 2 fixes `sha256` and `sha512` the same way.

| Component | Cost |
| --- | --- |
| Code added | about 6,100 hd lines in `lib/std` (table in [Line budget](#line-budget)); about 60 Rust lines for `read_at` on two hosts |
| Code removed | none; nothing in std is dropped |
| Changed in std | `fs.File` gains the `ReadAt` supertrait, so every provider's file implements `read_at!`; `IoError` gains `InvalidData` (question 3), so an exhaustive `match` needs one more arm; `Sha256` and `Sha512` gain `impl Write`; crypto.md's "left out" note goes |
| Per run | O(input) for every operation; memory O(window + chunk) for streams; zip open O(entries log entries) |
| Compile time, Wasm size | zero for a program that uses none of it |
| Web compiler gzip | std text is embedded; about 20 KB of the 3 MB cap (23% gzip ratio of today's std) |

## Appendix A. Stress Test

Real code rewritten in the proposal, then hostile inputs. The package's
examples are the rewrites; each row names one.

| Case | What happened | What the design does |
| --- | --- | --- |
| Go `flate` `Example_synchronization`: framed messages over a pipe, `Flush` per message | `Encoder.flush!` is a sync flush, then `inner.flush!` | as Go (`write_records!`) |
| Go `gzip` `ExampleReader_Multistream`: prints each member's name and comment | names and comments are not exposed; members are, through `Decompressor.unused_data` | **gap, accepted**: header fields left out (Appendix E) |
| Go `zip` `ExampleReader`: every file's first 68 bytes | `archive.reader(entry)` is a `Read`; a bounded read takes 68 | as Go (`entry_sha1!` streams the same way) |
| RFC 7692 WebSocket deflate | raw `Compressor` with `flush`, last four bytes cut | as browsers (`deflate_message`) |
| git packfile: zlib streams back to back, no lengths | `eof()` and `unused_data()` find each end | as Python's `decompressobj` (`read_pack_object`) |
| tar entries in a `for` loop, as Rust's `entries()` | `next!` suspends, and an `Iterator` cannot | **language gap**: `while true` with let-else; no change here |
| gzip bomb: 10 MB of zeros to 10 GB | `decompress` stops at `max_size`; `Decoder` holds one chunk | `.TooLarge(limit)` |
| [Fifield's overlapping-entry zip bomb](https://www.bamsoftware.com/hacks/zipbomb/) | entries share one compressed body | `.Overlapping(name, other)` at open, as Python's zipfile does |
| Zip whose directory claims 65,535 entries in 22 bytes | Go trusts the count only if the file could hold that many headers (reader.go:131) | a record is at least 46 bytes, so a count past the directory's size is `.Corrupt(offset)` |
| Zip entry declares 10 bytes and inflates to 1 GB | read stops one byte past the declared size | `.Mismatch(name)`; memory flat |
| tar names `../../etc/passwd`, `/etc/x`, `..\x`, `C:x` | Python 3.14's `data_filter` refuses; Go only with `GODEBUG` | `unpack!` and `extract!` refuse on every host: `.InsecurePath` |
| tar symlink `a -> /etc`, then file `a/passwd` | write through a link the archive made | refused: link target leaves `dest` |
| truncated `.gz` | trailer missing | `.UnexpectedEnd` |
| `.gz` with zero padding after the last member (tape blocks) | Python strips zeros; Go reports a bad header | as Go: `.InvalidHeader`; **difference from Python** |
| HTTP `Content-Encoding: deflate` sent raw (old IIS) | zlib header check fails | caller retries `.Deflate`; no auto-detect format |
| an `Encoder` dropped without `finish!` | truncated file, and no error at the writer | **gap, as Go's missing `Close`**: readers report `.UnexpectedEnd` |
| an `fs.open!` error inside a `CompressError` function | `FsError` has no `From` into it | the caller's own error type converts, as in `gzip_file!` |

## Appendix B. Prior Art

**Go** (`$GOROOT/src`, Go 1.27.3): one package per format; streams only.

```go
zw, _ := gzip.NewWriterLevel(w, gzip.BestSpeed)   // compress/gzip/gzip.go:68
zw.Write(data); zw.Close()
zr, _ := gzip.NewReader(r)                         // gunzip.go:92, Multistream on
tr := tar.NewReader(zr); hdr, _ := tr.Next(); io.Copy(dst, tr) // archive/tar/reader.go:39,55
zr2, _ := zip.NewReader(readerAt, size)            // archive/zip/reader.go:106
crc := crc32.Update(crc, crc32.IEEETable, p)       // hash/crc32/crc32.go:217
sum := md5.Sum(data)                               // crypto/md5/md5.go:205
```

hd takes the iteration (`Next` then read), `io.ReaderAt`, the
`Update(crc, p)` fold, the levels and `Flush`. It rejects streams as the
only form: Go has no in-memory call. hd's `Level` cannot be out of range,
so `compress` returns no error where `NewWriterLevel` does. Go refuses
insecure paths only under `GODEBUG=tarinsecurepath=0` (reader.go:49).

**Rust**: `flate2` 1.1.10, `crc32fast` 1.5.6 and `digest` 0.10.7, read in
`~/.cargo/registry`. The `tar` and `zip` crates were not in the local
registry, and this lane had no network. Their two lines below are their
documented entry points, not re-read here.

```rust
let mut d = flate2::Decompress::new(true);          // mem.rs:404, zlib header
d.decompress_vec(input, &mut out, FlushDecompress::None)?;
let mut gz = flate2::read::MultiGzDecoder::new(file); // gz/read.rs:272
let mut h = crc32fast::Hasher::new(); h.update(b); h.finalize(); // lib.rs:79,127,159
let d = Sha1::new().chain_update(b).finalize();     // digest.rs:27,30
tar::Archive::new(gz).unpack("out")?;
zip::ZipArchive::new(file)?.by_name("a.txt")?;
```

hd takes the sans-IO split (`Compress`/`Decompress` under the readers),
`finish` returning the inner writer, and the `tar`/`zip` names. It
rejects `flate2`'s 18 stream types (three formats, the `read`, `write`
and `bufread` modules, encoder and decoder) for one `Format` value, and
the `Digest` trait (question 5).

**Python** 3.14.7 (`inspect` on the installed modules):

```python
zlib.compress(data, level=-1, wbits=15); zlib.crc32(data, value=0)
d = zlib.decompressobj(); d.decompress(data, max_length); d.eof; d.unused_data
gzip.compress(data, compresslevel=9, *, mtime=0); gzip.decompress(data)
tarfile.open("x.tar.gz").extractall("out")   # filter defaults to data_filter
zipfile.ZipFile("x.zip").read("a.txt")       # "Overlapped entries" check
hashlib.md5(data, usedforsecurity=False).hexdigest()
```

hd takes the pure layer's names, `max_length`, `unused_data`, `mtime=0`
reproducibility, the data filter and the overlap check. It rejects
`wbits` as one integer for three meanings, and the default level 9 of
`gzip.compress`.

## Appendix C. Alternatives Considered

- **Streams only, as Go.** Every in-memory call would need `!` and a
  `Cursor`. Rejected: pure code would gain `!` with nothing waiting.
- **Whole buffers only.** Memory grows with the file, and wasm32 stops at
  4 GiB. Rejected: backups and release archives pass that.
- **Seek, as Rust's `zip`.** A shared cursor position serializes readers
  of one archive. `ReadAt` keeps no position (Go). Rejected.
- **`Drop`-time finish, as `flate2`.** It hides the trailer's write error.
  Rejected; `finish!` returns it.
- **Window and memory parameters (zlib's `wbits`, `memLevel`).** Go has
  none, and no host here is short of 32 KiB. Rejected.
- **Castagnoli CRC-32C.** No format in scope uses it. Left out.

## Appendix D. Today In hd

- `std.io` ([io.md](../../spec/std/io.md)): `Read` (`read!` returns at most
  `max` bytes), `Write` (`write!`, `flush!`), `Cursor` (both), `BufReader`,
  `read_to_end!`, `copy!` (64 KiB chunks). No `Seek` or `ReadAt`.
  `IoError` is `Closed`, `NotGranted`, `InvalidUtf8`, `Other`.
- `std.fs` ([fs.md](../../spec/std/fs.md)): `File < Read & AsyncDisposable`
  from `open!` (`$ FsRead`); `FileWriter` from `create!` (`$ FsWrite`);
  `MemoryFs` implements both providers.
- `std.crypto` ([crypto.md](../../spec/std/crypto.md)): `Digest` with
  constant-time `==`; `sha256`, `Sha256` (`new() -> *mut`, `update`,
  `finish`, `hmac`); `sha512`. The chapter's Why note says MD5 and SHA-1
  "are left out"; the owner's #2474 scope adds them.
- `std.hash` ([hash.md](../../spec/std/hash.md)): `Hash`, `Hasher`,
  `DefaultHasher`, `Fnv1a`. No CRC or Adler.
- `std.http` names `Content-Encoding` but decodes no body.
- Probes on this build: the package checks with `hd check --tests`. A
  `*mut Md5` passes as `copy!`'s `&mut W`, a `*mut dyn File` as `R < Read`,
  and `box(Cursor::new(b))` as `*mut dyn ReadAt`.

## Appendix E. Details

### hd-way checklist, per module

| Module | Capability | Fake | Errors | `!` | Resources | Unused cost | Names |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `std.compress` | none | none needed (pure) | `CompressError` | streams only | writers end by `finish!` | zero | Python pure layer; Rust streams |
| `std.archive.tar` | `unpack!` `FsRead + FsWrite`; `append_dir_all!` `FsRead` | `MemoryFs` | `TarError` | all (source waits) | the file's `using!` | zero | Rust `tar`; Go iteration |
| `std.archive.zip` | `open!` `FsRead`; `extract!` `FsRead + FsWrite` | `MemoryFs`, `Cursor` | `ZipError` | all | `using!` on `open!`'s archive | zero | Rust `zip`, prefix dropped |
| `std.crypto.md5`, `sha1` | none | none needed | none (cannot fail) | none | none | zero | Go and Python |
| `std.hash` `crc32`, `adler32` | none | none needed | none | none | none | zero | Python's `zlib.crc32(data, value)` |
| `std.io.ReadAt` | none (the file's opener has it) | `MemoryFile`, `Cursor` | `IoError` | yes | none | zero | Go's `ReaderAt`; Rust's `FileExt::read_at` |

### Decided by standing rules, not asked

- Pure compute is capability-free and has no `!`
  ([req.bang.requirements-not-suspending](../../spec/lang/11-requirements-and-suspension.md#r-req.bang.requirements-not-suspending)
  and the checklist); file-backed helpers carry `FsRead`/`FsWrite`.
- gzip decoding reads every member (Go's default, Python, `gzip -d`).
- Levels 0 to 9, default 6 (zlib, Go, Python's `zlib`). `Level::new(10)`
  panics, as an index does; Go's `HuffmanOnly` is left out.
- No gzip header fields: the encoder writes time 0 and no name (Python's
  `mtime=0`); the decoder skips them. Anti case: `gzip -N` restores a name.
- The decoder accepts every window up to 32 KiB; the encoder uses 32 KiB.
- No preset dictionaries (Go's `NewReaderDict`). No zip encryption:
  `.Encrypted(name)`. Zip methods other than stored and DEFLATE:
  `.UnsupportedMethod`. Zip64 is read and written when sizes need it.
- tar reads ustar, PAX and GNU long names; it writes ustar, and PAX when a
  field is too small (Go's order). Sparse and device entries read as
  `Other(flag)`.
- Default times: tar 0, zip 1980-01-01, so archives are reproducible.
- `flush` is Go's and Rust's sync flush. Python's `flush()` ends the
  stream; hd calls that `finish`, as Rust does.
- tar iterates as Go does, `next!` then `read!` on the archive. Rust's
  `Entry` borrows the archive, a stored reference hd does not have.

### Line budget

hd lines without comments. Go's counts are non-blank, non-comment lines of
its non-test files.

| Module | Follows | Go lines | hd budget | Reuses |
| --- | --- | --- | --- | --- |
| `std.hash` crc32 | `crc32_generic.go` slicing-by-8 | 200 | 70 | `OnceLock` for the table |
| `std.hash` adler32 | `adler32.go` (5552-byte blocks) | 84 | 35 | |
| `std.crypto.md5` | `md5block.go` generic | 252 | 150 | `Digest`, `Write` |
| `std.crypto.sha1` | `sha1block.go` generic | 279 | 150 | `Digest`, `Write` |
| `std.compress` inflate | `inflate.go`, `dict_decoder.go` | 699 | 650 | |
| `std.compress` deflate | `deflate.go`, `level1-6.go`, Huffman writer | 3,176 | 2,600 | `OnceLock` tables |
| `std.compress` zlib, gzip, layers | `gzip`, `zlib` packages | 645 | 350 | `crc32`, `adler32`, `Read`, `Write` |
| `std.archive.tar` | `archive/tar` | 2,190 | 1,100 | `Read`, `Write`, `Path`, `fs.list_dir!` |
| `std.archive.zip` | `archive/zip` | 1,644 | 1,000 | `ReadAt`, `Decompressor`, `crc32` |
| `std.io.ReadAt` | `io.ReaderAt` | | 20 + 60 Rust | `Cursor`, `MemoryFile` |
| total | | 9,169 | about 6,100 | |

Go's six level encoders are ported as written. Folding levels 1 to 6
into one parameterized encoder (zlib's `deflate_fast`) would save about
700 lines; it waits for a measured ratio and speed.

### Where SIMD helps later

Wasm SIMD has no carry-less multiply and no SHA instructions, so crc32
stays slicing-by-8 and MD5 and SHA-1 stay scalar. SIMD would help
adler32 (sums over 16 lanes), DEFLATE's match-length compare (16 bytes
per step), and inflate's match copy. Owner, 2026-11-30 (#2474): SIMD is
not a prerequisite.

### Phases, each about one to two hours, each with its test

1. `crc32`, `adler32`: RFC 1952 and RFC 1950 vectors; the fold property.
2. `md5`, `sha1`, `impl Write` on all four hashers, block-wise `update` for
   `sha256` and `sha512`: RFC 1321 and FIPS 180 vectors; the per-byte
   bench.
3. Inflate (`Decompressor`, `decompress` for `.Deflate`): Go's
   `compress/flate` test vectors; a bomb test that asserts flat memory.
4. Deflate levels 0 to 6: round trips; Go's ratio on the probe corpus
   within 1%.
5. Deflate levels 7 to 9: the same checks.
6. zlib and gzip framing, `Encoder`, `Decoder`: multi-member, truncation.
7. tar reader and `unpack!` on `MemoryFs`: insecure names, PAX names.
8. tar `Builder`, `append_dir_all!`: round trip through the reader.
9. `ReadAt` on `File` on both hosts and `MemoryFile`.
10. zip reader and `extract!`: the overlap and directory-count cases.
11. zip `Writer`: a round trip, and Zip64 past 4 GiB of entries.

## Questions For The Owner

1. **One module or three.** Go has `compress/flate`, `gzip` and `zlib`;
   Python has `zlib` and `gzip`. hd's three formats differ only in header
   and trailer. (a) One `std.compress` with `Format`; (b) three modules,
   each with the same four items. **Recommendation:** (a): one set of
   rules, and the format becomes a runtime value, as HTTP's
   `Content-Encoding` needs. Example:
   `decompress(body, if gzip: .Gzip else: .Zlib, limit)`.
2. **The bomb limit.** A 10 MB gzip can hold 10 GB, and wasm32 stops at
   4 GiB. (a) `max_size` required on `decompress` and `zip.Archive.read!`;
   (b) a spec default such as 1 GiB; (c) none, as Go, Rust and Python.
   **Recommendation:** (a): the caller prices the limit at the call. A
   stream needs none: its memory is flat. Example:
   `decompress(body, .Gzip, 64 * 1024 * 1024)`.
3. **Decode errors through `Read`.** `Read.read!` returns `IoError`, which
   has no variant for bad data. (a) Add `InvalidData(message: string)`,
   Rust's `ErrorKind::InvalidData`; (b) use `Other(message)`.
   **Recommendation:** (a): a caller can tell a corrupt download from a
   failing disk. Example: `.Err(.InvalidData(m)) => retry_download()`.
4. **Zip's random access.** The directory is at the end. (a) A new
   `std.io.ReadAt` (`read_at!`, `size!`). `File` gains it through one host
   call: `pread` on wasmtime, `fs.readSync` with a position on Node.
   (b) Zip over bytes in memory only. **Recommendation:** (a): reading one
   entry of a 2 GB archive then costs the directory and that entry. Example:
   `zip.Archive::open!(path)?.by_name("word/document.xml")`.
5. **Incremental hashers.** (a) Each hasher implements `std.io.Write`, as
   Go's `hash.Hash` embeds `io.Writer`; no shared trait; (b) also a digest
   trait like Rust's `Digest` for generic code. **Recommendation:** (a): no
   program in scope picks an algorithm generically, and `io.copy!` already
   streams. Example: `io.copy!(&mut file, Sha1::new())?`.
6. **Where MD5 and SHA-1 live.** (a) `std.crypto.md5`, `std.crypto.sha1`,
   as Go, documented as broken for collisions; (b) `std.hash`, as
   non-security checksums. **Recommendation:** (a): they return `Digest`
   and share `sha256`'s rules. The crypto chapter's "left out" note goes.
   Example: `use std.crypto.md5.md5`.
7. **Encoder output bytes.** (a) Not fixed by the spec: only
   `decompress(compress(x)) == x` and the level ladder, as Go's
   `NewWriter` says; (b) fixed bytes per level. **Recommendation:** (a):
   (b) would freeze every later speed or ratio change. Output stays the
   same within one toolchain, so builds remain reproducible.
