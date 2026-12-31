//! What the runner is asked to run, and what it answers.

use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub enum Work {
    Entry { scenario: Option<String> },
    Tests { cases: Vec<TestCase> },
}

#[derive(Serialize, Deserialize)]
pub struct TestCase {
    pub file: String,
    pub kind: String,
    pub ignored: bool,
    pub expect_panic: Option<String>,
    pub run: Option<(u32, u32)>,
}

/// What a program wrote, and its status.
pub struct Ran {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
