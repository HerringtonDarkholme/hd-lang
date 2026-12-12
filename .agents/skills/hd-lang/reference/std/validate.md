# Module `std.validate`

Validation of values after decoding or construction.

- [`PathStep`](#PathStep): One structural step in the path to an invalid value.
- [`Problem`](#Problem): A stable validation code and its human-facing explanation.
- [`Violation`](#Violation): One validation problem at a structural path.
- [`ValidationError`](#ValidationError)
- [`ValidationContext`](#ValidationContext): Mutable state passed to record-level validation callbacks.
- [`Validate`](#Validate): A value that can validate itself and its nested values.
- [`Rule`](#Rule): Applies one statically dispatched rule.
- [`HasLength`](#HasLength): Strings count Unicode scalars; collections count elements or entries.
- [`Range`](#Range)
- [`Min`](#Min)
- [`Max`](#Max)
- [`Length`](#Length)
- [`MinLength`](#MinLength)
- [`MaxLength`](#MaxLength)
- [`ByteLength`](#ByteLength)
- [`Pattern`](#Pattern)
- [`Email`](#Email)
- [`Url`](#Url)
- [`Uuid`](#Uuid)
- [`OneOf`](#OneOf)
- [`Unique`](#Unique)
- [`Check`](#Check)
- [`range`](#range): An inclusive lower and upper bound.
- [`at_least`](#at_least): An inclusive lower bound.
- [`max`](#max): An inclusive upper bound.
- [`length`](#length): An inclusive character or collection length range.
- [`min_length`](#min_length): An inclusive minimum character or collection length.
- [`max_length`](#max_length): An inclusive maximum character or collection length.
- [`byte_length`](#byte_length): An inclusive UTF-8 byte-length range.
- [`pattern`](#pattern): A regular expression that must match the text.
- [`email`](#email): A WHATWG HTML valid email address.
- [`url`](#url): An absolute HTTP(S) URL accepted by `std.url.Url.parse`.
- [`uuid`](#uuid): A hyphenated 8-4-4-4-12 hexadecimal UUID.
- [`one_of`](#one_of): Membership in the listed values.
- [`unique`](#unique): No two list elements compare equal.
- [`check`](#check): A custom field check; it runs after every built-in fact on the field.

<a id="PathStep"></a>
## `PathStep`

```hd
pub enum PathStep:
    Field(member: Member)
    Index(value: usize)
    Key(name: string)
```

One structural step in the path to an invalid value.

<a id="Problem"></a>
## `Problem`

```hd
pub struct Problem:
    pub code: string
    pub message: string
```

A stable validation code and its human-facing explanation.

<a id="Violation"></a>
## `Violation`

```hd
pub struct Violation:
    pub path: List[PathStep]
    pub problem: Problem
```

One validation problem at a structural path.

<a id="Violation.display_with"></a>
### `Violation.display_with`

```hd
pub fn display_with(&self, name: fn(&PathStep) -> string) -> string
```

Renders this issue with names chosen by the reader that produced the value.

<a id="ValidationError"></a>
## `ValidationError`

```hd
pub enum ValidationError:
    Invalid(issues: List[Violation], truncated: bool)
    Definition(path: List[PathStep], reason: string)
```

<a id="ValidationError.issues"></a>
### `ValidationError.issues`

```hd
pub fn issues(self) -> List[Violation]
```

The collected value violations; definition errors have none.

<a id="ValidationContext"></a>
## `ValidationContext`

```hd
pub struct ValidationContext:
    # private fields omitted
```

Mutable state passed to record-level validation callbacks.

<a id="ValidationContext.reject"></a>
### `ValidationContext.reject`

```hd
pub fn reject(&mut self, code: string, message: string) -> void
```

Records one value problem at the current path.

<a id="Validate"></a>
## `Validate`

```hd
pub trait Validate < ?Copy & Inspectable:
    fn collect(&self, context: &mut ValidationContext) -> void
    fn record(&self, context: &mut ValidationContext) -> void
    fn validated(self, max_errors: usize = 64) -> Result[Self, ValidationError]
    fn length_of(&self) -> usize?
    fn text_of(&self) -> string?
    fn partial_cmp_of(&self, other: &Self) -> Result[Ordering?, void]
    fn equal_to(&self, other: &Self) -> bool?
    fn unique_items(&self) -> bool?
    fn path_name(&self) -> string?
    fn apply_attached[S < ?Copy](
        &self,
        field: Field[S, Self],
        context: &mut ValidationContext,
    ) -> void
```

A value that can validate itself and its nested values.

<a id="Validate.record"></a>
### `Validate.record`

```hd
fn record(&self, context: &mut ValidationContext) -> void
```

Runs checks that require the completed record. It is skipped after the positive issue cap.

<a id="Validate.validated"></a>
### `Validate.validated`

```hd
fn validated(self, max_errors: usize = 64) -> Result[Self, ValidationError]
```

Returns the same value when valid, without coercion or normalization.

<a id="Rule"></a>
## `Rule`

```hd
pub trait Rule[F < ?Copy] < ?Copy:
    fn apply(&self, value: &F, context: &mut ValidationContext) -> void
```

Applies one statically dispatched rule. Concrete built-in facts contain only rule data.

<a id="HasLength"></a>
## `HasLength`

```hd
pub trait HasLength < ?Copy:
    fn length(&self) -> usize
```

Strings count Unicode scalars; collections count elements or entries.

<a id="Range"></a>
## `Range`

```hd
pub struct Range[F < ?Copy]:
    # private fields omitted
```

<a id="Min"></a>
## `Min`

```hd
pub struct Min[F < ?Copy]:
    # private fields omitted
```

<a id="Max"></a>
## `Max`

```hd
pub struct Max[F < ?Copy]:
    # private fields omitted
```

<a id="Length"></a>
## `Length`

```hd
pub struct Length[F < ?Copy]:
    # private fields omitted
```

<a id="MinLength"></a>
## `MinLength`

```hd
pub struct MinLength[F < ?Copy]:
    # private fields omitted
```

<a id="MaxLength"></a>
## `MaxLength`

```hd
pub struct MaxLength[F < ?Copy]:
    # private fields omitted
```

<a id="ByteLength"></a>
## `ByteLength`

```hd
pub struct ByteLength[F < ?Copy]:
    # private fields omitted
```

<a id="Pattern"></a>
## `Pattern`

```hd
pub struct Pattern[F < ?Copy]:
    # private fields omitted
```

<a id="Email"></a>
## `Email`

```hd
pub struct Email[F < ?Copy]:
    # private fields omitted
```

<a id="Url"></a>
## `Url`

```hd
pub struct Url[F < ?Copy]:
    # private fields omitted
```

<a id="Uuid"></a>
## `Uuid`

```hd
pub struct Uuid[F < ?Copy]:
    # private fields omitted
```

<a id="OneOf"></a>
## `OneOf`

```hd
pub struct OneOf[F < ?Copy]:
    # private fields omitted
```

<a id="Unique"></a>
## `Unique`

```hd
pub struct Unique[F < ?Copy]:
    # private fields omitted
```

<a id="Check"></a>
## `Check`

```hd
pub struct Check[F < ?Copy]:
    # private fields omitted
```

<a id="range"></a>
## `range`

```hd
pub fn range[F < ?Copy & PartialOrd](low: F, high: F, message: string? = .None) -> Range[F]
```

An inclusive lower and upper bound.

<a id="at_least"></a>
## `at_least`

```hd
pub fn at_least[F < ?Copy & PartialOrd](bound: F, message: string? = .None) -> Min[F]
```

An inclusive lower bound.

<a id="max"></a>
## `max`

```hd
pub fn max[F < ?Copy & PartialOrd](bound: F, message: string? = .None) -> Max[F]
```

An inclusive upper bound.

<a id="length"></a>
## `length`

```hd
pub fn length[F < ?Copy & HasLength](
    minimum: usize,
    maximum: usize,
    message: string? = .None,
) -> Length[F]
```

An inclusive character or collection length range.

<a id="min_length"></a>
## `min_length`

```hd
pub fn min_length[F < ?Copy & HasLength](minimum: usize, message: string? = .None) -> MinLength[F]
```

An inclusive minimum character or collection length.

<a id="max_length"></a>
## `max_length`

```hd
pub fn max_length[F < ?Copy & HasLength](maximum: usize, message: string? = .None) -> MaxLength[F]
```

An inclusive maximum character or collection length.

<a id="byte_length"></a>
## `byte_length`

```hd
pub fn byte_length(minimum: usize, maximum: usize, message: string? = .None) -> ByteLength[string]
```

An inclusive UTF-8 byte-length range.

<a id="pattern"></a>
## `pattern`

```hd
pub fn pattern(source: string, message: string? = .None) -> Pattern[string]
```

A regular expression that must match the text.

<a id="email"></a>
## `email`

```hd
pub fn email(message: string? = .None) -> Email[string]
```

A WHATWG HTML valid email address.

<a id="url"></a>
## `url`

```hd
pub fn url(message: string? = .None) -> Url[string]
```

An absolute HTTP(S) URL accepted by `std.url.Url.parse`.

<a id="uuid"></a>
## `uuid`

```hd
pub fn uuid(message: string? = .None) -> Uuid[string]
```

A hyphenated 8-4-4-4-12 hexadecimal UUID.

<a id="one_of"></a>
## `one_of`

```hd
pub fn one_of[F < Copy & Eq & 'static](values: List[F], message: string? = .None) -> OneOf[F]
```

Membership in the listed values.

<a id="unique"></a>
## `unique`

```hd
pub fn unique[F < Eq & Hash & Validate](message: string? = .None) -> Unique[List[F]]
```

No two list elements compare equal.

<a id="check"></a>
## `check`

```hd
pub fn check[F < ?Copy, G < 'static & Fn(&F) -> Result[void, Problem]](
    test: G,
    message: string? = .None,
) -> Check[F]
```

A custom field check; it runs after every built-in fact on the field.

