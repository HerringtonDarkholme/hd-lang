//! `std.simd` vectors in SIMD128 (docs/compiler/lowering-catalog.md, SIMD): each
//! operation `hd_layout::simd_legalize` left is one table row, the same
//! instructions on each 16-byte register piece of its vector (its leaves,
//! `Repr::Vector`), or a fixed sequence on one piece. The backend decides
//! nothing: a dead lane never shows because the legalizer made every
//! result that could read one exact. Cost: per operation, its pieces'
//! instructions, at most 32 pieces.

use hd_base::{NotImplemented, Stage, StageResult};
use hd_layout::{Val, VectorShape};
use hd_tir::ir::{PrimOp, Ref, VecOp};
use hd_types::{Prim, Ty, TyData};
use wasm_encoder::BlockType;

use super::Em;
use crate::module::{HEAP, mem};
use crate::op::{Op as I, simd};

fn bug(what: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::Emit,
        format!("a vector operation with no SIMD128 row: {what}"),
    )
}

/// The lane width's index: 0 to 3 for 8 to 64 bits.
fn width(s: VectorShape) -> usize {
    match s.lane_bytes() {
        1 => 0,
        2 => 1,
        4 => 2,
        _ => 3,
    }
}

/// A `Simd` of float lanes' row in the `simd::F_*` tables: 0 for `f32`,
/// 1 for `f64`. A mask's lanes are integers.
fn float(s: VectorShape) -> Option<usize> {
    match s.lane {
        _ if s.mask => None,
        Prim::F32 => Some(0),
        Prim::F64 => Some(1),
        _ => None,
    }
}

/// The `splat` of a lane of `s`.
fn splat_code(s: VectorShape) -> u32 {
    float(s).map_or(simd::SPLAT + step(s), |f| simd::F_SPLAT[f])
}

/// Float lane-wise `op` on lanes `f` of `simd::F_*`: IEEE 754's
/// arithmetic, sign flip and compares; `None` for an integer-only one.
fn float_code(op: PrimOp, f: usize) -> Option<u32> {
    use PrimOp::{Add, Div, Eq, Ge, Gt, Le, Lt, Max, Min, Mul, Ne, Sub};
    let at =
        |ops: &[PrimOp]| (ops.iter().position(|&p| p == op)).and_then(|k| u32::try_from(k).ok());
    if op == PrimOp::Neg {
        return Some(simd::F_NEG[f]);
    }
    (at(&[Eq, Ne, Lt, Gt, Le, Ge]).map(|k| simd::F_EQ[f] + k))
        .or_else(|| at(&[Add, Sub, Mul, Div, Min, Max]).map(|k| simd::F_ADD[f] + k))
}

/// `width` as an opcode offset.
fn step(s: VectorShape) -> u32 {
    s.lane_bytes().trailing_zeros()
}

/// The 16 bytes of `bytes` (zero past them) as `v128.const`.
fn konst(bytes: &[u8]) -> I {
    let mut word = [0u8; 16];
    word[..bytes.len().min(16)].copy_from_slice(&bytes[..bytes.len().min(16)]);
    let half = |k: usize| u64::from_le_bytes(std::array::from_fn(|b| word[k + b]));
    I::V128Const(half(0), half(8))
}

/// `i8x16.shuffle` of byte indices `pick` (0 to 31: the first operand's
/// bytes, then the second's).
fn shuffle(pick: impl Fn(u32) -> u32) -> I {
    let bytes: Vec<u8> = (0..16)
        .map(|b| u8::try_from(pick(b) & 31).unwrap_or(0))
        .collect();
    match konst(&bytes) {
        I::V128Const(lo, hi) => I::I8x16Shuffle(lo, hi),
        other => other,
    }
}

