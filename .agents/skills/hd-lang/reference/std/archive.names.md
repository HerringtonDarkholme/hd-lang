# Module `std.archive.names`

The destination checks that `tar` and `zip` share when they unpack entries under a directory.

## `local_parts`

```hd
pub fn local_parts(name: string) -> List[string]?
```

## `rooted`

```hd
pub fn rooted(text: string) -> bool
```

## `under`

```hd
pub fn under(dest: Path, parts: &List[string]) -> Path
```

## `make_parent`

```hd
pub fn make_parent!(dest: Path, parts: &List[string]) -> Result[void, FsError] $ FsWrite
```
