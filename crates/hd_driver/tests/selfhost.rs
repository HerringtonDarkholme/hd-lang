//! The self-host equivalence harness (#3388, part of #3384): each ported
//! compiler stage under `selfhost/` must print the same view text as the
//! Rust stage it replaces, byte for byte, on every file of the corpus.
//!
//! rustc checks its bootstrap the same way (stage1 against stage2 output)
//! and Go's `toolstash cmp` compares a new compiler's object files with
//! the stashed one's. Here the reference is the Rust stage's own view
//! rendering (`hd_testkit::stages::whole_view`), not a checked-in copy, so
//! a change to the Rust stage moves the reference with it.
//!
//! ```sh
//! cargo test -p hd_driver --features wasmtime --test selfhost
//! cargo test -p hd_driver --features wasmtime --test selfhost -- --report
//! HD_STAGE_ONLY=lib/std/,examples/ cargo test -p hd_driver --features wasmtime --test selfhost
//! ```
//!
//! Each stage executable is built once, in release for Wasmtime, and
//! written as a `.cwasm` native image, as `hd build --release` writes one.
//! It then runs once, in `--batch` mode, over every corpus file, and
//! prints one record per file and view (`selfhost/src/bin/syntax.hd`).
//! A record the port renders (`ok`) that differs from the Rust view fails
//! the run and names the file, unless `selfhost/KNOWN_MISMATCHES.tsv`
//! lists it with an open issue. A record the port cannot render yet
//! (`todo`) is counted as not ported. `--report` prints the same counts
//! and never fails, so the port's progress is a number at every commit.
//!
//! Cost: one release build and one precompile per stage, then one run of
//! each stage over the corpus, O(corpus bytes); the Rust reference views
//! are O(corpus bytes) too. Records are compared as they are parsed, with
//! no per-file process.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A ported stage: its executable, the entry module the `hd.toml` table
/// names, and the views it prints for each file, in batch order.
struct Stage {
    name: &'static str,
    entry: &'static str,
    views: &'static [&'static str],
}

const STAGES: &[Stage] = &[Stage {
    name: "syntax",
    entry: "bin.syntax",
    views: &["tokens", "tree"],
}];

/// The directories whose `.hd` files are the corpus, below the checkout.
/// `crates` contributes only its stage cases (`crates/*/tests/cases/`).
const CORPUS: &[&str] = &["lib/std", "spec/conformance", "tools", "examples"];

fn main() {
    let mut report = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--report" => report = true,
            // libtest's listing, which `cargo test -- --list` asks for.
            "--list" => {
                println!("selfhost: test");
                return;
            }
            // Arguments every Rust test binary in CI receives
            // (`scripts/ci-tests.sh`); a test name filter takes a value.
            "--skip" | "--test-threads" | "--color" | "--format" => {
                let _ = args.next();
            }
            _ => {}
        }
    }
    comparison_names_the_file_of_a_one_byte_difference();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = hd_base::path::canonicalize(&root).expect("the checkout");
    let only = std::env::var("HD_STAGE_ONLY").ok();
    let only: Option<Vec<String>> = only.map(|only| {
        only.split(',')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    });
    let files = corpus(&root, only.as_deref());
    assert!(
        !files.is_empty(),
        "HD_STAGE_ONLY={} selects no corpus file",
        only.map_or_else(String::new, |o| o.join(","))
    );
    let known = known_mismatches(&root);
    let mut failed = Vec::new();
    for stage in STAGES {
        let outcome = run_stage(&root, stage, &files, &known);
        print!("{}", outcome.report);
        failed.extend(outcome.failures);
    }
    if !failed.is_empty() && !report {
        let mut message = format!("{} self-host mismatches:\n", failed.len());
        for failure in failed.iter().take(20) {
            message.push_str(failure);
        }
        if failed.len() > 20 {
            let _ = writeln!(message, "... and {} more", failed.len() - 20);
        }
        eprint!("{message}");
        std::process::exit(101);
    }
}

