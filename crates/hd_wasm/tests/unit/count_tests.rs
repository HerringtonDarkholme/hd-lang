mod tests {
    use hd_base::Hash128;
    use hd_wasm::testing::count_tests::*;
    use hd_wasm::testing::module::Module;
    use hd_wasm::testing::module::{Func, Global, Ins, Site, Sym, Val};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::rt::Helper;
    use wasm_encoder::BlockType;

    fn config() -> Counts {
        Counts {
            retain: Hash128(7),
            acyclic: false,
            known_inlined: false,
            skipped: Some(Hash128(8)),
        }
    }

    fn function() -> Func {
        Module::default().func("count operands", vec![Val::I32], vec![])
    }

    fn guards(f: &Func) -> usize {
        f.body
            .iter()
            .filter(|i| matches!(i, Ins::Op(I::If(_))))
            .count()
    }

    #[test]
    fn fresh_releases_skip_the_floor_only_in_optimized_loops() {
        for known_inlined in [false, true] {
            let mut f = function();
            let id = f.intern(Sym::Helper(Helper::ReleaseKnown));
            let release = |f: &mut Func| {
                f.get(0);
                f.push(Ins::Call(
                    id,
                    Site {
                        fresh_release: true,
                        ..Site::at(None)
                    },
                ));
            };
            release(&mut f);
            f.op(I::Loop(BlockType::Empty));
            f.op(I::Block(BlockType::Empty));
            release(&mut f);
            f.op(I::End);
            release(&mut f);
            f.op(I::End);
            release(&mut f);
            let c = Counts {
                known_inlined,
                skipped: (!known_inlined).then_some(Hash128(8)),
                ..config()
            };
            assert!(lower(&mut f, c));
            assert_eq!(guards(&f), if known_inlined { 2 } else { 4 });
            assert_eq!(
                f.body
                    .iter()
                    .filter(|i| matches!(i, Ins::Call(target, _) if *target == id))
                    .count(),
                4
            );
        }
    }

    #[test]
    fn existing_local_producers_and_zero_width_markers_need_no_temporary() {
        for tee in [false, true] {
            let mut f = function();
            let source = if tee { f.local(Val::I32) } else { 0 };
            f.get(0);
            if tee {
                f.op(I::LocalTee(source));
            }
            let dependency = f.intern(Sym::Helper(Helper::ReleaseRef));
            f.push(Ins::DrainGlue(dependency));
            f.at = Some(17);
            f.call(Sym::Helper(Helper::ReleaseKnown));
            f.origins = Some(
                (0..f.body.len())
                    .map(|i| Some(u32::try_from(i).unwrap()))
                    .collect(),
            );
            f.origin_at = Some(99);
            f.at = Some(117);
            let original_locals = f.locals.len();
            let call_origin = f.origins.as_ref().unwrap().last().copied().unwrap();
            assert!(lower(&mut f, config()));
            assert_eq!(f.locals.len(), original_locals);
            assert_eq!(guards(&f), 2);
            assert_eq!(
                f.body
                    .iter()
                    .filter(|i| matches!(i, Ins::Op(I::LocalTee(_))))
                    .count(),
                usize::from(tee)
            );
            assert!(
                f.body
                    .iter()
                    .any(|i| matches!(i, Ins::Call(id, Site { at: Some(17), .. })
                if matches!(&*f.symbol(*id), Sym::Helper(Helper::ReleaseKnown))))
            );
            assert!(
                f.body
                    .iter()
                    .any(|i| matches!(i, Ins::DrainGlue(s) if *s == dependency))
            );
            assert!(
                f.body
                    .iter()
                    .filter_map(|i| if let Ins::Op(I::LocalGet(l)) = i {
                        Some(l)
                    } else {
                        None
                    })
                    .all(|l| *l == 0 || *l == source)
            );
            assert_eq!(f.origin_at, Some(99));
            assert_eq!(f.at, Some(117));
            let origins = f.origins.as_ref().unwrap();
            assert_eq!(origins.len(), f.body.len());
            let first_guard = f
                .body
                .iter()
                .position(|i| matches!(i, Ins::Op(I::If(_))))
                .unwrap();
            assert!(origins[first_guard..].iter().all(|o| *o == call_origin));
        }
    }

    #[test]
    fn computed_operands_have_independent_single_definition_temporaries() {
        let mut f = function();
        for offset in [8, 16] {
            f.get(0);
            f.i32(offset);
            f.op(I::I32Add);
            f.call(Sym::Helper(Helper::ReleaseRef));
        }
        assert!(lower(&mut f, config()));
        let temps: Vec<_> = f
            .body
            .iter()
            .filter_map(|i| match i {
                Ins::Op(I::LocalTee(l)) => Some(*l),
                _ => None,
            })
            .collect();
        assert_eq!(temps, [1, 2]);
        assert_eq!(f.locals, [Val::I32, Val::I32]);
    }

    #[test]
    fn interior_counts_use_a_conservative_floor() {
        check_interior_counts(true);
        check_interior_counts(false);
    }

    fn check_interior_counts(stack: bool) {
        use hd_wasm::testing::module::Import;
        use std::io::Write as _;

        let mut module = Module::default();
        // Span a 4 KiB boundary. Without a stack the last byte is
        // static data immediately below the actual heap start.
        let data = module.static_bytes(&[7; 4128], 1);
        let mut run = module.func("check", vec![Val::I32], vec![]);
        let retain = Sym::Inst(config().retain);
        let release = Sym::Helper(Helper::ReleaseRef);
        run.get(0);
        run.call(retain.clone());
        run.get(0);
        run.call(release.clone());
        assert!(lower(
            &mut run,
            Counts {
                skipped: None,
                ..config()
            }
        ));
        // Observe the actual guarded calls without running the allocator
        // on synthetic addresses. Only replace their targets after lowering.
        for (target, name) in [(retain, "retain"), (release, "release")] {
            let original = run.intern(target);
            let observer = run.intern(Sym::Import(Import::new("counts", name, &[Val::I32], &[])));
            for ins in &mut run.body {
                if let Ins::Call(id, _) = ins
                    && *id == original
                {
                    *id = observer;
                }
            }
        }
        let entry = Sym::Inst(Hash128(1));
        module.define(entry.clone(), run);
        module.export("check", entry);

        let mut places = module.func("places", vec![], vec![Val::I32; 4]);
        places.static_addr(data);
        if stack {
            places.global_get(Global::Stack);
            places.i32(4096);
            places.op(I::I32Sub);
        } else {
            places.i32(0);
        }
        places.global_get(Global::HeapFloor);
        places.global_get(Global::HeapTop);
        let addresses = Sym::Inst(Hash128(2));
        module.define(addresses.clone(), places);
        module.export("places", addresses);

        let wasm = module.finish().expect("link count guards");
        let script = r"
            import assert from 'node:assert/strict'
            const chunks = []
            for await (const chunk of process.stdin) chunks.push(chunk)
            const calls = []
            const counts = {
                retain(ptr) { calls.push(['retain', ptr]) },
                release(ptr) { calls.push(['release', ptr]) },
            }
            const { instance } = await WebAssembly.instantiate(Buffer.concat(chunks), { counts })
            const { places, check } = instance.exports
            const [data, frame, floor, heap] = places()
            assert.equal(floor, heap & ~4095)
            assert.ok(0 < data && data < floor && floor < heap)
            if (frame) assert.ok(data < frame && frame < floor)
            else assert.equal(data + 4128, heap)
            for (const addr of [0, data + 1, frame, floor - 1]) check(addr)
            assert.deepEqual(calls, [])
            for (const addr of [floor, heap - 1, heap, heap + 17, -1]) {
                check(addr)
                assert.deepEqual(calls.splice(0), [['retain', addr], ['release', addr]])
            }
        ";
        let mut child = hd_testkit::node::command()
            .args(["--input-type=module", "-e", script])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("start node");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&wasm)
            .expect("write wasm");
        assert!(child.wait().expect("run node").success());
    }

    #[test]
    fn modes_keep_known_inlining_tracing_and_skipped_count_behavior() {
        for acyclic in [false, true] {
            for known_inlined in [false, true] {
                for checked in [false, true] {
                    let mut f = function();
                    for symbol in [
                        Sym::Helper(Helper::RetainKnown),
                        Sym::Helper(Helper::ReleaseKnown),
                        Sym::Helper(Helper::ReleaseRef),
                        Sym::Inst(Hash128(7)),
                    ] {
                        f.get(0);
                        f.call(symbol);
                    }
                    let c = Counts {
                        acyclic,
                        known_inlined,
                        skipped: checked.then_some(Hash128(8)),
                        ..config()
                    };
                    assert!(lower(&mut f, c));
                    assert!(f.locals.is_empty());
                    let known = usize::from(!known_inlined);
                    assert_eq!(guards(&f), 2 + 4 * known);
                    assert_eq!(
                        f.body
                            .iter()
                            .filter(|i| matches!(i, Ins::GlobalGet(_)))
                            .count(),
                        2 + usize::from(!acyclic && !known_inlined)
                    );
                    assert_eq!(
                        f.body
                            .iter()
                            .filter(|i| matches!(i, Ins::Op(I::Else)))
                            .count(),
                        usize::from(checked) * (2 + 4 * known)
                    );
                }
            }
        }
        let mut f = function();
        f.get(0);
        f.call(Sym::Inst(Hash128(99)));
        assert!(!lower(&mut f, config()));
        assert!(f.locals.is_empty());
    }

    #[test]
    fn generated_width_and_depth_have_linear_visits_and_fixed_guard_expansion() {
        for width in [1000, 10000] {
            for computed in [false, true] {
                let mut f = function();
                for _ in 0..20 {
                    f.op(I::Block(BlockType::Empty));
                }
                for _ in 0..width {
                    f.get(0);
                    if computed {
                        f.i32(8);
                        f.op(I::I32Add);
                    }
                    f.call(Sym::Helper(Helper::ReleaseKnown));
                }
                for _ in 0..20 {
                    f.op(I::End);
                }
                let input = f.body.len();
                let mut visits = 0;
                assert!(lower_with_work(&mut f, config(), &mut || visits += 1));
                assert!(visits <= 2 * input, "{width}/{computed}: {visits}/{input}");
                assert!(f.body.len() <= input + 18 * width);
                assert_eq!(f.locals.len(), if computed { width } else { 0 });
                assert_eq!(guards(&f), 2 * width);
            }
        }
    }
}
