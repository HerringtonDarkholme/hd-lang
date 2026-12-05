mod tests {
    use hd_wasm::testing::wide::*;

    use hd_wasm::testing::op::Op as I;

    use hd_wasm::testing::module::Module;
    use hd_wasm::testing::module::{Global, Ins, Site, Sym, Val};
    use wasm_encoder::BlockType;

    // SIMD128 i64x2.extract_lane; opcode constants are private to the backend.
    const I64_EXTRACT: u32 = 0x1d;

    #[test]
    fn wide_expansions_preserve_origins_without_changing_instructions() {
        let m = Module::default();
        let mut f = m.func("storage", vec![], vec![Val::I32]);
        f.locals = vec![Val::I32; MAX_LOCALS + 1];
        f.origin_root = Some(99);
        f.body = vec![
            Ins::Op(I::I32Const(7)),
            Ins::Op(I::LocalSet(0)),
            Ins::Op(I::LocalGet(0)),
        ];
        f.origins = Some(vec![Some(10), Some(11), Some(12)]);
        let mut plain = f.clone();
        plain.origins = None;
        storage(&mut plain).unwrap();
        storage(&mut f).unwrap();
        assert_eq!(format!("{:?}", f.body), format!("{:?}", plain.body));
        let expected = [
            vec![Some(99); 18],
            vec![Some(10)],
            vec![Some(11); 4],
            vec![Some(12); 2],
            vec![Some(99); 4],
        ]
        .concat();
        assert_eq!(f.origins.as_ref().unwrap(), &expected);
        assert_eq!(f.body.len(), expected.len());

        let mut f = m.func("callee", vec![Val::I32; WIDTH + 1], vec![]);
        f.origin_root = Some(99);
        f.body = vec![
            Ins::Op(I::LocalGet(u32::try_from(WIDTH).unwrap())),
            Ins::Op(I::Drop),
        ];
        f.origins = Some(vec![Some(10), Some(11)]);
        callee(&mut f).unwrap();
        let spans = f.origins.as_ref().unwrap();
        assert_eq!(spans.len(), f.body.len());
        assert!(spans[..3 * (WIDTH + 1)].iter().all(|s| *s == Some(99)));
        assert_eq!(&spans[3 * (WIDTH + 1)..], [Some(10), Some(11)]);

        let target = Sym::Inst(hd_base::Hash128(7));
        let mut f = m.func("caller", vec![], vec![]);
        let target = f.intern(target);
        f.body = vec![Ins::Call(target, Site::default())];
        f.origins = Some(vec![Some(17)]);
        let mut sig = vec![None; target.idx() + 1];
        sig[target.idx()] = Some((vec![Val::I32; WIDTH + 1], vec![]));
        calls(&mut f, &sig).unwrap();
        assert_eq!(f.origins.as_ref().unwrap().len(), f.body.len());
        assert!(f.origins.unwrap().iter().all(|s| *s == Some(17)));
    }

    use hd_base::Hash128;
    use std::io::Write;

    #[test]
    fn mixed_wide_calls_preserve_every_value_and_stack_pointer() {
        let mut m = Module::default();
        let vals: Vec<_> = [Val::I32, Val::V128, Val::I64, Val::F32, Val::F64]
            .into_iter()
            .cycle()
            .take(70)
            .collect();
        let target = Sym::Inst(Hash128(6450));
        let mut callee = m.func("mixed", vals.clone(), vals.clone());
        // The incoming pointer was only 8-aligned, but vector payloads are 16-aligned.
        callee.global_get(Global::Stack);
        callee.i32(15);
        callee.op(I::I32And);
        callee.op(I::If(BlockType::Empty));
        callee.op(I::Unreachable);
        callee.op(I::End);
        // Exercise both an explicit return and fallthrough.
        callee.get(0);
        callee.op(I::I32Eqz);
        callee.op(I::If(BlockType::Empty));
        for k in 0..vals.len() {
            callee.get(u32::try_from(k).unwrap());
        }
        callee.op(I::Return);
        callee.op(I::End);
        for k in 0..vals.len() {
            callee.get(u32::try_from(k).unwrap());
        }
        m.define(target.clone(), callee);
        for indirect in [false, true] {
            let name = if indirect { "indirect" } else { "direct" };
            let mut f = m.func(name, vec![Val::I32], vec![Val::I32]);
            let incoming = f.local(Val::I32);
            let good = f.local(Val::I32);
            let locals: Vec<_> = vals.iter().map(|v| f.local(*v)).collect();
            // A preceding scalar frame may leave the incoming pointer 8 mod 16.
            f.global_get(Global::Stack);
            f.set(incoming);
            f.get(incoming);
            f.i32(8);
            f.op(I::I32Sub);
            f.global_set(Global::Stack);
            for (k, v) in vals.iter().enumerate() {
                if k == 0 {
                    f.get(0);
                } else {
                    f.op(mixed_constant(*v, k));
                }
            }
            if indirect {
                f.table_slot(target.clone());
                f.call_indirect(vals.clone(), vals.clone());
            } else {
                f.call(target.clone());
            }
            for local in locals.iter().rev() {
                f.set(*local);
            }
            f.i32(1);
            f.set(good);
            for (k, (v, local)) in vals.iter().zip(locals).enumerate() {
                if *v == Val::V128 {
                    for lane in 0..2 {
                        f.get(good);
                        f.get(local);
                        f.op(I::Simd(I64_EXTRACT, lane)); // i64x2.extract_lane
                        f.op(I::I64Const(
                            (i64::try_from(k).unwrap() + 100) * (i64::from(lane) + 1),
                        ));
                        f.op(I::I64Eq);
                        f.op(I::I32And);
                        f.set(good);
                    }
                } else {
                    f.get(good);
                    f.get(local);
                    if k == 0 {
                        f.get(0);
                    } else {
                        f.op(mixed_constant(*v, k));
                    }
                    f.op(match v {
                        Val::I32 => I::I32Eq,
                        Val::I64 => I::I64Eq,
                        Val::F32 => I::F32Eq,
                        Val::F64 => I::F64Eq,
                        Val::V128 => unreachable!(),
                    });
                    f.op(I::I32And);
                    f.set(good);
                }
            }
            // The call must restore the exact 8-aligned pointer, not round up.
            f.get(good);
            f.global_get(Global::Stack);
            f.get(incoming);
            f.i32(8);
            f.op(I::I32Sub);
            f.op(I::I32Eq);
            f.op(I::I32And);
            f.get(incoming);
            f.global_set(Global::Stack);
            let key = Sym::Inst(Hash128(6451 + u128::from(indirect)));
            m.define(key.clone(), f);
            m.export(name, key);
        }
        run_node(
            m,
            r"
            for(let i=0;i<4;i++) {
                assert.equal(e.direct(i%2),1);
                assert.equal(e.indirect(i%2),1);
            }
        ",
        );
    }

    #[test]
    fn impossible_frames_fold_the_existing_stack_exhaustion_check() {
        let m = Module::default();
        // Internal metadata only: do not build an enormous source program.
        let vectors = vec![Val::V128; 8 * 65_536 + 1];
        let mut f = m.func("storage_overflow", vec![], vec![Val::I32]);
        f.locals = vectors.clone();
        f.origin_root = Some(23);
        f.origins = Some(vec![Some(24)]);
        f.body = vec![Ins::Op(I::I32Const(7))];
        storage(&mut f).unwrap();
        assert!(f.locals.is_empty());
        assert!(matches!(
            f.body.as_slice(),
            [Ins::Call(..), Ins::Op(I::Unreachable)]
        ));
        assert_eq!(f.origins, Some(vec![Some(23); 2]));

        let mut f = m.func("callee_overflow", vectors.clone(), vec![]);
        callee(&mut f).unwrap();
        assert_eq!(f.params, [Val::I32]);
        assert!(f.locals.is_empty());
        assert!(matches!(
            f.body.as_slice(),
            [Ins::Call(..), Ins::Op(I::Unreachable)]
        ));

        let mut f = m.func("call_overflow", vec![], vec![]);
        let target = f.intern(Sym::Inst(Hash128(6460)));
        f.body = vec![Ins::Call(target, Site::default())];
        let mut sig = vec![None; target.idx() + 1];
        sig[target.idx()] = Some((vectors, vec![]));
        calls(&mut f, &sig).unwrap();
        assert!(matches!(
            f.body.as_slice(),
            [Ins::Call(..), Ins::Op(I::Unreachable)]
        ));
    }

    fn mixed_constant(v: Val, k: usize) -> I {
        let n = u16::try_from(k + 100).unwrap();
        match v {
            Val::I32 => I::I32Const(i32::from(n)),
            Val::I64 => I::I64Const(i64::from(n)),
            Val::F32 => I::F32Const((f32::from(n) + 0.25).into()),
            Val::F64 => I::F64Const((f64::from(n) + 0.5).into()),
            Val::V128 => I::V128Const(u64::from(n), u64::from(n) * 2),
        }
    }

    fn run_node(m: Module, assertions: &str) {
        let bytes = m.finish().expect("link vector frame fixture");
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .expect("validate vector frames");
        let script = format!(
            r"
            import assert from 'node:assert/strict';
            const chunks=[]; for await (const c of process.stdin) chunks.push(c);
            const {{instance:{{exports:e}}}}=await WebAssembly.instantiate(Buffer.concat(chunks), {{'hd:rt': {{panic(){{throw Error('unexpected frame overflow')}}, stderr(){{}}}}}});
            {assertions}
        "
        );
        let mut child = hd_testkit::node::command()
            .args(["--input-type=module", "-e", &script])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("start node");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&bytes)
            .expect("write wasm");
        assert!(child.wait().expect("run node").success());
    }

    #[test]
    fn shadow_storage_zeroes_each_entry_and_restores_every_exit() {
        let mut m = Module::default();
        let mut branched = m.func("branched", vec![Val::I32], vec![Val::I32]);
        let value = branched.local(Val::I32);
        // A local is zero at each entry, including after a previous entry
        // left nonzero bytes in this frame.
        branched.get(value);
        branched.get(0);
        branched.op(I::I32Eqz);
        branched.op(I::BrIf(0));
        branched.i32(7);
        branched.op(I::LocalTee(value));
        branched.op(I::Block(BlockType::Result(wasm_encoder::ValType::I32)));
        branched.get(value);
        branched.get(0);
        branched.i32(1);
        branched.op(I::I32Sub);
        branched.br_table(vec![0], 1);
        branched.op(I::End);
        branched.op(I::I32Add);
        branched.op(I::Return);
        // Past the engines' bound of locals, the body keeps them in a frame.
        branched.locals.resize(MAX_LOCALS + 1, Val::I32);
        // Use the aligned-vector reservation on every branch/return exit.
        branched.local(Val::V128);
        m.define(Sym::Inst(Hash128(6401)), branched);
        m.export("branched", Sym::Inst(Hash128(6401)));
        let mut top = m.func("top", vec![], vec![Val::I32]);
        top.global_get(Global::Stack);
        m.define(Sym::Inst(Hash128(6402)), top);
        m.export("top", Sym::Inst(Hash128(6402)));
        let mut numeric = m.func(
            "numeric",
            vec![],
            vec![Val::I64, Val::F64, Val::F32, Val::I32],
        );
        let locals = [Val::I64, Val::F64, Val::F32, Val::I32].map(|v| numeric.local(v));
        for (l, op) in locals.into_iter().zip([
            I::I64Const(123),
            I::F64Const(1.5.into()),
            I::F32Const(2.25.into()),
            I::I32Const(7),
        ]) {
            numeric.op(op);
            numeric.set(l);
        }
        for l in locals {
            numeric.get(l);
        }
        let vector = numeric.local(Val::V128);
        let neighbor = numeric.local(Val::I64);
        let zero = numeric.local(Val::V128);
        numeric.op(I::V128Const(0x1234, 0x5678));
        numeric.op(I::LocalTee(vector));
        numeric.op(I::Drop);
        numeric.op(I::I64Const(0x7777));
        numeric.set(neighbor);
        // Add scalar results for both vector halves and the adjacent scalar.
        numeric.results.extend([Val::I64; 5]);
        for lane in 0..2 {
            numeric.get(vector);
            numeric.op(I::Simd(I64_EXTRACT, lane));
        }
        numeric.get(neighbor);
        for lane in 0..2 {
            numeric.get(zero);
            numeric.op(I::Simd(I64_EXTRACT, lane));
        }
        // Dirty the zero local after reading it to prove per-entry zeroing.
        numeric.op(I::V128Const(u64::MAX, u64::MAX));
        numeric.set(zero);
        numeric.locals.resize(MAX_LOCALS + 1, Val::I32);
        m.define(Sym::Inst(Hash128(6403)), numeric);
        m.export("numeric", Sym::Inst(Hash128(6403)));
        let bytes = m.finish().expect("link shadow-storage fixture");
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .expect("validate shadow storage");
        let mut child = hd_testkit::node::command()
            .args([
                "--input-type=module",
                "-e",
                r"
                import assert from 'node:assert/strict';
                const chunks=[]; for await (const c of process.stdin) chunks.push(c);
                const {instance:{exports:e}}=await WebAssembly.instantiate(Buffer.concat(chunks), {'hd:rt': {panic(){throw Error('unexpected frame overflow')}, stderr(){}}});
                const top=e.top();
                for(let i=0;i<3;i++) assert.deepEqual(e.numeric(),[123n,1.5,2.25,7,0x1234n,0x5678n,0x7777n,0n,0n]);
                assert.equal(e.top(),top);
                for(const [input,want] of [[1,14],[2,7],[0,0],[1,14],[0,0]]){
                    assert.equal(e.branched(input),want);
                    assert.equal(e.top(),top);
                }
            ",
            ])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("start node");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(&bytes)
            .expect("write wasm");
        assert!(child.wait().expect("run node").success());
    }
}
