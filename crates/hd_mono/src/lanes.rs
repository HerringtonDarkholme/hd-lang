//! Lane-wise constant evaluation of `std.simd` operations for the forward
//! walk in [`crate::defaults`]: a vector is its little-endian bytes, lane
//! `k` of `size` bytes at `k * size`, a mask lane all ones or zero. The
//! rules are `std.simd`'s (spec/std/simd.md): integer `+`, `-`, `*` wrap,
//! shifts take their count modulo the lane width (`std-simd.shift`),
//! `lookup16` gives zero from index 16 (`std-simd.lookup16`). Float lanes
//! fold nothing, so no rounding question arises. As LLVM's
//! `ConstantFoldInstruction` does for vector constants after inlining.
//! Cost: O(the vector's bytes) per operation, at most 64 lanes.

use hd_tir::ir::{PrimOp, VecOp};
use hd_types::Prim;

/// A vector type's lanes: its lane type, its count, and whether it is a
/// mask (the backend's `VectorShape`, which the driver supplies).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub lane: Prim,
    pub lanes: u32,
    pub mask: bool,
}

/// The lane's primitive, by its number, the count, and whether it is a mask.
impl hd_tir::replay::Put for Shape {
    fn put(&self, s: &mut hd_tir::replay::Sink<'_>) {
        s.word(self.lane as u32);
        s.word(self.lanes);
        s.word(u32::from(self.mask));
    }
}

/// The target a lane's width is read at. ruled out: `usize` is no lane
/// type (`std.simd`'s `Lane` implementations), so no lane's width depends
/// on the Wasm target.
const LANE_TARGET: hd_base::WasmTarget = hd_base::WasmTarget::Wasm32;

impl Shape {
    /// Bytes of one lane; `None` for a float lane, which folds nothing.
    fn size(self) -> Option<usize> {
        let (width, _) = crate::scalar::integer_type(self.lane, LANE_TARGET)?;
        usize::try_from(width / 8).ok()
    }

    fn signed(self) -> bool {
        crate::scalar::integer_type(self.lane, LANE_TARGET).is_some_and(|(_, s)| s)
    }
}

/// An operand: a known vector's bytes, or a known scalar's bits.
#[derive(Clone, Copy)]
pub enum Arg<'a> {
    Vector(&'a [u8]),
    Scalar(u64),
}

/// A result: a vector's bytes, or a scalar's bits.
pub enum Out {
    Vector(Vec<u8>),
    Scalar(u64),
}

/// Lane `k` of `bytes`, `size` bytes wide, zero-extended.
fn get(bytes: &[u8], size: usize, k: usize) -> u64 {
    let mut word = [0u8; 8];
    word[..size].copy_from_slice(&bytes[k * size..(k + 1) * size]);
    u64::from_le_bytes(word)
}

fn put(out: &mut Vec<u8>, size: usize, bits: u64) {
    out.extend_from_slice(&bits.to_le_bytes()[..size]);
}

/// `bits` of a `size`-byte lane read as signed.
fn signed(bits: u64, size: usize) -> i64 {
    let shift = 64 - bits_of(size);
    (bits << shift).cast_signed() >> shift
}

fn lane_mask(size: usize) -> u64 {
    u64::MAX >> (64 - bits_of(size))
}

/// The bit width of a `size`-byte lane, 8 to 64.
fn bits_of(size: usize) -> u32 {
    8 * u32::try_from(size).unwrap_or(8)
}

