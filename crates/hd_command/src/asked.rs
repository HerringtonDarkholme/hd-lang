//! What a command of the program `hd` asks of the driver, which is in Rust
//! until pieces 15 to 17 of #3384 are done (`selfhost/src/command/compile.hd`
//! says what each job holds). Each job is a command's whole compile. The
//! program reads the command line and words the report.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;

use crate::check_cmd::{self, Options, Target};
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
        "tests" => test_cmd::load(&mut r),
        "test build" => test_cmd::build(&mut r),
        "test run" => test_cmd::run(&mut r),
        "tested" => test_cmd::tested(&mut r),
        "test source" => test_cmd::source(&mut r),
        "levels" => named(&mut r),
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

/// Checks the kept programs that the job names, with the texts it holds in
/// place of what is on disk.
fn check(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let targets: Vec<_> = (0..r.count())
        .map(|_| (build::number(r), text(r), text(r)))
        .collect();
    let (tests, all) = (r.u8() == 1, r.u8() == 1);
    let levels = levels(r)?;
    let written: Vec<(&str, &str)> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    // The check before may have entries that this one reads.
    crate::join_publishing();
    let targets = targets.into_iter().map(|(at, only, member)| {
        let mut program = disk::Program::clone(&*build::kept().program(at)?);
        for (listed, text) in &written {
            program.sources.set_text(listed, text);
        }
        Ok(Target {
            program,
            only: only.map(str::to_owned),
            member: member.map(str::to_owned),
        })
    });
    let targets = targets.collect::<Result<_, String>>()?;
    let lint = linter(levels);
    let (diags, checked) = check_cmd::checked(targets, &Options { tests, all, lint });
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

/// Whether the levels of the command name lints. A package's own levels are
/// read with it.
fn named(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let levels = levels(r)?;
    whole(r)?;
    if let Some(linter) = linter(levels) {
        linter.policy(None).map_err(|error| error.message)?;
    }
    Ok(Vec::new())
}

/// The command's linter, which its jobs share.
fn linter(levels: Option<Vec<(String, Level)>>) -> Option<Arc<Linter>> {
    static LINTER: Mutex<Option<Arc<Linter>>> = Mutex::new(None);
    let levels = levels?;
    let mut kept = LINTER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(linter) = kept.as_ref().filter(|l| l.levels() == levels) {
        return Some(Arc::clone(linter));
    }
    let linter = Arc::new(Linter::new(levels));
    Some(Arc::clone(kept.insert(linter)))
}
