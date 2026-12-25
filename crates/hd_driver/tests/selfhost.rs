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
//! cargo test -p hd_driver --test selfhost
//! cargo test -p hd_driver --features wasmtime --test selfhost -- --report
//! HD_STAGE_ONLY=lib/std/,examples/ cargo test -p hd_driver --test selfhost
//! HD_SELFHOST_STAGE=emit cargo test -p hd_driver --test selfhost
//! HD_SELFHOST_EMIT=all cargo test -p hd_driver --test selfhost
//! ```
//!
//! The emit stage links its corpus files, which takes about 1 s per batch
//! per target. By default it links every [`EMIT_STRIDE`]th file, a fixed
//! sample across every corpus area. `HD_SELFHOST_EMIT=all`, or an
//! `HD_STAGE_ONLY` filter, links every file it names. The run counts the
//! functions the port makes, refuses and gets wrong per corpus folder, and
//! the files it leaves out.
//! `HD_SELFHOST_STAGE=resolve` runs that stage alone.
//! `HD_SELFHOST_KEEP=1` keeps the inputs of the files that passed too, to
//! run a port on them without this test.
//! `HD_SELFHOST_VIEWS=1` also writes the Rust views of each resolve bundle
//! beside it, as the stage's own `--batch` output, so a port iterates on
//! `host/run.ts STAGE.wasm --batch N.bundle` without this test.
//! `HD_SELFHOST_CHECKED=1` builds the stages in checked mode, where a count
//! change on a freed block or a leak fails the run.
//!
//! `HD_PASS_RECORDINGS=DIR` records the passes of the corpus's builds
//! instead ([`pass_recordings`]).
//!
//! Each stage runs on Node (`host/run.ts`). With the `wasmtime` feature, as
//! in CI, it runs on Wasmtime instead, and only that build times the lexers
//! (`--report`).
//!
//! Each stage executable is built once, in release for its engine; for
//! Wasmtime it is written as a `.cwasm` native image, as
//! `hd build --release` writes one.
//! It then runs once, in `--batch` mode, over every corpus file, and
//! prints one record per file and view (`selfhost/src/bin/syntax.hd`).
//! A body of the check stage that differs from the Rust checker's is only
//! counted and named; one it accepts though the Rust checker reported
//! something fails the run.
//! A record the port renders (`ok`) that differs from the Rust view fails
//! the run and names the file, unless `selfhost/KNOWN_MISMATCHES.tsv`
//! lists it with an open issue. A record the port cannot render yet
//! (`todo`) is counted as not ported. `--report` prints the same counts
//! and never fails, so the port's progress is a number at every commit.
//!
//! The check stage reads what resolve writes, not source: for each corpus
//! file the Rust stages build, the unit interface blobs of its package,
//! and once the blobs of every std unit (`interface_inputs`). Its `types`
//! view reads each blob's entry-local tables into the self-hosted type
//! pool and writes them back, and the Rust tables must write back to the
//! same bytes too. Until the self-hosted resolve stage writes the blobs,
//! the Rust builds do (#3384).
//!
//! The port must also build with its stage0 compiler, the released `hd`
//! that `selfhost/STAGE0` pins (version and release checksums). With
//! `HD_STAGE0` naming that `hd`, `--report` builds the package with it
//! too and prints the stage's Wasm size and lexer and parser times from
//! both builds; without it, those columns are left out.
//!
//! Cost: one release build and one precompile per stage, then one run of
//! each stage over the corpus, O(corpus bytes); the Rust reference views
//! are O(corpus bytes) too. The check stage's inputs cost one
//! `Goal::Analyze` build per batch of 64 corpus files over one store, so
//! std is analyzed once (about 22 s for the 14,945 inputs on a laptop,
//! one thread). The resolve stage's inputs cost one interface-only build
//! per batch of 64 corpus files over one store and one `Reuse`, so each
//! std unit is built once (about 6 s for the 14,892 inputs). Records are
//! compared as the stage prints them, so the harness holds one record at
//! a time.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::BufRead;
#[cfg(not(feature = "wasmtime"))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A ported stage: its executable, the entry module the `hd.toml` table
/// names, the views it prints for each input, in batch order, and what
/// each input is.
struct Stage {
    name: &'static str,
    entry: &'static str,
    views: &'static [&'static str],
    input: Input,
}

/// What a stage reads for each input of a batch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    /// A corpus file's bytes.
    Source,
    /// The unit interface blobs the Rust stages write for a corpus file
    /// ([`interface_inputs`]): the check stage's input until the
    /// self-hosted resolve stage writes them (#3384).
    Interfaces,
    /// What a fixture link of a batch of corpus files laid out, with
    /// what it read of the program ([`emit_inputs`]), on each target:
    /// the emit stage's input until the self-hosted front end writes its
    /// lowered TIR (#3384).
    Links,
    /// The unit bundles of a corpus file built as a program
    /// ([`program_inputs`]): each unit's modules and the world's answers
    /// to its resolution, which the Rust driver writes down, with the Rust
    /// stage's view of them.
    Programs,
    /// A program input's bundle with each body the Rust checker made of
    /// it ([`body_inputs`]): the checker's input and its reference.
    Bodies,
}

const STAGES: &[Stage] = &[
    Stage {
        name: "syntax",
        entry: "bin.syntax",
        views: &["tokens", "tree", "lexed", "skim", "fmt"],
        input: Input::Source,
    },
    Stage {
        name: "check",
        entry: "bin.check",
        views: &["types", "unify", "solve", "tir-read", "tir-finish"],
        input: Input::Interfaces,
    },
    Stage {
        name: "resolve",
        entry: "bin.resolve",
        views: &["scope", "items", "iface", "diags", "held", "module"],
        input: Input::Programs,
    },
    Stage {
        name: "bodies",
        entry: "bin.bodies",
        views: &["bodies"],
        input: Input::Bodies,
    },
    Stage {
        name: "emit",
        entry: "bin.emit",
        views: &["layout", "codec", "unit"],
        input: Input::Links,
    },
];

/// The directories whose `.hd` files are the corpus, below the checkout.
/// `crates` contributes only its stage cases (`crates/*/tests/cases/`).
const CORPUS: &[&str] = &["lib/std", "spec/conformance", "tools", "examples"];

