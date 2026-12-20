# Module `std.path`

Work with file system paths as values: join, split, compare and tidy them
without touching the disk.

Use `std.path` when a program builds a path from pieces, picks out the file
name or extension, or turns an absolute path into a relative one. A [`Path`]
is plain text with these operations on it, so none of them check that the
file exists. To read, write or list the file itself, pass the [`Path`] to
`std.fs`. The operations follow the rules of the system the program runs on:
`/` on Linux and macOS, `\` and drive letters on Windows. To handle one
system's paths on any machine, use `std.path.posix` or `std.path.windows`.

Most programs build a path with [`Path.join`] and take it apart with
[`Path.parent`], [`Path.file_name`] and [`Path.extension`]. Use `std.path.posix`
or `std.path.windows` to handle the other system's paths.

## Examples

```hd
use std.path.Path

fn backup_name(file: Path, dir: Path) -> Path:
    name := file.file_stem().unwrap_or("file")
    dir.join("${name}.bak")

assert_equal(backup_name(Path("data/report.csv"), Path("backups")), Path("backups/report.bak"))
assert_equal(Path("data/report.csv").extension(), .Some("csv"))
assert_equal(Path("data/./raw/../report.csv").normalize(), Path("data/report.csv"))
assert_equal(Path("/srv/app/logs/a.log").relative_to(Path("/srv/app")), .Some(Path("logs/a.log")))
```

<a id="Dialect"></a>
## `Dialect`

```hd
pub enum Dialect:
    Posix
    Windows
```

Names a path style, `Posix` or `Windows`, for providers that must not depend
on the machine they run on.

Pass it to `MemoryFs::with_dialect` to test code against Windows paths on
any machine. Plain [`Path`] operations always use the host's own style.

### Examples

```hd
use std.fs.MemoryFs
use std.path.Dialect

fs := MemoryFs::with_dialect(Dialect.Windows)
```

<a id="Path"></a>
## `Path`

```hd
pub type Path(string)
```

A file system path.

A `Path` holds its text exactly as written, with no checks, so it can name a
file that does not exist. Make one with `Path("text")`, and get the text
back with `string(path)` or in a string with `"$path"`. Its methods work on
the text only and never touch the disk; use `std.fs` to read or change the
file. They follow the running system's rules, so use `std.path.posix` or
`std.path.windows` to handle the other style.

### Examples

```hd
use std.path.Path

config := Path("/etc/app").join("config.toml")
assert_equal(config, Path("/etc/app/config.toml"))
assert_equal("$config", "/etc/app/config.toml")
assert_equal(config.file_name(), .Some("config.toml"))
```

`impl Path`

<h3 id="Path.components"><code>pub fn components(&amp;self) -&gt; Components</code></h3>

Returns the pieces of the path one at a time, as [`Component`] values,
from the front or, by reversing, from the back.

Use it to walk a path piece by piece, for example to check each
directory name. A leading `/` is a `RootDir`, `..` is a `ParentDir`, and
every ordinary name is `Normal(text)`. Repeated separators and a `.` in
the middle are skipped.

#### Examples

```hd
use std.path.{Component, Path}

parts := Path("/usr/./local//bin").components().collect::[List[Component]]()
assert_equal(parts, [.RootDir, .Normal("usr"), .Normal("local"), .Normal("bin")])
```

<h3 id="Path.ancestors"><code>pub fn ancestors(&amp;self) -&gt; Ancestors</code></h3>

Returns the path itself, then its parent, then that parent's parent, and
so on up to the root or the start of a relative path.

Use it to search upward, for example for the nearest directory that
holds a project file.

#### Examples

```hd
use std.path.Path

found := Path("/a/b/c").ancestors().map(fn(path): "$path").collect::[List[string]]()
assert_equal(found, ["/a/b/c", "/a/b", "/a", "/"])
```

<h3 id="Path.starts_with"><code>pub fn starts_with(&amp;self, base: Path) -&gt; bool</code></h3>

Tells whether `base` is the first whole components of the path.

It compares components, not characters, so `/srv/app2` does not start
with `/srv/app`. Use it to check that a path is inside a directory; to
also get the remainder, use [`Path.strip_prefix`].

#### Examples

```hd
use std.path.Path

