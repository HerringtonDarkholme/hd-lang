# Path

Status: standard library specification draft.

This chapter defines `std.path`, which `lib/std` writes in ordinary hd
over the language tier:

- the `Path` type that the file system traits take;
- the `Parse` implementation that reads a `Path` from text;
- the text operations `join`, `parent`, `file_name`, `extension`, `file_stem`, and `with_extension`;
- the explicit pure dialects `std.path.posix` and `std.path.windows`.

## Paths

A `Path` is a newtype over the text of a file system path:

```text complete std/path/paths/path-newtype.hd
use std.path.Path

fn notes() -> Path:
    Path("notes/today.txt")
```

1. r[std-path.decl] `std.path` declares `pub type Path(string)`. Code imports it, as in `use std.path.Path`.
2. r[std-path.text] A `Path` holds its text as written. Constructing one neither checks nor normalizes it.
3. r[std-path.traits] `Path` implements `Eq`, which compares the text, `Display`, which shows the text, and `Parse`, which wraps it.
4. r[std-path.parse] `Path` implements `Parse` with `Error` set to `never`. `parse` returns `.Ok(Path(text))` for every text, so `"a/b".parse::[Path]()` is `.Ok(Path("a/b"))`.
5. r[std-path.parse.text] The implementation neither checks nor normalizes the text, as `Path(text)` does, and adds no public name. So a `Path` is a typed command-line field, an `env_as::[Path]` read, or a regex group.
6. r[std-path.serde.impls] `Path` implements `std.encoding.Serialize` and `std.encoding.Deserialize`, so a derived record can hold a `Path` field.
7. r[std-path.serde.write] A `Path` writes one text: its text as written, neither normalized, resolved, nor made absolute.
8. r[std-path.serde.read] A `Path` reads one text with `"Path"` as `expected` and holds it unchanged, as `Path(text)` does. A value that is not text is a decode error naming `Path`.
9. r[std-path.dialect.decl] `std.path` declares `pub enum Dialect { Posix, Windows }` for explicitly selecting lexical path interpretation in deterministic providers.


> **Why.** Go's `path/filepath` works on plain strings. A newtype keeps
> that cost and still tells a path from other text in a signature.

See also: [Fs](fs.md).

## Path Operations

A `Path` uses the runtime host’s lexical dialect, while explicit dialect functions remain host-independent:

```text complete std/path/path-operations/path-operations.hd
use std.path.Path

fn config_file(home: Path) -> Path:
    home.join(".config").join("hd.toml")

fn sibling(file: Path, name: string) -> Path:
    match file.parent():
        .Some(dir) => dir.join(name)
        .None => Path(name)

fn is_markdown(file: Path) -> bool:
    match file.extension():
        .Some(text) => text == "md"
        .None => false
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-path.join] `join` | `pub fn join(&self, part: string) -> Path` | the path followed by `part` |
| r[std-path.parent] `parent` | `pub fn parent(&self) -> Path?` | the path without its last component, or `.None` when it has none |
| r[std-path.file-name] `file_name` | `pub fn file_name(&self) -> string?` | the last component, when it names a file or directory |
| r[std-path.extension] `extension` | `pub fn extension(&self) -> string?` | the text after the last `.` of the file name |
| r[std-path.file-stem] `file_stem` | `pub fn file_stem(&self) -> string?` | the file name without its extension |
| r[std-path.with-extension] `with_extension` | `pub fn with_extension(&self, extension: string) -> Path` | the path with the extension of its file name replaced |
| r[std-path.is-absolute] `is_absolute` | `pub fn is_absolute(&self) -> bool` | whether the selected dialect recognizes an absolute path |
| r[std-path.normalize] `normalize` | `pub fn normalize(&self) -> Path` | lexical cleanup without filesystem access |
| r[std-path.strip-prefix] `strip_prefix` | `pub fn strip_prefix(&self, base: Path) -> Path?` | a suffix after a matching component prefix |
| r[std-path.relative-to] `relative_to` | `pub fn relative_to(&self, base: Path) -> Path?` | a lexical path from a compatible base |
| r[std-path.components.method] `components` | `pub fn components(&self) -> Components` | a lazy component cursor |
| r[std-path.ancestors.method] `ancestors` | `pub fn ancestors(&self) -> Ancestors` | the path and its successive parents |
| r[std-path.starts-with] `starts_with` | `pub fn starts_with(&self, base: Path) -> bool` | whether base is a complete component prefix |
| r[std-path.ends-with] `ends_with` | `pub fn ends_with(&self, suffix: Path) -> bool` | whether suffix is a complete component suffix |
| r[std-path.file-prefix] `file_prefix` | `pub fn file_prefix(&self) -> string?` | the file name before its first non-leading dot |
| r[std-path.with-file-name] `with_file_name` | `pub fn with_file_name(&self, name: string) -> Path` | the path with its file name replaced |
| r[std-path.add-extension] `add_extension` | `pub fn add_extension(&self, extension: string) -> Path` | the path with an additional extension |


1. r[std-path.ops.extended-methods] `std.path` gives `Path` the methods above, including the cursor and file-name additions, available with the `Path` import.
2. r[std-path.ops.host-dialect] Default methods use the Windows dialect for Windows hosts and POSIX otherwise, with platform-neutral hosts using POSIX.
3. r[std-path.ops.explicit-equivalence] Each default method returns the corresponding explicit dialect function’s result with the receiver as its first argument.
4. r[std-path.ops.lexical-only] Default methods read text only, with `normalize` and `relative_to` performing the lexical cleanup defined below.
5. r[std-path.ops.requirements] Default methods have no requirements and perform no Env, Sys, current-directory, or filesystem operation.

The following component, joining, and parent rules describe POSIX paths;
[Windows Dialect](#windows-dialect) defines their Windows counterparts.

1. r[std-path.posix.components] Components exclude empty pieces and dots, except a leading dot in an unrooted path.

2. r[std-path.posix.join.absolute] When `part` starts with `/`, `join` returns `Path(part)`.
3. r[std-path.posix.join.separator] Otherwise `join` returns the text of the path, then `/` unless that text is empty or ends in `/`, then `part`. So `posix.join(Path("a"), "")` is `Path("a/")`.
4. r[std-path.posix.parent.value] `parent` returns, in `.Some`, the path of every component but the last, separated by `/`, with a leading `/` when the path starts with `/`.
5. r[std-path.posix.parent.none] A path with no component, `""` or `/`, has no parent, so `parent` returns `.None`.
6. r[std-path.posix.parent.single] So a path of one component has the parent `Path("")`, or `Path("/")` when it starts with `/`.
7. r[std-path.file-name.value] `file_name` returns the last component in `.Some`. It returns `.None` when the path has no component or the last one is `.` or `..`.
8. r[std-path.extension.value] `extension` returns, in `.Some`, the text after the last `.` of the file name, without the `.`.
9. r[std-path.extension.none] It returns `.None` when there is no file name, when the name has no `.`, or when its only `.` is its first character.
10. r[std-path.extension.empty] A file name that ends in `.` gives `.Some("")`.

11. r[std-path.file-stem.value] `file_stem` returns, in `.Some`, the file name without the `.` and extension that `extension` returns. When `extension` returns `.None`, the stem is the whole file name, so `.bashrc` has the stem `.bashrc`.
12. r[std-path.file-stem.none] `file_stem` returns `.None` exactly when `file_name` does.
13. r[std-path.file-stem.dots] Only the last `.` splits the name, so `a.tar.gz` has the stem `a.tar`. A name that ends in `.` loses it, so `a.` has the stem `a`.
14. r[std-path.with-extension.value] `with_extension` returns the path text up to the end of the file stem, followed by `.` and `extension`. The file name is the last component, as in `file_name`.
15. r[std-path.with-extension.empty] When `extension` is `""`, `with_extension` adds no `.`, so it removes the extension. A name without one is kept.
16. r[std-path.with-extension.none] A path with no file name, `""`, `/`, `.`, or a path ending in `..`, is returned unchanged.
17. r[std-path.posix.with-extension.trailing] Separators and `.` components after the file name are dropped, so `posix.with_extension(Path("a/b/"), "x")` is `Path("a/b.x")`. Separators before the name stay as written.
18. r[std-path.with-extension.verbatim] `extension` is added as written. It is not checked, and a leading `.` is not removed, so `with_extension(".x")` adds `..x`.
19. r[std-path.with-extension.dotfile] A dotfile has no extension, so `with_extension` appends: `Path(".bashrc").with_extension("bak")` is `Path(".bashrc.bak")`.
20. r[std-path.ops.cost] `file_stem` and `with_extension` slice the path text, and `with_extension` builds one new text.

The tables below show the POSIX results.

| Text | `parent` | `file_name` | `extension` | `file_stem` |
| --- | --- | --- | --- | --- |
| `"/a/b.txt"` | `.Some(Path("/a"))` | `.Some("b.txt")` | `.Some("txt")` | `.Some("b")` |
| `"a/b/"` | `.Some(Path("a"))` | `.Some("b")` | `.None` | `.Some("b")` |
| `"a"` | `.Some(Path(""))` | `.Some("a")` | `.None` | `.Some("a")` |
| `"/a"` | `.Some(Path("/"))` | `.Some("a")` | `.None` | `.Some("a")` |
| `"/"`, `""` | `.None` | `.None` | `.None` | `.None` |
| `".bashrc"` | `.Some(Path(""))` | `.Some(".bashrc")` | `.None` | `.Some(".bashrc")` |
| `"a.tar.gz"` | `.Some(Path(""))` | `.Some("a.tar.gz")` | `.Some("gz")` | `.Some("a.tar")` |
| `"a."` | `.Some(Path(""))` | `.Some("a.")` | `.Some("")` | `.Some("a")` |
| `"a/.."` | `.Some(Path("a"))` | `.None` | `.None` | `.None` |
| `"./a"` | `.Some(Path("."))` | `.Some("a")` | `.None` | `.Some("a")` |

| `with_extension` of | With | Result |
| --- | --- | --- |
| `Path("a/b.txt")` | `"md"` | `Path("a/b.md")` |
| `Path("a.tar.gz")` | `"zip"` | `Path("a.tar.zip")` |
| `Path("a")` | `"md"` | `Path("a.md")` |
| `Path("a.txt")` | `""` | `Path("a")` |
| `Path(".bashrc")` | `"bak"` | `Path(".bashrc.bak")` |
| `Path("a.")` | `"md"` | `Path("a.md")` |
| `Path("a/b/")` | `"x"` | `Path("a/b.x")` |
| `Path("/")` | `"x"` | `Path("/")` |

| `join` of | Result |
| --- | --- |
| `Path("a")` and `"b"` | `Path("a/b")` |
| `Path("a/")` and `"b"` | `Path("a/b")` |
| `Path("a")` and `"/b"` | `Path("/b")` |
| `Path("")` and `"b"` | `Path("b")` |

> **Why.** The POSIX methods follow Rust's Unix `Path::join`, `parent`, `file_name`, `extension`, `file_stem` and `with_extension`.
> This includes dotfiles, trailing slashes and roots.
> Go's `filepath.Join` also cleans the result. hd and Rust preserve it.
>
> Since hd has no `AsRef`, `part` is a `string`. Pass a `Path` as `string(path)`.


## Absolute Paths

Unlike the lexical methods, absolute resolution uses the covering Sys provider:

```text complete
use std.host.{Sys, HostError}
use std.path.{Path, absolute}