#[path = "support/pass_recordings.rs"]
mod pass_recordings;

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
    let mut files = corpus(&root, only.as_deref());
    // The generated inputs are lexer fuzz, which only the source stages read.
    let corpus_files = files.len();
    if only.as_deref().is_none_or(|only| {
        only.iter()
            .any(|p| GENERATED_PREFIX.starts_with(p.as_str()))
    }) {
        files.extend(generated(&root));
    }
    assert!(
        !files.is_empty(),
        "HD_STAGE_ONLY={} selects no corpus file",
        only.map_or_else(String::new, |o| o.join(","))
    );
    if let Some(dir) = std::env::var_os("HD_PASS_RECORDINGS") {
        pass_recordings::record(&root, Path::new(&dir), &files[..corpus_files]);
        return;
    }
    let known = known_mismatches(&root);
    let mut failed = Vec::new();
    let mut wasm_size = 0;
    let stage_only = std::env::var("HD_SELFHOST_STAGE").ok();
    assert!(
        stage_only
            .as_deref()
            .is_none_or(|only| STAGES.iter().any(|s| s.name == only)),
        "HD_SELFHOST_STAGE names no stage"
    );
    for stage in STAGES {
        if stage_only.as_deref().is_some_and(|only| only != stage.name) {
            continue;
        }
        let inputs = match stage.input {
            Input::Source => &files[..],
            Input::Interfaces | Input::Programs | Input::Bodies | Input::Links => {
                &files[..corpus_files]
            }
        };
        let outcome = run_stage(&root, stage, inputs, &known);
        print!("{}", outcome.report);
        failed.extend(outcome.failures);
        if stage.input == Input::Source {
            wasm_size = outcome.wasm_size;
        }
    }
    if report && cfg!(feature = "wasmtime") {
        print!("{}", lexer_times(&root, &files, wasm_size));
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

/// What `HD_STAGE_ONLY` names to select the generated inputs alone.
const GENERATED_PREFIX: &str = "generated/";

/// How many inputs [`generated`] writes.
const GENERATED: usize = 4000;

/// The pieces [`generated`] strings together: every lexical form and its
/// edges, where the corpus of real programs rarely goes. Strings,
/// interpolations, escapes, format specs and brackets are cut apart so
/// the pieces nest and fail to close in every order; with them come
/// tabs and every line ending, numbers of each radix with bad separators
/// and suffixes, characters and lifetimes, raw identifiers, reserved
/// words in prefix and suffix position, non-ASCII identifiers in and out
/// of NFC, and column-0 item starts that end unclosed brackets.
const FRAGMENTS: &[&str] = &[
    "\"",
    "\"\"\"",
    "${",
    "}",
    "{",
    "(",
    ")",
    "[",
    "]",
    ":",
    "::",
    ":=",
    ":>8.2",
    "\\",
    "\\n",
    "\\u{1F600}",
    "\\u{D800}",
    "\\u{110000}",
    "\\u{}",
    "\\u{1234567}",
    "\\q",
    "\\\u{7}",
    "$",
    "$x",
    "$self",
    "$if",
    "$\u{e9}t\u{e9}",
    "\t",
    "\r",
    "\n",
    "\r\n",
    " ",
    "    ",
    "#",
    "# note",
    "##",
    "## doc",
    "'a",
    "'x'",
    "'ab'",
    "'\\n'",
    "'\\u{41}'",
    "'\\u{41",
    "'\\",
    "''",
    "`fn`",
    "`_`",
    "`",
    "`x y`",
    "`\u{e9}`",
    "0",
    "0x",
    "0x1F",
    "0b102",
    "0o7_7",
    "1__0",
    "1_",
    "1.5e+3",
    "1e_",
    "1e+",
    "2.x",
    "12u8",
    "0xFFu8",
    "0x1_i32",
    "0x1\u{b2}",
    "0b1z",
    "1fn",
    "1if",
    "fn",
    "struct",
    "pub",
    "tests",
    "impl",
    "type",
    "enum",
    "trait",
    "match",
    "self",
    "Self",
    "x",
    "_",
    "abc_1",
    "\u{e9}",
    "e\u{301}",
    "\u{212b}",
    "\u{feff}",
    "\u{663}",
    "\u{65e5}\u{672c}",
    "\u{1f600}",
    "\u{200d}",
    ";",
    "...",
    "..=",
    "..",
    ".",
    "<<=",
    ">>=",
    "<<",
    ">>",
    "<=",
    ">=",
    "|>",
    "||",
    "&&",
    "->",
    "=>",
    "==",
    "!=",
    "+=",
    "-=",
    "*=",
    "/=",
    "%=",
    "&=",
    "|=",
    "^=",
    "**",
    "+",
    "-",
    "*",
    "/",
    "%",
    "&",
    "|",
    "^",
    "~",
    "?",
    "!",
    "@",
    "@deprecated",
    "@experimental",
    "x\"",
    "f\"a\\\"b\"",
    "if\"",
    "1if\"",
    "\nfn name",
    "\nstruct S",
    "\npub ",
    "\ntests",
    "\n  fn f",
    "\nfn (",
    "\u{0}",
    "\u{7f}",
    "\u{85}",
    "\u{2028}",
];

/// Generated lexer inputs, written as `.hd` files under the test's
/// scratch directory: [`GENERATED`] strings of 1 to 40 [`FRAGMENTS`]
/// picked by a fixed xorshift sequence, so every run sees the same
/// inputs, then strings nested to either side of the lexer's limit of
/// 64 open strings, closed and not. This is differential testing, as
/// Csmith and the rustc fuzzers do it with a fixed seed: the Rust lexer
/// is the oracle for each input. Cost: O(generated bytes), about 0.3 MB.
fn generated(root: &Path) -> Vec<String> {
    let dir = option_env!("CARGO_TARGET_TMPDIR")
        .map_or_else(|| root.join("target/tmp"), PathBuf::from)
        .join("selfhost-generated");
    std::fs::create_dir_all(&dir).expect("the generated input directory");
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut texts = Vec::new();
    for _ in 0..GENERATED {
        let count = 1 + next() % 40;
        let mut text = String::new();
        for _ in 0..count {
            let pick = usize::try_from(next() % FRAGMENTS.len() as u64).expect("an index");
            text.push_str(FRAGMENTS[pick]);
        }
        texts.push(text);
    }
    for depth in [63, 64, 65, 70] {
        let open = "\"${".repeat(depth);
        texts.push(format!("x := {open}1{}\n", "}\"".repeat(depth)));
        texts.push(format!("x := {open}1\n"));
    }
    let mut files = Vec::new();
    for (k, text) in texts.iter().enumerate() {
        let path = dir.join(format!("{k}.hd"));
        std::fs::write(&path, text).expect("write a generated input");
        files.push(path.to_string_lossy().into_owned());
    }
    files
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
    /// The size of the stage's portable release Wasm module.
    wasm_size: usize,
}

/// The counts of one view.
#[derive(Default)]
struct Counts {
    compared: usize,
    identical: usize,
    mismatched: usize,
    known: usize,
    todo: usize,
    /// What an `unit` view found of each function.
    units: UnitTally,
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
    let started = Instant::now();
    // The builds take the compiler's worker stack, as `hd` runs them
    // (`hd_command::main`): a corpus case nests past a main thread's.
    let on_worker_stack = |build: &(dyn Fn() -> Vec<(String, PathBuf)> + Sync)| {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(hd_sched::pool::WORKER_STACK)
                .spawn_scoped(scope, build)
                .expect("the input builds' thread")
                .join()
                .expect("the input builds")
        })
    };
    // Each input's name, as records and KNOWN_MISMATCHES.tsv name it, and
    // the file the stage reads; for a program input, the Rust view text.
    let views = std::sync::Mutex::new(Vec::new());
    let inputs: Vec<(String, PathBuf)> = match stage.input {
        Input::Source => files.iter().map(|f| (f.clone(), root.join(f))).collect(),
        Input::Interfaces => on_worker_stack(&|| interface_inputs(root, files)),
        Input::Programs => on_worker_stack(&|| {
            let (inputs, rust) = program_inputs(root, files);
            *views.lock().expect("the program views") = rust;
            inputs
        }),
        Input::Bodies => on_worker_stack(&|| body_inputs(root, files)),
        Input::Links => on_worker_stack(&|| emit_inputs(root, files)),
    };
    let program_views = views.into_inner().expect("the program views");
    let prepared = started.elapsed();
    let mut args = vec!["--batch".to_owned()];
    args.extend(
        inputs
            .iter()
            .map(|(_, path)| path.to_string_lossy().into_owned()),
    );
    let mut counts: BTreeMap<&str, Counts> = stage
        .views
        .iter()
        .map(|v| (*v, Counts::default()))
        .collect();
    let mut failures = Vec::new();
    let mut tally = Tally {
        partial: std::env::var_os("HD_STAGE_ONLY").is_some(),
        ..Tally::default()
    };
    let keep = std::env::var_os("HD_SELFHOST_KEEP").is_some();
    let started = Instant::now();
    run(&image, stage, &args, &mut |output| {
        let mut records = Records(output);
        for (at, (file, path)) in inputs.iter().enumerate() {
            let bytes = std::fs::read(path).expect("a stage input");
            let text = match stage.input {
                Input::Source => String::from_utf8(bytes.clone()).ok(),
                Input::Interfaces | Input::Programs | Input::Bodies | Input::Links => None,
            };
            let failed = failures.len();
            for (place, view) in stage.views.iter().enumerate() {
                let (name, status, mut hd_text) = records
                    .next()
                    .unwrap_or_else(|| panic!("{}: no `{view}` record for {file}", stage.name));
                assert_eq!(name, *view, "{}: record order at {file}", stage.name);
                let count = counts.get_mut(view).expect("a stage view");
                match status.as_str() {
                    "todo" => {
                        count.todo += 1;
                        continue;
                    }
                    "ok" => {}
                    other => panic!(
                        "{}: {file}: status `{other}`: {}",
                        stage.name,
                        lossy(&hd_text)
                    ),
                }
                if stage.input == Input::Bodies {
                    hd_text = tally.take(file, &hd_text);
                }
                let started = Instant::now();
                let rust = match stage.input {
                    Input::Source => text.as_deref().and_then(|t| rust_view(view, t)),
                    Input::Interfaces => Some(check_view(view, &bytes)),
                    Input::Programs => program_views.get(at).map(|v| v[place].clone()),
                    Input::Links => {
                        link_view(view, file, &bytes, &hd_text, files, &mut count.units)
                    }
                    // The stage compares each body with the recorded one, and
                    // the tally leaves the lines that fail the run.
                    Input::Bodies => Some(String::new()),
                };
                // The Rust tables must read back to the bytes they were read
                // from, or both stages could agree on a lossy round trip.
                if let Some(line) = rust.as_deref().filter(|_| *view == "unify").and_then(|t| {
                    t.lines()
                        .find(|l| l.starts_with("reencode ") && !l.ends_with(" identical"))
                }) {
                    failures.push(format!(
                        "{file} ({view}): the Rust tables do not write back: {line}\n"
                    ));
                }
                // A checked body reads back, and writes the bytes it was read
                // from.
                if let Some(line) = rust
                    .as_deref()
                    .filter(|_| matches!(*view, "tir-read" | "tir-finish"))
                    .and_then(|t| {
                        t.lines().find(|l| {
                            matches!(*l, "malformed" | "reencode differs" | "finish differs")
                        })
                    })
                {
                    failures.push(format!(
                    "{file} ({view}): the Rust wire form of a body does not round trip: {line}\n"
                ));
                }
                // A body whose goals were not recorded is not compared.
                if let Some(line) = rust.as_deref().filter(|_| *view == "solve").and_then(|t| {
                    let at = t.lines().position(|l| l == "unrecorded")?;
                    t.lines().nth(at - 1)
                }) {
                    failures.push(format!(
                        "{file} ({view}): the goals of a body were not recorded: {line}\n"
                    ));
                }
                // The Rust replay must give the recorded answers, or the
                // recording would not pin the unifier's answers down.
                if let Some(line) = rust.as_deref().filter(|_| *view == "unify").and_then(|t| {
                    t.lines()
                        .find(|l| l.contains(" want ") || *l == "malformed")
                }) {
                    failures.push(format!(
                    "{file} ({view}): the Rust replay differs from the recorded run, or its recording is malformed: {line}\n"
                ));
                }
                count.rust += started.elapsed();
                count.compared += 1;
                let row = known.get(&(file.clone(), (*view).to_owned()));
                match (
                    compare(file, view, rust.as_deref().map(str::as_bytes), &hd_text),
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
            // A check input is this run's own (the unifier recordings make the
            // set about 150 MB). Its records are here, so the stage has read it:
            // it goes, and the disk a run leaves stays flat. One that failed
            // stays, to run the stage on by hand.
            if matches!(
                stage.input,
                Input::Interfaces | Input::Bodies | Input::Links
            ) && failures.len() == failed
                && !keep
            {
                std::fs::remove_file(path).expect("remove a stage input");
            }
        }
        assert!(
            records.next().is_none(),
            "{}: records past the corpus",
            stage.name
        );
    });
    let ran = started.elapsed();
    let mut report = format!(
        "selfhost {}: {} inputs; release build {} ms, precompile {} ms, inputs {} ms, hd run and compare {} ms\n",
        stage.name,
        inputs.len(),
        built.as_millis(),
        precompiled.as_millis(),
        prepared.as_millis(),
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
        for (folder, u) in &c.units.folders {
            let _ = writeln!(
                report,
                "    {folder}: identical {}, declined {}, different {}",
                u.identical, u.declined, u.different
            );
        }
        for unit in c.units.different.iter().take(40) {
            let _ = writeln!(report, "    different: {unit}");
        }
    }
    if stage.input == Input::Bodies {
        tally.report(&mut report);
        // No body checked in hd would leave the comparison empty.
        if tally.folders.values().all(|f| f.same == 0) && !tally.declined.is_empty() {
            failures.push("bodies: the hd checker took no body\n".to_owned());
        }
    }
    Outcome {
        report,
        failures,
        wasm_size: wasm.len(),
    }
}

/// The Rust text of view `view` of one link's recording
/// (`hd_driver::selfhost`: its layouts, its request and its units).
///
/// - `layout`: `hd_layout::replay::view`.
/// - `codec`: per unit the hash of its stored bytes, which the port gives
///   by reading the unit and writing it again.
/// - `unit`: the same hash, which the port gives by emitting the unit from
///   the request. A line `uK todo REASON` is a function it refuses: that
///   line stands for the Rust one. `tally` counts each function under the
///   corpus folder that declares it.
fn link_view(
    view: &str,
    batch: &str,
    bytes: &[u8],
    hd: &[u8],
    files: &[String],
    tally: &mut UnitTally,
) -> Option<String> {
    let mut r = hd_base::wire::Reader::new(bytes);
    let layouts = r.blob();
    let _request = r.blob();
    let units = r.blob();
    let names = r.str();
    if !r.ok() {
        return None;
    }
    if view == "layout" {
        return hd_layout::replay::view(layouts);
    }
    let hd = std::str::from_utf8(hd).ok()?;
    let mut hd = hd.lines();
    let mut names = names.lines();
    let r = &mut hd_base::wire::Reader::new(units);
    hd_layout::replay::skip_tables(r)?;
    let mut out = String::new();
    for k in 0..r.count() {
        let line = hd.next().unwrap_or_default();
        let name = names.next().unwrap_or_default();
        let hash = if r.u8() == 0 {
            let _why = r.str();
            None
        } else {
            for _ in 0..r.count() {
                r.u32();
            }
            Some(format!("u{k} {:032x}", hd_base::hash128(r.blob()).0))
        };
        // A refusal counts where Rust's unit has no stored form too.
        if view == "unit" && line.starts_with(&format!("u{k} todo ")) {
            let folder = tally.folders.entry(unit_folder(name, files)).or_default();
            folder.declined += 1;
            let _ = writeln!(out, "{line}");
            continue;
        }
        let Some(hash) = hash else {
            let _ = writeln!(out, "u{k} unstored");
            continue;
        };
        if view == "unit" {
            let folder = tally.folders.entry(unit_folder(name, files)).or_default();
            if line == hash {
                folder.identical += 1;
            } else {
                folder.different += 1;
                tally.different.push(format!("{batch}\t{k}\t{name}"));
            }
        }
        let _ = writeln!(out, "{hash}");
    }
    r.ok().then_some(out)
}

/// The top-level corpus folder of the file that declares unit `name`: a
/// batch's file `f<k>` is `files[k]`, and any other unit is std's.
fn unit_folder(name: &str, files: &[String]) -> String {
    let file = (name.split('/').take(3))
        .find_map(|part| part.strip_prefix('f')?.parse::<usize>().ok())
        .and_then(|k| files.get(k));
    file.map_or_else(|| "lib/std".to_owned(), |f| top_folder(f).to_owned())
}

/// The corpus folder `file` is in: a [`CORPUS`] entry, or its crate's
/// stage cases.
fn top_folder(file: &str) -> &str {
    if let Some(at) = file.find("/tests/cases/") {
        return &file[..at];
    }
    CORPUS
        .iter()
        .find(|d| file.starts_with(*d))
        .copied()
        .unwrap_or(file)
}

/// What the `unit` view found over a run.
#[derive(Default)]
struct UnitTally {
    folders: BTreeMap<String, Folder>,
    /// Each unit that differs: its batch, its number and its name.
    different: Vec<String>,
}

/// The units of one corpus folder's functions.
#[derive(Default)]
struct Folder {
    identical: usize,
    /// The ones the port refused.
    declined: usize,
    different: usize,
}

/// What the hd checker did with the bodies of a run: how many came out as
/// the Rust checker's bytes, how many it left to the Rust checker, by
/// reason, and how many are wrong, for each part of the corpus.
#[derive(Default)]
struct Tally {
    folders: BTreeMap<String, Verdicts>,
    declined: BTreeMap<String, usize>,
    /// The bodies that differ, each by its input and name.
    differences: Vec<String>,
    /// Whether the run has only a part of the corpus.
    partial: bool,
}

#[derive(Default)]
struct Verdicts {
    same: usize,
    declined: usize,
    differs: usize,
    /// Taken by the hd checker, though the Rust checker reported something.
    accepted: usize,
    /// Left by the hd checker, where the Rust checker reported something.
    refused: usize,
    /// In a module of [`UNREACHED`].
    unreached: usize,
}

/// The std modules that the compiler adds to a program by name and that no
/// `use` leads to, so no input's bundle holds them: each body of them is
/// counted apart. A body of any other module that its input does not hold
/// fails the run, unless `HD_STAGE_ONLY` left out what uses the module.
const UNREACHED: [&str; 3] = [
    "std/testing.engine/",
    "std/rt.checked_report/",
    "std/rt.checked_report.pairs/",
];

/// The part of the corpus `file` counts in: its first folder, and for the
/// specification's fixtures their tier.
fn folder(file: &str) -> String {
    let depth = if file.starts_with("spec/conformance/") {
        3
    } else {
        1
    };
    file.split('/').take(depth).collect::<Vec<_>>().join("/")
}

impl Tally {
    /// Counts the lines of a `bodies` record, and gives back those that fail
    /// the run: a body the hd checker wrongly accepts, or one that cannot be
    /// written or was not checked. A body that only differs is counted and
    /// named: the hd checker is tested for the specification's rules, by the
    /// conformance suite and its own tests, not for the Rust checker's TIR.
    fn take(&mut self, file: &str, text: &[u8]) -> Vec<u8> {
        let of = self.folders.entry(folder(file)).or_default();
        let mut rest = Vec::new();
        // Whether the lines are both forms of a body that differs.
        let mut forms = false;
        for line in text.split_inclusive(|b| *b == b'\n') {
            let shown = lossy(line);
            let mut words = shown.trim_end().splitn(3, ' ');
            let row = (
                words.next(),
                words.next().and_then(|n| n.parse::<usize>().ok()),
                words.next(),
            );
            match row {
                (Some("same"), Some(n), None) => of.same += n,
                (Some("refused"), Some(n), None) => of.refused += n,
                (Some("declined"), Some(n), Some(why)) => {
                    of.declined += n;
                    *self.declined.entry(why.to_owned()).or_default() += n;
                }
                (word, ..) => {
                    if let Some(name) = shown.trim_end().strip_prefix("differs ") {
                        of.differs += 1;
                        self.differences.push(format!("{file}: {name}"));
                        forms = true;
                        continue;
                    }
                    forms &= !matches!(
                        word,
                        Some("accepts" | "invalid" | "unwritten" | "unvisited" | "unreached")
                    );
                    if forms {
                        continue;
                    }
                    if word == Some("unreached")
                        && let Some(name) = shown.trim_end().strip_prefix("unreached ")
                        && (self.partial || UNREACHED.iter().any(|m| name.starts_with(m)))
                    {
                        of.unreached += 1;
                        continue;
                    }
                    of.accepted += usize::from(word == Some("accepts"));
                    rest.extend_from_slice(line);
                }
            }
        }
        rest
    }

    fn report(&self, out: &mut String) {
        let _ = writeln!(
            out,
            "  the hd checker's bodies: identical, left to the Rust checker, different, wrongly accepted, refused by both, not reached"
        );
        for (name, v) in &self.folders {
            let _ = writeln!(
                out,
                "    {name}: {}, {}, {}, {}, {}, {}",
                v.same, v.declined, v.differs, v.accepted, v.refused, v.unreached
            );
        }
        let mut reasons: Vec<_> = self.declined.iter().collect();
        hd_base::SliceSort::sort_stable_by_key(reasons.as_mut_slice(), |(why, n)| {
            (std::cmp::Reverse(**n), *why)
        });
        for (why, n) in reasons {
            let _ = writeln!(out, "    {n} {why}");
        }
        for name in &self.differences {
            let _ = writeln!(out, "    differs: {name}");
        }
    }
}

/// The batch records of a stage's output: a header line
/// `VIEW STATUS LENGTH`, then LENGTH bytes of text.
struct Records<'a>(&'a mut dyn BufRead);

