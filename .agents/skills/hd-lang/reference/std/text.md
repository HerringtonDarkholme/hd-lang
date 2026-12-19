# Module `std.text`

Text: the `string` methods, `join`, and `StringBuilder`.

<a id="EscapeError"></a>
## `EscapeError`

```hd
pub struct EscapeError:
    pub position: usize
```

A template expression that is not well formed, at a byte position.

<a id="EscapeError.position"></a>
### `EscapeError.position`

```hd
pub position: usize
```

The byte offset of the first character that makes the expression malformed.

<a id="StringBuilder"></a>
## `StringBuilder`

```hd
pub struct StringBuilder:
    # private fields omitted
```

Joins many pieces of text by pushing them, cheaper than repeated concatenation.

`impl StringBuilder`

<h3 id="StringBuilder.new"><code>pub fn new() -&gt; *mut StringBuilder</code></h3>

Returns an empty builder, a new object that `push` changes.

<h3 id="StringBuilder.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; *mut StringBuilder</code></h3>

Returns an empty builder with room for at least `capacity` UTF-8 bytes.

<h3 id="StringBuilder.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns the number of bytes the current storage can hold before growing.

<h3 id="StringBuilder.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Releases excess storage without changing the current text.

<h3 id="StringBuilder.push"><code>pub fn push(&amp;mut self, text: string) -&gt; void</code></h3>

Appends `text` to the builder.

<h3 id="StringBuilder.push_char"><code>pub fn push_char(&amp;mut self, c: char) -&gt; void</code></h3>

Appends the character `c` to the builder.

<h3 id="StringBuilder.push_ascii"><code>pub fn push_ascii(&amp;mut self, byte: u8) -&gt; void</code></h3>

Appends the ASCII byte `byte`. A byte of 128 or more panics.

<h3 id="StringBuilder.reserve"><code>pub fn reserve(&amp;mut self, count: usize) -&gt; void</code></h3>

Makes room for at least `count` more bytes and appends nothing.

<h3 id="StringBuilder.truncate"><code>pub fn truncate(&amp;mut self, length: usize) -&gt; void</code></h3>

Removes bytes after a scalar boundary, retaining capacity; a larger length changes nothing.

<h3 id="StringBuilder.pop"><code>pub fn pop(&amp;mut self) -&gt; char?</code></h3>

Removes and returns the last scalar, or none when empty, retaining capacity.

<h3 id="StringBuilder.insert"><code>pub fn insert(&amp;mut self, index: usize, value: char) -&gt; void</code></h3>

Inserts a scalar at a byte boundary, shifting the suffix once.

<h3 id="StringBuilder.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Empties the builder while retaining its allocated capacity.

<h3 id="StringBuilder.build"><code>pub fn build(&amp;mut self) -&gt; string</code></h3>

Returns every text pushed since the builder was made or last built, in push order, joined with nothing between, and empties the builder.

<h3 id="StringBuilder.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the builder's length in bytes.

<h3 id="StringBuilder.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Returns whether the builder holds no text.

<h3 id="StringBuilder.insert_str"><code>pub fn insert_str(&amp;mut self, index: usize, text: string) -&gt; void</code></h3>

Inserts `text` at a byte boundary, shifting the suffix once.

<h3 id="StringBuilder.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; char</code></h3>

Removes and returns the scalar that starts at byte `index`.

<h3 id="StringBuilder.retain"><code>pub fn retain[F &lt; FnMut(char) -&gt; bool](&amp;mut self, keep: F) -&gt; void</code></h3>

Keeps only the scalars `keep` accepts, in one pass.

<h3 id="StringBuilder.drain"><code>pub fn drain(&amp;mut self, range: Range[usize]) -&gt; Chars</code></h3>

Removes the bytes in `range` and iterates their scalars.

<h3 id="StringBuilder.replace_range"><code>pub fn replace_range(&amp;mut self, range: Range[usize], text: string) -&gt; void</code></h3>

