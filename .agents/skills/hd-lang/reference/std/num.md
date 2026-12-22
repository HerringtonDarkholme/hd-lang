# Module `std.num`

Work with integer overflow, bit operations and floating-point math.

## Choosing how to handle overflow

Integer `+`, `-` and `*` panic on overflow. When overflow is possible,
start with `checked_*` or `saturating_*`. The four forms below also apply
to subtraction, multiplication and other operations.

| Addition method | On overflow |
|---|---|
| `checked_add` | Return an empty option. |
| `saturating_add` | Stop at the limit. |
| `wrapping_add` | Wrap around. |
| `overflowing_add` | Return the wrapped value and an overflow flag. |

## Common operations

- **Integers.** Use `abs_diff` for absolute differences and `pow` for powers.
  Integers also support bit counts, rotations, byte conversions, integer
  roots and logarithms, and conversion to and from text in any radix.
- **Floats.** Use the rounding methods, `sqrt`, `powi`, trigonometric
  functions and classification tests.
- **Conversions.** Use `TryFrom` to narrow a number without a panic.

## Generic code

Choose `std.num.Num`, `std.num.Integer`, `std.num.Signed`, `std.num.Unsigned` or `std.num.Float` to describe the numbers
a generic function accepts.

## Examples

```hd
assert_equal(200u8.checked_add(100), .None)
assert_equal(200u8.saturating_add(100), 255)
assert_equal(200u8.wrapping_add(100), 44)
assert_equal(2.pow(10), 1024)
assert_equal(2.7.floor(), 2.0)
```

## Complex numbers

A `std.num.Complex` has `real` and `imag` components of type `f32` or `f64`.
Add, subtract, multiply, divide and negate complex numbers with the usual
operators. You can mix them with floats of the same width. The suffix
`std.num.i` writes an imaginary literal, so `3.0 + 2i` is a complex number. Use it
for signal processing, rotations and anything in the complex plane.

Most programs need the arithmetic, `std.num.Complex.abs` and `std.num.Complex.from_polar`.

```hd
use std.num.{Complex, i}

z := Complex { real: 3.0, imag: 4.0 }
assert_equal(z.abs(), 5.0)
assert_equal((3.0 + 2i).imag, 2.0)
```

## `TryFromIntError`

```hd
@error("out of range integral type conversion attempted")
pub struct TryFromIntError
```

The error of a `TryFrom` between integer types: the value does not fit the target.


- `impl Display for TryFromIntError`
- `impl Error for TryFromIntError`
- `impl Debug for TryFromIntError` (derived)
- `impl Eq for TryFromIntError` (derived)

## `Complex`

```hd
pub struct Complex[T < Float]:
    pub real: T
    pub imag: T
```

A complex number: `real + imag * i`.

### Examples

```hd
use std.num.Complex

z := Complex { real: 1.0, imag: 2.0 }
w := Complex { real: 0.0, imag: 1.0 }
product := z * w
assert_equal(product.real, -2.0)
assert_equal(product.imag, 1.0)
```

### `Complex.real`

```hd
pub real: T
```

The real component.

### `Complex.imag`

```hd
pub imag: T
```

The imaginary component.

### `Complex.conj`

```hd
pub fn conj(self) -> Complex[T]
```

Returns the complex conjugate: the imaginary part negated.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 1.0, imag: 2.0 }.conj().imag, -2.0)
```

### `Complex.abs`

```hd
pub fn abs(self) -> T
```

Returns the magnitude, computed so the squares do not overflow.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 3.0, imag: 4.0 }.abs(), 5.0)
```

### `Complex.arg`

```hd
pub fn arg(self) -> T
```

Returns the angle in radians, from the positive real axis:
`atan2(imag, real)`.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 1.0, imag: 0.0 }.arg(), 0.0)
```

### `Complex.norm_sqr`

```hd
pub fn norm_sqr(self) -> T
```

Returns the sum of the squares of the two parts; cheaper than `std.num.Complex.abs` when
only comparing sizes.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 3.0, imag: 4.0 }.norm_sqr(), 25.0)
```

### `Complex.from_polar`

```hd
pub fn from_polar(radius: T, angle: T) -> Complex[T]
```

Returns the complex number with magnitude `radius` and angle `angle` in
radians.

#### Examples

```hd
use std.num.Complex

p := Complex::from_polar(2.0, 0.0)
assert_equal(p.real, 2.0)
assert_equal(p.imag, 0.0)
```

- `impl Neg for Complex[T]`
- `impl Add[Complex[T]] for Complex[T]`
- `impl Add[T] for Complex[T]`
- `impl Sub[Complex[T]] for Complex[T]`
- `impl Sub[T] for Complex[T]`
- `impl Mul[Complex[T]] for Complex[T]`
- `impl Mul[T] for Complex[T]`
- `impl Div[Complex[T]] for Complex[T]`
- `impl Div[T] for Complex[T]`
- `impl Debug for Complex[T]` (derived)
- `impl Eq for Complex[T]` (derived)

## `ParseNumberError`

```hd
@error
pub enum ParseNumberError:
    @error("cannot parse a number from empty text")
    Empty
    @error("invalid digit at position $position")
    InvalidDigit(position: usize)
    @error("number out of range for its type")
    OutOfRange
```

Why text did not read as a number: it was empty, had an invalid digit, or
did not fit.

`InvalidDigit` carries the position of the first bad character.

### Examples

```hd
use std.num.{Integer, ParseNumberError}

assert_equal(i32::parse_radix("12", 10), .Ok(12))
assert_equal(i32::parse_radix("", 10), .Err(ParseNumberError.Empty))
assert_equal(i32::parse_radix("1x", 10), .Err(ParseNumberError.InvalidDigit(1)))
assert_equal(u8::parse_radix("300", 10), .Err(ParseNumberError.OutOfRange))
```

- `impl Display for ParseNumberError`
- `impl Error for ParseNumberError`
- `impl Debug for ParseNumberError` (derived)
- `impl Eq for ParseNumberError` (derived)

## `Num`

