//! One test case's result as a runner reports it, the same for every
//! engine: the Node test host's JSON line (`host/cases.ts`) and the
//! wasmtime runner's record (`hd_run_wasmtime::testing`).

use std::path::PathBuf;

use serde_json::Value;

/// One case as a runner runs it: the numbers `i` and `j` it passes to the
/// exports `hd.test(i, ctx)` and `hd.test.init(j)`, its own temporary
/// directory (`cli.test.env.temp-dir`), which the runner makes on the
/// case's first `temp_dir` call, the base seed of a property test case
/// (`cli.test.seed`), and where its snapshot files are.
#[derive(Clone, Debug, Default)]
pub struct TestCase {
    pub test: u32,
    pub init: u32,
    /// The registration function: `it`, `it_each`, `it_prop` or
    /// `it_prop_with`. Only an `it_each` case runs rows.
    pub kind: String,
    /// The panic category the case expects, which a property's failure
    /// passes with, unshrunk and unsaved (`std-testing.prop.expect-panic`).
    pub expect_panic: Option<String>,
    /// The program's frame classes (`crate::frames::LineTable::classes`),
    /// which a property failure's origin reads (`std-testing.prop.origin`).
    pub frames: std::sync::Arc<str>,
    /// With none, the runner makes one under the system's.
    pub temp_dir: Option<PathBuf>,
    pub seed: Option<i64>,
    /// `hd test --shrink-fresh`: every shrink attempt runs in a fresh
    /// instance (`cli.test.shrink-fresh`).
    pub shrink_fresh: bool,
    /// With none, a `snapshot` call fails, naming no file.
    pub snapshot: Option<Snapshot>,
}

impl TestCase {
    /// A property case's regression file
    /// (`std-testing.prop.regression-file`), as [`Snapshot::regression`]
    /// gives it.
    #[must_use]
    pub fn regression(&self) -> Option<(PathBuf, String)> {
        self.seed?;
        self.snapshot.as_ref().map(Snapshot::regression)
    }
}

/// Where a case's snapshot files are (`std-testing.snapshot-file.path`):
/// `<root>/<folder>/<slug>-<n>.snap`, and whether this is an update run,
/// which records them (`std-testing.snapshot-file.missing`).
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub root: PathBuf,
    /// `__snapshots__/<module>`, as a message shows it.
    pub folder: String,
    /// `__regressions__/<module>`, where a property case keeps its file
    /// `<slug>` (`std-testing.prop.regression-file`).
    pub regressions: String,
    pub slug: String,
    pub update: bool,
}

impl Snapshot {
    /// The directory of the snapshot files.
    #[must_use]
    pub fn dir(&self) -> PathBuf {
        self.root.join(&self.folder)
    }

    /// A property case's regression file, and its name as a message shows
    /// it, relative to the package.
    #[must_use]
    pub fn regression(&self) -> (PathBuf, String) {
        let shown = format!("{}/{}", self.regressions, self.slug);
        (self.root.join(&shown), shown)
    }
}

/// One finished case, or one row of an `it_each` case, as the test host
/// reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaseRun {
    pub test: u32,
    pub status: i64,
    pub trapped: bool,
    /// A runtime ignored outcome and its reason.
    pub skipped: Option<String>,
    pub stdout: String,
    pub stderr: String,
    pub us: u64,
    /// An `it_each` row: its index and the table's row count
    /// (`std-testing.it-each.name`). A table with no rows is one result
    /// with `rows` 0 and no outcome.
    pub row: Option<(u32, u32)>,
    /// A failed property's input, shrunk when applicable, as `Debug` shows it
    /// (`std-testing.prop.failure-input`).
    pub input: Option<String>,
    /// A shrunk failure's counters (`std-testing.prop.counters`).
    pub shrink: Option<String>,
    pub failure: Option<String>,
    /// A Wasm trap's frames, innermost first: function index and module
    /// byte offset (`crates/hd_wasm/DESIGN.md` §15.9).
    pub frames: Vec<(u32, u32)>,
    /// A trapped run's panic as the host recorded it, which the runner
    /// judges instead of the report on standard error.
    pub panic: Option<PanicInfo>,
    /// The snapshots an update run recorded in this case, in call order
    /// (`cli.test.snapshot.update`).
    pub snapshots: Vec<Recorded>,
    /// A notice for the case's report, such as an ignored regression file
    /// (`std-testing.prop.regression-unsupported`).
    pub notice: Option<String>,
    /// Cases dropped past the property draw limit.
    pub overruns: Option<String>,
}

