//! Arithmetic that is more than one of QBE's operations: division, and what
//! Wasm says of a float that x86-64 does not.

use super::func::{Func, Value, class};
use super::il::{Arg, Class};
use crate::layout::Builtin;
use crate::trap::Trap;
use crate::types::ValType;

/// Where the bits of an integer become negative.
const TOP: i64 = i64::MIN;

impl Func<'_, '_> {
    /// `op` of a value and a constant.
    fn with(&mut self, class: Class, op: &str, a: Arg, k: i64) -> Arg {
        self.make(class, op, &[a, Arg::Const(k)])
    }

    /// A quotient or a remainder. The machine traps a zero divisor and an
    /// overflow, and `signal.rs` tells the two apart.
    pub fn divide(&mut self, ty: ValType, signed: bool, remainder: bool) {
        let b = self.pop();
        let a = self.pop();
        if let Some(k) = b.constant()
            && let Some(r) = self.divide_by(ty, a.arg, k, signed, remainder)
        {
            return self.push(ty, r);
        }
        let of = class(ty);
        let op = match (signed, remainder) {
            (true, false) => "div",
            (false, false) => "udiv",
            (true, true) => "rem",
            (false, true) => "urem",
        };
        self.mark();
        if signed && remainder && b.constant().is_none() {
            // The machine divides, which overflows for the least value and
            // -1, though the remainder is 0: that of 1 is 0 too.
            let test = if ty == ValType::I32 { "ceqw" } else { "ceql" };
            let minus = self.with(Class::W, test, b.arg, -1);
            let one = Value { arg: Arg::Const(1), ty };
            let by = self.choose(minus, one, b);
            let r = self.make(of, op, &[a.arg, by]);
            return self.push(ty, r);
        }
        let r = self.make(of, op, &[a.arg, b.arg]);
        self.push(ty, r);
    }

    /// The same by the constant `k`, without the machine's division, or none
    /// if QBE does it as well or it can trap.
    fn divide_by(&mut self, ty: ValType, a: Arg, k: u64, signed: bool, remainder: bool) -> Option<Arg> {
        let narrow = ty == ValType::I32;
        let of = class(ty);
        #[allow(clippy::cast_possible_truncation, reason = "an i32's bits")]
        let by = match (signed, narrow) {
            (true, true) => i64::from(k as i32),
            _ => k.cast_signed(),
        };
        if k == 0 || signed && by == -1 && !remainder {
            return None;
        }
        if by == 1 || signed && by == -1 {
            return Some(if remainder { Arg::Const(0) } else { a });
        }
        let quotient = if signed {
            let most = if narrow { i64::from(i32::MIN) } else { i64::MIN };
            if by == most {
                return None;
            }
            let q = self.signed_quotient(a, by.unsigned_abs(), narrow);
            // A remainder has the sign of the dividend alone.
            if by < 0 && !remainder {
                self.make(of, "sub", &[Arg::Const(0), q])
            } else {
                q
            }
        } else {
            if k.is_power_of_two() {
                return None;
            }
            self.unsigned_quotient(a, k, narrow)
        };
        if !remainder {
            return Some(quotient);
        }
        let by = if signed { by.unsigned_abs().cast_signed() } else { by };
        let whole = self.with(of, "mul", quotient, by);
        Some(self.make(of, "sub", &[a, whole]))
    }

