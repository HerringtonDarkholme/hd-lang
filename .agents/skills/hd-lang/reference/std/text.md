# Module `std.text`

Work with text: search, split, trim, convert and build `string` values.

std.text.r  pub fn r(t: Template[*dyn Display]) -> string  The raw string prefix: `r"..."` keeps backslashes as written, and still fills in `$value` pieces.
std.text.interpolate  pub fn interpolate[T < Display](t: Template[T]) -> string  Joins a template's literal pieces with the `Display` text of its values.
std.text.EscapeError  pub struct EscapeError  A malformed escape in text given to `std.text.process_escapes`; `position` is the byte offset of the problem.
std.text.process_escapes  pub fn process_escapes(text: string) -> Result[string, EscapeError]  Replaces the escape sequences in `text` with the characters they stand for.
std.text.Utf8Error  pub enum Utf8Error  Why bytes are not valid UTF-8: `InvalidSequence` is a bad byte sequence, `Truncated` means the bytes end in the middle of a character.
std.text.Parse  pub trait Parse  A type that can be read from text, so that `text.parse::[T]()` works for it.
std.text.ParseBoolError  pub enum ParseBoolError  The error of reading a `bool` from text that is neither `true` nor `false`.
std.text.ParseCharError  pub enum ParseCharError  The error of reading a `char` from text that is empty (`Empty`) or has more than one character (`TooMany`).
std.text.StringBuilder  pub struct StringBuilder  A string you build by adding pieces, cheaper than joining with `+` in a loop.
std.text.Split  pub struct Split  A lazy cursor over the pieces from `std.text.string.split`.
std.text.RSplit  pub struct RSplit  A lazy cursor over pieces from the end of a string.
std.text.SplitTerminator  pub struct SplitTerminator  A split cursor that omits its final empty piece.
std.text.MatchIndices  pub struct MatchIndices  A lazy cursor over literal match byte offsets and source views.
std.text.Matches  pub struct Matches  A lazy cursor over non-overlapping literal source views.
std.text.Lines  pub struct Lines  A lazy cursor over the lines from `std.text.string.lines`.
std.text.SplitWhitespace  pub struct SplitWhitespace  A lazy cursor over the Unicode whitespace-separated words of a string.
std.text.Chars  pub struct Chars  The cursor of a string's `std.text.string.chars`: its characters in order.
std.text.CharIndices  pub struct CharIndices  The cursor of a string's `std.text.string.char_indices`: `(byte offset, character)` pairs in order.
std.text.Bytes  pub struct Bytes  The cursor of a string's `std.text.string.bytes`: its bytes in order.
std.text.SplitInclusive  pub struct SplitInclusive  A split cursor whose pieces keep their separator.
std.text.RMatchIndices  pub struct RMatchIndices  A lazy cursor over literal match byte offsets and views, from the end.
std.text.RMatches  pub struct RMatches  A lazy cursor over non-overlapping literal source views, from the end.
std.text.EncodeUtf16  pub struct EncodeUtf16  The cursor of a string's `std.text.string.encode_utf16`: its UTF-16 code units in order.
std.text.string  impl string
std.text.char  impl char
