# Decimal

Status: proposal, 2026-12-21; domain: standard library; not accepted. Addresses [#840](https://github.com/HerringtonDarkholme/hd-lang/issues/840).

## Proposal

Add `std.decimal.Decimal`, a 16-byte base-10 number with a 96-bit coefficient and scale 0 through 28, written in plain hd.
Arithmetic is exact while the result fits, rounding is named, and JSON carries it as a string.
It needs no syntax, rule or compiler intrinsic, and a program that does not import it pays nothing.
The checked package has [every signature](decimal/src/decimal.hd) and [money code using each one](decimal/src/examples.hd).

```text
use std.decimal.Decimal

fn due(unit_price: Decimal, quantity: i64, tax_rate: Decimal) -> Decimal:
    subtotal := unit_price * Decimal::from(quantity)
    (subtotal + subtotal * tax_rate).round(2) # nearest-even; always 2 digits
```

## Open questions

1. Fixed 128-bit storage rather than arbitrary precision? **Recommendation: yes**; big decimals stay packages, while whole numbers of any size are [`std.bigint`](../../spec/std/bigint.md). The ceiling is 28 digits in all: at 18 decimals, as for an ERC-20 token amount, the largest value is about 79.2 billion units, while `new` and `to_units`, which use `i64`, stop at about 9.22 units.
2. JSON: write a string, as RFC 7493 advises for high-precision numbers; read a string or a JSON integer; reject a JSON fraction such as `12.5` with an error that says to send a string? **Recommendation: yes**. `from_json` and `@flatten` hold numbers as `i64`, `u64` or `f64`, so a fraction read there is already rounded. Exact fractions need `Json` numbers to keep their source text (appendix C).
3. Should `round(2)` always give two digits, padding as well as rounding? **Recommendation: yes**, since `${x:.2}` does not apply to a user type.
4. Should overflow panic in release builds too, where integer operators wrap? **Recommendation: yes**, as `std.time.Duration` constructors and C# `decimal` do.
5. Reuse the panic categories `integer-overflow` and `integer-division-by-zero`? **Recommendation: yes**, rather than add two.
6. Ship without a literal such as `dec"0.0825"`? **Recommendation: yes**; `Decimal::new(825, 4)` is exact and cannot fail at run time.
7. Accept a budget of 12 KiB of release Wasm for a program that uses it? **Recommendation: decide after phase 6** re-measures with Algorithm D and `allocate`; the prototype's largest program adds 7,356 bytes.
8. Keep C#'s fixed-point range (28 digits, scale 0 to 28) rather than IEEE 754 `decimal128` (34 digits, a floating exponent, NaN and infinities), which the TC39 Decimal draft builds on? **Recommendation: yes**. Both fit in 16 bytes. `decimal128` adds NaN, infinities and a floating exponent that money code does not need.
9. Add `allocate(ratios, scale)`, which splits a value into parts that sum exactly, as Fowler's Money pattern, Dinero.js and moneyphp do? **Recommendation: yes**, with the largest remainder method below, ties to the larger ratio, so only equal ratios' order matters.

## Problems it solves

| Program | Today | With `Decimal` |
| --- | --- | --- |
| add `0.1` and `0.2` | `f64` gives `0.30000000000000004` | `0.3` |
| tax 8.25% on 54.85 | integer cents need a hand-written half-even division | `(x * rate).round(2)` |
| one code path for JPY, USD and KWD | each integer amount needs its own unit | each value carries its scale |
| send `79228162514264337593.54` to JavaScript | a JSON number is rounded to binary64 | a JSON string arrives unchanged |

## How it works

### Public surface

| Item | For |
| --- | --- |
| `Decimal::new(c, scale)`, `Decimal::from(i64)`, `default()` | exact construction; `default()` is zero |
| `parse`, `Display`, `debug` | exact text |
| `+ - * / %`, unary `-` | panicking operators |
| `checked_add`, `checked_sub`, `checked_mul`, `checked_div`, `checked_rem` | untrusted input |
| `round(scale, mode)`, `divide(rhs, scale, mode)`, and `checked_round`, `checked_divide` | settlement |
| `allocate(ratios, scale)` | splitting without losing a unit |
| `to_units(scale)` | integer minor units for payment APIs |
| `scale()`, `abs()`, `normalize()` | validating, reconciling, display |
| `Eq`, `Ord`, `Hash`, `Sum` | comparing, keys, totals |
| `Serialize`, `Deserialize` | JSON and other formats |
| `RoundingMode`, `ParseDecimalError` | policy and parse failure |

### Value and range

The value is `coefficient / 10^scale`, held as `u64`, `u32`, a scale byte and a sign.
It is `Copy`, sits inline, and allocates nothing.
The largest magnitude is `79228162514264337593543950335`; the smallest step is `1e-28`.
There is no negative zero, NaN or infinity.
`1.0 == 1.00` and both hash alike, while each displays its own scale.
Mixed-type operators are left out, as between `i32` and `i64`: write `price * Decimal::from(quantity)`.

### Rounding and result scale

Each operation computes the exact result and rounds it **once**.

| Operation | Result scale |
| --- | --- |
| `a + b`, `a - b`, `a % b` | the larger scale |
| `a * b` | the sum of the scales |
| `a / b` | exact: the shortest, but not below `a.scale - b.scale`; inexact: as many digits as fit, at most 28 |
| `divide(b, s, mode)`, `round(s, mode)` | exactly `s` |

When a result does not fit, operators drop low digits, nearest-even, until it does.
So `max + 0.4` is `max`, and `1e-28 * 0.1` is zero.
They panic when the integer part does not fit, including when rounding carries into it: `max + 0.5` rounds up past `max` and panics.
`checked_*` return `.None` in exactly those cases, and drop low digits silently as the operators do; C# does the same, while Python records an `Inexact` flag.
`divide` and `round` panic when the value does not fit at the asked scale, or `s` is above 28.

So `1.00 / 1` is `1.00`, `1 / 2` is `0.5`, and `1 / 3` has 28 digits.
`a % b` is exact and takes the sign of `a`.

| `RoundingMode` | Picks | `-2.665` at 2 |
| --- | --- | --- |
| `NearestEven` (default) | nearest; a tie goes to the even digit | `-2.66` |
| `NearestAwayFromZero` | nearest; a tie goes away from zero | `-2.67` |
| `TowardZero` | drops the digits | `-2.66` |
| `TowardNegativeInfinity` | the floor | `-2.67` |
| `TowardPositiveInfinity` | the ceiling | `-2.66` |

### Allocation

`allocate(ratios, scale)` uses the largest remainder method.
Each part starts as its share rounded toward zero at `scale`.
The units left over, fewer than the number of nonzero ratios, go one each to the parts with the largest dropped remainder.
A tie goes to the larger ratio, then the earlier part, so swapping two different ratios never moves a unit: `0.05` split `[70, 30]` is `0.04`, `0.01`, and split `[30, 70]` is `0.01`, `0.04`.
A zero ratio gets zero, a negative value splits its magnitude and negates each part, and the parts always sum to the value.
Two checks panic in every profile, as overflow does: at least one ratio is positive, and the value is a whole number of units at `scale`, so `100.005` at 2 panics and the caller rounds first.
They are plain `panic` calls, not `require`, which `--release` compiles out.
moneyphp uses the same largest remainder method but breaks ties by the earliest key, so swapping two different ratios can move a unit there.

### Text and serde

`parse` accepts an optional sign, digits, and an optional `.` followed by digits.
It rejects spaces, separators, exponents, `.5`, `5.`, and non-ASCII digits.
It never rounds: a 29th fraction digit or a too-large coefficient is `OutOfRange`.
`Display` writes plain decimal text with the stored scale, never an exponent.

`Serialize` writes that text as a string.
`Deserialize` reads a string, with `parse`'s grammar, or a JSON integer in the `i64` or `u64` range.
A JSON fraction or exponent, such as `12.5` or `1e3`, is an error asking for a string: on the `from_json` and `@flatten` paths it already went through `f64`.
An integer past the `u64` range, such as `18446744073709551616`, reaches `Deserialize` as an `f64` and gets the same error.
A number past the `f64` range, such as `1e20000000`, is the reader's own `NumberOutOfRange`.
So no exponent is ever expanded, which also closes the slow-conversion attack that inputs like `1e20000000` make on `BigDecimal` readers (a reported denial of service in Apache Johnzon).
The impl declares `regular()`; without it a derived record holding it links the slow JSON walk (appendix A).

### Errors

`ParseDecimalError` is an `@error` enum: `Empty`, `Invalid(position)`, `OutOfRange`.
Operators panic on overflow and on a zero divisor, in every profile.
`checked_*` return `.None` instead, as the integer types do.

### Algorithm

The coefficient is three 32-bit limbs, and intermediates are 192 bits.
Addition and comparison scale one side by a power of ten; multiplication is nine limb products.
Division is Knuth's Algorithm D on 32-bit limbs, producing up to nine digits a step, as `rust_decimal` does.
Dropping digits divides by powers of ten and keeps a sticky bit, so there is one rounding.
`hash` strips trailing zeros first.
No step needs a 128-bit integer or a wide-multiply intrinsic.

## Cost

Measured with `hd` 0.0.12, `hd build --release --format wasm`, on a scratch prototype against the same program on `i64` cents (14,568 bytes).

| Component | Cost |
| --- | --- |
| program that does not import it | 0 bytes: the module with and without the file is byte-identical |
| invoice with `new`, `*`, `+`, `round`, display | +3,495 bytes (+1,452 gzip) |
| the same with `parse` | +4,310 bytes (+1,650 gzip) |
| the same, adding `divide`, `/`, `%`, `>` | +7,356 bytes (+2,972 gzip) |
| JSON record, against the same record with `i64` | +4,544 bytes (+2,088 gzip) |
| code removed | none |
| code added | one std module, about 550 lines and docs; no change to existing std |
| compile time | one more module, only when imported |
| runtime | 16 bytes a value, no heap; each operation is bounded by 57 dropped digits |
| parse and display | linear in the text; one string allocated by display |
| web compiler | about 4 KiB gzip of source before doc comments (cap 2 MB) |

The prototype divides by shift-and-subtract, which is small but slow: `1 / 3` takes about 5,600 steps.
The shipped Algorithm D will be somewhat larger, which the 12 KiB budget allows for.

Compiler gap: `"${total:.2}"` is `format-spec-type`, "a value other than a built-in number or string takes fill, align and width only".
This design does not change that.

## Appendix A: Stress test

The prototype ran the package's examples and the cases below.

| Real code | What happened | Answer |
| --- | --- | --- |
| invoice: 3 × 19.95, discount, 8.25% tax | 59.85, tax 4.53, due 59.38 | works |
| split 100 among three | shares 33.34, 33.33, 33.33 | `allocate`, after ten hand-written lines in the first draft |
| split 100.005 at cents | shares cannot keep half a cent | `allocate` requires whole units; round first |
| daily interest, 73.00 at 0.25% over 30 days | dividing the rate first gave `0.01`; the exact `0.015` rounds to `0.02` | multiply first, divide once with `divide` |
| `1.50 * 2.00` for display | `3.0000` | `normalize()` gives `3` |
| yen and dinar conversion | 3023 JPY, 6.139 KWD | the caller names each currency's digits |
| print `5` as `5.00` | `:.2` does not check; a reducing `round` would print `5` | `round` pads (question 3) |
| average cost `10 / 3` | 28 digits reach the screen | display after `round` or `divide` |
| gross margin `40 / 120 * 100` | `33.3%` after `round(1)` | works |
| sum a list | needs `impl Sum[Decimal]` | included |
| derived JSON record with a `Decimal` | about 12 KB more without `regular()`: the checking writer an unverified impl needs | declared; any hand-written `Serialize` without it pays this |

| Adversarial case | Result |
| --- | --- |
| `0.005`, `0.015`, `-0.005` to 2 digits, nearest-even | `0.00`, `0.02`, `0.00` (not `-0.00`) |
| `0.0050000001` | `0.01`: the sticky digits break the tie |
| `max + 0.4`; `max + 0.5`; `max + 1` | `max`; overflow (tie to even); overflow |
| `1e-28 * 0.1`, `1e-28 / 10` | silent zero, as in C# |
| `max * 1.0000000000000000000000000000` | `max` |
| `max / 0.1`, `checked` | `.None` |
| `max.round(2)` | panics: no room to pad |
| `1.0000000000000000000000000001` squared | `1.0000000000000000000000000002` |
| keys `1.5` and `1.50` | one map entry |
| `""`, `-`, `.5`, `5.`, `+.5`, ` 5`, `1_000`, `1,5`, `1e3` | errors with a byte position |
| `007`, `-0` | `7`, `0` |
| 29 fraction digits, even all zeros | `OutOfRange` |
| JSON `12.5`, `1e-3`, `1e300`, `18446744073709551616` | an error asking for a string |
| JSON `1e400`, `1e20000000` | the reader's `NumberOutOfRange`; nothing is expanded |

What broke: fixed-digit formatting, silent loss at the limits, the `regular()` size cost, exact JSON fractions (question 2), and a rate-first interest formula that was a cent off.

## Appendix B: Prior art

### C# `decimal`

```csharp
decimal total = 19.95m * 3 * 1.0825m;
decimal due = Math.Round(total, 2);      // ToEven by default
decimal up = Math.Round(total, 2, MidpointRounding.ToPositiveInfinity);
```

It is a 96-bit integer, a sign and a scale of 0 to 28, and overflow always throws.
`System.Text.Json` writes it as a number.
hd takes the layout, range and five modes, but not the number form.
[decimal](https://learn.microsoft.com/en-us/dotnet/api/system.decimal),
[MidpointRounding](https://learn.microsoft.com/en-us/dotnet/api/system.midpointrounding).

### Rust `rust_decimal`

```rust
let price = Decimal::from_str_exact("19.95")?;
let total = price * Decimal::from(3);
let due = total.round_dp_with_strategy(2, RoundingStrategy::MidpointNearestEven);
let safe = total.checked_add(Decimal::new(825, 4));
```

It has the same layout, `new(mantissa, scale)`, `checked_*`, and string serialization.
`round_dp` does not pad, and its default serde also reads floats.
hd takes the first group and differs on both of the others (questions 2 and 3).
[docs](https://docs.rs/rust_decimal/latest/rust_decimal/),
[serde source](https://github.com/paupino/rust-decimal/blob/master/src/serde.rs).

### Java `BigDecimal`

```java
var total = new BigDecimal("19.95").multiply(new BigDecimal("3"));
var share = total.divide(new BigDecimal("7"), 2, RoundingMode.HALF_EVEN);
total.setScale(2, RoundingMode.HALF_UP);
```

It is arbitrary precision, `divide` without a scale throws on a repeating result, and `equals` tells `2.0` from `2.00`.
hd takes exact-scale `divide` and `setScale`, and rejects unbounded size and scale-sensitive equality.
[BigDecimal](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/math/BigDecimal.html).

### Python `decimal`

```python
getcontext().prec = 28
due = (Decimal("19.95") * 3).quantize(Decimal("0.01"), rounding=ROUND_HALF_EVEN)
json.loads(body, parse_float=Decimal)
```

Precision and default rounding live in a mutable context, `quantize` pads, and `1.00 / 1` keeps a preferred scale.
hd takes padding and the preferred scale, and rejects ambient state.
[decimal](https://docs.python.org/3/library/decimal.html).

### Go `shopspring/decimal`

```go
price, err := decimal.NewFromString("19.95")
total := price.Mul(decimal.NewFromInt(3))
fmt.Println(total.StringFixed(2))
share := total.DivRound(decimal.NewFromInt(7), 2)
```

It is arbitrary precision, divides to 16 digits by default, and writes JSON strings.
hd takes strings on the wire and explicit division scale, and rejects a global precision variable.
[source](https://github.com/shopspring/decimal/blob/master/decimal.go).

## Appendix C: Alternatives considered

| Alternative | Why not |
| --- | --- |
| arbitrary precision | heap, unbounded time, and a copy that is not `Copy`; a package |
| integer minor units | fine for one currency; no rates or mixed units |
| `i128`-style coefficient | hd has no `i128`; 38 digits would need a larger value |
| IEEE `decimal128` (TC39 Decimal, Swift-style floating exponent) | NaN, infinities and cohorts that `==` and `Hash` must define; money needs a fixed scale (question 8) |
| read JSON fractions exactly | `Json` numbers would have to keep their source text, as serde_json's `arbitrary_precision` does; every JSON user pays for it, so it waits for an API that needs it |
| ties to the earliest part (moneyphp) | swapping two different ratios can move a unit |
| `require` for the guards | `--release` compiles it out, and the parts would stop summing to the value |
| `round` that only reduces, plus `rescale` | two methods for one need |
| a literal suffix | a suffix takes `i64` or `f64`, and `f64` is inexact |
| an error enum for arithmetic | hd integers panic or return an option |

## Appendix D: Today in hd

std has integers, `f32` and `f64`; `std.num` has no decimal type.
Integer overflow panics in checked builds and wraps under `--release` ([Control Flow](../../spec/lang/06-control-flow.md#panic-categories)).
Format precision applies to built-in numbers and strings only ([Format Specs](../../spec/lang/05-expressions.md)).
The JSON number type holds `i64`, `u64` or `f64` ([std.json](../../spec/std/json.md)).

## Appendix E: Details

The API is stdlib tier: a new chapter `decimal.md` under `spec/std/`, rules `std-decimal.*`, with fixtures under `spec/conformance/`.
`Decimal` is not a prelude name, and no other std module imports it.
`std.validate`, property-test generation and `MapKey` are not included; each can be added later without a break.
`BREAKING.md`: none (a new module).

| Phase (about one hour each) | Test |
| --- | --- |
| 1. limbs, construction, parse, display | boundaries, every rejected text |
| 2. compare, hash, add, subtract | mixed scales, overflow, one rounding |
| 3. multiply, round, all modes | ties and signs, a table per mode |
| 4. Algorithm D: `/`, `divide`, `%` | against a slow reference on generated inputs, counted steps |
| 5. serde, `Sum`, `allocate`, `to_units`, docs | JSON round trip, fractions rejected, allocation sums exactly for generated ratios, swapping two different ratios never moves a unit, `allocate`'s guards and overflow panic under `--release` |
| 6. size check | the four programs above, under 12 KiB |
