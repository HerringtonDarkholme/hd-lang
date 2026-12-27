//! The rules of a running program that are written in hd (`selfhost/src/run`),
//! and what does a job of them: the program that [`install`] gave, since the
//! engine that runs it is above this crate. An embedder whose grants have
//! entries, or an application's consent, installs an `hd_stages::Rules`, as
//! `hd` does.

/// Answers what a job asks for.
pub type Ask<'a> = &'a mut dyn FnMut(&[u8]) -> Vec<u8>;

/// Does a job (`selfhost/src/run/jobs.hd`), or says why it could not. Threads
/// ask at once.
pub type Rules = fn(&[u8], Ask<'_>) -> Result<Vec<u8>, String>;

static RULES: std::sync::OnceLock<Rules> = std::sync::OnceLock::new();

/// Gives the rules, for the rest of the process. The first ones stay.
pub fn install(rules: Rules) {
    let _ = RULES.set(rules);
}

/// The answer to `job`, with `ask` for what it asks.
///
/// # Panics
/// The rules failed, or none are installed: no access goes unchecked.
pub(crate) fn answer(job: &[u8], ask: Ask<'_>) -> Vec<u8> {
    let rules = RULES
        .get()
        .expect("`hd_run::rules::install` has the rules of a run");
    rules(job, ask).unwrap_or_else(|why| panic!("{why}"))
}
