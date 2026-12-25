//! The documentation's stage (`selfhost/src/doc`), an hd program that this
//! `hd` runs: for `hd doc`, for `hd lint`'s links, and for the hover of the
//! language server and the REPL. This is the side that gives it its jobs
//! (`selfhost/src/doc/job.hd`); it holds what the pages need besides: the
//! templates, which are part of a job, and the files beside the pages.

use std::sync::Arc;

use hd_base::HashMap;
use hd_resolve::Named;
use hd_stages::fields::{Answer, Job};

use crate::selfhost::{Instance, start_doc};

/// The files beside the pages, by path below the output directory. The
/// same bundle and fonts work over file: and HTTP.
pub(crate) const ASSETS: &[(&str, &[u8])] = &[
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

/// The templates of a job. `HD_DOC_TEMPLATES` names a folder to read them
/// from (`pnpm doc:dev`).
fn templates() -> Vec<(String, String)> {
    let dir = std::env::var_os("HD_DOC_TEMPLATES").map(std::path::PathBuf::from);
    TEMPLATES
        .iter()
        .map(|(name, embedded)| {
            let text = dir.as_ref().and_then(|dir| {
                let file = format!("{name}.html");
                std::fs::read_to_string(dir.join(&file))
                    .map_err(|e| {
                        eprintln!("hd doc template {file}: {e}. Using the embedded template.");
                    })
                    .ok()
            });
            let text = text.unwrap_or_else(|| (*embedded).to_owned());
            ((*name).to_owned(), text)
        })
        .collect()
}

/// A place in an example: a line of it, counted from 0, and a byte range of
/// that line as the documentation writes it, a hidden line's `\` included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub(crate) line: usize,
    pub(crate) lo: usize,
    pub(crate) hi: usize,
}

/// What one identifier of an example names, as the checker says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Fact {
    /// An item or a member: its declaring module's full path and its name
    /// below the module, a member under its owner (`List.push`).
    Item { module: String, path: String },
    /// A local binding: where it is declared, so a shadowing binding is
    /// another one, its type as the checker prints it, and the place it
    /// borrows from when the checker establishes exactly one.
    Local {
        binding: Spot,
        ty: Option<String>,
        borrows: Option<Spot>,
    },
}

/// The facts of every checked example, by its code as the documentation
/// writes it between its fences, lines joined by `\n`. Two examples with
/// the same code check alike, so they share facts.
pub(crate) type Examples = HashMap<String, ExampleFacts>;

#[derive(Default, Debug)]
pub(crate) struct ExampleFacts {
    pub(crate) tokens: Vec<(Spot, Fact)>,
    /// The input that runs it in a browser, and the capabilities that it
    /// needs. None means unknown.
    pub(crate) repl: Option<(String, Vec<String>)>,
}

/// The path of a module below its package, empty for the root module, and
/// its text.
pub(crate) type Module = (String, Arc<str>);

/// What `hd doc` documents.
#[derive(Clone, Copy)]
pub(crate) struct Package<'a> {
    /// The package's name, as its manifest gives it.
    pub(crate) name: &'a str,
    /// Its module root, the first segment of its module paths.
    pub(crate) root: &'a str,
    pub(crate) modules: &'a [Module],
    /// Full module paths visible to external importers, from the checker.
    pub(crate) doc_pages: &'a [String],
    /// The run's unit interfaces, by unit path.
    pub(crate) ifaces: &'a [(String, Arc<[u8]>)],
    /// `--private`: the private items and members too.
    pub(crate) private: bool,
    /// The scope of each module, by its full path: what `` [`NAME`] ``
    /// links resolve in (`cli.doc.link.scope`).
    pub(crate) scopes: &'a [(String, Vec<(String, Named)>)],
    /// The package's dependencies: each key after `dep.` and the root
    /// module of its package.
    pub(crate) deps: &'a [(String, String)],
    /// The standard library's modules, `text` for `std.text`.
    pub(crate) std: &'a [Module],
    /// Reads a file that the package's documentation includes.
    pub(crate) include: &'a dyn Fn(&str) -> Option<Arc<str>>,
}

impl Package<'_> {
    fn write(&self, job: &mut Job) {
        let modules = |job: &mut Job, list: &[Module]| {
            job.list(list, |job, (path, text)| {
                job.text(path);
                job.text(text);
            });
        };
        job.text(self.name);
        job.text(self.root);
        job.flag(self.private);
        modules(job, self.modules);
        job.list(self.doc_pages, |job, page| job.text(page));
        job.pairs(self.deps);
        modules(job, self.std);
        job.list(self.scopes, |job, (module, names)| {
            job.text(module);
            job.list(names, |job, (name, named)| {
                job.text(name);
                let (module, item) = match named {
                    Named::Item { module, name } => (module, Some(name.as_str())),
                    Named::Module(path) => (path, None),
                };
                job.text(module);
                job.maybe(item);
            });
        });
        job.list(self.ifaces, |job, (unit, blob)| {
            job.text(unit);
            job.bytes(blob);
        });
    }
}

/// What every HTML page's top bar shows (`cli.doc.top-bar`).
#[derive(Clone, Default)]
pub(crate) struct Bar {
    /// `--site-nav`: the site's own links, which replace the bar's.
    pub(crate) site_nav: Option<String>,
    /// The package's version, from its release tags.
    pub(crate) version: Option<String>,
    /// The web address of `[package] repository`.
    pub(crate) repository: Option<String>,
    /// `[[doc.link]]`: each label and address, in order.
    pub(crate) links: Vec<(String, String)>,
}

