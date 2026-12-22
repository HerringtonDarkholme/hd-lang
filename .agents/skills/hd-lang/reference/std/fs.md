# Module `std.fs`

Read and write files and directories.

std.fs.FsError  pub enum FsError  The ways a file system call fails.
std.fs.EntryKind  pub enum EntryKind  What kind of thing an `std.fs.Entry` is: a regular `std.fs.File`, a `Directory`, a `Symlink`, or a special file such as a `Fifo` or `Socket`.
std.fs.FileId  pub struct FileId  An opaque file identity that two entries share when they are the same file, such as hard links to one file.
std.fs.Entry  pub struct Entry  What the file system knows about one path: its kind, size, name and, when the provider reports them, times and permissions.
std.fs.FsRead  pub trait FsRead  The capability to read the file system.
std.fs.FileTimes  pub struct FileTimes  A set of timestamps to change on a file; any time you leave unset stays as it is.
std.fs.File  pub trait File < Read & ReadAt & Write & Seek & AsyncDisposable  An open file that you read, write and seek in pieces.
std.fs.open  pub fn open!(path: Path) -> Result[*mut dyn File, FsError] $ FsRead  Opens the file at `path` for reading and returns a `std.fs.File` you read in pieces.
std.fs.OpenOptions  pub struct OpenOptions  A description of how to open a file: for reading, writing or appending, and whether to create or empty it.
std.fs.FsWrite  pub trait FsWrite  The capability to change the file system: write, create, copy, move and remove files and directories.
std.fs.FileWriter  pub trait FileWriter < Write & AsyncDisposable  A file opened by `std.fs.create` for writing in chunks.
std.fs.create  pub fn create!(path: Path) -> Result[*mut dyn FileWriter, FsError] $ FsWrite  Creates the file at `path`, or empties it if it exists, and opens it for writing in chunks.
std.fs.TempDir  pub struct TempDir  A fresh temporary directory that is removed, with everything in it, when its `using!` scope ends.
std.fs.temp_dir  pub fn temp_dir!(prefix: string) -> Result[TempDir, FsError] $ FsWrite  Creates a new empty directory in the system's temporary location and returns a `std.fs.TempDir` that removes it when closed.
std.fs.TempFile  pub struct TempFile  A temporary file, open for reading and writing, that is closed and removed when its `using!` scope ends.
std.fs.temp_file  pub fn temp_file!(prefix: string) -> Result[TempFile, FsError] $ FsWrite  Creates a new empty temporary file, open for reading and writing, and returns it as a `std.fs.TempFile`.
std.fs.remove_dir_all  pub fn remove_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite  Removes the directory at `path` and everything inside it.
std.fs.read_text  pub fn read_text!(path: Path) -> Result[string, FsError] $ FsRead  Reads the whole file at `path` as text.
std.fs.write_text  pub fn write_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite  Writes `text` to the file at `path`, creating the file or replacing all of its content.
std.fs.copy  pub fn copy!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite  Copies the file at `from` to `to`, replacing any file already at `to`.
std.fs.CopyTreeError  pub enum CopyTreeError  Why `std.fs.copy_dir_all` failed: a file system error, or a destination inside the tree being copied.
std.fs.copy_dir_all  pub fn copy_dir_all!(from: Path, to: Path) -> Result[void, CopyTreeError] $ FsRead + FsWrite  Copies the directory tree at `from` to a new directory `to`, keeping symlinks as symlinks.
std.fs.read_bytes  pub fn read_bytes!(path: Path) -> Result[List[u8], FsError] $ FsRead  Reads the whole file at `path` as bytes.
std.fs.list_dir  pub fn list_dir!(path: Path) -> Result[List[Entry], FsError] $ FsRead  Lists the entries directly inside the directory at `path`.
std.fs.stat  pub fn stat!(path: Path) -> Result[Entry?, FsError] $ FsRead  Looks up `path`, following symlinks, and returns its `std.fs.Entry`, or `.None` when nothing is there.
std.fs.lstat  pub fn lstat!(path: Path) -> Result[Entry?, FsError] $ FsRead  Looks up `path` without following a final symlink, and returns its `std.fs.Entry`, or `.None` when nothing is there.
std.fs.read_link  pub fn read_link!(path: Path) -> Result[Path?, FsError] $ FsRead  Returns the path the symlink at `path` points to, or `.None` when `path` is not a symlink.
std.fs.write_bytes  pub fn write_bytes!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite  Writes `bytes` to the file at `path`, creating the file or replacing all of its content.
std.fs.append_text  pub fn append_text!(path: Path, text: string) -> Result[void, FsError] $ FsWrite  Adds `text` to the end of the file at `path`, creating the file when it does not exist.
std.fs.create_dir_all  pub fn create_dir_all!(path: Path) -> Result[void, FsError] $ FsWrite  Creates the directory at `path` and any missing directories above it.
std.fs.create_dir  pub fn create_dir!(path: Path) -> Result[void, FsError] $ FsWrite  Creates one directory; its parent must exist and `path` must not.
std.fs.remove_file  pub fn remove_file!(path: Path) -> Result[void, FsError] $ FsWrite  Deletes the file or symlink at `path`; it refuses to delete a directory.
std.fs.remove_dir  pub fn remove_dir!(path: Path) -> Result[void, FsError] $ FsWrite  Deletes the directory at `path` only if it is empty.
std.fs.remove  pub fn remove!(path: Path) -> Result[void, FsError] $ FsWrite  Deletes the file or the empty directory at `path`, whichever is there.
std.fs.rename  pub fn rename!(from: Path, to: Path) -> Result[void, FsError] $ FsWrite  Moves the file or directory at `from` to `to`.
std.fs.write_atomic  pub fn write_atomic!(path: Path, bytes: List[u8]) -> Result[void, FsError] $ FsWrite  Replaces the file at `path` with `bytes` so a reader sees either the whole old file or the whole new one.
std.fs.symlink  pub fn symlink!(target: Path, link: Path) -> Result[void, FsError] $ FsWrite  Creates a symbolic link at `link` that points to `target`.
std.fs.hard_link  pub fn hard_link!(original: Path, link: Path) -> Result[void, FsError] $ FsWrite  Adds a second name, `link`, for the existing file `original`; both names are the same file.
std.fs.set_readonly  pub fn set_readonly!(path: Path, readonly: bool) -> Result[void, FsError] $ FsWrite  Marks the entry at `path` read-only, or writable again, and keeps its other permission bits.
std.fs.set_permissions  pub fn set_permissions!(path: Path, mode: u32) -> Result[void, FsError] $ FsWrite  Sets the permission bits of the entry at `path`, as `chmod` does, following symlinks.
std.fs.canonicalize  pub fn canonicalize!(path: Path) -> Result[Path, FsError] $ FsRead  Returns the absolute path of `path` with every symlink, `.` and `..` resolved, as `realpath` does.
std.fs.walk  pub fn walk!(root: Path) -> Result[List[Entry], FsError] $ FsRead  Lists every entry below `root`, at any depth, in a stable order.
std.fs.glob  pub fn glob!(pattern: string) -> Result[List[Path], FsError] $ FsRead  Finds the paths that match `pattern`, in path order.
std.fs.MemoryFs  pub struct MemoryFs  A file system kept in memory, for tests.
