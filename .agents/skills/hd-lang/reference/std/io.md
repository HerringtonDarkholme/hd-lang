# Module `std.io`

Read and write bytes: the traits every stream shares, and tools to buffer
and copy them.

Use [`Read`] for a source of bytes and [`Write`] for a sink. Files, standard
input, network streams and in-memory buffers all implement them, so code
written against the traits works on any of them. [`Cursor`] is a stream over a
list of bytes, which makes it the way to test code that reads or writes.
[`BufReader`] adds line reading, [`BufWriter`] batches small writes, and [`copy!`]
moves everything from a source to a sink. To read a whole file at once, use
`std.fs.read_text`.

Most code needs only [`read_to_string!`] or [`read_exact!`] on a reader,
[`Write.write`] on a writer, and [`BufReader.read_line`] for text lines.

## Examples

```hd
use std.io.{BufReader, Cursor, Read, Write}

fn first_line!(source: Cursor) -> string:
    let mut reader = BufReader::new(source)
    reader.read_line!().unwrap().unwrap_or("").trim_end()

assert_equal(first_line!(Cursor::new("alpha\nbeta\n".to_utf8())), "alpha")

let mut out = Cursor::new([])
out.write!("hi".to_utf8()).unwrap()
assert_equal(out.into_inner(), [104, 105])
```

<a id="ByRef"></a>
## `ByRef`

```hd
pub struct ByRef[R < Read]:
    # private fields omitted
```

A forwarding reader retaining a concrete counted cursor.

<a id="DynRead"></a>
## `DynRead`

```hd
pub struct DynRead:
    # private fields omitted
```

A forwarding reader retaining an erased counted cursor.

<a id="Empty"></a>
## `Empty`

```hd
pub struct Empty
```

A reader that is always at the end, and a writer that discards everything.

Use it where an API needs a reader or writer and you have nothing to give.

### Examples

```hd
use std.io.{Read, empty}

let mut nothing = empty()
assert_equal(nothing.read!(8), .Ok([]))
```

<a id="Sink"></a>
## `Sink`

```hd
pub struct Sink
```

A writer that accepts bytes and throws them away.

Use it to run code that writes while ignoring its output, or to count with
[`copy!`] without storing.

### Examples

```hd
use std.io.{Write, sink}

let mut out = sink()
assert_equal(out.write!([1, 2, 3]), .Ok(()))
```

<a id="Take"></a>
## `Take`

```hd
pub struct Take[R < Read]:
    # private fields omitted
```

A reader limited to a number of bytes, from [`Read.take`].

Read [`Take.limit`] to see how many bytes are still allowed, and [`Take.set_limit`] to
change it.

### Examples

```hd
use std.io.{Cursor, Read}

let mut limited = Cursor::new([1, 2, 3]).take(2)
assert_equal(limited.limit(), 2)
assert_equal(limited.read_to_end!(), .Ok([1, 2]))
assert_equal(limited.limit(), 0)
```

`impl[R < Read] Take[R]`

<h3 id="Take.limit"><code>pub fn limit(&amp;self) -&gt; u64</code></h3>

Returns how many more bytes the reader will give.

#### Examples

```hd
use std.io.{Cursor, Read}

assert_equal(Cursor::new([1]).take(5).limit(), 5)
```

<h3 id="Take.set_limit"><code>pub fn set_limit(&amp;mut self, limit: u64) -&gt; void</code></h3>

Sets how many more bytes the reader will give, without moving the inner
reader.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut limited = Cursor::new([1, 2, 3]).take(1)
limited.set_limit(3)
assert_equal(limited.read_to_end!(), .Ok([1, 2, 3]))
```

<h3 id="Take.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

<a id="Chain"></a>
## `Chain`

```hd
pub struct Chain[A < Read, B < Read]:
    # private fields omitted
```

A reader that reads one source and then another, from [`Read.chain`].

### Examples

```hd
use std.io.{Cursor, Read}

