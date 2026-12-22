# Module `std.text`

Work with text: search, split, trim, convert and build `string` values.

A `string` is immutable UTF-8 text, and its methods live here: searching
(`std.text.string.contains`, `std.text.string.find`), splitting (`std.text.string.split`, `std.text.string.lines`, `std.text.string.split_whitespace`),
trimming, replacing, changing case and reading numbers (`parse`). Offsets
and lengths count bytes, not characters, so use `std.text.string.chars` to go one character
at a time. Methods that cut a string return views of the original, not
copies. To build a long string from many pieces, push them into a
`std.text.StringBuilder` instead of joining with `+` in a loop. To join a list of
strings, call `join` on the list. To turn values into text, use string
templates such as `"total: $count"`.

Most programs need only `std.text.string.split`, `std.text.string.trim`, `std.text.string.parse` and
`std.text.StringBuilder`.

## Examples

```hd
use std.text.StringBuilder

line := "  name = Ada Lovelace  "
let (key, value) = line.trim().split_once("=").unwrap()
assert_equal(key.trim(), "name")
assert_equal(value.trim().upper(), "ADA LOVELACE")

words := "the quick brown fox".split_whitespace().map(fn(word): word.len()).collect::[List[usize]]()
assert_equal(words, [3, 5, 5, 3])
assert_equal("42".parse::[i64](), .Ok(42))

out := StringBuilder::new()
for word in ["a", "b", "c"]:
    out.push(word)
    out.push("-")
assert_equal(out.build(), "a-b-c-")
```

## `EscapeError`

```hd
pub struct EscapeError:
    pub position: usize
```

A malformed escape in text given to `std.text.process_escapes`; `position` is the byte offset of the problem.

### `EscapeError.position`

```hd
pub position: usize
```

The byte offset of the first character that makes the expression malformed.

- `impl Debug for EscapeError` (derived)
- `impl Eq for EscapeError` (derived)

## `StringBuilder`

```hd
pub struct StringBuilder:
    # private fields omitted
```

A string you build by adding pieces, cheaper than joining with `+` in a
loop.

Use it when a loop produces output: a report, a rendered page, a log buffer.
Create it with `StringBuilder::new()`, add with `std.text.StringBuilder.push` or `std.text.StringBuilder.push_char`, and
call `std.text.StringBuilder.build` once to get the string and empty the builder. It is shared, so
`std.text.StringBuilder.push` changes it in place, even through a function that receives it. For a
short, fixed number of pieces, a string template is simpler.

### Examples

```hd
use std.text.StringBuilder

fn render(rows: List[(string, i64)]) -> string:
    out := StringBuilder::new()
    for (name, count) in rows:
        out.push(name.pad_end(8))
        out.push("${count}\n")
    out.build()

assert_equal(render([("apples", 3), ("pears", 12)]), "apples  3\npears   12\n")
```

### `StringBuilder.new`

```hd
pub fn new() -> *mut StringBuilder
```

Returns an empty builder.

### `StringBuilder.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> *mut StringBuilder
```

Returns an empty builder with room for at least `capacity` bytes, so a large known size avoids growing.

### `StringBuilder.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many bytes the builder can hold before it must grow.

### `StringBuilder.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Gives back unused room without changing the text.

### `StringBuilder.push`

```hd
pub fn push(&mut self, text: string) -> void
```

Adds `text` at the end of the builder.

Takes O(1) amortized time per byte appended, which is why a builder
beats joining with `+` in a loop, where each join copies everything so
far.

#### Examples

```hd
use std.text.StringBuilder

out := StringBuilder::new()
out.push("ab")
out.push("cd")
assert_equal(out.build(), "abcd")
```

### `StringBuilder.push_char`

```hd
pub fn push_char(&mut self, c: char) -> void
```

Adds the character `c` at the end of the builder.

#### Examples

```hd
use std.text.StringBuilder

out := StringBuilder::new()
out.push_char('é')
assert_equal(out.build(), "é")
```

### `StringBuilder.push_ascii`

```hd
pub fn push_ascii(&mut self, byte: u8) -> void
```

Adds one ASCII byte at the end of the builder; a byte of 128 or more
panics.

### `StringBuilder.reserve`

```hd
pub fn reserve(&mut self, count: usize) -> void
```

Makes room for at least `count` more bytes, adding nothing.

### `StringBuilder.truncate`

```hd
pub fn truncate(&mut self, length: usize) -> void
```

Cuts the text to `length` bytes, which must fall between characters; a
larger length changes nothing.

#### Examples

```hd
use std.text.StringBuilder

out := StringBuilder::new()
out.push("hello")
out.truncate(2)
assert_equal(out.build(), "he")
```

### `StringBuilder.pop`

```hd
pub fn pop(&mut self) -> char?
```

Removes and returns the last character, or `.None` when the builder is empty.

### `StringBuilder.insert`

```hd
pub fn insert(&mut self, index: usize, value: char) -> void
```

Inserts the character `value` at byte offset `index`, which must fall between characters.

### `StringBuilder.clear`

```hd
pub fn clear(&mut self) -> void
```

Empties the builder and keeps its room.

### `StringBuilder.build`

