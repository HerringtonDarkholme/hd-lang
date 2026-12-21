# Module `std.text`

Work with text: search, split, trim, convert and build `string` values.

A `string` is immutable UTF-8 text, and its methods live here: searching
([`string.contains`], [`string.find`]), splitting ([`string.split`], [`string.lines`], [`string.split_whitespace`]),
trimming, replacing, changing case and reading numbers (`parse`). Offsets
and lengths count bytes, not characters, so use [`string.chars`] to go one character
at a time. Methods that cut a string return views of the original, not
copies. To build a long string from many pieces, push them into a
[`StringBuilder`] instead of joining with `+` in a loop. To join a list of
strings, call `join` on the list. To turn values into text, use string
templates such as `"total: $count"`.

Most programs need only [`string.split`], [`string.trim`], [`string.parse`] and
[`StringBuilder`].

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

<a id="EscapeError"></a>
## `EscapeError`

```hd
pub struct EscapeError:
    pub position: usize
```

A malformed escape in text given to [`process_escapes`]; `position` is the byte offset of the problem.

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

A string you build by adding pieces, cheaper than joining with `+` in a
loop.

Use it when a loop produces output: a report, a rendered page, a log buffer.
Create it with `StringBuilder::new()`, add with [`StringBuilder.push`] or [`StringBuilder.push_char`], and
call [`StringBuilder.build`] once to get the string and empty the builder. It is shared, so
[`StringBuilder.push`] changes it in place, even through a function that receives it. For a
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

`impl StringBuilder`

<h3 id="StringBuilder.new"><code>pub fn new() -&gt; *mut StringBuilder</code></h3>

Returns an empty builder.

<h3 id="StringBuilder.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; *mut StringBuilder</code></h3>

Returns an empty builder with room for at least `capacity` bytes, so a large known size avoids growing.

<h3 id="StringBuilder.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many bytes the builder can hold before it must grow.

<h3 id="StringBuilder.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Gives back unused room without changing the text.

<h3 id="StringBuilder.push"><code>pub fn push(&amp;mut self, text: string) -&gt; void</code></h3>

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

<h3 id="StringBuilder.push_char"><code>pub fn push_char(&amp;mut self, c: char) -&gt; void</code></h3>

Adds the character `c` at the end of the builder.

#### Examples

```hd
use std.text.StringBuilder

out := StringBuilder::new()
out.push_char('é')
assert_equal(out.build(), "é")
```

<h3 id="StringBuilder.push_ascii"><code>pub fn push_ascii(&amp;mut self, byte: u8) -&gt; void</code></h3>

Adds one ASCII byte at the end of the builder; a byte of 128 or more
panics.

<h3 id="StringBuilder.reserve"><code>pub fn reserve(&amp;mut self, count: usize) -&gt; void</code></h3>

Makes room for at least `count` more bytes, adding nothing.

<h3 id="StringBuilder.truncate"><code>pub fn truncate(&amp;mut self, length: usize) -&gt; void</code></h3>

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

<h3 id="StringBuilder.pop"><code>pub fn pop(&amp;mut self) -&gt; char?</code></h3>

Removes and returns the last character, or `.None` when the builder is empty.

<h3 id="StringBuilder.insert"><code>pub fn insert(&amp;mut self, index: usize, value: char) -&gt; void</code></h3>

Inserts the character `value` at byte offset `index`, which must fall between characters.

<h3 id="StringBuilder.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Empties the builder and keeps its room.

<h3 id="StringBuilder.build"><code>pub fn build(&amp;mut self) -&gt; string</code></h3>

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

`impl StringBuilder`

<h3 id="StringBuilder.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the length of the builder's text in bytes.

<h3 id="StringBuilder.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the builder holds no text.

<h3 id="StringBuilder.insert_str"><code>pub fn insert_str(&amp;mut self, index: usize, text: string) -&gt; void</code></h3>

Inserts `text` at byte offset `index`, which must fall between characters.

<h3 id="StringBuilder.remove"><code>pub fn remove(&amp;mut self, index: usize) -&gt; char</code></h3>

Removes and returns the character that starts at byte offset `index`.

<h3 id="StringBuilder.retain"><code>pub fn retain[F &lt; FnMut(char) -&gt; bool](&amp;mut self, keep: F) -&gt; void</code></h3>

Keeps only the characters for which `keep` returns true.

<h3 id="StringBuilder.drain"><code>pub fn drain(&amp;mut self, range: Range[usize]) -&gt; Chars</code></h3>