impl Iterator for Records<'_> {
    type Item = (String, String, Vec<u8>);

    fn next(&mut self) -> Option<Self::Item> {
        let mut header = String::new();
        self.0.read_line(&mut header).expect("a record header");
        if header.is_empty() {
            return None;
        }
        let mut words = header.trim_end_matches('\n').split(' ');
        let (Some(view), Some(status), Some(len), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            panic!("bad record header `{header}`");
        };
        let len: usize = len.parse().expect("a record length");
        let mut text = vec![0; len];
        self.0.read_exact(&mut text).expect("a whole record");
        Some((view.to_owned(), status.to_owned(), text))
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

/// How many of the largest corpus files `--report` times the lexers on.
const TIMED_FILES: usize = 5;

/// How many lexes of each file the fastest time is taken from.
const TIMED_ROUNDS: usize = 20;

/// `--report`'s lexer and parser times: the self-hosted stage on the
/// release `.cwasm` (`syntax --time`), built by this checkout and by the
/// stage0 compiler ([`stage0`]), against `hd_syntax::lex` and
/// `hd_syntax::parse_lexed`, each the fastest of [`TIMED_ROUNDS`] runs
/// over each of the [`TIMED_FILES`] largest corpus files; and the
/// stage's Wasm size from both compilers. Run after [`run_stage`] wrote
/// the native image; `main_wasm` is the size of the module it built.
fn lexer_times(root: &Path, files: &[String], main_wasm: usize) -> String {
    let mut sized: Vec<(u64, &String)> = files
        .iter()
        .map(|f| (std::fs::metadata(root.join(f)).map_or(0, |m| m.len()), f))
        .collect();
    hd_base::SliceSort::sort_stable_by(sized.as_mut_slice(), |a, b| {
        b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1))
    });
    let largest: Vec<&String> = sized.iter().take(TIMED_FILES).map(|(_, f)| *f).collect();
    let stage = &STAGES[0];
    let dir = scratch(root);
    let image = dir.join(format!("selfhost-{}.cwasm", stage.name));
    let mut args = vec!["--time".to_owned(), TIMED_ROUNDS.to_string()];
    args.extend(
        largest
            .iter()
            .map(|f| root.join(f).to_string_lossy().into_owned()),
    );
    let mut times = String::new();
    run(&image, stage, &args, &mut |output| {
        output
            .read_to_string(&mut times)
            .expect("the stage's times");
    });
    let main = parse_times(&times);
    let mut out = String::new();
    let old = match stage0(root) {
        Ok(hd) => {
            let built = stage0_build(root, &hd, stage, &args);
            let _ = writeln!(
                out,
                "stage0 {} (selfhost/STAGE0): {} Wasm {} bytes, this checkout's {} bytes ({}{} bytes)",
                hd.version,
                stage.name,
                built.wasm_size,
                main_wasm,
                if main_wasm >= built.wasm_size {
                    "+"
                } else {
                    "-"
                },
                main_wasm.abs_diff(built.wasm_size)
            );
            Some(built.times)
        }
        Err(why) => {
            let _ = writeln!(out, "stage0: {why}; its columns are left out");
            None
        }
    };
    let _ = writeln!(
        out,
        "lexer and parser, fastest of {TIMED_ROUNDS} (hd: release .cwasm on Wasmtime, built by this checkout{}; Rust: this test binary's profile):",
        if old.is_some() { " and by stage0" } else { "" }
    );
    for (k, file) in largest.iter().enumerate() {
        let (hd_tokens, hd_lex, hd_nodes, hd_parse) = main[k];
        let bytes = std::fs::read(root.join(file)).expect("a timed file");
        let mut best = Duration::MAX;
        let mut best_parse = Duration::MAX;
        let mut tokens = 0;
        let mut nodes = 0;
        for _ in 0..TIMED_ROUNDS {
            let started = Instant::now();
            let lexed = hd_syntax::lex(&bytes);
            best = best.min(started.elapsed());
            tokens = lexed.tokens.len();
            let started = Instant::now();
            let parsed = hd_syntax::parse_lexed(&bytes, lexed);
            best_parse = best_parse.min(started.elapsed());
            nodes = parsed.tree.len();
        }
        let line = |hd: f64, rust: Duration, stage0: Option<f64>| {
            let rust = rust.as_secs_f64() * 1e9;
            let mut text = format!(
                "hd {:.0} us, Rust {:.0} us, {:.1}x",
                hd / 1e3,
                rust / 1e3,
                hd / rust
            );
            if let Some(old) = stage0 {
                let _ = write!(
                    text,
                    "; stage0-built hd {:.0} us, {:.2}x of it",
                    old / 1e3,
                    hd / old
                );
            }
            text
        };
        let row = old.as_ref().map(|t| t[k]);
        let _ = writeln!(
            out,
            "  {file}: {} bytes, {tokens} tokens (hd {hd_tokens}), {nodes} nodes (hd {hd_nodes})\n    lex: {}\n    parse: {}",
            bytes.len(),
            line(hd_lex, best, row.map(|r| r.1)),
            line(hd_parse, best_parse, row.map(|r| r.3)),
        );
    }
    out
}

