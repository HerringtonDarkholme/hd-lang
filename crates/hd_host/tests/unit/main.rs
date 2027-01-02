//! `hd_host`'s unit tests, over the `internals` facade (`src/internals.rs`):
//! one module per source module they test, at the same path, so each
//! test keeps its name.

pub(crate) mod cache;
pub(crate) mod cancel;
pub(crate) mod code_store;
pub(crate) mod codec;
pub(crate) mod durable_stage;
pub(crate) mod engine;
pub(crate) mod fs;
#[path = "../support/guest.rs"]
pub(crate) mod guest;
#[path = "../support/hd_source.rs"]
pub(crate) mod hd_source;
pub(crate) mod host;
#[cfg(windows)]
pub(crate) mod http;
pub(crate) mod limits;
pub(crate) mod native;
#[cfg(windows)]
pub(crate) mod net;
#[cfg(windows)]
pub(crate) mod process;
mod run;
pub(crate) mod runtime;
#[cfg(unix)]
#[path = "../support/serving.rs"]
pub(crate) mod serving;
pub(crate) mod session_tests;
#[cfg(all(unix, target_arch = "x86_64"))]
mod static_copy;
pub(crate) mod sys;
#[cfg(unix)]
pub(crate) mod test_fifo;
pub(crate) mod tests;
pub(crate) mod workers;
