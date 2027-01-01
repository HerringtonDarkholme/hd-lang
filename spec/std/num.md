# Num

Status: standard library specification draft.

This chapter defines the numeric APIs of `std.num`:

- the generic math and conversion methods of `Float`;
- the checked, wrapping, and saturating integer methods, which make
  overflow explicit;
- `abs_diff`, the distance between two integers;
- `widening_mul`, the exact product as low and high unsigned words;
- `to_u64` and `from_u64`, the conversions of `Integer` to and from `u64`;
- the bit counts `count_ones`, `count_zeros`, `leading_zeros`, `leading_ones`, `trailing_zeros`, and `trailing_ones`;
- the rotations `rotate_left` and `rotate_right`;
- the overflowing methods, which return a wrapped result and whether it wrapped;
- `signum`, `is_negative`, `is_positive`, `checked_abs`, and `unsigned_abs` on the signed integers;
- byte and bit order: `swap_bytes`, `reverse_bits`, and the conversions to and from little- and big-endian bytes;
- `ilog2`, `ilog10`, and `isqrt`;
- Euclidean division and `div_ceil`;
- `is_power_of_two` and `next_power_of_two` on the unsigned integers;
- `midpoint`, the average that never overflows;
- `min`, `max` and `clamp` on the integers;
- `to_int`, which makes 1 or 0 of a `bool`;
- `is_nan`, `is_finite` and `is_infinite` on `f32` and `f64`;
- `min` and `max`, which ignore a single NaN;
- `total_cmp`, the total order of floats;
- `to_bits` and `from_bits`, the bit patterns of `f32` and `f64`;
- `abs` on the signed integers and the floats, and `pow` on the integers;
- `trunc`, `floor`, `ceil`, `round`, `round_ties_even`, and `copysign` on
  the floats;
- `sqrt` on the floats, an intrinsic method;
- trigonometric and hyperbolic functions, logarithms, exponentials, powers, roots, `hypot`, `mul_add`, signs, and the constant functions `pi()` and `e()`, with musl libm's results;
- integer parsing through `Parse`, with `ParseNumberError`;
- radix text: `to_radix` and `parse_radix` on the integers;
- float parsing through `Parse`;
- fixed-point float text: `to_fixed` on `f64`;
- significant-digit float text: `to_precision` on `f32` and `f64`.

The language tier keeps what the compiler knows by name:

