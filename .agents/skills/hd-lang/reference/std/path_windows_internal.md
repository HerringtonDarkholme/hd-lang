# Module `std.path_windows_internal`

The Windows path prefix and component parser behind `std.path`.

## Structs

- [`Prefix`](#Prefix)

## Functions

- [`separator`](#separator)
- [`prefix`](#prefix)
- [`ranges`](#ranges)
- [`parts`](#parts)
- [`prefix_key`](#prefix_key)
- [`is_absolute`](#is_absolute)
- [`join`](#join)
- [`parent`](#parent)
- [`file_name`](#file_name)
- [`extension`](#extension)
- [`file_stem`](#file_stem)
- [`with_extension`](#with_extension)
- [`normalize`](#normalize)
- [`strip_prefix`](#strip_prefix)
- [`relative_to`](#relative_to)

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

<a id="join"></a>
## `join`

```hd
pub fn join(path: Path, part: string) -> Path
```

<a id="parent"></a>
## `parent`

```hd
pub fn parent(path: Path) -> Path?
```

<a id="file_name"></a>
## `file_name`

```hd
pub fn file_name(path: Path) -> string?
```

<a id="extension"></a>
## `extension`

```hd
pub fn extension(path: Path) -> string?
```

<a id="file_stem"></a>
## `file_stem`

```hd
pub fn file_stem(path: Path) -> string?
```

<a id="with_extension"></a>
## `with_extension`

```hd
pub fn with_extension(path: Path, value: string) -> Path
```

<a id="normalize"></a>
## `normalize`

```hd
pub fn normalize(path: Path) -> Path
```

<a id="strip_prefix"></a>
## `strip_prefix`

```hd
pub fn strip_prefix(path: Path, base: Path) -> Path?
```

<a id="relative_to"></a>
## `relative_to`

```hd
pub fn relative_to(path: Path, base: Path) -> Path?
```