/// The lines of `syntax --time`, `FILE BYTES TOKENS LEX_NANOS NODES
/// PARSE_NANOS`, as (tokens, lex ns, nodes, parse ns).
fn parse_times(stdout: &str) -> Vec<(usize, f64, usize, f64)> {
    stdout
        .lines()
        .map(|line| {
            let words: Vec<&str> = line.rsplitn(6, ' ').collect();
            let number = |w: &str| w.parse::<f64>().expect("a number in `syntax --time`");
            (
                words[3].parse().expect("a token count"),
                number(words[2]),
                words[1].parse().expect("a node count"),
                number(words[0]),
            )
        })
        .collect()
}

/// This run's scratch directory.
fn scratch(root: &Path) -> PathBuf {
    option_env!("CARGO_TARGET_TMPDIR").map_or_else(|| root.join("target/tmp"), PathBuf::from)
}

/// The stage0 compiler: the released `hd` that `selfhost/STAGE0` pins.
struct Stage0 {
    hd: PathBuf,
    version: String,
}

/// The stage0 `hd`, named by `HD_STAGE0`, whose `--version` must be the
/// pinned one; or why there is none to measure.
fn stage0(root: &Path) -> Result<Stage0, String> {
    let pin = std::fs::read_to_string(root.join("selfhost/STAGE0")).expect("selfhost/STAGE0");
    let version = pin
        .lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .and_then(|v| v.strip_suffix('"'))
        .expect("a `version = \"...\"` line in selfhost/STAGE0")
        .to_owned();
    let Some(hd) = std::env::var_os("HD_STAGE0") else {
        return Err(format!(
            "set HD_STAGE0 to the released hd {version} to compare with it"
        ));
    };
    let hd = PathBuf::from(hd);
    let output = std::process::Command::new(&hd)
        .arg("--version")
        .output()
        .map_err(|e| format!("HD_STAGE0={}: {e}", hd.display()))?;
    let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if said != format!("hd {version}") {
        return Err(format!(
            "HD_STAGE0={} is `{said}`, not the pinned hd {version}",
            hd.display()
        ));
    }
    Ok(Stage0 { hd, version })
}

/// What the stage0-built stage measures.
struct Stage0Build {
    wasm_size: usize,
    times: Vec<(usize, f64, usize, f64)>,
}

/// Builds the selfhost package with the stage0 `hd`, from a copy of its
/// `hd.toml` and `src/` in the scratch directory, as portable Wasm for
/// its size and as a release `.cwasm`, and runs `syntax` with `args`.
fn stage0_build(root: &Path, stage0: &Stage0, stage: &Stage, args: &[String]) -> Stage0Build {
    let package = scratch(root).join("selfhost-stage0");
    if package.exists() {
        std::fs::remove_dir_all(&package).expect("clear the stage0 package copy");
    }
    let from = root.join("selfhost");
    let mut pending = vec![PathBuf::from("src")];
    while let Some(next) = pending.pop() {
        std::fs::create_dir_all(package.join(&next)).expect("a stage0 package directory");
        for entry in std::fs::read_dir(from.join(&next)).expect("selfhost sources") {
            let name = next.join(entry.expect("directory entry").file_name());
            if from.join(&name).is_dir() {
                pending.push(name);
            } else {
                std::fs::copy(from.join(&name), package.join(&name)).expect("copy a source");
            }
        }
    }
    std::fs::copy(from.join("hd.toml"), package.join("hd.toml")).expect("copy hd.toml");
    let hd = |args: &[&str]| {
        let output = std::process::Command::new(&stage0.hd)
            .args(args)
            .current_dir(&package)
            .output()
            .expect("run the stage0 hd");
        assert!(
            output.status.success(),
            "stage0 hd {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    hd(&[
        "build",
        "--release",
        "--engine",
        "wasmtime",
        "--format",
        "wasm",
    ]);
    let wasm = package.join(format!("build/release/{}.wasm", stage.name));
    let wasm_size = std::fs::read(&wasm).map_or(0, |bytes| bytes.len());
    let mut run = vec!["run", "--release", "--engine", "wasmtime", stage.name, "--"];
    run.extend(args.iter().map(String::as_str));
    let times = parse_times(&lossy(&hd(&run)));
    Stage0Build { wasm_size, times }
}

/// The `fmt` view: what `hd fmt` writes for the file, or for a file that
/// does not parse, `refused` and its diagnostics' starts and codes,
/// sorted, as `selfhost/src/syntax/view.hd` renders it.
fn rust_fmt(text: &str) -> String {
    match hd_fmt::format(text) {
        Ok(formatted) => formatted,
        Err(diagnostics) => {
            let mut refused: Vec<(u32, &str)> = diagnostics
                .iter()
                .map(|d| (d.primary.lo, d.code.as_str()))
                .collect();
            hd_base::SliceSort::sort_stable(refused.as_mut_slice());
            let mut out = "refused\n".to_owned();
            for (lo, code) in refused {
                let _ = writeln!(out, "{lo} {code}");
            }
            out
        }
    }
}

/// The Rust stage's rendering of `view` for a whole file: the stage
/// views of `hd_testkit::stages::whole_view`, and `skim`, the header
/// skeleton (`hd_syntax::skim`) one fact a line, as
/// `selfhost/src/syntax/skim.hd` renders it.
fn rust_view(view: &str, text: &str) -> Option<String> {
    if view == "fmt" {
        return Some(rust_fmt(text));
    }
    if view != "skim" {
        return hd_testkit::stages::whole_view(view, text);
    }
    let skim = hd_syntax::skim(text.as_bytes());
    let mut out = String::new();
    let _ = writeln!(out, "source_hash {:032x}", skim.source_hash.0);
    let _ = writeln!(out, "api_text_hash {:032x}", skim.api_text_hash.0);
    let _ = writeln!(out, "template_text_hash {:032x}", skim.template_text_hash.0);
    let _ = writeln!(out, "token_hash {:032x}", skim.token_hash.0);
    let _ = writeln!(out, "broken {}", skim.broken);
    out.push_str("code_lines");
    for start in &skim.code_lines {
        let _ = write!(out, " {start}");
    }
    out.push('\n');
    for body in &skim.bodies {
        let _ = writeln!(
            out,
            "body {} {} {} {} {:?}",
            body.header_start, body.body_start, body.body_end, body.header_indent, body.kind
        );
    }
    for (lo, hi) in &skim.uses {
        let _ = writeln!(out, "use {lo} {hi}");
    }
    for (lo, hi) in &skim.test_uses {
        let _ = writeln!(out, "test_use {lo} {hi}");
    }
    Some(out)
}

/// The check stage's inputs, one bundle file each under the scratch
/// directory: for each corpus file outside `lib/std/`, the interface blob
/// of its module (`hd_resolve::encode_items`) from a `Goal::Analyze` build
/// of an `app` package that holds [`BATCH`] corpus files, each as its own
/// module `f<k>.hd`; and when the corpus holds `lib/std/` files, one
/// bundle per std unit, from an analyze build of std itself as the root
/// package. A bundle is a unit count, then each unit's path and blob
/// (`hd_base::wire`). The self-hosted resolve stage will write the same
/// blobs, and replace these builds (#3384).
///
/// Cost: one analyze build per batch over one store and one [`Reuse`],
/// so std is read and decoded once; each build's fixed work over std (its
/// skim, method index and context metadata, about 10 ms) is paid per
/// batch, not per file. Then one write of each bundle.
///
/// [`Reuse`]: hd_driver::Reuse
fn interface_inputs(root: &Path, files: &[String]) -> Vec<(String, PathBuf)> {
    let dir = scratch(root).join("selfhost-check");
    std::fs::create_dir_all(&dir).expect("the check input directory");
    let store = hd_cache::MemoryStore::default();
    // The first build's interners and unit interfaces, which every later
    // build adopts: std is read and decoded once, not once per file.
    let reuse = hd_driver::Reuse::default();
    // Every body these builds check records its unifier calls and its
    // solver goals, which the `unify` and `solve` views replay
    // ([`hd_types::replay`], [`hd_types::solve_replay`]).
    hd_types::replay::record_bodies(true);
    let write = |name: &str, units: &[&Unit], bodies: &[Recorded]| {
        let mut w = hd_base::wire::Writer::default();
        w.len_of(units);
        for (path, blob) in units {
            w.str(path);
            w.blob(blob);
        }
        w.len_of(bodies);
        for body in bodies {
            w.str(&body.name);
            w.blob(&body.unify);
            w.blob(&body.solve);
            w.blob(&body.tir);
            w.blob(&body.finish);
        }
        let path = dir.join(format!("{name}.bin"));
        std::fs::write(&path, &w.bytes).expect("write a check input");
        path
    };
    let own: Vec<(usize, &String)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.starts_with("lib/std/"))
        .collect();
    let mut inputs = Vec::new();
    for chunk in own.chunks(BATCH) {
        // Each file is one module of the batch's package, `app.f<k>`.
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", "");
        let mut module = BTreeMap::new();
        for &(k, file) in chunk {
            let Ok(text) = std::fs::read_to_string(root.join(file)) else {
                continue;
            };
            sources.insert(&format!("f{k}.hd"), &text);
            module.insert(format!("app.f{k}"), (k, file));
        }
        let host = hd_testkit::serial_host(&sources, &store);
        let packages = hd_driver::Packages {
            reuse: Some(&reuse),
            ..hd_driver::Packages::default()
        };
        let goal = hd_driver::Goal::Analyze;
        let units = hd_driver::build_packages(&host, "app", &packages, &goal).ifaces;
        let mut by_file: BTreeMap<usize, Vec<&Unit>> = BTreeMap::new();
        for unit in &units {
            if let Some(&(k, _)) = module.get(&unit.0) {
                by_file.entry(k).or_default().push(unit);
            }
        }
        let mut bodies = route_bodies(|m| module.get(m).map(|&(k, _)| k));
        for (k, file) in module.into_values() {
            let units = by_file.remove(&k).unwrap_or_default();
            let recorded = bodies.remove(&k).unwrap_or_default();
            inputs.push((file.clone(), write(&k.to_string(), &units, &recorded)));
        }
    }
    if files.iter().any(|f| f.starts_with("lib/std/")) {
        let sources = hd_testkit::std_sources();
        let host = hd_testkit::serial_host(&sources, &store);
        let packages = hd_driver::Packages::default();
        let goal = hd_driver::Goal::Analyze;
        let units = hd_driver::build_packages(&host, "std", &packages, &goal).ifaces;
        let index: BTreeMap<&str, usize> = (units.iter().enumerate())
            .map(|(k, u)| (u.0.as_str(), k))
            .collect();
        let mut bodies = route_bodies(|m| index.get(m).copied());
        for (k, unit) in units.iter().enumerate() {
            let recorded = bodies.remove(&k).unwrap_or_default();
            let path = write(&format!("std-{k}"), &[unit], &recorded);
            inputs.push((format!("std unit {}", unit.0), path));
        }
    }
    hd_types::replay::record_bodies(false);
    drop(hd_types::replay::take_recorded());
    inputs
}

