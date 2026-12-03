# Module `std.path.windows`

Pure Windows paths, whatever the host's dialect.

- [`MAIN_SEPARATOR`](#MAIN_SEPARATOR): The preferred separator of this explicit dialect.
- [`is_separator`](#is_separator): Whether the character is a separator in this dialect.
- [`components`](#components): Returns a lazy double-ended cursor over the path components.
- [`ancestors`](#ancestors): Returns the original path followed by its canonical parent chain.
- [`starts_with`](#starts_with): Whether base is a prefix of complete lexical components.
- [`ends_with`](#ends_with): Whether suffix is a suffix of complete lexical components.
- [`matches`](#matches): Whether the whole path fits a `glob!` pattern in this dialect, lexically, or the pattern's first fault.
- [`file_prefix`](#file_prefix): The file name before its first non-leading dot, or none without a file name.
- [`with_file_name`](#with_file_name): Returns a path with its file name replaced through the dialect joining rules.
- [`add_extension`](#add_extension): Appends an extension to the complete file name, accepting the extension text verbatim.
- [`is_absolute`](spec/std/path.md): re-export of `std.path_windows_internal.is_absolute`
- [`join`](spec/std/path.md): re-export of `std.path_windows_internal.join`
- [`parent`](spec/std/path.md): re-export of `std.path_windows_internal.parent`
- [`file_name`](spec/std/path.md): re-export of `std.path_windows_internal.file_name`
- [`extension`](spec/std/path.md): re-export of `std.path_windows_internal.extension`
- [`file_stem`](spec/std/path.md): re-export of `std.path_windows_internal.file_stem`
- [`with_extension`](spec/std/path.md): re-export of `std.path_windows_internal.with_extension`
- [`normalize`](spec/std/path.md): re-export of `std.path_windows_internal.normalize`
- [`strip_prefix`](spec/std/path.md): re-export of `std.path_windows_internal.strip_prefix`
- [`relative_to`](spec/std/path.md): re-export of `std.path_windows_internal.relative_to`

<a id="MAIN_SEPARATOR"></a>
## `MAIN_SEPARATOR`

```hd
pub let MAIN_SEPARATOR: char
```

The preferred separator of this explicit dialect.
See [std-path.separator.constants](../../../spec/std/path.md#r-std-path.separator.constants).

<a id="is_separator"></a>
## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Whether the character is a separator in this dialect.
See [std-path.separator.test](../../../spec/std/path.md#r-std-path.separator.test).

<a id="components"></a>
## `components`

```hd
pub fn components(path: Path) -> Components
```

Returns a lazy double-ended cursor over the path components.
See [std-path.components.iterator](../../../spec/std/path.md#r-std-path.components.iterator).

<a id="ancestors"></a>
## `ancestors`

```hd
pub fn ancestors(path: Path) -> Ancestors
```

Returns the original path followed by its canonical parent chain.
See [std-path.ancestors.iterator](../../../spec/std/path.md#r-std-path.ancestors.iterator).

<a id="starts_with"></a>
## `starts_with`

```hd
pub fn starts_with(path: Path, base: Path) -> bool
```

Whether base is a prefix of complete lexical components.
See [std-path.starts-with](../../../spec/std/path.md#r-std-path.starts-with).

<a id="ends_with"></a>
## `ends_with`

```hd
pub fn ends_with(path: Path, suffix: Path) -> bool
```

Whether suffix is a suffix of complete lexical components.
See [std-path.ends-with](../../../spec/std/path.md#r-std-path.ends-with).

<a id="matches"></a>
## `matches`

```hd
pub fn matches(path: Path, pattern: string) -> Result[bool, GlobError]
```

Whether the whole path fits a `glob!` pattern in this dialect, lexically, or the pattern's first fault.
See [std-path.matches.explicit](../../../spec/std/path.md#r-std-path.matches.explicit).

<a id="file_prefix"></a>
## `file_prefix`

```hd
pub fn file_prefix(path: Path) -> string?
```

The file name before its first non-leading dot, or none without a file name.
See [std-path.file-prefix.value](../../../spec/std/path.md#r-std-path.file-prefix.value).

<a id="with_file_name"></a>
## `with_file_name`

```hd
pub fn with_file_name(path: Path, name: string) -> Path
```

Returns a path with its file name replaced through the dialect joining rules.
See [std-path.with-file-name.value](../../../spec/std/path.md#r-std-path.with-file-name.value).

<a id="add_extension"></a>
## `add_extension`

```hd
pub fn add_extension(path: Path, extension: string) -> Path
```

Appends an extension to the complete file name, accepting the extension text verbatim.
See [std-path.add-extension.value](../../../spec/std/path.md#r-std-path.add-extension.value).

Reference: [std.path.windows](spec/std/path.md)
