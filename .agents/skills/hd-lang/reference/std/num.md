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

Choose [`Num`], [`Integer`], [`Unsigned`] or [`Float`] to describe the numbers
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

A [`Complex`] has `real` and `imag` components of type `f32` or `f64`.
Add, subtract, multiply, divide and negate complex numbers with the usual
operators. You can mix them with floats of the same width. The suffix
[`i`] writes an imaginary literal, so `3.0 + 2i` is a complex number. Use it
for signal processing, rotations and anything in the complex plane.

Most programs need the arithmetic, [`Complex.abs`] and [`Complex.from_polar`].

```hd
use std.num.{Complex, i}

z := Complex { real: 3.0, imag: 4.0 }
assert_equal(z.abs(), 5.0)
assert_equal((3.0 + 2i).imag, 2.0)
```

<a id="TryFromIntError"></a>
## `TryFromIntError`

```hd
@error("out of range integral type conversion attempted")
pub struct TryFromIntError
```

The error of a `TryFrom` between integer types: the value does not fit the target.


<a id="Complex"></a>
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

<a id="Complex.real"></a>
### `Complex.real`

```hd
pub real: T
```

The real component.

<a id="Complex.imag"></a>
### `Complex.imag`

```hd
pub imag: T
```

The imaginary component.

`impl[T < Float] Complex[T]`

<h3 id="Complex.conj"><code>pub fn conj(self) -&gt; Complex[T]</code></h3>

Returns the complex conjugate: the imaginary part negated.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 1.0, imag: 2.0 }.conj().imag, -2.0)
```

<h3 id="Complex.abs"><code>pub fn abs(self) -&gt; T</code></h3>

Returns the magnitude, computed so the squares do not overflow.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 3.0, imag: 4.0 }.abs(), 5.0)
```

<h3 id="Complex.arg"><code>pub fn arg(self) -&gt; T</code></h3>

Returns the angle in radians, from the positive real axis:
`atan2(imag, real)`.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 1.0, imag: 0.0 }.arg(), 0.0)
```

<h3 id="Complex.norm_sqr"><code>pub fn norm_sqr(self) -&gt; T</code></h3>

Returns the sum of the squares of the two parts; cheaper than [`Complex.abs`] when
only comparing sizes.

#### Examples

```hd
use std.num.Complex

assert_equal(Complex { real: 3.0, imag: 4.0 }.norm_sqr(), 25.0)
```

<h3 id="Complex.from_polar"><code>pub fn from_polar(radius: T, angle: T) -&gt; Complex[T]</code></h3>

Returns the complex number with magnitude `radius` and angle `angle` in
radians.

#### Examples

```hd
use std.num.Complex

p := Complex::from_polar(2.0, 0.0)
assert_equal(p.real, 2.0)
assert_equal(p.imag, 0.0)
```

<a id="ParseNumberError"></a>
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

<h3 id="Num.zero"><code>fn zero() -&gt; Self</code></h3>

<h3 id="Num.one"><code>fn one() -&gt; Self</code></h3>

<h3 id="Num.from_i64"><code>fn from_i64(n: i64) -&gt; Self</code></h3>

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

<h3 id="Integer.max_value"><code>fn max_value() -&gt; Self</code></h3>

The greatest value this integer type can hold.

<h3 id="Integer.min_value"><code>fn min_value() -&gt; Self</code></h3>

The least value this integer type can hold.

<h3 id="Integer.to_u64"><code>fn to_u64(self) -&gt; u64</code></h3>

<h3 id="Integer.from_u64"><code>fn from_u64(n: u64) -&gt; Self</code></h3>

<a id="Unsigned"></a>
## `Unsigned`

```hd
pub trait Unsigned < Integer:
    fn to_index(self) -> usize
```

The trait the unsigned integer types implement; it adds [`Unsigned.to_index`], the value as a list index.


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

<a id="i"></a>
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

<a id="N"></a>
## `N`

```hd
impl[N < Integer] N
```

<h3 id="N.checked_add"><code>pub fn checked_add(self, other: N) -&gt; N?</code></h3>

Returns the sum, or `.None` when it overflows the type.

Use it when overflow is possible and you want to handle it.

#### Panics

Plain `+` panics on overflow.

#### Examples

```hd
assert_equal(200u8.checked_add(50), .Some(250))
assert_equal(200u8.checked_add(100), .None)
```

<h3 id="N.checked_sub"><code>pub fn checked_sub(self, other: N) -&gt; N?</code></h3>

Returns the difference, or `.None` when it overflows the type.

#### Examples

```hd
assert_equal(5u8.checked_sub(6), .None)
assert_equal(5u8.checked_sub(5), .Some(0))
```

<h3 id="N.checked_mul"><code>pub fn checked_mul(self, other: N) -&gt; N?</code></h3>

Returns the product, or `.None` when it overflows the type.

#### Examples

```hd
assert_equal(100u8.checked_mul(3), .None)
assert_equal(100u8.checked_mul(2), .Some(200))
```

<h3 id="N.checked_div"><code>pub fn checked_div(self, other: N) -&gt; N?</code></h3>

Returns the quotient, or `.None` for a zero divisor or an overflowing
division.

#### Panics

Plain `/` panics on a zero divisor.

#### Examples

```hd
assert_equal(10.checked_div(0), .None)
assert_equal(10.checked_div(3), .Some(3))
```

<h3 id="N.wrapping_add"><code>pub fn wrapping_add(self, other: N) -&gt; N</code></h3>

Returns the sum, wrapping around at the type's limits.

Use it for hashes and counters where wrap-around is the intent.

#### Examples

```hd
assert_equal(200u8.wrapping_add(100), 44)
```

<h3 id="N.wrapping_sub"><code>pub fn wrapping_sub(self, other: N) -&gt; N</code></h3>

Returns the difference, wrapping around at the type's limits.

#### Examples

```hd
assert_equal(0u8.wrapping_sub(1), 255)
```

<h3 id="N.wrapping_mul"><code>pub fn wrapping_mul(self, other: N) -&gt; N</code></h3>

Returns the product, wrapping around at the type's limits.

#### Examples

```hd
assert_equal(200u8.wrapping_mul(2), 144)
```

<h3 id="N.saturating_add"><code>pub fn saturating_add(self, other: N) -&gt; N</code></h3>

Returns the sum, stopping at the type's greatest or least value instead
of overflowing.

#### Examples

```hd
use std.num.Integer

