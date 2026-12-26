use hd_driver::testing::positions::*;

mod tests {
    use std::sync::{Arc, OnceLock};

    use hd_base::wire::Writer;
    use hd_base::{FileId, HashMap, NodeIdx};
    use hd_iface::Src;
    use hd_testkit::parse;

    use super::*;

    /// A stored body (`hd_tir::body::Stored`) that has nothing but one syntax
    /// node, `node`: no tables, an outline of zeros, then its nodes.
    fn stored(node: u32) -> Vec<u8> {
        let mut w = Writer::default();
        for word in [0, 0, 1, 0, 12 + 4 * 12, 11] {
            w.u32(word);
        }
        for _ in 0..11 {
            w.u32(0);
        }
        w.u32(1);
        w.u32(node);
        w.bytes
    }

    #[test]
    fn a_duplicate_or_bad_frame_does_not_hide_other_bodies() {
        let mut frames = Writer::default();
        let mut bodies = Writer::default();
        let rows = ["first", "first", "broken", "invalid", "last"];
        frames.len_of(&rows);
        bodies.len_of(&rows);
        for (i, name) in rows.into_iter().enumerate() {
            let path = format!("pkg/{name}");
            frames.str(&path);
            frames.u32(1);
            frames.blob(if name == "invalid" {
                &[0xff]
            } else {
                name.as_bytes()
            });
            frames.u8(u8::from(i == 1));
            bodies.hash(hd_base::hash128(path.as_bytes()));
            bodies.blob(&if name == "broken" {
                Vec::new()
            } else {
                stored(4)
            });
        }
        // Where each body's frame stands: its node, a code line, and the
        // lines after that one's start.
        frames.len_of(&rows);
        for _ in rows {
            frames.u8(0);
            for word in [1, 4, 0, 2] {
                frames.u32(word);
            }
        }
        let mut entry = Writer::default();
        entry.u32(8);
        for section in 0..8 {
            entry.blob(match section {
                3 => &bodies.bytes,
                7 => &frames.bytes,
                _ => &[],
            });
        }
        let source = ModuleSource {
            file: "lib.hd".into(),
            hash: hd_base::hash128(b""),
            texts: hd_driver::testing::texts_ready(vec!["".into()]),
            index: 0,
            check: Some(entry.bytes.into()),
            input: Arc::new(ModuleInput {
                code_lines: Some(Arc::from([4])),
                ..ModuleInput::default()
            }),
            read: OnceLock::new(),
        };
        let positions = positions_of(
            vec![("pkg".into(), "pkg".into(), Arc::new(source))],
            HashMap::default(),
        );
        assert_eq!(positions.line("pkg/first", 0), Some(("lib.hd", 7)));
        assert!(!positions.hidden("pkg/first"));
        assert_eq!(positions.line("pkg/broken", 0), None);
        assert_eq!(positions.line("pkg/invalid", 0), None);
        assert_eq!(positions.line("pkg/last", 0), Some(("lib.hd", 7)));
    }

    #[test]
    fn anchor_lines_preserve_lf_positions_for_all_syntax_nodes() {
        for text in [
            "",
            "\n\n",
            "fn f() -> i32:\n    +1",
            "# λ\r\n\r\nfn f() -> string:\r\n    \"é\"\r\n",
            "# first\r# second\r\nfn f() -> i32:\r    +1\n",
            "# before\n\nfn f() -> string:\n    \"first\\nsecond\"\n",
        ] {
            let parse = parse(text.as_bytes());
            let syn: Vec<_> = (0..parse.tree.len())
                .map(|n| NodeIdx::from_raw(u32::try_from(n).unwrap()))
                .chain([NodeIdx::NONE, NodeIdx::from_raw(u32::MAX - 1)])
                .collect();
            let src = Src {
                parse: &parse,
                text,
                file: FileId::from_raw(0),
            };
            let expected: Vec<_> = syn
                .iter()
                .map(|&node| {
                    if node == NodeIdx::NONE || node.idx() >= parse.tree.len() {
                        return None;
                    }
                    let lo = src.span(parse.tree.node(node)).lo as usize;
                    Some((
                        "source.hd",
                        u32::try_from(text[..lo].matches('\n').count()).unwrap() + 1,
                    ))
                })
                .collect();
            let line_starts = lf_line_starts(&parse, text);
            assert_eq!(text_line_starts(text), line_starts, "{text:?}");
            let positions = positions_of(
                vec![(
                    "pkg".into(),
                    "pkg".into(),
                    Arc::new(ModuleSource {
                        file: "source.hd".into(),
                        hash: hd_base::hash128(text.as_bytes()),
                        texts: hd_driver::testing::texts_ready(vec![text.into()]),
                        index: 0,
                        check: None,
                        input: Arc::new(ModuleInput::default()),
                        read: OnceLock::from(Some(Module {
                            bodies: [(
                                "pkg/f".into(),
                                Body {
                                    syn: syn.into(),
                                    name: "f".into(),
                                    hidden: false,
                                    fallback: Arc::from([]),
                                    sites: None,
                                },
                            )]
                            .into_iter()
                            .collect(),
                            parse: OnceLock::from(Arc::new(parse)),
                            line_starts: OnceLock::from(line_starts),
                        })),
                    }),
                )],
                HashMap::default(),
            );
            for (inst, expected) in expected.into_iter().enumerate() {
                assert_eq!(
                    positions.line("pkg/f", u32::try_from(inst).unwrap()),
                    expected,
                    "{text:?}"
                );
            }
            assert_eq!(positions.line("pkg/f", u32::MAX), None);
            assert_eq!(positions.line("pkg/missing", 0), None);
        }
    }

