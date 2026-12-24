//! Constant numeric conversions and comparisons for the existing forward walk.
//! LLVM's `ConstantFoldCastOperand` likewise folds after concrete source and
//! destination types are known. hd has fixed integer widths and two IEEE
//! widths, so every operation below costs O(1), without an evaluator walk.

use hd_base::WasmTarget;
use hd_tir::ir::PrimOp;
use hd_types::{Prim, Ty};

#[must_use]
pub fn primitive(ty: Ty) -> Option<Prim> {
    Prim::ALL.into_iter().find(|&p| Ty::prim(p) == ty)
}

/// An integer type's width and signedness; `usize` has the width of
/// target `t` (`types.usize.behavior`).
#[must_use]
pub fn integer_type(p: Prim, t: WasmTarget) -> Option<(u32, bool)> {
    Some(match p {
        Prim::I8 => (8, true),
        Prim::I16 => (16, true),
        Prim::I32 => (32, true),
        Prim::I64 => (64, true),
        Prim::U8 => (8, false),
        Prim::U16 => (16, false),
        Prim::U32 => (32, false),
        Prim::Usize => (u32::from(t.ptr_bits()), false),
        Prim::U64 => (64, false),
        _ => return None,
    })
}

fn integer(p: Prim, bits: u64, t: WasmTarget) -> Option<u64> {
    let (width, signed) = integer_type(p, t)?;
    let shift = u64::BITS - width;
    Some(if signed {
        ((bits << shift).cast_signed() >> shift).cast_unsigned()
    } else {
        bits << shift >> shift
    })
}

