# Module `std.path_parts_internal`

The component cursor that the path APIs share.

## `Components`

```hd
pub struct Components:
    # private fields omitted
```

The iterator that `Path.components` returns: the pieces of a path, front to
back, or back to front with `.rev()`.

### Examples

```hd
use std.iter.DoubleEndedIterator
use std.path.{Component, Path}

last := Path("a/b/c").components().rev().next()
assert_equal(last, .Some(Component.Normal("c")))
```

## `Ancestors`

```hd
pub struct Ancestors:
    # private fields omitted
```

The iterator that `Path.ancestors` returns: the path, then its parent, and
so on up to the top.

### Examples

```hd
use std.path.Path

let mut count = 0
for _ in Path("a/b/c").ancestors():
    count += 1
assert_equal(count, 4)
```

## `GlobError`

```hd
pub struct GlobError:
    pub pos: usize
    pub message: string
```

Why a glob pattern was refused: `pos` is the byte offset where the fault
starts and `message` says what is wrong.

`Path.matches` returns it for a malformed pattern, and `std.fs.glob` wraps
it in an `FsError`.

### Examples

```hd
use std.path.{GlobError, Path}

assert_equal(Path("a").matches("x/[a"), .Err(GlobError { pos: 2, message: "unclosed [" }))
```

### `GlobError.pos`

```hd
pub pos: usize
```

The byte offset in the whole pattern: a class's `[`, or a backwards range's low end.

### `GlobError.message`

```hd
pub message: string
```

What is wrong: `unclosed [`, `empty class`, or `range LOW-HIGH runs backwards`.

## `Component`

```hd
pub enum Component:
    Prefix(text: string)
    RootDir
    CurDir
    ParentDir
    Normal(text: string)
```

One piece of a path, as `Path.components` yields it.

`Prefix` is a Windows drive or share such as `C:`, `RootDir` is the leading
separator, `CurDir` is `.`, `ParentDir` is `..`, and `Normal` is an ordinary
name. Match on it to treat each kind differently.

### Examples

```hd
use std.path.{Component, Path}

let mut names: List[string] = []
for part in Path("/a/../b").components():
    match part:
        .Normal(text) => names.push(text)
        _ => pass
assert_equal(&names, &["a", "b"])
```

## `GlobPiece`

```hd
pub enum GlobPiece:
    Literal(char)
    One
    Many
    Class(negated: bool, ranges: List[(char, char)])
```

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

## `components`

```hd
pub fn components(path: Path, windows: bool) -> Components
```

## `starts_with`

```hd
pub fn starts_with(path: Path, base: Path, windows: bool) -> bool
```

## `ends_with`

```hd
pub fn ends_with(path: Path, base: Path, windows: bool) -> bool
```

## `file_prefix`

```hd
pub fn file_prefix(path: Path, windows: bool) -> string?
```

## `filename_parent`

```hd
pub fn filename_parent(path: Path, windows: bool) -> Path?
```

## `add_extension`

```hd
pub fn add_extension(path: Path, extension: string, windows: bool) -> Path
```

## `ancestors`

```hd
pub fn ancestors(path: Path, windows: bool) -> Ancestors
```

## `glob_component_matches`

```hd
pub fn glob_component_matches(pieces: &List[GlobPiece], name: string) -> bool
```

## `parse_glob_component`

```hd
pub fn parse_glob_component(component: string, base: usize) -> Result[List[GlobPiece], GlobError]
```

## `glob_matches`

```hd
pub fn glob_matches(path: Path, pattern: string, windows: bool) -> Result[bool, GlobError]
```
