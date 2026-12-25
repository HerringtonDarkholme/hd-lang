use crate::strip_comments_src::strip_browser_source;

mod tests {
    use super::strip_browser_source;
    use hd_project::SourceSet;

    fn line_count(source: &str) -> usize {
        hd_testkit::lex(source.as_bytes()).tokens.line_start.len()
    }

    type NormalToken = (u8, String, (usize, usize));

    /// Independent oracle: normal declarations retain token text, kind and
    /// line/column. The parser supplies the declaration boundary, not the
    /// build-time remover's merged spans. Each parse shares one line index.
    fn normal_tokens(source: &str) -> Result<Vec<NormalToken>, String> {
        let parsed = hd_testkit::parse(source.as_bytes());
        if !parsed.diagnostics.is_empty() {
            return Err(format!("{:#?}", parsed.diagnostics));
        }
        let mut out = Vec::new();
        for node in parsed.tree.root().children() {
            if node.kind() == hd_syntax::SyntaxKind::TestsBlock {
                continue;
            }
            for token in node.first_token().idx()..=node.last_token().idx() {
                let start = parsed.tokens.start[token] as usize;
                let end = parsed.tokens.end[token] as usize;
                out.push((
                    parsed.tokens.kind[token] as u8,
                    source[start..end].to_owned(),
                    parsed.line_column(source, start),
                ));
            }
        }
        Ok(out)
    }

    #[test]
    fn browser_omits_only_real_test_blocks_and_preserves_normal_token_positions()
    -> Result<(), String> {
        hd_testkit::install_parser();
        let source = include_str!("strip_comments.hd");
        for newline in ["\n", "\r\n"] {
            let source = source.replace('\n', newline);
            let out = strip_browser_source(&source).map_err(|d| format!("{d:?}"))?;
            assert_eq!(normal_tokens(&source)?, normal_tokens(&out)?);
            assert_eq!(line_count(&source), line_count(&out));
            assert!(!out.contains("private test"));
            assert!(!out.contains("nested comment"));
            assert!(out.contains("é # tests:"));
            assert!(out.contains("still here"));
        }
        Ok(())
    }

    #[test]
    fn browser_std_retains_every_normal_token_in_every_file() -> Result<(), String> {
        hd_testkit::install_parser();
        let mut removed = 0;
        let sources = hd_testkit::std_library();
        for file in sources.list() {
            let path = file.path;
            if path == hd_driver::ENTRY_PATH {
                continue;
            }
            let bytes = sources
                .read(&path)
                .ok_or_else(|| format!("missing {path}"))?;
            let source = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
            let out = strip_browser_source(source).map_err(|d| format!("{path}: {d:?}"))?;
            assert_eq!(normal_tokens(source)?, normal_tokens(&out)?, "{path}");
            assert_eq!(line_count(source), line_count(&out), "{path}");
            let parsed = hd_testkit::parse(out.as_bytes());
            assert!(
                parsed
                    .tree
                    .root()
                    .children()
                    .all(|node| node.kind() != hd_syntax::SyntaxKind::TestsBlock),
                "{path}"
            );
            removed += source.len() - out.len();
        }
        assert!(removed > 0, "std's own test data is absent");
        Ok(())
    }

    #[test]
    fn browser_reports_bad_source_without_stripping_a_recovered_tree() {
        hd_testkit::install_parser();
        assert!(strip_browser_source("pub fn broken(\n").is_err());
    }
}
