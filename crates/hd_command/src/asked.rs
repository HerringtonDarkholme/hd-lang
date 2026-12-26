//! What a command of the program `hd` asks of the driver, which is in Rust
//! until pieces 15 to 17 of #3384 are done (`selfhost/src/command/compile.hd`
//! says what each job holds). Each job is a command's whole compile. The
//! program reads the command line and words the report.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::{Diag, encode};
use hd_project::SourceSet as _;

use crate::check_cmd::{self, Options};
use crate::linter::{Level, Linter};
use crate::{disk, stdlib, test_cmd};

pub(crate) mod build;
mod durable;
pub(crate) mod run;

/// The answer to `job`, or why it has none.
pub(crate) fn answer(job: &[u8]) -> Result<Vec<u8>, String> {
    static READY: OnceLock<Result<(), String>> = OnceLock::new();
    READY
        .get_or_init(|| crate::cache_cap().and_then(|_| crate::selfhost::install()))
        .clone()?;
    let mut r = Reader::new(job);
    let answer = match r.str() {
        "check" => check(&mut r),
        "files" => files(&mut r),
        "fixed" => fixed(&mut r),
        "tests" => test_cmd::load(&mut r),
        "test build" => test_cmd::build(&mut r),
        "test run" => test_cmd::run(&mut r),
        "tested" => test_cmd::tested(&mut r),
        "test source" => test_cmd::source(&mut r),
        "programs" => build::programs(&mut r),
        "single" => build::single(&mut r),
        "module" => build::module(&mut r),
        "package" => build::package(&mut r),
        "write" => build::write(&mut r),
        "native" => build::native(&mut r),
        "prebuilt" => build::prebuilt(&mut r),
        "libraries" => build::libraries(&mut r),
        "digest" => build::digest(&mut r),
        "exec" => run::exec(&mut r),
        "runs" => durable::list(&mut r),
        "cancel" => durable::cancel(&mut r),
        "providers" => durable::providers(&mut r),
        "resume" => durable::resume(&mut r),
        kind => Err(format!("the compiler has no job `{kind}`")),
    };
    // A std that cannot be read fails the command, whatever it found.
    let unread = stdlib::errors();
    if unread.is_empty() {
        answer
    } else {
        Err(unread.join("\n"))
    }
}

/// The program and this side are of one build, so a job that does not read
/// whole is a bug of `hd`.
pub(crate) fn whole(r: &Reader<'_>) -> Result<(), String> {
    if r.ok() && r.at_end() {
        return Ok(());
    }
    Err("a malformed job for the compiler".to_owned())
}

fn check(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let file = text(r).map(Into::into);
    let packages = (0..r.count()).map(|_| r.str().to_owned()).collect();
    let (tests, all) = (r.u8() == 1, r.u8() == 1);
    let settings = settings(r);
    let levels = levels(r)?;
    whole(r)?;
    settings.set()?;
    let (diags, checked) = check_cmd::checked(&Options {
        file,
        packages,
        tests,
        all,
        lint: linter(levels)?,
    });
    let mut out = Writer::default();
    out.u64(checked as u64);
    out.bytes.extend(encode(&diags));
    Ok(out.bytes)
}

/// The `--target` and `--jobs` of a command line.
pub(crate) struct Settings<'a> {
    target: Option<&'a str>,
    jobs: u64,
}

pub(crate) fn settings<'a>(r: &mut Reader<'a>) -> Settings<'a> {
    Settings {
        target: text(r),
        jobs: r.u64(),
    }
}

impl Settings<'_> {
    pub(crate) fn set(&self) -> Result<(), String> {
        if let Some(target) = self.target {
            crate::set_target(crate::parse_target(target)?);
        }
        if self.jobs > 0 {
            crate::set_jobs(usize::try_from(self.jobs).unwrap_or(usize::MAX));
        }
        Ok(())
    }
}

fn text<'a>(r: &mut Reader<'a>) -> Option<&'a str> {
    (r.u8() == 1).then(|| r.str())
}

/// The levels of `hd lint`; none for `hd check`.
fn levels(r: &mut Reader<'_>) -> Result<Option<Vec<(String, Level)>>, String> {
    if r.u8() == 0 {
        return Ok(None);
    }
    (0..r.count())
        .map(|_| {
            let name = r.str().to_owned();
            let level = match r.u8() {
                1 => Level::Allow,
                2 => Level::Warn,
                3 => Level::Deny,
                _ => return Err("a malformed lint level".to_owned()),
            };
            Ok((name, level))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// The command's linter, which its jobs share.
fn linter(levels: Option<Vec<(String, Level)>>) -> Result<Option<Arc<Linter>>, String> {
    static LINTER: Mutex<Option<Arc<Linter>>> = Mutex::new(None);
    let Some(levels) = levels else {
        return Ok(None);
    };
    let mut kept = LINTER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(linter) = kept.as_ref().filter(|l| l.levels() == levels) {
        return Ok(Some(Arc::clone(linter)));
    }
    let named = !levels.is_empty();
    let linter = Arc::new(Linter::new(levels));
    // A wrong name is an error before any package is read. A package's own
    // levels are read with it.
    if named && let Err(error) = linter.policy(None) {
        return Err(error.message);
    }
    Ok(Some(Arc::clone(kept.insert(linter))))
}

/// The files that `hd COMMAND --fix` may change, in the order of the names
/// that reports give them. A capability fix inserts a grant into `hd.toml`,
/// which is no source, so it is never parsed as hd.
fn files(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let command = r.str();
    whole(r)?;
    let found = disk::targets(&[])?;
    if found.workspace.is_some() {
        return Err(format!(
            "`hd {command} --fix` works on one package, and this is a workspace root; run it in a member's directory"
        ));
    }
    let root = found.package.ok_or_else(|| crate::no_package(command))?;
    let sources = disk::load_package(&root)?.sources;
    let mut files: Vec<(String, String, std::path::PathBuf)> = sources
        .list()
        .into_iter()
        .map(|e| {
            (
                sources.display(&e.path),
                e.path.clone(),
                sources.disk_path(&e.path),
            )
        })
        .collect();
    let manifest = "hd.toml".to_owned();
    files.push((manifest.clone(), manifest, root.join("hd.toml")));
    files.sort_stable();
    let mut out = Writer::default();
    out.len_of(&files);
    for (shown, listed, path) in &files {
        out.str(shown);
        out.str(listed);
        out.str(&path.to_string_lossy());
    }
    Ok(out.bytes)
}

fn fixed(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let levels = levels(r)?;
    let texts: Vec<(&str, &str)> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    let lint = linter(levels)?;
    let root = disk::targets(&[])?.package.ok_or("the package is gone")?;
    // What the package grants and requires is of the manifest as fixed.
    let manifest = texts.iter().find(|(listed, _)| *listed == "hd.toml");
    let diags = match disk::load_package_with(&root, manifest.map(|&(_, text)| text)) {
        Ok(mut program) => {
            for (listed, text) in &texts {
                program.sources.set_text(listed, text);
            }
            check_cmd::fix_package(program, lint)
        }
        Err(e) => vec![Diag::error(None, &e)],
    };
    Ok(encode(&diags))
}
