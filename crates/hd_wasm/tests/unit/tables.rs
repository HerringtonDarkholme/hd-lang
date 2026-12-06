mod tests {

    use hd_base::Hash128;
    use hd_wasm::testing::module::Val;
    use hd_wasm::testing::module::{Module, Sym, WasmVal as _};
    use hd_wasm::testing::op::Op as I;
    use std::io::Write as _;
    use std::process::Stdio;
    use wasm_encoder::BlockType;

    #[test]
    fn dense_tables_preserve_scalar_bits_and_the_default_for_any_index() {
        let mut module = Module::default();
        module.facts_mut().optimized = true;
        let kinds = [Val::I32, Val::I64, Val::F32, Val::F64];
        for (id, ty) in kinds.into_iter().enumerate() {
            let name = ["i32", "i64", "f32", "f64"][id];
            let mut f = module.func(name, vec![Val::I32], vec![ty]);
            let constant = |case| match ty {
                Val::I32 => I::I32Const([-7, 44, 9][case]),
                Val::I64 => I::I64Const([i64::MIN, i64::MAX, -3][case]),
                Val::F32 => I::F32Const(wasm_encoder::Ieee32::new(
                    [(-0.0f32).to_bits(), 1.5f32.to_bits(), 0x7fc0_1234][case],
                )),
                Val::F64 => I::F64Const(wasm_encoder::Ieee64::new(
                    [(-0.0f64).to_bits(), 1.5f64.to_bits(), 0x7ff8_0000_0000_1234][case],
                )),
                Val::V128 => I::V128Const(0, 0),
            };
            f.get(0);
            f.op(I::I32Eqz);
            f.op(I::If(BlockType::Result(ty.wasm())));
            f.op(constant(0));
            f.op(I::Else);
            f.get(0);
            f.i32(1);
            f.op(I::I32Eq);
            f.op(I::If(BlockType::Result(ty.wasm())));
            f.op(constant(1));
            f.op(I::Else);
            f.op(constant(2));
            f.op(I::End);
            f.op(I::End);
            let key = Sym::Inst(Hash128(u128::try_from(id + 1).expect("id")));
            module.define(key.clone(), f);
            module.export(name, key);
        }
        let wasm = module.finish().expect("table module");
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&wasm)
            .expect("valid table loads");
        let mut loads = 0;
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            if let wasmparser::Payload::CodeSectionEntry(body) = payload.expect("payload") {
                for op in body.get_operators_reader().expect("operators") {
                    match op.expect("operator") {
                        wasmparser::Operator::If { .. } => panic!("constant choice kept a branch"),
                        wasmparser::Operator::I32Load { .. }
                        | wasmparser::Operator::I64Load { .. }
                        | wasmparser::Operator::F32Load { .. }
                        | wasmparser::Operator::F64Load { .. } => loads += 1,
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(loads, 4);
        let script = format!(
            r"
import assert from 'node:assert/strict';
const e = (await WebAssembly.instantiate(new Uint8Array({wasm:?}), {{}})).instance.exports;
for (const [input, index] of [[0,0],[1,1],[2,2],[3,2],[0xffffffff,2],[-1,2]]) {{
  assert.equal(e.i32(input), [-7,44,9][index]);
  assert.equal(e.i64(input), [-(1n<<63n),(1n<<63n)-1n,-3n][index]);
  for (const name of ['f32','f64']) {{
    if (index === 0) assert.ok(Object.is(e[name](input), -0));
    else if (index === 1) assert.equal(e[name](input), 1.5);
    else assert.ok(Number.isNaN(e[name](input)));
  }}
}}
"
        );
        let mut child = hd_testkit::node::command()
            .arg("--input-type=module")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(script.as_bytes())
            .expect("script");
        let result = child.wait_with_output().expect("table program");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn mixed_columns_preserve_padding_assignments_and_dropped_results() {
        let mut module = Module::default();
        module.facts_mut().optimized = true;
        let kinds = [Val::I32, Val::I64, Val::F32, Val::F64];
        for dropped in [false, true] {
            let mut f = module.func("mixed", vec![Val::I32], kinds.to_vec());
            let locals = kinds.map(|ty| f.local(ty));
            for (index, case) in (0..4).enumerate() {
                if case < 3 {
                    f.get(0);
                    f.i32(case);
                    f.op(I::I32Eq);
                    f.op(I::If(if dropped {
                        BlockType::Result(wasm_encoder::ValType::I32)
                    } else {
                        BlockType::Empty
                    }));
                }
                let constants = [
                    I::I32Const([-7, 44, 9, 0][index]),
                    I::I64Const([i64::MIN, i64::MAX, -3, 33][index]),
                    I::F32Const(wasm_encoder::Ieee32::new(
                        [-0.0f32, 1.5, 2.5, -9.0][index].to_bits(),
                    )),
                    I::F64Const(wasm_encoder::Ieee64::new(
                        [-0.0f64, -1.25, 4.5, 8.0][index].to_bits(),
                    )),
                ];
                for (constant, local) in constants.into_iter().zip(locals) {
                    f.op(constant);
                    f.set(local);
                }
                if dropped {
                    f.i32(case);
                }
                if case < 3 {
                    f.op(I::Else);
                }
            }
            for _ in 0..3 {
                f.op(I::End);
            }
            if dropped {
                f.op(I::Drop);
            }
            for local in locals {
                f.get(local);
            }
            assert!(hd_wasm::testing::tables::lower(
                &mut f,
                |bytes, align, pointers| module.static_record(bytes, align, pointers)
            ));
            let key = Sym::Inst(Hash128(if dropped { 2 } else { 1 }));
            module.define(key.clone(), f);
            module.export(if dropped { "dropped" } else { "plain" }, key);
        }
        let wasm = module.finish().expect("mixed table module");
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&wasm)
            .expect("valid mixed table loads");
        let mut loads = 0;
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            if let wasmparser::Payload::CodeSectionEntry(body) = payload.expect("payload") {
                for op in body.get_operators_reader().expect("operators") {
                    match op.expect("operator") {
                        wasmparser::Operator::If { .. } => panic!("mixed choice kept a branch"),
                        wasmparser::Operator::I32Load { .. }
                        | wasmparser::Operator::I64Load { .. }
                        | wasmparser::Operator::F32Load { .. }
                        | wasmparser::Operator::F64Load { .. } => loads += 1,
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(
            loads, 4,
            "identical four-column functions share one emitted body"
        );
        let script = format!(
            r"
import assert from 'node:assert/strict';
const e = (await WebAssembly.instantiate(new Uint8Array({wasm:?}), {{}})).instance.exports;
const rows = [
  [-7,-(1n<<63n),-0,-0],
  [44,(1n<<63n)-1n,1.5,-1.25],
  [9,-3n,2.5,4.5],
  [0,33n,-9,8],
];
for (const name of ['plain','dropped']) {{
  for (const [input,index] of [[0,0],[1,1],[2,2],[3,3],[4,3],[0xffffffff,3],[-1,3]]) {{
    assert.deepEqual(e[name](input), rows[index], name+' input '+input);
  }}
}}
"
        );
        // cost: one Node process exercises both mixed layouts and all boundary selectors.
        let mut child = hd_testkit::node::command()
            .arg("--input-type=module")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(script.as_bytes())
            .expect("script");
        let result = child.wait_with_output().expect("mixed table program");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