Replaces the bytes in `range` with `text`, shifting the suffix once.

<h3 id="StringBuilder.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; string</code></h3>

Removes the bytes from `at` on and returns them as a string.

<a id="Split"></a>
## `Split`

```hd
pub struct Split:
    # private fields omitted
```

A lazy cursor over the pieces from `string.split`.

<a id="RSplit"></a>
## `RSplit`

```hd
pub struct RSplit:
    # private fields omitted
```

A lazy cursor over pieces from the end of a string.

<a id="SplitTerminator"></a>
## `SplitTerminator`

```hd
pub struct SplitTerminator:
    # private fields omitted
```

A split cursor that omits its final empty piece.

<a id="MatchIndices"></a>
## `MatchIndices`

```hd
pub struct MatchIndices:
    # private fields omitted
```

A lazy cursor over literal match byte offsets and source views.

<a id="Matches"></a>
## `Matches`

```hd
pub struct Matches:
    # private fields omitted
```

A lazy cursor over non-overlapping literal source views.

<a id="Lines"></a>
## `Lines`

```hd
pub struct Lines:
    # private fields omitted
```

A lazy cursor over the lines from `string.lines`.

<a id="SplitWhitespace"></a>
## `SplitWhitespace`

```hd
pub struct SplitWhitespace:
    # private fields omitted
```

A lazy cursor over the Unicode whitespace-separated words of a string.

<a id="Chars"></a>
## `Chars`

```hd
pub struct Chars:
    # private fields omitted
```

The cursor of a string's `chars`: its characters in order.

`impl Chars`

<h3 id="Chars.rev"><code>pub fn rev(self) -&gt; Rev[Self, char]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="CharIndices"></a>
## `CharIndices`

```hd
pub struct CharIndices:
    # private fields omitted
```

The cursor of a string's `char_indices`: `(byte offset, character)` pairs in order.

`impl CharIndices`