/// The corpus files, as paths relative to the checkout in sorted order:
/// every `.hd` file of [`CORPUS`] and of each crate's stage cases, kept
/// when `only` is absent or one of its prefixes starts the path.
fn corpus(root: &Path, only: Option<&[String]>) -> Vec<String> {
    let mut dirs: Vec<PathBuf> = CORPUS.iter().map(|d| root.join(d)).collect();
    for entry in std::fs::read_dir(root.join("crates")).expect("crates") {
        let cases = entry.expect("crate entry").path().join("tests/cases");
        if cases.is_dir() {
            dirs.push(cases);
        }
    }
    let mut files = BTreeSet::new();
    // A worklist, so the directory depth never becomes native recursion.
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "hd") {
                let relative = path.strip_prefix(root).expect("inside the checkout");
                let relative = relative.to_string_lossy().replace('\\', "/");
                if only.is_none_or(|only| only.iter().any(|p| relative.starts_with(p.as_str()))) {
                    files.insert(relative);
                }
            }
        }
    }
    files.into_iter().collect()
}

/// `selfhost/KNOWN_MISMATCHES.tsv`: `path`, `view`, `issue` and `reason`
/// columns after a header line, one row per record whose mismatch an open
/// issue tracks. A row whose record matches fails too, so the table
/// shrinks as the port catches up.
fn known_mismatches(root: &Path) -> BTreeMap<(String, String), String> {
    let path = root.join("selfhost/KNOWN_MISMATCHES.tsv");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut rows = BTreeMap::new();
    for (k, line) in text.lines().enumerate().skip(1) {
        if line.trim().is_empty() {
            continue;
        }
        let columns: Vec<&str> = line.split('\t').collect();
        let [file, view, issue, _reason] = columns[..] else {
            panic!("{}:{}: expected 4 columns", path.display(), k + 1);
        };
        assert!(
            issue.starts_with('#') && issue[1..].parse::<u32>().is_ok(),
            "{}:{}: the issue column names an issue as #N",
            path.display(),
            k + 1
        );
        rows.insert((file.to_owned(), view.to_owned()), issue.to_owned());
    }
    rows
}

struct Outcome {
    report: String,
    failures: Vec<String>,
}

/// The counts of one view.
#[derive(Default)]
struct Counts {
    compared: usize,
    identical: usize,
    mismatched: usize,
    known: usize,
    todo: usize,
    rust: Duration,
}