```hd
pub fn build(&mut self) -> string
```

Returns everything pushed so far as one string and empties the builder.

The builder can be used again afterwards.

#### Examples

```hd
use std.text.StringBuilder

out := StringBuilder::new()
out.push("a")
assert_equal(out.build(), "a")
assert_equal(out.build(), "")
```

### `StringBuilder.len`

```hd
pub fn len(&self) -> usize
```

Returns the length of the builder's text in bytes.

### `StringBuilder.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the builder holds no text.

### `StringBuilder.insert_str`

```hd
pub fn insert_str(&mut self, index: usize, text: string) -> void
```

Inserts `text` at byte offset `index`, which must fall between characters.

### `StringBuilder.remove`

```hd
pub fn remove(&mut self, index: usize) -> char
```

Removes and returns the character that starts at byte offset `index`.

### `StringBuilder.retain`

```hd
pub fn retain[F < FnMut(char) -> bool](&mut self, keep: F) -> void
```

Keeps only the characters for which `keep` returns true.

### `StringBuilder.drain`

```hd
pub fn drain(&mut self, range: Range[usize]) -> Chars
```

Removes the bytes in `range` and iterates the characters removed.

### `StringBuilder.replace_range`

```hd
pub fn replace_range(&mut self, range: Range[usize], text: string) -> void
```

Replaces the bytes in `range` with `text`.

### `StringBuilder.split_off`

```hd
pub fn split_off(&mut self, at: usize) -> string
```

Cuts the builder at byte offset `at` and returns the removed tail as a string.

- `impl TextBuilderValue for StringBuilder`
- `impl TextSink for StringBuilder`
- `impl Debug for StringBuilder`

## `Split`

```hd
pub struct Split:
    # private fields omitted
```

A lazy cursor over the pieces from `std.text.string.split`.

- `impl Iterator[string] for Split`

## `RSplit`

```hd
pub struct RSplit:
    # private fields omitted
```

A lazy cursor over pieces from the end of a string.

- `impl Iterator[string] for RSplit`

## `SplitTerminator`

```hd
pub struct SplitTerminator:
    # private fields omitted
```

A split cursor that omits its final empty piece.

- `impl Iterator[string] for SplitTerminator`

## `MatchIndices`

```hd
pub struct MatchIndices:
    # private fields omitted
```

A lazy cursor over literal match byte offsets and source views.

- `impl Iterator[(usize, string)] for MatchIndices`

## `Matches`

```hd
pub struct Matches:
    # private fields omitted
```

A lazy cursor over non-overlapping literal source views.

- `impl Iterator[string] for Matches`

## `Lines`

```hd
pub struct Lines:
    # private fields omitted
```

A lazy cursor over the lines from `std.text.string.lines`.

- `impl Iterator[string] for Lines`

## `SplitWhitespace`

```hd
pub struct SplitWhitespace:
    # private fields omitted
```

A lazy cursor over the Unicode whitespace-separated words of a string.

- `impl Iterator[string] for SplitWhitespace`

## `Chars`

```hd
pub struct Chars:
    # private fields omitted
```

The cursor of a string's `std.text.string.chars`: its characters in order.

- `impl Iterator[char] for Chars`
- `impl DoubleEndedIterator[char] for Chars`

## `CharIndices`

```hd
pub struct CharIndices:
    # private fields omitted
```

The cursor of a string's `std.text.string.char_indices`: `(byte offset, character)` pairs in order.

- `impl Iterator[(usize, char)] for CharIndices`
- `impl DoubleEndedIterator[(usize, char)] for CharIndices`

## `Bytes`

```hd
pub struct Bytes:
    # private fields omitted
```

The cursor of a string's `std.text.string.bytes`: its bytes in order.

- `impl Iterator[u8] for Bytes`
- `impl DoubleEndedIterator[u8] for Bytes`
- `impl ExactSizeIterator[u8] for Bytes`

## `SplitInclusive`

```hd
pub struct SplitInclusive:
    # private fields omitted
```

A split cursor whose pieces keep their separator.

- `impl Iterator[string] for SplitInclusive`

## `RMatchIndices`

```hd
pub struct RMatchIndices:
    # private fields omitted
```

A lazy cursor over literal match byte offsets and views, from the end.

- `impl Iterator[(usize, string)] for RMatchIndices`

## `RMatches`

```hd
pub struct RMatches:
    # private fields omitted
```

A lazy cursor over non-overlapping literal source views, from the end.

- `impl Iterator[string] for RMatches`

## `EncodeUtf16`

```hd
pub struct EncodeUtf16:
    # private fields omitted
```

The cursor of a string's `std.text.string.encode_utf16`: its UTF-16 code units in order.

- `impl Iterator[u16] for EncodeUtf16`

## `Utf8Error`

```hd
@error
pub enum Utf8Error:
    @error("invalid UTF-8 sequence at byte $position")
    InvalidSequence(position: usize)
    @error("incomplete UTF-8 sequence at byte $position")
    Truncated(position: usize)
```

Why bytes are not valid UTF-8: `InvalidSequence` is a bad byte sequence, `Truncated` means the bytes end in the middle of a character.