fn output_path(path: Path) -> Result[Path, HostError] $ Sys:
    absolute(path)
```

1. r[std-path.absolute.decl] `absolute(path: Path) -> Result[Path, HostError] $ Sys` returns the covering provider’s `Sys.absolute(path)` result unchanged.
2. r[std-path.absolute.lexical] Absolute resolution does not query the filesystem, resolve symlinks, or require the named path to exist.
3. r[std-path.absolute.posix] POSIX resolution uses the instance current directory for relative paths, omits empty and dot components, and preserves parents and trailing separators.
4. r[std-path.absolute.double-root] Exactly two leading POSIX slashes remain two; three or more become one.
5. r[std-path.absolute.windows] Windows resolution uses `GetFullPathNameW`, including Windows’ per-drive current directories for drive-relative paths.
6. r[std-path.absolute.empty] An empty input reports `HostError.Other`.

> **Why.** Rust’s `std::path::absolute` preserves parent components on POSIX;
> lexical normalization would change paths whose earlier components are symlinks.

## Pure Path Dialects

Explicit dialect modules operate on a `Path` without consulting the host:

```text complete std/path/pure-path-dialects/pure-path-example.hd
use std.path.Path
use std.path.posix
use std.path.windows

fn drive_note() -> Path:
    windows.join(Path("C:"), "notes.txt")

