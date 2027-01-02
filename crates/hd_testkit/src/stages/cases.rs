//! Runs the stage cases on the program that knows them
//! (`selfhost/src/cases`, `selfhost/src/bin/cases_stage.hd`), each in an
//! instance of its own, and answers what it asks: the files of a crate's
//! `tests/`, and runs of the driver ([`Drives`]).
//!
//! cost: one instance per case, about 1 ms, on one Node process per thread,
//! one request per baseline, and one or two per view.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_driver::{Counters, Host};
use hd_stages::testing::CASES;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Native;
use super::drives::{self, Drives};
use crate::runner;

#[derive(Serialize)]
enum Job<'a> {
    Plan {
        only: Option<&'a str>,
    },
    Run {
        path: &'a str,
        bless: bool,
    },
    Finish {
        ran: Vec<Value>,
        whole: bool,
        bless: bool,
    },
    Show {
        text: &'a str,
        view: &'a str,
    },
    Build {
        of: &'a Wanted<'a>,
    },
    Reasons {
        folder: Option<&'a str>,
    },
    Checks,
    Check {
        name: &'a str,
    },
}

/// What a test in Rust builds (`Wanted` of `selfhost/src/cases/wanted.hd`).
#[derive(Serialize, Default)]
pub struct Wanted<'a> {
    /// Each file of the package by its path: the program is `main.hd`, or else the
    /// first.
    pub files: &'a [(&'a str, &'a str)],
    /// In the words of a case's `@build`.
    pub build: &'a str,
    pub goal: Goal,
    /// The host traits that the package's manifest declares.
    pub hosts: &'a [&'a str],
    /// The paths of the host traits of a runtime profile; of no profile without.
    pub profile: &'a [&'a str],
    /// Whether a checked build reports its counts, and what the report names
    /// `main.hd`.
    pub report: bool,
    pub label: &'a str,
    /// Whether the module has the lines of its panics, as one that a host runs does.
    pub positions: bool,
    /// `wasm32` if empty, or `wasm64` or `native`.
    pub wasm_target: &'a str,
}

/// What it is built for (`For` of `selfhost/src/cases/wanted.hd`).
#[derive(Serialize, Default)]
pub enum Goal {
    /// The program of `main`.
    #[default]
    Program,
    /// What `hd check` says of it.
    Check,
    /// The module of the input `number` of a session, whose files are those of the
    /// inputs to it, with those from `from` on. Those of `failed` did not end well.
    Input {
        from: u32,
        number: u32,
        failed: Vec<u32>,
    },
    /// The engine that gives the cases of properties their values.
    Engine,
}

/// What such a build gives.
pub struct Built {
    /// Each report, as `CODE: MESSAGE`.
    pub reports: Vec<String>,
    pub wasm: Option<Vec<u8>>,
    /// What an input leaves for the next one.
    pub delta: Option<Arc<[u8]>>,
    /// How much of it the store had.
    pub counters: Counters,
    pub did: Did,
}

impl Built {
    /// Its module.
    ///
    /// # Panics
    /// The build reports something.
    #[must_use]
    pub fn module(self) -> Vec<u8> {
        assert!(self.reports.is_empty(), "{}", self.reports.join("\n"));
        self.wasm.expect("a module")
    }
}

/// What a build did, by name.
#[derive(Deserialize)]
pub struct Did {
    pub modules_checked: Vec<String>,
    pub bodies_owned: Vec<String>,
    pub units_emitted: Vec<String>,
}

/// Builds `of` on `host`, whose sources it does not read, after the inputs of a
/// session that left `deltas`.
///
/// # Panics
/// The driver gives no answer that reads.
#[must_use]
pub fn build(host: &Host<'_>, deltas: &[Arc<[u8]>], of: &Wanted<'_>) -> Built {
    built(Drives::on(host, deltas), of).unwrap_or_else(|why| panic!("{why}"))
}

/// What [`build`] gives of a job's answer.
type Answered = (u32, Vec<String>, u32, u32, Did);

fn built(mut drives: Drives<'_>, of: &Wanted<'_>) -> Result<Built, String> {
    let (run, reports, wasm, delta, did) =
        runner::job::<Result<Answered, String>>(&CASES, &Job::Build { of }, &mut |request| {
            drives.serve(Path::new(""), no_engine, request)
        })??;
    let run = run as usize;
    let blob = |id| (id != 0).then(|| drives.blob(run, id)).transpose();
    Ok(Built {
        reports,
        wasm: blob(wasm)?.map(|wasm| wasm.to_vec()),
        delta: blob(delta)?,
        counters: drives.counters(run)?,
        did,
    })
}

