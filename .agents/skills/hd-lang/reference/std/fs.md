# Module `std.fs`

Read and write files and directories.

Use `std.fs` when a program reads a config file, writes a report, lists a
directory or moves files around. A function that reads needs [`FsRead`] in its
row, and one that writes needs [`FsWrite`]. A program run by `hd` gets the
real file system. In a test, install [`MemoryFs`], an in-memory file system,
so nothing touches the disk.

Most programs only need [`read_text`] and [`write_text`]. Reach for [`open`] and
[`create`] for large files or reading in pieces, [`write_atomic`] when a crash
must not leave half a file, and [`MemoryFs`] in tests.

## Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path

fn bump!(path: Path) -> Result[i64, FsError] $ FsRead + FsWrite:
    count := read_text!(path).ok().and_then(fn(text): text.trim().parse::[i64]().ok()).unwrap_or(0) + 1
    write_text!(path, "$count")?
    .Ok(count)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    assert_equal(bump!(Path("visits.txt")), .Ok(1))
    assert_equal(bump!(Path("visits.txt")), .Ok(2))
```

<a id="FileId"></a>
## `FileId`

```hd
pub struct FileId:
    # private fields omitted
```

An opaque file identity that two entries share when they are the same file, such as hard links to one file.

Compare or hash it; its contents carry no meaning. It is absent from an
[`Entry`] when the provider cannot report one.

<a id="Entry"></a>
## `Entry`

```hd
pub struct Entry:
    pub path: Path
    pub kind: EntryKind
    pub size: u64
    pub modified: Timestamp? = .None
    pub mode: u32? = .None
    pub name: string
    pub changed: Timestamp? = .None
    pub file_id: FileId? = .None
    pub accessed: Timestamp? = .None
    pub created: Timestamp? = .None
    pub readonly: bool = false
```

What the file system knows about one path: its kind, size, name and, when
the provider reports them, times and permissions.

[`stat`], [`lstat`], [`list_dir`], [`walk`] and [`File.metadata`] return entries. Use
`name` for the last path component and `path` for the full path. The fields
after `size` are optional because not every provider can report them.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, stat, write_text}
use std.path.Path

fn describe!(path: Path) -> string $ FsRead:
    match stat!(path).unwrap():
        .Some(entry) => "${entry.name}: ${entry.size} bytes"
        .None => "missing"

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("notes.txt"), "hello").unwrap()
    assert_equal(describe!(Path("notes.txt")), "notes.txt: 5 bytes")
    assert_equal(describe!(Path("other.txt")), "missing")
```

<a id="Entry.path"></a>
### `Entry.path`

```hd
pub path: Path
```

The entry's path.

<a id="Entry.kind"></a>
### `Entry.kind`

```hd
pub kind: EntryKind
```

The entry's kind.

<a id="Entry.size"></a>
### `Entry.size`

```hd
pub size: u64
```

The file's length in bytes.

<a id="Entry.modified"></a>
### `Entry.modified`

```hd
pub modified: Timestamp? = .None
```

The modification time, when the provider can report it.

<a id="Entry.mode"></a>
### `Entry.mode`

```hd
pub mode: u32? = .None
```

The permission bits, `0o7777` at most, when the provider can report them; Windows derives them.

<a id="Entry.name"></a>
### `Entry.name`

```hd
pub name: string
```

The entry’s file name, supplied by its provider without reinterpreting its path.

<a id="Entry.changed"></a>
### `Entry.changed`

```hd
pub changed: Timestamp? = .None
```

The metadata-change time, never the creation or birth time; absent when unavailable.

<a id="Entry.file_id"></a>
### `Entry.file_id`

```hd
pub file_id: FileId? = .None
```

The identity of this entry, absent when its provider cannot report one.

<a id="Entry.accessed"></a>
### `Entry.accessed`

```hd
pub accessed: Timestamp? = .None
```

The last access time, when the provider can report it.

<a id="Entry.created"></a>
### `Entry.created`

```hd
pub created: Timestamp? = .None
```

The creation time, absent when the provider cannot identify a true birth time.

<a id="Entry.readonly"></a>
### `Entry.readonly`

```hd
pub readonly: bool = false
```

Whether metadata marks the entry read-only; this is not an access preflight.

<a id="FileTimes"></a>
## `FileTimes`

```hd
pub struct FileTimes:
    # private fields omitted
```

A set of timestamps to change on a file; any time you leave unset stays as it is.

Build it with `FileTimes::new()` and pass it to [`File.set_times`].

`impl FileTimes`

<h3 id="FileTimes.new"><code>pub fn new() -&gt; FileTimes</code></h3>

Returns a set that changes no time.

<h3 id="FileTimes.set_accessed"><code>pub fn set_accessed(self, time: Timestamp) -&gt; FileTimes</code></h3>

Returns the set with the access time to change set to `time`.

<h3 id="FileTimes.set_modified"><code>pub fn set_modified(self, time: Timestamp) -&gt; FileTimes</code></h3>

Returns the set with the modification time to change set to `time`.

<a id="OpenOptions"></a>
## `OpenOptions`

```hd
pub struct OpenOptions:
    # private fields omitted
```

A description of how to open a file: for reading, writing or appending, and
whether to create or empty it.

Use it when [`open`] (read only) and [`create`] (new or emptied, write only) do
not fit: appending to a log, updating part of a file, or creating a file
only when it does not exist yet. Start with `OpenOptions::new()`, switch on
what you need, then call [`open`]. Every flag starts off, and you must turn on
[`OpenOptions.read`], [`OpenOptions.write`] or [`OpenOptions.append`].

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, OpenOptions, read_text, write_text}
use std.io.Write
use std.path.Path

fn log_line!(path: Path, byte: u8) -> void $ FsWrite:
    using! log = OpenOptions::new().append(true).create(true).open!(path).unwrap()
    log.write!([byte]).unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("log.txt"), "a").unwrap()
    log_line!(Path("log.txt"), 98)
    assert_equal(read_text!(Path("log.txt")), .Ok("ab"))