Removes the bytes in `range` and iterates the characters removed.

<h3 id="StringBuilder.replace_range"><code>pub fn replace_range(&amp;mut self, range: Range[usize], text: string) -&gt; void</code></h3>

Replaces the bytes in `range` with `text`.

<h3 id="StringBuilder.split_off"><code>pub fn split_off(&amp;mut self, at: usize) -&gt; string</code></h3>

Cuts the builder at byte offset `at` and returns the removed tail as a string.

<a id="Split"></a>
## `Split`

```hd
pub struct Split:
    # private fields omitted
```

A lazy cursor over the pieces from [`string.split`].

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

A lazy cursor over the lines from [`string.lines`].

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

The cursor of a string's [`string.chars`]: its characters in order.

`impl Chars`

<h3 id="Chars.rev"><code>pub fn rev(self) -&gt; Rev[Self, char]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="CharIndices"></a>
## `CharIndices`

```hd
pub struct CharIndices:
    # private fields omitted
```

The cursor of a string's [`string.char_indices`]: `(byte offset, character)` pairs in order.

`impl CharIndices`

<h3 id="CharIndices.rev"><code>pub fn rev(self) -&gt; Rev[Self, (usize, char)]</code></h3>

Reverses the remaining sequence without advancing or buffering it.

<a id="Bytes"></a>
## `Bytes`

```hd
pub struct Bytes:
    # private fields omitted
```

The cursor of a string's [`string.bytes`]: its bytes in order.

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

The cursor of a string's [`string.encode_utf16`]: its UTF-16 code units in order.

<a id="Utf8Error"></a>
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

<a id="ParseBoolError"></a>
## `ParseBoolError`

```hd
@error
pub enum ParseBoolError:
    @error("provided string was not `true` or `false`")
    Invalid
```

The error of reading a `bool` from text that is neither `true` nor `false`.

Only those exact lowercase words are accepted.

<a id="ParseCharError"></a>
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

<a id="Parse"></a>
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

<h3 id="Parse.Error"><code>type Error</code></h3>

<h3 id="Parse.parse"><code>fn parse(text: string) -&gt; Result[Self, Self::Error]</code></h3>

<a id="r"></a>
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

<a id="interpolate"></a>
## `interpolate`

```hd
pub fn interpolate[T < Display](t: Template[T]) -> string
```

Joins a template's literal pieces with the `Display` text of its values.

It is the function behind ordinary `"... $value ..."` strings, and the one to
call when you write your own string prefix. Day to day, write a string
template and do not call it directly.

<a id="process_escapes"></a>
## `process_escapes`

```hd
pub fn process_escapes(text: string) -> Result[string, EscapeError]
```

Replaces the escape sequences in `text` with the characters they stand for.

Use it to read text that was written with string-literal escapes, such as
`\n`, `\t`, `\u{e9}`, `\"` and `\\`. A broken escape, such as a lone
backslash at the end, is an [`EscapeError`] at its byte offset.

### Examples

```hd
use std.text.process_escapes

assert_equal(process_escapes("a\\tb"), .Ok("a\tb"))
assert_equal(process_escapes("\\u{e9}"), .Ok("\u{e9}"))
assert(process_escapes("bad\\").is_err())
```

<a id="string"></a>
## `string`

```hd
impl string
```

<h3 id="string.to_utf8"><code>pub fn to_utf8(self) -&gt; List[u8]</code></h3>

Returns the string's UTF-8 bytes as a new list.

Use it to write text with a function that takes bytes, such as
`std.fs.write_bytes`. `string::from_utf8` goes the other way.

#### Examples

```hd
assert_equal("hé".to_utf8(), [104, 195, 169])
```

<h3 id="string.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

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

<h3 id="string.parse"><code>pub fn parse[T &lt; Parse](self) -&gt; Result[T, T::Error]</code></h3>

Reads the whole string as a `T`, such as a number or a `bool`.

Name the target type: `text.parse::[i64]()`. Surrounding spaces make it
fail, so [`string.trim`] first when the input may have them. For `bool`, only
`true` and `false` work.

#### Errors

For numbers the error is a [`ParseNumberError`] that tells empty text, bad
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

<h3 id="string.chars"><code>pub fn chars(self) -&gt; Chars</code></h3>

Iterates the characters (Unicode scalar values) of the string, front to
back.

Takes O(n) time to walk the whole string, since characters have
different widths. Use [`string.len`] when you need bytes.

