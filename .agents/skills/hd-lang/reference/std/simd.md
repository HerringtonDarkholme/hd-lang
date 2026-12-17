# Module `std.simd`

SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together.

## Structs

- [`Simd`](#Simd): `N` lanes of `T`, operated on together; `N` is 1, 2, 4, 8, 16, 32 or 64 (`simd-lane-count` otherwise).
- [`Mask`](#Mask): One `bool` per lane, the result of a lane-wise compare.
- [`MaskLanes`](#MaskLanes): The true lanes of a mask, in order.

## Traits

- [`Lane`](#Lane): A type a vector lane holds: an `IntLane` or a `FloatLane`.
- [`IntLane`](#IntLane): An integer lane, `i8` to `u64`.
- [`FloatLane`](#FloatLane): A float lane, `f32` or `f64`.
- [`SignedLane`](#SignedLane): A lane unary `-` accepts, as the scalar rule `expr.arith.unary-minus` does: `i8` to `i64`, `f32` and `f64`.

## Functions

- [`lookup16`](#lookup16): Lane `i` is `table[indices[i]]`, or zero when that index is 16 or more: Wasm's `i8x16.swizzle`, NEON's `tbl`, and `pshufb` per 16 bytes on x86-64-v2 and later.

<a id="Lane"></a>
## `Lane`

```hd
pub trait Lane < Num & Debug:
    fn to_lane_bits(self) -> u64
    fn from_lane_bits(bits: u64) -> Self
```

A type a vector lane holds: an `IntLane` or a `FloatLane`. Sealed: std's impls are all, and another is `sealed-trait-implementation`.

<a id="Lane.to_lane_bits"></a>
### `Lane.to_lane_bits`

```hd
fn to_lane_bits(self) -> u64
```

The lane's value as 64 bits: an integer sign- or zero-extended by its type.

<a id="Lane.from_lane_bits"></a>
### `Lane.from_lane_bits`

```hd
fn from_lane_bits(bits: u64) -> Self
```

The lane whose bits are the low bits of `bits`; the rest are dropped.

<a id="IntLane"></a>
## `IntLane`

```hd
pub trait IntLane < Lane & Integer
```

An integer lane, `i8` to `u64`. Sealed. Bit operations, shifts and saturating arithmetic need it.

<a id="FloatLane"></a>
## `FloatLane`

```hd
pub trait FloatLane < Lane
```

A float lane, `f32` or `f64`. Sealed. Arithmetic is IEEE 754's, rounded once to nearest, ties to even, with nothing fused or reordered and subnormals kept.

<a id="SignedLane"></a>
## `SignedLane`

```hd
pub trait SignedLane < Lane
```

A lane unary `-` accepts, as the scalar rule `expr.arith.unary-minus` does: `i8` to `i64`, `f32` and `f64`. Sealed.

<a id="Simd"></a>
## `Simd`

```hd
pub struct Simd[T < Lane, N < const usize]
```

`N` lanes of `T`, operated on together; `N` is 1, 2, 4, 8, 16, 32 or 64 (`simd-lane-count` otherwise). A value, copied like a number. In memory: lane `i` at byte `i * size_of(T)`, little-endian, size `N * size_of(T)`, alignment the smaller of that and 16.

<a id="Simd.splat"></a>
### `Simd.splat`

```hd
pub fn splat(value: T) -> Simd[T, N]
```

Every lane `value`.

<a id="Simd.from_fn"></a>
### `Simd.from_fn`

```hd
pub fn from_fn(make: fn(usize) -> T) -> Simd[T, N]
```

Lane `i` is `make(i)`. A closure literal that reads only the lane index is evaluated when the program is built, in every build (`std-simd.from-fn.constant`).

<a id="Simd.from_list"></a>
### `Simd.from_list`

```hd
pub fn from_list(values: List[T]) -> Simd[T, N]
```

The lanes of `values`, which has `N` items, else a panic. A constructor, not a memory operation: a literal list of constants becomes a vector constant, with no list made.

<a id="Simd.lanes"></a>
### `Simd.lanes`

```hd
pub fn lanes() -> usize
```

`N`, the lane count.

<a id="Simd.load"></a>
### `Simd.load`

```hd
pub fn load(items: &List[T], at: usize) -> Simd[T, N]
```

The `N` items of `items` from `at`. Checks `at <= len && N <= len - at` once, else panics `index-out-of-bounds`.

<a id="Simd.load_or"></a>
### `Simd.load_or`

```hd
pub fn load_or(items: &List[T], at: usize, fill: T) -> Simd[T, N]
```

The items of `items` from `at`; a lane past the end is `fill`. Never panics, `at = usize::MAX` included. One full load when `N` items remain.

<a id="Simd.store"></a>
### `Simd.store`

```hd
pub fn store(self, items: &mut List[T], at: usize) -> void
```

Writes the lanes over the `N` items of `items` from `at`: the bounds check of `load`, then one vector store.

<a id="Simd.store_select"></a>
### `Simd.store_select`

```hd
pub fn store_select(self, items: &mut List[T], at: usize, enable: Mask[T, N]) -> void
```

Writes lane `i` to `items[at + i]` where lane `i` of `enable` is true and `at + i` is inside the list; skips the rest. Never panics, `at = usize::MAX` included.

<a id="Simd.lane"></a>
### `Simd.lane`

```hd
pub fn lane(self, index: usize) -> T
```

Lane `index`; `index >= N` panics `index-out-of-bounds`. With `splat` and `with_lane`, its body is the memory form itself, where every reference body bottoms out.

<a id="Simd.with_lane"></a>
### `Simd.with_lane`

```hd
pub fn with_lane(self, index: usize, value: T) -> Simd[T, N]
```

A copy with lane `index` set to `value`; `index >= N` panics.

<a id="Simd.simd_eq"></a>
### `Simd.simd_eq`

```hd
pub fn simd_eq(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `==`.

<a id="Simd.simd_ne"></a>
### `Simd.simd_ne`

```hd
pub fn simd_ne(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `!=`.

<a id="Simd.simd_lt"></a>
### `Simd.simd_lt`

```hd
pub fn simd_lt(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `<`, by the lane type: unsigned lanes compare unsigned.

<a id="Simd.simd_le"></a>
### `Simd.simd_le`

```hd
pub fn simd_le(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `<=`.

<a id="Simd.simd_gt"></a>
### `Simd.simd_gt`

```hd
pub fn simd_gt(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `>`.

<a id="Simd.simd_ge"></a>
### `Simd.simd_ge`

```hd
pub fn simd_ge(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `>=`.

<a id="Simd.simd_min"></a>
### `Simd.simd_min`

```hd
pub fn simd_min(self, other: Simd[T, N]) -> Simd[T, N]
```

The smaller of each pair of lanes. For floats, the scalar rule (`std-num.float-minmax.nan`): if exactly one lane is NaN, the result is the other, unchanged; two NaN lanes give `self`'s. `-0.0` is below `0.0`, in either order. The result is always one of the inputs, bit for bit.

<a id="Simd.simd_max"></a>
### `Simd.simd_max`

```hd
pub fn simd_max(self, other: Simd[T, N]) -> Simd[T, N]
```

The larger of each pair of lanes, with `simd_min`'s NaN rule; `0.0` is above `-0.0`, in either order.

<a id="Simd.reduce_sum"></a>
### `Simd.reduce_sum`

```hd
pub fn reduce_sum(self) -> T
```

The sum of the lanes, added as a tree: each step adds the upper half of the lanes to the lower half, lane by lane. Integers wrap; for floats the tree fixes the rounding, and a padded lane holds `-0.0`.

<a id="Simd.reduce_min"></a>
### `Simd.reduce_min`

```hd
pub fn reduce_min(self) -> T
```

The smallest lane, by `simd_min`'s rule, over the tree of `reduce_sum`. A NaN lane never wins, wherever it is; the result is NaN only when every lane is. A padded lane holds `T::MAX` for integers and NaN for floats.

<a id="Simd.reduce_max"></a>
### `Simd.reduce_max`

```hd
pub fn reduce_max(self) -> T
```

The largest lane, by `simd_max`'s rule, over the tree of `reduce_sum`. A padded lane holds `T::MIN` for integers and NaN for floats.

<a id="Simd.swizzle_dyn"></a>
### `Simd.swizzle_dyn`

```hd
pub fn swizzle_dyn(self, indices: Simd[u8, N]) -> Simd[T, N]
```

Lane `i` is lane `indices[i]` of `self`, or zero when that index is `N` or more; a padded lane is never read. Always the dynamic instruction; for bytes and `N` of 16, `lookup16` is the same. Wider lanes turn each index into byte indices first.

<a id="Simd.shuffle_dyn"></a>
### `Simd.shuffle_dyn`

```hd
pub fn shuffle_dyn(self, other: Simd[T, N], indices: Simd[u8, N]) -> Simd[T, N]
```

Lane `i` is lane `k = indices[i]` of `self` when `k < N`, lane `k - N` of `other` when `k < 2N`, else zero.

<a id="Simd.reverse"></a>
### `Simd.reverse`

```hd
pub fn reverse(self) -> Simd[T, N]
```

The lanes in reverse order: lane `i` is lane `N - 1 - i`. Its own `VecOp`, whose fixed indices the backend makes from `N`.

<a id="Simd.interleave"></a>
### `Simd.interleave`

```hd
pub fn interleave(self, other: Simd[T, N]) -> (Simd[T, N], Simd[T, N])
```

The lanes of `self` and `other` alternated: the first `N` of them, then the last `N`. Position `k` is lane `k / 2` of `self` when `k` is even, of `other` when odd. Its own `VecOp`, as `reverse`.

<a id="Simd.cast"></a>
### `Simd.cast`

```hd
pub fn cast[U < Lane](self) -> Simd[U, N]
```

Each lane converted to `U`. Integer to narrower integer keeps the low bits; to wider, it sign- or zero-extends by the source type. Float to integer saturates and NaN gives 0. Integer to float, and `f64` to `f32`, round to nearest, ties to even.

<a id="Simd.bitcast"></a>
### `Simd.bitcast`

```hd
pub fn bitcast[U < Lane, M < const usize](self) -> Simd[U, M]
```

The same bytes read as `M` lanes of `U`: lane `i` is at byte `i * size_of(T)`, little-endian, on every target. `M * size_of(U)` must equal `N * size_of(T)`, else `simd-bitcast-size` (question 7).

<a id="Simd.saturating_add"></a>
### `Simd.saturating_add`

```hd
pub fn saturating_add(self, other: Simd[T, N]) -> Simd[T, N]
```

Lane-wise `+`, held at the lane type's bounds.

<a id="Simd.saturating_sub"></a>
### `Simd.saturating_sub`

```hd
pub fn saturating_sub(self, other: Simd[T, N]) -> Simd[T, N]
```

Lane-wise `-`, held at the lane type's bounds.

<a id="Simd.load_str"></a>
### `Simd.load_str`

```hd
pub fn load_str(text: string, at: usize) -> Simd[u8, N]
```

The `N` bytes of `text` from byte `at`. One bounds check, as `load`.

<a id="Simd.load_str_or"></a>
### `Simd.load_str_or`

```hd
pub fn load_str_or(text: string, at: usize, fill: u8) -> Simd[u8, N]
```

The bytes of `text` from byte `at`; a lane past the end is `fill`. Never panics.

<a id="Simd.sum_pairs"></a>
### `Simd.sum_pairs`

```hd
pub fn sum_pairs(self) -> Simd[u16, 8]
```

Adjacent lanes added in pairs, widened: lane `i` is `self[2i] + self[2i + 1]`.

<a id="Simd.widen"></a>
### `Simd.widen`

```hd
pub fn widen(self) -> (Simd[i16, 8], Simd[i16, 8])
```

The low and the high eight lanes, each zero-extended to `i16`: every byte value fits, so no sign is chosen. `i16` because `dot_pairs` takes it.

<a id="Simd.sum_pairs"></a>
### `Simd.sum_pairs`

```hd
pub fn sum_pairs(self) -> Simd[u32, 4]
```

Adjacent lanes added in pairs, widened.

<a id="Simd.dot_pairs"></a>
### `Simd.dot_pairs`

```hd
pub fn dot_pairs(self, other: Simd[i16, 8]) -> Simd[i32, 4]
```

Lane `i` is `self[2i] * other[2i] + self[2i + 1] * other[2i + 1]`, in `i32`: Wasm's `i32x4.dot_i16x8_s`, x86's `pmaddwd`. The sum wraps: four lanes of -32768 give -2147483648.

<a id="Mask"></a>
## `Mask`

```hd
pub struct Mask[T < Lane, N < const usize]
```

One `bool` per lane, the result of a lane-wise compare. In memory: as `Simd` of `T`'s width, each lane 0 or all ones. In a register: the target's form.

<a id="Mask.splat"></a>
### `Mask.splat`

```hd
pub fn splat(value: bool) -> Mask[T, N]
```

Every lane `value`.

<a id="Mask.first_n"></a>
### `Mask.first_n`

```hd
pub fn first_n(count: usize) -> Mask[T, N]
```

Lanes `0` to `count - 1` true, the rest false; every lane when `count >= N`.

<a id="Mask.test"></a>
### `Mask.test`

```hd
pub fn test(self, index: usize) -> bool
```

Lane `index`; `index >= N` panics `index-out-of-bounds`.

<a id="Mask.any"></a>
### `Mask.any`

```hd
pub fn any(self) -> bool
```

Whether some lane is true.

<a id="Mask.all"></a>
### `Mask.all`

```hd
pub fn all(self) -> bool
```

Whether every lane is true.

<a id="Mask.first_set"></a>
### `Mask.first_set`

```hd
pub fn first_set(self) -> usize?
```

The first true lane.

<a id="Mask.to_bitmask"></a>
### `Mask.to_bitmask`

```hd
pub fn to_bitmask(self) -> u64
```

Bit `i` is lane `i`, for every `N`; bits from `N` up are zero. Per 128 bits after the compare: one instruction on Wasm and x86, five on NEON (`and`, three `addp`, a move). For counting and iterating, `count` and `set_lanes` are cheaper on NEON.

<a id="Mask.count"></a>
### `Mask.count`

```hd
pub fn count(self) -> usize
```

How many lanes are true. A bitmask and `popcnt` on Wasm and x86; on NEON the lanes negated to 0 or 1, then `addv`.

<a id="Mask.set_lanes"></a>
### `Mask.set_lanes`

```hd
pub fn set_lanes(self) -> MaskLanes
```

The true lanes, in order. On NEON, a mask in one 128-bit register of `K` lanes takes `shrn`, `64 / K` bits per lane, with no bitmask; a wider mask takes `to_bitmask`'s form.

<a id="Mask.select"></a>
### `Mask.select`

```hd
pub fn select(self, if_true: Simd[T, N], if_false: Simd[T, N]) -> Simd[T, N]
```

Lane `i` of `if_true` where lane `i` is true, else of `if_false`.

<a id="Mask.cast_mask"></a>
### `Mask.cast_mask`

```hd
pub fn cast_mask[U < Lane](self) -> Mask[U, N]
```

The same lanes as a mask over `U`, for a `select` between `Simd[U, N]` values.

<a id="lookup16"></a>
## `lookup16`

```hd
pub fn lookup16[N < const usize](table: Simd[u8, 16], indices: Simd[u8, N]) -> Simd[u8, N]
```

Lane `i` is `table[indices[i]]`, or zero when that index is 16 or more: Wasm's `i8x16.swizzle`, NEON's `tbl`, and `pshufb` per 16 bytes on x86-64-v2 and later. Hex digits, base64, UTF-8 classes and byte sets are this lookup.

<a id="MaskLanes"></a>
## `MaskLanes`

```hd
pub struct MaskLanes:
    # private fields omitted
```

The true lanes of a mask, in order. One bit per true lane, every `2 ** shift` bits: `shift` is 0 from a bitmask, and `6 - log2 K` from NEON's `shrn` form over a register of `K` lanes. `N <= 64`, so one word holds them.

