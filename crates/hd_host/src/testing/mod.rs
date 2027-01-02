//! The test providers and their state, separate from the engine's stores: the
//! `TestRunner`, `TestExecution` and `TestEngine` imports (`provider.rs`),
//! the property engine's instance (`engine.rs`), a case's
//! shared state (`state.rs`), its snapshot and temporary files
//! (`files.rs`), the case
//! runner (`runner.rs`), and the program that makes host calls for a case
//! (`serving.rs`). The results and their JSON-line protocol are
//! `hd_run::case`'s. A property retains one successful instance;
//! failing/discarded bodies poison it. Node currently creates a fresh
//! instance for every body.

pub(crate) mod case;
pub(crate) mod engine;
pub(crate) mod files;
pub(crate) mod provider;
pub(crate) mod runner;
pub mod serving;
pub(crate) mod state;

pub use case::BodyResult;
pub use engine::PropertyEngine;
pub use hd_run::case::{CaseRun, PanicInfo, Recorded, Snapshot, TestCase};
pub use runner::{BodyRunner, execute_case};
pub use state::State;
