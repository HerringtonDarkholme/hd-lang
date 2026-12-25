//! The module builder's output validates and has the entry exports.

/// Fixed byte extraction agrees with an arithmetic modulo oracle, including
/// discarded high words and the signed boundary of each target word.
#[test]
fn constant_words_keep_their_modular_integer_value() {
    use hd_wasm::testing::emit::{integer_const, low_u32};
    use hd_wasm::testing::op::Op as I;

    for high in [0, 1, 0x7fff_ffff, 0x8000_0000, u64::from(u32::MAX)] {
        for low in [0, 1, 0x7fff_ffff, 0x8000_0000, u64::from(u32::MAX)] {
            let bits = (high << 32) | low;
            assert_eq!(u64::from(low_u32(bits)), bits % (1u64 << 32));
        }
    }
    let mut values = vec![i128::MIN, i128::MIN + 1, i128::MAX - 1, i128::MAX];
    for boundary in [
        0,
        1i128 << 7,
        1i128 << 8,
        1i128 << 15,
        1i128 << 16,
        1i128 << 31,
        1i128 << 32,
        1i128 << 63,
        1i128 << 64,
    ] {
        for offset in -1..=1 {
            values.push(boundary + offset);
            values.push(-boundary + offset);
        }
    }
    for value in values {
        for width in [32, 64] {
            let modulus = 1i128 << width;
            let sign = modulus / 2;
            let expected = (value.rem_euclid(modulus) + sign) % modulus - sign;
            let actual = match integer_const(value, width == 64) {
                I::I32Const(n) if width == 32 => i128::from(n),
                I::I64Const(n) if width == 64 => i128::from(n),
                other => panic!("wrong constant width: {other:?}"),
            };
            assert_eq!(actual, expected, "value={value}, width={width}");
        }
    }
}

/// A checked operation with a constant operand overflows exactly when the
/// other operand leaves `operand_range`: every 8-bit operand pair of `+`,
/// both orders of `-`, `*` and unary `-`, signed and unsigned.
#[test]
fn a_constant_operand_range_matches_the_exact_result() {
    use hd_tir::ir::PrimOp;
    use hd_wasm::testing::emit::{int_range, operand_range};
    for signed in [true, false] {
        let (min, max) = int_range(8, signed);
        for c in min..=max {
            for (op, c_left) in [
                (PrimOp::Add, false),
                (PrimOp::Sub, false),
                (PrimOp::Sub, true),
                (PrimOp::Mul, false),
            ] {
                let (lo, hi) = operand_range(op, c, c_left, (min, max));
                for x in min..=max {
                    let exact = match (op, c_left) {
                        (PrimOp::Add, _) => x + c,
                        (PrimOp::Sub, false) => x - c,
                        (PrimOp::Sub, true) => c - x,
                        _ => x * c,
                    };
                    let fits = (min..=max).contains(&exact);
                    assert_eq!((lo..=hi).contains(&x), fits, "{op:?} {c} {c_left} {x}");
                }
            }
        }
        let (lo, hi) = operand_range(PrimOp::Neg, 0, true, (min, max));
        for x in min..=max {
            assert_eq!((lo..=hi).contains(&x), (min..=max).contains(&-x));
        }
    }
}
