//! What [`modules`], [`reports`] and [`places`] call: the hd program that
//! [`install_lexer`] gave.

/// Does the jobs of [`modules`], [`reports`] and [`places`], or says why it could not.
#[derive(Clone, Copy)]
pub struct Lexer {
    pub modules: fn(&[u8], Ask<'_>) -> Result<Vec<u8>, String>,
    pub reports: fn(&[u8], Ask<'_>) -> Result<Vec<u8>, String>,
    pub places: fn(&[u8], Ask<'_>) -> Result<Vec<u8>, String>,
}

/// Answers a request that a job makes.
pub type Ask<'a> = &'a mut dyn FnMut(&[u8]) -> Vec<u8>;

static LEXER: std::sync::OnceLock<Lexer> = std::sync::OnceLock::new();

/// Gives them what they call, for the rest of the process. The first one
/// stays.
pub fn install_lexer(lexer: Lexer) {
    let _ = LEXER.set(lexer);
}

/// The answer to `job`, about the modules of a build
/// (`selfhost/src/modules/job.hd`), whose requests `ask` answers.
///
/// # Errors
/// The program failed, or none is installed.
pub fn modules(job: &[u8], ask: Ask<'_>) -> Result<Vec<u8>, String> {
    (installed()?.modules)(job, ask)
}

/// The order and the reports of a run's diagnostics
/// (`selfhost/src/diag/settled.hd`), as `ask` gives the texts of its files.
///
/// # Errors
/// The program failed, or none is installed.
pub fn reports(job: &[u8], ask: Ask<'_>) -> Result<Vec<u8>, String> {
    (installed()?.reports)(job, ask)
}

/// Where the code of a linked module stands in its sources
/// (`selfhost/src/diag/frames.hd`), as `ask` tells of its modules.
///
/// # Errors
/// The program failed, or none is installed.
pub fn places(job: &[u8], ask: Ask<'_>) -> Result<Vec<u8>, String> {
    (installed()?.places)(job, ask)
}

fn installed() -> Result<&'static Lexer, String> {
    LEXER
        .get()
        .ok_or_else(|| "no lexer is installed".to_owned())
}
