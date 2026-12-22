# Module `std.path.windows`

Paths written in the Windows style, on any machine.

Use `std.path.windows` when the paths belong to Windows even if the program
runs elsewhere: reading a Windows path from a log, a project file or a
network message, or building one for a Windows host. It offers the same
operations as the methods of `std.path.Path`, as functions that take the path first,
and always applies the Windows rules: both `\` and `/` separate components,
a drive such as `C:` or a share such as `\\server\share` starts the path,
and a path is absolute only with a drive and a root. For paths of the
machine the program runs on, use `std.path.Path` and its methods.

Most code needs `Path.join`, `Path.parent` and `Path.extension`, which
behave as in `std.path` but always with Windows rules.

## Examples

```hd
use std.path.Path
use std.path.windows

file := Path("C:\\Users\\ada\\docs\\..\\notes.txt")
assert_equal(windows.normalize(file), Path("C:\\Users\\ada\\notes.txt"))
assert_equal(windows.file_stem(file), .Some("notes"))
assert(windows.is_absolute(file))
assert(!windows.is_absolute(Path("C:notes.txt")))
```

## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Tells whether `value` separates components in a Windows path, which both `\`
and `/` do.

### Examples

```hd
use std.path.windows

assert(windows.is_separator('\\'))
assert(windows.is_separator('/'))
assert(!windows.is_separator('a'))
```

## `components`

```hd
pub fn components(path: Path) -> Components
```

Returns the pieces of a Windows path one at a time, as `Component` values.

A drive or share comes first as `Prefix(text)`, then `RootDir` for the
leading separator, then the names.

### Examples

```hd
use std.path.{Component, Path}
use std.path.windows

parts := windows.components(Path("C:\\data\\a.txt")).collect::[List[Component]]()
assert_equal(parts, [.Prefix("C:"), .RootDir, .Normal("data"), .Normal("a.txt")])
```

## `ancestors`

```hd
pub fn ancestors(path: Path) -> Ancestors
```

Returns the Windows path itself, then its parent, and so on up to the drive
root.

### Examples

```hd
use std.path.Path
use std.path.windows

found := windows.ancestors(Path("C:\\a\\b")).map(fn(path): "$path").collect::[List[string]]()
assert_equal(found, ["C:\\a\\b", "C:\\a", "C:\\"])
```

## `starts_with`

```hd
pub fn starts_with(path: Path, base: Path) -> bool
```

Tells whether `base` is the first whole components of the Windows path.

Drive letters are compared without regard to case.

### Examples

```hd
use std.path.Path
use std.path.windows

assert(windows.starts_with(Path("C:\\srv\\app\\log"), Path("c:\\srv\\app")))
assert(!windows.starts_with(Path("C:\\srv\\app2"), Path("C:\\srv\\app")))
```

## `ends_with`

```hd
pub fn ends_with(path: Path, suffix: Path) -> bool
```

Tells whether `suffix` is the last whole components of the Windows path.

### Examples

```hd
use std.path.Path
use std.path.windows

assert(windows.ends_with(Path("C:\\src\\util\\io.hd"), Path("util\\io.hd")))
```

## `matches`

```hd
pub fn matches(path: Path, pattern: string) -> Result[bool, GlobError]
```

Tells whether the whole Windows path fits the glob `pattern`, by comparing
text only.

The pattern syntax is the one `Path.matches` documents.

### Errors

A malformed pattern is `.Err(GlobError)`.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.matches(Path("src\\a\\b.hd"), "src/**/*.hd"), .Ok(true))
```

## `file_prefix`

```hd
pub fn file_prefix(path: Path) -> string?
```

Returns the file name of a Windows path up to its first dot, or `.None`
without a file name.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.file_prefix(Path("C:\\dist\\archive.tar.gz")), .Some("archive"))
```

## `with_file_name`

```hd
pub fn with_file_name(path: Path, name: string) -> Path
```

Returns the Windows path with its last component replaced by `name`.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.with_file_name(Path("C:\\logs\\today.txt"), "old.txt"), Path("C:\\logs\\old.txt"))
```

