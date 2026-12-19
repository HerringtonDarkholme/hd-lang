# Module `std.path_windows_internal`

The Windows path prefix and component parser behind `std.path`.

<a id="Prefix"></a>
## `Prefix`

```hd
pub struct Prefix:
    pub end: usize = 0
    pub rooted: bool = false
    pub verbatim: bool = false
    pub disk: bool = false
```

<a id="separator"></a>
## `separator`

```hd
pub fn separator(byte: u8, verbatim: bool = false) -> bool
```

<a id="prefix"></a>
## `prefix`

```hd
pub fn prefix(text: string) -> Prefix
```

<a id="ranges"></a>
## `ranges`

```hd
pub fn ranges(text: string, head: Prefix) -> List[(usize, usize)]
```

<a id="parts"></a>
## `parts`

```hd
pub fn parts(text: string, head: Prefix) -> List[string]
```

<a id="prefix_key"></a>
## `prefix_key`

```hd
pub fn prefix_key(text: string, head: Prefix) -> string
```

<a id="is_absolute"></a>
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

<a id="join"></a>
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

<a id="parent"></a>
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

<a id="file_name"></a>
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

<a id="extension"></a>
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

<a id="file_stem"></a>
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

<a id="with_extension"></a>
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

<a id="normalize"></a>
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

<a id="strip_prefix"></a>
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

<a id="relative_to"></a>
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

