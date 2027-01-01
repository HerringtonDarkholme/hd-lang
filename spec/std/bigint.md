# BigInt

Status: standard library specification draft.

This chapter defines `std.bigint`: `BigInt`, a whole number of any size.
It is implemented in ordinary hd over the integer types.

## BigInt Values

A `BigInt` works like a built-in integer, but it never overflows:

```hd complete std/bigint/values/numbers-past-the-built-in-integers.hd
use std.bigint.{BigInt, n}

fn factorial(of: u32) -> BigInt:
    (1..=of).into_iter().map(fn(k): BigInt::from(k)).product()

fn grains() -> BigInt:
    2n.pow(64) - 1
```

1. r[std-bigint.type] `std.bigint` declares `pub struct BigInt`, whose fields are private. Its values are all whole numbers that memory can hold.
2. r[std-bigint.copy] `BigInt` is `Copy`. A copy takes the same time for every size.
3. r[std-bigint.small] A number in the range of `i64` allocates no memory of its own.
4. r[std-bigint.from] `BigInt::from(value)` gives the number that `value` holds, for every built-in integer type. `BigInt` also implements `From[N]` for each of them.
5. r[std-bigint.suffix] `n` is a numeric suffix function, so `12n` is a `BigInt` once `std.bigint.n` is imported.
6. r[std-bigint.default] `BigInt` implements `Default`, which gives zero.
7. r[std-bigint.eq-ord-hash] `BigInt` implements `Eq`, `Ord` and `Hash` by the number it holds, so it may be a map key.
8. r[std-bigint.not-num] `BigInt` does not implement `Num`, by [`trait.num.not-newtypes`](../lang/09-traits.md#r-trait.num.not-newtypes).

| Rule | Method | Result |
| --- | --- | --- |
| r[std-bigint.is-negative] `is_negative` | `fn is_negative(&self) -> bool` | whether the number is below zero |
| r[std-bigint.is-zero] `is_zero` | `fn is_zero(&self) -> bool` | whether the number is zero |
| r[std-bigint.signum] `signum` | `fn signum(self) -> i32` | `-1`, `0` or `1`, by the sign |
| r[std-bigint.abs] `abs` | `fn abs(self) -> BigInt` | the distance from zero |
| r[std-bigint.to-i64] `to_i64` | `fn to_i64(self) -> i64?` | the number, or `.None` outside the range of `i64` |
| r[std-bigint.to-u64] `to_u64` | `fn to_u64(self) -> u64?` | the number, or `.None` outside the range of `u64` |

> **Why.** A value that copies lets arithmetic read as it does for `i64`, with no `&` or `.clone()`.
> The digits are shared, so a copy of a long number costs no more than that of a short one.
> GHC's `Integer` and OCaml's Zarith keep small numbers without memory in the same way.

## BigInt Arithmetic

```hd complete std/bigint/arithmetic/the-rules-of-a-ring.hd
use std.bigint.BigInt

fn square_of_sum(a: BigInt, b: BigInt) -> BigInt:
    (a + b) * (a + b)

fn twice_plus_one(a: BigInt) -> BigInt:
    a * 2 + 1
```

1. r[std-bigint.ops] `+`, `-`, `*`, `/`, `%` and the unary `-` take and give `BigInt`, and their results are exact.
2. r[std-bigint.ops.i64] The right operand of `+`, `-`, `*`, `/` and `%` may also be an `i64`.
3. r[std-bigint.sum] `BigInt` implements `Sum` and `Product`. The sum of no numbers is zero, and their product is one.
4. r[std-bigint.cost] Multiplication, division and the conversions from and to text take less time than the square of the length, for long numbers.

## BigInt Division

`/` and `%` divide as the built-in integers do, and the other methods match
[Euclidean Division](num.md#euclidean-division):

```hd complete std/bigint/arithmetic/division-of-either-sign.hd
use std.bigint.BigInt

fn even(value: BigInt) -> bool:
    (value % 2).is_zero()

fn last_digit(value: BigInt, base: BigInt) -> (BigInt, BigInt):
    (value.div_euclid(base), value.rem_euclid(base))
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-bigint.div-rem] `div_rem` | `fn div_rem(self, other: BigInt) -> (BigInt, BigInt)` | `(self / other, self % other)`, from one division |
| r[std-bigint.div-euclid] `div_euclid` | `fn div_euclid(self, other: BigInt) -> BigInt` | the quotient whose remainder is not negative |
| r[std-bigint.rem-euclid] `rem_euclid` | `fn rem_euclid(self, other: BigInt) -> BigInt` | that remainder, at least 0 and below `other.abs()` |

1. r[std-bigint.div.truncate] `/` rounds toward zero, and `%` gives a remainder with the sign of the left operand or zero.
2. r[std-bigint.div.zero] A zero divisor panics in `/`, `%` and each of these methods. Panic: `integer-division-by-zero`.

## Powers And Divisors

```hd complete std/bigint/powers/powers-roots-and-divisors.hd
use std.bigint.BigInt

fn encrypt(message: BigInt, exponent: BigInt, modulus: BigInt) -> BigInt:
    message.pow_mod(exponent, modulus)

fn lowest_terms(top: BigInt, bottom: BigInt) -> (BigInt, BigInt):
    common := top.gcd(bottom)
    (top / common, bottom / common)
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-bigint.pow] `pow` | `fn pow(self, exponent: u32) -> BigInt` | `self` to the power of `exponent`; the power of 0 is 1 |
| r[std-bigint.pow-mod] `pow_mod` | `fn pow_mod(self, exponent: BigInt, modulus: BigInt) -> BigInt` | `rem_euclid` of that power by `modulus`, without computing the whole power |
| r[std-bigint.gcd] `gcd` | `fn gcd(self, other: BigInt) -> BigInt` | the greatest common divisor, never negative; that of zero and `x` is `x.abs()` |
| r[std-bigint.lcm] `lcm` | `fn lcm(self, other: BigInt) -> BigInt` | the least common multiple, never negative; zero if either number is zero |
| r[std-bigint.isqrt] `isqrt` | `fn isqrt(self) -> BigInt` | the square root, rounded down |

1. r[std-bigint.pow-mod.negative] A negative `exponent` panics. Panic: `explicit-panic`.
2. r[std-bigint.pow-mod.zero] A zero `modulus` panics. Panic: `integer-division-by-zero`.
3. r[std-bigint.isqrt.negative] `isqrt` of a negative number panics. Panic: `explicit-panic`.
4. r[std-bigint.pow-mod.time] The time of `pow_mod` depends on its arguments, so it must not handle secrets.

## BigInt Bits

```hd complete std/bigint/bits/bits-of-either-sign.hd
use std.bigint.BigInt

fn low_byte(value: BigInt) -> BigInt:
    value & BigInt::from(255)

fn halved(value: BigInt) -> BigInt:
    value >> 1
```

1. r[std-bigint.bits] `&`, `|`, `^` and `~` see a number in two's complement, with endless copies of the sign bit above it. So `~x` is `-x - 1`.
2. r[std-bigint.shl] `x << count` takes a `u32` and gives `x` times 2 to the power of `count`.
3. r[std-bigint.shr] `x >> count` takes a `u32` and gives `x` divided by 2 to the power of `count`, rounded down.
4. r[std-bigint.bit-length] `fn bit_length(&self) -> usize` gives the number of bits of `self.abs()`, which is 0 for zero.

## BigInt Text

```hd complete std/bigint/text/text-in-every-radix.hd
use std.bigint.BigInt
use std.num.ParseNumberError

fn hex(value: BigInt) -> string:
    value.to_radix(16)

fn read(text: string) -> Result[BigInt, ParseNumberError]:
    text.parse::[BigInt]()
```

1. r[std-bigint.display] The `Display` and `Debug` text of a number is its decimal digits, after `-` if it is negative.
2. r[std-bigint.parse] `BigInt` implements `Parse` with the error `ParseNumberError`. It reads what [Integer Parsing](num.md#integer-parsing) reads for a signed type, and `OutOfRange` never occurs.
3. r[std-bigint.to-radix] `fn to_radix(self, radix: u32) -> string` writes the number by the rules of [Radix Text](num.md#radix-text).
4. r[std-bigint.parse-radix] `BigInt::parse_radix(text: string, radix: u32) -> Result[BigInt, ParseNumberError]` reads that text, by the same rules.
5. r[std-bigint.radix.range] A `radix` below 2 or above 36 panics in both methods. Panic: `explicit-panic`.

## BigInt And Floats

```hd complete std/bigint/floats/nearest-floats.hd
use std.bigint.BigInt

fn share(part: BigInt, whole: BigInt) -> f64:
    part.to_f64() / whole.to_f64()
```

1. r[std-bigint.to-f64] `fn to_f64(self) -> f64` gives the nearest `f64`, and of two equally near ones the one with an even significand.
2. r[std-bigint.to-f64.range] A number beyond the range of `f64` gives an infinity of its sign.
3. r[std-bigint.from-f64] `BigInt::from_f64(value: f64) -> BigInt?` gives `value` rounded toward zero, or `.None` for an infinity or NaN.
