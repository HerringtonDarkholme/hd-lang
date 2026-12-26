//! The linter's policy (`selfhost/src/lint/jobs.hd`), an hd program that
//! `hd lint` runs, and the compiler's half of its jobs. The front stage finds
//! what there is to report in each module it checks
//! (`hd_driver::Packages::lints`); this program says which of it is reported,
//! and how. The rules, their messages and the policy are hd's.

use std::sync::{Mutex, PoisonError};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_diag::{DiagBuf, Severity};
use hd_driver::Output;
use hd_project::{LintNames, LintTable};

use crate::selfhost::start_linter;
use crate::stage_jobs::Jobs;

/// The jobs, by their number (`jobs.hd`).
const POLICY: u8 = 0;
const SELECT: u8 = 1;
const LINKS: u8 = 2;

/// A level as the program numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    Allow = 1,
    Warn = 2,
    Deny = 3,
}

/// One linter for the packages of a command, and the command's levels.
pub(crate) struct Linter {
    jobs: Mutex<Jobs>,
    /// The program's bytes, which its verdicts depend on.
    program: Hash128,
    /// The `--allow`, `--warn` and `--deny` names, as written.
    levels: Vec<(String, Level)>,
}

/// The levels of one package, as the program gave them.
pub(crate) struct Policy {
    levels: Vec<u8>,
    /// No lint can report.
    pub all_allow: bool,
    /// `broken-doc-link` cannot.
    pub allows_links: bool,
}

/// Why there is no policy.
pub(crate) struct PolicyError {
    /// The line of the manifest at fault, or none for the command's levels
    /// and for a linter that failed.
    pub line: Option<usize>,
    pub message: String,
}

/// Why a selection failed.
pub(crate) enum Refused {
    /// Invalid `# lint-allow:` comments: each one's file, line and message.
    Allows(Vec<(usize, usize, String)>),
    /// The linter is not there, or it failed.
    Stage(String),
}

