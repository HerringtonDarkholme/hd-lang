# Module `std.simd`

SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together.

Use it for numeric loops over lists, such as sums, comparisons and byte
scanning: load `N` items, operate on all lanes at once, and store or reduce.
`Simd[T, N]` holds `N` lanes of `T`, a copyable value; operators work lane
by lane, and comparisons return a `std.simd.Mask` that `std.simd.Mask.select` uses to choose
between two vectors. Lane arithmetic follows the scalar rules, so integers
check overflow and floats are IEEE 754. The lane count `N` is 1, 2, 4, 8,
16, 32 or 64.

Most code needs `splat`, `std.simd.Simd.load`, `std.simd.Simd.store`, the operators, and `std.simd.Simd.reduce_sum`.

## Examples

## Examples

```hd
use std.simd.Simd

a := Simd::[i32, 4]::from_list([1, 2, 3, 4])
b := Simd::[i32, 4]::splat(10)
assert_equal((a + b).reduce_sum(), 50)
```

## `Simd`

```hd
pub struct Simd[T < Lane, N < const usize]
```

`N` lanes of `T`, operated on together; `N` is 1, 2, 4, 8, 16, 32 or 64 (`simd-lane-count` otherwise). A value, copied like a number. In memory: lane `i` at byte `i * size_of(T)`, little-endian, size `N * size_of(T)`, alignment the smaller of that and 16.

### `Simd.splat`

```hd
pub fn splat(value: T) -> Simd[T, N]
```

Every lane `value`.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::splat(3).reduce_sum(), 12)
```

### `Simd.from_fn`

```hd
pub fn from_fn(make: fn(usize) -> T) -> Simd[T, N]
```

Lane `i` is `make(i)`. A closure literal that reads only the lane index is evaluated when the program is built, in every build (`std-simd.from-fn.constant`).

### `Simd.from_list`

```hd
pub fn from_list(values: List[T]) -> Simd[T, N]
```

The lanes of `values`, which has `N` items, else a panic.

A constructor, not a memory operation: a literal list of constants
becomes a vector constant, with no list made.

#### Examples

#### Examples

```hd
use std.simd.Simd

v := Simd::[i32, 4]::from_list([1, 2, 3, 4])
assert_equal(v.lane(2), 3)
```

### `Simd.lanes`

```hd
pub fn lanes() -> usize
```

`N`, the lane count.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::lanes(), 4)
```

### `Simd.load`

```hd
pub fn load(items: &List[T], at: usize) -> Simd[T, N]
```

The `N` items of `items` from `at`.

#### Examples

#### Panics

Checks `at <= len && N <= len - at` once, else panics
`index-out-of-bounds`.

#### Examples

```hd
use std.simd.Simd

loaded := Simd::[i32, 4]::load(&[0, 1, 2, 3, 4], 1)
assert_equal(loaded.lane(3), 4)
```

### `Simd.load_or`

```hd
pub fn load_or(items: &List[T], at: usize, fill: T) -> Simd[T, N]
```

The items of `items` from `at`; a lane past the end is `fill`.

One full load when `N` items remain.

#### Examples

#### Panics

Never panics, `at = usize::MAX` included.

#### Examples

```hd
use std.simd.Simd

tail := Simd::[i32, 4]::load_or(&[7, 8], 0, 0)
assert_equal(tail.reduce_sum(), 15)
```

### `Simd.store`

```hd
pub fn store(self, items: &mut List[T], at: usize) -> void
```

Writes the lanes over the `N` items of `items` from `at`: the bounds
check of `std.simd.Simd.load`, then one vector store.

#### Examples

#### Examples

```hd
use std.simd.Simd

let mut items = [0, 0, 0, 0, 0]
Simd::[i32, 4]::from_list([1, 2, 3, 4]).store(&mut items, 1)
assert_equal(&items, &[0, 1, 2, 3, 4])
```

### `Simd.store_select`

```hd
pub fn store_select(self, items: &mut List[T], at: usize, enable: Mask[T, N]) -> void
```

Writes lane `i` to `items[at + i]` where lane `i` of `enable` is true
and `at + i` is inside the list; skips the rest.

#### Panics

Never panics, `at = usize::MAX` included.

### `Simd.lane`

```hd
pub fn lane(self, index: usize) -> T
```

Lane `index`; `index >= N` panics `index-out-of-bounds`.

With `std.simd.Simd.splat` and `std.simd.Simd.with_lane`, its body is the memory form itself, where
every reference body bottoms out.

#### Examples

#### Examples

```hd
use std.simd.Simd

v := Simd::[i32, 4]::from_list([5, 6, 7, 8])
assert_equal(v.lane(1), 6)
assert_equal(v.with_lane(1, 0).lane(1), 0)
```