let mut joined = Cursor::new([1]).chain(Cursor::new([2]))
assert_equal(joined.read_to_end!(), .Ok([1, 2]))
```

`impl[A < Read, B < Read] Chain[A, B]`

<h3 id="Chain.into_inner"><code>pub fn into_inner(self) -&gt; (A, B)</code></h3>

<a id="Bytes"></a>
## `Bytes`

```hd
pub struct Bytes[R < Read]:
    # private fields omitted
```

A cursor that yields single bytes, from [`Read.bytes`].

Call `next!` for each byte. It returns `.None` at the end of input.

### Examples

```hd
use std.io.{Cursor, Read}

let mut bytes = Cursor::new([5]).bytes()
assert_equal(bytes.next!(), .Some(.Ok(5)))
assert_equal(bytes.next!(), .None)
```

`impl[R < Read] Bytes[R]`

<h3 id="Bytes.next"><code>pub fn next!(&amp;mut self) -&gt; Result[u8, IoError]?</code></h3>

Returns the next byte, an error, or `.None` at the end of input.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut bytes = Cursor::new([1]).bytes()
assert_equal(bytes.next!(), .Some(.Ok(1)))
assert_equal(bytes.next!(), .None)
```

<a id="Cursor"></a>
## `Cursor`

```hd
pub struct Cursor:
    # private fields omitted
```

A stream over bytes in memory, readable and writable.

Use it to test code that reads or writes a stream, or to treat a list of
bytes as one. [`Read.read`] takes the next bytes, [`Write.write`] overwrites at the
position and grows the buffer at the end, and [`Seek`] moves the position.
`into_inner` gives the bytes back.

### Examples

```hd
use std.io.{Cursor, Read, Write}

let mut stream = Cursor::new([1, 2, 3])
assert_equal(stream.read!(2), .Ok([1, 2]))
stream.write!([9, 9]).unwrap()
assert_equal(stream.into_inner(), [1, 2, 9, 9])
```

`impl Cursor`

<h3 id="Cursor.new"><code>pub fn new(bytes: List[u8]) -&gt; Cursor</code></h3>

Returns a stream over `bytes`, positioned at the start.

#### Examples

```hd
use std.io.Cursor

let stream = Cursor::new([1, 2])
assert_equal(stream.position(), 0)
```

<h3 id="Cursor.position"><code>pub fn position(&amp;self) -&gt; u64</code></h3>

Returns the current byte position, which may be past the end.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut stream = Cursor::new([1, 2, 3])
stream.read!(2).unwrap()
assert_equal(stream.position(), 2)
```

<h3 id="Cursor.set_position"><code>pub fn set_position(&amp;mut self, position: u64) -&gt; void</code></h3>

Sets the byte position without reading or writing.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut stream = Cursor::new([1, 2, 3])
stream.set_position(2)
assert_equal(stream.read_to_end!(), .Ok([3]))
```

<h3 id="Cursor.into_inner"><code>pub fn into_inner(self) -&gt; List[u8]</code></h3>

Returns the bytes, including anything written.

#### Examples

```hd
use std.io.{Cursor, Write}

let mut stream = Cursor::new([])
stream.write!([4, 5]).unwrap()
assert_equal(stream.into_inner(), [4, 5])
```

<a id="BufReader"></a>
## `BufReader`

```hd
pub struct BufReader[R < Read]:
    # private fields omitted
```

A reader with a buffer, for reading lines and delimited records.

It reads the inner source a chunk at a time and hands out lines with their
endings ([`BufReader.read_line`], [`BufReader.lines`]) or byte records ([`BufReader.read_until`], [`BufReader.split`]).
Wrap a file or a socket in one when you read it line by line, since many
small reads are slow.

### Examples

```hd
use std.io.{BufReader, Cursor}

let mut reader = BufReader::new(Cursor::new("a\nb\n".to_utf8()))
assert_equal(reader.read_line!(), .Ok(.Some("a\n")))
assert_equal(reader.read_line!(), .Ok(.Some("b\n")))
assert_equal(reader.read_line!(), .Ok(.None))
```

