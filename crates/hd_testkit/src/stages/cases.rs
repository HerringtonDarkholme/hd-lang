//! Runs the stage cases on the program that knows them
//! (`selfhost/src/cases`, `selfhost/src/bin/cases_stage.hd`), each in an
//! instance of its own, and answers what it asks: the files of a crate's
//! `tests/`, what a build is, and what its program does.
//!
//! cost: one instance per case, about 1 ms, on one Node process per thread,
//! one request per baseline, and one or two per view.

use std::path::Path;

use hd_stages::testing::CASES;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Build, Case, Program, answers, builds};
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
    Parse {
        text: &'a str,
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
        build: Build,
        program: Box<Program>,
        asked: Vec<answers::Asked>,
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

/// A job that asks for nothing.
fn alone<T: DeserializeOwned>(asked: &Job<'_>) -> Result<T, String> {
    let ask = &mut |_: &[u8]| unreachable!("ruled out: it reads no suite");
    runner::job(&CASES, asked, ask)
}

/// The case that `text` writes. `selfhost/src/cases/case.hd` says what its
/// header may hold.
///
/// # Errors
/// Why it is none.
pub fn parse(text: &str) -> Result<Case, String> {
    alone::<Result<_, _>>(&Job::Parse { text })?
}

pub(super) fn program(text: &str) -> Result<Program, String> {
    alone::<Result<_, _>>(&Job::Program { text })?
}

/// Runs every case of the crate whose `tests` folder is `tests`: the `.hd`
/// files below its `cases`, whose baselines are below its `baselines`.
/// `HD_BLESS=1` writes the baselines, `HD_STAGE_ONLY` runs the cases whose
/// paths start with one of its prefixes, and `HD_TEST_JOBS` caps the threads.
///
/// # Panics
/// A case fails, or no case is chosen.
pub fn run_dir(tests: &Path) {
    let bless = std::env::var("HD_BLESS").is_ok_and(|bless| bless == "1");
    let only = std::env::var("HD_STAGE_ONLY").ok();
    let report = run(tests, bless, only.as_deref()).unwrap_or_else(|why| why);
    assert!(report.is_empty(), "in {}:\n{report}", tests.display());
}

/// What is wrong with the suite, empty for nothing. A program that ends
/// early is an error of the whole run, so no baseline is taken for one that
/// no case has.
fn run(tests: &Path, bless: bool, only: Option<&str>) -> Result<String, String> {
    let ask = |asked: &Job<'_>| {
        runner::job::<Result<Value, String>>(&CASES, asked, &mut |request| serve(tests, request))?
    };
    let paths: Vec<String> =
        serde_json::from_value(ask(&Job::Plan { only })?).map_err(|e| e.to_string())?;
    let threads = runner::threads(usize::MAX);
    let order: Vec<usize> = (0..paths.len()).collect();
    let ran = runner::beside(threads, None, &order, |at| {
        let path = &paths[at];
        let job = Job::Run { path, bless };
        let did = runner::job(&CASES, &job, &mut |request| serve(tests, request));
        builds::forget();
        did.map_err(|why| format!("{path}: {why}"))
    });
    let finish = Job::Finish {
        ran: ran.into_iter().collect::<Result<_, _>>()?,
        whole: only.is_none(),
        bless,
    };
    serde_json::from_value(ask(&finish)?).map_err(|e| e.to_string())
}

/// The answer to `request`: a file below `tests`, or a build. One that panics
/// fails its case, by name, and the run goes on.
fn serve(tests: &Path, request: &[u8]) -> Vec<u8> {
    runner::serve(tests, request, &mut |ask| {
        runner::caught(|| match ask {
            Ask::Built {
                goal,
                build,
                program,
            } => Some(answers::built(goal, &program, build)),
            Ask::Module {
                build,
                program,
                asked,
            } => Some(answers::module(&program, build, &asked)),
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
            } => Some(answers::ran(goal, &program, build, chosen.as_deref())),
        })
    })
}

/// The view `view` of the first build of the case that `text` writes.
///
/// # Errors
/// Why there is none.
pub fn show(text: &str, view: &str) -> Result<String, String> {
    let ask = &mut |request: &[u8]| serve(Path::new(""), request);
    let shown = runner::job::<Result<_, String>>(&CASES, &Job::Show { text, view }, ask);
    builds::forget();
    shown?
}

#[cfg(test)]
mod tests {
    use super::{Build, parse, run};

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
        let run = |bless, only| run(&root, bless, only);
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
        assert!(run(false, Some("missing/")).is_err());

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

    #[test]
    fn a_case_is_what_its_header_says() {
        let case = parse(
            "# @dump: stdout\n# @build: wasmtime release | tests\n# @target: wasm64\n# @fuel: 9\n\
             use dep.money\n# @dependency: money fetched\n# @file: src/lib.hd\npub x := 1\n",
        )
        .expect("a case");
        assert_eq!(case.dumps, ["stdout"]);
        let release = Build {
            target: hd_driver::EngineTarget::Wasmtime,
            release: true,
            ..Build::default()
        };
        let tests = Build {
            tests: true,
            ..Build::default()
        };
        assert_eq!(
            case.builds,
            [
                ("wasmtime release".to_owned(), release),
                ("tests".to_owned(), tests)
            ]
        );
        assert_eq!(case.program.wasm_target, hd_driver::WasmTarget::Wasm64);
        assert_eq!(case.program.fuel, Some(9));
        let [money] = &case.program.deps[..] else {
            panic!("one dependency");
        };
        assert!(money.fetched && money.key == "money");
        assert_eq!(
            hd_project::SourceSet::read(&money.sources, "src/lib.hd").as_deref(),
            Some(&b"pub x := 1\n"[..])
        );
        let own = parse("# @dump: stdout\n# @profile: tick\n").expect("a case");
        assert_eq!(
            own.program.profile,
            Some(vec![
                "std.console.Console".to_owned(),
                "app.main.Tick".to_owned()
            ])
        );
        assert!(parse("# @dump: typo\n").is_err());
    }
}