### `Simd.with_lane`

```hd
pub fn with_lane(self, index: usize, value: T) -> Simd[T, N]
```

A copy with lane `index` set to `value`; `index >= N` panics.

### `Simd.simd_eq`

```hd
pub fn simd_eq(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `==`.

### `Simd.simd_ne`

```hd
pub fn simd_ne(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `!=`.

### `Simd.simd_lt`

```hd
pub fn simd_lt(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `<`, by the lane type: unsigned lanes compare unsigned.

### `Simd.simd_le`

```hd
pub fn simd_le(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `<=`.

### `Simd.simd_gt`

```hd
pub fn simd_gt(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `>`.

#### Examples

#### Examples

```hd
use std.simd.Simd

a := Simd::[i32, 4]::from_list([1, 2, 3, 4])
big := a.simd_gt(Simd::[i32, 4]::splat(2))
assert_equal(big.count(), 2)
assert(big.any() && !big.all())
```

### `Simd.simd_ge`

```hd
pub fn simd_ge(self, other: Simd[T, N]) -> Mask[T, N]
```

Lane-wise `>=`.

### `Simd.simd_min`

```hd
pub fn simd_min(self, other: Simd[T, N]) -> Simd[T, N]
```

The smaller of each pair of lanes. For floats, the scalar rule (`std-num.float-minmax.nan`): if exactly one lane is NaN, the result is the other, unchanged; two NaN lanes give `self`'s. `-0.0` is below `0.0`, in either order. The result is always one of the inputs, bit for bit.

### `Simd.simd_max`

```hd
pub fn simd_max(self, other: Simd[T, N]) -> Simd[T, N]
```

The larger of each pair of lanes, with `std.simd.Simd.simd_min`'s NaN rule; `0.0` is
above `-0.0`, in either order.

#### Examples

#### Examples

```hd
use std.simd.Simd

a := Simd::[i32, 4]::from_list([1, 2, 3, 4])
assert_equal(a.simd_max(Simd::[i32, 4]::splat(3)).reduce_sum(), 13)
```

### `Simd.reduce_sum`

```hd
pub fn reduce_sum(self) -> T
```

The sum of the lanes, added as a tree: each step adds the upper half of
the lanes to the lower half, lane by lane.

Integers wrap; for floats the tree fixes the rounding, and a padded lane
holds `-0.0`.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::from_list([1, 2, 3, 4]).reduce_sum(), 10)
```

### `Simd.reduce_min`

```hd
pub fn reduce_min(self) -> T
```

The smallest lane, by `std.simd.Simd.simd_min`'s rule, over the tree of `std.simd.Simd.reduce_sum`. A NaN lane never wins, wherever it is; the result is NaN only when every lane is. A padded lane holds `T::MAX` for integers and NaN for floats.

### `Simd.reduce_max`

```hd
pub fn reduce_max(self) -> T
```

The largest lane, by `std.simd.Simd.simd_max`'s rule, over the tree of `std.simd.Simd.reduce_sum`. A padded lane holds `T::MIN` for integers and NaN for floats.

### `Simd.swizzle_dyn`

```hd
pub fn swizzle_dyn(self, indices: Simd[u8, N]) -> Simd[T, N]
```

Lane `i` is lane `indices[i]` of `self`, or zero when that index is `N` or more; a padded lane is never read. Always the dynamic instruction; for bytes and `N` of 16, `std.simd.lookup16` is the same. Wider lanes turn each index into byte indices first.

### `Simd.shuffle_dyn`

```hd
pub fn shuffle_dyn(self, other: Simd[T, N], indices: Simd[u8, N]) -> Simd[T, N]
```

Lane `i` is lane `k = indices[i]` of `self` when `k < N`, lane `k - N` of `other` when `k < 2N`, else zero.

### `Simd.reverse`

```hd
pub fn reverse(self) -> Simd[T, N]
```

The lanes in reverse order: lane `i` is lane `N - 1 - i`.

Its own `VecOp`, whose fixed indices the backend makes from `N`.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::from_list([1, 2, 3, 4]).reverse().lane(0), 4)
```

### `Simd.interleave`

```hd
pub fn interleave(self, other: Simd[T, N]) -> (Simd[T, N], Simd[T, N])
```

The lanes of `self` and `other` alternated: the first `N` of them, then the last `N`. Position `k` is lane `k / 2` of `self` when `k` is even, of `other` when odd. Its own `VecOp`, as `std.simd.Simd.reverse`.

### `Simd.cast`

```hd
pub fn cast[U < Lane](self) -> Simd[U, N]
```

Each lane converted to `U`.

Integer to narrower integer keeps the low bits; to wider, it sign- or
zero-extends by the source type. Float to integer saturates and NaN
gives 0. Integer to float, and `f64` to `f32`, round to nearest, ties to
even.

#### Examples

#### Examples

```hd
use std.simd.Simd

wide := Simd::[i32, 4]::from_list([1, 2, 3, 4]).cast::[i64]()
assert_equal(wide.lane(2), 3)
```

### `Simd.bitcast`

```hd
pub fn bitcast[U < Lane, M < const usize](self) -> Simd[U, M]
```

The same bytes read as `M` lanes of `U`: lane `i` is at byte `i * size_of(T)`, little-endian, on every target. `M * size_of(U)` must equal `N * size_of(T)`, else `simd-bitcast-size` (question 7).

`impl[T < IntLane, N < const usize] Simd[T, N]`

### `Simd.saturating_add`

```hd
pub fn saturating_add(self, other: Simd[T, N]) -> Simd[T, N]
```

Lane-wise `+`, held at the lane type's bounds.

### `Simd.saturating_sub`

```hd
pub fn saturating_sub(self, other: Simd[T, N]) -> Simd[T, N]
```

Lane-wise `-`, held at the lane type's bounds.

### `Simd.load_str`

```hd
pub fn load_str(text: string, at: usize) -> Simd[u8, N]
```

The `N` bytes of `text` from byte `at`. One bounds check, as `std.simd.Simd.load`.

### `Simd.load_str_or`

```hd
pub fn load_str_or(text: string, at: usize, fill: u8) -> Simd[u8, N]
```

The bytes of `text` from byte `at`; a lane past the end is `fill`.

#### Panics

Never panics.

### `Simd.sum_pairs`

```hd
pub fn sum_pairs(self) -> Simd[u16, 8]
```

Adjacent lanes added in pairs, widened: lane `i` is `self[2i] + self[2i + 1]`.

### `Simd.widen`

```hd
pub fn widen(self) -> (Simd[i16, 8], Simd[i16, 8])
```

The low and the high eight lanes, each zero-extended to `i16`: every byte value fits, so no sign is chosen. `i16` because `std.simd.Simd.dot_pairs` takes it.

### `Simd.sum_pairs`

```hd
pub fn sum_pairs(self) -> Simd[u32, 4]
```

Adjacent lanes added in pairs, widened.

### `Simd.dot_pairs`

```hd
pub fn dot_pairs(self, other: Simd[i16, 8]) -> Simd[i32, 4]
```

Lane `i` is `self[2i] * other[2i] + self[2i + 1] * other[2i + 1]`, in `i32`: Wasm's `i32x4.dot_i16x8_s`, x86's `pmaddwd`. The sum wraps: four lanes of -32768 give -2147483648.

- `impl Add[Simd[T, N]] for Simd[T, N]`
- `impl Sub[Simd[T, N]] for Simd[T, N]`
- `impl Mul[Simd[T, N]] for Simd[T, N]`
- `impl Div[Simd[T, N]] for Simd[T, N]`
- `impl Add[T] for Simd[T, N]`
- `impl Sub[T] for Simd[T, N]`
- `impl Mul[T] for Simd[T, N]`
- `impl Div[T] for Simd[T, N]`
- `impl BitAnd[T] for Simd[T, N]`
- `impl BitOr[T] for Simd[T, N]`
- `impl BitXor[T] for Simd[T, N]`
- `impl Neg for Simd[T, N]`
- `impl BitAnd[Simd[T, N]] for Simd[T, N]`
- `impl BitOr[Simd[T, N]] for Simd[T, N]`
- `impl BitXor[Simd[T, N]] for Simd[T, N]`
- `impl Not for Simd[T, N]`
- `impl Shl[u32] for Simd[T, N]`
- `impl Shr[u32] for Simd[T, N]`
- `impl Eq for Simd[T, N]`
- `impl Debug for Simd[T, N]`

## `Mask`

```hd
pub struct Mask[T < Lane, N < const usize]
```

One `bool` per lane, the result of a lane-wise compare. In memory: as `std.simd.Simd` of `T`'s width, each lane 0 or all ones. In a register: the target's form.

### `Mask.splat`

```hd
pub fn splat(value: bool) -> Mask[T, N]
```

Every lane `value`.

### `Mask.first_n`

```hd
pub fn first_n(count: usize) -> Mask[T, N]
```

Lanes `0` to `count - 1` true, the rest false; every lane when
`count >= N`.

#### Examples

#### Examples

```hd
use std.simd.Mask

assert_equal(Mask::[i32, 4]::first_n(2).to_bitmask(), 3)
```

### `Mask.test`

```hd
pub fn test(self, index: usize) -> bool
```

Lane `index`; `index >= N` panics `index-out-of-bounds`.

### `Mask.any`

```hd
pub fn any(self) -> bool
```

Whether some lane is true.

### `Mask.all`

```hd
pub fn all(self) -> bool
```

Whether every lane is true.

### `Mask.first_set`

```hd
pub fn first_set(self) -> usize?
```

The first true lane.

### `Mask.to_bitmask`

```hd
pub fn to_bitmask(self) -> u64
```

Bit `i` is lane `i`, for every `N`; bits from `N` up are zero. Per 128 bits after the compare: one instruction on Wasm and x86, five on NEON (`and`, three `addp`, a move). For counting and iterating, `std.simd.Mask.count` and `std.simd.Mask.set_lanes` are cheaper on NEON.

### `Mask.count`

```hd
pub fn count(self) -> usize
```

How many lanes are true. A bitmask and `popcnt` on Wasm and x86; on NEON the lanes negated to 0 or 1, then `addv`.

### `Mask.set_lanes`

```hd
pub fn set_lanes(self) -> MaskLanes
```

The true lanes, in order. On NEON, a mask in one 128-bit register of `K` lanes takes `shrn`, `64 / K` bits per lane, with no bitmask; a wider mask takes `std.simd.Mask.to_bitmask`'s form.

### `Mask.select`

```hd
pub fn select(self, if_true: Simd[T, N], if_false: Simd[T, N]) -> Simd[T, N]
```

Lane `i` of `if_true` where lane `i` is true, else of `if_false`.

#### Examples

#### Examples

```hd
use std.simd.Simd

a := Simd::[i32, 4]::from_list([1, 2, 3, 4])
b := Simd::[i32, 4]::splat(10)
chosen := a.simd_gt(Simd::[i32, 4]::splat(2)).select(b, a)
assert_equal(chosen.reduce_sum(), 1 + 2 + 10 + 10)
```

### `Mask.cast_mask`

```hd
pub fn cast_mask[U < Lane](self) -> Mask[U, N]
```

The same lanes as a mask over `U`, for a `std.simd.Mask.select` between `Simd[U, N]` values.

- `impl BitAnd[Mask[T, N]] for Mask[T, N]`
- `impl BitOr[Mask[T, N]] for Mask[T, N]`
- `impl Not for Mask[T, N]`
- `impl Eq for Mask[T, N]`
- `impl Debug for Mask[T, N]`

## `MaskLanes`

```hd
pub struct MaskLanes:
    # private fields omitted
```

The true lanes of a mask, in order. One bit per true lane, every `2 ** shift` bits: `shift` is 0 from a bitmask, and `6 - log2 K` from NEON's `shrn` form over a register of `K` lanes. `N <= 64`, so one word holds them.

- `impl Iterator[usize] for MaskLanes`

## `Lane`

```hd
pub trait Lane < Num & Debug:
    fn to_lane_bits(self) -> u64
    fn from_lane_bits(bits: u64) -> Self
```

A type a vector lane holds: an `std.simd.IntLane` or a `std.simd.FloatLane`. Sealed: std's impls are all, and another is `sealed-trait-implementation`.

### `Lane.to_lane_bits`

```hd
fn to_lane_bits(self) -> u64
```

The lane's value as 64 bits: an integer sign- or zero-extended by its type.

### `Lane.from_lane_bits`

```hd
fn from_lane_bits(bits: u64) -> Self
```

The lane whose bits are the low bits of `bits`; the rest are dropped.

## `IntLane`

```hd
pub trait IntLane < Lane & Integer
```

An integer lane, `i8` to `u64`. Sealed. Bit operations, shifts and saturating arithmetic need it.

## `FloatLane`

```hd
pub trait FloatLane < Lane
```

A float lane, `f32` or `f64`. Sealed. Arithmetic is IEEE 754's, rounded once to nearest, ties to even, with nothing fused or reordered and subnormals kept.

## `SignedLane`

```hd
pub trait SignedLane < Lane
```

A lane unary `-` accepts, as the scalar rule `expr.arith.unary-minus` does: `i8` to `i64`, `f32` and `f64`. Sealed.

## `lookup16`

```hd
pub fn lookup16[N < const usize](table: Simd[u8, 16], indices: Simd[u8, N]) -> Simd[u8, N]
```

Lane `i` is `table[indices[i]]`, or zero when that index is 16 or more: Wasm's `i8x16.swizzle`, NEON's `tbl`, and `pshufb` per 16 bytes on x86-64-v2 and later. Hex digits, base64, UTF-8 classes and byte sets are this lookup.