```hd
pub trait Num < AnyVal & Copy & PartialOrd & Display & Add[Out = Self] & Sub[Out = Self] & Mul[
    Out = Self,
] & Div[Out = Self] & Rem[Out = Self]:
    fn zero() -> Self
    fn one() -> Self
    fn from_i64(n: i64) -> Self
```

The trait every built-in number type implements.

Numbers are ordered, copyable, printable and closed under `+`, `-`, `*`, `/`
and `%`. Use it as a bound for code that works on any number, with `zero()`,
`one()` and `from_i64`. The trait is sealed: only the built-in types
implement it.

### Examples

```hd
use std.num.Num

fn sum_all[N < Num](items: &List[N]) -> N:
    let mut total = N::zero()
    for item in items:
        total = total + *item
    total

assert_equal(sum_all(&[1, 2, 3]), 6)
assert_equal(sum_all(&[0.5, 0.25]), 0.75)
```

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

The trait every built-in integer type implements.

It adds a total order, bitwise operators, shifts, `max_value()` and
`min_value()`.

### Panics

`to_u64` and `from_u64` convert, and panic with `integer-overflow` when the
value does not fit.

### Examples

```hd
use std.num.Integer

assert_equal(u8::max_value(), 255)
assert_equal(i8::min_value(), -128)
assert_equal(i32::from_u64(7), 7)
```

### `Integer.max_value`

```hd
fn max_value() -> Self
```

The greatest value this integer type can hold.

### `Integer.min_value`

```hd
fn min_value() -> Self
```

The least value this integer type can hold.

## `Signed`

```hd
pub trait Signed < Integer:
    type Unsigned < Unsigned
    fn cast_unsigned(self) -> Self::Unsigned
```

The signed integer types and their same-width unsigned counterparts.

### Examples

```hd
use std.num.Signed

fn magnitude[N < Signed](n: N) -> N::Unsigned:
    n.unsigned_abs()

assert_equal(magnitude(-128i8), 128u8)
```

### `Signed.Unsigned`

```hd
type Unsigned < Unsigned
```

The unsigned integer type with the same number of bits.

### `Signed.cast_unsigned`

```hd
fn cast_unsigned(self) -> Self::Unsigned
```

Reads the same bits as an unsigned integer of the same width.

## `Unsigned`

```hd
pub trait Unsigned < Integer:
    fn to_index(self) -> usize
```

The trait the unsigned integer types implement; it adds `std.num.Unsigned.to_index`, the value as a list index.


### `Unsigned.to_index`

```hd
fn to_index(self) -> usize
```

The value as a list index: itself on `usize`, widened from a narrower
type, and `usize`'s greatest value for a `u64` past it, which no list reaches.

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

The trait of `f32` and `f64`, for code generic over float width.

It carries the common math functions, such as `sqrt`, `sin`, `exp` and
`atan2`, so a function over `F < Float` can use them.

### Examples

```hd
use std.num.Float

fn length[F < Float](x: F, y: F) -> F:
    (x * x + y * y).sqrt()

assert_equal(length(3.0, 4.0), 5.0)
```

### `Float.sqrt`

```hd
fn sqrt(self) -> Self
```

The square root, as on the concrete floating-point type.

### `Float.sin`

```hd
fn sin(self) -> Self
```

The sine, as on the concrete floating-point type.

### `Float.cos`

```hd
fn cos(self) -> Self
```

The cosine, as on the concrete floating-point type.

### `Float.tan`

```hd
fn tan(self) -> Self
```

The tangent, as on the concrete floating-point type.

### `Float.atan2`

```hd
fn atan2(self, x: Self) -> Self
```

The four-quadrant angle of `(self, x)`, as on the concrete type.

### `Float.exp`

```hd
fn exp(self) -> Self
```

The natural exponential, as on the concrete floating-point type.

### `Float.ln`

```hd
fn ln(self) -> Self
```

The natural logarithm, as on the concrete floating-point type.

### `Float.powf`

```hd
fn powf(self, exponent: Self) -> Self
```

Floating-point power, as on the concrete floating-point type.

### `Float.abs`

```hd
fn abs(self) -> Self
```

The magnitude, as on the concrete floating-point type.

### `Float.floor`

```hd
fn floor(self) -> Self
```

The largest whole value not above `self`, as on the concrete type.

### `Float.hypot`

```hd
fn hypot(self, other: Self) -> Self
```

The magnitude of the pair without overflowing its intermediate squares.

### `Float.from_f64`

```hd
fn from_f64(value: f64) -> Self
```

The nearest value to `value`; f64 retains its value.

### `Float.to_f64`

```hd
fn to_f64(self) -> f64
```

This value as f64, exactly for both floating-point widths.

## `i`

```hd
@num_suffix
pub fn i[N < Num](value: N) -> Complex[f64]
```

The imaginary literal suffix: `2i` is a `Complex[f64]` with real part zero.

Import it with `use std.num.i`.

### Examples

```hd
use std.num.i

assert_equal((3.0 + 2i).real, 3.0)
assert_equal((3.0 + 2i).imag, 2.0)
```

## `N`

```hd
impl[N < Integer] N
```

### `N.checked_add`

```hd
pub fn checked_add(self, other: N) -> N?
```

Returns the sum, or `.None` when it overflows the type.

Use it when overflow is possible and you want to handle it.

#### Panics

Plain `+` panics on overflow.

#### Examples

```hd
assert_equal(200u8.checked_add(50), .Some(250))
assert_equal(200u8.checked_add(100), .None)
```

### `N.checked_sub`

```hd
pub fn checked_sub(self, other: N) -> N?
```

Returns the difference, or `.None` when it overflows the type.

#### Examples

```hd
assert_equal(5u8.checked_sub(6), .None)
assert_equal(5u8.checked_sub(5), .Some(0))
```

### `N.checked_mul`

```hd
pub fn checked_mul(self, other: N) -> N?
```

Returns the product, or `.None` when it overflows the type.

#### Examples

```hd
assert_equal(100u8.checked_mul(3), .None)
assert_equal(100u8.checked_mul(2), .Some(200))
```

### `N.checked_div`

```hd
pub fn checked_div(self, other: N) -> N?
```

Returns the quotient, or `.None` for a zero divisor or an overflowing
division.

#### Panics

