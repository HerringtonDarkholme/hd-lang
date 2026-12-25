//! The specification's conformance suite with ported stages in place of the
//! Rust ones (#3384): the judge of a stage is that programs behave as the
//! specification says, not that its output equals the Rust stage's.
//!
//! ```sh
//! HD_SELFHOST=check HD_CONFORMANCE_ONLY=ref. HD_CONFORMANCE_ENGINE=wasmtime-only \
//!     cargo test -p hd_command --features stage-conformance --test stage_conformance
//! ```
//!
//! The selection, engine, pipeline and checked-mode variables are the
//! suite's own (`hd_driver/tests/conformance.rs`). Without `HD_SELFHOST` it
//! does nothing; an empty one judges the stages that always run, the front
//! and the code stage.
//!
//! A pass says nothing of a body that the Rust stages took, so each case is
//! kept with what the stages left to Rust and why, one JSON object a line,
//! as the case finishes:
//!
//! ```json
//! {"case": "lang/a.hd", "verdict": "pass", "made": 3,
//!  "declined": [{"stage": "check", "item": "app.f Function", "why": "loop"}]}
//! ```
//!
//! The file is `HD_CONFORMANCE_RECORD`, else `stage-conformance.jsonl` in the
//! target folder's `tmp`. A run that stops keeps the cases it finished, and
//! the next one skips them; the first line names the compiler, the stages, the
//! mode and the inputs, and a file of others starts again. With
//! `HD_CONFORMANCE_SECONDS` no case starts after that time, so 0 only prints
//! the summary of what is kept. The summary covers every selected case and
//! names the ones without a verdict, and the run fails while there are any.
//! It also names those that only `HD_CONFORMANCE_TARGET=wasm64` runs, which
//! need a run, and a record, of their own.
//!
//! What std's units leave to Rust is on the first case that builds them,
//! since the cases of a process share its store.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hd_base::SliceSort as _;
use hd_base::stage_log::{Left, StageLog, logged};
use serde_json::{Value, json};

#[allow(dead_code, unused_imports)]
#[path = "../../hd_driver/tests/conformance.rs"]
mod conformance;

/// The variables that select cases or name this run's files, which change no
/// case's verdict.
const SELECTION: [&str; 6] = [
    "HD_CONFORMANCE_ONLY",
    "HD_CONFORMANCE_TIER",
    "HD_CONFORMANCE_PHASE",
    "HD_CONFORMANCE_SHARD",
    "HD_CONFORMANCE_RECORD",
    "HD_CONFORMANCE_SECONDS",
];

