//! Runs the stage cases on the program that knows them
//! (`selfhost/src/cases`, `selfhost/src/bin/cases_stage.hd`), each in an
//! instance of its own, and answers what it asks: the files of a crate's
//! `tests/`, and the views that Rust still makes.
//!
//! cost: one instance per case, about 1 ms, on one Node process per thread,
//! and one request per baseline and per view.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Build, Case, Program, Views, inspection};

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
    View {
        name: &'a str,
        text: &'a str,
    },
}

/// What the program asks while a job runs: a line of JSON, which the text of
/// a write follows.
#[derive(Deserialize)]
enum Ask {
    Read {
        path: String,
    },
    List {
        path: String,
    },
    Write {
        path: String,
    },
    Remove {
        path: String,
    },
    View {
        name: String,
        build: Build,
        program: Box<Program>,
    },
}

/// What was asked for, or nothing of that name, or why it failed.
type Answer = Result<Option<Vec<u8>>, String>;

fn job<T: DeserializeOwned>(
    job: &Job<'_>,
    serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<T, String> {
    let job = serde_json::to_vec(job).map_err(|e| e.to_string())?;
    let answer = hd_stages::testing::cases(job, serve)?;
    serde_json::from_slice(&answer).map_err(|e| e.to_string())
}

/// A job that asks for nothing.
fn alone<T: DeserializeOwned>(asked: &Job<'_>) -> Result<T, String> {
    job(asked, &mut |_| unreachable!("ruled out: it reads no suite"))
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

/// View `name` of the whole of `text`, as the program `syntax` prints it
/// (`selfhost/src/syntax/view.hd`): `tokens`, `lexed` or `skim`. `None` for
/// any other view.
///
/// # Panics
/// The program fails.
#[must_use]
pub fn whole_view(name: &str, text: &str) -> Option<String> {
    alone(&Job::View { name, text }).unwrap_or_else(|why| panic!("{why}"))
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
        job::<Result<Value, String>>(asked, &mut |request| serve(tests, views, request))?
    };
    let paths: Vec<String> =
        serde_json::from_value(ask(&Job::Plan { only })?).map_err(|e| e.to_string())?;
    // The machine is shared, and `RUST_TEST_THREADS` limits only libtest's
    // own threads.
    let threads = std::env::var("HD_TEST_JOBS")
        .ok()
        .and_then(|jobs| jobs.parse().ok())
        .filter(|&jobs: &usize| jobs >= 1)
        .or_else(|| Some(std::thread::available_parallelism().ok()?.get()))
        .unwrap_or(4)
        .min(paths.len());
    let next = AtomicUsize::new(0);
    let ran = Mutex::new(vec![Ok(Value::Null); paths.len()]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(at) else { break };
                    let did = job(&Job::Run { path, bless }, &mut |request| {
                        serve(tests, views, request)
                    });
                    inspection::forget();
                    ran.lock().unwrap_or_else(PoisonError::into_inner)[at] =
                        did.map_err(|why| format!("{path}: {why}"));
                }
            });
        }
    });
    let ran = ran.into_inner().unwrap_or_else(PoisonError::into_inner);
    let finish = Job::Finish {
        ran: ran.into_iter().collect::<Result<_, _>>()?,
        whole: only.is_none(),
        bless,
    };
    serde_json::from_value(ask(&finish)?).map_err(|e| e.to_string())
}

/// The answer to `request`, after a byte that says which kind it is.
fn serve(tests: &Path, views: &Views<'_>, request: &[u8]) -> Vec<u8> {
    let (kind, bytes) = match answer(tests, views, request) {
        Ok(Some(given)) => (1, given),
        Ok(None) => (0, Vec::new()),
        Err(why) => (2, why.into_bytes()),
    };
    let mut out = Vec::with_capacity(bytes.len() + 1);
    out.push(kind);
    out.extend(bytes);
    out
}