Plain `/` panics on a zero divisor.

#### Examples

```hd
assert_equal(10.checked_div(0), .None)
assert_equal(10.checked_div(3), .Some(3))
```

### `N.wrapping_add`

```hd
pub fn wrapping_add(self, other: N) -> N
```

Returns the sum, wrapping around at the type's limits.

Use it for hashes and counters where wrap-around is the intent.

#### Examples

```hd
assert_equal(200u8.wrapping_add(100), 44)
```

### `N.wrapping_sub`

```hd
pub fn wrapping_sub(self, other: N) -> N
```

Returns the difference, wrapping around at the type's limits.

#### Examples

```hd
assert_equal(0u8.wrapping_sub(1), 255)
```

### `N.wrapping_mul`

```hd
pub fn wrapping_mul(self, other: N) -> N
```

Returns the product, wrapping around at the type's limits.

#### Examples

```hd
assert_equal(200u8.wrapping_mul(2), 144)
```

### `N.saturating_add`

```hd
pub fn saturating_add(self, other: N) -> N
```

Returns the sum, stopping at the type's greatest or least value instead
of overflowing.

#### Examples

```hd
use std.num.Integer

assert_equal(200u8.saturating_add(100), 255)
assert_equal(i8::min_value().saturating_add(-1), -128)
```

### `N.saturating_sub`

```hd
pub fn saturating_sub(self, other: N) -> N
```

Returns the difference, stopping at the type's limit instead of
overflowing.

#### Examples

```hd
assert_equal(5u8.saturating_sub(10), 0)
```

### `N.count_ones`

```hd
pub fn count_ones(self) -> u32
```

Returns the number of 1 bits.

#### Examples

```hd
assert_equal(u8(0b1011).count_ones(), 3)
```

### `N.leading_zeros`

```hd
pub fn leading_zeros(self) -> u32
```

Returns the number of 0 bits before the first 1, from the top.

#### Examples

```hd
assert_equal(1u32.leading_zeros(), 31)
```

### `N.trailing_zeros`

```hd
pub fn trailing_zeros(self) -> u32
```

Returns the number of 0 bits after the last 1, from the bottom.

#### Examples

```hd
assert_equal(8u32.trailing_zeros(), 3)
```

### `N.rotate_left`

```hd
pub fn rotate_left(self, count: u32) -> N
```

Shifts the bits left by `count`, moving those that fall off back in at
the bottom.

#### Examples

```hd
assert_equal(1u8.rotate_left(3), 8)
assert_equal(128u8.rotate_left(1), 1)
```

### `N.rotate_right`

```hd
pub fn rotate_right(self, count: u32) -> N
```

Shifts the bits right by `count`, moving those that fall off back in at
the top.

#### Examples

```hd
assert_equal(1u8.rotate_right(1), 128)
```

### `N.pow`

```hd
pub fn pow(self, exp: u32) -> N
```

Raises the number to the power `exp`.

#### Panics

Panics when the result overflows; use `checked_pow` to handle that.

#### Examples

```hd
assert_equal(2.pow(10), 1024)
```

### `N.checked_neg`

```hd
pub fn checked_neg(self) -> N?
```

Returns the negation, or `.None` when it overflows, as for the least
signed value.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_neg(), .None)
assert_equal(5i32.checked_neg(), .Some(-5))
```

### `N.checked_rem`

```hd
pub fn checked_rem(self, other: N) -> N?
```

Returns the remainder, or `.None` for a zero divisor or overflow.

#### Examples

```hd
assert_equal(10.checked_rem(0), .None)
assert_equal(10.checked_rem(3), .Some(1))
```

### `N.checked_pow`

```hd
pub fn checked_pow(self, exp: u32) -> N?
```

Returns the power, or `.None` when it overflows.

#### Examples

```hd
assert_equal(2u8.checked_pow(8), .None)
assert_equal(2u8.checked_pow(7), .Some(128))
```

### `N.checked_shl`

```hd
pub fn checked_shl(self, count: u32) -> N?
```

Returns the left shift, or `.None` when `count` is not less than the bit
width.

#### Examples

```hd
assert_equal(1u8.checked_shl(8), .None)
assert_equal(1u8.checked_shl(3), .Some(8))
```

### `N.saturating_mul`

```hd
pub fn saturating_mul(self, other: N) -> N
```

Returns the product, stopping at the type's limit instead of
overflowing.

#### Examples

```hd
assert_equal(100u8.saturating_mul(3), 255)
```

### `N.overflowing_add`

```hd
pub fn overflowing_add(self, other: N) -> (N, bool)
```

Returns the wrapped sum and whether it overflowed.

#### Examples

```hd
assert_equal(200u8.overflowing_add(100), (44, true))
assert_equal(1u8.overflowing_add(1), (2, false))
```

### `N.overflowing_sub`

```hd
pub fn overflowing_sub(self, other: N) -> (N, bool)
```

Returns the wrapped difference and whether it overflowed.

#### Examples

```hd
assert_equal(0u8.overflowing_sub(1), (255, true))
```

### `N.overflowing_mul`

```hd
pub fn overflowing_mul(self, other: N) -> (N, bool)
```

Returns the wrapped product and whether it overflowed.

#### Examples

```hd
assert_equal(100u8.overflowing_mul(3), (44, true))
```

### `N.overflowing_div`

```hd
pub fn overflowing_div(self, other: N) -> (N, bool)
```

Returns the quotient and whether it overflowed.

#### Examples

```hd
assert_equal(10.overflowing_div(3), (3, false))
```

### `N.overflowing_rem`

```hd
pub fn overflowing_rem(self, other: N) -> (N, bool)
```

Returns the remainder and whether it overflowed.

#### Examples

```hd
assert_equal(10.overflowing_rem(3), (1, false))
```

### `N.overflowing_neg`

```hd
pub fn overflowing_neg(self) -> (N, bool)
```

Returns the wrapped negation and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_neg(), (-128, true))
```

### `N.overflowing_shl`

```hd
pub fn overflowing_shl(self, count: u32) -> (N, bool)
```

Returns the shifted value, with the count taken modulo the width, and
whether the count was too large.

#### Examples

