//! How `hd` reports: the diagnostic records of `hd_driver::diagnostics`,
//! which the playground shares, written as text or JSON lines to the
//! command's stream, and the JSON summary (`cli.json.summary.*`). An hd
//! program words them, `selfhost/src/diag`; this side sends it the records
//! and picks the stream.

use std::sync::{Mutex, PoisonError};

use hd_base::wire::Writer;
use hd_driver::diagnostics::encode;
pub(crate) use hd_driver::diagnostics::{Diag, Edit, Fix, from_output, quote};

use crate::stage_jobs::Jobs;

/// Renames the files of diagnostics and their fix-its, as a package with
/// another source root names them on disk (`DiskSources::display`).
pub(crate) fn relocate(diags: &mut [Diag], display: impl Fn(&str) -> String) {
    for d in diags {
        if let Some(f) = &mut d.file {
            *f = display(f);
        }
        for label in &mut d.labels {
            if let Some(file) = &mut label.file {
                *file = display(file);
            }
        }
        for e in d.fixes.iter_mut().flat_map(|f| &mut f.edits) {
            e.file = display(&e.file);
        }
    }
}

/// The jobs of `selfhost/src/diag/jobs.hd`, which says what each holds.
const LINES: u8 = 0;
const SUMMARY: u8 = 1;
const CHECK: u8 = 2;
const FIX: u8 = 3;

/// The program that words this command's report, `selfhost/src/diag`,
/// started by the first thing to report.
static WORDS: Mutex<Jobs> = Mutex::new(reporter());

/// One such program. A fix has its own, since the checks it asks for may
/// report.
const fn reporter() -> Jobs {
    Jobs::new("reporter", crate::selfhost::start_reporter)
}

/// The text of `job`, and whether it says that an error is left.
///
/// cost: the text, and [`Jobs::serve`]'s: the first job loads an image.
fn words(
    jobs: &mut Jobs,
    job: Writer,
    answer: &mut dyn FnMut(&str) -> Vec<u8>,
) -> Result<(String, bool), String> {
    let [text, failed, ..] = jobs.serve(job.bytes, answer)?;
    let text = text.ok_or_else(|| jobs.failed("it gave no text"))?;
    let text = String::from_utf8(text).map_err(|e| jobs.failed(&e.to_string()))?;
    Ok((text, failed.is_some()))
}

/// The text of a job that asks nothing. `hd` that cannot run the program
/// still says what is wrong, on standard error and in `plain` words, and why
/// they are plain.
fn told(job: Writer, plain: impl FnOnce() -> String) -> String {
    let mut jobs = WORDS.lock().unwrap_or_else(PoisonError::into_inner);
    match words(&mut jobs, job, &mut |_| Vec::new()) {
        Ok((text, _)) => text,
        Err(why) => {
            eprintln!("{}error: {why}", plain());
            String::new()
        }
    }
}

fn job(kind: u8) -> Writer {
    let mut job = Writer::default();
    job.u8(kind);
    job
}

fn number(job: &mut Writer, value: Option<usize>) {
    job.u8(value.is_some().into());
    if let Some(value) = value {
        job.u64(value as u64);
    }
}

/// What the text of `d` says, for telling two texts apart: neither where its
/// spans end nor what its fix-its write.
pub(crate) fn said(d: &Diag) -> Vec<u8> {
    let mut d = d.clone();
    (d.end_line, d.end_column) = (None, None);
    for label in &mut d.labels {
        (label.end_line, label.end_column) = (None, None);
    }
    for fix in &mut d.fixes {
        fix.exact = false;
        fix.edits.clear();
    }
    encode(&[d])
}

/// The messages of `diags`, for a report that cannot be worded.
fn messages(diags: &[Diag]) -> String {
    let mut out = String::new();
    for d in diags {
        out.push_str(&d.message);
        out.push('\n');
    }
    out
}

