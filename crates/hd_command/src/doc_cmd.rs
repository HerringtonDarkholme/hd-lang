//! `hd doc [--private] [--out DIR] [--site-nav FILE] [--open] [--format json] [-p NAME]`
//! (`cli.doc.*`): checks the package as `hd check` does, and when that
//! reports no error writes its documentation pages, HTML and Markdown
//! together, with `hd_doc`. `hd doc NAME` (`cli.doc.name`) checks the
//! package the same way, then prints one item, module or standard library
//! entry to standard output and writes no file. `hd doc --std`
//! (`cli.doc.std`) checks std itself and caches the pages by version.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hd_diag::Code;
use hd_driver::{BuildProfile, Goal, Output};
use hd_project::{Role, SourceSet as _, module_below, role_of};

use crate::linter::{Linter, Policy};
use crate::report::{Diag, Reporter};
use crate::{Flag, Flags, build_goal_with, disk, fail, package_of_cwd};

struct Options {
    std: bool,
    all: bool,
    json: bool,
    private: bool,
    open: bool,
    out: Option<PathBuf>,
    /// `--site-nav FILE`: the HTML the top bar of every page starts with
    /// (`cli.doc.site-nav`), read when the options are.
    site_nav: Option<String>,
    packages: Vec<String>,
    name: Option<String>,
}

fn options(args: &[OsString]) -> Result<Options, String> {
    let mut o = Options {
        json: false,
        std: false,
        all: false,
        private: false,
        open: false,
        out: None,
        site_nav: None,
        packages: Vec::new(),
        name: None,
    };
    let mut flags = Flags::default();
    let mut i = 0;
    while i < args.len() {
        if flags.take(args, &mut i, &[Flag::Format, Flag::Package])? {
            continue;
        }
        let text = args[i].to_string_lossy();
        i += 1;
        match text.as_ref() {
            "--all" => o.all = true,
            "--std" => o.std = true,
            "--private" => o.private = true,
            "--open" => o.open = true,
            "--out" => {
                let dir = args.get(i).ok_or("`--out` needs a DIR")?;
                o.out = Some(PathBuf::from(dir));
                i += 1;
            }
            _ if text.starts_with("--out=") => {
                o.out = Some(PathBuf::from(&text["--out=".len()..]));
            }
            "--site-nav" => {
                let file = args.get(i).ok_or("`--site-nav` needs a FILE")?;
                o.site_nav = Some(site_nav(Path::new(file))?);
                i += 1;
            }
            _ if text.starts_with("--site-nav=") => {
                o.site_nav = Some(site_nav(Path::new(&text["--site-nav=".len()..]))?);
            }
            _ if text.starts_with('-') => return Err(format!("`hd doc` has no option `{text}`")),
            _ if o.name.is_some() => return Err("`hd doc` takes at most one NAME".to_owned()),
            _ => o.name = Some(text.into_owned()),
        }
    }
    (o.json, o.packages) = (flags.json, flags.packages);
    if o.std && (o.private || !o.packages.is_empty() || o.name.is_some()) {
        return Err("`hd doc --std` cannot take NAME, -p or --private".to_owned());
    }
    // The cached std pages are the plain ones (`cli.doc.site-nav.std`).
    if o.std && o.site_nav.is_some() && o.out.is_none() {
        return Err("`hd doc --std --site-nav` needs `--out DIR`".to_owned());
    }
    if o.name.is_some() && o.site_nav.is_some() {
        return Err("`hd doc NAME` writes no page, so it takes no `--site-nav`".to_owned());
    }
    if o.all && o.name.is_none() {
        return Err("`hd doc --all` needs a NAME".to_owned());
    }
    Ok(o)
}

/// The text of a `--site-nav` FILE.
fn site_nav(file: &Path) -> Result<String, String> {
    std::fs::read_to_string(file).map_err(|e| format!("--site-nav {}: {e}", file.display()))
}