```hd
assert_equal(1u8.overflowing_shl(9), (2, true))
```

### `N.overflowing_shr`

```hd
pub fn overflowing_shr(self, count: u32) -> (N, bool)
```

Returns the shifted value, with the count taken modulo the width, and
whether the count was too large.

#### Examples

```hd
assert_equal(8u8.overflowing_shr(9), (4, true))
```

### `N.overflowing_pow`

```hd
pub fn overflowing_pow(self, exp: u32) -> (N, bool)
```

Returns the wrapped power and whether it overflowed.

#### Examples

```hd
assert_equal(2u8.overflowing_pow(8), (0, true))
```

### `N.overflowing_div_euclid`

```hd
pub fn overflowing_div_euclid(self, other: N) -> (N, bool)
```

Returns the Euclidean quotient and whether it overflowed.

#### Examples

```hd
assert_equal((-7).overflowing_div_euclid(2), (-4, false))
```

### `N.overflowing_rem_euclid`

```hd
pub fn overflowing_rem_euclid(self, other: N) -> (N, bool)
```

Returns the Euclidean remainder and whether it overflowed.

#### Examples

```hd
assert_equal((-7).overflowing_rem_euclid(2), (1, false))
```

### `N.count_zeros`

```hd
pub fn count_zeros(self) -> u32
```

Returns the number of 0 bits.

#### Examples

```hd
assert_equal(u8(0b1011).count_zeros(), 5)
```

### `N.leading_ones`

```hd
pub fn leading_ones(self) -> u32
```

Returns the number of 1 bits before the first 0, from the top.

#### Examples

```hd
assert_equal(u8(0b1110_0000).leading_ones(), 3)
```

### `N.trailing_ones`

```hd
pub fn trailing_ones(self) -> u32
```

Returns the number of 1 bits after the last 0, from the bottom.

#### Examples

```hd
assert_equal(7u8.trailing_ones(), 3)
```

### `N.swap_bytes`

```hd
pub fn swap_bytes(self) -> N
```

Reverses the order of the bytes.

#### Examples

```hd
assert_equal(u16(0x1234).swap_bytes(), u16(0x3412))
```

### `N.reverse_bits`

```hd
pub fn reverse_bits(self) -> N
```

Reverses the order of the bits.

#### Examples

```hd
assert_equal(1u8.reverse_bits(), 128)
```

### `N.to_le_bytes`

```hd
pub fn to_le_bytes(self) -> List[u8]
```

Returns the bytes in little-endian order, least significant first.

#### Examples

```hd
assert_equal(1u32.to_le_bytes(), [1u8, 0, 0, 0])
```

### `N.to_be_bytes`

```hd
pub fn to_be_bytes(self) -> List[u8]
```

Returns the bytes in big-endian order, most significant first.

#### Examples

```hd
assert_equal(1u32.to_be_bytes(), [0u8, 0, 0, 1])
```

### `N.from_le_bytes`

```hd
pub fn from_le_bytes(bytes: List[u8]) -> N
```

Reads a number from little-endian bytes.

#### Panics

Panics when the list is not the type's byte width.

#### Examples

```hd
assert_equal(u32::from_le_bytes([1u8, 0, 0, 0]), 1)
```

### `N.from_be_bytes`

```hd
pub fn from_be_bytes(bytes: List[u8]) -> N
```

Reads a number from big-endian bytes.

#### Panics

Panics when the list is not the type's byte width.

#### Examples

```hd
assert_equal(u32::from_be_bytes([0u8, 0, 0, 1]), 1)
```

### `N.ilog2`

```hd
pub fn ilog2(self) -> u32
```

Returns the base-2 logarithm, rounded down.

#### Panics

Panics when the number is not positive.

#### Examples

```hd
assert_equal(1000.ilog2(), 9)
```

### `N.ilog10`

```hd
pub fn ilog10(self) -> u32
```

Returns the base-10 logarithm, rounded down.

#### Panics

Panics when the number is not positive.

#### Examples

```hd
assert_equal(1000.ilog10(), 3)
```

### `N.isqrt`

```hd
pub fn isqrt(self) -> N
```

Returns the integer square root, rounded down.

#### Panics

Panics when the number is negative.

#### Examples

```hd
assert_equal(10.isqrt(), 3)
```

### `N.div_ceil`

```hd
pub fn div_ceil(self, other: N) -> N
```

Returns the quotient rounded up.

#### Examples

```hd
assert_equal(7.div_ceil(2), 4)
```

### `N.div_euclid`

```hd
pub fn div_euclid(self, other: N) -> N
```

Returns the quotient rounded so the remainder is never negative.

#### Examples

```hd
assert_equal((-7).div_euclid(2), -4)
assert_equal(7.div_euclid(2), 3)
```

### `N.rem_euclid`

```hd
pub fn rem_euclid(self, other: N) -> N
```

Returns the remainder, never negative; use it for wrapping an index.

#### Examples

```hd
assert_equal((-7).rem_euclid(2), 1)
assert_equal(7.rem_euclid(2), 1)
```

### `N.midpoint`

```hd
pub fn midpoint(self, other: N) -> N
```

Returns the average, rounded down, without overflowing.

#### Examples

```hd
assert_equal(10.midpoint(20), 15)
assert_equal(250u8.midpoint(254), 252)
```

### `N.to_radix`

```hd
pub fn to_radix(self, radix: u32) -> string
```

Returns the number as text in base `radix`, from 2 to 36, with lowercase
digits.

#### Examples

```hd
assert_equal(255.to_radix(16), "ff")
assert_equal(5.to_radix(2), "101")
```

### `N.parse_radix`

```hd
pub fn parse_radix(text: string, radix: u32) -> Result[N, ParseNumberError]
```

Reads a number from text in base `radix`, from 2 to 36.

#### Errors

Returns a `std.num.ParseNumberError` for empty text, an invalid digit, or a
value out of range.

#### Examples

```hd
assert_equal(i32::parse_radix("ff", 16), .Ok(255))
assert(i32::parse_radix("zz", 10).is_err())
```

`impl[N < Signed] N`

### `N.checked_abs`

```hd
pub fn checked_abs(self) -> N?
```