fn len(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn job(number: u8) -> Writer {
    let mut w = Writer::default();
    w.u8(number);
    w
}

/// What a job gives: its answer, or the errors of one it refuses.
type Answer = Result<Vec<u8>, Vec<u8>>;

impl Linter {
    pub(crate) fn new(levels: Vec<(String, Level)>) -> Linter {
        Linter {
            jobs: Mutex::new(Jobs::new("linter", start_linter)),
            program: hd_base::hash128(hd_stages::LINT),
            levels,
        }
    }

    pub(crate) fn levels(&self) -> &[(String, Level)] {
        &self.levels
    }

    fn run(&self, job: Writer) -> Result<Answer, String> {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        match jobs.run(job.bytes)? {
            [Some(answer), ..] => Ok(Ok(answer)),
            [None, Some(errors), ..] => Ok(Err(errors)),
            _ => Err(jobs.failed("it gave no column")),
        }
    }

    /// The answer of a job the program never refuses.
    fn answer(&self, job: Writer) -> Result<Vec<u8>, String> {
        self.run(job)?
            .map_err(|_| "the linter failed: it refused its job".to_owned())
    }

    /// What a stored report of this linter depends on besides the package.
    pub(crate) fn tag(&self, k: &mut hd_base::StableHasher) {
        k.hash(self.program);
        k.str(&format!("{:?}", self.levels));
    }

    /// The levels of a package whose `[lint]` table is `manifest`, with the
    /// command's over them.
    pub(crate) fn policy(&self, manifest: Option<&LintTable>) -> Result<Policy, PolicyError> {
        let failed = |message| PolicyError {
            line: None,
            message,
        };
        let mut w = job(POLICY);
        w.u8(u8::from(manifest.is_some()));
        if let Some(table) = manifest {
            w.u8(u8::from(table.table));
            w.u32(table.line);
            for names in [&table.allow, &table.warn, &table.deny] {
                write_names(&mut w, names.as_ref());
            }
        }
        w.len_of(&self.levels);
        for (name, level) in &self.levels {
            w.str(name);
            w.u8(*level as u8);
        }
        match self.run(w).map_err(failed)? {
            Ok(answer) => {
                let mut r = Reader::new(&answer);
                let levels = r.blob().to_vec();
                let [all_allow, allows_links] = [r.u8() == 1, r.u8() == 1];
                whole(&r).map_err(failed)?;
                Ok(Policy {
                    levels,
                    all_allow,
                    allows_links,
                })
            }
            Err(errors) => {
                let mut r = Reader::new(&errors);
                let line = r.u32() as usize;
                Err(PolicyError {
                    line: (line > 0).then_some(line),
                    message: r.str().to_owned(),
                })
            }
        }
    }

    /// The findings of `out` that `policy` keeps, at its levels:
    /// those its `# lint-allow:` comments do not cover. Only the comments of
    /// the `selected` files are read.
    ///
    /// cost: one copy of each selected text, and what `jobs.hd` states.
    pub(crate) fn select(
        &self,
        policy: &Policy,
        out: &Output,
        selected: &[bool],
    ) -> Result<DiagBuf, Refused> {
        let mut w = job(SELECT);
        w.blob(&policy.levels);
        let texts: Vec<_> = (selected.iter().enumerate())
            .filter(|(_, selected)| **selected)
            .filter_map(|(file, _)| Some((file, out.texts.get(file)?)))
            .collect();
        w.len_of(&texts);
        for (file, text) in texts {
            w.u32(len(file));
            w.str(text);
        }
        let findings = &out.analysis_diags;
        w.u32(len(findings.len()));
        for (code, span) in findings.code.iter().zip(&findings.primary) {
            w.str(code.as_str());
            w.u32(span.file.raw());
            w.u32(span.lo);
            w.u32(span.hi);
        }
        let verdicts = match self.run(w).map_err(Refused::Stage)? {
            Ok(verdicts) => verdicts,
            Err(errors) => {
                let mut r = Reader::new(&errors);
                let list = (0..r.count())
                    .map(|_| (r.u32() as usize, r.u32() as usize, r.str().to_owned()))
                    .collect();
                whole(&r).map_err(Refused::Stage)?;
                return Err(Refused::Allows(list));
            }
        };
        if verdicts.len() != findings.len() {
            return Err(Refused::Stage(
                "the linter failed: its verdicts are not its findings'".to_owned(),
            ));
        }
        let mut kept = DiagBuf::default();
        for (row, verdict) in verdicts.into_iter().enumerate() {
            let Some(severity) = severity(verdict) else {
                continue;
            };
            kept.append_row(findings, row);
            if let Some(last) = kept.severity.last_mut() {
                *last = severity;
            }
        }
        Ok(kept)
    }

    /// The severity and message of each broken documentation link, a name
    /// and whether its item is private.
    pub(crate) fn links(
        &self,
        policy: &Policy,
        broken: &[(&str, bool)],
    ) -> Result<Vec<Option<(Severity, String)>>, String> {
        if broken.is_empty() {
            return Ok(Vec::new());
        }
        let mut w = job(LINKS);
        w.blob(&policy.levels);
        w.len_of(broken);
        for (name, private) in broken {
            w.str(name);
            w.u8(u8::from(*private));
        }
        let answer = self.answer(w)?;
        let mut r = Reader::new(&answer);
        let found = broken
            .iter()
            .map(|_| severity(r.u8()).map(|severity| (severity, r.str().to_owned())))
            .collect();
        whole(&r)?;
        Ok(found)
    }
}

/// An answer read to its end, and no further.
fn whole(r: &Reader<'_>) -> Result<(), String> {
    if r.ok() && r.at_end() {
        Ok(())
    } else {
        Err("the linter failed: it gave a malformed answer".to_owned())
    }
}

fn severity(verdict: u8) -> Option<Severity> {
    match verdict {
        0 => None,
        1 => Some(Severity::Warning),
        _ => Some(Severity::Error),
    }
}

fn write_names(w: &mut Writer, names: Option<&LintNames>) {
    w.u8(u8::from(names.is_some()));
    let Some(names) = names else { return };
    w.u32(names.line);
    w.u8(u8::from(names.names.is_some()));
    if let Some(names) = &names.names {
        w.len_of(names);
        for name in names {
            w.str(name);
        }
    }
}

#[cfg(test)]
#[path = "linter_tests.rs"]
mod tests;
