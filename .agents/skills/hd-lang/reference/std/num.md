# Module `std.num`

Numbers: the numeric traits, checked, wrapping and saturating arithmetic, and parse errors.

<a id="TryFromIntError"></a>
## `TryFromIntError`

```hd
pub struct TryFromIntError
```

An integer conversion failed because the value is outside the destination type's range.

<a id="ParseNumberError"></a>
## `ParseNumberError`

```hd
pub enum ParseNumberError:
    Empty
    InvalidDigit(position: usize)
    OutOfRange
```

Why number parsing failed: `Empty`, `InvalidDigit(position)`, or `OutOfRange`.

<a id="Num"></a>
## `Num`

```hd
pub trait Num < AnyVal & Copy & PartialOrd & Display & Add[Out = Self] & Sub[Out = Self] & Mul[
    Out = Self,
] & Div[Out = Self] & Rem[Out = Self]:
    fn zero() -> Self
    fn one() -> Self
    fn from_i64(n: i64) -> Self
```

The trait every built-in number type implements: ordered, displayable, and closed under `+`, `-`, `*`, `/`, and `%`.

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
`to_u64` and `from_u64` convert to and from `u64`, panicking with `integer-overflow` when the value does not fit.

<h3 id="Integer.max_value"><code>fn max_value() -&gt; Self</code></h3>

The greatest value this integer type can hold.

<h3 id="Integer.min_value"><code>fn min_value() -&gt; Self</code></h3>

The least value this integer type can hold.

<a id="Unsigned"></a>
## `Unsigned`

```hd
pub trait Unsigned < Integer:
    fn to_index(self) -> usize
```

The trait the built-in unsigned integer types implement: `Integer` plus the conversion an index takes.

<h3 id="Unsigned.to_index"><code>fn to_index(self) -&gt; usize</code></h3>

The value as a list index: itself on `usize`, widened from a narrower
type, and `usize`'s greatest value for a `u64` past it, which no list reaches.

<a id="Float"></a>
## `Float`

```hd
pub trait Float < Num & PartialOrd & Neg[Out = Self]:
    fn sqrt(self) -> Self
    fn sin(self) -> Self
    fn cos(self) -> Self
    fn tan(self) -> Self
    fn atan2(self, x: Self) -> Self
    fn exp(self) -> Self
    fn ln(self) -> Self
    fn powf(self, exponent: Self) -> Self
    fn abs(self) -> Self
    fn floor(self) -> Self
    fn hypot(self, other: Self) -> Self
    fn from_f64(value: f64) -> Self
    fn to_f64(self) -> f64
```

Generic math and conversions for the built-in floating-point types.

<h3 id="Float.sqrt"><code>fn sqrt(self) -&gt; Self</code></h3>

The square root, as on the concrete floating-point type.

<h3 id="Float.sin"><code>fn sin(self) -&gt; Self</code></h3>

The sine, as on the concrete floating-point type.

<h3 id="Float.cos"><code>fn cos(self) -&gt; Self</code></h3>

The cosine, as on the concrete floating-point type.

<h3 id="Float.tan"><code>fn tan(self) -&gt; Self</code></h3>

The tangent, as on the concrete floating-point type.

<h3 id="Float.atan2"><code>fn atan2(self, x: Self) -&gt; Self</code></h3>

The four-quadrant angle of `(self, x)`, as on the concrete type.

<h3 id="Float.exp"><code>fn exp(self) -&gt; Self</code></h3>

The natural exponential, as on the concrete floating-point type.

<h3 id="Float.ln"><code>fn ln(self) -&gt; Self</code></h3>

The natural logarithm, as on the concrete floating-point type.

<h3 id="Float.powf"><code>fn powf(self, exponent: Self) -&gt; Self</code></h3>

Floating-point power, as on the concrete floating-point type.

<h3 id="Float.abs"><code>fn abs(self) -&gt; Self</code></h3>

The magnitude, as on the concrete floating-point type.

<h3 id="Float.floor"><code>fn floor(self) -&gt; Self</code></h3>

The largest whole value not above `self`, as on the concrete type.

<h3 id="Float.hypot"><code>fn hypot(self, other: Self) -&gt; Self</code></h3>

The magnitude of the pair without overflowing its intermediate squares.

<h3 id="Float.from_f64"><code>fn from_f64(value: f64) -&gt; Self</code></h3>

The nearest value to `value`; f64 retains its value.