assert_equal(200u8.saturating_add(100), 255)
assert_equal(i8::min_value().saturating_add(-1), -128)
```

<h3 id="N.saturating_sub"><code>pub fn saturating_sub(self, other: N) -&gt; N</code></h3>

Returns the difference, stopping at the type's limit instead of
overflowing.

#### Examples

```hd
assert_equal(5u8.saturating_sub(10), 0)
```

<h3 id="N.count_ones"><code>pub fn count_ones(self) -&gt; u32</code></h3>

Returns the number of 1 bits.

#### Examples

```hd
assert_equal(u8(0b1011).count_ones(), 3)
```

<h3 id="N.leading_zeros"><code>pub fn leading_zeros(self) -&gt; u32</code></h3>

Returns the number of 0 bits before the first 1, from the top.

#### Examples

```hd
assert_equal(1u32.leading_zeros(), 31)
```

<h3 id="N.trailing_zeros"><code>pub fn trailing_zeros(self) -&gt; u32</code></h3>

Returns the number of 0 bits after the last 1, from the bottom.

#### Examples

```hd
assert_equal(8u32.trailing_zeros(), 3)
```

<h3 id="N.rotate_left"><code>pub fn rotate_left(self, count: u32) -&gt; N</code></h3>

Shifts the bits left by `count`, moving those that fall off back in at
the bottom.

#### Examples

```hd
assert_equal(1u8.rotate_left(3), 8)
assert_equal(128u8.rotate_left(1), 1)
```

<h3 id="N.rotate_right"><code>pub fn rotate_right(self, count: u32) -&gt; N</code></h3>

Shifts the bits right by `count`, moving those that fall off back in at
the top.

#### Examples

```hd
assert_equal(1u8.rotate_right(1), 128)
```

<h3 id="N.pow"><code>pub fn pow(self, exp: u32) -&gt; N</code></h3>

Raises the number to the power `exp`.

#### Panics

Panics when the result overflows; use `checked_pow` to handle that.

#### Examples

```hd
assert_equal(2.pow(10), 1024)
```

<h3 id="N.checked_neg"><code>pub fn checked_neg(self) -&gt; N?</code></h3>

Returns the negation, or `.None` when it overflows, as for the least
signed value.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_neg(), .None)
assert_equal(5i32.checked_neg(), .Some(-5))
```

<h3 id="N.checked_rem"><code>pub fn checked_rem(self, other: N) -&gt; N?</code></h3>

Returns the remainder, or `.None` for a zero divisor or overflow.

#### Examples

```hd
assert_equal(10.checked_rem(0), .None)
assert_equal(10.checked_rem(3), .Some(1))
```

<h3 id="N.checked_pow"><code>pub fn checked_pow(self, exp: u32) -&gt; N?</code></h3>

Returns the power, or `.None` when it overflows.

#### Examples

```hd
assert_equal(2u8.checked_pow(8), .None)
assert_equal(2u8.checked_pow(7), .Some(128))
```

<h3 id="N.checked_shl"><code>pub fn checked_shl(self, count: u32) -&gt; N?</code></h3>

Returns the left shift, or `.None` when `count` is not less than the bit
width.

#### Examples

```hd
assert_equal(1u8.checked_shl(8), .None)
assert_equal(1u8.checked_shl(3), .Some(8))
```

<h3 id="N.saturating_mul"><code>pub fn saturating_mul(self, other: N) -&gt; N</code></h3>

Returns the product, stopping at the type's limit instead of
overflowing.

#### Examples

```hd
assert_equal(100u8.saturating_mul(3), 255)
```

<h3 id="N.overflowing_add"><code>pub fn overflowing_add(self, other: N) -&gt; (N, bool)</code></h3>

Returns the wrapped sum and whether it overflowed.

#### Examples

```hd
assert_equal(200u8.overflowing_add(100), (44, true))
assert_equal(1u8.overflowing_add(1), (2, false))
```

<h3 id="N.overflowing_sub"><code>pub fn overflowing_sub(self, other: N) -&gt; (N, bool)</code></h3>

Returns the wrapped difference and whether it overflowed.

#### Examples

```hd
assert_equal(0u8.overflowing_sub(1), (255, true))
```

<h3 id="N.overflowing_mul"><code>pub fn overflowing_mul(self, other: N) -&gt; (N, bool)</code></h3>

Returns the wrapped product and whether it overflowed.

#### Examples

```hd
assert_equal(100u8.overflowing_mul(3), (44, true))
```

<h3 id="N.overflowing_div"><code>pub fn overflowing_div(self, other: N) -&gt; (N, bool)</code></h3>

Returns the quotient and whether it overflowed.

#### Examples

```hd
assert_equal(10.overflowing_div(3), (3, false))
```

<h3 id="N.overflowing_rem"><code>pub fn overflowing_rem(self, other: N) -&gt; (N, bool)</code></h3>

Returns the remainder and whether it overflowed.

#### Examples

```hd
assert_equal(10.overflowing_rem(3), (1, false))
```

<h3 id="N.overflowing_neg"><code>pub fn overflowing_neg(self) -&gt; (N, bool)</code></h3>