| Item | Why it stays in the language tier |
| --- | --- |
| `Num`, `Integer`, `Signed`, `Unsigned`, and `Float` | sealed traits that only the standard library implements ([Numeric Traits](../lang/09-traits.md#numeric-traits)) |
| the numeric families and casts | [Numeric Conversions](../lang/04-type-system.md#numeric-conversions) and [Numeric Casts](../lang/04-type-system.md#numeric-casts) |
| checked operators and their panics | [Integer Arithmetic](../lang/04-type-system.md#integer-arithmetic) |

> **Note.** No numeric value converts implicitly, by
> [`types.num.no-implicit`](../lang/04-type-system.md#r-types.num.no-implicit).
> Each method below takes `other` of its receiver's type, so a value of
> another width is cast first, as in `i64(count).checked_add(total)`.

## Generic Float Methods

Import `std.num.Float` to use math through a `T < Float` bound:

```hd complete std/num/generic-float-methods/float-generic-math.hd
use std.num.Float

fn magnitude[T < Float](x: T, y: T) -> T:
    x.hypot(y)
```

`T` in this section is `f32` or `f64`, the sealed implementations of
[`Float`](../lang/09-traits.md#numeric-traits).

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.float-trait.sqrt] `sqrt` | `fn sqrt(self) -> Self` | the inherent square root of `self` |
| r[std-num.float-trait.sin] `sin` | `fn sin(self) -> Self` | the inherent sine of `self`, in radians |
| r[std-num.float-trait.cos] `cos` | `fn cos(self) -> Self` | the inherent cosine of `self`, in radians |
| r[std-num.float-trait.tan] `tan` | `fn tan(self) -> Self` | the inherent tangent of `self`, in radians |
| r[std-num.float-trait.atan2] `atan2` | `fn atan2(self, x: Self) -> Self` | the inherent two-argument arctangent, with `self` as y and `x` as x |
| r[std-num.float-trait.exp] `exp` | `fn exp(self) -> Self` | the inherent exponential of `self` |
| r[std-num.float-trait.ln] `ln` | `fn ln(self) -> Self` | the inherent natural logarithm of `self` |
| r[std-num.float-trait.powf] `powf` | `fn powf(self, exponent: Self) -> Self` | the inherent real power `self` raised to `exponent` |
| r[std-num.float-trait.abs] `abs` | `fn abs(self) -> Self` | the inherent absolute value of `self` |
| r[std-num.float-trait.floor] `floor` | `fn floor(self) -> Self` | the inherent rounding of `self` toward negative infinity |
| r[std-num.float-trait.hypot] `hypot` | `fn hypot(self, other: Self) -> Self` | the inherent hypotenuse of `self` and `other` |
| r[std-num.float-trait.from-f64] `from_f64` | `fn from_f64(value: f64) -> Self` | the numeric cast `Self(value)` |
| r[std-num.float-trait.to-f64] `to_f64` | `fn to_f64(self) -> f64` | the numeric cast `f64(self)` |

1. r[std-num.float-trait.width] Each math method delegates to the inherent method at its own width, with the same result bits and special-value behavior.
2. r[std-num.float-trait.conversion] `f64` conversions are identity operations, `f32::from_f64` rounds to the nearest `f32` as a numeric cast does, and `f32.to_f64` widens exactly.
3. r[std-num.float-trait.generic] Every method in the table is callable through a `Float` bound.
4. r[std-num.float-trait.inherited] A child trait must not redeclare these members, by [`trait.sealed.member-names.error`](../lang/09-traits.md#r-trait.sealed.member-names.error). Error: `sealed-trait-implementation`.

The inherent methods are specified in [Absolute Value](#absolute-value),
[Float Rounding](#float-rounding), [Square Root](#square-root), and
[Float Math](#float-math).

> **Why.** Generic algorithms share the concrete float APIs, including the
> width-specific `hypot` rounding, without converting their calculations
> through `f64`.

## Checked Arithmetic

A checked method returns `.None` where the operator would panic:

```text complete std/num/checked-arithmetic/num-checked-wrapping.hd
fn total(prices: List[i64]) -> i64?:
    let sum: i64 = 0
    for price in prices:
        sum = sum.checked_add(price)?
    .Some(sum)
```

In this chapter, `N` is any integer type: `i8`, `i16`, `i32`, `i64`, `u8`,
`u16`, `u32`, `u64`, or `usize`.

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.checked.add] `checked_add` | `fn checked_add(self, other: N) -> N?` | `.Some` of the exact sum when `N` holds it, and `.None` otherwise |
| r[std-num.checked.sub] `checked_sub` | `fn checked_sub(self, other: N) -> N?` | `.Some` of the exact difference when `N` holds it, and `.None` otherwise |
| r[std-num.checked.mul] `checked_mul` | `fn checked_mul(self, other: N) -> N?` | `.Some` of the exact product when `N` holds it, and `.None` otherwise |
| r[std-num.checked.div] `checked_div` | `fn checked_div(self, other: N) -> N?` | `.Some(self / other)` when `other` is not zero and `N` holds the quotient, and `.None` otherwise |
| r[std-num.checked.neg] `checked_neg` | `fn checked_neg(self) -> N?` | `.Some` of the exact negation when `N` holds it, and `.None` otherwise |
| r[std-num.checked.rem] `checked_rem` | `fn checked_rem(self, other: N) -> N?` | `.Some(self % other)` when `other` is not zero, and `.None` otherwise |
| r[std-num.checked.pow] `checked_pow` | `fn checked_pow(self, exp: u32) -> N?` | `.Some` of the exact power when `N` holds it, and `.None` otherwise |
| r[std-num.checked.shl] `checked_shl` | `fn checked_shl(self, count: u32) -> N?` | `.Some(self << count)` when `count` is below the bit width of `N`, and `.None` otherwise |

1. r[std-num.methods.every-width] `std.num` declares the checked, wrapping, saturating, `abs_diff`, and bit-count methods as inherent methods of every integer type, which need no `use`.
2. r[std-num.checked.no-panic] A checked method never panics.
3. r[std-num.checked.div.cases] `checked_div` truncates toward zero, as `/` does. It returns `.None` for a zero divisor, and for the minimum value divided by `-1`.
4. r[std-num.checked.rem.min] `checked_rem` of the minimum value by `-1` is `.Some(0)`, since `%` gives zero there by [`types.arith.min-remainder`](../lang/04-type-system.md#r-types.arith.min-remainder).
5. r[std-num.checked.neg.unsigned] So an unsigned `checked_neg` returns `.Some(0)` for zero and `.None` for every other value.

> **Note.** An unsigned `N` holds no value below zero, so its `checked_sub`
> returns `.None` whenever `other` is greater than `self`.

## Wrapping Arithmetic

A wrapping method keeps the low bits of the exact result:

```text complete std/num/checked-arithmetic/num-checked-wrapping.hd
fn next_ticket(counter: i32) -> i32:
    counter.wrapping_add(1)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.wrapping.add] `wrapping_add` | `fn wrapping_add(self, other: N) -> N` | the exact sum, wrapped to `N` |
| r[std-num.wrapping.sub] `wrapping_sub` | `fn wrapping_sub(self, other: N) -> N` | the exact difference, wrapped to `N` |
| r[std-num.wrapping.mul] `wrapping_mul` | `fn wrapping_mul(self, other: N) -> N` | the exact product, wrapped to `N` |

1. r[std-num.wrapping.result] A value wrapped to `N` is the low bits of its two's-complement form, read as `N`, as an integer cast reads them by [`types.cast.wrap`](../lang/04-type-system.md#r-types.cast.wrap).
2. r[std-num.wrapping.no-panic] A wrapping method never panics. So the largest `i32` plus one, wrapped, is the smallest `i32`, and the smallest `i64` times `-1`, wrapped, is the smallest `i64`.

> **Note.** The compiler supplies intrinsic bodies for wrapping arithmetic
> and integer bounds. Each wrapping operation uses one native arithmetic
> instruction, with canonicalization for a narrow result; each bound is a
> width-correct constant.

## Widening Multiplication

An unsigned product can need twice the operand width.

```hd complete std/num/widening-multiplication/unsigned-full-product.hd
tests:
    use std.testing.assert_equal

    it("doubling the largest u64 carries one into the high word"):
        assert_equal(
            u64(2).widening_mul(u64(18446744073709551615)),
            (u64(18446744073709551614), u64(1)),
        )
```

1. r[std-num.widening.widths] `std.num` declares `widening_mul` as an inherent method of `u8`, `u16`, `u32`, `u64`, and `usize`, which needs no `use`.
2. r[std-num.widening.signature] For each such unsigned type `U`, the method has signature `fn widening_mul(self, other: U) -> (U, U)` and requires no effects.
3. r[std-num.widening.product] For a type of width `w` and exact mathematical product `p`, `widening_mul` returns `(low, high)`, where `low = p mod 2^w` and `high = floor(p / 2^w)`.
4. r[std-num.widening.no-panic] `widening_mul` never panics, including when the product exceeds the receiver type's maximum.

> **Note.** A caller needing only the high word writes
> `a.widening_mul(b)._1`. Use `._0` for the low word.
> Narrow integers use one multiplication at the next wider width.
> For `u64`, the implementation uses a native full-width multiply where available, otherwise four half-width products with carries.

## Saturating Arithmetic

A saturating method stops at the nearest bound of `N`:

```text complete std/num/saturating-arithmetic/num-saturating.hd
fn remaining(stock: u32, sold: u32) -> u32:
    stock.saturating_sub(sold)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.saturating.add] `saturating_add` | `fn saturating_add(self, other: N) -> N` | the exact sum, saturated to `N` |
| r[std-num.saturating.sub] `saturating_sub` | `fn saturating_sub(self, other: N) -> N` | the exact difference, saturated to `N` |
| r[std-num.saturating.mul] `saturating_mul` | `fn saturating_mul(self, other: N) -> N` | the exact product, saturated to `N` |

1. r[std-num.saturating.result] A value saturated to `N` is the exact result when `N` holds it. Above the range of `N` it is the largest `N`, and below it the smallest.
2. r[std-num.saturating.no-panic] A saturating method never panics. So a `u32` zero minus one, saturated, is zero.

## Absolute Difference

`abs_diff` returns the distance between two integers:

```text complete std/num/absolute-difference/num-abs-diff.hd
fn gap(a: i32, b: i32) -> u32:
    a.abs_diff(b)
```

| Rule | Method |
| --- | --- |
| r[std-num.abs-diff.i8] On `i8` | `fn abs_diff(self, other: i8) -> u8` |
| r[std-num.abs-diff.i16] On `i16` | `fn abs_diff(self, other: i16) -> u16` |
| r[std-num.abs-diff.i32] On `i32` | `fn abs_diff(self, other: i32) -> u32` |
| r[std-num.abs-diff.i64] On `i64` | `fn abs_diff(self, other: i64) -> u64` |
| r[std-num.abs-diff.u8] On `u8` | `fn abs_diff(self, other: u8) -> u8` |
| r[std-num.abs-diff.u16] On `u16` | `fn abs_diff(self, other: u16) -> u16` |
| r[std-num.abs-diff.u32] On `u32` | `fn abs_diff(self, other: u32) -> u32` |
| r[std-num.abs-diff.u64] On `u64` | `fn abs_diff(self, other: u64) -> u64` |
| r[std-num.abs-diff.usize] On `usize` | `fn abs_diff(self, other: usize) -> usize` |

1. r[std-num.abs-diff] `a.abs_diff(b)` returns the distance between `a` and `b` as the table's result type. That is the receiver's own type when it is unsigned, and otherwise the unsigned type of the same width.
2. r[std-num.abs-diff.no-panic] It never panics, since that unsigned type holds every distance, including the one between the minimum and the maximum.
3. r[std-num.abs-diff.unsigned] The result is unsigned, so a signed operand beside it needs an explicit cast. Without one, the operation is an error. Error: `mixed-signedness`.

```text mixed std/num/absolute-difference/num-abs-diff-unsigned.hd
fn close(a: i32, b: i32, limit: i32) -> bool:
    a.abs_diff(b) < limit  # error: mixed-signedness
```

> **Why.** The distance between the minimum and the maximum of `i32` does
> not fit in `i32`, so a signed result would have to panic. Rust's
> `i32::abs_diff` returns `u32` for the same reason.

## Conversion To And From u64

`Integer` declares two conversions, so generic code can move any integer
through `u64`, as a range over any integer type does:

```text complete std/num/conversion-to-and-from-u64/num-integer-u64.hd
use std.num.Integer

fn widen[N < Integer](n: N) -> u64:
    n.to_u64()

fn narrow[N < Integer](n: u64) -> N:
    N::from_u64(n)
```

| Rule | Member | Result |
| --- | --- | --- |
| r[std-num.u64.to] `to_u64` | `fn to_u64(self) -> u64` | the value as a `u64` |
| r[std-num.u64.from] `from_u64` | `fn from_u64(n: u64) -> Self` | `n` as the integer type |

1. r[std-num.u64.members] The sealed `Integer` trait declares `to_u64` and `from_u64`. Every integer type implements it. Thus `n.to_u64()` and `N::from_u64(n)` work with `N < Integer` and with concrete integer types.
2. r[std-num.u64.checked] Both are checked in every build, as [`trait.num.from-i64-checked`](../lang/09-traits.md#r-trait.num.from-i64-checked) is for `from_i64`. `to_u64` panics on a negative value, and `from_u64` panics when the integer type cannot hold `n`. Panic: `integer-overflow`.
3. r[std-num.u64.exact] A conversion that does not panic is exact: the result is the same number, never a wrapped one. A [numeric cast](../lang/04-type-system.md#numeric-casts) `u64(n)` stays the way to wrap.
4. r[std-num.u64.same-type] On `u64`, both conversions return their argument.
5. r[std-num.u64.cost] Each conversion is a comparison and a cast, with no text round trip.

> **Why.** `from_i64` is already checked, so the new members match it.
> A wrapping conversion would turn a bad range bound into a silent wrong
> number.

## Signed Integers

A signed integer's magnitude fits in the unsigned type of the same width.

```text complete std/num/signed-integers/num-signed.hd
use std.num.Signed

fn magnitude[N < Signed](n: N) -> N::Unsigned:
    n.unsigned_abs()
```

1. r[std-num.signed.trait] `std.num` declares `trait Signed < Integer` with `type Unsigned < Unsigned`. Only the standard library implements it, for `i8`, `i16`, `i32`, and `i64`.
2. r[std-num.signed.width] For each of these types, `N::Unsigned` is the unsigned integer type of the same width, respectively `u8`, `u16`, `u32`, and `u64`.
3. r[std-num.signed.cast] The member `fn cast_unsigned(self) -> Self::Unsigned` preserves the bits of its receiver, as an integer cast to that type does ([`types.cast.wrap`](../lang/04-type-system.md#r-types.cast.wrap)).

## Unsigned Integers

`Unsigned` is the sealed trait of the unsigned integer types. A list
index takes any of them through it:

```text complete std/num/unsigned-integers/num-unsigned-index.hd
use std.num.Unsigned

fn at[T, I < Unsigned](items: &List[T], i: I) -> &T:
    &items[i]
```

| Rule | Member | Result |
| --- | --- | --- |
| r[std-num.unsigned.to-index] `to_index` | `fn to_index(self) -> usize` | the value as a list index |

1. r[std-num.unsigned.trait] `std.num` declares `trait Unsigned < Integer`. It is sealed: `u8`, `u16`, `u32`, `u64`, and `usize` implement it, and only the standard library does.
2. r[std-num.unsigned.exact] `to_index` preserves `usize` and widens `u8`, `u16` and `u32`. A `u64` exceeding the `usize` range gives the largest `usize`. No list reaches that length, so this gives an out-of-bounds index without overflow.
3. r[std-num.unsigned.index] `List[T]` implements `Index[I]`, `IndexMut[I]`, and `IndexSet[I, T]` for every `I < Unsigned`, with one bounds check on `key.to_index()` ([`expr.index.list.unsigned`](../lang/05-expressions.md#r-expr.index.list.unsigned)).

## Bit Counts

The bit counts read the two's-complement form of an integer:

```text complete std/num/bit-counts/num-bit-counts.hd|std/num/bit-counts/num-bit-count-widths.hd
fn flags_set(flags: u8) -> u32:
    flags.count_ones()

fn bit_length(value: u32) -> u32:
    32 - value.leading_zeros()

fn drop_flagged(value: u64, flags: u8) -> u64:
    value >> flags.count_ones()  # a u32 shift count, no cast

fn low_bit(value: u64) -> u32:
    value.trailing_zeros()  # 8 has three trailing zeros.

fn zero_width() -> u32:
    let zero: u16 = 0
    zero.trailing_zeros()  # 16, the type's bit width.
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.bits.count-ones-u32] `count_ones` | `fn count_ones(self) -> u32` | the number of 1 bits in `self` |
| r[std-num.bits.leading-zeros-u32] `leading_zeros` | `fn leading_zeros(self) -> u32` | the number of 0 bits above the highest 1 bit of `self`, which is the bit width of `N` when `self` is zero |
| r[std-num.bits.count-zeros] `count_zeros` | `fn count_zeros(self) -> u32` | the number of 0 bits in `self` |
| r[std-num.bits.leading-ones] `leading_ones` | `fn leading_ones(self) -> u32` | the number of 1 bits above the highest 0 bit of `self`, which is the bit width of `N` when every bit is 1 |
| r[std-num.bits.trailing-ones] `trailing_ones` | `fn trailing_ones(self) -> u32` | the number of 1 bits below the lowest 0 bit of `self`, which is the bit width of `N` when every bit is 1 |

1. r[std-num.bits.signed] A signed value counts its two's-complement bits, so `-1` as `i8` has 8 ones, and a negative value has no leading zeros.
2. r[std-num.bits.no-panic] A bit count never panics.
3. r[std-num.bits.trailing-zeros-u32] `trailing_zeros(self) -> u32` returns the number of zero bits below the lowest one bit of its integer receiver.
4. r[std-num.bits.trailing-zero-width] For a zero value, `trailing_zeros` returns the bit width of its integer type.

> **Note.** The compiler supplies intrinsic bit-count bodies using Wasm
> population-count, leading-zero and trailing-zero instructions. Narrow
> counts use the declared width, and every result is `u32`.
> `count_zeros`, `leading_ones` and `trailing_ones` are written in `hd`
> over those three.

> **Why.** `u32` is an accepted shift-count type
> ([`expr.op.std.shift-unsigned`](../lang/05-expressions.md#r-expr.op.std.shift-unsigned)),
> so a bit count feeds a shift without a cast. Rust's `count_ones` and
> `leading_zeros` return `u32` too.

## Floating-Point Classification

`is_nan` tells NaN apart, since NaN is unequal to itself, and `is_finite`
tells a NaN or an infinity apart from an ordinary value:

```text complete std/num/floating-point-classification/num-is-finite.hd|std/num/floating-point-classification/num-is-nan.hd
fn usable(ratio: f64) -> bool:
    !ratio.is_nan()

fn bounded(ratio: f64) -> bool:
    ratio.is_finite()
```

1. r[std-num.is-nan] `std.num` declares `fn is_nan(self) -> bool` on `f32` and on `f64`. It returns `true` exactly when `self` is a NaN.
2. r[std-num.is-finite] `std.num` declares `fn is_finite(self) -> bool` on `f32` and on `f64`. It returns `true` exactly when `self` is neither a NaN nor an infinity.
3. r[std-num.is-infinite] `std.num` declares `fn is_infinite(self) -> bool` on `f32` and on `f64`, returning `true` exactly for positive or negative infinity.
4. r[std-num.is-sign-negative] `std.num` declares `fn is_sign_negative(self) -> bool` on `f32` and on `f64`. It returns `true` exactly when the sign bit of `self` is set, so `-0.0` gives `true`.
5. r[std-num.is-sign-positive] `std.num` declares `fn is_sign_positive(self) -> bool` on `f32` and on `f64`. It returns `true` exactly when the sign bit of `self` is clear.
6. r[std-num.is-sign.nan] A NaN has a sign bit too, so exactly one of the two sign tests is `true` for every value.
7. r[std-num.is-normal] `std.num` declares `fn is_normal(self) -> bool` on `f32` and on `f64`. It returns `true` exactly when `self` is neither zero, subnormal, infinite, nor NaN.

## Float Bit Patterns

`to_bits` reads a float's IEEE 754 bit pattern and `from_bits` builds a float from one, as Rust's do:

```text complete std/num/float-bit-patterns/num-float-bits.hd
fn is_negative_zero(x: f64) -> bool:
    x.to_bits() == 9223372036854775808
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.float-bits.to] `to_bits` | `fn to_bits(self) -> U` | the bit pattern of `self`, sign bit most significant |
| r[std-num.float-bits.from] `from_bits` | `fn from_bits(bits: U) -> F` | the float whose bit pattern is `bits` |

In this section, `F` is `f64` with `U` as `u64`, or `F` is `f32` with `U` as `u32`.

1. r[std-num.float-bits.widths] The two methods exist on `f32` and on `f64`. `from_bits` takes no receiver, so a call reads `f64::from_bits(bits)`.
2. r[std-num.float-bits.exact] `to_bits` returns the IEEE 754 binary64 pattern of an `f64` and the binary32 pattern of an `f32`. So `1.0.to_bits()` is `4607182418800017408` and `(-0.0).to_bits()` is `9223372036854775808`.
3. r[std-num.float-bits.round-trip] `from_bits(x.to_bits())` has the bits of `x`, and `from_bits(b).to_bits()` is `b`, for every `b`, a NaN's sign and payload included.
4. r[std-num.float-bits.nan] Neither method canonicalizes a NaN. [`types.display.nan-canonical`](../lang/04-type-system.md#r-types.display.nan-canonical) applies only before hashing, boundary serialization, and `Display`, so a NaN's sign and payload are visible to `to_bits` inside the program.
5. r[std-num.float-bits.no-panic] Neither method panics.

> **Why.** Rust has the same pair. No float operation reveals the sign of a
> NaN, so `total_cmp` needs the bits. Each method is one reinterpret
> instruction on Wasm.

## Float Total Order

Floats are not `Ord`, since NaN is unordered. `total_cmp` orders every float, so a list of floats sorts:

```text complete std/num/float-total-order/num-float-total-cmp.hd
fn sorted(times: List[f64]) -> List[f64]:
    times.sorted_by(fn(a: &f64, b: &f64) -> Ordering: a.total_cmp(*b))
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.float-total-cmp.order] `total_cmp` | `fn total_cmp(self, other: F) -> Ordering` | the IEEE 754 totalOrder of `self` and `other` |

In this section, `F` is `f32` or `f64`.

1. r[std-num.float-total-cmp.widths] `total_cmp` exists on `f32` and on `f64`, and takes `other` of the receiver's type.
2. r[std-num.float-total-cmp.sequence] Negative NaNs come first, followed by negative infinity, negative finite values, `-0.0` and `0.0`. Positive finite values follow, then positive infinity and positive NaNs. A NaN's sign is the sign bit of its [bit pattern](#r-std-num.float-bits.to).
3. r[std-num.float-total-cmp.nan-payload] Among NaNs of one sign, the order follows the payload bits read as an unsigned integer, reversed for a negative NaN. So two NaNs with the same bits are `.Equal`.
4. r[std-num.float-total-cmp.equal] `a.total_cmp(b)` is `.Equal` exactly when `a` and `b` have the same bit pattern. So `-0.0` and `0.0` are not equal here, although `==` finds them equal.
5. r[std-num.float-total-cmp.no-panic] `total_cmp` never panics.

> **Why.** This is Rust's `f64::total_cmp`. It compares the bit patterns
> as sign-magnitude integers, which needs no allocation.

## Integer Parsing

`text.parse::[T]()` reads a decimal integer of type `T` from text:

```text complete std/num/integer-parsing/num-parse-integers.hd
use std.num.{ParseNumberError}

fn port(text: string) -> i32:
    match text.parse::[i32]():
        .Ok(value) => value
        .Err(ParseNumberError.OutOfRange) => 65535
        .Err(_) => 8080
```

A failed parse reports one of three errors:

```text type-fragment
pub enum ParseNumberError:
    Empty
    InvalidDigit(position: usize)
    OutOfRange
```

1. r[std-num.parse.error-import] `std.num` declares `ParseNumberError`; code imports it from that module.
2. r[std-num.parse.grammar] The accepted text is an optional `+` or `-`, then one or more decimal digits `0` to `9`, and nothing else.
3. r[std-num.parse.no-literal-syntax] So whitespace, `_` separators, radix prefixes such as `0x`, and type suffixes are not accepted.
4. r[std-num.parse.value] Accepted text gives `.Ok` of its digits read in base ten, negated after a `-`.
5. r[std-num.parse.empty] Empty text gives `.Err(ParseNumberError.Empty)`.
6. r[std-num.parse.order] Non-empty text is read from left to right, and the first error reached is the result.
7. r[std-num.parse.invalid-digit-byte] A character that breaks the grammar gives `.Err(ParseNumberError.InvalidDigit(position))`. `position` is its byte offset into the text.
8. r[std-num.parse.end-of-text-bytes] Text that ends where the grammar needs a digit gives `InvalidDigit` at the text's length in bytes, so a lone `-` or `+` gives `InvalidDigit(1)`.
9. r[std-num.parse.out-of-range] A digit that takes the value read so far out of the result type's range gives `.Err(ParseNumberError.OutOfRange)`.
10. r[std-num.parse.error-traits] `ParseNumberError` implements `Eq` and `Display`.
11. r[std-num.parse.unsigned-type-grammar] Unsigned integer types read the same grammar without the `-`: an optional `+`, then one or more digits. Every other rule above holds for them, with the result type's range.
12. r[std-num.parse.unsigned.minus] A `-` at the start of the text is an invalid digit, so `"-1"`, `"-0"`, and `"-"` give `.Err(ParseNumberError.InvalidDigit(0))`.
13. r[std-num.parse.usize-type-range] `usize` parsing uses the target width by [`types.usize.width`](../lang/04-type-system.md#r-types.usize.width). Its range matches `u64` on native and `u32` on Wasm32.
14. r[std-num.parse.usize-type-range.wasm64] On native and Wasm64 `usize` parsing has the range of `u64`, by [`types.usize.width.wasm64`](../lang/04-type-system.md#r-types.usize.width.wasm64).

| Text | `text.parse::[i32]()` gives |
| --- | --- |
| `"42"`, `"+42"`, `"042"` | `.Ok(42)` |
| `"-2147483648"` | `.Ok` of the smallest `i32` |
| `""` | `.Err(Empty)` |
| `" 42"` | `.Err(InvalidDigit(0))` |
| `"-"`, `"+"` | `.Err(InvalidDigit(1))` |
| `"1_000"`, `"0x10"` | `.Err(InvalidDigit(1))` |
| `"2147483648"`, `"99999999999x"` | `.Err(OutOfRange)` |

| Text | `text.parse::[u32]()` gives |
| --- | --- |
| `"42"`, `"+42"` | `.Ok(42)` |
| `"4294967295"` | `.Ok` of the largest `u32` |
| `"4294967296"` | `.Err(OutOfRange)` |
| `"-1"`, `"-0"`, `"-"` | `.Err(InvalidDigit(0))` |
| `"+"` | `.Err(InvalidDigit(1))` |
| `""` | `.Err(Empty)` |

> **Note.** Every character before `position` is ASCII, so `position` is
> also the character's index.

> **Why.** Parsing reads user input, which should not accept source
> literal syntax. The grammar is Rust's `str::parse` for integers, and
> Rust's unsigned types reject a leading `-` as an invalid digit too.

### Parse Impls

Every number type implements [`Parse`](text.md#parsing-text), so
`"42".parse::[u8]()` reads a `u8`:

```text complete std/num/integer-parsing/num-parse-trait.hd
use std.num.ParseNumberError

fn byte(text: string) -> Result[u8, ParseNumberError]:
    text.parse::[u8]()
```

1. r[std-num.parse.trait-impls] `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, `usize`, `f32`, and `f64` each implement `Parse` with `Error` set to `ParseNumberError`.
2. r[std-num.parse.integer-grammar] Integer `Parse` implementations read the signed or unsigned grammar above within their type's range, with the errors and positions defined there.
3. r[std-num.parse.trait-narrow] For `i8`, `i16`, `u8`, and `u16`, a value past the type's range gives `.Err(ParseNumberError.OutOfRange)`, so `"256".parse::[u8]()` and `"-129".parse::[i8]()` fail.
4. r[std-num.parse.float64] `f64` parsing reads the grammar and values defined by [Float Parsing](#float-parsing).
5. r[std-num.parse.float32] `f32` parsing reads the `f64` grammar and errors, then rounds the resulting value to `f32`.

> **Why.** The text of a number is the same whatever the type that reads
> it, so each width reuses one grammar. Rust parses `f32` text directly, so
> a few decimals that sit between two `f32` values may round differently
> here, since the value is rounded twice.

## Radix Text

`to_radix` writes an integer in a base from 2 to 36, and `parse_radix` reads
it back, for hex ids, colors, and file modes:

```text complete std/num/radix-text/num-radix-text.hd
use std.num.ParseNumberError

fn id_text(id: u32) -> string:
    id.to_radix(16).pad_start(8, '0')

fn mode(text: string) -> Result[u32, ParseNumberError]:
    u32::parse_radix(text, 8)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.radix.to-radix] `to_radix` | `fn to_radix(self, radix: u32) -> string` | the digits of `self` in `radix` |
| r[std-num.radix.parse-radix] `parse_radix` | `fn parse_radix(text: string, radix: u32) -> Result[N, ParseNumberError]` | the integer that `text` spells in `radix`, or the first error |

1. r[std-num.radix.widths] Both exist on every integer type, `i8` to `i64` and `u8` to `u64` including `usize`, and use that type's range. `parse_radix` takes no receiver: `i32::parse_radix("ff", 16)`.
2. r[std-num.radix.bad-radix] A `radix` below 2 or above 36 panics with `explicit-panic`, in both methods, as [`std-text.char.to-digit.radix`](text.md#r-std-text.char.to-digit.radix) does.
3. r[std-num.radix.digits] The digits are `0` to `9` and then `a` to `z`, so `z` is 35.
4. r[std-num.radix.to-radix.format] `to_radix` writes no leading zeros, writes letters in lowercase, writes no prefix such as `0x`, and writes `0` for zero.
5. r[std-num.radix.to-radix.sign] A negative value is written as `-` and then the digits of its magnitude. The minimum value of a signed type is written in full, so `i32` minimum in radix 16 is `-80000000`.
6. r[std-num.radix.parse.grammar] `parse_radix` accepts an optional `+` or `-`, then one or more digits of `radix`, and nothing else. A letter digit is accepted in either case.
7. r[std-num.radix.parse.no-prefix] So whitespace, `_` separators, and prefixes such as `0x` are not accepted; `"0xff"` in radix 16 gives `InvalidDigit(1)`.
8. r[std-num.radix.parse.unsigned] An unsigned type rejects a leading `-` as an invalid digit at position 0, as [`std-num.parse.unsigned.minus`](#r-std-num.parse.unsigned.minus) does.
9. r[std-num.radix.parse.errors] The errors, their positions, and their order are those of [`std-num.parse.empty`](#r-std-num.parse.empty), [`std-num.parse.order`](#r-std-num.parse.order), [`std-num.parse.invalid-digit-byte`](#r-std-num.parse.invalid-digit-byte), [`std-num.parse.end-of-text-bytes`](#r-std-num.parse.end-of-text-bytes), and [`std-num.parse.out-of-range`](#r-std-num.parse.out-of-range). A character that is not a digit of `radix` is an invalid digit.
10. r[std-num.radix.round-trip] For every integer `x` of type `N` and every `radix` from 2 to 36, `N::parse_radix(x.to_radix(radix), radix)` gives `.Ok(x)`, the minimum and maximum of each width included.
11. r[std-num.radix.cost] `to_radix` builds its text in one buffer, not one string per digit, so its cost is linear in the number of digits.

| Call | Result |
| --- | --- |
| `(255).to_radix(16)` | `"ff"` |
| `(-255).to_radix(2)` | `"-11111111"` |
| the `u64` maximum, `to_radix(36)` | `"3w5e11264sgsf"` |
| `i32::parse_radix("-FF", 16)` | `.Ok(-255)` |
| `i32::parse_radix("12", 2)` | `.Err(ParseNumberError.InvalidDigit(1))` |
| `u8::parse_radix("100", 16)` | `.Err(ParseNumberError.OutOfRange)` |
| `u8::parse_radix("-1", 10)` | `.Err(ParseNumberError.InvalidDigit(0))` |
| `i32::parse_radix("1", 37)` | panics |

> **Why.** The names and the 2 to 36 range follow Go's `FormatInt` and
> `ParseInt` and Rust's `from_str_radix`. Lowercase output, no prefix, an
> optional sign, and a panic for a bad radix are what those APIs share.

## Float Parsing

`text.parse::[f64]()` reads a decimal number, or one of the words `nan`,
`inf`, and `infinity`:

```text complete std/num/float-parsing/num-parse-f64-errors.hd
fn ratio(text: string) -> f64:
    match text.parse::[f64]():
        .Ok(value) => value
        .Err(_) => 0.0
```

2. r[std-num.parse-f64.float-grammar] The accepted text is an optional `+` or `-`, then a decimal number or a special word.
3. r[std-num.parse-f64.decimal] A decimal number is digits, then optionally `.` and more digits, then an optional exponent. Either side of the `.` may be empty, but not both.
4. r[std-num.parse-f64.exponent] An exponent is `e` or `E`, an optional `+` or `-`, and one or more digits.
5. r[std-num.parse-f64.special] A special word is `nan`, `inf`, or `infinity`, with each letter in either case.
6. r[std-num.parse-f64.excluded] So whitespace, `_` separators, hex digits, a type suffix, and a `,` decimal mark are not accepted.
7. r[std-num.parse-f64.decimal-value] A decimal number gives `.Ok` of the `f64` nearest its decimal value, with a tie rounded to the one with an even significand.
8. r[std-num.parse-f64.sign] A leading `-` negates the value, so `-0` gives `-0.0`. A leading `+` changes nothing.
9. r[std-num.parse-f64.range] So a value past the finite `f64` range gives an infinity, and a value too small for the smallest subnormal gives a zero. Each keeps the text's sign.
10. r[std-num.parse-f64.special-value] `nan` gives a NaN, and `inf` and `infinity` give positive infinity, negated by a leading `-`.
11. r[std-num.parse-f64.empty] Empty text gives `.Err(ParseNumberError.Empty)`.
12. r[std-num.parse-f64.invalid-digit-byte] Other text is read from left to right. The first character that no continuation of the grammar allows gives `.Err(ParseNumberError.InvalidDigit(position))`, with its byte offset into the text.
13. r[std-num.parse-f64.text-end] Text that ends before the grammar is complete gives `InvalidDigit` at the text's length in characters. So a lone `-` gives `InvalidDigit(1)` and `in` gives `InvalidDigit(2)`.
14. r[std-num.parse.float64-no-out-of-range] `f64` parsing never gives `OutOfRange`.
15. r[std-num.parse.float64-round-trip] For every `f64` value `x`, `x.to_string().parse::[f64]()` gives `.Ok` of `x`: the same value with the same sign, or a NaN when `x` is a NaN.

| Text | `text.parse::[f64]()` gives |
| --- | --- |
| `"1.5"`, `"+1.5"`, `"15e-1"`, `"15E-1"` | `.Ok(1.5)` |
| `".5"`, `"-.5"` | `.Ok(0.5)`, `.Ok(-0.5)` |
| `"5."`, `"007"` | `.Ok(5.0)`, `.Ok(7.0)` |
| `"-0"`, `"-0.0"` | `.Ok(-0.0)` |
| `"9007199254740993"` | `.Ok(9007199254740992.0)`, the even one of the two nearest |
| `"1e400"`, `"-1e400"` | `.Ok` of positive infinity, and of negative infinity |
| `"1e-400"`, `"-1e-400"` | `.Ok(0.0)`, `.Ok(-0.0)` |
| `"NaN"`, `"nan"`, `"-nan"` | `.Ok` of a NaN |
| `"inf"`, `"Infinity"`, `"+INF"` | `.Ok` of positive infinity |
| `"-inf"`, `"-Infinity"` | `.Ok` of negative infinity |

| Text | `text.parse::[f64]()` gives |
| --- | --- |
| `""` | `.Err(Empty)` |
| `" 1.5"`, `"e5"` | `.Err(InvalidDigit(0))` |
| `"1_000.5"`, `"0x1p-3"`, `"1,5"`, `"--1"` | `.Err(InvalidDigit(1))` |
| `"."`, `"+"`, `"-"` | `.Err(InvalidDigit(1))`, at the text's end |
| `"1e"`, `"in"` | `.Err(InvalidDigit(2))`, at the text's end |
| `"1.5 "`, `"1.5f"`, `"nana"` | `.Err(InvalidDigit(3))` |
| `"1e+"` | `.Err(InvalidDigit(3))`, at the text's end |
| `"+nan5"` | `.Err(InvalidDigit(4))` |
| `"infinit"` | `.Err(InvalidDigit(7))`, at the text's end |

> **Why.** The grammar is Rust's `str::parse::<f64>`, so every text that
> `Display` writes parses back, `NaN`, `inf`, and `-0.0` included. Correct
> rounding is what Rust and `serde_json` give.

> **Note.** `std.encoding.json` checks its own grammar, that of RFC 8259, before it
> calls `text.parse::[f64]()`. So JSON text still rejects `NaN`, `+1`, `.5`, and
> `5.`, by [`std-json.parse.number.grammar`](json.md#r-std-json.parse.number.grammar).

See also: [Strings](../lang/04-type-system.md#strings), [Result](result.md), [JSON Numbers](json.md#number-syntax).

## Fixed-Point Text

`to_fixed` writes an `f64` with a fixed number of digits after the
decimal point:

```text complete std/num/fixed-point-text/num-to-fixed.hd
fn price(amount: f64) -> string:
    amount.to_fixed(2)  # "3.14" for 3.14159

fn seconds(elapsed: f64) -> string:
    elapsed.to_fixed(0)  # "2" for 2.5, a tie rounded to even
```

| Rule | Method |
| --- | --- |
| r[std-num.to-fixed.decl] `to_fixed` | `pub fn to_fixed(self, digits: usize) -> string`, on `f64` |

1. r[std-num.to-fixed.value] For a finite `self`, `to_fixed(digits)` writes the multiple of 10 to the power `-digits` nearest the exact value of `self`.
2. r[std-num.to-fixed.ties] When two multiples are equally near, it writes the one whose last digit is even.
3. r[std-num.to-fixed.form] The text is an optional `-`, then the integer part in decimal with no leading zero but a lone `0`. When `digits` is above 0, `.` and exactly `digits` digits follow.
4. r[std-num.to-fixed.no-exponent] The text never uses scientific notation, however large or small the value.
5. r[std-num.to-fixed.sign] The text starts with `-` exactly when `self` has its sign bit set, so `(-0.0).to_fixed(1)` is `"-0.0"` and `(-0.001).to_fixed(2)` is `"-0.00"`.
6. r[std-num.to-fixed.special] A NaN gives `NaN`, and the infinities give `inf` and `-inf`, the text that [`types.display.special`](../lang/04-type-system.md#r-types.display.special) gives.
7. r[std-num.to-fixed.digits-max] A `digits` above 100 panics. Panic: `explicit-panic`.

| Call | Result |
| --- | --- |
| `3.14159.to_fixed(2)` | `"3.14"` |
| `0.125.to_fixed(2)` | `"0.12"`, since 0.125 is exact and the tie goes to 2 |
| `0.1.to_fixed(20)` | `"0.10000000000000000555"`, the exact value of the nearest `f64` |
| `1e21.to_fixed(1)` | `"1000000000000000000000.0"` |
| `(-1.5).to_fixed(0)` | `"-2"` |
| `7.0.to_fixed(0)` | `"7"` |

> **Why.** Python's `f"{x:.2f}"` rounds the exact binary value, ties to
> even, and keeps the sign of a negative zero, as these rules do.
> JavaScript's `toFixed` rounds a tie away from zero and drops that sign.

See also: [Numeric Display](../lang/04-type-system.md#numeric-display), [Float Parsing](#float-parsing).

## Significant-Digit Text

`to_precision` writes a float with a fixed number of significant digits,
in the text of JavaScript's `Number.prototype.toPrecision`:

```text complete std/num/significant-digit-text/num-to-precision.hd
fn latency(ms: f64) -> string:
    ms.to_precision(3)  # "1.23" for 1.2345, "1.23e+3" for 1234.5
```

| Rule | Method |
| --- | --- |
| r[std-num.to-precision.decl] `to_precision` | `pub fn to_precision(self, digits: u32) -> string`, on `f32` and `f64` |

1. r[std-num.to-precision.value] For finite nonzero `self`, `to_precision(digits)` selects an integer `n` with exactly `digits` digits and an exponent `e`. It writes the value `n × 10^(e - digits + 1)` nearest the exact magnitude of `self`.
2. r[std-num.to-precision.ties] When two such pairs are equally near, it picks the one with the larger magnitude, so `9.5.to_precision(1)` is `"1e+1"`.
3. r[std-num.to-precision.zero] A zero of either sign has an `n` of `digits` zeros and an `e` of 0.
4. r[std-num.to-precision.exponent-form] Use exponent form when `e` is below -6 or at least `digits`. Write the first digit of `n`. If `digits` exceeds 1, append `.` and the remaining digits.
5. r[std-num.to-precision.exponent-text] Append the letter `e` followed by `+` for positive `e` and `-` otherwise. Then append the decimal magnitude of `e` without leading zeros.
6. r[std-num.to-precision.fixed-form] Otherwise write every digit of `n`. For nonnegative `e`, insert `.` after the first `e + 1` digits unless `e` equals `digits - 1`. In that case omit the point.
7. r[std-num.to-precision.fixed-below-one] When `e` is below 0, `0.` and `-e - 1` zeros come before the digits of `n`.
8. r[std-num.to-precision.sign] The text starts with `-` exactly when `self` is below 0, so `(-0.0).to_precision(2)` is `"0.0"`.
9. r[std-num.to-precision.f32] On `f32`, the text is that of `f64.to_precision` on the same value, which `f64` holds exactly.
10. r[std-num.to-precision.special] For `to_precision`, NaN and positive and negative infinity give `NaN`, `inf` and `-inf` respectively, following [`types.display.special`](../lang/04-type-system.md#r-types.display.special).
11. r[std-num.to-precision.digits-range] A `digits` of 0 or above 100 panics. Panic: `explicit-panic`.

| Call | Result |
| --- | --- |
| `1.0.to_precision(3)` | `"1.00"`, trailing zeros kept |
| `1.125.to_precision(3)` | `"1.13"`, since 1.125 is exact and the tie goes up |
| `9.995.to_precision(3)` | `"9.99"`, since the nearest `f64` is below 9.995 |
| `999.5.to_precision(3)` | `"1.00e+3"`, a carry into the exponent form |
| `123456.0.to_precision(3)` | `"1.23e+5"` |
| `0.000001234.to_precision(2)` | `"0.0000012"`, `e` of -6 |
| `0.0000001234.to_precision(2)` | `"1.2e-7"`, `e` of -7 |
| `5e-324.to_precision(3)` | `"4.94e-324"` |
| `(-2.5).to_precision(1)` | `"-3"` |
| `0.0.to_precision(3)` | `"0.00"` |

> **Why.** Ports of JavaScript reports need its exact output.
> ECMA-262's `Number.prototype.toPrecision` rounds the exact binary value once and chooses the larger `n` for ties (step 10).
> Negative zero has no sign in the output.
> Only special values differ because hd retains its `Display` spelling, as `to_fixed` does.

See also: [Fixed-Point Text](#fixed-point-text), [Numeric Display](../lang/04-type-system.md#numeric-display).

## Rotation

`rotate_left` and `rotate_right` turn the bits of an integer around its two
ends, so no bit is lost:

```text complete std/num/rotation/num-rotate.hd
fn next_state(state: u32) -> u32:
    state.rotate_left(5) ^ state

fn swap_nibbles(byte: u8) -> u8:
    byte.rotate_left(4)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.rotate.left] `rotate_left` | `fn rotate_left(self, count: u32) -> N` | the bits of `self` moved `count` places toward the high end, with the bits that leave the top entering at the bottom |
| r[std-num.rotate.right] `rotate_right` | `fn rotate_right(self, count: u32) -> N` | the bits of `self` moved `count` places toward the low end, with the bits that leave the bottom entering at the top |

1. r[std-num.rotate.widths] Both methods exist on every integer type, `i8` to `i64` and `u8` to `u64`, and return the receiver's type.
2. r[std-num.rotate.count-modulo] The count is taken modulo the bit width of the type, so a count of 0 or of the width returns `self`.
3. r[std-num.rotate.signed] A signed value rotates its two's-complement bits, so the sign bit moves like any other bit.
4. r[std-num.rotate.inverse] `x.rotate_right(n)` undoes `x.rotate_left(n)`.
5. r[std-num.rotate.no-panic] A rotation never panics.

| Call | Result |
| --- | --- |
| the `u8` value `150` (`10010110`), `rotate_left(1)` | `45` (`00101101`) |
| the `u8` value `150`, `rotate_right(3)` | `210` (`11010010`) |
| the `u8` value `150`, `rotate_left(9)` | `45`, since 9 is 1 modulo 8 |
| the `i8` value `-128`, `rotate_left(1)` | `1` |
| the `i32` value `-2`, `rotate_right(1)` | `2147483647` |
| the `u32` value `0x12345678`, `rotate_left(8)` | `0x34567812` |

> **Why.** The names and the `u32` count are Rust's `rotate_left` and
> `rotate_right`.

## Absolute Value

`abs` returns the magnitude of a signed integer:

```text complete std/num/absolute-value/num-abs.hd
fn distance_from_zero(offset: i32) -> i32:
    offset.abs()
```

| Rule | Method |
| --- | --- |
| r[std-num.abs.i8] On `i8` | `fn abs(self) -> i8` |
| r[std-num.abs.i16] On `i16` | `fn abs(self) -> i16` |
| r[std-num.abs.i32] On `i32` | `fn abs(self) -> i32` |
| r[std-num.abs.i64] On `i64` | `fn abs(self) -> i64` |

1. r[std-num.abs.value] `x.abs()` returns `x` when `x` is not negative, and `-x` otherwise.
2. r[std-num.abs.widths] `abs` exists on the signed integer types only. An unsigned value is its own magnitude, so `abs` on an unsigned type is an unknown method. Error: `unknown-method`.
3. r[std-num.abs.min] The smallest value of a width has no positive twin, so its `abs` overflows exactly as `-x` does, by [`types.arith.checked`](../lang/04-type-system.md#r-types.arith.checked). It panics in a debug or test build and wraps to the smallest value in a release build. Panic: `integer-overflow`.

> **Why.** Rust's `i32::abs` behaves the same way. `abs_diff` is the call
> that never overflows, since its result is unsigned.

## Powers

`pow` raises an integer to a `u32` exponent:

```text complete std/num/powers/num-pow.hd
fn cube(side: i32) -> i32:
    side.pow(3)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.pow.decl] `pow` | `fn pow(self, exp: u32) -> N` | `self` multiplied by itself `exp` times |

1. r[std-num.pow.widths] `pow` exists on every integer type, `i8` to `i64` and `u8` to `u64` and `usize`, and returns the receiver's type.
2. r[std-num.pow.value] `x.pow(n)` is the product of `n` copies of `x`, computed with the `*` operator of `N`.
3. r[std-num.pow.zero-exponent] `x.pow(0)` is 1 for every `x`, so `0.pow(0)` is 1.
4. r[std-num.pow.overflow] A power that `N` cannot hold overflows as `*` does. It panics in a debug or test build and wraps in a release build. Panic: `integer-overflow`.
5. r[std-num.pow.no-early-overflow] A power that `N` holds never overflows, whatever the exponent's bits. So `(-2).pow(7)` is the smallest `i8`.

| Call | Result |
| --- | --- |
| `2.pow(10)` | `1024` |
| the `i8` value `-2`, `pow(7)` | `-128` |
| the `u8` value `3`, `pow(5)` | `243` |
| the `i32` value `5`, `pow(0)` | `1` |
| the `i8` value `-2`, `pow(8)` | panics in a debug or test build, since 256 is out of range |

> **Why.** Rust's `pow` takes a `u32` exponent and overflows like `*`.

## Overflowing Arithmetic

An overflowing method returns the wrapped result and whether it wrapped:

```text complete std/num/overflowing-arithmetic/num-overflowing.hd
fn add_with_carry(a: u64, b: u64) -> (u64, bool):
    a.overflowing_add(b)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.overflowing.add] `overflowing_add` | `fn overflowing_add(self, other: N) -> (N, bool)` | the sum wrapped to `N`, and whether the exact sum is out of range |
| r[std-num.overflowing.sub] `overflowing_sub` | `fn overflowing_sub(self, other: N) -> (N, bool)` | the difference wrapped to `N`, and whether the exact difference is out of range |
| r[std-num.overflowing.mul] `overflowing_mul` | `fn overflowing_mul(self, other: N) -> (N, bool)` | the product wrapped to `N`, and whether the exact product is out of range |
| r[std-num.overflowing.div] `overflowing_div` | `fn overflowing_div(self, other: N) -> (N, bool)` | `(self / other, false)`, except `(self, true)` for the minimum value over `-1` |
| r[std-num.overflowing.rem] `overflowing_rem` | `fn overflowing_rem(self, other: N) -> (N, bool)` | `(self % other, false)` |
| r[std-num.overflowing.neg] `overflowing_neg` | `fn overflowing_neg(self) -> (N, bool)` | the negation wrapped to `N`, and whether the exact negation is out of range |
| r[std-num.overflowing.shl] `overflowing_shl` | `fn overflowing_shl(self, count: u32) -> (N, bool)` | `self` shifted left by `count` modulo the bit width, and whether `count` is at least the bit width |
| r[std-num.overflowing.shr] `overflowing_shr` | `fn overflowing_shr(self, count: u32) -> (N, bool)` | `self` shifted right by `count` modulo the bit width, and whether `count` is at least the bit width |
| r[std-num.overflowing.pow] `overflowing_pow` | `fn overflowing_pow(self, exp: u32) -> (N, bool)` | the power wrapped to `N`, and whether the exact power is out of range |
| r[std-num.overflowing.div-euclid] `overflowing_div_euclid` | `fn overflowing_div_euclid(self, other: N) -> (N, bool)` | `(self.div_euclid(other), false)`, except `(self, true)` for the minimum value over `-1` |
| r[std-num.overflowing.rem-euclid] `overflowing_rem_euclid` | `fn overflowing_rem_euclid(self, other: N) -> (N, bool)` | `(self.rem_euclid(other), false)` |
| r[std-num.overflowing.abs] `overflowing_abs` | `fn overflowing_abs(self) -> (N, bool)` | the absolute value wrapped to `N`, and whether the exact one is out of range |

1. r[std-num.overflowing.widths] Every method in the table exists on every integer type, except `overflowing_abs`, which exists on the signed types only, as `abs` does.
2. r[std-num.overflowing.wrapped] A wrapped result is the one [`std-num.wrapping.result`](#r-std-num.wrapping.result) defines. So the largest `i32` plus one gives the smallest `i32` and `true`.
3. r[std-num.overflowing.division-by-zero] A zero divisor panics in the four division methods, as `/` and `%` do. Panic: `integer-division-by-zero`.
4. r[std-num.overflowing.no-panic] Every other overflowing method never panics, in any build.

> **Note.** `overflowing_rem` and `overflowing_rem_euclid` always report
> `false`. The minimum value modulo `-1` is zero by
> [`types.arith.min-remainder`](../lang/04-type-system.md#r-types.arith.min-remainder),
> where Rust's `%` overflows and its methods report `true`.

> **Why.** The names and the `(N, bool)` pair are Rust's `overflowing_*`
> methods. A carry chain or a hash reads the flag without a branch on an
> optional.

## Signs

The sign methods read the sign of a signed integer:

```text complete std/num/signs/num-signs.hd
fn direction(delta: i32) -> i32:
    delta.signum()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.sign.signum] `signum` | `fn signum(self) -> N` | `-1`, `0` or `1`, as `self` is negative, zero or positive |
| r[std-num.sign.is-negative] `is_negative` | `fn is_negative(self) -> bool` | whether `self` is below zero |
| r[std-num.sign.is-positive] `is_positive` | `fn is_positive(self) -> bool` | whether `self` is above zero |
| r[std-num.checked.abs] `checked_abs` | `fn checked_abs(self) -> N?` | `.Some(self.abs())`, or `.None` for the minimum value |
| r[std-num.sign.unsigned-abs] `unsigned_abs` | `fn unsigned_abs(self) -> U` | the magnitude of `self` as `U`, the unsigned type of the same width |

1. r[std-num.sign.widths] These methods exist on `i8`, `i16`, `i32` and `i64` only. On an unsigned type each is an unknown method. Error: `unknown-method`.
2. r[std-num.sign.zero] Zero is neither negative nor positive, and its `signum` is `0`.
3. r[std-num.sign.no-panic] None of them panics. `U` holds every magnitude, so `unsigned_abs` of the smallest `i8` is `128`.

```text mixed std/num/signs/num-signs-unsigned.hd
fn level(count: u32) -> u32:
    count.signum()  # error: unknown-method
```

> **Why.** The names are Rust's. Rust also declares them on the signed
> types only.

## Byte And Bit Order

The order methods reverse an integer's bytes or bits, or convert it to and
from its bytes:

```text complete std/num/byte-and-bit-order/num-byte-order.hd
fn length_prefix(length: u32) -> List[u8]:
    length.to_be_bytes()

fn read_length(prefix: List[u8]) -> u32:
    u32::from_be_bytes(prefix)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.order.swap-bytes] `swap_bytes` | `fn swap_bytes(self) -> N` | `self` with its bytes in reverse order |
| r[std-num.order.reverse-bits] `reverse_bits` | `fn reverse_bits(self) -> N` | `self` with its bits in reverse order |
| r[std-num.order.to-le-bytes] `to_le_bytes` | `fn to_le_bytes(self) -> List[u8]` | the bytes of `self`, least significant first |
| r[std-num.order.to-be-bytes] `to_be_bytes` | `fn to_be_bytes(self) -> List[u8]` | the bytes of `self`, most significant first |
| r[std-num.order.from-le-bytes] `from_le_bytes` | `fn from_le_bytes(bytes: List[u8]) -> N` | the integer whose bytes, least significant first, are `bytes` |
| r[std-num.order.from-be-bytes] `from_be_bytes` | `fn from_be_bytes(bytes: List[u8]) -> N` | the integer whose bytes, most significant first, are `bytes` |

1. r[std-num.order.widths] All six exist on every integer type. `from_le_bytes` and `from_be_bytes` take no receiver, so a call reads `u32::from_be_bytes(bytes)`.
2. r[std-num.order.length] An integer has as many bytes as its bit width over 8: one for `i8`, four for `usize`, and eight for `u64`.
3. r[std-num.order.signed] A signed value's bytes and bits are those of its two's-complement form. So `-2` as `i16` has the big-endian bytes `[0xff, 0xfe]`.
4. r[std-num.order.round-trip] `N::from_le_bytes(x.to_le_bytes())` and `N::from_be_bytes(x.to_be_bytes())` give `x`.
5. r[std-num.order.wrong-length] A list whose length is not the integer's byte count makes `from_le_bytes` and `from_be_bytes` panic. Panic: `explicit-panic`.
6. r[std-num.order.no-panic] The other four methods never panic.

| Call | Result |
| --- | --- |
| the `u32` value `0x12345678`, `swap_bytes()` | `0x78563412` |
| the `u32` value `0x12345678`, `reverse_bits()` | `0x1e6a2c48` |
| the `u16` value `0x1234`, `to_le_bytes()` | `[0x34, 0x12]` |
| the `i8` value `-128`, `reverse_bits()` | `1` |

> **Why.** Rust gives byte arrays a fixed length in their type.
> hd uses Rust's method names but represents bytes as `List[u8]`, as in [Encoding](encoding.md).
> Each `from_*` method checks the length.

## Integer Logarithms And Roots

`ilog2`, `ilog10` and `isqrt` return a logarithm or a square root, rounded
down:

```text complete std/num/integer-logarithms-and-roots/num-ilog-isqrt.hd
fn digit_count(value: u64) -> u32:
    if value == 0: 1 else: value.ilog10() + 1
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.log.ilog2] `ilog2` | `fn ilog2(self) -> u32` | the base-2 logarithm of `self`, rounded down |
| r[std-num.log.ilog10] `ilog10` | `fn ilog10(self) -> u32` | the base-10 logarithm of `self`, rounded down |
| r[std-num.log.isqrt] `isqrt` | `fn isqrt(self) -> N` | the square root of `self`, rounded down |

1. r[std-num.log.widths] All three exist on every integer type.
2. r[std-num.log.exact] Each result is exact for every value of every width. So the largest `u64` has an `ilog2` of 63, an `ilog10` of 19, and an `isqrt` of 4294967295.
3. r[std-num.log.not-positive] `ilog2` or `ilog10` of zero or of a negative value panics. Panic: `explicit-panic`.
4. r[std-num.log.negative-root] `isqrt` of a negative value panics. Panic: `explicit-panic`.

> **Why.** The names are Rust's, and so are the panics: neither logarithm
> nor the root of a negative value is an integer.

## Euclidean Division

`div_euclid` and `rem_euclid` divide with a remainder that is never
negative, and `div_ceil` rounds the quotient up:

```text complete std/num/euclidean-division/num-euclid.hd
fn weekday(day: i64) -> i64:
    day.rem_euclid(7)

fn page_count(items: u32, per_page: u32) -> u32:
    items.div_ceil(per_page)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.division.div-euclid] `div_euclid` | `fn div_euclid(self, other: N) -> N` | the quotient `q` of `self == q * other + r`, where `r` is not negative and is below the magnitude of `other` |
| r[std-num.division.rem-euclid] `rem_euclid` | `fn rem_euclid(self, other: N) -> N` | the remainder `r` of that equation |
| r[std-num.division.div-ceil] `div_ceil` | `fn div_ceil(self, other: N) -> N` | the exact quotient rounded toward positive infinity |

1. r[std-num.division.widths] Every integer type provides `div_euclid`, `rem_euclid` and `div_ceil`.
2. r[std-num.division.examples] So `(-7).div_euclid(2)` is `-4`, `(-7).rem_euclid(2)` is `1`, and `(-7).div_ceil(2)` is `-3`.
3. r[std-num.division.unsigned] On an unsigned type, `div_euclid` and `rem_euclid` equal `/` and `%`.
4. r[std-num.division.zero] A zero divisor panics, as `/` and `%` do. Panic: `integer-division-by-zero`.
5. r[std-num.division.min] `div_euclid` and `div_ceil` of the minimum value by `-1` overflow as `/` does, in every build. Panic: `integer-overflow`.
6. r[std-num.division.min-remainder] `rem_euclid` of the minimum value by `-1` is `0`, as `%` gives.

> **Why.** The names are Rust's. Rust's `div_ceil` is stable on the
> unsigned types; hd declares it on every width with the same meaning.

## Powers Of Two

`is_power_of_two` and `next_power_of_two` find powers of two among the
unsigned integers:

```text complete std/num/powers-of-two/num-power-of-two.hd
fn bucket_count(wanted: usize) -> usize:
    wanted.next_power_of_two()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.power-of-two.is] `is_power_of_two` | `fn is_power_of_two(self) -> bool` | whether `self` has exactly one 1 bit |
| r[std-num.power-of-two.next] `next_power_of_two` | `fn next_power_of_two(self) -> N` | the least power of two that is not below `self` |

1. r[std-num.power-of-two.widths] Both exist on the unsigned types only. On a signed type each is an unknown method. Error: `unknown-method`.
2. r[std-num.power-of-two.zero] Zero is not a power of two, and its next power of two is `1`.
3. r[std-num.power-of-two.overflow] A value above the largest power of two of `N` overflows as `*` does. It panics in a debug or test build and gives `0` in a release build. Panic: `integer-overflow`.

> **Why.** The names, the unsigned receivers and the overflow are Rust's.

## Midpoint

`midpoint` returns the average of two integers:

```text complete std/num/midpoint/num-midpoint.hd
fn middle(low: usize, high: usize) -> usize:
    low.midpoint(high)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.midpoint] `midpoint` | `fn midpoint(self, other: N) -> N` | the average of `self` and `other`, rounded toward zero |

1. r[std-num.midpoint.widths] `midpoint` exists on every integer type.
2. r[std-num.midpoint.no-panic] It never overflows or panics, so the midpoint of the minimum and the maximum of `i32` is `0`.
3. r[std-num.midpoint.rounding] So `(-7).midpoint(0)` is `-3`, and the `u8` midpoint of `0` and `255` is `127`.

> **Why.** The name and the rounding are Rust's. A binary search's
> `(low + high) / 2` overflows near the top of the range, and this does not.

## Integer Minimum, Maximum And Clamp

`min`, `max` and `clamp` keep an integer on one side of a bound, or between
two:

```text complete std/num/integer-minimum-maximum-and-clamp/num-integer-bounds.hd
fn window(at: usize, size: usize) -> usize:
    (at + 16).min(size)

fn percent(value: i32) -> i32:
    value.clamp(0, 100)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.integer.min] `min` | `fn min(self, other: N) -> N` | the lesser of `self` and `other` |
| r[std-num.integer.max] `max` | `fn max(self, other: N) -> N` | the greater of `self` and `other` |
| r[std-num.integer.clamp] `clamp` | `fn clamp(self, low: N, high: N) -> N` | `self`, or `low` when it is below `low`, or `high` when it is above `high` |

1. r[std-num.integer.bounds.widths] `min`, `max` and `clamp` are methods of every integer type, signed or unsigned.
2. r[std-num.integer.clamp.order] `clamp` panics when `low` is greater than `high`. Panic: `explicit-panic`.

> **Why.** The names and the panic are those of Rust's `Ord`. The floats have
> `min` and `max` as methods too, and [`std.cmp`](cmp.md) keeps its functions
> for every other ordered type.

## Boolean To Integer

`to_int` counts a condition:

```text complete std/num/boolean-to-integer/bool-to-int.hd
fn digits(n: u32, negative: bool) -> u32:
    n + negative.to_int()
```

1. r[std-num.bool.to-int] `bool` has the method `fn to_int[N < Integer](self) -> N`. It returns `1` for `true` and `0` for `false`.
2. r[std-num.bool.to-int.target] The expected type chooses `N`, as does a type argument: `flag.to_int::[u8]()`.

> **Why.** A `bool` [never converts implicitly](../lang/04-type-system.md#r-types.num.no-implicit),
> so that a count is not a condition by accident. Rust writes
> `usize::from(flag)`, and Python `int(flag)`.

## Float Rounding

`trunc`, `floor`, `ceil`, `round`, and `round_ties_even` turn a float into
a whole-valued float of the same type. `abs` returns its magnitude, and
`copysign` replaces only its sign:

```text complete std/num/float-rounding/num-float-round.hd|std/num/float-rounding/num-float-intrinsics.hd
fn sale_price(price: f64) -> f64:
    price.round()

fn whole_boxes(items: f64, per_box: f64) -> f64:
    (items / per_box).ceil()

fn bank_round(value: f64) -> f64:
    value.round_ties_even()

fn signed_magnitude(magnitude: f64, sign: f64) -> f64:
    magnitude.copysign(sign)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.float-abs] `abs` | `fn abs(self) -> F` | the magnitude of `self` |
| r[std-num.float-round.trunc] `trunc` | `fn trunc(self) -> F` | the whole part, toward zero |
| r[std-num.float-round.floor] `floor` | `fn floor(self) -> F` | the largest whole value not above `self` |
| r[std-num.float-round.ceil] `ceil` | `fn ceil(self) -> F` | the smallest whole value not below `self` |
| r[std-num.float-round.round] `round` | `fn round(self) -> F` | the nearest whole value, a tie going away from zero |
| r[std-num.float-round.ties-even] `round_ties_even` | `fn round_ties_even(self) -> F` | the nearest whole value, a tie going to the even whole value |
| r[std-num.float-copysign] `copysign` | `fn copysign(self, sign: F) -> F` | the magnitude of `self` with the sign of `sign` |

In this section, `F` is `f32` or `f64`.

1. r[std-num.float-round.widths] The five methods exist on `f32` and on `f64`, and return the receiver's type.
2. r[std-num.float-round.exact] Each result is exact: the value an infinitely precise computation gives, with no rounding error. So `0.49999999999999994.round()` is `0.0`, and `2.5.round()` is `3.0`.
3. r[std-num.float-round.unchanged] `trunc`, `floor`, `ceil`, and `round` return a NaN, an infinity, and a finite value of magnitude at least 2 to the power 52 unchanged. For `f32` the power is 23. Those values are already whole, and a NaN stays a NaN.
4. r[std-num.float-round.zero-sign] A zero result takes the sign of the value that produced it, and a zero input is returned as is. So `(-0.4).round()`, `(-0.5).ceil()`, `(-0.2).trunc()`, and `(-0.0).floor()` are `-0.0`, and `0.4.round()` is `0.0`.
5. r[std-num.float-round.tie] `round` sends a tie to the whole value of larger magnitude, as Rust's `f64::round` does. So `(-2.5).round()` is `-3.0` and `(-0.5).round()` is `-1.0`.
6. r[std-num.float-abs.value] `abs` returns `-x` for a negative `x`, `0.0` for either zero, and `x` otherwise. So `(-0.0).abs()` is `0.0`, a NaN stays a NaN, and the infinities give positive infinity.
7. r[std-num.float-round.no-panic] None of the five methods panics.
8. r[std-num.float-round.extra-widths] `round_ties_even` and `copysign` exist on `f32` and on `f64`, and return the receiver's type. Their `sign` argument has that same type.
9. r[std-num.float-round.intrinsic] `abs`, `trunc`, `floor`, `ceil`, `round_ties_even`, and `copysign` are [intrinsic methods](../lang/09-traits.md#intrinsic-methods): each signature is a plain declaration, and the compiler supplies its body. `round` remains an ordinary standard-library method with ties away from zero.
10. r[std-num.float-round.ties-even.value] `round_ties_even` returns the nearest whole value. An exact tie goes to the whole value whose least significant integer bit is zero. So `2.5.round_ties_even()` is `2.0`, `3.5.round_ties_even()` is `4.0`, and `(-0.5).round_ties_even()` is `-0.0`. It returns a NaN, an infinity, a zero, and an already-whole finite value unchanged.
11. r[std-num.float-copysign.value] `self.copysign(sign)` returns a value whose sign bit is the sign bit of `sign` and whose remaining bits are the remaining bits of `self`. This applies to finite values, zeros, infinities, and NaNs, so `3.0.copysign(-0.0)` is `-3.0` and `(-0.0).copysign(1.0)` is `0.0`.
12. r[std-num.float-round.extra-no-panic] `round_ties_even` and `copysign` never panic.

| Call | Result |
| --- | --- |
| `2.7.floor()`, `(-2.1).floor()` | `2.0`, `-3.0` |
| `2.1.ceil()`, `(-2.7).ceil()` | `3.0`, `-2.0` |
| `7.9.trunc()`, `(-7.9).trunc()` | `7.0`, `-7.0` |
| `2.4.round()`, `2.5.round()`, `3.5.round()` | `2.0`, `3.0`, `4.0` |
| `(-2.5).round()` | `-3.0` |
| `2.5.round_ties_even()`, `3.5.round_ties_even()` | `2.0`, `4.0` |
| `3.0.copysign(-0.0)`, `(-3.0).copysign(0.0)` | `-3.0`, `3.0` |
| `(-0.0).abs()` | `0.0` |

> **Why.** The names and edge cases follow Rust. WebAssembly has one
> instruction for each intrinsic operation, including nearest with ties to
> even and copying a sign bit. `round` deliberately keeps its different,
> ties-away-from-zero behavior in ordinary standard-library code.

## Square Root

`sqrt` returns the square root of a float, in the float's own type:

```text complete std/num/square-root/num-float-sqrt.hd
fn distance(dx: f64, dy: f64) -> f64:
    (dx * dx + dy * dy).sqrt()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.float-sqrt] `sqrt` | `fn sqrt(self) -> F` | the square root of `self` |

In this section, `F` is `f32` or `f64`.

1. r[std-num.float-sqrt.widths] `sqrt` exists on `f32` and on `f64`, and returns the receiver's type. It is an [intrinsic method](../lang/09-traits.md#intrinsic-methods): its signature is a plain declaration, and the compiler supplies its body.
2. r[std-num.float-sqrt.rounded] The result is the square root of `self` correctly rounded to `F`, as IEEE 754 `squareRoot` rounds to nearest. So `4.0.sqrt()` is exactly `2.0`, and `2.0.sqrt()` is the `f64` nearest the square root of 2.
3. r[std-num.float-sqrt.zero] `sqrt` returns a zero as is, so `(-0.0).sqrt()` is `-0.0` and `0.0.sqrt()` is `0.0`.
4. r[std-num.float-sqrt.special] Positive infinity gives positive infinity, and a NaN gives a NaN.
5. r[std-num.float-sqrt.negative] A value below zero, negative infinity included, gives a NaN. So `(-1.0).sqrt()` is a NaN.
6. r[std-num.float-sqrt.no-panic] `sqrt` never panics.

| Call | Result |
| --- | --- |
| `4.0.sqrt()`, `2.25.sqrt()` | `2.0`, `1.5` |
| `2.0.sqrt()` | `1.4142135623730951` |
| `(-0.0).sqrt()` | `-0.0` |
| `(-1.0).sqrt()` | a NaN |

> **Why.** The method follows Rust's `f64::sqrt`, including its edge cases.
> A single Wasm instruction (`f64.sqrt` or `f32.sqrt`) computes the correctly rounded root.
> An hd implementation using `+`, `*` and `/` would be slower and could round the last bit incorrectly.

## Floating-Point Minimum And Maximum

The float methods `min` and `max` select an input, ignoring one NaN as Rust's float methods do.

```text complete std/num/floating-point-minimum-and-maximum/float-minmax.hd
fn bounded_score(score: f64) -> f64:
    score.max(0.0).min(1.0)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-num.float-min.value] `min` | `fn min(self, other: F) -> F` | The smaller numeric input |
| r[std-num.float-max.value] `max` | `fn max(self, other: F) -> F` | The larger numeric input |

In this section, `F` is `f32` or `f64`.

1. r[std-num.float-minmax.width] Both methods are inherent on each float type, need no import, and return the receiver's type.
2. r[std-num.float-minmax.nan] If exactly one input is NaN, the result is the other input, unchanged.
3. r[std-num.float-minmax.both-nan] If both inputs are NaN, the result is NaN.
4. r[std-num.float-minmax.equal] If the inputs compare equal, either input may be returned, including when their zero signs differ.
5. r[std-num.float-minmax.infinite] Infinities participate in the ordinary numeric order.
6. r[std-num.float-minmax.cost] Each call takes constant time, allocates nothing, and never panics.

> **Why.** Rust's `f32::min`, `f64::min`, `f32::max`, and `f64::max` ignore a single NaN and permit either equal input.
> They do not require the total-order `Ord` trait; `std.cmp.min` and `std.cmp.max` retain their total-order contracts.

## Float Math

Both floating-point widths provide the usual mathematical methods. Angles
are in radians, with Rust's names and argument order:

```text complete std/num/float-math/associated-constants.hd|std/num/float-math/full-range-trig.hd|std/num/float-math/exp-ln-power.hd
fn wave(turns: f64) -> f64:
    (turns * 2.0 * f64::pi()).sin()

fn growth(time: f64) -> f64:
    time.exp() / f64::e()

fn distance(dx: f64, dy: f64) -> f64:
    dx.hypot(dy)
```

Here `F` is either `f32` or `f64`:

| Method | Signature | Result |
| --- | --- | --- |
| `sin` | `fn sin(self) -> F` | sine |
| `cos` | `fn cos(self) -> F` | cosine |
| `tan` | `fn tan(self) -> F` | tangent |
| `asin` | `fn asin(self) -> F` | arcsine in `[-π/2, π/2]` |
| `acos` | `fn acos(self) -> F` | arccosine in `[0, π]` |
| `atan` | `fn atan(self) -> F` | arctangent in `[-π/2, π/2]` |
| `atan2` | `fn atan2(self, x: F) -> F` | four-quadrant angle of `(x, self)` |
| `exp` | `fn exp(self) -> F` | natural exponential |
| `ln` | `fn ln(self) -> F` | natural logarithm |
| `log2` | `fn log2(self) -> F` | base-two logarithm |
| `log10` | `fn log10(self) -> F` | base-ten logarithm |
| `sinh` | `fn sinh(self) -> F` | hyperbolic sine |
| `cosh` | `fn cosh(self) -> F` | hyperbolic cosine |
| `tanh` | `fn tanh(self) -> F` | hyperbolic tangent |
| `asinh` | `fn asinh(self) -> F` | inverse hyperbolic sine |
| `acosh` | `fn acosh(self) -> F` | inverse hyperbolic cosine |
| `atanh` | `fn atanh(self) -> F` | inverse hyperbolic tangent |
| `exp2` | `fn exp2(self) -> F` | two raised to the value |
| `exp_m1` | `fn exp_m1(self) -> F` | `exp(self) - 1`, accurate near zero |
| `ln_1p` | `fn ln_1p(self) -> F` | `ln(1 + self)`, accurate near zero |
| `cbrt` | `fn cbrt(self) -> F` | cube root |
| `hypot` | `fn hypot(self, other: F) -> F` | `sqrt(self² + other²)` without intermediate overflow |
| `mul_add` | `fn mul_add(self, a: F, b: F) -> F` | `self * a + b` with one rounding |
| `powf` | `fn powf(self, exponent: F) -> F` | floating-point power |
| `powi` | `fn powi(self, exponent: i32) -> F` | integer power |
| `signum` | `fn signum(self) -> F` | the sign as `-1.0`, `1.0`, or NaN |
| `fract` | `fn fract(self) -> F` | the fractional part, `self - self.trunc()` |
| `recip` | `fn recip(self) -> F` | the reciprocal, `1.0 / self` |
| `log` | `fn log(self, base: F) -> F` | logarithm in `base` |
| `to_degrees` | `fn to_degrees(self) -> F` | radians converted to degrees |
| `to_radians` | `fn to_radians(self) -> F` | degrees converted to radians |
| `div_euclid` | `fn div_euclid(self, other: F) -> F` | the Euclidean quotient |
| `rem_euclid` | `fn rem_euclid(self, other: F) -> F` | the Euclidean remainder |

1. r[std-num.float-math.widths] Every table method is inherent on both `f32` and `f64`, needs no import, and returns the receiver's width.
2. r[std-num.float-math.sin] `sin` returns the sine of its input, preserving either signed zero and returning NaN for either infinity or NaN.
3. r[std-num.float-math.cos] `cos` returns the cosine of its input, mapping either zero to `1.0` and either infinity or NaN to NaN.
4. r[std-num.float-math.tan] `tan` returns the tangent of its input, preserving either signed zero and returning NaN for either infinity or NaN.
5. r[std-num.float-math.asin] `asin` returns the table's principal arcsine, preserves either zero, and returns NaN outside `[-1.0, 1.0]` or for NaN.
6. r[std-num.float-math.acos] `acos` returns the table's principal arccosine, maps `1.0` to positive zero, and returns NaN outside `[-1.0, 1.0]` or for NaN.
7. r[std-num.float-math.atan] `atan` returns the principal arctangent, preserving either zero and mapping either infinity to `π/2` with that infinity's sign.
8. r[std-num.float-math.atan2] `y.atan2(x)` returns the angle of `(x, y)` in `[-π, π]`, using the following signed-axis and infinity table.
9. r[std-num.float-math.exp] `exp` returns the natural exponential, mapping either zero to `1.0`, positive infinity to itself, and negative infinity to positive zero.
10. r[std-num.float-math.ln] `ln` returns the natural logarithm of its input.
11. r[std-num.float-math.log2] `log2` returns the base-two logarithm of its input.
12. r[std-num.float-math.log10] `log10` returns the base-ten logarithm of its input.
13. r[std-num.float-math.log-special] Each logarithm maps either zero to negative infinity, positive infinity to itself, and negative inputs to NaN.
14. r[std-num.float-math.powf-musl] At `f64`, `x.powf(y)` equals floating [`x ** y`](../lang/05-expressions.md#r-expr.power.float.special), with its special cases; at `f32` it is musl's `powf`.
15. r[std-num.float-math.powi] `x.powi(n)` raises `x` to integer `n`, using the reciprocal for negative `n` and returning `1.0` for zero `n`.
16. r[std-num.float-math.powi-special] For nonzero `n`, `powi` gives NaN for NaN and applies the exponent's sign and parity to zero and infinity.
17. r[std-num.float-math.signum] `signum` returns `1.0` for positive values, positive zero, or positive infinity, and `-1.0` for their negative counterparts.
18. r[std-num.float-math.nan-input] Except the power identities and `hypot` with an infinite argument, each method in the table returns NaN when any argument is NaN.
19. r[std-num.float-math.powi-precision] The last bits of a finite `powi` result are implementation-dependent, as with Rust's `powi`.
20. r[std-num.float-math.no-panic] None of these methods panics for any floating-point input or `i32` exponent.
21. r[std-num.float-math.constant.pi] The associated functions `f32::pi() -> f32` and `f64::pi() -> f64` return π rounded to the named width.
22. r[std-num.float-math.constant.e] The associated functions `f32::e() -> f32` and `f64::e() -> f64` return Euler's number rounded to the named width.
23. r[std-num.float-math.powf-even-unit] For a finite even integer exponent, `(-1.0).powf(exponent)` returns `1.0`, including exponent magnitudes at least 2^53.
24. r[std-num.float-math.sinh] `sinh` returns the hyperbolic sine, preserving either zero and either infinity.
25. r[std-num.float-math.cosh] `cosh` returns the hyperbolic cosine, mapping either zero to `1.0` and either infinity to positive infinity.
26. r[std-num.float-math.tanh] `tanh` returns the hyperbolic tangent, preserving either zero and mapping either infinity to `1.0` with its sign.
27. r[std-num.float-math.asinh] `asinh` returns the inverse hyperbolic sine, preserving either zero and either infinity.
28. r[std-num.float-math.acosh] `acosh` returns the inverse hyperbolic cosine, mapping `1.0` to positive zero, and returns NaN below `1.0`.
29. r[std-num.float-math.atanh] `atanh` returns the inverse hyperbolic tangent, preserving either zero, and maps `1.0` and `-1.0` to infinities of their sign.
30. r[std-num.float-math.atanh-domain] `atanh` returns NaN outside `[-1.0, 1.0]`.
31. r[std-num.float-math.exp2] `exp2` returns two raised to its input, mapping either zero to `1.0` and negative infinity to positive zero.
32. r[std-num.float-math.exp-m1] `exp_m1` returns `exp(x) - 1` without cancellation near zero, preserving either zero and mapping negative infinity to `-1.0`.
33. r[std-num.float-math.ln-1p] `ln_1p` returns `ln(1 + x)` without cancellation near zero, preserving either zero and mapping `-1.0` to negative infinity.
34. r[std-num.float-math.ln-1p-domain] `ln_1p` returns NaN below `-1.0`.
35. r[std-num.float-math.cbrt] `cbrt` returns the real cube root, so a negative input gives a negative result, preserving either zero and either infinity.
36. r[std-num.float-math.hypot] `x.hypot(y)` returns `sqrt(x * x + y * y)`, with no overflow or underflow in an intermediate result.
37. r[std-num.float-math.hypot-infinity] `hypot` returns positive infinity when either argument is an infinity, even when the other is NaN.
38. r[std-num.float-math.mul-add] `x.mul_add(a, b)` returns `x * a + b` rounded once, as IEEE 754 `fusedMultiplyAdd`.
39. r[std-num.float-math.musl] Each method below returns musl libm 1.2.5's result for its function and width, bit for bit, except a NaN result's sign and payload.
40. r[std-num.float-math.fract] `fract` returns `self - self.trunc()`, which keeps the sign of `self`, so `(-3.75).fract()` is `-0.75`. An infinity gives NaN.
41. r[std-num.float-math.recip] `recip` returns `1.0 / self`, rounded once, so either zero gives an infinity of its sign.
42. r[std-num.float-math.log] `x.log(base)` returns `x.ln() / base.ln()`, each step rounded, so its last bit may differ from `log2` or `log10` of the same value.
43. r[std-num.float-math.to-degrees] `to_degrees` returns `self` times 180/π rounded to the receiver's width, with one rounding of the product.
44. r[std-num.float-math.to-radians] `to_radians` returns `self` times π/180 rounded to the receiver's width, with one rounding of the product.
45. r[std-num.float-math.div-euclid] `x.div_euclid(y)` is `(x / y).trunc()`. When `x % y` is negative, it is one less for a positive `y` and one more for a negative `y`.
46. r[std-num.float-math.rem-euclid] `x.rem_euclid(y)` is `x % y`, plus the magnitude of `y` when that remainder is negative. Rounding can make the result equal to that magnitude.

| Method | `f64` function | `f32` function |
| --- | --- | --- |
| `sin`, `cos`, `tan` | `sin`, `cos`, `tan` | `sinf`, `cosf`, `tanf` |
| `asin`, `acos`, `atan`, `atan2` | `asin`, `acos`, `atan`, `atan2` | `asinf`, `acosf`, `atanf`, `atan2f` |
| `sinh`, `cosh`, `tanh` | `sinh`, `cosh`, `tanh` | `sinhf`, `coshf`, `tanhf` |
| `asinh`, `acosh`, `atanh` | `asinh`, `acosh`, `atanh` | `asinhf`, `acoshf`, `atanhf` |
| `exp`, `exp2`, `exp_m1` | `exp`, `exp2`, `expm1` | `expf`, `exp2f`, `expm1f` |
| `ln`, `log2`, `log10`, `ln_1p` | `log`, `log2`, `log10`, `log1p` | `logf`, `log2f`, `log10f`, `log1pf` |
| `cbrt`, `hypot`, `mul_add`, `powf` | `cbrt`, `hypot`, `fma`, `pow` | `cbrtf`, `hypotf`, `fmaf`, `powf` |

The signs below are the sign of `y`, including the sign of zero:

| `x` | `y` | `y.atan2(x)` |
| --- | --- | --- |
| nonnegative, including positive zero | either zero | that signed zero |
| negative, including negative zero | either zero | `π` with that zero's sign |
| either zero | nonzero | `π/2` with `y`'s sign |
| positive infinity | finite | zero with `y`'s sign |
| negative infinity | finite | `π` with `y`'s sign |
| finite | either infinity | `π/2` with `y`'s sign |
| positive infinity | either infinity | `π/4` with `y`'s sign |
| negative infinity | either infinity | `3π/4` with `y`'s sign |

> **Note.** [`abs`](#r-std-num.float-abs) already provides floating-point
> absolute values at both widths. [`powf`](#r-std-num.float-math.powf-musl)
> retains the language's floating-power accuracy guarantee.
> For π/2, musl's `atanf` and `acosf` give `0x3fc90fda`, one ulp below the nearest `f32`.
> Its `atan2f` with `x` equal to `1.0` gives `atanf(y)`.

> **Why.** These are Rust's names, domains, signed-zero conventions, and
> argument order. Rust leaves the last bits of its
> [float methods](https://doc.rust-lang.org/std/primitive.f64.html) to the
> platform's libm, so a program prints different digits on different
> systems. These methods return musl's, the libm of Rust's and C's musl
> targets. musl's `exp`, `exp2`, `log`, `log2` and `pow` are also glibc's
> since 2.28. Constant functions use ordinary module paths without adding
> associated constants.

## Fallible Integer Conversions

`TryFrom` provides checked narrowing and changes of signedness without
panicking on an out-of-range value.

```hd complete
use std.convert.TryFrom

fn too_large() -> bool:
    u8::try_from(256i32).is_err()
```

1. r[std-num.try-from.all-pairs] Every pair among `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `usize`, and `u64` implements `std.convert.TryFrom[Source]` for its destination type.
2. r[std-num.try-from.exact] If the source value is within the destination type's range, `try_from` returns `.Ok` with the same integer value.
3. r[std-num.try-from.range] Otherwise, `try_from` returns `.Err(TryFromIntError {})`, without wrapping or panicking for the range failure.
4. r[std-num.try-from.profiles] These range checks apply in every build profile, including release.
5. r[std-num.try-from.error] `std.num.TryFromIntError` is an empty struct implementing `Copy`, `Eq`, `Debug`, `Display`, and `Error`, with no source error.
6. r[std-num.try-from.message] Its `Display` text is `out of range integral type conversion attempted`.
7. r[std-num.try-from.usize] Conversions involving `usize` use its target-dependent range, as [`std-num.u64.checked`](#r-std-num.u64.checked) does.
8. r[std-num.try-from.panicking] `Integer.to_u64` and `Integer.from_u64` retain their panicking behavior specified in [Conversion To And From u64](#conversion-to-and-from-u64).

> **Why.** An integer that does not fit is a normal fallible-conversion
> result. The panicking methods remain useful where failure breaks a
> program's assumption.
