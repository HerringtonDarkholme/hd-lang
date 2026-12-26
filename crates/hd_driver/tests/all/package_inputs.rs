//! A stored package result is keyed by every input of its run (#3304,
//! `package_result`): each field of `Packages` either changes the key,
//! rules out a stored result, or is a handle that changes no result. The
//! test names every field, so a new one does not compile until it is
//! listed here, and a field the key leaves out fails it, as `gate_flip`
//! fails when a gate is left out of a body's key.

use hd_base::{Hash128, SliceSort as _};
use hd_driver::ide::{Ask, Query};
use hd_driver::{
    BuildProfile, CacheVerification, CheckOutput, ChunkPrice, Dependency, Discovered, EngineTarget,
    Goal, HostPackage, HostTargets, OptLevel, Packages, Reuse, Session, WasmFeatures, WasmTarget,
    result_key,
};
use hd_project::{MemorySources, SourceSet};

/// Every field of `Packages`, by name: the pattern names them all.
macro_rules! every_field {
    ($($field:ident),* $(,)?) => {{
        let Packages { $($field: _),* } = Packages::default();
        [$(stringify!($field)),*]
    }};
}

/// The caller key of a program build of one file with `packages`.
fn key(packages: &Packages<'_>) -> Option<Hash128> {
    let mut src = MemorySources::named("package-inputs");
    src.insert("main.hd", include_str!("programs/package_inputs/main.hd"));
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&src, &store);
    let goal = Goal::Program {
        entry: "main".into(),
    };
    result_key(&host, "app", packages, &goal).map(|k| k.entry(Hash128::default()))
}

