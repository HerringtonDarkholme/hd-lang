//! `std.simd`'s one vector operation with no reference body, a constant
//! vector (docs/future-work/SIMD.md), in its memory form: lane `i` at byte
//! `i * size_of(T)`, little-endian, as 8-byte words (one narrower word
//! below 8 bytes). Every other `VecOp` is a call of its reference body by
//! then (`hd_driver`'s `simd_reference_calls`). SIMD stage 4 replaces this
//! with `v128.const`. Cost: one constant per word.

use hd_base::{NotImplemented, Stage, StageResult};
use hd_tir::ir::{Ref, VecOp};

use super::Em;
use crate::op::Op as I;

impl Em<'_, '_, '_> {
    /// `Vector` instruction `i` of operation word `op` on operand record
    /// `rec`.
    pub(super) fn vector(&mut self, i: u32, op: u32, rec: u32) -> StageResult<()> {
        let bug = |what| NotImplemented::bug(Stage::Emit, what);
        // ruled out: `simd_reference_calls` makes every other operation
        // its reference body's call before a backend reads the body.
        if VecOp::from_u32(op) != Some(VecOp::Const) {
            return Err(bug("a `std.simd` operation with a reference body"));
        }
        let s = hd_layout::vector_shape(self.pool(), self.env(), self.ty(i))
            .unwrap_or_else(|| Err(bug("a vector of no vector type")))?;
        let width = s.lane_bytes() * 8;
        let bytes = (s.lanes * s.lane_bytes()).min(8);
        for lanes in self.rec(rec).chunks((bytes / s.lane_bytes()) as usize) {
            let word = lanes.iter().rev().fold(0, |w, &r| {
                let bits = self.b.consts[(r & !Ref::CONST_BIT) as usize].1;
                w << width | bits & (u64::MAX >> (64 - width))
            });
            self.f.op(I::I64Const(word.cast_signed()));
            if bytes < 8 {
                self.f.op(I::I32WrapI64);
            }
        }
        self.store(i)
    }
}
