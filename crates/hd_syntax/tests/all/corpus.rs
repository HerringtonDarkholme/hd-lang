use hd_base::SliceSort as _;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use hd_diag::Code;
use hd_syntax::{HeaderKind, SyntaxKind, lex, parse, skeleton_from_layout, skim};

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("hd_syntax is nested below the repository root")
        .to_path_buf()
}

fn hd_files(root: &Path, output: &mut Vec<PathBuf>) {
    for entry in
        fs::read_dir(root).unwrap_or_else(|error| panic!("read {}: {error}", root.display()))
    {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            hd_files(&path, output);
        } else if path.extension().is_some_and(|extension| extension == "hd") {
            output.push(path);
        }
    }
}

fn corpus() -> Vec<PathBuf> {
    let root = repository_root();
    let mut files = Vec::new();
    hd_files(&root.join("spec/conformance"), &mut files);
    hd_files(&root.join("lib/std"), &mut files);
    files.sort_stable();
    files
}

/// Conformance cases whose expected diagnostic comes from the parser,
/// errors and warnings alike: a lexer or grammar warning is a diagnostic
/// too, so its fixture cannot parse clean.
fn parse_reported() -> BTreeSet<String> {
    let root = repository_root();
    let cases = fs::read_to_string(root.join("spec/conformance/cases.tsv")).expect("cases.tsv");
    // cost: two index passes, with O(log P) membership in P parse codes;
    // no generated production phase map is needed by this corpus test.
    let parse_codes: BTreeSet<&str> = cases
        .lines()
        .skip(1)
        .filter_map(|row| {
            let mut columns = row.split('\t');
            columns.next()?;
            if columns.next()? != "parse" {
                return None;
            }
            columns.next()?.strip_prefix("reject:")
        })
        .collect();
    cases
        .lines()
        .skip(1)
        .filter_map(|row| {
            let columns: Vec<&str> = row.split('\t').collect();
            let syntax = columns
                .get(2)
                .and_then(|expected| {
                    expected
                        .strip_prefix("reject:")
                        .or_else(|| expected.strip_prefix("warn:"))
                })
                .is_some_and(|code| parse_codes.contains(code));
            syntax.then(|| columns[0].to_owned())
        })
        .collect()
}

/// Conformance sources outside the grammar of `02-grammar.md`, reported
/// as fixture conflicts rather than fitted (M2 report).
const SPEC_CONFLICTS: &[&str] = &[
    // A CLI case whose source is deliberately unparsable (`cli.fmt.syntax-error`).
    "cli/fmt-syntax-error/src/lib.hd",
    // CLI fix-it cases check the rejection before applying parser edits.
    "cli/check-fix-parser-byte-edits/src/lib.hd",
    "cli/check-fix-parser-byte-edits/no-initializer.hd",
    "cli/check-fix-parser-migrations/src/lib.hd",
    "cli/check-fix-parser-punctuation/src/lib.hd",
    "cli/check-fix-elif-continuations/src/lib.hd",
    "cli/check-fix-legacy-syntax/src/lib.hd",
    // A check case whose last header ends the file at its colon.
    "cli/check-header-colon-ends-the-file/main.hd",
    // A check case whose broken function hides none of the others' errors
    // (`grammar.recovery.item`).
    "cli/syntax-error-other-items/items.hd",
    // A check case whose nameless items leave the next ones whole (#1879).
    "cli/syntax-error-nameless-item/items.hd",
    // A lint case whose identifier is deliberately not NFC, to show that
    // lint reports compiler errors first.
    "cli/lint-mixed-script-prerequisites/src/main.hd",
    // A text case whose casts are rejected, to check the cast hint's text.
    "cli/hint-and-fix-texts/cast-before-comma.hd",
    "cli/hint-and-fix-texts/cast-bracketed-type.hd",
    "cli/hint-and-fix-texts/cast-long-operand.hd",
    "cli/hint-and-fix-texts/cast-no-type.hd",
    // A check --fix case whose parser errors each carry the edit they name.
    "cli/check-fix-named-edits/src/syntax.hd",
];

/// The cases `KNOWN_FAILURES.tsv` lists: a fixture path, or a CLI case
/// directory `cli/NAME`. Their sources may not parse yet.
fn known_failures() -> Vec<String> {
    let text = fs::read_to_string(repository_root().join("KNOWN_FAILURES.tsv"))
        .expect("KNOWN_FAILURES.tsv");
    text.lines()
        .skip(1)
        .filter_map(|row| row.split('\t').next())
        .map(str::to_owned)
        .collect()
}