/// The JSON lines of `diags`, or their text lines, each with its end.
///
/// cost: nothing for no diagnostic; else their text, once each way.
pub(crate) fn lines(diags: &[Diag], json: bool) -> String {
    if diags.is_empty() {
        return String::new();
    }
    let mut lines = job(LINES);
    lines.u8(json.into());
    lines.bytes.extend(encode(diags));
    told(lines, || messages(diags))
}

/// The text report of `hd check` and `hd lint` (`cli.check.*`): each
/// diagnostic, or `by_file` one line for each severity, file and code, and
/// no more after `max_errors` errors.
///
/// cost: nothing for no diagnostic, the common case of a warm check; else
/// their text, once each way.
pub(crate) fn check(diags: &[Diag], by_file: bool, max_errors: Option<usize>) -> String {
    if diags.is_empty() {
        return "check result: ok.\n".to_owned();
    }
    let mut check = job(CHECK);
    check.u8(by_file.into());
    number(&mut check, max_errors);
    check.bytes.extend(encode(diags));
    told(check, || messages(diags))
}

/// Fixes the package of `files`, each its shown name and text, for `hd check
/// --fix`, or with `lint` for `hd lint --fix`: what to print, and whether an
/// error is left. `package` answers the checks and the writes the fix asks
/// for.
///
/// cost: the texts and the report, once each way, and the checks.
pub(crate) fn fix(
    lint: bool,
    files: &[(String, String)],
    package: &mut dyn FnMut(&str) -> Vec<u8>,
) -> Result<(String, bool), String> {
    let mut fix = job(FIX);
    fix.u8(lint.into());
    fix.len_of(files);
    for (name, text) in files {
        fix.str(name);
        fix.str(text);
    }
    words(&mut reporter(), fix, package)
}

/// The counts of a JSON summary (`cli.json.summary.common-fields`).
#[derive(Default)]
pub(crate) struct Summary {
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
    /// The passed, failed and ignored tests, of every command but a check.
    pub(crate) tests: Option<[usize; 3]>,
    pub(crate) status: u8,
    /// Check/lint work count (`cli.json.summary.modules-checked`).
    pub(crate) modules_checked: Option<usize>,
}

impl Summary {
    /// The errors and warnings of `diags`, counted.
    pub(crate) fn of(diags: &[Diag]) -> Summary {
        let errors = diags.iter().filter(|d| d.is_error()).count();
        Summary {
            errors,
            warnings: diags.len() - errors,
            ..Summary::default()
        }
    }

    /// Its JSON line.
    pub(crate) fn line(&self) -> String {
        let mut summary = job(SUMMARY);
        summary.u64(self.errors as u64);
        summary.u64(self.warnings as u64);
        summary.u8(self.tests.is_some().into());
        for n in self.tests.iter().flatten() {
            summary.u64(*n as u64);
        }
        summary.u8(self.status);
        number(&mut summary, self.modules_checked);
        told(summary, String::new)
    }
}

/// Where a command writes its diagnostics and summary: text lines on
/// standard error, or with `--format json` JSON lines on standard output
/// (`cli.json.lines.build`) or, for `hd run` and `hd FILE`, standard error
/// (`cli.json.run`). Text mode writes no summary here; each command prints
/// its own.
pub(crate) struct Reporter {
    pub(crate) json: bool,
    to_stderr: bool,
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
}

impl Reporter {
    /// A reporter for `hd build`, `hd check` and `hd test`.
    pub(crate) fn stdout(json: bool) -> Reporter {
        Reporter {
            json,
            to_stderr: false,
            errors: 0,
            warnings: 0,
        }
    }

    /// A reporter for `hd run` and `hd FILE`, whose standard output is the
    /// program's (`cli.json.run.program`).
    pub(crate) fn stderr(json: bool) -> Reporter {
        Reporter {
            to_stderr: true,
            ..Reporter::stdout(json)
        }
    }