/// The conformance cases the suite links, by path under
/// `spec/conformance/`: the `runtime` phase of `cases.tsv`. A `parse` or
/// `type` case is only checked there, so the emit stage leaves it out too.
/// gap: #3394, a by-value type of N bytes costs O(N) compile memory, so
/// the `type accept` case at `types.limit.value-size` cannot be linked.
fn linked_conformance(root: &Path) -> BTreeSet<String> {
    let table =
        std::fs::read_to_string(root.join("spec/conformance/cases.tsv")).expect("cases.tsv");
    (table.lines().skip(1))
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let path = cols.next()?;
            (cols.next()? == "runtime").then(|| path.to_owned())
        })
        .collect()
}

/// The emit stage's inputs: per batch of [`BATCH`] corpus files, the
/// layouts one fixture link of the batch laid out, with the program's
/// answers it read (`hd_layout::replay`), on Wasm32 and on Wasm64. Each
/// file is one module of the batch's package, `app.f<k>`, and every
/// module's definitions are roots of the link (`Goal::Fixture`). A file
/// that does not build leaves its batch: the build's error diagnostics
/// name it, and the batch builds again without it. The run prints how many
/// files each error left out, and lists them in `left-out.txt` beside the
/// inputs. A file that uses a runtime module, which only std may
/// (`module.rt.std-only`), is a module of a std build,
/// `std.rt_tests.f<k>`, in batches of their own after the others.
///
/// Cost: per target, one fixture build per batch over one store and one
/// [`Reuse`], plus one per round that drops files with errors; a batch
/// whose error names no file is split in two, so a file that fails alone
/// costs O(log batch) builds.
///
/// [`Reuse`]: hd_driver::Reuse
fn emit_inputs(root: &Path, files: &[String]) -> Vec<(String, PathBuf)> {
    let dir = scratch(root).join("selfhost-emit");
    std::fs::create_dir_all(&dir).expect("the emit input directory");
    let linked = linked_conformance(root);
    let whole = std::env::var("HD_SELFHOST_EMIT").is_ok_and(|v| v == "all")
        || std::env::var_os("HD_STAGE_ONLY").is_some();
    let stride = if whole { 1 } else { EMIT_STRIDE };
    let own: Vec<(usize, String)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.starts_with("lib/std/"))
        .filter(|(_, f)| {
            f.strip_prefix("spec/conformance/")
                .is_none_or(|c| linked.contains(c))
        })
        .enumerate()
        .filter(|(n, (_, f))| n % stride == 0 || EMIT_ALWAYS.contains(&f.as_str()))
        .map(|(_, kf)| kf)
        .filter_map(|(k, f)| Some((k, std::fs::read_to_string(root.join(f)).ok()?)))
        .collect();
    let (std, app): (Vec<_>, Vec<_>) =
        (own.into_iter()).partition(|(_, text)| uses_runtime_module(text));
    hd_layout::replay::record_links(true);
    let mut inputs = Vec::new();
    // Each file left out, by target, with the error that did it.
    let mut left_out: BTreeMap<(String, &str), String> = BTreeMap::new();
    for target in [hd_driver::WasmTarget::Wasm32, hd_driver::WasmTarget::Wasm64] {
        let name = match target {
            hd_driver::WasmTarget::Wasm32 => "wasm32",
            hd_driver::WasmTarget::Wasm64 => "wasm64",
        };
        let store = hd_cache::MemoryStore::default();
        let reuse = hd_driver::Reuse::default();
        // The last is built first.
        let mut pending: Vec<Vec<&(usize, String)>> = (std.chunks(emit_batch()))
            .chain(app.chunks(emit_batch()))
            .map(|c| c.iter().collect())
            .collect();
        let mut batch = 0;
        while let Some(chunk) = pending.pop() {
            match fixture_link(&store, &reuse, target, &chunk) {
                Linked::Recorded(bytes) => {
                    let path = dir.join(format!("{name}-{batch}.bin"));
                    std::fs::write(&path, &bytes).expect("write an emit input");
                    inputs.push((format!("emit batch {batch} {name}"), path));
                    batch += 1;
                }
                Linked::Drop(bad) => {
                    for (k, why) in &bad {
                        left_out.insert((files[*k].clone(), name), why.clone());
                    }
                    let kept: Vec<_> = (chunk.into_iter())
                        .filter(|(k, _)| !bad.contains_key(k))
                        .collect();
                    if !kept.is_empty() {
                        pending.push(kept);
                    }
                }
                Linked::Split | Linked::Panicked if chunk.len() > 1 => {
                    let (a, b) = chunk.split_at(chunk.len() / 2);
                    pending.push(b.to_vec());
                    pending.push(a.to_vec());
                }
                stopped => {
                    let k = chunk[0].0;
                    let why = match stopped {
                        Linked::Panicked => PANICKED,
                        _ => "no Wasm",
                    };
                    left_out.insert((files[k].clone(), name), why.to_owned());
                }
            }
        }
    }
    // The files left out, by folder and then by the error.
    let mut why: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut list = String::new();
    for ((file, target), code) in &left_out {
        let folder = why.entry(top_folder(file)).or_default();
        *folder.entry(code).or_default() += 1;
        let _ = writeln!(list, "{file}\t{target}\t{code}");
    }
    std::fs::write(dir.join("left-out.txt"), list).expect("write the files left out");
    eprintln!(
        "selfhost emit: {} files on 2 targets, {} left out of a link",
        std.len() + app.len(),
        left_out.len(),
    );
    for (folder, codes) in &why {
        let n: usize = codes.values().sum();
        eprintln!("  {folder}: left out {n}: {codes:?}");
    }
    hd_layout::replay::record_links(false);
    drop(hd_layout::replay::take_recorded());
    let panicked: Vec<_> = (left_out.iter())
        .filter(|(_, why)| *why == PANICKED)
        .map(|((file, target), _)| format!("{file} on {target}"))
        .collect();
    assert!(
        panicked.is_empty(),
        "the compiler panicked on {panicked:#?}"
    );
    inputs
}

/// What one fixture build of a batch gave ([`fixture_link`]).
enum Linked {
    /// The link's recording.
    Recorded(Vec<u8>),
    /// The files whose errors stopped the build, with each one's first.
    Drop(BTreeMap<usize, String>),
    /// An error that names no file of the batch.
    Split,
    /// The build panicked.
    Panicked,
}

/// Why a file on which the build panicked is left out.
const PANICKED: &str = "compiler panic";

/// Whether `text` has a `use` of a runtime module, `std.rt` or one under
/// it, as `hd_resolve::known::runtime_module` names them.
fn uses_runtime_module(text: &str) -> bool {
    (text.lines())
        .filter_map(|line| line.trim_start().strip_prefix("use std.rt"))
        .any(|rest| rest.is_empty() || rest.starts_with(['.', ' ']))
}

/// One fixture build of `chunk`, each file the module `f<k>` of a package
/// of its own, or a runtime test module of std's.
fn fixture_link(
    store: &hd_cache::MemoryStore,
    reuse: &hd_driver::Reuse,
    target: hd_driver::WasmTarget,
    chunk: &[&(usize, String)],
) -> Linked {
    let in_std = chunk.iter().any(|(_, text)| uses_runtime_module(text));
    let (mut sources, package, dir) = if in_std {
        (hd_testkit::std_sources(), "std", "rt_tests/")
    } else {
        let mut own = hd_project::MemorySources::default();
        own.insert("main.hd", "");
        (own, "app", "")
    };
    for (k, text) in chunk {
        sources.insert(&format!("{dir}f{k}.hd"), text);
    }
    let host = hd_testkit::serial_host(&sources, store);
    let packages = hd_driver::Packages {
        reuse: Some(reuse),
        wasm_target: target,
        ..hd_driver::Packages::default()
    };
    let goal = hd_driver::Goal::Fixture {
        modules: (chunk.iter())
            .map(|(k, _)| format!("{}f{k}", dir.replace('/', ".")))
            .collect(),
    };
    // A build that panics is a compiler bug, which the run reports under
    // the file it stops on once every other file is linked, and fails on.
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hd_driver::build_packages(&host, package, &packages, &goal)
    }));
    let mut recorded = hd_layout::replay::take_recorded();
    let Ok(out) = built else {
        drop(hd_layout::replay::take_pending());
        return Linked::Panicked;
    };
    if out.wasm.is_some()
        && let Some(bytes) = recorded.pop()
    {
        return Linked::Recorded(bytes);
    }
    let d = &out.diags;
    let mut bad: BTreeMap<usize, String> = BTreeMap::new();
    for i in (0..d.severity.len()).filter(|&i| d.severity[i] == hd_diag::Severity::Error) {
        let file = (out.files.get(d.primary[i].file.idx()))
            .and_then(|f| f.rsplit('/').next())
            .and_then(|f| f.strip_prefix('f')?.strip_suffix(".hd")?.parse().ok());
        if let Some(k) = file {
            bad.entry(k)
                .or_insert_with(|| d.code[i].as_str().to_owned());
        }
    }
    if bad.is_empty() {
        Linked::Split
    } else {
        Linked::Drop(bad)
    }
}

