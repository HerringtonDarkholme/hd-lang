# Module `std.regex`

Regular expressions in the RE2 subset.

<a id="Regex"></a>
## `Regex`

```hd
pub struct Regex:
    # private fields omitted
```

A compiled regular expression: immutable, and every match runs in time linear in the text.
See [std-regex.regex.decl-struct](spec/std/regex.md#r-std-regex.regex.decl-struct).

`impl Regex`

<h3 id="Regex.new"><code>pub fn new(pattern: string) -&gt; Result[Regex, RegexError]</code></h3>

Compiles `pattern`, or returns the first error it holds.
See [std-regex.regex.new](spec/std/regex.md#r-std-regex.regex.new).

<h3 id="Regex.capture_names"><code>pub fn capture_names(&amp;self) -&gt; List[string?]</code></h3>

Capture names by group index, including the unnamed whole match at zero.
See [std-regex.regex.capture-names](spec/std/regex.md#r-std-regex.regex.capture-names).

<h3 id="Regex.pattern"><code>pub fn pattern(&amp;self) -&gt; string</code></h3>

The pattern the regex was compiled from.
See [std-regex.regex.pattern](spec/std/regex.md#r-std-regex.regex.pattern).

<h3 id="Regex.is_match"><code>pub fn is_match(&amp;self, text: string) -&gt; bool</code></h3>

True when the regex matches anywhere in `text`.
See [std-regex.is-match](spec/std/regex.md#r-std-regex.is-match).

<h3 id="Regex.find"><code>pub fn find(&amp;self, text: string) -&gt; Match?</code></h3>

The leftmost match in `text`; of several starting there, the first the pattern's alternation order prefers.
See [std-regex.find](spec/std/regex.md#r-std-regex.find).

<h3 id="Regex.find_at"><code>pub fn find_at(&amp;self, text: string, start: usize) -&gt; Match?</code></h3>

The first match at or after byte `start`, retaining the whole text's context.
See [std-regex.find-at](spec/std/regex.md#r-std-regex.find-at).

<h3 id="Regex.find_all"><code>pub fn find_all(&amp;self, text: string) -&gt; Matches</code></h3>

Every non-overlapping match in `text`, from left to right.
See [std-regex.find-all.iterator](spec/std/regex.md#r-std-regex.find-all.iterator).

<h3 id="Regex.captures"><code>pub fn captures(&amp;self, text: string) -&gt; Captures?</code></h3>

The capture groups of the leftmost match, or `.None`.
See [std-regex.captures](spec/std/regex.md#r-std-regex.captures).

<h3 id="Regex.captures_at"><code>pub fn captures_at(&amp;self, text: string, start: usize) -&gt; Captures?</code></h3>

The first capture groups at or after byte `start`, retaining the whole text's context.
See [std-regex.captures-at](spec/std/regex.md#r-std-regex.captures-at).

<h3 id="Regex.decode"><code>pub fn decode[T &lt; Deserialize](self, text: string) -&gt; Result[T, RegexError]</code></h3>

Decodes the first match as a record through its Deserialize implementation.
See [std-regex.decode.regex](spec/std/regex.md#r-std-regex.decode.regex).

<h3 id="Regex.captures_all"><code>pub fn captures_all(&amp;self, text: string) -&gt; CaptureMatches</code></h3>

The capture groups of every non-overlapping match, from left to right.
See [std-regex.captures-all.iterator](spec/std/regex.md#r-std-regex.captures-all.iterator).

<h3 id="Regex.replace"><code>pub fn replace[R &lt; Replacer](&amp;self, text: string, replacement: R) -&gt; string</code></h3>

The text with its leftmost match replaced by a template or capture callback.
See [std-regex.replace.replacer](spec/std/regex.md#r-std-regex.replace.replacer).

<h3 id="Regex.replace_all"><code>pub fn replace_all[R &lt; Replacer](&amp;self, text: string, replacement: R) -&gt; string</code></h3>

The text with every non-overlapping match replaced by a template or capture callback.
See [std-regex.replace-all.replacer](spec/std/regex.md#r-std-regex.replace-all.replacer).

<h3 id="Regex.split"><code>pub fn split(&amp;self, text: string) -&gt; Split</code></h3>

The text's pieces between the matches, in order.
See [std-regex.split.iterator](spec/std/regex.md#r-std-regex.split.iterator).

<a id="Match"></a>
## `Match`

```hd
pub struct Match:
    pub start: usize
    pub end: usize
    pub text: string
```

One match of a regex in a text.
See [std-regex.match.decl-struct](spec/std/regex.md#r-std-regex.match.decl-struct).

<a id="Match.start"></a>
### `Match.start`

```hd
pub start: usize
```

The byte offset where the match starts.
See [std-regex.match.offsets](spec/std/regex.md#r-std-regex.match.offsets).

<a id="Match.end"></a>
### `Match.end`

```hd
pub end: usize
```

The byte offset one past the match's end.
See [std-regex.match.offsets](spec/std/regex.md#r-std-regex.match.offsets).

<a id="Match.text"></a>
### `Match.text`

```hd
pub text: string
```

The matched text.
See [std-regex.match.text](spec/std/regex.md#r-std-regex.match.text).

<a id="Captures"></a>
## `Captures`

```hd
pub struct Captures:
    # private fields omitted
```

The capture groups of one match: group 0 is the whole match.
See [std-regex.captures.decl-struct](spec/std/regex.md#r-std-regex.captures.decl-struct).

`impl Captures`

<h3 id="Captures.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

The number of capture groups, the whole match included.
See [std-regex.captures.len](spec/std/regex.md#r-std-regex.captures.len).

<h3 id="Captures.get"><code>pub fn get(&amp;self, index: usize) -&gt; Match?</code></h3>

The match of group `index`, or `.None` when it took no part or is out of range.
See [std-regex.captures.get](spec/std/regex.md#r-std-regex.captures.get).

<h3 id="Captures.name"><code>pub fn name(&amp;self, name: string) -&gt; Match?</code></h3>

The match of the group named `name`, or `.None` when there is no such group or it took no part.
See [std-regex.captures.name](spec/std/regex.md#r-std-regex.captures.name).

<h3 id="Captures.decode"><code>pub fn decode[T &lt; Deserialize](self) -&gt; Result[T, RegexError]</code></h3>

Decodes this capture set as a record through its Deserialize implementation.
See [std-regex.decode.captures](spec/std/regex.md#r-std-regex.decode.captures).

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
See [std-regex.error.variants-with-decode](spec/std/regex.md#r-std-regex.error.variants-with-decode).

<a id="Replacer"></a>
## `Replacer`

```hd
pub trait Replacer:
    fn replace_append(&mut self, captures: &Captures, output: &mut StringBuilder) -> void
    fn no_expansion(&mut self) -> string?
```

A template string or a stateful callback that appends a match's replacement.
See [std-regex.replacer.decl](spec/std/regex.md#r-std-regex.replacer.decl).

<h3 id="Replacer.replace_append"><code>fn replace_append(&amp;mut self, captures: &amp;Captures, output: &amp;mut StringBuilder) -&gt; void</code></h3>

Appends the replacement for `captures`; group zero is the whole match.
See [std-regex.replacer.append](spec/std/regex.md#r-std-regex.replacer.append).

<h3 id="Replacer.no_expansion"><code>fn no_expansion(&amp;mut self) -&gt; string?</code></h3>

A fixed literal replacement that needs no capture groups, or `.None`.
See [std-regex.replacer.no-expansion](spec/std/regex.md#r-std-regex.replacer.no-expansion).

<a id="escape"></a>
## `escape`

```hd
pub fn escape(text: string) -> string
```

Quote text for literal use in a regular expression.
See [std-regex.escape.decl](spec/std/regex.md#r-std-regex.escape.decl).

Reference: [std.regex](spec/std/regex.md)
