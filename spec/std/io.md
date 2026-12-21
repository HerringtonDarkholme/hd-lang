# Io

Status: standard library specification draft.

This chapter defines `std.io`, which `lib/std` writes in ordinary hd
over the language tier:

- the trait `Read`, which every byte source read in chunks implements;
- the trait `Write`, which every byte sink implements;
- the error enum `IoError`;
- `Cursor`, the `Read` source and `Write` sink over bytes in memory;
- `read_to_end!` and `copy!`, which move a source's bytes;
- `BufReader`, which reads a source a buffer at a time and hands out
  lines, and its line cursor `Lines`.

A file ([Reading Files In Chunks](fs.md#reading-files-in-chunks)) and standard input
([Standard Input Bytes](console.md#standard-input-bytes)) implement `Read`. A file
opened for writing ([Writing Files In Chunks](fs.md#writing-files-in-chunks))
implements `Write`.

## Reading In Chunks

`Read` reads a source a chunk at a time, so a program holds one chunk, not
the whole input, and can stop early:

```text type-fragment
pub trait Read:
    fn read!(&mut self, max: usize) -> Result[List[u8], IoError]
    fn read_exact!(&mut self, count: usize) -> Result[List[u8], IoError]
    fn read_to_end!(&mut self) -> Result[List[u8], IoError]
    fn read_to_string!(&mut self) -> Result[string, IoError]
    fn by_ref(*mut self) -> ByRef[Self]
    fn take(self, limit: u64) -> Take[Self]
    fn chain[R < Read](self, next: R) -> Chain[Self, R]
    fn bytes(self) -> Bytes[Self]
```

```text complete
use std.io.{IoError, Read}

fn count_bytes![R < Read](source: &mut R) -> Result[usize, IoError]:
    let total: usize = 0
    while true:
        chunk := source.read!(65536)?
        if chunk.len() == 0:
            break
        total = total + chunk.len()
    .Ok(total)
```

1. r[std-io.read.adapters-decl] `std.io` declares the trait `Read` with the method above. Code imports it, as in `use std.io.Read`.
2. r[std-io.read.at-most] `read!(max)` returns the next bytes of the source, at most `max` of them. It may return fewer than `max` before the end.
3. r[std-io.read.end] An empty list means the end of input. Before the end, a `read!` with `max` above 0 returns at least one byte, waiting until the source has one.
4. r[std-io.read.zero] `read!(0)` returns an empty list at once and reads nothing.
5. r[std-io.read.suspends] Reading is I/O, so `read!` is a bang call. A read that waits for its source suspends the calling task, and other tasks run.
6. r[std-io.read.one-call] A host source makes one host call per `read!`, and holds no more of its input in the program than the chunk it returns.
7. r[std-io.read.pending-closed] A `read!` that is pending on a [`File`](fs.md#reading-files-in-chunks) when the file is disposed completes with `.Err(IoError.Closed)` on every host, as a socket's does by [`std-net.close.pending-closed`](net.md#r-std-net.close.pending-closed).
8. r[std-io.read.pending-dropped] Bytes that reach the file after its dispose are dropped, so no `read!` returns them.

> **Why.** Go's `io.Reader` and Rust's `Read` fill a caller's buffer and
> report a count. The hd host boundary has no borrowed byte buffers,
> so the chunk is the result, as Deno's `read` and Python's `read(n)`
> return it.

## Writing In Chunks

`Write` takes bytes a chunk at a time, so a program streams output
without holding all of it:

```text type-fragment
pub trait Write:
    fn write!(&mut self, bytes: List[u8]) -> Result[void, IoError]
    fn flush!(&mut self) -> Result[void, IoError]

pub fn read_to_end![R < Read](source: &mut R) -> Result[List[u8], IoError]
pub fn copy![R < Read, W < Write](source: &mut R, sink: &mut W) -> Result[u64, IoError]
```

```text complete std/io/writing-in-chunks/cursor-write-copy-and-read-to-end.hd
use std.io.{Cursor, Write, copy}

tests:
    use std.testing.assert_equal

    it("copies a source into a sink"):
        let mut source = Cursor::new([1, 2, 3])
        let mut sink = Cursor::new([])
        assert_equal(copy!(&mut source, &mut sink), .Ok(3u64))
        assert_equal(sink.into_inner(), [1, 2, 3])
```

1. r[std-io.write.decl] `std.io` declares the trait `Write` with the methods above. Code imports it, as in `use std.io.Write`.
2. r[std-io.write.all] `write!(bytes)` writes every byte of `bytes`, in order, or returns an error. It suspends while the sink cannot take more.
3. r[std-io.write.flush] `flush!` returns once every byte written so far has reached the sink. Its default body returns `.Ok(())` at once, for a sink that keeps no buffer.
4. r[std-io.write.one-call] A host sink makes one host call per `write!`, and holds no more of its output in the program than the chunk it is given.
5. r[std-io.read-to-end.retry-interrupted] `read_to_end!(source)` reads `source` until a `read!` returns an empty list, and returns every byte read, in order. An `Interrupted` read is retried; another failure returns its error.
6. r[std-io.copy] `copy!(source, sink)` writes each chunk that `source.read!` returns to `sink`, then calls `sink.flush!()` once, and returns the number of bytes copied. It returns the first error of a `read!`, `write!` or `flush!`, and makes no call after it.
7. r[std-io.copy.cost] `read_to_end!` and `copy!` read 64 KiB at a time. `copy!` holds one chunk at a time.

> **Why.** `Write` is Rust's `Write` with `write_all`'s contract, since
> hd has no borrowed buffers and a partial write would only make each
> caller loop. `copy!` is Go's `io.Copy`.


## Empty Sources And Discard Sinks

These values provide deterministic I/O endpoints without a host capability.

```text type-fragment
pub fn empty() -> Empty
pub fn sink() -> Sink
```

1. r[std-io.empty.decl] `empty() -> Empty` returns a value implementing `Read`, `Write` and `Debug` with no host requirement.
2. r[std-io.empty.read] Every `Empty.read!(max)` returns `.Ok([])`, including zero and nonzero requests.
3. r[std-io.empty.write] Every `Empty.write!(bytes)` returns `.Ok(())` without inspecting or retaining the bytes.
4. r[std-io.sink.decl] `sink() -> Sink` returns a value implementing `Write` and `Debug` with no host requirement.
5. r[std-io.sink.write] Every `Sink.write!(bytes)` returns `.Ok(())` without inspecting or retaining the bytes.
6. r[std-io.empty-sink.flush] `Empty.flush!()` and `Sink.flush!()` return `.Ok(())` without waiting.
7. r[std-io.empty-sink.cost] Constructing these values and calling their read, write or flush methods takes constant work and keeps no buffer.

> **Why.** These are Rust's `std::io::empty` and `std::io::sink`, adapted
> to hd's owned read chunks and all-or-error `Write` contract.


## Exact Reads And Reader Adapters

Reader helpers return owned bytes or text; adapters retain an owned reader.

```text complete
use std.io.{Cursor, IoError, Read}

fn header!() -> Result[List[u8], IoError]:
    let mut source = Cursor::new([1, 2, 3, 4]).take(3)
    source.read_exact!(3)
```

1. r[std-io.exact.decl] `read_exact!(source: &mut R, count: usize) -> Result[List[u8], IoError]` reads exactly `count` bytes for `R < Read`.
2. r[std-io.exact.short] An end before `count` bytes returns `UnexpectedEof`, after consuming the available prefix.
3. r[std-io.exact.bound] Exact reads never request more than the remaining count; a zero count makes no source call.
4. r[std-io.read.helpers] Default `Read` methods delegate to the corresponding free exact, whole-byte, and whole-text helpers.
5. r[std-io.read.helpers.interrupted] Exact and whole reads retry `Interrupted` and propagate another error without further source calls.
6. r[std-io.read.text] `read_to_string!(source: &mut R) -> Result[string, IoError]` reads to the end and validates UTF-8, returning `InvalidUtf8` on invalid bytes.
7. r[std-io.take.decl] `Read.take(limit: u64) -> Take[Self]` creates a reader permitting at most `limit` more bytes.
8. r[std-io.take.bound] Each nonzero take read requests at most its remaining limit, decreasing the limit only by successfully returned bytes.
9. r[std-io.take.empty] A zero remaining limit or zero requested size returns an empty list without calling the inner reader.
10. r[std-io.take.limit] `Take.limit(&self) -> u64` returns its remaining limit; `set_limit(&mut self, limit: u64)` replaces it.
11. r[std-io.take.into-inner] `Take.into_inner(self) -> R` returns its reader at the position already reached.
12. r[std-io.chain.decl] `Read.chain(next: R) -> Chain[Self, R]` reads the first source until its first end, then only the second source.
13. r[std-io.chain.errors] A first-source error leaves that source active; a zero-size read calls neither source and does not switch sources.
14. r[std-io.chain.into-inner] `Chain.into_inner(self) -> (A, B)` returns both readers at their reached positions.
15. r[std-io.bytes.decl] `Read.bytes() -> Bytes[Self]` returns a byte cursor whose `next!() -> Result[u8, IoError]?` reads at most one byte.
16. r[std-io.bytes.interrupted] A byte cursor retries `Interrupted`, yields another error as `.Some(.Err(error))`, and yields `.None` at an end.
17. r[std-io.read.adapters.owned] Value-receiver adapters copy concrete readers by ordinary value semantics; `by_ref()` retains a counted cursor for subsequent adapters.
18. r[std-io.read.by-ref] `Read.by_ref(*mut self) -> ByRef[Self]` creates a forwarding reader that shares its source's cursor.
19. r[std-io.read.adapters.erased] `DynRead` forwards to a counted `dyn Read`; inherent erased-reader adapters retain that reference in their concrete result.

> **Why.** These are Rust's read adapters with hd's owned-byte result convention.
> A `Bytes` cursor reads one byte per call; wrapping its source in `BufReader`
> amortizes host calls without reading beyond the caller's chosen abstraction.

## Io Errors

```text type-fragment
pub enum IoError:
    Closed
    NotGranted(subject: string)
    InvalidUtf8
    Other(message: string)
    InvalidData(message: string)
    UnexpectedEof
    NotFound(message: string)
    PermissionDenied(message: string)
    Interrupted(message: string)
    WouldBlock(message: string)
    TimedOut(message: string)
```

1. r[std-io.error.categories] `std.io` declares `IoError` as above. It implements `Debug`, `Eq`, and `Display`. Code imports it, as in `use std.io.IoError`.
2. r[std-io.error.other] `Other` holds a host read or write failure with the host's message.
3. r[std-io.error.invalid-utf8] `InvalidUtf8` reports bytes that a read of text, such as [`BufReader.read_line!`](#buffered-reading), cannot decode as UTF-8.
4. r[std-io.error.closed] `Closed` reports a read of a source, or a write to a sink, that was disposed, such as a [`File`](fs.md#reading-files-in-chunks).
5. r[std-io.error.not-granted] `NotGranted(subject)` reports a source that the run's grants do not cover. Its `Display` text is `access to SUBJECT is not granted`.
6. r[std-io.error.invalid-data] `InvalidData(message)` reports bytes that do not hold what the reader decodes, such as corrupt compressed data that a [`std.compress.Decoder`](compress.md#streams) reads. Its `Display` text is `invalid data: MESSAGE`. No host read or write returns it.

7. r[std-io.error.unexpected-eof] `UnexpectedEof` reports an unexpectedly short exact read, with display text `unexpected end of input`.
8. r[std-io.error.message] `NotFound`, `PermissionDenied`, `Interrupted`, `WouldBlock`, and `TimedOut` preserve and display their contextual message unchanged.


## Cursor

`Cursor` reads bytes held in memory, so a test feeds a reader without a
host:

```text complete std/io/reading-in-chunks/cursor-reads-in-chunks.hd
use std.io.{Cursor, Read}

tests:
    use std.testing.assert_equal

    it("reads two bytes, then the rest"):
        let mut source = Cursor::new([1, 2, 3])
        assert_equal(source.read!(2), .Ok([1, 2]))
        assert_equal(source.read!(2), .Ok([3]))
        assert_equal(source.read!(2), .Ok([]))
```

1. r[std-io.cursor.decl] `std.io` declares `Cursor`, with private fields, which implements `Read`, `Write` and `Debug`. `Cursor::new(bytes: List[u8]) -> Cursor` returns a cursor at the first byte.
2. r[std-io.cursor.read] Each `read!(max)` returns the next `max` bytes, or all that are left when fewer, then an empty list.
3. r[std-io.cursor.position-u64] `position(&self) -> u64` returns the current byte position, including a position past the end.
4. r[std-io.cursor.write-positioned] Each `write!(bytes)` overwrites or extends the buffer at the position, then advances the position by the written length.
5. r[std-io.cursor.into-inner] `into_inner(self) -> List[u8]` returns the bytes, those written included.
6. r[std-io.cursor.read-at] `Cursor` implements `ReadAt`. Its `read_at!(offset, max)` returns up to `max` bytes from `offset`, or an empty list at or beyond the end. Its `size!` returns the byte count. Neither changes the position.
7. r[std-io.cursor.set-position] `set_position(&mut self, position: u64)` sets the position without changing the buffer; every u64 position is permitted.
8. r[std-io.cursor.read-past-end] Reading at or past the end returns an empty list without changing the position.
9. r[std-io.cursor.write-gap] A write past the end first extends the buffer to the position with zero bytes, even for an empty write.
10. r[std-io.cursor.write-overflow] A write fails if its position or resulting length exceeds the target's byte-list index or its u64 addition overflows. It returns `IoError.Other` before changing the buffer or position.
11. r[std-io.cursor.position-cost] Reading or setting the position takes constant work. Writing takes work linear in the zero-filled gap and payload, plus any copy required by value semantics.
12. r[std-io.cursor.clone] `Cursor` implements `Clone`. A clone owns an independent copy of the byte buffer and starts at the same position.


## Reading At An Offset

Like Go's `io.ReaderAt`, `ReadAt` reads a source at any offset.
Reads keep no position, so readers sharing a source never wait on each other.
A zip archive uses it to read the directory and an entry.

```text complete std/io/reading-at-an-offset/cursor-reads-at-any-offset.hd
use std.io.{Cursor, IoError, ReadAt}

fn trailer!(source: &Cursor, length: usize) -> Result[List[u8], IoError]:
    size := source.size!()?
    start := if size < u64(length): 0u64 else: size - u64(length)
    source.read_at!(start, length)
```

1. r[std-io.read-at.decl] `std.io` declares `pub trait ReadAt` with `fn read_at!(&self, offset: u64, max: usize) -> Result[List[u8], IoError]` and `fn size!(&self) -> Result[u64, IoError]`.
2. r[std-io.read-at.bytes] `read_at!(offset, max)` returns `max` bytes starting at `offset`, or fewer only if the source ends first. At or beyond the end it returns an empty list. It preserves any position the source keeps for `Read`.
3. r[std-io.read-at.size] `size!` returns the number of bytes the source holds.

## Buffered Reading

`BufReader` reads its source a buffer at a time, so a line costs no host
call of its own:

```text complete
use std.console.{ConsoleInput, stdin}
use std.io.BufReader

fn count_lines!() -> usize $ ConsoleInput:
    let mut lines = BufReader::new(stdin()).lines()
    let count: usize = 0
    while true:
        match lines.next!():
            .Some(.Ok(_)) => count = count + 1
            _ => break
    count
```

```text type-fragment
pub struct BufReader[R < Read]
pub struct Lines[R < Read]
```

1. r[std-io.buf-reader.decl] `std.io` declares `BufReader[R < Read]`, with private fields, which implements `Read`. `BufReader::new(inner: R)` returns a reader over `inner` with an 8 KiB buffer.
2. r[std-io.buf-reader.capacity] `BufReader::with_capacity(capacity: usize, inner: R)` reads `inner` at most `capacity` bytes at a time. A `capacity` of 0 reads one byte at a time.
3. r[std-io.buf-reader.read-line] `read_line!(&mut self) -> Result[string?, IoError]` returns the next line with its line ending exactly as read, `\n` or `\r\n`, or `.None` at the end of input. A last line with no ending is returned as it is.
4. r[std-io.buf-reader.invalid-utf8] A line that is not UTF-8 is `.Err(IoError.InvalidUtf8)`. Its bytes are read, so the next `read_line!` reads the line after it.
5. r[std-io.buf-reader.lines] `lines(self) -> Lines[R]` returns a cursor whose `next!(&mut self) -> Result[string, IoError]?` returns what `read_line!` reads: `.Some(.Ok(line))`, `.Some(.Err(error))`, or `.None` at the end.
6. r[std-io.buf-reader.read] `read!(max)` returns buffered bytes first. With an empty buffer, a `max` of at least the capacity reads `inner` directly, and a smaller one refills the buffer.
7. r[std-io.buf-reader.into-inner] `into_inner(self) -> R` returns the source. Bytes still in the buffer are dropped.
8. r[std-io.buf-reader.cost] A line costs O(its length): each byte is read from `inner` once, scanned once, and copied once.
9. r[std-io.buf-reader.dispose] A `BufReader` does not dispose its source. The binding that opened the source disposes it, as `using! file = open!(path)?` does, and a reader made from `file` holds a copy of the same handle.

> **Why.** Keeping line endings lets a filter reproduce the input bytes exactly.
> Rust's `read_line` and Go's `ReadString('\n')` also preserve them.
> Since reading suspends, `Lines` provides `next!` instead of implementing `Iterator`.
>
> One binding owns disposal of each handle, much as Go's `bufio.Reader` omits `Close`.
> A wrapper therefore never closes a source its opener still uses.

See also: [Reading Files In Chunks](fs.md#reading-files-in-chunks),
[Standard Input Bytes](console.md#standard-input-bytes).

## Delimiter Reads

`BufReader` reads arbitrary byte records without decoding UTF-8.

```text type-fragment
impl[R < Read] BufReader[R]:
    pub fn read_until!(&mut self, byte: u8) -> Result[List[u8], IoError]
    pub fn split(self, byte: u8) -> Split[R]

pub struct Split[R < Read]

impl[R < Read] Split[R]:
    pub fn next!(&mut self) -> Result[List[u8], IoError]?
```

1. r[std-io.buf-reader.read-until] `read_until!(byte)` returns bytes through the next occurrence of `byte`, including the delimiter, or the remaining bytes at EOF.
2. r[std-io.buf-reader.read-until-eof] An empty result means EOF; arbitrary bytes, including invalid UTF-8, are preserved.
3. r[std-io.buf-reader.read-until-errors] `read_until!` retries `Interrupted` and returns another read error; already consumed bytes are not restored.
4. r[std-io.buf-reader.split] `split(byte)` returns an owned `Split[R]` cursor without reading its source.
5. r[std-io.buf-reader.split-next] `Split.next!` returns `.Some(.Ok(record))` with the delimiter removed, `.Some(.Err(error))` on failure, or `.None` at EOF.
6. r[std-io.buf-reader.split-empty] Consecutive delimiters yield empty records; an empty source or EOF immediately after a final delimiter yields no additional record.
7. r[std-io.buf-reader.delimiter-position] Delimiter and line reads share the buffered position; neither consumes bytes beyond the returned record except into the existing buffer.
8. r[std-io.buf-reader.delimiter-cost] Delimiter reads scan each consumed byte once and take linear work in bytes, refills and interruptions, retaining only the current record and reader buffer.

> **Why.** This is Rust's `BufRead::read_until` and `split` using hd's
> owned byte results and the same error-cursor shape as `Lines`.

## Collecting And Writing Lines

Line endings belong to the caller: these helpers preserve them as written.
To discard trailing whitespace, including endings, map each line with `line.trim_end()`.

```text type-fragment
impl[R < Read] BufReader[R]:
    pub fn read_lines!(&mut self) -> Result[List[string], IoError]

pub fn write_lines![W < Write, I < Iterable[string]](sink: &mut W, lines: I) -> Result[void, IoError]
```

1. r[std-io.read-lines.decl] `BufReader.read_lines!()` collects the remaining lines in order, keeping their endings exactly as `read_line!` does.
2. r[std-io.read-lines.endings] CRLF remains CRLF; a final line without an ending remains unterminated, and an empty source returns an empty list.
3. r[std-io.read-lines.error] `read_lines!` returns the first line-read or UTF-8 error without restoring consumed input or reading another line.
4. r[std-io.write-lines.decl] `write_lines!(sink, lines)` writes each string from an `Iterable[string]` verbatim and in order, without adding an ending or flushing.
5. r[std-io.write-lines.error] `write_lines!` returns the first write error without requesting another iterator item or writing another string.
6. r[std-io.lines.cost] Both helpers take linear work in bytes and lines; `read_lines!` retains its result, while `write_lines!` retains only the current encoded string.

> **Why.** Collection follows hd's existing `Lines` behavior; verbatim
> writing follows Python's `writelines`, with hd's typed errors and suspension.

## Buffered Writing

`BufWriter` shares one output buffer behind a counted handle.

```text complete
use std.fs.{FsError, FsWrite, create}
use std.io.{BufWriter, Write}
use std.path.Path

fn save!(path: Path) -> Result[void, FsError] $ FsWrite:
    using! file = create!(path)?
    using! writer = BufWriter::new(file)
    writer.write!("first line\n".to_utf8()).expect("buffer")
    .Ok(())
```

Without `using!`, call `flush!` explicitly: dropping a buffered writer does
not flush, and any remaining buffered bytes are lost.

```text complete
use std.io.{BufWriter, IoError, Write, write_fmt}

fn write_message![W < Write](sink: W) -> Result[void, IoError]:
    writer := BufWriter::new(sink)
    write_fmt!(&mut *writer, "ready").expect("buffer")
    writer.flush!()
```

1. r[std-io.buf-writer.decl] `BufWriter::new(inner: W) -> *mut BufWriter[W]`, for `W < Write`, creates a shared writer with an 8 KiB buffer.
2. r[std-io.buf-writer.capacity] `BufWriter::with_capacity(capacity: usize, inner: W) -> *mut BufWriter[W]` selects its buffer capacity; zero capacity forwards writes directly.
3. r[std-io.buf-writer.aliases] Handle aliases and copied facade values retain the same buffer and close state.
4. r[std-io.buf-writer.serial] A buffered writer serializes its operations across suspension points through the existing `AsyncMutex`.
5. r[std-io.buf-writer.write] A write fitting the remaining buffer space appends its bytes; otherwise the writer first drains its buffer.
6. r[std-io.buf-writer.bypass] A chunk at least as large as capacity forwards directly after draining earlier bytes.
7. r[std-io.buf-writer.empty] An enabled empty write neither drains the buffer nor calls the inner writer.
8. r[std-io.buf-writer.flush] `flush!` drains buffered bytes, then flushes the inner writer, returning the first error.
9. r[std-io.buf-writer.partial-error] After a failed underlying write, later writes and flushes return the stored error without replaying an uncertain prefix.
10. r[std-io.buf-writer.cancelled-write] Cancellation during an underlying write releases the lock; later operations fail without replaying its uncertain prefix.
11. r[std-io.buf-writer.dispose] `AsyncDisposable.dispose!` closes the buffered handle, drains its buffer, and flushes its inner writer, ignoring cleanup errors.
12. r[std-io.buf-writer.inner] Disposal does not close the inner writer.
13. r[std-io.buf-writer.closed] Disposal is idempotent; later writes and flushes return `Closed` through every alias.
14. r[std-io.buf-writer.explicit] A writer not registered with `using!` must be flushed explicitly, or its remaining buffered bytes are lost.
15. r[std-io.write-fmt.decl] `write_fmt!(sink: &mut W, value: T) -> Result[void, IoError]`, for `W < Write` and `T < Display`, writes its display text.
16. r[std-io.write-fmt.error] Formatted writing returns the sink's write error unchanged, without an implicit flush.

> **Why.** Rust's buffer-or-bypass algorithm batches small writes without copying large chunks.
> Retrying a failed chunk could duplicate output because hd's all-or-error `Write` gives no partial count.
> `using!` permits asynchronous cleanup. An explicit flush lets callers observe errors.

## Standard Output Writers

```hd complete
use std.io.{stderr, Write}

fn warn!() -> void $ Console:
    stderr().write!([33u8, 10u8]).expect("write warning")
```

1. r[std-io.stdout.decl] `std.io` declares `pub fn stdout() -> *mut dyn Write $ Console`, returning the covering provider's `stdout()`.
2. r[std-io.stderr.decl] `std.io` declares `pub fn stderr() -> *mut dyn Write $ Console`, returning the covering provider's `stderr()`.
3. r[std-io.output.requirement] Obtaining either writer requires a covering `Console` provider. Error: `missing-requirement`.

See also: [Standard Output Bytes](console.md#standard-output-bytes).


## Seeking

`Seek` changes a stream's logical byte position without reading its bytes.
It follows Rust's `Seek`, including buffering and bounded `Take` windows.

```text type-fragment
pub enum SeekFrom:
    Start(position: u64)
    End(offset: i64)
    Current(offset: i64)

pub trait Seek:
    fn seek!(&mut self, from: SeekFrom) -> Result[u64, IoError]
    fn rewind!(&mut self) -> Result[void, IoError]
    fn stream_position!(&mut self) -> Result[u64, IoError]
```

```text complete
use std.io.{BufReader, Cursor, IoError, Read, Seek}

fn last_byte!() -> Result[List[u8], IoError]:
    let mut reader = BufReader::new(Cursor::new([1, 2, 3]))
    _ := reader.seek!(.End(-1))?
    reader.read!(1)
```

1. r[std-io.seek.decl] `std.io` declares `SeekFrom` and the `Seek` trait above, with positions measured in bytes.
2. r[std-io.seek.origins] `Start` is absolute; `End` and `Current` add their signed offsets to the stream length and logical position, respectively.
3. r[std-io.seek.helpers] The default `rewind!` seeks to `Start(0)` and returns `.Ok(())`; the default `stream_position!` seeks by `Current(0)`.
4. r[std-io.seek.cursor] `Cursor.seek!` accepts past-end positions and returns `Other` without mutation for a negative or overflowing target.
5. r[std-io.seek.empty] `Empty` implements `Seek`, returning `.Ok(0)` for every origin and offset.
6. r[std-io.seek.forward] A mutable counted reference to a seekable value forwards `Seek`; `ByRef[R]` forwards it when `R` implements `Read` and `Seek`.
7. r[std-io.seek.buffer-reader] `BufReader[R]` implements `Seek` for `R < Read & Seek`, compensating current-relative offsets for unread bytes and discarding its buffer after success.
8. r[std-io.seek.buffer-position] `BufReader.stream_position!` subtracts unread bytes from the inner position without consuming or discarding them.
9. r[std-io.seek.buffer-relative] `BufReader.seek_relative!(offset: i64)` adjusts its buffered index without inner I/O when the target is inside the buffered chunk.
10. r[std-io.seek.buffer-writer] `BufWriter[W]` implements `Seek` for `W < Write & Seek`, draining pending bytes at the old position before seeking.
11. r[std-io.seek.buffer-errors] A buffered writer's drain error prevents its inner seek; a buffered reader's failed seek preserves unread bytes unless compensation already repositioned its source.
12. r[std-io.seek.take] `Take[R]` implements `Seek` for `R < Read & Seek`, using positions within its initial limit and rejecting targets outside that window.
13. r[std-io.seek.take-reset] `Take.set_limit` resets the window's length and logical position at the current inner position; `stream_position!` returns bytes consumed within that window.
14. r[std-io.seek.take-errors] A `Take` seek updates its remaining limit after each successful inner displacement, preserving completed progress when a later displacement fails.
15. r[std-io.seek.cost] `Take` performs at most three inner seeks per displacement; `BufReader` performs at most two and no inner read per seek.
16. r[std-io.seek.buffer-overflow] If compensating a current-relative offset overflows `i64`, `BufReader` first rewinds unread bytes and discards the buffer, then applies the original offset.

> **Why.** Rust's buffered seek algorithm preserves the logical position
> without narrowing full-width offsets. `Take` splits its displacement
> into at most three signed steps instead of imposing a smaller position limit.
