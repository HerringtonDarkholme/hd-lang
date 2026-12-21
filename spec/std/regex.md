# Regex

Status: standard library specification draft.

This chapter defines `std.regex`, which `lib/std` writes in ordinary hd
over the language tier:

- `Regex`, a compiled pattern, and `Regex::new`, which compiles one;
- `escape`, which quotes literal text for a pattern;
- the pattern syntax, a subset of RE2's;
- `is_match`, `find`, and `find_all`, which search a text in linear time;
- `captures` and `captures_all`, which report the text of each group;
- `replace`, `replace_all`, and `split`;
- `Match`, where a match is, `Captures`, the groups of a match, and
  `RegexError`, why a pattern does not compile.

A pattern is ordinary text, so a backslash in it is written `\\` in a
plain string. The prefix `r` of `std.text` keeps backslashes as written
([Raw Text Prefix](text.md#raw-text-prefix)), and `\$` keeps a dollar sign
from starting an interpolation
([`lex.interp.escaped-dollar`](../lang/01-lexical-structure.md#r-lex.interp.escaped-dollar)).

## Compiling A Pattern

```text complete std/regex/pattern-syntax/regex-literals-escapes.hd
use std.regex.{Regex, RegexError}
use std.text.r

fn digits() -> Result[Regex, RegexError]:
    Regex::new(r"\d+")
```

| Rule | Item | Meaning |
| --- | --- | --- |
| r[std-regex.regex.new] `new` | `pub fn new(pattern: string) -> Result[Regex, RegexError]` | the compiled `pattern`, or the first error in it |
| r[std-regex.regex.pattern] `pattern` | `pub fn pattern(&self) -> string` | the pattern as written |

1. r[std-regex.regex.decl-struct] `std.regex` declares the struct `Regex`, a value with private fields, and the methods in this chapter. Code imports it, as in `use std.regex.Regex`.
2. r[std-regex.regex.plain] Every function and method in this chapter is a plain call with the empty requirement row.
3. r[std-regex.regex.immutable] A `Regex` never changes after `new`, and searching with it leaves it unchanged.
4. r[std-regex.regex.debug] `Regex` implements `Debug`, which shows the pattern.

> **Note.** Write a pattern as a raw string, `r"..."`. Then `\d` needs no
> second backslash, and a `$` before `"`, `)`, or `|` stays text
> ([`lex.interp.dollar-text`](../lang/01-lexical-structure.md#r-lex.interp.dollar-text)).
> A `$` before a letter or `{` still starts an interpolation, in a raw
> string too.

```text complete std/regex/pattern-syntax/regex-anchors-groups.hd
use std.regex.Regex
use std.text.r

fn whole_number(line: string) -> bool:
    match Regex::new(r"^\d+$"):
        .Ok(pattern) => pattern.is_match(line)
        .Err(_) => false
```

## Quoting Literal Text

`escape` quotes text so its punctuation has no pattern meaning.

```text complete std/regex/quoting-literal-text/regex-escape.hd
use std.regex.{Regex, RegexError, escape}

fn literal_pattern(text: string) -> Result[Regex, RegexError]:
    Regex::new("^" + escape(text) + "$")
```

1. r[std-regex.escape.decl] `std.regex` declares `pub fn escape(text: string) -> string`.
2. r[std-regex.escape.meta] `escape` prefixes a backslash to each occurrence of a character in this table.

| Quoted characters |
| --- |
| `\` `.` `+` `*` `?` `(` `)` `\|` `[` `]` `{` `}` `^` `$` `#` `&` `-` `~` |

3. r[std-regex.escape.other] Every other Unicode scalar value is unchanged, in its original order.
4. r[std-regex.escape.empty] Escaping the empty string returns the empty string.
5. r[std-regex.escape.literal] With default flags, `Regex::new("^" + escape(text) + "$")`, when successful, matches exactly `text`.
6. r[std-regex.escape.cost] Escaping takes linear time in the input length and storage proportional to its output length.

> **Why.** This is Rust's fixed quoting set, including punctuation that
> has meaning inside character classes. Quoting does not change matching
> flags or bypass the pattern-size rule.

## Pattern Syntax

A pattern is read as a sequence of characters, each a Unicode scalar
value. The forms below are the whole syntax.

### Literals And Escapes

| Rule | Form | Matches |
| --- | --- | --- |
| r[std-regex.syntax.literal] Literal | a character with no meaning below | that character |
| r[std-regex.syntax.dot.flags] Any character | `.` | any one character except `\n`, or every character while `s` is set |
| r[std-regex.syntax.escape.meta] Escaped punctuation | `\` and an ASCII punctuation character, as in `\.` or `\\` | that character |
| r[std-regex.syntax.escape.controls] Control escape | `\a`, `\f`, `\t`, `\n`, `\r`, `\v` | U+0007, U+000C, U+0009, U+000A, U+000D, U+000B respectively |
| r[std-regex.syntax.escape.digit] Digit | `\d`; `\D` | an ASCII digit `0` to `9`; any other character |
| r[std-regex.syntax.escape.word] Word | `\w`; `\W` | an ASCII letter, digit, or `_`; any other character |
| r[std-regex.syntax.escape.space-ascii] Space | `\s`; `\S` | an ASCII tab, line feed, form feed, carriage return, or space; any other character |
| r[std-regex.syntax.escape.hex] Hexadecimal scalar | `\xHH` or `\x{H...}` | the Unicode scalar with that hexadecimal value |
| r[std-regex.syntax.escape.property] Unicode property | `\pL`, `\pN`, `\p{L}`, `\p{Lu}`, `\p{Greek}` | a character in that general category or script |
| r[std-regex.syntax.escape.property-negated] Negated property | `\P` instead of `\p`, or `^` first inside its braces | a character outside the property; using both negations cancels them |

1. r[std-regex.syntax.punctuation] The ASCII punctuation characters are those from `!` to `/`, from `:` to `@`, from `[` to `` ` ``, and from `{` to `~`.
2. r[std-regex.syntax.escape.rejected] Any other escape, such as `\q`, `\u0041`, `\0`, or `\1`, or a `\` that ends the pattern, is an error. Error: `BadEscape`.
3. r[std-regex.syntax.escape.hex-valid] Hex escapes require two digits without braces or at least one within; non-scalar values produce `BadEscape` at the backslash.
4. r[std-regex.syntax.escape.properties] Property names include Unicode 17.0.0 general categories, their one-letter unions and script names listed explicitly in its Scripts.txt. `Any` matches every scalar. Missing or unknown names give `BadEscape` at the backslash.
5. r[std-regex.syntax.brace-literal] A `{` that does not begin a counted repetition, as in `a{` or `a{x}`, is a literal. So are `}` and `]` outside a class.

```text complete std/regex/pattern-syntax/regex-literals-escapes.hd
use std.regex.{Regex, Match}
use std.text.r

fn found(pattern: string, text: string) -> string?:
    match Regex::new(pattern):
        .Ok(compiled) => compiled.find(text).map(fn(m: Match) -> string: m.text)
        .Err(_) => .None

fn demo() -> List[string]:
    [found(r"a\.b", "axb a.b").unwrap_or(""),
     found(r"a\tb", "a\tb").unwrap_or(""),
     found(r"\d+", "abc42").unwrap_or("")]
    # ["a.b", "a<TAB>b", "42"]
```

### Classes

| Rule | Form | Matches |
| --- | --- | --- |
| r[std-regex.syntax.class] Class | `[` items `]` | a character that some item matches |
| r[std-regex.syntax.class.negated] Negated class | `[^` items `]` | a character that no item matches, `\n` included |

1. r[std-regex.syntax.class.items-with-properties] An item is a character, a range `a-z` of two characters, or one of `\d`, `\D`, `\w`, `\W`, `\s`, `\S`, and the Unicode property escapes.
2. r[std-regex.syntax.class.char] An item's character is any character but `\`, or an escape of [Literals And Escapes](#literals-and-escapes) that stands for one character.
3. r[std-regex.syntax.class.range] A range `a-z` matches every character from `a` to `z`, compared by scalar value.
4. r[std-regex.syntax.class.close-first] A `]` right after `[` or `[^` is an item, not the end, so `[]a]` matches `]` or `a`.
5. r[std-regex.syntax.class.dash] A `-` first, last, or right after a range is an item, as in `[-a]` or `[a-]`.
6. r[std-regex.syntax.class.unclosed] A class with no closing `]` is an error, at its `[`. Error: `MissingBracket`.
7. r[std-regex.syntax.class.noncharacter-endpoints] A range whose end is below its start is an error, at the range's first character. So is one whose start or end is a class escape rather than one character, at the same place. Error: `BadRange`.

```text complete std/regex/pattern-syntax/regex-anchors-groups.hd
use std.regex.Regex
use std.text.r

fn hex_digit(text: string) -> bool:
    match Regex::new(r"^[0-9a-f]$"):
        .Ok(pattern) => pattern.is_match(text)
        .Err(_) => false

fn demo() -> List[bool]:
    [hex_digit("f"), hex_digit("G")]   # [true, false]
```

### Anchors, Groups, And Alternation

```hd complete
use std.regex.Regex

fn is_answer(text: string) -> bool:
    Regex::new("^(yes|no)$").unwrap().is_match(text)
```

| Rule | Form | Matches |
| --- | --- | --- |
| r[std-regex.syntax.begin-context] Begin | `^` | the empty text at the start of the searched text, or just after `\n` while `m` is set |
| r[std-regex.syntax.end-context] End | `$` | the empty text at the end of the searched text, or just before `\n` while `m` is set |
| r[std-regex.syntax.group] Group | `(` pattern `)` | what the inner pattern matches |
| r[std-regex.syntax.group.plain] Plain group | `(?:` pattern `)` | what the inner pattern matches |
| r[std-regex.syntax.group.named] Named group | `(?P<name>` pattern `)` or `(?<name>` pattern `)` | what the inner pattern matches |
| r[std-regex.syntax.alternation] Alternation | pattern `\|` pattern | what either side matches |
| r[std-regex.syntax.empty] Empty | nothing, as in `()`, `a\|`, or the pattern `""` | the empty text |

1. r[std-regex.syntax.anchor.modes] Without `m`, `^` and `$` see only the ends of the whole text; `\A` and `\z` always see only its start and end, respectively.
2. r[std-regex.syntax.group.capture-numbering] A `( )` group and a named group are capture groups, numbered from 1 in the order of their `(`. A `(?: )` group, an inline flag setting, and a scoped flag group have no number.
3. r[std-regex.syntax.group.name] A group's name is an ASCII letter or `_`, then any number of ASCII letters, digits, and `_`.
4. r[std-regex.syntax.group.bad-name] A named group whose name breaks that rule, or that has no `>` after `<`, is an error, at the `(`. Error: `BadGroupName`.
5. r[std-regex.syntax.group.duplicate-name] A name that an earlier group already has is an error, at the later group's `(`. Error: `DuplicateGroupName`.
6. r[std-regex.syntax.group.invalid-prefix] `(?` followed by neither a group form nor valid flags is `UnsupportedGroup` at the `(`; this includes lookaround. Error: `UnsupportedGroup`.
7. r[std-regex.syntax.group.unclosed] A `(` with no matching `)` is an error, at the `(`. Error: `MissingParen`.
8. r[std-regex.syntax.group.unopened] A closing `)` without an opening `(` is an error at the closing parenthesis. Error: `UnmatchedParen`.
9. r[std-regex.syntax.precedence] Repetition binds tighter than concatenation, and concatenation binds tighter than `|`. So `ab|cd*` is `(?:ab)|(?:c(?:d*))`.

10. r[std-regex.syntax.word-boundary] `\b` matches between an ASCII word character and a non-word character; missing neighbors are non-word, and `\B` matches exactly where `\b` does not.

### Inline Flags

1. r[std-regex.flags.forms] `(?flags)` sets flags for the rest of its enclosing group, and `(?flags:pattern)` applies them only inside that noncapturing group.
2. r[std-regex.flags.clear] Flags before `-` are set and flags after it are cleared; at least one flag is required, including after any `-`.
3. r[std-regex.flags.kinds] Flag `i` enables Unicode simple case folding. Flag `s` lets dot match line feeds. Flag `m` enables line anchors, and `U` swaps greedy and lazy repetition.
4. r[std-regex.flags.scope] Entering a group inherits its outer flags, and leaving it restores them; a setting also affects later alternatives of that group.
5. r[std-regex.flags.fold] With `i`, a literal or positive class item matches all its Unicode simple-fold equivalents, before applying any item or outer-class negation.
6. r[std-regex.flags.quantifier] A flag setting contributes no item and leaves the preceding item repeatable; with no preceding item, a quantifier is `NothingToRepeat`.

> **Why.** These are RE2 and Go's inline forms, so a caller can prepend
> its flag string without a second constructor. Folding adds no
> backreference, lookaround, or locale-dependent comparison.

```text complete std/regex/pattern-syntax/regex-anchors-groups.hd
use std.regex.Regex
use std.text.r

fn yes_or_no(line: string) -> bool:
    match Regex::new(r"^(yes|no)$"):
        .Ok(pattern) => pattern.is_match(line)
        .Err(_) => false

fn demo() -> List[bool]:
    [yes_or_no("yes"), yes_or_no("yesno"), yes_or_no("maybe")]
    # [true, false, false]
```

### Repetition

A quantifier follows the item it repeats: a character, `.`, an escape, a
class, an anchor, or a group.

| Rule | Quantifier | Repeats the item | Lazy form |
| --- | --- | --- | --- |
| r[std-regex.repeat.star] Star | `*` | zero or more times | `*?` |
| r[std-regex.repeat.plus] Plus | `+` | one or more times | `+?` |
| r[std-regex.repeat.optional] Optional | `?` | zero times or once | `??` |
| r[std-regex.repeat.exact] Exact | `{m}` | `m` times | `{m}?` |
| r[std-regex.repeat.at-least] At least | `{m,}` | `m` or more times | `{m,}?` |
| r[std-regex.repeat.between] Between | `{m,n}` | from `m` to `n` times | `{m,n}?` |

1. r[std-regex.repeat.counts] `m` and `n` are runs of ASCII digits.
2. r[std-regex.repeat.greediness-flags] A quantifier prefers more repetitions and its lazy form prefers fewer; while `U` is set, those preferences are swapped. The preference picks among matches that start at one position; see [Searching](#searching).
3. r[std-regex.repeat.bad-count] A count above 1000, or an `n` below `m`, is an error, at the `{`. Error: `BadRepeat`.
4. r[std-regex.repeat.nothing] A quantifier with no item before it is an error, at the quantifier. That covers one at the start of the pattern or a group, and one after `|`. It also covers one right after another quantifier, as in `a**` or `a{2}{3}`. Error: `NothingToRepeat`.

```text complete std/regex/pattern-syntax/regex-repetition.hd
use std.regex.{Regex, Match}
use std.text.r

fn year(line: string) -> string?:
    match Regex::new(r"(?:19|20)\d{2}"):
        .Ok(pattern) => pattern.find(line).map(fn(found: Match) -> string: found.text)
        .Err(_) => .None
```

> **Why.** This is the syntax that RE2 and Go's `regexp` share, without
> backreferences and lookaround. Inline flags, Unicode properties and
> ASCII word boundaries keep the same linear-time matching model.

## Searching

| Rule | Method | Result |
| --- | --- | --- |
| r[std-regex.is-match] `is_match` | `pub fn is_match(&self, text: string) -> bool` | whether some part of `text` matches |
| r[std-regex.find] `find` | `pub fn find(&self, text: string) -> Match?` | the first match in `text`, or `.None` |

1. r[std-regex.find.chars] A search steps through `text` one character, a Unicode scalar value, at a time. A match starts and ends at character boundaries.
2. r[std-regex.find.leftmost] `find` returns a match that starts at the smallest offset where any match starts.
3. r[std-regex.find.leftmost-first] Among the matches that start there, it returns the one the pattern prefers. That is the left side of `|` before the right, and each quantifier's preferred count, earlier choices first.
4. r[std-regex.find.empty] A match may be empty. So `x*` finds the empty match at offset 0 of `"abc"`.
5. r[std-regex.is-match.find] `is_match(text)` is `find(text).is_some()`.

```text complete std/regex/searching/regex-leftmost-first.hd
use std.regex.{Regex, Match}

fn first() -> string?:
    match Regex::new("a|ab"):
        .Ok(pattern) => pattern.find("ab").map(fn(found: Match) -> string: found.text)  # "a"
        .Err(_) => .None
```

> **Why.** Leftmost-first is what RE2, Go, Rust, Perl, and JavaScript
> return, so a pattern copied from one of them finds the same text. POSIX
> leftmost-longest would return `"ab"` here.

### Matches

```text type-fragment
pub struct Match:
    pub start: usize
    pub end: usize
    pub text: string
```

1. r[std-regex.match.decl-struct] `std.regex` declares the struct `Match` with the public fields above.
2. r[std-regex.match.offsets] `start` and `end` are byte offsets into the searched text, with `start <= end`, as `string.slice` takes them.
3. r[std-regex.match.text] `text` is `text.slice(start, end)` of the searched text.
> **Note.** Offsets stay in bytes. To report the codepoint offset of a
> match, count `text.slice(0, found.start).chars()` rather than dividing
> the byte offset by a fixed width.

4. r[std-regex.match.traits] `Match` implements `Eq` and `Debug`.
5. r[std-regex.match.value] A `Match` is a value: copying it copies its fields, so a change to one copy leaves the other as it was.

```text complete std/regex/pattern-syntax/re2-flags-escapes-and-unicode.hd
use std.regex.Regex

fn codepoint_offset(text: string) -> usize?:
    found := Regex::new("é").expect("compiles").find(text)?
    .Some(text.slice(0, found.start).chars().count())
```

### Searching From An Offset

```hd complete
use std.regex.Regex

fn has_second_match() -> bool:
    Regex::new("a").unwrap().find_at("aba", 1).is_some()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-regex.find-at] `find_at` | `pub fn find_at(&self, text: string, start: usize) -> Match?` | the first match starting at or after byte `start`, or `.None` |
| r[std-regex.captures-at] `captures_at` | `pub fn captures_at(&self, text: string, start: usize) -> Captures?` | the groups of the match `find_at` returns, or `.None` |

1. r[std-regex.offset.context] Offset searches retain the whole text, so anchors and word boundaries see the context before `start`.
2. r[std-regex.offset.bytes] `start` is a byte offset; a start within a Unicode scalar skips to the next scalar boundary.
3. r[std-regex.offset.bounds] A `start` greater than `text.len()` panics. Panic: `index-out-of-bounds`.
4. r[std-regex.offset.end] A start equal to `text.len()` permits only a match that starts at the end of the text.
5. r[std-regex.offset.zero] `find_at(text, 0)` and `captures_at(text, 0)` are equivalent to `find(text)` and `captures(text)`.

> **Why.** Rust's offset searches retain context instead of slicing the
> haystack. A word boundary before `chew` in `eschew` stays absent even
> when the search starts at byte 2.

### All Matches

| Rule | Method | Result |
| --- | --- | --- |
| r[std-regex.find-all.iterator] `find_all` | `pub fn find_all(&self, text: string) -> Matches` | every match in `text`, left to right, none overlapping |

1. r[std-regex.find-all.next] `find_all` runs a series of searches. The first starts at offset 0, and each finds the match `find` would, among those that start at or after its offset.
2. r[std-regex.find-all.empty] After a match that is not empty, the next search starts at its end. After an empty match, it starts one character later, and none follows an empty match at the end of the text.
3. r[std-regex.find-all.drop] An empty match that starts where the previous match ended is dropped.
4. r[std-regex.find-all.anchor-context] Anchors and word boundaries keep their original-text context across searches; advancing the search offset creates no text boundary.

5. r[std-regex.matches.type] `std.regex.Matches` implements `Iterator[Match]`, yielding non-overlapping matches in source order.
6. r[std-regex.search.lazy] `find_all`, `captures_all`, and `split` return cursors without searching; their `next` calls perform the searches they need.
7. r[std-regex.search.unread] Advancing one of these cursors builds no later result, and retains no list of earlier results.
8. r[std-regex.search.independent] Each cursor keeps independent progress, including when another cursor or search uses the same `Regex`.
9. r[std-regex.search.exhausted] After returning `.None`, these cursors return `.None` on every later `next` call.

A caller collects explicitly when it needs a list, as in
`re.find_all(text).collect::[List[Match]]()`.

```text complete std/regex/searching/regex-find-all.hd
use std.regex.Regex

fn spots() -> List[usize]:
    let mut starts: List[usize] = []
    for found in Regex::new("a*").expect("compiles").find_all("baaac"):
        starts.push(found.start)
    starts  # [0, 1, 5]
```

> **Why.** Stepping one character past an empty match keeps the loop
> finite, and dropping an empty match right after another match follows Go
> and Rust. So `a*` finds `""`, `"aaa"`, and `""` in `"baaac"`, not a
> second `""` at offset 4.

### Time Bound

1. r[std-regex.time.linear] A search takes time in O(m × n). Here n is the length of the text, and m is the size of the pattern with each counted repetition written out. No pattern makes it slower: there is no backtracking.
2. r[std-regex.time.memory] A search uses memory in O(m + n).
3. r[std-regex.time.linear.groups] A search that also reports groups, as `captures` and the replacements do, takes time in O(m × g × n). Here g is the number of groups plus one.
4. r[std-regex.time.memory.groups] Such a search uses memory in O(m × g + n).
5. r[std-regex.time.all] `find_all`, `captures_all`, `replace_all`, and `split` run at most 2k + 1 searches for k matches.
6. r[std-regex.time.no-backrefs] So the syntax has no backreference and no lookaround, which no linear-time matcher supports.
7. r[std-regex.time.size] The **written-out size** of a pattern is given by the table below, where s is the size of the repeated item.
8. r[std-regex.error.too-large] A pattern whose written-out size is above 10,000 is an error, at offset 0. Error: `TooLarge`.

| Form | Written-out size |
| --- | --- |
| a character, `.`, an escape, a class, or an anchor | 1 |
| the empty pattern or a flag setting without a body | 0 |
| a group, including a scoped flag group | the size of its inner pattern |
| a concatenation | the sum of its parts |
| an alternation of k branches | the sum of the branches, plus 2 × (k − 1) |
| `e*`, `e{0,}`, and their lazy forms | s + 2 |
| `e+`, and `e{m,}` with m at least 1, and their lazy forms | m × s + 1, with m = 1 for `e+` |
| `e?`, `e{m}`, `e{m,n}`, and their lazy forms | m × s + (n − m) × (s + 1), with m = 0 and n = 1 for `e?`, and n = m for `e{m}` |

```text complete std/regex/searching/regex-linear-time.hd
use std.regex.Regex

fn quick(text: string) -> bool:
    match Regex::new("(a*)*b"):
        .Ok(pattern) => pattern.is_match(text)  # linear, even on a long run of "a"
        .Err(_) => false
```

> **Note.** `lib/std` compiles a pattern to a Pike VM. The VM runs every
> thread in step over the text and keeps at most one thread for each
> instruction, in priority order. Each thread carries the positions of the
> groups it has passed. The written-out size is the number of instructions
> that VM runs, without the final one and the two that mark each group's
> ends.

> **Why.** A script runs patterns on input it does not control. RE2's
> guarantee keeps a pattern like `(a*)*b`, which takes exponential time in
> a backtracking engine, linear. A search may read on past its match to
> the end of the text. So `find_all` can take O(m × n²), as Rust documents
> for its iterators.

## Captures

| Rule | Method | Result |
| --- | --- | --- |
| r[std-regex.captures] `captures` | `pub fn captures(&self, text: string) -> Captures?` | the groups of the match `find` returns, or `.None` |
| r[std-regex.regex.capture-names] `capture_names` | `pub fn capture_names(&self) -> List[string?]` | one entry per group index, with `.None` for group 0 and unnamed groups, even when a group does not participate |
| r[std-regex.captures-all.iterator] `captures_all` | `pub fn captures_all(&self, text: string) -> CaptureMatches` | the groups of each match `find_all` returns, in order |

1. r[std-regex.capture-matches.type] `std.regex.CaptureMatches` implements `Iterator[Captures]` with the same match order and empty-match stepping as `Matches`.
2. r[std-regex.capture-matches.snapshot] Each yielded `Captures` remains unchanged when its cursor advances or is dropped.

`Captures` has these methods:

| Rule | Method | Result |
| --- | --- | --- |
| r[std-regex.captures.len] `len` | `pub fn len(&self) -> usize` | the number of capture groups in the pattern, plus one |
| r[std-regex.captures.get] `get` | `pub fn get(&self, index: usize) -> Match?` | group `index`, where 0 is the whole match |
| r[std-regex.captures.name] `name` | `pub fn name(&self, name: string) -> Match?` | the group named `name` |

1. r[std-regex.captures.decl-struct] `std.regex` declares the struct `Captures`, a value with private fields.
2. r[std-regex.captures.whole] `get(0)` is the whole match, the one `find` or `find_all` returns.
3. r[std-regex.captures.absent] `get(index)` is `.None` when group `index` took no part in the match, or when `index` is not below `len()`.
4. r[std-regex.captures.name.absent] `name(name)` is `get` of the group with that name, or `.None` when no group has it.
5. r[std-regex.captures.path] A group's positions are those along the path the match takes, chosen by the preferences of [`std-regex.find.leftmost-first`](#r-std-regex.find.leftmost-first).
6. r[std-regex.captures.last] A group that the path passes more than once reports its last pass. So `(a|b)+` on `"ab"` gives group 1 the text `"b"`.
7. r[std-regex.captures.empty-loop] An optional iteration of `*`, `+`, or `{m,}` that would match the empty text is not taken. So `(a*)*` on `"b"` leaves group 1 out, and `(a*)+` does not.

```text complete std/regex/captures/regex-named-groups.hd
use std.regex.Regex
use std.text.r

fn year_and_month(line: string) -> (string, string)?:
    date := Regex::new(r"(?<year>\d{4})-(\d{2})").expect("compiles")
    found := date.captures(line)?
    .Some((found.name("year")?.text, found.get(2)?.text))  # "2026-10" gives ("2026", "10")
```

> **Why.** Group numbers are what RE2, Go, and Rust report. So are
> `.None` for a group that took no part, and the
> last pass of a repeated group. Both
> spellings of a named group are accepted, as RE2, Go 1.22, and Rust
> accept them. `(?P<name>)` is Python's spelling, and `(?<name>)` is
> JavaScript's, Java's, and .NET's.

## Typed Decoding

Typed decoding builds a record from the named groups of one match through
its `Deserialize` implementation. `pattern.decode::[Hit](line)` combines
`captures` with `Captures.decode::[Hit]()`.

```hd complete
use std.encoding.Deserialize
use std.regex.Regex

@derive(Deserialize)
struct Hit:
    year: u32

fn read_year(line: string) -> u32:
    pattern := Regex::new("(?P<year>[0-9]{4})").unwrap()
    pattern.decode::[Hit](line).unwrap().year
```

1. r[std-regex.decode.regex] `Regex` declares `pub fn decode[T < Deserialize](self, text: string) -> Result[T, RegexError]`.
2. r[std-regex.decode.captures] `Captures` declares `pub fn decode[T < Deserialize](self) -> Result[T, RegexError]`.
3. r[std-regex.decode.search] `Regex.decode` runs `captures` once, then decodes that capture set.
4. r[std-regex.decode.no-match] When no match exists, `Regex.decode` returns `.Err(RegexError.NoMatch)`.
5. r[std-regex.decode.reuse] `Captures.decode` decodes its existing groups without another search.
6. r[std-regex.decode.root] The decoded root must be a record; other roots return `WrongType` with group `"0"`.
7. r[std-regex.decode.unskipped-members-wire-name] Each unskipped record member reads the capture group with its serde wire name, including a `Rename` fact.
8. r[std-regex.decode.missing-name] A member without a named group returns `.Err(RegexError.MissingGroup(name))`.
9. r[std-regex.decode.optional] A `T?` member is `.None` when its named group took no part in the match.
10. r[std-regex.decode.required] A required member whose named group took no part returns `.Err(RegexError.MissingGroup(name))`.
11. r[std-regex.decode.string] A `string` member is a slice of its group's matched text.
12. r[std-regex.decode.scalars] Integer, float, `bool`, and `char` members parse the group text, then apply the type's `Deserialize` checks.
13. r[std-regex.decode.f32] An `f32` member must be finite and within the `f32` range, as its `Deserialize` implementation requires.
14. r[std-regex.decode.variant] A group naming a payload-free variant decodes that variant, including a unit variant of a mixed enum.
15. r[std-regex.decode.payload] A selected variant with payload members returns `WrongType` for that group.
16. r[std-regex.decode.other] A list, map, or nested record member returns `WrongType` for that group.
17. r[std-regex.decode.wrong-type] A refused conversion returns `.Err(RegexError.WrongType(group, expected))`, with the group name and the expected form.
18. r[std-regex.decode.no-match.text] The `Display` text of `NoMatch` is `the regex did not match`.
19. r[std-regex.decode.missing-group.text] The `Display` text of `MissingGroup(name)` is `missing regex group NAME`, with `name` for `NAME`.
20. r[std-regex.decode.wrong-type.text] The `Display` text of `WrongType(group, expected)` is `cannot decode regex group GROUP as EXPECTED`, substituting the two payloads.

> **Why.** A type opts into `Deserialize` once; a format supplies its
> reader. A caller can skip `NoMatch` lines while keeping malformed
> captured values visible as errors.

## Replacing And Splitting

| Rule | Method | Result |
| --- | --- | --- |
| r[std-regex.replace.replacer] `replace` | `pub fn replace[R < Replacer](&self, text: string, replacement: R) -> string` | `text` with the match `find` returns replaced |
| r[std-regex.replace-all.replacer] `replace_all` | `pub fn replace_all[R < Replacer](&self, text: string, replacement: R) -> string` | `text` with each match `find_all` returns replaced |
| r[std-regex.split.iterator] `split` | `pub fn split(&self, text: string) -> Split` | the pieces of `text` around each match `find_all` returns |

1. r[std-regex.split.type] `std.regex.Split` implements `Iterator[string]`, yielding the pieces in order as their separating matches are found.

1. r[std-regex.replace.none] With no match, `replace` and `replace_all` return `text` unchanged.
2. r[std-regex.replace.expand] For a string replacer, each reference in the table below is replaced by the text it names in that match's groups.
3. r[std-regex.replace.once] A string replacement is read once, from left to right, for each match. A group's text is never read for references.

| Rule | Reference | Replaced by |
| --- | --- | --- |
| r[std-regex.replace.syntax.dollar] Dollar | `$$` | one `$` |
| r[std-regex.replace.syntax.number] Number | `$` and ASCII digits, as in `$1` | the text of the group with that number |
| r[std-regex.replace.syntax.braced] Braced number | `${` ASCII digits `}`, as in `${1}` | the text of the group with that number |
| r[std-regex.replace.syntax.name] Name | `${` name `}`, as in `${year}` | the text of the group with that name |

4. r[std-regex.replace.longest] A number takes every digit that follows the `$`, so `$12` is group 12. Write `${1}2` for group 1 then `2`.
5. r[std-regex.replace.absent] A reference to a group that took no part, or that the pattern does not have, is replaced by the empty text.
6. r[std-regex.replace.literal] A `$` that begins no reference in the table is itself. So `$x`, `${}`, an unclosed `${1`, and a final `$` stay as written.
7. r[std-regex.split.pieces] With k matches, `split` returns k + 1 pieces. They are the text before the first match, the text between each pair of matches, and the text after the last.
8. r[std-regex.split.ends] So a match at the start of `text` gives a first piece `""`, and one at its end a last piece `""`. Splitting `""` with no match yields one empty string.

```text complete std/regex/replacing-and-splitting/regex-replace.hd
use std.regex.Regex
use std.text.r

fn iso(dates: string) -> string:
    us := Regex::new(r"(?<month>\d\d)/(?<day>\d\d)/(\d{4})").expect("compiles")
    us.replace_all(dates, "$3-\${month}-\${day}")  # "12/31/2025" gives "2025-12-31"
```

```text complete std/regex/replacing-and-splitting/regex-split.hd
use std.regex.Regex
use std.text.r

fn fields(line: string) -> List[string]:
    Regex::new(r"\s*,\s*").expect("compiles").split(line).collect()  # ",a , b" gives ["", "a", "b"]
```

> **Note.** In a string literal used as a template, `$` follows
> [Interpolation](../lang/01-lexical-structure.md#interpolation). `$1` and
> `$$` are text as written, by
> [`lex.interp.dollar-text`](../lang/01-lexical-structure.md#r-lex.interp.dollar-text).
> A braced reference needs `\$`, as in `"\${month}"`, or the string
> interpolates `month`. A raw string does not help: `r"\${month}"` keeps the
> backslash.

> **Why.** `$1`, `${name}`, and `$$` are the replacement syntax of Go and
> Rust. A bare `$name` is left out, since an hd string would interpolate
> it. So `$1a` is group 1 then `a`, where Go and Rust read a group named
> `1a`.

### Replacers

1. r[std-regex.replacer.decl] `std.regex` exports `pub trait Replacer`, which describes how a match is replaced.

| Rule | Method | Meaning |
| --- | --- | --- |
| r[std-regex.replacer.append] `replace_append` | `fn replace_append(&mut self, captures: &Captures, output: &mut StringBuilder) -> void` | append the current match's replacement to `output` |
| r[std-regex.replacer.no-expansion] `no_expansion` | `fn no_expansion(&mut self) -> string?` | optionally supply one fixed literal replacement |

2. r[std-regex.replacer.default] The default `no_expansion` returns `.None`.
3. r[std-regex.replacer.literal] If `no_expansion` returns `.Some(text)`, the operation uses that literal text for every match without calling `replace_append` or expanding references.
4. r[std-regex.replacer.literal.once] A replacement operation calls `no_expansion` at most once.
5. r[std-regex.replacer.string] `string`, `&string` and `&mut string` implement `Replacer` with the template expansion above.
6. r[std-regex.replacer.string.literal] Their `no_expansion` returns `.Some` of the string when it contains no `$`, and `.None` otherwise.
7. r[std-regex.replacer.callable] `impl[F < FnMut(&Captures) -> string] Replacer for F` appends the string returned by `(*self)(captures)`.
8. r[std-regex.replacer.callback.once] Each match being replaced invokes a callable replacer exactly once, in source order.
9. r[std-regex.replacer.callback.none] With no match, a callable replacer is not invoked.
10. r[std-regex.replacer.callback.groups] The callback receives that match's [Captures](#captures), with group zero holding the whole match.
11. r[std-regex.replacer.callback.literal] The callback's returned string is appended literally, without template expansion.
12. r[std-regex.replacer.callback.empty] Callback replacement follows the empty-match stepping of [All Matches](#all-matches).
13. r[std-regex.replacer.callback.state] The same replacement value is used for every match in an operation, so its mutable state carries between calls.

```text complete std/regex/replacing-and-splitting/regex-replacer-callbacks.hd
use std.regex.{Regex, Replacer}

fn rewrite[R < Replacer](text: string, replacement: R) -> string:
    Regex.new("[a-z]+").expect("pattern").replace_all(text, replacement)

fn numbered(text: string) -> string:
    let mut names: Map[string, string] = {}
    rewrite(text, fn(c):
        word := c.get(0).expect("whole match").text
        match names.get(&word).copied():
            .Some(known) => known
            .None =>
                name := "v${names.len() + 1}"
                names[word] = name
                name
    )
```

> **Note.** The callable [sealed blanket](../lang/09-traits.md#r-trait.target.sealed-blanket.closure) infers `c` as `&Captures`. A mutable capture uses the language's ordinary shared capture cell.

> **Why.** Rust's [`Replacer` protocol](https://docs.rs/regex/latest/regex/trait.Replacer.html) supports templates and stateful callbacks.
> Literal replacements can skip capture groups.
> hd uses its value string and `StringBuilder` in that protocol.

## Pattern Errors

```text type-fragment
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

| Rule | Variant | When | `Display` text |
| --- | --- | --- | --- |
| r[std-regex.error.kind.missing-paren] Missing paren | `MissingParen` | [`std-regex.syntax.group.unclosed`](#r-std-regex.syntax.group.unclosed) | `missing closing )` |
| r[std-regex.error.kind.unmatched-paren] Unmatched paren | `UnmatchedParen` | [`std-regex.syntax.group.unopened`](#r-std-regex.syntax.group.unopened) | `unexpected )` |
| r[std-regex.error.kind.missing-bracket] Missing bracket | `MissingBracket` | [`std-regex.syntax.class.unclosed`](#r-std-regex.syntax.class.unclosed) | `missing closing ]` |
| r[std-regex.error.kind.bad-escape] Bad escape | `BadEscape` | [`std-regex.syntax.escape.rejected`](#r-std-regex.syntax.escape.rejected) | `invalid escape` |
| r[std-regex.error.kind.bad-range] Bad range | `BadRange` | [`std-regex.syntax.class.noncharacter-endpoints`](#r-std-regex.syntax.class.noncharacter-endpoints) | `invalid character class range` |
| r[std-regex.error.kind.nothing-to-repeat] Nothing to repeat | `NothingToRepeat` | [`std-regex.repeat.nothing`](#r-std-regex.repeat.nothing) | `missing argument to repetition operator` |
| r[std-regex.error.kind.bad-repeat] Bad repeat | `BadRepeat` | [`std-regex.repeat.bad-count`](#r-std-regex.repeat.bad-count) | `invalid repeat count` |
| r[std-regex.error.kind.unsupported-group] Unsupported group | `UnsupportedGroup` | [`std-regex.syntax.group.invalid-prefix`](#r-std-regex.syntax.group.invalid-prefix) | `unsupported group` |
| r[std-regex.error.kind.bad-group-name] Bad group name | `BadGroupName` | [`std-regex.syntax.group.bad-name`](#r-std-regex.syntax.group.bad-name) | `invalid named capture` |
| r[std-regex.error.kind.duplicate-group-name] Duplicate group name | `DuplicateGroupName` | [`std-regex.syntax.group.duplicate-name`](#r-std-regex.syntax.group.duplicate-name) | `duplicate capture group name` |
| r[std-regex.error.kind.too-large] Too large | `TooLarge` | [`std-regex.error.too-large`](#r-std-regex.error.too-large) | `expression too large` |

1. r[std-regex.error.variants-with-decode] `std.regex` declares the enum `RegexError` with the variants shown above.
2. r[std-regex.error.position] `position` is the byte offset in the pattern where the rule for the variant puts the error.
3. r[std-regex.error.first] `new` reads the pattern from left to right and returns the first error it meets. A group or class is checked for its closing character after its contents.
4. r[std-regex.error.size-last] `TooLarge` is checked only once the whole pattern has no other error.
5. r[std-regex.error.compile-decode-traits] `RegexError` implements `Eq`, `Debug`, `Display`, and `std.error.Error`.
6. r[std-regex.error.equality] Two `RegexError` values are equal when their variants and corresponding payloads are equal.
7. r[std-regex.error.pattern-text] A pattern error's `Display` text is its table text, then ` at byte `, then `position`.

```text complete std/regex/pattern-errors/regex-errors.hd
use std.regex.{Regex, RegexError}

fn broken() -> RegexError?:
    Regex::new("a(b").err()  # .Some(RegexError.MissingParen(1))
```

> **Why.** The variants and texts follow Go's `regexp/syntax` error codes,
> and Rust's text for a duplicate name, so an error reads the same as there. A position lets a tool point at the
> spot in a pattern the user wrote.

## Not Yet Specified

No additional replacement API is pending; callback replacement is specified in [Replacers](#replacers).