```

`impl OpenOptions`

<h3 id="OpenOptions.new"><code>pub fn new() -&gt; *mut OpenOptions</code></h3>

Returns options with every flag off.

Turn on at least one of [`OpenOptions.read`], [`OpenOptions.write`] or [`OpenOptions.append`] before calling [`open`].

<h3 id="OpenOptions.read"><code>pub fn read(*mut self, enabled: bool) -&gt; *mut OpenOptions</code></h3>

Allows reading from the opened file; returns the options so calls chain.

<h3 id="OpenOptions.write"><code>pub fn write(*mut self, enabled: bool) -&gt; *mut OpenOptions</code></h3>

Allows writing to the opened file at its cursor, from the start of the file; returns the options so calls chain.

<h3 id="OpenOptions.append"><code>pub fn append(*mut self, enabled: bool) -&gt; *mut OpenOptions</code></h3>

Makes every write go to the end of the file, whatever the cursor says; returns the options so calls chain.

Use it for logs.

<h3 id="OpenOptions.truncate"><code>pub fn truncate(*mut self, enabled: bool) -&gt; *mut OpenOptions</code></h3>

Empties an existing file when it is opened; returns the options so calls chain.

It needs [`OpenOptions.write`] or [`OpenOptions.append`], and with [`OpenOptions.append`] it also needs [`OpenOptions.create_new`].
Otherwise [`open`] fails with `.Err(.Other(..))`.

<h3 id="OpenOptions.create"><code>pub fn create(*mut self, enabled: bool) -&gt; *mut OpenOptions</code></h3>

Creates the file when it does not exist; returns the options so calls chain.

It needs [`OpenOptions.write`] or [`OpenOptions.append`], or [`open`] fails with `.Err(.Other(..))`.

<h3 id="OpenOptions.create_new"><code>pub fn create_new(*mut self, enabled: bool) -&gt; *mut OpenOptions</code></h3>

Creates the file and fails with `.Err(.AlreadyExists(path))` when
something is already there; returns the options so calls chain.

Use it to claim a name, such as a lock file, without overwriting another
program's file.

#### Examples

```hd
use std.fs.{FsError, FsWrite, MemoryFs, OpenOptions}
use std.path.Path

fn claim!(path: Path) -> Result[void, FsError] $ FsWrite:
    using! file = OpenOptions::new().write(true).create_new(true).open!(path)?
    .Ok(())

fs := MemoryFs::new()
$.with(FsWrite=fs):
    lock := Path("app.lock")
    assert_equal(claim!(lock), .Ok(()))
    assert_equal(claim!(lock), .Err(FsError.AlreadyExists(lock)))
```

<h3 id="OpenOptions.open"><code>pub fn open!(self, path: Path) -&gt; Result[*mut dyn File, FsError] $ FsWrite</code></h3>

Opens the file at `path` as these options say and returns the [`File`].

It needs [`FsWrite`], and [`FsRead`] too when the options include [`OpenOptions.read`].

#### Errors

Options that make no sense together, such as no access at all, give
`.Err(.Other(..))`. A missing file without [`create`] is
`.Err(.NotFound(path))`.

<a id="TempDir"></a>
## `TempDir`

```hd
pub struct TempDir:
    pub path: Path
    # private fields omitted
```

A fresh temporary directory that is removed, with everything in it, when its
`using!` scope ends.

Use it as scratch space for a job: unpacking an archive, staging a build, or
a test that needs real files. Put files under `path`. Call [`TempDir.close`] to remove
it at a chosen moment and learn whether removal failed, or [`TempDir.keep`] to leave
it on disk.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, temp_dir, write_text}

fn scratch!() -> Result[string, FsError] $ FsRead + FsWrite:
    using! dir = temp_dir!("job")?
    file := dir.path.join("out.txt")
    write_text!(file, "scratch")?
    read_text!(file)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    assert_equal(scratch!(), .Ok("scratch"))
```

<a id="TempDir.path"></a>
### `TempDir.path`

```hd
pub path: Path
```

The created directory path; editing it does not change the tree owned by this guard.

`impl TempDir`

<h3 id="TempDir.close"><code>pub fn close!(self) -&gt; Result[void, FsError]</code></h3>

Removes the directory and everything in it now, and returns the first
error if removal failed.

Closing twice is harmless. Use it instead of waiting for the scope to
end when you need to know the cleanup worked.

#### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, stat, temp_dir}
use std.path.Path

fn run_job!() -> Result[Path, FsError] $ FsWrite:
    dir := temp_dir!("job")?
    dir.close!()?
    .Ok(dir.path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    gone := run_job!().unwrap()
    assert_equal(stat!(gone).unwrap(), .None)
```

<h3 id="TempDir.keep"><code>pub fn keep(self) -&gt; Path</code></h3>

Stops the cleanup and returns the directory's path, so the directory
stays on disk.

Use it to keep the output of a failed run for inspection.

#### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, stat, temp_dir}
use std.path.Path

fn keep_output!() -> Path $ FsWrite:
    temp_dir!("keep").unwrap().keep()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    path := keep_output!()
    assert(stat!(path).unwrap().is_some())
```

<a id="TempFile"></a>
## `TempFile`

```hd
pub struct TempFile:
    pub path: Path
    pub file: *mut dyn File
    # private fields omitted
```

A temporary file, open for reading and writing, that is closed and removed
when its `using!` scope ends.

`path` names the file and `file` is the open [`File`]. Use it for scratch data
that must not outlive the job.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, read_bytes, temp_file}
use std.io.Write

fn stash!(bytes: List[u8]) -> List[u8] $ FsRead + FsWrite:
    using! scratch = temp_file!("sort").unwrap()
    scratch.file.write!(bytes).unwrap()
    read_bytes!(scratch.path).unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    assert_equal(stash!([3, 1, 2]), [3, 1, 2])
```

<a id="MemoryFs"></a>
## `MemoryFs`

```hd
pub struct MemoryFs:
    # private fields omitted
```

A file system kept in memory, for tests.

Install it as both providers and the code under test reads and writes files
that vanish when the test ends, and every run starts empty. Create it with
`MemoryFs::new()`. Like a real disk, it does not create parent directories
for you: call [`create_dir_all`] before writing into a new directory. Use
`set_modified` and [`MemoryFs.set_kind`] to script details a test needs.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path

fn greet!(name: Path) -> Result[string, FsError] $ FsRead:
    .Ok("hello ${read_text!(name)?.trim()}")

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("name.txt"), "Ada\n").unwrap()
    assert_equal(greet!(Path("name.txt")), .Ok("hello Ada"))
```

`impl MemoryFs`

<h3 id="MemoryFs.new"><code>pub fn new() -&gt; *mut MemoryFs</code></h3>

Returns an empty in-memory file system, as a box the providers and the test share.

<h3 id="MemoryFs.with_dialect"><code>pub fn with_dialect(dialect: Dialect) -&gt; *mut MemoryFs</code></h3>

Returns an empty in-memory file system whose paths follow the `Posix` or
the `Windows` rules.

Use it to test code that handles Windows paths, such as drive letters
and backslashes, on any machine. `MemoryFs::new()` uses `Posix`.

#### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, create_dir_all, read_text, write_text}
use std.path.{Dialect, Path}

fn save_on_c!(text: string) -> Result[void, FsError] $ FsWrite:
    create_dir_all!(Path("C:\\data"))?
    write_text!(Path("C:\\data\\a.txt"), text)

fs := MemoryFs::with_dialect(.Windows)
$.with(FsRead=fs, FsWrite=fs):
    save_on_c!("x").unwrap()
    assert_equal(read_text!(Path("C:\\data\\a.txt")), .Ok("x"))
