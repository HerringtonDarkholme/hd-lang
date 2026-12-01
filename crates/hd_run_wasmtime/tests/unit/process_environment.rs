use hd_run_wasmtime::internals::process::Environment;

#[test]
fn clear_remove_and_nested_edits_keep_only_effective_changes() {
    for width in [100, 1000] {
        let edits: Vec<_> = (0..width)
            .map(|i| (format!("K{i}"), Some("one".into())))
            .collect();
        let mut env = Environment::default().child(&edits, true);
        for _ in 0..20 {
            env = env.child(&edits, false);
            assert_eq!(env.edits().len(), width);
        }
        let removed = env.child(&[("K0".into(), None)], false);
        assert_eq!(removed.get("K0"), None);
        assert_eq!(removed.names().len(), width - 1);
        assert_eq!(env.get("K0").as_deref(), Some("one"));
        let reset = env.child(&[("ONLY".into(), Some("two".into()))], true);
        assert_eq!(reset.names(), ["ONLY"]);
        assert_eq!(reset.get("ONLY").as_deref(), Some("two"));
    }
}

#[test]
fn effective_environment_uses_the_host_name_comparison() {
    let edits = [
        ("HD_CASE_EDIT".into(), Some("one".into())),
        ("hd_case_edit".into(), None),
    ];
    let environment = Environment::default().child(&edits, true);
    assert_eq!(
        environment.get("HD_CASE_EDIT").as_deref(),
        if cfg!(windows) { None } else { Some("one") }
    );
    assert_eq!(environment.names().len(), usize::from(!cfg!(windows)));
    let restored = environment.child(&[("Hd_Case_Edit".into(), Some("last".into()))], false);
    assert_eq!(restored.get("Hd_Case_Edit").as_deref(), Some("last"));
    assert_eq!(restored.names().len(), if cfg!(windows) { 1 } else { 2 });
}
