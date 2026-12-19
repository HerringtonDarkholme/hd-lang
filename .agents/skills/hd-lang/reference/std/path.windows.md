# Module `std.path.windows`

Pure Windows paths, whatever the host's dialect.

<a id="is_separator"></a>
## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Whether the character is a separator in this dialect.

<a id="components"></a>
## `components`

```hd
pub fn components(path: Path) -> Components
```

Returns a lazy double-ended cursor over the path components.

<a id="ancestors"></a>
## `ancestors`

```hd
pub fn ancestors(path: Path) -> Ancestors
```

Returns the original path followed by its canonical parent chain.

<a id="starts_with"></a>
## `starts_with`

```hd
pub fn starts_with(path: Path, base: Path) -> bool
```

Whether base is a prefix of complete lexical components.

<a id="ends_with"></a>
## `ends_with`

```hd
pub fn ends_with(path: Path, suffix: Path) -> bool
```

Whether suffix is a suffix of complete lexical components.

<a id="matches"></a>
## `matches`

```hd
pub fn matches(path: Path, pattern: string) -> Result[bool, GlobError]
```

Whether the whole path fits a `glob!` pattern in this dialect, lexically, or the pattern's first fault.

<a id="file_prefix"></a>
## `file_prefix`

```hd
pub fn file_prefix(path: Path) -> string?
```

The file name before its first non-leading dot, or none without a file name.

<a id="with_file_name"></a>
## `with_file_name`

```hd
pub fn with_file_name(path: Path, name: string) -> Path
```

Returns a path with its file name replaced through the dialect joining rules.

<a id="add_extension"></a>
## `add_extension`

```hd
pub fn add_extension(path: Path, extension: string) -> Path
```

Appends an extension to the complete file name, accepting the extension text verbatim.

<a id="MAIN_SEPARATOR"></a>
## `MAIN_SEPARATOR`

```hd
pub let MAIN_SEPARATOR: char
```

The preferred separator of this explicit dialect.

## Functions

- [`is_absolute`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#is_absolute)
- [`join`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#join)
- [`parent`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#parent)
- [`file_name`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#file_name)
- [`extension`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#extension)
- [`file_stem`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#file_stem)
- [`with_extension`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#with_extension)
- [`normalize`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#normalize)
- [`strip_prefix`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#strip_prefix)
- [`relative_to`](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html#relative_to)

Reference: [std.path.windows](https://herringtondarkholme.github.io/hd-lang/std/path/windows.html)
