# Module `std.regex`

Regular expressions in the RE2 subset.

<a id="Regex"></a>
## `Regex`

```hd
pub struct Regex:
    # private fields omitted
```

A compiled regular expression: immutable, and every match runs in time linear in the text.

`impl Regex`

<h3 id="Regex.new"><code>pub fn new(pattern: string) -&gt; Result[Regex, RegexError]</code></h3>

Compiles `pattern`, or returns the first error it holds.

<h3 id="Regex.capture_names"><code>pub fn capture_names(&amp;self) -&gt; List[string?]</code></h3>

Capture names by group index, including the unnamed whole match at zero.

<h3 id="Regex.pattern"><code>pub fn pattern(&amp;self) -&gt; string</code></h3>

The pattern the regex was compiled from.

<h3 id="Regex.is_match"><code>pub fn is_match(&amp;self, text: string) -&gt; bool</code></h3>

True when the regex matches anywhere in `text`.

<h3 id="Regex.find"><code>pub fn find(&amp;self, text: string) -&gt; Match?</code></h3>

The leftmost match in `text`; of several starting there, the first the pattern's alternation order prefers.

<h3 id="Regex.find_at"><code>pub fn find_at(&amp;self, text: string, start: usize) -&gt; Match?</code></h3>

The first match at or after byte `start`, retaining the whole text's context.

<h3 id="Regex.find_all"><code>pub fn find_all(&amp;self, text: string) -&gt; Matches</code></h3>

Every non-overlapping match in `text`, from left to right.

<h3 id="Regex.captures"><code>pub fn captures(&amp;self, text: string) -&gt; Captures?</code></h3>

The capture groups of the leftmost match, or `.None`.

<h3 id="Regex.captures_at"><code>pub fn captures_at(&amp;self, text: string, start: usize) -&gt; Captures?</code></h3>

The first capture groups at or after byte `start`, retaining the whole text's context.

<h3 id="Regex.decode"><code>pub fn decode[T &lt; Deserialize](self, text: string) -&gt; Result[T, RegexError]</code></h3>

Decodes the first match as a record through its Deserialize implementation.

<h3 id="Regex.captures_all"><code>pub fn captures_all(&amp;self, text: string) -&gt; CaptureMatches</code></h3>

The capture groups of every non-overlapping match, from left to right.

<h3 id="Regex.replace"><code>pub fn replace[R &lt; Replacer](&amp;self, text: string, replacement: R) -&gt; string</code></h3>

The text with its leftmost match replaced by a template or capture callback.

<h3 id="Regex.replace_all"><code>pub fn replace_all[R &lt; Replacer](&amp;self, text: string, replacement: R) -&gt; string</code></h3>

The text with every non-overlapping match replaced by a template or capture callback.

<h3 id="Regex.split"><code>pub fn split(&amp;self, text: string) -&gt; Split</code></h3>

The text's pieces between the matches, in order.

<a id="Match"></a>
## `Match`

```hd
pub struct Match:
    pub start: usize
    pub end: usize
    pub text: string
```

One match of a regex in a text.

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

The capture groups of one match: group 0 is the whole match.

`impl Captures`

<h3 id="Captures.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

The number of capture groups, the whole match included.

<h3 id="Captures.get"><code>pub fn get(&amp;self, index: usize) -&gt; Match?</code></h3>

The match of group `index`, or `.None` when it took no part or is out of range.

<h3 id="Captures.name"><code>pub fn name(&amp;self, name: string) -&gt; Match?</code></h3>

The match of the group named `name`, or `.None` when there is no such group or it took no part.

<h3 id="Captures.decode"><code>pub fn decode[T &lt; Deserialize](self) -&gt; Result[T, RegexError]</code></h3>

Decodes this capture set as a record through its Deserialize implementation.

<a id="Matches"></a>
## `Matches`

```hd
pub struct Matches:
    # private fields omitted
```

A lazy cursor over non-overlapping matches, in source order.

<a id="CaptureMatches"></a>
## `CaptureMatches`

```hd
pub struct CaptureMatches:
    # private fields omitted
```

A lazy cursor over capture groups, in source order.

<a id="Split"></a>
## `Split`

```hd
pub struct Split:
    # private fields omitted
```

A lazy cursor over the pieces between non-overlapping matches.

<a id="RegexError"></a>
## `RegexError`

```hd
pub enum RegexError:
    MissingParen(position: usize)
    UnmatchedParen(position: usize)
    MissingBracket(position: usize)
    BadEscape(position: usize)
    BadRange(position: usize)
    NothingToRepeat(position: usize)
    BadRepeat(position: usize)
    UnsupportedGroup(position: usize)
    BadGroupName(position: usize)
    DuplicateGroupName(position: usize)
    TooLarge(position: usize)
    NoMatch
    MissingGroup(name: string)
    WrongType(group: string, expected: string)
```

Why a pattern failed to compile, a match was absent, or a group could not be decoded.

<a id="Replacer"></a>
## `Replacer`

```hd
pub trait Replacer:
    fn replace_append(&mut self, captures: &Captures, output: &mut StringBuilder) -> void
    fn no_expansion(&mut self) -> string?
```

A template string or a stateful callback that appends a match's replacement.

<h3 id="Replacer.replace_append"><code>fn replace_append(&amp;mut self, captures: &amp;Captures, output: &amp;mut StringBuilder) -&gt; void</code></h3>

Appends the replacement for `captures`; group zero is the whole match.

<h3 id="Replacer.no_expansion"><code>fn no_expansion(&amp;mut self) -&gt; string?</code></h3>

A fixed literal replacement that needs no capture groups, or `.None`.

<a id="escape"></a>
## `escape`

```hd
pub fn escape(text: string) -> string
```

Quote text for literal use in a regular expression.

Reference: [std.regex](https://herringtondarkholme.github.io/hd-lang/std/regex.html)