fn answer(tests: &Path, views: &Views<'_>, request: &[u8]) -> Answer {
    // JSON writes a newline in a text as an escape.
    let end = request.iter().position(|b| *b == b'\n');
    let (asked, text) = request.split_at(end.ok_or("a request ends its line")?);
    match serde_json::from_slice(asked).map_err(|e| e.to_string())? {
        Ask::Read { path } => found(std::fs::read(tests.join(path))),
        Ask::List { path } => {
            let entries = found(std::fs::read_dir(tests.join(path)))?;
            let names = entries.map(|entries| {
                entries
                    .map(|entry| {
                        let entry = entry.map_err(|e| e.to_string())?;
                        // A link to a folder is one.
                        let folder = entry.path().is_dir();
                        Ok((entry.file_name().to_string_lossy().into_owned(), folder))
                    })
                    .collect::<Result<Vec<_>, String>>()
            });
            let names = names.transpose()?;
            Ok(names.map(|names| serde_json::to_vec(&names).expect("names are JSON")))
        }
        Ask::Write { path } => {
            let path = tests.join(path);
            let folder = path.parent().expect("a file below `tests`");
            std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(&path, &text[1..]))
                .map_err(|e| e.to_string())?;
            Ok(Some(Vec::new()))
        }
        Ask::Remove { path } => {
            Ok(found(std::fs::remove_file(tests.join(path)))?.map(|()| Vec::new()))
        }
        Ask::View {
            name,
            build,
            program,
        } => {
            // A view that panics fails its case, by name, and the run goes on.
            let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                views(&name, build, &program)
            }));
            match shown {
                Ok(shown) => Ok(shown.map(String::into_bytes)),
                Err(panic) => Err((panic.downcast_ref::<String>().cloned())
                    .or_else(|| panic.downcast_ref::<&str>().map(|why| (*why).to_owned()))
                    .unwrap_or_else(|| "a panic".to_owned())),
            }
        }
    }
}

fn found<T>(done: std::io::Result<T>) -> Result<Option<T>, String> {
    match done {
        Ok(given) => Ok(Some(given)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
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
        write("cases/other/two.hd", "# @dump: wat\n# é\n");
        let fake = |name: &str, _: Build, p: &Program| Some(format!("{name}\n{}", p.text));
        let run = |views: &super::Views<'_>, bless, only| run(&root, views, bless, only);
        let missing = run(&fake, false, None).unwrap();
        assert!(
            missing.contains("baselines/other/two.wat does not exist"),
            "{missing}"
        );
        assert_eq!(run(&fake, true, None).unwrap(), "");
        assert_eq!(
            read("baselines/other/two.wat"),
            ";; Generated by HD_BLESS=1 from other/two.hd; do not edit.\nwat\n# @dump: wat\n# é\n"
        );
        assert_eq!(run(&fake, false, None).unwrap(), "");
        write("baselines/other/gone.wat", "");
        assert_eq!(run(&fake, true, Some("kept/")).unwrap(), "");
        let orphan = run(&fake, false, None).unwrap();
        assert!(orphan.starts_with("baselines/other/gone.wat has no case"));
        assert_eq!(run(&fake, true, None).unwrap(), "");
        assert!(!root.join("baselines/other/gone.wat").exists());
        assert!(run(&fake, false, Some("missing/")).is_err());

        write("cases/a.hd", "# @dump: own wat\n");
        let fails = |name: &str, _: Build, _: &Program| -> Option<String> {
            assert!(name == "own", "a view failed");
            Some(format!("host failed: {TIMED_OUT} 60s\n"))
        };
        let report = run(&fails, true, None).unwrap();
        let limit = "cases/a.hd `own` at dev: the program did not end within the host's limit";
        assert!(report.starts_with(limit), "{report}");
        assert!(report.contains("cases/a.hd `wat` at dev: a view failed"));
        assert!(report.contains("cases/other/two.hd `wat` at dev: a view failed"));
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