/// Lane-wise `op` of a `Prim` whose first operand has lanes `s` and whose
/// result has lanes `r`; `None` where it is not folded (a float lane, a
/// division, a conversion).
#[must_use]
pub fn prim(op: PrimOp, s: Shape, r: Shape, args: &[Arg<'_>]) -> Option<Vec<u8>> {
    let size = s.size()?;
    let n = s.lanes as usize;
    let vector = |k: usize| match args.get(k) {
        Some(Arg::Vector(v)) if v.len() == n * size => Some(*v),
        _ => None,
    };
    let x = vector(0)?;
    let m = lane_mask(size);
    let unary = |f: &dyn Fn(u64) -> u64| {
        let mut out = Vec::with_capacity(n * size);
        (0..n).for_each(|k| put(&mut out, size, f(get(x, size, k)) & m));
        out
    };
    match (op, args.len()) {
        (PrimOp::Not, 1) => Some(unary(&|a| !a)),
        (PrimOp::Neg, 1) if !s.mask => Some(unary(&|a| a.wrapping_neg())),
        // `v << n`, `v >> n`: the count is a scalar, modulo the width.
        (PrimOp::Shl | PrimOp::Shr, 2) if !s.mask => {
            let Some(Arg::Scalar(count)) = args.get(1) else {
                return None;
            };
            let c = u32::try_from(*count % u64::from(bits_of(size))).ok()?;
            Some(unary(&|a| match op {
                PrimOp::Shl => a << c,
                _ if s.signed() => (signed(a, size) >> c).cast_unsigned(),
                _ => a >> c,
            }))
        }
        (_, 2) => binary(op, s, r, x, vector(1)?),
        _ => None,
    }
}

/// Lane-wise binary `op` of [`prim`] on vectors `x` and `y` of lanes `s`.
fn binary(op: PrimOp, s: Shape, r: Shape, x: &[u8], y: &[u8]) -> Option<Vec<u8>> {
    let size = s.size()?;
    let n = s.lanes as usize;
    let mut out = Vec::with_capacity(n * size);
    if s.mask && !matches!(op, PrimOp::BitAnd | PrimOp::BitOr | PrimOp::BitXor) {
        return None;
    }
    let rsize = if r.mask { r.size()? } else { size };
    let wide = |bits: u64| {
        if s.signed() {
            i128::from(signed(bits, size))
        } else {
            i128::from(bits)
        }
    };
    // The lane type's range, for the saturating operations.
    let width = 8 * u32::try_from(size).ok()?;
    let (least, most) = if s.signed() {
        (-(1_i128 << (width - 1)), (1_i128 << (width - 1)) - 1)
    } else {
        (0, (1_i128 << width) - 1)
    };
    let saturate = |exact: i128| u64::try_from(exact.clamp(least, most).rem_euclid(1 << 64)).ok();
    let mask = |t: bool| if t { u64::MAX } else { 0 };
    for k in 0..n {
        let (a, b) = (get(x, size, k), get(y, size, k));
        let less = wide(a) < wide(b);
        let bits = match op {
            PrimOp::Add => a.wrapping_add(b),
            PrimOp::Sub => a.wrapping_sub(b),
            PrimOp::Mul => a.wrapping_mul(b),
            PrimOp::BitAnd => a & b,
            PrimOp::BitOr => a | b,
            PrimOp::BitXor => a ^ b,
            PrimOp::Min => [a, b][usize::from(!less)],
            PrimOp::Max => [b, a][usize::from(!less)],
            PrimOp::SatAdd => saturate(wide(a) + wide(b))?,
            PrimOp::SatSub => saturate(wide(a) - wide(b))?,
            PrimOp::Eq => mask(a == b),
            PrimOp::Ne => mask(a != b),
            PrimOp::Lt => mask(less),
            PrimOp::Ge => mask(!less),
            PrimOp::Gt => mask(a != b && !less),
            PrimOp::Le => mask(a == b || less),
            _ => return None,
        };
        put(&mut out, rsize, bits & lane_mask(rsize));
    }
    Some(out)
}

/// `Vector` operation `op` of result lanes `r` (`None` for a scalar
/// result) on operands of lanes `shapes`; `None` where it is not folded
/// (memory, a lane index out of range, a float lane).
#[must_use]
pub fn vector(
    op: VecOp,
    r: Option<Shape>,
    shapes: &[Option<Shape>],
    args: &[Arg<'_>],
) -> Option<Out> {
    let scalar = |k: usize| match args.get(k) {
        Some(Arg::Scalar(bits)) => Some(*bits),
        _ => None,
    };
    let vector = |k: usize| {
        let s = (*shapes.get(k)?)?;
        match args.get(k) {
            Some(Arg::Vector(v)) if v.len() == s.lanes as usize * s.size()? => Some((s, *v)),
            _ => None,
        }
    };
    let lanes = |r: Shape, f: &dyn Fn(usize) -> Option<u64>| {
        let size = r.size()?;
        let mut out = Vec::with_capacity(r.lanes as usize * size);
        for k in 0..r.lanes as usize {
            put(&mut out, size, f(k)? & lane_mask(size));
        }
        Some(Out::Vector(out))
    };
    let set = |s: Shape, v: &[u8], k: usize| s.size().is_some_and(|size| get(v, size, k) != 0);
    let scalar_lane = |s: Shape, bits: u64| {
        crate::scalar::integer_type(s.lane, LANE_TARGET)?;
        let size = s.size()?;
        Some(if s.signed() {
            signed(bits, size).cast_unsigned()
        } else {
            bits
        })
    };
    match op {
        VecOp::Const => lanes(r?, &|k| scalar(k)),
        VecOp::Splat if !r?.mask => lanes(r?, &|_| scalar(0)),
        VecOp::MaskSplat => lanes(r?, &|_| Some(if scalar(0)? != 0 { u64::MAX } else { 0 })),
        VecOp::WithLane => {
            let ((s, v), at, x) = (vector(0)?, scalar(1)?, scalar(2)?);
            let x = if s.mask && x != 0 { u64::MAX } else { x };
            (at < u64::from(s.lanes)).then(|| {
                lanes(s, &|k| {
                    Some(if k as u64 == at {
                        x
                    } else {
                        get(v, s.size()?, k)
                    })
                })
            })?
        }
        VecOp::Lane | VecOp::Test => {
            let ((s, v), at) = (vector(0)?, scalar(1)?);
            let at = usize::try_from(at)
                .ok()
                .filter(|&at| at < s.lanes as usize)?;
            let bits = get(v, s.size()?, at);
            if op == VecOp::Test {
                return Some(Out::Scalar(u64::from(bits != 0)));
            }
            Some(Out::Scalar(scalar_lane(s, bits)?))
        }
        VecOp::Bitcast => {
            let ((_, v), r) = (vector(0)?, r?);
            (v.len() == r.lanes as usize * r.size()?).then(|| Out::Vector(v.to_vec()))
        }
        VecOp::Lookup16 => {
            let ((t, table), (_, index)) = (vector(0)?, vector(1)?);
            (t.size()? == 1 && table.len() == 16).then(|| {
                Out::Vector(
                    index
                        .iter()
                        .map(|&k| table.get(usize::from(k)).copied().unwrap_or(0))
                        .collect(),
                )
            })
        }
        VecOp::Reverse => {
            let (s, v) = vector(0)?;
            let n = s.lanes as usize;
            lanes(s, &|k| Some(get(v, s.size()?, n - 1 - k)))
        }
        VecOp::Any | VecOp::All | VecOp::ToBitmask | VecOp::Count => {
            let (s, v) = vector(0)?;
            let bits = (0..s.lanes as usize).fold(0u64, |m, k| m | u64::from(set(s, v, k)) << k);
            let n = s.lanes;
            Some(Out::Scalar(match op {
                VecOp::Any => u64::from(bits != 0),
                VecOp::All => u64::from(bits.count_ones() == n),
                VecOp::Count => u64::from(bits.count_ones()),
                _ => bits,
            }))
        }
        VecOp::FirstN => {
            let count = scalar(0)?;
            lanes(r?, &|k| Some(if (k as u64) < count { u64::MAX } else { 0 }))
        }
        VecOp::CastMask => {
            let (s, v) = vector(0)?;
            lanes(r?, &|k| Some(if set(s, v, k) { u64::MAX } else { 0 }))
        }
        VecOp::ReduceSum | VecOp::ReduceMin | VecOp::ReduceMax => {
            let (s, v) = vector(0)?;
            let size = s.size()?;
            let all = (0..s.lanes as usize).map(|k| get(v, size, k));
            let key = |b: &u64| {
                if s.signed() {
                    i128::from(signed(*b, size))
                } else {
                    i128::from(*b)
                }
            };
            let bits = match op {
                VecOp::ReduceSum => all.fold(0u64, u64::wrapping_add),
                VecOp::ReduceMin => all.min_by_key(key)?,
                _ => all.max_by_key(key)?,
            };
            Some(Out::Scalar(scalar_lane(s, bits & lane_mask(size))?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const U8X4: Shape = Shape {
        lane: Prim::U8,
        lanes: 4,
        mask: false,
    };
    const I8X4: Shape = Shape {
        lane: Prim::I8,
        ..U8X4
    };
    const MASK: Shape = Shape { mask: true, ..U8X4 };

    #[test]
    fn lanes_follow_std_simd_rules() {
        let x = [0x81_u8, 2, 200, 7];
        let v = Arg::Vector(&x);
        // `std-simd.shift`: the count is taken modulo the lane width.
        assert_eq!(
            prim(PrimOp::Shr, U8X4, U8X4, &[v, Arg::Scalar(9)]),
            Some(vec![0x40, 1, 100, 3])
        );
        assert_eq!(
            prim(PrimOp::Shr, I8X4, I8X4, &[v, Arg::Scalar(1)]),
            Some(vec![0xc0, 1, 0xe4, 3])
        );
        // `std-simd.arith.wrap` and saturation.
        let y = [0x80_u8, 255, 100, 1];
        let w = Arg::Vector(&y);
        assert_eq!(
            prim(PrimOp::Add, U8X4, U8X4, &[v, w]),
            Some(vec![1, 1, 44, 8])
        );
        assert_eq!(
            prim(PrimOp::SatAdd, U8X4, U8X4, &[v, w]),
            Some(vec![255, 255, 255, 8])
        );
        assert_eq!(
            prim(PrimOp::SatSub, I8X4, I8X4, &[v, w]),
            Some(vec![1, 3, 0x80, 6])
        );
        // Signed and unsigned compares differ on the high bit.
        assert_eq!(
            prim(PrimOp::Lt, U8X4, MASK, &[v, w]),
            Some(vec![0, 255, 0, 0])
        );
        assert_eq!(
            prim(PrimOp::Lt, I8X4, MASK, &[v, w]),
            Some(vec![0, 0, 255, 0])
        );
        // `std-simd.lookup16`: an index from 16 gives zero.
        let table: Vec<u8> = (100..116).collect();
        let index = [3_u8, 16, 15, 255];
        let s16 = Shape { lanes: 16, ..U8X4 };
        let out = vector(
            VecOp::Lookup16,
            Some(U8X4),
            &[Some(s16), Some(U8X4)],
            &[Arg::Vector(&table), Arg::Vector(&index)],
        );
        assert!(matches!(out, Some(Out::Vector(b)) if b == [103, 0, 115, 0]));
        // A lane index out of range folds nothing; a bitmask reads masks.
        let lane = vector(VecOp::Lane, None, &[Some(U8X4), None], &[v, Arg::Scalar(4)]);
        assert!(lane.is_none());
        let m = [255_u8, 0, 255, 255];
        let bits = vector(VecOp::ToBitmask, None, &[Some(MASK)], &[Arg::Vector(&m)]);
        assert!(matches!(bits, Some(Out::Scalar(0b1101))));
    }
}
