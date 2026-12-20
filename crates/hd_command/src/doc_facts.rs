//! The example facts behind `hd doc`'s data files (#3318): each example
//! is checked as the doc test it is (`module.test.doc.block`), with the
//! driver's annotate query over the doc tests' modules, and what each
//! identifier names is moved back to the example's own lines. Only the
//! checker's answers are kept: a token the query leaves out, or one on a
//! line the doc test made up (`it(NAME):`), has no fact.

use hd_base::HashMap;
use hd_doc::{Examples, Fact, Spot};
use hd_driver::Goal;
use hd_driver::ide::{Annotated, Ask, Kind, Query, TokenFact};
use hd_project::{DocTest, MemorySources, SourceSet as _};

/// The test path every annotated doc test sits under.
const PREFIX: &str = "tests/$doc";

/// One doc test and the expanded source lines it was read from.
struct Checked<'a> {
    path: String,
    test: &'a DocTest,
    source: &'a [&'a str],
}

/// The facts of the package's examples: its doc tests, compile-fail ones
/// aside, checked over the package with the annotate query.
pub(crate) fn package(program: &crate::disk::Program) -> Examples {
    let store = crate::disk_store();
    let flags = hd_driver::source_flags(&program.package, &program.sources, &store);
    let Ok(docs) = crate::test_cmd::doc_tests(&program.sources, &flags, None) else {
        return Examples::default();
    };
    let docs: Vec<_> = docs
        .into_iter()
        .filter(|d| d.test.compile_fail.is_none())
        .collect();
    if docs.is_empty() {
        return Examples::default();
    }
    let mut texts = HashMap::<String, String>::default();
    for d in &docs {
        if texts.contains_key(&d.file) {
            continue;
        }
        let Some(bytes) = program.sources.read(&d.file) else {
            continue;
        };
        if let Ok(expanded) = program
            .sources
            .doc_text(&d.file, &String::from_utf8_lossy(&bytes))
        {
            texts.insert(d.file.clone(), expanded.text.clone());
        }
    }
    let lines: HashMap<&str, Vec<&str>> = texts
        .iter()
        .map(|(f, t)| (f.as_str(), t.split('\n').collect()))
        .collect();
    let mut sources = program.sources.clone();
    for d in &docs {
        sources.add_synthetic(&d.path, &d.test.program);
    }
    let clock = crate::Wall(std::time::Instant::now());
    let host = hd_driver::Host {
        std: program.std,
        render_tir: &[],
        sources: &sources,
        store: &store,
        clock: &clock,
        executor: crate::executor(),
    };
    let mut packages = program.packages();
    packages.check_output = hd_driver::CheckOutput::Diagnostics;
    packages.query = Some(annotate());
    let out = hd_driver::build_packages(&host, &program.package, &packages, &Goal::CheckTests);
    let checked: Vec<Checked<'_>> = docs
        .iter()
        .filter_map(|d| {
            Some(Checked {
                path: d.path.clone(),
                test: &d.test,
                source: lines.get(d.file.as_str())?,
            })
        })
        .collect();
    gather(&checked, out.annotations.unwrap_or_default())
}

/// The facts of std's examples: every doc test of std's documentation,
/// with std's includes expanded from its manifest
/// (`cli.doc.include.std`), checked as the tests of one package that
/// holds nothing else.
pub(crate) fn standard(std: &'static hd_driver::StandardLibrary) -> Examples {
    let mut expanded = Vec::new();
    for entry in std.list() {
        let path = entry.path;
        if path == hd_driver::ENTRY_PATH {
            continue;
        }
        let Some(text) = std.text(&path) else {
            continue;
        };
        // std's includes, expanded as `##` lines before looking for
        // fences: a module may hold its examples only in an included file.
        let doc = if text.contains("@include(") {
            crate::stdlib::source_documentation(&path, &text).unwrap_or_else(|| text.to_string())
        } else {
            text.to_string()
        };
        if !doc.contains("```") {
            continue;
        }
        let tests = hd_project::doc_tests(&format!("src/{path}"), &doc);
        expanded.push((doc, tests));
    }
    let lines: Vec<Vec<&str>> = expanded
        .iter()
        .map(|(text, _)| text.split('\n').collect())
        .collect();
    let mut sources = MemorySources::default();
    sources.insert("src/lib.hd", "");
    let mut checked = Vec::new();
    for ((_, tests), source) in expanded.iter().zip(&lines) {
        for test in tests.iter().filter(|t| t.compile_fail.is_none()) {
            let path = format!("{PREFIX}{}.hd", checked.len());
            sources.insert(&path, &test.program);
            checked.push(Checked { path, test, source });
        }
    }
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let clock = crate::Wall(std::time::Instant::now());
    let host = hd_driver::Host {
        std,
        render_tir: &[],
        sources: &sources,
        store: &store,
        clock: &clock,
        executor: crate::executor(),
    };
    let packages = hd_driver::Packages {
        check_output: hd_driver::CheckOutput::Diagnostics,
        query: Some(annotate()),
        ..Default::default()
    };
    let out = hd_driver::build_packages(&host, "stddoc", &packages, &Goal::CheckTests);
    gather(&checked, out.annotations.unwrap_or_default())
}