```

<h3 id="MemoryFs.set_modified"><code>pub fn set_modified(&amp;mut self, path: Path, time: Timestamp) -&gt; Result[void, FsError]</code></h3>

Sets the modification time of an existing entry, so a test can control
`Entry.modified` without a clock.

#### Errors

A missing path is `.Err(.NotFound(path))`.

#### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, stat, write_text}
use std.path.Path
use std.time.Timestamp

fn modified_at!(path: Path) -> Timestamp? $ FsRead:
    stat!(path).unwrap().unwrap().modified

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "x").unwrap()
    fs.set_modified(Path("a.txt"), Timestamp::from_unix_milliseconds(5000)).unwrap()
    assert_equal(modified_at!(Path("a.txt")), .Some(Timestamp::from_unix_milliseconds(5000)))
```

<h3 id="MemoryFs.set_kind"><code>pub fn set_kind(&amp;mut self, path: Path, kind: EntryKind) -&gt; Result[void, FsError]</code></h3>

Makes an existing file report a different [`EntryKind`], such as `Fifo` or
`Socket`, so a test can exercise code that skips special files.

#### Errors

Only [`File`], `Fifo`, `Socket`, `BlockDevice` and `CharDevice` are
accepted; anything else is `.Err(.Other(..))`. A missing path is
`.Err(.NotFound(path))`.

#### Examples

```hd
use std.fs.{EntryKind, FsRead, FsWrite, MemoryFs, stat, write_text}
use std.path.Path

fn is_regular!(path: Path) -> bool $ FsRead:
    stat!(path).unwrap().unwrap().kind == EntryKind.File

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("pipe"), "").unwrap()
    assert(is_regular!(Path("pipe")))
    fs.set_kind(Path("pipe"), .Fifo).unwrap()
    assert(!is_regular!(Path("pipe")))
```

<a id="FsError"></a>
## `FsError`

```hd
@error
pub enum FsError:
    @error("not found: ${path}")
    NotFound(path: Path)
    @error("permission denied: ${path}")
    PermissionDenied(path: Path)
    @error("access to ${path} is not granted")
    NotGranted(path: Path)
    @error("already exists: ${path}")
    AlreadyExists(path: Path)
    @error("not a directory: ${path}")
    NotADirectory(path: Path)
    @error("is a directory: ${path}")
    IsADirectory(path: Path)
    @error("invalid UTF-8: ${path}")
    InvalidUtf8(path: Path)
    @error("$message")
    Other(message: string)
```

The ways a file system call fails.

Every function in `std.fs` returns `Result[T, FsError]`. Match on the
variant to react to one case, such as a missing file, and pass the rest up
with `?`. `NotFound`, `PermissionDenied`, `NotGranted`, `AlreadyExists`,
`NotADirectory` and `IsADirectory` carry the path that failed. `InvalidUtf8`
means a text read met bytes that are not UTF-8; read the file with
[`read_bytes`] instead. `NotGranted` means the program was not given access to
that path. `Other` carries a message for anything else.

### Examples

```hd
use std.fs.{FsRead, MemoryFs, read_text}
use std.path.Path

fn settings!() -> string $ FsRead:
    match read_text!(Path("settings.toml")):
        .Ok(text) => text
        .Err(.NotFound(_)) => "defaults"
        .Err(error) => panic("$error")

fs := MemoryFs::new()
$.with(FsRead=fs):
    assert_equal(settings!(), "defaults")
```

<a id="EntryKind"></a>
## `EntryKind`

```hd
pub enum EntryKind:
    File
    Directory
    Symlink
    Fifo
    Socket
    BlockDevice
    CharDevice
    Other
```

What kind of thing an [`Entry`] is: a regular [`File`], a `Directory`, a
`Symlink`, or a special file such as a `Fifo` or `Socket`.

Check it before treating an entry as a file or descending into it. A symlink
shows up as `Symlink` only from [`lstat`], [`list_dir`] and [`walk`]; [`stat`]
follows it and reports the kind of its target.

### Examples

```hd
use std.fs.{EntryKind, FsRead, FsWrite, MemoryFs, create_dir_all, stat, write_text}
use std.path.Path

fn kind_of!(path: Path) -> EntryKind? $ FsRead:
    stat!(path).ok().and_then(fn(found): found).map(fn(entry): entry.kind)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("logs")).unwrap()
    write_text!(Path("logs/today.txt"), "ok").unwrap()
    assert_equal(kind_of!(Path("logs")), .Some(EntryKind.Directory))
    assert_equal(kind_of!(Path("logs/today.txt")), .Some(EntryKind.File))
    assert_equal(kind_of!(Path("nothing")), .None)
```

<a id="CopyTreeError"></a>
## `CopyTreeError`

```hd
@error
pub enum CopyTreeError:
    @error(transparent)
    Fs(@from error: FsError)
    @error("destination $to is inside source $from")
    DestinationInsideSource(from: Path, to: Path)
```

Why [`copy_dir_all`] failed: a file system error, or a destination inside the tree being copied.

`Fs` wraps the [`FsError`]. `DestinationInsideSource` is returned before any
copying starts, because the copy would never finish.

<a id="FsRead"></a>
## `FsRead`

```hd
pub trait FsRead:
    fn read_bytes!(&self, path: Path) -> Result[List[u8], FsError]
    fn read_text!(&self, path: Path) -> Result[string, FsError]
    fn list_dir!(&self, path: Path) -> Result[List[Entry], FsError]
    fn stat!(&self, path: Path) -> Result[Entry?, FsError]
    fn canonicalize!(&self, path: Path) -> Result[Path, FsError]
    fn lstat!(&self, path: Path) -> Result[Entry?, FsError]
    fn read_link!(&self, path: Path) -> Result[Path?, FsError]
    fn open!(&self, path: Path) -> Result[*mut dyn File, FsError]
```

The capability to read the file system.

A function that reads files, lists directories or looks up metadata declares
`$ FsRead`. Most code calls the free functions in this module, such as
[`read_text`], which use the installed provider. Implement the trait only to
provide a different file system.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path

fn line_count!(path: Path) -> usize $ FsRead:
    read_text!(path).map(fn(text): text.lines().count()).unwrap_or(0)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("list.txt"), "a\nb\nc").unwrap()
    assert_equal(line_count!(Path("list.txt")), 3)
    assert_equal(line_count!(Path("missing.txt")), 0)