Both carry the byte offset where the problem starts. `string::from_utf8`
returns it.

- `impl Display for Utf8Error`
- `impl Error for Utf8Error`
- `impl Debug for Utf8Error` (derived)
- `impl Eq for Utf8Error` (derived)

## `ParseBoolError`

```hd
@error
pub enum ParseBoolError:
    @error("provided string was not `true` or `false`")
    Invalid
```

The error of reading a `bool` from text that is neither `true` nor `false`.

Only those exact lowercase words are accepted.

- `impl Display for ParseBoolError`
- `impl Error for ParseBoolError`
- `impl Debug for ParseBoolError` (derived)
- `impl Eq for ParseBoolError` (derived)

## `ParseCharError`

```hd
@error
pub enum ParseCharError:
    @error("cannot parse a character from empty text")
    Empty
    @error("text has more than one character")
    TooMany
```

The error of reading a `char` from text that is empty (`Empty`) or has more than one character (`TooMany`).

- `impl Display for ParseCharError`
- `impl Error for ParseCharError`
- `impl Debug for ParseCharError` (derived)
- `impl Eq for ParseCharError` (derived)

## `Parse`

```hd
pub trait Parse:
    type Error
    fn parse(text: string) -> Result[Self, Self::Error]
```

A type that can be read from text, so that `text.parse::[T]()` works for it.

Implement `parse` to build a `Self` from the whole text, or an `Error` that
says why not. The numbers, `bool`, `char` and `string` already implement it.

### Examples

```hd
use std.text.Parse

struct Point:
    x: i64
    y: i64

impl Parse for Point:
    type Error = string

    fn parse(text: string) -> Result[Point, string]:
        let .Some((left, right)) = text.split_once(",") else:
            return .Err("expected x,y")
        match (left.trim().parse::[i64](), right.trim().parse::[i64]()):
            (.Ok(x), .Ok(y)) => .Ok(Point { x, y })
            _ => .Err("expected two numbers")

point := "3, 4".parse::[Point]().unwrap()
assert_equal(point.x + point.y, 7)
assert_equal("3;4".parse::[Point]().is_err(), true)
```

## `r`

```hd
@str_prefix
pub fn r(t: Template[*dyn Display]) -> string
```

The raw string prefix: `r"..."` keeps backslashes as written, and still
fills in `$value` pieces.

Use it for text full of backslashes, such as Windows paths or regular
expressions.

### Examples

```hd
use std.text.r

pattern := r"\d+\.\d+"
assert_equal(pattern.len(), 8)
price := 5
assert_equal(r"cost \n $price", "cost \\n 5")
```

## `interpolate`

```hd
pub fn interpolate[T < Display](t: Template[T]) -> string
```

Joins a template's literal pieces with the `Display` text of its values.

It is the function behind ordinary `"... $value ..."` strings, and the one to
call when you write your own string prefix. Day to day, write a string
template and do not call it directly.

## `process_escapes`

```hd
pub fn process_escapes(text: string) -> Result[string, EscapeError]
```

Replaces the escape sequences in `text` with the characters they stand for.

Use it to read text that was written with string-literal escapes, such as
`\n`, `\t`, `\u{e9}`, `\"` and `\\`. A broken escape, such as a lone
backslash at the end, is an `std.text.EscapeError` at its byte offset.

### Examples

```hd
use std.text.process_escapes

assert_equal(process_escapes("a\\tb"), .Ok("a\tb"))
assert_equal(process_escapes("\\u{e9}"), .Ok("\u{e9}"))
assert(process_escapes("bad\\").is_err())
```

## `string`

```hd
impl string
```

### `string.to_utf8`

```hd
pub fn to_utf8(self) -> List[u8]
```

Returns the string's UTF-8 bytes as a new list.

Use it to write text with a function that takes bytes, such as
`std.fs.write_bytes`. `string::from_utf8` goes the other way.

#### Examples

```hd
assert_equal("hé".to_utf8(), [104, 195, 169])
```

### `string.len`

```hd
pub fn len(&self) -> usize
```

Returns the length of the string in bytes, not characters.

Takes O(1) time, because the length is stored. It counts bytes, so it is
not the number of characters.

`"é"` is 2 bytes. To count characters, use `s.chars().count()`.

#### Examples

```hd
assert_equal("abc".len(), 3)
assert_equal("é".len(), 2)
assert_equal("é".chars().count(), 1)
```

### `string.parse`

```hd
pub fn parse[T < Parse](self) -> Result[T, T::Error]
```

Reads the whole string as a `T`, such as a number or a `bool`.

Name the target type: `text.parse::[i64]()`. Surrounding spaces make it
fail, so `std.text.string.trim` first when the input may have them. For `bool`, only
`true` and `false` work.

#### Errors

For numbers the error is a `std.num.ParseNumberError` that tells empty text, bad
digits and out of range apart.

#### Examples

```hd
assert_equal("42".parse::[i64](), .Ok(42))
assert_equal(" 42 ".trim().parse::[u8](), .Ok(42))
assert_equal("2.5".parse::[f64](), .Ok(2.5))
assert_equal("true".parse::[bool](), .Ok(true))
assert("4x".parse::[i64]().is_err())
assert("300".parse::[u8]().is_err())
```

