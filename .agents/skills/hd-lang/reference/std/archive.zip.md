# Module `std.archive.zip`

Zip archives, read through their central directory and written one entry at
a time.

`Archive::new!` reads the directory at the end of a source that supports
reads at an offset, so you can list entries and read any one in any order
without reading the rest. `Archive::open!` does it for a file. [`Archive.read`]
returns an entry's bytes under a size limit, and [`Archive.extract`] writes them
under a directory, refusing names that leave it. Entries are checked against
their size and CRC-32, and zips whose entries overlap are rejected, which
stops the overlapping-entry bomb. A [`Writer`] streams a new zip:
[`Writer.start_file`], write the bytes, then [`Writer.finish`].

## Examples

```hd
use std.archive.zip.{Archive, FileOptions, Writer}
use std.io.{Cursor, ReadAt, Write}
use std.ops.Default

fn pack_and_read!() -> void:
    let mut writer = Writer::new(Cursor::new([]))
    writer.start_file!("notes/a.txt", FileOptions::default()).unwrap()
    writer.write!("hello zip".to_utf8()).unwrap()
    packed := writer.finish!().unwrap().into_inner()
    source := box(Cursor::new(packed))
    archive := Archive::new!(source).unwrap()
    assert_equal(archive.entries().len(), 1)
    entry := archive.by_name("notes/a.txt").unwrap()
    assert_equal(entry.size, 9)
    assert_equal(archive.read!(entry, 1000).unwrap(), "hello zip".to_utf8())

pack_and_read!()
```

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

One entry of the central directory: name, method, sizes, CRC-32, time and mode.


`impl Entry`

<h3 id="Entry.is_dir"><code>pub fn is_dir(&amp;self) -&gt; bool</code></h3>

Tells whether the entry is a directory: its name ends in `/`.


<a id="FileOptions"></a>
## `FileOptions`

```hd
pub struct FileOptions:
    pub method: Method
    pub modified: Timestamp
    pub mode: u32
```

How [`Writer.start_file`] stores an entry.

The default is DEFLATE, the time 1980-01-01 (the earliest zip can hold), and
mode 0o644, so archives are reproducible. Use `.Stored` to skip compression
for data that is already compressed.


<a id="Archive"></a>
## `Archive`

```hd
pub struct Archive:
    # private fields omitted
```

A zip read through its central directory.

Any entry can be read, in any order, without reading the others.


`impl Archive`

<h3 id="Archive.new"><code>pub fn new!(source: *mut dyn ReadAt) -&gt; Result[Archive, ZipError]</code></h3>

Reads the central directory at the end of `source`.

It does a few reads: the end record, the Zip64 record when present, and the
directory; then sorts the offsets to check for overlap.

#### Errors

Returns a [`ZipError`] when the source is not a valid zip.


<h3 id="Archive.open"><code>pub fn open!(path: Path) -&gt; Result[Archive, ZipError] $ FsRead</code></h3>

Opens the zip file at `path`.

The file stays open until the archive's `using!` binding ends.

#### Errors

Returns a [`ZipError`] when the file cannot be opened or is not a valid zip.


<h3 id="Archive.entries"><code>pub fn entries(&amp;self) -&gt; List[Entry]</code></h3>

Returns the entries in directory order.


<h3 id="Archive.by_name"><code>pub fn by_name(&amp;self, name: string) -&gt; Entry?</code></h3>

Returns the first entry named `name`, or `.None`.


<h3 id="Archive.reader"><code>pub fn reader(&amp;self, entry: Entry) -&gt; EntryReader</code></h3>

Returns a source of `entry`'s bytes, decompressed and checked against its size and CRC-32 at the end.

Use it to stream a large entry instead of holding it in memory.


<h3 id="Archive.read"><code>pub fn read!(&amp;self, entry: Entry, max_size: usize) -&gt; Result[List[u8], ZipError]</code></h3>

Returns `entry`'s bytes.

#### Errors

Returns `TooLarge` before reading when the entry's declared size passes
`max_size`, `Mismatch` when the data does not match its size or checksum, or
another [`ZipError`] for damaged data.


<h3 id="Archive.extract"><code>pub fn extract!(&amp;self, dest: Path) -&gt; Result[void, ZipError] $ FsRead + FsWrite</code></h3>

Writes every entry under `dest`.

A name that leaves `dest` stops it with `InsecurePath`.

#### Errors

Returns a [`ZipError`] for damaged data, an insecure path, or a file system
failure.


<a id="EntryReader"></a>
## `EntryReader`

```hd
pub struct EntryReader:
    # private fields omitted
```

The bytes of one entry, as a [`Read`] source.

It holds a copy of the archive's source handle, so it does not borrow the
archive.


<a id="Writer"></a>
## `Writer`

```hd
pub struct Writer[W < Write]:
    # private fields omitted
```

A zip written as a stream.

Each entry's sizes and CRC-32 follow its data, so `inner` needs no seeking.
[`Writer.finish`] writes the central directory.


`impl[W < Write] Writer[W]`

<h3 id="Writer.new"><code>pub fn new(inner: W) -&gt; Writer[W]</code></h3>

Returns a writer into `inner`.


<h3 id="Writer.start_file"><code>pub fn start_file!(&amp;mut self, name: string, options: FileOptions) -&gt; Result[void, ZipError]</code></h3>

Ends the current entry, if any, and starts one named `name`.

Then `write!` gives the entry's bytes.


<h3 id="Writer.add_directory"><code>pub fn add_directory!(&amp;mut self, name: string) -&gt; Result[void, ZipError]</code></h3>

Adds a directory entry; `name` gets a trailing `/`.


<h3 id="Writer.finish"><code>pub fn finish!(self) -&gt; Result[W, ZipError]</code></h3>

Ends the last entry, writes the central directory, flushes `inner`, and returns it.

It uses Zip64 when sizes need it.


<a id="Method"></a>
## `Method`

```hd
pub enum Method:
    Stored
    Deflated
    Other(code: u16)
```

How an entry's bytes are stored: `Stored` as they are, `Deflated`, or another method by its number.

Only the first two can be read.


<a id="ZipError"></a>
## `ZipError`

```hd
@error
pub enum ZipError:
    @error("not a zip archive")
    NotZip
    @error("corrupt zip structure at byte $offset")
    Corrupt(offset: u64)
    @error("entries `$name` and `$other` overlap")
    Overlapping(name: string, other: string)
    @error("entry `$name` uses unsupported method $method")
    UnsupportedMethod(name: string, method: u16)
    @error("entry `$name` is encrypted")
    Encrypted(name: string)
    @error("entry `$name` does not match its size or checksum")
    Mismatch(name: string)
    @error("entry `$name` is larger than $limit bytes")
    TooLarge(name: string, limit: usize)
    @error("entry `$name` would be written outside the destination")
    InsecurePath(name: string)
    @error("$error")
    Io(@from error: IoError)
    @error("$error")
    Fs(@from error: FsError)
```

Why a zip could not be read or written.

`NotZip` and `Corrupt` mean the file is damaged. `Overlapping` rejects entries
that share bytes. `UnsupportedMethod` and `Encrypted` are entries this module
cannot read. `Mismatch` means an entry's data did not match its size or
checksum. `TooLarge` means an entry passed your size limit. `InsecurePath`
means a name would leave the destination of [`Archive.extract`].


Reference: [std.archive.zip](https://herringtondarkholme.github.io/hd-lang/std/archive/zip.html)
