//! The test providers and their state, separate from Wasmtime stores: the
//! `TestRunner`, `TestExecution` and `TestEngine` imports (`provider.rs`),
//! the property engine's instance (`engine.rs`), a case's
//! shared state (`state.rs`), its snapshot and temporary files
//! (`files.rs`), shrinking (`property.rs`), the case
//! runner (`runner.rs`), and the Node runner's JSON-line protocol
//! (`json.rs`). A property retains one successful instance;
//! failing/discarded bodies poison it. Node currently creates a fresh
//! instance for every body.

pub(crate) mod case;
pub(crate) mod engine;
pub(crate) mod files;
mod json;
pub(crate) mod property;
pub(crate) mod provider;
pub(crate) mod runner;
pub(crate) mod state;

pub use case::{BodyResult, CaseRun, PanicFrame, PanicInfo, Recorded, Snapshot, TestCase};
pub use engine::PropertyEngine;
pub use runner::{BodyRunner, execute_case};
pub use state::State;
