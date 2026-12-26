//! The driver's side of an editor's questions about a name: hover,
//! go-to-definition, find-references, completion (`hd lsp`, the REPL's Tab)
//! and the facts of `hd doc`'s examples. The front stage answers them
//! (`selfhost/src/ide`), and the answer passes through unread
//! ([`Output::editor`]). The driver says which modules a question is about,
//! keeps what the check of each gave, and stores it under the module's check
//! key, so a question about a module that did not change checks nothing.
//!
//! [`Output::editor`]: crate::Output::editor

use std::sync::Arc;

use hd_base::SliceSort as _;
use hd_base::wire::Writer;
use hd_iface::{MarkKind, Named};
use hd_project::{Overlay, repl_input};
use hd_types::wire::TableWriter;

use crate::unit_stage::Notes;
use crate::{CheckOutput, Counters, Goal, Host, Packages, Reads, Run, Stage, Texts};

/// A position to ask about: byte `offset` of the package-relative `file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub file: String,
    pub offset: u32,
    pub ask: Ask,
}

/// What a [`Query`] asks about its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// What the name there refers to.
    Refers,
    /// The names that may be written there. The queried module is checked
    /// again.
    Complete,
    /// What the name there refers to, and every place the root package
    /// names it.
    Uses,
    /// What every identifier of every module whose file starts with the
    /// query's `file` refers to: the facts `hd doc` prebuilds for its
    /// examples. The offset is unused.
    Annotate,
}

/// The answer to a [`Query`], and the files of the run that gave it, whose
/// modules it names.
pub struct Answered {
    /// The front stage's answer (`selfhost/src/ide/wire.hd`); empty when the
    /// run gave none.
    pub answer: Vec<u8>,
    pub counters: Counters,
    modules: Vec<String>,
    files: Vec<String>,
    texts: Texts<'static>,
}

impl Answered {
    /// The file of the module `path` as the project lists it, and the text
    /// that the run read.
    #[must_use]
    pub fn file(&self, path: &str) -> Option<(&str, &Arc<str>)> {
        let at = self.modules.iter().position(|m| m == path)?;
        Some((self.files.get(at)?, self.texts.get(at)?))
    }

    /// Each file as the project lists it, and the module it is.
    pub fn modules(&self) -> impl Iterator<Item = (&str, &str)> {
        (self.files.iter().zip(&self.modules)).map(|(file, module)| (&**file, &**module))
    }
}

/// Asks `query` about a package, with the text of each open document, `open`,
/// in place of its file.
///
/// Cost: one run. On a warm store the modules that did not change are read
/// from it, and [`Packages::reuse`] keeps what the last run decoded; an edited
/// module is checked again, and what its interface's change reaches.
#[must_use]
pub fn analyze(
    host: &Host<'_>,
    package: &str,
    packages: Packages<'_>,
    open: &[(&str, &str)],
    query: Query,
) -> Answered {
    let overlay = Overlay::new(host.sources, open.iter().copied());
    // Both borrow the overlay from here on.
    let mut packages: Packages<'_> = packages;
    // The packages' copy of the root's sources, which resolves the paths of
    // host traits, reads the open texts too.
    for s in &mut packages.host_declaration_sources {
        if std::ptr::addr_eq(*s, host.sources) {
            *s = &overlay;
        }
    }
    let host = Host {
        sources: &overlay,
        ..*host
    };
    // A use may be in any module, and so may an example's test; a question
    // about one name narrows the check to the open files.
    packages.check_roots = matches!(query.ask, Ask::Refers | Ask::Complete)
        .then(|| open.iter().map(|(f, _)| (*f).to_owned()).collect());
    // The queried module keeps its whole entry; the rest need none.
    packages.check_output = CheckOutput::Diagnostics;
    // Entry rows serve the manifest's diagnostics, which an editor shows none
    // of, and say what an example's test needs.
    packages.entry_capabilities &= query.ask == Ask::Annotate;
    // A REPL input is analyzed as the REPL builds it, which gives it the
    // earlier inputs' names; the query stops the run at its checks.
    let goal = match repl_input(&query.file) {
        Some(input) => Goal::ReplInput { input },
        None => Goal::CheckTests,
    };
    packages.query = Some(query);
    let out = crate::build_packages(&host, package, &packages, &goal);
    Answered {
        answer: out.editor.unwrap_or_default(),
        counters: out.counters,
        modules: out.modules,
        files: out.files,
        texts: out.texts,
    }
}

