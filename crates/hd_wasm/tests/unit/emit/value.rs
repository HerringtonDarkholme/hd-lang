mod constant_origins {
    use hd_base::HashMap;
    use hd_tir::ir::Ref;
    use hd_wasm::testing::emit::value::constant_origin;

    #[test]
    fn shared_wrapper_origins_visit_each_node_once_including_misses() {
        for (width, depth) in [(100_u32, 20), (1000, 20), (20, 1000)] {
            for succeeds in [true, false] {
                let mut origins = HashMap::default();
                let mut work = 0;
                // A shared chain and a distinct wrapper for each literal item.
                // Every operand precedes its user, as verified TIR requires.
                let parent = |i, work: &mut usize| {
                    *work += 1;
                    if i == 0 {
                        succeeds.then_some(Ref::CONST_BIT)
                    } else if i < depth {
                        Some(i - 1)
                    } else {
                        Some(depth - 1)
                    }
                };
                let expected = succeeds.then_some(Ref::CONST_BIT);
                for item in depth..depth + width {
                    assert_eq!(
                        constant_origin(&mut origins, item, |i| parent(i, &mut work)),
                        expected,
                    );
                }
                assert_eq!(work, (width + depth) as usize);
                assert_eq!(origins.len(), work);
                for _ in 0..10 {
                    for item in depth..depth + width {
                        assert_eq!(
                            constant_origin(&mut origins, item, |i| parent(i, &mut work)),
                            expected,
                        );
                    }
                }
                assert_eq!(work, (width + depth) as usize);
            }
        }
    }
}
