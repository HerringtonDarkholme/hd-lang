//! Execute the HD stage program against the native host's actual ABI.
use hd_driver::{BuildProfile, Executor, Goal, Host, NoClock, OptLevel, Packages};

#[test]
fn lookup_and_every_command_use_explicit_ordered_search() -> Result<(), Box<dyn std::error::Error>>
{
    let root = tempfile::tempdir()?;
    let name = "hd-which-fixture";
    let file = root.path().join(if cfg!(windows) {
        "hd-which-fixture.EXE"
    } else {
        name
    });
    let executable = std::env::current_exe()?;
    // One fixture executable, with no duplicate build or compiler adapter.
    if std::fs::hard_link(&executable, &file).is_err() {
        std::fs::copy(&executable, &file)?;
    }
    let source = include_str!(
        "../../../hd_driver/tests/cases/stdlib/executable-lookup-and-command-search.hd"
    );
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", source);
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
    let setup = hd_run::HostSetup {
        grants: hd_run::Grants::resolve(&denied, root.path(), &[], root.path()),
        limits: hd_run::Limits::default(),
        program: String::new(),
        args: vec![
            root.path().to_str().ok_or("fixture path encoding")?.into(),
            name.into(),
            file.to_str().ok_or("fixture executable encoding")?.into(),
        ],
    };
    for level in [OptLevel::Dev, OptLevel::Optimized] {
        let out = hd_driver::build_packages(
            &host,
            "app",
            &Packages {
                target: hd_base::EngineTarget::Wasmtime,
                level,
                checked: true,
                build_profile: if level == OptLevel::Optimized {
                    BuildProfile::Release
                } else {
                    BuildProfile::Checked
                },
                ..Default::default()
            },
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        let result = hd_run_wasmtime::run_captured(
            hd_run_wasmtime::EngineConfig::pipeline(level),
            &out.wasm.ok_or("no program")?,
            &setup,
        )?;
        assert_eq!(
            result.status,
            0,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"lookup and command search\n");
        assert!(result.stderr.is_empty());
    }
    Ok(())
}