### `string.chars`

```hd
pub fn chars(self) -> Chars
```

Iterates the characters (Unicode scalar values) of the string, front to
back.

Takes O(n) time to walk the whole string, since characters have
different widths. Use `std.text.string.len` when you need bytes.

Use it to process text one character at a time. Reverse it with `.rev()`
to go from the end.

#### Examples

```hd
letters := "héllo".chars().collect::[List[char]]()
assert_equal(letters.len(), 5)
assert_equal(letters[1], 'é')
```

### `string.char_indices`

```hd
pub fn char_indices(self) -> CharIndices
```

Iterates `(byte offset, character)` pairs.

Use it when you need to cut the string at a character you found, since
`std.text.string.slice` takes byte offsets.

#### Examples

```hd
pairs := "aé!".char_indices().collect::[List[(usize, char)]]()
assert_equal(pairs, [(0, 'a'), (1, 'é'), (3, '!')])
```

### `string.bytes`

```hd
pub fn bytes(self) -> Bytes
```

Iterates the bytes of the string, one `u8` at a time.

Use it for ASCII protocols and checksums. For text with non-ASCII
characters, a byte is not a character; use `std.text.string.chars`.

#### Examples

```hd
total := "abc".bytes().map(fn(byte): usize(byte)).sum()
assert_equal(total, 294)
```

### `string.slice`

```hd
pub fn slice(self, start: usize, end: usize) -> string
```

Returns the part of the string from byte offset `start` up to `end`,
without copying.

Takes time at most proportional to the length of the piece. Both offsets
must be on character boundaries.

Use `std.text.string.get` when the offsets come from outside and may be wrong.

#### Panics

Both offsets must fall between characters and `start` must not be past
`end`, or it panics.

#### Examples

```hd
assert_equal("hello world".slice(6, 11), "world")
```

### `string.is_char_boundary`

```hd
pub fn is_char_boundary(&self, index: usize) -> bool
```

Tells whether byte offset `index` falls between two characters, which
the start and the end of the string do too.

Check it before `std.text.string.slice` when an offset may land inside a character.

#### Examples

```hd
assert("aé".is_char_boundary(1))
assert(!"aé".is_char_boundary(2))
assert("aé".is_char_boundary(3))
```

### `string.get`

```hd
pub fn get(self, start: usize, end: usize) -> string?
```

Returns the part from `start` up to `end`, or `.None` when the offsets
are reversed, past the end, or inside a character.

#### Panics

It is `std.text.string.slice` that does not panic.

#### Examples

```hd
assert_equal("hello".get(1, 3), .Some("el"))
assert_equal("hello".get(3, 9), .None)
assert_equal("aé".get(0, 2), .None)
```

### `string.split_at`

```hd
pub fn split_at(self, index: usize) -> (string, string)
```

Cuts the string into two parts at byte offset `index`.

#### Panics

The offset must fall between characters or it panics.

#### Examples

```hd
let (head, tail) = "key=value".split_at(3)
assert_equal(head, "key")
assert_equal(tail, "=value")
```

### `string.is_ascii`

```hd
pub fn is_ascii(&self) -> bool
```

Tells whether every byte is ASCII; the empty string counts.

Use it to take a fast path for plain text.

#### Examples

```hd
assert("hello".is_ascii())
assert(!"héllo".is_ascii())
```

### `string.to_ascii_lowercase`

```hd
pub fn to_ascii_lowercase(self) -> string
```

Returns the string with the letters `A` to `Z` made lowercase and every
other character unchanged.

Use it for protocol tokens such as header names. For human text with
accents, use `std.text.string.lower`.

#### Examples

```hd
assert_equal("Content-Type".to_ascii_lowercase(), "content-type")
assert_equal("ÉCOLE".to_ascii_lowercase(), "École")
```

### `string.to_ascii_uppercase`

```hd
pub fn to_ascii_uppercase(self) -> string
```

Returns the string with the letters `a` to `z` made uppercase and every
other character unchanged.

For human text with accents, use `std.text.string.upper`.

#### Examples

```hd
assert_equal("get".to_ascii_uppercase(), "GET")
```

### `string.eq_ignore_ascii_case`

```hd
pub fn eq_ignore_ascii_case(&self, other: string) -> bool
```

Compares two strings, treating `A` to `Z` as equal to `a` to `z`.

Use it for case-insensitive protocol words. Other characters must match
exactly.

#### Examples

```hd
assert("Accept".eq_ignore_ascii_case("ACCEPT"))
assert(!"é".eq_ignore_ascii_case("É"))
```

### `string.escape_debug`

```hd
pub fn escape_debug(self) -> string
```

Returns the string as `debug` writes it, with quotes, newlines and
backslashes escaped, but without the outer quotes.

Use it to show text in a log or an error message so that hidden
characters are visible.

#### Examples

```hd
assert_equal("tab\there".escape_debug(), "tab\\there")
```

### `string.escape_default`

```hd
pub fn escape_default(self) -> string
```

Returns the string with everything outside printable ASCII escaped:
`\t`, `\r`, `\n`, quotes and backslashes by name, other characters as
`\u{hex}`.

