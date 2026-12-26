//! The example facts behind `hd doc`'s data files (#3318): each example
//! is checked as the doc test it is (`module.test.doc.block`), with the
//! driver's annotate query over the doc tests' modules, and what each
//! identifier names is moved back to the example's own lines. Only the
//! checker's answers are kept: a token the query leaves out, or one on a
//! line the doc test made up (`it(NAME):`), has no fact.

use hd_base::HashMap;
use hd_driver::Goal;
use hd_driver::ide::{Annotated, Ask, Kind, Query, TokenFact};
use hd_project::{MemorySources, SourceSet as _};
use hd_stages::examples::{DocTest, Wants};

use crate::doc_stage::{Examples, Fact, Spot};

/// The test path every annotated doc test sits under.
const PREFIX: &str = "tests/$doc";

/// One doc test, checked as the module at `path`.
struct Checked<'a> {
    path: String,
    test: &'a DocTest,
}

/// The facts of the package's examples: its doc tests, compile-fail ones
/// aside, checked over the package with the annotate query.
pub(crate) fn package(program: &crate::disk::Program) -> Examples {
    let store = crate::disk_store();
    let flags = hd_driver::source_flags(&program.package, &program.sources, &store);
    let Ok(docs) = crate::test_cmd::doc_tests(&program.sources, &flags, None, Wants::Inputs) else {
        return Examples::default();
    };
    let docs: Vec<_> = docs
        .into_iter()
        .filter(|d| d.test.compile_fail.is_none())
        .collect();
    if docs.is_empty() {
        return Examples::default();
    }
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
        .map(|d| Checked {
            path: d.path.clone(),
            test: &d.test,
        })
        .collect();
    gather(&checked, out.annotations.unwrap_or_default())
}

/// The facts of std's examples: every doc test of std's documentation,
/// with std's includes expanded from its manifest
/// (`cli.doc.include.std`), checked as the tests of one package that
/// holds nothing else.
pub(crate) fn standard(std: &'static hd_driver::StandardLibrary) -> Examples {
    // std's includes are read as `##` lines before looking for fences: a
    // module may hold its examples only in an included file.
    let files: Vec<_> = (std.list().into_iter())
        .filter(|entry| entry.path != hd_driver::ENTRY_PATH)
        .filter_map(|entry| Some((entry.path.clone(), std.text(&entry.path)?)))
        .filter(|(_, text)| text.contains("```") || text.contains("@include("))
        .collect();
    let read = crate::stdlib::documentation(Wants::Inputs, &files);
    let mut sources = MemorySources::default();
    sources.insert("src/lib.hd", "");
    let mut checked = Vec::new();
    for test in read.iter().flatten().flat_map(|found| &found.tests) {
        if test.compile_fail.is_none() {
            let path = format!("{PREFIX}{}.hd", checked.len());
            sources.insert(&path, &test.program);
            checked.push(Checked { path, test });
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
        let block = Block::of(c.test);
        let facts = out.entry(c.test.code.clone()).or_default();
        if facts.repl.is_none() {
            facts.repl = c.test.repl_input.clone().zip(a.test_requirements);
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
    /// Each program line's start, in bytes.
    starts: Vec<usize>,
}

impl<'a> Block<'a> {
    fn of(test: &'a DocTest) -> Self {
        let mut starts = vec![0];
        starts.extend(test.program.match_indices('\n').map(|(i, _)| i + 1));
        Self {
            test,
            lines: test.code.split('\n').collect(),
            starts,
        }
    }

    /// A program span on the example's line, when the example writes the
    /// same text there.
    fn spot(&self, (lo, hi): (u32, u32)) -> Option<Spot> {
        let (lo, hi) = (lo as usize, hi as usize);
        let line = self.starts.partition_point(|&s| s <= lo).checked_sub(1)?;
        let col = lo - self.starts[line];
        let source = self.test.lines.get(line)?;
        let at = source.at;
        let shift = i64::from(source.shift);
        let start = usize::try_from(i64::try_from(col).ok()? - shift).ok()?;
        let end = start + (hi - lo);
        let text = self.lines.get(at)?.get(start..end)?;
        if text != self.test.program.get(lo..hi)? {
            return None;
        }
        Some(Spot {
            line: at,
            lo: start,
            hi: end,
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
