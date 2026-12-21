# Module `std.regex`

Search, capture, replace and split text with regular expressions.

## Compiling and reusing a pattern

Compile a [`Regex`] once with `Regex::new` and reuse it.
Use [`escape`] to match user text literally.

- Test for a match with [`Regex.is_match`].
- Locate a match with [`Regex.find`] or read groups with [`Regex.captures`].
- Edit all matches with [`Regex.replace_all`].

## Pattern syntax

The RE2 subset shared with Go and Rust includes character classes,
repetition, anchors, groups and named groups such as `(?P<name>...)`.
It supports `\d`, `\w`, `\s`, flags such as `(?i)` and Unicode properties.

## Match order and cost

Matching is leftmost-first. At the earliest position that matches,
the first successful alternative wins. Offsets count bytes in the text.

The syntax excludes backreferences and lookaround. Search time is
proportional to pattern size times text length, so a fixed pattern
takes linear time even on input that would cause excessive backtracking.

## Examples

```hd
use std.regex.Regex
use std.text.r

re := Regex::new(r"(?P<year>[0-9]{4})-(?P<month>[0-9]{2})").unwrap()
caps := re.captures("released 2026-12-19").unwrap()
assert_equal(caps.name("year").unwrap().text, "2026")
assert_equal(caps.get(2).unwrap().text, "12")
assert_equal(re.replace_all("2026-12 and 2027-01", "\${month}/\${year}"), "12/2026 and 01/2027")
```

<a id="Regex"></a>
## `Regex`

```hd
pub struct Regex:
    # private fields omitted
```

A compiled regular expression.

It is immutable and cheap to clone, and every search takes time linear in
the text. Compile once, outside loops. Methods that find things return byte
offsets and the matched text in a [`Match`]; those with groups return
[`Captures`].

### Examples

```hd
use std.regex.Regex

re := Regex::new("[0-9]+").unwrap()
assert(re.is_match("room 42"))
assert_equal(re.find("room 42").unwrap().text, "42")
```

`impl Regex`

<h3 id="Regex.new"><code>pub fn new(pattern: string) -&gt; Result[Regex, RegexError]</code></h3>

Compiles `pattern`.

Write the pattern as a raw string, `r"..."`, so backslashes stay as
typed.

#### Errors

Returns a [`RegexError`] with the byte position of the first problem: an
unbalanced paren or bracket, a bad escape, range or repeat count, a
group form RE2 does not support (such as lookahead), a duplicate group
name, or a pattern that compiles to too large a program.

#### Examples

```hd
use std.regex.{Regex, RegexError}
use std.text.r

assert(Regex::new(r"^[a-z]+$").is_ok())
assert_equal(Regex::new("*a").err().unwrap(), RegexError.NothingToRepeat(0))
assert(Regex::new("(?=a)").is_err())
```

<h3 id="Regex.capture_names"><code>pub fn capture_names(&amp;self) -&gt; List[string?]</code></h3>

Returns each group's name by index; unnamed groups, and group 0, are
`.None`.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("(?P<a>x)(y)").unwrap()
assert_equal(re.capture_names(), [.None, .Some("a"), .None])
```

<h3 id="Regex.pattern"><code>pub fn pattern(&amp;self) -&gt; string</code></h3>

Returns the source text the regex was compiled from.

#### Examples

```hd
use std.regex.Regex

assert_equal(Regex::new("a+").unwrap().pattern(), "a+")
```

<h3 id="Regex.is_match"><code>pub fn is_match(&amp;self, text: string) -&gt; bool</code></h3>

Tells whether the regex matches anywhere in `text`.

Anchor with `^` and `$` to test the whole text. It is the cheapest
search, since it tracks no positions.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("^[0-9]+$").unwrap()
assert(re.is_match("123"))
assert(!re.is_match("12a"))
```

<h3 id="Regex.find"><code>pub fn find(&amp;self, text: string) -&gt; Match?</code></h3>

Returns the leftmost match in `text`, or `.None`.

Of several matches starting at the same place, it returns the one the
pattern prefers: the first alternative, and the longest for a greedy
repeat.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("a|ab").unwrap()
assert_equal(re.find("xab").unwrap().text, "a")
assert(Regex::new("z").unwrap().find("abc").is_none())
```

<h3 id="Regex.find_at"><code>pub fn find_at(&amp;self, text: string, start: usize) -&gt; Match?</code></h3>

Returns the first match at or after byte offset `start`, still seeing
the text before it.

Use it to resume a search; `^` and `\b` look at the real preceding text.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("[0-9]+").unwrap()
found := re.find_at("12 34", 2).unwrap()
assert_equal(found.text, "34")
assert_equal(found.start, 3)
```

<h3 id="Regex.find_all"><code>pub fn find_all(&amp;self, text: string) -&gt; Matches</code></h3>

Returns an iterator over every non-overlapping match, left to right.