Use it when the output must be plain ASCII.

#### Examples

```hd
assert_equal("é\n".escape_default(), "\\u{e9}\\n")
```

### `string.from_utf8`

```hd
pub fn from_utf8(bytes: List[u8]) -> Result[string, Utf8Error]
```

Turns bytes into a string, or reports the first place that is not valid
UTF-8.

Use it for bytes that should be text, such as a network message. Call it
as `string::from_utf8(bytes)`. To accept bad input and keep going, use
`std.text.string.from_utf8_lossy`. `std.fs.read_text` does this for a whole file.

#### Examples

```hd
use std.text.Utf8Error

assert_equal(string::from_utf8([104, 105]), .Ok("hi"))
assert_equal(string::from_utf8([104, 255]), .Err(Utf8Error.InvalidSequence(1)))
```

### `string.from_utf8_lossy`

```hd
pub fn from_utf8_lossy(bytes: List[u8]) -> string
```

Turns bytes into a string, replacing each malformed part with the
replacement character `U+FFFD`.

Use it for log lines and other text where losing a character beats
failing. Use `std.text.string.from_utf8` when bad bytes must be an error.

#### Examples

```hd
assert_equal(string::from_utf8_lossy([104, 255, 105]), "h\u{fffd}i")
```

### `string.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the string has no characters.

A string of spaces is not empty; `std.text.string.trim` it first to test for that.

#### Examples

```hd
assert("".is_empty())
assert(!" ".is_empty())
assert(" ".trim().is_empty())
```

### `string.starts_with`

```hd
pub fn starts_with(&self, prefix: string) -> bool
```

Tells whether the string begins with `prefix`.

To also remove the prefix, use `std.text.string.strip_prefix`.

#### Examples

```hd
assert("https://example.com".starts_with("https://"))
assert(!"example.com".starts_with("https://"))
```

### `string.ends_with`

```hd
pub fn ends_with(&self, suffix: string) -> bool
```

Tells whether the string ends with `suffix`.

To also remove the suffix, use `std.text.string.strip_suffix`.

#### Examples

```hd
assert("main.hd".ends_with(".hd"))
```

### `string.contains`

```hd
pub fn contains(&self, needle: string) -> bool
```

Tells whether `needle` appears anywhere in the string.

Takes O(n) time in the length of the string for a short needle. Use
`std.text.string.find` when you also need the position.

The match is exact and case sensitive. To learn where it is, use `std.text.string.find`.

#### Examples

```hd
assert("error: disk full".contains("disk"))
assert(!"error: disk full".contains("Disk"))
```

### `string.find`

```hd
pub fn find(&self, needle: string) -> usize?
```

Returns the byte offset of the first `needle`, or `.None` when it is
absent.

Takes O(n) time in the length of the string for a short needle. It
returns the byte offset of the first match.

Use the offset with `std.text.string.slice`. To search from the end, use `std.text.string.rfind`.

#### Examples

```hd
assert_equal("a=b=c".find("="), .Some(1))
assert_equal("abc".find("z"), .None)
```

### `string.rfind`

```hd
pub fn rfind(&self, needle: string) -> usize?
```

Returns the byte offset of the last `needle`, or `.None` when it is
absent.

#### Examples

```hd
assert_equal("a=b=c".rfind("="), .Some(3))
```

### `string.splitn`

```hd
pub fn splitn(self, separator: string, n: usize) -> List[string]
```

Splits at the first `n - 1` separators, so the last piece keeps the
rest.

Use it when only the first fields are separate and the tail can contain
the separator, such as `key: value: more`. For two pieces, `std.text.string.split_once`
is simpler.

#### Examples

```hd
assert_equal("a:b:c:d".splitn(":", 3), ["a", "b", "c:d"])
```

### `string.split`

```hd
pub fn split(self, separator: string) -> Split
```

Iterates the pieces between each occurrence of `separator`, in order.

Adjacent separators give empty pieces, and a trailing separator gives a
final empty piece. Use `std.text.string.split_whitespace` for words, and `std.text.string.lines` for
lines. The pieces are views of the original string. An empty separator
splits into characters.

#### Examples

```hd
pieces := "a,b,,c".split(",").collect::[List[string]]()
assert_equal(pieces, ["a", "b", "", "c"])
```

### `string.rsplit`

```hd
pub fn rsplit(self, separator: string) -> RSplit
```

Iterates the pieces like `std.text.string.split`, but from the last to the first.

#### Examples

```hd
pieces := "a/b/c".rsplit("/").collect::[List[string]]()
assert_equal(pieces, ["c", "b", "a"])
```

### `string.rsplitn`

```hd
pub fn rsplitn(self, separator: string, n: usize) -> List[string]
```

Splits at the last `n - 1` separators, from the end; the final piece
holds the rest of the start.

#### Examples

```hd
assert_equal("a/b/c/d".rsplitn("/", 2), ["d", "a/b/c"])
```

### `string.rsplit_once`

```hd
pub fn rsplit_once(self, separator: string) -> (string, string)?
```

Splits around the last `separator` into the text before and after it, or
`.None` when it is absent.

Use it to separate a file extension or a final path component.

