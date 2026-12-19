# Module `std.io`

Byte streams: the traits `Read` and `Write`, `IoError`, `Cursor`, buffered readers and writers, and `copy!`.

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

An always-exhausted reader that also discards every byte written.

<a id="Sink"></a>
## `Sink`

```hd
pub struct Sink
```

A state-free writer that discards every byte written.

<a id="Take"></a>
## `Take`

```hd
pub struct Take[R < Read]:
    # private fields omitted
```

An owned reader with a replaceable remaining-byte limit.

`impl Take`

<h3 id="Take.limit"><code>pub fn limit(&amp;self) -&gt; u64</code></h3>

Returns the number of bytes this adapter still permits.

<h3 id="Take.set_limit"><code>pub fn set_limit(&amp;mut self, limit: u64) -&gt; void</code></h3>

Replaces the remaining-byte limit without changing the inner cursor.

<h3 id="Take.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

<a id="Chain"></a>
## `Chain`

```hd
pub struct Chain[A < Read, B < Read]:
    # private fields omitted
```

An owned pair of readers, read in order.

`impl Chain`

<h3 id="Chain.into_inner"><code>pub fn into_inner(self) -&gt; (A, B)</code></h3>

<a id="Bytes"></a>
## `Bytes`

```hd
pub struct Bytes[R < Read]:
    # private fields omitted
```

An owned cursor yielding single bytes, errors, or the end of input.

`impl Bytes`

<h3 id="Bytes.next"><code>pub fn next!(&amp;mut self) -&gt; Result[u8, IoError]?</code></h3>

<a id="Cursor"></a>
## `Cursor`

```hd
pub struct Cursor:
    # private fields omitted
```

The `Read` source and `Write` sink over bytes in memory: each `read!` returns the next bytes, at most `max`, then an empty list; each `write!` writes at the position.

`impl Cursor`

<h3 id="Cursor.new"><code>pub fn new(bytes: List[u8]) -&gt; Cursor</code></h3>

Returns the source that reads `bytes` from the start.

<h3 id="Cursor.position"><code>pub fn position(&amp;self) -&gt; u64</code></h3>

The current u64 byte position, which may lie past the end.

<h3 id="Cursor.set_position"><code>pub fn set_position(&amp;mut self, position: u64) -&gt; void</code></h3>

Sets the byte position without reading, writing or changing the buffer.

<h3 id="Cursor.into_inner"><code>pub fn into_inner(self) -&gt; List[u8]</code></h3>

Returns the bytes, those written included.

<a id="BufReader"></a>
## `BufReader`

```hd
pub struct BufReader[R < Read]:
    # private fields omitted
```

A `Read` source with a buffer: it reads `inner` a chunk at a time and hands out lines, line endings kept, or bytes.

`impl BufReader`

<h3 id="BufReader.new"><code>pub fn new(inner: R) -&gt; BufReader[R]</code></h3>

Returns a reader over `inner` that reads 8 KiB at a time.

<h3 id="BufReader.with_capacity"><code>pub fn with_capacity(capacity: usize, inner: R) -&gt; BufReader[R]</code></h3>

Returns a reader over `inner` that reads at most `capacity` bytes at a time.

<h3 id="BufReader.read_until"><code>pub fn read_until!(&amp;mut self, byte: u8) -&gt; Result[List[u8], IoError]</code></h3>

Reads through the next delimiter byte, including it; an empty result means EOF.

<h3 id="BufReader.split"><code>pub fn split(self, byte: u8) -&gt; Split[R]</code></h3>

Returns an owned cursor over byte records with their delimiters removed.

<h3 id="BufReader.read_line"><code>pub fn read_line!(&amp;mut self) -&gt; Result[string?, IoError]</code></h3>

Returns the next line with its line ending as read, `\n` or `\r\n`, or `.None` at the end of input.

<h3 id="BufReader.read_lines"><code>pub fn read_lines!(&amp;mut self) -&gt; Result[List[string], IoError]</code></h3>

Collects the remaining lines with their endings kept; endings belong to the caller.
Use `line.trim_end()` to remove trailing whitespace, including its ending.

<h3 id="BufReader.lines"><code>pub fn lines(self) -&gt; Lines[R]</code></h3>

Returns the cursor over the remaining lines, each with its line ending, as `read_line!` reads them.

<h3 id="BufReader.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

Returns the reader `inner`; bytes still in the buffer are dropped.

<h3 id="BufReader.seek_relative"><code>pub fn seek_relative!(&amp;mut self, offset: i64) -&gt; Result[void, IoError]</code></h3>

Moves within the buffered chunk without seeking or reading the inner stream.

<a id="Lines"></a>
## `Lines`

```hd
pub struct Lines[R < Read]:
    # private fields omitted
```

The lines of a `BufReader`, each with its line ending: `next!` returns the next one, or `.None` at the end of input.

`impl Lines`

<h3 id="Lines.next"><code>pub fn next!(&amp;mut self) -&gt; Result[string, IoError]?</code></h3>