    /// `a / d` rounded to zero, for `d` of 2 or more: the high half of a
    /// multiplication, one more for a negative `a`.
    ///
    /// Granlund and Montgomery, "Division by invariant integers using
    /// multiplication" (1994), figure 5.2.
    #[allow(clippy::cast_possible_truncation, reason = "the low half is meant")]
    fn signed_quotient(&mut self, a: Arg, d: u64, narrow: bool) -> Arg {
        let log = u64::BITS - (d - 1).leading_zeros();
        if narrow {
            let m = (1_u64 << (31 + log)) / d + 1;
            let a = self.make(Class::L, "extsw", &[a]);
            let q = self.with(Class::L, "mul", a, m.cast_signed());
            let q = self.with(Class::L, "sar", q, (31 + log).into());
            let one = self.with(Class::L, "shr", a, 63);
            let q = self.make(Class::L, "add", &[q, one]);
            return self.make(Class::W, "truncl", &[q]);
        }
        let m = ((1_u128 << (63 + log)) / u128::from(d) + 1) as u64;
        let q = self.with(Class::L, "smulh", a, m.cast_signed());
        // The multiplier is of 65 bits: its top bit adds `a`.
        let q = self.make(Class::L, "add", &[q, a]);
        let q = self.with(Class::L, "sar", q, i64::from(log) - 1);
        let one = self.with(Class::L, "shr", a, 63);
        self.make(Class::L, "add", &[q, one])
    }

    /// `a / d` for `d` that is no power of two (the same paper, figure 4.2).
    fn unsigned_quotient(&mut self, a: Arg, d: u64, narrow: bool) -> Arg {
        let bits = if narrow { 32 } else { 64 };
        let magic = Magic::of(d, bits);
        let wide = if narrow { self.make(Class::L, "extuw", &[a]) } else { a };
        let high = |f: &mut Self, x: Arg| {
            if narrow {
                let p = f.with(Class::L, "mul", x, magic.multiplier.cast_signed());
                f.with(Class::L, "shr", p, 32)
            } else {
                f.with(Class::L, "umulh", x, magic.multiplier.cast_signed())
            }
        };
        let q = if magic.add {
            let h = high(self, wide);
            let half = self.make(Class::L, "sub", &[wide, h]);
            let half = self.with(Class::L, "shr", half, 1);
            let q = self.make(Class::L, "add", &[half, h]);
            self.with(Class::L, "shr", q, i64::from(magic.after) - 1)
        } else {
            let x = self.with(Class::L, "shr", wide, magic.before.into());
            let q = high(self, x);
            self.with(Class::L, "shr", q, magic.after.into())
        };
        if narrow { self.make(Class::W, "truncl", &[q]) } else { q }
    }

    /// The 128-bit product of two i64, the low half below.
    pub fn multiply_wide(&mut self, high: &str) {
        let b = self.pop().arg;
        let a = self.pop().arg;
        let low = self.make(Class::L, "mul", &[a, b]);
        let high = self.make(Class::L, high, &[a, b]);
        self.push(ValType::I64, low);
        self.push(ValType::I64, high);
    }

    pub fn add_wide(&mut self, subtract: bool) {
        let [d, c, b, a] = [self.pop(), self.pop(), self.pop(), self.pop()].map(|v| v.arg);
        let op = if subtract { "sub" } else { "add" };
        let low = self.make(Class::L, op, &[a, c]);
        let carry = if subtract { [a, c] } else { [low, a] };
        let carry = self.make(Class::W, "cultl", &carry);
        let carry = self.make(Class::L, "extuw", &[carry]);
        let high = self.make(Class::L, op, &[b, d]);
        let high = self.make(Class::L, op, &[high, carry]);
        self.push(ValType::I64, low);
        self.push(ValType::I64, high);
    }

    /// The bits of a float, and the class and the mask of all but its sign.
    fn bits(&mut self, a: Value) -> (Arg, Class, i64) {
        let (of, mask) = match a.ty {
            ValType::F32 => (Class::W, i64::from(i32::MAX)),
            _ => (Class::L, i64::MAX),
        };
        (self.make(of, "cast", &[a.arg]), of, mask)
    }

    pub fn absolute(&mut self) {
        let a = self.pop();
        let (bits, of, mask) = self.bits(a);
        let bits = self.with(of, "and", bits, mask);
        let r = self.make(class(a.ty), "cast", &[bits]);
        self.push(a.ty, r);
    }