/// One body's recordings, named `PATH KIND`: its unifier calls
/// ([`hd_types::replay`]) and its solver goals
/// ([`hd_types::solve_replay`]).
use hd_types::replay::{Ending, Recorded};

/// The bodies the last build recorded, by the input their module is:
/// `input` maps a module path (`app.f3`) to the input number. A body of another module (`main.hd`, a dependency) is left out.
fn route_bodies(input: impl Fn(&str) -> Option<usize>) -> BTreeMap<usize, Vec<Recorded>> {
    let mut by: BTreeMap<usize, Vec<Recorded>> = BTreeMap::new();
    for body in hd_types::replay::take_recorded() {
        // A body path's module segments come first, `/`-separated; its
        // module is the longest prefix that names an input.
        let segments: Vec<&str> = body.name.split('/').collect();
        let k = (1..segments.len())
            .rev()
            .find_map(|n| input(&segments[..n].join(".")));
        if let Some(k) = k {
            by.entry(k).or_default().push(body);
        }
    }
    by
}

/// The resolve stage's inputs, one bundle file each under the scratch
/// directory, with the Rust stage's views of them: for each corpus file
/// outside `lib/std/`, the units of a traced interface-only build
/// ([`hd_driver::Packages::resolve_trace`]) of an `app` package that
/// holds [`BATCH`] corpus files, each as its own module `f<k>.hd`; first,
/// std's units, each from the build that built it. A bundle is its units'
/// bundles in build order, and each view is their views in the same order.
///
/// Cost: one interface-only build per batch over one store and one
/// [`Reuse`], so each std unit is built, traced and decoded once and each
/// build's fixed work over std is paid per batch, not per file (E10's
/// check inputs, d9ea9ec8fb). Then one write of each bundle.
///
/// [`Reuse`]: hd_driver::Reuse
fn program_inputs(root: &Path, files: &[String]) -> (Vec<(String, PathBuf)>, Vec<[String; 6]>) {
    let dir = scratch(root).join("selfhost-resolve");
    std::fs::create_dir_all(&dir).expect("the resolve input directory");
    let store = hd_cache::MemoryStore::default();
    // The first build's interners and unit interfaces, which every later
    // build adopts.
    let reuse = hd_driver::Reuse::default();
    let analyze = |sources: &hd_project::MemorySources| {
        let host = hd_testkit::serial_host(sources, &store);
        let packages = hd_driver::Packages {
            resolve_trace: true,
            reuse: Some(&reuse),
            ..hd_driver::Packages::default()
        };
        // Interfaces only: no body is checked.
        hd_driver::granted_c_providers(&host, "app", &packages, &|_| false)
            .0
            .resolve_traces
    };
    let keep_views = std::env::var_os("HD_SELFHOST_VIEWS").is_some();
    let write = |name: String, file: &str, units: &[hd_driver::ResolveTrace]| {
        let mut bundle = Vec::new();
        let [
            mut scope,
            mut items,
            mut iface,
            mut diags,
            mut held,
            mut module,
        ] = [const { String::new() }; 6];
        for unit in units {
            bundle.extend_from_slice(&unit.bundle);
            scope.push_str(&unit.scope);
            items.push_str(&unit.items);
            iface.push_str(&unit.iface);
            diags.push_str(&unit.diags);
            held.push_str(&unit.held);
            module.push_str(&unit.module);
        }
        let path = dir.join(file);
        std::fs::write(&path, &bundle).expect("write a resolve input");
        if keep_views {
            let mut views = String::new();
            for (view, text) in [
                ("scope", &scope),
                ("items", &items),
                ("iface", &iface),
                ("diags", &diags),
                ("held", &held),
                ("module", &module),
            ] {
                let _ = write!(views, "{view} ok {}\n{text}", text.len());
            }
            std::fs::write(path.with_extension("views"), views).expect("write the Rust views");
        }
        ((name, path), [scope, items, iface, diags, held, module])
    };
    let own: Vec<(usize, &String)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.starts_with("lib/std/"))
        .collect();
    let mut inputs = Vec::new();
    // Each build builds the std units it reaches that no earlier build
    // did, after the ones they use: in this order, each comes after its
    // dependencies.
    let mut std_units: Vec<hd_driver::ResolveTrace> = Vec::new();
    for chunk in own.chunks(BATCH) {
        // Each file is one module of the batch's package, `app.f<k>`.
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", "");
        let mut module = BTreeMap::new();
        for &(k, file) in chunk {
            let Ok(text) = std::fs::read_to_string(root.join(file)) else {
                continue;
            };
            sources.insert(&format!("f{k}.hd"), &text);
            module.insert(format!("app.f{k}"), (k, file));
        }
        let mut by_file: BTreeMap<usize, Vec<hd_driver::ResolveTrace>> = BTreeMap::new();
        for trace in analyze(&sources) {
            if is_std_unit(&trace.unit) {
                std_units.push(trace);
            } else if let Some(&(k, _)) = module.get(&trace.unit) {
                by_file.entry(k).or_default().push(trace);
            }
        }
        for (k, file) in module.into_values() {
            let units = by_file.remove(&k).unwrap_or_default();
            inputs.push(write(file.clone(), &format!("{k}.bundle"), &units));
        }
    }
    if std_units.is_empty() {
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", "");
        std_units = analyze(&sources)
            .into_iter()
            .filter(|t| is_std_unit(&t.unit))
            .collect();
    }
    inputs.insert(0, write("std units".to_owned(), "std.bundle", &std_units));
    inputs.into_iter().unzip()
}

/// The bodies stage's inputs: each program input's bundle
/// ([`program_inputs`]) with the finished TIR of every body the Rust
/// checker made of the same modules ([`interface_inputs`]): the bundle,
/// a body count, then each body's name and bytes (`hd_tir::wire`), empty
/// for a body the Rust checker reported something of.
///
/// Cost: the two input builds, and one copy of each bundle.
fn body_inputs(root: &Path, files: &[String]) -> Vec<(String, PathBuf)> {
    let dir = scratch(root).join("selfhost-bodies");
    std::fs::create_dir_all(&dir).expect("the bodies input directory");
    // Each file's recorded bodies, and std's under the first input's name.
    let mut recorded: BTreeMap<String, Vec<(String, Vec<u8>)>> = BTreeMap::new();
    let mut with_std = files.to_vec();
    if !with_std.iter().any(|f| f.starts_with("lib/std/")) {
        with_std.push("lib/std/".to_owned());
    }
    for (name, path) in interface_inputs(root, &with_std) {
        let bytes = std::fs::read(&path).expect("a check input");
        std::fs::remove_file(&path).expect("remove a check input");
        let name = if name.starts_with("std unit ") {
            "std units".to_owned()
        } else {
            name
        };
        let mut r = hd_base::wire::Reader::new(&bytes);
        for _ in 0..r.count() {
            let _ = r.str();
            let _ = r.blob();
        }
        let bodies = recorded.entry(name.clone()).or_default();
        for _ in 0..r.count() {
            let body = r.str().to_owned();
            let _ = r.blob();
            let _ = r.blob();
            let tir = r.blob().to_vec();
            let ending = r.blob().last().copied();
            let clean = !tir.is_empty()
                && [Ending::Unfinished, Ending::Clean]
                    .iter()
                    .any(|e| ending == Some(*e as u8));
            // A body the Rust checker reported something of goes in with
            // no TIR: the hd checker must decline it.
            bodies.push((body, if clean { tir } else { Vec::new() }));
        }
    }
    let (programs, _) = program_inputs(root, files);
    let mut inputs = Vec::new();
    for (k, (name, path)) in programs.into_iter().enumerate() {
        let bundle = std::fs::read(&path).expect("a resolve input");
        let bodies = recorded.remove(&name).unwrap_or_default();
        let mut w = hd_base::wire::Writer::default();
        w.blob(&bundle);
        w.len_of(&bodies);
        for (body, tir) in &bodies {
            w.str(body);
            w.blob(tir);
        }
        let path = dir.join(format!("{k}.bin"));
        std::fs::write(&path, &w.bytes).expect("write a bodies input");
        inputs.push((name, path));
    }
    inputs
}

/// Whether a unit path names a unit of std.
fn is_std_unit(path: &str) -> bool {
    path == "std" || path.starts_with("std/") || path.starts_with("std.")
}

/// A unit interface a build leaves: its path and blob.
type Unit = (String, std::sync::Arc<[u8]>);

/// How many corpus files one analyze build of the check inputs takes,
/// each as its own module: past about 64 the fixed work per build is
/// under a fifth of the total, and a batch stays small enough that one
/// file's impls rarely meet another's.
const BATCH: usize = 64;

/// The emit stage's default sample: every 32nd file it would link, so
/// a default run links about 5 batches per target in place of 138.
const EMIT_STRIDE: usize = 32;

/// The files the default sample links beside every [`EMIT_STRIDE`]th: one
/// for each unit a run over every file found wrong.
const EMIT_ALWAYS: [&str; 1] =
    ["crates/hd_driver/tests/cases/scope/inlined-dispose-copied-per-exit.hd"];

/// The emit stage's batch size: [`BATCH`], or `HD_SELFHOST_BATCH` to
/// measure a smaller one.
fn emit_batch() -> usize {
    std::env::var("HD_SELFHOST_BATCH")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(BATCH)
}

