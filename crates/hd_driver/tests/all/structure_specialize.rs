//! Generated Structure walks specialize only in the release pipeline. A
//! hand-written consumer stays ordinary user code.

use hd_cache::CacheStore;
use hd_driver::{BuildProfile, Goal, Host, OptLevel, Packages, build_packages};
use hd_project::MemorySources;

const SOURCE: &str = include_str!("programs/structure_specialize/source.hd");

fn built(level: OptLevel) -> hd_driver::Output {
    build_source(level, SOURCE)
}

fn build_source(level: OptLevel, source: &str) -> hd_driver::Output {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = hd_testkit::warm_std_store();
    let host = Host {
        render_tir: &["app/*"],
        ..hd_testkit::serial_host(&sources, &store)
    };
    let packages = Packages {
        build_profile: BuildProfile::Release,
        level,
        ..Packages::default()
    };
    build_packages(
        &host,
        "app",
        &packages,
        &Goal::Program {
            entry: "main".into(),
        },
    )
}

fn own<'a>(output: &'a hd_driver::Output, path: &str) -> &'a str {
    match output
        .own_text
        .iter()
        .find(|(candidate, _)| candidate.contains(path))
    {
        Some((_, body)) => body.text.as_str(),
        None => panic!("no {path} body; have {:?}", output.own_text.keys()),
    }
}

#[test]
fn a_closed_generated_walk_specializes_and_an_enum_get_keeps_its_check() {
    let release = built(OptLevel::Optimized);
    assert!(release.diags.is_empty(), "{}", release.render());
    let release_total = own(&release, "derive Total for Pair.total");
    assert!(!release_total.contains("structure walk"), "{release_total}");
    assert!(
        !release_total.contains("Walker.data_variant"),
        "{release_total}"
    );
    assert!(
        !release_total.contains("Walker.data_member"),
        "{release_total}"
    );
    assert!(!release_total.contains("Walker.member"), "{release_total}");
    let release_format = own(&release, "derive FormatWalk for Pair.format_walk");
    assert!(
        !release_format.contains("Serializer.begin_data"),
        "{release_format}"
    );
    assert!(
        !release_format.contains("Serializer.end_data"),
        "{release_format}"
    );
    let release_eq = own(&release, "derive Eq for Pair.eq");
    assert!(
        !release_eq.contains("VariantRecord[HdS].holds"),
        "{release_eq}"
    );
    assert!(
        !release_eq.contains("FieldRecord[HdS, HdF].get"),
        "{release_eq}"
    );
    assert!(
        release_eq.contains("[%13 .left]") || release_eq.contains(".left]"),
        "{release_eq}"
    );
    // An enum's `get` is its handle's getter, copied in (#2993): no
    // accessor call, and the getter's own variant check stays.
    let release_same = own(&release, "derive Same for Shape.same");
    assert!(
        !release_same.contains("FieldRecord[HdS, HdF].get"),
        "{release_same}"
    );
    assert!(
        release_same.contains("structure-variant-mismatch"),
        "{release_same}"
    );

    let dev = built(OptLevel::Dev);
    assert!(dev.diags.is_empty(), "{}", dev.render());
    let dev_total = own(&dev, "derive Total for Pair.total");
    assert!(dev_total.contains("structure walk"), "{dev_total}");

    let manual = own(&release, "impl Total for Manual.total");
    assert!(!manual.contains("structure walk"), "{manual}");
}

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

/// The linked function names of a release build of a user template whose records have `width` fields, one of them marked
/// by a fact function's call (#3337).
fn handle_lookups(width: usize) -> Vec<String> {
    use std::fmt::Write as _;
    let mut fields = String::new();
    for i in 0..width {
        // ruled out: writing to a `String` cannot fail.
        let _ = writeln!(fields, "    f{i}: i64");
    }
    let source = include_str!("programs/structure_specialize/handle_lookups.hd")
        .replace("@PLAIN@\n", &fields)
        .replace("@MARKED@\n", &fields);
    linked_probe(&source).0
}

fn linked(source: &str) -> (Vec<String>, usize) {
    linked_program(source, false)
}

fn linked_probe(source: &str) -> (Vec<String>, usize) {
    linked_program(source, true)
}