<h3 id="Float.to_f64"><code>fn to_f64(self) -&gt; f64</code></h3>

This value as f64, exactly for both floating-point widths.

<a id="N"></a>
## `N`

```hd
impl[N < Integer] N
```

<h3 id="N.checked_add"><code>pub fn checked_add(self, other: N) -&gt; N?</code></h3>

The sum, or `.None` when it is out of the type's range.

<h3 id="N.checked_sub"><code>pub fn checked_sub(self, other: N) -&gt; N?</code></h3>

The difference, or `.None` when it is out of the type's range.

<h3 id="N.checked_mul"><code>pub fn checked_mul(self, other: N) -&gt; N?</code></h3>

The product, or `.None` when it is out of the type's range.

<h3 id="N.checked_div"><code>pub fn checked_div(self, other: N) -&gt; N?</code></h3>

The quotient, or `.None` for a zero divisor or the one overflowing case.

<h3 id="N.wrapping_add"><code>pub fn wrapping_add(self, other: N) -&gt; N</code></h3>

The sum, wrapping around the type's range.

<h3 id="N.wrapping_sub"><code>pub fn wrapping_sub(self, other: N) -&gt; N</code></h3>

The difference, wrapping around the type's range.

<h3 id="N.wrapping_mul"><code>pub fn wrapping_mul(self, other: N) -&gt; N</code></h3>

The product, wrapping around the type's range.

<h3 id="N.saturating_add"><code>pub fn saturating_add(self, other: N) -&gt; N</code></h3>

The sum, capped at the type's largest or smallest value.

<h3 id="N.saturating_sub"><code>pub fn saturating_sub(self, other: N) -&gt; N</code></h3>

The difference, capped at the type's largest or smallest value.

<h3 id="N.count_ones"><code>pub fn count_ones(self) -&gt; u32</code></h3>

The number of one bits in the value.

<h3 id="N.leading_zeros"><code>pub fn leading_zeros(self) -&gt; u32</code></h3>

The number of zero bits before the value's first one bit.

<h3 id="N.trailing_zeros"><code>pub fn trailing_zeros(self) -&gt; u32</code></h3>

The number of zero bits after the value's last one bit, or its width for zero.

<h3 id="N.rotate_left"><code>pub fn rotate_left(self, count: u32) -&gt; N</code></h3>

The bits rotated `count` places toward the most significant bit.

<h3 id="N.rotate_right"><code>pub fn rotate_right(self, count: u32) -&gt; N</code></h3>

The bits rotated `count` places toward the least significant bit.

<h3 id="N.pow"><code>pub fn pow(self, exp: u32) -&gt; N</code></h3>

The value raised to the power `exp`; `exp` of 0 gives 1.

<h3 id="N.checked_neg"><code>pub fn checked_neg(self) -&gt; N?</code></h3>

The negation, or `.None` when it is out of the type's range.

<h3 id="N.checked_rem"><code>pub fn checked_rem(self, other: N) -&gt; N?</code></h3>

The remainder, or `.None` for a zero divisor.

<h3 id="N.checked_pow"><code>pub fn checked_pow(self, exp: u32) -&gt; N?</code></h3>

The value raised to the power `exp`, or `.None` when it is out of the type's range.

<h3 id="N.checked_shl"><code>pub fn checked_shl(self, count: u32) -&gt; N?</code></h3>

The value shifted left by `count`, or `.None` when `count` is not below the bit width.

<h3 id="N.saturating_mul"><code>pub fn saturating_mul(self, other: N) -&gt; N</code></h3>

The product, capped at the type's largest or smallest value.