Returns the absolute value, or `.None` for the least value, which has no
positive form.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_abs(), .None)
assert_equal((-5i32).checked_abs(), .Some(5))
```

### `N.overflowing_abs`

```hd
pub fn overflowing_abs(self) -> (N, bool)
```

Returns the absolute value, wrapped, and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_abs(), (-128, true))
```

### `N.signum`

```hd
pub fn signum(self) -> N
```

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

### `N.is_negative`

```hd
pub fn is_negative(self) -> bool
```

Tells whether the number is below zero.

#### Examples

```hd
assert((-1i32).is_negative())
```

### `N.is_positive`

```hd
pub fn is_positive(self) -> bool
```

Tells whether the number is above zero.

#### Examples

```hd
assert(1i32.is_positive())
```

### `N.unsigned_abs`

```hd
pub fn unsigned_abs(self) -> N::Unsigned
```

Returns the absolute value as the unsigned type, so the least value does
not overflow.

#### Examples

```hd
assert_equal((-3i32).unsigned_abs(), 3u32)
```

`impl[N < Unsigned] N`

### `N.is_power_of_two`

```hd
pub fn is_power_of_two(self) -> bool
```

Tells whether exactly one bit is set.

#### Examples

```hd
assert(8u32.is_power_of_two())
assert(!6u32.is_power_of_two())
```

### `N.next_power_of_two`

```hd
pub fn next_power_of_two(self) -> N
```

Returns the smallest power of two that is at least the number.

#### Panics

Panics when it would overflow the type.

#### Examples

```hd
assert_equal(5u8.next_power_of_two(), 8)
```

## `i8`

```hd
impl i8
```

### `i8.abs_diff`

```hd
pub fn abs_diff(self, other: i8) -> u8
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

### `i8.abs`

```hd
pub fn abs(self) -> i8
```

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `i8.checked_abs` or `i8.unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

## `i16`

```hd
impl i16
```

### `i16.abs_diff`

```hd
pub fn abs_diff(self, other: i16) -> u16
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

### `i16.abs`

```hd
pub fn abs(self) -> i16
```

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `i16.checked_abs` or `i16.unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

## `i32`

```hd
impl i32
```

### `i32.abs_diff`

```hd
pub fn abs_diff(self, other: i32) -> u32
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

### `i32.abs`

```hd
pub fn abs(self) -> i32
```

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `i32.checked_abs` or `i32.unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

## `i64`

```hd
impl i64
```

### `i64.abs_diff`

```hd
pub fn abs_diff(self, other: i64) -> u64
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

### `i64.abs`

```hd
pub fn abs(self) -> i64
```

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `i64.checked_abs` or `i64.unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

## `u8`

```hd
impl u8
```

### `u8.widening_mul`

```hd
pub fn widening_mul(self, other: u8) -> (u8, u8)
```

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

### `u8.abs_diff`

```hd
pub fn abs_diff(self, other: u8) -> u8
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

## `u16`

```hd
impl u16
```

### `u16.widening_mul`

```hd
pub fn widening_mul(self, other: u16) -> (u16, u16)
```

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

### `u16.abs_diff`

```hd
pub fn abs_diff(self, other: u16) -> u16
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

## `u32`

```hd
impl u32
```

### `u32.widening_mul`

```hd
pub fn widening_mul(self, other: u32) -> (u32, u32)
```

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

### `u32.abs_diff`

```hd
pub fn abs_diff(self, other: u32) -> u32
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

## `usize`

```hd
impl usize
```

### `usize.widening_mul`

```hd
pub fn widening_mul(self, other: usize) -> (usize, usize)
```

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

### `usize.abs_diff`

```hd
pub fn abs_diff(self, other: usize) -> usize
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

## `u64`

```hd
impl u64
```

### `u64.widening_mul`

```hd
pub fn widening_mul(self, other: u64) -> (u64, u64)
```

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

### `u64.abs_diff`

```hd
pub fn abs_diff(self, other: u64) -> u64
```

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

## `f64`

```hd
impl f64
```

### `f64.to_bits`

```hd
pub fn to_bits(self) -> u64
```

Returns the IEEE 754 bit pattern of the float.

#### Examples

```hd
assert_equal(1.0.to_bits(), u64(0x3ff0000000000000))
```

### `f64.from_bits`

```hd
pub fn from_bits(bits: u64) -> f64
```

Returns the float whose IEEE 754 bit pattern is `bits`.

#### Examples

```hd
assert_equal(f64::from_bits(u64(0x3ff0000000000000)), 1.0)
```

### `f64.pi`

```hd
pub fn pi() -> f64
```

Returns the circle constant pi.

#### Examples

```hd
assert(f64::pi() > 3.14159 && f64::pi() < 3.1416)
```

### `f64.e`

```hd
pub fn e() -> f64
```

Returns Euler's number.

#### Examples

```hd
assert(f64::e() > 2.718 && f64::e() < 2.719)
```

### `f64.total_cmp`

```hd
pub fn total_cmp(self, other: f64) -> Ordering
```

Returns a total order over floats, where NaN sorts after every number
and `-0.0` before `0.0`.

Use it to sort floats; `partial_cmp` cannot order NaN.

#### Examples

```hd
use std.cmp.Ordering

assert_equal(1.0.total_cmp(2.0), Ordering.Less)
```

### `f64.is_nan`

```hd
pub fn is_nan(self) -> bool
```

Tells whether the value is NaN, which compares unequal even to itself.

#### Examples

```hd
assert((0.0 / 0.0).is_nan())
assert(!1.0.is_nan())
```

### `f64.is_finite`

```hd
pub fn is_finite(self) -> bool
```

Tells whether the value is neither infinite nor NaN.

#### Examples

```hd
assert(1.0.is_finite())
assert(!(1.0 / 0.0).is_finite())
```

### `f64.is_infinite`

```hd
pub fn is_infinite(self) -> bool
```

Tells whether the value is positive or negative infinity.

#### Examples

```hd
assert((1.0 / 0.0).is_infinite())
```

### `f64.to_fixed`

```hd
pub fn to_fixed(self, digits: usize) -> string
```

Returns the number as text with exactly `digits` digits after the point.

