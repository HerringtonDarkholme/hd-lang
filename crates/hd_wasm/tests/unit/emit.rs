mod borrow;
mod control;
mod payload;
mod refs;
mod shape;
mod susp;
mod value;

mod frame_ref_tests {
    use hd_wasm::testing::emit::*;

    use hd_wasm::testing::module::Func;

    use hd_wasm::testing::frame_referents::{Plan, Referent};

    #[test]
    fn simultaneous_fields_keep_distinct_owners() {
        let plan = Plan {
            guards: vec![],
            refs: vec![
                Referent {
                    guard: None,
                    value: 0,
                },
                Referent {
                    guard: None,
                    value: 1,
                },
            ],
        };
        let mut f = Func::default();
        let saved = FrameRefs::new(hd_base::LocalId::from_raw(0), plan, &mut f);
        assert_eq!(saved.held.len(), 2);
        assert_eq!(saved.slots, [0, 1]);
        assert_eq!(saved.conditional, [false, false]);
    }
}

mod tests {
    use hd_wasm::testing::emit::magic31;

    /// Each magic pair divides exactly at the edges of the 31-bit
    /// dividends and the divisor's multiples, with no 64-bit wrap.
    #[test]
    fn magic31_divides_every_31_bit_dividend() {
        let mut divisors: Vec<u32> = (1..=4100).collect();
        divisors.extend([
            10_007,
            100_003,
            1_000_003,
            641,
            6_700_417,
            0x7fff_ffff,
            0x8000_0000,
        ]);
        divisors.extend((1..31).map(|k| (1u32 << k) + 1));
        divisors.extend((2..32).map(|k| (1u32 << k) - 1));
        for c in divisors {
            let Some((m, s)) = magic31(c) else {
                panic!("no multiplier for {c}");
            };
            assert!(m <= 1 << 32, "{c}: {m} {s}");
            let top = (1u64 << 31) - 1;
            let q = u64::from(c);
            let mut xs = vec![0, 1, top, top - 1, q - 1, q, q + 1];
            // The largest multiple of `q` within 31 bits, and the eight
            // dividends below it; a divisor above `top` has none but 0.
            let last = (top / q) * q;
            xs.push(last);
            xs.extend((1..=8).filter_map(|k| last.checked_sub(k)));
            xs.extend((0..64).map(|k| top / 64 * k + u64::from(c) % 97));
            for x in xs.into_iter().filter(|&x| x <= top) {
                let product = x.checked_mul(m).expect("no wrap");
                assert_eq!(product >> s, x / q, "{x} / {c}");
            }
        }
    }
}