```

<h3 id="FsRead.read_bytes"><code>fn read_bytes!(&amp;self, path: Path) -&gt; Result[List[u8], FsError]</code></h3>

<h3 id="FsRead.read_text"><code>fn read_text!(&amp;self, path: Path) -&gt; Result[string, FsError]</code></h3>

<h3 id="FsRead.list_dir"><code>fn list_dir!(&amp;self, path: Path) -&gt; Result[List[Entry], FsError]</code></h3>

<h3 id="FsRead.stat"><code>fn stat!(&amp;self, path: Path) -&gt; Result[Entry?, FsError]</code></h3>

<h3 id="FsRead.canonicalize"><code>fn canonicalize!(&amp;self, path: Path) -&gt; Result[Path, FsError]</code></h3>

<h3 id="FsRead.lstat"><code>fn lstat!(&amp;self, path: Path) -&gt; Result[Entry?, FsError]</code></h3>

<h3 id="FsRead.read_link"><code>fn read_link!(&amp;self, path: Path) -&gt; Result[Path?, FsError]</code></h3>

<h3 id="FsRead.open"><code>fn open!(&amp;self, path: Path) -&gt; Result[*mut dyn File, FsError]</code></h3>

<a id="File"></a>
## `File`

```hd
pub trait File < Read & ReadAt & Write & Seek & AsyncDisposable:
    fn host_handle(&self) -> u64?
    fn set_len!(&mut self, length: u64) -> Result[void, IoError]
    fn sync_all!(&mut self) -> Result[void, IoError]
    fn sync_data!(&mut self) -> Result[void, IoError]
    fn metadata!(&self) -> Result[Entry, IoError]
    fn set_times!(&mut self, times: FileTimes) -> Result[void, IoError]
    fn set_modified!(&mut self, time: Timestamp) -> Result[void, IoError]
```

An open file that you read, write and seek in pieces.

Get one from [`open`] for reading, or from [`OpenOptions`] for writing. Use a
`File` for large files, for files you read as they arrive, or when you need
to seek. For a small file, [`read_text`] and [`write_text`] are simpler. Bind
the file with `using!` so it is closed when the scope ends. Which of reading
and writing works depends on how it was opened; the wrong one returns an
[`IoError`], and every call after closing returns `IoError.Closed`.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, open, write_text}
use std.io.{Read, Seek, SeekFrom}
use std.path.Path

fn tail_from!(path: Path, offset: u64) -> string $ FsRead:
    using! file = open!(path).unwrap()
    file.seek!(.Start(offset)).unwrap()
    file.read_to_string!().unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("data.txt"), "hello world").unwrap()
    assert_equal(tail_from!(Path("data.txt"), 6), "world")
```

<h3 id="File.host_handle"><code>fn host_handle(&amp;self) -&gt; u64?</code></h3>

Returns the host's number for this file, or `.None` for a file that is not a host handle.

Ordinary programs never need it.

<h3 id="File.set_len"><code>fn set_len!(&amp;mut self, length: u64) -&gt; Result[void, IoError]</code></h3>

Cuts the file to `length` bytes, or extends it with zero bytes, and
leaves the cursor where it is.

The file must be open for writing.

#### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, OpenOptions, read_text, write_text}
use std.path.Path

fn shorten!(path: Path, length: u64) -> void $ FsWrite:
    using! file = OpenOptions::new().write(true).open!(path).unwrap()
    file.set_len!(length).unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "hello world").unwrap()
    shorten!(Path("a.txt"), 5)
    assert_equal(read_text!(Path("a.txt")), .Ok("hello"))
```

<h3 id="File.sync_all"><code>fn sync_all!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Waits until the file's data and metadata have reached the storage device.

Call it before you report a write as saved. For replacing a whole file,
[`write_atomic`] is simpler.

<h3 id="File.sync_data"><code>fn sync_data!(&amp;mut self) -&gt; Result[void, IoError]</code></h3>

Waits until the file's data has reached the storage device, without waiting for metadata such as the modification time.

Faster than [`File.sync_all`] when only the content must survive a crash.

<h3 id="File.metadata"><code>fn metadata!(&amp;self) -&gt; Result[Entry, IoError]</code></h3>

Returns the [`Entry`] for this open file, with its current size.

Use it to learn the length before reading, without a second path lookup.

#### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, open, write_text}
use std.path.Path

fn length_of!(path: Path) -> u64 $ FsRead:
    using! file = open!(path).unwrap()
    file.metadata!().unwrap().size

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "hello").unwrap()
    assert_equal(length_of!(Path("a.txt")), 5)
```

<h3 id="File.set_times"><code>fn set_times!(&amp;mut self, times: FileTimes) -&gt; Result[void, IoError]</code></h3>

Changes the access and modification times named in `times`; the others stay as they are.

The file must be open for writing.

<h3 id="File.set_modified"><code>fn set_modified!(&amp;mut self, time: Timestamp) -&gt; Result[void, IoError]</code></h3>

Changes the modification time and leaves the access time alone.

The file must be open for writing.

<a id="FsWrite"></a>
## `FsWrite`

```hd
pub trait FsWrite:
    fn open_options!(*mut self, path: Path, options: OpenOptions) -> Result[*mut dyn File, FsError]
    fn write_bytes!(&mut self, path: Path, bytes: List[u8]) -> Result[void, FsError]
    fn write_text!(&mut self, path: Path, text: string) -> Result[void, FsError]
    fn append_text!(&mut self, path: Path, text: string) -> Result[void, FsError]
    fn create_dir_all!(&mut self, path: Path) -> Result[void, FsError]
    fn create_dir!(&mut self, path: Path) -> Result[void, FsError]
    fn remove_file!(&mut self, path: Path) -> Result[void, FsError]
    fn remove_dir!(&mut self, path: Path) -> Result[void, FsError]
    fn remove!(&mut self, path: Path) -> Result[void, FsError]
    fn rename!(&mut self, from: Path, to: Path) -> Result[void, FsError]
    fn copy!(&mut self, from: Path, to: Path) -> Result[void, FsError]
    fn create_temp_dir!(&mut self, prefix: string) -> Result[Path, FsError]
    fn remove_dir_all!(&mut self, path: Path) -> Result[void, FsError]
    fn remove_temp_dir!(&mut self, path: Path) -> Result[void, FsError]
    fn append_bytes!(&mut self, path: Path, bytes: List[u8]) -> Result[void, FsError]
    fn symlink!(&mut self, target: Path, link: Path) -> Result[void, FsError]
    fn hard_link!(&mut self, original: Path, link: Path) -> Result[void, FsError]
    fn set_permissions!(&mut self, path: Path, mode: u32) -> Result[void, FsError]
    fn set_readonly!(&mut self, path: Path, readonly: bool) -> Result[void, FsError]
    fn create!(&mut self, path: Path) -> Result[(*mut dyn FileWriter)?, FsError]
```

The capability to change the file system: write, create, copy, move and
remove files and directories.

A function that writes declares `$ FsWrite`, and a function that only reads
cannot change anything. Most code calls the free functions in this module,
such as [`write_text`]. Implement the trait only to provide a different file
system.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path

fn save_report!(body: string) -> void $ FsWrite:
    write_text!(Path("report.txt"), body).unwrap()

fs := MemoryFs::new()
$.with(FsWrite=fs):
    save_report!("done")