impl Em<'_, '_, '_> {
    fn shape_of(&self, t: Ty) -> StageResult<VectorShape> {
        hd_layout::vector_shape(self.pool(), self.env(), t)
            .unwrap_or_else(|| Err(bug("a vector of no vector type")))
    }

    /// The constant index `r`, if it is one.
    fn index_const(&self, r: u32) -> Option<u32> {
        (r & Ref::CONST_BIT != 0)
            .then(|| self.b.consts[(r & !Ref::CONST_BIT) as usize].1)
            .and_then(|bits| u32::try_from(bits).ok())
    }

    /// `Vector` instruction `i` of operation word `op` on operand record
    /// `rec`.
    pub(super) fn vector(&mut self, i: u32, op: u32, rec: u32) -> StageResult<()> {
        // A proof cleared the check of a load, store or lane index.
        let checked = !VecOp::unchecked(op);
        let op = VecOp::from_u32(op).ok_or_else(|| bug("an unknown operation"))?;
        let args = self.rec(rec);
        let t = self.ty(i);
        let arg = |k: usize| args.get(k).copied().ok_or_else(|| bug("a missing operand"));
        let at = self.ty_of(arg(0).unwrap_or(hd_tir::ir::NONE));
        match op {
            VecOp::Const => {
                let s = self.shape_of(t)?;
                let size = s.lane_bytes() as usize;
                let mut bytes = Vec::with_capacity(args.len() * size);
                for &r in &args {
                    let (ty, mut bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
                    // An `f32` literal's constant holds its `f64` bits.
                    if s.lane == Prim::F32
                        && let Some(I::F32Const(v)) = self.scalar_ops(ty, bits)?.concat().first()
                    {
                        bits = u64::from(v.bits());
                    }
                    bytes.extend(bits.to_le_bytes().into_iter().take(size));
                }
                for piece in bytes.chunks(16) {
                    self.f.op(konst(piece));
                }
            }
            VecOp::Splat | VecOp::MaskSplat => {
                let s = self.shape_of(t)?;
                for _ in 0..s.pieces().0 {
                    self.comp(arg(0)?, 0)?;
                    if op == VecOp::MaskSplat {
                        self.mask_lane(s);
                    }
                    self.f.op(I::Simd(splat_code(s), 0));
                }
            }
            VecOp::Bitcast | VecOp::Join => {
                for &r in &args {
                    for k in 0..self.vals(self.ty_of(r))?.len() {
                        self.comp(r, k)?;
                    }
                }
            }
            VecOp::Piece => {
                let k = self
                    .index_const(arg(1)?)
                    .ok_or_else(|| bug("a piece of no constant"))?;
                self.comp(arg(0)?, k as usize)?;
            }
            VecOp::Lane | VecOp::Test => return self.lane(i, op, arg(0)?, arg(1)?, at, checked),
            VecOp::WithLane => {
                return self.with_lane(i, arg(0)?, arg(1)?, arg(2)?, t, checked);
            }
            VecOp::Load | VecOp::LoadStr | VecOp::Store => {
                return self.vector_memory(i, op, &args, checked);
            }
            VecOp::Lookup16 | VecOp::SwizzleDyn => {
                let (s, table) = (self.shape_of(t)?, op == VecOp::Lookup16);
                for k in 0..s.pieces().0 as usize {
                    self.comp(arg(0)?, if table { 0 } else { k })?;
                    self.comp(arg(1)?, k)?;
                    self.f.op(I::Simd(simd::SWIZZLE, 0));
                }
            }
            VecOp::Reverse => {
                let s = self.shape_of(t)?;
                let (n, size) = (s.lanes.min(s.pieces().1), s.lane_bytes());
                self.comp(arg(0)?, 0)?;
                self.comp(arg(0)?, 0)?;
                self.f.op(shuffle(|b| {
                    (n - 1).saturating_sub(b / size) * size + b % size
                }));
            }
            VecOp::Interleave => {
                let s = self.shape_of(at)?;
                let (n, size) = (s.lanes.min(s.pieces().1), s.lane_bytes());
                for base in [0, n] {
                    self.comp(arg(0)?, 0)?;
                    self.comp(arg(1)?, 0)?;
                    // Lane `j` of the zip's 2N lanes from `base`: the
                    // first vector's lane `pos / 2` when `pos` is even.
                    self.f.op(shuffle(|b| {
                        let pos = base + b / size;
                        16 * (pos % 2) + (pos / 2) * size + b % size
                    }));
                }
            }
            VecOp::Any | VecOp::All | VecOp::ToBitmask => {
                let s = self.shape_of(at)?;
                self.comp(arg(0)?, 0)?;
                let w = width(s);
                self.f.op(I::Simd(
                    match op {
                        VecOp::Any => simd::ANY_TRUE,
                        VecOp::All => simd::ALL_TRUE[w],
                        _ => simd::BITMASK[w],
                    },
                    0,
                ));
                if op == VecOp::ToBitmask {
                    self.f.op(I::I64ExtendI32U);
                }
            }
            VecOp::Count => {
                // A `usize`: the address class.
                self.comp(arg(0)?, 0)?;
                self.f.op(I::I64Popcnt);
                self.f.addr_from_i64();
            }
            VecOp::FirstSet => return self.first_set(i, arg(0)?, t),
            VecOp::FirstN => {
                let s = self.shape_of(t)?;
                let (p, k) = s.pieces();
                // `min(count, N)`, of the `usize` count's address class,
                // fits every lane type as a signed lane, and an `i32`.
                let p_class = self.f.ptr();
                let wide = self.f.local(p_class);
                self.comp(arg(0)?, 0)?;
                self.f.set(wide);
                self.f.get(wide);
                self.f.addr_const(u64::from(s.lanes));
                self.f.get(wide);
                self.f.addr_const(u64::from(s.lanes));
                self.f.addr(I::I32LtU);
                self.f.op(I::Select);
                self.f.narrow_addr();
                let c = if p_class == Val::I32 {
                    wide
                } else {
                    self.f.local(Val::I32)
                };
                self.f.set(c);
                for piece in 0..p {
                    self.f.get(c);
                    self.splat_lane(s);
                    self.f.op(Self::iota(s, piece * k));
                    self.compare(PrimOp::Gt, s, true)?;
                }
            }
            VecOp::CastMask => {
                let (from, to) = (self.shape_of(at)?, self.shape_of(t)?);
                for j in 0..to.pieces().0 {
                    self.cast_piece(arg(0)?, from, width(to), j, None)?;
                }
            }
            VecOp::SumPairs => {
                let s = self.shape_of(at)?;
                self.comp(arg(0)?, 0)?;
                self.f.op(I::Simd(simd::EXTADD_PAIRWISE_U[width(s)], 0));
            }
            VecOp::Widen => {
                for code in [0x89, 0x8a] {
                    self.comp(arg(0)?, 0)?;
                    self.f.op(I::Simd(code, 0));
                }
            }
            VecOp::DotPairs => {
                self.comp(arg(0)?, 0)?;
                self.comp(arg(1)?, 0)?;
                self.f.op(I::Simd(simd::DOT_I16X8_S, 0));
            }
            VecOp::ReduceSum | VecOp::ReduceMin | VecOp::ReduceMax | VecOp::SetLanes => {
                // ruled out: `simd_legalize` rewrites each of these.
                return Err(bug(op.key()));
            }
        }
        self.store(i)
    }

    /// The bool on the stack as a mask lane of `s`: 0 or all ones.
    fn mask_lane(&mut self, s: VectorShape) {
        if s.lane_bytes() == 8 {
            self.f.op(I::I64ExtendI32U);
            self.f.op(I::I64Const(-1));
            self.f.op(I::I64Mul);
        } else {
            self.f.op(I::I32Const(-1));
            self.f.op(I::I32Mul);
        }
    }

    /// The `i32` lane index on the stack, splatted to `s`'s lanes.
    fn splat_lane(&mut self, s: VectorShape) {
        if s.lane_bytes() == 8 {
            self.f.op(I::I64ExtendI32U);
        }
        self.f.op(I::Simd(simd::SPLAT + step(s), 0));
    }

    /// The lane indices `from, from + 1, ...` in `s`'s lanes.
    fn iota(s: VectorShape, from: u32) -> I {
        let size = s.lane_bytes() as usize;
        let bytes: Vec<u8> = (0..16 / size)
            .flat_map(|l| {
                (u64::from(from) + l as u64)
                    .to_le_bytes()
                    .into_iter()
                    .take(size)
            })
            .collect();
        konst(&bytes)
    }

    /// The lane-wise compare `op` of two pieces of `s` on the stack.
    fn compare(&mut self, op: PrimOp, s: VectorShape, signed: bool) -> StageResult<()> {
        let w = width(s);
        let code = if w == 3 {
            let at = match (op, signed) {
                (PrimOp::Eq, _) => 0,
                (PrimOp::Ne, _) => 1,
                (PrimOp::Lt, true) => 2,
                (PrimOp::Gt, true) => 3,
                (PrimOp::Le, true) => 4,
                (PrimOp::Ge, true) => 5,
                // ruled out: `simd_legalize` flips an unsigned one's sign bits.
                _ => return Err(bug("an unsigned 64-bit compare")),
            };
            simd::I64_EQ + at
        } else {
            let at = match op {
                PrimOp::Eq => 0,
                PrimOp::Ne => 1,
                PrimOp::Lt => 2,
                PrimOp::Gt => 4,
                PrimOp::Le => 6,
                _ => 8,
            };
            let base = [simd::I8_EQ, simd::I16_EQ, simd::I32_EQ][w];
            base + at + u32::from(!signed && at > 1)
        };
        self.f.op(I::Simd(code, 0));
        Ok(())
    }

    /// Lane-wise `Prim` instruction `i` on integer vector operands: per
    /// piece, after `simd_legalize` wrote the Wasm table's sequences.
    pub(super) fn vector_prim(&mut self, i: u32, op: PrimOp, ops: &[u32]) -> StageResult<()> {
        let x = ops
            .first()
            .copied()
            .ok_or_else(|| bug("a missing operand"))?;
        let s = self.shape_of(self.ty_of(x))?;
        let w = width(s);
        let signed = matches!(s.lane, Prim::I8 | Prim::I16 | Prim::I32 | Prim::I64);
        if op == PrimOp::Conv {
            let to = self.shape_of(self.ty(i))?;
            if s.lane.is_float() || to.lane.is_float() {
                return self.float_cast(i, x, s, to);
            }
            for j in 0..to.pieces().0 {
                if width(to) == w {
                    self.comp(x, j as usize)?;
                } else {
                    self.cast_piece(x, s, width(to), j, Some(!signed))?;
                }
            }
            return self.store(i);
        }
        // `select(mask, if_true, if_false)` is `bitselect(if_true, if_false, mask)`.
        let mut order = ops.to_vec();
        if op == PrimOp::Select {
            order.rotate_left(1);
        }
        let unsigned = u32::from(!signed);
        for k in 0..s.pieces().0 as usize {
            for &r in &order {
                let scalar =
                    hd_layout::vector_shape(self.pool(), self.env(), self.ty_of(r)).is_none();
                self.comp(r, if scalar { 0 } else { k })?;
            }
            if let Some(f) = float(s) {
                let code = float_code(op, f).ok_or_else(|| bug("a float lane-wise operator"))?;
                self.f.op(I::Simd(code, 0));
                continue;
            }
            let code = match op {
                PrimOp::Add => simd::ADD[w],
                PrimOp::Sub => simd::SUB[w],
                PrimOp::Mul => simd::MUL[w].ok_or_else(|| bug("an 8-bit multiply"))?,
                PrimOp::BitAnd => simd::AND,
                PrimOp::BitOr => simd::OR,
                PrimOp::BitXor => simd::XOR,
                PrimOp::Not => simd::NOT,
                PrimOp::Neg => simd::NEG[w],
                PrimOp::Shl => simd::SHL[w],
                PrimOp::Shr if signed => simd::SHR_S[w],
                PrimOp::Shr => simd::SHR_U[w],
                PrimOp::Select => simd::BITSELECT,
                // `min_s min_u max_s max_u`, below 64 bits.
                PrimOp::Min | PrimOp::Max if w < 3 => {
                    [0x76, 0x96, 0xb6][w] + 2 * u32::from(op == PrimOp::Max) + unsigned
                }
                // `add_sat_s add_sat_u`, `sub_sat_s sub_sat_u`, below 32 bits.
                PrimOp::SatAdd if w < 2 => [0x6f, 0x8f][w] + unsigned,
                PrimOp::SatSub if w < 2 => [0x72, 0x92][w] + unsigned,
                PrimOp::Eq | PrimOp::Ne | PrimOp::Lt | PrimOp::Le | PrimOp::Gt | PrimOp::Ge => {
                    self.compare(op, s, signed)?;
                    continue;
                }
                _ => return Err(bug("a lane-wise operator")),
            };
            self.f.op(I::Simd(code, 0));
        }
        self.store(i)
    }

    /// `lane` (`test`) `index` of vector `v` of type `t`: a bounds check
    /// unless the index is a constant below `N`, then the lane's extract,
    /// or a byte swizzle per piece that brings it to lane 0.
    fn lane(
        &mut self,
        i: u32,
        op: VecOp,
        v: u32,
        index: u32,
        t: Ty,
        checked: bool,
    ) -> StageResult<()> {
        let s = self.shape_of(t)?;
        let (p, k) = s.pieces();
        let size = s.lane_bytes();
        let fixed = self.index_const(index).filter(|&c| c < s.lanes);
        let lane = if let Some(c) = fixed {
            self.comp(v, (c / k) as usize)?;
            c % k
        } else {
            let ix = self.lane_index(index, s.lanes, checked)?;
            for piece in 0..p {
                self.comp(v, piece as usize)?;
                // Byte `b` of the lane, from piece `piece`: past 15, zero.
                self.f.get(ix);
                self.f.u32(size.trailing_zeros());
                self.f.op(I::I32Shl);
                if p > 1 {
                    let at = self.f.local(Val::I32);
                    self.f.u32(16 * piece);
                    self.f.op(I::I32Sub);
                    self.f.set(at);
                    // Past this piece: 128, which stays past 15 below.
                    self.f.i32(128);
                    self.f.get(at);
                    self.f.get(at);
                    self.f.u32(16);
                    self.f.op(I::I32GeU);
                    self.f.op(I::Select);
                }
                self.f.op(I::Simd(simd::SPLAT, 0));
                let within: Vec<u8> = (0..16)
                    .map(|b| u8::try_from(b % size).unwrap_or(0))
                    .collect();
                self.f.op(konst(&within));
                self.f.op(I::Simd(simd::ADD[0], 0));
                self.f.op(I::Simd(simd::SWIZZLE, 0));
                if piece > 0 {
                    self.f.op(I::Simd(simd::OR, 0));
                }
            }
            0
        };
        if op == VecOp::Test {
            // A mask lane is 0 or all ones: its low byte says which.
            self.f.op(I::Simd(simd::I8_EXTRACT_U, lane * size));
            self.f.i32(1);
            self.f.op(I::I32And);
        } else if let Some(f) = float(s) {
            self.f.op(I::Simd(simd::F_EXTRACT[f], lane));
        } else {
            let signed = matches!(s.lane, Prim::I8 | Prim::I16);
            let code = match width(s) {
                0 => simd::I8_EXTRACT_U - u32::from(signed),
                1 => simd::I16_EXTRACT_U - u32::from(signed),
                2 => simd::I32_EXTRACT,
                _ => simd::I64_EXTRACT,
            };
            self.f.op(I::Simd(code, lane));
        }
        self.store(i)
    }

    /// An `i32` local holding the `usize` index `r`, checked below `n`
    /// (`index-out-of-bounds`) in its address class. Below `n`, at most
    /// 64 lanes, it fits an `i32`; unchecked, a proof put it there.
    fn lane_index(&mut self, r: u32, n: u32, checked: bool) -> StageResult<u32> {
        let p = self.f.ptr();
        let ix = self.f.local(p);
        self.comp(r, 0)?;
        self.f.set(ix);
        if checked {
            self.f.get(ix);
            self.f.addr_const(u64::from(n));
            self.f.addr(I::I32GeU);
            self.trap_if("index-out-of-bounds: vector lane out of bounds");
        }
        if p == Val::I32 {
            return Ok(ix);
        }
        let narrow = self.f.local(Val::I32);
        self.f.get(ix);
        self.f.narrow_addr();
        self.f.set(narrow);
        Ok(narrow)
    }

    /// `with_lane(v, index, x)` of type `t`: `replace_lane` at a constant
    /// index, else per piece a `bitselect` of `x` where the lane indices
    /// equal `index`.
    fn with_lane(
        &mut self,
        i: u32,
        v: u32,
        index: u32,
        x: u32,
        t: Ty,
        checked: bool,
    ) -> StageResult<()> {
        let s = self.shape_of(t)?;
        let (p, k) = s.pieces();
        let w = width(s);
        let push_x = |em: &mut Self| -> StageResult<()> {
            em.comp(x, 0)?;
            if s.mask {
                em.mask_lane(s);
            }
            Ok(())
        };
        let replace = float(s).map_or(
            [
                simd::I8_REPLACE,
                simd::I16_REPLACE,
                simd::I32_REPLACE,
                simd::I64_REPLACE,
            ][w],
            |f| simd::F_REPLACE[f],
        );
        if let Some(c) = self.index_const(index).filter(|&c| c < s.lanes) {
            for piece in 0..p {
                self.comp(v, piece as usize)?;
                if piece == c / k {
                    push_x(self)?;
                    self.f.op(I::Simd(replace, c % k));
                }
            }
            return self.store(i);
        }
        let ix = self.lane_index(index, s.lanes, checked)?;
        let splat = splat_code(s);
        for piece in 0..p {
            push_x(self)?;
            self.f.op(I::Simd(splat, 0));
            self.comp(v, piece as usize)?;
            self.f.op(Self::iota(s, piece * k));
            self.f.get(ix);
            self.splat_lane(s);
            self.compare(PrimOp::Eq, s, true)?;
            self.f.op(I::Simd(simd::BITSELECT, 0));
        }
        self.store(i)
    }

    /// `load`, `load_str` or `store`: the bounds check
    /// `at <= len && N <= len - at`, then each piece at its offset.
    fn vector_memory(&mut self, i: u32, op: VecOp, args: &[u32], checked: bool) -> StageResult<()> {
        let store = op == VecOp::Store;
        let (list, at) = if store {
            (args[1], args[2])
        } else {
            (args[0], args[1])
        };
        let vt = if store {
            self.ty_of(args[0])
        } else {
            self.ty(i)
        };
        let s = self.shape_of(vt)?;
        let p = self.f.ptr();
        let [base, len] = self.f.locals([p, p]);
        if op == VecOp::LoadStr {
            self.comp(list, 0)?;
            self.f.set(base);
            self.comp(list, 1)?;
            self.f.set(len);
        } else {
            let (data, count) = self.uniq_offsets(self.ty_of(list))?;
            for (local, off) in [(base, data), (len, count)] {
                self.comp(list, 0)?;
                self.f.addr_load(u64::from(off));
                self.f.set(local);
            }
        }
        let ix = self.f.local(p);
        self.comp(at, 0)?;
        self.f.set(ix);
        if checked {
            self.f.get(ix);
            self.f.get(len);
            self.f.addr(I::I32GtU);
            self.f.addr_const(u64::from(s.lanes));
            self.f.get(len);
            self.f.get(ix);
            self.f.addr(I::I32Sub);
            self.f.addr(I::I32GtU);
            self.f.op(I::I32Or);
            self.trap_if("index-out-of-bounds: vector load or store out of bounds");
        }
        self.f.get(base);
        self.f.get(ix);
        self.f
            .addr_const(u64::from(s.lane_bytes().trailing_zeros()));
        self.f.addr(I::I32Shl);
        self.f.addr(I::I32Add);
        self.f.set(base);
        let leaves = s.mem().leaves;
        for (k, leaf) in leaves.iter().enumerate() {
            self.f.get(base);
            let m = mem(HEAP, u64::from(leaf.offset), 0);
            if store {
                self.comp(args[0], k)?;
                self.f.op(I::SimdMem(simd::v128_store(leaf.bytes), m));
            } else {
                self.f.op(I::SimdMem(simd::v128_load(leaf.bytes), m));
            }
        }
        if store { Ok(()) } else { self.store(i) }
    }

    /// The offsets of a `List`'s element address and length, from the
    /// reference type `t` to it: its `buffer.ptr` and its `len`.
    fn uniq_offsets(&self, t: Ty) -> StageResult<(u32, u32)> {
        let TyData::Ref { inner, .. } = self.pool().get(t) else {
            return Err(bug("a vector memory operation on no reference"));
        };
        let record = |t: Ty| -> StageResult<(Box<[u32]>, Ty)> {
            let l = hd_layout::layout(self.pool(), self.env(), t)?;
            let hd_layout::layouts::Fields::Record { offsets, .. } = &l.fields else {
                return Err(bug("a `List` of no fields"));
            };
            Ok((offsets.clone(), t))
        };
        let (list, _) = record(inner)?;
        let TyData::Adt(id, targs) = self.pool().get(inner) else {
            return Err(bug("a `List` of no fields"));
        };
        let buffer = hd_mono::layout::product_fields(self.pool(), self.env(), id, targs)
            .first()
            .copied()
            .ok_or_else(|| bug("a `List` of no buffer"))?;
        let (buf, _) = record(buffer)?;
        Ok((list[0] + buf[0], list[1]))
    }

    /// `first_set` of the `u64` bitmask `bits`: `None` when it is zero,
    /// else `Some(ctz)`.
    fn first_set(&mut self, i: u32, bits: u32, t: Ty) -> StageResult<()> {
        // `Some`'s `usize`: the address class.
        let at = self.f.local(self.f.ptr());
        let none = (self.variant_tys(t).iter())
            .position(Vec::is_empty)
            .ok_or_else(|| bug("an option of no `None`"))?;
        self.comp(bits, 0)?;
        self.f.op(I::I64Ctz);
        self.f.addr_from_i64();
        self.f.set(at);
        self.comp(bits, 0)?;
        self.f.op(I::I64Eqz);
        self.f.op(I::If(BlockType::Empty));
        self.variant(i, u32::try_from(none).unwrap_or(0), &[], true)?;
        self.f.op(I::Else);
        let some = super::value::Src::Locals(vec![at]);
        self.variant(i, u32::from(none == 0), &[some], true)?;
        self.f.op(I::End);
        Ok(())
    }

    /// Lane-wise `cast` `i` of `x`, shape `s`, to shape `to`, with a float
    /// side, per result piece: at one width, `trunc_sat` or `convert`
    /// (`simd_legalize` sends only `i32` and `u32` here); to twice the
    /// width, `promote_low` or `convert_low` of a source piece's low or
    /// high half; to half, `demote` or `trunc_sat_*_zero` of two source
    /// pieces, their low halves joined by a shuffle.
    fn float_cast(&mut self, i: u32, x: u32, s: VectorShape, to: VectorShape) -> StageResult<()> {
        let (from, into) = (s.lane_bytes(), to.lane_bytes());
        let wide = |b: u32| if b == 8 { 4 } else { 0 };
        let code = match (s.lane.is_float(), to.lane.is_float()) {
            _ if s.lane == to.lane => None,
            (true, true) if from == 8 => Some(simd::DEMOTE_F64_ZERO),
            (true, true) => Some(simd::PROMOTE_LOW_F32),
            (true, false) => {
                Some(simd::TRUNC_SAT_F32_S + wide(from) + u32::from(to.lane.is_unsigned()))
            }
            _ => Some(simd::TRUNC_SAT_F32_S + 2 + wide(into) + u32::from(s.lane.is_unsigned())),
        };
        let convert = |em: &mut Self| {
            if let Some(c) = code {
                em.f.op(I::Simd(c, 0));
            }
        };
        let src = s.pieces().0;
        for j in 0..to.pieces().0 {
            match into.cmp(&from) {
                std::cmp::Ordering::Greater => {
                    self.comp(x, (j / 2) as usize)?;
                    if j % 2 == 1 {
                        self.comp(x, (j / 2) as usize)?;
                        self.f.op(shuffle(|b| 8 + b % 8));
                    }
                    convert(self);
                }
                std::cmp::Ordering::Less => {
                    for k in [2 * j, 2 * j + 1].into_iter().filter(|&k| k < src) {
                        self.comp(x, k as usize)?;
                        convert(self);
                    }
                    if 2 * j + 1 < src {
                        self.f.op(shuffle(|b| b % 8 + 16 * (b / 8)));
                    }
                }
                std::cmp::Ordering::Equal => {
                    self.comp(x, j as usize)?;
                    convert(self);
                }
            }
        }
        self.store(i)
    }

    /// Piece `j` of a cast to lane width `to` of `m`, shape `from`: a
    /// `cast_mask` (`unsigned` none) or a lane-wise `cast` of `unsigned`
    /// source lanes. Each step twice as wide takes a half, sign-extended
    /// (zero-extended for a cast of unsigned lanes); each step half as wide
    /// packs two pieces: a mask by a signed pack, exact as its lanes are 0
    /// or -1, a value by its low bits, then an unsigned pack.
    fn cast_piece(
        &mut self,
        m: u32,
        from: VectorShape,
        to: usize,
        j: u32,
        unsigned: Option<bool>,
    ) -> StageResult<()> {
        let w = width(from);
        let pieces = from.pieces().0;
        if to >= w {
            // Lanes `j * K'` on, inside source piece `q`.
            let lanes = 16 >> to;
            let (q, mut off) = ((j * lanes) / (16 >> w), (j * lanes) % (16 >> w));
            self.comp(m, q.min(pieces - 1) as usize)?;
            for x in w..to {
                let half = (16 >> x) / 2;
                let high = off >= half;
                off -= if high { half } else { 0 };
                let zero = 2 * u32::from(unsigned == Some(true));
                self.f
                    .op(I::Simd(simd::EXTEND_LOW_S[x] + u32::from(high) + zero, 0));
            }
            return Ok(());
        }
        // Two pieces of the next wider width per piece.
        self.narrow_piece(m, from, to, j, unsigned.is_some())
    }

    fn narrow_piece(
        &mut self,
        m: u32,
        from: VectorShape,
        x: usize,
        j: u32,
        value: bool,
    ) -> StageResult<()> {
        let w = width(from);
        for half in 0..2 {
            let k = 2 * j + half;
            if x + 1 == w {
                if k < from.pieces().0 {
                    self.comp(m, k as usize)?;
                } else {
                    self.f.op(I::V128Const(0, 0));
                }
            } else {
                self.narrow_piece(m, from, x + 1, k, value)?;
            }
            if value && x < 2 {
                // The low bits of each lane, which the pack keeps.
                let low: Vec<u8> = (0..16)
                    .map(|b| if b % (2 << x) < (1 << x) { 0xff } else { 0 })
                    .collect();
                self.f.op(konst(&low));
                self.f.op(I::Simd(simd::AND, 0));
            }
        }
        self.f.op(match x {
            0 | 1 if value => I::Simd(simd::NARROW_S[x] + 1, 0),
            0 | 1 => I::Simd(simd::NARROW_S[x], 0),
            // 64 to 32 bits: the low half of each lane, a shuffle.
            _ => shuffle(|b| (b / 4) * 8 + b % 4),
        });
        Ok(())
    }
}