Use it to process text one character at a time. Reverse it with `.rev()`
to go from the end.

#### Examples

```hd
letters := "héllo".chars().collect::[List[char]]()
assert_equal(letters.len(), 5)
assert_equal(letters[1], 'é')
```

<h3 id="string.char_indices"><code>pub fn char_indices(self) -&gt; CharIndices</code></h3>

Iterates `(byte offset, character)` pairs.

Use it when you need to cut the string at a character you found, since
[`string.slice`] takes byte offsets.

#### Examples

```hd
pairs := "aé!".char_indices().collect::[List[(usize, char)]]()
assert_equal(pairs, [(0, 'a'), (1, 'é'), (3, '!')])
```

<h3 id="string.bytes"><code>pub fn bytes(self) -&gt; Bytes</code></h3>

Iterates the bytes of the string, one `u8` at a time.

Use it for ASCII protocols and checksums. For text with non-ASCII
characters, a byte is not a character; use [`string.chars`].

#### Examples

```hd
total := "abc".bytes().map(fn(byte): usize(byte)).sum()
assert_equal(total, 294)
```

<h3 id="string.slice"><code>pub fn slice(self, start: usize, end: usize) -&gt; string</code></h3>

Returns the part of the string from byte offset `start` up to `end`,
without copying.

Takes time at most proportional to the length of the piece. Both offsets
must be on character boundaries.

Use [`string.get`] when the offsets come from outside and may be wrong.

#### Panics

Both offsets must fall between characters and `start` must not be past
`end`, or it panics.

#### Examples

```hd
assert_equal("hello world".slice(6, 11), "world")
```

<h3 id="string.is_char_boundary"><code>pub fn is_char_boundary(&amp;self, index: usize) -&gt; bool</code></h3>

Tells whether byte offset `index` falls between two characters, which
the start and the end of the string do too.

Check it before [`string.slice`] when an offset may land inside a character.

#### Examples

```hd
assert("aé".is_char_boundary(1))
assert(!"aé".is_char_boundary(2))
assert("aé".is_char_boundary(3))
```

<h3 id="string.get"><code>pub fn get(self, start: usize, end: usize) -&gt; string?</code></h3>

Returns the part from `start` up to `end`, or `.None` when the offsets
are reversed, past the end, or inside a character.

#### Panics

It is [`string.slice`] that does not panic.

#### Examples

```hd
assert_equal("hello".get(1, 3), .Some("el"))
assert_equal("hello".get(3, 9), .None)
assert_equal("aé".get(0, 2), .None)
```

<h3 id="string.split_at"><code>pub fn split_at(self, index: usize) -&gt; (string, string)</code></h3>

Cuts the string into two parts at byte offset `index`.

#### Panics

The offset must fall between characters or it panics.

#### Examples

```hd
let (head, tail) = "key=value".split_at(3)
assert_equal(head, "key")
assert_equal(tail, "=value")
```

<h3 id="string.is_ascii"><code>pub fn is_ascii(&amp;self) -&gt; bool</code></h3>

Tells whether every byte is ASCII; the empty string counts.

Use it to take a fast path for plain text.

#### Examples

```hd
assert("hello".is_ascii())
assert(!"héllo".is_ascii())
```

<h3 id="string.to_ascii_lowercase"><code>pub fn to_ascii_lowercase(self) -&gt; string</code></h3>

Returns the string with the letters `A` to `Z` made lowercase and every
other character unchanged.

Use it for protocol tokens such as header names. For human text with
accents, use [`string.lower`].

#### Examples

```hd
assert_equal("Content-Type".to_ascii_lowercase(), "content-type")
assert_equal("ÉCOLE".to_ascii_lowercase(), "École")
```

<h3 id="string.to_ascii_uppercase"><code>pub fn to_ascii_uppercase(self) -&gt; string</code></h3>

Returns the string with the letters `a` to `z` made uppercase and every
other character unchanged.

For human text with accents, use [`string.upper`].

#### Examples

```hd
assert_equal("get".to_ascii_uppercase(), "GET")
```

<h3 id="string.eq_ignore_ascii_case"><code>pub fn eq_ignore_ascii_case(&amp;self, other: string) -&gt; bool</code></h3>

Compares two strings, treating `A` to `Z` as equal to `a` to `z`.

Use it for case-insensitive protocol words. Other characters must match
exactly.

#### Examples

```hd
assert("Accept".eq_ignore_ascii_case("ACCEPT"))
assert(!"é".eq_ignore_ascii_case("É"))
```