## `add_extension`

```hd
pub fn add_extension(path: Path, extension: string) -> Path
```

Returns the Windows path with `extension` added after the whole file name,
keeping any extension already there.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.add_extension(Path("C:\\a.tar"), "gz"), Path("C:\\a.tar.gz"))
```

## `is_absolute`

```hd
pub fn is_absolute(path: Path) -> bool
```

Tells whether the path starts at the root of the file system instead of at
the working directory.

A Windows path needs a drive or share and a root, so `C:\\a` is absolute and
`C:a` is not.

### Examples

```hd
use std.path.Path
use std.path.windows

assert(windows.is_absolute(Path("C:\\Users")))
assert(!windows.is_absolute(Path("C:Users")))
```

## `join`

```hd
pub fn join(path: Path, part: string) -> Path
```

Returns `path` with `part` appended after a separator.

Use it instead of gluing strings together. If `part` is itself absolute, it
replaces the whole path. Nothing is checked on disk.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.join(Path("C:\\srv"), "app"), Path("C:\\srv\\app"))
```

## `parent`

```hd
pub fn parent(path: Path) -> Path?
```

Returns the path without its last component, or `.None` when there is
nothing above it.

The root has no parent. A single relative name has the parent `""`.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.parent(Path("C:\\srv\\a.log")), .Some(Path("C:\\srv")))
```

## `file_name`

```hd
pub fn file_name(path: Path) -> string?
```

Returns the last component, or `.None` when the path ends in `..` or has no
name, like the root.

A trailing separator is ignored.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.file_name(Path("C:\\srv\\report.csv")), .Some("report.csv"))
```

## `extension`

```hd
pub fn extension(path: Path) -> string?
```

Returns the text after the last dot of the file name, or `.None` when the
name has no dot or only a leading one.

The result has no dot, and only the last extension counts.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.extension(Path("C:\\a.tar.gz")), .Some("gz"))
```

## `file_stem`

```hd
pub fn file_stem(path: Path) -> string?
```

Returns the file name without its extension, or `.None` when the path has no
file name.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.file_stem(Path("C:\\data\\report.csv")), .Some("report"))
```

## `with_extension`

```hd
pub fn with_extension(path: Path, value: string) -> Path
```

Returns the path with the extension of its file name replaced by `value`, or
removed when `value` is empty.

Give the extension without a dot. A path with no file name is returned
unchanged.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.with_extension(Path("C:\\a.md"), "html"), Path("C:\\a.html"))
```

## `normalize`

```hd
pub fn normalize(path: Path) -> Path
```

Tidies the path by removing `.` components, repeated separators and any `..`
that follows a name.

It works on the text only and does not check the disk. Leading `..`
components of a relative path stay.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.normalize(Path("C:\\a\\.\\b\\..\\c")), Path("C:\\a\\c"))
```

## `strip_prefix`

```hd
pub fn strip_prefix(path: Path, base: Path) -> Path?
```

Removes `base` from the front of the path and returns the rest, or `.None`
when `base` is not a prefix.

It compares whole components.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.strip_prefix(Path("C:\\srv\\a.log"), Path("C:\\srv")), .Some(Path("a.log")))
```

## `relative_to`

```hd
pub fn relative_to(path: Path, base: Path) -> Path?
```

Returns the path that leads from the directory `base` to `path`, using `..`
where it must climb, or `.None` when no such path exists.

It works on the text only. Paths with different roots give `.None`.

### Examples

```hd
use std.path.Path
use std.path.windows

assert_equal(windows.relative_to(Path("C:\\srv\\a"), Path("C:\\srv\\b")), .Some(Path("..\\a")))
```

## `MAIN_SEPARATOR`

```hd
pub let MAIN_SEPARATOR: char
```

The preferred separator of Windows paths, a backslash. Windows also accepts `/`.
