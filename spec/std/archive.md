# Archive

Status: standard library specification draft.

This chapter defines `std.archive`, which `lib/std` writes in ordinary hd
over the language tier:

- `std.archive.tar` reads and writes tar streams in order with `Archive`, `Header`, `Kind` and `Builder`.
  Its `unpack!` writes entries under a directory.
- `std.archive.zip`, zip archives read through their central directory:
  `Archive`, its `Entry` and `Method`, and `extract!`; and `Writer`,
  which writes one as a stream.

`std.archive` declares only its child modules. Code imports their
items, as in `use std.archive.tar.Archive` or `use std.archive.zip`.

## Tar

A tar stream is a sequence of entries, each a 512-byte header block and
a body padded to a block, as POSIX `pax` defines it.
`Archive` reads the stream in order, as Go's `archive/tar` does.
`next!` returns the next entry's header. The archive itself is the `Read` source for that entry's body.

```text complete std/archive/tar/go-tar-vectors.hd|std/archive/tar/unpack-stays-under-the-destination.hd
use std.archive.tar.{Archive, TarError}
use std.compress.Decoder
use std.fs
use std.fs.FsRead
use std.io.{Cursor, read_to_end}
use std.path.Path

fn names!(tarball: Path) -> Result[List[string], TarError] $ FsRead:
    using! file = fs.open!(tarball)?
    let mut archive = Archive::new(Decoder::new(file, .Gzip))
    let mut names: List[string] = []
    while true:
        header := match archive.next!():
            .Some(found) => found?
            .None => break
        names.push(header.name)
    .Ok(names)

fn first_body!(bytes: List[u8]) -> Result[List[u8], TarError]:
    let mut archive = Archive::new(Cursor::new(bytes))
    match archive.next!():
        .Some(found) =>
            _ := found?
            .Ok(read_to_end!(&mut archive)?)
        .None => .Ok([])
```

