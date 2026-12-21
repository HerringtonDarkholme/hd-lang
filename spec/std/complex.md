# Complex

Status: standard library specification draft.

This chapter defines complex numbers in `std.num`. They are implemented
in ordinary hd over `std.num.Float`.

## Complex Values

A complex value has a real component and an imaginary component:

```hd complete std/complex/imaginary-suffix/complex-suffix-fixed-f64.hd|std/complex/arithmetic/complex-operators-both-widths.hd
use std.num.{Complex, i}

fn quarter_turn(value: Complex[f64]) -> Complex[f64]:
    value * 1i
```

1. r[std-complex.type] `std.num` declares `pub struct Complex[T < Float]` with public fields `real: T` and `imag: T`.
2. r[std-complex.widths] `Complex[f32]` and `Complex[f64]` keep both components at their stated width.
3. r[std-complex.derive] The derived `Debug` and `Eq` implementations operate componentwise, with the component float's IEEE equality, including NaN inequality.

## Methods

```hd complete
use std.num.Complex

fn magnitude() -> f64:
    Complex { real: 3.0, imag: 4.0 }.abs()  # 5.0
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-complex.conj] `conj` | `fn conj(self) -> Complex[T]` | `(real, -imag)` |
| r[std-complex.abs] `abs` | `fn abs(self) -> T` | `real.hypot(imag)` |
| r[std-complex.arg] `arg` | `fn arg(self) -> T` | `imag.atan2(real)`, in radians |
| r[std-complex.norm-sqr] `norm_sqr` | `fn norm_sqr(self) -> T` | `real * real + imag * imag` |
| r[std-complex.from-polar] `from_polar` | `fn from_polar(radius: T, angle: T) -> Complex[T]` | `(radius * angle.cos(), radius * angle.sin())` |

1. r[std-complex.methods.width] Each method computes in `T`, using that width's `Float` methods and arithmetic.

> **Note.** `abs` avoids intermediate squares through `hypot`;
> `norm_sqr` computes the squares directly and can overflow or underflow.

## Arithmetic

Let `(a, b)` denote the real and imaginary components of the left operand,
and `(c, d)` those of the right operand.

1. r[std-complex.add] Complex addition returns `(a + c, b + d)`.
2. r[std-complex.sub] Complex subtraction returns `(a - c, b - d)`.
3. r[std-complex.mul] Complex multiplication returns `(a * c - b * d, a * d + b * c)`.
4. r[std-complex.neg] Negation returns `(-a, -b)`.
5. r[std-complex.scalar] `Add`, `Sub`, `Mul`, and `Div` support matching `Complex[T]` and scalar `T` operands in either order, returning `Complex[T]`.
6. r[std-complex.scalar.concrete] Scalar-left operators have concrete `f32` and `f64` implementations, unavailable through a `T < Float` bound alone. Error: `type-mismatch`.
7. r[std-complex.scalar-add] Adding a scalar changes only the real component, in either operand order.
8. r[std-complex.scalar-sub] Subtracting a scalar changes only the real component, while subtracting a complex value from a scalar also negates the imaginary component.
9. r[std-complex.scalar-mul-div] Scalar multiplication and complex-by-scalar division multiply or divide each component directly.
10. r[std-complex.no-conversion] Arithmetic performs no implicit conversion between component widths or from an integer operand. Error: `type-mismatch`.

```text mixed std/complex/arithmetic/complex-integer-scalar.hd|std/complex/arithmetic/complex-scalar-width-mismatch.hd
use std.num.Complex

fn integer_operand(z: Complex[f64]) -> void:
    let _ = 1i32 + z  # error: type-mismatch

fn mismatched_width(z: Complex[f32]) -> void:
    let _ = z + 1.0f64  # error: type-mismatch
```

## Division

```hd complete
use std.num.{Complex, i}

fn undo_quarter_turn(value: Complex[f64]) -> Complex[f64]:
    value / 1i