#[test]
fn each_package_field_changes_the_key_rules_out_a_stored_result_or_is_a_handle() {
    let all = every_field!(
        wasm_target,
        host_packages,
        host_declaration_sources,
        entry_capabilities,
        c_tables,
        instruction_origins,
        test_chunks,
        std_leaf,
        requires,
        deps,
        entries,
        dev_requires,
        profile,
        single_file,
        build_profile,
        target,
        features,
        level,
        pipeline,
        doc_scopes,
        lints,
        resolve_trace,
        check_output,
        check_roots,
        query,
        session,
        reuse,
        discovered,
        inputs_from,
        failed_inputs,
        body_fuel,
        checked,
        report,
        verify_own,
        cache_verification,
        verify_tir,
    );
    let plain = Packages::default;
    let dep = MemorySources::named("package-inputs-dep");
    let elsewhere = MemorySources::named("package-inputs-elsewhere");
    let session = Session::default();
    let reuse = Reuse::default();
    let discovered = Discovered::default();
    let elsewhere: &dyn SourceSet = &elsewhere;
    // Inputs, and the outputs a stored result holds when asked: each
    // changes the key.
    let changes = vec![
        (
            "host_packages",
            Packages {
                host_packages: vec![HostPackage {
                    package: 0,
                    identity: "app".into(),
                    versioned_source: None,
                    declarations: None,
                    manifest: "hd.toml".into(),
                }],
                ..plain()
            },
        ),
        (
            "std_leaf",
            Packages {
                std_leaf: Some("leaf.hd"),
                ..plain()
            },
        ),
        (
            "requires",
            Packages {
                requires: vec![("dep".into(), 1)],
                ..plain()
            },
        ),
        (
            "deps",
            Packages {
                deps: vec![Dependency {
                    name: "dep".into(),
                    identity: "dep".into(),
                    sources: &dep,
                    requires: Vec::new(),
                    fetched: false,
                }],
                ..plain()
            },
        ),
        (
            "entries",
            Packages {
                entries: vec!["tool.hd".into()],
                ..plain()
            },
        ),
        (
            "dev_requires",
            Packages {
                dev_requires: vec![("dep".into(), 1)],
                ..plain()
            },
        ),
        (
            "profile",
            Packages {
                profile: Some(Vec::new()),
                ..plain()
            },
        ),
        (
            "single_file",
            Packages {
                single_file: true,
                ..plain()
            },
        ),
        (
            "build_profile",
            Packages {
                build_profile: BuildProfile::Release,
                ..plain()
            },
        ),
        (
            "target",
            Packages {
                target: EngineTarget::Wasmtime,
                ..plain()
            },
        ),
        (
            "wasm_target",
            Packages {
                wasm_target: WasmTarget::Wasm64,
                ..plain()
            },
        ),
        (
            "features",
            Packages {
                features: Some(HostTargets::fixed(WasmFeatures {
                    wide_arithmetic: true,
                })),
                ..plain()
            },
        ),
        (
            "level",
            Packages {
                level: OptLevel::Optimized,
                ..plain()
            },
        ),
        (
            "pipeline",
            Packages {
                pipeline: Some(&hd_opt::passes::OPTIMIZED_WASMTIME),
                ..plain()
            },
        ),
        (
            "check_roots",
            Packages {
                check_roots: Some(vec!["main.hd".into()]),
                ..plain()
            },
        ),
        (
            "body_fuel",
            Packages {
                body_fuel: Some(1_000),
                ..plain()
            },
        ),
        (
            "entry_capabilities",
            Packages {
                entry_capabilities: true,
                ..plain()
            },
        ),
        (
            "lints",
            Packages {
                lints: true,
                ..plain()
            },
        ),
        (
            "check_output",
            Packages {
                check_output: CheckOutput::Diagnostics,
                ..plain()
            },
        ),
    ];
    // What a stored result does not give, and the handles that rule one
    // out: each leaves the run no key.
    let rules_out = vec![
        (
            "host_declaration_sources",
            Packages {
                host_declaration_sources: vec![elsewhere],
                ..plain()
            },
        ),
        (
            "instruction_origins",
            Packages {
                instruction_origins: true,
                ..plain()
            },
        ),
        (
            "test_chunks",
            Packages {
                test_chunks: Some(ChunkPrice::MEASURED),
                ..plain()
            },
        ),
        (
            "doc_scopes",
            Packages {
                doc_scopes: true,
                ..plain()
            },
        ),
        (
            "resolve_trace",
            Packages {
                resolve_trace: true,
                ..plain()
            },
        ),
        (
            "query",
            Packages {
                query: Some(Query {
                    file: "main.hd".into(),
                    offset: 0,
                    ask: Ask::Refers,
                }),
                ..plain()
            },
        ),
        (
            "session",
            Packages {
                session: Some(&session),
                ..plain()
            },
        ),
        (
            "reuse",
            Packages {
                reuse: Some(&reuse),
                ..plain()
            },
        ),
        (
            "inputs_from",
            Packages {
                inputs_from: Some(1),
                ..plain()
            },
        ),
        (
            "failed_inputs",
            Packages {
                failed_inputs: &[1],
                ..plain()
            },
        ),
        (
            "checked",
            Packages {
                checked: true,
                ..plain()
            },
        ),
        (
            "report",
            Packages {
                report: true,
                ..plain()
            },
        ),
        (
            "verify_own",
            Packages {
                verify_own: true,
                ..plain()
            },
        ),
        (
            "verify_tir",
            Packages {
                verify_tir: true,
                ..plain()
            },
        ),
    ];
    // Handles and the policy for rechecking hits change no result; a
    // caller key's caller keeps what it derives from the C tables.
    let leaves = vec![
        (
            "c_tables",
            Packages {
                c_tables: true,
                ..plain()
            },
        ),
        (
            "discovered",
            Packages {
                discovered: Some(&discovered),
                ..plain()
            },
        ),
        (
            "cache_verification",
            Packages {
                cache_verification: CacheVerification::TrustValidated,
                ..plain()
            },
        ),
    ];
    let mut named: Vec<&str> = [&changes, &rules_out, &leaves]
        .into_iter()
        .flatten()
        .map(|(name, _)| *name)
        .collect();
    named.sort_stable();
    let mut fields = all.to_vec();
    fields.sort_stable();
    assert_eq!(named, fields, "each field is listed once");
    let base = key(&plain()).expect("a plain run has a key");
    for (name, packages) in &changes {
        let k = key(packages);
        assert!(k.is_some(), "{name}: no key");
        assert_ne!(k, Some(base), "{name}: the key leaves it out");
    }
    for (name, packages) in &rules_out {
        assert_eq!(key(packages), None, "{name}: a stored result is taken");
    }
    for (name, packages) in &leaves {
        assert_eq!(key(packages), Some(base), "{name}: the key changes");
    }
}

/// `hd build --release` omits the target's instruction sets and `hd run
/// --release` spells them out, one per host binding; both build the same
/// program, so the run takes the build's stored result.
#[test]
fn a_build_and_a_run_of_one_program_share_its_key() {
    let release = || Packages {
        target: EngineTarget::Wasmtime,
        level: OptLevel::Optimized,
        build_profile: BuildProfile::Release,
        ..Packages::default()
    };
    let sets = WasmFeatures::for_target(EngineTarget::Wasmtime);
    let build = release();
    let run = Packages {
        features: Some(HostTargets {
            default: sets,
            native: sets,
            external: sets,
        }),
        ..release()
    };
    assert!(key(&build).is_some(), "a release build has a key");
    assert_eq!(key(&build), key(&run), "the run misses the build's result");
}