/// The Rust rendering of a check-stage view of one bundle
/// ([`interface_inputs`]).
fn check_view(view: &str, bundle: &[u8]) -> String {
    let mut out = String::new();
    let mut r = hd_base::wire::Reader::new(bundle);
    for _ in 0..r.count() {
        let unit = r.str().to_owned();
        let blob = r.blob();
        if view == "types" {
            let _ = writeln!(out, "unit {unit} {}", blob.len());
            unit_types(blob, &mut out);
        }
    }
    if view == "types" {
        return out;
    }
    for _ in 0..r.count() {
        let body = r.str().to_owned();
        let calls = r.blob();
        let goals = r.blob();
        let tir = r.blob();
        let finish = r.blob();
        if view == "tir-finish" {
            let _ = writeln!(out, "body {body} {}", finish.len());
            tir_finish(finish, tir, &mut out);
            continue;
        }
        if view == "tir-read" {
            let _ = writeln!(out, "body {body} {}", tir.len());
            tir_read(tir, &mut out);
            continue;
        }
        if view == "solve" {
            // The recorded answers are the reference: a stage that solves
            // every goal as the Rust solver did prints no line for them.
            // A recording that could not be written is empty.
            let _ = writeln!(out, "body {body} {}", goals.len());
            if goals.is_empty() {
                out.push_str("unrecorded\n");
            }
            continue;
        }
        assert_eq!(view, "unify", "a check-stage view");
        let recording = calls;
        let _ = writeln!(out, "body {body} {}", recording.len());
        match hd_types::replay::replay(recording) {
            Some(text) => out.push_str(&text),
            None => out.push_str("malformed\n"),
        }
    }
    out
}

/// The `tir-read` view of one body's wire form (`hd_tir::wire`), as
/// `selfhost/src/tir/view.hd` renders it: the body read into fresh
/// tables, the verifier's findings, whether it writes back the same
/// bytes, its two hashes, and its text form (`hd_check::render`), with
/// fields by number. Cost: one read, one write and one print of the body.
fn tir_read(bytes: &[u8], out: &mut String) {
    if bytes.is_empty() {
        out.push_str("unrecorded\n");
        return;
    }
    let pool = hd_types::InternPool::new();
    let paths = hd_intern::PathTable::new();
    let syms = paths.symbols();
    let Some(body) = hd_tir::wire::read_body(bytes, &pool, &paths, &syms) else {
        out.push_str("malformed\n");
        return;
    };
    for e in hd_tir::ir::verify_checked(&body) {
        let _ = writeln!(out, "invariant {} at {}: {}", e.invariant, e.inst, e.what);
    }
    let again = hd_tir::wire::write_body(&body, &pool, &paths, &syms);
    let same = again.is_ok_and(|b| b == bytes);
    let _ = writeln!(
        out,
        "reencode {}",
        if same { "identical" } else { "differs" }
    );
    let _ = writeln!(
        out,
        "hash {:032x} content {:032x}",
        hd_tir::wire::tir_hash(bytes).0,
        hd_tir::wire::content_hash(bytes).0
    );
    let known = hd_resolve::KnownItems::new(&paths);
    let names = hd_resolve::Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    out.push_str(&hd_check::render(&names, &body, &|_, _| None));
}

/// The `tir-finish` view of one body, as `selfhost/src/tir/finish.hd`
/// renders it: whether the checker's last steps, run again on the body it
/// recorded before them (`hd_check`'s `finish_input`), give the finished
/// body's bytes, then the read-mark verifier's findings on that body, and
/// on it with each `copy` read a `move`, which breaks the rules in most
/// bodies. Cost: the steps', and two walks of the marks.
fn tir_finish(input: &[u8], finished: &[u8], out: &mut String) {
    use hd_tir::ir::{CaptureMode, ReadMode, Tag, marks};
    use hd_tir::own::loans::{Holder, Site, place};
    if input.is_empty() || finished.is_empty() {
        out.push_str("unrecorded\n");
        return;
    }
    let pool = hd_types::InternPool::new();
    let paths = hd_intern::PathTable::new();
    let syms = paths.symbols();
    let mut r = hd_base::wire::Reader::new(input);
    let Some(mut b) = hd_tir::wire::read_body(r.blob(), &pool, &paths, &syms) else {
        out.push_str("malformed\n");
        return;
    };
    b.cap_mode = (0..r.count())
        .map(|_| match r.u8() {
            0 => CaptureMode::Copy,
            1 => CaptureMode::Move,
            _ => CaptureMode::Shared,
        })
        .collect();
    let sites: Vec<Site> = (0..r.count())
        .map(|_| Site {
            at: r.u32(),
            word: r.u32(),
            activate: r.u32(),
        })
        .collect();
    let rows: Vec<(Holder, u32)> = (0..r.count())
        .map(|_| {
            let local = r.u8() == 1;
            let at = r.u32();
            let holder = if local {
                Holder::Local(at)
            } else {
                Holder::Value(at)
            };
            (holder, r.u32())
        })
        .collect();
    let transfers = (0..r.count()).map(|_| r.u32()).collect();
    place(&mut b, &sites, &rows, &transfers).expect("the loans the checker placed");
    hd_tir::ir::root_places(&mut b, None, &mut hd_tir::ir::RootTables::default());
    let same = hd_tir::wire::write_body(&b, &pool, &paths, &syms).is_ok_and(|w| w == finished);
    let _ = writeln!(out, "finish {}", if same { "identical" } else { "differs" });
    let mut findings = |b: &hd_tir::Body| {
        let mut errs: Vec<(u32, String)> = marks::verify_marks(b, &mut |_| true)
            .into_iter()
            .map(|e| (e.inst, e.what))
            .collect();
        hd_base::SliceSort::sort_stable(errs.as_mut_slice());
        for (inst, what) in errs {
            let _ = writeln!(out, "marks {inst} {what}");
        }
    };
    findings(&b);
    for i in 0..b.len() {
        if b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Copy as u32 {
            b.data[i][1] = ReadMode::Move as u32;
        }
    }
    findings(&b);
}

/// The wire row tags (`hd_types::wire`'s `tag`) of a type list and a row.
const LIST_TAG: u8 = 9;
const ROW_TAG: u8 = 14;

/// The path kinds' names, by `hd_intern::PathKind` number.
const PATH_KINDS: [&str; 8] = [
    "package", "module", "item", "member", "variant", "impl", "hidden", "text",
];