#### Examples

```hd
assert_equal(3.14159.to_fixed(2), "3.14")
assert_equal(2.0.to_fixed(1), "2.0")
```

### `f64.to_precision`

```hd
pub fn to_precision(self, digits: u32) -> string
```

Returns the number as text with `digits` significant digits.

#### Examples

```hd
assert_equal(1234.5678.to_precision(3), "1.23e+3")
assert_equal(0.5.to_precision(2), "0.50")
```

### `f64.abs`

```hd
pub fn abs(self) -> f64
```

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `checked_abs` or `unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

### `f64.trunc`

```hd
pub fn trunc(self) -> f64
```

Returns the integer part, rounding toward zero.

#### Examples

```hd
assert_equal(2.9.trunc(), 2.0)
assert_equal((-2.9).trunc(), -2.0)
```

### `f64.floor`

```hd
pub fn floor(self) -> f64
```

Returns the largest whole number not above the value.

#### Examples

```hd
assert_equal(2.7.floor(), 2.0)
assert_equal((-2.1).floor(), -3.0)
```

### `f64.ceil`

```hd
pub fn ceil(self) -> f64
```

Returns the smallest whole number not below the value.

#### Examples

```hd
assert_equal(2.1.ceil(), 3.0)
```

### `f64.round`

```hd
pub fn round(self) -> f64
```

Returns the nearest whole number, with halves rounded away from zero.

#### Examples

```hd
assert_equal(2.5.round(), 3.0)
assert_equal((-2.5).round(), -3.0)
```

### `f64.round_ties_even`

```hd
pub fn round_ties_even(self) -> f64
```

Returns the nearest whole number, with halves rounded to the even one.

#### Examples

```hd
assert_equal(2.5.round_ties_even(), 2.0)
assert_equal(3.5.round_ties_even(), 4.0)
```

### `f64.copysign`

```hd
pub fn copysign(self, sign: f64) -> f64
```

Returns the magnitude of the value with the sign of `sign`.

#### Examples

```hd
assert_equal(3.0.copysign(-1.0), -3.0)
```

### `f64.sqrt`

```hd
pub fn sqrt(self) -> f64
```

Returns the square root, correctly rounded; a negative value gives NaN.

#### Examples

```hd
assert_equal(9.0.sqrt(), 3.0)
assert((-1.0).sqrt().is_nan())
```

### `f64.min`

```hd
pub fn min(self, other: f64) -> f64
```

Returns the smaller of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.min(2.5), 1.5)
```

### `f64.max`

```hd
pub fn max(self, other: f64) -> f64
```

Returns the larger of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.max(2.5), 2.5)
```

### `f64.sin`

```hd
pub fn sin(self) -> f64
```

Returns the sine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.sin(), 0.0)
```

### `f64.cos`

```hd
pub fn cos(self) -> f64
```