<h3 id="string.escape_debug"><code>pub fn escape_debug(self) -&gt; string</code></h3>

Returns the string as `debug` writes it, with quotes, newlines and
backslashes escaped, but without the outer quotes.

Use it to show text in a log or an error message so that hidden
characters are visible.

#### Examples

```hd
assert_equal("tab\there".escape_debug(), "tab\\there")
```

<h3 id="string.escape_default"><code>pub fn escape_default(self) -&gt; string</code></h3>

Returns the string with everything outside printable ASCII escaped:
`\t`, `\r`, `\n`, quotes and backslashes by name, other characters as
`\u{hex}`.

Use it when the output must be plain ASCII.

#### Examples

```hd
assert_equal("é\n".escape_default(), "\\u{e9}\\n")
```

<h3 id="string.from_utf8"><code>pub fn from_utf8(bytes: List[u8]) -&gt; Result[string, Utf8Error]</code></h3>

Turns bytes into a string, or reports the first place that is not valid
UTF-8.

Use it for bytes that should be text, such as a network message. Call it
as `string::from_utf8(bytes)`. To accept bad input and keep going, use
[`string.from_utf8_lossy`]. `std.fs.read_text` does this for a whole file.

#### Examples

```hd
use std.text.Utf8Error

assert_equal(string::from_utf8([104, 105]), .Ok("hi"))
assert_equal(string::from_utf8([104, 255]), .Err(Utf8Error.InvalidSequence(1)))
```

<h3 id="string.from_utf8_lossy"><code>pub fn from_utf8_lossy(bytes: List[u8]) -&gt; string</code></h3>

Turns bytes into a string, replacing each malformed part with the
replacement character `U+FFFD`.

Use it for log lines and other text where losing a character beats
failing. Use [`string.from_utf8`] when bad bytes must be an error.

#### Examples

```hd
assert_equal(string::from_utf8_lossy([104, 255, 105]), "h\u{fffd}i")
```

<h3 id="string.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the string has no characters.

A string of spaces is not empty; [`string.trim`] it first to test for that.

#### Examples

```hd
assert("".is_empty())
assert(!" ".is_empty())
assert(" ".trim().is_empty())
```

<h3 id="string.starts_with"><code>pub fn starts_with(&amp;self, prefix: string) -&gt; bool</code></h3>

Tells whether the string begins with `prefix`.

To also remove the prefix, use [`string.strip_prefix`].

#### Examples

```hd
assert("https://example.com".starts_with("https://"))
assert(!"example.com".starts_with("https://"))
```

<h3 id="string.ends_with"><code>pub fn ends_with(&amp;self, suffix: string) -&gt; bool</code></h3>

Tells whether the string ends with `suffix`.

To also remove the suffix, use [`string.strip_suffix`].

#### Examples

```hd
assert("main.hd".ends_with(".hd"))
```

<h3 id="string.contains"><code>pub fn contains(&amp;self, needle: string) -&gt; bool</code></h3>

Tells whether `needle` appears anywhere in the string.

Takes O(n) time in the length of the string for a short needle. Use
[`string.find`] when you also need the position.

The match is exact and case sensitive. To learn where it is, use [`string.find`].

#### Examples

```hd
assert("error: disk full".contains("disk"))
assert(!"error: disk full".contains("Disk"))
```

<h3 id="string.find"><code>pub fn find(&amp;self, needle: string) -&gt; usize?</code></h3>

Returns the byte offset of the first `needle`, or `.None` when it is
absent.

Takes O(n) time in the length of the string for a short needle. It
returns the byte offset of the first match.

Use the offset with [`string.slice`]. To search from the end, use [`string.rfind`].

#### Examples

```hd
assert_equal("a=b=c".find("="), .Some(1))
assert_equal("abc".find("z"), .None)
```

<h3 id="string.rfind"><code>pub fn rfind(&amp;self, needle: string) -&gt; usize?</code></h3>

Returns the byte offset of the last `needle`, or `.None` when it is
absent.

#### Examples

```hd
assert_equal("a=b=c".rfind("="), .Some(3))
```

<h3 id="string.splitn"><code>pub fn splitn(self, separator: string, n: usize) -&gt; List[string]</code></h3>

Splits at the first `n - 1` separators, so the last piece keeps the
rest.

Use it when only the first fields are separate and the tail can contain
the separator, such as `key: value: more`. For two pieces, [`string.split_once`]
is simpler.