$.with(FsRead=fs):
    assert_equal(read_text!(Path("report.txt")), .Ok("done"))
```

<h3 id="FsWrite.open_options"><code>fn open_options!(*mut self, path: Path, options: OpenOptions) -&gt; Result[*mut dyn File, FsError]</code></h3>

Opens with selected flags, retaining this provider as the handle owner.

<h3 id="FsWrite.write_bytes"><code>fn write_bytes!(&amp;mut self, path: Path, bytes: List[u8]) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.write_text"><code>fn write_text!(&amp;mut self, path: Path, text: string) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.append_text"><code>fn append_text!(&amp;mut self, path: Path, text: string) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.create_dir_all"><code>fn create_dir_all!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.create_dir"><code>fn create_dir!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.remove_file"><code>fn remove_file!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.remove_dir"><code>fn remove_dir!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.remove"><code>fn remove!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.rename"><code>fn rename!(&amp;mut self, from: Path, to: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.copy"><code>fn copy!(&amp;mut self, from: Path, to: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.create_temp_dir"><code>fn create_temp_dir!(&amp;mut self, prefix: string) -&gt; Result[Path, FsError]</code></h3>

<h3 id="FsWrite.remove_dir_all"><code>fn remove_dir_all!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.remove_temp_dir"><code>fn remove_temp_dir!(&amp;mut self, path: Path) -&gt; Result[void, FsError]</code></h3>

Removes an owned temporary tree; custom providers default to plain removal.

<h3 id="FsWrite.append_bytes"><code>fn append_bytes!(&amp;mut self, path: Path, bytes: List[u8]) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.symlink"><code>fn symlink!(&amp;mut self, target: Path, link: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.hard_link"><code>fn hard_link!(&amp;mut self, original: Path, link: Path) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.set_permissions"><code>fn set_permissions!(&amp;mut self, path: Path, mode: u32) -&gt; Result[void, FsError]</code></h3>

<h3 id="FsWrite.set_readonly"><code>fn set_readonly!(&amp;mut self, path: Path, readonly: bool) -&gt; Result[void, FsError]</code></h3>

Changes read-only state while preserving every other permission bit.

<h3 id="FsWrite.create"><code>fn create!(&amp;mut self, path: Path) -&gt; Result[(*mut dyn FileWriter)?, FsError]</code></h3>

<a id="FileWriter"></a>
## `FileWriter`

```hd
pub trait FileWriter < Write & AsyncDisposable
```

A file opened by [`create`] for writing in chunks.

Write bytes with `write!`, and bind it with `using!` so it is closed when the
scope ends.

<a id="open"></a>
## `open`

```hd
pub fn open!(path: Path) -> Result[*mut dyn File, FsError] $ FsRead
```

Opens the file at `path` for reading and returns a [`File`] you read in
pieces.

Use it for large files, for reading part of a file, or for seeking. For a
small file, [`read_text`] is simpler. To write, use [`OpenOptions`] or [`create`].
Bind the result with `using!` so the file is closed.

### Errors

A missing file is `.Err(.NotFound(path))`, and a directory is
`.Err(.IsADirectory(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, open, write_text}
use std.io.Read
use std.path.Path

fn read_all!(path: Path) -> Result[string, FsError] $ FsRead:
    using! file = open!(path)?
    .Ok(file.read_to_string!().unwrap())

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("log.txt"), "one\ntwo").unwrap()
    assert_equal(read_all!(Path("log.txt")), .Ok("one\ntwo"))
    assert_equal(read_all!(Path("gone.txt")), .Err(FsError.NotFound(Path("gone.txt"))))
```

<a id="create"></a>
## `create`

```hd
pub fn create!(path: Path) -> Result[*mut dyn FileWriter, FsError] $ FsWrite
```

Creates the file at `path`, or empties it if it exists, and opens it for
writing in chunks.

Use it to produce a large output a piece at a time, such as an export. For
one string or one byte list, [`write_text`] and [`write_bytes`] are simpler. For
a file that must never be seen half written, use [`write_atomic`]. Bind the
result with `using!` so the file is closed.

### Errors

A missing parent directory is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, create, read_text}
use std.io.Write
use std.path.Path

fn export!(path: Path) -> Result[void, FsError] $ FsWrite:
    using! out = create!(path)?
    out.write!("id,name\n".to_utf8()).unwrap()
    out.write!("1,Ada\n".to_utf8()).unwrap()
    .Ok(())

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    assert_equal(export!(Path("export.csv")), .Ok(()))
    assert_equal(read_text!(Path("export.csv")), .Ok("id,name\n1,Ada\n"))
```

<a id="temp_dir"></a>
## `temp_dir`

```hd
pub fn temp_dir!(prefix: string) -> Result[TempDir, FsError] $ FsWrite
```

Creates a new empty directory in the system's temporary location and returns
a [`TempDir`] that removes it when closed.

`prefix` starts the directory's name, so you can tell your scratch
directories apart. Every call makes a different directory. For one file,
[`temp_file`] is shorter. Bind the result with `using!`.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, create_dir_all, list_dir, temp_dir}

fn build_layout!() -> usize $ FsRead + FsWrite:
    using! dir = temp_dir!("build").unwrap()
    create_dir_all!(dir.path.join("cache")).unwrap()
    list_dir!(dir.path).unwrap().len()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    assert_equal(build_layout!(), 1)
```

<a id="temp_file"></a>
## `temp_file`

```hd
pub fn temp_file!(prefix: string) -> Result[TempFile, FsError] $ FsWrite
```

Creates a new empty temporary file, open for reading and writing, and returns it as a [`TempFile`].

`prefix` starts the name of the directory that holds the file. The file and
its directory are removed when the [`TempFile`] is closed.

<a id="remove_dir_all"></a>
## `remove_dir_all`

```hd
pub fn remove_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite
```

Removes the directory at `path` and everything inside it.

Removal is permanent and cannot be undone, so check the path before calling.

Use it to clear a build or cache directory. It removes a symlink inside the
tree without following it. [`remove_dir`] deletes only an empty directory,
which is the safer call when you expect it to be empty. There is no undo.

### Errors

A missing path is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, create_dir_all, remove_dir_all, stat, write_text}
use std.path.Path

fn clear_cache!() -> void $ FsWrite:
    remove_dir_all!(Path("cache")).unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("cache/a")).unwrap()
    write_text!(Path("cache/a/x.txt"), "x").unwrap()
    clear_cache!()
    assert_equal(stat!(Path("cache")).unwrap(), .None)
```

<a id="read_text"></a>
## `read_text`

```hd
pub fn read_text!(path: Path) -> Result[string, FsError] $ FsRead
```

Reads the whole file at `path` as text.

Use it for files small enough to hold in memory: configuration, templates,
fixtures. For a large file, or one you process line by line as it arrives,
[`open`] it and read it in pieces instead.

### Errors

