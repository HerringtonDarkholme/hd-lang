# Module `std.simd`

SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together.

Use it for numeric loops over lists, such as sums, comparisons and byte
scanning: load `N` items, operate on all lanes at once, and store or reduce.
`Simd[T, N]` holds `N` lanes of `T`, a copyable value; operators work lane
by lane, and comparisons return a [`Mask`] that [`Mask.select`] uses to choose
between two vectors. Lane arithmetic follows the scalar rules, so integers
check overflow and floats are IEEE 754. The lane count `N` is 1, 2, 4, 8,
16, 32 or 64.

Most code needs `splat`, [`Simd.load`], [`Simd.store`], the operators, and [`Simd.reduce_sum`].

## Examples

## Examples

```hd
use std.simd.Simd

a := Simd::[i32, 4]::from_list([1, 2, 3, 4])
b := Simd::[i32, 4]::splat(10)
assert_equal((a + b).reduce_sum(), 50)
```

<a id="Simd"></a>
## `Simd`

```hd
pub struct Simd[T < Lane, N < const usize]
```

`N` lanes of `T`, operated on together; `N` is 1, 2, 4, 8, 16, 32 or 64 (`simd-lane-count` otherwise). A value, copied like a number. In memory: lane `i` at byte `i * size_of(T)`, little-endian, size `N * size_of(T)`, alignment the smaller of that and 16.

`impl[T < Lane, N < const usize] Simd[T, N]`

<h3 id="Simd.splat"><code>pub fn splat(value: T) -&gt; Simd[T, N]</code></h3>

Every lane `value`.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::splat(3).reduce_sum(), 12)
```

<h3 id="Simd.from_fn"><code>pub fn from_fn(make: fn(usize) -&gt; T) -&gt; Simd[T, N]</code></h3>

Lane `i` is `make(i)`. A closure literal that reads only the lane index is evaluated when the program is built, in every build (`std-simd.from-fn.constant`).

<h3 id="Simd.from_list"><code>pub fn from_list(values: List[T]) -&gt; Simd[T, N]</code></h3>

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

<h3 id="Simd.lanes"><code>pub fn lanes() -&gt; usize</code></h3>

`N`, the lane count.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::lanes(), 4)
```

<h3 id="Simd.load"><code>pub fn load(items: &amp;List[T], at: usize) -&gt; Simd[T, N]</code></h3>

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

<h3 id="Simd.load_or"><code>pub fn load_or(items: &amp;List[T], at: usize, fill: T) -&gt; Simd[T, N]</code></h3>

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

<h3 id="Simd.store"><code>pub fn store(self, items: &amp;mut List[T], at: usize) -&gt; void</code></h3>

Writes the lanes over the `N` items of `items` from `at`: the bounds
check of [`Simd.load`], then one vector store.

#### Examples

#### Examples

```hd
use std.simd.Simd

let mut items = [0, 0, 0, 0, 0]
Simd::[i32, 4]::from_list([1, 2, 3, 4]).store(&mut items, 1)
assert_equal(&items, &[0, 1, 2, 3, 4])
```

<h3 id="Simd.store_select"><code>pub fn store_select(self, items: &amp;mut List[T], at: usize, enable: Mask[T, N]) -&gt; void</code></h3>

Writes lane `i` to `items[at + i]` where lane `i` of `enable` is true
and `at + i` is inside the list; skips the rest.

#### Panics

Never panics, `at = usize::MAX` included.

<h3 id="Simd.lane"><code>pub fn lane(self, index: usize) -&gt; T</code></h3>

Lane `index`; `index >= N` panics `index-out-of-bounds`.

With [`Simd.splat`] and [`Simd.with_lane`], its body is the memory form itself, where
every reference body bottoms out.

#### Examples

#### Examples

```hd
use std.simd.Simd

v := Simd::[i32, 4]::from_list([5, 6, 7, 8])
assert_equal(v.lane(1), 6)
assert_equal(v.with_lane(1, 0).lane(1), 0)
```