/// The output files and what is wrong with what they document.
pub(crate) struct Rendered {
    /// Each file's path below the output directory, and its text.
    pub(crate) files: Vec<(String, String)>,
    /// Public re-exports without exactly one full item on their published
    /// page.
    pub(crate) export_errors: Vec<String>,
    /// Each link that names no documented item, once.
    pub(crate) broken: Vec<BrokenLink>,
}

/// A link that names no documented item (`cli.doc.link.broken.lint`).
pub(crate) struct BrokenLink {
    /// The module whose documentation holds the link.
    pub(crate) module: String,
    /// The NAME as written.
    pub(crate) name: String,
    /// Whether NAME is a private item, rather than nothing.
    pub(crate) private: bool,
}

/// The stage, whose one instance takes every job of a command.
pub(crate) struct Documentation(Instance);

impl Default for Documentation {
    fn default() -> Self {
        Documentation(Instance {
            name: "the documentation's stage",
            start: start_doc,
            running: None,
        })
    }
}

impl Documentation {
    /// The answer to `job`. `include` reads the package's included files,
    /// and `page` a Markdown page of std by its stem.
    pub(crate) fn run(
        &mut self,
        job: Vec<u8>,
        include: &dyn Fn(&str) -> Option<Arc<str>>,
        page: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Vec<u8>, String> {
        let mut serve = |asked: &str| {
            let found = match asked.split_once(' ') {
                Some(("include", path)) => include(path),
                Some(("std", path)) => crate::stdlib::included(path),
                Some(("page", stem)) => page(stem).map(Arc::from),
                _ => None,
            };
            // A byte first, so that an empty file is not an absent one.
            found.map_or_else(Vec::new, |text| [b"1", text.as_bytes()].concat())
        };
        let [answer, ..] = self.0.run(job, &mut serve)?;
        answer.ok_or_else(|| format!("{} gave no answer", self.0.name))
    }

    /// Every output file of `hd doc` (`cli.doc.files`).
    ///
    /// cost: one parse of each documented source, and the pages' text.
    pub(crate) fn pages(
        &mut self,
        p: &Package<'_>,
        bar: &Bar,
        examples: &Examples,
    ) -> Result<Rendered, String> {
        let mut job = Job::new("pages");
        p.write(&mut job);
        job.maybe(bar.site_nav.as_deref());
        job.maybe(bar.version.as_deref());
        job.maybe(bar.repository.as_deref());
        job.pairs(&bar.links);
        job.pairs(&templates());
        job.list(examples, |job, (code, facts)| {
            job.text(code);
            write_facts(job, facts);
        });
        let answer = self.run(job.finish(), p.include, &|_| None)?;
        let mut answer = Answer::new(&answer);
        Ok(Rendered {
            files: answer.list(|a| Ok((a.text()?.to_owned(), a.text()?.to_owned())))?,
            export_errors: answer.texts()?,
            broken: answer.list(|a| {
                Ok(BrokenLink {
                    module: a.text()?.to_owned(),
                    name: a.text()?.to_owned(),
                    private: a.flag()?,
                })
            })?,
        })
    }

    /// What `hd doc NAME` prints (`cli.doc.name`), or the names to suggest
    /// when NAME names nothing documented. With `all` each member is shown
    /// in full, and `page` gives std's pages.
    pub(crate) fn name(
        &mut self,
        p: &Package<'_>,
        name: &str,
        all: bool,
        page: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Result<String, Vec<String>>, String> {
        let mut job = Job::new("name");
        job.text(name);
        job.flag(all);
        p.write(&mut job);
        let answer = self.run(job.finish(), p.include, page)?;
        let mut answer = Answer::new(&answer);
        let found = answer.flag()?;
        let mut texts = answer.texts()?;
        Ok(match texts.pop() {
            Some(text) if found => Ok(text),
            last => {
                texts.extend(last);
                Err(texts)
            }
        })
    }

    /// The first sentence of a module's documentation, from its text.
    pub(crate) fn summary(
        &mut self,
        text: &str,
        include: &dyn Fn(&str) -> Option<Arc<str>>,
    ) -> Result<String, String> {
        let mut job = Job::new("summary");
        job.text(text);
        let answer = self.run(job.finish(), include, &|_| None)?;
        Answer::new(&answer).text().map(str::to_owned)
    }

    /// What the language server's core asks (`hd_lsp::documentation`).
    pub(crate) fn entries(mut self) -> hd_lsp::documentation::Stage {
        Box::new(move |job| self.run(job, &|_| None, &|_| None))
    }
}

fn write_facts(job: &mut Job, facts: &ExampleFacts) {
    let spot = |job: &mut Job, s: &Spot| {
        job.number(s.line);
        job.number(s.lo);
        job.number(s.hi);
    };
    job.list(&facts.tokens, |job, (at, fact)| {
        spot(job, at);
        match fact {
            Fact::Item { module, path } => {
                job.flag(true);
                job.text(module);
                job.text(path);
            }
            Fact::Local {
                binding,
                ty,
                borrows,
            } => {
                job.flag(false);
                spot(job, binding);
                job.maybe(ty.as_deref());
                job.list(borrows, spot);
            }
        }
    });
    job.list(&facts.repl, |job, (input, caps)| {
        job.text(input);
        job.list(caps, |job, cap| job.text(cap));
    });
}