fn linked_program(source: &str, check_probe: bool) -> (Vec<String>, usize) {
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
            instruction_origins: true,
            verify_own: true,
            ..Packages::default()
        },
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!output.diags.has_errors(), "{}", output.render());
    // Like the functions stage, use the linker's records. Release
    // modules can omit the optional Wasm name section.
    let names: Vec<_> = output
        .instruction_origins
        .into_iter()
        .map(|f| f.name)
        .collect();
    // The link copies a small `main` into the entry that calls it.
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("app/main/main#") || n == "rt:entry_init"),
        "{names:?}"
    );
    let wasm = output.wasm.as_ref().expect("wasm");
    if check_probe {
        let result =
            hd_testkit::stages::node_host::run(wasm, &[], std::time::Duration::from_secs(5));
        assert!(
            matches!(&result, Ok(ran) if ran.exit == 0 && ran.stdout == b"0 1 1\n" && ran.stderr.is_empty()),
            "{result:?}"
        );
    }
    (names, wasm.len())
}

#[test]
fn user_template_lookups_through_handles_fold_at_both_widths() {
    let small_names = handle_lookups(8);
    let large_names = handle_lookups(32);
    for names in [&small_names, &large_names] {
        // The lookup folds at both widths. A walk above the copy
        // budget can keep a shared method and its runtime branch.
        for gone in ["Facts.find", "FieldRecord.fact", "shape_plain"] {
            assert!(
                !names.iter().any(|n| n.contains(gone)),
                "{gone} is linked: {names:?}"
            );
        }
    }
    for (width, names) in [(8, &small_names), (32, &large_names)] {
        if width == 32 && names.iter().any(|n| n.contains("AnyMark.member#")) {
            continue;
        }
        for gone in ["plain_marked", "marked_plain"] {
            assert!(
                !names.iter().any(|n| n.contains(gone)),
                "{gone} is linked: {names:?}"
            );
        }
    }
}

fn field_program(template: &str, width: usize) -> String {
    use std::fmt::Write as _;
    let mut fields = String::new();
    let mut args = String::new();
    for i in 2..width {
        let _ = writeln!(fields, "    f{i}: i32");
        let _ = write!(args, ", f{i}: {i}");
    }
    template
        .replace("@FIELDS@", &fields)
        .replace("@ARGS@", &args)
}

#[test]
fn flag_fields_keep_the_previous_member_of_a_user_walk() {
    for width in [2, 8] {
        let source = field_program(
            include_str!("programs/structure_specialize/adjacent.hd"),
            width,
        );
        let (names, _) = linked(&source);
        for gone in ["wrong_repeat", "wrong_distinct", "distinct_neighbors"] {
            assert!(!names.iter().any(|n| n.contains(gone)), "{gone} linked");
        }
    }
}

#[test]
fn indexed_fact_load_proves_the_direct_downcast_in_a_template() {
    for width in [2, 8] {
        let source = field_program(fact_program!("direct"), width);
        // The first item is a Label, so its check is gone; the neighboring
        // item is a Mark and must keep its type check.
        let (_, proven) = linked(&source.replace("@INDEX@", "0"));
        let (_, checked) = linked(&source.replace("@INDEX@", "1"));
        assert!(proven < checked, "{proven} against {checked}");
    }
}

#[test]
fn flag_fields_select_one_writer_at_both_widths() {
    for width in [2, 8] {
        let source = field_program(include_str!("programs/structure_specialize/row.hd"), width);
        let (_, plain) = linked(&source.replace("@RENAME@", ""));
        let (names, renamed) = linked(&source.replace("@RENAME@", "    @rename(\"row_id\")\n"));
        assert!(renamed <= plain + 5000, "{plain} → {renamed}");
        for gone in ["CheckedFrame", "inline_keys", "UniqueNames", ".regular"] {
            assert!(!names.iter().any(|n| n.contains(gone)), "{gone} linked");
        }
    }
}

#[test]
fn unrolled_user_scan_folds_both_hit_and_miss() {
    for width in [2, 8] {
        let fields = (0..width)
            .map(|i| format!("    f{i}: i64"))
            .collect::<Vec<_>>()
            .join("\n");
        let source = include_str!("programs/structure_specialize/scan.hd")
            .replace("@PLAIN@", &fields)
            .replace("@MARKED@", &fields);
        let (names, ..) = linked_probe(&source);
        for dead in ["plain_marked", "marked_plain", "shape_plain"] {
            assert!(
                !names.iter().any(|n| n.contains(dead)),
                "{dead} linked at {width} fields"
            );
        }
    }
}

#[test]
fn nested_expansion_preserves_dynamic_and_over_budget_loops() {
    let source = include_str!("../cases/linked-functions/unroll-only-the-bounded-inner-loop.hd");
    let release = build_source(OptLevel::Optimized, source);
    assert!(release.diags.is_empty(), "{}", release.render());
    for path in ["app/main/scan", "app/main/wide"] {
        let body = own(&release, path);
        assert_eq!(body.matches(" = Loop ").count(), 1, "{body}");
    }
}
