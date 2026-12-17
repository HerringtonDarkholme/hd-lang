# Module `std.text`

Text: the `string` methods, `join`, and `StringBuilder`.

## Re-exports

- [`string`](#string)
- [`char`](#char)

## Structs

- [`EscapeError`](#EscapeError): A template expression that is not well formed, at a byte position.
- [`StringBuilder`](#StringBuilder): Joins many pieces of text by pushing them, cheaper than repeated concatenation.
- [`Split`](#Split): A lazy cursor over the pieces from `string.split`.
- [`RSplit`](#RSplit): A lazy cursor over pieces from the end of a string.
- [`SplitTerminator`](#SplitTerminator): A split cursor that omits its final empty piece.
- [`MatchIndices`](#MatchIndices): A lazy cursor over literal match byte offsets and source views.
- [`Matches`](#Matches): A lazy cursor over non-overlapping literal source views.
- [`Lines`](#Lines): A lazy cursor over the lines from `string.lines`.
- [`SplitWhitespace`](#SplitWhitespace): A lazy cursor over the Unicode whitespace-separated words of a string.
- [`Chars`](#Chars): The cursor of a string's `chars`: its characters in order.
- [`CharIndices`](#CharIndices): The cursor of a string's `char_indices`: `(byte offset, character)` pairs in order.
- [`Bytes`](#Bytes): The cursor of a string's `bytes`: its bytes in order.
- [`SplitInclusive`](#SplitInclusive): A split cursor whose pieces keep their separator.
- [`RMatchIndices`](#RMatchIndices): A lazy cursor over literal match byte offsets and views, from the end.
- [`RMatches`](#RMatches): A lazy cursor over non-overlapping literal source views, from the end.
- [`EncodeUtf16`](#EncodeUtf16): The cursor of a string's `encode_utf16`: its UTF-16 code units in order.

## Enums

- [`Utf8Error`](#Utf8Error): A malformed byte sequence given to `string::from_utf8`.
- [`ParseBoolError`](#ParseBoolError): Why `bool` text was refused: it was neither `true` nor `false`.
- [`ParseCharError`](#ParseCharError): Why `char` text was refused: it was empty or held more than one character.

## Traits

- [`Parse`](#Parse): A type that reads itself from text: `parse` builds a `Self` from the whole text, or an `Error`.

## Functions

- [`r`](#r): The standard string prefix: raw text with the values' `Display` text interpolated, as in `r"cost $5"`.
- [`interpolate`](#interpolate): Joins a template's pieces with the `Display` text of each value, which every literal function uses.
- [`process_escapes`](#process_escapes): Reads one template expression's escapes: `\n`, `\t`, `\r`, `\u{...}`, `\"`, `\$`, `\\`, `\{`, and `\}`.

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

<a id="StringBuilder.new"></a>
### `StringBuilder.new`

```hd
pub fn new() -> *mut StringBuilder
```

Returns an empty builder, a new object that `push` changes.
See [std-text.builder.new-ref](spec/std/text.md#r-std-text.builder.new-ref).

<a id="StringBuilder.with_capacity"></a>
### `StringBuilder.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> *mut StringBuilder
```

Returns an empty builder with room for at least `capacity` UTF-8 bytes.
See [std-text.builder.with-capacity](spec/std/text.md#r-std-text.builder.with-capacity).

<a id="StringBuilder.capacity"></a>
### `StringBuilder.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of bytes the current storage can hold before growing.
See [std-text.builder.capacity](spec/std/text.md#r-std-text.builder.capacity).

<a id="StringBuilder.shrink_to_fit"></a>
### `StringBuilder.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Releases excess storage without changing the current text.
See [std-text.builder.shrink-to-fit](spec/std/text.md#r-std-text.builder.shrink-to-fit).

<a id="StringBuilder.push"></a>
### `StringBuilder.push`

```hd
pub fn push(&mut self, text: string) -> void
```

Appends `text` to the builder.
See [std-text.builder.push-local](spec/std/text.md#r-std-text.builder.push-local).

<a id="StringBuilder.push_char"></a>
### `StringBuilder.push_char`

```hd
pub fn push_char(&mut self, c: char) -> void
```

Appends the character `c` to the builder.
See [std-text.builder.push-char-local](spec/std/text.md#r-std-text.builder.push-char-local).

<a id="StringBuilder.push_ascii"></a>
### `StringBuilder.push_ascii`

```hd
pub fn push_ascii(&mut self, byte: u8) -> void
```

Appends the ASCII byte `byte`. A byte of 128 or more panics.
See [std-text.builder.push-ascii-local](spec/std/text.md#r-std-text.builder.push-ascii-local).

<a id="StringBuilder.reserve"></a>
### `StringBuilder.reserve`

```hd
pub fn reserve(&mut self, count: usize) -> void
```

Makes room for at least `count` more bytes and appends nothing.
See [std-text.builder.reserve-local](spec/std/text.md#r-std-text.builder.reserve-local).

<a id="StringBuilder.truncate"></a>
### `StringBuilder.truncate`

```hd
pub fn truncate(&mut self, length: usize) -> void
```

Removes bytes after a scalar boundary, retaining capacity; a larger length changes nothing.
See [std-text.builder.truncate](spec/std/text.md#r-std-text.builder.truncate).

<a id="StringBuilder.pop"></a>
### `StringBuilder.pop`

```hd
pub fn pop(&mut self) -> char?
```

Removes and returns the last scalar, or none when empty, retaining capacity.
See [std-text.builder.pop](spec/std/text.md#r-std-text.builder.pop).

<a id="StringBuilder.insert"></a>
### `StringBuilder.insert`

```hd
pub fn insert(&mut self, index: usize, value: char) -> void
```

Inserts a scalar at a byte boundary, shifting the suffix once.
See [std-text.builder.insert](spec/std/text.md#r-std-text.builder.insert).

<a id="StringBuilder.clear"></a>
### `StringBuilder.clear`

```hd
pub fn clear(&mut self) -> void
```

Empties the builder while retaining its allocated capacity.
See [std-text.builder.clear](spec/std/text.md#r-std-text.builder.clear).

<a id="StringBuilder.build"></a>
### `StringBuilder.build`

```hd
pub fn build(&mut self) -> string
```

Returns every text pushed since the builder was made or last built, in push order, joined with nothing between, and empties the builder.
See [std-text.builder.build-local](spec/std/text.md#r-std-text.builder.build-local).

<a id="StringBuilder.len"></a>
### `StringBuilder.len`

```hd
pub fn len(&self) -> usize
```

Returns the builder's length in bytes.
See [std-text.builder.len](spec/std/text.md#r-std-text.builder.len).

<a id="StringBuilder.is_empty"></a>
### `StringBuilder.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Returns whether the builder holds no text.
See [std-text.builder.len](spec/std/text.md#r-std-text.builder.len).

<a id="StringBuilder.insert_str"></a>
### `StringBuilder.insert_str`

```hd
pub fn insert_str(&mut self, index: usize, text: string) -> void
```

Inserts `text` at a byte boundary, shifting the suffix once.
See [std-text.builder.insert-str](spec/std/text.md#r-std-text.builder.insert-str).

<a id="StringBuilder.remove"></a>
### `StringBuilder.remove`

```hd
pub fn remove(&mut self, index: usize) -> char
```

Removes and returns the scalar that starts at byte `index`.
See [std-text.builder.remove](spec/std/text.md#r-std-text.builder.remove).

<a id="StringBuilder.retain"></a>
### `StringBuilder.retain`

```hd
pub fn retain[F < FnMut(char) -> bool](&mut self, keep: F) -> void
```

Keeps only the scalars `keep` accepts, in one pass.
See [std-text.builder.retain](spec/std/text.md#r-std-text.builder.retain).

<a id="StringBuilder.drain"></a>
### `StringBuilder.drain`

```hd
pub fn drain(&mut self, range: Range[usize]) -> Chars
```

Removes the bytes in `range` and iterates their scalars.
See [std-text.builder.drain](spec/std/text.md#r-std-text.builder.drain).

<a id="StringBuilder.replace_range"></a>
### `StringBuilder.replace_range`

```hd
pub fn replace_range(&mut self, range: Range[usize], text: string) -> void
```

Replaces the bytes in `range` with `text`, shifting the suffix once.
See [std-text.builder.replace-range](spec/std/text.md#r-std-text.builder.replace-range).

<a id="StringBuilder.split_off"></a>
### `StringBuilder.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> string
```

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

<a id="Chars.rev"></a>
### `Chars.rev`

```hd
pub fn rev(self) -> Rev[Self, char]
```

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

<a id="CharIndices.rev"></a>
### `CharIndices.rev`

```hd
pub fn rev(self) -> Rev[Self, (usize, char)]
```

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

<a id="Bytes.rev"></a>
### `Bytes.rev`

```hd
pub fn rev(self) -> Rev[Self, u8]
```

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

<a id="string.to_utf8"></a>
### `string.to_utf8`

```hd
pub fn to_utf8(self) -> List[u8]
```

Returns the string's bytes as a new list.
See [std-text.utf8.round-trip](spec/std/text.md#r-std-text.utf8.round-trip).

<a id="string.len"></a>
### `string.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of bytes in the string.
See [ilt-in-methods](spec/lang/10-modules.md#built-in-methods).

<a id="string.parse"></a>
### `string.parse`

```hd
pub fn parse[T < Parse](self) -> Result[T, T::Error]
```

Reads the whole string as a `T` through `T::parse`.
See [std-text.parse.method](spec/std/text.md#r-std-text.parse.method).

<a id="string.chars"></a>
### `string.chars`

```hd
pub fn chars(self) -> Chars
```

Iterates the string's characters, one Unicode scalar value at a time.
See [module.string.chars](spec/lang/10-modules.md#r-module.string.chars).

<a id="string.char_indices"></a>
### `string.char_indices`

```hd
pub fn char_indices(self) -> CharIndices
```

Iterates `(byte offset, character)` pairs, one per character.
See [module.string.char-indices](spec/lang/10-modules.md#r-module.string.char-indices).

<a id="string.bytes"></a>
### `string.bytes`

```hd
pub fn bytes(self) -> Bytes
```

Iterates the string's bytes, one `u8` at a time.
See [module.string.bytes](spec/lang/10-modules.md#r-module.string.bytes).

<a id="string.slice"></a>
### `string.slice`

```hd
pub fn slice(self, start: usize, end: usize) -> string
```

Returns the characters from byte offset `start` up to `end`, sharing the string's bytes.
See [module.string.slice](spec/lang/10-modules.md#r-module.string.slice).

<a id="string.is_char_boundary"></a>
### `string.is_char_boundary`

```hd
pub fn is_char_boundary(&self, index: usize) -> bool
```

Whether index is a UTF-8 scalar boundary, including the end of the string.
See [std-text.boundary.public](spec/std/text.md#r-std-text.boundary.public).

<a id="string.get"></a>
### `string.get`

```hd
pub fn get(self, start: usize, end: usize) -> string?
```

Returns a shared byte-range view, or none for reversed, out-of-range, or non-boundary offsets.
See [std-text.get.decl](spec/std/text.md#r-std-text.get.decl).

<a id="string.split_at"></a>
### `string.split_at`

```hd
pub fn split_at(self, index: usize) -> (string, string)
```

Splits into two shared views at a scalar boundary, panicking for an invalid offset.
See [std-text.split-at.decl](spec/std/text.md#r-std-text.split-at.decl).

<a id="string.is_ascii"></a>
### `string.is_ascii`

```hd
pub fn is_ascii(&self) -> bool
```

Whether every byte is ASCII, with the empty string included.
See [std-text.ascii.test](spec/std/text.md#r-std-text.ascii.test).

<a id="string.to_ascii_lowercase"></a>
### `string.to_ascii_lowercase`

```hd
pub fn to_ascii_lowercase(self) -> string
```

Converts only ASCII uppercase letters, preserving all other UTF-8 bytes.
See [std-text.ascii.lower](spec/std/text.md#r-std-text.ascii.lower).

<a id="string.to_ascii_uppercase"></a>
### `string.to_ascii_uppercase`

```hd
pub fn to_ascii_uppercase(self) -> string
```

Converts only ASCII lowercase letters, preserving all other UTF-8 bytes.
See [std-text.ascii.upper](spec/std/text.md#r-std-text.ascii.upper).

<a id="string.eq_ignore_ascii_case"></a>
### `string.eq_ignore_ascii_case`

```hd
pub fn eq_ignore_ascii_case(&self, other: string) -> bool
```

Compares bytes after folding ASCII letters, with non-ASCII bytes unchanged.
See [std-text.ascii.eq](spec/std/text.md#r-std-text.ascii.eq).

<a id="string.escape_debug"></a>
### `string.escape_debug`

```hd
pub fn escape_debug(self) -> string
```

Returns the text as `Debug` writes it, without the outer quotes.
Example: `"tab\there".escape_debug() == "tab\\there"`.
See [std-text.escape.debug](spec/std/text.md#r-std-text.escape.debug).

<a id="string.escape_default"></a>
### `string.escape_default`

```hd
pub fn escape_default(self) -> string
```

Escapes everything outside printable ASCII, Rust's `escape_default`: `\t`, `\r`, `\n`, `\'`, `\"` and `\\`, other scalars as `\u{hex}`.
Example: `"é\n".escape_default() == "\\u{e9}\\n"`.
See [std-text.escape.default](spec/std/text.md#r-std-text.escape.default).

<a id="string.from_utf8"></a>
### `string.from_utf8`

```hd
pub fn from_utf8(bytes: List[u8]) -> Result[string, Utf8Error]
```

Decodes well-formed UTF-8 bytes into a string, or the first malformed sequence.
See [std-text.utf8.round-trip](spec/std/text.md#r-std-text.utf8.round-trip).

<a id="string.from_utf8_lossy"></a>
### `string.from_utf8_lossy`

```hd
pub fn from_utf8_lossy(bytes: List[u8]) -> string
```

Decodes UTF-8, replacing each malformed sequence with U+FFFD as Rust does.
See [std-text.utf8.from-utf8-lossy](spec/std/text.md#r-std-text.utf8.from-utf8-lossy).

<a id="string.is_empty"></a>
### `string.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the string has no characters.
See [std-text.more.is-empty](spec/std/text.md#r-std-text.more.is-empty).

<a id="string.starts_with"></a>
### `string.starts_with`

```hd
pub fn starts_with(&self, prefix: string) -> bool
```

True when the string begins with `prefix`.
See [std-text.string.starts-with](spec/std/text.md#r-std-text.string.starts-with).

<a id="string.ends_with"></a>
### `string.ends_with`

```hd
pub fn ends_with(&self, suffix: string) -> bool
```

True when the string ends with `suffix`.
See [std-text.more.ends-with](spec/std/text.md#r-std-text.more.ends-with).

<a id="string.contains"></a>
### `string.contains`

```hd
pub fn contains(&self, needle: string) -> bool
```

True when `needle` occurs in the string.
See [std-text.more.contains](spec/std/text.md#r-std-text.more.contains).

<a id="string.find"></a>
### `string.find`

```hd
pub fn find(&self, needle: string) -> usize?
```

Returns the byte offset of the first occurrence of `needle`, in `.Some`, or `.None`.
See [std-text.more.find](spec/std/text.md#r-std-text.more.find).

<a id="string.rfind"></a>
### `string.rfind`

```hd
pub fn rfind(&self, needle: string) -> usize?
```

Returns the byte offset of the last occurrence of `needle`, in `.Some`, or `.None`.
See [std-text.rfind](spec/std/text.md#r-std-text.rfind).

<a id="string.splitn"></a>
### `string.splitn`

```hd
pub fn splitn(self, separator: string, n: usize) -> List[string]
```

Splits at the first `n - 1` occurrences of `separator`; the last piece holds the rest.
See [std-text.splitn](spec/std/text.md#r-std-text.splitn).

<a id="string.split"></a>
### `string.split`

```hd
pub fn split(self, separator: string) -> Split
```

Splits the string around each occurrence of `separator`, in order.
See [std-text.string.split](spec/std/text.md#r-std-text.string.split).

<a id="string.rsplit"></a>
### `string.rsplit`

```hd
pub fn rsplit(self, separator: string) -> RSplit
```

Splits from the end, preserving the same empty-separator scalar convention as split.
See [std-text.rsplit.decl](spec/std/text.md#r-std-text.rsplit.decl).

<a id="string.rsplitn"></a>
### `string.rsplitn`

```hd
pub fn rsplitn(self, separator: string, n: usize) -> List[string]
```

Returns at most n pieces from the end; the final piece holds the remaining prefix.
See [std-text.rsplitn.decl](spec/std/text.md#r-std-text.rsplitn.decl).

<a id="string.rsplit_once"></a>
### `string.rsplit_once`

```hd
pub fn rsplit_once(self, separator: string) -> (string, string)?
```

Splits around the last occurrence of a literal separator.
See [std-text.rsplit-once.decl](spec/std/text.md#r-std-text.rsplit-once.decl).

<a id="string.split_terminator"></a>
### `string.split_terminator`

```hd
pub fn split_terminator(self, separator: string) -> SplitTerminator
```

Splits in source order, omitting the final empty piece.
See [std-text.split-terminator.decl](spec/std/text.md#r-std-text.split-terminator.decl).

<a id="string.matches"></a>
### `string.matches`

```hd
pub fn matches(self, needle: string) -> Matches
```

Returns non-overlapping literal matches in source order.
See [std-text.matches.decl](spec/std/text.md#r-std-text.matches.decl).

<a id="string.match_indices"></a>
### `string.match_indices`

```hd
pub fn match_indices(self, needle: string) -> MatchIndices
```

Returns byte offsets and views of non-overlapping literal matches.
See [std-text.match-indices.decl](spec/std/text.md#r-std-text.match-indices.decl).

<a id="string.replace"></a>
### `string.replace`

```hd
pub fn replace(self, old: string, replacement: string) -> string
```

Returns the string with each occurrence of `old` replaced by `replacement`.
See [std-text.string.replace](spec/std/text.md#r-std-text.string.replace).

<a id="string.replacen"></a>
### `string.replacen`

```hd
pub fn replacen(self, old: string, replacement: string, count: usize) -> string
```

Replaces at most count non-overlapping occurrences, including empty-pattern scalar boundaries.
See [std-text.replacen.decl](spec/std/text.md#r-std-text.replacen.decl).

<a id="string.trim"></a>
### `string.trim`

```hd
pub fn trim(self) -> string
```

Returns the string without whitespace at either end.
See [std-text.string.trim](spec/std/text.md#r-std-text.string.trim).

<a id="string.trim_start"></a>
### `string.trim_start`

```hd
pub fn trim_start(self) -> string
```

Returns the string without whitespace at its start.
See [std-text.more.trim-ends](spec/std/text.md#r-std-text.more.trim-ends).

<a id="string.trim_end"></a>
### `string.trim_end`

```hd
pub fn trim_end(self) -> string
```

Returns the string without whitespace at its end.
See [std-text.more.trim-ends](spec/std/text.md#r-std-text.more.trim-ends).

<a id="string.trim_matches"></a>
### `string.trim_matches`

```hd
pub fn trim_matches(self, chars: string) -> string
```

Removes any scalar in chars from both ends, returning a shared view.
See [std-text.trim-matches.decl](spec/std/text.md#r-std-text.trim-matches.decl).

<a id="string.trim_start_matches"></a>
### `string.trim_start_matches`

```hd
pub fn trim_start_matches(self, chars: string) -> string
```

Removes any scalar in chars from the start.
See [std-text.trim-matches.start](spec/std/text.md#r-std-text.trim-matches.start).

<a id="string.trim_end_matches"></a>
### `string.trim_end_matches`

```hd
pub fn trim_end_matches(self, chars: string) -> string
```

Removes any scalar in chars from the end.
See [std-text.trim-matches.end](spec/std/text.md#r-std-text.trim-matches.end).

<a id="string.lower"></a>
### `string.lower`

```hd
pub fn lower(self) -> string
```

Returns the string in lowercase.
See [std-text.string.lower](spec/std/text.md#r-std-text.string.lower).

<a id="string.upper"></a>
### `string.upper`

```hd
pub fn upper(self) -> string
```

Returns the string in uppercase.
See [std-text.more.upper](spec/std/text.md#r-std-text.more.upper).

<a id="string.strip_prefix"></a>
### `string.strip_prefix`

```hd
pub fn strip_prefix(self, prefix: string) -> string?
```

Returns the string without its `prefix` when it starts with it, in `.Some`, or `.None`.
See [std-text.more.strip](spec/std/text.md#r-std-text.more.strip).

<a id="string.strip_suffix"></a>
### `string.strip_suffix`

```hd
pub fn strip_suffix(self, suffix: string) -> string?
```

Returns the string without its `suffix` when it ends with it, in `.Some`, or `.None`.
See [std-text.more.strip](spec/std/text.md#r-std-text.more.strip).

<a id="string.lines"></a>
### `string.lines`

```hd
pub fn lines(self) -> Lines
```

Splits the string into its lines, without their endings.
See [std-text.string.lines](spec/std/text.md#r-std-text.string.lines).

<a id="string.repeat"></a>
### `string.repeat`

```hd
pub fn repeat(self, count: usize) -> string
```

Joins `count` copies of the string.
See [std-text.string.repeat](spec/std/text.md#r-std-text.string.repeat).

<a id="string.split_once"></a>
### `string.split_once`

```hd
pub fn split_once(self, separator: string) -> (string, string)?
```

Splits around the first occurrence of `separator`, in `.Some`, or `.None` when there is none.
See [std-text.split-once](spec/std/text.md#r-std-text.split-once).

<a id="string.split_whitespace"></a>
### `string.split_whitespace`

```hd
pub fn split_whitespace(self) -> SplitWhitespace
```

Splits on runs of whitespace, with no empty pieces.
See [std-text.split-whitespace](spec/std/text.md#r-std-text.split-whitespace).

<a id="string.pad_start"></a>
### `string.pad_start`

```hd
pub fn pad_start(self, width: usize, fill: char = ' ') -> string
```

Pads the string on the left with `fill` until it is `width` characters long.
See [std-text.pad.start](spec/std/text.md#r-std-text.pad.start).

<a id="string.pad_end"></a>
### `string.pad_end`

```hd
pub fn pad_end(self, width: usize, fill: char = ' ') -> string
```

Pads the string on the right with `fill` until it is `width` characters long.
See [std-text.pad.end](spec/std/text.md#r-std-text.pad.end).

<a id="string.pad_center"></a>
### `string.pad_center`

```hd
pub fn pad_center(self, width: usize, fill: char = ' ') -> string
```

Centers the string to width scalars; an odd extra fill goes on the right.
See [std-text.pad.center](spec/std/text.md#r-std-text.pad.center).

<a id="string.count"></a>
### `string.count`

```hd
pub fn count(&self, needle: string) -> usize
```

Returns the number of occurrences of `needle` in the string.
See [std-text.count](spec/std/text.md#r-std-text.count).

<a id="string.split_inclusive"></a>
### `string.split_inclusive`

```hd
pub fn split_inclusive(self, separator: string) -> SplitInclusive
```

Splits after each occurrence of `separator`, keeping it at the end of its piece.
See [std-text.split-inclusive.decl](spec/std/text.md#r-std-text.split-inclusive.decl).

<a id="string.rmatches"></a>
### `string.rmatches`

```hd
pub fn rmatches(self, needle: string) -> RMatches
```

Returns non-overlapping literal matches searched from the end.
See [std-text.rmatches.decl](spec/std/text.md#r-std-text.rmatches.decl).

<a id="string.rmatch_indices"></a>
### `string.rmatch_indices`

```hd
pub fn rmatch_indices(self, needle: string) -> RMatchIndices
```

Returns byte offsets and views of non-overlapping literal matches searched from the end.
See [std-text.rmatch-indices.decl](spec/std/text.md#r-std-text.rmatch-indices.decl).

<a id="string.encode_utf16"></a>
### `string.encode_utf16`

```hd
pub fn encode_utf16(self) -> EncodeUtf16
```

Iterates the string's UTF-16 code units.
See [std-text.utf8.encode-utf16](spec/std/text.md#r-std-text.utf8.encode-utf16).

<a id="char"></a>
## `char`

```hd
impl char
```

<a id="char.is_ascii_digit"></a>
### `char.is_ascii_digit`

```hd
pub fn is_ascii_digit(self) -> bool
```

True when the character is an ASCII digit `0` to `9`.
See [std-text.char.ascii-digit](spec/std/text.md#r-std-text.char.ascii-digit).

<a id="char.is_alphabetic"></a>
### `char.is_alphabetic`

```hd
pub fn is_alphabetic(self) -> bool
```

True when the character has the Unicode Alphabetic property.
See [std-text.char.alphabetic](spec/std/text.md#r-std-text.char.alphabetic).

<a id="char.is_uppercase"></a>
### `char.is_uppercase`

```hd
pub fn is_uppercase(self) -> bool
```

True when the character has the Unicode Uppercase property.
See [std-text.char.uppercase](spec/std/text.md#r-std-text.char.uppercase).

<a id="char.is_alphanumeric"></a>
### `char.is_alphanumeric`

```hd
pub fn is_alphanumeric(self) -> bool
```

True when the character is alphabetic or a digit.
See [std-text.char.alphanumeric](spec/std/text.md#r-std-text.char.alphanumeric).

<a id="char.is_whitespace"></a>
### `char.is_whitespace`

```hd
pub fn is_whitespace(self) -> bool
```

True when the character has the Unicode White_Space property.
See [std-text.char.whitespace](spec/std/text.md#r-std-text.char.whitespace).

<a id="char.to_digit"></a>
### `char.to_digit`

```hd
pub fn to_digit(self, radix: u32) -> u32?
```

Reads the character as a digit of `radix` (2 to 36), or `.None` when it is not one.
See [std-text.char.to-digit](spec/std/text.md#r-std-text.char.to-digit).

<a id="char.to_u32"></a>
### `char.to_u32`

```hd
pub fn to_u32(self) -> u32
```

Returns the character's Unicode scalar value.
See [std-text.char.to-u32](spec/std/text.md#r-std-text.char.to-u32).

<a id="char.is_ascii"></a>
### `char.is_ascii`

```hd
pub fn is_ascii(self) -> bool
```

True for the ASCII range, U+0000 to U+007F.
See [std-text.char.ascii](spec/std/text.md#r-std-text.char.ascii).

<a id="char.is_ascii_alphabetic"></a>
### `char.is_ascii_alphabetic`

```hd
pub fn is_ascii_alphabetic(self) -> bool
```

True for an ASCII letter, `A` to `Z` or `a` to `z`.
See [std-text.char.ascii-alphabetic](spec/std/text.md#r-std-text.char.ascii-alphabetic).

<a id="char.is_ascii_alphanumeric"></a>
### `char.is_ascii_alphanumeric`

```hd
pub fn is_ascii_alphanumeric(self) -> bool
```

True for an ASCII letter or digit.
See [std-text.char.ascii-alphanumeric](spec/std/text.md#r-std-text.char.ascii-alphanumeric).

<a id="char.is_ascii_whitespace"></a>
### `char.is_ascii_whitespace`

```hd
pub fn is_ascii_whitespace(self) -> bool
```

True for ASCII whitespace as WHATWG defines it: space, tab, line feed, form feed and carriage return.
See [std-text.char.ascii-whitespace](spec/std/text.md#r-std-text.char.ascii-whitespace).

<a id="char.is_ascii_punctuation"></a>
### `char.is_ascii_punctuation`

```hd
pub fn is_ascii_punctuation(self) -> bool
```

True for an ASCII punctuation or symbol character: the graphic ASCII characters that are not letters or digits.
See [std-text.char.ascii-punctuation](spec/std/text.md#r-std-text.char.ascii-punctuation).

<a id="char.is_ascii_hexdigit"></a>
### `char.is_ascii_hexdigit`

```hd
pub fn is_ascii_hexdigit(self) -> bool
```

True for an ASCII hexadecimal digit: `0` to `9`, `a` to `f` or `A` to `F`.
See [std-text.char.ascii-hexdigit](spec/std/text.md#r-std-text.char.ascii-hexdigit).

<a id="char.is_ascii_lowercase"></a>
### `char.is_ascii_lowercase`

```hd
pub fn is_ascii_lowercase(self) -> bool
```

True for an ASCII lowercase letter, `a` to `z`.
See [std-text.char.ascii-lowercase](spec/std/text.md#r-std-text.char.ascii-lowercase).

<a id="char.is_ascii_uppercase"></a>
### `char.is_ascii_uppercase`

```hd
pub fn is_ascii_uppercase(self) -> bool
```

True for an ASCII uppercase letter, `A` to `Z`.
See [std-text.char.ascii-uppercase](spec/std/text.md#r-std-text.char.ascii-uppercase).

<a id="char.is_ascii_control"></a>
### `char.is_ascii_control`

```hd
pub fn is_ascii_control(self) -> bool
```

True for an ASCII control character: U+0000 to U+001F, or U+007F.
See [std-text.char.ascii-control](spec/std/text.md#r-std-text.char.ascii-control).

<a id="char.is_control"></a>
### `char.is_control`

```hd
pub fn is_control(self) -> bool
```

True for a control character: general category Cc, U+0000 to U+001F and U+007F to U+009F.
See [std-text.char.control](spec/std/text.md#r-std-text.char.control).

<a id="char.is_digit"></a>
### `char.is_digit`

```hd
pub fn is_digit(self, radix: u32) -> bool
```

True when the character is a digit of `radix` (2 to 36), as `to_digit` reads it.
See [std-text.char.digit](spec/std/text.md#r-std-text.char.digit).

<a id="char.is_lowercase"></a>
### `char.is_lowercase`

```hd
pub fn is_lowercase(self) -> bool
```

True when the character has the Unicode Lowercase property.
See [std-text.char.lowercase](spec/std/text.md#r-std-text.char.lowercase).

<a id="char.is_numeric"></a>
### `char.is_numeric`

```hd
pub fn is_numeric(self) -> bool
```

True when the character's general category is Nd, Nl or No.
See [std-text.char.numeric](spec/std/text.md#r-std-text.char.numeric).

<a id="char.to_lowercase"></a>
### `char.to_lowercase`

```hd
pub fn to_lowercase(self) -> string
```

The lowercase mapping, which may be several characters, as `string.lower` gives it.
See [std-text.char.to-lowercase](spec/std/text.md#r-std-text.char.to-lowercase).

<a id="char.to_uppercase"></a>
### `char.to_uppercase`

```hd
pub fn to_uppercase(self) -> string
```

The uppercase mapping, which may be several characters, as `string.upper` gives it.
See [std-text.char.to-uppercase](spec/std/text.md#r-std-text.char.to-uppercase).

<a id="char.to_ascii_lowercase"></a>
### `char.to_ascii_lowercase`

```hd
pub fn to_ascii_lowercase(self) -> char
```

The character with an ASCII uppercase letter made lowercase; any other character unchanged.
See [std-text.char.to-ascii-lowercase](spec/std/text.md#r-std-text.char.to-ascii-lowercase).

<a id="char.to_ascii_uppercase"></a>
### `char.to_ascii_uppercase`

```hd
pub fn to_ascii_uppercase(self) -> char
```

The character with an ASCII lowercase letter made uppercase; any other character unchanged.
See [std-text.char.to-ascii-uppercase](spec/std/text.md#r-std-text.char.to-ascii-uppercase).

<a id="char.eq_ignore_ascii_case"></a>
### `char.eq_ignore_ascii_case`

```hd
pub fn eq_ignore_ascii_case(self, other: char) -> bool
```

True when the two characters are equal once ASCII letters are made lowercase.
See [std-text.char.eq-ignore-ascii-case](spec/std/text.md#r-std-text.char.eq-ignore-ascii-case).

<a id="char.len_utf8"></a>
### `char.len_utf8`

```hd
pub fn len_utf8(self) -> usize
```

The number of bytes the character takes in UTF-8: 1 to 4.
See [std-text.char.len-utf8](spec/std/text.md#r-std-text.char.len-utf8).

Reference: [std.text](spec/std/text.md)