#### Examples

```hd
assert_equal("a.tar.gz".rsplit_once("."), .Some(("a.tar", "gz")))
assert_equal("noext".rsplit_once("."), .None)
```

### `string.split_terminator`

```hd
pub fn split_terminator(self, separator: string) -> SplitTerminator
```

Iterates the pieces like `std.text.string.split`, but does not give the empty piece
after a final separator.

Use it for text where each item ends with the separator.

#### Examples

```hd
pieces := "a;b;".split_terminator(";").collect::[List[string]]()
assert_equal(pieces, ["a", "b"])
```

### `string.matches`

```hd
pub fn matches(self, needle: string) -> Matches
```

Iterates the places where `needle` occurs, without overlap, as views of
the string.

Mostly useful with `std.text.string.count` and `std.text.string.match_indices`; `std.text.string.count` is simpler when
you only need the number.

#### Examples

```hd
found := "abab".matches("ab").collect::[List[string]]()
assert_equal(found, ["ab", "ab"])
```

### `string.match_indices`

```hd
pub fn match_indices(self, needle: string) -> MatchIndices
```

Iterates `(byte offset, match)` pairs for each non-overlapping `needle`.

#### Examples

```hd
found := "a-b-c".match_indices("-").collect::[List[(usize, string)]]()
assert_equal(found, [(1, "-"), (3, "-")])
```

### `string.replace`

```hd
pub fn replace(self, old: string, replacement: string) -> string
```

Returns the string with every `old` replaced by `replacement`.

Takes O(n) time and always builds a new string, even when nothing
matches.

The string itself does not change. To replace only the first few, use
`std.text.string.replacen`.

#### Examples

```hd
assert_equal("a-b-c".replace("-", "+"), "a+b+c")
```

### `string.replacen`

```hd
pub fn replacen(self, old: string, replacement: string, count: usize) -> string
```

Returns the string with the first `count` occurrences of `old` replaced
by `replacement`.

#### Examples

```hd
assert_equal("a-b-c".replacen("-", "+", 1), "a+b-c")
```

### `string.trim`

```hd
pub fn trim(self) -> string
```

Returns the string without whitespace at its start and end.

Takes time proportional to the whitespace removed, not to the whole
string.

Whitespace in the middle stays. Use it on input lines and fields before
comparing or parsing them.

#### Examples

```hd
assert_equal("  hi there \n".trim(), "hi there")
```

### `string.trim_start`

```hd
pub fn trim_start(self) -> string
```

Returns the string without whitespace at its start.

#### Examples

```hd
assert_equal("  hi ".trim_start(), "hi ")
```

### `string.trim_end`

```hd
pub fn trim_end(self) -> string
```

Returns the string without whitespace at its end.

Use it to drop the newline of a line you read.

#### Examples

```hd
assert_equal("hi \n".trim_end(), "hi")
```

### `string.trim_matches`

```hd
pub fn trim_matches(self, chars: string) -> string
```

Returns the string without any of the characters in `chars` at either
end.

`chars` is a set of characters, not a substring. To remove a whole
prefix or suffix once, use `std.text.string.strip_prefix` or `std.text.string.strip_suffix`.

#### Examples

```hd
assert_equal("--[x]--".trim_matches("-"), "[x]")
assert_equal("xyhixy".trim_matches("xy"), "hi")
```

### `string.trim_start_matches`

```hd
pub fn trim_start_matches(self, chars: string) -> string
```

Returns the string without any of the characters in `chars` at its
start.

#### Examples

```hd
assert_equal("007".trim_start_matches("0"), "7")
```

### `string.trim_end_matches`

```hd
pub fn trim_end_matches(self, chars: string) -> string
```

Returns the string without any of the characters in `chars` at its end.

#### Examples

```hd
assert_equal("3.1400".trim_end_matches("0"), "3.14")
```

### `string.lower`

```hd
pub fn lower(self) -> string
```

Returns the string in lowercase, using the full Unicode rules.

Takes O(n) time and builds a new string.

Use it for human text. For protocol tokens, `std.text.string.to_ascii_lowercase` is
faster and does not touch other characters.

#### Examples

```hd
assert_equal("Hello ÉCOLE".lower(), "hello école")
```

### `string.upper`

```hd
pub fn upper(self) -> string
```

Returns the string in uppercase, using the full Unicode rules.

Takes O(n) time and builds a new string. The result can be longer than
the original, as with `"ß"`.

Some characters become more than one: `"ß"` becomes `"SS"`.

#### Examples

```hd
assert_equal("hello".upper(), "HELLO")
assert_equal("straße".upper(), "STRASSE")
```

### `string.strip_prefix`

```hd
pub fn strip_prefix(self, prefix: string) -> string?
```

Returns the string without `prefix`, or `.None` when it does not start
with it.

Use it to test and remove in one step, for example to read a `key=`
option.

#### Examples

```hd
assert_equal("--name=Ada".strip_prefix("--name="), .Some("Ada"))
assert_equal("-n".strip_prefix("--"), .None)
```

### `string.strip_suffix`

```hd
pub fn strip_suffix(self, suffix: string) -> string?
```

