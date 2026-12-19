//! What the server declares in its `initialize` result
//! (`cli.lsp.lifecycle.capabilities`). Each stage turns on its providers
//! here, so the declaration and the handlers stay in step.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::{InitializeParams, InitializeResult, ServerCapabilities};

use crate::text::Encoding;

/// The encoding the server takes from a client's `initialize` parameters
/// (`cli.lsp.position`).
#[must_use]
pub fn encoding(params: &InitializeParams) -> Encoding {
    todo!()
}

/// The server's capabilities for a session in `encoding`: incremental text
/// sync, then each provider a landed stage serves.
#[must_use]
pub fn server_capabilities(encoding: Encoding) -> ServerCapabilities {
    todo!()
}

/// The whole `initialize` result, with `serverInfo` naming `hd` and
/// `version`, the version `hd --version` prints.
#[must_use]
pub fn initialize_result(encoding: Encoding, version: &str) -> InitializeResult {
    todo!()
}