1. r[std-archive.tar.import] `std.archive.tar` declares `Kind`, `Header`, `TarError`, `Archive` and `Builder`. None is a prelude name.
2. r[std-archive.tar.kind] `Kind` is an enum with `Debug` and `Eq` and the variants `File`, `Directory`, `Symlink(target: string)`, `HardLink(target: string)` and `Other(flag: u8)`. Type flags `0` and `7` are `File`, and `5` is `Directory`. Flag NUL is `Directory` for a name with a trailing `/` and `File` otherwise. `2` is `Symlink` and `1` is `HardLink`, each with the header's link name. Every other flag, a device, a FIFO or a sparse file among them, is `Other` with the flag's byte.
3. r[std-archive.tar.header] `Header` is a struct with `Debug` and `Eq` and the public fields `name: string`, `kind: Kind`, `size: u64`, `mode: u32`, `modified: Timestamp`, `uid: u32` and `gid: u32`. `Header::new(name: string, kind: Kind, size: u64) -> Header` returns a header with mode `0o644` for a `File` and `0o755` otherwise, time 0 and owner 0.
4. r[std-archive.tar.error] `TarError` is an `@error` enum with the variants `InvalidHeader(offset: u64)`, `UnexpectedEnd`, `InsecurePath(name: string)`, `SizeMismatch(name: string, expected: u64)`, `Io(error: IoError)` and `Fs(error: FsError)`, the last two converting from their errors. Their messages are `invalid tar header at byte {offset}`, `tar stream ends early`, ``entry `{name}` would be written outside the destination``, ``entry `{name}` body is not {expected} bytes``, and the wrapped error's.
5. r[std-archive.tar.archive] `Archive[R < Read]` is a struct with private fields. `Archive::new(inner: R) -> Archive[R]` returns an archive read from `inner`; `into_inner(self) -> R` returns `inner`, positioned after what was read.
6. r[std-archive.tar.next] `next!(&mut self) -> Result[Header, TarError]?` skips the remaining body and padding, then returns `.Some(.Ok(header))` for the next entry. Two zero blocks or one final zero block give `.None`. End of stream before a header's first byte also gives `.None`. After an error, every later call returns the same error.
7. r[std-archive.tar.header.fields] The header exposes its size as `size`, permission bits as `mode` (at most `0o7777`), and time in seconds as `modified`. The owner fields are `uid` and `gid`. Numeric fields use octal digits, ignoring surrounding spaces and NULs. An empty field is 0. If the first byte's high bit is set, the remaining bits encode a big-endian two's complement number, as in GNU tar.
8. r[std-archive.tar.header.text] A name or link name is its field up to the first NUL. Text that is not UTF-8 reads with U+FFFD for each bad sequence.
9. r[std-archive.tar.formats] The reader accepts v7, ustar, star and GNU headers. A ustar header (magic `ustar` and NUL) prepends its nonempty 155-byte prefix to the name with a `/` separator. A star header also ends with `tar` and NUL and uses a 131-byte prefix. GNU headers (magic `ustar  ` and NUL) store times there. Only nonnumeric fields serve as prefixes, as when Go reads Go 1.7 archives. The reader skips old GNU sparse header extension blocks.
10. r[std-archive.tar.pax] A type `x` entry holds PAX records for the entry after it, each `length key=value` and a newline. A type `g` entry holds records for every later entry; a later `g` record with an empty value removes one. Neither is returned. The records `path`, `linkpath`, `size`, `mtime`, `uid` and `gid` replace the header's field; an empty value keeps it. `mtime` is decimal seconds with an optional fraction, kept to the millisecond and rounded toward the past. An entry with a `GNU.sparse.` record is `Other(83)`, named by its `GNU.sparse.name` record when present.
11. r[std-archive.tar.gnu-long] A type `L` entry's body, up to its first NUL, is the next entry's name, and a type `K` entry's body its link name. Neither is returned. They replace a PAX `path` or `linkpath`.
12. r[std-archive.tar.special-limit] A PAX record entry or GNU long name larger than 1 MiB gives `.Err(.InvalidHeader(offset))`. Like Go's reader, hd limits these bodies because it holds them in memory.
13. r[std-archive.tar.invalid] Treat the checksum field as spaces when summing the header block. If neither the unsigned nor signed sum matches, return `.Err(.InvalidHeader(offset))` at the entry's first header block. The same error applies to a numeric field in neither octal nor base-256. Negative sizes, owners beyond `u32` and times outside `Timestamp` range also give this error.
14. r[std-archive.tar.invalid.records] A malformed PAX record gives `.Err(.InvalidHeader(offset))`. So does a nonnumeric `size`, `uid`, `gid` or `mtime` record. A NUL in a key or a `path` or `linkpath` value also gives this error. A zero block followed by a nonzero block does too.
15. r[std-archive.tar.unexpected-end] A stream that ends inside a header, a record entry or the padding that `next!` skips is `.Err(.UnexpectedEnd)`.
16. r[std-archive.tar.body] `Archive[R]` implements `Read`: `read!` returns at most `max` bytes of the current entry's body, and an empty list once `size` bytes are read. Links, directories, devices and FIFOs have no body, whatever their size field says. A body that the stream cuts short is `.Err(IoError.InvalidData("tar stream ends early"))`.
17. r[std-archive.tar.cost] `next!` and `read!` take time linear in the bytes read or skipped. They hold one chunk of at most 64 KiB, one header block and the current PAX records. When the chunk cannot satisfy `read!`, it reads `inner` directly, avoiding a body copy.

## Unpacking

```text complete std/archive/tar/unpack-stays-under-the-destination.hd
use std.archive.tar.{Archive, TarError}
use std.compress.Decoder
use std.fs
use std.fs.{FsRead, FsWrite}
use std.path.Path

fn install!(tarball: Path, dest: Path) -> Result[void, TarError] $ FsRead + FsWrite:
    using! file = fs.open!(tarball)?
    let mut archive = Archive::new(Decoder::new(file, .Gzip))
    archive.unpack!(dest)
```

