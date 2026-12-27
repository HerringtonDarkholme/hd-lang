//! Runs the stage cases on the program that knows them
//! (`selfhost/src/cases`, `selfhost/src/bin/cases_stage.hd`), each in an
//! instance of its own, and answers what it asks: the files of a crate's
//! `tests/`, the views that Rust still makes, and the builds of the `wat` view.
//!
//! cost: one instance per case, about 1 ms, on one Node process per thread,
//! one request per baseline and per view, and two for a `wat` view.

use std::path::Path;

use hd_stages::testing::CASES;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Build, Case, Program, Views, bodies, inspection};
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
    View {
        name: String,
        build: Build,
        program: Box<Program>,
    },
    Built {
        build: Build,
        program: Box<Program>,
    },
    Code {
        build: Build,
        program: Box<Program>,
        asked: Vec<bodies::Asked>,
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
pub fn run_dir(tests: &Path, views: &Views<'_>) {
    let bless = std::env::var("HD_BLESS").is_ok_and(|bless| bless == "1");
    let only = std::env::var("HD_STAGE_ONLY").ok();
    let report = run(tests, views, bless, only.as_deref()).unwrap_or_else(|why| why);
    assert!(report.is_empty(), "in {}:\n{report}", tests.display());
}

/// What is wrong with the suite, empty for nothing. A program that ends
/// early is an error of the whole run, so no baseline is taken for one that
/// no case has.
fn run(tests: &Path, views: &Views<'_>, bless: bool, only: Option<&str>) -> Result<String, String> {
    let ask = |asked: &Job<'_>| {
        runner::job::<Result<Value, String>>(&CASES, asked, &mut |request| {
            serve(tests, views, request)
        })?
    };
    let paths: Vec<String> =
        serde_json::from_value(ask(&Job::Plan { only })?).map_err(|e| e.to_string())?;
    let threads = runner::threads(usize::MAX);
    let order: Vec<usize> = (0..paths.len()).collect();
    let ran = runner::beside(threads, None, &order, |at| {
        let path = &paths[at];
        let job = Job::Run { path, bless };
        let did = runner::job(&CASES, &job, &mut |request| serve(tests, views, request));
        inspection::forget();
        did.map_err(|why| format!("{path}: {why}"))
    });
    let finish = Job::Finish {
        ran: ran.into_iter().collect::<Result<_, _>>()?,
        whole: only.is_none(),
        bless,
    };
    serde_json::from_value(ask(&finish)?).map_err(|e| e.to_string())
}

/// The answer to `request`: a file below `tests`, or a view. One that panics
/// fails its case, by name, and the run goes on.
fn serve(tests: &Path, views: &Views<'_>, request: &[u8]) -> Vec<u8> {
    runner::serve(tests, request, &mut |ask| {
        runner::caught(|| match ask {
            Ask::View {
                name,
                build,
                program,
            } => views(&name, build, &program).map(String::into_bytes),
            Ask::Built { build, program } => Some(bodies::built(&program, build)),
            Ask::Code {
                build,
                program,
                asked,
            } => Some(bodies::code(&program, build, &asked)),
        })
    })
}

/// The view `view` of the first build of the case that `text` writes.
///
/// # Errors
/// Why there is none.
pub fn show(text: &str, view: &str) -> Result<String, String> {
    let ask = &mut |request: &[u8]| serve(Path::new(""), &super::view, request);
    let shown = runner::job::<Result<_, String>>(&CASES, &Job::Show { text, view }, ask);
    inspection::forget();
    shown?
}

#[cfg(test)]
mod tests {
    use super::super::node_host::TIMED_OUT;
    use super::{Build, Program, parse, run};

    /// The program against real files and views that fail: what it does with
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
        write("cases/other/two.hd", "# @dump: tir\n# é\n");
        let fake = |name: &str, _: Build, p: &Program| Some(format!("{name}\n{}", p.text));
        let run = |views: &super::Views<'_>, bless, only| run(&root, views, bless, only);
        let missing = run(&fake, false, None).unwrap();
        assert!(
            missing.contains("baselines/other/two.tir does not exist"),
            "{missing}"
        );
        assert_eq!(run(&fake, true, None).unwrap(), "");
        assert_eq!(
            read("baselines/other/two.tir"),
            "# Generated by HD_BLESS=1 from other/two.hd; do not edit.\ntir\n# @dump: tir\n# é\n"
        );
        assert_eq!(run(&fake, false, None).unwrap(), "");
        write("baselines/other/gone.own", "");
        assert_eq!(run(&fake, true, Some("kept/")).unwrap(), "");
        let orphan = run(&fake, false, None).unwrap();
        assert!(orphan.starts_with("baselines/other/gone.own has no case"));
        assert_eq!(run(&fake, true, None).unwrap(), "");
        assert!(!root.join("baselines/other/gone.own").exists());
        assert!(run(&fake, false, Some("missing/")).is_err());

        write("cases/a.hd", "# @dump: own tir\n");
        let fails = |name: &str, _: Build, _: &Program| -> Option<String> {
            assert!(name == "own", "a view failed");
            Some(format!("host failed: {TIMED_OUT} 60s\n"))
        };
        let report = run(&fails, true, None).unwrap();
        let limit = "cases/a.hd `own` at dev: the program did not end within the host's limit";
        assert!(report.starts_with(limit), "{report}");
        assert!(report.contains("cases/a.hd `tir` at dev: a view failed"));
        assert!(report.contains("cases/other/two.hd `tir` at dev: a view failed"));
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
        assert!(parse("# @dump: stdout\n# @profile: none\n").is_err());
        assert!(parse("# @dump: typo\n").is_err());
    }
}