impl Run<'_> {
    /// Whether module `m` is one the query is about.
    pub(crate) fn queried(&self, m: usize) -> bool {
        self.query.as_ref().is_some_and(|q| {
            let file = self.table.modules[m].file;
            let file = self.table.files.get(file.idx());
            if q.ask == Ask::Annotate {
                file.is_some_and(|f| f.starts_with(&q.file))
            } else {
                file == Some(&q.file)
            }
        })
    }

    /// What the check of module `m` gives an editor beside its bodies, until
    /// the run has it: what may be written at the query's offset, or the map
    /// of the names the module writes, for a queried module and, for a search
    /// of references, for each of the root package.
    pub(crate) fn asked_of(&self, m: usize) -> Option<Notes> {
        let q = self.query.as_ref()?;
        let queried = self.queried(m);
        if self.told[m].get().is_some() {
            return None;
        }
        match q.ask {
            Ask::Complete => queried.then_some(Notes::Completion { offset: q.offset }),
            Ask::Refers | Ask::Annotate => queried.then_some(Notes::Names),
            Ask::Uses => (queried || self.table.modules[m].package == 0).then_some(Notes::Names),
        }
    }

    /// The front stage's answer to the run's query, once the modules it is
    /// about are checked; `None` for a run with none, and when the stage
    /// fails, which the run reports.
    pub(crate) fn editor(&self) -> Option<Vec<u8>> {
        let q = self.query.as_ref()?;
        let path = |m: usize| self.table.modules[m].path.as_str();
        let count = self.table.modules.len();
        let first = (0..count).find(|&m| self.queried(m))?;
        let mut job = match q.ask {
            Ask::Complete => return self.told[first].get().cloned(),
            Ask::Refers => format!("editor refers {} {}\n", path(first), q.offset),
            Ask::Uses => format!("editor uses {} {}\n", path(first), q.offset),
            Ask::Annotate => "editor facts\n".to_owned(),
        };
        let listed = (0..count).filter(|&m| match q.ask {
            Ask::Uses => self.told[m].get().is_some(),
            Ask::Annotate => self.queried(m),
            Ask::Complete | Ask::Refers => false,
        });
        for m in listed {
            job.push_str(path(m));
            job.push('\n');
        }
        let unit = self.table.modules[first].unit.idx();
        let given = self.serving((unit, Reads::Every), &mut |_, _| {}, |instance, serve| {
            instance.editor(job.into_bytes(), serve)
        });
        self.stage(Stage::Body, given)
    }

    /// The answer to a question only the stage's side of an editor asks
    /// (`selfhost/src/ide`), or `None` for another.
    pub(crate) fn editor_answer(&self, question: &str, key: &str) -> Option<Vec<u8>> {
        match question {
            "map" => {
                let map = self
                    .table
                    .module(key)
                    .and_then(|m| self.told[m.idx()].get());
                Some(map.cloned().unwrap_or_default())
            }
            "key" => {
                let key = self.table.module(key).map(|m| self.file_key(m.idx()));
                Some(key.unwrap_or_default().as_bytes().to_vec())
            }
            "anchors" => Some(self.anchors_of(key).unwrap_or_default()),
            "modules" => Some(self.module_lines().into_bytes()),
            "session" => Some(self.session_lines(key).unwrap_or_default().into_bytes()),
            _ => None,
        }
    }

    /// Where unit `unit` declares its items: the tables of their paths, its
    /// modules, then for each item its row, its module and its anchor. Cost:
    /// the items.
    fn anchors_of(&self, unit: &str) -> Option<Vec<u8>> {
        let unit = self.table.unit_at(unit)?;
        let iface = self.iface_of(unit)?;
        let mut paths = TableWriter::new(&self.pool, &self.paths, &self.syms);
        let mut rows = Writer::default();
        let modules = &self.table.units[unit.idx()].modules;
        rows.len_of(modules);
        for m in modules {
            rows.str(&self.table.modules[m.idx()].path);
        }
        let mut items: Vec<_> = (iface.spans.iter())
            .filter(|((_, slot), _)| *slot == 0)
            .map(|((def, _), at)| (*def, *at))
            .collect();
        items.sort_stable_by_key(|(def, _)| def.raw());
        rows.len_of(&items);
        for (def, (module, at)) in items {
            for word in [paths.def(def), module, at.decl, at.member, at.tok, at.count] {
                rows.u32(word);
            }
        }
        let mut w = Writer::default();
        paths.write(&mut w);
        w.bytes.extend(rows.bytes);
        Some(w.bytes)
    }

    /// The path of each module that a `use` may name, on a line after
    /// `deprecated` or `-`: the root package's from `pkg`, and each of std's
    /// sources, read by this run or not. Cost: the modules, and the marks of
    /// the interfaces the run has.
    fn module_lines(&self) -> String {
        let names = self.names();
        let marked: hd_base::HashSet<_> = (self.table.units.iter())
            .filter_map(|unit| self.iface_of(unit.id))
            .flat_map(|iface| iface.items.module_marks())
            .filter(|(_, mark)| mark.kind == MarkKind::Deprecated)
            .map(|(module, _)| names.path(*module).replace('/', "."))
            .collect();
        let modules = &self.table.modules;
        let root = (modules.iter().find(|x| x.package == 0))
            .map(|x| x.path.split('.').next().unwrap_or_default());
        let mut paths: Vec<(bool, String)> = (modules.iter())
            .filter_map(|x| {
                let shown = match root {
                    Some(root) if x.package == 0 => {
                        format!("pkg{}", x.path.strip_prefix(root)?)
                    }
                    _ => x.path.clone(),
                };
                Some((marked.contains(&x.path), shown))
            })
            .collect();
        paths.extend(
            hd_project::SourceSet::list(self.host.std)
                .iter()
                .filter_map(|e| {
                    let stem = e.path.strip_suffix(".hd")?;
                    Some((false, format!("std.{}", stem.replace('/', "."))))
                }),
        );
        let line = |(marked, path): (bool, String)| {
            let mark = if marked { "deprecated" } else { "-" };
            format!("{mark} {path}\n")
        };
        paths.into_iter().map(line).collect()
    }

    /// The names that the REPL input at `module` may name beyond its own
    /// scope, each on a line after `item` or `module`: those each earlier
    /// input that did not fail binds in the session, and `src/lib.hd`'s scope
    /// (`cli.repl.package.lib`). Its build sees only those its text names yet
    /// ([`crate::Session::reach`]); a completion offers them all.
    fn session_lines(&self, module: &str) -> Option<String> {
        let number = self.repl_number(self.table.module(module)?.idx())?;
        let failed = &self.repl_inputs.failed;
        let mut out = String::new();
        let mut line = |kind: &str, name: &str| {
            for part in [kind, " ", name, "\n"] {
                out.push_str(part);
            }
        };
        let inputs = self
            .session
            .into_iter()
            .flat_map(|s| s.inputs.range(..number));
        for (_, entries) in inputs.filter(|(n, _)| !failed.contains(*n)) {
            for name in &entries.scope {
                line("item", name);
            }
        }
        if let Some(lib) = self.lib_scope() {
            for (name, bound) in lib.scope.named(&self.names()) {
                let kind = match bound {
                    Named::Item { .. } => "item",
                    Named::Module(_) => "module",
                };
                line(kind, &name);
            }
        }
        Some(out)
    }
}
