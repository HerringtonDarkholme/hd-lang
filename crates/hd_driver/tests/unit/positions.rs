/// The lines of a program's bodies are the same whether the modules were
/// checked by this build or read from its cache, whichever goal reads them,
/// and a comment above them moves them.
#[test]
fn a_line_follows_the_text_in_cold_warm_and_commented_builds() {
    use hd_cache::MemoryStore;
    use hd_driver::{Goal, build};
    use hd_project::MemorySources;
    use hd_testkit::stages::spans::lines;

    let original = include_str!("programs/positions/retained_sources.hd");
    let edited = format!("# λ: current source lines\n\n{original}");
    let asked: Vec<_> = ["app/main/f", "app/main/main"]
        .into_iter()
        .flat_map(|item| (0..8).map(move |inst| (item, inst)))
        .collect();
    let store = MemoryStore::default();
    let program = Goal::Program {
        entry: "main".into(),
    };
    let mut first = Vec::new();
    for (text, moved) in [(original, 0), (original, 0), (edited.as_str(), 2)] {
        let mut sources = MemorySources::default();
        sources.insert("main.hd", text);
        let output = build(&hd_testkit::serial_host(&sources, &store), "app", &program);
        assert!(!output.diags.has_errors(), "{}", output.render());
        let found = lines(&output, &asked);
        for goal in [Goal::Analyze, Goal::CheckTests] {
            let cold = MemoryStore::default();
            let checked = build(&hd_testkit::serial_host(&sources, &cold), "app", &goal);
            assert!(!checked.diags.has_errors(), "{}", checked.render());
            assert_eq!(lines(&checked, &asked), found);
        }
        let found = found.into_iter().map(|at| {
            let (file, line) = at.expect("a line");
            assert_eq!(file, "main.hd");
            line - moved
        });
        let found: Vec<_> = found.collect();
        if first.is_empty() {
            assert!(found.contains(&3) && found.contains(&6), "{found:?}");
            first = found;
        } else {
            assert_eq!(found, first);
        }
    }
}
