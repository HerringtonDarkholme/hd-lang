//! The modules that the tests of the hosts run, which the suites' program builds
//! over std as the checkout has it.
//!
//! cost: a build is one run of the compiler, which takes std from that process's
//! store: about 20 ms for a small program, after 1.5 s for the first.

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use crate::suites::{Job, ask};

/// What a test in Rust builds (`Wanted` of `selfhost/src/cases/wanted.hd`).
#[derive(Serialize, Default)]
pub struct Wanted<'a> {
    /// Each file of the package by its path: the program is `main.hd`, or else the
    /// first.
    pub files: &'a [(&'a str, &'a str)],
    /// In the words of a stage case's `@build`.
    pub build: &'a str,
    pub goal: Goal,
    /// The host traits that the package's manifest declares.
    pub hosts: &'a [&'a str],
    /// Whether the module has the lines of its panics, as one that a host runs does.
    pub positions: bool,
    /// `wasm32` if empty, or `wasm64` or `native`.
    pub wasm_target: &'a str,
    /// Modules of std that it has in place of std's own or beside them.
    pub std: &'a [(&'a str, &'a str)],
}

/// What it is built for (`For` of `selfhost/src/cases/wanted.hd`).
#[derive(Serialize, Default)]
pub enum Goal {
    /// The program of `main`.
    #[default]
    Program,
    /// The module of the input `number` of a session, whose files are those of the
    /// inputs to it, with those from `from` on. Those of `failed` did not end well.
    Input {
        from: u32,
        number: u32,
        failed: Vec<u32>,
    },
}

/// The lengths of what a build gives (`Made` of `selfhost/src/suites/kit.hd`).
#[derive(Deserialize)]
struct Made {
    reports: Vec<String>,
    wasm: Option<usize>,
    delta: Option<usize>,
}

/// What such a build gives.
pub struct Built {
    /// Each report, as `CODE: MESSAGE`.
    pub reports: Vec<String>,
    pub wasm: Option<Vec<u8>>,
    /// What an input leaves for the next one.
    pub delta: Option<Vec<u8>>,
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

fn built(deltas: &[&[u8]], of: &Wanted<'_>) -> Result<Built, String> {
    let lengths = deltas.iter().map(|delta| delta.len()).collect();
    let job = Job::Make {
        of,
        deltas: lengths,
    };
    let (made, mut rest) = ask::<Result<Made, String>>(&job, deltas)?;
    let made = made?;
    let delta = rest.split_off(made.wasm.unwrap_or(0));
    Ok(Built {
        reports: made.reports,
        wasm: made.wasm.map(|_| rest),
        delta: made.delta.map(|_| delta),
    })
}

/// Builds `of`, after the inputs of a session that left `deltas`.
///
/// # Panics
/// The compiler gives no answer that reads.
#[must_use]
pub fn build(deltas: &[&[u8]], of: &Wanted<'_>) -> Built {
    built(deltas, of).unwrap_or_else(|why| panic!("{why}"))
}

/// The module of the program `text` built as `build` says, in the words of a stage
/// case's `@build`.
///
/// # Errors
/// The build reports something, or writes no Wasm: what it reports.
pub fn program_wasm(text: &str, build: &str) -> Result<Vec<u8>, String> {
    let made = built(
        &[],
        &Wanted {
            files: &[("main.hd", text)],
            build,
            ..Wanted::default()
        },
    )?;
    let why = made.reports.join("\n");
    made.wasm.filter(|_| why.is_empty()).ok_or(why)
}

/// The bytes of a small std for a test, in the form that
/// `selfhost/src/bin/std_files.hd` writes (`hd_program::std_manifest`): a
/// manifest that `hd` of `version` built, or with none a bundle.
///
/// # Panics
/// The suites' program fails.
#[must_use]
pub fn std_archive(files: &[(&str, &str)], version: Option<&str>) -> Vec<u8> {
    let job = Job::StdArchive {
        files,
        bundle: version.is_none(),
    };
    let (_, bytes) = ask::<IgnoredAny>(&job, &[]).unwrap_or_else(|why| panic!("{why}"));
    match version {
        Some(version) => hd_program::std_manifest::with_version(&bytes, version),
        None => bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::{Goal, Wanted, build, program_wasm};

    #[test]
    fn a_build_gives_its_module_or_what_it_reports() {
        let wasm = program_wasm("pub fn main() -> void: pass\n", "dev").expect("a module");
        assert!(wasm.starts_with(b"\0asm"));
        let why = program_wasm("pub fn main() -> i33: pass\n", "dev").expect_err("an unknown type");
        assert!(why.contains("i33"), "{why}");
        program_wasm("", "no such build").expect_err("an unknown build");
    }

    /// Inputs from many threads, each with what those before it left.
    #[test]
    fn jobs_beside_each_other_get_their_own_answers() {
        let input = |session: u32| {
            let texts = [format!("held := +{session}\n"), "held + 1\n".to_owned()];
            let files = [("repl#1", &texts[0][..]), ("repl#2", &texts[1][..])];
            let mut left: Vec<Vec<u8>> = Vec::new();
            for number in [1, 2] {
                let deltas: Vec<&[u8]> = left.iter().map(Vec::as_slice).collect();
                let made = build(
                    &deltas,
                    &Wanted {
                        files: &files[..number as usize],
                        build: "dev",
                        goal: Goal::Input {
                            from: number,
                            number,
                            failed: Vec::new(),
                        },
                        ..Wanted::default()
                    },
                );
                assert!(made.reports.is_empty(), "{:?}", made.reports);
                left.push(made.delta.expect("what it leaves"));
            }
            left
        };
        let alone: Vec<_> = (0..6).map(input).collect();
        let beside: Vec<_> = std::thread::scope(|scope| {
            // cost: six threads, a fixed number.
            let all: Vec<_> = (0..6).map(|n| scope.spawn(move || input(n))).collect();
            (all.into_iter().map(|one| one.join().expect("a session"))).collect()
        });
        assert!(alone == beside, "an answer went to another job");
        assert!(alone[0] != alone[1], "the sessions differ");
    }
}
