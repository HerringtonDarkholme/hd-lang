//! What documentation needs of the compiler: `hd doc`, and the check of the
//! links in it by `hd lint`. The program `hd` reads the command line, renders
//! and writes the pages (`selfhost/src/command/doc.hd`,
//! `selfhost/src/command/material.hd`); this side checks the package, or std,
//! and gives what the check said (`crate::asked` has the jobs).
//!
//! cost: a job's check, and a copy of the package's sources and of the units'
//! interfaces.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_diag::Code;
use hd_driver::diagnostics::{self, Diag};
use hd_driver::ide::{Ask, Query, analyze};
use hd_driver::{Goal, Host, Output, Packages};
use hd_iface::Named;
use hd_project::{MemorySources, SourceSet as _, module_below};

use crate::linter::{Linter, Policy};
use crate::{Wall, asked, disk, executor, report, stdlib};

/// The files beside the pages, by path below the output directory. The
/// same bundle and fonts work over file: and HTTP.
const ASSETS: &[(&str, &[u8])] = &[
    (
        "style.css",
        concat!(
            include_str!("../doc-ui/static/theme.css"),
            include_str!("../doc-ui/style.css")
        )
        .as_bytes(),
    ),
    ("assets/doc.js", include_bytes!("../doc-ui/assets/doc.js")),
    (
        "fonts/dm-mono-OFL.txt",
        include_bytes!("../doc-ui/static/fonts/dm-mono-OFL.txt"),
    ),
    (
        "fonts/dm-mono-latin.woff2",
        include_bytes!("../doc-ui/static/fonts/dm-mono-latin.woff2"),
    ),
    (
        "fonts/fonts.css",
        include_bytes!("../doc-ui/static/fonts/fonts.css"),
    ),
    (
        "fonts/inter-OFL.txt",
        include_bytes!("../doc-ui/static/fonts/inter-OFL.txt"),
    ),
    (
        "fonts/inter-latin.woff2",
        include_bytes!("../doc-ui/static/fonts/inter-latin.woff2"),
    ),
];

macro_rules! templates {
    ($($name:literal)*) => {
        [$(($name, include_str!(concat!("../doc-ui/templates/", $name, ".html")))),*]
    };
}

/// The fragments of the HTML pages, by name.
const TEMPLATES: [(&str, &str); 30] = templates!(
    "allcode" "arrow" "block" "declaration" "detail" "directory" "enum" "example" "fn" "folder"
    "github" "group" "heading" "intro" "item" "kinds" "member" "methods" "module" "nav" "outline"
    "page" "reading" "repository" "separator" "split" "struct" "symbol" "trait" "type"
);

/// The files that this `hd` holds for the pages: the templates and [`ASSETS`].
pub(crate) fn page_files() -> Vec<u8> {
    let mut out = Writer::default();
    out.len_of(&TEMPLATES);
    for (name, text) in TEMPLATES {
        out.str(name);
        out.str(text);
    }
    out.len_of(ASSETS);
    for (path, bytes) in ASSETS {
        out.str(path);
        out.blob(bytes);
    }
    out.bytes
}

/// Where std is, which hd reads itself.
pub(crate) fn std() -> Result<Vec<u8>, String> {
    let place = stdlib::place()?;
    let mut out = Writer::default();
    out.str(&place.root.to_string_lossy());
    out.str(&place.manifest.to_string_lossy());
    out.str(place.remedy);
    out.hash(hd_driver::NATIVE_STD_HASH);
    Ok(out.bytes)
}

/// The package that the command documents, for the check of its examples;
/// none for std.
static CHECKED: Mutex<Option<disk::Program>> = Mutex::new(None);

/// Checks the package in `directory`, or std, as `hd check` does: its reports,
/// and if none is an error what the pages need ([`material`]).
pub(crate) fn checked(directory: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut program = directory.map(disk::load_package).transpose()?;
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let mut out = Writer::default();
    let (diags, output) = if let Some(program) = &mut program {
        // No test is documented, and no task.
        program.only_program("");
        check_package(program, &store)
    } else {
        let std = stdlib::library()?;
        let output = check(std, std, "std", Packages::default(), &store);
        (report::from_output(&output, None), Some(output))
    };
    let failed = diags.iter().any(Diag::is_error);
    out.bytes.extend(diagnostics::encode(&diags));
    let output = output.filter(|_| !failed);
    out.u8(u8::from(output.is_some()));
    if let Some(output) = &output {
        material(program.as_ref(), output, &mut out);
    }
    *CHECKED.lock().unwrap_or_else(PoisonError::into_inner) = program;
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    Ok(out.bytes)
}

