//! The driver's side of an editor's questions about a name: hover,
//! go-to-definition, find-references, completion (`hd lsp`, the REPL's Tab)
//! and the facts of `hd doc`'s examples. The front stage coordinator answers
//! them (`selfhost/src/front/coordinator.hd`, `selfhost/src/ide`), and the
//! answer passes through unread ([`Output::editor`]).
//!
//! [`Output::editor`]: crate::Output::editor

use std::sync::Arc;

use hd_project::{Overlay, repl_input};

use crate::{CheckOutput, Counters, Goal, Host, Packages, Texts};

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
/// from it; an edited module is checked again, and what its interface's change
/// reaches.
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
    // An editor shows no report about the manifest.
    packages.grants = None;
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
