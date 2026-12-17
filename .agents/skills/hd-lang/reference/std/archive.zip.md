# Module `std.archive.zip`

Zip archives, read through their central directory and written entry by entry.

<a id="Entry"></a>
## `Entry`

```hd
pub struct Entry:
    pub name: string
    pub method: Method
    pub size: u64
    pub compressed_size: u64
    pub crc32: u32
    pub modified: Timestamp
    pub mode: u32?
    # private fields omitted
```

One entry of the central directory.
See [std-archive.zip.entry](spec/std/archive.md#r-std-archive.zip.entry).

`impl Entry`

<h3 id="Entry.is_dir"><code>pub fn is_dir(&amp;self) -&gt; bool</code></h3>

Whether the entry is a directory: its name ends in `/`.
See [std-archive.zip.entry](spec/std/archive.md#r-std-archive.zip.entry).

<a id="FileOptions"></a>
## `FileOptions`

```hd
pub struct FileOptions:
    pub method: Method
    pub modified: Timestamp
    pub mode: u32
```

How `Writer.start_file!` stores an entry. The default is DEFLATE, time 1980-01-01 (zip's earliest) and mode 0o644, so archives are reproducible.
See [std-archive.zip.file-options](spec/std/archive.md#r-std-archive.zip.file-options).

<a id="Archive"></a>
## `Archive`

```hd
pub struct Archive:
    # private fields omitted
```

A zip read through its central directory: any entry can be read, in any order, without reading the others.
See [std-archive.zip.archive](spec/std/archive.md#r-std-archive.zip.archive).

`impl Archive`

<h3 id="Archive.new"><code>pub fn new!(source: *mut dyn ReadAt) -&gt; Result[Archive, ZipError]</code></h3>

Reads the central directory at the end of `source`.
See [std-archive.zip.new](spec/std/archive.md#r-std-archive.zip.new).

<h3 id="Archive.open"><code>pub fn open!(path: Path) -&gt; Result[Archive, ZipError] $ FsRead</code></h3>

Opens the zip file at `path`. The file stays open until the archive's `using!` binding ends.
See [std-archive.zip.open](spec/std/archive.md#r-std-archive.zip.open).

<h3 id="Archive.entries"><code>pub fn entries(&amp;self) -&gt; List[Entry]</code></h3>

The entries, in directory order.
See [std-archive.zip.entries](spec/std/archive.md#r-std-archive.zip.entries).

<h3 id="Archive.by_name"><code>pub fn by_name(&amp;self, name: string) -&gt; Entry?</code></h3>

The first entry named `name`, or `.None`.
See [std-archive.zip.by-name](spec/std/archive.md#r-std-archive.zip.by-name).

<h3 id="Archive.reader"><code>pub fn reader(&amp;self, entry: Entry) -&gt; EntryReader</code></h3>

A source of `entry`'s bytes, decompressed and checked against its size and CRC-32 at the end.
See [std-archive.zip.reader](spec/std/archive.md#r-std-archive.zip.reader).

<h3 id="Archive.read"><code>pub fn read!(&amp;self, entry: Entry, max_size: usize) -&gt; Result[List[u8], ZipError]</code></h3>

`entry`'s bytes; `.Err(.TooLarge)` before reading when its declared size passes `max_size`.
See [std-archive.zip.read](spec/std/archive.md#r-std-archive.zip.read).

<h3 id="Archive.extract"><code>pub fn extract!(&amp;self, dest: Path) -&gt; Result[void, ZipError] $ FsRead + FsWrite</code></h3>

Writes every entry under `dest`. A name that leaves `dest` stops it with `.InsecurePath`.
See [std-archive.zip.extract](spec/std/archive.md#r-std-archive.zip.extract).

<a id="EntryReader"></a>
## `EntryReader`

```hd
pub struct EntryReader:
    # private fields omitted
```

The bytes of one entry. It holds a copy of the archive's source handle, so it outlives no borrow.
See [std-archive.zip.reader](spec/std/archive.md#r-std-archive.zip.reader).

<a id="Writer"></a>
## `Writer`

```hd
pub struct Writer[W < Write]:
    # private fields omitted
```

A zip written as a stream: each entry's sizes and CRC-32 follow its data, and `finish!` writes the central directory. `inner` needs no seeking.
See [std-archive.zip.writer](spec/std/archive.md#r-std-archive.zip.writer).

`impl Writer`

<h3 id="Writer.new"><code>pub fn new(inner: W) -&gt; Writer[W]</code></h3>

A writer into `inner`.
See [std-archive.zip.writer](spec/std/archive.md#r-std-archive.zip.writer).

<h3 id="Writer.start_file"><code>pub fn start_file!(&amp;mut self, name: string, options: FileOptions) -&gt; Result[void, ZipError]</code></h3>

Ends the current entry, if any, and starts one named `name`; `write!` then gives its bytes.
See [std-archive.zip.start-file](spec/std/archive.md#r-std-archive.zip.start-file).

<h3 id="Writer.add_directory"><code>pub fn add_directory!(&amp;mut self, name: string) -&gt; Result[void, ZipError]</code></h3>

Adds a directory entry; `name` gets a trailing `/`.
See [std-archive.zip.add-directory](spec/std/archive.md#r-std-archive.zip.add-directory).

<h3 id="Writer.finish"><code>pub fn finish!(self) -&gt; Result[W, ZipError]</code></h3>

Ends the last entry, writes the central directory (Zip64 when needed), flushes `inner`, and returns it.
See [std-archive.zip.finish](spec/std/archive.md#r-std-archive.zip.finish).

<a id="Method"></a>
## `Method`

```hd
pub enum Method:
    Stored
    Deflated
    Other(code: u16)
```

How an entry's bytes are stored: as they are, DEFLATE, or a method this module does not read, by its number.
See [std-archive.zip.method](spec/std/archive.md#r-std-archive.zip.method).

<a id="ZipError"></a>
## `ZipError`

```hd
pub enum ZipError:
    NotZip
    Corrupt(offset: u64)
    Overlapping(name: string, other: string)
    UnsupportedMethod(name: string, method: u16)
    Encrypted(name: string)
    Mismatch(name: string)
    TooLarge(name: string, limit: usize)
    InsecurePath(name: string)
    Io(@from error: IoError)
    Fs(@from error: FsError)
```

Why a zip could not be read or written.
See [std-archive.zip.error](spec/std/archive.md#r-std-archive.zip.error).

Reference: [std.archive.zip](spec/std/archive.md)