Returns the wrapped negation and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_neg(), (-128, true))
```

<h3 id="N.overflowing_shl"><code>pub fn overflowing_shl(self, count: u32) -&gt; (N, bool)</code></h3>

Returns the shifted value, with the count taken modulo the width, and
whether the count was too large.

#### Examples

```hd
assert_equal(1u8.overflowing_shl(9), (2, true))
```

<h3 id="N.overflowing_shr"><code>pub fn overflowing_shr(self, count: u32) -&gt; (N, bool)</code></h3>

Returns the shifted value, with the count taken modulo the width, and
whether the count was too large.

#### Examples

```hd
assert_equal(8u8.overflowing_shr(9), (4, true))
```

<h3 id="N.overflowing_pow"><code>pub fn overflowing_pow(self, exp: u32) -&gt; (N, bool)</code></h3>

Returns the wrapped power and whether it overflowed.

#### Examples

```hd
assert_equal(2u8.overflowing_pow(8), (0, true))
```

<h3 id="N.overflowing_div_euclid"><code>pub fn overflowing_div_euclid(self, other: N) -&gt; (N, bool)</code></h3>

Returns the Euclidean quotient and whether it overflowed.

#### Examples

```hd
assert_equal((-7).overflowing_div_euclid(2), (-4, false))
```

<h3 id="N.overflowing_rem_euclid"><code>pub fn overflowing_rem_euclid(self, other: N) -&gt; (N, bool)</code></h3>

Returns the Euclidean remainder and whether it overflowed.

#### Examples

```hd
assert_equal((-7).overflowing_rem_euclid(2), (1, false))
```

<h3 id="N.count_zeros"><code>pub fn count_zeros(self) -&gt; u32</code></h3>

Returns the number of 0 bits.

#### Examples

```hd
assert_equal(u8(0b1011).count_zeros(), 5)
```

<h3 id="N.leading_ones"><code>pub fn leading_ones(self) -&gt; u32</code></h3>

Returns the number of 1 bits before the first 0, from the top.

#### Examples

```hd
assert_equal(u8(0b1110_0000).leading_ones(), 3)
```

<h3 id="N.trailing_ones"><code>pub fn trailing_ones(self) -&gt; u32</code></h3>

Returns the number of 1 bits after the last 0, from the bottom.

#### Examples

```hd
assert_equal(7u8.trailing_ones(), 3)
```

<h3 id="N.swap_bytes"><code>pub fn swap_bytes(self) -&gt; N</code></h3>

Reverses the order of the bytes.

#### Examples

```hd
assert_equal(u16(0x1234).swap_bytes(), u16(0x3412))
```

<h3 id="N.reverse_bits"><code>pub fn reverse_bits(self) -&gt; N</code></h3>

Reverses the order of the bits.

#### Examples

```hd
assert_equal(1u8.reverse_bits(), 128)
```

<h3 id="N.to_le_bytes"><code>pub fn to_le_bytes(self) -&gt; List[u8]</code></h3>

Returns the bytes in little-endian order, least significant first.

#### Examples

```hd
assert_equal(1u32.to_le_bytes(), [1u8, 0, 0, 0])
```

<h3 id="N.to_be_bytes"><code>pub fn to_be_bytes(self) -&gt; List[u8]</code></h3>

Returns the bytes in big-endian order, most significant first.

#### Examples

```hd
assert_equal(1u32.to_be_bytes(), [0u8, 0, 0, 1])
```

<h3 id="N.from_le_bytes"><code>pub fn from_le_bytes(bytes: List[u8]) -&gt; N</code></h3>

Reads a number from little-endian bytes.

#### Panics

Panics when the list is not the type's byte width.

#### Examples

```hd
assert_equal(u32::from_le_bytes([1u8, 0, 0, 0]), 1)
```

<h3 id="N.from_be_bytes"><code>pub fn from_be_bytes(bytes: List[u8]) -&gt; N</code></h3>

Reads a number from big-endian bytes.

#### Panics

Panics when the list is not the type's byte width.

#### Examples

```hd
assert_equal(u32::from_be_bytes([0u8, 0, 0, 1]), 1)
```

<h3 id="N.ilog2"><code>pub fn ilog2(self) -&gt; u32</code></h3>

Returns the base-2 logarithm, rounded down.

#### Panics

Panics when the number is not positive.

#### Examples

```hd
assert_equal(1000.ilog2(), 9)
```

<h3 id="N.ilog10"><code>pub fn ilog10(self) -&gt; u32</code></h3>

Returns the base-10 logarithm, rounded down.

#### Panics

Panics when the number is not positive.

#### Examples

```hd
assert_equal(1000.ilog10(), 3)
```

<h3 id="N.isqrt"><code>pub fn isqrt(self) -&gt; N</code></h3>

Returns the integer square root, rounded down.

#### Panics

Panics when the number is negative.

#### Examples

```hd
assert_equal(10.isqrt(), 3)
```

<h3 id="N.div_ceil"><code>pub fn div_ceil(self, other: N) -&gt; N</code></h3>

Returns the quotient rounded up.

#### Examples

```hd
assert_equal(7.div_ceil(2), 4)
```

<h3 id="N.div_euclid"><code>pub fn div_euclid(self, other: N) -&gt; N</code></h3>

Returns the quotient rounded so the remainder is never negative.

#### Examples

```hd
assert_equal((-7).div_euclid(2), -4)
assert_equal(7.div_euclid(2), 3)
```

<h3 id="N.rem_euclid"><code>pub fn rem_euclid(self, other: N) -&gt; N</code></h3>

Returns the remainder, never negative; use it for wrapping an index.

#### Examples

```hd
assert_equal((-7).rem_euclid(2), 1)
assert_equal(7.rem_euclid(2), 1)
```

<h3 id="N.midpoint"><code>pub fn midpoint(self, other: N) -&gt; N</code></h3>

Returns the average, rounded down, without overflowing.

#### Examples

```hd
assert_equal(10.midpoint(20), 15)
assert_equal(250u8.midpoint(254), 252)
```

<h3 id="N.to_radix"><code>pub fn to_radix(self, radix: u32) -&gt; string</code></h3>

Returns the number as text in base `radix`, from 2 to 36, with lowercase
digits.

#### Examples

```hd
assert_equal(255.to_radix(16), "ff")
assert_equal(5.to_radix(2), "101")
```

<h3 id="N.parse_radix"><code>pub fn parse_radix(text: string, radix: u32) -&gt; Result[N, ParseNumberError]</code></h3>

Reads a number from text in base `radix`, from 2 to 36.

#### Errors

Returns a [`ParseNumberError`] for empty text, an invalid digit, or a
value out of range.

#### Examples

```hd
assert_equal(i32::parse_radix("ff", 16), .Ok(255))
assert(i32::parse_radix("zz", 10).is_err())
```

<a id="i8"></a>
## `i8`

```hd
impl i8
```

<h3 id="i8.abs_diff"><code>pub fn abs_diff(self, other: i8) -&gt; u8</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="i8.abs"><code>pub fn abs(self) -&gt; i8</code></h3>

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use [`i8.checked_abs`] or [`i8.unsigned_abs`] there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

<h3 id="i8.checked_abs"><code>pub fn checked_abs(self) -&gt; i8?</code></h3>

Returns the absolute value, or `.None` for the least value, which has no
positive form.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_abs(), .None)
assert_equal((-5i32).checked_abs(), .Some(5))
```

