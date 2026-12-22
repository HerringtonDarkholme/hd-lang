# Text

Status: standard library specification draft.

This chapter defines the part of `std.text` that `lib/std` writes in
ordinary hd over the language tier:

- the `string` methods above the representation intrinsics: `trim`,
  `lower`, `split`, `replace`, `starts_with`, `lines`, and `repeat`;
- the splitting and padding methods `split_once`, `split_whitespace`,
  `pad_start`, `pad_end`, and `count`;
- the `char` classification methods and `to_digit`;
- the UTF-8 conversions `to_utf8`, `string::from_utf8` and `string::from_utf8_lossy`, and
  `Utf8Error`, and the UTF-16 encoding `encode_utf16`;
- the `Parse` trait, `string.parse::[T]()`, and the `Parse` impls of
  `bool`, `char`, and `string`;
- the raw-text string prefix `r`.

The language tier keeps the representation of a string and the methods
that expose it
([Strings](../lang/04-type-system.md#strings),
[String Indexing](../lang/05-expressions.md#string-indexing),
[String Methods](../lang/10-modules.md#string-methods)):

| Item | Why it stays in the language tier |
| --- | --- |
| `len`, `s[i]` | they read the byte representation that the compiler lays out |
| `bytes`, `slice` | intrinsics over that representation; `slice` shares bytes in constant time |
| `chars`, `char_indices` | [`flow.for.string-explicit`](../lang/06-control-flow.md#r-flow.for.string-explicit), a language rule, names them as the way to loop over a string |
| UTF-8 and byte offsets | [`module.string.utf8`](../lang/10-modules.md#r-module.string.utf8) and [`module.string.byte-offsets`](../lang/10-modules.md#r-module.string.byte-offsets) hold for every string method, in both tiers |

The prefix mechanism, `@str_prefix` and `std.ops.Template`, is language
tier too ([Prefixed Strings](../lang/05-expressions.md#prefixed-strings)).

## String Methods

`std` gives `string` these methods, beside the language-tier ones:

| Receiver | Methods |
| --- | --- |
| `string` | `trim(self) -> string`; `lower(self) -> string`; `split(self, separator: string) -> Split`; `replace(self, old: string, replacement: string) -> string`; `starts_with(&self, prefix: string) -> bool`; `lines(self) -> Lines`; `repeat(self, count: usize) -> string` |

1. r[std-text.string.lower] `lower` uses Unicode Default Case Conversion with full mappings.
2. r[std-text.string.trim] `trim` removes the Unicode `White_Space` property at both ends.
3. r[std-text.string.split] `split(separator)` retains empty pieces between adjacent separators and at either end.
4. r[std-text.string.split.empty-separator-scalars] An empty separator splits into one-scalar strings, with an empty input yielding no pieces.
5. r[std-text.string.split.absent-piece] With a non-empty separator, an input without that separator, including the empty string, yields one piece, so `"".split(",").collect()` is `[""]`.
6. r[std-text.string.replace] `replace` replaces non-overlapping matches from left to right.
7. r[std-text.string.replace.empty] An empty `old` inserts the replacement at scalar boundaries.
8. r[std-text.string.starts-with] `starts_with` compares scalar sequences exactly and performs no normalization or case folding.
9. r[std-text.string.lines] `lines` returns the pieces between `\n` separators, and removes a `\r` directly before each `\n`.
10. r[std-text.string.lines.final-piece] A final `\n` ends the last line and starts no empty one, so `"a\nb\n".lines().collect()` is `["a", "b"]` and `"".lines().collect()` is `[]`.
11. r[std-text.string.repeat] `repeat(count)` joins `count` copies of the string, so a `count` of 0 gives `""`.
12. r[std-text.string.split.iterator] `split` returns `std.text.Split`, which implements `Iterator[string]` and yields the pieces in source order.
13. r[std-text.string.lines.iterator] `lines` returns `std.text.Lines`, which implements `Iterator[string]` and yields the lines in source order.
14. r[std-text.split-iterators.lazy] These iterators retain their haystack and cursor state without searching the haystack or materializing pieces until advanced.
15. r[std-text.split-iterators.exhaustion] After one of these iterators returns `.None`, every subsequent `next` returns `.None`.

```text complete std/text/string-methods/string-lines.hd|std/text/string-methods/string-repeat.hd
fn rows(text: string) -> usize:
    text.lines().count()  # 2 for "a\r\nb\n", as Rust's str::lines

fn rule(width: usize) -> string:
    "-".repeat(width)
```

## Splitting And Padding

`std` also gives `string` methods that split text a bounded number of
times, split it into words, pad it to a width, and count matches:

```text complete std/text/splitting-and-padding/string-split-once.hd|std/text/splitting-and-padding/string-pad-default-fill.hd|std/text/splitting-and-padding/string-split-whitespace.hd|std/text/more-string-methods/string-rfind-splitn.hd
fn setting(line: string) -> string:
    match line.split_once("="):
        .Some((key, value)) => "$key is $value"  # "port is 80=x" for "port=80=x"
        .None => "no setting"

fn first_two(path: string) -> List[string]:
    path.splitn("/", 2)  # ["a", "b/c"] for "a/b/c"

fn cell(text: string) -> string:
    text.pad_start(6)  # "    42" for "42"

fn word_count(text: string) -> usize:
    text.split_whitespace().count()  # 2 for " a\tb "
```

| Receiver | Methods |
| --- | --- |
| `string` | `split_once(self, separator: string) -> (string, string)?`; `splitn(self, separator: string, n: usize) -> List[string]`; `split_whitespace(self) -> SplitWhitespace`; `pad_start(self, width: usize, fill: char = ' ') -> string`; `pad_end(self, width: usize, fill: char = ' ') -> string`; `count(&self, needle: string) -> usize` |

1. r[std-text.split-once] `split_once(separator)` returns `.Some((before, after))`, with the text before and after the first occurrence of `separator`.
2. r[std-text.split-once.absent] It returns `.None` when `separator` does not occur, so `"".split_once("=")` is `.None`.
3. r[std-text.split-once.empty] An empty separator occurs at offset 0, so `"ab".split_once("")` is `.Some(("", "ab"))`.
4. r[std-text.splitn] `splitn(separator, n)` starts with the first `n - 1` pieces from `split(separator)`. Its final piece contains the remaining text after the last of those separators.
5. r[std-text.splitn.few] A string with at most `n - 1` separators gives the pieces of `split(separator)`, so `"a=b".splitn("=", 5)` is `["a", "b"]`.
6. r[std-text.splitn.small] An `n` of 1 gives the whole string as one piece, and an `n` of 0 gives `[]`.
7. r[std-text.splitn.empty-separator] An empty separator takes one scalar value per piece, as `split` does, so `"héy".splitn("", 2)` is `["h", "éy"]` and `"".splitn("", 2)` is `[]`.
8. r[std-text.split-whitespace] `split_whitespace` returns, in order, each maximal run of scalar values that lack the Unicode `White_Space` property.
9. r[std-text.split-whitespace.nonempty-pieces] It returns no empty piece, so an empty string, or one of whitespace only, yields no pieces.
10. r[std-text.pad.length] `pad_start` and `pad_end` measure a string's length in scalar values, not in bytes or display columns.
11. r[std-text.pad.start] `pad_start(width, fill)` puts copies of `fill` before the string until its length is `width`.
12. r[std-text.pad.end] `pad_end(width, fill)` puts the copies after the string instead.
13. r[std-text.pad.width-at-most-length] A `width` at or below the string's length gives the string unchanged.
14. r[std-text.pad.fill-default] `fill` defaults to the space U+0020, so `"7".pad_end(3)` is `"7  "`.
15. r[std-text.count] `count(needle)` returns the number of non-overlapping matches of `needle`, found from left to right, so `"aaaa".count("aa")` is 2.
16. r[std-text.count.empty] An empty needle matches at every scalar boundary, so it gives the number of scalar values plus one, and `"".count("")` is 1.
17. r[std-text.split-whitespace.iterator] `split_whitespace` returns `std.text.SplitWhitespace`, which implements `Iterator[string]` with the lazy and exhaustion behavior of [String Methods](#string-methods).

| Call | Result |
| --- | --- |
| `"a=b=c".split_once("=")` | `.Some(("a", "b=c"))` |
| `"abc".split_once(",")` | `.None` |
| `"a=b=c".splitn("=", 2)` | `["a", "b=c"]` |
| `"a=b".splitn("=", 0)` | `[]` |
| `" a  b ".split_whitespace().collect()` | `["a", "b"]` |
| `"é".pad_start(3, '.')` | `"..é"`, since `é` is one scalar value |
| `"abc".pad_end(2)` | `"abc"` |
| `"héllo".count("")` | 6 |

> **Why.** The names and results are Rust's `splitn`, `split_once` and
> `split_whitespace`, Python's `str.count`, and JavaScript's `padStart`
> and `padEnd`. A width in scalar values is the unit `chars` yields;
> display columns would need the East Asian Width tables. An empty needle
> counts the boundaries that `replace` with an empty `old` fills, as in
> Python.

## Character Classification

`std` gives `char` Rust's classification, ASCII and case methods,
`to_digit` and `to_u32`:

```text complete std/text/character-classification/char-ascii-classes.hd|std/text/character-classification/char-to-digit.hd
fn word_start(c: char) -> bool:
    c.is_alphabetic() || c == '_'

fn hex_value(c: char) -> u32?:
    c.to_digit(16)  # .Some(15) for 'f' and for 'F'

fn uppercase(c: char) -> bool:
    c.is_uppercase()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-text.char.ascii-digit] ASCII digit | `is_ascii_digit(self) -> bool` | `true` for `'0'` to `'9'` only |
| r[std-text.char.alphabetic] Alphabetic | `is_alphabetic(self) -> bool` | `true` for a scalar value with the Unicode `Alphabetic` property |
| r[std-text.char.uppercase] Uppercase | `is_uppercase(self) -> bool` | `true` exactly for a scalar value with the Unicode `Uppercase` property |
| r[std-text.char.alphanumeric] Alphanumeric | `is_alphanumeric(self) -> bool` | `true` for an `Alphabetic` scalar value, or one whose general category is `Nd`, `Nl`, or `No` |
| r[std-text.char.whitespace] Whitespace | `is_whitespace(self) -> bool` | `true` for a scalar value with the Unicode `White_Space` property, the set that `trim` removes |
| r[std-text.char.to-digit] To digit | `to_digit(self, radix: u32) -> u32?` | the digit's value in `radix`, by the rules below |
| r[std-text.char.to-u32] Scalar value | `to_u32(self) -> u32` | the character's Unicode scalar value: `'a'.to_u32()` is `97`, and `'🙂'.to_u32()` is `128578` |
| r[std-text.char.ascii] ASCII | `is_ascii(self) -> bool` | `true` for U+0000 to U+007F |
| r[std-text.char.ascii-alphabetic] ASCII letter | `is_ascii_alphabetic(self) -> bool` | `true` for `'A'` to `'Z'` and `'a'` to `'z'` |
| r[std-text.char.ascii-alphanumeric] ASCII letter or digit | `is_ascii_alphanumeric(self) -> bool` | `true` for an ASCII letter or an ASCII digit |
| r[std-text.char.ascii-whitespace] ASCII whitespace | `is_ascii_whitespace(self) -> bool` | `true` for U+0020, U+0009, U+000A, U+000C, and U+000D |
| r[std-text.char.ascii-punctuation] ASCII punctuation | `is_ascii_punctuation(self) -> bool` | `true` for U+0021 to U+002F, U+003A to U+0040, U+005B to U+0060, and U+007B to U+007E |
| r[std-text.char.ascii-hexdigit] ASCII hexadecimal digit | `is_ascii_hexdigit(self) -> bool` | `true` for `'0'` to `'9'`, `'a'` to `'f'`, and `'A'` to `'F'` |
| r[std-text.char.ascii-lowercase] ASCII lowercase | `is_ascii_lowercase(self) -> bool` | `true` for `'a'` to `'z'` |
| r[std-text.char.ascii-uppercase] ASCII uppercase | `is_ascii_uppercase(self) -> bool` | `true` for `'A'` to `'Z'` |
| r[std-text.char.ascii-control] ASCII control | `is_ascii_control(self) -> bool` | `true` for U+0000 to U+001F and U+007F |
| r[std-text.char.control] Control | `is_control(self) -> bool` | `true` for general category `Cc`: U+0000 to U+001F and U+007F to U+009F |
| r[std-text.char.digit] Digit of a radix | `is_digit(self, radix: u32) -> bool` | `true` exactly when `to_digit(radix)` is `.Some` |
| r[std-text.char.lowercase] Lowercase | `is_lowercase(self) -> bool` | `true` exactly for a scalar value with the Unicode `Lowercase` property |
| r[std-text.char.numeric] Numeric | `is_numeric(self) -> bool` | `true` for a scalar value whose general category is `Nd`, `Nl`, or `No` |
| r[std-text.char.to-lowercase] Lowercase mapping | `to_lowercase(self) -> string` | the character's full lowercase mapping |
| r[std-text.char.to-uppercase] Uppercase mapping | `to_uppercase(self) -> string` | the character's full uppercase mapping |
| r[std-text.char.to-ascii-lowercase] ASCII lowercase mapping | `to_ascii_lowercase(self) -> char` | an ASCII uppercase letter made lowercase, and any other character unchanged |
| r[std-text.char.to-ascii-uppercase] ASCII uppercase mapping | `to_ascii_uppercase(self) -> char` | an ASCII lowercase letter made uppercase, and any other character unchanged |
| r[std-text.char.eq-ignore-ascii-case] ASCII case-insensitive equality | `eq_ignore_ascii_case(self, other: char) -> bool` | whether the two are equal after `to_ascii_lowercase` |
| r[std-text.char.len-utf8] UTF-8 length | `len_utf8(self) -> usize` | the number of bytes the character takes in UTF-8, from 1 to 4 |

1. r[std-text.char.unicode-version] The Unicode properties and general categories that this section names are those of Unicode 17.0.
2. r[std-text.char.to-digit.value] `to_digit` gives `'0'` to `'9'` the values 0 to 9, and gives `'a'` to `'z'` and `'A'` to `'Z'` the values 10 to 35.
3. r[std-text.char.to-digit.result] It returns `.Some` of that value when the value is less than `radix`, and `.None` otherwise.
4. r[std-text.char.to-digit.ascii-only] Every other `char` gives `.None`, so `'٣'.to_digit(10)` is `.None`, though `'٣'.is_alphanumeric()` is `true`.
5. r[std-text.char.to-digit.radix] A `radix` below 2 or above 36 panics. Panic: `explicit-panic`.
6. r[std-text.char.uppercase.cost] `is_uppercase` allocates nothing, uses constant temporary state, and takes at most logarithmic time in the Unicode property range count.
7. r[std-text.char.try-from-u32] `char` implements `std.convert.TryFrom[u32]`, returning `.Ok` for Unicode scalar values and `.Err(std.convert.CharTryFromError {})` for surrogates or values above U+10FFFF.
8. r[std-text.char.ascii-whitespace.vertical-tab] `is_ascii_whitespace` is `false` for U+000B, the vertical tab, which `is_whitespace` accepts.
9. r[std-text.char.case-mapping] `to_lowercase` and `to_uppercase` return the mapping that [`lower`](#r-std-text.string.lower) and [`upper`](#r-std-text.more.upper) give the one-character string. So `'ß'.to_uppercase()` is `"SS"`.
10. r[std-text.char.case-mapping.unchanged] A character with no mapping maps to itself, so `'5'.to_uppercase()` is `"5"`.
11. r[std-text.char.ascii-case] `to_ascii_lowercase`, `to_ascii_uppercase`, and `eq_ignore_ascii_case` change no character outside `'A'` to `'Z'` and `'a'` to `'z'`.
12. r[std-text.char.digit.radix] `is_digit` with a `radix` below 2 or above 36 panics, as `to_digit` does. Panic: `explicit-panic`.
13. r[std-text.char.lowercase.cost] `is_lowercase` allocates nothing and takes at most logarithmic time in the Unicode property range count, as `is_uppercase` does.

> **Why.** The names and results are Rust's, so agents and readers
> already know them. `to_digit` reads ASCII only, so a number parser
> built on it accepts no digit of another script by accident.
> `is_uppercase` uses the derived `Uppercase` property, including uppercase Roman numerals and circled letters beyond the `Lu` category.
> Rust's `to_lowercase` and `to_uppercase` return an iterator of
> characters; hd returns the `string` that `lower` and `upper` return.

## UTF-8 Conversion

`to_utf8` copies a string's bytes, and `string::from_utf8` checks bytes
and makes a string of them, as
[`types.string.from-bytes`](../lang/04-type-system.md#r-types.string.from-bytes)
requires:

```text complete std/text/utf-8-conversion/utf8-valid-text.hd
use std.text.Utf8Error

fn decode(bytes: List[u8]) -> string:
    match string::from_utf8(bytes):
        .Ok(text) => text
        .Err(Utf8Error.InvalidSequence(position)) => "bad byte at $position"
        .Err(Utf8Error.Truncated(position)) => "cut short at $position"
```

`string::from_utf8_lossy` replaces malformed input with U+FFFD instead of returning an error.

| Receiver | Methods |
| --- | --- |
| `string` | `to_utf8(self) -> List[u8]`; `encode_utf16(self) -> EncodeUtf16`; the associated functions `from_utf8(bytes: List[u8]) -> Result[string, Utf8Error]` and `from_utf8_lossy(bytes: List[u8]) -> string` |

1. r[std-text.utf8.to-utf8] `to_utf8` returns a new list of the string's bytes, in order.
2. r[std-text.utf8.from-utf8] `string::from_utf8(bytes)` returns `.Ok` of the string whose bytes are `bytes` when they are well-formed UTF-8, and `.Err` otherwise.
3. r[std-text.utf8.well-formed] Well-formed UTF-8 is that of the Unicode Standard, so an overlong encoding, a surrogate code point, and a value above U+10FFFF are not well formed.
4. r[std-text.utf8.round-trip] For every string `s`, `string::from_utf8(s.to_utf8())` is `.Ok(s)`.
5. r[std-text.utf8.error.declared-positions] `std.text` declares the enum `Utf8Error`, with the variants `InvalidSequence(position: usize)` and `Truncated(position: usize)`. Code imports it, as in `use std.text.Utf8Error`.
6. r[std-text.utf8.error.first] The error describes the first sequence, from the start of `bytes`, that is not well formed.
7. r[std-text.utf8.error.truncated-position] An incomplete sequence gives `Truncated(position)` if every byte after the first is a continuation byte (`0x80` to `0xBF`). The first byte determines the required length. Here `position` is the byte offset of that first byte.
8. r[std-text.utf8.error.invalid] Otherwise it is `InvalidSequence(position)`, where `position` is the byte offset at which that sequence starts.
9. r[std-text.utf8.error.traits] `Utf8Error` implements `Eq`, `Debug`, and `Display`. Two errors are equal when they are the same variant with the same position.
10. r[std-text.utf8.from-utf8-lossy] `string::from_utf8_lossy(bytes)` preserves well-formed UTF-8 and replaces each maximal subpart of malformed UTF-8 with U+FFFD, as Rust's `String::from_utf8_lossy` does.
11. r[std-text.utf8.lossy-subpart] A replacement consumes the longest prefix that could begin a well-formed scalar encoding, or one byte when no such prefix exists.

> **Why.** A truncated `[0xE2, 0x82]` gives one replacement, while the overlong `[0xC0, 0xAF]` gives two.
> Lossy decoding preserves valid text around malformed sequences without dropping an offending byte that begins the next character.

| Rule | Error | Display text |
| --- | --- | --- |
| r[std-text.utf8.error.display.invalid] Invalid sequence | `InvalidSequence(position)` | `invalid UTF-8 sequence at byte ` followed by `position` in decimal |
| r[std-text.utf8.error.display.truncated-position] Truncated | `Truncated(position)` | `incomplete UTF-8 sequence at byte ` followed by `position` in decimal |

> **Note.** So `[0xE2, 0x82]` is `Truncated(0)`, `[0x68, 0xE2, 0x82]` is `Truncated(1)`, `[0xC3, 0x28]` is
> `InvalidSequence(0)`, and the overlong `[0xC0, 0xAF]` is
> `InvalidSequence(0)`.

12. r[std-text.utf8.encode-utf16] `string.encode_utf16(self) -> EncodeUtf16` returns a lazy `Iterator[u16]` of UTF-16 code units in order. Scalars below U+10000 yield one unit each. Each other scalar yields its high surrogate followed by its low surrogate.
13. r[std-text.utf8.encode-utf16.cursor] Copying the cursor keeps independent positions, and once it returns `.None`, later calls return `.None`.

## Parsing Text

`Parse` is the trait of a type that reads itself from text, as Rust's
`FromStr`. `string.parse::[T]()` calls it:

```text complete std/text/parsing-text/text-parse-trait.hd
use std.text.Parse

fn port(text: string) -> i32:
    match text.parse::[i32]():
        .Ok(value) => value
        .Err(_) => 8080

fn read[T < Parse](text: string) -> Result[T, T::Error]:
    T::parse(text)

fn flag(text: string) -> bool:
    text.parse::[bool]().unwrap_or(false)
```

The trait and the `bool`, `char`, and `string` impls are declared here.
The number impls are in [Integer Parsing](num.md#integer-parsing).

```text type-fragment
pub trait Parse:
    type Error
    fn parse(text: string) -> Result[Self, Self::Error]

pub enum ParseBoolError:
    Invalid

pub enum ParseCharError:
    Empty
    TooMany
```

1. r[std-text.parse.trait] `std.text` declares the trait `Parse` as above. It is not a prelude name; code imports it, as in `use std.text.Parse`.
2. r[std-text.parse.whole] `Self::parse(text)` reads the whole of `text`. An impl never trims, skips, or ignores any part of it.
3. r[std-text.parse.method] `std` gives `string` the method `parse[T < Parse](self) -> Result[T, T::Error]`, which returns `T::parse(self)`. Calling it needs no import, and the call names the type, as in `text.parse::[i32]()`.
4. r[std-text.parse.string] `string` implements `Parse` with `Error` set to `never`, and `parse` returns `.Ok` of the same text.
5. r[std-text.parse.bool] `bool` implements `Parse` with `Error` set to `ParseBoolError`. The text `"true"` gives `.Ok(true)`, and `"false"` gives `.Ok(false)`.
6. r[std-text.parse.bool-other] Any other text gives `.Err(ParseBoolError.Invalid)`. That includes `""`, `"True"`, `"1"`, and text with a space.
7. r[std-text.parse.bool-error] `std.text` declares `ParseBoolError` as above. It implements `Eq`, `Debug`, `Display`, and `Error`. Its `Display` text is ``provided string was not `true` or `false` ``.
8. r[std-text.parse.char] `char` implements `Parse` with `Error` set to `ParseCharError`. Text of exactly one Unicode scalar value gives `.Ok` of it.
9. r[std-text.parse.char-empty] Empty text gives `.Err(ParseCharError.Empty)`.
10. r[std-text.parse.char-many] Text of two or more scalar values gives `.Err(ParseCharError.TooMany)`.
11. r[std-text.parse.char-error] `std.text` declares `ParseCharError` as above, with `Eq`, `Debug`, `Display` and `Error` implementations. Its `Display` texts are `cannot parse a character from empty text` for `Empty` and `text has more than one character` for `TooMany`.
12. r[std-text.parse.never-traits] `never` implements `Eq`, `Debug`, `Display`, and `Error`, so `Result[string, never]` works wherever `Result[T, ParseNumberError]` does, and a generic reader over `T < Parse[Error = E]` and `E < Display` accepts `string`. No value of `never` exists, so none of their methods runs.

| Call | Result |
| --- | --- |
| `"true".parse::[bool]()` | `.Ok(true)` |
| `"yes".parse::[bool]()` | `.Err(ParseBoolError.Invalid)` |
| `"é".parse::[char]()` | `.Ok('é')` |
| `"ab".parse::[char]()` | `.Err(ParseCharError.TooMany)` |
| `"ab".parse::[string]()` | `.Ok("ab")` |

> **Why.** Like Rust's `FromStr`, `Parse` gives `std.cli` and `std.host` one typed read for built-in and user types.
> Implementations read the whole text so it means the same value everywhere, as numeric `Parse` does.

## Raw Text Prefix

The standard library declares one prefix, in `std.text`:

| Rule | Declaration | Meaning |
| --- | --- | --- |
| r[std-text.prefix.std.r.reference-values] Raw text | `@str_prefix pub fn r(t: Template[*dyn Display]) -> string` | the pieces joined with the values' `Display` text, with no escape processed |

1. r[std-text.prefix.std.r-meaning] So `r"\d+ $n"` is the text `\d+ ` followed by the `Display` text of `n`, and `r"a\"b"` keeps its backslash.
2. r[std-text.prefix.std.only-r] `r` is the only standard prefix. `std` declares no `b`, so `b"..."` names nothing until a bytes type exists.
3. r[std-text.prefix.std.import-text] `std.text` declares the string prefix `r`. It is not a prelude name; code imports it, as in `use std.text.r`.

```text complete std/text/raw-text-prefix/string-prefix-std-r.hd
use std.text.r

fn digits(count: i32) -> string:
    r"\d{$count}"  # the text \d{ then count, then }
```

See also: [Prefixed Strings](../lang/05-expressions.md#prefixed-strings), which
specifies how a prefixed string calls its prefix function.

## More String Methods

`std` also gives `string` methods that test, search, and trim text:

```text complete std/text/more-string-methods/string-more-methods.hd|std/text/more-string-methods/string-rfind-splitn.hd
fn extension(name: string) -> string?:
    match name.rfind("."):
        .Some(at) => .Some(name.slice(at + 1, name.len()))  # "gz" for "a.tar.gz"
        .None => .None

fn header(line: string) -> string?:
    if line.is_empty() || !line.contains(":"):
        return .None
    match line.strip_prefix("# "):
        .Some(rest) => .Some(rest.trim_end().upper())
        .None => .None
```

| Receiver | Methods |
| --- | --- |
| `string` | `is_empty(&self) -> bool`; `ends_with(&self, suffix: string) -> bool`; `contains(&self, needle: string) -> bool`; `find(&self, needle: string) -> usize?`; `rfind(&self, needle: string) -> usize?`; `trim_start(self) -> string`; `trim_end(self) -> string`; `upper(self) -> string`; `strip_prefix(self, prefix: string) -> string?`; `strip_suffix(self, suffix: string) -> string?` |

1. r[std-text.more.is-empty] `is_empty` is true exactly when the string has no bytes.
2. r[std-text.more.ends-with] `ends_with` compares scalar sequences exactly, as `starts_with` does.
3. r[std-text.more.contains] `contains(needle)` is true when `needle` occurs in the string. An empty `needle` occurs in every string.
4. r[std-text.more.find] `find(needle)` returns the byte offset of the first occurrence of `needle` in `.Some`, or `.None`. An empty `needle` is found at 0.
5. r[std-text.rfind] `rfind(needle)` returns the byte offset of the last occurrence of `needle` in `.Some`, or `.None`. Occurrences may overlap, so `"aaaa".rfind("aa")` is `.Some(2)`.
6. r[std-text.rfind.empty] An empty `needle` is found at the length of the string in bytes, as in Rust, so `"abc".rfind("")` is `.Some(3)`.
7. r[std-text.rfind.linear] `rfind` takes time linear in the lengths of the string and the needle together.
8. r[std-text.more.trim-ends] `trim_start` removes the Unicode `White_Space` property at the start only, and `trim_end` at the end only.
9. r[std-text.more.upper] `upper` uses Unicode Default Case Conversion with full mappings, as `lower` does.
10. r[std-text.more.strip] `strip_prefix(prefix)` returns the rest of the string after `prefix` in `.Some` when the string starts with it, and `.None` otherwise. `strip_suffix` does the same at the end.

| Call | Result |
| --- | --- |
| `"héllo".find("llo")` | `.Some(3)` |
| `"abc".contains("")` | `true` |
| `"  a ".trim_start()` | `"a "` |
| `"straße".upper()` | `"STRASSE"` |
| `"key=1".strip_prefix("key=")` | `.Some("1")` |

> **Why.** The names are Rust's `str` methods. `find` gives a byte
> offset, so its result is a valid `slice` bound.

## Joining And Building

The `join` method formats list elements with `Display`; `StringBuilder`
assembles pieces of text:

```text complete std/text/joining-and-building/text-join-builder.hd|std/text/joining-and-building/display-list-join.hd
use std.text.StringBuilder

fn csv(cells: List[string]) -> string:
    cells.join(",")

fn numbers(cells: List[i32]) -> string:
    cells.join(",")

fn report(names: List[string]) -> string:
    out := StringBuilder::new()
    for name in names:
        out.push("- ")
        out.push(name)
        out.push_char('\n')
    out.build()
```

1. r[std-text.join.list-home] `std.collections.list` gives `List[T < Display]` the method `join(&self, separator: string) -> string`, requiring no import.
2. r[std-text.join.display-result] `join` returns each element's `Display.write` text in list order, separated by `separator`, with no leading or trailing separator.
3. r[std-text.builder.decl-struct] `std.text` declares the struct `StringBuilder`, with private fields, which implements `Debug`. Code imports it, as in `use std.text.StringBuilder`.
4. r[std-text.builder.new-ref] `StringBuilder::new() -> *mut StringBuilder` returns an empty builder, a new object. Every copy of the reference pushes to that one builder.
5. r[std-text.builder.push-local] `StringBuilder.push(&mut self, text: string) -> void` appends `text`.
6. r[std-text.builder.push-char-local] `StringBuilder.push_char(&mut self, c: char) -> void` appends the UTF-8 encoding of `c`, one to four bytes.
7. r[std-text.builder.push-ascii-local] `StringBuilder.push_ascii(&mut self, byte: u8) -> void` appends the byte `byte` as an ASCII character.
8. r[std-text.builder.push-ascii.range] A `byte` of 128 or more panics. Panic: `explicit-panic`.
9. r[std-text.builder.reserve-local] `StringBuilder.reserve(&mut self, count: usize) -> void` makes room for at least `count` more bytes without appending text.
10. r[std-text.builder.build-local] `StringBuilder.build(&mut self) -> string` returns every text pushed since the builder was made or last built, in push order, joined with nothing between, and empties the builder.
11. r[std-text.builder.unique-storage] A `StringBuilder` value owns its byte storage uniquely and does not implement `Copy`; its counted references remain copyable.
12. r[std-text.builder.truncate] `StringBuilder.truncate(&mut self, length: usize)` removes the bytes after `length`, leaving the builder unchanged when `length` is at least its current byte length.
13. r[std-text.builder.truncate-boundary] A shorter truncation length inside a scalar panics. Panic: `index-out-of-bounds`.
14. r[std-text.builder.pop] `StringBuilder.pop(&mut self) -> char?` removes and returns its final scalar, or returns `.None` when empty.
15. r[std-text.builder.insert] `StringBuilder.insert(&mut self, index: usize, value: char)` inserts the scalar's UTF-8 bytes at the byte offset, preserving the remaining text.
16. r[std-text.builder.insert-boundary] An insertion offset past the byte length or inside a scalar panics. Panic: `index-out-of-bounds`.
17. r[std-text.builder.clear] `StringBuilder.clear(&mut self)` removes all accumulated text.
18. r[std-text.builder.edit-capacity] Truncation, popping, and clearing retain the allocated capacity for later appends or insertions.
19. r[std-text.builder.edit-shared] These edits change the same builder through every reference, preserving previously built string values.
20. r[std-text.builder.with-capacity] `StringBuilder::with_capacity(capacity) -> *mut StringBuilder` returns an empty builder with room for at least `capacity` UTF-8 bytes.
21. r[std-text.builder.capacity] `capacity(&self) -> usize` returns the byte capacity of the builder's current storage.
22. r[std-text.builder.shrink-to-fit] `shrink_to_fit(&mut self) -> void` releases excess byte storage while preserving text, shared builder references, and previously built strings.

> **Why.** These are Rust's `String` byte-boundary edits: truncation and
> clearing change length, popping examines one scalar, and insertion moves
> the suffix once. A builder need not build and copy a string to edit it.

23. r[std-text.builder.len] `StringBuilder.len(&self) -> usize` returns the builder's text length in bytes, and `is_empty(&self) -> bool` returns whether that length is zero.
24. r[std-text.builder.insert-str] `StringBuilder.insert_str(&mut self, index: usize, text: string)` inserts `text`'s bytes at the byte offset, preserving the remaining text.
25. r[std-text.builder.remove] `StringBuilder.remove(&mut self, index: usize) -> char` removes and returns the scalar that starts at the byte offset.
26. r[std-text.builder.retain] `StringBuilder.retain(&mut self, keep: F)`, for `F < FnMut(char) -> bool`, calls `keep` once on each scalar in order and removes the scalars it returns `false` for, keeping the rest in order.
27. r[std-text.builder.drain] `StringBuilder.drain(&mut self, range: Range[usize]) -> Chars` removes the bytes in `range` when called and returns a cursor over the removed scalars, which later edits do not change.
28. r[std-text.builder.replace-range] `StringBuilder.replace_range(&mut self, range: Range[usize], text: string)` replaces the bytes in `range` with `text`'s bytes.
29. r[std-text.builder.split-off] `StringBuilder.split_off(&mut self, at: usize) -> string` removes the bytes from the byte offset to the end and returns them as a string.
30. r[std-text.builder.range-boundary] An `insert_str` or `split_off` offset, or a range end, that is past the byte length or inside a scalar panics. So does a range whose start exceeds its end, and a `remove` offset that is not the start of a scalar. Panic: `index-out-of-bounds`.
31. r[std-text.builder.range-edits-shared] These edits change the one builder through every reference, keep its allocated capacity, and leave previously built strings unchanged.
32. r[std-text.builder.range-edits-cost] Each edit moves the bytes following the edited range at most once. In one pass, `retain` moves each kept scalar at most once.

> **Why.** These are Rust's `String` edits by byte offset. Swift spells
> them with `String.Index` ranges (`insert(contentsOf:at:)`,
> `replaceSubrange`, `removeSubrange`), and Go's `strings.Builder` only
> appends. `split_off` returns a `string`, as `build` does, rather than a
> second builder. `drain` copies the removed bytes into the cursor's own
> string, so the builder stays free to change while the cursor is in use.

12. r[std-text.join.display-once] `join` calls each element's `Display.write` exactly once, in list order, even with an empty separator.
13. r[std-text.join.display-empty] An empty list joins to `""`; a singleton joins to its element's display text.
14. r[std-text.join.display-cost] Excluding custom display work, `join` takes amortized linear time in element count and output bytes, using one growing output buffer.

| Calls on a new builder `b` | `b.build()` gives | A second `b.build()` gives |
| --- | --- | --- |
| `b.push("ab")`, then `b.push_char('c')` | `"abc"` | `""` |
| `b.push_ascii(104)`, then `b.push_ascii(105)` | `"hi"` | `""` |
| `b.reserve(8)`, then `b.push_ascii(33)` | `"!"` | `""` |
| `b.push_ascii(200)` | panics `explicit-panic` | |

> **Why.** The established name is Rust's string-slice `join`; displayable
> non-string elements follow Rust itertools' `Itertools::join`. Both
> produce text separated between elements. Streaming `Display.write`
> lets implementations avoid intermediate strings and repeated concatenation.
> There is no second free-function spelling.
>
> A builder holds one byte buffer. Like Go's `strings.Builder`, it avoids copying the bytes into the returned string.
> `build` hands over the buffer and starts again.
>
> `push_ascii` accepts only ASCII. Other characters go through `push_char` or `push`.
> These operations preserve valid UTF-8, so `build` needs no validation.


## Prefix Helpers

`std.text` gives a custom string prefix the helpers that `r` uses:

```text complete std/text/prefix-helpers/text-prefix-helpers.hd
use std.ops.{Template, str_prefix}
use std.text.{interpolate, process_escapes}

@str_prefix
fn cooked(t: Template[i32]) -> string:
    let mut pieces: List[string] = []
    for piece in t.raw_parts:
        match process_escapes(piece):
            .Ok(text) => pieces.push(text)
            .Err(error) => pieces.push("?${error.position}")
    interpolate(Template { raw_parts: pieces, values: t.values })
```

1. r[std-text.prefix-helper.interpolate] `std.text` declares `pub fn interpolate[T < Display](t: Template[T]) -> string`, which joins the raw pieces and the values' `Display` text, alternating, starting with the first piece.
2. r[std-text.prefix-helper.escapes] `std.text` declares `pub fn process_escapes(text: string) -> Result[string, EscapeError]`, which replaces each escape sequence of [Escape Sequences](../lang/01-lexical-structure.md#escape-sequences) with its meaning.
3. r[std-text.prefix-helper.escape-error-value] `std.text` declares `pub struct EscapeError`, a value with one public field, `position: usize`, the byte offset of the first invalid escape's backslash. It implements `Eq` and `Debug`.
4. r[std-text.prefix-helper.final-backslash] A lone final backslash is an invalid escape.

| Call | Result |
| --- | --- |
| `process_escapes("a\\tb")` | `.Ok` of `a`, a tab, and `b` |
| `process_escapes("é\\q")` | `.Err(EscapeError { position: 2 })` |

> **Why.** The field is `position`, as in every other std error. Its
> byte unit is the one `slice` takes.

## Checked String Views

```text complete
fn middle(text: string, start: usize, end: usize) -> string?:
    text.get(start, end)

fn halves(text: string, index: usize) -> (string, string):
    text.split_at(index)
```

1. r[std-text.boundary.public] `string.is_char_boundary(&self, index: usize) -> bool` recognizes UTF-8 scalar boundaries, including zero and the byte length.
2. r[std-text.boundary.outside] An index beyond the byte length is not a character boundary.
3. r[std-text.get.decl] `string.get(self, start: usize, end: usize) -> string?` returns the byte range as a shared string view.
4. r[std-text.get.invalid] A reversed range, out-of-range offset, or offset inside a scalar returns `.None` without panicking.
5. r[std-text.get.empty] An empty range at any scalar boundary returns `.Some("")`.
6. r[std-text.split-at.decl] `string.split_at(self, index: usize) -> (string, string)` returns shared views before and after that byte offset.
7. r[std-text.split-at.invalid] A split offset outside the string or inside a scalar panics. Panic: `index-out-of-bounds`.

> **Why.** These are Rust's checked byte-range and split operations with hd's owned string views.
> They reuse the same boundary rules as `slice`.

## ASCII-only Operations

```hd complete
fn lowercase() -> string:
    "ÉCOLE".to_ascii_lowercase()  # "École"
```

1. r[std-text.ascii.test] `string.is_ascii(&self) -> bool` is true when every byte is below 128, including for the empty string.
2. r[std-text.ascii.lower] `string.to_ascii_lowercase(self) -> string` maps ASCII `A`–`Z` to `a`–`z`, leaving every other byte unchanged.
3. r[std-text.ascii.upper] `string.to_ascii_uppercase(self) -> string` maps ASCII `a`–`z` to `A`–`Z`, leaving every other byte unchanged.
4. r[std-text.ascii.eq] `string.eq_ignore_ascii_case(&self, other: string) -> bool` compares the bytes after ASCII case folding, without allocating transformed strings.
5. r[std-text.ascii.non-ascii] ASCII-only operations preserve non-ASCII UTF-8 bytes; they perform no Unicode case conversion or locale lookup.

> **Why.** Protocols and identifiers often require ASCII case rules.
> Unicode `lower` and `upper` retain their existing whole-string mappings.

## Bounded Literal Replacement

```text complete
fn first_name(text: string) -> string:
    text.replacen("old", "new", 1)
```

1. r[std-text.replacen.decl] `string.replacen(self, old: string, replacement: string, count: usize) -> string` replaces at most `count` literal matches.
2. r[std-text.replacen.order] Matches are non-overlapping and consumed from left to right, as for `replace`.
3. r[std-text.replacen.zero] A zero count returns the original text unchanged.
4. r[std-text.replacen.empty] An empty `old` matches scalar boundaries, including both ends, and only the first `count` boundaries are replaced.
5. r[std-text.replacen.remainder] After the last replacement, all remaining input is retained unchanged; counts exceeding the available matches behave like `replace`.

> **Why.** Rust's bounded match-and-append algorithm limits edits without changing the literal pattern model.
> Both replacement operations share one searcher and one assembly implementation.


## Reverse Splitting And Literal Matches

```hd complete
fn extension_first() -> List[string]:
    "notes.tar.gz".rsplitn(".", 2)  # ["gz", "notes.tar"]
```

1. r[std-text.rsplit.decl] `string.rsplit(self, separator: string) -> RSplit` returns a lazy `Iterator[string]` over pieces separated by non-overlapping matches searched from the end.
2. r[std-text.rsplit.empty] An empty separator yields scalar strings in reverse order, without additional empty pieces, matching hd's `split` convention.
3. r[std-text.rsplitn.decl] `string.rsplitn(self, separator: string, n: usize) -> List[string]` returns at most `n` pieces from the end, leaving the remaining prefix as its final piece.
4. r[std-text.rsplitn.small] A limit of zero returns `[]`; one returns the whole input, except an empty input with an empty separator returns `[]`.
5. r[std-text.rsplit-once.decl] `string.rsplit_once(self, separator: string) -> (string, string)?` returns the text before and after the last match, or `.None` when absent.
6. r[std-text.rsplit-once.empty] An empty separator matches at the input's end.
7. r[std-text.split-terminator.decl] `string.split_terminator(self, separator: string) -> SplitTerminator` returns a lazy `Iterator[string]` with `split`'s pieces except its final empty piece.
8. r[std-text.matches.decl] `string.matches(self, needle: string) -> Matches` returns a lazy `Iterator[string]` of non-overlapping literal matches in source order.
9. r[std-text.match-indices.decl] `string.match_indices(self, needle: string) -> MatchIndices` returns a lazy `Iterator[(usize, string)]` of those matches' byte offsets and string views.
10. r[std-text.matches.empty] An empty needle matches every scalar boundary, including both endpoints and the sole boundary of an empty input.
11. r[std-text.split-inclusive.decl] `string.split_inclusive(self, separator: string) -> SplitInclusive` returns a lazy `Iterator[string]` with `split`'s pieces, each piece before a match followed by that match's bytes.
12. r[std-text.split-inclusive.trailing] It yields no final empty piece, so an empty input yields nothing, and an empty separator yields the scalars as `split` does.
13. r[std-text.rmatches.decl] `string.rmatches(self, needle: string) -> RMatches` returns a lazy `Iterator[string]` of non-overlapping literal matches searched from the end, last first.
14. r[std-text.rmatch-indices.decl] `string.rmatch_indices(self, needle: string) -> RMatchIndices` returns a lazy `Iterator[(usize, string)]` of those matches' byte offsets and string views.
15. r[std-text.rmatches.empty] An empty needle matches the scalar boundaries that `matches` gives it, in reverse order.
16. r[std-text.match-cursors.values] Copying these cursor values preserves independent traversal positions and their immutable source views.
17. r[std-text.match-cursors.exhaustion] Once one of these iterators returns `.None`, all later calls return `.None`.
18. r[std-text.match-cursors.lazy] Construction may preprocess the separator or needle but does not search or split the input until advanced.

> **Why.** These follow Rust's literal search and split adapters, retaining
> hd's existing empty-separator split convention. Reverse cursors reuse one
> reverse KMP table, and forward match cursors reuse the Two-Way searcher.
> `split_inclusive` drops a trailing empty piece, as Rust's does; Go's
> `strings.SplitAfter` keeps it.

## Character-set Trimming And Centering

```hd complete
fn unpad() -> string:
    "-.name.-".trim_matches(".-")  # "name"
```

1. r[std-text.trim-matches.decl] `string.trim_matches(self, chars: string) -> string` removes leading and trailing scalars belonging to the character set in `chars`.
2. r[std-text.trim-matches.start] `string.trim_start_matches(self, chars: string) -> string` removes only leading scalars belonging to that set.
3. r[std-text.trim-matches.end] `string.trim_end_matches(self, chars: string) -> string` removes only trailing scalars belonging to that set.
4. r[std-text.trim-matches.set] The argument supplies individual scalars, not a substring; duplicate scalars do not change the set.
5. r[std-text.trim-matches.empty] An empty set leaves the string unchanged; an empty input yields an empty string.
6. r[std-text.trim-matches.view] Trimming returns a shared string view and preserves all interior scalars.
7. r[std-text.pad.center] `string.pad_center(self, width: usize, fill: char = ' ') -> string` adds fill scalars on both sides until reaching `width` scalars.
8. r[std-text.pad.center-odd] An odd number of padding scalars places the extra scalar on the right, matching centered interpolation.
9. r[std-text.pad.center-short] A width no larger than the input's scalar count leaves the string unchanged.

> **Why.** The trim argument is the approved character set, following Rust's
> character-slice patterns without introducing a generic pattern interface.
> Centering shares the existing scalar width and interpolation alignment rules.

## Escaping

`escape_debug` and `escape_default` return a string’s text with special characters written as escapes.

```hd complete
fn visible_tab() -> string:
    "a\tb".escape_debug()  # A backslash and t replace the tab
```

| Call | Result |
| --- | --- |
| `"a\tb$".escape_debug()` | `a\tb\$` |
| `"é\u{1}".escape_debug()` | `é\u{01}` |
| `"it's é".escape_default()` | `it\'s \u{e9}` |
| `"\0~".escape_default()` | `\u{0}~` |

1. r[std-text.escape.debug] `string.escape_debug(self) -> string` returns the text that `Debug` writes for the string, without its two enclosing quotes.
2. r[std-text.escape.default] `string.escape_default(self) -> string` writes each scalar value of the text in order, with the escapes in the table below.
3. r[std-text.escape.default.hex] A `\u{…}` escape writes the scalar value in lowercase hexadecimal with no leading zeros, so NUL is `\u{0}`.
4. r[std-text.escape.empty] Both methods return an empty string for an empty string, and the text unchanged when it holds nothing to escape.

| Scalar value | `escape_default` writes |
| --- | --- |
| tab, carriage return, line feed | `\t`, `\r`, `\n` |
| `'`, `"`, `\` | a backslash, then the character |
| any other value from U+0020 to U+007E | the character itself |
| every other value, including NUL, DEL and all non-ASCII | `\u{…}` |

> **Why.** These are Rust's `str::escape_debug` and `str::escape_default`, returning a `string` instead of an iterator.
> `escape_debug` shares `Debug`'s escaper, so the two cannot drift; `escape_default` gives pure-ASCII output for logs and protocols.

See also: [`std-format.debug.source.string`](format.md#r-std-format.debug.source.string).
