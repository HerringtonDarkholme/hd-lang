# Module `std.num`

Numbers: the numeric traits, checked, wrapping and saturating arithmetic, and parse errors.

## Re-exports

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

## Structs

- [`TryFromIntError`](#TryFromIntError): An integer conversion failed because the value is outside the destination type's range.

## Enums

- [`ParseNumberError`](#ParseNumberError): Why number parsing failed: `Empty`, `InvalidDigit(position)`, or `OutOfRange`.

## Traits

- [`Num`](#Num): The trait every built-in number type implements: ordered, displayable, and closed under `+`, `-`, `*`, `/`, and `%`.
- [`Integer`](#Integer): The trait every built-in integer type implements: `Num` plus a total order, the bitwise operators, and the shifts.
- [`Unsigned`](#Unsigned): The trait the built-in unsigned integer types implement: `Integer` plus the conversion an index takes.
- [`Float`](#Float): Generic math and conversions for the built-in floating-point types.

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

<a id="Unsigned"></a>
## `Unsigned`

```hd
pub trait Unsigned < Integer:
    fn to_index(self) -> usize
```

The trait the built-in unsigned integer types implement: `Integer` plus the conversion an index takes.
See [std-num.unsigned.trait](spec/std/num.md#r-std-num.unsigned.trait).

<a id="Unsigned.to_index"></a>
### `Unsigned.to_index`

```hd
fn to_index(self) -> usize
```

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

<a id="Float.sqrt"></a>
### `Float.sqrt`

```hd
fn sqrt(self) -> Self
```

The square root, as on the concrete floating-point type.

<a id="Float.sin"></a>
### `Float.sin`

```hd
fn sin(self) -> Self
```

The sine, as on the concrete floating-point type.

<a id="Float.cos"></a>
### `Float.cos`

```hd
fn cos(self) -> Self
```

The cosine, as on the concrete floating-point type.

<a id="Float.tan"></a>
### `Float.tan`

```hd
fn tan(self) -> Self
```

The tangent, as on the concrete floating-point type.

<a id="Float.atan2"></a>
### `Float.atan2`

```hd
fn atan2(self, x: Self) -> Self
```

The four-quadrant angle of `(self, x)`, as on the concrete type.

<a id="Float.exp"></a>
### `Float.exp`

```hd
fn exp(self) -> Self
```

The natural exponential, as on the concrete floating-point type.

<a id="Float.ln"></a>
### `Float.ln`

```hd
fn ln(self) -> Self
```

The natural logarithm, as on the concrete floating-point type.

<a id="Float.powf"></a>
### `Float.powf`

```hd
fn powf(self, exponent: Self) -> Self
```

Floating-point power, as on the concrete floating-point type.

<a id="Float.abs"></a>
### `Float.abs`

```hd
fn abs(self) -> Self
```

The magnitude, as on the concrete floating-point type.

<a id="Float.floor"></a>
### `Float.floor`

```hd
fn floor(self) -> Self
```

The largest whole value not above `self`, as on the concrete type.

<a id="Float.hypot"></a>
### `Float.hypot`

```hd
fn hypot(self, other: Self) -> Self
```

The magnitude of the pair without overflowing its intermediate squares.

<a id="Float.from_f64"></a>
### `Float.from_f64`

```hd
fn from_f64(value: f64) -> Self
```

The nearest value to `value`; f64 retains its value.

<a id="Float.to_f64"></a>
### `Float.to_f64`

```hd
fn to_f64(self) -> f64
```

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

<a id="N.checked_neg"></a>
### `N.checked_neg`

```hd
pub fn checked_neg(self) -> N?
```

The negation, or `.None` when it is out of the type's range.
See [std-num.checked.neg](spec/std/num.md#r-std-num.checked.neg).

<a id="N.checked_rem"></a>
### `N.checked_rem`

```hd
pub fn checked_rem(self, other: N) -> N?
```

The remainder, or `.None` for a zero divisor.
See [std-num.checked.rem](spec/std/num.md#r-std-num.checked.rem).

<a id="N.checked_pow"></a>
### `N.checked_pow`

```hd
pub fn checked_pow(self, exp: u32) -> N?
```

The value raised to the power `exp`, or `.None` when it is out of the type's range.
See [std-num.checked.pow](spec/std/num.md#r-std-num.checked.pow).

<a id="N.checked_shl"></a>
### `N.checked_shl`

```hd
pub fn checked_shl(self, count: u32) -> N?
```

The value shifted left by `count`, or `.None` when `count` is not below the bit width.
See [std-num.checked.shl](spec/std/num.md#r-std-num.checked.shl).

<a id="N.saturating_mul"></a>
### `N.saturating_mul`

```hd
pub fn saturating_mul(self, other: N) -> N
```

The product, capped at the type's largest or smallest value.
See [std-num.saturating.mul](spec/std/num.md#r-std-num.saturating.mul).

<a id="N.overflowing_add"></a>
### `N.overflowing_add`

```hd
pub fn overflowing_add(self, other: N) -> (N, bool)
```

The wrapped sum, and whether it wrapped.
See [std-num.overflowing.add](spec/std/num.md#r-std-num.overflowing.add).

<a id="N.overflowing_sub"></a>
### `N.overflowing_sub`

```hd
pub fn overflowing_sub(self, other: N) -> (N, bool)
```

The wrapped difference, and whether it wrapped.
See [std-num.overflowing.sub](spec/std/num.md#r-std-num.overflowing.sub).

<a id="N.overflowing_mul"></a>
### `N.overflowing_mul`

```hd
pub fn overflowing_mul(self, other: N) -> (N, bool)
```

The wrapped product, and whether it wrapped.
See [std-num.overflowing.mul](spec/std/num.md#r-std-num.overflowing.mul).

<a id="N.overflowing_div"></a>
### `N.overflowing_div`

```hd
pub fn overflowing_div(self, other: N) -> (N, bool)
```

The wrapped quotient, and whether it wrapped; a zero divisor panics as `/` does.
See [std-num.overflowing.div](spec/std/num.md#r-std-num.overflowing.div).

<a id="N.overflowing_rem"></a>
### `N.overflowing_rem`

```hd
pub fn overflowing_rem(self, other: N) -> (N, bool)
```

The remainder, and `false`; a zero divisor panics as `%` does.
See [std-num.overflowing.rem](spec/std/num.md#r-std-num.overflowing.rem).

<a id="N.overflowing_neg"></a>
### `N.overflowing_neg`

```hd
pub fn overflowing_neg(self) -> (N, bool)
```

The wrapped negation, and whether it wrapped.
See [std-num.overflowing.neg](spec/std/num.md#r-std-num.overflowing.neg).

<a id="N.overflowing_shl"></a>
### `N.overflowing_shl`

```hd
pub fn overflowing_shl(self, count: u32) -> (N, bool)
```

The value shifted left by `count` modulo the bit width, and whether `count` reached the width.
See [std-num.overflowing.shl](spec/std/num.md#r-std-num.overflowing.shl).

<a id="N.overflowing_shr"></a>
### `N.overflowing_shr`

```hd
pub fn overflowing_shr(self, count: u32) -> (N, bool)
```

The value shifted right by `count` modulo the bit width, and whether `count` reached the width.
See [std-num.overflowing.shr](spec/std/num.md#r-std-num.overflowing.shr).

<a id="N.overflowing_pow"></a>
### `N.overflowing_pow`

```hd
pub fn overflowing_pow(self, exp: u32) -> (N, bool)
```

The value raised to the power `exp`, wrapped, and whether any step wrapped.
See [std-num.overflowing.pow](spec/std/num.md#r-std-num.overflowing.pow).

<a id="N.overflowing_div_euclid"></a>
### `N.overflowing_div_euclid`

```hd
pub fn overflowing_div_euclid(self, other: N) -> (N, bool)
```

The wrapped Euclidean quotient, and whether it wrapped.
See [std-num.overflowing.div-euclid](spec/std/num.md#r-std-num.overflowing.div-euclid).

<a id="N.overflowing_rem_euclid"></a>
### `N.overflowing_rem_euclid`

```hd
pub fn overflowing_rem_euclid(self, other: N) -> (N, bool)
```

The Euclidean remainder, and `false`.
See [std-num.overflowing.rem-euclid](spec/std/num.md#r-std-num.overflowing.rem-euclid).

<a id="N.count_zeros"></a>
### `N.count_zeros`

```hd
pub fn count_zeros(self) -> u32
```

The number of zero bits in the value.
See [std-num.bits.count-zeros](spec/std/num.md#r-std-num.bits.count-zeros).

<a id="N.leading_ones"></a>
### `N.leading_ones`

```hd
pub fn leading_ones(self) -> u32
```

The number of one bits before the value's first zero bit.
See [std-num.bits.leading-ones](spec/std/num.md#r-std-num.bits.leading-ones).

<a id="N.trailing_ones"></a>
### `N.trailing_ones`

```hd
pub fn trailing_ones(self) -> u32
```

The number of one bits after the value's last zero bit.
See [std-num.bits.trailing-ones](spec/std/num.md#r-std-num.bits.trailing-ones).

<a id="N.swap_bytes"></a>
### `N.swap_bytes`

```hd
pub fn swap_bytes(self) -> N
```

The value with its bytes in reverse order.
See [std-num.order.swap-bytes](spec/std/num.md#r-std-num.order.swap-bytes).

<a id="N.reverse_bits"></a>
### `N.reverse_bits`

```hd
pub fn reverse_bits(self) -> N
```

The value with its bits in reverse order.
See [std-num.order.reverse-bits](spec/std/num.md#r-std-num.order.reverse-bits).

<a id="N.to_le_bytes"></a>
### `N.to_le_bytes`

```hd
pub fn to_le_bytes(self) -> List[u8]
```

The value's two's-complement bytes, least significant first.
See [std-num.order.to-le-bytes](spec/std/num.md#r-std-num.order.to-le-bytes).

<a id="N.to_be_bytes"></a>
### `N.to_be_bytes`

```hd
pub fn to_be_bytes(self) -> List[u8]
```

The value's two's-complement bytes, most significant first.
See [std-num.order.to-be-bytes](spec/std/num.md#r-std-num.order.to-be-bytes).

<a id="N.from_le_bytes"></a>
### `N.from_le_bytes`

```hd
pub fn from_le_bytes(bytes: List[u8]) -> N
```

The integer whose two's-complement bytes, least significant first, are `bytes`.
See [std-num.order.from-le-bytes](spec/std/num.md#r-std-num.order.from-le-bytes).

<a id="N.from_be_bytes"></a>
### `N.from_be_bytes`

```hd
pub fn from_be_bytes(bytes: List[u8]) -> N
```

The integer whose two's-complement bytes, most significant first, are `bytes`.
See [std-num.order.from-be-bytes](spec/std/num.md#r-std-num.order.from-be-bytes).

<a id="N.ilog2"></a>
### `N.ilog2`

```hd
pub fn ilog2(self) -> u32
```

The base-2 logarithm, rounded down; a value that is not positive panics.
See [std-num.log.ilog2](spec/std/num.md#r-std-num.log.ilog2).

<a id="N.ilog10"></a>
### `N.ilog10`

```hd
pub fn ilog10(self) -> u32
```

The base-10 logarithm, rounded down; a value that is not positive panics.
See [std-num.log.ilog10](spec/std/num.md#r-std-num.log.ilog10).

<a id="N.isqrt"></a>
### `N.isqrt`

```hd
pub fn isqrt(self) -> N
```

The square root, rounded down; a negative value panics.
See [std-num.log.isqrt](spec/std/num.md#r-std-num.log.isqrt).

<a id="N.div_ceil"></a>
### `N.div_ceil`

```hd
pub fn div_ceil(self, other: N) -> N
```

The quotient rounded toward positive infinity; a zero divisor panics as `/` does.
See [std-num.division.div-ceil](spec/std/num.md#r-std-num.division.div-ceil).

<a id="N.div_euclid"></a>
### `N.div_euclid`

```hd
pub fn div_euclid(self, other: N) -> N
```

The Euclidean quotient: the `q` with `self == q * other + r` and `0 <= r < |other|`.
See [std-num.division.div-euclid](spec/std/num.md#r-std-num.division.div-euclid).

<a id="N.rem_euclid"></a>
### `N.rem_euclid`

```hd
pub fn rem_euclid(self, other: N) -> N
```

The Euclidean remainder, never negative; a zero divisor panics as `%` does.
See [std-num.division.rem-euclid](spec/std/num.md#r-std-num.division.rem-euclid).

<a id="N.midpoint"></a>
### `N.midpoint`

```hd
pub fn midpoint(self, other: N) -> N
```

The average of the two values, rounded toward zero, without overflow.
See [std-num.midpoint](spec/std/num.md#r-std-num.midpoint).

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

<a id="i8.checked_abs"></a>
### `i8.checked_abs`

```hd
pub fn checked_abs(self) -> i8?
```

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<a id="i8.overflowing_abs"></a>
### `i8.overflowing_abs`

```hd
pub fn overflowing_abs(self) -> (i8, bool)
```

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<a id="i8.signum"></a>
### `i8.signum`

```hd
pub fn signum(self) -> i8
```

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<a id="i8.is_negative"></a>
### `i8.is_negative`

```hd
pub fn is_negative(self) -> bool
```

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<a id="i8.is_positive"></a>
### `i8.is_positive`

```hd
pub fn is_positive(self) -> bool
```

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<a id="i8.unsigned_abs"></a>
### `i8.unsigned_abs`

```hd
pub fn unsigned_abs(self) -> u8
```

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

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

<a id="i16.checked_abs"></a>
### `i16.checked_abs`

```hd
pub fn checked_abs(self) -> i16?
```

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<a id="i16.overflowing_abs"></a>
### `i16.overflowing_abs`

```hd
pub fn overflowing_abs(self) -> (i16, bool)
```

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<a id="i16.signum"></a>
### `i16.signum`

```hd
pub fn signum(self) -> i16
```

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<a id="i16.is_negative"></a>
### `i16.is_negative`

```hd
pub fn is_negative(self) -> bool
```

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<a id="i16.is_positive"></a>
### `i16.is_positive`

```hd
pub fn is_positive(self) -> bool
```

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<a id="i16.unsigned_abs"></a>
### `i16.unsigned_abs`

```hd
pub fn unsigned_abs(self) -> u16
```

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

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

<a id="i32.checked_abs"></a>
### `i32.checked_abs`

```hd
pub fn checked_abs(self) -> i32?
```

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<a id="i32.overflowing_abs"></a>
### `i32.overflowing_abs`

```hd
pub fn overflowing_abs(self) -> (i32, bool)
```

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<a id="i32.signum"></a>
### `i32.signum`

```hd
pub fn signum(self) -> i32
```

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<a id="i32.is_negative"></a>
### `i32.is_negative`

```hd
pub fn is_negative(self) -> bool
```

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<a id="i32.is_positive"></a>
### `i32.is_positive`

```hd
pub fn is_positive(self) -> bool
```

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<a id="i32.unsigned_abs"></a>
### `i32.unsigned_abs`

```hd
pub fn unsigned_abs(self) -> u32
```

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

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

<a id="i64.checked_abs"></a>
### `i64.checked_abs`

```hd
pub fn checked_abs(self) -> i64?
```

The absolute value, or `.None` for the minimum value.
See [std-num.checked.abs](spec/std/num.md#r-std-num.checked.abs).

<a id="i64.overflowing_abs"></a>
### `i64.overflowing_abs`

```hd
pub fn overflowing_abs(self) -> (i64, bool)
```

The wrapped absolute value, and whether it wrapped.
See [std-num.overflowing.abs](spec/std/num.md#r-std-num.overflowing.abs).

<a id="i64.signum"></a>
### `i64.signum`

```hd
pub fn signum(self) -> i64
```

-1, 0 or 1, as the value is negative, zero or positive.
See [std-num.sign.signum](spec/std/num.md#r-std-num.sign.signum).

<a id="i64.is_negative"></a>
### `i64.is_negative`

```hd
pub fn is_negative(self) -> bool
```

Whether the value is below zero.
See [std-num.sign.is-negative](spec/std/num.md#r-std-num.sign.is-negative).

<a id="i64.is_positive"></a>
### `i64.is_positive`

```hd
pub fn is_positive(self) -> bool
```

Whether the value is above zero.
See [std-num.sign.is-positive](spec/std/num.md#r-std-num.sign.is-positive).

<a id="i64.unsigned_abs"></a>
### `i64.unsigned_abs`

```hd
pub fn unsigned_abs(self) -> u64
```

The absolute value as the unsigned type of the same width, which holds it for the minimum too.
See [std-num.sign.unsigned-abs](spec/std/num.md#r-std-num.sign.unsigned-abs).

<a id="u8"></a>
## `u8`

```hd
impl u8
```

<a id="u8.widening_mul"></a>
### `u8.widening_mul`

```hd
pub fn widening_mul(self, other: u8) -> (u8, u8)
```

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<a id="u8.abs_diff"></a>
### `u8.abs_diff`

```hd
pub fn abs_diff(self, other: u8) -> u8
```

The absolute difference of the two values.
See [std-num.abs-diff.u8](spec/std/num.md#r-std-num.abs-diff.u8).

<a id="u8.is_power_of_two"></a>
### `u8.is_power_of_two`

```hd
pub fn is_power_of_two(self) -> bool
```

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<a id="u8.next_power_of_two"></a>
### `u8.next_power_of_two`

```hd
pub fn next_power_of_two(self) -> u8
```

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="u16"></a>
## `u16`

```hd
impl u16
```

<a id="u16.widening_mul"></a>
### `u16.widening_mul`

```hd
pub fn widening_mul(self, other: u16) -> (u16, u16)
```

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<a id="u16.abs_diff"></a>
### `u16.abs_diff`

```hd
pub fn abs_diff(self, other: u16) -> u16
```

The absolute difference of the two values.
See [std-num.abs-diff.u16](spec/std/num.md#r-std-num.abs-diff.u16).

<a id="u16.is_power_of_two"></a>
### `u16.is_power_of_two`

```hd
pub fn is_power_of_two(self) -> bool
```

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<a id="u16.next_power_of_two"></a>
### `u16.next_power_of_two`

```hd
pub fn next_power_of_two(self) -> u16
```

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="u32"></a>
## `u32`

```hd
impl u32
```

<a id="u32.widening_mul"></a>
### `u32.widening_mul`

```hd
pub fn widening_mul(self, other: u32) -> (u32, u32)
```

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<a id="u32.abs_diff"></a>
### `u32.abs_diff`

```hd
pub fn abs_diff(self, other: u32) -> u32
```

The absolute difference of the two values.
See [std-num.abs-diff.u32](spec/std/num.md#r-std-num.abs-diff.u32).

<a id="u32.is_power_of_two"></a>
### `u32.is_power_of_two`

```hd
pub fn is_power_of_two(self) -> bool
```

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<a id="u32.next_power_of_two"></a>
### `u32.next_power_of_two`

```hd
pub fn next_power_of_two(self) -> u32
```

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="usize"></a>
## `usize`

```hd
impl usize
```

<a id="usize.widening_mul"></a>
### `usize.widening_mul`

```hd
pub fn widening_mul(self, other: usize) -> (usize, usize)
```

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<a id="usize.abs_diff"></a>
### `usize.abs_diff`

```hd
pub fn abs_diff(self, other: usize) -> usize
```

The absolute difference of the two values.
See [std-num.abs-diff.usize](spec/std/num.md#r-std-num.abs-diff.usize).

<a id="usize.is_power_of_two"></a>
### `usize.is_power_of_two`

```hd
pub fn is_power_of_two(self) -> bool
```

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<a id="usize.next_power_of_two"></a>
### `usize.next_power_of_two`

```hd
pub fn next_power_of_two(self) -> usize
```

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

<a id="u64"></a>
## `u64`

```hd
impl u64
```

<a id="u64.widening_mul"></a>
### `u64.widening_mul`

```hd
pub fn widening_mul(self, other: u64) -> (u64, u64)
```

The exact product, as (low, high) words of this width.
See [std-num.widening.product](spec/std/num.md#r-std-num.widening.product).

<a id="u64.abs_diff"></a>
### `u64.abs_diff`

```hd
pub fn abs_diff(self, other: u64) -> u64
```

The absolute difference of the two values.
See [std-num.abs-diff.u64](spec/std/num.md#r-std-num.abs-diff.u64).

<a id="u64.is_power_of_two"></a>
### `u64.is_power_of_two`

```hd
pub fn is_power_of_two(self) -> bool
```

Whether the value is a power of two: exactly one bit set.
See [std-num.power-of-two.is](spec/std/num.md#r-std-num.power-of-two.is).

<a id="u64.next_power_of_two"></a>
### `u64.next_power_of_two`

```hd
pub fn next_power_of_two(self) -> u64
```

The least power of two not below the value; one past the largest overflows as `*` does.
See [std-num.power-of-two.next](spec/std/num.md#r-std-num.power-of-two.next).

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