/// What the verdicts of a run depend on: the stages, this program, the
/// mode, and the stamps of the fixtures, std and the hosts.
///
/// cost: one stat of each input, about 10,000 files.
fn run_key() -> String {
    let mode: BTreeMap<String, String> = std::env::vars()
        .filter(|(name, _)| {
            name.starts_with("HD_CONFORMANCE_") && !SELECTION.contains(&name.as_str())
        })
        .collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = vec![std::env::current_exe().expect("this program's path")];
    paths.extend(["spec/conformance", "lib/std", "host"].map(|dir| root.join(dir)));
    let mut stamps = BTreeSet::new();
    while let Some(path) = paths.pop() {
        let stat =
            std::fs::metadata(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        if stat.is_dir() {
            let entries = std::fs::read_dir(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            paths.extend(entries.map(|e| e.expect("a folder's entry").path()));
            continue;
        }
        let changed = stat.modified().expect("a file's time");
        let since = changed
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        stamps.insert((
            path.to_string_lossy().into_owned(),
            stat.len(),
            since.as_nanos(),
        ));
    }
    let stages = hd_driver::selfhost::identity();
    let key = format!("{stages:?} {mode:?} {stamps:?}");
    format!("{:032x}", hd_base::hash128(key.as_bytes()).0)
}

/// One finished case.
struct Done {
    /// `pass`, or the verdict as `KNOWN_FAILURES.tsv` names it.
    verdict: String,
    made: u64,
    left: Vec<(String, String, String)>,
}

impl Done {
    fn new(verdict: String, log: StageLog) -> Done {
        // A body that several uses ask for is left once.
        let left: BTreeSet<_> = (log.left.into_iter())
            .map(|Left { stage, item, why }| (stage.to_owned(), item, why))
            .collect();
        Done {
            verdict,
            made: log.made,
            left: left.into_iter().collect(),
        }
    }

    fn line(&self, case: &str) -> String {
        let declined: Vec<Value> = (self.left.iter())
            .map(|(stage, item, why)| json!({"stage": stage, "item": item, "why": why}))
            .collect();
        let (verdict, made) = (&self.verdict, self.made);
        format!(
            "{}\n",
            json!({"case": case, "verdict": verdict, "made": made, "declined": declined})
        )
    }

    /// The case and result of a line; `None` for one that a stopped run left
    /// torn.
    fn read(line: &str) -> Option<(String, Done)> {
        let row: Value = serde_json::from_str(line).ok()?;
        let text = |v: &Value, name: &str| Some(v.get(name)?.as_str()?.to_owned());
        let left = (row.get("declined")?.as_array()?.iter())
            .map(|d| Some((text(d, "stage")?, text(d, "item")?, text(d, "why")?)))
            .collect::<Option<_>>()?;
        let done = Done {
            verdict: text(&row, "verdict")?,
            made: row.get("made")?.as_u64()?,
            left,
        };
        Some((text(&row, "case")?, done))
    }
}

struct Record {
    path: PathBuf,
    until: Option<Instant>,
    kept: BTreeMap<String, Done>,
    now: Mutex<Now>,
}

/// What this process adds.
struct Now {
    file: File,
    done: BTreeMap<String, Done>,
    /// The selected cases that `kept` has.
    skipped: BTreeSet<String>,
    missing: BTreeSet<String>,
    elsewhere: BTreeSet<String>,
}

impl Record {
    /// Opens the file at `path`, whose cases count when they are of the run
    /// `key`.
    fn open(path: PathBuf, key: &str, seconds: Option<u64>) -> std::io::Result<Record> {
        let head = json!({ "run": key }).to_string();
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let same = old.lines().next() == Some(&head);
        let mut file = File::options()
            .create(true)
            .append(same)
            .write(true)
            .truncate(!same)
            .open(&path)?;
        if !same {
            writeln!(file, "{head}")?;
        } else if !old.ends_with('\n') {
            writeln!(file)?;
        }
        let kept = (same.then_some(old.as_str()).into_iter())
            .flat_map(str::lines)
            .filter_map(Done::read)
            .collect();
        Ok(Record {
            path,
            until: seconds.map(|s| Instant::now() + Duration::from_secs(s)),
            kept,
            now: Mutex::new(Now {
                file,
                done: BTreeMap::new(),
                skipped: BTreeSet::new(),
                missing: BTreeSet::new(),
                elsewhere: BTreeSet::new(),
            }),
        })
    }

    /// Prints one line for each failed and missing case and for each reason,
    /// tab-separated, then the totals.
    fn summary(&self) {
        let now = self.now.lock().expect("the record");
        let kept = (self.kept.iter()).filter(|(case, _)| now.skipped.contains(*case));
        let all: BTreeMap<_, _> = kept.chain(&now.done).collect();
        let mut reasons: BTreeMap<(&str, &str), u64> = BTreeMap::new();
        let (mut failed, mut declined, mut made) = (0, 0, 0);
        for (case, done) in &all {
            made += done.made;
            declined += usize::from(!done.left.is_empty());
            for (stage, _, why) in &done.left {
                *reasons.entry((stage, why)).or_default() += 1;
            }
            if done.verdict != "pass" {
                failed += 1;
                println!("failed\t{case}\t{}", done.verdict.escape_debug());
            }
        }
        let mut reasons: Vec<_> = reasons.into_iter().collect();
        reasons.sort_stable_by_key(|&(why, n)| (std::cmp::Reverse(n), why));
        for ((stage, why), n) in &reasons {
            println!("reason\t{n}\t{stage}\t{}", why.escape_debug());
        }
        for case in &now.missing {
            println!("missing\t{case}");
        }
        for case in &now.elsewhere {
            println!("other target\t{case}");
        }
        println!(
            "summary\tpassed {}\tfailed {failed}\tcases with declines {declined}\tdeclined {}\tmade {made}\tmissing {}\tother target {}\t{}",
            all.len() - failed,
            reasons.iter().map(|(_, n)| n).sum::<u64>(),
            now.missing.len(),
            now.elsewhere.len(),
            self.path.display()
        );
    }
}

impl conformance::Record for Record {
    fn elsewhere(&self, path: &str) {
        let mut now = self.now.lock().expect("the record");
        now.elsewhere.insert(path.to_owned());
    }

    fn judge(&self, path: &str, run: &mut dyn FnMut() -> String) -> Option<String> {
        if let Some(done) = self.kept.get(path) {
            let mut now = self.now.lock().expect("the record");
            now.skipped.insert(path.to_owned());
            return Some(done.verdict.clone());
        }
        if self.until.is_some_and(|until| Instant::now() >= until) {
            let mut now = self.now.lock().expect("the record");
            now.missing.insert(path.to_owned());
            return None;
        }
        let (verdict, log) = logged(run);
        let done = Done::new(verdict.clone(), log);
        let mut now = self.now.lock().expect("the record");
        now.file
            .write_all(done.line(path).as_bytes())
            .expect("write the record");
        now.done.insert(path.to_owned(), done);
        Some(verdict)
    }
}

fn main() {
    // The process cases run this executable with `--help` as their child.
    // Without an answer of its own, each child would judge the suite again.
    if std::env::args().skip(1).any(|arg| arg == "--help") {
        println!("Judges the ported stages named by HD_SELFHOST with the conformance suite.");
        return;
    }
    if std::env::var_os("HD_SELFHOST").is_none() {
        println!("no HD_SELFHOST: nothing to judge");
        return;
    }
    hd_command::install_stages().expect("the ported stages");
    let path = std::env::var_os("HD_CONFORMANCE_RECORD").map_or_else(
        || Path::new(env!("CARGO_TARGET_TMPDIR")).join("stage-conformance.jsonl"),
        PathBuf::from,
    );
    let seconds = std::env::var("HD_CONFORMANCE_SECONDS").ok().map(|s| {
        s.parse()
            .expect("HD_CONFORMANCE_SECONDS is a number of seconds")
    });
    let record = Record::open(path.clone(), &run_key(), seconds)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let judged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        conformance::judge_the_suite(Some(&record));
    }));
    record.summary();
    if let Err(why) = judged {
        std::panic::resume_unwind(why);
    }
}