<h3 id="CharIndices.rev"><code>pub fn rev(self) -&gt; Rev[Self, (usize, char)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Bytes"></a>
## `Bytes`

```hd
pub struct Bytes:
    # private fields omitted
```

The cursor of a string's `bytes`: its bytes in order.

`impl Bytes`

<h3 id="Bytes.rev"><code>pub fn rev(self) -&gt; Rev[Self, u8]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="SplitInclusive"></a>
## `SplitInclusive`

```hd
pub struct SplitInclusive:
    # private fields omitted
```

A split cursor whose pieces keep their separator.

<a id="RMatchIndices"></a>
## `RMatchIndices`

```hd
pub struct RMatchIndices:
    # private fields omitted
```

A lazy cursor over literal match byte offsets and views, from the end.

<a id="RMatches"></a>
## `RMatches`

```hd
pub struct RMatches:
    # private fields omitted
```

A lazy cursor over non-overlapping literal source views, from the end.

<a id="EncodeUtf16"></a>
## `EncodeUtf16`

```hd
pub struct EncodeUtf16:
    # private fields omitted
```

The cursor of a string's `encode_utf16`: its UTF-16 code units in order.

<a id="Utf8Error"></a>
## `Utf8Error`

```hd
pub enum Utf8Error:
    InvalidSequence(position: usize)
    Truncated(position: usize)
```

A malformed byte sequence given to `string::from_utf8`.

<a id="ParseBoolError"></a>
## `ParseBoolError`

```hd
pub enum ParseBoolError:
    Invalid
```

Why `bool` text was refused: it was neither `true` nor `false`.

<a id="ParseCharError"></a>
## `ParseCharError`

```hd
pub enum ParseCharError:
    Empty
    TooMany
```

Why `char` text was refused: it was empty or held more than one character.

<a id="Parse"></a>
## `Parse`

```hd
pub trait Parse:
    type Error
    fn parse(text: string) -> Result[Self, Self::Error]
```

A type that reads itself from text: `parse` builds a `Self` from the whole text, or an `Error`.

<a id="r"></a>
## `r`

```hd
pub fn r(t: Template[*dyn Display]) -> string
```

The standard string prefix: raw text with the values' `Display` text interpolated, as in `r"cost $5"`.

<a id="interpolate"></a>
## `interpolate`

```hd
pub fn interpolate[T < Display](t: Template[T]) -> string
```

Joins a template's pieces with the `Display` text of each value, which every literal function uses.

<a id="process_escapes"></a>
## `process_escapes`

```hd
pub fn process_escapes(text: string) -> Result[string, EscapeError]
```

Reads one template expression's escapes: `\n`, `\t`, `\r`, `\u{...}`, `\"`, `\$`, `\\`, `\{`, and `\}`.

<a id="string"></a>
## `string`

```hd
impl string
```

<h3 id="string.to_utf8"><code>pub fn to_utf8(self) -&gt; List[u8]</code></h3>

Returns the string's bytes as a new list.

<h3 id="string.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of bytes in the string.

<h3 id="string.parse"><code>pub fn parse[T &lt; Parse](self) -&gt; Result[T, T::Error]</code></h3>

Reads the whole string as a `T` through `T::parse`.

<h3 id="string.chars"><code>pub fn chars(self) -&gt; Chars</code></h3>

Iterates the string's characters, one Unicode scalar value at a time.

<h3 id="string.char_indices"><code>pub fn char_indices(self) -&gt; CharIndices</code></h3>

Iterates `(byte offset, character)` pairs, one per character.

<h3 id="string.bytes"><code>pub fn bytes(self) -&gt; Bytes</code></h3>

Iterates the string's bytes, one `u8` at a time.

<h3 id="string.slice"><code>pub fn slice(self, start: usize, end: usize) -&gt; string</code></h3>

Returns the characters from byte offset `start` up to `end`, sharing the string's bytes.

<h3 id="string.is_char_boundary"><code>pub fn is_char_boundary(&amp;self, index: usize) -&gt; bool</code></h3>

Whether index is a UTF-8 scalar boundary, including the end of the string.

<h3 id="string.get"><code>pub fn get(self, start: usize, end: usize) -&gt; string?</code></h3>

Returns a shared byte-range view, or none for reversed, out-of-range, or non-boundary offsets.

<h3 id="string.split_at"><code>pub fn split_at(self, index: usize) -&gt; (string, string)</code></h3>

Splits into two shared views at a scalar boundary, panicking for an invalid offset.

<h3 id="string.is_ascii"><code>pub fn is_ascii(&amp;self) -&gt; bool</code></h3>

Whether every byte is ASCII, with the empty string included.

<h3 id="string.to_ascii_lowercase"><code>pub fn to_ascii_lowercase(self) -&gt; string</code></h3>

Converts only ASCII uppercase letters, preserving all other UTF-8 bytes.

<h3 id="string.to_ascii_uppercase"><code>pub fn to_ascii_uppercase(self) -&gt; string</code></h3>

Converts only ASCII lowercase letters, preserving all other UTF-8 bytes.

<h3 id="string.eq_ignore_ascii_case"><code>pub fn eq_ignore_ascii_case(&amp;self, other: string) -&gt; bool</code></h3>

Compares bytes after folding ASCII letters, with non-ASCII bytes unchanged.

<h3 id="string.escape_debug"><code>pub fn escape_debug(self) -&gt; string</code></h3>

Returns the text as `Debug` writes it, without the outer quotes.
Example: `"tab\there".escape_debug() == "tab\\there"`.

<h3 id="string.escape_default"><code>pub fn escape_default(self) -&gt; string</code></h3>

Escapes everything outside printable ASCII, Rust's `escape_default`: `\t`, `\r`, `\n`, `\'`, `\"` and `\\`, other scalars as `\u{hex}`.
Example: `"é\n".escape_default() == "\\u{e9}\\n"`.

<h3 id="string.from_utf8"><code>pub fn from_utf8(bytes: List[u8]) -&gt; Result[string, Utf8Error]</code></h3>

Decodes well-formed UTF-8 bytes into a string, or the first malformed sequence.

<h3 id="string.from_utf8_lossy"><code>pub fn from_utf8_lossy(bytes: List[u8]) -&gt; string</code></h3>

Decodes UTF-8, replacing each malformed sequence with U+FFFD as Rust does.

<h3 id="string.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the string has no characters.

<h3 id="string.starts_with"><code>pub fn starts_with(&amp;self, prefix: string) -&gt; bool</code></h3>

True when the string begins with `prefix`.

<h3 id="string.ends_with"><code>pub fn ends_with(&amp;self, suffix: string) -&gt; bool</code></h3>

True when the string ends with `suffix`.

<h3 id="string.contains"><code>pub fn contains(&amp;self, needle: string) -&gt; bool</code></h3>

True when `needle` occurs in the string.

<h3 id="string.find"><code>pub fn find(&amp;self, needle: string) -&gt; usize?</code></h3>

Returns the byte offset of the first occurrence of `needle`, in `.Some`, or `.None`.

<h3 id="string.rfind"><code>pub fn rfind(&amp;self, needle: string) -&gt; usize?</code></h3>

Returns the byte offset of the last occurrence of `needle`, in `.Some`, or `.None`.

<h3 id="string.splitn"><code>pub fn splitn(self, separator: string, n: usize) -&gt; List[string]</code></h3>

Splits at the first `n - 1` occurrences of `separator`; the last piece holds the rest.

<h3 id="string.split"><code>pub fn split(self, separator: string) -&gt; Split</code></h3>

Splits the string around each occurrence of `separator`, in order.

<h3 id="string.rsplit"><code>pub fn rsplit(self, separator: string) -&gt; RSplit</code></h3>

Splits from the end, preserving the same empty-separator scalar convention as split.

<h3 id="string.rsplitn"><code>pub fn rsplitn(self, separator: string, n: usize) -&gt; List[string]</code></h3>

Returns at most n pieces from the end; the final piece holds the remaining prefix.

<h3 id="string.rsplit_once"><code>pub fn rsplit_once(self, separator: string) -&gt; (string, string)?</code></h3>

Splits around the last occurrence of a literal separator.

<h3 id="string.split_terminator"><code>pub fn split_terminator(self, separator: string) -&gt; SplitTerminator</code></h3>

Splits in source order, omitting the final empty piece.

<h3 id="string.matches"><code>pub fn matches(self, needle: string) -&gt; Matches</code></h3>

Returns non-overlapping literal matches in source order.

<h3 id="string.match_indices"><code>pub fn match_indices(self, needle: string) -&gt; MatchIndices</code></h3>

Returns byte offsets and views of non-overlapping literal matches.

<h3 id="string.replace"><code>pub fn replace(self, old: string, replacement: string) -&gt; string</code></h3>

Returns the string with each occurrence of `old` replaced by `replacement`.

<h3 id="string.replacen"><code>pub fn replacen(self, old: string, replacement: string, count: usize) -&gt; string</code></h3>

Replaces at most count non-overlapping occurrences, including empty-pattern scalar boundaries.

<h3 id="string.trim"><code>pub fn trim(self) -&gt; string</code></h3>

Returns the string without whitespace at either end.

<h3 id="string.trim_start"><code>pub fn trim_start(self) -&gt; string</code></h3>

Returns the string without whitespace at its start.

<h3 id="string.trim_end"><code>pub fn trim_end(self) -&gt; string</code></h3>

Returns the string without whitespace at its end.

<h3 id="string.trim_matches"><code>pub fn trim_matches(self, chars: string) -&gt; string</code></h3>

Removes any scalar in chars from both ends, returning a shared view.

<h3 id="string.trim_start_matches"><code>pub fn trim_start_matches(self, chars: string) -&gt; string</code></h3>

Removes any scalar in chars from the start.

<h3 id="string.trim_end_matches"><code>pub fn trim_end_matches(self, chars: string) -&gt; string</code></h3>

Removes any scalar in chars from the end.

<h3 id="string.lower"><code>pub fn lower(self) -&gt; string</code></h3>

Returns the string in lowercase.

<h3 id="string.upper"><code>pub fn upper(self) -&gt; string</code></h3>

Returns the string in uppercase.

<h3 id="string.strip_prefix"><code>pub fn strip_prefix(self, prefix: string) -&gt; string?</code></h3>

Returns the string without its `prefix` when it starts with it, in `.Some`, or `.None`.

<h3 id="string.strip_suffix"><code>pub fn strip_suffix(self, suffix: string) -&gt; string?</code></h3>

Returns the string without its `suffix` when it ends with it, in `.Some`, or `.None`.

<h3 id="string.lines"><code>pub fn lines(self) -&gt; Lines</code></h3>

Splits the string into its lines, without their endings.

<h3 id="string.repeat"><code>pub fn repeat(self, count: usize) -&gt; string</code></h3>

Joins `count` copies of the string.

<h3 id="string.split_once"><code>pub fn split_once(self, separator: string) -&gt; (string, string)?</code></h3>

Splits around the first occurrence of `separator`, in `.Some`, or `.None` when there is none.

<h3 id="string.split_whitespace"><code>pub fn split_whitespace(self) -&gt; SplitWhitespace</code></h3>

Splits on runs of whitespace, with no empty pieces.

<h3 id="string.pad_start"><code>pub fn pad_start(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Pads the string on the left with `fill` until it is `width` characters long.

<h3 id="string.pad_end"><code>pub fn pad_end(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Pads the string on the right with `fill` until it is `width` characters long.

<h3 id="string.pad_center"><code>pub fn pad_center(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Centers the string to width scalars; an odd extra fill goes on the right.

<h3 id="string.count"><code>pub fn count(&amp;self, needle: string) -&gt; usize</code></h3>

Returns the number of occurrences of `needle` in the string.

<h3 id="string.split_inclusive"><code>pub fn split_inclusive(self, separator: string) -&gt; SplitInclusive</code></h3>

Splits after each occurrence of `separator`, keeping it at the end of its piece.

<h3 id="string.rmatches"><code>pub fn rmatches(self, needle: string) -&gt; RMatches</code></h3>

Returns non-overlapping literal matches searched from the end.

<h3 id="string.rmatch_indices"><code>pub fn rmatch_indices(self, needle: string) -&gt; RMatchIndices</code></h3>

Returns byte offsets and views of non-overlapping literal matches searched from the end.

<h3 id="string.encode_utf16"><code>pub fn encode_utf16(self) -&gt; EncodeUtf16</code></h3>

Iterates the string's UTF-16 code units.

<a id="char"></a>
## `char`

```hd
impl char
```

<h3 id="char.is_ascii_digit"><code>pub fn is_ascii_digit(self) -&gt; bool</code></h3>

True when the character is an ASCII digit `0` to `9`.

<h3 id="char.is_alphabetic"><code>pub fn is_alphabetic(self) -&gt; bool</code></h3>

True when the character has the Unicode Alphabetic property.

<h3 id="char.is_uppercase"><code>pub fn is_uppercase(self) -&gt; bool</code></h3>

True when the character has the Unicode Uppercase property.

<h3 id="char.is_alphanumeric"><code>pub fn is_alphanumeric(self) -&gt; bool</code></h3>

True when the character is alphabetic or a digit.

<h3 id="char.is_whitespace"><code>pub fn is_whitespace(self) -&gt; bool</code></h3>

True when the character has the Unicode White_Space property.

<h3 id="char.to_digit"><code>pub fn to_digit(self, radix: u32) -&gt; u32?</code></h3>

Reads the character as a digit of `radix` (2 to 36), or `.None` when it is not one.

<h3 id="char.to_u32"><code>pub fn to_u32(self) -&gt; u32</code></h3>

Returns the character's Unicode scalar value.

<h3 id="char.is_ascii"><code>pub fn is_ascii(self) -&gt; bool</code></h3>

True for the ASCII range, U+0000 to U+007F.

<h3 id="char.is_ascii_alphabetic"><code>pub fn is_ascii_alphabetic(self) -&gt; bool</code></h3>

True for an ASCII letter, `A` to `Z` or `a` to `z`.

<h3 id="char.is_ascii_alphanumeric"><code>pub fn is_ascii_alphanumeric(self) -&gt; bool</code></h3>

True for an ASCII letter or digit.

<h3 id="char.is_ascii_whitespace"><code>pub fn is_ascii_whitespace(self) -&gt; bool</code></h3>

True for ASCII whitespace as WHATWG defines it: space, tab, line feed, form feed and carriage return.

<h3 id="char.is_ascii_punctuation"><code>pub fn is_ascii_punctuation(self) -&gt; bool</code></h3>

True for an ASCII punctuation or symbol character: the graphic ASCII characters that are not letters or digits.

<h3 id="char.is_ascii_hexdigit"><code>pub fn is_ascii_hexdigit(self) -&gt; bool</code></h3>

True for an ASCII hexadecimal digit: `0` to `9`, `a` to `f` or `A` to `F`.

<h3 id="char.is_ascii_lowercase"><code>pub fn is_ascii_lowercase(self) -&gt; bool</code></h3>

True for an ASCII lowercase letter, `a` to `z`.

<h3 id="char.is_ascii_uppercase"><code>pub fn is_ascii_uppercase(self) -&gt; bool</code></h3>

True for an ASCII uppercase letter, `A` to `Z`.

<h3 id="char.is_ascii_control"><code>pub fn is_ascii_control(self) -&gt; bool</code></h3>

True for an ASCII control character: U+0000 to U+001F, or U+007F.

<h3 id="char.is_control"><code>pub fn is_control(self) -&gt; bool</code></h3>

True for a control character: general category Cc, U+0000 to U+001F and U+007F to U+009F.

<h3 id="char.is_digit"><code>pub fn is_digit(self, radix: u32) -&gt; bool</code></h3>

True when the character is a digit of `radix` (2 to 36), as `to_digit` reads it.

<h3 id="char.is_lowercase"><code>pub fn is_lowercase(self) -&gt; bool</code></h3>

True when the character has the Unicode Lowercase property.

<h3 id="char.is_numeric"><code>pub fn is_numeric(self) -&gt; bool</code></h3>

True when the character's general category is Nd, Nl or No.

<h3 id="char.to_lowercase"><code>pub fn to_lowercase(self) -&gt; string</code></h3>

The lowercase mapping, which may be several characters, as `string.lower` gives it.

<h3 id="char.to_uppercase"><code>pub fn to_uppercase(self) -&gt; string</code></h3>

The uppercase mapping, which may be several characters, as `string.upper` gives it.

<h3 id="char.to_ascii_lowercase"><code>pub fn to_ascii_lowercase(self) -&gt; char</code></h3>

The character with an ASCII uppercase letter made lowercase; any other character unchanged.

<h3 id="char.to_ascii_uppercase"><code>pub fn to_ascii_uppercase(self) -&gt; char</code></h3>

The character with an ASCII lowercase letter made uppercase; any other character unchanged.

<h3 id="char.eq_ignore_ascii_case"><code>pub fn eq_ignore_ascii_case(self, other: char) -&gt; bool</code></h3>

True when the two characters are equal once ASCII letters are made lowercase.

<h3 id="char.len_utf8"><code>pub fn len_utf8(self) -&gt; usize</code></h3>

The number of bytes the character takes in UTF-8: 1 to 4.

Reference: [std.text](https://herringtondarkholme.github.io/hd-lang/std/text.html)
