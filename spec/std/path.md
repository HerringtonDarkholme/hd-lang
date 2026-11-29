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

```text
use std.path.Path

fn notes() -> Path:
    Path("notes/today.txt")
```

1. r[std-path.decl] `std.path` declares `pub type Path(string)`. Code imports it, as in `use std.path.Path`.
2. r[std-path.text] A `Path` holds its text as written. Constructing one neither checks nor normalizes it.
3. r[std-path.traits] `Path` implements `Eq`, which compares the text, `Display`, which shows the text, and `Parse`, which wraps it.
4. r[std-path.parse] `Path` implements `Parse` with `Error` set to `never`. `parse` returns `.Ok(Path(text))` for every text, so `"a/b".parse::[Path]()` is `.Ok(Path("a/b"))`.
5. r[std-path.parse.text] The implementation neither checks nor normalizes the text, as `Path(text)` does, and adds no public name. So a `Path` is a typed command-line field, an `env_as::[Path]` read, or a regex group.
6. r[std-path.dialect.decl] `std.path` declares `pub enum Dialect { Posix, Windows }` for explicitly selecting lexical path interpretation in deterministic providers.


> **Why.** Go's `path/filepath` works on plain strings. A newtype keeps
> that cost and still tells a path from other text in a signature.

See also: [Fs](fs.md).

## Path Operations

A `Path` uses the runtime host’s lexical dialect, while explicit dialect functions remain host-independent:

```text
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

1. r[std-path.ops.host-methods] `std.path` gives `Path` the ten methods above, available with the `Path` import.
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

> **Why.** The explicit POSIX methods and their edge cases are Rust's `Path::join`,
> `parent`, `file_name`, `extension`, `file_stem`, and `with_extension` on
> Unix, so the dotfile,
> trailing-slash, and root rows match there. Go's `filepath.Join` also
> cleans the result, which Rust and this chapter do not. `part` is a
> `string`, since hd has no `AsRef`; a `Path` argument is written
> `string(path)`.


## Absolute Paths

Unlike the lexical methods, absolute resolution uses the covering Sys provider:

```text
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

```text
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

1. r[std-path.posix.separator] The POSIX dialect uses `/` as its only separator and treats a path starting with `/` as rooted and absolute.
2. r[std-path.posix.file-operations] Its `join`, `parent`, `file_name`, `extension`, `file_stem`, and `with_extension` functions follow [Path Operations](#path-operations), taking the receiver as their first argument.
3. r[std-path.posix.other-text] Backslashes, colons, and drive-looking text have no special meaning in this dialect.

### Windows Dialect

1. r[std-path.windows.separator] The Windows dialect recognizes both `/` and `\` as separators, except after a verbatim prefix, where only `\` separates components.
2. r[std-path.windows.drive] A drive prefix is an ASCII letter followed by `:`, and a drive path is rooted only when a separator follows that prefix.
3. r[std-path.windows.unc] Two leading separators followed by a nonempty server and share name form a rooted UNC prefix.
4. r[std-path.windows.namespaces] The namespace prefixes are `\\.\name`, `\\?\name`, `\\?\C:`, and `\\?\UNC\server\share`, with the last three verbatim and all rooted.
5. r[std-path.windows.absolute] `is_absolute` returns true exactly when the path has both a prefix and a root, so `C:x` and `\x` are not absolute.
6. r[std-path.windows.components] Components exclude the prefix, separators, and empty pieces, and omit `.` except at the beginning of an unrooted path or after a verbatim prefix.
7. r[std-path.windows.join.prefix] A `part` with a prefix replaces the whole path, and an empty base path returns `Path(part)`.
8. r[std-path.windows.join.root] A rooted `part` without a prefix replaces the base's components while retaining its prefix.
9. r[std-path.windows.join.relative] A relative `part` follows the base with a `\` unless the base ends in a separator or is a bare nonverbatim drive prefix.
10. r[std-path.windows.join.verbatim] Appending nonempty prefix-free text to a verbatim base interprets the appended text's own components, skips its `.`, and lets its `..` remove a preceding ordinary component without crossing the root.
11. r[std-path.windows.parent] `parent` removes the last component and joins the others with `\`, retaining the prefix text and a `\` root separator when rooted.
12. r[std-path.windows.parent.none] A path with no component has no parent, including a bare prefix or root.
13. r[std-path.windows.file-name] `file_name` returns the last component unless none exists or it is `.` or `..`, including after a verbatim prefix.
14. r[std-path.windows.file-parts] `extension` and `file_stem` split this file name at its last noninitial `.`, with the same dotfile and empty-extension results as [Path Operations](#path-operations).
15. r[std-path.windows.with-extension] `with_extension` preserves text through the end of this file stem, then adds `.` and `value` unless `value` is empty, and returns paths without a file name unchanged.
16. r[std-path.windows.prefix-equality] Prefix comparison ignores ASCII drive-letter case and ordinary separator spelling, compares other prefix text exactly, and distinguishes verbatim prefixes from ordinary ones.

### Lexical Operations

1. r[std-path.lexical.normalize] `normalize` removes empty and `.` components and cancels a `..` with the preceding ordinary component, retaining unresolved relative `..` and discarding parents above a root.
2. r[std-path.lexical.normalize.root] It retains the path's prefix and root, joins remaining components with the dialect's separator, and uses `.` when an unrooted component list is empty.
3. r[std-path.lexical.normalize.windows] Windows normalization uses a backslash for each ordinary prefix separator.
4. r[std-path.lexical.normalize.windows.relative] A prefix-free relative result whose first component contains `:` gains a leading dot component.
5. r[std-path.lexical.normalize.windows.namespace] A prefix-free rooted result beginning with `\??\` gains a dot component immediately after the root.
6. r[std-path.lexical.strip-prefix] `strip_prefix` matches whole components without cancelling `..`, requiring compatible roots and, on Windows, equal prefixes.
7. r[std-path.lexical.strip-prefix.result] It returns `.None` for a mismatch, `Path("")` in `.Some` on equality, and otherwise the original suffix text between its first and last remaining component.
8. r[std-path.lexical.strip-prefix.empty] An empty `base` returns the original path in `.Some`.
9. r[std-path.lexical.relative-to] `relative_to` compares lexically cleaned components with compatible roots and prefixes, removes their common beginning, and emits one `..` per unmatched base component followed by unmatched target components.
10. r[std-path.lexical.relative-to.none] It returns `.None` for incompatible roots or prefixes, or an unmatched unresolved `..` in the cleaned base.
11. r[std-path.lexical.relative-to.result] An empty relative result is `Path(".")`, and a Windows result retains a leading dot component when its first component contains `:`.
12. r[std-path.lexical.cost] These operations take work linear in input and output bytes, with an explicit component stack for cleanup and no input-controlled native recursion.

> **Why.** Explicit dialects let a tool inspect Windows paths on a POSIX
> host, following Python's pure path classes and Node's dialect modules.
> Prefix and component handling follows Rust's Windows paths; lexical
> cleanup follows Go's component-stack algorithm and relative-path protection.
> Normalization describes text, and can change what a symlink-containing
> path names.
