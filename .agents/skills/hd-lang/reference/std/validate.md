# Module `std.validate`

Check ranges, lengths, formats and custom rules after building or decoding a value.

std.validate.PathStep  pub enum PathStep  One step on the way to an invalid value: a field, a list index or a map key.
std.validate.Problem  pub struct Problem  A problem's stable `code`, such as `std.validate.range`, and its readable `message`.
std.validate.Violation  pub struct Violation  One problem found: the path to the value and the problem.
std.validate.ValidationError  pub enum ValidationError  Why validation failed.
std.validate.ValidationContext  pub struct ValidationContext  The collector that `std.validate.Validate.record` writes problems into.
std.validate.Validate  pub trait Validate < Inspectable  A type that can check itself: `std.validate.Validate.validated` returns the value or every problem found.
std.validate.Rule  pub trait Rule[F]  A check that a field's value must pass; the built-in rule functions return one.
std.validate.HasLength  pub trait HasLength  A type with a length: strings count chars; lists and maps count items.
std.validate.Range  pub struct Range[F]  The rule that `std.validate.range` builds.
std.validate.Min  pub struct Min[F]  The rule that `std.validate.at_least` builds.
std.validate.Max  pub struct Max[F]  The rule that `std.validate.max` builds.
std.validate.Length  pub struct Length[F]  The rule that `std.validate.length` builds.
std.validate.MinLength  pub struct MinLength[F]  The rule that `std.validate.min_length` builds.
std.validate.MaxLength  pub struct MaxLength[F]  The rule that `std.validate.max_length` builds.
std.validate.ByteLength  pub struct ByteLength[F]  The rule that `std.validate.byte_length` builds.
std.validate.Pattern  pub struct Pattern[F]  The rule that `std.validate.pattern` builds.
std.validate.Email  pub struct Email[F]  The rule that `std.validate.email` builds.
std.validate.Url  pub struct Url[F]  The rule that `std.validate.url` builds.
std.validate.Uuid  pub struct Uuid[F]  The rule that `std.validate.uuid` builds.
std.validate.OneOf  pub struct OneOf[F]  The rule that `std.validate.one_of` builds.
std.validate.Unique  pub struct Unique[F]  The rule that `std.validate.unique` builds.
std.validate.Check  pub struct Check[F]  The rule that `std.validate.check` builds.
std.validate.range  pub fn range[F < PartialOrd](low: F, high: F, message: string? = .None) -> Range[F]  Requires the field to be between `low` and `high`, both included.
std.validate.at_least  pub fn at_least[F < PartialOrd](bound: F, message: string? = .None) -> Min[F]  Requires the field to be at least `bound`.
std.validate.max  pub fn max[F < PartialOrd](bound: F, message: string? = .None) -> Max[F]  Requires the field to be at most `bound`.
std.validate.length  pub fn length[F < HasLength](minimum: usize, maximum: usize, message: string? = .None) -> Length[F]  Requires a string's chars, or a collection's items, to number between `minimum` and `maximum`, both included.
std.validate.min_length  pub fn min_length[F < HasLength](minimum: usize, message: string? = .None) -> MinLength[F]  Requires at least `minimum` chars or items.
std.validate.max_length  pub fn max_length[F < HasLength](maximum: usize, message: string? = .None) -> MaxLength[F]  Requires at most `maximum` chars or items.
std.validate.byte_length  pub fn byte_length(minimum: usize, maximum: usize, message: string? = .None) -> ByteLength[string]  Requires the text's UTF-8 size to be between `minimum` and `maximum` bytes.
std.validate.pattern  pub fn pattern(source: string, message: string? = .None) -> Pattern[string]  Requires the text to match the regular expression `source`.
std.validate.email  pub fn email(message: string? = .None) -> Email[string]  Requires the text to be a valid email address by the HTML living standard.
std.validate.url  pub fn url(message: string? = .None) -> Url[string]  Requires the text to be an absolute HTTP or HTTPS URL.
std.validate.uuid  pub fn uuid(message: string? = .None) -> Uuid[string]  Requires the text to be a hyphenated UUID (8-4-4-4-12 hexadecimal digits).
std.validate.one_of  pub fn one_of[F < Copy & Eq & 'static](values: List[F], message: string? = .None) -> OneOf[F]  Requires the field to equal one of `values`.
std.validate.unique  pub fn unique[F < Eq & Hash & Validate](message: string? = .None) -> Unique[List[F]]  Requires the items of a list to be distinct.
std.validate.check  pub fn check[F, G < 'static & Fn(&F) -> Result[void, Problem]]( test: G, message: string? = .None, ) -> Check[F]  Adds a rule of your own: a function that returns `.Ok(())` or `.Err(Problem)`.