<h3 id="i8.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i8, bool)</code></h3>

Returns the absolute value, wrapped, and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_abs(), (-128, true))
```

<h3 id="i8.signum"><code>pub fn signum(self) -&gt; i8</code></h3>

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

<h3 id="i8.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Tells whether the number is below zero.

#### Examples

```hd
assert((-1i32).is_negative())
```

<h3 id="i8.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Tells whether the number is above zero.

#### Examples

```hd
assert(1i32.is_positive())
```

<h3 id="i8.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u8</code></h3>

Returns the absolute value as the unsigned type, so the least value does
not overflow.

#### Examples

```hd
assert_equal((-3i32).unsigned_abs(), 3u32)
```

<a id="i16"></a>
## `i16`

```hd
impl i16
```

<h3 id="i16.abs_diff"><code>pub fn abs_diff(self, other: i16) -&gt; u16</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="i16.abs"><code>pub fn abs(self) -&gt; i16</code></h3>

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use [`i16.checked_abs`] or [`i16.unsigned_abs`] there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

<h3 id="i16.checked_abs"><code>pub fn checked_abs(self) -&gt; i16?</code></h3>

Returns the absolute value, or `.None` for the least value, which has no
positive form.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_abs(), .None)
assert_equal((-5i32).checked_abs(), .Some(5))
```

<h3 id="i16.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i16, bool)</code></h3>

Returns the absolute value, wrapped, and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_abs(), (-128, true))
```

<h3 id="i16.signum"><code>pub fn signum(self) -&gt; i16</code></h3>

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

<h3 id="i16.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Tells whether the number is below zero.

#### Examples

```hd
assert((-1i32).is_negative())
```

<h3 id="i16.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Tells whether the number is above zero.

#### Examples

```hd
assert(1i32.is_positive())
```

<h3 id="i16.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u16</code></h3>

Returns the absolute value as the unsigned type, so the least value does
not overflow.

#### Examples

```hd
assert_equal((-3i32).unsigned_abs(), 3u32)
```

<a id="i32"></a>
## `i32`

```hd
impl i32
```

<h3 id="i32.abs_diff"><code>pub fn abs_diff(self, other: i32) -&gt; u32</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="i32.abs"><code>pub fn abs(self) -&gt; i32</code></h3>

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use [`i32.checked_abs`] or [`i32.unsigned_abs`] there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

<h3 id="i32.checked_abs"><code>pub fn checked_abs(self) -&gt; i32?</code></h3>

Returns the absolute value, or `.None` for the least value, which has no
positive form.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_abs(), .None)
assert_equal((-5i32).checked_abs(), .Some(5))
```

<h3 id="i32.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i32, bool)</code></h3>

Returns the absolute value, wrapped, and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_abs(), (-128, true))
```

<h3 id="i32.signum"><code>pub fn signum(self) -&gt; i32</code></h3>

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

<h3 id="i32.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Tells whether the number is below zero.

#### Examples

```hd
assert((-1i32).is_negative())
```

<h3 id="i32.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Tells whether the number is above zero.

#### Examples

```hd
assert(1i32.is_positive())
```

<h3 id="i32.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u32</code></h3>

Returns the absolute value as the unsigned type, so the least value does
not overflow.

#### Examples

```hd
assert_equal((-3i32).unsigned_abs(), 3u32)
```

<a id="i64"></a>
## `i64`

```hd
impl i64
```

<h3 id="i64.abs_diff"><code>pub fn abs_diff(self, other: i64) -&gt; u64</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="i64.abs"><code>pub fn abs(self) -&gt; i64</code></h3>

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use [`i64.checked_abs`] or [`i64.unsigned_abs`] there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

<h3 id="i64.checked_abs"><code>pub fn checked_abs(self) -&gt; i64?</code></h3>

Returns the absolute value, or `.None` for the least value, which has no
positive form.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().checked_abs(), .None)
assert_equal((-5i32).checked_abs(), .Some(5))
```

<h3 id="i64.overflowing_abs"><code>pub fn overflowing_abs(self) -&gt; (i64, bool)</code></h3>

Returns the absolute value, wrapped, and whether it overflowed.

#### Examples

```hd
use std.num.Integer

assert_equal(i8::min_value().overflowing_abs(), (-128, true))
```

<h3 id="i64.signum"><code>pub fn signum(self) -&gt; i64</code></h3>

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

<h3 id="i64.is_negative"><code>pub fn is_negative(self) -&gt; bool</code></h3>

Tells whether the number is below zero.

#### Examples

```hd
assert((-1i32).is_negative())
```

<h3 id="i64.is_positive"><code>pub fn is_positive(self) -&gt; bool</code></h3>

Tells whether the number is above zero.

#### Examples

```hd
assert(1i32.is_positive())
```

<h3 id="i64.unsigned_abs"><code>pub fn unsigned_abs(self) -&gt; u64</code></h3>

Returns the absolute value as the unsigned type, so the least value does
not overflow.

#### Examples

