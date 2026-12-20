use hd_run::case::{CaseRun, PanicInfo};

#[derive(Clone, Debug, Default)]
pub struct BodyResult {
    pub status: i64,
    pub trapped: bool,
    /// A runtime ignored outcome and its reason, distinct from a panic.
    pub skipped: Option<String>,
    pub ended: bool,
    pub stdout: String,
    pub stderr: String,
    pub us: u64,
    pub panic: Option<PanicInfo>,
    /// A Wasm trap's frames, innermost first: function index and module
    /// byte offset (`crates/hd_wasm/DESIGN.md` §15.9).
    pub frames: Vec<(u32, u32)>,
}

/// The record of one body's run, before a property or a table adds its
/// parts.
pub(crate) fn case_run(test: u32, body: BodyResult) -> CaseRun {
    CaseRun {
        test,
        status: body.status,
        trapped: body.trapped,
        skipped: body.skipped,
        stdout: body.stdout,
        stderr: body.stderr,
        us: body.us,
        panic: body.panic,
        frames: body.frames,
        ..CaseRun::default()
    }
}
