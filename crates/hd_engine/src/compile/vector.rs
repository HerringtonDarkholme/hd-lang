//! The instructions of 128-bit vectors.

use wasmparser::Operator;

use super::func::{Func, Value};
use super::il::{Arg, Class};
use crate::types::ValType::{I32, I64, V128};

fn halves(bytes: [u8; 16]) -> [Arg; 2] {
    let bits = u128::from_le_bytes(bytes);
    #[allow(clippy::cast_possible_truncation, reason = "the two halves")]
    [bits as u64, (bits >> 64) as u64].map(|half| Arg::Const(half.cast_signed()))
}

impl Func<'_, '_> {
    fn vector_op(&mut self, op: &str, args: &[Arg]) {
        let r = self.make(Class::D, op, args);
        self.push(V128, r);
    }

    fn vector_constant(&mut self, bytes: [u8; 16]) -> Arg {
        self.make(Class::D, "vpack", &halves(bytes))
    }

    fn vector_not(&mut self) {
        let a = self.pop().arg;
        let ones = self.vector_constant([0xFF; 16]);
        self.vector_op("vxor", &[a, ones]);
    }

    fn vector_shift(&mut self, op: &str, bits: u64) -> bool {
        let Some(k) = self.pop().constant() else {
            return false;
        };
        let a = self.pop().arg;
        self.vector_op(op, &[a, Arg::Const((k % bits).cast_signed())]);
        true
    }

    /// Whether no lane is zero, given which lanes equal zero.
    fn no_lane(&mut self, equal: &str) {
        let a = self.pop().arg;
        let zero = self.vector_constant([0; 16]);
        let zeros = self.make(Class::D, equal, &[a, zero]);
        let mask = self.make(Class::W, "vmask", &[zeros]);
        let r = self.make(Class::W, "ceqw", &[mask, Arg::Const(0)]);
        self.push(I32, r);
    }

    fn shuffle(&mut self, lanes: [u8; 16]) {
        let b = self.pop().arg;
        let a = self.pop().arg;
        // The machine takes a zero for an index of 128 or more.
        let from = |first: u8| lanes.map(|lane| if lane & 16 == first { lane & 15 } else { 0x80 });
        let mut parts = Vec::new();
        for (source, lanes) in [(a, from(0)), (b, from(16))] {
            if lanes != [0x80; 16] {
                let lanes = self.vector_constant(lanes);
                parts.push(self.make(Class::D, "vpshufb", &[source, lanes]));
            }
        }
        match parts[..] {
            [one] => self.push(V128, one),
            _ => self.vector_op("vor", &parts),
        }
    }