```hd
assert_equal((-3i32).unsigned_abs(), 3u32)
```

<a id="u8"></a>
## `u8`

```hd
impl u8
```

<h3 id="u8.widening_mul"><code>pub fn widening_mul(self, other: u8) -&gt; (u8, u8)</code></h3>

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

<h3 id="u8.abs_diff"><code>pub fn abs_diff(self, other: u8) -&gt; u8</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="u8.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Tells whether exactly one bit is set.

#### Examples

```hd
assert(8u32.is_power_of_two())
assert(!6u32.is_power_of_two())
```

<h3 id="u8.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u8</code></h3>

Returns the smallest power of two that is at least the number.

#### Panics

Panics when it would overflow the type.

#### Examples

```hd
assert_equal(5u8.next_power_of_two(), 8)
```

<a id="u16"></a>
## `u16`

```hd
impl u16
```

<h3 id="u16.widening_mul"><code>pub fn widening_mul(self, other: u16) -&gt; (u16, u16)</code></h3>

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

<h3 id="u16.abs_diff"><code>pub fn abs_diff(self, other: u16) -&gt; u16</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="u16.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Tells whether exactly one bit is set.

#### Examples

```hd
assert(8u32.is_power_of_two())
assert(!6u32.is_power_of_two())
```

<h3 id="u16.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u16</code></h3>

Returns the smallest power of two that is at least the number.

#### Panics

Panics when it would overflow the type.

#### Examples

```hd
assert_equal(5u8.next_power_of_two(), 8)
```

<a id="u32"></a>
## `u32`

```hd
impl u32
```

<h3 id="u32.widening_mul"><code>pub fn widening_mul(self, other: u32) -&gt; (u32, u32)</code></h3>

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

<h3 id="u32.abs_diff"><code>pub fn abs_diff(self, other: u32) -&gt; u32</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="u32.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Tells whether exactly one bit is set.

#### Examples

```hd
assert(8u32.is_power_of_two())
assert(!6u32.is_power_of_two())
```

<h3 id="u32.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u32</code></h3>

Returns the smallest power of two that is at least the number.

#### Panics

Panics when it would overflow the type.

#### Examples

```hd
assert_equal(5u8.next_power_of_two(), 8)
```

<a id="usize"></a>
## `usize`

```hd
impl usize
```

<h3 id="usize.widening_mul"><code>pub fn widening_mul(self, other: usize) -&gt; (usize, usize)</code></h3>

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

<h3 id="usize.abs_diff"><code>pub fn abs_diff(self, other: usize) -&gt; usize</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="usize.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Tells whether exactly one bit is set.

#### Examples

```hd
assert(8u32.is_power_of_two())
assert(!6u32.is_power_of_two())
```

<h3 id="usize.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; usize</code></h3>

Returns the smallest power of two that is at least the number.

#### Panics

Panics when it would overflow the type.

#### Examples

```hd
assert_equal(5u8.next_power_of_two(), 8)
```

<a id="u64"></a>
## `u64`

```hd
impl u64
```

<h3 id="u64.widening_mul"><code>pub fn widening_mul(self, other: u64) -&gt; (u64, u64)</code></h3>

Returns the product as a low and a high half, so it cannot overflow.

#### Examples

```hd
assert_equal(3u8.widening_mul(100), (44, 1))
```

<h3 id="u64.abs_diff"><code>pub fn abs_diff(self, other: u64) -&gt; u64</code></h3>

Returns the distance between two numbers, as an unsigned type so it
cannot overflow.

#### Examples

```hd
use std.num.Integer

assert_equal(3i32.abs_diff(10), 7u32)
assert_equal(i8::min_value().abs_diff(127), 255u8)
```

<h3 id="u64.is_power_of_two"><code>pub fn is_power_of_two(self) -&gt; bool</code></h3>

Tells whether exactly one bit is set.

#### Examples

```hd
assert(8u32.is_power_of_two())
assert(!6u32.is_power_of_two())
```

<h3 id="u64.next_power_of_two"><code>pub fn next_power_of_two(self) -&gt; u64</code></h3>

Returns the smallest power of two that is at least the number.

#### Panics

Panics when it would overflow the type.

#### Examples

```hd
assert_equal(5u8.next_power_of_two(), 8)
```

<a id="f64"></a>
## `f64`

```hd
impl f64
```

<h3 id="f64.to_bits"><code>pub fn to_bits(self) -&gt; u64</code></h3>

Returns the IEEE 754 bit pattern of the float.

#### Examples

```hd
assert_equal(1.0.to_bits(), u64(0x3ff0000000000000))
```

<h3 id="f64.from_bits"><code>pub fn from_bits(bits: u64) -&gt; f64</code></h3>

Returns the float whose IEEE 754 bit pattern is `bits`.

#### Examples

```hd
assert_equal(f64::from_bits(u64(0x3ff0000000000000)), 1.0)
```

<h3 id="f64.pi"><code>pub fn pi() -&gt; f64</code></h3>

Returns the circle constant pi.

#### Examples

```hd
assert(f64::pi() > 3.14159 && f64::pi() < 3.1416)
```

<h3 id="f64.e"><code>pub fn e() -&gt; f64</code></h3>

Returns Euler's number.

#### Examples

```hd
assert(f64::e() > 2.718 && f64::e() < 2.719)
```

<h3 id="f64.total_cmp"><code>pub fn total_cmp(self, other: f64) -&gt; Ordering</code></h3>

Returns a total order over floats, where NaN sorts after every number
and `-0.0` before `0.0`.

Use it to sort floats; `partial_cmp` cannot order NaN.

#### Examples

```hd
use std.cmp.Ordering

assert_equal(1.0.total_cmp(2.0), Ordering.Less)
```

<h3 id="f64.is_nan"><code>pub fn is_nan(self) -&gt; bool</code></h3>

Tells whether the value is NaN, which compares unequal even to itself.

#### Examples

```hd
assert((0.0 / 0.0).is_nan())
assert(!1.0.is_nan())
```