It finds matches as you ask for them, so `take(1)` stops early. An empty
match advances by one character.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("[0-9]+").unwrap()
numbers := re.find_all("a1 b22 c333").map(fn(m): m.text).collect::[List[string]]()
assert_equal(numbers, ["1", "22", "333"])
```

<h3 id="Regex.captures"><code>pub fn captures(&amp;self, text: string) -&gt; Captures?</code></h3>

Returns the groups of the leftmost match, or `.None`.

Capturing costs more than [`Regex.find`]; use [`Regex.is_match`] or `find` when you need
no groups.

#### Examples

```hd
use std.regex.Regex
use std.text.r

re := Regex::new(r"(\w+)@(\w+)").unwrap()
caps := re.captures("mail ada@example now").unwrap()
assert_equal(caps.get(1).unwrap().text, "ada")
assert_equal(caps.get(2).unwrap().text, "example")
```

<h3 id="Regex.captures_at"><code>pub fn captures_at(&amp;self, text: string, start: usize) -&gt; Captures?</code></h3>

Returns the groups of the first match at or after byte offset `start`,
seeing the whole text.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("([a-z])([0-9])").unwrap()
caps := re.captures_at("a1 b2", 2).unwrap()
assert_equal(caps.get(1).unwrap().text, "b")
```

<h3 id="Regex.decode"><code>pub fn decode[T &lt; Deserialize](self, text: string) -&gt; Result[T, RegexError]</code></h3>

Reads the first match into a record, one named group per field.

A group named for each field is converted to the field's type. Use it to
parse structured lines straight into a struct.

#### Errors

Returns `.NoMatch` when the text does not match, `.MissingGroup` when a field
has no group, and `.WrongType` when a group's text does not convert.


<h3 id="Regex.captures_all"><code>pub fn captures_all(&amp;self, text: string) -&gt; CaptureMatches</code></h3>

Returns an iterator over the groups of every non-overlapping match.

#### Examples

```hd
use std.regex.Regex

re := Regex::new("(?P<k>[a-z]+)=(?P<v>[0-9]+)").unwrap()
keys := re.captures_all("a=1, b=2").map(fn(c): c.name("k").unwrap().text).collect::[List[string]]()
assert_equal(keys, ["a", "b"])
```

<h3 id="Regex.replace"><code>pub fn replace[R &lt; Replacer](&amp;self, text: string, replacement: R) -&gt; string</code></h3>

Returns `text` with its first match replaced.

`replacement` is a template string (`$1`, `${name}`, `$$`) or a function
of `&Captures`. The text is returned unchanged when nothing matches.

#### Examples

```hd
use std.regex.Regex
use std.text.r

re := Regex::new("([a-z]+) ([a-z]+)").unwrap()
assert_equal(re.replace("hello world, foo bar", "\$2 \$1"), "world hello, foo bar")
```

<h3 id="Regex.replace_all"><code>pub fn replace_all[R &lt; Replacer](&amp;self, text: string, replacement: R) -&gt; string</code></h3>

Returns `text` with every non-overlapping match replaced.

It makes one pass over the text. Use a function replacement to compute
each new text from the match.

#### Examples

```hd
use std.regex.Regex
use std.text.r

re := Regex::new("[aeiou]").unwrap()
assert_equal(re.replace_all("education", "_"), "_d_c_t__n")
assert_equal(re.replace_all("education", "\$\$"), "\$d\$c\$t\$\$n")
```

<h3 id="Regex.split"><code>pub fn split(&amp;self, text: string) -&gt; Split</code></h3>

Returns an iterator over the pieces of `text` between the matches.

The text before the first match and after the last are pieces too, so it
always yields at least one.

#### Examples

```hd
use std.regex.Regex
use std.text.r

re := Regex::new(r"\s*,\s*").unwrap()
parts := re.split("a , b,c").collect::[List[string]]()
assert_equal(parts, ["a", "b", "c"])
```

<a id="Match"></a>
## `Match`

```hd
pub struct Match:
    pub start: usize
    pub end: usize
    pub text: string
```

One match: its `start` and `end` byte offsets and the matched `text`.

### Examples

```hd
use std.regex.Regex

found := Regex::new("b+").unwrap().find("aabbbc").unwrap()
assert_equal(found.start, 2)
assert_equal(found.end, 5)
assert_equal(found.text, "bbb")
```

<a id="Match.start"></a>
### `Match.start`

```hd
pub start: usize
```

The byte offset where the match starts.

<a id="Match.end"></a>
### `Match.end`

```hd
pub end: usize
```

The byte offset one past the match's end.

<a id="Match.text"></a>
### `Match.text`

```hd
pub text: string
```

The matched text.

<a id="Captures"></a>
## `Captures`

```hd
pub struct Captures:
    # private fields omitted
```

The groups of one match: group 0 is the whole match, then each `(...)` in
order.

Read a group by number with [`Captures.get`] or by name with [`Captures.name`]. A group that did
not take part in the match is `.None`.

### Examples

```hd
use std.regex.Regex

caps := Regex::new("(a)(x)?").unwrap().captures("ab").unwrap()
assert_equal(caps.len(), 3)
assert_equal(caps.get(1).unwrap().text, "a")
assert(caps.get(2).is_none())
```

