//! `simd_legalize` (docs/compiler/lowering-catalog.md, SIMD
//! "Legalization"; the design record is in git history at d07db5771): the Wasm table's semantic
//! legalization of every `std.simd` vector operation of an instance body,
//! as plain TIR, after which a backend maps each operation to a fixed
//! sequence and decides nothing.
//!
//! The register form is one 16-byte piece per 16 bytes of the vector, or
//! one piece whose lanes past a narrower vector's are dead (`Repr::Vector`).
//! A piecewise operation, whose result piece `k` reads only operand piece
//! `k` (the memory operations, `splat`, constants, `bitcast`, `lookup16`,
//! `first_n`, `cast_mask`, a constant-index lane, and every lane-wise
//! `Prim`), is legal at any width: the backend repeats it per piece, as
//! LLVM's `SplitVectorOp` would. A cross-lane operation on more than one
//! piece, or one that would read a dead lane, becomes piece operations
//! here (`LegalizeVectorTypes`' split and widen, Cranelift's lowering of
//! the same operations for its 128-bit targets, with Binaryen's SIMD128
//! operations as the legal set):
//!
//! - `swizzle_dyn`: result piece `j` is the `or` over source pieces `s` of
//!   the byte swizzle by `indices - s * K`; an index outside the piece is
//!   raised past 15 first, which wider lanes and dead lanes need.
//! - `reverse`, `interleave`: one piece shuffle per piece, whose indices
//!   the backend makes from `N` on one piece.
//! - The reductions: the halves tree, over the pieces, then inside the
//!   one piece over its live lanes only; `min`/`max` as a compare and a
//!   select, a `u64` compare with the sign bits flipped.
//! - `any`, `all`: the pieces `or`-ed (`and`-ed), dead lanes made false
//!   (true).
//! - `to_bitmask`, `count`, `first_set`, `set_lanes`: each piece's bitmask
//!   shifted to its place, bits from `N` up cleared; the last three then
//!   read that `u64`.
//!
//! Cost: a body with no `Vector` instruction pays one scan of its tags.
//! Else, per operation, O(pieces) instructions, O(pieces^2) for
//! `swizzle_dyn`, at most 32 pieces (`Simd[u64, 64]`), and one splice of
//! the body.

use hd_base::{DefId, NotImplemented, Stage, StageResult};
use hd_mono::ProgramEnv;
use hd_tir::ir::{Body, NONE, Place, PlaceRoot, PrimOp, Proj, ReadMode, Ref, Tag, Topology, VecOp};
use hd_tir::own::{BatchInsert, insert_batch};
use hd_tir::replay::{Rec, pass};
use hd_types::{AdtId, ConstValue, InternPool, Prim, Ty, TyData};

use crate::{VectorShape, vector_shape};

/// What legalizing needs to know of the program.
pub struct Target<'a> {
    pub pool: &'a InternPool,
    pub env: &'a dyn ProgramEnv,
    /// `std.simd.Simd` and `std.simd.Mask`.
    pub simd: DefId,
    pub mask: DefId,
}

/// Legalizes `b`'s vector operations for Wasm SIMD128; the count of
/// instructions it added.
///
/// # Errors
/// A vector of no vector type, a `bitcast` between sizes, or a refused
/// splice.
pub fn simd_legalize(b: &mut Body, target: &Target<'_>) -> StageResult<usize> {
    let mut out = Ok(0);
    pass(
        || target.env.names(),
        "simd_legalize",
        b,
        |b, rec| {
            rec.given("simd", target.simd);
            rec.given("mask", target.mask);
            out = legalize(b, target, rec);
            out.as_ref().ok().copied()
        },
    );
    out
}

fn legalize(b: &mut Body, target: &Target<'_>, rec: &Rec<'_>) -> StageResult<usize> {
    let topo = Topology::new(b);
    let mut lz = Lz {
        t: target,
        rec,
        ins: Vec::new(),
        tys: Vec::new(),
        old: u32_of(b.len()),
        blk: 0,
        pos: 0,
        syn: b.syn[0],
    };
    for i in 0..b.len() {
        if !rec.ask("vector_at", i, || vector_at(b, target.pool, target.env, i)) {
            continue;
        }
        (lz.blk, lz.pos, lz.syn) = (topo.blk[i], topo.pos[i], b.syn[i]);
        if b.tags[i] == Tag::Prim {
            let args = b.record(b.data[i][1]).to_vec();
            lz.prim_one(b, i, &args)?;
        } else {
            lz.one(b, i)?;
        }
    }
    if !lz.ins.is_empty() {
        insert_batch(b, &topo, &lz.ins).map_err(|e| NotImplemented::bug(Stage::Emit, e))?;
    }
    crate::work::simd_inserts(lz.ins.len());
    Ok(lz.ins.len())
}