fn sibling_note() -> Path?:
    posix.relative_to(Path("notes/today.txt"), Path("notes/archive"))
```

1. r[std-path.pure.posix] `std.path` re-exports the child module `std.path.posix`, whose functions interpret paths with the POSIX dialect on every host.
2. r[std-path.pure.windows] `std.path` re-exports the child module `std.path.windows`, whose functions interpret paths with the Windows dialect on every host.
3. r[std-path.pure.requirements] These functions have no requirements, perform no host operation, and never query the current directory or resolve a symlink.

Each module declares the following functions:

| Rule | Function |
| --- | --- |
| r[std-path.pure.join] `join` | `pub fn join(path: Path, part: string) -> Path` |
| r[std-path.pure.parent] `parent` | `pub fn parent(path: Path) -> Path?` |
| r[std-path.pure.file-name] `file_name` | `pub fn file_name(path: Path) -> string?` |
| r[std-path.pure.extension] `extension` | `pub fn extension(path: Path) -> string?` |
| r[std-path.pure.file-stem] `file_stem` | `pub fn file_stem(path: Path) -> string?` |
| r[std-path.pure.with-extension] `with_extension` | `pub fn with_extension(path: Path, value: string) -> Path` |
| r[std-path.pure.is-absolute] `is_absolute` | `pub fn is_absolute(path: Path) -> bool` |
| r[std-path.pure.normalize] `normalize` | `pub fn normalize(path: Path) -> Path` |
| r[std-path.pure.strip-prefix] `strip_prefix` | `pub fn strip_prefix(path: Path, base: Path) -> Path?` |
| r[std-path.pure.relative-to] `relative_to` | `pub fn relative_to(path: Path, base: Path) -> Path?` |

### POSIX Dialect

```hd complete
use std.path.Path
use std.path.posix

fn rooted() -> bool:
    posix.is_absolute(Path("/tmp"))
```

1. r[std-path.posix.separator] The POSIX dialect uses `/` as its only separator and treats a path starting with `/` as rooted and absolute.
2. r[std-path.posix.file-operations] Its `join`, `parent`, `file_name`, `extension`, `file_stem`, and `with_extension` functions follow [Path Operations](#path-operations), taking the receiver as their first argument.
3. r[std-path.posix.other-text] Backslashes, colons, and drive-looking text have no special meaning in this dialect.

### Windows Dialect

```hd complete
use std.path.Path
use std.path.windows

fn drive_relative() -> bool:
    windows.is_absolute(Path("C:notes"))  # false