/// Every source the parser must accept: `lib/std`, `examples/` (single
/// files, dogfood programs, and sample packages), and
/// every conformance source but the parse-phase rejects and the known
/// failures.
fn valid_sources() -> Vec<PathBuf> {
    let root = repository_root();
    let rejects = parse_reported();
    let known = known_failures();
    let mut files = Vec::new();
    hd_files(&root.join("spec/conformance"), &mut files);
    files.retain(|path| {
        let relative = path
            .strip_prefix(root.join("spec/conformance"))
            .expect("conformance path")
            .to_string_lossy()
            .replace('\\', "/");
        let listed = known
            .iter()
            .any(|k| relative == *k || relative.starts_with(&format!("{k}/")));
        !rejects.contains(&relative) && !SPEC_CONFLICTS.contains(&relative.as_str()) && !listed
    });
    for directory in ["lib/std", "examples"] {
        hd_files(&root.join(directory), &mut files);
    }
    files.sort_stable();
    files
}

#[test]
fn every_source_lexes_without_panic_and_round_trips() {
    let files = corpus();
    assert!(files.len() > 2_000, "corpus unexpectedly small");
    for path in files {
        let source =
            fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        let lexed = lex(&source);
        let text = std::str::from_utf8(&source)
            .unwrap_or_else(|error| panic!("UTF-8 {}: {error}", path.display()));
        assert_eq!(
            lexed.tokens.reconstruct(text).as_bytes(),
            source,
            "{}",
            path.display()
        );
    }
}

#[test]
fn skim_body_ranges_match_materialized_layout_reference() {
    for path in corpus() {
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read UTF-8 {}: {error}", path.display()));
        let tokens = lex(source.as_bytes()).tokens;
        assert_eq!(
            skim(source.as_bytes()).bodies,
            skeleton_from_layout(&source, &tokens),
            "{}",
            path.display()
        );
    }
}

#[test]
fn valid_sources_parse_clean_and_round_trip() {
    let mut failures = Vec::new();
    let files = valid_sources();
    assert!(files.len() > 2_500, "valid corpus unexpectedly small");
    for path in files {
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read UTF-8 {}: {error}", path.display()));
        let parsed = parse(source.as_bytes());
        assert_eq!(
            parsed.tree.reconstruct(&parsed.tokens, &source),
            source,
            "{}",
            path.display()
        );
        if let Some(diagnostic) = parsed.diagnostics.first() {
            let line = parsed.tokens.line_of(diagnostic.primary.lo) + 1;
            failures.push(format!(
                "{}:{line}: {}",
                path.display(),
                diagnostic.code.as_str()
            ));
        } else if parsed
            .tree
            .root()
            .descendants()
            .any(|node| node.kind() == SyntaxKind::Error)
        {
            failures.push(format!(
                "{}: error node without a diagnostic",
                path.display()
            ));
        }
    }
    assert!(failures.is_empty(), "{}\n", failures.join("\n"));
}

/// The cases of one topic of a crate's stage tests, in name order.
pub(super) fn stage_cases(krate: &str, topic: &str) -> Vec<PathBuf> {
    let dir = repository_root()
        .join("crates")
        .join(krate)
        .join("tests/cases")
        .join(topic);
    let mut files = Vec::new();
    // cost: one read of one topic's folder.
    hd_files(&dir, &mut files);
    files.sort_stable();
    assert!(!files.is_empty(), "no stage cases in {}", dir.display());
    files
}

/// The text of one stage case of a crate, by its path below `tests/cases`.
pub(super) fn stage_case(krate: &str, case: &str) -> String {
    let path = repository_root()
        .join("crates")
        .join(krate)
        .join("tests/cases")
        .join(case);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

/// The snippets of a case that holds one per block: its blank-line-separated
/// blocks. A block that ends in a comment line belongs to the code after it,
/// so the case's header and a comment set apart by a blank line stay with
/// their snippet.
pub(super) fn blocks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for block in text.split("\n\n").filter(|block| !block.trim().is_empty()) {
        match out.last_mut() {
            Some(last) if open => {
                last.push('\n');
                last.push_str(block);
            }
            _ => out.push(block.to_owned()),
        }
        let last = out.last_mut().expect("a block was pushed");
        if !last.ends_with('\n') {
            last.push('\n');
        }
        let end = block.trim_end().lines().next_back().unwrap_or_default();
        open = end.trim_start().starts_with('#') || end.trim_start().starts_with("///");
    }
    out
}

