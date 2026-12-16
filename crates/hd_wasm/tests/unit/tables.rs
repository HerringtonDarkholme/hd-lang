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

mod tag_map_tables {
    use hd_base::Hash128;
    use hd_wasm::testing::{
        emit::emit_tag_table,
        module::{Module, Sym, Val},
    };
    use std::{io::Write as _, process::Stdio};

    #[test]
    fn nonlinear_tables_beyond_bitmap_preserve_all_integer_bits() {
        use hd_wasm::testing::layout::{Disc, Discr, Enc, Leaf, read_discr};
        let mut m = Module::default();
        let values: Vec<u64> = (0u64..129)
            .map(|i| i.wrapping_mul(i).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::MAX)
            .collect();
        for (number, word) in [Val::I32, Val::I64].into_iter().enumerate() {
            let name = if word == Val::I32 { "small" } else { "wide" };
            let mut f = m.func(name, vec![Val::I32], vec![word]);
            f.get(0);
            emit_tag_table(&mut m, &mut f, word, &values);
            assert_eq!(f.data_refs.len(), 1, "cached units retain table dependency");
            let symbol = Sym::Inst(Hash128(0x0030_3900 + number as u128));
            m.define(symbol.clone(), f);
            m.export(name, symbol);
        }
        // A byte-wide niche range crosses 255 -> 0; payload values map
        // to the untagged variant, never to a raw-address-sized table.
        let mut f = m.func("niche", vec![Val::I32], vec![Val::I32]);
        read_discr(
            &mut f,
            Disc::Cell(Discr {
                value: 0,
                leaf: Leaf {
                    offset: 0,
                    val: Val::I32,
                    bytes: 1,
                    signed: false,
                },
                enc: Enc::Niche {
                    untagged: 2,
                    first: 0,
                    last: 1,
                    start: 255,
                    bytes: 1,
                },
            }),
            &|f, _| f.get(0),
        );
        emit_tag_table(&mut m, &mut f, Val::I32, &[99, 44, 888]);
        let symbol = Sym::Inst(Hash128(0x0030_3902));
        m.define(symbol.clone(), f);
        m.export("niche", symbol);
        let wasm = m.finish().expect("table module");
        let script = format!(
            r"
import assert from 'node:assert/strict';
const e = (await WebAssembly.instantiate(new Uint8Array({wasm:?}), {{}})).instance.exports;
const mask = (1n<<64n)-1n;
for(let i=0;i<256;i++) assert.equal(e.niche(i), i===255?99:i===0?44:888);
for(let i=0; i<129; i++) {{
 const k=BigInt(i), v=((k*k*0x9e37_79b9_7f4a_7c15n)&mask)^mask;
 assert.equal(e.small(i), Number(BigInt.asIntN(32,v)));
 assert.equal(e.wide(i), BigInt.asIntN(64,v));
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
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let output = child.wait_with_output().expect("table run");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn indexed_block_prices_preserve_targets_and_fallthrough() {
    use hd_base::{DefId, NodeIdx};
    use hd_tir::{
        BodyKind,
        inline::{RowCost, lowered_size},
        ir::{Body, NONE, Tag, TirBuilder},
    };
    use hd_types::Ty;
    use hd_wasm::cost::{Lowered, Shape};
    use std::cell::Cell;

    struct Count<'a>(Lowered<'a>, Cell<usize>);
    impl RowCost for Count<'_> {
        fn row(&self, b: &Body, i: usize, labelled: bool) -> usize {
            self.1.set(self.1.get() + 1);
            self.0.row(b, i, labelled)
        }
    }

    let cost = Count(
        Lowered {
            intrinsic: &|_| None,
            shape: &|_| Shape::ONE,
            closure_image: &|_| 0,
        },
        Cell::new(0),
    );
    let at = NodeIdx::NONE;
    let mut b = TirBuilder::new(DefId::from_raw(3039), BodyKind::Fn);
    let root = b.open_block();
    for label in 0..1000 {
        let scope = b.open_scope();
        let block = b.open_block();
        let nested = (label % 2 == 0).then(|| (b.open_scope(), b.open_block()));
        b.emit(Tag::Break, label, NONE, Ty::NEVER, at);
        if let Some((inner, arm)) = nested {
            let arm = b.close_block(arm, None, Ty::VOID, at);
            b.close_scope(inner, arm, Ty::VOID, at);
        }
        let block = b.close_block(block, None, Ty::VOID, at);
        b.body_mut().label_inst.push(block.0);
        b.close_scope(scope, block, Ty::VOID, at);
    }
    b.close_block(root, None, Ty::VOID, at);
    // Each nested exit pays for block, branch and end. Direct exits
    // fall through for free, as do the unlabelled wrapping blocks.
    assert_eq!(lowered_size(b.body(), 1500, &cost), Some(1500));
    assert_eq!(cost.1.get(), b.body().len());
    assert_eq!(lowered_size(b.body(), 1499, &cost), None);
}

mod tag_map_prices {
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::{
        BodyKind,
        inline::RowCost,
        ir::{IntrinsicOp, ReadMode, Tag, TagMap, TagTest, TirBuilder, local_flags},
    };
    use hd_types::Ty;
    use hd_wasm::cost::{Lowered, Shape};

    #[test]
    fn static_table_payloads_do_not_inflate_runtime_price() {
        let price = |plan: TagMap| {
            let mut b = TirBuilder::new(DefId::from_raw(3039), BodyKind::Fn);
            let root = b.open_block();
            let local = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
            let source = b.get(local, ReadMode::Copy, Ty::I32, NodeIdx::NONE);
            let record = plan.encode(b.body_mut(), source.0);
            let value = b.emit(
                Tag::Intrinsic,
                IntrinsicOp::TagMap as u32,
                record,
                Ty::I32,
                NodeIdx::NONE,
            );
            let _ = b.close_block(root, Some(value), Ty::I32, NodeIdx::NONE);
            let cost = Lowered {
                intrinsic: &|_| None,
                shape: &|_| Shape::ONE,
                closure_image: &|_| 0,
            };
            assert_eq!(
                hd_wasm::testing::emit::refs::part_use(b.body(), value.0 as usize),
                Some(source.0)
            );
            cost.row(b.body(), value.0 as usize, false)
        };
        assert_eq!(
            price(TagMap::Table(vec![7; 129])),
            price(TagMap::Table(vec![7; 1000]))
        );
        assert!(price(TagMap::One(9)) < price(TagMap::Table(vec![7; 129])));
        assert!(price(TagMap::Line { c: 0, d: 1 }) < price(TagMap::Line { c: 17, d: 3 }));
    }

    #[test]
    fn relation_bit_lowering_preserves_ranges_and_noncontiguous_sets() {
        use hd_wasm::testing::emit::tag_test_relation_for_testing;
        for test in [
            TagTest::Is(0),
            TagTest::Is(1),
            TagTest::Is(2),
            TagTest::Below(1),
            TagTest::Below(2),
            TagTest::From(1),
            TagTest::From(2),
            TagTest::Mask(1),
            TagTest::Mask(2),
            TagTest::Mask(3),
            TagTest::Mask(4),
            TagTest::Mask(5),
            TagTest::Mask(6),
        ] {
            let (variant, invert) = tag_test_relation_for_testing(&test).unwrap();
            for tag in 0u32..3 {
                let expected = match test {
                    TagTest::Is(v) => tag == v,
                    TagTest::Below(k) => tag < k,
                    TagTest::From(k) => tag >= k,
                    TagTest::Mask(m) => (m >> tag) & 1 != 0,
                };
                assert_eq!((tag == variant) ^ invert, expected, "{test:?} tag={tag}");
            }
        }
        assert_eq!(tag_test_relation_for_testing(&TagTest::Is(3)), None);
        assert_eq!(tag_test_relation_for_testing(&TagTest::Mask(8)), None);
    }
}
