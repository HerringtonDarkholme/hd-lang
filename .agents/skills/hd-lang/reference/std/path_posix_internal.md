# Module `std.path_posix_internal`

Pure POSIX path operations, independent of the host's path dialect.

## Functions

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
- [`absolute_at`](#absolute_at)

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

<a id="absolute_at"></a>
## `absolute_at`

```hd
pub fn absolute_at(path: Path, base: Path) -> Path
```

