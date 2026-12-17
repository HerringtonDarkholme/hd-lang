# Module `std.io`

Byte streams: the traits `Read` and `Write`, `IoError`, `Cursor`, buffered readers and writers, and `copy!`.

<a id="ByRef"></a>
## `ByRef`

```hd
pub struct ByRef[R < Read]:
    # private fields omitted
```

A forwarding reader retaining a concrete counted cursor.
See [std-io.read.by-ref](spec/std/io.md#r-std-io.read.by-ref).

<a id="DynRead"></a>
## `DynRead`

```hd
pub struct DynRead:
    # private fields omitted
```

A forwarding reader retaining an erased counted cursor.
See [std-io.read.adapters.erased](spec/std/io.md#r-std-io.read.adapters.erased).

<a id="Empty"></a>
## `Empty`

```hd
pub struct Empty
```

An always-exhausted reader that also discards every byte written.
See [std-io.empty.decl](spec/std/io.md#r-std-io.empty.decl).

<a id="Sink"></a>
## `Sink`

```hd
pub struct Sink
```

A state-free writer that discards every byte written.
See [std-io.sink.decl](spec/std/io.md#r-std-io.sink.decl).

<a id="Take"></a>
## `Take`

```hd
pub struct Take[R < Read]:
    # private fields omitted
```

An owned reader with a replaceable remaining-byte limit.
See [std-io.take.decl](spec/std/io.md#r-std-io.take.decl).

`impl Take`

<h3 id="Take.limit"><code>pub fn limit(&amp;self) -&gt; u64</code></h3>

Returns the number of bytes this adapter still permits.
See [std-io.take.limit](spec/std/io.md#r-std-io.take.limit).

<h3 id="Take.set_limit"><code>pub fn set_limit(&amp;mut self, limit: u64) -&gt; void</code></h3>

Replaces the remaining-byte limit without changing the inner cursor.
See [std-io.take.limit](spec/std/io.md#r-std-io.take.limit).

<h3 id="Take.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

<a id="Chain"></a>
## `Chain`

```hd
pub struct Chain[A < Read, B < Read]:
    # private fields omitted
```

An owned pair of readers, read in order.
See [std-io.chain.decl](spec/std/io.md#r-std-io.chain.decl).

`impl Chain`

<h3 id="Chain.into_inner"><code>pub fn into_inner(self) -&gt; (A, B)</code></h3>

<a id="Bytes"></a>
## `Bytes`

```hd
pub struct Bytes[R < Read]:
    # private fields omitted
```

An owned cursor yielding single bytes, errors, or the end of input.
See [std-io.bytes.decl](spec/std/io.md#r-std-io.bytes.decl).

`impl Bytes`

<h3 id="Bytes.next"><code>pub fn next!(&amp;mut self) -&gt; Result[u8, IoError]?</code></h3>

<a id="Cursor"></a>
## `Cursor`

```hd
pub struct Cursor:
    # private fields omitted
```

The `Read` source and `Write` sink over bytes in memory: each `read!` returns the next bytes, at most `max`, then an empty list; each `write!` writes at the position.
See [std-io.cursor.decl](spec/std/io.md#r-std-io.cursor.decl) and [std-io.cursor.clone](spec/std/io.md#r-std-io.cursor.clone).

`impl Cursor`

<h3 id="Cursor.new"><code>pub fn new(bytes: List[u8]) -&gt; Cursor</code></h3>

Returns the source that reads `bytes` from the start.
See [std-io.cursor.decl](spec/std/io.md#r-std-io.cursor.decl).

<h3 id="Cursor.position"><code>pub fn position(&amp;self) -&gt; u64</code></h3>

The current u64 byte position, which may lie past the end.
See [std-io.cursor.position-u64](spec/std/io.md#r-std-io.cursor.position-u64).

<h3 id="Cursor.set_position"><code>pub fn set_position(&amp;mut self, position: u64) -&gt; void</code></h3>

Sets the byte position without reading, writing or changing the buffer.
See [std-io.cursor.set-position](spec/std/io.md#r-std-io.cursor.set-position).

<h3 id="Cursor.into_inner"><code>pub fn into_inner(self) -&gt; List[u8]</code></h3>

Returns the bytes, those written included.
See [std-io.cursor.into-inner](spec/std/io.md#r-std-io.cursor.into-inner).

<a id="BufReader"></a>
## `BufReader`

```hd
pub struct BufReader[R < Read]:
    # private fields omitted
```

A `Read` source with a buffer: it reads `inner` a chunk at a time and hands out lines, line endings kept, or bytes.
See [std-io.buf-reader.decl](spec/std/io.md#r-std-io.buf-reader.decl).

`impl BufReader`

<h3 id="BufReader.new"><code>pub fn new(inner: R) -&gt; BufReader[R]</code></h3>

Returns a reader over `inner` that reads 8 KiB at a time.
See [std-io.buf-reader.decl](spec/std/io.md#r-std-io.buf-reader.decl).

<h3 id="BufReader.with_capacity"><code>pub fn with_capacity(capacity: usize, inner: R) -&gt; BufReader[R]</code></h3>

Returns a reader over `inner` that reads at most `capacity` bytes at a time.
See [std-io.buf-reader.capacity](spec/std/io.md#r-std-io.buf-reader.capacity).

<h3 id="BufReader.read_until"><code>pub fn read_until!(&amp;mut self, byte: u8) -&gt; Result[List[u8], IoError]</code></h3>

Reads through the next delimiter byte, including it; an empty result means EOF.
See [std-io.buf-reader.read-until](spec/std/io.md#r-std-io.buf-reader.read-until).

<h3 id="BufReader.split"><code>pub fn split(self, byte: u8) -&gt; Split[R]</code></h3>

Returns an owned cursor over byte records with their delimiters removed.
See [std-io.buf-reader.split](spec/std/io.md#r-std-io.buf-reader.split).

<h3 id="BufReader.read_line"><code>pub fn read_line!(&amp;mut self) -&gt; Result[string?, IoError]</code></h3>

Returns the next line with its line ending as read, `\n` or `\r\n`, or `.None` at the end of input.
See [std-io.buf-reader.read-line](spec/std/io.md#r-std-io.buf-reader.read-line).

<h3 id="BufReader.read_lines"><code>pub fn read_lines!(&amp;mut self) -&gt; Result[List[string], IoError]</code></h3>

Collects the remaining lines with their endings kept; endings belong to the caller.
Use `line.trim_end()` to remove trailing whitespace, including its ending.
See [std-io.read-lines.decl](spec/std/io.md#r-std-io.read-lines.decl).

<h3 id="BufReader.lines"><code>pub fn lines(self) -&gt; Lines[R]</code></h3>

Returns the cursor over the remaining lines, each with its line ending, as `read_line!` reads them.
See [std-io.buf-reader.lines](spec/std/io.md#r-std-io.buf-reader.lines).

<h3 id="BufReader.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

Returns the reader `inner`; bytes still in the buffer are dropped.
See [std-io.buf-reader.into-inner](spec/std/io.md#r-std-io.buf-reader.into-inner).

<h3 id="BufReader.seek_relative"><code>pub fn seek_relative!(&amp;mut self, offset: i64) -&gt; Result[void, IoError]</code></h3>

Moves within the buffered chunk without seeking or reading the inner stream.
See [std-io.seek.buffer-relative](spec/std/io.md#r-std-io.seek.buffer-relative).

<a id="Lines"></a>
## `Lines`

```hd
pub struct Lines[R < Read]:
    # private fields omitted
```

The lines of a `BufReader`, each with its line ending: `next!` returns the next one, or `.None` at the end of input.
See [std-io.buf-reader.lines](spec/std/io.md#r-std-io.buf-reader.lines).

`impl Lines`

<h3 id="Lines.next"><code>pub fn next!(&amp;mut self) -&gt; Result[string, IoError]?</code></h3>

Returns the next line, its failure, or `.None` at the end of input.
See [std-io.buf-reader.lines](spec/std/io.md#r-std-io.buf-reader.lines).

<a id="Split"></a>
## `Split`

```hd
pub struct Split[R < Read]:
    # private fields omitted
```

Byte records from a buffered reader; each record excludes its delimiter.
See [std-io.buf-reader.split](spec/std/io.md#r-std-io.buf-reader.split).

`impl Split`

<h3 id="Split.next"><code>pub fn next!(&amp;mut self) -&gt; Result[List[u8], IoError]?</code></h3>

Returns the next record, a read error, or None at EOF.
See [std-io.buf-reader.split-next](spec/std/io.md#r-std-io.buf-reader.split-next).

<a id="BufWriter"></a>
## `BufWriter`

```hd
pub struct BufWriter[W < Write]:
    # private fields omitted
```

A shared buffered writer; register it with `using!` or explicitly flush pending bytes.
See [std-io.buf-writer.decl](spec/std/io.md#r-std-io.buf-writer.decl).

`impl BufWriter`

<h3 id="BufWriter.new"><code>pub fn new(inner: W) -&gt; *mut BufWriter[W]</code></h3>

Creates one shared writer with an 8 KiB buffer.
See [std-io.buf-writer.decl](spec/std/io.md#r-std-io.buf-writer.decl).

<h3 id="BufWriter.with_capacity"><code>pub fn with_capacity(capacity: usize, inner: W) -&gt; *mut BufWriter[W]</code></h3>

Creates one shared writer with the chosen capacity; zero forwards nonempty writes directly.
See [std-io.buf-writer.capacity](spec/std/io.md#r-std-io.buf-writer.capacity).

<a id="IoError"></a>
## `IoError`

```hd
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

The error of a byte read, write, or flush, including short input, invalid text, and classified operating-system failures.
See [std-io.error.categories](spec/std/io.md#r-std-io.error.categories).

<a id="SeekFrom"></a>
## `SeekFrom`

```hd
pub enum SeekFrom:
    Start(position: u64)
    End(offset: i64)
    Current(offset: i64)
```

An absolute position or a signed displacement from the end or current position.
See [std-io.seek.decl](spec/std/io.md#r-std-io.seek.decl).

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

A source of bytes read in chunks: `read!` returns at most `max` bytes, at least one before the end, and an empty list at the end of input.
See [std-io.read.adapters-decl](spec/std/io.md#r-std-io.read.adapters-decl).

<h3 id="Read.read_exact"><code>fn read_exact!(&amp;mut self, count: usize) -&gt; Result[List[u8], IoError]</code></h3>

Reads exactly `count` bytes, retrying interruptions; a short input returns `UnexpectedEof`.
See [std-io.exact.decl](spec/std/io.md#r-std-io.exact.decl).

<h3 id="Read.read_to_end"><code>fn read_to_end!(&amp;mut self) -&gt; Result[List[u8], IoError]</code></h3>

Reads every remaining byte, retrying interruptions.
See [std-io.read-to-end.retry-interrupted](spec/std/io.md#r-std-io.read-to-end.retry-interrupted).

<h3 id="Read.read_to_string"><code>fn read_to_string!(&amp;mut self) -&gt; Result[string, IoError]</code></h3>

Reads all remaining bytes as UTF-8, returning `InvalidUtf8` for invalid text.
See [std-io.read.text](spec/std/io.md#r-std-io.read.text).

<h3 id="Read.by_ref"><code>fn by_ref(*mut self) -&gt; ByRef[Self]</code></h3>

Retains this counted reader so adapters share its cursor.
See [std-io.read.by-ref](spec/std/io.md#r-std-io.read.by-ref).

<h3 id="Read.take"><code>fn take(self, limit: u64) -&gt; Take[Self]</code></h3>

Creates an owned reader limited to `limit` more bytes; use `by_ref()` to share a concrete counted cursor.
See [std-io.take.decl](spec/std/io.md#r-std-io.take.decl).

<h3 id="Read.chain"><code>fn chain[R &lt; Read](self, next: R) -&gt; Chain[Self, R]</code></h3>

Creates an owned reader that switches to `next` after this reader ends.
See [std-io.chain.decl](spec/std/io.md#r-std-io.chain.decl).

<h3 id="Read.bytes"><code>fn bytes(self) -&gt; Bytes[Self]</code></h3>

Creates an owned cursor returning one byte or error at a time.
See [std-io.bytes.decl](spec/std/io.md#r-std-io.bytes.decl).

<a id="Write"></a>
## `Write`

```hd
pub trait Write:
    fn write!(&mut self, bytes: List[u8]) -> Result[void, IoError]
    fn flush!(&mut self) -> Result[void, IoError]
```

A sink of bytes: `write!` writes every byte of `bytes` or fails, waiting while the sink is full.
See [std-io.write.decl](spec/std/io.md#r-std-io.write.decl).

<h3 id="Write.flush"><code>fn flush!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Waits until every byte written so far has reached the sink; a sink that keeps no buffer returns at once.
See [std-io.write.flush](spec/std/io.md#r-std-io.write.flush).

<a id="Seek"></a>
## `Seek`

```hd
pub trait Seek:
    fn seek!(&mut self, from: SeekFrom) -> Result[u64, IoError]
    fn rewind!(&mut self) -> Result[void, IoError]
    fn stream_position!(&mut self) -> Result[u64, IoError]
```

A byte stream with a checked u64 position.
See [std-io.seek.decl](spec/std/io.md#r-std-io.seek.decl).

<h3 id="Seek.rewind"><code>fn rewind!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Seeks to the beginning.
See [std-io.seek.helpers](spec/std/io.md#r-std-io.seek.helpers).

<h3 id="Seek.stream_position"><code>fn stream_position!(&amp;mut self) -&gt; Result[u64, IoError]</code></h3>

Returns the logical position, accounting for any unread buffer.
See [std-io.seek.helpers](spec/std/io.md#r-std-io.seek.helpers).

<a id="ReadAt"></a>
## `ReadAt`

```hd
pub trait ReadAt:
    fn read_at!(&self, offset: u64, max: usize) -> Result[List[u8], IoError]
    fn size!(&self) -> Result[u64, IoError]
```

A source read at any offset: `read_at!` returns at most `max` bytes from `offset`, fewer only at the end, and changes no position; `size!` is the number of bytes it holds.
See [std-io.read-at.decl](spec/std/io.md#r-std-io.read-at.decl).

<a id="empty"></a>
## `empty`

```hd
pub fn empty() -> Empty
```

Returns a state-free reader that is always at EOF.
See [std-io.empty.decl](spec/std/io.md#r-std-io.empty.decl).

<a id="sink"></a>
## `sink`

```hd
pub fn sink() -> Sink
```

Returns a writer that accepts bytes without retaining them.
See [std-io.sink.decl](spec/std/io.md#r-std-io.sink.decl).

<a id="read_to_end"></a>
## `read_to_end`

```hd
pub fn read_to_end![R < Read](source: &mut R) -> Result[List[u8], IoError]
```

Reads `source` to its end and returns every byte it read.
See [std-io.read-to-end.retry-interrupted](spec/std/io.md#r-std-io.read-to-end.retry-interrupted).

<a id="read_exact"></a>
## `read_exact`

```hd
pub fn read_exact![R < Read](source: &mut R, count: usize) -> Result[List[u8], IoError]
```

Reads exactly `count` bytes without reading past them, retrying interruptions.
See [std-io.exact.decl](spec/std/io.md#r-std-io.exact.decl).

<a id="read_to_string"></a>
## `read_to_string`

```hd
pub fn read_to_string![R < Read](source: &mut R) -> Result[string, IoError]
```

Reads the remaining bytes as strictly validated UTF-8 text.
See [std-io.read.text](spec/std/io.md#r-std-io.read.text).

<a id="copy"></a>
## `copy`

```hd
pub fn copy![R < Read, W < Write](source: &mut R, sink: &mut W) -> Result[u64, IoError]
```

Copies `source` into `sink` to the end of `source`, flushes `sink`, and returns the number of bytes copied.
See [std-io.copy](spec/std/io.md#r-std-io.copy).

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
See [std-io.write-lines.decl](spec/std/io.md#r-std-io.write-lines.decl).

<a id="write_fmt"></a>
## `write_fmt`

```hd
pub fn write_fmt![W < Write, T < Display](sink: &mut W, value: T) -> Result[void, IoError]
```

Writes a value's display text without implicitly flushing the sink.
See [std-io.write-fmt.decl](spec/std/io.md#r-std-io.write-fmt.decl).

<a id="stdout"></a>
## `stdout`

```hd
pub fn stdout() -> *mut dyn Write $ Console
```

The covering Console provider's exact-byte standard-output writer.
See [std-io.stdout.decl](spec/std/io.md#r-std-io.stdout.decl).

<a id="stderr"></a>
## `stderr`

```hd
pub fn stderr() -> *mut dyn Write $ Console
```

The covering Console provider's exact-byte standard-error writer.
See [std-io.stderr.decl](spec/std/io.md#r-std-io.stderr.decl).

Reference: [std.io](spec/std/io.md)