/// The module that `of` builds over the store of the stage cases.
///
/// # Panics
/// The build reports something.
#[must_use]
pub fn module(of: &Wanted<'_>) -> Vec<u8> {
    let built = built(Drives::default(), of);
    built.unwrap_or_else(|why| panic!("{why}")).module()
}

/// The module of the program `text` built as `build` says, in the words of a
/// case's `@build`.
///
/// # Errors
/// The build reports something, or writes no Wasm: what it reports.
pub fn program_wasm(text: &str, build: &str) -> Result<Vec<u8>, String> {
    let of = Wanted {
        files: &[("main.hd", text)],
        build,
        ..Wanted::default()
    };
    let made = built(Drives::default(), &of)?;
    let why = made.reports.join("\n");
    made.wasm.filter(|_| why.is_empty()).ok_or(why)
}

/// Only a case of a `native` build runs on the engine that its caller gives.
fn no_engine(_: &[u8], _: Option<&str>) -> Result<super::node_host::Ran, String> {
    Err("no engine".into())
}

/// Does the checks of whole runs of the driver (`selfhost/src/checks`), whose
/// programs are below `tests`. `HD_CHECK_ONLY` does those whose names have its
/// text, and `HD_TEST_JOBS` caps the threads.
///
/// # Panics
/// A check does not hold, or `HD_CHECK_ONLY` names none.
pub fn run_checks(tests: &Path) {
    let ask = |job: &Job<'_>| {
        let mut drives = Drives::default();
        runner::job::<Value>(&CASES, job, &mut |request| {
            drives.serve(tests, no_engine, request)
        })
    };
    let names = ask(&Job::Checks).expect("the checks");
    let mut names: Vec<String> = serde_json::from_value(names).expect("their names");
    if let Ok(only) = std::env::var("HD_CHECK_ONLY") {
        names.retain(|name| name.contains(&only));
    }
    assert!(!names.is_empty(), "no check to do");
    let order: Vec<usize> = (0..names.len()).collect();
    let did = runner::beside(runner::threads(usize::MAX), None, &order, |at| {
        ask(&Job::Check { name: &names[at] }).err()
    });
    let failed: Vec<String> = (names.iter().zip(did))
        .filter_map(|(name, why)| Some(format!("{name}: {}", why?)))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Runs every case of the suite whose folder is `tests`: the `.hd`
/// files below its `cases`, whose baselines are below its `baselines`.
/// The programs of `native` builds run on `native`. `HD_BLESS=1` writes the
/// baselines, `HD_STAGE_ONLY` runs the cases whose paths start with one of its
/// prefixes, and `HD_TEST_JOBS` caps the threads.
///
/// `suites` are the folders that `HD_STAGE_ONLY` may name a case of. A suite
/// that has none of those passes, when another one has.
///
/// A run of the cases that `HD_STAGE_ONLY` names starts from what the last such
/// runs stored ([`crate::Entries::keep`]), and any other from nothing.
///
/// # Panics
/// A case fails, or `HD_STAGE_ONLY` names no case of `suites`.
pub fn run_dir(tests: &Path, suites: &[PathBuf], native: Native) {
    let bless = std::env::var("HD_BLESS").is_ok_and(|bless| bless == "1");
    let only = std::env::var("HD_STAGE_ONLY").ok();
    let paths = planned(tests, native, only.as_deref()).unwrap_or_else(|why| panic!("{why}"));
    if let Some(only) = only.as_deref().filter(|_| paths.is_empty()) {
        let has = |suite: &PathBuf| planned(suite, native, Some(only)).is_ok_and(|c| !c.is_empty());
        assert!(
            suites.iter().any(has),
            "HD_STAGE_ONLY={only} selects no case"
        );
        return;
    }
    let keeps = only.is_some() && crate::may_keep();
    let _kept = keeps.then(|| drives::shared_store().inner().keep());
    let report = run(tests, native, bless, &paths, only.is_none()).unwrap_or_else(|why| why);
    assert!(report.is_empty(), "in {}:\n{report}", tests.display());
}

