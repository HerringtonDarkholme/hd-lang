//! Generated Structure walks specialize only in the release pipeline. A
//! hand-written consumer stays ordinary user code.

use hd_cache::MemoryStore;
use hd_driver::{BuildProfile, Goal, Host, OptLevel, Packages, build_packages};
use hd_project::MemorySources;

const SOURCE: &str = include_str!("programs/structure_specialize/source.hd");

fn built(level: OptLevel) -> hd_driver::Output {
    build_source(level, SOURCE)
}

fn build_source(level: OptLevel, source: &str) -> hd_driver::Output {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = MemoryStore::default();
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
        let store = MemoryStore::default();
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

fn fact_work(source: &str) -> hd_mono::work::FactWork {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let (output, work) = hd_mono::work::count_fact_work(|| {
        build_packages(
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
        )
    });
    assert!(!output.diags.has_errors(), "{}", output.render());
    assert!(output.wasm.is_some());
    work
}

#[test]
fn unused_fact_arguments_make_no_contexts_at_either_source_size() {
    let small = fact_work(include_str!(
        "programs/structure_specialize/fact_no_find_10.hd"
    ));
    let large = fact_work(include_str!(
        "programs/structure_specialize/fact_no_find_40.hd"
    ));
    for work in [small, large] {
        assert_eq!(work.candidates, 0, "{work:?}");
        assert_eq!(work.clones, 0, "{work:?}");
        assert_eq!(work.candidate_rows, 0, "{work:?}");
    }
    assert!(
        large.proof_rows <= 4 * small.proof_rows,
        "{small:?} → {large:?}"
    );
}

#[test]
fn useful_fact_shapes_make_one_context_each_with_linear_body_work() {
    let small = fact_work(include_str!(
        "programs/structure_specialize/fact_useful_10.hd"
    ));
    let large = fact_work(include_str!(
        "programs/structure_specialize/fact_useful_40.hd"
    ));
    assert_eq!(small.clones, 10, "{small:?}");
    assert_eq!(large.clones, 40, "{large:?}");
    assert_eq!(
        large.candidates,
        4 * small.candidates,
        "{small:?} → {large:?}"
    );
    assert_eq!(
        large.candidate_rows,
        4 * small.candidate_rows,
        "{small:?} → {large:?}"
    );
    assert!(
        large.proof_rows <= 4 * small.proof_rows,
        "{small:?} → {large:?}"
    );
}

#[test]
fn present_fact_slots_share_the_linear_instance_budget() {
    // Each distinct shape has a present payload and lowers an indexed read.
    let small = fact_work(include_str!(
        "programs/structure_specialize/fact_present_10.hd"
    ));
    let large = fact_work(include_str!(
        "programs/structure_specialize/fact_present_40.hd"
    ));
    assert_eq!(
        (small.proven_receivers, large.proven_receivers),
        (10, 40),
        "{small:?} → {large:?}"
    );
    assert_eq!(
        (small.clones, large.clones),
        (10, 40),
        "{small:?} → {large:?}"
    );
    assert!(
        small.candidate_rows > 0 && small.proof_rows > 0,
        "{small:?}"
    );
    assert!(
        large.candidate_rows <= 4 * small.candidate_rows
            && large.proof_rows <= 4 * small.proof_rows,
        "{small:?} → {large:?}"
    );
}

#[test]
fn recursive_fact_arguments_do_not_form_context_combinations() {
    for (width, source) in [
        (
            4,
            include_str!("programs/structure_specialize/fact_recursive_4.hd"),
        ),
        (
            8,
            include_str!("programs/structure_specialize/fact_recursive_8.hd"),
        ),
    ] {
        let work = fact_work(source);
        assert!(work.clones > 0, "{work:?}");
        assert!(work.clones <= width * 2, "{work:?}");
        assert!(work.candidates <= width * 2, "{work:?}");
    }
}

#[test]
fn a_borrowed_facts_parameter_admits_a_productive_context() {
    let fixture = include_str!(
        "../cases/facts/fact-contexts-cross-helper-chains-without-changing-first-match.hd"
    );
    let prefix = fixture.split("pub fn main()").next().unwrap_or_default();
    let main = include_str!("programs/structure_specialize/borrowed_fact_main.hd");
    let work = fact_work(&format!("{prefix}{main}"));
    assert!(work.clones > 0, "{work:?}");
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
        let store = MemoryStore::default();
        let compile = |store: &MemoryStore, facts: &str| {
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
            let cold = compile(&MemoryStore::default(), &facts);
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

/// The linked function names and the fact work of a release build of a
/// user template whose records have `width` fields, one of them marked
/// by a fact function's call (#3337).
fn handle_lookups(width: usize) -> (Vec<String>, hd_mono::work::FactWork) {
    use std::fmt::Write as _;
    let mut fields = String::new();
    for i in 0..width {
        // ruled out: writing to a `String` cannot fail.
        let _ = writeln!(fields, "    f{i}: i64");
    }
    let source = include_str!("programs/structure_specialize/handle_lookups.hd")
        .replace("@PLAIN@\n", &fields)
        .replace("@MARKED@\n", &fields);
    let (names, _, work) = linked_probe(&source);
    (names, work)
}

fn linked(source: &str) -> (Vec<String>, usize, hd_mono::work::FactWork) {
    linked_program(source, false)
}

fn linked_probe(source: &str) -> (Vec<String>, usize, hd_mono::work::FactWork) {
    linked_program(source, true)
}

fn linked_program(
    source: &str,
    check_probe: bool,
) -> (Vec<String>, usize, hd_mono::work::FactWork) {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let (output, work) = hd_mono::work::count_fact_work(|| {
        build_packages(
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
        )
    });
    assert!(!output.diags.has_errors(), "{}", output.render());
    // Like the functions stage, use the linker's records. Release
    // modules can omit the optional Wasm name section.
    let names: Vec<_> = output
        .instruction_origins
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert!(
        names.iter().any(|n| n.starts_with("app/main/main#")),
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
    (names, wasm.len(), work)
}

#[test]
fn user_template_lookups_through_handles_fold_with_linear_proof_work() {
    let (small_names, small) = handle_lookups(8);
    let (large_names, large) = handle_lookups(32);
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
    // The post-inline folds analyse each body once: proof work grows with
    // the fields, not with fields times lookups.
    // The inlined walk copies the literal from the constructor. A wide
    // walk can instead share its out-of-line hook with a known-slot read.
    // Neither path may make a copy per unmarked field.
    assert!(small.copied_fact_strings > 0, "{small:?}");
    assert!(
        large.copied_fact_strings <= small.copied_fact_strings,
        "{small:?} → {large:?}"
    );
    assert!(small.proof_rows > 0, "{small:?}");
    assert!(
        large.proof_rows <= 4 * small.proof_rows,
        "{small:?} → {large:?}"
    );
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
    let mut previous = 0;
    for width in [2, 8] {
        let source = field_program(
            include_str!("programs/structure_specialize/adjacent.hd"),
            width,
        );
        let (names, _, work) = linked(&source);
        assert!(work.flag_equalities >= width as u64, "{work:?}");
        for gone in ["wrong_repeat", "wrong_distinct", "distinct_neighbors"] {
            assert!(
                !names.iter().any(|n| n.contains(gone)),
                "{gone} linked, {work:?}"
            );
        }
        assert!(previous == 0 || work.flag_rows <= 4 * previous, "{work:?}");
        previous = work.flag_rows;
    }
}

#[test]
fn indexed_fact_load_proves_the_direct_downcast_in_a_template() {
    let mut previous = 0;
    for width in [2, 8] {
        let source = field_program(
            include_str!("programs/structure_specialize/direct.hd"),
            width,
        );
        let (_, _, work) = linked(&source.replace("@INDEX@", "0"));
        // The neighboring item is a Mark and must keep its type check.
        let (_, _, other) = linked(&source.replace("@INDEX@", "1"));
        assert_eq!(other.proven_downcasts, 0, "{other:?}");
        assert_eq!(work.proven_downcasts, 1, "{work:?}");
        assert!(previous == 0 || work.proof_rows <= previous * 4, "{work:?}");
        previous = work.proof_rows;
    }
}

#[test]
fn flag_fields_select_one_writer_at_both_widths() {
    let mut previous = 0;
    for width in [2, 8] {
        let source = field_program(include_str!("programs/structure_specialize/row.hd"), width);
        let (_, plain, _) = linked(&source.replace("@RENAME@", ""));
        let (names, renamed, work) =
            linked(&source.replace("@RENAME@", "    @rename(\"row_id\")\n"));
        assert!(work.flag_equalities >= width as u64, "{work:?}");
        assert!(renamed <= plain + 5000, "{plain} → {renamed}, {work:?}");
        for gone in ["CheckedFrame", "inline_keys", "UniqueNames", ".regular"] {
            assert!(
                !names.iter().any(|n| n.contains(gone)),
                "{gone} linked, {work:?}"
            );
        }
        assert!(previous == 0 || work.flag_rows <= 4 * previous, "{work:?}");
        previous = work.flag_rows;
    }
}

#[test]
fn unrolled_user_scan_folds_both_hit_and_miss() {
    let mut previous = 0;
    for width in [2, 8] {
        let fields = (0..width)
            .map(|i| format!("    f{i}: i64"))
            .collect::<Vec<_>>()
            .join("\n");
        let source = include_str!("programs/structure_specialize/scan.hd")
            .replace("@PLAIN@", &fields)
            .replace("@MARKED@", &fields);
        let (names, _, work) = linked_probe(&source);
        assert!(
            work.unroll_spent > 0 && work.unroll_spent <= work.unroll_budget,
            "{work:?}"
        );
        assert!(
            previous == 0 || work.unroll_spent <= 4 * previous,
            "{work:?}"
        );
        previous = work.unroll_spent;
        for dead in ["plain_marked", "marked_plain", "shape_plain"] {
            assert!(
                !names.iter().any(|n| n.contains(dead)),
                "{dead} linked at {width} fields, {work:?}"
            );
        }
    }
}

#[test]
fn nested_expansion_preserves_dynamic_and_over_budget_loops() {
    let source = include_str!("../cases/linked-functions/unroll-only-the-bounded-inner-loop.hd");
    let (release, work) =
        hd_mono::work::count_fact_work(|| build_source(OptLevel::Optimized, source));
    assert!(release.diags.is_empty(), "{}", release.render());
    assert!(
        work.unroll_spent > 0 && work.unroll_spent <= work.unroll_budget,
        "{work:?}"
    );
    for path in ["app/main/scan", "app/main/wide"] {
        let body = own(&release, path);
        assert_eq!(body.matches(" = Loop ").count(), 1, "{body}");
    }
}
