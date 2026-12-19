# Module `std.regex.unicode`

The Unicode property and case-folding tables behind `\p{...}` classes and `(?i)` matching in `std.regex`.

<a id="unicode_property"></a>
## `unicode_property`

```hd
pub fn unicode_property(name: string) -> List[i32]?
```

Returns the scalar ranges of the Unicode property `name`, such as `Greek`, as start and end pairs, or `.None` for an unknown name.

Regular expressions use it for classes like `\p{Greek}`; code seldom calls it.

<a id="unicode_folds"></a>
## `unicode_folds`

```hd
pub fn unicode_folds() -> List[i32]
```

Returns the simple case-folding pairs, as `(scalar, folded)` values in order, that `(?i)` matching uses.

Reference: [std.regex.unicode](https://herringtondarkholme.github.io/hd-lang/std/regex.html)