/// The snippets of a case that titles each one: a snippet runs from a
/// column-0 comment that follows a blank line to the next such comment. The
/// case's header ends in the first snippet's title.
pub(super) fn titled(text: &str) -> Vec<&str> {
    let mut starts = vec![0];
    starts.extend(text.match_indices("\n\n#").map(|(at, _)| at + 2));
    starts.push(text.len());
    starts
        .windows(2)
        .map(|pair| &text[pair[0]..pair[1]])
        .collect()
}

/// The stage cases hold the programs the parser tests once held as Rust
/// strings, with their recovered errors and their layouts as written. The
/// tree of each one gives back its source, and one that parses clean has
/// no error node.
#[test]
fn stage_cases_round_trip() {
    let mut files = Vec::new();
    // cost: one walk of this crate's cases, each read and parsed once.
    hd_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases"),
        &mut files,
    );
    assert!(!files.is_empty(), "no stage cases");
    for path in files {
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read UTF-8 {}: {error}", path.display()));
        let parsed = parse(source.as_bytes());
        assert_eq!(
            parsed.tree.reconstruct(&parsed.tokens, &source),
            source,
            "{}",
            path.display()
        );
        let mut nodes = parsed.tree.root().descendants();
        assert!(
            !parsed.is_ok() || nodes.all(|node| node.kind() != SyntaxKind::Error),
            "{}: error node without a diagnostic",
            path.display()
        );
    }
}

/// `grammar.recovery.statement`: each titled snippet of the case, parsed
/// alone, has exactly one diagnostic, and the snippets together have no more.
#[test]
fn an_error_reports_once_without_its_fallout() {
    let source = stage_case(
        "hd_syntax",
        "recovery/an-error-reports-once-without-its-fallout.hd",
    );
    let snippets = titled(&source);
    for snippet in &snippets {
        let parsed = parse(snippet.as_bytes());
        assert_eq!(
            parsed.diagnostics.len(),
            1,
            "{snippet}: {:?}",
            parsed.diagnostics
        );
    }
    assert_eq!(
        parse(source.as_bytes()).diagnostics.len(),
        snippets.len(),
        "the snippets together"
    );
}

/// Each form of the two rejected-form cases is rejected alone, and a copy
/// assignment is a `syntax-error` that builds no assignment statement.
#[test]
fn each_rejected_form_is_rejected_alone() {
    let impls = stage_case(
        "hd_syntax",
        "recovery/impl-type-outside-a-function-annotation.hd",
    );
    for snippet in blocks(&impls) {
        assert!(!parse(snippet.as_bytes()).is_ok(), "{snippet}");
    }
    let copies = stage_case(
        "hd_syntax",
        "recovery/copy-assignment-is-not-a-statement.hd",
    );
    for snippet in blocks(&copies) {
        let parsed = parse(snippet.as_bytes());
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|d| d.code == Code::SyntaxError),
            "{snippet}: {:?}",
            parsed.diagnostics
        );
        let mut nodes = parsed.tree.root().descendants();
        assert!(
            nodes.all(|node| node.kind() != SyntaxKind::AssignmentStmt),
            "{snippet}"
        );
    }
}

/// The declaration skeleton of the full tree: each top-level declaration's
/// kind, header start, and body start.
fn tree_skeleton(source: &str) -> Vec<(HeaderKind, u32, u32)> {
    let parsed = parse(source.as_bytes());
    let mut out = Vec::new();
    for item in parsed.tree.root().children() {
        let kind = match item.kind() {
            SyntaxKind::FnDecl => HeaderKind::Function,
            SyntaxKind::StructDecl => HeaderKind::Struct,
            SyntaxKind::EnumDecl => HeaderKind::Enum,
            SyntaxKind::TraitDecl => HeaderKind::Trait,
            SyntaxKind::ImplDecl => HeaderKind::Impl,
            SyntaxKind::TestsBlock => HeaderKind::Tests,
            _ => continue,
        };
        let Some(body) = item.child(SyntaxKind::Block) else {
            continue;
        };
        let first = body.first_token();
        if first.get().is_none() {
            continue;
        }
        let header = item
            .children()
            .find(|child| child.kind() != SyntaxKind::Decorator)
            .map_or(item.first_token(), |_| {
                item.direct_tokens()
                    .find(|&token| !matches!(parsed.tokens.kind(token), hd_syntax::TokenKind::At))
                    .unwrap_or(item.first_token())
            });
        let line = parsed.tokens.line_of(parsed.tokens.span(header).0);
        let header_start = parsed.tokens.line_start[line];
        let body_start = parsed.tokens.span(first).0;
        let body_line = parsed.tokens.line_of(body_start);
        let body_start = if parsed.tokens.is_line_first(first) {
            parsed.tokens.line_start[body_line]
        } else {
            body_start
        };
        out.push((kind, header_start, body_start));
    }
    out
}

