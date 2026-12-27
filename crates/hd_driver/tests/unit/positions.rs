use hd_driver::testing::positions::*;

mod tests {
    use std::sync::Arc;

    use hd_base::BuildProfile;
    use hd_base::wire::Writer;

    use super::*;

    /// A `check` entry with one body per row: its path, its flags and the
    /// bytes of its runs.
    fn entry(rows: &[(&str, u8, &[u8])]) -> Arc<[u8]> {
        let mut frames = Writer::default();
        frames.len_of(rows);
        for (name, flags, runs) in rows {
            frames.str(&format!("pkg/{name}"));
            frames.str(name);
            frames.u8(*flags);
            frames.u32(1);
            frames.u32(1);
            frames.str("");
            frames.blob(runs);
        }
        let mut entry = Writer::default();
        entry.u32(8);
        for section in 0..8 {
            entry.blob(if section == 7 { &frames.bytes } else { &[] });
        }
        entry.bytes.into()
    }

    fn positions(profile: BuildProfile, rows: &[(&str, u8, &[u8])]) -> Positions {
        let source = ModuleSource::new("lib.hd".into(), profile, entry(rows), Arc::from([4, 9]));
        let modules = vec![("pkg".into(), "shop".into(), Arc::new(source))];
        Positions::of(
            modules,
            [("pkg/case".into(), "adds".into())].into_iter().collect(),
        )
    }

    #[test]
    fn a_run_stands_on_the_line_of_its_code_line_and_the_newlines_after_it() {
        // Two instructions on the second code line, one that no source
        // writes, one two lines below the first code line, one before it.
        let runs = [2, 3, 0, 1, 0, 0, 1, 2, 2, 1, 1, 3];
        let found = positions(BuildProfile::Checked, &[("f", 0, &runs)]);
        let lines = (0..6).map(|inst| found.line("pkg/f", inst).map(|(_, line)| line));
        let expected = [Some(10), Some(10), None, Some(7), Some(4), None];
        assert_eq!(lines.collect::<Vec<_>>(), expected);
        assert_eq!(found.line("pkg/f", u32::MAX), None);
        assert_eq!(found.line("pkg/missing", 0), None);
        assert_eq!(found.fallback("pkg/f", 1), Some(None));
        assert_eq!(found.fallback("pkg/f", 2), None);
        assert_eq!(found.name("pkg/f"), "shop.f");
        assert_eq!(found.name("pkg/case"), "test \"adds\"");
    }

    #[test]
    fn a_duplicate_or_bad_body_does_not_hide_others() {
        let at = [1, 2, 2];
        let rows: [(&str, u8, &[u8]); 5] = [
            ("first", 0, &at),
            ("first", 1, &[1, 2, 5]),
            ("empty", 0, &[]),
            // No such code line, and a number that never ends.
            ("bad", 0, &[1, 9, 0, 0xff]),
            ("last", 1, &at),
        ];
        let found = positions(BuildProfile::Checked, &rows);
        assert_eq!(found.line("pkg/first", 0), Some(("lib.hd", 7)));
        assert!(!found.hidden("pkg/first"));
        assert_eq!(found.line("pkg/empty", 0), None);
        assert_eq!(found.line("pkg/bad", 0), None);
        assert_eq!(found.line("pkg/last", 0), Some(("lib.hd", 7)));
        assert!(found.hidden("pkg/last"));
    }

    #[test]
    fn a_configured_pair_stands_where_the_profiles_own_body_does() {
        let rows: [(&str, u8, &[u8]); 2] = [("f", 2, &[1, 2, 0]), ("f", 4, &[1, 3, 0])];
        for (profile, line) in [(BuildProfile::Checked, 5), (BuildProfile::Release, 10)] {
            let found = positions(profile, &rows);
            assert_eq!(found.line("pkg/f", 0), Some(("lib.hd", line)));
        }
    }

    /// The lines a program's table names are the same whether the modules
    /// were checked by this build or read from its cache, whichever goal
    /// reads them, and a comment above them moves them.
    #[test]
    fn a_line_follows_the_text_in_cold_warm_and_commented_builds() {
        use hd_cache::MemoryStore;
        use hd_driver::{Goal, PositionPool, build};
        use hd_project::MemorySources;

        let original = include_str!("programs/positions/retained_sources.hd");
        let edited = format!("# λ: current source lines\n\n{original}");
        let store = MemoryStore::default();
        let mut pool = PositionPool::default();
        let mut first = Vec::new();
        for (text, moved) in [(original, 0), (original, 0), (edited.as_str(), 2)] {
            let mut sources = MemorySources::default();
            sources.insert("main.hd", text);
            let host = hd_testkit::serial_host(&sources, &store);
            let goal = Goal::Program {
                entry: "main".into(),
            };
            let output = build(&host, "app", &goal);
            assert!(!output.diags.has_errors(), "{}", output.render());
            let positions = output.positions(&mut pool);
            let table = hd_run::frames::LineTable::parse(output.wasm.as_ref().expect("Wasm"))
                .expect("line table");
            let functions = table.functions().into_iter();
            let anchors = functions.flat_map(|(_, _, rows)| rows.into_iter().flatten());
            let lines: Vec<_> = anchors
                .filter_map(|a| {
                    let (file, line) = positions.line(&a.item, a.inst)?;
                    (file == "main.hd").then_some((a.item, a.inst, line - moved))
                })
                .collect();
            assert!(!lines.is_empty());
            if !first.is_empty() {
                assert_eq!(lines, first);
                continue;
            }
            for goal in [Goal::Analyze, Goal::CheckTests] {
                let cold = MemoryStore::default();
                let host = hd_testkit::serial_host(&sources, &cold);
                let checked = build(&host, "app", &goal);
                assert!(!checked.diags.has_errors(), "{}", checked.render());
                let positions = checked.positions(&mut PositionPool::default());
                for (item, inst, line) in &lines {
                    assert_eq!(positions.line(item, *inst), Some(("main.hd", *line)));
                }
            }
            first = lines;
        }
    }

    #[test]
    fn a_test_name_is_quoted_as_a_literal() {
        assert_eq!(quoted("sums prices"), "\"sums prices\"");
        assert_eq!(quoted("a \"b\" \\"), "\"a \\\"b\\\" \\\\\"");
    }
}