/// TIR stores every float literal as f64 bits, even when its type is f32.
/// Match emission's rounding to the operand's width before using its value.
#[allow(clippy::cast_possible_truncation)]
fn float(p: Prim, bits: u64) -> f64 {
    let value = f64::from_bits(bits);
    if p == Prim::F32 {
        f64::from(value as f32)
    } else {
        value
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
#[must_use]
pub fn convert(from: Prim, to: Prim, bits: u64, t: WasmTarget) -> Option<u64> {
    // The typed conversion paths below reject nonnumeric families themselves.
    if from.is_float() {
        let value = float(from, bits);
        return Some(match to {
            Prim::I8 => i64::from(value as i8).cast_unsigned(),
            Prim::I16 => i64::from(value as i16).cast_unsigned(),
            Prim::I32 => i64::from(value as i32).cast_unsigned(),
            Prim::I64 => (value as i64).cast_unsigned(),
            Prim::U8 => u64::from(value as u8),
            Prim::U16 => u64::from(value as u16),
            Prim::U32 => u64::from(value as u32),
            Prim::Usize if t == WasmTarget::Wasm32 => u64::from(value as u32),
            Prim::U64 | Prim::Usize => value as u64,
            Prim::F32 => f64::from(value as f32).to_bits(),
            Prim::F64 => value.to_bits(),
            _ => return None,
        });
    }
    let bits = integer(from, bits, t)?;
    if to.is_integer() {
        return integer(to, bits, t);
    }
    // Cast straight to f32, without an intermediate f64 rounding.
    Some(match (from.is_unsigned(), to) {
        (true, Prim::F32) => f64::from(bits as f32).to_bits(),
        (false, Prim::F32) => f64::from(bits.cast_signed() as f32).to_bits(),
        (true, Prim::F64) => (bits as f64).to_bits(),
        (false, Prim::F64) => (bits.cast_signed() as f64).to_bits(),
        _ => return None,
    })
}

fn compare<T: PartialOrd + Copy>(op: PrimOp, left: T, right: T) -> Option<u64> {
    Some(u64::from(match op {
        PrimOp::Eq => left == right,
        PrimOp::Ne => left != right,
        PrimOp::Lt => left < right,
        PrimOp::Le => left <= right,
        PrimOp::Gt => left > right,
        PrimOp::Ge => left >= right,
        _ => return None,
    }))
}

#[must_use]
pub fn comparison(op: PrimOp, p: Prim, left: u64, right: u64, t: WasmTarget) -> Option<u64> {
    if p.is_float() {
        return compare(op, float(p, left), float(p, right));
    }
    if p.is_integer() {
        let (left, right) = (integer(p, left, t)?, integer(p, right, t)?);
        return if p.is_unsigned() {
            compare(op, left, right)
        } else {
            compare(op, left.cast_signed(), right.cast_signed())
        };
    }
    if matches!(p, Prim::Bool | Prim::Char) {
        return compare(op, left, right);
    }
    None
}

/// Integer `op` on `left` and `right` of `p` (`right` alone for `Neg` and
/// `Not`), or `None` where a debug build panics at run time (overflow, a
/// zero divisor, a shift count past the width), so a folded result is the
/// same in every build. `usize` has the width of target `t`.
#[must_use]
pub fn arithmetic(op: PrimOp, p: Prim, left: u64, right: u64, t: WasmTarget) -> Option<u64> {
    let (width, signed) = integer_type(p, t)?;
    let value = |bits| {
        let b = integer(p, bits, t).unwrap_or(bits);
        if signed {
            i128::from(b.cast_signed())
        } else {
            i128::from(b)
        }
    };
    let (x, y) = (value(left), value(right));
    // A shift count has a type of its own: its bits as given, not read
    // at `p`'s width, which would wrap a count past it into range.
    let shift = u32::try_from(right).ok().filter(|&s| s < width);
    let exact = match op {
        PrimOp::Add => x + y,
        PrimOp::Sub => x - y,
        PrimOp::Mul => x * y,
        PrimOp::Div | PrimOp::Rem if y == 0 => return None,
        PrimOp::Div => x / y,
        PrimOp::Rem => x % y,
        PrimOp::Neg => -y,
        PrimOp::Shr => x >> shift?,
        // These never leave the width, nor panic.
        PrimOp::Shl => return integer(p, left << shift?, t),
        PrimOp::BitAnd => return integer(p, left & right, t),
        PrimOp::BitOr => return integer(p, left | right, t),
        PrimOp::BitXor => return integer(p, left ^ right, t),
        PrimOp::Not => return integer(p, !right, t),
        _ => return None,
    };
    let least = if signed { -(1_i128 << (width - 1)) } else { 0 };
    let fits = (least..least + (1_i128 << width)).contains(&exact);
    let bits = i64::try_from(exact)
        .map(i64::cast_unsigned)
        .or_else(|_| u64::try_from(exact));
    integer(p, bits.ok().filter(|_| fits)?, t)
}

/// Integer bounds are constant results of the existing `int_min`/`int_max`
/// intrinsics; an open result remains a call until its instance closes.
#[must_use]
pub fn integer_bound(ty: Ty, minimum: bool, t: WasmTarget) -> Option<u64> {
    let (width, signed) = integer_type(primitive(ty)?, t)?;
    integer_bound_bits(width, signed, minimum)
}

/// Bound bits for constant folding and raw-width queries. Invalid metadata
/// returns no bound instead of shifting beyond the `u64` representation.
#[must_use]
pub fn integer_bound_bits(width: u32, signed: bool, minimum: bool) -> Option<u64> {
    let mask = u64::MAX.checked_shr(u64::BITS.checked_sub(width)?)?;
    Some(match (minimum, signed) {
        (true, true) => u64::MAX.checked_shl(width.checked_sub(1)?)?,
        (true, false) => 0,
        (false, true) => mask >> 1,
        (false, false) => mask,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const W32: WasmTarget = WasmTarget::Wasm32;

    #[test]
    fn arithmetic_is_exact_or_none_where_a_debug_build_panics() {
        use PrimOp::{Add, Div, Not, Shl, Shr, Sub};
        assert_eq!(arithmetic(Add, Prim::U8, 250, 5, W32), Some(255));
        assert_eq!(arithmetic(Add, Prim::U8, 250, 6, W32), None);
        assert_eq!(arithmetic(Sub, Prim::I32, 0, 1, W32), Some(u64::MAX));
        assert_eq!(arithmetic(Div, Prim::I8, 0x80, u64::MAX, W32), None);
        assert_eq!(arithmetic(Div, Prim::U16, 7, 0, W32), None);
        assert_eq!(arithmetic(Not, Prim::U8, 0, 0, W32), Some(255));
        assert_eq!(arithmetic(Shl, Prim::U8, 0x81, 1, W32), Some(2));
        assert_eq!(arithmetic(Shl, Prim::U8, 1, 8, W32), None);
        // An `i32` shifted by the `u64` count 2^32 is an invalid shift.
        assert_eq!(arithmetic(Shr, Prim::I32, 1, 1 << 32, W32), None);
        assert_eq!(arithmetic(Shl, Prim::I32, 1, u64::MAX, W32), None);
        assert_eq!(arithmetic(Shr, Prim::I8, 0x80, 7, W32), Some(u64::MAX));
        assert_eq!(
            arithmetic(Add, Prim::Usize, u64::from(u32::MAX), 1, W32),
            None
        );
    }

    /// A `usize` folds at its target's width (`types.usize.width.wasm64`).
    #[test]
    fn usize_folds_at_the_target_width() {
        use PrimOp::{Add, Lt, Shl};
        const W64: WasmTarget = WasmTarget::Wasm64;
        let past = u64::from(u32::MAX);
        assert_eq!(arithmetic(Add, Prim::Usize, past, 1, W64), Some(past + 1));
        assert_eq!(arithmetic(Add, Prim::Usize, u64::MAX, 1, W64), None);
        assert_eq!(arithmetic(Shl, Prim::Usize, 1, 32, W32), None);
        assert_eq!(arithmetic(Shl, Prim::Usize, 1, 32, W64), Some(1 << 32));
        assert_eq!(comparison(Lt, Prim::Usize, 1, 1 << 32, W32), Some(0));
        assert_eq!(comparison(Lt, Prim::Usize, 1, 1 << 32, W64), Some(1));
        assert_eq!(convert(Prim::U64, Prim::Usize, 1 << 32, W32), Some(0));
        assert_eq!(convert(Prim::U64, Prim::Usize, 1 << 32, W64), Some(1 << 32));
        assert_eq!(integer_bound(Ty::prim(Prim::Usize), false, W32), Some(past));
        assert_eq!(
            integer_bound(Ty::prim(Prim::Usize), false, W64),
            Some(u64::MAX)
        );
    }

    #[test]
    fn conversions_accept_exactly_the_numeric_primitive_pairs() {
        for from in Prim::ALL {
            for to in Prim::ALL {
                let numeric =
                    (from.is_integer() || from.is_float()) && (to.is_integer() || to.is_float());
                assert_eq!(
                    convert(from, to, 0, W32),
                    numeric.then_some(0),
                    "{from:?} -> {to:?}"
                );
                if !numeric {
                    for bits in [1, u64::MAX, f64::NAN.to_bits()] {
                        assert_eq!(convert(from, to, bits, W32), None, "{from:?} -> {to:?}");
                    }
                }
            }
        }
        for p in [Prim::F32, Prim::F64, Prim::Bool, Prim::Char, Prim::String] {
            for minimum in [false, true] {
                assert_eq!(integer_bound(Ty::prim(p), minimum, W32), None, "{p:?}");
            }
        }
    }

    #[test]
    fn comparisons_keep_noncomparison_operations_and_strings_unfolded() {
        for op in PrimOp::ALL {
            if matches!(
                op,
                PrimOp::Eq | PrimOp::Ne | PrimOp::Lt | PrimOp::Le | PrimOp::Gt | PrimOp::Ge
            ) {
                continue;
            }
            for p in Prim::ALL {
                assert_eq!(comparison(op, p, 0, 1, W32), None, "{op:?} on {p:?}");
            }
        }
        for op in [
            PrimOp::Eq,
            PrimOp::Ne,
            PrimOp::Lt,
            PrimOp::Le,
            PrimOp::Gt,
            PrimOp::Ge,
        ] {
            assert_eq!(comparison(op, Prim::String, 0, 1, W32), None, "{op:?}");
        }
        for p in [Prim::Bool, Prim::Char] {
            assert_eq!(comparison(PrimOp::Eq, p, 1, 1, W32), Some(1));
            assert_eq!(comparison(PrimOp::Ne, p, 1, 1, W32), Some(0));
            assert_eq!(comparison(PrimOp::Lt, p, 0, 1, W32), Some(1));
        }
    }

    #[test]
    fn integer_canonicalization_and_wrapping_cover_every_width() {
        for (signed, min, max) in [
            (Prim::I8, -128i64, 127i64),
            (Prim::I16, -32768, 32767),
            (Prim::I32, -2_147_483_648, 2_147_483_647),
            (Prim::I64, i64::MIN, i64::MAX),
        ] {
            assert_eq!(
                integer_bound(Ty::prim(signed), true, W32),
                Some(min.cast_unsigned())
            );
            assert_eq!(
                integer_bound(Ty::prim(signed), false, W32),
                Some(max.cast_unsigned())
            );
        }
        assert_eq!(integer_bound_bits(0, false, true), None);
        assert_eq!(integer_bound_bits(65, true, false), None);
        for signed in [Prim::I8, Prim::I16, Prim::I32, Prim::I64] {
            assert_eq!(convert(Prim::U64, signed, u64::MAX, W32), Some(u64::MAX));
            assert_eq!(comparison(PrimOp::Lt, signed, u64::MAX, 0, W32), Some(1));
        }
        for (unsigned, max) in [
            (Prim::U8, 255),
            (Prim::U16, 65535),
            (Prim::U32, 4_294_967_295),
            (Prim::Usize, 4_294_967_295),
            (Prim::U64, u64::MAX),
        ] {
            assert_eq!(convert(Prim::I64, unsigned, u64::MAX, W32), Some(max));
            assert_eq!(comparison(PrimOp::Gt, unsigned, u64::MAX, 0, W32), Some(1));
            assert_eq!(integer_bound(Ty::prim(unsigned), true, W32), Some(0));
            assert_eq!(integer_bound(Ty::prim(unsigned), false, W32), Some(max));
        }
        assert_eq!(convert(Prim::I8, Prim::I64, 255, W32), Some(u64::MAX));
        assert_eq!(convert(Prim::U8, Prim::I64, 255, W32), Some(255));
        assert_eq!(
            convert(Prim::U64, Prim::I8, 128, W32),
            Some((-128i64).cast_unsigned())
        );
    }

    #[test]
    fn floating_casts_saturate_and_preserve_signed_zero_and_rounding() {
        assert_eq!(
            convert(Prim::F64, Prim::I8, f64::INFINITY.to_bits(), W32),
            Some(127)
        );
        assert_eq!(
            convert(Prim::F64, Prim::I8, f64::NEG_INFINITY.to_bits(), W32),
            Some((-128i64).cast_unsigned())
        );
        assert_eq!(
            convert(Prim::F64, Prim::U64, f64::INFINITY.to_bits(), W32),
            Some(u64::MAX)
        );
        assert_eq!(
            convert(Prim::F64, Prim::I64, f64::NAN.to_bits(), W32),
            Some(0)
        );
        assert_eq!(
            convert(Prim::F64, Prim::U32, (-1.5f64).to_bits(), W32),
            Some(0)
        );
        assert_eq!(
            convert(Prim::F64, Prim::F32, (-0.0f64).to_bits(), W32),
            Some((-0.0f64).to_bits())
        );
        // Just above a binary32 halfway point, lost by an intermediate f64.
        let value = (1u64 << 63) + (1u64 << 39) + 1;
        let rounded = f64::from(f32::from_bits(0x5f00_0001)).to_bits();
        assert_eq!(convert(Prim::U64, Prim::F32, value, W32), Some(rounded));
        assert_eq!(
            comparison(PrimOp::Eq, Prim::F64, f64::NAN.to_bits(), 0, W32),
            Some(0)
        );
        assert_eq!(
            comparison(PrimOp::Ne, Prim::F64, f64::NAN.to_bits(), 0, W32),
            Some(1)
        );
    }

    #[test]
    fn f32_operands_round_before_comparisons_and_casts() {
        // These f64 payloads are not already rounded to the TIR type.
        let near_one = 1.000_000_01f64.to_bits();
        let one = 1.0f64.to_bits();
        for (op, expected) in [
            (PrimOp::Eq, 1),
            (PrimOp::Ne, 0),
            (PrimOp::Lt, 0),
            (PrimOp::Le, 1),
            (PrimOp::Gt, 0),
            (PrimOp::Ge, 1),
        ] {
            assert_eq!(
                comparison(op, Prim::F32, near_one, one, W32),
                Some(expected)
            );
            assert_eq!(
                comparison(op, Prim::F32, one, near_one, W32),
                Some(expected)
            );
        }
        assert_eq!(
            comparison(PrimOp::Eq, Prim::F64, near_one, one, W32),
            Some(0)
        );
        assert_eq!(
            convert(Prim::F32, Prim::F64, 16_777_217.0f64.to_bits(), W32),
            Some(16_777_216.0f64.to_bits())
        );
        for to in [
            Prim::I8,
            Prim::I16,
            Prim::I32,
            Prim::I64,
            Prim::U8,
            Prim::U16,
            Prim::U32,
            Prim::U64,
            Prim::Usize,
        ] {
            assert_eq!(
                convert(Prim::F32, to, 1.999_999_99f64.to_bits(), W32),
                Some(2)
            );
        }
        assert_eq!(
            convert(Prim::F32, Prim::I64, (-0.999_999_99f64).to_bits(), W32),
            Some(u64::MAX)
        );
        assert_eq!(
            convert(Prim::F64, Prim::I64, 1.999_999_99f64.to_bits(), W32),
            Some(1)
        );
    }
}