Returns the next line, its failure, or `.None` at the end of input.

<a id="Split"></a>
## `Split`

```hd
pub struct Split[R < Read]:
    # private fields omitted
```

Byte records from a buffered reader; each record excludes its delimiter.

`impl Split`

<h3 id="Split.next"><code>pub fn next!(&amp;mut self) -&gt; Result[List[u8], IoError]?</code></h3>

Returns the next record, a read error, or None at EOF.

<a id="BufWriter"></a>
## `BufWriter`

```hd
pub struct BufWriter[W < Write]:
    # private fields omitted
```

A shared buffered writer; register it with `using!` or explicitly flush pending bytes.

`impl BufWriter`

<h3 id="BufWriter.new"><code>pub fn new(inner: W) -&gt; *mut BufWriter[W]</code></h3>

Creates one shared writer with an 8 KiB buffer.

<h3 id="BufWriter.with_capacity"><code>pub fn with_capacity(capacity: usize, inner: W) -&gt; *mut BufWriter[W]</code></h3>

Creates one shared writer with the chosen capacity; zero forwards nonempty writes directly.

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

<a id="SeekFrom"></a>
## `SeekFrom`

```hd
pub enum SeekFrom:
    Start(position: u64)
    End(offset: i64)
    Current(offset: i64)
```

An absolute position or a signed displacement from the end or current position.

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

<h3 id="Read.read_exact"><code>fn read_exact!(&amp;mut self, count: usize) -&gt; Result[List[u8], IoError]</code></h3>

Reads exactly `count` bytes, retrying interruptions; a short input returns `UnexpectedEof`.

<h3 id="Read.read_to_end"><code>fn read_to_end!(&amp;mut self) -&gt; Result[List[u8], IoError]</code></h3>

Reads every remaining byte, retrying interruptions.

<h3 id="Read.read_to_string"><code>fn read_to_string!(&amp;mut self) -&gt; Result[string, IoError]</code></h3>

Reads all remaining bytes as UTF-8, returning `InvalidUtf8` for invalid text.

<h3 id="Read.by_ref"><code>fn by_ref(*mut self) -&gt; ByRef[Self]</code></h3>

Retains this counted reader so adapters share its cursor.

<h3 id="Read.take"><code>fn take(self, limit: u64) -&gt; Take[Self]</code></h3>

Creates an owned reader limited to `limit` more bytes; use `by_ref()` to share a concrete counted cursor.

<h3 id="Read.chain"><code>fn chain[R &lt; Read](self, next: R) -&gt; Chain[Self, R]</code></h3>

Creates an owned reader that switches to `next` after this reader ends.

<h3 id="Read.bytes"><code>fn bytes(self) -&gt; Bytes[Self]</code></h3>

Creates an owned cursor returning one byte or error at a time.

<a id="Write"></a>
## `Write`

```hd
pub trait Write:
    fn write!(&mut self, bytes: List[u8]) -> Result[void, IoError]
    fn flush!(&mut self) -> Result[void, IoError]
```

A sink of bytes: `write!` writes every byte of `bytes` or fails, waiting while the sink is full.

<h3 id="Write.flush"><code>fn flush!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Waits until every byte written so far has reached the sink; a sink that keeps no buffer returns at once.

<a id="Seek"></a>
## `Seek`

```hd
pub trait Seek:
    fn seek!(&mut self, from: SeekFrom) -> Result[u64, IoError]
    fn rewind!(&mut self) -> Result[void, IoError]
    fn stream_position!(&mut self) -> Result[u64, IoError]
```

A byte stream with a checked u64 position.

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

A source read at any offset: `read_at!` returns at most `max` bytes from `offset`, fewer only at the end, and changes no position; `size!` is the number of bytes it holds.

<a id="empty"></a>
## `empty`

```hd
pub fn empty() -> Empty
```

Returns a state-free reader that is always at EOF.

<a id="sink"></a>
## `sink`

```hd
pub fn sink() -> Sink
```

Returns a writer that accepts bytes without retaining them.

<a id="read_to_end"></a>
## `read_to_end`

```hd
pub fn read_to_end![R < Read](source: &mut R) -> Result[List[u8], IoError]
```

Reads `source` to its end and returns every byte it read.

<a id="read_exact"></a>
## `read_exact`

```hd
pub fn read_exact![R < Read](source: &mut R, count: usize) -> Result[List[u8], IoError]
```

Reads exactly `count` bytes without reading past them, retrying interruptions.

<a id="read_to_string"></a>
## `read_to_string`

```hd
pub fn read_to_string![R < Read](source: &mut R) -> Result[string, IoError]
```

Reads the remaining bytes as strictly validated UTF-8 text.

<a id="copy"></a>
## `copy`

```hd
pub fn copy![R < Read, W < Write](source: &mut R, sink: &mut W) -> Result[u64, IoError]
```

Copies `source` into `sink` to the end of `source`, flushes `sink`, and returns the number of bytes copied.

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
