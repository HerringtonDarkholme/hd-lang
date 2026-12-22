# Module `std.path.posix`

Paths written in the POSIX style, on any machine.

Use `std.path.posix` when the paths belong to Linux or macOS even if the
program runs elsewhere: parsing a Unix path from a log or a config file, or
building a path for a remote host. It offers the same operations as the
methods of `std.path.Path`, as functions that take the path first, and always applies
the POSIX rules: `/` separates components and only a leading `/` makes a
path absolute. For paths of the machine the program runs on, use `std.path.Path` and
its methods.

Most code needs `Path.join`, `Path.parent` and `Path.extension`, which
behave as in `std.path` but always with `/` rules.

## Examples

```hd
use std.path.Path
use std.path.posix

remote := Path("/var/log/app/../app/today.log")
assert_equal(posix.normalize(remote), Path("/var/log/app/today.log"))
assert_equal(posix.file_name(remote), .Some("today.log"))
assert_equal(posix.relative_to(Path("/var/log/app/today.log"), Path("/var/log")), .Some(Path("app/today.log")))
```

## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Tells whether `value` separates components in a POSIX path, which only `/`
does.

### Examples

```hd
use std.path.posix

assert(posix.is_separator('/'))
assert(!posix.is_separator('\\'))
```

## `components`

```hd
pub fn components(path: Path) -> Components
```

Returns the pieces of a POSIX path one at a time, as `Component` values.

A leading `/` is `RootDir`, `..` is `ParentDir`, and names are
`Normal(text)`. A backslash is an ordinary character here.

### Examples

```hd
use std.path.{Component, Path}
use std.path.posix

parts := posix.components(Path("/a/b")).collect::[List[Component]]()
assert_equal(parts, [.RootDir, .Normal("a"), .Normal("b")])
```

## `ancestors`

```hd
pub fn ancestors(path: Path) -> Ancestors
```

Returns the POSIX path itself, then its parent, and so on up to the root or
the start of a relative path.

### Examples

```hd
use std.path.Path
use std.path.posix

found := posix.ancestors(Path("/a/b")).map(fn(path): "$path").collect::[List[string]]()
assert_equal(found, ["/a/b", "/a", "/"])
```

## `starts_with`

```hd
pub fn starts_with(path: Path, base: Path) -> bool
```

Tells whether `base` is the first whole components of the POSIX path.

### Examples

```hd
use std.path.Path
use std.path.posix

assert(posix.starts_with(Path("/srv/app/log"), Path("/srv/app")))
assert(!posix.starts_with(Path("/srv/app2"), Path("/srv/app")))
```

## `ends_with`

```hd
pub fn ends_with(path: Path, suffix: Path) -> bool
```

Tells whether `suffix` is the last whole components of the POSIX path.

### Examples

```hd
use std.path.Path
use std.path.posix

assert(posix.ends_with(Path("src/util/io.hd"), Path("util/io.hd")))
assert(!posix.ends_with(Path("src/util/io.hd"), Path("o.hd")))
```

## `matches`

```hd
pub fn matches(path: Path, pattern: string) -> Result[bool, GlobError]
```

Tells whether the whole POSIX path fits the glob `pattern`, by comparing
text only.

The pattern syntax is the one `Path.matches` documents.

### Errors

A malformed pattern is `.Err(GlobError)`.

### Examples

```hd
use std.path.Path
use std.path.posix

assert_equal(posix.matches(Path("src/a/b.hd"), "src/**/*.hd"), .Ok(true))
```

## `file_prefix`

```hd
pub fn file_prefix(path: Path) -> string?
```

Returns the file name of a POSIX path up to its first dot, or `.None`
without a file name.

### Examples

```hd
use std.path.Path
use std.path.posix

assert_equal(posix.file_prefix(Path("dist/archive.tar.gz")), .Some("archive"))
```

## `with_file_name`

```hd
pub fn with_file_name(path: Path, name: string) -> Path
```

Returns the POSIX path with its last component replaced by `name`.

### Examples

```hd
use std.path.Path
use std.path.posix

assert_equal(posix.with_file_name(Path("logs/today.txt"), "old.txt"), Path("logs/old.txt"))
```

## `add_extension`

```hd
pub fn add_extension(path: Path, extension: string) -> Path
```

Returns the POSIX path with `extension` added after the whole file name,
keeping any extension already there.

### Examples

```hd
use std.path.Path
use std.path.posix

assert_equal(posix.add_extension(Path("a.tar"), "gz"), Path("a.tar.gz"))
```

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

## `MAIN_SEPARATOR`

```hd
pub let MAIN_SEPARATOR: char
```

The separator of POSIX paths, `/`.
