# Module `std.regex.unicode`

The Unicode property and case-folding tables behind `\p{...}` classes and `(?i)` matching in `std.regex`.

std.regex.unicode.unicode_property  pub fn unicode_property(name: string) -> List[i32]?  Returns the scalar ranges of the Unicode property `name`, such as `Greek`, as start and end pairs, or `.None` for an unknown name.
std.regex.unicode.unicode_folds  pub fn unicode_folds() -> List[i32]  Returns the simple case-folding pairs, as `(scalar, folded)` values in order, that `(?i)` matching uses.
