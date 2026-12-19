//! The analysis API: one driver run over a project's sources with the
//! open documents' text laid over them, its findings located as the
//! protocol locates them, and a snapshot of the run that requests read.
//! It is the compiler's own analysis, as tsserver and gopls run their
//! compilers': no second parser or checker.
//!
//! A host (a transport) knows where projects are and how to load one; this
//! module knows what to ask the driver and how to read its output, so
//! `hd lsp`, the playground worker and the REPL share it.
#![allow(
    unused_variables,
    dead_code,
    clippy::needless_pass_by_value,
    reason = "#3265 skeleton: bodies are todo!()"
)]

use std::sync::Arc;

use hd_driver::diagnostics::Diag;
use hd_driver::{Counters, Host, Output, Packages, Reuse};
use ls_types::Range;

use crate::text::Encoding;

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

/// A finding located for the protocol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub range: Range,
    pub error: bool,
    pub code: Option<&'static str>,
    pub message: String,
    /// Its secondary spans, with their labels.
    pub related: Vec<Related>,
    /// Its fix-its, for code actions.
    pub fixes: Vec<FindingFix>,
}

/// A secondary span of a finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Related {
    /// The file as the project lists it, and its absolute path.
    pub file: String,
    pub path: String,
    pub range: Range,
    pub message: String,
}

/// A fix-it of a finding: edits by file, as `hd check --fix` applies them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingFix {
    pub title: String,
    /// Whether the compiler offers it as the whole fix (`FixSafety::Exact`).
    pub exact: bool,
    /// Each edit's file as the project lists it, its range and new text.
    pub edits: Vec<(String, Range, String)>,
}

/// The findings of one file of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFindings {
    /// The file as the project lists it, and its absolute path.
    pub file: String,
    pub path: String,
    pub findings: Vec<Finding>,
}

/// One check's findings by file, and the driver's counters of its work,
/// which tests read to prove the cost.
pub struct Checked {
    pub files: Vec<FileFindings>,
    pub counters: Counters,
}

/// What one project's analysis keeps between runs: the unit interfaces
/// its runs decoded or built ([`Reuse`]), and the last run's snapshot,
/// which requests read until the next edit.
#[derive(Default)]
pub struct Session {
    reuse: Reuse,
    snapshot: Option<Snapshot>,
}

impl Session {
    /// The last run's snapshot, if the project ran since it opened.
    #[must_use]
    pub fn snapshot(&self) -> Option<&Snapshot> {
        todo!()
    }
}

/// One run's output and the texts it read, for the requests that follow
/// it: hover, definition, completion and code actions read it, never the
/// disk.
pub struct Snapshot {
    output: Output,
    /// The open documents' texts the run read, by project path.
    open: Vec<(String, Arc<str>)>,
    /// The absolute path of each output file that has one.
    paths: Vec<Option<String>>,
    /// The findings the run published, for code actions.
    files: Vec<FileFindings>,
    encoding: Encoding,
}

impl Snapshot {
    /// The run's output, with the check entries that back position
    /// queries (`CheckOutput::DiagnosticsAndPositions`).
    #[must_use]
    pub fn output(&self) -> &Output {
        todo!()
    }

    /// The output's index of a file the project lists.
    #[must_use]
    pub fn file_index(&self, file: &str) -> Option<usize> {
        todo!()
    }

    /// The text the run read for a file: an open document's, or the disk's.
    #[must_use]
    pub fn text(&self, file: &str) -> Option<Arc<str>> {
        todo!()
    }

    /// The absolute path of output file `index`, if it has one.
    #[must_use]
    pub fn path(&self, index: usize) -> Option<&str> {
        todo!()
    }

    /// The findings of a file the project lists.
    #[must_use]
    pub fn findings(&self, file: &str) -> &[Finding] {
        todo!()
    }

    /// The session's position encoding.
    #[must_use]
    pub fn encoding(&self) -> Encoding {
        todo!()
    }
}

/// Checks a project with `open`'s texts in place of their files, keeps the
/// run's snapshot in `session`, and returns the findings of every file the
/// open files reach, open files first, then in path order. An open file is
/// in the result even with no finding, so a client clears what it showed.
///
/// The run is `hd check --all` narrowed to the open files
/// (`cli.lsp.diagnostics.scope`): `Goal::CheckTests` over the project's
/// files with the open files as check roots.
///
/// Cost: one driver run. On a warm store an edit to one module rechecks
/// that module and what its interface change reaches
/// (`docs/compiler/design-overview.md` §1.4); every other entry is a cache
/// hit, and every interface whose key holds comes from the session's
/// [`Reuse`]. Locating findings is linear in each such file's text.
#[must_use]
pub fn check(
    session: &mut Session,
    project: Project<'_>,
    open: &[(&str, &str)],
    encoding: Encoding,
) -> Checked {
    todo!()
}
