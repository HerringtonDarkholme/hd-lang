# Fs

Status: standard library specification draft.

This chapter defines `std.fs`, which `lib/std` writes in ordinary hd
over the language tier:

- the host capability traits `FsRead` and `FsWrite`;
- the error enum `FsError`, and the `Entry` value that describes a file;
- free helpers over the reading and writing capabilities;
- `File`, a file opened to read in chunks, with the helper `open!`;
- `FileWriter`, a file opened to write in chunks, with the helper `create!`;
- symbolic links: `lstat!`, `read_link!`, and `symlink!`;
- permissions and real paths: `Entry.mode`, `set_permissions!`, and `canonicalize!`;
- `walk!` and `glob!`, which find entries below a directory;
- `MemoryFs`, the deterministic provider of both traits.

Paths are [`Path`](path.md) values. Which provider a command binds is CLI
tier ([Host Capabilities](../cli/command-line.md#host-capabilities)).

## File System Errors

Every file system operation reports one error enum:

```text type-fragment
pub enum FsError:
    NotFound(path: Path)
    PermissionDenied(path: Path)
    NotGranted(path: Path)
    AlreadyExists(path: Path)
    NotADirectory(path: Path)
    IsADirectory(path: Path)
    InvalidUtf8(path: Path)
    Other(message: string)

pub enum EntryKind:
    File
    Directory
    Symlink
    Fifo
    Socket
    BlockDevice
    CharDevice
    Other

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

1. r[std-fs.types.classified-entry-metadata] `std.fs` declares `FsError`, `EntryKind`, and `Entry` as above. `Entry` is a struct value: a copy is independent of the entry it was copied from. Code imports them, as in `use std.fs.{Entry, FsError}`.
2. r[std-fs.error.one-enum] Every method of `FsRead` and `FsWrite` reports its failure as an `FsError`.
3. r[std-fs.error.other] `Other` holds failures that no other variant names. It carries the host's message or a std message such as an invalid [glob](#walking-and-globbing) pattern.
4. r[std-fs.error.traits] `FsError`, `EntryKind`, and `Entry` implement `Eq`, and `FsError` implements `Display`.
5. r[std-fs.entry.size] An `Entry`'s `size` is the file's length in bytes.
6. r[std-fs.entry.modified] `Entry.modified` is the entry's modification time as a `Timestamp?`, defaulting to `.None`.
7. r[std-fs.entry.modified-host] Host providers fill `modified` from filesystem metadata when its time is available and representable as a `Timestamp`.
8. r[std-fs.entry.modified-unknown] A provider that cannot report the modification time returns `.None` for that field.
9. r[std-fs.error.not-granted] `NotGranted(path)` reports that the program's capability grant does not cover `path`, by [Partial Deny](../cli/command-line.md#partial-deny).
10. r[std-fs.error.permission-denied] `PermissionDenied(path)` reports that the operating system refused the access.
11. r[std-fs.error.not-granted.plain] The `Display` text of `NotGranted(path)` is `access to PATH is not granted`, with the path for `PATH`.
12. r[std-fs.error.eq.variant-payload] Two `FsError` values compare equal only when their variants and corresponding payloads are equal.
13. r[std-fs.entry.name] Every `Entry` carries its provider-supplied file name in `name`, including entries from `list_dir!`, `walk!`, `stat!`, and `lstat!`.
14. r[std-fs.entry.name.literal] A name preserves literal characters, including POSIX backslashes, without interpreting them as another dialect’s separators.
15. r[std-fs.entry.changed] `Entry.changed` is the metadata-change time as a `Timestamp?`, defaulting to `.None`.
16. r[std-fs.entry.changed.metadata] The change time is never the entry's creation or birth time.
17. r[std-fs.entry.changed.host] Native Unix providers use `ctime`, and Node providers use their stat metadata's change time.
18. r[std-fs.entry.changed.precision] An available change time has at least millisecond precision.
19. r[std-fs.entry.changed.unknown] A provider returns `.None` when the change time is unavailable or cannot be represented as a `Timestamp`.
20. r[std-fs.entry.changed.windows-none] Both native and Node Windows providers return `.None` for `changed`.
21. r[std-fs.file-id.decl] `std.fs` declares `FileId`, a value with private fields, implementing `Eq`, `Hash`, `Debug`, and `Deserialize`.
22. r[std-fs.entry.file-id] `Entry.file_id: FileId?` identifies the entry when available, defaulting to `.None`.
23. r[std-fs.file-id.unix] Native Unix providers identify entries by their device and inode numbers.
24. r[std-fs.file-id.windows] Native Windows providers use the volume serial and file index when available, otherwise `.None`.
25. r[std-fs.file-id.node] Node providers use their stat metadata's device and inode numbers.
26. r[std-fs.file-id.unavailable] A provider returns `.None` when it cannot report an entry's identity.
27. r[std-fs.file-id.symlink] `lstat!` identifies a symlink itself; `stat!` identifies the entry reached by following it.
28. r[std-fs.file-id.debug] Diagnostic `Debug` text uses `FileId(<volume>:<index>)`, with no stable format guarantee.
29. r[std-fs.file-id.deserialize] Deserialization reads two `u64` components named `volume` and `index`, representing device/inode or Windows volume serial/file index.

30. r[std-fs.entry.regular-kind] `EntryKind.File` denotes a regular file.
31. r[std-fs.entry.special-kinds] FIFO pipes, sockets, block devices, and character devices have kinds `Fifo`, `Socket`, `BlockDevice`, and `CharDevice`, respectively.
32. r[std-fs.entry.other-kind] `EntryKind.Other` denotes a kind this platform reports that none of the other variants name.
33. r[std-fs.entry.kind-hash] `EntryKind` implements `Hash`, consistent with its `Eq`.
34. r[std-fs.entry.accessed] `Entry.accessed` is the last access time as a `Timestamp?`, defaulting to `.None`.
35. r[std-fs.entry.accessed-host] Host providers report the access time from the same metadata query, or `.None` when unavailable or unrepresentable.
36. r[std-fs.entry.readonly] `Entry.readonly` reports the metadata's read-only flag, defaulting to `false` for manually constructed entries.
37. r[std-fs.entry.readonly-mode] On Unix and MemoryFs, read-only means no write permission bit is set; Windows uses the read-only attribute.
38. r[std-fs.entry.readonly-access] Read-only metadata is not an access check and does not guarantee that an attempted write will fail.
39. r[std-fs.memory.accessed-default] MemoryFs defaults access time to `.None` and records explicitly supplied file times without a host clock.
40. r[std-fs.entry.created] `Entry.created` is the creation time as a `Timestamp?`, defaulting to `.None`.
41. r[std-fs.entry.created-source] Providers report creation time only when it is identifiable as a birth time and representable as a `Timestamp`.
42. r[std-fs.entry.created-unknown] An unavailable or ambiguous birth time is `.None`; modification and metadata-change times never substitute for it.
43. r[std-fs.memory.created-none] MemoryFs reports `.None` for creation time without inventing a clock value.

> **Why.** `NotGranted` and `PermissionDenied` have different fixes: a
> flag or an `hd.toml` entry for the first, file modes for the second.

## Reading

```text type-fragment
pub trait FsRead:
    fn read_bytes!(&self, path: Path) -> Result[List[u8], FsError]
    fn read_text!(&self, path: Path) -> Result[string, FsError]
    fn list_dir!(&self, path: Path) -> Result[List[Entry], FsError]
    fn stat!(&self, path: Path) -> Result[Entry?, FsError]
    fn lstat!(&self, path: Path) -> Result[Entry?, FsError]
    fn read_link!(&self, path: Path) -> Result[Path?, FsError]
    fn canonicalize!(&self, path: Path) -> Result[Path, FsError]
    fn open!(&self, path: Path) -> Result[*mut dyn File, FsError]
```

1. r[std-fs.read.decl] `std.fs` declares the host capability trait `FsRead` with the methods above. Code imports it, as in `use std.fs.FsRead`.
2. r[std-fs.read.bytes] `read_bytes!` returns the whole content of the file at `path`.
3. r[std-fs.read.text] `read_text!` returns that content as a string. Content that is not valid UTF-8 is `.Err(FsError.InvalidUtf8(path))`.
4. r[std-fs.read.list-dir] `list_dir!` returns one `Entry` for each entry of the directory at `path`.
5. r[std-fs.read.stat] `stat!` returns the `Entry` for `path`, following symlinks, or `.None` when nothing is there. A dangling symlink is `.None`.
6. r[std-fs.read.open] `open!` opens the file at `path` for reading in chunks, as [Reading Files In Chunks](#reading-files-in-chunks) defines.
7. r[std-fs.read.lstat] `lstat!` returns the `Entry` for `path` without following a final symlink: a symlink's entry has the kind `Symlink`.
8. r[std-fs.read.read-link] `read_link!` returns the target that the symlink at `path` names, as it was written. It returns `.None` when `path` is not a symlink or nothing is there.
9. r[std-fs.read.canonicalize] `canonicalize!` returns the real path of `path`, as [Permissions And Real Paths](#permissions-and-real-paths) defines.
10. r[std-fs.read.link-defaults] `lstat!` and `read_link!` have default bodies for a provider without symlinks: `lstat!` returns what `stat!` returns, and `read_link!` returns `.None`.

## Writing

```text type-fragment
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

1. r[std-fs.write.owned-temp-methods] `std.fs` declares the host capability trait `FsWrite` with the methods above. Code imports it, as in `use std.fs.FsWrite`.
2. r[std-fs.write.replace] `write_bytes!` and `write_text!` create the file at `path`, or replace its whole content.
3. r[std-fs.write.append] `append_text!` adds `text` at the end of the file at `path`, and creates the file when there is none.
4. r[std-fs.write.append-bytes] `append_bytes!` adds `bytes` at the end of the file at `path`, as `append_text!` adds text.
5. r[std-fs.write.create-dir-all] `create_dir_all!` creates the directory at `path` and every missing directory above it.
6. r[std-fs.write.remove] `remove!` removes the file or the empty directory at `path`.
7. r[std-fs.write.rename] `rename!` moves the entry at `from` to `to`.
8. r[std-fs.write.create] `create!` creates the file at `path`, or empties it, and opens it for writing, as [Writing Files In Chunks](#writing-files-in-chunks) defines.
9. r[std-fs.write.set-permissions] `set_permissions!(path, mode)` sets the permission bits of the entry at `path`, as [Permissions And Real Paths](#permissions-and-real-paths) defines.
10. r[std-fs.write.symlink] `symlink!(target, link)` creates the symlink `link`, which names `target` as written, as [Symbolic Links](#symbolic-links) defines.
11. r[std-fs.write.provider-receivers] `FsWrite` is mutable; `open_options!` takes `*mut self` to retain its provider, and its other methods take `&mut self`.
12. r[std-fs.write.destination-parent] For `write_bytes!`, `write_text!`, `append_text!`, `append_bytes!`, `create!`, `copy!`, and `rename!`, a missing destination parent returns `NotFound` containing the supplied destination path.
13. r[std-fs.cancel.write] Cancelling the suspension of `write_bytes!`, `write_text!`, `append_text!`, or `append_bytes!` may leave a partial file at `path`.
14. r[std-fs.write.hard-link] `hard_link!(original: Path, link: Path) -> Result[void, FsError] $ FsWrite` creates another name for the original entry.
15. r[std-fs.write.hard-link.shared] Hard links share identity, stored content, permissions, and modification time.
16. r[std-fs.write.hard-link.existing] An existing destination is not replaced and returns `AlreadyExists`.
17. r[std-fs.write.hard-link.grant] The `FsWrite` grant must cover both paths.
18. r[std-fs.write.hard-link.symlink] Following a symbolic-link original is platform-specific, as Rust's `std::fs::hard_link`; platforms permitting a link to the symlink itself use that behavior.


19. r[std-fs.write.create-dir] `create_dir!(path: Path) -> Result[void, FsError] $ FsWrite` creates one directory through the covering provider.
20. r[std-fs.write.create-dir.exists] An existing path, including a symlink, returns `AlreadyExists(path)` without replacing it.
21. r[std-fs.write.create-dir.parent] A missing parent returns `NotFound(path)`, and a nondirectory parent returns `NotADirectory(path)`.
22. r[std-fs.write.remove-file] `remove_file!(path: Path) -> Result[void, FsError] $ FsWrite` removes one file or symbolic link through the covering provider.
23. r[std-fs.write.remove-file.directory] A directory is not removed and returns an error.
24. r[std-fs.write.remove-dir] `remove_dir!(path: Path) -> Result[void, FsError] $ FsWrite` removes one empty directory through the covering provider.
25. r[std-fs.write.remove-dir.nonempty] A nonempty directory returns an error without removing its contents.
26. r[std-fs.write.strict-remove.missing] `remove_file!` and `remove_dir!` return `NotFound(path)` when the supplied path does not exist.
27. r[std-fs.write.strict-remove.links] Strict removal never traverses the final symbolic link to remove its target.
28. r[std-fs.write.strict.host] Hosts use their platform's nonrecursive directory creation, unlink, and directory removal operations, as Rust's corresponding filesystem functions do.
29. r[std-fs.write.strict.memory] `MemoryFs` implements strict creation and removal for its selected path dialect, preserving entries on failure.
30. r[std-fs.write.strict.empty] `create_dir!`, `remove_file!`, and `remove_dir!` return `NotFound(path)` for an empty path.

> **Why.** An identity supports one hash lookup per entry, without comparing
> paths or hashing file contents. Hard links refer to shared filesystem objects;
> separate copies remain independent.
31. r[std-fs.read.provider-receivers] `FsRead` remains readonly, with value receivers; a counted provider reference reads the shared object it refers to.


## Temporary Directories

A **temporary directory** is an owned tree registered with `using!` for cleanup.

```hd complete std/fs/temporary-directories/temporary-directories.hd
use std.fs.{FsError, FsWrite, temp_dir, write_text}

fn prepare!() -> Result[void, FsError] $ FsWrite:
    using! dir = temp_dir!("ledger-")?
    write_text!(dir.path.join("input.txt"), "input")?
    .Ok(())
```

1. r[std-fs.temp-dir.declaration] `temp_dir!(prefix: string) -> Result[TempDir, FsError] $ FsWrite` returns a fresh temporary-directory resource.
2. r[std-fs.temp-dir.atomic] Creation atomically claims a directory under the host's operating-system temporary directory, independently of concurrent processes.
3. r[std-fs.temp-dir.prefix] The literal filename prefix must contain neither a path separator nor NUL; an invalid prefix returns `FsError.Other`.
4. r[std-fs.temp-dir.path] `TempDir` is a value with a public `path: Path` naming its created directory and private ownership state.
5. r[std-fs.temp-dir.protocol] `TempDir` implements `AsyncDisposable` without an additional requirement row.
6. r[std-fs.temp-dir.cleanup-scopes] Unless kept, disposal attempts recursive tree removal on normal, error, and cancelled exits, under the [using rules](../lang/06-control-flow.md#using-bindings).
7. r[std-fs.temp-dir.aliases] Copies share ownership state, so disposal through one copy also disposes every alias and repeated disposal does nothing.
8. r[std-fs.temp-dir.original-path] Changing the public `path` field does not change the tree that disposal removes.
9. r[std-fs.temp-dir.provider] The resource retains its creating provider, including after that provider's `$.with` scope ends.
10. r[std-fs.temp-dir.grant] Host creation requires an `FsWrite` grant covering the operating-system temporary directory.
11. r[std-fs.temp-dir.memory] `MemoryFs` creates and removes independent virtual temporary trees without accessing the host filesystem.
12. r[std-fs.temp-dir.raw-create] `FsWrite.create_temp_dir!(prefix: string) -> Result[Path, FsError]` performs the atomic creation used by `temp_dir!`.
13. r[std-fs.temp-dir.remove-tree] `FsWrite.remove_dir_all!(path: Path) -> Result[void, FsError]` recursively removes the named tree without following symbolic links inside it.
14. r[std-fs.temp-dir.absent] Removing an absent tree succeeds; a regular file instead returns `NotADirectory(path)`.
15. r[std-fs.temp-dir.keep] `TempDir.keep(self) -> Path` disables automatic removal through every alias and returns the original created path.
16. r[std-fs.temp-dir.keep-original] Changing the public `path` field does not change the path that `keep` returns.
17. r[std-fs.temp-dir.keep-closed] Repeating `keep`, or calling it after disposal, returns the original path without creating or removing anything.
18. r[std-fs.temp-dir.keep-pure] `keep` is synchronous, requires no provider or grant, and takes constant work without filesystem access.
19. r[std-fs.helper.remove-dir-all] `remove_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite` forwards once to the covering provider, preserving its errors and cancellation.
20. r[std-fs.temp-dir.close] `TempDir.close!(self) -> Result[void, FsError]` removes the original tree through its creating provider and returns the first cleanup error.
21. r[std-fs.temp-dir.close-once] Closing or disposing one alias disables later cleanup through every alias, including when removal returns an error.
22. r[std-fs.temp-dir.close-closed] Closing a kept or already closed resource returns `.Ok(())` without filesystem access.
23. r[std-fs.temp-dir.cleanup-best-effort] Disposal ignores cleanup errors; `close!` makes those errors observable.
24. r[std-fs.temp-dir.provider-remove] `FsWrite.remove_temp_dir!(path: Path) -> Result[void, FsError]` removes an owned temporary tree, with a default body forwarding to `remove_dir_all!`.
25. r[std-fs.temp-dir.host-permissions] Host implementations of `remove_temp_dir!` restore owner write and search permission on directories before removing their contents.
26. r[std-fs.temp-dir.host-links] Host owned-tree removal never follows symbolic links or changes permissions outside the tree.
27. r[std-fs.temp-dir.plain-removal] `remove_dir_all!` retains its ordinary removal semantics without permission recovery.

> **Why.** `using!` ties cleanup to a scope, while counted provider values preserve the filesystem that created the resource.
> Atomic creation follows `mkdtemp`, Go's `os.MkdirTemp`, and Rust's `tempfile::TempDir`.
> Permission recovery follows Python's `TemporaryDirectory`; fallible close follows Rust's `TempDir::close`.

See also: [temporary-directory grants](../cli/command-line.md#temporary-directory-scope), [provider values](../lang/11-requirements-and-suspension.md#provider-values).

## Copying Files

```hd complete
use std.fs.{FsError, FsWrite, copy}
use std.path.Path

fn backup!(src: Path, dest: Path) -> Result[void, FsError] $ FsWrite:
    copy!(src, dest)
```

1. r[std-fs.copy.bytes] `FsWrite.copy!(from: Path, to: Path) -> Result[void, FsError]` copies the source file's bytes to the destination.
2. r[std-fs.copy.replace] Copying creates a missing destination file or replaces its entire content.
3. r[std-fs.copy.host] A host provider copies inside the host, without transferring the file's bytes into the program.
4. r[std-fs.copy.read-grant] The host checks the source against the `FsRead` grant, as for `read_bytes!`.
5. r[std-fs.copy.write-grant] The host checks the destination against the `FsWrite` grant, as for `write_bytes!`.
6. r[std-fs.copy.refused] A refused endpoint returns `NotGranted` naming that endpoint, before copying any bytes.
7. r[std-fs.copy.source-missing] A missing source returns `NotFound(from)`.
8. r[std-fs.copy.source-directory] A directory source returns `IsADirectory(from)`.
9. r[std-fs.copy.destination-directory] A destination directory returns `IsADirectory(to)`.
10. r[std-fs.copy.destination-parent-file] A destination below a file returns `NotADirectory(to)`.
11. r[std-fs.copy.alias] Copying a file to another path for the same file succeeds without changing its bytes.
12. r[std-fs.memory.copy] `MemoryFs.copy!` reads the source bytes and writes them to the destination with its existing read and write errors.
13. r[std-fs.copy.permissions] Copying also copies the source permission bits to the destination, as Rust’s `std::fs::copy` does.
14. r[std-fs.helper.copy] `pub fn copy!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite` calls `copy!(from, to)` on the covering `FsWrite` provider.

> **Why.** Copying is one host operation: a program need not read bytes
> only to send them straight back. Separate source and destination grants
> preserve the authority of the corresponding read and write operations.
> Permission copying follows [Rust’s `fs::copy`](https://doc.rust-lang.org/std/fs/fn.copy.html).

## Copying Trees

`copy_dir_all!` copies a tree into a fresh destination without following its symbolic links.

```hd complete std/fs/copying-trees/copy-tree.hd
use std.fs.{CopyTreeError, FsRead, FsWrite, copy_dir_all}
use std.path.Path

fn prepare!() -> Result[void, CopyTreeError] $ FsRead + FsWrite:
    copy_dir_all!(Path("templates"), Path("build"))
```

1. r[std-fs.copy-tree.decl] `copy_dir_all!(from: Path, to: Path) -> Result[void, CopyTreeError] $ FsRead + FsWrite` is an ordinary shared helper.
2. r[std-fs.copy-tree.error] `CopyTreeError` is an `@error` enum with `Fs(@from error: FsError)` and `DestinationInsideSource(from: Path, to: Path)` variants.
3. r[std-fs.copy-tree.source] A missing source returns `Fs(NotFound(from))`; a regular-file source returns `Fs(NotADirectory(from))`.
4. r[std-fs.copy-tree.fresh] An existing destination, including a symbolic link, returns `Fs(AlreadyExists(to))` before any destination mutation.
5. r[std-fs.copy-tree.entries] Copying creates missing destination parents and preserves empty directories and file bytes.
6. r[std-fs.copy-tree.links] Symbolic links, including the source root, are recreated with their targets as written, without traversing them.
7. r[std-fs.copy-tree.descendant] For a directory source, a destination inside its canonical tree returns `DestinationInsideSource(from, to)` before creation.
8. r[std-fs.copy-tree.ancestor] The descendant check resolves the nearest existing destination ancestor before appending missing components, including through symbolic links.
9. r[std-fs.copy-tree.order] Entries are copied depth first, with each directory's immediate children ordered by their literal names' byte ordering.
10. r[std-fs.copy-tree.failure] Copying stops at the first filesystem error, wrapping it in `Fs`, without rolling back completed entries.
11. r[std-fs.copy-tree.cancel] Cancellation leaves completed entries and any partial result of the cancelled provider operation.
12. r[std-fs.copy-tree.file-copy] Regular files use the provider's `copy!` operation and its grant and metadata behavior.
13. r[std-fs.copy-tree.host-dialect] Shared filesystem helpers construct and compare paths using the host dialect, independently of a fake provider's dialect.
14. r[std-fs.copy-tree.grants] Host copying requires `FsRead` coverage for source entries, destination paths and ancestor queries, and `FsWrite` coverage for destination writes.

> **Why.** Preserving links prevents cycles and traversal outside the source tree.
> Canonical parent checks reject copying back into the source before destination creation.
> Shared helpers compose filesystem operations without adding host methods.

## Atomic Writes

`write_atomic!` replaces a file so that a reader never sees it half
written:

```text complete std/fs/atomic-writes/write-atomic.hd
use std.fs.{FsError, FsWrite, write_atomic}
use std.path.Path

fn save_config!(text: string) -> Result[void, FsError] $ FsWrite:
    write_atomic!(Path("app.toml"), text.to_utf8())
```

1. r[std-fs.write-atomic] `pub fn write_atomic!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite` writes `bytes` to the sibling `PATH.hd-tmp`, then renames it over `path`. A reader of `path` sees the whole old content or the whole new content.
2. r[std-fs.write-atomic.free] `write_atomic!` is a free function over `write_bytes!`, `rename!`, and `remove!` of the covering provider, so every provider has it.
3. r[std-fs.write-atomic.errors] An error that names the staging file names `path` instead. A failed rename removes the staging file.
4. r[std-fs.write-atomic.durability] `write_atomic!` makes no promise across a crash of the machine: it does not flush the file to its device.

> **Why.** The staging file is a sibling, so the rename never crosses
> devices, as Go's `renameio` and Python's `atomicwrites` arrange it.

## Suspension

1. r[std-fs.suspends] File system access is I/O, so every method of `FsRead` and `FsWrite` is a bang method.
2. r[std-fs.special-file] A read of a special file, such as a FIFO, a device, or a named pipe, lets other tasks run while it waits, by [`std-host.op.wait`](host.md#r-std-host.op.wait).
3. r[std-fs.special-file.deadline] Such a read has no other deadline guarantee.

```text complete std/fs/file-helpers/fs-helpers.hd
use std.fs.FsRead
use std.path.Path

fn show!(path: Path) -> string $ FsRead:
    match $.use(FsRead).read_text!(path):   # a bang call: it suspends on I/O
        .Ok(text) => text
        .Err(_) => ""
```

> **Why.** Reading and writing are separate traits, so a row says which
> one a function needs. A program that only reads gains no authority
> to change files.

## File Helpers

```text complete std/fs/file-helpers/fs-helpers.hd
use std.fs.{FsError, FsRead, FsWrite, read_text, write_text}
use std.path.Path

fn copy_notes!() -> Result[void, FsError] $ FsRead + FsWrite:
    text := read_text!(Path("notes.txt"))?
    write_text!(Path("notes.bak"), text)
```

1. r[std-fs.helper.read-text] `std.fs` declares `pub fn read_text!(path: Path) -> Result[string, FsError] $ FsRead`, which calls `read_text!(path)` on the `FsRead` provider that covers the call.
2. r[std-fs.helper.write-text] `std.fs` declares `pub fn write_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite`, which calls `write_text!(path, text)` on the `FsWrite` provider that covers the call.
3. r[std-fs.helper.suspends] Every helper in this section is a bang function. `std` declares no helper that reads or writes a file without suspending.
4. r[std-fs.helper.read-bytes] `std.fs` declares `pub fn read_bytes!(path: Path) -> Result[List[u8], FsError] $ FsRead`, which calls `read_bytes!(path)` on the covering `FsRead` provider.
5. r[std-fs.helper.list-dir] `std.fs` declares `pub fn list_dir!(path: Path) -> Result[List[Entry], FsError] $ FsRead`, which calls `list_dir!(path)` on the covering `FsRead` provider.
6. r[std-fs.helper.stat] `std.fs` declares `pub fn stat!(path: Path) -> Result[Entry?, FsError] $ FsRead`, which calls `stat!(path)` on the covering `FsRead` provider.
7. r[std-fs.helper.write-bytes] `std.fs` declares `pub fn write_bytes!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite`, which calls `write_bytes!(path, bytes)` on the covering `FsWrite` provider.
8. r[std-fs.helper.append-text] `std.fs` declares `pub fn append_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite`, which calls `append_text!(path, text)` on the covering `FsWrite` provider.
9. r[std-fs.helper.create-dir-all] `std.fs` declares `pub fn create_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite`, which calls `create_dir_all!(path)` on the covering `FsWrite` provider.
10. r[std-fs.helper.remove] `std.fs` declares `pub fn remove!(path: Path) -> Result[void, FsError] $ FsWrite`, which calls `remove!(path)` on the covering `FsWrite` provider.
11. r[std-fs.helper.rename] `std.fs` declares `pub fn rename!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite`, which calls `rename!(from, to)` on the covering `FsWrite` provider.
12. r[std-fs.helper.row] A helper's row names exactly the capability of the method it calls: `FsRead` for `read_text!`, `read_bytes!`, `list_dir!`, and `stat!`, and `FsWrite` for the others.

```text type-fragment
use std.fs.{FsError, append_text, list_dir, stat}
use std.fs.{EntryKind, FsRead, FsWrite}
use std.path.Path

fn log_line!(path: Path, line: string) -> Result[bool, FsError] $ FsRead + FsWrite:
    append_text!(path, "${line}\n")?
    .Ok(stat!(path)?.is_some())

fn count_files!(dir: Path) -> Result[usize, FsError] $ FsRead:
    let mut count: usize = 0
    for entry in list_dir!(dir)?:
        if entry.kind == EntryKind.File:
            count = count + 1
    .Ok(count)
```

> **Why.** A non-suspending wrapper would give each file operation two
> spellings. A program that reads files declares `main!`.
>
> **No `exists!`.** A missing path already gives `.None` from `stat!`.
> Use `stat!(path)?.is_some()` to test for existence while preserving failures such as denied access.

## Reading Files In Chunks

`open!` opens a file to read it a chunk at a time, so a filter holds one
chunk and can stop before the end:

```text complete
use std.fs.{FsError, FsRead, open}
use std.io.Read
use std.path.Path

fn first_bytes!(path: Path) -> Result[List[u8], FsError] $ FsRead:
    using! file = open!(path)?
    .Ok(file.read!(16).unwrap_or([]))
```

```text type-fragment
use std.fs.{Entry, FileTimes, FsError, FsRead}
use std.io.{IoError, Read, ReadAt, Seek, Write}
use std.ops.AsyncDisposable
use std.path.Path
use std.time.Timestamp

pub trait File < Read & ReadAt & Write & Seek & AsyncDisposable:
    fn set_len!(&mut self, length: u64) -> Result[void, IoError]
    fn sync_all!(&mut self) -> Result[void, IoError]
    fn sync_data!(&mut self) -> Result[void, IoError]
    fn metadata!(&self) -> Result[Entry, IoError]
    fn set_times!(&mut self, times: FileTimes) -> Result[void, IoError]
    fn set_modified!(&mut self, time: Timestamp) -> Result[void, IoError]

pub fn open!(path: Path) -> Result[*mut dyn File, FsError] $ FsRead
```

1. r[std-fs.open.decl] `std.fs` declares `pub fn open!(path: Path) -> Result[*mut dyn File, FsError] $ FsRead`, which returns `open!(path)` of the covering `FsRead` provider without changing it. Code imports it, as in `use std.fs.open`.
2. r[std-fs.open.seek-access-handle] `std.fs` declares `File < Read & ReadAt & Write & Seek & AsyncDisposable`, whose counted references share one open file.
3. r[std-fs.open.errors] `open!` reports what `read_bytes!` of the same path reports: `NotGranted` outside the grant, `NotFound`, `PermissionDenied`, and `IsADirectory` for a directory.
4. r[std-fs.open.chunks] Each `read!(max)` of a host `File` returns the file's next bytes, at most `max`, with one host call. A regular file's chunk is `max` bytes, or all that are left when fewer.
5. r[std-fs.open.read-at] Each `read_at!(offset, max)` of a host `File` returns the file's bytes from `offset`, at most `max`, fewer only at the end, with one host call. The host uses positioned reads, `pread` on POSIX, which leave the position of `read!` where it was. `size!` returns the file's length with one host call. On a special file both return `.Err(IoError.Other(message))`.
6. r[std-fs.open.special-file] Reading a special file such as a FIFO returns the available bytes, up to `max`. Other tasks can run while the read waits for data.
7. r[std-fs.open.dispose-access] A `File` is a closable handle by [Closable Handles](../lang/10-modules.md#closable-handles), which a `using!` binding disposes. Its `dispose!` closes the file and releases its host descriptor. Disposing a closed file does nothing. After a dispose, every I/O operation through any copy returns `.Err(IoError.Closed)`.
8. r[std-fs.open.default] `FsRead.open!` has a default body: it calls `read_bytes!(path)` and serves those bytes from memory, as a [`Cursor`](io.md#cursor) does, `read_at!` included, until it is disposed. `MemoryFs` uses it.

> **Why.** Like a [`std.net` socket](net.md#socket-handles), a file closes at the end of its `using!` scope.
> A loop opening one file per iteration therefore holds only one at a time.
> Closing a file opened for reading reports nothing actionable, so `File` has no `close`.

## Writing Files In Chunks

`create!` opens a file to write it a chunk at a time, so a program
streams output to a file without holding all of it:

```text complete std/fs/writing-files-in-chunks/create-writes-a-file-in-chunks.hd
use std.fs.{FsError, FsWrite, create}
use std.io.Write
use std.path.Path

fn save_lines!(path: Path, lines: List[string]) -> Result[void, FsError] $ FsWrite:
    using! out = create!(path)?
    for line in lines:
        out.write!("${line}\n".to_utf8()).expect("write")
    .Ok(())
```

```text type-fragment
use std.io.Write
use std.ops.AsyncDisposable

pub trait FileWriter < Write & AsyncDisposable

pub fn create!(path: Path) -> Result[*mut dyn FileWriter, FsError] $ FsWrite
```

1. r[std-fs.create.decl] `std.fs` declares `pub fn create!(path: Path) -> Result[*mut dyn FileWriter, FsError] $ FsWrite`, which opens the file through `create!(path)` of the covering `FsWrite` provider. Code imports it, as in `use std.fs.create`.
2. r[std-fs.create.handle] `std.fs` declares the handle trait `FileWriter < Write & AsyncDisposable`, which a provider's `create!` returns as a `*mut dyn FileWriter`. Every copy of the reference reaches the one open file.
3. r[std-fs.create.truncate] `create!` creates the file at `path` when there is none, and empties an existing one, before it returns.
4. r[std-fs.create.errors] `create!` reports what `write_bytes!` of the same path reports: `NotGranted` outside the grant, `NotFound` for a missing parent, `PermissionDenied`, and `IsADirectory` for a directory.
5. r[std-fs.create.chunks] Each `write!(bytes)` of a host `FileWriter` appends `bytes` to the file with one host call, and returns once the operating system has them. `flush!` returns at once.
6. r[std-fs.create.special-file] A write to a special file, such as a FIFO, lets other tasks run while it waits for the reader to take the bytes.
7. r[std-fs.create.dispose] A `FileWriter` is a closable handle by [Closable Handles](../lang/10-modules.md#closable-handles), which a `using!` binding disposes. Its `dispose!` closes the file. Disposing a closed writer does nothing. After a dispose, `write!` through any copy returns `.Err(IoError.Closed)`.
8. r[std-fs.create.follows-file] A host writer writes to the file it opened, as an open descriptor does: after `rename!`, its writes reach the file at its new path.
9. r[std-fs.create.default] Providers with their own handles return `.Some(writer)` from `FsWrite.create!`. The default calls `write_bytes!(path, [])` and returns `.None`. The `create!` helper then supplies a writer that calls the same provider's `append_bytes!(path, bytes)` on each `write!` until disposal. An append failure of `NotGranted` gives `IoError.NotGranted`. Other failures give `IoError.Other` with the error text. `MemoryFs` uses this default.

> **Why.** `create!` preserves the write-only `FileWriter` interface.
> `OpenOptions` provides a single `File` with selected read and write access,
> as Rust's `OpenOptions` does.

## File Opening Options

`OpenOptions` selects access and creation flags for one file through the
covering `FsWrite` provider. `open! $ FsRead` remains the read-only convenience.

```text complete
use std.fs.{FsError, FsWrite, OpenOptions}
use std.io.Write
use std.path.Path

fn append_record!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite:
    using! file = OpenOptions::new().append(true).create(true).open!(path)?
    file.write!(bytes).expect("write record")
    .Ok(())
```

| Method | Signature | Effect when enabled |
| --- | --- | --- |
| `new` | `OpenOptions::new() -> *mut OpenOptions` | All flags start disabled |
| `read` | `read(*mut self, enabled: bool) -> *mut OpenOptions` | Permits `read!` and `read_at!` |
| `write` | `write(*mut self, enabled: bool) -> *mut OpenOptions` | Permits `write!` |
| `append` | `append(*mut self, enabled: bool) -> *mut OpenOptions` | Permits writing at the current end of the file |
| `truncate` | `truncate(*mut self, enabled: bool) -> *mut OpenOptions` | Empties an existing file when opening |
| `create` | `create(*mut self, enabled: bool) -> *mut OpenOptions` | Creates a missing file |
| `create_new` | `create_new(*mut self, enabled: bool) -> *mut OpenOptions` | Creates only when the final entry does not exist |
| `open!` | `open!(self, path: Path) -> Result[*mut dyn File, FsError] $ FsWrite` | Opens with the selected flags |

1. r[std-fs.options.decl] `std.fs` declares `OpenOptions` with the methods above and private flags.
2. r[std-fs.options.builder] Each flag setter replaces that flag and returns the same counted object, which may be reused for multiple opens.
3. r[std-fs.options.provider] `open!` calls `open_options!(path, options)` on the covering `FsWrite` provider, which owns the returned handle.
4. r[std-fs.options.read-grant] A host open with `read(true)` requires the `FsRead` grant to cover the path.
5. r[std-fs.options.write-grant] Enabling `write`, `append`, `truncate`, `create`, or `create_new` requires host `FsWrite` coverage before mutation.
6. r[std-fs.options.access-required] Opening without read, write, or append access returns `FsError.Other`.
7. r[std-fs.options.creation-access] Creation or truncation without write or append access returns `FsError.Other`.
8. r[std-fs.options.append-truncate] Append and truncate together return `FsError.Other` unless `create_new` is enabled.
9. r[std-fs.options.exclusive] `create_new(true)` atomically creates a new file, ignoring `create` and `truncate`, and returns `AlreadyExists(path)` for any existing final entry.
10. r[std-fs.options.exclusive-link] Exclusive creation does not follow the final symbolic link, even when its target is missing.
11. r[std-fs.options.missing] Without `create` or `create_new`, a missing file returns `NotFound(path)`.
12. r[std-fs.options.parent] Creation does not create missing parent directories, which return `NotFound(path)`.
13. r[std-fs.options.disabled] Reading without read access or writing without write or append access returns `IoError.Other`, including requests for zero bytes.
14. r[std-fs.options.position] Each open starts at position zero; ordinary reads and writes advance that position by the bytes transferred.
15. r[std-fs.options.overwrite] A nonappend write replaces bytes at the current position, preserving following bytes and filling a gap with zeros.
16. r[std-fs.options.append] Each nonempty append write starts at the file's current end, then advances that handle's position past its written bytes.
17. r[std-fs.options.empty-write] An enabled empty write succeeds without changing bytes or position.
18. r[std-fs.options.read-at] `read_at!` leaves the sequential position unchanged; `size!` does not require read access.
19. r[std-fs.options.flush] `flush!` on an open `File` succeeds without requesting durable storage, regardless of its access mode.
20. r[std-fs.options.aliases] Handle aliases share position and close state; separate opens have independent positions and share the file's content.
21. r[std-fs.options.identity] A handle retains its opened file across rename or unlink; a replacement at the old path does not retarget it.
22. r[std-fs.options.memory] `MemoryFs.open_options!` implements these access, creation, position, and identity rules for its selected path dialect.
23. r[std-fs.options.memory-snapshot] Copying a `MemoryFs` value preserves a content snapshot; an open handle changes only its owning provider's version.

> **Why.** Rust's access and creation flags cover read/write and append handles
> without another handle type. The provider owns the file even when `FsRead`
> and `FsWrite` are installed with different fakes.

## Symbolic Links

A **symlink** is an entry that names another path, its target. Most
operations follow it; a few act on the link itself:

```text complete std/fs/symbolic-links/links-on-the-host-and-memory-fs.hd
use std.fs.{EntryKind, FsError, FsRead, FsWrite, lstat, stat, symlink}
use std.path.Path

fn is_dangling!(path: Path) -> Result[bool, FsError] $ FsRead:
    match lstat!(path)?:
        .Some(entry) => .Ok(entry.kind == EntryKind.Symlink && stat!(path)?.is_none())
        .None => .Ok(false)

fn link_latest!(release: Path) -> Result[void, FsError] $ FsWrite:
    symlink!(release, Path("latest"))
```

1. r[std-fs.link.follow] Every operation follows each symlink in `path`, the last component's included, except those that `std-fs.link.itself` lists.
2. r[std-fs.link.itself] `lstat!`, `read_link!`, `remove!`, `remove_dir_all!`, `rename!`, and `symlink!` act on a final symlink itself. They follow symlinks before the last component.
3. r[std-fs.link.create] `symlink!` stores `target` as written, and nothing need exist there. A relative target is resolved from the link's directory when the link is followed.
4. r[std-fs.link.errors] `symlink!` reports `AlreadyExists` when an entry is at `link`, and what `write_bytes!` reports for a missing or file parent. The grant covers `link`, never `target`.
5. r[std-fs.link.loop] A path whose symlinks lead to each other without end is `FsError.Other`.
6. r[std-fs.link.windows] On Windows, `symlink!` makes a directory link when the target is a directory. Without the privilege to make links, it reports `PermissionDenied`.

> **Why.** `stat!` follows, as Python's `stat`, Rust's `metadata` and Go's
> `Stat` do, so a link to a file reads as the file. `lstat!` keeps
> Python's name for the call that does not.

## Permissions And Real Paths

`Entry.mode` holds an entry's permission bits, `set_permissions!` sets
them, and `canonicalize!` names the file a path reaches:

```text complete std/fs/permissions-and-real-paths/modes-and-canonicalize.hd
use std.fs.{FsError, FsRead, FsWrite, canonicalize, set_permissions, stat}
use std.path.Path

fn make_executable!(script: Path) -> Result[void, FsError] $ FsRead + FsWrite:
    let .Some(entry) = stat!(script)? else:
        return .Err(FsError.NotFound(path=script))
    set_permissions!(script, entry.mode.unwrap_or(0o644) | 0o111)

fn same_file!(a: Path, b: Path) -> Result[bool, FsError] $ FsRead:
    .Ok(canonicalize!(a)? == canonicalize!(b)?)
```

1. r[std-fs.entry.mode] `Entry.mode` holds the entry's permission bits, `0o7777` at most, when the provider reports them. Host providers report them for every entry.
2. r[std-fs.entry.mode.windows] On Windows, `mode` is synthesized as Go and Node do: `0o444` for a read-only entry, else `0o666`, plus `0o111` on a directory.
3. r[std-fs.write.set-permissions.require] `set_permissions!` requires `mode <= 0o7777`, a mode of permission bits only. Panic: `explicit-panic`.
4. r[std-fs.write.set-permissions.follow] `set_permissions!` follows symlinks, as `chmod` does. A missing path is `NotFound`.
5. r[std-fs.write.set-permissions.windows] On Windows, `set_permissions!` changes only the read-only attribute: it is set when `mode` lacks `0o200`, and cleared when `mode` has it.
6. r[std-fs.canonicalize.absolute] A host provider's `canonicalize!` returns an absolute path with every symlink, `.`, and `..` resolved. On Windows it is a plain `C:\...` path unless only the `\\?\` form can name it.
7. r[std-fs.canonicalize.errors] `canonicalize!` of a path where nothing is reports `NotFound`. A loop of symlinks is `Other`.
8. r[std-fs.canonicalize.grant] The grant must cover the resolved path. A symlink that leads out of the grant is `NotGranted`.

> **Why.** The mode is a number, as Python's `st_mode` and `chmod` take it,
> so no `Permissions` type is needed. `canonicalize!` is Rust's name for
> `realpath`; it dedupes paths that reach one file.

## Walking And Globbing

```text complete std/fs/walking-and-globbing/fs-walk.hd|std/fs/walking-and-globbing/fs-glob.hd
use std.fs.{EntryKind, FsError, FsRead, glob, walk}
use std.path.Path

fn markdown!(root: Path) -> Result[List[Path], FsError] $ FsRead:
    let mut found: List[Path] = []
    for entry in walk!(root)?:
        if entry.kind == EntryKind.File && entry.path.extension() == .Some("md"):
            found.push(entry.path)
    .Ok(found)

fn markdown_again!() -> Result[List[Path], FsError] $ FsRead:
    glob!("docs/**/*.md")
```

`walk!` lists a whole tree and `glob!` lists the paths that fit a
pattern. Both read only through `list_dir!` and `lstat!` of the covering
`FsRead` provider, so each reports a symlink as one entry.

1. r[std-fs.walk.decl] `std.fs` declares `pub fn walk!(root: Path) -> Result[List[Entry], FsError] $ FsRead`.
2. r[std-fs.walk.entries] `walk!` returns one `Entry` for every entry below `root`, at any depth, and none for `root` itself. Each `Entry` is the one `list_dir!` returns for it.
3. r[std-fs.walk.order] Traversal is depth first. Each directory's entries follow the byte order of their path text. A directory entry immediately precedes the entries beneath it.
4. r[std-fs.walk.symlinks] A symlink is one entry, with the kind `Symlink`. `walk!` does not look into it.
5. r[std-fs.walk.empty] A directory with no entries adds only its own entry, and an empty `root` gives an empty list.
6. r[std-fs.walk.error] When a `list_dir!` call fails, `walk!` returns that call's `.Err` and no list. So a missing `root` is `NotFound(root)`, and a file as `root` is `NotADirectory(root)` on a provider that reports it.
7. r[std-fs.glob.decl] `std.fs` declares `pub fn glob!(pattern: string) -> Result[List[Path], FsError] $ FsRead`.
8. r[std-fs.glob.components] `glob!` splits `pattern` at `/` into components and ignores empty ones. A pattern with no component matches nothing.
9. r[std-fs.glob.star] Within a component, `*` matches any run of characters, the empty run included.
10. r[std-fs.glob.one] `?` matches exactly one character.
11. r[std-fs.glob.class] `[` starts a class that ends at the next `]` and matches one character: one of the listed characters, or one in a range `low-high`. A `!` right after `[` makes the class match any character it does not list. A `-` is a range only between two characters, and is a plain character first or last in the class.
12. r[std-fs.glob.literal] Any other character matches itself, and there is no escape. To match `*`, `?`, or `[` itself, write it in a class, as in `[*]`.
13. r[std-fs.glob.dot] `*`, `?`, and a class match a leading `.` of a name like any other character.
14. r[std-fs.glob.deep] A component that is exactly `**` matches zero or more directories. The pieces `**` inside a longer component are two `*`.
15. r[std-fs.glob.deep-last] A `**` as the last component matches every entry below the directory before it, at any depth, and not that directory itself.
16. r[std-fs.glob.directories] A component before the last matches only a directory. The last component matches a file, a directory, or a symlink.
17. r[std-fs.glob.symlinks] No component, `**` included, looks into a symlink.
18. r[std-fs.glob.relative] A pattern that does not start with `/` is relative: `glob!` matches below the current directory, and its results do not start with `/`.
19. r[std-fs.glob.absolute] A pattern that starts with `/` is absolute: `glob!` matches below `/`, and its results start with `/`.
20. r[std-fs.glob.result] Each result is the matched components and entry names joined by `/`. The list is in the byte order of the path text, with no path twice.
21. r[std-fs.glob.none] A pattern that matches nothing gives `.Ok([])`. A directory that is missing or is a file matches nothing, and is not an error.
22. r[std-fs.glob.error] An unclosed `[`, an empty class (`[]` or `[!]`) or a backwards range gives `.Err(FsError.Other(message))`. A range runs backwards when its low end exceeds its high end. The message is `invalid glob pattern PATTERN: REASON`. `REASON` is `unclosed [`, `empty class`, or `range LOW-HIGH runs backwards`.
23. r[std-fs.glob.error.first] `glob!` checks every component before it reads the file system, so a bad pattern fails even when an earlier component matches nothing. A `list_dir!` or `stat!` failure ends `glob!` with that call's `.Err`.
24. r[std-fs.glob.row] `walk!` and `glob!` have the row `FsRead`, and they are bang functions by [`std-fs.helper.suspends`](#r-std-fs.helper.suspends).

> **Why.** The tree walk is the loop every file tool writes by hand, and
> a pattern is how people name a set of files. Both build on `FsRead`, so
> `MemoryFs` tests them with no host support. Go's `filepath.WalkDir`
> and Rust's `walkdir` also visit a directory before its contents. A fixed
> order makes the result the same on every host.
>
> **Why symlinks stay closed.** A symlink to a parent directory would make
> a walk run forever. `walkdir` follows links only on request,
> and Go's `WalkDir` never follows them. A program that wants links followed reads
> the `Symlink` entry and walks its target.
>
> **Why `glob!` is relative to the current directory.** Python's `glob` and the `glob` crate also resolve relative patterns this way.
> Both use `!` to negate a class.

## Memory File System

`MemoryFs` is the deterministic provider of `FsRead` and `FsWrite`. It
holds its files in memory, and a test supplies it with `$.with`:

```text complete std/fs/memory-file-system/memory-fs.hd
use std.fs.{FsError, FsRead, FsWrite, MemoryFs, read_text, write_text}
use std.path.Path
fn copy_notes!() -> Result[void, FsError] $ FsRead + FsWrite:
    text := read_text!(Path("notes.txt"))?
    write_text!(Path("notes.bak"), text)

tests:
    use std.testing.assert

    it("copies in memory"):
        files := MemoryFs::new()
        assert(files.write_text!(Path("notes.txt"), "tea").is_ok(), reason="seeded")
        $.with(FsRead=files, FsWrite=files):
            assert(copy_notes!().is_ok(), reason="copied")
        assert(files.read_text!(Path("notes.bak")).unwrap_or("") == "tea", reason="the copy")
```

1. r[std-fs.memory.decl] `std.fs` declares `MemoryFs`, which implements `FsRead` and `FsWrite`, with private fields. Code imports it, as in `use std.fs.MemoryFs`.
2. r[std-fs.memory.new-ref] `MemoryFs::new() -> *mut MemoryFs` creates a file system with no files or directories. The reference points to a `MemoryFs` struct. Installing `FsRead=files, FsWrite=files` shares one object between the providers. Tests can read through `files` what the code under test wrote.
3. r[std-fs.memory.dialect-keys] Each operation parses keys in its selected dialect, omitting empty and dot components except verbatim Windows dots.
4. r[std-fs.memory.dialect-prefixes] Keys preserve roots and Windows prefixes, comparing those prefixes by `std-path.windows.prefix-equality`.
5. r[std-fs.memory.literal-parent] Normalization leaves `..` components unchanged, without resolving parent directories.
6. r[std-fs.memory.dialect-roots] A prefix-free path with no components names `.` when unrooted, or its dialect’s root separator when rooted.
7. r[std-fs.memory.supplied-errors] Errors retain the caller's supplied path, including its original spelling.
8. r[std-fs.memory.dialect-directories] A directory exists only when `create_dir_all!` made it or it is a normalized dialect root.
9. r[std-fs.memory.create-dir-all] `create_dir_all!` records `path` and every directory above it, so each stays after the entries inside it are removed.
10. r[std-fs.memory.entry] A file's `Entry` has the kind `File` and its length in bytes. A directory's has the kind `Directory` and the size 0. A symlink's has the kind `Symlink` and the length of its target's text.
11. r[std-fs.memory.dialect-list-order] `list_dir!` returns direct children in byte order of their public, dialect-normalized path text.
12. r[std-fs.memory.dialect-root-directories] Normalized dialect roots always exist and report `Directory`, including Windows prefix paths without components.
13. r[std-fs.memory.relative-root-list] `list_dir!(Path("."))` lists direct relative children with bare paths, such as `a.md`.
14. r[std-fs.memory.rename] `rename!` of a directory moves every entry under it as well.
15. r[std-fs.memory.no-host] A `MemoryFs` never reads or changes the host's file system.
16. r[std-fs.memory.links] `MemoryFs` keeps symlinks by [Symbolic Links](#symbolic-links). With no symlink made, a lookup costs what it did without them.
17. r[std-fs.memory.dialect-link-target] Symlink targets join their link’s directory using the selected dialect, then cancel parent components without crossing a root.
18. r[std-fs.memory.link-loop] A lookup that follows more than 40 symlinks is `Other("too many levels of symbolic links: PATH")`, with the supplied path.
19. r[std-fs.memory.symlink] `symlink!` needs the link's parent directory, by the table below, and refuses a name that a file, a directory, or a symlink holds.
20. r[std-fs.memory.modes] A file's `mode` is `0o644` and a directory's `0o755` until `set_permissions!` sets it; a symlink's is `0o777`. A mode moves with its entry, and a removal drops it.
21. r[std-fs.memory.canonicalize] `canonicalize!` follows the links in `path`, then takes off each `..` with the component before it. A relative path stays relative, since the fake has no working directory.
22. r[std-fs.memory.link-tree] `rename!` of a directory moves the symlinks under it, and `remove_dir_all!` removes them. `remove_dir_all!` of a symlink removes only the link.

23. r[std-fs.memory.dialect-default] `MemoryFs::new()` selects `Dialect.Posix` on every host.
24. r[std-fs.memory.with-dialect] `MemoryFs::with_dialect(dialect: Dialect) -> *mut MemoryFs` creates an empty provider using that explicit dialect.
25. r[std-fs.memory.windows-separators] Windows keys accept both separators, except inside verbatim paths, where only backslash separates components.
26. r[std-fs.memory.windows-literals] Literal slashes, percent text, and verbatim dots remain distinct names and appear without internal encoding in returned paths.
27. r[std-fs.memory.windows-roots] Removing the prefix-free relative or rooted tree leaves entries belonging to Windows drive and UNC prefixes untouched.
28. r[std-fs.memory.file-id] Each stored file has a synthetic identity, distinct from independent files even when their content is identical.
29. r[std-fs.memory.hard-link] `MemoryFs.hard_link!` adds a name for the same stored file, preserving its identity.
30. r[std-fs.memory.hard-link.write] Writes, appends, permission changes, and scripted modification times through either name affect the shared stored file.
31. r[std-fs.memory.hard-link.remove] Removing one name leaves other hard links intact; removing and recreating a file gives it a new identity.
32. r[std-fs.memory.hard-link.rename] Renaming between two names of the same stored file succeeds without removing either name.
33. r[std-fs.memory.hard-link.symlink] A hard link to a `MemoryFs` symlink shares its identity and stored target text without following the final symlink.

> **Why.** An explicit fake dialect keeps tests independent of the host;
> prefix parsing is shared with the pure Windows path implementation.

Its failures are these, and it reports no other. Each error holds the
path that fails, which for a rename is `to` unless `from` is missing:

| Rule | Operation | Error |
| --- | --- | --- |
| r[std-fs.memory.destination-parent] Missing destination parent | `write_bytes!`, `write_text!`, `append_text!`, `append_bytes!`, `create!`, `copy!`, or `rename!` below a nonexistent directory | `NotFound(path)`, with the supplied destination path |
| r[std-fs.memory.error.not-found] Nothing there | reading, listing, removing, or renaming a path where no entry is | `NotFound(path)`, with the missing path |
| r[std-fs.memory.error.is-directory] A directory as a file | reading a directory, or writing, appending, creating, or renaming a file to a directory's path | `IsADirectory(path)` |
| r[std-fs.memory.error.not-directory] A file as a directory | listing a file, creating a directory at a file's path, renaming a directory onto a file, or writing, appending, creating, or renaming to a path below a file | `NotADirectory(path)` |
| r[std-fs.memory.error.not-empty] A directory with entries | removing it | `Other(message)` |
| r[std-fs.memory.error.utf8] Not text | `read_text!` of content that is not valid UTF-8 | `InvalidUtf8(path)`, as [`std-fs.read.text`](#r-std-fs.read.text) states |

> **Why.** A test states the files its code reads, and reads back what the
> code wrote, with nothing on disk to set up or clean. Go's `fstest.MapFS`
> serves tests the same way.

See also: [Path](path.md), [Mutable Providers](../lang/11-requirements-and-suspension.md#mutable-providers).

## Scripted Modification Times

`MemoryFs` records only the times a test supplies. It has no clock.

```hd complete
use std.fs.MemoryFs
use std.path.Path
use std.time.Timestamp

fn stamp(files: &mut MemoryFs, existing: Path, time: Timestamp) -> void:
    files.set_modified(existing, time).unwrap()
```

1. r[std-fs.memory.modified-none] A `MemoryFs` entry has `modified` equal to `.None` until its time is scripted.
2. r[std-fs.memory.set-modified] `set_modified(&mut self, path: Path, time: Timestamp) -> Result[void, FsError]` sets an existing file's or directory's modification time.
3. r[std-fs.memory.modified-missing] Setting a time on a missing path returns `.Err(FsError.NotFound(path))` with the supplied path.
4. r[std-fs.memory.modified-write] A successful `write_bytes!`, `write_text!`, or `append_text!` clears that entry's scripted time to `.None`.
5. r[std-fs.memory.modified-rename] Renaming an entry moves its scripted time, including the times of descendants moved with a directory.
6. r[std-fs.memory.modified-remove] Removing an entry removes its scripted time.
7. r[std-fs.memory.changed-none] `MemoryFs` returns `.None` for `changed`, including after a modification time is scripted.

> **Why.** A test can script deterministic ordering without reading a
> clock. After a write, retaining an old scripted time could hide stale
> metadata, so the new time is unknown until the test supplies it again.

## Scripted Entry Kinds

`MemoryFs` can script special-file metadata without opening a host pipe or device.

```hd complete
use std.fs.MemoryFs
use std.path.Path

fn as_pipe(files: &mut MemoryFs, existing: Path) -> void:
    files.set_kind(existing, .Fifo).unwrap()
```

1. r[std-fs.memory.set-kind] `MemoryFs.set_kind(&mut self, path: Path, kind: EntryKind) -> Result[void, FsError]` scripts an existing file's reported kind.
2. r[std-fs.memory.kind-values] The accepted kinds are `File`, `Fifo`, `Socket`, `BlockDevice`, and `CharDevice`.
3. r[std-fs.memory.kind-invalid] Passing `Directory`, `Symlink`, or `Other` returns `.Err(FsError.Other(message))`, without changing an entry.
4. r[std-fs.memory.kind-missing] For an accepted kind, a missing path returns `.Err(FsError.NotFound(path))`; a directory returns `.Err(FsError.IsADirectory(path))`.
5. r[std-fs.memory.kind-links] The path follows symbolic links, and hard links to the same record report the same scripted kind.
6. r[std-fs.memory.kind-metadata] Scripting a kind changes only metadata; it neither changes stored bytes nor introduces blocking special-file operations.

> **Why.** Tests can cover special-file decisions without host-specific
> creation commands or device access.

## Keeping Temporary Directories

Call [`keep`](#r-std-fs.temp-dir.keep) after successful work to retain the tree.

```hd complete
use std.fs.{FsError, FsWrite, temp_dir, write_text}
use std.path.Path

fn save!() -> Result[Path, FsError] $ FsWrite:
    using! dir = temp_dir!("saved-")?
    write_text!(dir.path.join("output"), "complete")?
    .Ok(dir.keep())
```


## File Length And Storage Synchronization

An open writable file can change length and synchronize its storage.
These operations act on the handle, including after its path is renamed.

```hd complete
use std.fs.File

fn truncate!(file: &mut dyn File) -> void:
    file.set_len!(0).unwrap()
```

1. r[std-fs.file.set-len] `File.set_len!(length: u64) -> Result[void, IoError]` changes the file length without moving its cursor.
2. r[std-fs.file.set-len-content] Shrinking discards trailing bytes; extending supplies zero bytes in the new range.
3. r[std-fs.file.set-len-range] A length the provider cannot represent returns an error without changing the file.
4. r[std-fs.file.sync-all] `File.sync_all!() -> Result[void, IoError]` synchronizes file data and metadata with its storage device.
5. r[std-fs.file.sync-data] `File.sync_data!() -> Result[void, IoError]` synchronizes file data and metadata needed to read it, permitting other metadata to remain buffered.
6. r[std-fs.file.control-access] Length and synchronization methods return an error on a handle not opened for writing, and `Closed` after disposal.
7. r[std-fs.memory.file-control] MemoryFs synchronizes without host I/O and changes length on the open inode, preserving independent value snapshots.
8. r[std-fs.memory.file-control-time] A MemoryFs length change clears its scripted modification time, as a write does.

> **Why.** These are Rust's `File` length and synchronization methods;
> `flush!` alone does not request durable storage.


## Seeking And Handle Metadata

`File` implements `Seek`; aliases share one logical byte position.
Metadata describes the opened file even when its original path changes.

```hd complete
use std.fs.File

fn size!(file: &dyn File) -> u64:
    file.metadata!().unwrap().size
```

1. r[std-fs.file.seek] `File` implements `std.io.Seek`, including `seek!`, `rewind!`, and `stream_position!`.
2. r[std-fs.file.seek-position] Successful seeks can position past the end without changing length; a later read at or past the end returns no bytes.
3. r[std-fs.file.seek-errors] An invalid negative or unrepresentable position returns an error; a closed handle returns `Closed`.
4. r[std-fs.file.metadata] `File.metadata!(&self) -> Result[Entry, IoError]` reads the open handle's metadata without changing its position.
5. r[std-fs.file.metadata-name] Handle metadata retains the original open path and name, even after rename or unlink.
6. r[std-fs.file.metadata-handle] Size, times, kind, permissions, and identity describe the opened file, rather than a replacement at the original path.
7. r[std-fs.file.metadata-closed] Metadata on a disposed handle returns `Closed`, including through another alias.
8. r[std-fs.file.seek-regular] Seeking succeeds only on `EntryKind.File`; other entry kinds return an `IoError` naming their kind when a seek is called.

> **Why.** This is Rust's handle metadata and seeking, with one `Entry`
> type shared by path and handle queries. Node uses positioned I/O for
> its logical cursor because its filesystem API does not expose `lseek`.


## Selecting File Times

`FileTimes` changes selected timestamps and preserves every unset field.

```text type-fragment
pub struct FileTimes:
    pass

impl FileTimes:
    pub fn new() -> FileTimes
    pub fn set_accessed(self, time: Timestamp) -> FileTimes
    pub fn set_modified(self, time: Timestamp) -> FileTimes
```

1. r[std-fs.file-times.decl] `FileTimes::new()` returns a value with no timestamp selected; its setters return values selecting the supplied `Timestamp`.
2. r[std-fs.file-times.set] `File.set_times!(times: FileTimes) -> Result[void, IoError]` changes each selected file time without moving its position.
3. r[std-fs.file-times.unset] Each unset field preserves its observable timestamp; an empty `FileTimes` changes nothing.
4. r[std-fs.file-times.modified] `File.set_modified!(time: Timestamp)` delegates to `set_times!` with only modification time selected.
5. r[std-fs.file-times.access] Setting file times requires a writable handle; a disposed handle returns `Closed`.
6. r[std-fs.file-times.precision] Timestamp conversion preserves signed whole milliseconds when the host and filesystem can represent them.
7. r[std-fs.file-times.range] A timestamp the host cannot represent returns an `IoError` before the adapter changes any selected field.
8. r[std-fs.memory.file-times] MemoryFs applies supplied timestamps to the open inode without a `Clock`, preserving independent snapshots.


## Read-Only Metadata Mutation

```hd complete
use std.fs.{FsWrite, set_readonly}
use std.path.Path

fn protect!(path: Path) -> void $ FsWrite:
    set_readonly!(path, true).unwrap()
```

1. r[std-fs.write.set-readonly] `set_readonly!(path: Path, readonly: bool) -> Result[void, FsError]` delegates to the covering `FsWrite`, requiring no `FsRead` provider.
2. r[std-fs.write.set-readonly-mode] Setting read-only clears every Unix write bit; clearing it sets every write bit, preserving other permission bits and using Windows' read-only attribute.
3. r[std-fs.write.set-readonly-provider] Hosts read and change permission metadata in one host call; MemoryFs records the resulting permission bits.

## Temporary Files

```hd complete
use std.fs.{FsWrite, temp_file}
use std.io.Write

fn stage!(bytes: List[u8]) -> void $ FsWrite:
    using! scratch = temp_file!("sort").unwrap()
    scratch.file.write!(bytes).unwrap()
```

1. r[std-fs.temp-file.decl] `temp_file!(prefix: string) -> Result[TempFile, FsError]` creates a fresh named read/write file using the covering `FsWrite` provider's temporary storage.
2. r[std-fs.temp-file.cleanup] `TempFile` exposes `path: Path` and `file: *mut dyn File`, implementing `AsyncDisposable` to close the file before removing its temporary storage.
3. r[std-fs.temp-file.aliases] Copies share cleanup state; disposal closes aliases of the original file and repeated disposal does nothing.
4. r[std-fs.temp-file.provider] Cleanup uses the creating provider even when disposal occurs under a different provider scope.
5. r[std-fs.temp-file.original] Editing the public path or file fields cannot redirect cleanup away from the original acquired resources.
6. r[std-fs.temp-file.errors] Constructor failure cleans acquired storage; cleanup also runs when a guarded body exits with an error.

> **Why.** The guard reuses `TempDir` storage and existing open-file
> ownership. It adds no temporary-file host primitive or persistence API.

## File Resource Identity

```hd complete
use std.fs.File

fn identity(file: &dyn File) -> u64?:
    file.host_handle()  # May be .None
```

1. r[std-fs.file.host-handle] `File` provides `host_handle(&self) -> u64?`, defaulting to `.None`; generated host wrappers return an opaque resource id, not an OS descriptor.

See also: [Existing Standard Streams](process.md#existing-standard-streams).
