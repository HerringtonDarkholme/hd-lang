#![forbid(unsafe_code)]
//! `hd_lsp`: the language server's core (issue #3265). It
//! answers LSP requests from the compiler's own analysis (`hd_driver`'s
//! check goal, the warm cache, a source overlay, `hd doc`'s entries) and
//! has no stdio, threads, file system, process or async runtime, so the
//! playground's compiler Wasm carries it too. Its transports sit outside:
//! `hd lsp` (`hd_command`, over tower-lsp-server) and the playground
//! worker (`hd_web`). DESIGN.md has the module map and the work split.
//!
//! - [`server::Server`]: the protocol state, one typed call per message.
//! - [`analysis`]: the analysis API the server and the REPL share.
//! - [`overlay::Overlay`]: unsaved text over a source set.
//! - [`handlers`]: one module per request, pure over what an analysis
//!   found.
//! - [`dispatch`]: JSON-RPC text in, text out, for a transport without
//!   tower-lsp-server.

pub mod analysis;
pub mod capabilities;
pub mod dispatch;
pub mod handlers;
pub mod overlay;
pub mod server;
pub mod text;

/// The protocol's types: the crate tower-lsp-server re-exports, so every
/// transport speaks the same types to the core.
pub use ls_types as types;

pub use analysis::{Completion, Found, Location, Project, Projects, Session};
pub use server::{ResponseError, Server};

#[cfg(test)]
mod tests;