/// A failing `snapshot` call that an update run recorded instead of
/// failing at: the text `std.testing.snapshot_site` wrote, its site and
/// the text it compared (`parsed` of `selfhost/src/command/test_update.hd`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    pub text: String,
}

/// A panic's category and message as the host recorded them: its report,
/// `panic: CATEGORY: MESSAGE`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanicInfo {
    pub category: String,
    pub message: String,
}

impl PanicInfo {
    /// The panic of a host's recorded report, the text after `panic: `:
    /// `CATEGORY: MESSAGE` and a newline, or `CATEGORY` alone. The
    /// category is the compiler's or the host's, never program text, so
    /// the first `: ` ends it; the message is the rest, whatever it holds.
    #[must_use]
    pub fn from_report(report: &str) -> Self {
        let report = report.strip_suffix('\n').unwrap_or(report);
        let (category, message) = report.split_once(": ").unwrap_or((report, ""));
        Self {
            category: category.to_owned(),
            message: message.to_owned(),
        }
    }
}

impl CaseRun {
    /// Whether this is the case's last result: a case's only one, or its
    /// table's last row.
    #[must_use]
    pub fn last(&self) -> bool {
        self.row.is_none_or(|(row, rows)| row + 1 >= rows)
    }

    /// Reads one result line of the test host's JSON-line protocol.
    pub fn from_json_line(line: &str) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(line).map_err(|e| format!("test result JSON: {e}"))?;
        let object = value
            .as_object()
            .ok_or("test result must be a JSON object")?;
        let integer = |name: &str| {
            object
                .get(name)
                .and_then(Value::as_u64)
                .ok_or_else(|| format!("test result {name} must be a nonnegative integer"))
        };
        let small = |name: &str| {
            integer(name).and_then(|n| {
                u32::try_from(n).map_err(|_| format!("test result {name} exceeds u32"))
            })
        };
        let string = |name: &str| {
            object
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("test result {name} must be a string"))
        };
        let test = small("test")?;
        let row = if object.contains_key("row") || object.contains_key("rows") {
            Some((small("row")?, small("rows")?))
        } else {
            None
        };
        if let Some((row, rows)) = row {
            if (rows == 0 && row != 0) || (rows != 0 && row >= rows) {
                return Err("test result row is outside its table".into());
            }
            if rows == 0 {
                return Ok(Self {
                    test,
                    row: Some((0, 0)),
                    ..Self::default()
                });
            }
        }
        let status = object
            .get("status")
            .and_then(Value::as_i64)
            .ok_or("test result status must be an integer")?;
        let trapped = object
            .get("trapped")
            .and_then(Value::as_bool)
            .ok_or("test result trapped must be a boolean")?;
        let input = if object.contains_key("input") {
            Some(string("input")?)
        } else {
            None
        };
        // A panicked run's `category` and `message`, which the runner reads
        // instead of the report on standard error.
        let panic = if object.contains_key("category") {
            Some(PanicInfo {
                category: string("category")?,
                message: string("message")?,
            })
        } else {
            None
        };
        let frames = match object.get("frames") {
            None => Vec::new(),
            Some(v) => v
                .as_array()
                .ok_or("test result frames must be an array")?
                .iter()
                .map(|pair| {
                    let n = |i: usize| {
                        pair.get(i)
                            .and_then(Value::as_u64)
                            .and_then(|n| u32::try_from(n).ok())
                    };
                    n(0).zip(n(1))
                        .ok_or("a test result frame must be two u32 numbers")
                })
                .collect::<Result<_, _>>()?,
        };
        // The snapshots an update run recorded: a line for each, its text
        // as a JSON string (`host/cases.ts`).
        let snapshots = match object.get("updates") {
            None => Vec::new(),
            Some(v) => v
                .as_str()
                .ok_or("test result updates must be a string")?
                .split('\n')
                .map(|line| {
                    let actual = serde_json::from_str(line)
                        .map_err(|_| "a test result update is malformed".to_owned())?;
                    Ok(Recorded { text: actual })
                })
                .collect::<Result<_, String>>()?,
        };
        Ok(Self {
            test,
            status,
            trapped,
            skipped: object
                .contains_key("skipped")
                .then(|| string("skipped"))
                .transpose()?,
            stdout: string("stdout")?,
            stderr: string("stderr")?,
            us: integer("us")?,
            row,
            failure: if object.contains_key("failure") {
                Some(string("failure")?)
            } else {
                None
            },
            input,
            panic,
            frames,
            snapshots,
            notice: object
                .contains_key("notice")
                .then(|| string("notice"))
                .transpose()?,
            overruns: object
                .contains_key("overruns")
                .then(|| string("overruns"))
                .transpose()?,
            shrink: object
                .contains_key("shrink")
                .then(|| string("shrink"))
                .transpose()?,
        })
    }

    #[must_use]
    pub fn to_json_line(&self) -> String {
        use std::fmt::Write as _;
        if self.row == Some((0, 0)) {
            return format!("{{\"test\":{},\"row\":0,\"rows\":0}}", self.test);
        }
        let stdout = serde_json::to_string(&self.stdout).expect("serialize string");
        let stderr = serde_json::to_string(&self.stderr).expect("serialize string");
        let mut line = format!(
            "{{\"test\":{},\"status\":{},\"trapped\":{},\"stdout\":{stdout},\"stderr\":{stderr},\"us\":{}",
            self.test, self.status, self.trapped, self.us
        );
        if let Some((row, rows)) = self.row {
            write!(line, ",\"row\":{row},\"rows\":{rows}").expect("write string");
        }
        if let Some(panic) = &self.panic {
            write!(
                line,
                ",\"category\":{},\"message\":{}",
                serde_json::to_string(&panic.category).expect("serialize string"),
                serde_json::to_string(&panic.message).expect("serialize string")
            )
            .expect("write string");
        }
        if let Some(failure) = &self.failure {
            write!(
                line,
                ",\"failure\":{}",
                serde_json::to_string(failure).expect("serialize string")
            )
            .expect("write result");
        }
        for (key, text) in [
            ("input", &self.input),
            ("notice", &self.notice),
            ("overruns", &self.overruns),
            ("shrink", &self.shrink),
            ("skipped", &self.skipped),
        ] {
            if let Some(text) = text {
                let text = serde_json::to_string(text).expect("serialize string");
                write!(line, ",\"{key}\":{text}").expect("write string");
            }
        }
        if !self.frames.is_empty() {
            let frames: Vec<String> = self
                .frames
                .iter()
                .map(|(f, off)| format!("[{f},{off}]"))
                .collect();
            write!(line, ",\"frames\":[{}]", frames.join(",")).expect("write string");
        }
        if !self.snapshots.is_empty() {
            let records: Vec<String> = self
                .snapshots
                .iter()
                .map(|r| serde_json::to_string(&r.text).expect("serialize string"))
                .collect();
            write!(
                line,
                ",\"updates\":{}",
                serde_json::to_string(&records.join("\n")).expect("serialize string")
            )
            .expect("write string");
        }
        line.push('}');
        line
    }

    /// All JSON-observable fields except measured microseconds and raw
    /// frames, whose depth differs by engine on an exhausted stack.
    #[must_use]
    pub fn equivalent(&self, other: &Self) -> bool {
        let panic = |run: &Self| {
            run.panic
                .as_ref()
                .map(|p| (p.category.clone(), p.message.clone()))
        };
        self.failure == other.failure
            && panic(self) == panic(other)
            && self.test == other.test
            && self.status == other.status
            && self.trapped == other.trapped
            && self.skipped == other.skipped
            && self.stdout == other.stdout
            && self.stderr == other.stderr
            && self.row == other.row
            && self.input == other.input
            && self.overruns == other.overruns
            && self.shrink == other.shrink
            && self
                .snapshots
                .iter()
                .map(|r| &r.text)
                .eq(other.snapshots.iter().map(|r| &r.text))
    }
}

#[cfg(test)]
#[path = "case_tests.rs"]
mod tests;
