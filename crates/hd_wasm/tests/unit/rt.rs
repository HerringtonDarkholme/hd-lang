mod row;

mod checked_fixed_allocation_tests {
    use hd_base::Hash128;
    use hd_wasm::testing::op::Op as Instruction;
    use hd_wasm::testing::rt::*;

    use hd_wasm::testing::module::{Ins, Module, Sym};

    #[test]
    fn fixed_class_boundaries_match_allocator_metadata() -> Result<(), Box<dyn std::error::Error>> {
        use hd_wasm::testing::module::{HEADER, HEAP, Val, mem};
        use std::io::Write;
        use std::process::Stdio;

        // Independent oracle: std/rt/alloc.hd's init_classes uses three
        // geometric steps per doubling after the first eight linear classes.
        let class_bytes = |class: u32| {
            if class <= 8 {
                return 16 * class;
            }
            let base = 128 << ((class - 9) / 3);
            match (class - 9) % 3 {
                0 => base * 5 / 4,
                1 => (base * 25 / 16).div_ceil(16) * 16,
                _ => base * 2,
            }
        };
        let mut m = Module::default();
        let mut cases = Vec::new();
        for indexed in [false, true] {
            let overhead = HEADER + if indexed { 4 } else { 0 };
            let mut sizes = vec![(0, Some((1, 16)))];
            for class in 1..=20 {
                let bytes = class_bytes(class);
                for delta in 0..=2 {
                    let expected = if delta < 2 {
                        Some((class, bytes))
                    } else if class < 20 {
                        Some((class + 1, class_bytes(class + 1)))
                    } else {
                        None
                    };
                    sizes.push((bytes - 1 + delta - overhead, expected));
                }
            }
            for (size, expected) in sizes {
                let h = if indexed {
                    Helper::NewFixedCycle { size }
                } else {
                    Helper::NewFixed { size }
                };
                let f = helper(&h, &mut m);
                let classes: Vec<_> = f
                    .body
                    .iter()
                    .filter_map(|ins| {
                        let Ins::Call(id, _) = ins else { return None };
                        match &*f.symbol(*id) {
                            Sym::Helper(Helper::AllocClass { class, bytes }) => {
                                Some((*class, *bytes))
                            }
                            _ => None,
                        }
                    })
                    .collect();
                assert_eq!(
                    classes,
                    expected.into_iter().collect::<Vec<_>>(),
                    "payload {size}, indexed {indexed}"
                );
                let name = format!("alloc_{}_{}", u8::from(indexed), size);
                m.export(name.clone(), Sym::Helper(h));
                cases.push(format!("[{name:?},{size},{}]", expected.map_or(0, |c| c.0)));
            }
        }
        for (id, (name, offset)) in [("refs", 8), ("descriptor", 4)].into_iter().enumerate() {
            let mut f = m.func(name, vec![Val::I32], vec![Val::I32]);
            f.get(0);
            f.i32(offset);
            f.op(Instruction::I32Sub);
            f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
            let key = Sym::Inst(Hash128(u128::try_from(id)? + 1));
            m.define(key.clone(), f);
            m.export(name, key);
        }
        // The synthetic allocator returns candidate slots; the actual emitted
        // helpers must write the matching class bits into the object header.
        let wasm = m.finish()?;
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&wasm)?;
        let cases = cases.join(",");
        let script = format!(
            r"
import assert from 'node:assert/strict';
const e = (await WebAssembly.instantiate(new Uint8Array({wasm:?}), {{'hd:rt': {{
  panic() {{ throw new Error('unexpected allocator panic'); }}, stderr() {{}}
}}}})).instance.exports;
for (const [name,size,cls] of [{cases}]) {{
  const pointer = e[name](size,0);
  assert.equal(e.refs(pointer),1,name+' reference count');
  assert.equal(e.descriptor(pointer)>>>25,cls,name+' class');
}}
"
        );
        // cost: one Node process covers the fixed twenty-class boundary matrix.
        let mut child = hd_testkit::node::command()
            .arg("--input-type=module")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or("missing child stdin")?
            .write_all(script.as_bytes())?;
        let output = child.wait_with_output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    #[test]
    fn fixed_requests_use_the_checked_allocator_without_class_bits() -> Result<(), String> {
        let keys: Vec<_> = hd_wasm::runtime_items(true, false)
            .iter()
            .enumerate()
            .map(|(i, _)| u128::try_from(i).map(|n| Some(Hash128(n + 1))))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let runtime = hd_wasm::Runtime::from_keys(&keys).ok_or("missing checked runtime key")?;
        let mut m = Module::new(&runtime);
        for size in [0, 16, 2048, u32::MAX] {
            let f = helper(&Helper::NewFixed { size }, &mut m);
            assert_eq!(f.name, "rt:new");
            assert!(f.body.iter().any(|ins| matches!(ins,
                Ins::Call(id, _) if *f.symbol(*id) == Sym::Inst(runtime.alloc))));
            assert!(
                !f.body.iter().any(|ins| matches!(ins,
                Ins::Call(id, _) if matches!(*f.symbol(*id), Sym::Helper(Helper::AllocClass { .. }))))
            );
            assert!(
                !f.body
                    .iter()
                    .any(|ins| matches!(ins, Ins::Op(Instruction::I32Or)))
            );
        }
        let mut unchecked = Module::default();
        let fast = helper(&Helper::NewFixed { size: 16 }, &mut unchecked);
        assert!(fast.name.starts_with("rt:new/class-"));
        assert!(fast.body.iter().any(|ins| matches!(ins,
            Ins::Call(id, _) if matches!(*fast.symbol(*id), Sym::Helper(Helper::AllocClass { .. })))));
        Ok(())
    }
}