<h3 id="f64.is_finite"><code>pub fn is_finite(self) -&gt; bool</code></h3>

Tells whether the value is neither infinite nor NaN.

#### Examples

```hd
assert(1.0.is_finite())
assert(!(1.0 / 0.0).is_finite())
```

<h3 id="f64.is_infinite"><code>pub fn is_infinite(self) -&gt; bool</code></h3>

Tells whether the value is positive or negative infinity.

#### Examples

```hd
assert((1.0 / 0.0).is_infinite())
```

<h3 id="f64.to_fixed"><code>pub fn to_fixed(self, digits: usize) -&gt; string</code></h3>

Returns the number as text with exactly `digits` digits after the point.

#### Examples

```hd
assert_equal(3.14159.to_fixed(2), "3.14")
assert_equal(2.0.to_fixed(1), "2.0")
```

<h3 id="f64.to_precision"><code>pub fn to_precision(self, digits: u32) -&gt; string</code></h3>

Returns the number as text with `digits` significant digits.

#### Examples

```hd
assert_equal(1234.5678.to_precision(3), "1.23e+3")
assert_equal(0.5.to_precision(2), "0.50")
```

<h3 id="f64.abs"><code>pub fn abs(self) -&gt; f64</code></h3>

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `checked_abs` or `unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

<h3 id="f64.trunc"><code>pub fn trunc(self) -&gt; f64</code></h3>

Returns the integer part, rounding toward zero.

#### Examples

```hd
assert_equal(2.9.trunc(), 2.0)
assert_equal((-2.9).trunc(), -2.0)
```

<h3 id="f64.floor"><code>pub fn floor(self) -&gt; f64</code></h3>

Returns the largest whole number not above the value.

#### Examples

```hd
assert_equal(2.7.floor(), 2.0)
assert_equal((-2.1).floor(), -3.0)
```

<h3 id="f64.ceil"><code>pub fn ceil(self) -&gt; f64</code></h3>

Returns the smallest whole number not below the value.

#### Examples

```hd
assert_equal(2.1.ceil(), 3.0)
```

<h3 id="f64.round"><code>pub fn round(self) -&gt; f64</code></h3>

Returns the nearest whole number, with halves rounded away from zero.

#### Examples

```hd
assert_equal(2.5.round(), 3.0)
assert_equal((-2.5).round(), -3.0)
```

<h3 id="f64.round_ties_even"><code>pub fn round_ties_even(self) -&gt; f64</code></h3>

Returns the nearest whole number, with halves rounded to the even one.

#### Examples

```hd
assert_equal(2.5.round_ties_even(), 2.0)
assert_equal(3.5.round_ties_even(), 4.0)
```

<h3 id="f64.copysign"><code>pub fn copysign(self, sign: f64) -&gt; f64</code></h3>

Returns the magnitude of the value with the sign of `sign`.

#### Examples

```hd
assert_equal(3.0.copysign(-1.0), -3.0)
```

<h3 id="f64.sqrt"><code>pub fn sqrt(self) -&gt; f64</code></h3>

Returns the square root, correctly rounded; a negative value gives NaN.

#### Examples

```hd
assert_equal(9.0.sqrt(), 3.0)
assert((-1.0).sqrt().is_nan())
```

<h3 id="f64.min"><code>pub fn min(self, other: f64) -&gt; f64</code></h3>

Returns the smaller of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.min(2.5), 1.5)
```

<h3 id="f64.max"><code>pub fn max(self, other: f64) -&gt; f64</code></h3>

Returns the larger of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.max(2.5), 2.5)
```

<h3 id="f64.sin"><code>pub fn sin(self) -&gt; f64</code></h3>

Returns the sine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.sin(), 0.0)
```

<h3 id="f64.cos"><code>pub fn cos(self) -&gt; f64</code></h3>

