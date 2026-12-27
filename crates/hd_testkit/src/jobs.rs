//! What the tests ask hd beside the stage cases (`selfhost/src/testkit`), as
//! jobs of the program that runs these.
//!
//! cost: a job is an instance of the program, about 1 ms, on this thread's
//! Node process.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use hd_stages::testing::CASES;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};

use crate::runner;

#[derive(Serialize)]
enum Job<'a> {
    Sized {
        shape: Shape,
        n: usize,
    },
    StdArchive {
        files: &'a [(&'a str, &'a str)],
        bundle: bool,
    },
    Undocumented {
        text: &'a str,
    },
    Benchmarks,
    Modules {
        name: &'a str,
    },
    Toolchains {
        list: &'a str,
        build: Option<&'a str>,
    },
}

/// The answer to `job`, one that asks for nothing.
pub(crate) fn alone<T: DeserializeOwned>(job: &impl Serialize) -> Result<T, String> {
    let ask = &mut |_: &[u8]| unreachable!("ruled out: it reads no suite");
    runner::job(&CASES, job, ask)
}

fn sure<T: DeserializeOwned>(job: &Job<'_>) -> T {
    alone(job).unwrap_or_else(|why| panic!("{why}"))
}

/// The answer to `job` about the files below `root`.
fn over<T: DeserializeOwned>(root: &Path, job: &Job<'_>) -> std::io::Result<T> {
    let ask = &mut |request: &[u8]| {
        runner::serve(root, request, &mut |_: IgnoredAny| {
            Err("a job over files asks for files".to_owned())
        })
    };
    let answer = runner::job::<Result<T, String>>(&CASES, job, ask);
    answer.flatten().map_err(Error::other)
}

/// The shapes of the programs of a chosen size, which
/// `selfhost/src/testkit/programs.hd` describes.
#[derive(Clone, Copy, Debug, Serialize)]
pub enum Shape {
    BoundDispatch,
    ValueDispatch,
    SmallFunctions,
    DisposableAliases,
    GenericNest,
    LintedBodies,
}

/// The program of `shape` and size `n`.
///
/// # Panics
/// The compiler's stage fails.
#[must_use]
pub fn program(shape: Shape, n: usize) -> String {
    sure(&Job::Sized { shape, n })
}

/// The bytes of a small std for a test, in the form that
/// `selfhost/src/bin/std_files.hd` writes (`hd_project::std_bundle`): a
/// manifest that `hd` of `version` built, or with none a bundle.
///
/// # Panics
/// The compiler's stage fails.
#[must_use]
pub fn std_archive(files: &[(&str, &str)], version: Option<&str>) -> Vec<u8> {
    let bundle = version.is_none();
    let bytes: Vec<u8> = sure(&Job::StdArchive { files, bundle });
    match version {
        Some(version) => hd_project::std_bundle::with_version(&bytes, version),
        None => bytes,
    }
}

/// The std module `text` for a place below other code: its documentation is
/// plain comments. Every harness or test that puts code in front of a std
/// module's text uses this.
///
/// # Panics
/// The compiler's stage fails.
#[must_use]
pub fn demote_module_doc(text: &str) -> String {
    sure(&Job::Undocumented { text })
}

/// The folders of the toolchains in `rustup toolchain list -v`'s `list`, the
/// best first for a test that the toolchain `build` built.
pub(crate) fn toolchains(list: &str, build: Option<&str>) -> Result<Vec<PathBuf>, String> {
    alone(&Job::Toolchains { list, build })
}

/// A benchmark's program, whether its operations are counted, and what its
/// full run takes. Paths are below the checkout's root.
#[derive(Deserialize)]
pub struct BenchmarkCase {
    pub hd: PathBuf,
    pub audit: bool,
    pub full: Vec<String>,
    pub read_files: Vec<PathBuf>,
}

/// The benchmarks of the checkout `root` (`bench/programs/cases.toml`).
///
/// # Errors
/// The checkout has no catalogue ([`ErrorKind::NotFound`]), or it is wrong.
pub fn benchmark_cases(root: &Path) -> std::io::Result<Vec<BenchmarkCase>> {
    let cases: Option<_> = over(root, &Job::Benchmarks)?;
    cases.ok_or_else(|| Error::new(ErrorKind::NotFound, "no benchmark catalogue"))
}

/// The modules of the benchmark whose program is `path`, by their paths in
/// its package.
///
/// # Errors
/// A file cannot be read.
pub fn benchmark_files(path: &Path) -> std::io::Result<Vec<(String, String)>> {
    let folder = path.parent();
    let name = path.file_name().and_then(|name| name.to_str());
    let (Some(folder), Some(name)) = (folder, name) else {
        return Err(Error::new(ErrorKind::InvalidInput, "a benchmark is a file"));
    };
    over(folder, &Job::Modules { name })
}

/// [`benchmark_files`] as a package's sources.
///
/// # Errors
/// As [`benchmark_files`].
pub fn benchmark_sources(path: &Path) -> std::io::Result<hd_project::MemorySources> {
    let mut sources = hd_project::MemorySources::default();
    for (name, text) in benchmark_files(path)? {
        sources.insert(&name, &text);
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::{benchmark_cases, benchmark_files, benchmark_sources};
    use std::path::Path;

    /// The jobs over the files of the checkout; what they make of them is
    /// `selfhost/src/testkit/benchmarks.hd`'s to test.
    #[test]
    fn the_checkouts_benchmarks_have_their_modules() -> std::io::Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cases = benchmark_cases(&root)?;
        for name in ["awfy-json", "brainfuck", "kostya-base64", "kostya-matmul"] {
            let hd = Path::new("bench/programs").join(name).join("main.hd");
            assert!(
                cases.iter().any(|case| case.audit && case.hd == hd),
                "{name}"
            );
        }
        let package = benchmark_files(&root.join("bench/programs/records/main.hd"))?;
        assert!(package.is_sorted());
        assert!(package.iter().any(|(name, _)| name == "main.hd"));
        assert!(package.iter().any(|(name, _)| name == "domain/readings.hd"));
        let alone = root.join("examples/contracts.hd");
        assert_eq!(
            benchmark_files(&alone)?,
            [("main.hd".to_owned(), std::fs::read_to_string(&alone)?)]
        );
        let missing = benchmark_cases(&root.join("examples")).err();
        assert!(missing.is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        assert!(benchmark_sources(&root.join("examples/none.hd")).is_err());
        Ok(())
    }
}