`impl[R < Read] BufReader[R]`

<h3 id="BufReader.new"><code>pub fn new(inner: R) -&gt; BufReader[R]</code></h3>

Returns a reader over `inner` that reads 8 KiB at a time.

<h3 id="BufReader.with_capacity"><code>pub fn with_capacity(capacity: usize, inner: R) -&gt; BufReader[R]</code></h3>

Returns a buffered reader that reads at most `capacity` bytes at a time.

#### Examples

```hd
use std.io.{BufReader, Cursor, Read}

let mut reader = BufReader::with_capacity(2, Cursor::new([1, 2, 3]))
assert_equal(reader.read_to_end!(), .Ok([1, 2, 3]))
```

<h3 id="BufReader.read_until"><code>pub fn read_until!(&amp;mut self, byte: u8) -&gt; Result[List[u8], IoError]</code></h3>

Reads through the next `byte`, including it.

An empty result means the end of input. Use it for records ended by a
delimiter other than a newline.

#### Examples

```hd
use std.io.{BufReader, Cursor}

let mut reader = BufReader::new(Cursor::new("a;b".to_utf8()))
assert_equal(reader.read_until!(59), .Ok("a;".to_utf8()))
assert_equal(reader.read_until!(59), .Ok("b".to_utf8()))
```

<h3 id="BufReader.split"><code>pub fn split(self, byte: u8) -&gt; Split[R]</code></h3>

Returns a cursor over the records between `byte` delimiters, delimiters
removed.

#### Examples

```hd
use std.io.{BufReader, Cursor}

let mut records = BufReader::new(Cursor::new("a;b".to_utf8())).split(59)
assert_equal(records.next!(), .Some(.Ok("a".to_utf8())))
assert_equal(records.next!(), .Some(.Ok("b".to_utf8())))
```

<h3 id="BufReader.read_line"><code>pub fn read_line!(&amp;mut self) -&gt; Result[string?, IoError]</code></h3>

Reads the next line, keeping its ending, or returns `.None` at the end
of input.

The ending is `\n` or `\r\n` as it was read. Call `trim_end` on the line
to remove it.

#### Errors

Returns `IoError.InvalidUtf8` when the line is not valid text.

#### Examples

```hd
use std.io.{BufReader, Cursor}

let mut reader = BufReader::new(Cursor::new("one\r\ntwo".to_utf8()))
assert_equal(reader.read_line!(), .Ok(.Some("one\r\n")))
assert_equal(reader.read_line!(), .Ok(.Some("two")))
assert_equal(reader.read_line!(), .Ok(.None))
```

<h3 id="BufReader.read_lines"><code>pub fn read_lines!(&amp;mut self) -&gt; Result[List[string], IoError]</code></h3>

Reads all remaining lines into a list, each with its ending.

It holds the whole input in memory. For a large stream, loop on
[`BufReader.read_line`].

#### Examples

```hd
use std.io.{BufReader, Cursor}

let mut reader = BufReader::new(Cursor::new("a\nb\n".to_utf8()))
assert_equal(reader.read_lines!(), .Ok(["a\n", "b\n"]))
```

<h3 id="BufReader.lines"><code>pub fn lines(self) -&gt; Lines[R]</code></h3>

Returns a cursor over the remaining lines, each with its ending.

#### Examples

```hd
use std.io.{BufReader, Cursor}

let mut lines = BufReader::new(Cursor::new("a\nb".to_utf8())).lines()
assert_equal(lines.next!(), .Some(.Ok("a\n")))
assert_equal(lines.next!(), .Some(.Ok("b")))
assert_equal(lines.next!(), .None)
```

<h3 id="BufReader.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

Returns the reader `inner`; bytes still in the buffer are dropped.

`impl[R < Read & Seek] BufReader[R]`

<h3 id="BufReader.seek_relative"><code>pub fn seek_relative!(&amp;mut self, offset: i64) -&gt; Result[void, IoError]</code></h3>