/// The cases to run of the suite `tests`.
fn planned(tests: &Path, native: Native, only: Option<&str>) -> Result<Vec<String>, String> {
    let plan = Job::Plan { only };
    let mut drives = Drives::default();
    let serve = &mut |request: &[u8]| drives.serve(tests, native, request);
    runner::job::<Result<_, String>>(&CASES, &plan, serve)?
}

/// What is wrong with the cases at `paths`, empty for nothing. They are the
/// `whole` suite or some of it. A program that ends early is an error of the
/// whole run, so no baseline is taken for one that no case has.
fn run(
    tests: &Path,
    native: Native,
    bless: bool,
    paths: &[String],
    whole: bool,
) -> Result<String, String> {
    let threads = runner::threads(usize::MAX);
    let order: Vec<usize> = (0..paths.len()).collect();
    let ran = runner::beside(threads, None, &order, |at| {
        let path = &paths[at];
        let job = Job::Run { path, bless };
        let mut drives = Drives::default();
        let serve = &mut |request: &[u8]| drives.serve(tests, native, request);
        runner::job(&CASES, &job, serve).map_err(|why| format!("{path}: {why}"))
    });
    let finish = Job::Finish {
        ran: ran.into_iter().collect::<Result<_, _>>()?,
        whole,
        bless,
    };
    let mut drives = Drives::default();
    let serve = &mut |request: &[u8]| drives.serve(tests, native, request);
    runner::job::<Result<_, String>>(&CASES, &finish, serve)?
}

/// Counts the operations of the benchmarks of the checkout `root` by reason
/// (`selfhost/src/cases/reasons.hd`), and writes the files of that below `folder`.
///
/// # Errors
/// Why it cannot.
pub fn count_reasons(root: &Path, folder: Option<&str>) -> Result<String, String> {
    let mut drives = Drives::default();
    let ask = &mut |request: &[u8]| drives.serve(root, no_engine, request);
    runner::job::<Result<_, String>>(&CASES, &Job::Reasons { folder }, ask)?
}

/// The view `view` of the first build of the case that `text` writes.
///
/// # Errors
/// Why there is none.
pub fn show(text: &str, view: &str) -> Result<String, String> {
    let mut drives = Drives::default();
    let ask = &mut |request: &[u8]| drives.serve(Path::new(""), no_engine, request);
    runner::job::<Result<_, String>>(&CASES, &Job::Show { text, view }, ask)?
}

#[cfg(test)]
mod tests {
    use super::planned;

    /// The program against real files and builds: what it does with
    /// them is `selfhost/src/cases/run.hd`'s to test.
    #[test]
    fn a_suite_is_blessed_compared_and_reported() {
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!("hd-stage-cases-{}", std::process::id()));
        let _cleanup = Cleanup(root.clone());
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        for case in ["cases/kept/one.hd", "cases/other/one.hd"] {
            write(case, include_str!("programs/one_token_dump.hd"));
        }
        write("cases/other/two.hd", "# @dump: fixed\n# é\n");
        let native: super::Native = |_, _| Err("no engine".into());
        let run = |bless, only: Option<&str>| {
            let paths = planned(&root, native, only)?;
            super::run(&root, native, bless, &paths, only.is_none())
        };
        let missing = run(false, None).unwrap();
        assert!(
            missing.contains("baselines/other/two.fixed does not exist"),
            "{missing}"
        );
        assert_eq!(run(true, None).unwrap(), "");
        assert_eq!(
            read("baselines/other/two.fixed"),
            "# Generated by HD_BLESS=1 from other/two.hd; do not edit.\nno fix-it\n"
        );
        assert_eq!(run(false, None).unwrap(), "");
        write("baselines/other/gone.fixed", "");
        assert_eq!(run(true, Some("kept/")).unwrap(), "");
        let orphan = run(false, None).unwrap();
        assert!(orphan.starts_with("baselines/other/gone.fixed has no case"));
        assert_eq!(run(true, None).unwrap(), "");
        assert!(!root.join("baselines/other/gone.fixed").exists());
        assert_eq!(run(false, Some("missing/")).unwrap(), "");

        // A build that panics fails its case, and the run goes on.
        write(
            "cases/a.hd",
            "# @dump: diagnostics\n# @build: std\n# @std-module: none.hd\n",
        );
        write("baselines/other/two.fixed", "");
        let report = run(false, None).unwrap();
        let panic = "cases/a.hd `diagnostics` at std: no std module `none.hd`";
        assert!(report.starts_with(panic), "{report}");
        assert!(report.contains("baselines/other/two.fixed differs"));
    }
}