```

1. r[std-path.windows.separator] The Windows dialect recognizes both `/` and `\` as separators, except after a verbatim prefix, where only `\` separates components.
2. r[std-path.windows.drive] A drive prefix is an ASCII letter followed by `:`, and a drive path is rooted only when a separator follows that prefix.
3. r[std-path.windows.unc] Two leading separators followed by a nonempty server and share name form a rooted UNC prefix.
4. r[std-path.windows.namespaces] The namespace prefixes are `\\.\name`, `\\?\name`, `\\?\C:`, and `\\?\UNC\server\share`, with the last three verbatim and all rooted.
5. r[std-path.windows.absolute] `is_absolute` returns true exactly when the path has both a prefix and a root, so `C:x` and `\x` are not absolute.
6. r[std-path.windows.components] Components exclude the prefix, separators, and empty pieces, and omit `.` except at the beginning of an unrooted path or after a verbatim prefix.
7. r[std-path.windows.join.prefix] A `part` with a prefix replaces the whole path, and an empty base path returns `Path(part)`.
8. r[std-path.windows.join.root] A rooted `part` without a prefix replaces the base's components while retaining its prefix.
9. r[std-path.windows.join.relative] A relative `part` follows the base with a `\` unless the base ends in a separator or is a bare nonverbatim drive prefix.
10. r[std-path.windows.join.verbatim] When appending nonempty prefix-free text to a verbatim base, interpret the appended components. Skip each `.` and let each `..` remove a preceding ordinary component without crossing the root.
11. r[std-path.windows.parent] `parent` removes the last component and joins the others with `\`, retaining the prefix text and a `\` root separator when rooted.
12. r[std-path.windows.parent.none] A path with no component has no parent, including a bare prefix or root.
13. r[std-path.windows.file-name] `file_name` returns the last component unless none exists or it is `.` or `..`, including after a verbatim prefix.
14. r[std-path.windows.file-parts] `extension` and `file_stem` split this file name at its last noninitial `.`, with the same dotfile and empty-extension results as [Path Operations](#path-operations).
15. r[std-path.windows.with-extension] `with_extension` leaves paths without a file name unchanged. Otherwise it preserves text through the file stem and appends `.` and `value` unless `value` is empty.
16. r[std-path.windows.prefix-equality] Prefix comparison ignores ASCII drive-letter case and ordinary separator spelling, compares other prefix text exactly, and distinguishes verbatim prefixes from ordinary ones.

### Lexical Operations

```hd complete
use std.path.Path

fn cleaned() -> Path:
    Path("old/../new").normalize()  # Path("new")
```

1. r[std-path.lexical.normalize] `normalize` removes empty and `.` components and cancels a `..` with the preceding ordinary component, retaining unresolved relative `..` and discarding parents above a root.
2. r[std-path.lexical.normalize.root] It retains the path's prefix and root, joins remaining components with the dialect's separator, and uses `.` when an unrooted component list is empty.
3. r[std-path.lexical.normalize.windows] Windows normalization uses a backslash for each ordinary prefix separator.
4. r[std-path.lexical.normalize.windows.relative] A prefix-free relative result whose first component contains `:` gains a leading dot component.
5. r[std-path.lexical.normalize.windows.namespace] A prefix-free rooted result beginning with `\??\` gains a dot component immediately after the root.
6. r[std-path.lexical.strip-prefix] `strip_prefix` matches whole components without cancelling `..`, requiring compatible roots and, on Windows, equal prefixes.
7. r[std-path.lexical.strip-prefix.result] It returns `.None` for a mismatch, `Path("")` in `.Some` on equality, and otherwise the original suffix text between its first and last remaining component.
8. r[std-path.lexical.strip-prefix.empty] An empty `base` returns the original path in `.Some`.
9. r[std-path.lexical.relative-to] `relative_to` compares lexically cleaned components with compatible roots and prefixes. It removes their common beginning and emits one `..` per unmatched base component, then the unmatched target components.
10. r[std-path.lexical.relative-to.none] It returns `.None` for incompatible roots or prefixes, or an unmatched unresolved `..` in the cleaned base.
11. r[std-path.lexical.relative-to.result] An empty relative result is `Path(".")`, and a Windows result retains a leading dot component when its first component contains `:`.
12. r[std-path.lexical.cost] These operations take work linear in input and output bytes, with an explicit component stack for cleanup and no input-controlled native recursion.

> **Why.** Explicit dialects let a tool inspect Windows paths on a POSIX
> host, following Python's pure path classes and Node's dialect modules.
> Prefix and component handling follows Rust's Windows paths; lexical
> cleanup follows Go's component-stack algorithm and relative-path protection.
> Normalization describes text, and can change what a symlink-containing
> path names.

## Component Cursors And Ancestors

The two explicit dialects return the same cursor types as the default methods.

```text complete
use std.path.{Path, Component}
use std.path.posix
use std.iter.Iterator

fn pieces(path: Path) -> List[Component]:
    posix.components(path).collect()

fn parents(path: Path) -> List[Path]:
    posix.ancestors(path).collect()
