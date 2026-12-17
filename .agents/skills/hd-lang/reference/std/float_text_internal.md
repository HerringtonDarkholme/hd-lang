# Module `std.float_text_internal`

Float text and float reading, private to std: `Display` for `f64` and `f32`, `to_fixed`, `to_precision`, and the rounding of `f64.parse`.

## Functions

- [`f64_text`](#f64_text): The Display text of an `f64` (r-types.display.float).
- [`f32_text`](#f32_text): The Display text of an `f32`, with its own `f32` digits (r-types.display.width).
- [`fixed_text`](#fixed_text): The `to_fixed` text of `value` (r-std-num.to-fixed.value): the multiple of 10^-places nearest its exact value, ties to even, the sign bit kept.
- [`precision_text`](#precision_text): The `to_precision` text of `value` (r-std-num.to-precision.value): its exact value rounded to `digits` significant digits, a tie away from zero, in JavaScript's `toPrecision` form; `digits` is from 1 to 100.
- [`parse_decimal`](#parse_decimal): The `f64` nearest the unsigned decimal number `text` (r-std-num.parse-f64.decimal), a tie to the even significand: positive infinity past the range and `0.0` below it.

<a id="f64_text"></a>
## `f64_text`

```hd
pub fn f64_text(value: f64) -> string
```

The Display text of an `f64` (r-types.display.float).

<a id="f32_text"></a>
## `f32_text`

```hd
pub fn f32_text(value: f32) -> string
```

The Display text of an `f32`, with its own `f32` digits (r-types.display.width).

<a id="fixed_text"></a>
## `fixed_text`

```hd
pub fn fixed_text(value: f64, places: usize) -> string
```

The `to_fixed` text of `value` (r-std-num.to-fixed.value): the multiple of 10^-places nearest its exact value, ties to even, the sign bit kept.

<a id="precision_text"></a>
## `precision_text`

```hd
pub fn precision_text(value: f64, digits: usize) -> string
```

The `to_precision` text of `value` (r-std-num.to-precision.value): its exact value rounded to `digits` significant digits, a tie away from zero, in JavaScript's `toPrecision` form; `digits` is from 1 to 100.

<a id="parse_decimal"></a>
## `parse_decimal`

```hd
pub fn parse_decimal(text: string) -> f64
```

The `f64` nearest the unsigned decimal number `text` (r-std-num.parse-f64.decimal), a tie to the even significand: positive infinity past the range and `0.0` below it. `text` is in the grammar.

