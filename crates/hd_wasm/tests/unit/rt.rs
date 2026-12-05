mod row;

mod checked_fixed_allocation_tests {
    use hd_base::Hash128;
    use hd_wasm::testing::op::Op as Instruction;
    use hd_wasm::testing::rt::*;

    use hd_wasm::testing::module::{Ins, Module, Sym};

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
