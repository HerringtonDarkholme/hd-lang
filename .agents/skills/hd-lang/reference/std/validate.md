# Module `std.validate`

Check ranges, lengths, formats and custom rules after building or
decoding a value.

## Declaring field rules

Implement [`Validate`] next to the type with `impl Validate for T by Structure:`.
Give each field a line such as `age = [range(0, 150)]`.

- Use [`range`] for bounds and [`length`] for size.
- Use [`pattern`] for a format or [`check`] for a custom check.

Rules on each field run in a fixed order. A rule that does not fit its
field type, such as [`email`] on a number, is a definition error.

## Checking a whole record

Put checks that depend on the whole record in [`Validate.record`].
Call [`ValidationContext.reject`] on its [`ValidationContext`] to report
a problem.

## Reading the result

Call [`Validate.validated`] as `value.validated()`. Validation checks
nested structs, lists, maps and options without changing the value.
It returns the same value or a [`ValidationError`] listing every problem
with its path, stable code and message.

## Examples

```hd
use std.meta.Structure
use std.testing.{assert, assert_equal}
use std.validate.{Validate, length, range}

struct Signup:
    name: string
    age: i32

impl Validate for Signup by Structure:
    name = [length(2, 20)]
    age = [range(13, 120)]

assert(Signup { name: "Ada", age: 36 }.validated().is_ok())
error := Signup { name: "A", age: 5 }.validated().err().unwrap()
codes := [for issue in error.issues() => issue.problem.code]
assert_equal(&codes, &["length", "range"])
```

<a id="Problem"></a>
## `Problem`

```hd
pub struct Problem:
    pub code: string
    pub message: string
```

A problem's stable `code`, such as [`range`], and its readable `message`.

Branch on the code, show the message. A custom [`check`] returns one.


<a id="Violation"></a>
## `Violation`

```hd
pub struct Violation:
    pub path: List[PathStep]
    pub problem: Problem
```

One problem found: the path to the value and the problem.

The path is a list of [`PathStep`]s, field, index or key, from the root.


`impl Violation`

<h3 id="Violation.display_with"><code>pub fn display_with(&amp;self, name: fn(&amp;PathStep) -&gt; string) -&gt; string</code></h3>

Renders the violation's path as text, spelling each step with `name`.

Use it to show paths in the names a reader knows, such as JSON keys.


<a id="ValidationContext"></a>
## `ValidationContext`

```hd
pub struct ValidationContext:
    # private fields omitted
```

The collector that [`Validate.record`] writes problems into.


`impl ValidationContext`

<h3 id="ValidationContext.reject"><code>pub fn reject(&amp;mut self, code: string, message: string) -&gt; void</code></h3>

Records one problem at the current path, with a stable `code` and a readable `message`.

Use it inside [`Validate.record`].


<a id="Range"></a>
## `Range`

```hd
pub struct Range[F]:
    # private fields omitted
```

