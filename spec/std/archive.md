# Archive

Status: standard library specification draft.

This chapter defines `std.archive`, which `lib/std` writes in ordinary hd
over the language tier:

- `std.archive.tar`, tar streams read and written in order: `Archive`,
  its `Header` and `Kind`, `unpack!`, which writes an archive under a
  directory, and `Builder`, which writes one.

`std.archive` declares only its child modules. Code imports the items
of `std.archive.tar`, as in `use std.archive.tar.Archive`.

## Tar

A tar stream is a sequence of entries, each a 512-byte header block and
a body padded to a block, as POSIX `pax` defines it. `Archive` reads the
stream in order, as Go's `archive/tar` does: `next!` returns the next
entry's header, and the archive itself is the `Read` source of that
entry's body.

```text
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
6. r[std-archive.tar.next] `next!(&mut self) -> Result[Header, TarError]?` skips what is left of the current body and its padding, then returns `.Some(.Ok(header))` for the next entry. It returns `.None` after two zero blocks, after one zero block that ends the stream, or at the end of the stream before a header's first byte. After an error, every later call returns the same error.
7. r[std-archive.tar.header.fields] A header's `size` is its size field, `mode` its mode field's permission bits, at most `0o7777`, `modified` its time field in seconds, and `uid` and `gid` its owner fields. A numeric field is octal digits; spaces and NULs around them are ignored, and an empty field is 0. When its first byte's high bit is set, the field is a big-endian two's complement number of its remaining bits, as GNU tar writes large values.
8. r[std-archive.tar.header.text] A name or link name is its field up to the first NUL. Text that is not UTF-8 reads with U+FFFD for each bad sequence.
9. r[std-archive.tar.formats] The reader takes v7, ustar, star and GNU headers. A ustar header, magic `ustar` and NUL, joins its 155-byte prefix field, when not empty, before the name with a `/`; a star header, which also ends with `tar` and NUL, joins its 131-byte prefix. A GNU header, magic `ustar  ` and NUL, keeps times where ustar keeps the prefix, and reads the field as a prefix only when it is not a number, as Go reads archives Go 1.7 wrote. An old GNU sparse header's extension blocks are skipped.
10. r[std-archive.tar.pax] A type `x` entry holds PAX records for the entry after it, each `length key=value` and a newline. A type `g` entry holds records for every later entry; a later `g` record with an empty value removes one. Neither is returned. The records `path`, `linkpath`, `size`, `mtime`, `uid` and `gid` replace the header's field; an empty value keeps it. `mtime` is decimal seconds with an optional fraction, kept to the millisecond and rounded toward the past. An entry with a `GNU.sparse.` record is `Other(83)`, named by its `GNU.sparse.name` record when present.
11. r[std-archive.tar.gnu-long] A type `L` entry's body, up to its first NUL, is the next entry's name, and a type `K` entry's body its link name. Neither is returned. They replace a PAX `path` or `linkpath`.
12. r[std-archive.tar.special-limit] A PAX record entry or a GNU long name whose size passes 1 MiB is `.Err(.InvalidHeader(offset))`, as Go's reader limits it: their bodies are held in memory, so a hostile size stops there.
13. r[std-archive.tar.invalid] A header whose checksum matches neither the unsigned nor the signed sum of its block, the checksum field read as spaces, is `.Err(.InvalidHeader(offset))`, where `offset` is that of the entry's first header block. So is a numeric field that is neither octal nor base-256, a negative size, an owner past `u32`, or a time past a `Timestamp`'s range.
14. r[std-archive.tar.invalid.records] A malformed PAX record is `.Err(.InvalidHeader(offset))`. So is a `size`, `uid`, `gid` or `mtime` record that is not a number, and a NUL in a key or in a `path` or `linkpath` value. A zero block followed by a block that is not zero is too.
15. r[std-archive.tar.unexpected-end] A stream that ends inside a header, a record entry or the padding that `next!` skips is `.Err(.UnexpectedEnd)`.
16. r[std-archive.tar.body] `Archive[R]` implements `Read`: `read!` returns at most `max` bytes of the current entry's body, and an empty list once `size` bytes are read. Links, directories, devices and FIFOs have no body, whatever their size field says. A body that the stream cuts short is `.Err(IoError.InvalidData("tar stream ends early"))`.
17. r[std-archive.tar.cost] `next!` and `read!` take time linear in the bytes they read or skip, and hold one chunk of at most 64 KiB, one header block, and the current PAX records. A `read!` that the held chunk cannot answer reads `inner` directly, so a body is not copied by the archive.

## Unpacking

```text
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
2. r[std-archive.tar.unpack.names] A name is read the same way on every host: `/` and `\` both separate components, and empty and `.` components are dropped. A name that starts with `/` or `\`, whose first component holds a `:` (a drive, as `C:x`), that holds a `..` component or a NUL, is `.Err(.InsecurePath(name))` before anything of that entry is written. So is a hard link whose target is such a name.
3. r[std-archive.tar.unpack.links] A symlink's target is read from the link's directory. A target that is empty, starts with `/` or `\`, names a drive, or whose `..` components climb above `dest`, is `.Err(.InsecurePath(name))`. So is a name or a link target that passes through a symlink an earlier entry of the same `unpack!` made. Python's `tarfile.data_filter` refuses such a path when its real location leaves the destination.
4. r[std-archive.tar.unpack.modes] A file's and a directory's mode is the header's mode with the set-user-ID, set-group-ID and sticky bits and the group and other write bits cleared (`mode & 0o755`), as Python's data filter does. Directory modes are set after the last entry, so a read-only directory still takes its entries. Times and owners are not set.
5. r[std-archive.tar.unpack.cost] `unpack!` holds one chunk and the names of the symlinks it made. It costs one `fs.create!` and one write per chunk of each file, and, while it has made a symlink, one set lookup per component of each name.

> **Why.** `unpack!` refuses what Python 3.14's default filter refuses.
> It reads `\` and `C:` as Windows would on every host, so an archive
> that unpacks safely on one host does so on all. Go's
> reader checks names only under `GODEBUG=tarinsecurepath=0`, and only
> names, not link targets.

## Building

```text
use std.archive.tar.{Builder, Header, TarError}
use std.fs.FsRead
use std.io.Cursor
use std.path.Path