Returns the cosine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.cos(), 1.0)
```

### `f64.tan`

```hd
pub fn tan(self) -> f64
```

The tangent of this angle in radians.

### `f64.asin`

```hd
pub fn asin(self) -> f64
```

The principal arcsine in radians.

### `f64.acos`

```hd
pub fn acos(self) -> f64
```

The principal arccosine in radians.

### `f64.atan`

```hd
pub fn atan(self) -> f64
```

The principal arctangent in radians.

### `f64.atan2`

```hd
pub fn atan2(self, x: f64) -> f64
```

Returns the angle of the point `(x, self)` in radians, in the right
quadrant.

#### Examples

```hd
assert_equal(0.0.atan2(1.0), 0.0)
```

### `f64.sinh`

```hd
pub fn sinh(self) -> f64
```

The hyperbolic sine.

### `f64.cosh`

```hd
pub fn cosh(self) -> f64
```

The hyperbolic cosine.

### `f64.tanh`

```hd
pub fn tanh(self) -> f64
```

The hyperbolic tangent.

### `f64.asinh`

```hd
pub fn asinh(self) -> f64
```

The inverse hyperbolic sine.

### `f64.acosh`

```hd
pub fn acosh(self) -> f64
```

The inverse hyperbolic cosine; NaN below 1.

### `f64.atanh`

```hd
pub fn atanh(self) -> f64
```

The inverse hyperbolic tangent; NaN outside [-1, 1].

### `f64.exp`

```hd
pub fn exp(self) -> f64
```

Returns e raised to the value.

#### Examples

```hd
assert_equal(0.0.exp(), 1.0)
```

### `f64.exp2`

```hd
pub fn exp2(self) -> f64
```

Two raised to this value.

### `f64.exp_m1`

```hd
pub fn exp_m1(self) -> f64
```

The natural exponential less one, accurate near zero.

### `f64.ln`

```hd
pub fn ln(self) -> f64
```

Returns the natural logarithm; a negative value gives NaN.

#### Examples

```hd
assert_equal(1.0.ln(), 0.0)
```

### `f64.log2`

```hd
pub fn log2(self) -> f64
```

Returns the base-2 logarithm.

#### Examples

```hd
assert_equal(8.0.log2(), 3.0)
```

### `f64.log10`

```hd
pub fn log10(self) -> f64
```

Returns the base-10 logarithm.

#### Examples

```hd
assert_equal(1000.0.log10(), 3.0)
```

### `f64.ln_1p`

```hd
pub fn ln_1p(self) -> f64
```

The natural logarithm of one plus this value, accurate near zero.

### `f64.cbrt`

```hd
pub fn cbrt(self) -> f64
```

Returns the cube root.

#### Examples

```hd
assert_equal(27.0.cbrt(), 3.0)
```

### `f64.hypot`

```hd
pub fn hypot(self, other: f64) -> f64
```

Returns the length of the hypotenuse, `sqrt(x*x + y*y)`, without
overflowing early.

#### Examples

```hd
assert_equal(3.0.hypot(4.0), 5.0)
```

### `f64.mul_add`

```hd
pub fn mul_add(self, a: f64, b: f64) -> f64
```

Returns `self * a + b` with one rounding.

#### Examples

```hd
assert_equal(2.0.mul_add(3.0, 1.0), 7.0)
```

### `f64.powf`

```hd
pub fn powf(self, exponent: f64) -> f64
```

Raises the float to a float power.

#### Examples

```hd
assert_equal(9.0.powf(0.5), 3.0)
```

### `f64.powi`

```hd
pub fn powi(self, exponent: i32) -> f64
```

Raises the float to an integer power, which is faster and more exact
than `std.num.f64.powf`.

#### Examples

```hd
assert_equal(2.0.powi(3), 8.0)
assert_equal(2.0.powi(-1), 0.5)
```

### `f64.signum`

```hd
pub fn signum(self) -> f64
```

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

### `f64.fract`

```hd
pub fn fract(self) -> f64
```

The fractional part: the value minus its integer part, with the value's sign.

### `f64.recip`

```hd
pub fn recip(self) -> f64
```

The reciprocal, `1 / self`.

### `f64.log`

```hd
pub fn log(self, base: f64) -> f64
```

The logarithm in `base`: the natural logarithm over `base`'s.

### `f64.to_degrees`

```hd
pub fn to_degrees(self) -> f64
```

This angle in radians, converted to degrees.

### `f64.to_radians`

```hd
pub fn to_radians(self) -> f64
```

This angle in degrees, converted to radians.

### `f64.div_euclid`

```hd
pub fn div_euclid(self, other: f64) -> f64
```

Returns the quotient rounded so the remainder is never negative.

#### Examples

```hd
assert_equal((-7).div_euclid(2), -4)
assert_equal(7.div_euclid(2), 3)
```

### `f64.rem_euclid`

```hd
pub fn rem_euclid(self, other: f64) -> f64
```

Returns the remainder, never negative; use it for wrapping an index.

#### Examples

```hd
assert_equal((-7).rem_euclid(2), 1)
assert_equal(7.rem_euclid(2), 1)
```

### `f64.is_sign_negative`

```hd
pub fn is_sign_negative(self) -> bool
```

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.

### `f64.is_sign_positive`

```hd
pub fn is_sign_positive(self) -> bool
```

True when the sign bit is clear.

### `f64.is_normal`

```hd
pub fn is_normal(self) -> bool
```

True when the value is neither zero, subnormal, infinite nor NaN.

## `f32`

```hd
impl f32
```

### `f32.to_bits`

```hd
pub fn to_bits(self) -> u32
```

Returns the IEEE 754 bit pattern of the float.

#### Examples

```hd
assert_equal(1.0.to_bits(), u64(0x3ff0000000000000))
```

### `f32.from_bits`

```hd
pub fn from_bits(bits: u32) -> f32
```

Returns the float whose IEEE 754 bit pattern is `bits`.

#### Examples

```hd
assert_equal(f64::from_bits(u64(0x3ff0000000000000)), 1.0)
```

### `f32.pi`

```hd
pub fn pi() -> f32
```

Returns the circle constant pi.

#### Examples

```hd
assert(f64::pi() > 3.14159 && f64::pi() < 3.1416)
```

### `f32.e`

```hd
pub fn e() -> f32
```

Returns Euler's number.

#### Examples

```hd
assert(f64::e() > 2.718 && f64::e() < 2.719)
```

### `f32.total_cmp`

```hd
pub fn total_cmp(self, other: f32) -> Ordering
```

Returns a total order over floats, where NaN sorts after every number
and `-0.0` before `0.0`.

Use it to sort floats; `partial_cmp` cannot order NaN.

#### Examples

```hd
use std.cmp.Ordering

assert_equal(1.0.total_cmp(2.0), Ordering.Less)
```

### `f32.is_nan`

```hd
pub fn is_nan(self) -> bool
```

Tells whether the value is NaN, which compares unequal even to itself.

#### Examples

```hd
assert((0.0 / 0.0).is_nan())
assert(!1.0.is_nan())
```

### `f32.is_finite`

```hd
pub fn is_finite(self) -> bool
```

Tells whether the value is neither infinite nor NaN.

#### Examples

```hd
assert(1.0.is_finite())
assert(!(1.0 / 0.0).is_finite())
```

### `f32.is_infinite`

```hd
pub fn is_infinite(self) -> bool
```

Tells whether the value is positive or negative infinity.

#### Examples

```hd
assert((1.0 / 0.0).is_infinite())
```

### `f32.to_precision`

```hd
pub fn to_precision(self, digits: u32) -> string
```

Returns the number as text with `digits` significant digits.

#### Examples

```hd
assert_equal(1234.5678.to_precision(3), "1.23e+3")
assert_equal(0.5.to_precision(2), "0.50")
```

### `f32.abs`

```hd
pub fn abs(self) -> f32
```

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `checked_abs` or `unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

### `f32.trunc`

```hd
pub fn trunc(self) -> f32
```

Returns the integer part, rounding toward zero.

#### Examples

```hd
assert_equal(2.9.trunc(), 2.0)
assert_equal((-2.9).trunc(), -2.0)
```

### `f32.floor`

```hd
pub fn floor(self) -> f32
```

Returns the largest whole number not above the value.

#### Examples

```hd
assert_equal(2.7.floor(), 2.0)
assert_equal((-2.1).floor(), -3.0)
```

### `f32.ceil`

```hd
pub fn ceil(self) -> f32
```

Returns the smallest whole number not below the value.

#### Examples

```hd
assert_equal(2.1.ceil(), 3.0)
```

### `f32.round`

```hd
pub fn round(self) -> f32
```

Returns the nearest whole number, with halves rounded away from zero.

#### Examples

```hd
assert_equal(2.5.round(), 3.0)
assert_equal((-2.5).round(), -3.0)
```

### `f32.round_ties_even`

```hd
pub fn round_ties_even(self) -> f32
```

Returns the nearest whole number, with halves rounded to the even one.

#### Examples

```hd
assert_equal(2.5.round_ties_even(), 2.0)
assert_equal(3.5.round_ties_even(), 4.0)
```

### `f32.copysign`

```hd
pub fn copysign(self, sign: f32) -> f32
```

Returns the magnitude of the value with the sign of `sign`.

#### Examples

```hd
assert_equal(3.0.copysign(-1.0), -3.0)
```

### `f32.sqrt`

```hd
pub fn sqrt(self) -> f32
```

