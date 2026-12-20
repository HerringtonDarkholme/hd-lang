# Module `std.path_posix_internal`

Pure POSIX path operations, independent of the host's path dialect.

<a id="is_absolute"></a>
## `is_absolute`

```hd
pub fn is_absolute(path: Path) -> bool
```

Tells whether the path starts at the root of the file system instead of at
the working directory.

Only a leading `/` makes a POSIX path absolute.

### Examples

```hd
use std.path.Path
use std.path.posix

assert(posix.is_absolute(Path("/etc/hosts")))
assert(!posix.is_absolute(Path("etc/hosts")))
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
use std.path.posix

assert_equal(posix.join(Path("/srv"), "app"), Path("/srv/app"))
assert_equal(posix.join(Path("/srv"), "/etc"), Path("/etc"))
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
use std.path.posix

assert_equal(posix.parent(Path("/srv/app/a.log")), .Some(Path("/srv/app")))
assert_equal(posix.parent(Path("/")), .None)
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
use std.path.posix

assert_equal(posix.file_name(Path("/srv/report.csv")), .Some("report.csv"))
assert_equal(posix.file_name(Path("..")), .None)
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
use std.path.posix

assert_equal(posix.extension(Path("a.tar.gz")), .Some("gz"))
assert_equal(posix.extension(Path(".bashrc")), .None)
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
use std.path.posix

assert_equal(posix.file_stem(Path("data/report.csv")), .Some("report"))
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
use std.path.posix

assert_equal(posix.with_extension(Path("notes/a.md"), "html"), Path("notes/a.html"))
assert_equal(posix.with_extension(Path("notes/a.md"), ""), Path("notes/a"))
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
use std.path.posix

assert_equal(posix.normalize(Path("a/./b/../c")), Path("a/c"))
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
use std.path.posix

assert_equal(posix.strip_prefix(Path("/srv/app/a.log"), Path("/srv/app")), .Some(Path("a.log")))
assert_equal(posix.strip_prefix(Path("/srv/x"), Path("/srv/app")), .None)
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
use std.path.posix

assert_equal(posix.relative_to(Path("/srv/app/a"), Path("/srv/app/b")), .Some(Path("../a")))
```

<a id="absolute_at"></a>
## `absolute_at`

```hd
pub fn absolute_at(path: Path, base: Path) -> Path
```

