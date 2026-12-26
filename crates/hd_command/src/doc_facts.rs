//! What the names of `hd doc`'s examples mean, for its data files (#3318): each
//! example is checked as the doc test it is (`module.test.doc.block`), and the
//! documentation's stage moves the checker's answers back to the example's own
//! lines (`selfhost/src/doc/examples.hd`).

use hd_base::HashMap;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_project::{DocTest, MemorySources, SourceSet as _};

use crate::doc_stage::{Checked, Examples};

/// The test path every annotated doc test sits under.
const PREFIX: &str = "tests/$doc";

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
    let mut expanded = Vec::new();
    let mut place = HashMap::<String, usize>::default();
    for d in &docs {
        if place.contains_key(&d.file) {
            continue;
        }
        let Some(bytes) = program.sources.read(&d.file) else {
            continue;
        };
        if let Ok(text) = program
            .sources
            .doc_text(&d.file, &String::from_utf8_lossy(&bytes))
        {
            place.insert(d.file.clone(), expanded.len());
            expanded.push(text.text.clone());
        }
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
    let read = docs.into_iter().filter_map(|d| {
        let source = *place.get(&d.file)?;
        Some((d.path, d.test, source))
    });
    examples(ran, expanded, read)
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
    let mut sources = MemorySources::default();
    sources.insert("src/lib.hd", "");
    let mut texts = Vec::new();
    let mut read = Vec::new();
    for (text, tests) in expanded {
        for test in tests.into_iter().filter(|t| t.compile_fail.is_none()) {
            let path = format!("{PREFIX}{}.hd", read.len());
            sources.insert(&path, &test.program);
            read.push((path, test, texts.len()));
        }
        texts.push(text);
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
    examples(ran, texts, read)
}

/// The doc tests of `read`, each its path, itself and its text's place in
/// `sources`, with what `ran` says of them.
fn examples(
    ran: Answered,
    sources: Vec<String>,
    read: impl IntoIterator<Item = (String, DocTest, usize)>,
) -> Examples {
    // cost: one pass over the run's files, which name each test's module.
    let modules: HashMap<&str, &str> = ran.modules().collect();
    let tests = (read.into_iter())
        .filter_map(|(path, test, source)| {
            let module = (*modules.get(path.as_str())?).to_owned();
            Some(Checked {
                module,
                test,
                source,
            })
        })
        .collect();
    Examples {
        tests,
        sources,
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
