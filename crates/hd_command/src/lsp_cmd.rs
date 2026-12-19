//! `hd lsp` (`cli.lsp.*`): the language server's stdio transport. Framing
//! and JSON-RPC dispatch are tower-lsp-server's; each message goes to the
//! `hd_lsp` core under one lock, and projects load from the disk as
//! `hd check` loads them. Nothing here runs for another command.
//!
//! Messages reach the core one at a time, in the order they came
//! (concurrency level 1). An edit wakes the analysis task, which takes the
//! dirty projects' jobs (`Server::start`), runs them on a blocking thread
//! off the lock, and publishes; edits that arrive meanwhile wait for its
//! next turn, so a burst of keystrokes costs at most two analyses. A
//! request first waits until no job is out and nothing is dirty
//! (`cli.lsp.diagnostics.before-response`).
#![allow(
    dead_code,
    unused_variables,
    clippy::needless_pass_by_value,
    reason = "#3265 skeleton: bodies are todo!()"
)]

use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use hd_lsp::types::{
    CodeActionParams, CodeActionResponse, CompletionParams, CompletionResponse,
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DocumentFormattingParams, DocumentSymbolParams, DocumentSymbolResponse, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverParams, InitializeParams, InitializeResult,
    InitializedParams, TextEdit,
};
use hd_lsp::{Location, Project, Projects, Server};
use tower_lsp_server::jsonrpc::Result;
use tower_lsp_server::{Client, LanguageServer};

/// `hd lsp [--stdio]`: serves standard input and output until `exit`, on a
/// current-thread tokio runtime, and exits 0 after `shutdown`, else 1.
pub(crate) fn command(args: &[OsString]) -> ExitCode {
    todo!()
}

/// The tower-lsp-server service: the core, and the analysis task's wake
/// and quiet signals.
struct Backend {
    core: Arc<Mutex<Server>>,
    /// Wakes the analysis task after an edit.
    wake: Arc<tokio::sync::Notify>,
    /// Counts the analysis task's quiet moments: it sends after a turn
    /// that left nothing dirty and no job out.
    quiet: tokio::sync::watch::Receiver<u64>,
}

impl Backend {
    /// The service over `core`; starts the analysis task.
    fn new(client: Client, core: Arc<Mutex<Server>>) -> Self {
        todo!()
    }

    /// Waits until every edit so far is analyzed and published.
    async fn settled(&self) {
        todo!()
    }
}

/// The analysis task: on each wake, runs the dirty projects' jobs off the
/// lock until none is left, publishing each run's diagnostics through
/// `client`.
async fn analysis(
    client: Client,
    core: Arc<Mutex<Server>>,
    wake: Arc<tokio::sync::Notify>,
    quiet: tokio::sync::watch::Sender<u64>,
) {
    todo!()
}

impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        todo!()
    }

    async fn initialized(&self, params: InitializedParams) {
        todo!()
    }

    async fn shutdown(&self) -> Result<()> {
        todo!()
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        todo!()
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        todo!()
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        todo!()
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        todo!()
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        todo!()
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        todo!()
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        todo!()
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        todo!()
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        todo!()
    }
}

/// Projects on the disk: the package that holds a file under one of its
/// roots, else the file alone as a single-file program
/// (`cli.package.no-root`), as `hd check FILE` chooses.
struct DiskProjects;

impl Projects for DiskProjects {
    fn locate(&self, path: &str) -> Option<Location> {
        todo!()
    }

    /// Loads the package or file as `hd check` does, over the disk store
    /// behind a `DeferredStore` that publishes on a thread after the run.
    fn load(&self, root: &str, run: &mut dyn FnMut(std::result::Result<Project<'_>, String>)) {
        todo!()
    }
}