Returns the square root, correctly rounded; a negative value gives NaN.

#### Examples

```hd
assert_equal(9.0.sqrt(), 3.0)
assert((-1.0).sqrt().is_nan())
```

### `f32.min`

```hd
pub fn min(self, other: f32) -> f32
```

Returns the smaller of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.min(2.5), 1.5)
```

### `f32.max`

```hd
pub fn max(self, other: f32) -> f32
```

Returns the larger of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.max(2.5), 2.5)
```

### `f32.sin`

```hd
pub fn sin(self) -> f32
```

Returns the sine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.sin(), 0.0)
```

### `f32.cos`

```hd
pub fn cos(self) -> f32
```

Returns the cosine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.cos(), 1.0)
```

### `f32.tan`

```hd
pub fn tan(self) -> f32
```

The tangent of this angle in radians.

### `f32.asin`

```hd
pub fn asin(self) -> f32
```

The principal arcsine in radians.

### `f32.acos`

```hd
pub fn acos(self) -> f32
```

The principal arccosine in radians.

### `f32.atan`

```hd
pub fn atan(self) -> f32
```

The principal arctangent in radians.

### `f32.atan2`

```hd
pub fn atan2(self, x: f32) -> f32
```

Returns the angle of the point `(x, self)` in radians, in the right
quadrant.

#### Examples

```hd
assert_equal(0.0.atan2(1.0), 0.0)
```

### `f32.sinh`

```hd
pub fn sinh(self) -> f32
```

The hyperbolic sine.

### `f32.cosh`

```hd
pub fn cosh(self) -> f32
```

The hyperbolic cosine.

### `f32.tanh`

```hd
pub fn tanh(self) -> f32
```

The hyperbolic tangent.

### `f32.asinh`

```hd
pub fn asinh(self) -> f32
```

The inverse hyperbolic sine.

### `f32.acosh`

```hd
pub fn acosh(self) -> f32
```

The inverse hyperbolic cosine; NaN below 1.

### `f32.atanh`

```hd
pub fn atanh(self) -> f32
```

The inverse hyperbolic tangent; NaN outside [-1, 1].

### `f32.exp`

```hd
pub fn exp(self) -> f32
```

Returns e raised to the value.

#### Examples

```hd
assert_equal(0.0.exp(), 1.0)
```

### `f32.exp2`

```hd
pub fn exp2(self) -> f32
```

Two raised to this value.

### `f32.exp_m1`

```hd
pub fn exp_m1(self) -> f32
```

The natural exponential less one, accurate near zero.

### `f32.ln`

```hd
pub fn ln(self) -> f32
```

Returns the natural logarithm; a negative value gives NaN.

#### Examples

```hd
assert_equal(1.0.ln(), 0.0)
```

### `f32.log2`

```hd
pub fn log2(self) -> f32
```

Returns the base-2 logarithm.

#### Examples

```hd
assert_equal(8.0.log2(), 3.0)
```

### `f32.log10`

```hd
pub fn log10(self) -> f32
```

Returns the base-10 logarithm.

#### Examples

```hd
assert_equal(1000.0.log10(), 3.0)
```

### `f32.ln_1p`

```hd
pub fn ln_1p(self) -> f32
```

The natural logarithm of one plus this value, accurate near zero.

### `f32.cbrt`

```hd
pub fn cbrt(self) -> f32
```

Returns the cube root.

#### Examples

```hd
assert_equal(27.0.cbrt(), 3.0)
```

### `f32.hypot`

```hd
pub fn hypot(self, other: f32) -> f32
```

Returns the length of the hypotenuse, `sqrt(x*x + y*y)`, without
overflowing early.

#### Examples

```hd
assert_equal(3.0.hypot(4.0), 5.0)
```

### `f32.mul_add`

```hd
pub fn mul_add(self, a: f32, b: f32) -> f32
```

Returns `self * a + b` with one rounding.

#### Examples

```hd
assert_equal(2.0.mul_add(3.0, 1.0), 7.0)
```

### `f32.powf`

```hd
pub fn powf(self, exponent: f32) -> f32
```

Raises the float to a float power.

#### Examples

```hd
assert_equal(9.0.powf(0.5), 3.0)
```

### `f32.powi`

```hd
pub fn powi(self, exponent: i32) -> f32
```

Raises the float to an integer power, which is faster and more exact
than `std.num.f32.powf`.

#### Examples

```hd
assert_equal(2.0.powi(3), 8.0)
assert_equal(2.0.powi(-1), 0.5)
```

### `f32.signum`

```hd
pub fn signum(self) -> f32
```

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

### `f32.fract`

```hd
pub fn fract(self) -> f32
```

The fractional part: the value minus its integer part, with the value's sign.

### `f32.recip`

```hd
pub fn recip(self) -> f32
```

The reciprocal, `1 / self`.

### `f32.log`

```hd
pub fn log(self, base: f32) -> f32
```

The logarithm in `base`: the natural logarithm over `base`'s.

### `f32.to_degrees`

```hd
pub fn to_degrees(self) -> f32
```

This angle in radians, converted to degrees.

### `f32.to_radians`

```hd
pub fn to_radians(self) -> f32
```

This angle in degrees, converted to radians.

### `f32.div_euclid`

```hd
pub fn div_euclid(self, other: f32) -> f32
```

Returns the quotient rounded so the remainder is never negative.

#### Examples

```hd
assert_equal((-7).div_euclid(2), -4)
assert_equal(7.div_euclid(2), 3)
```

### `f32.rem_euclid`

```hd
pub fn rem_euclid(self, other: f32) -> f32
```

Returns the remainder, never negative; use it for wrapping an index.

#### Examples

```hd
assert_equal((-7).rem_euclid(2), 1)
assert_equal(7.rem_euclid(2), 1)
```

### `f32.is_sign_negative`

```hd
pub fn is_sign_negative(self) -> bool
```

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.

### `f32.is_sign_positive`

```hd
pub fn is_sign_positive(self) -> bool
```

True when the sign bit is clear.

### `f32.is_normal`

```hd
pub fn is_normal(self) -> bool
```

True when the value is neither zero, subnormal, infinite nor NaN.