fn run_stage(
    root: &Path,
    stage: &Stage,
    files: &[String],
    known: &BTreeMap<(String, String), String>,
) -> Outcome {
    let started = Instant::now();
    let wasm = build(root, stage);
    let built = started.elapsed();
    let started = Instant::now();
    let image = native_image(root, stage, &wasm);
    let precompiled = started.elapsed();
    let mut args = vec!["--batch".to_owned()];
    args.extend(
        files
            .iter()
            .map(|f| root.join(f).to_string_lossy().into_owned()),
    );
    let started = Instant::now();
    let stdout = run(&image, stage, args);
    let ran = started.elapsed();
    let mut counts: BTreeMap<&str, Counts> = stage
        .views
        .iter()
        .map(|v| (*v, Counts::default()))
        .collect();
    let mut failures = Vec::new();
    let mut records = Records {
        bytes: &stdout,
        at: 0,
    };
    for file in files {
        let bytes = std::fs::read(root.join(file)).expect("corpus file");
        let text = String::from_utf8(bytes).ok();
        for view in stage.views {
            let (name, status, hd_text) = records
                .next()
                .unwrap_or_else(|| panic!("{}: no `{view}` record for {file}", stage.name));
            assert_eq!(name, *view, "{}: record order at {file}", stage.name);
            let count = counts.get_mut(view).expect("a stage view");
            match status {
                "todo" => {
                    count.todo += 1;
                    continue;
                }
                "ok" => {}
                other => panic!(
                    "{}: {file}: status `{other}`: {}",
                    stage.name,
                    lossy(hd_text)
                ),
            }
            let started = Instant::now();
            let rust = text
                .as_deref()
                .and_then(|t| hd_testkit::stages::whole_view(view, t));
            count.rust += started.elapsed();
            count.compared += 1;
            let row = known.get(&(file.clone(), (*view).to_owned()));
            match (
                compare(file, view, rust.as_deref().map(str::as_bytes), hd_text),
                row,
            ) {
                (None, None) => count.identical += 1,
                (None, Some(issue)) => {
                    count.identical += 1;
                    failures.push(format!(
                        "{file} ({view}): matches, so remove its KNOWN_MISMATCHES.tsv row ({issue})\n"
                    ));
                }
                (Some(_), Some(_)) => count.known += 1,
                (Some(difference), None) => {
                    count.mismatched += 1;
                    failures.push(difference);
                }
            }
        }
    }
    assert!(
        records.next().is_none(),
        "{}: records past the corpus",
        stage.name
    );
    let mut report = format!(
        "selfhost {}: {} files; release build {} ms, precompile {} ms, hd run {} ms\n",
        stage.name,
        files.len(),
        built.as_millis(),
        precompiled.as_millis(),
        ran.as_millis()
    );
    for (view, c) in &counts {
        let _ = writeln!(
            report,
            "  {view}: compared {}, identical {}, mismatched {}, known {}, not ported {}; Rust view {} ms",
            c.compared,
            c.identical,
            c.mismatched,
            c.known,
            c.todo,
            c.rust.as_millis()
        );
    }
    Outcome { report, failures }
}

/// The batch records of a stage's output: a header line
/// `VIEW STATUS LENGTH`, then LENGTH bytes of text.
struct Records<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Iterator for Records<'a> {
    type Item = (&'a str, &'a str, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let rest = &self.bytes[self.at..];
        if rest.is_empty() {
            return None;
        }
        let line_end = rest
            .iter()
            .position(|b| *b == b'\n')
            .expect("a record header line");
        let header = std::str::from_utf8(&rest[..line_end]).expect("an ASCII record header");
        let mut words = header.split(' ');
        let (Some(view), Some(status), Some(len), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            panic!("bad record header `{header}`");
        };
        let len: usize = len.parse().expect("a record length");
        let start = line_end + 1;
        let text = rest.get(start..start + len).expect("a whole record");
        self.at += start + len;
        Some((view, status, text))
    }
}