/// The package `hd doc` documents (`cli.doc.local.package`): the one member
/// `-p NAME` selects in a workspace (`cli.doc.local.workspace`), else the
/// package of the working directory.
fn package_root(packages: &[String]) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    if !packages.is_empty() {
        return match disk::select_members(&cwd, packages)?.as_slice() {
            [(root, _)] => Ok(root.clone()),
            _ => Err(
                "`hd doc` documents one workspace member; select it with one `-p NAME`".to_owned(),
            ),
        };
    }
    if disk::workspace_root(&cwd).is_some() {
        return Err("this is a workspace; select the member to document with `-p NAME`".to_owned());
    }
    package_of_cwd("doc")
}

pub(crate) fn command(args: &[OsString]) -> ExitCode {
    let o = match options(args) {
        Ok(o) => o,
        Err(e) => return fail(&e),
    };
    let mut rep = Reporter::stdout(o.json);
    if o.std {
        return match standard(&o, &mut rep, open) {
            Ok(()) => rep.finish(0),
            Err(code) => code,
        };
    }
    if let Some(name) = o.name.as_deref().filter(|n| {
        *n == "std"
            || n.starts_with("std.")
            || (o.packages.is_empty()
                && !matches!(n.split('.').next(), Some("pkg" | "dep"))
                && std::env::current_dir().is_ok_and(|cwd| {
                    disk::package_root(&cwd).is_none() && disk::workspace_root(&cwd).is_none()
                }))
    }) {
        return match std_name(name, o.all, &mut rep) {
            Ok(()) => rep.finish(0),
            Err(code) => code,
        };
    }
    let root = match package_root(&o.packages) {
        Ok(r) => r,
        Err(e) => return rep.fail(&e),
    };
    match document(&root, &o, &mut rep, open) {
        Ok(()) => rep.finish(0),
        Err(code) => code,
    }
}

/// Where std's source is published: its top bar's repository link
/// (`cli.doc.top-bar.std`).
const STD_REPOSITORY: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/tree/HEAD/lib/std");

/// The package's own top bar facts (`cli.doc.top-bar`): its version from
/// git, and its repository and links from its `hd.toml`, whose values
/// loading the package already checked.
#[derive(Default)]
struct BarFacts {
    version: Option<String>,
    repository: Option<String>,
    links: Vec<(String, String)>,
}

impl BarFacts {
    fn of(root: &Path) -> BarFacts {
        // A version git cannot tell leaves the bar without one.
        let version = hd_deps::git::Git::new()
            .package_version(root)
            .ok()
            .flatten()
            .map(|v| v.to_string());
        let Some(m) = std::fs::read_to_string(root.join("hd.toml"))
            .ok()
            .and_then(|text| hd_project::parse_manifest(&text).ok())
        else {
            return BarFacts {
                version,
                ..BarFacts::default()
            };
        };
        BarFacts {
            version,
            repository: m
                .repository
                .and_then(|(path, _)| hd_project::host_path(&path?).ok())
                .map(|h| repository_url(&h)),
            links: m
                .doc_links
                .into_iter()
                .filter_map(|l| Some((l.name?, l.url?)))
                .collect(),
        }
    }

    fn bar<'a>(&'a self, site_nav: Option<&'a str>) -> hd_doc::Bar<'a> {
        hd_doc::Bar {
            site_nav,
            version: self.version.as_deref(),
            repository: self.repository.as_deref(),
            links: &self.links,
        }
    }
}

/// The web address of a package's host path (`cli.manifest.repository`):
/// `https://` and its repository part, and on GitHub the package's
/// directory in the repository's default branch.
fn repository_url(h: &hd_project::HostPath) -> String {
    let base = format!("https://{}", h.repository);
    if h.subdirectory.is_empty() || !h.repository.starts_with("github.com/") {
        base
    } else {
        format!("{base}/tree/HEAD/{}", h.subdirectory)
    }
}