    pub fn copy_sign(&mut self) {
        let b = self.pop();
        let a = self.pop();
        let (sign, _, _) = self.bits(b);
        let (bits, of, mask) = self.bits(a);
        let bits = self.with(of, "and", bits, mask);
        let sign = self.with(of, "and", sign, !mask);
        let bits = self.make(of, "or", &[bits, sign]);
        let r = self.make(class(a.ty), "cast", &[bits]);
        self.push(a.ty, r);
    }

    /// The least or the greatest of two floats. x86-64's takes the second if
    /// they compare equal or one is no number, where Wasm wants the right
    /// zero, and a quiet NaN.
    pub fn extreme(&mut self, least: bool) {
        let b = self.pop();
        let a = self.pop();
        let of = class(a.ty);
        let wide = of == Class::D;
        let op = |narrow: &'static str, name: &'static str| if wide { name } else { narrow };
        let less = self.make(Class::W, op("clts", "cltd"), &[a.arg, b.arg]);
        let more = self.make(Class::W, op("cgts", "cgtd"), &[a.arg, b.arg]);
        let (first, second) = if least { (less, more) } else { (more, less) };

        // Equal, or not comparable: the zeros' signs join, a NaN stays one.
        let (x, integer, _) = self.bits(a);
        let (y, _, _) = self.bits(b);
        let zero = self.make(integer, if least { "or" } else { "and" }, &[x, y]);
        let zero = self.make(of, "cast", &[zero]);
        let nan = self.make(of, "add", &[a.arg, b.arg]);
        let ty = a.ty;
        let equal = self.make(Class::W, op("ceqs", "ceqd"), &[a.arg, b.arg]);
        let value = |arg| Value { arg, ty };
        let r = self.choose(equal, value(zero), value(nan));
        let r = self.choose(second, b, value(r));
        let r = self.choose(first, a, value(r));
        self.push(ty, r);
    }

    /// A float to an integer, rounded to zero. The machine converts to 64
    /// bits, and gives the least value for what no 64 bits hold, so one
    /// comparison finds every value that is not in range.
    pub fn truncate(&mut self, to: ValType, signed: bool, saturate: bool) {
        let a = self.pop();
        let wide = if a.ty == ValType::F32 { "stosi" } else { "dtosi" };
        let x = self.make(Class::L, wide, &[a.arg]);
        let (good, r) = match (to, signed) {
            (ValType::I32, true) => {
                let r = self.make(Class::W, "truncl", &[x]);
                let again = self.make(Class::L, "extsw", &[r]);
                (self.make(Class::W, "ceql", &[again, x]), r)
            }
            (ValType::I32, false) => {
                let r = self.make(Class::W, "truncl", &[x]);
                let high = self.with(Class::L, "shr", x, 32);
                (self.with(Class::W, "ceql", high, 0), r)
            }
            (_, true) => (self.with(Class::W, "cnel", x, TOP), x),
            (_, false) => (self.with(Class::W, "csgel", x, 0), x),
        };
        let (slow, fast, end) = (self.new_label(), self.new_label(), self.new_label());
        self.il.jnz(good, fast, slow);
        self.il.label(slow);
        let a = if a.ty == ValType::F32 { self.make(Class::D, "exts", &[a.arg]) } else { a.arg };
        if !saturate {
            self.check_range(a, to, signed);
        }
        let builtin = match (to, signed) {
            (ValType::I32, true) => Builtin::I32S,
            (ValType::I32, false) => Builtin::I32U,
            (_, true) => Builtin::I64S,
            (_, false) => Builtin::I64U,
        };
        let far = self.builtin(builtin, &[(Class::D, a)], true);
        let far = if to == ValType::I32 { self.make(Class::W, "truncl", &[far]) } else { far };
        // A phi names the block its value comes from.
        let from = self.new_label();
        self.il.label(from);
        self.il.jmp(end);
        self.il.label(fast);
        self.il.label(end);
        let to_value = self.temporary();
        self.il.phi(to_value, class(to), (from, far), (fast, r));
        self.push(to, Arg::Tmp(to_value));
    }

