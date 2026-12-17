# Module `std.path`

File system paths: `Path`, and the pure POSIX and Windows dialects.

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

`impl Path`

<h3 id="Path.components"><code>pub fn components(&amp;self) -&gt; Components</code></h3>

Returns a lazy double-ended cursor over the path components.
See [std-path.components.iterator](spec/std/path.md#r-std-path.components.iterator).

<h3 id="Path.ancestors"><code>pub fn ancestors(&amp;self) -&gt; Ancestors</code></h3>

Returns the original path followed by its canonical parent chain.
See [std-path.ancestors.iterator](spec/std/path.md#r-std-path.ancestors.iterator).

<h3 id="Path.starts_with"><code>pub fn starts_with(&amp;self, base: Path) -&gt; bool</code></h3>

Whether base is a prefix of complete lexical components.
See [std-path.starts-with](spec/std/path.md#r-std-path.starts-with).

<h3 id="Path.ends_with"><code>pub fn ends_with(&amp;self, suffix: Path) -&gt; bool</code></h3>

Whether suffix is a suffix of complete lexical components.
See [std-path.ends-with](spec/std/path.md#r-std-path.ends-with).

<h3 id="Path.matches"><code>pub fn matches(&amp;self, pattern: string) -&gt; Result[bool, GlobError]</code></h3>

Whether the whole path fits a `glob!` pattern, lexically, with no file system access, or the pattern's first fault.
Example: `Path("src/a/b.hd").matches("src/**/*.hd")` is `.Ok(true)`; `Path("a").matches("x/[a")` is `.Err(GlobError { pos: 2, message: "unclosed [" })`.
See [std-path.matches.decl](spec/std/path.md#r-std-path.matches.decl).

<h3 id="Path.file_prefix"><code>pub fn file_prefix(&amp;self) -&gt; string?</code></h3>

The file name before its first non-leading dot, or none without a file name.
See [std-path.file-prefix.value](spec/std/path.md#r-std-path.file-prefix.value).

<h3 id="Path.with_file_name"><code>pub fn with_file_name(&amp;self, name: string) -&gt; Path</code></h3>

Returns a path with its file name replaced through the dialect joining rules.
See [std-path.with-file-name.value](spec/std/path.md#r-std-path.with-file-name.value).

<h3 id="Path.add_extension"><code>pub fn add_extension(&amp;self, extension: string) -&gt; Path</code></h3>

Appends an extension to the complete file name, accepting the extension text verbatim.
See [std-path.add-extension.value](spec/std/path.md#r-std-path.add-extension.value).

<h3 id="Path.join"><code>pub fn join(&amp;self, part: string) -&gt; Path</code></h3>

Joins `part` using the host dialect’s prefix and root replacement rules.
See [std-path.join](spec/std/path.md#r-std-path.join).

<h3 id="Path.parent"><code>pub fn parent(&amp;self) -&gt; Path?</code></h3>

The path without its last component, in `.Some`, or `.None` when it has none.
See [std-path.parent](spec/std/path.md#r-std-path.parent).

<h3 id="Path.file_name"><code>pub fn file_name(&amp;self) -&gt; string?</code></h3>

The path's last component, in `.Some`, or `.None` when it has none.
See [std-path.file-name](spec/std/path.md#r-std-path.file-name).

<h3 id="Path.extension"><code>pub fn extension(&amp;self) -&gt; string?</code></h3>

The text after the last dot of the file name, in `.Some`, or `.None`.
See [std-path.extension](spec/std/path.md#r-std-path.extension).

<h3 id="Path.file_stem"><code>pub fn file_stem(&amp;self) -&gt; string?</code></h3>

The file name without its extension, in `.Some`, or `.None` when there is no file name.
See [std-path.file-stem](spec/std/path.md#r-std-path.file-stem).

<h3 id="Path.with_extension"><code>pub fn with_extension(&amp;self, extension: string) -&gt; Path</code></h3>

The path with the extension of its file name replaced by `extension`, or removed when it is empty.
See [std-path.with-extension](spec/std/path.md#r-std-path.with-extension).

<h3 id="Path.is_absolute"><code>pub fn is_absolute(&amp;self) -&gt; bool</code></h3>

Whether this path has an absolute root in the host dialect.
See [std-path.is-absolute](spec/std/path.md#r-std-path.is-absolute).

<h3 id="Path.normalize"><code>pub fn normalize(&amp;self) -&gt; Path</code></h3>

Lexically collapses dot and parent components without filesystem access.
See [std-path.normalize](spec/std/path.md#r-std-path.normalize).

<h3 id="Path.strip_prefix"><code>pub fn strip_prefix(&amp;self, base: Path) -&gt; Path?</code></h3>

The suffix after a matching component prefix, preserving its written text.
See [std-path.strip-prefix](spec/std/path.md#r-std-path.strip-prefix).

<h3 id="Path.relative_to"><code>pub fn relative_to(&amp;self, base: Path) -&gt; Path?</code></h3>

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

## Structs

- [`Components`](spec/std/path.md#r-std-path.components.iterator): A lazy double-ended iterator over one path's lexical components.
- [`Ancestors`](spec/std/path.md#r-std-path.ancestors.iterator): A lazy path/parent sequence sharing one canonical text after the first value.
- [`GlobError`](spec/std/path.md#r-std-path.glob-error.decl): A malformed glob pattern: the byte offset in the pattern where the fault starts, and what it is.

## Enums

- [`Component`](spec/std/path.md#r-std-path.components.variants): One lexical path component, with UTF-8 text for prefixes and names.

Reference: [std.path](spec/std/path.md)