A missing file is `.Err(.NotFound(path))`, and a file that is not UTF-8 is
`.Err(.InvalidUtf8(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path

fn greeting!(path: Path) -> Result[string, FsError] $ FsRead:
    read_text!(path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("greeting.txt"), "hello").unwrap()
    assert_equal(greeting!(Path("greeting.txt")), .Ok("hello"))
    assert_equal(greeting!(Path("missing.txt")), .Err(FsError.NotFound(Path("missing.txt"))))
```

<a id="write_text"></a>
## `write_text`

```hd
pub fn write_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite
```

Writes `text` to the file at `path`, creating the file or replacing all of
its content.

Truncates an existing file before writing, so a crash part way can leave a
short file. Use [`write_atomic`] when readers must never see a partial file.

Use it for output you build as one string. To add to the end of a file, use
[`append_text`]. If a crash halfway through must never leave a partial file,
use [`write_atomic`].

### Errors

A missing parent directory is `.Err(.NotFound(path))`, and a directory at
`path` is `.Err(.IsADirectory(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path

fn save_note!(text: string) -> Result[void, FsError] $ FsWrite:
    write_text!(Path("note.txt"), text)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    save_note!("first").unwrap()
    save_note!("second").unwrap()
    assert_equal(read_text!(Path("note.txt")), .Ok("second"))
```

<a id="copy"></a>
## `copy`

```hd
pub fn copy!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite
```

Copies the file at `from` to `to`, replacing any file already at `to`.

It copies one file. For a directory, use [`copy_dir_all`].

### Errors

A missing source is `.Err(.NotFound(from))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, copy, read_text, write_text}
use std.path.Path

fn duplicate!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite:
    copy!(from, to)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "data").unwrap()
    duplicate!(Path("a.txt"), Path("b.txt")).unwrap()
    assert_equal(read_text!(Path("b.txt")), .Ok("data"))
```

<a id="copy_dir_all"></a>
## `copy_dir_all`

```hd
pub fn copy_dir_all!(from: Path, to: Path) -> Result[void, CopyTreeError] $ FsRead + FsWrite
```

Copies the directory tree at `from` to a new directory `to`, keeping
symlinks as symlinks.

Use it to duplicate a project or a fixture directory. If a copy fails
halfway, the files already copied stay where they are. For a single file,
use [`copy`].

### Errors

`to` must not exist: an existing path is `.Err(.Fs(.AlreadyExists(to)))`. A
`to` inside `from` is `.Err(.DestinationInsideSource(from, to))`.

### Examples

```hd
use std.fs.{CopyTreeError, FsRead, FsWrite, MemoryFs, copy_dir_all, create_dir_all, read_text, write_text}
use std.path.Path

fn back_up!(site: Path, backup: Path) -> Result[void, CopyTreeError] $ FsRead + FsWrite:
    copy_dir_all!(site, backup)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("site/css")).unwrap()
    write_text!(Path("site/css/main.css"), "body {}").unwrap()
    back_up!(Path("site"), Path("backup")).unwrap()
    assert_equal(read_text!(Path("backup/css/main.css")), .Ok("body {}"))
```

<a id="read_bytes"></a>
## `read_bytes`

```hd
pub fn read_bytes!(path: Path) -> Result[List[u8], FsError] $ FsRead
```

Reads the whole file at `path` as bytes.

Use it for binary data, or for text that may not be UTF-8. For text, use
[`read_text`]. For a file too large to hold in memory, [`open`] it.

### Errors

A missing file is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_bytes, write_bytes}
use std.path.Path

fn load_blob!(path: Path) -> Result[List[u8], FsError] $ FsRead:
    read_bytes!(path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_bytes!(Path("blob.bin"), [0, 255, 7]).unwrap()
    assert_equal(load_blob!(Path("blob.bin")), .Ok([0, 255, 7]))
```

<a id="list_dir"></a>
## `list_dir`

```hd
pub fn list_dir!(path: Path) -> Result[List[Entry], FsError] $ FsRead
```

Lists the entries directly inside the directory at `path`.

The order of the entries is not specified. Sort them if you need a stable
order.

The list has one [`Entry`] per child, without `.` and `..`. Sort it yourself
if you need an order. To go into subdirectories, use [`walk`], and to filter
by name, use [`glob`].

### Errors

A missing path is `.Err(.NotFound(path))`, and a file is
`.Err(.NotADirectory(path))`.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, create_dir_all, list_dir, write_text}
use std.path.Path

fn names!(dir: Path) -> List[string] $ FsRead:
    list_dir!(dir).unwrap().map(fn(entry): entry.name).sorted()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("docs")).unwrap()
    write_text!(Path("docs/a.md"), "a").unwrap()
    write_text!(Path("docs/b.md"), "b").unwrap()
    assert_equal(names!(Path("docs")), ["a.md", "b.md"])
```

<a id="stat"></a>
## `stat`

```hd
pub fn stat!(path: Path) -> Result[Entry?, FsError] $ FsRead
```

Looks up `path`, following symlinks, and returns its [`Entry`], or `.None`
when nothing is there.

Use it to test whether a path exists, or to get a size or kind. A missing
path is not an error; it is `.Ok(.None)`. To describe a symlink itself, use
[`lstat`].

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, stat, write_text}
use std.path.Path

fn exists!(path: Path) -> bool $ FsRead:
    stat!(path).unwrap().is_some()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "abc").unwrap()
    assert(exists!(Path("a.txt")))
    assert(!exists!(Path("b.txt")))
```

<a id="lstat"></a>
## `lstat`

```hd
pub fn lstat!(path: Path) -> Result[Entry?, FsError] $ FsRead
```

Looks up `path` without following a final symlink, and returns its [`Entry`],
or `.None` when nothing is there.

Use it instead of [`stat`] when you must tell a symlink from the file it
points to, for example before deleting or copying a tree.

### Examples

```hd
use std.fs.{EntryKind, FsRead, FsWrite, MemoryFs, lstat, symlink, write_text}
use std.path.Path

fn is_link!(path: Path) -> bool $ FsRead:
    match lstat!(path).unwrap():
        .Some(entry) => entry.kind == EntryKind.Symlink
        .None => false

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("real.txt"), "x").unwrap()
    symlink!(Path("real.txt"), Path("alias.txt")).unwrap()
    assert(is_link!(Path("alias.txt")))
    assert(!is_link!(Path("real.txt")))
```

<a id="read_link"></a>
## `read_link`

```hd
pub fn read_link!(path: Path) -> Result[Path?, FsError] $ FsRead
```

Returns the path the symlink at `path` points to, or `.None` when `path` is
not a symlink.

The target is returned as written, not resolved. Use [`canonicalize`] to
resolve it fully.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, read_link, symlink, write_text}
use std.path.Path

fn target_of!(path: Path) -> Path? $ FsRead:
    read_link!(path).unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("real.txt"), "x").unwrap()
    symlink!(Path("real.txt"), Path("alias.txt")).unwrap()
    assert_equal(target_of!(Path("alias.txt")), .Some(Path("real.txt")))
    assert_equal(target_of!(Path("real.txt")), .None)
```