The rule that [`range`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Min"></a>
## `Min`

```hd
pub struct Min[F]:
    # private fields omitted
```

The rule that [`at_least`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Max"></a>
## `Max`

```hd
pub struct Max[F]:
    # private fields omitted
```

The rule that [`max`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Length"></a>
## `Length`

```hd
pub struct Length[F]:
    # private fields omitted
```

The rule that [`length`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="MinLength"></a>
## `MinLength`

```hd
pub struct MinLength[F]:
    # private fields omitted
```

The rule that [`min_length`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="MaxLength"></a>
## `MaxLength`

```hd
pub struct MaxLength[F]:
    # private fields omitted
```

The rule that [`max_length`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="ByteLength"></a>
## `ByteLength`

```hd
pub struct ByteLength[F]:
    # private fields omitted
```

The rule that [`byte_length`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Pattern"></a>
## `Pattern`

```hd
pub struct Pattern[F]:
    # private fields omitted
```

The rule that [`pattern`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Email"></a>
## `Email`

```hd
pub struct Email[F]:
    # private fields omitted
```

The rule that [`email`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Url"></a>
## `Url`

```hd
pub struct Url[F]:
    # private fields omitted
```

The rule that [`url`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Uuid"></a>
## `Uuid`

```hd
pub struct Uuid[F]:
    # private fields omitted
```

The rule that [`uuid`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="OneOf"></a>
## `OneOf`

```hd
pub struct OneOf[F]:
    # private fields omitted
```

The rule that [`one_of`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Unique"></a>
## `Unique`

```hd
pub struct Unique[F]:
    # private fields omitted
```

The rule that [`unique`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Check"></a>
## `Check`

```hd
pub struct Check[F]:
    # private fields omitted
```

The rule that [`check`] builds.


**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="PathStep"></a>
## `PathStep`

```hd
pub enum PathStep:
    Field(member: Member)
    Index(value: usize)
    Key(name: string)
```

One step on the way to an invalid value: a field, a list index or a map key.


<a id="ValidationError"></a>
## `ValidationError`

```hd
@error
pub enum ValidationError:
    @error("${format_issues(issues, truncated)}")
    Invalid(issues: List[Violation], truncated: bool)
    @error("invalid validation rule: $reason")
    Definition(path: List[PathStep], reason: string)
```

Why validation failed.

`Invalid` carries the violations and whether more were dropped at the cap.
`Definition` means a rule was declared wrongly, such as [`email`] on a number.
Its text lists each problem with its path. `issues()` returns the violations
for code to inspect.


`impl ValidationError`

<h3 id="ValidationError.issues"><code>pub fn issues(self) -&gt; List[Violation]</code></h3>

Returns the violations of an invalid result.


<a id="Validate"></a>
## `Validate`

```hd
pub trait Validate < Inspectable:
    fn collect(&self, context: &mut ValidationContext) -> void
    fn record(&self, context: &mut ValidationContext) -> void
    fn validated(self, max_errors: usize = 64) -> Result[Self, ValidationError]
    fn length_of(&self) -> usize?
    fn text_of(&self) -> string?
    fn partial_cmp_of(&self, other: &Self) -> Result[Ordering?, void]
    fn equal_to(&self, other: &Self) -> bool?
    fn unique_items(&self) -> bool?
    fn path_name(&self) -> string?
    fn apply_attached[S](&self, field: Field[S, Self], context: &mut ValidationContext) -> void
```

A type that can check itself: [`Validate.validated`] returns the value or every problem
found.

Implement it with `impl Validate for T by Structure:` and list the rules per
field. Built-in types such as numbers, strings, lists, maps and options
already implement it, so a field of those types needs no rules. Override
[`Validate.record`] for checks that compare several fields.

### Examples

```hd
use std.meta.Structure
use std.testing.{assert, assert_equal}
use std.validate.{Validate, ValidationContext}

struct Span:
    start: i32
    end: i32

impl Validate for Span by Structure:
    fn record(&self, context: &mut ValidationContext) -> void:
        if self.start > self.end:
            context.reject("order", "start must not exceed end")

assert(Span { start: 1, end: 2 }.validated().is_ok())
error := Span { start: 3, end: 2 }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "order")
```

<h3 id="Validate.collect"><code>fn collect(&amp;self, context: &amp;mut ValidationContext) -&gt; void</code></h3>

<h3 id="Validate.record"><code>fn record(&amp;self, context: &amp;mut ValidationContext) -&gt; void</code></h3>

Checks that need the whole record, such as one field against another.

It runs after the field rules, and is skipped once the error cap is reached.
Call `context.reject` for each problem.


<h3 id="Validate.validated"><code>fn validated(self, max_errors: usize = 64) -&gt; Result[Self, ValidationError]</code></h3>

Returns the value when it is valid, and every problem found otherwise.

The value is returned as it is, with no conversion or trimming.
`max_errors` caps the problems collected, 64 by default; the error says
when it was truncated.

#### Errors

Returns `ValidationError.Invalid` with the violations, or `.Definition`
when a rule cannot apply to its field or `max_errors` is zero.

#### Examples

```hd
use std.meta.Structure
use std.testing.{assert, assert_equal}
use std.validate.{Validate, range}

struct Level:
    n: i32

impl Validate for Level by Structure:
    n = [range(1, 5)]

assert(Level { n: 3 }.validated().is_ok())
error := Level { n: 9 }.validated().err().unwrap()
assert_equal(error.issues().len(), 1)
```

<h3 id="Validate.length_of"><code>fn length_of(&amp;self) -&gt; usize?</code></h3>

<h3 id="Validate.text_of"><code>fn text_of(&amp;self) -&gt; string?</code></h3>

<h3 id="Validate.partial_cmp_of"><code>fn partial_cmp_of(&amp;self, other: &amp;Self) -&gt; Result[Ordering?, void]</code></h3>

<h3 id="Validate.equal_to"><code>fn equal_to(&amp;self, other: &amp;Self) -&gt; bool?</code></h3>

<h3 id="Validate.unique_items"><code>fn unique_items(&amp;self) -&gt; bool?</code></h3>

<h3 id="Validate.path_name"><code>fn path_name(&amp;self) -&gt; string?</code></h3>

<h3 id="Validate.apply_attached"><code>fn apply_attached[S](&amp;self, field: Field[S, Self], context: &amp;mut ValidationContext) -&gt; void</code></h3>

<a id="Rule"></a>
## `Rule`

```hd
pub trait Rule[F]:
    fn apply(&self, value: &F, context: &mut ValidationContext) -> void
```

A check that a field's value must pass; the built-in rule functions return one.

You rarely implement it; use [`check`] for your own rule.


<h3 id="Rule.apply"><code>fn apply(&amp;self, value: &amp;F, context: &amp;mut ValidationContext) -&gt; void</code></h3>

<a id="HasLength"></a>
## `HasLength`

```hd
pub trait HasLength:
    fn length(&self) -> usize
```

A type with a length: strings count chars; lists and maps count items.


<h3 id="HasLength.length"><code>fn length(&amp;self) -&gt; usize</code></h3>

<a id="range"></a>
## `range`

```hd
pub fn range[F < PartialOrd](low: F, high: F, message: string? = .None) -> Range[F]
```

Requires the field to be between `low` and `high`, both included.

The code of a violation is `range`. A `message` replaces the default text.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, range}

struct Form:
    value: i32

impl Validate for Form by Structure:
    value = [range(1, 10)]

assert(Form { value: 5 }.validated().is_ok())
error := Form { value: 11 }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "range")
```

<a id="at_least"></a>
## `at_least`

```hd
pub fn at_least[F < PartialOrd](bound: F, message: string? = .None) -> Min[F]
```

Requires the field to be at least `bound`.

The code of a violation is `min`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, at_least}

struct Form:
    value: i32

impl Validate for Form by Structure:
    value = [at_least(3)]

assert(Form { value: 3 }.validated().is_ok())
error := Form { value: 2 }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "min")
```

<a id="max"></a>
## `max`

```hd
pub fn max[F < PartialOrd](bound: F, message: string? = .None) -> Max[F]
```

Requires the field to be at most `bound`.

The code of a violation is `max`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, max}

struct Form:
    value: i32

impl Validate for Form by Structure:
    value = [max(7)]

assert(Form { value: 7 }.validated().is_ok())
error := Form { value: 8 }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "max")
```

<a id="length"></a>
## `length`

```hd
pub fn length[F < HasLength](minimum: usize, maximum: usize, message: string? = .None) -> Length[F]
```

Requires a string's chars, or a collection's items, to number between
`minimum` and `maximum`, both included.

The code of a violation is `length`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, length}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [length(2, 4)]

assert(Form { value: "abc" }.validated().is_ok())
error := Form { value: "a" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "length")
```

<a id="min_length"></a>
## `min_length`

```hd
pub fn min_length[F < HasLength](minimum: usize, message: string? = .None) -> MinLength[F]
```

Requires at least `minimum` chars or items.

The code of a violation is `min-length`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, min_length}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [min_length(2)]

assert(Form { value: "ab" }.validated().is_ok())
error := Form { value: "a" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "min-length")
```

<a id="max_length"></a>
## `max_length`

```hd
pub fn max_length[F < HasLength](maximum: usize, message: string? = .None) -> MaxLength[F]
```

Requires at most `maximum` chars or items.

The code of a violation is `max-length`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, max_length}

struct Form:
    value: List[i32]

impl Validate for Form by Structure:
    value = [max_length(2)]

assert(Form { value: [1, 2] }.validated().is_ok())
error := Form { value: [1, 2, 3] }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "max-length")
```

<a id="byte_length"></a>
## `byte_length`

```hd
pub fn byte_length(minimum: usize, maximum: usize, message: string? = .None) -> ByteLength[string]
```

Requires the text's UTF-8 size to be between `minimum` and `maximum` bytes.

Use it where a limit is in bytes, such as a database column. The code is
`byte-length`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, byte_length}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [byte_length(1, 3)]

assert(Form { value: "abc" }.validated().is_ok())
error := Form { value: "abcd" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "byte-length")
```

<a id="pattern"></a>
## `pattern`

```hd
pub fn pattern(source: string, message: string? = .None) -> Pattern[string]
```

Requires the text to match the regular expression `source`.

The match may be anywhere in the text; anchor with `^` and `$` to match all
of it. The code is `pattern`. An invalid expression is a definition error
from [`Validate.validated`].

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, pattern}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [pattern("^[a-z]+$")]

assert(Form { value: "abc" }.validated().is_ok())
error := Form { value: "ABC" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "pattern")
```

<a id="email"></a>
## `email`

```hd
pub fn email(message: string? = .None) -> Email[string]
```

Requires the text to be a valid email address by the HTML living standard.

It checks the form only, not that the address exists. The code is `email`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, email}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [email()]

assert(Form { value: "ada@example.com" }.validated().is_ok())
error := Form { value: "nope" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "email")
```

<a id="url"></a>
## `url`

```hd
pub fn url(message: string? = .None) -> Url[string]
```

Requires the text to be an absolute HTTP or HTTPS URL.

The code is `url`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, url}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [url()]

assert(Form { value: "https://example.com/a" }.validated().is_ok())
error := Form { value: "example" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "url")
```

<a id="uuid"></a>
## `uuid`

```hd
pub fn uuid(message: string? = .None) -> Uuid[string]
```

Requires the text to be a hyphenated UUID (8-4-4-4-12 hexadecimal digits).

The code is `uuid`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, uuid}

struct Form:
    value: string

impl Validate for Form by Structure:
    value = [uuid()]

assert(Form { value: "123e4567-e89b-12d3-a456-426614174000" }.validated().is_ok())
error := Form { value: "123" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "uuid")
```

<a id="one_of"></a>
## `one_of`

```hd
pub fn one_of[F < Copy & Eq & 'static](values: List[F], message: string? = .None) -> OneOf[F]
```

Requires the field to equal one of `values`.

The code is `one-of`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, one_of}

struct Form:
    value: i32

impl Validate for Form by Structure:
    value = [one_of([1, 2, 3])]

assert(Form { value: 2 }.validated().is_ok())
error := Form { value: 9 }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "one-of")
```

<a id="unique"></a>
## `unique`

```hd
pub fn unique[F < Eq & Hash & Validate](message: string? = .None) -> Unique[List[F]]
```

Requires the items of a list to be distinct.

The code is `unique`.

### Examples

```hd
use std.testing.{assert, assert_equal}
use std.meta.Structure
use std.validate.{Validate, unique}

struct Form:
    value: List[i32]

impl Validate for Form by Structure:
    value = [unique()]

assert(Form { value: [1, 2, 3] }.validated().is_ok())
error := Form { value: [1, 1] }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "unique")
```

<a id="check"></a>
## `check`

```hd
pub fn check[F, G < 'static & Fn(&F) -> Result[void, Problem]](
    test: G,
    message: string? = .None,
) -> Check[F]
```

Adds a rule of your own: a function that returns `.Ok(())` or
`.Err(Problem)`.

It runs after the built-in rules on the field. The [`Problem`] gives the code
and message. The function must not capture variables.

### Examples

```hd
use std.meta.Structure
use std.testing.{assert, assert_equal}
use std.validate.{Problem, Validate, check}

fn not_reserved(name: &string) -> Result[void, Problem]:
    if *name == "root":
        .Err(Problem { code: "reserved", message: "reserved name" })
    else:
        .Ok(())

struct User:
    name: string

impl Validate for User by Structure:
    name = [check(not_reserved)]

assert(User { name: "ada" }.validated().is_ok())
error := User { name: "root" }.validated().err().unwrap()
assert_equal(error.issues()[0].problem.code, "reserved")
```

Reference: [std.validate](https://herringtondarkholme.github.io/hd-lang/std/validate.html)