    #[test]
    fn retained_sources_match_wire_positions_on_cold_warm_and_comment_edits() {
        use hd_cache::MemoryStore;
        use hd_driver::{Goal, PositionPool, build};
        use hd_project::MemorySources;

        let original = include_str!("programs/positions/retained_sources.hd");
        let edited = format!("# λ: current source lines\n\n{original}");
        let store = MemoryStore::default();
        let mut pool = PositionPool::default();
        for (round, text) in [original, original, edited.as_str()]
            .into_iter()
            .enumerate()
        {
            let mut sources = MemorySources::default();
            sources.insert("main.hd", text);
            let host = hd_testkit::serial_host(&sources, &store);
            let mut output = build(
                &host,
                "app",
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!output.diags.has_errors(), "{}", output.render());
            let reused = output.positions(&mut pool);
            // A warm run's inputs: no parse, only the skims' code lines, which the entries' frame sites are relative to.
            let warm = |keep_lines: bool| -> Vec<_> {
                position_inputs(&output)
                    .iter()
                    .map(|i| {
                        Arc::new(ModuleInput {
                            code_lines: i.code_lines.clone().filter(|_| keep_lines),
                            ..ModuleInput::default()
                        })
                    })
                    .collect()
            };
            let (sited, unsited) = (warm(true), warm(false));
            let retained = std::mem::replace(position_inputs_mut(&mut output), sited);
            let wire = output.positions(&mut PositionPool::default());
            *position_inputs_mut(&mut output) = unsited;
            let parsed = output.positions(&mut PositionPool::default());
            *position_inputs_mut(&mut output) = retained;
            let table = hd_run::frames::LineTable::parse(output.wasm.as_ref().expect("Wasm"))
                .expect("line table");
            let anchors: Vec<_> = table
                .functions()
                .into_iter()
                .flat_map(|(_, _, rows)| rows.into_iter().flatten())
                .collect();
            for hd_run::frames::Anchored { item, inst } in &anchors {
                assert_eq!(reused.name(item), wire.name(item));
                assert_eq!(reused.line(item, *inst), wire.line(item, *inst));
                assert_eq!(reused.line(item, *inst), parsed.line(item, *inst));
                assert_eq!(reused.fallback(item, *inst), wire.fallback(item, *inst));
            }
            // The frames' lines read no parse of a module (#2423).
            for (_, _, source) in position_modules(&wire) {
                if let Some(Some(read)) = source.read.get() {
                    assert!(read.parse.get().is_none(), "{} was parsed", source.file);
                }
            }
            for hd_run::frames::Anchored { item, inst } in &anchors {
                assert_eq!(reused.span(item, *inst), wire.span(item, *inst));
            }
            assert!(anchors.len() > 10);
            if round == 0 {
                for goal in [Goal::Analyze, Goal::CheckTests] {
                    let cold = MemoryStore::default();
                    let host = hd_testkit::serial_host(&sources, &cold);
                    let checked = build(&host, "app", &goal);
                    assert!(!checked.diags.has_errors(), "{}", checked.render());
                    let lazy = checked.positions(&mut PositionPool::default());
                    // Analysis need not check the runtime linked by Program.
                    let mut compared = 0;
                    for hd_run::frames::Anchored { item, inst } in &anchors {
                        let line = reused.line(item, *inst);
                        if matches!(line, Some(("main.hd", _))) {
                            assert_eq!(lazy.line(item, *inst), line);
                            assert_eq!(lazy.span(item, *inst), reused.span(item, *inst));
                            compared += 1;
                        }
                    }
                    assert!(compared > 0);
                }
            }
            for (m, input) in position_inputs(&output).iter().enumerate() {
                if let Some(parse) = &input.parse
                    && let Some((_, _, source)) = position_modules(&reused)
                        .iter()
                        .find(|(p, _, _)| p == &output.modules[m])
                    && let Some(Some(read)) = source.read.get()
                    && let Some(read_parse) = read.parse.get()
                {
                    assert!(Arc::ptr_eq(parse, read_parse));
                }
            }
        }
    }

    #[test]
    fn a_test_name_is_quoted_as_a_literal() {
        assert_eq!(quoted("sums prices"), "\"sums prices\"");
        assert_eq!(quoted("a \"b\" \\"), "\"a \\\"b\\\" \\\\\"");
    }
}
