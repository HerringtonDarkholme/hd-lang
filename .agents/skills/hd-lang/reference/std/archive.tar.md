# Module `std.archive.tar`

Tar streams, read and written in order.

An [`Archive`] reads a stream: [`Archive.next`] returns the next entry's header, and
the archive itself is the [`Read`] source of that entry's body. A [`Builder`]
writes one: [`Builder.append`] a header and body per entry, then [`Builder.finish`]. It reads
ustar, PAX, GNU long names and the older GNU and star headers, and writes
ustar with a PAX record when a field does not fit. Wrap the stream in
`compress.Decoder` for `.tar.gz`. [`Archive.unpack`] writes entries under a directory
and refuses names that leave it.

## Examples

```hd
use std.archive.tar.{Archive, Builder, Header}
use std.io.{Cursor, Read}

fn pack_and_list!() -> void:
    let mut builder = Builder::new(Cursor::new([]))
    body := "hi there".to_utf8()
    let mut source = Cursor::new(body.clone())
    builder.append!(Header::new("a.txt", .File, u64(body.len())), &mut source).unwrap()
    packed := builder.finish!().unwrap().into_inner()
    let mut archive = Archive::new(Cursor::new(packed))
    header := archive.next!().unwrap().unwrap()
    assert_equal(header.name, "a.txt")
    assert_equal(header.size, 8)
    contents := archive.read_to_end!().unwrap()
    assert_equal(contents, body)
    assert(archive.next!().is_none())

pack_and_list!()
```

<a id="Header"></a>
## `Header`

```hd
pub struct Header:
    pub name: string
    pub kind: Kind
    pub size: u64
    pub mode: u32
    pub modified: Timestamp
    pub uid: u32
    pub gid: u32
```

One entry's metadata: name, kind, size, mode, modification time and owner.

Names and sizes have no length limit; the writer adds a PAX record when the
ustar fields are too small.


`impl Header`

<h3 id="Header.new"><code>pub fn new(name: string, kind: Kind, size: u64) -&gt; Header</code></h3>

Returns a header with mode 0o644 for a file or 0o755 otherwise, owner 0
and time 0.

The fixed defaults make archives reproducible.

#### Examples

```hd
use std.archive.tar.Header

header := Header::new("dir/", .Directory, 0)
assert_equal(header.mode, 0o755)
assert_equal(header.name, "dir/")
```

<a id="Archive"></a>
## `Archive`

```hd
pub struct Archive[R < Read]:
    # private fields omitted
```

A tar stream read in order.

[`Archive.next`] moves to the next entry and returns its header; read the body from the
archive itself, as a [`Read`] source. Skipping an entry skips its body.


`impl[R < Read] Archive[R]`

<h3 id="Archive.new"><code>pub fn new(inner: R) -&gt; Archive[R]</code></h3>

Returns an archive read from `inner`, such as a `compress.Decoder` for `.tar.gz`.


<h3 id="Archive.next"><code>pub fn next!(&amp;mut self) -&gt; Result[Header, TarError]?</code></h3>

Skips what is left of the current body, then returns the next header, or `.None` after the last entry.

#### Errors

Returns a [`TarError`] for a damaged header or a stream that ends early.


<h3 id="Archive.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

Returns `inner`, positioned after what was read.


<h3 id="Archive.unpack"><code>pub fn unpack!(&amp;mut self, dest: Path) -&gt; Result[void, TarError] $ FsRead + FsWrite</code></h3>

Writes every remaining entry under `dest`, creating parent directories.

An entry whose name or link target leaves `dest` stops it with
`InsecurePath`, so a hostile archive cannot write elsewhere.

#### Errors

Returns a [`TarError`] for a damaged stream, an insecure path, or a file
system failure.

#### Examples

```hd
use std.archive.tar.{Archive, Builder, Header}
use std.fs.{FsRead, FsWrite, MemoryFs, read_text}
use std.io.Cursor
use std.path.Path

fn extract!() -> void:
    let mut builder = Builder::new(Cursor::new([]))
    let mut body = Cursor::new("inside".to_utf8())
    builder.append!(Header::new("sub/a.txt", .File, 6), &mut body).unwrap()
    packed := builder.finish!().unwrap().into_inner()
    let mut archive = Archive::new(Cursor::new(packed))
    archive.unpack!(Path("/out")).unwrap()
    assert_equal(read_text!(Path("/out/sub/a.txt")).unwrap(), "inside")

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    extract!()
```

<a id="Builder"></a>
## `Builder`

```hd
pub struct Builder[W < Write]:
    # private fields omitted
```

A tar stream written in order.

[`Builder.append`] adds one entry; [`Builder.finish`] writes the two end blocks and returns
`inner`. Forgetting `finish!` leaves an archive that readers reject.


`impl[W < Write] Builder[W]`

<h3 id="Builder.new"><code>pub fn new(inner: W) -&gt; Builder[W]</code></h3>

Returns a builder that writes into `inner`.


<h3 id="Builder.append"><code>pub fn append![B &lt; Read](&amp;mut self, header: Header, body: &amp;mut B) -&gt; Result[void, TarError]</code></h3>

Writes `header`, then exactly `header.size` bytes read from `body`, padded to a block.

#### Errors

Returns `SizeMismatch` when `body` has fewer than `header.size` bytes, or an
I/O error from either side.


<h3 id="Builder.append_dir_all"><code>pub fn append_dir_all!(&amp;mut self, name: string, path: Path) -&gt; Result[void, TarError] $ FsRead</code></h3>

Adds the directory tree at `path` under `name`.

Regular files stream, and FIFOs carry their metadata. A kind that tar cannot
represent reports an I/O error.


<h3 id="Builder.finish"><code>pub fn finish!(self) -&gt; Result[W, TarError]</code></h3>

Writes the end of the archive, flushes `inner`, and returns it.


<a id="Kind"></a>
## `Kind`

```hd
pub enum Kind:
    File
    Directory
    Symlink(target: string)
    HardLink(target: string)
    Other(flag: u8)
```

What a tar entry is: a file, directory, symlink or hard link, or another kind by its flag.


<a id="TarError"></a>
## `TarError`

```hd
@error
pub enum TarError:
    @error("invalid tar header at byte $offset")
    InvalidHeader(offset: u64)
    @error("tar stream ends early")
    UnexpectedEnd
    @error("entry `$name` would be written outside the destination")
    InsecurePath(name: string)
    @error("entry `$name` body is not $expected bytes")
    SizeMismatch(name: string, expected: u64)
    @error("$error")
    Io(@from error: IoError)
    @error("$error")
    Fs(@from error: FsError)
```

Why a tar stream could not be read or written.

`InvalidHeader` and `UnexpectedEnd` mean the stream is damaged. `InsecurePath`
means an entry's name or link target would leave the destination of
[`Archive.unpack`]. `SizeMismatch` means a body was shorter than its header said.


Reference: [std.archive.tar](https://herringtondarkholme.github.io/hd-lang/std/archive/tar.html)
