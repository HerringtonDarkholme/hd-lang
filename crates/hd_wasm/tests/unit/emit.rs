mod borrow;
mod control;
mod payload;
mod refs;
mod shape;
mod susp;
mod value;

mod frame_ref_tests {
    use hd_wasm::testing::emit::*;

    use hd_wasm::testing::layout::Enc;
    use hd_wasm::testing::module::{Func, Val};

    use hd_wasm::testing::frame_referents::{Guard, Plan, Referent};
    use hd_wasm::testing::layout::{Discr, Leaf};

    #[test]
    fn disjoint_variants_share_one_saved_owner_per_physical_value() {
        let discr = Discr {
            value: 0,
            leaf: Leaf {
                offset: 0,
                val: Val::I32,
                bytes: 4,
                signed: false,
            },
            enc: Enc::Direct,
        };
        let plan = Plan {
            guards: (0..1_000)
                .map(|variant| Guard {
                    parent: None,
                    discr,
                    variant,
                })
                .collect(),
            refs: (0..1_000)
                .map(|variant| Referent {
                    guard: Some(variant),
                    value: 1,
                })
                .collect(),
        };
        let mut f = Func::default();
        let saved = FrameRefs::new(hd_base::LocalId::from_raw(0), plan, &mut f);
        assert_eq!(saved.plan.refs.len(), 1_000);
        assert_eq!(saved.held.len(), 1);
        assert_eq!(f.locals, [Val::I32]);
        assert_eq!(saved.conditional, [true]);
        assert!(saved.slots.iter().all(|&slot| slot == 0));
    }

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

use hd_base::Hash128;
use hd_wasm::testing::emit::*;
use hd_wasm::testing::module::{Global, Module, Sym, Val};
use hd_wasm::testing::op::Op as I;

/// A minimal handle body increments a counter on entry and returns it.
/// Execute the emitted cache twice: the body must have run only once.
#[test]
fn handle_once_cell_runs_its_body_once() {
    let cell = OnceCell {
        key: Hash128(616),
        results: vec![Val::I32],
        fact: None,
    };
    let counter = Global::Storage(Hash128(617), 0, Val::I32);
    let mut m = Module::default();
    let mut handle = m.func("handle", vec![], vec![Val::I32]);
    let cached = cell.load_cached(&mut handle);
    OnceCell::return_cached(&mut handle, &cached);
    handle.global_get(counter);
    handle.i32(1);
    handle.op(I::I32Add);
    let result = handle.local(Val::I32);
    handle.set(result);
    handle.get(result);
    handle.global_set(counter);
    cell.publish(&mut handle, &[result]);
    handle.get(result);
    let mut runs = m.func("runs", vec![], vec![Val::I32]);
    runs.global_get(counter);
    m.define(Sym::Inst(Hash128(616)), handle);
    m.export("handle", Sym::Inst(Hash128(616)));
    m.define(Sym::Inst(Hash128(617)), runs);
    m.export("runs", Sym::Inst(Hash128(617)));
    let wasm = m.finish().expect("link counter fixture");
    let mut child = hd_testkit::node::command()
        .args([
            "--input-type=module",
            "-e",
            r"
            const chunks = [];
            for await (const chunk of process.stdin) chunks.push(chunk);
            const {instance} = await WebAssembly.instantiate(Buffer.concat(chunks));
            const first = instance.exports.handle();
            const second = instance.exports.handle();
            const runs = instance.exports.runs();
            if (first !== 1 || second !== 1 || runs !== 1) {
                throw new Error(JSON.stringify({first, second, runs}));
            }
        ",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("start Node counter fixture");
    std::io::Write::write_all(&mut child.stdin.take().expect("fixture stdin"), &wasm)
        .expect("send counter fixture");
    let output = child.wait_with_output().expect("run counter fixture");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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
