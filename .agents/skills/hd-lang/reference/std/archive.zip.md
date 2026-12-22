# Module `std.archive.zip`

Zip archives, read through their central directory and written one entry at
a time.

`Archive::new!` reads the directory at the end of a source that supports
reads at an offset, so you can list entries and read any one in any order
without reading the rest. `Archive::open!` does it for a file. `std.archive.zip.Archive.read`
returns an entry's bytes under a size limit, and `std.archive.zip.Archive.extract` writes them
under a directory, refusing names that leave it. Entries are checked against
their size and CRC-32, and zips whose entries overlap are rejected, which
stops the overlapping-entry bomb. A `std.archive.zip.Writer` streams a new zip:
`std.archive.zip.Writer.start_file`, write the bytes, then `std.archive.zip.Writer.finish`.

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


### `Entry.is_dir`

```hd
pub fn is_dir(&self) -> bool
```

Tells whether the entry is a directory: its name ends in `/`.


- `impl Debug for Entry` (derived)
- `impl Eq for Entry` (derived)

## `FileOptions`

```hd
pub struct FileOptions:
    pub method: Method
    pub modified: Timestamp
    pub mode: u32
```

How `std.archive.zip.Writer.start_file` stores an entry.

The default is DEFLATE, the time 1980-01-01 (the earliest zip can hold), and
mode 0o644, so archives are reproducible. Use `.Stored` to skip compression
for data that is already compressed.


- `impl Default for FileOptions`
- `impl Debug for FileOptions` (derived)
- `impl Eq for FileOptions` (derived)

## `Archive`

```hd
pub struct Archive:
    # private fields omitted
```

A zip read through its central directory.

Any entry can be read, in any order, without reading the others.


### `Archive.new`

```hd
pub fn new!(source: *mut dyn ReadAt) -> Result[Archive, ZipError]
```

Reads the central directory at the end of `source`.

It does a few reads: the end record, the Zip64 record when present, and the
directory; then sorts the offsets to check for overlap.

#### Errors

Returns a `std.archive.zip.ZipError` when the source is not a valid zip.


### `Archive.open`

```hd
pub fn open!(path: Path) -> Result[Archive, ZipError] $ FsRead
```

Opens the zip file at `path`.

The file stays open until the archive's `using!` binding ends.

#### Errors

Returns a `std.archive.zip.ZipError` when the file cannot be opened or is not a valid zip.


### `Archive.entries`

```hd
pub fn entries(&self) -> List[Entry]
```

Returns the entries in directory order.


### `Archive.by_name`

```hd
pub fn by_name(&self, name: string) -> Entry?
```

Returns the first entry named `name`, or `.None`.


### `Archive.reader`

```hd
pub fn reader(&self, entry: Entry) -> EntryReader
```

Returns a source of `entry`'s bytes, decompressed and checked against its size and CRC-32 at the end.

Use it to stream a large entry instead of holding it in memory.


### `Archive.read`

```hd
pub fn read!(&self, entry: Entry, max_size: usize) -> Result[List[u8], ZipError]
```

Returns `entry`'s bytes.

#### Errors

Returns `TooLarge` before reading when the entry's declared size passes
`max_size`, `Mismatch` when the data does not match its size or checksum, or
another `std.archive.zip.ZipError` for damaged data.


### `Archive.extract`

```hd
pub fn extract!(&self, dest: Path) -> Result[void, ZipError] $ FsRead + FsWrite
```

Writes every entry under `dest`.

A name that leaves `dest` stops it with `InsecurePath`.

#### Errors

Returns a `std.archive.zip.ZipError` for damaged data, an insecure path, or a file system
failure.


- `impl AsyncDisposable[$()] for Archive`

## `EntryReader`

```hd
pub struct EntryReader:
    # private fields omitted
```

The bytes of one entry, as a `std.io.Read` source.

It holds a copy of the archive's source handle, so it does not borrow the
archive.


- `impl Read for EntryReader`

## `Writer`

```hd
pub struct Writer[W < Write]:
    # private fields omitted
```

A zip written as a stream.

Each entry's sizes and CRC-32 follow its data, so `inner` needs no seeking.
`std.archive.zip.Writer.finish` writes the central directory.


### `Writer.new`

```hd
pub fn new(inner: W) -> Writer[W]
```

Returns a writer into `inner`.


### `Writer.start_file`

```hd
pub fn start_file!(&mut self, name: string, options: FileOptions) -> Result[void, ZipError]
```

Ends the current entry, if any, and starts one named `name`.

Then `write!` gives the entry's bytes.


### `Writer.add_directory`

```hd
pub fn add_directory!(&mut self, name: string) -> Result[void, ZipError]
```

Adds a directory entry; `name` gets a trailing `/`.


### `Writer.finish`

```hd
pub fn finish!(self) -> Result[W, ZipError]
```

Ends the last entry, writes the central directory, flushes `inner`, and returns it.

It uses Zip64 when sizes need it.


- `impl Write for Writer[W]`

## `Method`

```hd
pub enum Method:
    Stored
    Deflated
    Other(code: u16)
```

How an entry's bytes are stored: `Stored` as they are, `Deflated`, or another method by its number.

Only the first two can be read.


- `impl Debug for Method` (derived)
- `impl Eq for Method` (derived)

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
means a name would leave the destination of `std.archive.zip.Archive.extract`.


- `impl Display for ZipError`
- `impl Error for ZipError`
- `impl From[IoError] for ZipError`
- `impl From[FsError] for ZipError`
- `impl Debug for ZipError` (derived)
- `impl Eq for ZipError` (derived)