Moves within the buffered chunk without seeking or reading the inner stream.

<a id="Lines"></a>
## `Lines`

```hd
pub struct Lines[R < Read]:
    # private fields omitted
```

The lines of a [`BufReader`], each with its line ending: `next!` returns the next one, or `.None` at the end of input.

`impl[R < Read] Lines[R]`

<h3 id="Lines.next"><code>pub fn next!(&amp;mut self) -&gt; Result[string, IoError]?</code></h3>

Returns the next line, its failure, or `.None` at the end of input.

<a id="Split"></a>
## `Split`

```hd
pub struct Split[R < Read]:
    # private fields omitted
```

Byte records from a buffered reader; each record excludes its delimiter.

`impl[R < Read] Split[R]`

<h3 id="Split.next"><code>pub fn next!(&amp;mut self) -&gt; Result[List[u8], IoError]?</code></h3>

Returns the next record, a read error, or None at EOF.

<a id="BufWriter"></a>
## `BufWriter`

```hd
pub struct BufWriter[W < Write]:
    # private fields omitted
```

A writer that batches small writes into larger ones.

Wrap a file or a socket in one when you write many small pieces, since each
direct write may be a slow call. Bind it with `using!` so pending bytes are
flushed when the block ends, or call [`Write.flush`] yourself. It is shared: copies
refer to the same buffer.

### Examples

```hd
use std.io.{BufWriter, Cursor, Write}

writer := BufWriter::new(Cursor::new([]))
writer.write!([1]).unwrap()
writer.write!([2]).unwrap()
writer.flush!().unwrap()
```

`impl[W < Write] BufWriter[W]`

<h3 id="BufWriter.new"><code>pub fn new(inner: W) -&gt; *mut BufWriter[W]</code></h3>

Returns a shared writer with an 8 KiB buffer over `inner`.

#### Examples

```hd
use std.io.{BufWriter, Cursor, Write}

writer := BufWriter::new(Cursor::new([]))
writer.write!([7]).unwrap()
writer.flush!().unwrap()
```

<h3 id="BufWriter.with_capacity"><code>pub fn with_capacity(capacity: usize, inner: W) -&gt; *mut BufWriter[W]</code></h3>

Returns a shared writer with a buffer of `capacity` bytes over `inner`.

With capacity zero, every write goes straight to `inner`.

#### Examples

```hd
use std.io.{BufWriter, Cursor, Write}

writer := BufWriter::with_capacity(0, Cursor::new([]))
writer.write!([7]).unwrap()
```

<a id="IoError"></a>
## `IoError`

```hd
@error
pub enum IoError:
    @error("the reader is closed")
    Closed
    @error("access to ${subject} is not granted")
    NotGranted(subject: string)
    @error("invalid UTF-8")
    InvalidUtf8
    @error("$message")
    Other(message: string)
    @error("invalid data: $message")
    InvalidData(message: string)
    @error("unexpected end of input")
    UnexpectedEof
    @error("$message")
    NotFound(message: string)
    @error("$message")
    PermissionDenied(message: string)
    @error("$message")
    Interrupted(message: string)
    @error("$message")
    WouldBlock(message: string)
    @error("$message")
    TimedOut(message: string)
```

Why a read, write or flush failed.

The common cases have their own variants: `Closed`, `NotGranted(subject)`,
`InvalidUtf8` for text that is not valid, `InvalidData(message)` for bytes
that are not what the reader expected, and `UnexpectedEof` when input ends
too soon. Operating-system failures such as a missing file or a full disk
arrive with a classified variant and a message. Match on the variants you
handle and let the rest propagate with `?`.

### Examples

```hd
use std.io.{Cursor, IoError, Read}

let mut source = Cursor::new([1, 2])
assert_equal(source.read_exact!(3), .Err(IoError.UnexpectedEof))
```

<a id="SeekFrom"></a>
## `SeekFrom`

```hd
pub enum SeekFrom:
    Start(position: u64)
    End(offset: i64)
    Current(offset: i64)
```

