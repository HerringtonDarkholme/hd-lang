# SIMD

Status: standard library specification draft.

In `std.simd`, `Simd[T, N]` operates on `N` lanes of `T` together.
`Mask[T, N]` holds one `bool` per lane. Traits identify the lane types.
The language defines both types, their lane count and their memory form
([SIMD Types](../lang/04-type-system.md#simd-types)).
Every operation is specified below; the compiler's side is the
[lowering catalog](../../docs/compiler/lowering-catalog.md#simdt-n-and-maskt-n).

## Vector Types

`std.simd` declares the two vector types and the four lane traits:

```text complete
use std.simd.{IntLane, Simd}

fn total[T < IntLane, N < const usize](v: Simd[T, N]) -> T:
    v.reduce_sum()
```

1. r[std-simd.items] `std.simd` declares the types `Simd` and `Mask`, and the traits `Lane`, `IntLane`, `FloatLane` and `SignedLane`.
2. r[std-simd.types] `Simd[T < Lane, N < const usize]` and `Mask[T < Lane, N < const usize]` are the vector types of [`types.simd.known`](../lang/04-type-system.md#r-types.simd.known).
3. r[std-simd.lanes.sealed] The four lane traits are sealed, and only `std.simd` implements them ([`trait.sealed.lane`](../lang/09-traits.md#r-trait.sealed.lane)). Error: `sealed-trait-implementation`.

### Lane Traits

```hd complete
use std.simd.Lane

fn bits[T < Lane](value: T) -> u64:
    value.to_lane_bits()
```

| Rule | Trait | Implemented for | Bounds |
| --- | --- | --- | --- |
| r[std-simd.lane] Lane | `Lane < Num` | the integer types except `usize`, `f32` and `f64` | every vector's lane type |
| r[std-simd.int-lane] IntLane | `IntLane < Lane` | `i8` to `i64` and `u8` to `u64` | bit operations, shifts and saturating arithmetic |
| r[std-simd.float-lane] FloatLane | `FloatLane < Lane` | `f32` and `f64` | the float operations |
| r[std-simd.signed-lane] SignedLane | `SignedLane < Lane` | `i8` to `i64`, `f32` and `f64` | unary `-`, as [`expr.arith.unary-minus`](../lang/05-expressions.md#r-expr.arith.unary-minus) |


## Lane Values

```hd complete
use std.simd.Lane

fn low_byte(bits: u64) -> u8:
    u8::from_lane_bits(bits)
```

1. r[std-simd.lane.bits] `Lane` provides `to_lane_bits(self) -> u64` for the lane's 64-bit representation. Integer lanes use sign or zero extension according to type. The inverse `from_lane_bits(bits: u64) -> Self` takes the low bits of `bits`.
2. r[std-simd.lane.integer] [`IntLane`](#r-std-simd.int-lane) is also `Integer`, so an integer lane has the integer operators and methods of [Numbers](num.md).
3. r[std-simd.lane.float] Every operation below applies to float lanes too, unless it needs an [`IntLane`](#r-std-simd.int-lane). [Float Lanes](#float-lanes) gives the rules that differ.

## Making Vectors

```hd complete std/simd/making-vectors/simd-from-fn-and-splat-make-lanes.hd
use std.simd.Simd

pub fn main() -> void $ Console:
    ramp := Simd::[u8, 16]::from_fn(fn(i): u8(i) * 3)
    sevens := Simd::[u8, 16]::splat(7)
    println((ramp + sevens).lane(2))      # 13
    println(Simd::[u8, 16]::lanes())     # 16
```

1. r[std-simd.splat] `Simd::splat(value)` is the vector whose every lane is `value`.
2. r[std-simd.from-fn] `Simd::from_fn(make)` is the vector whose lane `i` is `make(i)`, with `make` called once per lane in lane order.
3. r[std-simd.from-fn.constant] Some `from_fn` calls are evaluated when the program is built, in every build profile: the vector is a constant, and no lane loop runs. Such a call has a lane type and count known where it is written. Its argument is a closure literal that captures nothing. The closure computes its result from its parameter with literals, integer operators, conversions and `if`.
4. r[std-simd.from-fn.constant-panic] If evaluating the closure for any lane would panic in debug mode, evaluation waits until runtime. The call then follows [`std-simd.from-fn`](#r-std-simd.from-fn).
5. r[std-simd.from-list] `Simd::from_list(values)` is the vector whose lane `i` is `values[i]`. A list whose length is not `N` panics.
6. r[std-simd.from-list.constant] A `from_list` call with a list literal of `N` build-time constant lane values is evaluated when building, in every build profile. It produces a vector constant, with no list allocation or lane loop.
7. r[std-simd.lanes] `Simd::lanes()` is `N`.

## Lanes

```hd complete
use std.simd.Simd

fn replace_first(v: Simd[i32, 4]) -> Simd[i32, 4]:
    v.with_lane(0, 42)
```

1. r[std-simd.lane.read] `v.lane(i)` is lane `i` of `v`. An `i` of `N` or more panics. Panic: `index-out-of-bounds`.
2. r[std-simd.lane.write] `v.with_lane(i, value)` copies `v` with lane `i` set to `value`. Writing a lane at index `N` or above panics. Panic: `index-out-of-bounds`.
3. r[std-simd.lane.layout] Lane `i` of a vector is at byte `i * size_of(T)` of its memory form, little-endian ([`types.simd.layout.bytes`](../lang/04-type-system.md#r-types.simd.layout.bytes)).

## Memory

The memory operations read a `List` or a string, and write a `List`.

```hd complete
use std.simd.Simd

fn padded() -> Simd[u8, 4]:
    Simd::[u8, 4]::load_str_or("hi", 0, 0)  # Two bytes and two zeros
```

1. r[std-simd.load] `Simd::load(items, at)` is the vector of `items[at]` to `items[at + N - 1]`, for `items: &List[T]`. Unless `at <= items.len()` and `N <= items.len() - at`, it panics. Panic: `index-out-of-bounds`.
2. r[std-simd.load-or] `Simd::load_or(items, at, fill)` is the vector whose lane `i` is `items[at + i]` when that index is inside the list, else `fill`. It never panics, for any `at`.
3. r[std-simd.store] `v.store(items, at)` writes lane `i` of `v` to `items[at + i]` for every lane, for `items: &mut List[T]`, after the bounds check of [`std-simd.load`](#r-std-simd.load). Panic: `index-out-of-bounds`.
4. r[std-simd.store-select] `v.store_select(items, at, enable)` writes lane `i` to `items[at + i]` where lane `i` of `enable` is true and `at + i` is inside the list. It changes no other item. No starting offset makes `store_select` panic.
5. r[std-simd.load-str] `Simd::[u8, N]::load_str(text, at)` is the vector of the bytes of `text` from byte `at`, with the bounds check of [`std-simd.load`](#r-std-simd.load) on the byte length. Panic: `index-out-of-bounds`.
6. r[std-simd.load-str-or] `Simd::[u8, N]::load_str_or(text, at, fill)` reads bytes of `text` from byte `at`, using `fill` in lanes past the end. This string load accepts every `at` without panicking.

## Lane-Wise Operations

```hd complete
use std.simd.Simd

fn double(v: Simd[i32, 4]) -> Simd[i32, 4]:
    v + v
```

Each of these computes lane `i` of its result from lane `i` of its
operands alone.

1. r[std-simd.arith.wrap] On integer lanes, `+`, `-`, `*` and, for a [`SignedLane`](#r-std-simd.signed-lane), unary `-` wrap to the lane type in every build profile.
2. r[std-simd.arith.divide] On integer lanes, `/` truncates toward zero, and `MIN / -1` wraps to `MIN`. A zero lane in the divisor panics. Panic: `integer-division-by-zero`.
3. r[std-simd.bits] For an [`IntLane`](#r-std-simd.int-lane), `&`, `|`, `^` and `~` are the lane type's bitwise operators.
4. r[std-simd.shift] For `IntLane`, `v << n` and `v >> n` apply the lane type's shift operators to every lane. The shift count is `n` modulo the lane's bit width, so every count is valid.
5. r[std-simd.saturating] For an `IntLane`, `saturating_add` and `saturating_sub` are the lane type's saturating operations ([`std-num.saturating.add`](num.md#r-std-num.saturating.add)).
6. r[std-simd.min-max] On integer lanes, `simd_min` and `simd_max` give the smaller and the larger lane, by the lane type's order.
7. r[std-simd.compare] `simd_eq`, `simd_ne`, `simd_lt`, `simd_le`, `simd_gt` and `simd_ge` give the `Mask[T, N]` of the lane type's comparison; an unsigned lane compares unsigned.
8. r[std-simd.cast] `v.cast::[U]()` converts each lane as the scalar cast `U(x)` does. Integer to integer keeps the low bits, or sign- or zero-extends by the source type ([`types.cast.int-int-wrap`](../lang/04-type-system.md#r-types.cast.int-int-wrap)). Float to integer truncates toward zero and saturates, and NaN gives 0 ([`types.cast.saturate`](../lang/04-type-system.md#r-types.cast.saturate)). Integer to float, and `f64` to `f32`, round to nearest, ties to even; `f32` to `f64` is exact.
9. r[std-simd.select] `m.select(a, b)` is lane `i` of `a` where lane `i` of the mask `m` is true, else lane `i` of `b`.
10. r[std-simd.eq] `==` on two vectors is true when every lane is equal; on two masks, when every lane is.
11. r[std-simd.debug] A vector's `Debug` form is its lanes as a list prints them, `[1, 2, 3, 4]`; a mask's, its lanes as `bool`s.
12. r[std-simd.scalar.arithmetic] `+`, `-`, `*` and `/` accept `Simd[T, N]` and its lane type `T` in either operand order.
13. r[std-simd.scalar.bits] For `T < IntLane`, `&`, `|` and `^` accept `Simd[T, N]` and `T` in either operand order.
14. r[std-simd.scalar.broadcast] These operations replace the scalar with `Simd::splat(scalar)`, preserve operand order, and use the corresponding vector operation's result and lane rules.

## Float Lanes

```hd complete std/simd/floats/simd-float-example-skips-nan-and-orders-zeros.hd
use std.simd.Simd

pub fn main() -> void $ Console:
    zero := f32(0.0)
    nan := zero / zero
    v := Simd::[f32, 4]::from_list([1.0, 2.0, 3.0, nan])
    println(v.reduce_min())                                    # 1.0: a NaN lane never wins
    println(v.simd_min(Simd::splat(-zero)).lane(3))            # -0.0
    println(Simd::[f32, 4]::splat(zero).simd_max(Simd::splat(-zero)).lane(0))   # 0.0
    println((v * Simd::splat(2.0)).cast::[u8]().lane(3))       # 0: NaN casts to 0
```

1. r[std-simd.float.arith] On float lanes, `+`, `-`, `*` and `/` are the lane type's IEEE 754 operations, each rounded once to nearest, ties to even. No two are fused into one rounding or reordered, and subnormal inputs and results are kept. A zero divisor gives an infinity or NaN and never panics.
2. r[std-simd.float.neg] Unary `-` on a float lane flips its sign bit, a zero's and a NaN's included.
3. r[std-simd.float.compare] Float comparisons follow IEEE 754. A NaN lane equals nothing, including itself. Only `simd_ne` is true there, and the other five comparisons are false. `-0.0` equals `0.0`.
4. r[std-simd.float.min-max] `simd_min` on float lanes is IEEE 754-2019 `minimumNumber`. If exactly one lane of a pair is NaN, the result is the other, unchanged; two NaN lanes give `self`'s. `-0.0` is below `0.0`, in either order. `simd_max` is `maximumNumber`, with `0.0` above `-0.0`. Each result lane is one of its inputs, bit for bit.
5. r[std-simd.float.reduce] `reduce_sum` on float lanes adds in the order of [`std-simd.reduce`](#r-std-simd.reduce), so its rounding is the same on every target. `reduce_min` and `reduce_max` combine by [`std-simd.float.min-max`](#r-std-simd.float.min-max): a NaN lane never wins, wherever it is, and the result is NaN only when every lane is.
6. r[std-simd.float.nan-bits] A NaN produced by `+`, `-`, `*`, `/` or a float-to-float cast has an unspecified payload, as for scalars ([`expr.float.basic`](../lang/05-expressions.md#r-expr.float.basic)). Unary `-` flips only the sign. Every other operation preserves NaN bits exactly. This includes lane and memory operations, `select`, `bitcast`, `reverse`, `interleave`, swizzles, `simd_min` and `simd_max`.

## Across Lanes

```hd complete std/simd/across-lanes/simd-swizzle-and-lookup16-give-zero-past-the-table.hd
use std.simd.{Simd, lookup16}

pub fn main() -> void $ Console:
    v := Simd::[u8, 4]::from_list([10, 20, 30, 40])
    println(v.reduce_sum())                                                  # 100
    println(v.reverse().lane(0))                                             # 40
    picked := v.swizzle_dyn(Simd::[u8, 4]::from_list([3, 3, 9, 0]))
    println(picked.lane(2))                                                  # 0: index 9 is past the lanes
    digits := Simd::[u8, 16]::from_fn(fn(i): u8(i) + 48)
    println(lookup16(digits, Simd::[u8, 4]::from_list([1, 2, 16, 0])).lane(1))   # 50
```

1. r[std-simd.reduce] `reduce_sum`, `reduce_min` and `reduce_max` combine all lanes in halves order. Each step combines lane `i + h` into lane `i` for every `i` below `h`. The half-width `h` starts at `N / 2` and decreases by halves to 1. Integer sums wrap.
2. r[std-simd.reverse] `v.reverse()` has lane `N - 1 - i` of `v` in lane `i`.
3. r[std-simd.interleave] `a.interleave(b)` alternates the lanes of `a` and `b`: lane 0 of `a`, lane 0 of `b`, lane 1 of `a`, and so on. It is the pair of the first `N` of those `2N` lanes and the last `N`.
4. r[std-simd.swizzle-dyn] `v.swizzle_dyn(indices)` has lane `k = indices.lane(i)` of `v` in lane `i`, or zero when `k` is `N` or more.
5. r[std-simd.shuffle-dyn] `a.shuffle_dyn(b, indices)` has, in lane `i`, lane `k = indices.lane(i)` of `a` when `k < N`, lane `k - N` of `b` when `k < 2N`, and zero otherwise.
6. r[std-simd.lookup16] `lookup16(table, indices)` has `table.lane(k)` in lane `i` for `k = indices.lane(i)`, or zero when `k` is 16 or more.
7. r[std-simd.bitcast] `v.bitcast::[U, M]()` is the vector of `M` lanes of `U` whose memory form has the same bytes as `v`'s, by [`std-simd.lane.layout`](#r-std-simd.lane.layout).
8. r[std-simd.bitcast.size] A `bitcast` needs `M * size_of(U)` to equal `N * size_of(T)`. Error: `simd-bitcast-size`.

## Masks

```hd complete
use std.simd.Mask

fn enabled() -> bool:
    Mask::[i32, 4]::splat(true).test(2)
```

1. r[std-simd.mask.splat] `Mask::splat(value)` has `value` in every lane.
2. r[std-simd.mask.first-n] `Mask::first_n(count)` has lanes `0` to `count - 1` true and the rest false; every lane is true when `count >= N`.
3. r[std-simd.mask.test] `m.test(i)` returns lane `i` of `m`. Testing a mask lane with `i >= N` panics. Panic: `index-out-of-bounds`.
4. r[std-simd.mask.any-all] `any()` is true when some lane is true; `all()` when every lane is.
5. r[std-simd.mask.count] `count()` is the number of true lanes.
6. r[std-simd.mask.first-set] `first_set()` is `.Some` of the lowest true lane, or `.None` when no lane is true.
7. r[std-simd.mask.to-bitmask] `to_bitmask()` has bit `i` set exactly when lane `i` is true; bits from `N` up are zero.
8. r[std-simd.mask.set-lanes] `set_lanes()` is an iterator over the true lanes in increasing order.
9. r[std-simd.mask.cast] `m.cast_mask::[U]()` is the `Mask[U, N]` with the same lanes.
10. r[std-simd.mask.ops] On masks, `&`, `|` and `~` are lane-wise `&&`, `||` and `!`.

## The 128-Bit Shapes

```hd complete
use std.simd.Simd

fn pairs(v: Simd[u8, 16]) -> Simd[u16, 8]:
    v.sum_pairs()
```

1. r[std-simd.sum-pairs] `sum_pairs()` on `Simd[u8, 16]` gives `Simd[u16, 8]`, and on `Simd[u16, 8]` gives `Simd[u32, 4]`, whose lane `i` is lane `2i` plus lane `2i + 1`, widened, with no overflow.
2. r[std-simd.widen] `widen()` on `Simd[u8, 16]` is the pair of its low and its high eight lanes, each zero-extended to `i16`.
3. r[std-simd.dot-pairs] `a.dot_pairs(b)` on `Simd[i16, 8]` gives `Simd[i32, 4]` whose lane `i` is `a[2i] * b[2i] + a[2i + 1] * b[2i + 1]`, the products exact in `i32` and the sum wrapping.

See also: [SIMD Types](../lang/04-type-system.md#simd-types),
[Sealed Traits](../lang/09-traits.md#sealed-traits).