fn annotate() -> Query {
    Query {
        file: PREFIX.to_owned(),
        offset: 0,
        ask: Ask::Annotate,
    }
}

/// Moves each annotated doc test's facts to its example's lines.
fn gather(checked: &[Checked<'_>], annotated: Vec<Annotated>) -> Examples {
    let by_path: HashMap<&str, &Checked<'_>> =
        checked.iter().map(|c| (c.path.as_str(), c)).collect();
    let mut out = Examples::default();
    for a in annotated {
        let Some(c) = by_path.get(a.file.as_str()) else {
            continue;
        };
        let Some(block) = Block::of(c) else {
            continue;
        };
        let facts = out.blocks.entry(block.code()).or_default();
        if facts.repl.is_none() {
            facts.repl = a.test_requirements.map(|caps| (c.test.repl_input(), caps));
        }
        if !facts.tokens.is_empty() {
            continue;
        }
        facts.tokens = a
            .tokens
            .iter()
            .filter_map(|t| Some((block.spot(t.span)?, block.fact(t)?)))
            .collect();
    }
    out
}

/// A doc test's example as its documentation writes it, and where the
/// test's program came from.
struct Block<'a> {
    test: &'a DocTest,
    /// The example's lines, without their `##` prefix.
    lines: Vec<&'a str>,
    /// The 0-based expanded source line of the example's first line.
    first: usize,
    /// Each program line's start, in bytes.
    starts: Vec<usize>,
}

/// A documentation line's text: past its indentation, `##` and one space.
fn doc_line(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("##")?;
    Some(
        rest.strip_prefix(' ')
            .unwrap_or(rest)
            .trim_end_matches('\r'),
    )
}

fn is_fence(line: &str) -> bool {
    doc_line(line).is_some_and(|l| l.trim_start().starts_with("```"))
}

impl<'a> Block<'a> {
    fn of(c: &Checked<'a>) -> Option<Self> {
        let lo = *c.test.lines.iter().min()? as usize;
        let hi = *c.test.lines.iter().max()? as usize;
        // The fences around the program's lines (1-based `lo` and `hi`).
        let mut first = lo.checked_sub(1)?;
        while first > 0 && !is_fence(c.source[first - 1]) {
            first -= 1;
        }
        let mut end = hi;
        while end < c.source.len() && !is_fence(c.source[end]) {
            end += 1;
        }
        let lines = c.source[first..end]
            .iter()
            .map(|l| doc_line(l))
            .collect::<Option<Vec<_>>>()?;
        let mut starts = vec![0];
        starts.extend(c.test.program.match_indices('\n').map(|(i, _)| i + 1));
        Some(Self {
            test: c.test,
            lines,
            first,
            starts,
        })
    }

    fn code(&self) -> String {
        self.lines.join("\n")
    }

    /// A program span on the example's line, when the example writes the
    /// same text there.
    fn spot(&self, (lo, hi): (u32, u32)) -> Option<Spot> {
        let (lo, hi) = (lo as usize, hi as usize);
        let line = self.starts.partition_point(|&s| s <= lo).checked_sub(1)?;
        let col = lo - self.starts[line];
        let source = (*self.test.lines.get(line)? as usize).checked_sub(1)?;
        let at = source.checked_sub(self.first)?;
        let shift = i64::from(*self.test.shifts.get(line)?);
        let start = usize::try_from(i64::try_from(col).ok()? - shift).ok()?;
        let end = start + (hi - lo);
        let text = self.lines.get(at)?.get(start..end)?;
        if text != self.test.program.get(lo..hi)? {
            return None;
        }
        Some(Spot {
            line: u32::try_from(at).ok()?,
            lo: u32::try_from(start).ok()?,
            hi: u32::try_from(end).ok()?,
        })
    }

    fn fact(&self, t: &TokenFact) -> Option<Fact> {
        match t.kind {
            Kind::Local => Some(Fact::Local {
                binding: self.spot(t.binding?)?,
                ty: t.ty.clone(),
                borrows: t.borrows.and_then(|b| self.spot(b)),
            }),
            Kind::Item | Kind::Method | Kind::Field | Kind::Module => {
                let (module, path) = t.item.clone()?;
                Some(Fact::Item { module, path })
            }
        }
    }
}