1. r[std-archive.tar.unpack] `unpack!(&mut self, dest: Path) -> Result[void, TarError] $ FsRead + FsWrite` creates `dest` and writes every remaining entry under it, in order. A `Directory` is made with `create_dir_all!`, and a `File` is written through `fs.create!` one chunk at a time. A `Symlink` is made with `fs.symlink!` and its target as written, and a `HardLink` is a copy of the entry it names. A file's parent directories are created first. An entry of kind `Other` is skipped.
2. r[std-archive.tar.unpack.names] On every host, `/` and `\` separate components. Empty and `.` components are dropped. A leading `/` or `\`, a `..` component or a NUL makes the name insecure. So does `:` in the first component (a drive, as in `C:x`). An insecure name or hard link target gives `.Err(.InsecurePath(name))` before any part of the entry is written.
3. r[std-archive.tar.unpack.links] A symlink's target is read from the link's directory. A target that is empty, starts with `/` or `\`, names a drive, or whose `..` components climb above `dest`, is `.Err(.InsecurePath(name))`. So is a name or a link target that passes through a symlink an earlier entry of the same `unpack!` made. Python's `tarfile.data_filter` refuses such a path when its real location leaves the destination.
4. r[std-archive.tar.unpack.modes] File and directory modes use `mode & 0o755`, as in Python's data filter. This clears set-user-ID, set-group-ID, sticky and group and other write bits. Directory modes are set after the last entry so read-only directories can receive entries. Times and owners are not set.
5. r[std-archive.tar.unpack.cost] `unpack!` holds one chunk and the names of the symlinks it made. Each file costs one `fs.create!` and one write per chunk. After creating a symlink, it also performs one set lookup per component of each name.

> **Why.** `unpack!` refuses what Python 3.14's default filter refuses.
> It reads `\` and `C:` as Windows would on every host, so an archive
> that unpacks safely on one host does so on all. Go's
> reader checks names only under `GODEBUG=tarinsecurepath=0`, and only
> names, not link targets.

## Building

```text complete std/archive/tar/builder-round-trips.hd
use std.archive.tar.{Builder, Header, TarError}
use std.fs.FsRead
use std.io.Cursor
use std.path.Path

fn one_file!(name: string, body: List[u8]) -> Result[List[u8], TarError]:
    let mut builder = Builder::new(Cursor::new([]))
    size := u64(body.len())
    let mut source = Cursor::new(body)
    builder.append!(Header::new(name, .File, size), &mut source)?
    .Ok(builder.finish!()?.into_inner())

fn tree!(root: Path) -> Result[List[u8], TarError] $ FsRead:
    let mut builder = Builder::new(Cursor::new([]))
    builder.append_dir_all!("pkg", root)?
    .Ok(builder.finish!()?.into_inner())