/// Whether instruction `i` of `b` is a vector operation at concrete
/// types: a `Vector`, or a `Prim` on a `std.simd` vector. A generic
/// body's owned form only summarizes it; its instances are legalized. One
/// type test per `Prim`.
#[must_use]
pub fn vector_at(b: &Body, pool: &InternPool, env: &dyn ProgramEnv, i: usize) -> bool {
    if !matches!(b.tags[i], Tag::Vector | Tag::Prim) {
        return false;
    }
    let t = match b.record(b.data[i][1]).first() {
        Some(&r) if r & Ref::CONST_BIT == 0 => b.ty[r as usize],
        _ => b.ty[i],
    };
    let vector = b.tags[i] == Tag::Vector
        || matches!(pool.get(t), TyData::Adt(AdtId::Declared(d), _) if env.vector(d).is_some());
    vector && !pool.has_param(t) && !pool.has_param(b.ty[i])
}

/// Constant `bits` of type `ty`, as a reference.
fn konst(b: &mut Body, ty: Ty, bits: u64) -> u32 {
    b.consts.push((ty, bits));
    (u32_of(b.consts.len()) - 1) | Ref::CONST_BIT
}

/// The least and the greatest value of an integer lane below 32 bits.
fn int_bounds(s: VectorShape) -> (i64, i64) {
    let bits = s.lane_bytes() * 8;
    if matches!(s.lane, Prim::I8 | Prim::I16) {
        (-(1 << (bits - 1)), (1 << (bits - 1)) - 1)
    } else {
        (0, (1 << bits) - 1)
    }
}

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The insertions before one instruction, and the types of all so far.
struct Lz<'a, 'p> {
    t: &'a Target<'a>,
    rec: &'a Rec<'p>,
    ins: Vec<BatchInsert>,
    tys: Vec<Ty>,
    old: u32,
    blk: u32,
    pos: u32,
    syn: hd_base::NodeIdx,
}

