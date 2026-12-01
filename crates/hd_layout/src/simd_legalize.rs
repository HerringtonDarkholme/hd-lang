//! `simd_legalize` (docs/future-work/SIMD.md, "What A Target Lacks" and
//! "Cross-Lane Operations Under Splitting"): the Wasm table's semantic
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
/// A vector of no vector type, a float `reduce_min` or `reduce_max`
/// (stage 8), or a refused splice.
pub fn simd_legalize(b: &mut Body, target: &Target<'_>) -> StageResult<usize> {
    if !b.tags.contains(&Tag::Vector) {
        return Ok(0);
    }
    let topo = Topology::new(b);
    let mut lz = Lz {
        t: target,
        ins: Vec::new(),
        tys: Vec::new(),
        old: u32_of(b.len()),
        blk: 0,
        pos: 0,
        syn: b.syn[0],
    };
    for i in 0..b.len() {
        if b.tags[i] == Tag::Vector {
            (lz.blk, lz.pos, lz.syn) = (topo.blk[i], topo.pos[i], b.syn[i]);
            lz.one(b, i)?;
        }
    }
    if !lz.ins.is_empty() {
        insert_batch(b, &topo, &lz.ins).map_err(|e| NotImplemented::bug(Stage::Emit, e))?;
    }
    Ok(lz.ins.len())
}

/// Constant `bits` of type `ty`, as a reference.
fn konst(b: &mut Body, ty: Ty, bits: u64) -> u32 {
    b.consts.push((ty, bits));
    (u32_of(b.consts.len()) - 1) | Ref::CONST_BIT
}

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The insertions before one instruction, and the types of all so far.
struct Lz<'a> {
    t: &'a Target<'a>,
    ins: Vec<BatchInsert>,
    tys: Vec<Ty>,
    old: u32,
    blk: u32,
    pos: u32,
    syn: hd_base::NodeIdx,
}

impl Lz<'_> {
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
                Err(match self.t.env.source_span(b.item, b.syn[i]) {
                    Some(span) => e.at(span),
                    None => e,
                })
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

    /// A reduction as the halves tree (`std-simd.reduce.tree`): whole
    /// pieces first, then the upper half of the live lanes onto the lower,
    /// by a byte shuffle; lane 0 is the result.
    fn reduce(&mut self, b: &mut Body, i: usize, v: u32, op: VecOp) -> StageResult<()> {
        let t = self.ty_of(b, v);
        let s = self.shape(t)?;
        let pt = self.piece_ty(t)?;
        if matches!(s.lane, Prim::F32 | Prim::F64) && op != VecOp::ReduceSum {
            // gap: #875: the float rows (`simd_min`'s NaN rule) are stage 8.
            return Err(NotImplemented::new(
                Stage::Emit,
                "a float vector's `reduce_min` or `reduce_max`",
            ));
        }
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

    /// Lane-wise `min` (`max`) of pieces of type `t`: a compare, then
    /// `(x & m) | (y & ~m)`. Wasm has no unsigned 64-bit compare: both
    /// sides flip their sign bits and compare signed.
    fn min_max(&mut self, b: &mut Body, x: u32, y: u32, t: Ty, max: bool) -> u32 {
        let Ok(s) = self.shape(t) else { return x };
        let (mut cx, mut cy, mut ct) = (x, y, t);
        if s.lane == Prim::U64 {
            ct = self.vec_ty(self.t.simd, Prim::I64, 2);
            let sign = self.lanes(b, ct, |_| 1 << 63);
            for v in [&mut cx, &mut cy] {
                let raw = self.vop(b, VecOp::Bitcast, &[*v], ct);
                *v = self.prim(b, PrimOp::BitXor, &[raw, sign], ct);
            }
        }
        let mt = self.retag(ct, self.t.mask);
        let m = self.prim(b, if max { PrimOp::Gt } else { PrimOp::Lt }, &[cx, cy], mt);
        let m = self.vop(b, VecOp::Bitcast, &[m], t);
        let kept = self.prim(b, PrimOp::BitAnd, &[x, m], t);
        let not = self.prim(b, PrimOp::Not, &[m], t);
        let other = self.prim(b, PrimOp::BitAnd, &[y, not], t);
        self.prim(b, PrimOp::BitOr, &[kept, other], t)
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
        vector_shape(self.t.pool, self.t.env, t).unwrap_or_else(|| {
            Err(NotImplemented::bug(
                Stage::Emit,
                "a vector of no vector type",
            ))
        })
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