```

1. r[std-archive.tar.builder] `Builder[W < Write]` is a struct with private fields. `Builder::new(inner: W) -> Builder[W]` returns a builder that writes a tar stream into `inner`.
2. r[std-archive.tar.append] `append![B < Read](&mut self, header: Header, body: &mut B) -> Result[void, TarError]` writes the header, then `header.size` bytes read from `body` for a `File` or an `Other` entry, padded with zeros to a block. Other kinds take no body.
3. r[std-archive.tar.append.size] When `body` ends before `header.size` bytes, `append!` returns `.Err(.SizeMismatch(name, size))`. It reads no further than `header.size` bytes.
4. r[std-archive.tar.append.ustar] The header is a ustar block, magic `ustar` and NUL, version `00`. When possible, names longer than 100 bytes split at `/` into a 155-byte prefix and 100-byte name, as in Go. Numbers are octal, and time is whole seconds rounded toward the past.
5. r[std-archive.tar.append.pax] Like Go, the writer places fields that exceed ustar's limits in PAX records in a type `x` entry before the block. This covers non-ASCII or oversized names and link targets, times before 1970 or past 8^11 seconds, and sizes of at least 8 GiB. It also covers owners above `0o7777777`. The ustar field then holds 0 or nothing. `Archive` reads every such entry back as written.
6. r[std-archive.tar.append-typed-tree] `append_dir_all!(&mut self, name: string, path: Path) -> Result[void, TarError] $ FsRead` appends the tree under `path`.
7. r[std-archive.tar.append-tree.root] The root is a `Directory` named `name` with a trailing `/`, omitted when `name` is empty or `.`.
8. r[std-archive.tar.append-tree.order] Descendants follow depth-first name order, as `list_dir!` lists them, and directory names end with `/`.
9. r[std-archive.tar.append-tree.regular] Regular files stream from `fs.open!`, and symbolic links retain their targets.
10. r[std-archive.tar.append-tree.metadata] Entries retain the provider's permission mode and modification time when reported.
11. r[std-archive.tar.append-fifo] A filesystem FIFO becomes `Kind.Other(54)` with zero size, without opening or reading it.
12. r[std-archive.tar.append-special-error] A socket, block device, character device, or `EntryKind.Other` returns `TarError.Io(IoError.Other(message))` without opening that entry.
13. r[std-archive.tar.finish] `finish!(self) -> Result[W, TarError]` writes the last padding and two zero blocks, flushes `inner`, and returns it.
14. r[std-archive.tar.builder.cost] `append!` holds one chunk. One `write!` to `inner` sends the previous entry's padding, the header and the first body chunk. Each later chunk takes one more write.

> **Why.** Rust's [`tar` builder](https://github.com/alexcrichton/tar-rs/blob/master/src/builder.rs) records FIFO metadata without opening it.
> Device headers need major/minor identifiers absent from `Entry`;
> sockets and unknown kinds lack a faithful header.

## Zip

A zip archive ends with a central directory that lists every entry and
where its bytes are. `zip.Archive` reads the directory through a
[`ReadAt`](io.md#reading-at-an-offset) source, so reading one entry costs
the directory and that entry, as Go's `archive/zip` reads it.

```text complete std/archive/zip/python-zips-and-refusals.hd
use std.archive.zip.{Archive, ZipError}
use std.fs.{FsRead, FsWrite}
use std.path.Path

fn content_types!(docx: Path) -> Result[string?, ZipError] $ FsRead:
    using! archive = Archive::open!(docx)?
    match archive.by_name("[Content_Types].xml"):
        .Some(entry) =>
            bytes := archive.read!(entry, 1 << 20)?
            .Ok(.Some(string::from_utf8_lossy(bytes)))
        .None => .Ok(.None)

fn unzip!(file: Path, dest: Path) -> Result[void, ZipError] $ FsRead + FsWrite:
    using! archive = Archive::open!(file)?
    archive.extract!(dest)
