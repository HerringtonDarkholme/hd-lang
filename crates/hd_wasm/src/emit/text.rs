//! Strings (`crates/hd_wasm/DESIGN.md` §23.7, job 7). A string is a view,
//! its bytes' address and length: a literal's bytes are static data, a
//! built string's are a counted byte buffer ([`Helper::Str`]), and every
//! empty string is the one static empty value ([`EMPTY`]). A slice is a
//! new view of the same bytes; nothing is copied.

use crate::op::Op as I;
use hd_base::StageResult;
use hd_tir::ir::{NONE, PlaceRoot, Proj, ReadMode, Ref, Tag};
use hd_types::Ty;
use wasm_encoder::BlockType;

use super::{CountPart, Em};
use crate::module::{EMPTY, HEAP, Val, mem};
use crate::rt::Helper;

// Inline at most two 64-bit loads; larger literals keep the scan helper.
const INLINE_STRING_BYTES: usize = 16;

impl Em<'_, '_, '_> {
    /// Whether `t` is `string`, through newtypes and `mut`.
    fn is_string(&self, t: Ty) -> bool {
        crate::layout::strip_newtype(self.pool(), self.env(), t) == Ty::STRING
    }

    /// An interpolation or a concatenation of string parts: one part is
    /// itself; more are copied into one new buffer, or are the empty value
    /// when they have no bytes.
    /// Checking types both operands of `+` on strings `string`
    /// (`type-mismatch`).
    pub(super) fn concat(&mut self, i: u32, parts: &[u32]) -> StageResult<()> {
        match parts {
            [] => {
                self.f.u32(EMPTY);
                self.f.i32(0);
                return self.store(i);
            }
            [one] => {
                self.push(*one)?;
                return self.store(i);
            }
            [_, _, ..] => {}
        }
        if let [left, right] = parts {
            if let Some(args) = self.appended_place(i, *left, *right)? {
                for local in args {
                    self.f.get(local);
                }
                self.f.helper(Helper::StrAppend);
                return self.store(i);
            }
            let moved = if self.take(*left) {
                Some(Vec::new())
            } else {
                self.appended_local(i, *left)?
            };
            if let Some(locals) = moved {
                self.comp(*left, 0)?;
                self.comp(*left, 1)?;
                self.comp(*right, 0)?;
                self.comp(*right, 1)?;
                self.f.helper(Helper::StrAppend);
                // The helper took the old count. The following store sees
                // zeros, so it only installs the helper's owned result.
                for local in locals {
                    self.f.zero(local);
                }
                return self.store(i);
            }
        }
        let [len, at, to] = self.f.locals([Val::I32, Val::I32, Val::I32]);
        self.f.i32(0);
        for p in parts {
            self.comp(*p, 1)?;
            self.f.op(I::I32Add);
        }
        self.f.set(len);
        // Literal text among the parts already gives the result bytes, so
        // its length is never 0 and no empty test is needed.
        if self.fixed_len(parts) > 0 {
            self.f.get(len);
            self.f.helper(Helper::Str);
            self.f.set(at);
        } else {
            self.new_text(len, at);
        }
        self.f.get(at);
        self.f.set(to);
        for p in parts {
            self.f.get(to);
            self.comp(*p, 0)?;
            self.comp(*p, 1)?;
            self.f.push(crate::bulk::copy(HEAP, HEAP));
            self.f.get(to);
            self.comp(*p, 1)?;
            self.f.op(I::I32Add);
            self.f.set(to);
        }
        self.f.get(at);
        self.f.get(len);
        // A new buffer arrives with its count.
        self.store(i)
    }

    /// Transfer the destination's count for a read/append/store of the
    /// same reference or cell place. Do this only across straight-line
    /// reads and arithmetic: a call or write can replace the destination
    /// after the left operand has already read its old value.
    fn appended_place(&mut self, i: u32, left: u32, right: u32) -> StageResult<Option<Vec<u32>>> {
        let Some(read) = Ref(left).as_inst().map(|r| r.0 as usize) else {
            return Ok(None);
        };
        let store = self.uses.consumer.get(i as usize).copied().unwrap_or(NONE);
        if store == NONE
            || self.b.tags[read] != Tag::Read
            || self.b.data[read][1] == ReadMode::Move as u32
            || self.uses.value_uses.get(read) != Some(&1)
            || self.b.tags[store as usize] != Tag::Store
        {
            return Ok(None);
        }
        let p = self.place(self.b.data[read][0]);
        if p != self.place(self.b.data[store as usize][0]) {
            return Ok(None);
        }
        let blk = self.topo.blk[read];
        if blk == NONE || self.topo.blk[i as usize] != blk || self.topo.blk[store as usize] != blk {
            return Ok(None);
        }
        let (a, b, c) = (
            self.topo.pos[read] as usize,
            self.topo.pos[i as usize] as usize,
            self.topo.pos[store as usize] as usize,
        );
        let statements = self.b.record(self.b.data[blk as usize][0]);
        if a >= b
            || b >= c
            || statements[a + 1..b]
                .iter()
                .filter(|&&s| !hd_tir::ir::count::boundary(self.b, s as usize))
                .any(|&s| match self.b.tags[s as usize] {
                    Tag::Read if self.b.data[s as usize][1] == ReadMode::Move as u32 => {
                        // A move changes its source place too. A distinct
                        // whole local cannot overlap this destination.
                        self.b
                            .local_read(s as usize)
                            .is_none_or(|l| self.is_cell(l.idx()) || p.root == PlaceRoot::Local(l))
                    }
                    Tag::Read | Tag::Coerce | Tag::Prim => false,
                    // The read's own stated count.
                    Tag::Retain => self.b.data[s as usize][0] as usize != read,
                    _ => true,
                })
            || statements[b + 1..c].iter().any(|&s| {
                if hd_tir::ir::count::boundary(self.b, s as usize) {
                    return false;
                }
                !matches!(
                    self.b.tags[s as usize],
                    Tag::Drop | Tag::LoanEnd | Tag::Release
                ) || self
                    .b
                    .decode_place(self.b.data[s as usize][0])
                    .is_none_or(|p| {
                        // Retiring a string operand cannot change the
                        // destination. Dynamic suffixes have their Drop
                        // here too, before the replacement store.
                        !p.proj.is_empty()
                            || !matches!(p.root, PlaceRoot::Value(r)
                                if r.0 != i && self.is_string(self.ty_of(r.0)))
                    })
            })
        {
            return Ok(None);
        }
        let reference = match (p.root, p.proj.as_slice()) {
            (PlaceRoot::Local(l), []) if self.is_cell(l.idx()) => self.cell_of(l)?,
            (PlaceRoot::Local(l), [Proj::Deref]) => self.local_value(l.raw())?[0],
            (PlaceRoot::Value(r), [Proj::Deref]) => {
                let at = self.f.local(Val::I32);
                self.comp(r.0, 0)?;
                self.f.set(at);
                at
            }
            _ => return Ok(None),
        };
        // Preserve a suffix that aliases the left operand before zeroing
        // its SSA locals or moving the destination's count.
        let mut suffix = Vec::new();
        for part in 0..2 {
            let local = self.f.local(Val::I32);
            self.comp(right, part)?;
            self.f.set(local);
            suffix.push(local);
        }
        // Retire the stated copy before moving the place's count. An
        // unstated left is a borrowed read, which owns nothing: its locals
        // are only zeroed.
        match self.operation_count(i, Tag::Release, CountPart::Operand(0)) {
            Some(reason) => self.because(reason, |em| em.release_value(left))?,
            None => self.release_value(left)?,
        }
        let value = self.ref_layout(Ty::STRING)?;
        let mut args = crate::rt::ref_take(&mut self.f, reference, &value);
        args.extend(suffix);
        Ok(Some(args))
    }

    /// The Wasm locals whose count `left` lends to `i` in `x = x + right`.
    /// The append helper consumes that count before the whole-local store.
    fn appended_local(&mut self, i: u32, left: u32) -> StageResult<Option<Vec<u32>>> {
        let Some(local) = super::shape::read_local(self.b, left) else {
            return Ok(None);
        };
        let Some(&store) = self.uses.consumer.get(i as usize) else {
            return Ok(None);
        };
        if store == NONE {
            return Ok(None);
        }
        let Some((target, value)) = super::shape::local_store(self.b, store as usize) else {
            return Ok(None);
        };
        if target != local || value != i || self.is_cell(local.idx()) {
            return Ok(None);
        }
        self.local(local.raw()).map(Some)
    }

    /// The total length the constant parts of `parts` guarantee: every
    /// part's length is non-negative, so a literal part's bytes are a lower
    /// bound for the whole.
    fn fixed_len(&self, parts: &[u32]) -> usize {
        parts
            .iter()
            .fold(0usize, |n, p| n.saturating_add(self.const_len(*p)))
    }

    /// The length of constant string `r`, or 0 for any other part.
    fn const_len(&self, r: u32) -> usize {
        if Ref(r).as_inst().is_some() {
            return 0;
        }
        let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
        let stripped = hd_mono::layout::strip_newtype(self.pool(), self.env(), ty);
        if stripped != Ty::STRING {
            return 0;
        }
        self.b.strings[usize::try_from(bits).expect("string constant")].len()
    }

    /// Sets local `at` to the address of a new buffer of the `len` bytes in
    /// local `len`, or to the empty value's when `len` is 0.
    fn new_text(&mut self, len: u32, at: u32) {
        self.f.get(len);
        self.f.op(I::I32Eqz);
        self.f
            .op(I::If(BlockType::Result(wasm_encoder::ValType::I32)));
        self.f.u32(EMPTY);
        self.f.op(I::Else);
        self.f.get(len);
        self.f.helper(Helper::Str);
        self.f.op(I::End);
        self.f.set(at);
    }

    /// `s[i]` (`StrIndex`, `bytes_at`): the byte at `index`, which must be
    /// below the length.
    pub(super) fn str_at(&mut self, i: u32, text: u32, index: u32) -> StageResult<()> {
        let ix = self.f.local(Val::I32);
        self.comp(index, 0)?;
        self.f.set(ix);
        self.f.get(ix);
        self.comp(text, 1)?;
        self.f.op(I::I32GeU);
        self.trap_if("index-out-of-bounds: string index out of bounds");
        self.comp(text, 0)?;
        self.f.get(ix);
        self.f.op(I::I32Add);
        self.f.op(I::I32Load8U(mem(HEAP, 0, 0)));
        self.store(i)
    }

    /// `bytes_slice(text, start, end)`: `start <= end <= len`, then a view
    /// of the same bytes, or the empty value when it has none.
    pub(super) fn str_slice(&mut self, i: u32, text: u32, start: u32, end: u32) -> StageResult<()> {
        let [lo, hi] = self.f.locals([Val::I32, Val::I32]);
        self.comp(start, 0)?;
        self.f.set(lo);
        self.comp(end, 0)?;
        self.f.set(hi);
        self.str_slice_check(text, start, [lo, hi], false)?;
        self.str_slice_view(i, text, lo, hi)
    }

    /// A `string.slice(text, start, end)` call that is compared, or any one
    /// where the pipeline asks ([`crate::Input::inline_slices`]), lowered
    /// in place as V8's `CodeStubAssembler::SubString` is: the public
    /// method's range and scalar-boundary checks, then a view of the same
    /// bytes. The view's count comes from the receiver as the instance's ABI
    /// passes it (`param`, `lends`):
    /// - a compared slice of a local's copy read lends, with no count
    ///   (`own::boundary`'s slice loans);
    /// - an owned receiver's count moves to the view, or is released when
    ///   the view is the empty value;
    /// - a lent receiver's view takes a count of its own.
    ///
    /// Both counts go through the page table. A view's address can point
    /// into its buffer's middle (a slice of a slice) or into static data,
    /// so no count here assumes a payload start; counting the result, not
    /// the receiver, counts nothing for the empty value.
    pub(super) fn str_slice_call(
        &mut self,
        i: u32,
        [text, start, end]: [u32; 3],
        param: Ty,
        lends: u64,
    ) -> StageResult<()> {
        let borrowed = self.loans.contains(&i);
        // An owned receiver arrives as a call's would: moved in, or a copy
        // with a count of its own.
        let held = !borrowed && self.arg_src(i, 0, text, param, Some(lends))?.is_some();
        let [lo, hi] = self.f.locals([Val::I32, Val::I32]);
        self.comp(start, 0)?;
        self.f.set(lo);
        self.comp(end, 0)?;
        self.f.set(hi);
        self.str_slice_check(text, start, [lo, hi], true)?;
        if held {
            // An empty view keeps nothing of the receiver.
            self.f.get(lo);
            self.f.get(hi);
            self.f.op(I::I32Eq);
            self.f.op(I::If(BlockType::Empty));
            self.comp(text, 0)?;
            crate::rt::release_call(&mut self.f, crate::layout::Addr::Ref);
            self.f.op(I::End);
        }
        self.str_slice_view(i, text, lo, hi)?;
        if !borrowed && !held {
            self.comp(i, 0)?;
            crate::rt::retain_call(self.m)(&mut self.f, crate::layout::Addr::Ref);
        }
        Ok(())
    }

    /// Panics unless `lo <= hi <= len`, and, with `scalar_boundaries`,
    /// unless both offsets are UTF-8 scalar boundaries. A `start` that is
    /// the constant 0 is never above `hi` and is always a boundary of valid
    /// UTF-8, as Rust's `str::is_char_boundary` answers for index 0.
    fn str_slice_check(
        &mut self,
        text: u32,
        start: u32,
        [lo, hi]: [u32; 2],
        scalar_boundaries: bool,
    ) -> StageResult<()> {
        let zero_start = self.const_u32(start) == Some(0);
        if !zero_start {
            self.f.get(lo);
            self.f.get(hi);
            self.f.op(I::I32GtU);
        }
        self.f.get(hi);
        self.comp(text, 1)?;
        self.f.op(I::I32GtU);
        if !zero_start {
            self.f.op(I::I32Or);
        }
        self.trap_if("index-out-of-bounds: string slice out of bounds");
        if scalar_boundaries {
            let offsets = if zero_start { &[hi][..] } else { &[lo, hi][..] };
            for &offset in offsets {
                // The bounds check makes `offset <= len`; only a UTF-8
                // continuation byte (`0b10xx_xxxx`) at a smaller offset is
                // not a boundary. Read signed, a continuation byte is the one
                // below -64, as Rust's `u8::is_utf8_char_boundary` tests.
                self.f.get(offset);
                self.comp(text, 1)?;
                self.f.op(I::I32Ne);
                self.f.op(I::If(BlockType::Empty));
                self.comp(text, 0)?;
                self.f.get(offset);
                self.f.op(I::I32Add);
                self.f.op(I::I32Load8S(mem(HEAP, 0, 0)));
                self.f.i32(-64);
                self.f.op(I::I32LtS);
                self.trap_if("index-out-of-bounds: string slice offset is inside a character");
                self.f.op(I::End);
            }
        }
        Ok(())
    }

    /// Stores the view of `text`'s bytes `lo..hi` as `i`'s value: the
    /// empty value's address when `lo == hi`.
    fn str_slice_view(&mut self, i: u32, text: u32, lo: u32, hi: u32) -> StageResult<()> {
        self.comp(text, 0)?;
        self.f.get(lo);
        self.f.op(I::I32Add);
        self.f.u32(EMPTY);
        self.f.get(lo);
        self.f.get(hi);
        self.f.op(I::I32Ne);
        self.f.op(I::Select);
        self.f.get(hi);
        self.f.get(lo);
        self.f.op(I::I32Sub);
        self.store(i)
    }

    fn short_literal(&mut self, value: u32) -> Option<([u8; INLINE_STRING_BYTES], u8)> {
        let value = self.scalar_constant(value)?;
        let (ty, bits) = *self.b.consts.get((value & !Ref::CONST_BIT) as usize)?;
        // Body::const_str and constant remapping use the primitive string
        // type; the memoized origin query has already peeled newtypes.
        if ty != Ty::STRING {
            return None;
        }
        let bytes = self.b.strings.get(usize::try_from(bits).ok()?)?.as_bytes();
        if bytes.len() > INLINE_STRING_BYTES {
            return None;
        }
        let mut literal = [0; INLINE_STRING_BYTES];
        literal[..bytes.len()].copy_from_slice(bytes);
        Some((literal, u8::try_from(bytes.len()).ok()?))
    }

    /// LLVM `ExpandMemCmp`'s equality-only overlapping loads: no prefix index
    /// and no read outside the selected valid view, including unaligned tails.
    pub(super) fn short_literal_eq(&mut self, i: u32, left: u32, right: u32) -> StageResult<bool> {
        let Some((right_constant, literal, size)) = self
            .short_literal(right)
            .map(|(bytes, size)| (true, bytes, size))
            .or_else(|| {
                self.short_literal(left)
                    .map(|(bytes, size)| (false, bytes, size))
            })
        else {
            return Ok(false);
        };
        let constant = self
            .short_literal(if right_constant { left } else { right })
            .map(|(other, other_size)| other_size == size && other == literal);
        // cost: reuse the body-wide memoized origin query (including misses),
        // then at most two short literals and two loads per eligible equality.
        // Preserve both operand evaluations and their stated ownership counts.
        self.push(left)?;
        self.push(right)?;
        if let Some(equal) = constant {
            for _ in 0..4 {
                self.f.op(I::Drop);
            }
            self.f.i32(i32::from(equal));
            self.store(i)?;
            return Ok(true);
        }
        let [at, len, literal_at] = self.f.locals([Val::I32; 3]);
        if right_constant {
            self.f.op(I::Drop);
            self.f.set(literal_at);
        }
        self.f.set(len);
        self.f.set(at);
        if !right_constant {
            self.f.op(I::Drop);
            self.f.set(literal_at);
        }
        self.f.get(len);
        self.f.u32(u32::from(size));
        self.f.op(I::I32Eq);
        if size != 0 {
            // Select the literal's in-bounds view on a length mismatch. This
            // pure expression keeps enclosing static-value joins intact.
            self.f.set(len);
            self.f.get(at);
            self.f.get(literal_at);
            self.f.get(len);
            self.f.op(I::Select);
            self.f.set(at);
            self.f.get(len);
            let width = if size >= 8 {
                8
            } else if size >= 4 {
                4
            } else if size >= 2 {
                2
            } else {
                1
            };
            let loads = if size == width { 1 } else { 2 };
            for offset in [0, size - width].into_iter().take(loads) {
                let mut word = [0; 8];
                word[..usize::from(width)]
                    .copy_from_slice(&literal[usize::from(offset)..usize::from(offset + width)]);
                self.f.get(at);
                let memory = mem(HEAP, u64::from(offset), 0);
                self.f.op(match width {
                    8 => I::I64Load(memory),
                    4 => I::I32Load(memory),
                    2 => I::I32Load16U(memory),
                    _ => I::I32Load8U(memory),
                });
                if width == 8 {
                    self.f.op(I::I64Const(i64::from_le_bytes(word)));
                    self.f.op(I::I64Eq);
                } else {
                    let [a, b, c, d, ..] = word;
                    self.f.op(I::I32Const(i32::from_le_bytes([a, b, c, d])));
                    self.f.op(I::I32Eq);
                }
                self.f.op(I::I32And);
            }
        }
        self.store(i)?;
        Ok(true)
    }

    /// Equality of two byte ranges, with no whole-string helper call.
    pub(super) fn str_range_eq(&mut self, i: u32, left: u32, right: u32) -> StageResult<()> {
        self.comp(left, 1)?;
        self.comp(right, 1)?;
        self.f.op(I::I32Eq);
        self.f
            .op(I::If(BlockType::Result(wasm_encoder::ValType::I32)));
        self.comp(left, 0)?;
        self.comp(left, 1)?;
        self.comp(right, 0)?;
        self.comp(right, 1)?;
        self.f.helper(Helper::BytesMismatch);
        self.comp(left, 1)?;
        self.f.op(I::I32Eq);
        self.f.op(I::Else);
        self.f.i32(0);
        self.f.op(I::End);
        self.store(i)
    }

    /// `char_from_scalar(point)`: `.Some(point)` when `point` is a scalar
    /// value (at most `0x10FFFF`, not a surrogate), else `.None`: each of
    /// the `char?`'s values (its niche's, `layout::variant_steps`) for
    /// `.Some` or `.None`, chosen by a `select`.
    pub(super) fn char_from_scalar(&mut self, i: u32, point: u32) -> StageResult<()> {
        let [p, ok] = self.f.locals([Val::I32, Val::I32]);
        self.comp(point, 0)?;
        self.f.set(p);
        self.f.get(p);
        self.f.i32(0x10_FFFF);
        self.f.op(I::I32LeU);
        self.f.get(p);
        self.f.i32(0xD800);
        self.f.op(I::I32Sub);
        self.f.i32(0x7FF);
        self.f.op(I::I32GtU);
        self.f.op(I::I32And);
        self.f.set(ok);
        // `char_from_scalar`'s result, a `char?`.
        let layout = self.enum_flat(self.ty(i))?;
        let some = crate::layout::variant_steps(&layout, 1);
        let none = crate::layout::variant_steps(&layout, 0);
        let values = &layout.mem.leaves;
        for (c, (s, n)) in some.iter().zip(&none).enumerate() {
            let s = crate::layout::value_or_zero(values, c, s.as_ref());
            let n = crate::layout::value_or_zero(values, c, n.as_ref());
            crate::layout::run_steps(&mut self.f, &s, &|f, _, _| f.get(p));
            crate::layout::run_steps(&mut self.f, &n, &|f, _, _| f.get(p));
            self.f.get(ok);
            self.f.op(I::Select);
        }
        self.store(i)
    }

    /// A host primitive (spec/std/README.md, "Standard library
    /// primitives"): the `hd:prim` import `name`. std declares each one
    /// (`string_lower`, `string_upper`, `snapshot_update`) with one string
    /// argument, which goes in the exchange buffer, its length the
    /// parameter; a string result comes back in the exchange buffer and is
    /// copied into a new buffer, and a scalar result is the import's own.
    pub(super) fn host_prim(&mut self, i: u32, name: &str, args: &[u32]) -> StageResult<()> {
        let t = self.ty(i);
        let result = if self.is_string(t) {
            None
        } else {
            Some(self.vals(t)?[0])
        };
        for a in args {
            self.push(*a)?;
        }
        self.f.helper(Helper::HostPrim {
            name: name.to_owned(),
            result,
        });
        self.store(i)
    }
}