A position to seek to: an absolute offset, or a signed distance from the end
or the current position.

### Examples

```hd
use std.io.{Cursor, Seek, SeekFrom}

let mut source = Cursor::new([1, 2, 3, 4])
assert_equal(source.seek!(SeekFrom.End(-1)), .Ok(3))
assert_equal(source.seek!(SeekFrom.Start(1)), .Ok(1))
```

<a id="Read"></a>
## `Read`

```hd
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

A source of bytes read in chunks.

`read!(max)` returns up to `max` bytes, at least one until the end, and an
empty list at the end of input. It may return fewer bytes than you asked
for, so use [`read_exact!`] when you need a fixed amount, [`read_to_end!`] for
all of it, and [`read_to_string!`] for text. `take`, `chain` and `bytes` adapt
a reader. Implement only [`Read.read`]; the rest come with it.

### Examples

```hd
use std.io.{Cursor, Read}

let mut source = Cursor::new("hello".to_utf8())
assert_equal(source.read!(3).unwrap(), "hel".to_utf8())
assert_equal(source.read_to_string!(), .Ok("lo"))
assert_equal(source.read!(3), .Ok([]))
```

<h3 id="Read.read"><code>fn read!(&amp;mut self, max: usize) -&gt; Result[List[u8], IoError]</code></h3>

<h3 id="Read.read_exact"><code>fn read_exact!(&amp;mut self, count: usize) -&gt; Result[List[u8], IoError]</code></h3>

Reads exactly `count` bytes, retrying until it has them.

Use it for fixed-size headers and records.

#### Errors

Returns `IoError.UnexpectedEof` when the input ends first.

#### Examples

```hd
use std.io.{Cursor, IoError, Read}

let mut source = Cursor::new([1, 2, 3, 4])
assert_equal(source.read_exact!(2), .Ok([1, 2]))
assert_equal(source.read_exact!(5), .Err(IoError.UnexpectedEof))
```

<h3 id="Read.read_to_end"><code>fn read_to_end!(&amp;mut self) -&gt; Result[List[u8], IoError]</code></h3>

Reads every remaining byte.

It holds the whole input in memory, so for a very large stream read in
chunks with [`Read.read`] instead.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut source = Cursor::new([1, 2, 3])
assert_equal(source.read_to_end!(), .Ok([1, 2, 3]))
```

<h3 id="Read.read_to_string"><code>fn read_to_string!(&amp;mut self) -&gt; Result[string, IoError]</code></h3>

Reads all remaining bytes as UTF-8 text.

#### Errors

Returns `IoError.InvalidUtf8` when the bytes are not valid text; use
[`read_to_end!`] for data that may be binary.

#### Examples

```hd
use std.io.{Cursor, IoError, Read}

let mut text = Cursor::new("caf\u{e9}".to_utf8())
assert_equal(text.read_to_string!(), .Ok("caf\u{e9}"))
let mut bad = Cursor::new([255, 254])
assert_equal(bad.read_to_string!(), .Err(IoError.InvalidUtf8))
```

<h3 id="Read.by_ref"><code>fn by_ref(*mut self) -&gt; ByRef[Self]</code></h3>

Retains this counted reader so adapters share its cursor.

<h3 id="Read.take"><code>fn take(self, limit: u64) -&gt; Take[Self]</code></h3>

Returns a reader that stops after `limit` more bytes.

Use it to bound how much untrusted input you accept.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut limited = Cursor::new([1, 2, 3, 4, 5]).take(3)
assert_equal(limited.read_to_end!(), .Ok([1, 2, 3]))
```

<h3 id="Read.chain"><code>fn chain[R &lt; Read](self, next: R) -&gt; Chain[Self, R]</code></h3>

Returns a reader that reads this one to its end, then `next`.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut both = Cursor::new([1, 2]).chain(Cursor::new([3]))
assert_equal(both.read_to_end!(), .Ok([1, 2, 3]))
```

<h3 id="Read.bytes"><code>fn bytes(self) -&gt; Bytes[Self]</code></h3>

