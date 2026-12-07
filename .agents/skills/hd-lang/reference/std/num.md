# Module `std.num`

Numbers: the numeric traits, checked, wrapping and saturating arithmetic, and parse errors.

- [`Num`](#Num): The trait every built-in number type implements: ordered, displayable, and closed under `+`, `-`, `*`, `/`, and `%`.
- [`Integer`](#Integer): The trait every built-in integer type implements: `Num` plus a total order, the bitwise operators, and the shifts.
- [`Float`](#Float): The trait the built-in floating-point types implement: `Num` plus negation.
- [`ParseNumberError`](#ParseNumberError): Why number parsing failed: `Empty`, `InvalidDigit(position)`, or `OutOfRange`.
- [`TryFromIntError`](#TryFromIntError): An integer conversion failed because the value is outside the destination type's range.
- [`N`](#N)
- [`i8`](#i8)
- [`i16`](#i16)
- [`i32`](#i32)
- [`i64`](#i64)
- [`u8`](#u8)
- [`u16`](#u16)
- [`u32`](#u32)
- [`usize`](#usize)
- [`u64`](#u64)
- [`f64`](#f64)
- [`f32`](#f32)

<a id="Num"></a>
## `Num`

```hd
pub trait Num < AnyVal & PartialOrd & Display & Add[Out = Self] & Sub[Out = Self] & Mul[
    Out = Self,
] & Div[Out = Self] & Rem[Out = Self]:
    fn zero() -> Self
    fn one() -> Self
    fn from_i64(n: i64) -> Self
```

The trait every built-in number type implements: ordered, displayable, and closed under `+`, `-`, `*`, `/`, and `%`.
See [trait.num.num-ordered](spec/lang/09-traits.md#r-trait.num.num-ordered).

<a id="Integer"></a>
## `Integer`

```hd
pub trait Integer < Num & Ord & BitAnd[Out = Self] & BitOr[Out = Self] & BitXor[Out = Self] & Not[
    Out = Self,
] & Shl[u32, Out = Self] & Shr[u32, Out = Self]:
    fn max_value() -> Self
    fn min_value() -> Self
    fn to_u64(self) -> u64
    fn from_u64(n: u64) -> Self
```

The trait every built-in integer type implements: `Num` plus a total order, the bitwise operators, and the shifts.
See [trait.num.integer](spec/lang/09-traits.md#r-trait.num.integer).
`to_u64` and `from_u64` convert to and from `u64`, panicking with `integer-overflow` when the value does not fit.
See [trait.num.integer-u64](spec/std/num.md#r-std-num.u64.members).

<a id="Integer.max_value"></a>
### `Integer.max_value`

```hd
fn max_value() -> Self
```

The greatest value this integer type can hold.

<a id="Integer.min_value"></a>
### `Integer.min_value`

```hd
fn min_value() -> Self
```

The least value this integer type can hold.

<a id="Float"></a>
## `Float`

```hd
pub trait Float < Num & PartialOrd & Neg[Out = Self]
```

The trait the built-in floating-point types implement: `Num` plus negation.
See [trait.num.float](spec/lang/09-traits.md#r-trait.num.float).

<a id="ParseNumberError"></a>
## `ParseNumberError`

```hd
pub enum ParseNumberError:
    Empty
    InvalidDigit(position: usize)
    OutOfRange
```

Why number parsing failed: `Empty`, `InvalidDigit(position)`, or `OutOfRange`.
See [std-num.parse.error-import](spec/std/num.md#r-std-num.parse.error-import).

<a id="TryFromIntError"></a>
## `TryFromIntError`

```hd
pub struct TryFromIntError
```

An integer conversion failed because the value is outside the destination type's range.
See [std-num.try-from.error](spec/std/num.md#r-std-num.try-from.error).

<a id="N"></a>
## `N`

```hd
impl[N < Integer] N
```

<a id="N.checked_add"></a>
### `N.checked_add`

```hd
pub fn checked_add(self, other: N) -> N?
```

The sum, or `.None` when it is out of the type's range.
See [std-num.checked.add](spec/std/num.md#r-std-num.checked.add).

<a id="N.checked_sub"></a>
### `N.checked_sub`

```hd
pub fn checked_sub(self, other: N) -> N?
```

The difference, or `.None` when it is out of the type's range.
See [std-num.checked.sub](spec/std/num.md#r-std-num.checked.sub).

<a id="N.checked_mul"></a>
### `N.checked_mul`

```hd
pub fn checked_mul(self, other: N) -> N?
```

The product, or `.None` when it is out of the type's range.
See [std-num.checked.mul](spec/std/num.md#r-std-num.checked.mul).

<a id="N.checked_div"></a>
### `N.checked_div`

```hd
pub fn checked_div(self, other: N) -> N?
```

The quotient, or `.None` for a zero divisor or the one overflowing case.
See [std-num.checked.div](spec/std/num.md#r-std-num.checked.div).

<a id="N.wrapping_add"></a>
### `N.wrapping_add`

```hd
pub fn wrapping_add(self, other: N) -> N
```

The sum, wrapping around the type's range.
See [std-num.wrapping.add](spec/std/num.md#r-std-num.wrapping.add).

<a id="N.wrapping_sub"></a>
### `N.wrapping_sub`

```hd
pub fn wrapping_sub(self, other: N) -> N
```

The difference, wrapping around the type's range.
See [std-num.wrapping.sub](spec/std/num.md#r-std-num.wrapping.sub).

<a id="N.wrapping_mul"></a>
### `N.wrapping_mul`

```hd
pub fn wrapping_mul(self, other: N) -> N
```

The product, wrapping around the type's range.
See [std-num.wrapping.mul](spec/std/num.md#r-std-num.wrapping.mul).

<a id="N.saturating_add"></a>
### `N.saturating_add`

```hd
pub fn saturating_add(self, other: N) -> N
```

The sum, capped at the type's largest or smallest value.
See [std-num.saturating.add](spec/std/num.md#r-std-num.saturating.add).

<a id="N.saturating_sub"></a>
### `N.saturating_sub`

```hd
pub fn saturating_sub(self, other: N) -> N
```

The difference, capped at the type's largest or smallest value.
See [std-num.saturating.sub](spec/std/num.md#r-std-num.saturating.sub).

<a id="N.count_ones"></a>
### `N.count_ones`

```hd
pub fn count_ones(self) -> u32
```

The number of one bits in the value.
See [std-num.bits.count-ones-u32](spec/std/num.md#r-std-num.bits.count-ones-u32).

<a id="N.leading_zeros"></a>
### `N.leading_zeros`

```hd
pub fn leading_zeros(self) -> u32
```

The number of zero bits before the value's first one bit.
See [std-num.bits.leading-zeros-u32](spec/std/num.md#r-std-num.bits.leading-zeros-u32).

<a id="N.trailing_zeros"></a>
### `N.trailing_zeros`

```hd
pub fn trailing_zeros(self) -> u32
```

The number of zero bits after the value's last one bit, or its width for zero.
See [std-num.bits.trailing-zeros-u32](spec/std/num.md#r-std-num.bits.trailing-zeros-u32).

<a id="N.rotate_left"></a>
### `N.rotate_left`

```hd
pub fn rotate_left(self, count: u32) -> N
```

The bits rotated `count` places toward the most significant bit.
See [std-num.rotate.left](spec/std/num.md#r-std-num.rotate.left).

<a id="N.rotate_right"></a>
### `N.rotate_right`

```hd
pub fn rotate_right(self, count: u32) -> N
```

The bits rotated `count` places toward the least significant bit.
See [std-num.rotate.right](spec/std/num.md#r-std-num.rotate.right).

<a id="N.pow"></a>
### `N.pow`

```hd
pub fn pow(self, exp: u32) -> N
```

The value raised to the power `exp`; `exp` of 0 gives 1.
See [std-num.pow.value](spec/std/num.md#r-std-num.pow.value).

<a id="N.to_radix"></a>
### `N.to_radix`

```hd
pub fn to_radix(self, radix: u32) -> string
```

The value's digits in `radix` (2 to 36), lowercase, with a leading `-` when negative.
See [std-num.radix.to-radix](spec/std/num.md#r-std-num.radix.to-radix).

<a id="N.parse_radix"></a>
### `N.parse_radix`

```hd
pub fn parse_radix(text: string, radix: u32) -> Result[N, ParseNumberError]
```

Reads `text` as an integer in `radix` (2 to 36), or the first error.
See [std-num.radix.parse-radix](spec/std/num.md#r-std-num.radix.parse-radix).

<a id="i8"></a>
## `i8`

```hd
impl i8
```

<a id="i8.abs_diff"></a>
### `i8.abs_diff`

```hd
pub fn abs_diff(self, other: i8) -> u8
```

The absolute difference of the two values.
See [std-num.abs-diff.i8](spec/std/num.md#r-std-num.abs-diff.i8).

<a id="i8.abs"></a>
### `i8.abs`

```hd
pub fn abs(self) -> i8
```

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i8](spec/std/num.md#r-std-num.abs.i8).

<a id="i16"></a>
## `i16`

```hd
impl i16
```

<a id="i16.abs_diff"></a>
### `i16.abs_diff`

```hd
pub fn abs_diff(self, other: i16) -> u16
```

The absolute difference of the two values.
See [std-num.abs-diff.i16](spec/std/num.md#r-std-num.abs-diff.i16).

<a id="i16.abs"></a>
### `i16.abs`

```hd
pub fn abs(self) -> i16
```

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i16](spec/std/num.md#r-std-num.abs.i16).

<a id="i32"></a>
## `i32`

```hd
impl i32
```

<a id="i32.abs_diff"></a>
### `i32.abs_diff`

```hd
pub fn abs_diff(self, other: i32) -> u32
```

The absolute difference of the two values.
See [std-num.abs-diff.i32](spec/std/num.md#r-std-num.abs-diff.i32).

<a id="i32.abs"></a>
### `i32.abs`

```hd
pub fn abs(self) -> i32
```

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i32](spec/std/num.md#r-std-num.abs.i32).

<a id="i64"></a>
## `i64`

```hd
impl i64
```

<a id="i64.abs_diff"></a>
### `i64.abs_diff`

```hd
pub fn abs_diff(self, other: i64) -> u64
```

The absolute difference of the two values.
See [std-num.abs-diff.i64](spec/std/num.md#r-std-num.abs-diff.i64).

<a id="i64.abs"></a>
### `i64.abs`

```hd
pub fn abs(self) -> i64
```

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i64](spec/std/num.md#r-std-num.abs.i64).

<a id="u8"></a>
## `u8`

```hd
impl u8
```

<a id="u8.abs_diff"></a>
### `u8.abs_diff`

```hd
pub fn abs_diff(self, other: u8) -> u8
```

The absolute difference of the two values.
See [std-num.abs-diff.u8](spec/std/num.md#r-std-num.abs-diff.u8).

<a id="u16"></a>
## `u16`

```hd
impl u16
```

<a id="u16.abs_diff"></a>
### `u16.abs_diff`

```hd
pub fn abs_diff(self, other: u16) -> u16
```

The absolute difference of the two values.
See [std-num.abs-diff.u16](spec/std/num.md#r-std-num.abs-diff.u16).

<a id="u32"></a>
## `u32`

```hd
impl u32
```

<a id="u32.abs_diff"></a>
### `u32.abs_diff`

```hd
pub fn abs_diff(self, other: u32) -> u32
```

The absolute difference of the two values.
See [std-num.abs-diff.u32](spec/std/num.md#r-std-num.abs-diff.u32).

<a id="usize"></a>
## `usize`

```hd
impl usize
```

<a id="usize.abs_diff"></a>
### `usize.abs_diff`

```hd
pub fn abs_diff(self, other: usize) -> usize
```

The absolute difference of the two values.
See [std-num.abs-diff.usize](spec/std/num.md#r-std-num.abs-diff.usize).

<a id="u64"></a>
## `u64`

```hd
impl u64
```

<a id="u64.abs_diff"></a>
### `u64.abs_diff`

```hd
pub fn abs_diff(self, other: u64) -> u64
```

The absolute difference of the two values.
See [std-num.abs-diff.u64](spec/std/num.md#r-std-num.abs-diff.u64).

<a id="f64"></a>
## `f64`

```hd
impl f64
```

<a id="f64.to_bits"></a>
### `f64.to_bits`

```hd
pub fn to_bits(self) -> u64
```

The IEEE 754 bit pattern of the value.
See [std-num.float-bits.to](spec/std/num.md#r-std-num.float-bits.to).

<a id="f64.from_bits"></a>
### `f64.from_bits`

```hd
pub fn from_bits(bits: u64) -> f64
```

The value whose IEEE 754 bit pattern is `bits`.
See [std-num.float-bits.from](spec/std/num.md#r-std-num.float-bits.from).

<a id="f64.pi"></a>
### `f64.pi`

```hd
pub fn pi() -> f64
```

The circle constant pi, rounded to binary64.
See [std-num.float-math.constant.pi](spec/std/num.md#r-std-num.float-math.constant.pi).

<a id="f64.e"></a>
### `f64.e`

```hd
pub fn e() -> f64
```

Euler's number, rounded to binary64.
See [std-num.float-math.constant.e](spec/std/num.md#r-std-num.float-math.constant.e).

<a id="f64.total_cmp"></a>
### `f64.total_cmp`

```hd
pub fn total_cmp(self, other: f64) -> Ordering
```

The IEEE 754 total order of two values, which orders NaNs and the zeros.
See [std-num.float-total-cmp.order](spec/std/num.md#r-std-num.float-total-cmp.order).

<a id="f64.is_nan"></a>
### `f64.is_nan`

```hd
pub fn is_nan(self) -> bool
```

True when the value is NaN.
See [std-num.is-nan](spec/std/num.md#r-std-num.is-nan).

<a id="f64.is_finite"></a>
### `f64.is_finite`

```hd
pub fn is_finite(self) -> bool
```

True when the value is neither NaN nor an infinity.
See [std-num.is-finite](spec/std/num.md#r-std-num.is-finite).

<a id="f64.is_infinite"></a>
### `f64.is_infinite`

```hd
pub fn is_infinite(self) -> bool
```

True exactly for positive or negative infinity.
See [std-num.is-infinite](spec/std/num.md#r-std-num.is-infinite).

<a id="f64.to_fixed"></a>
### `f64.to_fixed`

```hd
pub fn to_fixed(self, digits: usize) -> string
```

The value in fixed-point text with `digits` digits after the point.
See [std-num.to-fixed.decl](spec/std/num.md#r-std-num.to-fixed.decl).

<a id="f64.to_precision"></a>
### `f64.to_precision`

```hd
pub fn to_precision(self, digits: u32) -> string
```

The value rounded to `digits` significant digits, in JavaScript's `toPrecision` text.
See [std-num.to-precision.decl](spec/std/num.md#r-std-num.to-precision.decl).

<a id="f64.abs"></a>
### `f64.abs`

```hd
pub fn abs(self) -> f64
```

The absolute value; `-0.0` gives `0.0` and NaN stays NaN.
See [std-num.float-abs](spec/std/num.md#r-std-num.float-abs).

<a id="f64.trunc"></a>
### `f64.trunc`

```hd
pub fn trunc(self) -> f64
```

The integer part, toward zero.
See [std-num.float-round.trunc](spec/std/num.md#r-std-num.float-round.trunc).

<a id="f64.floor"></a>
### `f64.floor`

```hd
pub fn floor(self) -> f64
```

The largest integer not above the value.
See [std-num.float-round.floor](spec/std/num.md#r-std-num.float-round.floor).

<a id="f64.ceil"></a>
### `f64.ceil`

```hd
pub fn ceil(self) -> f64
```

The smallest integer not below the value.
See [std-num.float-round.ceil](spec/std/num.md#r-std-num.float-round.ceil).

<a id="f64.round"></a>
### `f64.round`

```hd
pub fn round(self) -> f64
```

The nearest integer, with a tie rounded away from zero.
See [std-num.float-round.round](spec/std/num.md#r-std-num.float-round.round).

<a id="f64.round_ties_even"></a>
### `f64.round_ties_even`

```hd
pub fn round_ties_even(self) -> f64
```

The nearest integer, with a tie rounded to the even integer.
See [std-num.float-round.ties-even](spec/std/num.md#r-std-num.float-round.ties-even).

<a id="f64.copysign"></a>
### `f64.copysign`

```hd
pub fn copysign(self, sign: f64) -> f64
```

The magnitude of this value with the sign of `sign`.
See [std-num.float-copysign](spec/std/num.md#r-std-num.float-copysign).

<a id="f64.sqrt"></a>
### `f64.sqrt`

```hd
pub fn sqrt(self) -> f64
```

The correctly rounded square root; a negative value gives NaN.
See [std-num.float-sqrt](spec/std/num.md#r-std-num.float-sqrt).

<a id="f64.min"></a>
### `f64.min`

```hd
pub fn min(self, other: f64) -> f64
```

The smaller input, returning the numeric input when the other is NaN.
See [std-num.float-min.value](spec/std/num.md#r-std-num.float-min.value).

<a id="f64.max"></a>
### `f64.max`

```hd
pub fn max(self, other: f64) -> f64
```

The larger input, returning the numeric input when the other is NaN.
See [std-num.float-max.value](spec/std/num.md#r-std-num.float-max.value).

<a id="f64.sin"></a>
### `f64.sin`

```hd
pub fn sin(self) -> f64
```

The sine of this angle in radians.
See [std-num.float-math.sin](spec/std/num.md#r-std-num.float-math.sin).

<a id="f64.cos"></a>
### `f64.cos`

```hd
pub fn cos(self) -> f64
```

The cosine of this angle in radians.
See [std-num.float-math.cos](spec/std/num.md#r-std-num.float-math.cos).

<a id="f64.tan"></a>
### `f64.tan`

```hd
pub fn tan(self) -> f64
```

The tangent of this angle in radians.
See [std-num.float-math.tan](spec/std/num.md#r-std-num.float-math.tan).

<a id="f64.asin"></a>
### `f64.asin`

```hd
pub fn asin(self) -> f64
```

The principal arcsine in radians.
See [std-num.float-math.asin](spec/std/num.md#r-std-num.float-math.asin).

<a id="f64.acos"></a>
### `f64.acos`

```hd
pub fn acos(self) -> f64
```

The principal arccosine in radians.
See [std-num.float-math.acos](spec/std/num.md#r-std-num.float-math.acos).

<a id="f64.atan"></a>
### `f64.atan`

```hd
pub fn atan(self) -> f64
```

The principal arctangent in radians.
See [std-num.float-math.atan](spec/std/num.md#r-std-num.float-math.atan).

<a id="f64.atan2"></a>
### `f64.atan2`

```hd
pub fn atan2(self, x: f64) -> f64
```

The four-quadrant angle of (x, self), in radians.
See [std-num.float-math.atan2](spec/std/num.md#r-std-num.float-math.atan2).

<a id="f64.sinh"></a>
### `f64.sinh`

```hd
pub fn sinh(self) -> f64
```

The hyperbolic sine.
See [std-num.float-math.sinh](spec/std/num.md#r-std-num.float-math.sinh).

<a id="f64.cosh"></a>
### `f64.cosh`

```hd
pub fn cosh(self) -> f64
```

The hyperbolic cosine.
See [std-num.float-math.cosh](spec/std/num.md#r-std-num.float-math.cosh).

<a id="f64.tanh"></a>
### `f64.tanh`

```hd
pub fn tanh(self) -> f64
```

The hyperbolic tangent.
See [std-num.float-math.tanh](spec/std/num.md#r-std-num.float-math.tanh).

<a id="f64.asinh"></a>
### `f64.asinh`

```hd
pub fn asinh(self) -> f64
```

The inverse hyperbolic sine.
See [std-num.float-math.asinh](spec/std/num.md#r-std-num.float-math.asinh).

<a id="f64.acosh"></a>
### `f64.acosh`

```hd
pub fn acosh(self) -> f64
```

The inverse hyperbolic cosine; NaN below 1.
See [std-num.float-math.acosh](spec/std/num.md#r-std-num.float-math.acosh).

<a id="f64.atanh"></a>
### `f64.atanh`

```hd
pub fn atanh(self) -> f64
```

The inverse hyperbolic tangent; NaN outside [-1, 1].
See [std-num.float-math.atanh](spec/std/num.md#r-std-num.float-math.atanh).

<a id="f64.exp"></a>
### `f64.exp`

```hd
pub fn exp(self) -> f64
```

The natural exponential.
See [std-num.float-math.exp](spec/std/num.md#r-std-num.float-math.exp).

<a id="f64.exp2"></a>
### `f64.exp2`

```hd
pub fn exp2(self) -> f64
```

Two raised to this value.
See [std-num.float-math.exp2](spec/std/num.md#r-std-num.float-math.exp2).

<a id="f64.exp_m1"></a>
### `f64.exp_m1`

```hd
pub fn exp_m1(self) -> f64
```

The natural exponential less one, accurate near zero.
See [std-num.float-math.exp-m1](spec/std/num.md#r-std-num.float-math.exp-m1).

<a id="f64.ln"></a>
### `f64.ln`

```hd
pub fn ln(self) -> f64
```

The natural logarithm.
See [std-num.float-math.ln](spec/std/num.md#r-std-num.float-math.ln).

<a id="f64.log2"></a>
### `f64.log2`

```hd
pub fn log2(self) -> f64
```

The base-two logarithm.
See [std-num.float-math.log2](spec/std/num.md#r-std-num.float-math.log2).

<a id="f64.log10"></a>
### `f64.log10`

```hd
pub fn log10(self) -> f64
```

The base-ten logarithm.
See [std-num.float-math.log10](spec/std/num.md#r-std-num.float-math.log10).

<a id="f64.ln_1p"></a>
### `f64.ln_1p`

```hd
pub fn ln_1p(self) -> f64
```

The natural logarithm of one plus this value, accurate near zero.
See [std-num.float-math.ln-1p](spec/std/num.md#r-std-num.float-math.ln-1p).

<a id="f64.cbrt"></a>
### `f64.cbrt`

```hd
pub fn cbrt(self) -> f64
```

The cube root.
See [std-num.float-math.cbrt](spec/std/num.md#r-std-num.float-math.cbrt).

<a id="f64.hypot"></a>
### `f64.hypot`

```hd
pub fn hypot(self, other: f64) -> f64
```

The length of the hypotenuse of a right triangle with legs `self` and `other`.
See [std-num.float-math.hypot](spec/std/num.md#r-std-num.float-math.hypot).

<a id="f64.mul_add"></a>
### `f64.mul_add`

```hd
pub fn mul_add(self, a: f64, b: f64) -> f64
```

`self * a + b` with one rounding.
See [std-num.float-math.mul-add](spec/std/num.md#r-std-num.float-math.mul-add).

<a id="f64.powf"></a>
### `f64.powf`

```hd
pub fn powf(self, exponent: f64) -> f64
```

This value raised to a floating-point exponent.
See [std-num.float-math.powf-musl](spec/std/num.md#r-std-num.float-math.powf-musl).

<a id="f64.powi"></a>
### `f64.powi`

```hd
pub fn powi(self, exponent: i32) -> f64
```

This value raised to a signed integer exponent.
See [std-num.float-math.powi](spec/std/num.md#r-std-num.float-math.powi).

<a id="f64.signum"></a>
### `f64.signum`

```hd
pub fn signum(self) -> f64
```

The sign as negative one, positive one, or NaN.
See [std-num.float-math.signum](spec/std/num.md#r-std-num.float-math.signum).

<a id="f64.fract"></a>
### `f64.fract`

```hd
pub fn fract(self) -> f64
```

The fractional part: the value minus its integer part, with the value's sign.
See [std-num.float-math.fract](spec/std/num.md#r-std-num.float-math.fract).

<a id="f64.recip"></a>
### `f64.recip`

```hd
pub fn recip(self) -> f64
```

The reciprocal, `1 / self`.
See [std-num.float-math.recip](spec/std/num.md#r-std-num.float-math.recip).

<a id="f64.log"></a>
### `f64.log`

```hd
pub fn log(self, base: f64) -> f64
```

The logarithm in `base`: the natural logarithm over `base`'s.
See [std-num.float-math.log](spec/std/num.md#r-std-num.float-math.log).

<a id="f64.to_degrees"></a>
### `f64.to_degrees`

```hd
pub fn to_degrees(self) -> f64
```

This angle in radians, converted to degrees.
See [std-num.float-math.to-degrees](spec/std/num.md#r-std-num.float-math.to-degrees).

<a id="f64.to_radians"></a>
### `f64.to_radians`

```hd
pub fn to_radians(self) -> f64
```

This angle in degrees, converted to radians.
See [std-num.float-math.to-radians](spec/std/num.md#r-std-num.float-math.to-radians).

<a id="f64.div_euclid"></a>
### `f64.div_euclid`

```hd
pub fn div_euclid(self, other: f64) -> f64
```

The Euclidean quotient: the truncated quotient, one step toward negative infinity when the remainder is negative.
See [std-num.float-math.div-euclid](spec/std/num.md#r-std-num.float-math.div-euclid).

<a id="f64.rem_euclid"></a>
### `f64.rem_euclid`

```hd
pub fn rem_euclid(self, other: f64) -> f64
```

The Euclidean remainder: `%`, plus the divisor's magnitude when that is negative.
See [std-num.float-math.rem-euclid](spec/std/num.md#r-std-num.float-math.rem-euclid).

<a id="f64.is_sign_negative"></a>
### `f64.is_sign_negative`

```hd
pub fn is_sign_negative(self) -> bool
```

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.
See [std-num.is-sign-negative](spec/std/num.md#r-std-num.is-sign-negative).

<a id="f64.is_sign_positive"></a>
### `f64.is_sign_positive`

```hd
pub fn is_sign_positive(self) -> bool
```

True when the sign bit is clear.
See [std-num.is-sign-positive](spec/std/num.md#r-std-num.is-sign-positive).

<a id="f64.is_normal"></a>
### `f64.is_normal`

```hd
pub fn is_normal(self) -> bool
```

True when the value is neither zero, subnormal, infinite nor NaN.
See [std-num.is-normal](spec/std/num.md#r-std-num.is-normal).

<a id="f32"></a>
## `f32`

```hd
impl f32
```

<a id="f32.to_bits"></a>
### `f32.to_bits`

```hd
pub fn to_bits(self) -> u32
```

The IEEE 754 bit pattern of the value.
See [std-num.float-bits.to](spec/std/num.md#r-std-num.float-bits.to).

<a id="f32.from_bits"></a>
### `f32.from_bits`

```hd
pub fn from_bits(bits: u32) -> f32
```

The value whose IEEE 754 bit pattern is `bits`.
See [std-num.float-bits.from](spec/std/num.md#r-std-num.float-bits.from).

<a id="f32.pi"></a>
### `f32.pi`

```hd
pub fn pi() -> f32
```

The circle constant pi, rounded to binary32.
See [std-num.float-math.constant.pi](spec/std/num.md#r-std-num.float-math.constant.pi).

<a id="f32.e"></a>
### `f32.e`

```hd
pub fn e() -> f32
```

Euler's number, rounded to binary32.
See [std-num.float-math.constant.e](spec/std/num.md#r-std-num.float-math.constant.e).

<a id="f32.total_cmp"></a>
### `f32.total_cmp`

```hd
pub fn total_cmp(self, other: f32) -> Ordering
```

The IEEE 754 total order of two values, which orders NaNs and the zeros.
See [std-num.float-total-cmp.order](spec/std/num.md#r-std-num.float-total-cmp.order).

<a id="f32.is_nan"></a>
### `f32.is_nan`

```hd
pub fn is_nan(self) -> bool
```

True when the value is NaN.
See [std-num.is-nan](spec/std/num.md#r-std-num.is-nan).

<a id="f32.is_finite"></a>
### `f32.is_finite`

```hd
pub fn is_finite(self) -> bool
```

True when the value is neither NaN nor an infinity.
See [std-num.is-finite](spec/std/num.md#r-std-num.is-finite).

<a id="f32.is_infinite"></a>
### `f32.is_infinite`

```hd
pub fn is_infinite(self) -> bool
```

True exactly for positive or negative infinity.
See [std-num.is-infinite](spec/std/num.md#r-std-num.is-infinite).

<a id="f32.to_precision"></a>
### `f32.to_precision`

```hd
pub fn to_precision(self, digits: u32) -> string
```

The value with `digits` significant digits, as `f64.to_precision` writes the same value.
See [std-num.to-precision.decl](spec/std/num.md#r-std-num.to-precision.decl).

<a id="f32.abs"></a>
### `f32.abs`

```hd
pub fn abs(self) -> f32
```

The absolute value; `-0.0` gives `0.0` and NaN stays NaN.
See [std-num.float-abs](spec/std/num.md#r-std-num.float-abs).

<a id="f32.trunc"></a>
### `f32.trunc`

```hd
pub fn trunc(self) -> f32
```

The integer part, toward zero.
See [std-num.float-round.trunc](spec/std/num.md#r-std-num.float-round.trunc).

<a id="f32.floor"></a>
### `f32.floor`

```hd
pub fn floor(self) -> f32
```

The largest integer not above the value.
See [std-num.float-round.floor](spec/std/num.md#r-std-num.float-round.floor).

<a id="f32.ceil"></a>
### `f32.ceil`

```hd
pub fn ceil(self) -> f32
```

The smallest integer not below the value.
See [std-num.float-round.ceil](spec/std/num.md#r-std-num.float-round.ceil).

<a id="f32.round"></a>
### `f32.round`

```hd
pub fn round(self) -> f32
```

The nearest integer, with a tie rounded away from zero.
See [std-num.float-round.round](spec/std/num.md#r-std-num.float-round.round).

<a id="f32.round_ties_even"></a>
### `f32.round_ties_even`

```hd
pub fn round_ties_even(self) -> f32
```

The nearest integer, with a tie rounded to the even integer.
See [std-num.float-round.ties-even](spec/std/num.md#r-std-num.float-round.ties-even).

<a id="f32.copysign"></a>
### `f32.copysign`

```hd
pub fn copysign(self, sign: f32) -> f32
```

The magnitude of this value with the sign of `sign`.
See [std-num.float-copysign](spec/std/num.md#r-std-num.float-copysign).

<a id="f32.sqrt"></a>
### `f32.sqrt`

```hd
pub fn sqrt(self) -> f32
```

The correctly rounded square root; a negative value gives NaN.
See [std-num.float-sqrt](spec/std/num.md#r-std-num.float-sqrt).

<a id="f32.min"></a>
### `f32.min`

```hd
pub fn min(self, other: f32) -> f32
```

The smaller input, returning the numeric input when the other is NaN.
See [std-num.float-min.value](spec/std/num.md#r-std-num.float-min.value).

<a id="f32.max"></a>
### `f32.max`

```hd
pub fn max(self, other: f32) -> f32
```

The larger input, returning the numeric input when the other is NaN.
See [std-num.float-max.value](spec/std/num.md#r-std-num.float-max.value).

<a id="f32.sin"></a>
### `f32.sin`

```hd
pub fn sin(self) -> f32
```

The sine of this angle in radians.
See [std-num.float-math.sin](spec/std/num.md#r-std-num.float-math.sin).

<a id="f32.cos"></a>
### `f32.cos`

```hd
pub fn cos(self) -> f32
```

The cosine of this angle in radians.
See [std-num.float-math.cos](spec/std/num.md#r-std-num.float-math.cos).

<a id="f32.tan"></a>
### `f32.tan`

```hd
pub fn tan(self) -> f32
```

The tangent of this angle in radians.
See [std-num.float-math.tan](spec/std/num.md#r-std-num.float-math.tan).

<a id="f32.asin"></a>
### `f32.asin`

```hd
pub fn asin(self) -> f32
```

The principal arcsine in radians.
See [std-num.float-math.asin](spec/std/num.md#r-std-num.float-math.asin).

<a id="f32.acos"></a>
### `f32.acos`

```hd
pub fn acos(self) -> f32
```

The principal arccosine in radians.
See [std-num.float-math.acos](spec/std/num.md#r-std-num.float-math.acos).

<a id="f32.atan"></a>
### `f32.atan`

```hd
pub fn atan(self) -> f32
```

The principal arctangent in radians.
See [std-num.float-math.atan](spec/std/num.md#r-std-num.float-math.atan).

<a id="f32.atan2"></a>
### `f32.atan2`

```hd
pub fn atan2(self, x: f32) -> f32
```

The four-quadrant angle of (x, self), in radians.
See [std-num.float-math.atan2](spec/std/num.md#r-std-num.float-math.atan2).

<a id="f32.sinh"></a>
### `f32.sinh`

```hd
pub fn sinh(self) -> f32
```

The hyperbolic sine.
See [std-num.float-math.sinh](spec/std/num.md#r-std-num.float-math.sinh).

<a id="f32.cosh"></a>
### `f32.cosh`

```hd
pub fn cosh(self) -> f32
```

The hyperbolic cosine.
See [std-num.float-math.cosh](spec/std/num.md#r-std-num.float-math.cosh).

<a id="f32.tanh"></a>
### `f32.tanh`

```hd
pub fn tanh(self) -> f32
```

The hyperbolic tangent.
See [std-num.float-math.tanh](spec/std/num.md#r-std-num.float-math.tanh).

<a id="f32.asinh"></a>
### `f32.asinh`

```hd
pub fn asinh(self) -> f32
```

The inverse hyperbolic sine.
See [std-num.float-math.asinh](spec/std/num.md#r-std-num.float-math.asinh).

<a id="f32.acosh"></a>
### `f32.acosh`

```hd
pub fn acosh(self) -> f32
```

The inverse hyperbolic cosine; NaN below 1.
See [std-num.float-math.acosh](spec/std/num.md#r-std-num.float-math.acosh).

<a id="f32.atanh"></a>
### `f32.atanh`

```hd
pub fn atanh(self) -> f32
```

The inverse hyperbolic tangent; NaN outside [-1, 1].
See [std-num.float-math.atanh](spec/std/num.md#r-std-num.float-math.atanh).

<a id="f32.exp"></a>
### `f32.exp`

```hd
pub fn exp(self) -> f32
```

The natural exponential.
See [std-num.float-math.exp](spec/std/num.md#r-std-num.float-math.exp).

<a id="f32.exp2"></a>
### `f32.exp2`

```hd
pub fn exp2(self) -> f32
```

Two raised to this value.
See [std-num.float-math.exp2](spec/std/num.md#r-std-num.float-math.exp2).

<a id="f32.exp_m1"></a>
### `f32.exp_m1`

```hd
pub fn exp_m1(self) -> f32
```

The natural exponential less one, accurate near zero.
See [std-num.float-math.exp-m1](spec/std/num.md#r-std-num.float-math.exp-m1).

<a id="f32.ln"></a>
### `f32.ln`

```hd
pub fn ln(self) -> f32
```

The natural logarithm.
See [std-num.float-math.ln](spec/std/num.md#r-std-num.float-math.ln).

<a id="f32.log2"></a>
### `f32.log2`

```hd
pub fn log2(self) -> f32
```

The base-two logarithm.
See [std-num.float-math.log2](spec/std/num.md#r-std-num.float-math.log2).

<a id="f32.log10"></a>
### `f32.log10`

```hd
pub fn log10(self) -> f32
```

The base-ten logarithm.
See [std-num.float-math.log10](spec/std/num.md#r-std-num.float-math.log10).

<a id="f32.ln_1p"></a>
### `f32.ln_1p`

```hd
pub fn ln_1p(self) -> f32
```

The natural logarithm of one plus this value, accurate near zero.
See [std-num.float-math.ln-1p](spec/std/num.md#r-std-num.float-math.ln-1p).

<a id="f32.cbrt"></a>
### `f32.cbrt`

```hd
pub fn cbrt(self) -> f32
```

The cube root.
See [std-num.float-math.cbrt](spec/std/num.md#r-std-num.float-math.cbrt).

<a id="f32.hypot"></a>
### `f32.hypot`

```hd
pub fn hypot(self, other: f32) -> f32
```

The length of the hypotenuse of a right triangle with legs `self` and `other`.
See [std-num.float-math.hypot](spec/std/num.md#r-std-num.float-math.hypot).

<a id="f32.mul_add"></a>
### `f32.mul_add`

```hd
pub fn mul_add(self, a: f32, b: f32) -> f32
```

`self * a + b` with one rounding.
See [std-num.float-math.mul-add](spec/std/num.md#r-std-num.float-math.mul-add).

<a id="f32.powf"></a>
### `f32.powf`

```hd
pub fn powf(self, exponent: f32) -> f32
```

This value raised to a floating-point exponent.
See [std-num.float-math.powf-musl](spec/std/num.md#r-std-num.float-math.powf-musl).

<a id="f32.powi"></a>
### `f32.powi`

```hd
pub fn powi(self, exponent: i32) -> f32
```

This value raised to a signed integer exponent.
See [std-num.float-math.powi](spec/std/num.md#r-std-num.float-math.powi).

<a id="f32.signum"></a>
### `f32.signum`

```hd
pub fn signum(self) -> f32
```

The sign as negative one, positive one, or NaN.
See [std-num.float-math.signum](spec/std/num.md#r-std-num.float-math.signum).

<a id="f32.fract"></a>
### `f32.fract`

```hd
pub fn fract(self) -> f32
```

The fractional part: the value minus its integer part, with the value's sign.
See [std-num.float-math.fract](spec/std/num.md#r-std-num.float-math.fract).

<a id="f32.recip"></a>
### `f32.recip`

```hd
pub fn recip(self) -> f32
```

The reciprocal, `1 / self`.
See [std-num.float-math.recip](spec/std/num.md#r-std-num.float-math.recip).

<a id="f32.log"></a>
### `f32.log`

```hd
pub fn log(self, base: f32) -> f32
```

The logarithm in `base`: the natural logarithm over `base`'s.
See [std-num.float-math.log](spec/std/num.md#r-std-num.float-math.log).

<a id="f32.to_degrees"></a>
### `f32.to_degrees`

```hd
pub fn to_degrees(self) -> f32
```

This angle in radians, converted to degrees.
See [std-num.float-math.to-degrees](spec/std/num.md#r-std-num.float-math.to-degrees).

<a id="f32.to_radians"></a>
### `f32.to_radians`

```hd
pub fn to_radians(self) -> f32
```

This angle in degrees, converted to radians.
See [std-num.float-math.to-radians](spec/std/num.md#r-std-num.float-math.to-radians).

<a id="f32.div_euclid"></a>
### `f32.div_euclid`

```hd
pub fn div_euclid(self, other: f32) -> f32
```

The Euclidean quotient: the truncated quotient, one step toward negative infinity when the remainder is negative.
See [std-num.float-math.div-euclid](spec/std/num.md#r-std-num.float-math.div-euclid).

<a id="f32.rem_euclid"></a>
### `f32.rem_euclid`

```hd
pub fn rem_euclid(self, other: f32) -> f32
```

The Euclidean remainder: `%`, plus the divisor's magnitude when that is negative.
See [std-num.float-math.rem-euclid](spec/std/num.md#r-std-num.float-math.rem-euclid).

<a id="f32.is_sign_negative"></a>
### `f32.is_sign_negative`

```hd
pub fn is_sign_negative(self) -> bool
```

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.
See [std-num.is-sign-negative](spec/std/num.md#r-std-num.is-sign-negative).

<a id="f32.is_sign_positive"></a>
### `f32.is_sign_positive`

```hd
pub fn is_sign_positive(self) -> bool
```

True when the sign bit is clear.
See [std-num.is-sign-positive](spec/std/num.md#r-std-num.is-sign-positive).

<a id="f32.is_normal"></a>
### `f32.is_normal`

```hd
pub fn is_normal(self) -> bool
```

True when the value is neither zero, subnormal, infinite nor NaN.
See [std-num.is-normal](spec/std/num.md#r-std-num.is-normal).

Reference: [std.num](spec/std/num.md)
