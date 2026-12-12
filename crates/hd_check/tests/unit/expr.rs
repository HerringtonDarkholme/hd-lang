mod interpolation_metadata_tests {
    use hd_base::{DefId, Stage, Symbol};
    use hd_check::testing::{interpolation_buffer_field, with_checker_items};
    use hd_resolve::{Field, Item, ItemData, TypeAttrs};
    use hd_types::Ty;

    fn item(data: ItemData) -> Item {
        Item::new(DefId::from_raw(1), Symbol::from_raw(1), false, data)
    }

    fn field(ty: Ty) -> Field {
        Field {
            name: Symbol::from_raw(2),
            ty,
            public: false,
            has_default: false,
            embedded: false,
            lifetimes: Vec::new(),
            fn_lifetimes: Vec::new(),
        }
    }

    #[test]
    fn a_buffer_field_keeps_its_resolved_type() {
        for ty in [Ty::I32, Ty::STRING] {
            let declaration = item(ItemData::Struct(vec![field(ty)], TypeAttrs::default()));
            assert_eq!(
                interpolation_buffer_field(Some(&declaration)).expect("buffer"),
                ty
            );
        }
    }

    #[test]
    fn missing_or_wrong_builder_shapes_are_internal_errors() {
        let builtin = item(ItemData::Builtin(TypeAttrs::default()));
        let empty = item(ItemData::Struct(vec![], TypeAttrs::default()));
        let extra = item(ItemData::Struct(
            vec![field(Ty::I32), field(Ty::STRING)],
            TypeAttrs::default(),
        ));
        let enum_item = item(ItemData::Enum {
            shared: vec![field(Ty::I32)],
            variants: vec![],
            attrs: TypeAttrs::default(),
        });
        for selected in [
            None,
            Some(&builtin),
            Some(&empty),
            Some(&extra),
            Some(&enum_item),
        ] {
            let error = interpolation_buffer_field(selected).expect_err("invalid shape");
            assert_eq!(error.stage, Stage::Body);
            assert!(error.bug);
            assert!(!error.out_of_fuel);
        }
    }

    #[test]
    fn missing_runtime_selections_propagate_without_emitting_tir() {
        for has_builder in [false, true] {
            with_checker_items(
                |names| {
                    if has_builder {
                        vec![Item::new(
                            names.known.string_builder,
                            names.syms.intern("StringBuilder"),
                            false,
                            ItemData::Struct(vec![field(Ty::I32)], TypeAttrs::default()),
                        )]
                    } else {
                        Vec::new()
                    }
                },
                |ck| {
                    let before = (
                        ck.b().body().len(),
                        ck.b().body().extra.len(),
                        ck.b().body().local_ty.len(),
                    );
                    let results = [
                        (
                            if has_builder { "new" } else { "StringBuilder" },
                            ck.new_interpolation_builder(),
                        ),
                        (
                            "value_new",
                            ck.string_builder_helper("value_new").map(|_| ()),
                        ),
                        ("build", ck.builder_call("build", &[]).map(|_| ())),
                        ("new", ck.interpolation_inherent(Ty::I32, "new").map(|_| ())),
                    ];
                    for (needed, result) in results {
                        let error = result.expect_err("missing runtime selection");
                        assert_eq!(error.stage, Stage::Body);
                        assert!(error.bug);
                        assert!(!error.out_of_fuel);
                        assert!(error.what.contains(needed), "{}", error.what);
                    }
                    assert_eq!(
                        (
                            ck.b().body().len(),
                            ck.b().body().extra.len(),
                            ck.b().body().local_ty.len()
                        ),
                        before,
                    );
                },
            );
        }
    }
}
