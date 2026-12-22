# Module `std.simd`

SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together.

std.simd.Lane  pub trait Lane < Num & Debug  A type a vector lane holds: an `std.simd.IntLane` or a `std.simd.FloatLane`.
std.simd.IntLane  pub trait IntLane < Lane & Integer  An integer lane, `i8` to `u64`.
std.simd.FloatLane  pub trait FloatLane < Lane  A float lane, `f32` or `f64`.
std.simd.SignedLane  pub trait SignedLane < Lane  A lane unary `-` accepts, as the scalar rule `expr.arith.unary-minus` does: `i8` to `i64`, `f32` and `f64`.
std.simd.Simd  pub struct Simd[T < Lane, N < const usize]  `N` lanes of `T`, operated on together; `N` is 1, 2, 4, 8, 16, 32 or 64 (`simd-lane-count` otherwise).
std.simd.Mask  pub struct Mask[T < Lane, N < const usize]  One `bool` per lane, the result of a lane-wise compare.
std.simd.lookup16  pub fn lookup16[N < const usize](table: Simd[u8, 16], indices: Simd[u8, N]) -> Simd[u8, N]  Lane `i` is `table[indices[i]]`, or zero when that index is 16 or more: Wasm's `i8x16.swizzle`, NEON's `tbl`, and `pshufb` per 16 bytes on x86-64-v2 and later.
std.simd.MaskLanes  pub struct MaskLanes  The true lanes of a mask, in order.
