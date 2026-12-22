# Module `std.path.windows`

Paths written in the Windows style, on any machine.

std.path.windows.MAIN_SEPARATOR  pub let MAIN_SEPARATOR: char  The preferred separator of Windows paths, a backslash.
std.path.windows.is_separator  pub fn is_separator(value: char) -> bool  Tells whether `value` separates components in a Windows path, which both `\` and `/` do.
std.path.windows.components  pub fn components(path: Path) -> Components  Returns the pieces of a Windows path one at a time, as `Component` values.
std.path.windows.ancestors  pub fn ancestors(path: Path) -> Ancestors  Returns the Windows path itself, then its parent, and so on up to the drive root.
std.path.windows.starts_with  pub fn starts_with(path: Path, base: Path) -> bool  Tells whether `base` is the first whole components of the Windows path.
std.path.windows.ends_with  pub fn ends_with(path: Path, suffix: Path) -> bool  Tells whether `suffix` is the last whole components of the Windows path.
std.path.windows.matches  pub fn matches(path: Path, pattern: string) -> Result[bool, GlobError]  Tells whether the whole Windows path fits the glob `pattern`, by comparing text only.
std.path.windows.file_prefix  pub fn file_prefix(path: Path) -> string?  Returns the file name of a Windows path up to its first dot, or `.None` without a file name.
std.path.windows.with_file_name  pub fn with_file_name(path: Path, name: string) -> Path  Returns the Windows path with its last component replaced by `name`.
std.path.windows.add_extension  pub fn add_extension(path: Path, extension: string) -> Path  Returns the Windows path with `extension` added after the whole file name, keeping any extension already there.
std.path.windows.is_absolute  pub fn is_absolute(path: Path) -> bool  Tells whether the path starts at the root of the file system instead of at the working directory.
std.path.windows.join  pub fn join(path: Path, part: string) -> Path  Returns `path` with `part` appended after a separator.
std.path.windows.parent  pub fn parent(path: Path) -> Path?  Returns the path without its last component, or `.None` when there is nothing above it.
std.path.windows.file_name  pub fn file_name(path: Path) -> string?  Returns the last component, or `.None` when the path ends in `..` or has no name, like the root.
std.path.windows.extension  pub fn extension(path: Path) -> string?  Returns the text after the last dot of the file name, or `.None` when the name has no dot or only a leading one.
std.path.windows.file_stem  pub fn file_stem(path: Path) -> string?  Returns the file name without its extension, or `.None` when the path has no file name.
std.path.windows.with_extension  pub fn with_extension(path: Path, value: string) -> Path  Returns the path with the extension of its file name replaced by `value`, or removed when `value` is empty.
std.path.windows.normalize  pub fn normalize(path: Path) -> Path  Tidies the path by removing `.` components, repeated separators and any `..` that follows a name.
std.path.windows.strip_prefix  pub fn strip_prefix(path: Path, base: Path) -> Path?  Removes `base` from the front of the path and returns the rest, or `.None` when `base` is not a prefix.
std.path.windows.relative_to  pub fn relative_to(path: Path, base: Path) -> Path?  Returns the path that leads from the directory `base` to `path`, using `..` where it must climb, or `.None` when no such path exists.
