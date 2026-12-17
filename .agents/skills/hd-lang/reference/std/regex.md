# Module `std.regex`

Regular expressions in the RE2 subset.

## Structs

- [`Regex`](#Regex): A compiled regular expression: immutable, and every match runs in time linear in the text.
- [`Match`](#Match): One match of a regex in a text.
- [`Captures`](#Captures): The capture groups of one match: group 0 is the whole match.
- [`Matches`](#Matches): A lazy cursor over non-overlapping matches, in source order.
- [`CaptureMatches`](#CaptureMatches): A lazy cursor over capture groups, in source order.
- [`Split`](#Split): A lazy cursor over the pieces between non-overlapping matches.

## Enums

- [`RegexError`](#RegexError): Why a pattern failed to compile, a match was absent, or a group could not be decoded.

## Traits

- [`Replacer`](#Replacer): A template string or a stateful callback that appends a match's replacement.

## Functions

- [`escape`](#escape): Quote text for literal use in a regular expression.

<a id="escape"></a>
## `escape`

```hd
pub fn escape(text: string) -> string
```

Quote text for literal use in a regular expression.
See [std-regex.escape.decl](spec/std/regex.md#r-std-regex.escape.decl).

<a id="Regex"></a>
## `Regex`

```hd
pub struct Regex:
    # private fields omitted
```

A compiled regular expression: immutable, and every match runs in time linear in the text.
See [std-regex.regex.decl-struct](spec/std/regex.md#r-std-regex.regex.decl-struct).

<a id="Regex.new"></a>
### `Regex.new`

```hd
pub fn new(pattern: string) -> Result[Regex, RegexError]
```

Compiles `pattern`, or returns the first error it holds.
See [std-regex.regex.new](spec/std/regex.md#r-std-regex.regex.new).

<a id="Regex.capture_names"></a>
### `Regex.capture_names`

```hd
pub fn capture_names(&self) -> List[string?]
```

Capture names by group index, including the unnamed whole match at zero.
See [std-regex.regex.capture-names](spec/std/regex.md#r-std-regex.regex.capture-names).

<a id="Regex.pattern"></a>
### `Regex.pattern`

```hd
pub fn pattern(&self) -> string
```

The pattern the regex was compiled from.
See [std-regex.regex.pattern](spec/std/regex.md#r-std-regex.regex.pattern).

<a id="Regex.is_match"></a>
### `Regex.is_match`

```hd
pub fn is_match(&self, text: string) -> bool
```

True when the regex matches anywhere in `text`.
See [std-regex.is-match](spec/std/regex.md#r-std-regex.is-match).

<a id="Regex.find"></a>
### `Regex.find`

```hd
pub fn find(&self, text: string) -> Match?
```

The leftmost match in `text`; of several starting there, the first the pattern's alternation order prefers.
See [std-regex.find](spec/std/regex.md#r-std-regex.find).

<a id="Regex.find_at"></a>
### `Regex.find_at`

```hd
pub fn find_at(&self, text: string, start: usize) -> Match?
```

The first match at or after byte `start`, retaining the whole text's context.
See [std-regex.find-at](spec/std/regex.md#r-std-regex.find-at).

<a id="Regex.find_all"></a>
### `Regex.find_all`

```hd
pub fn find_all(&self, text: string) -> Matches
```

Every non-overlapping match in `text`, from left to right.
See [std-regex.find-all.iterator](spec/std/regex.md#r-std-regex.find-all.iterator).

<a id="Regex.captures"></a>
### `Regex.captures`

```hd
pub fn captures(&self, text: string) -> Captures?
```

The capture groups of the leftmost match, or `.None`.
See [std-regex.captures](spec/std/regex.md#r-std-regex.captures).

<a id="Regex.captures_at"></a>
### `Regex.captures_at`

```hd
pub fn captures_at(&self, text: string, start: usize) -> Captures?
```

The first capture groups at or after byte `start`, retaining the whole text's context.
See [std-regex.captures-at](spec/std/regex.md#r-std-regex.captures-at).

<a id="Regex.decode"></a>
### `Regex.decode`

```hd
pub fn decode[T < Deserialize](self, text: string) -> Result[T, RegexError]
```

Decodes the first match as a record through its Deserialize implementation.
See [std-regex.decode.regex](spec/std/regex.md#r-std-regex.decode.regex).

<a id="Regex.captures_all"></a>
### `Regex.captures_all`

```hd
pub fn captures_all(&self, text: string) -> CaptureMatches
```

The capture groups of every non-overlapping match, from left to right.
See [std-regex.captures-all.iterator](spec/std/regex.md#r-std-regex.captures-all.iterator).

<a id="Regex.replace"></a>
### `Regex.replace`

```hd
pub fn replace[R < Replacer](&self, text: string, replacement: R) -> string
```

The text with its leftmost match replaced by a template or capture callback.
See [std-regex.replace.replacer](spec/std/regex.md#r-std-regex.replace.replacer).

<a id="Regex.replace_all"></a>
### `Regex.replace_all`

```hd
pub fn replace_all[R < Replacer](&self, text: string, replacement: R) -> string
```

The text with every non-overlapping match replaced by a template or capture callback.
See [std-regex.replace-all.replacer](spec/std/regex.md#r-std-regex.replace-all.replacer).

<a id="Regex.split"></a>
### `Regex.split`

```hd
pub fn split(&self, text: string) -> Split
```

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

<a id="Captures.len"></a>
### `Captures.len`

```hd
pub fn len(&self) -> usize
```

The number of capture groups, the whole match included.
See [std-regex.captures.len](spec/std/regex.md#r-std-regex.captures.len).

<a id="Captures.get"></a>
### `Captures.get`

```hd
pub fn get(&self, index: usize) -> Match?
```

The match of group `index`, or `.None` when it took no part or is out of range.
See [std-regex.captures.get](spec/std/regex.md#r-std-regex.captures.get).

<a id="Captures.name"></a>
### `Captures.name`

```hd
pub fn name(&self, name: string) -> Match?
```

The match of the group named `name`, or `.None` when there is no such group or it took no part.
See [std-regex.captures.name](spec/std/regex.md#r-std-regex.captures.name).

<a id="Captures.decode"></a>
### `Captures.decode`

```hd
pub fn decode[T < Deserialize](self) -> Result[T, RegexError]
```

Decodes this capture set as a record through its Deserialize implementation.
See [std-regex.decode.captures](spec/std/regex.md#r-std-regex.decode.captures).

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

<a id="Replacer.replace_append"></a>
### `Replacer.replace_append`

```hd
fn replace_append(&mut self, captures: &Captures, output: &mut StringBuilder) -> void
```

Appends the replacement for `captures`; group zero is the whole match.
See [std-regex.replacer.append](spec/std/regex.md#r-std-regex.replacer.append).

<a id="Replacer.no_expansion"></a>
### `Replacer.no_expansion`

```hd
fn no_expansion(&mut self) -> string?
```

A fixed literal replacement that needs no capture groups, or `.None`.
See [std-regex.replacer.no-expansion](spec/std/regex.md#r-std-regex.replacer.no-expansion).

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

Reference: [std.regex](spec/std/regex.md)
