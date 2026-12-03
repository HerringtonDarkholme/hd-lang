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

#[test]
fn snapshots_merge_only_effective_edits_and_keep_owned_values() {
    for width in [1000, 10000] {
        let edits: Vec<_> = (0..width)
            .map(|i| (format!("K{i}"), Some(format!("value{i}"))))
            .collect();
        let initial = Environment::default().child(&edits, true);
        let snapshot: std::collections::BTreeMap<_, _> = initial.vars().into_iter().collect();
        assert_eq!(snapshot.len(), width);
        assert_eq!(snapshot.get("K0").map(String::as_str), Some("value0"));
        let changed = initial.child(
            &[
                ("K0".into(), None),
                ("K1".into(), Some("replaced".into())),
                ("ADDED".into(), Some("new".into())),
            ],
            false,
        );
        let current: std::collections::BTreeMap<_, _> = changed.vars().into_iter().collect();
        assert_eq!(current.len(), width);
        assert!(!current.contains_key("K0"));
        assert_eq!(current.get("K1").map(String::as_str), Some("replaced"));
        assert_eq!(current.get("ADDED").map(String::as_str), Some("new"));
        assert_eq!(snapshot.get("K0").map(String::as_str), Some("value0"));
        assert_eq!(initial.get("K1").as_deref(), Some("value1"));
    }
}

#[test]
fn granted_path_get_and_snapshot_share_windows_name_comparison()
-> Result<(), Box<dyn std::error::Error>> {
    use hd_driver::{
        BuildProfile, EngineTarget, Executor, Goal, Host, NoClock, OptLevel, Packages,
    };
    use hd_run::{GrantValue, Grants, HostSetup, Limits};
    // Type-check this entire regression on every host; execute Windows
    // environment semantics only on Windows, without cross-linking ring.
    if !cfg!(windows) {
        return Ok(());
    }
    let source = include_str!("../programs/environment-host-case.hd");
    let mut sources = hd_testkit::std_sources();
    sources.insert("rt_tests/stage_case.hd", source);
    let store = hd_cache::MemoryStore::default();
    let host = Host {
        std: hd_testkit::std_library(),
        sources: &sources,
        store: &store,
        render_tir: &[],
        clock: &NoClock,
        executor: Executor::Serial(hd_sched::SerialOrder::Priority),
    };
    // No process-global environment mutation: Windows CI inherits Path/PATH.
    let os_path = std::env::vars_os()
        .find(|(name, _)| name.to_string_lossy().eq_ignore_ascii_case("PATH"))
        .ok_or("Windows PATH is absent")?;
    let snapshot = Environment::default().vars();
    let pair = snapshot
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .ok_or("PATH missing from snapshot")?;
    assert_eq!(pair.0, os_path.0.to_string_lossy());
    assert_eq!(pair.1, os_path.1.to_string_lossy());
    for level in [OptLevel::Dev, OptLevel::Optimized] {
        let out = hd_driver::build_packages(
            &host,
            "std",
            &Packages {
                target: EngineTarget::Wasmtime,
                level,
                checked: true,
                build_profile: if level == OptLevel::Optimized {
                    BuildProfile::Release
                } else {
                    BuildProfile::Checked
                },
                std_leaf: Some("rt_tests/stage_case.hd"),
                ..Default::default()
            },
            &Goal::Program {
                entry: "rt_tests.stage_case".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        for spelling in ["Path", "PATH"] {
            let setup = HostSetup {
                grants: Grants::resolve(
                    &[("Env".into(), GrantValue::Scopes(vec![spelling.into()]))],
                    std::path::Path::new("."),
                    &[],
                    std::path::Path::new("."),
                ),
                limits: Limits::default(),
                args: Vec::new(),
                program: String::new(),
            };
            let result = hd_run_wasmtime::run_captured(
                hd_run_wasmtime::EngineConfig::pipeline(level),
                out.wasm.as_ref().ok_or("no program")?,
                &setup,
            )?;
            assert_eq!(
                result.status,
                0,
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(result.stdout.is_empty());
            assert!(result.stderr.is_empty());
        }
    }
    Ok(())
}