```

1. r[std-archive.zip.import] `std.archive.zip` declares `Method`, `Entry`, `FileOptions`, `ZipError`, `Archive`, `EntryReader` and `Writer`. None is a prelude name.
2. r[std-archive.zip.method] `Method` is an enum with `Debug` and `Eq` and the variants `Stored` (method 0), `Deflated` (method 8) and `Other(code: u16)` for any other method number.
3. r[std-archive.zip.entry] `Entry` is a struct with `Debug` and `Eq`, the public fields `name: string`, `method: Method`, `size: u64`, `compressed_size: u64`, `crc32: u32`, `modified: Timestamp` and `mode: u32?`, and private fields. `is_dir(&self) -> bool` is true when the name ends with `/`.
4. r[std-archive.zip.entry.fields] An entry's fields are its central directory record's, Zip64 sizes and offset replacing the 32-bit ones that are all ones. The name is read as UTF-8, with U+FFFD for each bad sequence. `modified` is the extended timestamp's or the Unix extra field's time when present. Otherwise it is the MS-DOS date and time read as UTC, a month or day of 0 read as 1. `mode` holds the permission bits of the external attributes when the record was made on Unix or macOS, and is `.None` otherwise.
5. r[std-archive.zip.error] `ZipError` is an `@error` enum. Its variants include `NotZip`, `Corrupt(offset: u64)`, `Overlapping(name: string, other: string)`, `UnsupportedMethod(name: string, method: u16)`, `Encrypted(name: string)`, `Mismatch(name: string)`, `TooLarge(name: string, limit: usize)` and `InsecurePath(name: string)`. The remaining variants, `Io(error: IoError)` and `Fs(error: FsError)`, convert from their errors.
6. r[std-archive.zip.archive] `Archive` is a struct with private fields. It implements `AsyncDisposable`: `dispose!` closes the file `open!` opened, and closes nothing for an archive made by `new!`.
7. r[std-archive.zip.new] `Archive::new!(source: *mut dyn ReadAt) -> Result[Archive, ZipError]` reads the end record and the central directory of `source`.
8. r[std-archive.zip.end] The end record is the last `PK\x05\x06` signature in the source's last 65,557 bytes. When no signature is there, or the comment length of the last one runs past the end, `new!` returns `.Err(.NotZip)`. Bytes after the comment are ignored.
9. r[std-archive.zip.zip64] Check for a preceding Zip64 locator when the end record's count, directory size or directory offset is all ones. If present, the Zip64 end record's 64-bit values replace them. A locator naming no Zip64 end record gives `.Err(.Corrupt(offset))`.
10. r[std-archive.zip.prefix] A prefix such as a self-extracting stub shifts every offset. The shift is the actual directory end minus the end implied by the directory size and offset. If a directory record appears at the stated offset, use the original offsets, as Go does.
11. r[std-archive.zip.count] The directory records run from the directory's offset to the end record, whatever the directory size field says. A count larger than that span over 46, the smallest record, is `.Err(.Corrupt(offset))` before the span is read. When the records found differ from the count, `new!` returns `.Err(.Corrupt(offset))`. Without Zip64 only the low 16 bits are compared, as Go compares them, since writers wrap the 16-bit count.
12. r[std-archive.zip.overlap] Order entries by local header offset. Each local header and its compressed data must end by the next header or, for the last entry, the directory. Allow at least 30 bytes plus the name for each header. Otherwise `new!` returns `.Err(.Overlapping(name, other))` with the next entry's name or `the central directory`. Reading an entry checks the bound again with the local header's real length.
13. r[std-archive.zip.open] `Archive::open!(path: Path) -> Result[Archive, ZipError] $ FsRead` opens the file with `fs.open!` and reads it as `new!` does. The file stays open until the archive is disposed, and is closed when `new!` fails.
14. r[std-archive.zip.entries] `entries(&self) -> List[Entry]` returns the entries in directory order.
15. r[std-archive.zip.by-name] `by_name(&self, name: string) -> Entry?` returns the first entry named `name`, or `.None`, with one map lookup.
16. r[std-archive.zip.reader] `reader(&self, entry: Entry) -> EntryReader` returns a source of the entry's bytes. `EntryReader` is a struct with private fields implementing `Read`. It copies the archive's source reference. The first `read!` reads the local header. Each later call reads at most 64 KiB of compressed data with one `read_at!` and returns at most `max` bytes. Failures other than the source's `IoError` give `.Err(IoError.InvalidData(message))` with the `ZipError` message. Later calls repeat the failure.
17. r[std-archive.zip.read] `read!(&self, entry: Entry, max_size: usize) -> Result[List[u8], ZipError]` returns the entry's bytes. When `entry.size` passes `max_size`, it returns `.Err(.TooLarge(name, max_size))` before reading anything.
18. r[std-archive.zip.check] Reading stops one byte past the size the directory declares. A size or CRC-32 mismatch gives `.Err(.Mismatch(name))`. So does corrupt or incomplete DEFLATE data or a stored entry with unequal sizes. An entry declaring 10 bytes that inflates to a gigabyte costs 11 bytes of output.
19. r[std-archive.zip.refused] Reading an entry whose encryption flag is set is `.Err(.Encrypted(name))`, and one of `Method.Other(code)` is `.Err(.UnsupportedMethod(name, code))`. A local header without its signature is `.Err(.Corrupt(offset))`.
20. r[std-archive.zip.extract] `extract!(&self, dest: Path) -> Result[void, ZipError] $ FsRead + FsWrite` creates `dest` and writes every entry under it in directory order. It uses `create_dir_all!` for directories and `fs.create!` for all other entries, writing one chunk at a time. A Unix symlink becomes a file holding its target, as in Python's `zipfile`.
21. r[std-archive.zip.extract.names] Names are read and refused as [Unpacking](#unpacking) reads and refuses them: a name that leaves `dest` is `.Err(.InsecurePath(name))` before anything of that entry is written.
22. r[std-archive.zip.mode] A file whose entry has a `mode` gets `mode & 0o755`, as `unpack!` gives it. Times are not set.
23. r[std-archive.zip.cost] `new!` makes one `size!` and two or three `read_at!` calls: the end record, the Zip64 end record when present, and the whole directory. It then takes O(n log n) time for n entries, to order them by offset. Reading an entry holds one chunk of compressed data and the decoder's window.

## Writing Zips

Like Go's `zip.Writer`, `zip.Writer` writes an archive as a stream.
Each entry's sizes and CRC-32 follow its data, so `inner` needs no seeking.
`finish!` writes the central directory.

```text complete std/archive/zip/writer-round-trips.hd
use std.archive.zip.{FileOptions, Writer, ZipError}
use std.io.{Cursor, Write}
use std.ops.Default