<h3 id="Simd.with_lane"><code>pub fn with_lane(self, index: usize, value: T) -&gt; Simd[T, N]</code></h3>

A copy with lane `index` set to `value`; `index >= N` panics.

<h3 id="Simd.simd_eq"><code>pub fn simd_eq(self, other: Simd[T, N]) -&gt; Mask[T, N]</code></h3>

Lane-wise `==`.

<h3 id="Simd.simd_ne"><code>pub fn simd_ne(self, other: Simd[T, N]) -&gt; Mask[T, N]</code></h3>

Lane-wise `!=`.

<h3 id="Simd.simd_lt"><code>pub fn simd_lt(self, other: Simd[T, N]) -&gt; Mask[T, N]</code></h3>

Lane-wise `<`, by the lane type: unsigned lanes compare unsigned.

<h3 id="Simd.simd_le"><code>pub fn simd_le(self, other: Simd[T, N]) -&gt; Mask[T, N]</code></h3>

Lane-wise `<=`.

<h3 id="Simd.simd_gt"><code>pub fn simd_gt(self, other: Simd[T, N]) -&gt; Mask[T, N]</code></h3>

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

<h3 id="Simd.simd_ge"><code>pub fn simd_ge(self, other: Simd[T, N]) -&gt; Mask[T, N]</code></h3>

Lane-wise `>=`.

<h3 id="Simd.simd_min"><code>pub fn simd_min(self, other: Simd[T, N]) -&gt; Simd[T, N]</code></h3>

The smaller of each pair of lanes. For floats, the scalar rule (`std-num.float-minmax.nan`): if exactly one lane is NaN, the result is the other, unchanged; two NaN lanes give `self`'s. `-0.0` is below `0.0`, in either order. The result is always one of the inputs, bit for bit.

<h3 id="Simd.simd_max"><code>pub fn simd_max(self, other: Simd[T, N]) -&gt; Simd[T, N]</code></h3>

The larger of each pair of lanes, with [`Simd.simd_min`]'s NaN rule; `0.0` is
above `-0.0`, in either order.

#### Examples

#### Examples

```hd
use std.simd.Simd

a := Simd::[i32, 4]::from_list([1, 2, 3, 4])
assert_equal(a.simd_max(Simd::[i32, 4]::splat(3)).reduce_sum(), 13)
```

<h3 id="Simd.reduce_sum"><code>pub fn reduce_sum(self) -&gt; T</code></h3>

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

<h3 id="Simd.reduce_min"><code>pub fn reduce_min(self) -&gt; T</code></h3>

The smallest lane, by [`Simd.simd_min`]'s rule, over the tree of [`Simd.reduce_sum`]. A NaN lane never wins, wherever it is; the result is NaN only when every lane is. A padded lane holds `T::MAX` for integers and NaN for floats.

<h3 id="Simd.reduce_max"><code>pub fn reduce_max(self) -&gt; T</code></h3>

The largest lane, by [`Simd.simd_max`]'s rule, over the tree of [`Simd.reduce_sum`]. A padded lane holds `T::MIN` for integers and NaN for floats.

<h3 id="Simd.swizzle_dyn"><code>pub fn swizzle_dyn(self, indices: Simd[u8, N]) -&gt; Simd[T, N]</code></h3>

Lane `i` is lane `indices[i]` of `self`, or zero when that index is `N` or more; a padded lane is never read. Always the dynamic instruction; for bytes and `N` of 16, [`lookup16`] is the same. Wider lanes turn each index into byte indices first.

<h3 id="Simd.shuffle_dyn"><code>pub fn shuffle_dyn(self, other: Simd[T, N], indices: Simd[u8, N]) -&gt; Simd[T, N]</code></h3>

Lane `i` is lane `k = indices[i]` of `self` when `k < N`, lane `k - N` of `other` when `k < 2N`, else zero.

<h3 id="Simd.reverse"><code>pub fn reverse(self) -&gt; Simd[T, N]</code></h3>