`impl Captures`

<h3 id="Captures.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of groups, counting the whole match as group 0.


<h3 id="Captures.get"><code>pub fn get(&amp;self, index: usize) -&gt; Match?</code></h3>

Returns group `index`, or `.None` when it took no part in the match or does not exist.


<h3 id="Captures.name"><code>pub fn name(&amp;self, name: string) -&gt; Match?</code></h3>

Returns the group called `name`, or `.None` when it took no part or there is no such group.


<h3 id="Captures.decode"><code>pub fn decode[T &lt; Deserialize](self) -&gt; Result[T, RegexError]</code></h3>

Decodes this capture set as a record through its Deserialize implementation.

<a id="Matches"></a>
## `Matches`

```hd
pub struct Matches:
    # private fields omitted
```

The iterator that [`Regex.find_all`] returns, of [`Match`] values.


<a id="CaptureMatches"></a>
## `CaptureMatches`

```hd
pub struct CaptureMatches:
    # private fields omitted
```

The iterator that [`Regex.captures_all`] returns, of [`Captures`] values.


<a id="Split"></a>
## `Split`

```hd
pub struct Split:
    # private fields omitted
```

The iterator that [`Regex.split`] returns, of the pieces between matches.


<a id="RegexError"></a>
## `RegexError`

```hd
@error
pub enum RegexError:
    @error("missing closing ) at byte $position")
    MissingParen(position: usize)
    @error("unexpected ) at byte $position")
    UnmatchedParen(position: usize)
    @error("missing closing ] at byte $position")
    MissingBracket(position: usize)
    @error("invalid escape at byte $position")
    BadEscape(position: usize)
    @error("invalid character class range at byte $position")
    BadRange(position: usize)
    @error("missing argument to repetition operator at byte $position")
    NothingToRepeat(position: usize)
    @error("invalid repeat count at byte $position")
    BadRepeat(position: usize)
    @error("unsupported group at byte $position")
    UnsupportedGroup(position: usize)
    @error("invalid named capture at byte $position")
    BadGroupName(position: usize)
    @error("duplicate capture group name at byte $position")
    DuplicateGroupName(position: usize)
    @error("expression too large at byte $position")
    TooLarge(position: usize)
    @error("the regex did not match")
    NoMatch
    @error("missing regex group $name")
    MissingGroup(name: string)
    @error("cannot decode regex group $group as $expected")
    WrongType(group: string, expected: string)
```

Why a pattern failed to compile, or why decoding a match failed.

Compile errors carry the byte position of the problem in the pattern.
`NoMatch`, `MissingGroup` and `WrongType` come from `decode`.

### Examples

```hd
use std.regex.{Regex, RegexError}

error := Regex::new("(a").err().unwrap()
assert_equal(error, RegexError.MissingParen(0))
```

<a id="Replacer"></a>
## `Replacer`

```hd
pub trait Replacer:
    fn replace_append(&mut self, captures: &Captures, output: &mut StringBuilder) -> void
    fn no_expansion(&mut self) -> string?
```

What [`Regex.replace`] and [`Regex.replace_all`] accept as a replacement: a template string
or a function.

A string is a template. `$1` and `${name}` insert a group, and `$$` inserts
a dollar sign. A function of `&Captures` returning a string computes each
replacement, which is how to change the matched text itself.

### Examples

```hd
use std.regex.{Captures, Regex}
use std.text.r

fn doubled(caps: &Captures) -> string:
    n := caps.get(0).unwrap().text.parse::[i32]().unwrap()
    (n * 2).to_string()

re := Regex::new("[0-9]+").unwrap()
assert_equal(re.replace_all("1 and 20", doubled), "2 and 40")
assert_equal(re.replace_all("1 and 20", "<\$0>"), "<1> and <20>")
```

<h3 id="Replacer.replace_append"><code>fn replace_append(&amp;mut self, captures: &amp;Captures, output: &amp;mut StringBuilder) -&gt; void</code></h3>

Appends the replacement for one match to `output`.

Implement it for a stateful replacer; most code passes a string or a function.


<h3 id="Replacer.no_expansion"><code>fn no_expansion(&amp;mut self) -&gt; string?</code></h3>

Returns the replacement when it never refers to a group, so the search can skip capture tracking.


<a id="escape"></a>
## `escape`

```hd
pub fn escape(text: string) -> string
```

Returns `text` with every regex metacharacter backslash-escaped, so it
matches itself literally.

Use it to put user input inside a larger pattern.

### Examples

```hd
use std.regex.{Regex, escape}
use std.text.r

pattern := escape("a.b")
assert_equal(pattern, r"a\.b")
assert(Regex::new(pattern).unwrap().is_match("a.b"))
assert(!Regex::new(pattern).unwrap().is_match("axb"))
```

Reference: [std.regex](https://herringtondarkholme.github.io/hd-lang/std/regex.html)
