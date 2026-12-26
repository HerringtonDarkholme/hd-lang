//! What the names of `hd doc`'s examples mean, for its data files (#3318): each
//! example is checked as the doc test it is (`module.test.doc.block`), and the
//! documentation's stage moves the checker's answers back to the example's own
//! lines (`selfhost/src/doc/example_facts.hd`).

use hd_base::HashMap;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_project::{MemorySources, SourceSet as _};
use hd_stages::examples::{DocTest, Wants};

use crate::doc_stage::{Checked, Examples};

/// The test path every annotated doc test sits under.
const PREFIX: &str = "tests/$doc";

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
    let ran = analyze(&host, &program.package, program.packages(), &[], annotate());
    examples(ran, docs.into_iter().map(|d| (d.path, d.test)))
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
    let found = crate::stdlib::documentation(Wants::Inputs, &files);
    let mut sources = MemorySources::default();
    sources.insert("src/lib.hd", "");
    let mut read = Vec::new();
    for test in found.iter().flatten().flat_map(|found| &found.tests) {
        if test.compile_fail.is_none() {
            let path = format!("{PREFIX}{}.hd", read.len());
            sources.insert(&path, &test.program);
            read.push((path, test.clone()));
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
    let ran = analyze(
        &host,
        "stddoc",
        hd_driver::Packages::default(),
        &[],
        annotate(),
    );
    examples(ran, read)
}

/// The doc tests of `read`, each with its path, and what `ran` says of them.
fn examples(ran: Answered, read: impl IntoIterator<Item = (String, DocTest)>) -> Examples {
    // cost: one pass over the run's files, which name each test's module.
    let modules: HashMap<&str, &str> = ran.modules().collect();
    let tests = (read.into_iter())
        .filter_map(|(path, test)| {
            let module = (*modules.get(path.as_str())?).to_owned();
            Some(Checked { module, test })
        })
        .collect();
    Examples {
        tests,
        facts: ran.answer,
    }
}

fn annotate() -> Query {
    Query {
        file: PREFIX.to_owned(),
        offset: 0,
        ask: Ask::Annotate,
    }
}