type Store = hd_cache::DeferredStore<crate::work::Store>;

fn check_package(program: &disk::Program, store: &Store) -> (Vec<Diag>, Option<Output>) {
    let mut diags = program.problems.clone();
    if diags.iter().any(Diag::is_error) {
        return (diags, None);
    }
    let packages = program.packages();
    let sources = &program.sources;
    let output = check(program.std, sources, &program.package, packages, store);
    let mut found = report::from_output(&output, program.as_written.as_deref());
    found.extend(crate::caps::required(program, &output));
    report::relocate(&mut found, |f| sources.display(f));
    diags.extend(found);
    (diags, Some(output))
}

/// A check that also gives each module's scope, which links resolve in.
fn check(
    std: &hd_driver::StandardLibrary,
    sources: &dyn hd_project::SourceSet,
    name: &str,
    packages: Packages<'_>,
    store: &Store,
) -> Output {
    let clock = Wall(Instant::now());
    let host = Host {
        std,
        sources,
        render_tir: &[],
        clock: &clock,
        store,
        executor: executor(),
    };
    let packages = Packages {
        doc_scopes: true,
        ..packages
    };
    hd_driver::build_packages(&host, name, &packages, &Goal::Analyze)
}

/// What a check gives the pages of `program`, or of std: the packages, the
/// executables' modules, the published modules, the scopes and the units'
/// interfaces.
fn material(program: Option<&disk::Program>, output: &Output, out: &mut Writer) {
    let deps: Vec<_> = program.map_or_else(Vec::new, |program| {
        (program.requires.iter())
            .filter_map(|(key, at)| {
                let at = usize::from(*at);
                let version = (program.host_packages.get(at))
                    .and_then(|h| h.versioned_source.as_deref()?.rsplit_once('@'))
                    .map(|(_, version)| version);
                Some((key, program.deps.get(at.checked_sub(1)?)?, version))
            })
            .collect()
    });
    let count = usize::from(program.is_some()) + deps.len();
    out.u32(u32::try_from(count).unwrap_or(u32::MAX));
    if let Some(program) = program {
        package(("", &program.package, None), &program.sources, true, out);
    }
    for (key, dep, version) in deps {
        package((key, &dep.name, version), &dep.sources, false, out);
    }
    let texts = |list: &[String], out: &mut Writer| {
        out.len_of(list);
        for text in list {
            out.str(text);
        }
    };
    texts(&program.map_or_else(Vec::new, disk::Program::entries), out);
    texts(&output.doc_pages, out);
    out.len_of(&output.scopes);
    for (module, names) in &output.scopes {
        out.str(module);
        out.len_of(names);
        for (name, named) in names {
            out.str(name);
            let (module, item) = match named {
                Named::Item { module, name } => (module, Some(name)),
                Named::Module(path) => (path, None),
            };
            out.str(module);
            maybe(item.map(String::as_str), out);
        }
    }
    out.len_of(&output.ifaces);
    for (unit, blob) in &output.ifaces {
        out.str(unit);
        out.blob(blob);
    }
}

fn maybe(text: Option<&str>, out: &mut Writer) {
    out.u8(u8::from(text.is_some()));
    if let Some(text) = text {
        out.str(text);
    }
}

/// One package: the key and the version of the requirement that it is for,
/// and the files below its source root, with the texts of those that the
/// check read. hd reads the others.
fn package(
    (key, name, version): (&str, &str, Option<&str>),
    sources: &disk::DiskSources,
    texts: bool,
    out: &mut Writer,
) {
    out.str(key);
    out.str(name);
    maybe(version, out);
    out.str(&sources.directory().to_string_lossy());
    let mut files = sources.list();
    files.retain(|file| file.path.starts_with("src/"));
    out.len_of(&files);
    for file in files {
        out.str(&file.path);
        out.str(&sources.display(&file.path));
        let text = texts.then(|| sources.text(&file.path)).flatten();
        maybe(text.as_deref(), out);
    }
}

