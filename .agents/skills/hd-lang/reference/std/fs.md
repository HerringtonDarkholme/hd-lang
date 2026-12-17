# Module `std.fs`

Files: the host capabilities `FsRead` and `FsWrite`, `FsError`, `File`, and the test provider `MemoryFs`.

## Structs

- [`FileId`](#FileId): An opaque filesystem identity for equality and hashing, when a provider can report one.
- [`Entry`](#Entry): The value that describes one file system entry.
- [`FileTimes`](#FileTimes): Selects which file timestamps to change; unset fields are preserved.
- [`OpenOptions`](#OpenOptions): Options for opening one read/write file through `FsWrite`.
- [`TempDir`](#TempDir): A fresh temporary directory whose original tree is removed by `using!`.
- [`TempFile`](#TempFile): A named temporary file; disposal closes its original handle and removes its temporary storage.
- [`MemoryFs`](#MemoryFs): The deterministic `FsRead` and `FsWrite` provider: a file system in memory for unit tests.

## Enums

- [`FsError`](#FsError): Every file system operation reports one of these errors: `NotFound`, `PermissionDenied`, `AlreadyExists`, `NotADirectory`, `IsADirectory`, `InvalidUtf8`, or `Other`.
- [`EntryKind`](#EntryKind): The classified type of a filesystem entry, keeping regular and special files distinct.
- [`CopyTreeError`](#CopyTreeError): A filesystem failure, or a destination inside the source tree.

## Traits

- [`FsRead`](#FsRead): The host capability to read from the file system: `read_bytes!`, `read_text!`, `list_dir!`, `stat!`, `lstat!`, `read_link!`, `canonicalize!`, and `open!`.
- [`File`](#File): A closable file with selected read/write access; aliases share its cursor and close state.
- [`FsWrite`](#FsWrite): The host capability to change the file system: `open_options!`, `write_bytes!`, `write_text!`, `append_text!`, `append_bytes!`, `create_dir_all!`, `create_dir!`, `remove_file!`, `remove_dir!`, `remove!`, `rename!`, `copy!`, `create_temp_dir!`, `remove_temp_dir!`, `remove_dir_all!`, `symlink!`, `hard_link!`, `set_permissions!`, `set_readonly!`, and `create!`.
- [`FileWriter`](#FileWriter): A file opened for writing: a `Write` sink and a closable handle that a `using!` binding disposes.

## Functions

- [`open`](#open): Opens the file at `path` for reading in chunks, through the covering `FsRead` provider.
- [`create`](#create): Creates the file at `path`, or empties it, and opens it for writing in chunks, through the covering `FsWrite` provider.
- [`temp_dir`](#temp_dir): Atomically creates a fresh directory under the provider's temporary root.
- [`temp_file`](#temp_file): Creates a fresh named read/write temporary file through the current provider.
- [`remove_dir_all`](#remove_dir_all): Removes a tree through the covering filesystem provider without following links.
- [`read_text`](#read_text): Returns the whole content of the file at `path` as a string.
- [`write_text`](#write_text): Creates the file at `path`, or replaces its whole content.
- [`copy`](#copy): Copies a file through the covering provider without reading its bytes into the program.
- [`copy_dir_all`](#copy_dir_all): Copies a tree into a new root, preserving symbolic links and leaving partial results on failure.
- [`read_bytes`](#read_bytes): Returns the whole content of the file at `path` as bytes.
- [`list_dir`](#list_dir): Returns one `Entry` for each entry of the directory at `path`.
- [`stat`](#stat): Returns the `Entry` for `path`, following symlinks, or `.None` when nothing is there.
- [`lstat`](#lstat): Returns the `Entry` for `path` itself, a symlink as a `Symlink` entry, or `.None` when nothing is there.
- [`read_link`](#read_link): Returns the target the symlink at `path` names, or `.None` when `path` is not a symlink.
- [`write_bytes`](#write_bytes): Creates the file at `path` from `bytes`, or replaces its whole content.
- [`append_text`](#append_text): Adds `text` at the end of the file at `path`, creating the file when there is none.
- [`create_dir_all`](#create_dir_all): Creates the directory at `path` and every missing directory above it.
- [`create_dir`](#create_dir): Creates one directory; its parent must already exist and the path must not exist.
- [`remove_file`](#remove_file): Removes a file or symlink without removing a directory.
- [`remove_dir`](#remove_dir): Removes one empty directory without recursively removing its contents.
- [`remove`](#remove): Removes the file or the empty directory at `path`.
- [`rename`](#rename): Moves the entry at `from` to `to`.
- [`write_atomic`](#write_atomic): Writes `bytes` to a sibling staging file, then renames it over `path`, so a reader sees the whole old file or the whole new one.
- [`symlink`](#symlink): Creates the symlink `link`, which names `target`, as Rust's `unix::fs::symlink(target, link)`.
- [`hard_link`](#hard_link): Creates another filesystem name for `original`, sharing its identity and stored content.
- [`set_readonly`](#set_readonly): Changes read-only metadata through FsWrite alone, preserving other permission bits.
- [`set_permissions`](#set_permissions): Sets the permission bits of the entry at `path`, following symlinks, as `chmod` does; `mode` holds permission bits only.
- [`canonicalize`](#canonicalize): Returns the absolute path of `path` with every symlink, `.` and `..` resolved, as `realpath` does.
- [`walk`](#walk): Returns every entry below `root`, depth first, each directory's entries ordered by path text and a directory before its contents.
- [`glob`](#glob): Returns the paths that match `pattern`, ordered by path text, with `*`, `?`, `[...]` inside a component and `**` for any number of directories.

<a id="FsError"></a>
## `FsError`

```hd
pub enum FsError:
    NotFound(path: Path)
    PermissionDenied(path: Path)
    NotGranted(path: Path)
    AlreadyExists(path: Path)
    NotADirectory(path: Path)
    IsADirectory(path: Path)
    InvalidUtf8(path: Path)
    Other(message: string)
```

Every file system operation reports one of these errors: `NotFound`, `PermissionDenied`, `AlreadyExists`, `NotADirectory`, `IsADirectory`, `InvalidUtf8`, or `Other`.
See [std-fs.types.classified-entry-metadata](spec/std/fs.md#r-std-fs.types.classified-entry-metadata).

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

The classified type of a filesystem entry, keeping regular and special files distinct.
See [std-fs.types.classified-entry-metadata](spec/std/fs.md#r-std-fs.types.classified-entry-metadata).

<a id="FileId"></a>
## `FileId`

```hd
pub struct FileId:
    # private fields omitted
```

An opaque filesystem identity for equality and hashing, when a provider can report one.
See [std-fs.file-id.decl](spec/std/fs.md#r-std-fs.file-id.decl).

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

The value that describes one file system entry.
See [std-fs.types.classified-entry-metadata](spec/std/fs.md#r-std-fs.types.classified-entry-metadata).

<a id="Entry.path"></a>
### `Entry.path`

```hd
pub path: Path
```

The entry's path.
See [std-fs.types.classified-entry-metadata](spec/std/fs.md#r-std-fs.types.classified-entry-metadata).

<a id="Entry.kind"></a>
### `Entry.kind`

```hd
pub kind: EntryKind
```

The entry's kind.
See [std-fs.types.classified-entry-metadata](spec/std/fs.md#r-std-fs.types.classified-entry-metadata).

<a id="Entry.size"></a>
### `Entry.size`

```hd
pub size: u64
```

The file's length in bytes.
See [std-fs.entry.size](spec/std/fs.md#r-std-fs.entry.size).

<a id="Entry.modified"></a>
### `Entry.modified`

```hd
pub modified: Timestamp? = .None
```

The modification time, when the provider can report it.
See [std-fs.entry.modified](spec/std/fs.md#r-std-fs.entry.modified).

<a id="Entry.mode"></a>
### `Entry.mode`

```hd
pub mode: u32? = .None
```

The permission bits, `0o7777` at most, when the provider can report them; Windows synthesizes them, as Go does.
See [std-fs.entry.mode](spec/std/fs.md#r-std-fs.entry.mode).

<a id="Entry.name"></a>
### `Entry.name`

```hd
pub name: string
```

The entry’s file name, supplied by its provider without reinterpreting its path.
See [std-fs.entry.name](spec/std/fs.md#r-std-fs.entry.name).

<a id="Entry.changed"></a>
### `Entry.changed`

```hd
pub changed: Timestamp? = .None
```

The metadata-change time, never the creation or birth time; absent when unavailable.
See [std-fs.entry.changed](spec/std/fs.md#r-std-fs.entry.changed).

<a id="Entry.file_id"></a>
### `Entry.file_id`

```hd
pub file_id: FileId? = .None
```

The identity of this entry, absent when its provider cannot report one.
See [std-fs.entry.file-id](spec/std/fs.md#r-std-fs.entry.file-id).

<a id="Entry.accessed"></a>
### `Entry.accessed`

```hd
pub accessed: Timestamp? = .None
```

The last access time, when the provider can report it.
See [std-fs.entry.accessed](spec/std/fs.md#r-std-fs.entry.accessed).

<a id="Entry.created"></a>
### `Entry.created`

```hd
pub created: Timestamp? = .None
```

The creation time, absent when the provider cannot identify a true birth time.
See [std-fs.entry.created](spec/std/fs.md#r-std-fs.entry.created).

<a id="Entry.readonly"></a>
### `Entry.readonly`

```hd
pub readonly: bool = false
```

Whether metadata marks the entry read-only; this is not an access preflight.
See [std-fs.entry.readonly](spec/std/fs.md#r-std-fs.entry.readonly).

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

The host capability to read from the file system: `read_bytes!`, `read_text!`, `list_dir!`, `stat!`, `lstat!`, `read_link!`, `canonicalize!`, and `open!`.
See [std-fs.read.decl](spec/std/fs.md#r-std-fs.read.decl).

<a id="FileTimes"></a>
## `FileTimes`

```hd
pub struct FileTimes:
    # private fields omitted
```

Selects which file timestamps to change; unset fields are preserved.
See [std-fs.file-times.decl](spec/std/fs.md#r-std-fs.file-times.decl).

<a id="FileTimes.new"></a>
### `FileTimes.new`

```hd
pub fn new() -> FileTimes
```

<a id="FileTimes.set_accessed"></a>
### `FileTimes.set_accessed`

```hd
pub fn set_accessed(self, time: Timestamp) -> FileTimes
```

<a id="FileTimes.set_modified"></a>
### `FileTimes.set_modified`

```hd
pub fn set_modified(self, time: Timestamp) -> FileTimes
```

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

A closable file with selected read/write access; aliases share its cursor and close state.
See [std-fs.open.seek-access-handle](spec/std/fs.md#r-std-fs.open.seek-access-handle).

<a id="File.host_handle"></a>
### `File.host_handle`

```hd
fn host_handle(&self) -> u64?
```

An opaque host resource id, not an operating-system descriptor; ordinary providers return None.
See [std-fs.file.host-handle](spec/std/fs.md#r-std-fs.file.host-handle).

<a id="File.set_len"></a>
### `File.set_len`

```hd
fn set_len!(&mut self, length: u64) -> Result[void, IoError]
```

Changes the byte length without moving the file's cursor.
See [std-fs.file.set-len](spec/std/fs.md#r-std-fs.file.set-len).

<a id="File.sync_all"></a>
### `File.sync_all`

```hd
fn sync_all!(&mut self) -> Result[void, IoError]
```

Synchronizes file data and metadata with its storage device.
See [std-fs.file.sync-all](spec/std/fs.md#r-std-fs.file.sync-all).

<a id="File.sync_data"></a>
### `File.sync_data`

```hd
fn sync_data!(&mut self) -> Result[void, IoError]
```

Synchronizes file data, permitting metadata that is not needed for reading to remain buffered.
See [std-fs.file.sync-data](spec/std/fs.md#r-std-fs.file.sync-data).

<a id="File.metadata"></a>
### `File.metadata`

```hd
fn metadata!(&self) -> Result[Entry, IoError]
```

Reads handle metadata; path and name retain the original open spelling.
See [std-fs.file.metadata](spec/std/fs.md#r-std-fs.file.metadata).

<a id="File.set_times"></a>
### `File.set_times`

```hd
fn set_times!(&mut self, times: FileTimes) -> Result[void, IoError]
```

Changes selected timestamps on a writable handle.
See [std-fs.file-times.set](spec/std/fs.md#r-std-fs.file-times.set).

<a id="File.set_modified"></a>
### `File.set_modified`

```hd
fn set_modified!(&mut self, time: Timestamp) -> Result[void, IoError]
```

Changes only modification time, preserving access time.
See [std-fs.file-times.modified](spec/std/fs.md#r-std-fs.file-times.modified).

<a id="open"></a>
## `open`

```hd
pub fn open!(path: Path) -> Result[*mut dyn File, FsError] $ FsRead
```

Opens the file at `path` for reading in chunks, through the covering `FsRead` provider.
See [std-fs.open.decl](spec/std/fs.md#r-std-fs.open.decl).

<a id="OpenOptions"></a>
## `OpenOptions`

```hd
pub struct OpenOptions:
    # private fields omitted
```

Options for opening one read/write file through `FsWrite`.
The free `open!` helper with `FsRead` remains the read-only convenience.
See [std-fs.options.decl](spec/std/fs.md#r-std-fs.options.decl).

<a id="OpenOptions.new"></a>
### `OpenOptions.new`

```hd
pub fn new() -> *mut OpenOptions
```

Creates reusable options with every flag disabled.
See [std-fs.options.builder](spec/std/fs.md#r-std-fs.options.builder).

<a id="OpenOptions.read"></a>
### `OpenOptions.read`

```hd
pub fn read(*mut self, enabled: bool) -> *mut OpenOptions
```

Enables or disables reads; returns these options.
See [std-fs.options.disabled](spec/std/fs.md#r-std-fs.options.disabled).

<a id="OpenOptions.write"></a>
### `OpenOptions.write`

```hd
pub fn write(*mut self, enabled: bool) -> *mut OpenOptions
```

Enables or disables ordinary writes; returns these options.
See [std-fs.options.overwrite](spec/std/fs.md#r-std-fs.options.overwrite).

<a id="OpenOptions.append"></a>
### `OpenOptions.append`

```hd
pub fn append(*mut self, enabled: bool) -> *mut OpenOptions
```

Enables or disables writes at the current end of the file.
See [std-fs.options.append](spec/std/fs.md#r-std-fs.options.append).

<a id="OpenOptions.truncate"></a>
### `OpenOptions.truncate`

```hd
pub fn truncate(*mut self, enabled: bool) -> *mut OpenOptions
```

Empties an existing file on open when enabled; requires write or append access.
See [std-fs.options.creation-access](spec/std/fs.md#r-std-fs.options.creation-access).

<a id="OpenOptions.create"></a>
### `OpenOptions.create`

```hd
pub fn create(*mut self, enabled: bool) -> *mut OpenOptions
```

Creates a missing file when enabled; requires write or append access.
See [std-fs.options.creation-access](spec/std/fs.md#r-std-fs.options.creation-access).

<a id="OpenOptions.create_new"></a>
### `OpenOptions.create_new`

```hd
pub fn create_new(*mut self, enabled: bool) -> *mut OpenOptions
```

Atomically creates only a new file when enabled; existing entries are errors.
See [std-fs.options.exclusive](spec/std/fs.md#r-std-fs.options.exclusive).

<a id="OpenOptions.open"></a>
### `OpenOptions.open`

```hd
pub fn open!(self, path: Path) -> Result[*mut dyn File, FsError] $ FsWrite
```

Opens through the covering `FsWrite` provider, checking each requested host grant.
See [std-fs.options.provider](spec/std/fs.md#r-std-fs.options.provider).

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

The host capability to change the file system: `open_options!`, `write_bytes!`, `write_text!`, `append_text!`, `append_bytes!`, `create_dir_all!`, `create_dir!`, `remove_file!`, `remove_dir!`, `remove!`, `rename!`, `copy!`, `create_temp_dir!`, `remove_temp_dir!`, `remove_dir_all!`, `symlink!`, `hard_link!`, `set_permissions!`, `set_readonly!`, and `create!`.
See [std-fs.write.owned-temp-methods](spec/std/fs.md#r-std-fs.write.owned-temp-methods).

<a id="FsWrite.open_options"></a>
### `FsWrite.open_options`

```hd
fn open_options!(*mut self, path: Path, options: OpenOptions) -> Result[*mut dyn File, FsError]
```

Opens with selected flags, retaining this provider as the handle owner.
See [std-fs.options.provider](spec/std/fs.md#r-std-fs.options.provider).

<a id="FsWrite.remove_temp_dir"></a>
### `FsWrite.remove_temp_dir`

```hd
fn remove_temp_dir!(&mut self, path: Path) -> Result[void, FsError]
```

Removes an owned temporary tree; custom providers default to plain removal.
See [std-fs.temp-dir.provider-remove](spec/std/fs.md#r-std-fs.temp-dir.provider-remove).

<a id="FsWrite.set_readonly"></a>
### `FsWrite.set_readonly`

```hd
fn set_readonly!(&mut self, path: Path, readonly: bool) -> Result[void, FsError]
```

Changes read-only state while preserving every other permission bit.
See [std-fs.write.set-readonly](spec/std/fs.md#r-std-fs.write.set-readonly).

<a id="FileWriter"></a>
## `FileWriter`

```hd
pub trait FileWriter < Write & AsyncDisposable
```

A file opened for writing: a `Write` sink and a closable handle that a `using!` binding disposes.
See [std-fs.create.handle](spec/std/fs.md#r-std-fs.create.handle).

<a id="create"></a>
## `create`

```hd
pub fn create!(path: Path) -> Result[*mut dyn FileWriter, FsError] $ FsWrite
```

Creates the file at `path`, or empties it, and opens it for writing in chunks, through the covering `FsWrite` provider.
See [std-fs.create.decl](spec/std/fs.md#r-std-fs.create.decl).

<a id="TempDir"></a>
## `TempDir`

```hd
pub struct TempDir:
    pub path: Path
    # private fields omitted
```

A fresh temporary directory whose original tree is removed by `using!`.

<a id="TempDir.path"></a>
### `TempDir.path`

```hd
pub path: Path
```

The created directory path; editing it does not change the tree owned by this guard.

<a id="TempDir.close"></a>
### `TempDir.close`

```hd
pub fn close!(self) -> Result[void, FsError]
```

Removes the original tree and returns its first cleanup error.
See [std-fs.temp-dir.close](spec/std/fs.md#r-std-fs.temp-dir.close).

<a id="TempDir.keep"></a>
### `TempDir.keep`

```hd
pub fn keep(self) -> Path
```

Keeps the original created tree and disables cleanup through every alias.
See [std-fs.temp-dir.keep](spec/std/fs.md#r-std-fs.temp-dir.keep).

<a id="temp_dir"></a>
## `temp_dir`

```hd
pub fn temp_dir!(prefix: string) -> Result[TempDir, FsError] $ FsWrite
```

Atomically creates a fresh directory under the provider's temporary root.

<a id="TempFile"></a>
## `TempFile`

```hd
pub struct TempFile:
    pub path: Path
    pub file: *mut dyn File
    # private fields omitted
```

A named temporary file; disposal closes its original handle and removes its temporary storage.
See [std-fs.temp-file.decl](spec/std/fs.md#r-std-fs.temp-file.decl).

<a id="temp_file"></a>
## `temp_file`

```hd
pub fn temp_file!(prefix: string) -> Result[TempFile, FsError] $ FsWrite
```

Creates a fresh named read/write temporary file through the current provider.
See [std-fs.temp-file.decl](spec/std/fs.md#r-std-fs.temp-file.decl).

<a id="remove_dir_all"></a>
## `remove_dir_all`

```hd
pub fn remove_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite
```

Removes a tree through the covering filesystem provider without following links.
See [std-fs.helper.remove-dir-all](spec/std/fs.md#r-std-fs.helper.remove-dir-all).

<a id="read_text"></a>
## `read_text`

```hd
pub fn read_text!(path: Path) -> Result[string, FsError] $ FsRead
```

Returns the whole content of the file at `path` as a string.
See [std-fs.helper.read-text](spec/std/fs.md#r-std-fs.helper.read-text).

<a id="write_text"></a>
## `write_text`

```hd
pub fn write_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite
```

Creates the file at `path`, or replaces its whole content.
See [std-fs.helper.write-text](spec/std/fs.md#r-std-fs.helper.write-text).

<a id="copy"></a>
## `copy`

```hd
pub fn copy!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite
```

Copies a file through the covering provider without reading its bytes into the program.
See [std-fs.helper.copy](spec/std/fs.md#r-std-fs.helper.copy).

<a id="CopyTreeError"></a>
## `CopyTreeError`

```hd
pub enum CopyTreeError:
    Fs(@from error: FsError)
    DestinationInsideSource(from: Path, to: Path)
```

A filesystem failure, or a destination inside the source tree.
See [std-fs.copy-tree.error](spec/std/fs.md#r-std-fs.copy-tree.error).

<a id="copy_dir_all"></a>
## `copy_dir_all`

```hd
pub fn copy_dir_all!(from: Path, to: Path) -> Result[void, CopyTreeError] $ FsRead + FsWrite
```

Copies a tree into a new root, preserving symbolic links and leaving partial results on failure.
See [std-fs.copy-tree.decl](spec/std/fs.md#r-std-fs.copy-tree.decl).

<a id="read_bytes"></a>
## `read_bytes`

```hd
pub fn read_bytes!(path: Path) -> Result[List[u8], FsError] $ FsRead
```

Returns the whole content of the file at `path` as bytes.
See [std-fs.helper.read-bytes](spec/std/fs.md#r-std-fs.helper.read-bytes).

<a id="list_dir"></a>
## `list_dir`

```hd
pub fn list_dir!(path: Path) -> Result[List[Entry], FsError] $ FsRead
```

Returns one `Entry` for each entry of the directory at `path`.
See [std-fs.helper.list-dir](spec/std/fs.md#r-std-fs.helper.list-dir).

<a id="stat"></a>
## `stat`

```hd
pub fn stat!(path: Path) -> Result[Entry?, FsError] $ FsRead
```

Returns the `Entry` for `path`, following symlinks, or `.None` when nothing is there.
See [std-fs.helper.stat](spec/std/fs.md#r-std-fs.helper.stat).

<a id="lstat"></a>
## `lstat`

```hd
pub fn lstat!(path: Path) -> Result[Entry?, FsError] $ FsRead
```

Returns the `Entry` for `path` itself, a symlink as a `Symlink` entry, or `.None` when nothing is there.
See [std-fs.read.lstat](spec/std/fs.md#r-std-fs.read.lstat).

<a id="read_link"></a>
## `read_link`

```hd
pub fn read_link!(path: Path) -> Result[Path?, FsError] $ FsRead
```

Returns the target the symlink at `path` names, or `.None` when `path` is not a symlink.
See [std-fs.read.read-link](spec/std/fs.md#r-std-fs.read.read-link).

<a id="write_bytes"></a>
## `write_bytes`

```hd
pub fn write_bytes!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite
```

Creates the file at `path` from `bytes`, or replaces its whole content.
See [std-fs.helper.write-bytes](spec/std/fs.md#r-std-fs.helper.write-bytes).

<a id="append_text"></a>
## `append_text`

```hd
pub fn append_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite
```

Adds `text` at the end of the file at `path`, creating the file when there is none.
See [std-fs.helper.append-text](spec/std/fs.md#r-std-fs.helper.append-text).

<a id="create_dir_all"></a>
## `create_dir_all`

```hd
pub fn create_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite
```

Creates the directory at `path` and every missing directory above it.
See [std-fs.helper.create-dir-all](spec/std/fs.md#r-std-fs.helper.create-dir-all).

<a id="create_dir"></a>
## `create_dir`

```hd
pub fn create_dir!(path: Path) -> Result[void, FsError] $ FsWrite
```

Creates one directory; its parent must already exist and the path must not exist.
See [std-fs.write.create-dir](spec/std/fs.md#r-std-fs.write.create-dir).

<a id="remove_file"></a>
## `remove_file`

```hd
pub fn remove_file!(path: Path) -> Result[void, FsError] $ FsWrite
```

Removes a file or symlink without removing a directory.
See [std-fs.write.remove-file](spec/std/fs.md#r-std-fs.write.remove-file).

<a id="remove_dir"></a>
## `remove_dir`

```hd
pub fn remove_dir!(path: Path) -> Result[void, FsError] $ FsWrite
```

Removes one empty directory without recursively removing its contents.
See [std-fs.write.remove-dir](spec/std/fs.md#r-std-fs.write.remove-dir).

<a id="remove"></a>
## `remove`

```hd
pub fn remove!(path: Path) -> Result[void, FsError] $ FsWrite
```

Removes the file or the empty directory at `path`.
See [std-fs.helper.remove](spec/std/fs.md#r-std-fs.helper.remove).

<a id="rename"></a>
## `rename`

```hd
pub fn rename!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite
```

Moves the entry at `from` to `to`.
See [std-fs.helper.rename](spec/std/fs.md#r-std-fs.helper.rename).

<a id="write_atomic"></a>
## `write_atomic`

```hd
pub fn write_atomic!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite
```

Writes `bytes` to a sibling staging file, then renames it over `path`, so a reader sees the whole old file or the whole new one.
See [std-fs.write-atomic](spec/std/fs.md#r-std-fs.write-atomic).

<a id="symlink"></a>
## `symlink`

```hd
pub fn symlink!(target: Path, link: Path) -> Result[void, FsError] $ FsWrite
```

Creates the symlink `link`, which names `target`, as Rust's `unix::fs::symlink(target, link)`.
See [std-fs.write.symlink](spec/std/fs.md#r-std-fs.write.symlink).

<a id="hard_link"></a>
## `hard_link`

```hd
pub fn hard_link!(original: Path, link: Path) -> Result[void, FsError] $ FsWrite
```

Creates another filesystem name for `original`, sharing its identity and stored content.
See [std-fs.write.hard-link](spec/std/fs.md#r-std-fs.write.hard-link).

<a id="set_readonly"></a>
## `set_readonly`

```hd
pub fn set_readonly!(path: Path, readonly: bool) -> Result[void, FsError] $ FsWrite
```

Changes read-only metadata through FsWrite alone, preserving other permission bits.
See [std-fs.write.set-readonly](spec/std/fs.md#r-std-fs.write.set-readonly).

<a id="set_permissions"></a>
## `set_permissions`

```hd
pub fn set_permissions!(path: Path, mode: u32) -> Result[void, FsError] $ FsWrite
```

Sets the permission bits of the entry at `path`, following symlinks, as `chmod` does; `mode` holds permission bits only.
See [std-fs.write.set-permissions](spec/std/fs.md#r-std-fs.write.set-permissions).

<a id="canonicalize"></a>
## `canonicalize`

```hd
pub fn canonicalize!(path: Path) -> Result[Path, FsError] $ FsRead
```

Returns the absolute path of `path` with every symlink, `.` and `..` resolved, as `realpath` does.
See [std-fs.read.canonicalize](spec/std/fs.md#r-std-fs.read.canonicalize).

<a id="walk"></a>
## `walk`

```hd
pub fn walk!(root: Path) -> Result[List[Entry], FsError] $ FsRead
```

Returns every entry below `root`, depth first, each directory's entries ordered by path text and a directory before its contents.
See [std-fs.walk.order](spec/std/fs.md#r-std-fs.walk.order).

<a id="glob"></a>
## `glob`

```hd
pub fn glob!(pattern: string) -> Result[List[Path], FsError] $ FsRead
```

Returns the paths that match `pattern`, ordered by path text, with `*`, `?`, `[...]` inside a component and `**` for any number of directories.
See [std-fs.glob.decl](spec/std/fs.md#r-std-fs.glob.decl).

<a id="MemoryFs"></a>
## `MemoryFs`

```hd
pub struct MemoryFs:
    # private fields omitted
```

The deterministic `FsRead` and `FsWrite` provider: a file system in memory for unit tests.
See [std-fs.memory.decl](spec/std/fs.md#r-std-fs.memory.decl).

<a id="MemoryFs.new"></a>
### `MemoryFs.new`

```hd
pub fn new() -> *mut MemoryFs
```

Returns an empty in-memory file system, as a box the providers and the test share.
See [std-fs.memory.new-ref](spec/std/fs.md#r-std-fs.memory.new-ref).

<a id="MemoryFs.with_dialect"></a>
### `MemoryFs.with_dialect`

```hd
pub fn with_dialect(dialect: Dialect) -> *mut MemoryFs
```

Returns an empty in-memory filesystem using the explicit lexical dialect.
See [std-fs.memory.with-dialect](spec/std/fs.md#r-std-fs.memory.with-dialect).

<a id="MemoryFs.set_modified"></a>
### `MemoryFs.set_modified`

```hd
pub fn set_modified(&mut self, path: Path, time: Timestamp) -> Result[void, FsError]
```

Scripts an existing entry's modification time without a clock.
See [std-fs.memory.set-modified](spec/std/fs.md#r-std-fs.memory.set-modified).

<a id="MemoryFs.set_kind"></a>
### `MemoryFs.set_kind`

```hd
pub fn set_kind(&mut self, path: Path, kind: EntryKind) -> Result[void, FsError]
```

Scripts an existing file's metadata kind without creating a host special file.
See [std-fs.memory.set-kind](spec/std/fs.md#r-std-fs.memory.set-kind).

Reference: [std.fs](spec/std/fs.md)