The lanes in reverse order: lane `i` is lane `N - 1 - i`.

Its own `VecOp`, whose fixed indices the backend makes from `N`.

#### Examples

#### Examples

```hd
use std.simd.Simd

assert_equal(Simd::[i32, 4]::from_list([1, 2, 3, 4]).reverse().lane(0), 4)
```

<h3 id="Simd.interleave"><code>pub fn interleave(self, other: Simd[T, N]) -&gt; (Simd[T, N], Simd[T, N])</code></h3>

The lanes of `self` and `other` alternated: the first `N` of them, then the last `N`. Position `k` is lane `k / 2` of `self` when `k` is even, of `other` when odd. Its own `VecOp`, as [`Simd.reverse`].

<h3 id="Simd.cast"><code>pub fn cast[U &lt; Lane](self) -&gt; Simd[U, N]</code></h3>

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

<h3 id="Simd.bitcast"><code>pub fn bitcast[U &lt; Lane, M &lt; const usize](self) -&gt; Simd[U, M]</code></h3>

The same bytes read as `M` lanes of `U`: lane `i` is at byte `i * size_of(T)`, little-endian, on every target. `M * size_of(U)` must equal `N * size_of(T)`, else `simd-bitcast-size` (question 7).

`impl[T < IntLane, N < const usize] Simd[T, N]`

<h3 id="Simd.saturating_add"><code>pub fn saturating_add(self, other: Simd[T, N]) -&gt; Simd[T, N]</code></h3>

Lane-wise `+`, held at the lane type's bounds.

<h3 id="Simd.saturating_sub"><code>pub fn saturating_sub(self, other: Simd[T, N]) -&gt; Simd[T, N]</code></h3>

Lane-wise `-`, held at the lane type's bounds.

`impl[N < const usize] Simd[u8, N]`

<h3 id="Simd.load_str"><code>pub fn load_str(text: string, at: usize) -&gt; Simd[u8, N]</code></h3>

The `N` bytes of `text` from byte `at`. One bounds check, as [`Simd.load`].

<h3 id="Simd.load_str_or"><code>pub fn load_str_or(text: string, at: usize, fill: u8) -&gt; Simd[u8, N]</code></h3>

The bytes of `text` from byte `at`; a lane past the end is `fill`.

#### Panics

Never panics.

`impl Simd[u8, 16]`

<h3 id="Simd.sum_pairs"><code>pub fn sum_pairs(self) -&gt; Simd[u16, 8]</code></h3>

Adjacent lanes added in pairs, widened: lane `i` is `self[2i] + self[2i + 1]`.

<h3 id="Simd.widen"><code>pub fn widen(self) -&gt; (Simd[i16, 8], Simd[i16, 8])</code></h3>

The low and the high eight lanes, each zero-extended to `i16`: every byte value fits, so no sign is chosen. `i16` because [`Simd.dot_pairs`] takes it.

`impl Simd[u16, 8]`

<h3 id="Simd.sum_pairs"><code>pub fn sum_pairs(self) -&gt; Simd[u32, 4]</code></h3>

Adjacent lanes added in pairs, widened.

`impl Simd[i16, 8]`

<h3 id="Simd.dot_pairs"><code>pub fn dot_pairs(self, other: Simd[i16, 8]) -&gt; Simd[i32, 4]</code></h3>

Lane `i` is `self[2i] * other[2i] + self[2i + 1] * other[2i + 1]`, in `i32`: Wasm's `i32x4.dot_i16x8_s`, x86's `pmaddwd`. The sum wraps: four lanes of -32768 give -2147483648.

<a id="Mask"></a>
## `Mask`

```hd
pub struct Mask[T < Lane, N < const usize]
```

One `bool` per lane, the result of a lane-wise compare. In memory: as [`Simd`] of `T`'s width, each lane 0 or all ones. In a register: the target's form.

`impl[T < Lane, N < const usize] Mask[T, N]`

<h3 id="Mask.splat"><code>pub fn splat(value: bool) -&gt; Mask[T, N]</code></h3>

