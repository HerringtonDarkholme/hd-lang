//! JSON-RPC 2.0 over whole message texts, for a transport without
//! tower-lsp-server: the playground worker posts each message's JSON and
//! sends back each reply's. It parses with `serde_json` into the protocol
//! types and calls the [`Server`] method a message names, answering as
//! `hd lsp` does (`cli.lsp.*`): -32700 for text that is not JSON, -32600
//! for a message that is no request or notification, -32002 before
//! `initialize`, -32601 for a method the server lacks.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use crate::analysis::Projects;
use crate::server::Server;

/// What a transport does after a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    /// `exit` came: end with this status (`cli.lsp.lifecycle.exit`).
    Exit(u8),
}

/// Handles one message's JSON text: the replies' texts (its response,
/// after the notifications of any analysis it waited for), and what the
/// transport does next.
pub fn handle(server: &mut Server, projects: &dyn Projects, message: &str) -> (Vec<String>, Step) {
    todo!()
}

/// With no message waiting: analyzes what the edits left dirty and returns
/// the notifications' texts.
pub fn idle(server: &mut Server, projects: &dyn Projects) -> Vec<String> {
    todo!()
}