<h3 id="N.overflowing_add"><code>pub fn overflowing_add(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped sum, and whether it wrapped.

<h3 id="N.overflowing_sub"><code>pub fn overflowing_sub(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped difference, and whether it wrapped.

<h3 id="N.overflowing_mul"><code>pub fn overflowing_mul(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped product, and whether it wrapped.

<h3 id="N.overflowing_div"><code>pub fn overflowing_div(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped quotient, and whether it wrapped; a zero divisor panics as `/` does.

<h3 id="N.overflowing_rem"><code>pub fn overflowing_rem(self, other: N) -&gt; (N, bool)</code></h3>

The remainder, and `false`; a zero divisor panics as `%` does.

<h3 id="N.overflowing_neg"><code>pub fn overflowing_neg(self) -&gt; (N, bool)</code></h3>

The wrapped negation, and whether it wrapped.

<h3 id="N.overflowing_shl"><code>pub fn overflowing_shl(self, count: u32) -&gt; (N, bool)</code></h3>

The value shifted left by `count` modulo the bit width, and whether `count` reached the width.

<h3 id="N.overflowing_shr"><code>pub fn overflowing_shr(self, count: u32) -&gt; (N, bool)</code></h3>

The value shifted right by `count` modulo the bit width, and whether `count` reached the width.

<h3 id="N.overflowing_pow"><code>pub fn overflowing_pow(self, exp: u32) -&gt; (N, bool)</code></h3>

The value raised to the power `exp`, wrapped, and whether any step wrapped.

<h3 id="N.overflowing_div_euclid"><code>pub fn overflowing_div_euclid(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped Euclidean quotient, and whether it wrapped.

<h3 id="N.overflowing_rem_euclid"><code>pub fn overflowing_rem_euclid(self, other: N) -&gt; (N, bool)</code></h3>

The Euclidean remainder, and `false`.

<h3 id="N.count_zeros"><code>pub fn count_zeros(self) -&gt; u32</code></h3>

The number of zero bits in the value.

<h3 id="N.leading_ones"><code>pub fn leading_ones(self) -&gt; u32</code></h3>

The number of one bits before the value's first zero bit.

<h3 id="N.trailing_ones"><code>pub fn trailing_ones(self) -&gt; u32</code></h3>

The number of one bits after the value's last zero bit.

<h3 id="N.swap_bytes"><code>pub fn swap_bytes(self) -&gt; N</code></h3>

The value with its bytes in reverse order.

<h3 id="N.reverse_bits"><code>pub fn reverse_bits(self) -&gt; N</code></h3>

The value with its bits in reverse order.

<h3 id="N.to_le_bytes"><code>pub fn to_le_bytes(self) -&gt; List[u8]</code></h3>

The value's two's-complement bytes, least significant first.

<h3 id="N.to_be_bytes"><code>pub fn to_be_bytes(self) -&gt; List[u8]</code></h3>

The value's two's-complement bytes, most significant first.

<h3 id="N.from_le_bytes"><code>pub fn from_le_bytes(bytes: List[u8]) -&gt; N</code></h3>

The integer whose two's-complement bytes, least significant first, are `bytes`.

<h3 id="N.from_be_bytes"><code>pub fn from_be_bytes(bytes: List[u8]) -&gt; N</code></h3>

The integer whose two's-complement bytes, most significant first, are `bytes`.

<h3 id="N.ilog2"><code>pub fn ilog2(self) -&gt; u32</code></h3>

The base-2 logarithm, rounded down; a value that is not positive panics.

<h3 id="N.ilog10"><code>pub fn ilog10(self) -&gt; u32</code></h3>

The base-10 logarithm, rounded down; a value that is not positive panics.

<h3 id="N.isqrt"><code>pub fn isqrt(self) -&gt; N</code></h3>

The square root, rounded down; a negative value panics.

<h3 id="N.div_ceil"><code>pub fn div_ceil(self, other: N) -&gt; N</code></h3>

The quotient rounded toward positive infinity; a zero divisor panics as `/` does.

<h3 id="N.div_euclid"><code>pub fn div_euclid(self, other: N) -&gt; N</code></h3>

The Euclidean quotient: the `q` with `self == q * other + r` and `0 <= r < |other|`.

<h3 id="N.rem_euclid"><code>pub fn rem_euclid(self, other: N) -&gt; N</code></h3>

The Euclidean remainder, never negative; a zero divisor panics as `%` does.

<h3 id="N.midpoint"><code>pub fn midpoint(self, other: N) -&gt; N</code></h3>

The average of the two values, rounded toward zero, without overflow.

<h3 id="N.to_radix"><code>pub fn to_radix(self, radix: u32) -&gt; string</code></h3>

The value's digits in `radix` (2 to 36), lowercase, with a leading `-` when negative.

<h3 id="N.parse_radix"><code>pub fn parse_radix(text: string, radix: u32) -&gt; Result[N, ParseNumberError]</code></h3>

Reads `text` as an integer in `radix` (2 to 36), or the first error.

<a id="i8"></a>
## `i8`

```hd
impl i8
```

<h3 id="i8.abs_diff"><code>pub fn abs_diff(self, other: i8) -&gt; u8</code></h3>

The absolute difference of the two values.

<h3 id="i8.abs"><code>pub fn abs(self) -&gt; i8</code></h3>

The absolute value; the minimum value overflows as `-self` does.

<h3 id="i8.checked_abs"><code>pub fn checked_abs(self) -&gt; i8?</code></h3>

The absolute value, or `.None` for the minimum value.

<h3 id="i8.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i8, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.

<h3 id="i8.signum"><code>pub fn signum(self) -&gt; i8</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.

<h3 id="i8.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.

<h3 id="i8.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.

<h3 id="i8.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u8</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.

<a id="i16"></a>
## `i16`

```hd
impl i16
```

<h3 id="i16.abs_diff"><code>pub fn abs_diff(self, other: i16) -&gt; u16</code></h3>

The absolute difference of the two values.

<h3 id="i16.abs"><code>pub fn abs(self) -&gt; i16</code></h3>

The absolute value; the minimum value overflows as `-self` does.

<h3 id="i16.checked_abs"><code>pub fn checked_abs(self) -&gt; i16?</code></h3>

The absolute value, or `.None` for the minimum value.

<h3 id="i16.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i16, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.

<h3 id="i16.signum"><code>pub fn signum(self) -&gt; i16</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.

<h3 id="i16.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.

<h3 id="i16.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.

<h3 id="i16.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u16</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.

<a id="i32"></a>
## `i32`

```hd
impl i32
```

<h3 id="i32.abs_diff"><code>pub fn abs_diff(self, other: i32) -&gt; u32</code></h3>

The absolute difference of the two values.

<h3 id="i32.abs"><code>pub fn abs(self) -&gt; i32</code></h3>

The absolute value; the minimum value overflows as `-self` does.

<h3 id="i32.checked_abs"><code>pub fn checked_abs(self) -&gt; i32?</code></h3>

The absolute value, or `.None` for the minimum value.

<h3 id="i32.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i32, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.

<h3 id="i32.signum"><code>pub fn signum(self) -&gt; i32</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.

<h3 id="i32.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.

<h3 id="i32.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.

<h3 id="i32.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u32</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.

<a id="i64"></a>
## `i64`

```hd
impl i64
```

<h3 id="i64.abs_diff"><code>pub fn abs_diff(self, other: i64) -&gt; u64</code></h3>

The absolute difference of the two values.

<h3 id="i64.abs"><code>pub fn abs(self) -&gt; i64</code></h3>

The absolute value; the minimum value overflows as `-self` does.

<h3 id="i64.checked_abs"><code>pub fn checked_abs(self) -&gt; i64?</code></h3>

The absolute value, or `.None` for the minimum value.

<h3 id="i64.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i64, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.

<h3 id="i64.signum"><code>pub fn signum(self) -&gt; i64</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.

<h3 id="i64.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.

<h3 id="i64.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.

<h3 id="i64.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u64</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.

<a id="u8"></a>
## `u8`

```hd
impl u8
```

<h3 id="u8.widening_mul"><code>pub fn widening_mul(self, other: u8) -&gt; (u8, u8)</code></h3>

The exact product, as (low, high) words of this width.

<h3 id="u8.abs_diff"><code>pub fn abs_diff(self, other: u8) -&gt; u8</code></h3>

The absolute difference of the two values.

<h3 id="u8.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.

<h3 id="u8.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u8</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.

<a id="u16"></a>
## `u16`

```hd
impl u16
```

<h3 id="u16.widening_mul"><code>pub fn widening_mul(self, other: u16) -&gt; (u16, u16)</code></h3>

The exact product, as (low, high) words of this width.

<h3 id="u16.abs_diff"><code>pub fn abs_diff(self, other: u16) -&gt; u16</code></h3>

The absolute difference of the two values.

<h3 id="u16.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.

<h3 id="u16.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u16</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.

<a id="u32"></a>
## `u32`

```hd
impl u32
```

<h3 id="u32.widening_mul"><code>pub fn widening_mul(self, other: u32) -&gt; (u32, u32)</code></h3>

The exact product, as (low, high) words of this width.

<h3 id="u32.abs_diff"><code>pub fn abs_diff(self, other: u32) -&gt; u32</code></h3>

The absolute difference of the two values.

<h3 id="u32.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.

<h3 id="u32.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u32</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.

<a id="usize"></a>
## `usize`

```hd
impl usize
```

<h3 id="usize.widening_mul"><code>pub fn widening_mul(self, other: usize) -&gt; (usize, usize)</code></h3>

The exact product, as (low, high) words of this width.

<h3 id="usize.abs_diff"><code>pub fn abs_diff(self, other: usize) -&gt; usize</code></h3>

The absolute difference of the two values.

<h3 id="usize.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.

<h3 id="usize.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; usize</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.

<a id="u64"></a>
## `u64`

```hd
impl u64
```

<h3 id="u64.widening_mul"><code>pub fn widening_mul(self, other: u64) -&gt; (u64, u64)</code></h3>

The exact product, as (low, high) words of this width.

<h3 id="u64.abs_diff"><code>pub fn abs_diff(self, other: u64) -&gt; u64</code></h3>

The absolute difference of the two values.

<h3 id="u64.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.

<h3 id="u64.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u64</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.

<a id="f64"></a>
## `f64`

```hd
impl f64
```

<h3 id="f64.to_bits"><code>pub fn to_bits(self) -&gt; u64</code></h3>

The IEEE 754 bit pattern of the value.

<h3 id="f64.from_bits"><code>pub fn from_bits(bits: u64) -&gt; f64</code></h3>

The value whose IEEE 754 bit pattern is `bits`.

<h3 id="f64.pi"><code>pub fn pi() -&gt; f64</code></h3>

The circle constant pi, rounded to binary64.

<h3 id="f64.e"><code>pub fn e() -&gt; f64</code></h3>

Euler's number, rounded to binary64.

<h3 id="f64.total_cmp"><code>pub fn total_cmp(self, other: f64) -&gt; Ordering</code></h3>

The IEEE 754 total order of two values, which orders NaNs and the zeros.

<h3 id="f64.is_nan"><code>pub fn is_nan(self) -&gt; bool</code></h3>

True when the value is NaN.

<h3 id="f64.is_finite"><code>pub fn is_finite(self) -&gt; bool</code></h3>

True when the value is neither NaN nor an infinity.

<h3 id="f64.is_infinite"><code>pub fn is_infinite(self) -&gt; bool</code></h3>

True exactly for positive or negative infinity.

<h3 id="f64.to_fixed"><code>pub fn to_fixed(self, digits: usize) -&gt; string</code></h3>

The value in fixed-point text with `digits` digits after the point.

<h3 id="f64.to_precision"><code>pub fn to_precision(self, digits: u32) -&gt; string</code></h3>

The value rounded to `digits` significant digits, in JavaScript's `toPrecision` text.

<h3 id="f64.abs"><code>pub fn abs(self) -&gt; f64</code></h3>

The absolute value; `-0.0` gives `0.0` and NaN stays NaN.

<h3 id="f64.trunc"><code>pub fn trunc(self) -&gt; f64</code></h3>

The integer part, toward zero.

<h3 id="f64.floor"><code>pub fn floor(self) -&gt; f64</code></h3>

The largest integer not above the value.

<h3 id="f64.ceil"><code>pub fn ceil(self) -&gt; f64</code></h3>

The smallest integer not below the value.

<h3 id="f64.round"><code>pub fn round(self) -&gt; f64</code></h3>

The nearest integer, with a tie rounded away from zero.

<h3 id="f64.round_ties_even"><code>pub fn round_ties_even(self) -&gt; f64</code></h3>

The nearest integer, with a tie rounded to the even integer.

<h3 id="f64.copysign"><code>pub fn copysign(self, sign: f64) -&gt; f64</code></h3>

The magnitude of this value with the sign of `sign`.

<h3 id="f64.sqrt"><code>pub fn sqrt(self) -&gt; f64</code></h3>

The correctly rounded square root; a negative value gives NaN.

<h3 id="f64.min"><code>pub fn min(self, other: f64) -&gt; f64</code></h3>

The smaller input, returning the numeric input when the other is NaN.

<h3 id="f64.max"><code>pub fn max(self, other: f64) -&gt; f64</code></h3>

The larger input, returning the numeric input when the other is NaN.

<h3 id="f64.sin"><code>pub fn sin(self) -&gt; f64</code></h3>

The sine of this angle in radians.

<h3 id="f64.cos"><code>pub fn cos(self) -&gt; f64</code></h3>

The cosine of this angle in radians.

<h3 id="f64.tan"><code>pub fn tan(self) -&gt; f64</code></h3>

The tangent of this angle in radians.

<h3 id="f64.asin"><code>pub fn asin(self) -&gt; f64</code></h3>

The principal arcsine in radians.

<h3 id="f64.acos"><code>pub fn acos(self) -&gt; f64</code></h3>

The principal arccosine in radians.

<h3 id="f64.atan"><code>pub fn atan(self) -&gt; f64</code></h3>

The principal arctangent in radians.

<h3 id="f64.atan2"><code>pub fn atan2(self, x: f64) -&gt; f64</code></h3>

The four-quadrant angle of (x, self), in radians.

<h3 id="f64.sinh"><code>pub fn sinh(self) -&gt; f64</code></h3>

The hyperbolic sine.

<h3 id="f64.cosh"><code>pub fn cosh(self) -&gt; f64</code></h3>

The hyperbolic cosine.

<h3 id="f64.tanh"><code>pub fn tanh(self) -&gt; f64</code></h3>

The hyperbolic tangent.

<h3 id="f64.asinh"><code>pub fn asinh(self) -&gt; f64</code></h3>

The inverse hyperbolic sine.

<h3 id="f64.acosh"><code>pub fn acosh(self) -&gt; f64</code></h3>

The inverse hyperbolic cosine; NaN below 1.

<h3 id="f64.atanh"><code>pub fn atanh(self) -&gt; f64</code></h3>

The inverse hyperbolic tangent; NaN outside [-1, 1].

<h3 id="f64.exp"><code>pub fn exp(self) -&gt; f64</code></h3>

The natural exponential.

<h3 id="f64.exp2"><code>pub fn exp2(self) -&gt; f64</code></h3>

Two raised to this value.

<h3 id="f64.exp_m1"><code>pub fn exp_m1(self) -&gt; f64</code></h3>

The natural exponential less one, accurate near zero.

<h3 id="f64.ln"><code>pub fn ln(self) -&gt; f64</code></h3>

The natural logarithm.

<h3 id="f64.log2"><code>pub fn log2(self) -&gt; f64</code></h3>

The base-two logarithm.

<h3 id="f64.log10"><code>pub fn log10(self) -&gt; f64</code></h3>

The base-ten logarithm.

<h3 id="f64.ln_1p"><code>pub fn ln_1p(self) -&gt; f64</code></h3>

The natural logarithm of one plus this value, accurate near zero.

<h3 id="f64.cbrt"><code>pub fn cbrt(self) -&gt; f64</code></h3>

The cube root.

<h3 id="f64.hypot"><code>pub fn hypot(self, other: f64) -&gt; f64</code></h3>

The length of the hypotenuse of a right triangle with legs `self` and `other`.

<h3 id="f64.mul_add"><code>pub fn mul_add(self, a: f64, b: f64) -&gt; f64</code></h3>

`self * a + b` with one rounding.

<h3 id="f64.powf"><code>pub fn powf(self, exponent: f64) -&gt; f64</code></h3>

This value raised to a floating-point exponent.

<h3 id="f64.powi"><code>pub fn powi(self, exponent: i32) -&gt; f64</code></h3>

This value raised to a signed integer exponent.

<h3 id="f64.signum"><code>pub fn signum(self) -&gt; f64</code></h3>

The sign as negative one, positive one, or NaN.

<h3 id="f64.fract"><code>pub fn fract(self) -&gt; f64</code></h3>

The fractional part: the value minus its integer part, with the value's sign.

<h3 id="f64.recip"><code>pub fn recip(self) -&gt; f64</code></h3>

The reciprocal, `1 / self`.

<h3 id="f64.log"><code>pub fn log(self, base: f64) -&gt; f64</code></h3>

The logarithm in `base`: the natural logarithm over `base`'s.

<h3 id="f64.to_degrees"><code>pub fn to_degrees(self) -&gt; f64</code></h3>

This angle in radians, converted to degrees.

<h3 id="f64.to_radians"><code>pub fn to_radians(self) -&gt; f64</code></h3>

This angle in degrees, converted to radians.

<h3 id="f64.div_euclid"><code>pub fn div_euclid(self, other: f64) -&gt; f64</code></h3>

The Euclidean quotient: the truncated quotient, one step toward negative infinity when the remainder is negative.

<h3 id="f64.rem_euclid"><code>pub fn rem_euclid(self, other: f64) -&gt; f64</code></h3>

The Euclidean remainder: `%`, plus the divisor's magnitude when that is negative.

<h3 id="f64.is_sign_negative"><code>pub fn is_sign_negative(self) -&gt; bool</code></h3>

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.

<h3 id="f64.is_sign_positive"><code>pub fn is_sign_positive(self) -&gt; bool</code></h3>

True when the sign bit is clear.

<h3 id="f64.is_normal"><code>pub fn is_normal(self) -&gt; bool</code></h3>

True when the value is neither zero, subnormal, infinite nor NaN.

<a id="f32"></a>
## `f32`

```hd
impl f32
```

<h3 id="f32.to_bits"><code>pub fn to_bits(self) -&gt; u32</code></h3>

The IEEE 754 bit pattern of the value.

<h3 id="f32.from_bits"><code>pub fn from_bits(bits: u32) -&gt; f32</code></h3>

The value whose IEEE 754 bit pattern is `bits`.

<h3 id="f32.pi"><code>pub fn pi() -&gt; f32</code></h3>

The circle constant pi, rounded to binary32.

<h3 id="f32.e"><code>pub fn e() -&gt; f32</code></h3>

Euler's number, rounded to binary32.

<h3 id="f32.total_cmp"><code>pub fn total_cmp(self, other: f32) -&gt; Ordering</code></h3>

The IEEE 754 total order of two values, which orders NaNs and the zeros.

<h3 id="f32.is_nan"><code>pub fn is_nan(self) -&gt; bool</code></h3>

True when the value is NaN.

<h3 id="f32.is_finite"><code>pub fn is_finite(self) -&gt; bool</code></h3>

True when the value is neither NaN nor an infinity.

<h3 id="f32.is_infinite"><code>pub fn is_infinite(self) -&gt; bool</code></h3>

True exactly for positive or negative infinity.

<h3 id="f32.to_precision"><code>pub fn to_precision(self, digits: u32) -&gt; string</code></h3>

The value with `digits` significant digits, as `f64.to_precision` writes the same value.

<h3 id="f32.abs"><code>pub fn abs(self) -&gt; f32</code></h3>

The absolute value; `-0.0` gives `0.0` and NaN stays NaN.

<h3 id="f32.trunc"><code>pub fn trunc(self) -&gt; f32</code></h3>

The integer part, toward zero.

<h3 id="f32.floor"><code>pub fn floor(self) -&gt; f32</code></h3>

The largest integer not above the value.

<h3 id="f32.ceil"><code>pub fn ceil(self) -&gt; f32</code></h3>

The smallest integer not below the value.

<h3 id="f32.round"><code>pub fn round(self) -&gt; f32</code></h3>

The nearest integer, with a tie rounded away from zero.

<h3 id="f32.round_ties_even"><code>pub fn round_ties_even(self) -&gt; f32</code></h3>

The nearest integer, with a tie rounded to the even integer.

<h3 id="f32.copysign"><code>pub fn copysign(self, sign: f32) -&gt; f32</code></h3>

The magnitude of this value with the sign of `sign`.

<h3 id="f32.sqrt"><code>pub fn sqrt(self) -&gt; f32</code></h3>

The correctly rounded square root; a negative value gives NaN.

<h3 id="f32.min"><code>pub fn min(self, other: f32) -&gt; f32</code></h3>

The smaller input, returning the numeric input when the other is NaN.

<h3 id="f32.max"><code>pub fn max(self, other: f32) -&gt; f32</code></h3>

The larger input, returning the numeric input when the other is NaN.

<h3 id="f32.sin"><code>pub fn sin(self) -&gt; f32</code></h3>

The sine of this angle in radians.

<h3 id="f32.cos"><code>pub fn cos(self) -&gt; f32</code></h3>

The cosine of this angle in radians.

<h3 id="f32.tan"><code>pub fn tan(self) -&gt; f32</code></h3>

The tangent of this angle in radians.

<h3 id="f32.asin"><code>pub fn asin(self) -&gt; f32</code></h3>

The principal arcsine in radians.

<h3 id="f32.acos"><code>pub fn acos(self) -&gt; f32</code></h3>

The principal arccosine in radians.

<h3 id="f32.atan"><code>pub fn atan(self) -&gt; f32</code></h3>

The principal arctangent in radians.

<h3 id="f32.atan2"><code>pub fn atan2(self, x: f32) -&gt; f32</code></h3>

The four-quadrant angle of (x, self), in radians.

<h3 id="f32.sinh"><code>pub fn sinh(self) -&gt; f32</code></h3>

The hyperbolic sine.

<h3 id="f32.cosh"><code>pub fn cosh(self) -&gt; f32</code></h3>

The hyperbolic cosine.

<h3 id="f32.tanh"><code>pub fn tanh(self) -&gt; f32</code></h3>

The hyperbolic tangent.

<h3 id="f32.asinh"><code>pub fn asinh(self) -&gt; f32</code></h3>

The inverse hyperbolic sine.

<h3 id="f32.acosh"><code>pub fn acosh(self) -&gt; f32</code></h3>

The inverse hyperbolic cosine; NaN below 1.

<h3 id="f32.atanh"><code>pub fn atanh(self) -&gt; f32</code></h3>

The inverse hyperbolic tangent; NaN outside [-1, 1].

<h3 id="f32.exp"><code>pub fn exp(self) -&gt; f32</code></h3>

The natural exponential.

<h3 id="f32.exp2"><code>pub fn exp2(self) -&gt; f32</code></h3>

Two raised to this value.

<h3 id="f32.exp_m1"><code>pub fn exp_m1(self) -&gt; f32</code></h3>

The natural exponential less one, accurate near zero.

<h3 id="f32.ln"><code>pub fn ln(self) -&gt; f32</code></h3>

The natural logarithm.

<h3 id="f32.log2"><code>pub fn log2(self) -&gt; f32</code></h3>

The base-two logarithm.

<h3 id="f32.log10"><code>pub fn log10(self) -&gt; f32</code></h3>

The base-ten logarithm.

<h3 id="f32.ln_1p"><code>pub fn ln_1p(self) -&gt; f32</code></h3>

The natural logarithm of one plus this value, accurate near zero.

<h3 id="f32.cbrt"><code>pub fn cbrt(self) -&gt; f32</code></h3>

The cube root.

<h3 id="f32.hypot"><code>pub fn hypot(self, other: f32) -&gt; f32</code></h3>

The length of the hypotenuse of a right triangle with legs `self` and `other`.

<h3 id="f32.mul_add"><code>pub fn mul_add(self, a: f32, b: f32) -&gt; f32</code></h3>

`self * a + b` with one rounding.

<h3 id="f32.powf"><code>pub fn powf(self, exponent: f32) -&gt; f32</code></h3>

This value raised to a floating-point exponent.

<h3 id="f32.powi"><code>pub fn powi(self, exponent: i32) -&gt; f32</code></h3>

This value raised to a signed integer exponent.

<h3 id="f32.signum"><code>pub fn signum(self) -&gt; f32</code></h3>

The sign as negative one, positive one, or NaN.

<h3 id="f32.fract"><code>pub fn fract(self) -&gt; f32</code></h3>

The fractional part: the value minus its integer part, with the value's sign.

<h3 id="f32.recip"><code>pub fn recip(self) -&gt; f32</code></h3>

The reciprocal, `1 / self`.

<h3 id="f32.log"><code>pub fn log(self, base: f32) -&gt; f32</code></h3>

The logarithm in `base`: the natural logarithm over `base`'s.

<h3 id="f32.to_degrees"><code>pub fn to_degrees(self) -&gt; f32</code></h3>

This angle in radians, converted to degrees.

<h3 id="f32.to_radians"><code>pub fn to_radians(self) -&gt; f32</code></h3>

This angle in degrees, converted to radians.

<h3 id="f32.div_euclid"><code>pub fn div_euclid(self, other: f32) -&gt; f32</code></h3>

The Euclidean quotient: the truncated quotient, one step toward negative infinity when the remainder is negative.

<h3 id="f32.rem_euclid"><code>pub fn rem_euclid(self, other: f32) -&gt; f32</code></h3>

The Euclidean remainder: `%`, plus the divisor's magnitude when that is negative.

<h3 id="f32.is_sign_negative"><code>pub fn is_sign_negative(self) -&gt; bool</code></h3>

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.

<h3 id="f32.is_sign_positive"><code>pub fn is_sign_positive(self) -&gt; bool</code></h3>

True when the sign bit is clear.

<h3 id="f32.is_normal"><code>pub fn is_normal(self) -&gt; bool</code></h3>

True when the value is neither zero, subnormal, infinite nor NaN.

Reference: [std.num](https://herringtondarkholme.github.io/hd-lang/std/num.html)