/// Checks the package (`cli.doc.check`), then writes its pages.
fn document(
    root: &Path,
    o: &Options,
    rep: &mut Reporter,
    opener: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> Result<(), ExitCode> {
    let mut program = disk::load_package(root, "main").map_err(|e| rep.fail(&e))?;
    program.only_program("");
    let out = build_goal_with(&program, &Goal::Analyze, BuildProfile::Checked, true, rep)?;
    if let Some(name) = &o.name {
        return with_package(&program, &out, o.private, |package| {
            print_name(&program, package, &out, name, o.all, rep)
        })
        .map_err(|errors| include_errors(rep, &errors))?;
    }
    // The examples' facts for the data files (#3318): one more check,
    // of the doc tests with the annotate query.
    let examples = crate::doc_facts::package(&program);
    let facts = BarFacts::of(root);
    let bar = facts.bar(o.site_nav.as_deref());
    let rendered = with_package(&program, &out, o.private, |p| {
        hd_doc::render(
            &hd_doc::Package {
                examples: Some(&examples),
                ..*p
            },
            &bar,
        )
    })
    .map_err(|errors| include_errors(rep, &errors))?;

    // `cli.doc.local.dir`: `build/doc`, or `--out DIR` below the working directory.
    let dir = o
        .out
        .clone()
        .unwrap_or_else(|| root.join("build").join("doc"));
    write_pages(&dir, &rendered).map_err(|message| rep.fail(&message))?;
    finish(&dir, o, rep, opener)
}

fn write_pages(dir: &Path, rendered: &hd_doc::Rendered) -> Result<(), String> {
    for (name, bytes) in rendered
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.text.as_bytes()))
        .chain(hd_doc::ASSETS.iter().copied())
    {
        let path = dir.join(name);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, bytes));
        if let Err(e) = written {
            return Err(format!("{}: {e}", path.display()));
        }
    }
    Ok(())
}

