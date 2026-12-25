mod origin_tests {
    use hd_wasm::testing::op::Op as Instruction;
    use hd_wasm::testing::task::*;

    use hd_wasm::testing::module::{Ins, Module, Val};

    #[test]
    fn frame_guard_uses_scope_for_setup_and_return_for_early_exit() {
        let m = Module::default();
        let mut f = m.func("guarded", vec![Val::I32], vec![]);
        f.body = vec![Ins::Op(Instruction::Return)];
        f.origins = Some(vec![Some(10)]);
        f.origin_root = Some(99);
        let mut plain = f.clone();
        plain.origins = None;
        guard_frame(&mut plain);
        guard_frame(&mut f);
        assert_eq!(format!("{:?}", f.body), format!("{:?}", plain.body));
        let spans = f.origins.as_ref().unwrap();
        assert_eq!(spans.len(), f.body.len());
        assert_eq!(spans.first(), Some(&Some(99)));
        assert_eq!(spans.last(), Some(&Some(99)));
        assert!(
            f.body
                .iter()
                .zip(spans)
                .any(|(i, s)| matches!(i, Ins::Op(Instruction::Return)) && *s == Some(10))
        );
        assert!(spans.iter().all(|s| matches!(s, Some(10 | 99))));
    }
}
