# Module `std.archive.names`

The destination checks that `tar` and `zip` share when they unpack entries under a directory.

## Functions

- [`local_parts`](#local_parts)
- [`rooted`](#rooted)
- [`under`](#under)
- [`make_parent`](#make_parent)

<a id="local_parts"></a>
## `local_parts`

```hd
pub fn local_parts(name: string) -> List[string]?
```

<a id="rooted"></a>
## `rooted`

```hd
pub fn rooted(text: string) -> bool
```

<a id="under"></a>
## `under`

```hd
pub fn under(dest: Path, parts: &List[string]) -> Path
```

<a id="make_parent"></a>
## `make_parent`

```hd
pub fn make_parent!(dest: Path, parts: &List[string]) -> Result[void, FsError] $ FsWrite
```

