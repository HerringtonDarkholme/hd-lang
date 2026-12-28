//! One test case's result as a runner reports it, the same for every
//! engine: the Node test host's JSON line (`host/cases.ts`) and the
//! wasmtime runner's record (`hd_run_wasmtime::testing`).

use std::path::PathBuf;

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
    /// The program's frame classes (`hd_driver::Positions::classes`),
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
    /// byte offset (`docs/compiler/wasm.md` §15.9).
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
}