<a id="write_bytes"></a>
## `write_bytes`

```hd
pub fn write_bytes!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite
```

Writes `bytes` to the file at `path`, creating the file or replacing all of
its content.

Use it for binary data. For text, use [`write_text`]. For a file that must
never be seen half written, use [`write_atomic`].

### Errors

A missing parent directory is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_bytes, write_bytes}
use std.path.Path

fn save_blob!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite:
    write_bytes!(path, bytes)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    save_blob!(Path("blob.bin"), [1, 2, 3]).unwrap()
    assert_equal(read_bytes!(Path("blob.bin")), .Ok([1, 2, 3]))
```

<a id="append_text"></a>
## `append_text`

```hd
pub fn append_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite
```

Adds `text` to the end of the file at `path`, creating the file when it does
not exist.

Use it for logs and other files that only grow. Each call is a separate
write, so a program that appends many small pieces should [`open`] the file
once with [`OpenOptions`] instead.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, append_text, read_text}
use std.path.Path

fn log!(message: string) -> Result[void, FsError] $ FsWrite:
    append_text!(Path("app.log"), "${message}\n")

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    log!("start").unwrap()
    log!("stop").unwrap()
    assert_equal(read_text!(Path("app.log")), .Ok("start\nstop\n"))
```

<a id="create_dir_all"></a>
## `create_dir_all`

```hd
pub fn create_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite
```

Creates the directory at `path` and any missing directories above it.

Use it to be sure a directory exists before writing into it. It succeeds
when the directory is already there. To create exactly one level and fail
otherwise, use [`create_dir`].

### Errors

A file in the way is `.Err(.NotADirectory(path))`.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, create_dir_all, stat}
use std.path.Path

fn ensure_dir!(path: Path) -> void $ FsWrite:
    create_dir_all!(path).unwrap()

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    ensure_dir!(Path("out/reports/2026"))
    ensure_dir!(Path("out/reports/2026"))
    assert(stat!(Path("out/reports")).unwrap().is_some())
```

<a id="create_dir"></a>
## `create_dir`

```hd
pub fn create_dir!(path: Path) -> Result[void, FsError] $ FsWrite
```

Creates one directory; its parent must exist and `path` must not.

Use it when an existing directory is a conflict, such as claiming a work
directory. Otherwise use [`create_dir_all`].

### Errors

A missing parent is `.Err(.NotFound(path))` and an existing path is
`.Err(.AlreadyExists(path))`.

### Examples

```hd
use std.fs.{FsError, FsWrite, MemoryFs, create_dir}
use std.path.Path

fn claim_dir!(path: Path) -> Result[void, FsError] $ FsWrite:
    create_dir!(path)

fs := MemoryFs::new()
$.with(FsWrite=fs):
    assert_equal(claim_dir!(Path("work")), .Ok(()))
    assert_equal(claim_dir!(Path("work")), .Err(FsError.AlreadyExists(Path("work"))))
```

<a id="remove_file"></a>
## `remove_file`

```hd
pub fn remove_file!(path: Path) -> Result[void, FsError] $ FsWrite
```

Deletes the file or symlink at `path`; it refuses to delete a directory.

Removing a symlink removes the link and leaves its target.

### Errors

A missing path is `.Err(.NotFound(path))`, and a directory is
`.Err(.IsADirectory(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, remove_file, stat, write_text}
use std.path.Path

fn discard!(path: Path) -> Result[void, FsError] $ FsWrite:
    remove_file!(path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("old.txt"), "x").unwrap()
    discard!(Path("old.txt")).unwrap()
    assert_equal(stat!(Path("old.txt")).unwrap(), .None)
```

<a id="remove_dir"></a>
## `remove_dir`

```hd
pub fn remove_dir!(path: Path) -> Result[void, FsError] $ FsWrite
```

Deletes the directory at `path` only if it is empty.

Use it when a non-empty directory means something is wrong. To delete a
directory and everything in it, use [`remove_dir_all`].

### Errors

A missing path is `.Err(.NotFound(path))`, and a file is
`.Err(.NotADirectory(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, create_dir, remove_dir, stat}
use std.path.Path

fn drop_empty!(path: Path) -> Result[void, FsError] $ FsWrite:
    remove_dir!(path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir!(Path("empty")).unwrap()
    drop_empty!(Path("empty")).unwrap()
    assert_equal(stat!(Path("empty")).unwrap(), .None)
```

<a id="remove"></a>
## `remove`

```hd
pub fn remove!(path: Path) -> Result[void, FsError] $ FsWrite
```

Deletes the file or the empty directory at `path`, whichever is there.

Use it when you do not know which kind `path` is. To delete a directory with
contents, use [`remove_dir_all`].

### Errors

A missing path is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, remove, stat, write_text}
use std.path.Path

fn clean_up!(path: Path) -> Result[void, FsError] $ FsWrite:
    remove!(path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("tmp.txt"), "x").unwrap()
    clean_up!(Path("tmp.txt")).unwrap()
    assert_equal(stat!(Path("tmp.txt")).unwrap(), .None)
```

<a id="rename"></a>
## `rename`

```hd
pub fn rename!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite
```

Moves the file or directory at `from` to `to`.

Use it to move or rename within one file system. It replaces an existing
file at `to`. To keep the original, use [`copy`].

### Errors

A missing `from` is `.Err(.NotFound(from))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, rename, stat, write_text}
use std.path.Path

fn publish!(draft: Path, final: Path) -> Result[void, FsError] $ FsWrite:
    rename!(draft, final)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("draft.txt"), "text").unwrap()
    publish!(Path("draft.txt"), Path("final.txt")).unwrap()
    assert_equal(read_text!(Path("final.txt")), .Ok("text"))
    assert_equal(stat!(Path("draft.txt")).unwrap(), .None)
```

<a id="write_atomic"></a>
## `write_atomic`

```hd
pub fn write_atomic!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite
```

Replaces the file at `path` with `bytes` so a reader sees either the whole
old file or the whole new one.

Use it for files that other programs read while you write, such as
configuration, caches or saved state, and for anything that must survive a
crash half way through. It writes a sibling file named `<path>.hd-tmp`, then
renames it over `path`. The parent directory must exist, and a failure
leaves the old file as it was. For output where nobody can observe the
middle, [`write_text`] is enough.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_bytes, stat, write_atomic}
use std.path.Path

fn save_state!(bytes: List[u8]) -> Result[void, FsError] $ FsWrite:
    write_atomic!(Path("state.bin"), bytes)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    save_state!([1, 2]).unwrap()
    save_state!([3]).unwrap()
    assert_equal(read_bytes!(Path("state.bin")), .Ok([3]))
    assert_equal(stat!(Path("state.bin.hd-tmp")).unwrap(), .None)
```

<a id="symlink"></a>
## `symlink`

```hd
pub fn symlink!(target: Path, link: Path) -> Result[void, FsError] $ FsWrite
```

Creates a symbolic link at `link` that points to `target`.

The target is stored as written, relative to the directory of `link`, and
need not exist. Use [`read_link`] to read it back.

### Errors

An existing `link` is `.Err(.AlreadyExists(link))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, symlink, write_text}
use std.path.Path

fn point_current_at!(config: Path) -> Result[void, FsError] $ FsWrite:
    symlink!(config, Path("current.toml"))

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("config.toml"), "mode = 1").unwrap()
    point_current_at!(Path("config.toml")).unwrap()
    assert_equal(read_text!(Path("current.toml")), .Ok("mode = 1"))