#### Examples

```hd
assert_equal("a:b:c:d".splitn(":", 3), ["a", "b", "c:d"])
```

<h3 id="string.split"><code>pub fn split(self, separator: string) -&gt; Split</code></h3>

Iterates the pieces between each occurrence of `separator`, in order.

Adjacent separators give empty pieces, and a trailing separator gives a
final empty piece. Use [`string.split_whitespace`] for words, and [`string.lines`] for
lines. The pieces are views of the original string. An empty separator
splits into characters.

#### Examples

```hd
pieces := "a,b,,c".split(",").collect::[List[string]]()
assert_equal(pieces, ["a", "b", "", "c"])
```

<h3 id="string.rsplit"><code>pub fn rsplit(self, separator: string) -&gt; RSplit</code></h3>

Iterates the pieces like [`string.split`], but from the last to the first.

#### Examples

```hd
pieces := "a/b/c".rsplit("/").collect::[List[string]]()
assert_equal(pieces, ["c", "b", "a"])
```

<h3 id="string.rsplitn"><code>pub fn rsplitn(self, separator: string, n: usize) -&gt; List[string]</code></h3>

Splits at the last `n - 1` separators, from the end; the final piece
holds the rest of the start.

#### Examples

```hd
assert_equal("a/b/c/d".rsplitn("/", 2), ["d", "a/b/c"])
```

<h3 id="string.rsplit_once"><code>pub fn rsplit_once(self, separator: string) -&gt; (string, string)?</code></h3>

Splits around the last `separator` into the text before and after it, or
`.None` when it is absent.

Use it to separate a file extension or a final path component.

#### Examples

```hd
assert_equal("a.tar.gz".rsplit_once("."), .Some(("a.tar", "gz")))
assert_equal("noext".rsplit_once("."), .None)
```

<h3 id="string.split_terminator"><code>pub fn split_terminator(self, separator: string) -&gt; SplitTerminator</code></h3>

Iterates the pieces like [`string.split`], but does not give the empty piece
after a final separator.

Use it for text where each item ends with the separator.

#### Examples

```hd
pieces := "a;b;".split_terminator(";").collect::[List[string]]()
assert_equal(pieces, ["a", "b"])
```

<h3 id="string.matches"><code>pub fn matches(self, needle: string) -&gt; Matches</code></h3>

Iterates the places where `needle` occurs, without overlap, as views of
the string.

Mostly useful with [`string.count`] and [`string.match_indices`]; [`string.count`] is simpler when
you only need the number.

#### Examples

```hd
found := "abab".matches("ab").collect::[List[string]]()
assert_equal(found, ["ab", "ab"])
```

<h3 id="string.match_indices"><code>pub fn match_indices(self, needle: string) -&gt; MatchIndices</code></h3>

Iterates `(byte offset, match)` pairs for each non-overlapping `needle`.

#### Examples

```hd
found := "a-b-c".match_indices("-").collect::[List[(usize, string)]]()
assert_equal(found, [(1, "-"), (3, "-")])
```

<h3 id="string.replace"><code>pub fn replace(self, old: string, replacement: string) -&gt; string</code></h3>

Returns the string with every `old` replaced by `replacement`.

Takes O(n) time and always builds a new string, even when nothing
matches.

The string itself does not change. To replace only the first few, use
[`string.replacen`].

#### Examples

```hd
assert_equal("a-b-c".replace("-", "+"), "a+b+c")
```

<h3 id="string.replacen"><code>pub fn replacen(self, old: string, replacement: string, count: usize) -&gt; string</code></h3>

Returns the string with the first `count` occurrences of `old` replaced
by `replacement`.

#### Examples

```hd
assert_equal("a-b-c".replacen("-", "+", 1), "a+b-c")
```

<h3 id="string.trim"><code>pub fn trim(self) -&gt; string</code></h3>

Returns the string without whitespace at its start and end.

Takes time proportional to the whitespace removed, not to the whole
string.

Whitespace in the middle stays. Use it on input lines and fields before
comparing or parsing them.

#### Examples

```hd
assert_equal("  hi there \n".trim(), "hi there")
```

<h3 id="string.trim_start"><code>pub fn trim_start(self) -&gt; string</code></h3>

Returns the string without whitespace at its start.

#### Examples

```hd
assert_equal("  hi ".trim_start(), "hi ")
```

<h3 id="string.trim_end"><code>pub fn trim_end(self) -&gt; string</code></h3>