assert(Path("/srv/app/log").starts_with(Path("/srv/app")))
assert(!Path("/srv/app2/log").starts_with(Path("/srv/app")))
```

<h3 id="Path.ends_with"><code>pub fn ends_with(&amp;self, suffix: Path) -&gt; bool</code></h3>

Tells whether `suffix` is the last whole components of the path.

It compares components, not characters, so `a/bc` does not end with `c`.
To test an extension, use [`Path.extension`].

#### Examples

```hd
use std.path.Path

assert(Path("src/util/io.hd").ends_with(Path("util/io.hd")))
assert(!Path("src/util/io.hd").ends_with(Path("o.hd")))
```

<h3 id="Path.matches"><code>pub fn matches(&amp;self, pattern: string) -&gt; Result[bool, GlobError]</code></h3>

Tells whether the whole path fits the glob `pattern`, by comparing text
only.

In a pattern, `*` matches any run of characters inside one name, `?`
matches one character, `[abc]` matches one of a set, and `**` matches
any number of directories. Use it to filter paths you already have; to
find files on disk, use `std.fs.glob`.

#### Errors

A malformed pattern is `.Err(GlobError)`, which says where in the
pattern it went wrong.

#### Examples

```hd
use std.path.Path

assert_equal(Path("src/a/b.hd").matches("src/**/*.hd"), .Ok(true))
assert_equal(Path("src/a/b.txt").matches("src/**/*.hd"), .Ok(false))
assert(Path("a").matches("x/[a").is_err())
```

<h3 id="Path.file_prefix"><code>pub fn file_prefix(&amp;self) -&gt; string?</code></h3>

Returns the file name up to its first dot, or `.None` when the path has
no file name.

It differs from [`Path.file_stem`] for names with several dots: the prefix of
`archive.tar.gz` is `archive`, its stem is `archive.tar`. A leading dot
does not count, so the prefix of `.bashrc` is `.bashrc`.

#### Examples

```hd
use std.path.Path

assert_equal(Path("dist/archive.tar.gz").file_prefix(), .Some("archive"))
assert_equal(Path("dist/archive.tar.gz").file_stem(), .Some("archive.tar"))
assert_equal(Path("/").file_prefix(), .None)
```

<h3 id="Path.with_file_name"><code>pub fn with_file_name(&amp;self, name: string) -&gt; Path</code></h3>

Returns the path with its last component replaced by `name`.

Use it to name a sibling file. A path without a file name gets `name`
appended instead.

#### Examples

```hd
use std.path.Path

assert_equal(Path("logs/today.txt").with_file_name("yesterday.txt"), Path("logs/yesterday.txt"))
```

<h3 id="Path.add_extension"><code>pub fn add_extension(&amp;self, extension: string) -&gt; Path</code></h3>

Returns the path with `extension` added after the whole file name,
keeping any extension already there.

Use it for `.bak` or `.tmp` copies of a file. To replace the extension
instead, use [`Path.with_extension`]. The extension is added as given, without
its dot.

#### Examples

```hd
use std.path.Path

assert_equal(Path("data/a.tar").add_extension("gz"), Path("data/a.tar.gz"))
assert_equal(Path("config.toml").add_extension("bak"), Path("config.toml.bak"))
```

<h3 id="Path.join"><code>pub fn join(&amp;self, part: string) -&gt; Path</code></h3>

Returns the path with `part` appended after a separator.

Use it instead of gluing strings together, so separators come out right.
If `part` is itself absolute, it replaces the whole path, as in a shell
`cd`: `Path("a").join("/b")` is `/b`. Nothing is checked on disk.

#### Examples

```hd
use std.path.Path

assert_equal(Path("/srv").join("app").join("logs"), Path("/srv/app/logs"))
assert_equal(Path("/srv").join("/etc"), Path("/etc"))
```

<h3 id="Path.parent"><code>pub fn parent(&amp;self) -&gt; Path?</code></h3>

Returns the path without its last component, or `.None` when there is
nothing above it.

The root has no parent, and neither has an empty path. A single relative
name such as `a.txt` has the parent `""`, not `.None`. For the whole
chain upward, use [`Path.ancestors`].

#### Examples

```hd
use std.path.Path