fn one_file!(name: string, body: List[u8]) -> Result[List[u8], TarError]:
    let mut builder = Builder::new(Cursor::new([]))
    let mut source = Cursor::new(body)
    builder.append!(Header::new(name, .File, u64(body.len())), &mut source)?
    .Ok(builder.finish!()?.into_inner())

fn tree!(root: Path) -> Result[List[u8], TarError] $ FsRead:
    let mut builder = Builder::new(Cursor::new([]))
    builder.append_dir_all!("pkg", root)?
    .Ok(builder.finish!()?.into_inner())
```

1. r[std-archive.tar.builder] `Builder[W < Write]` is a struct with private fields. `Builder::new(inner: W) -> Builder[W]` returns a builder that writes a tar stream into `inner`.
2. r[std-archive.tar.append] `append![B < Read](&mut self, header: Header, body: &mut B) -> Result[void, TarError]` writes the header, then `header.size` bytes read from `body` for a `File` or an `Other` entry, padded with zeros to a block. Other kinds take no body.
3. r[std-archive.tar.append.size] When `body` ends before `header.size` bytes, `append!` returns `.Err(.SizeMismatch(name, size))`. It reads no further than `header.size` bytes.
4. r[std-archive.tar.append.ustar] The header is a ustar block, magic `ustar` and NUL, version `00`. A name longer than 100 bytes is split at a `/` into the 155-byte prefix and the 100-byte name when it can be, as Go splits it. Numbers are octal, and time is whole seconds, rounded toward the past.
5. r[std-archive.tar.append.pax] A field ustar cannot hold is written as a PAX record in a type `x` entry before the block, as Go writes it. These are a name or link target that is not ASCII or does not fit, a time before 1970 or past 8^11 seconds, a size of 8 GiB or more, and an owner past `0o7777777`. The ustar field then holds 0 or nothing. `Archive` reads every such entry back as written.
6. r[std-archive.tar.append-dir-all] `append_dir_all!(&mut self, name: string, path: Path) -> Result[void, TarError] $ FsRead` appends a `Directory` named `name` with a trailing `/`, unless `name` is empty or `.`, then each entry under `path`, depth first in name order as `list_dir!` lists them. Directory names end with `/`, files are streamed from `fs.open!`, and a symlink keeps its target. The provider's mode and time are kept when it reports them.
7. r[std-archive.tar.finish] `finish!(self) -> Result[W, TarError]` writes the last padding and two zero blocks, flushes `inner`, and returns it.
8. r[std-archive.tar.builder.cost] `append!` holds one chunk; a header, the first body chunk and the previous entry's padding go to `inner` in one `write!`, and each later chunk in one more.

See also: [Compress](compress.md), [Filesystem](fs.md), [IO](io.md).