Returns the string without `suffix`, or `.None` when it does not end
with it.

#### Examples

```hd
assert_equal("main.hd".strip_suffix(".hd"), .Some("main"))
assert_equal("main.rs".strip_suffix(".hd"), .None)
```

### `string.lines`

```hd
pub fn lines(self) -> Lines
```

Iterates the lines of the string without their line endings.

Splits on `\n` and drops a trailing `\r`, so it handles both Unix and
Windows line endings. A final line break does not add an empty line.

Both `\n` and `\r\n` end a line. A final line ending does not produce an
empty last line. Use it to read a file's text line by line.

#### Examples

```hd
rows := "a\r\nb\n\nc\n".lines().collect::[List[string]]()
assert_equal(rows, ["a", "b", "", "c"])
```

### `string.repeat`

```hd
pub fn repeat(self, count: usize) -> string
```

Returns the string repeated `count` times.

Takes time proportional to the length of the result.

#### Examples

```hd
assert_equal("ab".repeat(3), "ababab")
assert_equal("-".repeat(0), "")
```

### `string.split_once`

```hd
pub fn split_once(self, separator: string) -> (string, string)?
```

Splits around the first `separator` into the text before and after it,
or `.None` when it is absent.

Use it for `key=value` lines and similar pairs. For the last separator,
use `std.text.string.rsplit_once`.

#### Examples

```hd
assert_equal("name=Ada=L".split_once("="), .Some(("name", "Ada=L")))
assert_equal("novalue".split_once("="), .None)
```

### `string.split_whitespace`

```hd
pub fn split_whitespace(self) -> SplitWhitespace
```

Iterates the words of the string, separated by any run of whitespace,
with no empty pieces.

Use it to read columns separated by spaces or tabs.

#### Examples

```hd
words := "  one \t two\nthree ".split_whitespace().collect::[List[string]]()
assert_equal(words, ["one", "two", "three"])
```

### `string.pad_start`

```hd
pub fn pad_start(self, width: usize, fill: char = ' ') -> string
```

Adds `fill` characters at the start until the string is `width`
characters long.

A string already that long is returned as it is. Use it to right-align
numbers in a table.

#### Examples

```hd
assert_equal("7".pad_start(3, '0'), "007")
assert_equal("abc".pad_start(2), "abc")
```

### `string.pad_end`

```hd
pub fn pad_end(self, width: usize, fill: char = ' ') -> string
```

Adds `fill` characters at the end until the string is `width` characters
long.

Use it to left-align text in a table.

#### Examples

```hd
assert_equal("ab".pad_end(4, '.'), "ab..")
```

### `string.pad_center`

```hd
pub fn pad_center(self, width: usize, fill: char = ' ') -> string
```

Adds `fill` characters on both sides until the string is `width`
characters long; an odd extra one goes on the right.

#### Examples

```hd
assert_equal("ab".pad_center(5, '*'), "*ab**")
```

### `string.count`

```hd
pub fn count(&self, needle: string) -> usize
```

Returns how many times `needle` occurs in the string, without overlap.

Takes O(n) time. Matches do not overlap: `"aaa".count("aa")` is 1.

#### Examples

```hd
assert_equal("banana".count("an"), 2)
assert_equal("aaaa".count("aa"), 2)
```

### `string.split_inclusive`

```hd
pub fn split_inclusive(self, separator: string) -> SplitInclusive
```

Iterates the pieces after each `separator`, keeping the separator at the
end of its piece.

Use it to keep line endings or delimiters.

#### Examples

```hd
pieces := "a\nb\n".split_inclusive("\n").collect::[List[string]]()
assert_equal(pieces, ["a\n", "b\n"])
```

### `string.rmatches`

```hd
pub fn rmatches(self, needle: string) -> RMatches
```

Iterates the non-overlapping places where `needle` occurs, searching
from the end.

#### Examples

```hd
found := "a-b-c".rmatches("-").collect::[List[string]]()
assert_equal(found.len(), 2)
```

### `string.rmatch_indices`

```hd
pub fn rmatch_indices(self, needle: string) -> RMatchIndices
```

Iterates `(byte offset, match)` pairs for each non-overlapping `needle`,
searching from the end.

#### Examples

```hd
found := "a-b-c".rmatch_indices("-").collect::[List[(usize, string)]]()
assert_equal(found, [(3, "-"), (1, "-")])
```

### `string.encode_utf16`

```hd
pub fn encode_utf16(self) -> EncodeUtf16
```

Iterates the string as UTF-16 code units.

Use it to talk to systems that use UTF-16, such as Windows interfaces.

#### Examples

```hd
units := "a😀".encode_utf16().collect::[List[u16]]()
assert_equal(units, [97, 55357, 56832])
```

## `char`

```hd
impl char
```

### `char.is_ascii_digit`

```hd
pub fn is_ascii_digit(self) -> bool
```

Tells whether the character is a digit `0` to `9`.

For digits of other scripts, use `std.text.char.is_numeric`. To get the value, use
`std.text.char.to_digit`.

#### Examples

```hd
assert('7'.is_ascii_digit())
assert(!'a'.is_ascii_digit())
```

### `char.is_alphabetic`