```

<a id="hard_link"></a>
## `hard_link`

```hd
pub fn hard_link!(original: Path, link: Path) -> Result[void, FsError] $ FsWrite
```

Adds a second name, `link`, for the existing file `original`; both names are
the same file.

Changing the content through one name shows through the other, and the
content lives until both names are removed. Use [`copy`] for an independent
duplicate.

### Errors

A missing `original` is `.Err(.NotFound(original))`, and an existing `link`
is `.Err(.AlreadyExists(link))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, hard_link, read_text, write_text}
use std.path.Path

fn add_name!(original: Path, link: Path) -> Result[void, FsError] $ FsWrite:
    hard_link!(original, link)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "one").unwrap()
    add_name!(Path("a.txt"), Path("b.txt")).unwrap()
    write_text!(Path("a.txt"), "two").unwrap()
    assert_equal(read_text!(Path("b.txt")), .Ok("two"))
```

<a id="set_readonly"></a>
## `set_readonly`

```hd
pub fn set_readonly!(path: Path, readonly: bool) -> Result[void, FsError] $ FsWrite
```

Marks the entry at `path` read-only, or writable again, and keeps its other
permission bits.

Use it to protect a file from accidental edits. `Entry.readonly` reports the
state.

### Errors

A missing path is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, set_readonly, stat, write_text}
use std.path.Path

fn protect!(path: Path) -> Result[void, FsError] $ FsWrite:
    set_readonly!(path, true)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("a.txt"), "x").unwrap()
    protect!(Path("a.txt")).unwrap()
    assert(stat!(Path("a.txt")).unwrap().unwrap().readonly)
```

<a id="set_permissions"></a>
## `set_permissions`

```hd
pub fn set_permissions!(path: Path, mode: u32) -> Result[void, FsError] $ FsWrite
```

Sets the permission bits of the entry at `path`, as `chmod` does, following
symlinks.

Use it on Unix-style hosts, for example to make a script executable. To
change only the read-only state, use [`set_readonly`].

### Errors

A missing path is `.Err(.NotFound(path))`.

### Panics

`mode` holds the permission bits only, such as `0o644` or `0o755`; a larger
value panics.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, set_permissions, stat, write_text}
use std.path.Path

fn make_executable!(path: Path) -> Result[void, FsError] $ FsWrite:
    set_permissions!(path, 0o755)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    write_text!(Path("run.sh"), "echo hi").unwrap()
    make_executable!(Path("run.sh")).unwrap()
    assert_equal(stat!(Path("run.sh")).unwrap().unwrap().mode, .Some(0o755))
```

<a id="canonicalize"></a>
## `canonicalize`

```hd
pub fn canonicalize!(path: Path) -> Result[Path, FsError] $ FsRead
```

Returns the absolute path of `path` with every symlink, `.` and `..`
resolved, as `realpath` does.

Resolves `.`, `..` and symbolic links, and fails when the path does not
exist.

Use it to compare two paths that may name the same file, or to show the user
where a file really is. To tidy a path without touching the file system, use
`Path.normalize`.

### Errors

The path must exist: a missing one is `.Err(.NotFound(path))`.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, canonicalize, create_dir_all, symlink, write_text}
use std.path.Path

fn real_path!(path: Path) -> Result[Path, FsError] $ FsRead:
    canonicalize!(path)

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("/data")).unwrap()
    write_text!(Path("/data/real.txt"), "x").unwrap()
    symlink!(Path("/data/real.txt"), Path("/data/alias.txt")).unwrap()
    assert_equal(real_path!(Path("/data/alias.txt")), .Ok(Path("/data/real.txt")))
```

<a id="walk"></a>
## `walk`

```hd
pub fn walk!(root: Path) -> Result[List[Entry], FsError] $ FsRead
```

Lists every entry below `root`, at any depth, in a stable order.

The order of the entries is not specified beyond listing a directory before
its contents. Sort them if you need a stable order.

A directory comes before its contents, and each directory's entries are
sorted by path text. Use it to scan a tree, for example to find every file
of some kind. To match by name pattern, use [`glob`], and for one level, use
[`list_dir`]. The whole list is built in memory.

### Errors

A missing `root` is `.Err(.NotFound(root))`.

### Examples

```hd
use std.fs.{FsRead, FsWrite, MemoryFs, create_dir_all, walk, write_text}
use std.path.Path

fn all_paths!(root: Path) -> List[string] $ FsRead:
    walk!(root).unwrap().map(fn(entry): "${entry.path}")

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("src/util")).unwrap()
    write_text!(Path("src/main.hd"), "").unwrap()
    write_text!(Path("src/util/io.hd"), "").unwrap()
    assert_equal(all_paths!(Path("src")), ["src/main.hd", "src/util", "src/util/io.hd"])
```

<a id="glob"></a>
## `glob`

```hd
pub fn glob!(pattern: string) -> Result[List[Path], FsError] $ FsRead
```

Finds the paths that match `pattern`, in path order.

In a pattern, `*` matches any run of characters inside one name, `?` matches
one character, `[abc]` matches one of a set, and `**` matches any number of
directories. Use it to pick files by name, such as every `.hd` file under
`src`. No match is an empty list, not an error.

### Errors

A malformed pattern is `.Err(.Other(message))`, reported before any
directory is read.

### Examples

```hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, create_dir_all, glob, write_text}
use std.path.Path

fn sources!() -> Result[List[Path], FsError] $ FsRead:
    glob!("src/**/*.hd")

fs := MemoryFs::new()
$.with(FsRead=fs, FsWrite=fs):
    create_dir_all!(Path("src/deep")).unwrap()
    write_text!(Path("src/a.hd"), "").unwrap()
    write_text!(Path("src/deep/b.hd"), "").unwrap()
    write_text!(Path("src/notes.txt"), "").unwrap()
    assert_equal(sources!(), .Ok([Path("src/a.hd"), Path("src/deep/b.hd")]))
```

Reference: [std.fs](https://herringtondarkholme.github.io/hd-lang/std/fs.html)