fn packed!(files: List[(string, List[u8])]) -> Result[List[u8], ZipError]:
    let mut writer = Writer::new(Cursor::new([]))
    writer.add_directory!("data")?
    for (name, bytes) in files:
        writer.start_file!("data/$name", FileOptions::default())?
        writer.write!(bytes)?
    .Ok(writer.finish!()?.into_inner())
```

1. r[std-archive.zip.file-options] `FileOptions` is a struct with `Debug` and `Eq` and the public fields `method: Method`, `modified: Timestamp` and `mode: u32`. `FileOptions::default()` is `Deflated`, 1980-01-01T00:00:00Z and `0o644`, so an archive's bytes depend only on what is written.
2. r[std-archive.zip.writer] `Writer[W < Write]` is a struct with private fields that implements `Write`. `Writer::new(inner: W) -> Writer[W]` returns a writer into `inner`.
3. r[std-archive.zip.start-file] `start_file!(&mut self, name: string, options: FileOptions) -> Result[void, ZipError]` ends the current entry, if any, and writes the local header of an entry named `name`. `Method.Other(code)` is `.Err(.UnsupportedMethod(name, code))`.
4. r[std-archive.zip.add-directory] `add_directory!(&mut self, name: string) -> Result[void, ZipError]` ends the current entry and writes an empty stored entry named `name` with a trailing `/` added when missing, mode `0o755`.
5. r[std-archive.zip.write] `write!` adds bytes to the current entry, stored as they are or through the DEFLATE encoder at the default level. A `write!` before the first entry is `.Err(IoError.Other("zip: write before start_file"))`.
6. r[std-archive.zip.writer.layout] Each local header records the method and the MS-DOS time, UTC and clamped to 1980 through 2107. It sets flag `0x800` for a name that is not ASCII, and adds the extended timestamp when the time is from 1970 to 2106. A file's data is followed by a data descriptor (flag 8) with its CRC-32 and sizes, 8 bytes each once either passes 32 bits. Directory records say they were made on Unix and hold the mode with its file type in the external attributes.
7. r[std-archive.zip.writer.zip64] A size, compressed size or local offset of at least 2^32 - 1 uses all ones. A Zip64 extra field holds the value. At 65,535 entries or more, a Zip64 end record and its locator precede the end record. The same applies when the directory size or offset exceeds 32 bits. In either case the end record fields are all ones.
8. r[std-archive.zip.finish] `finish!(self) -> Result[W, ZipError]` ends the last entry, writes the central directory and the end records, flushes `inner`, and returns it.
9. r[std-archive.zip.writer.cost] A `write!` is one CRC-32 pass and one `inner.write!` for the bytes it produces. The writer holds the directory records, about 60 bytes and the name for each entry, and the DEFLATE encoder of the current entry.

See also: [Compress](compress.md), [Filesystem](fs.md), [IO](io.md).