    /// Stops unless the f64 `a` is in the range of `to`.
    fn check_range(&mut self, a: Arg, to: ValType, signed: bool) {
        let bound = |v: f64| Arg::Const(v.to_bits().cast_signed());
        // The first values past each end; -2^31 - 1 is an f64, and what
        // follows -2^63 is not.
        let (low, high) = match (to, signed) {
            (ValType::I32, true) => (self.make(Class::W, "cgtd", &[a, bound(-2_147_483_649.0)]), 2_147_483_648.0),
            (ValType::I32, false) => (self.make(Class::W, "cgtd", &[a, bound(-1.0)]), 4_294_967_296.0),
            (_, true) => (self.make(Class::W, "cged", &[a, bound(-9_223_372_036_854_775_808.0)]), 9_223_372_036_854_775_808.0),
            (_, false) => (self.make(Class::W, "cgtd", &[a, bound(-1.0)]), 18_446_744_073_709_551_616.0),
        };
        let high = self.make(Class::W, "cltd", &[a, bound(high)]);
        let good = self.make(Class::W, "and", &[low, high]);
        let bad = self.with(Class::W, "ceqw", good, 0);
        let nan = self.make(Class::W, "cuod", &[a, a]);
        self.trap_if(bad, Trap::IntegerOverflow, Some(nan));
    }
}

/// How to divide by a constant: `(x >> before) * multiplier >> bits >> after`,
/// where `add` says that the multiplier has one more bit, a one.
#[derive(Debug, PartialEq, Eq)]
struct Magic {
    multiplier: u64,
    before: u32,
    after: u32,
    add: bool,
}

impl Magic {
    #[allow(clippy::cast_possible_truncation, reason = "checked, or the top bit is `add`")]
    fn of(d: u64, bits: u32) -> Magic {
        let log = u64::BITS - (d - 1).leading_zeros();
        // An even divisor's zeros can go first: the dividend is shorter then.
        for before in [0, d.trailing_zeros()] {
            let odd = u128::from(d >> before);
            for after in 0..log - before {
                let power = 1_u128 << (bits + after);
                let m = power.div_ceil(odd);
                if m >> bits == 0 && m * odd - power <= 1 << (after + before) {
                    let multiplier = m as u64;
                    return Magic { multiplier, before, after, add: false };
                }
            }
        }
        // 2^(bits + log) / d, rounded up: d is no power of two.
        let m = if bits + log == 128 { u128::MAX / u128::from(d) } else { (1_u128 << (bits + log)) / u128::from(d) } + 1;
        let low = if bits == 64 { u64::MAX } else { u64::from(u32::MAX) };
        Magic { multiplier: m as u64 & low, before: 0, after: log, add: true }
    }
}

#[cfg(test)]
mod tests {
    use super::Magic;

    fn divide(x: u64, magic: &Magic, bits: u32) -> u64 {
        let high = |x: u64| ((u128::from(x) * u128::from(magic.multiplier)) >> bits) as u64;
        if magic.add {
            let h = high(x);
            ((x - h) / 2 + h) >> (magic.after - 1)
        } else {
            high(x >> magic.before) >> magic.after
        }
    }

    #[test]
    fn a_multiplication_divides() {
        for bits in [32, 64] {
            let most = if bits == 32 { u64::from(u32::MAX) } else { u64::MAX };
            let near = |x: u64| (0..40).flat_map(move |k| [x.saturating_sub(k), x.saturating_add(k)]);
            let of_two = (0..bits).map(|k| 1_u64 << k);
            for d in (3..2000).chain(of_two.flat_map(near)).chain(near(most)).filter(|d| *d <= most) {
                if d < 3 || d.is_power_of_two() {
                    continue;
                }
                let magic = Magic::of(d, bits);
                let last = most / d * d;
                for x in near(last).chain(near(most)).chain(near(d)).chain(near(most / 2)).filter(|x| *x <= most) {
                    assert_eq!(divide(x, &magic, bits), x / d, "{x} / {d} of {bits} bits: {magic:?}");
                }
            }
        }
    }
}
