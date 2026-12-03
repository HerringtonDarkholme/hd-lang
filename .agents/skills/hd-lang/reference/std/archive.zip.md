# Module `std.archive.zip`

Zip archives, read through their central directory and written entry by entry.

- [`Method`](#Method): How an entry's bytes are stored: as they are, DEFLATE, or a method this module does not read, by its number.
- [`Entry`](#Entry): One entry of the central directory.
- [`FileOptions`](#FileOptions): How `Writer.start_file!` stores an entry.
- [`ZipError`](#ZipError): Why a zip could not be read or written.
- [`Archive`](#Archive): A zip read through its central directory: any entry can be read, in any order, without reading the others.
- [`EntryReader`](#EntryReader): The bytes of one entry.
- [`Writer`](#Writer): A zip written as a stream: each entry's sizes and CRC-32 follow its data, and `finish!` writes the central directory.

<a id="Method"></a>
## `Method`

```hd
pub enum Method:
    Stored
    Deflated
    Other(code: u16)
```

How an entry's bytes are stored: as they are, DEFLATE, or a method this module does not read, by its number.
See [std-archive.zip.method](../../../spec/std/archive.md#r-std-archive.zip.method).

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
See [std-archive.zip.entry](../../../spec/std/archive.md#r-std-archive.zip.entry).

<a id="Entry.is_dir"></a>
### `Entry.is_dir`

```hd
pub fn is_dir(&self) -> bool
```

Whether the entry is a directory: its name ends in `/`.
See [std-archive.zip.entry](../../../spec/std/archive.md#r-std-archive.zip.entry).

<a id="FileOptions"></a>
## `FileOptions`

```hd
pub struct FileOptions:
    pub method: Method
    pub modified: Timestamp
    pub mode: u32
```

How `Writer.start_file!` stores an entry. The default is DEFLATE, time 1980-01-01 (zip's earliest) and mode 0o644, so archives are reproducible.
See [std-archive.zip.file-options](../../../spec/std/archive.md#r-std-archive.zip.file-options).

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
    Io(
        @from
        error: IoError,
    )
    Fs(
        @from
        error: FsError,
    )
```

Why a zip could not be read or written.
See [std-archive.zip.error](../../../spec/std/archive.md#r-std-archive.zip.error).

<a id="Archive"></a>
## `Archive`

```hd
pub struct Archive:
    # private fields omitted
```

A zip read through its central directory: any entry can be read, in any order, without reading the others.
See [std-archive.zip.archive](../../../spec/std/archive.md#r-std-archive.zip.archive).

<a id="Archive.new"></a>
### `Archive.new`

```hd
pub fn new!(source: *mut dyn ReadAt) -> Result[Archive, ZipError]
```

Reads the central directory at the end of `source`.
See [std-archive.zip.new](../../../spec/std/archive.md#r-std-archive.zip.new).

<a id="Archive.open"></a>
### `Archive.open`

```hd
pub fn open!(path: Path) -> Result[Archive, ZipError] $ FsRead
```

Opens the zip file at `path`. The file stays open until the archive's `using!` binding ends.
See [std-archive.zip.open](../../../spec/std/archive.md#r-std-archive.zip.open).

<a id="Archive.entries"></a>
### `Archive.entries`

```hd
pub fn entries(&self) -> List[Entry]
```

The entries, in directory order.
See [std-archive.zip.entries](../../../spec/std/archive.md#r-std-archive.zip.entries).

<a id="Archive.by_name"></a>
### `Archive.by_name`

```hd
pub fn by_name(&self, name: string) -> Entry?
```

The first entry named `name`, or `.None`.
See [std-archive.zip.by-name](../../../spec/std/archive.md#r-std-archive.zip.by-name).

<a id="Archive.reader"></a>
### `Archive.reader`

```hd
pub fn reader(&self, entry: Entry) -> EntryReader
```

A source of `entry`'s bytes, decompressed and checked against its size and CRC-32 at the end.
See [std-archive.zip.reader](../../../spec/std/archive.md#r-std-archive.zip.reader).

<a id="Archive.read"></a>
### `Archive.read`

```hd
pub fn read!(&self, entry: Entry, max_size: usize) -> Result[List[u8], ZipError]
```

`entry`'s bytes; `.Err(.TooLarge)` before reading when its declared size passes `max_size`.
See [std-archive.zip.read](../../../spec/std/archive.md#r-std-archive.zip.read).

<a id="Archive.extract"></a>
### `Archive.extract`

```hd
pub fn extract!(&self, dest: Path) -> Result[void, ZipError] $ FsRead + FsWrite
```

Writes every entry under `dest`. A name that leaves `dest` stops it with `.InsecurePath`.
See [std-archive.zip.extract](../../../spec/std/archive.md#r-std-archive.zip.extract).

<a id="EntryReader"></a>
## `EntryReader`

```hd
pub struct EntryReader:
    # private fields omitted
```

The bytes of one entry. It holds a copy of the archive's source handle, so it outlives no borrow.
See [std-archive.zip.reader](../../../spec/std/archive.md#r-std-archive.zip.reader).

<a id="Writer"></a>
## `Writer`

```hd
pub struct Writer[W < Write]:
    # private fields omitted
```

A zip written as a stream: each entry's sizes and CRC-32 follow its data, and `finish!` writes the central directory. `inner` needs no seeking.
See [std-archive.zip.writer](../../../spec/std/archive.md#r-std-archive.zip.writer).

<a id="Writer.new"></a>
### `Writer.new`

```hd
pub fn new(inner: W) -> Writer[W]
```

A writer into `inner`.
See [std-archive.zip.writer](../../../spec/std/archive.md#r-std-archive.zip.writer).

<a id="Writer.start_file"></a>
### `Writer.start_file`

```hd
pub fn start_file!(&mut self, name: string, options: FileOptions) -> Result[void, ZipError]
```

Ends the current entry, if any, and starts one named `name`; `write!` then gives its bytes.
See [std-archive.zip.start-file](../../../spec/std/archive.md#r-std-archive.zip.start-file).

<a id="Writer.add_directory"></a>
### `Writer.add_directory`

```hd
pub fn add_directory!(&mut self, name: string) -> Result[void, ZipError]
```

Adds a directory entry; `name` gets a trailing `/`.
See [std-archive.zip.add-directory](../../../spec/std/archive.md#r-std-archive.zip.add-directory).

<a id="Writer.finish"></a>
### `Writer.finish`

```hd
pub fn finish!(self) -> Result[W, ZipError]
```

Ends the last entry, writes the central directory (Zip64 when needed), flushes `inner`, and returns it.
See [std-archive.zip.finish](../../../spec/std/archive.md#r-std-archive.zip.finish).

Reference: [std.archive.zip](spec/std/archive.md)
