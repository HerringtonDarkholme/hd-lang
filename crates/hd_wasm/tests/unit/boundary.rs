mod package_interface_tests {
    use hd_wasm::testing::boundary::*;

    use hd_wasm::testing::module::Module;

    use hd_host_abi::schema::{Identity, Interface};

    /// The link's module, which records what its units ask for.
    fn linked() -> Module {
        Module::new(&hd_wasm::testing::runtime())
    }

    fn interface(i: usize, handle: bool) -> Interface {
        let identity = Identity {
            package: "interfaces".into(),
            version: "1.0.0".into(),
            trait_path: format!("Trait{i}"),
        };
        Interface {
            module: package_module(&identity, handle),
            identity,
            selectors: vec![],
            handle,
            methods: vec![],
        }
    }

    #[test]
    fn package_interface_recording_is_linear_and_preserves_order() {
        for width in [1_000, 10_000] {
            let mut m = linked();
            // Provider and returned-handle roles of the same trait must
            // remain distinct. Repeat records in reverse order as well.
            for i in (0..width).rev() {
                for handle in [false, true] {
                    record_package_interface(&mut m, interface(i, handle));
                }
            }
            for i in 0..width {
                for handle in [true, false] {
                    record_package_interface(&mut m, interface(i, handle));
                }
            }
            assert_eq!(m.package_interface_probes, 4 * width);
            assert_eq!(m.package_interface_at.len(), 2 * width);
            assert_eq!(m.package_contract.interfaces.len(), 2 * width);
            for (at, got) in m.package_contract.interfaces.iter().enumerate() {
                assert_eq!(*got, interface(width - at / 2 - 1, at % 2 == 1));
                assert_eq!(m.package_interface_at[&got.module], at);
            }
        }
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "two package host interfaces for one module")]
    fn package_interface_duplicate_must_have_the_same_schema() {
        let mut m = linked();
        let mut value = interface(0, false);
        record_package_interface(&mut m, value.clone());
        value.selectors.push("different".into());
        record_package_interface(&mut m, value);
    }
}
