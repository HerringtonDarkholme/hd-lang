//! How many bodies the known facts of generated walks make, and their code
//! after an edit of a fact. What a walk specializes to is the stage cases of
//! `tests/cases/structure/`.

use hd_cache::CacheStore;
use hd_driver::{BuildProfile, Goal, OptLevel, Packages, build_packages};
use hd_project::MemorySources;

#[test]
fn repeated_fact_contexts_own_one_copy_instead_of_one_per_call() {
    let fixture = include_str!(
        "../cases/facts/fact-contexts-cross-helper-chains-without-changing-first-match.hd"
    );
    let prefix = fixture.split("pub fn main()").next().unwrap_or_default();
    let mut counts = Vec::new();
    for width in [100, 1_000] {
        let call = "    total += forward(facts_of(first)).len()\n";
        let main = include_str!("programs/structure_specialize/repeated_fact_main.hd")
            .replace(call, &call.repeat(width));
        let source = format!("{prefix}{main}");
        let mut sources = MemorySources::default();
        sources.insert("main.hd", &source);
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let output = build_packages(
            &host,
            "app",
            &Packages {
                build_profile: BuildProfile::Release,
                level: OptLevel::Optimized,
                verify_own: true,
                ..Packages::default()
            },
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!output.diags.has_errors(), "{}", output.render());
        assert!(output.wasm.is_some());
        counts.push(output.counters.uncached_owned);
    }
    assert!(counts[0] > 0);
    assert_eq!(
        counts[0], counts[1],
        "repeated calls rebuilt a fact-context body"
    );
}

/// How many bodies a release build of `source` owns beside the items'
/// own: one for each fact context collection makes.
fn context_bodies(source: &str) -> usize {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let output = build_packages(
        &host,
        "app",
        &Packages {
            build_profile: BuildProfile::Release,
            level: OptLevel::Optimized,
            verify_own: true,
            ..Packages::default()
        },
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!output.diags.has_errors(), "{}", output.render());
    assert!(output.wasm.is_some());
    output.counters.uncached_owned
}

macro_rules! fact_program {
    ($name:literal) => {
        include_str!(concat!("programs/structure_specialize/", $name, ".hd"))
    };
}

#[test]
fn a_fact_context_is_made_for_each_shape_a_lookup_reads() {
    // No body reads the facts it is given, so no call gets a body of its
    // own for them; one lookup per shape gets each one body, whether the
    // fact is there or not. All of them call the one promoted copy of a
    // callee.
    let none = context_bodies(fact_program!("fact_no_find_10"));
    assert_eq!(none, context_bodies(fact_program!("fact_no_find_40")));
    for (small, large) in [
        (
            fact_program!("fact_useful_10"),
            fact_program!("fact_useful_40"),
        ),
        (
            fact_program!("fact_present_10"),
            fact_program!("fact_present_40"),
        ),
    ] {
        let made = [small, large].map(|source| context_bodies(source) - none);
        assert_eq!(made, [10 + 1, 40 + 1]);
    }
}

#[test]
fn recursive_fact_arguments_do_not_form_context_combinations() {
    let none = context_bodies(fact_program!("fact_no_find_10"));
    for (width, source) in [
        (4, fact_program!("fact_recursive_4")),
        (8, fact_program!("fact_recursive_8")),
    ] {
        let made = context_bodies(source) - none;
        assert!((1..=2 * width).contains(&made), "{width}: {made}");
    }
}

#[test]
fn a_borrowed_facts_parameter_admits_a_productive_context() {
    let fixture = include_str!(
        "../cases/facts/fact-contexts-cross-helper-chains-without-changing-first-match.hd"
    );
    let prefix = fixture.split("pub fn main()").next().unwrap_or_default();
    let main = include_str!("programs/structure_specialize/borrowed_fact_main.hd");
    let none = context_bodies(fact_program!("fact_no_find_10"));
    assert!(context_bodies(&format!("{prefix}{main}")) > none);
}

#[test]
fn changing_a_factory_downcast_proof_keeps_warm_code_identical_to_cold() {
    const MAIN: &str = include_str!("programs/structure_specialize/fact_probe.hd");
    let declaration = |annotation: &str, value: &str| {
        include_str!("programs/structure_specialize/fact_declaration.hd")
            .replace("@text(\"first\")", &format!("@{annotation}(\"{value}\")"))
    };
    let cases = [
        ("text", "first", "first\n"),
        ("other", "different", "missing\n"),
        ("text", "second", "second\n"),
        ("text", "third", "third\n"),
    ];
    for target in [
        hd_driver::EngineTarget::V8,
        hd_driver::EngineTarget::Wasmtime,
    ] {
        let store = hd_testkit::warm_std_store();
        let compile = |store: &dyn CacheStore, facts: &str| {
            let mut sources = MemorySources::default();
            sources.insert("main.hd", MAIN);
            sources.insert("facts.hd", facts);
            let host = hd_testkit::serial_host(&sources, store);
            let output = build_packages(
                &host,
                "app",
                &Packages {
                    target,
                    build_profile: BuildProfile::Release,
                    level: OptLevel::Optimized,
                    verify_own: true,
                    ..Packages::default()
                },
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!output.diags.has_errors(), "{}", output.render());
            output
        };
        for (annotation, value, expected) in cases {
            let facts = declaration(annotation, value);
            let edited = compile(&store, &facts);
            let cold = compile(&hd_testkit::warm_std_store(), &facts);
            assert_eq!(edited.wasm, cold.wasm, "{annotation}({value}): stale code");
            let warm = compile(&store, &facts);
            assert_eq!(warm.wasm, edited.wasm, "unchanged warm artifact differs");
            assert_eq!(warm.counters.hit("link"), 1, "unchanged link was rebuilt");
            for output in [&edited, &cold, &warm] {
                let ran = hd_testkit::stages::node_host::run(
                    output.wasm.as_ref().expect("wasm"),
                    &[],
                    std::time::Duration::from_secs(5),
                )
                .expect("bounded Node run");
                assert_eq!(ran.exit, 0, "{}", String::from_utf8_lossy(&ran.stderr));
                assert_eq!(ran.stdout, expected.as_bytes());
                assert!(ran.stderr.is_empty(), "{ran:?}");
            }
        }
    }
}