#[test]
fn skim_and_full_parse_agree_on_skeletons() {
    let mut failures = Vec::new();
    let mut files = Vec::new();
    let root = repository_root();
    hd_files(&root.join("lib/std"), &mut files);
    hd_files(&root.join("examples/dogfood"), &mut files);
    files.push(root.join("examples/core.hd"));
    files.push(root.join("examples/suspension.hd"));
    for path in files {
        let source = fs::read_to_string(&path).expect("read");
        let skimmed: Vec<(HeaderKind, u32, u32)> = skim(source.as_bytes())
            .bodies
            .iter()
            .filter(|body| {
                body.header_indent == 0
                    && matches!(
                        body.kind,
                        HeaderKind::Function
                            | HeaderKind::Struct
                            | HeaderKind::Enum
                            | HeaderKind::Trait
                            | HeaderKind::Impl
                            | HeaderKind::Tests
                    )
            })
            .map(|body| (body.kind, body.header_start, body.body_start))
            .collect();
        let full = tree_skeleton(&source);
        if skimmed != full {
            failures.push(format!(
                "{}: skim {} items, full {} items; first difference {:?}",
                path.display(),
                skimmed.len(),
                full.len(),
                skimmed.iter().zip(&full).find(|(a, b)| a != b)
            ));
        }
    }
    assert!(failures.is_empty(), "{}\n", failures.join("\n"));
}

/// The parse-phase cases of `spec/conformance/cases.tsv` through the parser
/// alone. A case listed in the root `KNOWN_FAILURES.tsv` (columns `path`,
/// `issue`, `engine`, `reason`) may fail, and must fail: a listed parse case
/// that passes is an error, so the list stays exact. Parsing does not depend on the
/// engine, so a row for any engine counts. Rows for other phases belong to
/// the driver tier (`hd_driver/tests/conformance.rs`).
#[test]
fn parse_phase_conformance() {
    let root = repository_root();
    let known_text =
        fs::read_to_string(root.join("KNOWN_FAILURES.tsv")).expect("KNOWN_FAILURES.tsv");
    let mut lines = known_text.lines();
    assert_eq!(
        lines.next(),
        Some("path\tissue\tengine\treason"),
        "KNOWN_FAILURES.tsv header"
    );
    let known: BTreeSet<&str> = lines
        .filter(|row| !row.is_empty())
        .map(|row| {
            let columns: Vec<&str> = row.split('\t').collect();
            assert_eq!(columns.len(), 4, "bad KNOWN_FAILURES.tsv row: {row}");
            columns[0]
        })
        .collect();
    let cases = fs::read_to_string(root.join("spec/conformance/cases.tsv")).expect("cases.tsv");
    let mut failures = Vec::new();
    for row in cases.lines().skip(1) {
        let columns: Vec<&str> = row.split('\t').collect();
        if columns.len() < 3 || columns[1] != "parse" {
            continue;
        }
        let source = fs::read(root.join("spec/conformance").join(columns[0]))
            .unwrap_or_else(|error| panic!("read {}: {error}", columns[0]));
        let parsed = parse(&source);
        let actual: Vec<&str> = parsed
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        let failure = if columns[2] == "accept" {
            (!actual.is_empty()).then(|| format!("expected accept, got {actual:?}"))
        } else if let Some(expected) = columns[2].strip_prefix("reject:") {
            (!actual.contains(&expected)).then(|| format!("expected {expected}, got {actual:?}"))
        } else {
            None
        };
        match (failure, known.contains(columns[0])) {
            (Some(why), false) => failures.push(format!("{} {why}", columns[0])),
            (None, true) => failures.push(format!(
                "{} passes now: remove its row from KNOWN_FAILURES.tsv",
                columns[0]
            )),
            _ => {}
        }
    }
    assert!(failures.is_empty(), "{}\n", failures.join("\n"));
}