/// The `types` view of one interface blob, as `selfhost/src/types/view.hd`
/// renders it: the blob's entry-local tables (`hd_types::wire`), read
/// into a fresh pool, path table and interner, one row a line, each with
/// what this run interned it as; then the tables written again from
/// those items, in row order, which must give the same bytes, and in
/// reverse row order, whose bytes are hashed. Cost: one read of the
/// tables and two writes, O(table bytes) but for each row key's
/// content-order encoding.
fn unit_types(blob: &[u8], out: &mut String) {
    use hd_base::wire::{Reader, Writer};
    use hd_types::wire::{TableWriter, Tables};
    use hd_types::{AdtId, Inputs, RowId, Ty, TyData, TyList};
    let pool = hd_types::InternPool::new();
    let paths = hd_intern::PathTable::new();
    let syms = paths.symbols();
    let mut r = Reader::new(blob);
    let Some(t) = Tables::read(&mut r, &pool, &paths, &syms) else {
        out.push_str("malformed\n");
        return;
    };
    let end = r.pos();
    let tags = row_tags(&blob[..end]);
    for (k, &p) in t.paths.iter().enumerate() {
        let parent = paths.parent(p);
        let parent = parent
            .get()
            .map_or("-".to_owned(), |q| format!("p{}", q.raw()));
        let _ = writeln!(
            out,
            "path {k} p{} {parent} {} {:032x} {}",
            p.raw(),
            PATH_KINDS[paths.kind(p) as usize],
            paths.hash(p).0,
            paths.segment(p)
        );
    }
    for (k, &s) in t.syms.iter().enumerate() {
        let _ = writeln!(out, "sym {k} s{} {}", s.raw(), syms.resolve(s));
    }
    let types = pool.types();
    let ids = |items: &[Ty]| {
        items
            .iter()
            .map(|t| format!("#{}", t.0))
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (k, (&tag, &id)) in tags.iter().zip(&t.rows).enumerate() {
        if tag == LIST_TAG {
            let _ = writeln!(out, "list {k} #{id} [{}]", ids(pool.list_items(TyList(id))));
            continue;
        }
        if tag == ROW_TAG {
            let d = pool.row_data(RowId(id));
            let params: Vec<String> = d
                .params
                .iter()
                .map(|p| format!("p{}:{}", p.owner.raw(), p.index))
                .collect();
            let _ = writeln!(
                out,
                "row {k} #{id} keys [{}] params [{}]",
                ids(&d.keys),
                params.join(" ")
            );
            continue;
        }
        let t = Ty(id);
        let desc = match pool.get(t) {
            TyData::Prim(p) => format!("prim {}", p.name()),
            TyData::Never => "never".to_owned(),
            TyData::Poison => "poison".to_owned(),
            TyData::Adt(adt, args) => match adt {
                AdtId::Declared(d) => format!("adt declared p{} #{}", d.raw(), args.0),
                AdtId::Sum => format!("adt sum #{}", args.0),
                AdtId::Product { rest: false } => format!("adt product #{}", args.0),
                AdtId::Product { rest: true } => format!("adt rest #{}", args.0),
            },
            TyData::Fn {
                params,
                result,
                row,
                suspends,
                inputs,
                deps,
            } => {
                let inputs = match inputs {
                    Inputs::Fixed => "fixed",
                    Inputs::Rest => "rest",
                    Inputs::Tuple => "tuple",
                };
                let words = |w: &[u32]| w.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
                let deps = types.deps_of(deps).map_or("none".to_owned(), |(i, o)| {
                    format!("[{}] [{}]", words(i), words(o))
                });
                format!(
                    "fn #{} #{} #{} suspends={suspends} inputs={inputs} deps={deps}",
                    params.0, result.0, row.0
                )
            }
            TyData::TraitValue {
                def,
                args,
                bindings,
            } => {
                let bindings: Vec<String> = bindings
                    .iter()
                    .map(|(d, b)| format!("p{}=#{}", d.raw(), b.0))
                    .collect();
                format!("trait p{} #{} [{}]", def.raw(), args.0, bindings.join(" "))
            }
            TyData::Opaque {
                owner,
                site,
                borrows,
                args,
                bound,
            } => format!(
                "opaque p{} site={site} borrows={borrows} #{} #{}",
                owner.raw(),
                args.0,
                bound.0
            ),
            TyData::Closure {
                item,
                sub,
                args,
                sig,
                captures,
                writes,
            } => format!(
                "closure p{} sub={sub} #{} #{} #{} writes={writes}",
                item.raw(),
                args.0,
                sig.0,
                captures.0
            ),
            TyData::Param(p) => format!("param p{} {}", p.owner.raw(), p.index),
            TyData::Const(v) => format!("const {} {}", v.prim().name(), v.bits()),
            TyData::Assoc {
                assoc,
                trait_,
                self_ty,
                args,
            } => format!(
                "assoc p{} p{} #{} #{}",
                assoc.raw(),
                trait_.raw(),
                self_ty.0,
                args.0
            ),
            TyData::Ref {
                inner,
                mutable,
                counted,
            } => {
                let kind = match (counted, mutable) {
                    (false, false) => "ref",
                    (false, true) => "ref_mut",
                    (true, false) => "cref",
                    (true, true) => "cref_mut",
                };
                format!("{kind} #{}", inner.0)
            }
            TyData::Infer(v) => format!("infer {}", v.raw()),
            TyData::Canon(i) => format!("canon {i}"),
            TyData::Row(r) => format!("rowty #{}", r.0),
            TyData::Context(r) => format!("context #{}", r.0),
        };
        let mut flags = String::new();
        for (set, letter) in [
            (types.has_infer(t), 'i'),
            (types.has_poison(t), 'x'),
            (types.has_param(t), 'p'),
            (types.has_assoc(t), 'a'),
            (types.has_canon(t), 'c'),
            (types.has_ref(t), 'r'),
            (types.has_opaque(t), 'o'),
            (types.has_fn(t), 'f'),
        ] {
            if set {
                flags.push(letter);
            }
        }
        if flags.is_empty() {
            flags.push('-');
        }
        let _ = writeln!(
            out,
            "ty {k} #{id} {desc} {flags} d{} s{}/{}",
            types.depth(t),
            types.ref_slots(t),
            types.fn_written_slots(t)
        );
    }
    // Writes every path, symbol and row again into a fresh writer, in row
    // order or reversed; `None` when a row does not write.
    let rewrite = |reverse: bool| -> Option<Vec<u8>> {
        let mut w = TableWriter::new(&pool, &paths, &syms);
        for &p in &t.paths {
            w.path(p);
        }
        for &s in &t.syms {
            w.sym(s);
        }
        let n = t.rows.len();
        for k in 0..n {
            let k = if reverse { n - 1 - k } else { k };
            let id = t.rows[k];
            let written = match tags[k] {
                LIST_TAG => w.list(TyList(id)).is_ok(),
                ROW_TAG => w.row_id(RowId(id)).is_ok(),
                _ => w.ty(Ty(id)).is_ok(),
            };
            if !written {
                return None;
            }
        }
        let mut bytes = Writer::default();
        w.write(&mut bytes);
        Some(bytes.bytes)
    };
    match rewrite(false) {
        Some(bytes) if bytes == blob[..end] => {
            let _ = writeln!(out, "reencode {} identical", bytes.len());
        }
        Some(bytes) => {
            let at = bytes.iter().zip(blob).take_while(|(a, b)| a == b).count();
            let _ = writeln!(out, "reencode {} differs at {at}", bytes.len());
        }
        None => out.push_str("reencode error\n"),
    }
    match rewrite(true) {
        Some(bytes) => {
            let _ = writeln!(
                out,
                "reverse {} {:032x}",
                bytes.len(),
                hd_base::hash128(&bytes).0
            );
        }
        None => out.push_str("reverse error\n"),
    }
    let _ = writeln!(out, "rest {}", blob.len() - end);
}

/// The tag of each type row of the tables `tables` holds: its paths and
/// symbols are skipped, then each row's tag is read and its words skipped.
fn row_tags(tables: &[u8]) -> Vec<u8> {
    let mut r = hd_base::wire::Reader::new(tables);
    for _ in 0..r.count() {
        r.u32();
        r.u8();
        r.str();
    }
    for _ in 0..r.count() {
        r.str();
    }
    let mut tags = Vec::new();
    for _ in 0..r.count() {
        tags.push(r.u8());
        let n = r.count();
        r.skip(4 * n);
    }
    tags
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
    // The package's `[host]` table: `host.Compiler`, the trait its
    // `syntax-stage` reaches the compiler through (#3389).
    let host_packages = vec![hd_driver::HostPackage {
        package: 0,
        identity: "selfhost".to_owned(),
        versioned_source: None,
        declarations: hd_project::parse_manifest(&manifest)
            .expect("selfhost/hd.toml parses")
            .host,
        manifest: "hd.toml".to_owned(),
    }];
    let packages = hd_driver::Packages {
        entries,
        host_packages,
        target: ENGINE,
        level: hd_driver::OptLevel::Optimized,
        build_profile: hd_driver::BuildProfile::Release,
        checked: std::env::var_os("HD_SELFHOST_CHECKED").is_some(),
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

/// The engine the stages run on.
#[cfg(feature = "wasmtime")]
const ENGINE: hd_driver::EngineTarget = hd_driver::EngineTarget::Wasmtime;
#[cfg(not(feature = "wasmtime"))]
const ENGINE: hd_driver::EngineTarget = hd_driver::EngineTarget::V8;

/// The bytes of arguments one Node process takes: the corpus's paths
/// together pass the 1 MiB a macOS process may start with.
#[cfg(not(feature = "wasmtime"))]
const ARG_BYTES: usize = 512 << 10;

/// Writes the stage's module, which [`run`] gives to Node.
#[cfg(not(feature = "wasmtime"))]
fn native_image(root: &Path, stage: &Stage, wasm: &[u8]) -> PathBuf {
    let dir = scratch(root);
    std::fs::create_dir_all(&dir).expect("the test scratch directory");
    let path = dir.join(format!("selfhost-{}.wasm", stage.name));
    std::fs::write(&path, wasm).expect("write the stage's module");
    path
}

/// Runs the stage's module on Node and gives its standard output to `read`
/// as it is printed.
#[cfg(not(feature = "wasmtime"))]
fn run(module: &Path, stage: &Stage, args: &[String], read: &mut dyn FnMut(&mut dyn BufRead)) {
    let (mode, rest) = args.split_first().expect("a stage mode");
    let rest: Vec<&Path> = rest.iter().map(Path::new).collect();
    // Inputs of one directory are named from it: their full paths pass
    // what one process may start with.
    let dir = rest.first().and_then(|first| first.parent());
    let dir = dir.filter(|dir| rest.iter().all(|path| path.parent() == Some(*dir)));
    let rest: Vec<&std::ffi::OsStr> = rest
        .iter()
        .map(|path| match dir {
            Some(_) => path.file_name().expect("an input file"),
            None => path.as_os_str(),
        })
        .collect();
    let output = NodeOutput {
        module,
        stage,
        mode,
        dir,
        rest: &rest,
        child: None,
    };
    read(&mut std::io::BufReader::with_capacity(64 << 10, output));
}

/// The joined standard output of the Node processes that run a stage over
/// its inputs, one after another. The first argument is the stage's mode,
/// which each process gets; the inputs are split over as many processes as
/// [`ARG_BYTES`] asks for, but for a program stage, whose first input (std)
/// serves the rest. A process that fails panics with its status, below its
/// own standard error.
///
/// Cost: one Node process per [`ARG_BYTES`] of input paths.
#[cfg(not(feature = "wasmtime"))]
struct NodeOutput<'a> {
    module: &'a Path,
    stage: &'a Stage,
    mode: &'a str,
    /// The working directory, when `rest` is named from it.
    dir: Option<&'a Path>,
    rest: &'a [&'a std::ffi::OsStr],
    child: Option<std::process::Child>,
}

#[cfg(not(feature = "wasmtime"))]
impl NodeOutput<'_> {
    fn start(&mut self) -> std::io::Result<std::process::Child> {
        let mut bytes = 0;
        let fits = self
            .rest
            .iter()
            .take_while(|a| {
                bytes += a.len() + 1;
                bytes <= ARG_BYTES
            })
            .count();
        let (now, later) = self.rest.split_at(fits);
        assert!(
            later.is_empty() || (!now.is_empty() && self.stage.input != Input::Programs),
            "selfhost {}: its inputs' paths pass one process's arguments",
            self.stage.name
        );
        self.rest = later;
        // cost: one Node process per `ARG_BYTES` of input paths.
        let mut command = hd_testkit::node::command();
        if let Some(dir) = self.dir {
            command.current_dir(dir);
        }
        command
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
            .arg(self.module)
            .arg(self.mode)
            .args(now)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .spawn()
    }
}

#[cfg(not(feature = "wasmtime"))]
impl Read for NodeOutput<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let mut child = match self.child.take() {
                Some(child) => child,
                None if self.rest.is_empty() => return Ok(0),
                None => self.start()?,
            };
            let count = child.stdout.as_mut().expect("piped").read(into)?;
            if count > 0 {
                self.child = Some(child);
                return Ok(count);
            }
            let status = child.wait()?;
            assert!(
                status.success(),
                "selfhost {} ended with {status}",
                self.stage.name
            );
        }
    }
}

/// Precompiles the stage and writes it as a `.cwasm` native image under
/// the target directory, which [`run`] maps.
#[cfg(feature = "wasmtime")]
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

/// Runs the native image with `args`, every capability granted, and gives
/// its standard output to `read` as it is printed: the stage runs on its
/// own thread and writes to a pipe. A nonzero exit fails the run.
#[cfg(feature = "wasmtime")]
#[allow(unsafe_code)]
fn run(image: &Path, stage: &Stage, args: &[String], read: &mut dyn FnMut(&mut dyn BufRead)) {
    let native = hd_run::artifact::Native::open(image).expect("open the native image");
    let setup = hd_run::HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args: args.to_vec(),
        program: stage.name.to_owned(),
    };
    let (output, out) = std::io::pipe().expect("a pipe for the stage's output");
    let err = Capture::default();
    let io = hd_run_wasmtime::HostIo {
        out: Box::new(out),
        err: Box::new(err.clone()),
        input: None,
    };
    let runs = || {
        let options = hd_run_wasmtime::RunOptions::default();
        // SAFETY: `native_image` wrote this image from this process's own
        // precompile a moment ago, and nothing rewrites it while it is mapped.
        let end = unsafe { hd_run_wasmtime::run_native(&native, &setup, io, &options) }
            .expect("run the stage");
        let stderr = lossy(&err.take());
        assert!(
            matches!(end, hd_run::RunEnd::Exit(0)),
            "selfhost {} ended with {end:?}: {stderr}",
            stage.name
        );
    };
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(hd_sched::pool::WORKER_STACK)
            .spawn_scoped(scope, runs)
            .expect("the stage's thread");
        read(&mut std::io::BufReader::with_capacity(64 << 10, output));
    });
}

/// A shared byte sink for a run's standard stream.
#[cfg(feature = "wasmtime")]
#[derive(Clone, Default)]
struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

#[cfg(feature = "wasmtime")]
impl Capture {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().expect("capture lock"))
    }
}

#[cfg(feature = "wasmtime")]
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
