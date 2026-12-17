# Module `std.text`

Text: the `string` methods, `join`, and `StringBuilder`.

<a id="r"></a>
## `r`

```hd
pub fn r(t: Template[*dyn Display]) -> string
```

The standard string prefix: raw text with the values' `Display` text interpolated, as in `r"cost $5"`.
See [std-text.prefix.std.r.reference-values](spec/std/text.md#r-std-text.prefix.std.r.reference-values).

<a id="interpolate"></a>
## `interpolate`

```hd
pub fn interpolate[T < Display](t: Template[T]) -> string
```

Joins a template's pieces with the `Display` text of each value, which every literal function uses.
See [std-text.prefix-helper.interpolate](spec/std/text.md#r-std-text.prefix-helper.interpolate).

<a id="EscapeError"></a>
## `EscapeError`

```hd
pub struct EscapeError:
    pub position: usize
```

A template expression that is not well formed, at a byte position.
See [std-text.prefix-helper.escape-error-value](spec/std/text.md#r-std-text.prefix-helper.escape-error-value).

<a id="EscapeError.position"></a>
### `EscapeError.position`

```hd
pub position: usize
```

The byte offset of the first character that makes the expression malformed.
See [std-text.prefix-helper.escape-error-value](spec/std/text.md#r-std-text.prefix-helper.escape-error-value).

<a id="process_escapes"></a>
## `process_escapes`

```hd
pub fn process_escapes(text: string) -> Result[string, EscapeError]
```

Reads one template expression's escapes: `\n`, `\t`, `\r`, `\u{...}`, `\"`, `\$`, `\\`, `\{`, and `\}`.
See [std-text.prefix-helper.escapes](spec/std/text.md#r-std-text.prefix-helper.escapes).

<a id="Utf8Error"></a>
## `Utf8Error`

```hd
pub enum Utf8Error:
    InvalidSequence(position: usize)
    Truncated(position: usize)
```

A malformed byte sequence given to `string::from_utf8`.
See [std-text.utf8.error.declared-positions](spec/std/text.md#r-std-text.utf8.error.declared-positions).

<a id="Parse"></a>
## `Parse`

```hd
pub trait Parse:
    type Error
    fn parse(text: string) -> Result[Self, Self::Error]
```

A type that reads itself from text: `parse` builds a `Self` from the whole text, or an `Error`.
See [std-text.parse.trait](spec/std/text.md#r-std-text.parse.trait).

<a id="ParseBoolError"></a>
## `ParseBoolError`

```hd
pub enum ParseBoolError:
    Invalid
```

Why `bool` text was refused: it was neither `true` nor `false`.
See [std-text.parse.bool](spec/std/text.md#r-std-text.parse.bool).

<a id="ParseCharError"></a>
## `ParseCharError`

```hd
pub enum ParseCharError:
    Empty
    TooMany
```

Why `char` text was refused: it was empty or held more than one character.
See [std-text.parse.char](spec/std/text.md#r-std-text.parse.char).

<a id="StringBuilder"></a>
## `StringBuilder`

```hd
pub struct StringBuilder:
    # private fields omitted
```

Joins many pieces of text by pushing them, cheaper than repeated concatenation.
See [std-text.builder.decl-struct](spec/std/text.md#r-std-text.builder.decl-struct).

`impl StringBuilder`

<h3 id="StringBuilder.new"><code>pub fn new() -&gt; *mut StringBuilder</code></h3>

Returns an empty builder, a new object that `push` changes.
See [std-text.builder.new-ref](spec/std/text.md#r-std-text.builder.new-ref).

<h3 id="StringBuilder.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; *mut StringBuilder</code></h3>

Returns an empty builder with room for at least `capacity` UTF-8 bytes.
See [std-text.builder.with-capacity](spec/std/text.md#r-std-text.builder.with-capacity).

<h3 id="StringBuilder.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of bytes the current storage can hold before growing.
See [std-text.builder.capacity](spec/std/text.md#r-std-text.builder.capacity).

<h3 id="StringBuilder.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Releases excess storage without changing the current text.
See [std-text.builder.shrink-to-fit](spec/std/text.md#r-std-text.builder.shrink-to-fit).

<h3 id="StringBuilder.push"><code>pub fn push(&amp;mut self, text: string) -&gt; void</code></h3>

Appends `text` to the builder.
See [std-text.builder.push-local](spec/std/text.md#r-std-text.builder.push-local).

<h3 id="StringBuilder.push_char"><code>pub fn push_char(&amp;mut self, c: char) -&gt; void</code></h3>

Appends the character `c` to the builder.
See [std-text.builder.push-char-local](spec/std/text.md#r-std-text.builder.push-char-local).

<h3 id="StringBuilder.push_ascii"><code>pub fn push_ascii(&amp;mut self, byte: u8) -&gt; void</code></h3>

Appends the ASCII byte `byte`. A byte of 128 or more panics.
See [std-text.builder.push-ascii-local](spec/std/text.md#r-std-text.builder.push-ascii-local).

<h3 id="StringBuilder.reserve"><code>pub fn reserve(&amp;mut self, count: usize) -&gt; void</code></h3>

Makes room for at least `count` more bytes and appends nothing.
See [std-text.builder.reserve-local](spec/std/text.md#r-std-text.builder.reserve-local).

<h3 id="StringBuilder.truncate"><code>pub fn truncate(&amp;mut self, length: usize) -&gt; void</code></h3>

Removes bytes after a scalar boundary, retaining capacity; a larger length changes nothing.
See [std-text.builder.truncate](spec/std/text.md#r-std-text.builder.truncate).

<h3 id="StringBuilder.pop"><code>pub fn pop(&amp;mut self) -&gt; char?</code></h3>

Removes and returns the last scalar, or none when empty, retaining capacity.
See [std-text.builder.pop](spec/std/text.md#r-std-text.builder.pop).

<h3 id="StringBuilder.insert"><code>pub fn insert(&amp;mut self, index: usize, value: char) -&gt; void</code></h3>

Inserts a scalar at a byte boundary, shifting the suffix once.
See [std-text.builder.insert](spec/std/text.md#r-std-text.builder.insert).

<h3 id="StringBuilder.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Empties the builder while retaining its allocated capacity.
See [std-text.builder.clear](spec/std/text.md#r-std-text.builder.clear).

<h3 id="StringBuilder.build"><code>pub fn build(&amp;mut self) -&gt; string</code></h3>

Returns every text pushed since the builder was made or last built, in push order, joined with nothing between, and empties the builder.
See [std-text.builder.build-local](spec/std/text.md#r-std-text.builder.build-local).

<h3 id="StringBuilder.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the builder's length in bytes.
See [std-text.builder.len](spec/std/text.md#r-std-text.builder.len).

<h3 id="StringBuilder.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Returns whether the builder holds no text.
See [std-text.builder.len](spec/std/text.md#r-std-text.builder.len).

<h3 id="StringBuilder.insert_str"><code>pub fn insert_str(&amp;mut self, index: usize, text: string) -&gt; void</code></h3>

Inserts `text` at a byte boundary, shifting the suffix once.
See [std-text.builder.insert-str](spec/std/text.md#r-std-text.builder.insert-str).

<h3 id="StringBuilder.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; char</code></h3>

Removes and returns the scalar that starts at byte `index`.
See [std-text.builder.remove](spec/std/text.md#r-std-text.builder.remove).

<h3 id="StringBuilder.retain"><code>pub fn retain[F &lt; FnMut(char) -&gt; bool](&amp;mut self, keep: F) -&gt; void</code></h3>

Keeps only the scalars `keep` accepts, in one pass.
See [std-text.builder.retain](spec/std/text.md#r-std-text.builder.retain).

<h3 id="StringBuilder.drain"><code>pub fn drain(&amp;mut self, range: Range[usize]) -&gt; Chars</code></h3>

Removes the bytes in `range` and iterates their scalars.
See [std-text.builder.drain](spec/std/text.md#r-std-text.builder.drain).

<h3 id="StringBuilder.replace_range"><code>pub fn replace_range(&amp;mut self, range: Range[usize], text: string) -&gt; void</code></h3>

Replaces the bytes in `range` with `text`, shifting the suffix once.
See [std-text.builder.replace-range](spec/std/text.md#r-std-text.builder.replace-range).

<h3 id="StringBuilder.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; string</code></h3>

Removes the bytes from `at` on and returns them as a string.
See [std-text.builder.split-off](spec/std/text.md#r-std-text.builder.split-off).

<a id="Split"></a>
## `Split`

```hd
pub struct Split:
    # private fields omitted
```

A lazy cursor over the pieces from `string.split`.
See [std-text.string.split.iterator](spec/std/text.md#r-std-text.string.split.iterator).

<a id="RSplit"></a>
## `RSplit`

```hd
pub struct RSplit:
    # private fields omitted
```

A lazy cursor over pieces from the end of a string.
See [std-text.rsplit.decl](spec/std/text.md#r-std-text.rsplit.decl).

<a id="SplitTerminator"></a>
## `SplitTerminator`

```hd
pub struct SplitTerminator:
    # private fields omitted
```

A split cursor that omits its final empty piece.
See [std-text.split-terminator.decl](spec/std/text.md#r-std-text.split-terminator.decl).

<a id="MatchIndices"></a>
## `MatchIndices`

```hd
pub struct MatchIndices:
    # private fields omitted
```

A lazy cursor over literal match byte offsets and source views.
See [std-text.match-indices.decl](spec/std/text.md#r-std-text.match-indices.decl).

<a id="Matches"></a>
## `Matches`

```hd
pub struct Matches:
    # private fields omitted
```

A lazy cursor over non-overlapping literal source views.
See [std-text.matches.decl](spec/std/text.md#r-std-text.matches.decl).

<a id="Lines"></a>
## `Lines`

```hd
pub struct Lines:
    # private fields omitted
```

A lazy cursor over the lines from `string.lines`.
See [std-text.string.lines.iterator](spec/std/text.md#r-std-text.string.lines.iterator).

<a id="SplitWhitespace"></a>
## `SplitWhitespace`

```hd
pub struct SplitWhitespace:
    # private fields omitted
```

A lazy cursor over the Unicode whitespace-separated words of a string.
See [std-text.split-whitespace.iterator](spec/std/text.md#r-std-text.split-whitespace.iterator).

<a id="Chars"></a>
## `Chars`

```hd
pub struct Chars:
    # private fields omitted
```

The cursor of a string's `chars`: its characters in order.
See [module.string.chars](spec/lang/10-modules.md#r-module.string.chars).

`impl Chars`

<h3 id="Chars.rev"><code>pub fn rev(self) -&gt; Rev[Self, char]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="CharIndices"></a>
## `CharIndices`

```hd
pub struct CharIndices:
    # private fields omitted
```

The cursor of a string's `char_indices`: `(byte offset, character)` pairs in order.
See [module.string.char-indices](spec/lang/10-modules.md#r-module.string.char-indices).

`impl CharIndices`

<h3 id="CharIndices.rev"><code>pub fn rev(self) -&gt; Rev[Self, (usize, char)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="Bytes"></a>
## `Bytes`

```hd
pub struct Bytes:
    # private fields omitted
```

The cursor of a string's `bytes`: its bytes in order.
See [module.string.bytes](spec/lang/10-modules.md#r-module.string.bytes).

`impl Bytes`

<h3 id="Bytes.rev"><code>pub fn rev(self) -&gt; Rev[Self, u8]</code></h3>

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="SplitInclusive"></a>
## `SplitInclusive`

```hd
pub struct SplitInclusive:
    # private fields omitted
```

A split cursor whose pieces keep their separator.
See [std-text.split-inclusive.decl](spec/std/text.md#r-std-text.split-inclusive.decl).

<a id="RMatchIndices"></a>
## `RMatchIndices`

```hd
pub struct RMatchIndices:
    # private fields omitted
```

A lazy cursor over literal match byte offsets and views, from the end.
See [std-text.rmatch-indices.decl](spec/std/text.md#r-std-text.rmatch-indices.decl).

<a id="RMatches"></a>
## `RMatches`

```hd
pub struct RMatches:
    # private fields omitted
```

A lazy cursor over non-overlapping literal source views, from the end.
See [std-text.rmatches.decl](spec/std/text.md#r-std-text.rmatches.decl).

<a id="EncodeUtf16"></a>
## `EncodeUtf16`

```hd
pub struct EncodeUtf16:
    # private fields omitted
```

The cursor of a string's `encode_utf16`: its UTF-16 code units in order.
See [std-text.utf8.encode-utf16](spec/std/text.md#r-std-text.utf8.encode-utf16).

<a id="string"></a>
## `string`

```hd
impl string
```

<h3 id="string.to_utf8"><code>pub fn to_utf8(self) -&gt; List[u8]</code></h3>

Returns the string's bytes as a new list.
See [std-text.utf8.round-trip](spec/std/text.md#r-std-text.utf8.round-trip).

<h3 id="string.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of bytes in the string.
See [ilt-in-methods](spec/lang/10-modules.md#built-in-methods).

<h3 id="string.parse"><code>pub fn parse[T &lt; Parse](self) -&gt; Result[T, T::Error]</code></h3>

Reads the whole string as a `T` through `T::parse`.
See [std-text.parse.method](spec/std/text.md#r-std-text.parse.method).

<h3 id="string.chars"><code>pub fn chars(self) -&gt; Chars</code></h3>

Iterates the string's characters, one Unicode scalar value at a time.
See [module.string.chars](spec/lang/10-modules.md#r-module.string.chars).

<h3 id="string.char_indices"><code>pub fn char_indices(self) -&gt; CharIndices</code></h3>

Iterates `(byte offset, character)` pairs, one per character.
See [module.string.char-indices](spec/lang/10-modules.md#r-module.string.char-indices).

<h3 id="string.bytes"><code>pub fn bytes(self) -&gt; Bytes</code></h3>

Iterates the string's bytes, one `u8` at a time.
See [module.string.bytes](spec/lang/10-modules.md#r-module.string.bytes).

<h3 id="string.slice"><code>pub fn slice(self, start: usize, end: usize) -&gt; string</code></h3>

Returns the characters from byte offset `start` up to `end`, sharing the string's bytes.
See [module.string.slice](spec/lang/10-modules.md#r-module.string.slice).

<h3 id="string.is_char_boundary"><code>pub fn is_char_boundary(&amp;self, index: usize) -&gt; bool</code></h3>

Whether index is a UTF-8 scalar boundary, including the end of the string.
See [std-text.boundary.public](spec/std/text.md#r-std-text.boundary.public).

<h3 id="string.get"><code>pub fn get(self, start: usize, end: usize) -&gt; string?</code></h3>

Returns a shared byte-range view, or none for reversed, out-of-range, or non-boundary offsets.
See [std-text.get.decl](spec/std/text.md#r-std-text.get.decl).

<h3 id="string.split_at"><code>pub fn split_at(self, index: usize) -&gt; (string, string)</code></h3>

Splits into two shared views at a scalar boundary, panicking for an invalid offset.
See [std-text.split-at.decl](spec/std/text.md#r-std-text.split-at.decl).

<h3 id="string.is_ascii"><code>pub fn is_ascii(&amp;self) -&gt; bool</code></h3>

Whether every byte is ASCII, with the empty string included.
See [std-text.ascii.test](spec/std/text.md#r-std-text.ascii.test).

<h3 id="string.to_ascii_lowercase"><code>pub fn to_ascii_lowercase(self) -&gt; string</code></h3>

Converts only ASCII uppercase letters, preserving all other UTF-8 bytes.
See [std-text.ascii.lower](spec/std/text.md#r-std-text.ascii.lower).

<h3 id="string.to_ascii_uppercase"><code>pub fn to_ascii_uppercase(self) -&gt; string</code></h3>

Converts only ASCII lowercase letters, preserving all other UTF-8 bytes.
See [std-text.ascii.upper](spec/std/text.md#r-std-text.ascii.upper).

<h3 id="string.eq_ignore_ascii_case"><code>pub fn eq_ignore_ascii_case(&amp;self, other: string) -&gt; bool</code></h3>

Compares bytes after folding ASCII letters, with non-ASCII bytes unchanged.
See [std-text.ascii.eq](spec/std/text.md#r-std-text.ascii.eq).

<h3 id="string.escape_debug"><code>pub fn escape_debug(self) -&gt; string</code></h3>

Returns the text as `Debug` writes it, without the outer quotes.
Example: `"tab\there".escape_debug() == "tab\\there"`.
See [std-text.escape.debug](spec/std/text.md#r-std-text.escape.debug).

<h3 id="string.escape_default"><code>pub fn escape_default(self) -&gt; string</code></h3>

Escapes everything outside printable ASCII, Rust's `escape_default`: `\t`, `\r`, `\n`, `\'`, `\"` and `\\`, other scalars as `\u{hex}`.
Example: `"é\n".escape_default() == "\\u{e9}\\n"`.
See [std-text.escape.default](spec/std/text.md#r-std-text.escape.default).

<h3 id="string.from_utf8"><code>pub fn from_utf8(bytes: List[u8]) -&gt; Result[string, Utf8Error]</code></h3>

Decodes well-formed UTF-8 bytes into a string, or the first malformed sequence.
See [std-text.utf8.round-trip](spec/std/text.md#r-std-text.utf8.round-trip).

<h3 id="string.from_utf8_lossy"><code>pub fn from_utf8_lossy(bytes: List[u8]) -&gt; string</code></h3>

Decodes UTF-8, replacing each malformed sequence with U+FFFD as Rust does.
See [std-text.utf8.from-utf8-lossy](spec/std/text.md#r-std-text.utf8.from-utf8-lossy).

<h3 id="string.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the string has no characters.
See [std-text.more.is-empty](spec/std/text.md#r-std-text.more.is-empty).

<h3 id="string.starts_with"><code>pub fn starts_with(&amp;self, prefix: string) -&gt; bool</code></h3>

True when the string begins with `prefix`.
See [std-text.string.starts-with](spec/std/text.md#r-std-text.string.starts-with).

<h3 id="string.ends_with"><code>pub fn ends_with(&amp;self, suffix: string) -&gt; bool</code></h3>

True when the string ends with `suffix`.
See [std-text.more.ends-with](spec/std/text.md#r-std-text.more.ends-with).

<h3 id="string.contains"><code>pub fn contains(&amp;self, needle: string) -&gt; bool</code></h3>

True when `needle` occurs in the string.
See [std-text.more.contains](spec/std/text.md#r-std-text.more.contains).

<h3 id="string.find"><code>pub fn find(&amp;self, needle: string) -&gt; usize?</code></h3>

Returns the byte offset of the first occurrence of `needle`, in `.Some`, or `.None`.
See [std-text.more.find](spec/std/text.md#r-std-text.more.find).

<h3 id="string.rfind"><code>pub fn rfind(&amp;self, needle: string) -&gt; usize?</code></h3>

Returns the byte offset of the last occurrence of `needle`, in `.Some`, or `.None`.
See [std-text.rfind](spec/std/text.md#r-std-text.rfind).

<h3 id="string.splitn"><code>pub fn splitn(self, separator: string, n: usize) -&gt; List[string]</code></h3>

Splits at the first `n - 1` occurrences of `separator`; the last piece holds the rest.
See [std-text.splitn](spec/std/text.md#r-std-text.splitn).

<h3 id="string.split"><code>pub fn split(self, separator: string) -&gt; Split</code></h3>

Splits the string around each occurrence of `separator`, in order.
See [std-text.string.split](spec/std/text.md#r-std-text.string.split).

<h3 id="string.rsplit"><code>pub fn rsplit(self, separator: string) -&gt; RSplit</code></h3>

Splits from the end, preserving the same empty-separator scalar convention as split.
See [std-text.rsplit.decl](spec/std/text.md#r-std-text.rsplit.decl).

<h3 id="string.rsplitn"><code>pub fn rsplitn(self, separator: string, n: usize) -&gt; List[string]</code></h3>

Returns at most n pieces from the end; the final piece holds the remaining prefix.
See [std-text.rsplitn.decl](spec/std/text.md#r-std-text.rsplitn.decl).

<h3 id="string.rsplit_once"><code>pub fn rsplit_once(self, separator: string) -&gt; (string, string)?</code></h3>

Splits around the last occurrence of a literal separator.
See [std-text.rsplit-once.decl](spec/std/text.md#r-std-text.rsplit-once.decl).

<h3 id="string.split_terminator"><code>pub fn split_terminator(self, separator: string) -&gt; SplitTerminator</code></h3>

Splits in source order, omitting the final empty piece.
See [std-text.split-terminator.decl](spec/std/text.md#r-std-text.split-terminator.decl).

<h3 id="string.matches"><code>pub fn matches(self, needle: string) -&gt; Matches</code></h3>

Returns non-overlapping literal matches in source order.
See [std-text.matches.decl](spec/std/text.md#r-std-text.matches.decl).

<h3 id="string.match_indices"><code>pub fn match_indices(self, needle: string) -&gt; MatchIndices</code></h3>

Returns byte offsets and views of non-overlapping literal matches.
See [std-text.match-indices.decl](spec/std/text.md#r-std-text.match-indices.decl).

<h3 id="string.replace"><code>pub fn replace(self, old: string, replacement: string) -&gt; string</code></h3>

Returns the string with each occurrence of `old` replaced by `replacement`.
See [std-text.string.replace](spec/std/text.md#r-std-text.string.replace).

<h3 id="string.replacen"><code>pub fn replacen(self, old: string, replacement: string, count: usize) -&gt; string</code></h3>

Replaces at most count non-overlapping occurrences, including empty-pattern scalar boundaries.
See [std-text.replacen.decl](spec/std/text.md#r-std-text.replacen.decl).

<h3 id="string.trim"><code>pub fn trim(self) -&gt; string</code></h3>

Returns the string without whitespace at either end.
See [std-text.string.trim](spec/std/text.md#r-std-text.string.trim).

<h3 id="string.trim_start"><code>pub fn trim_start(self) -&gt; string</code></h3>

Returns the string without whitespace at its start.
See [std-text.more.trim-ends](spec/std/text.md#r-std-text.more.trim-ends).

<h3 id="string.trim_end"><code>pub fn trim_end(self) -&gt; string</code></h3>

Returns the string without whitespace at its end.
See [std-text.more.trim-ends](spec/std/text.md#r-std-text.more.trim-ends).

<h3 id="string.trim_matches"><code>pub fn trim_matches(self, chars: string) -&gt; string</code></h3>

Removes any scalar in chars from both ends, returning a shared view.
See [std-text.trim-matches.decl](spec/std/text.md#r-std-text.trim-matches.decl).

<h3 id="string.trim_start_matches"><code>pub fn trim_start_matches(self, chars: string) -&gt; string</code></h3>

Removes any scalar in chars from the start.
See [std-text.trim-matches.start](spec/std/text.md#r-std-text.trim-matches.start).

<h3 id="string.trim_end_matches"><code>pub fn trim_end_matches(self, chars: string) -&gt; string</code></h3>

Removes any scalar in chars from the end.
See [std-text.trim-matches.end](spec/std/text.md#r-std-text.trim-matches.end).

<h3 id="string.lower"><code>pub fn lower(self) -&gt; string</code></h3>

Returns the string in lowercase.
See [std-text.string.lower](spec/std/text.md#r-std-text.string.lower).

<h3 id="string.upper"><code>pub fn upper(self) -&gt; string</code></h3>

Returns the string in uppercase.
See [std-text.more.upper](spec/std/text.md#r-std-text.more.upper).

<h3 id="string.strip_prefix"><code>pub fn strip_prefix(self, prefix: string) -&gt; string?</code></h3>

Returns the string without its `prefix` when it starts with it, in `.Some`, or `.None`.
See [std-text.more.strip](spec/std/text.md#r-std-text.more.strip).

<h3 id="string.strip_suffix"><code>pub fn strip_suffix(self, suffix: string) -&gt; string?</code></h3>

Returns the string without its `suffix` when it ends with it, in `.Some`, or `.None`.
See [std-text.more.strip](spec/std/text.md#r-std-text.more.strip).

<h3 id="string.lines"><code>pub fn lines(self) -&gt; Lines</code></h3>

Splits the string into its lines, without their endings.
See [std-text.string.lines](spec/std/text.md#r-std-text.string.lines).

<h3 id="string.repeat"><code>pub fn repeat(self, count: usize) -&gt; string</code></h3>

Joins `count` copies of the string.
See [std-text.string.repeat](spec/std/text.md#r-std-text.string.repeat).

<h3 id="string.split_once"><code>pub fn split_once(self, separator: string) -&gt; (string, string)?</code></h3>

Splits around the first occurrence of `separator`, in `.Some`, or `.None` when there is none.
See [std-text.split-once](spec/std/text.md#r-std-text.split-once).

<h3 id="string.split_whitespace"><code>pub fn split_whitespace(self) -&gt; SplitWhitespace</code></h3>

Splits on runs of whitespace, with no empty pieces.
See [std-text.split-whitespace](spec/std/text.md#r-std-text.split-whitespace).

<h3 id="string.pad_start"><code>pub fn pad_start(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Pads the string on the left with `fill` until it is `width` characters long.
See [std-text.pad.start](spec/std/text.md#r-std-text.pad.start).

<h3 id="string.pad_end"><code>pub fn pad_end(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Pads the string on the right with `fill` until it is `width` characters long.
See [std-text.pad.end](spec/std/text.md#r-std-text.pad.end).

<h3 id="string.pad_center"><code>pub fn pad_center(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Centers the string to width scalars; an odd extra fill goes on the right.
See [std-text.pad.center](spec/std/text.md#r-std-text.pad.center).

<h3 id="string.count"><code>pub fn count(&amp;self, needle: string) -&gt; usize</code></h3>

Returns the number of occurrences of `needle` in the string.
See [std-text.count](spec/std/text.md#r-std-text.count).

<h3 id="string.split_inclusive"><code>pub fn split_inclusive(self, separator: string) -&gt; SplitInclusive</code></h3>

Splits after each occurrence of `separator`, keeping it at the end of its piece.
See [std-text.split-inclusive.decl](spec/std/text.md#r-std-text.split-inclusive.decl).

<h3 id="string.rmatches"><code>pub fn rmatches(self, needle: string) -&gt; RMatches</code></h3>

Returns non-overlapping literal matches searched from the end.
See [std-text.rmatches.decl](spec/std/text.md#r-std-text.rmatches.decl).

<h3 id="string.rmatch_indices"><code>pub fn rmatch_indices(self, needle: string) -&gt; RMatchIndices</code></h3>

Returns byte offsets and views of non-overlapping literal matches searched from the end.
See [std-text.rmatch-indices.decl](spec/std/text.md#r-std-text.rmatch-indices.decl).

<h3 id="string.encode_utf16"><code>pub fn encode_utf16(self) -&gt; EncodeUtf16</code></h3>

Iterates the string's UTF-16 code units.
See [std-text.utf8.encode-utf16](spec/std/text.md#r-std-text.utf8.encode-utf16).

<a id="char"></a>
## `char`

```hd
impl char
```

<h3 id="char.is_ascii_digit"><code>pub fn is_ascii_digit(self) -&gt; bool</code></h3>

True when the character is an ASCII digit `0` to `9`.
See [std-text.char.ascii-digit](spec/std/text.md#r-std-text.char.ascii-digit).

<h3 id="char.is_alphabetic"><code>pub fn is_alphabetic(self) -&gt; bool</code></h3>

True when the character has the Unicode Alphabetic property.
See [std-text.char.alphabetic](spec/std/text.md#r-std-text.char.alphabetic).

<h3 id="char.is_uppercase"><code>pub fn is_uppercase(self) -&gt; bool</code></h3>

True when the character has the Unicode Uppercase property.
See [std-text.char.uppercase](spec/std/text.md#r-std-text.char.uppercase).

<h3 id="char.is_alphanumeric"><code>pub fn is_alphanumeric(self) -&gt; bool</code></h3>

True when the character is alphabetic or a digit.
See [std-text.char.alphanumeric](spec/std/text.md#r-std-text.char.alphanumeric).

<h3 id="char.is_whitespace"><code>pub fn is_whitespace(self) -&gt; bool</code></h3>

True when the character has the Unicode White_Space property.
See [std-text.char.whitespace](spec/std/text.md#r-std-text.char.whitespace).

<h3 id="char.to_digit"><code>pub fn to_digit(self, radix: u32) -&gt; u32?</code></h3>

Reads the character as a digit of `radix` (2 to 36), or `.None` when it is not one.
See [std-text.char.to-digit](spec/std/text.md#r-std-text.char.to-digit).

<h3 id="char.to_u32"><code>pub fn to_u32(self) -&gt; u32</code></h3>

Returns the character's Unicode scalar value.
See [std-text.char.to-u32](spec/std/text.md#r-std-text.char.to-u32).

<h3 id="char.is_ascii"><code>pub fn is_ascii(self) -&gt; bool</code></h3>

True for the ASCII range, U+0000 to U+007F.
See [std-text.char.ascii](spec/std/text.md#r-std-text.char.ascii).

<h3 id="char.is_ascii_alphabetic"><code>pub fn is_ascii_alphabetic(self) -&gt; bool</code></h3>

True for an ASCII letter, `A` to `Z` or `a` to `z`.
See [std-text.char.ascii-alphabetic](spec/std/text.md#r-std-text.char.ascii-alphabetic).

<h3 id="char.is_ascii_alphanumeric"><code>pub fn is_ascii_alphanumeric(self) -&gt; bool</code></h3>

True for an ASCII letter or digit.
See [std-text.char.ascii-alphanumeric](spec/std/text.md#r-std-text.char.ascii-alphanumeric).

<h3 id="char.is_ascii_whitespace"><code>pub fn is_ascii_whitespace(self) -&gt; bool</code></h3>

True for ASCII whitespace as WHATWG defines it: space, tab, line feed, form feed and carriage return.
See [std-text.char.ascii-whitespace](spec/std/text.md#r-std-text.char.ascii-whitespace).

<h3 id="char.is_ascii_punctuation"><code>pub fn is_ascii_punctuation(self) -&gt; bool</code></h3>

True for an ASCII punctuation or symbol character: the graphic ASCII characters that are not letters or digits.
See [std-text.char.ascii-punctuation](spec/std/text.md#r-std-text.char.ascii-punctuation).

<h3 id="char.is_ascii_hexdigit"><code>pub fn is_ascii_hexdigit(self) -&gt; bool</code></h3>

True for an ASCII hexadecimal digit: `0` to `9`, `a` to `f` or `A` to `F`.
See [std-text.char.ascii-hexdigit](spec/std/text.md#r-std-text.char.ascii-hexdigit).

<h3 id="char.is_ascii_lowercase"><code>pub fn is_ascii_lowercase(self) -&gt; bool</code></h3>

True for an ASCII lowercase letter, `a` to `z`.
See [std-text.char.ascii-lowercase](spec/std/text.md#r-std-text.char.ascii-lowercase).

<h3 id="char.is_ascii_uppercase"><code>pub fn is_ascii_uppercase(self) -&gt; bool</code></h3>

True for an ASCII uppercase letter, `A` to `Z`.
See [std-text.char.ascii-uppercase](spec/std/text.md#r-std-text.char.ascii-uppercase).

<h3 id="char.is_ascii_control"><code>pub fn is_ascii_control(self) -&gt; bool</code></h3>

True for an ASCII control character: U+0000 to U+001F, or U+007F.
See [std-text.char.ascii-control](spec/std/text.md#r-std-text.char.ascii-control).

<h3 id="char.is_control"><code>pub fn is_control(self) -&gt; bool</code></h3>

True for a control character: general category Cc, U+0000 to U+001F and U+007F to U+009F.
See [std-text.char.control](spec/std/text.md#r-std-text.char.control).

<h3 id="char.is_digit"><code>pub fn is_digit(self, radix: u32) -&gt; bool</code></h3>

True when the character is a digit of `radix` (2 to 36), as `to_digit` reads it.
See [std-text.char.digit](spec/std/text.md#r-std-text.char.digit).

<h3 id="char.is_lowercase"><code>pub fn is_lowercase(self) -&gt; bool</code></h3>

True when the character has the Unicode Lowercase property.
See [std-text.char.lowercase](spec/std/text.md#r-std-text.char.lowercase).

<h3 id="char.is_numeric"><code>pub fn is_numeric(self) -&gt; bool</code></h3>

True when the character's general category is Nd, Nl or No.
See [std-text.char.numeric](spec/std/text.md#r-std-text.char.numeric).

<h3 id="char.to_lowercase"><code>pub fn to_lowercase(self) -&gt; string</code></h3>

The lowercase mapping, which may be several characters, as `string.lower` gives it.
See [std-text.char.to-lowercase](spec/std/text.md#r-std-text.char.to-lowercase).

<h3 id="char.to_uppercase"><code>pub fn to_uppercase(self) -&gt; string</code></h3>

The uppercase mapping, which may be several characters, as `string.upper` gives it.
See [std-text.char.to-uppercase](spec/std/text.md#r-std-text.char.to-uppercase).

<h3 id="char.to_ascii_lowercase"><code>pub fn to_ascii_lowercase(self) -&gt; char</code></h3>

The character with an ASCII uppercase letter made lowercase; any other character unchanged.
See [std-text.char.to-ascii-lowercase](spec/std/text.md#r-std-text.char.to-ascii-lowercase).

<h3 id="char.to_ascii_uppercase"><code>pub fn to_ascii_uppercase(self) -&gt; char</code></h3>

The character with an ASCII lowercase letter made uppercase; any other character unchanged.
See [std-text.char.to-ascii-uppercase](spec/std/text.md#r-std-text.char.to-ascii-uppercase).

<h3 id="char.eq_ignore_ascii_case"><code>pub fn eq_ignore_ascii_case(self, other: char) -&gt; bool</code></h3>

True when the two characters are equal once ASCII letters are made lowercase.
See [std-text.char.eq-ignore-ascii-case](spec/std/text.md#r-std-text.char.eq-ignore-ascii-case).

<h3 id="char.len_utf8"><code>pub fn len_utf8(self) -&gt; usize</code></h3>

The number of bytes the character takes in UTF-8: 1 to 4.
See [std-text.char.len-utf8](spec/std/text.md#r-std-text.char.len-utf8).

Reference: [std.text](spec/std/text.md)
