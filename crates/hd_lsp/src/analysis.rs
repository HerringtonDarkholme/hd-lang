//! The analysis API: one driver run over a project's sources with the
//! open documents' text laid over them, asked what the name at a position
//! refers to. It is the compiler's own analysis, as tsserver and gopls run
//! their compilers': no second parser or checker.
//!
//! Analysis runs on demand, when a request needs it, not on each edit: a
//! request is one warm driver run whose queried module reads its checked
//! bodies (`hd_driver::ide`). An unchanged project's run is all cache
//! hits; an edited module is checked again, and what its interface change
//! reaches.
//!
//! A host (a transport) knows where projects are and how to load one; this
//! module knows what to ask the driver and how to read its output, so
//! `hd lsp`, the playground worker and the REPL share it.

use std::sync::Arc;

use hd_driver::diagnostics::Diag;
use hd_driver::ide::{Ask, Candidate, Query, Reference};
use hd_driver::{CheckOutput, Counters, Goal, Host, Packages, Reuse};

use crate::overlay::Overlay;

/// Where a document is: the project that holds it, and its path as the
/// project lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// The project's key, which the host gives and [`Projects::load`]
    /// takes back; the core reads nothing in it.
    pub root: String,
    /// The document's path as the project's sources list it (`src/a.hd`).
    pub file: String,
}

/// One loaded project, as a host gives it for one run.
pub struct Project<'a> {
    /// The project's sources, store, clock and executor.
    pub host: Host<'a>,
    /// The root package's name.
    pub package: &'a str,
    /// The packages around the root, as `hd check` passes them.
    pub packages: Packages<'a>,
    /// What loading found, such as manifest errors, by project path and
    /// line. An error among them stops the run, as it stops `hd check`.
    pub problems: Vec<Diag>,
    /// The absolute path of a project path; `None` for a file outside the
    /// project's directory, such as a std file.
    pub path_of: &'a dyn Fn(&str) -> Option<String>,
}