/// `None` when the hd stage printed `rust`'s text exactly; otherwise the
/// failure line, naming the file, the view and the first differing line.
/// A file the Rust stage cannot read as text has no reference.
fn compare(file: &str, view: &str, rust: Option<&[u8]>, hd: &[u8]) -> Option<String> {
    let Some(rust) = rust else {
        return Some(format!(
            "{file} ({view}): the Rust view has no text for it\n"
        ));
    };
    if rust == hd {
        return None;
    }
    let at = rust.iter().zip(hd).take_while(|(a, b)| a == b).count();
    let line = rust[..at].split(|b| *b == b'\n').count();
    let line_of = |text: &[u8]| {
        let start = text[..at.min(text.len())]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        let end = text[start..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(text.len(), |i| start + i);
        lossy(&text[start..end])
    };
    Some(format!(
        "{file} ({view}): differs at byte {at}, line {line}\n  rust: {}\n  hd:   {}\n",
        line_of(rust),
        line_of(hd)
    ))
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The comparison itself is tested first: a one-byte difference fails and
/// names the file, and an equal text passes.
fn comparison_names_the_file_of_a_one_byte_difference() {
    let rust = b"Ident x\nColon :\n";
    assert_eq!(compare("a.hd", "tokens", Some(rust), rust), None);
    let mut hd = rust.to_vec();
    hd[9] = b'X';
    let failure = compare("lib/std/a.hd", "tokens", Some(rust), &hd).expect("a difference");
    assert!(
        failure.starts_with("lib/std/a.hd (tokens): differs at byte 9, line 2"),
        "{failure}"
    );
    hd.truncate(rust.len() - 1);
    assert!(compare("a.hd", "tokens", Some(rust), &hd).is_some());
}

/// The stage's executable, built as `hd build --release` builds it for
/// Wasmtime: the package's sources from `selfhost/src` and std.
fn build(root: &Path, stage: &Stage) -> Vec<u8> {
    let dir = root.join("selfhost");
    let mut sources = hd_project::MemorySources::default();
    let mut pending = vec![dir.join("src")];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).expect("selfhost sources") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "hd") {
                let name = path.strip_prefix(&dir).expect("inside selfhost");
                let text = std::fs::read_to_string(&path).expect("a selfhost source");
                sources.insert(&name.to_string_lossy().replace('\\', "/"), &text);
            }
        }
    }
    let manifest = std::fs::read_to_string(dir.join("hd.toml")).expect("selfhost/hd.toml");
    let entries: Vec<String> = STAGES.iter().map(|s| s.entry.to_owned()).collect();
    for s in STAGES {
        assert!(
            manifest.contains(&format!("name = \"{}\"\nmodule = \"{}\"", s.name, s.entry)),
            "selfhost/hd.toml declares executable `{}` with module `{}`",
            s.name,
            s.entry
        );
    }
    let store = hd_cache::MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let packages = hd_driver::Packages {
        entries,
        target: hd_driver::EngineTarget::Wasmtime,
        level: hd_driver::OptLevel::Optimized,
        build_profile: hd_driver::BuildProfile::Release,
        ..hd_driver::Packages::default()
    };
    let goal = hd_driver::Goal::Program {
        entry: stage.entry.to_owned(),
    };
    let out = hd_driver::build_packages(&host, "selfhost", &packages, &goal);
    assert!(
        !out.diags.has_errors(),
        "selfhost {}: {}",
        stage.name,
        out.render()
    );
    out.wasm.expect("a stage module")
}

/// Precompiles the stage and writes it as a `.cwasm` native image under
/// the target directory, which [`run`] maps.
fn native_image(root: &Path, stage: &Stage, wasm: &[u8]) -> PathBuf {
    let image = hd_run_wasmtime::precompile(wasm, 1, false).expect("precompile the stage");
    let key = hd_run_wasmtime::precompile_key(false).expect("the native compiler's key");
    let bytes = hd_run::artifact::encode(image, wasm, key).expect("a native image");
    let dir =
        option_env!("CARGO_TARGET_TMPDIR").map_or_else(|| root.join("target/tmp"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the test scratch directory");
    let path = dir.join(format!("selfhost-{}.cwasm", stage.name));
    std::fs::write(&path, bytes).expect("write the native image");
    path
}

/// Runs the native image with `args`, every capability granted, and
/// returns its standard output. A nonzero exit fails the run.
#[allow(unsafe_code)]
fn run(image: &Path, stage: &Stage, args: Vec<String>) -> Vec<u8> {
    let native = hd_run::artifact::Native::open(image).expect("open the native image");
    let setup = hd_run::HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args,
        program: stage.name.to_owned(),
    };
    let (out, err) = (Capture::default(), Capture::default());
    let io = hd_run_wasmtime::HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
    };
    // SAFETY: `native_image` wrote this image from this process's own
    // precompile a moment ago, and nothing rewrites it while it is mapped.
    let end = unsafe {
        hd_run_wasmtime::run_native(&native, &setup, io, &hd_run_wasmtime::RunOptions::default())
    }
    .expect("run the stage");
    let stderr = lossy(&err.take());
    assert!(
        matches!(end, hd_run::RunEnd::Exit(0)),
        "selfhost {} ended with {end:?}: {stderr}",
        stage.name
    );
    out.take()
}

/// A shared byte sink for a run's standard stream.
#[derive(Clone, Default)]
struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl Capture {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().expect("capture lock"))
    }
}

impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("capture lock")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