```

1. r[std-path.components.types] `std.path` exports `Component`, `Components`, and `Ancestors`.
2. r[std-path.components.variants] `Component` declares `Prefix(text: string)`, `RootDir`, `CurDir`, `ParentDir`, and `Normal(text: string)`, implementing `Eq` and `Debug`.
3. r[std-path.components.iterator] `Components` implements `Iterator[Component]` and `DoubleEndedIterator[Component]`, sharing one remaining sequence between both ends.
4. r[std-path.components.prefix] A Windows prefix yields `Prefix` with its written text; POSIX paths yield no prefix component.
5. r[std-path.components.root] A recognized root yields `RootDir`, including an implicit root of a Windows prefix.
6. r[std-path.components.dots] A leading dot in a relative path yields `CurDir`; other dots are skipped except in Windows verbatim paths.
7. r[std-path.components.parents] Each parent component yields `ParentDir`, without resolving it against earlier components.
8. r[std-path.components.normal] Each remaining nonempty component yields `Normal` with its written UTF-8 text.
9. r[std-path.components.separators] Repeated and trailing separators yield no component; an empty path yields none.
10. r[std-path.components.lazy] Component iteration scans incrementally, without collecting the path's components before yielding one.
11. r[std-path.ancestors.iterator] `Ancestors` implements `Iterator[Path]`, yielding the original path first, then successive results of that dialect's `parent`.
12. r[std-path.ancestors.relative-empty] A relative path's ancestor sequence includes its empty parent when `parent` returns one; the empty path itself is yielded once.
13. r[std-path.ancestors.root] A root or prefix without a parent ends the sequence after itself.
14. r[std-path.cursors.exhausted] Exhausted component and ancestor cursors keep returning `.None`.
15. r[std-path.cursors.value] Copying either cursor copies its position; advancing a copy does not advance the original.
16. r[std-path.cursors.explicit] `posix.components`, `windows.components`, `posix.ancestors`, and `windows.ancestors` take a `Path` and use their explicit dialect.

> **Why.** Rust's component cursor supplies the categories and two-ended scan.
> hd's ancestors must agree with its existing `parent`, which reconstructs canonical separators.
> After the original value, one canonical copy supports constant-time prefix views and one backward scan.
> No parent is repeatedly reparsed, and no list of components is needed.

## Component Comparisons And File-name Helpers

```hd complete
use std.path.Path

fn partial_name() -> bool:
    Path("abc/file").starts_with(Path("ab"))  # false
```

1. r[std-path.prefix-suffix.components] Prefix and suffix comparisons match complete components, never partial names such as `b` within `bc`.
2. r[std-path.prefix-suffix.windows] Windows prefix identities retain the existing verbatim and prefix-key rules; ordinary component text remains case-sensitive.
3. r[std-path.prefix-suffix.empty] An empty prefix or suffix matches every path.
4. r[std-path.file-prefix.value] `file_prefix` returns `.None` without a file name; otherwise it returns the name before its first dot after byte zero.
5. r[std-path.file-prefix.leading] A leading dot remains part of the prefix; a name with no later dot is returned whole.
6. r[std-path.with-file-name.value] With a file name, replacement joins `name` onto the written prefix before that name; without one, it joins onto the original path.
7. r[std-path.add-extension.empty] An empty extension or a path without a file name returns the original path unchanged.
8. r[std-path.add-extension.value] Otherwise, `add_extension` appends a dot and the extension after the complete file name, retaining any previous extension.
9. r[std-path.add-extension.trailing] Nonempty extension addition removes separators and ignored dots after the file name, so `posix.add_extension(Path("dir/"), "gz")` is `Path("dir.gz")`.
10. r[std-path.add-extension.verbatim] Added extension text is accepted verbatim, including leading dots and separators, matching the existing `with_extension` family.
11. r[std-path.file-helpers.explicit] Both dialect modules expose `file_prefix`, `with_file_name`, `add_extension`, `starts_with`, and `ends_with` with the path as their first argument.
12. r[std-path.hash-ord] `Path` implements `Hash`, `PartialOrd`, and `Ord` consistently with its exact written-text equality; ordering is lexicographic UTF-8 ordering.

## Glob Matching

`Path.matches` tests a path against a [`glob!`](fs.md#walking-and-globbing) pattern without reading the file system.

```hd complete
use std.path.Path

fn source_file() -> bool:
    Path("src/app/main.hd").matches("src/**/*.hd").unwrap()