```hd
pub fn is_alphabetic(self) -> bool
```

Tells whether the character is a letter in any script.

#### Examples

```hd
assert('é'.is_alphabetic())
assert(!'3'.is_alphabetic())
```

### `char.is_uppercase`

```hd
pub fn is_uppercase(self) -> bool
```

Tells whether the character is an uppercase letter.

### `char.is_alphanumeric`

```hd
pub fn is_alphanumeric(self) -> bool
```

Tells whether the character is a letter or a number in any script.

#### Examples

```hd
assert('x'.is_alphanumeric())
assert(!'-'.is_alphanumeric())
```

### `char.is_whitespace`

```hd
pub fn is_whitespace(self) -> bool
```

Tells whether the character is whitespace, such as a space, tab or
newline.

#### Examples

```hd
assert(' '.is_whitespace())
assert(!'x'.is_whitespace())
```

### `char.to_digit`

```hd
pub fn to_digit(self, radix: u32) -> u32?
```

Returns the value of the character as a digit in base `radix` (2 to 36),
or `.None` when it is not one.

Letters count as digits above 9, in either case.

#### Examples

```hd
assert_equal('7'.to_digit(10), .Some(7))
assert_equal('f'.to_digit(16), .Some(15))
assert_equal('f'.to_digit(10), .None)
```

### `char.to_u32`

```hd
pub fn to_u32(self) -> u32
```

Returns the character's Unicode code point number.

#### Examples

```hd
assert_equal('A'.to_u32(), 65)
```

### `char.is_ascii`

```hd
pub fn is_ascii(self) -> bool
```

Tells whether the character is in the ASCII range, U+0000 to U+007F.

### `char.is_ascii_alphabetic`

```hd
pub fn is_ascii_alphabetic(self) -> bool
```

Tells whether the character is a letter `A` to `Z` or `a` to `z`.

### `char.is_ascii_alphanumeric`

```hd
pub fn is_ascii_alphanumeric(self) -> bool
```

Tells whether the character is an ASCII letter or digit.

### `char.is_ascii_whitespace`

```hd
pub fn is_ascii_whitespace(self) -> bool
```

Tells whether the character is ASCII whitespace: space, tab, line feed, form feed or carriage return.

### `char.is_ascii_punctuation`

```hd
pub fn is_ascii_punctuation(self) -> bool
```

Tells whether the character is ASCII punctuation or a symbol, that is, a printable ASCII character that is not a letter, digit or space.

### `char.is_ascii_hexdigit`

```hd
pub fn is_ascii_hexdigit(self) -> bool
```

Tells whether the character is a hexadecimal digit: `0` to `9`, `a` to `f` or `A` to `F`.

### `char.is_ascii_lowercase`

```hd
pub fn is_ascii_lowercase(self) -> bool
```

Tells whether the character is a lowercase ASCII letter, `a` to `z`.

### `char.is_ascii_uppercase`

```hd
pub fn is_ascii_uppercase(self) -> bool
```

Tells whether the character is an uppercase ASCII letter, `A` to `Z`.

### `char.is_ascii_control`

```hd
pub fn is_ascii_control(self) -> bool
```

Tells whether the character is an ASCII control character: U+0000 to U+001F, or U+007F.

### `char.is_control`

```hd
pub fn is_control(self) -> bool
```

Tells whether the character is a control character in any range, U+0000 to U+001F and U+007F to U+009F.

### `char.is_digit`

```hd
pub fn is_digit(self, radix: u32) -> bool
```

Tells whether the character is a digit in base `radix` (2 to 36), as `std.text.char.to_digit` reads it.

### `char.is_lowercase`

```hd
pub fn is_lowercase(self) -> bool
```

Tells whether the character is a lowercase letter.

### `char.is_numeric`

```hd
pub fn is_numeric(self) -> bool
```

Tells whether the character is a number of any script, such as `7`, `٣` or `½`.

### `char.to_lowercase`

```hd
pub fn to_lowercase(self) -> string
```

Returns the lowercase form of the character as a string, because some characters become several.

### `char.to_uppercase`

```hd
pub fn to_uppercase(self) -> string
```

Returns the uppercase form of the character as a string, because some
characters become several.

#### Examples

```hd
assert_equal('a'.to_uppercase(), "A")
assert_equal('ß'.to_uppercase(), "SS")
```

### `char.to_ascii_lowercase`

```hd
pub fn to_ascii_lowercase(self) -> char
```

Returns the character made lowercase if it is an ASCII letter, and any other character unchanged.

### `char.to_ascii_uppercase`

```hd
pub fn to_ascii_uppercase(self) -> char
```

Returns the character made uppercase if it is an ASCII letter, and any other character unchanged.

### `char.eq_ignore_ascii_case`

```hd
pub fn eq_ignore_ascii_case(self, other: char) -> bool
```

Tells whether two characters are equal once ASCII letters are made lowercase.

### `char.len_utf8`

```hd
pub fn len_utf8(self) -> usize
```

Returns how many bytes the character takes in UTF-8, from 1 to 4.

#### Examples

```hd
assert_equal('a'.len_utf8(), 1)
assert_equal('é'.len_utf8(), 2)
```