Returns the cosine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.cos(), 1.0)
```

<h3 id="f64.tan"><code>pub fn tan(self) -&gt; f64</code></h3>

The tangent of this angle in radians.

<h3 id="f64.asin"><code>pub fn asin(self) -&gt; f64</code></h3>

The principal arcsine in radians.

<h3 id="f64.acos"><code>pub fn acos(self) -&gt; f64</code></h3>

The principal arccosine in radians.

<h3 id="f64.atan"><code>pub fn atan(self) -&gt; f64</code></h3>

The principal arctangent in radians.

<h3 id="f64.atan2"><code>pub fn atan2(self, x: f64) -&gt; f64</code></h3>

Returns the angle of the point `(x, self)` in radians, in the right
quadrant.

#### Examples

```hd
assert_equal(0.0.atan2(1.0), 0.0)
```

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

Returns e raised to the value.

#### Examples

```hd
assert_equal(0.0.exp(), 1.0)
```

<h3 id="f64.exp2"><code>pub fn exp2(self) -&gt; f64</code></h3>

Two raised to this value.

<h3 id="f64.exp_m1"><code>pub fn exp_m1(self) -&gt; f64</code></h3>

The natural exponential less one, accurate near zero.

<h3 id="f64.ln"><code>pub fn ln(self) -&gt; f64</code></h3>

Returns the natural logarithm; a negative value gives NaN.

#### Examples

```hd
assert_equal(1.0.ln(), 0.0)
```

<h3 id="f64.log2"><code>pub fn log2(self) -&gt; f64</code></h3>

Returns the base-2 logarithm.

#### Examples

```hd
assert_equal(8.0.log2(), 3.0)
```

<h3 id="f64.log10"><code>pub fn log10(self) -&gt; f64</code></h3>

Returns the base-10 logarithm.

#### Examples

```hd
assert_equal(1000.0.log10(), 3.0)
```

<h3 id="f64.ln_1p"><code>pub fn ln_1p(self) -&gt; f64</code></h3>

The natural logarithm of one plus this value, accurate near zero.

<h3 id="f64.cbrt"><code>pub fn cbrt(self) -&gt; f64</code></h3>

Returns the cube root.

#### Examples

```hd
assert_equal(27.0.cbrt(), 3.0)
```

<h3 id="f64.hypot"><code>pub fn hypot(self, other: f64) -&gt; f64</code></h3>

Returns the length of the hypotenuse, `sqrt(x*x + y*y)`, without
overflowing early.

#### Examples

```hd
assert_equal(3.0.hypot(4.0), 5.0)
```

<h3 id="f64.mul_add"><code>pub fn mul_add(self, a: f64, b: f64) -&gt; f64</code></h3>

Returns `self * a + b` with one rounding.

#### Examples

```hd
assert_equal(2.0.mul_add(3.0, 1.0), 7.0)
```

<h3 id="f64.powf"><code>pub fn powf(self, exponent: f64) -&gt; f64</code></h3>

Raises the float to a float power.

#### Examples

```hd
assert_equal(9.0.powf(0.5), 3.0)
```

<h3 id="f64.powi"><code>pub fn powi(self, exponent: i32) -&gt; f64</code></h3>

Raises the float to an integer power, which is faster and more exact
than [`f64.powf`].

#### Examples

```hd
assert_equal(2.0.powi(3), 8.0)
assert_equal(2.0.powi(-1), 0.5)
```

<h3 id="f64.signum"><code>pub fn signum(self) -&gt; f64</code></h3>

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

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

Returns the quotient rounded so the remainder is never negative.

#### Examples

```hd
assert_equal((-7).div_euclid(2), -4)
assert_equal(7.div_euclid(2), 3)
```

<h3 id="f64.rem_euclid"><code>pub fn rem_euclid(self, other: f64) -&gt; f64</code></h3>

Returns the remainder, never negative; use it for wrapping an index.

#### Examples

```hd
assert_equal((-7).rem_euclid(2), 1)
assert_equal(7.rem_euclid(2), 1)
```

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

Returns the IEEE 754 bit pattern of the float.

#### Examples

```hd
assert_equal(1.0.to_bits(), u64(0x3ff0000000000000))
```

<h3 id="f32.from_bits"><code>pub fn from_bits(bits: u32) -&gt; f32</code></h3>

Returns the float whose IEEE 754 bit pattern is `bits`.

#### Examples

```hd
assert_equal(f64::from_bits(u64(0x3ff0000000000000)), 1.0)
```

<h3 id="f32.pi"><code>pub fn pi() -&gt; f32</code></h3>

Returns the circle constant pi.

#### Examples

```hd
assert(f64::pi() > 3.14159 && f64::pi() < 3.1416)
```

<h3 id="f32.e"><code>pub fn e() -&gt; f32</code></h3>

Returns Euler's number.

#### Examples

```hd
assert(f64::e() > 2.718 && f64::e() < 2.719)
```

<h3 id="f32.total_cmp"><code>pub fn total_cmp(self, other: f32) -&gt; Ordering</code></h3>

Returns a total order over floats, where NaN sorts after every number
and `-0.0` before `0.0`.

Use it to sort floats; `partial_cmp` cannot order NaN.

#### Examples

```hd
use std.cmp.Ordering

assert_equal(1.0.total_cmp(2.0), Ordering.Less)
```

<h3 id="f32.is_nan"><code>pub fn is_nan(self) -&gt; bool</code></h3>

Tells whether the value is NaN, which compares unequal even to itself.

#### Examples

```hd
assert((0.0 / 0.0).is_nan())
assert(!1.0.is_nan())
```

<h3 id="f32.is_finite"><code>pub fn is_finite(self) -&gt; bool</code></h3>

Tells whether the value is neither infinite nor NaN.

#### Examples

```hd
assert(1.0.is_finite())
assert(!(1.0 / 0.0).is_finite())
```

<h3 id="f32.is_infinite"><code>pub fn is_infinite(self) -&gt; bool</code></h3>

Tells whether the value is positive or negative infinity.

#### Examples

```hd
assert((1.0 / 0.0).is_infinite())
```

<h3 id="f32.to_precision"><code>pub fn to_precision(self, digits: u32) -&gt; string</code></h3>

Returns the number as text with `digits` significant digits.

#### Examples

```hd
assert_equal(1234.5678.to_precision(3), "1.23e+3")
assert_equal(0.5.to_precision(2), "0.50")
```

<h3 id="f32.abs"><code>pub fn abs(self) -&gt; f32</code></h3>

Returns the absolute value.

For floats, `-0.0` gives `0.0` and NaN stays NaN.

#### Panics

For integers it panics on the least value, which has no positive form;
use `checked_abs` or `unsigned_abs` there.

#### Examples

```hd
assert_equal((-5i32).abs(), 5)
```

<h3 id="f32.trunc"><code>pub fn trunc(self) -&gt; f32</code></h3>

Returns the integer part, rounding toward zero.

#### Examples

```hd
assert_equal(2.9.trunc(), 2.0)
assert_equal((-2.9).trunc(), -2.0)
```

<h3 id="f32.floor"><code>pub fn floor(self) -&gt; f32</code></h3>

Returns the largest whole number not above the value.

#### Examples

```hd
assert_equal(2.7.floor(), 2.0)
assert_equal((-2.1).floor(), -3.0)
```

<h3 id="f32.ceil"><code>pub fn ceil(self) -&gt; f32</code></h3>

Returns the smallest whole number not below the value.

#### Examples

```hd
assert_equal(2.1.ceil(), 3.0)
```

<h3 id="f32.round"><code>pub fn round(self) -&gt; f32</code></h3>

Returns the nearest whole number, with halves rounded away from zero.

#### Examples

```hd
assert_equal(2.5.round(), 3.0)
assert_equal((-2.5).round(), -3.0)
```

<h3 id="f32.round_ties_even"><code>pub fn round_ties_even(self) -&gt; f32</code></h3>

Returns the nearest whole number, with halves rounded to the even one.

#### Examples

```hd
assert_equal(2.5.round_ties_even(), 2.0)
assert_equal(3.5.round_ties_even(), 4.0)
```

<h3 id="f32.copysign"><code>pub fn copysign(self, sign: f32) -&gt; f32</code></h3>

Returns the magnitude of the value with the sign of `sign`.

#### Examples

```hd
assert_equal(3.0.copysign(-1.0), -3.0)
```

<h3 id="f32.sqrt"><code>pub fn sqrt(self) -&gt; f32</code></h3>

Returns the square root, correctly rounded; a negative value gives NaN.

#### Examples

```hd
assert_equal(9.0.sqrt(), 3.0)
assert((-1.0).sqrt().is_nan())
```

<h3 id="f32.min"><code>pub fn min(self, other: f32) -&gt; f32</code></h3>

Returns the smaller of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.min(2.5), 1.5)
```