/// Where projects come from: the host's side of the analysis.
pub trait Projects {
    /// The project that holds the file at `path`, an absolute path; `None`
    /// when the host can load none for it.
    fn locate(&self, path: &str) -> Option<Location>;
    /// Loads project `root` as it is now and runs `run` over it, or over
    /// why it cannot load.
    fn load(&self, root: &str, run: &mut dyn FnMut(Result<Project<'_>, String>));
}

/// One project's analysis state, kept while it has open documents: the
/// interfaces its runs decoded or built ([`Reuse`]), which the next run
/// takes instead of reading them.
#[derive(Default)]
pub struct Session {
    reuse: Reuse,
}

impl Session {
    /// Share validated interfaces with the REPL's ordinary input builds.
    #[must_use]
    pub fn reuse(&self) -> &Reuse {
        &self.reuse
    }
}

/// A file a reference names, as a run read it.
#[derive(Clone, Debug)]
pub struct File {
    /// The file as the project lists it.
    pub file: String,
    /// Its absolute path; `None` for a file outside the project's
    /// directory with no path of its own.
    pub path: Option<String>,
    /// The text the run read: an open document's, else the file's.
    pub text: Arc<str>,
}

/// What a name at a queried position refers to, with the file that
/// declares it.
#[derive(Clone, Debug)]
pub struct Found {
    pub reference: Reference,
    /// The declaring file, for a reference with a declaration.
    pub declared_in: Option<File>,
    /// The driver's counters of the run's work.
    pub counters: Counters,
}

/// Resolves the name at byte `offset` of `file` in a project with `open`'s
/// texts in place of their files: one `Goal::CheckTests` run with the open
/// files as check roots, as `hd check FILE...` narrows a check, and
/// `file`'s position as its query. `Ok(None)` when no name there
/// resolves; `Err` with the load's errors when the project cannot load.
///
/// Cost: one driver run. On a warm store an unchanged project's modules
/// are all cache hits and every interface whose key holds comes from the
/// session's [`Reuse`]; an edited module is checked again, and what its
/// interface change reaches (`docs/compiler/design-overview.md` §1.4).
/// The queried module decodes its bodies once.
pub fn resolve(
    session: &Session,
    project: Project<'_>,
    open: &[(&str, &str)],
    file: &str,
    offset: u32,
) -> Result<Option<Found>, String> {
    let path_of = project.path_of;
    let out = run(session, project, open, file, offset, Ask::Refers)?;
    let Some(reference) = out.reference.clone() else {
        return Ok(None);
    };
    let declared_in = reference.declaration.and_then(|(i, _, _)| {
        let file = out.files.get(i)?.clone();
        Some(File {
            path: path_of(&file),
            text: Arc::clone(out.texts.get(i)?),
            file,
        })
    });
    Ok(Some(Found {
        reference,
        declared_in,
        counters: out.counters.clone(),
    }))
}

/// The names that may be written at byte `offset` of `file`: after `.`,
/// the receiver's fields and methods or a module's items; in a `use`
/// path, the modules; elsewhere, the names in scope. `open`'s texts stand
/// in for their files, as in [`resolve`].
///
/// Where no name is being written, a placeholder name is analyzed at the
/// offset, so `p.` and `let x = ` parse as the text will once a name is
/// there.
///
/// Cost: one driver run, as [`resolve`]'s, in which the queried module is
/// checked again with its facts kept instead of read from the cache.
pub fn complete(
    session: &Session,
    project: Project<'_>,
    open: &[(String, String)],
    file: &str,
    offset: u32,
) -> Result<Completion, String> {
    let at = offset as usize;
    let open: Vec<(&str, std::borrow::Cow<'_, str>)> = open
        .iter()
        .map(|(f, text)| {
            let writing = text
                .get(..at)
                .and_then(|t| t.chars().next_back())
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            let text = if f == file && !writing && text.is_char_boundary(at) {
                let mut with = text.clone();
                with.insert_str(at, PLACEHOLDER);
                std::borrow::Cow::Owned(with)
            } else {
                std::borrow::Cow::Borrowed(text.as_str())
            };
            (f.as_str(), text)
        })
        .collect();
    let open: Vec<(&str, &str)> = open.iter().map(|(f, t)| (*f, t.as_ref())).collect();
    let out = run(session, project, &open, file, offset, Ask::Complete)?;
    Ok(Completion {
        candidates: out.completion.clone().unwrap_or_default(),
        counters: out.counters.clone(),
        texts: out.texts.clone(),
    })
}

/// Every place the project's package names what the name at byte
/// `offset` of `file` refers to, its declaration among them, in file and
/// offset order. `open`'s texts stand in for their files, as in
/// [`resolve`]. `Ok(None)` when no name there resolves, or it names a
/// module.
///
/// Cost: one driver run over the whole package, not narrowed to the open
/// files: a use may be in any module. On a warm store each unchanged
/// module is a cache hit; one whose text holds the name is checked again,
/// recording what each name so spelled resolves to
/// ([`hd_driver::ide::Ask::Uses`]).
pub fn references(
    session: &Session,
    project: Project<'_>,
    open: &[(&str, &str)],
    file: &str,
    offset: u32,
) -> Result<Option<Uses>, String> {
    let path_of = project.path_of;
    let out = run(session, project, open, file, offset, Ask::Uses)?;
    // A module's uses are not tracked: its name answers none.
    let Some(reference) = out
        .reference
        .clone()
        .filter(|r| r.kind != hd_driver::ide::Kind::Module)
    else {
        return Ok(None);
    };
    let file_of = |i: usize| {
        let file = out.files.get(i)?.clone();
        Some(File {
            path: path_of(&file),
            text: Arc::clone(out.texts.get(i)?),
            file,
        })
    };
    let mut places = Vec::new();
    let mut last: Option<(usize, File)> = None;
    for &(i, lo, hi) in out.name_uses.iter().flatten() {
        let f = match &last {
            Some((j, f)) if *j == i => f.clone(),
            _ => {
                let Some(f) = file_of(i) else { continue };
                last = Some((i, f.clone()));
                f
            }
        };
        places.push(Place {
            file: f,
            span: (lo, hi),
            declaration: reference.declaration == Some((i, lo, hi)),
        });
    }
    Ok(Some(Uses {
        places,
        counters: out.counters.clone(),
    }))
}

/// Where a name is used, with the run's counters.
#[derive(Clone, Debug)]
pub struct Uses {
    pub places: Vec<Place>,
    pub counters: Counters,
}

/// One place a name is used, or declared.
#[derive(Clone, Debug)]
pub struct Place {
    pub file: File,
    /// The name's byte span in the file.
    pub span: (u32, u32),
    /// Whether it is the declaration's name.
    pub declaration: bool,
}

/// The name a completion analyzes where none is written yet.
const PLACEHOLDER: &str = "hd_completion_placeholder";

/// What a completion offers, with the run's counters.
#[derive(Clone)]
pub struct Completion {
    pub candidates: Vec<Candidate>,
    pub counters: Counters,
    /// The run's texts, by output file: where a candidate's
    /// [`hd_driver::ide::Declared`] is found when its item is resolved.
    pub texts: hd_driver::Texts<'static>,
}

/// One driver run over a project with `open`'s texts, with a query at
/// `offset` of `file`.
fn run(
    session: &Session,
    project: Project<'_>,
    open: &[(&str, &str)],
    file: &str,
    offset: u32,
    ask: Ask,
) -> Result<hd_driver::Output, String> {
    let Project {
        host,
        package,
        packages,
        problems,
        path_of: _,
    } = project;
    if let Some(d) = problems.iter().find(|d| d.is_error()) {
        return Err(match &d.file {
            Some(f) => format!("{f}: {}", d.message),
            None => d.message.clone(),
        });
    }
    let overlay = Overlay::new(host.sources, open.iter().copied());
    // Both borrow the overlay from here on.
    let mut packages: Packages<'_> = packages;
    // The packages' copy of the root's sources, which resolves host trait
    // paths, reads the open texts too.
    for s in &mut packages.host_declaration_sources {
        if std::ptr::addr_eq(*s, host.sources) {
            *s = &overlay;
        }
    }
    let host = Host {
        sources: &overlay,
        ..host
    };
    packages.reuse = Some(&session.reuse);
    // A use may be in any module; the rest narrow the check to the open
    // files.
    packages.check_roots =
        (ask != Ask::Uses).then(|| open.iter().map(|(f, _)| (*f).to_owned()).collect());
    // The queried module keeps its whole entry; the rest need none.
    packages.check_output = CheckOutput::Diagnostics;
    // Entry rows serve the manifest's diagnostics, which a request shows
    // none of.
    packages.entry_capabilities = false;
    packages.query = Some(Query {
        file: file.to_owned(),
        offset,
        ask,
    });
    // A REPL input is analyzed as the REPL builds it, which gives it the
    // session's earlier inputs' names; the query stops the run at its
    // checks.
    let goal = match hd_project::repl_input(file) {
        Some(input) => Goal::ReplInput { input },
        None => Goal::CheckTests,
    };
    Ok(hd_driver::build_packages(&host, package, &packages, &goal))
}