Returns the string without whitespace at its end.

Use it to drop the newline of a line you read.

#### Examples

```hd
assert_equal("hi \n".trim_end(), "hi")
```

<h3 id="string.trim_matches"><code>pub fn trim_matches(self, chars: string) -&gt; string</code></h3>

Returns the string without any of the characters in `chars` at either
end.

`chars` is a set of characters, not a substring. To remove a whole
prefix or suffix once, use [`string.strip_prefix`] or [`string.strip_suffix`].

#### Examples

```hd
assert_equal("--[x]--".trim_matches("-"), "[x]")
assert_equal("xyhixy".trim_matches("xy"), "hi")
```

<h3 id="string.trim_start_matches"><code>pub fn trim_start_matches(self, chars: string) -&gt; string</code></h3>

Returns the string without any of the characters in `chars` at its
start.

#### Examples

```hd
assert_equal("007".trim_start_matches("0"), "7")
```

<h3 id="string.trim_end_matches"><code>pub fn trim_end_matches(self, chars: string) -&gt; string</code></h3>

Returns the string without any of the characters in `chars` at its end.

#### Examples

```hd
assert_equal("3.1400".trim_end_matches("0"), "3.14")
```

<h3 id="string.lower"><code>pub fn lower(self) -&gt; string</code></h3>

Returns the string in lowercase, using the full Unicode rules.

Takes O(n) time and builds a new string.

Use it for human text. For protocol tokens, [`string.to_ascii_lowercase`] is
faster and does not touch other characters.

#### Examples

```hd
assert_equal("Hello ÉCOLE".lower(), "hello école")
```

<h3 id="string.upper"><code>pub fn upper(self) -&gt; string</code></h3>

Returns the string in uppercase, using the full Unicode rules.

Takes O(n) time and builds a new string. The result can be longer than
the original, as with `"ß"`.

Some characters become more than one: `"ß"` becomes `"SS"`.

#### Examples

```hd
assert_equal("hello".upper(), "HELLO")
assert_equal("straße".upper(), "STRASSE")
```

<h3 id="string.strip_prefix"><code>pub fn strip_prefix(self, prefix: string) -&gt; string?</code></h3>

Returns the string without `prefix`, or `.None` when it does not start
with it.

Use it to test and remove in one step, for example to read a `key=`
option.

#### Examples

```hd
assert_equal("--name=Ada".strip_prefix("--name="), .Some("Ada"))
assert_equal("-n".strip_prefix("--"), .None)
```

<h3 id="string.strip_suffix"><code>pub fn strip_suffix(self, suffix: string) -&gt; string?</code></h3>

Returns the string without `suffix`, or `.None` when it does not end
with it.

#### Examples

```hd
assert_equal("main.hd".strip_suffix(".hd"), .Some("main"))
assert_equal("main.rs".strip_suffix(".hd"), .None)
```

<h3 id="string.lines"><code>pub fn lines(self) -&gt; Lines</code></h3>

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

<h3 id="string.repeat"><code>pub fn repeat(self, count: usize) -&gt; string</code></h3>

Returns the string repeated `count` times.

Takes time proportional to the length of the result.

#### Examples

```hd
assert_equal("ab".repeat(3), "ababab")
assert_equal("-".repeat(0), "")
```

<h3 id="string.split_once"><code>pub fn split_once(self, separator: string) -&gt; (string, string)?</code></h3>

Splits around the first `separator` into the text before and after it,
or `.None` when it is absent.

Use it for `key=value` lines and similar pairs. For the last separator,
use [`string.rsplit_once`].

#### Examples

```hd
assert_equal("name=Ada=L".split_once("="), .Some(("name", "Ada=L")))
assert_equal("novalue".split_once("="), .None)
```

<h3 id="string.split_whitespace"><code>pub fn split_whitespace(self) -&gt; SplitWhitespace</code></h3>

Iterates the words of the string, separated by any run of whitespace,
with no empty pieces.

Use it to read columns separated by spaces or tabs.

#### Examples

```hd
words := "  one \t two\nthree ".split_whitespace().collect::[List[string]]()
assert_equal(words, ["one", "two", "three"])
```

