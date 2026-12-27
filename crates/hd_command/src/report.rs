//! How `hd` reports: the diagnostic records of `hd_driver::diagnostics`,
//! which the playground shares, written as text or JSON lines to the
//! command's stream, and the JSON summary (`cli.json.summary.*`). An hd
//! program words them, `selfhost/src/diag`; this side sends it the records
//! and picks the stream.

use std::sync::{Mutex, PoisonError};

use hd_base::wire::Writer;
use hd_driver::diagnostics::encode;
pub(crate) use hd_driver::diagnostics::{Diag, Edit, Fix, from_output, quote};
use hd_run::RawFrame;

use crate::asked::build::put_sections;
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
const FRAMES: u8 = 2;
const NAMES: u8 = 3;
#[cfg(feature = "wasmtime")]
const DEFINED: u8 = 4;

/// The sections that name a panic's frames.
const LINE_TABLE: [&str; 2] = ["hd.lines", "hd.positions"];
/// The sections that name functions.
pub(crate) const FUNCTION_NAMES: [&str; 3] = ["name", "hd.names", "hd.positions"];

/// The program that words this command's report, `selfhost/src/diag`,
/// started by the first thing to report.
static WORDS: Mutex<Jobs> = Mutex::new(Jobs::new("reporter", crate::selfhost::start_reporter));

/// The text of `job`. `hd` that cannot run the program still says what is
/// wrong, on standard error and in `plain` words, and why they are plain.
///
/// cost: the text, and [`Jobs::run`]'s: the first job loads an image.
fn told(job: Writer, plain: impl FnOnce() -> String) -> String {
    let text = answer(job).and_then(|text| String::from_utf8(text).map_err(|e| e.to_string()));
    text.unwrap_or_else(|why| {
        eprintln!("{}error: {why}", plain());
        String::new()
    })
}

/// What the program gives for `job`.
fn answer(job: Writer) -> Result<Vec<u8>, String> {
    let mut jobs = WORDS.lock().unwrap_or_else(PoisonError::into_inner);
    let [answer, ..] = jobs.run(job.bytes)?;
    answer.ok_or_else(|| jobs.failed("it gave no answer"))
}

/// Names each function of `wasm` in its `name` section
/// (`selfhost/src/diag/function_names.hd`), one of `names` by that, and
/// another by the module's sections `naming`.
///
/// cost: the names, and those sections, once each way.
pub(crate) fn name_functions(
    wasm: &mut Vec<u8>,
    naming: &[&str],
    names: &[(u32, &str)],
) -> Result<(), String> {
    let mut job = job(NAMES);
    // Its imports and its functions' types.
    let sections = hd_run::sections_of(wasm, &[2, 3], naming)?;
    put_sections(&mut job, &sections);
    job.len_of(names);
    for (index, name) in names {
        job.u32(*index);
        job.str(name);
    }
    let section = answer(job)?;
    hd_run::cut_section(wasm, "name");
    wasm.extend(section);
    Ok(())
}

/// The names of the functions with a body in `wasm`, or in the metadata of a
/// native image, each by its place among them, as an engine's profiler knows
/// them.
///
/// cost: the sections that name functions, once each way.
#[cfg(feature = "wasmtime")]
pub(crate) fn defined_names(wasm: &[u8]) -> Result<hd_base::HashMap<u32, String>, String> {
    let mut job = job(DEFINED);
    put_sections(&mut job, &hd_run::sections_of(wasm, &[2], &FUNCTION_NAMES)?);
    let answer = answer(job)?;
    let mut r = hd_base::wire::Reader::new(&answer);
    let names = (0..r.count())
        .map(|_| (r.u32(), r.str().to_owned()))
        .collect();
    crate::asked::whole(&r)?;
    Ok(names)
}

fn job(kind: u8) -> Writer {
    let mut job = Writer::default();
    job.u8(kind);
    job
}

/// What names the frames of a panic in `wasm`, whose line table is in it
/// or, in part, in the section `beside` it (`line_table` of
/// `selfhost/src/diag/line_table.hd`).
///
/// cost: those sections, once.
pub(crate) fn line_table(wasm: &[u8], beside: &[u8]) -> Result<Vec<u8>, String> {
    let mut sections = hd_run::line_sections(wasm, &LINE_TABLE)?;
    let beside = [b"\0asm\x01\0\0\0", beside].concat();
    sections.extend(hd_run::line_sections(&beside, &LINE_TABLE)?);
    let mut table = Writer::default();
    put_sections(&mut table, &sections);
    Ok(table.bytes)
}

/// The lines of a program's panic, from the positions in its module; none for
/// a module without them.
pub(crate) fn frame_lines(wasm: &[u8], trap: &[RawFrame]) -> String {
    let table = match line_table(wasm, &[]) {
        Ok(table) if !trap.is_empty() => table,
        _ => return String::new(),
    };
    let mut frames = job(FRAMES);
    frames.bytes.extend(table);
    frames.len_of(trap);
    for (function, offset) in trap {
        frames.u32(*function);
        frames.u32(*offset);
    }
    told(frames, String::new)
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

/// The counts of a JSON summary (`cli.json.summary.common-fields`).
pub(crate) struct Summary {
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
    /// The passed, failed and ignored tests.
    pub(crate) tests: [usize; 3],
    pub(crate) status: u8,
}

impl Summary {
    /// Its JSON line.
    pub(crate) fn line(&self) -> String {
        let mut summary = job(SUMMARY);
        summary.u64(self.errors as u64);
        summary.u64(self.warnings as u64);
        for n in self.tests {
            summary.u64(n as u64);
        }
        summary.u8(self.status);
        told(summary, String::new)
    }
}

/// Where a program that ran writes how it ended, on standard error, whose
/// standard output is its own (`cli.json.run.program`): text lines, or with
/// `--format json` JSON lines (`cli.json.run`).
pub(crate) struct Reporter {
    pub(crate) json: bool,
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
}

impl Reporter {
    pub(crate) fn stderr(json: bool) -> Reporter {
        Reporter {
            json,
            errors: 0,
            warnings: 0,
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
        eprint!("{}", lines(ds, self.json));
        errors > 0
    }

    /// An error with no code, such as a rejected command line, and the end
    /// of the command with status 101 (`cli.exit.hd-failure`).
    pub(crate) fn fail(&mut self, message: &str) -> std::process::ExitCode {
        self.diag(&Diag::error(None, message));
        self.finish(crate::HD_FAILURE)
    }

    /// The end of a durable run that is refused (`cli.resume.refused`).
    pub(crate) fn refuse(&mut self, message: &str) -> std::process::ExitCode {
        self.diag(&Diag::error(None, message));
        self.finish(1)
    }

    /// The end of the command: in JSON mode its summary
    /// (`cli.json.summary.command-result`), then `status`.
    pub(crate) fn finish(&mut self, status: u8) -> std::process::ExitCode {
        if self.json {
            let summary = Summary {
                errors: self.errors,
                warnings: self.warnings,
                tests: [0; 3],
                status,
            };
            eprint!("{}", summary.line());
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