Returns a cursor that yields one byte at a time with `next!`.

For anything larger than a few bytes, read in chunks.

#### Examples

```hd
use std.io.{Cursor, Read}

let mut bytes = Cursor::new([7, 8]).bytes()
assert_equal(bytes.next!(), .Some(.Ok(7)))
assert_equal(bytes.next!(), .Some(.Ok(8)))
assert_equal(bytes.next!(), .None)
```

<a id="Write"></a>
## `Write`

```hd
pub trait Write:
    fn write!(&mut self, bytes: List[u8]) -> Result[void, IoError]
    fn flush!(&mut self) -> Result[void, IoError]
```

A sink of bytes.

`write!(bytes)` writes every byte or fails, waiting while the sink is full.
[`Write.flush`] waits until everything written so far has reached its destination,
which matters for a buffered sink. Implement [`Write.write`]; `flush!` has a
default that does nothing for sinks without a buffer.

### Examples

```hd
use std.io.{Cursor, Write}

let mut out = Cursor::new([])
out.write!([1, 2]).unwrap()
out.write!([3]).unwrap()
out.flush!().unwrap()
assert_equal(out.into_inner(), [1, 2, 3])
```

<h3 id="Write.write"><code>fn write!(&amp;mut self, bytes: List[u8]) -&gt; Result[void, IoError]</code></h3>

Writes all of `bytes`, or fails with the first error.

A buffered writer may hold the bytes until `Write.flush` or until its
buffer fills.

<h3 id="Write.flush"><code>fn flush!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Waits until every byte written so far has reached the destination.

Call it before you rely on the data being visible elsewhere. A sink that
keeps no buffer returns at once.

#### Examples

```hd
use std.io.{Cursor, Write}

let mut out = Cursor::new([])
out.write!([9]).unwrap()
assert_equal(out.flush!(), .Ok(()))
```

<a id="Seek"></a>
## `Seek`

```hd
pub trait Seek:
    fn seek!(&mut self, from: SeekFrom) -> Result[u64, IoError]
    fn rewind!(&mut self) -> Result[void, IoError]
    fn stream_position!(&mut self) -> Result[u64, IoError]
```

A stream with a position you can move.

`seek!(from)` moves to a position and returns the new offset from the start.
[`Seek.rewind`] goes back to the beginning and [`Seek.stream_position`] reports where
you are. Seeking past the end is allowed; a read there returns nothing.

### Examples

```hd
use std.io.{Cursor, Read, Seek, SeekFrom}

let mut source = Cursor::new("hello".to_utf8())
source.seek!(SeekFrom.Start(2)).unwrap()
assert_equal(source.read_to_string!(), .Ok("llo"))
source.rewind!().unwrap()
assert_equal(source.stream_position!(), .Ok(0))
```

<h3 id="Seek.seek"><code>fn seek!(&amp;mut self, from: SeekFrom) -&gt; Result[u64, IoError]</code></h3>

<h3 id="Seek.rewind"><code>fn rewind!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Seeks to the beginning.

<h3 id="Seek.stream_position"><code>fn stream_position!(&amp;mut self) -&gt; Result[u64, IoError]</code></h3>

Returns the logical position, accounting for any unread buffer.

<a id="ReadAt"></a>
## `ReadAt`

```hd
pub trait ReadAt:
    fn read_at!(&self, offset: u64, max: usize) -> Result[List[u8], IoError]
    fn size!(&self) -> Result[u64, IoError]
```

A source you can read at any offset, without a moving position.

`read_at!(offset, max)` returns up to `max` bytes from `offset`, and [`ReadAt.size`]
is the total length. Because nothing moves, several readers can use one
source at once.

### Examples

```hd
use std.io.{Cursor, ReadAt}

source := Cursor::new([10, 20, 30, 40])
assert_equal(source.read_at!(1, 2), .Ok([20, 30]))
assert_equal(source.size!(), .Ok(4))
```

