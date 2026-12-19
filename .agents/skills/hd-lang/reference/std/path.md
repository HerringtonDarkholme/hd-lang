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

<a id="Path"></a>
## `Path`

```hd
pub type Path(string)
```

A file system path whose lexical operations use the runtime host dialect.

`impl Path`

<h3 id="Path.components"><code>pub fn components(&amp;self) -&gt; Components</code></h3>

Returns a lazy double-ended cursor over the path components.

<h3 id="Path.ancestors"><code>pub fn ancestors(&amp;self) -&gt; Ancestors</code></h3>

Returns the original path followed by its canonical parent chain.

<h3 id="Path.starts_with"><code>pub fn starts_with(&amp;self, base: Path) -&gt; bool</code></h3>

Whether base is a prefix of complete lexical components.

<h3 id="Path.ends_with"><code>pub fn ends_with(&amp;self, suffix: Path) -&gt; bool</code></h3>

Whether suffix is a suffix of complete lexical components.

<h3 id="Path.matches"><code>pub fn matches(&amp;self, pattern: string) -&gt; Result[bool, GlobError]</code></h3>

Whether the whole path fits a `glob!` pattern, lexically, with no file system access, or the pattern's first fault.
Example: `Path("src/a/b.hd").matches("src/**/*.hd")` is `.Ok(true)`; `Path("a").matches("x/[a")` is `.Err(GlobError { pos: 2, message: "unclosed [" })`.

<h3 id="Path.file_prefix"><code>pub fn file_prefix(&amp;self) -&gt; string?</code></h3>

The file name before its first non-leading dot, or none without a file name.

<h3 id="Path.with_file_name"><code>pub fn with_file_name(&amp;self, name: string) -&gt; Path</code></h3>

Returns a path with its file name replaced through the dialect joining rules.

<h3 id="Path.add_extension"><code>pub fn add_extension(&amp;self, extension: string) -&gt; Path</code></h3>

Appends an extension to the complete file name, accepting the extension text verbatim.

<h3 id="Path.join"><code>pub fn join(&amp;self, part: string) -&gt; Path</code></h3>

Joins `part` using the host dialect’s prefix and root replacement rules.

<h3 id="Path.parent"><code>pub fn parent(&amp;self) -&gt; Path?</code></h3>

The path without its last component, in `.Some`, or `.None` when it has none.

<h3 id="Path.file_name"><code>pub fn file_name(&amp;self) -&gt; string?</code></h3>

The path's last component, in `.Some`, or `.None` when it has none.

<h3 id="Path.extension"><code>pub fn extension(&amp;self) -&gt; string?</code></h3>

The text after the last dot of the file name, in `.Some`, or `.None`.

<h3 id="Path.file_stem"><code>pub fn file_stem(&amp;self) -&gt; string?</code></h3>

The file name without its extension, in `.Some`, or `.None` when there is no file name.

<h3 id="Path.with_extension"><code>pub fn with_extension(&amp;self, extension: string) -&gt; Path</code></h3>

The path with the extension of its file name replaced by `extension`, or removed when it is empty.

<h3 id="Path.is_absolute"><code>pub fn is_absolute(&amp;self) -&gt; bool</code></h3>

Whether this path has an absolute root in the host dialect.

<h3 id="Path.normalize"><code>pub fn normalize(&amp;self) -&gt; Path</code></h3>

Lexically collapses dot and parent components without filesystem access.

<h3 id="Path.strip_prefix"><code>pub fn strip_prefix(&amp;self, base: Path) -&gt; Path?</code></h3>

The suffix after a matching component prefix, preserving its written text.

<h3 id="Path.relative_to"><code>pub fn relative_to(&amp;self, base: Path) -&gt; Path?</code></h3>

A lexical relative path from base, or none for incompatible roots.

<a id="absolute"></a>
## `absolute`

```hd
pub fn absolute(path: Path) -> Result[Path, HostError] $ Sys
```

Resolves a path against the covering Sys provider without filesystem access.

<a id="main_separator"></a>
## `main_separator`

```hd
pub fn main_separator() -> char
```

The host's preferred separator, selected lazily for a portable module.

<a id="is_separator"></a>
## `is_separator`

```hd
pub fn is_separator(value: char) -> bool
```

Whether a character is a path separator in the host dialect.

## Structs

- [`Components`](https://herringtondarkholme.github.io/hd-lang/std/path.html#Components): A lazy double-ended iterator over one path's lexical components.
- [`Ancestors`](https://herringtondarkholme.github.io/hd-lang/std/path.html#Ancestors): A lazy path/parent sequence sharing one canonical text after the first value.
- [`GlobError`](https://herringtondarkholme.github.io/hd-lang/std/path.html#GlobError): A malformed glob pattern: the byte offset in the pattern where the fault starts, and what it is.

## Enums

- [`Component`](https://herringtondarkholme.github.io/hd-lang/std/path.html#Component): One lexical path component, with UTF-8 text for prefixes and names.

Reference: [std.path](https://herringtondarkholme.github.io/hd-lang/std/path.html)
