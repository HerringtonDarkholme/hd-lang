# Module `std.num`

Numbers: the numeric traits, checked, wrapping and saturating arithmetic, and parse errors.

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
See [std-num.unsigned.trait](spec/std/num.md#r-std-num.unsigned.trait).

<h3 id="Unsigned.to_index"><code>fn to_index(self) -&gt; usize</code></h3>

The value as a list index: itself on `usize`, widened from a narrower
type, and `usize`'s greatest value for a `u64` past it, which no list reaches.
See [std-num.unsigned.to-index](spec/std/num.md#r-std-num.unsigned.to-index).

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
See [trait.num.float](spec/lang/09-traits.md#r-trait.num.float).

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

<h3 id="N.checked_add"><code>pub fn checked_add(self, other: N) -&gt; N?</code></h3>

The sum, or `.None` when it is out of the type's range.
See [std-num.checked.add](spec/std/num.md#r-std-num.checked.add).

<h3 id="N.checked_sub"><code>pub fn checked_sub(self, other: N) -&gt; N?</code></h3>

The difference, or `.None` when it is out of the type's range.
See [std-num.checked.sub](spec/std/num.md#r-std-num.checked.sub).

<h3 id="N.checked_mul"><code>pub fn checked_mul(self, other: N) -&gt; N?</code></h3>

The product, or `.None` when it is out of the type's range.
See [std-num.checked.mul](spec/std/num.md#r-std-num.checked.mul).

<h3 id="N.checked_div"><code>pub fn checked_div(self, other: N) -&gt; N?</code></h3>

The quotient, or `.None` for a zero divisor or the one overflowing case.
See [std-num.checked.div](spec/std/num.md#r-std-num.checked.div).

<h3 id="N.wrapping_add"><code>pub fn wrapping_add(self, other: N) -&gt; N</code></h3>

The sum, wrapping around the type's range.
See [std-num.wrapping.add](spec/std/num.md#r-std-num.wrapping.add).

<h3 id="N.wrapping_sub"><code>pub fn wrapping_sub(self, other: N) -&gt; N</code></h3>

The difference, wrapping around the type's range.
See [std-num.wrapping.sub](spec/std/num.md#r-std-num.wrapping.sub).

<h3 id="N.wrapping_mul"><code>pub fn wrapping_mul(self, other: N) -&gt; N</code></h3>

The product, wrapping around the type's range.
See [std-num.wrapping.mul](spec/std/num.md#r-std-num.wrapping.mul).

<h3 id="N.saturating_add"><code>pub fn saturating_add(self, other: N) -&gt; N</code></h3>

The sum, capped at the type's largest or smallest value.
See [std-num.saturating.add](spec/std/num.md#r-std-num.saturating.add).

<h3 id="N.saturating_sub"><code>pub fn saturating_sub(self, other: N) -&gt; N</code></h3>

The difference, capped at the type's largest or smallest value.
See [std-num.saturating.sub](spec/std/num.md#r-std-num.saturating.sub).

<h3 id="N.count_ones"><code>pub fn count_ones(self) -&gt; u32</code></h3>

The number of one bits in the value.
See [std-num.bits.count-ones-u32](spec/std/num.md#r-std-num.bits.count-ones-u32).

<h3 id="N.leading_zeros"><code>pub fn leading_zeros(self) -&gt; u32</code></h3>

The number of zero bits before the value's first one bit.
See [std-num.bits.leading-zeros-u32](spec/std/num.md#r-std-num.bits.leading-zeros-u32).

<h3 id="N.trailing_zeros"><code>pub fn trailing_zeros(self) -&gt; u32</code></h3>

The number of zero bits after the value's last one bit, or its width for zero.
See [std-num.bits.trailing-zeros-u32](spec/std/num.md#r-std-num.bits.trailing-zeros-u32).

<h3 id="N.rotate_left"><code>pub fn rotate_left(self, count: u32) -&gt; N</code></h3>

The bits rotated `count` places toward the most significant bit.
See [std-num.rotate.left](spec/std/num.md#r-std-num.rotate.left).

<h3 id="N.rotate_right"><code>pub fn rotate_right(self, count: u32) -&gt; N</code></h3>

The bits rotated `count` places toward the least significant bit.
See [std-num.rotate.right](spec/std/num.md#r-std-num.rotate.right).

<h3 id="N.pow"><code>pub fn pow(self, exp: u32) -&gt; N</code></h3>

The value raised to the power `exp`; `exp` of 0 gives 1.
See [std-num.pow.value](spec/std/num.md#r-std-num.pow.value).

<h3 id="N.checked_neg"><code>pub fn checked_neg(self) -&gt; N?</code></h3>

The negation, or `.None` when it is out of the type's range.
See [std-num.checked.neg](spec/std/num.md#r-std-num.checked.neg).

<h3 id="N.checked_rem"><code>pub fn checked_rem(self, other: N) -&gt; N?</code></h3>

The remainder, or `.None` for a zero divisor.
See [std-num.checked.rem](spec/std/num.md#r-std-num.checked.rem).

<h3 id="N.checked_pow"><code>pub fn checked_pow(self, exp: u32) -&gt; N?</code></h3>

The value raised to the power `exp`, or `.None` when it is out of the type's range.
See [std-num.checked.pow](spec/std/num.md#r-std-num.checked.pow).

<h3 id="N.checked_shl"><code>pub fn checked_shl(self, count: u32) -&gt; N?</code></h3>

The value shifted left by `count`, or `.None` when `count` is not below the bit width.
See [std-num.checked.shl](spec/std/num.md#r-std-num.checked.shl).

<h3 id="N.saturating_mul"><code>pub fn saturating_mul(self, other: N) -&gt; N</code></h3>

The product, capped at the type's largest or smallest value.
See [std-num.saturating.mul](spec/std/num.md#r-std-num.saturating.mul).

<h3 id="N.overflowing_add"><code>pub fn overflowing_add(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped sum, and whether it wrapped.
See [std-num.overflowing.add](spec/std/num.md#r-std-num.overflowing.add).

<h3 id="N.overflowing_sub"><code>pub fn overflowing_sub(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped difference, and whether it wrapped.
See [std-num.overflowing.sub](spec/std/num.md#r-std-num.overflowing.sub).

<h3 id="N.overflowing_mul"><code>pub fn overflowing_mul(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped product, and whether it wrapped.
See [std-num.overflowing.mul](spec/std/num.md#r-std-num.overflowing.mul).

<h3 id="N.overflowing_div"><code>pub fn overflowing_div(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped quotient, and whether it wrapped; a zero divisor panics as `/` does.
See [std-num.overflowing.div](spec/std/num.md#r-std-num.overflowing.div).

<h3 id="N.overflowing_rem"><code>pub fn overflowing_rem(self, other: N) -&gt; (N, bool)</code></h3>

The remainder, and `false`; a zero divisor panics as `%` does.
See [std-num.overflowing.rem](spec/std/num.md#r-std-num.overflowing.rem).

<h3 id="N.overflowing_neg"><code>pub fn overflowing_neg(self) -&gt; (N, bool)</code></h3>

The wrapped negation, and whether it wrapped.
See [std-num.overflowing.neg](spec/std/num.md#r-std-num.overflowing.neg).

<h3 id="N.overflowing_shl"><code>pub fn overflowing_shl(self, count: u32) -&gt; (N, bool)</code></h3>

The value shifted left by `count` modulo the bit width, and whether `count` reached the width.
See [std-num.overflowing.shl](spec/std/num.md#r-std-num.overflowing.shl).

<h3 id="N.overflowing_shr"><code>pub fn overflowing_shr(self, count: u32) -&gt; (N, bool)</code></h3>

The value shifted right by `count` modulo the bit width, and whether `count` reached the width.
See [std-num.overflowing.shr](spec/std/num.md#r-std-num.overflowing.shr).

<h3 id="N.overflowing_pow"><code>pub fn overflowing_pow(self, exp: u32) -&gt; (N, bool)</code></h3>

The value raised to the power `exp`, wrapped, and whether any step wrapped.
See [std-num.overflowing.pow](spec/std/num.md#r-std-num.overflowing.pow).

<h3 id="N.overflowing_div_euclid"><code>pub fn overflowing_div_euclid(self, other: N) -&gt; (N, bool)</code></h3>

The wrapped Euclidean quotient, and whether it wrapped.
See [std-num.overflowing.div-euclid](spec/std/num.md#r-std-num.overflowing.div-euclid).

<h3 id="N.overflowing_rem_euclid"><code>pub fn overflowing_rem_euclid(self, other: N) -&gt; (N, bool)</code></h3>

The Euclidean remainder, and `false`.
See [std-num.overflowing.rem-euclid](spec/std/num.md#r-std-num.overflowing.rem-euclid).

<h3 id="N.count_zeros"><code>pub fn count_zeros(self) -&gt; u32</code></h3>

The number of zero bits in the value.
See [std-num.bits.count-zeros](spec/std/num.md#r-std-num.bits.count-zeros).

<h3 id="N.leading_ones"><code>pub fn leading_ones(self) -&gt; u32</code></h3>

The number of one bits before the value's first zero bit.
See [std-num.bits.leading-ones](spec/std/num.md#r-std-num.bits.leading-ones).

<h3 id="N.trailing_ones"><code>pub fn trailing_ones(self) -&gt; u32</code></h3>

The number of one bits after the value's last zero bit.
See [std-num.bits.trailing-ones](spec/std/num.md#r-std-num.bits.trailing-ones).

<h3 id="N.swap_bytes"><code>pub fn swap_bytes(self) -&gt; N</code></h3>

The value with its bytes in reverse order.
See [std-num.order.swap-bytes](spec/std/num.md#r-std-num.order.swap-bytes).

<h3 id="N.reverse_bits"><code>pub fn reverse_bits(self) -&gt; N</code></h3>

The value with its bits in reverse order.
See [std-num.order.reverse-bits](spec/std/num.md#r-std-num.order.reverse-bits).

<h3 id="N.to_le_bytes"><code>pub fn to_le_bytes(self) -&gt; List[u8]</code></h3>

The value's two's-complement bytes, least significant first.
See [std-num.order.to-le-bytes](spec/std/num.md#r-std-num.order.to-le-bytes).

<h3 id="N.to_be_bytes"><code>pub fn to_be_bytes(self) -&gt; List[u8]</code></h3>

The value's two's-complement bytes, most significant first.
See [std-num.order.to-be-bytes](spec/std/num.md#r-std-num.order.to-be-bytes).

<h3 id="N.from_le_bytes"><code>pub fn from_le_bytes(bytes: List[u8]) -&gt; N</code></h3>

The integer whose two's-complement bytes, least significant first, are `bytes`.
See [std-num.order.from-le-bytes](spec/std/num.md#r-std-num.order.from-le-bytes).

<h3 id="N.from_be_bytes"><code>pub fn from_be_bytes(bytes: List[u8]) -&gt; N</code></h3>

The integer whose two's-complement bytes, most significant first, are `bytes`.
See [std-num.order.from-be-bytes](spec/std/num.md#r-std-num.order.from-be-bytes).

<h3 id="N.ilog2"><code>pub fn ilog2(self) -&gt; u32</code></h3>

The base-2 logarithm, rounded down; a value that is not positive panics.
See [std-num.log.ilog2](spec/std/num.md#r-std-num.log.ilog2).

<h3 id="N.ilog10"><code>pub fn ilog10(self) -&gt; u32</code></h3>

The base-10 logarithm, rounded down; a value that is not positive panics.
See [std-num.log.ilog10](spec/std/num.md#r-std-num.log.ilog10).

<h3 id="N.isqrt"><code>pub fn isqrt(self) -&gt; N</code></h3>

The square root, rounded down; a negative value panics.
See [std-num.log.isqrt](spec/std/num.md#r-std-num.log.isqrt).

<h3 id="N.div_ceil"><code>pub fn div_ceil(self, other: N) -&gt; N</code></h3>

The quotient rounded toward positive infinity; a zero divisor panics as `/` does.
See [std-num.division.div-ceil](spec/std/num.md#r-std-num.division.div-ceil).

<h3 id="N.div_euclid"><code>pub fn div_euclid(self, other: N) -&gt; N</code></h3>

The Euclidean quotient: the `q` with `self == q * other + r` and `0 <= r < |other|`.
See [std-num.division.div-euclid](spec/std/num.md#r-std-num.division.div-euclid).

<h3 id="N.rem_euclid"><code>pub fn rem_euclid(self, other: N) -&gt; N</code></h3>

The Euclidean remainder, never negative; a zero divisor panics as `%` does.
See [std-num.division.rem-euclid](spec/std/num.md#r-std-num.division.rem-euclid).

<h3 id="N.midpoint"><code>pub fn midpoint(self, other: N) -&gt; N</code></h3>

The average of the two values, rounded toward zero, without overflow.
See [std-num.midpoint](spec/std/num.md#r-std-num.midpoint).

<h3 id="N.to_radix"><code>pub fn to_radix(self, radix: u32) -&gt; string</code></h3>

The value's digits in `radix` (2 to 36), lowercase, with a leading `-` when negative.
See [std-num.radix.to-radix](spec/std/num.md#r-std-num.radix.to-radix).

<h3 id="N.parse_radix"><code>pub fn parse_radix(text: string, radix: u32) -&gt; Result[N, ParseNumberError]</code></h3>

Reads `text` as an integer in `radix` (2 to 36), or the first error.
See [std-num.radix.parse-radix](spec/std/num.md#r-std-num.radix.parse-radix).

<a id="i8"></a>
## `i8`

```hd
impl i8
```

<h3 id="i8.abs_diff"><code>pub fn abs_diff(self, other: i8) -&gt; u8</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.i8](spec/std/num.md#r-std-num.abs-diff.i8).

<h3 id="i8.abs"><code>pub fn abs(self) -&gt; i8</code></h3>

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i8](spec/std/num.md#r-std-num.abs.i8).

<h3 id="i8.checked_abs"><code>pub fn checked_abs(self) -&gt; i8?</code></h3>

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<h3 id="i8.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i8, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<h3 id="i8.signum"><code>pub fn signum(self) -&gt; i8</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<h3 id="i8.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<h3 id="i8.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<h3 id="i8.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u8</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

<a id="i16"></a>
## `i16`

```hd
impl i16
```

<h3 id="i16.abs_diff"><code>pub fn abs_diff(self, other: i16) -&gt; u16</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.i16](spec/std/num.md#r-std-num.abs-diff.i16).

<h3 id="i16.abs"><code>pub fn abs(self) -&gt; i16</code></h3>

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i16](spec/std/num.md#r-std-num.abs.i16).

<h3 id="i16.checked_abs"><code>pub fn checked_abs(self) -&gt; i16?</code></h3>

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<h3 id="i16.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i16, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<h3 id="i16.signum"><code>pub fn signum(self) -&gt; i16</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<h3 id="i16.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<h3 id="i16.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<h3 id="i16.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u16</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

<a id="i32"></a>
## `i32`

```hd
impl i32
```

<h3 id="i32.abs_diff"><code>pub fn abs_diff(self, other: i32) -&gt; u32</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.i32](spec/std/num.md#r-std-num.abs-diff.i32).

<h3 id="i32.abs"><code>pub fn abs(self) -&gt; i32</code></h3>

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i32](spec/std/num.md#r-std-num.abs.i32).

<h3 id="i32.checked_abs"><code>pub fn checked_abs(self) -&gt; i32?</code></h3>

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<h3 id="i32.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i32, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<h3 id="i32.signum"><code>pub fn signum(self) -&gt; i32</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<h3 id="i32.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<h3 id="i32.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<h3 id="i32.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u32</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

<a id="i64"></a>
## `i64`

```hd
impl i64
```

<h3 id="i64.abs_diff"><code>pub fn abs_diff(self, other: i64) -&gt; u64</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.i64](spec/std/num.md#r-std-num.abs-diff.i64).

<h3 id="i64.abs"><code>pub fn abs(self) -&gt; i64</code></h3>

The absolute value; the minimum value overflows as `-self` does.
See [std-num.abs.i64](spec/std/num.md#r-std-num.abs.i64).

<h3 id="i64.checked_abs"><code>pub fn checked_abs(self) -&gt; i64?</code></h3>

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<h3 id="i64.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i64, bool)</code></h3>

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<h3 id="i64.signum"><code>pub fn signum(self) -&gt; i64</code></h3>

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<h3 id="i64.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<h3 id="i64.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<h3 id="i64.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u64</code></h3>

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

<a id="u8"></a>
## `u8`

```hd
impl u8
```

<h3 id="u8.widening_mul"><code>pub fn widening_mul(self, other: u8) -&gt; (u8, u8)</code></h3>

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<h3 id="u8.abs_diff"><code>pub fn abs_diff(self, other: u8) -&gt; u8</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.u8](spec/std/num.md#r-std-num.abs-diff.u8).

<h3 id="u8.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<h3 id="u8.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u8</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="u16"></a>
## `u16`

```hd
impl u16
```

<h3 id="u16.widening_mul"><code>pub fn widening_mul(self, other: u16) -&gt; (u16, u16)</code></h3>

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<h3 id="u16.abs_diff"><code>pub fn abs_diff(self, other: u16) -&gt; u16</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.u16](spec/std/num.md#r-std-num.abs-diff.u16).

<h3 id="u16.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<h3 id="u16.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u16</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="u32"></a>
## `u32`

```hd
impl u32
```

<h3 id="u32.widening_mul"><code>pub fn widening_mul(self, other: u32) -&gt; (u32, u32)</code></h3>

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<h3 id="u32.abs_diff"><code>pub fn abs_diff(self, other: u32) -&gt; u32</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.u32](spec/std/num.md#r-std-num.abs-diff.u32).

<h3 id="u32.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<h3 id="u32.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u32</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="usize"></a>
## `usize`

```hd
impl usize
```

<h3 id="usize.widening_mul"><code>pub fn widening_mul(self, other: usize) -&gt; (usize, usize)</code></h3>

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<h3 id="usize.abs_diff"><code>pub fn abs_diff(self, other: usize) -&gt; usize</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.usize](spec/std/num.md#r-std-num.abs-diff.usize).

<h3 id="usize.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<h3 id="usize.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; usize</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="u64"></a>
## `u64`

```hd
impl u64
```

<h3 id="u64.widening_mul"><code>pub fn widening_mul(self, other: u64) -&gt; (u64, u64)</code></h3>

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<h3 id="u64.abs_diff"><code>pub fn abs_diff(self, other: u64) -&gt; u64</code></h3>

The absolute difference of the two values.
See [std-num.abs-diff.u64](spec/std/num.md#r-std-num.abs-diff.u64).

<h3 id="u64.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<h3 id="u64.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u64</code></h3>

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="f64"></a>
## `f64`

```hd
impl f64
```

<h3 id="f64.to_bits"><code>pub fn to_bits(self) -&gt; u64</code></h3>

The IEEE 754 bit pattern of the value.
See [std-num.float-bits.to](spec/std/num.md#r-std-num.float-bits.to).

<h3 id="f64.from_bits"><code>pub fn from_bits(bits: u64) -&gt; f64</code></h3>

The value whose IEEE 754 bit pattern is `bits`.
See [std-num.float-bits.from](spec/std/num.md#r-std-num.float-bits.from).

<h3 id="f64.pi"><code>pub fn pi() -&gt; f64</code></h3>

The circle constant pi, rounded to binary64.
See [std-num.float-math.constant.pi](spec/std/num.md#r-std-num.float-math.constant.pi).

<h3 id="f64.e"><code>pub fn e() -&gt; f64</code></h3>

Euler's number, rounded to binary64.
See [std-num.float-math.constant.e](spec/std/num.md#r-std-num.float-math.constant.e).

<h3 id="f64.total_cmp"><code>pub fn total_cmp(self, other: f64) -&gt; Ordering</code></h3>

The IEEE 754 total order of two values, which orders NaNs and the zeros.
See [std-num.float-total-cmp.order](spec/std/num.md#r-std-num.float-total-cmp.order).

<h3 id="f64.is_nan"><code>pub fn is_nan(self) -&gt; bool</code></h3>

True when the value is NaN.
See [std-num.is-nan](spec/std/num.md#r-std-num.is-nan).

<h3 id="f64.is_finite"><code>pub fn is_finite(self) -&gt; bool</code></h3>

True when the value is neither NaN nor an infinity.
See [std-num.is-finite](spec/std/num.md#r-std-num.is-finite).

<h3 id="f64.is_infinite"><code>pub fn is_infinite(self) -&gt; bool</code></h3>

True exactly for positive or negative infinity.
See [std-num.is-infinite](spec/std/num.md#r-std-num.is-infinite).

<h3 id="f64.to_fixed"><code>pub fn to_fixed(self, digits: usize) -&gt; string</code></h3>

The value in fixed-point text with `digits` digits after the point.
See [std-num.to-fixed.decl](spec/std/num.md#r-std-num.to-fixed.decl).

<h3 id="f64.to_precision"><code>pub fn to_precision(self, digits: u32) -&gt; string</code></h3>

The value rounded to `digits` significant digits, in JavaScript's `toPrecision` text.
See [std-num.to-precision.decl](spec/std/num.md#r-std-num.to-precision.decl).

<h3 id="f64.abs"><code>pub fn abs(self) -&gt; f64</code></h3>

The absolute value; `-0.0` gives `0.0` and NaN stays NaN.
See [std-num.float-abs](spec/std/num.md#r-std-num.float-abs).

<h3 id="f64.trunc"><code>pub fn trunc(self) -&gt; f64</code></h3>

The integer part, toward zero.
See [std-num.float-round.trunc](spec/std/num.md#r-std-num.float-round.trunc).

<h3 id="f64.floor"><code>pub fn floor(self) -&gt; f64</code></h3>

The largest integer not above the value.
See [std-num.float-round.floor](spec/std/num.md#r-std-num.float-round.floor).

<h3 id="f64.ceil"><code>pub fn ceil(self) -&gt; f64</code></h3>

The smallest integer not below the value.
See [std-num.float-round.ceil](spec/std/num.md#r-std-num.float-round.ceil).

<h3 id="f64.round"><code>pub fn round(self) -&gt; f64</code></h3>

The nearest integer, with a tie rounded away from zero.
See [std-num.float-round.round](spec/std/num.md#r-std-num.float-round.round).

<h3 id="f64.round_ties_even"><code>pub fn round_ties_even(self) -&gt; f64</code></h3>

The nearest integer, with a tie rounded to the even integer.
See [std-num.float-round.ties-even](spec/std/num.md#r-std-num.float-round.ties-even).

<h3 id="f64.copysign"><code>pub fn copysign(self, sign: f64) -&gt; f64</code></h3>

The magnitude of this value with the sign of `sign`.
See [std-num.float-copysign](spec/std/num.md#r-std-num.float-copysign).

<h3 id="f64.sqrt"><code>pub fn sqrt(self) -&gt; f64</code></h3>

The correctly rounded square root; a negative value gives NaN.
See [std-num.float-sqrt](spec/std/num.md#r-std-num.float-sqrt).

<h3 id="f64.min"><code>pub fn min(self, other: f64) -&gt; f64</code></h3>

The smaller input, returning the numeric input when the other is NaN.
See [std-num.float-min.value](spec/std/num.md#r-std-num.float-min.value).

<h3 id="f64.max"><code>pub fn max(self, other: f64) -&gt; f64</code></h3>

The larger input, returning the numeric input when the other is NaN.
See [std-num.float-max.value](spec/std/num.md#r-std-num.float-max.value).

<h3 id="f64.sin"><code>pub fn sin(self) -&gt; f64</code></h3>

The sine of this angle in radians.
See [std-num.float-math.sin](spec/std/num.md#r-std-num.float-math.sin).

<h3 id="f64.cos"><code>pub fn cos(self) -&gt; f64</code></h3>

The cosine of this angle in radians.
See [std-num.float-math.cos](spec/std/num.md#r-std-num.float-math.cos).

<h3 id="f64.tan"><code>pub fn tan(self) -&gt; f64</code></h3>

The tangent of this angle in radians.
See [std-num.float-math.tan](spec/std/num.md#r-std-num.float-math.tan).

<h3 id="f64.asin"><code>pub fn asin(self) -&gt; f64</code></h3>

The principal arcsine in radians.
See [std-num.float-math.asin](spec/std/num.md#r-std-num.float-math.asin).

<h3 id="f64.acos"><code>pub fn acos(self) -&gt; f64</code></h3>

The principal arccosine in radians.
See [std-num.float-math.acos](spec/std/num.md#r-std-num.float-math.acos).

<h3 id="f64.atan"><code>pub fn atan(self) -&gt; f64</code></h3>

The principal arctangent in radians.
See [std-num.float-math.atan](spec/std/num.md#r-std-num.float-math.atan).

<h3 id="f64.atan2"><code>pub fn atan2(self, x: f64) -&gt; f64</code></h3>

The four-quadrant angle of (x, self), in radians.
See [std-num.float-math.atan2](spec/std/num.md#r-std-num.float-math.atan2).

<h3 id="f64.sinh"><code>pub fn sinh(self) -&gt; f64</code></h3>

The hyperbolic sine.
See [std-num.float-math.sinh](spec/std/num.md#r-std-num.float-math.sinh).

<h3 id="f64.cosh"><code>pub fn cosh(self) -&gt; f64</code></h3>

The hyperbolic cosine.
See [std-num.float-math.cosh](spec/std/num.md#r-std-num.float-math.cosh).

<h3 id="f64.tanh"><code>pub fn tanh(self) -&gt; f64</code></h3>

The hyperbolic tangent.
See [std-num.float-math.tanh](spec/std/num.md#r-std-num.float-math.tanh).

<h3 id="f64.asinh"><code>pub fn asinh(self) -&gt; f64</code></h3>

The inverse hyperbolic sine.
See [std-num.float-math.asinh](spec/std/num.md#r-std-num.float-math.asinh).

<h3 id="f64.acosh"><code>pub fn acosh(self) -&gt; f64</code></h3>

The inverse hyperbolic cosine; NaN below 1.
See [std-num.float-math.acosh](spec/std/num.md#r-std-num.float-math.acosh).

<h3 id="f64.atanh"><code>pub fn atanh(self) -&gt; f64</code></h3>

The inverse hyperbolic tangent; NaN outside [-1, 1].
See [std-num.float-math.atanh](spec/std/num.md#r-std-num.float-math.atanh).

<h3 id="f64.exp"><code>pub fn exp(self) -&gt; f64</code></h3>

The natural exponential.
See [std-num.float-math.exp](spec/std/num.md#r-std-num.float-math.exp).

<h3 id="f64.exp2"><code>pub fn exp2(self) -&gt; f64</code></h3>

Two raised to this value.
See [std-num.float-math.exp2](spec/std/num.md#r-std-num.float-math.exp2).

<h3 id="f64.exp_m1"><code>pub fn exp_m1(self) -&gt; f64</code></h3>

The natural exponential less one, accurate near zero.
See [std-num.float-math.exp-m1](spec/std/num.md#r-std-num.float-math.exp-m1).

<h3 id="f64.ln"><code>pub fn ln(self) -&gt; f64</code></h3>

The natural logarithm.
See [std-num.float-math.ln](spec/std/num.md#r-std-num.float-math.ln).

<h3 id="f64.log2"><code>pub fn log2(self) -&gt; f64</code></h3>

The base-two logarithm.
See [std-num.float-math.log2](spec/std/num.md#r-std-num.float-math.log2).

<h3 id="f64.log10"><code>pub fn log10(self) -&gt; f64</code></h3>

The base-ten logarithm.
See [std-num.float-math.log10](spec/std/num.md#r-std-num.float-math.log10).

<h3 id="f64.ln_1p"><code>pub fn ln_1p(self) -&gt; f64</code></h3>

The natural logarithm of one plus this value, accurate near zero.
See [std-num.float-math.ln-1p](spec/std/num.md#r-std-num.float-math.ln-1p).

<h3 id="f64.cbrt"><code>pub fn cbrt(self) -&gt; f64</code></h3>

The cube root.
See [std-num.float-math.cbrt](spec/std/num.md#r-std-num.float-math.cbrt).

<h3 id="f64.hypot"><code>pub fn hypot(self, other: f64) -&gt; f64</code></h3>

The length of the hypotenuse of a right triangle with legs `self` and `other`.
See [std-num.float-math.hypot](spec/std/num.md#r-std-num.float-math.hypot).

<h3 id="f64.mul_add"><code>pub fn mul_add(self, a: f64, b: f64) -&gt; f64</code></h3>

`self * a + b` with one rounding.
See [std-num.float-math.mul-add](spec/std/num.md#r-std-num.float-math.mul-add).

<h3 id="f64.powf"><code>pub fn powf(self, exponent: f64) -&gt; f64</code></h3>

This value raised to a floating-point exponent.
See [std-num.float-math.powf-musl](spec/std/num.md#r-std-num.float-math.powf-musl).

<h3 id="f64.powi"><code>pub fn powi(self, exponent: i32) -&gt; f64</code></h3>

This value raised to a signed integer exponent.
See [std-num.float-math.powi](spec/std/num.md#r-std-num.float-math.powi).

<h3 id="f64.signum"><code>pub fn signum(self) -&gt; f64</code></h3>

The sign as negative one, positive one, or NaN.
See [std-num.float-math.signum](spec/std/num.md#r-std-num.float-math.signum).

<h3 id="f64.fract"><code>pub fn fract(self) -&gt; f64</code></h3>

The fractional part: the value minus its integer part, with the value's sign.
See [std-num.float-math.fract](spec/std/num.md#r-std-num.float-math.fract).

<h3 id="f64.recip"><code>pub fn recip(self) -&gt; f64</code></h3>

The reciprocal, `1 / self`.
See [std-num.float-math.recip](spec/std/num.md#r-std-num.float-math.recip).

<h3 id="f64.log"><code>pub fn log(self, base: f64) -&gt; f64</code></h3>

The logarithm in `base`: the natural logarithm over `base`'s.
See [std-num.float-math.log](spec/std/num.md#r-std-num.float-math.log).

<h3 id="f64.to_degrees"><code>pub fn to_degrees(self) -&gt; f64</code></h3>

This angle in radians, converted to degrees.
See [std-num.float-math.to-degrees](spec/std/num.md#r-std-num.float-math.to-degrees).

<h3 id="f64.to_radians"><code>pub fn to_radians(self) -&gt; f64</code></h3>

This angle in degrees, converted to radians.
See [std-num.float-math.to-radians](spec/std/num.md#r-std-num.float-math.to-radians).

<h3 id="f64.div_euclid"><code>pub fn div_euclid(self, other: f64) -&gt; f64</code></h3>

The Euclidean quotient: the truncated quotient, one step toward negative infinity when the remainder is negative.
See [std-num.float-math.div-euclid](spec/std/num.md#r-std-num.float-math.div-euclid).

<h3 id="f64.rem_euclid"><code>pub fn rem_euclid(self, other: f64) -&gt; f64</code></h3>

The Euclidean remainder: `%`, plus the divisor's magnitude when that is negative.
See [std-num.float-math.rem-euclid](spec/std/num.md#r-std-num.float-math.rem-euclid).

<h3 id="f64.is_sign_negative"><code>pub fn is_sign_negative(self) -&gt; bool</code></h3>

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.
See [std-num.is-sign-negative](spec/std/num.md#r-std-num.is-sign-negative).

<h3 id="f64.is_sign_positive"><code>pub fn is_sign_positive(self) -&gt; bool</code></h3>

True when the sign bit is clear.
See [std-num.is-sign-positive](spec/std/num.md#r-std-num.is-sign-positive).

<h3 id="f64.is_normal"><code>pub fn is_normal(self) -&gt; bool</code></h3>

True when the value is neither zero, subnormal, infinite nor NaN.
See [std-num.is-normal](spec/std/num.md#r-std-num.is-normal).

<a id="f32"></a>
## `f32`

```hd
impl f32
```

<h3 id="f32.to_bits"><code>pub fn to_bits(self) -&gt; u32</code></h3>

The IEEE 754 bit pattern of the value.
See [std-num.float-bits.to](spec/std/num.md#r-std-num.float-bits.to).

<h3 id="f32.from_bits"><code>pub fn from_bits(bits: u32) -&gt; f32</code></h3>

The value whose IEEE 754 bit pattern is `bits`.
See [std-num.float-bits.from](spec/std/num.md#r-std-num.float-bits.from).

<h3 id="f32.pi"><code>pub fn pi() -&gt; f32</code></h3>

The circle constant pi, rounded to binary32.
See [std-num.float-math.constant.pi](spec/std/num.md#r-std-num.float-math.constant.pi).

<h3 id="f32.e"><code>pub fn e() -&gt; f32</code></h3>

Euler's number, rounded to binary32.
See [std-num.float-math.constant.e](spec/std/num.md#r-std-num.float-math.constant.e).

<h3 id="f32.total_cmp"><code>pub fn total_cmp(self, other: f32) -&gt; Ordering</code></h3>

The IEEE 754 total order of two values, which orders NaNs and the zeros.
See [std-num.float-total-cmp.order](spec/std/num.md#r-std-num.float-total-cmp.order).

<h3 id="f32.is_nan"><code>pub fn is_nan(self) -&gt; bool</code></h3>

True when the value is NaN.
See [std-num.is-nan](spec/std/num.md#r-std-num.is-nan).

<h3 id="f32.is_finite"><code>pub fn is_finite(self) -&gt; bool</code></h3>

True when the value is neither NaN nor an infinity.
See [std-num.is-finite](spec/std/num.md#r-std-num.is-finite).

<h3 id="f32.is_infinite"><code>pub fn is_infinite(self) -&gt; bool</code></h3>

True exactly for positive or negative infinity.
See [std-num.is-infinite](spec/std/num.md#r-std-num.is-infinite).

<h3 id="f32.to_precision"><code>pub fn to_precision(self, digits: u32) -&gt; string</code></h3>

The value with `digits` significant digits, as `f64.to_precision` writes the same value.
See [std-num.to-precision.decl](spec/std/num.md#r-std-num.to-precision.decl).

<h3 id="f32.abs"><code>pub fn abs(self) -&gt; f32</code></h3>

The absolute value; `-0.0` gives `0.0` and NaN stays NaN.
See [std-num.float-abs](spec/std/num.md#r-std-num.float-abs).

<h3 id="f32.trunc"><code>pub fn trunc(self) -&gt; f32</code></h3>

The integer part, toward zero.
See [std-num.float-round.trunc](spec/std/num.md#r-std-num.float-round.trunc).

<h3 id="f32.floor"><code>pub fn floor(self) -&gt; f32</code></h3>

The largest integer not above the value.
See [std-num.float-round.floor](spec/std/num.md#r-std-num.float-round.floor).

<h3 id="f32.ceil"><code>pub fn ceil(self) -&gt; f32</code></h3>

The smallest integer not below the value.
See [std-num.float-round.ceil](spec/std/num.md#r-std-num.float-round.ceil).

<h3 id="f32.round"><code>pub fn round(self) -&gt; f32</code></h3>

The nearest integer, with a tie rounded away from zero.
See [std-num.float-round.round](spec/std/num.md#r-std-num.float-round.round).

<h3 id="f32.round_ties_even"><code>pub fn round_ties_even(self) -&gt; f32</code></h3>

The nearest integer, with a tie rounded to the even integer.
See [std-num.float-round.ties-even](spec/std/num.md#r-std-num.float-round.ties-even).

<h3 id="f32.copysign"><code>pub fn copysign(self, sign: f32) -&gt; f32</code></h3>

The magnitude of this value with the sign of `sign`.
See [std-num.float-copysign](spec/std/num.md#r-std-num.float-copysign).

<h3 id="f32.sqrt"><code>pub fn sqrt(self) -&gt; f32</code></h3>

The correctly rounded square root; a negative value gives NaN.
See [std-num.float-sqrt](spec/std/num.md#r-std-num.float-sqrt).

<h3 id="f32.min"><code>pub fn min(self, other: f32) -&gt; f32</code></h3>

The smaller input, returning the numeric input when the other is NaN.
See [std-num.float-min.value](spec/std/num.md#r-std-num.float-min.value).

<h3 id="f32.max"><code>pub fn max(self, other: f32) -&gt; f32</code></h3>

The larger input, returning the numeric input when the other is NaN.
See [std-num.float-max.value](spec/std/num.md#r-std-num.float-max.value).

<h3 id="f32.sin"><code>pub fn sin(self) -&gt; f32</code></h3>

The sine of this angle in radians.
See [std-num.float-math.sin](spec/std/num.md#r-std-num.float-math.sin).

<h3 id="f32.cos"><code>pub fn cos(self) -&gt; f32</code></h3>

The cosine of this angle in radians.
See [std-num.float-math.cos](spec/std/num.md#r-std-num.float-math.cos).

<h3 id="f32.tan"><code>pub fn tan(self) -&gt; f32</code></h3>

The tangent of this angle in radians.
See [std-num.float-math.tan](spec/std/num.md#r-std-num.float-math.tan).

<h3 id="f32.asin"><code>pub fn asin(self) -&gt; f32</code></h3>

The principal arcsine in radians.
See [std-num.float-math.asin](spec/std/num.md#r-std-num.float-math.asin).

<h3 id="f32.acos"><code>pub fn acos(self) -&gt; f32</code></h3>

The principal arccosine in radians.
See [std-num.float-math.acos](spec/std/num.md#r-std-num.float-math.acos).

<h3 id="f32.atan"><code>pub fn atan(self) -&gt; f32</code></h3>

The principal arctangent in radians.
See [std-num.float-math.atan](spec/std/num.md#r-std-num.float-math.atan).

<h3 id="f32.atan2"><code>pub fn atan2(self, x: f32) -&gt; f32</code></h3>

The four-quadrant angle of (x, self), in radians.
See [std-num.float-math.atan2](spec/std/num.md#r-std-num.float-math.atan2).

<h3 id="f32.sinh"><code>pub fn sinh(self) -&gt; f32</code></h3>

The hyperbolic sine.
See [std-num.float-math.sinh](spec/std/num.md#r-std-num.float-math.sinh).

<h3 id="f32.cosh"><code>pub fn cosh(self) -&gt; f32</code></h3>

The hyperbolic cosine.
See [std-num.float-math.cosh](spec/std/num.md#r-std-num.float-math.cosh).

<h3 id="f32.tanh"><code>pub fn tanh(self) -&gt; f32</code></h3>

The hyperbolic tangent.
See [std-num.float-math.tanh](spec/std/num.md#r-std-num.float-math.tanh).

<h3 id="f32.asinh"><code>pub fn asinh(self) -&gt; f32</code></h3>

The inverse hyperbolic sine.
See [std-num.float-math.asinh](spec/std/num.md#r-std-num.float-math.asinh).

<h3 id="f32.acosh"><code>pub fn acosh(self) -&gt; f32</code></h3>

The inverse hyperbolic cosine; NaN below 1.
See [std-num.float-math.acosh](spec/std/num.md#r-std-num.float-math.acosh).

<h3 id="f32.atanh"><code>pub fn atanh(self) -&gt; f32</code></h3>

The inverse hyperbolic tangent; NaN outside [-1, 1].
See [std-num.float-math.atanh](spec/std/num.md#r-std-num.float-math.atanh).

<h3 id="f32.exp"><code>pub fn exp(self) -&gt; f32</code></h3>

The natural exponential.
See [std-num.float-math.exp](spec/std/num.md#r-std-num.float-math.exp).

<h3 id="f32.exp2"><code>pub fn exp2(self) -&gt; f32</code></h3>

Two raised to this value.
See [std-num.float-math.exp2](spec/std/num.md#r-std-num.float-math.exp2).

<h3 id="f32.exp_m1"><code>pub fn exp_m1(self) -&gt; f32</code></h3>

The natural exponential less one, accurate near zero.
See [std-num.float-math.exp-m1](spec/std/num.md#r-std-num.float-math.exp-m1).

<h3 id="f32.ln"><code>pub fn ln(self) -&gt; f32</code></h3>

The natural logarithm.
See [std-num.float-math.ln](spec/std/num.md#r-std-num.float-math.ln).

<h3 id="f32.log2"><code>pub fn log2(self) -&gt; f32</code></h3>

The base-two logarithm.
See [std-num.float-math.log2](spec/std/num.md#r-std-num.float-math.log2).

<h3 id="f32.log10"><code>pub fn log10(self) -&gt; f32</code></h3>

The base-ten logarithm.
See [std-num.float-math.log10](spec/std/num.md#r-std-num.float-math.log10).

<h3 id="f32.ln_1p"><code>pub fn ln_1p(self) -&gt; f32</code></h3>

The natural logarithm of one plus this value, accurate near zero.
See [std-num.float-math.ln-1p](spec/std/num.md#r-std-num.float-math.ln-1p).

<h3 id="f32.cbrt"><code>pub fn cbrt(self) -&gt; f32</code></h3>

The cube root.
See [std-num.float-math.cbrt](spec/std/num.md#r-std-num.float-math.cbrt).

<h3 id="f32.hypot"><code>pub fn hypot(self, other: f32) -&gt; f32</code></h3>

The length of the hypotenuse of a right triangle with legs `self` and `other`.
See [std-num.float-math.hypot](spec/std/num.md#r-std-num.float-math.hypot).

<h3 id="f32.mul_add"><code>pub fn mul_add(self, a: f32, b: f32) -&gt; f32</code></h3>

`self * a + b` with one rounding.
See [std-num.float-math.mul-add](spec/std/num.md#r-std-num.float-math.mul-add).

<h3 id="f32.powf"><code>pub fn powf(self, exponent: f32) -&gt; f32</code></h3>

This value raised to a floating-point exponent.
See [std-num.float-math.powf-musl](spec/std/num.md#r-std-num.float-math.powf-musl).

<h3 id="f32.powi"><code>pub fn powi(self, exponent: i32) -&gt; f32</code></h3>

This value raised to a signed integer exponent.
See [std-num.float-math.powi](spec/std/num.md#r-std-num.float-math.powi).

<h3 id="f32.signum"><code>pub fn signum(self) -&gt; f32</code></h3>

The sign as negative one, positive one, or NaN.
See [std-num.float-math.signum](spec/std/num.md#r-std-num.float-math.signum).

<h3 id="f32.fract"><code>pub fn fract(self) -&gt; f32</code></h3>

The fractional part: the value minus its integer part, with the value's sign.
See [std-num.float-math.fract](spec/std/num.md#r-std-num.float-math.fract).

<h3 id="f32.recip"><code>pub fn recip(self) -&gt; f32</code></h3>

The reciprocal, `1 / self`.
See [std-num.float-math.recip](spec/std/num.md#r-std-num.float-math.recip).

<h3 id="f32.log"><code>pub fn log(self, base: f32) -&gt; f32</code></h3>

The logarithm in `base`: the natural logarithm over `base`'s.
See [std-num.float-math.log](spec/std/num.md#r-std-num.float-math.log).

<h3 id="f32.to_degrees"><code>pub fn to_degrees(self) -&gt; f32</code></h3>

This angle in radians, converted to degrees.
See [std-num.float-math.to-degrees](spec/std/num.md#r-std-num.float-math.to-degrees).

<h3 id="f32.to_radians"><code>pub fn to_radians(self) -&gt; f32</code></h3>

This angle in degrees, converted to radians.
See [std-num.float-math.to-radians](spec/std/num.md#r-std-num.float-math.to-radians).

<h3 id="f32.div_euclid"><code>pub fn div_euclid(self, other: f32) -&gt; f32</code></h3>

The Euclidean quotient: the truncated quotient, one step toward negative infinity when the remainder is negative.
See [std-num.float-math.div-euclid](spec/std/num.md#r-std-num.float-math.div-euclid).

<h3 id="f32.rem_euclid"><code>pub fn rem_euclid(self, other: f32) -&gt; f32</code></h3>

The Euclidean remainder: `%`, plus the divisor's magnitude when that is negative.
See [std-num.float-math.rem-euclid](spec/std/num.md#r-std-num.float-math.rem-euclid).

<h3 id="f32.is_sign_negative"><code>pub fn is_sign_negative(self) -&gt; bool</code></h3>

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.
See [std-num.is-sign-negative](spec/std/num.md#r-std-num.is-sign-negative).

<h3 id="f32.is_sign_positive"><code>pub fn is_sign_positive(self) -&gt; bool</code></h3>

True when the sign bit is clear.
See [std-num.is-sign-positive](spec/std/num.md#r-std-num.is-sign-positive).

<h3 id="f32.is_normal"><code>pub fn is_normal(self) -&gt; bool</code></h3>

True when the value is neither zero, subnormal, infinite nor NaN.
See [std-num.is-normal](spec/std/num.md#r-std-num.is-normal).

Reference: [std.num](spec/std/num.md)
