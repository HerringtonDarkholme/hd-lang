#[test]
fn runtime_path_fact_is_the_native_dialect_without_grants() -> Result<(), Box<dyn std::error::Error>>
{
    use hd_driver::{
        BuildProfile, EngineTarget, Executor, Goal, Host, NoClock, OptLevel, Packages,
    };
    let source = include_str!(
        "../../../hd_driver/tests/cases/intrinsics/host-path-dialect-is-a-lazy-fact.hd"
    );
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
    let denied = [
        ("Env".to_owned(), hd_run::GrantValue::Deny),
        ("Sys".to_owned(), hd_run::GrantValue::Deny),
    ];
    let base = std::path::Path::new(".");
    let setup = hd_run::HostSetup {
        grants: hd_run::Grants::resolve(&denied, base, &[], base),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: String::new(),
    };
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
        let result = hd_run_wasmtime::run_captured(
            hd_run_wasmtime::EngineConfig::pipeline(level),
            &out.wasm.ok_or("no program")?,
            &setup,
        )?;
        assert_eq!(result.status, u8::from(cfg!(windows)));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
    Ok(())
}