<h3 id="f32.max"><code>pub fn max(self, other: f32) -&gt; f32</code></h3>

Returns the larger of two floats; if one is NaN, the other.

#### Examples

```hd
assert_equal(1.5.max(2.5), 2.5)
```

<h3 id="f32.sin"><code>pub fn sin(self) -&gt; f32</code></h3>

Returns the sine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.sin(), 0.0)
```

<h3 id="f32.cos"><code>pub fn cos(self) -&gt; f32</code></h3>

Returns the cosine of an angle in radians.

#### Examples

```hd
assert_equal(0.0.cos(), 1.0)
```

<h3 id="f32.tan"><code>pub fn tan(self) -&gt; f32</code></h3>

The tangent of this angle in radians.

<h3 id="f32.asin"><code>pub fn asin(self) -&gt; f32</code></h3>

The principal arcsine in radians.

<h3 id="f32.acos"><code>pub fn acos(self) -&gt; f32</code></h3>

The principal arccosine in radians.

<h3 id="f32.atan"><code>pub fn atan(self) -&gt; f32</code></h3>

The principal arctangent in radians.

<h3 id="f32.atan2"><code>pub fn atan2(self, x: f32) -&gt; f32</code></h3>

Returns the angle of the point `(x, self)` in radians, in the right
quadrant.

#### Examples

```hd
assert_equal(0.0.atan2(1.0), 0.0)
```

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

Returns e raised to the value.

#### Examples

```hd
assert_equal(0.0.exp(), 1.0)
```

<h3 id="f32.exp2"><code>pub fn exp2(self) -&gt; f32</code></h3>

Two raised to this value.

<h3 id="f32.exp_m1"><code>pub fn exp_m1(self) -&gt; f32</code></h3>

The natural exponential less one, accurate near zero.

<h3 id="f32.ln"><code>pub fn ln(self) -&gt; f32</code></h3>

Returns the natural logarithm; a negative value gives NaN.

#### Examples

```hd
assert_equal(1.0.ln(), 0.0)
```

<h3 id="f32.log2"><code>pub fn log2(self) -&gt; f32</code></h3>

Returns the base-2 logarithm.

#### Examples

```hd
assert_equal(8.0.log2(), 3.0)
```

<h3 id="f32.log10"><code>pub fn log10(self) -&gt; f32</code></h3>

Returns the base-10 logarithm.

#### Examples

```hd
assert_equal(1000.0.log10(), 3.0)
```

<h3 id="f32.ln_1p"><code>pub fn ln_1p(self) -&gt; f32</code></h3>

The natural logarithm of one plus this value, accurate near zero.

<h3 id="f32.cbrt"><code>pub fn cbrt(self) -&gt; f32</code></h3>

Returns the cube root.

#### Examples

```hd
assert_equal(27.0.cbrt(), 3.0)
```

<h3 id="f32.hypot"><code>pub fn hypot(self, other: f32) -&gt; f32</code></h3>

Returns the length of the hypotenuse, `sqrt(x*x + y*y)`, without
overflowing early.

#### Examples

```hd
assert_equal(3.0.hypot(4.0), 5.0)
```

<h3 id="f32.mul_add"><code>pub fn mul_add(self, a: f32, b: f32) -&gt; f32</code></h3>

Returns `self * a + b` with one rounding.

#### Examples

```hd
assert_equal(2.0.mul_add(3.0, 1.0), 7.0)
```

<h3 id="f32.powf"><code>pub fn powf(self, exponent: f32) -&gt; f32</code></h3>

Raises the float to a float power.

#### Examples

```hd
assert_equal(9.0.powf(0.5), 3.0)
```

<h3 id="f32.powi"><code>pub fn powi(self, exponent: i32) -&gt; f32</code></h3>

Raises the float to an integer power, which is faster and more exact
than [`f32.powf`].

#### Examples

```hd
assert_equal(2.0.powi(3), 8.0)
assert_equal(2.0.powi(-1), 0.5)
```

<h3 id="f32.signum"><code>pub fn signum(self) -&gt; f32</code></h3>

Returns -1, 0 or 1 by the sign.

#### Examples

```hd
assert_equal((-3i32).signum(), -1)
assert_equal(0i32.signum(), 0)
```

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

Returns the quotient rounded so the remainder is never negative.

#### Examples

```hd
assert_equal((-7).div_euclid(2), -4)
assert_equal(7.div_euclid(2), 3)
```

<h3 id="f32.rem_euclid"><code>pub fn rem_euclid(self, other: f32) -&gt; f32</code></h3>

Returns the remainder, never negative; use it for wrapping an index.

#### Examples

```hd
assert_equal((-7).rem_euclid(2), 1)
assert_equal(7.rem_euclid(2), 1)
```

<h3 id="f32.is_sign_negative"><code>pub fn is_sign_negative(self) -&gt; bool</code></h3>

True when the sign bit is set, as in `-0.0`, a negative value, or a NaN with that bit.

<h3 id="f32.is_sign_positive"><code>pub fn is_sign_positive(self) -&gt; bool</code></h3>

True when the sign bit is clear.

<h3 id="f32.is_normal"><code>pub fn is_normal(self) -&gt; bool</code></h3>

True when the value is neither zero, subnormal, infinite nor NaN.

Reference: [std.num](https://herringtondarkholme.github.io/hd-lang/std/num.html)
