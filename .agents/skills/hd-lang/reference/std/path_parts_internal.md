# Module `std.path_parts_internal`

The component cursor that the path APIs share.

- [`Component`](#Component): One lexical path component, with UTF-8 text for prefixes and names.
- [`ranges`](#ranges)
- [`Components`](#Components): A lazy double-ended iterator over one path's lexical components.
- [`components`](#components)
- [`starts_with`](#starts_with)
- [`ends_with`](#ends_with)
- [`file_prefix`](#file_prefix)
- [`filename_parent`](#filename_parent)
- [`add_extension`](#add_extension)
- [`Ancestors`](#Ancestors): A lazy path/parent sequence sharing one canonical text after the first value.
- [`ancestors`](#ancestors)
- [`GlobPiece`](#GlobPiece)
- [`glob_component_matches`](#glob_component_matches)
- [`parse_glob_component`](#parse_glob_component)
- [`glob_matches`](#glob_matches)

<a id="Component"></a>
## `Component`

```hd
pub enum Component:
    Prefix(text: string)
    RootDir
    CurDir
    ParentDir
    Normal(text: string)
```

One lexical path component, with UTF-8 text for prefixes and names.
See [std-path.components.variants](spec/std/path.md#r-std-path.components.variants).

<a id="ranges"></a>
## `ranges`

```hd
pub fn ranges(
    text: string,
    start: usize,
    windows: bool,
    verbatim: bool,
    leading_dot: bool,
) -> List[(usize, usize)]
```

<a id="Components"></a>
## `Components`

```hd
pub struct Components:
    # private fields omitted
```

A lazy double-ended iterator over one path's lexical components.
See [std-path.components.iterator](spec/std/path.md#r-std-path.components.iterator).

<a id="components"></a>
## `components`

```hd
pub fn components(path: Path, windows: bool) -> Components
```

<a id="starts_with"></a>
## `starts_with`

```hd
pub fn starts_with(path: Path, base: Path, windows: bool) -> bool
```

<a id="ends_with"></a>
## `ends_with`

```hd
pub fn ends_with(path: Path, base: Path, windows: bool) -> bool
```

<a id="file_prefix"></a>
## `file_prefix`

```hd
pub fn file_prefix(path: Path, windows: bool) -> string?
```

<a id="filename_parent"></a>
## `filename_parent`

```hd
pub fn filename_parent(path: Path, windows: bool) -> Path?
```

<a id="add_extension"></a>
## `add_extension`

```hd
pub fn add_extension(path: Path, extension: string, windows: bool) -> Path
```

<a id="Ancestors"></a>
## `Ancestors`

```hd
pub struct Ancestors:
    # private fields omitted
```

A lazy path/parent sequence sharing one canonical text after the first value.
See [std-path.ancestors.iterator](spec/std/path.md#r-std-path.ancestors.iterator).

<a id="ancestors"></a>
## `ancestors`

```hd
pub fn ancestors(path: Path, windows: bool) -> Ancestors
```

<a id="GlobPiece"></a>
## `GlobPiece`

```hd
pub enum GlobPiece:
    Literal(char)
    One
    Many
    Class(negated: bool, ranges: List[(char, char)])
```

<a id="glob_component_matches"></a>
## `glob_component_matches`

```hd
pub fn glob_component_matches(pieces: List[GlobPiece], name: string) -> bool
```

<a id="parse_glob_component"></a>
## `parse_glob_component`

```hd
pub fn parse_glob_component(component: string) -> Result[List[GlobPiece], string]
```

<a id="glob_matches"></a>
## `glob_matches`

```hd
pub fn glob_matches(path: Path, pattern: string, windows: bool) -> bool
```

Reference: [std.path_parts_internal](spec/std/path.md)
