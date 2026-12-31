//! Runs the stage cases on the program that knows them
//! (`selfhost/src/cases`, `selfhost/src/bin/cases_stage.hd`), each in an
//! instance of its own, and answers what it asks: the files of a crate's
//! `tests/`, what a build is, and what its program does.
//!
//! cost: one instance per case, about 1 ms, on one Node process per thread,
//! one request per baseline, and one or two per view.

use std::path::{Path, PathBuf};

use hd_stages::testing::CASES;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Build, Native, Program, answers, builds};
use crate::{jobs, runner};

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
    Program {
        text: &'a str,
    },
    Show {
        text: &'a str,
        view: &'a str,
    },
}

/// What the program asks beside files while a job runs.
#[derive(Deserialize)]
enum Ask {
    Built {
        goal: builds::Goal,
        build: Build,
        program: Box<Program>,
    },
    Module {
        goal: builds::Goal,
        build: Build,
        program: Box<Program>,
        asked: Vec<answers::Asked>,
    },
    Code {
        goal: builds::Goal,
        build: Build,
        program: Box<Program>,
    },
    Bodies {
        goal: builds::Goal,
        build: Build,
        program: Box<Program>,
    },
    Run {
        goal: builds::Goal,
        build: Build,
        program: Box<Program>,
        chosen: Option<String>,
    },
}

pub(super) fn program(text: &str) -> Result<Program, String> {
    jobs::alone::<Result<_, _>>(&Job::Program { text })?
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
    let _kept = keeps.then(|| builds::shared_store().inner().keep());
    let report = run(tests, native, bless, &paths, only.is_none()).unwrap_or_else(|why| why);
    assert!(report.is_empty(), "in {}:\n{report}", tests.display());
}

/// The cases to run of the suite `tests`.
fn planned(tests: &Path, native: Native, only: Option<&str>) -> Result<Vec<String>, String> {
    let plan = Job::Plan { only };
    let serve = &mut |request: &[u8]| serve(tests, native, request);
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
    let ask = |asked: &Job<'_>| {
        runner::job::<Result<Value, String>>(&CASES, asked, &mut |request| {
            serve(tests, native, request)
        })?
    };
    let threads = runner::threads(usize::MAX);
    let order: Vec<usize> = (0..paths.len()).collect();
    let ran = runner::beside(threads, None, &order, |at| {
        let path = &paths[at];
        let job = Job::Run { path, bless };
        let did = runner::job(&CASES, &job, &mut |request| serve(tests, native, request));
        builds::forget();
        did.map_err(|why| format!("{path}: {why}"))
    });
    let finish = Job::Finish {
        ran: ran.into_iter().collect::<Result<_, _>>()?,
        whole,
        bless,
    };
    serde_json::from_value(ask(&finish)?).map_err(|e| e.to_string())
}

/// The answer to `request`: a file below `tests`, or a build. One that panics
/// fails its case, by name, and the run goes on.
fn serve(tests: &Path, native: Native, request: &[u8]) -> Vec<u8> {
    runner::serve(tests, request, &mut |ask| {
        runner::caught(|| match ask {
            Ask::Built {
                goal,
                build,
                program,
            } => Some(answers::built(goal, &program, build)),
            Ask::Module {
                goal,
                build,
                program,
                asked,
            } => Some(answers::module(goal, &program, build, &asked)),
            Ask::Code {
                goal,
                build,
                program,
            } => builds::build(goal, &program, build).wasm.clone(),
            Ask::Bodies {
                goal,
                build,
                program,
            } => Some(answers::bodies(goal, &program, build)),
            Ask::Run {
                goal,
                build,
                program,
                chosen,
            } => Some(answers::ran(
                goal,
                &program,
                build,
                native,
                chosen.as_deref(),
            )),
        })
    })
}

/// The view `view` of the first build of the case that `text` writes.
///
/// # Errors
/// Why there is none.
pub fn show(text: &str, view: &str) -> Result<String, String> {
    // No engine: only a view of what a program does runs one.
    let native: Native = |_, _| Err("no engine".into());
    let ask = &mut |request: &[u8]| serve(Path::new(""), native, request);
    let shown = runner::job::<Result<_, String>>(&CASES, &Job::Show { text, view }, ask);
    builds::forget();
    shown?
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
