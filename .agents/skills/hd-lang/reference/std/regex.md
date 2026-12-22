# Module `std.regex`

Search, capture, replace and split text with regular expressions.

std.regex.escape  pub fn escape(text: string) -> string  Returns `text` with every regex metacharacter backslash-escaped, so it matches itself literally.
std.regex.Regex  pub struct Regex  A compiled regular expression.
std.regex.Match  pub struct Match  One match: its `start` and `end` byte offsets and the matched `text`.
std.regex.Captures  pub struct Captures  The groups of one match: group 0 is the whole match, then each `(...)` in order.
std.regex.RegexError  pub enum RegexError  Why a pattern failed to compile, or why decoding a match failed.
std.regex.Replacer  pub trait Replacer  What `std.regex.Regex.replace` and `std.regex.Regex.replace_all` accept as a replacement: a template string or a function.
std.regex.Matches  pub struct Matches  The iterator that `std.regex.Regex.find_all` returns, of `std.regex.Match` values.
std.regex.CaptureMatches  pub struct CaptureMatches  The iterator that `std.regex.Regex.captures_all` returns, of `std.regex.Captures` values.
std.regex.Split  pub struct Split  The iterator that `std.regex.Regex.split` returns, of the pieces between matches.
