# Module `std.path_posix_internal`

Pure POSIX path operations, independent of the host's path dialect.

std.path_posix_internal.is_absolute  pub fn is_absolute(path: Path) -> bool  Tells whether the path starts at the root of the file system instead of at the working directory.
std.path_posix_internal.join  pub fn join(path: Path, part: string) -> Path  Returns `path` with `part` appended after a separator.
std.path_posix_internal.parent  pub fn parent(path: Path) -> Path?  Returns the path without its last component, or `.None` when there is nothing above it.
std.path_posix_internal.file_name  pub fn file_name(path: Path) -> string?  Returns the last component, or `.None` when the path ends in `..` or has no name, like the root.
std.path_posix_internal.extension  pub fn extension(path: Path) -> string?  Returns the text after the last dot of the file name, or `.None` when the name has no dot or only a leading one.
std.path_posix_internal.file_stem  pub fn file_stem(path: Path) -> string?  Returns the file name without its extension, or `.None` when the path has no file name.
std.path_posix_internal.with_extension  pub fn with_extension(path: Path, value: string) -> Path  Returns the path with the extension of its file name replaced by `value`, or removed when `value` is empty.
std.path_posix_internal.normalize  pub fn normalize(path: Path) -> Path  Tidies the path by removing `.` components, repeated separators and any `..` that follows a name.
std.path_posix_internal.strip_prefix  pub fn strip_prefix(path: Path, base: Path) -> Path?  Removes `base` from the front of the path and returns the rest, or `.None` when `base` is not a prefix.
std.path_posix_internal.relative_to  pub fn relative_to(path: Path, base: Path) -> Path?  Returns the path that leads from the directory `base` to `path`, using `..` where it must climb, or `.None` when no such path exists.
std.path_posix_internal.absolute_at  pub fn absolute_at(path: Path, base: Path) -> Path