assert_equal(Path("/srv/app/a.log").parent(), .Some(Path("/srv/app")))
assert_equal(Path("a.txt").parent(), .Some(Path("")))
assert_equal(Path("/").parent(), .None)
```

<h3 id="Path.file_name"><code>pub fn file_name(&amp;self) -&gt; string?</code></h3>

Returns the last component, such as `report.csv`, or `.None` when the
path ends in `..` or has no name, like `/`.

A trailing separator is ignored, so `logs/` has the name `logs`.

#### Examples

```hd
use std.path.Path

assert_equal(Path("/srv/app/report.csv").file_name(), .Some("report.csv"))
assert_equal(Path("logs/").file_name(), .Some("logs"))
assert_equal(Path("..").file_name(), .None)
```

<h3 id="Path.extension"><code>pub fn extension(&amp;self) -&gt; string?</code></h3>

Returns the text after the last dot of the file name, or `.None` when
the name has no dot or only a leading one.

Only the last extension counts: `a.tar.gz` gives `gz`. The result has no
dot, and the comparison is case sensitive, so lower-case it before
comparing `PNG` with `png`.

#### Examples

```hd
use std.path.Path

assert_equal(Path("photo.jpg").extension(), .Some("jpg"))
assert_equal(Path("a.tar.gz").extension(), .Some("gz"))
assert_equal(Path(".bashrc").extension(), .None)
assert_equal(Path("Makefile").extension(), .None)
```

<h3 id="Path.file_stem"><code>pub fn file_stem(&amp;self) -&gt; string?</code></h3>

Returns the file name without its extension, or `.None` when the path
has no file name.

Use it to derive an output name from an input name. Only the last
extension is removed: the stem of `a.tar.gz` is `a.tar`. For the part
before the first dot, use [`Path.file_prefix`].

#### Examples

```hd
use std.path.Path

assert_equal(Path("data/report.csv").file_stem(), .Some("report"))
assert_equal(Path("a.tar.gz").file_stem(), .Some("a.tar"))
assert_equal(Path(".bashrc").file_stem(), .Some(".bashrc"))
```

<h3 id="Path.with_extension"><code>pub fn with_extension(&amp;self, extension: string) -&gt; Path</code></h3>

Returns the path with the extension of its file name replaced by
`extension`, or removed when `extension` is empty.

Use it to change a file's type in its name, such as `.md` to `.html`.
Give the extension without a dot. A name without an extension gets one.
A path with no file name is returned unchanged. To keep the old
extension and add another, use [`Path.add_extension`].

#### Examples

```hd
use std.path.Path

assert_equal(Path("notes/a.md").with_extension("html"), Path("notes/a.html"))
assert_equal(Path("notes/a.md").with_extension(""), Path("notes/a"))
assert_equal(Path("notes/a").with_extension("md"), Path("notes/a.md"))
```

<h3 id="Path.is_absolute"><code>pub fn is_absolute(&amp;self) -&gt; bool</code></h3>

Tells whether the path starts at the root of the file system instead of
at the working directory.

On Linux and macOS that means a leading `/`. On Windows a path needs a
root as well as a drive, so `C:\a` is absolute and `C:a` is not. To make
a relative path absolute, use [`absolute`].

#### Examples

```hd
use std.path.Path

assert(Path("/etc/hosts").is_absolute())
assert(!Path("etc/hosts").is_absolute())
```

<h3 id="Path.normalize"><code>pub fn normalize(&amp;self) -&gt; Path</code></h3>

Tidies the path by removing `.` components, repeated separators and any
`..` that follows a name.

It works on the text only and does not check the disk, so if `a` is a
symlink, `a/..` is not the same place as `.`. Leading `..` components of
a relative path stay, because there is nothing to cancel them. Use it
before comparing two paths. To resolve symlinks against the disk, use
`std.fs.canonicalize`.

#### Examples

```hd
use std.path.Path