/// Toolchain docs live independently of the current project. Publish the
/// complete directory by rename so concurrent readers never see half a build.
/// cost: one index probe on a hit. A miss checks std once and writes each
/// generated byte once, without enumerating other cached versions.
fn standard(
    o: &Options,
    rep: &mut Reporter,
    opener: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> Result<(), ExitCode> {
    if let Some(dir) = &o.out {
        write_pages(dir, &render_std(rep, o.site_nav.as_deref())?)
            .map_err(|message| rep.fail(&message))?;
        return finish(dir, o, rep, opener);
    }
    let dir = std_pages(rep)?;
    finish(&dir, o, rep, opener)
}

/// The cached `hd doc --std` page set of this toolchain, rendered on a
/// miss. Cost: one index probe on a hit. A miss checks std once and writes
/// each generated byte once, without enumerating other cached versions.
fn std_pages(rep: &mut Reporter) -> Result<PathBuf, ExitCode> {
    let cache = crate::cache_root();
    let parent = cache.join("doc").join(env!("CARGO_PKG_VERSION"));
    // v11 drops what a declaration shows and names modules in full.
    let dir = parent.join(format!("v11-{:032x}", hd_driver::NATIVE_STD_HASH.0));
    let index = dir.join("index.html");
    if !index.is_file() {
        let scratch = hd_deps::Cache::new(cache)
            .scratch()
            .map_err(|e| rep.fail(&e))?;
        write_pages(&scratch.path, &render_std(rep, None)?).map_err(|e| rep.fail(&e))?;
        if let Err(e) =
            std::fs::create_dir_all(&parent).and_then(|()| std::fs::rename(&scratch.path, &dir))
            && !index.is_file()
        {
            return Err(rep.fail(&format!("{}: {e}", dir.display())));
        }
    }
    Ok(dir)
}

/// The reader `hd_doc::browse` takes for std pages: with `--all`, the
/// [cached](std_pages) page set; without, none is read.
fn std_reader(
    all: bool,
    rep: &mut Reporter,
) -> Result<impl Fn(&str) -> Option<String> + use<>, ExitCode> {
    let dir = if all { Some(std_pages(rep)?) } else { None };
    Ok(move |stem: &str| {
        let dir = dir.as_ref()?;
        std::fs::read_to_string(dir.join(format!("{stem}.md"))).ok()
    })
}

fn render_std(rep: &mut Reporter, site_nav: Option<&str>) -> Result<hd_doc::Rendered, ExitCode> {
    let std = crate::stdlib::library().map_err(|e| rep.fail(&e))?;
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let host = hd_driver::Host {
        std,
        sources: std,
        render_tir: &[],
        clock: &crate::Wall(std::time::Instant::now()),
        store: &store,
        executor: crate::executor(),
    };
    let packages = hd_driver::Packages {
        doc_scopes: true,
        ..Default::default()
    };
    let out = hd_driver::build_packages(&host, "std", &packages, &Goal::Analyze);
    if rep.diags(&crate::report::from_output(&out, None)) {
        return Err(rep.finish(crate::HD_FAILURE));
    }
    let texts = std_names().map_err(|e| rep.fail(&e))?;
    let modules: Vec<_> = texts
        .iter()
        .map(|(path, text)| hd_doc::Module {
            path: if path == "mod" { "" } else { path },
            text,
        })
        .collect();
    let examples = crate::doc_facts::standard(std);
    let pages = hd_doc::render(
        &hd_doc::Package {
            name: "std",
            root: "std",
            modules: &modules,
            ifaces: &out.ifaces,
            private: false,
            doc_pages: &out.doc_pages,
            scopes: &out.scopes,
            deps: &[],
            std: &[],
            documentation: None,
            std_documentation: Some(&crate::stdlib::documentation),
            examples: Some(&examples),
        },
        &hd_doc::Bar {
            site_nav,
            version: Some(env!("CARGO_PKG_VERSION")),
            repository: Some(STD_REPOSITORY),
            links: &[],
        },
    );
    if !pages.export_errors.is_empty() {
        return Err(rep.fail(&pages.export_errors.join("\n")));
    }
    // An include std could not read stays as written on its page, and the
    // run reports the installation error: never keep those pages.
    if !crate::stdlib::inputs_valid() {
        return Err(rep.finish(crate::HD_FAILURE));
    }
    Ok(pages)
}

fn finish(
    dir: &Path,
    o: &Options,
    rep: &mut Reporter,
    opener: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> Result<(), ExitCode> {
    if o.std && rep.json {
        rep.json_line(&serde_json::json!({"kind":"doc", "path": dir}).to_string());
    } else if o.std {
        // Says what the path is, and names the page to open
        // (`cli.doc.std.json`); scripts read the JSON form. The path uses
        // `/` on every host, as `hd clean` and `hd test` print theirs.
        let page = dir.join("index.html");
        let page = page
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        println!("std documentation: {page}");
    }
    if o.open {
        let page = dir.join("index.html");
        open_with(&page, opener).map_err(|message| rep.fail(&message))?;
    }
    Ok(())
}

/// std lookup needs only the installed sources, even outside a package.
fn std_name(name: &str, all: bool, rep: &mut Reporter) -> Result<(), ExitCode> {
    let std_names = std_names().map_err(|error| rep.fail(&error))?;
    let std: Vec<hd_doc::Module<'_>> = std_names
        .iter()
        .map(|(path, text)| hd_doc::Module { path, text })
        .collect();
    let p = hd_doc::Package {
        name: "std",
        root: "",
        modules: &[],
        ifaces: &[],
        private: false,
        doc_pages: &[],
        scopes: &[],
        deps: &[],
        std: &std,
        documentation: None,
        std_documentation: Some(&crate::stdlib::documentation),
        examples: None,
    };
    let pages = std_reader(all, rep)?;
    match hd_doc::browse(&p, name, all, &pages) {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(candidates) => Err(missing(name, &candidates, rep)),
    }
}

/// Builds the documentation package view around one checked output. The
/// closure consumes every borrow before this function's owned text buffers
/// are dropped.
fn with_package<R>(
    program: &disk::Program,
    out: &Output,
    private: bool,
    f: impl FnOnce(&hd_doc::Package<'_>) -> R,
) -> Result<R, Vec<Diag>> {
    let texts = module_texts(&program.sources, &program.entries, private)?;
    let modules = modules_of(&texts);
    let root_ident = hd_project::package_ident(&program.package);
    let deps = dependency_roots(program);
    let std_names = std_names().map_err(|e| vec![Diag::error(None, &e)])?;
    let std: Vec<hd_doc::Module<'_>> = std_names
        .iter()
        .map(|(path, text)| hd_doc::Module { path, text })
        .collect();
    let documentation = |text: &str| program.sources.documentation(text);
    Ok(f(&hd_doc::Package {
        name: &program.package,
        root: &root_ident,
        modules: &modules,
        ifaces: &out.ifaces,
        private,
        doc_pages: &out.doc_pages,
        scopes: &out.scopes,
        deps: &deps,
        std: &std,
        documentation: Some(&documentation),
        std_documentation: Some(&crate::stdlib::documentation),
        examples: None,
    }))
}

/// Documentation-link findings for `hd lint`. `hd_doc` owns link
/// resolution and returns neutral broken-link facts; the linter owns their
/// diagnostic message and selected level.
pub(crate) fn lint_broken_links(
    program: &disk::Program,
    out: &Output,
    (linter, policy): (&Linter, &Policy),
    reached: Option<&[bool]>,
) -> Vec<Diag> {
    let rendered = match with_package(program, out, false, |p| {
        hd_doc::render(p, &hd_doc::Bar::default())
    }) {
        Ok(rendered) => rendered,
        Err(errors) => return errors,
    };
    let mut links = Vec::new();
    let mut sources = Vec::new();
    for broken in &rendered.broken {
        let Some(source) = broken_link_source(program, broken) else {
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
        links.push((broken.name.as_str(), broken.private));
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
        Err(why) => vec![Diag::error(None, &why)],
    }
}

/// The dependencies' keys with the root module of each package.
fn dependency_roots(program: &disk::Program) -> Vec<(String, String)> {
    program
        .requires
        .iter()
        .filter_map(|(key, i)| {
            let dep = program.deps.get(usize::from(*i).checked_sub(1)?)?;
            Some((
                hd_project::package_ident(key),
                hd_project::package_ident(&dep.name),
            ))
        })
        .collect()
}

/// The root-package source whose documentation owns a broken link.
fn broken_link_source(program: &disk::Program, b: &hd_doc::BrokenLink) -> Option<String> {
    let root = hd_project::package_ident(&program.package);
    let module = b
        .module
        .strip_prefix(&root)
        .map(|m| m.trim_start_matches('.'));
    program.sources.list().into_iter().find_map(|e| {
        let path = &e.path;
        (path.starts_with("src/") && Some(module_below(path).as_str()) == module)
            .then(|| path.clone())
    })
}

/// The (module path, text) of each module `hd doc` documents in `sources`
/// (`cli.doc.public-modules`): the library modules, and with `main` also the
/// executables' (`cli.doc.main`).
fn module_texts(
    sources: &disk::DiskSources,
    entries: &[String],
    main: bool,
) -> Result<Vec<(String, String)>, Vec<Diag>> {
    let mut texts = Vec::new();
    for entry in sources.list() {
        let path = &entry.path;
        if !path.starts_with("src/") {
            continue;
        }
        let module = module_below(path);
        // `cli.doc.main`: an executable's module is no library module, so
        // it has a page only with `--private`.
        let library = role_of(path) == Role::Lib && !entries.contains(&module);
        if !(library || (main && role_of(path) == Role::Exe)) {
            continue;
        }
        let Some(bytes) = sources.read(path) else {
            return Err(vec![
                Diag::error(None, "cannot be read").at(&sources.display(path), None),
            ]);
        };
        let expanded = sources
            .doc_text(path, &String::from_utf8_lossy(&bytes))
            .map_err(|error| {
                let mut errors = vec![(*error).clone()];
                crate::report::relocate(&mut errors, |path| sources.display(path));
                errors
            })?;
        let _ = expanded;
        texts.push((module, String::from_utf8_lossy(&bytes).into_owned()));
    }
    Ok(texts)
}

/// The distributed std source tree, including its documentation.
fn std_names() -> Result<Vec<(String, std::sync::Arc<str>)>, String> {
    let std = crate::stdlib::library()?;
    let mut names = Vec::new();
    for entry in std.list() {
        if entry.path == hd_driver::ENTRY_PATH {
            continue;
        }
        let Some(path) = entry.path.strip_suffix(".hd") else {
            continue;
        };
        let path = path.strip_suffix("/mod").unwrap_or(path);
        let text = std
            .text(&entry.path)
            .ok_or_else(|| format!("cannot read std source {}", entry.path))?;
        names.push((path.replace('/', "."), text));
    }
    Ok(names)
}

fn modules_of(texts: &[(String, String)]) -> Vec<hd_doc::Module<'_>> {
    texts
        .iter()
        .map(|(path, text)| hd_doc::Module { path, text })
        .collect()
}

/// `hd doc NAME` (`cli.doc.name`): prints the section, page or entry
/// NAME names to standard output. A NAME under `dep.KEY.` is looked up in
/// that dependency's `pub` items only (`cli.doc.name.dependency`).
fn print_name(
    program: &disk::Program,
    package: &hd_doc::Package<'_>,
    out: &hd_driver::Output,
    name: &str,
    all: bool,
    rep: &mut Reporter,
) -> Result<(), ExitCode> {
    if name == "dep" {
        for (key, index) in &program.requires {
            let i = usize::from(*index);
            let Some(dep) = i.checked_sub(1).and_then(|n| program.deps.get(n)) else {
                continue;
            };
            let version = program
                .host_packages
                .get(i)
                .and_then(|h| h.versioned_source.as_deref())
                .and_then(|s| s.rsplit_once('@'))
                .map_or("local", |(_, v)| v);
            let summary = dep
                .sources
                .read("src/lib.hd")
                .map_or_else(String::new, |bytes| {
                    hd_doc::module_summary(
                        &String::from_utf8_lossy(&bytes),
                        Some(&|doc| dep.sources.documentation(doc)),
                    )
                });
            let key = hd_project::package_ident(key);
            if summary.is_empty() {
                println!("dep.{key}  {version}");
            } else {
                println!("dep.{key}  {version}  {summary}");
            }
        }
        return Ok(());
    }
    let found = match name.strip_prefix("dep.") {
        None => hd_doc::browse(package, name, all, &std_reader(all, rep)?),
        Some(rest) => {
            let (key, item) = rest.split_once('.').unwrap_or((rest, ""));
            let Some(dep) = program
                .requires
                .iter()
                .find(|(k, _)| hd_project::package_ident(k) == key)
                .and_then(|(_, i)| program.deps.get(usize::from(*i).checked_sub(1)?))
            else {
                let keys: Vec<String> = program
                    .requires
                    .iter()
                    .map(|(k, _)| format!("dep.{}", hd_project::package_ident(k)))
                    .collect();
                return Err(missing(name, &keys, rep));
            };
            let texts = module_texts(&dep.sources, &[], false)
                .map_err(|errors| include_errors(rep, &errors))?;
            let modules = modules_of(&texts);
            let root = hd_project::package_ident(&dep.name);
            let documentation = |text: &str| dep.sources.documentation(text);
            let dep_package = hd_doc::Package {
                name: &dep.name,
                root: &root,
                modules: &modules,
                ifaces: &out.ifaces,
                private: false,
                doc_pages: &out.doc_pages,
                scopes: &[],
                deps: &[(key.to_owned(), root.clone())],
                std: package.std,
                documentation: Some(&documentation),
                std_documentation: package.std_documentation,
                examples: None,
            };
            let head = item.split('.').next().unwrap_or_default();
            let path = if item.is_empty() {
                "pkg".to_owned()
            } else if head == "pkg" || modules.iter().any(|m| m.path == head) {
                item.to_owned()
            } else {
                format!("pkg.{item}")
            };
            hd_doc::browse(&dep_package, &path, all, &std_reader(all, rep)?)
        }
    };
    match found {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(candidates) => Err(missing(name, &candidates, rep)),
    }
}

/// `cli.doc.name.missing`: the error for a NAME that names nothing, with
/// the closest documented names.
fn missing(name: &str, candidates: &[String], rep: &mut Reporter) -> ExitCode {
    let tail = if candidates.is_empty() {
        String::new()
    } else {
        format!("; candidates: {}", candidates.join(", "))
    };
    rep.fail(&format!(
        "`hd doc {name}`: no documented item has this name{tail}"
    ))
}

fn include_errors(rep: &mut Reporter, errors: &[Diag]) -> ExitCode {
    rep.diags(errors);
    rep.finish(crate::HD_FAILURE)
}

/// `cli.doc.open`: opens the entry page with the platform's default program.
fn open(page: &Path) -> std::io::Result<bool> {
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(page);
    // cost: one platform opener per request, O(page path/environment bytes).
    hd_base::process::synchronized(|| command.spawn())?
        .wait()
        .map(|status| status.success())
}

/// The opener is injected so failures can be tested without launching a browser.
fn open_with(
    page: &Path,
    opener: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> Result<(), String> {
    if opener(page).is_ok_and(|success| success) {
        Ok(())
    } else {
        Err(format!("could not open {}", page.display()))
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;
    use std::process::ExitCode;

    use hd_testkit::Scratch;

    use super::{Options, document, open_with};
    use crate::report::Reporter;

    fn project(name: &str) -> Scratch {
        let root = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            name,
        );
        std::fs::create_dir_all(root.join("src")).expect("source directory");
        std::fs::write(root.join("hd.toml"), "[package]\nname = \"docs\"\n").expect("manifest");
        std::fs::write(root.join("src/lib.hd"), "pub fn answer() -> i32: +42\n").expect("source");
        root
    }

    fn options(root: &Path, open: bool, json: bool) -> Options {
        Options {
            json,
            std: false,
            all: false,
            private: false,
            open,
            out: Some(root.join("site")),
            site_nav: None,
            packages: Vec::new(),
            name: None,
        }
    }

    fn failed_open(name: &str, json: bool, spawn_error: bool) {
        let root = project(name);
        let options = options(&root, true, json);
        let page = root.join("site/index.html");
        let mut rep = Reporter::stdout(json);
        let mut opened = false;
        let result = document(&root, &options, &mut rep, |path| {
            opened = true;
            assert_eq!(path, page);
            assert!(path.is_file(), "write the page before opening it");
            if spawn_error {
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "mock opener absent",
                ))
            } else {
                Ok(false)
            }
        });
        assert!(opened, "reach the opener after a successful doc build");
        assert_eq!(result, Err(ExitCode::from(crate::HD_FAILURE)));
        assert_eq!((rep.errors, rep.warnings), (1, 0));
        for file in ["index.html", "index.md", "pkg.html", "pkg.md", "llms.txt"] {
            assert!(root.join("site").join(file).is_file(), "retain {file}");
        }
        // This is the exact message document passes to Reporter::fail, which
        // writes it in the selected text/JSON format before the failure status.
        let message = open_with(&page, |_| Ok(false)).expect_err("mock opener failure");
        assert_eq!(message, format!("could not open {}", page.display()));
    }

    #[test]
    fn missing_browser_command_fails_after_writing_docs() {
        failed_open("hd-doc-open-missing", false, true);
    }

    #[test]
    fn unsuccessful_browser_command_fails_after_writing_docs_in_json() {
        failed_open("hd-doc-open-unsuccessful", true, false);
    }

    #[test]
    fn successful_browser_command_keeps_success_status() {
        let root = project("hd-doc-open-success");
        let options = options(&root, true, false);
        let mut rep = Reporter::stdout(false);
        let mut opened = false;
        let result = document(&root, &options, &mut rep, |page| {
            opened = true;
            assert!(page.is_file());
            Ok(true)
        });
        assert!(opened);
        assert_eq!(result, Ok(()));
        assert_eq!((rep.errors, rep.warnings), (0, 0));
    }

    #[test]
    fn docs_without_open_never_call_the_browser() {
        let root = project("hd-doc-no-open");
        let options = options(&root, false, false);
        let mut rep = Reporter::stdout(false);
        assert_eq!(
            document(&root, &options, &mut rep, |_| panic!("unexpected opener")),
            Ok(())
        );
        assert!(root.join("site/index.html").is_file());
        assert_eq!((rep.errors, rep.warnings), (0, 0));
    }
}