Every lane `value`.

<h3 id="Mask.first_n"><code>pub fn first_n(count: usize) -&gt; Mask[T, N]</code></h3>

Lanes `0` to `count - 1` true, the rest false; every lane when
`count >= N`.

#### Examples

#### Examples

```hd
use std.simd.Mask

assert_equal(Mask::[i32, 4]::first_n(2).to_bitmask(), 3)
```

<h3 id="Mask.test"><code>pub fn test(self, index: usize) -&gt; bool</code></h3>

Lane `index`; `index >= N` panics `index-out-of-bounds`.

<h3 id="Mask.any"><code>pub fn any(self) -&gt; bool</code></h3>

Whether some lane is true.

<h3 id="Mask.all"><code>pub fn all(self) -&gt; bool</code></h3>

Whether every lane is true.

<h3 id="Mask.first_set"><code>pub fn first_set(self) -&gt; usize?</code></h3>

The first true lane.

<h3 id="Mask.to_bitmask"><code>pub fn to_bitmask(self) -&gt; u64</code></h3>

Bit `i` is lane `i`, for every `N`; bits from `N` up are zero. Per 128 bits after the compare: one instruction on Wasm and x86, five on NEON (`and`, three `addp`, a move). For counting and iterating, [`Mask.count`] and [`Mask.set_lanes`] are cheaper on NEON.

<h3 id="Mask.count"><code>pub fn count(self) -&gt; usize</code></h3>

How many lanes are true. A bitmask and `popcnt` on Wasm and x86; on NEON the lanes negated to 0 or 1, then `addv`.

<h3 id="Mask.set_lanes"><code>pub fn set_lanes(self) -&gt; MaskLanes</code></h3>

The true lanes, in order. On NEON, a mask in one 128-bit register of `K` lanes takes `shrn`, `64 / K` bits per lane, with no bitmask; a wider mask takes [`Mask.to_bitmask`]'s form.

<h3 id="Mask.select"><code>pub fn select(self, if_true: Simd[T, N], if_false: Simd[T, N]) -&gt; Simd[T, N]</code></h3>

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

<h3 id="Mask.cast_mask"><code>pub fn cast_mask[U &lt; Lane](self) -&gt; Mask[U, N]</code></h3>

The same lanes as a mask over `U`, for a [`Mask.select`] between `Simd[U, N]` values.

<a id="MaskLanes"></a>
## `MaskLanes`

```hd
pub struct MaskLanes:
    # private fields omitted
```

The true lanes of a mask, in order. One bit per true lane, every `2 ** shift` bits: `shift` is 0 from a bitmask, and `6 - log2 K` from NEON's `shrn` form over a register of `K` lanes. `N <= 64`, so one word holds them.

<a id="Lane"></a>
## `Lane`

```hd
pub trait Lane < Num & Debug:
    fn to_lane_bits(self) -> u64
    fn from_lane_bits(bits: u64) -> Self
```

A type a vector lane holds: an [`IntLane`] or a [`FloatLane`]. Sealed: std's impls are all, and another is `sealed-trait-implementation`.

<h3 id="Lane.to_lane_bits"><code>fn to_lane_bits(self) -&gt; u64</code></h3>

The lane's value as 64 bits: an integer sign- or zero-extended by its type.

<h3 id="Lane.from_lane_bits"><code>fn from_lane_bits(bits: u64) -&gt; Self</code></h3>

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

<a id="lookup16"></a>
## `lookup16`

```hd
pub fn lookup16[N < const usize](table: Simd[u8, 16], indices: Simd[u8, N]) -> Simd[u8, N]
```

Lane `i` is `table[indices[i]]`, or zero when that index is 16 or more: Wasm's `i8x16.swizzle`, NEON's `tbl`, and `pshufb` per 16 bytes on x86-64-v2 and later. Hex digits, base64, UTF-8 classes and byte sets are this lookup.

Reference: [std.simd](https://herringtondarkholme.github.io/hd-lang/std/simd.html)