assert_equal(Path("a/./b/../c").normalize(), Path("a/c"))
assert_equal(Path("../x/./y").normalize(), Path("../x/y"))
assert_equal(Path("a/..").normalize(), Path("."))
```

<h3 id="Path.strip_prefix"><code>pub fn strip_prefix(&amp;self, base: Path) -&gt; Path?</code></h3>

Removes `base` from the front of the path and returns the rest, or
`.None` when `base` is not a prefix.

It compares whole components. Use it to turn a path under a directory
into a path relative to it. Both paths should be written the same way:
it does not resolve `..` or add the working directory.

#### Examples

```hd
use std.path.Path

assert_equal(Path("/srv/app/logs/a.log").strip_prefix(Path("/srv/app")), .Some(Path("logs/a.log")))
assert_equal(Path("/srv/other/a.log").strip_prefix(Path("/srv/app")), .None)
```

<h3 id="Path.relative_to"><code>pub fn relative_to(&amp;self, base: Path) -&gt; Path?</code></h3>

Returns the path that leads from the directory `base` to this path,
using `..` where it must climb, or `.None` when no such path exists.

It works on the text only. Use it to show a path relative to a project
directory, or to build a relative symlink target. Two paths with
different roots, such as one absolute and one relative, give `.None`.
The result for equal paths is `.`.

#### Examples

```hd
use std.path.Path

assert_equal(Path("/srv/app/logs/a.log").relative_to(Path("/srv/app")), .Some(Path("logs/a.log")))
assert_equal(Path("/srv/app/a").relative_to(Path("/srv/app/b/c")), .Some(Path("../../a")))
assert_equal(Path("/srv").relative_to(Path("rel")), .None)
```

<a id="absolute"></a>
## `absolute`

```hd
pub fn absolute(path: Path) -> Result[Path, HostError] $ Sys
```

Makes `path` absolute by putting the working directory in front of a
relative one, without checking the disk.

Use it before saving or printing a path that must still mean the same file
after the program changes directory. Unlike `std.fs.canonicalize`, it needs
no existing file and does not resolve symlinks. It needs the [`Sys`]
capability. An empty path is an error.

### Examples

```hd
use std.host.{HostError, ScriptedSys, Sys}
use std.path.{Path, absolute}

fn full_path!(path: Path) -> Result[Path, HostError] $ Sys:
    absolute(path)

sys := ScriptedSys::new({"current_dir": "/work"})
$.with(Sys=sys):
    assert_equal(full_path!(Path("data/a.txt")), .Ok(Path("/work/data/a.txt")))
    assert_equal(full_path!(Path("/tmp/a.txt")), .Ok(Path("/tmp/a.txt")))
```

<a id="main_separator"></a>
## `main_separator`

```hd
pub fn main_separator() -> char
```

Returns the separator the running system prefers in paths: `/`, or `\` on Windows.

Use it when you must print a path in the host's style. To build paths, use
[`Path.join`] rather than inserting the separator yourself.

<a id="is_separator"></a>
## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Tells whether `value` separates path components on the running system: `/`
everywhere, and `\` on Windows.

### Examples

```hd
use std.path.is_separator

assert(is_separator('/'))
assert(!is_separator('a'))
```

## Structs

- [`Components`](https://herringtondarkholme.github.io/hd-lang/std/path/struct.Components.html): The iterator that `Path.components` returns: the pieces of a path, front to back, or back to front with `.rev()`.
- [`Ancestors`](https://herringtondarkholme.github.io/hd-lang/std/path/struct.Ancestors.html): The iterator that `Path.ancestors` returns: the path, then its parent, and so on up to the top.
- [`GlobError`](https://herringtondarkholme.github.io/hd-lang/std/path/struct.GlobError.html): Why a glob pattern was refused: `pos` is the byte offset where the fault starts and `message` says what is wrong.

## Enums

- [`Component`](https://herringtondarkholme.github.io/hd-lang/std/path/enum.Component.html): One piece of a path, as `Path.components` yields it.

Reference: [std.path](https://herringtondarkholme.github.io/hd-lang/std/path.html)