#[test]
fn checked_poll_metadata_is_self_contained() -> Result<(), String> {
    use hd_base::Hash128;
    use hd_wasm::testing::module::{Ins, Module, Sym};
    use hd_wasm::testing::rt::{Helper, helper};

    let audit = Hash128(123);
    let poll = Helper::CheckedPoll {
        audit,
        poll: Box::new(Helper::EntryPoll {
            main: Hash128(42),
            providers: vec![],
            results: 0,
            report: None,
            then: vec![],
            bang: None,
            context: None,
        }),
    };
    let keys: Vec<_> = hd_wasm::runtime_items(true, false)
        .iter()
        .enumerate()
        .map(|(i, _)| u128::try_from(i).map(|n| Some(Hash128(n + 1))))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let runtime = hd_wasm::Runtime::from_keys(&keys).ok_or("missing checked runtime key")?;
    let other_audit = runtime.checked.ok_or("missing checked audit")?.audit;
    assert_ne!(audit, other_audit);
    for mut module in [Module::default(), Module::new(&runtime)] {
        let f = helper(&poll, &mut module);
        let calls: Vec<_> = f
            .body
            .iter()
            .filter_map(|ins| match ins {
                Ins::Call(id, _) => Some((*f.symbol(*id)).clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            calls
                .iter()
                .filter(|symbol| **symbol == Sym::Inst(audit))
                .count(),
            1
        );
        assert!(!calls.contains(&Sym::Inst(other_audit)));
        assert!(calls.contains(&Sym::Helper(Helper::Teardown)));
    }
    Ok(())
}

mod dynamic_receiver_counts {
    use hd_base::Hash128;
    use hd_wasm::testing::layout::Leaf;
    use hd_wasm::testing::module::{Ins, Module, Sym, Val};
    use hd_wasm::testing::op::Op;
    use hd_wasm::testing::rt::{Counted, Helper, RefLayout, RefRead, helper};

    fn counted() -> Counted {
        Counted::Address {
            index: 0,
            known: true,
        }
    }

    fn layout(counted: Counted) -> RefLayout {
        RefLayout {
            size: 4,
            leaves: vec![Leaf {
                offset: 0,
                val: Val::I32,
                bytes: 4,
                signed: false,
            }],
            counted,
        }
    }

    fn slot(
        read: bool,
        receiver: Counted,
        params: Vec<Val>,
        own: Vec<(u32, Counted)>,
        given: Vec<(u32, RefLayout)>,
    ) -> Helper {
        if read {
            Helper::DynRead {
                target: Hash128(42),
                retained_result: Counted::None,
                read: RefRead {
                    value: layout(counted()),
                },
                params,
                results: vec![],
                receiver,
                own,
                given,
                ctx: None,
            }
        } else {
            Helper::DynSlot {
                target: Hash128(42),
                body: false,
                retained_result: Counted::None,
                leaves: None,
                table: None,
                params,
                results: vec![],
                receiver,
                own,
                given,
                ctx: None,
            }
        }
    }

    #[test]
    fn zero_arguments_keep_receiver_ownership_in_both_slot_forms() {
        for read in [false, true] {
            for owns in [false, true] {
                let receiver = if owns { counted() } else { Counted::None };
                let mut module = Module::default();
                let f = helper(&slot(read, receiver, vec![], vec![], vec![]), &mut module);
                let calls: Vec<_> = f
                    .body
                    .iter()
                    .filter_map(|ins| match ins {
                        Ins::Call(id, _) => Some((*f.symbol(*id)).clone()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    calls
                        .iter()
                        .filter(|s| **s == Sym::Inst(Hash128(42)))
                        .count(),
                    1
                );
                // A read acquires the receiver once. An owning target takes
                // that count; a borrowing target leaves it for the slot to release.
                assert_eq!(
                    calls
                        .iter()
                        .filter(|s| **s == Sym::Helper(Helper::RetainKnown))
                        .count(),
                    usize::from(read || owns)
                );
                assert_eq!(
                    calls
                        .iter()
                        .filter(|s| **s == Sym::Helper(Helper::ReleaseKnown))
                        .count(),
                    usize::from(read && !owns)
                );
            }
        }
    }

    #[test]
    fn handed_in_arguments_keep_their_local_offsets_after_a_wide_and_empty_argument() {
        for read in [false, true] {
            let mut module = Module::default();
            let h = slot(
                read,
                counted(),
                vec![Val::I32, Val::I64, Val::I32, Val::I32],
                vec![
                    (2, Counted::None),
                    (1, Counted::None),
                    (0, Counted::None),
                    (1, Counted::None),
                ],
                vec![(1, layout(counted())), (3, layout(counted()))],
            );
            let f = helper(&h, &mut module);
            let released: Vec<_> = f
                .body
                .windows(2)
                .filter_map(|pair| match pair {
                    [Ins::Op(Op::LocalGet(local)), Ins::Call(id, _)]
                        if *f.symbol(*id) == Sym::Helper(Helper::ReleaseKnown) =>
                    {
                        Some(*local)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(released, [3, 4]);
        }
    }
}

#[cfg(feature = "checked-report")]
mod checked_descriptor_tests {
    use hd_base::Hash128;
    use hd_wasm::testing::module::{CYCLIC, DescriptorKey, Func, Ins, Module, Sym};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::rt::checked_kind;

    fn reporting_module() -> Result<Module, String> {
        let keys: Vec<_> = (1u128..)
            .zip(hd_wasm::runtime_items(true, true))
            .map(|(i, _)| Some(Hash128(i)))
            .collect();
        let runtime = hd_wasm::Runtime::from_keys(&keys).ok_or("missing checked runtime")?;
        assert!(runtime.report().is_some());
        Ok(Module::new(&runtime))
    }

    fn function(module: &Module, body: Vec<Ins>) -> Func {
        let mut f = module.func("descriptor", vec![], vec![]);
        f.origins = Some(vec![Some(13); body.len()]);
        f.body = body;
        f
    }

    #[test]
    fn checked_kind_carries_glue_or_descriptor_and_keeps_the_last_match() -> Result<(), String> {
        let module = reporting_module()?;
        let first = module.symbols.intern(Sym::Inst(Hash128(100)));
        let last = module.symbols.intern(Sym::Inst(Hash128(200)));
        for head in [
            Ins::Glue(last),
            Ins::Descriptor(last, DescriptorKey { kind: 9 }),
        ] {
            for tag in [1, CYCLIC + 1] {
                let body = vec![
                    Ins::Glue(first),
                    Ins::Op(I::I32Const(1)),
                    Ins::Op(I::I32Add),
                    head,
                    Ins::Op(I::I32Const(tag.cast_signed())),
                    Ins::Op(I::I32Add),
                    Ins::Glue(first),
                    Ins::Op(I::I32Const(99)),
                    Ins::Op(I::I32Add),
                ];
                let mut expected = body.clone();
                expected[3] = Ins::Descriptor(last, DescriptorKey { kind: 5 });
                let mut f = function(&module, body);
                let origins = f.origins.clone();
                checked_kind(&mut f, &module, 5);
                assert_eq!(format!("{:?}", f.body), format!("{expected:?}"));
                assert_eq!(f.origins, origins);
                checked_kind(&mut f, &module, 5);
                assert_eq!(format!("{:?}", f.body), format!("{expected:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn checked_kind_keeps_nonmatches_and_disabled_reporting_unchanged() -> Result<(), String> {
        let mut module = reporting_module()?;
        let symbol = module.symbols.intern(Sym::Inst(Hash128(100)));
        for body in [
            vec![],
            vec![Ins::Glue(symbol)],
            vec![Ins::Glue(symbol), Ins::Op(I::I32Const(1))],
            vec![
                Ins::Glue(symbol),
                Ins::Op(I::I32Const(1)),
                Ins::Op(I::I32Sub),
            ],
            vec![
                Ins::Glue(symbol),
                Ins::Op(I::I32Const(2)),
                Ins::Op(I::I32Add),
            ],
            vec![
                Ins::Static(hd_wasm::testing::module::DataAddr {
                    data: hd_wasm::testing::module::DataId(0),
                    offset: 0,
                }),
                Ins::Op(I::I32Const(1)),
                Ins::Op(I::I32Add),
            ],
            vec![
                Ins::TableSlot(symbol),
                Ins::Op(I::I32Const(1)),
                Ins::Op(I::I32Add),
            ],
        ] {
            let mut f = function(&module, body.clone());
            let origins = f.origins.clone();
            checked_kind(&mut f, &module, 5);
            assert_eq!(format!("{:?}", f.body), format!("{body:?}"));
            assert_eq!(f.origins, origins);
        }
        let body = vec![
            Ins::Glue(symbol),
            Ins::Op(I::I32Const(1)),
            Ins::Op(I::I32Add),
        ];
        module.facts_mut().allocation_kind_reporting = false;
        for disabled in [module, Module::default()] {
            let mut f = function(&disabled, body.clone());
            let origins = f.origins.clone();
            checked_kind(&mut f, &disabled, 5);
            assert_eq!(format!("{:?}", f.body), format!("{body:?}"));
            assert_eq!(f.origins, origins);
        }
        Ok(())
    }
}

mod list_size_overflow_tests {
    use hd_base::Hash128;
    use hd_wasm::testing::module::{HEAP, Module, Sym, Val, mem};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::rt::{Counted, Elem, Helper, LIST_LEN};

    #[test]
    fn zero_sized_reserve_and_append_check_logical_count_overflow()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut module = Module::default();
        let elem = Elem {
            size: 0,
            leaves: vec![],
            counted: Counted::None,
            parts: vec![],
            cyclic: false,
            leaf: false,
        };
        // Zero-sized elements let us construct valid near-limit lengths with
        // only a header allocation; no giant buffers or billion-step loops.
        let mut make = module.func("test:zero_list", vec![Val::I32], vec![Val::I32]);
        let buffer = make.local(Val::I32);
        make.u32(u32::MAX);
        make.helper(Helper::ListBuf { elem: elem.clone() });
        make.set(buffer);
        make.get(buffer);
        make.get(0);
        make.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
        make.get(buffer);
        let constructor = Sym::Inst(Hash128(1));
        module.define(constructor.clone(), make);
        module.export("make", constructor);
        let mut len = module.func("test:len", vec![Val::I32], vec![Val::I32]);
        len.get(0);
        len.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
        let accessor = Sym::Inst(Hash128(2));
        module.define(accessor.clone(), len);
        module.export("len", accessor);
        module.export(
            "reserve",
            Sym::Helper(Helper::ListRoom { elem: elem.clone() }),
        );
        module.export("extend", Sym::Helper(Helper::ListExtend { elem }));
        module.export("string", Sym::Helper(Helper::Str));
        module.export("object", Sym::Helper(Helper::New));
        module.export("cycle_object", Sym::Helper(Helper::NewCycle));
        let wasm = module.finish()?;
        let script = format!(
            r"
import assert from 'node:assert/strict';
const e = (await WebAssembly.instantiate(new Uint8Array({wasm:?}), {{'hd:rt': {{
  panic() {{ throw new Error('heap-exhausted'); }}, stderr() {{}}
}}}})).instance.exports;
assert.throws(() => e.string(0xffffffff), /heap-exhausted/);
assert.throws(() => e.object(0xffffffff, 0), /heap-exhausted/);
assert.throws(() => e.cycle_object(0xffffffff, 0), /heap-exhausted/);
assert.throws(() => e.reserve(e.make(1), 0xffffffff, -1), /heap-exhausted/);
assert.throws(() => e.extend(e.make(1), e.make(0xffffffff)), /heap-exhausted/);
const full = e.extend(e.make(0xfffffffe), e.make(1));
assert.equal(e.len(full) >>> 0, 0xffffffff);
const empty = e.reserve(e.make(0), 0xffffffff, -1);
assert.equal(e.len(empty), 0);
"
        );
        // cost: one Node process, a constant-size cardinality/header boundary matrix.
        let output = hd_testkit::node::command()
            .args(["--input-type=module", "-e", &script])
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }
}

mod prefix_release_control_flow_tests {
    use hd_base::Hash128;
    use hd_wasm::testing::layout::Leaf;
    use hd_wasm::testing::module::{CYCLIC, Func, Global, HEAP, Module, Sym, Val, mem};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::rt::{Counted, Elem, Helper, LIST_LEN};
    use std::time::Duration;

    fn assert_word(f: &mut Func, expected: i32) {
        f.i32(expected);
        f.op(I::I32Ne);
        f.op(I::If(wasm_encoder::BlockType::Empty));
        f.op(I::Unreachable);
        f.op(I::End);
    }

    /// Force the release result, rather than racing another thread. The
    /// assembler harness tests helper control flow; the stdout stage case
    /// separately exercises real std counts, snapshots and user drops.
    #[test]
    fn prefix_copy_preserves_final_release_and_active_drain_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let runtime = hd_wasm::testing::runtime();
        let mut m = Module::new(&runtime);
        m.acyclic = false;
        m.fixed_allocations = false;
        let trace = Global::Storage(Hash128(10), 0, Val::I32);
        let last = Global::Storage(Hash128(11), 0, Val::I32);
        let elem = Elem {
            size: 4,
            leaves: vec![Leaf {
                offset: 0,
                val: Val::I32,
                bytes: 4,
                signed: false,
            }],
            counted: Counted::Address {
                index: 0,
                known: true,
            },
            parts: vec![],
            cyclic: false,
            leaf: false,
        };
        let mut buf = m.func("test:buffer", vec![Val::I32], vec![Val::I32]);
        buf.i32(128);
        buf.get(0);
        buf.op(I::I32Store(mem(HEAP, 0, 2)));
        buf.i32(128);
        m.define(Sym::Helper(Helper::ListBuf { elem: elem.clone() }), buf);
        let copy = m.func("test:copy", vec![Val::I32; 3], vec![]);
        m.define(
            Sym::Helper(Helper::MemoryCopy {
                source: HEAP,
                dest: HEAP,
            }),
            copy,
        );
        for (symbol, args, digit) in [
            (Sym::Helper(Helper::CopyElems { elem: elem.clone() }), 2, 1),
            (Sym::Helper(Helper::DropElems { elem: elem.clone() }), 1, 2),
            (Sym::Inst(runtime.free), 1, 3),
        ] {
            let mut f = m.func(format!("test:event{digit}"), vec![Val::I32; args], vec![]);
            f.global_get(trace);
            f.i32(10);
            f.op(I::I32Mul);
            f.i32(digit);
            f.op(I::I32Add);
            f.global_set(trace);
            m.define(symbol, f);
        }
        let mut release = m.func("test:last", vec![Val::I32], vec![Val::I32]);
        release.global_get(last);
        release.op(I::If(wasm_encoder::BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        release.get(0);
        release.i32(8);
        release.op(I::I32Sub);
        release.op(I::Else);
        release.i32(0);
        release.op(I::End);
        m.define(Sym::Inst(runtime.release_known), release);
        let mut visit = m.func("test:visited", vec![Val::I32], vec![Val::I32]);
        visit.i32(1);
        m.define(Sym::Inst(runtime.cycle.visit), visit);
        let data = m.static_bytes(&[0; 256], 4);
        let mut init = m.func("test:init", vec![], vec![]);
        init.static_addr(data);
        init.i32(0);
        init.op(I::I32Store(mem(HEAP, 0, 2)));
        m.define(Sym::Inst(Hash128(1)), init);
        m.export("hd.init", Sym::Inst(Hash128(1)));
        let mut poll = m.func("test:poll", vec![Val::I32], vec![Val::I32]);
        // Keep this a cyclic module, so the link retains the tracing
        // path and does not rebuild the mock helpers for an acyclic ABI.
        poll.glue(Sym::Helper(Helper::DropElems { elem: elem.clone() }));
        poll.u32(CYCLIC + 1);
        poll.op(I::I32Add);
        poll.op(I::Drop);
        for (final_release, draining, tracing, expected, head) in [
            (0, 0, 0, 1, 0),
            (1, 0, 0, 123, 0),
            (1, 1, 0, 1, 64),
            (1, 0, 1, 1, 0),
            (1, 1, 1, 1, 64),
        ] {
            for (global, value) in [
                (trace, 0),
                (last, final_release),
                (Global::Releasing, draining),
                (Global::Tracing, tracing),
                (Global::ReleaseHead, 0),
            ] {
                poll.i32(value);
                poll.global_set(global);
            }
            poll.i32(72);
            poll.i32(4);
            poll.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
            poll.i32(72);
            poll.i32(2);
            poll.helper(Helper::ListCopyPrefix { elem: elem.clone() });
            assert_word(&mut poll, 128);
            poll.global_get(trace);
            assert_word(&mut poll, expected);
            poll.global_get(Global::ReleaseHead);
            assert_word(&mut poll, head);
            poll.i32(128);
            poll.op(I::I32Load(mem(HEAP, 0, 2)));
            assert_word(&mut poll, 4);
            poll.i32(128);
            poll.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
            assert_word(&mut poll, 2);
        }
        poll.i32(0);
        poll.global_set(Global::Releasing);
        poll.i32(0);
        poll.global_set(Global::Tracing);
        poll.i32(0);
        m.define(Sym::Inst(Hash128(2)), poll);
        m.export("hd.poll", Sym::Inst(Hash128(2)));
        let wasm = m.finish()?;
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&wasm)?;
        let ran = hd_testkit::stages::node_host::run(&wasm, &[], Duration::from_secs(5))?;
        assert_eq!(ran.exit, 0, "{}", String::from_utf8_lossy(&ran.stderr));
        assert!(ran.stdout.is_empty());
        Ok(())
    }
}