impl Lz<'_, '_> {
    fn one(&mut self, b: &mut Body, i: usize) -> StageResult<()> {
        let bug = |what| NotImplemented::bug(Stage::Emit, what);
        let op = VecOp::from_u32(b.data[i][0]).ok_or_else(|| bug("an unknown vector operation"))?;
        let args = b.record(b.data[i][1]).to_vec();
        let t = b.ty[i];
        let arg = |k: usize| args.get(k).copied().ok_or_else(|| bug("a vector operand"));
        let at = self.ty_of(b, arg(0).unwrap_or(NONE));
        match op {
            VecOp::Bitcast if self.shape(at)?.mem().size != self.shape(t)?.mem().size => {
                let e = NotImplemented::limit(
                    Stage::Emit,
                    hd_base::Limit::BitcastSize,
                    "a `bitcast` keeps the vector's size, but this one changes it",
                );
                Err(
                    match self
                        .t
                        .env
                        .source_span(hd_tir::ir::SourceAt::of(b.item, b, i))
                    {
                        Some(span) => e.at(span),
                        None => e,
                    },
                )
            }
            VecOp::SwizzleDyn => self.swizzle(b, i, arg(0)?, arg(1)?),
            VecOp::Reverse if !self.single(at)? => {
                let ps = self.pieces(b, arg(0)?, at)?;
                let pt = self.piece_ty(at)?;
                let out: Vec<u32> = (ps.iter().rev())
                    .map(|&p| self.vop(b, VecOp::Reverse, &[p], pt))
                    .collect();
                let r = self.join(b, &out, t)?;
                self.become_(b, i, r);
                Ok(())
            }
            VecOp::Interleave if !self.single(at)? => self.interleave(b, i, arg(0)?, arg(1)?),
            VecOp::ReduceSum | VecOp::ReduceMin | VecOp::ReduceMax => {
                self.reduce(b, i, arg(0)?, op)
            }
            VecOp::Any | VecOp::All if !self.single_full(at)? => {
                let s = self.shape(at)?;
                let (pt, all) = (self.piece_ty(at)?, op == VecOp::All);
                let how = if all { PrimOp::BitAnd } else { PrimOp::BitOr };
                let ps = self.pieces(b, arg(0)?, at)?;
                let mut acc = self.tree(b, ps, |lz, b, x, y| lz.prim(b, how, &[x, y], pt));
                if s.lanes < s.pieces().1 {
                    // Dead lanes false for `any`, true for `all`.
                    let live = |l: u32| (l < s.lanes) != all;
                    let fix = self.lanes(b, pt, |l| if live(l) { u64::MAX } else { 0 });
                    acc = self.prim(
                        b,
                        if all { PrimOp::BitOr } else { PrimOp::BitAnd },
                        &[acc, fix],
                        pt,
                    );
                }
                let r = self.vop(b, op, &[acc], t);
                self.become_(b, i, r);
                Ok(())
            }
            VecOp::ToBitmask if !self.single_full(at)? => {
                let r = self.bits(b, arg(0)?)?;
                self.become_(b, i, r);
                Ok(())
            }
            VecOp::Count | VecOp::FirstSet => {
                // On Wasm both read the bitmask (`popcnt`, `ctz`).
                let bits = self.bits(b, arg(0)?)?;
                let r = self.vop(b, op, &[bits], t);
                self.become_(b, i, r);
                Ok(())
            }
            VecOp::SetLanes => {
                // `MaskLanes { bits: self.to_bitmask(), shift: 0 }`.
                let bits = self.bits(b, arg(0)?)?;
                let zero = konst(b, Ty::prim(Prim::U32), 0);
                let rec = b.push_record(&[bits, zero]);
                let r = self.put(Tag::NewStruct, [NONE, rec], t);
                self.become_(b, i, r);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// `swizzle_dyn`: piece `j` of the result is the `or` over source
    /// pieces `s` of the byte swizzle of piece `s` by the indices of
    /// piece `j` less `s * K`, each index past the piece's live lanes
    /// raised past 15 (`gt_u`, `or`) and, for wider lanes, made byte
    /// indices: spread to the lane's bytes (a constant byte shuffle),
    /// times the lane size, plus `0, 1, ...`. `P * P` byte swizzles.
    fn swizzle(&mut self, b: &mut Body, i: usize, v: u32, idx: u32) -> StageResult<()> {
        let t = b.ty[i];
        let s = self.shape(t)?;
        let (p, k) = s.pieces();
        let size = s.lane_bytes();
        let live = s.lanes.min(k);
        if size == 1 && p == 1 && live == 16 {
            return Ok(());
        }
        let (bt, mbt) = (
            self.vec_ty(self.t.simd, Prim::U8, 16),
            self.vec_ty(self.t.mask, Prim::U8, 16),
        );
        let srcs: Vec<u32> = (self.pieces(b, v, t)?.into_iter())
            .map(|x| self.vop(b, VecOp::Bitcast, &[x], bt))
            .collect();
        let it = self.ty_of(b, idx);
        let ix = self.pieces(b, idx, it)?;
        let pt = self.piece_ty(t)?;
        let mut out = Vec::new();
        for j in 0..p {
            let (q, off) = ((j * k / 16) as usize, j * k % 16);
            let mut spread = ix[q];
            if size > 1 {
                let pat = self.lanes(b, bt, |l| u64::from(off + l / size));
                spread = self.vop(b, VecOp::Lookup16, &[spread, pat], bt);
            }
            let mut acc = None;
            for (from, &src) in srcs.iter().enumerate() {
                let base = u32_of(from) * k;
                let mut rel = spread;
                if base > 0 {
                    let c = self.lanes(b, bt, |_| u64::from(base));
                    rel = self.prim(b, PrimOp::Sub, &[spread, c], bt);
                }
                if size > 1 || live < 16 {
                    let last = self.lanes(b, bt, |_| u64::from(live - 1));
                    let past = self.prim(b, PrimOp::Gt, &[rel, last], mbt);
                    let past = self.vop(b, VecOp::Bitcast, &[past], bt);
                    rel = self.prim(b, PrimOp::BitOr, &[rel, past], bt);
                }
                if size > 1 {
                    let shift = konst(b, Ty::prim(Prim::U32), u64::from(size.trailing_zeros()));
                    let scaled = self.prim(b, PrimOp::Shl, &[rel, shift], bt);
                    let within = self.lanes(b, bt, |l| u64::from(l % size));
                    rel = self.prim(b, PrimOp::Add, &[scaled, within], bt);
                }
                let got = self.vop(b, VecOp::Lookup16, &[src, rel], bt);
                acc = Some(match acc {
                    Some(a) => self.prim(b, PrimOp::BitOr, &[a, got], bt),
                    None => got,
                });
            }
            let acc =
                acc.ok_or_else(|| NotImplemented::bug(Stage::Emit, "a vector of no pieces"))?;
            out.push(self.vop(b, VecOp::Bitcast, &[acc], pt));
        }
        let r = self.join(b, &out, t)?;
        self.become_(b, i, r);
        Ok(())
    }

    /// `interleave` of `P` pieces each: output piece `q` of the `2P` is the
    /// low (`q` even) or high half's zip of input pieces `q / 2`.
    fn interleave(&mut self, b: &mut Body, i: usize, x: u32, y: u32) -> StageResult<()> {
        let t = self.ty_of(b, x);
        let pt = self.piece_ty(t)?;
        let (xs, ys) = (self.pieces(b, x, t)?, self.pieces(b, y, t)?);
        let pair = self.t.pool.intern_ty(&TyData::Adt(
            AdtId::Product { rest: false },
            self.t.pool.list(&[pt, pt]),
        ));
        let mut out = Vec::new();
        for (&a, &c) in xs.iter().zip(&ys) {
            let z = self.vop(b, VecOp::Interleave, &[a, c], pair);
            for half in 0..2 {
                let place = Place {
                    root: PlaceRoot::Value(Ref(z)),
                    proj: vec![Proj::Field(half)],
                };
                let words = place.words().unwrap_or_default();
                let rec = b.push_record(&words);
                out.push(self.put(Tag::Read, [rec, ReadMode::Copy as u32], pt));
            }
        }
        let high = out.split_off(out.len() / 2);
        let (lo, hi) = (self.join(b, &out, t)?, self.join(b, &high, t)?);
        let rec = b.push_record(&[lo, hi]);
        let r = self.put(Tag::NewTuple, [NONE, rec], b.ty[i]);
        self.become_(b, i, r);
        Ok(())
    }

    /// A reduction as the halves tree (`std-simd.reduce`): whole
    /// pieces first, then the upper half of the live lanes onto the lower,
    /// by a byte shuffle; lane 0 is the result.
    fn reduce(&mut self, b: &mut Body, i: usize, v: u32, op: VecOp) -> StageResult<()> {
        let t = self.ty_of(b, v);
        let s = self.shape(t)?;
        let pt = self.piece_ty(t)?;
        let ps = self.pieces(b, v, t)?;
        let combine = |lz: &mut Self, b: &mut Body, x: u32, y: u32| match op {
            VecOp::ReduceSum => lz.prim(b, PrimOp::Add, &[x, y], pt),
            _ => lz.min_max(b, x, y, pt, op == VecOp::ReduceMax),
        };
        let mut acc = self.tree(b, ps, combine);
        let (bt, size) = (self.vec_ty(self.t.simd, Prim::U8, 16), s.lane_bytes());
        let mut half = s.lanes.min(s.pieces().1) / 2;
        while half > 0 {
            let from = half * size;
            let raw = self.vop(b, VecOp::Bitcast, &[acc], bt);
            let pat = self.lanes(b, bt, |l| u64::from(l + from));
            let moved = self.vop(b, VecOp::Lookup16, &[raw, pat], bt);
            let moved = self.vop(b, VecOp::Bitcast, &[moved], pt);
            acc = combine(self, b, acc, moved);
            half /= 2;
        }
        let zero = konst(b, Ty::prim(Prim::Usize), 0);
        let r = self.vop(b, VecOp::Lane, &[acc, zero], b.ty[i]);
        self.become_(b, i, r);
        Ok(())
    }

    /// The halves tree over `ps`: `j` with `j + len / 2`, until one.
    fn tree(
        &mut self,
        b: &mut Body,
        mut ps: Vec<u32>,
        mut f: impl FnMut(&mut Self, &mut Body, u32, u32) -> u32,
    ) -> u32 {
        while ps.len() > 1 {
            let h = ps.len() / 2;
            for j in 0..h {
                ps[j] = f(self, b, ps[j], ps[j + h]);
            }
            ps.truncate(h);
        }
        ps[0]
    }

    /// Lane-wise `min` (`max`) of vectors of type `t`: SIMD128's below 64
    /// bits, else a compare and a select; floats by `float_min_max`.
    fn min_max(&mut self, b: &mut Body, x: u32, y: u32, t: Ty, max: bool) -> u32 {
        if self.shape(t).is_ok_and(|s| s.lane.is_float()) {
            return self.float_min_max(b, x, y, t, max);
        }
        if self.shape(t).is_ok_and(|s| s.lane_bytes() < 8) {
            return self.prim(b, if max { PrimOp::Max } else { PrimOp::Min }, &[x, y], t);
        }
        let m = self.compare(b, if max { PrimOp::Gt } else { PrimOp::Lt }, x, y, t);
        self.prim(b, PrimOp::Select, &[m, x, y], t)
    }

    /// The lane-wise compare `op` of `x` and `y` of type `t`, as its mask.
    /// Wasm has no unsigned 64-bit compare: both sides flip their sign
    /// bits and compare signed.
    fn compare(&mut self, b: &mut Body, op: PrimOp, x: u32, y: u32, t: Ty) -> u32 {
        let mt = self.retag(t, self.t.mask);
        let unsigned64 = self.shape(t).is_ok_and(|s| s.lane == Prim::U64);
        if !unsigned64 || matches!(op, PrimOp::Eq | PrimOp::Ne) {
            return self.prim(b, op, &[x, y], mt);
        }
        let n = self.shape(t).map_or(2, |s| s.lanes);
        let st = self.vec_ty(self.t.simd, Prim::I64, n);
        let sign = self.lanes(b, st, |_| 1 << 63);
        let [x, y] = [x, y].map(|v| {
            let raw = self.vop(b, VecOp::Bitcast, &[v], st);
            self.prim(b, PrimOp::BitXor, &[raw, sign], st)
        });
        let m = self.prim(b, op, &[x, y], self.retag(st, self.t.mask));
        self.vop(b, VecOp::Bitcast, &[m], mt)
    }

    /// A lane-wise `Prim`: SIMD128's own instruction, or the Wasm table's
    /// sequence for an 8-bit multiply, a 64-bit unsigned compare, minimum
    /// or maximum, a 32 or 64-bit saturating `+` or `-`, integer division,
    /// which Wasm has no vector form of, a float minimum or maximum, and a
    /// cast with a float side. Float `+ - * /`, unary `-` and the compares
    /// are SIMD128's: IEEE 754, one rounding, no fusing, subnormals kept.
    fn prim_one(&mut self, b: &mut Body, i: usize, args: &[u32]) -> StageResult<()> {
        let op = PrimOp::from_u32(b.data[i][0])
            .ok_or_else(|| NotImplemented::bug(Stage::Emit, "an unknown operator"))?;
        let t = b.ty[i];
        let at = self.ty_of(b, args[0]);
        let s = self.shape(at)?;
        let size = s.lane_bytes();
        let signed = matches!(s.lane, Prim::I8 | Prim::I16 | Prim::I32 | Prim::I64);
        let (x, y) = (args[0], args.get(1).copied().unwrap_or(NONE));
        let float = s.lane.is_float();
        let r = match op {
            PrimOp::Conv if float || self.shape(t)?.lane.is_float() => self.convert(b, x, s, t)?,
            PrimOp::Min | PrimOp::Max if float => self.float_min_max(b, x, y, t, op == PrimOp::Max),
            PrimOp::Div if float => return Ok(()),
            PrimOp::Mul if size == 1 => self.mul8(b, x, y, t)?,
            PrimOp::Lt | PrimOp::Le | PrimOp::Gt | PrimOp::Ge if s.lane == Prim::U64 => {
                self.compare(b, op, x, y, at)
            }
            PrimOp::Min | PrimOp::Max if size == 8 => self.min_max(b, x, y, t, op == PrimOp::Max),
            PrimOp::SatAdd | PrimOp::SatSub if size >= 4 => {
                let add = op == PrimOp::SatAdd;
                let plain = self.prim(b, if add { PrimOp::Add } else { PrimOp::Sub }, &[x, y], t);
                let (m, bound) = if signed {
                    // Overflow where the result's sign differs from both
                    // inputs' (`+`), or from `x`'s and `x ^ y`'s (`-`); it
                    // saturates to `MIN` or `MAX` by `x`'s sign.
                    let p = self.prim(b, PrimOp::BitXor, &[if add { y } else { x }, plain], t);
                    let q = self.prim(b, PrimOp::BitXor, &[x, if add { plain } else { y }], t);
                    let o = self.prim(b, PrimOp::BitAnd, &[p, q], t);
                    let top = konst(b, Ty::prim(Prim::U32), u64::from(size * 8 - 1));
                    let [o, sx] = [o, x].map(|v| self.prim(b, PrimOp::Shr, &[v, top], t));
                    let most = self.lanes(b, t, |_| u64::MAX >> (65 - size * 8));
                    let bound = self.prim(b, PrimOp::BitXor, &[sx, most], t);
                    (
                        self.vop(b, VecOp::Bitcast, &[o], self.retag(t, self.t.mask)),
                        bound,
                    )
                } else {
                    // Unsigned: past the top when the sum is below `x`,
                    // below zero when `x < y`.
                    let (lo, hi) = if add { (plain, x) } else { (x, y) };
                    let m = self.compare(b, PrimOp::Lt, lo, hi, t);
                    (m, self.lanes(b, t, |_| if add { u64::MAX } else { 0 }))
                };
                self.prim(b, PrimOp::Select, &[m, bound, plain], t)
            }
            PrimOp::Div => self.divide(b, x, y, t, s, signed),
            _ => return Ok(()),
        };
        self.become_(b, i, r);
        Ok(())
    }

    /// IEEE 754-2019 `minimumNumber` (`maximumNumber`) of float vectors
    /// `x` and `y` (`std-simd.float.min-max`), the Wasm table's five
    /// instructions: SIMD128's `min`, which puts `-0.0` below `0.0` but
    /// gives NaN for a NaN lane, then a NaN `x` lane takes `y`'s and a NaN
    /// `y` lane `x`'s, so two NaNs give `x`'s bits.
    fn float_min_max(&mut self, b: &mut Body, x: u32, y: u32, t: Ty, max: bool) -> u32 {
        let m = self.prim(b, if max { PrimOp::Max } else { PrimOp::Min }, &[x, y], t);
        let mt = self.retag(t, self.t.mask);
        let nan_x = self.prim(b, PrimOp::Ne, &[x, x], mt);
        let m = self.prim(b, PrimOp::Select, &[nan_x, y, m], t);
        let nan_y = self.prim(b, PrimOp::Ne, &[y, y], mt);
        self.prim(b, PrimOp::Select, &[nan_y, x, m], t)
    }

    /// `cast` of `x`, shape `s`, to `to`, with a float side
    /// (`std-simd.cast`), as the Wasm table's rows. Float to and from
    /// `i32`/`u32`, and `f32` to and from `f64`, are one SIMD128
    /// conversion per piece, which saturates (NaN to 0) or rounds to
    /// nearest even as the scalar cast does. A float to an 8 or 16-bit
    /// integer truncates to `i32`, saturating, is clamped to the target's
    /// bounds, then keeps its low bits, now exact; an 8 or 16-bit integer
    /// widens to `i32`, exact, then converts. SIMD128 converts no 64-bit
    /// integer: each lane converts as a scalar.
    fn convert(&mut self, b: &mut Body, x: u32, s: VectorShape, to: Ty) -> StageResult<u32> {
        let ts = self.shape(to)?;
        let n = s.lanes;
        let int = |v: VectorShape| {
            if v.lane.is_float() {
                0
            } else {
                v.lane_bytes() * 8
            }
        };
        let i32t = self.vec_ty(self.t.simd, Prim::I32, n);
        Ok(match (int(s), int(ts)) {
            (64, _) | (_, 64) => self.scalar_convert(b, x, s, (to, ts)),
            (0 | 32, 0 | 32) => self.prim(b, PrimOp::Conv, &[x], to),
            (0, _) => {
                let w = self.prim(b, PrimOp::Conv, &[x], i32t);
                let (lo, hi) = int_bounds(ts);
                let [lo, hi] = [lo, hi].map(|v| self.lanes(b, i32t, |_| v.cast_unsigned()));
                let w = self.prim(b, PrimOp::Max, &[w, lo], i32t);
                let w = self.prim(b, PrimOp::Min, &[w, hi], i32t);
                self.prim(b, PrimOp::Conv, &[w], to)
            }
            _ => {
                let w = self.prim(b, PrimOp::Conv, &[x], i32t);
                self.prim(b, PrimOp::Conv, &[w], to)
            }
        })
    }

    /// `cast` of `x`, shape `s`, to `to`, lane by lane as scalars: the
    /// first lane splatted, then each other lane written.
    fn scalar_convert(
        &mut self,
        b: &mut Body,
        x: u32,
        s: VectorShape,
        (to, ts): (Ty, VectorShape),
    ) -> u32 {
        let (from, lane) = (Ty::prim(s.lane), Ty::prim(ts.lane));
        let mut acc = NONE;
        for k in 0..s.lanes {
            let at = konst(b, Ty::prim(Prim::Usize), u64::from(k));
            let p = self.vop(b, VecOp::Lane, &[x, at], from);
            let q = self.prim(b, PrimOp::Conv, &[p], lane);
            acc = if k == 0 {
                self.vop(b, VecOp::Splat, &[q], to)
            } else {
                self.vop(b, VecOp::WithLane, &[acc, at, q], to)
            };
        }
        acc
    }

    /// An 8-bit multiply, which SIMD128 lacks, as two 16-bit ones per
    /// piece: the low bytes' product, and the high bytes' shifted up.
    fn mul8(&mut self, b: &mut Body, x: u32, y: u32, t: Ty) -> StageResult<u32> {
        let w = self.vec_ty(self.t.simd, Prim::U16, 8);
        let (xs, ys) = (self.pieces(b, x, t)?, self.pieces(b, y, t)?);
        let pt = self.piece_ty(t)?;
        let low = self.lanes(b, w, |_| 0xff);
        let eight = konst(b, Ty::prim(Prim::U32), 8);
        let mut out = Vec::new();
        for (p, q) in xs.into_iter().zip(ys) {
            let [p, q] = [p, q].map(|v| self.vop(b, VecOp::Bitcast, &[v], w));
            let even = self.prim(b, PrimOp::Mul, &[p, q], w);
            let even = self.prim(b, PrimOp::BitAnd, &[even, low], w);
            let hi = self.prim(b, PrimOp::Shr, &[p, eight], w);
            let not_low = self.prim(b, PrimOp::Not, &[low], w);
            let qh = self.prim(b, PrimOp::BitAnd, &[q, not_low], w);
            let odd = self.prim(b, PrimOp::Mul, &[hi, qh], w);
            let both = self.prim(b, PrimOp::BitOr, &[even, odd], w);
            out.push(self.vop(b, VecOp::Bitcast, &[both], pt));
        }
        self.join(b, &out, t)
    }

    /// Integer `/`, which SIMD128 lacks: each live lane divided as a
    /// scalar, in order, so a zero in a live lane panics and a dead lane
    /// is never read. A signed `-1` divisor takes the vector's wrapping
    /// negation instead (`MIN / -1` wraps), its lane divided by 1.
    fn divide(&mut self, b: &mut Body, x: u32, y: u32, t: Ty, s: VectorShape, signed: bool) -> u32 {
        let lane = Ty::prim(s.lane);
        let (mut by, mut minus) = (y, None);
        if signed {
            let all = self.lanes(b, t, |_| u64::MAX);
            let m = self.compare(b, PrimOp::Eq, y, all, t);
            let one = self.lanes(b, t, |_| 1);
            by = self.prim(b, PrimOp::Select, &[m, one, y], t);
            minus = Some(m);
        }
        let mut acc = x;
        for k in 0..s.lanes {
            let at = konst(b, Ty::prim(Prim::Usize), u64::from(k));
            let p = self.vop(b, VecOp::Lane, &[x, at], lane);
            let q = self.vop(b, VecOp::Lane, &[by, at], lane);
            let d = self.prim(b, PrimOp::Div, &[p, q], lane);
            acc = self.vop(b, VecOp::WithLane, &[acc, at, d], t);
        }
        match minus {
            Some(m) => {
                let neg = self.prim(b, PrimOp::Neg, &[x], t);
                self.prim(b, PrimOp::Select, &[m, neg, acc], t)
            }
            None => acc,
        }
    }

    /// Mask `m`'s bits as a `u64`: piece `k`'s bitmask shifted left by
    /// `k * K` and `or`-ed; bits from `N` up cleared below 64 lanes.
    fn bits(&mut self, b: &mut Body, m: u32) -> StageResult<u32> {
        let t = self.ty_of(b, m);
        let s = self.shape(t)?;
        let k = s.pieces().1;
        let (wide, narrow) = (Ty::prim(Prim::U64), Ty::prim(Prim::U32));
        let mut acc = None;
        for (j, p) in self.pieces(b, m, t)?.into_iter().enumerate() {
            let mut x = self.vop(b, VecOp::ToBitmask, &[p], wide);
            if j > 0 {
                let by = konst(b, narrow, u64::from(u32_of(j) * k));
                x = self.prim(b, PrimOp::Shl, &[x, by], wide);
            }
            acc = Some(match acc {
                Some(a) => self.prim(b, PrimOp::BitOr, &[a, x], wide),
                None => x,
            });
        }
        let acc = acc.ok_or_else(|| NotImplemented::bug(Stage::Emit, "a mask of no pieces"))?;
        if s.lanes >= k {
            return Ok(acc);
        }
        let live = konst(b, wide, (1 << s.lanes) - 1);
        Ok(self.prim(b, PrimOp::BitAnd, &[acc, live], wide))
    }

    /// The pieces of `v` of type `t`: `v` itself when it is one full piece.
    fn pieces(&mut self, b: &mut Body, v: u32, t: Ty) -> StageResult<Vec<u32>> {
        if self.single_full(t)? {
            return Ok(vec![v]);
        }
        let (p, _) = self.shape(t)?.pieces();
        let pt = self.piece_ty(t)?;
        Ok((0..p)
            .map(|j| {
                let k = konst(b, Ty::prim(Prim::Usize), u64::from(j));
                self.vop(b, VecOp::Piece, &[v, k], pt)
            })
            .collect())
    }

    /// The vector of type `t` of pieces `ps`.
    fn join(&mut self, b: &mut Body, ps: &[u32], t: Ty) -> StageResult<u32> {
        if self.single_full(t)? {
            return Ok(self.vop(b, VecOp::Bitcast, ps, t));
        }
        Ok(self.vop(b, VecOp::Join, ps, t))
    }

    /// Instruction `i` becomes the last insertion, `r`.
    fn become_(&mut self, b: &mut Body, i: usize, r: u32) {
        debug_assert_eq!(r + 1, self.old + u32_of(self.ins.len()));
        if let Some(x) = self.ins.pop() {
            self.tys.pop();
            (b.tags[i], b.data[i]) = (x.tag, x.data);
        }
    }

    fn put(&mut self, tag: Tag, data: [u32; 2], ty: Ty) -> u32 {
        self.ins.push(BatchInsert {
            block: self.blk,
            pos: self.pos,
            tag,
            data,
            ty,
            syn: self.syn,
        });
        self.tys.push(ty);
        self.old + u32_of(self.ins.len() - 1)
    }

    fn vop(&mut self, b: &mut Body, op: VecOp, args: &[u32], ty: Ty) -> u32 {
        let rec = b.push_record(args);
        self.put(Tag::Vector, [op as u32, rec], ty)
    }

    fn prim(&mut self, b: &mut Body, op: PrimOp, args: &[u32], ty: Ty) -> u32 {
        let rec = b.push_record(args);
        self.put(Tag::Prim, [op as u32, rec], ty)
    }

    /// A constant vector of type `t`, lane `l` `f(l)`.
    fn lanes(&mut self, b: &mut Body, t: Ty, f: impl Fn(u32) -> u64) -> u32 {
        let s = self.shape(t).unwrap_or(VectorShape {
            lane: Prim::U8,
            lanes: 16,
            mask: false,
        });
        let lane = Ty::prim(s.lane);
        let refs: Vec<u32> = (0..s.lanes).map(|l| konst(b, lane, f(l))).collect();
        self.vop(b, VecOp::Const, &refs, t)
    }

    fn ty_of(&self, b: &Body, r: u32) -> Ty {
        if r & Ref::CONST_BIT != 0 {
            return b.consts[(r & !Ref::CONST_BIT) as usize].0;
        }
        match r.checked_sub(self.old) {
            Some(k) => self.tys[k as usize],
            None => b.ty[r as usize],
        }
    }

    fn shape(&self, t: Ty) -> StageResult<VectorShape> {
        let shape = vector_shape(self.t.pool, self.t.env, t).unwrap_or_else(|| {
            Err(NotImplemented::bug(
                Stage::Emit,
                "a vector of no vector type",
            ))
        });
        // The lane's number, the lanes and whether it is a mask.
        self.rec.ask("vector_shape", t, || {
            let of = |s: &VectorShape| (s.lane as u32, s.lanes, s.mask);
            shape.as_ref().ok().map(of)
        });
        shape
    }

    /// Whether `t` is one register piece, full or narrower.
    fn single(&self, t: Ty) -> StageResult<bool> {
        Ok(self.shape(t)?.pieces().0 == 1)
    }

    /// Whether `t` is exactly one full register piece.
    fn single_full(&self, t: Ty) -> StageResult<bool> {
        let s = self.shape(t)?;
        Ok(s.lanes == s.pieces().1)
    }

    /// `t`'s piece type: the same vector of `16 / size_of(T)` lanes.
    fn piece_ty(&self, t: Ty) -> StageResult<Ty> {
        let s = self.shape(t)?;
        let TyData::Adt(AdtId::Declared(def), args) = self.t.pool.get(t) else {
            return Err(NotImplemented::bug(
                Stage::Emit,
                "a vector of no vector type",
            ));
        };
        let lane = self.t.pool.list_items(args)[0];
        Ok(self.with(def, lane, s.pieces().1))
    }

    /// `t`'s vector type of `def` (`Simd` or `Mask`) with its lanes.
    fn retag(&self, t: Ty, def: DefId) -> Ty {
        match self.t.pool.get(t) {
            TyData::Adt(_, args) => {
                let items = self.t.pool.list_items(args);
                self.t
                    .pool
                    .intern_ty(&TyData::Adt(AdtId::Declared(def), self.t.pool.list(items)))
            }
            _ => t,
        }
    }

    fn vec_ty(&self, def: DefId, lane: Prim, n: u32) -> Ty {
        self.with(def, Ty::prim(lane), n)
    }

    fn with(&self, def: DefId, lane: Ty, n: u32) -> Ty {
        let count = self.t.pool.intern_ty(&TyData::Const(ConstValue::Int {
            prim: Prim::Usize,
            bits: u64::from(n),
        }));
        self.t.pool.intern_ty(&TyData::Adt(
            AdtId::Declared(def),
            self.t.pool.list(&[lane, count]),
        ))
    }
}
