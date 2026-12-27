//! Development views preserve actual code and attribution across optimizers.
use hd_driver::{EngineTarget, Goal, OptLevel, Packages, build_packages};
use hd_project::MemorySources;

const SOURCE: &str = include_str!("programs/fixture_views/source.hd");

#[test]
fn count_labels_preserve_bytes_offsets_and_real_source_origins() {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", SOURCE);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let goal = Goal::Fixture {
        modules: vec!["main".into()],
    };
    let mut by_level = [None, None];
    for target in [EngineTarget::V8, EngineTarget::Wasmtime] {
        for level in [OptLevel::Dev, OptLevel::Optimized] {
            let plain = build_packages(
                &host,
                "app",
                &Packages {
                    target,
                    level,
                    ..Packages::default()
                },
                &goal,
            );
            let mapped = build_packages(
                &host,
                "app",
                &Packages {
                    target,
                    level,
                    instruction_origins: true,
                    ..Packages::default()
                },
                &goal,
            );
            assert!(!mapped.diags.has_errors(), "{}", mapped.render());
            assert_eq!(plain.wasm, mapped.wasm, "{target:?} {level:?}");
            let text = mapped
                .instruction_origins
                .iter()
                .find(|f| f.name == "app/main/duplicate_text#0")
                .expect("string map");
            let operations: Vec<_> = text
                .counts
                .iter()
                .map(|c| (c.action, c.subject.clone(), c.origin))
                .collect();
            let baseline = &mut by_level[usize::from(level == OptLevel::Optimized)];
            if let Some(expected) = baseline {
                assert_eq!(
                    &operations, expected,
                    "inlining must not duplicate or lose count sites"
                );
            } else {
                *baseline = Some(operations);
            }
            let f = mapped
                .instruction_origins
                .iter()
                .find(|f| f.name == "app/main/duplicate#0")
                .expect("duplicate map");
            assert!(!f.counts.is_empty());
            assert!(
                f.counts
                    .iter()
                    .any(|c| c.subject == "app.main.Value [text.0]")
            );
            let spans = hd_testkit::stages::spans::Spans::of(&mapped, "main.hd");
            for c in &f.counts {
                assert!(
                    f.instructions.iter().any(|i| i.offset == c.offset),
                    "count has an actual encoded opcode"
                );
                let origin = c.origin.expect("a real source instruction");
                let (lo, hi) = spans
                    .span(f.item.as_deref().expect("item"), origin)
                    .expect("source span");
                assert!(lo < hi && hi <= SOURCE.len());
            }
            for origin in f
                .before_opt
                .iter()
                .chain(f.instructions.iter().map(|i| &i.origin))
                .flatten()
            {
                assert!(
                    spans
                        .span(f.item.as_deref().expect("item"), *origin)
                        .is_some(),
                    "internal metadata tokens never escape"
                );
            }
            let layout = &mapped
                .fixture_layouts
                .iter()
                .find(|l| l.layout.name == "app.main.Value")
                .expect("layout")
                .layout;
            // Fields in declaration order, at rustc's `univariant` offsets
            // (#1422): the 4-aligned `text` and integer `items` first, `flag` last.
            assert_eq!(layout.at.size, 16);
            assert_eq!(
                layout
                    .fields
                    .iter()
                    .map(|f| (f.path.as_str(), f.offset))
                    .collect::<Vec<_>>(),
                [("flag", 12), ("text", 0), ("items", 8)]
            );
            assert_eq!(
                layout
                    .at
                    .counted
                    .iter()
                    .map(|&(offset, _)| offset)
                    .collect::<Vec<_>>(),
                [0]
            );
        }
    }
}

#[test]
fn topic_views_ignore_unrelated_source_and_function_numbering() {
    let show = |view: &str, text: &str| {
        let case = format!("# @dump: {view}\n{text}");
        hd_testkit::stages::show(&case, view).expect("a view")
    };
    let code =
        "fn duplicate(value: string) -> (string, string):\n    # subject\n    (value, value)\n";
    let extra = format!(
        "struct Other:\n    text: string\nfn unrelated(text: string) -> (string, string): (text, text)\n{code}"
    );
    let expected = show("counts", code);
    assert!(expected.contains("retain string"), "{expected}");
    assert_eq!(expected, show("counts", &extra));
    let code = "# subject\nstruct Pair:\n    small: u8\n    large: i64\n";
    let extra = format!("struct Other:\n    text: string\n{code}");
    assert_eq!(show("layout", code), show("layout", &extra));
}
