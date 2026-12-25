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