    /// Writes whole lines to the stream of this command's JSON; text always
    /// goes to standard error.
    fn write(&self, lines: &str) {
        if self.to_stderr || !self.json {
            eprint!("{lines}");
        } else {
            print!("{lines}");
        }
    }

    pub(crate) fn diag(&mut self, d: &Diag) {
        self.diags(std::slice::from_ref(d));
    }

    /// Each diagnostic in order; whether any is an error.
    pub(crate) fn diags(&mut self, ds: &[Diag]) -> bool {
        let errors = ds.iter().filter(|d| d.is_error()).count();
        self.errors += errors;
        self.warnings += ds.len() - errors;
        self.write(&lines(ds, self.json));
        errors > 0
    }

    /// A JSON line that is no diagnostic, such as a test object; nothing in
    /// text mode.
    pub(crate) fn json_line(&self, json: &str) {
        if self.json {
            self.write(&format!("{json}\n"));
        }
    }

    /// An error with no code, such as a rejected command line, and the end
    /// of the command with status 101 (`cli.exit.hd-failure`).
    pub(crate) fn fail(&mut self, message: &str) -> std::process::ExitCode {
        self.diag(&Diag::error(None, message));
        self.finish(crate::HD_FAILURE)
    }

    /// `fail` for a package command, whose error line in text mode names
    /// the command: `hd add: text is in [dependencies]; ...`.
    pub(crate) fn command_fail(&mut self, command: &str, message: &str) -> std::process::ExitCode {
        if self.json {
            return self.fail(message);
        }
        self.errors += 1;
        self.write(&format!("hd {command}: {message}\n"));
        self.finish(crate::HD_FAILURE)
    }

    /// The end of the command: in JSON mode its summary
    /// (`cli.json.summary.command-result`), then `status`.
    pub(crate) fn finish(&mut self, status: u8) -> std::process::ExitCode {
        self.finish_tests(status, 0, 0, 0)
    }

    /// `finish`, with the test counts of `hd test`.
    pub(crate) fn finish_tests(
        &mut self,
        status: u8,
        passed: usize,
        failed: usize,
        ignored: usize,
    ) -> std::process::ExitCode {
        if self.json {
            let summary = Summary {
                errors: self.errors,
                warnings: self.warnings,
                tests: Some([passed, failed, ignored]),
                status,
                modules_checked: None,
            };
            self.write(&summary.line());
        }
        std::process::ExitCode::from(status)
    }
}

/// Reads `--format VALUE` or `--format=VALUE` at `args[i]`: `Some(json)` and
/// how many words it took, or `None` when `args[i]` is another word.
pub(crate) fn format_flag(
    args: &[std::ffi::OsString],
    i: usize,
) -> Option<Result<(bool, usize), String>> {
    let text = args.get(i)?.to_string_lossy();
    let (value, used) = if text == "--format" {
        match args.get(i + 1) {
            Some(v) => (v.to_string_lossy().into_owned(), 2),
            None => return Some(Err("`--format` needs a value".to_owned())),
        }
    } else {
        (text.strip_prefix("--format=")?.to_owned(), 1)
    };
    Some(match value.as_str() {
        "json" => Ok((true, used)),
        "text" => Ok((false, used)),
        _ => Err(format!("`--format` takes `text` or `json`, not `{value}`")),
    })
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn relocation_updates_secondary_source_paths() {
        let mut diag = Diag::error(None, "overlap").at("src/a.hd", Some(1));
        diag.labels.push(hd_driver::diagnostics::Label {
            message: "other implementation".into(),
            file: Some("src/b.hd".into()),
            line: Some(3),
            column: Some(1),
            end_line: Some(4),
            end_column: Some(1),
        });
        let mut diags = vec![diag];
        relocate(&mut diags, |file| format!("member/{file}"));
        assert_eq!(diags[0].file.as_deref(), Some("member/src/a.hd"));
        assert_eq!(diags[0].labels[0].file.as_deref(), Some("member/src/b.hd"));
        assert_eq!(diags[0].labels[0].line, Some(3));
    }
}