    /// Writes `operator`, or says that it has none of these.
    pub fn vector(&mut self, operator: &Operator<'_>) -> bool {
        use Operator as O;
        match operator {
            O::V128Const { value } => {
                let r = self.vector_constant(*value.bytes());
                self.push(V128, r);
            }
            O::V128And => self.binary(V128, "vand"),
            O::V128Or => self.binary(V128, "vor"),
            O::V128Xor => self.binary(V128, "vxor"),
            O::V128Not => self.vector_not(),
            O::V128Bitselect => {
                let [c, b, a] = [self.pop(), self.pop(), self.pop()].map(|v| v.arg);
                let r = self.make(Class::D, "vxor", &[a, b]);
                let r = self.make(Class::D, "vand", &[r, c]);
                self.vector_op("vxor", &[r, b]);
            }
            O::V128AnyTrue => {
                let a = self.pop().arg;
                let low = self.make(Class::L, "vlo", &[a]);
                let high = self.make(Class::L, "vhi", &[a]);
                let either = self.make(Class::L, "or", &[low, high]);
                let r = self.make(Class::W, "cnel", &[either, Arg::Const(0)]);
                self.push(I32, r);
            }
            O::I8x16Bitmask => {
                let a = self.pop().arg;
                let r = self.make(Class::W, "vmask", &[a]);
                self.push(I32, r);
            }
            O::I8x16AllTrue => self.no_lane("veq8"),
            O::I32x4AllTrue => self.no_lane("veq32"),
            O::I64x2AllTrue => self.no_lane("veq64"),
            O::I8x16Eq => self.binary(V128, "veq8"),
            O::I32x4Eq => self.binary(V128, "veq32"),
            O::I64x2Eq => self.binary(V128, "veq64"),
            O::I8x16Ne => {
                self.binary(V128, "veq8");
                self.vector_not();
            }
            O::I32x4Ne => {
                self.binary(V128, "veq32");
                self.vector_not();
            }
            O::I8x16LtU => {
                let b = self.pop();
                let a = self.pop();
                let least = self.make(Class::D, "vminu8", &[a.arg, b.arg]);
                self.vector_op("veq8", &[least, b.arg]);
                self.vector_not();
            }
            O::I8x16LtS => {
                let b = self.pop();
                let a = self.pop();
                self.vector_op("vgts8", &[b.arg, a.arg]);
            }
            O::I8x16GtS => self.binary(V128, "vgts8"),
            O::I32x4LeU => {
                let b = self.pop();
                let a = self.pop();
                let least = self.make(Class::D, "vminu32", &[a.arg, b.arg]);
                self.vector_op("veq32", &[least, a.arg]);
            }
            O::I8x16Add => self.binary(V128, "vadd8"),
            O::I8x16Sub => self.binary(V128, "vsub8"),
            O::I8x16SubSatU => self.binary(V128, "vsubus8"),
            O::I8x16AddSatU => self.binary(V128, "vaddus8"),
            O::I8x16MinU => self.binary(V128, "vminu8"),
            O::I32x4MinU => self.binary(V128, "vminu32"),
            O::I16x8Mul => self.binary(V128, "vmul16"),
            O::I32x4DotI16x8S => self.binary(V128, "vdot"),
            O::I64x2Add => self.binary(V128, "vadd64"),
            O::I64x2Mul => {
                let b = self.pop().arg;
                let a = self.pop().arg;
                let halves = ["vlo", "vhi"].map(|half| {
                    let x = self.make(Class::L, half, &[a]);
                    let y = self.make(Class::L, half, &[b]);
                    self.make(Class::L, "mul", &[x, y])
                });
                self.vector_op("vpack", &halves);
            }
            O::I16x8Shl => return self.vector_shift("vshl16", 16),
            O::I16x8ShrU => return self.vector_shift("vshr16", 16),
            O::I32x4ShrU => return self.vector_shift("vshr32", 32),
            O::I64x2ShrU => return self.vector_shift("vshr64", 64),
            O::I8x16ShrU => {
                let Some(k) = self.pop().constant() else {
                    return false;
                };
                // The bits of a lane's neighbour come too, and go.
                let k = u8::try_from(k % 8).unwrap_or(0);
                self.push(I32, Arg::Const(k.into()));
                self.vector_shift("vshr16", 16);
                let mask = self.vector_constant([0xFF >> k; 16]);
                let a = self.pop().arg;
                self.vector_op("vand", &[a, mask]);
            }
            O::I8x16Splat => self.splat("vsplat8"),
            O::I32x4Splat => self.splat("vsplat32"),
            O::I64x2Splat => self.splat("vsplat64"),
            O::I16x8Splat => {
                let a = self.pop().arg;
                let low = self.make(Class::L, "extuh", &[a]);
                let four = self.make(Class::L, "mul", &[low, Arg::Const(0x0001_0001_0001_0001)]);
                self.vector_op("vpack", &[four, four]);
            }
            O::I64x2ExtractLane { lane } => {
                let a = self.pop().arg;
                let r = self.make(Class::L, if *lane == 0 { "vlo" } else { "vhi" }, &[a]);
                self.push(I64, r);
            }
            O::I8x16Swizzle => {
                // An index of 16 or more, plus 112, has the top bit.
                let Value { arg: lanes, .. } = self.pop();
                let a = self.pop().arg;
                let more = self.vector_constant([0x70; 16]);
                let lanes = self.make(Class::D, "vaddus8", &[lanes, more]);
                self.vector_op("vpshufb", &[a, lanes]);
            }
            O::I8x16Shuffle { lanes } => self.shuffle(*lanes),
            _ => return false,
        }
        true
    }

    fn splat(&mut self, op: &str) {
        let a = self.pop().arg;
        self.vector_op(op, &[a]);
    }
}
