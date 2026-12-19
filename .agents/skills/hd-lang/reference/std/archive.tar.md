# Module `std.archive.tar`

Tar streams, read and written in order.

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

One entry's metadata. Names and sizes have no length limit: the writer adds a PAX record when ustar's fields are too small.

`impl Header`

<h3 id="Header.new"><code>pub fn new(name: string, kind: Kind, size: u64) -&gt; Header</code></h3>

A header with mode 0o644 for a file or 0o755 otherwise, owner 0 and time 0, so archives are reproducible.

<a id="Archive"></a>
## `Archive`

```hd
pub struct Archive[R < Read]:
    # private fields omitted
```

A tar stream read in order: `next!` moves to the next entry and returns its header; `read!` reads that entry's body.

`impl Archive`

<h3 id="Archive.new"><code>pub fn new(inner: R) -&gt; Archive[R]</code></h3>

An archive read from `inner`, for example a `compress.Decoder` for `.tar.gz`.

<h3 id="Archive.next"><code>pub fn next!(&amp;mut self) -&gt; Result[Header, TarError]?</code></h3>

Skips what is left of the current body, then returns the next header, or `.None` after the last entry.

<h3 id="Archive.into_inner"><code>pub fn into_inner(self) -&gt; R</code></h3>

Returns `inner`, positioned after what was read.

<h3 id="Archive.unpack"><code>pub fn unpack!(&amp;mut self, dest: Path) -&gt; Result[void, TarError] $ FsRead + FsWrite</code></h3>

Writes every remaining entry under `dest`. An entry whose name or link target leaves `dest` stops it with `.InsecurePath`.

<a id="Builder"></a>
## `Builder`

```hd
pub struct Builder[W < Write]:
    # private fields omitted
```

A tar stream written in order. `finish!` writes the two end blocks and returns `inner`.

`impl Builder`

<h3 id="Builder.new"><code>pub fn new(inner: W) -&gt; Builder[W]</code></h3>

A builder that writes into `inner`.

<h3 id="Builder.append"><code>pub fn append![B &lt; Read](&amp;mut self, header: Header, body: &amp;mut B) -&gt; Result[void, TarError]</code></h3>

Writes `header`, then exactly `header.size` bytes read from `body`, padded to a block.

<h3 id="Builder.append_dir_all"><code>pub fn append_dir_all!(&amp;mut self, name: string, path: Path) -&gt; Result[void, TarError] $ FsRead</code></h3>

Adds the tree at `path` under `name`; regular files stream, FIFOs carry metadata, and unrepresentable kinds report an I/O error.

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

What an entry is. Device, FIFO, sparse and contiguous entries keep their type flag in `Other`.

<a id="TarError"></a>
## `TarError`

```hd
pub enum TarError:
    InvalidHeader(offset: u64)
    UnexpectedEnd
    InsecurePath(name: string)
    SizeMismatch(name: string, expected: u64)
    Io(@from error: IoError)
    Fs(@from error: FsError)
```

Why a tar stream could not be read or written.

Reference: [std.archive.tar](https://herringtondarkholme.github.io/hd-lang/std/archive/tar.html)
