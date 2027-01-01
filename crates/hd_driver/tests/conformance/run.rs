//! What the runner is asked to run, and what it answers.

use serde::Deserialize;

#[derive(Deserialize)]
pub enum Work {
    Entry { scenario: Option<String> },
    Tests { cases: Vec<TestCase> },
}

#[derive(Deserialize)]
pub struct TestCase {
    /// The native engine alone asks it, for the rights that the case has.
    #[cfg(feature = "native")]
    pub file: String,
    pub kind: String,
    pub run: Option<(u32, u32)>,
}

/// What a program wrote, and its status.
pub struct Ran {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
