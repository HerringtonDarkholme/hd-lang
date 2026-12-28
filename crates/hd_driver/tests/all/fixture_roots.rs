//! What a build of a stage case's own functions (`Goal::Fixture`) says of
//! itself. The code that such a build has is stage cases (`fixture-roots/`).
//!
//! These stay in Rust: no command makes this build, and no view of a case shows
//! its origins as they are, or its lookups.

use hd_driver::{Goal, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;

fn built(text: &str, level: OptLevel, goal: &Goal) -> Output {
    built_packages(
        text,
        &Packages {
            level,
            ..Packages::default()
        },
        goal,
    )
}

fn built_packages(text: &str, packages: &Packages<'_>, goal: &Goal) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    build_packages(&host, "app", packages, goal)
}

#[test]
fn uncalled_fixture_bodies_keep_origins_and_notes_on_warm_builds() {
    let source = include_str!("fixture_roots.hd");
    let goal = Goal::Fixture {
        modules: vec!["main".into()],
    };
    for level in [OptLevel::Dev, OptLevel::Optimized] {
        let plain = built(source, level, &goal);
        assert!(!plain.diags.has_errors(), "{}", plain.render());
        for _ in 0..2 {
            let mapped = built_packages(
                source,
                &Packages {
                    level,
                    instruction_origins: true,
                    ..Packages::default()
                },
                &goal,
            );
            assert!(!mapped.diags.has_errors(), "{}", mapped.render());
            assert_eq!(
                mapped.wasm, plain.wasm,
                "mapping must preserve fixture bytes"
            );
            assert_eq!(mapped.fixture_notes, plain.fixture_notes);
            assert_eq!(mapped.fixture_notes.len(), 1);
            let f = mapped
                .instruction_origins
                .iter()
                .find(|f| f.name == "app/main/f#0")
                .expect("uncalled fixture function has an origin map");
            assert_eq!(f.item.as_deref(), Some("app/main/f"));
            assert!(!f.instructions.is_empty());
            assert!(f.instructions.iter().any(|i| i.origin.is_some()));
        }
    }
}
