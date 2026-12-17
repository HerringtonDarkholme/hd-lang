# Module `std.path`

File system paths: `Path`, and the pure POSIX and Windows dialects.

## Structs

- [`Components`](spec/std/path.md#r-std-path.components.iterator): A lazy double-ended iterator over one path's lexical components.
- [`Ancestors`](spec/std/path.md#r-std-path.ancestors.iterator): A lazy path/parent sequence sharing one canonical text after the first value.
- [`GlobError`](spec/std/path.md#r-std-path.glob-error.decl): A malformed glob pattern: the byte offset in the pattern where the fault starts, and what it is.

## Enums

- [`Dialect`](#Dialect): An explicit lexical path dialect for deterministic filesystem providers.
- [`Component`](spec/std/path.md#r-std-path.components.variants): One lexical path component, with UTF-8 text for prefixes and names.

## Type Aliases

- [`Path`](#Path): A file system path whose lexical operations use the runtime host dialect.

## Functions

- [`absolute`](#absolute): Resolves a path against the covering Sys provider without filesystem access.
- [`main_separator`](#main_separator): The host's preferred separator, selected lazily for a portable module.
- [`is_separator`](#is_separator): Whether a character is a path separator in the host dialect.

<a id="Dialect"></a>
## `Dialect`

```hd
pub enum Dialect:
    Posix
    Windows
```

An explicit lexical path dialect for deterministic filesystem providers.
See [std-path.dialect.decl](spec/std/path.md#r-std-path.dialect.decl).

<a id="Path"></a>
## `Path`

```hd
pub type Path(string)
```

A file system path whose lexical operations use the runtime host dialect.
See [std-path.decl](spec/std/path.md#r-std-path.decl).

<a id="Path.components"></a>
### `Path.components`

```hd
pub fn components(&self) -> Components
```

Returns a lazy double-ended cursor over the path components.
See [std-path.components.iterator](spec/std/path.md#r-std-path.components.iterator).

<a id="Path.ancestors"></a>
### `Path.ancestors`

```hd
pub fn ancestors(&self) -> Ancestors
```

Returns the original path followed by its canonical parent chain.
See [std-path.ancestors.iterator](spec/std/path.md#r-std-path.ancestors.iterator).

<a id="Path.starts_with"></a>
### `Path.starts_with`

```hd
pub fn starts_with(&self, base: Path) -> bool
```

Whether base is a prefix of complete lexical components.
See [std-path.starts-with](spec/std/path.md#r-std-path.starts-with).

<a id="Path.ends_with"></a>
### `Path.ends_with`

```hd
pub fn ends_with(&self, suffix: Path) -> bool
```

Whether suffix is a suffix of complete lexical components.
See [std-path.ends-with](spec/std/path.md#r-std-path.ends-with).

<a id="Path.matches"></a>
### `Path.matches`

```hd
pub fn matches(&self, pattern: string) -> Result[bool, GlobError]
```

Whether the whole path fits a `glob!` pattern, lexically, with no file system access, or the pattern's first fault.
Example: `Path("src/a/b.hd").matches("src/**/*.hd")` is `.Ok(true)`; `Path("a").matches("x/[a")` is `.Err(GlobError { pos: 2, message: "unclosed [" })`.
See [std-path.matches.decl](spec/std/path.md#r-std-path.matches.decl).

<a id="Path.file_prefix"></a>
### `Path.file_prefix`

```hd
pub fn file_prefix(&self) -> string?
```

The file name before its first non-leading dot, or none without a file name.
See [std-path.file-prefix.value](spec/std/path.md#r-std-path.file-prefix.value).

<a id="Path.with_file_name"></a>
### `Path.with_file_name`

```hd
pub fn with_file_name(&self, name: string) -> Path
```

Returns a path with its file name replaced through the dialect joining rules.
See [std-path.with-file-name.value](spec/std/path.md#r-std-path.with-file-name.value).

<a id="Path.add_extension"></a>
### `Path.add_extension`

```hd
pub fn add_extension(&self, extension: string) -> Path
```

Appends an extension to the complete file name, accepting the extension text verbatim.
See [std-path.add-extension.value](spec/std/path.md#r-std-path.add-extension.value).

<a id="Path.join"></a>
### `Path.join`

```hd
pub fn join(&self, part: string) -> Path
```

Joins `part` using the host dialect’s prefix and root replacement rules.
See [std-path.join](spec/std/path.md#r-std-path.join).

<a id="Path.parent"></a>
### `Path.parent`

```hd
pub fn parent(&self) -> Path?
```

The path without its last component, in `.Some`, or `.None` when it has none.
See [std-path.parent](spec/std/path.md#r-std-path.parent).

<a id="Path.file_name"></a>
### `Path.file_name`

```hd
pub fn file_name(&self) -> string?
```

The path's last component, in `.Some`, or `.None` when it has none.
See [std-path.file-name](spec/std/path.md#r-std-path.file-name).

<a id="Path.extension"></a>
### `Path.extension`

```hd
pub fn extension(&self) -> string?
```

The text after the last dot of the file name, in `.Some`, or `.None`.
See [std-path.extension](spec/std/path.md#r-std-path.extension).

<a id="Path.file_stem"></a>
### `Path.file_stem`

```hd
pub fn file_stem(&self) -> string?
```

The file name without its extension, in `.Some`, or `.None` when there is no file name.
See [std-path.file-stem](spec/std/path.md#r-std-path.file-stem).

<a id="Path.with_extension"></a>
### `Path.with_extension`

```hd
pub fn with_extension(&self, extension: string) -> Path
```

The path with the extension of its file name replaced by `extension`, or removed when it is empty.
See [std-path.with-extension](spec/std/path.md#r-std-path.with-extension).

<a id="Path.is_absolute"></a>
### `Path.is_absolute`

```hd
pub fn is_absolute(&self) -> bool
```

Whether this path has an absolute root in the host dialect.
See [std-path.is-absolute](spec/std/path.md#r-std-path.is-absolute).

<a id="Path.normalize"></a>
### `Path.normalize`

```hd
pub fn normalize(&self) -> Path
```

Lexically collapses dot and parent components without filesystem access.
See [std-path.normalize](spec/std/path.md#r-std-path.normalize).

<a id="Path.strip_prefix"></a>
### `Path.strip_prefix`

```hd
pub fn strip_prefix(&self, base: Path) -> Path?
```

The suffix after a matching component prefix, preserving its written text.
See [std-path.strip-prefix](spec/std/path.md#r-std-path.strip-prefix).

<a id="Path.relative_to"></a>
### `Path.relative_to`

```hd
pub fn relative_to(&self, base: Path) -> Path?
```

A lexical relative path from base, or none for incompatible roots.
See [std-path.relative-to](spec/std/path.md#r-std-path.relative-to).

<a id="absolute"></a>
## `absolute`

```hd
pub fn absolute(path: Path) -> Result[Path, HostError] $ Sys
```

Resolves a path against the covering Sys provider without filesystem access.
See [std-path.absolute.decl](spec/std/path.md#r-std-path.absolute.decl).

<a id="main_separator"></a>
## `main_separator`

```hd
pub fn main_separator() -> char
```

The host's preferred separator, selected lazily for a portable module.
See [std-path.separator.runtime](spec/std/path.md#r-std-path.separator.runtime).

<a id="is_separator"></a>
## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Whether a character is a path separator in the host dialect.
See [std-path.separator.test](spec/std/path.md#r-std-path.separator.test).

Reference: [std.path](spec/std/path.md)