<h3 id="ReadAt.read_at"><code>fn read_at!(&amp;self, offset: u64, max: usize) -&gt; Result[List[u8], IoError]</code></h3>

<h3 id="ReadAt.size"><code>fn size!(&amp;self) -&gt; Result[u64, IoError]</code></h3>

<a id="empty"></a>
## `empty`

```hd
pub fn empty() -> Empty
```

Returns a reader that is always at the end of input.

### Examples

```hd
use std.io.{Read, empty}

assert_equal(empty().read_to_end!(), .Ok([]))
```

<a id="sink"></a>
## `sink`

```hd
pub fn sink() -> Sink
```

Returns a writer that discards every byte.

### Examples

```hd
use std.io.{Cursor, copy, sink}

let mut source = Cursor::new([1, 2, 3])
let mut out = sink()
assert_equal(copy!(&mut source, &mut out), .Ok(3))
```

<a id="read_to_end"></a>
## `read_to_end`

```hd
pub fn read_to_end![R < Read](source: &mut R) -> Result[List[u8], IoError]
```

Reads `source` to its end and returns every byte.

It does the same as the `read_to_end!` method, as a free function.

### Examples

```hd
use std.io.{Cursor, read_to_end}

let mut source = Cursor::new([1, 2])
assert_equal(read_to_end!(&mut source), .Ok([1, 2]))
```

<a id="read_exact"></a>
## `read_exact`

```hd
pub fn read_exact![R < Read](source: &mut R, count: usize) -> Result[List[u8], IoError]
```

Reads exactly `count` bytes without reading past them.

### Errors

Returns `IoError.UnexpectedEof` when the input ends first.

### Examples

```hd
use std.io.{Cursor, read_exact}

let mut source = Cursor::new([1, 2, 3])
assert_equal(read_exact!(&mut source, 2), .Ok([1, 2]))
```

<a id="read_to_string"></a>
## `read_to_string`

```hd
pub fn read_to_string![R < Read](source: &mut R) -> Result[string, IoError]
```

Reads the remaining bytes as UTF-8 text.

### Errors

Returns `IoError.InvalidUtf8` when the bytes are not valid text.

### Examples

```hd
use std.io.{Cursor, read_to_string}

let mut source = Cursor::new("ok".to_utf8())
assert_equal(read_to_string!(&mut source), .Ok("ok"))
```

<a id="copy"></a>
## `copy`

```hd
pub fn copy![R < Read, W < Write](source: &mut R, sink: &mut W) -> Result[u64, IoError]
```

Copies every byte from `source` to `sink`, flushes it, and returns the
count.

Use it to move data between streams, such as a file to a socket, without
holding it all in memory.

### Errors

Returns the first [`IoError`] from reading or writing.

### Examples

```hd
use std.io.{Cursor, copy}

let mut source = Cursor::new([1, 2, 3])
let mut target = Cursor::new([])
assert_equal(copy!(&mut source, &mut target), .Ok(3))
assert_equal(target.into_inner(), [1, 2, 3])
```

<a id="write_lines"></a>
## `write_lines`

```hd
pub fn write_lines![W < Write, I < Iterable[string]](
    sink: &mut W,
    lines: I,
) -> Result[void, IoError]
```

Writes strings verbatim, without adding endings or flushing; endings belong to the caller.
Use `line.trim_end()` to remove trailing whitespace before writing.

<a id="write_fmt"></a>
## `write_fmt`

```hd
pub fn write_fmt![W < Write, T < Display](sink: &mut W, value: T) -> Result[void, IoError]
```

Writes a value's display text without implicitly flushing the sink.

<a id="stdout"></a>
## `stdout`

```hd
pub fn stdout() -> *mut dyn Write $ Console
```

The covering Console provider's exact-byte standard-output writer.

<a id="stderr"></a>
## `stderr`

```hd
pub fn stderr() -> *mut dyn Write $ Console
```

The covering Console provider's exact-byte standard-error writer.

Reference: [std.io](https://herringtondarkholme.github.io/hd-lang/std/io.html)