/// What the names of the examples mean: `texts`, their programs by path, are
/// checked with what [`checked`] checked, and the front stage says what each
/// name in them refers to. It gives the module of each program, and that
/// answer (`selfhost/src/ide/wire.hd`).
pub(crate) fn examples(texts: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    // This run reads what that one compiled.
    crate::join_publishing();
    let mut program = CHECKED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut alone = MemorySources::default();
    let std;
    let (sources, name, packages): (&dyn hd_project::SourceSet, _, _) =
        if let Some(program) = &mut *program {
            for (path, text) in texts {
                program.sources.add_synthetic(path, text);
            }
            std = program.std;
            (&program.sources, &*program.package, program.packages())
        } else {
            // std's are the tests of a package that holds nothing else.
            alone.insert("src/lib.hd", "");
            for (path, text) in texts {
                alone.insert(path, text);
            }
            std = stdlib::library()?;
            (&alone, "stddoc", Packages::default())
        };
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let clock = Wall(Instant::now());
    let host = Host {
        std,
        sources,
        render_tir: &[],
        store: &store,
        clock: &clock,
        executor: executor(),
    };
    let query = Query {
        file: "tests/$doc".to_owned(),
        offset: 0,
        ask: Ask::Annotate,
    };
    let ran = analyze(&host, name, packages, &[], query);
    crate::publish_last(store);
    let modules: hd_base::HashMap<&str, &str> = ran.modules().collect();
    let mut out = Writer::default();
    for (path, _) in texts {
        maybe(modules.get(path).copied(), &mut out);
    }
    out.blob(&ran.answer);
    Ok(out.bytes)
}

/// Documentation-link findings for `hd lint`. hd owns link resolution
/// (`selfhost/src/doc/links.hd`): it gets what a check of `program` said, and
/// gives the broken links, or why it has none. The linter owns their
/// diagnostic message and selected level.
pub(crate) fn lint_broken_links(
    program: &disk::Program,
    out: &Output,
    (linter, policy): (&Linter, &Policy),
    reached: Option<&[bool]>,
) -> Vec<Diag> {
    let mut question = Writer::default();
    material(Some(program), out, &mut question);
    let failed = |why: &str| vec![Diag::error(None, why)];
    let answer = match asked::ask(question.bytes) {
        Ok(answer) => answer,
        Err(why) => return failed(&why),
    };
    let mut r = Reader::new(&answer);
    let Some(errors) = diagnostics::decode(r.blob()) else {
        return failed("a malformed answer about the documentation's links");
    };
    if !errors.is_empty() {
        return errors;
    }
    let mut links = Vec::new();
    let mut sources = Vec::new();
    for _ in 0..r.count() {
        let (module, name, private) = (r.str(), r.str(), r.u8() == 1);
        let Some(source) = broken_link_source(program, module) else {
            continue;
        };
        if reached.is_some_and(|selected| {
            out.files
                .iter()
                .position(|file| file == &source)
                .is_none_or(|file| !selected.get(file).copied().unwrap_or(false))
        }) {
            continue;
        }
        links.push((name, private));
        sources.push(source);
    }
    match linter.links(policy, &links) {
        Ok(found) => (found.into_iter().zip(sources))
            .filter_map(|(found, source)| {
                let (severity, message) = found?;
                let diag = Diag::new(Some(Code::BrokenDocLink), severity, &message);
                Some(diag.at(&program.sources.display(&source), None))
            })
            .collect(),
        Err(why) => failed(&why),
    }
}

/// The root-package source whose documentation owns a broken link in the
/// module `module`.
fn broken_link_source(program: &disk::Program, module: &str) -> Option<String> {
    let root = hd_project::package_ident(&program.package);
    let module = module
        .strip_prefix(&root)
        .map(|m| m.trim_start_matches('.'));
    program.sources.list().into_iter().find_map(|e| {
        let path = &e.path;
        (path.starts_with("src/") && Some(module_below(path).as_str()) == module)
            .then(|| path.clone())
    })
}