```

1. r[std-complex.div.scaled] Complex and scalar-by-complex division use the following ratio form, with a scalar numerator represented as `(a, 0)`.

| Rule | Condition | Ratio `r` | Denominator `q` | Result |
| --- | --- | --- | --- | --- |
| r[std-complex.div.real-ratio] Ratio using c | `abs(c) >= abs(d)` | `d / c` | `c + d * r` | `((a + b * r) / q, (b - a * r) / q)` |
| r[std-complex.div.imag-ratio] Ratio using d | otherwise | `c / d` | `c * r + d` | `((a * r + b) / q, (b * r - a) / q)` |

2. r[std-complex.div.width] The ratio, denominator and result arithmetic use the component width `T`.
3. r[std-complex.div.no-panic] Division by zero, infinity or NaN follows floating-point arithmetic and never panics.
4. r[std-complex.div.recovery] Recovery applies only when both computed components are NaN.
5. r[std-complex.div.zero] Zero-divisor recovery gives `(s * a, s * b)` when at least one numerator component is non-NaN.
6. r[std-complex.div.zero-sign] Here `s` is infinity with `c`'s sign.
7. r[std-complex.div.infinite-numerator] An infinite numerator and finite divisor trigger numerator recovery.
8. r[std-complex.div.infinite-divisor] A finite numerator and infinite divisor trigger divisor recovery.
9. r[std-complex.div.normalization] In either infinite recovery, each infinite component becomes a signed one and each other component becomes a signed zero, preserving signs.

| Rule | Recovery | Normalized components | Result |
| --- | --- | --- | --- |
| r[std-complex.div.numerator-result] Infinite numerator | numerator | `x, y` | `(infinity * (x * c + y * d), infinity * (y * c - x * d))` |
| r[std-complex.div.divisor-result] Infinite divisor | divisor | `x, y` | `(0 * (a * x + b * y), 0 * (b * x - a * y))` |

10. r[std-complex.div.recovery-order] Recovery tests the zero divisor first, then the infinite numerator, then the infinite divisor, and otherwise preserves the computed components.

So `(1 + 2i) / (0 + 0i)` has infinite components, while
`(0 + 0i) / (0 + 0i)` has NaN components.
The ratio form makes `(1e200 + 1e200i) / (1e200 + 1e200i)` equal to
`(1, 0)` in `f64`, without squaring the large divisor components.

> **Why.** This is Smith's ratio algorithm, as used by CPython's
> `_Py_c_quot`, with the C/IEEE Annex G recovery for zero, infinity and
> NaN. It avoids the unnecessary overflow and underflow of a squared
> denominator; intermediate additions can still overflow near the limits
> of the component type.

## Imaginary Suffix

1. r[std-complex.suffix] The explicitly imported `std.num.i` is a numeric suffix function `i[N < Num](value: N) -> Complex[f64]` returning `(0.0, f64(value))`.
2. r[std-complex.suffix.fixed-width] Every imaginary suffix literal has type `Complex[f64]`, regardless of the expected result type.
3. r[std-complex.suffix.expected-width] Assigning an imaginary suffix literal to `Complex[f32]` is an error. Error: `type-mismatch`.
4. r[std-complex.suffix.explicit] The suffix is not in the prelude and must be imported to use a literal such as `2i`. Error: `unknown-name`.

```text mixed std/complex/imaginary-suffix/complex-suffix-does-not-infer-f32.hd
use std.num.{Complex, i}

fn mismatched_suffix() -> void:
    let z: Complex[f32] = 2i  # error: type-mismatch
```

> **Note.** `1 + 2i` is rejected because its integer operand cannot take
> a floating-point type; write `1.0 + 2i`. The suffix adds no literal
> inference rule or mixed integer operator.

See also: [Numeric Suffixes](../lang/05-expressions.md#literal-suffixes),
[Generic Float Methods](num.md#generic-float-methods).