<h3 id="string.pad_start"><code>pub fn pad_start(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Adds `fill` characters at the start until the string is `width`
characters long.

A string already that long is returned as it is. Use it to right-align
numbers in a table.

#### Examples

```hd
assert_equal("7".pad_start(3, '0'), "007")
assert_equal("abc".pad_start(2), "abc")
```

<h3 id="string.pad_end"><code>pub fn pad_end(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Adds `fill` characters at the end until the string is `width` characters
long.

Use it to left-align text in a table.

#### Examples

```hd
assert_equal("ab".pad_end(4, '.'), "ab..")
```

<h3 id="string.pad_center"><code>pub fn pad_center(self, width: usize, fill: char = ' ') -&gt; string</code></h3>

Adds `fill` characters on both sides until the string is `width`
characters long; an odd extra one goes on the right.

#### Examples

```hd
assert_equal("ab".pad_center(5, '*'), "*ab**")
```

<h3 id="string.count"><code>pub fn count(&amp;self, needle: string) -&gt; usize</code></h3>

Returns how many times `needle` occurs in the string, without overlap.

Takes O(n) time. Matches do not overlap: `"aaa".count("aa")` is 1.

#### Examples

```hd
assert_equal("banana".count("an"), 2)
assert_equal("aaaa".count("aa"), 2)
```

<h3 id="string.split_inclusive"><code>pub fn split_inclusive(self, separator: string) -&gt; SplitInclusive</code></h3>

Iterates the pieces after each `separator`, keeping the separator at the
end of its piece.

Use it to keep line endings or delimiters.

#### Examples

```hd
pieces := "a\nb\n".split_inclusive("\n").collect::[List[string]]()
assert_equal(pieces, ["a\n", "b\n"])
```

<h3 id="string.rmatches"><code>pub fn rmatches(self, needle: string) -&gt; RMatches</code></h3>

Iterates the non-overlapping places where `needle` occurs, searching
from the end.

#### Examples

```hd
found := "a-b-c".rmatches("-").collect::[List[string]]()
assert_equal(found.len(), 2)
```

<h3 id="string.rmatch_indices"><code>pub fn rmatch_indices(self, needle: string) -&gt; RMatchIndices</code></h3>

Iterates `(byte offset, match)` pairs for each non-overlapping `needle`,
searching from the end.

#### Examples

```hd
found := "a-b-c".rmatch_indices("-").collect::[List[(usize, string)]]()
assert_equal(found, [(3, "-"), (1, "-")])
```

<h3 id="string.encode_utf16"><code>pub fn encode_utf16(self) -&gt; EncodeUtf16</code></h3>

Iterates the string as UTF-16 code units.

Use it to talk to systems that use UTF-16, such as Windows interfaces.

#### Examples

```hd
units := "a😀".encode_utf16().collect::[List[u16]]()
assert_equal(units, [97, 55357, 56832])
```

<a id="char"></a>
## `char`

```hd
impl char
```

<h3 id="char.is_ascii_digit"><code>pub fn is_ascii_digit(self) -&gt; bool</code></h3>

Tells whether the character is a digit `0` to `9`.

For digits of other scripts, use [`char.is_numeric`]. To get the value, use
[`char.to_digit`].

#### Examples

```hd
assert('7'.is_ascii_digit())
assert(!'a'.is_ascii_digit())
```

<h3 id="char.is_alphabetic"><code>pub fn is_alphabetic(self) -&gt; bool</code></h3>

Tells whether the character is a letter in any script.

#### Examples

```hd
assert('é'.is_alphabetic())
assert(!'3'.is_alphabetic())
```

<h3 id="char.is_uppercase"><code>pub fn is_uppercase(self) -&gt; bool</code></h3>

Tells whether the character is an uppercase letter.

<h3 id="char.is_alphanumeric"><code>pub fn is_alphanumeric(self) -&gt; bool</code></h3>

Tells whether the character is a letter or a number in any script.

#### Examples

```hd
assert('x'.is_alphanumeric())
assert(!'-'.is_alphanumeric())
```

<h3 id="char.is_whitespace"><code>pub fn is_whitespace(self) -&gt; bool</code></h3>

Tells whether the character is whitespace, such as a space, tab or
newline.

#### Examples

```hd
assert(' '.is_whitespace())
assert(!'x'.is_whitespace())
```

<h3 id="char.to_digit"><code>pub fn to_digit(self, radix: u32) -&gt; u32?</code></h3>

Returns the value of the character as a digit in base `radix` (2 to 36),
or `.None` when it is not one.

Letters count as digits above 9, in either case.

#### Examples

```hd
assert_equal('7'.to_digit(10), .Some(7))
assert_equal('f'.to_digit(16), .Some(15))
assert_equal('f'.to_digit(10), .None)
```

<h3 id="char.to_u32"><code>pub fn to_u32(self) -&gt; u32</code></h3>

Returns the character's Unicode code point number.

#### Examples

```hd
assert_equal('A'.to_u32(), 65)
```

<h3 id="char.is_ascii"><code>pub fn is_ascii(self) -&gt; bool</code></h3>

Tells whether the character is in the ASCII range, U+0000 to U+007F.

<h3 id="char.is_ascii_alphabetic"><code>pub fn is_ascii_alphabetic(self) -&gt; bool</code></h3>

Tells whether the character is a letter `A` to `Z` or `a` to `z`.

<h3 id="char.is_ascii_alphanumeric"><code>pub fn is_ascii_alphanumeric(self) -&gt; bool</code></h3>

Tells whether the character is an ASCII letter or digit.

<h3 id="char.is_ascii_whitespace"><code>pub fn is_ascii_whitespace(self) -&gt; bool</code></h3>

Tells whether the character is ASCII whitespace: space, tab, line feed, form feed or carriage return.

<h3 id="char.is_ascii_punctuation"><code>pub fn is_ascii_punctuation(self) -&gt; bool</code></h3>

Tells whether the character is ASCII punctuation or a symbol, that is, a printable ASCII character that is not a letter, digit or space.

<h3 id="char.is_ascii_hexdigit"><code>pub fn is_ascii_hexdigit(self) -&gt; bool</code></h3>

Tells whether the character is a hexadecimal digit: `0` to `9`, `a` to `f` or `A` to `F`.

<h3 id="char.is_ascii_lowercase"><code>pub fn is_ascii_lowercase(self) -&gt; bool</code></h3>

Tells whether the character is a lowercase ASCII letter, `a` to `z`.

<h3 id="char.is_ascii_uppercase"><code>pub fn is_ascii_uppercase(self) -&gt; bool</code></h3>

Tells whether the character is an uppercase ASCII letter, `A` to `Z`.

<h3 id="char.is_ascii_control"><code>pub fn is_ascii_control(self) -&gt; bool</code></h3>

Tells whether the character is an ASCII control character: U+0000 to U+001F, or U+007F.

<h3 id="char.is_control"><code>pub fn is_control(self) -&gt; bool</code></h3>

Tells whether the character is a control character in any range, U+0000 to U+001F and U+007F to U+009F.

<h3 id="char.is_digit"><code>pub fn is_digit(self, radix: u32) -&gt; bool</code></h3>

Tells whether the character is a digit in base `radix` (2 to 36), as [`char.to_digit`] reads it.

<h3 id="char.is_lowercase"><code>pub fn is_lowercase(self) -&gt; bool</code></h3>

Tells whether the character is a lowercase letter.

<h3 id="char.is_numeric"><code>pub fn is_numeric(self) -&gt; bool</code></h3>

Tells whether the character is a number of any script, such as `7`, `٣` or `½`.

<h3 id="char.to_lowercase"><code>pub fn to_lowercase(self) -&gt; string</code></h3>

Returns the lowercase form of the character as a string, because some characters become several.

<h3 id="char.to_uppercase"><code>pub fn to_uppercase(self) -&gt; string</code></h3>

Returns the uppercase form of the character as a string, because some
characters become several.

#### Examples

```hd
assert_equal('a'.to_uppercase(), "A")
assert_equal('ß'.to_uppercase(), "SS")
```

<h3 id="char.to_ascii_lowercase"><code>pub fn to_ascii_lowercase(self) -&gt; char</code></h3>

Returns the character made lowercase if it is an ASCII letter, and any other character unchanged.

<h3 id="char.to_ascii_uppercase"><code>pub fn to_ascii_uppercase(self) -&gt; char</code></h3>

Returns the character made uppercase if it is an ASCII letter, and any other character unchanged.

<h3 id="char.eq_ignore_ascii_case"><code>pub fn eq_ignore_ascii_case(self, other: char) -&gt; bool</code></h3>

Tells whether two characters are equal once ASCII letters are made lowercase.

<h3 id="char.len_utf8"><code>pub fn len_utf8(self) -&gt; usize</code></h3>

Returns how many bytes the character takes in UTF-8, from 1 to 4.

#### Examples

```hd
assert_equal('a'.len_utf8(), 1)
assert_equal('é'.len_utf8(), 2)
```

Reference: [std.text](https://herringtondarkholme.github.io/hd-lang/std/text.html)