```

| Call | Result |
| --- | --- |
| `Path("src/a/b.hd").matches("src/**/*.hd")` | `.Ok(true)` |
| `Path("src").matches("src/**")` | `.Ok(false)`: a last `**` needs one component |
| `Path("x/a.hd").matches("*.hd")` | `.Ok(false)`: `*` stays within one component |
| `Path("a/b").matches("/a/*")` | `.Ok(false)`: the pattern is absolute |
| `Path("a").matches("x/[a")` | `.Err(GlobError { pos: 2, message: "unclosed [" })` |

1. r[std-path.matches.decl] `Path.matches(&self, pattern: string) -> Result[bool, GlobError]` returns `.Ok(true)` when the whole path fits `pattern`, and `.Ok(false)` otherwise.
2. r[std-path.matches.lexical] Matching reads no file system and normalizes neither side; both are split into components by the host dialect, as `components` splits them.
3. r[std-path.matches.names] Each name component of the pattern matches one name component of the path, with `*`, `?`, classes and literals as in [`std-fs.glob.star`](fs.md#r-std-fs.glob.star) through [`std-fs.glob.dot`](fs.md#r-std-fs.glob.dot).
4. r[std-path.matches.deep] A `**` component matches zero or more path components; as the last pattern component it matches one or more, as in [`std-fs.glob.deep-last`](fs.md#r-std-fs.glob.deep-last).
5. r[std-path.matches.exact] A prefix, a root, `.` and `..` in the pattern match only the same component, so a relative pattern never matches an absolute path. A name pattern never matches `.` or `..`.
6. r[std-path.matches.none] A pattern with no component besides a prefix and root returns `.Ok(false)` for every path.
7. r[std-path.matches.error] A pattern that [`std-fs.glob.error`](fs.md#r-std-fs.glob.error) rejects returns `.Err(GlobError)` for its first fault from the left, whatever the path. Every name component is checked before any is matched.
8. r[std-path.matches.explicit] `posix.matches(path: Path, pattern: string) -> Result[bool, GlobError]` and `windows.matches(path: Path, pattern: string) -> Result[bool, GlobError]` match in that dialect, whatever the host's.
9. r[std-path.glob-error.decl] `std.path` declares `pub struct GlobError` with the public fields `pos: usize` and `message: string`. It implements `Debug`, `Eq`, `Display` and `Error`.
10. r[std-path.glob-error.pos] `pos` is the byte offset in the whole pattern of the faulty class's `[`, or of a backwards range's low end.
11. r[std-path.glob-error.message] `message` is `unclosed [`, `empty class`, or `range LOW-HIGH runs backwards`, the reasons `glob!` reports.
12. r[std-path.glob-error.display] A `GlobError` displays as `invalid glob pattern at byte POS: MESSAGE`.

> **Why.** A path matches exactly when `glob!` would list it given the entries it names.
> Both operations share a parser and matcher.
> Like Go's `path.Match` and the `glob` crate, the wildcard scan keeps one backtrack point.
> Scanning characters and then components takes polynomial time.
>
> Reporting malformed patterns avoids hiding typos behind `false`.
> Go's `ErrBadPattern` and the `glob` crate's `PatternError { pos, msg }` serve the same purpose.

## Separators

```text complete
use std.path.{main_separator, is_separator}

fn separator() -> char:
    main_separator()

fn accepts(value: char) -> bool:
    is_separator(value)
```

1. r[std-path.separator.runtime] `std.path.main_separator() -> char` returns the preferred separator of the runtime host dialect.
2. r[std-path.separator.constants] `posix.MAIN_SEPARATOR` is `/`; `windows.MAIN_SEPARATOR` is the backslash character, both public `char` constants.
3. r[std-path.separator.test] `is_separator(value: char) -> bool` recognizes `/` on POSIX and both slash characters on Windows.
4. r[std-path.separator.explicit] Each explicit dialect module exposes `is_separator` without consulting the host dialect.

> **Why.** Rust's target is fixed when compiling its separator constant.
> A portable hd module selects its host dialect at runtime, so the default facade uses a function.
> All these operations remain pure and use the existing lazy dialect fact.
